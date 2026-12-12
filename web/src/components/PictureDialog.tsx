import { useState, type ReactNode } from "react";
import { api, uploadAvatar, type AppConn } from "../lib/api";
import { AVATAR_MAX_BYTES, AVATAR_TYPES, squareAvatar } from "../lib/avatar";
import { Alert } from "./ui/alert";
import { Button } from "./ui/button";
import { Field, Modal } from "./ui/extras";
import { Input } from "./ui/input";

/** What shows when the picture is removed: an account's NIP-05 profile picture. */
export interface PictureFallback {
  /** "The Nostr profile picture of kid@example.org" */
  label: string;
  /** Said while a picture of its own is shown instead. */
  note: string;
  /** The button that removes the picture of its own. */
  restore: string;
}

function host(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

/** Where a connection's or account's picture comes from, in words. */
export function pictureSource(app: Pick<AppConn, "icon" | "icon_from">): string | null {
  if (!app.icon) return null;
  return app.icon_from ? `Chosen by the app, fetched once from ${host(app.icon_from)}.` : "Chosen by you.";
}

/**
 * A connection's or account's picture: uploaded, or fetched once from a link, and kept on
 * this node either way, so no other site is asked when it is shown. Removing it shows the
 * fallback (an account's Nostr profile picture) or the usual symbol.
 */
export function PictureDialog({
  app,
  title,
  preview,
  fallback,
  onClose,
  onDone,
}: {
  app: AppConn;
  title: string;
  preview: ReactNode;
  fallback?: PictureFallback | null;
  onClose: () => void;
  onDone: () => void;
}) {
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const source = pictureSource(app) ?? (fallback ? `${fallback.label}.` : "None.");

  const run = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      onDone();
      onClose();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const upload = (file: File | undefined) => {
    if (!file) return;
    if (!AVATAR_TYPES.includes(file.type)) {
      setError("Choose a PNG, JPEG, WebP or GIF picture.");
      return;
    }
    void run(async () => {
      const image = await squareAvatar(file);
      if (image.size > AVATAR_MAX_BYTES) throw new Error("The picture is larger than 512 KiB.");
      await uploadAvatar(app.id, image);
    });
  };

  return (
    <Modal open onClose={onClose} title={title}>
      <div className="space-y-4 text-sm">
        <div className="flex items-center gap-3">
          {preview}
          <div className="min-w-0">
            <p className="font-medium">Shown now</p>
            <p className="text-muted">{source}</p>
          </div>
        </div>
        {fallback && app.icon && <p className="text-muted">{fallback.note}</p>}
        <Field label="Upload a picture" hint="Cropped to a square and kept on this node.">
          <input
            type="file"
            accept={AVATAR_TYPES.join(",")}
            disabled={busy}
            aria-label="Upload a picture"
            onChange={(e) => upload(e.target.files?.[0])}
            className="block w-full text-sm text-muted file:mr-3 file:rounded-full file:border-0 file:bg-surface-2 file:px-4 file:py-2 file:text-sm file:font-medium file:text-fg"
          />
        </Field>
        <Field label="Or a link to one" hint="https:// only. Allod fetches it once and keeps it on this node.">
          <div className="flex gap-2">
            <Input value={url} placeholder="https://…" onChange={(e) => setUrl(e.target.value)} disabled={busy} />
            <Button
              variant="secondary"
              disabled={busy || !url.trim().startsWith("https://")}
              onClick={() => void run(() => api.patch(`/api/apps/${app.id}`, { icon: url.trim() }))}
            >
              Use link
            </Button>
          </div>
        </Field>
        {app.icon && (
          <Button variant="ghost" disabled={busy} onClick={() => void run(() => api.patch(`/api/apps/${app.id}`, { icon: null }))}>
            {fallback?.restore ?? "Remove the picture"}
          </Button>
        )}
        {error && <Alert tone="danger" title="Picture not changed">{error}</Alert>}
      </div>
    </Modal>
  );
}
