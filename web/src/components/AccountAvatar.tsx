import { useState } from "react";
import useSWR from "swr";
import { fetcher, type Nip05Name } from "../lib/api";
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

/**
 * An account's picture, first found of: the one chosen for it in Allod (uploaded or a
 * link), the Nostr profile picture of its NIP-05 name, a pattern drawn from its key.
 * The chosen one wins over the Nostr one and leaves that profile as it is; when it does
 * not load, the Nostr one shows.
 */
export function AccountAvatar({
  accountId,
  seed,
  icon,
  size = 36,
}: {
  accountId: number | null;
  seed: string;
  icon?: string | null;
  size?: number;
}) {
  const nostr = useAccountNostr(accountId);
  const own = keptIcon(icon);
  const [failed, setFailed] = useState<string | null>(null);
  if (own && failed !== own) {
    return (
      <img
        src={own}
        alt=""
        width={size}
        height={size}
        loading="lazy"
        referrerPolicy="no-referrer"
        onError={() => setFailed(own)}
        className="shrink-0 rounded-full object-cover"
        style={{ width: size, height: size }}
      />
    );
  }
  return <Avatar pubkey={nostr.pubkey ?? seed} picture={nostr.picture} size={size} />;
}
