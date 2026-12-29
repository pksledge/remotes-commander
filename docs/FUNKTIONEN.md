# Remotes! Commander 2 – Funktionen

Diese Beschreibung gibt den Stand des Quelltexts wieder (Desktop-App 2.6.1,
Sync-Server 1.5.3). Sie beschreibt, was der Code tut – nicht, was geplant ist.

## Inhalt

1. [Was die App ist](#was-die-app-ist)
2. [Hosts und Gruppen](#hosts-und-gruppen)
3. [Verbindungsarten](#verbindungsarten)
4. [Terminal](#terminal)
5. [Dateien übertragen](#dateien-übertragen)
6. [Snippets und Bibliothek](#snippets-und-bibliothek)
7. [Portweiterleitung, bekannte Hosts, Verlauf](#portweiterleitung-bekannte-hosts-verlauf)
8. [SSH-Schlüssel](#ssh-schlüssel)
9. [Erreichbarkeit prüfen](#erreichbarkeit-prüfen)
10. [Hostplan und Hostliste](#hostplan-und-hostliste)
11. [Backup, Export und Import](#backup-export-und-import)
12. [Synchronisierung zwischen Geräten](#synchronisierung-zwischen-geräten)
13. [Schutz der gespeicherten Daten](#schutz-der-gespeicherten-daten)
14. [App-Sperre](#app-sperre)
15. [Updates](#updates)
16. [Einstellungen und Darstellung](#einstellungen-und-darstellung)
17. [Die App für iPhone und iPad](#die-app-für-iphone-und-ipad)
18. [Der Sync-Server](#der-sync-server)
19. [Was gibt es wo](#was-gibt-es-wo)
20. [Befehlszeile und Umgebungsvariablen](#befehlszeile-und-umgebungsvariablen)
21. [Bauen](#bauen)
22. [Lizenz](#lizenz)

---

## Was die App ist

Remotes! Commander 2 (kurz RC2) ist ein Verbindungsmanager. Ein Rechner wird einmal
als **Host** eingetragen; danach erreicht man ihn aus einem Fenster auf allen Wegen,
die für ihn eingerichtet sind:

- **SSH** im eingebauten Terminal
- **Dateien** per SFTP, dazu die **Dateifreigabe** (SMB) des Rechners
- **Remotedesktop** (RDP) zu Windows-Rechnern
- **VNC**, auch die Bildschirmfreigabe eines Mac
- **RustDesk**, eingebaut, ohne dass RustDesk installiert sein muss
- **TeamViewer** über Partner-ID oder Sitzungslink
- **PowerShell-Remoting** (WinRM) zu Windows-Rechnern
- **Weboberflächen** des Geräts (Hypervisor, Backup-Server, Router, NAS …) mit
  ausgefüllter Anmeldung

Die Verbindungen öffnen sich als **Tabs** im selben Fenster. Zwei Tabs lassen sich
nebeneinander zeigen und als **Arbeitsbereich** speichern.

Es gibt zwei Anwendungen, die dieselben Daten verwenden:

- die **Desktop-App** für Windows, macOS und Linux (Rust mit egui, Ordner `src/`)
- die **App für iPhone und iPad** (SwiftUI, Ordner `ios/`)

Dazu kommt ein kleiner, selbst betriebener **Sync-Server** (Ordner `server/`), über den
die Geräte ihre Daten verschlüsselt abgleichen.

Die Oberfläche der Desktop-App gibt es auf Deutsch und Englisch (seit 2.2.17). Sie folgt
der Systemsprache; unter Optionen → Darstellung → „Sprache · Language“ lässt sie sich je
Gerät fest einstellen. Die App für iPhone und iPad gibt es ebenso in beiden Sprachen.

Seit 2.5.0 beginnt jede Übersicht mit einem Satz, wie es steht. Zustände haben überall
eine eigene Form und Farbe: Kreis mit Haken (in Ordnung), Dreieck (braucht einen Blick),
Achteck mit Kreuz (gestört), Kreis mit Strich (nicht bekannt oder nicht eingerichtet).

![Hostliste (macOS)](bilder/macos-hosts.png)

---

## Hosts und Gruppen

### Die Hostliste

Links steht die Navigationsleiste mit den Bereichen *Hosts, Dateien, Schlüssel, Tunnel,
Snippets, Bekannt, Verlauf* sowie *Optionen* (Einstellungen) und *Sync* (Import, Export,
Synchronisierung).

Die Seite *Hosts* hat drei Spalten:

- **links** die Auswahl: *Alle Hosts, Favoriten, Zuletzt verbunden*, die Gruppen
  (einschließlich *Ohne Gruppe*), die Verbindungsarten, die Tags und – sobald es solche
  Einträge gibt – *Mehrfach eingetragen*
- **in der Mitte** die Hosts als **Liste** oder als **Kacheln**, mit einem Piktogramm je
  Verbindungsart und einem Zeichen für die Erreichbarkeit
- **rechts** alles zum gewählten Host: Verbindungen, Adressen, Sprung-Host,
  MAC-Adresse, Schlüssel, zweite Adresse, letzte Sitzung, letzter Versuch, Notizen.
  Der Bereich lässt sich ausblenden.

Ein Klick auf ein Piktogramm öffnet die Verbindung im Tab, ein Rechtsklick im Vollbild
oder im eigenen Fenster des jeweiligen Programms.

Die Liste lässt sich sortieren (A–z, Z–a, neueste zuerst, älteste zuerst). Das Suchfeld
sucht in Name, Adresse, Gruppe, Tags und Notizen. Steht dort `benutzer@adresse`, verbindet
Enter direkt per SSH (**Schnellverbindung**), auch ohne gespeicherten Host.

**Strg+K** (am Mac Cmd+K) öffnet eine Befehlszeile, um einen Host zu suchen und zu
verbinden.

### Was zu einem Host gehört

![Host-Editor, Seite Allgemein (macOS)](bilder/macos-editor-ssh.png)

Der Host-Editor hat eine Seite je Verbindungsart, jede mit eigenem Schalter. Auf der
Seite *Allgemein* stehen:

- Bezeichnung, Adresse (IP, Hostname oder SSH-Alias aus `~/.ssh/config`)
- **zweite Adresse** – wird genommen, wenn die erste nicht antwortet (etwa der Name im
  VPN, wenn man unterwegs ist)
- Gruppe, Tags, Farbe, Art des Geräts (Linux, Windows, Mac, Router, NAS, VM, Cloud –
  bestimmt das Bild)
- Favorit, freie Notizen
- **MAC-Adresse** für Wake-on-LAN; „Aus dem Netz lesen“ liest sie aus, solange der
  Rechner eingeschaltet ist und im selben Netz steht

Zur SSH-Seite gehören Port, Benutzer, Schlüsseldatei, Sprung-Host (`ssh -J`),
Agent-Weiterleitung (`ssh -A`), ein Befehl, der nach der Anmeldung ausgeführt wird, und
auf Wunsch ein gespeichertes Kennwort.

Für jede Verbindungsart lassen sich Kennwörter speichern (SSH, Windows, RustDesk,
TeamViewer, VNC, Webseiten). Leere Felder bedeuten: beim Verbinden fragen.

![Hostliste als Kacheln (Linux)](bilder/linux-kacheln.png)

Hosts lassen sich **duplizieren** (die Kopie heißt „… Kopie“, „… Kopie 2“ usw.).

### Hosts aus `.ssh/config`

Neue Einträge der SSH-Konfiguration des Rechners werden automatisch als Hosts
übernommen. Ein gelöschter Host wird dabei nicht wieder angelegt. Das lässt sich je
Gerät abschalten; *Import / Export › Hosts aus der SSH-Konfiguration* übernimmt sie von
Hand, auch aus einer anderen Datei im ssh-config-Format. Vorher zeigt die App, welche
Hosts dazukommen (siehe [Backup einlesen](#backup-einlesen)).

### Mehrfach eingetragene Rechner

![Mehrfach eingetragene Rechner (macOS)](bilder/macos-doppelt.png)

Die Ansicht *Mehrfach eingetragen* zeigt Einträge, die auf denselben Rechner zeigen
(gleiche Adresse; Namen aus `.ssh/config` werden dafür aufgelöst).

### Wake-on-LAN

Ist eine MAC-Adresse eingetragen, weckt *Aufwecken* den Rechner. Die Desktop-App sendet
dazu selbst ein „Magic Packet“ als UDP-Broadcast. Das erreicht nur Rechner im selben
Netzsegment, und der Rechner muss das Wecken über das Netz erlauben.

![Wecken und verbinden (macOS)](bilder/macos-wecken.png)

**Wecken und verbinden:** Antwortet ein Rechner mit MAC-Adresse nicht, weckt ihn ein
Klick auf die Verbindung. Die App wartet bis zu drei Minuten auf seine Antwort und öffnet
die Verbindung dann von selbst.

**Schlafen legen:** Am Host lässt sich ein Befehl eintragen, der ihn schlafen legt; er
läuft per SSH. Ist die letzte Verbindung zu einem so geweckten Rechner zu, fragt die App,
ob er wieder schlafen soll. Üblich sind `systemctl suspend` (Linux) und
`pmset sleepnow` (Mac). Windows überhört diese Bitte aus einer SSH-Sitzung: Dort legt man
in der Aufgabenplanung eine Aufgabe an, die den Rechner schlafen legt, und startet sie mit
`schtasks /run /tn "Name der Aufgabe"`.

### Arbeitsbereiche

![Arbeitsbereich anlegen (macOS)](bilder/macos-arbeitsbereich.png)

Ein Arbeitsbereich sind **zwei Verbindungen nebeneinander unter einem Namen**, etwa
links das Terminal eines Servers und rechts seine Weboberfläche. Gespeichert wird nur,
*welche* Verbindungen gemeint sind (Host, Art, bei Webseiten welche Seite). Angemeldet
wird wie sonst über den Host; nichts von einer laufenden Sitzung wird gespeichert.

Wird ein Host gelöscht, eine Verbindungsart abgeschaltet oder eine Webseite entfernt,
sagt der Arbeitsbereich das beim Öffnen und bittet um Bearbeitung. Arbeitsbereiche
werden mit den anderen Geräten abgeglichen.

---

## Verbindungsarten

### SSH

Die Desktop-App ruft das **SSH-Programm des Systems** auf (unter Windows das
eingebaute OpenSSH). Dadurch gelten Aliasse, Schlüssel und `known_hosts` genauso wie
auf der Befehlszeile.

Ist ein Kennwort gespeichert, beantwortet die App die Kennwortabfrage von `ssh` über
`SSH_ASKPASS` selbst. Das Kennwort steht dabei weder auf der Befehlszeile noch in der
Umgebung von `ssh`, und es geht nur an den Zielrechner: Fragt ein Sprunghost, ein anderer
Benutzer oder ein Schlüssel nach seiner Passphrase, erscheint die Frage im Fenster.

![Neuer SSH-Server (macOS)](bilder/macos-neuer-server.png)

Beim ersten Kontakt mit einem **neuen** Server zeigt die App seinen Fingerabdruck und
fragt. Wer das nicht möchte, stellt *Einstellungen › Sicherheit und Freigaben › Neue
SSH-Server* auf „Still annehmen“. Ein **geänderter** Hostschlüssel wird nie bestätigt.

### Remotedesktop (RDP)

![Host-Editor, Remotedesktop (macOS)](bilder/macos-editor-rdp.png)

- **Windows:** Standard ist das Remotedesktop-Steuerelement von Windows, eingebettet
  in den Tab. Ein gespeichertes Kennwort wird dem Steuerelement übergeben. Nur wenn
  `mstsc` die Verbindung öffnet, legt die App es als Anmeldeinformation
  `TERMSRV/<adresse>` ab – bis zum Abmelden von Windows, auf Wunsch dauerhaft. Kann der Rechner sich nicht mit
  einem vertrauten Zertifikat ausweisen, fragt Windows nach, bevor es das Kennwort
  übergibt; bei „Nein“ endet die Verbindung. Mit „Nicht erneut nach Verbindungen mit
  diesem Computer fragen“ merkt sich Windows genau dieses Zertifikat. Ausweg und
  Vollbild laufen über `mstsc` mit einer Verbindungsdatei, die kurz nach dem Start
  wieder gelöscht wird.
- **Freigaben:** Zwischenablage, Laufwerke, Geräte, USB-Geräte und Smartcards lassen sich
  bei jedem Host einzeln ein- und ausschalten. Womit neue Hosts beginnen, steht in den
  Einstellungen; ab Werk sind Laufwerke, Geräte und USB-Geräte aus. Hosts aus früheren
  Fassungen behalten ihre Freigaben. Der eigene RDP-Kern teilt nur die Zwischenablage.
- **macOS und Linux:** ein **eigener RDP-Kern** (`vendor/rdp_core`, auf IronRDP) zeigt
  den Rechner im Tab – Bild, Maus, Tastatur, Zwischenablage (Text) in beide
  Richtungen, die Zeigerformen der Gegenseite. Dazu **Ton** vom entfernten Rechner und
  **scharfes Bild** auf hochauflösenden Bildschirmen. Am Mac gibt es Vollbild in einem
  eigenen Fenster. Unter Windows lässt sich dieser Kern mit `RC_RDP=eigen` wählen.
- Mit dem eigenen Kern merkt sich das Gerät das **Zertifikat** des Rechners beim ersten
  Kontakt. Zeigt er später ein anderes, wird nicht angemeldet, bevor man es annimmt.

### VNC

Ein **eingebauter VNC-Betrachter** (RFB) meldet sich mit nichts, mit dem VNC-Kennwort
oder – bei einem Mac – mit Benutzername und Kennwort des Mac an (Apples
Anmeldeverfahren). Einstellbar sind Port, „nur zusehen“, die Skalierung und die
Zwischenablage: aus, nur von dort hierher (ab Werk) oder in beide Richtungen. In beide
Richtungen geht Text erst, wenn man in das Bild klickt oder den Tab nach vorn holt. VNC
überträgt **unverschlüsselt**; außerhalb des eigenen Netzes hilft ein
[Tunnel](#tunnel-portweiterleitung) über SSH. Die Bildschirmfreigabe eines Mac übernimmt sie
nicht; dafür tippt der Knopf **„Zwischenablage eintippen“** den Text von hier dort ein.
Gegenüber einem Mac kommt ⌘ als Command an, der Mauszeiger zeigt die Form des
entfernten Rechners, das Bild ist auf Retina-Bildschirmen scharf, und das Trackpad
scrollt auch waagerecht.

Der zweite Weg (Rechtsklick) ist am Mac die Bildschirmfreigabe von macOS, unter Windows
ein installierter UltraVNC Viewer.

### RustDesk

![Host-Editor, RustDesk (macOS)](bilder/macos-editor-rustdesk.png)

RustDesk ist **eingebaut**: Die App spricht RustDesks Protokoll selbst (Kern in
`vendor/rd_core`). Im selben Netz verbindet sie direkt, sonst über das Relay. Es gibt
Bild (VP9/VP8), Maus, Tastatur, Zwischenablage, Bildschirmwahl und eine
Dateiübertragung.

ID-Server, Relay und öffentlicher Schlüssel des RustDesk-Servers werden in den Daten
gespeichert und mit allen Geräten abgeglichen. Ist RustDesk auf einem Rechner
installiert, werden sie einmal von dort übernommen; andere Geräte brauchen dann kein
RustDesk.

Lässt sich nicht prüfen, wer am anderen Ende antwortet, ist die Verbindung nicht
verschlüsselt. Mit eingetragenem Schlüssel bricht die App dann ab, ohne Schlüssel fragt
sie; einstellbar ist auch „Zulassen“.

Ein installiertes RustDesk wird nur noch für sein eigenes Fenster genommen, oder wenn ein
Host keine RustDesk-ID hat (Direktzugriff über die Adresse). Das Kennwort liegt dann in der
Zwischenablage, nicht auf der Befehlszeile. Die ID wird auf RustDesks Regeln geprüft.

### TeamViewer

Was ein Klick auf TeamViewer tut, hängt davon ab, was hinterlegt und installiert ist:

| Hinterlegt | TeamViewer installiert | Ergebnis |
|---|---|---|
| Partner-ID | ja | TeamViewer verbindet; unter Windows erscheint das Fenster im Tab |
| nur Sitzungslink | ja | Der Link geht an den Browser, der ihn an TeamViewer übergibt |
| Sitzungslink | nein | Der Link öffnet sich in einem Tab (TeamViewer Web) |
| nur Partner-ID | nein | TeamViewer Web im Tab, die Partner-ID in der Zwischenablage |

Als Sitzungslink wird nur eine `https://`-Adresse auf `teamviewer.com` angenommen. Ein
gespeichertes Kennwort wird nie als Programmargument übergeben, sondern kurz (45 Sekunden)
in die Zwischenablage gelegt – unter Windows ohne Verlauf und ohne Cloud-Zwischenablage.

### PowerShell-Remoting

Öffnet eine PowerShell-Sitzung (`Enter-PSSession`, WinRM) im Terminal-Tab. Ein
gespeichertes Windows-Kennwort kommt über eine Umgebungsvariable und wird gleich wieder
entfernt. Unter Windows wird `powershell.exe` genommen, auf Mac und Linux `pwsh` (muss
installiert sein).

### Dateifreigabe (SMB)

![Host-Editor, Dateifreigabe (macOS)](bilder/macos-editor-smb.png)

In der Desktop-App öffnet die Freigabe im Dateimanager des Systems (Explorer, Finder,
unter Linux über `xdg-open`). Angemeldet wird mit dem, was das System gespeichert hat,
oder es fragt. Auf iPhone und iPad gibt es einen eingebauten Dateibrowser (siehe
[unten](#die-app-für-iphone-und-ipad)).

### Weboberflächen

![Host-Editor, Seite Weboberflächen (macOS)](bilder/macos-editor-web.png)

Je Host lassen sich mehrere Webseiten eintragen, mit Vorlagen für gängige Geräte
(Hypervisor, Backup-Server, Router, Container-Verwaltung, NAS, Hausautomation) oder als
eigene Seite.

- **Windows** zeigt die Seite in einem Tab (WebView2), **macOS** ebenfalls (WebKit).
  **Linux** öffnet sie im Browser des Systems.
- Benutzer und Kennwort werden in das Anmeldeformular eingetragen – **nur auf der
  gespeicherten Adresse** (gleiches Schema, gleicher Host, gleicher Port). Auf Wunsch
  wird der Anmeldeknopf gedrückt, höchstens einmal je Tab.
- **Seiten mit eigenem Zertifikat** (selbst signiert): Das Gerät merkt sich das
  Zertifikat beim ersten Laden (SHA-256). Ändert es sich, wird nichts geladen, und die
  App zeigt altes und neues zum Vergleich. Die gemerkten Zertifikate gelten je Gerät und
  werden nicht abgeglichen. Das gilt unter Windows und am Mac gleich.
- Die Leiste über der Seite hat Zurück, Vor, Neu laden, Startseite, „Anmeldung
  ausfüllen“ und „Im Browser“. Sie zeigt, ob die Verbindung verschlüsselt ist.

### Die zweite Adresse

Hat ein Host eine zweite Adresse und antwortet die erste nicht, nimmt die App für jede
Verbindungsart die zweite. „Verbindung prüfen“ zeigt, welchen Weg die App nehmen wird.

---

## Terminal

![Terminal mit Snippet-Leiste (Windows)](bilder/windows-terminal.png)

- **Tabs:** Jede Verbindung ist ein Tab. Kontextmenü: *Noch einmal öffnen, Neben dem
  gezeigten Tab anzeigen, Als Arbeitsbereich speichern, Geteilte Ansicht beenden,
  Schließen, Alle anderen schließen*.
- **Geteilte Ansicht:** zwei Tabs nebeneinander, beliebiger Art (Terminal, Webseite,
  Remotedesktop …).
- **Lokales Terminal** (Strg+L bzw. Cmd+L, oder „+“ in der Tableiste). Unter Windows
  wählbar: Windows PowerShell, PowerShell 7, Eingabeaufforderung oder WSL. Auf Mac und
  Linux die Standard-Shell (`$SHELL`) als Login-Shell.
- Das Terminal läuft in einer Pseudokonsole (unter Windows ConPTY) und unterstützt
  Farben, Mausberichte (etwa für tmux oder htop) und Funktionstasten.
- **Markieren kopiert, Rechtsklick fügt ein** (abschaltbar). Unter Windows und Linux
  zusätzlich Strg+Umschalt+C/V.
- **Zeilenpuffer** zum Zurückscrollen, einstellbar (bis 20 000 Zeilen).
- **Snippet-Leiste** neben dem Terminal, ein- und ausblendbar mit Strg+. (Punkt).
- Weitere Aktionen im Tab: Bildschirmtext kopieren, dieselbe Verbindung in einem
  eigenen Konsolenfenster öffnen, die Dateien des Hosts per SFTP öffnen.
- **Verbindung wach halten:** sendet in einem einstellbaren Abstand ein Lebenszeichen,
  damit ruhende Sitzungen nicht getrennt werden.
- Fehlermeldungen von `ssh` (abgelehnter Schlüssel, geänderter Hostschlüssel, zu viele
  Anmeldeversuche) werden erkannt und erklärt.

Tastenkürzel (Windows/Linux, am Mac mit Cmd):

| Kürzel | Wirkung |
|---|---|
| Strg+K | Befehlszeile: Host suchen und verbinden |
| Strg+L | neues lokales Terminal |
| Strg+T | Hostliste |
| Strg+Umschalt+S | Snippets |
| Strg+P | Portweiterleitung |
| Strg+. | Snippet-Leiste ein/aus |
| Strg+1 … Strg+9 | Bereiche und Tabs anspringen |
| Alt+→ / Alt+← (Mac: Cmd+Umschalt+] / [) | nächster / vorheriger Tab |
| Strg+Umschalt+W (Mac: Cmd+W) | Tab schließen |

---

## Dateien übertragen

![Dateien per SFTP (macOS)](bilder/macos-dateien.png)

Der Bereich *Dateien* ist ein Browser mit zwei Spalten: links dieser Rechner, rechts der
Host.

- Jeder Schritt läuft über das `sftp`-Programm des Systems im Hintergrund. Aliasse,
  Schlüssel und bekannte Hosts gelten wie im Terminal.
- Hochladen, Herunterladen, neuer Ordner, Umbenennen, Löschen (Ordner nur, wenn sie leer
  sind). Dateien lassen sich aus dem Dateimanager auf das Fenster ziehen.
- Schnellwahl für Downloads, Dokumente und den persönlichen Ordner.
- Ist ein SSH-Kennwort gespeichert, wird es genommen; sonst ist eine Anmeldung mit
  Schlüssel nötig. Ein noch unbekannter Server muss einmal im Terminal bestätigt werden.
- Fehler werden in Klartext gemeldet (Anmeldung abgelehnt, Adresse nicht gefunden,
  SFTP auf dem Server nicht eingeschaltet …).
- Für Hosts mit RustDesk oder TeamViewer gibt es zusätzlich deren Dateiübertragung.

---

## Snippets und Bibliothek

![Snippets (macOS)](bilder/macos-snippets.png)

Ein **Snippet** ist ein gespeicherter Befehl mit Name und Kategorie.

- **Ausführen:** im offenen Terminal, oder **auf mehreren Hosts zugleich**. Die zuletzt
  gewählten Ziel-Hosts merkt sich die App je Befehl. Dafür gibt es zwei Wege:
  - **Ergebnisliste:** Der Befehl läuft auf allen gewählten Hosts im Hintergrund, auf
    höchstens acht zugleich. Je Host steht eine Zeile da – gelungen oder nicht und die
    letzte Zeile der Ausgabe; ein Klick zeigt die ganze Ausgabe. **Terminal öffnen** holt
    genau diese Sitzung in einen Tab: mit allem, was der Befehl geschrieben hat, und
    bereit zum Weiterarbeiten. Das geht auch, während er noch läuft; fragt er etwas (etwa
    `sudo` nach dem Kennwort), steht die Frage in der Zeile. Die Sitzungen bleiben offen,
    bis die Liste geschlossen wird. Auf Windows-Rechnern läuft der Befehl ohne Terminal
    und höchstens 15 Minuten; dort öffnet der Knopf unter der Ausgabe eine neue Sitzung.
    (Am Desktop; am iPhone und iPad zeigt die Liste nur die Ausgaben, höchstens 15 Minuten
    und sechs Hosts zugleich.)
  - **Tabs:** Jeder Host bekommt einen eigenen Tab, der Befehl läuft nach der Anmeldung,
    die Sitzung bleibt offen. Das schlägt die App für Befehle vor, die den ganzen
    Bildschirm nutzen oder nicht von selbst enden (etwa `top`).
- **Platzhalter:** `{{Name}}` im Befehl wird vor dem Ausführen abgefragt.
- Bearbeiten, duplizieren, kopieren, löschen; Suche über alle Kategorien.
- Die eingebaute **Bibliothek** enthält gängige Befehle für Linux-Server in Kategorien
  wie System, Speicher und Dateien, Prozesse, Netzwerk, Pakete (apt), Docker, Docker
  Compose, Dienste und Logs, Benutzer und Rechte, Archive, Git, SSH und Proxmox. Sie
  steht neben den eigenen Snippets; ein Bibliotheksbefehl lässt sich „als eigenes
  anpassen“. Nichts daraus läuft von selbst.

### Snippets exportieren

![Snippet bearbeiten (macOS)](bilder/macos-snippet-editor.png)

Alle eigenen Snippets oder eine Kategorie lassen sich speichern als

- lesbares **JSON** (der Import liest es zurück),
- **Markdown** für Notizen,
- **verschlüsselte Datei** (`.rcsnip`, mit Passwort wie das Backup).

Auf Wunsch kommen die Ziel-Hosts nach Namen mit. Sieht ein Befehl nach Kennwort oder
Token aus, nennt der Dialog die betroffenen Snippets und bietet die verschlüsselte Datei
an.

### Snippets importieren

Aus einer Datei, der Zwischenablage oder eingefügtem Text: JSON-Exporte (auch aus
anderen Programmen), CSV/TSV-Tabellen mit Kopfzeile und einfache Listen
(„Name: Befehl“, eine Zeile je Befehl, oder `# Name` über mehrzeiligen Befehlen). Fehlen
Namen, werden sie aus dem Befehl abgeleitet. Vor dem Übernehmen zeigt die App, was neu,
schon vorhanden oder geändert ist; bei geänderten fragt sie: überspringen, ersetzen oder
als Kopie.

---

## Portweiterleitung, bekannte Hosts, Verlauf

### Tunnel (Portweiterleitung)

![Portweiterleitung (macOS)](bilder/macos-tunnel.png)

Regeln der Art **lokal** (`-L`), **entfernt** (`-R`) und **dynamisch** (`-D`,
SOCKS-Proxy), je einem Host zugeordnet. Tunnel laufen im Hintergrund und brauchen
dort eine Anmeldung per Schlüssel. Verlangt der Host ein Kennwort, startet „Im Tab
starten“ den Tunnel in einem Terminal-Tab.

### Bekannte Hosts

![Bekannte Hosts (macOS)](bilder/macos-bekannt.png)

Zeigt die Einträge aus `~/.ssh/known_hosts` (Hostname, Schlüsseltyp, Ende des
Schlüssels). Ein Eintrag lässt sich löschen; vorher wird eine Kopie `known_hosts.bak`
angelegt.

### Verlauf

![Verlauf (macOS)](bilder/macos-verlauf.png)

Die zuletzt geöffneten Verbindungen, mit „Erneut verbinden“. Der Verlauf lässt sich
abschalten und leeren. Das Leeren gilt auf allen abgeglichenen Geräten, auch wenn ein
anderes Gerät die alten Einträge noch trägt. Sitzungslinks von TeamViewer werden nie in
den Verlauf geschrieben.

---

## SSH-Schlüssel

![SSH-Schlüssel (macOS)](bilder/macos-schluessel.png)

Der Bereich *Schlüssel* zeigt die Schlüsselpaare im Ordner `.ssh`. Angezeigt oder
kopiert wird nur der öffentliche Teil.

### Eigene Schlüssel

- **Erzeugen** mit `ssh-keygen`: Ed25519, RSA 4096 oder ECDSA 521, mit Kommentar und
  optionaler Passphrase.
- Je Schlüssel ist zu sehen, ob er **mit Passphrase verschlüsselt** oder ungeschützt ist.
  Ein ungeschützter Schlüssel lässt sich nachträglich schützen (`ssh-keygen -p`).
- **In den SSH-Agent laden.** Unter Windows erkennt die App, ob der Dienst „OpenSSH
  Authentication Agent“ läuft, und kann ihn einschalten (fragt nach Administratorrechten).
- **Öffentlichen Schlüssel kopieren** und **auf einem Host eintragen** (in dessen
  `authorized_keys`; auf Wunsch nur, wenn er dort fehlt).

### Schlüssel teilen

Beim Abgleich gibt ein Gerät nur die Schlüssel weiter, die bei ihm zum Teilen
freigegeben sind („Mit meinen Geräten teilen“). Private Schlüssel reisen dabei nur im
verschlüsselten Abgleich. Ein Schlüssel wird an seinem **Fingerabdruck** erkannt, nicht
am Dateinamen.

### Markierungen: veraltet und nur auf einem Gerät

Früher kam ein Schlüssel, der auf einem Gerät gelöscht wurde, beim nächsten Abgleich von
den anderen zurück. Deshalb gibt es Markierungen, denen jedes Gerät folgt – auch eines,
das Monate nicht abgeglichen hat:

- **Veraltet:** Kein Gerät übernimmt den Schlüssel wieder; jedes entfernt seine Kopie.
  Das ist endgültig. Auf den Servern bleibt der öffentliche Teil eingetragen, bis er dort
  entfernt wird.
- **Nur auf diesem Gerät** („Nicht mehr teilen“): Der Schlüssel bleibt auf dem einen
  Gerät; die anderen entfernen ihre Kopie.
- Schlüssel, die es auf diesem Gerät nicht mehr gibt, lassen sich über ihren
  Fingerabdruck (`SHA256:…`) als veraltet eintragen.

Die Liste zeigt je Schlüssel seinen Zustand: wird geteilt, nur auf diesem Gerät,
veraltet, oder gehört zu einem anderen Gerät.

---

## Erreichbarkeit prüfen

### Das Zeichen in der Hostliste

Im Hintergrund öffnet die App eine TCP-Verbindung zum Port jedes Hosts (SSH, sonst RDP,
WinRM, VNC oder der Port der ersten Webseite) und zeigt
einen grünen Haken oder ein gelbes Dreieck.
Gesendet wird nichts, angemeldet wird nicht. Hosts hinter einem Sprung-Host und reine
RustDesk-Hosts bekommen kein Zeichen.

### Verbindung prüfen

![Verbindung prüfen (macOS)](bilder/macos-pruefen.png)

Für einen Host zeigt „Verbindung prüfen“ Schritt für Schritt:

- wofür ein Name steht (auch SSH-Aliasse),
- ob die Ports der eingerichteten Verbindungsarten antworten – für beide Adressen,
- bei SSH: ob der Hostschlüssel bekannt ist und die Anmeldung mit Schlüssel klappt.
  Dafür meldet sich `ssh` im Batch-Modus an und geht sofort wieder. Ein neuer oder
  geänderter Hostschlüssel wird dabei nie angenommen.
- die Webseiten des Hosts,
- bei TeamViewer, welcher Weg genommen würde,
- und am Ende den **Weg der App**: welche Adresse sie nehmen wird.

Nichts wird verändert.

### Alle prüfen

![Alle prüfen (macOS)](bilder/macos-alle-pruefen.png)

„Alle prüfen“ über der Hostliste führt dieselbe Prüfung für alle gezeigten Hosts
gleichzeitig aus und fasst jeden Bericht in einer Zeile zusammen: in Ordnung, etwas
anzusehen, oder nicht erreichbar. „Nur Auffälliges“ blendet die unauffälligen Hosts aus;
ein Klick zeigt die Einzelheiten.

### Wartungsblick

„Verbindung prüfen“ und „Alle prüfen“ sagen bei Rechnern mit SSH-Anmeldung zusätzlich,
wie voll die Laufwerke sind, wie viele Updates warten und ob ein Neustart nötig ist. Das
geht mit Linux, macOS und Windows. Die App liest nur, was das System schon weiß: Sie holt
keine Paketlisten, spielt nichts ein und braucht keine Administratorrechte. Sind die
Paketlisten alt, steht das dabei – die Zahl der Updates ist nur so frisch wie sie.

Ohne Fenster: `remotes_commander --pruefe-alle` gibt eine Zeile je Host aus und endet mit
Rückgabewert 1, wenn etwas nicht in Ordnung ist.

---

## Hostplan und Hostliste

Zwei Befehlszeilen-Werkzeuge zum Aufräumen größerer Hostlisten:

**`--hostliste [datei]`** schreibt die Hosts als Tabelle: Namen, Adressen, Benutzer,
Schlüsselnamen und Verbindungsarten – nichts Geheimes (keine Kennwörter, IDs, Links oder
Notizen). Darunter steht, welche Rechner mehrfach eingetragen sind.

**`--hostplan plan.json`** führt einen geschriebenen Plan aus: Einträge löschen,
berichtigen, ergänzen. Ohne `--anwenden` sagt die App nur, was sie täte. Jeder Schritt
benennt seinen Host über Name und Adresse (und den SSH-Benutzer, wo das nicht reicht).
Passt ein Schritt auf keinen oder mehrere Einträge, wird **nichts** geändert – der Plan
gilt ganz oder gar nicht. Vor dem Speichern legt die App eine Sicherung im Datenordner ab.

Schritte im Plan:

- `loeschen` – ein Eintrag geht
- `aendern` – Adresse, Benutzer, Schlüssel, Tags, Gruppe, zweite Adresse setzen,
  Webseiten ergänzen (`webseiten_dazu`), RustDesk oder Remotedesktop einschalten
- `vnc_uebernehmen` – VNC-Einstellungen von einem Eintrag auf einen anderen übertragen
- `webseite_verschieben` – eine Webseite samt Anmeldung zu einem neu angelegten Host
  verschieben
- `anlegen` – einen Host neu anlegen (Name, Adresse, zweite Adresse, Gruppe, Tags, Art,
  SSH, Benutzer, RDP, Webseiten)

Den genauen Aufbau beschreibt `src/hostplan.rs`. Die anderen Geräte bekommen die
Änderungen mit dem nächsten Abgleich.

---

## Backup, Export und Import

Unter *Sync › Import / Export*:

### Verschlüsseltes Backup

Eine Datei mit Hosts, Gruppen, Snippets, Portweiterleitungen, Einstellungen und Verlauf,
auf Wunsch mit den **SSH-Schlüsselpaaren** (auch den privaten) sowie `.ssh/config` und
`known_hosts`.

- Verschlüsselung: Passwort → PBKDF2-HMAC-SHA256 mit 600 000 Runden → 256-Bit-Schlüssel
  → AES-256-GCM. Das Passwort braucht mindestens 8 Zeichen.
- Dieselbe Datei lesen alle Fassungen der App (Windows, macOS, Linux, iPhone, iPad).
  Das Format ist in `EXPORT-FORMAT.md` beschrieben.
- Unter Windows mit eingeschalteter Sperre fragt die App vor einem Backup mit
  SSH-Schlüsseln noch einmal nach Windows Hello.

### Backup einlesen

- **Zusammenführen:** Nur Neues kommt hinzu. Hosts werden über Adresse, Benutzer und
  Port erkannt, Snippets über Name und Befehl.
- **Ersetzen:** Die jetzigen Daten werden durch die der Datei ersetzt.
- Schlüssel, SSH-Konfiguration und bekannte Server werden im Ordner `.ssh` ergänzt.
  Vorhandenes wird nie überschrieben. Schlüssel sind nur für den eigenen Benutzer lesbar.

Vor dem Übernehmen zeigt eine **Übersicht**, was dazukommt; jeder Teil lässt sich
abwählen. Die Übersicht ist in den Einstellungen abschaltbar. Einträge der
SSH-Konfiguration, die für viele Hosts gelten oder Programme starten können (`Host *`,
`Match`, `ProxyCommand`, `LocalCommand`, `Include`), werden in jedem Fall einzeln
bestätigt.

### Wo die Daten liegen

| System | Datenordner |
|---|---|
| Windows | `%APPDATA%\Remotes Commander` |
| macOS | `~/Library/Application Support/Remotes Commander` |
| Linux | `~/.config/Remotes Commander` |

`RC_DATA_DIR` legt einen anderen Ordner fest (Tests, zweites Profil). Beim ersten Start
übernimmt die App den Stand der Vorgänger (SSH Commander, Remotes! Commander 1); der alte
Ordner bleibt.

---

## Synchronisierung zwischen Geräten

![Synchronisierung (macOS)](bilder/macos-sync.png)

Alle registrierten Geräte teilen automatisch: Hosts mit Gruppen, Snippets,
Portweiterleitungen, Verlauf, Arbeitsbereiche, die RustDesk-Servereinstellung, die
Schlüssel-Markierungen und – auf Wunsch – die geteilten SSH-Schlüssel samt
`.ssh/config` und `known_hosts`. Änderungen erscheinen nach wenigen Sekunden überall.

Je Gerät bleiben: Einstellungen der Oberfläche, die gemerkten Zertifikate, die Liste
der Schlüssel, die dieses Gerät teilt, und die Sperr-Einstellungen.

### Speicherort

- **Sync-Server** (Desktop und iPhone/iPad): der eigene Server aus `server/`.
- **Gemeinsamer Ordner** (nur Desktop): ein Ordner, den ein Werkzeug wie Syncthing auf
  allen Geräten gleich hält. Konfliktkopien, die solche Werkzeuge anlegen, werden erkannt
  und eingearbeitet.

Ein Cloud-Speicher ist nicht vorgesehen.

### Was verschlüsselt ist

Der Abgleich ist **Ende-zu-Ende-verschlüsselt**: Die Daten werden auf dem Gerät
verschlüsselt (dasselbe Verfahren wie das Backup, Schlüssel aus dem **Sync-Passwort**).
Der Server kennt weder das Passwort noch den Inhalt; er speichert nur den verschlüsselten
Umschlag und nimmt nur an, was wie eine verschlüsselte Datei der App aussieht.

Unverschlüsselt sieht der Server: die Nummer des Stands, die Zeit der letzten Änderung,
welches Gerät zuletzt geschrieben hat und die Liste der registrierten Geräte (Kennung,
Name, Plattform, Fassung der App, Zeitpunkte).

Es gibt zwei getrennte Geheimnisse:

- der **Zugangsschlüssel** (Token) – lässt ein Gerät mit dem Server reden,
- das **Sync-Passwort** – öffnet die Daten.

Geht das Passwort verloren, sind die Daten auf dem Server nicht wiederherstellbar; die
Kopien auf den Geräten bleiben.

**Transport:** Der Server selbst spricht nur HTTP. Für die Verbindung gehört ein
HTTPS-Proxy mit gültigem Zertifikat davor; die Apps prüfen das Zertifikat wie ein Browser.
`http://` ist für Adressen in einem verschlüsselten Tunnel (etwa Tailscale/WireGuard)
gedacht. Bei `http://` außerhalb eines solchen Tunnels warnt die App, dass der
Zugangsschlüssel unterwegs lesbar ist.

### Wie abgeglichen wird

- Jedes Gerät arbeitet mit seiner **eigenen Kopie**. Ist der Server nicht erreichbar,
  geht die Arbeit weiter; Änderungen werden nachgereicht.
- Zusammengeführt wird **dreifach**, gegen den zuletzt gemeinsam gesehenen Stand: Was nur
  hier geändert wurde, gilt; was nur dort geändert wurde, gilt; Löschungen reisen mit.
  Zusammengeführt wird **Feld für Feld**: Ändern zwei Geräte verschiedene Felder eines
  Hosts, bleiben beide Änderungen.
- Wurde dasselbe Feld auf zwei Geräten verschieden geändert, gilt der Stand vom
  Speicherort; die App zeigt, was vorher hier stand (bei Kennwörtern, Notizen und
  Befehlen nur den Hinweis, nicht den Wert).
- Der Server meldet Änderungen sofort (die Geräte warten auf neue Stände); nach Fehlern
  wird mit wachsender Pause neu versucht.
- Felder, die eine ältere App nicht kennt, kann sie beim Abgleich nicht löschen.
- Das Datenformat trägt eine Schemanummer (im Code derzeit 10).

### Einrichten

1. *Sync › Gemeinsamer Speicherort*, „Sync-Server“ wählen, Adresse und Zugangsschlüssel
   eintragen, **Verbindung prüfen**.
2. Auf dem **ersten Gerät** ein Sync-Passwort festlegen und **Speicherort anlegen**.
3. Auf jedem **weiteren Gerät** dieselbe Adresse, denselben Zugangsschlüssel und dasselbe
   Passwort eingeben und **Gerät registrieren**. Vorhandene Hosts werden zusammengeführt,
   nicht verdoppelt.

Unter „Registrierte Geräte“ steht, welches Gerät wann zuletzt da war. Eine neue Adresse
(etwa der Umzug auf `https`) oder ein erneuerter Zugangsschlüssel lässt sich eintragen,
ohne dass das Gerät neu registriert wird. Sync-Passwort und Zugangsschlüssel liegen im
Kennwortspeicher des Systems bzw. in der geschützten Datei (siehe nächster Abschnitt).

Das Zeichen oben rechts im Fenster zeigt den Zustand: nicht eingerichtet, synchronisiert,
synchronisiert gerade, oder Speicherort nicht erreichbar.

---

## Schutz der gespeicherten Daten

Die Dateien der App (Hosts mit ihren Kennwörtern, Snippets, Einstellungen, der zuletzt
abgeglichene Stand) werden **nie unverschlüsselt** geschrieben. Verschlüsselt wird mit
AES-256-GCM. Woher der Schlüssel kommt, hängt vom System ab:

| System | Schlüssel der Datendateien |
|---|---|
| **Windows** | wird von **Windows Hello** freigegeben (PIN, Gesicht, Fingerabdruck) |
| **macOS** | zufälliger Schlüssel im **Schlüsselbund** des Benutzers |
| **Linux** | zufälliger Schlüssel im **Secret Service** (Schlüsselbund des Desktops); fehlt er, ein **Master-Kennwort** |
| **iPhone/iPad** | zufälliger Schlüssel im **Schlüsselbund** des Geräts (nur bei entsperrtem Gerät lesbar; geht nur in ein verschlüsseltes Geräte-Backup mit) |

Schlägt der Schutz fehl (Schlüsselbund gesperrt oder verweigert), wird nichts
geschrieben; der letzte geschützte Stand bleibt, und die App meldet den Fehler. Eine
geschützte Datei, die dieser Rechner nicht öffnen kann, wird beiseitegelegt statt
überschrieben.

Auf iPhone und iPad gibt es die verschlüsselte Datei seit 2.6.1. Beim ersten Start nach
dem Update stellt die App um und lässt die alte Datei liegen, bis Sie in den
Einstellungen bestätigen, dass alle Hosts da sind. Bis dahin führt dort auch ein Weg
zurück.

### Zwei Apps auf demselben Datenordner

Zwei Apps auf demselben Ordner würden sich gegenseitig die Hosts überschreiben. Deshalb
hält die erste eine Sperre des Systems; ein zweiter Start holt ihr Fenster nach vorn.
Antwortet sie nicht, fragt der Startbildschirm, wie es weitergehen soll.

### Kennwörter aus Vaultwarden

![Vaultwarden in den Einstellungen (macOS)](bilder/macos-tresor-einstellungen.png)

Statt ein Kennwort in der App zu speichern, kann ein Host einen **Eintrag in Vaultwarden**
(oder Bitwarden) nennen. Die App holt das Kennwort beim Verbinden. Der Host
behält nur den Namen des Eintrags, und nur der wird abgeglichen. (Für das
Remotedesktop-Steuerelement von Windows liegt das Kennwort als Anmeldeinformation bereit,
bis man sich von Windows abmeldet.)

Diese Anbindung ist neu in 2.6.0. Geprüft ist sie an einem aktuellen Vaultwarden-Server
(Dezember 2026), mit Konten im bisherigen und im neuen Schlüsselformat; am Dienst von
Bitwarden selbst nicht.

- **Einrichten:** Adresse des Servers und E-Mail-Adresse des Kontos in den Einstellungen,
  je Gerät. Die Adresse muss mit `https://` beginnen.
- **Entsperren** mit dem Master-Kennwort, bei zweistufiger Anmeldung mit dem Code der
  Authenticator-App. Andere zweite Faktoren (Passkey, E-Mail, Duo) gehen nicht.
- **„Auf diesem Gerät merken“** ist aus. Eingeschaltet liegt das Master-Kennwort im
  Kennwortspeicher des Geräts (unter Windows in der geschützten Datei), und das Gerät
  braucht keinen Code mehr.
- Das Kennwort gilt für SSH (ohne Schlüssel), Remotedesktop, PowerShell und VNC, wo am
  Host keines gespeichert ist; auf iPhone und iPad auch für die Dateifreigabe. Der
  Benutzername kommt weiter vom Host.
- Genommen wird das Kennwort des Eintrags, bei einer sicheren Notiz das versteckte Feld.
  Tragen mehrere Einträge denselben Namen, sagt die App das und nimmt keinen.
- Entschlüsselt wird auf dem Gerät. Die Einträge liegen nur im Arbeitsspeicher: am PC und
  Mac, bis die App gesperrt oder beendet wird; auf iPhone und iPad, bis iOS die App
  beendet oder man „Sperren“ wählt.

### Windows: Windows Hello

Windows Hello hält ein Schlüsselpaar, das Windows nur nach PIN, Gesicht oder Finger
benutzt (im TPM, wo eines vorhanden ist). Die App lässt damit eine Signatur erstellen und
leitet daraus den Schlüssel der Dateien ab. Ohne diese Bestätigung lassen sich weder
Hosts und Kennwörter noch die Geheimnisse des Abgleichs öffnen. Das ist mehr als ein
Sperrbildschirm: Ist die App gesperrt, ist der Schlüssel nicht im Speicher.

Folgen:

- Unter Windows lässt sich die Sperre nicht abschalten. Ein PC ohne Windows Hello bleibt
  gesperrt.
- Wird die PIN in Windows zurückgesetzt, sind die Daten dieses PCs verloren. Der Abgleich
  oder ein Backup bringt sie zurück.
- Sync-Passwort und Zugangsschlüssel liegen unter Windows nicht in der
  Windows-Anmeldeinformationsverwaltung (die jedem Programm des Benutzers offensteht),
  sondern in einer eigenen, ebenso geschützten Datei.
- Dateien älterer Fassungen (nur mit DPAPI geschützt) werden nach der ersten Bestätigung
  umgestellt.

**Master-Kennwort für Remotedesktop-Sitzungen:** Arbeitet man über Remotedesktop an dem
PC, gibt es dort kein Windows Hello. Dafür lässt sich in den Einstellungen ein
Master-Kennwort festlegen (mindestens 8 Zeichen). Derselbe Datenschlüssel liegt dann ein
zweites Mal in der Datei `fernzugang.json`, verpackt mit einem Schlüssel aus diesem
Kennwort (Argon2id). In einer Remotedesktop-Sitzung fragt die App nach dem
Master-Kennwort, am PC selbst nach Windows Hello – beide öffnen dieselben Daten. Wer das
Master-Kennwort kennt und an die Dateien kommt, kann sie ohne Windows Hello öffnen; es
wird deshalb nur auf ausdrücklichen Wunsch gesetzt.

`--tresor-check` prüft unter Windows, wie die Dateien geschützt sind.

### macOS: Schlüsselbund

Der Schlüssel liegt im Schlüsselbund unter dem Konto des Benutzers. Nach einem Update
kann macOS einmal fragen, ob die App darauf zugreifen darf; die App liest den Schlüssel
deshalb neben dem Fenster, damit sie dabei nicht als „hängend“ gilt.

### Linux: Secret Service oder Master-Kennwort

Gibt es einen Secret Service (GNOME-Schlüsselbund, KWallet o. ä.), liegt der Schlüssel
dort. Fehlt er – etwa in einem Container ohne Desktop-Schlüsselbund –, fragt die App beim
Start nach einem **Master-Kennwort** (mindestens 8 Zeichen) und leitet den Schlüssel mit
Argon2id (64 MiB) daraus ab. Die Datei `schutz.json` neben den Daten beschreibt das
Verfahren und enthält eine Prüfung für das Kennwort, aber nichts Geheimes. Sync-Passwort
und Zugangsschlüssel liegen dann in einer eigenen, ebenso geschützten Datei.
`RC_SCHUTZ=master` erzwingt diesen Weg auch dort, wo ein Kennwortspeicher vorhanden ist.

---

## App-Sperre

![Sperrbildschirm mit Windows Hello (Windows)](bilder/windows-sperre.png)

**Windows:** Die App fragt nach Windows Hello

- beim Start,
- nach einer wählbaren Zeit ohne Eingabe (nie, 5, 15, 30 oder 60 Minuten; Standard 15),
- nach „Sperren“ (Schloss in der Seitenleiste),
- auf Wunsch vor dem Erstellen eines Backups.

Laufende Verbindungen bleiben offen, solange gesperrt ist. Die Einstellung gilt nur für
diesen PC und wird nicht abgeglichen.

**iPhone/iPad:** Sperre mit Face ID oder Touch ID, ersatzweise mit dem Gerätecode – beim
Start und jedes Mal, wenn die App wieder in den Vordergrund kommt. Solange gesperrt ist,
ist auch in der App-Übersicht nichts zu sehen.

**macOS und Linux:** Eine eigene App-Sperre gibt es im Code nicht; geschützt sind die
Dateien über Schlüsselbund bzw. Master-Kennwort (siehe oben).

---

## Updates

Die Desktop-App fragt einmal am Tag bei GitHub nach der neuesten Fassung und zeigt oben im
Fenster einen Hinweis mit Link. Geladen und eingespielt wird nichts, und gesendet wird
nichts über Sie oder Ihre Hosts. Abschalten lässt sich das unter *Einstellungen ›
Sicherheit und Freigaben › Hinweis auf neue Fassungen* oder mit `RC_UPDATE=0`.

### Eigener Update-Server

> Wer die App in einem Haus oder Verein selbst verteilt, nennt mit `RC_UPDATE_URL` einen
> eigenen Update-Server. Dann spielt die App neue Fassungen auch ein. Die
> öffentlichen Prüfschlüssel in `src/updates.rs` gehören zu den Fassungen des
> ursprünglichen Autors; wer eigene Fassungen verteilt, erzeugt ein eigenes
> Ed25519-Schlüsselpaar und trägt dort den eigenen öffentlichen Schlüssel ein.

Mit einem eigenen Update-Server fragt die Desktop-App kurz nach dem Start und dann einmal
täglich nach einer neueren Fassung für ihre Plattform.

Nichts wird auf das Wort des Servers hin eingespielt:

1. Die Datei `SHA256SUMS.txt` muss eine **Ed25519-Signatur** tragen, die mit dem
   Release-Schlüssel (oder dessen Reserve) erstellt wurde. Die öffentlichen Schlüssel sind
   im Programm hinterlegt; signiert wird nicht auf dem Server. Die Liste muss eine Datei
   `FASSUNG-<fassung>.txt` nennen – so lässt sich eine alte, echt signierte Fassung nicht
   als neue ausgeben.
2. Das geladene Paket muss die dort eingetragene Prüfsumme haben – und die Angabe des
   Servers muss mit der signierten übereinstimmen.
3. Eine ältere Fassung wird nie angeboten, was auch immer der Server meldet.

Erst dann erscheint oben im Fenster der Hinweis auf die neue Fassung. Eingespielt wird:

| System | Weg |
|---|---|
| Windows | Das Setup läuft still, wartet, bis die App geschlossen ist, und startet sie neu |
| macOS | Die App im Paket wird geprüft (Codesignatur, gleiche Bundle-ID, erwartete Fassung) und ersetzt die laufende, sobald diese beendet ist; danach startet sie neu. Geht das nicht (etwa ohne Schreibrecht), öffnet sich das Paket zum Einspielen von Hand |
| Linux | Das `.deb` mit `pkexec dpkg -i` (fragt nach dem Kennwort); gilt ab dem nächsten Start |
| iPhone/iPad | über Apples Verteilung (TestFlight), nicht über diesen Weg |

„Später“ merkt sich die abgelehnte Fassung je Gerät; gefragt wird erst bei der nächsten
wieder.

Schnittstelle des Update-Servers: `GET /api/remotes-commander-2/neueste?plattform=<windows|mac|linux>&seit=<fassung>`
liefert JSON mit `fassung`, `neuer`, `seite` und `dateien` (je `name`, `groesse`,
`sha256`, `url`); unter den Dateien müssen `SHA256SUMS.txt` und `SHA256SUMS.txt.sig`
sein. Adresse und Prüfschlüssel stehen in `src/updates.rs`; wer eigene Fassungen
verteilt, trägt dort die eigenen ein.

- `RC_UPDATE_URL` nennt den Update-Server; ohne diese Angabe gibt es nur den Hinweis auf
  GitHub.
- `--update-probe [fassung]` fragt, lädt und prüft, ohne etwas einzuspielen.

---

## Einstellungen und Darstellung

![Einstellungen (Windows)](bilder/windows-einstellungen.png)

Änderungen gelten sofort und werden automatisch gespeichert.

**Darstellung**

- Farbschema: Dunkel, Hell oder Automatisch (folgt dem System). Dunkel ist ein fast
  schwarzer Grund mit einem mintgrünen Akzent, Hell dasselbe Muster mit dunkler Schrift.
- Größe der ganzen Oberfläche
- Schriftgröße im Terminal
- Hostliste als Liste oder Kacheln, Detailbereich ein- oder ausgeblendet, Sortierung

**Terminal und Verbindungen**

- Zeilenpuffer (0 = Maximum, 20 000 Zeilen; gilt für neue Tabs)
- Programm für das lokale Terminal
- Verbindung wach halten (Abstand des Lebenszeichens)
- Markieren kopiert, Rechtsklick fügt ein
- Hosts aus `.ssh/config` automatisch übernehmen, oder jetzt übernehmen
- Verlauf führen, Verlauf leeren

**Vaultwarden**

- Server und E-Mail-Adresse, entsperren, sperren, Einträge neu laden, gemerktes Kennwort
  vergessen (siehe [oben](#kennwörter-aus-vaultwarden))

**Sicherheit und Freigaben**

![Sicherheit und Freigaben (macOS)](bilder/macos-sicherheit.png)

Hier steht gesammelt, was von selbst geschieht und was vorher gefragt wird. Die
Einstellungen gelten für dieses Gerät und werden nicht abgeglichen.

| Einstellung | Auswahl (ab Werk zuerst) |
|---|---|
| Neue SSH-Server | Nachfragen · Still annehmen |
| Remotedesktop: Freigaben für neue Hosts | Zwischenablage und Smartcards an; Laufwerke, Geräte und USB-Geräte aus |
| Remotedesktop-Kennwort in Windows (nur Windows) | Bis zum Abmelden · Dauerhaft |
| VNC-Zwischenablage | Nur von dort hierher · Aus · Beide Richtungen |
| RustDesk ohne geprüften Schlüssel | Abbrechen, wenn ein Schlüssel eingetragen ist, sonst Nachfragen · Zulassen |
| Übersicht beim Einlesen | An · Aus |
| SmartScreen in Web-Tabs (nur Windows) | An · Aus |
| Vaultwarden mit schwachem Schutz zulassen | Aus · An |
| Hinweis auf neue Fassungen | An · Aus |

Freigaben und VNC-Zwischenablage lassen sich zusätzlich bei jedem Host einstellen. Unter
Windows folgen Windows Hello, automatische Sperre, Bestätigung vor dem Backup und das
Master-Kennwort für Remotedesktop.

**Daten**

- Speicherort der Daten, Ordner öffnen
- verschlüsseltes Backup erstellen und einlesen
- welches SSH-Programm benutzt wird

Unten stehen Fassung und Commit, aus dem die Fassung gebaut ist.

Unter Windows zeichnet die App mit OpenGL. Fehlt das (etwa in einer virtuellen Maschine
mit einfachem Anzeigetreiber), nimmt sie Direct3D und sagt es beim Start; eingebettete
Fenster können dann überdeckt sein. Scheitert ein Start, steht der Grund in `start.log`
im Datenordner.

---

## Die App für iPhone und iPad

![Hostliste (iPhone)](bilder/ios-hosts.png)

![Host bearbeiten (iPhone)](bilder/ios-formular.png)

Die App liest und schreibt **dieselben Daten** wie die Desktop-App: dasselbe
Backup-Format, dieselben Abgleichsregeln, dieselben Schlüssel-Markierungen,
dieselben Arbeitsbereiche. Am iPhone gibt es unten eine Tab-Leiste, am iPad links eine
Seitenleiste wie am PC.

### Verbindungen

- **SSH-Terminal** (SwiftTerm, SSH über Citadel), mit Prüfung des Hostschlüssels gegen
  die bekannten Hosts. Bei einem neuen Server zeigt die App den Fingerabdruck und fragt;
  auch das ist unter *Sicherheit und Freigaben* einstellbar. Eine Verbindung, die iOS im
  Hintergrund verloren hat, wird erkannt.
- **Remotedesktop** eingebaut (derselbe RDP-Kern wie am Mac): Anmeldung mit NLA, Bild,
  Maus, Tastatur, auf Wunsch Ton und scharfes Bild. Das Zertifikat des Rechners wird beim
  ersten Mal gemerkt; ein anderes später wird erst nach Zustimmung angenommen.
- **RustDesk** eingebaut, mit RustDesks eigener Bibliothek als Unterbau: direkte
  Verbindung, wo es geht, Hardware-Dekodierung, Dateiübertragung. Nach einer Anmeldung
  mit zweitem Faktor und „Diesem Gerät künftig vertrauen“ bleibt das Vertrauen im
  Schlüsselbund des Geräts – nie abgeglichen, nie im Backup.
- **VNC** eingebaut (RFB 3.3–3.8, VNC-Kennwort oder Mac-Anmeldung).
- **Weboberflächen** in der App, mit denselben Regeln wie am Desktop (Anmeldung nur auf
  der gespeicherten Adresse, eigenes Zertifikat wird gemerkt).
- **TeamViewer** öffnet die TeamViewer-App oder den Sitzungslink, sonst TeamViewer Web.
- **PowerShell-Remoting** gibt es hier nicht; der Host zeigt den Hinweis „nur am PC und
  am Mac“.
- **Arbeitsbereiche** zeigen SSH, Webseiten, VNC, Remotedesktop und RustDesk
  nebeneinander; eine TeamViewer-Seite bietet an, die TeamViewer-App zu öffnen.

Bei Remotedesktop und RustDesk steuert ein Finger den Zeiger wie auf einem Trackpad:
Bewegen bewegt den Zeiger, Tippen klickt, Halten und Ziehen zieht, Halten und Loslassen
ist die rechte Taste. Zwei Finger zoomen und verschieben das Bild. Diktat und
Wortvorschläge der Bildschirmtastatur werden korrekt als Tastendrücke übertragen.

![Arbeitsbereich mit Terminal und Weboberfläche (iPhone)](bilder/ios-arbeitsbereich.png)

### Dateien

Ein eingebauter Dateibrowser für

- **SFTP** – mit eigener SSH-Verbindung, sodass ein offenes Terminal daneben
  weiterläuft,
- die **Dateifreigabe (SMB 2 und 3)** des Hosts, angemeldet mit Benutzer und Kennwort
  aus dem Host,
- die Dateien eines **RustDesk**-Gegenübers.

Ganze **Ordner** lassen sich hochladen. Gibt es den Ordner (oder die Datei) schon, fragt
die App: zusammenführen bzw. ersetzen, oder beide behalten.

### Weiteres

- **Snippets** mit Platzhaltern; ausführen in beliebig vielen offenen Sitzungen und auf
  mehreren Hosts zugleich. Snippets lassen sich importieren (Liste, CSV, JSON), die
  Bibliothek ist dieselbe wie am Desktop.
- **Schlüssel** im Schlüsselbund des Geräts („nur dieses Gerät, nur entsperrt“). Neue
  Ed25519-Schlüssel erzeugen oder einen vorhandenen privaten Schlüssel einfügen; den
  öffentlichen Teil teilen. Markierungen (veraltet, nur auf diesem Gerät) wie am Desktop.
- **Verbindung prüfen** und **Alle prüfen**. Was das iPhone nicht selbst prüfen kann
  (die SSH-Anmeldung), sagt der Bericht.
- **Backup** erstellen und einlesen; gespeichert wird, wo man es im Dialog wählt.
- **Synchronisierung** nur über den Sync-Server (kein gemeinsamer Ordner).
- **Wake-on-LAN** über einen „Weckhost“: Ein iPhone kann selbst keinen Broadcast ins
  Heimnetz schicken. Die App meldet sich deshalb per SSH an einem Rechner im Heimnetz an
  und lässt ihn das Weckpaket senden (dort wird `python3` gebraucht).
- **Wecken und verbinden** und **Schlafen legen** wie am Desktop.
- **Widgets:** die Favoriten auf dem Startbildschirm (mittel und groß) oder ein einzelner
  Rechner (klein, auch auf dem Sperrbildschirm). Antippen verbindet. Die Namen der
  gezeigten Rechner sind dort auch bei gesperrter App zu lesen.
- **Kurzbefehle und Siri:** Rechner aufwecken, verbinden und schlafen legen – die Aktionen stehen in der
  App „Kurzbefehle“. Ein eigener Kurzbefehl mit festem Rechner („Büro-PC wecken“) lässt
  sich mit diesem Namen über Siri starten.
- **Im Hintergrund offen halten** (optional): iOS beendet Apps kurz nachdem sie den
  Bildschirm verlassen. Mit dem Schalter hält die App SSH-Verbindungen offen, indem sie
  Standortaktualisierungen anfordert, solange eine Sitzung läuft. Der Standort selbst
  wird weder gelesen noch gespeichert.
- **Portweiterleitungen** vom Desktop werden nur angezeigt und mit dem Backup
  weitergegeben; iOS beendet Verbindungen im Hintergrund, deshalb laufen sie hier nicht.
- **Sperre** mit Face ID, Touch ID oder Gerätecode (siehe [App-Sperre](#app-sperre)).

---

## Der Sync-Server

Ein kleines Rust-Programm ohne Laufzeitabhängigkeiten (`server/`), gedacht für Docker.

### Was er tut

- Er hält **eine verschlüsselte Datei** für alle registrierten Geräte, zählt die
  Stände (Revisionen) und weckt wartende Geräte, sobald sich etwas ändert.
- Jeder Stand wird zuerst unter eigener Nummer geschrieben
  (`history/rev-<nummer>.sshc`, danach unveränderlich); erst dann nennt `meta.json`
  diese Nummer als geltend. Ein Gerät bekommt so nie eine Nummer mit fremden Daten.
- Schlägt das Speichern fehl, erfährt das Gerät es (Fehler 500), und der Stand bleibt.
  Schreiben zwei Geräte gleichzeitig, bekommt das zweite 409 und führt neu zusammen.
- Nach einem Absturz räumt er beim Start auf: Ein angefangener Schreibvorgang wird
  verworfen; ist die Datei des geltenden Stands weg oder beschädigt, gilt der letzte
  gültige Stand (die beschädigte Datei bleibt als `….beschaedigt` liegen).
- Die letzten Stände bleiben in `data/history/` (Standard 30). Jeder lässt sich in der
  App über „Backup einlesen“ öffnen.

### Schnittstelle

Alles unter `/api/v1` mit dem Kopf `Authorization: Bearer <Zugangsschlüssel>`:

| Aufruf | Zweck |
|---|---|
| `GET /health` | Lebenszeichen, ohne Zugangsschlüssel |
| `GET /api/v1/state` | Stand, letzte Änderung, Geräte |
| `GET /api/v1/vault` | die verschlüsselte Datei samt Stand |
| `PUT /api/v1/vault` | neuen Stand schreiben (`base_revision`, `device_id`, `data`) → neue Nummer oder 409 |
| `GET /api/v1/wait?since=N` | wartet bis zu 25 Sekunden auf einen anderen Stand als N |
| `POST /api/v1/devices` | Gerät registrieren (Kennung, Name, Plattform, Fassung) |
| `DELETE /api/v1/devices/<id>` | Gerät austragen |

### Betreiben

Einstellungen über Umgebungsvariablen:

| Variable | Bedeutung | Standard |
|---|---|---|
| `SSHC_TOKEN_FILE` | Datei mit dem Zugangsschlüssel (empfohlen, als Docker-Secret) | – |
| `SSHC_TOKEN` | der Zugangsschlüssel selbst (älterer Weg, für Tests) | – |
| `SSHC_DATA` | Datenordner | `/data` |
| `SSHC_PORT` | Port | `8787` |
| `SSHC_BIND` | Adresse, an der er lauscht | `0.0.0.0` |
| `SSHC_KEEP` | Zahl der aufbewahrten alten Stände | `30` |

Einer der beiden Zugangsschlüssel-Wege ist Pflicht; der Schlüssel muss mindestens 16
Zeichen haben. Ist eine Schlüsseldatei angegeben, aber nicht lesbar oder zu kurz, startet
der Server nicht – er fällt nicht still auf einen alten Wert aus der Umgebung zurück.

Einrichten mit der mitgelieferten `docker-compose.yml`:

```bash
# Zugangsschlüssel erzeugen – in eine Datei, die nur dem Dienst gehört (er läuft als Benutzer 10001)
sudo install -d -m 0750 -o 10001 -g 10001 /etc/remotes-commander-sync
( umask 077; openssl rand -hex 32 | sudo tee /etc/remotes-commander-sync/token >/dev/null )
sudo chown 10001:10001 /etc/remotes-commander-sync/token
sudo chmod 0400 /etc/remotes-commander-sync/token

# Starten (im Ordner server/)
docker compose up -d --build

# Prüfen
curl http://127.0.0.1:8797/health
```

Die Compose-Datei gibt den Port im Behälter (8787) nach außen als 8797 frei, reicht die
Schlüsseldatei als Docker-Secret durch (`SSHC_TOKEN_DATEI` ändert ihren Pfad,
`SSHC_LAUSCHT` die Adresse, an der der Port offen ist) und legt die Daten in `./data`.
Der Zugangsschlüssel steht so in keiner `.env`, nicht in der Compose-Datei und nicht in
`docker inspect`.

Für den Betrieb gehört ein **HTTPS-Proxy** mit gültigem Zertifikat vor den Server
(Beispiel: `https://sync.example.com` → Port 8797), und der Port selbst per Firewall auf
den Proxy begrenzt. Direktes `http://` ist nur innerhalb eines verschlüsselten Tunnels
sinnvoll. Ins offene Internet gehört der Port nicht.

**Zugangsschlüssel erneuern:** neuen Wert in die Datei schreiben,
`docker compose up -d --force-recreate`. Die Geräte melden dann „Der Zugangsschlüssel
stimmt nicht“ und arbeiten mit ihrer Kopie weiter, bis der neue Wert unter „Adresse oder
Zugangsschlüssel ändern“ eingetragen ist; das Gerät bleibt registriert.

Gesichert werden muss nur der Ordner `data/`.

---

## Was gibt es wo

| Funktion | Windows | macOS | Linux | iPhone/iPad |
|---|---|---|---|---|
| SSH-Terminal in Tabs | ✓ | ✓ | ✓ | ✓ |
| Lokales Terminal | PowerShell, PowerShell 7, cmd, WSL | Standard-Shell | Standard-Shell | – |
| Geteilte Ansicht, Arbeitsbereiche | ✓ | ✓ | ✓ | ✓ |
| SFTP | ✓ (System-`sftp`) | ✓ (System-`sftp`) | ✓ (System-`sftp`) | ✓ eingebaut, mit Ordner-Upload |
| Dateifreigabe (SMB) | im Explorer | im Finder | im Dateimanager | eingebauter Browser |
| Remotedesktop | Windows-Steuerelement im Tab; `mstsc`; eigener Kern mit `RC_RDP=eigen` | eigener Kern im Tab, Vollbild im eigenen Fenster | eigener Kern | eigener Kern |
| RDP: Ton, scharfes Bild | nur mit eigenem Kern | ✓ | ✓ | ✓ |
| VNC eingebaut | ✓ (zweiter Weg: UltraVNC Viewer) | ✓ (zweiter Weg: Bildschirmfreigabe) | ✓ | ✓ |
| RustDesk eingebaut | ✓ | ✓ | ✓ | ✓ |
| TeamViewer | App im Tab oder Web | App im eigenen Fenster oder Web | App im eigenen Fenster oder Web | App oder Browser |
| PowerShell-Remoting | `powershell.exe` | `pwsh` | `pwsh` | – |
| Weboberflächen | im Tab (WebView2) | im Tab (WebKit) | im Browser | in der App |
| Eigenes Web-Zertifikat merken | ✓ | – | – | ✓ |
| Fremde Programmfenster im Tab | ✓ | – | – | – |
| Wake-on-LAN | selbst (Broadcast) | selbst (Broadcast) | selbst (Broadcast) | über einen Weckhost per SSH |
| Wecken und verbinden, schlafen legen | ✓ | ✓ | ✓ | ✓ |
| Wartungsblick | ✓ | ✓ | ✓ | ✓ |
| Ein Befehl auf mehreren Hosts, Ergebnisliste | ✓ | ✓ | ✓ | ✓ |
| Kennwörter aus Vaultwarden | ✓ | ✓ | ✓ | ✓ |
| Widgets, Kurzbefehle | – | – | – | ✓ |
| Portweiterleitung | ✓ | ✓ | ✓ | nur angezeigt |
| SSH-Agent einschalten | ✓ | – | – | – |
| Snippets exportieren | ✓ | ✓ | ✓ | – (nur Import) |
| Abgleich über Server | ✓ | ✓ | ✓ | ✓ |
| Abgleich über gemeinsamen Ordner | ✓ | ✓ | ✓ | – |
| Schutz der Daten | Windows Hello (+ Master-Kennwort über Remotedesktop) | Schlüsselbund | Secret Service oder Master-Kennwort | Schlüsselbund, iOS-Datenschutz |
| App-Sperre | Windows Hello | – | – | Face ID / Touch ID / Code |
| Updates | Setup, Neustart | App wird ersetzt, Neustart | `pkexec dpkg -i` | TestFlight |
| Hostplan, Hostliste, `--pruefe-alle` | ✓ | ✓ | ✓ | – |

---

## Befehlszeile und Umgebungsvariablen

Die Desktop-App kennt einige Aufrufe ohne Fenster bzw. für Tests:

| Aufruf | Wirkung |
|---|---|
| `--demo` | startet mit Beispiel-Hosts, ohne echte Daten |
| `--screenshot bild.png [--view …]` | speichert ein Bild des Fensters und endet |
| `--pruefe-alle [--demo]` | „Alle prüfen“ ohne Fenster |
| `--hostliste [datei]` | Hosts als Tabelle, ohne Geheimes |
| `--hostplan plan.json [--anwenden]` | Hostliste nach Plan aufräumen |
| `--update-probe [fassung]` | Update prüfen, ohne einzuspielen |
| `--fassung`, `--version` | Fassung ausgeben |
| `--tresor-check` | Schutz der Dateien prüfen (Windows) |

| Variable | Wirkung |
|---|---|
| `RC_DATA_DIR` | anderer Datenordner |
| `RC_UPDATE_URL` | Update-Server; ohne diese Angabe keine Update-Prüfung |
| `RC_RDP=eigen` | unter Windows den eigenen RDP-Kern nehmen |
| `RC_RDP_TON=0`, `RC_RDP_SCHARF=0` | Ton bzw. scharfes Bild beim eigenen RDP-Kern abschalten (etwa für xrdp) |
| `RC_RUSTDESK_RELAY=1` | RustDesk immer über das Relay verbinden |
| `RC_SCHUTZ=master` | Master-Kennwort statt Kennwortspeicher |
| `RC_RENDERER=d3d` | unter Windows Direct3D statt OpenGL |

---

## Bauen

Voraussetzung ist überall [Rust](https://rustup.rs) (stable).

```bash
cargo test            # alle Tests der Desktop-App
cargo build --release # die Desktop-App für das laufende System
```

| Ziel | Werkzeug | Ergebnis |
|---|---|---|
| Windows (auf Windows) | `make-installer.cmd` – baut die App und das Setup (MSVC, Windows SDK) | `dist\Remotes-Commander-Setup.exe` |
| Windows-Release | `make-release.ps1` – Setup und alles Weitere in einem Ordner und einer ZIP-Datei | `dist\Remotes-Commander-<fassung>\` |
| Windows (ohne Windows) | `make-windows-quer.sh` – baut in einem Linux-Container mit MinGW; braucht nur Docker | `dist/windows/` mit Setup, Programm und `WebView2Loader.dll` |
| Linux | `make-linux-deb.sh` – baut in einem Ubuntu-22.04-Container; braucht nur Docker, läuft auch auf Rechnern mit ARM-Chip (als amd64) | `dist/linux/remotes-commander_<fassung>_amd64.deb` für Ubuntu 22.04 und neuer (x86_64) |
| macOS | `make-macos-app.sh` – braucht die Xcode-Befehlszeilenwerkzeuge und libvpx aus vcpkg für das RustDesk-Bild (`RD_OHNE_VPX=1` baut ohne, nur zum Testen) | `dist/Remotes! Commander.app` und `dist/Remotes-Commander-macOS.dmg`, eine App für Apple-Chip und Intel |
| iPhone/iPad | zuerst `ios/rustdesk-unterbau/bauen.sh` (holt RustDesk und baut es samt RDP-Kern zu einem XCFramework; der erste Lauf dauert lange), dann `ios/Remotes Commander.swiftpm` in Xcode öffnen | App; zum Signieren und Verteilen braucht es ein eigenes Apple-Entwicklerkonto |
| Sync-Server | `cargo test --manifest-path server/Cargo.toml`, `docker build -t remotes-commander-sync server` | Docker-Abbild |

**`installer/`** ist das Windows-Setup. Es enthält die fertige App, installiert für den
angemeldeten Benutzer (ohne Administratorrechte), legt Verknüpfungen im Startmenü und auf
dem Desktop an und einen Eintrag unter *Einstellungen › Apps*. Mit `--uninstall`
entfernt es alles wieder; `--still --warten --starten` nutzt die Update-Funktion.

Übersetzen der iOS-App ohne Signatur:

```bash
xcodebuild -scheme "Remotes Commander" \
  -destination "generic/platform=iOS Simulator" ARCHS=arm64 \
  CODE_SIGNING_ALLOWED=NO build
```

Aufbau des Repositorys:

```
src/          Desktop-App (Rust, eframe/egui)
vendor/       rd_core: RustDesk-kompatibler Kern; rdp_core: RDP-Kern auf IronRDP
installer/    Windows-Setup
server/       Sync-Server mit Dockerfile und docker-compose.yml
ios/          iPhone-/iPad-App (SwiftUI) und ihre Bibliotheken
linux/        Paketierung für Linux
windows-quer/ Baucontainer für Windows ohne Windows
werkzeuge/    Prüfprogramme
docs/         Anleitungen, Dateiformat
```

---

## Lizenz

Die App enthält einen RustDesk-kompatiblen Kern (`vendor/rd_core`, nach dem
öffentlichen RustDesk-Quelltext) und nutzt in der iPhone-/iPad-App RustDesks
Bibliothek. Beide stehen unter der **AGPL-3.0**; deshalb steht das ganze Programm unter
der **AGPL-3.0**.

Weitere fremde Teile: Der RDP-Kern nutzt IronRDP (MIT/Apache-2.0), die
iPhone-/iPad-App für SMB die Bibliothek libsmb2 mit AMSMB2 (LGPL 2.1, Herkunft und
Änderungen in `ios/vendor/AMSMB2/HERKUNFT.md`).
