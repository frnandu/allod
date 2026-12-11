import { describe, expect, it } from "vitest";
import { masterFingerprint, onchainWallet, seedQr, seedQrWords, standardSeedQrDigits } from "./seedqr";

// The examples of SeedSigner's SeedQR specification.
const P12 = "forum undo fragile fade shy sign arrest garment culture tube off merit";
const P24 =
  "attack pizza motion avocado network gather crop fresh patrol unusual wild holiday candy pony ranch winter theme error hybrid van cereal salon goddess expire";

describe("SeedQR", () => {
  it("encodes Standard SeedQR as the words' 4-digit indexes", () => {
    expect(standardSeedQrDigits(seedQrWords(P12)!)).toBe("073318950739065415961602009907670428187212261116");
    expect(standardSeedQrDigits(seedQrWords(P24)!)).toBe(
      "011513251154012711900771041507421289190620080870026613431420201617920614089619290300152408010643",
    );
  });

  it("uses the sizes the specification gives (numeric and byte mode, error correction L)", () => {
    expect(seedQr(P12, "standard")).toMatchObject({ size: 25, version: 2, words: 12 });
    expect(seedQr(P24, "standard")).toMatchObject({ size: 29, version: 3, words: 24 });
    expect(seedQr(P12, "compact")).toMatchObject({ size: 21, version: 1 });
    expect(seedQr(P24, "compact")).toMatchObject({ size: 25, version: 2 });
  });

  it("accepts loose spacing and case", () => {
    expect(seedQrWords(`  ${P12.toUpperCase().replace(/ /g, "\n ")} `)).toEqual(P12.split(" "));
  });

  it("refuses what is not a 12 or 24-word BIP39 phrase", () => {
    expect(seedQr("word1 word2 word3 word4 word5 word6 word7 word8 word9 word10 word11 word12", "standard")).toBeNull();
    // Valid words, bad checksum.
    expect(seedQr("abandon ".repeat(12).trim(), "standard")).toBeNull();
    // 15 words: valid BIP39, but SeedQR only defines 12 and 24.
    expect(seedQr("abandon ".repeat(14) + "address", "compact")).toBeNull();
  });

  it("gives the on-chain wallet's BIP84 path per network", () => {
    expect(onchainWallet("bitcoin")).toEqual({ path: "m/84'/0'/0'", prefix: "bc1q" });
    expect(onchainWallet("signet")).toEqual({ path: "m/84'/1'/0'", prefix: "tb1q" });
    expect(onchainWallet("testnet4")).toEqual({ path: "m/84'/1'/0'", prefix: "tb1q" });
    expect(onchainWallet("regtest")).toEqual({ path: "m/84'/1'/0'", prefix: "bcrt1q" });
  });

  it("gives the master fingerprint signing devices show", async () => {
    // BIP 84's test phrase.
    expect(await masterFingerprint("abandon ".repeat(11) + "about")).toBe("73c5da0a");
    expect(await masterFingerprint("word1 word2")).toBeNull();
  });
});
