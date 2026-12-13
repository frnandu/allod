import { Funnel, Plus } from "@phosphor-icons/react";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { AccountAvatar } from "../../components/AccountAvatar";
import useSWR from "swr";
import { Amount } from "../../components/Amount";
import { MobileAppButton } from "../../components/MobileApp";
import { Badge } from "../../components/ui/badge";
import { Card } from "../../components/ui/card";
import { Empty } from "../../components/ui/extras";
import { useAccounts } from "../../lib/account";
import { fetcher, type Account, type AppConn } from "../../lib/api";
import { ago } from "../../lib/format";
import { useNow } from "../../lib/useNow";
import { cn } from "../../lib/utils";
import { AppIcon } from "./AppIcon";
import { BudgetBar } from "./BudgetBar";

/** A wallet the list can be narrowed to: `main` or an account id (`?wallet=` in the URL). */
type WalletKey = "main" | number;

const walletOf = (a: AppConn): WalletKey => a.account_id ?? "main";

/** The wallets that have connections, with how many: Main first, then the accounts in the
 * order of the Accounts page (the owner's, then those apps made). */
function walletsOf(conns: AppConn[], accounts: Account[]) {
  const count = new Map<WalletKey, number>();
  for (const c of conns) count.set(walletOf(c), (count.get(walletOf(c)) ?? 0) + 1);
  const order = (k: WalletKey) => {
    if (k === "main") return -1;
    const own = accounts.filter((a) => a.created_by_app_id == null);
    const i = [...own, ...accounts.filter((a) => a.created_by_app_id != null)].findIndex((a) => a.id === k);
    return i < 0 ? accounts.length + k : i;
  };
  return [...count.entries()]
    .map(([key, n]) => {
      const account = key === "main" ? undefined : accounts.find((a) => a.id === key);
      const name = key === "main" ? "Main" : (account?.name ?? conns.find((c) => c.account_id === key)?.account_name ?? "Account");
      return { key, n, name, account };
    })
    .sort((a, b) => order(a.key) - order(b.key));
}

function parseWallet(v: string | null): WalletKey | null {
  if (v === "main") return "main";
  const n = Number(v);
  return v && Number.isInteger(n) && n > 0 ? n : null;
}

/** One-tap filter by wallet: a row of chips with each wallet's picture, name and count. */
function WalletFilter({
  wallets,
  total,
  value,
  onChange,
}: {
  wallets: ReturnType<typeof walletsOf>;
  total: number;
  value: WalletKey | null;
  onChange: (w: WalletKey | null) => void;
}) {
  const chip = (on: boolean) =>
    cn(
      "inline-flex h-9 shrink-0 items-center gap-2 rounded-full border pr-3 text-sm whitespace-nowrap transition focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
      on ? "border-accent bg-accent-soft font-medium text-fg" : "border-line text-muted hover:bg-surface-2 hover:text-fg",
    );
  const count = (n: number, on: boolean) => (
    <span className={cn("rounded-full px-1.5 text-xs tabular-nums", on ? "bg-accent text-accent-fg" : "bg-surface-2")}>{n}</span>
  );
  return (
    <div className="flex items-center gap-3">
      <span id="wallet-filter" className="shrink-0 text-sm text-muted">
        Filter by account:
      </span>
      <div role="group" aria-labelledby="wallet-filter" className="-mx-1 flex min-w-0 gap-2 overflow-x-auto px-1 py-1">
      <button type="button" aria-pressed={value === null} className={cn(chip(value === null), "pl-3")} onClick={() => onChange(null)}>
        All {count(total, value === null)}
      </button>
      {wallets.map((w) => {
        const on = value === w.key;
        return (
          <button
            key={w.key}
            type="button"
            aria-pressed={on}
            title={w.key === "main" ? "Connections that use Main" : `Connections that use ${w.name}`}
            className={cn(chip(on), "pl-1")}
            // Tapping the chosen wallet again shows all.
            onClick={() => onChange(on ? null : w.key)}
          >
            <AccountAvatar
              accountId={w.key === "main" ? null : w.key}
              seed={w.key === "main" ? "main" : (w.account?.app_pubkey ?? String(w.key))}
              icon={w.account?.icon}
              nostrIcon={w.account?.nostr_icon}
              nostrPubkey={w.account?.nostr_pubkey}
              size={28}
            />
            <span className="max-w-40 truncate">{w.name}</span>
            {count(w.n, on)}
          </button>
        );
      })}
      </div>
    </div>
  );
}

export function Connections() {
  const { data, error } = useSWR<AppConn[]>("/api/apps", fetcher, { refreshInterval: 15000 });
  const accounts = useAccounts().data?.items ?? [];
  const now = useNow();
  const [params, setParams] = useSearchParams();
  const wallet = parseWallet(params.get("wallet"));
  const setWallet = (w: WalletKey | null) =>
    setParams(
      (p) => {
        if (w === null) p.delete("wallet");
        else p.set("wallet", String(w));
        return p;
      },
      { replace: true },
    );
  const wallets = walletsOf(data ?? [], accounts);
  const shown = (data ?? []).filter((a) => wallet === null || walletOf(a) === wallet);
  const filteredName = wallet === null ? null : (wallets.find((w) => w.key === wallet)?.name ?? null);
  // Worth filtering only when the connections use more than one wallet.
  const canFilter = wallets.length > 1 || wallet !== null;
  // Hidden until asked for; open from the start when the address already filters.
  const [filtersOpen, setFiltersOpen] = useState(wallet !== null);
  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between gap-4">
        <div>
          <h1 className="text-3xl font-semibold">Connections</h1>
          <p className="text-sm text-muted">Apps that use your wallet through Nostr Wallet Connect.</p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <MobileAppButton variant="outline" />
          <Link to="/connections/new" className="inline-flex h-10 items-center gap-2 rounded-full bg-accent px-5 text-sm font-medium text-accent-fg">
            <Plus size={16} weight="bold" /> New connection
          </Link>
        </div>
      </div>
      {error && <p className="text-sm text-muted">{String(error.message)}</p>}
      {data?.length ? (
        <Card className="overflow-hidden">
          {/* The list's own toolbar: what is shown on the left, tools on the right (sorting
              and others come here later). */}
          <div role="toolbar" aria-label="List tools" className="flex min-h-11 items-center justify-between gap-3 border-b border-line px-4 py-1.5">
            <span className="text-xs text-muted">
              {wallet === null ? `${data.length} ${data.length === 1 ? "connection" : "connections"}` : `${shown.length} of ${data.length} · ${filteredName ?? "one account"}`}
            </span>
            <div className="flex items-center gap-1">
              {canFilter && (
                <button
                  type="button"
                  aria-label="Filters"
                  title={wallet === null ? "Filters" : `Filters: ${filteredName ?? "one account"}`}
                  aria-expanded={filtersOpen}
                  aria-controls="connection-filters"
                  onClick={() => setFiltersOpen((o) => !o)}
                  className={cn(
                    "relative inline-flex size-8 items-center justify-center rounded-md transition focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
                    filtersOpen || wallet !== null ? "bg-accent-soft text-accent" : "text-muted hover:bg-surface-2 hover:text-fg",
                  )}
                >
                  <Funnel size={18} weight={wallet !== null ? "fill" : "regular"} />
                  {/* A filter in use stays visible while the panel is folded. */}
                  {wallet !== null && <span aria-hidden className="absolute right-1 top-1 size-1.5 rounded-full bg-accent" />}
                </button>
              )}
            </div>
          </div>
          {canFilter && filtersOpen && (
            <div id="connection-filters" className="border-b border-line bg-surface-2/40 px-4 py-3">
              <WalletFilter wallets={wallets} total={data.length} value={wallet} onChange={setWallet} />
            </div>
          )}
          {shown.length ? (
            <div className="divide-y divide-line">
              {shown.map((a) => (
                <Link key={a.id} to={`/connections/${a.id}`} className="grid gap-3 p-4 hover:bg-surface-2 sm:grid-cols-[1fr_220px]">
                  <div className="flex min-w-0 items-start gap-3">
                    <AppIcon icon={a.icon} className="mt-0.5 size-9" />
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-medium">{a.name}</span>
                        <Badge tone={a.account_id != null ? "accent" : "neutral"}>{a.account_name ?? "Main"}</Badge>
                        {a.expires_at != null && a.expires_at <= now && <Badge tone="danger">expired</Badge>}
                      </div>
                      <p className="text-xs text-muted">
                        {a.last_used_at ? `Used ${ago(a.last_used_at)}` : "Never used"}
                        {a.expires_at != null && a.expires_at > now && ` · expires ${new Date(a.expires_at * 1000).toLocaleDateString()}`}
                      </p>
                      {a.balance_msat != null && (
                        <p className="text-xs text-muted">
                          Balance of {a.account_name ?? "its account"} <Amount msat={a.balance_msat} />
                        </p>
                      )}
                    </div>
                  </div>
                  <BudgetBar budget={a.budget} />
                </Link>
              ))}
            </div>
          ) : (
            <p className="p-6 text-center text-sm text-muted">
              No connection uses {filteredName ?? "this wallet"}.{" "}
              <button type="button" className="text-accent" onClick={() => setWallet(null)}>
                Show all
              </button>
            </p>
          )}
        </Card>
      ) : (
        <Empty>{data ? "No connections yet. Create one and paste its link into a Nostr Wallet Connect app." : "Loading…"}</Empty>
      )}
    </div>
  );
}
