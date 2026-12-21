import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryRouter, RouterProvider } from "react-router";
import { SWRConfig } from "swr";
import { finalizeEvent, generateSecretKey, getPublicKey, nip19, verifyEvent, type NostrEvent } from "nostr-tools";
import { routes } from "./App";
import { _test, nip98Header } from "./lib/nip98";
import { _resetProgress } from "./lib/eta";
import { phraseFromSources } from "./lib/entropy";
import { clearSession, setSession } from "./lib/session";
import { versionLabel } from "./lib/updates";
import { bitcoinUnit, setBitcoinUnit, setFiatFormat, setOwnCurrency } from "./lib/format";
import { setMode } from "./lib/mode";
import { bytesToHex } from "nostr-tools/utils";
import { Nip46Client } from "./lib/nip46";
import { lockLocalKey, saveLocalKey } from "./lib/signer";

const sk = generateSecretKey();
const pk = getPublicKey(sk);
const PHRASE = Array.from({ length: 12 }, (_, i) => `word${i + 1}`).join(" ");

const info = (setup_completed: boolean) => ({
  version: "0.1.0",
  setup_completed,
  running: true,
  backend_type: "ldk-server",
  network: "regtest",
  deployment: { mode: "managed", platform: "docker" },
});

function mockApi(handlers: Record<string, (init?: RequestInit) => unknown>) {
  const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const path = new URL(url, "http://localhost").pathname;
    const h = handlers[path];
    if (!h && path === "/api/setup/claim") return new Response(null, { status: 204 });
    if (!h) return new Response(JSON.stringify({ error: { code: "NOT_FOUND", message: path } }), { status: 404 });
    const value = await h(init);
    return value instanceof Response ? value : new Response(JSON.stringify(value), { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function renderAt(path: string) {
  render(
    <SWRConfig value={{ provider: () => new Map(), dedupingInterval: 0 }}>
      <RouterProvider router={createMemoryRouter(routes, { initialEntries: [path] })} />
    </SWRConfig>,
  );
}

/** The Node page's cards, open (they start closed for a first-time viewer). */
const NODE_CARDS = ["node.allod", "node.lightning", "node.bitcoin", "node.esplora"];

beforeEach(() => {
  clearSession();
  localStorage.clear();
  setBitcoinUnit("sats");
  setFiatFormat("symbol");
  setOwnCurrency("USD");
  setMode("system");
  for (const id of NODE_CARDS) localStorage.setItem(`allod.card.${id}`, "open");
  window.history.replaceState(null, "", "/");
  window.nostr = {
    getPublicKey: async () => pk,
    signEvent: async (t) => finalizeEvent(t, sk),
  };
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  delete window.nostr;
  delete window.allodArchipelagoSigner;
  delete window.archipelagoNostr;
});

describe("gate", () => {
  it("shows the setup wizard before setup", async () => {
    mockApi({ "/api/info": () => info(false) });
    renderAt("/");
    expect(await screen.findByText("Set up your node")).toBeTruthy();
    expect(screen.getByText("Allod trusts the machine it runs on")).toBeTruthy();
  });

  it("requires host setup link and exchanges fragment without leaving it in URL", async () => {
    mockApi({
      "/api/info": () => info(false),
      "/api/setup/claim": () =>
        new Response(JSON.stringify({ error: { code: "UNAUTHORIZED", message: "setup link required" } }), {
          status: 401,
        }),
    });
    renderAt("/");
    expect(await screen.findByText("Open your private setup link")).toBeTruthy();
    expect(screen.getByText(/allod setup-link --base-url/)).toBeTruthy();

    cleanup();
    let claimed = "";
    window.location.hash = `setup=${"ab".repeat(32)}`;
    mockApi({
      "/api/info": () => info(false),
      "/api/setup/claim": (init) => {
        claimed = String(init?.body ?? "");
        return null;
      },
    });
    renderAt("/");
    expect(await screen.findByText("Set up your node")).toBeTruthy();
    expect(JSON.parse(claimed)).toEqual({ token: "ab".repeat(32) });
    expect(window.location.hash).toBe("");
  });

  it("shows the Archipelago container setup command", async () => {
    mockApi({
      "/api/info": () => ({ ...info(false), deployment: { mode: "managed", platform: "archipelago" } }),
      "/api/setup/claim": () =>
        new Response(JSON.stringify({ error: { code: "UNAUTHORIZED", message: "setup link required" } }), {
          status: 401,
        }),
    });
    renderAt("/");
    expect(await screen.findByText(/podman exec allod allod setup-link --base-url/)).toBeTruthy();
  });

  it("opens Archipelago signer setup without a host link when allowed", async () => {
    // Without Archipelago's signer an extension is offered, never used on its own.
    mockApi({
      "/api/info": () => ({
        ...info(false),
        deployment: { mode: "managed", platform: "archipelago", archipelago_signer_setup: true },
      }),
      "/api/setup/claim": () =>
        new Response(JSON.stringify({ error: { code: "UNAUTHORIZED", message: "setup link required" } }), {
          status: 401,
        }),
    });
    renderAt("/");
    expect(await screen.findByRole("heading", { name: "Connect your Nostr signer" })).toBeTruthy();
    expect(screen.queryByText(/podman exec allod allod setup-link/)).toBeNull();
  });

  it("uses the Archipelago signer without asking which one", async () => {
    const extension = vi.fn(async () => "f".repeat(64));
    window.nostr = { getPublicKey: extension, signEvent: async () => Promise.reject(new Error("unused")) };
    window.allodArchipelagoSigner = { getPublicKey: async () => pk, signEvent: async (t) => finalizeEvent(t, sk) };
    mockApi({
      "/api/info": () => ({
        ...info(false),
        deployment: { mode: "managed", platform: "archipelago", archipelago_signer_setup: true },
      }),
      "/api/setup/claim": () => new Response(null, { status: 204 }),
    });
    renderAt("/");
    expect(await screen.findByRole("heading", { name: "Recovery phrase" })).toBeTruthy();
    expect(screen.queryByText("Allod trusts the machine it runs on")).toBeNull();
    expect(extension).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem("allod.signer")!)).toEqual({ kind: "archipelago" });
  });

  it("sets up with Archipelago's derived phrase without showing new words", async () => {
    window.allodArchipelagoSigner = { getPublicKey: async () => pk, signEvent: async (t) => finalizeEvent(t, sk) };
    let sent: unknown;
    mockApi({
      "/api/info": () => ({
        ...info(false),
        deployment: { mode: "managed", platform: "archipelago", archipelago_signer_setup: true, archipelago_phrase: "node_seed" },
      }),
      "/api/setup/claim": () => new Response(null, { status: 204 }),
      "/api/setup": (init) => {
        sent = JSON.parse(String(init?.body));
        return { token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk };
      },
    });
    renderAt("/");
    const option = await screen.findByRole("radio", { name: /Use your Archipelago recovery phrase/ });
    expect(option.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: /Set up my node/ }));
    await waitFor(() => expect(sent).toEqual({ mode: "archipelago" }));
    expect(screen.queryByText(/Write down/i)).toBeNull();
  });

  it("has the owner back up a phrase Archipelago did not confirm as its own", async () => {
    window.allodArchipelagoSigner = { getPublicKey: async () => pk, signEvent: async (t) => finalizeEvent(t, sk) };
    mockApi({
      "/api/info": () => ({
        ...info(false),
        deployment: { mode: "managed", platform: "archipelago", archipelago_signer_setup: true, archipelago_phrase: "unconfirmed" },
      }),
      "/api/setup/claim": () => new Response(null, { status: 204 }),
      "/api/setup": () => ({
        token: "tok",
        expires_at: Math.floor(Date.now() / 1000) + 3600,
        pubkey: pk,
        recovery_phrase: "legal winner thank year wave sausage worth useful legal winner thank yellow",
      }),
    });
    renderAt("/");
    const option = await screen.findByRole("radio", { name: /Use the phrase Archipelago made for Allod/ });
    expect(option.getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByText(/nothing new to write down/)).toBeNull();
    expect(screen.queryByText(/Use your Archipelago recovery phrase/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Set up my node/ }));
    expect((await screen.findAllByText("sausage")).length).toBeGreaterThan(0);
  });

  it("lets the owner change a refused Archipelago identity", async () => {
    const selectIdentity = vi.fn(async () => {});
    window.archipelagoNostr = { selectIdentity };
    window.allodArchipelagoSigner = window.nostr;
    mockApi({
      "/api/info": () => ({
        ...info(false),
        deployment: { mode: "managed", platform: "archipelago", archipelago_signer_setup: true },
      }),
      "/api/setup/claim": () => new Response(null, { status: 204 }),
      "/api/setup": () =>
        new Response(JSON.stringify({ error: { code: "UNAUTHORIZED", message: "not authorized" } }), { status: 401 }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByRole("button", { name: /Create my node/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Choose another identity" }));
    expect(selectIdentity).toHaveBeenCalled();
    delete window.archipelagoNostr;
  });

  it("signs in with the Archipelago identity even when an extension holds window.nostr", async () => {
    const extension = vi.fn(async () => Promise.reject(new Error("extension asked")));
    window.nostr = { getPublicKey: extension, signEvent: extension };
    window.allodArchipelagoSigner = { getPublicKey: async () => pk, signEvent: async (t) => finalizeEvent(t, sk) };
    const login = vi.fn(() => new Response(JSON.stringify({ error: { code: "FORBIDDEN", message: "no" } }), { status: 403 }));
    mockApi({
      "/api/info": () => ({ ...info(true), deployment: { mode: "managed", platform: "archipelago" } }),
      "/api/auth/challenge": () => ({ challenge: "c" }),
      "/api/auth/login": login,
    });
    renderAt("/");
    expect(await screen.findByText("This Nostr key is not an owner of this node.")).toBeTruthy();
    expect(login).toHaveBeenCalledTimes(1);
    expect(extension).not.toHaveBeenCalled();
  });

  it("asks to sign in once set up", async () => {
    mockApi({ "/api/info": () => info(true) });
    renderAt("/");
    expect(await screen.findByRole("heading", { name: "Sign in" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Sidecar" }).getAttribute("href")).toBe("https://sidecar.top/");
    expect(screen.getByRole("link", { name: "Peridot" }).getAttribute("href")).toBe(
      "https://github.com/nogringo/peridot",
    );
    expect(screen.queryByRole("link", { name: "nsec.app" })).toBeNull();
  });

  it("asks only for the password of a key stored in this browser", async () => {
    const sk = generateSecretKey();
    saveLocalKey(sk, "correct horse");
    lockLocalKey();
    let signedBy = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/auth/challenge": () => ({ challenge: "challenge-1" }),
      "/api/auth/login": (init) => {
        const header = String((init?.headers as Record<string, string>)?.Authorization ?? "");
        signedBy = JSON.parse(atob(header.slice("Nostr ".length))).pubkey;
        return new Response(JSON.stringify({ error: { code: "FORBIDDEN", message: "not an owner" } }), { status: 403 });
      },
    });
    renderAt("/");
    expect(await screen.findByText("Welcome back. Enter the password of your key.")).toBeTruthy();
    expect(screen.getByText(nip19.npubEncode(getPublicKey(sk)).slice(0, 14), { exact: false })).toBeTruthy();
    // The other ways to sign in stay one click away, and the way back too.
    expect(screen.queryByText("Use extension")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Use another sign-in method" }));
    expect(await screen.findByText("Signer app")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to the key in this browser" }));

    const password = screen.getByLabelText("Password");
    fireEvent.change(password, { target: { value: "wrong password" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(await screen.findByText("Wrong password")).toBeTruthy();
    fireEvent.change(password, { target: { value: "correct horse" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(signedBy).toBe(getPublicKey(sk)));
    expect(await screen.findByText("This Nostr key is not an owner of this node.")).toBeTruthy();
  });

  it("asks to confirm with the signer app paired before, without pairing again", async () => {
    const signerSk = generateSecretKey();
    const pairing = { sk: bytesToHex(generateSecretKey()), remote: getPublicKey(signerSk), relays: [], enc: "nip44", pubkey: pk };
    // As after an expired session: the signer is still the chosen one.
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "bunker" }));
    localStorage.setItem("allod.remotesigner", JSON.stringify(pairing));
    let answer: ((e: Error) => void) | undefined;
    const signEvent = vi.spyOn(Nip46Client.prototype, "signEvent").mockImplementation(
      () => new Promise((_, reject) => (answer = reject)),
    );
    mockApi({
      "/api/info": () => info(true),
      "/api/auth/challenge": () => ({ challenge: "challenge-1" }),
    });
    renderAt("/");
    expect(await screen.findByText("Welcome back. Confirm the sign-in with your signer app.")).toBeTruthy();
    expect(screen.getByText(nip19.npubEncode(pk).slice(0, 14), { exact: false })).toBeTruthy();
    expect(screen.queryByText("Show QR code")).toBeNull();
    expect(signEvent).not.toHaveBeenCalled();

    // One click sends the request; cancelling goes back without an error.
    fireEvent.click(screen.getByRole("button", { name: "Continue with your signer app" }));
    expect(await screen.findByText("Approve the request in your signer app…")).toBeTruthy();
    await waitFor(() => expect(signEvent).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    answer!(new Error("closed"));
    expect(await screen.findByRole("button", { name: "Continue with your signer app" })).toBeTruthy();
    expect(screen.queryByText("Sign-in failed")).toBeNull();

    // The other ways stay one click away; forgetting the signer leaves only those.
    fireEvent.click(screen.getByRole("button", { name: "Use another sign-in method" }));
    expect(await screen.findByText("Show QR code")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to the signer you used before" }));
    fireEvent.click(screen.getByRole("button", { name: "Forget this signer" }));
    expect(await screen.findByText("Show QR code")).toBeTruthy();
    expect(localStorage.getItem("allod.remotesigner")).toBeNull();
    signEvent.mockRestore();
  });

  it("asks to confirm with the paired signer app after signing out", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    // Saved by an older version: the pairing inside the signer choice.
    localStorage.setItem(
      "allod.signer",
      JSON.stringify({ kind: "bunker", sk: bytesToHex(generateSecretKey()), remote: pk, relays: [], enc: "nip44" }),
    );
    const signEvent = vi
      .spyOn(Nip46Client.prototype, "signEvent")
      .mockImplementation(async (t) => finalizeEvent(t, sk));
    mockApi({
      "/api/info": () => info(true),
      "/api/auth/logout": () => null,
      "/api/auth/challenge": () => ({ challenge: "challenge-1" }),
      "/api/auth/login": () => ({ token: "t2", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByRole("button", { name: "Sign out" }));
    const go = await screen.findByRole("button", { name: "Continue with your signer app" });
    expect(signEvent).not.toHaveBeenCalled();
    fireEvent.click(go);
    expect(await screen.findByRole("button", { name: "Sign out" })).toBeTruthy();
    expect(signEvent).toHaveBeenCalledTimes(1);
    // The signature told whose key the signer holds.
    expect(JSON.parse(localStorage.getItem("allod.remotesigner")!).pubkey).toBe(pk);
    signEvent.mockRestore();
  });

  it("signs in directly after a signer is chosen", async () => {
    let challenge = "";
    let loginBody = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/auth/challenge": () => ({ challenge: "challenge-1" }),
      "/api/auth/login": (init) => {
        challenge = String((init?.headers as Record<string, string>)?.Authorization ?? "");
        loginBody = String(init?.body);
        return { token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk };
      },
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/setup/progress": () => ({ setup_completed: true, mode: "managed", seed_handoff: "done", credentials: { state: "done" } }),
      "/api/balances": () => ({
        lightning: { total_msat: 0, spendable_msat: 0, receivable_msat: 0 },
        onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
        accounts_total_msat: 0,
        main_spendable_msat: 0,
        in_flight_msat: 0,
      }),
      "/api/transactions": () => ({ items: [] }),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/auth/logout": () => null,
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Use extension"));
    expect(await screen.findByRole("heading", { name: "Main" })).toBeTruthy();
    expect(JSON.parse(loginBody)).toEqual({ challenge: "challenge-1" });
    expect(challenge.startsWith("Nostr ")).toBe(true);
    expect(screen.queryByText("Sign in")).toBeNull();

    // Signing out must stick: the restored extension signer must not log straight back in.
    fireEvent.click(screen.getByRole("button", { name: "Sign out" }));
    expect(await screen.findByText("Use extension")).toBeTruthy();
    expect(screen.queryByRole("heading", { name: "Main" })).toBeNull();
    fireEvent.click(screen.getByText("Use extension"));
    expect(await screen.findByRole("heading", { name: "Main" })).toBeTruthy();
  });

  it("shows what is locked as channel reserve, on Home and in each channel", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const balances = {
      lightning: { total_msat: 6_000_000, spendable_msat: 5_000_000, receivable_msat: 5_000_000, reserve_msat: 1_000_000, counterparty_reserve_msat: 1_000_000 },
      onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
      accounts_total_msat: 0,
      main_spendable_msat: 5_000_000,
      in_flight_msat: 0,
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/balances": () => balances,
      "/api/transactions": () => ({ items: [] }),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "bitcoin", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: {} }),
      "/api/channels": () => [
        {
          channel_id: "ab".repeat(32),
          user_channel_id: "jit",
          counterparty_node_id: "03" + "cd".repeat(32),
          capacity_sat: 12_660,
          outbound_capacity_msat: 5_000_000,
          inbound_capacity_msat: 5_000_000,
          is_outbound: false,
          is_channel_ready: true,
          is_usable: true,
          is_announced: false,
          reserve_sat: 1_000,
          counterparty_reserve_sat: 1_000,
        },
      ],
    });
    renderAt("/");
    expect(await screen.findByText(/Locked as channel reserve/)).toBeTruthy();
    expect(screen.getAllByText("5,000")).toHaveLength(2); // Main and Can receive
    expect(screen.queryByText("6,000")).toBeNull();
    cleanup();
    renderAt("/node/channels");
    // One row: who, type, status, capacity, and what it can send and receive.
    expect(await screen.findByRole("img", { name: "Can send 5,000, can receive 5,000" })).toBeTruthy();
    expect(screen.getByText("Active")).toBeTruthy();
    expect(screen.getByText("Private")).toBeTruthy();
    // The row's two ends, inside the bar.
    const bar = screen.getByRole("img", { name: "Can send 5,000, can receive 5,000" });
    expect(within(bar.parentElement!).getAllByText("5,000 sats").length).toBeGreaterThanOrEqual(2);
    // The rest in the details: reserves, and what is neither side's, the anchors paid by the
    // peer that opened the channel.
    const details = screen.getByRole("button", { name: "Details" });
    expect(details.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(details);
    const panel = document.getElementById(details.getAttribute("aria-controls")!)!;
    expect(panel.hidden).toBe(false);
    const legend = within(panel).getByRole("list", { name: "What the bar shows" });
    expect(legend.textContent).toContain("1,000 sats your reserve");
    expect(legend.textContent).toContain("1,000 sats their reserve");
    expect(legend.textContent).toContain("660 sats anchors");
    // What reserves and anchors are, and who paid the anchors, sits in the tip by the legend.
    const tip = within(panel).getByRole("button", { name: "About: On the bar" });
    expect(document.getElementById(tip.getAttribute("aria-describedby")!)!.textContent).toMatch(/330 sats, paid by the peer as the opener/);
  });

  it("splices a channel whose peer supports it, in sats only", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const posts: { path: string; body: unknown }[] = [];
    const feeUpdates: unknown[] = [];
    const channel = (id: string, splicing: boolean) => ({
      channel_id: id.repeat(64).slice(0, 64),
      user_channel_id: id,
      counterparty_node_id: "03" + "cd".repeat(32),
      capacity_sat: splicing ? 12_000 : 48_000,
      outbound_capacity_msat: 5_000_000,
      inbound_capacity_msat: 5_000_000,
      is_outbound: false,
      is_channel_ready: true,
      is_usable: true,
      is_announced: !splicing,
      reserve_sat: 1_000,
      counterparty_reserve_sat: 1_000,
      counterparty_supports_splicing: splicing,
      alias: splicing ? "Stable Channels" : undefined,
      fee_base_msat: 1_000,
      fee_ppm: 250,
      counterparty_fee_base_msat: splicing ? null : 0,
      counterparty_fee_ppm: splicing ? null : 1_000,
      fundings: [
        { txid: "aa".repeat(32), kind: "open", seen_at: 1 },
        { txid: "bb".repeat(32), kind: "splice", seen_at: 2, direction: "out", capacity_sat: 9_000, change_sat: -3_000 },
      ],
    });
    const splice = (path: string) => (init?: RequestInit) => {
      posts.push({ path, body: JSON.parse(String(init?.body)) });
      return new Response(null, { status: 202 });
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/fiat/rate": () => ({ currency: "EUR", btc_price: 90_000 }),
      "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "bitcoin", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: { splicing: true } }),
      "/api/balances": () => ({
        lightning: { total_msat: 6_000_000, spendable_msat: 5_000_000, receivable_msat: 5_000_000 },
        onchain: { total_sat: 50_000, spendable_sat: 50_000, reserved_sat: 0, pending_from_closures_sat: 0 },
        accounts_total_msat: 0,
        main_spendable_msat: 6_000_000,
        in_flight_msat: 0,
      }),
      "/api/channels": () => [channel("a", true), channel("b", false)],
      "/api/channels/a/splice-in": splice("in"),
      "/api/channels/a/splice-out": splice("out"),
      "/api/channels/a/splice-bump": splice("bump"),
      "/api/channels/b": (init) => {
        feeUpdates.push(JSON.parse(String(init?.body)));
        return new Response(null, { status: 204 });
      },
      "/api/fees": () => ({ source: "bitcoind", available: true, missing: [], targets: [{ blocks: 12, sat_per_vb: 3 }] }),
    });
    renderAt("/node/channels");
    // Actions live in each channel's "…" menu; only the peer that supports splicing offers
    // it, and a private channel has no routing fees to set.
    const menus = await screen.findAllByRole("button", { name: /^Channel actions/ });
    expect(menus).toHaveLength(2);
    fireEvent.click(menus[0]!);
    expect(screen.getByRole("menuitem", { name: "Splice in" })).toBeTruthy();
    expect(screen.queryByRole("menuitem", { name: "Routing fees" })).toBeNull();
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.click(menus[1]!);
    expect(screen.queryByRole("menuitem", { name: "Splice in" })).toBeNull();
    // The public one does route payments: its fees can be set, and are shown.
    expect(screen.getByRole("menuitem", { name: "Routing fees" })).toBeTruthy();
    expect(screen.getByRole("menuitem", { name: "Close channel" })).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    // With an alias, its pubkey is under Details, not next to the name.
    expect(screen.getAllByText("Stable Channels")[0]!.closest("a, span")).toBeTruthy();
    expect(screen.getAllByText("03" + "cd".repeat(32)).length).toBe(2);
    // Only the public channel shows your routing fee, inside its details (not on the row), and
    // opens its editor from there.
    expect(screen.queryByRole("button", { name: /^Edit your routing fee/ })).toBeNull();
    const fee = screen.getByRole("button", { name: "Edit your routing fee: 1,000 msat + 250 ppm", hidden: true });
    expect(screen.getAllByRole("button", { name: /^Edit your routing fee/, hidden: true })).toHaveLength(1);
    expect(fee.closest("[hidden]")).toBeTruthy();
    expect(screen.getAllByText("Your routing fee")).toHaveLength(1);
    expect(screen.getByText(/26 sats on a 100,000 sats payment/).getAttribute("role")).toBe("tooltip");
    // The peer's own fee to reach you, with a note that your own payments never pay it.
    const theirs = screen.getByRole("button", { name: "About: Their fee to reach you", hidden: true });
    expect(screen.getAllByText("0 msat + 1,000 ppm")).toHaveLength(1);
    expect(document.getElementById(theirs.getAttribute("aria-describedby")!)!.textContent).toMatch(
      /100 sats on a 100,000 sats payment\. Payments you send from your node never pay it/,
    );
    fireEvent.click(fee);
    const feeDialog = screen.getByRole("dialog", { name: "Routing fee" });
    const save = within(feeDialog).getByRole("button", { name: "Save" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(within(feeDialog).getByLabelText(/^Rate \(ppm\)/), { target: { value: "1000" } });
    expect(feeDialog.textContent).toContain("pays you 101 sats");
    fireEvent.change(within(feeDialog).getByLabelText(/^Base fee/), { target: { value: "1.5" } });
    expect(save.disabled).toBe(true);
    fireEvent.change(within(feeDialog).getByLabelText(/^Base fee/), { target: { value: "0" } });
    fireEvent.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Routing fee" })).toBeNull());
    expect(feeUpdates).toEqual([{ counterparty: "03" + "cd".repeat(32), fee_base_msat: 0, fee_ppm: 1000 }]);
    // Bars are all full width until asked to follow capacity; the choice stays in this browser.
    const widths = () => screen.getAllByTestId("channel-bar").map((b) => within(b).getByRole("img").style.width);
    const scale = screen.getByRole("switch", { name: "Bars sized by capacity" });
    expect(widths()).toEqual(["100%", "100%"]);
    fireEvent.click(scale);
    expect(widths()).toEqual(["25%", "100%"]);
    expect(localStorage.getItem("allod.channels.proportional-bars")).toBe("1");
    fireEvent.click(scale);
    expect(widths()).toEqual(["100%", "100%"]);
    expect(localStorage.getItem("allod.channels.proportional-bars")).toBeNull();
    // A click on the bar opens the channel's details, and another closes them.
    const firstBar = screen.getAllByTestId("channel-bar")[0]!;
    fireEvent.click(firstBar);
    expect(screen.getAllByRole("button", { name: "Details" })[0]!.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(firstBar);
    expect(screen.getAllByRole("button", { name: "Details" })[0]!.getAttribute("aria-expanded")).toBe("false");
    // Each channel's opening and splice transactions, linked to the explorer, under Details.
    expect(screen.queryByRole("link", { name: "aaaaaaaa…aaaaaa" })).toBeNull();
    for (const d of screen.getAllByRole("button", { name: "Details" })) fireEvent.click(d);
    expect(screen.getAllByRole("button", { name: "Details" })[0]!.getAttribute("aria-expanded")).toBe("true");
    const opened = screen.getAllByRole("link", { name: "aaaaaaaa…aaaaaa" })[0]!;
    expect(opened.getAttribute("href")).toBe(`https://mempool.space/tx/${"aa".repeat(32)}`);
    expect(screen.getAllByText(/Splice out −3,000 sats/).length).toBe(2);
    expect(screen.queryByText(/Spliced in/)).toBeNull();
    // The peer that supports splicing is marked, with an explanation on hover.
    const mark = screen.getAllByRole("button", { name: "Supports splicing" });
    expect(mark).toHaveLength(1);
    expect(document.getElementById(mark[0]!.getAttribute("aria-describedby")!)!.textContent).toMatch(/without closing it/);
    // Sats only: no fiat value on the channels page.
    expect(screen.queryByText(/≈/)).toBeNull();
    const openAction = (name: string) => {
      fireEvent.click(screen.getAllByRole("button", { name: /^Channel actions/ })[0]!);
      fireEvent.click(screen.getByRole("menuitem", { name }));
    };
    openAction("Splice out");
    const dialog = screen.getByRole("dialog", { name: "Splice out" });
    // The rate the node will use, which cannot be chosen.
    expect(await within(dialog).findByText("about 3.0 sat/vB")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText(/^Amount/), { target: { value: "6000" } });
    expect(within(dialog).getByText("More than is available.")).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText(/^Amount/), { target: { value: "3000" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Splice out" }));
    expect(await screen.findByText("Splice out started")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    // Splice in: the limit leaves room for the fee (300 vB at 3 sat/vB), or use all.
    openAction("Splice in");
    const inDialog = screen.getByRole("dialog", { name: "Splice in" });
    expect(within(inDialog).getByText(/Up to about 49,100 sats/)).toBeTruthy();
    fireEvent.change(within(inDialog).getByLabelText(/^Amount/), { target: { value: "50000" } });
    expect(within(inDialog).getByText("More than is available.")).toBeTruthy();
    fireEvent.click(within(inDialog).getByLabelText(/^Use all/));
    fireEvent.click(within(inDialog).getByRole("button", { name: "Splice in" }));
    expect(await screen.findByText("Splice in started")).toBeTruthy();
    expect(posts).toEqual([
      { path: "out", body: { counterparty: "03" + "cd".repeat(32), amount_sat: 3000 } },
      { path: "in", body: { counterparty: "03" + "cd".repeat(32), all: true } },
    ]);
    // The newest splice is not the funding yet: it is confirming, and can be sped up.
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.getAllByText("splice confirming").length).toBe(2);
    fireEvent.click(screen.getAllByRole("button", { name: "Speed up" })[0]!);
    expect(await screen.findByText(/A higher-fee replacement was sent/)).toBeTruthy();
    expect(posts[2]).toEqual({ path: "bump", body: { counterparty: "03" + "cd".repeat(32) } });
  });

  it("shows a channel waiting for cooperative close as closing", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/fiat/rate": () => ({ currency: "EUR", btc_price: 90_000 }),
      "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "bitcoin", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: {} }),
      "/api/balances": () => ({ lightning: { total_msat: 0, spendable_msat: 0, receivable_msat: 0 }, onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 }, accounts_total_msat: 0, main_spendable_msat: 0, in_flight_msat: 0 }),
      "/api/channels": () => [{
        channel_id: "aa".repeat(32), user_channel_id: "closing", counterparty_node_id: "03" + "bb".repeat(32),
        capacity_sat: 10_000, outbound_capacity_msat: 0, inbound_capacity_msat: 0, is_outbound: true,
        is_channel_ready: false, is_usable: false, is_announced: false, confirmations: 9, confirmations_required: 6,
      }],
    });
    renderAt("/node/channels");
    expect(await screen.findByText("Closing")).toBeTruthy();
    expect(screen.queryByText("Opening, 9 of 6")).toBeNull();
  });

  it("links on-chain transactions to mempool.space", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const txid = "f0".repeat(32);
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/balances": () => ({
        lightning: { total_msat: 0, spendable_msat: 0, receivable_msat: 0 },
        onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
        accounts_total_msat: 0,
        main_spendable_msat: 0,
        in_flight_msat: 0,
      }),
      "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "signet", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: {} }),
      "/api/onchain/transactions": () => [
        { id: "p1", direction: "inbound", status: "succeeded", amount_msat: 1_000_000, updated_at: 0, kind: { type: "onchain", txid, confirmed_height: 5 } },
        { id: "p2", direction: "outbound", status: "succeeded", amount_msat: 2_000_000, fee_msat: 150_000, updated_at: 0, kind: { type: "onchain", txid: "ab".repeat(32), confirmed_height: 5 } },
      ],
    });
    renderAt("/node/onchain");
    const link = await screen.findByRole("link", { name: /f0f0f0/ });
    expect(link.getAttribute("href")).toBe(`https://mempool.space/signet/tx/${txid}`);
    expect(link.getAttribute("title")).toBe(txid);
    // A send's total includes its fee.
    expect(screen.getByText(`-${(2150).toLocaleString()}`, { exact: false })).toBeTruthy();
    expect(screen.getByText(/includes 150 sats fee/)).toBeTruthy();
  });

  it("shows the node once signed in", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({
        status: "ok",
        db: { ok: true },
        ldk_server: { ok: true },
        node: { pubkey: "02ab".repeat(16), block_height: 321, block_hash: "00" },
      }),
      "/api/setup/progress": () => ({ setup_completed: true, mode: "managed", seed_handoff: "done", credentials: { state: "done" } }),
      "/api/balances": () => ({
        lightning: { total_msat: 5_000_000, spendable_msat: 4_000_000, receivable_msat: 1_000_000 },
        onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
        accounts_total_msat: 0,
        main_spendable_msat: 4_321_000,
        in_flight_msat: 0,
      }),
      "/api/transactions": () => ({ items: [] }),
      "/api/settings": () => ({ fiat_currency: null }),
      "/api/profiles": () => [{ pubkey: pk, name: "Satoshi", picture: "https://example.com/s.png", targets: [] }],
    });
    renderAt("/");
    // The owner's Nostr name and picture, not the npub.
    expect(await screen.findByText("Satoshi")).toBeTruthy();
    expect(document.querySelector('img[src="https://example.com/s.png"]')).toBeTruthy();
    expect(await screen.findByText("Node running")).toBeTruthy();
    expect(await screen.findByText(/4,321/)).toBeTruthy();
    expect(screen.getByRole("link", { name: /Send/ })).toBeTruthy();
    expect(screen.getAllByText("Accounts").length).toBeGreaterThan(0);
  });
});

describe("fee estimates", () => {
  const node = {
    pubkey: "02ab".repeat(16),
    alias: "allod",
    network: "bitcoin",
    block_height: 973_789,
    block_hash: "00",
    version: "0.1.0",
    lightning_synced_at: 1,
    listening_addresses: [],
    announcement_addresses: [],
    node_uris: [],
    capabilities: {},
  };
  const target = (blocks: number, sat_per_vb: number | null) => ({ blocks, sat_per_vb });

  it("shows the rates and warns while targets are missing", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": () => ({
        source: "bitcoind",
        available: false,
        targets: [target(2, 1.5), target(6, null), target(12, null), target(144, null), target(1008, null)],
        missing: [6, 12, 144, 1008],
        error: null,
      }),
    });
    renderAt("/node");
    expect(await screen.findByText("Fee estimates")).toBeTruthy();
    expect(await screen.findByText("1.5")).toBeTruthy();
    expect(screen.getByText("Fee estimates are still missing")).toBeTruthy();
    expect(screen.getAllByText("no estimate")).toHaveLength(4);
  });

  it("says nothing about fees without a bundled bitcoind", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": () => ({ source: null, available: false, targets: [], missing: [] }),
      "/api/node/bitcoind": () => ({ source: null }),
    });
    renderAt("/node");
    expect(await screen.findByText("allod")).toBeTruthy();
    expect(screen.queryByText("Fee estimates")).toBeNull();
    expect(screen.queryByText("Bitcoin node")).toBeNull();
  });

  it("shows Esplora chain source and Lightning sync figures on the node page", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => ({ ...node, block_height: 935_400, onchain_synced_at: Math.floor(Date.now() / 1000) - 60 }),
      "/api/fees": () => ({ source: "esplora", available: true, targets: [target(1, 8.5), target(2, 7), target(6, 4), target(12, 2.5), target(144, 1.2), target(1008, 0.9)], missing: [] }),
      "/api/node/bitcoind": () => ({ source: null }),
      "/api/settings/chain-source": () => ({
        active: { mode: "esplora", kind: "esplora", url: "https://esplora.example/api" },
      }),
    });
    renderAt("/node");
    expect(await screen.findByText("Esplora server")).toBeTruthy();
    expect(screen.getByText("https://esplora.example/api")).toBeTruthy();
    expect(screen.getByText("935,400")).toBeTruthy();
    expect(screen.getByText("Fee estimates")).toBeTruthy();
    expect(screen.getByText("8.5")).toBeTruthy();
    expect(screen.queryByText("Bitcoin node")).toBeNull();
  });

  const bitcoind = (extra: Record<string, unknown> = {}) => ({
    source: "bitcoind",
    updated_at: Math.floor(Date.now() / 1000),
    version: 310100,
    subversion: "/Satoshi:31.1.0/",
    chain: "main",
    blocks: 935_400,
    headers: 935_400,
    best_block_time: Math.floor(Date.now() / 1000) - 300,
    verification_progress: 0.99999,
    initial_block_download: false,
    size_on_disk: 12 * 1024 ** 3,
    pruned: true,
    prune_height: 930_000,
    uptime: 7200,
    peers: { total: 10, inbound: 0, outbound: 10, network_active: true, reachable: ["ipv4"] },
    mempool: { loaded: true, transactions: 1200, vbytes: 500_000, usage: 3 * 1024 ** 2, max: 300 * 1024 ** 2, min_fee_sat_vb: 1, total_fee_sat: 1000 },
    relay_fee_sat_vb: 1,
    background_validation: null,
    warnings: [],
    errors: {},
    ...extra,
  });
  const allFees = () => ({
    source: "bitcoind",
    available: true,
    targets: [target(2, 12), target(6, 8), target(12, 5), target(144, 2), target(1008, 1)],
    missing: [],
    error: null,
  });

  it("shows Allod's own layer on top of the node page", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true, detail: "sqlite" }, ldk_server: { ok: true } }),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () => ({ source: null }),
      "/api/apps": () => [
        { id: 1, name: "Damus", last_used_at: now - 600, expires_at: null },
        { id: 2, name: "Old", last_used_at: null, expires_at: now - 10 },
      ],
      "/api/accounts/summary": () => ({ count: 3, total_balance_msat: 152_000_000 }),
      "/api/ledger/check": () => ({ ok: true, problems: [] }),
      "/api/domains": () => ({ domains: [{ id: 1, name: "example.org", live: true, addresses: [{}, {}] }] }),
      "/api/nip05": () => ({ names: [{}] }),
      // Third-party names count too, not only addresses on own domains.
      "/api/public-name": () => ({
        status: { errors: [], synced_at: now },
        twelve_cash: [],
        clank: [],
        alby: [],
        zeus: { address: "me@zeuspay.com", target: "main", verified: false },
      }),
      "/api/prism/failures": () => ({ failed_count: 2, failed_msat: 21_000_000, addresses: [] }),
      "/api/backup": () => ({ verified: false }),
      "/api/allod/status": () => ({
        relays: {
          configured: ["wss://relay.one", "wss://relay.two"],
          states: {
            updated_at: now,
            relays: [
              { url: "wss://relay.one", connected: true, status: "connected", connected_at: now - 3600 },
              { url: "wss://relay.two", connected: false, status: "disconnected", connected_at: null },
            ],
          },
        },
        activity: {
          since: now - 86400,
          received: { count: 3, msat: 21_000_000, fee_msat: 0 },
          sent: { count: 2, msat: 5_000_000, fee_msat: 4_000 },
          failed_sends: 1,
        },
        held_invoices: { count: 1, msat: 30_000_000, next_deadline: 977_100 },
        push: { devices: 3, failing: 0, last_success_at: now - 7200, via_connections: 1 },
        database: { backend: "sqlite", size_bytes: 12_900_000, litestream: true },
      }),
    });
    renderAt("/node");
    expect(await screen.findByText("Allod")).toBeTruthy();
    expect(await screen.findByText("1/2 connected")).toBeTruthy();
    expect(screen.getByText("down: relay.two")).toBeTruthy();
    expect(screen.getByText("5 payments")).toBeTruthy();
    expect(screen.getByText(/1 failed/)).toBeTruthy(); // next to what went out
    expect(screen.getByText("3 devices")).toBeTruthy();
    expect(screen.getByText("last sent 2 h ago · 1 via a connection")).toBeTruthy();
    expect(screen.getByText("12.3 MiB")).toBeTruthy();
    expect(screen.getByText("SQLite · replicated by Litestream")).toBeTruthy();
    expect(screen.getByText("1 hold invoice waiting to be settled")).toBeTruthy();
    expect(screen.getByText(/before block 977,100/)).toBeTruthy();
    expect(await screen.findByText("1 used today · 1 expired")).toBeTruthy();
    expect(await screen.findByText("Balanced")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Allod v0.1.0" }).parentElement!.textContent).toBe("Allod v0.1.0 · Docker");
    expect(await screen.findByText(/live · 1 Nostr name$/)).toBeTruthy();
    // Two on example.org and one on ZEUS Pay.
    const addresses = screen.getByText("Lightning addresses").closest("a")!;
    expect(within(addresses).getByText("3")).toBeTruthy();
    expect(await screen.findByText("2 prism payouts failed")).toBeTruthy();
    expect(await screen.findByText("Recovery phrase not checked")).toBeTruthy();
    // The Lightning node below it: its alias and ID in a row, no avatar.
    expect(screen.getByText("Lightning node")).toBeTruthy();
    expect(screen.getByText("Node ID")).toBeTruthy();
  });

  it("shows Bitcoin Core's status and background validation after a fast sync", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({
          background_validation: {
            active: true,
            complete: false,
            blocks: 599_915,
            target_height: 935_000,
            transactions: 466_098_142,
            target_transactions: 1_305_397_408,
            progress: 466_098_142 / 1_305_397_408,
            progress_basis: "transactions",
            tx_per_sec: 2_400,
            eta_secs: 5 * 3600 + 20 * 60,
          },
          warnings: ["Clock skew detected"],
        }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin node")).toBeTruthy();
    expect(await screen.findByText("Background validation")).toBeTruthy();
    // By transactions (35.7%), not by blocks (64.2%).
    expect(screen.getByText("35.7%")).toBeTruthy();
    expect(screen.getByText("block 599,915 / 935,000")).toBeTruthy();
    expect(screen.getByText("466.1 M / 1,305.4 M transactions")).toBeTruthy();
    expect(screen.getByText("about 5 h 20 min left")).toBeTruthy();
    expect(screen.getByText(/2,400 transactions\/s/)).toBeTruthy();
    expect(screen.getByText("Validating history")).toBeTruthy();
    expect(screen.getByText("Bitcoin Core 31.1 · mainnet · pruned")).toBeTruthy();
    expect(screen.getByText("Clock skew detected")).toBeTruthy();
    expect(await screen.findByText("Fee estimates")).toBeTruthy();
    expect(screen.getByText("Mempool & blocks")).toBeTruthy();
    expect(screen.getByText("1,200 tx")).toBeTruthy();
    expect(screen.getByText("1,000 sats")).toBeTruthy();
    // The fee boxes start at the mempool's entry floor.
    expect(await screen.findByText("No priority")).toBeTruthy();
    expect(screen.getByText("High priority")).toBeTruthy();
    expect(screen.getByText("~20 min · 2 blocks")).toBeTruthy();
    expect(screen.getByText("12")).toBeTruthy();
  });

  it("draws projected mempool blocks next to the mined ones", async () => {
    const now = Math.floor(Date.now() / 1000);
    setSession({ token: "t", expires_at: now + 3600, pubkey: pk });
    const mined = (height: number, ago: number) => ({
      height, hash: `h${height}`, time: now - ago, txs: 4120, size: 1_763_679, vsize: 997_944,
      fee_sat: 1_009_430, min_rate: 0, median_rate: 1, max_rate: 20, percentiles: [0, 0, 1, 1, 1],
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({
          mempool_blocks: [
            { vsize: 998_000, fee_sat: 868_344, min_rate: 0.12, median_rate: 1.21, max_rate: 30.2, count: 1 },
            { vsize: 999_000, fee_sat: 120_213, min_rate: 0.12, median_rate: 0.12, max_rate: 0.13, count: 1 },
            { vsize: 2_950_000, fee_sat: 315_000, min_rate: 0.1, median_rate: 0.1, max_rate: 0.11, count: 3 },
          ],
          recent_blocks: [mined(976_961, 300), mined(976_960, 900)],
        }),
    });
    renderAt("/node");
    expect(await screen.findByLabelText("Mempool blocks")).toBeTruthy();
    expect(screen.getByText("next block")).toBeTruthy();
    expect(screen.getByText("~1.2")).toBeTruthy();
    expect(screen.getByText("0.12 – 30")).toBeTruthy();
    expect(screen.getByText("+3 blocks")).toBeTruthy();
    expect(screen.getByText("~10 min · 1 block")).toBeTruthy();
    // The next block is not full, so its cutoff (0.12) is below bitcoind's estimates.
    expect(within(screen.getByText("High priority").closest("li")!).getByText("12")).toBeTruthy();
    expect(screen.getByText("976,961")).toBeTruthy();
    expect(screen.getByText("15 min ago")).toBeTruthy();
    expect(screen.getAllByText("4,120 tx")).toHaveLength(2);
  });

  it("names the node software from its user agent (Bitcoin Knots)", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () => bitcoind({ version: 290300, subversion: "/Satoshi:29.3.0/Knots:20251110/" }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Knots 29.3.knots20251110 · mainnet · pruned")).toBeTruthy();
  });

  it("flags a full mempool that evicts its cheapest transactions", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({
          mempool: { loaded: true, transactions: 90_000, vbytes: 40_000_000, usage: 300 * 1024 ** 2, max: 300 * 1024 ** 2, min_fee_sat_vb: 3.2, total_fee_sat: 5_000_000 },
        }),
    });
    renderAt("/node");
    expect(await screen.findByText("full · evicting cheapest")).toBeTruthy();
    expect(screen.getByText("≈ 40 blocks")).toBeTruthy();
    expect(screen.getAllByText("3.2 sat/vB").length).toBeGreaterThan(0);
  });

  it("says when Bitcoin Core is too busy to answer and takes the tip from the Lightning node", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({
          updated_at: now - 600,
          // Ten minutes without an answer; the server took ldk-server's newer tip (no time).
          best_block_time: null,
          blocks: 977_183,
          tip_source: "ldk-server",
        }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Core is busy")).toBeTruthy();
    expect(screen.getByText("Busy")).toBeTruthy();
    expect(screen.getByText("977,183")).toBeTruthy();
    expect(screen.getByText("from the Lightning node")).toBeTruthy();
    expect(screen.queryByText("Tip behind")).toBeNull();
  });

  it("shows the live tip from bitcoind's log while its chain figures are old", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      // Twenty minutes without a chain answer, but the log saw a newer block 30 s ago.
      "/api/node/bitcoind": () =>
        bitcoind({
          updated_at: now - 1200,
          blocks: 977_352,
          best_block_hash: null,
          best_block_time: null,
          tip_source: "log",
          tip_live: true,
          tip_seen_at: now - 30,
        }),
    });
    renderAt("/node");
    expect(await screen.findByText("977,352")).toBeTruthy();
    expect(screen.getByText("live from bitcoind's log")).toBeTruthy();
    expect(screen.getByText("just now")).toBeTruthy();
    expect(screen.queryByText("Busy")).toBeNull();
    expect(screen.queryByText("Bitcoin Core is busy")).toBeNull();
    expect(screen.getByText(/figures from 20 min ago/)).toBeTruthy();
  });

  it("keeps Bitcoin Core's badge calm when its figures are a few minutes old but current", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      // Five minutes old, and ldk-server knows no newer block.
      "/api/node/bitcoind": () => bitcoind({ updated_at: now - 300 }),
    });
    renderAt("/node");
    expect(await screen.findByText(/figures from 5 min ago/)).toBeTruthy();
    expect(screen.queryByText("Busy")).toBeNull();
    expect(screen.queryByText("Bitcoin Core is busy")).toBeNull();
  });

  it("shows Bitcoin Core as busy, not down, before its first chain answer", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      // Allod just started while a UTXO scan holds bitcoind's chain lock: only the tip
      // from ldk-server and the mempool so far.
      "/api/node/bitcoind": () => ({
        source: "bitcoind",
        chain_pending: true,
        blocks: 977_198,
        best_block_hash: "00ab",
        best_block_time: null,
        tip_source: "ldk-server",
        mempool: { transactions: 5 },
      }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Core is busy")).toBeTruthy();
    expect(screen.getByText(/has not reported its chain figures yet/)).toBeTruthy();
    expect(screen.getByText("Busy")).toBeTruthy();
    expect(screen.getByText("977,198")).toBeTruthy();
    expect(screen.queryByText("Bitcoin Core does not answer")).toBeNull();
    expect(screen.queryByText(/Syncing/)).toBeNull();
  });

  it("takes Bitcoin Core's state from its log before its first chain answer", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      // Background validation holds bitcoind's chain lock right after a restart; its log
      // still gives the tip and the sync state.
      "/api/node/bitcoind": () => ({
        source: "bitcoind",
        chain_pending: true,
        tip_live: true,
        tip_source: "log",
        tip_seen_at: now - 20,
        blocks: 977_512,
        best_block_hash: null,
        best_block_time: now - 600,
        initial_block_download: false,
        verification_progress: 0.99999,
        background_validation: { active: true, complete: false, blocks: 642_000 },
        peers: { total: 8 },
        uptime: 600,
        mempool: { transactions: 5 },
      }),
    });
    renderAt("/node");
    expect(await screen.findByText("Validating history")).toBeTruthy();
    expect(screen.getByText("977,512")).toBeTruthy();
    expect(screen.getByText("live from bitcoind's log")).toBeTruthy();
    expect(screen.getByText("10 min ago")).toBeTruthy();
    expect(screen.getByText(/other figures once bitcoind answers/)).toBeTruthy();
    expect(screen.queryByText("Busy")).toBeNull();
    expect(screen.queryByText("Bitcoin Core is busy")).toBeNull();
  });

  it("folds the Node page's cards to a brief, and remembers each one", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    for (const id of NODE_CARDS) localStorage.removeItem(`allod.card.${id}`);
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({ peers: { total: 0, inbound: 0, outbound: 0, network_active: true, reachable: [] } }),
    });
    renderAt("/node");
    const bitcoin = await screen.findByRole("button", { name: "Bitcoin node" });
    expect(bitcoin.getAttribute("aria-expanded")).toBe("false");
    // Closed: the badge and a few figures, not the details.
    expect(await screen.findByText("No peers")).toBeTruthy();
    expect(screen.getByText("Last block")).toBeTruthy();
    expect(screen.queryByText("Bitcoin Core has no peers")).toBeNull();
    expect(screen.getByRole("button", { name: "Lightning node" }).getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(bitcoin);
    expect(await screen.findByText("Bitcoin Core has no peers")).toBeTruthy();
    expect(localStorage.getItem("allod.card.node.bitcoin")).toBe("open");
    // A reload keeps it open; the others stay closed.
    cleanup();
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Core has no peers")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Allod" }).getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(screen.getByRole("button", { name: "Bitcoin node" }));
    expect(localStorage.getItem("allod.card.node.bitcoin")).toBe("closed");
  });

  it("sums up the closed cards: the Lightning node's state, Bitcoin's fees, no versions", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    for (const id of NODE_CARDS) localStorage.removeItem(`allod.card.${id}`);
    mockApi({
      "/api/info": () => info(true),
      // Two blocks under bitcoind's tip.
      "/api/node": () => ({ ...node, block_height: 935_398 }),
      "/api/fees": allFees,
      "/api/node/bitcoind": () => bitcoind(),
      "/api/peers": () => [
        { node_id: "02aa", address: "a:9735", is_persisted: true, is_connected: true },
        { node_id: "02bb", address: "b:9735", is_persisted: true, is_connected: false },
      ],
    });
    renderAt("/node");
    expect(await screen.findByText("2 blocks behind")).toBeTruthy();
    expect(screen.queryByText("Syncing")).toBeNull();
    // The on-chain balance, linked to the on-chain page.
    const onchain = screen.getAllByText("On-chain").find((e) => e.tagName === "DT")!;
    expect(onchain.closest("a")?.getAttribute("href")).toBe("/node/onchain");
    // No channels: 0, not a dash.
    const channels = screen.getAllByText("Channels").find((e) => e.tagName === "DT")!;
    expect(within(channels.parentElement!).getByText("0")).toBeTruthy();
    // Lightning peers: connected / saved, closed and open.
    expect(await screen.findByText("1 / 2")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Lightning node" }));
    expect(await screen.findByText("connected / saved")).toBeTruthy();
    expect(screen.getByRole("link", { name: "1 / 2" }).getAttribute("href")).toBe("/node/peers");
    fireEvent.click(screen.getByRole("button", { name: "Lightning node" }));
    expect(await screen.findByText("Fee rate (sat/vB)")).toBeTruthy();
    // Cheapest first, as in the open card.
    const fees = screen.getByText("Fee rate (sat/vB)").parentElement!.textContent!;
    expect(fees.indexOf("Low")).toBeLessThan(fees.indexOf("Medium"));
    expect(fees.indexOf("Medium")).toBeLessThan(fees.indexOf("High"));
    // Figures link to where they are managed.
    const peers = screen.getAllByText("Peers").find((e) => e.tagName === "DT")!;
    expect(peers.closest("a")?.getAttribute("href")).toBe("/node/peers");
    expect(screen.queryByText(/Bitcoin Core 2\d/)).toBeNull();
    expect(screen.queryByLabelText("Software")).toBeNull();
  });

  it("reconnects an offline peer at its saved address", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const posts: unknown[] = [];
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/peers": (init) => {
        if (init?.method === "POST") {
          posts.push(JSON.parse(String(init.body)));
          return new Response(null, { status: 201 });
        }
        return [
          { node_id: "02aa", address: "a.example:9735", is_persisted: true, is_connected: true },
          { node_id: "02bb", address: "b.example:9735", is_persisted: true, is_connected: false },
        ];
      },
    });
    renderAt("/node/peers");
    // Only the offline one offers it.
    const button = await screen.findByRole("button", { name: "Reconnect" });
    expect(screen.getAllByRole("button", { name: "Reconnect" })).toHaveLength(1);
    fireEvent.click(button);
    await waitFor(() => expect(posts).toEqual([{ pubkey: "02bb", address: "b.example:9735", persist: true }]));
  });

  it("confirms peer disconnection and warns about its open channels", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let deletes = 0;
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/peers": () => [{ node_id: "02aa", address: "a.example:9735", is_persisted: true, is_connected: true }],
      "/api/channels": () => [
        { counterparty_node_id: "02aa" },
        { counterparty_node_id: "02bb" },
      ],
      "/api/peers/02aa": (init) => {
        if (init?.method === "DELETE") deletes++;
        return new Response(null, { status: 204 });
      },
    });
    renderAt("/node/peers");
    fireEvent.click(await screen.findByRole("button", { name: "Disconnect" }));
    const dialog = screen.getByRole("dialog", { name: "Disconnect peer" });
    expect(await within(dialog).findByText("1 open channel with this peer")).toBeTruthy();
    expect(within(dialog).getByText(/unavailable for payments and routing/)).toBeTruthy();
    expect(deletes).toBe(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(deletes).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    fireEvent.click(within(screen.getByRole("dialog", { name: "Disconnect peer" })).getByRole("button", { name: "Disconnect peer" }));
    await waitFor(() => expect(deletes).toBe(1));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Disconnect peer" })).toBeNull());
  });

  it("warns when Bitcoin Core has no peers or is outdated", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({ version: 270100, peers: { total: 0, inbound: 0, outbound: 0, network_active: true, reachable: [] } }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Core has no peers")).toBeTruthy();
    expect(screen.getByText("No peers")).toBeTruthy();
    expect(screen.getByText("Bitcoin Core 27.1 no longer gets security fixes")).toBeTruthy();
  });

  it("does not judge other node software by Bitcoin Core's release numbers", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () => bitcoind({ version: 1003, subversion: "/rbitcoin:0.10.3/" }),
    });
    renderAt("/node");
    expect(await screen.findByText("rbitcoin 0.10.3 · mainnet · pruned")).toBeTruthy();
    expect(screen.queryByText(/no longer gets security fixes/)).toBeNull();
  });

  it("blames a starved bitcoind, not the network, for no peers during background validation", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node,
      "/api/fees": allFees,
      "/api/node/bitcoind": () =>
        bitcoind({
          peers: { total: 0, inbound: 0, outbound: 0, network_active: true, reachable: [] },
          background_validation: { active: true, complete: false, blocks: 646_000 },
        }),
    });
    renderAt("/node");
    expect(await screen.findByText("Bitcoin Core has no peers")).toBeTruthy();
    expect(screen.getByText(/peers time out and drop/)).toBeTruthy();
  });
});

describe("nip98", () => {
  it("hashes signed request bodies without Web Crypto", async () => {
    vi.stubGlobal("crypto", undefined);
    expect(await _test.sha256Hex("abc")).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  });

  it("signs url, method and body hash", async () => {
    const signer = {
      kind: "extension" as const,
      label: "test",
      getPublicKey: async () => pk,
      signEvent: async (t: Parameters<typeof finalizeEvent>[0]) => finalizeEvent(t, sk),
    };
    const body = JSON.stringify({ challenge: "ab" });
    const header = await nip98Header(signer, "http://localhost/api/auth/login", "post", body);
    const event = JSON.parse(atob(header.replace("Nostr ", ""))) as NostrEvent;
    expect(verifyEvent(event)).toBe(true);
    expect(event.kind).toBe(27235);
    expect(event.tags).toContainEqual(["u", "http://localhost/api/auth/login"]);
    expect(event.tags).toContainEqual(["method", "POST"]);
    expect(event.tags).toContainEqual(["payload", await _test.sha256Hex(body)]);
  });
});

describe("sync progress", () => {
  it("shows a time-left estimate on the first response, from the server's history", async () => {
    _resetProgress();
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    const fetchMock = mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "degraded", db: { ok: true }, ldk_server: { ok: false } }),
      "/api/sync/fast": () => ({ available: false }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "done",
        credentials: { state: "done" },
        bitcoind: {
          blocks: 1060,
          headers: 2060,
          verification_progress: 0.5,
          initial_block_download: true,
          updated_at: now,
          // 0.01 per minute: 0.5 left is about 50 min.
          history: [
            [now - 60, 1000, 0.49],
            [now - 30, 1030, 0.495],
            [now, 1060, 0.5],
          ],
        },
      }),
    });
    renderAt("/");
    expect(await screen.findByText("about 50 min left")).toBeTruthy();
    expect(screen.queryByText("estimating…")).toBeNull();
    expect(screen.getByText(/syncing 50\.0% · 1,060 of 2,060/)).toBeTruthy();
    // Wallet routes answer 503 until the Lightning node runs: not asked meanwhile.
    const paths = fetchMock.mock.calls.map(([url]) => new URL(String(url), "http://localhost").pathname);
    expect(paths).not.toContain("/api/accounts");
    expect(paths).not.toContain("/api/events/ticket");
  });
});

describe("setup wizard", () => {
  it("creates a node and requires a backup check", async () => {
    let setupAuth = "";
    let fastSyncBody = "";
    let verifyBody = "";
    mockApi({
      "/api/backup/verify": (init) => {
        verifyBody = String(init?.body);
        return null;
      },
      "/api/sync/fast": (init) => {
        if (init?.method === "POST") {
          fastSyncBody = String(init.body);
          return { requested_url: "x" };
        }
        return { available: true, suggestion: { height: 935000, url: "https://mirror.example/utxo-935000.dat", source: "mirror.example" } };
      },
      "/api/info": () => info(false),
      "/api/fiat/currencies": () => ({ source: "yadio", host: "api.yadio.io", currencies: ["ARS", "EUR", "USD"] }),
      "/api/settings": () => ({ fiat_currency: "ARS", fiat_sources: [] }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "waiting_for_ldk_server",
        credentials: { state: "waiting" },
        bitcoind: { initial_block_download: true, blocks: 10, headers: 900000, verification_progress: 0.01 },
      }),
      "/api/setup": (init) => {
        setupAuth = String((init?.headers as Record<string, string>)?.Authorization ?? "");
        return { token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: PHRASE };
      },
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));

    expect(await screen.findByText("Write down your recovery phrase")).toBeTruthy();
    expect(setupAuth.startsWith("Nostr ")).toBe(true);
    expect(screen.getByText("word12")).toBeTruthy();

    const cont = screen.getByText("Continue").closest("button")!;
    expect(cont.disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox"));
    fireEvent.click(cont);

    expect(await screen.findByText("Check your backup")).toBeTruthy();
    const confirm = screen.getByText("Confirm backup").closest("button")!;
    expect(confirm.disabled).toBe(true);
    for (const label of screen.getAllByText(/^Word #\d+$/)) {
      const n = Number(label.textContent!.replace("Word #", ""));
      fireEvent.change(document.getElementById(`word-${n - 1}`)!, { target: { value: `word${n}` } });
    }
    await waitFor(() => expect(confirm.disabled).toBe(false));
    // Without ALLOD_SKIP_BACKUP_CHECK there is no way around the check.
    expect(screen.queryByText("Skip check")).toBeNull();
    fireEvent.click(confirm);
    // Optional fast sync: it is the default and shows the suggested snapshot, which
    // can be changed.
    expect(await screen.findByText("Initial sync")).toBeTruthy();
    expect(screen.getByText("Fast sync from a snapshot (default)")).toBeTruthy();
    const url = screen.getByLabelText("Snapshot URL") as HTMLInputElement;
    expect(url.value).toBe("https://mirror.example/utxo-935000.dat");
    fireEvent.change(url, { target: { value: "https://other.example/utxo-935000.dat" } });
    fireEvent.click(screen.getByText("Continue"));
    expect(await screen.findByText("Your node is set up")).toBeTruthy();
    expect(JSON.parse(fastSyncBody)).toEqual({ url: "https://other.example/utxo-935000.dat" });
    // The server checked the typed words.
    const words = JSON.parse(verifyBody).words as Record<string, string>;
    expect(Object.keys(words)).toHaveLength(3);
    for (const [i, w] of Object.entries(words)) expect(w).toBe(`word${Number(i) + 1}`);
  });

  it("mixes the browser's randomness and the owner's dice into a new phrase", async () => {
    let body: { mode: string; client_entropy?: string } = { mode: "" };
    const os = "01".repeat(32);
    mockApi({
      "/api/sync/fast": () => ({ available: false }),
      "/api/info": () => info(false),
      "/api/setup/progress": () => ({ setup_completed: true, mode: "managed", seed_handoff: "done", credentials: { state: "done" } }),
      "/api/setup": async (init) => {
        body = JSON.parse(String(init?.body));
        const sources = { os, client: body.client_entropy };
        const recovery_phrase = await phraseFromSources(sources);
        return { token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase, seed_sources: sources };
      },
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Add your own randomness (optional)"));
    const throws = screen.getByLabelText(/Throw a die 50 times/);
    fireEvent.change(throws, { target: { value: "1 7" } });
    expect(screen.getByText("Not a throw")).toBeTruthy();
    expect(screen.getByText("Create my node").closest("button")!.disabled).toBe(true);
    fireEvent.change(throws, { target: { value: "1".repeat(20) } });
    expect(screen.getByText("These throws do not look random")).toBeTruthy();
    fireEvent.change(throws, { target: { value: "162534".repeat(9) } });
    expect(screen.queryByText("These throws do not look random")).toBeNull();
    expect(screen.getByText(/54 of 50 throws · 128 of 128 bits/)).toBeTruthy();
    fireEvent.click(screen.getByText("Create my node"));

    expect(await screen.findByText("Write down your recovery phrase")).toBeTruthy();
    expect(body.mode).toBe("create");
    expect(body.client_entropy).toMatch(/^[0-9a-f]{64}$/);
    // The check and its commands appear with the words, and the phrase matches its inputs.
    expect(screen.queryByText("How this phrase was made")).toBeNull();
    fireEvent.click(screen.getByText("Show words"));
    fireEvent.click(screen.getByText("How this phrase was made"));
    expect(await screen.findByText("Checked")).toBeTruthy();
    expect(screen.getByText(/printf '%s' 'd6:162534/)).toBeTruthy();
    expect(screen.getByText(new RegExp(`echo ${os}${body.client_entropy}`))).toBeTruthy();
  });

  it("shows the phrase as a SeedQR only when asked, and hides it with the page", async () => {
    const phrase = "forum undo fragile fade shy sign arrest garment culture tube off merit";
    mockApi({
      "/api/info": () => info(false),
      "/api/setup/progress": () => ({ setup_completed: true, mode: "managed", seed_handoff: "waiting_for_ldk_server" }),
      "/api/setup": () => ({ token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: phrase }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));
    expect(await screen.findByText("Write down your recovery phrase")).toBeTruthy();

    // Closed until asked for, separately from the words.
    expect(screen.queryByRole("img", { name: /SeedQR/ })).toBeNull();
    fireEvent.click(screen.getByText("Show as QR"));
    expect(screen.getByRole("img", { name: "SeedQR, 25 by 25" })).toBeTruthy();
    expect(screen.getByText("Anyone who scans this code can take your funds")).toBeTruthy();
    // Where a signing device finds the on-chain coins, for the node's network.
    expect(await screen.findByText("m/84'/1'/0'")).toBeTruthy();
    expect(screen.getByText("bcrt1q…")).toBeTruthy();
    // The fingerprint a device shows once it holds this seed.
    expect(await screen.findByText("0948d268")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Compact" }));
    expect(screen.getByRole("img", { name: "SeedQR, 21 by 21" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Grid to copy by hand" }));
    expect(screen.getByRole("img", { name: "SeedQR grid, 21 by 21" })).toBeTruthy();

    // Switching tabs hides it again.
    const state = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    fireEvent(document, new Event("visibilitychange"));
    state.mockRestore();
    await waitFor(() => expect(screen.queryByRole("img", { name: /SeedQR/ })).toBeNull());
    expect(screen.getByText("Show as QR")).toBeTruthy();
    // Deriving the fingerprint runs PBKDF2 (2048 rounds): slow on a busy CI machine.
  }, 20_000);

  it("skips the backup check only when the node allows it", async () => {
    let verified = false;
    mockApi({
      "/api/backup/verify": () => {
        verified = true;
        return null;
      },
      "/api/sync/fast": () => ({ available: false }),
      "/api/info": () => ({ ...info(false), network: "bitcoin", deployment: { mode: "managed", platform: "docker", skip_backup_check: true } }),
      "/api/setup/progress": () => ({ setup_completed: true, mode: "managed", seed_handoff: "done", credentials: { state: "done" } }),
      "/api/setup": () => ({ token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: PHRASE }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(screen.getByText("Continue"));
    fireEvent.click(await screen.findByText("Skip check"));
    expect(await screen.findByText("Your node is set up")).toBeTruthy();
    expect(verified).toBe(false);
  });

  it("still offers the sync choice after skipping the backup check", async () => {
    mockApi({
      "/api/sync/fast": () => ({ available: true, suggestion: { height: 935000, url: "https://mirror.example/utxo-935000.dat", source: "mirror.example" } }),
      "/api/info": () => ({ ...info(false), network: "bitcoin", deployment: { mode: "managed", platform: "startos", skip_backup_check: true } }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "waiting_for_ldk_server",
        credentials: { state: "waiting" },
        bitcoind: { initial_block_download: true, blocks: 10, headers: 900000, verification_progress: 0.01 },
      }),
      "/api/setup": () => ({ token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: PHRASE }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(screen.getByText("Continue"));
    fireEvent.click(await screen.findByText("Skip check"));
    expect(await screen.findByText("Initial sync")).toBeTruthy();
    fireEvent.click(screen.getByText("Continue"));
    expect(await screen.findByText("Your node is set up")).toBeTruthy();
  });

  it("keeps block filters when chosen, checking the disk for fast sync", async () => {
    let filtersBody = "";
    let fastSyncPosted = false;
    mockApi({
      "/api/sync/fast": (init) => {
        if (init?.method === "POST") fastSyncPosted = true;
        return { available: true, suggestion: { height: 935000, url: "https://mirror.example/utxo-935000.dat", source: "mirror.example" } };
      },
      "/api/sync/blockfilters": (init) => {
        if (init?.method === "POST") {
          filtersBody = String(init.body);
          return { requested: true };
        }
        return {
          available: true,
          requested: false,
          status: { state: "available", estimate_bytes: 12_582_912_000 },
          fast_sync_room: { snapshot_height: 935000, post_snapshot_bytes: 71e9, needed_bytes: 107e9, space_bytes: 80e9, fits: false },
        };
      },
      "/api/info": () => ({ ...info(false), network: "bitcoin", deployment: { mode: "managed", platform: "docker", skip_backup_check: true } }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "waiting_for_ldk_server",
        credentials: { state: "waiting" },
        bitcoind: { initial_block_download: true, blocks: 10, headers: 974500, verification_progress: 0.01 },
      }),
      "/api/setup": () => ({ token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: PHRASE }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(screen.getByText("Continue"));
    fireEvent.click(await screen.findByText("Skip check"));
    fireEvent.click(await screen.findByText("Keep compact block filters"));
    expect(screen.getByText(/about 13 GB of disk/)).toBeTruthy();
    expect(await screen.findByText("Not enough disk for fast sync with block filters")).toBeTruthy();
    const cont = screen.getByText("Continue").closest("button")!;
    expect(cont.disabled).toBe(true);
    fireEvent.click(screen.getByText("Full validation"));
    expect(screen.queryByText("Not enough disk for fast sync with block filters")).toBeNull();
    fireEvent.click(cont);
    expect(await screen.findByText("Your node is set up")).toBeTruthy();
    expect(JSON.parse(filtersBody)).toEqual({ keep: true });
    expect(fastSyncPosted).toBe(false);
  });

  it("asks about the initial sync even when the fast-sync check fails", async () => {
    mockApi({
      "/api/sync/fast": () =>
        new Response(JSON.stringify({ error: { code: "INTERNAL", message: "boom" } }), { status: 500 }),
      "/api/info": () => ({ ...info(false), network: "bitcoin", deployment: { mode: "managed", platform: "docker", skip_backup_check: true } }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "waiting_for_ldk_server",
        credentials: { state: "waiting" },
        bitcoind: { initial_block_download: true, blocks: 10, headers: 900000, verification_progress: 0.01 },
      }),
      "/api/setup": () => ({ token: "tok", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk, recovery_phrase: PHRASE }),
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Get started"));
    fireEvent.click(await screen.findByText("Use extension"));
    fireEvent.click(await screen.findByText("Continue"));
    fireEvent.click(await screen.findByText("Create my node"));
    fireEvent.click(await screen.findByRole("checkbox"));
    fireEvent.click(screen.getByText("Continue"));
    fireEvent.click(await screen.findByText("Skip check"));
    // A failed check is not an answer: the question stays, with a way to retry or go on.
    expect(await screen.findByText("Could not check whether fast sync is available")).toBeTruthy();
    expect(screen.queryByText("Your node is set up")).toBeNull();
    fireEvent.click(screen.getByText("Try again"));
    expect(await screen.findByText("Could not check whether fast sync is available")).toBeTruthy();
    fireEvent.click(screen.getByText("Continue"));
    expect(await screen.findByText("Your node is set up")).toBeTruthy();
  });

  it("changes the display currency in Settings (USD by default)", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const patches: unknown[] = [];
    const sources = [
      { id: "yadio", name: "Yadio", host: "api.yadio.io" },
      { id: "coingecko", name: "CoinGecko", host: "api.coingecko.com" },
      { id: "blockchain", name: "blockchain.info", host: "blockchain.info" },
    ];
    let current = { fiat_currency: "USD", fiat_sources: sources, bitcoin_unit: "sats", fiat_format: "symbol" };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/fiat/currencies": () => ({ currencies: ["ARS", "EUR", "USD"] }),
      "/api/fiat/rate": () => ({
        currency: current.fiat_currency,
        btc_price: 100_000,
        sources: [
          { id: "yadio", name: "Yadio", price: 99_000 },
          { id: "blockchain", name: "blockchain.info", price: 101_000 },
        ],
      }),
      "/api/settings": (init) => {
        if (init?.method === "PATCH") {
          const patch = JSON.parse(String(init.body)) as Record<string, string>;
          patches.push(patch);
          current = { ...current, ...patch };
        }
        return current;
      },
    });
    renderAt("/settings");
    expect(await screen.findByRole("heading", { name: "Fiat currency" })).toBeTruthy();
    expect(screen.getByRole("link", { name: /Display/ })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Settings sections" })).toBeTruthy();
    // The running version sits next to the Settings title.
    expect(await screen.findByText("Allod v0.1.0")).toBeTruthy();
    await waitFor(() => expect(screen.getByRole("option", { name: /US Dollar/ }).getAttribute("aria-selected")).toBe("true"));
    // The saved currency is stated with a live conversion, and listed first.
    expect(screen.getByText("US Dollar (USD)")).toBeTruthy();
    expect(await screen.findByText("≈ $100")).toBeTruthy();
    expect(screen.getAllByRole("option")[0]!.textContent).toBe("🇺🇸USD · US Dollar - $");
    // The sources are a quiet note, with each one's price a fold away.
    expect(screen.getByText(/Rates are the average of Yadio, CoinGecko and blockchain.info/)).toBeTruthy();
    expect(screen.getByText("Average of 2 sources")).toBeTruthy();
    const prices = within(screen.getByRole("list", { name: "Each source's price" }));
    expect(prices.getByText("$99,000")).toBeTruthy();
    expect(prices.getByText("$100,000")).toBeTruthy();
    expect(screen.queryByRole("radio", { name: "CoinGecko" })).toBeNull();
    // Search narrows the list; a click applies at once, with no Save step.
    fireEvent.change(screen.getByRole("combobox", { name: "Currency" }), { target: { value: "peso" } });
    const peso = await screen.findByRole("option", { name: /Argentine Peso/ });
    expect(screen.queryByRole("option", { name: /Euro/ })).toBeNull();
    fireEvent.click(peso);
    expect(await screen.findByText(/now show their value in Argentine Peso/)).toBeTruthy();
    expect(patches).toEqual([{ fiat_currency: "ARS" }]);

    // The keyboard picks too: the search box moves through the list, Enter applies.
    const search = screen.getByRole("combobox", { name: "Currency" });
    fireEvent.change(search, { target: { value: "eur" } });
    fireEvent.keyDown(search, { key: "Enter" });
    await waitFor(() => expect(patches).toHaveLength(2));
    expect(patches[1]).toEqual({ fiat_currency: "EUR" });

    // Off hides fiat values and stops fetching rates; on brings the last currency back.
    fireEvent.click(screen.getByRole("switch", { name: "Show fiat value" }));
    await waitFor(() => expect(patches[2]).toEqual({ fiat_currency: "none" }));
    expect(await screen.findByText(/no exchange rates are fetched/)).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Currency" })).toBeNull();
    fireEvent.click(screen.getByRole("switch", { name: "Show fiat value" }));
    await waitFor(() => expect(patches[3]).toEqual({ fiat_currency: "EUR" }));
  });

  it("writes fiat amounts with the currency's symbol or its code, on its usual side", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const patches: unknown[] = [];
    let current = { fiat_currency: "PLN", fiat_sources: [], bitcoin_unit: "sats", fiat_format: "symbol" };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/fiat/currencies": () => ({ currencies: ["PLN", "USD"] }),
      "/api/fiat/rate": () => ({ currency: "PLN", btc_price: 400_000, sources: [] }),
      "/api/settings": (init) => {
        if (init?.method === "PATCH") {
          const patch = JSON.parse(String(init.body)) as Record<string, string>;
          patches.push(patch);
          current = { ...current, ...patch };
        }
        return current;
      },
    });
    renderAt("/settings");
    const code = await screen.findByRole("radio", { name: /Code/ });
    expect(screen.getByRole("radio", { name: /Symbol/ }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("radio", { name: /Symbol/ }).textContent).toMatch(/100\szł/);
    expect(code.textContent).toMatch(/100\sPLN/);
    expect(await screen.findByText(/^≈ 400\szł$/)).toBeTruthy();
    fireEvent.click(code);
    // The screen redraws with the code.
    expect(await screen.findByText(/^≈ 400\sPLN$/)).toBeTruthy();
    expect(screen.getByRole("radio", { name: /Code/ }).getAttribute("aria-checked")).toBe("true");
    expect(patches).toEqual([{ fiat_format: "code" }]);
    expect(localStorage.getItem("allod.fiat_format")).toBe("code");
  });

  it("writes amounts as ₿ (BIP 177) once chosen in Settings > Display", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let unit = "sats";
    const patches: unknown[] = [];
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings": (init) => {
        if (init?.method === "PATCH") {
          const body = JSON.parse(String(init.body)) as { bitcoin_unit: string };
          patches.push(body);
          unit = body.bitcoin_unit;
        }
        return { fiat_currency: "none", fiat_sources: [], bitcoin_unit: unit };
      },
    });
    renderAt("/settings?tab=unit");
    const bip177 = await screen.findByRole("radio", { name: /BIP 177/ });
    expect(screen.getByRole("radio", { name: /Sats/ }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(bip177);
    // The screen redraws in the new unit and stays on the same tab.
    await waitFor(() => expect(screen.getByRole("radio", { name: /BIP 177/ }).getAttribute("aria-checked")).toBe("true"));
    expect(patches).toEqual([{ bitcoin_unit: "bip177" }]);
    expect(bitcoinUnit()).toBe("bip177");
    expect(localStorage.getItem("allod.bitcoin_unit")).toBe("bip177");
  });

  it("follows the node's bitcoin unit when it loads", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [], bitcoin_unit: "bip177" }),
    });
    renderAt("/settings?tab=unit");
    await waitFor(() => expect(bitcoinUnit()).toBe("bip177"));
    fireEvent.click(screen.getByRole("tab", { name: "Fiat currency" }));
    expect(await screen.findByText(/amounts are shown in bitcoin only/)).toBeTruthy();
  });

  it("switches between system, light and dark mode in Settings > Display", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings": () => ({ fiat_currency: "USD", fiat_sources: [], bitcoin_unit: "sats" }),
    });
    renderAt("/settings");
    fireEvent.click(await screen.findByRole("tab", { name: "Mode" }));
    expect(screen.getByRole("radio", { name: /System/ }).getAttribute("aria-checked")).toBe("true");
    // What the browser asks pages for is stated, since a browser theme may not reach pages.
    expect(screen.getByRole("radio", { name: /Your browser asks for (light|dark) right now/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Dark/ }));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    expect(localStorage.getItem("allod.mode")).toBe("dark");
    fireEvent.click(screen.getByRole("radio", { name: /Light/ }));
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    expect(localStorage.getItem("allod.mode")).toBe("light");
    fireEvent.click(screen.getByRole("radio", { name: /System/ }));
    expect(localStorage.getItem("allod.mode")).toBeNull();
  });

  it("switches the chain source in Settings > Bitcoin", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const bodies: unknown[] = [];
    const presets = [
      { id: "alby-esplora", name: "Alby", kind: "esplora", url: "https://electrs.getalbypro.com" },
      { id: "mempool-esplora", name: "mempool.space", kind: "esplora", url: "https://mempool.space/api" },
    ];
    const base = { default_mode: "bundled", network: "bitcoin", editable: true, presets };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings/chain-source": (init) => {
        if (init?.method === "PUT") {
          const body = JSON.parse(String(init.body));
          bodies.push(body);
          const view = { ...body };
          delete view.rpc_password;
          return { ...base, active: { mode: "bundled", kind: "bitcoind" }, requested: view, restart_pending: true };
        }
        return { ...base, active: { mode: "bundled", kind: "bitcoind" }, requested: null, restart_pending: false };
      },
    });
    renderAt("/settings/bitcoin");
    expect(await screen.findByRole("heading", { name: "Chain source" })).toBeTruthy();
    expect(screen.getByText(/Bitcoin Core · this stack/)).toBeTruthy();
    expect(screen.getByRole("radio", { name: /Bitcoin Core in this stack/ }).getAttribute("aria-checked")).toBe("true");
    const use = screen.getByText("Use this source") as HTMLButtonElement;
    expect(use.disabled).toBe(true);

    // From the bundled node to Alby's Esplora.
    fireEvent.click(screen.getByRole("radio", { name: /Alby/ }));
    fireEvent.click(use);
    expect(await screen.findByText("Restarting the Lightning node")).toBeTruthy();
    expect(bodies[0]).toEqual({ kind: "esplora", url: "https://electrs.getalbypro.com" });

    // An external Bitcoin Core needs address, user and password.
    fireEvent.click(screen.getByRole("radio", { name: /Your own Bitcoin Core node/ }));
    fireEvent.change(screen.getByLabelText("RPC address"), { target: { value: "10.0.0.5:8332" } });
    fireEvent.change(screen.getByLabelText("RPC user"), { target: { value: "ldk" } });
    expect(use.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("RPC password"), { target: { value: "pw" } });
    fireEvent.click(use);
    await waitFor(() => expect(bodies).toHaveLength(2));
    expect(bodies[1]).toEqual({ kind: "bitcoind", rpc_address: "10.0.0.5:8332", rpc_auth: "password", rpc_user: "ldk", rpc_password: "pw" });
    // A node that takes a token instead (rbitcoin).
    fireEvent.click(screen.getByRole("radio", { name: "Token" }));
    expect(screen.queryByLabelText("RPC password")).toBeNull();
    fireEvent.change(screen.getByLabelText("RPC token (hex)"), { target: { value: "ab01cd" } });
    fireEvent.click(screen.getByText("Use this source"));
    await waitFor(() => expect(bodies).toHaveLength(3));
    expect(bodies[2]).toEqual({ kind: "bitcoind", rpc_address: "10.0.0.5:8332", rpc_auth: "token", rpc_token: "ab01cd" });
  });

  it("shows why the Lightning node cannot start with the chain source", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const requested = { kind: "bitcoind", rpc_address: "10.0.0.5:8332", rpc_auth: "token" };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: false } }),
      "/api/settings/chain-source": () => ({
        default_mode: "bundled",
        network: "bitcoin",
        editable: true,
        presets: [],
        active: { mode: "bundled", kind: "bitcoind" },
        requested,
        restart_pending: true,
        problem: "The Bitcoin node at 10.0.0.5:8332 refused the RPC token.",
      }),
    });
    renderAt("/settings/bitcoin");
    expect(await screen.findByText("The Bitcoin node at 10.0.0.5:8332 refused the RPC token.")).toBeTruthy();
    expect(screen.queryByText("Restarting the Lightning node")).toBeNull();
  });

  it("says an Electrum stack moved to Esplora, and offers only Esplora servers of one's own", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const bodies: unknown[] = [];
    const base = { default_mode: "electrum", network: "bitcoin", editable: true, presets: [] };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings/chain-source": (init) => {
        if (init?.method === "PUT") bodies.push(JSON.parse(String(init.body)));
        return { ...base, active: { mode: "esplora", kind: "esplora", url: "https://electrs.getalbypro.com" }, requested: null, restart_pending: false };
      },
    });
    renderAt("/settings/bitcoin");
    expect(await screen.findByText("Electrum servers are no longer supported")).toBeTruthy();
    fireEvent.click(screen.getByRole("radio", { name: /Your own Esplora server/ }));
    expect(screen.queryByRole("tab", { name: "Electrum" })).toBeNull();
    fireEvent.change(screen.getByLabelText("Server URL"), { target: { value: "https://esplora.example.com/api" } });
    fireEvent.click(screen.getByText("Use this source"));
    await waitFor(() => expect(bodies).toEqual([{ kind: "esplora", url: "https://esplora.example.com/api" }]));
  });

  describe("Lightning connectivity", () => {
    const PUB = "02ab".repeat(16) + "02";
    const ONION = "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion:9735";
    const gateway = { id: 3, label: "Dublin", provider: "manual", ipv4: "203.0.113.10", mode: "dedicated", state: "active" };
    const reachable = (address: string) => ({ state: "reachable", detail: `peers can connect at ${address}`, checked_at: 1, address });
    const unset = {
      available: true,
      tor: false,
      clearnet: "none",
      gateway_id: null,
      port: null,
      host: null,
      host_port: null,
      default_host_port: 9735,
      addresses: [],
      address: null,
      onion_address: null,
      node_port: 9735,
      managed: true,
      tunnel: true,
      tor_available: true,
      tor_checked: true,
      reach: { clearnet: null, tor: null },
      announced: null,
      node: { pubkey: PUB, alias: "allod", announcement_addresses: [] },
      gateways: [gateway],
    };
    const both = {
      ...unset,
      tor: true,
      clearnet: "gateway",
      gateway_id: 3,
      port: 19735,
      addresses: ["203.0.113.10:19735", ONION],
      address: "203.0.113.10:19735",
      onion_address: ONION,
      announced: true,
      reach: { clearnet: reachable("203.0.113.10:19735"), tor: reachable(ONION) },
      node: { ...unset.node, announcement_addresses: ["203.0.113.10:19735", ONION] },
    };
    const session = () => setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });

    it("starts private, and opens the gateway's settings inside its choice", async () => {
      session();
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
      });
      renderAt("/settings/lightning");
      expect(await screen.findByRole("tab", { name: "Connectivity" })).toBeTruthy();
      const tor = screen.getByRole("switch", { name: "Reachable over Tor" });
      expect(tor.getAttribute("aria-checked")).toBe("false");
      expect((screen.getByLabelText("Not over the internet") as HTMLInputElement).checked).toBe(true);
      expect(screen.getByText("Current")).toBeTruthy();
      expect(screen.getAllByText("Private").length).toBeGreaterThan(0);
      expect(screen.queryByText(/stack/i)).toBeNull();
      expect(screen.queryByText("No gateway yet")).toBeNull();
      fireEvent.click(screen.getByLabelText("Through a gateway"));
      const card = screen.getByLabelText("Through a gateway").closest("div")!;
      expect(within(card).getByText("No gateway yet")).toBeTruthy();
      expect(within(card).getByRole("link", { name: /Add a gateway in Settings/ }).getAttribute("href")).toBe("/settings/gateways");
      expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
      fireEvent.click(screen.getByRole("button", { name: "Discard" }));
      expect((screen.getByLabelText("Not over the internet") as HTMLInputElement).checked).toBe(true);
    });

    it("says that a node without an alias announces no address, with no restart pending", async () => {
      session();
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({
          ...both,
          announced: null,
          node: { pubkey: PUB, alias: null, announcement_addresses: [] },
        }),
      });
      renderAt("/settings/lightning");
      expect(await screen.findByText("Your node has no public name")).toBeTruthy();
      expect(screen.getByText(/announces no address/)).toBeTruthy();
      expect(screen.getByText(`${PUB}@${ONION}`)).toBeTruthy();
      expect(screen.queryByText(/Not announced yet/)).toBeNull();
    });

    it("picks the LSPs for just-in-time channels, asking before it restarts the node", async () => {
      session();
      const DEFAULT = `02${"ab".repeat(32)}@203.0.113.9:9735`;
      const MINE = `03${"cd".repeat(32)}@lsp.example:9735`;
      const puts: unknown[] = [];
      const settings = {
        available: true,
        enabled: true,
        lsps: [DEFAULT],
        trust_0conf: false,
        sources: [{ id: "default", name: "Default LSP", lsp: DEFAULT, suggested: true, custom: false, has_token: false, alias: null, channels: 412, connected: true }],
        active: { lsps: [DEFAULT], trust_0conf: false },
        applied: true,
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": (init) => {
          if (init?.method === "PUT") {
            puts.push(JSON.parse(String(init.body)));
            return { ...settings, lsps: [DEFAULT, MINE], applied: false };
          }
          return settings;
        },
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      expect(await screen.findByText("Default LSP")).toBeTruthy();
      expect(screen.queryByText("Suggested")).toBeNull();
      // What the node's graph says about it.
      expect(screen.getByText("412 public channels")).toBeTruthy();
      expect(screen.getByText("connected")).toBeTruthy();
      expect(screen.getByText("In use")).toBeTruthy();
      expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);

      // An LSP of one's own, with a token: asked too once added, next to the default.
      // No name to type: it goes by the alias it announces, else its short pubkey.
      expect(screen.queryByPlaceholderText("My LSP")).toBeNull();
      fireEvent.change(screen.getByPlaceholderText(/lsp\.example\.com/), { target: { value: MINE } });
      fireEvent.change(screen.getByLabelText(/^Token \(optional\)/), { target: { value: "t0k" } });
      fireEvent.click(screen.getByRole("button", { name: "Add to the list" }));
      expect((screen.getByLabelText("03cdcd…cdcd") as HTMLInputElement).checked).toBe(true);
      expect((screen.getByLabelText("Default LSP") as HTMLInputElement).checked).toBe(true);
      fireEvent.click(screen.getByLabelText(/^Accept their channels before they confirm/));
      expect(screen.getByText("Saving restarts the Lightning node.")).toBeTruthy();

      // Saving asks first; cancel sends nothing.
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      expect(screen.getByRole("dialog", { name: "Restart the Lightning node?" })).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      expect(puts).toHaveLength(0);
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      fireEvent.click(screen.getByRole("button", { name: "Save and restart" }));
      await waitFor(() =>
        expect(puts).toEqual([
          { enabled: true, lsps: [DEFAULT, MINE], trust_0conf: true, custom: [{ name: "", lsp: MINE, token: "t0k" }] },
        ]),
      );
    });

    it("sets what an automatic channel may cost", async () => {
      session();
      const DEFAULT = `02${"ab".repeat(32)}@203.0.113.9:9735`;
      const puts: unknown[] = [];
      const settings = {
        available: true,
        enabled: true,
        lsps: [DEFAULT],
        trust_0conf: true,
        auto: true,
        auto_max_fee_ppm: 50_000,
        auto_max_fee_msat: 10_000_000,
        sources: [{ id: "default", name: "Default LSP", lsp: DEFAULT, suggested: true, custom: false, has_token: false }],
        active: { lsps: [DEFAULT], trust_0conf: true },
        applied: true,
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": (init) => {
          if (init?.method === "PUT") {
            const body = JSON.parse(String(init.body));
            puts.push(body);
            return { ...settings, ...body };
          }
          return settings;
        },
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      const percent = (await screen.findByLabelText(/^Fee at most/)) as HTMLInputElement;
      expect(percent.value).toBe("5");
      expect((screen.getByLabelText(/^And at most/) as HTMLInputElement).value).toBe("10000");
      expect((screen.getByLabelText(/^Open a channel when needed/) as HTMLInputElement).checked).toBe(true);
      expect((screen.getByRole("button", { name: "Save the limit" }) as HTMLButtonElement).disabled).toBe(true);
      fireEvent.change(percent, { target: { value: "2.5" } });
      expect(screen.getByRole("button", { name: "Save the limit" })).toBeTruthy();
      // The cap is the Lightning node's too: changing it restarts the node, and says so.
      fireEvent.change(screen.getByLabelText(/^And at most/), { target: { value: "5000" } });
      fireEvent.click(screen.getByRole("button", { name: "Save the limit and restart" }));
      // The LSP choice goes back as it is.
      expect(screen.queryByRole("dialog")).toBeNull();
      await waitFor(() =>
        expect(puts).toEqual([
          { enabled: true, lsps: [DEFAULT], trust_0conf: true, custom: [], auto: true, auto_max_fee_ppm: 25_000, auto_max_fee_msat: 5_000_000 },
        ]),
      );
    });

    it("buys an inbound channel at Magma: accepts the terms, then pays the invoice's amount after confirming", async () => {
      session();
      const URI = `02${"11".repeat(32)}@203.0.113.7:9735`;
      const bodies: { path: string; body: unknown }[] = [];
      const order = {
        id: 7,
        provider: "magma",
        provider_name: "Magma by Amboss",
        order_id: "tx-1",
        state: "awaiting_payment",
        provider_status: "WAITING_FOR_BUYER_PAYMENT",
        connection_uri: URI,
        private: false,
        usd_cents: 741,
        est_size_sat: 5_002_216,
        size_sat: null,
        invoice: "lnbc1…",
        invoice_sat: 7_410,
        payment_tx: null,
        paid_from: null,
        seller_pubkey: null,
        seller_alias: null,
        user_channel_id: null,
        lease_blocks: null,
        lease_ends_at: null,
        error: null,
        paid_at: null,
        opened_at: null,
        created_at: 1,
        updated_at: 1,
      };
      let orders: unknown[] = [];
      const outbound = 50_000;
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => ({ available: false, sources: [] }),
        "/api/liquidity/magma": () => ({
          available: true,
          name: "Magma by Amboss",
          terms_url: "https://amboss.tech/terms",
          mainnet: true,
          connection_uri: URI,
          connection_error: null,
          may_announce: true,
          terms_accepted: false,
          sats_per_usd: 675_063,
          min_usd_cents: 500,
          min_size_sat: 3_375_315,
          max_size_sat: 15_000_000,
          main_balance_sat: 100_000,
          outbound_sat: outbound,
          dollar_sat: 1_000,
          orders,
        }),
        "/api/balances": () => ({
          lightning: { total_msat: 60_000_000, spendable_msat: 50_000_000, receivable_msat: 120_000_000 },
          onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
          accounts_total_msat: 0,
          main_spendable_msat: 50_000_000,
          in_flight_msat: 0,
        }),
        "/api/liquidity/magma/orders": (init) => {
          bodies.push({ path: "order", body: JSON.parse(String(init?.body)) });
          orders = [order];
          return order;
        },
        "/api/liquidity/orders/7/pay": (init) => {
          bodies.push({ path: "pay", body: JSON.parse(String(init?.body)) });
          orders = [{ ...order, state: "paying" }];
          return orders[0];
        },
      });
      // The tab lives in the address; buying comes first on mainnet.
      renderAt("/settings/lightning?tab=liquidity");
      expect((await screen.findByRole("tab", { name: "Buy inbound" })).getAttribute("aria-selected")).toBe("true");
      expect(await screen.findByText(URI)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: /Buy inbound liquidity/ }));
      const choose = await screen.findByRole("dialog", { name: "Buy inbound liquidity" });
      await waitFor(() => expect(choose.textContent).toContain("can receive 120,000"));
      // 5,000,000 sats at 675,063 sats a dollar: $7.41, about 7,410 sats at $100,000.
      const price = () => screen.getByRole("status", { name: "Price" }).textContent ?? "";
      expect(price()).toContain("$7.41");
      expect(price()).toContain("7,410");
      // The slider's sizes: the largest the node takes costs more.
      const slider = screen.getByRole("slider", { name: "Inbound size" });
      fireEvent.change(slider, { target: { value: "7" } });
      expect(price()).toContain("$22.23");
      fireEvent.change(slider, { target: { value: "2" } });
      // Private unless asked, under Advanced.
      expect((screen.getByRole("checkbox", { name: /Public channel/ }) as HTMLInputElement).checked).toBe(false);
      const next = screen.getByRole("button", { name: "Continue" }) as HTMLButtonElement;
      expect(next.disabled).toBe(true);
      fireEvent.click(screen.getByLabelText(/I accept Amboss/));
      expect(next.disabled).toBe(false);
      fireEvent.click(next);
      const dialog = await screen.findByRole("dialog", { name: "Pay for the channel" });
      expect(dialog.textContent).toContain("7,410");
      expect(bodies).toEqual([{ path: "order", body: { size_sat: 5_000_000, private: true, accept_terms: true } }]);
      // Main has channels to pay through: it comes first.
      expect(screen.getByRole("tab", { name: "From Main" }).getAttribute("aria-selected")).toBe("true");
      fireEvent.click(screen.getByRole("button", { name: "Pay from Main" }));
      await waitFor(() => expect(bodies[1]).toEqual({ path: "pay", body: { amount_sat: 7_410 } }));
      expect((await screen.findAllByText("Paying…")).length).toBeGreaterThan(0);
    });

    it("opens a channel to a connected peer, private unless asked, and offers inbound liquidity", async () => {
      session();
      const PEER = "03" + "cd".repeat(32);
      const posts: unknown[] = [];
      const magmaView = {
        available: true,
        name: "Magma by Amboss",
        mainnet: true,
        connection_uri: `02${"11".repeat(32)}@203.0.113.7:9735`,
        connection_error: null,
        may_announce: true,
        terms_accepted: true,
        sats_per_usd: 675_063,
        min_usd_cents: 500,
        min_size_sat: 3_375_315,
        max_size_sat: 15_000_000,
        main_balance_sat: 0,
        outbound_sat: 0,
        dollar_sat: 1_000,
        orders: [],
      };
      const balances = {
        lightning: { total_msat: 0, spendable_msat: 0, receivable_msat: 0 },
        onchain: { total_sat: 50_000, spendable_sat: 50_000, reserved_sat: 0, pending_from_closures_sat: 0 },
        accounts_total_msat: 0,
        main_spendable_msat: 0,
        in_flight_msat: 0,
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "bitcoin", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: {} }),
        "/api/balances": () => balances,
        "/api/liquidity/magma": () => magmaView,
        "/api/peers": () => [
          { node_id: PEER, alias: "Peer One", address: "198.51.100.4:9735", is_persisted: true, is_connected: true },
          { node_id: "03" + "ef".repeat(32), alias: "Gone", address: "198.51.100.5:9735", is_persisted: true, is_connected: false },
        ],
        "/api/channels": (init) => {
          if (init?.method === "POST") {
            posts.push(JSON.parse(String(init.body)));
            return new Response(JSON.stringify({ user_channel_id: "u1" }), { status: 201 });
          }
          return [];
        },
      });
      renderAt("/node/channels");
      expect(await screen.findByText(/buy inbound liquidity to receive/)).toBeTruthy();
      expect(await screen.findByRole("button", { name: /Buy inbound liquidity/ })).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Open channel" }));
      // Only connected peers are offered, the first one picked; another node is typed in.
      const pick = (await screen.findByRole("combobox", { name: "Peer" })) as HTMLSelectElement;
      await waitFor(() => expect(pick.value).toBe(PEER));
      expect([...pick.options].map((o) => o.textContent)).toEqual([`Peer One (${PEER.slice(0, 10)}…)`, "Another node…"]);
      expect(screen.queryByLabelText("Peer address")).toBeNull();
      expect((screen.getByRole("checkbox", { name: /Public channel/ }) as HTMLInputElement).checked).toBe(false);
      fireEvent.change(screen.getByLabelText(/Amount/), { target: { value: "100000" } });
      const open = screen.getAllByRole("button", { name: "Open channel" }).at(-1)!;
      fireEvent.click(open);
      await waitFor(() =>
        expect(posts).toEqual([{ pubkey: PEER, address: "198.51.100.4:9735", amount_sat: 100_000, public: false }]),
      );
    });

    it("tells Receive the node has no inbound liquidity, and where to buy it", async () => {
      session();
      mockApi({
        "/api/info": () => info(true),
        "/api/node": () => ({ pubkey: "02ab".repeat(16), network: "bitcoin", block_height: 1, version: "v", listening_addresses: [], announcement_addresses: [], node_uris: [], capabilities: {} }),
        "/api/balances": () => ({
          lightning: { total_msat: 0, spendable_msat: 0, receivable_msat: 0 },
          onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
          accounts_total_msat: 0,
          main_spendable_msat: 0,
          in_flight_msat: 0,
        }),
        "/api/liquidity/magma": () => ({
          available: true,
          name: "Magma by Amboss",
          mainnet: true,
          connection_uri: `02${"11".repeat(32)}@203.0.113.7:9735`,
          connection_error: null,
          may_announce: true,
          terms_accepted: true,
          sats_per_usd: 675_063,
          min_usd_cents: 500,
          min_size_sat: 3_375_315,
          max_size_sat: 15_000_000,
          orders: [],
        }),
      });
      renderAt("/receive");
      expect(await screen.findByText(/no inbound liquidity yet/)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: /Buy inbound liquidity/ }));
      expect(await screen.findByRole("dialog", { name: "Buy inbound liquidity" })).toBeTruthy();
    });

    it("links the seller's unreachable node to Connectivity", async () => {
      session();
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => ({ available: false, sources: [] }),
        "/api/liquidity/magma": () => ({
          available: true,
          name: "Magma by Amboss",
          mainnet: true,
          connection_uri: null,
          connection_error: "your node is private: a seller cannot connect to it",
          may_announce: false,
          terms_accepted: true,
          sats_per_usd: 675_063,
          min_usd_cents: 500,
          min_size_sat: 3_375_315,
          max_size_sat: 15_000_000,
          orders: [],
        }),
      });
      renderAt("/settings/lightning?tab=liquidity");
      expect(await screen.findByText("The seller cannot reach your node")).toBeTruthy();
      expect((screen.getByRole("button", { name: /Buy inbound liquidity/ }) as HTMLButtonElement).disabled).toBe(true);
      fireEvent.click(screen.getByRole("link", { name: "Open Connectivity settings" }));
      expect((await screen.findByRole("tab", { name: "Connectivity" })).getAttribute("aria-selected")).toBe("true");
    });

    it("pays a Magma order from another wallet when the node has no channel to pay through", async () => {
      session();
      const URI = `02${"11".repeat(32)}@203.0.113.7:9735`;
      const INVOICE = `lnbc74100n1pmagma${"q".repeat(300)}end`;
      const order = {
        id: 8,
        provider: "magma",
        provider_name: "Magma by Amboss",
        order_id: "tx-2",
        state: "awaiting_payment",
        provider_status: "WAITING_FOR_BUYER_PAYMENT",
        connection_uri: URI,
        private: true,
        usd_cents: 741,
        est_size_sat: 5_002_216,
        size_sat: null,
        invoice: INVOICE,
        invoice_sat: 7_410,
        payment_tx: null,
        paid_from: null,
        seller_pubkey: null,
        seller_alias: null,
        user_channel_id: null,
        lease_blocks: 4320,
        fee_rate_cap_ppm: 1000,
        base_fee_cap_sat: 1,
        invoice_expires_at: Math.floor(Date.now() / 1000) + 600,
        lease_ends_at: null,
        error: null,
        paid_at: null,
        opened_at: null,
        created_at: 1,
        updated_at: 1,
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => ({ available: false, sources: [] }),
        "/api/liquidity/magma": () => ({
          available: true,
          name: "Magma by Amboss",
          terms_url: "https://amboss.tech/terms",
          mainnet: true,
          connection_uri: URI,
          connection_error: null,
          may_announce: false,
          terms_accepted: true,
          sats_per_usd: 675_063,
          min_usd_cents: 500,
          min_size_sat: 3_375_315,
          max_size_sat: 15_000_000,
          main_balance_sat: 0,
          outbound_sat: 0,
          orders: [order],
        }),
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      fireEvent.click(await screen.findByRole("button", { name: "Pay" }));
      const dialog = await screen.findByRole("dialog", { name: "Pay for the channel" });
      // No channel yet: another wallet first, with the invoice as a QR code and to copy.
      expect(screen.getByRole("tab", { name: "Another wallet" }).getAttribute("aria-selected")).toBe("true");
      expect(screen.getByRole("link", { name: "Open the invoice in a wallet" }).getAttribute("href")).toBe(`lightning:${INVOICE}`);
      expect(dialog.querySelector("svg")).toBeTruthy();
      expect(screen.getByRole("button", { name: /Copy invoice/ })).toBeTruthy();
      // The invoice on one line, its whole text in the copy and the link.
      expect(dialog.textContent).not.toContain(INVOICE);
      expect(dialog.textContent).toContain("lnbc74100n1pmagmaqqqqqqq…");
      expect(screen.queryByRole("button", { name: "Pay from Main" })).toBeNull();
      // What the seller promised, and until when the invoice can be paid.
      const terms = dialog.querySelector<HTMLElement>("[aria-label=\"Order terms\"]")!;
      expect(terms.textContent).toContain("at least about 30 days (4,320 blocks)");
      expect(terms.textContent).toContain("at most 1,000 ppm and 1 sats base fee");
      expect(within(terms).getByRole("timer").textContent).toMatch(/^(10:00|9:5\d)$/);
      // Main is there to see, but cannot pay.
      fireEvent.click(screen.getByRole("tab", { name: "From Main" }));
      expect(screen.getByText("Main cannot pay this")).toBeTruthy();
      expect((screen.getByRole("button", { name: "Pay from Main" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("names the default LSP by the alias it announced", async () => {
      session();
      const DEFAULT = `02${"ab".repeat(32)}@203.0.113.9:9735`;
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => ({
          available: true,
          enabled: true,
          lsps: [DEFAULT],
          trust_0conf: false,
          sources: [{ id: "default", name: "Default LSP", lsp: DEFAULT, suggested: true, custom: false, has_token: false, alias: "Some LSP", channels: 1, connected: false }],
          active: null,
          applied: null,
        }),
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      expect(((await screen.findByLabelText("Some LSP")) as HTMLInputElement).checked).toBe(true);
      expect(screen.getByText("1 public channel")).toBeTruthy();
      expect(screen.getByText("not connected")).toBeTruthy();
      expect(screen.getByText("In use: Some LSP.")).toBeTruthy();
    });

    it("follows the Lightning node's restart after a change, and warns when its image is too old", async () => {
      session();
      const DEFAULT = `02${"ab".repeat(32)}@203.0.113.9:9735`;
      const now = Math.floor(Date.now() / 1000);
      let settings: Record<string, unknown> = {
        available: true,
        enabled: true,
        lsps: [DEFAULT],
        trust_0conf: false,
        saved_at: now - 20,
        sources: [{ id: "default", name: "Default LSP", lsp: DEFAULT, suggested: true, custom: false, has_token: false }],
        active: { lsps: [DEFAULT], trust_0conf: false, started_at: now - 10, request: "applied" },
        applied: true,
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => settings,
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      expect(await screen.findByText("The Lightning node restarted")).toBeTruthy();
      expect(await screen.findByText("Running with Default LSP")).toBeTruthy();
      expect(screen.getByText(/^Done: the Lightning node restarted/)).toBeTruthy();
      cleanup();

      // An ldk-server image without the setting reports nothing: say so, and do not save.
      settings = { ...settings, saved_at: null, active: null, applied: null };
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      expect(await screen.findByText("Update the Lightning node first")).toBeTruthy();
      fireEvent.click(screen.getByLabelText(/^Accept their channels before they confirm/));
      expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("shows the liquidity settings of an older Allod (one LSP) without crashing", async () => {
      session();
      const DEFAULT = `02${"ab".repeat(32)}@203.0.113.9:9735`;
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, gateways: [] }),
        "/api/settings/lightning/liquidity": () => ({
          available: true,
          enabled: true,
          lsp: DEFAULT,
          sources: [{ id: "default", name: "Default LSP", lsp: DEFAULT, suggested: true, custom: false, has_token: false }],
          active: null,
          applied: null,
        }),
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByRole("tab", { name: "Liquidity" }));
      expect(((await screen.findByLabelText("Default LSP")) as HTMLInputElement).checked).toBe(true);
      expect(screen.getByText("In use: Default LSP.")).toBeTruthy();
    });

    it("greys out what this device cannot do", async () => {
      session();
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": () => ({ ...unset, tunnel: false, tor_available: false }),
      });
      renderAt("/settings/lightning");
      expect(((await screen.findByRole("switch", { name: "Reachable over Tor" })) as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByLabelText("Through a gateway") as HTMLInputElement).disabled).toBe(true);
      expect((screen.getByLabelText("At my home IP") as HTMLInputElement).disabled).toBe(false);
      expect(screen.getAllByText("Not available on this device yet.")).toHaveLength(2);
    });

    it("sends Lightning through a gateway and Tor together", async () => {
      session();
      const bodies: unknown[] = [];
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": (init) => {
          if (init?.method === "PUT") {
            bodies.push(JSON.parse(String(init.body)));
            return both;
          }
          return unset;
        },
      });
      renderAt("/settings/lightning");
      fireEvent.click(await screen.findByLabelText("Through a gateway"));
      fireEvent.change(screen.getByLabelText("Port"), { target: { value: "19735" } });
      fireEvent.click(screen.getByRole("switch", { name: "Reachable over Tor" }));
      expect(screen.getByText("After saving")).toBeTruthy();
      expect(screen.getByText(/Saving restarts the Lightning node/)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      expect(await screen.findByText(`${PUB}@203.0.113.10:19735`)).toBeTruthy();
      expect(bodies[0]).toEqual({ clearnet: "gateway", tor: true, gateway_id: 3, port: 19735 });
      expect(screen.getByText(`${PUB}@${ONION}`)).toBeTruthy();
      expect(screen.getByText("Saved")).toBeTruthy();
      expect(screen.getAllByText("Tor and a gateway").length).toBeGreaterThan(0);
      expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("turns on Tor only, then adds the home IP", async () => {
      session();
      const bodies: unknown[] = [];
      mockApi({
        "/api/info": () => info(true),
        "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
        "/api/settings/lightning": (init) => {
          if (init?.method === "PUT") {
            const b = JSON.parse(String(init.body));
            bodies.push(b);
            return b.clearnet === "host"
              ? { ...unset, tor: true, onion_address: ONION, clearnet: "host", host: b.host, host_port: b.host_port, addresses: [`${b.host}:${b.host_port}`, ONION], address: `${b.host}:${b.host_port}` }
              : { ...unset, tor: true, addresses: [ONION], onion_address: ONION };
          }
          return unset;
        },
        "/api/settings/lightning/detect-ip": () => ({ ip: "198.51.100.7", source: "Cloudflare (1.1.1.1)" }),
      });
      renderAt("/settings/lightning");
      expect(((await screen.findByRole("button", { name: "Save" })) as HTMLButtonElement).disabled).toBe(true);
      fireEvent.click(screen.getByRole("switch", { name: "Reachable over Tor" }));
      expect(screen.getAllByText("Tor only").length).toBeGreaterThan(0);
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(bodies).toHaveLength(1));
      expect(bodies[0]).toEqual({ clearnet: "none", tor: true });
      expect((await screen.findAllByText(ONION)).length).toBeGreaterThan(0);
      fireEvent.click(screen.getByLabelText("At my home IP"));
      expect(screen.getByText(/stays on record/)).toBeTruthy();
      // Prefilled with the IP this machine's connections come from.
      await waitFor(() => expect((screen.getByLabelText("Public address") as HTMLInputElement).value).toBe("198.51.100.7"));
      expect(screen.getByText(/by asking Cloudflare \(1\.1\.1\.1\)/)).toBeTruthy();
      expect(screen.getByRole("button", { name: "Detect again" })).toBeTruthy();
      expect(screen.getByText(/Forward it to port 9735/)).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(bodies).toHaveLength(2));
      expect(bodies[1]).toEqual({ clearnet: "host", tor: true, host: "198.51.100.7", host_port: 9735 });
    });

    it("shows on the node page whether and how the node is reachable", async () => {
      session();
      let state: unknown = unset;
      let uris: string[] = [];
      let components: unknown = {
        ldk_node: { version: "0.8.0+git", rev: "179b4b263762155a7ff515ddad7e757a80807fd5" },
        lightning: { version: "0.3.0-rc3", rev: "d7a980641c6325ddda5072a0f470ef8392676cf5" },
      };
      mockApi({
        "/api/info": () => info(true),
        "/api/node": () => ({
          pubkey: PUB,
          alias: "allod",
          network: "bitcoin",
          block_height: 1,
          block_hash: "00",
          version: "0.1.0 (590cdd9923f566a9b8dbe1cd1f34f2b0476cb2ba)",
          components,
          listening_addresses: [],
          announcement_addresses: [],
          node_uris: uris,
          capabilities: {},
        }),
        "/api/fees": () => ({ source: null, available: false, targets: [], missing: [] }),
        "/api/node/bitcoind": () => ({ source: null }),
        "/api/settings/lightning": () => state,
      });
      renderAt("/node");
      expect(await screen.findByText("Inbound connections")).toBeTruthy();
      expect(screen.getByText("Private")).toBeTruthy();
      // What the node runs, each linked to its commit.
      expect(screen.getByText("LDK Server 0.1.0 (590cdd9)").getAttribute("href")).toBe(
        "https://github.com/lightningdevkit/ldk-server/commit/590cdd9923f566a9b8dbe1cd1f34f2b0476cb2ba",
      );
      expect(screen.getByText("LDK Node 0.8.0+git (179b4b2)").getAttribute("href")).toBe(
        "https://github.com/lightningdevkit/ldk-node/commit/179b4b263762155a7ff515ddad7e757a80807fd5",
      );
      expect(screen.getByText("LDK 0.3.0-rc3 (d7a9806)").getAttribute("href")).toBe(
        "https://github.com/lightningdevkit/rust-lightning/commit/d7a980641c6325ddda5072a0f470ef8392676cf5",
      );
      const link = screen.getByRole("link", { name: /Make your node reachable/ });
      expect(link.getAttribute("href")).toBe("/settings/lightning");
      cleanup();
      // Releases from crates.io have no commit: linked to that version there.
      components = { ldk_node: { version: "0.8.0-rc.1", rev: "" }, lightning: { version: "0.3.0-rc5", rev: "" } };
      renderAt("/node");
      expect((await screen.findByText("LDK Node 0.8.0-rc.1")).getAttribute("href")).toBe("https://crates.io/crates/ldk-node/0.8.0-rc.1");
      expect(screen.getByText("LDK 0.3.0-rc5").getAttribute("href")).toBe("https://crates.io/crates/lightning/0.3.0-rc5");
      cleanup();
      // A commit that was not readable: no link rather than a wrong one.
      components = { ldk_node: { version: "0.8.0", rev: null }, lightning: null };
      renderAt("/node");
      expect((await screen.findByText("LDK Node 0.8.0")).tagName).toBe("SPAN");
      cleanup();
      uris = [`${PUB}@203.0.113.10:19735`, `${PUB}@${ONION}`];
      state = {
        ...both,
        reach: { clearnet: { ...both.reach.clearnet, state: "unreachable", detail: "no answer from 203.0.113.10:19735" }, tor: both.reach.tor },
      };
      renderAt("/node");
      expect(await screen.findByText("Tor and a gateway")).toBeTruthy();
      expect(screen.getByText("no answer from 203.0.113.10:19735")).toBeTruthy();
      expect(screen.getAllByText("Gateway Dublin")).toHaveLength(2); // at a glance, and in the fold
      // Each path at a glance; its address (ready to copy) and check folded away.
      expect(screen.getAllByText("Tor")).toHaveLength(2);
      const fold = screen.getByText("Addresses and checks").closest("details")!;
      expect(fold.open).toBe(false);
      expect(within(fold).getByText(`${PUB}@${ONION}`)).toBeTruthy();
      expect(within(fold).getByText("no answer from 203.0.113.10:19735")).toBeTruthy();
      expect(screen.queryByText(/peers can connect at/)).toBeNull();
      expect(screen.getByRole("link", { name: /Connectivity settings/ })).toBeTruthy();
    });
  });

  it("joins a Wi-Fi network in Settings > Network on the appliance", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const joins: unknown[] = [];
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/system/network": () => ({
        available: true, hostname: "allod", country: "DE", hotspot: false, wifi_device: "wlan0", wifi: null,
        devices: [{ device: "eth0", type: "ethernet", state: "connected", connection: "Wired", ipv4: ["192.168.1.20/24"] }],
        saved: [],
      }),
      "/api/system/network/scan": () => ({
        networks: [
          { ssid: "HomeNet", signal: 80, security: "WPA2", in_use: false },
          { ssid: "Cafe", signal: 30, security: "", in_use: false },
        ],
      }),
      "/api/system/network/wifi": (init) => {
        joins.push(JSON.parse(String(init?.body)));
        return { ok: true };
      },
    });
    renderAt("/settings/network");
    expect(await screen.findByRole("link", { name: /Network/ })).toBeTruthy();
    expect(await screen.findByText("192.168.1.20/24")).toBeTruthy();
    fireEvent.click(screen.getByText("Find networks"));
    expect(await screen.findByText("HomeNet")).toBeTruthy();
    fireEvent.click(within(screen.getByText("HomeNet").closest("li") as HTMLElement).getByText("Join"));
    const dialog = await screen.findByRole("dialog", { name: "Join HomeNet" });
    fireEvent.change(within(dialog).getByLabelText(/Password/), { target: { value: "correct horse" } });
    fireEvent.click(within(dialog).getByRole("button", { name: /Join/ }));
    await waitFor(() => expect(joins).toEqual([{ ssid: "HomeNet", password: "correct horse", hidden: false }]));
  });

  it("hides Settings > Network outside the appliance", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/system/network": () => ({ available: false }),
    });
    renderAt("/settings");
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(within(nav).getByText("Bitcoin")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Network/ })).toBeNull();
  });

  it("manages notification devices in Settings > Notifications", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const calls: { method: string; path: string; body: unknown }[] = [];
    const device = {
      id: 7, label: "Firefox on Linux", app_id: null, app_name: null, endpoint_host: "updates.push.services.mozilla.com",
      events: ["payment_received", "payment_sent", "hold_invoice_accepted"], hide_amounts: false,
      created_at: 1, last_success_at: null, last_error: null, failures: 0,
    };
    const record = (path: string) => (init?: RequestInit) => {
      calls.push({ method: init?.method ?? "GET", path, body: init?.body ? JSON.parse(String(init.body)) : null });
      return path.endsWith("/test") ? { delivered: true, status: 201 } : device;
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/push": () => ({
        vapid_public_key: "BAAA",
        events: device.events,
        subscriptions: [
          device,
          { ...device, id: 8, label: "", app_id: 3, app_name: "Zeus", endpoint_host: "ntfy.sh" },
        ],
      }),
      "/api/push/subscriptions/7": record("/api/push/subscriptions/7"),
      "/api/push/subscriptions/7/test": record("/api/push/subscriptions/7/test"),
    });
    renderAt("/settings/notifications");
    expect(await screen.findByText("Firefox on Linux")).toBeTruthy();
    expect(screen.getByText(/updates.push.services.mozilla.com/)).toBeTruthy();
    // A device a wallet app registered through its connection.
    expect(screen.getByText("Via connection: Zeus")).toBeTruthy();
    // jsdom has no push support: say so instead of offering the switch.
    expect(screen.queryByText("Turn on notifications")).toBeNull();

    const row = within(screen.getByLabelText("Firefox on Linux"));
    fireEvent.click(row.getByLabelText("Payments sent"));
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toEqual({
      method: "PATCH",
      path: "/api/push/subscriptions/7",
      body: { events: ["payment_received", "hold_invoice_accepted"] },
    });
    fireEvent.click(row.getByLabelText("Hide amounts and descriptions"));
    await waitFor(() => expect(calls).toHaveLength(2));
    expect(calls[1]?.body).toEqual({ hide_amounts: true });

    fireEvent.click(row.getByText("Send a test"));
    expect(await screen.findByText(/Test sent/)).toBeTruthy();
    fireEvent.click(row.getByText("Remove"));
    await waitFor(() => expect(calls.some((c) => c.method === "DELETE")).toBe(true));
  });

  it("turns on notifications for this browser", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const posts: unknown[] = [];
    let subs: unknown[] = [];
    const sub = {
      options: { applicationServerKey: null },
      toJSON: () => ({ endpoint: "https://fcm.googleapis.com/fcm/send/xyz", keys: { p256dh: "BPK", auth: "AUTH" } }),
      unsubscribe: vi.fn(async () => true),
    };
    const subscribe = vi.fn(async () => sub);
    const reg = { pushManager: { getSubscription: async () => null, subscribe } };
    vi.stubGlobal("isSecureContext", true);
    vi.stubGlobal("PushManager", class {});
    vi.stubGlobal("Notification", { permission: "default", requestPermission: async () => "granted" });
    Object.defineProperty(navigator, "serviceWorker", {
      configurable: true,
      value: { register: vi.fn(async () => reg), ready: Promise.resolve(reg), getRegistration: async () => undefined },
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/push": () => ({ vapid_public_key: "BAAA", events: [], subscriptions: subs }),
      "/api/push/subscriptions": (init) => {
        posts.push(JSON.parse(String(init?.body)));
        const view = { id: 3, label: "Chrome on Linux", endpoint_host: "fcm.googleapis.com", events: [], hide_amounts: false, created_at: 1, last_success_at: null, last_error: null, failures: 0 };
        subs = [view];
        return view;
      },
    });
    try {
      renderAt("/settings/notifications");
      fireEvent.click(await screen.findByText("Turn on notifications"));
      expect(await screen.findByText("This browser receives notifications.")).toBeTruthy();
      expect(subscribe).toHaveBeenCalledWith({ userVisibleOnly: true, applicationServerKey: expect.any(Uint8Array) });
      expect(posts[0]).toMatchObject({
        endpoint: "https://fcm.googleapis.com/fcm/send/xyz",
        keys: { p256dh: "BPK", auth: "AUTH" },
      });
      // The card title, and the badge on the registered device.
      expect(screen.getAllByText("This device")).toHaveLength(2);
    } finally {
      delete (navigator as { serviceWorker?: unknown }).serviceWorker;
    }
  });

  it("suggests the built-in node when the external Bitcoin node stops answering", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let started = false;
    const settings = () => ({
      default_mode: "external-bitcoind",
      network: "bitcoin",
      editable: true,
      presets: [],
      active: { mode: "external-bitcoind", kind: "bitcoind", rpc_address: started ? "allod_bitcoind_1:8332" : "10.21.21.8:8332" },
      requested: started ? { kind: "bitcoind", rpc_address: "allod_bitcoind_1:8332", rpc_user: "ldk", standby: true } : null,
      restart_pending: false,
      standby: started
        ? { enabled: true, in_use: true, outage_since: null, outage_error: null, suggested: false }
        : { enabled: false, in_use: false, outage_since: 1_800_000_000, outage_error: "connection refused", suggested: true },
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings/chain-source": () => settings(),
      "/api/settings/chain-source/standby": (init) => {
        expect(init?.method).toBe("POST");
        started = true;
        return settings();
      },
    });
    renderAt("/settings/bitcoin");
    expect(await screen.findByText("Your Bitcoin node is not answering")).toBeTruthy();
    expect(screen.getByText(/Last error: connection refused/)).toBeTruthy();
    expect(screen.getByRole("radio", { name: /Allod's built-in node/ })).toBeTruthy();
    fireEvent.click(screen.getByText("Start built-in node"));
    await waitFor(() => expect(screen.queryByText("Your Bitcoin node is not answering")).toBeNull());
    expect(started).toBe(true);
  });

  it("shows the chain source read-only when Allod does not manage ldk-server", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings/chain-source": () => ({
        default_mode: null, network: "bitcoin", editable: false, active: null, requested: null,
        restart_pending: false, presets: [],
      }),
    });
    renderAt("/settings/bitcoin");
    expect(await screen.findByText(/Allod does not manage this Lightning node/)).toBeTruthy();
    expect(screen.queryByText("Use this source")).toBeNull();
  });

  it("exports the on-chain wallet as watch-only, only when asked", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let loaded = 0;
    const w = {
      network: "bitcoin",
      script_type: "p2wpkh",
      fingerprint: "73c5da0a",
      path: "m/84'/0'/0'",
      xpub: "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V",
      zpub: "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs",
      key_origin: "[73c5da0a/84h/0h/0h]zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs",
      descriptor: "wpkh([73c5da0a/84h/0h/0h]xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V/<0;1>/*)#abcd1234",
      first_address: "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings/chain-source": () => ({
        default_mode: null, network: "bitcoin", editable: false, active: null, requested: null,
        restart_pending: false, presets: [],
      }),
      "/api/onchain/watch-only": () => {
        loaded += 1;
        return w;
      },
    });
    renderAt("/settings/bitcoin");
    // Its own tab, next to the chain source.
    fireEvent.click(await screen.findByRole("tab", { name: "Watch-only wallet" }));
    expect((await screen.findByRole("link", { name: "Sparrow" })).getAttribute("href")).toBe("https://sparrowwallet.com/");
    expect(screen.getByRole("link", { name: "Dove" }).getAttribute("href")).toBe("https://goldfish.getalby.com/wallet/");
    fireEvent.click(await screen.findByText("Show watch-only key"));
    expect(await screen.findByText(w.key_origin)).toBeTruthy();
    expect(screen.getByText(w.first_address)).toBeTruthy();
    expect(screen.getByText("m/84'/0'/0'")).toBeTruthy();
    expect(screen.getByText("73c5da0a")).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Descriptor" }));
    expect(screen.getByText(w.descriptor)).toBeTruthy();
    // Nothing was asked for before the owner opened it.
    expect(loaded).toBe(1);
  });

  it("offers fast sync on Home while Bitcoin is still syncing", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let fast: Record<string, unknown> = {
      available: true,
      requested_url: null,
      status: null,
      suggestion: { height: 935000, url: "https://mirror.example/utxo-935000.dat", source: "mirror.example" },
    };
    let posted: unknown = null;
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "degraded", db: { ok: true }, ldk_server: { ok: false } }),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [] }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "done",
        credentials: { state: "done" },
        bitcoind: { initial_block_download: true, blocks: 120, headers: 940000, verification_progress: 0.0001 },
      }),
      "/api/sync/fast": (init) => {
        if (init?.method === "POST") {
          posted = JSON.parse(String(init.body));
          fast = { ...fast, requested_url: (posted as { url: string }).url, status: { state: "downloading", bytes: 0, total: 9_390_000_000 } };
        }
        return fast;
      },
    });
    renderAt("/");
    fireEvent.click(await screen.findByText("Use fast sync"));
    expect(screen.getByText("Why fast sync is safe")).toBeTruthy();
    expect((screen.getByLabelText("Snapshot URL") as HTMLInputElement).value).toBe("https://mirror.example/utxo-935000.dat");
    fireEvent.click(screen.getByText("Start fast sync"));
    await waitFor(() => expect(screen.queryByText("Use fast sync")).toBeNull());
    expect(posted).toEqual({ url: "https://mirror.example/utxo-935000.dat" });
  });

  it("shows only the snapshot's progress until it is loaded", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let fast: Record<string, unknown> = {
      available: true,
      requested_url: "https://mirror.example/utxo-935000.dat",
      status: { state: "downloading", bytes: 939_000_000, total: 9_390_000_000 },
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "degraded", db: { ok: true }, ldk_server: { ok: false } }),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [] }),
      "/api/setup/progress": () => ({
        setup_completed: true,
        mode: "managed",
        seed_handoff: "waiting_for_ldk_server",
        credentials: { state: "waiting" },
        bitcoind: { initial_block_download: true, blocks: 120, headers: 940000, verification_progress: 0.0001 },
      }),
      "/api/sync/fast": () => fast,
    });
    renderAt("/");
    expect(await screen.findByText(/downloading 10%/)).toBeTruthy();
    expect(screen.queryByText(/syncing/)).toBeNull();
    expect(screen.getAllByRole("progressbar")[0]!.getAttribute("aria-valuenow")).toBe("10");
    cleanup();

    fast = {
      available: true,
      requested_url: "https://mirror.example/utxo-935000.dat",
      status: { state: "loading", base_height: 935000, phase: "coins", pct: 37.14, coins: 61000000 },
    };
    renderAt("/");
    expect(await screen.findByText(/loading snapshot at 935,000: 37% · 61M coins/)).toBeTruthy();
    expect(screen.queryByText(/syncing/)).toBeNull();
    cleanup();

    fast = { available: true, requested_url: null, status: { state: "loaded", base_height: 935000 } };
    renderAt("/");
    expect(await screen.findByText(/from snapshot at 935,000/)).toBeTruthy();
  });

  it("finds a contact while typing and prefers their BOLT12 offer", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const decoded: string[] = [];
    let paid = "";
    const carol = "cc".repeat(32);
    mockApi({
      "/api/info": () => info(true),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [] }),
      "/api/contacts": () => ({ discovering: false, contacts: [
        {
          pubkey: carol,
          name: "Carol",
          username: "carol",
          lud16: "carol@pay.example",
          offer: "lno1carol",
          pay_target: "lno1carol",
          targets: [
            { kind: "bolt12", value: "lno1carol", source: "nip-b1" },
            { kind: "lightning_address", value: "carol@pay.example", source: "profile" },
          ],
        },
        { pubkey: "dd".repeat(32), name: "Dave" },
      ] }),
      "/api/payments/decode": (init) => {
        const payment = JSON.parse(String(init?.body)).payment as string;
        decoded.push(payment);
        return payment.startsWith("lno")
          ? { kind: "bolt12", amount_msat: null, description: "tips", network_ok: true, is_expired: false, self_payment: false }
          : { kind: "lnurl", amount_msat: null, description: "Carol", min_msat: 1000, max_msat: 1000000, comment_allowed: 0, network_ok: true, is_expired: false, self_payment: false };
      },
      "/api/payments": (init) => {
        paid = String(init?.body);
        return { public_id: "t1", direction: "outgoing", state: "SETTLED", amount_msat: 5000000, fee_msat: 0, labels: [], description: "", created_at: 1, updated_at: 1 };
      },
    });
    renderAt("/send");
    const input = (await screen.findByPlaceholderText(/contact's name/)) as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "car" } });
    expect(await screen.findByRole("option", { name: /Carol/ })).toBeTruthy();
    fireEvent.change(input, { target: { value: "dav" } });
    // Listed, but not payable: shown with the reason and cannot be chosen.
    const dave = await screen.findByRole("option", { name: /Dave/ });
    expect(dave.getAttribute("aria-disabled")).toBe("true");
    expect(screen.getByText("no Lightning address or offer in their profile")).toBeTruthy();
    fireEvent.change(input, { target: { value: "car" } });
    await screen.findByRole("option", { name: /Carol/ });
    fireEvent.keyDown(input, { key: "Enter" });

    // The offer is chosen first; the address is one click away.
    await waitFor(() => expect(decoded).toEqual(["lno1carol"]));
    expect(input.value).toBe("lno1carol");
    fireEvent.click(screen.getByText("carol@pay.example"));
    await waitFor(() => expect(decoded).toEqual(["lno1carol", "carol@pay.example"]));
    fireEvent.change(await screen.findByLabelText(/Amount/), { target: { value: "5000" } });
    fireEvent.click(screen.getByRole("button", { name: /Pay/ }));
    await waitFor(() => expect(paid).not.toBe(""));
    const body = JSON.parse(paid);
    expect(body.payment).toBe("carol@pay.example");
    expect(body.recipient).toEqual({ pubkey: carol, name: "Carol" });
  });

  it("zaps the contact a pasted address belongs to, signed by the owner or anonymously", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "extension" }));
    const carol = "cc".repeat(32);
    const prepared: { anonymous: boolean; comment: string; amount_msat: number }[] = [];
    let paid = "";
    let receipt = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [] }),
      "/api/contacts": () => ({ discovering: false, contacts: [
        { pubkey: carol, name: "Carol", targets: [{ kind: "bolt12", value: "lno1carol", source: "nip-b1", zappable: true }] },
      ] }),
      "/api/payments/decode": () => ({ kind: "bolt12", amount_msat: null, description: "tips", network_ok: true, is_expired: false, self_payment: false }),
      "/api/zaps": (init) => {
        prepared.push(JSON.parse(String(init?.body)));
        return { template: { kind: 9737, content: "gm", tags: [["p", carol]], created_at: 1 } };
      },
      "/api/payments": (init) => {
        paid = String(init?.body);
        return { public_id: "z1", direction: "outgoing", state: "SETTLED", amount_msat: 21000, fee_msat: 0, labels: [], description: "", created_at: 1, updated_at: 1 };
      },
      "/api/zaps/z1/receipt": (init) => {
        const body = JSON.parse(String(init?.body));
        if (!body.event) return { status: "sign", template: { kind: 9736, content: "gm", tags: [], created_at: 2 } };
        receipt = String(init?.body);
        return { status: "published" };
      },
    });
    renderAt("/send");
    fireEvent.change(await screen.findByPlaceholderText(/contact's name/), { target: { value: "lno1carol" } });
    expect(await screen.findByText("Carol")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Review/ }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Send as zap" }));
    fireEvent.change(screen.getByLabelText(/Amount/), { target: { value: "21" } });
    fireEvent.change(screen.getByLabelText(/Zap comment/), { target: { value: "gm" } });
    fireEvent.click(screen.getByRole("button", { name: /^Zap$/ }));
    expect(await screen.findByText("Zap published.")).toBeTruthy();
    expect(prepared[0]).toMatchObject({ pubkey: carol, amount_msat: 21000, comment: "gm", anonymous: false });
    const body = JSON.parse(paid);
    expect(body.zap.kind).toBe(9737);
    expect(body.payer_note).toBeUndefined();
    expect(verifyEvent(body.zap)).toBe(true);
    expect(JSON.parse(receipt).event.kind).toBe(9736);
  });
});

describe("android app", () => {
  const SHA = "b2".repeat(32);
  const apkUrl = `https://blossom.example/${SHA}.apk`;

  it("offers Zapstore and the newest APK, looked up only once opened", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let lookups = 0;
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": () => [],
      "/api/mobile-app": () => {
        lookups += 1;
        return {
          zapstore_url: "https://zapstore.dev/apps/me.allod",
          website_url: "https://allod.me/#android",
          apk: { version: "0.5.1", filename: "allod-android-0.5.1.apk", url: apkUrl, sha256: SHA, size: 25820525 },
          error: null,
        };
      },
    });
    renderAt("/connections");
    expect(await screen.findByText("No connections yet. Create one and paste its link into a Nostr Wallet Connect app.")).toBeTruthy();
    expect(lookups).toBe(0);
    // The header's button, on every screen.
    fireEvent.click(screen.getByRole("button", { name: "Allod for Android" }));
    const dialog = await screen.findByRole("dialog", { name: "Allod for Android" });
    expect(within(dialog).getByRole("link", { name: /Open in Zapstore/ }).getAttribute("href")).toBe(
      "https://zapstore.dev/apps/me.allod",
    );
    const apk = await within(dialog).findByRole("link", { name: /Download APK/ });
    expect(apk.getAttribute("href")).toBe(apkUrl);
    expect(within(dialog).getByText(/25\.8 MB/)).toBeTruthy();
    expect(within(dialog).getByText(`SHA-256 ${SHA}`)).toBeTruthy();
    // Scannable from another screen, behind a fold: one code for each way.
    expect(within(dialog).getByRole("img", { name: "QR code: Zapstore" })).toBeTruthy();
    expect(within(dialog).getByRole("img", { name: "QR code: APK 0.5.1" })).toBeTruthy();
    expect(lookups).toBe(1);

    // Out of the top bar, remembered by this browser; the Connections page keeps its button.
    fireEvent.click(within(dialog).getByRole("switch", { name: "Show in the top bar" }));
    expect(localStorage.getItem("allod.mobile-app.hidden")).toBe("1");
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Allod for Android" })).toBeNull());
    expect(screen.getByRole("button", { name: "Get the Android app" })).toBeTruthy();
  });

  it("keeps the phone icon out of the top bar once hidden", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    localStorage.setItem("allod.mobile-app.hidden", "1");
    mockApi({ "/api/info": () => info(true), "/api/apps": () => [] });
    renderAt("/connections");
    fireEvent.click(await screen.findByRole("button", { name: "Get the Android app" }));
    expect(screen.queryByRole("button", { name: "Allod for Android" })).toBeNull();
    const dialog = await screen.findByRole("dialog", { name: "Allod for Android" });
    fireEvent.click(within(dialog).getByRole("switch", { name: "Show in the top bar" }));
    expect(localStorage.getItem("allod.mobile-app.hidden")).toBeNull();
    expect(screen.getByRole("button", { name: "Allod for Android" })).toBeTruthy();
  });

  it("points at the website when the relays give no release", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": () => [],
      "/api/mobile-app": () => ({
        zapstore_url: "https://zapstore.dev/apps/me.allod",
        website_url: "https://allod.me/#android",
        apk: null,
        error: "no signed release",
      }),
    });
    renderAt("/connections");
    fireEvent.click(await screen.findByRole("button", { name: "Get the Android app" }));
    const dialog = await screen.findByRole("dialog", { name: "Allod for Android" });
    expect((await within(dialog).findByRole("link", { name: "allod.me" })).getAttribute("href")).toBe(
      "https://allod.me/#android",
    );
    expect(within(dialog).getByRole("link", { name: /Open in Zapstore/ })).toBeTruthy();
  });
});

describe("connections", () => {
  it("filters connections by wallet in one tap, with each wallet's picture, name and count", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const conn = (id: number, name: string, account_id: number | null, account_name: string | null) => ({
      id, name, account_id, account_name, kind: "connection", description: "", app_pubkey: "aa".repeat(32),
      wallet_pubkey: "bb".repeat(32), max_amount_msat: 0, budget_renewal: "monthly", expires_at: null, metadata: {},
      relay_urls: null, created_at: 1, last_used_at: null, scopes: [], budget: null, balance_msat: account_id ? 1000 : null,
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/apps": () => [conn(1, "Damus", null, null), conn(2, "Primal", null, null), conn(3, "Till", 5, "Kids")],
      "/api/accounts": () => ({ items: [{ ...conn(5, "Kids", 5, "Kids"), kind: "account", app_pubkey: "cc".repeat(32), closed_at: null, lud16_username: null }], total: 1 }),
    });
    renderAt("/connections");
    // Folded away until the filter button opens it.
    const toolbar = await screen.findByRole("toolbar", { name: "List tools" });
    const toggle = within(toolbar).getByRole("button", { name: "Filters" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("group", { name: "Filter by account:" })).toBeNull();
    fireEvent.click(toggle);
    const group = await screen.findByRole("group", { name: "Filter by account:" });
    const all = within(group).getByRole("button", { name: /All/ });
    const kids = within(group).getByRole("button", { name: /Kids/ });
    expect(all.getAttribute("aria-pressed")).toBe("true");
    expect(all.textContent).toContain("3");
    expect(within(group).getByRole("button", { name: /Main/ }).textContent).toContain("2");
    fireEvent.click(kids);
    await waitFor(() => expect(screen.queryByText("Damus")).toBeNull());
    expect(kids.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText("Till")).toBeTruthy();
    // Tapping the chosen wallet again shows every connection.
    fireEvent.click(kids);
    expect(await screen.findByText("Damus")).toBeTruthy();
    expect(all.getAttribute("aria-pressed")).toBe("true");
  });

  it("creates a link with a quick budget, its renewal and an expiry", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let created = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": (init) => {
        created = String(init?.body);
        return { app: { id: 3, name: "Shop", scopes: [] }, pairing_uri: "nostr+walletconnect://aa?relay=wss%3A%2F%2Fr.example&secret=ff" };
      },
    });
    renderAt("/connections/new");
    // Making a link comes first; an app's own link is the other tab.
    expect((await screen.findByRole("tab", { name: "Create a link" })).getAttribute("aria-selected")).toBe("true");
    expect(screen.queryByPlaceholderText("nostr+walletauth://…")).toBeNull();
    fireEvent.change(screen.getByPlaceholderText(/e.g. Damus/), { target: { value: "Shop" } });
    expect(screen.getByRole("radio", { name: /Full access/ }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "100,000" }));
    fireEvent.click(screen.getByRole("radio", { name: "Weekly" }));
    fireEvent.click(screen.getByRole("radio", { name: "1 month" }));
    expect(screen.getByText("100,000 sats a week")).toBeTruthy();
    expect(screen.getByText("In 1 month")).toBeTruthy();
    // No limit warns before anything is created.
    fireEvent.click(screen.getByRole("button", { name: "No limit" }));
    expect(await screen.findByText("No budget")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "1,000" }));
    // A balance of its own: a new account, named inline, on the same screen.
    fireEvent.change(screen.getByRole("combobox", { name: "Balance" }), { target: { value: "new" } });
    const create = screen.getByRole("button", { name: /Create connection/ });
    expect((create as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByRole("textbox", { name: "New account name" }), { target: { value: "Till" } });
    expect(screen.getByRole("checkbox", { name: /Sign messages/ })).toHaveProperty("disabled", true);
    fireEvent.click(create);
    await waitFor(() => expect(created).not.toBe(""));
    const body = JSON.parse(created);
    expect(body).toMatchObject({ name: "Shop", max_amount_msat: 1_000_000, budget_renewal: "weekly", new_account: { name: "Till" } });
    expect(body.scopes).not.toContain("sign_message");
    expect(body.expires_at - Math.floor(Date.now() / 1000)).toBeGreaterThan(29 * 86400);
  });

  it("grants the advanced superuser permission with its risk warning", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let created = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": (init) => {
        created = String(init?.body);
        return {
          app: { id: 9, name: "Alby Go", scopes: ["superuser"] },
          pairing_uri: "nostr+walletconnect://aa?relay=wss%3A%2F%2Frelay.example&secret=ff",
        };
      },
    });
    renderAt("/connections/new");
    fireEvent.change(await screen.findByPlaceholderText(/e.g. Damus/), { target: { value: "Alby Go" } });
    // Off by default: nothing warns until the Advanced option is chosen.
    expect(screen.queryByText("Powerful connection permission")).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: /Allow creating app connections/ }));
    expect(await screen.findByText("Powerful connection permission")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Create connection/ }));
    await waitFor(() => expect(created).not.toBe(""));
    // The default preset plus superuser, and no silent extras.
    expect(JSON.parse(created).scopes).toEqual([
      "pay_invoice",
      "get_balance",
      "make_invoice",
      "lookup_invoice",
      "list_transactions",
      "get_info",
      "notifications",
      "superuser",
    ]);
  });

  it("confirms an app's own connection request and tells the app (NWC-08)", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let sent = "";
    let previewed = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/apps/authorize": (init) => {
        sent = String(init?.body);
        return { app: { id: 12, name: "Example App", scopes: [] }, wallet_pubkey: "cc".repeat(32), relay_url: "wss://relay.example", state: "9f".repeat(16) };
      },
      "/api/apps/icon-preview": (init) => {
        previewed = String(init?.body);
        return { data_url: "data:image/png;base64,iVBORw0KGgo=" };
      },
    });
    // The app's own link, pasted on the New connection page.
    renderAt("/connections/new");
    fireEvent.click(await screen.findByRole("tab", { name: "Paste an app's link" }));
    const link =
      `nostr+walletauth://${"ab".repeat(32)}?relay=wss%3A%2F%2Fapp.relay.example&state=${"9f".repeat(16)}` +
      "&name=Example%20App&request_methods=pay_invoice%20get_balance&optional_request_methods=make_invoice%20list_transactions" +
      "&max_amount=1000000&renewal_period=monthly&notification_types=payment_received&icon=https%3A%2F%2Fapp.example%2Ficon.png";
    fireEvent.change(await screen.findByPlaceholderText("nostr+walletauth://…"), { target: { value: link } });
    fireEvent.click(screen.getByRole("button", { name: "Review request" }));

    // The confirmation page: who asks, for what, with which limit.
    expect(await screen.findByText("Example App")).toBeTruthy();
    expect(screen.getByText("Pay invoices")).toBeTruthy();
    expect(screen.getByText("1,000 sats, renewed monthly")).toBeTruthy();
    expect(screen.getByText("wss://app.relay.example")).toBeTruthy();
    // The icon comes through Allod: the app's site is never asked by this page.
    await waitFor(() => expect(JSON.parse(previewed)).toEqual({ url: "https://app.example/icon.png" }));
    await waitFor(() => expect(document.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo="));
    expect(document.querySelector('img[src^="https:"]')).toBeNull();
    // An optional method can be left out.
    fireEvent.click(screen.getByRole("checkbox", { name: "Read history" }));
    const told: unknown[] = [];
    const listener = (e: Event) => told.push((e as CustomEvent).detail);
    window.addEventListener("nwc:success", listener);
    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(await screen.findByText("“Example App” is connected")).toBeTruthy();
    window.removeEventListener("nwc:success", listener);
    const body = JSON.parse(sent);
    expect(body).toMatchObject({
      pubkey: "ab".repeat(32),
      state: "9f".repeat(16),
      max_amount: 1000000,
      renewal_period: "monthly",
      request_methods: ["pay_invoice", "get_balance"],
      granted_optional_methods: ["make_invoice"],
      notification_types: ["payment_received"],
      relays: ["wss://app.relay.example"],
      icon: "https://app.example/icon.png",
    });
    expect(told).toEqual([{ relayUrl: "wss://relay.example", walletPubkey: "cc".repeat(32), state: "9f".repeat(16) }]);
  });

  it("shows the icon Allod kept for an app in the connection list", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const kept = `/api/avatars/${"d1".repeat(32)}.png`;
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": () => [
        { id: 1, name: "Example App", icon: kept, icon_from: "https://app.example/icon.png", last_used_at: null, expires_at: null, budget: null, balance_msat: null },
        // Only pictures Allod keeps are shown: never one from another site.
        { id: 2, name: "Plain App", icon: "https://app.example/icon.png", last_used_at: null, expires_at: null, budget: null, balance_msat: null },
      ],
    });
    renderAt("/connections");
    const row = (await screen.findByText("Example App")).closest("a")!;
    const img = row.querySelector("img")!;
    expect(img.getAttribute("src")).toBe(kept);
    expect(screen.getByText("Plain App").closest("a")!.querySelector("img")).toBeNull();
    // A broken image falls back to the symbol.
    fireEvent.error(img);
    await waitFor(() => expect(row.querySelector("img")).toBeNull());
  });

  it("says an app chose a connection's picture and lets the owner remove it", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const kept = `/api/avatars/${"d1".repeat(32)}.png`;
    let app = {
      id: 7, name: "Example App", description: "", kind: "connection", app_pubkey: "aa".repeat(32),
      wallet_pubkey: "bb".repeat(32), isolated: false, max_amount_msat: 0, budget_renewal: "monthly",
      expires_at: null, metadata: {}, relay_urls: null, created_at: 1, last_used_at: null,
      scopes: ["get_balance"], budget: null, balance_msat: null, requests: [],
      icon: kept as string | null, icon_from: "https://app.example/icon.png" as string | null,
    };
    let patched = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/apps/7": (init) => {
        if (init?.method === "PATCH") {
          patched = String(init?.body);
          app = { ...app, icon: null, icon_from: null };
        }
        return app;
      },
    });
    renderAt("/connections/7");
    expect(await screen.findByText(/chosen by the app, fetched once from app\.example/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change picture" }));
    const dialog = await screen.findByRole("dialog", { name: "Connection picture" });
    expect(within(dialog).getByText("Chosen by the app, fetched once from app.example.")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove the picture" }));
    await waitFor(() => expect(JSON.parse(patched)).toEqual({ icon: null }));
    await waitFor(() => expect(screen.queryByText(/chosen by the app/)).toBeNull());
  });

  it("refuses a connection request it cannot honour (NWC-08)", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({ "/api/info": () => info(true) });
    // A required method Allod does not offer: only declining is possible.
    renderAt(`/connections/new?pubkey=${"ab".repeat(32)}&state=${"9f".repeat(16)}&request_methods=pay_keysend`);
    expect(await screen.findByText("Allod cannot give what this app needs")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Approve" }) as HTMLButtonElement).disabled).toBe(true);
    let declined = false;
    const listener = () => (declined = true);
    window.addEventListener("nwc:declined", listener);
    fireEvent.click(screen.getByRole("button", { name: "Decline" }));
    window.removeEventListener("nwc:declined", listener);
    expect(declined).toBe(true);
  });

  it("shows a granted superuser scope on the connection page and can revoke it when editing", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const app = {
      id: 7,
      name: "Alby Go",
      description: "",
      kind: "connection",
      app_pubkey: "aa".repeat(32),
      wallet_pubkey: "bb".repeat(32),
      account_id: null,
      max_amount_msat: 0,
      budget_renewal: "monthly",
      expires_at: null,
      metadata: {},
      relay_urls: null,
      created_at: 1,
      last_used_at: null,
      scopes: ["superuser", "get_balance"],
      budget: null,
      balance_msat: null,
      requests: [],
    };
    let patched = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/apps/7": (init) => {
        if (init?.method === "PATCH") patched = String(init?.body);
        return app;
      },
    });
    renderAt("/connections/7");
    // While the permission is in effect, the page states the risk and flags the scope.
    expect(await screen.findByText("Powerful connection permission")).toBeTruthy();
    expect(screen.getByText("Create app connections")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit" }));
    const toggle = await screen.findByRole("checkbox", { name: /Allow creating app connections/ });
    expect((toggle as HTMLInputElement).checked).toBe(true);
    fireEvent.click(toggle);
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(patched).not.toBe(""));
    expect(JSON.parse(patched).scopes).toEqual(["get_balance"]);
  });

  it("revokes a connection, says what it takes with it, and shows it revoked", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const app = {
      id: 7, name: "Allod for Android", description: "", kind: "connection", app_pubkey: "aa".repeat(32),
      wallet_pubkey: "bb".repeat(32), account_id: null, max_amount_msat: 0, budget_renewal: "monthly",
      expires_at: null, metadata: {}, relay_urls: null, created_at: 1, last_used_at: null,
      closed_at: null as number | null, scopes: ["superuser", "get_balance"], budget: null, balance_msat: null,
      requests: [],
    };
    let deleted = false;
    mockApi({
      "/api/info": () => info(true),
      "/api/apps": () => [],
      "/api/apps/7": (init) => {
        if (init?.method === "DELETE") {
          deleted = true;
          app.closed_at = 1_800_000_000;
          return new Response(null, { status: 204 });
        }
        return app;
      },
    });
    renderAt("/connections/7");
    fireEvent.click(await screen.findByRole("button", { name: "Revoke connection" }));
    expect(await screen.findByText("Connections this app created are revoked with it.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(deleted).toBe(true));
    cleanup();

    renderAt("/connections/7");
    expect(await screen.findByText("This connection was revoked")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Revoke connection" })).toBeNull();
  });
});

describe("connection push devices", () => {
  it("lists the devices a connection registered and removes one or all", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const app = {
      id: 7, name: "Allod PoC", description: "", kind: "connection", app_pubkey: "aa".repeat(32),
      wallet_pubkey: "bb".repeat(32), account_id: null, max_amount_msat: 0, budget_renewal: "monthly",
      expires_at: null, metadata: {}, relay_urls: null, created_at: 1, last_used_at: null,
      scopes: ["notifications", "get_balance"], budget: null, balance_msat: null, requests: [],
    };
    const sub = (id: number, app_id: number | null, label: string, host: string) => ({
      id, label, app_id, app_name: app_id ? "Allod PoC" : null, endpoint_host: host,
      events: ["payment_received"], hide_amounts: false, created_at: 1, last_success_at: null,
      last_error: null, failures: 0,
    });
    let subs = [
      sub(1, null, "Firefox on Linux", "updates.push.services.mozilla.com"),
      sub(5, 7, "Pixel 9 · Sunup", "updates.push.services.mozilla.com"),
      sub(6, 7, "", "fcm.googleapis.com"),
      sub(8, 9, "Other app", "ntfy.sh"),
    ];
    const deleted: string[] = [];
    const del = (id: number) => (init?: RequestInit) => {
      if (init?.method === "DELETE") {
        deleted.push(String(id));
        subs = subs.filter((s) => s.id !== id);
      }
      return null;
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/apps/7": () => app,
      "/api/push": () => ({ vapid_public_key: "B", events: [], subscriptions: subs }),
      "/api/push/subscriptions/5": del(5),
      "/api/push/subscriptions/6": del(6),
      "/api/push/subscriptions/10": del(10),
    });
    renderAt("/connections/7");
    expect(await screen.findByText("Pixel 9 · Sunup")).toBeTruthy();
    // Unnamed devices fall back to a placeholder; other owners' devices are not listed.
    expect(screen.getByText("Unnamed device")).toBeTruthy();
    expect(screen.queryByText("Firefox on Linux")).toBeNull();
    expect(screen.queryByText("Other app")).toBeNull();

    fireEvent.click(within(screen.getByLabelText("Pixel 9 · Sunup")).getByText("Remove"));
    await waitFor(() => expect(deleted).toEqual(["5"]));
    await waitFor(() => expect(screen.queryByText("Pixel 9 · Sunup")).toBeNull());

    subs = [...subs, sub(10, 7, "Tablet · ntfy", "ntfy.sh")];
    cleanup();
    renderAt("/connections/7");
    fireEvent.click(await screen.findByText("Remove all"));
    await waitFor(() => expect(deleted.length).toBe(3));
    expect(deleted.slice(1).sort()).toEqual(["10", "6"].sort());
  });
});

describe("receive", () => {
  const node = (jit_receive: boolean) => ({
    pubkey: "02ab".repeat(16),
    alias: "n",
    network: "regtest",
    block_height: 1,
    block_hash: "00",
    version: "v",
    listening_addresses: [],
    announcement_addresses: [],
    node_uris: [],
    capabilities: { bolt12: true, force_close: true, splicing: true, hold_invoices: true, jit_receive },
  });
  const tx = { public_id: "t9", state: "PENDING", amount_msat: 9_000_000, payment_request: "lnbcrt9", payment_hash: "ff".repeat(32) };

  it("asks how the amount would be received only when an LSP is configured, and leaves the choice to the node", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let asked = 0;
    let created = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node(false),
      "/api/invoices/receive-plan": () => {
        asked += 1;
        return { plan: "channels", amount_msat: 9_000_000, inbound_msat: 50_000_000 };
      },
      "/api/invoices": (init) => {
        created = String(init?.body);
        return tx;
      },
      "/api/transactions/t9": () => tx,
    });
    renderAt("/receive");
    await screen.findByPlaceholderText(/21,000/);
    // No just-in-time switch: invoices decide on their own.
    expect(screen.queryByRole("checkbox", { name: /Just-in-time channel/ })).toBeNull();
    fireEvent.change(screen.getByLabelText(/Amount/), { target: { value: "9000" } });
    fireEvent.click(screen.getByRole("button", { name: /Create invoice/ }));
    await waitFor(() => expect(created).not.toBe(""));
    const body = JSON.parse(created);
    expect(body).toMatchObject({ amount_msat: 9_000_000 });
    expect(body.jit).toBeUndefined();
    expect(body.max_lsp_fee_msat).toBeUndefined();
    expect(asked).toBe(0);
  });

  it("shows when an invoice opens a channel, what it costs, and caps the invoice at it", async () => {
    let created = "";
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const STABLE = `03${"cd".repeat(32)}@stable.example:9735`;
    const MEGALITH = `02${"ab".repeat(32)}@203.0.113.9:9735`;
    let plan: "channels" | "jit" | "refused" = "jit";
    mockApi({
      "/api/info": () => info(true),
      "/api/node": () => node(true),
      "/api/invoices/receive-plan": () => {
        if (plan === "channels") return { plan, amount_msat: 21_000_000, inbound_msat: 90_000_000 };
        if (plan === "refused")
          return { plan, amount_msat: 21_000_000, reason: "this node can receive at most 0 sats over its channels, not 21,000 sats, and a just-in-time channel from Megalith LSP 2 would cost 2,500 sats, above the limit of 1,050 sats" };
        const megalith = { lsp: MEGALITH, name: "Megalith LSP 2", fee_msat: 2_500_000, receive_msat: 18_500_000, proportional: 20_564, min_fee_msat: 2_500_000 };
        const stable = { lsp: STABLE, name: "Stable Channels", error: "timed out" };
        return {
          plan,
          amount_msat: 21_000_000,
          inbound_msat: 0,
          fee_msat: 2_500_000,
          receive_msat: 18_500_000,
          lsp: "Megalith LSP 2",
          quote: { amount_msat: 21_000_000, cheapest: megalith, lsps: [megalith, stable] },
        };
      },
      "/api/invoices": (init) => {
        created = String(init?.body);
        return tx;
      },
      "/api/transactions/t9": () => tx,
    });
    renderAt("/receive");
    fireEvent.change(await screen.findByLabelText(/Amount/), { target: { value: "21000" } });
    expect(await screen.findByText("A new channel opens for this payment", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText("You receive")).toBeTruthy();
    expect(screen.getByText(/2\.0564% of the payment, at least 2,500 sats/)).toBeTruthy();
    expect(screen.getByText("did not answer")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Create invoice/ }));
    await waitFor(() => expect(created).not.toBe(""));
    expect(JSON.parse(created)).toMatchObject({ amount_msat: 21_000_000, max_lsp_fee_msat: 2_500_000 });
    cleanup();

    // Enough room in the channels: nothing to say, no cap.
    plan = "channels";
    created = "";
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    renderAt("/receive");
    fireEvent.change(await screen.findByLabelText(/Amount/), { target: { value: "21000" } });
    await waitFor(() => expect(screen.queryByText(/Checking this node/)).toBeNull(), { timeout: 3000 });
    expect(screen.queryByText("A new channel opens for this payment")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Create invoice/ }));
    await waitFor(() => expect(created).not.toBe(""));
    expect(JSON.parse(created).max_lsp_fee_msat).toBeUndefined();
    cleanup();

    // A channel is needed and cannot be had: say why, and do not create an invoice that would fail.
    plan = "refused";
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    renderAt("/receive");
    fireEvent.change(await screen.findByLabelText(/Amount/), { target: { value: "21000" } });
    expect(await screen.findByText("This node cannot receive this amount now", {}, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByText(/above the limit of 1,050 sats/)).toBeTruthy();
    expect((screen.getByRole("button", { name: /Create invoice/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("warns until the backup is checked, more so when receiving on-chain or just-in-time", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/backup": () => ({ verified: false }),
      "/api/node": () => node(true),
      "/api/invoices/receive-plan": () => ({
        plan: "jit",
        amount_msat: 21_000_000,
        inbound_msat: 0,
        fee_msat: 0,
        lsp: "Stable Channels",
        quote: { amount_msat: 21_000_000, cheapest: null, lsps: [] },
      }),
    });
    renderAt("/receive");
    expect(await screen.findByText("Back up your recovery phrase")).toBeTruthy();
    expect(screen.queryByText("Your recovery phrase is not backed up")).toBeNull();
    // An invoice that opens a channel puts the payment in a new channel.
    fireEvent.change(screen.getByLabelText(/Amount/), { target: { value: "21000" } });
    expect(await screen.findByText("Your recovery phrase is not backed up", {}, { timeout: 3000 })).toBeTruthy();
    cleanup();
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    renderAt("/receive");
    fireEvent.click(await screen.findByText("On-chain"));
    expect(await screen.findByText("Your recovery phrase is not backed up")).toBeTruthy();
    cleanup();

    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/backup": () => ({ verified: true }),
      "/api/node": () => node(true),
    });
    renderAt("/receive");
    fireEvent.click(await screen.findByText("On-chain"));
    await screen.findByText("Get a new address");
    expect(screen.queryByText("Back up your recovery phrase")).toBeNull();
    expect(screen.queryByText("Your recovery phrase is not backed up")).toBeNull();
  });

  it("says on Backup whether Archipelago's recovery phrase restores the wallet", async () => {
    for (const [archipelago, text] of [
      ["covered", "Your Archipelago recovery phrase restores this wallet"],
      ["unconfirmed", "Keep a separate backup of these words"],
      ["separate", "Your Archipelago recovery phrase does not restore this wallet"],
    ] as const) {
      setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
      mockApi({
        "/api/info": () => ({ ...info(true), deployment: { mode: "managed", platform: "archipelago" } }),
        "/api/backup": () => ({ verified: true, archipelago }),
      });
      renderAt("/backup");
      expect(await screen.findByText(text)).toBeTruthy();
      cleanup();
    }
  });
});

describe("accounts", () => {
  const account = {
    id: 5,
    name: "Kids",
    description: "",
    kind: "account",
    app_pubkey: "cc".repeat(32),
    wallet_pubkey: "dd".repeat(32),
    account_id: 5,
    max_amount_msat: 0,
    budget_renewal: "never",
    expires_at: null,
    metadata: { allod_kind: "account" },
    relay_urls: null,
    created_at: 1,
    last_used_at: null,
    scopes: ["pay_invoice", "get_balance"],
    budget: null,
    balance_msat: 70_000_000,
    lud16_username: null,
    closed_at: null,
    requests: [],
  };
  const balances = {
    lightning: { total_msat: 100_000_000, spendable_msat: 50_000_000, receivable_msat: 0 },
    onchain: { total_sat: 0, spendable_sat: 0, reserved_sat: 0, pending_from_closures_sat: 0 },
    accounts_total_msat: 70_000_000,
    main_spendable_msat: 30_000_000,
    in_flight_msat: 0,
  };

  it("lists Main and the accounts, and warns when accounts exceed what the node can spend", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/summary": () => ({ count: 1, total_balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
    });
    renderAt("/accounts");
    expect(await screen.findByText("Accounts are under-collateralised")).toBeTruthy();
    expect(screen.getAllByText("Main").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Kids").length).toBeGreaterThan(0);
    expect(screen.getAllByText("70,000").length).toBeGreaterThan(0);
  });

  it("shows linked NIP-05, Lightning address and profile avatar on account", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const person = "ab".repeat(32);
    const fetchMock = mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/summary": () => ({ count: 1, total_balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/nip05": () => ({ names: [{ id: 1, account_id: 5, domain_id: 2, domain: "example.org", username: "kid", pubkey: person, npub: "npub1kid" }] }),
      "/api/domains": () => ({ domains: [{ id: 2, addresses: [{ target: "5", address: "kid@example.org" }] }] }),
    });
    const original = fetchMock.getMockImplementation()!;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (url.startsWith("/api/profiles?")) {
        const pubkey = new URL(url, "http://localhost").searchParams.get("pubkeys");
        return new Response(JSON.stringify(pubkey === person ? [{ pubkey: person, picture: "https://example.org/kid.png" }] : []));
      }
      return original(url, init);
    });
    renderAt("/accounts");
    const identity = await screen.findByText(/kid@example.org/);
    expect(screen.getAllByText(/kid@example.org/)).toHaveLength(1);
    expect(identity.textContent).toContain("⚡");
    expect(document.querySelector('img[src="/nostr.png"]')).not.toBeNull();
    await waitFor(() => expect(document.querySelector('img[src="https://example.org/kid.png"]')).not.toBeNull());
  });

  it("lists accounts an app made under that app, after the owner's", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const made = { ...account, id: 8, name: "Alby Go wallet", created_by_app_id: 3, created_by_name: "Alby Go", balance_msat: 0 };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [made, account], total: 2 }),
      "/api/accounts/summary": () => ({ count: 2, total_balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
    });
    renderAt("/accounts");
    const heading = await screen.findByRole("heading", { name: "Created by Alby Go" });
    const kids = screen.getByText("Kids");
    // The owner's account comes first, the app's after its heading.
    expect(kids.compareDocumentPosition(heading) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(heading.compareDocumentPosition(screen.getByText("Alby Go wallet")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("lists an account's connections and adds one with the balance fixed to it", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let created = "";
    const till = { ...account, id: 9, kind: "connection", name: "Till", account_name: "Kids", budget: null };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/5": () => ({ ...account, connections: [till, account] }),
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/apps": (init) => {
        created = String(init?.body);
        return { app: { ...till, id: 10, name: "Phone" }, pairing_uri: "nostr+walletconnect://aa?relay=wss%3A%2F%2Fr.example&secret=ff" };
      },
    });
    renderAt("/accounts/5");
    expect(await screen.findByText("Till")).toBeTruthy();
    expect(screen.getByText("Kids (made with the account)")).toBeTruthy();
    fireEvent.click(screen.getByRole("link", { name: /Add/ }));
    expect(await screen.findByText(/use the account Kids/)).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Balance" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Paste an app's link" })).toBeNull();
    fireEvent.change(screen.getByPlaceholderText(/e.g. Damus/), { target: { value: "Phone" } });
    fireEvent.click(screen.getByRole("button", { name: /Create connection/ }));
    await waitFor(() => expect(created).not.toBe(""));
    expect(JSON.parse(created)).toMatchObject({ name: "Phone", account_id: 5 });
    expect(await screen.findByRole("link", { name: "Done, back to the account" })).toBeTruthy();
  });

  it("shows every Main Lightning address without a count suffix", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/summary": () => ({ count: 1, total_balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/domains": () => ({ domains: [{ addresses: [
        { target: "main", address: "one@example.org" },
        { target: "main", address: "two@example.org" },
        { target: "main", address: "three@example.org" },
      ] }] }),
    });
    renderAt("/accounts");
    expect(await screen.findByText("⚡ one@example.org")).toBeTruthy();
    expect(screen.getByText("⚡ two@example.org")).toBeTruthy();
    expect(screen.getByText("⚡ three@example.org")).toBeTruthy();
    expect(screen.queryByText(/\+2/)).toBeNull();
  });

  it("offers owned and purchased domains in the Lightning address dialog", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => ({ domains: [], gateways: [], dns_providers: [], njalla_purchase: null }),
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Add a Lightning address" }));
    expect(screen.getByRole("link", { name: "twelve.cash" }).getAttribute("href")).toBe("https://twelve.cash");
    expect(screen.getByRole("link", { name: "clank.money" }).getAttribute("href")).toBe("https://clank.money");
    expect(screen.getByRole("link", { name: "ZEUS Pay" }).getAttribute("href")).toBe("https://zeusln.com");
    expect(screen.getByRole("link", { name: "Alby" }).getAttribute("href")).toBe("https://getalby.com/");
    expect(screen.queryByText("Visit")).toBeNull();
    expect(screen.getByRole("button", { name: "Add a domain you own" })).toBeTruthy();
    // The first screen asks BIP-353 or LNURL directly: no wallet step in between.
    fireEvent.click(screen.getByRole("button", { name: "Choose BIP-353" }));
    expect(await screen.findByText("Choose a BIP-353 registry")).toBeTruthy();
    expect(screen.queryByText("Which wallets should pay it?")).toBeNull();
    expect(screen.getByText("twelve.cash · free random name")).toBeTruthy();
    expect(screen.queryByText("ZEUS Pay · free")).toBeNull();
    fireEvent.click(screen.getByText("Back"));
    fireEvent.click(screen.getByRole("button", { name: "Choose LNURL" }));
    expect(await screen.findByText("Choose an LNURL service")).toBeTruthy();
    expect(screen.queryByText("Which wallets should pay it?")).toBeNull();
    expect(screen.getByText("ZEUS Pay · free")).toBeTruthy();
    expect(screen.queryByText("twelve.cash · free random name")).toBeNull();
    fireEvent.click(screen.getByText("Back"));
    fireEvent.click(screen.getByRole("button", { name: "Buy a domain" }));
    expect(await screen.findByText("Buy a domain: connect Njalla")).toBeTruthy();
  });

  it("says a served domain has no HTTPS server when the stack runs no Caddy", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/domains": () => ({
        domains: [
          {
            id: 2, name: "test.example.org", served: true, live: false, gateway_id: 1, addresses: [],
            reach: { state: "no_https", detail: "this stack runs no HTTPS server (caddy:443 does not resolve)" },
          },
        ],
        gateways: [],
        dns_providers: [],
        njalla_purchase: null,
        tunnel: true,
      }),
    });
    renderAt("/settings/domains");
    const name = await screen.findByText("test.example.org");
    if (!screen.queryByText("This stack runs no HTTPS server")) fireEvent.click(name);
    expect(await screen.findByText("This stack runs no HTTPS server")).toBeTruthy();
    expect(screen.getAllByText("No HTTPS server").length).toBeGreaterThan(0);
  });

  it("disables serving a domain from the public IP on Umbrel", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => ({ ...info(true), deployment: { mode: "managed", platform: "umbrel" } }),
      "/api/domains": () => ({ domains: [], gateways: [], dns_providers: [], njalla_purchase: null, tunnel: true }),
    });
    renderAt("/settings/domains");
    fireEvent.click(await screen.findByRole("button", { name: "Add a domain" }));
    const direct = (await screen.findByRole("option", { name: /From this machine's public IP/ })) as HTMLOptionElement;
    await waitFor(() => expect(direct.disabled).toBe(true));
    expect(direct.textContent).toContain("not on Umbrel");
  });

  it("changes an SHC server's billing term after SHC's preview", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const sent: unknown[] = [];
    let change: unknown = null;
    const view = () => ({
      domains: [],
      dns_providers: [],
      njalla_purchase: null,
      tunnel: true,
      lnvps: { account_pubkey: null },
      shc: { connected: true, email: "npub1x@uid.ovh", auto: true, terms_url: "https://example.com/tos" },
      gateways: [
        {
          id: 1, label: "Kansas", provider: "shc", ipv4: "64.188.7.246", ipv6: null, mode: "dedicated", state: "active", tunnel: null,
          last_handshake_at: null, expires_at: 1_900_000_000, auto_renew: true, renew_max_sats: null, error: null, created_at: 1,
          domains: [], lnvps: null,
          progress: {
            step: "done",
            plan: { name: "Kansas Starter", region: "Cherryvale, KS", term: "month", price_cents: 732, template: "debian13-cloud" },
            cap: { currency: "USD", amount: 10 },
            term_change: change,
          },
        },
      ],
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/domains": () => view(),
      "/api/gateways/1/shc/terms": () => ({
        allowed: true,
        items: [
          { pricing_id: 30, term: "month", price_cents: 732, current: true, total_sats: 7320 },
          { pricing_id: 31, term: "year", price_cents: 7320, current: false, total_sats: 73200 },
        ],
      }),
      "/api/gateways/1/shc/term-preview": () => ({ allowed: true, due_cents: 7320, due_sats: 73200, term: "year", price_cents: 7320 }),
      "/api/gateways/1/shc/term": (init) => {
        const body = JSON.parse(String(init?.body));
        sent.push(body);
        change = { pricing_id: 31, term: "year", price_cents: 7320, now: body.now };
        return view();
      },
    });
    renderAt("/settings/gateways");
    fireEvent.click(await screen.findByText("Kansas"));
    expect(await screen.findByText("Monthly")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change" }));
    expect(await screen.findByText(/Yearly: \$73\.20 a year/)).toBeTruthy();
    fireEvent.click(screen.getByLabelText(/Now: SHC renews the server/));
    expect(await screen.findByText(/about 73,200 sats\) now/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Change and pay now" }));
    await waitFor(() => expect(sent).toEqual([{ pricing_id: 31, now: true, cap: { currency: "USD", amount: 92 } }]));
    expect(await screen.findByText(/Changing to yearly now/)).toBeTruthy();
  });

  it("shows a rented gateway's invoice to pay from another wallet when Main is short", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const invoice = "lnbc14640000n1pexample";
    const marked: boolean[] = [];
    let external = false;
    const view = () => ({
        domains: [],
        dns_providers: [],
        njalla_purchase: null,
        tunnel: true,
        lnvps: { account_pubkey: null },
        shc: { connected: true, email: "npub1x@uid.ovh", auto: true, terms_url: "https://example.com/tos" },
        gateways: [
          {
            id: 1, label: "Kansas", provider: "shc", ipv4: null, ipv6: null, mode: "dedicated", state: "ordering", tunnel: null,
            last_handshake_at: null, expires_at: null, auto_renew: false, renew_max_sats: null, error: null, created_at: 1,
            domains: [], lnvps: null,
            progress: {
              step: "pay",
              plan: { name: "Kansas Starter", region: "Cherryvale, KS", term: "month", template: "debian13-cloud" },
              needs_funds: true,
              pay_externally: external,
              topup: { amount_cents: 732, sats: 1464000, invoice, tx: null },
            },
          },
        ],
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/domains": () => view(),
      "/api/gateways/1/pay-externally": (init) => {
        external = JSON.parse(String(init?.body)).paid;
        marked.push(external);
        return view();
      },
    });
    renderAt("/settings/gateways");
    expect(await screen.findByText(/Waiting for 1,464,000 sats: Main is short/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Sovereign Hybrid Compute" }).getAttribute("href")).toBe(
      "https://blesta.sovereignhybridcompute.com/",
    );
    expect(screen.getByRole("link", { name: "LNVPS" }).getAttribute("href")).toBe("https://lnvps.net");
    fireEvent.click(screen.getByText("Kansas"));
    expect(await screen.findByText("Main does not have enough to pay 1,464,000 sats.")).toBeTruthy();
    // No invoice until the owner says they pay from another wallet: then Main pays none of it.
    expect(screen.queryByRole("button", { name: "Copy invoice" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "I will pay it from another wallet" }));
    await waitFor(() => expect(marked).toEqual([true]));
    expect(await screen.findByRole("button", { name: "Copy invoice" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open in wallet" }).getAttribute("href")).toBe(`lightning:${invoice}`);
    fireEvent.click(screen.getByRole("button", { name: "Let Allod pay it from Main instead" }));
    await waitFor(() => expect(marked).toEqual([true, false]));
  });

  it("rents a gateway at Sovereign Hybrid Compute after making its account", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const terms = "https://blesta.sovereignhybridcompute.com/tos";
    let shc: Record<string, unknown> = { connected: false, terms_url: terms };
    let gateways: unknown[] = [];
    const bodies: Record<string, unknown>[] = [];
    const domainsView = () => ({
      domains: [],
      gateways,
      dns_providers: [],
      njalla_purchase: null,
      tunnel: true,
      lnvps: { account_pubkey: null },
      shc,
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/domains": () => domainsView(),
      "/api/gateways/shc/account": (init) => {
        bodies.push(JSON.parse(String(init?.body)));
        shc = { connected: true, email: "npub1x@uid.ovh", auto: true, signs_in_with: "password", terms_url: terms };
        return domainsView();
      },
      "/api/gateways/shc/quote": () => ({
        plans: [
          {
            term: "month",
            plan: { name: "Kansas Starter", cpu: 1, memory_mb: 4096, disk_gb: 8, region: "Cherryvale, KS", template: "debian13-cloud" },
            price: { amount: 732, currency: "USD" },
            total_sats: 7320,
          },
          {
            term: "year",
            plan: { name: "Kansas Starter", cpu: 1, memory_mb: 4096, disk_gb: 8, region: "Cherryvale, KS", template: "debian13-cloud" },
            price: { amount: 6145, currency: "USD" },
            total_sats: 61450,
          },
        ],
        credit: 0,
        account: shc,
      }),
      "/api/gateways": (init) => {
        bodies.push(JSON.parse(String(init?.body)));
        gateways = [
          {
            id: 1, label: "SHC", provider: "shc", ipv4: null, ipv6: null, mode: "dedicated", state: "ordering", tunnel: null,
            last_handshake_at: null, expires_at: null, auto_renew: true, renew_max_sats: null, error: null, created_at: 1,
            domains: [], lnvps: null,
            progress: { step: "order", plan: { name: "Kansas Starter", region: "Cherryvale, KS", term: "year" } },
          },
        ];
        return domainsView();
      },
    });
    renderAt("/settings/gateways");
    fireEvent.click((await screen.findAllByRole("button", { name: "Add a gateway" }))[0]!);
    fireEvent.click(screen.getByText("Rent one at Sovereign Hybrid Compute"));
    // No account yet: SHC's terms must be accepted before Allod registers one.
    const make = screen.getByRole("button", { name: "Make the account" }) as HTMLButtonElement;
    expect(make.disabled).toBe(true);
    expect(screen.getByRole("link", { name: "terms of service" }).getAttribute("href")).toBe(terms);
    fireEvent.click(screen.getByLabelText(/I accept SHC's/));
    fireEvent.click(make);
    // Then its prices, per term; a year is picked and bought within a dollar cap.
    fireEvent.click(await screen.findByLabelText(/Yearly: /));
    expect(screen.getByText(/about 61,450 sats/)).toBeTruthy();
    // A year against 12 months of $7.32: $87.84 − $61.45.
    expect(screen.getByText("Saves $26.39 (30%) vs 12 monthly payments")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Buy for/ }));
    await waitFor(() => expect(bodies.length).toBe(2));
    expect(bodies[0]).toEqual({ tos_accepted: true });
    expect(bodies[1]).toEqual({ provider: "shc", term: "year", cap: { currency: "USD", amount: 77 }, auto_renew: true });
    expect(await screen.findByText("Sovereign Hybrid Compute", { selector: "span" })).toBeTruthy();
  });

  it("points an own address at another wallet over Nostr Wallet Connect", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let patch = "";
    const address = {
      id: 8,
      domain_id: 2,
      username: "pay",
      address: "pay@example.org",
      target: "main",
      account_name: "Main",
      lnurl_enabled: true,
      bip353: true,
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => ({ domains: [{ id: 2, name: "example.org", served: true, addresses: [address] }] }),
      "/api/addresses/8": (init) => {
        patch = String(init?.body);
        return { domains: [{ id: 2, name: "example.org", served: true, addresses: [] }], gateways: [], dns_providers: [] };
      },
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Open pay@example.org" }));
    fireEvent.change(screen.getByLabelText("Pays into"), { target: { value: "nwc" } });
    expect(screen.getByText(/answers LNURL only/)).toBeTruthy();
    const change = screen.getByRole("button", { name: "Change" }) as HTMLButtonElement;
    // Nothing to send until a connection link is pasted.
    expect(change.disabled).toBe(true);
    const link = `nostr+walletconnect://${"ab".repeat(32)}?relay=wss://relay.example&secret=${"cd".repeat(32)}`;
    fireEvent.change(screen.getByPlaceholderText("nostr+walletconnect://…"), { target: { value: link } });
    expect(change.disabled).toBe(false);
    fireEvent.click(change);
    await waitFor(() => expect(patch).not.toBe(""));
    expect(JSON.parse(patch)).toEqual({ target: "nwc", nwc_uri: link });
  });

  it("splits an own address's payments with a prism and keeps the rest", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let put = "";
    const emptyPrism = {
      splits: [],
      split_bps: 0,
      stats: {
        forwarded_msat: 0,
        failed_msat: 0,
        pending_msat: 0,
        pending_count: 0,
        failed_count: 0,
        skipped_msat: 0,
        payments: 0,
      },
    };
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => ({
        domains: [
          {
            id: 2,
            name: "example.org",
            served: true,
            addresses: [
              {
                id: 8,
                domain_id: 2,
                username: "pay",
                address: "pay@example.org",
                target: "main",
                lnurl_enabled: true,
                bip353: true,
                prism: emptyPrism,
              },
            ],
          },
        ],
      }),
      "/api/addresses/8/prism": (init) => {
        put = String(init?.body);
        return { domains: [{ id: 2, name: "example.org", served: true, addresses: [] }], gateways: [], dns_providers: [] };
      },
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Open pay@example.org" }));
    fireEvent.click(screen.getByRole("tab", { name: /Prism/ }));
    // Background reading about prisms is one click away.
    expect(screen.getByRole("link", { name: /What is a prism\?/ }).getAttribute("href")).toBe(
      "https://dergigi.com/2023/03/12/lightning-prisms/",
    );
    expect(screen.getByText(/Nothing is split: every payment stays in this wallet/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Add a split" }));
    fireEvent.change(screen.getByLabelText("Destination of split 1"), { target: { value: "₿alice@example.org" } });
    fireEvent.change(screen.getByLabelText("Percentage of split 1"), { target: { value: "60" } });
    // A note is for the owner alone: it says whose wallet this is. It stays folded away
    // until asked for, so it does not take space from the split itself.
    fireEvent.click(screen.getByRole("button", { name: "Add note for split 1" }));
    fireEvent.change(screen.getByLabelText("Note for split 1"), { target: { value: "Alice's node" } });
    expect(screen.getByText("BIP-353")).toBeTruthy();
    // Recipients learn which address a split comes from; what payers wrote is passed on only
    // where the owner says so.
    expect(screen.getByText(/Split from pay@example\.org/)).toBeTruthy();
    const include = screen.getByLabelText("Include the payer's message in split 1") as HTMLInputElement;
    expect(include.checked).toBe(false);
    fireEvent.click(include);
    fireEvent.click(screen.getByRole("button", { name: "Add a split" }));
    fireEvent.change(screen.getByLabelText("Destination of split 2"), { target: { value: "bob@example.org" } });
    fireEvent.change(screen.getByLabelText("Percentage of split 2"), { target: { value: "50" } });
    // A plain name may be either: it is not called LNURL unless it says so.
    expect(screen.getByText("BIP-353 or LNURL")).toBeTruthy();

    // More than 100% is refused before anything is saved.
    expect(screen.getAllByText("The splits add up to more than 100%.").length).toBeGreaterThan(0);
    const save = screen.getByRole("button", { name: "Save splits" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);

    fireEvent.change(screen.getByLabelText("Percentage of split 2"), { target: { value: "25" } });
    expect(screen.getByText("85% forwarded in 2 splits")).toBeTruthy();
    expect(screen.getByText("15% stays in this wallet")).toBeTruthy();
    expect(save.disabled).toBe(false);
    fireEvent.click(save);
    await waitFor(() => expect(put).not.toBe(""));
    expect(JSON.parse(put)).toEqual({
      splits: [
        { destination: "₿alice@example.org", percent_bps: 6000, note: "Alice's node", include_message: true },
        { destination: "bob@example.org", percent_bps: 2500, note: "", include_message: false },
      ],
    });
  });

  it("shows what a prism could not send and retries the failed payouts", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let retried = false;
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/prism/failures": () => ({
        failed_count: 2,
        failed_msat: 25_000,
        addresses: [{ address_id: 8, address: "pay@example.org", failed_count: 2, failed_msat: 25_000 }],
      }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => ({
        domains: [
          {
            id: 2,
            name: "example.org",
            served: true,
            addresses: [
              {
                id: 8,
                domain_id: 2,
                username: "pay",
                address: "pay@example.org",
                target: "main",
                lnurl_enabled: true,
                bip353: true,
                prism: {
                  splits: [
                    {
                      id: 1,
                      destination: "bob@example.org",
                      note: "Rent to Bob",
                      kind: "bip353",
                      position: 0,
                      percent_bps: 5000,
                      forwarded_msat: 40_000,
                      failed_msat: 25_000,
                      pending_msat: 0,
                      pending_count: 0,
                      failed_count: 2,
                      skipped_msat: 0,
                      last_error: "no route to the destination",
                    },
                  ],
                  split_bps: 5000,
                  stats: {
                    forwarded_msat: 40_000,
                    failed_msat: 25_000,
                    pending_msat: 0,
                    pending_count: 0,
                    failed_count: 2,
                    skipped_msat: 0,
                    payments: 4,
                  },
                },
              },
            ],
          },
        ],
      }),
      "/api/addresses/8/prism/retry": () => {
        retried = true;
        return {
          domains: [
            {
              id: 2,
              name: "example.org",
              served: true,
              addresses: [
                {
                  id: 8,
                  domain_id: 2,
                  username: "pay",
                  address: "pay@example.org",
                  target: "main",
                  lnurl_enabled: true,
                  bip353: true,
                  prism: {
                    splits: [],
                    split_bps: 0,
                    stats: {
                      forwarded_msat: 0,
                      failed_msat: 0,
                      pending_msat: 0,
                      pending_count: 0,
                      failed_count: 0,
                      skipped_msat: 0,
                      payments: 0,
                    },
                  },
                },
              ],
            },
          ],
          gateways: [],
          dns_providers: [],
        };
      },
    });
    renderAt("/settings/lightning-addresses");
    // The list itself shows what the prism forwards, and what it could not send.
    expect(await screen.findByText("50%")).toBeTruthy();
    expect(screen.getByText("25 sats not sent")).toBeTruthy();
    // The warning follows into the settings sections and the main menu (desktop and mobile).
    expect((await screen.findAllByLabelText("2 prism payouts could not be sent")).length).toBeGreaterThanOrEqual(2);
    expect(screen.getByText("25 sats failed to send")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open pay@example.org" }));
    fireEvent.click(screen.getByRole("tab", { name: /Prism/ }));
    // What the server found for the plain name when it saved it.
    expect(screen.getByText("BIP-353")).toBeTruthy();
    // The owner's own note comes back with the split, folded into one discreet line.
    expect(screen.getByText("Rent to Bob")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Edit note for split 1" })).toBeTruthy();
    // The amount that never arrived stays visible, per split and in total.
    expect(screen.getByText("25 sats not sent (2)")).toBeTruthy();
    expect(screen.getByText(/could not be sent, in 2 payouts/)).toBeTruthy();
    expect(screen.getByText("Last error: no route to the destination")).toBeTruthy();
    expect(screen.getByText("40 sats forwarded")).toBeTruthy();
    expect(screen.getByText(/40 sats forwarded so far, over 4 payments/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Retry now/ }));
    await waitFor(() => expect(retried).toBe(true));
    expect(await screen.findByText("Sending the failed splits again.")).toBeTruthy();
  });

  it("shows a prism's payout history and clears what a split could not send", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const now = Math.floor(Date.now() / 1000);
    let cleared: string | null = null;
    let historyCalls = 0;
    const address = (failed: number) => ({
      id: 8,
      domain_id: 2,
      username: "pay",
      address: "pay@example.org",
      target: "main",
      lnurl_enabled: true,
      bip353: true,
      prism: {
        splits: [
          {
            id: 1,
            destination: "bob@example.org",
            note: "Rent to Bob",
            kind: "bip353",
            position: 0,
            percent_bps: 5000,
            forwarded_msat: 40_000,
            failed_msat: failed ? 25_000 : 0,
            pending_msat: 0,
            pending_count: 0,
            failed_count: failed,
            skipped_msat: 0,
          },
        ],
        split_bps: 5000,
        stats: {
          forwarded_msat: 40_000,
          failed_msat: failed ? 25_000 : 0,
          pending_msat: 0,
          pending_count: 0,
          failed_count: failed,
          skipped_msat: 0,
          payments: 4,
        },
      },
    });
    const domains = (failed: number) => ({
      domains: [{ id: 2, name: "example.org", served: true, addresses: [address(failed)] }],
      gateways: [],
      dns_providers: [],
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/prism/failures": () => ({
        failed_count: 2,
        failed_msat: 25_000,
        addresses: [{ address_id: 8, address: "pay@example.org", failed_count: 2, failed_msat: 25_000 }],
      }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => domains(2),
      "/api/addresses/8/prism/payouts": () => {
        historyCalls += 1;
        if (historyCalls === 1) {
          return {
            payouts: [
              {
                id: 3,
                destination: "bob@example.org",
                note: "Rent to Bob",
                kind: "bip353",
                amount_msat: 25_000,
                fee_msat: 0,
                percent_bps: 5000,
                state: "FAILED",
                attempts: 8,
                last_error: "no route to the destination",
                created_at: now - 120,
                updated_at: now - 60,
                paid_at: null,
              },
            ],
            next_before_id: 3,
          };
        }
        return {
          payouts: [
            {
              id: 2,
              destination: "bob@example.org",
              note: "Rent to Bob",
              kind: "bip353",
              amount_msat: 40_000,
              fee_msat: 1_000,
              percent_bps: 5000,
              state: "PAID",
              attempts: 1,
              last_error: null,
              created_at: now - 3600,
              updated_at: now - 3500,
              paid_at: now - 3500,
            },
          ],
          next_before_id: null,
        };
      },
      "/api/addresses/8/prism/reset": (init) => {
        cleared = String(init?.body);
        return domains(0);
      },
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Open pay@example.org" }));
    fireEvent.click(screen.getByRole("tab", { name: /Prism/ }));

    // The history is one fold away and loads when opened.
    fireEvent.click(screen.getByRole("button", { name: "Payout history" }));
    expect(await screen.findByText("8 tries")).toBeTruthy();
    expect(screen.getByText(/no route to the destination/)).toBeTruthy();
    expect(screen.getByText(/Rent to Bob · bob@example.org/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Show older" }));
    expect(await screen.findByText("1 try")).toBeTruthy();
    expect(screen.getByText("fee 1 sats")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Show older" })).toBeNull();

    // Clearing the failed total asks once, then sends nothing: it marks it canceled.
    fireEvent.click(screen.getByRole("button", { name: "Clear failed" }));
    expect(screen.getByText("Clear 25 sats?")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Yes, clear" }));
    await waitFor(() => expect(cleared).not.toBeNull());
    expect(JSON.parse(cleared!)).toEqual({ split_id: 1 });
    expect(
      await screen.findByText("The failed amount of this split is cleared; nothing was sent."),
    ).toBeTruthy();
  });

  it("shows the offer behind a registry address in its dialog", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => ({
        status: { errors: [], synced_at: null },
        twelve_cash: [{ target: "main", address: "calm.fox@twelve.cash", offer_id: "o2", custom: false, verified: true, active: true, created_at: 1 }],
        clank: [],
        alby: [],
        zeus: null,
        prefs: {},
      }),
      "/api/domains": () => ({ domains: [], gateways: [], dns_providers: [], njalla_purchase: null }),
      "/api/offers": () => [
        { offer_id: "o1", offer: "lno1other", app_id: null, amount_msat: null, description: null, state: "active", expires_at: null, created_at: 1 },
        { offer_id: "o2", offer: "lno1twelvecashoffer", app_id: null, amount_msat: null, description: null, state: "active", expires_at: null, created_at: 1 },
      ],
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Open calm.fox@twelve.cash" }));
    expect(await screen.findByText("lno1twelvecashoffer")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Copy offer/ })).toBeTruthy();
    expect(screen.queryByText("lno1other")).toBeNull();
  });

  it("shows the invoice when the wallet cannot pay for a name", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const invoice = "lnbc50u1p3exampleinvoice";
    const data = { status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {}, twelve_cash_available: true, clank_available: true };
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => data,
      "/api/public-name/twelve-cash/buy": () =>
        new Response(
          JSON.stringify({ error: { code: "CONFLICT", message: "paying for the name failed: insufficient balance", invoice } }),
          { status: 409 },
        ),
      "/api/public-name/refresh": () => data,
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Add a Lightning address" }));
    fireEvent.click(screen.getByRole("button", { name: "Choose BIP-353" }));
    fireEvent.click(await screen.findByText(/twelve\.cash · your name/));
    fireEvent.change(screen.getByPlaceholderText("satoshi"), { target: { value: "satoshi" } });
    fireEvent.click(screen.getByText(/^Buy for /));
    fireEvent.click(await screen.findByText(/^Pay 5,000 sats$/));
    expect(await screen.findByText("Pay from another wallet")).toBeTruthy();
    expect(screen.getByText(invoice)).toBeTruthy();
    fireEvent.click(screen.getByText("I paid it — check now"));
    await waitFor(() => expect(screen.queryByText("Pay from another wallet")).toBeNull());
  });

  it("takes the clank.money payment proof after paying from another wallet", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const invoice = "lnbc9990n1pexampleinvoice";
    const data = { status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {}, twelve_cash_available: true, clank_available: true };
    let proof = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => data,
      "/api/public-name/clank": () =>
        new Response(
          JSON.stringify({ error: { code: "CONFLICT", message: "paying for the name failed: insufficient balance", invoice } }),
          { status: 409 },
        ),
      "/api/public-name/clank/proof": (init) => {
        proof = String(init?.body);
        return data;
      },
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Add a Lightning address" }));
    fireEvent.click(screen.getByRole("button", { name: "Choose BIP-353" }));
    fireEvent.click(await screen.findByText(/clank\.money · your name/));
    fireEvent.change(screen.getByPlaceholderText("mynode"), { target: { value: "mynode" } });
    fireEvent.click(screen.getByText(/^Buy for up to/));
    expect(await screen.findByText("Pay from another wallet")).toBeTruthy();
    expect(screen.getByText(invoice)).toBeTruthy();
    const preimage = "ab".repeat(32);
    fireEvent.change(screen.getByPlaceholderText("64 hex characters"), { target: { value: preimage } });
    fireEvent.click(screen.getByText("Finish registration"));
    await waitFor(() => expect(JSON.parse(proof)).toEqual({ target: "main", preimage }));
  });

  it("shows the BIP-353 DNS records tab only on a BIP-353 address", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const txtName = "pay.user._bitcoin-payment.example.org.";
    const address = (id: number, username: string, bip353: boolean) => ({
      id,
      domain_id: 2,
      username,
      address: `${username}@example.org`,
      target: "main",
      lnurl_enabled: true,
      bip353,
      verified: bip353,
      record_name: bip353 ? txtName : null,
    });
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [], total: 0 }),
      "/api/public-name": () => ({ status: { errors: [], synced_at: null }, twelve_cash: [], clank: [], alby: [], zeus: null, prefs: {} }),
      "/api/domains": () => ({
        domains: [
          {
            id: 2,
            name: "example.org",
            served: true,
            dns_provider_id: null,
            records: [
              { type: "A", name: "example.org.", value: "203.0.113.7", ok: true },
              { type: "TXT", name: txtName, value: "bitcoin:?lno=lno1pay", ok: true },
            ],
            addresses: [address(8, "pay", true), address(9, "tips", false)],
          },
        ],
      }),
    });
    renderAt("/settings/lightning-addresses");
    fireEvent.click(await screen.findByRole("button", { name: "Open pay@example.org" }));
    fireEvent.click(screen.getByRole("tab", { name: "BIP-353 DNS records" }));
    // Only the address's own TXT record: the A record belongs to the domain.
    expect(screen.getByText(txtName)).toBeTruthy();
    expect(screen.queryByText("203.0.113.7")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));

    // An LNURL-only address has no DNS record of its own.
    fireEvent.click(await screen.findByRole("button", { name: "Open tips@example.org" }));
    expect(screen.getByRole("tab", { name: /Prism/ })).toBeTruthy();
    expect(screen.queryByRole("tab", { name: /DNS records/ })).toBeNull();
  });

  it("creates account with new NIP-05 name and Lightning address", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const person = "ab".repeat(32);
    let nipBody = "";
    let addressBody = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/domains": () => ({ domains: [{ id: 2, name: "example.org", served: true, addresses: [] }] }),
      "/api/nip05": (init) => {
        if (init?.method === "POST") nipBody = String(init.body);
        return { names: [] };
      },
      "/api/accounts": () => ({ account: { ...account, id: 5, name: "Kids" }, pairing_uri: "nostr+walletconnect://test", bip353: null }),
      "/api/domains/2/addresses": (init) => {
        addressBody = String(init?.body);
        return { domains: [{ id: 2, addresses: [{ username: "kid", address: "kid@example.org", txt: "bitcoin:?lno=test", record_name: "kid.user._bitcoin-payment.example.org." }] }] };
      },
    });
    renderAt("/accounts/new");
    fireEvent.change(await screen.findByPlaceholderText("e.g. Kids, Phone, Shop"), { target: { value: "Kids" } });
    fireEvent.change(screen.getByLabelText("Nostr name (NIP-05) choice"), { target: { value: "new" } });
    fireEvent.change(screen.getByPlaceholderText("npub1…"), { target: { value: nip19.npubEncode(person) } });
    fireEvent.change(screen.getByPlaceholderText("alice"), { target: { value: "kid" } });
    fireEvent.click(screen.getByLabelText("Add Lightning address"));
    fireEvent.change(screen.getAllByPlaceholderText("alice")[1]!, { target: { value: "kid" } });
    fireEvent.click(screen.getByRole("button", { name: "Create account" }));
    await waitFor(() => expect(nipBody).not.toBe(""));
    await waitFor(() => expect(addressBody).not.toBe(""));
    expect(JSON.parse(nipBody).account_id).toBe(5);
    expect(JSON.parse(addressBody).target).toBe("5");
    expect(await screen.findByText("Nostr name (NIP-05):")).toBeTruthy();
    expect(screen.getByText("Lightning address:")).toBeTruthy();
  });

  it("creates an account for a Nostr profile and gives that person the new NIP-05 name", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const person = "ab".repeat(32);
    let identityProfile: Record<string, string> = { pubkey: person, name: "Kid", picture: "https://nostr.example/kid.png", nip05: "kid@primal.example", lud16: "kid@wallet.example" };
    let nipBody = "";
    let linked = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/domains": () => ({ domains: [{ id: 2, name: "example.org", served: true, addresses: [] }] }),
      "/api/nip05": (init) => {
        if (init?.method === "POST") nipBody = String(init.body);
        return { names: [] };
      },
      "/api/nostr/identity": () => ({ pubkey: person, npub: nip19.npubEncode(person), profile: identityProfile }),
      "/api/apps/icon-preview": () => ({ data_url: "data:image/png;base64,AAAA" }),
      "/api/accounts": () => ({ account: { ...account, id: 5, name: "Kids" }, pairing_uri: "nostr+walletconnect://test", bip353: null }),
      "/api/accounts/5/nostr": (init) => {
        linked = String(init?.body);
        return { ...account, nostr_pubkey: person };
      },
    });
    renderAt("/accounts/new");
    fireEvent.change(await screen.findByPlaceholderText("e.g. Kids, Phone, Shop"), { target: { value: "Kids" } });
    fireEvent.change(screen.getByLabelText("Nostr profile"), { target: { value: "kid@primal.example" } });
    fireEvent.click(screen.getByRole("button", { name: "Look up" }));
    expect(await screen.findByText(/Their profile: kid@primal.example · ⚡ kid@wallet.example/)).toBeTruthy();
    // Their picture, fetched by the node.
    await waitFor(() => expect(document.querySelector('img[src^="data:image/png"]')).toBeTruthy());
    // What their profile already has is not offered again.
    expect(screen.getByText(/already has a Nostr name \(kid@primal.example\) and a Lightning address \(kid@wallet.example\)/)).toBeTruthy();
    expect(screen.queryByLabelText("Nostr name (NIP-05) choice")).toBeNull();
    expect(screen.queryByLabelText("Add Lightning address")).toBeNull();
    // A profile without them: both offered, optional; a new NIP-05 name is for that person.
    identityProfile = { pubkey: person, name: "Kid" };
    fireEvent.click(screen.getByRole("button", { name: "Look up" }));
    fireEvent.change(await screen.findByLabelText("Nostr name (NIP-05) choice"), { target: { value: "new" } });
    expect(screen.getByLabelText("Add Lightning address")).toBeTruthy();
    expect(screen.getAllByText("(optional)").length).toBe(3);
    expect((screen.getByPlaceholderText("npub1…") as HTMLInputElement).value).toBe(nip19.npubEncode(person));
    fireEvent.click(screen.getByRole("button", { name: "Create account" }));
    await waitFor(() => expect(JSON.parse(linked)).toEqual({ nostr: person }));
    await waitFor(() => expect(JSON.parse(nipBody).npub).toBe(nip19.npubEncode(person)));
  });

  it("shows the names a linked profile uses and offers Allod's instead", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const kid = "ee".repeat(32);
    const linkedAccount = { ...account, nostr_pubkey: kid, nostr_icon: null };
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [linkedAccount], total: 1 }),
      "/api/accounts/5": () => linkedAccount,
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/nip05": () => ({ names: [] }),
      "/api/domains": () => ({ domains: [{ id: 2, name: "example.org", served: true, addresses: [{ id: 8, domain_id: 2, username: "pay", address: "pay@example.org", target: "5", lnurl_enabled: true, bip353: true }] }] }),
      "/api/profiles": () => [{ pubkey: kid, name: "Kid", nip05: "Kiddo@primal.example", lud16: "kid@wallet.example" }],
    });
    renderAt("/accounts/5");
    fireEvent.click(await screen.findByRole("button", { name: "Nostr profile Kid" }));
    const dialog = await screen.findByRole("dialog", { name: "Nostr profile" });
    const names = within(dialog).getByRole("group", { name: "Names in their profile" });
    expect(within(names).getByText("Kiddo@primal.example")).toBeTruthy();
    expect(within(names).getByText("kid@wallet.example")).toBeTruthy();
    // The account has a Lightning address from Allod: the person is asked to use it.
    expect(within(names).getByText("pay@example.org")).toBeTruthy();
    // No NIP-05 name from Allod yet: one is offered, for that person, named as they are elsewhere.
    fireEvent.click(within(names).getByRole("button", { name: "Use a Nostr name from Allod" }));
    const add = await screen.findByRole("dialog", { name: "Add a Nostr name (NIP-05)" });
    expect((within(add).getByPlaceholderText("alice") as HTMLInputElement).value).toBe("kiddo");
    expect(within(add).getByDisplayValue(nip19.npubEncode(kid))).toBeTruthy();
  });

  it("shows identity pills on account header and can unlink them", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let nipPatch = "";
    let addressPatch = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/5": () => account,
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/nip05": () => ({ names: [{ id: 4, account_id: 5, domain_id: 2, domain: "example.org", username: "kid", pubkey: "ab".repeat(32), npub: nip19.npubEncode("ab".repeat(32)) }] }),
      "/api/nip05/4": (init) => { nipPatch = String(init?.body); return { names: [] }; },
      "/api/domains": () => ({ domains: [{ id: 2, name: "example.org", served: true, addresses: [{ id: 8, domain_id: 2, username: "pay", address: "pay@example.org", target: "5", lnurl_enabled: true, bip353: true }] }] }),
      "/api/addresses/8": (init) => { addressPatch = String(init?.body); return { domains: [] }; },
    });
    renderAt("/accounts/5");
    expect(await screen.findByRole("button", { name: "Manage Lightning address pay@example.org" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "+ Nostr name (NIP-05)" })).toBeNull();
    expect(screen.queryByRole("button", { name: "+ Lightning address" })).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Manage NIP-05 kid@example.org" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove or unlink" }));
    fireEvent.click(screen.getByRole("button", { name: "Keep Nostr name (NIP-05), unlink account" }));
    await waitFor(() => expect(JSON.parse(nipPatch).account_id).toBeNull());
    fireEvent.click(screen.getByRole("button", { name: "Manage Lightning address pay@example.org" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove or unlink" }));
    fireEvent.click(screen.getByRole("button", { name: "Keep address, move payments to Main" }));
    await waitFor(() => expect(JSON.parse(addressPatch).target).toBe("main"));
  });

  it("gives an account its own picture over its NIP-05 profile picture, and back", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const local = `/api/avatars/${"c4".repeat(32)}.webp`;
    let current: typeof account & { icon?: string | null } = { ...account, icon: null };
    let uploaded: { method?: string; body?: unknown } | null = null;
    let patched = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [current], total: 1 }),
      "/api/accounts/5": () => current,
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/nip05": () => ({ names: [{ id: 4, account_id: 5, domain_id: 2, domain: "example.org", username: "kid", pubkey: "ab".repeat(32), npub: nip19.npubEncode("ab".repeat(32)) }] }),
      "/api/profiles": () => [{ pubkey: "ab".repeat(32), picture: "https://nostr.example/kid.png" }],
      "/api/apps/5/avatar": (init) => {
        uploaded = { method: init?.method, body: init?.body };
        current = { ...current, icon: local };
        return current;
      },
      "/api/apps/5": (init) => {
        patched = String(init?.body);
        current = { ...current, icon: null };
        return current;
      },
    });
    renderAt("/accounts/5");
    const header = async () => (await screen.findByRole("heading", { name: "Kids" })).parentElement!;
    // No picture of its own: the Nostr profile picture of its NIP-05 name.
    await waitFor(async () => expect((await header()).querySelector("img")?.getAttribute("src")).toBe("https://nostr.example/kid.png"));

    fireEvent.click(screen.getByRole("button", { name: "Picture" }));
    const dialog = await screen.findByRole("dialog", { name: "Account picture" });
    expect(within(dialog).getByText("The Nostr profile picture of kid@example.org.")).toBeTruthy();
    const file = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], "me.png", { type: "image/png" });
    fireEvent.change(within(dialog).getByLabelText("Upload a picture"), { target: { files: [file] } });
    await waitFor(() => expect(uploaded).not.toBeNull());
    expect(uploaded!.method).toBe("PUT");
    expect(uploaded!.body).toBeInstanceOf(Blob);
    // The uploaded one wins over the Nostr one.
    await waitFor(async () => expect((await header()).querySelector("img")?.getAttribute("src")).toBe(local));

    fireEvent.click(screen.getByRole("button", { name: "Picture" }));
    const again = await screen.findByRole("dialog", { name: "Account picture" });
    expect(within(again).getByText("Chosen by you.")).toBeTruthy();
    expect(within(again).getByText(/instead of the Nostr profile picture of kid@example.org/)).toBeTruthy();
    fireEvent.click(within(again).getByRole("button", { name: "Use the Nostr profile picture of kid@example.org" }));
    await waitFor(() => expect(JSON.parse(patched)).toEqual({ icon: null }));
    await waitFor(async () => expect((await header()).querySelector("img")?.getAttribute("src")).toBe("https://nostr.example/kid.png"));
  });

  it("links an account to a Nostr profile and shows the picture the node kept", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const kid = "ee".repeat(32);
    const kept = `/api/avatars/${"e1".repeat(32)}.png`;
    let current: typeof account & { nostr_pubkey?: string | null; nostr_icon?: string | null } = { ...account, nostr_pubkey: null, nostr_icon: null };
    let looked = "";
    let linked = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [current], total: 1 }),
      "/api/accounts/5": () => current,
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
      "/api/nip05": () => ({ names: [] }),
      "/api/profiles": () => [{ pubkey: kid, name: "Kid" }],
      "/api/nostr/identity": () => {
        looked = "yes";
        return { pubkey: kid, npub: nip19.npubEncode(kid), profile: { pubkey: kid, name: "Kid", picture: "https://nostr.example/kid.png" } };
      },
      "/api/apps/icon-preview": () => ({ data_url: "data:image/png;base64,AAAA" }),
      "/api/accounts/5/nostr": (init) => {
        linked = String(init?.body);
        current = { ...current, nostr_pubkey: kid, nostr_icon: kept };
        return current;
      },
    });
    renderAt("/accounts/5");
    fireEvent.click(await screen.findByRole("button", { name: /Nostr profile/ }));
    const dialog = await screen.findByRole("dialog", { name: "Nostr profile" });
    expect(within(dialog).getByText(/apps that use the account do not/)).toBeTruthy();
    fireEvent.change(within(dialog).getByLabelText("Nostr profile"), { target: { value: "kid@nostr.example" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Look up" }));
    await waitFor(() => expect(looked).toBe("yes"));
    // The preview comes through the node, never from the profile's site.
    await waitFor(() => expect(within(dialog).getByText("Kid").closest("div")!.parentElement!.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,AAAA"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Link" }));
    await waitFor(() => expect(JSON.parse(linked)).toEqual({ nostr: kid }));
    // The account shows the picture the node kept; the chip names the profile.
    const header = (await screen.findByRole("heading", { name: "Kids" })).parentElement!;
    await waitFor(() => expect(header.querySelector("img")?.getAttribute("src")).toBe(kept));
    expect(await screen.findByRole("button", { name: "Nostr profile Kid" })).toBeTruthy();
  });

  it("says a payer's comment once in Activity when it is also the description", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const base = { direction: "incoming", payment_type: "internal", state: "SETTLED", amount_msat: 4_000, fee_msat: 0, labels: [], created_at: 1, updated_at: 1, settled_at: 1, self_payment: true, hold: false, jit: false };
    const split = "Split from prism@example.org";
    mockApi({
      "/api/info": () => info(true),
      "/api/transactions": () => ({
        items: [
          { ...base, public_id: "s1", description: split, counterparty: { comment: split, source: "lnurl" } },
          { ...base, public_id: "s2", description: "Coffee", counterparty: { comment: "thanks", source: "lnurl" } },
        ],
        total: 2,
      }),
      "/api/nip05": () => ({ names: [] }),
    });
    renderAt("/activity");
    const row = (await screen.findByText(split)).closest("button")!;
    expect(within(row).getAllByText(/Split from/)).toHaveLength(1);
    expect(screen.getByText("“thanks”")).toBeTruthy();
  });

  it("shows each payment's account and connection pictures in Activity and its details", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const accountPic = `/api/avatars/${"a1".repeat(32)}.png`;
    const appPic = `/api/avatars/${"b2".repeat(32)}.png`;
    const base = { direction: "incoming", payment_type: "bolt11", state: "SETTLED", amount_msat: 1_000_000, fee_msat: 0, labels: [], created_at: 1, updated_at: 1, settled_at: 1, self_payment: false, hold: false, jit: false };
    const inAccount = {
      ...base,
      public_id: "a1",
      app_id: 9,
      description: "Pocket money",
      account: { id: 5, name: "Kids", app_pubkey: "cc".repeat(32), icon: accountPic, nostr_icon: null, nostr_pubkey: null },
      connection: { id: 9, name: "Kid's phone", icon: appPic },
    };
    const onMain = { ...base, public_id: "m1", app_id: 3, description: "Coffee", account: null, connection: { id: 3, name: "Damus", icon: null } };
    mockApi({
      "/api/info": () => info(true),
      "/api/transactions": () => ({ items: [inAccount, onMain], total: 2 }),
      "/api/transactions/a1": () => inAccount,
      "/api/nip05": () => ({ names: [] }),
    });
    renderAt("/activity");
    const row = (await screen.findByText("Pocket money")).closest("button")!;
    expect(row.querySelector(`img[src="${accountPic}"]`)).toBeTruthy();
    expect(row.querySelector(`img[src="${appPic}"]`)).toBeTruthy();
    expect(within(row).getByText("Kids")).toBeTruthy();
    // Main has no account picture; a connection without an icon shows none either.
    const main = screen.getByText("Coffee").closest("button")!;
    expect(main.querySelector("img")).toBeNull();
    expect(within(main).queryByText("Damus")).toBeNull();

    fireEvent.click(row);
    const dialog = await screen.findByRole("dialog", { name: "Pocket money" });
    expect(within(dialog).getByText("Kids")).toBeTruthy();
    expect(within(dialog).getByText("Kid's phone")).toBeTruthy();
    expect(dialog.querySelector(`img[src="${accountPic}"]`)).toBeTruthy();
    expect(dialog.querySelector(`img[src="${appPic}"]`)).toBeTruthy();
  });

  it("shows the fee as a share of settled outgoing payment amount", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const base = { payment_type: "bolt11", state: "SETTLED", labels: [], created_at: 1, updated_at: 1, self_payment: false, hold: false, jit: false };
    const paid = { ...base, public_id: "paid", direction: "outgoing", description: "Paid", amount_msat: 2_000_000, fee_msat: 3_000 };
    const free = { ...base, public_id: "free", direction: "outgoing", description: "Free", amount_msat: 2_000_000, fee_msat: 0 };
    const received = { ...base, public_id: "received", direction: "incoming", description: "Received", amount_msat: 2_000_000, fee_msat: 0 };
    mockApi({
      "/api/info": () => info(true),
      "/api/transactions": () => ({ items: [paid, free, received], total: 3 }),
      "/api/transactions/paid": () => paid,
      "/api/transactions/free": () => free,
      "/api/transactions/received": () => received,
    });
    renderAt("/activity");

    fireEvent.click(await screen.findByRole("button", { name: /Paid/ }));
    let dialog = await screen.findByRole("dialog", { name: "Paid" });
    expect(await within(dialog).findByText("3 sats (0.15%)")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));

    fireEvent.click(screen.getByRole("button", { name: /Free/ }));
    dialog = await screen.findByRole("dialog", { name: "Free" });
    expect(await within(dialog).findByText("0 sats (0.00%)")).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));

    fireEvent.click(screen.getByRole("button", { name: /Received/ }));
    dialog = await screen.findByRole("dialog", { name: "Received" });
    expect(within(dialog).queryByText("Fee")).toBeNull();
  });

  it("suggests topping up the account of the contact being paid", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const carol = "cc".repeat(32);
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/settings": () => ({ fiat_currency: "none", fiat_sources: [] }),
      "/api/accounts": () => ({ items: [{ ...account, name: "Carol's", nostr_pubkey: carol }], total: 1 }),
      "/api/contacts": () => ({ discovering: false, contacts: [
        { pubkey: carol, name: "Carol", lud16: "carol@pay.example", pay_target: "carol@pay.example", targets: [{ kind: "lightning_address", value: "carol@pay.example", source: "profile" }] },
      ] }),
      "/api/payments/decode": () => ({ kind: "lnurl", amount_msat: null, description: "Carol", min_msat: 1000, max_msat: 1000000, comment_allowed: 0, network_ok: true, is_expired: false, self_payment: false }),
    });
    renderAt("/send");
    const input = await screen.findByPlaceholderText(/contact's name/);
    fireEvent.change(input, { target: { value: "car" } });
    await screen.findByRole("option", { name: /Carol/ });
    fireEvent.keyDown(input, { key: "Enter" });
    const top = await screen.findByRole("link", { name: "Top it up from Main instead" });
    expect(top.getAttribute("href")).toBe("/accounts/5?move=topup");
  });

  it("closes a funded account only after typing its name and signing the sweep", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "extension" }));
    let deleted: { url: string; headers: Record<string, string> } | null = null;
    const fetchMock = mockApi({
      "/api/info": () => info(true),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/5": () => account,
      "/api/accounts/5/statement": () => ({ items: [], total: 0, balance_msat: 70_000_000 }),
      "/api/balances": () => balances,
    });
    const original = fetchMock.getMockImplementation()!;
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "DELETE") {
        deleted = { url, headers: init.headers as Record<string, string> };
        return new Response(JSON.stringify({ account: { ...account, closed_at: 2 }, sweep: null }), { status: 200 });
      }
      return original(url, init);
    });
    renderAt("/accounts/5");
    fireEvent.click(await screen.findByRole("button", { name: "Close account" }));
    const confirm = screen.getByRole("button", { name: /Sign, sweep to Main and close/ }) as HTMLButtonElement;
    expect(confirm.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Type Kids to confirm"), { target: { value: "Kids" } });
    expect(confirm.disabled).toBe(false);
    fireEvent.click(confirm);
    await waitFor(() => expect(deleted).not.toBeNull());
    const d = deleted!;
    expect(d.url).toBe("/api/accounts/5?sweep=true");
    expect(d.headers["X-Allod-Session"]).toBe("t");
    const event = JSON.parse(atob((d.headers.Authorization ?? "").replace("Nostr ", ""))) as NostrEvent;
    expect(verifyEvent(event)).toBe(true);
    expect(event.tags).toContainEqual(["u", `${window.location.origin}/api/accounts/5?sweep=true`]);
    expect(event.tags).toContainEqual(["method", "DELETE"]);
  });

  it("pays from the account chosen in Send", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let paid = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/balances": () => balances,
      "/api/contacts": () => ({ contacts: [], discovering: false }),
      "/api/payments/decode": () => ({
        kind: "bolt11",
        amount_msat: 1_000_000,
        description: "coffee",
        payee: null,
        expires_at: null,
        is_expired: false,
        network_ok: true,
        self_payment: false,
        address: null,
      }),
      "/api/payments": (init) => {
        paid = String(init?.body);
        return { public_id: "x", state: "SETTLED", amount_msat: 1_000_000, fee_msat: 0, settled_at: 1 };
      },
    });
    renderAt("/send");
    const select = (await screen.findByLabelText("Pay from")) as HTMLSelectElement;
    expect(select.value).toBe("main");
    fireEvent.change(select, { target: { value: "5" } });
    fireEvent.change(screen.getByPlaceholderText(/lnbc/), { target: { value: "lnbcrt10u1test" } });
    fireEvent.click(screen.getByRole("button", { name: /Review/ }));
    fireEvent.click(await screen.findByRole("button", { name: /^Pay$/ }));
    await waitFor(() => expect(paid).not.toBe(""));
    expect(JSON.parse(paid).from_app_id).toBe(5);
  });

  it("offers the most an account can send, leaving room for the fee, and takes 0 as a fee limit", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    let paid = "";
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [{ ...account, balance_msat: 1_000_000 }], total: 1 }),
      "/api/balances": () => balances,
      "/api/contacts": () => ({ contacts: [], discovering: false }),
      "/api/payments/decode": () => ({
        kind: "bolt12",
        amount_msat: null,
        description: "tips",
        payee: null,
        expires_at: null,
        is_expired: false,
        network_ok: true,
        self_payment: false,
        address: null,
      }),
      "/api/payments": (init) => {
        paid = String(init?.body);
        return { public_id: "x", state: "SETTLED", amount_msat: 1_000_000, fee_msat: 0, settled_at: 1 };
      },
    });
    renderAt("/send");
    fireEvent.change(await screen.findByLabelText("Pay from"), { target: { value: "5" } });
    fireEvent.change(screen.getByPlaceholderText(/lnbc/), { target: { value: "lno1test" } });
    fireEvent.click(screen.getByRole("button", { name: /Review/ }));
    const amount = (await screen.findByLabelText(/^Amount/)) as HTMLInputElement;
    fireEvent.change(amount, { target: { value: "1000" } });
    expect(screen.getByText(/You can send up to 990 sats/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Max: 990 sats" }));
    expect(amount.value).toBe("990");
    expect(screen.queryByText(/You can send up to/)).toBeNull();

    const fee = screen.getByLabelText(/Maximum routing fee/);
    fireEvent.change(fee, { target: { value: "none" } });
    expect((screen.getByRole("button", { name: /^Pay$/ }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(fee, { target: { value: "0" } });
    fireEvent.click(screen.getByRole("button", { name: `Max: ${(1000).toLocaleString()} sats` }));
    fireEvent.click(screen.getByRole("button", { name: /^Pay$/ }));
    await waitFor(() => expect(paid).not.toBe(""));
    expect(JSON.parse(paid)).toMatchObject({ from_app_id: 5, amount_msat: 1_000_000, max_fee_msat: 0 });
  });

  it("shows a settled payment as one statement line with its fee", async () => {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    const line = { memo: "", created_at: 1, transaction_id: "x", direction: "outgoing", payment_type: "bolt11" };
    mockApi({
      "/api/info": () => info(true),
      "/api/health": () => ({ status: "ok", db: { ok: true }, ldk_server: { ok: true } }),
      "/api/accounts": () => ({ items: [account], total: 1 }),
      "/api/accounts/5": () => ({ ...account, connections: [] }),
      "/api/accounts/5/statement": () => ({
        items: [{ ...line, posting_id: 2, entry_kind: "payment_sent", description: "coffee", amount_msat: -300_120, fee_msat: 120, balance_msat: 70_000_000 }],
        total: 1,
        balance_msat: 70_000_000,
      }),
      "/api/balances": () => balances,
    });
    renderAt("/accounts/5");
    expect(await screen.findByText("coffee")).toBeTruthy();
    expect(screen.getByText("Payment sent · fee 1 sats")).toBeTruthy();
    expect(screen.getByText("−300")).toBeTruthy();
  });
});

describe("Allod versions", () => {
  const release = (version: string, notes: string) => ({ version, notes, published_at: 1797867396 });
  const update = (over: object = {}) => ({
    version: "0.9.0", seen: "0.9.0", can_install: false, newer: null, state: "idle", progress: null, message: null,
    error: null, last_error: null, lightning_restarts: "if_changed", in_flight: { held: 0, next_deadline: null, sending: 0 },
    releases: [release("0.9.0", "- Ninth change"), release("0.8.2", "- Eighth change")],
    ...over,
  });
  const newer = {
    newer: "0.9.1",
    releases: [release("0.9.1", "- Tenth change\n\nImages on docker.io"), release("0.9.0", "- Ninth change")],
  };
  const signIn = () => setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });

  it("shows what a new version changed until closed, on the node", async () => {
    signIn();
    let seen: string | null = "0.8.2";
    mockApi({
      "/api/info": () => ({ ...info(true), version: "0.9.0" }),
      "/api/update": () => update({ seen }),
      "/api/update/seen": (init) => {
        expect(init?.method).toBe("POST");
        seen = "0.9.0";
        return new Response(null, { status: 204 });
      },
    });
    renderAt("/settings");
    const news = await screen.findByRole("region", { name: "What's new in Allod v0.9.0" });
    expect(within(news).getByText("Ninth change")).toBeTruthy();
    expect(within(news).queryByText("Eighth change")).toBeNull();
    fireEvent.click(within(news).getByRole("button", { name: /^Close/ }));
    await waitFor(() => expect(seen).toBe("0.9.0"));
    expect(screen.queryByRole("region", { name: /What's new/ })).toBeNull();
  });

  it("offers a donation below what is new, reviewed on Send before anything is paid", async () => {
    signIn();
    const decoded: string[] = [];
    let paid = false;
    mockApi({
      "/api/info": () => ({ ...info(true), version: "0.9.0", network: "bitcoin" }),
      "/api/update": () => update({ seen: "0.8.2" }),
      "/api/payments/decode": (init) => {
        decoded.push(JSON.parse(String(init?.body)).payment);
        return { kind: "lnurl", amount_msat: null, description: "Allod", min_msat: 1000, max_msat: 100_000_000_000, comment_allowed: 0, network_ok: true, is_expired: false, self_payment: false };
      },
      "/api/payments": () => {
        paid = true;
        return {};
      },
    });
    renderAt("/settings");
    const box = await screen.findByRole("group", { name: "Support Allod" });
    expect(within(box).getAllByRole("link").map((l) => l.textContent)).toEqual(["☕1,000 sats", "🍕5,000 sats", "🚀10,000 sats", "⚡Custom"]);
    fireEvent.click(within(box).getByRole("link", { name: "5,000 sats" }));
    const amount = () => screen.findByLabelText<HTMLInputElement>(/^Amount/);
    expect((await amount()).value).toBe("5000");
    expect(screen.getByDisplayValue("sats@allod.me")).toBeTruthy();
    // From Send itself, where the notice still is.
    fireEvent.click(screen.getByRole("link", { name: "10,000 sats" }));
    await waitFor(async () => expect((await amount()).value).toBe("10000"));
    fireEvent.click(screen.getByRole("link", { name: "Custom amount" }));
    await waitFor(async () => expect((await amount()).value).toBe(""));
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Pay" }).disabled).toBe(true);
    // The changelog has it too, and gets out of the way.
    fireEvent.click(screen.getByRole("button", { name: "All changes" }));
    const dialog = await screen.findByRole("dialog", { name: "Allod versions" });
    fireEvent.click(await within(dialog).findByRole("link", { name: "1,000 sats" }));
    await waitFor(async () => expect((await amount()).value).toBe("1000"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(new Set(decoded)).toEqual(new Set(["sats@allod.me"]));
    expect(paid).toBe(false);
  });

  it("asks for no donation on a test network", async () => {
    signIn();
    mockApi({ "/api/info": () => ({ ...info(true), version: "0.9.0" }), "/api/update": () => update({ seen: "0.8.2" }) });
    renderAt("/settings");
    await screen.findByRole("region", { name: "What's new in Allod v0.9.0" });
    expect(screen.queryByRole("group", { name: "Support Allod" })).toBeNull();
  });

  it("shows the changes of every version when the version is clicked", async () => {
    signIn();
    mockApi({ "/api/info": () => ({ ...info(true), version: "0.9.0" }), "/api/update": () => update() });
    renderAt("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "Allod v0.9.0" }));
    const dialog = await screen.findByRole("dialog", { name: "Allod versions" });
    expect(await within(dialog).findByText("v0.9.0 is the newest version.")).toBeTruthy();
    expect(screen.queryByRole("img", { name: /is available/ })).toBeNull();
    expect(within(dialog).getByText("Ninth change")).toBeTruthy();
    expect(within(dialog).getByText("Eighth change")).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: /Update to/ })).toBeNull();
  });

  it("tells about a newer version and how to get it where the platform updates Allod", async () => {
    signIn();
    mockApi({
      "/api/info": () => ({ ...info(true), version: "0.9.0", deployment: { mode: "managed", platform: "umbrel" } }),
      "/api/update": () => update(newer),
    });
    renderAt("/settings");
    const notice = await screen.findByRole("region", { name: "Allod v0.9.1 is available" });
    fireEvent.click(within(notice).getByRole("button", { name: "See changes" }));
    const dialog = await screen.findByRole("dialog", { name: "Allod versions" });
    expect(within(dialog).getByText("Tenth change")).toBeTruthy();
    expect(within(dialog).queryByText(/Images on docker.io/)).toBeNull();
    expect(await within(dialog).findByText(/App Store and choose Updates/)).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: /Update to/ })).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    fireEvent.click(within(notice).getByRole("button", { name: /^Close/ }));
    expect(screen.queryByRole("region", { name: /is available/ })).toBeNull();
    expect(localStorage.getItem("allod.update.dismissed")).toBe("0.9.1");
    // The version in Settings still says so.
    const version = screen.getByRole("button", { name: /^Allod v0\.9\.0/ });
    expect(within(version).getByRole("img", { name: "v0.9.1 is available" })).toBeTruthy();
  });

  it("installs a newer version after a fresh signature and follows the download", async () => {
    signIn();
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "extension" }));
    let sent: { body: string; headers: Record<string, string> } | null = null;
    const api: Record<string, (init?: RequestInit) => unknown> = {
      "/api/info": () => ({ ...info(true), version: "0.9.0" }),
      "/api/update": (init) => {
        if (init?.method !== "POST")
          return sent
            ? update({ can_install: true, state: "downloading", progress: { done: 50_000_000, total: 100_000_000 }, releases: [] })
            : update({ can_install: true, ...newer });
        sent = { body: String(init.body), headers: init.headers as Record<string, string> };
        return new Response(null, { status: 202 });
      },
    };
    mockApi(api);
    renderAt("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "See changes and update" }));
    fireEvent.click(await screen.findByRole("button", { name: "Update to v0.9.1" }));
    expect(screen.getByText(/There is no way back/)).toBeTruthy();
    // Docker replaces only what a release changes.
    expect(await screen.findByText(/The Lightning node and Bitcoin Core restart only if this version changes them/)).toBeTruthy();
    expect(sent).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign and update" }));
    expect(await screen.findByText(/^Downloading .* of /)).toBeTruthy();
    expect(JSON.parse(sent!.body)).toEqual({ version: "0.9.1", anyway: false });
    expect(sent!.headers["X-Allod-Session"]).toBe("t");
    const event = JSON.parse(atob((sent!.headers.Authorization ?? "").replace("Nostr ", ""))) as NostrEvent;
    expect(verifyEvent(event)).toBe(true);
    expect(event.tags).toContainEqual(["u", `${window.location.origin}/api/update`]);
  });

  it("shows how far the Docker updater is, in words and in the bar", async () => {
    signIn();
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "extension" }));
    let sent = false;
    mockApi({
      "/api/info": () => ({ ...info(true), version: "0.9.0" }),
      "/api/update": (init) => {
        if (init?.method === "POST") {
          sent = true;
          return new Response(null, { status: 202 });
        }
        return sent
          ? update({
              can_install: true,
              state: "working",
              message: "Downloading the images (2 of 4)",
              progress: { done: 70, total: 100 },
              releases: [],
            })
          : update({ can_install: true, ...newer });
      },
    });
    renderAt("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "See changes and update" }));
    fireEvent.click(await screen.findByRole("button", { name: "Update to v0.9.1" }));
    fireEvent.click(await screen.findByRole("button", { name: "Sign and update" }));
    expect(await screen.findByText("Downloading the images (2 of 4)…")).toBeTruthy();
    const bar = document.querySelector<HTMLElement>('[role="status"] .bg-accent');
    expect(bar?.style.width).toBe("70%");
  });
});

describe("updating over payments in flight", () => {
  const flying = { held: 1, next_deadline: 900_000, sending: 2 };
  const base = {
    version: "0.9.0", seen: "0.9.0", can_install: true, newer: "0.9.1", state: "idle", progress: null, message: null,
    error: null, last_error: null, in_flight: flying,
    releases: [{ version: "0.9.1", notes: "- New", published_at: 1 }, { version: "0.9.0", notes: "- Old", published_at: 1 }],
  };
  async function open(update: object, sent: string[]) {
    setSession({ token: "t", expires_at: Math.floor(Date.now() / 1000) + 3600, pubkey: pk });
    localStorage.setItem("allod.signer", JSON.stringify({ kind: "extension" }));
    mockApi({
      "/api/info": () => ({ ...info(true), version: "0.9.0" }),
      "/api/update": (init) => {
        if (init?.method !== "POST") return { ...base, ...update };
        sent.push(String(init.body));
        return new Response(null, { status: 202 });
      },
    });
    renderAt("/settings");
    fireEvent.click(await screen.findByRole("button", { name: "See changes and update" }));
  }

  it("asks for consent where the Lightning node always restarts", async () => {
    const sent: string[] = [];
    await open({ lightning_restarts: "always" }, sent);
    fireEvent.click(await screen.findByRole("button", { name: "Update to v0.9.1" }));
    expect(screen.getByText(/1 hold invoice waiting to be settled \(until block 900,000\), 2 payments being sent/)).toBeTruthy();
    const go = screen.getByRole<HTMLButtonElement>("button", { name: "Sign and update" });
    expect(go.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText("Update anyway"));
    expect(go.disabled).toBe(false);
    fireEvent.click(go);
    await waitFor(() => expect(sent.map((s) => JSON.parse(s))).toEqual([{ version: "0.9.1", anyway: true }]));
  });

  it("asks nothing with Docker unless the update found that the node restarts", async () => {
    const sent: string[] = [];
    await open({ lightning_restarts: "if_changed" }, sent);
    fireEvent.click(await screen.findByRole("button", { name: "Update to v0.9.1" }));
    expect(screen.getByText(/goes ahead only if the Lightning node keeps running/)).toBeTruthy();
    expect(screen.queryByLabelText("Update anyway")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign and update" }));
    await waitFor(() => expect(sent.map((s) => JSON.parse(s))).toEqual([{ version: "0.9.1", anyway: false }]));
  });

  it("offers to go on after it stopped for the Lightning node", async () => {
    await open({ lightning_restarts: "if_changed", state: "lightning_restart" }, []);
    expect(await screen.findByText("Stopped: this version restarts the Lightning node")).toBeTruthy();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Sign and update" }).disabled).toBe(true);
    expect(screen.getByLabelText("Update anyway")).toBeTruthy();
  });
});

describe("versionLabel", () => {
  it("prefixes release versions with v and keeps nightly names", () => {
    expect(versionLabel("0.2.3")).toBe("v0.2.3");
    expect(versionLabel("nightly-20261116-1600")).toBe("nightly-20261116-1600");
  });
});
