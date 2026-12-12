import { CheckCircle, DeviceMobile, DownloadSimple, Storefront } from "@phosphor-icons/react";
import { QRCodeSVG } from "qrcode.react";
import { useState, useSyncExternalStore, type ReactNode } from "react";
import { Link } from "react-router";
import useSWR from "swr";
import { fetcher, type MobileApp } from "../lib/api";
import { AppPhones } from "./AppPhones";
import { cn } from "../lib/utils";
import { CopyButton, Disclosure, ExternalLink, Modal, Switch } from "./ui/extras";

/** Whether the owner took the phone icon out of the top bar; kept per browser. */
const HIDE_KEY = "allod.mobile-app.hidden";
const hideListeners = new Set<() => void>();

function topBarHidden(): boolean {
  try {
    return localStorage.getItem(HIDE_KEY) === "1";
  } catch {
    return false;
  }
}

function setTopBarHidden(hidden: boolean) {
  try {
    if (hidden) localStorage.setItem(HIDE_KEY, "1");
    else localStorage.removeItem(HIDE_KEY);
  } catch {
    // Private mode: nothing to remember.
  }
  hideListeners.forEach((l) => l());
}

function useTopBarHidden(): boolean {
  return useSyncExternalStore(
    (l) => {
      hideListeners.add(l);
      return () => hideListeners.delete(l);
    },
    topBarHidden,
  );
}

function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/**
 * The Android app's button (header, Connections page) and its dialog: Zapstore and the
 * newest signed APK, which the node reads from Nostr only once the dialog opens.
 */
export function MobileAppButton({ variant = "icon", className }: { variant?: "icon" | "outline"; className?: string }) {
  const [open, setOpen] = useState(false);
  const hidden = useTopBarHidden();
  // Hidden from the top bar: still mounted while its dialog is open, so hiding closes nothing.
  if (variant === "icon" && hidden && !open) return null;
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className={cn(
          "grid place-items-center rounded-full text-muted hover:bg-surface-2 hover:text-fg",
          variant === "icon" ? "p-2" : "size-10 border border-line bg-surface",
          className,
        )}
        title="Allod for Android"
        aria-label={variant === "icon" ? "Allod for Android" : "Get the Android app"}
      >
        <DeviceMobile size={variant === "icon" ? 20 : 18} weight="duotone" />
      </button>
      <MobileAppDialog open={open} onClose={() => setOpen(false)} />
    </>
  );
}

export function MobileAppDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { data, error } = useSWR<MobileApp>(open ? "/api/mobile-app" : null, fetcher, { revalidateOnFocus: false });
  const apk = data?.apk;
  const zapstore = data?.zapstore_url ?? ZAPSTORE_URL;
  return (
    <Modal open={open} onClose={onClose} title="Allod for Android" wide>
      <div className="relative overflow-hidden rounded-2xl bg-[radial-gradient(120%_90%_at_85%_10%,#0a8f87_0%,#00605c_45%,#00302e_100%)] text-white">
        <div className="pointer-events-none absolute -top-24 right-10 size-64 rounded-full bg-[#FF9C0A]/25 blur-3xl" />
        <div className="relative grid items-center gap-2 p-6 sm:grid-cols-[1fr_auto] sm:gap-6 sm:p-8">
          <div className="order-2 space-y-5 sm:order-1">
            <div className="space-y-2">
              <p className="text-xs font-medium tracking-wide text-[#FFC266] uppercase">Free and open source</p>
              <h3 className="text-2xl leading-tight font-semibold sm:text-3xl">Your node, in your pocket</h3>
              <p className="text-sm text-white/75">
                Pay and get paid from your phone with this node's funds. The app holds nothing itself: it spends within the
                budget you give it.
              </p>
            </div>
            <ul className="space-y-2 text-sm">
              {FEATURES.map((f) => (
                <li key={f} className="flex items-start gap-2">
                  <CheckCircle size={18} weight="fill" className="mt-px shrink-0 text-[#FFC266]" />
                  <span className="text-white/90">{f}</span>
                </li>
              ))}
            </ul>
            <div className="flex flex-wrap items-center gap-3 pt-1">
              <a
                href={zapstore}
                target="_blank"
                rel="noreferrer"
                className="inline-flex h-11 items-center gap-2 rounded-full bg-white px-5 text-sm font-semibold text-[#00403d] shadow-lg shadow-black/20 transition hover:bg-white/90"
              >
                <Storefront size={18} weight="duotone" /> Open in Zapstore
              </a>
              {apk ? (
                <a
                  href={apk.url}
                  download={apk.filename}
                  className="inline-flex h-11 items-center gap-2 rounded-full border border-white/30 px-5 text-sm font-medium text-white transition hover:bg-white/10"
                >
                  <DownloadSimple size={18} /> Download APK
                  {apk.size != null && <span className="text-white/60">{megabytes(apk.size)}</span>}
                </a>
              ) : data || error ? (
                <a
                  href={data?.website_url ?? WEBSITE_URL}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-11 items-center gap-2 rounded-full border border-white/30 px-5 text-sm font-medium text-white transition hover:bg-white/10"
                >
                  <DownloadSimple size={18} /> APK on allod.me
                </a>
              ) : (
                <span className="text-sm text-white/60">Looking up the newest APK…</span>
              )}
            </div>
            <p className="text-xs text-white/60">
              {apk ? `Version ${apk.version}, signed by the Allod release key. ` : ""}Android 8 or newer, no Google services needed.
            </p>
          </div>
          <AppPhones className="order-1 mx-auto text-[6.5px] sm:order-2 sm:text-[8.5px]" />
        </div>
      </div>

      <div className="mt-5 space-y-4">
        <p className="text-sm text-muted">
          Once installed, make a link in{" "}
          <Link to="/connections/new" onClick={onClose} className="font-medium text-accent underline decoration-accent/40 underline-offset-2">
            Connections → New connection
          </Link>{" "}
          and scan it with the app.
        </p>
        <Disclosure label="QR codes, to install from another screen">
          <div className="grid gap-4 pt-1 sm:grid-cols-2">
            <Qr value={zapstore} title="Zapstore" />
            {apk ? (
              <Qr value={apk.url} title={`APK ${apk.version}`}>
                <p className="break-all font-mono text-[10px] text-muted">SHA-256 {apk.sha256}</p>
                <CopyButton value={apk.sha256} label="Copy hash" />
              </Qr>
            ) : (
              <p className="self-center text-sm text-muted">
                {data || error ? (
                  <>
                    The newest APK could not be read from the relays. Get it from{" "}
                    <ExternalLink href={data?.website_url ?? WEBSITE_URL}>allod.me</ExternalLink>.
                  </>
                ) : (
                  "Looking up the newest APK…"
                )}
              </p>
            )}
          </div>
        </Disclosure>
      </div>
      <TopBarSwitch />
    </Modal>
  );
}

const FEATURES = [
  "Lightning addresses, BOLT12 offers, invoices and LNURL",
  "Payment alerts through UnifiedPush",
  "Fingerprint lock and balance hiding",
  "Updates itself from signed releases",
];

function Qr({ value, title, children }: { value: string; title: string; children?: ReactNode }) {
  return (
    <figure className="flex flex-col items-center gap-2 rounded-xl border border-line p-4 text-center">
      <QRCodeSVG value={value} size={136} level="M" marginSize={2} className="rounded-lg bg-white" role="img" aria-label={`QR code: ${title}`} />
      <figcaption className="text-sm font-medium">{title}</figcaption>
      {children}
    </figure>
  );
}

function TopBarSwitch() {
  const hidden = useTopBarHidden();
  return (
    <div className="mt-5 flex items-center justify-between gap-4 border-t border-line pt-4">
      <div>
        <p className="text-sm font-medium">Show in the top bar</p>
        <p className="text-xs text-muted">Only in this browser. The Connections page always has it.</p>
      </div>
      <Switch label="Show in the top bar" checked={!hidden} onChange={(on) => setTopBarHidden(!on)} />
    </div>
  );
}

const ZAPSTORE_URL = "https://zapstore.dev/apps/me.allod";
const WEBSITE_URL = "https://allod.me/#android";
