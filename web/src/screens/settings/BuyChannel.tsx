import { useState } from "react";
import useSWR from "swr";
import { ArrowRight } from "@phosphor-icons/react";
import { Link } from "react-router";
import {
  BuyLiquidityButton,
  BuyLiquidityDialog,
  CONNECTIVITY,
  dollars,
  stateLabel,
  useMagma,
  leaseText,
} from "../../components/BuyLiquidity";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../../components/ui/card";
import { fetcher, magma, type Channel, type LiquidityOrder } from "../../lib/api";
import { satAmount } from "../../lib/format";
import { NodeLabel } from "../../components/NodeLabel";

/** Settings → Lightning → Liquidity → Buy inbound: inbound channels bought at Amboss Magma,
 * and their orders. */
export function BuyChannel() {
  const { data, error, mutate } = useMagma();
  const { data: channels } = useSWR<Channel[]>("/api/channels", fetcher);
  const [paying, setPaying] = useState<LiquidityOrder | null>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  if (error || (data && !data.available))
    return (
      <Alert tone="info" title="Not available here">
        Buying inbound liquidity needs Allod&apos;s Lightning node service.
      </Alert>
    );
  if (!data) return <p className="text-sm text-muted">Loading…</p>;
  const cancel = async (o: LiquidityOrder) => {
    setBusy(true);
    setErr(null);
    try {
      await magma.cancel(o.id);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
      void mutate();
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Buy inbound liquidity</CardTitle>
        <CardDescription>
          To receive, your node needs inbound liquidity: room on the other side of its channels. A seller on{" "}
          {data.name ?? "Magma by Amboss"} opens a channel to your node and funds it. Main or another wallet pays once; the
          seller gets the payment only once the channel is open, and the wallet that paid gets it back if it never opens.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <MagmaSession />
        {!data.mainnet ? (
          <Alert tone="info" title="Mainnet only">
            Magma sells channels on mainnet only.
          </Alert>
        ) : (
          <>
            {data.connection_error ? (
              <Alert tone="warn" title="The seller cannot reach your node">
                {data.connection_error}.{" "}
                <Link to={CONNECTIVITY} className="font-medium text-accent underline">
                  Open Connectivity settings
                </Link>
              </Alert>
            ) : (
              <p className="text-xs text-muted">
                The seller connects to your node at <span className="break-all font-mono">{data.connection_uri}</span>.
              </p>
            )}
            <div className="flex justify-end">
              <BuyLiquidityButton disabled={!data.connection_uri} />
            </div>
          </>
        )}

        {err && <Alert tone="danger" title="Could not cancel">{err}</Alert>}
        {data.orders.length > 0 && (
          <div className="space-y-2" role="list" aria-label="Orders">
            <p className="text-sm font-medium">Orders</p>
            {data.orders.map((o) => {
              const s = stateLabel(o);
              const channel = channels?.find((c) => c.user_channel_id === o.user_channel_id);
              const peer = channel?.counterparty_node_id ?? o.seller_pubkey;
              const peerAlias = channel?.alias ?? o.seller_alias;
              return (
                <div
                  key={o.id}
                  role="listitem"
                  tabIndex={0}
                  onClick={() => setPaying(o)}
                  onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), setPaying(o))}
                  className="group cursor-pointer space-y-1 rounded-lg border border-line p-3 text-sm transition hover:border-accent focus-visible:outline-2 focus-visible:outline-accent"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="flex items-center gap-2 font-medium">
                      {o.state === "open" && channel
                        ? "Channel "
                        : ""}{satAmount(channel?.capacity_sat ?? o.size_sat ?? o.est_size_sat)}{o.state === "open" ? " capacity" : " inbound"}
                      <ArrowRight size={16} className="text-muted transition group-hover:translate-x-0.5" />
                    </span>
                    <Badge tone={s.tone}>{s.text}</Badge>
                  </div>
                  <div className="flex flex-wrap gap-x-3 text-xs text-muted">
                    <span>{dollars(o.usd_cents)}</span>
                    {o.invoice_sat != null && <span>{satAmount(o.invoice_sat)}</span>}
                    {o.seller_alias && <span>from {o.seller_alias}</span>}
                    {peer && <span className="flex items-center gap-1"><strong>peer: {peerAlias ?? "Unknown alias"}</strong><NodeLabel pubkey={peer} alias={null} aliasOnly />{o.user_channel_id && <Link className="text-accent underline" to={`/node/channels?channel=${encodeURIComponent(o.user_channel_id)}`} onClick={(e) => e.stopPropagation()}>channel</Link>}</span>}
                    <span>{o.private ? "private" : "public"}</span>
                    {o.paid_from === "external" && <span>paid from another wallet</span>}
                    {o.lease_ends_at ? (
                      <span>kept open until about {new Date(o.lease_ends_at * 1000).toLocaleDateString()}</span>
                    ) : (
                      o.lease_blocks != null && <span>kept open {leaseText(o.lease_blocks)}</span>
                    )}
                  </div>
                  {o.error && <p className="text-xs text-danger">{o.error}</p>}
                  {o.state === "awaiting_payment" && (
                    <div className="flex justify-end gap-2">
                      <Button size="sm" variant="ghost" disabled={busy} onClick={(e) => { e.stopPropagation(); void cancel(o); }}>
                        Cancel
                      </Button>
                      <Button size="sm" disabled={busy} onClick={(e) => { e.stopPropagation(); setPaying(o); }}>
                        Pay
                      </Button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </CardContent>
      {paying && <BuyLiquidityDialog key={paying.id} order={paying} onClose={() => setPaying(null)} />}
    </Card>
  );
}

function MagmaSession() {
  const [session, setSession] = useState<string | null>(null);
  const [revealed, setRevealed] = useState(false);
  const [busy, setBusy] = useState(false);
  const reveal = async () => {
    if (!window.confirm("This reveals Amboss account access. Keep it private and never paste it into chat or logs.")) return;
    setBusy(true);
    try {
      const v = await magma.revealSession();
      setSession(v.session);
      setRevealed(true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="rounded-lg border border-line p-3 text-sm">
      <p className="font-medium">Magma dashboard session</p>
      <p className="text-xs text-muted">Use this session key to access the Amboss dashboard account used for purchases.</p>
      <div className="mt-2 flex flex-wrap items-center gap-2">
        <span className="font-mono text-xs">{session ?? "******"}</span>
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void reveal()}>
          {revealed ? "Reveal again" : "Reveal session"}
        </Button>
      </div>
    </div>
  );
}
