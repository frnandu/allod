import { HDKey } from "@scure/bip32";
import { mnemonicToEntropy, mnemonicToSeed, validateMnemonic } from "@scure/bip39";
import { wordlist } from "@scure/bip39/wordlists/english.js";
import { encode } from "uqr";

/**
 * SeedQR, as SeedSigner specifies it
 * (https://github.com/SeedSigner/seedsigner/blob/dev/docs/seed_qr/README.md):
 *
 * - `standard`: every word as its 4-digit index in the BIP39 English list, joined, in
 *   numeric mode. 12 words → 25×25, 24 words → 29×29.
 * - `compact`: the phrase's raw entropy (no checksum) in byte mode. 12 words → 21×21,
 *   24 words → 25×25.
 *
 * Both at error correction L, without a quiet zone (the renderer draws its own). Built in
 * the browser from the phrase the page already holds: never sent, cached or logged.
 */
export type SeedQrFormat = "standard" | "compact";

export interface SeedQr {
  format: SeedQrFormat;
  /** Modules per side. */
  size: number;
  version: number;
  /** `modules[y][x]`: true is dark. */
  modules: boolean[][];
  words: number;
}

/** The words of a phrase SeedQR can carry (12 or 24 valid English BIP39 words), else null. */
export function seedQrWords(phrase: string): string[] | null {
  const words = phrase.trim().toLowerCase().split(/\s+/);
  if (words.length !== 12 && words.length !== 24) return null;
  if (!validateMnemonic(words.join(" "), wordlist)) return null;
  return words;
}

/** Standard SeedQR's digit stream: each word's index, zero-padded to 4 digits. */
export function standardSeedQrDigits(words: string[]): string {
  return words.map((w) => String(wordlist.indexOf(w)).padStart(4, "0")).join("");
}

export function seedQr(phrase: string, format: SeedQrFormat): SeedQr | null {
  const words = seedQrWords(phrase);
  if (!words) return null;
  const data = format === "standard" ? standardSeedQrDigits(words) : Array.from(mnemonicToEntropy(words.join(" "), wordlist));
  const qr = encode(data, { ecc: "L", border: 0 });
  return { format, size: qr.size, version: qr.version, modules: qr.data, words: words.length };
}

/**
 * Where the phrase's on-chain coins live, for a signing device or wallet app restoring
 * them. ldk-node's BDK wallet is BIP84 on the BIP39 seed with no passphrase (ldk-server
 * passes none): `Bip84(xprv, External | Internal)`, coin type 0' on mainnet, 1' on
 * every test network. Channel funds need the Lightning node and are not covered.
 */
export function onchainWallet(network: string): { path: string; prefix: string } {
  const prefix = network === "bitcoin" ? "bc1q" : network === "regtest" ? "bcrt1q" : "tb1q";
  return { path: `m/84'/${network === "bitcoin" ? 0 : 1}'/0'`, prefix };
}

/**
 * The master key fingerprint (8 hex digits) of the phrase with no passphrase: what
 * SeedSigner, Krux, Jade or Goldfish show after loading the seed, so the owner can see
 * the device holds the node's seed. Null for a phrase SeedQR cannot carry.
 */
export async function masterFingerprint(phrase: string): Promise<string | null> {
  const words = seedQrWords(phrase);
  if (!words) return null;
  const master = HDKey.fromMasterSeed(await mnemonicToSeed(words.join(" ")));
  return master.fingerprint.toString(16).padStart(8, "0");
}
