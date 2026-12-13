// Which wallet a connection spends from and is credited to: Main, an open account, or a
// new account made with it (name only, so New connection stays one screen).

import { Input } from "../../components/ui/input";
import { useAccounts as useAccountList } from "../../lib/account";
import type { Account } from "../../lib/api";
import { Group } from "./controls";

export type Balance = { kind: "main" } | { kind: "account"; id: number } | { kind: "new"; name: string };

/** The request fields for a balance choice (`POST /api/apps`). */
export function balanceFields(b: Balance): { account_id?: number; new_account?: { name: string } } {
  if (b.kind === "account") return { account_id: b.id };
  if (b.kind === "new") return { new_account: { name: b.name.trim() } };
  return {};
}

/** Whether a connection with this balance spends from an account (no node-key signing). */
export function inAccount(b: Balance): boolean {
  return b.kind !== "main";
}

/** Open accounts, the owner's first, then those each app made, grouped under that app. */
export function groupAccounts(accounts: Account[]): { label: string; items: Account[] }[] {
  const open = accounts.filter((a) => a.closed_at == null);
  const groups: { label: string; items: Account[] }[] = [];
  const own = open.filter((a) => a.created_by_app_id == null);
  if (own.length) groups.push({ label: "Your accounts", items: own });
  for (const a of open.filter((x) => x.created_by_app_id != null)) {
    const label = `Created by ${a.created_by_name ?? "an app"}`;
    const g = groups.find((x) => x.label === label);
    if (g) g.items.push(a);
    else groups.push({ label, items: [a] });
  }
  return groups;
}

export function balanceLabel(b: Balance, accounts: Account[] | undefined): string {
  if (b.kind === "main") return "Main";
  if (b.kind === "new") return b.name.trim() || "A new account";
  return accounts?.find((a) => a.id === b.id)?.name ?? "An account";
}

export function useAccounts(): Account[] | undefined {
  return useAccountList().data?.items;
}

export function BalancePicker({ value, onChange }: { value: Balance; onChange: (b: Balance) => void }) {
  const accounts = useAccounts();
  const groups = groupAccounts(accounts ?? []);
  const selected = value.kind === "main" ? "main" : value.kind === "new" ? "new" : `a:${value.id}`;
  return (
    <Group id="new-balance" title="Balance" hint="The money the app spends and receives into.">
      <select
        aria-labelledby="new-balance"
        className="h-11 w-full rounded-lg border border-line bg-surface px-3 text-sm"
        value={selected}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "main") onChange({ kind: "main" });
          else if (v === "new") onChange({ kind: "new", name: "" });
          else onChange({ kind: "account", id: Number(v.slice(2)) });
        }}
      >
        <option value="main">Main (your wallet)</option>
        {groups.map((g) => (
          <optgroup key={g.label} label={g.label}>
            {g.items.map((a) => (
              <option key={a.id} value={`a:${a.id}`}>
                {a.name}
              </option>
            ))}
          </optgroup>
        ))}
        <option value="new">New account…</option>
      </select>
      {value.kind === "new" && (
        <Input
          aria-label="New account name"
          value={value.name}
          onChange={(e) => onChange({ kind: "new", name: e.target.value })}
          placeholder="Account name, e.g. Pocket money"
          maxLength={100}
        />
      )}
      {value.kind !== "main" && (
        <p className="text-xs text-muted">
          {value.kind === "new" ? "A new, empty account: top it up from Main on its page. " : ""}
          The app shares the account's balance and history with its other connections, and cannot sign with the node key.
        </p>
      )}
    </Group>
  );
}
