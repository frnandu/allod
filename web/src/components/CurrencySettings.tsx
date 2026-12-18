import { Check, CircleNotch, MagnifyingGlass, X } from "@phosphor-icons/react";
import { useId, useMemo, useState, type KeyboardEvent } from "react";
import useSWR, { useSWRConfig } from "swr";
import { currencyName, fetcher, saveSettings, type Settings } from "../lib/api";
import { currencyFlag, currencySymbol, formatCurrency, type FiatFormat } from "../lib/currency";
import { fiat, satAmount, setFiatFormat } from "../lib/format";
import { cn } from "../lib/utils";
import { useRate } from "./Amount";
import { Alert } from "./ui/alert";
import { Choice } from "./ui/choice";
import { Disclosure, Switch } from "./ui/extras";

const POPULAR = ["USD", "EUR", "GBP", "BRL", "ARS", "NGN", "INR", "JPY", "CHF"];
/** The amount the preview converts: big enough that every currency shows a real value. */
const SAMPLE_SAT = 100_000;

const FORMATS: { id: FiatFormat; title: string; done: string }[] = [
  { id: "symbol", title: "Symbol", done: "Fiat amounts now carry the currency's symbol." },
  { id: "code", title: "Code", done: "Fiat amounts now carry the currency's code." },
];

type Currencies = { currencies: string[] };

/** The currency's flag, or its sign when no single country's flag stands for it. */
function Flag({ code, className }: { code: string; className?: string }) {
  const flag = currencyFlag(code);
  const sign = currencySymbol(code);
  return (
    <span
      aria-hidden
      className={cn(
        "inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-surface-2 font-medium text-fg",
        flag ? "text-xl leading-none" : sign.length > 3 ? "text-[9px]" : sign.length > 1 ? "text-[11px]" : "text-base",
        className,
      )}
    >
      {flag ?? sign}
    </span>
  );
}

/**
 * Fiat value next to bitcoin amounts (SPEC §13): on or off, and which currency. The rate is
 * the average of every source the node asks, stated quietly at the bottom. Every choice
 * applies at once; there is nothing to save.
 */
export function CurrencySettings() {
  const current = useSWR<Settings>("/api/settings", fetcher);
  const { mutate } = useSWRConfig();
  const saved = current.data;
  const enabled = saved ? saved.fiat_currency !== "none" : true;
  // The currency to turn back on with: the last one shown in this session.
  const [lastCurrency, setLastCurrency] = useState("USD");
  if (saved && saved.fiat_currency !== "none" && saved.fiat_currency !== lastCurrency) setLastCurrency(saved.fiat_currency);
  const [pending, setPending] = useState<string | null>(null);
  const rate = useRate();
  const example = enabled && rate?.currency === saved?.fiat_currency ? fiat(21_000_000, rate) : null;
  const [status, setStatus] = useState<{ tone: "ok" | "danger"; text: string } | null>(null);

  async function apply(patch: { fiat_currency?: string; fiat_format?: FiatFormat }, busyKey: string, done: string) {
    setStatus(null);
    setPending(busyKey);
    try {
      const s = await saveSettings(patch);
      await mutate("/api/settings", s, { revalidate: false });
      if (patch.fiat_currency) await mutate((key) => typeof key === "string" && key.startsWith("/api/fiat/rate"));
      if (s.fiat_format) setFiatFormat(s.fiat_format);
      setStatus({ tone: "ok", text: done });
    } catch (e) {
      setStatus({ tone: "danger", text: e instanceof Error ? e.message : String(e) });
    } finally {
      setPending(null);
    }
  }

  if (current.error) return <Alert tone="danger" title="Could not load the display settings">{String(current.error.message ?? current.error)}</Alert>;
  if (!saved) return <p className="text-sm text-muted">Loading…</p>;

  const names = saved.fiat_sources.map((x) => x.name);
  const sourceList = names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}` : names.join("");

  return (
    <div className="space-y-6">
      <div className="flex items-start justify-between gap-4">
        <div className="space-y-0.5">
          <p className="text-sm font-medium">Show fiat value</p>
          <p className="text-xs text-muted">
            {example ? (
              <>
                Next to every amount, like {satAmount(21_000)} <span className="whitespace-nowrap">≈ {example}</span>.
              </>
            ) : enabled ? (
              "Next to every bitcoin amount."
            ) : (
              "Off: amounts are shown in bitcoin only, and no exchange rates are fetched."
            )}
          </p>
        </div>
        <div className="flex items-center gap-2">
          {pending === "toggle" && <CircleNotch size={16} className="animate-spin text-muted" aria-hidden />}
          <Switch
            checked={enabled}
            disabled={pending != null}
            label="Show fiat value"
            onChange={(on) =>
              void apply(
                on ? { fiat_currency: lastCurrency } : { fiat_currency: "none" },
                "toggle",
                on ? "Fiat value is shown again." : "Fiat value is hidden; no rates are fetched.",
              )
            }
          />
        </div>
      </div>

      {enabled && (
        <>
          <CurrentCurrency settings={saved} />

          <div className="space-y-2">
            <p className="text-sm font-medium">Written with</p>
            <div role="radiogroup" aria-label="Written with" className="grid gap-2 sm:grid-cols-2">
              {FORMATS.map((f) => (
                <Choice
                  key={f.id}
                  selected={saved.fiat_format === f.id}
                  disabled={pending != null}
                  onClick={() => {
                    if (saved.fiat_format !== f.id) void apply({ fiat_format: f.id }, "format", f.done);
                  }}
                  title={f.title}
                  note={f.id === "symbol" ? currencySymbol(saved.fiat_currency) : saved.fiat_currency}
                  example={formatCurrency(100, saved.fiat_currency, { format: f.id, maxDecimals: 0 })}
                />
              ))}
            </div>
          </div>

          <CurrencyPicker
            selected={saved.fiat_currency}
            pending={pending?.startsWith("currency:") ? pending.slice(9) : null}
            disabled={pending != null}
            onPick={(c) =>
              void apply(
                { fiat_currency: c },
                `currency:${c}`,
                `Amounts now show their value in ${currencyName(c)}.`,
              )
            }
          />

          <div className="space-y-1 text-xs text-muted">
            <p>
              Rates are the average of {sourceList}. Your node fetches them; your browser never contacts these
              services, but they see your node&apos;s IP address.
            </p>
            {rate?.currency === saved.fiat_currency && !!rate.sources?.length && (
              <Disclosure label="Each source's price">
                <p>Price of {satAmount(100_000_000)}:</p>
                <ul className="space-y-0.5" aria-label="Each source's price">
                  {rate.sources.map((src) => (
                    <li key={src.id} className="flex max-w-xs justify-between gap-4">
                      <span>{src.name}</span>
                      <span className="font-mono tabular-nums">{fiat(1e11, { currency: rate.currency, btc_price: src.price })}</span>
                    </li>
                  ))}
                  <li className="flex max-w-xs justify-between gap-4 border-t border-line pt-0.5 font-medium text-fg">
                    <span>Average</span>
                    <span className="font-mono tabular-nums">{fiat(1e11, rate)}</span>
                  </li>
                </ul>
              </Disclosure>
            )}
          </div>
        </>
      )}

      <div aria-live="polite">
        {status?.tone === "ok" && (
          <p className="flex items-center gap-1.5 text-sm text-ok">
            <Check size={16} weight="bold" aria-hidden /> {status.text}
          </p>
        )}
        {status?.tone === "danger" && <Alert tone="danger" title="Could not change it">{status.text}</Alert>}
      </div>
    </div>
  );
}

/** The saved currency with a live conversion, so the choice is visible at a glance. */
function CurrentCurrency({ settings }: { settings: Settings }) {
  const rate = useRate();
  const live = rate?.currency === settings.fiat_currency ? fiat(SAMPLE_SAT * 1000, rate) : null;
  return (
    <div className="flex items-center gap-3 rounded-xl border border-line bg-surface-2/60 p-3" aria-label="Current currency">
      <Flag code={settings.fiat_currency} className="h-11 w-11 bg-accent-soft text-accent" />
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">
          {currencyName(settings.fiat_currency)} ({settings.fiat_currency})
        </p>
        <p className="truncate text-xs text-muted">
          {rate?.sources?.length ? `Average of ${rate.sources.length} source${rate.sources.length === 1 ? "" : "s"}` : "Average rate"}
        </p>
      </div>
      <div className="shrink-0 text-right">
        <p className="font-mono text-sm tabular-nums">{satAmount(SAMPLE_SAT)}</p>
        <p className="text-xs text-muted">{live ? `≈ ${live}` : "≈ …"}</p>
      </div>
    </div>
  );
}

/** A searchable list of every currency a rate source offers (WAI-ARIA combobox + listbox, arrow keys to move). */
function CurrencyPicker({
  selected,
  pending,
  disabled,
  onPick,
}: {
  selected: string | null;
  pending: string | null;
  disabled: boolean;
  onPick: (code: string) => void;
}) {
  const list = useSWR<Currencies>("/api/fiat/currencies", fetcher);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const id = useId();

  const groups = useMemo(() => {
    const all = list.data?.currencies ?? [];
    const q = query.trim().toLowerCase();
    if (q) {
      // An exact code first ("eur"), then codes, then names that contain the query.
      const rank = (c: string) => (c.toLowerCase() === q ? 0 : c.toLowerCase().startsWith(q) ? 1 : 2);
      const hits = all
        .filter((c) => c.toLowerCase().includes(q) || currencyName(c).toLowerCase().includes(q) || currencySymbol(c).toLowerCase() === q)
        .sort((a, b) => rank(a) - rank(b) || currencyName(a).localeCompare(currencyName(b)));
      return [{ label: "Results", items: hits }];
    }
    // The chosen currency stays on top, so it is in view without scrolling.
    const chosen = selected && all.includes(selected) ? [selected] : [];
    const popular = POPULAR.filter((c) => all.includes(c) && c !== selected);
    const rest = all
      .filter((c) => !POPULAR.includes(c) && c !== selected)
      .sort((a, b) => currencyName(a).localeCompare(currencyName(b)));
    return [
      { label: "Selected", items: chosen },
      { label: "Popular", items: popular },
      { label: "All currencies", items: rest },
    ].filter((g) => g.items.length > 0);
  }, [list.data, query, selected]);
  const flat = groups.flatMap((g) => g.items);
  const activeIndex = Math.min(active, Math.max(flat.length - 1, 0));
  const optionId = (c: string) => `${id}-${c}`;

  function move(to: number) {
    const next = Math.max(0, Math.min(flat.length - 1, to));
    setActive(next);
    const el = flat[next] ? document.getElementById(optionId(flat[next])) : null;
    el?.scrollIntoView?.({ block: "nearest" });
  }

  function onKey(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === "ArrowDown") move(activeIndex + 1);
    else if (e.key === "ArrowUp") move(activeIndex - 1);
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(flat.length - 1);
    else if (e.key === "Enter" && flat[activeIndex] && !disabled) onPick(flat[activeIndex]);
    else if (e.key === "Escape") setQuery("");
    else return;
    e.preventDefault();
  }

  return (
    <section className="space-y-2" aria-label="Currency">
      <div className="flex items-baseline justify-between gap-2">
        <label htmlFor={`${id}-search`} className="text-sm font-medium">
          Currency
        </label>
        {list.data && <span className="text-xs text-muted">{list.data.currencies.length} currencies</span>}
      </div>
      <div className="overflow-hidden rounded-xl border border-line focus-within:border-accent focus-within:ring-2 focus-within:ring-accent/25">
        <div className="relative border-b border-line">
          <MagnifyingGlass size={16} className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-muted" aria-hidden />
          <input
            id={`${id}-search`}
            role="combobox"
            aria-expanded
            aria-controls={`${id}-list`}
            aria-activedescendant={flat[activeIndex] ? optionId(flat[activeIndex]) : undefined}
            aria-autocomplete="list"
            autoComplete="off"
            spellCheck={false}
            placeholder="Search by name, code or sign — e.g. peso, NGN, €"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActive(0);
            }}
            onKeyDown={onKey}
            className="h-11 w-full bg-transparent pr-9 pl-9 text-sm text-fg placeholder:text-muted focus:outline-none"
          />
          {query && (
            <button
              type="button"
              aria-label="Clear search"
              onClick={() => setQuery("")}
              className="absolute top-1/2 right-2 -translate-y-1/2 rounded-full p-1 text-muted hover:bg-surface-2 hover:text-fg"
            >
              <X size={14} />
            </button>
          )}
        </div>
        <div id={`${id}-list`} role="listbox" aria-label="Currencies" className="max-h-72 overflow-y-auto overscroll-contain py-1">
          {list.error && <p className="px-4 py-6 text-center text-sm text-danger">Could not load currencies: no rate source answered.</p>}
          {!list.data && !list.error &&
            Array.from({ length: 5 }, (_, i) => (
              <div key={i} className="flex items-center gap-3 px-3 py-2" aria-hidden>
                <span className="h-9 w-9 animate-pulse rounded-full bg-surface-2" />
                <span className="h-3 w-40 animate-pulse rounded bg-surface-2" />
              </div>
            ))}
          {groups.map((g) => (
            <div key={g.label} role="group" aria-label={g.label}>
              <p className="sticky top-0 z-10 bg-surface/95 px-3 pt-2 pb-1 text-[11px] font-medium tracking-wide text-muted uppercase backdrop-blur" aria-hidden>
                {g.label}
              </p>
              {g.items.map((c) => {
                const index = flat.indexOf(c);
                const isSelected = c === selected;
                return (
                  <div
                    key={c}
                    id={optionId(c)}
                    role="option"
                    aria-selected={isSelected}
                    aria-disabled={disabled}
                    onMouseMove={() => index !== activeIndex && setActive(index)}
                    onClick={() => !disabled && !isSelected && onPick(c)}
                    className={cn(
                      "mx-1 flex cursor-pointer items-center gap-3 rounded-lg px-2 py-1.5 text-sm",
                      index === activeIndex && "bg-surface-2",
                      isSelected && "font-medium",
                      disabled && "cursor-wait",
                    )}
                  >
                    <Flag code={c} className={cn(isSelected && "bg-accent-soft text-accent")} />
                    <span className="min-w-0 flex-1 truncate">
                      {c} · {currencyName(c)} - {currencySymbol(c)}
                    </span>
                    <span className="flex w-5 justify-center text-accent" aria-hidden>
                      {pending === c ? <CircleNotch size={16} className="animate-spin" /> : isSelected ? <Check size={16} weight="bold" /> : null}
                    </span>
                  </div>
                );
              })}
            </div>
          ))}
          {list.data && flat.length === 0 && (
            <p className="px-4 py-6 text-center text-sm text-muted">
              No currency matches “{query.trim()}”.
            </p>
          )}
        </div>
      </div>
    </section>
  );
}
