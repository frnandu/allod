import { satAmount } from "../lib/format";
import type { Channel } from "../lib/api";
import { Alert } from "./ui/alert";
import { Tip } from "./ui/tip";

/** LDK's default on-chain reserve for each anchor channel. */
export const ANCHOR_RESERVE_PER_CHANNEL_SAT = 25_000;

/**
 * Warns when the on-chain balance does not cover the recommended anchor reserve.
 * Allod configures ldk-server with a zero reserve so inbound channels work without an
 * on-chain deposit, but an urgent close may then be stuck until the wallet is funded.
 */
export function AnchorReserveWarning({
  channels,
  spendableSat,
}: {
  channels: Channel[];
  spendableSat: number;
}) {
  const required = channels.length * ANCHOR_RESERVE_PER_CHANNEL_SAT;
  if (channels.length === 0 || required <= spendableSat) return null;
  return (
    <Alert tone="warn" title="Low on-chain reserve for anchor channels">
      Your {channels.length} channel{channels.length === 1 ? "" : "s"} would need{" "}
      {satAmount(required)} on-chain to keep the recommended{" "}
      {satAmount(ANCHOR_RESERVE_PER_CHANNEL_SAT)} per channel, but only{" "}
      {satAmount(spendableSat)} are spendable.{" "}
      <Tip label="Why it matters">
        If a channel has to be force-closed, the node may not be able to raise the closing fee,
        and your funds stay locked until you add on-chain funds. This does not stop channels
        from opening or being used.
      </Tip>
    </Alert>
  );
}
