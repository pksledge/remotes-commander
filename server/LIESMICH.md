# Remotes! Commander – Sync-Server

Ein kleiner Server für Docker, bei dem sich jede Remotes! Commander-App (Windows,
macOS, Linux, iPhone/iPad) registriert. Er hält **eine verschlüsselte Datei** mit
Hosts, Gruppen, Snippets, Portweiterleitungen, Verlauf, Arbeitsbereichen und – auf
Wunsch – SSH-Schlüsseln, SSH-Konfiguration und bekannten Servern, und er sagt allen
Geräten sofort Bescheid, wenn sich etwas ändert.

- **Verschlüsselt wird auf den Geräten** (AES-256-GCM, Schlüssel aus dem
  Sync-Passwort über PBKDF2-HMAC-SHA256). Der Server kennt weder das Passwort noch
  den Inhalt.
- **Offline geht weiter:** Jedes Gerät arbeitet mit seiner eigenen Kopie. Ist der
  Server nicht erreichbar, werden Änderungen gesammelt und beim nächsten Kontakt
  zusammengeführt.
- **Nicht ins offene Internet:** Der Server spricht nur HTTP. Davor gehört ein
  HTTPS-Proxy mit gültigem Zertifikat (z. B. `https://sync.example.com` → Port
  8797), oder er wird nur in einem verschlüsselten Tunnel (WireGuard, Tailscale)
  erreicht. Die Apps prüfen das Zertifikat wie ein Browser und weisen auf ein
  `http://` außerhalb eines solchen Tunnels hin.

Ohne Server geht es auch: ein **gemeinsamer Ordner**, den ein Werkzeug wie Syncthing
auf allen Geräten gleich hält (nur Desktop; in der App „Gemeinsamer Ordner“).

## Einrichten

Voraussetzung: ein Rechner mit Docker und Docker Compose.

1. **Ordner anlegen** und den Ordner `server/` dieses Repositorys hineinkopieren
   (Dockerfile, docker-compose.yml, Cargo.toml, Cargo.lock, `src/`).
2. **Port prüfen:** `ss -ltn | grep 8797` darf nichts zeigen. Die Compose-Datei gibt
   den Port im Behälter (8787) nach außen als **8797** frei.
3. **Zugangsschlüssel erzeugen** – in einer Datei außerhalb jeder Freigabe, die allein
   dem Dienst gehört (er läuft als Benutzer 10001):

   ```bash
   sudo install -d -m 0750 -o 10001 -g 10001 /etc/remotes-commander-sync
   ( umask 077; openssl rand -hex 32 | sudo tee /etc/remotes-commander-sync/token >/dev/null )
   sudo chown 10001:10001 /etc/remotes-commander-sync/token
   sudo chmod 0400 /etc/remotes-commander-sync/token
   ```

   Den Wert zusätzlich in einem Kennwortmanager ablegen; er wird auf jedem Gerät
   einmal eingetragen. Er steht danach in keiner `.env`, nicht in der Compose-Datei
   und nicht in `docker inspect`; der Behälter bekommt die Datei als Docker-Secret
   (`SSHC_TOKEN_FILE`).
4. **`.env` nur bei Abweichungen:** `cp .env.example .env` – sie enthält höchstens den
   Pfad der Schlüsseldatei (`SSHC_TOKEN_DATEI`) und die Adresse, an der der Port offen
   ist (`SSHC_LAUSCHT`).
5. **Starten:** `docker compose up -d --build`
6. **Prüfen:** `curl http://127.0.0.1:8797/health` →
   `{"ok":true,"name":"SSH Commander Sync",…}` (die Kennung stammt aus der Zeit vor
   der Umbenennung in Remotes! Commander und bleibt, damit ältere Geräte den Server
   erkennen). Im Protokoll (`docker logs remotes-commander-sync`) steht
   „auf Port 8787 … Stand 0“ (das ist der Port im Behälter).
7. **HTTPS-Proxy** (Nginx, Caddy, Traefik …) auf Port 8797 zeigen lassen und den Port
   selbst per Firewall auf den Proxy begrenzen.

Gesichert werden muss nur der Ordner `data/`.

### Einstellungen

| Variable | Bedeutung | Standard |
|---|---|---|
| `SSHC_TOKEN_FILE` | Datei mit dem Zugangsschlüssel (empfohlen, als Docker-Secret) | – |
| `SSHC_TOKEN` | der Zugangsschlüssel selbst (älterer Weg, nur für Tests) | – |
| `SSHC_DATA` | Datenordner | `/data` |
| `SSHC_PORT` | Port im Behälter | `8787` |
| `SSHC_BIND` | Adresse, an der er lauscht (`127.0.0.1` für einen Test) | `0.0.0.0` |
| `SSHC_KEEP` | Zahl der aufbewahrten alten Stände | `30` |

Einer der beiden Zugangsschlüssel-Wege ist Pflicht; der Schlüssel muss mindestens 16
Zeichen haben.

## In der App

**Sync › Gemeinsamer Speicherort**

1. „Sync-Server“ wählen, die Adresse eintragen (die `https`-Adresse des Proxys, oder
   im Tunnel `http://<adresse>:8797`) und den Zugangsschlüssel, dann
   **Verbindung prüfen**.
2. Auf dem **ersten Gerät** ein Sync-Passwort festlegen und **Speicherort anlegen** –
   die jetzigen Daten werden dort angelegt.
3. Auf **jedem weiteren Gerät** dieselbe Adresse, denselben Schlüssel und dasselbe
   Passwort eingeben und **Gerät registrieren** – vorhandene Hosts werden
   zusammengeführt, nicht verdoppelt.

Danach läuft alles von allein. Unter „Registrierte Geräte“ steht, welches Gerät wann
zuletzt da war. Passwort und Zugangsschlüssel liegen im Kennwortspeicher des Systems
bzw. in der geschützten Datei der App.

## Gut zu wissen

- **Sync-Passwort ≠ Zugangsschlüssel.** Der Schlüssel lässt ein Gerät mit dem Server
  reden; das Passwort öffnet die Daten. Geht das Passwort verloren, sind die Daten auf
  dem Server nicht wiederherstellbar – die Kopien auf den Geräten bleiben erhalten.
- **Ältere Stände:** Die letzten 30 liegen in `data/history/`. Jeder lässt sich in der
  App über „Backup einlesen“ öffnen.
- **Ein Stand = Daten + Nummer.** Die Daten jedes Stands liegen unter ihrer eigenen
  Nummer in `data/history/rev-000000NN.sshc` und werden danach nie mehr verändert;
  erst wenn sie auf der Platte sind, schreibt der Server in `data/meta.json`, dass
  Stand NN gilt. Schlägt das Speichern fehl, erfährt das Gerät es (Fehler 500), und
  der Stand bleibt. Schreiben zwei Geräte gleichzeitig, bekommt das zweite 409 und
  führt neu zusammen.
- **Nach einem Absturz** räumt der Server beim Start selbst auf und schreibt ins
  Protokoll, was er getan hat: Ein angefangener Schreibvorgang wird verworfen; ist die
  Datei des geltenden Stands weg oder beschädigt, gilt der letzte gültige Stand aus
  `history/` (die beschädigte Datei bleibt als `….beschaedigt` liegen).
- **Zugangsschlüssel erneuern:** neuen Wert in die Schlüsseldatei schreiben,
  `docker compose up -d --force-recreate`. Die Geräte melden „Der Zugangsschlüssel
  stimmt nicht“ und arbeiten mit ihrer Kopie weiter, bis der neue Wert unter
  **Adresse oder Zugangsschlüssel ändern** eingetragen ist – das Gerät bleibt dabei
  registriert. Eine Schlüsseldatei, die benannt, aber nicht lesbar oder zu kurz ist,
  beendet den Start (kein stilles Weiterlaufen mit einem alten Wert aus der Umgebung).
- **Was der Server unverschlüsselt sieht:** die Nummer des Stands, die Zeit der letzten
  Änderung, welches Gerät zuletzt geschrieben hat und die Liste der registrierten
  Geräte (Kennung, Name, Plattform, Fassung der App, Zeitpunkte).

## Schnittstelle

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

Der Inhalt ist das Format aus [`EXPORT-FORMAT.md`](../EXPORT-FORMAT.md).
