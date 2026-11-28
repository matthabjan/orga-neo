// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import { emptyOpen } from "./model";
import { S, actions, errorText, saveOpen } from "./state";
import "./views/settings";

let calls: string[];

beforeEach(() => {
  document.body.innerHTML = '<span id="saved"></span><div id="toast-area"></div><dialog id="dlg"></dialog>';
  calls = [];
  S.data = emptyOpen();
  S.view = "settings";
  S.restoring = false;
  S.saved = true;
  S.backend = {
    kind: "tauri",
    logError: () => {},
    saveOpen: async () => void calls.push("saveOpen"),
    restoreApply: async () => (calls.push("restore"), "vor-wiederherstellung-1"),
  } as unknown as Backend;
  vi.spyOn(location, "reload").mockImplementation(() => {});
});

const apply = () => actions["backup-restore-apply"](document.createElement("button"), new Event("click"));

describe("restoring a backup", () => {
  it("writes a pending change first, then nothing more until the reload", async () => {
    vi.useFakeTimers();
    saveOpen(); // a change still in the 250 ms wait
    await apply();
    expect(calls).toEqual(["saveOpen", "restore"]);
    saveOpen();
    await vi.advanceTimersByTimeAsync(1000);
    expect(calls).toEqual(["saveOpen", "restore"]);
    expect(location.reload).toHaveBeenCalled();
    vi.useRealTimers();
  });

  it("allows saving again when the restore failed, and says why", async () => {
    S.backend = { ...S.backend, restoreApply: async () => Promise.reject("no_backup") } as Backend;
    await expect(apply()).rejects.toBe("no_backup");
    expect(S.restoring).toBe(false);
    expect(errorText("no_backup")).toMatch(/keine Orga-Neo-Sicherung/);
    expect(errorText("backup_is_current")).toMatch(/aktueller Datenordner/);
  });
});
