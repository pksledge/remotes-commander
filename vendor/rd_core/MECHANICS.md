# RustDesk-Kern – Werte und Regeln

Vorlage ist der öffentliche RustDesk-Quelltext (AGPL-3.0):
[github.com/rustdesk/rustdesk](https://github.com/rustdesk/rustdesk), Tag `1.5.3`
(Commit `95cca3f661f635b3cc85c04935fe8d96d8f432ef`), mit dem Untermodul
`libs/hbb_common` auf Commit `fae47e024dd83cef6aaecde0aa7d11731df11649`.
Deshalb steht dieser Baustein ebenfalls unter AGPL-3.0. Welche Dateien hier
davon abgeleitet sind und was anders ist, steht in [HERKUNFT.md](HERKUNFT.md).
Bei jedem Wert unten steht die Datei dieses Stands, aus der er stammt
(`hbb_common/…` meint `libs/hbb_common/…`).

**Live geprüft am 12.11.2026 gegen einen eigenen RustDesk-Server** (Beispiel `probe`):
unbekannte ID → „ID existiert nicht“; eigene ID dieses Rechners → Gegenstelle
gefunden, Schlüssel vom Server bestätigt, Relay gepaart, Identität der
Gegenstelle geprüft, Sitzung verschlüsselt, Passwort-Abfrage empfangen.

## Server-Auswahl (`hbb_common/src/config.rs`, `Config::get_rendezvous_server`)

1. fest eingebaute Überschreibung (Build-Option), falls gesetzt
2. Option `custom-rendezvous-server`
3. Option `rendezvous-servers`, durch Komma (0x2c) getrennt
4. sonst `rs-ny.rustdesk.com` (`RENDEZVOUS_SERVERS`)

Relay aus Option `relay-server` (`keys::OPTION_RELAY_SERVER`). Der Baustein liest diese Werte
und den Schlüssel `key` aus `%APPDATA%\RustDesk\config\RustDesk2.toml`
(`RD_CORE_KEY` überschreibt den Schlüssel). `key` ist der **öffentliche**
Server-Schlüssel (Ed25519, Base64, 32 Byte); er wird nie angezeigt. Der private
Schlüssel des Servers wird nicht gebraucht und bleibt auf dem Server.

## Ports und Zeiten

| Wert | Zahl | Quelle |
|---|---|---|
| ID-Server (TCP) | 21116 | `hbb_common/src/config.rs` (`RENDEZVOUS_PORT`); live bestätigt |
| Relay | 21117 | `hbb_common/src/config.rs` (`RELAY_PORT`); live bestätigt |
| Verbindungs-/Lese-Zeitlimit | 18000 ms | `hbb_common/src/config.rs` (`CONNECT_TIMEOUT`, `READ_TIMEOUT`) |
| Warten auf Schlüsseltausch vom Server | 3000 ms | eigene Wahl |
| Warten auf die Gegenstelle | 10000 ms | eigene Wahl |
| Server-Erreichbarkeitstest | 3000 ms | eigene Wahl |

## Rahmen auf TCP (`hbb_common/src/bytes_codec.rs`, `hbb_common/src/tcp.rs`)

Kopf 1–4 Byte little-endian: `(Länge << 2) | (Kopfbytes − 1)`, dann die Nutzlast.
Nach dem Schlüsseltausch wird jede Nutzlast mit XSalsa20-Poly1305 versiegelt;
Nonce = Zähler je Richtung (ab 1), 8 Byte little-endian, Rest Null.

## Ablauf „Verbinden“ (live bestätigt)

Nachrichten und Feldnummern: `hbb_common/protos/rendezvous.proto` (ID-Server,
Relay) und `libs/base/protos/message.proto` (zwischen den Geräten).

1. TCP zum ID-Server; bietet der Server einen signierten Schlüsseltausch an,
   wird er geprüft und verschlüsselt (dieser Server bietet keinen an).
2. `PunchHoleRequest` (Feld 8): id, NAT-Typ symmetrisch, Schlüssel, Version, Relay erzwingen.
3. Antwort `PunchHoleResponse` (11): ohne Adresse = Fehler (0 ID existiert nicht,
   2 offline, 3 Schlüssel falsch, 4 Schlüssel überlastet). Mit Adresse = gefunden;
   dann auf **neuer** Verbindung `RequestRelay` (18) mit eigener UUID,
   `secure` wenn der Server den Schlüssel der Gegenstelle bestätigt hat.
4. `RelayResponse` (19); Schlüssel der Gegenstelle = vom Server signiertes
   IdPk {id, pk}.
5. TCP zum Relay, `RequestRelay` mit derselben UUID und dem Schlüssel.
6. Gegenstelle sendet `SignedId` (Message-Feld 3): von ihr signiertes IdPk mit
   temporärem Schlüssel → geprüft; Antwort `PublicKey` (Feld 4) mit
   versiegeltem Sitzungsschlüssel; ab dann verschlüsselt.
7. Gegenstelle sendet `Hash` (Feld 9: salt, challenge) = Passwort-Abfrage.
   **Hier endet dieser Baustein** (Anmeldung ist der nächste Schritt).

## Version 0.3: Fernsteuerung (steuernde Seite)

8. `LoginRequest` (Message-Feld 7): Gegenstellen-ID, Passwort-Hash
   `sha256(sha256(Passwort + salt) + challenge)`, eigene ID und Name,
   `OptionMessage` mit den Sitzungs-Einstellungen. Antwort `LoginResponse` (8):
   Fehlertext oder Geräteinfo (Rechnername, System, Bildschirme).
   **Live bestätigt:** ein falsches Passwort ergibt RustDesks „Wrong Password“
   (`src/lang/de.rs`: „Falsches Passwort“).
9. Bild: `VideoFrame` (6) mit VP9 (Feld 6) oder VP8 (Feld 12), entschlüsselt mit
   libvpx (die Fassung je Paket steht in THIRD-PARTY-NOTICES.txt), YUV→RGB nach BT.601.
   Andere Codecs (AV1, H.264, H.265) zeigt diese Version nicht an; sie meldet sie
   der Gegenstelle als nicht unterstützt.
10. Verzögerungstest (5) wird unverändert zurückgeschickt.
11. Maus (10): Maske = Art (0 bewegen, 1 drücken, 2 loslassen, 3 Rad) |
    Taste << 3 (1 links, 2 rechts, 4 Mitte); Koordinaten auf den entfernten
    Bildschirm umgerechnet. Tastatur (15): Sondertasten als ControlKey,
    Text als Zeichenfolge, Tastenkürzel als Zeichen mit Strg/Alt/Umschalt.
    Strg+Alt+Entf = 100, Sperren = 101. Aktualisieren = Misc (19) refresh_video.
12. Zwischenablage (16): ankommender Text wird übernommen (nur unkomprimiert),
    beim Einfügen wird der lokale Text vorher geschickt.
    **Bild, Maus und Tastatur sind noch nicht live geprüft** (dafür braucht es
    das echte Passwort eines Geräts).

## Version 0.4: macOS und weitere Funktionen

- macOS: RustDesk-Einstellungen aus `~/Library/Preferences/com.carriez.RustDesk/RustDesk2.toml`,
  eigene Daten in `~/Library/Application Support/RemotesCommander`, Plattformname
  „Mac OS“, Befehlstaste → Meta. Gebaut auf einem Mac mit `packaging/macos/build-macos.sh`
  (libvpx über vcpkg, Apple-Chip + Intel als ein Programm, ad-hoc signiert, .dmg).
- Entfernter Mauszeiger: CursorData (Message 12: id, hotx, hoty, Breite, Höhe,
  Farben zstd-gepackt), CursorPosition (13), CursorId (14). Farbreihenfolge RGBA
  geschätzt.
- Bildschirm wechseln: Misc (19) switch_display (5) {display = 1}.
- Chat: Misc chat_message (4) {text = 1}, beide Richtungen.
- Eingabe an der Gegenstelle sperren: OptionMessage block_input (5).
- Gegenstelle neu starten: Misc restart_remote_device (14).
- Zwischenablage: compress = 1 bedeutet zstd, wird jetzt entpackt.
- Adressbuch gespeichert (`peers.txt`), Favoriten zuerst, umbenennen/entfernen.
- Nicht live geprüft (braucht ein echtes Passwort): alles nach der Anmeldung.

## Sitzungs-Einstellungen (`hbb_common/src/config.rs`, `UserDefaultConfig::get` und `keys`; Grenzen der Oberfläche in `flutter/lib/consts.dart`)

| Einstellung | Standard | erlaubt | wirkt |
|---|---|---|---|
| view_style | original | original, adaptive | ja |
| scroll_style | scrollauto | scrollauto, scrolledge, scrollbar | teilweise |
| image_quality | balanced | balanced, best, low, custom | ja |
| custom_image_quality | 50 | 10–4095 | ja (Wert << 8, geschätzt) |
| custom-fps | 30 | 5–120 | ja |
| codec-preference | auto | auto, vp8, vp9, av1, h264, h265 | ja (Wunsch an Gegenstelle) |
| trackpad-speed | 100 | 10–1000 | ja (Mausrad) |
| edge-scroll-edge-thickness | 100 | 20–150 | gespeichert |
| keyboard_mode | legacy | legacy, map, translate | nur legacy |
| Schalter (Standard aus, geschätzt): show_remote_cursor, lock_after_session_end, privacy_mode, disable_clipboard, disable_audio, view_only, swap-left-right-mouse, reverse_mouse_wheel, show_quality_monitor, collapse_toolbar | | | ja |
| Schalter nur gespeichert: zoom-cursor, follow_remote_cursor, follow_remote_window, displays_as_individual_windows, i444, allow_swap_key, enable-file-copy-paste (Standard an) | | | nein |

Gespeichert in `%APPDATA%\RemotesCommander\session-options.txt`.

## Online-Abfrage

`OnlineRequest` (23) wird von diesem (freien) Server nicht beantwortet: er
schließt die Verbindung. Der Baustein meldet dann „vom Server nicht beantwortet“.

## ID-Regeln (`hbb_common/src/lib.rs`, `is_valid_custom_id`; Text `id_change_tip` in `src/lang/de.rs`)

a-z, A-Z, 0-9, - und _; erstes Zeichen ein Buchstabe; 6–16 Zeichen. Reine
Ziffern-IDs (vom Server vergeben) werden ebenfalls angenommen.

## Fehlermeldungen (deutsche Texte aus `src/lang/de.rs`)

ID existiert nicht · Verbindung zum Rendezvous-Server fehlgeschlagen ·
Entfernter Desktop ist offline · Schlüssel stimmen nicht überein ·
Zeitüberschreitung · Verbindung zum Relay-Server fehlgeschlagen.

## libvpx für den MSVC-Bau unter Windows

Das Bild entschlüsselt libvpx. Eine fertige Bibliothek liegt nicht im Repository; wer
mit Microsofts Werkzeugen (Ziel `x86_64-pc-windows-msvc`) baut, erzeugt sie mit
[vcpkg](https://github.com/microsoft/vcpkg) selbst:

```
vcpkg install libvpx:x64-windows-static-md
set RD_VPX_DIR=<vcpkg>\installed\x64-windows-static-md\lib
```

Die veröffentlichten Pakete verwenden libvpx 1.16.0 (vcpkg) auf dem Mac, 1.15.2 mit
MinGW gebaut unter Windows (`windows-quer/Dockerfile.bau`) und unter Linux die
libvpx der Distribution. Ohne libvpx baut alles trotzdem, nur ohne RustDesk-Bild
(`build.rs`).
