// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { autofocusTag, markFocus, restoreFocus } from "./focus";

function page(html: string): HTMLElement {
  document.body.innerHTML = `<div id="root">${html}</div>`;
  return document.getElementById("root")!;
}
const list = (ids: string[]) => ids.map((id) => `<button data-act="open-contact" data-id="${id}">${id}</button>`).join("");

describe("focus across a redraw", () => {
  it("returns to the same button", () => {
    const root = page(`<button data-act="cal-prev">‹</button><button data-act="cal-next">›</button>`);
    root.querySelector<HTMLElement>("[data-act=cal-next]")!.focus();
    const mark = markFocus(root);
    root.innerHTML = `<button data-act="cal-prev">‹</button><button data-act="cal-next">›</button>`;
    expect(restoreFocus(root, mark)).toBe(true);
    expect(document.activeElement?.getAttribute("data-act")).toBe("cal-next");
  });

  it("tells apart buttons that differ only by their item", () => {
    const root = page(list(["a", "b", "c"]));
    root.querySelector<HTMLElement>("[data-id=b]")!.focus();
    const mark = markFocus(root);
    root.innerHTML = list(["c", "b", "a"]);
    restoreFocus(root, mark);
    expect((document.activeElement as HTMLElement).dataset.id).toBe("b");
  });

  it("moves to the item that took the place of a deleted one", () => {
    const root = page(list(["a", "b", "c"]));
    root.querySelector<HTMLElement>("[data-id=b]")!.focus();
    const mark = markFocus(root);
    root.innerHTML = list(["a", "c"]);
    restoreFocus(root, mark);
    expect((document.activeElement as HTMLElement).dataset.id).toBe("c");
    // the last one deleted: the one before it
    root.querySelector<HTMLElement>("[data-id=c]")!.focus();
    const last = markFocus(root);
    root.innerHTML = list(["a"]);
    restoreFocus(root, last);
    expect((document.activeElement as HTMLElement).dataset.id).toBe("a");
  });

  it("finds fields by their id, and quotes odd values safely", () => {
    const root = page(`<input id="q">`);
    root.querySelector<HTMLElement>("#q")!.focus();
    const mark = markFocus(root);
    root.innerHTML = `<input id="q">`;
    expect(restoreFocus(root, mark)).toBe(true);
    const odd = page(`<button data-act="x" data-day='2026-"1"]'>x</button>`);
    odd.querySelector<HTMLElement>("button")!.focus();
    expect(() => restoreFocus(odd, markFocus(odd))).not.toThrow();
  });

  it("does nothing when focus was not in the page or nothing fits", () => {
    const root = page(`<button>no act</button>`);
    expect(markFocus(root)).toBeNull();
    root.querySelector<HTMLElement>("button")!.focus();
    expect(markFocus(root)).toBeNull();
    expect(restoreFocus(root, { exact: "[data-act=gone]", kind: "[data-act=gone]", index: 0 })).toBe(false);
  });

  it("notices a newly shown field to type in", () => {
    const root = page(`<input id="mp" type="password" autofocus>`);
    const before = autofocusTag(root);
    root.innerHTML = `<input id="mp" type="text" autofocus>`;
    expect(autofocusTag(root)).not.toBe(before);
    root.innerHTML = `<input id="mp" type="text" autofocus>`;
    expect(autofocusTag(root)).toBe(autofocusTag(root));
  });
});

describe("buttons of one kind", () => {
  it("are told apart by any data attribute, e.g. the direction of the month arrows", () => {
    const arrows = `<button data-act="cal-move" data-by="-1">‹</button><button data-act="cal-move" data-by="1">›</button>`;
    const root = page(arrows);
    root.querySelector<HTMLElement>("[data-by='1']")!.focus();
    const mark = markFocus(root);
    root.innerHTML = arrows;
    restoreFocus(root, mark);
    expect((document.activeElement as HTMLElement).dataset.by).toBe("1");
  });
});
