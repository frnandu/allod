import { Binoculars, EyeSlash } from "@phosphor-icons/react";
import { QRCodeSVG } from "qrcode.react";
import { useState, type ReactNode } from "react";
import useSWR from "swr";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../../components/ui/card";
import { CopyButton, ExternalLink, Tabs } from "../../components/ui/extras";
import { fetcher, type WatchOnlyExport } from "../../lib/api";

const KEY = "/api/onchain/watch-only";

const Sparrow = () => <ExternalLink href="https://sparrowwallet.com/">Sparrow</ExternalLink>;
const Dove = () => <ExternalLink href="https://goldfish.getalby.com/wallet/">Dove</ExternalLink>;

type Format = "key" | "descriptor";

const FORMATS: Record<Format, { label: string; hint: ReactNode; value: (w: WatchOnlyExport) => string }> = {
  key: {
    label: "Key",
    hint: (
      <>
        The account key with its origin, for <Dove /> and other apps that ask for a zpub (vpub off mainnet).
      </>
    ),
    value: (w) => w.key_origin,
  },
  descriptor: {
    label: "Descriptor",
    hint: (
      <>
        Receive and change in one output descriptor, for <Sparrow /> and Bitcoin Core.
      </>
    ),
    value: (w) => w.descriptor,
  },
};

/**
 * The node's on-chain wallet as a watch-only export: public keys only, so a wallet app
 * (Sparrow, Dove) can follow the balance, or check a restored signing device, without
 * the phrase. Loaded only when asked for: it reveals every address and balance.
 */
export function WatchOnlyCard() {
  const [open, setOpen] = useState(false);
  const [format, setFormat] = useState<Format>("key");
  const { data, error } = useSWR<WatchOnlyExport>(open ? KEY : null, fetcher, { revalidateOnFocus: false });

  return (
    <Card className="relative isolate overflow-hidden">
      <div aria-hidden className="pointer-events-none absolute -top-20 -right-20 -z-10 size-56 rounded-full bg-btc/10 blur-3xl" />
      <CardHeader>
        <div className="flex items-start justify-between gap-3">
          <div className="space-y-1">
            <CardTitle>Watch-only wallet</CardTitle>
            <CardDescription>
              Follow the node&apos;s on-chain coins in <Sparrow />, <Dove /> or another wallet app, without the recovery phrase.
            </CardDescription>
          </div>
          {open && (
            <Button variant="ghost" size="sm" onClick={() => setOpen(false)}>
              <EyeSlash size={16} /> Hide
            </Button>
          )}
        </div>
      </CardHeader>
      <CardContent className="space-y-5">
        {!open ? (
          <Button variant="secondary" onClick={() => setOpen(true)}>
            <Binoculars size={18} /> Show watch-only key
          </Button>
        ) : error ? (
          <Alert tone="danger" title="Could not load the watch-only key">
            {error instanceof Error ? error.message : String(error)}
          </Alert>
        ) : !data ? (
          <p className="text-sm text-muted">Loading…</p>
        ) : (
          <>
            <Tabs
              tabs={(Object.keys(FORMATS) as Format[]).map((id) => ({ id, label: FORMATS[id].label }))}
              value={format}
              onChange={setFormat}
            />
            <ExportCode value={FORMATS[format].value(data)} hint={FORMATS[format].hint} />
            <Facts w={data} />
            <Alert tone="warn" title="Before you import it">
              <ul className="list-disc space-y-1 pl-4">
                <li>It cannot spend, but anyone holding it sees every address and balance of this wallet.</li>
                <li>Only on-chain coins: funds in channels need the Lightning node and do not show there.</li>
                <li>
                  Spend from Allod while the node runs. A transaction from another wallet can take the same coins as
                  the node, or the reserve it keeps to close channels.
                </li>
              </ul>
            </Alert>
          </>
        )}
      </CardContent>
    </Card>
  );
}

function ExportCode({ value, hint }: { value: string; hint: ReactNode }) {
  return (
    <div className="grid items-center gap-5 sm:grid-cols-[auto_1fr]">
      <div className="mx-auto rounded-2xl bg-white p-3 shadow-[0_16px_48px_-20px_var(--color-btc)]">
        {/* Plain squares, black on white: what webcams and signing devices read best. */}
        <QRCodeSVG value={value} size={188} level="M" marginSize={2} aria-label="Watch-only QR code" role="img" />
      </div>
      <div className="min-w-0 space-y-3">
        <p className="text-sm text-muted">{hint}</p>
        <p className="rounded-lg border border-line bg-surface-2 p-3 font-mono text-[11px] leading-relaxed break-all">{value}</p>
        <CopyButton value={value} />
      </div>
    </div>
  );
}

function Facts({ w }: { w: WatchOnlyExport }) {
  const rows: [string, ReactNode][] = [
    ["Master fingerprint", <span className="font-mono">{w.fingerprint}</span>],
    ["Script type", "Native SegWit · BIP84"],
    ["Derivation path", <span className="font-mono text-accent">{w.path}</span>],
    ["First receive address", <span className="font-mono text-xs break-all">{w.first_address}</span>],
  ];
  return (
    <div className="space-y-2">
      <dl className="divide-y divide-line overflow-hidden rounded-xl border border-line text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex items-center justify-between gap-4 px-3 py-2">
            <dt className="shrink-0 text-muted">{k}</dt>
            <dd className="min-w-0 text-right">{v}</dd>
          </div>
        ))}
      </dl>
      <p className="text-xs text-muted">The wallet app&apos;s first receive address should match. If it does not, the import is wrong.</p>
    </div>
  );
}
