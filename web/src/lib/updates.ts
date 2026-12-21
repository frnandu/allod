import useSWR from "swr";
import { fetcher, type AllodUpdate, type ReleaseNotes } from "./api";

export const UPDATE_KEY = "/api/update";

/** Allod's releases and, while one is being installed, how far it is. */
export function useUpdate() {
  return useSWR<AllodUpdate>(UPDATE_KEY, fetcher, {
    revalidateOnFocus: false,
    refreshInterval: (d) => (d && isBusy(d) ? 1000 : d?.state === "lightning_restart" ? 10_000 : 6 * 3600_000),
  });
}

export function isBusy(u: AllodUpdate): boolean {
  return u.state === "downloading" || u.state === "checking" || u.state === "working" || u.state === "restarting";
}

/** Release versions get a leading "v" (`v0.2.3`); nightly names are shown as they are. */
export function versionLabel(version: string): string {
  return /^\d/.test(version) ? `v${version}` : version;
}

/** `X.Y.Z` as numbers; null for nightly and development builds, which have no order. */
function plainVersion(version: string): number[] | null {
  return /^\d+\.\d+\.\d+$/.test(version) ? version.split(".").map(Number) : null;
}

/** Negative when `a` is older than `b`; null when they cannot be compared. */
export function compareVersions(a: string, b: string): number | null {
  const [x, y] = [plainVersion(a), plainVersion(b)];
  if (!x || !y) return null;
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i]! - y[i]!;
  return 0;
}

/** Releases after `from` (the running one alone when unknown), up to and including `to`. */
export function releasesBetween(releases: ReleaseNotes[], from: string | null, to: string): ReleaseNotes[] {
  return releases.filter((r) => {
    if (r.version === to) return r.version !== from;
    const upper = compareVersions(r.version, to);
    const lower = from ? compareVersions(r.version, from) : null;
    return upper != null && upper < 0 && lower != null && lower > 0;
  });
}

/**
 * The bullets of a release's notes. What follows them in the release event says how to get
 * the images, which is of no use here. Null when the notes are not a list.
 */
export function noteBullets(notes: string): string[] | null {
  const bullets: string[] = [];
  for (const line of notes.split("\n")) {
    if (/^[-*] /.test(line)) bullets.push(line.slice(2).trim());
    else if (/^\s+\S/.test(line) && bullets.length > 0) bullets[bullets.length - 1] += ` ${line.trim()}`;
    else if (line.trim() && bullets.length > 0) break;
  }
  return bullets.length > 0 ? bullets : null;
}
