# Privacy

*Deutsche Fassung weiter unten.*

Orga-Neo is built so that your data stays with you. There are no accounts, no
advertising, no analytics and no tracking.

## What is stored, and where

Everything you enter stays on your own computer, in the folder
`Documents\Orga-Neo`. You can choose another folder, for example on a USB stick,
under **Einstellungen › Daten › Speicherort ändern**.

- Appointments, contacts, notes and settings are stored **unencrypted**, so that
  reminders can appear without asking for your password.
- Passwords and documents are stored **encrypted** with your master password.
- **Opened documents:** when you open a document in its usual program ("Im
  Programm öffnen"), Orga-Neo puts a decrypted, read-only copy in
  `%LOCALAPPDATA%\io.github.matthabjan.organeo\Geoeffnet`, never in the data
  folder. These copies are deleted when passwords and documents are locked, when
  Orga-Neo closes and when it starts the next time. A copy that another program
  still has open is deleted at the next of these moments.
- **Datensicherung** copies the whole data folder to a folder you choose, for
  example on a USB stick. The copy is protected like the original: passwords and
  documents stay **encrypted**; appointments, contacts and notes do not.
- **Sicherung zurückholen** keeps the data it replaces in a folder
  `vor-wiederherstellung-…` inside your data folder, and an unreadable
  appointments file is kept in its `backups` folder (`damaged-open-….json`).
  Both are protected like the original and are never deleted by the program;
  you can delete them yourself once you no longer need them.
- A small file `settings.json` in `%APPDATA%\io.github.matthabjan.organeo`
  remembers a data folder you chose and, for each data folder, a random vault
  number and how often the vault was saved, so the program can warn you if an
  older copy takes its place. It contains nothing of your entries.
- The program also keeps a log file for troubleshooting in
  `%LOCALAPPDATA%\io.github.matthabjan.organeo\logs`. It contains technical
  messages, not your entries or file names; folders are written without your
  Windows user name. It never leaves your computer.

Orga-Neo never sends any of this to the developer or anyone else.

## The update check

Orga-Neo checks for a new version on **GitHub** (`github.com`), shortly after it
starts and when you click "Nach Updates suchen". It downloads a small file that
describes the newest version and, if you choose to update, the installer.

Like any website, GitHub sees your IP address and basic technical information
about the request. No personal data and nothing you entered in Orga-Neo is sent.
GitHub's handling of this is described in the
[GitHub Privacy Statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).

You can turn off the automatic check in **Einstellungen › Programm** ("Automatisch
nach Updates suchen"; on unless you switch it off). Orga-Neo then does not contact
GitHub at start; you can still search for updates by hand with "Nach Updates
suchen".

## Other components outside Orga-Neo's control

- **Microsoft WebView2**, part of Windows, displays Orga-Neo's window. Microsoft
  may collect diagnostic data through it according to your Windows settings and
  the [Microsoft Privacy Statement](https://privacy.microsoft.com/privacystatement).
- **OneDrive or other backup services:** if your `Documents` folder is synced to
  a cloud service, the Orga-Neo folder is synced with it. Passwords and documents
  remain encrypted there; appointments, contacts and notes do not.

## Files you create yourself

Exports (calendar, contacts, notes, passwords as CSV, copies of documents) and the
printed recovery sheets are **not encrypted**. A Datensicherung is encrypted only
as far as the original is (see above). Keep them as carefully as you would
the original papers.

## Contact

Questions about privacy: please open an issue at
<https://github.com/matthabjan/orga-neo/issues>.

---

# Datenschutz

Orga-Neo ist so gebaut, dass Ihre Daten bei Ihnen bleiben. Es gibt kein Konto,
keine Werbung, keine Auswertung Ihrer Nutzung und keine Verfolgung.

**Was wo gespeichert wird:** Alles, was Sie eingeben, bleibt auf Ihrem Computer im
Ordner `Dokumente\Orga-Neo`. Unter **Einstellungen › Daten › Speicherort ändern**
können Sie einen anderen Ordner wählen, zum Beispiel auf einem USB-Stick. Termine,
Kontakte, Notizen und Einstellungen sind **nicht verschlüsselt**, damit
Erinnerungen ohne Passwort erscheinen. Passwörter und Dokumente sind mit Ihrem
Master-Passwort **verschlüsselt**. Nichts davon wird an den Entwickler oder an
andere geschickt.

**Geöffnete Dokumente:** Wenn Sie ein Dokument mit „Im Programm öffnen“ ansehen,
legt Orga-Neo eine entschlüsselte Kopie, die sich nicht ändern lässt, unter
`%LOCALAPPDATA%\io.github.matthabjan.organeo\Geoeffnet` ab, nie im Datenordner.
Diese Kopien werden gelöscht, wenn Passwörter und Dokumente geschlossen werden,
wenn Orga-Neo beendet wird und beim nächsten Start. Eine Kopie, die ein anderes
Programm noch geöffnet hat, wird beim nächsten dieser Anlässe gelöscht.

**Datensicherung:** Sie kopiert den ganzen Datenordner in einen Ordner Ihrer Wahl,
zum Beispiel auf einen USB-Stick. Die Kopie ist geschützt wie das Original:
Passwörter und Dokumente bleiben **verschlüsselt**, Termine, Kontakte und Notizen
nicht. „Sicherung zurückholen“ bewahrt den Stand, den es ersetzt, in einem Ordner
„vor-wiederherstellung-…“ in Ihrem Datenordner auf, und eine unlesbare Datei mit
Terminen bleibt im Ordner „backups“ (`damaged-open-….json`). Beide sind geschützt
wie das Original; das Programm löscht sie nie, Sie können sie selbst löschen,
wenn Sie sie nicht mehr brauchen.

**Weitere Dateien:** Die kleine Datei `settings.json` unter
`%APPDATA%\io.github.matthabjan.organeo` merkt sich einen gewählten Datenordner
und je Datenordner eine zufällige Tresor-Nummer und wie oft der Tresor
gespeichert wurde, damit das Programm warnen kann, wenn eine ältere Kopie an
seine Stelle tritt. Von Ihren Einträgen enthält sie nichts.
Eine Protokolldatei für die Fehlersuche liegt unter
`%LOCALAPPDATA%\io.github.matthabjan.organeo\logs`; sie enthält technische
Meldungen, nicht Ihre Einträge und keine Dateinamen. Ordner stehen darin ohne
Ihren Windows-Benutzernamen.

**Suche nach Updates:** Orga-Neo fragt kurz nach dem Start und wenn Sie auf „Nach
Updates suchen“ klicken bei **GitHub** nach einer neuen Version. Dabei sieht
GitHub, wie bei jeder Webseite, Ihre IP-Adresse und technische Angaben zur Anfrage.
Persönliche Daten oder Ihre Einträge werden nicht übertragen. Die automatische
Suche lässt sich unter **Einstellungen › Programm** mit „Automatisch nach Updates
suchen“ ausschalten (sie ist eingeschaltet, bis Sie das tun). Dann fragt Orga-Neo
beim Start nicht bei GitHub nach; „Nach Updates suchen“ funktioniert weiterhin.

**Andere Bestandteile:** Das Programmfenster nutzt **Microsoft WebView2**, einen
Teil von Windows; dafür gelten Ihre Windows-Einstellungen und die
Datenschutzerklärung von Microsoft. Wird Ihr Ordner „Dokumente“ mit OneDrive oder
einem anderen Cloud-Dienst abgeglichen, gilt das auch für den Orga-Neo-Ordner.
Passwörter und Dokumente bleiben dort verschlüsselt, Termine, Kontakte und Notizen
nicht.

**Selbst erstellte Dateien:** Exporte und die gedruckten Notfallblätter sind
**nicht verschlüsselt**. Eine Datensicherung ist nur so weit verschlüsselt wie das
Original (siehe oben). Bewahren Sie sie so sorgfältig auf wie die Originalpapiere.

**Fragen:** bitte über <https://github.com/matthabjan/orga-neo/issues>.
