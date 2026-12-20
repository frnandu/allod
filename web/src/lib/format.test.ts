import { afterEach, describe, expect, it } from "vitest";
import { maxSendSats, msatAmount, parseSatsLimit, satAmount, setBitcoinUnit, unitLabel, unitWord } from "./format";

describe("bitcoin unit", () => {
  afterEach(() => setBitcoinUnit("sats"));

  it("writes sats after the number", () => {
    expect(satAmount(21_000)).toBe(`${(21_000).toLocaleString()} sats`);
    expect(msatAmount(21_000_999)).toBe(`${(21_000).toLocaleString()} sats`);
    expect(unitLabel()).toBe("sats");
    expect(unitWord()).toBe("sats");
  });

  it("writes ₿ before the number under BIP 177", () => {
    setBitcoinUnit("bip177");
    expect(satAmount(21_000)).toBe(`₿${(21_000).toLocaleString()}`);
    expect(satAmount(5, { sign: "-" })).toBe("-₿5");
    expect(msatAmount(1_500)).toBe("₿1");
    expect(unitLabel()).toBe("₿");
    expect(unitWord()).toBe("bitcoin");
  });

  it("shows a dash for a missing amount", () => {
    expect(satAmount(null)).toBe("—");
    expect(msatAmount(undefined)).toBe("—");
  });
});

describe("sending limits", () => {
  it("reads 0 as a limit and nothing as none", () => {
    expect(parseSatsLimit("0")).toBe(0);
    expect(parseSatsLimit("1,500")).toBe(1500);
    expect(parseSatsLimit("")).toBeNull();
    expect(parseSatsLimit("-1")).toBeNull();
    expect(parseSatsLimit("abc")).toBeNull();
  });

  it("leaves room for the routing fee the node keeps aside", () => {
    expect(maxSendSats(1_000_000)).toBe(990);
    expect(maxSendSats(1_000_000, 5)).toBe(995);
    expect(maxSendSats(1_000_000, 0)).toBe(1000);
    expect(maxSendSats(9_000_000_000)).toBe(8_910_891);
    expect(maxSendSats(5_000)).toBe(0);
    // Never over the balance, and one sat more would be (the node's rule, in msat).
    const needed = (sat: number) => sat * 1000 + Math.max(Math.ceil((sat * 1000) / 100), 10_000);
    for (const balance of [10_999, 11_000, 1_009_999, 1_010_000, 1_010_001, 1_011_000, 70_000_000, 123_456_789]) {
      const max = maxSendSats(balance);
      if (max > 0) expect(needed(max)).toBeLessThanOrEqual(balance);
      expect(needed(max + 1)).toBeGreaterThan(balance);
    }
  });
});
