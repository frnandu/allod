import { Key, Spinner } from "@phosphor-icons/react";
import { useEffect, useRef, useState } from "react";
import { Brand } from "../components/Brand";
import { PairedSignerContinue, SignerConnect, StoredKeyUnlock } from "../components/SignerConnect";
import { Alert } from "../components/ui/alert";
import { Button } from "../components/ui/button";
import { Card, CardContent } from "../components/ui/card";
import { ApiError, login } from "../lib/api";
import {
  chooseArchipelago,
  forgetPairedSigner,
  forgetSigner,
  hasArchipelagoSigner,
  pairedSigner,
  restoreSigner,
  storedLocalNpub,
  type Signer,
} from "../lib/signer";

/**
 * The signer to sign in with right away. A paired signer app is not one: after a session
 * expired, its owner confirms first rather than finding a request on the phone.
 */
function initialSigner(platform?: string): Signer | null {
  const restored = restoreSigner();
  if (restored) return restored.kind === "bunker" ? null : restored;
  if (pairedSigner()) return null;
  // Archipelago provides the signer, so there is nothing to choose there.
  return platform === "archipelago" && hasArchipelagoSigner() ? chooseArchipelago() : null;
}

/** Signs in with the chosen signer as soon as it is known; access decides the rest. */
export function SignIn({ platform }: { platform?: string }) {
  const [signer, setSigner] = useState<Signer | null>(() => initialSigner(platform));
  const [busy, setBusy] = useState(false);
  // Signers this browser already knows come first, the other ways one click away: a paired
  // signer app (one click) and a key stored here (its password).
  const [paired, setPaired] = useState(pairedSigner);
  const stored = storedLocalNpub();
  const known = !!paired || !!stored;
  const [allMethods, setAllMethods] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const tried = useRef<Signer | null>(null);

  async function signIn(s: Signer) {
    setError(null);
    setBusy(true);
    try {
      await login(s);
    } catch (e) {
      if (tried.current !== s) return; // cancelled
      setError(
        e instanceof ApiError && e.status === 403
          ? "This Nostr key is not an owner of this node."
          : e instanceof Error
            ? e.message
            : String(e),
      );
    } finally {
      if (tried.current === s) setBusy(false);
    }
  }

  /** Back to choosing a signer; a paired one stays paired. */
  function leave(all: boolean) {
    tried.current = null;
    void signer?.close?.();
    forgetSigner();
    setPaired(pairedSigner());
    setSigner(null);
    setBusy(false);
    setError(null);
    setAllMethods(all);
  }

  useEffect(() => {
    if (!signer || tried.current === signer) return;
    tried.current = signer;
    void signIn(signer);
  }, [signer]);

  return (
    <div className="v-grain flex min-h-screen flex-col items-center justify-center px-4 py-10">
      <Brand size="lg" className="mb-10" />
      <Card className="w-full max-w-lg">
        <CardContent className="space-y-6 p-6 sm:p-8">
          <div className="space-y-2">
            <div className="flex size-11 items-center justify-center rounded-full bg-accent-soft text-accent">
              <Key size={22} weight="duotone" />
            </div>
            <h1 className="text-2xl font-semibold">Sign in</h1>
            <p className="text-muted">
              {signer || allMethods || !known
                ? "Use the Nostr key that owns this node."
                : paired
                  ? "Welcome back. Confirm the sign-in with your signer app."
                  : "Welcome back. Enter the password of your key."}
            </p>
          </div>

          {signer ? (
            <div className="space-y-4">
              {error ? (
                <div className="flex flex-wrap gap-2">
                  <Button variant="secondary" onClick={() => void signIn(signer)} disabled={busy}>
                    Try again
                  </Button>
                  <Button variant="ghost" onClick={() => leave(true)} disabled={busy}>
                    Use another signer
                  </Button>
                </div>
              ) : signer.kind === "bunker" ? (
                <>
                  <p className="flex items-center justify-center gap-2 text-sm text-muted">
                    <Spinner size={18} className="shrink-0 animate-spin" /> Approve the request in your signer app…
                  </p>
                  <Button variant="secondary" className="w-full" onClick={() => leave(false)}>
                    Cancel
                  </Button>
                </>
              ) : (
                <p className="flex items-center justify-center gap-2 text-sm text-muted">
                  <Spinner size={18} className="animate-spin" /> Signing in…
                </p>
              )}
            </div>
          ) : known && !allMethods ? (
            <div className="space-y-6">
              {paired && (
                <PairedSignerContinue
                  npub={paired.npub}
                  onConnected={(s) => setSigner(s)}
                  onForget={() => {
                    forgetPairedSigner();
                    setPaired(null);
                  }}
                />
              )}
              {stored && <StoredKeyUnlock npub={stored} onConnected={(s) => setSigner(s)} />}
              <button
                type="button"
                onClick={() => setAllMethods(true)}
                className="block w-full text-center text-sm text-muted hover:text-fg"
              >
                Use another sign-in method
              </button>
            </div>
          ) : (
            <div className="space-y-4">
              <SignerConnect
                onConnected={(s) => {
                  setSigner(s);
                }}
              />
              {known && (
                <button
                  type="button"
                  onClick={() => setAllMethods(false)}
                  className="block w-full text-center text-sm text-muted hover:text-fg"
                >
                  {paired ? "Back to the signer you used before" : "Back to the key in this browser"}
                </button>
              )}
            </div>
          )}
          {error && <Alert tone="danger" title="Sign-in failed">{error}</Alert>}
        </CardContent>
      </Card>
    </div>
  );
}
