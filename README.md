# Orga-Neo

A personal organizer for seniors: appointments, contacts, notes, documents and
passwords in one calm desktop app with large type and one way back to the start
page. The interface is in German.

**Status: early prototype (version 0.5.0).** Try it with made-up data first. The
encryption has automated tests and has had an independent security review,
whose findings were addressed in version 0.4.0. The changes of 0.5.0 (among
them restoring a backup and finding unlisted documents) came after that review.

## Screenshots

Taken with the built-in sample data ("Mit Beispieldaten starten").

| | |
|---|---|
| ![Start page with tiles for the five areas, upcoming appointments and birthdays](docs/screenshots/startseite.png) | ![Month view of the calendar with coloured categories](docs/screenshots/termine.png) |
| **Startseite**: today, the five areas, what comes next | **Termine**: month view with categories and repeats |
| ![A saved password, hidden until "Zeigen" is clicked](docs/screenshots/passwort.png) | ![Settings: name, text size and colour scheme](docs/screenshots/einstellungen.png) |
| **Passwörter**: hidden until "Zeigen", one click to copy | **Einstellungen**: name, text size, colours |

## What it does

- **Termine**: month view that fits the window, categories with colours,
  weekly, monthly and yearly repeats with an optional end date ("Wiederholen
  bis"). A single repetition can be deleted on its own ("Nur am …"). Reminders
  pop up with a sound and stay until answered; they appear only while Orga-Neo
  is open, and the form says so
- **Kontakte**: phone numbers, addresses and birthdays; birthdays appear in the
  calendar automatically
- **Notizen**: a simple notepad; pinned notes show on the start page
- **Dokumente**: PDFs, photos and office files in folders (one level of
  subfolders), encrypted. Previews for PDF, pictures, Word (`.docx`) and
  spreadsheets (`.xlsx`, `.csv`); every file can also be opened in its usual
  program as a read-only copy. After adding, the app offers to move the
  original to the Windows recycle bin. A file over 50 MB is skipped and named,
  the others of the same batch are still added. Deleted documents stay 30 days
  in a Papierkorb
- **Passwörter**: encrypted, with a generator for strong random passwords;
  a copied password leaves the clipboard after a minute and stays out of the
  Windows clipboard history
- **Rückgängig**: deleting an appointment, contact, note or password shows a
  notice with "Rückgängig" for a few seconds (documents have the Papierkorb)
- **Anpassen**: name, greeting, text size (Kompakt, Normal, Groß), colour
  scheme (colourful, calm, high contrast), which tiles appear on the start page
  and in what order. The layout is made for 24 to 27 inch screens: pages stay
  centred, and a larger text size enlarges the text more than the spacing.
  Fields have borders of at least 3:1 contrast, and keyboard focus stays where
  it was after every click
- **Import / export**: `.ics`, `.vcf`, `.csv` (Edge, Chrome, Bitwarden,
  KeePass), `.txt` / `.md`, and readable (unencrypted) copies of all documents.
  Calendar import takes over end dates (`UNTIL`, `COUNT`), deleted days
  (`EXDATE`) and moved repetitions (`RECURRENCE-ID`), skips appointments that
  are already there (same title, date and time) and names those whose repeat
  it cannot follow exactly (e.g. every second week)
- **Datensicherung**: a copy of the whole data folder, for example on a USB
  stick (passwords and documents stay encrypted), with a reminder when the last
  one is over a month old. **Sicherung zurückholen** brings one back and keeps
  the current data aside instead of deleting it

## Looking after the data

The app is written for people who cannot repair a broken file themselves, so
it errs on the side of keeping things:

- If `open.json` (appointments, contacts, notes) cannot be read at start, the
  app shows a full screen instead of an empty organizer and saves nothing. It
  offers to try again, to bring back the newest readable daily copy, or to
  start empty; the unreadable file is moved to `backups/damaged-open-<seconds>.json`,
  never deleted.
- A save that fails is said plainly and stays on screen until closed. Saves of
  `open.json` are tried again after 1, 3 and 10 seconds; the top bar then says
  "Nicht gespeichert". A failed save of the vault stops the action (no "saved"
  message, no offer to move the original to the recycle bin). A change still
  waiting to be saved is written when the window closes.
- New emergency codes count as "not printed" until the user confirms it; until
  then a banner offers a new sheet, also after a restart.
- After unlocking, encrypted document files that are missing from the list
  (e.g. after an interrupted batch) are offered back as "Wiedergefundene
  Dokumente". Nothing is ever deleted automatically, and files changed in the
  last hour are left alone, as another PC may just have written them.
- On Windows the final rename of a save is retried briefly when OneDrive or a
  virus scanner holds the file.

## How data is stored

Everything stays on the PC, by default in `Documents/Orga-Neo`. Another folder,
for example on a USB stick, can be chosen under **Einstellungen → Daten →
Speicherort ändern**: the data is copied there, checked, and only then removed
from the old folder. A folder that already holds Orga-Neo data can be opened
instead. If the chosen folder is not reachable at start, the app says so
rather than starting a new, empty setup. For testing, `ORGA_NEO_DIR` overrides
the setting. Your data is never sent anywhere; the only network access is the
update check, which downloads from GitHub and can be switched off. What is
stored where, and what GitHub sees, is summed up in [PRIVACY.md](PRIVACY.md).

| File | Content | Encrypted |
|---|---|---|
| `open.json` | appointments, contacts, notes, settings | no, so reminders work without a password |
| `vault.json` | passwords, document list and folders | yes |
| `docs/<id>.enc` | one file per document | yes |
| `backups/` | daily copies of the two JSON files (14 kept); an unreadable `open.json` set aside as `damaged-open-<seconds>.json` | as the originals |
| `vor-wiederherstellung-<seconds>/` | the data replaced by **Sicherung zurückholen** (only after a restore) | as the originals |

Changing the master password or printing a new emergency sheet also updates
the copies in `backups/`, so old passwords and codes stop working there too.
Backups made with **Datensicherung** are separate folders and keep opening
with the password and codes valid when they were made. **Sicherung
zurückholen** checks the chosen folder, moves the current data into
`vor-wiederherstellung-<seconds>/` inside the data folder, copies the backup in
and locks the vault; if anything fails on the way, everything is put back. That
folder can itself be restored the same way, which undoes a restore. If the data
folder is synced by OneDrive, OneDrive holds a further (encrypted) copy.

Two PCs may share one data folder and run different versions. Files written by
0.5.0 open in 0.4.0 and the other way round; new fields are optional. Version
0.4.0 ignores an appointment's end date and deleted single days (it shows those
days again) and drops both when that appointment is edited there.

A document opened with **Im Programm öffnen** is decrypted into a read-only
copy under `%LOCALAPPDATA%\io.github.matthabjan.organeo\Geoeffnet` (never in
the data folder, which OneDrive may sync). That folder is emptied when the
vault locks, when the app closes and at the next start; a file another program
still holds open is removed on the next try.

Outside the data folder the app keeps two small files: `settings.json` with a
chosen data folder and, per data folder, the vault's random id and write
counter seen last (in `%APPDATA%\io.github.matthabjan.organeo`), and a log
file for help from a distance (in `%LOCALAPPDATA%\io.github.matthabjan.organeo\logs`,
at most 1 MB, three old copies kept). The log never contains passwords, names,
contents or file names; folders appear with the home folder (which carries the
Windows user name) shortened to `~`.

A random 256-bit key encrypts the vault and every document with
XChaCha20-Poly1305. The master password unlocks it through a key derived with
Argon2id. The recovery code on the owner's printed sheet and the emergency code
for a family member (each also through Argon2id) unlock an X25519 key, and the
vault key is sealed to that key's public half. So changing the master password
also replaces the vault key, and an old copy of the data folder opened with the
old password cannot read anything saved afterwards, while the printed codes keep
working. Without the password or one of the codes, the vault cannot be opened.
Changing the password asks for the current password (or a code), and the app
warns when the vault looks older than the last time it was opened on this
computer (for example after a restore).

## Project layout

```
src/                 the whole interface, TypeScript without a framework
  main.ts            start-up, the one render function, event delegation
  boot.ts            what to show at start (missing folder, unreadable data, setup, start page)
  state.ts           app state, saving (with retries), notices, dialogs, the action/form registry
  backend.ts         the only door to storage (Tauri, or a browser stand-in)
  focus.ts           keeps keyboard focus across redraws
  model.ts           data types, dates, repeating appointments
  io.ts              import and export formats
  office.ts          Word and spreadsheet previews (loaded on demand)
  views/             one file per screen
  *.test.ts          Vitest tests, next to the code they test
src-tauri/
  core/              storage and encryption (plain Rust, no Tauri) + tests
  core/fixtures/     a real data folder from version 0.3 that must keep opening
  src/lib.rs         thin bridge: exposes core functions to the interface
  src/update.rs      update check and install (GitHub releases)
docs/screenshots/    pictures for this README
```

Most changes (screens, wording, colours, calendar behaviour) only touch `src/`.

## Development

Needs Node 22+, Rust, and on Linux the
[Tauri system packages](https://tauri.app/start/prerequisites/).

```sh
npm install
npm run dev          # interface only, in a browser at localhost:1420
npm run tauri dev    # the real desktop app (ORGA_NEO_DIR=/tmp/test for a throwaway folder)
npm test             # all interface tests (Vitest)
npm run lint         # ESLint
npm run build        # type check (tsc, strict) and build
cd src-tauri && cargo test -p orga-core   # storage and encryption tests
cd src-tauri && cargo test -p orga-neo    # update error handling (needs the Tauri system packages)
cd src-tauri && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings
```

In the browser (`npm run dev`) a stand-in keeps data in `localStorage`
**without encryption**. It exists for working on screens only; restoring a
backup, opening documents in their program and the recycle bin work only in the
desktop app.

GitHub Actions runs, for every push and pull request: ESLint, the interface
tests, the type check and build, `cargo fmt --check`, clippy and the tests of
`orga-core`, and on Windows the installer build and clippy for the whole
workspace. A separate job runs `cargo audit` against known advisories; the
installer and releases do not wait for it.

## Windows installer

Every push to `main` or `develop`, and every pull request, builds a test
installer on GitHub Actions. Download it
from the run's **Artifacts** (`orga-neo-windows-installer`). Released versions
are on the [Releases](https://github.com/matthabjan/orga-neo/releases) page.

The installer carries only the updater's signature, not a Windows code
signature, so SmartScreen warns about an "unknown publisher" on install
("Weitere Informationen → Trotzdem ausführen"). Removing the warning needs a
code-signing certificate (paid, from a certificate authority, or Azure Trusted
Signing) and a signing step in the release job; neither is set up.

## Updates

The installed app looks for a new version about ten seconds after it starts,
unless **Einstellungen → Programm → Automatisch nach Updates suchen** is switched
off (it is on by default), and whenever the user clicks **Nach Updates suchen**.
It reads `latest.json` from the newest GitHub release (pre-releases are not
seen); the download is checked against the public key in `tauri.conf.json`
before it is installed. Check and install run in the Rust part of the app, so
the interface itself has no network access. The browser stand-in never looks
for updates.

The check at start stays silent whatever happens. When the user asks:

| Situation | Message |
|---|---|
| no newer version, or no release published yet | „Sie haben die neueste Version." |
| no internet, or GitHub not reachable | „… Bitte prüfen Sie die Internetverbindung …" |
| anything else (e.g. an unreadable `latest.json`) | „… Bitte versuchen Sie es später noch einmal." and the details go to the log file |

## Releasing a new version

1. Raise the version in `package.json` (`npm version 0.6.0 --no-git-tag-version`)
   and in `src-tauri/Cargo.toml`. `tauri.conf.json` reads it from
   `package.json`. `npm run release -- v0.6.0` checks that they match the tag.
2. Commit, then tag with a short German note for the release page and push:

   ```sh
   git tag -a v0.6.0 -m "Was ist neu"
   git push --follow-tags
   ```

   Without git on hand, **Releases → Draft a new release** on GitHub works
   too: type a new tag `v0.6.0` (with the `v`), target `main`, leave the
   release as a normal release (not a pre-release) and publish it. Publishing
   creates the tag and starts the same build; a draft does not. The release
   notes are then GitHub's generated list unless you edit them afterwards.

GitHub Actions builds the installer, signs the update with the
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secrets
and publishes the release "Orga-Neo v0.6.0" with the tag message as its
notes. Installed copies pick it up on their next start.

**Keep the private signing key and its password safe.** If either is lost,
installed copies can no longer be updated: everyone would have to download and
install a new version by hand.

## Not built yet

- Reminders while the window is closed (start with Windows and stay in the
  system tray)
- A Windows code signature for the installer (see above)
- A larger text size than "Groß"

## Credits

Typeface: [Atkinson Hyperlegible](https://www.brailleinstitute.org/freefont/)
by the Braille Institute, SIL Open Font License.

## Licence

MIT, see [LICENSE](LICENSE).
