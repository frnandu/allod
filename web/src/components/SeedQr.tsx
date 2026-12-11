import { EyeSlash, GridFour, QrCode, WarningOctagon } from "@phosphor-icons/react";
import { useEffect, useMemo, useState, type PointerEvent, type ReactNode } from "react";
import useSWR from "swr";
import { fetcher, type InfoResponse } from "../lib/api";
import { masterFingerprint, onchainWallet, seedQr, seedQrWords, type SeedQr, type SeedQrFormat } from "../lib/seedqr";
import { cn } from "../lib/utils";
import { Button } from "./ui/button";
import { Tabs } from "./ui/extras";

/**
 * Dark modules: near-black on white. The code itself stays plain, square and one colour:
 * quirc, the decoder in Krux, Jade and Goldfish, misreads rounded finder patterns and
 * dot-shaped modules, and even coloured finders fail at some sizes. The style lives in
 * the frame around it.
 */
const INK = "#0b0e11";
/** Quiet zone around the code, in modules (the QR standard's 4). */
const QUIET = 4;

/**
 * The recovery phrase as a SeedQR, for signing devices that scan it (SeedSigner, Krux,
 * Jade, Passport…). Closed until asked for, separately from the words, and closed again
 * when the page is hidden (another tab, another app): a code on screen is easier to
 * capture by accident than words. Renders nothing for a phrase SeedQR cannot carry.
 */
export function SeedQrPanel({ phrase }: { phrase: string }) {
  const supported = useMemo(() => seedQrWords(phrase) !== null, [phrase]);
  const [open, setOpen] = useState(false);
  const [format, setFormat] = useState<SeedQrFormat>("standard");
  const [view, setView] = useState<"qr" | "grid">("qr");

  useEffect(() => {
    if (!open) return;
    const hide = () => {
      if (document.visibilityState === "hidden") setOpen(false);
    };
    const leave = () => setOpen(false);
    document.addEventListener("visibilitychange", hide);
    window.addEventListener("pagehide", leave);
    return () => {
      document.removeEventListener("visibilitychange", hide);
      window.removeEventListener("pagehide", leave);
    };
  }, [open]);

  if (!supported) return null;

  return (
    <section
      aria-label="SeedQR"
      className="relative isolate overflow-hidden rounded-2xl border border-line bg-surface-2/50 p-4 sm:p-5"
    >
      <div aria-hidden className="pointer-events-none absolute -top-16 -right-16 -z-10 size-48 rounded-full bg-accent/15 blur-3xl" />
      {open ? (
        <SeedQrOpen
          phrase={phrase}
          format={format}
          onFormat={setFormat}
          view={view}
          onView={setView}
          onClose={() => setOpen(false)}
        />
      ) : (
        <div className="flex flex-wrap items-center gap-4">
          <div className="relative flex size-14 shrink-0 items-center justify-center rounded-xl bg-gradient-to-br from-accent to-accent/60 text-accent-fg shadow-[0_8px_24px_-8px_var(--v-accent)]">
            <QrCode size={28} weight="duotone" />
          </div>
          <div className="min-w-0 flex-1 basis-48">
            <p className="font-display font-semibold tracking-tight">SeedQR</p>
            <p className="text-sm text-muted">Scan the phrase into SeedSigner, Krux, Jade, Passport or another signing device.</p>
          </div>
          <Button variant="secondary" size="sm" onClick={() => setOpen(true)}>
            <QrCode size={16} /> Show as QR
          </Button>
        </div>
      )}
    </section>
  );
}

function SeedQrOpen({
  phrase,
  format,
  onFormat,
  view,
  onView,
  onClose,
}: {
  phrase: string;
  format: SeedQrFormat;
  onFormat: (f: SeedQrFormat) => void;
  view: "qr" | "grid";
  onView: (v: "qr" | "grid") => void;
  onClose: () => void;
}) {
  const qr = useMemo(() => seedQr(phrase, format), [phrase, format]);
  const { data: info } = useSWR<InfoResponse>("/api/info", fetcher, { revalidateOnFocus: false });
  if (!qr) return null;
  const name = format === "standard" ? "Standard SeedQR" : "CompactSeedQR";
  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between gap-3">
        <div>
          <p className="font-display font-semibold tracking-tight">SeedQR</p>
          <p className="font-mono text-[11px] tracking-wide text-muted uppercase">
            {name} · {qr.size}×{qr.size} · {qr.words} words
          </p>
        </div>
        <Button variant="ghost" size="sm" onClick={onClose}>
          <EyeSlash size={16} /> Hide
        </Button>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2">
        <Tabs
          tabs={[
            { id: "standard", label: "Standard" },
            { id: "compact", label: "Compact" },
          ]}
          value={format}
          onChange={onFormat}
        />
        <div className="inline-flex gap-1 rounded-full border border-line bg-surface p-1" role="group" aria-label="Display">
          <ViewButton active={view === "qr"} onClick={() => onView("qr")} label="QR code">
            <QrCode size={16} />
          </ViewButton>
          <ViewButton active={view === "grid"} onClick={() => onView("grid")} label="Grid to copy by hand">
            <GridFour size={16} />
          </ViewButton>
        </div>
      </div>

      {view === "qr" ? <SeedQrCode key={format} qr={qr} /> : <SeedQrGrid qr={qr} />}

      <p className="text-center text-xs text-muted">
        {view === "grid"
          ? `Fill the dark squares on a ${qr.size}×${qr.size} SeedQR card, then scan the card to check it.`
          : format === "standard"
            ? "Read by most devices that support SeedQR."
            : "The raw entropy: a smaller code, quicker to copy by hand. Use Standard if your device does not read it."}
      </p>

      {info?.network && <WalletFacts phrase={phrase} network={info.network} />}

      <div role="alert" className="flex gap-3 rounded-xl border border-danger/40 bg-danger/10 p-3 text-sm">
        <WarningOctagon size={18} weight="duotone" className="mt-0.5 shrink-0 text-danger" />
        <div className="space-y-1">
          <p className="font-medium">Anyone who scans this code can take your funds</p>
          <p className="text-muted">
            It holds the whole recovery phrase, your Lightning keys included. Keep it away from screenshots, cameras and
            screen shares. It hides when you leave this page or switch tabs.
          </p>
        </div>
      </div>
    </div>
  );
}

/**
 * What a wallet app or signing device needs, besides the phrase, to find the on-chain
 * coins, and the fingerprint a device shows once it holds the seed. Shown with the code,
 * since the code is what goes into such a device.
 */
function WalletFacts({ phrase, network }: { phrase: string; network: string }) {
  const { path, prefix } = onchainWallet(network);
  const [fingerprint, setFingerprint] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void masterFingerprint(phrase).then((f) => live && setFingerprint(f));
    return () => {
      live = false;
    };
  }, [phrase]);
  const facts: [string, ReactNode][] = [
    ["Master fingerprint", <span className="font-mono">{fingerprint ?? "…"}</span>],
    ["Script type", <>Native SegWit · BIP84 · <span className="font-mono">{prefix}…</span></>],
    ["Derivation path", <span className="font-mono text-accent">{path}</span>],
    ["Passphrase", "None"],
  ];
  return (
    <div className="space-y-2">
      <p className="text-[11px] font-medium tracking-wide text-muted uppercase">On-chain wallet</p>
      <dl className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface/70 text-sm">
        {facts.map(([k, v]) => (
          <div key={k} className="flex items-center justify-between gap-4 px-3 py-2">
            <dt className="text-muted">{k}</dt>
            <dd className="text-right">{v}</dd>
          </div>
        ))}
      </dl>
      <p className="text-xs text-muted">
        After scanning, your device should show this fingerprint. A single-sig wallet with these settings finds the
        node&apos;s on-chain coins. Funds in channels are not there: they need the Lightning node.
      </p>
    </div>
  );
}

function ViewButton({ active, onClick, label, children }: { active: boolean; onClick: () => void; label: string; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={active}
      title={label}
      onClick={onClick}
      className={cn(
        "flex size-8 items-center justify-center rounded-full transition",
        active ? "bg-accent text-accent-fg" : "text-muted hover:text-fg",
      )}
    >
      {children}
    </button>
  );
}

/** The code itself: square modules on a white tile, inside a scanner frame. */
function SeedQrCode({ qr }: { qr: SeedQr }) {
  const { size, modules } = qr;
  const span = size + QUIET * 2;
  return (
    <div className="seedqr-stage relative mx-auto w-full max-w-[18rem] p-3">
      {(["top-0 left-0 border-t-2 border-l-2 rounded-tl-xl", "top-0 right-0 border-t-2 border-r-2 rounded-tr-xl", "bottom-0 left-0 border-b-2 border-l-2 rounded-bl-xl", "bottom-0 right-0 border-r-2 border-b-2 rounded-br-xl"] as const).map((c) => (
        <span key={c} aria-hidden className={cn("absolute size-7 border-accent", c)} />
      ))}
      <div className="relative overflow-hidden rounded-xl bg-white shadow-[0_20px_60px_-20px_var(--v-accent)]">
        {/* crispEdges: no anti-aliased seams between neighbouring modules. */}
        <svg
          viewBox={`${-QUIET} ${-QUIET} ${span} ${span}`}
          role="img"
          aria-label={`SeedQR, ${size} by ${size}`}
          shapeRendering="crispEdges"
          className="block w-full"
        >
          {modules.map((row, y) =>
            row.map((dark, x) =>
              dark ? (
                <rect
                  key={`${x}.${y}`}
                  className="seedqr-module"
                  style={{ animationDelay: `${(x + y) * 9}ms` }}
                  x={x}
                  y={y}
                  width={1}
                  height={1}
                  fill={INK}
                />
              ) : null,
            ),
          )}
        </svg>
        <span aria-hidden className="seedqr-scan pointer-events-none absolute inset-x-0 top-0 h-10" />
      </div>
    </div>
  );
}

/**
 * The code as a numbered grid with every module square, to copy onto a SeedQR card.
 * Pointing at a cell lights up its row and column.
 */
function SeedQrGrid({ qr }: { qr: SeedQr }) {
  const { size, modules } = qr;
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const G = 1.6; // label gutter, in modules
  const total = size + G;

  function point(e: PointerEvent<SVGSVGElement>) {
    const r = e.currentTarget.getBoundingClientRect();
    const x = Math.floor(((e.clientX - r.left) / r.width) * total - G);
    const y = Math.floor(((e.clientY - r.top) / r.height) * total - G);
    setAt(x >= 0 && y >= 0 && x < size && y < size ? { x, y } : null);
  }

  const lines = [];
  for (let i = 0; i <= size; i++) {
    const major = i % 5 === 0 || i === size;
    const w = major ? 0.07 : 0.025;
    const c = major ? "#5c6670" : "#c4cad0";
    lines.push(<line key={`v${i}`} x1={i} y1={0} x2={i} y2={size} stroke={c} strokeWidth={w} />);
    lines.push(<line key={`h${i}`} x1={0} y1={i} x2={size} y2={i} stroke={c} strokeWidth={w} />);
  }

  return (
    <div className="space-y-2">
      <div className="mx-auto w-full max-w-md rounded-xl bg-white p-2 shadow-[0_20px_60px_-24px_var(--v-accent)] sm:p-3">
        <svg
          viewBox={`${-G} ${-G} ${total} ${total}`}
          role="img"
          aria-label={`SeedQR grid, ${size} by ${size}`}
          className="block w-full touch-none select-none"
          onPointerMove={point}
          onPointerDown={point}
          onPointerLeave={() => setAt(null)}
        >
          {modules.map((row, y) => row.map((dark, x) => (dark ? <rect key={`${x}.${y}`} x={x} y={y} width={1} height={1} fill={INK} /> : null)))}
          {at && (
            <g fill="#14b8a6" opacity={0.3}>
              <rect x={0} y={at.y} width={size} height={1} />
              <rect x={at.x} y={0} width={1} height={size} />
            </g>
          )}
          {lines}
          {Array.from({ length: size }, (_, i) => (
            <g key={i} fontSize={0.62} fontFamily="IBM Plex Mono, monospace" textAnchor="middle" dominantBaseline="central">
              <text x={i + 0.5} y={-G / 2} fill={at?.x === i ? "#007b76" : "#5c6670"} fontWeight={at?.x === i ? 600 : 400}>
                {i + 1}
              </text>
              <text x={-G / 2} y={i + 0.5} fill={at?.y === i ? "#007b76" : "#5c6670"} fontWeight={at?.y === i ? 600 : 400}>
                {i + 1}
              </text>
            </g>
          ))}
        </svg>
      </div>
      <p className="h-4 text-center font-mono text-[11px] text-muted" aria-live="off">
        {at ? `row ${at.y + 1} · column ${at.x + 1}` : ""}
      </p>
    </div>
  );
}
