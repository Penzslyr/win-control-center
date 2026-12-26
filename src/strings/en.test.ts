import { expect, test } from "vitest";
import { formatBytes, formatMs, formatState, tweakName } from "../lib/format";
import { tweakText } from "./en";

const catalogs = import.meta.glob<{ tweaks: { id: string; stringKey: string }[] }>("../../crates/core/catalog/*.json", { eager: true, import: "default" });

test("every catalog item has a name and a description", () => {
  const tweaks = Object.values(catalogs).flatMap((c) => c.tweaks);
  expect(tweaks.length).toBeGreaterThan(0);
  for (const tweak of tweaks) {
    expect(tweakText(tweak.stringKey), tweak.stringKey).toBeDefined();
    expect(tweakName(tweak.id)).not.toBe(tweak.id);
  }
});

test("unknown items fall back to their ID", () => {
  expect(tweakName("old.removed-item")).toBe("old.removed-item");
});

test("values are readable", () => {
  expect(formatState({ exists: false })).toBe("Not set");
  expect(formatState({ exists: true, type: "REG_DWORD", data: 0 })).toBe("0");
  expect(formatState({ exists: true, type: "RAW", data: { vtype: 3, hex: "00ff" } })).toBe("0x00ff");
  expect(formatState({ exists: true, startType: "auto", delayedAutoStart: true, running: false })).toBe("Automatic (delayed), stopped");
});

test("switches read as on or off, not as raw bytes", () => {
  const approved = { kind: "registry", hive: "HKCU", key: "Software\\X\\StartupApproved\\Run", name: "A", view: "64" } as const;
  expect(formatState({ exists: false }, approved)).toBe("On");
  expect(formatState({ exists: true, type: "RAW", data: { vtype: 3, hex: "020000" } }, approved)).toBe("On");
  expect(formatState({ exists: true, type: "RAW", data: { vtype: 3, hex: "030000" } }, approved)).toBe("Off");
  expect(formatState({ exists: true, enabled: true, delay: "PT5M", xml: "" })).toBe("On, after 5 minutes");
  expect(formatState({ exists: true, scheme: "x", name: "Balanced" })).toBe("Balanced");
});

test("sizes are short and readable", () => {
  expect([0, 999, 1536, 5_368_709_120, 430 * 1024 * 1024].map(formatBytes)).toEqual(["0 B", "999 B", "1.5 KB", "5 GB", "430 MB"]);
});

test("removed apps read as removed", () => {
  const app = { kind: "app", family: "X_1" } as const;
  expect(formatState({ exists: false }, app)).toBe("Removed");
  expect(formatState({ exists: true, package: "X_1.0" }, app)).toBe("Installed");
});

test("update pauses read as dates, and pings as milliseconds", () => {
  const target = { kind: "registry", hive: "HKLM", key: "K", name: "PauseUpdatesExpiryTime", view: "64" } as const;
  expect(formatState({ exists: true, type: "REG_SZ", data: "2027-01-02T06:00:00Z" }, target)).toMatch(/Jan 2, 2027/);
  expect([formatMs(12.345), formatMs(0.31), formatMs(240.6)]).toEqual(["12.3 ms", "0.3 ms", "241 ms"]);
});
