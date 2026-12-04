/** The Lightning address a connection link names (`lud16`, NIP-47), if any. */
export function linkLud16(uri: string): string | null {
  const q = uri.indexOf("?");
  if (q < 0) return null;
  const v = new URLSearchParams(uri.slice(q + 1)).get("lud16");
  return v && v.includes("@") ? v : null;
}
