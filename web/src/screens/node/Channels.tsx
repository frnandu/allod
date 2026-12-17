import { ArrowsSplit, CaretDown, DotsThree, PencilSimple, Plus, Spinner } from "@phosphor-icons/react";
import { NodeLabel } from "../../components/NodeLabel";
import { useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router";
import useSWR from "swr";
import { AnchorReserveWarning } from "../../components/AnchorReserveWarning";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/card";
import { CopyButton, Disclosure, Empty, Field, Modal, Switch } from "../../components/ui/extras";
import { Tip } from "../../components/ui/tip";
import { Input } from "../../components/ui/input";
import { api, fetcher, type Balances, type Channel, type NodeInfo, type Peer } from "../../lib/api";
import { BuyLiquidityButton } from "../../components/BuyLiquidity";
import { parseSats, satAmount, sats, unitLabel, unitWord } from "../../lib/format";
import { cn, txUrl } from "../../lib/utils";
import { feeRate, useFeeEstimates } from "../../components/FeeEstimates";

/** The parts of a channel's capacity, from our side to theirs (msat): what we can send, our
 * reserve, what is neither (anchor outputs, the commitment fee, payments in flight), their
 * reserve, what we can receive. */
function parts(c: Channel) {
  const cap = c.capacity_sat * 1000 || 1;
  const mine = (c.reserve_sat ?? 0) * 1000;
  const theirs = (c.counterparty_reserve_sat ?? 0) * 1000;
  const other = Math.max(0, cap - c.outbound_capacity_msat - mine - theirs - c.inbound_capacity_msat);
  return { cap, send: c.outbound_capacity_msat, mine, other, theirs, receive: c.inbound_capacity_msat };
}

const msatText = (msat: number) => satAmount(Math.floor(msat / 1000));

/** Your routing fee on a channel, as set: a base in msat and a rate in ppm. */
function feeText(baseMsat: number, ppm: number) {
  return `${baseMsat.toLocaleString()} msat + ${ppm.toLocaleString()} ppm`;
}

/** What forwarding `sat` through you earns at that fee, in sats (rounded down, as paid). */
function feeFor(sat: number, baseMsat: number, ppm: number) {
  return Math.floor((baseMsat + (sat * 1000 * ppm) / 1_000_000) / 1000);
}

const EXAMPLE_SAT = 100_000;

/** The bar's looks, shared with the legend in the details. The fill: teal light enough for
 * dark text in light mode, deep enough for light text in dark mode (each theme's accent,
 * swapped). The locked parts tell apart by pattern: your reserve in the fill's teal (yours),
 * the anchors as dots, their reserve in grey stripes the other way (theirs). */
const SEND = "bg-[#2dd4bf] dark:bg-[#0f766e]";
const MINE =
  "bg-[repeating-linear-gradient(135deg,#2dd4bf_0_3px,transparent_3px_6px)] dark:bg-[repeating-linear-gradient(135deg,#14b8a6_0_3px,transparent_3px_6px)]";
const ANCHORS =
  "bg-[radial-gradient(circle,color-mix(in_oklab,var(--v-fg)_60%,transparent)_1px,transparent_1.5px)] bg-[length:4px_4px]";
const THEIRS = "bg-[repeating-linear-gradient(45deg,color-mix(in_oklab,var(--v-fg)_35%,transparent)_0_2px,transparent_2px_5px)]";
const RECEIVE = "bg-fg/10";

/** Who opened the channel, in a sentence. */
const opener = (c: Channel) => (c.is_outbound ? "you" : (c.alias ?? "the peer"));

/** The channel as one thick bar: what you can send (in colour, from the left), what is locked
 * (reserves, anchors: the hatched part), what you can receive (neutral, to the right), each
 * end's amount inside it. One text colour reads on both the fill and the rest: the fill is
 * the lighter teal under dark text in light mode (9.8:1), the deeper teal under light text in
 * dark mode (4.5:1), and the neutral part contrasts with the text in both.
 *
 * `share` (0 to 1) is the bar's width as part of the row. A bar too short to hold both
 * amounts has them next to it instead. */
function BalanceBar({ c, share }: { c: Channel; share: number }) {
  const row = useRef<HTMLDivElement>(null);
  const sendText = useRef<HTMLSpanElement>(null);
  const receiveText = useRef<HTMLSpanElement>(null);
  const [outside, setOutside] = useState(false);
  useEffect(() => {
    const el = row.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    // Measured against the row, whose width does not depend on where the amounts go.
    const fit = () => {
      const text = (sendText.current?.offsetWidth ?? 0) + (receiveText.current?.offsetWidth ?? 0);
      // 36px: the padding at both ends and the gap between the amounts.
      setOutside(share < 1 && el.clientWidth * share < text + 36);
    };
    const observer = new ResizeObserver(fit);
    observer.observe(el);
    return () => observer.disconnect();
  }, [share, c.outbound_capacity_msat, c.inbound_capacity_msat]);
  const p = parts(c);
  const pct = (msat: number) => (msat / p.cap) * 100;
  const send = pct(p.send);
  const locked = [
    { look: MINE, msat: p.mine, title: "Your reserve" },
    { look: ANCHORS, msat: p.other, title: "Anchors" },
    { look: THEIRS, msat: p.theirs, title: "Their reserve" },
  ];
  let at = send;
  return (
    <div ref={row} className={cn("relative flex items-center gap-2", !c.is_usable && "opacity-50")}>
      <div
        className={cn("relative h-7 min-w-2 overflow-hidden rounded-md", RECEIVE)}
        style={{ width: `${share * 100}%` }}
        role="img"
        aria-label={`Can send ${sats(p.send)}, can receive ${sats(p.receive)}`}
      >
        <div className={cn("absolute inset-y-0 left-0", SEND)} style={{ width: `${send}%` }} title={`Can send ${msatText(p.send)}`} />
        {locked.map((l) => {
          if (l.msat <= 0) return null;
          const left = at;
          at += pct(l.msat);
          return (
            <div
              key={l.title}
              className={cn("absolute inset-y-0", l.look)}
              style={{ left: `${left}%`, width: `${pct(l.msat)}%` }}
              title={`${l.title}: ${msatText(l.msat)}`}
            />
          );
        })}
      </div>
      {/* Over the bar (as wide as the bar then), or after it. */}
      <span
        aria-hidden
        className={cn(
          "flex items-center text-xs font-medium whitespace-nowrap tabular-nums text-fg",
          outside ? "shrink-0 gap-1.5" : "pointer-events-none absolute inset-y-0 left-0 justify-between gap-3 px-3",
        )}
        style={outside ? undefined : { width: `${share * 100}%` }}
      >
        <span ref={sendText} className={cn(outside && "text-accent")}>
          {msatText(p.send)}
        </span>
        {outside && <span className="text-muted">·</span>}
        <span ref={receiveText}>{msatText(p.receive)}</span>
      </span>
    </div>
  );
}

/** Whether the channel works now: a dot by the name, and its word on the line below. */
function status(c: Channel): { dot: string; text: string; pulse: boolean } {
  if (c.is_usable) return { dot: "bg-ok", text: "Active", pulse: false };
  if (c.is_channel_ready) return { dot: "bg-warn", text: "Offline", pulse: false };
  // LDK clears channel_ready while negotiating cooperative shutdown. Once the
  // funding transaction has enough confirmations, this is no longer an opening.
  if (
    c.confirmations != null &&
    c.confirmations_required != null &&
    c.confirmations >= c.confirmations_required
  ) {
    return { dot: "bg-warn", text: "Closing", pulse: false };
  }
  return { dot: "bg-warn", text: `Opening, ${c.confirmations ?? 0} of ${c.confirmations_required ?? 6}`, pulse: true };
}

/** A "…" button and the actions it opens; closes on a click elsewhere or Escape. */
function ActionsMenu({ label, items }: { label: string; items: { label: string; onSelect: () => void; danger?: boolean }[] }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    <div className="relative" ref={ref}>
      <button
        type="button"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="rounded-lg p-1.5 text-muted hover:bg-surface-2 hover:text-fg"
      >
        <DotsThree size={20} weight="bold" />
      </button>
      {open && (
        <div role="menu" aria-label={label} className="absolute right-0 z-20 mt-1 min-w-40 overflow-hidden rounded-lg border border-line bg-surface py-1 shadow-md">
          {items.map((i) => (
            <button
              key={i.label}
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                i.onSelect();
              }}
              className={`block w-full px-3 py-1.5 text-left text-sm hover:bg-surface-2 ${i.danger ? "text-danger" : ""}`}
            >
              {i.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** The splice still waiting to confirm: the newest one, not yet the channel's funding. */
function pendingSplice(c: Channel) {
  const last = c.fundings?.[c.fundings.length - 1];
  return last?.kind === "splice" && last.txid !== c.funding_txid ? last : null;
}

/** A splice waiting to confirm, and a way to pay a higher fee for it (the node picks the rate). */
function SpliceConfirming({ c, onDone }: { c: Channel; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const [msg, setMsg] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);
  return (
    <div className="flex flex-wrap items-center gap-2 text-xs">
      <Badge tone="warn">splice confirming</Badge>
      <Button
        size="sm"
        variant="ghost"
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          setMsg(null);
          try {
            await api.post(`/api/channels/${c.user_channel_id}/splice-bump`, { counterparty: c.counterparty_node_id });
            setMsg({ tone: "ok", text: "A higher-fee replacement was sent; its transaction appears here once agreed." });
            onDone();
          } catch (e) {
            setMsg({ tone: "danger", text: e instanceof Error ? e.message : String(e) });
          } finally {
            setBusy(false);
          }
        }}
      >
        {busy && <Spinner size={14} className="animate-spin" />} Speed up
      </Button>
      {msg && <span className={msg.tone === "ok" ? "text-ok" : "text-danger"}>{msg.text}</span>}
    </div>
  );
}

/** The transactions that funded the channel, as a timeline: its opening, then each splice. */
function Fundings({ c, network }: { c: Channel; network?: string }) {
  const list = c.fundings?.length ? c.fundings : c.funding_txid ? [{ txid: c.funding_txid, kind: "open" as const, seen_at: 0 }] : [];
  if (!list.length) return null;
  return (
    <ol className="relative space-y-2 border-l border-line pl-4">
      {list.map((f, i) => {
        const url = txUrl(network, f.txid);
        const short = `${f.txid.slice(0, 8)}…${f.txid.slice(-6)}`;
        const change = "change_sat" in f && f.change_sat ? Math.abs(f.change_sat) : null;
        const direction = "direction" in f ? f.direction : null;
        const label =
          f.kind === "open"
            ? "Opened"
            : direction === "out"
              ? "Splice out"
              : direction === "in"
                ? "Splice in"
                : "Splice";
        const last = i === list.length - 1;
        return (
          <li key={f.txid} className="relative">
            <span
              aria-hidden
              className={cn(
                "absolute -left-[21px] top-1 h-2 w-2 rounded-full ring-4 ring-surface",
                last ? "bg-accent" : "bg-line",
              )}
            />
            <span className="flex flex-wrap items-baseline justify-between gap-x-3">
              <span className="text-fg">
                {label}
                {change != null && (
                  <>
                    {" "}
                    {direction === "out" ? "−" : "+"}
                    {satAmount(change)}
                  </>
                )}
              </span>
              {url ? (
                <a href={url} target="_blank" rel="noreferrer" className="font-mono text-accent underline-offset-2 hover:underline" title={f.txid}>
                  {short}
                </a>
              ) : (
                <span className="font-mono text-muted" title={f.txid}>
                  {short}
                </span>
              )}
            </span>
          </li>
        );
      })}
    </ol>
  );
}

/** The bar's parts in its order, each with its look. */
function BarLegend({ c }: { c: Channel }) {
  const p = parts(c);
  const items: { look: string; amount: number; text: string; locked?: boolean }[] = [
    { look: SEND, amount: p.send, text: "can send" },
    { look: MINE, amount: p.mine, text: "your reserve", locked: true },
    { look: ANCHORS, amount: p.other, text: "anchors", locked: true },
    { look: THEIRS, amount: p.theirs, text: "their reserve", locked: true },
    { look: RECEIVE, amount: p.receive, text: "can receive" },
  ];
  return (
    <ul className="flex flex-wrap gap-x-5 gap-y-2" aria-label="What the bar shows">
      {items
        .filter((i) => i.amount > 0 || !i.locked)
        .map((i) => (
          <li key={i.text} className="inline-flex items-center gap-2">
            <span aria-hidden className={cn("h-3 w-5 shrink-0 rounded-[3px] ring-1 ring-inset ring-fg/15", i.look)} />
            <span>
              <span className="font-medium tabular-nums">{msatText(i.amount)}</span> <span className="text-muted">{i.text}</span>
            </span>
          </li>
        ))}
    </ul>
  );
}

/** What the locked parts of the bar are, for the tip next to the legend. */
function LockedTip({ c }: { c: Channel }) {
  return (
    <>
      <span className="block">
        <b>Reserves</b>: what each side must keep in the channel, so cheating would cost it. They cannot be sent and come
        back when the channel closes.
      </span>
      <span className="mt-1.5 block">
        <b>Anchors</b>: two outputs of 330 sats, paid by {opener(c)} as the opener (with any commitment fee or payment in
        flight). They let either side speed up a force close; a cooperative close returns them to the opener.
      </span>
    </>
  );
}

function Detail({ label, children, className, tip }: { label: string; children: React.ReactNode; className?: string; tip?: React.ReactNode }) {
  return (
    <div className={cn("min-w-0", className)}>
      <dt className="flex items-center gap-1 text-muted">
        {label}
        {tip && <Tip label={`About: ${label}`}>{tip}</Tip>}
      </dt>
      <dd className="mt-0.5 min-w-0">{children}</dd>
    </div>
  );
}

/** Whether bars are drawn as wide as their channel's size, remembered per browser. */
const SCALE_KEY = "allod.channels.proportional-bars";

function useScaledBars() {
  const [scaled, setScaled] = useState(() => {
    try {
      return localStorage.getItem(SCALE_KEY) === "1";
    } catch {
      return false;
    }
  });
  const set = (on: boolean) => {
    setScaled(on);
    try {
      if (on) localStorage.setItem(SCALE_KEY, "1");
      else localStorage.removeItem(SCALE_KEY);
    } catch {
      // Storage blocked: the choice lasts until the page is left.
    }
  };
  return [scaled, set] as const;
}

/** One channel as a table row; its details open below it. */
function ChannelRow({
  c,
  network,
  actions,
  onChanged,
  onEditFees,
  barShare,
  openInitially,
}: {
  c: Channel;
  /** The bar's width as part of the full one, 0 to 1. */
  barShare: number;
  network?: string;
  actions: { label: string; onSelect: () => void; danger?: boolean }[];
  onChanged: () => void;
  /** Public channels only: opens the editor of your routing fee. */
  onEditFees?: () => void;
  openInitially?: boolean;
}) {
  const [open, setOpen] = useState(!!openInitially);
  const base = c.fee_base_msat ?? 0;
  const ppm = c.fee_ppm ?? 0;
  const detailsId = `channel-${c.user_channel_id}-details`;
  const name = c.alias ?? `${c.counterparty_node_id.slice(0, 10)}…`;
  const kind = c.is_announced ? "Public" : "Private";
  const st = status(c);
  return (
    <div className="px-4 py-4 sm:px-5">
      <div className="grid grid-cols-[1fr_auto] items-start gap-x-6 gap-y-4 md:grid-cols-[minmax(12rem,16rem)_1fr_auto] md:items-center">
        <div className="min-w-0">
          <div className="flex min-w-0 items-center gap-2 font-medium">
            <span className="relative flex h-2 w-2 shrink-0" aria-hidden>
              {st.pulse && <span className={cn("absolute inline-flex h-full w-full rounded-full opacity-60 motion-safe:animate-ping", st.dot)} />}
              <span className={cn("relative inline-flex h-2 w-2 rounded-full", st.dot)} />
            </span>
            <NodeLabel pubkey={c.counterparty_node_id} alias={c.alias} head={10} tail={6} aliasOnly />
            {c.counterparty_supports_splicing && (
              <Tip label="Supports splicing" trigger={<ArrowsSplit size={13} aria-hidden />}>
                Supports splicing: {unitWord()} can be added to this channel from on-chain (splice in) or moved out to an
                on-chain address (splice out) without closing it.
              </Tip>
            )}
          </div>
          <p className="mt-1 truncate pl-4 text-xs text-muted">
            <span className={cn(!c.is_usable && "text-warn")} title={c.is_channel_ready ? undefined : "Confirmations of the funding transaction"}>
              {st.text}
            </span>
            <span aria-hidden> · </span>
            <span title={c.is_announced ? "Announced to the network: routes payments for others." : "Not announced: used only for your own payments."}>{kind}</span>
            <span aria-hidden> · </span>
            <span className="tabular-nums">{satAmount(c.capacity_sat)}</span>
          </p>
        </div>
        {/* A click on the bar opens the details too; the chevron is the keyboard's way in. */}
        <div
          className="col-span-2 cursor-pointer rounded-md transition hover:brightness-95 dark:hover:brightness-110 md:col-span-1 md:col-start-2 md:row-start-1"
          onClick={() => setOpen(!open)}
          data-testid="channel-bar"
        >
          <BalanceBar c={c} share={barShare} />
        </div>
        <span className="col-start-2 row-start-1 flex items-center justify-end md:col-start-3">
          <button
            type="button"
            aria-label="Details"
            aria-expanded={open}
            aria-controls={detailsId}
            onClick={() => setOpen(!open)}
            className="rounded-lg p-1.5 text-muted hover:bg-surface-2 hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
          >
            <CaretDown size={16} className={cn("transition-transform", open && "rotate-180")} />
          </button>
          <ActionsMenu label={`Channel actions: ${name}`} items={actions} />
        </span>
      </div>
      {pendingSplice(c) && (
        <div className="mt-2">
          <SpliceConfirming c={c} onDone={onChanged} />
        </div>
      )}
      <div id={detailsId} hidden={!open} className="mt-4 rounded-lg bg-surface-2/60 p-4 text-xs md:ml-[calc(min(16rem,100%)+1.5rem)]">
        <dl className="grid gap-x-6 gap-y-3 sm:grid-cols-2 lg:grid-cols-4">
          <Detail label="On the bar" className="sm:col-span-2 lg:col-span-4" tip={<LockedTip c={c} />}>
            <div className="mt-1.5">
              <BarLegend c={c} />
            </div>
          </Detail>
          <Detail label="Peer" className="sm:col-span-2">
            <span className="flex items-start gap-1.5">
              <span className="min-w-0 break-all font-mono">{c.counterparty_node_id}</span>
              <CopyButton value={c.counterparty_node_id} label="Copy the peer's ID" compact />
            </span>
          </Detail>
          <Detail label="Channel ID" className="sm:col-span-2">
            <span className="flex items-center gap-1.5">
              <span className="truncate font-mono" title={c.channel_id}>
                {c.channel_id.slice(0, 16)}…{c.channel_id.slice(-8)}
              </span>
              <CopyButton value={c.channel_id} label="Copy the channel ID" compact />
            </span>
          </Detail>
          <Detail label="Opened by">{c.is_outbound ? "You" : (c.alias ?? "The peer")}</Detail>
          {c.is_announced && (
            <Detail
              label="Your routing fee"
              tip={
                <>
                  What others pay you to route a payment through you over this channel:{" "}
                  {satAmount(feeFor(EXAMPLE_SAT, base, ppm))} on a {satAmount(EXAMPLE_SAT)} payment.
                </>
              }
            >
              <span className="flex flex-wrap items-center gap-x-2">
                <span className="tabular-nums">{feeText(base, ppm)}</span>
                {onEditFees && (
                  <button
                    type="button"
                    onClick={onEditFees}
                    aria-label={`Edit your routing fee: ${feeText(base, ppm)}`}
                    className="inline-flex items-center gap-1 rounded text-accent hover:underline"
                  >
                    <PencilSimple size={12} aria-hidden /> Edit
                  </button>
                )}
              </span>
            </Detail>
          )}
          {c.counterparty_fee_base_msat != null && c.counterparty_fee_ppm != null && (
            <Detail
              label="Their fee to reach you"
              tip={
                <>
                  Set by {c.alias ?? "the peer"}: what someone paying you through this channel pays it on top,{" "}
                  {satAmount(feeFor(EXAMPLE_SAT, c.counterparty_fee_base_msat, c.counterparty_fee_ppm))} on a{" "}
                  {satAmount(EXAMPLE_SAT)} payment. Payments you send from your node never pay it.
                </>
              }
            >
              <span className="tabular-nums">{feeText(c.counterparty_fee_base_msat, c.counterparty_fee_ppm)}</span>
            </Detail>
          )}
          <Detail label="History" className="sm:col-span-2 lg:col-span-4">
            <div className="mt-1">
              <Fundings c={c} network={network} />
            </div>
          </Detail>
        </dl>
      </div>
    </div>
  );
}

/** What the active channels can send and receive together. */
function Totals({ channels }: { channels: Channel[] }) {
  const usable = channels.filter((c) => c.is_usable);
  const send = usable.reduce((a, c) => a + c.outbound_capacity_msat, 0);
  const receive = usable.reduce((a, c) => a + c.inbound_capacity_msat, 0);
  return (
    <p className="text-sm text-muted">
      {usable.length ? (
        <>
          <span className="font-mono font-medium tabular-nums text-accent">{satAmount(Math.floor(send / 1000))}</span> to send and{" "}
          <span className="font-mono font-medium tabular-nums text-fg">{satAmount(Math.floor(receive / 1000))}</span>{" "}
          to receive over {usable.length === 1 ? "1 active channel" : `${usable.length} active channels`}
        </>
      ) : (
        "No channel is active yet."
      )}
    </p>
  );
}

export function Channels() {
  const [params] = useSearchParams();
  const focusChannel = params.get("channel");
  const { data, mutate } = useSWR<Channel[]>("/api/channels", fetcher, { refreshInterval: 15000 });
  const { data: node } = useSWR<NodeInfo>("/api/node", fetcher);
  const { data: balances } = useSWR<Balances>("/api/balances", fetcher, { refreshInterval: 30000 });
  const [openForm, setOpenForm] = useState(false);
  const [editing, setEditing] = useState<Channel | null>(null);
  const [closing, setClosing] = useState<Channel | null>(null);
  const [splicing, setSplicing] = useState<{ channel: Channel; direction: "in" | "out" } | null>(null);
  const [scaled, setScaled] = useScaledBars();
  const largest = Math.max(1, ...(data ?? []).map((c) => c.capacity_sat));
  // Splicing needs both sides: this node, and the peer (it said so when it connected).
  const canSplice = (c: Channel) => !!node?.capabilities.splicing && c.is_usable && !!c.counterparty_supports_splicing;

  return (
    <div className="space-y-4">
      {data && balances && <AnchorReserveWarning channels={data} spendableSat={balances.onchain.spendable_sat} />}
      <div className="flex flex-wrap items-center justify-between gap-3">
        {data?.length ? <Totals channels={data} /> : <span />}
        <div className="flex flex-wrap gap-2">
          <BuyLiquidityButton variant="secondary" />
          <Button onClick={() => setOpenForm(true)}><Plus size={16} /> Open channel</Button>
        </div>
      </div>
      {data?.length ? (
        <Card className="divide-y divide-line overflow-visible">
          {/* The list's header: what changes how the channels below are shown. */}
          <div className="flex flex-wrap items-center justify-end gap-x-5 gap-y-2 px-4 py-2.5 sm:px-5">
            <span className="flex items-center gap-2 text-xs text-muted">
              <span aria-hidden>Bars sized by capacity</span>
              <Switch small label="Bars sized by capacity" checked={scaled} onChange={setScaled} />
            </span>
          </div>
          {data.map((c) => (
            <ChannelRow
              key={c.user_channel_id}
              c={c}
              barShare={scaled ? c.capacity_sat / largest : 1}
              network={node?.network}
              onChanged={() => void mutate()}
              onEditFees={c.is_announced ? () => setEditing(c) : undefined}
              openInitially={c.user_channel_id === focusChannel}
              actions={[
                ...(canSplice(c)
                  ? [
                      { label: "Splice in", onSelect: () => setSplicing({ channel: c, direction: "in" }) },
                      { label: "Splice out", onSelect: () => setSplicing({ channel: c, direction: "out" }) },
                    ]
                  : []),
                // Routing fees only matter on a public channel: nobody routes over a private one.
                ...(c.is_announced ? [{ label: "Routing fees", onSelect: () => setEditing(c) }] : []),
                { label: "Close channel", onSelect: () => setClosing(c), danger: true },
              ]}
            />
          ))}
        </Card>
      ) : (
        <Empty>
          {data
            ? "No channels yet. Open one to send over Lightning, or buy inbound liquidity to receive."
            : "Loading…"}
        </Empty>
      )}
      <OpenChannel open={openForm} onClose={() => setOpenForm(false)} onDone={() => void mutate()} />
      {editing && <EditFees channel={editing} onClose={() => setEditing(null)} onDone={() => void mutate()} />}
      {splicing && (
        <SpliceChannel
          channel={splicing.channel}
          direction={splicing.direction}
          onchainSat={balances?.onchain.spendable_sat ?? null}
          onClose={() => setSplicing(null)}
          onDone={() => void mutate()}
        />
      )}
      {closing && <CloseChannel channel={closing} canForce={!!node?.capabilities.force_close} onClose={() => setClosing(null)} onDone={() => void mutate()} />}
    </div>
  );
}

/** Peer choice: a connected peer's node ID, or "other" for one typed in. */
const OTHER = "other";

function OpenChannel({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: () => void }) {
  const { data: peers } = useSWR<Peer[]>(open ? "/api/peers" : null, fetcher);
  const connected = (peers ?? []).filter((p) => p.is_connected);
  const [choice, setChoice] = useState<string | null>(null);
  // A connected peer first, when there is one.
  const picked = choice ?? connected[0]?.node_id ?? OTHER;
  const peer = connected.find((p) => p.node_id === picked);
  const [uri, setUri] = useState("");
  const [amount, setAmount] = useState("");
  // Private unless asked: a public channel announces the node and routes for others.
  const [isPublic, setPublic] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const target = peer ? { pubkey: peer.node_id, address: peer.address } : { pubkey: uri.trim() };
  const ready = peer ? true : uri.includes("@");
  return (
    <Modal open={open} onClose={onClose} title="Open a channel">
      <div className="space-y-4">
        <Field label="Peer" hint={peer ? peer.address : "node_id@host:port"}>
          {connected.length > 0 && (
            <select
              aria-label="Peer"
              className="mb-2 h-10 w-full rounded-lg border border-line bg-surface px-3 text-sm"
              value={picked}
              onChange={(e) => setChoice(e.target.value)}
            >
              {connected.map((p) => (
                <option key={p.node_id} value={p.node_id}>
                  {p.alias ? `${p.alias} (${p.node_id.slice(0, 10)}…)` : `${p.node_id.slice(0, 16)}…`}
                </option>
              ))}
              <option value={OTHER}>Another node…</option>
            </select>
          )}
          {!peer && (
            <Input
              aria-label="Peer address"
              value={uri}
              onChange={(e) => setUri(e.target.value)}
              placeholder="03abc…@203.0.113.1:9735"
              spellCheck={false}
            />
          )}
        </Field>
        <Field label={`Amount (${unitLabel()})`} hint={`At least ${satAmount(20_000)}, paid from your on-chain balance.`}>
          <Input inputMode="numeric" value={amount} onChange={(e) => setAmount(e.target.value)} />
        </Field>
        <Disclosure label="Advanced">
          <label className="flex items-start gap-2">
            <input type="checkbox" className="mt-1" checked={isPublic} onChange={(e) => setPublic(e.target.checked)} />
            <span className="inline-flex items-center gap-1">
              Public channel
              <Tip label="About public channels">
                Announced to the network, so it can route payments for others. Private keeps it between your node and the
                peer.
              </Tip>
            </span>
          </label>
        </Disclosure>
        {error && <Alert tone="danger" title="Could not open the channel">{error}</Alert>}
        <Button
          className="w-full"
          disabled={busy || !ready || !parseSats(amount)}
          onClick={async () => {
            setBusy(true);
            setError(null);
            try {
              await api.post("/api/channels", { ...target, amount_sat: parseSats(amount), public: isPublic });
              onDone();
              onClose();
            } catch (e) {
              setError(e instanceof Error ? e.message : String(e));
            } finally {
              setBusy(false);
            }
          }}
        >
          {busy && <Spinner size={16} className="animate-spin" />} Open channel
        </Button>
      </div>
    </Modal>
  );
}

/** Whole numbers only, as LDK takes them (u32). */
const U32 = /^\d{1,10}$/;

function EditFees({ channel, onClose, onDone }: { channel: Channel; onClose: () => void; onDone: () => void }) {
  const [base, setBase] = useState(String(channel.fee_base_msat ?? 0));
  const [ppm, setPpm] = useState(String(channel.fee_ppm ?? 0));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const valid = U32.test(base.trim()) && U32.test(ppm.trim()) && Number(base) <= 4_294_967_295 && Number(ppm) <= 4_294_967_295;
  const changed = Number(base) !== (channel.fee_base_msat ?? 0) || Number(ppm) !== (channel.fee_ppm ?? 0);
  const name = channel.alias ?? `${channel.counterparty_node_id.slice(0, 10)}…`;
  return (
    <Modal open onClose={onClose} title="Routing fee">
      <form
        className="space-y-4"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!valid || !changed) return;
          setBusy(true);
          setError(null);
          try {
            await api.patch(`/api/channels/${channel.user_channel_id}`, {
              counterparty: channel.counterparty_node_id,
              fee_base_msat: Number(base),
              fee_ppm: Number(ppm),
            });
            onDone();
            onClose();
          } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
          } finally {
            setBusy(false);
          }
        }}
      >
        <p className="flex items-center gap-1 text-sm text-muted">
          What payments routed through you to {name} pay you.
          <Tip label="When it applies">The network learns a new fee from your next channel update, within minutes.</Tip>
        </p>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Base fee (msat)" tip="Charged on every payment routed through you. 1,000 msat = 1 sat.">
            <Input inputMode="numeric" value={base} onChange={(e) => setBase(e.target.value)} aria-invalid={!U32.test(base.trim())} />
          </Field>
          <Field label="Rate (ppm)" tip="Parts per million of the amount: 1,000 ppm = 0.1%.">
            <Input inputMode="numeric" value={ppm} onChange={(e) => setPpm(e.target.value)} aria-invalid={!U32.test(ppm.trim())} />
          </Field>
        </div>
        {valid ? (
          <p className="rounded-lg bg-surface-2 px-3 py-2 text-sm" aria-live="polite">
            A {satAmount(EXAMPLE_SAT)} payment routed through you pays you{" "}
            <span className="font-medium tabular-nums">{satAmount(feeFor(EXAMPLE_SAT, Number(base), Number(ppm)))}</span>.
          </p>
        ) : (
          <p className="text-sm text-danger">Both fees are whole numbers, 0 or more.</p>
        )}
        {error && <Alert tone="danger" title="Could not update">{error}</Alert>}
        <Button type="submit" className="w-full" disabled={!valid || !changed || busy}>
          {busy && <Spinner size={14} className="animate-spin" />} Save
        </Button>
      </form>
    </Modal>
  );
}

function CloseChannel({ channel, canForce, onClose, onDone }: { channel: Channel; canForce: boolean; onClose: () => void; onDone: () => void }) {
  const [force, setForce] = useState(false);
  const [confirm, setConfirm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const word = channel.user_channel_id.slice(0, 6);
  return (
    <Modal open onClose={onClose} title="Close channel">
      <div className="space-y-4">
        <p className="text-sm text-muted">The channel balance returns to your on-chain wallet.</p>
        {canForce && (
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} /> Force close (peer offline)
          </label>
        )}
        {force && (
          <Alert tone="danger" title="Force close locks your funds for days">
            Your share is only spendable after a time lock, and the closing fee is higher. Type <b className="font-mono">{word}</b> to confirm.
            <Input className="mt-2" value={confirm} onChange={(e) => setConfirm(e.target.value)} />
          </Alert>
        )}
        {error && <Alert tone="danger" title="Could not close">{error}</Alert>}
        <Button
          variant="danger"
          className="w-full"
          disabled={force && confirm !== word}
          onClick={async () => {
            try {
              await api.del(`/api/channels/${channel.user_channel_id}?counterparty=${channel.counterparty_node_id}&force=${force}`);
              onDone();
              onClose();
            } catch (e) {
              setError(e instanceof Error ? e.message : String(e));
            }
          }}
        >
          {force ? "Force close" : "Close channel"}
        </Button>
      </div>
    </Modal>
  );
}

/** About the size of a splice transaction (vbytes): the channel's shared input and output,
 * one wallet input and change. More wallet inputs make it bigger. */
const SPLICE_VBYTES = 300;

/** Adds on-chain funds to a channel (in) or moves channel funds on-chain (out) without
 * closing it: one on-chain transaction replaces the channel's funding, and the channel
 * stays usable meanwhile. */
function SpliceChannel({
  channel,
  direction,
  onchainSat,
  onClose,
  onDone,
}: {
  channel: Channel;
  direction: "in" | "out";
  onchainSat: number | null;
  onClose: () => void;
  onDone: () => void;
}) {
  const [amount, setAmount] = useState("");
  const [address, setAddress] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  // Splice in everything the node can spare: it works out the fee and its anchor reserve.
  const [all, setAll] = useState(false);
  const sats = parseSats(amount);
  // ldk-node funds a splice at Bitcoin Core's 12-block estimate, up to 1.5× if the peer
  // asks; the rate cannot be chosen.
  const { data: fees } = useFeeEstimates();
  const rate = fees?.targets.find((t) => t.blocks === 12)?.sat_per_vb ?? null;
  // A splice in pays the transaction's fee from the same on-chain funds: about
  // SPLICE_VBYTES at the rate (a shared channel input and output, one of ours and change).
  const feeGuess = direction === "in" ? Math.ceil(SPLICE_VBYTES * (rate ?? 1)) : 0;
  const max =
    direction === "in"
      ? onchainSat != null
        ? Math.max(0, onchainSat - feeGuess)
        : null
      : Math.floor(channel.outbound_capacity_msat / 1000);
  const tooMuch = !all && !!sats && max != null && sats > max;
  if (done)
    return (
      <Modal open onClose={onClose} title={direction === "in" ? "Splice in started" : "Splice out started"}>
        <div className="space-y-4 text-sm">
          <p>
            The new funding transaction is on its way. The channel stays usable meanwhile; its new capacity counts once
            the transaction confirms.
          </p>
          <Button className="w-full" onClick={onClose}>
            Done
          </Button>
        </div>
      </Modal>
    );
  return (
    <Modal open onClose={onClose} title={direction === "in" ? "Splice in" : "Splice out"}>
      <div className="space-y-4">
        <p className="flex items-center gap-1 text-sm text-muted">
          {direction === "in"
            ? `Adds ${unitWord()} from your on-chain balance to this channel.`
            : `Moves ${unitWord()} from this channel to an on-chain address.`}
          <Tip label="How a splice works">
            {direction === "in"
              ? "So you can send more over it. No new channel: one on-chain transaction, its fee paid from your on-chain balance."
              : "Without closing it: one on-chain transaction, its fee taken from the channel."}{" "}
            The channel stays usable meanwhile.
          </Tip>
        </p>
        <Field
          label={`Amount (${unitLabel()})`}
          hint={
            max != null
              ? direction === "in"
                ? `Up to about ${satAmount(max)}: your ${satAmount(onchainSat ?? 0)} confirmed on-chain, less about ${satAmount(feeGuess)} for the transaction's fee.`
                : `Up to ${satAmount(max)} (what you can send over it; the reserve stays).`
              : undefined
          }
        >
          <Input
            inputMode="numeric"
            value={all ? "" : amount}
            placeholder={all ? "All the node can spare" : undefined}
            disabled={all}
            onChange={(e) => setAmount(e.target.value)}
          />
        </Field>
        {direction === "in" && (
          <label className="flex items-start gap-2 text-sm">
            <input type="checkbox" className="mt-1" checked={all} onChange={(e) => setAll(e.target.checked)} />
            <span className="inline-flex items-center gap-1">
              Use all
              <Tip label="About using all">
                The node adds all the confirmed on-chain funds it can, after the fee and any on-chain reserve it keeps for
                anchor channels.
              </Tip>
            </span>
          </label>
        )}
        {direction === "out" && (
          <Field label="Address (optional)" hint="Empty: your node's own on-chain wallet.">
            <Input value={address} onChange={(e) => setAddress(e.target.value)} placeholder="bc1…" spellCheck={false} />
          </Field>
        )}
        <p className="flex items-center gap-1 rounded-lg bg-surface-2 p-3 text-xs text-muted">
          Fee rate: <span className="font-mono text-fg">{rate != null ? `about ${feeRate(rate)} sat/vB` : "no estimate yet"}</span>
          <Tip label="About the fee rate">
            Bitcoin Core&apos;s estimate for confirming within about 2 hours (Low priority). The node picks it, up to 1.5× if the
            peer asks for more; if fees rise before it confirms, use Speed up on the channel.
          </Tip>
        </p>
        {tooMuch && <p className="text-xs text-warn">More than is available.</p>}
        {error && <Alert tone="danger" title="Could not splice">{error}</Alert>}
        <Button
          className="w-full"
          disabled={busy || (!all && !sats) || tooMuch}
          onClick={async () => {
            setBusy(true);
            setError(null);
            try {
              await api.post(`/api/channels/${channel.user_channel_id}/splice-${direction}`, {
                counterparty: channel.counterparty_node_id,
                ...(all ? { all: true } : { amount_sat: sats }),
                ...(direction === "out" && address.trim() ? { address: address.trim() } : {}),
              });
              onDone();
              setDone(true);
            } catch (e) {
              setError(e instanceof Error ? e.message : String(e));
            } finally {
              setBusy(false);
            }
          }}
        >
          {busy && <Spinner size={16} className="animate-spin" />} {direction === "in" ? "Splice in" : "Splice out"}
        </Button>
      </div>
    </Modal>
  );
}
