import { Info } from "@phosphor-icons/react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { cn } from "../../lib/utils";

const WIDTH = 288;
const GAP = 6;

/**
 * Extra information kept off the page: a small ⓘ (or the given trigger) that shows it on
 * hover, keyboard focus or tap, and closes on Escape or a tap elsewhere. The text stays in
 * the page (hidden) as the trigger's description, so screen readers get it without opening.
 */
export function Tip({
  children,
  label = "More information",
  trigger,
  className,
}: {
  children: ReactNode;
  /** The trigger's accessible name. */
  label?: string;
  /** What to hover or tap; an ⓘ when left out. */
  trigger?: ReactNode;
  className?: string;
}) {
  const id = useId();
  // A span, not a <button>: inside a form field's <label> a button would take the label
  // from the input.
  const btn = useRef<HTMLSpanElement>(null);
  const box = useRef<HTMLSpanElement>(null);
  const [hover, setHover] = useState(false);
  const [focus, setFocus] = useState(false);
  const [pinned, setPinned] = useState(false);
  const open = hover || focus || pinned;
  const toggle = () => {
    if (pinned) {
      setPinned(false);
      setFocus(false);
      setHover(false);
      btn.current?.blur();
    } else setPinned(true);
  };
  const [pos, setPos] = useState<{ top: number; left: number; width: number } | null>(null);

  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const b = btn.current;
      if (!b) return;
      const r = b.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const width = Math.min(WIDTH, vw - 16);
      const left = Math.max(8, Math.min(r.left + r.width / 2 - width / 2, vw - width - 8));
      const height = box.current?.offsetHeight ?? 0;
      // Below the trigger, unless that runs off the screen and there is room above.
      const below = r.bottom + GAP;
      const top = below + height > vh - 8 && r.top - GAP - height > 8 ? r.top - GAP - height : below;
      setPos({ top, left, width });
    };
    place();
    // Once more after the box has its height at this width.
    const frame = requestAnimationFrame(place);
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setPinned(false);
      setHover(false);
      setFocus(false);
    };
    const away = (e: Event) => {
      if (btn.current?.contains(e.target as Node) || box.current?.contains(e.target as Node)) return;
      setPinned(false);
      setHover(false);
    };
    document.addEventListener("keydown", esc);
    document.addEventListener("pointerdown", away);
    return () => {
      document.removeEventListener("keydown", esc);
      document.removeEventListener("pointerdown", away);
    };
  }, [open]);

  return (
    <>
      <span
        ref={btn}
        role="button"
        tabIndex={0}
        aria-label={label}
        aria-describedby={id}
        aria-expanded={open}
        onMouseEnter={() => setHover(true)}
        onMouseLeave={() => setHover(false)}
        onFocus={() => setFocus(true)}
        onBlur={() => setFocus(false)}
        onClick={(e) => {
          e.preventDefault();
          e.stopPropagation();
          toggle();
        }}
        onKeyDown={(e) => {
          if (e.key !== "Enter" && e.key !== " ") return;
          e.preventDefault();
          toggle();
        }}
        className={cn(
          "inline-flex shrink-0 cursor-help items-center rounded align-middle text-muted hover:text-fg focus-visible:outline-2 focus-visible:outline-accent",
          className,
        )}
      >
        {trigger ?? <Info size={14} aria-hidden />}
      </span>
      <span
        ref={box}
        id={id}
        role="tooltip"
        hidden={!open}
        style={pos ? { top: pos.top, left: pos.left, width: pos.width } : undefined}
        className="fixed z-[60] block rounded-lg border border-line bg-surface px-3 py-2 text-left text-xs font-normal leading-relaxed text-fg shadow-lg"
      >
        {children}
      </span>
    </>
  );
}
