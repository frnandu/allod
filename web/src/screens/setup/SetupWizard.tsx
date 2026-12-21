import {
  AddressBook,
  ArrowLeft,
  ArrowRight,
  CheckCircle,
  Eye,
  EyeSlash,
  Key,
  Lightning,
  LockKey,
  ShieldCheck,
  Spinner,
  Sparkle,
} from "@phosphor-icons/react";
import { nip19 } from "nostr-tools";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import useSWR from "swr";
import { Brand } from "../../components/Brand";
import { feeEstimateSummary, useFeeEstimates } from "../../components/FeeEstimates";
import { SeedQrPanel } from "../../components/SeedQr";
import { SignerConnect } from "../../components/SignerConnect";
import { Alert } from "../../components/ui/alert";
import { Button } from "../../components/ui/button";
import { Card, CardContent } from "../../components/ui/card";
import { Input, Label, Textarea } from "../../components/ui/input";
import { CopyButton, Disclosure, Tabs } from "../../components/ui/extras";
import {
  fetcher,
  runSetup,
  verifyBackup,
  type InfoResponse,
  type SetupBody,
  type BlockFiltersInfo,
  type FastSyncInfo,
  type FastSyncStatus,
  type SetupProgress,
  type SetupSeedSources,
} from "../../lib/api";
import {
  canonicalThrows,
  clientEntropy,
  gatherContribution,
  needed,
  parseThrows,
  phraseFromSources,
  startTimingCollection,
  throwBits,
  throwsWarning,
  timingEvents,
  type Contribution,
  type ThrowKind,
} from "../../lib/entropy";
import { api } from "../../lib/api";
import { useNow } from "../../lib/useNow";
import { etaSeconds, formatAgo, formatEta, recordProgress, useProgressSamples } from "../../lib/eta";
import { chooseArchipelago, hasArchipelagoSigner, type Signer } from "../../lib/signer";
import { cn, shorten } from "../../lib/utils";

type Step = "welcome" | "signer" | "phrase" | "backup" | "confirm" | "sync" | "done";
const ORDER: Step[] = ["welcome", "signer", "phrase", "backup", "confirm", "sync", "done"];

function pickPositions(count: number, picks: number): number[] {
  const out = new Set<number>();
  const rand = new Uint32Array(16);
  crypto.getRandomValues(rand);
  let i = 0;
  while (out.size < Math.min(picks, count)) out.add(rand[i++ % rand.length]! % count);
  return [...out].sort((a, b) => a - b);
}

function Shell({ step, children }: { step: Step; children: ReactNode }) {
  const index = ORDER.indexOf(step);
  return (
    <div className="v-grain flex min-h-screen flex-col items-center px-4 py-10">
      <Brand size="lg" className="mb-10" />
      <div className="mb-6 flex gap-1.5" aria-label={`Step ${index + 1} of ${ORDER.length}`}>
        {ORDER.map((s, i) => (
          <span key={s} className={cn("h-1.5 w-8 rounded-full", i <= index ? "bg-accent" : "bg-line")} />
        ))}
      </div>
      <Card className="w-full max-w-xl">
        <CardContent className="space-y-6 p-6 sm:p-8">{children}</CardContent>
      </Card>
    </div>
  );
}

function Heading({ icon, title, children }: { icon: ReactNode; title: string; children?: ReactNode }) {
  return (
    <div className="space-y-2">
      <div className="flex size-11 items-center justify-center rounded-full bg-accent-soft text-accent">{icon}</div>
      <h1 className="text-2xl font-semibold">{title}</h1>
      {children && <p className="text-muted">{children}</p>}
    </div>
  );
}

export function SetupWizard({ info }: { info: InfoResponse }) {
  // Archipelago opens on the signer: no welcome screen between its dashboard and setup.
  const archipelago = info.deployment.platform === "archipelago";
  const [step, setStep] = useState<Step>(archipelago ? "signer" : "welcome");
  const [signer, setSigner] = useState<Signer | null>(null);
  const [pubkey, setPubkey] = useState("");
  const [phrase, setPhrase] = useState<string | null>(null);
  // How the phrase was made, for the owner to check; dropped with the phrase.
  const [origin, setOrigin] = useState<PhraseOrigin | null>(null);
  const managed = info.deployment.mode === "managed";
  // Pointer, touch and key timings from the first screen on go into a new phrase.
  useEffect(() => startTimingCollection(), []);
  // Archipelago provides the signer: use it unless it fails and the owner picks another.
  const [platformSigner, setPlatformSigner] = useState(() => archipelago && hasArchipelagoSigner());
  // The recovery phrase is hidden either way; the initial-sync question must not depend
  // on whether the owner checked the backup or skipped the check.
  const afterBackup = () => {
    setPhrase(null);
    setOrigin(null);
    setStep("sync");
  };

  switch (step) {
    case "welcome":
      return (
        <Shell step={step}>
          <Heading icon={<Sparkle size={22} weight="duotone" />} title="Set up your node">
            Allod runs your own Lightning node on {info.network ?? "Bitcoin"}. This takes a few minutes.
          </Heading>
          <Alert tone="info" title="Allod trusts the machine it runs on">
            Your keys are stored on this machine without an extra unlock step, so anyone with access to its disk
            can reach your funds. Use full-disk encryption on hardware you own, or a VPS provider you trust with
            your keys.
          </Alert>
          <Button size="lg" className="w-full" onClick={() => setStep("signer")}>
            Get started <ArrowRight size={18} />
          </Button>
        </Shell>
      );

    case "signer":
      if (platformSigner)
        return (
          <Shell step={step}>
            <ArchipelagoSignerStep
              onConnected={(s, pk) => {
                setSigner(s);
                setPubkey(pk);
                setStep("phrase");
              }}
              onOther={() => setPlatformSigner(false)}
            />
          </Shell>
        );
      return (
        <Shell step={step}>
          <Heading icon={<Key size={22} weight="duotone" />} title="Connect your Nostr signer">
            Your Nostr key becomes the owner of this node.
          </Heading>
          <ul className="space-y-2 rounded-lg border border-line bg-surface-2/40 p-4 text-sm">
            <li className="flex gap-2">
              <LockKey size={18} weight="duotone" className="mt-0.5 shrink-0 text-accent" />
              <span>You sign in with it instead of a password.</span>
            </li>
            <li className="flex gap-2">
              <AddressBook size={18} weight="duotone" className="mt-0.5 shrink-0 text-accent" />
              <span>
                The people you follow on Nostr become your contacts: in Send, type a name and pay them through the BOLT12 offer or
                Lightning address in their profile. Your node reads your public follow list and their public profiles from Nostr
                relays; your private key never leaves your signer.
              </span>
            </li>
          </ul>
          {signer ? (
            <div className="space-y-4">
              <Alert tone="info" title="Owner key connected">
                <span className="font-mono text-xs">{shorten(nip19.npubEncode(pubkey), 14, 8)}</span>
              </Alert>
              <Button size="lg" className="w-full" onClick={() => setStep("phrase")}>
                Continue <ArrowRight size={18} />
              </Button>
            </div>
          ) : (
            <SignerConnect
              onConnected={(s, pk) => {
                setSigner(s);
                setPubkey(pk);
              }}
            />
          )}
        </Shell>
      );

    case "phrase":
      return (
        <Shell step={step}>
          <PhraseStep
            managed={managed}
            archipelagoPhrase={managed ? info.deployment.archipelago_phrase : undefined}
            archipelagoSigner={signer?.kind === "archipelago"}
            onBack={platformSigner ? undefined : () => setStep("signer")}
            onSubmit={async (body, contribution) => {
              const res = await runSetup(signer!, body);
              if (res.recovery_phrase) {
                setPhrase(res.recovery_phrase);
                setOrigin(res.seed_sources && contribution ? { sources: res.seed_sources, contribution } : null);
                setStep("backup");
              } else {
                setStep("sync");
              }
            }}
          />
        </Shell>
      );

    case "backup":
      return (
        <Shell step={step}>
          <BackupStep phrase={phrase!} origin={origin} onNext={() => setStep("confirm")} />
        </Shell>
      );

    case "confirm":
      return (
        <Shell step={step}>
          <ConfirmStep
            phrase={phrase!}
            onBack={() => setStep("backup")}
            onNext={afterBackup}
            onSkip={info.deployment.skip_backup_check ? afterBackup : undefined}
          />
        </Shell>
      );

    case "sync":
      return (
        <Shell step={step}>
          <SyncChoiceStep onNext={() => setStep("done")} />
        </Shell>
      );

    case "done":
      return (
        <Shell step={step}>
          <DoneStep onFinish={() => window.location.assign("/")} />
        </Shell>
      );
  }
}

function ArchipelagoSignerStep({
  onConnected,
  onOther,
}: {
  onConnected: (signer: Signer, pubkey: string) => void;
  onOther: () => void;
}) {
  const [error, setError] = useState<string | null>(null);
  const started = useRef(false);

  async function connect() {
    setError(null);
    try {
      const signer = chooseArchipelago();
      onConnected(signer, await signer.getPublicKey());
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void connect();
  });

  return (
    <div className="space-y-6">
      <Heading icon={<Key size={22} weight="duotone" />} title="Connecting to Archipelago">
        Approve the request from Archipelago if asked. If it offers identities, pick one you created, not the node default.
      </Heading>
      {error ? (
        <>
          <Alert tone="danger" title="Could not use the Archipelago signer">{error}</Alert>
          <div className="flex flex-wrap gap-2">
            <Button onClick={() => void connect()}>Try again</Button>
            <Button variant="ghost" onClick={onOther}>Use another signer</Button>
          </div>
        </>
      ) : (
        <p className="flex items-center justify-center gap-2 text-sm text-muted">
          <Spinner size={18} className="animate-spin" /> Waiting for Archipelago…
        </p>
      )}
    </div>
  );
}

type PhraseChoice = "archipelago" | "create" | "restore";

const CHOICES: Record<PhraseChoice, { title: string; hint: string }> = {
  archipelago: {
    title: "Use your Archipelago recovery phrase",
    hint: "Recommended: the 24 words you saved when you set up Archipelago also restore this wallet",
  },
  create: { title: "Create a new phrase", hint: "For a brand-new node" },
  restore: { title: "Restore a phrase", hint: "You already have 12 or 24 words" },
};

/** The `archipelago` choice while Archipelago has not confirmed that its own words restore the phrase. */
const UNCONFIRMED_CHOICE = {
  title: "Use the phrase Archipelago made for Allod",
  hint: "24 words to write down in the next step",
};

function PhraseStep({
  managed,
  archipelagoPhrase,
  archipelagoSigner,
  onBack,
  onSubmit,
}: {
  managed: boolean;
  /** Archipelago provided a phrase for Allod: offer it first. */
  archipelagoPhrase?: InfoResponse["deployment"]["archipelago_phrase"];
  archipelagoSigner: boolean;
  onBack?: () => void;
  onSubmit: (body: SetupBody, contribution?: Contribution) => Promise<void>;
}) {
  const [choice, setChoice] = useState<PhraseChoice>(archipelagoPhrase ? "archipelago" : "create");
  const [throwKind, setThrowKind] = useState<ThrowKind>("d6");
  const [throwInput, setThrowInput] = useState("");
  const throws = parseThrows(throwKind, throwInput);
  const [words, setWords] = useState("");
  const [birthday, setBirthday] = useState("");
  const [ldk, setLdk] = useState({ address: "", cert: "", macaroon: "" });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const wordCount = words.trim() ? words.trim().split(/\s+/).length : 0;

  async function submit() {
    setError(null);
    setBusy(true);
    try {
      let body: SetupBody;
      // A new phrase mixes the server's randomness with this browser's (allod-keys entropy.rs).
      const contribution =
        choice === "create" ? gatherContribution(canonicalThrows(throwKind, throws.values)) : undefined;
      const client_entropy = contribution && clientEntropy(contribution);
      const birthday_height = birthday ? { birthday_height: Number(birthday) } : {};
      if (managed && choice === "archipelago") {
        body = { mode: "archipelago", ...birthday_height };
      } else if (managed) {
        body =
          choice === "create"
            ? { mode: "create", client_entropy }
            : { mode: "restore", recovery_phrase: words.trim(), ...birthday_height };
      } else {
        body = {
          mode: "standalone",
          ldk_server_address: ldk.address.trim(),
          ldk_server_tls_cert_pem: ldk.cert,
          ldk_server_macaroon_hex: ldk.macaroon.trim(),
          ...(choice === "restore" ? { recovery_phrase: words.trim() } : { client_entropy }),
        };
      }
      await onSubmit(body, contribution);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const restoreValid = choice !== "restore" || wordCount === 12 || wordCount === 24;
  const throwsValid = choice !== "create" || !throws.error;
  const ldkValid = managed || (ldk.address && ldk.cert && ldk.macaroon);
  const choiceText = (c: PhraseChoice) =>
    c === "archipelago" && archipelagoPhrase !== "node_seed" ? UNCONFIRMED_CHOICE : CHOICES[c];

  return (
    <div className="space-y-6">
      <Heading icon={<LockKey size={22} weight="duotone" />} title="Recovery phrase">
        One phrase restores your node{managed ? " and its Lightning keys" : ""}. Keep it offline.
      </Heading>

      {!managed && (
        <div className="space-y-3">
          <p className="text-sm font-medium">Your LDK Server</p>
          <Input placeholder="host:port" value={ldk.address} onChange={(e) => setLdk({ ...ldk, address: e.target.value })} />
          <Textarea placeholder="TLS certificate (PEM)" value={ldk.cert} onChange={(e) => setLdk({ ...ldk, cert: e.target.value })} />
          <Input placeholder="Macaroon (hex)" value={ldk.macaroon} onChange={(e) => setLdk({ ...ldk, macaroon: e.target.value })} />
        </div>
      )}

      <div className="grid gap-3 sm:grid-cols-2" role="radiogroup">
        {((archipelagoPhrase ? ["archipelago", "create", "restore"] : ["create", "restore"]) as PhraseChoice[]).map((c) => (
          <button
            key={c}
            type="button"
            role="radio"
            aria-checked={choice === c}
            onClick={() => setChoice(c)}
            className={cn(
              "rounded-[var(--radius-card)] border p-4 text-left transition",
              c === "archipelago" && "sm:col-span-2",
              choice === c ? "border-accent bg-accent-soft/50" : "border-line hover:border-accent/50",
            )}
          >
            <span className="block font-medium">{choiceText(c).title}</span>
            <span className="block text-sm text-muted">{choiceText(c).hint}</span>
          </button>
        ))}
      </div>

      {choice === "archipelago" && (
        <div className="space-y-3">
          <p className="text-sm text-muted">
            {archipelagoPhrase === "node_seed"
              ? "Archipelago derives a separate 24-word phrase for Allod from its own, so you have nothing new to write down. You can show these words later under Backup, to open the on-chain funds in another wallet."
              : "Archipelago did not confirm that its own recovery phrase restores these words, so write them down like a new phrase."}
          </p>
          <div className="space-y-1">
            <Label htmlFor="birthday">Block height of this wallet&apos;s first transaction (optional)</Label>
            <Input
              id="birthday"
              inputMode="numeric"
              value={birthday}
              onChange={(e) => setBirthday(e.target.value.replace(/\D/g, ""))}
              placeholder="e.g. 850000"
            />
            <p className="text-xs text-muted">
              Leave empty on a new node. Only if Allod ran with these words before, for example after you restored
              Archipelago from its phrase, enter it so the node finds older on-chain funds.
            </p>
          </div>
          <Alert tone="warn" title="Channel funds need a channel-state backup">
            The phrase restores on-chain funds. Lightning channel funds also need the latest channel-state backup.
          </Alert>
        </div>
      )}

      {choice === "create" && (
        <ThrowsInput
          kind={throwKind}
          onKind={(k) => {
            setThrowKind(k);
            setThrowInput("");
          }}
          input={throwInput}
          onInput={setThrowInput}
          values={throws.values}
          error={throws.error}
        />
      )}

      {choice === "restore" && (
        <div className="space-y-3">
          <div className="space-y-1">
            <Label htmlFor="words">Recovery phrase</Label>
            <Textarea
              id="words"
              value={words}
              onChange={(e) => setWords(e.target.value)}
              placeholder="word1 word2 …"
              autoComplete="off"
              spellCheck={false}
              className="font-mono"
            />
            <p className="text-xs text-muted">{wordCount} words</p>
          </div>
          {managed && (
            <div className="space-y-1">
              <Label htmlFor="birthday">Block height of your first transaction (optional)</Label>
              <Input
                id="birthday"
                inputMode="numeric"
                value={birthday}
                onChange={(e) => setBirthday(e.target.value.replace(/\D/g, ""))}
                placeholder="e.g. 850000"
              />
              <p className="text-xs text-muted">
                Lets the node find older on-chain funds. A pruned node can only rescan blocks it still has.
              </p>
            </div>
          )}
          <Alert tone="warn" title="Channel funds need a channel-state backup">
            The phrase restores on-chain funds. Lightning channel funds also need the latest channel-state backup.
          </Alert>
        </div>
      )}

      {error && <Alert tone="danger" title="Setup failed">{error}</Alert>}
      {error && archipelagoSigner && window.archipelagoNostr && (
        <div className="space-y-2">
          <p className="text-sm text-muted">
            Wrong Archipelago identity? Pick one you created before Allod was installed, not the node default.
          </p>
          <Button
            variant="secondary"
            onClick={() =>
              void window.archipelagoNostr!.selectIdentity().then(
                () => setError(null),
                (e) => setError(e instanceof Error ? e.message : String(e)),
              )
            }
          >
            Choose another identity
          </Button>
        </div>
      )}

      <div className="flex gap-3">
        {onBack && (
          <Button variant="secondary" onClick={onBack}>
            <ArrowLeft size={16} /> Back
          </Button>
        )}
        <Button className="flex-1" size="lg" disabled={busy || !restoreValid || !ldkValid || !throwsValid} onClick={() => void submit()}>
          {busy ? <Spinner size={18} className="animate-spin" /> : null}
          {{ archipelago: "Set up my node", create: "Create my node", restore: "Restore my node" }[choice]}
        </Button>
      </div>
      <p className="text-center text-xs text-muted">Your signer will ask you to approve one signature.</p>
    </div>
  );
}

/** Optional dice or coin throws mixed into a new phrase, with a meter toward 128 bits. */
function ThrowsInput({
  kind,
  onKind,
  input,
  onInput,
  values,
  error,
}: {
  kind: ThrowKind;
  onKind: (k: ThrowKind) => void;
  input: string;
  onInput: (v: string) => void;
  values: string;
  error?: string;
}) {
  const goal = needed(kind);
  const bits = throwBits(kind, values);
  const warning = throwsWarning(kind, values);
  return (
    <Disclosure label="Add your own randomness (optional)">
      <p className="text-muted">
        Your phrase already mixes this machine&apos;s randomness with your browser&apos;s and the timing of your mouse, touch
        and keys ({timingEvents()} moves so far), so a flaw in one random number generator cannot weaken it. Real dice
        or coins add a source that does not depend on any software.
      </p>
      <Tabs
        tabs={[
          { id: "d6", label: "Dice" },
          { id: "coin", label: "Coins" },
        ]}
        value={kind}
        onChange={onKind}
      />
      <div className="space-y-1">
        <Label htmlFor="throws">
          {kind === "d6" ? `Throw a die ${goal} times and type each face (1–6)` : `Flip a coin ${goal} times and type H or T`}
        </Label>
        <Textarea
          id="throws"
          value={input}
          onChange={(e) => onInput(e.target.value)}
          placeholder={kind === "d6" ? "3 6 1 4 …" : "H T T H …"}
          autoComplete="off"
          spellCheck={false}
          className="font-mono"
        />
        <div
          className="h-1.5 overflow-hidden rounded-full bg-surface-2"
          role="progressbar"
          aria-label="Randomness from throws"
          aria-valuemin={0}
          aria-valuemax={128}
          aria-valuenow={Math.min(128, Math.floor(bits))}
        >
          <div className="h-full bg-accent transition-all" style={{ width: `${Math.min(100, (bits / 128) * 100)}%` }} />
        </div>
        <p className="text-xs text-muted">
          {values.length} of {goal} throws · {Math.min(128, Math.floor(bits))} of 128 bits
          {values.length > 0 && values.length < goal ? " · fewer throws still help, but count for less" : ""}
        </p>
      </div>
      {error && <Alert tone="danger" title="Not a throw">{error}</Alert>}
      {!error && warning && (
        <Alert tone="warn" title="These throws do not look random">
          {warning} Throw for real rather than typing a pattern. The phrase stays safe either way: your throws are only
          added to the other sources.
        </Alert>
      )}
    </Disclosure>
  );
}

/** The sources of a phrase generated in this setup. */
export interface PhraseOrigin {
  sources: SetupSeedSources;
  contribution: Contribution;
}

/** Shows how the phrase was made and checks it here; the commands repeat it offline. */
function PhraseOriginCheck({ phrase, origin }: { phrase: string; origin: PhraseOrigin }) {
  const [matches, setMatches] = useState<boolean | null>(null);
  const { contribution: c, sources } = origin;
  const client = clientEntropy(c);
  useEffect(() => {
    let live = true;
    void phraseFromSources(sources).then(
      (p) => live && setMatches(p === phrase && sources.client === client),
      () => live && setMatches(false),
    );
    return () => {
      live = false;
    };
  }, [phrase, sources, client]);
  const throwsCmd = c.throws ? `; printf '%s' '${c.throws}'` : "";
  const clientCmd = `(printf 'allod/seed-client/v1'; echo ${c.random}${c.timings} | xxd -r -p${throwsCmd}) | sha256sum`;
  const seedCmd = `(printf 'allod/seed/v1'; echo ${sources.os}${sources.client ?? ""} | xxd -r -p) | sha256sum`;
  return (
    <Disclosure label="How this phrase was made">
      <p className="text-muted">
        The node hashed 32 random bytes of its own with 32 bytes from this browser. The browser&apos;s bytes hash its own
        random bytes, your input timings{c.throws ? " and your throws" : ""}. The first 32 hex digits of the second
        hash are the phrase&apos;s BIP39 entropy.
      </p>
      {matches === true && (
        <Alert tone="info" title="Checked">
          The phrase matches these inputs{c.throws ? ", your throws included" : ""}.
        </Alert>
      )}
      {matches === false && (
        <Alert tone="danger" title="The phrase does not match">
          The node did not use the randomness this browser sent. Do not fund this node; ask for help.
        </Alert>
      )}
      <Alert tone="warn" title="As secret as the phrase">
        These values rebuild your phrase. Check them on an offline computer and never share them.
      </Alert>
      {(
        [
          ["Browser bytes", clientCmd],
          ["Phrase entropy", seedCmd],
        ] as const
      ).map(([label, cmd]) => (
        <div key={label} className="space-y-1">
          <div className="flex items-center justify-between text-xs font-medium">
            {label}
            <CopyButton value={cmd} />
          </div>
          <pre className="overflow-x-auto rounded-lg border border-line bg-surface-2 p-2 font-mono text-[11px] whitespace-pre-wrap break-all">
            {cmd}
          </pre>
        </div>
      ))}
    </Disclosure>
  );
}

export function BackupStep({
  phrase,
  origin,
  onNext,
}: {
  phrase: string;
  origin?: PhraseOrigin | null;
  onNext: () => void;
}) {
  const [visible, setVisible] = useState(false);
  const [saved, setSaved] = useState(false);
  const words = phrase.split(/\s+/);
  return (
    <div className="space-y-6">
      <Heading icon={<ShieldCheck size={22} weight="duotone" />} title="Write down your recovery phrase">
        Write these {words.length} words on paper, in order. Anyone who has them can take your funds.
      </Heading>
      <div className="relative">
        <ol className={cn("grid grid-cols-2 gap-2 sm:grid-cols-3", !visible && "select-none blur-md")} aria-hidden={!visible}>
          {words.map((w, i) => (
            <li key={i} className="flex items-center gap-2 rounded-lg border border-line bg-surface-2 px-3 py-2 font-mono text-sm">
              <span className="w-5 text-right text-xs text-muted">{i + 1}</span>
              {w}
            </li>
          ))}
        </ol>
        {!visible && (
          <div className="absolute inset-0 flex items-center justify-center">
            <Button variant="secondary" onClick={() => setVisible(true)}>
              <Eye size={16} /> Show words
            </Button>
          </div>
        )}
      </div>
      {visible && (
        <Button variant="ghost" size="sm" onClick={() => setVisible(false)}>
          <EyeSlash size={16} /> Hide
        </Button>
      )}
      {visible && origin && <PhraseOriginCheck phrase={phrase} origin={origin} />}
      <SeedQrPanel phrase={phrase} />
      <label className="flex items-start gap-3 text-sm">
        <input type="checkbox" className="mt-1 accent-[var(--v-accent)]" checked={saved} onChange={(e) => setSaved(e.target.checked)} />
        I wrote the words down and stored them somewhere safe.
      </label>
      <Button size="lg" className="w-full" disabled={!saved} onClick={onNext}>
        Continue <ArrowRight size={18} />
      </Button>
    </div>
  );
}

/** Re-enter 3 random words; the server checks them and marks the backup verified. */
export function ConfirmStep({
  phrase,
  onBack,
  onNext,
  onSkip,
}: {
  phrase: string;
  onBack: () => void;
  onNext: () => void;
  /** Shown only when `ALLOD_SKIP_BACKUP_CHECK` is set (testing). */
  onSkip?: () => void;
}) {
  const words = useMemo(() => phrase.split(/\s+/), [phrase]);
  const positions = useMemo(() => pickPositions(words.length, 3), [words.length]);
  const [answers, setAnswers] = useState<Record<number, string>>({});
  const correct = positions.every((p) => (answers[p] ?? "").trim().toLowerCase() === words[p]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  async function confirm() {
    setBusy(true);
    setError(null);
    try {
      await verifyBackup(Object.fromEntries(positions.map((p) => [p, answers[p]!.trim().toLowerCase()])));
      onNext();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="space-y-6">
      <Heading icon={<CheckCircle size={22} weight="duotone" />} title="Check your backup">
        Type the requested words from your paper copy.
      </Heading>
      <div className="space-y-3">
        {positions.map((p) => (
          <div key={p} className="space-y-1">
            <Label htmlFor={`word-${p}`}>Word #{p + 1}</Label>
            <Input
              id={`word-${p}`}
              autoComplete="off"
              spellCheck={false}
              className="font-mono"
              value={answers[p] ?? ""}
              onChange={(e) => setAnswers({ ...answers, [p]: e.target.value })}
            />
          </div>
        ))}
      </div>
      <div className="flex gap-3">
        <Button variant="secondary" onClick={onBack}>
          <ArrowLeft size={16} /> Show words again
        </Button>
        <Button className="flex-1" size="lg" disabled={!correct || busy} onClick={() => void confirm()}>
          Confirm backup
        </Button>
      </div>
      {error && <Alert tone="danger" title="Could not confirm the backup">{error}</Alert>}
      {onSkip && (
        <div className="space-y-2 border-t border-line pt-4">
          <p className="text-xs text-muted">
            Testing mode: you can skip this check. Allod keeps warning you until the backup is checked, and
            without the words you cannot recover your funds.
          </p>
          <Button variant="ghost" size="sm" onClick={onSkip}>
            Skip check
          </Button>
        </div>
      )}
    </div>
  );
}

/**
 * Optional fast sync (AssumeUTXO). Only offered for the bundled Bitcoin node while it is
 * still syncing; otherwise the step skips itself. Fast sync is the default choice.
 *
 * The step decides for itself, so it must never move on just because a request failed:
 * `/api/sync/fast` is asked as soon as the wizard gets here, and a check that errors (the
 * node still starting up after setup, a lost connection) used to advance silently and the
 * owner never saw the choice. Only a definite answer skips the question.
 */
function SyncChoiceStep({ onNext }: { onNext: () => void }) {
  const fs = useSWR<FastSyncInfo>("/api/sync/fast", fetcher);
  const progress = useSWR<SetupProgress>("/api/setup/progress", fetcher);
  // Opt-in block filters: an older bitcoind image does not report, and the choice is
  // simply not shown then.
  const bf = useSWR<BlockFiltersInfo>("/api/sync/blockfilters", fetcher, { refreshInterval: 15000 });
  const [keepChoice, setKeepChoice] = useState<boolean | null>(null);
  const [mode, setMode] = useState<"full" | "fast">("fast");
  // null = untouched, so the suggested URL shows and follows the suggestion.
  const [url, setUrl] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const synced = progress.data?.bitcoind?.initial_block_download === false;
  // available: false (another chain source) and an already-synced Bitcoin node are the only
  // answers that end the step by themselves. A failed check asks the owner instead.
  const check: "loading" | "ask" | "unavailable" | "failed" =
    fs.data?.available === false || synced
      ? "unavailable"
      : fs.data?.available === true
        ? "ask"
        : fs.error
          ? "failed"
          : "loading";

  useEffect(() => {
    if (check === "unavailable") onNext();
  }, [check, onNext]);
  if (check === "failed") {
    return (
      <div className="space-y-4">
        <Heading icon={<Lightning size={22} weight="duotone" />} title="Initial sync">
          Your Bitcoin node has to catch up with the network before Lightning can start.
        </Heading>
        <Alert tone="warn" title="Could not check whether fast sync is available">
          The node did not answer. You can try again, or continue and let Bitcoin check every
          block since 2009.
        </Alert>
        <div className="flex gap-3">
          <Button
            variant="secondary"
            onClick={() => {
              void fs.mutate();
              void progress.mutate();
            }}
          >
            Try again
          </Button>
          <Button className="flex-1" onClick={onNext}>
            Continue <ArrowRight size={18} />
          </Button>
        </div>
      </div>
    );
  }
  if (!fs.data || check !== "ask") return <p className="text-sm text-muted">Checking the Bitcoin node…</p>;
  const sug = fs.data.suggestion;
  const snapshotUrl = url ?? sug?.url ?? "";
  const bfState = bf.data?.available ? bf.data.status?.state : undefined;
  const bfOpen = bfState === "available" || bfState === "restarting";
  const keep = bfOpen && (keepChoice ?? !!bf.data?.requested);
  const room = bf.data?.fast_sync_room;
  const noRoom = keep && mode === "fast" && room != null && !room.fits;

  async function save() {
    setError(null);
    setBusy(true);
    try {
      // Block filters first: the restart that turns the index on must come before a
      // snapshot is loaded.
      if (bfOpen && keep !== !!bf.data?.requested) await api.post("/api/sync/blockfilters", { keep });
      if (mode === "full") return onNext();
      await api.post("/api/sync/fast", { url: snapshotUrl.trim() });
      onNext();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const option = (id: "full" | "fast", title: string, body: string) => (
    <button
      type="button"
      onClick={() => setMode(id)}
      className={cn("w-full rounded-lg border px-4 py-3 text-left", mode === id ? "border-accent bg-accent-soft/50" : "border-line")}
    >
      <span className="block text-sm font-medium">{title}</span>
      <span className="block text-xs text-muted">{body}</span>
    </button>
  );

  return (
    <div className="space-y-6">
      <Heading icon={<Lightning size={22} weight="duotone" />} title="Initial sync">
        Your Bitcoin node has to catch up with the network before Lightning can start.
      </Heading>
      <div className="space-y-2">
        {option(
          "fast",
          "Fast sync from a snapshot (default)",
          "Starts from a UTXO snapshot (AssumeUTXO): usable in about an hour after the download. Old blocks are still checked in the background.",
        )}
        {option("full", "Full validation", "Checks every block since 2009. Takes one to several days, depending on the machine.")}
      </div>
      <FastSyncSafety />
      {mode === "fast" && (
        <div className="space-y-3">
          <div className="space-y-1">
            <Label htmlFor="snap-url">Snapshot URL</Label>
            <Input
              id="snap-url"
              value={snapshotUrl}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://…/utxo-935000.dat"
              spellCheck={false}
            />
          </div>
          <p className="text-xs text-muted">
            {sug && `The suggested file (height ${sug.height.toLocaleString()}) is from ${sug.source}; any other source works the same. `}
            The download is about 9–10 GB and is deleted once loaded.
          </p>
        </div>
      )}
      {bfState && (
        <BlockFiltersChoice
          state={bfState}
          keep={keep}
          onKeep={setKeepChoice}
          estimateBytes={bf.data?.status?.estimate_bytes}
          fastSync={mode === "fast"}
          room={room}
        />
      )}
      {error && <Alert tone="danger" title="Could not start the sync">{error}</Alert>}
      <Button
        size="lg"
        className="w-full"
        disabled={busy || noRoom || (mode === "fast" && !snapshotUrl.trim())}
        onClick={() => void save()}
      >
        {busy && <Spinner size={18} className="animate-spin" />} Continue <ArrowRight size={18} />
      </Button>
    </div>
  );
}

function gigabytes(bytes: number) {
  return `${Math.max(1, Math.round(bytes / 1e9)).toLocaleString()} GB`;
}

/**
 * Opt-in compact block filters (BIP158) for other wallets and tools. Allod does not need
 * them. A pruned node can only keep an index that ran from the first block, so the choice
 * is open while the node is fresh; with fast sync the blocks after the snapshot also stay
 * on disk until the background check reaches it, which the disk must hold.
 */
function BlockFiltersChoice({
  state,
  keep,
  onKeep,
  estimateBytes,
  fastSync,
  room,
}: {
  state: NonNullable<BlockFiltersInfo["status"]>["state"];
  keep: boolean;
  onKeep: (keep: boolean) => void;
  estimateBytes?: number;
  fastSync: boolean;
  room?: BlockFiltersInfo["fast_sync_room"];
}) {
  if (state === "disabled" || state === "host_setting") return null;
  if (state === "active") return <p className="text-xs text-muted">Compact block filters are kept: the index runs from the first block.</p>;
  if (state === "after_sync")
    return <p className="text-xs text-muted">This node keeps every block, so compact block filters are built after the initial sync.</p>;
  if (state === "too_late")
    return (
      <p className="text-xs text-muted">
        Compact block filters can no longer be kept: this pruned node has already deleted its oldest blocks.
      </p>
    );
  if (state === "failed")
    return (
      <Alert tone="warn" title="Block filters were not turned on">
        Bitcoin restarted without the block filter index. Its log says why.
      </Alert>
    );
  return (
    <div className="space-y-3">
      <label className="flex items-start gap-3 text-sm">
        <input type="checkbox" className="mt-1 accent-[var(--v-accent)]" checked={keep} onChange={(e) => onKeep(e.target.checked)} />
        <span>
          <span className="block font-medium">Keep compact block filters</span>
          <span className="block space-y-1 text-xs text-muted">
            <span className="block">
              Lets wallets that support compact block filters (BIP157/158, also called Neutrino) sync from your own node. They download
              a small filter per block, check it on the device and fetch only the blocks that concern them: faster wallet syncs than
              scanning the chain, and no public server learns your addresses. Tools can also read the filters with{" "}
              <span className="font-mono">getblockfilter</span>.
            </span>
            <span className="block">
              Wallets connect to this node&apos;s Bitcoin port (8333), which has to be reachable from them. Allod itself does not need
              the filters.
            </span>
            <span className="block">
              They take {estimateBytes ? `about ${gigabytes(estimateBytes)}` : "more"} of disk and some CPU during the sync, and can
              only be chosen now: this pruned node cannot add them later.
            </span>
          </span>
        </span>
      </label>
      {keep && fastSync && room && !room.fits && (
        <Alert tone="warn" title="Not enough disk for fast sync with block filters">
          The blocks after the snapshot (about {gigabytes(room.post_snapshot_bytes)}) stay on disk until the background check reaches height{" "}
          {room.snapshot_height.toLocaleString()}: about {gigabytes(room.needed_bytes)} needed, {gigabytes(room.space_bytes)} available.
          Choose full validation, or do not keep block filters.
        </Alert>
      )}
      {keep && fastSync && room?.fits && (
        <p className="text-xs text-muted">
          With fast sync, the blocks after the snapshot (about {gigabytes(room.post_snapshot_bytes)}) stay on disk until the background
          check reaches height {room.snapshot_height.toLocaleString()}. This disk has room for them.
        </p>
      )}
    </div>
  );
}

/** Why loading a UTXO snapshot is safe: shown wherever fast sync is offered. */
function FastSyncSafety() {
  return (
    <div className="space-y-2 rounded-lg border border-line bg-surface-2/40 p-4 text-sm">
      <p className="flex items-center gap-2 font-medium">
        <ShieldCheck size={18} weight="duotone" className="text-ok" /> Why fast sync is safe
      </p>
      <ul className="list-disc space-y-1.5 pl-5 text-xs text-muted">
        <li>
          The snapshot&apos;s hash is written into Bitcoin Core itself, reviewed like the rest of its code. Your node rejects any file
          that does not match it exactly, so it does not matter who serves the download: a wrong or tampered file cannot be loaded.
        </li>
        <li>
          You already trust Bitcoin Core to check your bitcoin; the snapshot asks for no other trust. It is the same kind of shortcut
          as Bitcoin Core&apos;s default <span className="font-mono">assumevalid</span> setting.
        </li>
        <li>
          Every block after the snapshot is fully checked as usual. In the background your node also checks every block from 2009 up to
          the snapshot and confirms that it arrives at the same result. If it ever did not, it would stop and tell you.
        </li>
        <li>Your keys and your recovery phrase are not involved: the snapshot only lists which coins exist on the blockchain.</li>
      </ul>
      <p className="text-xs text-muted">
        The only thing the download reveals is your IP address to the server you fetch it from.
      </p>
    </div>
  );
}

/**
 * Fast sync offered after setup, while the stack's own Bitcoin node is still in its initial
 * sync: when the owner skipped it in the wizard, or for the built-in standby node after the
 * Lightning node switched to it (SPEC §2.3.2). Hidden once a snapshot was requested.
 */
export function FastSyncOffer({ progress }: { progress?: SetupProgress }) {
  const fs = useSWR<FastSyncInfo>("/api/sync/fast", fetcher, { refreshInterval: 15000 });
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const state = fs.data?.status?.state;
  const requested = !!fs.data?.requested_url && state !== "canceled" && state !== "failed";
  const syncing = progress?.bitcoind?.initial_block_download === true;
  if (!fs.data?.available || requested || state === "loaded" || !syncing) return null;
  const sug = fs.data.suggestion;

  async function start() {
    setError(null);
    setBusy(true);
    try {
      await api.post("/api/sync/fast", { url: url.trim() });
      await fs.mutate();
      setOpen(false);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  if (!open) {
    return (
      <div className="mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-line px-4 py-3">
        <span className="text-sm">
          <span className="font-medium">Speed it up with fast sync.</span>{" "}
          <span className="text-muted">Start from a UTXO snapshot: usable in hours instead of days.</span>
        </span>
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            setOpen(true);
            if (!url && sug) setUrl(sug.url);
          }}
        >
          Use fast sync
        </Button>
      </div>
    );
  }
  return (
    <div className="mt-4 space-y-4 rounded-lg border border-line p-4">
      <p className="text-sm font-medium">Fast sync from a snapshot</p>
      <FastSyncSafety />
      <div className="space-y-1">
        <Label htmlFor="snap-url-later">Snapshot URL</Label>
        <Input id="snap-url-later" value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://…/utxo-935000.dat" spellCheck={false} />
      </div>
      <p className="text-xs text-muted">
        {sug && `The suggested file (height ${sug.height.toLocaleString()}) is from ${sug.source}; any other source works the same. `}
        The download is about 9–10 GB and is deleted once loaded. Blocks already downloaded are kept.
      </p>
      {error && <Alert tone="danger" title="Could not start fast sync">{error}</Alert>}
      <div className="flex gap-3">
        <Button disabled={busy || !url.trim()} onClick={() => void start()}>
          {busy && <Spinner size={18} className="animate-spin" />} Start fast sync
        </Button>
        <Button variant="secondary" onClick={() => setOpen(false)}>
          Not now
        </Button>
      </div>
    </div>
  );
}

const LOAD_PHASE: Record<NonNullable<FastSyncStatus["phase"]>, string> = {
  starting: "starting",
  coins: "loading coins",
  writing: "writing to disk",
  checking: "checking the snapshot against Bitcoin Core (several minutes)",
  finishing: "finishing",
};

function fastSyncText(s: FastSyncStatus): { value: string; done: boolean; pct?: number | null; warn?: boolean } {
  const dl = s.total ? Math.min(100, ((s.bytes ?? 0) / s.total) * 100) : null;
  const gb = (n?: number) => ((n ?? 0) / 1e9).toFixed(1);
  switch (s.state) {
    case "downloading":
      return { value: `downloading ${dl != null ? `${Math.floor(dl)}% · ` : ""}${gb(s.bytes)}${s.total ? ` of ${gb(s.total)}` : ""} GB`, done: false, pct: dl };
    case "download_error":
      return { value: s.detail ?? "download interrupted, retrying", done: false, pct: dl, warn: true };
    case "waiting_for_headers":
      return { value: `waiting for block headers (${(s.headers ?? 0).toLocaleString()})`, done: false, pct: null };
    case "loading": {
      const at = s.base_height ? ` at ${s.base_height.toLocaleString()}` : "";
      if (s.phase === "coins" && s.pct != null) {
        const millions = s.coins ? ` · ${(s.coins / 1e6).toFixed(0)}M coins` : "";
        return { value: `loading snapshot${at}: ${Math.floor(s.pct)}%${millions}`, done: false, pct: s.pct };
      }
      return { value: `loading snapshot${at}${s.phase ? `: ${LOAD_PHASE[s.phase]}` : ""}`, done: false, pct: null };
    }
    case "load_interrupted":
      return { value: "loading was interrupted, retrying", done: false, pct: null, warn: true };
    case "loaded":
      return { value: `loaded${s.base_height ? ` at ${s.base_height.toLocaleString()}` : ""}`, done: true };
    case "failed":
      return { value: `failed: ${s.error ?? "unknown error"}`, done: false, warn: true };
    case "not_needed":
      return { value: "not needed", done: true };
    case "canceled":
      return { value: "canceled", done: true };
  }
}

function DoneStep({ onFinish }: { onFinish: () => void }) {
  const { data } = useSWR<SetupProgress>("/api/setup/progress", fetcher, { refreshInterval: 5000 });
  return (
    <div className="space-y-6">
      <Heading icon={<CheckCircle size={22} weight="duotone" />} title="Your node is set up">
        The Lightning node starts once Bitcoin has caught up. You can close this page; it keeps working.
      </Heading>
      <SyncStatus progress={data} />
      <Button size="lg" className="w-full" onClick={onFinish}>
        Go to Allod <ArrowRight size={18} />
      </Button>
    </div>
  );
}

type StatusRow = {
  label: string;
  value: string;
  done: boolean;
  /** 0–100 for a bar, null for a bar without a known percentage, undefined for none. */
  pct?: number | null;
  warn?: boolean;
  /** Time-left text under the bar. */
  eta?: string;
};

function ProgressBar({ pct, warn }: { pct: number | null; warn?: boolean }) {
  const color = warn ? "bg-warn" : "bg-accent";
  return (
    <div
      className="h-1.5 w-full overflow-hidden rounded-full bg-surface-2"
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct == null ? undefined : Math.floor(pct)}
    >
      {pct == null ? (
        <div className={cn("h-full w-1/3 rounded-full motion-safe:animate-[allod-indeterminate_1.6s_ease-in-out_infinite]", color)} />
      ) : (
        <div className={cn("h-full rounded-full transition-[width] duration-700", color)} style={{ width: `${Math.max(1, pct)}%` }} />
      )}
    </div>
  );
}

/**
 * The gossip sidecar (SPEC §2.3.2 rule 5) builds the Lightning graph before ldk-server
 * starts: peers and channels learned (this row), then the funding check against
 * bitcoind's UTXO set ({@link fundingRow}).
 */
function gossipRow(gossip: SetupProgress["gossip"]): StatusRow | null {
  if (!gossip) return null;
  const g = gossip.status;
  const label = "Lightning network graph";
  if (!g) {
    return { label, value: gossip.error ? "gossip sidecar not reachable" : "starting", done: false, warn: !!gossip.error, pct: null };
  }
  const channels = g.graph_channels.toLocaleString();
  const nodes = g.graph_nodes.toLocaleString();
  const peers = `${g.peers_connected} peer${g.peers_connected === 1 ? "" : "s"}`;
  if (g.state === "degraded" && !g.verify.last_error) {
    return { label, value: g.last_error ?? "degraded", done: false, warn: true, pct: null };
  }
  if (g.state === "starting") {
    return { label, value: g.peers_connected > 0 ? `connected to ${peers}` : "finding peers", done: false, pct: null };
  }
  if (g.state === "syncing") {
    return { label, value: `syncing from ${peers} · ${channels} channels, ${nodes} nodes`, done: false, pct: null };
  }
  // The graph has settled; what remains is the funding check.
  return { label, value: `${channels} channels, ${nodes} nodes · ${peers}`, done: true };
}

/** The sidecar's funding check: waits for Bitcoin, then one scan of the UTXO set. */
function fundingRow(gossip: SetupProgress["gossip"]): StatusRow | null {
  const g = gossip?.status;
  if (!g) return null;
  const v = g.verify;
  if (g.ready) {
    if (!v.enabled) return { label: "Funding check", value: "off · channels served unverified", done: true };
    const btc = (v.unspent_capacity_sats / 1e8).toLocaleString(undefined, { maximumFractionDigits: 0 });
    return { label: "Funding check", value: `${v.unspent_channels.toLocaleString()} channels funded · ${btc} BTC`, done: true };
  }
  if (v.last_error) {
    return { label: "Funding check", value: v.last_error, done: false, warn: true, pct: null };
  }
  if (v.scanning) {
    const pct = v.scan_progress ?? null;
    return {
      label: "Funding check",
      value: pct ? `scanning the UTXO set ${Math.floor(pct)}% · ${g.graph_channels.toLocaleString()} channels` : "bitcoind is preparing the UTXO scan",
      done: false,
      pct: pct || null,
      eta: pct ? formatEta(etaSeconds("gossip-scan", 100)) : undefined,
    };
  }
  const chain = v.waiting_for_chain;
  if (chain) {
    return { label: "Funding check", value: `waiting for Bitcoin sync (${chain.blocks.toLocaleString()} of ${chain.headers.toLocaleString()})`, done: false };
  }
  if (g.state === "verifying") {
    return { label: "Funding check", value: v.enabled ? "starting" : "waiting for bitcoind", done: false, pct: null };
  }
  return { label: "Funding check", value: "after the Lightning network graph", done: false };
}

/**
 * Enough decimals that a slow sync visibly moves: 0.01% of the ~40,000 blocks after a
 * snapshot is 4 blocks; whole percents of a full sync can take hours each.
 */
function pctText(pct: number): string {
  return pct < 10 ? pct.toFixed(2) : pct < 99.95 ? pct.toFixed(1) : "99.9";
}

/** Records the sync figures of one progress response for the time-left estimates. */
function recordSync(p: SetupProgress | undefined) {
  const b = p?.bitcoind;
  // Timed by when bitcoind answered: a busy node's repeated last answer is not a stall.
  const at = b?.updated_at != null ? b.updated_at * 1000 : undefined;
  // The server's recent history gives an estimate on the first response; readings
  // already recorded are skipped (not newer than the last sample).
  for (const [t, blocks, vp] of b?.history ?? []) {
    if (blocks != null) recordProgress("btc-blocks", blocks, 600_000, t * 1000);
    if (vp != null) recordProgress("btc-vp", vp, 600_000, t * 1000);
  }
  if (b?.blocks != null) recordProgress("btc-blocks", b.blocks, 600_000, at);
  if (b?.verification_progress != null) recordProgress("btc-vp", b.verification_progress, 600_000, at);
}

export function SyncStatus({ progress }: { progress?: SetupProgress }) {
  // Polled every 5 s. Samples are recorded from the data, not in onSuccess: SWR calls
  // that only for the component that started the request, and the parent polls the
  // same key, so some responses would be missed.
  const own = useSWR<SetupProgress>("/api/setup/progress", fetcher, { refreshInterval: 5000 });
  useEffect(() => recordSync(progress), [progress]);
  useEffect(() => {
    recordSync(own.data);
    const scan = own.data?.gossip?.status?.verify;
    if (scan?.scanning && scan.scan_progress != null) recordProgress("gossip-scan", scan.scan_progress, 120_000);
  }, [own.data]);
  const fast = useSWR<FastSyncInfo>(progress ? "/api/sync/fast" : null, fetcher, { refreshInterval: 5000 });
  useEffect(() => {
    const st = fast.data?.status;
    if (st?.state === "downloading" && st.bytes != null) recordProgress("fs-dl", st.bytes, 120_000);
    if (st?.state === "loading" && st.phase === "coins" && st.pct != null) recordProgress("fs-load", st.pct, 120_000);
  }, [fast.data]);
  useProgressSamples();
  // Ticks each minute: precise enough for "figures from N min ago".
  const now = useNow();
  const fees = useFeeEstimates();
  if (!progress) return <p className="text-sm text-muted">Checking status…</p>;
  const btc = progress.bitcoind;
  const rows: StatusRow[] = [];
  // While a fast sync is under way, bitcoind's own numbers (blocks from genesis, or
  // nothing while paused) say nothing useful: only the snapshot's progress is shown.
  // Once loaded, the Bitcoin row is back, counting from the snapshot's block.
  const fs = fast.data?.status;
  const fsState = fs?.state;
  const fastPending =
    !!fast.data?.requested_url &&
    (!fsState ||
      fsState === "downloading" ||
      fsState === "download_error" ||
      fsState === "waiting_for_headers" ||
      fsState === "loading" ||
      fsState === "load_interrupted");
  const fromSnapshot = fsState === "loaded" ? fs?.base_height : undefined;
  if (fs && fast.data?.requested_url !== undefined && (fast.data.requested_url || fs.state !== "canceled")) {
    const eta =
      fs.state === "downloading" && fs.total
        ? formatEta(etaSeconds("fs-dl", fs.total))
        : fs.state === "loading" && fs.phase === "coins"
          ? formatEta(etaSeconds("fs-load", 100))
          : undefined;
    rows.push({ label: "Fast sync", ...fastSyncText(fs), eta });
  } else if (fast.data?.requested_url) {
    rows.push({ label: "Fast sync", value: "starting", done: false, pct: null });
  }
  if (btc && !btc.error && !fastPending) {
    const blocks = btc.blocks ?? 0;
    const headers = btc.headers ?? 0;
    // After a snapshot, count from its block; otherwise Bitcoin Core's own estimate.
    const pct =
      fromSnapshot && headers > fromSnapshot
        ? Math.min(100, (Math.max(0, blocks - fromSnapshot) / (headers - fromSnapshot)) * 100)
        : btc.verification_progress != null
          ? Math.min(100, btc.verification_progress * 100)
          : null;
    // bitcoind can take a minute to answer while it connects blocks or flushes its
    // cache; the server then returns its last answer, and the row says how old it is.
    const age = btc.updated_at != null ? now - btc.updated_at : 0;
    const stale = age >= 30 ? ` · bitcoind busy, figures from ${formatAgo(age)} ago` : "";
    rows.push({
      label: "Bitcoin",
      value: btc.initial_block_download
        ? `syncing ${pct != null ? `${pctText(pct)}% · ` : ""}${blocks.toLocaleString()} of ${headers.toLocaleString()}${fromSnapshot ? ` from snapshot at ${fromSnapshot.toLocaleString()}` : ""}${stale}`
        : `synced at ${blocks.toLocaleString()}`,
      done: !btc.initial_block_download,
      pct: btc.initial_block_download ? pct : undefined,
      // Catch-up after a snapshot: blocks per second. Full validation: Bitcoin Core's
      // transaction-weighted progress, which stays closer to linear than block counts.
      eta: btc.initial_block_download
        ? formatEta(fromSnapshot ? etaSeconds("btc-blocks", headers) : etaSeconds("btc-vp", 1))
        : undefined,
    });
  }
  // Once Bitcoin is synced on mainnet, ldk-server's last gate is the fee estimator
  // (see images/ldk-server/ldk-entrypoint.sh): say so instead of "starting".
  const fee = btc && !btc.error && btc.initial_block_download === false ? feeEstimateSummary(fees.data) : undefined;
  if (fee) {
    rows.push({ label: "Fee estimates", value: fee.value, done: fee.done, warn: fee.warn });
  }
  const graph = gossipRow(progress.gossip);
  if (graph) rows.push(graph);
  const funding = fundingRow(progress.gossip);
  if (funding) rows.push(funding);
  const graphPending = !!progress.gossip && !progress.gossip.status?.ready;
  const lnHeight = progress.node?.block_height;
  const btcSynced = !!btc && !btc.error && btc.initial_block_download === false;
  const waitingForFees = btc?.chain === "main" && !!fee && !fee.done;
  rows.push({
    label: "Lightning node",
    value:
      lnHeight != null
        ? `running at ${lnHeight.toLocaleString()}`
        : waitingForFees
          ? "waiting for fee estimates"
          : btcSynced && graphPending
            ? "waiting for the Lightning network graph"
            : progress.credentials.detail ?? (btcSynced ? "starting" : "waiting for Bitcoin"),
    done: lnHeight != null,
    pct: lnHeight == null && btcSynced ? null : undefined,
  });
  return (
    <ul className="divide-y divide-line rounded-lg border border-line">
      {rows.map((r) => (
        <li key={r.label} className="space-y-2 px-4 py-3 text-sm">
          <div className="flex items-center justify-between gap-4">
            <span className="flex items-center gap-2">
              {r.done ? (
                <CheckCircle size={18} weight="fill" className="text-ok" />
              ) : (
                <Spinner size={18} className={cn("motion-safe:animate-spin", r.warn ? "text-warn" : "text-muted")} />
              )}
              {r.label}
            </span>
            <span className={cn("text-right font-mono text-xs", r.warn ? "text-warn" : "text-muted")}>{r.value}</span>
          </div>
          {r.pct !== undefined && (
            <div className="space-y-1 pl-[26px]">
              <ProgressBar pct={r.pct} warn={r.warn} />
              {r.eta && <p className="text-right text-[11px] text-muted">{r.eta}</p>}
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}
