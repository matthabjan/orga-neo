# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project

Orga-Neo is an early-prototype desktop organizer for seniors (appointments, contacts, notes, encrypted documents and passwords). Tauri 2 app: a framework-free TypeScript UI in `src/` and a Rust storage/crypto layer in `src-tauri/`. **All user-facing text is German**, and the audience is elderly users: large type, plain wording, one way back to the start page. Keep new UI text in the same calm, formal ("Sie") German.

## Commands

```sh
npm install
npm run dev                 # UI only, browser at localhost:1420 (localStorage stand-in, NOT encrypted)
npm run tauri dev           # real desktop app
npm run build               # tsc --noEmit (strict, noUnused*) + vite build — this is the type check
npm test                    # vitest: src/io.test.ts (import/export + calendar logic), src/office.test.ts (xlsx/csv preview, happy-dom)
npx vitest run -t "iCalendar"            # single test/describe by name
cd src-tauri && cargo test -p orga-core  # storage + encryption tests
cd src-tauri && cargo test -p orga-core <name>   # single Rust test
cd src-tauri && cargo test -p orga-neo update    # update error classification (needs libwebkit2gtk-4.1-dev)
```

There is no linter configured. CI (`.github/workflows/build.yml`) runs `npm test`, `npm run build`, and `cargo test -p orga-core` on Ubuntu. Pushes to `main` or `develop` and PRs then build an unsigned NSIS installer with `createUpdaterArtifacts` switched off (no signing key there); a `v*` tag instead runs the `release` job, which signs the update with the `TAURI_SIGNING_PRIVATE_KEY*` secrets (stored in the `release` environment, which waits for the owner's approval) and publishes a GitHub release with `latest.json` via `tauri-action`. The version lives in `package.json` and `src-tauri/Cargo.toml`; `tauri.conf.json` points at `../package.json` (`npm run release -- vX.Y.Z` checks all of this). Changes touching only `README.md`/`CLAUDE.md`/`LICENSE` skip CI, a newer push cancels the older run on the same ref, and test installers build without LTO (`CARGO_PROFILE_RELEASE_*` env) while releases keep the `Cargo.toml` profile. Actions are pinned to commit SHAs (Dependabot updates them monthly) and `npm ci` runs with `--ignore-scripts`, so nothing unpinned runs next to the signing key. Set `ORGA_NEO_DIR` to point the desktop app at a throwaway data folder instead of `Documents/Orga-Neo`.

Releasing: a release created with GitHub's **Draft a new release** form (new tag `vX.Y.Z`, target `main`, *not* a pre-release, published rather than saved as draft) also starts the tag workflow; `tauri-action` then uploads to that existing release, and the notes are GitHub's generated list instead of the tag message. Pre-releases are invisible to the updater (`releases/latest/…`). Cloud Claude Code sessions cannot push tags (the git proxy drops the connection), so from there the release has to be started by the user.

Dependabot: the `glib` < 0.20 alert (`VariantStrIter` unsoundness) cannot be fixed here — `glib` 0.18 comes only through the Linux GTK/WebKit stack of Tauri 2 (`cargo tree -i glib --target x86_64-pc-windows-msvc` is empty), so the shipped Windows build does not contain it. It goes away when Tauri moves off the gtk-rs 0.18 bindings.

## Architecture

### Layering: UI → `Backend` → Tauri bridge → `orga-core`

- `src/backend.ts` defines the `Backend` interface — the **only** way the UI touches storage. It has two implementations: `tauriBackend` (calls `invoke`) and `browserBackend` (localStorage, unencrypted, for screen work only). Selected at runtime by checking `__TAURI_INTERNALS__`.
- `src-tauri/src/lib.rs` is a thin bridge: each `#[tauri::command]` wraps a `Store` method held in a `Mutex`. Slow commands (Argon2, file I/O) are `#[tauri::command(async)]`.
- `src-tauri/core/` (`orga-core`) is plain Rust with no Tauri dependency: the data folder layout, key slots, XChaCha20-Poly1305 sealing, daily backups, moving the data folder (`move_to`). All crypto tests live here. Key slots carry their own Argon2 settings (old files fall back to the file-wide `kdf`; settings below `MIN_KDF` or above `MAX_KDF` are refused, except with `Store::with_kdf`), and password/code changes rewrite the slots in `backups/vault-*.json` too. The password slot wraps the vault key; both code slots wrap one *code secret*, an X25519 key, and `code_lock` holds the vault key sealed to its public half (plus that public key sealed with the vault key, so it cannot be swapped). So every password change, new codes and "password + new codes" replace the vault key and re-encrypt `docs/*.enc` and the backups; until that finishes, `vault.json` carries `prev` (the old key sealed with the new one), `read_doc` falls back to it, and the next unlock completes the change. **Backwards compatibility:** vaults from before 0.4 have no `code_lock` (their code slots hold the vault key itself) and must keep opening — `core/fixtures/vault-0.3/` is a real 0.3 data folder the tests open. For them a plain password change keeps the key (`change_password` returns false, `Status.legacyCodes` makes the UI pre-tick new codes); new codes switch them to the code lock. New `VaultFile` fields must be `Option` with `#[serde(default)]`. Changing password or codes requires the current password or a code (`check_current`), also in Rust. Each write seals a `stamp` (vault id, write counter, data hash); the bridge keeps the last counter per data folder in `settings.json` (`seen`) and `vault_unlock*` resolve `vault_older` / `vault_mixed` warnings. `check_password` refuses short, common and trivial master passwords when one is *set* (never on unlock).
- The data folder comes from `ORGA_NEO_DIR`, else `settings.json` in the app config dir (chosen in Einstellungen), else `Documents/Orga-Neo`. A chosen folder that is missing at start shows `views/datadir.ts`'s "missing" screen, never the setup.
- Locking: the UI's idle timer locks first; it reports input via `vault_touch` (with the auto-lock minutes) and Rust's `watch_idle` thread locks a minute later if those stop, emitting `vault-locked`. `lock_all` (lock, exit) also clears `Originals`, the opened copies and a copied password. Passwords are copied via `clipboard_copy_secret` (arboard, excluded from the Windows clipboard history and cloud sync) and cleared after 60 s only if still in the clipboard. Secret command arguments are wrapped in `Zeroizing`.
- `tauri-plugin-single-instance` (registered first) keeps one copy running; `tauri-plugin-log` writes `Orga-Neo.log` to the app log dir. `Backend.logError()` sends UI errors there — never log secrets, names or contents.

**No command takes a file path from the webview.** File dialogs open in Rust (`tauri_plugin_dialog::DialogExt`), dropped files are kept in Rust (`Dropped`) and fetched with `doc_add_dropped`, and a picked data folder waits in `DataDirs.pending` until `data_dir_apply`. The source paths of the last added documents stay in `Originals`, so `doc_trash_originals` takes only ids (and moves an original to the recycle bin only if the encrypted copy reads back identical). Keep it that way: the webview has no `dialog:` permission.

**Documents outside the vault.** `doc_open` writes a read-only decrypted copy to `app_local_data_dir()/Geoeffnet/<random>/` (never the data folder: OneDrive may sync it) and opens it with the `open` crate; `remove_opened` overwrites those files with zeros and empties that folder on `vault_lock`, at start and on `RunEvent::Exit`. `backup_create` copies the whole data folder, still encrypted, via `Store::backup_to`; such copies keep the key slots of their day (unlike `backups/`, which password/code changes rewrite).

**Adding a storage operation touches four places:** the `Store` method in `core/src/lib.rs`, a command in `src-tauri/src/lib.rs` *and* its entry in `generate_handler![...]`, the `Backend` interface plus *both* implementations in `backend.ts`. New Tauri window APIs may also need a permission in `src-tauri/capabilities/default.json`; the CSP is in `tauri.conf.json`.

**Errors cross the boundary as string codes.** `orga_core::Error`'s `Display` strings (`wrong_secret`, `locked`, `weak_password`, `corrupt`, `io: …`) and bridge codes like `too_large` are mapped to German messages in `errorText()` in `src/state.ts`. The browser stand-in throws the same codes. Add a mapping there when introducing a new code.

### Two data blobs

- `open.json` (`OpenData` in `model.ts`): appointments, contacts, notes, settings — unencrypted so reminders work while the vault is locked. Saved debounced via `saveOpen()`.
- vault (`VaultData`): passwords, document metadata and folders — only in memory as `S.vault` while unlocked (`null` when locked). Saved via `saveVault()`. Document bytes are stored separately as `docs/<id>.enc`.

The Rust side treats both as opaque JSON strings; schema lives entirely in TypeScript. `normalizeOpen` / `normalizeVault` in `model.ts` fill defaults when loading, so add new fields there to keep old data files loading. Deleting a document only sets `DocMeta.deleted` (Papierkorb); `purgeExpired()` in `views/docs.ts` deletes the `.enc` files after `TRASH_DAYS` on unlock, so use `liveDocs()`/`exportItems()` rather than `S.vault.docs` when listing. Areas with `locked: true` in `AREAS` (`docs`, `pw`) show the unlock gate when `S.vault` is null; the vault auto-locks after `settings.autoLock` minutes idle and is always relocked on app start.

### UI pattern (no framework)

- Global mutable state is the `S` object in `src/state.ts`. Each view in `src/views/` exports a function returning an HTML string; `main.ts` re-renders the whole `#root` via `innerHTML` on `render()`. Always escape interpolated user data with `esc()`.
- Interaction is event delegation: elements carry `data-act="name"` / `<form data-form="name">`, and views register handlers at module load with `act(name, fn)` / `form(name, fn)`. Handlers mutate `S`, call `saveOpen()`/`saveVault()`, then `render()`. Rejected promises from handlers become toasts automatically.
- Text-entry fields that must not lose focus (note editor, settings inputs, search `#q`) are handled in `main.ts`'s `input`/`change` listeners and update the model/DOM without a full re-render — follow that path for new live-editing inputs.
- Dialogs: `openDialog(html)` into the shared `<dialog id="dlg">`; `confirmDialog()` for destructive actions.
- Two scales in `base.css`: `rem` sizes the layout (spacing, buttons, columns) and `var(--t)` sizes text (`font-size: calc(1.2 * var(--t))`, small text floored with `max(12.5px, …)`). The "Schriftgröße" setting (`data-size` s / m / l, "Kompakt" / "Normal" / "Groß", on `<html>`) sets both the root font (12.5 / 13.5 / 14.5 px) and `--fs`, so text grows faster than the layout. Change those values rather than individual sizes, and use `var(--t)` for new font sizes. Pages are centred at about 100rem via `--side`, and the calendar month fills the window height (`.day` min-height).
- Password fields: one way to reveal, the labelled "Zeigen" button (`data-act="toggle-secret"`, `data-for` lists the field and its repetition). Edge/WebView2's own eye is hidden in `styles.css`; new password fields should use `.pw-wrap` + that button.
- README screenshots live in `docs/screenshots/` (2× PNGs at 1280×800, 256 colours). Take them from `npm run dev` after a setup with "Mit Beispieldaten starten", never with real data.
- Document previews: PDF/images/txt via a `blob:` URL; `.docx` (docx-preview) and `.xlsx`/`.csv` (own reader in `office.ts` on JSZip — SheetJS from npm has open CVEs and its CDN is blocked in cloud sessions) are `import()`ed on demand. docx-preview runs with `renderAltChunks: false` and links are stripped, so nothing can navigate the webview.
- Updates: `views/update.ts` (banner under the top bar, "Programm" card) goes through `checkUpdate`/`installUpdate` on `Backend`; the browser stand-in is a no-op. The check ~10 s after start is skipped when `settings.autoUpdate` is off (checkbox in the "Programm" card; `PRIVACY.md` promises it); the button always works. Check and install are our own commands (`update_check`, `update_install` in `src-tauri/src/update.rs`, wrapping `tauri-plugin-updater`'s Rust API), so the CSP stays closed to the network and the webview has no `updater:` permission. `update.rs` sorts check errors: `ReleaseNotFound` (the plugin's result for any non-2xx answer, e.g. the 404 while no release exists) counts as "no update", connection failures and timeouts become `update_offline`, everything else `update_check_failed` with details in the log. Its tests use only a local socket, but the `orga-neo` crate needs the WebKitGTK dev packages to build, so CI does not run them (`cd src-tauri && cargo test -p orga-neo update`).

### Domain logic

`model.ts` holds types and the date logic: `occurrences()` expands repeating events (`weekly`/`monthly`/`yearly`) and contacts' birthdays (synthetic `bday` category) into a date range; `dueReminders()` drives `views/reminders.ts`. Dates are stored as local `YYYY-MM-DD` strings (`ymd`/`parseYmd`), not ISO timestamps. `io.ts` handles `.ics`, `.vcf`, password `.csv` (Edge/Chrome/Bitwarden/KeePass) and text import/export; it's covered by `io.test.ts` with round-trip tests.

### Notes

- `Cargo.toml` optimises dependencies in dev profile because unoptimised Argon2 takes many seconds; `Store::with_kdf` lets tests use cheap KDF params.
- The encryption has tests but no independent security review — treat changes to `orga-core` with care and keep the tests passing.
