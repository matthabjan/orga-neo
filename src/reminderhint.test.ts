// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { emptyOpen } from "./model";
import { S, actions } from "./state";
import "./views/cal";

describe("the appointment form", () => {
  it("says plainly that reminders need Orga-Neo to be open", () => {
    document.body.innerHTML = '<dialog id="dlg"></dialog><div id="toast-area"></div>';
    HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
      this.setAttribute("open", "");
    };
    S.data = emptyOpen();
    S.calSel = "2026-11-28";
    actions["new-event"](document.createElement("button"), new Event("click"));
    const hint = document.getElementById("f-e-hint")!;
    expect(hint.textContent).toBe("Erinnerungen erscheinen nur, solange Orga-Neo geöffnet ist.");
    expect(document.getElementById("f-e")!.getAttribute("aria-describedby")).toBe("f-e-hint");
  });
});
