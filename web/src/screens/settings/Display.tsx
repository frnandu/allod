import { Desktop, Moon, Sun, type Icon } from "@phosphor-icons/react";
import { useState } from "react";
import { useSearchParams } from "react-router";
import useSWR, { useSWRConfig } from "swr";
import { CurrencySettings } from "../../components/CurrencySettings";
import { Alert } from "../../components/ui/alert";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../../components/ui/card";
import { Tabs } from "../../components/ui/extras";
import { fetcher, saveSettings, type Settings } from "../../lib/api";
import { CLOCK_VALUES, ROTATION_SECONDS, setBitcoinClockSettings, useBitcoinClockSettings, type ClockValue } from "../../lib/bitcoinClock";
import { setBitcoinUnit, useBitcoinUnit, type BitcoinUnit } from "../../lib/format";
import { setMode, useMode, useSystemDark, type Mode } from "../../lib/mode";
import { cn } from "../../lib/utils";
import { SettingsGroup } from "./SettingsLayout";

type Tab = "fiat" | "unit" | "mode" | "bitcoin-clock";
const TABS: { id: Tab; label: string }[] = [
  { id: "fiat", label: "Fiat currency" },
  { id: "unit", label: "Bitcoin unit" },
  { id: "mode", label: "Mode" },
  { id: "bitcoin-clock", label: "Bitcoin Clock" },
];

export function DisplaySettings() {
  // The tab lives in the address: a new unit redraws the screen and lands back here.
  const [params, setParams] = useSearchParams();
  const tab = TABS.find((t) => t.id === params.get("tab"))?.id ?? "fiat";
  return (
    <SettingsGroup title="Display" description="How amounts are written and how Allod looks.">
      <Tabs tabs={TABS} value={tab} onChange={(t) => setParams(t === "fiat" ? {} : { tab: t }, { replace: true })} />
      {tab === "fiat" && <FiatCard />}
      {tab === "unit" && <UnitCard />}
      {tab === "mode" && <ModeCard />}
      {tab === "bitcoin-clock" && <BitcoinClockCard />}
    </SettingsGroup>
  );
}

function FiatCard() {
  return (
    <Card>
      <CardHeader>
        <CardTitle>Fiat currency</CardTitle>
        <CardDescription>Amounts are shown in bitcoin, with their value in this currency next to them.</CardDescription>
      </CardHeader>
      <CardContent>
        <CurrencySettings />
      </CardContent>
    </Card>
  );
}

/** One choice in a list of options, as a large button. */
function Choice({
  selected,
  onClick,
  icon: I,
  title,
  example,
  note,
  disabled,
}: {
  selected: boolean;
  onClick: () => void;
  icon?: Icon;
  title: string;
  example?: string;
  note: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "flex w-full items-start gap-3 rounded-lg border px-4 py-3 text-left text-sm transition-colors disabled:opacity-60",
        selected ? "border-accent bg-accent-soft/50" : "border-line hover:bg-surface-2",
      )}
    >
      {I && <I size={20} weight="duotone" className={cn("mt-0.5 shrink-0", selected ? "text-accent" : "text-muted")} />}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="font-medium">{title}</span>
        <span className="text-xs text-muted">{note}</span>
      </span>
      {example && <span className="shrink-0 font-mono text-base tabular-nums">{example}</span>}
    </button>
  );
}

const UNITS: { id: BitcoinUnit; title: string; example: string; note: string }[] = [
  { id: "sats", title: "Sats", example: "21,000 sats", note: "Whole amounts counted in satoshis." },
  {
    id: "bip177",
    title: "₿ (BIP 177)",
    example: "₿21,000",
    note: "The same whole numbers, written with the bitcoin sign: the smallest unit is simply called bitcoin.",
  },
];

function UnitCard() {
  const unit = useBitcoinUnit();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { mutate } = useSWRConfig();
  // Keep the node's copy loaded, so a change here also reaches other browsers.
  useSWR<Settings>("/api/settings", fetcher);

  async function pick(next: BitcoinUnit) {
    if (next === unit) return;
    setError(null);
    setBusy(true);
    try {
      const s = await saveSettings({ bitcoin_unit: next });
      await mutate("/api/settings", s, { revalidate: false });
      setBitcoinUnit(s.bitcoin_unit);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setBusy(false);
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Bitcoin unit</CardTitle>
        <CardDescription>
          How amounts are written everywhere in Allod, and in payment notifications. Amounts stay whole numbers either
          way; only the label changes.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        <div role="radiogroup" aria-label="Bitcoin unit" className="space-y-2">
          {UNITS.map((u) => (
            <Choice
              key={u.id}
              selected={unit === u.id}
              disabled={busy}
              onClick={() => void pick(u.id)}
              title={u.title}
              example={u.example}
              note={u.note}
            />
          ))}
        </div>
        {error && <Alert tone="danger" title="Could not save">{error}</Alert>}
      </CardContent>
    </Card>
  );
}

const MODES: { id: Mode; title: string; note: string; icon: Icon }[] = [
  { id: "system", title: "System", note: "Follows this device's light or dark setting.", icon: Desktop },
  { id: "light", title: "Light", note: "Always light.", icon: Sun },
  { id: "dark", title: "Dark", note: "Always dark.", icon: Moon },
];

function ModeCard() {
  const mode = useMode();
  const systemDark = useSystemDark();
  return (
    <Card>
      <CardHeader>
        <CardTitle>Mode</CardTitle>
        <CardDescription>Light or dark. Saved in this browser only, so each device can have its own.</CardDescription>
      </CardHeader>
      <CardContent>
        <div role="radiogroup" aria-label="Mode" className="space-y-2">
          {MODES.map((m) => (
            <Choice
              key={m.id}
              selected={mode === m.id}
              onClick={() => setMode(m.id)}
              icon={m.icon}
              title={m.title}
              note={m.id === "system" ? `${m.note} Your browser asks for ${systemDark ? "dark" : "light"} right now.` : m.note}
            />
          ))}
        </div>
        {mode === "system" && (
          <p className="mt-3 text-xs text-muted">
            A browser&apos;s own dark theme does not always reach web pages. If Allod looks {systemDark ? "dark" : "light"}{" "}
            when you expect otherwise, look for the website appearance setting (Firefox: Settings → General → Website
            appearance; Chrome: Settings → Appearance → Mode), or pick Light or Dark here.
          </p>
        )}
      </CardContent>
    </Card>
  );
}

function BitcoinClockCard() {
  const settings = useBitcoinClockSettings();
  const labels: Record<ClockValue, string> = {
    price: "Bitcoin price (BTC/USD)",
    height: "Block height",
    sats: "Sats per dollar",
    moscow: "Moscow time",
  };
  function toggleValue(value: ClockValue, checked: boolean) {
    const values = checked
      ? CLOCK_VALUES.filter((item) => item === value || settings.values.includes(item))
      : settings.values.filter((item) => item !== value);
    if (values.length) setBitcoinClockSettings({ values });
  }
  return (
    <Card>
      <CardHeader>
        <CardTitle>Bitcoin Clock</CardTitle>
        <CardDescription>Wallet display settings, saved in this browser.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-5">
        <label className="flex items-start gap-3 text-sm">
          <input
            type="checkbox" className="mt-1" checked={settings.enabled}
            onChange={(event) => setBitcoinClockSettings({ enabled: event.target.checked })}
          />
          <span><span className="block font-medium">Show on Main</span><span className="text-muted">Bitcoin price, block height, sats per dollar, and Moscow time.</span></span>
        </label>
        <div className={cn("space-y-5", !settings.enabled && "opacity-50")}>
          <fieldset className="space-y-2">
            <legend className="mb-2 text-sm font-medium">Values to show</legend>
            {CLOCK_VALUES.map((value) => (
              <label key={value} className="flex items-center gap-3 text-sm">
                <input
                  type="checkbox" checked={settings.values.includes(value)}
                  disabled={!settings.enabled || (settings.values.length === 1 && settings.values.includes(value))}
                  onChange={(event) => toggleValue(value, event.target.checked)}
                />
                {labels[value]}
              </label>
            ))}
          </fieldset>
          <div className="space-y-2">
            <label htmlFor="bitcoin-clock-interval" className="block text-sm font-medium">Rotate every</label>
            <select
              id="bitcoin-clock-interval" className="w-full max-w-48 rounded-lg border border-line bg-surface px-3 py-2 text-sm"
              value={settings.rotationSeconds} disabled={!settings.enabled}
              onChange={(event) => setBitcoinClockSettings({ rotationSeconds: Number(event.target.value) as typeof settings.rotationSeconds })}
            >
              {ROTATION_SECONDS.map((seconds) => <option key={seconds} value={seconds}>{seconds === 0 ? "0, don't rotate" : `${seconds} seconds`}</option>)}
            </select>
            <p className="text-xs text-muted">Click the clock to show the next selected value. Automatic rotation pauses for 30 seconds after each click.</p>
          </div>
        </div>
      </CardContent>
    </Card>
  );
}
