import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SWRConfig } from "swr";
import { MemoryRouter } from "react-router";
import { setBitcoinClockSettings } from "../lib/bitcoinClock";
import { DisplaySettings } from "../screens/settings/Display";
import { BitcoinStatusDisplay } from "./BitcoinStatusDisplay";

afterEach(() => {
  cleanup();
  setBitcoinClockSettings({ enabled: true, rotationSeconds: 3, values: ["price", "height", "sats", "moscow"] });
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("saves display settings and hides the clock when disabled", () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ currency: "USD", btc_price: 50_000 }))));
  render(
    <SWRConfig value={{ provider: () => new Map() }}>
      <MemoryRouter initialEntries={["/settings?tab=bitcoin-clock"]}>
        <DisplaySettings />
        <BitcoinStatusDisplay blockHeight={935_398} />
      </MemoryRouter>
    </SWRConfig>,
  );
  fireEvent.change(screen.getByRole("combobox", { name: "Rotate every" }), { target: { value: "5" } });
  expect(JSON.parse(localStorage.getItem("allod.bitcoin-clock") ?? "null").rotationSeconds).toBe(5);
  fireEvent.click(screen.getByRole("checkbox", { name: "Sats per dollar" }));
  expect(JSON.parse(localStorage.getItem("allod.bitcoin-clock") ?? "null").values).toEqual(["price", "height", "moscow"]);
  fireEvent.click(screen.getByRole("checkbox", { name: /Show on Main/ }));
  expect(screen.queryByRole("button", { name: /Bitcoin price:/ })).toBeNull();
  expect(JSON.parse(localStorage.getItem("allod.bitcoin-clock") ?? "null").enabled).toBe(false);
  expect(screen.getByRole("combobox", { name: "Rotate every" }).hasAttribute("disabled")).toBe(true);
  expect(screen.getAllByRole("checkbox").slice(1).every((input) => input.hasAttribute("disabled"))).toBe(true);
});

it("shows USD price, height, and sats per dollar with an eighth panel when needed", async () => {
  const fetchMock = vi.fn(async (url: string) => {
    expect(url).toContain("/api/fiat/rate?currency=USD");
    return new Response(JSON.stringify({ currency: "USD", btc_price: 100_000 }));
  });
  vi.stubGlobal("fetch", fetchMock);
  render(<SWRConfig value={{ provider: () => new Map() }}><BitcoinStatusDisplay blockHeight={1_000_000} /></SWRConfig>);

  const clock = await screen.findByRole("button", { name: "Bitcoin price: 100,000 US dollars. Click for next value." });
  expect(clock.getAttribute("data-panels")).toBe("8");
  expect(fetchMock).toHaveBeenCalled();
  fireEvent.click(clock);
  expect(screen.getByRole("button", { name: "Block height: 1,000,000. Click for next value." }).getAttribute("data-panels")).toBe("8");
  fireEvent.click(clock);
  expect(screen.getByRole("button", { name: "Sats per dollar: 1,000 sats per dollar. Click for next value." }).getAttribute("data-panels")).toBe("7");
  fireEvent.click(clock);
  expect(screen.getByRole("button", { name: "Moscow time: 1,000 sats per dollar. Click for next value." })).toBeTruthy();
});

it("rotates to the next value every three seconds", () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ currency: "USD", btc_price: 50_000 }))));
  render(<SWRConfig value={{ provider: () => new Map() }}><BitcoinStatusDisplay blockHeight={935_398} /></SWRConfig>);
  expect(screen.getByRole("button", { name: /Bitcoin price:/ })).toBeTruthy();
  act(() => vi.advanceTimersByTime(3000));
  expect(screen.getByRole("button", { name: "Block height: 935,398. Click for next value." })).toBeTruthy();
});

it("waits 30 seconds plus a full interval after each click", () => {
  setBitcoinClockSettings({ rotationSeconds: 5 });
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ currency: "USD", btc_price: 50_000 }))));
  render(<SWRConfig value={{ provider: () => new Map() }}><BitcoinStatusDisplay blockHeight={935_398} /></SWRConfig>);
  const clock = screen.getByRole("button", { name: /Bitcoin price:/ });
  fireEvent.click(clock);
  act(() => vi.advanceTimersByTime(29_000));
  expect(screen.getByRole("button", { name: /Block height:/ })).toBeTruthy();
  fireEvent.click(clock);
  act(() => vi.advanceTimersByTime(34_999));
  expect(screen.getByRole("button", { name: /Sats per dollar:/ })).toBeTruthy();
  act(() => vi.advanceTimersByTime(1));
  expect(screen.getByRole("button", { name: /Moscow time:/ })).toBeTruthy();
});

it("keeps selected value until clicked when rotation is off", () => {
  setBitcoinClockSettings({ rotationSeconds: 0, values: ["price", "height"] });
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ currency: "USD", btc_price: 50_000 }))));
  render(<SWRConfig value={{ provider: () => new Map() }}><BitcoinStatusDisplay blockHeight={935_398} /></SWRConfig>);
  const clock = screen.getByRole("button", { name: /Bitcoin price:/ });
  act(() => vi.advanceTimersByTime(60_000));
  expect(screen.getByRole("button", { name: /Bitcoin price:/ })).toBeTruthy();
  fireEvent.click(clock);
  expect(screen.getByRole("button", { name: /Block height:/ })).toBeTruthy();
  fireEvent.click(clock);
  expect(screen.getByRole("button", { name: /Bitcoin price:/ })).toBeTruthy();
});
