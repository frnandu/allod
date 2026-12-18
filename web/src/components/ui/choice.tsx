import type { Icon } from "@phosphor-icons/react";
import { cn } from "../../lib/utils";

/** One choice in a list of options, as a large button. */
export function Choice({
  selected,
  onClick,
  icon: I,
  title,
  example,
  note,
  disabled,
}: {
  selected: boolean;
  onClick: () => void;
  icon?: Icon;
  title: string;
  example?: string;
  note: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "flex w-full items-start gap-3 rounded-lg border px-4 py-3 text-left text-sm transition-colors disabled:opacity-60",
        selected ? "border-accent bg-accent-soft/50" : "border-line hover:bg-surface-2",
      )}
    >
      {I && <I size={20} weight="duotone" className={cn("mt-0.5 shrink-0", selected ? "text-accent" : "text-muted")} />}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="font-medium">{title}</span>
        <span className="text-xs text-muted">{note}</span>
      </span>
      {example && <span className="shrink-0 font-mono text-base tabular-nums">{example}</span>}
    </button>
  );
}
