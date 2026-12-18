package net.allod.wallet

import net.allod.wallet.ui.countdown
import org.junit.Assert.assertEquals
import org.junit.Test

class CountdownTest {
    @Test fun timeLeftOfAnInvoice() {
        assertEquals("0:09", countdown(9))
        assertEquals("59:42", countdown(59 * 60 + 42))
        assertEquals("1:00:00", countdown(3600))
        assertEquals("23:59:41", countdown(86_400 - 19))
        assertEquals("47:59:59", countdown(2 * 86_400 - 1))
        assertEquals("7 days", countdown(7 * 86_400))
    }
}
