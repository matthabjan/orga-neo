// The UI talks to storage only through this interface. Inside the installed
// app the Tauri backend is used (real files, real encryption). In a plain
// browser (`npm run dev`) a stand-in keeps everything in localStorage so the
// screens can be worked on without building the desktop app.

export interface Codes {
  recovery: string;
  emergency: string;
}

export interface AddedDoc {
  id: string;
  name: string;
  size: number;
}

/** What adding documents did: the stored files, and the names of files skipped for being over 50 MB. */
export interface AddResult {
  added: AddedDoc[];
  tooLarge: string[];
}

const nothingAdded = (): AddResult => ({ added: [], tooLarge: [] });

/** A folder picked for "Sicherung zurückholen", already checked. */
export interface PickedBackup {
  /** For display only; the path stays in the desktop app. */
  path: string;
  /** When its vault was last written, seconds since 1970. */
  written: number | null;
  docs: number;
}

/** A document file in the data folder that the document list does not know. */
export interface FoundDoc {
  id: string;
  size: number;
  /** File type guessed from the content, e.g. "pdf"; "bin" when unknown. */
  ext: string;
}

/** Largest document, as in the desktop app (MAX_DOC_SIZE). */
export const MAX_DOC_BYTES = 50 * 1024 * 1024;

export interface Status {
  initialized: boolean;
  unlocked: boolean;
  dataDir: string;
  /** Set by ORGA_NEO_DIR; the settings cannot change it. */
  dataDirFixed: boolean;
  /** The chosen data folder is not reachable (e.g. USB stick unplugged). */
  dataDirMissing: boolean;
  /** Folder with the log file ("" in the browser). */
  logDir: string;
  /** The vault was set up before 0.4: a password change alone keeps its key, so new codes are suggested with it. */
  legacyCodes: boolean;
}

/** Said after unlocking when the vault looks older than last time on this computer, or its parts do not belong together. */
export type VaultWarning = "vault_older" | "vault_mixed";

/** A folder picked as new data folder. `path` is for display only. */
export interface PickedDir {
  path: string;
  hasData: boolean;
}

/** Called while an update downloads: percent 0–100, or null while the size is unknown. */
export type UpdateProgress = (percent: number | null, phase: "download" | "install") => void;

export interface Backend {
  kind: "tauri" | "browser";
  status(): Promise<Status>;
  loadOpen(): Promise<string>;
  saveOpen(json: string): Promise<void>;
  /** After loadOpen() gave something unreadable: put the newest usable daily copy back. The unreadable file is kept in "backups". Resolves false when there is no usable copy. */
  restoreOpen(): Promise<boolean>;
  /** After loadOpen() gave something unreadable: move that file to "backups" and start without appointments, contacts and notes. */
  startEmptyOpen(): Promise<void>;
  vaultCreate(password: string): Promise<Codes>;
  /** Resolves a warning when the vault looks older than last time, else null. */
  vaultUnlock(password: string): Promise<VaultWarning | null>;
  vaultUnlockCode(code: string): Promise<VaultWarning | null>;
  vaultLock(): Promise<void>;
  /** Report input while the vault is open; `minutes` is the auto-lock setting. The desktop app locks by itself if these stop. */
  vaultTouch(minutes: number): void;
  /** Called when the desktop app locked the vault by itself after a long pause. */
  onVaultLocked(handler: () => void): void;
  vaultLoad(): Promise<string>;
  vaultSave(json: string): Promise<void>;
  /** `current` is the present master password or a code. Resolves whether the vault key was replaced too (false for vaults from before 0.4). */
  vaultChangePassword(current: string, password: string): Promise<boolean>;
  /** New codes and a new vault key; needs the current master password. */
  vaultNewCodes(password: string): Promise<Codes>;
  /** New master password, new codes and a new vault key at once; `current` is the present master password or a code. */
  vaultChangePasswordAndCodes(current: string, password: string): Promise<Codes>;
  /** Copy a password; it is removed from the clipboard after a minute (and kept out of the Windows clipboard history). */
  copySecret(text: string): Promise<void>;
  /** Let the user pick files and store them encrypted. */
  pickAndAddDocs(): Promise<AddResult>;
  /** Store the files last dropped onto the window (desktop app only). */
  addDroppedDocs(): Promise<AddResult>;
  docRead(id: string): Promise<Uint8Array>;
  docDelete(id: string): Promise<void>;
  /** Pick and check a backup folder for a restore. Resolves null on cancel; nothing changes yet. */
  restorePick(): Promise<PickedBackup | null>;
  /** Restore the picked backup. The replaced data is kept in a folder inside the data folder, whose name this resolves. Locks the vault. */
  restoreApply(): Promise<string>;
  /** Document files not in the list (`known`: all listed ids, also those in the Papierkorb) that this vault opens. Never deletes. */
  docsUnlisted(known: string[]): Promise<FoundDoc[]>;
  /** Save a decrypted copy. Resolves false when the user cancels. */
  docExport(id: string, fileName: string): Promise<boolean>;
  /** Move the original files of just-added documents to the recycle bin, each only if its encrypted copy matches. Resolves how many were moved. */
  docTrashOriginals(ids: string[]): Promise<number>;
  /** Open a read-only, decrypted copy in the program the system uses for this file type. Throws "open_failed". */
  docOpen(id: string, fileName: string): Promise<void>;
  /** Copy all data, still encrypted, into a new folder `name` in a folder the user picks. Resolves that folder for display, or null on cancel. */
  backupCreate(name: string): Promise<string | null>;
  /** Write readable copies of all given documents into a folder the user picks. Resolves the number written, or -1 on cancel. */
  docExportAll(items: { id: string; folders: string[]; file: string }[]): Promise<number>;
  saveTextFile(fileName: string, contents: string): Promise<boolean>;
  /** Called with the number of files dropped onto the window. The paths stay in Rust. */
  onFileDrop(handler: (count: number) => void): void;
  /** Runs `handler` when the window is asked to close, before it closes. Closing goes ahead after at most a few seconds, even if `handler` fails. */
  onCloseRequested(handler: () => Promise<void>): void;
  bringToFront(): Promise<void>;
  /** Version of the running program, e.g. "0.2.0". */
  appVersion(): Promise<string>;
  /** Ask GitHub for a newer version. Resolves its version number, or null when up to date or no release exists yet. Throws "update_offline" or "update_check_failed". */
  checkUpdate(): Promise<string | null>;
  /** Download and install the update found by checkUpdate(), then restart. Throws "update_failed", or "update_restart" when only the restart failed. */
  installUpdate(onProgress: UpdateProgress): Promise<void>;
  /** Let the user pick a new data folder. Resolves null on cancel. */
  pickDataDir(): Promise<PickedDir | null>;
  /** Switch to the picked folder: "move" takes the data along, "use" opens the data already there. */
  applyDataDir(mode: "move" | "use"): Promise<void>;
  /** Go back to the standard folder Documents/Orga-Neo. Nothing is moved. */
  resetDataDir(): Promise<void>;
  /** Write an error to the log file. Never pass secrets or personal data. */
  logError(message: string): void;
}

const isTauri = () => "__TAURI_INTERNALS__" in window;

async function tauriBackend(): Promise<Backend> {
  // File dialogs open on the Rust side: no command takes a path from here.
  const { Channel, invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const log = await import("@tauri-apps/plugin-log");
  const logError = (message: string) => {
    console.error(message);
    void log.error(message).catch(() => {});
  };
  return {
    kind: "tauri",
    status: () => invoke("status"),
    loadOpen: () => invoke("load_open"),
    saveOpen: (json) => invoke("save_open", { json }),
    restoreOpen: () => invoke("open_restore_backup"),
    startEmptyOpen: () => invoke("open_start_empty"),
    vaultCreate: (password) => invoke("vault_create", { password }),
    vaultUnlock: (password) => invoke("vault_unlock", { password }),
    vaultUnlockCode: (code) => invoke("vault_unlock_code", { code }),
    vaultLock: () => invoke("vault_lock"),
    vaultTouch(minutes) {
      void invoke("vault_touch", { minutes }).catch(() => {});
    },
    onVaultLocked(handler) {
      void listen("vault-locked", () => handler());
    },
    vaultLoad: () => invoke("vault_load"),
    vaultSave: (json) => invoke("vault_save", { json }),
    vaultChangePassword: (current, password) => invoke("vault_change_password", { current, password }),
    vaultNewCodes: (password) => invoke("vault_new_codes", { password }),
    vaultChangePasswordAndCodes: (current, password) => invoke("vault_change_password_and_codes", { current, password }),
    copySecret: (text) => invoke("clipboard_copy_secret", { text }),
    pickAndAddDocs: () => invoke("doc_pick_and_add"),
    addDroppedDocs: () => invoke("doc_add_dropped"),
    async docRead(id) {
      return new Uint8Array(await invoke<ArrayBuffer>("doc_read", { id }));
    },
    docDelete: (id) => invoke("doc_delete", { id }),
    docsUnlisted: (known) => invoke("docs_unlisted", { known }),
    restorePick: () => invoke("backup_restore_pick"),
    restoreApply: () => invoke("backup_restore_apply"),
    docExport: (id, fileName) => invoke("doc_export", { id, fileName }),
    async docExportAll(items) {
      return (await invoke<number | null>("doc_export_all", { items })) ?? -1;
    },
    docTrashOriginals: (ids) => invoke("doc_trash_originals", { ids }),
    docOpen: (id, fileName) => invoke("doc_open", { id, fileName }),
    backupCreate: (name) => invoke("backup_create", { name }),
    saveTextFile: (fileName, contents) => invoke("save_text_file", { fileName, contents }),
    onFileDrop(handler) {
      void listen<number>("files-dropped", (ev) => handler(ev.payload));
    },
    onCloseRequested(handler) {
      // The window closes when this resolves (needs core:window:allow-destroy).
      // It must never hang or fail: at most 3 s, errors are already reported.
      void getCurrentWindow().onCloseRequested(async () => {
        await Promise.race([handler().catch(() => {}), new Promise((r) => setTimeout(r, 3000))]);
      });
    },
    async bringToFront() {
      const w = getCurrentWindow();
      await w.unminimize();
      await w.show();
      await w.setFocus();
    },
    async appVersion() {
      const { getVersion } = await import("@tauri-apps/api/app");
      return getVersion();
    },
    // Check and install run in Rust, which sorts the errors and logs the details.
    checkUpdate: () => invoke("update_check"),
    async installUpdate(onProgress) {
      let total = 0;
      let done = 0;
      const onEvent = new Channel<{ event: "started"; total: number | null } | { event: "progress"; chunk: number } | { event: "installing" }>();
      onEvent.onmessage = (ev) => {
        if (ev.event === "started") {
          total = ev.total ?? 0;
          onProgress(total ? 0 : null, "download");
        } else if (ev.event === "progress") {
          done += ev.chunk;
          onProgress(total ? Math.min(100, Math.floor((done / total) * 100)) : null, "download");
        } else onProgress(100, "install");
      };
      await invoke("update_install", { onEvent });
      // On Windows the installer has already closed the app at this point.
      try {
        const { relaunch } = await import("@tauri-apps/plugin-process");
        await relaunch();
      } catch (err) {
        logError(`Restart after update failed: ${err}`);
        throw "update_restart";
      }
    },
    pickDataDir: () => invoke("data_dir_pick"),
    applyDataDir: (mode) => invoke("data_dir_apply", { mode }),
    resetDataDir: () => invoke("data_dir_reset"),
    logError,
  };
}

/** Stand-in for development in a browser. NOT encrypted. */
function browserBackend(): Backend {
  const K = "orga-neo-dev:";
  const get = (k: string) => localStorage.getItem(K + k);
  const set = (k: string, v: string) => localStorage.setItem(K + k, v);
  const docs = new Map<string, Uint8Array>();
  let unlocked = false;
  const code = () =>
    Array.from({ length: 4 }, () =>
      Array.from(crypto.getRandomValues(new Uint8Array(5)), (b) => "ABCDEFGHJKMNPQRSTUVWXYZ23456789"[b % 31]).join(""),
    ).join("-");
  const norm = (c: string) => c.replace(/[^a-z0-9]/gi, "").toUpperCase();
  const need = () => {
    if (!unlocked) throw "locked";
  };
  const isCode = (c: string) => {
    const codes = JSON.parse(get("codes") ?? "{}") as Partial<Codes>;
    return norm(c) === norm(codes.recovery ?? "-") || norm(c) === norm(codes.emergency ?? "-");
  };
  /** The present master password or one of the codes, like the desktop app asks for. */
  const checkCurrent = (current: string) => {
    if (current !== get("pw") && !isCode(current)) throw "wrong_secret";
  };
  let clipTimer = 0;
  const desktopOnly = async (): Promise<never> => {
    throw "io: Nur in der installierten App möglich";
  };
  const makeCodes = (): Codes => {
    const c = { recovery: code(), emergency: code() };
    set("codes", JSON.stringify(c));
    return c;
  };
  const download = (name: string, data: BlobPart) => {
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([data]));
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  return {
    kind: "browser",
    status: async () => ({
      initialized: get("pw") !== null,
      unlocked,
      dataDir: "Browser-Vorschau (nicht verschlüsselt)",
      dataDirFixed: true,
      dataDirMissing: false,
      logDir: "",
      legacyCodes: false,
    }),
    loadOpen: async () => get("open") ?? "",
    saveOpen: async (json) => set("open", json),
    // The browser stand-in keeps no daily copies.
    restoreOpen: async () => false,
    async startEmptyOpen() {
      localStorage.removeItem(K + "open");
    },
    async vaultCreate(password) {
      if (password.length < 10) throw "weak_password";
      set("pw", password);
      set("vault", '{"passwords":[],"docs":[]}');
      unlocked = true;
      return makeCodes();
    },
    async vaultUnlock(password) {
      if (get("pw") !== password) throw "wrong_secret";
      unlocked = true;
      return null;
    },
    async vaultUnlockCode(c) {
      if (!isCode(c)) throw "wrong_secret";
      unlocked = true;
      return null;
    },
    async vaultLock() {
      unlocked = false;
    },
    vaultTouch() {},
    onVaultLocked() {},
    async vaultLoad() {
      need();
      return get("vault") ?? "";
    },
    async vaultSave(json) {
      need();
      set("vault", json);
    },
    async vaultChangePassword(current, password) {
      need();
      if (password.length < 10) throw "weak_password";
      checkCurrent(current);
      set("pw", password);
      return true;
    },
    async vaultNewCodes(password) {
      need();
      if (get("pw") !== password) throw "wrong_secret";
      return makeCodes();
    },
    async vaultChangePasswordAndCodes(current, password) {
      need();
      if (password.length < 10) throw "weak_password";
      checkCurrent(current);
      set("pw", password);
      return makeCodes();
    },
    async copySecret(text) {
      await navigator.clipboard.writeText(text);
      clearTimeout(clipTimer);
      clipTimer = window.setTimeout(() => void navigator.clipboard.writeText("").catch(() => {}), 60_000);
    },
    pickAndAddDocs() {
      need();
      return new Promise((resolve) => {
        const input = document.createElement("input");
        input.type = "file";
        input.multiple = true;
        input.onchange = async () => {
          const out = nothingAdded();
          for (const f of Array.from(input.files ?? [])) {
            if (f.size > MAX_DOC_BYTES) {
              out.tooLarge.push(f.name);
              continue;
            }
            const id = Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, "0")).join("");
            docs.set(id, new Uint8Array(await f.arrayBuffer()));
            out.added.push({ id, name: f.name, size: f.size });
          }
          resolve(out);
        };
        input.oncancel = () => resolve(nothingAdded());
        input.click();
      });
    },
    addDroppedDocs: async () => nothingAdded(),
    async docRead(id) {
      need();
      const d = docs.get(id);
      if (!d) throw "io: Dokument nur in dieser Browser-Sitzung verfügbar";
      return d;
    },
    restorePick: desktopOnly,
    restoreApply: desktopOnly,
    async docsUnlisted(known) {
      need();
      const listed = new Set(known);
      return [...docs].filter(([id]) => !listed.has(id)).map(([id, bytes]) => ({ id, size: bytes.length, ext: "bin" }));
    },
    async docDelete(id) {
      docs.delete(id);
    },
    async docExport(id, fileName) {
      const d = docs.get(id);
      if (!d) throw "io: Dokument nur in dieser Browser-Sitzung verfügbar";
      download(fileName, d as BlobPart);
      return true;
    },
    docExportAll: desktopOnly,
    // The browser never sees where a file came from.
    docTrashOriginals: async () => 0,
    async docOpen(id, fileName) {
      const d = docs.get(id);
      if (!d) throw "io: Dokument nur in dieser Browser-Sitzung verfügbar";
      download(fileName, d as BlobPart);
    },
    backupCreate: desktopOnly,
    async saveTextFile(fileName, contents) {
      download(fileName, contents);
      return true;
    },
    onFileDrop() {},
    onCloseRequested(handler) {
      // localStorage writes at once, before the page goes.
      window.addEventListener("pagehide", () => void handler().catch(() => {}));
    },
    async bringToFront() {
      window.focus();
    },
    // No updates in the browser preview.
    appVersion: async () => "Vorschau im Browser",
    checkUpdate: async () => null,
    async installUpdate() {
      throw "update_failed";
    },
    pickDataDir: desktopOnly,
    applyDataDir: desktopOnly,
    async resetDataDir() {},
    logError: (message) => console.error(message),
  };
}

export async function createBackend(): Promise<Backend> {
  return isTauri() ? tauriBackend() : browserBackend();
}
