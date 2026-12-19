package net.allod.wallet.ui

import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.unit.Density
import kotlin.test.AfterTest
import kotlin.test.BeforeTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import net.allod.wallet.BalanceView
import net.allod.wallet.Fiat

/** In which unit an amount that is already known shows. */
class AmountInputTest {
    @BeforeTest
    fun rates() {
        Fiat.currency.value = "EUR"
        Fiat.rates.value = mapOf("EUR" to 90_000.0)
    }

    @AfterTest
    fun reset() {
        Fiat.currency.value = null
        Fiat.rates.value = emptyMap()
        BalanceView.mode.value = BalanceView.Mode.SATS
    }

    /** What the field reports as fiat for a given amount, and every change of the sats. */
    private fun open(sats: Long): Pair<String?, List<Long?>> {
        var fiat: String? = "not reported"
        val changes = mutableListOf<Long?>()
        val scene = ImageComposeScene(720, 600, Density(2f)) {
            AllodTheme { AmountInput(sats, { changes += it }, onFiat = { fiat = it }) }
        }
        repeat(5) { scene.render(it * 16_000_000L) }
        // A new rate must not change the amount either.
        Fiat.rates.value = mapOf("EUR" to 80_000.0)
        repeat(5) { scene.render((5 + it) * 16_000_000L) }
        scene.close()
        return fiat to changes
    }

    @Test
    fun followsTheUnitChosenOnHomeAndKeepsTheSats() {
        BalanceView.mode.value = BalanceView.Mode.FIAT
        val (fiat, changes) = open(5_555)
        assertEquals(Fiat.format(5.0, "EUR"), fiat)
        assertEquals(emptyList(), changes)

        BalanceView.mode.value = BalanceView.Mode.SATS
        assertNull(open(5_555).first)
    }

    @Test
    fun anAmountNobodyEnteredIsWrittenAsHomeDoes() {
        assertNull(BalanceView.fiat(5_555))
        BalanceView.mode.value = BalanceView.Mode.FIAT
        assertEquals(Fiat.format(5.0, "EUR"), BalanceView.fiat(5_555))
        assertNull(BalanceView.fiat(null))
        // Not "€0.00" for something that does cost a little.
        assertNull(BalanceView.fiat(5))
        assertNull(open(5).first)
        Fiat.currency.value = null
        assertNull(BalanceView.fiat(5_555))
    }
}
