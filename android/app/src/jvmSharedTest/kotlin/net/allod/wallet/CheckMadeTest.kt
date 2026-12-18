package net.allod.wallet

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** Offers the wallet made are checked before a payer sees them. */
class CheckMadeTest {
    private val wallet = WalletEntry("w", "Main", "nostr+walletconnect://x", network = "bitcoin", lud16 = null)

    // 21,000 sats, "Payment"; and one without an amount or description.
    private val fixed = "lno1pqzqzsr0gq9qw5rp09kk2mn5zcssyqqpqgpsgpgxquyqjzstpsxsurcszyfpx9q4zct3sxg6rvwp68sl"
    private val open = "lno1zcssyqqpqgpsgpgxquyqjzstpsxsurcszyfpx9q4zct3sxg6rvwp68sl"

    @Test
    fun offerMustBeForTheAmountAskedFor() {
        assertEquals(21_000_000L, checkMadeOffer(wallet, fixed, 21_000, "Payment").amountMsat)
        assertThrows(IllegalStateException::class.java) { checkMadeOffer(wallet, fixed, 2_100, "Payment") }
        assertThrows(IllegalStateException::class.java) { checkMadeOffer(wallet, fixed) }
        assertThrows("a wallet that ignores the amount", IllegalStateException::class.java) { checkMadeOffer(wallet, open, 21_000, "Payment") }
        assertEquals(null, checkMadeOffer(wallet, open).amountMsat)
    }

    @Test
    fun offerMustCarryTheDescriptionAndNetwork() {
        assertThrows(IllegalStateException::class.java) { checkMadeOffer(wallet, fixed, 21_000, "Coffee") }
        assertThrows(IllegalStateException::class.java) { checkMadeOffer(wallet.copy(network = "signet"), fixed, 21_000, "Payment") }
    }
}
