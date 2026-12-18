import { describe, expect, it } from "vitest";
import type { FeeEstimates } from "../lib/api";
import { highPriorityFee } from "./FeeEstimates";

const estimates = (...rates: [number, number | null][]): FeeEstimates => ({
  source: "bitcoind",
  available: true,
  missing: rates.filter(([, r]) => r == null).map(([b]) => b),
  targets: rates.map(([blocks, sat_per_vb]) => ({ blocks, sat_per_vb })),
});

describe("highPriorityFee", () => {
  it("is never below a slower target when the next block is not full", () => {
    const fees = estimates([2, 1.2], [6, 1.0], [12, 0.8], [144, 0.3]);
    expect(highPriorityFee(fees, 0.6)).toEqual({ blocks: 1, time: "~10 min", rate: 1.2 });
    // Also when the fastest estimate is missing or lower than a slower one.
    expect(highPriorityFee(estimates([2, null], [6, 1.0]), 0.6).rate).toBe(1);
    expect(highPriorityFee(estimates([2, 0.9], [6, 1.0]), 0.6).rate).toBe(1);
  });

  it("follows the next block when it costs more than the estimates", () => {
    expect(highPriorityFee(estimates([2, 12], [6, 8]), 40).rate).toBe(40);
  });

  it("falls back to the 2-block estimate without a projected block", () => {
    expect(highPriorityFee(estimates([2, 12], [6, 8]))).toEqual({ blocks: 2, time: "~20 min", rate: 12 });
    expect(highPriorityFee(estimates([2, null], [6, 8])).rate).toBeNull();
    expect(highPriorityFee(undefined).rate).toBeNull();
  });
});
