// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Backend } from "./backend";
import { emptyOpen, emptyVault } from "./model";
import { S, hideToast } from "./state";
import { registerDocs, tooLargeNote } from "./views/docs";

beforeEach(() => {
  document.body.innerHTML = '<span id="saved"></span><div id="toast-area"></div><dialog id="dlg"></dialog>';
  S.data = emptyOpen();
  S.data.settings.originals = "keep";
  S.vault = emptyVault();
  S.backend = { kind: "tauri", vaultSave: async () => {}, logError: () => {} } as unknown as Backend;
});
afterEach(() => hideToast());

const toastText = () => document.querySelector(".toast")?.textContent ?? "";

describe("files too large to add", () => {
  it("are named, at most five, in one sentence", () => {
    expect(tooLargeNote([])).toBe("");
    expect(tooLargeNote(["a.mov"])).toBe("Nicht abgelegt, weil größer als 50 MB: „a.mov“.");
    expect(tooLargeNote(["1", "2", "3", "4", "5", "6", "7"])).toMatch(/„5“ und 2 weitere\.$/);
  });

  it("do not stop the others, and the notice says which were skipped and stays", async () => {
    await registerDocs({ added: [{ id: "d1", name: "Brief.pdf", size: 10 }], tooLarge: ["Urlaub.mov"] });
    expect(S.vault!.docs.map((d) => d.id)).toEqual(["d1"]);
    expect(toastText()).toMatch(/„Brief\.pdf“ abgelegt\..*„Urlaub\.mov“/);
    expect(document.querySelector(".toast-err")).not.toBeNull();
  });

  it("are reported when nothing else was added", async () => {
    await registerDocs({ added: [], tooLarge: ["Urlaub.mov"] });
    expect(S.vault!.docs).toHaveLength(0);
    expect(toastText()).toMatch(/Es wurde nichts abgelegt\. Nicht abgelegt, weil größer als 50 MB: „Urlaub\.mov“/);
  });

  it("are mentioned in the question about the originals", async () => {
    S.data.settings.originals = "ask";
    await registerDocs({ added: [{ id: "d1", name: "Brief.pdf", size: 10 }], tooLarge: ["Urlaub.mov"] });
    expect(document.getElementById("dlg")!.textContent).toMatch(/„Urlaub\.mov“/);
  });

  it("change nothing when every file fit", async () => {
    await registerDocs({ added: [{ id: "d1", name: "Brief.pdf", size: 10 }], tooLarge: [] });
    expect(toastText()).toBe("„Brief.pdf“ abgelegt.");
    expect(document.querySelector(".toast-err")).toBeNull();
  });
});
