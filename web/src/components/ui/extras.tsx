import { CaretRight, Check, Copy, X } from "@phosphor-icons/react";
import { QRCodeSVG } from "qrcode.react";
import { useEffect, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { copyText } from "../../lib/clipboard";
import { cn } from "../../lib/utils";
import { Tip } from "./tip";
import { Button } from "./button";

/** A link to another site, opened in a new tab. */
export function ExternalLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      className="font-medium text-accent underline decoration-accent/40 underline-offset-2 hover:decoration-accent"
    >
      {children}
    </a>
  );
}

/** `compact`: an icon only, `label` as its name, for copying next to small print. */
export function CopyButton({ value, label = "Copy", compact }: { value: string; label?: string; compact?: boolean }) {
  const [state, setState] = useState<"idle" | "done" | "failed">("idle");
  if (compact)
    return (
      <button
        type="button"
        aria-label={state === "done" ? "Copied" : label}
        title={state === "failed" ? "Could not copy" : label}
        onClick={async () => {
          setState((await copyText(value)) ? "done" : "failed");
          setTimeout(() => setState("idle"), 1500);
        }}
        className="inline-flex h-6 w-6 items-center justify-center rounded-md text-muted hover:bg-surface hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
      >
        {state === "done" ? <Check size={14} className="text-ok" /> : <Copy size={14} />}
      </button>
    );
  return (
    <Button
      size="sm"
      variant="secondary"
      onClick={async () => {
        setState((await copyText(value)) ? "done" : "failed");
        setTimeout(() => setState("idle"), 1500);
      }}
    >
      {state === "done" ? <Check size={16} /> : <Copy size={16} />}{" "}
      {state === "done" ? "Copied" : state === "failed" ? "Could not copy" : label}
    </Button>
  );
}

export function QrBlock({ value, caption }: { value: string; caption?: string }) {
  // A long value (a wallet connection link is ~300 characters) makes a dense code: drawn at
  // 220 px its modules are under 4 px and phone cameras fail to read it from a screen.
  const size = value.length > 200 ? 300 : 220;
  return (
    <div className="flex flex-col items-center gap-3">
      <QRCodeSVG
        value={value.toUpperCase().startsWith("LN") ? value.toUpperCase() : value}
        size={size}
        className="h-auto w-full rounded-xl bg-white p-3"
        style={{ maxWidth: size }}
      />
      {caption && <p className="text-xs text-muted">{caption}</p>}
      <p className="max-w-full break-all rounded-lg bg-surface-2 p-2 font-mono text-[11px] text-muted">{value}</p>
      <CopyButton value={value} />
    </div>
  );
}

export function Tabs<T extends string>({
  tabs,
  value,
  onChange,
}: {
  /** `muted`: shown greyed out, but still selectable (to explain why). */
  tabs: { id: T; label: string; muted?: boolean }[];
  value: T;
  onChange: (t: T) => void;
}) {
  return (
    <div className="inline-flex flex-wrap gap-1 rounded-full border border-line bg-surface p-1" role="tablist">
      {tabs.map((t) => (
        <button
          key={t.id}
          role="tab"
          aria-selected={value === t.id}
          onClick={() => onChange(t.id)}
          className={cn(
            "rounded-full px-4 py-1.5 text-sm transition",
            value === t.id
              ? t.muted
                ? "bg-surface-2 text-muted"
                : "bg-accent text-accent-fg"
              : t.muted
                ? "text-muted/50 hover:text-muted"
                : "text-muted hover:text-fg",
          )}
        >
          {t.label}
        </button>
      ))}
    </div>
  );
}

export function Modal({
  open,
  onClose,
  title,
  children,
  wide,
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  /** A wider dialog, for lists of options. */
  wide?: boolean;
}) {
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);
  if (!open) return null;
  // On document.body: an ancestor with a backdrop filter (the sticky header) would otherwise
  // be the box `fixed` is placed in, and the dialog would sit in the header, off screen.
  return createPortal(
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/40 p-0 sm:items-center sm:p-4"
      onClick={(e) => {
        // React passes clicks on to where the dialog was opened from (a card's header).
        e.stopPropagation();
        onClose();
      }}
    >
      <div
        role="dialog"
        aria-label={title}
        className={cn(
          "max-h-[90vh] w-full overflow-y-auto rounded-t-2xl border border-line bg-surface p-6 sm:rounded-2xl",
          wide ? "max-w-3xl" : "max-w-lg",
        )}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="mb-4 flex items-center justify-between">
          <h2 className="text-lg font-semibold">{title}</h2>
          <button onClick={onClose} aria-label="Close" className="rounded-full p-1 text-muted hover:bg-surface-2">
            <X size={18} />
          </button>
        </div>
        {children}
      </div>
    </div>,
    document.body,
  );
}

export function Field({ label, hint, tip, children }: { label: string; hint?: string; tip?: ReactNode; children: ReactNode }) {
  return (
    <label className="block space-y-1">
      <span className="flex items-center gap-1 text-sm font-medium">
        {label}
        {tip && <Tip label={`About: ${label}`}>{tip}</Tip>}
      </span>
      {children}
      {hint && <span className="block text-xs text-muted">{hint}</span>}
    </label>
  );
}

export function Empty({ children }: { children: ReactNode }) {
  return <p className="rounded-[var(--radius-card)] border border-dashed border-line p-6 text-center text-sm text-muted">{children}</p>;
}

/** Extra detail, closed until asked for (native `<details>`: keyboard and screen readers for free). */
export function Disclosure({ label = "Details", children, className }: { label?: string; children: ReactNode; className?: string }) {
  return (
    <details className={cn("group text-sm", className)}>
      <summary className="inline-flex cursor-pointer list-none items-center gap-1 text-xs font-medium text-accent select-none [&::-webkit-details-marker]:hidden">
        <CaretRight size={12} weight="bold" className="transition group-open:rotate-90" />
        {label}
      </summary>
      <div className="mt-3 space-y-2">{children}</div>
    </details>
  );
}

/** An on/off switch (WAI-ARIA `switch`). */
export function Switch({ checked, onChange, disabled, label, small }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label: string; small?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "relative inline-flex shrink-0 items-center rounded-full transition focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
        small ? "h-4 w-7" : "h-6 w-11",
        checked ? "bg-accent" : "bg-line",
        disabled && "cursor-not-allowed opacity-50",
      )}
    >
      <span
        className={cn(
          "inline-block rounded-full bg-white shadow transition",
          small ? "h-3 w-3" : "h-5 w-5",
          checked ? (small ? "translate-x-3.5" : "translate-x-5") : "translate-x-0.5",
        )}
      />
    </button>
  );
}
