//! Storage and encryption layer of Orga-Neo.
//!
//! Layout of the data folder:
//!
//! ```text
//! open.json            appointments, addresses, notes, settings (not encrypted)
//! vault.json           key slots + encrypted passwords and document list
//! docs/<id>.enc        one encrypted file per document
//! backups/             daily copies of open.json and vault.json
//! ```
//!
//! A random 256-bit vault key encrypts the vault data and every document
//! (XChaCha20-Poly1305). The master password's key slot holds the vault key,
//! wrapped with a key derived by Argon2id from the password.
//!
//! The two printed codes (recovery and emergency) have one slot each, both
//! holding the same *code secret*: an X25519 private key. The vault key is
//! also sealed to that key's public half (`code_lock`). So a password change
//! can replace the vault key without knowing the codes, and the old codes
//! still open the new key. An old copy of vault.json opened with an old
//! password therefore cannot read data written after the change.
//!
//! Files written before the code lock existed have no `code_lock`: their code
//! slots hold the vault key itself. They keep opening as before. For them a
//! plain password change keeps the key (the code slots cannot be rewritten
//! without the codes); the first new codes switch the file to the code lock.
//!
//! Replacing the vault key re-encrypts everything. While that is unfinished,
//! vault.json holds the previous key (sealed with the new one) and documents
//! are read with either key; the next unlock finishes the job after a crash.
//!
//! Every write of vault.json also seals a `stamp` with the vault key: a vault
//! id, a write counter and a hash of the sealed data. The app compares the
//! counter with the one it saw last, to notice when the vault was replaced by
//! an older copy or its data part was swapped.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const DOC_MAGIC: &[u8; 5] = b"ONEO1";
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789"; // no I, L, O, 0, 1
/// Everything Orga-Neo keeps in its data folder.
const DATA_ENTRIES: [&str; 4] = ["open.json", "vault.json", "docs", "backups"];

// Associated data of each kind of sealed value. Document ids (lowercase
// letters and digits only) can never be equal to one of these.
const AAD_SLOT: &[u8] = b"vault-key";
const AAD_DATA: &[u8] = b"vault-data";
const AAD_PREV: &[u8] = b"vault-prev-key";
const AAD_CODES_PK: &[u8] = b"codes-pk";
const AAD_CODE_LOCK: &[u8] = b"vault-key-for-codes";
const AAD_STAMP: &[u8] = b"vault-stamp";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not_initialized")]
    NotInitialized,
    #[error("already_initialized")]
    AlreadyInitialized,
    #[error("locked")]
    Locked,
    #[error("wrong_secret")]
    WrongSecret,
    #[error("weak_password")]
    WeakPassword,
    #[error("invalid_id")]
    InvalidId,
    #[error("corrupt")]
    Corrupt,
    #[error("same_folder")]
    SameFolder,
    #[error("inside_current")]
    InsideCurrent,
    #[error("target_has_data")]
    TargetHasData,
    /// The folder picked to open holds no Orga-Neo data.
    #[error("no_data")]
    NoData,
    /// The folder picked for a restore holds no Orga-Neo backup.
    #[error("no_backup")]
    NoBackup,
    /// The folder picked for a restore is the data folder itself (or lies in its data).
    #[error("backup_is_current")]
    BackupIsCurrent,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// What `Store::check_backup` found in a folder picked for a restore.
#[derive(Debug, Serialize)]
pub struct BackupInfo {
    /// When its vault was last written (seconds since 1970), for "Stand vom …".
    pub written: Option<u64>,
    /// Number of encrypted document files in it.
    pub docs: usize,
}

/// What `Store::add_files` did.
#[derive(Debug, Default)]
pub struct AddedFiles {
    pub added: Vec<AddedFile>,
    /// Skipped for their size; nothing of them was written.
    pub too_large: Vec<PathBuf>,
}

/// A document file in docs/ that the document list does not know, found by
/// `Store::unlisted_docs`.
#[derive(Debug, Serialize, PartialEq)]
pub struct FoundDoc {
    pub id: String,
    /// Size of the decrypted content.
    pub size: u64,
    /// File type guessed from the content ("pdf", "jpg", …, "bin"): the
    /// encrypted file does not carry its name.
    pub ext: &'static str,
}

/// One file stored as a document.
#[derive(Debug)]
pub struct AddedFile {
    pub id: String,
    /// Where it came from, for moving the original to the recycle bin later.
    pub path: PathBuf,
    pub size: u64,
}

/// Argon2id cost settings, stored in vault.json so they can be raised later.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Kdf {
    /// Memory in KiB.
    pub m: u32,
    /// Iterations.
    pub t: u32,
    /// Parallelism.
    pub p: u32,
}

/// Highest Argon2 settings accepted from a file: 1 GiB, 10 passes, 8 lanes.
const MAX_KDF: Kdf = Kdf { m: 1024 * 1024, t: 10, p: 8 };
/// Lowest Argon2 settings accepted from a file. Every version so far has
/// written 64 MiB and 3 passes, so only a doctored file is refused.
const MIN_KDF: Kdf = Kdf { m: 19 * 1024, t: 2, p: 1 };
/// Argon2's own lower limits, for tests with cheap settings.
const ARGON2_MIN: Kdf = Kdf { m: 8, t: 1, p: 1 };

impl Default for Kdf {
    fn default() -> Self {
        Kdf { m: 64 * 1024, t: 3, p: 1 }
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Slot {
    salt: String,
    nonce: String,
    ct: String,
    /// Cost settings this slot was wrapped with. Missing in files written
    /// before 0.2; those slots use the file-wide `VaultFile::kdf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kdf: Option<Kdf>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Sealed {
    nonce: String,
    ct: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Slots {
    password: Slot,
    recovery: Slot,
    emergency: Slot,
}

/// The vault key sealed to the public key of the code secret.
#[derive(Serialize, Deserialize, Clone)]
struct CodeLock {
    /// The codes' X25519 public key, sealed with the vault key, so nobody can
    /// swap in a key of their own and receive the next vault key.
    pk: Sealed,
    /// Ephemeral X25519 public key of this sealing.
    epk: String,
    /// The vault key, sealed with the key agreed between `epk` and the codes' key.
    key: Sealed,
}

#[derive(Serialize, Deserialize, Clone)]
struct VaultFile {
    version: u32,
    /// Cost settings for slots that do not carry their own.
    kdf: Kdf,
    slots: Slots,
    data: Sealed,
    /// The previous vault key, sealed with the current one, while a key
    /// change is not finished yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prev: Option<Sealed>,
    /// Present when the code slots hold the code secret rather than the
    /// vault key. Missing in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code_lock: Option<CodeLock>,
    /// Vault id, write counter and data hash, sealed with the vault key.
    /// Missing in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stamp: Option<Sealed>,
}

/// The two printed codes that can open the vault without the master password.
#[derive(Debug, Clone, Serialize)]
pub struct Codes {
    /// For the owner's own recovery sheet.
    pub recovery: String,
    /// For a family member to keep.
    pub emergency: String,
}

/// What the app needs to notice that the vault was replaced by an older copy.
#[derive(Debug, Clone, PartialEq)]
pub struct StampInfo {
    /// Random id of this vault, the same in all its copies (hex).
    pub vault_id: String,
    /// Counts the writes of vault.json.
    pub generation: u64,
    /// vault.json carries a stamp. Older files do not, nor do files that an
    /// older version of the app wrote.
    pub stamped: bool,
    /// The stamp is readable and matches the data. False when the data part
    /// was swapped for another one.
    pub intact: bool,
}

/// The stamp of the open vault, as read or last written.
#[derive(Clone, Copy)]
struct Stamp {
    id: [u8; 16],
    generation: u64,
    stamped: bool,
    intact: bool,
}

impl Stamp {
    fn fresh() -> Self {
        let mut id = [0u8; 16];
        OsRng.fill_bytes(&mut id);
        Stamp { id, generation: 0, stamped: false, intact: true }
    }
}

const STAMP_LEN: usize = 16 + 8 + 32;

type Key = Zeroizing<[u8; 32]>;

pub struct Store {
    dir: PathBuf,
    kdf: Kdf,
    /// Lowest Argon2 settings accepted from a file.
    min_kdf: Kdf,
    key: Option<Key>,
    /// The previous key while a key change is unfinished.
    prev: Option<Key>,
    /// The codes' public key, when the file has a code lock.
    codes_pk: Option<[u8; 32]>,
    stamp: Option<Stamp>,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Store { dir: dir.into(), kdf: Kdf::default(), min_kdf: MIN_KDF, key: None, prev: None, codes_pk: None, stamp: None }
    }

    /// Use cheaper key derivation. Only for tests.
    pub fn with_kdf(dir: impl Into<PathBuf>, kdf: Kdf) -> Self {
        Store { dir: dir.into(), kdf, min_kdf: ARGON2_MIN, key: None, prev: None, codes_pk: None, stamp: None }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn is_initialized(&self) -> bool {
        self.vault_path().exists()
    }

    pub fn is_unlocked(&self) -> bool {
        self.key.is_some()
    }

    /// Whether the vault was set up before the code lock existed: then a
    /// password change alone keeps the vault key, and only new codes (or
    /// "password and new codes") replace it.
    pub fn has_legacy_codes(&self) -> bool {
        self.load_vault_file().is_ok_and(|f| f.code_lock.is_none())
    }

    /// Id and write counter of the open vault. None while locked.
    pub fn stamp_info(&self) -> Option<StampInfo> {
        self.key.as_ref()?;
        let st = self.stamp?;
        Some(StampInfo { vault_id: hex(&st.id), generation: st.generation, stamped: st.stamped, intact: st.intact })
    }

    /// Whether `dir` already holds Orga-Neo data.
    pub fn has_data(dir: &Path) -> bool {
        dir.join("open.json").exists() || dir.join("vault.json").exists()
    }

    /// Refuse targets that are this folder or lie inside it.
    pub fn check_new_dir(&self, target: &Path) -> Result<()> {
        let (current, target) = (resolve(&self.dir), resolve(target));
        if current == target {
            return Err(Error::SameFolder);
        }
        if target.starts_with(&current) {
            return Err(Error::InsideCurrent);
        }
        Ok(())
    }

    /// Move all data to `target`, which must not hold Orga-Neo data yet.
    ///
    /// Everything is copied and checked first. Then `commit` runs (the app
    /// saves the new location there); only when it succeeds are the old files
    /// deleted. On any failure the copies are removed and the old folder is
    /// left exactly as it was. The vault stays unlocked if it was.
    pub fn move_to(&mut self, target: &Path, commit: impl FnOnce() -> std::io::Result<()>) -> Result<()> {
        self.check_new_dir(target)?;
        if Store::has_data(target) {
            return Err(Error::TargetHasData);
        }
        fs::create_dir_all(target)?;
        let copied = DATA_ENTRIES
            .iter()
            .try_for_each(|name| copy_tree(&self.dir.join(name), &target.join(name)))
            .and_then(|()| commit());
        if let Err(err) = copied {
            for name in DATA_ENTRIES {
                let _ = remove_entry(&target.join(name));
            }
            return Err(err.into());
        }
        for name in DATA_ENTRIES {
            let _ = remove_entry(&self.dir.join(name));
        }
        let _ = fs::remove_dir(&self.dir); // only if nothing else is left in it
        self.dir = target.to_path_buf();
        Ok(())
    }

    /// Copy all data, still encrypted, into the new folder `target` (a backup,
    /// e.g. on a USB stick). `target` must not exist yet and must not lie in
    /// the data folder. On failure the partial copy is removed.
    ///
    /// The copy opens with the password and codes valid now; later changes do
    /// not reach it.
    pub fn backup_to(&self, target: &Path) -> Result<()> {
        if resolve(target).starts_with(resolve(&self.dir)) {
            return Err(Error::InsideCurrent);
        }
        if target.exists() {
            return Err(Error::TargetHasData);
        }
        fs::create_dir_all(target)?;
        let copied = DATA_ENTRIES
            .iter()
            .try_for_each(|name| copy_tree(&self.dir.join(name), &target.join(name)));
        if let Err(err) = copied {
            let _ = fs::remove_dir_all(target);
            return Err(err.into());
        }
        Ok(())
    }

    /// Switch to another data folder ("Speicherort ändern"). With
    /// `take_data` the data moves along (`move_to`; the vault stays as it
    /// was); otherwise the data already in `target` is opened and the vault
    /// locks. `commit` saves the new location; nothing is final before it
    /// succeeds.
    pub fn switch_dir(&mut self, target: &Path, take_data: bool, commit: impl FnOnce() -> std::io::Result<()>) -> Result<()> {
        if take_data {
            return self.move_to(target, commit);
        }
        self.check_new_dir(target)?;
        if !Store::has_data(target) {
            return Err(Error::NoData);
        }
        commit()?;
        self.lock();
        self.dir = target.to_path_buf();
        Ok(())
    }

    /// Check a folder picked for a restore: a copy of a data folder (from
    /// "Sicherung anlegen", any version) with a readable vault.json, and an
    /// open.json the app can load if there is one. It must not be the data
    /// folder or lie in the data that a restore moves aside.
    pub fn check_backup(&self, backup: &Path) -> Result<BackupInfo> {
        let (current, picked) = (resolve(&self.dir), resolve(backup));
        if picked == current || DATA_ENTRIES.iter().any(|name| picked.starts_with(current.join(name))) {
            return Err(Error::BackupIsCurrent);
        }
        let vault = match fs::read(backup.join("vault.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::NoBackup),
            Err(e) => return Err(e.into()),
        };
        serde_json::from_slice::<VaultFile>(&vault).map_err(|_| Error::Corrupt)?;
        match fs::read(backup.join("open.json")) {
            Ok(bytes) if !is_open_data(&bytes) => return Err(Error::Corrupt),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let written = fs::metadata(backup.join("vault.json"))
            .and_then(|m| m.modified())
            .ok()
            .map(unix_secs);
        let docs = fs::read_dir(backup.join("docs"))
            .map(|entries| entries.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".enc")).count())
            .unwrap_or(0);
        Ok(BackupInfo { written, docs })
    }

    /// Replace the data with the backup in `backup` (see `check_backup`).
    ///
    /// The current open.json, vault.json, docs/ and backups/ are first moved,
    /// not copied, into a new folder `vor-wiederherstellung-<seconds>` inside
    /// the data folder; nothing is deleted, and that folder can itself be
    /// restored later. Then the backup's entries are copied in. If anything
    /// fails, the copies are removed and the moved data is put back. The vault
    /// is locked afterwards: the backup opens with the password and codes of
    /// its day. Returns the folder holding the previous data.
    pub fn restore_from(&mut self, backup: &Path) -> Result<PathBuf> {
        self.check_backup(backup)?;
        self.lock();
        let aside = self.new_aside_dir()?;
        let mut moved = Vec::new();
        for name in DATA_ENTRIES {
            let from = self.dir.join(name);
            if !from.exists() {
                continue;
            }
            if let Err(err) = retry_io(RENAME_PAUSES_MS, is_sharing_error, || fs::rename(&from, aside.join(name))) {
                self.put_back(&aside, &moved);
                return Err(err.into());
            }
            moved.push(name);
        }
        let copied = DATA_ENTRIES.iter().try_for_each(|name| copy_tree(&backup.join(name), &self.dir.join(name)));
        if let Err(err) = copied {
            // only copies of the backup are here now: the data was moved aside
            for name in DATA_ENTRIES {
                let _ = remove_entry(&self.dir.join(name));
            }
            self.put_back(&aside, &moved);
            return Err(err.into());
        }
        Ok(aside)
    }

    /// A new, empty folder for the data a restore replaces.
    fn new_aside_dir(&self) -> Result<PathBuf> {
        let secs = unix_secs(std::time::SystemTime::now());
        let mut aside = self.dir.join(format!("vor-wiederherstellung-{secs}"));
        let mut n = 2;
        while aside.exists() {
            aside = self.dir.join(format!("vor-wiederherstellung-{secs}-{n}"));
            n += 1;
        }
        fs::create_dir_all(&aside)?;
        Ok(aside)
    }

    /// Undo the moves of a failed restore. The folder `aside` goes only if empty.
    fn put_back(&self, aside: &Path, moved: &[&str]) {
        for name in moved {
            let _ = retry_io(RENAME_PAUSES_MS, is_sharing_error, || fs::rename(aside.join(name), self.dir.join(name)));
        }
        let _ = fs::remove_dir(aside);
    }

    // ---------- open (unencrypted) data ----------

    /// Put the newest usable daily copy of open.json back in place, for when
    /// the app cannot read the current one. The unreadable file is kept in
    /// backups/ (see `set_open_aside`). Returns false, and changes nothing,
    /// when there is no usable copy.
    ///
    /// A copy identical to the current file is skipped: it would fail the
    /// same way.
    pub fn restore_open(&self) -> Result<bool> {
        let target = self.dir.join("open.json");
        let current = fs::read(&target).ok();
        let mut copies: Vec<(u64, PathBuf)> = match fs::read_dir(self.dir.join("backups")) {
            Ok(entries) => entries.filter_map(|e| open_backup_day(&e.ok()?.path())).collect(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        copies.sort();
        for (_, path) in copies.into_iter().rev() {
            let Ok(bytes) = fs::read(&path) else { continue };
            if current.as_deref() == Some(&bytes[..]) || !is_open_data(&bytes) {
                continue;
            }
            let aside = self.set_open_aside()?;
            if let Err(err) = atomic_write(&target, &bytes) {
                // never leave the folder without open.json: that would look like a fresh start
                if let Some(aside) = aside {
                    let _ = fs::rename(aside, &target);
                }
                return Err(err);
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Move open.json out of the way, to `backups/damaged-open-<seconds>.json`,
    /// so nothing the user wrote is deleted and the daily copies (named
    /// `open-<day>.json`) are not disturbed. Returns where it went, or None
    /// when there was no open.json.
    pub fn set_open_aside(&self) -> Result<Option<PathBuf>> {
        let target = self.dir.join("open.json");
        if !target.exists() {
            return Ok(None);
        }
        let backups = self.dir.join("backups");
        fs::create_dir_all(&backups)?;
        let secs = unix_secs(std::time::SystemTime::now());
        let mut aside = backups.join(format!("damaged-open-{secs}.json"));
        let mut n = 2;
        while aside.exists() {
            aside = backups.join(format!("damaged-open-{secs}-{n}.json"));
            n += 1;
        }
        fs::rename(&target, &aside)?;
        Ok(Some(aside))
    }

    pub fn read_open(&self) -> Result<String> {
        match fs::read_to_string(self.dir.join("open.json")) {
            Ok(s) => Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn write_open(&self, json: &str) -> Result<()> {
        self.write_with_backup("open.json", json.as_bytes())
    }

    // ---------- vault lifecycle ----------

    pub fn create_vault(&mut self, password: &str) -> Result<Codes> {
        if self.is_initialized() {
            return Err(Error::AlreadyInitialized);
        }
        check_password(password)?;
        let key = random_key();
        let secret = random_key();
        let pk = public_key(&secret);
        let codes = Codes { recovery: new_code(), emergency: new_code() };
        let mut file = VaultFile {
            version: 2,
            kdf: self.kdf,
            slots: Slots {
                password: self.wrap(&key, password.as_bytes())?,
                recovery: self.wrap(&secret, normalize_code(&codes.recovery).as_bytes())?,
                emergency: self.wrap(&secret, normalize_code(&codes.emergency).as_bytes())?,
            },
            data: seal(&key, b"{\"passwords\":[],\"docs\":[]}", AAD_DATA)?,
            prev: None,
            code_lock: Some(code_lock(&key, &pk)?),
            stamp: None,
        };
        self.stamp = Some(Stamp::fresh());
        self.save_stamped(&mut file, &key)?;
        self.codes_pk = Some(pk);
        self.key = Some(key);
        Ok(codes)
    }

    pub fn unlock(&mut self, password: &str) -> Result<()> {
        let file = self.load_vault_file()?;
        let key = self.unwrap_slot(&file.slots.password, password.as_bytes(), file.kdf)?;
        self.open_with(key, &file)
    }

    /// Open the vault with the recovery code or the emergency code.
    pub fn unlock_with_code(&mut self, code: &str) -> Result<()> {
        let file = self.load_vault_file()?;
        let key = self.key_from_code(&file, &normalize_code(code))?;
        self.open_with(key, &file)
    }

    pub fn lock(&mut self) {
        self.key = None;
        self.prev = None;
        self.codes_pk = None;
        self.stamp = None;
    }

    /// The vault key behind a (normalized) code.
    fn key_from_code(&self, file: &VaultFile, code: &str) -> Result<Key> {
        for slot in [&file.slots.recovery, &file.slots.emergency] {
            let Ok(secret) = self.unwrap_slot(slot, code.as_bytes(), file.kdf) else { continue };
            return match &file.code_lock {
                Some(lock) => open_code_lock(&secret, lock),
                // in files without a code lock the code slots hold the vault key itself
                None => Ok(secret),
            };
        }
        Err(Error::WrongSecret)
    }

    /// Keep `key` as the open vault key. Finishes a key change that a crash
    /// interrupted; if that fails again, documents stay readable with either
    /// key and the next unlock tries once more.
    fn open_with(&mut self, key: Key, file: &VaultFile) -> Result<()> {
        // The key must open the data. A code slot whose code lock went
        // missing (an older version rewrote the file) yields the code secret.
        drop(Zeroizing::new(open(&key, &file.data, AAD_DATA)?));
        let prev = match &file.prev {
            Some(sealed) => Some(open_key(&key, sealed, AAD_PREV)?),
            None => None,
        };
        let codes_pk = match &file.code_lock {
            Some(lock) => Some(open_pk(&key, lock)?),
            None => None,
        };
        self.stamp = Some(read_stamp(&key, file));
        self.key = Some(key);
        self.prev = prev;
        self.codes_pk = codes_pk;
        if self.prev.is_some() {
            let _ = self.finish_key_change();
        }
        Ok(())
    }

    /// Make sure `current` is the master password or one of the codes of the
    /// open vault, so nobody at an unattended, unlocked computer can change them.
    fn check_current(&self, current: &str) -> Result<()> {
        let key = self.key.as_ref().ok_or(Error::Locked)?;
        let file = self.load_vault_file()?;
        let by_password =
            || self.unwrap_slot(&file.slots.password, current.as_bytes(), file.kdf).is_ok_and(|k| same_key(&k, key));
        let code = normalize_code(current);
        let by_code = || self.key_from_code(&file, &code).is_ok_and(|k| same_key(&k, key));
        // Only what looks like a code is tried as one: each try is a slow derivation.
        let looks_like_code = code.len() == 20 && code.bytes().all(|b| CODE_ALPHABET.contains(&b));
        let ok = if looks_like_code { by_code() || by_password() } else { by_password() };
        if ok {
            Ok(())
        } else {
            Err(Error::WrongSecret)
        }
    }

    /// Set a new master password. The vault must be unlocked, and `current`
    /// must be the present master password or one of the codes.
    ///
    /// The vault key is replaced as well, so an old copy of vault.json opened
    /// with the old password cannot read what is written from now on; the
    /// codes keep working. Returns false when the key had to stay: in vaults
    /// set up before the code lock existed (see `has_legacy_codes`). There the
    /// old password still stops working, also for the copies in backups/.
    pub fn change_password(&mut self, current: &str, new_password: &str) -> Result<bool> {
        check_password(new_password)?;
        self.check_current(current)?;
        if self.codes_pk.is_some() {
            self.change_key(new_password, false)?;
            return Ok(true);
        }
        let key = self.key.clone().ok_or(Error::Locked)?;
        let mut file = self.load_vault_file()?;
        file.slots.password = self.wrap(&key, new_password.as_bytes())?;
        self.save_stamped(&mut file, &key)?;
        self.reseal_backups(&key, &key, &file)?;
        Ok(false)
    }

    /// Replace both printed codes and the vault key. The master password is
    /// needed because its slot must be written again for the new key. The
    /// old codes stop working, also for the copies in backups/, and an old
    /// copy of vault.json no longer opens today's data or documents.
    pub fn new_codes(&mut self, password: &str) -> Result<Codes> {
        let key = self.key.clone().ok_or(Error::Locked)?;
        let file = self.load_vault_file()?;
        let given = self.unwrap_slot(&file.slots.password, password.as_bytes(), file.kdf)?;
        if !same_key(&given, &key) {
            return Err(Error::WrongSecret);
        }
        self.change_key(password, true)?.ok_or(Error::Corrupt)
    }

    /// Set a new master password, new codes and a new vault key at once.
    /// `current` is the present master password or one of the codes.
    pub fn change_password_and_codes(&mut self, current: &str, new_password: &str) -> Result<Codes> {
        check_password(new_password)?;
        self.check_current(current)?;
        self.change_key(new_password, true)?.ok_or(Error::Corrupt)
    }

    /// Replace the vault key and the password slot, and with `new_codes` the
    /// codes too. Once the new vault.json is written the change counts (new
    /// codes are returned), even if re-encrypting the documents and backups
    /// has to be finished at the next unlock.
    fn change_key(&mut self, password: &str, new_codes: bool) -> Result<Option<Codes>> {
        if self.prev.is_some() {
            // never stack two unfinished key changes: the oldest key would be lost
            self.finish_key_change()?;
        }
        let codes = self.start_key_change(password, new_codes)?;
        let _ = self.finish_key_change();
        Ok(codes)
    }

    /// Step 1: write vault.json with the new key, new slots and the old key
    /// sealed inside. Nothing else changes yet.
    fn start_key_change(&mut self, password: &str, new_codes: bool) -> Result<Option<Codes>> {
        let old = self.key.clone().ok_or(Error::Locked)?;
        let mut file = self.load_vault_file()?;
        let plain = Zeroizing::new(open(&old, &file.data, AAD_DATA)?);
        let key = random_key();
        let (codes, pk) = if new_codes {
            let secret = random_key();
            let codes = Codes { recovery: new_code(), emergency: new_code() };
            file.slots.recovery = self.wrap(&secret, normalize_code(&codes.recovery).as_bytes())?;
            file.slots.emergency = self.wrap(&secret, normalize_code(&codes.emergency).as_bytes())?;
            (Some(codes), public_key(&secret))
        } else {
            // The code slots stay as they are and reach the new key through the code lock.
            (None, self.codes_pk.ok_or(Error::Corrupt)?)
        };
        file.version = 2;
        file.slots.password = self.wrap(&key, password.as_bytes())?;
        file.code_lock = Some(code_lock(&key, &pk)?);
        file.data = seal(&key, &plain, AAD_DATA)?;
        file.prev = Some(seal(&key, &old[..], AAD_PREV)?);
        self.save_stamped(&mut file, &key)?;
        self.key = Some(key);
        self.prev = Some(old);
        self.codes_pk = Some(pk);
        Ok(codes)
    }

    /// Step 2: re-encrypt documents and backups with the new key, then drop
    /// the old key from vault.json. Safe to repeat after an interruption.
    fn finish_key_change(&mut self) -> Result<()> {
        let (Some(key), Some(old)) = (self.key.clone(), self.prev.clone()) else {
            return Ok(());
        };
        self.reencrypt_docs(&old, &key)?;
        let mut file = self.load_vault_file()?;
        self.reseal_backups(&old, &key, &file)?;
        file.prev = None;
        self.save_stamped(&mut file, &key)?;
        self.prev = None;
        Ok(())
    }

    /// Re-encrypt every document still sealed with `old` under `key`.
    fn reencrypt_docs(&self, old: &Key, key: &Key) -> Result<()> {
        let entries = match fs::read_dir(self.dir.join("docs")) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let path = entry?.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let Some(id) = name.strip_suffix(".enc") else { continue };
            if self.doc_path(id).is_err() {
                continue;
            }
            let raw = fs::read(&path)?;
            if decrypt_doc(key, id, &raw).is_ok() {
                continue; // done before an interruption
            }
            // a file neither key opens is damaged; leave it as it is
            let Ok(plain) = decrypt_doc(old, id, &raw) else { continue };
            atomic_write(&path, &encrypt_doc(key, id, &Zeroizing::new(plain))?)?;
        }
        Ok(())
    }

    // ---------- vault data ----------

    pub fn read_vault(&self) -> Result<String> {
        let key = self.key.as_ref().ok_or(Error::Locked)?;
        let file = self.load_vault_file()?;
        let plain = open(key, &file.data, AAD_DATA)?;
        String::from_utf8(plain).map_err(|_| Error::Corrupt)
    }

    pub fn write_vault(&mut self, json: &str) -> Result<()> {
        let key = self.key.clone().ok_or(Error::Locked)?;
        let mut file = self.load_vault_file()?;
        file.data = seal(&key, json.as_bytes(), AAD_DATA)?;
        self.save_stamped(&mut file, &key)
    }

    // ---------- documents ----------

    pub fn add_doc(&self, id: &str, bytes: &[u8]) -> Result<()> {
        let key = self.key.as_ref().ok_or(Error::Locked)?;
        let path = self.doc_path(id)?;
        let out = encrypt_doc(key, id, bytes)?;
        fs::create_dir_all(self.dir.join("docs"))?;
        atomic_write(&path, &out)
    }

    /// Encrypt files from disk as new documents. A file larger than
    /// `max_size` is skipped and named in `too_large`, so one oversized file
    /// does not stop the others (whose encrypted copies would otherwise stay
    /// on disk without a place in the list). Folders are skipped silently.
    /// Any other error stops the batch, as before.
    pub fn add_files(&self, paths: Vec<PathBuf>, max_size: u64, mut new_id: impl FnMut() -> String) -> Result<AddedFiles> {
        self.key.as_ref().ok_or(Error::Locked)?;
        let mut out = AddedFiles::default();
        for path in paths {
            let meta = fs::metadata(&path)?;
            if !meta.is_file() {
                continue;
            }
            if meta.len() > max_size {
                out.too_large.push(path);
                continue;
            }
            let bytes = fs::read(&path)?;
            // it may have grown since the look at its size
            if bytes.len() as u64 > max_size {
                out.too_large.push(path);
                continue;
            }
            let id = new_id();
            self.add_doc(&id, &bytes)?;
            out.added.push(AddedFile { id, path, size: bytes.len() as u64 });
        }
        Ok(out)
    }

    /// Document files in docs/ whose id is not in `known` (the ids of every
    /// listed document, also those in the Papierkorb), e.g. left behind when
    /// a batch stopped half-way. Only files this vault's key opens and that
    /// have not changed for `min_age` are returned: another PC may just have
    /// written one whose list has not arrived yet. Nothing is deleted.
    pub fn unlisted_docs(&self, known: &std::collections::HashSet<String>, min_age: std::time::Duration) -> Result<Vec<FoundDoc>> {
        self.key.as_ref().ok_or(Error::Locked)?;
        let entries = match fs::read_dir(self.dir.join("docs")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let now = std::time::SystemTime::now();
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".enc")) else { continue };
            if known.contains(id) || self.doc_path(id).is_err() {
                continue;
            }
            let settled = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).unwrap_or_default() >= min_age);
            if !settled {
                continue;
            }
            // Anything this key cannot open (another vault, damage) is left alone.
            let Ok(bytes) = self.read_doc(id) else { continue };
            found.push(FoundDoc { id: id.to_string(), size: bytes.len() as u64, ext: guess_ext(&bytes) });
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(found)
    }

    pub fn read_doc(&self, id: &str) -> Result<Vec<u8>> {
        let key = self.key.as_ref().ok_or(Error::Locked)?;
        let raw = fs::read(self.doc_path(id)?)?;
        match (decrypt_doc(key, id, &raw), &self.prev) {
            // during an unfinished key change some files still use the old key
            (Err(_), Some(prev)) => decrypt_doc(prev, id, &raw),
            (result, _) => result,
        }
    }

    pub fn delete_doc(&self, id: &str) -> Result<()> {
        if self.key.is_none() {
            return Err(Error::Locked);
        }
        match fs::remove_file(self.doc_path(id)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    // ---------- internals ----------

    fn vault_path(&self) -> PathBuf {
        self.dir.join("vault.json")
    }

    fn doc_path(&self, id: &str) -> Result<PathBuf> {
        let ok = !id.is_empty()
            && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !ok {
            return Err(Error::InvalidId);
        }
        Ok(self.dir.join("docs").join(format!("{id}.enc")))
    }

    fn load_vault_file(&self) -> Result<VaultFile> {
        let raw = match fs::read(self.vault_path()) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::NotInitialized),
            Err(e) => return Err(e.into()),
        };
        serde_json::from_slice(&raw).map_err(|_| Error::Corrupt)
    }

    /// Seal the next stamp into `file` (whose data is sealed with `key`) and write it.
    fn save_stamped(&mut self, file: &mut VaultFile, key: &Key) -> Result<()> {
        let st = self.stamp.get_or_insert_with(Stamp::fresh);
        st.generation += 1;
        st.stamped = true;
        st.intact = true;
        file.stamp = Some(seal_stamp(key, &st.id, st.generation, &file.data)?);
        let json = serde_json::to_vec(file).map_err(|_| Error::Corrupt)?;
        self.write_with_backup("vault.json", &json)
    }

    fn wrap(&self, key: &Key, secret: &[u8]) -> Result<Slot> {
        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let kek = derive(secret, &salt, self.kdf)?;
        let sealed = seal(&kek, &key[..], AAD_SLOT)?;
        Ok(Slot { salt: B64.encode(salt), nonce: sealed.nonce, ct: sealed.ct, kdf: Some(self.kdf) })
    }

    /// `file_kdf` is used for slots written before each slot stored its own settings.
    fn unwrap_slot(&self, slot: &Slot, secret: &[u8], file_kdf: Kdf) -> Result<Key> {
        let salt = B64.decode(&slot.salt).map_err(|_| Error::Corrupt)?;
        let kdf = slot.kdf.unwrap_or(file_kdf);
        // The settings come from the file: refuse values that would exhaust
        // memory or take minutes, and values far below what the app writes.
        let (lo, hi) = (self.min_kdf, MAX_KDF);
        if kdf.m > hi.m || kdf.t > hi.t || kdf.p > hi.p || kdf.m < lo.m || kdf.t < lo.t || kdf.p < lo.p {
            return Err(Error::Corrupt);
        }
        let kek = derive(secret, &salt, kdf)?;
        open_key(&kek, &Sealed { nonce: slot.nonce.clone(), ct: slot.ct.clone() }, AAD_SLOT)
    }

    /// Bring every backup of this vault up to date: data sealed with `key`
    /// (re-encrypted if it still uses `old`), and the slots and code lock of
    /// `current`, so a replaced password or code cannot open an older copy
    /// either. Pass the same key twice when only the slots changed. Backups of
    /// a different vault (e.g. from before a reset) are left alone; unreadable
    /// ones are removed, as they could still hold old slots.
    fn reseal_backups(&self, old: &Key, key: &Key, current: &VaultFile) -> Result<()> {
        let entries = match fs::read_dir(self.dir.join("backups")) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let path = entry?.path();
            let is_vault = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("vault-") && n.ends_with(".json"));
            if is_vault {
                reseal_backup(&path, old, key, current)?;
            }
        }
        Ok(())
    }

    /// Write `name` atomically. Before the first change of each day, keep the
    /// previous version in backups/ (the newest 14 per file are kept).
    fn write_with_backup(&self, name: &str, bytes: &[u8]) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let target = self.dir.join(name);
        if target.exists() {
            let backups = self.dir.join("backups");
            fs::create_dir_all(&backups)?;
            let day = days_since_epoch();
            let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "bak"));
            let copy = backups.join(format!("{stem}-{day}.{ext}"));
            if !copy.exists() {
                fs::copy(&target, &copy)?;
                prune_backups(&backups, stem, 14);
            }
        }
        atomic_write(&target, bytes)
    }
}

/// Words and patterns too common for a master password, compared after
/// removing everything but letters (so "Passwort123!" counts as "passwort").
/// The last entries are the examples the app itself shows.
const COMMON_WORDS: &[&str] = &[
    "passwort", "password", "kennwort", "geheim", "geheimnis", "masterpasswort", "master", "hallo", "hallihallo",
    "schatz", "schatzi", "liebe", "ichliebedich", "iloveyou", "willkommen", "welcome", "admin", "login", "test",
    "qwertz", "qwertzu", "qwerty", "asdf", "asdfgh", "abc", "abcdef", "sommer", "winter", "herbst", "fruehling",
    "frühling", "januar", "februar", "maerz", "märz", "april", "mai", "juni", "juli", "august", "september",
    "oktober", "november", "dezember", "montag", "sonntag", "fussball", "fußball", "bayern", "schalke", "dortmund",
    "borussia", "hamburg", "berlin", "muenchen", "münchen", "deutschland", "mama", "papa", "oma", "opa", "familie",
    "computer", "internet", "letmein", "monkey", "dragon", "sunshine", "princess", "football", "orga", "organeo",
    "gartenmondkiesel", "gartenmondkiesellaterne",
];

/// Keyboard and alphabet runs; a password inside one of them is refused.
const RUNS: &[&str] = &[
    "01234567890123456789", "98765432109876543210", "abcdefghijklmnopqrstuvwxyz", "zyxwvutsrqponmlkjihgfedcba",
    "qwertzuiopü", "qwertyuiop", "asdfghjklöä", "yxcvbnm", "zxcvbnm", "1q2w3e4r5t6z7u8i9o0p", "1q2w3e4r5t6y7u8i9o0p",
];

/// A master password needs at least 10 characters and must not be one of the
/// most common choices. Only checked when a password is set; existing
/// passwords keep working.
fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < 10 {
        return Err(Error::WeakPassword);
    }
    let lower = password.to_lowercase();
    let mut distinct: Vec<char> = lower.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let letters: String = lower.chars().filter(|c| c.is_alphabetic()).collect();
    let weak = distinct.len() < 5
        || RUNS.iter().any(|run| run.contains(lower.as_str()))
        || COMMON_WORDS.contains(&letters.as_str())
        // mostly digits, like a date or a phone number
        || letters.chars().count() < 3 && password.chars().count() < 16;
    if weak {
        return Err(Error::WeakPassword);
    }
    Ok(())
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new_from_slice(&key[..]).expect("32-byte key")
}

fn random_key() -> Key {
    let mut key: Key = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut key[..]);
    key
}

/// Compare two keys in constant time.
fn same_key(a: &Key, b: &Key) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn derive(secret: &[u8], salt: &[u8], kdf: Kdf) -> Result<Key> {
    let params = Params::new(kdf.m, kdf.t, kdf.p, Some(32)).map_err(|_| Error::Corrupt)?;
    let mut out: Key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(secret, salt, &mut out[..])
        .map_err(|_| Error::Corrupt)?;
    Ok(out)
}

fn seal(key: &Key, plain: &[u8], aad: &[u8]) -> Result<Sealed> {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher(key)
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| Error::Corrupt)?;
    Ok(Sealed { nonce: B64.encode(nonce), ct: B64.encode(ct) })
}

fn open(key: &Key, sealed: &Sealed, aad: &[u8]) -> Result<Vec<u8>> {
    let nonce = B64.decode(&sealed.nonce).map_err(|_| Error::Corrupt)?;
    let ct = B64.decode(&sealed.ct).map_err(|_| Error::Corrupt)?;
    if nonce.len() != 24 {
        return Err(Error::Corrupt);
    }
    cipher(key)
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad })
        .map_err(|_| Error::WrongSecret)
}

/// Open a sealed 32-byte key.
fn open_key(key: &Key, sealed: &Sealed, aad: &[u8]) -> Result<Key> {
    let plain = Zeroizing::new(open(key, sealed, aad)?);
    if plain.len() != 32 {
        return Err(Error::Corrupt);
    }
    let mut out: Key = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(&plain);
    Ok(out)
}

// ---------- code lock ----------

fn public_key(secret: &Key) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(**secret)).to_bytes()
}

/// The key that seals the vault key for the codes: HKDF-SHA256 over the
/// X25519 result, bound to both public keys.
fn lock_kek(shared: &[u8; 32], epk: &[u8; 32], pk: &[u8; 32]) -> Result<Key> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(epk);
    salt[32..].copy_from_slice(pk);
    let mut out: Key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&salt), shared)
        .expand(b"orga-neo code lock v1", &mut out[..])
        .map_err(|_| Error::Corrupt)?;
    Ok(out)
}

/// Seal the vault `key` to the codes' public key `pk` (and `pk` itself with `key`).
fn code_lock(key: &Key, pk: &[u8; 32]) -> Result<CodeLock> {
    let eph = StaticSecret::from(*random_key());
    let epk = PublicKey::from(&eph).to_bytes();
    let shared = eph.diffie_hellman(&PublicKey::from(*pk));
    if !shared.was_contributory() {
        return Err(Error::Corrupt);
    }
    let kek = lock_kek(shared.as_bytes(), &epk, pk)?;
    Ok(CodeLock { pk: seal(key, pk, AAD_CODES_PK)?, epk: B64.encode(epk), key: seal(&kek, &key[..], AAD_CODE_LOCK)? })
}

/// The vault key, from the code secret.
fn open_code_lock(secret: &Key, lock: &CodeLock) -> Result<Key> {
    let sk = StaticSecret::from(**secret);
    let pk = PublicKey::from(&sk).to_bytes();
    let epk: [u8; 32] = B64.decode(&lock.epk).ok().and_then(|v| v.try_into().ok()).ok_or(Error::Corrupt)?;
    let shared = sk.diffie_hellman(&PublicKey::from(epk));
    if !shared.was_contributory() {
        return Err(Error::Corrupt);
    }
    let kek = lock_kek(shared.as_bytes(), &epk, &pk)?;
    open_key(&kek, &lock.key, AAD_CODE_LOCK)
}

/// The codes' public key, checked with the vault key.
fn open_pk(key: &Key, lock: &CodeLock) -> Result<[u8; 32]> {
    let plain = open(key, &lock.pk, AAD_CODES_PK).map_err(|_| Error::Corrupt)?;
    plain.try_into().map_err(|_| Error::Corrupt)
}

// ---------- stamp ----------

fn data_hash(data: &Sealed) -> [u8; 32] {
    Sha256::new().chain_update(data.nonce.as_bytes()).chain_update(b".").chain_update(data.ct.as_bytes()).finalize().into()
}

fn seal_stamp(key: &Key, id: &[u8; 16], generation: u64, data: &Sealed) -> Result<Sealed> {
    let mut plain = Vec::with_capacity(STAMP_LEN);
    plain.extend_from_slice(id);
    plain.extend_from_slice(&generation.to_le_bytes());
    plain.extend_from_slice(&data_hash(data));
    seal(key, &plain, AAD_STAMP)
}

/// Id and counter of `file`'s stamp, if `key` opens it.
fn stamp_parts(key: &Key, file: &VaultFile) -> Option<([u8; 16], u64)> {
    let plain = open(key, file.stamp.as_ref()?, AAD_STAMP).ok()?;
    if plain.len() != STAMP_LEN {
        return None;
    }
    Some((plain[..16].try_into().ok()?, u64::from_le_bytes(plain[16..24].try_into().ok()?)))
}

fn read_stamp(key: &Key, file: &VaultFile) -> Stamp {
    let Some(sealed) = &file.stamp else { return Stamp::fresh() };
    match open(key, sealed, AAD_STAMP) {
        Ok(p) if p.len() == STAMP_LEN => Stamp {
            id: p[..16].try_into().unwrap_or_default(),
            generation: u64::from_le_bytes(p[16..24].try_into().unwrap_or_default()),
            stamped: true,
            intact: p[24..] == data_hash(&file.data),
        },
        _ => Stamp { stamped: true, intact: false, ..Stamp::fresh() },
    }
}

/// One backup for `Store::reseal_backups`.
fn reseal_backup(path: &Path, old: &Key, key: &Key, current: &VaultFile) -> Result<()> {
    let Ok(mut file) = serde_json::from_slice::<VaultFile>(&fs::read(path)?) else {
        fs::remove_file(path)?;
        return Ok(());
    };
    // the backup keeps its own place in the write count
    let stamp = [old, key].into_iter().find_map(|k| stamp_parts(k, &file));
    if let Ok(plain) = open(old, &file.data, AAD_DATA) {
        if !same_key(old, key) {
            file.data = seal(key, &Zeroizing::new(plain), AAD_DATA)?;
        }
    } else if open(key, &file.data, AAD_DATA).is_err() {
        return Ok(()); // a different vault
    }
    file.version = current.version;
    file.slots = current.slots.clone();
    file.code_lock = current.code_lock.clone();
    file.prev = None;
    file.stamp = match stamp {
        Some((id, generation)) => Some(seal_stamp(key, &id, generation, &file.data)?),
        None => None,
    };
    let json = serde_json::to_vec(&file).map_err(|_| Error::Corrupt)?;
    atomic_write(path, &json)
}

// ---------- documents ----------

/// A document file: magic, nonce, ciphertext. The id is authenticated, so
/// files cannot be swapped.
fn encrypt_doc(key: &Key, id: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher(key)
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: bytes, aad: id.as_bytes() })
        .map_err(|_| Error::Corrupt)?;
    let mut out = Vec::with_capacity(DOC_MAGIC.len() + 24 + ct.len());
    out.extend_from_slice(DOC_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt_doc(key: &Key, id: &str, raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() < DOC_MAGIC.len() + 24 || &raw[..DOC_MAGIC.len()] != DOC_MAGIC {
        return Err(Error::Corrupt);
    }
    let (nonce, ct) = raw[DOC_MAGIC.len()..].split_at(24);
    cipher(key)
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad: id.as_bytes() })
        .map_err(|_| Error::Corrupt)
}

/// 20 random characters in four groups, e.g. `K7QWM-2HXPA-9RTBE-VN4CD`.
fn new_code() -> String {
    let mut out = String::with_capacity(23);
    let mut produced = 0;
    while produced < 20 {
        let mut b = [0u8; 1];
        OsRng.fill_bytes(&mut b);
        // rejection sampling keeps the distribution uniform
        let limit = 256 - (256 % CODE_ALPHABET.len());
        if (b[0] as usize) >= limit {
            continue;
        }
        if produced > 0 && produced % 5 == 0 {
            out.push('-');
        }
        out.push(CODE_ALPHABET[b[0] as usize % CODE_ALPHABET.len()] as char);
        produced += 1;
    }
    out
}

/// Codes are typed in by hand: ignore case, spaces and dashes.
fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    retry_io(RENAME_PAUSES_MS, is_sharing_error, || fs::rename(&tmp, path))?;
    // Make the rename itself survive a power cut. (Windows has no handle for
    // folders here; NTFS logs the rename.)
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Pauses between tries of the final rename. On Windows, OneDrive or a virus
/// scanner can hold the target for a moment; about two seconds in all.
const RENAME_PAUSES_MS: &[u64] = &[50, 100, 250, 500, 1000];

/// Run `op`, and again after each pause while it fails with an error that
/// `transient` calls passing. Any other error is returned at once.
fn retry_io<T>(pauses_ms: &[u64], transient: fn(&std::io::Error) -> bool, mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut pauses = pauses_ms.iter();
    loop {
        match op() {
            Err(e) if transient(&e) => match pauses.next() {
                Some(ms) => std::thread::sleep(std::time::Duration::from_millis(*ms)),
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// A file another program holds open right now (Windows only): access
/// denied, sharing violation, lock violation.
fn is_sharing_error(e: &std::io::Error) -> bool {
    cfg!(windows) && e.raw_os_error().is_some_and(is_windows_sharing_code)
}

fn is_windows_sharing_code(code: i32) -> bool {
    matches!(code, 5 | 32 | 33)
}

/// Copy a file or folder tree, checking each file's size. A missing source is skipped.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = match fs::metadata(from) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if fs::copy(from, to)? != meta.len() || fs::metadata(to)?.len() != meta.len() {
        return Err(std::io::Error::other("copy incomplete"));
    }
    Ok(())
}

fn remove_entry(path: &Path) -> std::io::Result<()> {
    match fs::metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// An absolute, symlink-free form of `path`, also when its last parts do not exist yet.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut base = path.to_path_buf();
    loop {
        if let Ok(real) = base.canonicalize() {
            return rest.iter().rev().fold(real, |p, part| p.join(part));
        }
        match (base.file_name().map(|n| n.to_owned()), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                base = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn days_since_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0)
}

/// `path` for the log, with the user's home folder shortened to `~`: the
/// home folder carries the Windows user name, which must not be logged.
/// Parts are compared ignoring case on Windows, where C:\Users\Name and
/// c:\users\name are the same folder.
pub fn path_for_log(path: &Path, home: Option<&Path>) -> String {
    let same = |a: &std::ffi::OsStr, b: &std::ffi::OsStr| {
        if cfg!(windows) {
            a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
        } else {
            a == b
        }
    };
    if let Some(home) = home.filter(|h| h.components().count() > 1) {
        let mut parts = path.components();
        if home.components().all(|h| parts.next().is_some_and(|p| same(h.as_os_str(), p.as_os_str()))) {
            let rest = parts.as_path();
            return if rest.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display())
            };
        }
    }
    path.display().to_string()
}

/// The warning an unlock gives about the vault's stamp: "vault_mixed" when
/// its parts do not belong together, "vault_older" when it is older than
/// the one this computer last saw for the folder (`seen`: vault id and
/// write counter), else None.
pub fn stamp_warning(st: &StampInfo, seen: Option<(&str, u64)>) -> Option<&'static str> {
    if !st.intact {
        return Some("vault_mixed");
    }
    match seen {
        Some((vault, generation)) if st.stamped && vault == st.vault_id && st.generation < generation => Some("vault_older"),
        // stamped before, unstamped now: an older copy, or rewritten by an older version
        Some(_) if !st.stamped => Some("vault_older"),
        _ => None,
    }
}

/// Seconds since 1970 (0 for a clock before that).
fn unix_secs(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A file extension for document content, from its first bytes.
fn guess_ext(bytes: &[u8]) -> &'static str {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    if bytes.starts_with(b"%PDF") {
        "pdf"
    } else if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if bytes.starts_with(b"PK\x03\x04") {
        if has(b"word/") {
            "docx"
        } else if has(b"xl/") {
            "xlsx"
        } else if has(b"ppt/") {
            "pptx"
        } else {
            "zip"
        }
    } else if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        "txt"
    } else {
        "bin"
    }
}

/// The day number of a daily copy of open.json (`open-<day>.json`), with its path.
fn open_backup_day(path: &Path) -> Option<(u64, PathBuf)> {
    let name = path.file_name()?.to_str()?;
    let day = name.strip_prefix("open-")?.strip_suffix(".json")?.parse().ok()?;
    Some((day, path.to_path_buf()))
}

/// Whether `bytes` is open data the app can load: a JSON object whose lists
/// are lists. The app fills in everything else that is missing.
fn is_open_data(bytes: &[u8]) -> bool {
    let Ok(serde_json::Value::Object(root)) = serde_json::from_slice(bytes) else { return false };
    let list_or_missing = |v: Option<&serde_json::Value>| v.is_none_or(|v| v.is_array());
    let settings_ok = match root.get("settings") {
        None => true,
        Some(serde_json::Value::Object(s)) => list_or_missing(s.get("categories")) && list_or_missing(s.get("tiles")),
        Some(_) => false,
    };
    settings_ok
        && ["events", "contacts", "notes"].iter().all(|k| list_or_missing(root.get(*k)))
        && root.get("done").is_none_or(|v| v.is_object())
}

fn prune_backups(dir: &Path, stem: &str, keep: usize) {
    let prefix = format!("{stem}-");
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut names: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix)))
        .collect();
    names.sort();
    if names.len() > keep {
        for old in &names[..names.len() - keep] {
            let _ = fs::remove_file(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: Kdf = Kdf { m: 64, t: 1, p: 1 };
    const PW: &str = "Tanne-Kompass-Regen-47";

    fn store(dir: &Path) -> Store {
        Store::with_kdf(dir, FAST)
    }

    #[test]
    fn vault_round_trip_survives_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        assert!(!s.is_initialized());
        s.create_vault(PW).unwrap();
        s.write_vault(r#"{"passwords":[{"name":"Bank","pw":"geheim"}],"docs":[]}"#).unwrap();

        let mut again = store(tmp.path());
        assert!(again.is_initialized());
        assert!(matches!(again.read_vault(), Err(Error::Locked)));
        again.unlock(PW).unwrap();
        assert!(again.read_vault().unwrap().contains("geheim"));
    }

    #[test]
    fn wrong_password_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.lock();
        assert!(matches!(s.unlock("falsches-passwort"), Err(Error::WrongSecret)));
        assert!(!s.is_unlocked());
    }

    #[test]
    fn short_password_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        assert!(matches!(s.create_vault("kurz"), Err(Error::WeakPassword)));
        assert!(!s.is_initialized());
    }

    #[test]
    fn both_codes_open_the_vault_however_they_are_typed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        let codes = s.create_vault(PW).unwrap();
        assert_eq!(codes.recovery.len(), 23);
        assert_ne!(codes.recovery, codes.emergency);

        s.lock();
        s.unlock_with_code(&codes.recovery).unwrap();
        s.lock();
        s.unlock_with_code(&codes.emergency.to_lowercase().replace('-', " ")).unwrap();
        s.lock();
        assert!(matches!(s.unlock_with_code("AAAAA-AAAAA-AAAAA-AAAAA"), Err(Error::WrongSecret)));
    }

    #[test]
    fn changing_password_keeps_data_and_codes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        let codes = s.create_vault(PW).unwrap();
        s.write_vault(r#"{"x":1}"#).unwrap();
        assert!(s.change_password(PW, "Neues-Passwort-2026").unwrap(), "key replaced");
        s.lock();
        assert!(matches!(s.unlock(PW), Err(Error::WrongSecret)));
        s.unlock("Neues-Passwort-2026").unwrap();
        assert_eq!(s.read_vault().unwrap(), r#"{"x":1}"#);
        s.lock();
        s.unlock_with_code(&codes.recovery).unwrap();
    }

    #[test]
    fn new_codes_invalidate_old_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        let old = s.create_vault(PW).unwrap();
        let new = s.new_codes(PW).unwrap();
        s.lock();
        assert!(matches!(s.unlock_with_code(&old.recovery), Err(Error::WrongSecret)));
        s.unlock_with_code(&new.emergency).unwrap();
    }

    #[test]
    fn an_oversized_file_is_skipped_and_the_others_are_added() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        let file = |name: &str, len: usize| {
            let p = src.path().join(name);
            fs::write(&p, vec![b'x'; len]).unwrap();
            p
        };
        let paths = vec![file("a.pdf", 10), file("gross.mov", 101), src.path().to_path_buf(), file("b.pdf", 100)];
        let mut n = 0;
        let r = s
            .add_files(paths, 100, || {
                n += 1;
                format!("id{n}")
            })
            .unwrap();
        let ids: Vec<_> = r.added.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["id1", "id2"], "the files before and after the large one");
        assert_eq!(r.added[1].path, src.path().join("b.pdf"));
        assert_eq!(r.added[1].size, 100);
        assert_eq!(r.too_large, [src.path().join("gross.mov")]);
        assert_eq!(s.read_doc("id2").unwrap(), vec![b'x'; 100]);
        // nothing on disk for the skipped file
        assert_eq!(fs::read_dir(tmp.path().join("docs")).unwrap().count(), 2);
    }

    #[test]
    fn adding_files_needs_an_open_vault_and_stops_on_a_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        assert!(matches!(s.add_files(vec![], 1, || "x".into()), Err(Error::Locked)));
        s.create_vault(PW).unwrap();
        let r = s.add_files(vec![tmp.path().join("fehlt.pdf")], 100, || "x".into());
        assert!(matches!(r, Err(Error::Io(_))));
    }

    #[test]
    fn unlisted_documents_are_found_but_never_touched() {
        use std::collections::HashSet;
        use std::time::Duration;
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.add_doc("listed", b"%PDF-1.4 bekannt").unwrap();
        s.add_doc("lost1", b"%PDF-1.4 verloren").unwrap();
        s.add_doc("lost2", b"Einkaufsliste").unwrap();
        // a file of another vault, damage, a half-written save, a stray name
        let other = tempfile::tempdir().unwrap();
        let mut o = store(other.path());
        o.create_vault(PW).unwrap();
        o.add_doc("fremd", b"fremd").unwrap();
        fs::copy(other.path().join("docs/fremd.enc"), tmp.path().join("docs/fremd.enc")).unwrap();
        fs::write(tmp.path().join("docs/kaputt.enc"), b"ONEO1 kaputt").unwrap();
        fs::write(tmp.path().join("docs/lost3.tmp"), b"halb").unwrap();
        fs::write(tmp.path().join("docs/Gross.enc"), b"x").unwrap();
        let before: Vec<_> = fs::read_dir(tmp.path().join("docs")).unwrap().map(|e| e.unwrap().file_name()).collect();

        let known: HashSet<String> = ["listed".to_string()].into();
        let found = s.unlisted_docs(&known, Duration::ZERO).unwrap();
        assert_eq!(
            found,
            [FoundDoc { id: "lost1".into(), size: 17, ext: "pdf" }, FoundDoc { id: "lost2".into(), size: 13, ext: "txt" }]
        );
        // just written: maybe another PC's, whose list is still on its way
        assert!(s.unlisted_docs(&known, Duration::from_secs(3600)).unwrap().is_empty());
        // nothing was deleted or changed
        let after: Vec<_> = fs::read_dir(tmp.path().join("docs")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(before.len(), after.len());
        // locked: no answer; no docs folder: nothing found
        s.lock();
        assert!(matches!(s.unlisted_docs(&known, Duration::ZERO), Err(Error::Locked)));
        let empty = tempfile::tempdir().unwrap();
        let mut e = store(empty.path());
        e.create_vault(PW).unwrap();
        assert!(e.unlisted_docs(&known, Duration::ZERO).unwrap().is_empty());
    }

    #[test]
    fn found_documents_get_a_type_from_their_content() {
        assert_eq!(guess_ext(b"%PDF-1.7"), "pdf");
        assert_eq!(guess_ext(b"\x89PNG\r\n"), "png");
        assert_eq!(guess_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), "jpg");
        assert_eq!(guess_ext(b"PK\x03\x04....word/document.xml"), "docx");
        assert_eq!(guess_ext(b"PK\x03\x04....xl/workbook.xml"), "xlsx");
        assert_eq!(guess_ext(b"PK\x03\x04...."), "zip");
        assert_eq!(guess_ext("Grüße".as_bytes()), "txt");
        assert_eq!(guess_ext(&[0, 1, 2, 0xFE]), "bin");
    }

    #[test]
    fn documents_round_trip_and_are_not_stored_in_clear() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        let content = b"Personalausweis Scan 0123456789".repeat(1000);
        s.add_doc("abc123", &content).unwrap();

        let on_disk = fs::read(tmp.path().join("docs/abc123.enc")).unwrap();
        assert!(!on_disk.windows(15).any(|w| w == b"Personalausweis"));
        assert_eq!(s.read_doc("abc123").unwrap(), content);

        s.lock();
        assert!(matches!(s.read_doc("abc123"), Err(Error::Locked)));
        s.unlock(PW).unwrap();
        s.delete_doc("abc123").unwrap();
        assert!(s.read_doc("abc123").is_err());
    }

    #[test]
    fn tampered_or_swapped_documents_are_detected() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.add_doc("one", b"erstes Dokument").unwrap();
        s.add_doc("two", b"zweites Dokument").unwrap();

        // swapping two files must fail, because the id is authenticated
        fs::copy(tmp.path().join("docs/one.enc"), tmp.path().join("docs/two.enc")).unwrap();
        assert!(matches!(s.read_doc("two"), Err(Error::Corrupt)));

        let p = tmp.path().join("docs/one.enc");
        let mut raw = fs::read(&p).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        fs::write(&p, raw).unwrap();
        assert!(matches!(s.read_doc("one"), Err(Error::Corrupt)));
    }

    #[test]
    fn document_ids_cannot_escape_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        for bad in ["../evil", "a/b", "", "A1", "x.enc"] {
            assert!(matches!(s.add_doc(bad, b"x"), Err(Error::InvalidId)), "{bad}");
        }
    }

    #[test]
    fn vault_file_contains_no_plaintext() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.write_vault(r#"{"passwords":[{"pw":"SuperGeheim99"}]}"#).unwrap();
        let raw = fs::read_to_string(tmp.path().join("vault.json")).unwrap();
        assert!(!raw.contains("SuperGeheim99"));
        assert!(!raw.contains(PW));
    }

    #[test]
    fn open_data_round_trip_and_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        assert_eq!(s.read_open().unwrap(), "");
        s.write_open(r#"{"v":1}"#).unwrap();
        s.write_open(r#"{"v":2}"#).unwrap();
        assert_eq!(s.read_open().unwrap(), r#"{"v":2}"#);
        let backups: Vec<_> = fs::read_dir(tmp.path().join("backups")).unwrap().collect();
        assert_eq!(backups.len(), 1, "one backup per file per day");
    }

    #[test]
    fn a_held_file_is_tried_again_and_other_errors_are_not() {
        use std::io::{Error, ErrorKind};
        let busy = |e: &Error| e.kind() == ErrorKind::PermissionDenied;
        // free again on the third try
        let mut tries = 0;
        let r = retry_io(&[1, 1, 1], busy, || {
            tries += 1;
            if tries < 3 { Err(Error::from(ErrorKind::PermissionDenied)) } else { Ok(tries) }
        });
        assert_eq!(r.unwrap(), 3);
        // held for good: all pauses used, then the error
        let mut tries = 0;
        let r: std::io::Result<()> = retry_io(&[1, 1], busy, || {
            tries += 1;
            Err(Error::from(ErrorKind::PermissionDenied))
        });
        assert_eq!(r.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(tries, 3);
        // anything else: no second try
        let mut tries = 0;
        let r: std::io::Result<()> = retry_io(&[1, 1], busy, || {
            tries += 1;
            Err(Error::from(ErrorKind::NotFound))
        });
        assert!(r.is_err());
        assert_eq!(tries, 1);
    }

    #[test]
    fn only_sharing_errors_count_as_a_held_file() {
        assert!(is_windows_sharing_code(5) && is_windows_sharing_code(32) && is_windows_sharing_code(33));
        assert!(!is_windows_sharing_code(2) && !is_windows_sharing_code(112));
        // elsewhere nothing is retried: a failed rename there is not a passing lock
        if !cfg!(windows) {
            assert!(!is_sharing_error(&std::io::Error::from_raw_os_error(13)));
        }
    }

    #[test]
    fn logged_paths_hide_the_home_folder() {
        let home = Path::new("/home/erika");
        let inside = home.join("Documents").join("Orga-Neo");
        assert_eq!(path_for_log(&inside, Some(home)), format!("~{0}Documents{0}Orga-Neo", std::path::MAIN_SEPARATOR));
        assert_eq!(path_for_log(Path::new("/home/erika"), Some(home)), "~");
        // a folder elsewhere stays as it is
        assert_eq!(path_for_log(Path::new("/media/usb/Orga-Neo"), Some(home)), "/media/usb/Orga-Neo");
        // a name that merely starts like the home folder is not inside it
        assert_eq!(path_for_log(Path::new("/home/erikas-mann/Orga"), Some(home)), "/home/erikas-mann/Orga");
        // no home folder known, or a root as home: nothing is shortened
        assert_eq!(path_for_log(Path::new("/home/erika/x"), None), "/home/erika/x");
        assert_eq!(path_for_log(Path::new("/x"), Some(Path::new("/"))), "/x");
    }

    /// A data folder whose open.json is `current`, with the given daily copies.
    fn open_with_copies(current: &str, copies: &[(u64, &str)]) -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("backups")).unwrap();
        fs::write(tmp.path().join("open.json"), current).unwrap();
        for (day, text) in copies {
            fs::write(tmp.path().join("backups").join(format!("open-{day}.json")), text).unwrap();
        }
        let s = store(tmp.path());
        (tmp, s)
    }

    fn damaged_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir.join("backups"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with("damaged-open-"))
            .collect()
    }

    #[test]
    fn restoring_takes_the_newest_usable_copy_and_keeps_the_damaged_file() {
        let good = r#"{"version":1,"events":[{"id":"a"}],"contacts":[],"notes":[],"done":{}}"#;
        let (tmp, s) = open_with_copies(
            "{\"events\":[{\"id\":\"a\"",
            &[
                (20001, r#"{"events":[]}"#),
                (20002, good),
                // newer copies that cannot be used: cut off, and lists that are not lists
                (20003, "{\"events\":[{\"id\":\"a\""),
                (20004, r#"{"events":{},"contacts":[]}"#),
                (20005, r#"{"settings":{"tiles":"cal"}}"#),
            ],
        );
        assert!(s.restore_open().unwrap());
        assert_eq!(s.read_open().unwrap(), good);
        let damaged = damaged_files(tmp.path());
        assert_eq!(damaged.len(), 1, "the unreadable file is kept");
        assert_eq!(fs::read_to_string(&damaged[0]).unwrap(), "{\"events\":[{\"id\":\"a\"");
        // the daily copies are untouched
        assert_eq!(fs::read_to_string(tmp.path().join("backups/open-20002.json")).unwrap(), good);
    }

    #[test]
    fn restoring_skips_a_copy_equal_to_the_current_file() {
        let same = r#"{"events":[]}"#;
        let older = r#"{"events":[],"notes":[]}"#;
        let (_tmp, s) = open_with_copies(same, &[(20001, older), (20002, same)]);
        assert!(s.restore_open().unwrap());
        assert_eq!(s.read_open().unwrap(), older);
    }

    #[test]
    fn restoring_without_a_usable_copy_changes_nothing() {
        let (tmp, s) = open_with_copies("not json", &[(20001, "also not json"), (20002, "[1,2]")]);
        assert!(!s.restore_open().unwrap());
        assert_eq!(s.read_open().unwrap(), "not json");
        assert!(damaged_files(tmp.path()).is_empty());
        // no backups folder at all
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("open.json"), "not json").unwrap();
        assert!(!store(tmp.path()).restore_open().unwrap());
    }

    #[test]
    fn setting_open_aside_keeps_the_file_and_starts_empty() {
        let (tmp, s) = open_with_copies("not json", &[(20001, r#"{"events":[]}"#)]);
        let aside = s.set_open_aside().unwrap().expect("there was a file");
        assert_eq!(fs::read_to_string(aside).unwrap(), "not json");
        assert_eq!(s.read_open().unwrap(), "", "the app starts without open data");
        assert!(tmp.path().join("backups/open-20001.json").exists());
        assert_eq!(s.set_open_aside().unwrap(), None, "nothing left to move");
        // a later save does not prune or overwrite the damaged file
        s.write_open(r#"{"v":1}"#).unwrap();
        assert_eq!(damaged_files(tmp.path()).len(), 1);
    }

    /// Open a copy of `backup` as if it were the live vault.
    fn store_from_backup(backup: &Path) -> (tempfile::TempDir, Store) {
        let tmp = tempfile::tempdir().unwrap();
        fs::copy(backup, tmp.path().join("vault.json")).unwrap();
        let s = store(tmp.path());
        (tmp, s)
    }

    fn vault_backup(dir: &Path) -> PathBuf {
        fs::read_dir(dir.join("backups"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.file_name().unwrap().to_str().unwrap().starts_with("vault-"))
            .expect("a vault backup")
    }

    /// A copy of `vault.json` as an attacker might keep it, with the data
    /// part swapped for `data_from`'s: what would the old slots open?
    fn old_slots_with_data(old_copy: &[u8], data_from: &Path) -> (tempfile::TempDir, Store) {
        let mut v: serde_json::Value = serde_json::from_slice(old_copy).unwrap();
        let cur: serde_json::Value = serde_json::from_slice(&fs::read(data_from).unwrap()).unwrap();
        v["data"] = cur["data"].clone();
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("vault.json"), serde_json::to_vec(&v).unwrap()).unwrap();
        let s = store(tmp.path());
        (tmp, s)
    }

    enum Secret<'a> {
        Password(&'a str),
        Code(&'a str),
    }

    /// The vault key an attacker gets from an old copy of vault.json and an old secret.
    fn old_copy_key(old_copy: &[u8], secret: Secret) -> Key {
        let file: VaultFile = serde_json::from_slice(old_copy).unwrap();
        let s = store(Path::new("."));
        match secret {
            Secret::Password(pw) => s.unwrap_slot(&file.slots.password, pw.as_bytes(), file.kdf).unwrap(),
            Secret::Code(code) => s.key_from_code(&file, &normalize_code(code)).unwrap(),
        }
    }

    /// `key` opens neither the data in `dir`'s vault.json nor any of its documents.
    fn old_key_reads_nothing(key: &Key, dir: &Path) -> bool {
        let file: VaultFile = serde_json::from_slice(&fs::read(dir.join("vault.json")).unwrap()).unwrap();
        let docs = fs::read_dir(dir.join("docs")).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>();
        assert!(!docs.is_empty());
        open(key, &file.data, AAD_DATA).is_err()
            && docs.iter().all(|p| {
                let id = p.file_stem().unwrap().to_str().unwrap();
                decrypt_doc(key, id, &fs::read(p).unwrap()).is_err()
            })
    }

    #[test]
    fn new_codes_need_the_master_password() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, codes) = filled_store(tmp.path());
        assert!(matches!(s.new_codes("falsches-Passwort"), Err(Error::WrongSecret)));
        s.lock();
        s.unlock_with_code(&codes.recovery).unwrap();
        assert_eq!(s.read_doc("abc").unwrap(), b"Dokument");
    }

    #[test]
    fn new_codes_replace_the_key_so_old_copies_cannot_read_new_data() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, old) = filled_store(tmp.path());
        let old_copy = fs::read(tmp.path().join("vault.json")).unwrap();
        let old_doc = fs::read(tmp.path().join("docs/abc.enc")).unwrap();
        let new = s.new_codes(PW).unwrap();
        s.write_vault(r#"{"neu":true}"#).unwrap();

        // the current vault opens with the password and the new codes only
        let raw = fs::read_to_string(tmp.path().join("vault.json")).unwrap();
        assert!(!raw.contains("prev"), "key change finished");
        assert_ne!(fs::read(tmp.path().join("docs/abc.enc")).unwrap(), old_doc, "document re-encrypted");
        let mut again = store(tmp.path());
        assert!(matches!(again.unlock_with_code(&old.recovery), Err(Error::WrongSecret)));
        again.unlock_with_code(&new.emergency).unwrap();
        assert_eq!(again.read_doc("abc").unwrap(), b"Dokument");
        again.lock();
        again.unlock(PW).unwrap();
        assert_eq!(again.read_vault().unwrap(), r#"{"neu":true}"#);

        // the old copy still gives a key with the old code, but it opens neither today's data nor documents
        let (_t, mut b) = old_slots_with_data(&old_copy, &tmp.path().join("vault.json"));
        assert!(matches!(b.unlock_with_code(&old.recovery), Err(Error::WrongSecret)));
        let old_key = old_copy_key(&old_copy, Secret::Code(&old.recovery));
        assert!(old_key_reads_nothing(&old_key, tmp.path()));
    }

    #[test]
    fn a_key_change_re_encrypts_the_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, old) = filled_store(tmp.path());
        let old_copy = fs::read(tmp.path().join("vault.json")).unwrap();
        let new = s.new_codes(PW).unwrap();

        let backup = vault_backup(tmp.path());
        let (_t, mut b) = store_from_backup(&backup);
        assert!(matches!(b.unlock_with_code(&old.recovery), Err(Error::WrongSecret)));
        b.unlock_with_code(&new.recovery).unwrap();
        assert!(b.read_vault().is_ok(), "backed-up data stays readable");
        // and the old key does not open the backed-up data any more
        let (_t2, mut o) = old_slots_with_data(&old_copy, &backup);
        assert!(matches!(o.unlock(PW), Err(Error::WrongSecret)));
        let file: VaultFile = serde_json::from_slice(&fs::read(&backup).unwrap()).unwrap();
        assert!(open(&old_copy_key(&old_copy, Secret::Password(PW)), &file.data, AAD_DATA).is_err());
    }

    #[test]
    fn an_interrupted_key_change_is_finished_at_the_next_unlock() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, _) = filled_store(tmp.path());
        let codes = s.start_key_change(PW, true).unwrap().unwrap(); // as if the app stopped right here
        assert_eq!(s.read_doc("abc").unwrap(), b"Dokument", "old-key documents stay readable");
        s.add_doc("neu", b"Neues Dokument").unwrap();
        drop(s);

        let mut again = store(tmp.path());
        again.unlock_with_code(&codes.emergency).unwrap();
        assert!(again.prev.is_none());
        assert!(!fs::read_to_string(tmp.path().join("vault.json")).unwrap().contains("prev"));
        assert_eq!(again.read_doc("abc").unwrap(), b"Dokument");
        assert_eq!(again.read_doc("neu").unwrap(), b"Neues Dokument");
        assert_eq!(again.read_vault().unwrap(), r#"{"passwords":[{"pw":"x"}]}"#);
    }

    #[test]
    fn password_and_codes_can_change_together() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, old) = filled_store(tmp.path());
        let new = s.change_password_and_codes(PW, "Neues-Passwort-2026").unwrap();
        assert!(matches!(s.change_password_and_codes("Neues-Passwort-2026", "kurz"), Err(Error::WeakPassword)));
        s.lock();
        assert!(matches!(s.unlock(PW), Err(Error::WrongSecret)));
        assert!(matches!(s.unlock_with_code(&old.emergency), Err(Error::WrongSecret)));
        s.unlock_with_code(&new.recovery).unwrap();
        s.lock();
        s.unlock("Neues-Passwort-2026").unwrap();
        assert_eq!(s.read_doc("abc").unwrap(), b"Dokument");
    }

    #[test]
    fn old_password_and_codes_do_not_open_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        let old = s.create_vault(PW).unwrap();
        // the first write of the day keeps a backup (with the old slots)
        s.write_vault(r#"{"v":1}"#).unwrap();
        s.change_password(PW, "Neues-Passwort-2026").unwrap();
        let new = s.new_codes("Neues-Passwort-2026").unwrap();

        let (_t, mut b) = store_from_backup(&vault_backup(tmp.path()));
        assert!(matches!(b.unlock(PW), Err(Error::WrongSecret)));
        assert!(matches!(b.unlock_with_code(&old.recovery), Err(Error::WrongSecret)));
        assert!(matches!(b.unlock_with_code(&old.emergency), Err(Error::WrongSecret)));
        b.unlock("Neues-Passwort-2026").unwrap();
        assert_eq!(b.read_vault().unwrap(), r#"{"passwords":[],"docs":[]}"#, "backed-up data stays readable");
        b.lock();
        b.unlock_with_code(&new.emergency).unwrap();
    }

    #[test]
    fn backups_of_an_earlier_vault_are_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.write_vault(r#"{"alt":true}"#).unwrap();
        // start over with a new vault, as after a reset
        fs::remove_file(tmp.path().join("vault.json")).unwrap();
        let mut s = store(tmp.path());
        s.create_vault("Ganz-anderes-Passwort").unwrap();
        s.change_password("Ganz-anderes-Passwort", "Noch-ein-Passwort-1").unwrap();

        let (_t, mut b) = store_from_backup(&vault_backup(tmp.path()));
        b.unlock(PW).unwrap();
        assert_eq!(b.read_vault().unwrap(), r#"{"passwords":[],"docs":[]}"#);
    }

    #[test]
    fn raised_kdf_settings_do_not_lock_anyone_out() {
        let tmp = tempfile::tempdir().unwrap();
        let codes = store(tmp.path()).create_vault(PW).unwrap();
        // a later version with stronger defaults changes the password
        let stronger = Kdf { m: 128, t: 2, p: 1 };
        let mut s = Store::with_kdf(tmp.path(), stronger);
        s.unlock(PW).unwrap();
        s.change_password(PW, "Neues-Passwort-2026").unwrap();

        let mut again = Store::with_kdf(tmp.path(), stronger);
        again.unlock("Neues-Passwort-2026").unwrap();
        again.lock();
        again.unlock_with_code(&codes.recovery).unwrap();
    }

    #[test]
    fn vault_files_without_slot_settings_still_open() {
        let tmp = tempfile::tempdir().unwrap();
        let codes = store(tmp.path()).create_vault(PW).unwrap();
        // strip the per-slot settings, as in files written before 0.2
        let path = tmp.path().join("vault.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for slot in ["password", "recovery", "emergency"] {
            v["slots"][slot].as_object_mut().unwrap().remove("kdf");
        }
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();

        let mut s = store(tmp.path());
        s.unlock(PW).unwrap();
        s.lock();
        s.unlock_with_code(&codes.emergency).unwrap();
    }

    #[test]
    fn absurd_kdf_settings_in_the_file_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        store(tmp.path()).create_vault(PW).unwrap();
        let path = tmp.path().join("vault.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        // 4 TiB would exhaust memory long before failing on its own
        v["slots"]["password"]["kdf"]["m"] = serde_json::json!(u32::MAX);
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(store(tmp.path()).unlock(PW), Err(Error::Corrupt)));
    }

    fn filled_store(dir: &Path) -> (Store, Codes) {
        let mut s = store(dir);
        let codes = s.create_vault(PW).unwrap();
        s.write_open(r#"{"v":1}"#).unwrap();
        s.write_vault(r#"{"passwords":[{"pw":"x"}]}"#).unwrap();
        s.add_doc("abc", b"Dokument").unwrap();
        (s, codes)
    }

    #[test]
    fn moving_takes_everything_and_clears_the_old_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("alt");
        let new = tmp.path().join("usb").join("Orga-Neo");
        let (mut s, codes) = filled_store(&old);
        let mut committed = false;
        s.move_to(&new, || {
            committed = true;
            Ok(())
        })
        .unwrap();
        assert!(committed);
        assert_eq!(s.dir(), new);
        assert!(!old.exists(), "old folder removed");
        assert_eq!(s.read_doc("abc").unwrap(), b"Dokument", "still unlocked");

        let mut again = store(&new);
        assert_eq!(again.read_open().unwrap(), r#"{"v":1}"#);
        again.unlock_with_code(&codes.recovery).unwrap();
        assert!(again.read_vault().unwrap().contains("pw"));
        assert!(new.join("backups").read_dir().unwrap().count() > 0);
    }

    #[test]
    fn a_failed_commit_leaves_the_old_folder_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("alt");
        let new = tmp.path().join("neu");
        let (mut s, _) = filled_store(&old);
        let err = s.move_to(&new, || Err(std::io::Error::other("no config")));
        assert!(matches!(err, Err(Error::Io(_))));
        assert_eq!(s.dir(), old);
        assert!(Store::has_data(&old) && old.join("docs/abc.enc").exists());
        assert!(!Store::has_data(&new), "partial copies removed");
        s.unlock(PW).unwrap();
        assert!(s.read_vault().unwrap().contains("pw"));
    }

    #[test]
    fn moving_refuses_unsafe_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("alt");
        let (mut s, _) = filled_store(&old);
        let other = tmp.path().join("andere");
        store(&other).write_open("{}").unwrap();
        let ok = || Ok(());
        assert!(matches!(s.move_to(&old, ok), Err(Error::SameFolder)));
        assert!(matches!(s.move_to(&old.join("docs/x"), ok), Err(Error::InsideCurrent)));
        assert!(matches!(s.move_to(&other, ok), Err(Error::TargetHasData)));
        assert!(Store::has_data(&old));
    }

    #[test]
    fn a_backup_opens_on_its_own_and_keeps_the_original() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("daten");
        let copy = tmp.path().join("usb").join("Orga-Neo-Sicherung");
        let (s, codes) = filled_store(&data);
        s.backup_to(&copy).unwrap();
        assert_eq!(s.dir(), data, "still working on the original");
        assert!(Store::has_data(&data) && data.join("docs/abc.enc").exists());

        let mut restored = store(&copy);
        assert_eq!(restored.read_open().unwrap(), r#"{"v":1}"#);
        assert!(matches!(restored.read_doc("abc"), Err(Error::Locked)));
        restored.unlock(PW).unwrap();
        assert_eq!(restored.read_doc("abc").unwrap(), b"Dokument");
        restored.lock();
        restored.unlock_with_code(&codes.emergency).unwrap();
        assert!(restored.read_vault().unwrap().contains("pw"));
    }

    #[test]
    fn a_backup_refuses_unsafe_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("daten");
        let (s, _) = filled_store(&data);
        assert!(matches!(s.backup_to(&data), Err(Error::InsideCurrent)));
        assert!(matches!(s.backup_to(&data.join("sicherung")), Err(Error::InsideCurrent)));
        let used = tmp.path().join("belegt");
        fs::create_dir_all(&used).unwrap();
        assert!(matches!(s.backup_to(&used), Err(Error::TargetHasData)));
        assert!(used.read_dir().unwrap().next().is_none(), "existing folder left alone");
    }

    #[test]
    fn creating_twice_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        assert!(matches!(s.create_vault(PW), Err(Error::AlreadyInitialized)));
    }

    // ---------- since the security review ----------

    const FIXTURE_PW: &str = "Alte-Version-Passwort-03";

    /// A copy of the data folder written by Orga-Neo 0.3, and its two codes.
    fn old_vault() -> (tempfile::TempDir, Store, [String; 2]) {
        let tmp = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/vault-0.3");
        for name in ["vault.json", "docs", "backups"] {
            copy_tree(&src.join(name), &tmp.path().join(name)).unwrap();
        }
        let codes = fs::read_to_string(src.join("codes.txt")).unwrap();
        let mut lines = codes.lines().map(String::from);
        let codes = [lines.next().unwrap(), lines.next().unwrap()];
        let s = store(tmp.path());
        (tmp, s, codes)
    }

    #[test]
    fn a_restore_brings_back_the_backup_and_keeps_the_replaced_data() {
        let tmp = tempfile::tempdir().unwrap();
        let usb = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.write_vault(r#"{"passwords":["damals"]}"#).unwrap();
        s.write_open(r#"{"events":[],"notes":[{"id":"damals"}]}"#).unwrap();
        s.add_doc("doc1", b"Dokument von damals").unwrap();
        let backup = usb.path().join("Sicherung");
        s.backup_to(&backup).unwrap();
        // later: other data, another password
        s.write_vault(r#"{"passwords":["heute"]}"#).unwrap();
        s.write_open(r#"{"events":[],"notes":[{"id":"heute"}]}"#).unwrap();
        s.add_doc("doc2", b"Dokument von heute").unwrap();
        s.change_password(PW, "Neues-Passwort-Lang-99").unwrap();
        fs::write(tmp.path().join("eigene-datei.txt"), b"nicht von Orga-Neo").unwrap();

        let info = s.check_backup(&backup).unwrap();
        assert_eq!(info.docs, 1);
        assert!(info.written.is_some());
        let aside = s.restore_from(&backup).unwrap();
        assert!(!s.is_unlocked(), "locked after a restore");
        assert!(aside.starts_with(tmp.path()));

        // the backup is the live data now, with the password of its day
        assert!(matches!(s.unlock("Neues-Passwort-Lang-99"), Err(Error::WrongSecret)));
        s.unlock(PW).unwrap();
        assert!(s.read_vault().unwrap().contains("damals"));
        assert!(s.read_open().unwrap().contains("damals"));
        assert_eq!(s.read_doc("doc1").unwrap(), b"Dokument von damals");
        assert!(s.read_doc("doc2").is_err());
        // nothing was lost: the replaced data waits in its folder, other files stay
        assert!(fs::read_to_string(aside.join("open.json")).unwrap().contains("heute"));
        assert!(aside.join("docs/doc2.enc").exists() && aside.join("vault.json").exists());
        assert!(tmp.path().join("eigene-datei.txt").exists());
        // and the backup itself is untouched
        assert!(fs::read_to_string(backup.join("open.json")).unwrap().contains("damals"));

        // restoring the set-aside folder undoes the restore
        s.lock();
        let second = s.restore_from(&aside).unwrap();
        s.unlock("Neues-Passwort-Lang-99").unwrap();
        assert!(s.read_vault().unwrap().contains("heute"));
        assert_eq!(s.read_doc("doc2").unwrap(), b"Dokument von heute");
        assert!(second.join("docs/doc1.enc").exists());
    }

    #[test]
    fn a_data_folder_of_version_0_3_restores_and_opens() {
        let (old, _s, [recovery, _]) = old_vault();
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.restore_from(old.path()).unwrap();
        s.unlock(FIXTURE_PW).unwrap();
        assert!(s.read_vault().unwrap().contains("alt-geheim"));
        assert_eq!(s.read_doc("olddoc1").unwrap(), b"Dokument aus Version 0.3");
        s.lock();
        s.unlock_with_code(&recovery).unwrap();
    }

    #[test]
    fn only_a_real_backup_can_be_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.write_open(r#"{"events":[]}"#).unwrap();
        let other = tempfile::tempdir().unwrap();
        let dir = |name: &str| {
            let d = other.path().join(name);
            fs::create_dir_all(&d).unwrap();
            d
        };
        // the data folder itself, or something inside its data
        assert!(matches!(s.check_backup(tmp.path()), Err(Error::BackupIsCurrent)));
        assert!(matches!(s.check_backup(&tmp.path().join("backups")), Err(Error::BackupIsCurrent)));
        // a folder without a vault: empty, only open data, the daily copies folder
        assert!(matches!(s.check_backup(&dir("leer")), Err(Error::NoBackup)));
        let only_open = dir("nur-open");
        fs::write(only_open.join("open.json"), "{}").unwrap();
        assert!(matches!(s.check_backup(&only_open), Err(Error::NoBackup)));
        let daily = dir("backups");
        fs::write(daily.join("vault-20000.json"), "{}").unwrap();
        assert!(matches!(s.check_backup(&daily), Err(Error::NoBackup)));
        // damaged files
        let bad_vault = dir("kaputt");
        fs::write(bad_vault.join("vault.json"), "{nicht json").unwrap();
        assert!(matches!(s.check_backup(&bad_vault), Err(Error::Corrupt)));
        let bad_open = dir("kaputt-open");
        fs::copy(tmp.path().join("vault.json"), bad_open.join("vault.json")).unwrap();
        fs::write(bad_open.join("open.json"), r#"{"events":{}}"#).unwrap();
        assert!(matches!(s.check_backup(&bad_open), Err(Error::Corrupt)));
        // a refused restore changes nothing
        assert!(s.restore_from(&bad_open).is_err());
        assert_eq!(s.read_open().unwrap(), r#"{"events":[]}"#);
        let names: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(!names.iter().any(|n| n.starts_with("vor-wiederherstellung")), "{names:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_restore_that_fails_half_way_puts_everything_back() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let usb = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create_vault(PW).unwrap();
        s.add_doc("doc1", b"eins").unwrap();
        let backup = usb.path().join("Sicherung");
        s.backup_to(&backup).unwrap();
        s.write_open(r#"{"events":[],"notes":[{"id":"heute"}]}"#).unwrap();
        let before = fs::read(tmp.path().join("vault.json")).unwrap();
        // one file of the backup cannot be read
        let locked = backup.join("docs/doc1.enc");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&locked).is_ok() {
            return; // running as root: the file stays readable, nothing to test
        }
        assert!(s.restore_from(&backup).is_err());
        assert_eq!(fs::read(tmp.path().join("vault.json")).unwrap(), before);
        assert!(s.read_open().unwrap().contains("heute"));
        s.unlock(PW).unwrap();
        assert_eq!(s.read_doc("doc1").unwrap(), b"eins");
        let names: Vec<_> = fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(!names.iter().any(|n| n.starts_with("vor-wiederherstellung")), "{names:?}");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn the_stamp_check_warns_only_about_older_or_mixed_vaults() {
        let st = |generation, stamped, intact| StampInfo { vault_id: "v1".into(), generation, stamped, intact };
        // first unlock on this computer, or the same or a newer write
        assert_eq!(stamp_warning(&st(5, true, true), None), None);
        assert_eq!(stamp_warning(&st(5, true, true), Some(("v1", 5))), None);
        assert_eq!(stamp_warning(&st(6, true, true), Some(("v1", 5))), None);
        // an older copy of the same vault
        assert_eq!(stamp_warning(&st(4, true, true), Some(("v1", 5))), Some("vault_older"));
        // another vault in this folder: nothing to compare with
        assert_eq!(stamp_warning(&st(1, true, true), Some(("v2", 9))), None);
        // stamped before, now without a stamp (older copy, or written by an old version)
        assert_eq!(stamp_warning(&st(0, false, true), Some(("v1", 5))), Some("vault_older"));
        assert_eq!(stamp_warning(&st(0, false, true), None), None);
        // parts that do not belong together win over everything
        assert_eq!(stamp_warning(&st(9, true, false), Some(("v1", 5))), Some("vault_mixed"));
    }

    #[test]
    fn switching_to_a_folder_with_data_opens_it_locked() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut other = store(b.path());
        other.create_vault(PW).unwrap();
        other.write_open(r#"{"events":[],"notes":[{"id":"b"}]}"#).unwrap();
        let mut s = store(a.path());
        s.create_vault(PW).unwrap();
        s.write_open(r#"{"events":[]}"#).unwrap();

        // the save of the new location fails: nothing changes
        let r = s.switch_dir(b.path(), false, || Err(std::io::Error::other("voll")));
        assert!(r.is_err());
        assert_eq!(s.dir(), a.path());
        assert!(s.is_unlocked());

        let mut saved = false;
        s.switch_dir(b.path(), false, || {
            saved = true;
            Ok(())
        })
        .unwrap();
        assert!(saved);
        assert_eq!(s.dir(), b.path());
        assert!(!s.is_unlocked(), "the other folder's vault opens with its own password");
        assert!(s.read_open().unwrap().contains("\"b\""));
        // the first folder is untouched
        assert!(a.path().join("vault.json").exists() && a.path().join("open.json").exists());
    }

    #[test]
    fn switching_is_refused_for_this_folder_or_one_without_data() {
        let (a, empty) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut s = store(a.path());
        s.create_vault(PW).unwrap();
        assert!(matches!(s.switch_dir(a.path(), false, || Ok(())), Err(Error::SameFolder)));
        assert!(matches!(s.switch_dir(&a.path().join("sub"), false, || Ok(())), Err(Error::InsideCurrent)));
        assert!(matches!(s.switch_dir(empty.path(), false, || Ok(())), Err(Error::NoData)));
        assert_eq!(s.dir(), a.path());
        // taking the data along goes through move_to
        s.switch_dir(empty.path(), true, || Ok(())).unwrap();
        assert_eq!(s.dir(), empty.path());
        assert!(empty.path().join("vault.json").exists());
    }

    #[test]
    fn a_vault_from_version_0_3_still_opens_with_password_and_codes() {
        let (_t, mut s, [recovery, emergency]) = old_vault();
        assert!(s.has_legacy_codes());
        for how in 0..3 {
            match how {
                0 => s.unlock(FIXTURE_PW).unwrap(),
                1 => s.unlock_with_code(&recovery).unwrap(),
                _ => s.unlock_with_code(&emergency.to_lowercase()).unwrap(),
            }
            assert!(s.read_vault().unwrap().contains("alt-geheim"));
            assert_eq!(s.read_doc("olddoc1").unwrap(), b"Dokument aus Version 0.3");
            let st = s.stamp_info().unwrap();
            assert!(!st.stamped && st.intact, "old files carry no stamp");
            s.lock();
        }
    }

    #[test]
    fn writing_an_old_vault_keeps_it_readable_and_stamps_it() {
        let (t, mut s, [recovery, _]) = old_vault();
        s.unlock(FIXTURE_PW).unwrap();
        s.write_vault(r#"{"passwords":[],"docs":[],"neu":1}"#).unwrap();
        assert!(s.stamp_info().unwrap().stamped);
        let mut again = store(t.path());
        again.unlock_with_code(&recovery).unwrap();
        assert!(again.read_vault().unwrap().contains("neu"));
        assert!(again.has_legacy_codes(), "codes untouched");
    }

    #[test]
    fn an_old_vault_keeps_its_key_on_a_plain_password_change() {
        let (t, mut s, [recovery, emergency]) = old_vault();
        s.unlock(FIXTURE_PW).unwrap();
        assert!(!s.change_password(FIXTURE_PW, "Neues-Passwort-2026").unwrap(), "codes would stop working otherwise");
        let mut again = store(t.path());
        assert!(matches!(again.unlock(FIXTURE_PW), Err(Error::WrongSecret)));
        again.unlock_with_code(&recovery).unwrap();
        again.lock();
        again.unlock_with_code(&emergency).unwrap();
        again.lock();
        again.unlock("Neues-Passwort-2026").unwrap();
        assert_eq!(again.read_doc("olddoc1").unwrap(), b"Dokument aus Version 0.3");
    }

    #[test]
    fn new_codes_move_an_old_vault_to_the_code_lock() {
        let (t, mut s, [recovery, _]) = old_vault();
        s.unlock(FIXTURE_PW).unwrap();
        let codes = s.new_codes(FIXTURE_PW).unwrap();
        assert!(!s.has_legacy_codes());
        // from now on a password change replaces the key and keeps the codes
        assert!(s.change_password(FIXTURE_PW, "Neues-Passwort-2026").unwrap());
        let mut again = store(t.path());
        assert!(matches!(again.unlock_with_code(&recovery), Err(Error::WrongSecret)));
        again.unlock_with_code(&codes.emergency).unwrap();
        assert_eq!(again.read_doc("olddoc1").unwrap(), b"Dokument aus Version 0.3");
        // the backup from 0.3 follows: new slots, code lock and key
        let (_b, mut b) = store_from_backup(&vault_backup(t.path()));
        assert!(matches!(b.unlock(FIXTURE_PW), Err(Error::WrongSecret)));
        b.unlock_with_code(&codes.recovery).unwrap();
        assert!(b.read_vault().unwrap().contains("passwords"));
    }

    #[test]
    fn password_change_replaces_the_key_so_an_old_copy_cannot_read_new_data() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, codes) = filled_store(tmp.path());
        let old_copy = fs::read(tmp.path().join("vault.json")).unwrap(); // e.g. in OneDrive's history
        assert!(s.change_password(PW, "Neues-Passwort-2026").unwrap());
        s.write_vault(r#"{"passwords":[{"pw":"NACH-DER-AENDERUNG"}]}"#).unwrap();
        s.add_doc("neu", b"neues Dokument").unwrap();

        let (_t, mut b) = old_slots_with_data(&old_copy, &tmp.path().join("vault.json"));
        assert!(matches!(b.unlock(PW), Err(Error::WrongSecret)));
        // the old password still gives the old key, which opens neither today's data nor documents
        let old_key = old_copy_key(&old_copy, Secret::Password(PW));
        assert!(old_key_reads_nothing(&old_key, tmp.path()));
        // the printed codes are unchanged and open the new key
        let mut again = store(tmp.path());
        again.unlock_with_code(&codes.recovery).unwrap();
        assert!(again.read_vault().unwrap().contains("NACH-DER-AENDERUNG"));
        assert_eq!(again.read_doc("abc").unwrap(), b"Dokument");
    }

    #[test]
    fn the_codes_survive_many_password_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, codes) = filled_store(tmp.path());
        let mut pw = PW.to_string();
        for n in 0..3 {
            let next = format!("Passwort-Nummer-{n}-Wald");
            s.change_password(&pw, &next).unwrap();
            pw = next;
        }
        for code in [&codes.recovery, &codes.emergency] {
            let mut again = store(tmp.path());
            again.unlock_with_code(code).unwrap();
            assert_eq!(again.read_doc("abc").unwrap(), b"Dokument");
        }
        let (_t, mut b) = store_from_backup(&vault_backup(tmp.path()));
        b.unlock(&pw).unwrap();
        b.lock();
        b.unlock_with_code(&codes.emergency).unwrap();
    }

    #[test]
    fn changing_password_or_codes_needs_the_current_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, codes) = filled_store(tmp.path());
        assert!(matches!(s.change_password("geraten-geraten", "Fremdes-Passwort-1"), Err(Error::WrongSecret)));
        assert!(matches!(s.change_password_and_codes("geraten-geraten", "Fremdes-Passwort-1"), Err(Error::WrongSecret)));
        assert!(matches!(
            s.change_password_and_codes("AAAAA-AAAAA-AAAAA-AAAAA", "Fremdes-Passwort-1"),
            Err(Error::WrongSecret)
        ));
        s.lock();
        s.unlock(PW).unwrap();
        s.lock();
        s.unlock_with_code(&codes.emergency).unwrap();
        // after opening with a code, that code is enough to set a new password
        assert!(s.change_password(&codes.emergency.to_lowercase(), "Neues-Passwort-2026").unwrap());
        s.lock();
        s.unlock("Neues-Passwort-2026").unwrap();
        // and either code for new codes as well
        let new = s.change_password_and_codes(&codes.recovery, "Noch-ein-Passwort-1").unwrap();
        s.lock();
        s.unlock_with_code(&new.recovery).unwrap();
    }

    #[test]
    fn a_swapped_codes_key_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (_s, _) = filled_store(tmp.path());
        let other = tempfile::tempdir().unwrap();
        let (_o, _) = filled_store(other.path());
        // someone with write access puts in a code lock of their own
        let path = tmp.path().join("vault.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let theirs: serde_json::Value = serde_json::from_slice(&fs::read(other.path().join("vault.json")).unwrap()).unwrap();
        v["code_lock"] = theirs["code_lock"].clone();
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(store(tmp.path()).unlock(PW), Err(Error::Corrupt)));
    }

    #[test]
    fn a_lost_code_lock_does_not_open_with_the_code_secret() {
        let tmp = tempfile::tempdir().unwrap();
        let (_s, codes) = filled_store(tmp.path());
        // an older version that does not know the code lock rewrote the file
        let path = tmp.path().join("vault.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("code_lock");
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut s = store(tmp.path());
        assert!(matches!(s.unlock_with_code(&codes.recovery), Err(Error::WrongSecret)));
        assert!(!s.is_unlocked());
        s.unlock(PW).unwrap();
    }

    #[test]
    fn an_interrupted_password_change_is_finished_at_the_next_unlock() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, codes) = filled_store(tmp.path());
        assert!(s.start_key_change("Neues-Passwort-2026", false).unwrap().is_none());
        drop(s);
        let mut again = store(tmp.path());
        again.unlock_with_code(&codes.recovery).unwrap();
        assert!(again.prev.is_none());
        assert_eq!(again.read_doc("abc").unwrap(), b"Dokument");
        again.lock();
        again.unlock("Neues-Passwort-2026").unwrap();
    }

    #[test]
    fn the_stamp_counts_writes_and_notices_swapped_data() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, _) = filled_store(tmp.path());
        let first = s.stamp_info().unwrap();
        assert!(first.stamped && first.intact);
        let older = fs::read(tmp.path().join("vault.json")).unwrap();
        s.write_vault(r#"{"v":2}"#).unwrap();
        s.write_vault(r#"{"v":3}"#).unwrap();
        let now = s.stamp_info().unwrap();
        assert_eq!(now.generation, first.generation + 2);
        assert_eq!(now.vault_id, first.vault_id);

        // reopened: same id and count
        let mut again = store(tmp.path());
        again.unlock(PW).unwrap();
        assert_eq!(again.stamp_info().unwrap(), now);

        // the whole file replaced by an older copy: a lower count
        fs::write(tmp.path().join("vault.json"), &older).unwrap();
        let mut rolled = store(tmp.path());
        rolled.unlock(PW).unwrap();
        let st = rolled.stamp_info().unwrap();
        assert!(st.intact && st.generation < now.generation && st.vault_id == now.vault_id);

        // only the data part swapped for an older one: not intact
        s.write_vault(r#"{"v":4}"#).unwrap();
        let path = tmp.path().join("vault.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let old: serde_json::Value = serde_json::from_slice(&older).unwrap();
        v["data"] = old["data"].clone();
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let mut mixed = store(tmp.path());
        mixed.unlock(PW).unwrap();
        assert!(!mixed.stamp_info().unwrap().intact);
        assert!(mixed.stamp_info().is_some());
        mixed.lock();
        assert!(mixed.stamp_info().is_none(), "nothing while locked");
    }

    #[test]
    fn a_key_change_keeps_the_stamps_of_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut s, _) = filled_store(tmp.path());
        let id = s.stamp_info().unwrap().vault_id;
        s.change_password(PW, "Neues-Passwort-2026").unwrap();
        let (_t, mut b) = store_from_backup(&vault_backup(tmp.path()));
        b.unlock("Neues-Passwort-2026").unwrap();
        let st = b.stamp_info().unwrap();
        assert!(st.stamped && st.intact && st.vault_id == id);
    }

    #[test]
    fn common_or_simple_passwords_are_refused() {
        for weak in [
            "kurz", "1234567890", "aaaaaaaaaaaa", "abababababab", "qwertzuiop", "Passwort123!", "Sommer2024!!",
            "12.05.1948", "0171 2345678", "Garten-Mond-Kiesel-71", "ICHLIEBEDICH", "Hallo123456",
        ] {
            assert!(matches!(check_password(weak), Err(Error::WeakPassword)), "{weak}");
        }
        for good in [PW, "Neues-Passwort-2026", "Mein Hund heißt Bello", "Kx7m-Qp3r-Wd9z-Hb4n", "Rosen.Tee.Fahrrad.88"] {
            assert!(check_password(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn existing_weak_passwords_still_open() {
        let (_t, mut s, _) = old_vault();
        s.unlock(FIXTURE_PW).unwrap();
        // a password set before the stricter rules is rewrapped as it is
        let key = s.key.clone().unwrap();
        let mut file = s.load_vault_file().unwrap();
        file.slots.password = s.wrap(&key, b"Passwort123!").unwrap();
        s.save_stamped(&mut file, &key).unwrap();
        s.lock();
        s.unlock("Passwort123!").unwrap();
        assert!(s.read_vault().is_ok());
    }

    #[test]
    fn far_too_cheap_kdf_settings_in_the_file_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        store(tmp.path()).create_vault(PW).unwrap(); // tests write 64 KiB, 1 pass
        assert!(matches!(Store::new(tmp.path()).unlock(PW), Err(Error::Corrupt)));
    }

    #[test]
    fn keys_are_compared_in_full() {
        let a: Key = Zeroizing::new([7u8; 32]);
        let mut b: Key = Zeroizing::new([7u8; 32]);
        assert!(same_key(&a, &b));
        b[31] = 8;
        assert!(!same_key(&a, &b));
    }
}
