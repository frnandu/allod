import {
  ArrowsClockwise,
  CheckCircle,
  Cube,
  Eye,
  Globe,
  HardDrives,
  Plug,
  ShieldCheck,
} from "@phosphor-icons/react";
import { useState, type ReactNode } from "react";
import useSWR, { type KeyedMutator } from "swr";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../../components/ui/card";
import { Tabs } from "../../components/ui/extras";
import { Input, Label } from "../../components/ui/input";
import {
  fetcher,
  saveChainSource,
  startStandbyBitcoind,
  type ActiveChainSource,
  type ChainSourceRequest,
  type ChainSourceSettings,
  type ChainSourceView,
} from "../../lib/api";
import { cn } from "../../lib/utils";
import { SettingsGroup } from "./SettingsLayout";
import { WatchOnlyCard } from "./WatchOnly";

const KEY = "/api/settings/chain-source";

const KIND_NAME = { bitcoind: "Bitcoin Core", electrum: "Electrum", esplora: "Esplora" } as const;

/** What ALLOD_CHAIN means, for the "stack default" choice. */
const MODE_NAME: Record<string, string> = {
  bundled: "Bitcoin Core in this stack",
  "bundled-rest": "Bitcoin Core in this stack (REST)",
  "external-bitcoind": "Bitcoin Core node from the stack settings",
  // ldk-node has no Electrum client any more: the node moves to Esplora (ldk-electrum.sh).
  electrum: "Electrum server from the stack settings, moved to Esplora",
  esplora: "Esplora server from the stack settings",
};

function host(url: string): string {
  return url.replace(/^[a-z]+:\/\//, "");
}

type Tab = "chain" | "watch";

export function BitcoinSettings() {
  const [tab, setTab] = useState<Tab>("chain");
  return (
    <SettingsGroup title="Bitcoin" description="How your node reads the blockchain, and its on-chain wallet.">
      <Tabs
        tabs={[
          { id: "chain", label: "Chain source" },
          { id: "watch", label: "Watch-only wallet" },
        ]}
        value={tab}
        onChange={setTab}
      />
      {tab === "chain" && <ChainSourceCard />}
      {tab === "watch" && <WatchOnlyCard />}
    </SettingsGroup>
  );
}

function ChainSourceCard() {
  // Poll while the Lightning node restarts with a new source, or cannot start with it. A
  // source that stops working later shows too, a little slower.
  const { data, error, mutate } = useSWR<ChainSourceSettings>(KEY, fetcher, {
    refreshInterval: (d) => (d?.restart_pending || d?.problem ? 3000 : 15_000),
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Chain source</CardTitle>
        <CardDescription>Where your Lightning node reads the Bitcoin blockchain.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-6">
        {error && <Alert tone="danger" title="Could not load the chain source" />}
        {!data && !error && <p className="text-sm text-muted">Loading…</p>}
        {data && <CurrentSource data={data} />}
        {data && !data.editable && (
          <p className="text-sm text-muted">
            Allod does not manage this Lightning node; its chain source is set in LDK Server&apos;s configuration.
          </p>
        )}
        {data?.editable && <SourcePicker data={data} mutate={mutate} />}
      </CardContent>
    </Card>
  );
}

type Choice = "default" | "standby" | "bitcoind" | "custom" | string; // string: preset id

function initialChoice(data: ChainSourceSettings): Choice {
  const r = data.requested;
  if (!r || r.kind === "default") return "default";
  if (r.standby) return "standby";
  if (r.kind === "bitcoind") return "bitcoind";
  return data.presets.find((p) => p.kind === r.kind && p.url === r.url)?.id ?? "custom";
}

/** Stack defaults that read the chain from a Bitcoin Core node rather than a server. */
const NODE_MODES = new Set(["bundled", "bundled-rest", "external-bitcoind"]);

function SourcePicker({ data, mutate }: { data: ChainSourceSettings; mutate: KeyedMutator<ChainSourceSettings> }) {
  const r = data.requested;
  const saved = initialChoice(data);
  const [choice, setChoice] = useState<Choice>(saved);
  const [url, setUrl] = useState(() => (saved === "custom" && r?.kind === "esplora" ? (r.url ?? "") : ""));
  // An Electrum server chosen earlier, or in the stack settings: the node moved to Esplora.
  const fromElectrum = r?.kind === "electrum" || (choice === "default" && data.default_mode === "electrum");
  const [rpcAddress, setRpcAddress] = useState(r?.standby ? "" : (r?.rpc_address ?? ""));
  const [rpcUser, setRpcUser] = useState(r?.standby ? "" : (r?.rpc_user ?? ""));
  const [rpcPassword, setRpcPassword] = useState("");
  const [rpcAuth, setRpcAuth] = useState<"password" | "token">(r?.rpc_auth === "token" ? "token" : "password");
  const [rpcToken, setRpcToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const defaultName = MODE_NAME[data.default_mode ?? ""] ?? "The stack settings";
  const defaultIsNode = NODE_MODES.has(data.default_mode ?? "");
  const hasStoredSecret = r?.kind === "bitcoind" && !r.standby;
  const hasStoredPassword = hasStoredSecret && r?.rpc_auth !== "token";
  const hasStoredToken = hasStoredSecret && r?.rpc_auth === "token";
  const preset = data.presets.find((p) => p.id === choice);

  let picked: ChainSourceRequest | null = null;
  if (choice === "default") picked = { kind: "default" };
  else if (choice === "standby") picked = { kind: "bitcoind", standby: true };
  else if (choice === "bitcoind")
    picked =
      rpcAuth === "token"
        ? rpcAddress.trim() && (rpcToken.trim() || hasStoredToken)
          ? { kind: "bitcoind", rpc_address: rpcAddress.trim(), rpc_auth: "token", rpc_token: rpcToken.trim().replace(/^bearer\s+/i, "") }
          : null
        : rpcAddress.trim() && rpcUser.trim() && (rpcPassword || hasStoredPassword)
          ? { kind: "bitcoind", rpc_address: rpcAddress.trim(), rpc_auth: "password", rpc_user: rpcUser.trim(), rpc_password: rpcPassword }
          : null;
  else if (choice === "custom") picked = url.trim() ? { kind: "esplora", url: url.trim() } : null;
  else if (preset) picked = { kind: preset.kind, url: preset.url };

  const unchanged = !!picked && sameRequest(picked, r ?? { kind: "default" });
  const external = !!preset || choice === "custom" || (choice === "default" && !defaultIsNode);

  async function save() {
    if (!picked) return;
    setErr(null);
    setBusy(true);
    try {
      const saved = picked.standby ? await startStandbyBitcoind() : await saveChainSource(picked);
      await mutate(saved, { revalidate: false });
      setRpcPassword("");
      setRpcToken("");
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const tile = (id: Choice) => ({ selected: choice === id, current: saved === id, onSelect: () => setChoice(id) });
  const defaultTile = (
    <Tile
      {...tile("default")}
      icon={defaultIsNode ? <HardDrives /> : <Globe />}
      title={defaultName}
      badge={<Badge>Default</Badge>}
      privacy={defaultIsNode ? "private" : "shared"}
    >
      As configured when the stack was installed (ALLOD_CHAIN)
    </Tile>
  );

  return (
    <div className="space-y-6">
      <div className="space-y-5" role="radiogroup" aria-label="Chain source">
        <TileGroup title="Your own node" hint="Your node checks every block itself. No one else learns your addresses.">
          {defaultIsNode && defaultTile}
          {data.standby && (
            <Tile
              {...tile("standby")}
              icon={<Cube />}
              title="Allod's built-in node"
              badge={data.standby.enabled ? <Badge tone="ok">Running</Badge> : undefined}
              privacy="private"
            >
              Pruned Bitcoin Core inside this app. A first start downloads the blockchain (hours to days); the Lightning
              node waits for it.
            </Tile>
          )}
          <Tile {...tile("bitcoind")} icon={<HardDrives />} title="Your own Bitcoin Core node" privacy="private">
            A node you run elsewhere, reached over RPC
          </Tile>
          {choice === "bitcoind" && (
            <Panel>
              <div className="grid gap-3 sm:grid-cols-2">
                <div className="space-y-1 sm:col-span-2">
                  <Label htmlFor="rpc-address">RPC address</Label>
                  <Input id="rpc-address" value={rpcAddress} onChange={(e) => setRpcAddress(e.target.value)} placeholder="192.168.1.10:8332" />
                </div>
                <div className="flex gap-2 sm:col-span-2" role="radiogroup" aria-label="RPC authentication">
                  {(["password", "token"] as const).map((m) => (
                    <button
                      key={m}
                      type="button"
                      role="radio"
                      aria-checked={rpcAuth === m}
                      onClick={() => setRpcAuth(m)}
                      className={`rounded-lg border px-3 py-1 text-sm ${rpcAuth === m ? "border-accent bg-accent-soft/40" : "border-line text-muted"}`}
                    >
                      {m === "password" ? "User and password" : "Token"}
                    </button>
                  ))}
                </div>
                {rpcAuth === "password" ? (
                  <>
                    <div className="space-y-1">
                      <Label htmlFor="rpc-user">RPC user</Label>
                      <Input id="rpc-user" value={rpcUser} onChange={(e) => setRpcUser(e.target.value)} autoComplete="off" />
                    </div>
                    <div className="space-y-1">
                      <Label htmlFor="rpc-password">RPC password</Label>
                      <Input
                        id="rpc-password"
                        type="password"
                        value={rpcPassword}
                        onChange={(e) => setRpcPassword(e.target.value)}
                        autoComplete="new-password"
                        placeholder={hasStoredPassword ? "Unchanged" : ""}
                      />
                    </div>
                  </>
                ) : (
                  <div className="space-y-1 sm:col-span-2">
                    <Label htmlFor="rpc-token">RPC token (hex)</Label>
                    <Input
                      id="rpc-token"
                      type="password"
                      value={rpcToken}
                      onChange={(e) => setRpcToken(e.target.value)}
                      autoComplete="off"
                      placeholder={hasStoredToken ? "Unchanged" : ""}
                    />
                    <p className="text-xs text-muted">For nodes such as RBitcoin that take a token (Authorization: Bearer) instead of a user and password: the contents of the rpc.token file in its data folder, with its TCP RPC listener enabled. The RPC is plain HTTP, so the token travels unencrypted: use a trusted network or a secure tunnel for a node that is not on this machine.</p>
                  </div>
                )}
              </div>
              <p className="text-xs text-muted">
                The node must be reachable from the Lightning container. A pruned node works only while it still has the
                blocks since your Lightning node last read the chain.
              </p>
            </Panel>
          )}
        </TileGroup>

        <TileGroup title="A server" hint="Quick to start, no blockchain to download. The server sees your node's addresses.">
          {!defaultIsNode && defaultTile}
          {data.presets.map((p) => (
            <Tile
              key={p.id}
              {...tile(p.id)}
              icon={<Globe />}
              title={p.name}
              badge={<Badge>{KIND_NAME[p.kind]}</Badge>}
              privacy="shared"
            >
              <span className="font-mono break-all">{host(p.url)}</span>
            </Tile>
          ))}
          <Tile {...tile("custom")} icon={<Plug />} title="Your own Esplora server" privacy="yours">
            Any server you run or trust
          </Tile>
          {choice === "custom" && (
            <Panel>
              <div className="space-y-1">
                <Label htmlFor="chain-url">Server URL</Label>
                <Input
                  id="chain-url"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                  placeholder="https://esplora.example.com/api"
                />
              </div>
            </Panel>
          )}
        </TileGroup>
      </div>

      {fromElectrum && (
        <Alert tone="warn" title="Electrum servers are no longer supported">
          The Lightning node can no longer read the chain from an Electrum server, so it moved to an Esplora server: the
          same provider&apos;s when it has one, else the stack&apos;s. If it could not find one it waits: choose an Esplora
          server or a Bitcoin Core node here.
        </Alert>
      )}
      {err && <Alert tone="danger" title="Could not save">{err}</Alert>}
      <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface-2/60 p-4 sm:flex-row sm:items-center sm:justify-between">
        <p className="text-xs text-muted">
          {external && (
            <span className="block text-warn">An external server learns your node&apos;s on-chain addresses and its IP address.</span>
          )}
          Saving restarts the Lightning node, which takes about a minute; payments pause meanwhile.
        </p>
        <Button className="shrink-0" disabled={busy || !picked || (unchanged && !rpcPassword && !rpcToken)} onClick={() => void save()}>
          {busy ? <ArrowsClockwise size={16} className="animate-spin" /> : <CheckCircle size={16} />} Use this source
        </Button>
      </div>
    </div>
  );
}

/** Tiles in a grid; a settings `Panel` among the children spans the whole row under them. */
function TileGroup({ title, hint, children }: { title: string; hint: string; children: ReactNode }) {
  return (
    <div className="space-y-2">
      <div>
        <p className="text-[11px] font-medium tracking-wide text-muted uppercase">{title}</p>
        <p className="text-xs text-muted">{hint}</p>
      </div>
      <div className="grid gap-2 sm:grid-cols-2">{children}</div>
    </div>
  );
}

const PRIVACY = {
  private: { label: "Private", icon: ShieldCheck, className: "bg-ok/15 text-ok" },
  shared: { label: "Sees your addresses", icon: Eye, className: "bg-warn/15 text-warn" },
  yours: { label: "Private if you run it", icon: ShieldCheck, className: "bg-surface-2 text-muted" },
} as const;

function Tile({
  selected,
  current,
  onSelect,
  icon,
  title,
  badge,
  privacy,
  children,
}: {
  selected: boolean;
  current: boolean;
  onSelect: () => void;
  icon: ReactNode;
  title: string;
  badge?: ReactNode;
  privacy: keyof typeof PRIVACY;
  children: ReactNode;
}) {
  const p = PRIVACY[privacy];
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      onClick={onSelect}
      className={cn(
        "group relative flex h-full gap-3 rounded-xl border p-4 text-left text-sm transition",
        "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
        selected
          ? "border-accent bg-accent-soft/40 shadow-[0_8px_30px_-12px_var(--v-accent)]"
          : "border-line hover:-translate-y-0.5 hover:border-muted/40 hover:bg-surface-2",
      )}
    >
      <span
        className={cn(
          "flex size-9 shrink-0 items-center justify-center rounded-lg text-lg transition [&>svg]:size-5",
          selected ? "bg-accent text-accent-fg" : "bg-surface-2 text-muted group-hover:text-fg",
        )}
      >
        {icon}
      </span>
      <span className="min-w-0 flex-1 space-y-1.5">
        <span className="flex flex-wrap items-center gap-1.5 pr-6 font-medium">
          {title} {badge}
          {current && <Badge tone="accent">In use</Badge>}
        </span>
        <span className="block text-xs text-muted">{children}</span>
        <span className={cn("inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium", p.className)}>
          <p.icon size={12} weight="bold" /> {p.label}
        </span>
      </span>
      <CheckCircle
        size={20}
        weight="fill"
        aria-hidden
        className={cn("absolute top-3 right-3 text-accent transition", selected ? "scale-100 opacity-100" : "scale-50 opacity-0")}
      />
    </button>
  );
}

/** Settings of the selected source, just under the tiles. */
function Panel({ children }: { children: ReactNode }) {
  return <div className="space-y-3 rounded-xl border border-accent/30 bg-accent-soft/20 p-4 sm:col-span-2">{children}</div>;
}

function sameRequest(a: ChainSourceRequest, b: ChainSourceView): boolean {
  if (a.standby || b.standby) return !!a.standby === !!b.standby;
  return a.kind === b.kind && (a.url ?? "") === (b.url ?? "") && (a.rpc_address ?? "") === (b.rpc_address ?? "") && (a.rpc_user ?? "") === (b.rpc_user ?? "") && (a.rpc_auth ?? "password") === (b.rpc_auth ?? "password");
}

function describe(a: ActiveChainSource, requested: ChainSourceView | null): string {
  if (a.kind === "bitcoind" && requested?.standby && a.rpc_address === requested.rpc_address) {
    return "Allod's built-in node";
  }
  if (a.kind === "bitcoind") {
    const where = a.mode === "external-bitcoind" ? a.rpc_address : "this stack";
    return `Bitcoin Core${where ? ` · ${where}` : ""}`;
  }
  return `${KIND_NAME[a.kind]} · ${host(a.url ?? "")}`;
}

/** The source the node runs with now: a hero card, or the restart in progress. */
function CurrentSource({ data }: { data: ChainSourceSettings }) {
  if (data.problem) {
    return (
      <Alert tone="danger" title="The Lightning node cannot start with this chain source">
        <p>{data.problem}</p>
        <p>It keeps trying. Fix the node, or choose another source below.</p>
      </Alert>
    );
  }
  if (data.restart_pending) {
    return (
      <div className="card-wash-bitcoin flex items-center gap-4 rounded-2xl border border-line p-4">
        <span className="relative flex size-11 shrink-0 items-center justify-center rounded-xl bg-btc/15 text-btc">
          <ArrowsClockwise size={22} className="animate-spin [animation-duration:2.5s]" />
        </span>
        <div role="alert">
          <p className="font-medium">Restarting the Lightning node</p>
          <p className="text-sm text-muted">It starts again with the new chain source. This page updates when it is back.</p>
        </div>
      </div>
    );
  }
  if (!data.active) return null;
  const node = data.active.kind === "bitcoind";
  return (
    <div className="card-wash-bitcoin flex items-center gap-4 rounded-2xl border border-line p-4">
      <span className="flex size-11 shrink-0 items-center justify-center rounded-xl bg-btc text-white shadow-[0_8px_24px_-8px_var(--color-btc)]">
        {node ? <HardDrives size={22} weight="duotone" /> : <Globe size={22} weight="duotone" />}
      </span>
      <div className="min-w-0 flex-1">
        <p className="text-[11px] font-medium tracking-wide text-muted uppercase">In use</p>
        <p className="font-medium break-all">{describe(data.active, data.requested)}</p>
      </div>
      <div className="hidden shrink-0 flex-col items-end gap-1 sm:flex">
        <Badge>{data.network}</Badge>
        {node ? <Badge tone="ok">Private</Badge> : <Badge tone="warn">Server</Badge>}
      </div>
    </div>
  );
}
