import { useState } from "react";
import useSWR from "swr";
import { Alert } from "../../components/ui/alert";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Card } from "../../components/ui/card";
import { Empty, Modal } from "../../components/ui/extras";
import { Input } from "../../components/ui/input";
import { api, fetcher, type Channel, type Peer } from "../../lib/api";
import { NodeLabel } from "../../components/NodeLabel";

export function Peers() {
  const { data, mutate } = useSWR<Peer[]>("/api/peers", fetcher, { refreshInterval: 15000 });
  const [uri, setUri] = useState("");
  const [error, setError] = useState<string | null>(null);
  // The peer being reconnected, and why the last reconnect failed (by node ID).
  const [reconnecting, setReconnecting] = useState<string | null>(null);
  const [reconnectError, setReconnectError] = useState<{ node_id: string; message: string } | null>(null);
  const [disconnecting, setDisconnecting] = useState<Peer | null>(null);
  const [disconnectBusy, setDisconnectBusy] = useState(false);
  const [disconnectError, setDisconnectError] = useState<string | null>(null);
  const { data: channels, error: channelsError, isValidating: checkingChannels } = useSWR<Channel[]>(disconnecting ? "/api/channels" : null, fetcher);
  const peerChannels = channels?.filter((c) => c.counterparty_node_id === disconnecting?.node_id) ?? [];
  const reconnect = async (p: Peer) => {
    setReconnecting(p.node_id);
    setReconnectError(null);
    try {
      // The address it was saved with; a saved peer stays saved.
      await api.post("/api/peers", { pubkey: p.node_id, address: p.address, persist: p.is_persisted });
      void mutate();
    } catch (e) {
      setReconnectError({ node_id: p.node_id, message: e instanceof Error ? e.message : String(e) });
    } finally {
      setReconnecting(null);
    }
  };
  return (
    <div className="space-y-4">
      <div className="flex gap-2">
        <Input placeholder="node_id@host:port" value={uri} onChange={(e) => setUri(e.target.value)} spellCheck={false} />
        <Button
          disabled={!uri.includes("@")}
          onClick={async () => {
            setError(null);
            try {
              await api.post("/api/peers", { pubkey: uri.trim(), persist: true });
              setUri("");
              void mutate();
            } catch (e) {
              setError(e instanceof Error ? e.message : String(e));
            }
          }}
        >
          Connect
        </Button>
      </div>
      {error && <Alert tone="danger" title="Could not connect">{error}</Alert>}
      {data?.length ? (
        <Card className="divide-y divide-line">
          {data.map((p) => (
            <div key={p.node_id} className="space-y-2 p-4">
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <NodeLabel pubkey={p.node_id} alias={p.alias} />
                  <p className="text-xs text-muted">{p.address}</p>
                </div>
                <div className="flex items-center gap-2">
                  <Badge tone={p.is_connected ? "ok" : "neutral"}>{p.is_connected ? "connected" : "offline"}</Badge>
                  {!p.is_connected && (
                    <Button size="sm" variant="secondary" disabled={reconnecting === p.node_id} onClick={() => void reconnect(p)}>
                      {reconnecting === p.node_id ? "Reconnecting…" : "Reconnect"}
                    </Button>
                  )}
                  <Button size="sm" variant="ghost" onClick={() => { setDisconnectError(null); setDisconnecting(p); }}>Disconnect</Button>
                </div>
              </div>
              {reconnectError?.node_id === p.node_id && (
                <Alert tone="danger" title="Could not reconnect">
                  {reconnectError.message}
                </Alert>
              )}
            </div>
          ))}
        </Card>
      ) : (
        <Empty>{data ? "No peers." : "Loading…"}</Empty>
      )}
      <Modal open={!!disconnecting} onClose={() => { if (!disconnectBusy) setDisconnecting(null); }} title="Disconnect peer">
        <div className="space-y-4">
          <p className="text-sm">Disconnect {disconnecting?.alias || disconnecting?.node_id}?</p>
          {channelsError ? (
            <Alert tone="danger" title="Could not check channels">{channelsError instanceof Error ? channelsError.message : String(channelsError)}</Alert>
          ) : checkingChannels || !channels ? (
            <p className="text-sm text-muted">Checking channels…</p>
          ) : peerChannels.length > 0 ? (
            <Alert tone="warn" title={`${peerChannels.length} open ${peerChannels.length === 1 ? "channel" : "channels"} with this peer`}>
              Disconnecting makes these channels unavailable for payments and routing until the peer reconnects. Channels stay open and funds remain in them.
            </Alert>
          ) : (
            <p className="text-sm text-muted">No open channels with this peer.</p>
          )}
          {disconnectError && <Alert tone="danger" title="Could not disconnect">{disconnectError}</Alert>}
          <div className="flex justify-end gap-2">
            <Button variant="secondary" disabled={disconnectBusy} onClick={() => setDisconnecting(null)}>Cancel</Button>
            <Button
              variant="danger"
              disabled={!channels || !!channelsError || checkingChannels || disconnectBusy}
              onClick={async () => {
                if (!disconnecting) return;
                setDisconnectBusy(true);
                setDisconnectError(null);
                try {
                  await api.del(`/api/peers/${disconnecting.node_id}`);
                  setDisconnecting(null);
                  void mutate();
                } catch (e) {
                  setDisconnectError(e instanceof Error ? e.message : String(e));
                } finally {
                  setDisconnectBusy(false);
                }
              }}
            >
              {disconnectBusy ? "Disconnecting…" : "Disconnect peer"}
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  );
}
