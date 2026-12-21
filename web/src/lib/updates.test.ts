import { describe, expect, it } from "vitest";
import { compareVersions, noteBullets, releasesBetween } from "./updates";

const rel = (version: string) => ({ version, notes: "", published_at: 1 });

describe("release notes", () => {
  it("keeps the bullets and leaves out how to get the images", () => {
    expect(
      noteBullets("- One thing\n  over two lines\n- `code` two\n\nCompose bundle for VPS installs. Images on x."),
    ).toEqual(["One thing over two lines", "`code` two"]);
    expect(noteBullets("Just text.")).toBeNull();
  });

  it("orders versions by number and nightlies not at all", () => {
    expect(compareVersions("0.8.10", "0.8.9")).toBeGreaterThan(0);
    expect(compareVersions("0.8.2", "0.8.2")).toBe(0);
    expect(compareVersions("nightly-20261116-1600", "0.8.2")).toBeNull();
  });

  it("lists every release since the one seen last", () => {
    const all = ["0.9.0", "0.8.10", "0.8.9", "0.8.2"].map(rel);
    const versions = (from: string | null, to: string) => releasesBetween(all, from, to).map((r) => r.version);
    expect(versions("0.8.2", "0.8.10")).toEqual(["0.8.10", "0.8.9"]);
    expect(versions(null, "0.8.10")).toEqual(["0.8.10"]);
    expect(versions("0.8.10", "0.8.10")).toEqual([]);
    expect(versions("0.8.10", "nightly-20261220-0100")).toEqual([]);
  });
});
