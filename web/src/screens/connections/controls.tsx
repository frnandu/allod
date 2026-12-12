// Form controls of the connection forms: a group with its own heading (a <label> around
// several buttons would press the first one), a segmented choice, and choice cards.

import type { Icon } from "@phosphor-icons/react";
import type { ReactNode } from "react";
import { cn } from "../../lib/utils";

/** A titled group of controls; `id` names it for the controls' `aria-labelledby`. */
export function Group({
  id,
  title,
  hint,
  aside,
  children,
}: {
  id: string;
  title: string;
  hint?: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="space-y-3" aria-labelledby={id}>
      <div className="flex items-end justify-between gap-3">
        <div>
          <h3 id={id} className="text-sm font-medium">
            {title}
          </h3>
          {hint && <p className="text-xs text-muted">{hint}</p>}
        </div>
        {aside}
      </div>
      {children}
    </section>
  );
}

/** One of a few short options, side by side (WAI-ARIA radio group). */
export function Segmented<T extends string | number | null>({
  labelledBy,
  options,
  value,
  onChange,
}: {
  labelledBy: string;
  options: { value: T; label: string }[];
  value: T;
  onChange: (v: T) => void;
}) {
  return (
    <div role="radiogroup" aria-labelledby={labelledBy} className="flex w-full rounded-full border border-line bg-surface-2/60 p-1">
      {options.map((o) => (
        <button
          key={String(o.value)}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          onClick={() => onChange(o.value)}
          className={cn(
            "min-w-0 flex-1 rounded-full px-1 py-1.5 text-[13px] whitespace-nowrap transition sm:px-2 sm:text-sm focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
            value === o.value ? "bg-surface font-medium text-fg shadow-sm" : "text-muted hover:text-fg",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** One of a few options, each a card with an icon and a line of explanation. */
export function ChoiceCards<T extends string>({
  labelledBy,
  options,
  value,
  onChange,
}: {
  labelledBy: string;
  options: { value: T; label: string; hint: string; icon: Icon }[];
  value: T;
  onChange: (v: T) => void;
}) {
  return (
    <div role="radiogroup" aria-labelledby={labelledBy} className={cn("grid gap-2", options.length === 3 ? "sm:grid-cols-3" : "sm:grid-cols-2")}>
      {options.map(({ value: v, label, hint, icon: I }) => {
        const on = value === v;
        return (
          <button
            key={v}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => onChange(v)}
            className={cn(
              "flex items-start gap-3 rounded-xl border p-3 text-left transition focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
              on ? "border-accent bg-accent-soft/60 ring-1 ring-accent" : "border-line hover:border-muted/60 hover:bg-surface-2",
            )}
          >
            <span className={cn("grid size-8 shrink-0 place-items-center rounded-full", on ? "bg-accent text-accent-fg" : "bg-surface-2 text-muted")}>
              <I size={16} weight="duotone" />
            </span>
            <span className="min-w-0">
              <span className="block text-sm font-medium">{label}</span>
              <span className="block text-xs text-muted">{hint}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}
