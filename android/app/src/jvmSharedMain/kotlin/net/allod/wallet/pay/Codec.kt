package net.allod.wallet.pay

import java.io.ByteArrayOutputStream
import java.math.BigDecimal
import java.net.URLDecoder

/** Bech32 (BIP-173) without the 90 character limit, as BOLT11 and LNURL use it. */
object Bech32 {
    private const val CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
    private val GEN = intArrayOf(0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3)

    class Decoded(val hrp: String, val data: IntArray)

    private fun polymod(values: IntArray): Int {
        var chk = 1
        for (v in values) {
            val top = chk ushr 25
            chk = ((chk and 0x1ffffff) shl 5) xor v
            for (i in 0 until 5) if ((top ushr i) and 1 == 1) chk = chk xor GEN[i]
        }
        return chk
    }

    private fun hrpExpand(hrp: String): IntArray {
        val out = IntArray(hrp.length * 2 + 1)
        for (i in hrp.indices) {
            out[i] = hrp[i].code ushr 5
            out[i + hrp.length + 1] = hrp[i].code and 31
        }
        return out
    }

    /** Values of the data characters (5 bits each); throws on a character outside the charset. */
    fun values(data: String): IntArray = IntArray(data.length) { i ->
        CHARSET.indexOf(data[i]).also { require(it >= 0) { "invalid character '${data[i]}'" } }
    }

    /** Decodes and checks the checksum; the 6 checksum values are dropped from [Decoded.data]. */
    fun decode(input: String): Decoded {
        val s = input.trim()
        require(s == s.lowercase() || s == s.uppercase()) { "mixed case" }
        val lower = s.lowercase()
        val sep = lower.lastIndexOf('1')
        require(sep >= 1 && sep + 7 <= lower.length) { "not bech32" }
        val hrp = lower.substring(0, sep)
        val data = values(lower.substring(sep + 1))
        require(polymod(hrpExpand(hrp) + data) == 1) { "bad checksum" }
        return Decoded(hrp, data.copyOf(data.size - 6))
    }

    /** Regroups 5-bit values into bytes; leftover bits must be zero padding. */
    fun toBytes(values: IntArray): ByteArray {
        val out = ByteArrayOutputStream()
        var acc = 0
        var bits = 0
        for (v in values) {
            acc = (acc shl 5) or v
            bits += 5
            if (bits >= 8) {
                bits -= 8
                out.write((acc ushr bits) and 0xff)
            }
        }
        return out.toByteArray()
    }
}

/** The parts of a BOLT11 invoice a payer needs to see (signature not checked: the wallet does). */
data class Bolt11(
    val raw: String,
    val network: String,
    val amountMsat: Long?,
    val description: String?,
    val descriptionHash: String?,
    val paymentHash: String?,
    val timestamp: Long,
    val expirySecs: Long,
) {
    val expiresAt get() = timestamp + expirySecs
    fun isExpired(nowSecs: Long = System.currentTimeMillis() / 1000) = nowSecs > expiresAt

    companion object {
        private val PREFIXES = listOf("lnbcrt" to "regtest", "lntbs" to "signet", "lntb" to "testnet", "lnbc" to "bitcoin", "lnsb" to "simnet")

        fun looksLike(s: String) = s.lowercase().let { l -> PREFIXES.any { l.startsWith(it.first) } }

        fun decode(input: String): Bolt11 {
            val raw = input.trim().lowercase()
            val d = Bech32.decode(raw)
            val (prefix, network) = PREFIXES.firstOrNull { d.hrp.startsWith(it.first) }
                ?: throw IllegalArgumentException("not a Lightning invoice")
            val amount = parseAmount(d.hrp.removePrefix(prefix))
            require(d.data.size > 7 + 104) { "invoice too short" }
            var ts = 0L
            for (i in 0 until 7) ts = (ts shl 5) or d.data[i].toLong()
            var i = 7
            val end = d.data.size - 104 // the signature
            var description: String? = null
            var descriptionHash: String? = null
            var paymentHash: String? = null
            var expiry = 3600L
            while (i + 3 <= end) {
                val type = d.data[i]
                val len = (d.data[i + 1] shl 5) or d.data[i + 2]
                i += 3
                require(i + len <= end) { "invoice field runs past the end" }
                val field = d.data.copyOfRange(i, i + len)
                i += len
                when (type) {
                    1 -> if (len == 52) paymentHash = Bech32.toBytes(field).toHex()
                    13 -> description = cleanText(String(Bech32.toBytes(field), Charsets.UTF_8), 640)
                    23 -> if (len == 52) descriptionHash = Bech32.toBytes(field).toHex()
                    6 -> expiry = field.fold(0L) { acc, v -> (acc shl 5) or v.toLong() }
                }
            }
            return Bolt11(raw, network, amount, description, descriptionHash, paymentHash, ts, expiry)
        }

        /** `2500u` → 250_000_000 msat. Empty = any amount. */
        private fun parseAmount(s: String): Long? {
            if (s.isEmpty()) return null
            val mult = s.last()
            val digits = if (mult.isDigit()) s else s.dropLast(1)
            require(digits.isNotEmpty() && digits.all(Char::isDigit)) { "bad invoice amount" }
            val btc = BigDecimal(digits)
            val msatPerBtc = BigDecimal(100_000_000_000L)
            val factor = when (mult) {
                'm' -> BigDecimal("0.001")
                'u' -> BigDecimal("0.000001")
                'n' -> BigDecimal("0.000000001")
                'p' -> BigDecimal("0.000000000001")
                else -> BigDecimal.ONE
            }
            return btc.multiply(factor).multiply(msatPerBtc).toBigIntegerExact().toLong()
        }
    }
}

/** The fields of a BOLT12 offer (`lno1…`) a payer needs to see. */
data class Bolt12Offer(
    val raw: String,
    /** Amount in msat when the offer is in bitcoin. */
    val amountMsat: Long?,
    /** ISO 4217 code when the offer's amount is in a fiat currency (then [amountMsat] is null). */
    val currency: String?,
    /** The offer's amount in [currency]'s minor unit. */
    val currencyAmount: Long?,
    val description: String?,
    val issuer: String?,
    val absoluteExpiry: Long?,
    val chains: List<String>,
) {
    companion object {
        /** Genesis block hashes (as written in offers, little-endian hex) to network names. */
        private val CHAINS = mapOf(
            "6fe28c0ab6f1b372c1a6a246ae63f74f931e8365e15a089c68d6190000000000" to "bitcoin",
            "43497fd7f826957108f4a30fd9cec3aeba79972084e90ead01ea330900000000" to "testnet",
            "f61eee3b63a380a477a063af32b2bbc97c9ff9f01f2c4225e973988108000000" to "signet",
            "06226e46111a0b59caaf126043eb5bbf28c34f3a5e332a1fc7b2b73cf188910f" to "regtest",
        )

        fun looksLike(s: String) = s.trim().lowercase().startsWith("lno1")

        fun decode(input: String): Bolt12Offer {
            // BOLT12 allows `+` followed by whitespace to split long strings.
            val raw = input.trim().replace(Regex("\\+\\s*"), "").replace(Regex("\\s"), "")
            val lower = raw.lowercase()
            require(raw == lower || raw == raw.uppercase()) { "mixed case" }
            require(lower.startsWith("lno1")) { "not a BOLT12 offer" }
            val bytes = Bech32.toBytes(Bech32.values(lower.substring(4)))
            var amount: Long? = null
            var currency: String? = null
            var description: String? = null
            var issuer: String? = null
            var expiry: Long? = null
            val chains = mutableListOf<String>()
            var hasIssuerId = false
            var hasPaths = false
            val r = Reader(bytes)
            var lastType = -1L
            while (r.more()) {
                val type = r.bigSize()
                val len = r.bigSize()
                require(type > lastType) { "offer fields out of order" }
                lastType = type
                val v = r.take(len.toInt())
                when (type) {
                    2L -> v.toList().chunked(32).forEach { chains += CHAINS[it.toByteArray().toHex()] ?: "unknown" }
                    6L -> currency = String(v, Charsets.UTF_8)
                    8L -> amount = v.fold(0L) { acc, b -> (acc shl 8) or (b.toLong() and 0xff) }
                    10L -> description = String(v, Charsets.UTF_8)
                    14L -> expiry = v.fold(0L) { acc, b -> (acc shl 8) or (b.toLong() and 0xff) }
                    16L -> hasPaths = true
                    18L -> issuer = String(v, Charsets.UTF_8)
                    22L -> hasIssuerId = true
                    4L, 12L, 20L -> {} // metadata, features, quantity_max
                    else -> require(type % 2 == 1L || type > 80L) { "offer has unknown required field $type" }
                }
            }
            require(hasIssuerId || hasPaths) { "offer has neither issuer id nor paths" }
            if (amount != null) require(amount!! > 0) { "offer amount is zero" }
            return Bolt12Offer(
                raw = lower,
                amountMsat = amount.takeIf { currency == null },
                currency = currency,
                currencyAmount = amount.takeIf { currency != null },
                description = cleanText(description, 640),
                issuer = cleanText(issuer, 100),
                absoluteExpiry = expiry,
                chains = chains.ifEmpty { listOf("bitcoin") },
            )
        }
    }

    private class Reader(val b: ByteArray) {
        var pos = 0
        fun more() = pos < b.size
        fun byte(): Int {
            require(pos < b.size) { "offer is truncated" }
            return b[pos++].toInt() and 0xff
        }
        fun bigSize(): Long = when (val first = byte()) {
            0xfd -> ((byte() shl 8) or byte()).toLong()
            0xfe -> (0 until 4).fold(0L) { acc, _ -> (acc shl 8) or byte().toLong() }
            0xff -> (0 until 8).fold(0L) { acc, _ -> (acc shl 8) or byte().toLong() }
            else -> first.toLong()
        }
        fun take(n: Int): ByteArray {
            require(n >= 0 && pos + n <= b.size) { "offer is truncated" }
            return b.copyOfRange(pos, pos + n).also { pos += n }
        }
    }
}

/** A `bitcoin:` URI (BIP-21 / BIP-321) with its Lightning parameters. */
data class Bip321(
    val address: String?,
    val amountMsat: Long?,
    val label: String?,
    val message: String?,
    val lightning: String?,
    val offer: String?,
) {
    companion object {
        fun looksLike(s: String) = s.trim().lowercase().startsWith("bitcoin:")

        fun parse(input: String): Bip321 {
            val s = input.trim()
            require(looksLike(s)) { "not a bitcoin: URI" }
            val rest = s.substring(8).removePrefix("//")
            val address = rest.substringBefore('?').takeIf { it.isNotEmpty() }
            var amount: Long? = null
            var label: String? = null
            var message: String? = null
            var lightning: String? = null
            var offer: String? = null
            for (pair in rest.substringAfter('?', "").split('&').filter { it.isNotEmpty() }) {
                val key = pair.substringBefore('=').lowercase()
                val value = URLDecoder.decode(pair.substringAfter('=', "").replace("+", "%2B"), "UTF-8")
                when (key) {
                    "amount" -> amount = BigDecimal(value).movePointRight(11).toBigIntegerExact().toLong()
                    "label" -> label = cleanText(value, 100)
                    "message" -> message = cleanText(value, 300)
                    "lightning" -> if (lightning == null) lightning = value
                    "lno" -> if (offer == null) offer = value
                    else -> require(!key.startsWith("req-")) { "unsupported required parameter $key" }
                }
            }
            return Bip321(address, amount, label, message, lightning, offer)
        }
    }
}

fun ByteArray.toHex() = joinToString("") { "%02x".format(it) }

/** Characters that reorder text (bidi controls): they can make "evil.com" read as "moc.live". */
private val BIDI = Regex("[\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]")
private val CONTROL = Regex("[\\p{Cc}]")

/**
 * Text from a wallet, invoice, offer or LNURL server, made safe to show: no bidi or control
 * characters (newlines become spaces), trimmed, at most `max` characters. Null when empty.
 */
fun cleanText(s: String?, max: Int = 200): String? {
    if (s == null) return null
    val out = s.replace(BIDI, "").replace(CONTROL, " ").replace(Regex(" {2,}"), " ").trim()
    return (if (out.length > max) out.take(max - 1).trimEnd() + "…" else out).ifEmpty { null }
}

/**
 * One name per network, whatever the source calls it: BOLT11 prefixes and offer chains
 * ("bitcoin", "testnet"), NIP-47 `get_info` ("mainnet", "testnet4"), BIP-21 style.
 */
fun normalizeNetwork(n: String?): String? = when (n?.lowercase()) {
    null, "" -> null
    "mainnet", "bitcoin", "main" -> "bitcoin"
    "testnet", "testnet3", "testnet4", "test" -> "testnet"
    else -> n.lowercase()
}

/** Decodes a `lnurl1…` string to its URL. */
fun decodeLnurl(s: String): String {
    val d = Bech32.decode(s.trim())
    require(d.hrp == "lnurl") { "not an LNURL" }
    return String(Bech32.toBytes(d.data), Charsets.UTF_8)
}
