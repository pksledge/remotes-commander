# Remotes! Commander 2

**Ein Verbindungsmanager für Windows, macOS, Linux, iPhone und iPad.** Jeder Rechner
wird einmal als *Host* eingetragen – danach erreicht man ihn aus einem Fenster auf allen
Wegen, die für ihn eingerichtet sind: SSH, Dateien (SFTP und SMB), Remotedesktop, VNC,
RustDesk, TeamViewer, PowerShell-Remoting und die Weboberflächen des Geräts. Die
Verbindungen öffnen sich als Tabs; zwei davon lassen sich nebeneinander zeigen und als
Arbeitsbereich speichern. Ein kleiner, selbst betriebener Sync-Server gleicht die Daten
Ende-zu-Ende-verschlüsselt zwischen allen Geräten ab.

*A connection manager (SSH, SFTP/SMB, RDP, VNC, RustDesk, TeamViewer, PowerShell
remoting, web consoles) for Windows, macOS, Linux and iOS/iPadOS, with end-to-end
encrypted sync through a small self-hosted server. The apps speak German and English
– they follow the system language, or pick one in the settings. There is a manual in
English ([PDF](docs/manual-en.pdf)); most of the other documentation is in German.*

**Video** (3:05, deutsch gesprochen, Untertitel deutsch und englisch; Animation, Stimme und Musik mit KI erzeugt) –
ein Klick auf das Bild öffnet es auf YouTube:

[![Remotes! Commander 2 – Video auf YouTube](docs/bilder/video-vorschau.png)](https://youtu.be/h70TGGoamLw)

**Website:** [www.remotes-commander.de](https://www.remotes-commander.de) ·
**Handbuch (PDF):** [Deutsch](docs/manual-de.pdf) · [English](docs/manual-en.pdf)

*[English video](https://youtu.be/e6CrD-ucgBA) (2:57) · website · manual in German and English.*

![Hostliste mit Detailbereich (macOS)](docs/bilder/macos-details.png)

---

## Inhalt

- [Funktionen](#funktionen)
- [Bilder](#bilder)
- [Installation](#installation)
- [Bauen](#bauen)
- [Einrichten und Betrieb](#einrichten-und-betrieb)
- [Konfiguration](#konfiguration)
- [Sicherheit](#sicherheit)
- [Fehler melden und Vorschläge](#fehler-melden-und-vorschläge)
- [Aufbau des Repositorys](#aufbau-des-repositorys)
- [Weitere Dokumentation](#weitere-dokumentation)
- [Lizenz](#lizenz)

---

## Funktionen

Die vollständige Beschreibung steht in **[docs/FUNKTIONEN.md](docs/FUNKTIONEN.md)**.
Ein Handbuch zum Durchblättern gibt es als PDF: **[Deutsch](docs/manual-de.pdf)** · **[English](docs/manual-en.pdf)**.
Das Wichtigste:

**Hosts**
- Hostliste als Liste oder Kacheln, mit Gruppen, Tags, Favoriten, Farben und einem
  Zeichen für die Erreichbarkeit; Suche über Name, Adresse, Gruppe, Tags und Notizen
- Host-Editor mit einer Seite je Verbindungsart; **zweite Adresse** für den Fall, dass
  die erste nicht antwortet (etwa ein VPN-Name unterwegs)
- Übernahme aus `~/.ssh/config`, Erkennung mehrfach eingetragener Rechner,
  Wake-on-LAN
- **Wecken und verbinden** mit einem Klick, danach auf Wunsch wieder **schlafen legen**
- Schnellverbindung `benutzer@adresse` und Befehlszeile (Strg/Cmd+K)

**Verbindungen**
- **SSH** im eingebauten Terminal (über das SSH-Programm des Systems; Aliasse,
  Schlüssel und `known_hosts` gelten wie auf der Befehlszeile), lokales Terminal
- **Dateien** per SFTP in einem Browser mit zwei Spalten; **SMB-Freigaben**
- **Remotedesktop**: unter Windows das Steuerelement von Windows, auf macOS und Linux
  ein eigener RDP-Kern auf Basis von IronRDP (mit Ton und scharfem Bild)
- **VNC** und **RustDesk** eingebaut – RustDesk muss dafür nicht installiert sein
- **TeamViewer** über Partner-ID oder Sitzungslink, **PowerShell-Remoting** (WinRM)
- **Weboberflächen** im Tab, mit ausgefüllter Anmeldung nur auf der gespeicherten
  Adresse und gemerkten selbst signierten Zertifikaten
- **Geteilte Ansicht** und **Arbeitsbereiche**: zwei Verbindungen nebeneinander

**Werkzeuge**
- **Snippets** mit Platzhaltern, ausführbar auf mehreren Hosts zugleich mit den
  Ergebnissen in einer Liste; eingebaute
  Befehlsbibliothek; Import (JSON, CSV, Listen) und Export (JSON, Markdown,
  verschlüsselt)
- **Portweiterleitung** (`-L`, `-R`, `-D`), **bekannte Hosts**, **Verlauf**
- **SSH-Schlüssel** erzeugen, schützen, in den Agent laden, auf Hosts eintragen, mit
  den eigenen Geräten teilen
- **Verbindung prüfen** / **Alle prüfen**: Schritt für Schritt, ohne etwas zu verändern;
  dazu volle Laufwerke, wartende Updates und nötige Neustarts
- **Widget und Kurzbefehle** auf iPhone und iPad (bisher nur im Quelltext)
- Befehlszeilen-Werkzeuge `--pruefe-alle`, `--hostliste`, `--hostplan`

**Daten**
- **Verschlüsseltes Backup** (AES-256-GCM, PBKDF2), das alle Fassungen lesen
- **Abgleich** über den eigenen Sync-Server oder einen gemeinsamen Ordner
  (z. B. Syncthing): Ende-zu-Ende-verschlüsselt, dreifach zusammengeführt, Feld für
  Feld
- **Schutz der Datendateien** über Windows Hello, den macOS-Schlüsselbund, den
  Secret Service unter Linux (ersatzweise ein Master-Kennwort) bzw. den Schlüsselbund
  von iOS; App-Sperre unter Windows (Windows Hello) und auf iPhone/iPad (Face ID, Touch ID)
- **Kennwörter aus Vaultwarden** oder Bitwarden: Der Host nennt nur den Eintrag, das
  Kennwort holt die App beim Verbinden (neu in 2.6.0, geprüft mit Vaultwarden)

**Was gibt es wo:** Die Tabelle in
[FUNKTIONEN.md › Was gibt es wo](docs/FUNKTIONEN.md#was-gibt-es-wo) zeigt die
Unterschiede zwischen Windows, macOS, Linux und iPhone/iPad.

---

## Bilder

Alle Aufnahmen zeigen den Vorschaumodus der App mit erfundenen Beispieldaten
(Adressen aus den Dokumentationsbereichen `192.0.2.0/24` und `203.0.113.0/24`,
Namen unter `example.org`).

| | |
|---|---|
| ![Hostliste (macOS)](docs/bilder/macos-hosts.png) Hostliste (macOS) | ![Kacheln (macOS)](docs/bilder/macos-kacheln.png) Hostliste als Kacheln (macOS) |
| ![Terminal (macOS)](docs/bilder/macos-terminal.png) Terminal mit Snippet-Leiste (macOS) | ![Geteilte Ansicht (macOS)](docs/bilder/macos-split.png) Geteilte Ansicht (macOS) |
| ![Dateien (macOS)](docs/bilder/macos-dateien.png) Dateien per SFTP (macOS) | ![Snippets (macOS)](docs/bilder/macos-snippets.png) Snippets und Bibliothek (macOS) |
| ![Host-Editor (macOS)](docs/bilder/macos-editor-rdp.png) Host-Editor, Remotedesktop (macOS) | ![Host-Editor (macOS)](docs/bilder/macos-editor-rustdesk.png) Host-Editor, RustDesk (macOS) |
| ![Verbindung prüfen (macOS)](docs/bilder/macos-pruefen.png) Verbindung prüfen (macOS) | ![Alle prüfen (macOS)](docs/bilder/macos-alle-pruefen.png) Alle prüfen (macOS) |
| ![Schlüssel (macOS)](docs/bilder/macos-schluessel.png) SSH-Schlüssel (macOS) | ![Synchronisierung (macOS)](docs/bilder/macos-sync.png) Synchronisierung (macOS) |
| ![Befehlszeile (macOS)](docs/bilder/macos-palette.png) Befehlszeile Strg/Cmd+K (macOS) | ![Einstellungen (macOS)](docs/bilder/macos-einstellungen.png) Einstellungen (macOS) |
| ![Hostliste (Linux)](docs/bilder/linux-hosts.png) Hostliste (Linux) | ![Terminal (Linux)](docs/bilder/linux-terminal.png) Terminal (Linux) |
| ![Dateien (Linux)](docs/bilder/linux-dateien.png) Dateien (Linux) | ![Einstellungen (Linux)](docs/bilder/linux-einstellungen.png) Einstellungen (Linux) |
| ![Host-Editor SMB (macOS)](docs/bilder/macos-editor-smb.png) Host-Editor, Dateifreigabe (macOS) | ![Mehrfach eingetragen (macOS)](docs/bilder/macos-doppelt.png) Mehrfach eingetragene Rechner (macOS) |
| ![Wecken und verbinden (macOS)](docs/bilder/macos-wecken.png) Wecken und verbinden (macOS) | ![Schlafen legen (macOS)](docs/bilder/macos-schlafen.png) Nach der Sitzung wieder schlafen legen (macOS) |
| ![Ein Befehl, viele Rechner (macOS)](docs/bilder/macos-sammelbefehl.png) Ein Befehl, viele Rechner (macOS) | ![Vaultwarden-Eintrag (macOS)](docs/bilder/macos-tresor-eintrag.png) Kennwort aus Vaultwarden, Eintrag am Host (macOS) |
| ![Sicherheit und Freigaben (macOS)](docs/bilder/macos-sicherheit.png) Einstellungen, Sicherheit und Freigaben (macOS) | ![Neuer SSH-Server (macOS)](docs/bilder/macos-neuer-server.png) Neuer SSH-Server: Fingerabdruck vergleichen (macOS) |

**Windows**

| | |
|---|---|
| ![Hostliste (Windows)](docs/bilder/windows-hosts.png) Hostliste (Windows) | ![Terminal (Windows)](docs/bilder/windows-terminal.png) Terminal mit Snippet-Leiste (Windows) |
| ![Geteilte Ansicht (Windows)](docs/bilder/windows-split.png) Geteilte Ansicht (Windows) | ![Host-Editor RDP (Windows)](docs/bilder/windows-editor-rdp.png) Host-Editor, Remotedesktop (Windows) |
| ![Einstellungen (Windows)](docs/bilder/windows-einstellungen.png) Einstellungen (Windows) | ![Sperre (Windows)](docs/bilder/windows-sperre.png) Sperrbildschirm mit Windows Hello |

**iPhone** (Stand des Quelltexts)

| | | | |
|---|---|---|---|
| ![Hosts](docs/bilder/ios-hosts.png) Hosts | ![Arbeitsbereich](docs/bilder/ios-arbeitsbereich.png) Arbeitsbereich | ![Verbindung prüfen](docs/bilder/ios-pruefen.png) Verbindung prüfen | ![Snippets](docs/bilder/ios-snippets.png) Snippets |
| ![Schlüssel](docs/bilder/ios-schluessel.png) Schlüssel | ![Sync](docs/bilder/ios-sync.png) Sync | ![Verlauf](docs/bilder/ios-verlauf.png) Verlauf | ![Einstellungen](docs/bilder/ios-einstellungen.png) Einstellungen |
| ![Alle prüfen](docs/bilder/ios-alle-pruefen.png) Alle prüfen | ![Ein Befehl, viele Rechner](docs/bilder/ios-sammelbefehl.png) Ein Befehl, viele Rechner | | |

**Helle Darstellung**

| | |
|---|---|
| ![Hostliste mit Einzelheiten, hell (macOS)](docs/bilder/macos-details-hell.png) Hostliste mit Einzelheiten, hell (macOS) | ![Alle prüfen, hell (macOS)](docs/bilder/macos-alle-pruefen-hell.png) Alle prüfen, hell (macOS) |

**English interface**

| | |
|---|---|
| ![Host list with details (macOS)](docs/bilder/en/macos-details.png) Host list with details (macOS) | ![Host list with details, light (macOS)](docs/bilder/en/macos-details-light.png) Host list with details, light (macOS) |
| ![Edit host (macOS)](docs/bilder/en/macos-host-form.png) Edit host (macOS) | ![Quick connect with Ctrl/Cmd+K (macOS)](docs/bilder/en/macos-quick-connect.png) Quick connect with Ctrl/Cmd+K (macOS) |
| ![Terminal with snippets (macOS)](docs/bilder/en/macos-terminal.png) Terminal with snippets (macOS) | ![New workspace (macOS)](docs/bilder/en/macos-workspace.png) New workspace (macOS) |
| ![Files over SFTP (macOS)](docs/bilder/en/macos-files.png) Files over SFTP (macOS) | ![One command on several hosts (macOS)](docs/bilder/en/macos-snippet-targets.png) One command on several hosts (macOS) |
| ![Check all hosts (macOS)](docs/bilder/en/macos-check-all.png) Check all hosts (macOS) | ![Sync and backup (macOS)](docs/bilder/en/macos-sync.png) Sync and backup (macOS) |
| ![Wake and connect (macOS)](docs/bilder/en/macos-wake.png) Wake and connect (macOS) | ![Results of one command (macOS)](docs/bilder/en/macos-one-command.png) Results of one command on several hosts (macOS) |
| ![Security and sharing (macOS)](docs/bilder/en/macos-security.png) Settings, security and sharing (macOS) | ![New SSH server (macOS)](docs/bilder/en/macos-new-server.png) New SSH server: compare the fingerprint (macOS) |

| | | |
|---|---|---|
| ![Hosts (iPhone)](docs/bilder/en/ios-hosts.png) Hosts (iPhone) | ![Workspace (iPhone)](docs/bilder/en/ios-workspace.png) Workspace (iPhone) | ![Snippets (iPhone)](docs/bilder/en/ios-snippets.png) Snippets (iPhone) |

Weitere Aufnahmen liegen in [`docs/bilder/`](docs/bilder/), englische in [`docs/bilder/en/`](docs/bilder/en/).

---

## Installation

Dieses Repository enthält den Quelltext; fertige Pakete baut man selbst (siehe
[Bauen](#bauen)).

| System | Voraussetzung | Installieren |
|---|---|---|
| **Windows** 10/11 (x64) | Windows Hello (PIN genügt), WebView2-Laufzeit (in Windows 11 enthalten) | `Remotes-Commander-Setup.exe` ausführen – für den angemeldeten Benutzer, ohne Administratorrechte |
| **macOS** 11 oder neuer, Apple-Chip oder Intel | – | `.dmg` öffnen, App in *Programme* ziehen; beim ersten Start unter *Systemeinstellungen › Datenschutz & Sicherheit* „Dennoch öffnen“ (nicht notarisiert) |
| **Linux** Ubuntu 22.04 oder neuer (x86_64) und verwandte | ein Desktop; `ssh`/`sftp` (OpenSSH-Client) | `sudo apt install ./remotes-commander_<fassung>_amd64.deb` |
| **iPhone/iPad** | eigenes Apple-Entwicklerkonto zum Signieren | aus Xcode auf das Gerät bringen |

Für SSH, SFTP und Portweiterleitung nutzt die Desktop-App das **OpenSSH-Programm des
Systems** (unter Windows das eingebaute OpenSSH). Für PowerShell-Remoting auf macOS und
Linux wird `pwsh` gebraucht.

Eine Anleitung vom ersten Start bis zum Abgleich mehrerer Geräte steht in
**[docs/ANLEITUNG-SCHRITT-FUER-SCHRITT.md](docs/ANLEITUNG-SCHRITT-FUER-SCHRITT.md)**.

---

## Bauen

Voraussetzung ist überall [Rust](https://rustup.rs) (stable).

```bash
cargo test            # Tests der Desktop-App
cargo build --release # Desktop-App für das laufende System
```

| Ziel | Werkzeug | Ergebnis |
|---|---|---|
| Windows (auf Windows) | `make-installer.cmd` (MSVC, Windows SDK) | `dist\Remotes-Commander-Setup.exe` |
| Windows (ohne Windows) | `bash make-windows-quer.sh` – Linux-Container mit MinGW, braucht nur Docker | `dist/windows/` mit Setup, Programm und `WebView2Loader.dll` |
| Linux | `bash make-linux-deb.sh` – Ubuntu-22.04-Container, braucht nur Docker (läuft auch auf ARM-Rechnern als amd64) | `dist/linux/remotes-commander_<fassung>_amd64.deb` |
| macOS | `bash make-macos-app.sh` – Xcode-Befehlszeilenwerkzeuge und libvpx aus vcpkg für das RustDesk-Bild (`RD_OHNE_VPX=1` baut ohne, nur zum Testen) | `dist/Remotes! Commander.app` und `.dmg`, eine App für Apple-Chip und Intel |
| iPhone/iPad | zuerst `ios/rustdesk-unterbau/bauen.sh` (baut RustDesks Bibliothek samt RDP-Kern zu einem XCFramework; der erste Lauf dauert lange), dann `ios/projekt.sh` (braucht `brew install xcodegen`) und `ios/Remotes Commander.xcodeproj` in Xcode öffnen | App; Bundle-ID und Team in `Package.swift` auf die eigenen setzen |
| Sync-Server | `cargo test --manifest-path server/Cargo.toml`, `docker build -t remotes-commander-sync server` | Docker-Abbild |

Übersetzen der iOS-App ohne Signatur (für den Simulator):

```bash
cd ios
./projekt.sh
xcodebuild -project "Remotes Commander.xcodeproj" -scheme "Remotes Commander" \
  -destination "generic/platform=iOS Simulator" ARCHS=arm64 \
  CODE_SIGNING_ALLOWED=NO build
```

Die Desktop-App ausprobieren, ohne eigene Daten anzulegen:

```bash
cargo run --release -- --demo
```

---

## Einrichten und Betrieb

### Daten

| System | Datenordner |
|---|---|
| Windows | `%APPDATA%\Remotes Commander` |
| macOS | `~/Library/Application Support/Remotes Commander` |
| Linux | `~/.config/Remotes Commander` |

Hosts, Kennwörter und Einstellungen werden nur verschlüsselt geschrieben. Lesbar bleiben
Startprotokoll und Fenstergröße im selben Ordner, die Dateien in `~/.ssh` – und eine
Hostliste, die man selbst mit `--hostliste` schreiben lässt. Sichern lässt sich alles über
*Sync › Import / Export › Backup erstellen* (verschlüsselte `.sshc`-Datei).

### Sync-Server

Der Server liegt in [`server/`](server/) und läuft in Docker. Er hält eine einzige,
auf den Geräten verschlüsselte Datei, zählt die Stände und weckt wartende Geräte, sobald
sich etwas ändert. Er gehört hinter einen HTTPS-Proxy mit gültigem Zertifikat oder in
ein VPN – nicht ins offene Internet.

```bash
# Zugangsschlüssel erzeugen (der Dienst läuft als Benutzer 10001)
sudo install -d -m 0750 -o 10001 -g 10001 /etc/remotes-commander-sync
( umask 077; openssl rand -hex 32 | sudo tee /etc/remotes-commander-sync/token >/dev/null )
sudo chown 10001:10001 /etc/remotes-commander-sync/token
sudo chmod 0400 /etc/remotes-commander-sync/token

# Starten und prüfen
cd server && docker compose up -d --build
curl http://127.0.0.1:8797/health
```

Einzelheiten – Einstellungen, Schnittstelle, Zugangsschlüssel erneuern, Verhalten nach
einem Absturz – stehen in **[server/LIESMICH.md](server/LIESMICH.md)**.

In der App: *Sync › Gemeinsamer Speicherort* › „Sync-Server“, Adresse und
Zugangsschlüssel eintragen, auf dem ersten Gerät ein **Sync-Passwort** festlegen und
**Speicherort anlegen**, auf jedem weiteren Gerät **Gerät registrieren**.

---

## Konfiguration

Die meisten Einstellungen stehen in der App unter *Optionen* und gelten sofort. Dazu
kommen Umgebungsvariablen und Aufrufe der Desktop-App:

| Variable | Wirkung |
|---|---|
| `RC_DATA_DIR` | anderer Datenordner (Tests, zweites Profil) |
| `RC_UPDATE_URL` | Adresse eines eigenen Update-Servers; ohne sie weist die App nur auf neue Fassungen bei GitHub hin |
| `RC_UPDATE=0` | gar nicht nach neuen Fassungen fragen |
| `RC_RDP=eigen` | unter Windows den eigenen RDP-Kern statt des Windows-Steuerelements |
| `RC_RDP_TON=0`, `RC_RDP_SCHARF=0` | Ton bzw. scharfes Bild beim eigenen RDP-Kern abschalten (etwa für xrdp) |
| `RC_RUSTDESK_RELAY=1` | RustDesk immer über das Relay verbinden |
| `RC_SCHUTZ=master` | Master-Kennwort statt Kennwortspeicher des Systems |
| `RC_RENDERER=d3d` | unter Windows Direct3D statt OpenGL |

| Aufruf | Wirkung |
|---|---|
| `--demo` | Beispiel-Hosts, speichert keine Änderungen |
| `--screenshot bild.png [--view …]` | Bild des Fensters speichern und enden |
| `--pruefe-alle [--demo]` | „Alle prüfen“ ohne Fenster; Rückgabewert 1, wenn etwas nicht stimmt |
| `--hostliste [datei]` | Hosts als Tabelle, ohne Geheimes |
| `--hostplan plan.json [--anwenden]` | Hostliste nach einem Plan aufräumen (ohne `--anwenden` nur Vorschau) |
| `--fassung`, `--version` | Fassung ausgeben |

**Neue Fassungen:** Die Desktop-App fragt einmal am Tag bei GitHub nach der neuesten
Fassung und zeigt einen Hinweis mit Link; geladen und eingespielt wird nichts. Das lässt
sich unter *Einstellungen › Sicherheit und Freigaben* abschalten.

**Eigener Update-Server:** Dieser Weg prüft eine Ed25519-Signatur über die Prüfsummen jeder
Fassung. Die öffentlichen Schlüssel in `src/updates.rs` gehören zu den Fassungen des
ursprünglichen Autors; wer selbst Fassungen verteilt, erzeugt ein eigenes
Schlüsselpaar und trägt den eigenen öffentlichen Schlüssel ein (Einzelheiten in
[FUNKTIONEN.md › Updates](docs/FUNKTIONEN.md#updates)).

---

## Sicherheit

- Kennwörter, Sync-Passwort und Zugangsschlüssel liegen nur verschlüsselt auf der
  Platte (siehe [Schutz der gespeicherten Daten](docs/FUNKTIONEN.md#schutz-der-gespeicherten-daten)).
- Der Abgleich ist Ende-zu-Ende-verschlüsselt; der Server sieht nur die Nummer des
  Stands, die Zeit, das schreibende Gerät und die Liste der Geräte.
- Bei einem **neuen** SSH-Server zeigt die App den Fingerabdruck und fragt; ein
  **geänderter** Hostschlüssel wird nie von selbst bestätigt. Ein geändertes RDP- oder
  Web-Zertifikat gilt erst nach Zustimmung.
- Was von selbst geschieht und was vorher gefragt wird, steht gesammelt unter
  *Einstellungen › Sicherheit und Freigaben* – auch, was Remotedesktop-Rechner von diesem
  Gerät benutzen dürfen.
- Anmeldedaten für Weboberflächen werden nur auf genau der gespeicherten Adresse
  eingetragen.

Fehler in der Sicherheit bitte nicht als öffentliches Issue melden, sondern über die
private Meldefunktion von GitHub (*Security › Report a vulnerability*); Näheres in
[SECURITY.md](SECURITY.md).

---

## Fehler melden und Vorschläge

Fehler, Verbesserungsvorschläge und Fragen zur Bedienung bitte unter
[*Issues › New issue*](https://github.com/pksledge/remotes-commander/issues/new/choose)
melden – dort gibt es für jedes ein kurzes Formular. Jede Meldung wird gesichtet und
bekommt *angenommen* oder *abgelehnt*, mit Begründung; Korrekturen kommen gesammelt in
die nächste Fassung. Bitte keine echten Adressen, Benutzernamen oder Kennwörter in eine
Meldung schreiben.

---

## Aufbau des Repositorys

```
src/            Desktop-App (Rust, eframe/egui)
vendor/         rd_core: RustDesk-kompatibler Kern; rdp_core: RDP-Kern auf IronRDP
installer/      Windows-Setup
server/         Sync-Server mit Dockerfile und docker-compose.yml
ios/            iPhone-/iPad-App (SwiftUI) und ihre Bibliotheken
linux/          Paketierung für Linux
windows-quer/   Baucontainer für Windows ohne Windows
werkzeuge/      Hilfsskript für PowerShell-Remoting
docs/           Anleitungen, Funktionsbeschreibung, Bilder, Testvektor
EXPORT-FORMAT.md  Format des Backups und der Abgleichsdatei
```

---

## Weitere Dokumentation

| Datei | Inhalt |
|---|---|
| [docs/FUNKTIONEN.md](docs/FUNKTIONEN.md) | alle Funktionen, je Plattform, mit Bildern |
| [docs/ANLEITUNG-SCHRITT-FUER-SCHRITT.md](docs/ANLEITUNG-SCHRITT-FUER-SCHRITT.md) | vom ersten Start bis zum Abgleich mehrerer Geräte |
| [server/LIESMICH.md](server/LIESMICH.md) | Sync-Server einrichten und betreiben |
| [EXPORT-FORMAT.md](EXPORT-FORMAT.md) | Format des Backups und der Abgleichsdatei |
| [docs/ONEDRIVE-DATEIFORMAT.md](docs/ONEDRIVE-DATEIFORMAT.md) | historisch: Format des Vorgängers, mit Testvektor in `docs/testvector/` |
| [vendor/rd_core/MECHANICS.md](vendor/rd_core/MECHANICS.md) | wie der RustDesk-kompatible Kern arbeitet |

---

## Lizenz

**GNU Affero General Public License v3.0** – siehe [LICENSE](LICENSE).

Die Desktop-App enthält einen RustDesk-kompatiblen Kern (`vendor/rd_core`, nach dem
öffentlichen RustDesk-Quelltext, AGPL-3.0 – was wovon abgeleitet ist, steht in
`vendor/rd_core/HERKUNFT.md`), die iPhone-/iPad-App bindet RustDesks
Bibliothek ein (AGPL-3.0). Deshalb steht das ganze Programm unter der AGPL-3.0: Wer eine
geänderte Fassung weitergibt oder als Dienst über ein Netz anbietet, muss den
vollständigen Quelltext dieser Fassung unter derselben Lizenz zugänglich machen.

Weitere fremde Teile und ihre Lizenzen:

| Teil | Lizenz |
|---|---|
| IronRDP (`vendor/ironrdp-*`, genutzt vom RDP-Kern `vendor/rdp_core`) | MIT oder Apache-2.0 |
| libvpx (Bilddecoder für RustDesk, statisch eingebunden) | BSD-3-Clause mit Patentlizenz |
| WebView2Loader.dll (Windows, aus Microsofts Paket Microsoft.Web.WebView2) | Microsofts Weitergabebedingungen (BSD-artig) |
| libsmb2 mit AMSMB2 (iPhone/iPad, SMB) | LGPL-2.1 – Herkunft und Änderungen in `ios/vendor/AMSMB2/HERKUNFT.md` |
| Rust-Abhängigkeiten aus crates.io | jeweils eigene Lizenzen |

Alle fremden Teile der Desktop-Pakete stehen mit Lizenz und Lizenztext in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) (erzeugt von
`werkzeuge/fremdlizenzen.py` aus `Cargo.lock`). Jedes Paket enthält diese Datei, die
LICENSE und `QUELLTEXT.txt` mit dem Weg zum Quelltext genau dieser Fassung.

„RustDesk“, „TeamViewer“, „Windows“, „macOS“, „iPhone“ und „iPad“ sind Marken ihrer
jeweiligen Inhaber; dieses Projekt steht mit ihnen in keiner Verbindung.
