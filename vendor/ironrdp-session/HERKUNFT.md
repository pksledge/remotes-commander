# ironrdp-session 0.13.0 – mit einer Änderung für Remotes! Commander

Unverändert von crates.io (https://github.com/Devolutions/IronRDP, MIT OR Apache-2.0),
bis auf eine Stelle (21.11.2026):

- `ActiveStage::reactivate` (src/active_stage.rs) behält den Zwischenspeicher der
  Zeigerformen, statt ihn mit dem neuen Fast-Path-Prozessor zu leeren; dafür ist
  `fast_path::Processor::pointer_cache` `pub(crate)`.

Grund: xrdp verweist nach einer Deactivation-Reactivation (andere Desktopgröße, am iPad bei
jedem Verbinden und Drehen) weiter mit der Cache-Nummer auf schon geschickte Zeigerformen.
Mit geleertem Speicher verwarf IronRDP sie („Cached pointer not found“), der Zeiger blieb
z. B. über einem Textfeld ein Pfeil.

Eingebunden über `[patch.crates-io]` in Cargo.toml (Wurzel), vendor/rdp_core/Cargo.toml,
ios/rdkern/Cargo.toml und – durch ios/rustdesk-unterbau/bauen.sh – in RustDesks Cargo.toml.
Bei einem Update von ironrdp-session die Änderung neu setzen oder prüfen, ob IronRDP sie
inzwischen selbst hat.
