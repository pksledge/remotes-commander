# RustDesks eigene Bibliothek als Unterbau der iOS-App

Seit dem 19.11.2026 (ab TestFlight-Build 16) kommt der RustDesk-Teil der iPhone-/iPad-App
nicht mehr aus dem eigenen kleinen Kern (`vendor/rd_core`), sondern aus RustDesks eigenem
Rust-Teil (`librustdesk`): Verbinden (direkt, wo es geht, sonst Relay), Anmelden, 2FA,
vertraute Geräte, Dekodierung. Warum, steht im Vault: „Remotes Commander – RustDesk-
Originalbibliothek statt eigenem Kern“.

Die App merkt davon nichts: Sie ruft dieselben `rdk_*`-Funktionen
(`ios/rdkern/include/rdkern.h`). Windows und Mac nutzen weiter den eigenen Kern.

## Was hier liegt

| Datei | Zweck |
|---|---|
| `bauen.sh` | Holt RustDesk in der Fassung `RD_TAG`, setzt unsere Teile ein, baut für Gerät und Simulator und legt `ios/vendor/RDKern/RDKern.xcframework` ab. `ausliefern.sh` ruft es vor jedem iOS-Bau. |
| `rc.rs` | Der Adapter. Kommt als `src/rc.rs` in RustDesks Quelltext, implementiert dessen Oberflächen-Schnittstelle `InvokeUiSession` und stellt darüber die `rdk_*`-Aufrufe bereit. |
| `bridge_generated.rs` | Platzhalter für die Datei, die sonst Flutters Brückengenerator erzeugt. Damit braucht der Bau kein Flutter. |

Der Remotedesktop-Teil (`ios/rdkern/src/rdp.rs` mit `vendor/rdp_core`) wird in dieselbe
Bibliothek gebaut: Eine App kann nur eine Rust-Laufzeit binden.

## Was `bauen.sh` an RustDesks Quelltext ändert

Jeder Lauf beginnt beim unveränderten Stand (`git checkout`) und setzt dann ein:

1. `src/rc.rs`, `src/rc_rdp.rs`, `src/bridge_generated.rs` (neu).
2. `src/lib.rs`: drei Zeilen – das Modul `rc` anmelden. Nötig, weil die
   Sitzungs-Schnittstelle nur innerhalb des Pakets sichtbar ist.
3. `Cargo.toml`: `rdp_core` als Abhängigkeit, und `libsodium-sys` auf eine Kopie
   umgelenkt, die den Simulator auf Apple-Chips kennt (sechs Zeilen in deren `build.rs`).

Findet das Skript eine dieser Stellen nicht mehr, bricht es mit einer Meldung ab,
statt still etwas Falsches zu bauen.

## Auf eine neue RustDesk-Fassung gehen

```sh
RD_TAG=1.6.0 ios/rustdesk-unterbau/bauen.sh
```

Dann die Vorgabe in `bauen.sh` hochsetzen. Was dabei brechen kann:

- **`InvokeUiSession` hat neue Methoden.** Der Compiler nennt sie; `rc.rs` bekommt je
  eine (meist leere) Methode. Die Schnittstelle hat rund 50 und wächst.
- **Eine der drei Einsetzstellen hat sich verschoben** – die Meldung des Skripts sagt,
  welche.
- **Eine Abhängigkeit kennt den Simulator nicht.** Fürs Gerät baut RustDesk von selbst;
  den Simulator sieht es nicht vor (siehe unten).

## Der Simulator

RustDesk baut nie für den Simulator. Was dafür nötig ist, macht `bauen.sh`:

1. `libsodium-sys` um das Ziel `aarch64-apple-ios-sim` ergänzt.
2. Die Abhängigkeiten ein zweites Mal (`arm64-ios-simulator`), unter dem Namen abgelegt,
   unter dem RustDesks Bauskript sie sucht (`arm64-ios`).
3. `libvpx.a` daraus umgestempelt – vcpkg baut sie auch für den Simulator als
   Geräte-Code, und Xcode verweigert eine Bibliothek mit gemischten Plattformen
   („binaries with multiple platforms“).
4. `BINDGEN_EXTRA_CLANG_ARGS` mit dem Ziel in clangs Schreibweise (für `coreaudio-sys`
   und `kcp-sys`).
5. Ohne Hardware-Dekodierung (`hwcodec`): deren Bauskript scheitert am Simulator-Ziel.
   Am Gerät ist sie dabei.

## Voraussetzungen auf dem Mac

Xcode, Rust mit `aarch64-apple-ios` und `aarch64-apple-ios-sim`, Homebrew mit
`pkgconf nasm yasm`, vcpkg unter `~/RemotesCommander-build/vcpkg`. RustDesk liegt danach
unter `~/RemotesCommander-build/rustdesk-<Fassung>` (rund 3 GB mit Bauordner).

## Zu wissen

- **Reihenfolge beim Start:** RustDesks Start fragt sofort das Netz über den
  Rendezvous-Server ab. `rc.rs` setzt deshalb erst den Server der App und startet dann –
  sonst ginge diese Anfrage an RustDesks öffentliche Server.
- RustDesk legt eigene Dateien an (`RustDesk.toml`, `RustDesk2.toml` und je Gegenstelle
  eine), unter `Library/Application Support/RustDeskKern` der App. Dort liegt auch, was
  eine vertrauende Gegenstelle ausgehändigt hat. Die Servereinstellung gilt für den
  ganzen Prozess.
- Meldungen kommen von RustDesk englisch; `rc.rs` übersetzt, was RustDesks eigene
  Sprachtabelle kennt.
- In der Bibliothek steckt mehr, als die App nutzt (Update-Prüfung gegen
  `api.rustdesk.com`, Kontoanbindung, Dateiübertragung, Terminal). Nichts davon läuft
  von selbst an.
- Das Testmuster (`--vorschau-muster`) gibt es nur mit dem eigenen Kern.
- Zurück auf den eigenen Kern: `RC_KERN=eigen ausliefern.sh …` bzw. `ios/rdkern/bauen.sh`.

## Zahlen vom ersten Aufbau (19.11.2026, MacBook mit Apple M5, RustDesk 1.5.3)

| | eigener Kern (mit RDP) | RustDesk 1.5.3 (ohne RDP) |
|---|---|---|
| statische Bibliothek fürs Gerät | 108,6 MB | 61,5 MB |
| App, Debug-Bau fürs Gerät (Programmteil) | 64,2 MB | 68,6 MB |
| erster Bau | rund 1 Minute | rund 5 Minuten Abhängigkeiten + 6 Minuten |
| Bau nach einer Änderung | Sekunden | etwa 30 Sekunden |
