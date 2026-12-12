import { Plug } from "@phosphor-icons/react";
import { useState } from "react";
import { keptIcon } from "../../lib/nwcAuth";
import { cn } from "../../lib/utils";

/** The icon an app named for itself when it asked for its connection (NWC-08), or the
 * plug symbol when it named none or the image does not load. Loaded without a referrer. */
export function AppIcon({ icon, className, size = 18 }: { icon?: string | null; className?: string; size?: number }) {
  const [failed, setFailed] = useState<string | null>(null);
  const url = keptIcon(icon);
  if (url && failed !== url) {
    return (
      <img
        src={url}
        alt=""
        loading="lazy"
        referrerPolicy="no-referrer"
        onError={() => setFailed(url)}
        className={cn("shrink-0 rounded-full border border-line bg-surface-2 object-cover", className)}
      />
    );
  }
  return (
    <span className={cn("grid shrink-0 place-items-center rounded-full bg-surface-2 text-accent", className)}>
      <Plug size={size} />
    </span>
  );
}
