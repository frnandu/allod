import { afterEach, describe, expect, it } from "vitest";
import { msatAmount, satAmount, setBitcoinUnit, unitLabel, unitWord } from "./format";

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
