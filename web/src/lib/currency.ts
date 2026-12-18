// How each fiat currency is written where it is used: its sign, the side it goes on and
// whether a space sits between. `#` is the number: "$#" is $100, "# zł" is 100 zł.
//
// Based on CLDR's home locales (en-US for USD, pl-PL for PLN, …), not on the browser's
// language, which would write "PLN 100" in an English browser. Where CLDR only has the code
// or everyday use differs (R100, 100₮, N$100), the everyday form is used. Currencies whose
// sign is in Arabic or Hebrew script get the Latin form used locally (SR, KD, Dh): a
// right-to-left sign would change the order of the digits next to it. In those scripts the
// sign ends up left of the number, so it goes in front here.
const PATTERNS: Record<string, string> = {
  // Europe
  ALL: "# Lekë", BAM: "# KM", BGN: "# лв.", BYN: "# Br", CHF: "Fr. #", CZK: "# Kč", DKK: "# kr.",
  EUR: "€#", GBP: "£#", GGP: "£#", GIP: "£#", HRK: "# kn", HUF: "# Ft", IMP: "£#", ISK: "# kr.",
  JEP: "£#", MDL: "# lei", MKD: "# ден.", NOK: "# kr", PLN: "# zł", RON: "# lei", RSD: "# din.",
  RUB: "# ₽", SEK: "# kr", TRY: "₺#", UAH: "# ₴",
  // North and Central America, Caribbean
  ANG: "NAf. #", AWG: "Afl. #", BBD: "$#", BMD: "$#", BSD: "$#", BZD: "$#", CAD: "$#", CRC: "₡#",
  CUP: "$#", DOP: "RD$#", GTQ: "Q#", HNL: "L #", HTG: "# G", JMD: "$#", KYD: "$#", MLC: "# MLC",
  MXN: "$#", NIO: "C$#", PAB: "B/. #", SVC: "₡#", TTD: "$#", USD: "$#", XCD: "$#", XCG: "Cg #",
  // South America
  ARS: "$ #", BOB: "Bs #", BRL: "R$ #", CLP: "$#", COP: "$ #", FKP: "£#", GYD: "$#", PEN: "S/ #",
  PYG: "₲ #", SRD: "$ #", UYU: "$ #", VEF: "Bs.F #", VES: "Bs. #",
  // Asia
  AFN: "Afs #", AMD: "# ֏", AZN: "# ₼", BDT: "#৳", BND: "$#", BTN: "Nu. #", CNY: "¥#", GEL: "# ₾",
  HKD: "HK$#", IDR: "Rp #", ILS: "₪#", INR: "₹#", IRR: "Rls #", IRT: "# Toman", JPY: "¥#",
  KGS: "# сом", KHR: "#៛", KPW: "₩#", KRW: "₩#", KZT: "# ₸", LAK: "₭#", LKR: "Rs. #", MMK: "# K",
  MNT: "#₮", MOP: "MOP$#", MVR: "Rf #", MYR: "RM#", NPR: "Rs #", PHP: "₱#", PKR: "Rs #",
  SGD: "$#", THB: "฿#", TJS: "# смн", TMT: "# m", TWD: "NT$#", UZS: "# soʻm", VND: "# ₫",
  // Middle East
  AED: "Dh #", BHD: "BD #", IQD: "ID #", JOD: "JD #", KWD: "KD #", LBP: "LL #", OMR: "RO #",
  QAR: "QR #", SAR: "SR #", SYP: "LS #", YER: "YRl #",
  // Africa
  AOA: "# Kz", BIF: "# FBu", BWP: "P#", CDF: "# FC", CVE: "# Esc", DJF: "# Fdj", DZD: "# DA",
  EGP: "E£#", ERN: "Nfk #", ETB: "Br #", GHS: "GH₵#", GMD: "D#", GNF: "# FG", KES: "KSh #",
  KMF: "# FC", LRD: "L$#", LSL: "M#", LYD: "LD #", MAD: "# DH", MGA: "# Ar", MRU: "# UM",
  MUR: "Rs #", MWK: "MK#", MZN: "# MT", NAD: "N$#", NGN: "₦#", RWF: "RF #", SCR: "SR #",
  SDG: "LS #", SHP: "£#", SLE: "Le #", SLL: "Le #", SOS: "Sh.So. #", SSP: "£#", STN: "# Db",
  SZL: "E#", TND: "# DT", TZS: "TSh #", UGX: "USh #", XAF: "# FCFA", XOF: "# FCFA", ZAR: "R#",
  ZMW: "K#", ZWG: "ZiG #",
  // Oceania
  AUD: "$#", FJD: "$#", NZD: "$#", PGK: "K#", SBD: "$#", TOP: "T$#", VUV: "# VT", WST: "WS$#",
  XPF: "# FCFP",
};

/** Currencies with a sign of their own in the table. */
export const KNOWN_CURRENCIES = Object.keys(PATTERNS);

/** `symbol`: "$100", "100 zł". `code`: "USD 100", "100 PLN", on the currency's usual side. */
export type FiatFormat = "symbol" | "code";

const NBSP = "\u00a0";

/** The pattern for `code`, or null when it has no sign of its own here. */
function pattern(code: string, locale?: string): string | null {
  const own = PATTERNS[code];
  if (!own) return null;
  // One currency, several habits: the euro goes where the reader's language puts it
  // (€100 in English, 100 € in German or French).
  if (code === "EUR") {
    const parts = new Intl.NumberFormat(locale, { style: "currency", currency: code }).formatToParts(1);
    const sign = parts.findIndex((p) => p.type === "currency");
    const number = parts.findIndex((p) => p.type === "integer");
    const space = parts.slice(Math.min(sign, number), Math.max(sign, number)).some((p) => p.type === "literal" && /\s/.test(p.value));
    return sign < number ? `€${space ? " " : ""}#` : `#${space ? " " : ""}€`;
  }
  // Canada and Switzerland write it after the number in French.
  if ((code === "CAD" || code === "CHF") && new Intl.NumberFormat(locale).resolvedOptions().locale.startsWith("fr")) {
    return `# ${own.replace("#", "").trim()}`;
  }
  return own;
}

/** The currency's sign ("€", "zł", "R$"), or its code when it has none here. */
export function currencySymbol(code: string): string {
  return PATTERNS[code]?.replace("#", "").trim() ?? code;
}

/** Codes that do not start with the country that uses them (Cuba's MLC is not Mali's). */
const FLAG_COUNTRY: Record<string, string> = { ANG: "CW", MLC: "CU", XCG: "CW" };

/**
 * The flag of the currency's country: ISO 4217 codes start with its ISO 3166 code (EUR gives
 * the EU flag). Null for currencies several countries share (XOF, XCD, …).
 */
export function currencyFlag(code: string): string | null {
  const country = FLAG_COUNTRY[code] ?? code.slice(0, 2);
  if (!/^[A-WYZ][A-Z]$/.test(country)) return null;
  return String.fromCodePoint(...[...country].map((c) => 0x1f1e6 + c.charCodeAt(0) - 65));
}

/** How many decimals the currency has (USD 2, JPY 0). */
function decimals(code: string): number {
  try {
    return new Intl.NumberFormat("en", { style: "currency", currency: code }).resolvedOptions().maximumFractionDigits ?? 2;
  } catch {
    return 2;
  }
}

/**
 * `value` in `code`, the way that currency is written; digits are grouped as in the browser's
 * language. `maxDecimals` limits the decimals (by default the currency's own), `sign` replaces
 * the currency's sign.
 */
export function formatCurrency(
  value: number,
  code: string,
  opts: { format: FiatFormat; maxDecimals?: number; sign?: string; locale?: string },
): string {
  const own = decimals(code);
  const max = opts.maxDecimals ?? own;
  const number = new Intl.NumberFormat(opts.locale, {
    minimumFractionDigits: Math.min(own, max),
    maximumFractionDigits: max,
  }).format(Math.abs(value));
  const p = pattern(code, opts.locale);
  let out: string;
  if (opts.format === "symbol" && p) {
    out = opts.sign ? p.replace(currencySymbol(code), () => opts.sign!) : p;
  } else {
    out = p && !p.startsWith("#") ? `${code} #` : `# ${code}`;
  }
  return (value < 0 ? "-" : "") + out.replaceAll(" ", NBSP).replace("#", () => number);
}
