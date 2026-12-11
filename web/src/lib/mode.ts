import { useSyncExternalStore } from "react";

/**
 * Light or dark mode (Settings → Display → Mode). `system` follows the device. Kept per
 * browser: a phone and a desktop may want different ones.
 */
export type Mode = "system" | "light" | "dark";

const KEY = "allod.mode";
const media = typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: dark)") : undefined;
let mode: Mode = read();
const listeners = new Set<() => void>();

function read(): Mode {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

function apply() {
  const dark = mode === "dark" || (mode === "system" && !!media?.matches);
  document.documentElement.classList.toggle("dark", dark);
}

/** Applies the stored mode now and follows the system while it is `system`. */
export function initMode() {
  apply();
  media?.addEventListener?.("change", apply);
}

export function getMode(): Mode {
  return mode;
}

export function setMode(next: Mode) {
  mode = next;
  try {
    if (next === "system") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, next);
  } catch {
    // Private mode: applies until the page is reloaded.
  }
  apply();
  listeners.forEach((l) => l());
}

export function useMode(): Mode {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => mode,
  );
}

/** Whether the browser asks web pages for dark ("prefers-color-scheme"); follows changes. */
export function useSystemDark(): boolean {
  return useSyncExternalStore(
    (l) => {
      media?.addEventListener?.("change", l);
      return () => media?.removeEventListener?.("change", l);
    },
    () => !!media?.matches,
  );
}
