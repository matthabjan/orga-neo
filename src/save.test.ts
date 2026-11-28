// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import { emptyOpen, emptyVault } from "./model";
import { OPEN_RETRY_MS, S, flushOpen, hideToast, saveOpen, saveVault } from "./state";

const total = OPEN_RETRY_MS.reduce((a, b) => a + b, 0) + 1_000;
const indicator = () => document.getElementById("saved")!.textContent;

function backend(over: Partial<Backend>): Backend {
  return { logError: () => {}, saveOpen: async () => {}, vaultSave: async () => {}, ...over } as Backend;
}

/** A saveOpen that fails `n` times, then works. */
function failing(n: number) {
  let calls = 0;
  return vi.fn(async () => {
    if (calls++ < n) throw "io: busy";
  });
}

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = '<span id="saved"></span><div id="toast-area"></div>';
  S.data = emptyOpen();
  S.vault = null;
  S.view = "home";
  // settle whatever an earlier test left behind
  S.backend = backend({});
  saveOpen();
  await vi.advanceTimersByTimeAsync(total);
});
afterEach(() => {
  hideToast();
  vi.useRealTimers();
});

describe("saving open data", () => {
  it("tries again after a short pause when a write fails", async () => {
    const save = failing(2);
    S.backend = backend({ saveOpen: save });
    saveOpen();
    await vi.advanceTimersByTimeAsync(total);
    expect(save).toHaveBeenCalledTimes(3);
    expect(indicator()).toBe("Alles gespeichert");
    expect(document.querySelector(".toast")).toBeNull();
  });

  it("says so plainly after the last try, and logs only the reason", async () => {
    const logged: string[] = [];
    const save = failing(99);
    S.backend = backend({ saveOpen: save, logError: (m) => logged.push(m) });
    S.data.notes.push({ id: "n", title: "Privat", text: "geheim", date: "2026-01-01" } as never);
    saveOpen();
    await vi.advanceTimersByTimeAsync(total);
    expect(save).toHaveBeenCalledTimes(OPEN_RETRY_MS.length + 1);
    expect(indicator()).toBe("Nicht gespeichert");
    expect(S.saved).toBe(false);
    expect(document.querySelector(".toast-err")?.textContent).toMatch(/nicht gespeichert werden/);
    expect(logged).toHaveLength(1);
    expect(logged[0]).not.toMatch(/geheim|Privat/);
  });

  it("stops retrying when a newer change starts its own save", async () => {
    const save = failing(1);
    S.backend = backend({ saveOpen: save });
    saveOpen();
    await vi.advanceTimersByTimeAsync(300); // first try failed, waiting
    saveOpen();
    await vi.advanceTimersByTimeAsync(total);
    expect(save).toHaveBeenCalledTimes(2);
    expect(indicator()).toBe("Alles gespeichert");
  });

  it("writes a pending change at once when asked (closing, update)", async () => {
    const save = vi.fn(async () => {});
    S.backend = backend({ saveOpen: save });
    saveOpen();
    await flushOpen();
    expect(save).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(total);
    expect(save).toHaveBeenCalledOnce();
  });

  it("reports a failed flush to the caller", async () => {
    S.backend = backend({ saveOpen: failing(99) });
    saveOpen();
    await expect(flushOpen()).rejects.toBe("io: busy");
    expect(indicator()).toBe("Nicht gespeichert");
  });

  it("is not hidden by a later successful vault save", async () => {
    S.backend = backend({ saveOpen: failing(99) });
    saveOpen();
    await vi.advanceTimersByTimeAsync(total);
    S.vault = emptyVault();
    await saveVault();
    expect(indicator()).toBe("Nicht gespeichert");
  });
});
