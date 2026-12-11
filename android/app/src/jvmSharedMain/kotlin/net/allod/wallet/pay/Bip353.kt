package net.allod.wallet.pay

import java.io.ByteArrayInputStream
import java.net.IDN
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.xbill.DNS.DClass
import org.xbill.DNS.Flags
import org.xbill.DNS.Message
import org.xbill.DNS.Name
import org.xbill.DNS.Rcode
import org.xbill.DNS.Section
import org.xbill.DNS.SimpleResolver
import org.xbill.DNS.TXTRecord
import org.xbill.DNS.Type
import org.xbill.DNS.dnssec.ValidatingResolver

/** A name in the form BIP-353 allows: `user@domain`, optionally written `₿user@domain`. */
data class HumanName(val user: String, val domain: String, val explicit: Boolean) {
    val address get() = "$user@$domain"
    val dnsName get() = "$user.user._bitcoin-payment.$domain."

    companion object {
        private val LABEL = Regex("[a-z0-9_-]{1,63}")
        private val USER = Regex("[a-z0-9._-]{1,63}")

        fun parse(input: String): HumanName? {
            var s = input.trim()
            val explicit = s.startsWith("₿")
            s = s.removePrefix("₿").lowercase()
            val user = s.substringBefore('@', "")
            val domain = runCatching { IDN.toASCII(s.substringAfter('@', "").trimEnd('.')) }.getOrNull() ?: return null
            if (!USER.matches(user) || !domain.contains('.') || domain.length > 200) return null
            if (!domain.split('.').all(LABEL::matches)) return null
            if (domain.all { it.isDigit() || it == '.' }) return null // an IPv4 address
            return HumanName(user, domain, explicit)
        }
    }
}

sealed class Bip353Result {
    /** A DNSSEC-validated `bitcoin:` URI. */
    data class Found(val name: HumanName, val uri: String) : Bip353Result()

    /** DNSSEC proves there is no record (or the zone is unsigned and has none). */
    data object NotFound : Bip353Result()
}

class Bip353Exception(message: String, val kind: Kind) : Exception(message) {
    enum class Kind { UNSIGNED, BOGUS, AMBIGUOUS, LOOKUP }
}

/**
 * Resolves BIP-353 names. Every answer is checked locally with DNSSEC from the IANA root
 * keys (dnsjava's validating resolver), so the DNS server that answers need not be trusted:
 * a record that is unsigned or whose signatures do not check out is refused.
 */
class Bip353Resolver(private val server: String = DEFAULT_SERVER) {
    companion object {
        const val DEFAULT_SERVER = "1.1.1.1"

        /** Root KSK-2017 and KSK-2024 (as in Allod's dnssec-prover). */
        private const val ROOT_ANCHORS = """
. IN DS 20326 8 2 E06D44B80B8F1D39A95C0B0D7C65D08458E880409BBC683457104237C7F8EC8D
. IN DS 38696 8 2 683D2D0ACB8C9B712A1948B27F741219298D0A450D612C483AF444A4C0FB2B16
"""
    }

    private fun resolver(): ValidatingResolver {
        val host = server.substringBefore(':')
        val head = SimpleResolver(host).apply {
            server.substringAfter(':', "").toIntOrNull()?.let { port = it }
            timeout = Duration.ofSeconds(8)
        }
        return ValidatingResolver(head).apply {
            loadTrustAnchors(ByteArrayInputStream(ROOT_ANCHORS.trimIndent().toByteArray()))
            timeout = Duration.ofSeconds(20)
        }
    }

    suspend fun resolve(name: HumanName): Bip353Result = withContext(Dispatchers.IO) {
        val query = Message.newQuery(org.xbill.DNS.Record.newRecord(Name.fromString(name.dnsName), Type.TXT, DClass.IN))
        val response = try {
            resolver().send(query)
        } catch (e: Exception) {
            throw Bip353Exception("cannot look up ${name.address}: ${e.message ?: e.javaClass.simpleName}", Bip353Exception.Kind.LOOKUP)
        }
        val secure = response.header.getFlag(Flags.AD.toInt())
        when (response.rcode) {
            Rcode.NXDOMAIN -> return@withContext Bip353Result.NotFound
            Rcode.NOERROR -> {}
            Rcode.SERVFAIL -> {
                // The validator answers SERVFAIL for a bogus chain; it puts the reason in the
                // additional section. Without a reason the server itself failed.
                val reason = response.getSection(Section.ADDITIONAL)
                    .filterIsInstance<TXTRecord>().flatMap { it.strings }.joinToString(" ")
                throw if (reason.isNotEmpty()) {
                    Bip353Exception("the DNSSEC signatures of ${name.address} do not check out ($reason)", Bip353Exception.Kind.BOGUS)
                } else {
                    Bip353Exception("cannot look up ${name.address}: the DNS server failed", Bip353Exception.Kind.LOOKUP)
                }
            }
            else -> throw Bip353Exception("cannot look up ${name.address}: ${Rcode.string(response.rcode)}", Bip353Exception.Kind.LOOKUP)
        }
        val uris = response.getSection(Section.ANSWER)
            .filterIsInstance<TXTRecord>()
            .map { it.strings.joinToString("") }
            .filter { it.length >= 8 && it.substring(0, 8).equals("bitcoin:", ignoreCase = true) }
        when {
            uris.isEmpty() -> Bip353Result.NotFound
            !secure -> throw Bip353Exception(
                "the payment record of ${name.address} is not signed with DNSSEC, so it cannot be trusted",
                Bip353Exception.Kind.UNSIGNED,
            )
            uris.size > 1 -> throw Bip353Exception("${name.address} has more than one payment record", Bip353Exception.Kind.AMBIGUOUS)
            else -> Bip353Result.Found(name, uris.single())
        }
    }
}
