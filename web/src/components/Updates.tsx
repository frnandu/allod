import { ArrowCircleUp, ArrowUp, Sparkle, X } from "@phosphor-icons/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import useSWR from "swr";
import { ApiError, api, fetcher, startUpdate, type AllodUpdate, type InfoResponse, type ReleaseNotes } from "../lib/api";
import { restoreSigner } from "../lib/signer";
import { isBusy, noteBullets, releasesBetween, useUpdate, versionLabel } from "../lib/updates";
import { bytes } from "./BitcoinCoreCard";
import { SupportAllod } from "./SupportAllod";
import { Alert } from "./ui/alert";
import { Button } from "./ui/button";
import { CopyButton, Disclosure, ExternalLink, Modal } from "./ui/extras";

type Platform = InfoResponse["deployment"]["platform"];

/** The newer version whose notice this browser closed. */
const DISMISSED_KEY = "allod.update.dismissed";

function dismissedVersion(): string | null {
  try {
    return localStorage.getItem(DISMISSED_KEY);
  } catch {
    return null;
  }
}

/** At the top of every page: what a freshly started version changed, and a newer one to get. */
export function UpdateBanners() {
  const { data, mutate } = useUpdate();
  const [open, setOpen] = useState(false);
  const [dismissed, setDismissed] = useState(dismissedVersion);
  const [closed, setClosed] = useState(false);
  if (!data) return null;
  const fresh = closed || data.seen === data.version ? [] : releasesBetween(data.releases, data.seen, data.version);

  async function closeWhatsNew() {
    setClosed(true);
    try {
      await api.post("/api/update/seen");
      void mutate();
    } catch {
      // Shown again at the next visit.
    }
  }

  function dismiss(version: string) {
    try {
      localStorage.setItem(DISMISSED_KEY, version);
    } catch {
      // Private mode: closed until the page is loaded again.
    }
    setDismissed(version);
  }

  return (
    <>
      {fresh.length > 0 && (
        <Banner
          label={`What's new in Allod ${versionLabel(data.version)}`}
          icon={<Sparkle size={20} weight="duotone" className="text-accent" />}
          onClose={() => void closeWhatsNew()}
        >
          <div className="max-h-72 space-y-3 overflow-y-auto">
            {fresh.map((r) => (
              <Notes key={r.version} release={r} heading={fresh.length > 1} />
            ))}
          </div>
          <Button variant="ghost" size="sm" className="-ml-3 mt-1" onClick={() => setOpen(true)}>
            All changes
          </Button>
          <SupportAllod />
        </Banner>
      )}
      {data.newer && data.newer !== dismissed && (
        <Banner
          label={`Allod ${versionLabel(data.newer)} is available`}
          icon={<ArrowCircleUp size={20} weight="duotone" className="text-accent" />}
          onClose={() => dismiss(data.newer!)}
        >
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-muted">This node runs {versionLabel(data.version)}.</span>
            <Button size="sm" onClick={() => setOpen(true)}>
              {data.can_install ? "See changes and update" : "See changes"}
            </Button>
          </div>
        </Banner>
      )}
      <VersionDialog open={open} onClose={() => setOpen(false)} />
    </>
  );
}

function Banner({ label, icon, onClose, children }: { label: string; icon: ReactNode; onClose: () => void; children: ReactNode }) {
  return (
    <section aria-label={label} className="mb-6 flex gap-3 rounded-lg border border-accent/30 bg-accent-soft/60 p-4 text-sm">
      <span className="mt-0.5 shrink-0">{icon}</span>
      <div className="min-w-0 flex-1 space-y-2">
        <h2 className="font-medium">{label}</h2>
        {children}
      </div>
      <button type="button" onClick={onClose} aria-label={`Close: ${label}`} title="Close" className="self-start text-muted hover:text-fg">
        <X size={16} />
      </button>
    </section>
  );
}

/**
 * The running version; a click shows what each release changed, and updates where possible.
 * `markNewer` adds an update arrow while a newer version is out, also after its notice was closed.
 */
export function VersionButton({ version, className, markNewer }: { version: string; className?: string; markNewer?: boolean }) {
  const { data } = useUpdate();
  const [open, setOpen] = useState(false);
  const newer = markNewer && data?.newer ? `${versionLabel(data.newer)} is available` : null;
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        title={newer ?? "What's new, and updates"}
        className={`underline decoration-dotted underline-offset-4 hover:text-fg ${className ?? ""}`}
      >
        Allod {versionLabel(version)}
        {newer && (
          <span role="img" aria-label={newer} className="relative ml-1.5 inline-flex size-4 align-[-0.15em]">
            <span className="absolute inset-0 rounded-full bg-accent motion-safe:animate-[ping_1.5s_ease-out_3]" />
            <span className="relative flex size-full items-center justify-center rounded-full bg-accent text-accent-fg">
              <ArrowUp size={10} weight="bold" aria-hidden />
            </span>
          </span>
        )}
      </button>
      <VersionDialog open={open} onClose={() => setOpen(false)} />
    </>
  );
}

function VersionDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  return (
    <Modal open={open} onClose={onClose} title="Allod versions" wide>
      <Versions onClose={onClose} />
    </Modal>
  );
}

function Versions({ onClose }: { onClose: () => void }) {
  const { data, error } = useUpdate();
  const { data: info } = useSWR<InfoResponse>("/api/info", fetcher, { revalidateOnFocus: false });
  // The update the owner started here; kept while the node is away.
  const [target, setTarget] = useState<string | null>(null);

  if (target && (!data || (data.state !== "failed" && data.state !== "lightning_restart"))) return <Installing target={target} update={data} onGiveUp={() => setTarget(null)} />;
  if (!data) {
    return error ? (
      <Alert tone="danger" title="Could not read the versions">{message(error)}</Alert>
    ) : (
      <p className="text-sm text-muted">Reading the releases…</p>
    );
  }
  // Started in another browser.
  if (isBusy(data)) return <Installing target={null} update={data} onGiveUp={() => {}} />;

  const { newer, releases } = data;
  const ahead = newer ? releasesBetween(releases, data.version, newer) : [];
  const running = releases.find((r) => r.version === data.version);
  const older = releases.filter((r) => r !== running && !ahead.includes(r));
  return (
    <div className="space-y-6">
      {data.last_error && <Alert tone="warn" title={data.newer ? "The last update was not used" : "The last update had a problem"}>{data.last_error}</Alert>}
      {data.state === "failed" && <Alert tone="danger" title="The update failed">{data.message}</Alert>}
      {data.error && releases.length === 0 && (
        <Alert tone="warn" title="Could not look for a newer version">
          The releases could not be read from Nostr. Try again in a few minutes.
        </Alert>
      )}
      {newer ? (
        <section className="space-y-4" aria-label={`Version ${newer}`}>
          <p className="text-sm">
            <strong>{versionLabel(newer)} is available.</strong> This node runs {versionLabel(data.version)}.
          </p>
          {ahead.map((r) => (
            <Notes key={r.version} release={r} heading />
          ))}
          {data.can_install ? (
            <Install key={data.state} update={data} version={newer} onStarted={() => setTarget(newer)} />
          ) : (
            info && <HowToUpdate platform={info.deployment.platform} />
          )}
        </section>
      ) : (
        releases.length > 0 && (
          <p className="text-sm text-muted">
            {running ? `${versionLabel(data.version)} is the newest version.` : `This node runs ${versionLabel(data.version)}, which is not a release.`}
          </p>
        )
      )}
      {running && (
        <section aria-label="This version">
          <Notes release={running} heading suffix="this version" />
        </section>
      )}
      {older.length > 0 && (
        <Disclosure label={running || newer ? "Earlier versions" : "Releases"}>
          <div className="space-y-5 pt-2">
            {older.map((r) => (
              <Notes key={r.version} release={r} heading />
            ))}
          </div>
        </Disclosure>
      )}
      <SupportAllod onPick={onClose} />
    </div>
  );
}

function Notes({ release, heading, suffix }: { release: ReleaseNotes; heading?: boolean; suffix?: string }) {
  const bullets = noteBullets(release.notes);
  return (
    <div className="space-y-1.5 text-sm">
      {heading && (
        <h3 className="font-medium">
          {versionLabel(release.version)}{" "}
          <span className="font-normal text-muted">
            {new Date(release.published_at * 1000).toLocaleDateString()}
            {suffix && ` · ${suffix}`}
          </span>
        </h3>
      )}
      {bullets ? (
        <ul className="list-disc space-y-1 pl-5">
          {bullets.map((b) => (
            <li key={b}>{withCode(b)}</li>
          ))}
        </ul>
      ) : (
        <p className="whitespace-pre-wrap">{release.notes || "No notes."}</p>
      )}
    </div>
  );
}

/** `code` in the notes; everything else stays plain text. */
function withCode(text: string): ReactNode[] {
  return text.split(/`([^`]+)`/).map((part, i) =>
    i % 2 ? (
      <code key={i} className="rounded bg-surface-2 px-1 font-mono text-xs">
        {part}
      </code>
    ) : (
      part
    ),
  );
}

const INSTALL_COMMAND = "curl -fsSL https://allod.me/install.sh | sh";

/** Where Allod cannot replace itself, the platform does. */
function HowToUpdate({ platform }: { platform: Platform }) {
  if (platform === "docker") {
    return (
      <Alert title="How to update">
        <p>Run the installer again on the machine Allod runs on. It keeps your settings and data:</p>
        <p className="mt-2 flex items-center gap-2">
          <code className="rounded bg-surface-2 px-2 py-1 font-mono text-xs text-fg">{INSTALL_COMMAND}</code>
          <CopyButton value={INSTALL_COMMAND} label="Copy command" compact />
        </p>
        <p className="mt-2">Then run the commands it prints. The installer also offers to turn on updates from this page. The appliance is
          updated with a new image instead.</p>
      </Alert>
    );
  }
  if (platform === "startos") {
    return (
      <Alert title="How to update">
        Install the new package over the old one, as at first: <ExternalLink href="https://allod.me/#startos">allod.me</ExternalLink>. Do not
        uninstall Allod.
      </Alert>
    );
  }
  const store = { umbrel: "umbrelOS: open the App Store and choose Updates", archipelago: "Archipelago: open My Apps and choose Update" }[
    platform as "umbrel" | "archipelago"
  ];
  return (
    <Alert title="How to update">
      {store
        ? `Allod is updated from ${store}. A new version can take a while to appear there. Do not uninstall Allod.`
        : "Update Allod the way it was installed."}
    </Alert>
  );
}

function Install({ update, version, onStarted }: { update: AllodUpdate; version: string; onStarted: () => void }) {
  const { mutate } = useUpdate();
  // The updater already found out that the Lightning node would restart.
  const stopped = update.state === "lightning_restart";
  const [confirming, setConfirming] = useState(stopped);
  const [anyway, setAnyway] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { held, sending, next_deadline } = update.in_flight;
  const inFlight = held > 0 || sending > 0;
  const restarts = update.lightning_restarts === "always" || stopped;
  const mustAgree = inFlight && restarts;

  async function start() {
    setBusy(true);
    setError(null);
    try {
      const signer = restoreSigner();
      if (!signer) throw new Error("Your Nostr signer is not connected in this browser. Sign out and sign in again, then retry.");
      await startUpdate(signer, version, mustAgree && anyway);
      await mutate();
      onStarted();
    } catch (e) {
      // A payment came in since the page asked: it shows now.
      if (e instanceof ApiError && e.code === "PAYMENTS_IN_FLIGHT") await mutate();
      setError(message(e));
      setBusy(false);
    }
  }

  if (!confirming) return <Button onClick={() => setConfirming(true)}>Update to {versionLabel(version)}</Button>;
  const payments = [
    held > 0 && `${held} hold invoice${held === 1 ? "" : "s"} waiting to be settled${next_deadline ? ` (until block ${next_deadline.toLocaleString()})` : ""}`,
    sending > 0 && `${sending} payment${sending === 1 ? "" : "s"} being sent`,
  ].filter(Boolean);
  return (
    <div className="space-y-3 rounded-lg border border-line p-4 text-sm">
      <p>
        Allod downloads the release, checks its signature and restarts.{" "}
        {restarts
          ? "The wallet and the Lightning node are offline for a few minutes; payments wait until they are back."
          : "The Lightning node and Bitcoin Core restart only if this version changes them. Payments wait until they are back."}{" "}
        <strong>There is no way back to the version you run now.</strong>
      </p>
      {inFlight && (
        <Alert tone="warn" title={stopped ? "Stopped: this version restarts the Lightning node" : "Lightning payments are in progress"}>
          <p>
            {payments.join(", ")}.{" "}
            {restarts
              ? "The node takes them up again after the restart, but if it stays down too long, a channel can close or a held payment can be lost. Better wait until they are done."
              : "The update goes ahead only if the Lightning node keeps running; if not, it stops and asks you."}{" "}
            Payments routed for others are not counted.
          </p>
          {mustAgree && (
            <label className="mt-2 flex items-center gap-2 text-fg">
              <input type="checkbox" checked={anyway} onChange={(e) => setAnyway(e.target.checked)} />
              Update anyway
            </label>
          )}
        </Alert>
      )}
      {stopped && !inFlight && (
        <Alert title="The payments are done">This version restarts the Lightning node, so the update stopped. It can go ahead now.</Alert>
      )}
      {error && <Alert tone="danger" title="Could not start the update">{error}</Alert>}
      <div className="flex gap-2">
        <Button onClick={() => void start()} disabled={busy || (mustAgree && !anyway)}>
          {busy ? "Waiting for your signer…" : "Sign and update"}
        </Button>
        <Button variant="ghost" onClick={() => setConfirming(false)} disabled={busy}>
          Cancel
        </Button>
      </div>
    </div>
  );
}

/** Follows an update through the restart; the page then loads the new version's UI. */
function Installing({ target, update, onGiveUp }: { target: string | null; update?: AllodUpdate; onGiveUp: () => void }) {
  const before = useRef(update?.version);
  const [away, setAway] = useState(false);
  const [back, setBack] = useState<string | null>(null);
  const restarting = update?.state === "restarting";
  useEffect(() => {
    if (!restarting) return;
    let gone = false;
    const timer = setInterval(async () => {
      try {
        const info = await fetcher<InfoResponse>("/api/info");
        if (info.version !== before.current) window.location.reload();
        else if (gone) setBack(info.version);
      } catch {
        gone = true;
        setAway(true);
      }
    }, 2000);
    return () => clearInterval(timer);
  }, [restarting]);

  if (back) {
    return (
      <div className="space-y-3">
        <Alert tone="danger" title="Allod came back with the old version">
          The update could not be used; it says why when you open this again. Your wallet runs as before.
        </Alert>
        <Button variant="secondary" onClick={onGiveUp}>
          Back
        </Button>
      </div>
    );
  }
  const p =
    (update?.state === "downloading" || update?.state === "working") && update.progress && update.progress.total > 0
      ? update.progress
      : null;
  const step = restarting
    ? away
      ? "Allod is restarting. This page reloads when it is back; then sign in again."
      : "Restarting…"
    : update?.state === "checking"
      ? "Checking the files…"
      : update?.state === "working"
        ? `${update.message ?? "Updating"}…`
        : p
        ? `Downloading ${bytes(p.done)} of ${bytes(p.total)}…`
        : "Downloading the signed release…";
  return (
    <div className="space-y-3" role="status">
      <p className="text-sm font-medium">{target ? `Updating to ${versionLabel(target)}` : "Updating Allod"}</p>
      <div className="h-2 overflow-hidden rounded-full bg-surface-2">
        <div
          className={`h-full rounded-full bg-accent transition-all ${p ? "" : "animate-pulse"}`}
          style={{ width: p ? `${Math.max(2, Math.round((p.done / p.total) * 100))}%` : restarting || update?.state === "checking" ? "100%" : "6%" }}
        />
      </div>
      <p className="text-sm text-muted">{step}</p>
      {!restarting && <p className="text-xs text-muted">You can close this; the update goes on.</p>}
    </div>
  );
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}
