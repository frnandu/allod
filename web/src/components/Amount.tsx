import useSWR from "swr";
import { fetcher } from "../lib/api";
import { bitcoinUnit, fiat, sats } from "../lib/format";
import { cn } from "../lib/utils";

export function useRate() {
  return useSWR<{ currency: string; btc_price?: number; sources?: { id: string; name: string; price: number }[] }>("/api/fiat/rate", fetcher, {
    refreshInterval: 60_000,
    shouldRetryOnError: false,
  }).data;
}

/** Bitcoin amount in the owner's unit, with optional fiat value (`noFiat`: bitcoin only, e.g. channel figures). */
export function Amount({
  msat,
  sign,
  className,
  big,
  noFiat,
}: {
  msat: number | null | undefined;
  sign?: "+" | "-";
  className?: string;
  big?: boolean;
  noFiat?: boolean;
}) {
  const rate = useRate();
  const f = noFiat ? null : fiat(msat, rate);
  return (
    <span className={cn("inline-flex flex-col", className)}>
      <span className={cn("font-mono tabular-nums", big ? "text-4xl font-medium tracking-tight" : "")}>
        {sign}
        {bitcoinUnit() === "bip177" ? (
          <>
            {msat != null && <span className="font-sans">₿</span>}
            {sats(msat)}
          </>
        ) : (
          <>
            {sats(msat)} <span className={cn("font-sans text-muted", big ? "text-base" : "text-xs")}>sats</span>
          </>
        )}
      </span>
      {f && <span className={cn("text-muted", big ? "text-sm" : "text-xs")}>≈ {f}</span>}
    </span>
  );
}
