# SSH Commander – Dateiformat im OneDrive-Ordner (historisch)

> Dieses Dokument beschreibt den Vorgänger SSH Commander 1.3 mit Abgleich über OneDrive.
> Verschlüsselung und Testvektor gelten weiter; den heutigen Stand beschreiben
> [`EXPORT-FORMAT.md`](../EXPORT-FORMAT.md) und [`FUNKTIONEN.md`](FUNKTIONEN.md).

**Version des Formats: 1 · Stand: SSH Commander 1.3.0**

Dieses Dokument beschreibt vollständig, was SSH Commander im gemeinsamen
OneDrive-Ordner ablegt, wie die Datei verschlüsselt ist, was darin steht und
nach welchen Regeln Geräte (Windows, macOS, iPhone, iPad) ihre Daten
zusammenführen. Wer sich an dieses Dokument hält, kann eine eigene App bauen,
die mit SSH Commander Daten austauscht.

Verbindlich ist die Windows-App (Quelltext `src/crypto.rs`, `src/sync.rs`).
Ein fester Testvektor liegt in `docs/testvector/`; die Windows-App prüft in
ihren Tests, dass sie ihn öffnen kann.

---

## 1. Überblick

```
OneDrive\SSH Commander\
├── SSH-Commander-Sync.sshc                 ← die gemeinsame, verschlüsselte Datei
├── SSH-Commander-Sync-BUERO-PC.sshc    ← nur bei Konflikt: Kopie von OneDrive
├── SSH-Commander-Sync-….sshc.zusammengefuehrt  ← bereits übernommene Konfliktkopie
├── .SSH-Commander-Sync.sshc.<geräte-id>.tmp    ← nur kurz während des Schreibens
└── Backups\
    └── SSH-Commander-Backup-JJJJ-MM-TT.sshc    ← manuelle Backups (gleiches Format)
```

- **Eine Datei für alles.** Hosts, Gruppen, Snippets, Portweiterleitungen,
  Verlauf, Einstellungen, SSH-Schlüssel, SSH-Konfiguration, bekannte Server
  und die Liste der registrierten Geräte.
- **Verschlüsselt auf dem Gerät.** OneDrive sieht nur Zeichensalat.
  Verfahren: PBKDF2-HMAC-SHA256 (600 000 Runden) → 256-Bit-Schlüssel →
  AES-256-GCM.
- **Backups haben dasselbe Format**, nur ohne Abschnitt `sync`.
- **Zeichensatz überall UTF-8**, Zeilenenden in Textfeldern `\n`.

---

## 2. Die äußere Hülle (nicht geheim)

Die Datei ist ein JSON-Objekt (UTF-8, ohne BOM). Feldreihenfolge und
Einrückung sind beliebig.

| Feld      | Typ    | Pflicht | Wert / Bedeutung |
|-----------|--------|---------|------------------|
| `format`  | String | ja | immer `"ssh-commander-export"` |
| `version` | Zahl   | ja | `1`. Leser lehnen höhere Werte ab („neuere Version“). |
| `kdf`     | String | ja | `"pbkdf2-sha256"`. (Lesen auch `"argon2id"` – nur frühe Testversionen.) |
| `rounds`  | Zahl   | bei pbkdf2 | `600000`. Gültig sind 1 000 … 10 000 000, sonst „beschädigt“. |
| `m_cost`, `t_cost`, `p_cost` | Zahl | nur bei argon2id | KiB, Durchläufe, Parallelität |
| `salt`    | String | ja | Base64 (Standard, mit `=`), **16 Byte**, zufällig |
| `cipher`  | String | ja | immer `"aes-256-gcm"` |
| `nonce`   | String | ja | Base64, **12 Byte**, bei **jedem** Schreiben neu zufällig |
| `data`    | String | ja | Base64 von *Chiffretext ‖ GCM-Tag (16 Byte)* |

Beispiel:

```json
{
  "format": "ssh-commander-export",
  "version": 1,
  "kdf": "pbkdf2-sha256",
  "rounds": 600000,
  "salt": "AAECAwQFBgcICQoLDA0ODw==",
  "cipher": "aes-256-gcm",
  "nonce": "oKGio6Slpqeoqaqr",
  "data": "…"
}
```

---

## 3. Ver- und Entschlüsseln

### Entschlüsseln

1. JSON lesen, `format`, `cipher`, `version ≤ 1` prüfen.
2. `key = PBKDF2-HMAC-SHA256(passwort als UTF-8-Bytes, salt, rounds, 32 Byte)`
3. `data` Base64-dekodieren; die **letzten 16 Byte sind der Tag**, der Rest
   der Chiffretext.
4. `klartext = AES-256-GCM-Open(key, nonce, chiffretext, tag)` – **ohne**
   zusätzliche Daten (AAD leer).
5. Schlägt die Tag-Prüfung fehl: „Falsches Passwort – oder die Datei wurde
   verändert.“ (Beides ist nicht unterscheidbar, und das ist Absicht.)
6. `klartext` ist UTF-8-JSON nach Abschnitt 4.

### Verschlüsseln

1. Neues Salt (16 Byte) **oder** das Salt der vorhandenen Sync-Datei
   weiterverwenden (spart die langsame Schlüsselableitung; erlaubt, solange
   die Nonce jedes Mal neu ist).
2. Neue zufällige Nonce (12 Byte) – **niemals** zweimal mit demselben
   Schlüssel.
3. Klartext-JSON erzeugen, mit AES-256-GCM versiegeln, `data =
   Base64(chiffretext ‖ tag)`.

### Plattform-Hinweise

| Plattform | PBKDF2 | AES-GCM |
|-----------|--------|---------|
| Windows/macOS (Rust) | `pbkdf2::pbkdf2_hmac::<Sha256>` | `aes_gcm::Aes256Gcm` |
| iOS/iPadOS (Swift)   | `CCKeyDerivationPBKDF(kCCPBKDF2, …, kCCPRFHmacAlgSHA256, 600000, …)` (CommonCrypto) | `AES.GCM.seal/open` (CryptoKit), `SealedBox(nonce:ciphertext:tag:)` |

Die Ableitung dauert auf einem iPhone etwa eine halbe Sekunde – nicht auf
dem Haupt-Thread ausführen und den Schlüssel pro Salt zwischenspeichern.

### Prüfwerte

- `PBKDF2-HMAC-SHA256("passwd", "salt", 1)` beginnt mit `55 ac 04 6e`
  (RFC 7914, Abschnitt 11).
- Testvektor in `docs/testvector/`:
  Passwort `Testpasswort-123`, Salt `000102…0f`, 600 000 Runden →
  Schlüssel `195b9b2e54035b4e929d2bdc8479510594054000eef6ea58488133c15ec5706e`,
  Nonce `a0a1…ab`. `testvector-inhalt.json` ist der erwartete Klartext,
  `testvector-werte.txt` enthält alle Zwischenwerte.

---

## 4. Der Inhalt (Klartext)

JSON-Objekt, **Schlüssel in snake_case**. Unbekannte Felder werden beim Lesen
ignoriert; fehlende Felder bekommen den Standardwert. Beim Schreiben einer
fremden Datei müssen unbekannte Felder **nicht** erhalten bleiben – aber alle
hier beschriebenen schon.

### 4.1 Oberste Ebene

| Feld | Typ | Standard | Bedeutung |
|------|-----|----------|-----------|
| `app` | String | `"SSH Commander"` | Name der schreibenden App |
| `version` | Zahl | `1` | Inhaltsversion |
| `created` | Zahl (u64) | – | Unix-Zeit (Sekunden) des Schreibens |
| `vault` | Objekt | – | die eigentlichen Daten, 4.2 |
| `keys` | Liste | `[]` | SSH-Schlüsselpaare, 4.7 |
| `ssh_config` | String | fehlt | Inhalt von `~/.ssh/config` |
| `known_hosts` | String | fehlt | Inhalt von `~/.ssh/known_hosts` |
| `sync` | Objekt | fehlt | nur in der Sync-Datei, 4.8 |

### 4.2 `vault`

| Feld | Typ | Standard | Synchronisiert? | Bedeutung |
|------|-----|----------|-----------------|-----------|
| `next_id` | u64 | 0 | (abgeleitet) | höchste vergebene ID |
| `hosts` | Liste Host | `[]` | ja | 4.3 |
| `snippets` | Liste Snippet | `[]` | ja | 4.4 |
| `forwards` | Liste Forward | `[]` | ja | 4.5 |
| `history` | Liste Eintrag | `[]` | ja | 4.6 |
| `terminal_font_size` | Zahl | 14.0 | nein (pro Gerät) | Schriftgröße in pt |
| `ui_zoom` | Zahl | 0.0 | nein | Größe der Oberfläche; 0 = 100 % |
| `local_shell` | String | `""` | nein | Programm für das lokale Terminal |
| `keepalive_secs` | u32 | 0 | nein | ServerAliveInterval; 0 = aus |
| `history_off` | Bool | false | nein | Verlauf nicht führen |

„Nicht synchronisiert“ heißt: Jedes Gerät schreibt seine eigenen Werte mit,
beim Zusammenführen werden sie aber nicht übernommen.

### 4.3 Host

| Feld | Typ | Standard | Bedeutung |
|------|-----|----------|-----------|
| `id` | u64 | 0 | eindeutige ID (Abschnitt 5) |
| `label` | String | `""` | Anzeigename; leer = `address` anzeigen |
| `address` | String | `""` | IP, Hostname oder SSH-Alias aus `ssh_config` |
| `port` | u16 | 22 | |
| `username` | String | `""` | leer = Benutzer aus `ssh_config` bzw. Standard |
| `identity_file` | String | `""` | Pfad oder Name des Schlüssels; `""` = Standardschlüssel; **`"-"` = immer nach Passwort fragen** |
| `group` | String | `""` | Gruppe; leer = ohne Gruppe |
| `tags` | String | `""` | durch Komma getrennt |
| `color` | Zahl | 0 | 0–7, Index in die Farbpalette (Abschnitt 9) |
| `startup_command` | String | `""` | wird nach der Anmeldung ausgeführt |
| `last_connected` | u64 | 0 | Unix-Zeit der letzten Verbindung |

`identity_file` kann ein Windows-Pfad sein (`C:\Users\…\.ssh\id_ed25519`)
oder `~/.ssh/id_ed25519`. Andere Geräte nehmen nur den **Dateinamen**
(`id_ed25519`) und suchen den Schlüssel dieses Namens in `keys`.

### 4.4 Snippet

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `id` | u64 | |
| `name` | String | Anzeigename |
| `command` | String | Befehl, darf mehrzeilig sein (`\n`) |
| `group` | String | Kategorie; leer = „Meine Snippets“ |

Die 97 eingebauten Bibliotheks-Snippets stehen **nicht** in der Datei – jede
App bringt sie selbst mit (Liste in `src/library.rs`).

### 4.5 Forward (Portweiterleitung)

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `id` | u64 | |
| `label` | String | Name |
| `host_id` | u64 | ID des Hosts, über den getunnelt wird |
| `kind` | String | `"Local"`, `"Remote"` oder `"Dynamic"` (SOCKS) – genau so geschrieben |
| `bind_port` | u16 | lokaler bzw. entfernter Port |
| `dest_host` | String | Ziel (bei `Dynamic` ohne Bedeutung) |
| `dest_port` | u16 | Ziel-Port (bei `Dynamic` ohne Bedeutung) |

### 4.6 Verlaufseintrag (`history`)

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `time` | u64 | Unix-Zeit |
| `host_label` | String | Anzeigename damals |
| `target` | String | z. B. `root@198.51.100.43` |
| `kind` | String | `"SSH"`, `"SSH (Fenster)"`, `"Schnellverbindung"`, `"Tunnel"` |

Neueste zuerst, höchstens 200 Einträge.

### 4.7 Schlüssel (`keys`)

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `name` | String | Dateiname, z. B. `id_ed25519` |
| `private` | String | privater Schlüssel im OpenSSH-Format (`-----BEGIN OPENSSH PRIVATE KEY-----`) |
| `public` | String | eine Zeile: `ssh-ed25519 AAAA… kommentar` |

Unterstützt werden mindestens `ssh-ed25519` und `ssh-rsa`. Ein auf dem iPhone
erzeugter Ed25519-Schlüssel ist ein normaler OpenSSH-Schlüssel
(`openssh-key-v1`, unverschlüsselt) und funktioniert am PC.
Ob Schlüssel überhaupt in der Datei stehen, entscheidet jedes Gerät
(„SSH-Schlüssel mit teilen“).

### 4.8 `sync`

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `revision` | u64 | wird bei **jedem** Schreiben um 1 erhöht |
| `writer` | String | Geräte-ID des letzten Schreibers |
| `devices` | Liste | registrierte Geräte, neueste zuerst |

Gerät:

| Feld | Typ | Bedeutung |
|------|-----|-----------|
| `id` | String | 16 Hex-Zeichen, zufällig, einmal pro Installation |
| `name` | String | z. B. `BUERO-PC`, `Mein iPhone` |
| `platform` | String | `"windows"`, `"macos"`, `"ios"`, `"linux"` |
| `last_seen` | u64 | Unix-Zeit des letzten Schreibens dieses Geräts |

---

## 5. IDs

- IDs von Hosts, Snippets und Regeln sind **u64** und über alle Geräte
  eindeutig.
- Neue ID: `max(next_id + 1, Millisekunden_seit_1970 × 1000 + Zufall(0…999))`;
  danach `next_id` auf diesen Wert setzen. So vergeben zwei Geräte praktisch
  nie dieselbe ID.
- Achtung JavaScript: Werte über 2^53 sind möglich – als Ganzzahl (BigInt)
  behandeln, nie als Gleitkommazahl.
- Kommt es doch zu einer Kollision (gleiche ID, anderer Inhalt, beide neu),
  bekommt der lokale Eintrag beim Zusammenführen eine neue ID.

---

## 6. Ablauf einer Synchronisierung

Jedes Gerät speichert lokal (nicht in OneDrive):

- seine eigene Arbeitskopie (Windows: `%APPDATA%\SSH Commander\vault.json`),
- die **Basis** = Stand der letzten erfolgreichen Synchronisierung
  (`sync_base.json`: `{hosts, snippets, forwards, history}`),
- `sync.json`: Ordner, Geräte-ID, Gerätename, „Schlüssel teilen“,
- das Passwort im Tresor des Systems (Windows-Anmeldeinformationen,
  Apple-Schlüsselbund).

**Auslöser:** 1,5 s nach einer lokalen Änderung, wenn sich die Datei im
Ordner geändert hat (Änderungszeit + Größe, alle 4–10 s geprüft), alle
10 Minuten (Lebenszeichen) und nach einem Fehler alle 15–30 s.

**Ein Durchgang** (höchstens 4 Versuche):

1. **Lesen:** Zeitstempel (Änderungszeit + Größe) der Sync-Datei merken,
   Datei lesen und entschlüsseln. Fehlt sie: neu anlegen (erstes Gerät).
2. **Zusammenführen** (Abschnitt 7): `basis`, `lokal`, `entfernt`.
3. **Konfliktkopien** einarbeiten (Abschnitt 8).
4. **Schlüssel, ssh_config, known_hosts** vereinigen (Abschnitt 7.3).
5. **Schreiben nötig?** Ja, wenn die Datei fehlte, das Ergebnis vom
   gelesenen Stand abweicht, Konfliktkopien übernommen wurden, oder das
   eigene Gerät in `devices` fehlt bzw. älter als 10 Minuten ist.
6. **Schreiben:** eigenes Gerät in `devices` aktualisieren, `revision + 1`,
   `writer` = eigene ID; Datei verschlüsseln; **direkt vor dem Schreiben
   den Zeitstempel erneut prüfen** – hat er sich geändert, zurück zu 1;
   sonst in eine temporäre Datei `.SSH-Commander-Sync.sshc.<geräte-id>.tmp`
   schreiben und auf `SSH-Commander-Sync.sshc` umbenennen (ersetzen).
   (iOS: über `NSFileCoordinator`, Optionen `.forReplacing`.)
7. **Übernehmen:** Ergebnis in die lokale Arbeitskopie, Basis = Ergebnis.
   Hat der Nutzer während des Durchgangs etwas geändert, wird diese
   Änderung mit `merge(basis = Stand_bei_Start, lokal = jetzt, entfernt =
   Ergebnis)` darübergelegt und ein neuer Durchgang angestoßen.
   Neue Schlüssel werden ins Schlüsselverzeichnis/den Schlüsselbund
   geschrieben (vorhandene **nie** überschrieben), `ssh_config` und
   `known_hosts` lokal ergänzt.

**Offline:** Schlägt Lesen oder Schreiben fehl, bleibt alles lokal wie es ist
(Basis unverändert). Beim nächsten Erfolg führt der Dreiwege-Abgleich die
Änderungen zusammen – nichts geht verloren.

---

## 7. Regeln zum Zusammenführen

### 7.1 Listen mit ID (Hosts, Snippets, Regeln)

Gegeben `B` (Basis, kann fehlen), `L` (lokal), `R` (entfernt).
„Natürlicher Schlüssel“: Host = `kleinbuchstaben(address)|username|port`,
Snippet = `name|command`, Regel = `label|bind_port`.

```
wenn B fehlt (erste Anmeldung eines Geräts):
    L := L ohne alle Einträge, deren natürlicher Schlüssel in R vorkommt

ergebnis := []
für jeden r in R (Reihenfolge von R):
    b := B[r.id], l := L[r.id]
    b und l vorhanden:  wenn l ≠ b und r = b → l   sonst → r
                        (nur hier geändert → hier; sonst gilt der gemeinsame Stand)
    b vorhanden, l fehlt:  (hier gelöscht) → behalten nur wenn r ≠ b
    b fehlt, l vorhanden:  (beide neu, gleiche ID) → r; und wenn l ≠ r: l mit neuer ID anhängen
    beide fehlen:          → r  (dort neu)
für jeden l in L, dessen id nicht in R ist (Reihenfolge von L):
    b := B[l.id]
    b vorhanden: (dort gelöscht) → behalten nur wenn l ≠ b
    b fehlt:     → l  (hier neu)
```

Gleichheit „=“ heißt: **alle Felder** gleich.

Zusammengefasst: Eine Änderung auf nur einer Seite setzt sich durch; ändern
beide Seiten denselben Eintrag, gilt der gemeinsame (entfernte) Stand;
Löschen wandert mit, verliert aber gegen eine Änderung auf der anderen
Seite.

### 7.2 Verlauf

Vereinigung beider Listen, Duplikate (gleiche `time`, `host_label`,
`target`, `kind`) entfernt, nach `time` absteigend, höchstens 200.

### 7.3 Schlüssel, ssh_config, known_hosts

- **Schlüssel:** Vereinigung nach `name`. Gibt es lokal schon einen
  Schlüssel gleichen Namens mit anderem Inhalt, wird der neue lokal als
  `name_import` (dann `name_import2` …) gespeichert. Nie überschreiben, nie
  löschen.
- **ssh_config:** in Blöcke zerlegen; ein Block beginnt mit einer Zeile
  `Host …` oder `Match …` (Groß-/Kleinschreibung egal, Trenner Leerzeichen
  oder `=`); Namen eines `Host`-Blocks = die Wörter danach, klein
  geschrieben; ein `Match`-Block heißt `match <rest>`. Aus der zweiten Datei
  werden nur Blöcke angehängt, deren Namen in der ersten **keiner**
  vorkommt – davor die Zeile `# Aus SSH-Commander-Backup übernommen`. Die
  alte lokale Datei bleibt als `config.bak`.
- **known_hosts:** Zeilen anhängen, die (ohne Rand-Leerzeichen) noch nicht
  vorkommen; leere Zeilen und `#`-Kommentare überspringen.

---

## 8. Konfliktkopien

Speichern zwei Geräte fast gleichzeitig, behält OneDrive beide Fassungen und
benennt eine um, z. B. `SSH-Commander-Sync-BUERO-PC.sshc`
(Dropbox: `… (Konfliktkopie …).sshc`, iCloud: `SSH-Commander-Sync 2.sshc`).

Erkennung: jede Datei im Ordner, deren Name mit `SSH-Commander-Sync` beginnt,
auf `.sshc` endet und nicht `SSH-Commander-Sync.sshc` ist.

Behandlung bei jedem Durchgang:

1. Kopie mit demselben Passwort entschlüsseln. Klappt das nicht (anderer
   Speicherort), die Datei **in Ruhe lassen**.
2. `ergebnis := merge(B, Kopie, ergebnis)` – die Kopie wird wie eine
   lokale Seite behandelt.
3. Schlüssel, ssh_config, known_hosts der Kopie mit vereinigen.
4. Nach erfolgreichem Schreiben der Hauptdatei die Kopie umbenennen in
   `<name>.zusammengefuehrt` (nicht löschen). Solche Dateien darf der Nutzer
   jederzeit löschen.

---

## 9. Darstellung (für eine passende App)

Farbpalette der Hosts (`color` 0–7):
`#F08A4B`, `#3DA5F5`, `#3DDC97`, `#C67CF2`, `#F25F86`, `#F2C94B`, `#4BD0D8`,
`#8A93F8`.
Akzentfarbe `#3DDC97`, Hintergrund `#1B1E2B`, Flächen `#242838`,
Terminal `#12131B`, Text `#E6E8EF`, gedämpfter Text `#8D93A8`,
Warnung `#F2C94B`, Fehler `#F06C75`.

---

## 10. Sicherheit

- Ohne Passwort ist die Datei nicht zu öffnen; ein verlorenes Passwort lässt
  sich nicht wiederherstellen (die Kopien auf den Geräten bleiben).
- Passwörter für Server stehen **nie** in der Datei.
- Private Schlüssel nur, wenn auf dem schreibenden Gerät „SSH-Schlüssel mit
  teilen“ an ist.
- Die Datei ist gegen Veränderung geschützt (GCM-Tag); eine veränderte Datei
  wird abgelehnt und nicht teilweise übernommen.
- Die Apps selbst sind zusätzlich gesperrt: Windows Hello (Windows) bzw.
  Face ID/Touch ID/Gerätecode (iPhone/iPad).

---

## 11. Fehlermeldungen (für eine einheitliche Oberfläche)

| Lage | Text |
|------|------|
| kein JSON / falsches `format` | „Das ist keine Exportdatei von SSH Commander.“ |
| `version > 1` | „Diese Datei stammt aus einer neueren Version. Bitte SSH Commander aktualisieren.“ |
| Base64/Werte kaputt | „Die Datei ist beschädigt.“ |
| Tag falsch | „Falsches Passwort – oder die Datei wurde verändert.“ |
| Klartext kein gültiges JSON | „Der Inhalt der Datei ist unlesbar.“ |
| Ordner nicht erreichbar | „Offline – Änderungen bleiben auf diesem Gerät und werden nachgereicht.“ |

---

## 12. Prüfliste für eine eigene Umsetzung

- [ ] `docs/testvector/testvector.sshc` mit `Testpasswort-123` öffnen;
      Inhalt gleich `testvector-inhalt.json`.
- [ ] Eigene Datei schreiben, von der Windows-App öffnen lassen.
- [ ] Falsches Passwort wird abgelehnt.
- [ ] Erste Anmeldung mit gleichen Hosts auf beiden Seiten → keine Doppelten.
- [ ] Löschen auf Gerät A erscheint auf Gerät B.
- [ ] Offline geänderter Host bleibt nach dem Abgleich erhalten.
- [ ] Konfliktkopie wird übernommen und umbenannt.
- [ ] Vorhandener Schlüssel wird nie überschrieben.
