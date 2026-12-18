package net.allod.wallet

import java.text.DecimalFormat
import java.text.NumberFormat
import java.util.Locale

/**
 * How each fiat currency is written where it is used: its sign, the side it goes on and whether
 * a space sits between. `#` is the number: "$#" is $100, "# zł" is 100 zł. The same table as the
 * web UI's `web/src/lib/currency.ts` (CurrencySignsTest compares them), where its choices are
 * explained.
 */
object CurrencySigns {
    val PATTERNS: Map<String, String> = mapOf(
      // Europe
      "ALL" to "# Lekë", "BAM" to "# KM", "BGN" to "# лв.", "BYN" to "# Br", "CHF" to "Fr. #", "CZK" to "# Kč", "DKK" to "# kr.",
      "EUR" to "€#", "GBP" to "£#", "GGP" to "£#", "GIP" to "£#", "HRK" to "# kn", "HUF" to "# Ft", "IMP" to "£#", "ISK" to "# kr.",
      "JEP" to "£#", "MDL" to "# lei", "MKD" to "# ден.", "NOK" to "# kr", "PLN" to "# zł", "RON" to "# lei", "RSD" to "# din.",
      "RUB" to "# ₽", "SEK" to "# kr", "TRY" to "₺#", "UAH" to "# ₴",
      // North and Central America, Caribbean
      "ANG" to "NAf. #", "AWG" to "Afl. #", "BBD" to "$#", "BMD" to "$#", "BSD" to "$#", "BZD" to "$#", "CAD" to "$#", "CRC" to "₡#",
      "CUP" to "$#", "DOP" to "RD$#", "GTQ" to "Q#", "HNL" to "L #", "HTG" to "# G", "JMD" to "$#", "KYD" to "$#", "MLC" to "# MLC",
      "MXN" to "$#", "NIO" to "C$#", "PAB" to "B/. #", "SVC" to "₡#", "TTD" to "$#", "USD" to "$#", "XCD" to "$#", "XCG" to "Cg #",
      // South America
      "ARS" to "$ #", "BOB" to "Bs #", "BRL" to "R$ #", "CLP" to "$#", "COP" to "$ #", "FKP" to "£#", "GYD" to "$#", "PEN" to "S/ #",
      "PYG" to "₲ #", "SRD" to "$ #", "UYU" to "$ #", "VEF" to "Bs.F #", "VES" to "Bs. #",
      // Asia
      "AFN" to "Afs #", "AMD" to "# ֏", "AZN" to "# ₼", "BDT" to "#৳", "BND" to "$#", "BTN" to "Nu. #", "CNY" to "¥#", "GEL" to "# ₾",
      "HKD" to "HK$#", "IDR" to "Rp #", "ILS" to "₪#", "INR" to "₹#", "IRR" to "Rls #", "IRT" to "# Toman", "JPY" to "¥#",
      "KGS" to "# сом", "KHR" to "#៛", "KPW" to "₩#", "KRW" to "₩#", "KZT" to "# ₸", "LAK" to "₭#", "LKR" to "Rs. #", "MMK" to "# K",
      "MNT" to "#₮", "MOP" to "MOP$#", "MVR" to "Rf #", "MYR" to "RM#", "NPR" to "Rs #", "PHP" to "₱#", "PKR" to "Rs #",
      "SGD" to "$#", "THB" to "฿#", "TJS" to "# смн", "TMT" to "# m", "TWD" to "NT$#", "UZS" to "# soʻm", "VND" to "# ₫",
      // Middle East
      "AED" to "Dh #", "BHD" to "BD #", "IQD" to "ID #", "JOD" to "JD #", "KWD" to "KD #", "LBP" to "LL #", "OMR" to "RO #",
      "QAR" to "QR #", "SAR" to "SR #", "SYP" to "LS #", "YER" to "YRl #",
      // Africa
      "AOA" to "# Kz", "BIF" to "# FBu", "BWP" to "P#", "CDF" to "# FC", "CVE" to "# Esc", "DJF" to "# Fdj", "DZD" to "# DA",
      "EGP" to "E£#", "ERN" to "Nfk #", "ETB" to "Br #", "GHS" to "GH₵#", "GMD" to "D#", "GNF" to "# FG", "KES" to "KSh #",
      "KMF" to "# FC", "LRD" to "L$#", "LSL" to "M#", "LYD" to "LD #", "MAD" to "# DH", "MGA" to "# Ar", "MRU" to "# UM",
      "MUR" to "Rs #", "MWK" to "MK#", "MZN" to "# MT", "NAD" to "N$#", "NGN" to "₦#", "RWF" to "RF #", "SCR" to "SR #",
      "SDG" to "LS #", "SHP" to "£#", "SLE" to "Le #", "SLL" to "Le #", "SOS" to "Sh.So. #", "SSP" to "£#", "STN" to "# Db",
      "SZL" to "E#", "TND" to "# DT", "TZS" to "TSh #", "UGX" to "USh #", "XAF" to "# FCFA", "XOF" to "# FCFA", "ZAR" to "R#",
      "ZMW" to "K#", "ZWG" to "ZiG #",
      // Oceania
      "AUD" to "$#", "FJD" to "$#", "NZD" to "$#", "PGK" to "K#", "SBD" to "$#", "TOP" to "T$#", "VUV" to "# VT", "WST" to "WS$#",
      "XPF" to "# FCFP",
    )

    /** Countries that write 100 €, whatever language the phone is in. */
    private val EURO_AFTER = setOf(
        "AD", "AL", "BA", "BG", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GR", "HR", "HU", "IS", "IT", "LT", "LU", "LV",
        "MC", "ME", "MK", "NO", "PL", "PT", "RO", "RS", "SE", "SI", "SK", "SM", "UA", "VA", "XK",
    )

    /**
     * The country of the phone's SIM card, read at start and when Home refreshes. A phone set to
     * English often says UK or US as its region wherever it is used, so this goes first.
     */
    @Volatile var simCountry: String? = null

    /** The currency's sign ("€", "zł", "R$"), or its code when it has none here. */
    fun sign(code: String): String = PATTERNS[code]?.replace("#", "")?.trim() ?: code

    private fun pattern(code: String, locale: Locale): String? {
        val own = PATTERNS[code] ?: return null
        return when {
            // One currency, several habits: the euro goes where the phone's country puts it.
            code == "EUR" -> euro(locale)
            // Canada and Switzerland write it after the number in French.
            (code == "CAD" || code == "CHF") && locale.language == "fr" -> "# ${sign(code)}"
            else -> own
        }
    }

    /**
     * 100 € in Germany or Poland, €100 in Ireland, € 100 in the Netherlands: by the SIM card's
     * country, else the phone's region, else (outside Europe) the phone's language.
     */
    private fun euro(locale: Locale): String {
        for (country in listOfNotNull(simCountry, locale.country)) when (country) {
            in EURO_AFTER -> return "# €"
            "IE", "MT" -> return "€#"
            "NL", "AT" -> return "€ #"
            "BE" -> return if (locale.language == "nl") "€ #" else "# €"
        }
        val p = (NumberFormat.getCurrencyInstance(locale) as? DecimalFormat)?.toPattern()?.substringBefore(';') ?: return "€#"
        val sign = p.indexOf('¤')
        val digits = p.indexOfFirst { it == '#' || it == '0' }
        if (sign < 0 || digits < 0) return "€#"
        val between = if (sign < digits) p.substring(sign, digits) else p.substring(p.indexOfLast { it == '#' || it == '0' }, sign)
        val space = if (between.any { it.isWhitespace() || it == '\u00A0' || it == '\u202F' }) " " else ""
        return if (sign < digits) "€$space#" else "#$space€"
    }

    /**
     * `number` (already formatted) with the currency's sign, or with its code on the same side:
     * "$100" or "USD 100", "100 zł" or "100 PLN". The space never breaks across lines.
     */
    fun write(number: String, code: String, asCode: Boolean, locale: Locale = Num.locale()): String {
        val p = pattern(code, locale)
        val out = if (p != null && !asCode) p else if (p != null && !p.startsWith("#")) "$code #" else "# $code"
        return out.replace(' ', '\u00A0').replace("#", number)
    }

    /**
     * Whether `code`'s sign could be read as another currency next to amounts in `own` (the
     * chosen currency): "$5.00" for an offer priced in Canadian dollars. Dollars and pounds
     * without a country mean USD and GBP, unless the owner's own currency has that sign.
     */
    fun ambiguous(code: String, own: String?): Boolean {
        if (code == own) return false
        val sign = sign(code)
        if (own != null && sign(own) == sign) return true
        return code != "USD" && code != "GBP" && PATTERNS.keys.any { it != code && sign(it) == sign }
    }
}
