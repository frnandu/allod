package net.allod.wallet

import java.net.HttpURLConnection
import java.net.URL
import java.text.NumberFormat
import java.util.Currency
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject

/** One source's answer for a currency: its BTC price, or why there is none. */
data class SourceRate(val source: String, val rate: Double?, val error: String?)

/** The averaged BTC price in a currency and what each source said. */
data class RateInfo(val average: Double, val sources: List<SourceRate>, val fetchedAt: Long)

/**
 * Bitcoin exchange rates for showing amounts in a fiat currency. As in BitBlik, three public
 * sources are asked at once (CoinGecko, Yadio, Blockchain.info; no account, nothing about the
 * wallet is sent, only the currency) and the rates that come back are averaged. Cached for
 * five minutes per currency. Nothing is fetched while fiat is off.
 */
object Fiat {
    private const val PREFS = "fiat"
    private const val MAX_AGE_MS = 5 * 60_000L

    private class Source(val name: String, val url: (String) -> String, val parse: (JSONObject, String) -> Double?)

    private fun JSONObject.positive(key: String): Double? = optDouble(key).takeIf { !it.isNaN() && it > 0 }

    private val SOURCES = listOf(
        Source("CoinGecko", { "https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=${it.lowercase()}" }) { j, c ->
            j.optJSONObject("bitcoin")?.positive(c.lowercase())
        },
        Source("Yadio", { "https://api.yadio.io/exrates/${it.lowercase()}" }) { j, _ -> j.positive("BTC") },
        Source("Blockchain.info", { "https://blockchain.info/ticker" }) { j, c -> j.optJSONObject(c.uppercase())?.positive("last") },
    )

    val sourceNames get() = SOURCES.map { it.name }

    /** The chosen currency code, or null when fiat is off. */
    val currency = MutableStateFlow<String?>(null)

    /** Amounts carry the currency's code ("USD 100") instead of its sign ("$100"). */
    val asCode = MutableStateFlow(false)

    /** Averaged BTC price per currency (what amounts are converted with). */
    val rates = MutableStateFlow<Map<String, Double>>(emptyMap())

    /** Per currency: the average and each source's answer, for Settings. */
    val details = MutableStateFlow<Map<String, RateInfo>>(emptyMap())

    /** Currencies offered in Settings (each is in at least one source). */
    val COMMON = listOf(
        "USD", "EUR", "GBP", "CHF", "PLN", "CZK", "HUF", "RON", "SEK", "NOK", "DKK", "ISK", "UAH", "TRY",
        "CAD", "MXN", "BRL", "ARS", "CLP", "COP", "PEN", "VES", "AUD", "NZD", "JPY", "CNY", "HKD", "TWD",
        "KRW", "SGD", "THB", "MYR", "IDR", "PHP", "VND", "INR", "PKR", "BDT", "LKR", "ILS", "AED", "SAR",
        "ZAR", "NGN", "KES", "GHS", "EGP",
    )

    fun load(ctx: Context) {
        val p = ctx.prefs(PREFS)
        currency.value = if (p.contains("currency")) p.getString("currency", null) else "USD"
        CurrencySigns.simCountry = simCountry()
        asCode.value = p.getBoolean("as_code", false)
        p.edit().remove("rates").apply() // Coinbase rates of earlier versions
        if (currency.value != null) {
            p.getString("averages", null)?.let { s ->
                val o = JSONObject(s)
                rates.value = o.keys().asSequence().mapNotNull { k -> o.positive(k)?.let { k to it } }.toMap()
            }
        }
    }

    fun setAsCode(ctx: Context, on: Boolean) {
        asCode.value = on
        ctx.prefs(PREFS).edit().putBoolean("as_code", on).apply()
    }

    fun setCurrency(ctx: Context, code: String?) {
        currency.value = code
        val p = ctx.prefs(PREFS)
        p.edit().putString("currency", code).apply()
        if (code != null) p.edit().putString("last_currency", code).apply()
    }

    /**
     * Fiat amounts on or off. Off: no fiat anywhere, and no exchange-rate request leaves the
     * phone. On again: the currency used last.
     */
    fun setEnabled(ctx: Context, on: Boolean) {
        val p = ctx.prefs(PREFS)
        if (on) {
            setCurrency(ctx, p.getString("last_currency", null) ?: "USD")
        } else {
            currency.value = null
            rates.value = emptyMap()
            details.value = emptyMap()
            p.edit().putString("currency", null).remove("averages").apply()
        }
    }

    /** Refreshes the chosen currency's rate (see [ensureRate]). */
    suspend fun refresh(ctx: Context, force: Boolean = false) {
        CurrencySigns.simCountry = simCountry()
        currency.value?.let { ensureRate(ctx, it, force) }
    }

    /**
     * Asks every source for `code` at once and averages the rates that come back, unless the
     * last average is under five minutes old (or `force`). Keeps the old rate when no source
     * answers. Does nothing while fiat is off.
     */
    suspend fun ensureRate(ctx: Context, code: String, force: Boolean = false) {
        if (currency.value == null) return
        val last = details.value[code]
        if (!force && last != null && System.currentTimeMillis() - last.fetchedAt < MAX_AGE_MS) return
        val answers = coroutineScope {
            SOURCES.map { src ->
                async(Dispatchers.IO) {
                    runCatching { src.parse(JSONObject(get(src.url(code))), code) }.fold(
                        onSuccess = { r -> SourceRate(src.name, r, if (r == null) "no rate for $code" else null) },
                        onFailure = { e -> SourceRate(src.name, null, e.message ?: e.javaClass.simpleName) },
                    )
                }
            }.awaitAll()
        }
        val valid = answers.mapNotNull { it.rate }
        if (valid.isEmpty()) {
            Wallets.log("No exchange rate for $code: " + answers.joinToString { "${it.source}: ${it.error}" })
            details.value = details.value + (code to RateInfo(last?.average ?: 0.0, answers, System.currentTimeMillis()))
            return
        }
        val average = valid.average()
        details.value = details.value + (code to RateInfo(average, answers, System.currentTimeMillis()))
        rates.value = rates.value + (code to average)
        ctx.prefs(PREFS).edit()
            .putString("averages", JSONObject(rates.value as Map<*, *>).toString()).apply()
    }

    private fun get(url: String): String {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 10_000
        conn.readTimeout = 10_000
        conn.setRequestProperty("Accept", "application/json")
        try {
            if (conn.responseCode !in 200..299) throw IllegalStateException("HTTP ${conn.responseCode}")
            return conn.inputStream.bufferedReader().use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    /** Shown first in Settings, in this order. */
    val POPULAR = listOf("USD", "EUR", "GBP", "AUD", "CAD", "JPY")

    /** Every other currency, alphabetically by code. */
    fun others(): List<String> = COMMON.filterNot { it in POPULAR }.sorted()

    /**
     * The flag for a currency: the country its code starts with (ISO 4217 codes begin with the
     * ISO 3166 country code; EUR gives the EU flag). Empty when that is not a letter pair.
     */
    fun flag(code: String): String {
        val cc = code.take(2).uppercase()
        if (cc.length != 2 || !cc.all { it in 'A'..'Z' }) return ""
        return cc.map { String(Character.toChars(0x1F1E6 + (it - 'A'))) }.joinToString("")
    }

    fun displayName(code: String): String = runCatching { Currency.getInstance(code).getDisplayName(Locale.getDefault(Locale.Category.DISPLAY)) }.getOrDefault(code)

    /** Sats in the chosen currency, or null without a currency or rate. */
    fun toFiat(sats: Long, code: String? = currency.value): Double? {
        val rate = code?.let { rates.value[it] } ?: return null
        return sats * rate / 100_000_000.0
    }

    fun toSats(fiat: Double, code: String? = currency.value): Long? {
        val rate = code?.let { rates.value[it] }?.takeIf { it > 0 } ?: return null
        return Math.round(fiat / rate * 100_000_000.0)
    }

    /**
     * An amount in a currency's smallest unit (as in BOLT12 offers: cents for EUR) in sats at
     * the current rate, or null without a rate for it.
     */
    fun minorToSats(minor: Long, code: String): Long? {
        if (currency.value == null) return null // fiat off
        val digits = runCatching { Currency.getInstance(code).defaultFractionDigits }.getOrNull()?.coerceAtLeast(0) ?: return null
        val major = minor / Math.pow(10.0, digits.toDouble())
        return toSats(major, code)
    }

    /**
     * "€5.00" for an amount in a currency's smallest unit (a price somebody else set). With the
     * code when the sign could mean another currency: "CAD 5.00", never "$5.00".
     */
    fun formatMinor(minor: Long, code: String): String {
        val digits = runCatching { Currency.getInstance(code).defaultFractionDigits }.getOrDefault(2).coerceAtLeast(0)
        return runCatching { format(minor / Math.pow(10.0, digits.toDouble()), code, asCode.value || CurrencySigns.ambiguous(code, currency.value)) }.getOrDefault("$minor $code (smallest unit)")
    }

    /**
     * An amount with the currency's sign ("$1,234.50", "1,234.50 zł") or, if chosen so in
     * Settings, its code ("USD 1,234.50"), on the side that currency is written on
     * ([CurrencySigns]); the digits are in the phone's number format.
     */
    fun format(amount: Double, code: String, asCode: Boolean = this.asCode.value): String {
        val digits = Currency.getInstance(code).defaultFractionDigits.coerceAtLeast(0)
        val number = NumberFormat.getNumberInstance(Num.locale()).apply {
            maximumFractionDigits = digits
            minimumFractionDigits = digits
        }.format(Math.abs(amount))
        return (if (amount < 0) "-" else "") + CurrencySigns.write(number, code, asCode)
    }

    /** Digits after the decimal mark in a currency: 2 for EUR, 0 for JPY. */
    fun decimals(code: String): Int = runCatching { Currency.getInstance(code).defaultFractionDigits }.getOrDefault(2).coerceAtLeast(0)

    /** What [format] writes before and after the digits: "€" and "", or "" and " €". */
    fun affixes(code: String): Pair<String, String> = format(0.0, code).let { f -> f.takeWhile { !it.isDigit() } to f.takeLastWhile { !it.isDigit() } }

    /** "≈ €12.34" for an amount in sats, or null. */
    fun formatSats(sats: Long): String? {
        val code = currency.value ?: return null
        return toFiat(sats, code)?.let { format(it, code) }
    }
}

/**
 * How amounts are written: "21,000 sats", or as BIP-177 proposes, the base unit called
 * bitcoin with the ₿ symbol: "₿21,000" (the same number, no decimals).
 */
object Units {
    private const val KEY = "bip177"

    val bip177 = MutableStateFlow(false)

    fun load(ctx: Context) {
        bip177.value = ctx.prefs("settings").getBoolean(KEY, false)
    }

    fun setBip177(ctx: Context, on: Boolean) {
        bip177.value = on
        ctx.prefs("settings").edit().putBoolean(KEY, on).apply()
    }

    /** The unit in running text: "sats" or "₿". */
    fun name(bip177: Boolean = this.bip177.value) = if (bip177) "₿" else "sats"
}

/**
 * How Home shows the balance; tapping it moves to the next view. Hidden also covers the budget
 * and the balances in the wallet switcher. Kept across restarts.
 */
object BalanceView {
    enum class Mode { SATS, FIAT, HIDDEN }

    const val MASK = "****"
    private const val KEY = "balance_view"

    val mode = MutableStateFlow(Mode.SATS)

    fun load(ctx: Context) {
        val v = ctx.prefs("settings").getString(KEY, null)
        mode.value = runCatching { Mode.valueOf(v!!) }.getOrDefault(Mode.SATS)
    }

    /** Sats → fiat (only with a fiat currency) → hidden → sats. */
    fun next(ctx: Context) {
        mode.value = when (mode.value) {
            Mode.SATS -> if (Fiat.currency.value != null) Mode.FIAT else Mode.HIDDEN
            Mode.FIAT -> Mode.HIDDEN
            Mode.HIDDEN -> Mode.SATS
        }
        ctx.prefs("settings").edit().putString(KEY, mode.value.name).apply()
    }

    val hidden get() = mode.value == Mode.HIDDEN

    /**
     * `sats` in fiat when that is how the owner looks at the balance, for amounts nobody entered;
     * else null, as for one too small to be more than zero in fiat.
     */
    fun fiat(sats: Long?): String? {
        val code = Fiat.currency.value
        if (mode.value != Mode.FIAT || sats == null || code == null) return null
        return Fiat.formatSats(sats)?.takeIf { it != Fiat.format(0.0, code) }
    }
}

/**
 * Numbers in the phone's regional format (Settings → System → Languages → Regional
 * preferences on Android 14+, else the language's region): grouping and decimal marks.
 */
object Num {
    fun locale(): Locale = Locale.getDefault(Locale.Category.FORMAT)

    /** "21,000" / "21.000" / "21 000". */
    fun integer(n: Long): String = NumberFormat.getIntegerInstance(locale()).format(n)

    /** A decimal for editing: the regional decimal mark, no grouping ("12.5" / "12,5"). */
    fun plain(d: Double, maxFraction: Int = 2): String = NumberFormat.getNumberInstance(locale()).apply {
        isGroupingUsed = false
        maximumFractionDigits = maxFraction
    }.format(d)

    /** "+0.12" with the regional decimal mark. */
    fun signed(d: Double, fraction: Int = 2): String = NumberFormat.getNumberInstance(locale()).apply {
        minimumFractionDigits = fraction
        maximumFractionDigits = fraction
    }.format(d).let { if (d >= 0) "+$it" else it }

    val decimalSeparator: Char get() = java.text.DecimalFormatSymbols.getInstance(locale()).decimalSeparator

    private fun isMark(c: Char) = c == '.' || c == ',' || c == decimalSeparator

    /**
     * What to keep of an amount being typed: digits and, when the unit has `decimals`, one
     * decimal mark ('.' and ',' both type the regional one) with at most that many digits after it.
     */
    fun typed(s: String, decimals: Int): String {
        val out = StringBuilder()
        var fraction = -1
        for (c in s) {
            val digit = c.digitToIntOrNull()
            when {
                digit != null && out.length < 15 && fraction < decimals -> {
                    if (out.toString() == "0") out.clear()
                    out.append('0' + digit)
                    if (fraction >= 0) fraction++
                }
                digit == null && isMark(c) && decimals > 0 && fraction < 0 -> {
                    if (out.isEmpty()) out.append('0')
                    out.append(decimalSeparator)
                    fraction = 0
                }
            }
        }
        return out.toString()
    }

    /**
     * A pasted amount without its grouping marks, from any region: "1,234.56", "1.234,56" and
     * "21 000" mean what they say. Three digits after the last mark make it a grouping mark,
     * unless the currency has three decimals and it is the regional decimal mark.
     */
    fun ungrouped(s: String, decimals: Int): String {
        val t = s.filter { it.isDigit() || isMark(it) }
        val last = t.indexOfLast(::isMark)
        if (last < 0) return t
        val whole = t.take(last).filter(Char::isDigit)
        val rest = t.substring(last + 1)
        return when {
            rest.length == 3 && (decimals != 3 || t[last] != decimalSeparator) -> whole + rest
            decimals == 0 -> whole
            else -> whole + decimalSeparator + rest
        }
    }

    /** A value to go on editing, as [typed] keeps it: "12.60" with two decimals, but a whole "12". */
    fun editable(d: Double, decimals: Int): String {
        val t = typed(plain(d, decimals), decimals)
        val mark = t.indexOf(decimalSeparator)
        return if (mark < 0) t else t.padEnd(mark + 1 + decimals, '0')
    }

    /** A [typed] amount as it is shown while typing: "21000" as "21,000", "1234.5" as "1,234.5". */
    fun grouped(typed: String): String {
        val whole = typed.takeWhile(Char::isDigit)
        return (whole.toLongOrNull()?.let(::integer) ?: whole) + typed.drop(whole.length)
    }

    /** A typed decimal: the regional mark, '.' or ',' all work; null when it is not a number. */
    fun parseDecimal(s: String): Double? {
        val t = s.trim().replace(decimalSeparator, '.').replace(',', '.')
        if (t.isEmpty() || t.count { it == '.' } > 1) return null
        return t.toDoubleOrNull()
    }
}

/** "21,000 sats" or "₿21,000" (BIP-177), grouped as the phone's region does; `sign` ("+", "−") goes in front. */
fun formatSats(sats: Long, sign: String = "", bip177: Boolean = Units.bip177.value): String {
    val n = Num.integer(sats)
    return if (bip177) "$sign₿$n" else "$sign$n " + if (sats == 1L) "sat" else "sats"
}
