import type { GatewayState } from "./api";

/** Only an active gateway (its tunnel is up) can be newly chosen for a domain or Lightning. */
export function gatewayReady(g: { state: GatewayState }): boolean {
  return g.state === "active";
}

/** Why a gateway cannot be chosen yet, for a disabled option; null when it can. */
export function gatewayNotReady(g: { state: GatewayState }): string | null {
  switch (g.state) {
    case "active":
      return null;
    case "ordering":
      return "being bought";
    case "setup":
      return "not set up yet";
    case "offline":
      return "offline";
    case "expired":
      return "expired";
    default:
      return "has a problem";
  }
}
