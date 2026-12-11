import { describe, expect, it } from "vitest";
import {
  canonicalThrows,
  clientEntropy,
  needed,
  parseThrows,
  phraseFromSources,
  seedEntropy,
  throwsWarning,
} from "./entropy";

// The same vectors as allod-keys (phrase.rs `mixing_vector`, entropy.rs `client_vector`).
describe("seed entropy", () => {
  it("mixes like the server", async () => {
    const sources = { os: "01".repeat(32), client: "02".repeat(32) };
    expect(seedEntropy(sources)).toBe("b99fc99ea62abe0081aa62ee859a47bb");
    expect(await phraseFromSources(sources)).toBe(
      "ridge wrestle guilt era program able allow era update coast music jar",
    );
  });

  it("hashes the browser's part like the CLI", () => {
    expect(clientEntropy({ random: "01".repeat(32), timings: "02".repeat(32), throws: "d6:123456" })).toBe(
      "7ca1eef90c3a6cfeeeb907d15427066b9fecb9e861972ff9cd8d6ef1c6f7ed02",
    );
  });

  it("parses throws", () => {
    expect(parseThrows("d6", " 1 2,3-4\n5 6")).toEqual({ values: "123456" });
    expect(canonicalThrows("d6", "123456")).toBe("d6:123456");
    expect(parseThrows("coin", "h t 1 0").values).toBe("HTHT");
    expect(parseThrows("d6", "1 7").error).toBeTruthy();
    expect(canonicalThrows("coin", "")).toBe("");
    expect(needed("d6")).toBe(50);
    expect(needed("coin")).toBe(128);
  });

  it("flags made-up throws like the server", () => {
    expect(throwsWarning("d6", "162534".repeat(9))).toBeNull();
    expect(throwsWarning("d6", "1".repeat(50))).toBeTruthy();
    expect(throwsWarning("d6", "1112131415".repeat(5))).toBeTruthy();
    expect(throwsWarning("d6", "12345".repeat(10))).toBeTruthy();
    expect(throwsWarning("d6", "162534".repeat(7) + "666666")).toBeTruthy();
    expect(throwsWarning("coin", "HT".repeat(60) + "HHHHHHH")).toBeNull();
  });
});
