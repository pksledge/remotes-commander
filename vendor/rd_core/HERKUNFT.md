# rd_core – nach dem öffentlichen RustDesk-Quelltext

rd_core ist eine eigene, schlanke Umsetzung der Client-Seite von RustDesk in Rust. Sie
übernimmt **keine** RustDesk-Crates (hbb_common, scrap, …), folgt aber in Protokoll,
Vorgaben und Texten dem öffentlichen Quelltext und steht deshalb wie dieser unter der
**GNU Affero General Public License 3.0** (siehe LICENSE im Wurzelordner).

## Vorlage

| | |
|---|---|
| Projekt | RustDesk, https://github.com/rustdesk/rustdesk |
| Stand | Tag `1.5.3`, Commit `95cca3f661f635b3cc85c04935fe8d96d8f432ef` |
| Untermodul | `libs/hbb_common`, Commit `fae47e024dd83cef6aaecde0aa7d11731df11649` |
| Lizenz | AGPL-3.0 (Datei `LICENCE` im RustDesk-Repo) |

## Was wovon abgeleitet ist

| Datei hier | Vorlage in RustDesk 1.5.3 | Übernommen |
|---|---|---|
| `src/codec.rs` | `libs/hbb_common/src/bytes_codec.rs`, `libs/hbb_common/src/tcp.rs` | Rahmenformat (1–4 Byte Kopf), Verschlüsselung mit XSalsa20-Poly1305 und Zähler als Nonce |
| `src/config.rs` | `libs/hbb_common/src/config.rs` | Reihenfolge der Serverwahl (`Config::get_rendezvous_server`), Standardports 21116/21117, Zeitgrenzen |
| `src/messages.rs`, `src/rendezvous.rs` | `libs/hbb_common/protos/rendezvous.proto`, `AddrMangle` in `libs/hbb_common/src/lib.rs`, `secure_tcp` in `src/common.rs`, `create_relay` in `src/client.rs` | Nachrichtennamen und Feldnummern, Adresskodierung, Ablauf über ID-Server und Relay |
| `src/remote.rs`, `src/files.rs` | `libs/base/protos/message.proto`, `libs/base/src/fs.rs`, `src/server/connection.rs`, `src/client.rs` | Nachrichtenaufbau für Anmeldung, Bild, Eingabe und Dateiübertragung |
| `src/options.rs` | `UserDefaultConfig::get` und `keys` in `libs/hbb_common/src/config.rs`, `flutter/lib/consts.dart` | Namen, Vorgaben und Grenzen der Sitzungseinstellungen |
| `src/id.rs` | `is_valid_custom_id` in `libs/hbb_common/src/lib.rs`, Text `id_change_tip` in `src/lang/de.rs` | Regeln für gültige IDs |
| `src/session.rs` | `src/lang/de.rs` | Fehler- und Zustandstexte |

**Eigenes, ohne Vorlage:** `src/proto.rs` (kleiner Protobuf-Leser und -Schreiber statt
generiertem Code), `src/vpx.rs` (Anbindung an libvpx), `src/peers.rs` (Adressbuch),
`src/main.rs` (Testfenster) sowie `build.rs`.

## Was anders ist als in RustDesk

- Eigener Code in Rust statt der RustDesk-Crates; die `.proto`-Dateien werden nicht
  eingebunden, die benötigten Nachrichten sind von Hand in `src/proto.rs`,
  `src/messages.rs` und `src/remote.rs` geschrieben.
- Nur die steuernde Seite (Client); kein Server, keine Bildschirmaufnahme, kein Audio.
- Bild nur VP8/VP9 über libvpx.
- Einzelheiten und Fundstellen je Regel stehen in [MECHANICS.md](MECHANICS.md).

## Verwandt

Fürs iPhone und iPad nutzt Remotes! Commander nicht rd_core, sondern die echte
`librustdesk` aus demselben Tag 1.5.3 mit eigenen Ergänzungen – siehe
`ios/rustdesk-unterbau/LIESMICH.md`.

Bei einem Update auf einen neueren RustDesk-Stand Tag und Commits oben nachziehen und die
Fundstellen in MECHANICS.md prüfen.
