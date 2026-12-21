import useSWR from "swr";
import { fetcher, type FeeEstimates } from "../lib/api";
import { cn } from "../lib/utils";
import { Alert } from "./ui/alert";
import "./FeeEstimates.css";

/** Blocks are ~10 minutes; these are the targets ldk-node asks bitcoind for. */
const TARGETS: { blocks: number; label: string }[] = [
  { blocks: 2, label: "~20 min" },
  { blocks: 6, label: "~1 hour" },
  { blocks: 12, label: "~2 hours" },
  { blocks: 144, label: "~1 day" },
  { blocks: 1008, label: "~1 week" },
];

/** How strong a target's accent is (0.15 cheapest … 1 fastest), the same in the fee boxes
 * and the Node page's closed card. */
export function feeTone(blocks: number): number {
  const cheapFirst = [...TARGETS].reverse();
  const i = cheapFirst.findIndex((t) => t.blocks === (blocks === 1 ? 2 : blocks));
  return i < 0 ? 0 : 0.15 + (i / (cheapFirst.length - 1)) * 0.85;
}

/** The fastest fee, for the next block when bitcoind can project it. The cutoff of that
 * block alone is not enough: with less than a block waiting it is just the cheapest
 * transaction in the mempool. So high priority never pays less than any of bitcoind's
 * estimates for slower targets. (Bitcoin Core has no one-block estimate: it answers
 * `estimatesmartfee 1` for 2 blocks.) */
export function highPriorityFee(
  fees?: FeeEstimates,
  nextBlockRate?: number | null,
): { blocks: number; time: string; rate: number | null } {
  const estimates = (fees?.targets ?? []).map((t) => t.sat_per_vb).filter((r) => r != null);
  if (nextBlockRate != null) {
    return { blocks: 1, time: "~10 min", rate: Math.max(nextBlockRate, ...estimates) };
  }
  const oneBlock = fees?.targets.find((t) => t.blocks === 1)?.sat_per_vb;
  if (oneBlock != null) {
    return { blocks: 1, time: "~10 min", rate: Math.max(oneBlock, ...estimates) };
  }
  const known = fees?.targets.some((t) => t.blocks === 2 && t.sat_per_vb != null);
  return { blocks: 2, time: "~20 min", rate: known ? Math.max(...estimates) : null };
}

export function useFeeEstimates() {
  // Estimates move block by block, not request by request: a slow poll is enough.
  return useSWR<FeeEstimates>("/api/fees", fetcher, { refreshInterval: 60000 });
}

/** sat/vB at the precision the estimator actually resolves. */
export function feeRate(satPerVb: number): string {
  if (satPerVb >= 10) return satPerVb.toFixed(0);
  return satPerVb >= 1 ? satPerVb.toFixed(1) : satPerVb.toFixed(2);
}

/** One line for status lists, or nothing when the chain source has no fee estimates. */
export function feeEstimateSummary(fees?: FeeEstimates): { done: boolean; value: string; warn?: boolean } | undefined {
  if (!fees?.source) return undefined;
  if (fees.error) return { done: false, value: fees.source === "esplora" ? "Esplora server unreachable" : "Bitcoin node unreachable", warn: true };
  if (fees.missing.length > 0) {
    return { done: false, value: `no estimate for ${fees.missing.join(", ")} blocks`, warn: true };
  }
  return { done: true, value: `${fees.targets.length} targets available` };
}

/** Priority names for the targets, as block explorers label their fee boxes. */
const PRIORITY: Record<number, string> = {
  2: "High priority",
  6: "Medium priority",
  12: "Low priority",
  144: "Economy",
  1008: "Cheapest",
};

/** One fee box: the priority, the rate, and how long it takes to confirm. The fastest
 * boxes carry the strongest accent; the floor is the cheapest a transaction can pay and
 * still be relayed. */
function FeeTile({ label, shortLabel, sub, rate, tone }: { label: string; shortLabel: string; sub: string; rate: number | null; tone: number | "floor" }) {
  const floor = tone === "floor";
  return (
    <li
      aria-label={`${label}, ${rate == null ? "no estimate" : `${feeRate(rate)} sat/vB`}, ${sub}`}
      className={cn(
        "fee-estimate-tile relative min-w-0 overflow-hidden rounded-lg border text-center",
        floor ? "border-dashed border-line" : "border-line bg-surface",
        rate == null && "border-dashed border-warn/50",
      )}
    >
      {!floor && rate != null && (
        <span aria-hidden className="absolute inset-x-0 top-0 h-1 bg-accent" style={{ opacity: tone }} />
      )}
      <p className={cn("fee-estimate-label font-medium", floor ? "text-muted" : "text-fg")}>
        <span className="fee-estimate-label-full">{label}</span>
        <span className="fee-estimate-label-short">{shortLabel}</span>
      </p>
      <p className="fee-estimate-rate leading-none">
        {rate == null ? (
          <span className="fee-estimate-missing text-warn">no estimate</span>
        ) : (
          <>
            <span className={cn("fee-estimate-number font-mono tabular-nums", floor && "text-muted")}>{feeRate(rate)}</span>{" "}
            <span className="fee-estimate-unit text-muted">sat/vB</span>
          </>
        )}
      </p>
      <p className="fee-estimate-sub text-muted">{sub}</p>
    </li>
  );
}

/** Chain source's fee estimates as fee boxes, cheapest on the left and fastest on the
 * right, starting from the mempool's entry floor when known (below it a transaction is
 * not even relayed). */
export function FeeEstimatesSection({ fees, floor, nextBlockRate }: { fees: FeeEstimates; floor?: number | null; nextBlockRate?: number | null }) {
  const rate = (blocks: number) => fees.targets.find((t) => t.blocks === blocks)?.sat_per_vb ?? null;
  const cheapFirst = [...TARGETS].reverse();
  const high = highPriorityFee(fees, nextBlockRate);
  return (
    <div className="fee-estimates space-y-3">
      <div>
        <h3 className="text-xs font-medium uppercase tracking-wider text-muted">Fee estimates</h3>
        <p className="text-xs text-muted">{fees.source === "esplora" ? "Esplora's" : "Bitcoin Core's"} fee rate (sat/vB) to confirm within the time shown</p>
      </div>
      <ul className="fee-estimate-grid" style={{ gridTemplateColumns: `repeat(${floor != null ? 6 : 5}, minmax(0, 1fr))` }}>
        {floor != null && <FeeTile label="No priority" shortLabel="Floor" sub="mempool minimum" rate={floor} tone="floor" />}
        {cheapFirst.slice(0, -1).map((t) => (
          <FeeTile
            key={t.blocks}
            label={PRIORITY[t.blocks] ?? t.label}
            shortLabel={{ 1008: "1 wk", 144: "1 day", 12: "2 hr", 6: "1 hr" }[t.blocks] ?? t.label}
            sub={`${t.label} · ${t.blocks} blocks`}
            rate={rate(t.blocks)}
            tone={feeTone(t.blocks)}
          />
        ))}
        <FeeTile label="High priority" shortLabel="Fast" sub={`${high.time} · ${high.blocks} block${high.blocks === 1 ? "" : "s"}`} rate={high.rate} tone={feeTone(high.blocks)} />
      </ul>
      {fees.error ? (
        <Alert tone="danger" title={fees.source === "esplora" ? "The Esplora server cannot be asked for fee rates" : "The Bitcoin node cannot be asked for fee rates"}>
          {fees.error}
        </Alert>
      ) : fees.missing.length > 0 ? (
        <Alert tone="warn" title="Fee estimates are still missing">
          {fees.source === "esplora" ? (
            <>This Esplora server did not provide every confirmation target. Its estimates may become available as it observes more blocks.</>
          ) : (
            <>Bitcoin Core learns them from transactions it sees enter its mempool and confirm, so a
            node that synced from a snapshot, or was off for more than 60 hours, starts without any;
            they come back over the next hours of blocks. On mainnet LDK Server waits for
            every target above before it starts: prices estimated from nothing would misprice
            force-closes and sweeps.</>
          )}
        </Alert>
      ) : null}
    </div>
  );
}
