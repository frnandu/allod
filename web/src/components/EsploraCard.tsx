import useSWR from "swr";
import { fetcher, type ChainSourceSettings, type NodeInfo } from "../lib/api";
import { formatAgo } from "../lib/eta";
import { useNow } from "../lib/useNow";
import { FeeEstimatesSection, feeRate, highPriorityFee, useFeeEstimates } from "./FeeEstimates";
import { Badge } from "./ui/badge";
import { Brief, CollapsibleCard } from "./ui/collapsible-card";

/** Chain source details available when Lightning uses Esplora instead of Bitcoin Core RPC. */
export function EsploraCard({ node }: { node?: NodeInfo }) {
  const { data } = useSWR<ChainSourceSettings>("/api/settings/chain-source", fetcher, { refreshInterval: 30_000 });
  const { data: fees } = useFeeEstimates();
  const now = useNow();
  const active = data?.active;
  if (active?.kind !== "esplora") return null;

  const url = active.url ?? "—";
  let server = url;
  try {
    server = new URL(url).host;
  } catch {
    // Keep the address reported by ldk-server if it is not a browser URL.
  }
  const height = node?.block_height ? node.block_height.toLocaleString() : "—";
  const lastSync = node?.onchain_synced_at ?? node?.lightning_synced_at;
  const syncAge = lastSync ? `${formatAgo(Math.max(0, now - lastSync))} ago` : "—";
  const esploraFees = fees?.source === "esplora" ? fees : null;
  const high = highPriorityFee(esploraFees ?? undefined);

  return (
    <CollapsibleCard
      id="node.esplora"
      className="card-wash-bitcoin min-w-0 lg:col-span-2"
      title="Esplora server"
      badge={<Badge tone="accent">Chain source</Badge>}
      brief={<Brief items={[{ label: "Server", value: server }, { label: "Block", value: height }, { label: "Wallet sync", value: syncAge }, ...(esploraFees ? [{ label: "High fee", value: high.rate != null ? `${feeRate(high.rate)} sat/vB` : "—" }] : [])]} />}
    >
      <div className="grid gap-4 text-sm sm:grid-cols-3">
        <div className="min-w-0">
          <p className="text-muted">Server URL</p>
          <p className="break-all font-mono">{url}</p>
        </div>
        <div>
          <p className="text-muted">Block height</p>
          <p className="font-mono">{height}</p>
          <p className="text-xs text-muted">reported by Lightning node</p>
        </div>
        <div>
          <p className="text-muted">Last wallet sync</p>
          <p className="font-mono">{syncAge}</p>
        </div>
      </div>
      {esploraFees && <FeeEstimatesSection fees={esploraFees} />}
    </CollapsibleCard>
  );
}
