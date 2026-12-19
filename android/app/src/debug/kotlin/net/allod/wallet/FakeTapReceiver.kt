package net.allod.wallet

import android.content.BroadcastReceiver
import android.content.Intent
import android.nfc.NfcAdapter
import net.allod.wallet.pay.Type4Tag
import net.allod.wallet.pay.tapped

/**
 * Reads the code on Receive as a payer's phone would over NFC, for testing with one phone:
 * `adb shell am broadcast -n me.allod.debug/net.allod.wallet.FakeTapReceiver` prints the link.
 * Everything but the radio and Android's routing is the real thing.
 */
class FakeTapReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val tag = Type4Tag({ TapTag.message }, TapTag::wasRead)
        fun send(vararg command: Int): ByteArray {
            val answer = tag.process(ByteArray(command.size) { command[it].toByte() })
            check(answer.size >= 2 && answer[answer.size - 2] == 0x90.toByte()) {
                if (NfcAdapter.getDefaultAdapter(context)?.isEnabled != true) "no tag: NFC is off"
                else "no tag: is Receive open, with a code?"
            }
            return answer.copyOfRange(0, answer.size - 2)
        }
        resultData = runCatching {
            send(0, 0xA4, 4, 0, 7, 0xD2, 0x76, 0, 0, 0x85, 1, 1)
            send(0, 0xA4, 0, 0x0C, 2, 0xE1, 4)
            val size = send(0, 0xB0, 0, 0, 2).let { ((it[0].toInt() and 0xff) shl 8) or (it[1].toInt() and 0xff) }
            var message = ByteArray(0)
            while (message.size < size) {
                val at = 2 + message.size
                message += send(0, 0xB0, at ushr 8, at and 0xff, minOf(255, size - message.size))
            }
            tapped(message)
        }.getOrElse { it.message }
    }
}
