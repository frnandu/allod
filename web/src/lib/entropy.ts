// The browser's contribution to a new recovery phrase (allod-keys `entropy.rs`).
//
//   client = SHA-256("allod/seed-client/v1" ‖ random ‖ timings ‖ throws)
//   phrase = BIP39(SHA-256("allod/seed/v1" ‖ os ‖ client)[..16])
//
// `random` is this browser's own generator (another machine than the server), `timings`
// hashes when and where the pointer, touch and keys moved during setup (never which key),
// `throws` is the canonical form of dice or coin throws the owner entered ("" if none).
// The hash is at least as unpredictable as its strongest input: none of these can make
// the phrase weaker than the server's OS bytes alone.
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, hexToBytes } from "@noble/hashes/utils.js";

const CLIENT_TAG = "allod/seed-client/v1";
const SEED_TAG = "allod/seed/v1";
const TARGET_BITS = 128;

export type ThrowKind = "d6" | "coin";

export interface Contribution {
  random: string;
  timings: string;
  throws: string;
}

export interface SeedSources {
  os: string;
  client?: string;
}

// ---- input timings ---------------------------------------------------------------

let hasher: ReturnType<typeof sha256.create> | null = null;
let events = 0;

function record(e: Event) {
  if (!hasher) return;
  const p = e as Partial<PointerEvent & TouchEvent>;
  const touch = p.touches?.[0];
  const x = touch?.clientX ?? p.clientX ?? 0;
  const y = touch?.clientY ?? p.clientY ?? 0;
  // When and where, plus the event type; never key values (restore phrases are typed here).
  const row = new Float64Array([performance.now(), e.timeStamp, x, y, e.type.length]);
  hasher.update(new Uint8Array(row.buffer));
  events++;
}

const KINDS = ["pointermove", "pointerdown", "pointerup", "touchmove", "keydown", "keyup", "wheel", "scroll"];

let listening = false;

/** Starts hashing input timings; returns a function that stops listening (what was
 *  recorded stays, and a later start adds to it). */
export function startTimingCollection(): () => void {
  hasher ??= sha256.create();
  if (!listening) {
    listening = true;
    for (const k of KINDS) window.addEventListener(k, record, { passive: true, capture: true });
  }
  return () => {
    listening = false;
    for (const k of KINDS) window.removeEventListener(k, record, { capture: true });
  };
}

/** SHA-256 of the timings recorded so far; zeros when nothing was recorded. */
export function timingDigest(): Uint8Array {
  if (!hasher || events === 0) return new Uint8Array(32);
  return hasher.clone().digest();
}

/** How many input events went into [`timingDigest`]. */
export function timingEvents(): number {
  return events;
}

// ---- dice and coins --------------------------------------------------------------

export function faces(kind: ThrowKind): number {
  return kind === "d6" ? 6 : 2;
}

/** Throws needed for 128 bits: 50 dice, 128 coins. */
export function needed(kind: ThrowKind): number {
  return Math.ceil(TARGET_BITS / Math.log2(faces(kind)));
}

/** Throws as typed: dice `1`–`6`, coins `H`/`T` or `1`/`0`; spaces, commas, dashes ignored. */
export function parseThrows(kind: ThrowKind, input: string): { values: string; error?: string } {
  let values = "";
  for (const raw of input) {
    if (/\s|,|-/.test(raw)) continue;
    const c = raw.toUpperCase();
    if (kind === "d6" && c >= "1" && c <= "6") values += c;
    else if (kind === "coin" && (c === "H" || c === "1")) values += "H";
    else if (kind === "coin" && (c === "T" || c === "0")) values += "T";
    else return { values, error: kind === "d6" ? "Dice throws are digits 1 to 6." : "Coin throws are H or T." };
  }
  return { values };
}

export function throwBits(kind: ThrowKind, values: string): number {
  return values.length * Math.log2(faces(kind));
}

export function canonicalThrows(kind: ThrowKind, values: string): string {
  return values ? `${kind}:${values}` : "";
}

/** Same limits as `throws_warning` in allod-keys: fair throws pass ~99% of the time. */
export function throwsWarning(kind: ThrowKind, values: string): string | null {
  const n = values.length;
  const f = faces(kind);
  if (n >= 12) {
    const counts = new Map<string, number>();
    for (const v of values) counts.set(v, (counts.get(v) ?? 0) + 1);
    const top = Math.max(...counts.values());
    const p = 1 / f;
    const sd = Math.sqrt(n * p * (1 - p));
    const missing = n >= f * 8 && counts.size < f;
    if (missing || top > n * p + 4 * sd) return "Some faces come up far more often than chance would allow.";
  }
  if (n >= 2) {
    const limit = 1 + Math.ceil(Math.log(n * 100) / Math.log(f));
    let run = 1;
    for (let i = 1; i < n; i++) {
      run = values[i] === values[i - 1] ? run + 1 : 1;
      if (run >= limit) return "The same face comes up many times in a row.";
    }
  }
  return null;
}

// ---- mixing ----------------------------------------------------------------------

function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const utf8 = (s: string) => new TextEncoder().encode(s);

/** The 32 bytes sent to the server, from the three parts. */
export function clientEntropy(c: Contribution): string {
  return bytesToHex(sha256(concat(utf8(CLIENT_TAG), hexToBytes(c.random), hexToBytes(c.timings), utf8(c.throws))));
}

/** Gathers the browser's part now: its own random bytes, the timings, the throws. */
export function gatherContribution(throws: string): Contribution {
  const random = crypto.getRandomValues(new Uint8Array(32));
  return { random: bytesToHex(random), timings: bytesToHex(timingDigest()), throws };
}

/** The BIP39 entropy (16 bytes, hex) of a phrase made from these sources. */
export function seedEntropy(s: SeedSources): string {
  const parts = [utf8(SEED_TAG), hexToBytes(s.os)];
  if (s.client) parts.push(hexToBytes(s.client));
  return bytesToHex(sha256(concat(...parts)).slice(0, 16));
}

/** The phrase these sources give (loads the BIP39 word list on demand). */
export async function phraseFromSources(s: SeedSources): Promise<string> {
  const [{ entropyToMnemonic }, { wordlist }] = await Promise.all([
    import("@scure/bip39"),
    import("@scure/bip39/wordlists/english.js"),
  ]);
  return entropyToMnemonic(hexToBytes(seedEntropy(s)), wordlist);
}
