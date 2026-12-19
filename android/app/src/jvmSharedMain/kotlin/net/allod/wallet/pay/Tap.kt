package net.allod.wallet.pay

import java.io.ByteArrayOutputStream
import java.net.URLDecoder

/*
 * Paying by touching phones, without Android's part (ui/Tap.kt): the payee's phone acts as an NFC
 * Forum Type 4 tag that holds one link, as a printed tag would, and the payer's phone reads it.
 * Only what is to be paid goes over NFC; the payment itself goes over Lightning.
 */

/** The link a tap hands over for a code on Receive, in the form most wallets open. */
fun tapLink(code: String): String =
    if (Bolt12Offer.looksLike(code)) "bitcoin:?lno=$code"
    // Without the ₿ a ₿name stays plain ASCII; payers look names up as BIP-353 first.
    else "lightning:" + code.removePrefix("₿")

private val PAYABLE = Regex("^(lightning:|bitcoin:|lnurlp:|lnurl1|lnbc|lntb|lno1|nostr\\+walletauth)", RegexOption.IGNORE_CASE)

/** What a tag (or a phone acting as one) asks to be paid; null when it holds no text at all. */
fun tapped(message: ByteArray): String? {
    val texts = Ndef.texts(message).map { text ->
        // LUD-01: a web link that carries an LNURL for wallets.
        val inWebLink = text.takeIf { it.startsWith("http", ignoreCase = true) }
            ?.substringAfter('?', "")?.split('&')
            ?.firstOrNull { it.startsWith("lightning=", ignoreCase = true) }
            ?.let { runCatching { URLDecoder.decode(it.substringAfter('='), "UTF-8") }.getOrNull() }
        (inWebLink ?: text).replace(Regex("^lightning:(//)?", RegexOption.IGNORE_CASE), "lightning:")
    }
    return texts.firstOrNull { PAYABLE.containsMatchIn(it) } ?: texts.firstOrNull()
}

/** NDEF, the format of NFC tags' content: just what is needed to write one link and read texts. */
object Ndef {
    /** The abbreviations of a URI record's first byte (NFC Forum URI RTD). */
    private val PREFIXES = listOf(
        "", "http://www.", "https://www.", "http://", "https://", "tel:", "mailto:",
        "ftp://anonymous:anonymous@", "ftp://ftp.", "ftps://", "sftp://", "smb://", "nfs://", "ftp://", "dav://", "news:",
        "telnet://", "imap:", "rtsp://", "urn:", "pop:", "sip:", "sips:", "tftp:", "btspp://", "btl2cap://", "btgoep://",
        "tcpobex://", "irdaobex://", "file://", "urn:epc:id:", "urn:epc:tag:", "urn:epc:pat:", "urn:epc:raw:", "urn:epc:", "urn:nfc:",
    )
    private const val WELL_KNOWN = 1
    private const val MIME = 2
    private const val ABSOLUTE_URI = 3

    /** A message of one URI record. */
    fun uri(uri: String): ByteArray {
        val payload = byteArrayOf(0) + uri.toByteArray(Charsets.UTF_8)
        val short = payload.size < 256
        val out = ByteArrayOutputStream()
        // First and last record of the message, not chunked, of a well-known type.
        out.write(0xC0 or (if (short) 0x10 else 0) or WELL_KNOWN)
        out.write(1)
        if (!short) for (shift in listOf(24, 16)) out.write(payload.size ushr shift)
        if (!short) out.write(payload.size ushr 8)
        out.write(payload.size)
        out.write('U'.code)
        out.write(payload)
        return out.toByteArray()
    }

    /** The links and texts of a message, in order; what is malformed or of another kind is left out. */
    fun texts(message: ByteArray): List<String> = texts(message, nested = false)

    private fun texts(b: ByteArray, nested: Boolean): List<String> {
        val found = ArrayList<String>()
        var pos = 0
        fun number(bytes: Int): Long {
            var n = 0L
            repeat(bytes) { n = (n shl 8) or (b[pos++].toLong() and 0xff) }
            return n
        }
        fun take(n: Long): ByteArray {
            require(n <= b.size - pos) { "truncated" }
            return b.copyOfRange(pos, pos + n.toInt()).also { pos += n.toInt() }
        }
        // A record that runs past the end stops the reading, keeping what came before.
        runCatching {
            while (pos < b.size) {
                val header = number(1).toInt()
                val typeLength = number(1)
                val length = number(if (header and 0x10 != 0) 1 else 4)
                val idLength = if (header and 0x08 != 0) number(1) else 0
                val type = take(typeLength).toString(Charsets.US_ASCII)
                take(idLength)
                val payload = take(length)
                // Chunked records (0x20): long media, never a link.
                if (header and 0x20 == 0) when (header and 7) {
                    WELL_KNOWN -> when (type) {
                        "U" -> if (payload.isNotEmpty()) {
                            found += PREFIXES.getOrElse(payload[0].toInt() and 0xff) { "" } + payload.text(1)
                        }
                        "T" -> if (payload.isNotEmpty()) {
                            val status = payload[0].toInt()
                            val charset = if (status and 0x80 != 0) Charsets.UTF_16 else Charsets.UTF_8
                            found += payload.text(1 + (status and 0x3f), charset)
                        }
                        // A smart poster: a link with titles, as a message of its own.
                        "Sp" -> if (!nested) found += texts(payload, nested = true)
                    }
                    MIME -> if (type.startsWith("text/plain")) found += payload.text(0)
                    ABSOLUTE_URI -> found += type
                }
            }
        }
        return found.map { it.trim() }.filter { it.isNotEmpty() }
    }

    private fun ByteArray.text(from: Int, charset: java.nio.charset.Charset = Charsets.UTF_8) =
        if (from >= size) "" else String(this, from, size - from, charset)
}

/**
 * A read-only NFC Forum Type 4 tag, answering a reader's commands (ISO 7816-4 APDUs): it selects
 * the NDEF application, reads the capability file, then the NDEF file. [message] is asked once per
 * reader, so what is read stays whole when the code on screen changes; null: there is no tag.
 */
class Type4Tag(private val message: () -> ByteArray?, private val onRead: () -> Unit) {
    /** The NDEF file: the message after its length in two bytes. Null until the app is selected. */
    private var ndef: ByteArray? = null
    private var selected: ByteArray? = null

    /** The reader is gone. */
    fun reset() {
        ndef = null
        selected = null
    }

    fun process(apdu: ByteArray): ByteArray {
        fun at(i: Int) = apdu[i].toInt() and 0xff
        if (apdu.size < 4) return WRONG_LENGTH
        if (at(0) != 0) return UNKNOWN_CLASS
        return when (at(1)) {
            0xA4 -> {
                if (apdu.size < 5 || apdu.size < 5 + at(4)) return WRONG_LENGTH
                select(byName = at(2) == 4, apdu.copyOfRange(5, 5 + at(4)))
            }
            0xB0 -> {
                if (apdu.size < 5) return WRONG_LENGTH
                read(offset = (at(2) shl 8) or at(3), length = at(4).let { if (it == 0) 256 else it })
            }
            else -> UNKNOWN_COMMAND
        }
    }

    private fun select(byName: Boolean, id: ByteArray): ByteArray {
        if (byName) {
            reset()
            if (!id.contentEquals(APPLICATION)) return NOT_FOUND
            val m = message()?.takeIf { it.size <= MAX_MESSAGE } ?: return NOT_FOUND
            ndef = byteArrayOf((m.size ushr 8).toByte(), m.size.toByte()) + m
            return OK
        }
        val file = ndef ?: return NOT_FOUND
        selected = when {
            id.contentEquals(CAPABILITY_FILE) -> capabilities(file.size)
            id.contentEquals(NDEF_FILE) -> file
            else -> return NOT_FOUND
        }
        return OK
    }

    private fun read(offset: Int, length: Int): ByteArray {
        val file = selected ?: return NOT_ALLOWED
        if (offset >= file.size) return WRONG_OFFSET
        val end = minOf(offset + minOf(length, MAX_READ), file.size)
        if (file === ndef && end == file.size) onRead()
        return file.copyOfRange(offset, end) + OK
    }

    companion object {
        private val APPLICATION = bytes(0xD2, 0x76, 0x00, 0x00, 0x85, 0x01, 0x01)
        private val CAPABILITY_FILE = bytes(0xE1, 0x03)
        private val NDEF_FILE = bytes(0xE1, 0x04)

        private val OK = bytes(0x90, 0x00)
        private val NOT_FOUND = bytes(0x6A, 0x82)
        private val NOT_ALLOWED = bytes(0x69, 0x86)
        private val WRONG_OFFSET = bytes(0x6B, 0x00)
        private val WRONG_LENGTH = bytes(0x67, 0x00)
        private val UNKNOWN_COMMAND = bytes(0x6D, 0x00)
        private val UNKNOWN_CLASS = bytes(0x6E, 0x00)

        /** The most bytes one read returns. */
        private const val MAX_READ = 0xFF
        private const val MAX_MESSAGE = 0x7FFD

        private fun bytes(vararg b: Int) = ByteArray(b.size) { b[it].toByte() }

        /** Mapping version 2.0; the NDEF file can be read by anyone and written by no one. */
        private fun capabilities(size: Int) = bytes(
            0x00, 0x0F, 0x20, 0x00, MAX_READ, 0x00, 0xFF,
            0x04, 0x06, 0xE1, 0x04, size ushr 8, size, 0x00, 0xFF,
        )
    }
}
