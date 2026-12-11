import useSWR from "swr";
import { fetcher } from "./api";

/** False while the recovery phrase backup has not been checked (SPEC §13.3); undefined while loading. */
export function useBackupVerified(): boolean | undefined {
  const { data } = useSWR<{ verified: boolean }>("/api/backup", fetcher);
  return data?.verified;
}

/**
 * On Archipelago: whether Archipelago's recovery phrase restores this node (true), or the
 * node keeps a phrase of its own that needs its own backup (false). Undefined elsewhere.
 */
export function useArchipelagoCoverage(): boolean | undefined {
  const { data } = useSWR<{ verified: boolean; archipelago?: boolean }>("/api/backup", fetcher);
  return data?.archipelago;
}
