import { ArrowLeft, CheckCircle, PaperPlaneTilt, Spinner, WarningCircle, X } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { Link, useLocation } from "react-router";
import useSWR from "swr";
import { AccountSelect } from "../../components/AccountSelect";
import { Amount } from "../../components/Amount";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Card, CardContent } from "../../components/ui/card";
import { Field } from "../../components/ui/extras";
import { Input, Textarea } from "../../components/ui/input";
import { Avatar } from "../../components/Person";
import { ZapPublication } from "../../components/ZapPublication";
import { appIdOf, useAccounts, useLinkedAccount, type AccountId } from "../../lib/account";
import { api, fetcher, type Balances, type Decoded, type PayTarget, type Profile, type Tx } from "../../lib/api";
import { dateTime, maxSendSats, msatAmount, parseSats, parseSatsLimit, satAmount, unitLabel } from "../../lib/format";
import { prepareZap } from "../../lib/zap";
import { ContactSuggestions, TargetChoice, useContactMatches, usePastedContact } from "./ContactSearch";

/** Router state of a link that opens Send already filled in (never from the address bar). */
export interface SendPreset {
  payment: string;
  /** Left out: the owner types it. */
  amountSats?: number;
}

export function Send() {
  const { state, key } = useLocation();
  const preset = (state as SendPreset | null)?.payment ? (state as SendPreset) : undefined;
  // Another preset link while Send is open starts it again.
  return <SendForm key={preset ? key : ""} preset={preset} />;
}

function SendForm({ preset }: { preset?: SendPreset }) {
  const [payment, setPayment] = useState(preset?.payment ?? "");
  const [preview, setPreview] = useState<Decoded | null>(null);
  const [amount, setAmount] = useState(preset?.amountSats ? String(preset.amountSats) : "");
  const [note, setNote] = useState("");
  const [maxFee, setMaxFee] = useState("");
  const [busy, setBusy] = useState(!!preset);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<Tx | null>(null);
  const [recipient, setRecipient] = useState<Profile | null>(null);
  const [highlighted, setHighlighted] = useState(0);
  const { matches, loading: searching, discovering } = useContactMatches(recipient ? "" : payment);
  const [payFrom, setFrom] = useState<AccountId>("main");
  const balances = useSWR<Balances>("/api/balances", fetcher);
  const [zapWanted, setZapWanted] = useState(false);
  const [anonymous, setAnonymous] = useState(false);
  const pasted = usePastedContact(recipient ? "" : payment);
  // Who is being paid: picked by name, or the owner of what was pasted.
  const contact = recipient ?? pasted;
  // The person may have an account on this node: topping it up costs nothing.
  const theirAccount = useLinkedAccount(contact?.pubkey);
  const target = contact?.targets?.find((t) => t.value.toLowerCase() === payment.trim().replace(/^(lightning:|₿)/i, "").toLowerCase());
  // A Lightning address or LNURL says itself whether it takes zaps.
  const lnurlZaps = useSWR(
    preview && target && target.kind !== "bolt12" ? ["/api/zaps/check", target.value] : null,
    () => api.post<{ zaps: boolean }>("/api/zaps/check", { payment: target!.value }),
    { revalidateOnFocus: false, shouldRetryOnError: false },
  );
  const zappable = !!preview && !!target && (target.kind === "bolt12" ? !!target.zappable && !preview.self_payment : !!lnurlZaps.data?.zaps);
  const zapping = zappable && zapWanted;
  const { open: accounts } = useAccounts();
  const feeLimit = parseSatsLimit(maxFee);
  const balance = payFrom === "main" ? balances.data?.main_spendable_msat : accounts.find((a) => a.id === payFrom)?.balance_msat;
  // A payment inside the node has no fee; any other needs room for it on top.
  const internal = !!preview?.self_payment;
  const badFee = !internal && !!maxFee.trim() && feeLimit == null;
  const balanceMax = balance == null ? null : internal ? Math.floor(balance / 1000) : maxSendSats(balance, feeLimit);
  const max = balanceMax == null ? null : Math.min(balanceMax, preview?.max_msat != null ? Math.floor(preview.max_msat / 1000) : Infinity);
  const wanted = preview?.amount_msat ? Math.ceil(preview.amount_msat / 1000) : parseSats(amount);
  const short = balanceMax != null && wanted != null && wanted > balanceMax;

  async function review(target = payment) {
    setError(null);
    setBusy(true);
    try {
      setPreview(await api.post<Decoded>("/api/payments/decode", { payment: target.trim() }));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!preset) return;
    let current = true;
    api
      .post<Decoded>("/api/payments/decode", { payment: preset.payment })
      .then((d) => current && setPreview(d))
      .catch((e) => current && setError(e instanceof Error ? e.message : String(e)))
      .finally(() => current && setBusy(false));
    return () => {
      current = false;
    };
  }, [preset]);

  function chooseTarget(t: PayTarget) {
    setPayment(t.value);
    setPreview(null);
    setNote("");
    void review(t.value);
  }

  function pickContact(p: Profile) {
    setRecipient(p);
    const first = p.targets?.[0];
    if (first) chooseTarget(first);
  }

  async function pay() {
    setError(null);
    setBusy(true);
    try {
      const body: Record<string, unknown> = { payment: payment.trim(), from_app_id: appIdOf(payFrom) };
      const a = parseSats(amount);
      if (!preview?.amount_msat && a) body.amount_msat = a * 1000;
      if (note.trim() && !zapping) body.payer_note = note.trim();
      if (feeLimit != null && !internal) body.max_fee_msat = feeLimit * 1000;
      if (contact && target) {
        body.recipient = { pubkey: contact.pubkey, name: contact.name };
      }
      if (zapping) {
        const amountMsat = preview?.amount_msat ?? (a ?? 0) * 1000;
        body.payment = target!.value;
        body.amount_msat = amountMsat;
        body.zap = await prepareZap({ pubkey: contact!.pubkey, payment: target!.value, amount_msat: amountMsat, comment: note.trim(), anonymous });
      }
      setResult(await api.post<Tx>("/api/payments", body));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  if (result) {
    const ok = result.state === "SETTLED";
    return (
      <Card className="mx-auto max-w-lg">
        <CardContent className="space-y-5 p-8 text-center">
          {ok ? <CheckCircle size={56} weight="duotone" className="mx-auto text-ok" /> : result.state === "PENDING" ? <Spinner size={56} className="mx-auto animate-spin text-warn" /> : <WarningCircle size={56} weight="duotone" className="mx-auto text-danger" />}
          <h1 className="text-2xl font-semibold">{ok ? "Paid" : result.state === "PENDING" ? "Payment in progress" : "Payment failed"}</h1>
          <Amount msat={result.amount_msat} big />
          {ok && <p className="text-sm text-muted">Fee {satAmount(Math.ceil(result.fee_msat / 1000))} · {dateTime(result.settled_at)}</p>}
          {result.state === "PENDING" && <p className="text-sm text-muted">It completes in the background; you will see it in Activity.</p>}
          {result.failure_reason && <Alert tone="danger" title="Reason">{result.failure_reason}</Alert>}
          {zapping && target?.kind === "bolt12" && result.state !== "FAILED" && (
            <ZapPublication transaction={result.public_id} auto={ok} />
          )}
          {result.payer_proof && <p className="break-all font-mono text-[11px] text-muted">Payer proof: {result.payer_proof}</p>}
          <div className="flex justify-center gap-3">
            <Link to="/" className="inline-flex h-10 items-center rounded-full border border-line px-5 text-sm">Done</Link>
            <Button variant="secondary" onClick={() => { setResult(null); setPreview(null); setPayment(""); setAmount(""); setNote(""); setMaxFee(""); setRecipient(null); setZapWanted(false); setAnonymous(false); }}>
              Send another
            </Button>
          </div>
        </CardContent>
      </Card>
    );
  }

  return (
    <div className="mx-auto max-w-lg space-y-5">
      <Link to="/" className="inline-flex items-center gap-1 text-sm text-muted"><ArrowLeft size={14} /> Wallet</Link>
      <h1 className="text-3xl font-semibold">Send</h1>
      <Card>
        <CardContent className="space-y-5 p-6">
          {contact && (
            <div className="space-y-3 rounded-[var(--radius-card)] border border-line p-3">
              <div className="flex items-center gap-3">
                <Avatar pubkey={contact.pubkey} picture={contact.picture} />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium">{contact.name ?? "Contact"}</p>
                  <p className="truncate text-xs text-muted">{contact.username ? `@${contact.username}` : contact.nip05 ?? contact.lud16}</p>
                </div>
                <button type="button" className="rounded-lg p-1 text-muted hover:text-fg" title="Clear" onClick={() => { setRecipient(null); setPayment(""); setPreview(null); }}>
                  <X size={16} />
                </button>
              </div>
              <TargetChoice targets={contact.targets ?? []} value={target?.value ?? payment.trim()} onChange={(t) => { setRecipient(contact); chooseTarget(t); }} />
              {theirAccount && (
                <p className="rounded-lg bg-accent-soft/60 px-3 py-2 text-xs">
                  {contact.name ?? "This contact"} has an account on this node, <span className="font-medium">{theirAccount.name}</span>.{" "}
                  <Link className="font-medium text-accent" to={`/accounts/${theirAccount.id}?move=topup`}>
                    Top it up from Main instead
                  </Link>{" "}
                  — no fee, nothing leaves the node.
                </p>
              )}
            </div>
          )}
          <Field
            label={recipient ? "Paying to" : "Who or what to pay"}
            hint="Type a Nostr contact's name, or paste a BOLT11 invoice, BOLT12 offer (lno1…), Lightning address or BIP-353 name (name@domain or ₿name@domain), LNURL or bitcoin: link."
          >
            <Textarea
              value={payment}
              onChange={(e) => { setPayment(e.target.value); setPreview(null); setRecipient(null); setHighlighted(0); }}
              onKeyDown={(e) => {
                if (!matches.length) return;
                if (e.key === "ArrowDown") { e.preventDefault(); setHighlighted((h) => Math.min(h + 1, matches.length - 1)); }
                else if (e.key === "ArrowUp") { e.preventDefault(); setHighlighted((h) => Math.max(h - 1, 0)); }
                else if (e.key === "Enter") {
                  const choice = [matches[highlighted], ...matches].find((m) => m?.pay_target);
                  if (choice) { e.preventDefault(); pickContact(choice); }
                }
                else if (e.key === "Escape") { setPayment(""); }
              }}
              aria-autocomplete="list"
              placeholder="A contact's name, or lnbc… / lno1… / ₿name@domain"
              className="font-mono text-xs"
              spellCheck={false}
              autoFocus
            />
            <ContactSuggestions matches={matches} loading={searching} discovering={discovering} highlighted={highlighted} onPick={pickContact} />
          </Field>

          {preview && (
            <div className="space-y-4 rounded-[var(--radius-card)] border border-line bg-surface-2/50 p-4">
              <div className="flex items-start justify-between gap-3">
                <div>
                  <p className="text-xs uppercase tracking-wide text-muted">
                    {preview.bip353 ? `₿${preview.bip353} · DNSSEC verified` : preview.kind === "bolt12" ? "BOLT12 offer" : preview.kind === "bolt11" ? "Lightning invoice" : preview.kind === "lnurl" ? `Lightning address${preview.payee ? ` · ${preview.payee}` : ""}` : "On-chain address"}
                    {preview.self_payment && " · internal"}
                  </p>
                  <p className="font-medium">{preview.description || "No description"}</p>
                </div>
                {preview.amount_msat ? <Amount msat={preview.amount_msat} className="text-right" /> : null}
              </div>
              {!preview.network_ok && <Alert tone="danger" title="Wrong network">This is for a different Bitcoin network than your node.</Alert>}
              {preview.is_expired && <Alert tone="danger" title="Expired">This invoice has expired.</Alert>}
              {preview.kind === "onchain" && <Alert tone="info" title="On-chain payment">Use Node → On-chain to send to a Bitcoin address.</Alert>}
              {!preview.amount_msat && preview.kind !== "onchain" && (
                <div className="space-y-1">
                  <Field
                    label={`Amount (${unitLabel()})`}
                    hint={preview.min_msat != null && preview.max_msat != null ? `Between ${msatAmount(preview.min_msat)} and ${msatAmount(preview.max_msat)}.` : undefined}
                  >
                    <Input inputMode="numeric" value={amount} onChange={(e) => setAmount(e.target.value)} placeholder="e.g. 5,000" autoFocus={!!preset && !preset.amountSats} />
                  </Field>
                  {max != null && max > 0 && (
                    <Button size="sm" variant="ghost" onClick={() => setAmount(String(max))}>
                      Max: {satAmount(max)}
                    </Button>
                  )}
                </div>
              )}
              {zappable && (
                <div className="space-y-2 text-sm">
                  <label className="flex items-center gap-2">
                    <input type="checkbox" checked={zapWanted} onChange={(e) => { setZapWanted(e.target.checked); setNote(""); }} />
                    Send as zap
                  </label>
                  {zapWanted && (
                    <>
                      <label className="flex items-center gap-2">
                        <input type="checkbox" checked={anonymous} onChange={(e) => setAnonymous(e.target.checked)} />
                        Anonymous
                      </label>
                      <p className="text-xs text-muted">
                        {anonymous
                          ? "Signed with a throwaway key: the zap is public, but does not name you."
                          : `Signed with your Nostr signer: the zap publicly shows it came from you.${target?.kind === "bolt12" ? " Your signer is asked twice, before and after paying." : ""}`}
                      </p>
                    </>
                  )}
                </div>
              )}
              {(zapping || preview.kind === "bolt12" || (preview.kind === "lnurl" && !!preview.comment_allowed)) && (
                <Field label={zapping ? "Zap comment (optional, public)" : "Note to the recipient (optional)"}>
                  <Input
                    value={note}
                    maxLength={zapping ? 280 : preview.kind === "lnurl" ? Math.min(preview.comment_allowed ?? 0, 512) : 512}
                    onChange={(e) => setNote(e.target.value)}
                  />
                </Field>
              )}
              {preview.kind !== "onchain" && !preview.self_payment && (
                <Field label={`Maximum routing fee (${unitLabel()}, optional)`} hint={badFee ? "Enter a whole number, or leave it empty for the default." : `Default: 1% of the amount, at least ${satAmount(10)}. With 0, only a route without a fee is used.`}>
                  <Input inputMode="numeric" value={maxFee} onChange={(e) => setMaxFee(e.target.value)} />
                </Field>
              )}
            </div>
          )}

          <AccountSelect label="Pay from" value={payFrom} onChange={setFrom} mainBalanceMsat={balances.data?.main_spendable_msat} />

          {preview && preview.kind !== "onchain" && short && (
            <Alert tone="warn" title="More than this balance can send">
              {internal || feeLimit === 0
                ? `It holds ${satAmount(balanceMax)}.`
                : `You can send up to ${satAmount(balanceMax)}: the rest of the ${msatAmount(balance)} is kept for the routing fee. What the fee does not use comes back.`}
            </Alert>
          )}

          {error && <Alert tone="danger" title="Could not send">{error}</Alert>}

          {!preview ? (
            <Button size="lg" className="w-full" disabled={!payment.trim() || busy} onClick={() => void review()}>
              {busy && <Spinner size={18} className="animate-spin" />} Review
            </Button>
          ) : (
            <Button
              size="lg"
              className="w-full"
              disabled={busy || badFee || !preview.network_ok || preview.is_expired || preview.kind === "onchain" || (!preview.amount_msat && !parseSats(amount))}
              onClick={() => void pay()}
            >
              {busy ? <Spinner size={18} className="animate-spin" /> : <PaperPlaneTilt size={18} />} {zapping ? "Zap" : "Pay"}
            </Button>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
