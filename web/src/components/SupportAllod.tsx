import { Link } from "react-router";
import useSWR from "swr";
import { fetcher, type InfoResponse } from "../lib/api";
import { satAmount } from "../lib/format";
import type { SendPreset } from "../screens/wallet/Send";

/** Where donations go; the wallet app's `Donate.ADDRESS` is the same. */
export const DONATION_ADDRESS = "sats@allod.me";
/** The same as in the wallet app. */
const AMOUNTS = [["☕", 1_000], ["🍕", 5_000], ["🚀", 10_000]] as const;

/**
 * Each button opens Send with Allod's address filled in: the owner still reviews and pays.
 * Mainnet only. `onPick`: closes the dialog this is in.
 */
export function SupportAllod({ onPick }: { onPick?: () => void }) {
  const { data: info } = useSWR<InfoResponse>("/api/info", fetcher, { revalidateOnFocus: false });
  if (info?.network !== "bitcoin") return null;
  const preset = (amountSats?: number): SendPreset => ({ payment: DONATION_ADDRESS, amountSats });
  const box =
    "flex flex-col items-center gap-1 whitespace-nowrap rounded-lg border border-line bg-surface px-2 py-2 hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";
  return (
    <div role="group" aria-label="Support Allod" className="space-y-2 border-t border-line pt-3 text-sm">
      <p className="font-medium">Support Allod</p>
      <p className="text-muted">Enjoying Allod? A small donation keeps it free, open source and improving.</p>
      <div className="grid max-w-md grid-cols-2 gap-2 sm:grid-cols-4">
        {AMOUNTS.map(([emoji, amount]) => (
          <Link key={amount} to="/send" state={preset(amount)} onClick={onPick} className={box}>
            <span aria-hidden className="text-xl leading-7">{emoji}</span>
            <span className="text-xs font-medium">{satAmount(amount)}</span>
          </Link>
        ))}
        <Link to="/send" state={preset()} onClick={onPick} className={box} aria-label="Custom amount">
          <span aria-hidden className="text-xl leading-7">⚡</span>
          <span className="text-xs font-medium">Custom</span>
        </Link>
      </div>
    </div>
  );
}
