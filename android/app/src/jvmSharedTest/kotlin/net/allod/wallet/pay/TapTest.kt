package net.allod.wallet.pay

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class TapTest {
    private fun hex(s: String) = s.replace(" ", "").chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    /** Reads a tag as a payer's phone does, `step` bytes at a time. */
    private fun readTag(tag: Type4Tag, step: Int): ByteArray {
        assertEquals("9000", tag.process(hex("00A4040007D276000085010100")).toHex())
        assertEquals("9000", tag.process(hex("00A4000C02E103")).toHex())
        val cc = tag.process(hex("00B000000F"))
        assertEquals("9000", cc.copyOfRange(15, 17).toHex())
        assertEquals("000f20", cc.copyOfRange(0, 3).toHex())
        assertEquals("0406e104", cc.copyOfRange(7, 11).toHex())
        assertEquals("00ff", cc.copyOfRange(13, 15).toHex())
        assertEquals("9000", tag.process(hex("00A4000C02E104")).toHex())
        fun read(offset: Int, n: Int): ByteArray {
            val r = tag.process(byteArrayOf(0, 0xB0.toByte(), (offset ushr 8).toByte(), offset.toByte(), n.toByte()))
            assertEquals("9000", r.copyOfRange(r.size - 2, r.size).toHex())
            return r.copyOfRange(0, r.size - 2)
        }
        val head = read(0, 2)
        val size = ((head[0].toInt() and 0xff) shl 8) or (head[1].toInt() and 0xff)
        var message = ByteArray(0)
        while (message.size < size) message += read(2 + message.size, minOf(step, size - message.size))
        return message
    }

    @Test
    fun aShortLinkIsTheStandardRecord() {
        // D1: one short well-known record; 01: type length; 0E: payload; 55: "U"; 00: no prefix.
        assertEquals("d1010e5500" + "lightning:a@b".toByteArray().toHex(), Ndef.uri("lightning:a@b").toHex())
    }

    @Test
    fun aReaderGetsTheWholeLink() {
        for (length in listOf(5, 253, 254, 255, 256, 900)) {
            var reads = 0
            val link = "bitcoin:?lno=" + "q".repeat(length)
            val tag = Type4Tag({ Ndef.uri(link) }, { reads++ })
            for (step in listOf(59, 255)) assertEquals(link, tapped(readTag(tag, step)))
            assertEquals(2, reads)
        }
    }

    @Test
    fun theLinkStaysTheSameWhileItIsRead() {
        var link = "lightning:first@example.com"
        val tag = Type4Tag({ Ndef.uri(link) }, {})
        tag.process(hex("00A4040007D276000085010100"))
        link = "lightning:second@example.com"
        tag.process(hex("00A4000C02E104"))
        val file = tag.process(hex("00B0000000"))
        assertEquals("lightning:first@example.com", tapped(file.copyOfRange(2, file.size - 2)))
        assertEquals("lightning:second@example.com", tapped(readTag(tag, 255)))
    }

    @Test
    fun withoutACodeThereIsNoTag() {
        val tag = Type4Tag({ null }, {})
        assertEquals("6a82", tag.process(hex("00A4040007D276000085010100")).toHex())
        assertEquals("6a82", tag.process(hex("00A4000C02E104")).toHex())
        assertEquals("6986", tag.process(hex("00B0000002")).toHex())
    }

    @Test
    fun otherCommandsAreRefused() {
        val tag = Type4Tag({ Ndef.uri("lightning:a@b") }, {})
        assertEquals("6a82", tag.process(hex("00A4040007A0000000031010")).toHex())
        readTag(tag, 255)
        assertEquals("6d00", tag.process(hex("00D600000100")).toHex())
        assertEquals("6e00", tag.process(hex("80CA000000")).toHex())
        assertEquals("6b00", tag.process(hex("00B0700010")).toHex())
        for (short in listOf("", "00A4", "00A40400", "00A4040007D276", "00B00000")) {
            assertEquals("6700", tag.process(hex(short)).toHex())
        }
        tag.reset()
        assertEquals("6986", tag.process(hex("00B0000002")).toHex())
    }

    @Test
    fun readsOtherTags() {
        // "https://" (04) + a link with an LNURL for wallets.
        val web = "example.com/pay?id=1&lightning=LNURL1ABC".toByteArray()
        assertEquals("LNURL1ABC", tapped(hex("D101%02X5504".format(web.size + 1)) + web))
        // A text record in English.
        val text = "LNBC1xyz".toByteArray()
        assertEquals("LNBC1xyz", tapped(hex("D101%02X5402656E".format(text.size + 3)) + text))
        // A smart poster around a link.
        val link = Ndef.uri("LIGHTNING:lnbc1abc")
        assertEquals("lightning:lnbc1abc", tapped(hex("D102%02X5370".format(link.size)) + link))
        // The link to pay, not the one before it: the first record is no longer the last (0x91).
        val site = Ndef.uri("https://example.com").also { it[0] = 0x91.toByte() }
        assertEquals("lightning:a@b", tapped(site + Ndef.uri("lightning:a@b").also { it[0] = 0x51 }))
    }

    @Test
    fun brokenTagsHoldNothing() {
        assertNull(tapped(ByteArray(0)))
        assertNull(tapped(hex("D000 00")))
        assertNull(tapped(hex("D1010E5500 6C69")))
        assertNull(tapped(hex("C101FFFFFFFF5500")))
        assertNull(tapped(hex("D101035485 6E")))
    }

    @Test
    fun linksForCodes() {
        assertEquals("lightning:lnbc1abc", tapLink("lnbc1abc"))
        assertEquals("lightning:ann@example.com", tapLink("ann@example.com"))
        assertEquals("lightning:ann@example.com", tapLink("₿ann@example.com"))
        val offer = "lno1pqps7sjqpgtyzm3qv4uxzmtsd3jjqer9wd3hy6tsw35k7msjzfpy7nz5yqcnygrfdej82um5wf5k2uckyypwa3eyt44h6txtxquqh7lz5djge4afgfjn7k4rgrkuag0jsd5xvxg"
        assertEquals("bitcoin:?lno=$offer", tapLink(offer))
        assertEquals(offer, Bip321.parse(tapLink(offer)).offer)
    }
}
