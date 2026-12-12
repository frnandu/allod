import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import useSWR from "swr";
import { Amount } from "../../components/Amount";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "../../components/ui/card";
import { CopyButton, Empty, Field, Modal, QrBlock } from "../../components/ui/extras";
import { Input } from "../../components/ui/input";
import { api, fetcher, type AppConn } from "../../lib/api";
import { ago, dateTime, parseSats } from "../../lib/format";
import { useNow } from "../../lib/useNow";
import { shorten } from "../../lib/utils";
import { PictureDialog, pictureSource } from "../../components/PictureDialog";
import { AppIcon } from "./AppIcon";
import { BudgetBar } from "./BudgetBar";
import { PushDevices } from "./PushDevices";
import { ScopeForm, type ScopeFormValue } from "./ScopeForm";
import { SUPERUSER_SCOPE, SuperuserToggle, SuperuserWarning } from "./Superuser";
import { scopeLabel } from "./scopes";
import { linkLud16 } from "../../lib/pairing";

export function ConnectionDetail() {
  const { id } = useParams();
  const nav = useNavigate();
  const { data: a, mutate, error } = useSWR<AppConn>(`/api/apps/${id}`, fetcher, { refreshInterval: 15000 });
  const [editing, setEditing] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const [picturing, setPicturing] = useState(false);
  const [uri, setUri] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const now = useNow();

  if (error) return <p className="text-sm text-muted">{String(error.message)}</p>;
  if (!a) return <p className="text-sm text-muted">Loading…</p>;
  const expired = a.expires_at != null && a.expires_at <= now;
  const revoked = a.closed_at != null;

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-3">
        {!revoked ? (
          <button
            type="button"
            onClick={() => setPicturing(true)}
            aria-label="Change picture"
            title={pictureSource(a) ?? "Add a picture"}
            className="rounded-full focus-visible:outline-2 focus-visible:outline-accent"
          >
            <AppIcon icon={a.icon} className="size-10" size={20} />
          </button>
        ) : (
          <AppIcon icon={a.icon} className="size-10" size={20} />
        )}
        <h1 className="text-3xl font-semibold">{a.name}</h1>
        {a.account_id != null ? (
          <Link to={`/accounts/${a.account_id}`}>
            <Badge tone="accent">{a.account_name ?? "account"}</Badge>
          </Link>
        ) : (
          <Badge tone="neutral">Main</Badge>
        )}
        {revoked ? <Badge tone="danger">revoked {dateTime(a.closed_at)}</Badge> : expired && <Badge tone="danger">expired</Badge>}
      </div>
      {a.icon_from && (
        <p className="-mt-4 text-xs text-muted">
          Picture {pictureSource(a)?.replace(/^Chosen/, "chosen")} Click it to change or remove it.
        </p>
      )}
      {picturing && (
        <PictureDialog
          app={a}
          title="Connection picture"
          preview={<AppIcon icon={a.icon} className="size-14" size={28} />}
          onClose={() => setPicturing(false)}
          onDone={() => void mutate()}
        />
      )}
      {revoked && (
        <Alert tone="info" title="This connection was revoked">
          It answers nothing anymore. Its payments stay in your wallet's history.
        </Alert>
      )}
      <div className="grid gap-4 lg:grid-cols-2">
        <Card>
          <CardHeader className="flex-row items-center justify-between">
            <CardTitle>Permissions</CardTitle>
            {!revoked && (
              <Button size="sm" variant="ghost" onClick={() => setEditing(true)}>
                Edit
              </Button>
            )}
          </CardHeader>
          <CardContent className="space-y-4 text-sm">
            <div className="flex flex-wrap gap-2">
              {a.scopes.length ? (
                a.scopes.map((s) => (
                  <Badge key={s} tone={s === SUPERUSER_SCOPE ? "danger" : "neutral"}>
                    {scopeLabel(s)}
                  </Badge>
                ))
              ) : (
                <span className="text-muted">None</span>
              )}
            </div>
            {a.methods && (
              <p className="text-xs text-muted">
                The app asked for this connection itself, so it can use only what it asked for:{" "}
                {a.methods.length ? a.methods.join(", ") : "its own details"}. Editing the permissions lifts this.
              </p>
            )}
            {a.scopes.includes(SUPERUSER_SCOPE) && <SuperuserWarning />}
            <BudgetBar budget={a.budget} />
            {a.balance_msat != null && (
              <p>
                Balance of {a.account_name ?? "its account"} <Amount msat={a.balance_msat} />
              </p>
            )}
            <p className="text-muted">
              {a.last_used_at ? `Last used ${ago(a.last_used_at)}` : "Never used"} · created {dateTime(a.created_at)}
              {a.expires_at != null && ` · ${expired ? "expired" : "expires"} ${dateTime(a.expires_at)}`}
            </p>
            <p className="text-xs text-muted">
              Wallet key <span className="font-mono">{shorten(a.wallet_pubkey ?? "", 10, 6)}</span> · app key{" "}
              <span className="font-mono">{shorten(a.app_pubkey, 10, 6)}</span>
            </p>
          </CardContent>
        </Card>
        {!revoked && (
        <Card>
          <CardHeader>
            <CardTitle>Connection link</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3 text-sm">
            <p className="text-muted">The link was shown once. A new link replaces the old one, and the app using it stops working.</p>
            {uri ? (
              <div className="space-y-3">
                <QrBlock value={uri} />
                <CopyButton value={uri} label="Copy connection link" />
                {linkLud16(uri) && (
                  <p className="text-sm text-muted">Includes the Lightning address {linkLud16(uri)}: the wallet app can show it and receive to it.</p>
                )}
              </div>
            ) : (
              <Button
                variant="secondary"
                onClick={async () => {
                  setErr(null);
                  try {
                    const r = await api.post<{ pairing_uri: string }>(`/api/apps/${a.id}/regenerate`, {});
                    setUri(r.pairing_uri);
                    void mutate();
                  } catch (e) {
                    setErr(e instanceof Error ? e.message : String(e));
                  }
                }}
              >
                Create a new link
              </Button>
            )}
            <Button variant="danger" onClick={() => setRevoking(true)}>
              Revoke connection
            </Button>
            {err && <Alert tone="danger" title="Error">{err}</Alert>}
          </CardContent>
        </Card>
        )}
      </div>
      <Card>
        <CardHeader>
          <CardTitle>Recent requests</CardTitle>
        </CardHeader>
        <div className="divide-y divide-line border-t border-line">
          {a.requests?.length ? (
            a.requests.map((r) => (
              <div key={r.id} className="flex items-center justify-between px-5 py-2 text-sm">
                <span className="font-mono text-xs">{r.method ?? "—"}</span>
                <span className="flex items-center gap-3">
                  <Badge tone={r.state === "executed" ? "ok" : r.state === "error" ? "danger" : "neutral"}>{r.state}</Badge>
                  <span className="text-xs text-muted">{ago(r.created_at)}</span>
                </span>
              </div>
            ))
          ) : (
            <div className="p-4">
              <Empty>No requests yet.</Empty>
            </div>
          )}
        </div>
      </Card>
      {a.scopes.includes("notifications") && <PushDevices appId={a.id} />}
      {editing && <EditConnection app={a} onClose={() => setEditing(false)} onDone={() => void mutate()} />}
      <Modal open={revoking} onClose={() => setRevoking(false)} title="Revoke this connection?">
        <div className="space-y-4">
          <p className="text-sm text-muted">
            The app loses access immediately. Its payment history stays in your wallet.
            {a.account_id != null && ` The account ${a.account_name ?? ""} keeps its balance and its other connections.`}
          </p>
          {a.scopes.includes(SUPERUSER_SCOPE) && (
            <p className="text-sm text-muted">Connections this app created are revoked with it.</p>
          )}
          {err && <Alert tone="danger" title="Could not revoke">{err}</Alert>}
          <Button
            variant="danger"
            className="w-full"
            onClick={async () => {
              try {
                await api.del(`/api/apps/${a.id}`);
                nav(a.account_id != null ? `/accounts/${a.account_id}` : "/connections");
              } catch (e) {
                setErr(e instanceof Error ? e.message : String(e));
              }
            }}
          >
            Revoke
          </Button>
        </div>
      </Modal>
    </div>
  );
}

function EditConnection({ app, onClose, onDone }: { app: AppConn; onClose: () => void; onDone: () => void }) {
  const [name, setName] = useState(app.name);
  const [superuser, setSuperuser] = useState(app.scopes.includes(SUPERUSER_SCOPE));
  const [form, setForm] = useState<ScopeFormValue>({
    scopes: app.scopes.filter((s) => s !== SUPERUSER_SCOPE),
    budgetSats: app.max_amount_msat ? String(app.max_amount_msat / 1000) : "",
    renewal: app.budget_renewal,
  });
  const [error, setError] = useState<string | null>(null);
  return (
    <Modal open onClose={onClose} title="Edit connection">
      <div className="space-y-4">
        <Field label="Name">
          <Input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <ScopeForm value={form} onChange={setForm} inAccount={app.account_id != null} />
        <details className="text-sm">
          <summary className="cursor-pointer text-muted">Advanced</summary>
          <div className="pt-3">
            <SuperuserToggle checked={superuser} onChange={setSuperuser} />
          </div>
        </details>
        {superuser && <SuperuserWarning />}
        {error && <Alert tone="danger" title="Could not save">{error}</Alert>}
        <Button
          className="w-full"
          onClick={async () => {
            try {
              const budget = parseSats(form.budgetSats);
              await api.patch(`/api/apps/${app.id}`, {
                name,
                scopes: superuser ? [...form.scopes, SUPERUSER_SCOPE] : form.scopes,
                max_amount_msat: budget ? budget * 1000 : 0,
                budget_renewal: form.renewal,
              });
              onDone();
              onClose();
            } catch (e) {
              setError(e instanceof Error ? e.message : String(e));
            }
          }}
        >
          Save
        </Button>
      </div>
    </Modal>
  );
}
