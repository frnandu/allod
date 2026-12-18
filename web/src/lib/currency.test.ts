import { afterEach, describe, expect, it } from "vitest";
import { currencyFlag, currencySymbol, formatCurrency, KNOWN_CURRENCIES } from "./currency";
import { fiat, money, setFiatFormat, setOwnCurrency } from "./format";

/** Every currency the node's rate sources (Yadio, CoinGecko, blockchain.info) quote, December 2026. */
const OFFERED =
  "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BHD BIF BMD BND BOB BRL BSD BTN BWP BYN BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FKP GBP GEL GGP GHS GIP GMD GNF GTQ HKD HNL HRK HTG HUF IDR ILS IMP INR IQD IRR IRT ISK JEP JMD JOD JPY KES KGS KMF KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MLC MMK MNT MOP MRU MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SDG SEK SGD SHP SLE SYP SZL THB TJS TMT TND TRY TTD TWD TZS UAH UGX USD UYU UZS VEF VES VND XAF XCD XCG XOF XPF XPT YER ZAR ZMW".split(
    " ",
  );

const write = (code: string, format: "symbol" | "code" = "symbol", locale = "en-US") =>
  formatCurrency(100, code, { format, maxDecimals: 0, locale }).replaceAll("\u00a0", " ");

describe("currency formatting", () => {
  afterEach(() => {
    setFiatFormat("symbol");
    setOwnCurrency("USD");
  });

  it("knows a sign for every currency the node offers", () => {
    // XPT is platinum, not money.
    expect(OFFERED.filter((c) => c !== "XPT" && !KNOWN_CURRENCIES.includes(c))).toEqual([]);
    // MLC (Cuba's card money) has only its letters.
    expect(KNOWN_CURRENCIES.filter((c) => currencySymbol(c) === c)).toEqual(["MLC"]);
  });

  it("has one number per pattern and no right-to-left signs, which would reorder digits", () => {
    for (const code of KNOWN_CURRENCIES) {
      expect(write(code).match(/100/g), code).toHaveLength(1);
      expect(write(code), code).not.toMatch(/[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufeff#]/);
    }
  });

  it.each([
    ["USD", "$100", "USD 100"],
    ["GBP", "£100", "GBP 100"],
    ["PLN", "100 zł", "100 PLN"],
    ["CZK", "100 Kč", "100 CZK"],
    ["SEK", "100 kr", "100 SEK"],
    ["BRL", "R$ 100", "BRL 100"],
    ["CHF", "Fr. 100", "CHF 100"],
    ["JPY", "¥100", "JPY 100"],
    ["VND", "100 ₫", "100 VND"],
    ["ZAR", "R100", "ZAR 100"],
    ["SAR", "SR 100", "SAR 100"],
    ["XOF", "100 FCFA", "100 XOF"],
  ])("writes %s as %s or %s, whatever the browser's language", (code, symbol, iso) => {
    for (const locale of ["en-US", "de-DE", "pl-PL"]) {
      expect(write(code, "symbol", locale)).toBe(symbol);
      expect(write(code, "code", locale)).toBe(iso);
    }
  });

  it("puts the euro where the reader's language does", () => {
    expect(write("EUR", "symbol", "en-IE")).toBe("€100");
    expect(write("EUR", "symbol", "de-DE")).toBe("100 €");
    expect(write("EUR", "symbol", "fr-FR")).toBe("100 €");
    expect(write("EUR", "symbol", "nl-NL")).toBe("€ 100");
    expect(write("EUR", "code", "de-DE")).toBe("100 EUR");
    expect(write("CAD", "symbol", "fr-CA")).toBe("100 $");
    expect(write("CAD", "symbol", "en-CA")).toBe("$100");
  });

  it("keeps the currency's decimals, the minus in front, and codes it does not know", () => {
    const f = (v: number, code: string) => formatCurrency(v, code, { format: "symbol", locale: "en-US" }).replaceAll("\u00a0", " ");
    expect(f(1234.5, "USD")).toBe("$1,234.50");
    expect(f(1234.5, "PLN")).toBe("1,234.50 zł");
    expect(f(1234, "JPY")).toBe("¥1,234");
    expect(f(-5, "USD")).toBe("-$5.00");
    expect(f(5, "XPT")).toMatch(/^5(\.00)? XPT$/);
  });

  it("has the flag of the currency's country, and none for shared currencies", () => {
    expect(currencyFlag("PLN")).toBe("🇵🇱");
    expect(currencyFlag("EUR")).toBe("🇪🇺");
    expect(currencyFlag("MLC")).toBe("🇨🇺");
    expect(currencyFlag("XOF")).toBeNull();
  });

  it("follows the owner's format, and tells US dollars from the owner's own $", () => {
    const rate = { currency: "PLN", btc_price: 400_000 };
    expect(fiat(1e11, rate)).toBe("400,000\u00a0zł");
    expect(fiat(1e6, rate)).toBe("4.00\u00a0zł");
    setFiatFormat("code");
    expect(fiat(1e11, rate)).toBe("400,000\u00a0PLN");
    expect(money(12.34, "USD")).toBe("USD\u00a012.34");
    setFiatFormat("symbol");
    expect(money(12.34, "USD")).toBe("$12.34");
    setOwnCurrency("MXN");
    expect(money(12.34, "USD")).toBe("US$12.34");
    expect(money(12.34, "MXN")).toBe("$12.34");
  });
});
