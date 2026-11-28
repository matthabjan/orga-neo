// @vitest-environment happy-dom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend, FoundDoc } from "./backend";
import { emptyOpen, emptyVault, normalizeVault } from "./model";
import { S, closeDialog } from "./state";
import { FOUND_FOLDER, addFound, offerUnlisted } from "./views/docs";

const lost: FoundDoc[] = [
  { id: "aa11", size: 17, ext: "pdf" },
  { id: "bb22", size: 5, ext: "bin" },
];

beforeEach(() => {
  document.body.innerHTML = '<span id="saved"></span><div id="toast-area"></div><dialog id="dlg"></dialog>';
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  S.data = emptyOpen();
  S.vault = emptyVault();
  S.backend = { kind: "tauri", vaultSave: async () => {}, logError: () => {}, docsUnlisted: async () => lost } as unknown as Backend;
});

describe("document files missing from the list", () => {
  it("are listed again in their own folder, under their own ids", async () => {
    await addFound(lost);
    const folder = S.vault!.folders.find((f) => f.name === FOUND_FOLDER)!;
    expect(folder.parent).toBe("");
    expect(S.vault!.docs.map((d) => [d.id, d.folder, d.file, d.size])).toEqual([
      ["aa11", folder.id, "Wiedergefundenes Dokument 1.pdf", 17],
      ["bb22", folder.id, "Wiedergefundenes Dokument 2.bin", 5],
    ]);
    // the result is an ordinary vault: it loads like any other
    expect(normalizeVault(JSON.parse(JSON.stringify(S.vault))).docs).toHaveLength(2);
  });

  it("are not listed twice, and later finds go on counting in the same folder", async () => {
    await addFound(lost);
    await addFound([...lost, { id: "cc33", size: 1, ext: "txt" }]);
    expect(S.vault!.docs.map((d) => d.title)).toEqual(["Wiedergefundenes Dokument 1", "Wiedergefundenes Dokument 2", "Wiedergefundenes Dokument 3"]);
    expect(S.vault!.folders.filter((f) => f.name === FOUND_FOLDER)).toHaveLength(1);
  });

  it("are only offered: nothing changes until the user agrees", async () => {
    const save = vi.fn(async () => {});
    S.backend = { ...S.backend, vaultSave: save } as Backend;
    await offerUnlisted();
    expect(document.getElementById("dlg")!.textContent).toMatch(/2 Dokumente wiedergefunden/);
    expect(S.vault!.docs).toHaveLength(0);
    expect(save).not.toHaveBeenCalled();
    closeDialog();
  });

  it("are asked about with every listed id, Papierkorb included", async () => {
    const docsUnlisted = vi.fn(async () => []);
    S.backend = { ...S.backend, docsUnlisted } as Backend;
    S.vault!.docs.push({ id: "in-use", title: "a", folder: "", file: "a.pdf", size: 1, date: "2026-01-01" });
    S.vault!.docs.push({ id: "trashed", title: "b", folder: "", file: "b.pdf", size: 1, date: "2026-01-01", deleted: "2026-11-01" });
    await offerUnlisted();
    expect(docsUnlisted).toHaveBeenCalledWith(["in-use", "trashed"]);
    expect(document.getElementById("dlg")!.hasAttribute("open")).toBe(false);
  });

  it("never disturb the unlock when the search fails", async () => {
    S.backend = { ...S.backend, docsUnlisted: async () => Promise.reject("io: x") } as Backend;
    await expect(offerUnlisted()).resolves.toBeUndefined();
  });
});
