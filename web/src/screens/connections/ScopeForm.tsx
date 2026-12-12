import { Check } from "@phosphor-icons/react";
import { Switch } from "../../components/ui/extras";
import { parseSats, unitLabel } from "../../lib/format";
import { cn } from "../../lib/utils";
import { Group, Segmented } from "./controls";
import { BUDGET_STEPS, RENEWALS, SCOPES, renewalLabel } from "./scopes";

export interface ScopeFormValue {
  scopes: string[];
  budgetSats: string;
  renewal: string;
  isolated: boolean;
}

export function ScopeForm({
  value,
  onChange,
  lockIsolated,
}: {
  value: ScopeFormValue;
  onChange: (v: ScopeFormValue) => void;
  lockIsolated?: boolean;
}) {
  const toggle = (id: string) =>
    onChange({ ...value, scopes: value.scopes.includes(id) ? value.scopes.filter((s) => s !== id) : [...value.scopes, id] });
  const budget = parseSats(value.budgetSats);
  const unit = unitLabel();
  return (
    <div className="space-y-6">
      <Group id="scope-permissions" title="Permissions" hint={`${value.scopes.length} of ${SCOPES.length} allowed`}>
        <div className="grid gap-2 sm:grid-cols-2">
          {SCOPES.map((s) => {
            const disabled = s.id === "sign_message" && value.isolated;
            const on = value.scopes.includes(s.id) && !disabled;
            return (
              <label
                key={s.id}
                className={cn(
                  "relative flex cursor-pointer items-start gap-3 rounded-xl border p-3 transition has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-accent/40",
                  on ? "border-accent/60 bg-accent-soft/40" : "border-line hover:bg-surface-2",
                  disabled && "cursor-not-allowed opacity-50",
                )}
              >
                <input type="checkbox" className="peer sr-only" disabled={disabled} checked={on} onChange={() => toggle(s.id)} />
                <span
                  aria-hidden="true"
                  className={cn(
                    "mt-0.5 grid size-5 shrink-0 place-items-center rounded-md border transition",
                    on ? "border-accent bg-accent text-accent-fg" : "border-line bg-surface",
                  )}
                >
                  {on && <Check size={12} weight="bold" />}
                </span>
                <span className="min-w-0">
                  <span className="block text-sm font-medium">{s.label}</span>
                  <span className="block text-xs text-muted">{s.hint}</span>
                </span>
              </label>
            );
          })}
        </div>
      </Group>

      {value.scopes.includes("pay_invoice") && (
        <Group id="scope-budget" title="Spending budget" hint="The most it can pay before the budget renews.">
          <div className="space-y-3 rounded-xl border border-line p-4">
            <div className="flex items-center rounded-lg border border-line bg-surface focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/25">
              {unit === "₿" && <span className="pl-3 text-lg text-muted">₿</span>}
              <input
                aria-labelledby="scope-budget"
                inputMode="numeric"
                value={value.budgetSats}
                onChange={(e) => onChange({ ...value, budgetSats: e.target.value })}
                placeholder="No limit"
                className="h-12 min-w-0 flex-1 bg-transparent px-3 text-lg font-medium tabular-nums placeholder:font-normal placeholder:text-muted focus:outline-none"
              />
              {unit !== "₿" && <span className="pr-3 text-sm text-muted">{unit}</span>}
            </div>
            <div className="flex flex-wrap gap-2">
              {BUDGET_STEPS.map((n) => (
                <button
                  key={n}
                  type="button"
                  onClick={() => onChange({ ...value, budgetSats: String(n) })}
                  className={cn(
                    "rounded-full border px-3 py-1 text-xs tabular-nums transition",
                    budget === n ? "border-accent bg-accent-soft text-accent" : "border-line text-muted hover:text-fg",
                  )}
                >
                  {n.toLocaleString()}
                </button>
              ))}
              <button
                type="button"
                onClick={() => onChange({ ...value, budgetSats: "" })}
                className={cn(
                  "rounded-full border px-3 py-1 text-xs transition",
                  budget == null ? "border-warn/60 bg-warn/10 text-fg" : "border-line text-muted hover:text-fg",
                )}
              >
                No limit
              </button>
            </div>
            {budget != null && (
              <div className="space-y-2 pt-1">
                <p id="scope-renews" className="text-xs font-medium text-muted">
                  Renews
                </p>
                <Segmented
                  labelledBy="scope-renews"
                  options={RENEWALS.map((r) => ({ value: r as string, label: renewalLabel(r) }))}
                  value={value.renewal}
                  onChange={(r) => onChange({ ...value, renewal: r })}
                />
              </div>
            )}
          </div>
        </Group>
      )}

      {!lockIsolated && (
        <div className="flex items-start justify-between gap-4 rounded-xl border border-line p-4">
          <div>
            <p className="text-sm font-medium">Isolated balance</p>
            <p className="text-xs text-muted">The connection gets its own balance and sees only its own payments.</p>
          </div>
          <Switch
            label="Isolated balance"
            checked={value.isolated}
            onChange={(on) => onChange({ ...value, isolated: on, scopes: on ? value.scopes.filter((s) => s !== "sign_message") : value.scopes })}
          />
        </div>
      )}
    </div>
  );
}
