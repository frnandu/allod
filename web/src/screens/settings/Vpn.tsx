import { Download, Plus, QrCode, Spinner, Trash } from "@phosphor-icons/react";
import { useEffect, useState } from "react";
import { QRCodeSVG } from "qrcode.react";
import { Link } from "react-router";
import useSWR from "swr";
import { api, fetcher } from "../../lib/api";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/card";
import { Input } from "../../components/ui/input";
import { SettingsGroup } from "./SettingsLayout";

type Vpn = { id: string; name: string; gateway_id: number; address: string };
type Gateway = { id: number; label: string; state: string; ipv4: string | null };
type VpnView = { available: boolean; gateways: Gateway[]; devices: Vpn[] };

function downloadConfig(text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = "allod-vpn.conf";
  link.click();
  URL.revokeObjectURL(url);
}

export function VpnSettings() {
  const { data, error, mutate } = useSWR<VpnView>("/api/settings/vpn", fetcher);
  const [name, setName] = useState("");
  const [gateway, setGateway] = useState<number>();
  const [revealed, setRevealed] = useState<{ id: string; config: string } | null>(null);
  const [working, setWorking] = useState<string | null>(null);
  const [actionError, setActionError] = useState("");
  const [feedback, setFeedback] = useState("");
  const busy = working !== null;
  const active = data?.gateways.filter((g) => g.state === "active") ?? [];
  const onlyGateway = active.length === 1 ? active[0] : undefined;
  const selectedGateway = onlyGateway?.id ?? gateway;

  useEffect(() => {
    const hide = () => { if (document.hidden) setRevealed(null); };
    document.addEventListener("visibilitychange", hide);
    return () => document.removeEventListener("visibilitychange", hide);
  }, []);

  async function add() {
    if (!name.trim() || selectedGateway == null) return;
    setActionError(""); setFeedback(""); setWorking(`Adding ${name.trim()}…`);
    try {
      await api.post("/api/settings/vpn", { name, gateway_id: selectedGateway });
      setName("");
      await mutate();
      setFeedback("Device added. Gateway should pick it up within a minute.");
    }
    catch (e) { setActionError(String(e)); }
    finally { setWorking(null); }
  }

  async function showConfig(device: Vpn, asQr: boolean) {
    setActionError(""); setWorking("Loading WireGuard config…");
    try {
      const config = await api.vpnConfig(device.id);
      if (asQr) setRevealed({ id: device.id, config });
      else downloadConfig(config);
    } catch (e) { setActionError(String(e)); }
    finally { setWorking(null); }
  }

  async function remove(device: Vpn) {
    setActionError(""); setFeedback(""); setWorking(`Removing ${device.name}…`);
    try {
      await api.del(`/api/settings/vpn/${device.id}`);
      if (revealed?.id === device.id) setRevealed(null);
      await mutate();
      setFeedback("Device removed. Gateway should revoke its access within a minute.");
    }
    catch (e) { setActionError(String(e)); }
    finally { setWorking(null); }
  }

  if (error) return <Alert tone="danger" title="Could not load VPN settings">{String(error)}</Alert>;
  if (!data) return null;

  return <SettingsGroup title="VPN" description="Use an active gateway as personal WireGuard VPN.">
    <div role="status" aria-live="polite" className="text-sm text-muted">
      {working ? <span className="inline-flex items-center gap-2"><Spinner size={16} className="animate-spin" />{working}</span> : feedback}
    </div>
    {actionError && <Alert tone="danger" title="VPN action failed">{actionError}</Alert>}
    {!data.available && <Alert tone="info" title="Gateway required">Add and set up a gateway first. VPN sends device traffic through that gateway.</Alert>}
    {data.available && <Card className="space-y-4 p-4">
      {onlyGateway && <p className="text-sm text-muted">
        Devices connect through <Link to="/settings/gateways" className="font-medium text-fg underline">{onlyGateway.label}</Link>
        {onlyGateway.ipv4 && <> ({onlyGateway.ipv4})</>}.
      </p>}
      <div className="flex flex-wrap gap-2">
        <Input aria-label="Device name" placeholder="Device name, e.g. phone" value={name} onChange={(e) => setName(e.target.value)} />
        {active.length > 1 && <select aria-label="VPN gateway" className="rounded-lg border border-line bg-surface px-3" value={gateway ?? ""} onChange={(e) => setGateway(Number(e.target.value))}>
          <option value="">Choose gateway</option>{active.map((g) => <option key={g.id} value={g.id}>{g.label}</option>)}
        </select>}
        <Button onClick={add} disabled={!name.trim() || selectedGateway == null || busy}>{working?.startsWith("Adding") ? <Spinner size={18} className="animate-spin" /> : <Plus size={18} />} {working?.startsWith("Adding") ? "Adding…" : "Add"}</Button>
      </div>
      <p className="text-sm text-muted">Scan QR on Android, iPhone, or iPad. Download .conf for Windows, macOS, Linux, or a WireGuard-compatible router. Each device needs its own entry.</p>
      <details className="text-sm text-muted">
        <summary className="cursor-pointer text-fg">How to connect</summary>
        <ul className="mt-2 list-disc space-y-1 pl-5">
          <li>Android, iPhone, iPad: open WireGuard, add a tunnel, then scan QR from another screen.</li>
          <li>Windows, macOS: open WireGuard and import the downloaded .conf file.</li>
          <li>Linux: import the .conf file into NetworkManager or use WireGuard tools.</li>
          <li>Router: import the .conf file if its firmware supports WireGuard clients.</li>
        </ul>
      </details>
      <p className="text-xs text-muted">QR and .conf contain the device private key. Keep them private.</p>
    </Card>}
    <div className="space-y-2">{data.devices.map((d) => <Card key={d.id} className="space-y-4 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <p className="font-medium">{d.name}</p>
          <p className="text-xs text-muted">Via {data.gateways.find((g) => g.id === d.gateway_id)?.label ?? "Removed gateway"}</p>
          <p className="font-mono text-xs text-muted">{d.address}</p>
        </div>
        <div className="flex gap-2">
          <Button variant="secondary" disabled={busy} onClick={() => showConfig(d, false)}><Download size={18} /> Download .conf</Button>
          <Button variant="secondary" disabled={busy} onClick={() => revealed?.id === d.id ? setRevealed(null) : showConfig(d, true)}><QrCode size={18} /> {revealed?.id === d.id ? "Hide QR" : "QR for phone"}</Button>
          <Button variant="ghost" disabled={busy} onClick={() => remove(d)} aria-label={`Remove ${d.name}`}>{working === `Removing ${d.name}…` ? <Spinner size={18} className="animate-spin" /> : <Trash size={18} />}</Button>
        </div>
      </div>
      {revealed?.id === d.id && <div className="space-y-2">
        <QRCodeSVG value={revealed.config} size={240} level="L" marginSize={2} className="h-auto max-w-full rounded-lg bg-white p-2" role="img" aria-label={`WireGuard config for ${d.name}`} />
        <p className="text-xs text-muted">In WireGuard on Android, iPhone, or iPad: add tunnel → scan from QR code. Anyone who scans this QR can use this device connection.</p>
      </div>}
    </Card>)}</div>
  </SettingsGroup>;
}
