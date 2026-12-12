import { ArrowDown, ClipboardText, Lightning, LinkSimple, SlidersHorizontal, Warning, type Icon } from "@phosphor-icons/react";
import { useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "../../components/ui/card";
import { Disclosure, Field, QrBlock, Tabs } from "../../components/ui/extras";
import { Input, Textarea } from "../../components/ui/input";
import { api, type AppConn } from "../../lib/api";
import { parseSats, satAmount } from "../../lib/format";
import { walletAuthPath } from "../../lib/nwcAuth";
import { ChoiceCards, Group, Segmented } from "./controls";
import { ScopeForm, type ScopeFormValue } from "./ScopeForm";
import { SUPERUSER_SCOPE, SuperuserToggle, SuperuserWarning } from "./Superuser";
import { EXPIRIES, PRESETS, renewalPhrase, type Preset } from "./scopes";
import { linkLud16 } from "../../lib/pairing";
import { BalancePicker, balanceFields, balanceLabel, inAccount, useAccounts, type Balance } from "./BalancePicker";

const PRESET_ICONS: Record<Preset, Icon> = { receive: ArrowDown, full: Lightning, custom: SlidersHorizontal };

type Way = "create" | "request";

/** `?account=<id>` (from an account's page): the connection uses that account, fixed. */
export function NewConnection() {
  const [params] = useSearchParams();
  const fixedAccount = Number(params.get("account")) || null;
  const accounts = useAccounts();
  const [balance, setBalance] = useState<Balance>(fixedAccount ? { kind: "account", id: fixedAccount } : { kind: "main" });
  const [way, setWay] = useState<Way>("create");
  const [name, setName] = useState("");
  const [preset, setPreset] = useState<Preset>("full");
  const [form, setForm] = useState<ScopeFormValue>({ scopes: PRESETS.find((p) => p.id === "full")?.scopes ?? [], budgetSats: "10000", renewal: "monthly" });
  const [expiry, setExpiry] = useState<number | null>(null);
  const [relays, setRelays] = useState("");
  const [superuser, setSuperuser] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<{ app: AppConn; pairing_uri: string } | null>(null);

  const choose = (p: Preset) => {
    setPreset(p);
    const def = PRESETS.find((x) => x.id === p)!;
    // The budget is its own choice below, kept across access levels.
    if (p !== "custom") setForm({ ...form, scopes: def.scopes });
  };

  if (created) {
    return (
      <div className="mx-auto max-w-lg space-y-6">
        <h1 className="text-3xl font-semibold">Connect “{created.app.name}”</h1>
        <Alert tone="warn" title="Shown only once">
          This link is a secret: anyone who has it can use the connection within its permissions. Allod does not keep it; if you lose it,
          create a new link from the connection page.
        </Alert>
        <Card>
          <CardContent className="space-y-4 pt-6">
            <QrBlock value={created.pairing_uri} caption="Scan with a Nostr Wallet Connect app" />
            {linkLud16(created.pairing_uri) && (
                  <p className="text-sm text-muted">Includes the Lightning address {linkLud16(created.pairing_uri)}: the wallet app can show it and receive to it.</p>
                )}
          </CardContent>
        </Card>
        <Link to={fixedAccount ? `/accounts/${fixedAccount}` : `/connections/${created.app.id}`} className="text-sm text-accent">
          {fixedAccount ? "Done, back to the account" : "Done, go to the connection"}
        </Link>
      </div>
    );
  }

  const budget = parseSats(form.budgetSats);
  const pays = form.scopes.includes("pay_invoice");
  const shared = inAccount(balance);
  const needsName = balance.kind === "new" && !balance.name.trim();
  const expiryLabel = EXPIRIES.find((e) => e.days === expiry)?.label ?? "Never";
  const create = async () => {
    setBusy(true);
    setError(null);
    try {
      const relayList = relays.split(/\s+/).filter(Boolean);
      const r = await api.post<{ app: AppConn; pairing_uri: string }>("/api/apps", {
        name: name.trim(),
        // The node key is not an account's: no signing inside one.
        scopes: [...form.scopes.filter((s) => !(shared && s === "sign_message")), ...(superuser ? [SUPERUSER_SCOPE] : [])],
        max_amount_msat: pays && budget ? budget * 1000 : 0,
        budget_renewal: form.renewal,
        ...balanceFields(balance),
        expires_at: expiry ? Math.floor(Date.now() / 1000) + expiry * 86400 : undefined,
        relay_urls: relayList.length ? relayList : undefined,
      });
      setCreated(r);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto max-w-2xl space-y-6">
      <div className="space-y-1">
        <h1 className="text-3xl font-semibold">New connection</h1>
        <p className="text-sm text-muted">
          {fixedAccount
            ? `Let an app use the account ${balanceLabel(balance, accounts)} over Nostr Wallet Connect.`
            : "Let an app use this wallet over Nostr Wallet Connect."}
        </p>
      </div>
      {!fixedAccount && (
      <Tabs<Way>
        tabs={[
          { id: "create", label: "Create a link" },
          { id: "request", label: "Paste an app's link" },
        ]}
        value={way}
        onChange={setWay}
      />
      )}
      {way === "request" && !fixedAccount ? (
        <AppRequest />
      ) : (
        <Card>
          <CardContent className="space-y-7 pt-5">
            <Field label="App name">
              <Input
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="e.g. Damus, Primal, my shop"
                maxLength={100}
                className="h-11 text-base"
              />
            </Field>
            <Group id="new-access" title="Access">
              <ChoiceCards
                labelledBy="new-access"
                options={PRESETS.map((p) => ({ value: p.id, label: p.label, hint: p.hint, icon: PRESET_ICONS[p.id] }))}
                value={preset}
                onChange={choose}
              />
            </Group>
            {!fixedAccount && <BalancePicker value={balance} onChange={setBalance} />}
            <ScopeForm
              inAccount={shared}
              value={form}
              onChange={(v) => {
                setForm(v);
                setPreset("custom");
              }}
            />
            <Group id="new-expires" title="Expires" hint="After this the app can no longer use the connection.">
              <Segmented
                labelledBy="new-expires"
                options={EXPIRIES.map((e) => ({ value: e.days, label: e.label }))}
                value={expiry}
                onChange={setExpiry}
              />
            </Group>
            <Disclosure label="Advanced">
              <div className="space-y-4">
                <Field label="Relays" hint="One per line. Empty: the node's default relays.">
                  <Textarea
                    className="min-h-20 font-mono text-xs"
                    value={relays}
                    onChange={(e) => setRelays(e.target.value)}
                    placeholder="wss://relay.example"
                  />
                </Field>
                <SuperuserToggle checked={superuser} onChange={setSuperuser} />
              </div>
            </Disclosure>
            {superuser && <SuperuserWarning />}
            {pays && !budget && (
              <Alert tone="warn" title="No budget">
                <Warning size={14} className="inline" /> This app can spend everything the connection can reach.
              </Alert>
            )}
            <dl className="grid grid-cols-3 gap-3 rounded-xl bg-surface-2/70 p-4 text-sm">
              <div>
                <dt className="text-xs text-muted">Spending</dt>
                <dd className="font-medium">{!pays ? "None" : budget ? `${satAmount(budget)} ${renewalPhrase(form.renewal)}` : "No limit"}</dd>
              </div>
              <div>
                <dt className="text-xs text-muted">Balance</dt>
                <dd className="font-medium">{balanceLabel(balance, accounts)}</dd>
              </div>
              <div>
                <dt className="text-xs text-muted">Expires</dt>
                <dd className="font-medium">{expiry ? `In ${expiryLabel}` : "Never"}</dd>
              </div>
            </dl>
            {error && (
              <Alert tone="danger" title="Could not create the connection">
                {error}
              </Alert>
            )}
            <Button size="lg" className="w-full" disabled={busy || !name.trim() || needsName} onClick={() => void create()}>
              <LinkSimple size={18} /> {busy ? "Creating…" : "Create connection"}
            </Button>
          </CardContent>
        </Card>
      )}
    </div>
  );
}

/** An app that makes its own key shows a `nostr+walletauth://` link (NWC-08): pasted here,
 * it opens the confirmation page, and the app's secret never leaves the app. */
function AppRequest() {
  const navigate = useNavigate();
  const [link, setLink] = useState("");
  const path = walletAuthPath(link);
  const canPaste = typeof navigator !== "undefined" && !!navigator.clipboard?.readText;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Connect with the app's own link</CardTitle>
        <p className="text-sm text-muted">
          Some apps make their own key and show a link that starts with nostr+walletauth://. Paste it here: you see what the
          app asks for before anything is created, and its secret never leaves the app.
        </p>
      </CardHeader>
      <CardContent className="space-y-3">
        <Field label="Connection request">
          <div className="flex gap-2">
            <Input value={link} onChange={(e) => setLink(e.target.value)} placeholder="nostr+walletauth://…" className="font-mono text-xs" />
            {canPaste && (
              <Button
                variant="secondary"
                className="shrink-0"
                onClick={async () => {
                  try {
                    setLink((await navigator.clipboard.readText()).trim());
                  } catch {
                    // Permission refused: the field still takes a normal paste.
                  }
                }}
              >
                <ClipboardText size={16} /> Paste
              </Button>
            )}
          </div>
        </Field>
        {link.trim() && !path && <p className="text-xs text-danger">This is not a connection request link with a relay.</p>}
        <Button disabled={!path} onClick={() => path && void navigate(path)}>
          Review request
        </Button>
      </CardContent>
    </Card>
  );
}
