package net.allod.wallet

import android.nfc.cardemulation.HostApduService
import android.os.Bundle
import android.os.SystemClock
import net.allod.wallet.pay.Ndef
import net.allod.wallet.pay.Type4Tag

/** The link this phone gives to readers: set only while a code to be paid is on screen. */
object TapTag {
    @Volatile
    var message: ByteArray? = null
        private set

    private var onRead: () -> Unit = {}
    private var hiddenAt = 0L

    fun show(link: String, onRead: () -> Unit) {
        this.onRead = onRead
        message = Ndef.uri(link)
    }

    fun hide() {
        message = null
        onRead = {}
        hiddenAt = SystemClock.elapsedRealtime()
    }

    fun wasRead() = onRead()

    /**
     * Shown now, or until a moment ago: Android pauses the app, which hides the code, right
     * before it hands over a tag it read.
     */
    fun justShown() = message != null || hiddenAt > 0 && SystemClock.elapsedRealtime() - hiddenAt < 1000
}

/**
 * Host card emulation: Android passes on what a reader asks the NFC Forum tag application. With no
 * code on screen there is no tag, so nobody learns an address from a phone in a pocket.
 */
class TapService : HostApduService() {
    private val tag = Type4Tag({ TapTag.message }, TapTag::wasRead)

    override fun processCommandApdu(commandApdu: ByteArray, extras: Bundle?): ByteArray = tag.process(commandApdu)

    override fun onDeactivated(reason: Int) = tag.reset()
}
