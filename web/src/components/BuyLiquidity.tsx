import { ArrowDown, Spinner } from "@phosphor-icons/react";
import { QRCodeSVG } from "qrcode.react";
import { useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router";
import useSWR from "swr";
import { Amount } from "./Amount";
import { Alert } from "./ui/alert";
import { Button, type ButtonProps } from "./ui/button";
import { CopyButton, Disclosure, Modal, Tabs } from "./ui/extras";
import { Input } from "./ui/input";
import { fetcher, magma, MAGMA, magmaCents, type Balances, type Channel, type LiquidityOrder, type MagmaView } from "../lib/api";
import { money, parseSats, satAmount } from "../lib/format";
import { cn } from "../lib/utils";
import { NodeLabel } from "./NodeLabel";

/** Allod's order states still followed. */
export const ACTIVE_ORDER = new Set(["ordering", "awaiting_payment", "paying", "paid"]);

/** Where the seller's address comes from. */
export const CONNECTIVITY = "/settings/lightning?tab=connectivity";
/** The orders list. */
export const LIQUIDITY_ORDERS = "/settings/lightning?tab=liquidity&liquidity=buy";

/** Magma's offer and this node's orders; polled while an order is followed. */
export function useMagma() {
  return useSWR<MagmaView>(MAGMA, fetcher, {
    refreshInterval: (d) => (d?.orders?.some((o) => ACTIVE_ORDER.has(o.state)) ? 5000 : 0),
    shouldRetryOnError: false,
  });
}

/** Whether inbound liquidity can be bought here (Magma answers, mainnet). */
export function canBuy(d: MagmaView | undefined): d is MagmaView {
  return !!d?.available && !!d.mainnet;
}

export const dollars = (cents: number) => money(cents / 100, "USD");

/** Magma's order states while the seller works, for the owner. */
const PROGRESS: Record<string, string> = {
  WAITING_FOR_SELLER_APPROVAL: "waiting for a seller",
  WAITING_FOR_CHANNEL_OPEN: "the seller is opening the channel",
  SELLER_SENT_TRANSACTION: "the channel's transaction is sent",
  WAITING_FOR_ON_CHAIN_CONFIRMATION: "waiting for confirmations",
  ON_CHAIN_CONFIRMATION: "confirming",
  SELLER_OPENED_CHANNEL: "Magma checks the channel",
};

export function stateLabel(o: LiquidityOrder): { text: string; tone: "neutral" | "ok" | "warn" | "danger" | "accent" } {
  switch (o.state) {
    case "ordering":
      return { text: "Ordering…", tone: "neutral" };
    case "awaiting_payment":
      return { text: "Waiting for your payment", tone: "warn" };
    case "paying":
      return { text: "Paying…", tone: "accent" };
    case "paid":
      return {
        text: `Payment held — ${(o.provider_status && PROGRESS[o.provider_status]) || "waiting for the channel"}`,
        tone: "accent",
      };
    case "open":
      return { text: "Open", tone: "ok" };
    case "failed":
      return { text: "Failed", tone: "danger" };
    case "canceled":
      return { text: "Canceled", tone: "neutral" };
    case "expired":
      return { text: "Expired", tone: "neutral" };
  }
}

/** Channel sizes offered on the slider: round sizes from Magma's least ($5) up to what the
 * node takes in one channel. */
export function sizeSteps(min: number, max: number): number[] {
  const first = Math.ceil(min / 100_000) * 100_000;
  const round = [4_000_000, 5_000_000, 6_000_000, 8_000_000, 10_000_000, 12_000_000, 15_000_000];
  return [first, ...round.filter((s) => s > first && s <= max)];
}

/** A button that opens [`BuyLiquidityDialog`]; nothing where buying is not possible. */
export function BuyLiquidityButton({
  suggestSat,
  label = "Buy inbound liquidity",
  ...props
}: { suggestSat?: number; label?: ReactNode } & Omit<ButtonProps, "onClick">) {
  const { data } = useMagma();
  const [open, setOpen] = useState(false);
  if (!canBuy(data)) return null;
  return (
    <>
      <Button {...props} onClick={() => setOpen(true)}>
        <ArrowDown size={16} /> {label}
      </Button>
      {open && <BuyLiquidityDialog suggestSat={suggestSat} onClose={() => setOpen(false)} />}
    </>
  );
}

/** Buy inbound liquidity (a channel a seller opens to this node) in two steps: pick the size
 * and see the cost, then pay the invoice from Main or another wallet. With `order`, it
 * opens on that order's payment. */
export function BuyLiquidityDialog({
  onClose,
  suggestSat,
  order: start,
}: {
  onClose: () => void;
  suggestSat?: number;
  order?: LiquidityOrder;
}) {
  const { data, mutate } = useMagma();
  const { data: channels } = useSWR<Channel[]>("/api/channels", fetcher);
  const [ordered, setOrdered] = useState<LiquidityOrder | null>(start ?? null);
  const [busy, setBusy] = useState(false);
  // The order as the list shows it now: the dialog follows its state.
  const order = ordered ? (data?.orders.find((o) => o.id === ordered.id) ?? ordered) : null;
  return (
    <Modal open onClose={() => !busy && onClose()} title={order ? "Pay for the channel" : "Buy inbound liquidity"}>
      {!data ? (
        <p className="text-sm text-muted">Loading…</p>
      ) : order ? (
      <PayStep
          data={data}
          order={order}
        channel={channels?.find((c) => c.user_channel_id === order.user_channel_id)}
          busy={busy}
          setBusy={setBusy}
          refresh={() => void mutate()}
          onClose={onClose}
        />
      ) : (
        <ChooseStep
          data={data}
          suggestSat={suggestSat}
          busy={busy}
          setBusy={setBusy}
          onOrdered={(o) => {
            setOrdered(o);
            void mutate();
          }}
          onClose={onClose}
        />
      )}
    </Modal>
  );
}

function ChooseStep({
  data,
  suggestSat,
  busy,
  setBusy,
  onOrdered,
  onClose,
}: {
  data: MagmaView;
  suggestSat?: number;
  busy: boolean;
  setBusy: (b: boolean) => void;
  onOrdered: (o: LiquidityOrder) => void;
  onClose: () => void;
}) {
  const { data: balances } = useSWR<Balances>("/api/balances", fetcher);
  const price = data.sats_per_usd ?? null;
  const min = data.min_size_sat ?? 0;
  const max = data.max_size_sat ?? 15_000_000;
  const steps = price ? sizeSteps(min, max) : [];
  const want = suggestSat ?? 5_000_000;
  const [step, setStep] = useState(() => {
    const i = steps.findIndex((s) => s >= want);
    return i < 0 ? steps.length - 1 : i;
  });
  const [custom, setCustom] = useState("");
  const [isPublic, setPublic] = useState(false);
  const [terms, setTerms] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const customSat = parseSats(custom);
  const size = customSat ?? steps[step] ?? 0;
  const cents = price && size > 0 ? magmaCents(size, price, data.min_usd_cents) : null;
  // Magma sells by the dollar: what the dollars buy, at least the size asked.
  const inbound = price && cents ? Math.floor((cents * price) / 100) : null;
  const costSat = cents != null && data.dollar_sat ? Math.round((cents * data.dollar_sat) / 100) : null;
  const tooBig = inbound != null && inbound > max;
  const receivable = balances?.lightning.receivable_msat;
  const reachable = !!data.connection_uri;
  const canOrder = !!price && size > 0 && !tooBig && reachable && (data.terms_accepted || terms) && !busy;

  const order = async () => {
    setBusy(true);
    setErr(null);
    try {
      onOrdered(await magma.order({ size_sat: size, private: !isPublic, accept_terms: !data.terms_accepted && terms }));
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-5 text-sm">
      <p className="text-muted">
        Inbound liquidity lets your node receive. A seller on {data.name ?? "Magma by Amboss"} opens a channel to your
        node and funds it; you pay once for it.
      </p>
      {receivable != null && (
        <p>
          Your node can receive <Amount noFiat msat={receivable} className="font-semibold" /> now.
        </p>
      )}

      {!reachable ? (
        <Alert tone="warn" title="The seller cannot reach your node">
          {data.connection_error ?? "Your node has no address a seller can connect to"}.{" "}
          <Link to={CONNECTIVITY} className="font-medium text-accent underline" onClick={onClose}>
            Open Connectivity settings
          </Link>
        </Alert>
      ) : !price ? (
        <Alert tone="warn" title="No price now">
          Magma&apos;s price is not available right now: try again in a moment.
        </Alert>
      ) : (
        <>
          <div className="space-y-3 rounded-xl bg-surface-2 p-4 text-center">
            <p className="text-xs uppercase tracking-wide text-muted">Inbound liquidity</p>
            <p className="font-mono text-3xl font-semibold tabular-nums" aria-live="polite">
              {satAmount(inbound ?? size)}
            </p>
            {customSat == null && steps.length > 1 && (
              <>
                <input
                  type="range"
                  aria-label="Inbound size"
                  className="w-full accent-[var(--v-accent)]"
                  min={0}
                  max={steps.length - 1}
                  step={1}
                  value={step}
                  onChange={(e) => setStep(Number(e.target.value))}
                />
                <div className="flex justify-between text-xs text-muted">
                  <span>{satAmount(steps[0])}</span>
                  <span>{satAmount(steps[steps.length - 1])}</span>
                </div>
              </>
            )}
          </div>

          {cents != null && (
            <dl className="space-y-1.5" role="status" aria-label="Price">
              <div className="flex justify-between gap-3">
                <dt className="text-muted">Cost</dt>
                <dd className="text-right">
                  <strong>{dollars(cents)}</strong>
                  {costSat != null && <span className="text-muted"> ≈ {satAmount(costSat)}</span>}
                </dd>
              </div>
              {costSat != null && inbound != null && (
                <div className="flex justify-between gap-3 text-xs text-muted">
                  <dt>Of the channel</dt>
                  <dd>{((costSat / inbound) * 100).toFixed(2)}%</dd>
                </div>
              )}
              <div className="flex justify-between gap-3 text-xs text-muted">
                <dt>On-chain fee</dt>
                <dd>none for you: the seller opens the channel</dd>
              </div>
              <p className="text-xs text-muted">
                At Magma&apos;s price now, an estimate: the seller Magma matches sets the exact size, which can
                come out smaller. The seller commits to keep the channel open for a minimum time (often 30 days
                or more) and caps its routing fees meanwhile; this order&apos;s exact amount and terms show before
                anything is paid.
              </p>
            </dl>
          )}
          {tooBig && <p className="text-xs text-warn">At most {satAmount(max)}: your node takes no larger channel.</p>}

          <Disclosure label="Advanced">
            <label className="flex items-start gap-3">
              <input
                type="checkbox"
                className="mt-1"
                checked={isPublic}
                disabled={!data.may_announce}
                onChange={(e) => setPublic(e.target.checked)}
              />
              <span>
                Public channel
                <span className="block text-xs text-muted">
                  {data.may_announce
                    ? "Announced to the network, so it can route payments for others. Private keeps it between your node and the seller."
                    : "Your node announces no name and address, so its channels stay private."}
                </span>
              </span>
            </label>
            <label className="block space-y-1">
              <span>Other size ({satAmount(min)} to {satAmount(max)})</span>
              <Input
                inputMode="numeric"
                aria-label="Other size"
                placeholder={String(steps[step] ?? "")}
                value={custom}
                onChange={(e) => setCustom(e.target.value)}
                className="font-mono"
              />
            </label>
            <p className="text-xs text-muted">
              The seller connects to <span className="break-all font-mono">{data.connection_uri}</span>.
            </p>
          </Disclosure>

          {!data.terms_accepted && (
            <label className="flex items-start gap-3">
              <input type="checkbox" className="mt-1" checked={terms} onChange={(e) => setTerms(e.target.checked)} />
              <span>
                I accept Amboss&apos;s{" "}
                <a className="text-accent underline" href={data.terms_url} target="_blank" rel="noreferrer">
                  Terms of Service
                </a>
                <span className="block text-xs text-muted">
                  Allod signs in to Amboss with your node&apos;s key to order: Amboss learns your node, as any seller
                  would.
                </span>
              </span>
            </label>
          )}
        </>
      )}

      {err && <Alert tone="danger" title="Could not order">{err}</Alert>}
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose} disabled={busy}>
          Cancel
        </Button>
        <Button onClick={() => void order()} disabled={!canOrder}>
          {busy && <Spinner size={16} className="animate-spin" />} {busy ? "Ordering…" : "Continue"}
        </Button>
      </div>
    </div>
  );
}

type PayFrom = "main" | "external";

/** Pays an order's invoice: from Main, or from another wallet by QR code or copy. */
/** The lease in days, as blocks come (about 144 a day). */
export function leaseText(blocks: number) {
  const days = Math.round(blocks / 144);
  return `at least ${days === 1 ? "1 day" : `about ${days} days`} (${blocks.toLocaleString()} blocks)`;
}

/** The time now, ticking every second while `active`. */
function useNow(active: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);
  return now;
}

function timeLeft(secs: number) {
  if (secs >= 3600) return `${Math.floor(secs / 3600)} h ${Math.floor((secs % 3600) / 60)} min`;
  return `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
}

/** The order's terms: what is bought, how long the seller keeps it, until when it can be paid. */
function OrderTerms({ order, waiting, channel }: { order: LiquidityOrder; waiting: boolean; channel?: Channel }) {
  const now = useNow(waiting && order.invoice_expires_at != null);
  const left = order.invoice_expires_at != null ? order.invoice_expires_at - Math.floor(now / 1000) : null;
  const caps = [
    order.fee_rate_cap_ppm != null && `${order.fee_rate_cap_ppm.toLocaleString()} ppm`,
    order.base_fee_cap_sat != null && `${satAmount(order.base_fee_cap_sat)} base fee`,
  ].filter(Boolean);
  const peer = channel?.counterparty_node_id ?? order.seller_pubkey;
  const peerAlias = channel?.alias ?? order.seller_alias;
  return (
    <dl className="space-y-1.5 rounded-xl border border-line p-3" aria-label="Order terms">
      <Row label={channel ? "Channel capacity" : order.state === "open" ? "Channel capacity" : "Inbound"}>
        {channel ? (
          satAmount(channel.capacity_sat)
        ) : order.size_sat != null ? (
          satAmount(order.size_sat)
        ) : (
          <>
            about {satAmount(order.est_size_sat)}
            <span className="block text-xs text-muted">Magma&apos;s estimate: the seller sets the exact size</span>
          </>
        )}
      </Row>
      <Row label="Price">{dollars(order.usd_cents)}</Row>
      {order.order_id && <Row label="Magma order"><span className="font-mono text-xs">{order.order_id}</span></Row>}
      {order.provider_status && <Row label="Magma status">{PROGRESS[order.provider_status] ?? order.provider_status}</Row>}
      {peer && <Row label="Channel peer"><span className="flex items-center gap-2"><strong>{peerAlias ?? "Unknown alias"}</strong><NodeLabel pubkey={peer} alias={null} /></span></Row>}
      {order.user_channel_id && <Row label="Channel"><Link className="text-accent underline" to={`/node/channels?channel=${encodeURIComponent(order.user_channel_id)}`}>Open channel details</Link></Row>}
      <Row label="Kept open">
        {order.lease_blocks ? leaseText(order.lease_blocks) : <span className="text-muted">the seller&apos;s promise shows shortly</span>}
      </Row>
      {caps.length > 0 && <Row label="Seller's fees">at most {caps.join(" and ")}</Row>}
      {waiting && left != null && (
        <Row label="Pay within">
          <span className={cn("font-mono tabular-nums", left < 120 && "text-warn")} role="timer">
            {left > 0 ? timeLeft(left) : "expired"}
          </span>
        </Row>
      )}
    </dl>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex justify-between gap-3">
      <dt className="text-muted">{label}</dt>
      <dd className="text-right">{children}</dd>
    </div>
  );
}

/** A long invoice on one line: its start and end. */
const shortInvoice = (i: string) => (i.length > 40 ? `${i.slice(0, 24)}…${i.slice(-10)}` : i);

function PayStep({
  data,
  order,
  channel,
  busy,
  setBusy,
  refresh,
  onClose,
}: {
  data: MagmaView;
  order: LiquidityOrder;
  channel?: Channel;
  busy: boolean;
  setBusy: (b: boolean) => void;
  refresh: () => void;
  onClose: () => void;
}) {
  const sats = order.invoice_sat ?? 0;
  const name = data.name ?? "Magma";
  // Main pays over the node's own channels: without enough outbound (the first channel
  // bought), only another wallet can.
  const fromMain =
    (data.outbound_sat == null || data.outbound_sat >= sats) && (data.main_balance_sat == null || data.main_balance_sat >= sats);
  const [from, setFrom] = useState<PayFrom>(fromMain ? "main" : "external");
  const [err, setErr] = useState<string | null>(null);
  const invoice = order.invoice ?? "";
  const waiting = order.state === "awaiting_payment";
  const pay = async () => {
    setBusy(true);
    setErr(null);
    try {
      await magma.pay(order.id, sats);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
      refresh();
    }
  };
  const s = stateLabel(order);
  const payer = order.paid_from === "external" ? "the wallet that paid" : "Main";
  return (
    <div className="space-y-4 text-sm">
      <div>
        <Amount msat={sats * 1000} big />
      </div>
      <OrderTerms order={order} waiting={waiting} channel={channel} />
      {!waiting ? (
        <Alert tone={s.tone === "danger" ? "danger" : "info"} title={s.text}>
          {order.state === "paying"
            ? "Main is paying the invoice."
            : order.state === "paid"
              ? `Payment is held by Magma. Your channel is not open yet. Keep waiting while Magma reports the seller's progress; if it never opens, ${payer} gets the sats back.`
              : order.state === "open"
                ? "Your node can receive over the new channel."
                : (order.error ?? "")}{" "}
          <Link to={LIQUIDITY_ORDERS} className="font-medium text-accent underline" onClick={onClose}>
            All orders
          </Link>
        </Alert>
      ) : (
        <>
          <div>
            <Tabs<PayFrom>
              tabs={[
                { id: "main", label: "From Main", muted: !fromMain },
                { id: "external", label: "Another wallet" },
              ]}
              value={from}
              onChange={setFrom}
            />
          </div>
          {from === "main" ? (
            <>
              {!fromMain && (
                <Alert tone="warn" title="Main cannot pay this">
                  Your node has no channel that can send {satAmount(sats)} yet, or Main does not hold them. Pay from
                  another wallet: this channel then becomes the node&apos;s first.
                </Alert>
              )}
              <p className="text-xs text-muted">
                The payment stays pending until the channel is open (usually a few blocks). If the seller never opens
                it, the payment fails and the sats return to Main.
              </p>
            </>
          ) : (
            <div className="flex flex-col items-center gap-3">
              <a href={`lightning:${invoice}`} aria-label="Open the invoice in a wallet">
                <QRCodeSVG
                  value={invoice.toUpperCase()}
                  size={200}
                  level="L"
                  marginSize={2}
                  className="h-auto w-full max-w-[200px] rounded-lg bg-white"
                />
              </a>
              <div className="flex w-full items-center gap-2 rounded-lg bg-surface-2 py-1 pl-3 pr-1">
                <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted" title={invoice}>
                  {shortInvoice(invoice)}
                </span>
                <CopyButton value={invoice} label="Copy invoice" />
              </div>
              <a href={`lightning:${invoice}`} className="text-sm font-medium text-accent">
                Open in wallet
              </a>
              <p className="flex items-center gap-2 text-xs text-muted">
                <Spinner size={12} className="shrink-0 animate-spin" /> Waiting for the payment: {name} tells Allod when
                it holds it. Until the channel is open the payment stays pending; if it never opens, the sats go back
                to that wallet.
              </p>
            </div>
          )}
        </>
      )}
      {err && <Alert tone="danger" title="Could not pay">{err}</Alert>}
      <div className="flex justify-end gap-2">
        <Button variant="ghost" onClick={onClose} disabled={busy}>
          {waiting ? "Not now" : "Close"}
        </Button>
        {waiting && from === "main" && (
          <Button onClick={() => void pay()} disabled={busy || !fromMain}>
            {busy ? "Paying…" : "Pay from Main"}
          </Button>
        )}
      </div>
    </div>
  );
}
