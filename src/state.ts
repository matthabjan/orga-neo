// App state, saving, and the small UI toolkit every screen uses
// (actions, forms, dialogs, toasts).

import type { Backend, Codes } from "./backend";
import { AreaId, OpenData, VaultData, emptyOpen, putBack, startOfDay, ymd } from "./model";

/** "loadfail": open.json could not be read at start. Nothing is saved while it shows. */
export type SaveState = "saved" | "busy" | "failed";

export type View = "setup" | "missing" | "loadfail" | "home" | "settings" | AreaId;

export const S = {
  backend: null as unknown as Backend,
  dataDir: "",
  /** Version of the running program, read from the app at start. */
  appVersion: "",
  /** The data folder is set by ORGA_NEO_DIR and cannot be changed in the settings. */
  dataDirFixed: false,
  logDir: "",
  data: emptyOpen() as OpenData,
  /** Passwords and document list; null while locked. */
  vault: null as VaultData | null,
  /** The vault was opened with a code: a password change then asks for that code instead of the old password. */
  unlockedWithCode: false,
  /** The vault was set up before 0.4: a password change alone keeps its key (see Backend.vaultChangePassword). */
  legacyCodes: false,
  view: "home" as View,
  search: "",
  calMonth: new Date(new Date().getFullYear(), new Date().getMonth(), 1),
  calSel: ymd(startOfDay(new Date())),
  /** Category ids currently hidden in the calendar. */
  calHidden: new Set<string>(),
  contactSel: "",
  noteSel: "",
  /** Selected document folder, "" for all. */
  docFolder: "",
  setup: { step: 1, firstName: "", sample: false, codes: null as Codes | null },
  saved: true,
  /** What the indicator in the top bar says: "saved", "busy" (a save is under way) or "failed" (all tries failed). */
  saveState: "saved" as SaveState,
  /** A restore is replacing the data on disk: nothing may be saved until the app reloads. */
  restoring: false,
  /** A newer version found on GitHub; `hidden` after "Später" until the next start. */
  update: null as { version: string; hidden: boolean } | null,
};

export const AREAS: Record<AreaId, { label: string; icon: string; c: string; t: string; locked: boolean }> = {
  cal: { label: "Termine", icon: "cal", c: "var(--plum)", t: "var(--plum-t)", locked: false },
  addr: { label: "Kontakte", icon: "person", c: "var(--petrol)", t: "var(--petrol-t)", locked: false },
  notes: { label: "Notizen", icon: "note", c: "var(--mustard)", t: "var(--mustard-t)", locked: false },
  docs: { label: "Dokumente", icon: "doc", c: "var(--blue)", t: "var(--blue-t)", locked: true },
  pw: { label: "Passwörter", icon: "key", c: "var(--green)", t: "var(--green-t)", locked: true },
};

export const esc = (s: unknown) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

// ---------- rendering ----------

let renderFn = () => {};
export const setRender = (fn: () => void) => (renderFn = fn);
export const render = () => renderFn();

export function go(view: View) {
  S.view = view;
  S.search = "";
  render();
  document.getElementById("main")?.focus();
  window.scrollTo(0, 0);
}

// ---------- saving ----------

let openTimer: number | undefined;

export const SAVE_TEXT: Record<SaveState, string> = { saved: "Alles gespeichert", busy: "Wird gespeichert …", failed: "Nicht gespeichert" };

/** Open data and vault are saved separately; the indicator shows the worse of the two. */
const saveStates = { open: "saved" as SaveState, vault: "saved" as SaveState };

function setSaveState(which: keyof typeof saveStates, state: SaveState) {
  saveStates[which] = state;
  const all = Object.values(saveStates);
  state = all.includes("failed") ? "failed" : all.includes("busy") ? "busy" : "saved";
  S.saveState = state;
  S.saved = state === "saved";
  const el = document.getElementById("saved");
  if (el) {
    el.textContent = SAVE_TEXT[state];
    el.classList.toggle("busy", state === "busy");
    el.classList.toggle("failed", state === "failed");
  }
}

/** Pauses before the 2nd, 3rd and 4th try of a failed save of open.json (a synced or scanned file is often free again a moment later). */
export const OPEN_RETRY_MS = [1_000, 3_000, 10_000];

/** Counts saves of open.json; a running retry stops when a newer save has started. */
let openGen = 0;

async function writeOpen(gen: number) {
  for (let attempt = 0; ; attempt++) {
    try {
      // Always the current data: changes made while waiting go out too.
      await S.backend.saveOpen(JSON.stringify(S.data));
      if (gen === openGen) setSaveState("open", "saved");
      return;
    } catch (err) {
      if (gen !== openGen) return;
      if (attempt >= OPEN_RETRY_MS.length) {
        setSaveState("open", "failed");
        S.backend.logError(`Saving open.json failed after ${attempt + 1} tries: ${errorText(err)}`);
        toast("Ihre letzten Änderungen an Terminen, Kontakten oder Notizen konnten nicht gespeichert werden. Sie bleiben erhalten, solange Orga-Neo geöffnet ist. Bitte prüfen Sie, ob der Speicherort erreichbar ist; mit der nächsten Änderung versucht Orga-Neo es erneut.", { error: true });
        return;
      }
      await new Promise((r) => window.setTimeout(r, OPEN_RETRY_MS[attempt]));
      if (gen !== openGen) return;
    }
  }
}

/**
 * True while open data must not be written: it could not be read at start
 * (the empty stand-in would overwrite it), or a restore is replacing it.
 */
export function savesBlocked(): boolean {
  return S.view === "loadfail" || S.restoring;
}

/** Save appointments, contacts, notes and settings (shortly after the last change). */
export function saveOpen() {
  if (savesBlocked()) return;
  setSaveState("open", "busy");
  clearTimeout(openTimer);
  const gen = ++openGen;
  openTimer = window.setTimeout(() => void writeOpen(gen), 250);
}

/** Write a pending save now (before the app closes or restarts for an update). Throws when the write fails. */
export async function flushOpen() {
  if (S.saved || savesBlocked()) return;
  clearTimeout(openTimer);
  const gen = ++openGen;
  try {
    await S.backend.saveOpen(JSON.stringify(S.data));
  } catch (err) {
    if (gen === openGen) setSaveState("open", "failed");
    throw err;
  }
  if (gen === openGen) setSaveState("open", "saved");
}

/**
 * Save passwords and the document list (encrypted).
 *
 * Throws "save_failed" when the write did not happen, so the caller stops
 * instead of reporting success or acting on data that is not on disk (e.g.
 * moving an original file to the recycle bin). The change stays in memory and
 * goes out with the next successful save.
 */
export async function saveVault() {
  if (!S.vault) return;
  setSaveState("vault", "busy");
  try {
    await S.backend.vaultSave(JSON.stringify(S.vault));
  } catch (err) {
    setSaveState("vault", "failed");
    // The reason goes to the log; it never contains what was being saved.
    S.backend.logError(`Saving the vault failed: ${errorText(err)}`);
    throw "save_failed";
  }
  setSaveState("vault", "saved");
}

export function errorText(err: unknown): string {
  const code = typeof err === "string" ? err : err instanceof Error ? err.message : String(err);
  const known: Record<string, string> = {
    wrong_secret: "Das Passwort stimmt nicht.",
    weak_password: "Dieses Passwort ist zu kurz oder zu leicht zu erraten. Bitte wählen Sie mindestens 10 Zeichen, am besten drei oder vier Wörter, die nicht zusammengehören.",
    clipboard_failed: "Kopieren hat nicht geklappt. Bitte markieren und Strg+C drücken.",
    vault_older:
      "Der Tresor ist älter als beim letzten Öffnen auf diesem Computer. Haben Sie eine Sicherung zurückgespielt, ist das in Ordnung. Sonst prüfen Sie bitte, ob Ihre Passwörter und Dokumente vollständig sind.",
    vault_mixed:
      "Ein Teil des Tresors passt nicht zum Rest. Möglicherweise wurde eine Datei durch eine ältere ersetzt. Bitte prüfen Sie, ob Ihre Passwörter und Dokumente vollständig sind.",
    no_data: "In diesem Ordner liegen keine Orga-Neo-Daten.",
    no_backup: "In diesem Ordner liegt keine Orga-Neo-Sicherung. Wählen Sie den Ordner, der beim Sichern angelegt wurde, zum Beispiel „Orga-Neo-Sicherung 2026-05-01“.",
    backup_is_current: "Das ist Ihr aktueller Datenordner und keine Sicherung.",
    save_failed: "Speichern hat nicht geklappt. Ihre Änderung ist noch nicht gesichert. Bitte versuchen Sie es noch einmal.",
    locked: "Bitte zuerst mit dem Master-Passwort öffnen.",
    too_large: "Das Dokument ist größer als 50 MB.",
    corrupt: "Die Datei ist beschädigt und kann nicht gelesen werden.",
    not_initialized: "Orga-Neo ist noch nicht eingerichtet.",
    same_folder: "Das ist bereits der aktuelle Speicherort.",
    inside_current: "Der neue Speicherort darf nicht im bisherigen Ordner liegen.",
    target_has_data: "Im gewählten Ordner liegen bereits Orga-Neo-Daten.",
    backup_inside: "Die Sicherung darf nicht im Datenordner von Orga-Neo liegen. Wählen Sie zum Beispiel einen USB-Stick.",
    open_failed: "Für diesen Dateityp ist kein Programm eingerichtet. Speichern Sie eine Kopie und öffnen Sie diese.",
    unreadable: "Die Vorschau konnte die Datei nicht lesen.",
    dir_fixed: "Der Speicherort ist beim Start von Orga-Neo fest eingestellt worden und kann hier nicht geändert werden.",
    update_offline: "Die Suche nach Updates hat nicht geklappt. Bitte prüfen Sie die Internetverbindung und versuchen Sie es später noch einmal.",
    update_check_failed: "Die Suche nach Updates hat nicht geklappt. Bitte versuchen Sie es später noch einmal.",
    update_restart: "Das Update ist installiert. Bitte schließen Sie das Programm und öffnen Sie es wieder.",
    update_failed: "Das Update konnte nicht installiert werden. Bitte prüfen Sie die Internetverbindung und versuchen Sie es später noch einmal. Ihre Daten sind unverändert.",
  };
  return known[code] ?? code.replace(/^io: /, "");
}

// ---------- actions and forms ----------

export type ActionHandler = (el: HTMLElement, ev: Event) => void | Promise<void>;
export type FormHandler = (values: Record<string, string>, form: HTMLFormElement) => void | Promise<void>;

export const actions: Record<string, ActionHandler> = {};
export const forms: Record<string, FormHandler> = {};

/** Register what happens when an element with `data-act="name"` is clicked. */
export const act = (name: string, fn: ActionHandler) => (actions[name] = fn);
/** Register what happens when `<form data-form="name">` is submitted. */
export const form = (name: string, fn: FormHandler) => (forms[name] = fn);

// ---------- dialogs ----------

const dlg = () => document.getElementById("dlg") as HTMLDialogElement;
let onClose: (() => void) | null = null;

export function openDialog(html: string, opts: { wide?: boolean; onClose?: () => void } = {}) {
  const d = dlg();
  d.innerHTML = html;
  d.classList.toggle("wide", !!opts.wide);
  onClose = opts.onClose ?? null;
  if (!d.open) d.showModal();
}

export function closeDialog() {
  const d = dlg();
  if (d.open) d.close();
}

export function dialogClosed() {
  onClose?.();
  onClose = null;
  dlg().innerHTML = "";
}

/**
 * Ask with several answers, e.g. "Nur diesen Termin" / "Alle Wiederholungen".
 * Resolves the value of the chosen button, or "" when cancelled.
 */
export function choiceDialog(title: string, text: string, choices: { value: string; label: string; danger?: boolean }[]): Promise<string> {
  return new Promise((resolve) => {
    const d = document.getElementById("confirm") as HTMLDialogElement;
    const buttons = choices.map((c) => `<button class="btn ${c.danger ? "danger-solid" : "sec"}" value="${esc(c.value)}">${esc(c.label)}</button>`).join("");
    d.innerHTML = `<div class="db" style="padding-top:1.6rem"><h2 style="margin:0 0 .5rem;font-size:calc(1.4 * var(--t))">${esc(title)}</h2><p style="margin:0;color:var(--ink-2)">${esc(text)}</p></div>
      <div class="df"><button class="btn sec" value="">Abbrechen</button>${buttons}</div>`;
    d.onclick = (e) => {
      const b = (e.target as HTMLElement).closest("button");
      if (b) d.close(b.value);
    };
    d.onclose = () => resolve(d.returnValue);
    d.returnValue = "";
    d.showModal();
  });
}

/** Ask before deleting. Resolves true when the user confirms. */
export function confirmDialog(title: string, text: string, yes = "Löschen"): Promise<boolean> {
  return choiceDialog(title, text, [{ value: "yes", label: yes, danger: true }]).then((v) => v === "yes");
}

export interface ToastOptions {
  /** Stays until the user closes it. */
  error?: boolean;
  /** A button in the notice, e.g. "Rückgängig". Clicking it runs `run` and closes the notice. */
  action?: { label: string; run: () => void };
}

/** How long a plain notice stays: longer texts need longer to read. */
export function toastDuration(msg: string, opts: ToastOptions = {}): number | null {
  if (opts.error) return null;
  const read = Math.min(12_000, Math.max(3_000, msg.length * 80));
  // A notice with a button must leave time to reach it.
  return opts.action ? Math.max(read, 8_000) : read;
}

let toastTimer: number | undefined;
let toastEl: HTMLElement | null = null;

/** The notice belongs inside an open modal dialog: outside it is dimmed and cannot be clicked. */
function toastHost(): HTMLElement {
  const open = document.querySelectorAll<HTMLDialogElement>("dialog[open]");
  return open[open.length - 1] ?? document.getElementById("toast-area")!;
}

export function hideToast() {
  clearTimeout(toastTimer);
  toastEl?.remove();
  toastEl = null;
}

/** A short notice at the bottom of the window. */
export function toast(msg: string, opts: ToastOptions = {}) {
  hideToast();
  const el = document.createElement("div");
  el.className = opts.error ? "toast toast-err" : "toast";
  el.setAttribute("role", opts.error ? "alert" : "status");
  el.innerHTML = `<span>${esc(msg)}</span>${opts.action ? `<button type="button" data-toast="action">${esc(opts.action.label)}</button>` : ""}${opts.error ? '<button type="button" data-toast="close">Schließen</button>' : ""}`;
  el.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLElement>("[data-toast]");
    if (!b) return;
    e.stopPropagation();
    hideToast();
    if (b.dataset.toast === "action") opts.action?.run();
  });
  toastHost().append(el);
  toastEl = el;
  const ms = toastDuration(msg, opts);
  if (ms !== null) toastTimer = window.setTimeout(hideToast, ms);
}

/** A notice after deleting, with a "Rückgängig" button that runs `undo`. */
export function undoToast(msg: string, undo: () => void | Promise<void>) {
  toast(msg, {
    action: {
      label: "Rückgängig",
      run: () => {
        void Promise.resolve()
          .then(undo)
          .catch((e) => toastError(e));
      },
    },
  });
}

/**
 * After deleting `item`, which stood at `at` in an open-data list: the notice
 * with "Rückgängig", which puts it back, runs `reselect`, saves and redraws.
 */
export function offerUndo<T extends { id: string }>(msg: string, list: () => T[], setList: (l: T[]) => void, item: T, at: number, reselect?: () => void) {
  undoToast(msg, () => {
    setList(putBack(list(), item, at));
    reselect?.();
    saveOpen();
    render();
  });
}

/** Show an error until the user closes it. */
export function toastError(err: unknown) {
  toast(errorText(err), { error: true });
}

// A notice follows the dialogs: into one that opens later (e.g. a reminder
// popping up over "Rückgängig"), and back to the page when its dialog
// closes, so an error is not hidden with it.
if (typeof MutationObserver !== "undefined")
  new MutationObserver((changes) => {
    for (const c of changes)
      if (toastEl && c.target instanceof HTMLDialogElement && c.target.open && !c.target.contains(toastEl)) c.target.append(toastEl);
  }).observe(document.documentElement, { attributes: true, attributeFilter: ["open"], subtree: true });
// Capture: before the dialog empties itself.
if (typeof document !== "undefined")
  document.addEventListener(
    "close",
    (e) => {
      if (toastEl && e.target instanceof HTMLDialogElement && e.target.contains(toastEl)) document.getElementById("toast-area")?.append(toastEl);
    },
    true,
  );

export const appName = () => S.data.settings.appName || "Orga-Neo";

/** Apply name, text size and colour scheme to the page. */
export function applySettings() {
  const s = S.data.settings;
  const root = document.documentElement;
  root.dataset.size = s.textSize;
  root.dataset.scheme = s.scheme;
  document.title = appName();
}

/** Let the user pick files and read them as text (for imports). */
export function pickTextFiles(accept: string, multiple = false): Promise<{ name: string; text: string }[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = accept;
    input.multiple = multiple;
    input.onchange = async () => {
      const out = [];
      for (const f of Array.from(input.files ?? [])) out.push({ name: f.name, text: await f.text() });
      resolve(out);
    };
    input.addEventListener("cancel", () => resolve([]));
    input.click();
  });
}
