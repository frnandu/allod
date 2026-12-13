import { useState } from "react";
import useSWR, { useSWRConfig } from "swr";
import { Avatar, npub, useProfile } from "../../components/Person";
import { NostrIcon } from "../../components/NostrIcon";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Badge } from "../../components/ui/badge";
import { CopyButton, Field, Modal } from "../../components/ui/extras";
import { Input } from "../../components/ui/input";
import { accountNostr, api, type Account, type NostrIdentity, type Profile } from "../../lib/api";
import { keptIcon } from "../../lib/nwcAuth";
import { useContactMatches } from "../wallet/ContactSearch";

function short(pubkey: string): string {
  const n = npub(pubkey);
  return `${n.slice(0, 12)}…${n.slice(-6)}`;
}

/** A picture kept on this node, else the pattern of the key: never loaded from the
 * profile's own site. */
function KeptAvatar({ pubkey, picture, size }: { pubkey: string; picture?: string | null; size: number }) {
  const kept = keptIcon(picture);
  if (kept) return <img src={kept} alt="" className="shrink-0 rounded-full object-cover" style={{ width: size, height: size }} />;
  return <Avatar pubkey={pubkey} size={size} />;
}

/** The picture of a profile not linked yet, fetched by the node and shown as a `data:`
 * image, so the profile's site never learns who looks; the key's pattern meanwhile and
 * when there is none. */
export function PreviewAvatar({ pubkey, picture, size }: { pubkey: string; picture?: string | null; size: number }) {
  const { data } = useSWR(
    picture ? ["icon-preview", picture] : null,
    () => api.post<{ data_url: string }>("/api/apps/icon-preview", { url: picture }),
    { shouldRetryOnError: false, revalidateOnFocus: false },
  );
  if (data?.data_url.startsWith("data:image/")) {
    return <img src={data.data_url} alt="" className="shrink-0 rounded-full object-cover" style={{ width: size, height: size }} />;
  }
  return <Avatar pubkey={pubkey} size={size} />;
}

/** What the account has from Allod, and how to get more, for the profile's own names. */
export interface AllodIdentities {
  /** The account's NIP-05 name on one of the owner's domains. */
  allodName?: string | null;
  /** The account's Lightning addresses (own domains and providers). */
  allodAddresses?: string[];
  /** Opens the dialog for a NIP-05 name from Allod; undefined without a served domain. */
  onGetName?: (preferredUsername?: string) => void;
  /** Opens the dialog for a Lightning address from Allod; undefined without a domain. */
  onGetAddress?: (preferredUsername?: string) => void;
}

/** The account's linked Nostr profile, as a chip next to its names; opens the dialog. */
export function AccountNostrChip({ account, ...allod }: { account: Account } & AllodIdentities) {
  const [open, setOpen] = useState(false);
  const pubkey = account.nostr_pubkey;
  const profile = useProfile(pubkey ?? undefined);
  if (!pubkey && account.closed_at != null) return null;
  return (
    <>
      {pubkey ? (
        <button
          type="button"
          className="inline-flex items-center gap-1.5 rounded-full border border-line bg-surface py-0.5 pl-0.5 pr-3 hover:border-accent"
          onClick={() => setOpen(true)}
          aria-label={`Nostr profile ${profile?.name ?? short(pubkey)}`}
        >
          <KeptAvatar pubkey={pubkey} picture={account.nostr_icon} size={26} />
          <span className="max-w-40 truncate">{profile?.name ?? <span className="font-mono">{short(pubkey)}</span>}</span>
        </button>
      ) : (
        <button
          type="button"
          className="inline-flex items-center gap-1 rounded-full border border-dashed border-line px-3 py-1 hover:border-accent"
          onClick={() => setOpen(true)}
        >
          <span>+</span>
          <NostrIcon size={30} />
          Nostr profile
        </button>
      )}
      {open && <NostrLinkDialog account={account} {...allod} onClose={() => setOpen(false)} />}
    </>
  );
}

/**
 * Links an account to the Nostr profile of the person it is for: an npub, nprofile or
 * NIP-05 address on any domain, or one of the owner's follows. Allod keeps the key and
 * the profile picture; apps that use the account never see either.
 */
export function NostrLinkDialog({ account, onClose, ...allod }: { account: Account; onClose: () => void } & AllodIdentities) {
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<NostrIdentity | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [warning, setWarning] = useState<string | null>(null);
  const { matches } = useContactMatches(found ? "" : query);
  const linked = account.nostr_pubkey;
  const linkedProfile = useProfile(linked ?? undefined);

  const { mutate } = useSWRConfig();
  const refresh = () => void mutate((k) => typeof k === "string" && k.startsWith("/api/accounts"));
  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const lookUp = (q: string) =>
    run(async () => {
      setFound(await accountNostr.identity(q));
    });
  const pick = (p: Profile) => {
    setQuery(npub(p.pubkey));
    setFound({ pubkey: p.pubkey, npub: npub(p.pubkey), profile: p });
  };
  const link = (value: string | null) =>
    run(async () => {
      const r = await accountNostr.link(account.id, value);
      refresh();
      if (r.picture_error && value) {
        setWarning(`Linked, without its picture: ${r.picture_error}.`);
        setFound(null);
        setQuery("");
      } else onClose();
    });

  return (
    <Modal open onClose={onClose} title="Nostr profile">
      <div className="space-y-4 text-sm">
        <p className="text-muted">
          Who this account is for. Its picture shows for the account when it has none of its own, payments from them say so,
          and paying them suggests this account. Only you see it: apps that use the account do not.
        </p>
        {linked && !found && (
          <div className="flex items-center gap-3 rounded-[var(--radius-card)] border border-line p-3">
            <KeptAvatar pubkey={linked} picture={account.nostr_icon} size={44} />
            <div className="min-w-0 flex-1">
              <p className="truncate font-medium">{linkedProfile?.name ?? "Linked"}</p>
              <p className="truncate font-mono text-xs text-muted">{npub(linked)}</p>
            </div>
            <div className="flex shrink-0 flex-col gap-1 whitespace-nowrap">
              <Button size="sm" variant="secondary" disabled={busy} onClick={() => void link(linked)} title="Ask the relays for the profile again and keep its picture">
                Refresh picture
              </Button>
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => void link(null)}>
                Unlink
              </Button>
            </div>
          </div>
        )}
        {linked && !found && (
          <ProfileNames
            profile={linkedProfile}
            {...allod}
            onGetName={allod.onGetName && ((u) => { onClose(); allod.onGetName!(u); })}
            onGetAddress={allod.onGetAddress && ((u) => { onClose(); allod.onGetAddress!(u); })}
          />
        )}
        {warning && <Alert tone="warn">{warning}</Alert>}
        <Field label={linked ? "Link another profile" : "npub, nprofile or NIP-05 address"} hint="Or type a name to pick one of the people you follow.">
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              if (query.trim()) void lookUp(query);
            }}
          >
            <Input
              value={query}
              placeholder="npub1… or name@domain"
              aria-label="Nostr profile"
              onChange={(e) => {
                setQuery(e.target.value);
                setFound(null);
              }}
              disabled={busy}
            />
            <Button type="submit" variant="secondary" className="shrink-0 whitespace-nowrap" disabled={busy || !query.trim()}>
              Look up
            </Button>
          </form>
        </Field>
        {!found && matches.length > 0 && (
          <div role="listbox" aria-label="People you follow" className="overflow-hidden rounded-[var(--radius-card)] border border-line">
            {matches.map((p) => (
              <button
                key={p.pubkey}
                type="button"
                role="option"
                aria-selected={false}
                onClick={() => pick(p)}
                className="flex w-full items-center gap-3 px-3 py-2 text-left hover:bg-surface-2"
              >
                <Avatar pubkey={p.pubkey} picture={p.picture} size={28} />
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-medium">{p.name ?? "Unnamed"}</span>
                  <span className="block truncate text-xs text-muted">{p.nip05 ?? short(p.pubkey)}</span>
                </span>
              </button>
            ))}
          </div>
        )}
        {found && (
          <div className="flex items-center gap-3 rounded-[var(--radius-card)] border border-accent p-3">
            <PreviewAvatar pubkey={found.pubkey} picture={found.profile?.picture} size={44} />
            <div className="min-w-0 flex-1">
              <p className="truncate font-medium">{found.profile?.name ?? "No profile found on the relays"}</p>
              <p className="truncate font-mono text-xs text-muted">{found.npub ?? found.pubkey}</p>
            </div>
            <Button className="shrink-0 whitespace-nowrap" disabled={busy || found.pubkey === linked} onClick={() => void link(found.pubkey)}>
              {found.pubkey === linked ? "Linked" : "Link"}
            </Button>
          </div>
        )}
        {error && <Alert tone="danger" title="Not linked">{error}</Alert>}
      </div>
    </Modal>
  );
}

/** The part before `@` of a NIP-05 name or Lightning address, unless it is the domain's
 * own name (`_`). */
function localPart(address?: string | null): string | undefined {
  const local = address?.split("@")[0]?.trim().toLowerCase();
  return local && local !== "_" ? local : undefined;
}

const same = (a?: string | null, b?: string | null) => !!a && !!b && a.trim().toLowerCase() === b.trim().toLowerCase();

/**
 * The NIP-05 name and Lightning address the linked profile states, next to the account's
 * own from Allod: whether the profile already uses them, or a way to get one from Allod to
 * use instead. Allod cannot change the profile (only its owner signs it): the person puts
 * the new name or address in it.
 */
function ProfileNames({ profile, allodName, allodAddresses = [], onGetName, onGetAddress }: { profile?: Profile } & AllodIdentities) {
  const rows = [
    {
      key: "nip05",
      label: "Nostr name (NIP-05)",
      theirs: profile?.nip05 ?? null,
      allod: allodName ? [allodName] : [],
      get: onGetName,
      getLabel: "Use a Nostr name from Allod",
      none: "Add a served domain to give them a name from Allod.",
    },
    {
      key: "lud16",
      label: "Lightning address",
      theirs: profile?.lud16 ?? null,
      allod: allodAddresses,
      get: onGetAddress,
      getLabel: "Use a Lightning address from Allod",
      none: "Add a domain to give them a Lightning address from Allod.",
    },
  ];
  return (
    <div className="divide-y divide-line rounded-[var(--radius-card)] border border-line" aria-label="Names in their profile" role="group">
      {rows.map((r) => {
        const used = r.allod.find((a) => same(a, r.theirs));
        return (
          <div key={r.key} className="space-y-1.5 p-3">
            <div className="flex items-baseline justify-between gap-2">
              <span className="text-xs text-muted">{r.label}</span>
              {used && <Badge tone="ok">from Allod</Badge>}
            </div>
            <p className="truncate font-mono text-xs">{r.theirs ?? <span className="font-sans text-muted">None in their profile</span>}</p>
            {!used && r.allod.length > 0 && (
              <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
                <span>
                  From Allod: <span className="font-mono text-fg">{r.allod[0]}</span>. Ask them to put it in their profile.
                </span>
                <CopyButton value={r.allod[0]!} label="Copy" />
              </div>
            )}
            {!used && r.allod.length === 0 && (r.get ? (
              <Button size="sm" variant="secondary" onClick={() => r.get!(localPart(r.theirs))}>
                {r.getLabel}
              </Button>
            ) : (
              <p className="text-xs text-muted">{r.none}</p>
            ))}
          </div>
        );
      })}
      <p className="p-3 text-xs text-muted">
        Allod cannot edit their profile: only its owner signs it. Once they put a name or address from Allod in it, it shows as from Allod here.
      </p>
    </div>
  );
}
