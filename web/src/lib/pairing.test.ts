import { describe, expect, it } from "vitest";
import { linkLud16 } from "./pairing";

describe("linkLud16", () => {
  it("reads the address from a connection link", () => {
    expect(linkLud16("nostr+walletconnect://ab?relay=wss%3A%2F%2Fr&secret=cd&lud16=alice%40example.org")).toBe("alice@example.org");
  });
  it("is null without one", () => {
    expect(linkLud16("nostr+walletconnect://ab?relay=wss%3A%2F%2Fr&secret=cd")).toBeNull();
    expect(linkLud16("nostr+walletconnect://ab")).toBeNull();
  });
});
