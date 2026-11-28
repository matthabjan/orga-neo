// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { hideToast, toast, toastDuration, toastError } from "./state";

beforeEach(() => {
  document.body.innerHTML = '<div id="toast-area"></div><dialog id="dlg"></dialog>';
  vi.useFakeTimers();
});
afterEach(() => {
  hideToast();
  vi.useRealTimers();
});

const area = () => document.getElementById("toast-area")!;

describe("notices", () => {
  it("stay longer the longer they are, between 3 and 12 seconds", () => {
    expect(toastDuration("Gespeichert.")).toBe(3_000);
    expect(toastDuration("x".repeat(100))).toBe(8_000);
    expect(toastDuration("x".repeat(1000))).toBe(12_000);
    expect(toastDuration("Kurz.", { action: { label: "Rückgängig", run: () => {} } })).toBe(8_000);
  });

  it("disappear on their own", () => {
    toast("Passwort gespeichert.");
    expect(area().textContent).toContain("Passwort gespeichert.");
    vi.advanceTimersByTime(3_100);
    expect(area().textContent).toBe("");
  });

  it("replace the previous notice", () => {
    toast("Eins");
    toast("Zwei");
    expect(area().querySelectorAll(".toast")).toHaveLength(1);
    expect(area().textContent).toContain("Zwei");
  });

  it("run their action once and close", () => {
    const run = vi.fn();
    toast("Eintrag gelöscht.", { action: { label: "Rückgängig", run } });
    area().querySelector<HTMLButtonElement>("[data-toast=action]")!.click();
    expect(run).toHaveBeenCalledOnce();
    expect(area().textContent).toBe("");
  });

  it("escape the text", () => {
    toast("<b>x</b>");
    expect(area().querySelector("b")).toBeNull();
  });
});

describe("errors", () => {
  it("stay until the user closes them", () => {
    toastError("save_failed");
    vi.advanceTimersByTime(60_000);
    const el = area().querySelector(".toast-err")!;
    expect(el.textContent).toMatch(/Speichern hat nicht geklappt/);
    expect(el.getAttribute("role")).toBe("alert");
    el.querySelector<HTMLButtonElement>("[data-toast=close]")!.click();
    expect(area().textContent).toBe("");
  });

  it("appear inside an open dialog, where they can be reached, and move out when it closes", () => {
    const d = document.getElementById("dlg") as HTMLDialogElement;
    d.setAttribute("open", "");
    toastError("save_failed");
    expect(d.querySelector(".toast-err")).not.toBeNull();
    d.removeAttribute("open");
    d.dispatchEvent(new Event("close"));
    expect(area().querySelector(".toast-err")).not.toBeNull();
  });
});

describe("a dialog that opens after the notice", () => {
  it("takes the notice along, so its button can still be clicked", async () => {
    toast("Notiz gelöscht.", { action: { label: "Rückgängig", run: () => {} } });
    const d = document.getElementById("dlg") as HTMLDialogElement;
    d.setAttribute("open", "");
    await Promise.resolve(); // observers run after the change
    expect(d.querySelector("[data-toast=action]")).not.toBeNull();
  });
});
