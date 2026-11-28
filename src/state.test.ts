// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import { emptyOpen, emptyVault, normalizeOpen } from "./model";
import { S, errorText, flushOpen, saveOpen, saveVault } from "./state";

/** A backend that records what is saved; single methods are replaced per test. */
function backend(over: Partial<Backend>): Backend {
  return { logError: () => {}, saveOpen: async () => {}, vaultSave: async () => {}, ...over } as Backend;
}

beforeEach(() => {
  document.body.innerHTML = '<span id="saved"></span><div id="toast-area"></div>';
  S.data = emptyOpen();
  S.vault = null;
  S.view = "home";
  S.saved = true;
});

describe("saving the vault", () => {
  it("throws when the write fails, so callers cannot report success", async () => {
    const logged: string[] = [];
    S.backend = backend({ vaultSave: async () => Promise.reject("io: Zugriff verweigert"), logError: (m) => logged.push(m) });
    S.vault = emptyVault();
    await expect(saveVault()).rejects.toBe("save_failed");
    expect(S.saved).toBe(false);
    expect(logged).toHaveLength(1);
    // the user sees a sentence, not a code
    expect(errorText("save_failed")).toMatch(/Speichern hat nicht geklappt/);
  });

  it("marks everything saved after a successful write", async () => {
    const vaultSave = vi.fn(async () => {});
    S.backend = backend({ vaultSave });
    S.vault = emptyVault();
    await saveVault();
    expect(vaultSave).toHaveBeenCalledOnce();
    expect(S.saved).toBe(true);
  });

  it("does nothing while the vault is locked", async () => {
    const vaultSave = vi.fn(async () => {});
    S.backend = backend({ vaultSave });
    await saveVault();
    expect(vaultSave).not.toHaveBeenCalled();
  });
});

describe("open data that could not be read", () => {
  it("is never overwritten by the empty stand-in", async () => {
    vi.useFakeTimers();
    const save = vi.fn(async () => {});
    S.backend = backend({ saveOpen: save });
    S.view = "loadfail";
    saveOpen();
    await vi.advanceTimersByTimeAsync(1000);
    S.saved = false;
    await flushOpen();
    expect(save).not.toHaveBeenCalled();
    vi.useRealTimers();
  });

  it("is saved as before on every other screen", async () => {
    vi.useFakeTimers();
    const save = vi.fn(async () => {});
    S.backend = backend({ saveOpen: save });
    saveOpen();
    await vi.advanceTimersByTimeAsync(1000);
    expect(save).toHaveBeenCalledOnce();
    vi.useRealTimers();
  });
});

describe("the reminder to print the emergency sheet", () => {
  it("is off for data written before the field existed", () => {
    const old = JSON.parse(JSON.stringify(emptyOpen()));
    delete old.settings.codesPending;
    expect(normalizeOpen(old).settings.codesPending).toBeUndefined();
  });

  it("survives loading and saving", () => {
    const data = emptyOpen();
    data.settings.codesPending = true;
    expect(normalizeOpen(JSON.parse(JSON.stringify(data))).settings.codesPending).toBe(true);
  });
});
