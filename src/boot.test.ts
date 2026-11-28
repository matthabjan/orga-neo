import { describe, expect, it, vi } from "vitest";
import type { Backend, Status } from "./backend";
import { startState } from "./boot";

const status = (over: Partial<Status> = {}): Status =>
  ({ initialized: true, unlocked: false, dataDir: "x", dataDirFixed: false, dataDirMissing: false, logDir: "", legacyCodes: false, ...over }) as Status;

function backend(open: string | (() => Promise<string>)) {
  const logged: string[] = [];
  const b = {
    loadOpen: typeof open === "string" ? async () => open : open,
    logError: (m: string) => logged.push(m),
    vaultLock: vi.fn(async () => {}),
  } as unknown as Backend;
  return { b, logged };
}

describe("starting the app", () => {
  it("shows the missing-folder screen and never the setup when the chosen folder is gone", async () => {
    const { b } = backend(async () => Promise.reject("must not be read"));
    expect(await startState(b, status({ dataDirMissing: true, initialized: false }))).toEqual({ view: "missing" });
  });

  it("stops on an unreadable open.json and logs the kind of failure, never the content", async () => {
    for (const text of ['{"events":[{"title":"Geheimtermin"', '{"events":{"title":"Geheimtermin"}}']) {
      const { b, logged } = backend(text);
      const r = await startState(b, status());
      expect(r.view).toBe("loadfail");
      expect(r.data).toBeUndefined();
      expect(logged).toHaveLength(1);
      expect(logged[0]).not.toMatch(/Geheimtermin/);
    }
  });

  it("stops as well when the file cannot be read at all", async () => {
    const { b, logged } = backend(async () => Promise.reject("io: Zugriff verweigert"));
    expect((await startState(b, status())).view).toBe("loadfail");
    expect(logged[0]).toMatch(/could not be read/);
  });

  it("opens the start page with the data, or the setup on a first start", async () => {
    const good = backend('{"events":[{"id":"a","title":"Arzt","date":"2026-11-30"}]}');
    const r = await startState(good.b, status());
    expect(r.view).toBe("home");
    expect(r.data!.events[0]).toMatchObject({ title: "Arzt", rep: "", rem: -1 });
    // no open.json yet (fresh folder): defaults, not a failure
    expect((await startState(backend("").b, status({ initialized: false }))).view).toBe("setup");
    expect((await startState(backend("").b, status())).view).toBe("home");
  });

  it("closes a vault that a reload left open, also when stopping on bad data", async () => {
    for (const text of ["{}", "kaputt"]) {
      const { b } = backend(text);
      await startState(b, status({ unlocked: true }));
      expect(b.vaultLock).toHaveBeenCalledOnce();
    }
  });
});
