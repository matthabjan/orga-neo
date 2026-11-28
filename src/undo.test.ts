// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { putBack } from "./model";
import { hideToast, undoToast } from "./state";

const a = { id: "a" }, b = { id: "b" }, c = { id: "c" };

describe("putting a deleted entry back", () => {
  it("returns it to its old place", () => {
    expect(putBack([a, c], b, 1)).toEqual([a, b, c]);
    expect(putBack([b, c], a, 0)).toEqual([a, b, c]);
  });

  it("puts it at the end when the list got shorter meanwhile", () => {
    expect(putBack([a], c, 2)).toEqual([a, c]);
    expect(putBack([], c, 5)).toEqual([c]);
  });

  it("never adds it twice and does not change the given list", () => {
    const list = [a, b];
    expect(putBack(list, b, 0)).toBe(list);
    const out = putBack(list, c, 1);
    expect(list).toEqual([a, b]);
    expect(out).toEqual([a, c, b]);
  });
});

describe("the notice after deleting", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="toast-area"></div>';
  });
  afterEach(() => hideToast());

  it("offers Rückgängig and runs it once", async () => {
    const undo = vi.fn();
    undoToast("Notiz gelöscht.", undo);
    const btn = document.querySelector<HTMLButtonElement>("[data-toast=action]")!;
    expect(btn.textContent).toBe("Rückgängig");
    btn.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(undo).toHaveBeenCalledOnce();
    expect(document.querySelector("[data-toast=action]")).toBeNull();
  });

  it("shows a failed undo as an error", async () => {
    undoToast("Eintrag gelöscht.", async () => Promise.reject("save_failed"));
    document.querySelector<HTMLButtonElement>("[data-toast=action]")!.click();
    await new Promise((r) => setTimeout(r, 0));
    expect(document.querySelector(".toast-err")?.textContent).toMatch(/Speichern hat nicht geklappt/);
  });
});
