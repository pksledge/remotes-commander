# Remotes! Commander 2 – Schritt für Schritt

Vom ersten Start bis zum Abgleich zwischen mehreren Geräten. Was die App im Einzelnen
kann, steht in [FUNKTIONEN.md](FUNKTIONEN.md).

Ein Handbuch zum Durchblättern gibt es als PDF: **[Deutsch](manual-de.pdf)** · **[English](manual-en.pdf)**.

---

## 1. Installieren

| System | So geht's |
|---|---|
| **Windows** | `Remotes-Commander-<fassung>-Windows-Setup.exe` ausführen. Installiert wird für den angemeldeten Benutzer, ohne Administratorrechte; Verknüpfungen im Startmenü und auf dem Desktop. Entfernen unter *Einstellungen › Apps*. |
| **macOS** | Die `.dmg` öffnen und *Remotes! Commander* in den Ordner *Programme* ziehen. Die App ist nicht von Apple notarisiert. Beim ersten Start meldet macOS deshalb, es könne nicht überprüfen, ob sie frei von Schadsoftware ist: auf *Fertig* klicken, dann *Systemeinstellungen › Datenschutz & Sicherheit* öffnen und unten bei *Remotes! Commander* auf *Dennoch öffnen* klicken (danach einmal mit dem Kennwort oder Touch ID bestätigen). Bis macOS 14 genügt auch Rechtsklick auf die App › *Öffnen*. |
| **Linux** | `sudo apt install ./remotes-commander_<fassung>_amd64.deb` (Ubuntu 22.04 und neuer, x86_64). |
| **Arch Linux** | `sudo pacman -U ./remotes-commander-bin-<fassung>-1-x86_64.pkg.tar.zst` (x86_64, ab 2.2.16). Das `PKGBUILD` liegt im Release daneben, falls man selbst bauen will. |
| **iPhone/iPad** | Aus dem Quelltext mit Xcode bauen und mit dem eigenen Apple-Entwicklerkonto signieren (siehe [README](../README.md#bauen)). |

Fertige Pakete gibt es unter [Releases](https://github.com/pksledge/remotes-commander/releases)
(mit `SHA256SUMS.txt`) und auf [www.remotes-commander.de/download](https://www.remotes-commander.de/download);
selbst bauen geht wie in der README unter [*Bauen*](../README.md#bauen).

## 2. Erster Start

Beim ersten Start legt die App ihren Datenordner an und schützt ihn:

- **Windows:** Bestätigung mit Windows Hello (PIN, Gesicht oder Fingerabdruck). Ohne
  Windows Hello startet die App nicht.
- **macOS:** Der Schlüssel der Daten kommt in den Schlüsselbund. macOS fragt unter
  Umständen einmal, ob die App darauf zugreifen darf.
- **Linux:** Der Schlüssel kommt in den Schlüsselbund des Desktops (Secret Service).
  Gibt es keinen, fragt die App nach einem **Master-Kennwort** (mindestens 8 Zeichen).

Wer die App erst ansehen will, ohne etwas einzutragen, startet sie mit `--demo`: Dann
zeigt sie Beispiel-Hosts und speichert keine Änderungen.

```bash
remotes-commander --demo                                                  # Linux
"/Applications/Remotes! Commander.app/Contents/MacOS/Remotes! Commander" --demo   # macOS
```

Unter Windows: `Remotes-Commander.exe --demo` im Installationsordner.

## 3. Den ersten Host anlegen

1. In der Hostliste oben **+ Neuer Host** wählen (Strg+N).
2. Auf der Seite *Allgemein* eine **Bezeichnung** und die **Adresse** eintragen (IP,
   Hostname oder ein Alias aus `~/.ssh/config`). Gruppe, Tags und Art des Geräts sind
   freiwillig.
3. Für jede Verbindungsart, die der Rechner kennt, die Seite öffnen und den Schalter
   einschalten: **SSH** (Benutzer, Port, Schlüssel), **Remotedesktop**, **VNC**,
   **RustDesk** (ID), **TeamViewer**, **PowerShell**, **Dateifreigabe** oder
   **Weboberflächen** (mit Vorlagen für gängige Geräte).
4. Kennwörter sind freiwillig. Bleibt ein Feld leer, fragt die App beim Verbinden.
5. **Speichern.** Ein Klick auf ein Symbol in der Hostliste öffnet die Verbindung im
   Tab.

Hosts aus `~/.ssh/config` übernimmt die App von selbst; das lässt sich in den
Einstellungen abschalten.

**Tipp:** Im Suchfeld verbindet `benutzer@adresse` und Enter direkt per SSH, auch ohne
gespeicherten Host. **Strg+K** (am Mac Cmd+K) sucht einen Host und verbindet.

## 4. Prüfen, ob alles erreichbar ist

- Das **Zeichen** am Bild jedes Hosts zeigt, ob sein Port antwortet: grüner Haken oder
  gelbes Dreieck.
- **Verbindung prüfen** im Detailbereich zeigt Schritt für Schritt, was die App
  versuchen würde: Namensauflösung, Ports, SSH-Hostschlüssel, Anmeldung mit Schlüssel,
  Webseiten. Nichts wird dabei verändert.
- **Alle prüfen** über der Hostliste macht das für alle gezeigten Hosts.

## 5. Sichern

*Sync › Import / Export › Backup erstellen …*

1. Ein Passwort vergeben (mindestens 8 Zeichen) und zweimal eingeben. **Das Passwort im
   Kennwortmanager ablegen** – ohne es lässt sich das Backup nicht öffnen.
2. Auf Wunsch die **SSH-Schlüssel** sowie `.ssh/config` und `known_hosts` einschließen.
3. Speicherort wählen.

Die Datei (`.sshc`) ist mit AES-256-GCM verschlüsselt und enthält Hosts samt
gespeicherter Kennwörter, Gruppen, Snippets, Portweiterleitungen, Einstellungen und
Verlauf. Jede Fassung der App liest sie (*Backup einlesen*: zusammenführen oder
ersetzen).

## 6. Mehrere Geräte abgleichen

Für den Abgleich braucht es einen von zwei Speicherorten:

- einen **eigenen Sync-Server** (Ordner [`server/`](../server/LIESMICH.md), läuft in
  Docker) – für Desktop und iPhone/iPad, oder
- einen **gemeinsamen Ordner**, den ein Werkzeug wie Syncthing auf allen Geräten gleich
  hält – nur Desktop.

Mit Sync-Server:

1. Den Server einrichten, wie in [`server/LIESMICH.md`](../server/LIESMICH.md)
   beschrieben. Dabei entsteht der **Zugangsschlüssel**.
2. Auf dem **ersten Gerät**: *Sync › Gemeinsamer Speicherort*, „Sync-Server“ wählen,
   Adresse (z. B. `https://sync.example.com`) und Zugangsschlüssel eintragen,
   **Verbindung prüfen**. Dann ein **Sync-Passwort** festlegen und **Speicherort
   anlegen**.
3. Auf **jedem weiteren Gerät** dieselbe Adresse, denselben Zugangsschlüssel und
   dasselbe Sync-Passwort eingeben und **Gerät registrieren**. Vorhandene Hosts werden
   zusammengeführt, nicht verdoppelt.

Ab dann erscheinen Änderungen nach wenigen Sekunden auf allen Geräten. Verschlüsselt
wird auf den Geräten; der Server sieht den Inhalt nicht. Das Zeichen oben rechts zeigt
den Zustand des Abgleichs.

**SSH-Schlüssel** reisen nur mit, wenn sie auf einem Gerät unter *Schlüssel* zum Teilen
freigegeben sind („Mit meinen Geräten teilen“).

## 7. Wenn etwas nicht klappt

- **SSH meldet einen geänderten Hostschlüssel:** Die App bestätigt das nie von selbst.
  Erst prüfen, ob der Server neu aufgesetzt wurde; dann den alten Eintrag unter
  *Bekannt* löschen.
- **Der Abgleich meldet „Der Zugangsschlüssel stimmt nicht“:** Der Schlüssel auf dem
  Server wurde erneuert. Unter *Sync › Adresse oder Zugangsschlüssel ändern* den neuen
  Wert eintragen; das Gerät bleibt registriert.
- **Die App startet unter Windows nicht:** Der Grund steht in `start.log` im
  Datenordner (`%APPDATA%\Remotes Commander`).
- **Ein anderer Datenordner** zum Ausprobieren: `RC_DATA_DIR=/pfad/zum/ordner`.
