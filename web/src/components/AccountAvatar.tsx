import { useState } from "react";
import useSWR from "swr";
import { fetcher, type AppConn, type Nip05Name } from "../lib/api";
import { keptIcon } from "../lib/nwcAuth";
import { useSession } from "../lib/session";
import { Avatar, useProfile } from "./Person";

/** The NIP-05 name linked to an account (Main: none, it uses the owner's profile) and the
 * picture of that Nostr profile. */
export function useAccountNostr(accountId: number | null) {
  const session = useSession();
  const { data } = useSWR<{ names: Nip05Name[] }>("/api/nip05", fetcher, { revalidateOnFocus: false });
  const name = accountId === null ? undefined : data?.names.find((n) => n.account_id === accountId);
  const pubkey = accountId === null ? session?.pubkey : name?.pubkey;
  const profile = useProfile(pubkey);
  return { name, pubkey, picture: profile?.picture };
}

/** The picture props of an account, for `<AccountAvatar {...accountPicture(a)} />`. */
export function accountPicture(a: Pick<AppConn, "id" | "app_pubkey" | "icon" | "nostr_icon" | "nostr_pubkey">) {
  return { accountId: a.id, seed: a.app_pubkey, icon: a.icon, nostrIcon: a.nostr_icon, nostrPubkey: a.nostr_pubkey };
}

/**
 * An account's picture, first found of: the one chosen for it in Allod (uploaded or a
 * link), the picture of the Nostr profile it is linked to (kept on the node), the Nostr
 * profile picture of its NIP-05 name, a pattern drawn from its key. The chosen one wins
 * over the Nostr ones and leaves those profiles as they are; a kept picture that does not
 * load gives way to the next.
 */
export function AccountAvatar({
  accountId,
  seed,
  icon,
  nostrIcon,
  nostrPubkey,
  size = 36,
}: {
  accountId: number | null;
  seed: string;
  icon?: string | null;
  nostrIcon?: string | null;
  nostrPubkey?: string | null;
  size?: number;
}) {
  const nostr = useAccountNostr(accountId);
  const [failed, setFailed] = useState<string[]>([]);
  const kept = [keptIcon(icon), keptIcon(nostrIcon)].find((p): p is string => !!p && !failed.includes(p));
  if (kept) {
    return (
      <img
        src={kept}
        alt=""
        width={size}
        height={size}
        loading="lazy"
        referrerPolicy="no-referrer"
        onError={() => setFailed((f) => [...f, kept])}
        className="shrink-0 rounded-full object-cover"
        style={{ width: size, height: size }}
      />
    );
  }
  return <Avatar pubkey={nostrPubkey ?? nostr.pubkey ?? seed} picture={nostr.picture} size={size} />;
}
