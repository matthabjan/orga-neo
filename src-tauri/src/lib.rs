//! Thin bridge between the web UI and `orga-core`.
//! Everything the user sees lives in TypeScript; this file only exposes
//! file access and encryption as commands.
//!
//! No command accepts a file path from the web UI. Paths come only from file
//! dialogs opened here in Rust, or from files the user dropped onto the window,
//! so a script in the webview cannot read or write arbitrary files.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use orga_core::{Codes, Store};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{ipc::Response, AppHandle, Emitter, Manager, State, Window};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};
use zeroize::Zeroizing;

/// Largest document the app accepts (bytes).
const MAX_DOC_SIZE: u64 = 50 * 1024 * 1024;

#[cfg(desktop)]
mod update;

// Commands marked `async` run on a worker thread, so slow steps (key
// derivation, large files) do not freeze the window.
struct AppState(Mutex<Store>);

/// Files dropped onto the window, waiting for the UI to ask for them.
struct Dropped(Mutex<Vec<PathBuf>>);

/// Where the files of the last `add_docs` came from, by document id, so the
/// UI can offer to move the originals to the recycle bin without ever
/// handling a path.
struct Originals(Mutex<HashMap<String, PathBuf>>);

/// When the UI last reported input, and after how many idle minutes the
/// vault closes. The UI locks the vault itself; this is the backstop in case
/// the window stops running its timers.
struct Idle {
    last: Mutex<SystemTime>,
    minutes: AtomicU64,
}

/// Extra time before the backstop locks, so the UI's own lock comes first.
const IDLE_GRACE: Duration = Duration::from_secs(60);

/// A password copied with `clipboard_copy_secret`. Only its hash is kept, to
/// clear the clipboard later only if the password is still in it.
#[derive(Default)]
struct SecretClip(Mutex<ClipState>);

#[derive(Default)]
struct ClipState {
    hash: Option<[u8; 32]>,
    /// Counts copies, so an earlier timer leaves a newer copy alone.
    round: u64,
    /// Kept open: on Linux the clipboard content lives as long as this does.
    board: Option<arboard::Clipboard>,
}

/// How long a copied password stays in the clipboard.
const CLIP_TIME: Duration = Duration::from_secs(60);

/// Where the data folder came from.
#[derive(Clone, Copy, PartialEq)]
enum DirSource {
    /// ORGA_NEO_DIR is set; the setting cannot change it.
    Env,
    /// Picked in the settings and remembered in the app's config file.
    Chosen,
    Default,
}

impl DirSource {
    /// For the log: where the folder came from, without naming it.
    fn label(self) -> &'static str {
        match self {
            DirSource::Env => "set by ORGA_NEO_DIR",
            DirSource::Chosen => "chosen in the settings",
            DirSource::Default => "standard",
        }
    }
}

/// A folder as the log may show it: the home folder (with the user name) as `~`.
fn log_path(app: &AppHandle, path: &std::path::Path) -> String {
    orga_core::path_for_log(path, app.path().home_dir().ok().as_deref())
}

struct DataDirs {
    source: Mutex<DirSource>,
    /// Backup folder picked for a restore, waiting for `backup_restore_apply`.
    restore: Mutex<Option<PathBuf>>,
    /// Folder picked in the settings, waiting for `data_dir_apply`.
    pending: Mutex<Option<PathBuf>>,
}

/// Small file in the app's config folder (not in the data folder) that
/// remembers a data folder chosen in the settings.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AppConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_dir: Option<PathBuf>,
    /// The vault write counter last seen on this computer, by data folder,
    /// to notice a vault replaced by an older copy.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    seen: BTreeMap<String, Seen>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Seen {
    vault: String,
    generation: u64,
}

type CmdResult<T> = Result<T, String>;

fn e(err: orga_core::Error) -> String {
    err.to_string()
}

fn io(err: std::io::Error) -> String {
    format!("io: {err}")
}

/// A file dialog in front of the app window.
fn dialog(window: &Window, title: &str) -> FileDialogBuilder<tauri::Wry> {
    window.dialog().file().set_parent(window).set_title(title)
}

/// Fail before showing a dialog, rather than after the user picked something.
fn need_unlocked(state: &State<AppState>) -> CmdResult<()> {
    if state.0.lock().unwrap().is_unlocked() { Ok(()) } else { Err("locked".into()) }
}

fn extension(name: &str) -> Option<&str> {
    name.rsplit_once('.').map(|(_, x)| x).filter(|x| !x.is_empty())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    initialized: bool,
    unlocked: bool,
    data_dir: String,
    /// Set by ORGA_NEO_DIR, so the setting cannot change it.
    data_dir_fixed: bool,
    /// The chosen folder is not reachable (e.g. a USB stick is not plugged in).
    data_dir_missing: bool,
    log_dir: String,
    /// The vault was set up before the code lock: a password change alone
    /// keeps its key, so the UI suggests new codes along with it.
    legacy_codes: bool,
}

#[derive(Serialize)]
struct AddedDoc {
    id: String,
    name: String,
    size: u64,
}

/// The answer of the commands that add documents.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AddResult {
    added: Vec<AddedDoc>,
    /// Names of files skipped for being larger than MAX_DOC_SIZE.
    too_large: Vec<String>,
}

#[tauri::command]
fn status(app: AppHandle, state: State<AppState>, dirs: State<DataDirs>) -> Status {
    let s = state.0.lock().unwrap();
    let source = *dirs.source.lock().unwrap();
    Status {
        initialized: s.is_initialized(),
        unlocked: s.is_unlocked(),
        data_dir: s.dir().display().to_string(),
        data_dir_fixed: source == DirSource::Env,
        data_dir_missing: source == DirSource::Chosen && !s.dir().is_dir(),
        log_dir: app.path().app_log_dir().map(|d| d.display().to_string()).unwrap_or_default(),
        legacy_codes: s.is_initialized() && s.has_legacy_codes(),
    }
}

#[tauri::command]
fn load_open(state: State<AppState>) -> CmdResult<String> {
    state.0.lock().unwrap().read_open().map_err(e)
}

#[tauri::command]
fn save_open(state: State<AppState>, json: String) -> CmdResult<()> {
    state.0.lock().unwrap().write_open(&json).map_err(e)
}

/// Put the newest usable daily copy of open.json back, when the UI could not
/// read the current one. The unreadable file stays in backups/. Resolves
/// false when there is no usable copy; then nothing is changed.
#[tauri::command]
fn open_restore_backup(state: State<AppState>) -> CmdResult<bool> {
    let restored = state.0.lock().unwrap().restore_open().map_err(e)?;
    log::warn!("open.json was unreadable: {}", if restored { "restored from a daily copy" } else { "no usable daily copy" });
    Ok(restored)
}

/// Start without open data: the unreadable open.json is moved to backups/,
/// not deleted.
#[tauri::command]
fn open_start_empty(state: State<AppState>) -> CmdResult<()> {
    state.0.lock().unwrap().set_open_aside().map_err(e)?;
    log::warn!("open.json was unreadable: set aside, starting without open data");
    Ok(())
}

// Secrets from the UI are wrapped in `Zeroizing` at once, so their memory is
// wiped when the command ends.

#[tauri::command(async)]
fn vault_create(state: State<AppState>, idle: State<Idle>, password: String) -> CmdResult<Codes> {
    let password = Zeroizing::new(password);
    let codes = state.0.lock().unwrap().create_vault(&password).map_err(e)?;
    touch(&idle, None);
    Ok(codes)
}

/// Open the vault. Resolves a warning code when the vault looks older than
/// last time (`vault_older`) or its parts do not belong together (`vault_mixed`).
#[tauri::command(async)]
fn vault_unlock(app: AppHandle, state: State<AppState>, idle: State<Idle>, password: String) -> CmdResult<Option<String>> {
    let password = Zeroizing::new(password);
    let mut store = state.0.lock().unwrap();
    store.unlock(&password).map_err(e)?;
    touch(&idle, None);
    Ok(check_stamp(&app, &store))
}

/// Like `vault_unlock`, with the recovery or the emergency code.
#[tauri::command(async)]
fn vault_unlock_code(app: AppHandle, state: State<AppState>, idle: State<Idle>, code: String) -> CmdResult<Option<String>> {
    let code = Zeroizing::new(code);
    let mut store = state.0.lock().unwrap();
    store.unlock_with_code(&code).map_err(e)?;
    touch(&idle, None);
    Ok(check_stamp(&app, &store))
}

#[tauri::command]
fn vault_lock(app: AppHandle) {
    lock_all(&app);
}

/// Close the vault and clear everything readable it left behind: the paths
/// of just-added originals, opened copies and a copied password.
fn lock_all(app: &AppHandle) {
    {
        let state = app.state::<AppState>();
        let mut store = state.0.lock().unwrap();
        remember_stamp(app, &store);
        store.lock();
    }
    app.state::<Originals>().0.lock().unwrap().clear();
    remove_opened(app);
    clear_secret_clip(&app.state::<SecretClip>(), None);
}

/// The UI saw input; `minutes` is its auto-lock setting.
#[tauri::command]
fn vault_touch(idle: State<Idle>, minutes: u32) {
    touch(&idle, Some(minutes));
}

fn touch(idle: &Idle, minutes: Option<u32>) {
    *idle.last.lock().unwrap() = SystemTime::now();
    if let Some(m) = minutes {
        idle.minutes.store(u64::from(m.clamp(1, 240)), Ordering::Relaxed);
    }
}

/// Lock the vault when the UI has reported no input for longer than its own
/// auto-lock time (plus a minute): the backstop if the window hangs.
/// Wall-clock time, so a computer that slept counts as idle.
fn watch_idle(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let idle = app.state::<Idle>();
        let limit = Duration::from_secs(idle.minutes.load(Ordering::Relaxed) * 60) + IDLE_GRACE;
        let since = SystemTime::now().duration_since(*idle.last.lock().unwrap()).unwrap_or_default();
        if since < limit || !app.state::<AppState>().0.lock().unwrap().is_unlocked() {
            continue;
        }
        lock_all(&app);
        log::info!("vault locked by the idle backstop");
        let _ = app.emit("vault-locked", ());
    });
}

/// After an unlock: compare the vault's write counter with the one last seen
/// on this computer for this data folder.
fn check_stamp(app: &AppHandle, store: &Store) -> Option<String> {
    let st = store.stamp_info()?;
    let config = read_config(app);
    let seen = config.seen.get(&store.dir().display().to_string());
    let warning = if !st.intact {
        Some("vault_mixed")
    } else {
        match seen {
            Some(seen) if st.stamped && seen.vault == st.vault_id && st.generation < seen.generation => Some("vault_older"),
            // stamped before, unstamped now: an older copy, or rewritten by an older version
            Some(_) if !st.stamped => Some("vault_older"),
            _ => None,
        }
    };
    if let Some(w) = warning {
        log::warn!("vault check at unlock: {w}");
    }
    remember_stamp(app, store);
    warning.map(String::from)
}

/// Note the open vault's write counter, so the next unlock can compare.
fn remember_stamp(app: &AppHandle, store: &Store) {
    let Some(st) = store.stamp_info().filter(|st| st.stamped) else { return };
    let mut config = read_config(app);
    config.seen.insert(store.dir().display().to_string(), Seen { vault: st.vault_id, generation: st.generation });
    if write_config(app, &config).is_err() {
        log::warn!("could not note the vault's write counter");
    }
}

#[tauri::command]
fn vault_load(state: State<AppState>) -> CmdResult<String> {
    state.0.lock().unwrap().read_vault().map_err(e)
}

#[tauri::command]
fn vault_save(state: State<AppState>, json: String) -> CmdResult<()> {
    let json = Zeroizing::new(json);
    state.0.lock().unwrap().write_vault(&json).map_err(e)
}

/// New master password; `current` is the present master password or a code.
/// Resolves whether the vault key was replaced too (false for vaults set up
/// before the code lock, see `Status::legacy_codes`).
#[tauri::command(async)]
fn vault_change_password(state: State<AppState>, current: String, password: String) -> CmdResult<bool> {
    let (current, password) = (Zeroizing::new(current), Zeroizing::new(password));
    state.0.lock().unwrap().change_password(&current, &password).map_err(e)
}

/// New codes and a new vault key; `password` is the current master password.
#[tauri::command(async)]
fn vault_new_codes(state: State<AppState>, password: String) -> CmdResult<Codes> {
    let password = Zeroizing::new(password);
    state.0.lock().unwrap().new_codes(&password).map_err(e)
}

/// New master password, new codes and a new vault key at once; `current` is
/// the present master password or a code.
#[tauri::command(async)]
fn vault_change_password_and_codes(state: State<AppState>, current: String, password: String) -> CmdResult<Codes> {
    let (current, password) = (Zeroizing::new(current), Zeroizing::new(password));
    state.0.lock().unwrap().change_password_and_codes(&current, &password).map_err(e)
}

/// Copy a password to the clipboard, kept out of the Windows clipboard
/// history and cloud clipboard. After a minute, on lock and on exit it is
/// removed again, but only if it is still there.
#[tauri::command(async)]
fn clipboard_copy_secret(app: AppHandle, clip: State<SecretClip>, text: String) -> CmdResult<()> {
    let text = Zeroizing::new(text);
    let round = {
        let mut c = clip.0.lock().unwrap();
        if c.board.is_none() {
            c.board = Some(arboard::Clipboard::new().map_err(clip_failed)?);
        }
        let set = c.board.as_mut().map(|b| b.set()).ok_or("clipboard_failed")?;
        #[cfg(windows)]
        let set = {
            use arboard::SetExtWindows;
            set.exclude_from_history().exclude_from_cloud().exclude_from_monitoring()
        };
        set.text(text.as_str()).map_err(clip_failed)?;
        c.hash = Some(text_hash(&text));
        c.round += 1;
        c.round
    };
    std::thread::spawn(move || {
        std::thread::sleep(CLIP_TIME);
        clear_secret_clip(&app.state::<SecretClip>(), Some(round));
    });
    Ok(())
}

fn clip_failed(err: arboard::Error) -> String {
    log::warn!("clipboard: {err}");
    "clipboard_failed".into()
}

fn text_hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// Remove the copied password from the clipboard if it is still there, never
/// something the user copied since. With `round`, only for that copy.
fn clear_secret_clip(clip: &SecretClip, round: Option<u64>) {
    let mut c = clip.0.lock().unwrap();
    if round.is_some_and(|r| r != c.round) {
        return; // a newer copy has its own timer
    }
    let Some(hash) = c.hash.take() else { return };
    let Some(board) = c.board.as_mut() else { return };
    let still_there = board.get_text().is_ok_and(|t| text_hash(&Zeroizing::new(t)) == hash);
    if still_there && board.clear().is_err() {
        log::warn!("clipboard could not be cleared");
    }
}

/// Encrypt the files at `paths` into the vault. Returns one entry per stored file.
fn add_docs(state: &State<AppState>, originals: &State<Originals>, paths: Vec<PathBuf>) -> CmdResult<AddResult> {
    let store = state.0.lock().unwrap();
    let mut origin = originals.0.lock().unwrap();
    origin.clear();
    let files = store.add_files(paths, MAX_DOC_SIZE, new_id).map_err(e)?;
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut added = Vec::new();
    for f in files.added {
        added.push(AddedDoc { name: name(&f.path), id: f.id.clone(), size: f.size });
        origin.insert(f.id, f.path);
    }
    Ok(AddResult { added, too_large: files.too_large.iter().map(|p| name(p)).collect() })
}

/// Let the user pick files and store them encrypted. Cancelling adds nothing.
#[tauri::command(async)]
fn doc_pick_and_add(window: Window, state: State<AppState>, originals: State<Originals>) -> CmdResult<AddResult> {
    need_unlocked(&state)?;
    let Some(picked) = dialog(&window, "Dokumente auswählen").blocking_pick_files() else {
        return Ok(AddResult { added: Vec::new(), too_large: Vec::new() });
    };
    let paths = picked.into_iter().filter_map(|p| p.into_path().ok()).collect();
    add_docs(&state, &originals, paths)
}

/// Store the files most recently dropped onto the window.
#[tauri::command(async)]
fn doc_add_dropped(state: State<AppState>, originals: State<Originals>, dropped: State<Dropped>) -> CmdResult<AddResult> {
    let paths = std::mem::take(&mut *dropped.0.lock().unwrap());
    add_docs(&state, &originals, paths)
}

/// Move the original files of the given (just added) documents to the
/// recycle bin. Each one only if its encrypted copy reads back identical.
/// Returns how many were moved.
#[tauri::command(async)]
fn doc_trash_originals(state: State<AppState>, originals: State<Originals>, ids: Vec<String>) -> CmdResult<u32> {
    let store = state.0.lock().unwrap();
    let mut origin = originals.0.lock().unwrap();
    let mut moved = 0;
    for id in ids {
        let Some(path) = origin.remove(&id) else { continue };
        let same = match (store.read_doc(&id), std::fs::read(&path)) {
            (Ok(stored), Ok(original)) => stored == original,
            _ => false,
        };
        if !same {
            log::warn!("original not moved to the recycle bin: encrypted copy differs or is unreadable");
            continue;
        }
        match trash::delete(&path) {
            Ok(()) => moved += 1,
            // The error text can contain the path, which may hold a name.
            Err(_) => log::warn!("original could not be moved to the recycle bin"),
        }
    }
    Ok(moved)
}

/// Folder for decrypted copies opened in another program. It is outside the
/// data folder (which OneDrive may sync) and emptied on lock, start and exit.
fn opened_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|d| d.join("Geoeffnet"))
}

/// Delete the opened copies. Files another program still holds open stay
/// until the next try.
fn remove_opened(app: &AppHandle) {
    let Some(dir) = opened_dir(app) else { return };
    if !dir.exists() {
        return;
    }
    prepare_removal(&dir);
    if std::fs::remove_dir_all(&dir).is_err() {
        log::info!("some opened copies are still in use and stay until later");
    }
}

/// Below `path`: clear the read-only flag (it would stop deleting on Windows)
/// and overwrite each file with zeros, so the readable content is not simply
/// left in free disk space. On SSDs this is best effort.
fn prepare_removal(path: &Path) {
    let Ok(entries) = std::fs::read_dir(path) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            prepare_removal(&p);
        } else if let Ok(meta) = std::fs::metadata(&p) {
            let mut perms = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&p, perms);
            // fails while another program holds the file; it is deleted later
            let _ = overwrite_with_zeros(&p, meta.len());
        }
    }
}

fn overwrite_with_zeros(path: &Path, len: u64) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    let zeros = [0u8; 64 * 1024];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len() as u64) as usize;
        f.write_all(&zeros[..n])?;
        left -= n as u64;
    }
    f.sync_all()
}

/// Decrypt a document into a temporary read-only copy and open it in the
/// program the system uses for its type. Changes made there do not come back.
#[tauri::command(async)]
fn doc_open(app: AppHandle, state: State<AppState>, id: String, file_name: String) -> CmdResult<()> {
    let bytes = state.0.lock().unwrap().read_doc(&id).map_err(e)?;
    let dir = opened_dir(&app).ok_or("io: Kein Ordner für geöffnete Dateien.")?.join(new_id());
    std::fs::create_dir_all(&dir).map_err(io)?;
    let path = dir.join(safe_component(&file_name));
    std::fs::write(&path, bytes).map_err(io)?;
    let mut perms = std::fs::metadata(&path).map_err(io)?.permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&path, perms).map_err(io)?;
    open::that_detached(&path).map_err(|err| {
        log::warn!("opening a document in its program failed: {}", err.kind());
        "open_failed".to_string()
    })
}

#[tauri::command(async)]
fn doc_read(state: State<AppState>, id: String) -> CmdResult<Response> {
    let bytes = state.0.lock().unwrap().read_doc(&id).map_err(e)?;
    Ok(Response::new(bytes))
}

/// Document files in docs/ that the list (`known`: every listed id) does not
/// have, readable with this vault's key and unchanged for an hour. Nothing
/// is deleted; the UI offers to list them again.
#[tauri::command(async)]
fn docs_unlisted(state: State<AppState>, known: Vec<String>) -> CmdResult<Vec<orga_core::FoundDoc>> {
    let known: std::collections::HashSet<String> = known.into_iter().collect();
    state.0.lock().unwrap().unlisted_docs(&known, std::time::Duration::from_secs(3600)).map_err(e)
}

#[tauri::command]
fn doc_delete(state: State<AppState>, id: String) -> CmdResult<()> {
    state.0.lock().unwrap().delete_doc(&id).map_err(e)
}

/// Ask where to save, offering `file_name`. None when the user cancels.
fn pick_save_path(window: &Window, file_name: &str) -> Option<PathBuf> {
    let name = safe_component(file_name);
    let mut d = dialog(window, "Speichern unter").set_file_name(&name);
    if let Some(ext) = extension(&name) {
        d = d.add_filter(ext.to_uppercase(), &[ext]);
    }
    d.blocking_save_file()?.into_path().ok()
}

/// Save a decrypted copy of a document where the user chooses. Resolves false on cancel.
#[tauri::command(async)]
fn doc_export(window: Window, state: State<AppState>, id: String, file_name: String) -> CmdResult<bool> {
    need_unlocked(&state)?;
    let Some(path) = pick_save_path(&window, &file_name) else { return Ok(false) };
    let bytes = state.0.lock().unwrap().read_doc(&id).map_err(e)?;
    std::fs::write(path, bytes).map_err(io)?;
    Ok(true)
}

#[derive(serde::Deserialize)]
struct ExportItem {
    id: String,
    /// Folder names from the app, outermost first.
    folders: Vec<String>,
    file: String,
}

/// Make a name safe to use as one path component on Windows and Linux.
fn safe_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() { "_".into() } else { cleaned }
}

/// Write readable copies of documents into a folder the user picks, in real
/// folders that mirror the folders shown in the app. Existing files are never
/// overwritten. Resolves the number written, or None on cancel.
#[tauri::command(async)]
fn doc_export_all(window: Window, state: State<AppState>, items: Vec<ExportItem>) -> CmdResult<Option<u32>> {
    need_unlocked(&state)?;
    let Some(dir) = dialog(&window, "Ordner für die Kopien auswählen")
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let store = state.0.lock().unwrap();
    let mut count = 0;
    for item in items {
        let mut target = dir.clone();
        for f in &item.folders {
            target.push(safe_component(f));
        }
        std::fs::create_dir_all(&target).map_err(io)?;
        let file = safe_component(&item.file);
        let (stem, ext) = match file.rsplit_once('.') {
            Some((s, x)) if !s.is_empty() => (s.to_string(), format!(".{x}")),
            _ => (file.clone(), String::new()),
        };
        let mut path = target.join(&file);
        let mut n = 2;
        while path.exists() {
            path = target.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        let bytes = store.read_doc(&item.id).map_err(e)?;
        std::fs::write(&path, bytes).map_err(io)?;
        count += 1;
    }
    Ok(Some(count))
}

/// What a folder picked for a restore holds (the path stays on this side).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PickedBackup {
    /// For display only.
    path: String,
    /// When its vault was last written, seconds since 1970.
    written: Option<u64>,
    docs: usize,
}

/// Let the user pick a backup folder and check it. Nothing changes yet;
/// `backup_restore_apply` restores it. None when the user cancels.
#[tauri::command(async)]
fn backup_restore_pick(window: Window, state: State<AppState>, dirs: State<DataDirs>) -> CmdResult<Option<PickedBackup>> {
    let Some(picked) = dialog(&window, "Sicherung auswählen").blocking_pick_folder().and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    let info = state.0.lock().unwrap().check_backup(&picked).map_err(e)?;
    let path = picked.display().to_string();
    *dirs.restore.lock().unwrap() = Some(picked);
    Ok(Some(PickedBackup { path, written: info.written, docs: info.docs }))
}

/// Restore the folder from `backup_restore_pick` into the data folder. The
/// replaced data is moved, not deleted, into a folder inside the data
/// folder, whose name is returned. The vault is locked first.
#[tauri::command(async)]
fn backup_restore_apply(app: AppHandle, state: State<AppState>, dirs: State<DataDirs>) -> CmdResult<String> {
    let backup = dirs.restore.lock().unwrap().take().ok_or("io: Bitte wählen Sie die Sicherung noch einmal.")?;
    // Note the vault's write counter and clear opened copies, as on every lock.
    lock_all(&app);
    let aside = state.0.lock().unwrap().restore_from(&backup).map_err(e)?;
    log::info!("backup restored; previous data kept in the data folder");
    Ok(aside.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// Copy all data, still encrypted, into a new folder named `name` inside a
/// folder the user picks. Resolves the new folder for display, or None on cancel.
#[tauri::command(async)]
fn backup_create(window: Window, state: State<AppState>, name: String) -> CmdResult<Option<String>> {
    let Some(parent) = dialog(&window, "Wohin soll die Sicherung?")
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let name = safe_component(&name);
    let mut target = parent.join(&name);
    let mut n = 2;
    while target.exists() {
        target = parent.join(format!("{name} ({n})"));
        n += 1;
    }
    match state.0.lock().unwrap().backup_to(&target) {
        Ok(()) => {}
        Err(orga_core::Error::InsideCurrent) => return Err("backup_inside".into()),
        Err(err) => return Err(e(err)),
    }
    log::info!("backup written");
    Ok(Some(target.display().to_string()))
}

/// Save an export (calendar, addresses, …) where the user chooses. Resolves false on cancel.
#[tauri::command(async)]
fn save_text_file(window: Window, file_name: String, contents: String) -> CmdResult<bool> {
    let Some(path) = pick_save_path(&window, &file_name) else { return Ok(false) };
    std::fs::write(path, contents).map_err(io)?;
    Ok(true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PickedDir {
    /// For display only; the path itself stays here until `data_dir_apply`.
    path: String,
    has_data: bool,
}

/// Let the user pick a new data folder. If the picked folder holds no
/// Orga-Neo data, the data will go into an "Orga-Neo" folder inside it.
#[tauri::command(async)]
fn data_dir_pick(window: Window, state: State<AppState>, dirs: State<DataDirs>) -> CmdResult<Option<PickedDir>> {
    if *dirs.source.lock().unwrap() == DirSource::Env {
        return Err("dir_fixed".into());
    }
    let Some(picked) = dialog(&window, "Neuen Speicherort auswählen")
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let target = if Store::has_data(&picked) || picked.file_name().is_some_and(|n| n == "Orga-Neo") {
        picked
    } else {
        picked.join("Orga-Neo")
    };
    state.0.lock().unwrap().check_new_dir(&target).map_err(e)?;
    let has_data = Store::has_data(&target);
    let path = target.display().to_string();
    *dirs.pending.lock().unwrap() = Some(target);
    Ok(Some(PickedDir { path, has_data }))
}

/// Switch to the folder from `data_dir_pick`. "move" takes the current data
/// along; "use" opens the data already in that folder (the vault locks).
#[tauri::command(async)]
fn data_dir_apply(app: AppHandle, state: State<AppState>, dirs: State<DataDirs>, mode: String) -> CmdResult<()> {
    let target = dirs.pending.lock().unwrap().take().ok_or("io: Bitte wählen Sie den Ordner noch einmal.")?;
    let mut store = state.0.lock().unwrap();
    let old = log_path(&app, store.dir());
    let remember = || {
        let mut config = read_config(&app);
        config.data_dir = Some(target.clone());
        write_config(&app, &config)
    };
    match mode.as_str() {
        "move" => store.move_to(&target, remember).map_err(e)?,
        "use" if Store::has_data(&target) => {
            store.check_new_dir(&target).map_err(e)?;
            remember().map_err(io)?;
            *store = Store::new(target.clone());
        }
        _ => return Err("io: Ungültige Auswahl.".into()),
    }
    *dirs.source.lock().unwrap() = DirSource::Chosen;
    log::info!("data folder changed ({mode}), now {}: {old} -> {}", DirSource::Chosen.label(), log_path(&app, &target));
    Ok(())
}

/// Go back to the standard folder (Documents/Orga-Neo), e.g. when the chosen
/// one is no longer reachable. Nothing is moved or deleted.
#[tauri::command]
fn data_dir_reset(app: AppHandle, state: State<AppState>, dirs: State<DataDirs>) -> CmdResult<()> {
    if *dirs.source.lock().unwrap() == DirSource::Env {
        return Err("dir_fixed".into());
    }
    let mut config = read_config(&app);
    config.data_dir = None;
    write_config(&app, &config).map_err(io)?;
    let dir = default_data_dir(&app);
    log::info!("data folder reset to the {} folder: {}", DirSource::Default.label(), log_path(&app, &dir));
    *state.0.lock().unwrap() = Store::new(dir);
    *dirs.source.lock().unwrap() = DirSource::Default;
    Ok(())
}

fn config_path(app: &AppHandle) -> std::io::Result<PathBuf> {
    let dir = app.path().app_config_dir().map_err(std::io::Error::other)?;
    Ok(dir.join("settings.json"))
}

fn read_config(app: &AppHandle) -> AppConfig {
    let raw = config_path(app).and_then(std::fs::read);
    raw.ok().and_then(|r| serde_json::from_slice(&r).ok()).unwrap_or_default()
}

fn write_config(app: &AppHandle, config: &AppConfig) -> std::io::Result<()> {
    let path = config_path(app)?;
    std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
    let json = serde_json::to_vec_pretty(config).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)
}

fn new_id() -> String {
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The standard data folder: `Documents/Orga-Neo` (on many Windows PCs that
/// folder is synced by OneDrive).
fn default_data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .document_dir()
        .or_else(|_| app.path().app_data_dir())
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("Orga-Neo")
}

/// ORGA_NEO_DIR wins, then the folder chosen in the settings, then the standard folder.
fn data_dir(app: &AppHandle) -> (PathBuf, DirSource) {
    if let Ok(dir) = std::env::var("ORGA_NEO_DIR") {
        return (PathBuf::from(dir), DirSource::Env);
    }
    match read_config(app).data_dir {
        Some(dir) => (dir, DirSource::Chosen),
        None => (default_data_dir(app), DirSource::Default),
    }
}

/// A log file in the app's log folder (on Windows
/// `%LOCALAPPDATA%\io.github.matthabjan.organeo\logs`), kept small. It is
/// meant for helping someone remotely: never log secrets, names or contents.
fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_log::{RotationStrategy, Target, TargetKind};
    tauri_plugin_log::Builder::new()
        .clear_targets()
        .targets([
            Target::new(TargetKind::LogDir { file_name: Some("Orga-Neo".into()) }),
            Target::new(TargetKind::Stdout),
        ])
        .level(log::LevelFilter::Info)
        .max_file_size(1_000_000)
        .rotation_strategy(RotationStrategy::KeepSome(3))
        .build()
}

/// Bring the window forward, e.g. when the app is started a second time.
#[cfg(desktop)]
fn focus_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Look for a newer version on GitHub. `None` when up to date or when no
/// release is published yet; errors are `update_offline` or `update_check_failed`.
#[tauri::command(async)]
async fn update_check(app: AppHandle) -> Result<Option<String>, String> {
    #[cfg(desktop)]
    return update::check(&app).await;
    #[cfg(not(desktop))]
    {
        let _ = app;
        Ok(None)
    }
}

/// Download and install the update found by `update_check`. Error: `update_failed`.
#[cfg(desktop)]
#[tauri::command(async)]
async fn update_install(app: AppHandle, on_event: tauri::ipc::Channel<update::InstallEvent>) -> Result<(), String> {
    update::install(&app, on_event).await
}

#[cfg(not(desktop))]
#[tauri::command(async)]
async fn update_install() -> Result<(), String> {
    Err("update_failed".into())
}

/// Dropped files stay on this side; the UI only learns how many arrived and
/// then asks for them with `doc_add_dropped`.
fn on_window_event(window: &Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
        *window.state::<Dropped>().0.lock().unwrap() = paths.clone();
        let _ = window.emit("files-dropped", paths.len());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Only one copy may run: two would overwrite each other's saves. Starting
    // the app again (a double double-click) brings the open window forward.
    // Registered first, as the plugin requires.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| focus_main(app)));
    builder
        .plugin(log_plugin())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Updates come from GitHub releases; the check runs in Rust, so the
            // window's CSP stays closed to the network.
            #[cfg(desktop)]
            {
                app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
                app.handle().plugin(tauri_plugin_process::init())?;
                app.manage(update::PendingUpdate::default());
            }
            let (dir, source) = data_dir(app.handle());
            log::info!("Orga-Neo {} starting, data folder {}: {}", app.package_info().version, source.label(), log_path(app.handle(), &dir));
            app.manage(AppState(Mutex::new(Store::new(dir))));
            app.manage(DataDirs { source: Mutex::new(source), pending: Mutex::new(None), restore: Mutex::new(None) });
            app.manage(Dropped(Mutex::new(Vec::new())));
            app.manage(Originals(Mutex::new(HashMap::new())));
            app.manage(Idle { last: Mutex::new(SystemTime::now()), minutes: AtomicU64::new(10) });
            app.manage(SecretClip::default());
            // Copies opened in another program during an earlier run.
            remove_opened(app.handle());
            watch_idle(app.handle().clone());
            Ok(())
        })
        .on_window_event(on_window_event)
        .invoke_handler(tauri::generate_handler![
            status,
            load_open,
            save_open,
            open_restore_backup,
            open_start_empty,
            vault_create,
            vault_unlock,
            vault_unlock_code,
            vault_lock,
            vault_load,
            vault_save,
            vault_change_password,
            vault_new_codes,
            vault_change_password_and_codes,
            vault_touch,
            clipboard_copy_secret,
            doc_pick_and_add,
            doc_add_dropped,
            docs_unlisted,
            doc_read,
            doc_delete,
            doc_export,
            doc_export_all,
            doc_trash_originals,
            doc_open,
            backup_create,
            backup_restore_pick,
            backup_restore_apply,
            save_text_file,
            data_dir_pick,
            data_dir_apply,
            data_dir_reset,
            update_check,
            update_install
        ])
        .build(tauri::generate_context!())
        .expect("error while starting Orga-Neo")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                lock_all(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::safe_component;

    #[test]
    fn path_components_are_made_safe() {
        assert_eq!(safe_component("Bank & Rente"), "Bank & Rente");
        assert_eq!(safe_component("../../etc"), "_.._etc");
        assert_eq!(safe_component(".."), "_");
        assert_eq!(safe_component("a/b\\c:d"), "a_b_c_d");
        assert_eq!(safe_component("  "), "_");
    }
}
