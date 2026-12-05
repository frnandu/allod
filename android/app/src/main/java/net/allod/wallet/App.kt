package net.allod.wallet

import me.allod.R
import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.util.Log
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import net.allod.wallet.pay.Bip353Resolver
import net.allod.wallet.pay.cleanText
import net.allod.wallet.pay.PaymentResolver
import org.json.JSONArray
import org.json.JSONObject
import org.unifiedpush.android.connector.FailedReason
import org.unifiedpush.android.connector.PushService
import org.unifiedpush.android.connector.UnifiedPush
import org.unifiedpush.android.connector.data.PushEndpoint
import org.unifiedpush.android.connector.data.PushMessage

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        Notifier.createChannel(this)
        Wallets.load(this)
        Fiat.load(this)
        Units.load(this)
        AppLock.load(this)
        BalanceView.load(this)
        Donate.load(this)
        Push.load(this)
        net.allod.wallet.ui.Appearance.load(this)
        net.allod.wallet.update.Updater.load(this)
    }
}

/**
 * A name the wallet is paid at, from `get_info` (Allod's `metadata.lightning_addresses`):
 * `lnurl` for a Lightning address, `bip353` for a ₿name paid to its BOLT12 offer.
 */
data class WalletAddress(val address: String, val lnurl: Boolean, val bip353: Boolean) {
    /** How payers write it: the plain address, or ₿name when it only works with BIP-353. */
    val shown get() = if (lnurl) address else "₿$address"

    fun toJson(): JSONObject = JSONObject().put("address", address).put("lnurl", lnurl).put("bip353", bip353)

    companion object {
        /** Null for anything that is not `user@domain` (the wallet's answer is not trusted blindly). */
        fun fromJson(o: JSONObject?): WalletAddress? {
            val a = o?.optString("address")?.trim()?.lowercase() ?: return null
            val name = net.allod.wallet.pay.HumanName.parse(a) ?: return null
            val lnurl = o.optBoolean("lnurl")
            val bip353 = o.optBoolean("bip353")
            if (!lnurl && !bip353) return null
            return WalletAddress(name.address, lnurl, bip353)
        }

        fun listFrom(a: JSONArray?): List<WalletAddress> =
            (0 until (a?.length() ?: 0)).mapNotNull { fromJson(a!!.optJSONObject(it)) }.distinctBy { it.address }.take(20)
    }
}

/** One saved Nostr Wallet Connect connection. */
data class WalletEntry(
    val id: String,
    val name: String,
    val uri: String,
    /** NIP-47 methods from `get_info`. */
    val methods: List<String> = emptyList(),
    val alias: String? = null,
    val network: String? = null,
    /** The wallet's VAPID key when it offers `register_push`. */
    val vapid: String? = null,
    /** The push endpoint registered with this wallet, if any. */
    val pushEndpoint: String? = null,
    /** A reusable BOLT12 offer made for the Receive screen (`make_offer`), kept for reuse. */
    val offer: String? = null,
    /**
     * The wallet's Lightning address: the link's `lud16` when it was added, then whatever the
     * owner sets in the wallet's settings (null: none).
     */
    val lud16: String? = runCatching { NwcUri.parse(uri).lud16 }.getOrNull(),
    /** Set once the owner chose [lud16] by hand: the wallet's list no longer replaces it. */
    val addressEdited: Boolean = false,
    /** Every name the wallet reports in `get_info` (kept current), for Receive. */
    val addresses: List<WalletAddress> = emptyList(),
    /**
     * The connection's own name in the wallet service (`get_info` `metadata.name`, as Allod
     * reports it), kept current. Chosen by whoever made the link: shown as a hint, never trusted.
     */
    val connectionName: String? = null,
) {
    /**
     * The names Receive offers, the chosen address first: [lud16], then the wallet's others.
     */
    val receiveNames: List<WalletAddress>
        get() {
            val chosen = lud16?.let { a -> addresses.firstOrNull { it.address == a } ?: WalletAddress(a, lnurl = true, bip353 = false) }
            return listOfNotNull(chosen) + addresses.filter { it.address != lud16 }
        }

    fun can(method: String) = method in methods

    /**
     * The wallet's names from `get_info` (null: it does not report any, keep what is known).
     * Unless the owner picked one by hand, the first Lightning address becomes [lud16].
     */
    fun withReportedAddresses(reported: JSONArray?): WalletEntry {
        if (reported == null) return this
        val list = WalletAddress.listFrom(reported)
        return copy(addresses = list, lud16 = if (addressEdited) lud16 else list.firstOrNull { it.lnurl }?.address)
    }

    /** Pays offers with NIP-47 `pay` (Allod) or `pay_offer` (others), or not at all. */
    val offerMethod: String? get() = listOf("pay", "pay_offer").firstOrNull(::can)

    fun toJson(): JSONObject = JSONObject()
        .put("id", id).put("name", name).put("uri", uri)
        .put("methods", JSONArray(methods))
        .put("alias", alias).put("network", network).put("vapid", vapid).put("push_endpoint", pushEndpoint).put("offer", offer)
        // Saved even when empty: "" means the owner removed it, not "take the link's".
        .put("lightning_address", lud16.orEmpty())
        .put("address_edited", addressEdited)
        .put("addresses", JSONArray(addresses.map { it.toJson() }))
        .put("connection_name", connectionName)

    companion object {
        fun fromJson(o: JSONObject) = WalletEntry(
            id = o.getString("id"),
            name = o.getString("name"),
            uri = o.getString("uri"),
            methods = o.optJSONArray("methods")?.let { a -> (0 until a.length()).map(a::getString) } ?: emptyList(),
            alias = o.optString("alias").ifEmpty { null },
            network = o.optString("network").ifEmpty { null },
            vapid = o.optString("vapid").ifEmpty { null },
            pushEndpoint = o.optString("push_endpoint").ifEmpty { null },
            offer = o.optString("offer").ifEmpty { null },
            // Wallets saved before the address was editable: the link's, as before.
            lud16 = if (o.has("lightning_address")) {
                o.optString("lightning_address").ifEmpty { null }
            } else {
                runCatching { NwcUri.parse(o.getString("uri")).lud16 }.getOrNull()
            },
            addressEdited = o.optBoolean("address_edited"),
            addresses = WalletAddress.listFrom(o.optJSONArray("addresses")),
            connectionName = o.optString("connection_name").ifEmpty { null },
        )
    }
}

/** The saved wallets, the active one, their connections and push registrations. */
object Wallets {
    private const val PREFS = "wallets"
    lateinit var app: Context
        private set
    private val lock = Mutex()
    private val clients = java.util.concurrent.ConcurrentHashMap<String, NwcClient>()

    /** Clients still connecting, so their relay states can be shown meanwhile. */
    private val connecting = java.util.concurrent.ConcurrentHashMap<String, NwcClient>()

    /** The wallet's client if one exists (connected or connecting), without connecting. */
    fun existingClient(id: String): NwcClient? = clients[id] ?: connecting[id]

    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    val list = MutableStateFlow<List<WalletEntry>>(emptyList())
    val activeId = MutableStateFlow<String?>(null)

    /** Last known balance (sats) per wallet id; kept across starts, see [readCache]. */
    val balances = MutableStateFlow<Map<String, Long>>(emptyMap())

    /**
     * Newest transactions per wallet id (the first page of `list_transactions`, raw NIP-47
     * objects) as last fetched, so Transactions has something to show while relays are slow.
     */
    val recentTxs = MutableStateFlow<Map<String, List<JSONObject>>>(emptyMap())

    /** Why the last request to a wallet failed, per wallet id; no entry while it answers. */
    val unreachable = MutableStateFlow<Map<String, String>>(emptyMap())

    /** Runs a request to a wallet, noting in [unreachable] whether it got an answer. */
    suspend fun <T> tracked(id: String, request: suspend () -> T): T {
        try {
            val result = request()
            unreachable.update { it - id }
            return result
        } catch (e: Exception) {
            // Leaving the screen cancels the request: that says nothing about the wallet.
            if (e !is CancellationException || e is TimeoutCancellationException) {
                unreachable.update { it + (id to (e.message ?: "Could not reach the wallet")) }
            }
            throw e
        }
    }

    /** Budget per wallet id (null: the connection has none), for connections that offer `get_budget`. */
    val budgets = MutableStateFlow<Map<String, Budget?>>(emptyMap())

    /** Settings → Display: show the connection's budget on Home. */
    val showBudget = MutableStateFlow(false)

    fun setShowBudget(on: Boolean) {
        showBudget.value = on
        settings().edit().putBoolean("show_budget", on).apply()
    }

    /** Emits a wallet id when a payment arrives or leaves, so screens refresh. */
    val paymentEvents = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** Push state per wallet id, shown in Settings → Notifications. */
    val pushStatus = MutableStateFlow<Map<String, String>>(emptyMap())

    /** Recent steps and errors, newest first (Settings → Activity log, and logcat). */
    val log = MutableStateFlow<List<String>>(emptyList())

    fun log(msg: String) {
        Log.i("Allod", msg)
        val time = SimpleDateFormat("HH:mm:ss", Locale.US).format(Date())
        log.value = (listOf("$time  $msg") + log.value).take(100)
    }

    val active: WalletEntry? get() = list.value.firstOrNull { it.id == activeId.value } ?: list.value.firstOrNull()

    fun byId(id: String) = list.value.firstOrNull { it.id == id }

    private fun prefs() = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** App settings: push, distributor, DNS resolver. */
    fun settings(ctx: Context = app) = ctx.getSharedPreferences("settings", Context.MODE_PRIVATE)

    fun load(ctx: Context) {
        app = ctx.applicationContext
        list.value = readList()
        activeId.value = prefs().getString("active", null)
        showBudget.value = settings().getBoolean("show_budget", false)
        migrateSingleWallet()
        scope.launch(writer) { readCache() }
    }

    /**
     * Balances and recent transactions from the last run, encrypted like the wallet list:
     * they are the owner's money and payment history. Read off the main thread (StrongBox is
     * slow); a value fetched meanwhile is newer and wins.
     */
    private fun readCache() {
        val enc = prefs().getString(CACHE, null) ?: return
        val o = runCatching { JSONObject(SecureStore.decrypt(enc)) }.getOrElse {
            log("Saved balances cannot be read (${it.message}); fetching them again")
            prefs().edit().remove(CACHE).apply()
            return
        }
        val ids = list.value.map { it.id }.toSet()
        val bal = mutableMapOf<String, Long>()
        val txs = mutableMapOf<String, List<JSONObject>>()
        for (id in o.keys()) {
            if (id !in ids) continue
            val w = o.optJSONObject(id) ?: continue
            if (w.has("balance")) bal[id] = w.optLong("balance")
            w.optJSONArray("txs")?.let { a -> txs[id] = (0 until a.length()).mapNotNull(a::optJSONObject) }
        }
        synchronized(this) {
            balances.value = bal + balances.value
            recentTxs.value = txs + recentTxs.value
        }
    }

    private fun saveCache() {
        val bal = balances.value
        val txs = recentTxs.value
        scope.launch(writer) {
            val o = JSONObject()
            for (id in bal.keys + txs.keys) {
                val w = JSONObject()
                bal[id]?.let { w.put("balance", it) }
                txs[id]?.let { w.put("txs", JSONArray(it)) }
                o.put(id, w)
            }
            runCatching { prefs().edit().putString(CACHE, SecureStore.encrypt(o.toString())).apply() }
                .onFailure { log("Could not save the balances: ${it.message}") }
        }
    }

    /** Keeps the newest transactions of a wallet for the next start. */
    fun cacheTxs(id: String, txs: List<JSONObject>) {
        if (recentTxs.value[id]?.map { it.toString() } == txs.map { it.toString() }) return
        synchronized(this) { recentTxs.value = recentTxs.value + (id to txs) }
        saveCache()
    }

    private const val CACHE = "cache_enc"

    /** Earlier versions kept one wallet in the "wallet" preferences. */
    private fun migrateSingleWallet() {
        val old = app.getSharedPreferences("wallet", Context.MODE_PRIVATE)
        val uri = old.getString("uri", null) ?: return
        val endpoint = old.getString("push_endpoint", null)
        val entry = WalletEntry(id = newId(), name = "Allod", uri = uri, vapid = old.getString("vapid", null))
        save(list.value + entry)
        setActive(entry.id)
        old.edit().clear().apply()
        log("Moved the saved wallet into the wallet list")
        // Push used the default UnifiedPush instance; each wallet now has its own.
        runCatching { UnifiedPush.unregister(app) }
        scope.launch {
            runCatching { endpoint?.let { client(entry.id)?.unregisterPush(it) } }
            refreshInfo(entry.id)
            Push.registerWallet(entry.id)
        }
    }

    private fun newId() = UUID.randomUUID().toString().take(8)

    private fun parseList(s: String) = JSONArray(s).let { a -> (0 until a.length()).map { WalletEntry.fromJson(a.getJSONObject(it)) } }

    /**
     * The saved wallets, encrypted with a Keystore key ([SecureStore]). Lists saved in plain
     * text by earlier versions are encrypted on first start.
     */
    private fun readList(): List<WalletEntry> {
        prefs().getString("list_enc", null)?.let { enc ->
            val wallets = runCatching { parseList(SecureStore.decrypt(enc)) }.getOrElse {
                log("Saved wallets cannot be decrypted (${it.message}); connect them again")
                return emptyList()
            }
            // Encrypted by an earlier build: move to the new (StrongBox) key, then drop the old one.
            if (SecureStore.isOld(enc)) {
                runCatching { writeList(wallets) }
                    .onSuccess { SecureStore.deleteOldKey() }
                    .onFailure { log("Could not move the wallets to the new key: ${it.message}") }
            }
            return wallets
        }
        val plain = prefs().getString("list", null) ?: return emptyList()
        val wallets = runCatching { parseList(plain) }.getOrDefault(emptyList())
        runCatching { writeList(wallets) }
            .onSuccess { prefs().edit().remove("list").apply() }
            .onFailure { log("Could not encrypt the saved wallets: ${it.message}") }
        return wallets
    }

    private fun writeList(wallets: List<WalletEntry>) {
        val json = JSONArray(wallets.map { it.toJson() }).toString()
        // commit(): the old plain copy is removed only once the encrypted one is on disk.
        prefs().edit().putString("list_enc", SecureStore.encrypt(json)).commit()
    }

    /** Encrypted writes, one at a time and in order, off the main thread (StrongBox is slow). */
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    private val writer = Dispatchers.IO.limitedParallelism(1)

    private fun save(wallets: List<WalletEntry>) {
        list.value = wallets
        scope.launch(writer) {
            runCatching { writeList(wallets) }.onFailure { log("Could not save the wallets: ${it.message}") }
        }
    }

    fun update(id: String, change: (WalletEntry) -> WalletEntry) {
        synchronized(this) { save(list.value.map { if (it.id == id) change(it) else it }) }
    }

    fun setActive(id: String) {
        activeId.value = id
        prefs().edit().putString("active", id).apply()
    }

    fun rename(id: String, name: String) = update(id) { it.copy(name = cleanText(name, NAME_MAX) ?: it.name) }

    /** Sets (or with null removes) a wallet's Lightning address, lowercased. */
    fun setAddress(id: String, address: String?) =
        update(id) { it.copy(lud16 = address?.trim()?.lowercase()?.ifEmpty { null }, addressEdited = true) }

    /** Back to the wallet's own address (the first of its list), following it again. */
    fun followWalletAddress(id: String) =
        update(id) { w -> w.copy(addressEdited = false, lud16 = w.addresses.firstOrNull { it.lnurl }?.address ?: w.lud16) }

    /** The connected client of a wallet (the active one by default), connecting when needed. */
    suspend fun client(id: String? = active?.id): NwcClient? {
        val entry = id?.let(::byId) ?: return null
        return lock.withLock {
            clients[entry.id] ?: NwcClient(NwcUri.parse(entry.uri)).also {
                connecting[entry.id] = it
                try {
                    it.connect()
                } finally {
                    connecting.remove(entry.id)
                }
                clients[entry.id] = it
            }
        }
    }

    /** Connects to a new link, checks it with `get_info`, saves it and makes it active. */
    suspend fun add(raw: String, name: String?): WalletEntry {
        val uri = NwcUri.parse(raw)
        val existing = list.value.firstOrNull { runCatching { NwcUri.parse(it.uri).secret }.getOrNull() == uri.secret }
        if (existing != null) {
            setActive(existing.id)
            return existing
        }
        val fresh = NwcClient(uri)
        fresh.connect()
        val info = try {
            fresh.getInfo()
        } catch (e: Exception) {
            fresh.close()
            throw e
        }
        val entry = withInfo(
            WalletEntry(id = newId(), name = "", uri = raw.trim()),
            info,
        ).let { e ->
            e.copy(name = cleanText(name, NAME_MAX) ?: defaultName(info, e))
        }
        lock.withLock { clients[entry.id] = fresh }
        synchronized(this) { save(list.value + entry) }
        setActive(entry.id)
        log("Added wallet ${entry.name}")
        Push.registerWallet(entry.id)
        return entry
    }

    /**
     * A name for a new wallet. The connection's own name (`get_info` metadata) comes last: it
     * is chosen by whoever made the link, often names the app rather than the wallet ("Alby
     * Go"), and a link someone hands you could copy the name of your real wallet.
     */
    private fun defaultName(info: JSONObject, e: WalletEntry): String {
        val base = cleanText(e.lud16, NAME_MAX)
            ?: e.alias
            ?: e.connectionName
            ?: return uniqueName("Wallet ${list.value.size + 1}")
        // Two connections to one wallet share its address: the connection's name tells them apart.
        val withConnection = e.connectionName?.takeIf { it != base }?.let { cleanText("$base · $it", NAME_MAX) }
        return uniqueName(if (taken(base) && withConnection != null) withConnection else base)
    }

    private fun taken(name: String) = list.value.any { it.name.equals(name, ignoreCase = true) }

    /** [name], or with " 2", " 3"… added when another wallet has it already. */
    internal fun uniqueName(name: String): String {
        if (!taken(name)) return name
        return (2..99).asSequence()
            .map { n -> cleanText(name.take(NAME_MAX - 3), NAME_MAX - 3)!! + " $n" }
            .firstOrNull { !taken(it) } ?: name
    }

    const val NAME_MAX = 40

    private fun withInfo(e: WalletEntry, info: JSONObject): WalletEntry {
        // The wallet's names (Allod): kept current. Unless the owner picked an address by hand,
        // the first Lightning address among them becomes the wallet's address.
        return withMethods(e, info).withReportedAddresses(info.optJSONObject("metadata")?.optJSONArray("lightning_addresses"))
    }

    private fun withMethods(e: WalletEntry, info: JSONObject) = e.copy(
        connectionName = cleanText(info.optJSONObject("metadata")?.optString("name"), NAME_MAX) ?: e.connectionName,
        methods = info.optJSONArray("methods")?.let { a -> (0 until a.length()).map(a::getString) } ?: e.methods,
        alias = cleanText(info.optString("alias"), NAME_MAX) ?: e.alias,
        network = cleanText(info.optString("network"), 20) ?: e.network,
        vapid = info.optString("push_vapid_key").ifEmpty { null }
            ?.takeIf { info.optJSONArray("methods")?.toString()?.contains("\"register_push\"") == true },
    )

    /** Asks `get_info` again (methods and push key can change). */
    suspend fun refreshInfo(id: String) {
        val info = runCatching { client(id)?.getInfo() }.getOrNull() ?: return
        update(id) { withInfo(it, info) }
    }

    suspend fun refreshBalance(id: String? = active?.id): Long? {
        id ?: return null
        val sats = tracked(id) { client(id)?.getBalanceSats() } ?: return null
        val changed = balances.value[id] != sats
        synchronized(this) { balances.value = balances.value + (id to sats) }
        if (changed) saveCache()
        return sats
    }

    suspend fun refreshBudget(id: String? = active?.id): Budget? {
        val w = id?.let(::byId) ?: return null
        if (!w.can("get_budget")) return null
        val b = client(w.id)?.getBudget()
        budgets.value = budgets.value + (w.id to b)
        return b
    }

    /** Forgets a wallet: unregisters its push endpoint, closes the connection. */
    suspend fun remove(id: String) {
        runCatching { Push.unregisterWallet(id) }
        lock.withLock { clients.remove(id)?.close() }
        synchronized(this) { save(list.value.filterNot { it.id == id }) }
        synchronized(this) {
            balances.value = balances.value - id
            recentTxs.value = recentTxs.value - id
        }
        saveCache()
        budgets.value = budgets.value - id
        unreachable.update { it - id }
        if (activeId.value == id) list.value.firstOrNull()?.let { setActive(it.id) } ?: run {
            activeId.value = null
            prefs().edit().remove("active").apply()
        }
        log("Removed a wallet")
    }

    fun resolver() = PaymentResolver(Bip353Resolver(settings().getString("dns_server", null) ?: Bip353Resolver.DEFAULT_SERVER))
}

/**
 * Push notifications through UnifiedPush (ntfy, Sunup, ...). One distributor for the app;
 * each wallet registers its own UnifiedPush instance (its id) with its own VAPID key, and
 * the endpoint is handed to that wallet with `register_push`. The app-wide switch turns all
 * of it off; each wallet can also be turned off on its own.
 */
object Push {
    private val ctx get() = Wallets.app
    private const val WALLETS_OFF = "push_off_wallets"

    fun enabled(c: Context) = !Wallets.settings(c).getBoolean("push_off", false)

    /** Wallets whose notifications are turned off (all others are on). */
    val walletsOff = MutableStateFlow<Set<String>>(emptySet())

    fun load(c: Context) {
        walletsOff.value = Wallets.settings(c).getStringSet(WALLETS_OFF, emptySet()).orEmpty().toSet()
    }

    fun walletEnabled(id: String) = id !in walletsOff.value

    /** Turns one wallet's notifications on (registers it) or off (leaves the distributor and the wallet). */
    suspend fun setWalletEnabled(id: String, on: Boolean) {
        val next = if (on) walletsOff.value - id else walletsOff.value + id
        walletsOff.value = next
        Wallets.settings(ctx).edit().putStringSet(WALLETS_OFF, next).apply()
        if (on) registerWallet(id) else unregisterWallet(id)
        Wallets.log("${Wallets.byId(id)?.name ?: id}: notifications ${if (on) "on" else "off"}")
    }

    /** Installed UnifiedPush distributors (package names). */
    fun distributors(c: Context): List<String> = UnifiedPush.getDistributors(c)

    fun distributorLabel(c: Context, pkg: String): String = runCatching {
        val pm = c.packageManager
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    /** The picked distributor if still installed, else the library's saved one, else the first installed. */
    fun preferredDistributor(c: Context): String? {
        val all = distributors(c)
        return Wallets.settings(c).getString("default_distributor", null)?.takeIf { it in all }
            ?: UnifiedPush.getSavedDistributor(c)?.takeIf { it in all }
            ?: all.firstOrNull()
    }

    private fun status(id: String, s: String) {
        Wallets.pushStatus.value = Wallets.pushStatus.value + (id to s)
    }

    /** Asks the distributor for an endpoint for this wallet, when push is on and the wallet offers it. */
    fun registerWallet(id: String) {
        val c = ctx
        val w = Wallets.byId(id) ?: return
        if (w.vapid == null) {
            status(id, "Not offered by this wallet")
            return
        }
        if (!enabled(c)) return
        if (!walletEnabled(id)) {
            status(id, "Off for this wallet")
            return
        }
        val pkg = preferredDistributor(c) ?: run {
            status(id, "Install a UnifiedPush distributor")
            return
        }
        UnifiedPush.saveDistributor(c, pkg)
        UnifiedPush.register(c, id, null, w.vapid)
        if (w.pushEndpoint == null) status(id, "Waiting for ${distributorLabel(c, pkg)}…")
    }

    /** Refreshes every wallet's registration (on app start: endpoints can rotate). */
    fun registerAll() = Wallets.list.value.forEach { registerWallet(it.id) }

    suspend fun unregisterWallet(id: String) {
        val w = Wallets.byId(id) ?: return
        w.pushEndpoint?.let { ep -> runCatching { Wallets.client(id)?.unregisterPush(ep) } }
        Wallets.update(id) { it.copy(pushEndpoint = null) }
        runCatching { UnifiedPush.unregister(ctx, id) }
        status(id, "Off")
    }

    /** Uses `pkg` for every wallet; leaves the previous distributor first. */
    suspend fun useDistributor(pkg: String) {
        val c = ctx
        val previous = UnifiedPush.getSavedDistributor(c)
        if (previous != null && previous != pkg) {
            Wallets.list.value.forEach { unregisterWallet(it.id) }
            Wallets.log("Left ${distributorLabel(c, previous)}")
        }
        Wallets.settings(c).edit().putBoolean("push_off", false).putString("default_distributor", pkg).apply()
        UnifiedPush.saveDistributor(c, pkg)
        Wallets.log("Asked ${distributorLabel(c, pkg)} for endpoints")
        registerAll()
    }

    suspend fun turnOff() {
        Wallets.list.value.forEach { unregisterWallet(it.id) }
        Wallets.settings(ctx).edit().putBoolean("push_off", true).apply()
    }

    internal fun onEndpoint(c: Context, instance: String, endpoint: PushEndpoint) {
        val w = Wallets.byId(instance) ?: run {
            Wallets.log("Endpoint for an unknown wallet; dropping it")
            UnifiedPush.unregister(c, instance)
            return
        }
        if (!walletEnabled(instance)) {
            // Turned off while the distributor was answering.
            UnifiedPush.unregister(c, instance)
            return
        }
        val keys = endpoint.pubKeySet ?: run {
            status(instance, "The distributor gave no encryption keys")
            return
        }
        if (w.pushEndpoint == endpoint.url) {
            status(instance, "On via ${hostOf(endpoint.url)}")
            return
        }
        Wallets.scope.launch {
            try {
                val client = Wallets.client(instance) ?: return@launch
                val distributor = UnifiedPush.getAckDistributor(c)?.let { distributorLabel(c, it) }
                // Shown in Allod on the connection's page, e.g. "Pixel 9 · ntfy".
                val name = listOfNotNull(android.os.Build.MODEL, distributor).joinToString(" · ")
                val result = client.registerPush(endpoint.url, keys.pubKey, keys.auth, name)
                Wallets.update(instance) { it.copy(pushEndpoint = endpoint.url) }
                val types = result.optJSONArray("notification_types")?.join(", ")?.replace("\"", "") ?: ""
                status(instance, "On via ${hostOf(endpoint.url)}" + if (types.isNotEmpty()) " ($types)" else "")
                Wallets.log("${w.name}: register_push accepted: $types")
            } catch (e: Exception) {
                status(instance, "register_push failed: ${e.message}")
                Wallets.log("${w.name}: register_push failed: ${e.message}")
            }
        }
    }

    internal fun onUnregistered(instance: String) {
        Wallets.update(instance) { it.copy(pushEndpoint = null) }
        status(instance, "Off")
    }

    internal fun onFailed(instance: String, reason: FailedReason) {
        status(instance, "Distributor refused: $reason")
        Wallets.log("Distributor refused the registration: $reason")
    }

    private fun hostOf(url: String) = url.substringAfter("://").substringBefore('/')
}

/** Receives UnifiedPush events from the distributor app (for example ntfy). */
class PushReceiverService : PushService() {
    override fun onNewEndpoint(endpoint: PushEndpoint, instance: String) =
        Push.onEndpoint(applicationContext, instance, endpoint)

    override fun onMessage(message: PushMessage, instance: String) {
        Wallets.log("Push received (${message.content.size} bytes, decrypted=${message.decrypted})")
        if (!message.decrypted) return
        if (!Push.walletEnabled(instance)) return
        runCatching { JSONObject(String(message.content)) }.onSuccess {
            Notifier.showPayment(applicationContext, instance, it)
            Wallets.paymentEvents.tryEmit(instance)
        }
    }

    override fun onRegistrationFailed(reason: FailedReason, instance: String) = Push.onFailed(instance, reason)

    override fun onUnregistered(instance: String) = Push.onUnregistered(instance)
}

object Notifier {
    private const val CHANNEL = "payments"
    const val EXTRA_WALLET = "wallet_id"

    fun createChannel(ctx: Context) {
        val channel = NotificationChannel(CHANNEL, "Payments", NotificationManager.IMPORTANCE_HIGH)
        ctx.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    /** Shows a NWC push payload: `{event_id, notification_type, notification}`. */
    fun showPayment(ctx: Context, walletId: String, payload: JSONObject) {
        val n = payload.optJSONObject("notification") ?: JSONObject()
        val sats = n.optLong("amount") / 1000
        val amount = formatSats(sats)
        val title = when (payload.optString("notification_type").ifEmpty { payload.optString("type") }) {
            "test" -> "Allod test notification"
            "payment_received" -> "Received $amount"
            "payment_sent" -> "Sent $amount"
            "hold_invoice_accepted" -> "Hold invoice accepted: $amount"
            else -> "Wallet activity"
        }
        val wallet = Wallets.byId(walletId)?.name?.takeIf { Wallets.list.value.size > 1 }
        val body = listOfNotNull(wallet, cleanText(n.optString("description"), 120))
            .joinToString(" · ").ifEmpty { "Tap to open the wallet" }
        val open = PendingIntent.getActivity(
            ctx,
            walletId.hashCode(),
            Intent(ctx, MainActivity::class.java).putExtra(EXTRA_WALLET, walletId),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val notification = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(body)
            .setContentIntent(open)
            .setAutoCancel(true)
            .build()
        // The event id identifies the payment, so a repeated push replaces its notification.
        val id = payload.optString("event_id").hashCode()
        val manager = NotificationManagerCompat.from(ctx)
        if (!manager.areNotificationsEnabled()) {
            Wallets.log("Notification not shown: notifications are disabled for this app")
            return
        }
        runCatching { manager.notify(id, notification) }
            .onSuccess { Wallets.log("Notification shown: $title") }
            .onFailure { Wallets.log("Notification not shown: ${it.message}") }
    }
}
