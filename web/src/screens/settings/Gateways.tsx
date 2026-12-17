import { useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { CaretRight, DownloadSimple, HardDrives, Plus, Spinner, Trash } from "@phosphor-icons/react";
import { QRCodeSVG } from "qrcode.react";
import { LnvpsLogo, ShcLogo } from "../../components/ProviderLogos";
import useSWR, { mutate as mutateKey } from "swr";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card, CardContent } from "../../components/ui/card";
import { CopyButton, Field, Modal } from "../../components/ui/extras";
import { Tip } from "../../components/ui/tip";
import { Input } from "../../components/ui/input";
import {
  domains as api,
  type Domains,
  type GatewayEntry,
  type GatewayProvider,
  type GatewayState,
  type LnvpsQuote,
  type RentedProgress,
  type ShcAccount,
  type ShcQuote,
  type ShcTermPreview,
  type ShcTerm,
} from "../../lib/api";
import { useNow } from "../../lib/useNow";
import { cn } from "../../lib/utils";
import { Footer, message, useDomains } from "./Domains";
import { satAmount, unitWord } from "../../lib/format";

/**
 * Settings → Gateways (SPEC §12.7, §12.8): small public servers that pass HTTPS through
 * to this node over WireGuard, so domains answer every wallet without showing the home
 * IP. The owner's own server, or one Allod rents at LNVPS or Sovereign Hybrid Compute (SHC).
 */

const STATE: Record<GatewayState, { tone: "ok" | "warn" | "danger" | "neutral"; label: string }> = {
  active: { tone: "ok", label: "Active" },
  setup: { tone: "warn", label: "Waiting for the first connection" },
  offline: { tone: "danger", label: "Offline" },
  ordering: { tone: "warn", label: "Being bought" },
  expired: { tone: "danger", label: "Expired" },
  error: { tone: "danger", label: "Problem" },
};

function ago(t: number | null): string {
  if (!t) return "never";
  const s = Math.max(0, Math.floor(Date.now() / 1000) - t);
  if (s < 90) return `${s} s ago`;
  if (s < 5400) return `${Math.round(s / 60)} min ago`;
  if (s < 172_800) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86_400)} days ago`;
}

function date(t: number | null): string {
  return t ? new Date(t * 1000).toLocaleDateString() : "—";
}

/** `m:ss` (or `h:mm:ss`) for a number of seconds. */
function clock(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

type Progress = RentedProgress;
type Step = "order" | "pay" | "provision" | "setup" | "done";

/** The rented providers' own websites. */
const PROVIDER_SITE = { lnvps: "https://lnvps.net", shc: "https://blesta.sovereignhybridcompute.com/" } as const;

function ProviderLink({ provider, children }: { provider: keyof typeof PROVIDER_SITE; children: ReactNode }) {
  return (
    <a
      href={PROVIDER_SITE[provider]}
      target="_blank"
      rel="noopener noreferrer"
      className="underline decoration-line underline-offset-2 hover:decoration-current"
    >
      {children}
    </a>
  );
}

function LnvpsLoginKey() {
  const [nsec, setNsec] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    const hide = () => { if (document.hidden) setNsec(null); };
    document.addEventListener("visibilitychange", hide);
    return () => document.removeEventListener("visibilitychange", hide);
  }, []);
  async function reveal() {
    if (!window.confirm("This key controls your LNVPS account and its servers. Reveal it only on a private screen. Import it into a trusted Nostr signer; never paste it into a website or chat.")) return;
    setBusy(true);
    setError("");
    try { setNsec((await api.lnvpsLoginKey()).nsec); }
    catch (e) { setError(message(e)); }
    finally { setBusy(false); }
  }
  return <div className="mt-2 space-y-2 text-xs">
    <p className="text-muted">Manage this account at <ProviderLink provider="lnvps">LNVPS dashboard</ProviderLink> with a Nostr signer holding this account key.</p>
    {nsec ? <div className="flex flex-wrap items-center gap-2">
      <code className="max-w-full break-all rounded bg-surface-2 p-2">{nsec}</code>
      <CopyButton value={nsec} label="Copy LNVPS login key" />
      <Button variant="ghost" size="sm" onClick={() => setNsec(null)}>Hide key</Button>
    </div> : <Button variant="secondary" size="sm" disabled={busy} onClick={reveal}>Reveal LNVPS login key</Button>}
    {error && <p className="text-danger">{error}</p>}
  </div>;
}

const PROVIDER: Record<GatewayProvider, string> = {
  manual: "Your server",
  lnvps: "LNVPS",
  shc: "Sovereign Hybrid Compute",
};

/** A rented gateway's purchase, under its current or older name. */
function progressOf(g: GatewayEntry): Progress | null {
  return g.progress ?? g.lnvps ?? null;
}

/** The purchase steps, with how long each usually takes. */
const STEPS: { step: Step; label: (g: GatewayEntry) => string; usually: (g: GatewayEntry) => string }[] = [
  {
    step: "order",
    label: () => "Order the server",
    usually: (g) => (g.provider === "lnvps" ? "a few seconds (1–2 min if LNVPS wants an email)" : "a few seconds"),
  },
  {
    step: "pay",
    label: (g) => (g.provider === "shc" ? "Buy account credit from Main and pay with it" : "Pay it from Main"),
    usually: (g) => (g.provider === "shc" ? "under a minute" : "a few seconds"),
  },
  { step: "provision", label: () => "Wait for its IP address", usually: () => "1–3 min" },
  {
    step: "setup",
    label: () => "Set it up over SSH",
    usually: () => "1–5 min (longer while the new server installs its first updates)",
  },
  { step: "done", label: (g) => (g.state === "active" ? "Running" : "Wait for the tunnel"), usually: () => "under 2 min" },
];

/** What the rented server is, in a few words. */
function planText(g: GatewayEntry, p: Progress): string {
  if (g.provider === "shc") {
    return `${p.plan.name ?? "Server"}, ${p.plan.template ?? "Debian"}, ${p.plan.region || "SHC"}, paid by the ${p.plan.term ?? "month"}`;
  }
  return `${p.plan.image}, ${p.plan.region}`;
}

/** Main is short, or the owner pays from another wallet: the invoice for that (once there is one). */
function waitingInvoice(p: Progress): { invoice: string | null; sats: number; elsewhere: boolean } | null {
  if (!p.needs_funds && !p.pay_externally) return null;
  if (p.step !== "pay" && p.step !== "renew" && p.step !== "term") return null;
  const x = p.topup ?? p.payment;
  if (x?.tx) return null;
  return {
    invoice: x?.invoice ?? null,
    sats: x ? ("sats" in x ? x.sats : x.amount_sats) : 0,
    elsewhere: !!p.pay_externally,
  };
}

const linkButton = "text-sm text-accent underline decoration-accent/40 underline-offset-2 hover:decoration-accent";

/**
 * Main is short: the owner adds funds, or says they will pay from another wallet. Then
 * Main pays none of it, and the provider's invoice shows as a QR code until it is paid.
 */
function PayElsewhere({
  invoice,
  sats,
  elsewhere,
  provider,
  onElsewhere,
}: {
  invoice: string | null;
  sats: number;
  elsewhere: boolean;
  provider: string;
  onElsewhere: (on: boolean) => void;
}) {
  if (!elsewhere) {
    return (
      <div className="space-y-2 rounded-lg border border-warn/60 p-3">
        <p>
          <span className="font-medium">Main does not have enough to pay {satAmount(sats)}.</span>{" "}
          <span className="text-muted">Add funds to Main and Allod pays it by itself.</span>
        </p>
        <button type="button" className={linkButton} onClick={() => onElsewhere(true)}>
          I will pay it from another wallet
        </button>
      </div>
    );
  }
  return (
    <div className="space-y-3 rounded-lg border border-line p-3">
      <p>
        <span className="font-medium">Pay {sats ? `${satAmount(sats)} ` : ""}from another wallet.</span>{" "}
        <span className="text-muted">Main pays none of it; {provider} confirms the payment here.</span>
      </p>
      {invoice ? (
        <div className="flex flex-col items-center gap-2">
          <a href={`lightning:${invoice}`} aria-label="Open the invoice in a wallet">
            <QRCodeSVG value={invoice.toUpperCase()} size={220} level="L" marginSize={2} className="h-auto w-full max-w-[220px] rounded-lg bg-white" />
          </a>
          <div className="flex gap-2">
            <CopyButton value={invoice} label="Copy invoice" />
            <a href={`lightning:${invoice}`} className="inline-flex h-8 items-center rounded-full px-3 text-sm text-accent">
              Open in wallet
            </a>
          </div>
          <p className="flex items-center gap-2 text-xs text-muted">
            <Spinner size={12} className="animate-spin" /> Waiting for the payment…
          </p>
        </div>
      ) : (
        <p className="flex items-center gap-2 text-muted">
          <Spinner size={14} className="animate-spin" /> Getting an invoice from {provider}…
        </p>
      )}
      <p className="text-center">
        <button type="button" className={linkButton} onClick={() => onElsewhere(false)}>
          Let Allod pay it from Main instead
        </button>
      </p>
    </div>
  );
}

/** The currency a rented gateway's cap is in by default. */
function capCurrency(g: GatewayEntry, p: Progress): string {
  return p.cap?.currency ?? (g.provider === "shc" ? "USD" : "EUR");
}

/** Waiting for a failed step to run again: its countdown. */
function retryIn(p: Progress | null, error: string | null, now: number): string | null {
  if (!p?.next_try_at || !error) return null;
  const left = p.next_try_at - now;
  const times = (p.failures ?? 0) > 1 ? ` (failed ${p.failures} times in a row)` : "";
  return left > 0 ? `Allod tries again in ${clock(left)}${times}.` : `Allod is trying again now${times}…`;
}

/** The gateway is still being bought or set up (or waits to retry a step). */
function inProgress(g: GatewayEntry): boolean {
  const p = progressOf(g);
  return !!p && (p.step !== "done" || g.state === "setup" || !!p.next_try_at);
}

export function GatewaySettings() {
  const { data, error, mutate } = useDomains();
  const [adding, setAdding] = useState(false);
  const [open, setOpen] = useState<number | null>(null);
  if (error) return <Alert tone="danger" title="Could not load gateways">{message(error)}</Alert>;
  if (!data) return <p className="text-sm text-muted">Loading…</p>;
  const update = (v: Domains) => void mutate(v, { revalidate: false });
  const current = data.gateways.find((g) => g.id === open);
  return (
    <div className="space-y-6">
      <section className="space-y-3" aria-label="Gateways">
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-1.5 text-lg font-semibold">
              Gateways
              <Tip label="About gateways">
                A small public server that passes HTTPS through to this node over WireGuard, without decrypting it. The
                server cannot read or change invoices: it can only block them. It can also carry Lightning connections to
                your node (Settings → Lightning).
              </Tip>
            </h2>
            <p className="text-sm text-muted">A fixed public address for your domains, with your home IP hidden.</p>
          </div>
          <Button size="sm" onClick={() => setAdding(true)} aria-label="Add a gateway">
            <Plus size={16} weight="bold" /> Add
          </Button>
        </div>
        {!data.tunnel && (
          <Alert tone="warn" title="Not available on this device yet">
            Gateways cannot reach this node on this device yet.
          </Alert>
        )}
        {data.gateways.length === 0 ? (
          <Card>
            <CardContent className="space-y-3 pt-6 text-sm">
              <p className="text-base font-semibold">No gateway yet</p>
              <p className="text-muted">
                Without one, a domain answers BIP-353 wallets only, or every wallet from this machine's public IP. Use a
                server you already have, or let Allod rent one at LNVPS or Sovereign Hybrid Compute and pay it in {unitWord()}.
              </p>
              <Button onClick={() => setAdding(true)}>
                <Plus size={16} weight="bold" /> Add a gateway
              </Button>
            </CardContent>
          </Card>
        ) : (
          <Card>
            <CardContent className="space-y-2 pt-6">
              {data.gateways.map((g) => (
                <button
                  key={g.id}
                  type="button"
                  onClick={() => setOpen(g.id)}
                  className={cn(
                    "flex w-full flex-wrap items-center justify-between gap-2 rounded-lg border p-3 text-left text-sm transition hover:border-accent",
                    g.state === "active" ? "border-line" : "border-warn/60",
                  )}
                >
                  <span className="min-w-0 space-y-1">
                    <span className="flex flex-wrap items-center gap-2">
                      {g.provider === "lnvps" ? (
                        <LnvpsLogo size={16} />
                      ) : g.provider === "shc" ? (
                        <ShcLogo size={16} />
                      ) : (
                        <HardDrives size={16} weight="duotone" />
                      )}
                      <span className="font-medium">{g.label}</span>
                      <span className="font-mono text-xs text-muted">{g.ipv4 ?? "no IP yet"}</span>
                      <Badge tone={STATE[g.state].tone}>{STATE[g.state].label}</Badge>
                    </span>
                    <span className="flex flex-wrap items-center gap-1.5 text-xs text-muted">
                      <span>{PROVIDER[g.provider] ?? g.provider}</span>
                      <span aria-hidden>·</span>
                      <span>{g.domains.length ? g.domains.join(", ") : "no domain uses it"}</span>
                      {g.lightning_port && (
                        <>
                          <span aria-hidden>·</span>
                          <span>Lightning on port {g.lightning_port}</span>
                        </>
                      )}
                      {g.expires_at && (
                        <>
                          <span aria-hidden>·</span>
                          <span>paid until {date(g.expires_at)}</span>
                        </>
                      )}
                    </span>
                    {g.error && <span className="block text-xs text-danger">{g.error}</span>}
                    {(() => {
                      const p = progressOf(g);
                      const w = p && waitingInvoice(p);
                      return (
                        w && (
                          <span className="block text-xs text-warn">
                            {w.elsewhere
                              ? "Waiting for a payment from another wallet. Open it for the invoice."
                              : `Waiting for ${satAmount(w.sats)}: Main is short.`}
                          </span>
                        )
                      );
                    })()}
                    {progressOf(g) && <RetryNote p={progressOf(g)!} error={g.error} />}
                  </span>
                  <CaretRight size={16} className="text-muted" />
                </button>
              ))}
              <p className="pt-1 text-xs text-muted">
                Serve a domain through a gateway in{" "}
                <Link className="underline" to="/settings/domains">
                  Domains
                </Link>
                .
              </p>
            </CardContent>
          </Card>
        )}
      </section>
      <section className="space-y-2" aria-label="Gateway providers">
        <h2 className="text-lg font-semibold">Gateway providers</h2>
        <Card>
          <CardContent className="space-y-3 pt-6 text-sm">
            <div>
              <p className="flex items-center gap-2 font-medium">
                <LnvpsLogo /> <ProviderLink provider="lnvps">LNVPS</ProviderLink> <Badge>paid in {unitWord()}</Badge>
              </p>
              <p className="text-muted">
                Allod signs in with its own Nostr key, buys the smallest monthly server, pays it from Main, sets it up over
                SSH and renews it within the limit you set. LNVPS can see the server's traffic (encrypted) and could switch
                it off; it cannot read payments.
              </p>
              {data.lnvps.account_pubkey && (
                <>
                  <p className="mt-1 flex items-center gap-2 text-xs text-muted">
                    Account key <span className="truncate font-mono">{data.lnvps.account_pubkey}</span>
                    <CopyButton value={data.lnvps.account_pubkey} />
                  </p>
                  <LnvpsLoginKey />
                </>
              )}
            </div>
            <ShcProvider account={data.shc} onChange={update} />
            <div>
              <p className="flex items-center gap-2 font-medium">
                <HardDrives size={16} weight="duotone" /> Your own server
              </p>
              <p className="text-muted">
                Any Debian or Ubuntu server with a public IPv4 (mikr.us, a VPS you already rent, …). Allod gives you a setup
                script to run there once.
              </p>
            </div>
          </CardContent>
        </Card>
      </section>
      {adding && (
        <AddGateway
          account={data.shc}
          onAccount={update}
          onClose={() => setAdding(false)}
          onDone={(v) => (update(v), setAdding(false))}
        />
      )}
      {current && <GatewayDetail g={current} onChange={update} onClose={() => setOpen(null)} />}
    </div>
  );
}

// ------------------------------------------------------------------ adding

function AddGateway({
  account,
  onAccount,
  onClose,
  onDone,
}: {
  account?: ShcAccount;
  onAccount: (v: Domains) => void;
  onClose: () => void;
  onDone: (v: Domains) => void;
}) {
  const [kind, setKind] = useState<GatewayProvider | null>(null);
  return (
    <Modal open onClose={onClose} title="Add a gateway">
      {kind === null && (
        <div className="space-y-2 text-sm">
          {[
            {
              id: "manual" as const,
              icon: ({ size }: { size: number }) => <HardDrives size={size} weight="duotone" className="shrink-0" />,
              label: "A server I already have",
              body: "Debian or Ubuntu with a public IPv4. You run Allod's setup script on it once.",
            },
            {
              id: "lnvps" as const,
              icon: ({ size }: { size: number }) => <LnvpsLogo size={size} />,
              label: "Rent one at LNVPS",
              body: `Allod buys a small server, pays it in ${unitWord()} from Main, sets it up and renews it.`,
            },
            {
              id: "shc" as const,
              icon: ({ size }: { size: number }) => <ShcLogo size={size} />,
              label: "Rent one at Sovereign Hybrid Compute",
              body: `US servers paid by the day, week, month or year. Allod pays them in ${unitWord()} from Main, sets them up and renews them.`,
            },
          ].map((o) => (
            <button
              key={o.id}
              type="button"
              onClick={() => setKind(o.id)}
              className="flex w-full items-center gap-3 rounded-lg border border-line p-4 text-left transition hover:border-accent"
            >
              <o.icon size={22} />
              <span>
                <span className="block font-medium">{o.label}</span>
                <span className="block text-muted">{o.body}</span>
              </span>
            </button>
          ))}
        </div>
      )}
      {kind === "manual" && <ManualForm onCancel={() => setKind(null)} onDone={onDone} />}
      {kind === "lnvps" && <LnvpsForm onCancel={() => setKind(null)} onDone={onDone} />}
      {kind === "shc" &&
        (account?.connected ? (
          <ShcForm onCancel={() => setKind(null)} onDone={onDone} />
        ) : (
          <ShcAccountForm terms={account?.terms_url} onCancel={() => setKind(null)} onDone={onAccount} />
        ))}
    </Modal>
  );
}

function ManualForm({ onCancel, onDone }: { onCancel: () => void; onDone: (v: Domains) => void }) {
  const [label, setLabel] = useState("");
  const [ipv4, setIpv4] = useState("");
  const [mode, setMode] = useState<"dedicated" | "shared">("dedicated");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <form
      className="space-y-4 text-sm"
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        try {
          onDone(await api.addGateway({ provider: "manual", ipv4: ipv4.trim(), mode, label: label.trim() || undefined }));
        } catch (err) {
          setError(message(err));
        } finally {
          setBusy(false);
        }
      }}
    >
      <Field label="Name (optional)">
        <Input value={label} onChange={(e) => setLabel(e.target.value)} placeholder="Dublin VPS" />
      </Field>
      <Field label="Public IPv4 of the server">
        <Input value={ipv4} onChange={(e) => setIpv4(e.target.value)} placeholder="203.0.113.10" required />
      </Field>
      <Field label="Port 443 on that server" tip="Shared: other websites keep working; HTTPS is routed by domain name.">
        <select
          className="h-10 w-full rounded-lg border border-line bg-surface px-3 text-sm"
          value={mode}
          onChange={(e) => setMode(e.target.value as "dedicated" | "shared")}
        >
          <option value="dedicated">Only for Allod (all of port 443 comes here)</option>
          <option value="shared">Shared with other websites (routed by domain name)</option>
        </select>
      </Field>
      {error && <Alert tone="danger" title="Could not add it">{error}</Alert>}
      <Footer onCancel={onCancel} busy={busy} label="Add and get the setup script" disabled={!ipv4.trim()} />
    </form>
  );
}

/** Money in cents of `currency`, e.g. "€6.15". */
function fiat(cents: number, currency: string): string {
  try {
    return new Intl.NumberFormat(undefined, { style: "currency", currency }).format(cents / 100);
  } catch {
    return `${(cents / 100).toFixed(2)} ${currency}`;
  }
}

function LnvpsForm({ onCancel, onDone }: { onCancel: () => void; onDone: (v: Domains) => void }) {
  const [quote, setQuote] = useState<LnvpsQuote | null>(null);
  const [quoteError, setQuoteError] = useState<string | null>(null);
  // The cap, in LNVPS's currency (VAT and fees included), converted when an invoice arrives.
  const [cap, setCap] = useState("10");
  const [autoRenew, setAutoRenew] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api
      .lnvpsQuote()
      .then(setQuote)
      .catch((e) => setQuoteError(message(e)));
  }, []);
  const currency = quote?.total_fiat.currency || "EUR";
  const capAmount = Number(cap.replace(",", ".")) || 0;
  const tooLow = !!quote && capAmount * 100 < quote.total_fiat.amount;
  return (
    <form
      className="space-y-4 text-sm"
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        try {
          onDone(
            await api.addGateway({
              provider: "lnvps",
              cap: { currency, amount: capAmount },
              auto_renew: autoRenew,
            }),
          );
          // The account's credit may have changed: asked again next time.
          void mutateKey(SHC_QUOTE_KEY, undefined, { revalidate: false });
        } catch (err) {
          setError(message(err));
        } finally {
          setBusy(false);
        }
      }}
    >
      {quoteError && <Alert tone="danger" title="LNVPS">{quoteError}</Alert>}
      {!quote && !quoteError && <p className="text-muted">Asking LNVPS for its price…</p>}
      {quote && (
        <div className="space-y-1 rounded-lg bg-surface-2 p-3">
          <p className="text-base font-semibold">
            {satAmount(quote.total_sats)} a {quote.interval}{" "}
            <span className="font-normal text-muted">
              ({fiat(quote.total_fiat.amount, quote.total_fiat.currency)})
            </span>
          </p>
          <p className="text-xs text-muted">
            Including {quote.vat_rate}% VAT{quote.fee_rate ? ` and a ${quote.fee_rate}% payment fee` : ""}; the server
            itself is {satAmount(quote.price_sats)}.
          </p>
          <p className="text-muted">
            {quote.plan.cpu} CPU, {Math.round(quote.plan.memory / 2 ** 30)} GiB memory,{" "}
            {Math.round(quote.plan.disk / 2 ** 30)} GB disk, {quote.plan.image}, in {quote.plan.region}.
          </p>
        </div>
      )}
      <Field
        label={`Pay at most (${currency}, VAT and fees included)`}
        tip={`Converted to ${unitWord()} when each invoice arrives, so it follows the exchange rate. Allod refuses an invoice above it.`}
      >
        <Input value={cap} onChange={(e) => setCap(e.target.value.replace(/[^\d.,]/g, ""))} inputMode="decimal" required />
      </Field>
      {tooLow && <p className="text-xs text-danger">Below the price: Allod would refuse the invoice.</p>}
      <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-1" checked={autoRenew} onChange={(e) => setAutoRenew(e.target.checked)} />
        <span>
          Renew every {quote?.interval ?? "month"} automatically, 3 days before it ends, if it costs at most this.{" "}
          <Tip label="Without renewal">Without renewal the server stops when the paid time ends.</Tip>
        </span>
      </label>
      <p className="text-xs text-muted">
        LNVPS wants a verified email: Allod verifies one by itself, its account key's address at uid.ovh (email over Nostr).
      </p>
      {error && <Alert tone="danger" title="Could not buy it">{error}</Alert>}
      <Footer
        onCancel={onCancel}
        busy={busy}
        label={quote ? `Buy for ${satAmount(quote.total_sats)}` : "Buy"}
        disabled={!quote || tooLow || capAmount <= 0}
      />
    </form>
  );
}

// ------------------------------------------------------------------ Sovereign Hybrid Compute

const SHC_QUOTE_KEY = "/api/gateways/shc/quote";

const TERM_LABEL: Record<ShcTerm, string> = { day: "Daily", week: "Weekly", month: "Monthly", year: "Yearly" };

/** Days in each term, to compare prices across terms. */
const TERM_DAYS: Record<ShcTerm, number> = { day: 1, week: 7, month: 365 / 12, year: 365 };

/** How the next shorter term's payments read, as in "saves $26 vs 12 monthly payments". */
function shorterPayments(longer: ShcTerm, shorter: ShcTerm): string {
  const n = TERM_DAYS[longer] / TERM_DAYS[shorter];
  const word = { day: "daily", week: "weekly", month: "monthly", year: "yearly" }[shorter];
  return Number.isInteger(n) ? `${n} ${word} payments` : `paying ${word}`;
}

type ShcPlanPrice = ShcQuote["plans"][number];

/**
 * What a term saves against paying the next shorter term (same server) for as long, in
 * cents and percent; null when it saves nothing or the servers differ.
 */
function termSaving(plans: ShcPlanPrice[], p: ShcPlanPrice): { cents: number; percent: number; than: string } | null {
  const order: ShcTerm[] = ["day", "week", "month", "year"];
  const shorter = order
    .slice(0, order.indexOf(p.term))
    .reverse()
    .map((t) => plans.find((x) => x.term === t))
    .find((x) => !!x);
  if (!shorter || shorter.plan.name !== p.plan.name || shorter.price.currency !== p.price.currency) return null;
  const asShorter = (shorter.price.amount * TERM_DAYS[p.term]) / TERM_DAYS[shorter.term];
  const cents = Math.round(asShorter - p.price.amount);
  if (cents < 1) return null;
  return { cents, percent: Math.round((cents / asShorter) * 100), than: shorterPayments(p.term, shorter.term) };
}

/** "$12.34 a month" */
function perTerm(cents: number, term: ShcTerm): string {
  return `${fiat(cents, "USD")} a ${term}`;
}

/**
 * An SHC server's billing term, and changing it: from the next renewal (nothing paid now)
 * or now, after SHC's preview of what that costs.
 */
function ShcTermSection({
  g,
  p,
  run,
}: {
  g: GatewayEntry;
  p: Progress;
  run: (f: () => Promise<Domains>, after?: () => void) => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const pending = p.term_change ?? null;
  const term = p.plan.term;
  return (
    <div className="space-y-2">
      <p className="flex flex-wrap items-baseline gap-x-3">
        <span>
          Billing term: <span className="font-medium">{term ? TERM_LABEL[term] : "—"}</span>
          {term && p.plan.price_cents ? <span className="text-muted"> ({perTerm(p.plan.price_cents, term)})</span> : null}
        </span>
        {!open && !pending && p.step === "done" && (
          <button type="button" className={linkButton} onClick={() => setOpen(true)}>
            Change
          </button>
        )}
      </p>
      {pending && (
        <div className="rounded-lg border border-line p-3 text-sm">
          {pending.now ? (
            <p className="flex items-center gap-2">
              <Spinner size={14} className="animate-spin" /> Changing to {TERM_LABEL[pending.term].toLowerCase()} now (
              {perTerm(pending.price_cents, pending.term)})…
            </p>
          ) : (
            <p>
              Switches to <span className="font-medium">{TERM_LABEL[pending.term].toLowerCase()}</span> (
              {perTerm(pending.price_cents, pending.term)}) at the next renewal, {date(g.expires_at)}.
              {!g.auto_renew && <span className="text-warn"> Turn on automatic renewal for it to happen.</span>}
            </p>
          )}
          {(!pending.now || p.invoice_id == null) && (
            <button type="button" className={`${linkButton} mt-1`} onClick={() => void run(() => api.shcCancelTermChange(g.id))}>
              Keep the current term
            </button>
          )}
        </div>
      )}
      {p.term_refused && !pending && (
        <p className="text-xs text-danger">SHC refused the term change: {p.term_refused}</p>
      )}
      {open && !pending && <ShcTermForm g={g} run={run} onClose={() => setOpen(false)} />}
    </div>
  );
}

function ShcTermForm({
  g,
  run,
  onClose,
}: {
  g: GatewayEntry;
  run: (f: () => Promise<Domains>, after?: () => void) => Promise<void>;
  onClose: () => void;
}) {
  const { data: terms, error: termsFailure } = useSWR(`/api/gateways/${g.id}/shc/terms`, () => api.shcTerms(g.id), {
    revalidateOnFocus: false,
  });
  const [picked, setPicked] = useState<number | null>(null);
  const [when, setWhen] = useState<"renewal" | "now">("renewal");
  const [cap, setCap] = useState("");
  const [preview, setPreview] = useState<ShcTermPreview | null>(null);
  const [busy, setBusy] = useState<"preview" | "save" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const others = terms?.items.filter((t) => !t.current) ?? [];
  const chosen = others.find((t) => t.pricing_id === picked) ?? others[0] ?? null;
  // A longer term costs more: the cap follows the new price unless the owner set one.
  const capAmount = Number(cap.replace(",", ".")) || (chosen ? Math.ceil((chosen.price_cents * 1.25) / 100) : 0);
  const save = async () => {
    if (!chosen) return;
    setBusy("save");
    setError(null);
    await run(
      () =>
        api.shcChangeTerm(g.id, {
          pricing_id: chosen.pricing_id,
          now: when === "now",
          cap: { currency: "USD", amount: capAmount },
        }),
      onClose,
    );
    setBusy(null);
  };
  const askPreview = async () => {
    if (!chosen) return;
    setBusy("preview");
    setError(null);
    try {
      setPreview(await api.shcTermPreview(g.id, chosen.pricing_id));
    } catch (e) {
      setError(message(e));
    }
    setBusy(null);
  };
  if (termsFailure) return <Alert tone="danger" title="SHC">{message(termsFailure)}</Alert>;
  if (!terms) return <Waiting>Asking SHC for this server's terms…</Waiting>;
  if (!terms.allowed) {
    return (
      <p className="text-muted">
        SHC does not let this account change a server's term.{" "}
        <button type="button" className={linkButton} onClick={onClose}>
          Close
        </button>
      </p>
    );
  }
  if (others.length === 0) return <p className="text-muted">SHC offers this server no other term.</p>;
  const tooLow = when === "now" && preview?.due_cents != null && capAmount * 100 < preview.due_cents;
  return (
    <div className="space-y-3 rounded-lg border border-line p-3">
      <fieldset className="space-y-1">
        <legend className="mb-1 font-medium">New term</legend>
        {others.map((t) => (
          <label key={t.pricing_id} className="flex items-center gap-2">
            <input
              type="radio"
              name={`term-${g.id}`}
              checked={chosen?.pricing_id === t.pricing_id}
              onChange={() => {
                setPicked(t.pricing_id);
                setPreview(null);
              }}
            />
            {TERM_LABEL[t.term]}: {perTerm(t.price_cents, t.term)}
            {t.total_sats != null && <span className="text-muted">(about {satAmount(t.total_sats)})</span>}
          </label>
        ))}
      </fieldset>
      <fieldset className="space-y-1">
        <legend className="mb-1 font-medium">When</legend>
        <label className="flex items-center gap-2">
          <input type="radio" name={`when-${g.id}`} checked={when === "renewal"} onChange={() => setWhen("renewal")} />
          At the next renewal ({date(g.expires_at)}): nothing to pay now
        </label>
        <label className="flex items-center gap-2">
          <input
            type="radio"
            name={`when-${g.id}`}
            checked={when === "now"}
            onChange={() => {
              setWhen("now");
              if (!preview) void askPreview();
            }}
          />
          Now: SHC renews the server on the new term today
        </label>
      </fieldset>
      {when === "now" &&
        (busy === "preview" ? (
          <Waiting>Asking SHC what the change costs…</Waiting>
        ) : preview ? (
          <p>
            {preview.due_cents != null ? (
              <>
                You pay <span className="font-medium">{fiat(preview.due_cents, "USD")}</span>
                {preview.due_sats != null && <> (about {satAmount(preview.due_sats)})</>} now, from SHC credit
                bought from Main. The server is then billed {perTerm(chosen!.price_cents, chosen!.term)}.
              </>
            ) : (
              "SHC did not say what the change costs."
            )}
          </p>
        ) : null)}
      <Field label="Pay at most per term (USD)" tip="Replaces this gateway's cap: the new term costs more or less.">
        <Input
          value={cap}
          placeholder={String(capAmount)}
          onChange={(e) => setCap(e.target.value.replace(/[^\d.,]/g, ""))}
          inputMode="decimal"
        />
      </Field>
      {tooLow && <p className="text-xs text-danger">The cap is below what the change costs now.</p>}
      {error && <Alert tone="danger">{error}</Alert>}
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          onClick={() => void save()}
          disabled={!!busy || tooLow || (when === "now" && !preview) || capAmount <= 0}
        >
          {busy === "save" ? "Saving…" : when === "now" ? "Change and pay now" : "Switch at the next renewal"}
        </Button>
        <Button size="sm" variant="ghost" onClick={onClose}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** A line with a spinner, while Allod waits for SHC. */
function Waiting({ children }: { children: ReactNode }) {
  return (
    <p className="flex items-center gap-2 text-muted" role="status">
      <Spinner size={16} className="animate-spin" /> {children}
    </p>
  );
}

/** The SHC account Allod uses, in Gateway providers. */
function ShcProvider({ account, onChange }: { account?: ShcAccount; onChange: (v: Domains) => void }) {
  const [error, setError] = useState<string | null>(null);
  const [forgetting, setForgetting] = useState(false);
  return (
    <div>
      <p className="flex items-center gap-2 font-medium">
        <ShcLogo /> <ProviderLink provider="shc">Sovereign Hybrid Compute</ProviderLink> <Badge>paid in {unitWord()}</Badge>
      </p>
      <p className="text-muted">
        KVM servers in Kansas and Texas, billed in US dollars by the day, week, month or year. Allod buys account credit
        over Lightning from Main, pays the server with it, sets it up over SSH and renews it within the limit you set. SHC
        can see the server's traffic (encrypted) and could switch it off; it cannot read payments.
      </p>
      {account?.connected ? (
        <p className="mt-1 flex flex-wrap items-center gap-2 text-xs text-muted">
          <span>
            {account.auto ? "Account Allod made" : "Your account"}
            {account.email ? `: ${account.email}` : ""}
            {account.signs_in_with === "api_key" ? " (API key)" : ""}
          </span>
          {forgetting ? (
            <>
              <span>Forget it here?</span>
              <Button
                size="sm"
                variant="danger"
                onClick={async () => {
                  setError(null);
                  try {
                    onChange(await api.shcForgetAccount());
                    void mutateKey(SHC_QUOTE_KEY, undefined, { revalidate: false });
                  } catch (e) {
                    setError(message(e));
                  }
                  setForgetting(false);
                }}
              >
                Forget
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setForgetting(false)}>
                Cancel
              </Button>
            </>
          ) : (
            <Button size="sm" variant="ghost" onClick={() => setForgetting(true)}>
              Forget account
            </Button>
          )}
        </p>
      ) : (
        <p className="mt-1 text-xs text-muted">
          No account yet: Allod makes one when you rent a server there, or uses yours.
        </p>
      )}
      {error && <p className="text-xs text-danger">{error}</p>}
    </div>
  );
}

/** Before the first server at SHC: Allod registers an account, or uses the owner's. */
function ShcAccountForm({
  terms,
  onCancel,
  onDone,
}: {
  terms?: string;
  onCancel: () => void;
  onDone: (v: Domains) => void;
}) {
  const [own, setOwn] = useState(false);
  const [accepted, setAccepted] = useState(false);
  const [country, setCountry] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ready = own ? !!apiKey.trim() || (!!email.trim() && !!password) : accepted;
  return (
    <form
      className="space-y-4 text-sm"
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        try {
          onDone(
            own
              ? await api.shcConnectAccount(
                  apiKey.trim() ? { api_key: apiKey.trim() } : { email: email.trim(), password },
                )
              : await api.shcCreateAccount({ tos_accepted: accepted, country: country.trim() || undefined }),
          );
        } catch (err) {
          setError(message(err));
        } finally {
          setBusy(false);
        }
      }}
    >
      <p className="text-muted">SHC sells servers to accounts. Its price list is shown once one is connected.</p>
      <div className="flex gap-2" role="radiogroup" aria-label="SHC account">
        <Button type="button" size="sm" variant={own ? "ghost" : "secondary"} onClick={() => setOwn(false)} aria-pressed={!own}>
          Let Allod make one
        </Button>
        <Button type="button" size="sm" variant={own ? "secondary" : "ghost"} onClick={() => setOwn(true)} aria-pressed={own}>
          Use my SHC account
        </Button>
      </div>
      {own ? (
        <>
          <Field label="Email">
            <Input value={email} onChange={(e) => setEmail(e.target.value)} type="email" autoComplete="off" />
          </Field>
          <Field label="Password">
            <Input value={password} onChange={(e) => setPassword(e.target.value)} type="password" autoComplete="off" />
          </Field>
          <Field
            label="Or a full-scope API key"
            tip="Needed if the account signs in with a second factor. Create one in SHC's account settings (scope: full). Kept, like the password, as a secret file on this node, never in its database."
          >
            <Input value={apiKey} onChange={(e) => setApiKey(e.target.value)} placeholder="shc_live_…" autoComplete="off" />
          </Field>
        </>
      ) : (
        <>
          <p className="text-muted">
            Allod registers with its account key's own address at uid.ovh (email over Nostr) and a password it keeps as a
            secret file. The account costs nothing until a server is bought.
          </p>
          <Field label="Country (optional)" hint="Two letters, e.g. DE. SHC uses US when left empty.">
            <Input
              value={country}
              onChange={(e) => setCountry(e.target.value.replace(/[^a-zA-Z]/g, "").slice(0, 2).toUpperCase())}
              placeholder="US"
            />
          </Field>
          <label className="flex items-start gap-2">
            <input type="checkbox" className="mt-1" checked={accepted} onChange={(e) => setAccepted(e.target.checked)} />
            <span>
              I accept SHC's{" "}
              <a className="underline" href={terms ?? "https://blesta.sovereignhybridcompute.com/tos"} target="_blank" rel="noreferrer">
                terms of service
              </a>
              .
            </span>
          </label>
        </>
      )}
      {busy && <Waiting>{own ? "Checking the account with SHC…" : "Making the account at SHC…"}</Waiting>}
      {error && <Alert tone="danger" title="SHC account">{error}</Alert>}
      <Footer onCancel={onCancel} busy={busy} label={own ? "Connect" : "Make the account"} disabled={!ready} />
    </form>
  );
}

function ShcForm({ onCancel, onDone }: { onCancel: () => void; onDone: (v: Domains) => void }) {
  // Kept for an hour (Allod keeps SHC's answer as long): reopening the dialog is instant.
  const { data: quote, error: quoteFailure } = useSWR<ShcQuote>(SHC_QUOTE_KEY, () => api.shcQuote(), {
    dedupingInterval: 3_600_000,
    revalidateOnFocus: false,
  });
  const quoteError = quoteFailure ? message(quoteFailure) : null;
  const [picked, setTerm] = useState<ShcTerm>("month");
  const term = quote && !quote.plans.some((p) => p.term === picked) ? (quote.plans[0]?.term ?? picked) : picked;
  // The cap, in USD, converted to sats when SHC's invoice arrives. Empty: from the price.
  const [cap, setCap] = useState("");
  const [autoRenew, setAutoRenew] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const chosen = quote?.plans.find((p) => p.term === term) ?? null;
  // A quarter above the price by default, in whole dollars: room for the rate to move.
  const suggested = chosen ? String(Math.ceil((chosen.price.amount * 1.25) / 100)) : "";
  const capText = cap || suggested;
  const capAmount = Number(capText.replace(",", ".")) || 0;
  const tooLow = !!chosen && capAmount * 100 < chosen.price.amount;
  return (
    <form
      className="space-y-4 text-sm"
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setError(null);
        try {
          onDone(
            await api.addGateway({
              provider: "shc",
              term,
              cap: { currency: "USD", amount: capAmount },
              auto_renew: autoRenew,
            }),
          );
        } catch (err) {
          setError(message(err));
        } finally {
          setBusy(false);
        }
      }}
    >
      {quoteError && <Alert tone="danger" title="Sovereign Hybrid Compute">{quoteError}</Alert>}
      {!quote && !quoteError && <Waiting>Asking SHC for its prices…</Waiting>}
      {quote && (
        <div className="space-y-2" role="radiogroup" aria-label="Billing term">
          {quote.plans.map((p) => (
            <label
              key={p.term}
              className={cn(
                "flex cursor-pointer items-start gap-3 rounded-lg border p-3",
                p.term === term ? "border-accent" : "border-line",
              )}
            >
              <input type="radio" className="mt-1" name="term" checked={p.term === term} onChange={() => setTerm(p.term)} />
              <span>
                <span className="block font-medium">
                  {TERM_LABEL[p.term]}: {fiat(p.price.amount, p.price.currency)} a {p.term}
                  {p.total_sats != null && (
                    <span className="font-normal text-muted"> (about {satAmount(p.total_sats)})</span>
                  )}
                </span>
                {(() => {
                  const saving = termSaving(quote.plans, p);
                  return (
                    saving && (
                      <span className="block text-xs font-medium text-ok">
                        Saves {fiat(saving.cents, p.price.currency)} ({saving.percent}%) vs {saving.than}
                      </span>
                    )
                  );
                })()}
                <span className="block text-xs text-muted">
                  {p.plan.name}: {p.plan.cpu} CPU, {Math.round(p.plan.memory_mb / 1024)} GiB memory, {p.plan.disk_gb} GB disk,{" "}
                  {p.plan.template}
                  {p.plan.region ? `, in ${p.plan.region}` : ""}.
                </span>
              </span>
            </label>
          ))}
          {!!quote.credit && (
            <p className="text-xs text-muted">The account has {fiat(quote.credit, "USD")} of credit: Allod uses it first.</p>
          )}
        </div>
      )}
      <Field
        label={`Pay at most per ${term} (USD)`}
        tip={`Converted to ${unitWord()} when each invoice arrives, so it follows the exchange rate. Allod refuses an invoice above it. Buying and each automatic renewal are your approval for SHC's payment confirmations: Allod confirms them only up to this limit.`}
      >
        <Input value={capText} onChange={(e) => setCap(e.target.value.replace(/[^\d.,]/g, ""))} inputMode="decimal" required />
      </Field>
      {tooLow && <p className="text-xs text-danger">Below the price: Allod would refuse the invoice.</p>}
      <label className="flex items-start gap-2">
        <input type="checkbox" className="mt-1" checked={autoRenew} onChange={(e) => setAutoRenew(e.target.checked)} />
        <span>
          Renew every {term} automatically, shortly before it ends, if it costs at most this.{" "}
          <Tip label="Without renewal">Without renewal SHC suspends the server 7 days after the paid time ends.</Tip>
        </span>
      </label>
      {busy && <Waiting>Checking SHC's price and starting the purchase…</Waiting>}
      {error && <Alert tone="danger" title="Could not buy it">{error}</Alert>}
      <Footer
        onCancel={onCancel}
        busy={busy}
        label={chosen ? `Buy for ${fiat(chosen.price.amount, chosen.price.currency)}` : "Buy"}
        disabled={!chosen || tooLow || capAmount <= 0}
      />
    </form>
  );
}

// ------------------------------------------------------------------ one gateway

/** "Allod tries again in 0:42", counting down each second. */
function RetryNote({ p, error }: { p: Progress; error: string | null }) {
  const now = useNow(1000);
  const text = retryIn(p, error, now);
  if (!text) return null;
  return <span className="block text-xs text-muted">{text}</span>;
}

/** The purchase steps: done, the current one (with a spinner, time so far and the usual time) and those to come. */
function PurchaseSteps({ g, p }: { g: GatewayEntry; p: Progress }) {
  const now = useNow(1000);
  const at = STEPS.findIndex((x) => x.step === (p.step === "renew" || p.step === "term" ? "done" : p.step));
  const failing = !!g.error && !!p.next_try_at;
  const busy = inProgress(g);
  return (
    <ol className="space-y-1 text-xs">
      {STEPS.map((x, i) => {
        const current = i === at && (x.step !== "done" || g.state !== "active");
        return (
          <li key={x.step} className={i < at || (i === at && !current) ? "text-ok" : current ? "font-medium" : "text-muted"}>
            <span className="inline-flex items-center gap-1.5">
              {i < at || (i === at && !current) ? (
                "✓"
              ) : current && failing ? (
                <span className="text-danger">✕</span>
              ) : current && busy ? (
                <Spinner size={12} className="animate-spin" aria-label="In progress" />
              ) : (
                "·"
              )}
              {x.label(g)}
            </span>
            {current && (
              <span className="block pl-5 font-normal text-muted">
                {failing
                  ? retryIn(p, g.error, now)
                  : p.step_since
                    ? `${clock(now - (x.step === "done" ? Math.max(p.step_since, g.created_at) : p.step_since))} so far; usually ${x.usually(g)}.`
                    : `Usually ${x.usually(g)}.`}
              </span>
            )}
            {i > at && <span className="pl-1 text-muted"> · usually {x.usually(g)}</span>}
          </li>
        );
      })}
    </ol>
  );
}

function GatewayDetail({ g, onChange, onClose }: { g: GatewayEntry; onChange: (v: Domains) => void; onClose: () => void }) {
  const [script, setScript] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  const [email, setEmail] = useState("");
  const [label, setLabel] = useState(g.label);
  // The login on the server; the script needs root, so other users run it with sudo.
  const sshKey = `allod.gateway.${g.id}.ssh-user`;
  const [sshUser, setSshUser] = useState(() => {
    try {
      return localStorage.getItem(sshKey) || "root";
    } catch {
      return "root";
    }
  });
  const user = sshUser.trim() || "root";
  const sshCommand = `ssh ${user}@${g.ipv4} '${user === "root" ? "sh -s" : "sudo sh -s"}' < allod-gateway.sh`;
  const [capInput, setCapInput] = useState(String(progressOf(g)?.cap?.amount ?? ""));
  const run = async (f: () => Promise<Domains>, after?: () => void) => {
    setError(null);
    try {
      onChange(await f());
      after?.();
    } catch (e) {
      setError(message(e));
    }
  };
  const loadScript = async () => {
    setError(null);
    try {
      setScript(await api.setupScript(g.id));
    } catch (e) {
      setError(message(e));
    }
  };
  const download = () => {
    if (!script) return;
    const url = URL.createObjectURL(new Blob([script], { type: "text/x-shellscript" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = "allod-gateway.sh";
    a.click();
    URL.revokeObjectURL(url);
  };
  const p = progressOf(g);
  return (
    <Modal open onClose={onClose} title={g.label} wide>
      <div className="space-y-5 text-sm">
        <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
          <Badge tone={STATE[g.state].tone}>{STATE[g.state].label}</Badge>
          <span className="font-mono">{g.ipv4 ?? "no IP yet"}</span>
          <span aria-hidden>·</span>
          <span>last tunnel handshake {ago(g.last_handshake_at)}</span>
          <span aria-hidden>·</span>
          <span>{g.mode === "shared" ? "port 443 shared, routed by name" : "port 443 only for Allod"}</span>
        </div>
        {g.error && (
          <Alert tone="danger" title="Problem">
            {g.error}
            {p && <RetryNote p={p} error={g.error} />}
          </Alert>
        )}
        <form
          className="flex flex-wrap items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (label.trim()) void run(() => api.updateGateway(g.id, { label: label.trim() }));
          }}
        >
          <div className="min-w-48 flex-1">
            <Field label="Name">
              <Input value={label} onChange={(e) => setLabel(e.target.value)} maxLength={60} />
            </Field>
          </div>
          <Button type="submit" size="sm" variant="secondary" disabled={!label.trim() || label.trim() === g.label}>
            Rename
          </Button>
        </form>
        <p className="text-muted">
          Domains: {g.domains.length ? g.domains.join(", ") : "none yet"}.
          {g.lightning_port ? ` Lightning connections arrive on TCP ${g.lightning_port}.` : ""}
          {g.tunnel &&
            ` Tunnel ${g.tunnel.interface}: ${g.tunnel.gateway} ↔ ${g.tunnel.home}, UDP ${g.tunnel.port} open on the server.`}
        </p>

        {p && (
          <section className="space-y-2 rounded-lg bg-surface-2 p-3">
            <h3 className="font-medium">{PROVIDER[g.provider]}</h3>
            <PurchaseSteps g={g} p={p} />
            {(() => {
              const w = waitingInvoice(p);
              return (
                w && (
                  <PayElsewhere
                    invoice={w.invoice}
                    sats={w.sats}
                    elsewhere={w.elsewhere}
                    provider={PROVIDER[g.provider]}
                    onElsewhere={(on) => void run(() => api.payExternally(g.id, on))}
                  />
                )
              );
            })()}
            <p className="text-xs text-muted">
              {planText(g, p)}. Paid so far: {satAmount(p.paid_sats ?? 0)}. Paid until {date(g.expires_at)}.
            </p>
            {p.topup && !p.needs_funds && !p.pay_externally && (p.step === "pay" || p.step === "renew" || p.step === "term") && (
              <p className="text-xs text-muted">
                {p.topup.tx
                  ? `Paid ${satAmount(p.topup.sats)} for ${fiat(p.topup.amount_cents, "USD")} of credit; waiting for SHC to add it.`
                  : `Paying ${satAmount(p.topup.sats)} for ${fiat(p.topup.amount_cents, "USD")} of SHC credit.`}
              </p>
            )}
            {p.manual_review && p.step === "provision" && (
              <p className="text-xs text-muted">SHC reviews this order by hand before it starts the server.</p>
            )}
            {g.provider === "lnvps" && p.email_needed && (
              <p className="text-xs text-muted">
                {p.email?.endsWith("@uid.ovh")
                  ? `Verifying the email LNVPS asked for: ${p.email} (email over Nostr). This takes a minute or two.`
                  : p.email
                    ? `Click the link LNVPS sent to ${p.email}; Allod continues by itself.`
                    : "LNVPS asked for a verified email; Allod is setting one up."}
              </p>
            )}
            {g.provider === "lnvps" && p.email_needed && (
              <form
                className="flex flex-wrap items-end gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  void run(() => api.lnvpsEmail(email.trim()));
                }}
              >
                <Field label="Or use your own email" hint="Then click the link LNVPS sends; Allod continues by itself.">
                  <Input value={email} onChange={(e) => setEmail(e.target.value)} type="email" required />
                </Field>
                <Button type="submit" size="sm">
                  Send
                </Button>
              </form>
            )}
            {g.provider === "shc" && <ShcTermSection g={g} p={p} run={run} />}
            <label className="flex items-center gap-2">
              <input
                type="checkbox"
                checked={g.auto_renew}
                onChange={(e) =>
                  void run(() =>
                    api.updateGateway(g.id, { auto_renew: e.target.checked }),
                  )
                }
              />
              Renew automatically
            </label>
            <form
              className="flex flex-wrap items-end gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                const amount = Number(capInput.replace(",", ".")) || 0;
                void run(() =>
                  api.updateGateway(g.id, {
                    cap: amount > 0 ? { currency: capCurrency(g, p), amount } : null,
                  }),
                );
              }}
            >
              <Field
                label={`Pay at most per ${p.plan.interval ?? p.plan.term ?? "month"} (${capCurrency(g, p)}${g.provider === "lnvps" ? ", VAT and fees included" : ""})`}
                tip={
                  p.cap
                    ? `Converted to ${unitWord()} when each invoice arrives.`
                    : `Now a bitcoin limit: ${satAmount(g.renew_max_sats ?? 0)} for renewals.`
                }
              >
                <Input value={capInput} onChange={(e) => setCapInput(e.target.value.replace(/[^\d.,]/g, ""))} inputMode="decimal" />
              </Field>
              <Button type="submit" size="sm" variant="secondary" disabled={String(p.cap?.amount ?? "") === capInput}>
                Save
              </Button>
            </form>
          </section>
        )}

        {g.provider === "manual" && (
          <section className="space-y-2">
            <h3 className="font-medium">Setup script</h3>
            <p className="text-muted">
              Run it once as root on the server (Debian or Ubuntu). Domains added or removed later are picked up by the
              server within a minute, and so is the Lightning port; run it again only after changing this gateway's name, IP
              or mode. It contains the
              gateway's tunnel key: keep it private.
            </p>
            {script ? (
              <>
                <Field label="SSH user on the server" hint="Not root? The command runs the script with sudo.">
                  <Input
                    value={sshUser}
                    onChange={(e) => {
                      setSshUser(e.target.value);
                      try {
                        localStorage.setItem(sshKey, e.target.value);
                      } catch {
                        // Private window: not remembered.
                      }
                    }}
                    autoComplete="off"
                    placeholder="root"
                  />
                </Field>
                <div className="flex flex-wrap items-center gap-2 rounded-lg bg-surface-2 p-2 font-mono text-xs">
                  <span className="min-w-0 flex-1 truncate">{sshCommand}</span>
                  <CopyButton value={sshCommand} />
                </div>
                <div className="flex gap-2">
                  <Button size="sm" onClick={download}>
                    <DownloadSimple size={16} /> Download allod-gateway.sh
                  </Button>
                  <CopyButton value={script} label="Copy script" />
                </div>
                <pre className="max-h-64 overflow-auto rounded-lg bg-surface-2 p-2 text-xs">{script}</pre>
              </>
            ) : (
              <Button size="sm" variant="secondary" onClick={() => void loadScript()}>
                Show the setup script
              </Button>
            )}
          </section>
        )}

        {error && <Alert tone="danger" title="Gateway">{error}</Alert>}
        <div className="flex justify-end border-t border-line pt-3">
          <Button variant="ghost" size="sm" onClick={() => setRemoving(true)}>
            <Trash size={16} /> Remove gateway
          </Button>
        </div>
      </div>
      <Modal open={removing} onClose={() => setRemoving(false)} title={`Remove ${g.label}?`}>
        <div className="space-y-4 text-sm">
          <p>
            {g.provider === "lnvps"
              ? "Allod stops renewing it and forgets it; LNVPS deletes the server a week after the paid time ends."
              : g.provider === "shc"
                ? "Allod stops renewing it and forgets it; SHC suspends the server 7 days after the paid time ends and deletes it 30 days after that."
                : "Allod forgets it and closes its tunnel. Remove the setup from the server yourself if you no longer need it."}{" "}
            Domains it serves must be moved first
            {g.lightning_port ? ", and Lightning connections must stop coming through it (Settings → Lightning)" : ""}.
          </p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setRemoving(false)}>
              Cancel
            </Button>
            <Button variant="danger" onClick={() => void run(() => api.removeGateway(g.id), onClose)}>
              Remove
            </Button>
          </div>
        </div>
      </Modal>
    </Modal>
  );
}
