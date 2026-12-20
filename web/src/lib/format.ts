// Amount and time formatting. Amounts are millisatoshis internally (SPEC §6.1).

import { useSyncExternalStore } from "react";
import { currencySymbol, formatCurrency, type FiatFormat } from "./currency";

/**
 * How bitcoin amounts are written (Settings → Display → Bitcoin unit): `sats`
 * ("21,000 sats") or `bip177` ("₿21,000": BIP 177 calls the smallest unit bitcoin).
 * Stored on the node; this browser keeps a copy so the first paint is already right.
 */
export type BitcoinUnit = "sats" | "bip177";

const UNIT_KEY = "allod.bitcoin_unit";
let unit: BitcoinUnit = readStoredUnit();
const unitListeners = new Set<() => void>();

function readStoredUnit(): BitcoinUnit {
  try {
    return localStorage.getItem(UNIT_KEY) === "bip177" ? "bip177" : "sats";
  } catch {
    return "sats";
  }
}

export function bitcoinUnit(): BitcoinUnit {
  return unit;
}

export function setBitcoinUnit(next: BitcoinUnit) {
  if (next === unit) return;
  unit = next;
  try {
    localStorage.setItem(UNIT_KEY, next);
  } catch {
    // Private mode: the node's setting still applies once loaded.
  }
  unitListeners.forEach((l) => l());
}

/** The current unit; re-renders when it changes. */
export function useBitcoinUnit(): BitcoinUnit {
  return useSyncExternalStore(
    (l) => {
      unitListeners.add(l);
      return () => unitListeners.delete(l);
    },
    () => unit,
  );
}

const FIAT_FORMAT_KEY = "allod.fiat_format";
const FIAT_CURRENCY_KEY = "allod.fiat_currency";
let fiatFormatNow: FiatFormat = readStored(FIAT_FORMAT_KEY) === "code" ? "code" : "symbol";
let ownCurrency: string | null = readStored(FIAT_CURRENCY_KEY);
const fiatListeners = new Set<() => void>();

function readStored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function store(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Private mode: the node's setting still applies once loaded.
  }
}

/**
 * Whether fiat amounts carry the currency's sign ("$100", "100 zł") or its code ("USD 100",
 * "100 PLN"): Settings → Display → Fiat currency. Kept on the node, copied here like the unit.
 */
export function setFiatFormat(next: FiatFormat) {
  if (next === fiatFormatNow) return;
  fiatFormatNow = next;
  store(FIAT_FORMAT_KEY, next);
  fiatListeners.forEach((l) => l());
}

/** The current fiat format; re-renders when it changes. */
export function useFiatFormat(): FiatFormat {
  return useSyncExternalStore(
    (l) => {
      fiatListeners.add(l);
      return () => fiatListeners.delete(l);
    },
    () => fiatFormatNow,
  );
}

/** The owner's display currency, so that prices in US dollars can be told apart from it. */
export function setOwnCurrency(code: string) {
  if (code === ownCurrency) return;
  ownCurrency = code;
  store(FIAT_CURRENCY_KEY, code);
}

/**
 * An amount of fiat money in the owner's format. US dollars are "US$" for an owner whose own
 * currency is also written "$" (pesos, Canadian dollars, …).
 */
export function money(value: number, currency: string, maxDecimals?: number): string {
  const ambiguous = currency === "USD" && ownCurrency != null && ownCurrency !== "USD" && currencySymbol(ownCurrency) === "$";
  return formatCurrency(value, currency, { format: fiatFormatNow, maxDecimals, sign: ambiguous ? "US$" : undefined });
}

/** The unit's name in labels: "Amount (sats)" or "Amount (₿)". */
export function unitLabel(): string {
  return unit === "bip177" ? "₿" : "sats";
}

/** The unit as a word in a sentence: "paid in sats" or "paid in bitcoin". */
export function unitWord(): string {
  return unit === "bip177" ? "bitcoin" : "sats";
}

/** Whole sats with their unit: "21,000 sats" or "₿21,000". */
export function satAmount(value: number | null | undefined, opts?: { sign?: "+" | "-" | "~" }): string {
  if (value == null) return "—";
  const n = Math.floor(value).toLocaleString();
  const sign = opts?.sign ?? "";
  return unit === "bip177" ? `${sign}₿${n}` : `${sign}${n} sats`;
}

/** Millisats as whole sats with their unit: "21,000 sats" or "₿21,000". */
export function msatAmount(value: number | null | undefined, opts?: { sign?: "+" | "-" | "~" }): string {
  return value == null ? "—" : satAmount(Math.floor(value / 1000), opts);
}

/** The bare number of whole sats ("21,000"), for places that write the unit apart. */
export function sats(msat: number | null | undefined): string {
  if (msat == null) return "—";
  return Math.floor(msat / 1000).toLocaleString();
}

export function fiat(msat: number | null | undefined, rate?: { currency: string; btc_price?: number }): string | null {
  if (msat == null || !rate?.btc_price || rate.currency === "none") return null;
  const value = (msat / 1e11) * rate.btc_price;
  return money(value, rate.currency, value < 10 ? 2 : 0);
}

export function ago(unix: number | null | undefined): string {
  if (!unix) return "";
  const s = Math.floor(Date.now() / 1000) - unix;
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return new Date(unix * 1000).toLocaleDateString();
}

export function dateTime(unix: number | null | undefined): string {
  return unix ? new Date(unix * 1000).toLocaleString() : "—";
}

/** Parses a sats input ("21,000" -> 21000). */
export function parseSats(input: string): number | null {
  const v = Number(input.replace(/[\s,_]/g, ""));
  return Number.isFinite(v) && v > 0 ? Math.floor(v) : null;
}

/** Parses a limit in sats, where 0 counts ("none at all"); `null` if empty or no number. */
export function parseSatsLimit(input: string): number | null {
  const digits = input.replace(/[\s,_]/g, "");
  return /^\d+$/.test(digits) && Number.isSafeInteger(Number(digits)) ? Number(digits) : null;
}

/**
 * The most whole sats a balance can send over Lightning: the node keeps the routing fee's
 * limit aside first (`fee_reserve_msat` in allod-core: 1 %, at least 10 sats, or the
 * payer's own limit), because the fee comes on top of the amount.
 */
export function maxSendSats(balanceMsat: number, maxFeeSats?: number | null): number {
  const left = maxFeeSats != null ? balanceMsat - maxFeeSats * 1000 : Math.min(balanceMsat - 10_000, Math.floor((balanceMsat * 100) / 101));
  return Math.max(0, Math.floor(left / 1000));
}
