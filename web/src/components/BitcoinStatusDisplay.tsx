import { useEffect, useState } from "react";
import useSWR from "swr";
import { fetcher } from "../lib/api";
import { useBitcoinClockSettings, type ClockValue } from "../lib/bitcoinClock";
import "./BitcoinStatusDisplay.css";

const modes = [
  { id: "price", name: "Bitcoin price", legend: ["BTC", "USD"] },
  { id: "height", name: "Block height", legend: ["BLOCK", "HEIGHT"] },
  { id: "sats", name: "Sats per dollar", legend: ["SATS", "USD"] },
  { id: "moscow", name: "Moscow time", legend: ["MOSCOW", "TIME"] },
] as const;

/** Moscow time is the number of sats one US dollar buys. */
export function BitcoinStatusDisplay({ blockHeight }: { blockHeight?: number }) {
  const { enabled, rotationSeconds, values } = useBitcoinClockSettings();
  const [selectedMode, setSelectedMode] = useState<ClockValue>("price");
  const [manualAdvance, setManualAdvance] = useState(0);
  const modeId = values.includes(selectedMode) ? selectedMode : values[0] ?? "price";
  const advance = () => setSelectedMode(values[(values.indexOf(modeId) + 1) % values.length] ?? "price");
  useEffect(() => {
    if (!enabled || rotationSeconds === 0 || values.length < 2) return;
    let timer: number | undefined;
    const start = () => {
      timer = window.setInterval(() => setSelectedMode((current) => values[(Math.max(0, values.indexOf(current)) + 1) % values.length] ?? "price"), rotationSeconds * 1000);
    };
    const pause = manualAdvance ? window.setTimeout(start, 30_000) : undefined;
    if (!manualAdvance) start();
    return () => {
      window.clearTimeout(pause);
      window.clearInterval(timer);
    };
  }, [enabled, rotationSeconds, manualAdvance, values]);
  const mode = modes.find((item) => item.id === modeId)!;
  const { data: rate } = useSWR<{ currency: string; btc_price?: number }>(
    enabled ? "/api/fiat/rate?currency=USD" : null, fetcher,
    { refreshInterval: 60_000, shouldRetryOnError: false },
  );
  const price = rate?.currency === "USD" && rate.btc_price && Number.isFinite(rate.btc_price) && rate.btc_price > 0
    ? rate.btc_price : null;
  const satsPerDollar = price ? Math.round(100_000_000 / price) : null;
  const value = modeId === "price" ? (price ? Math.round(price) : null)
    : modeId === "height" ? blockHeight
    : satsPerDollar;
  const prefix = modeId === "price" ? "$" : "";
  const raw = value != null && Number.isFinite(value) ? `${prefix}${value}` : null;
  const digitCount = raw && raw.length > 6 ? 7 : 6;
  const panels = raw?.padStart(digitCount, " ") ?? "-".repeat(digitCount);
  const accessibleValue = value == null ? "unavailable" : `${value.toLocaleString("en-US")}${modeId === "price" ? " US dollars" : modeId === "height" ? "" : " sats per dollar"}`;

  if (!enabled) return null;

  return (
    <button
      className="bitcoin-display" data-panels={digitCount + 1} type="button"
      aria-label={`${mode.name}: ${accessibleValue}. Click for next value.`}
      onClick={() => {
        advance();
        setManualAdvance((count) => count + 1);
      }}
    >
      <span className="bitcoin-display-screw bitcoin-display-screw-tl" aria-hidden="true" />
      <span className="bitcoin-display-screw bitcoin-display-screw-tr" aria-hidden="true" />
      <span className="bitcoin-display-screw bitcoin-display-screw-bl" aria-hidden="true" />
      <span className="bitcoin-display-screw bitcoin-display-screw-br" aria-hidden="true" />
      <span className="bitcoin-display-cells" aria-hidden="true">
        <span className="bitcoin-display-cell bitcoin-display-legend">
          <span>{mode.legend[0]}</span><span>{mode.legend[1]}</span>
        </span>
        {Array.from(panels).map((digit, index) => (
          <span className="bitcoin-display-cell bitcoin-display-digit" key={index}>
            {digit === " " ? "\u00a0" : digit}
          </span>
        ))}
      </span>
    </button>
  );
}
