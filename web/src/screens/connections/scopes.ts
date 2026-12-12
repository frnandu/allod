// Plain-language scope labels and presets (SPEC §9.1, §13 Connections).

export const SCOPES: { id: string; label: string; hint: string }[] = [
  { id: "pay_invoice", label: "Send payments", hint: "Pay invoices and offers, within the budget" },
  { id: "get_balance", label: "Read balance", hint: "See the balance it can spend" },
  { id: "make_invoice", label: "Receive payments", hint: "Create invoices and offers" },
  { id: "lookup_invoice", label: "Look up payments", hint: "Check the status of a payment" },
  { id: "list_transactions", label: "Read history", hint: "List its transactions" },
  { id: "get_info", label: "Read node info", hint: "Node alias, public key and network" },
  { id: "notifications", label: "Payment notifications", hint: "Be told when payments arrive or leave" },
  { id: "sign_message", label: "Sign messages", hint: "Sign with the node key (not for isolated connections)" },
];

export type Preset = "receive" | "full" | "custom";

export const PRESETS: { id: Preset; label: string; hint: string; scopes: string[] }[] = [
  {
    id: "receive",
    label: "Receive only",
    hint: "Gets paid and sees its history, cannot pay",
    scopes: ["get_balance", "make_invoice", "lookup_invoice", "list_transactions", "get_info", "notifications"],
  },
  {
    id: "full",
    label: "Full access",
    hint: "Pays and receives, within the budget below",
    scopes: ["pay_invoice", "get_balance", "make_invoice", "lookup_invoice", "list_transactions", "get_info", "notifications"],
  },
  { id: "custom", label: "Custom", hint: "Pick each permission yourself", scopes: [] },
];

export const RENEWALS = ["daily", "weekly", "monthly", "yearly", "never"] as const;

/** Budget amounts one tap away, in sats. */
export const BUDGET_STEPS = [1_000, 10_000, 100_000, 1_000_000];

/** "daily" → "Daily". */
export function renewalLabel(r: string): string {
  return r.charAt(0).toUpperCase() + r.slice(1);
}

/** How long a budget lasts, after an amount: "a month", "in total". */
export function renewalPhrase(r: string): string {
  const per: Record<string, string> = { daily: "a day", weekly: "a week", monthly: "a month", yearly: "a year" };
  return per[r] ?? "in total";
}

export const EXPIRIES: { label: string; days: number | null }[] = [
  { label: "Never", days: null },
  { label: "1 week", days: 7 },
  { label: "1 month", days: 30 },
  { label: "1 year", days: 365 },
];

export function scopeLabel(id: string): string {
  if (id === "superuser") return "Create app connections";
  return SCOPES.find((s) => s.id === id)?.label ?? id;
}
