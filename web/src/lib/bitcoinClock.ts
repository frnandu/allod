import { useSyncExternalStore } from "react";

export const ROTATION_SECONDS = [0, 3, 5, 10, 15, 30] as const;
export type RotationSeconds = (typeof ROTATION_SECONDS)[number];
export const CLOCK_VALUES = ["price", "height", "sats", "moscow"] as const;
export type ClockValue = (typeof CLOCK_VALUES)[number];
export type BitcoinClockSettings = { enabled: boolean; rotationSeconds: RotationSeconds; values: ClockValue[] };

const KEY = "allod.bitcoin-clock";
const listeners = new Set<() => void>();

function read(): BitcoinClockSettings {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? "null");
    const values = Array.isArray(stored?.values)
      ? CLOCK_VALUES.filter((value) => stored.values.includes(value))
      : [...CLOCK_VALUES];
    return {
      enabled: typeof stored?.enabled === "boolean" ? stored.enabled : true,
      rotationSeconds: ROTATION_SECONDS.find((seconds) => seconds === stored?.rotationSeconds) ?? 3,
      values: values.length ? values : [...CLOCK_VALUES],
    };
  } catch {
    return { enabled: true, rotationSeconds: 3, values: [...CLOCK_VALUES] };
  }
}

let settings = read();

export function setBitcoinClockSettings(patch: Partial<BitcoinClockSettings>) {
  settings = { ...settings, ...patch };
  try { localStorage.setItem(KEY, JSON.stringify(settings)); } catch { /* Use current page only. */ }
  listeners.forEach((listener) => listener());
}

export function useBitcoinClockSettings(): BitcoinClockSettings {
  return useSyncExternalStore(
    (listener) => { listeners.add(listener); return () => listeners.delete(listener); },
    () => settings,
  );
}
