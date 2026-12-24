#!/bin/bash
# bauen.sh – baut den Unterbau der iOS-App aus RustDesks eigener Bibliothek und legt ihn
# als ios/vendor/RDKern/RDKern.xcframework ab (für Gerät und Simulator).
#
# Darin: RustDesks Verbindungsteil (Anmeldung, 2FA, vertraute Geräte, direkter Weg oder
# Relay, Dekodierung) mit dem Adapter rc.rs davor, und der Remotedesktop-Kern
# (vendor/rdp_core) – beides in EINER Bibliothek, weil eine App nur eine Rust-Laufzeit
# binden kann. Die App sieht dieselben Aufrufe wie beim eigenen Kern
# (ios/rdkern/include/rdkern.h); der baut weiter mit ios/rdkern/bauen.sh.
#
# Läuft auf dem Mac (Xcode, Rust mit aarch64-apple-ios und aarch64-apple-ios-sim,
# Homebrew mit pkgconf, nasm, yasm; vcpkg unter ~/RemotesCommander-build/vcpkg).
# Der erste Lauf holt RustDesk und baut seine Abhängigkeiten: rund 20 Minuten.
# Danach dauert ein Lauf ohne Änderungen etwa eine Minute.
#
#   RD_TAG   RustDesk-Fassung (Vorgabe siehe unten) – für ein Update hochsetzen
#   RD_DIR   wohin RustDesk ausgecheckt wird
set -euo pipefail
HIER="$(cd "$(dirname "$0")" && pwd)"
PROJ="$(cd "$HIER/../.." && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
RD_TAG="${RD_TAG:-1.5.3}"
RD_DIR="${RD_DIR:-$HOME/RemotesCommander-build/rustdesk-$RD_TAG}"
VCPKG="${RD_VCPKG:-$HOME/RemotesCommander-build/vcpkg}"
AUS="$PROJ/ios/vendor/RDKern/RDKern.xcframework"
KOPF="$PROJ/ios/rdkern/include"
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

for w in pkgconf nasm yasm cargo; do
  command -v "$w" >/dev/null || { echo "Es fehlt: $w (brew install pkgconf nasm yasm; Rust über rustup)"; exit 1; }
done
[ -x "$VCPKG/vcpkg" ] || { echo "vcpkg fehlt unter $VCPKG"; exit 1; }

# ── RustDesks Quelltext in der gewünschten Fassung
if [ ! -d "$RD_DIR/.git" ]; then
  echo "Hole RustDesk $RD_TAG …"
  git clone -q --depth 1 --branch "$RD_TAG" --recurse-submodules --shallow-submodules \
    https://github.com/rustdesk/rustdesk "$RD_DIR"
fi
cd "$RD_DIR"
# Immer vom unveränderten Stand aus, damit ein zweiter Lauf dasselbe ergibt.
git checkout -q -- src/lib.rs Cargo.toml Cargo.lock

# ── Unsere Teile hinein
tr -d '\r' < "$HIER/rc.rs" > src/rc.rs
tr -d '\r' < "$HIER/bridge_generated.rs" > src/bridge_generated.rs
tr -d '\r' < "$PROJ/ios/rdkern/src/rdp.rs" > src/rc_rdp.rs
tr -d '\r' < "$PROJ/ios/rdkern/src/kdf.rs" > src/rc_kdf.rs
# Das Modul anmelden (die Sitzungs-Schnittstelle ist nur innerhalb des Pakets sichtbar).
perl -0pi -e 's/pub mod flutter_ffi;\n/pub mod flutter_ffi;\n\/\/ Remotes! Commander: the session behind a C interface, without the Flutter UI.\n#[cfg(target_os = "ios")]\npub mod rc;\n/' src/lib.rs
grep -q "pub mod rc;" src/lib.rs || { echo "src/lib.rs hat sich geändert – die Stelle für das Modul rc ist nicht mehr da"; exit 1; }
# libsodium-sys 0.2.7 kennt den Simulator auf Apple-Chips nicht: eine Kopie, die ihn kennt.
cargo fetch -q 2>/dev/null || cargo fetch
SODIUM="$(ls -d "$HOME"/.cargo/registry/src/*/libsodium-sys-0.2.7 2>/dev/null | head -1)"
[ -n "$SODIUM" ] || { echo "libsodium-sys 0.2.7 ist nicht (mehr) in RustDesks Abhängigkeiten – bauen.sh anpassen"; exit 1; }
rm -rf patches/libsodium-sys && mkdir -p patches && cp -R "$SODIUM" patches/libsodium-sys
perl -0pi -e 's/            _ => panic!\("Unknown iOS build target: \{\}", target\),/            "aarch64-apple-ios-sim" => {\n                cflags += " -arch arm64";\n                cflags += &format!(" -isysroot {}", sdk_dir_simulator);\n                cflags += " -mios-simulator-version-min=17.0";\n                host_arg = "--host=arm-apple-darwin10".to_string();\n            }\n            _ => panic!("Unknown iOS build target: {}", target),/' patches/libsodium-sys/build.rs
grep -q "aarch64-apple-ios-sim" patches/libsodium-sys/build.rs || { echo "libsodium-sys ließ sich nicht ergänzen"; exit 1; }
perl -0pi -e 's/\[patch.crates-io\]\n/[patch.crates-io]\n# Remotes! Commander: knows the simulator on Apple chips (aarch64-apple-ios-sim).\nlibsodium-sys = { path = "patches\/libsodium-sys" }\n/' Cargo.toml
grep -q "patches/libsodium-sys" Cargo.toml || { echo "Cargo.toml: der Abschnitt [patch.crates-io] ist nicht mehr da"; exit 1; }
# IronRDP mit behaltenen Zeigerformen nach einer Reaktivierung (vendor/ironrdp-session/HERKUNFT.md).
perl -0pi -e "s#\\[patch.crates-io\\]\\n#[patch.crates-io]\\nironrdp-session = { path = \"$PROJ/vendor/ironrdp-session\" }\\n#" Cargo.toml
grep -q "vendor/ironrdp-session" Cargo.toml || { echo "Cargo.toml: ironrdp-session ließ sich nicht eintragen"; exit 1; }
# Der Remotedesktop-Kern und Argon2id (Vaultwarden) als weitere Abhängigkeiten (nur iOS).
printf '\n# Remotes! Commander: Remote Desktop and Argon2id in the same library.\n[target.\x27cfg(target_os = "ios")\x27.dependencies]\nrdp_core = { path = "%s" }\nargon2 = "0.6.0"\n' "$PROJ/vendor/rdp_core" >> Cargo.toml

# Der RDP-Kern braucht (über sspi) tokio ab 1.52, und cargo zieht dabei gleich die
# neuesten mio und libc nach. libc ab 0.2.190 kennt sockaddr_ctl aber nur noch für
# macOS, und RustDesks nix 0.26 braucht es auch für iOS. Deshalb die niedrigsten
# Fassungen, mit denen beide leben. (Bricht das nach einem Update von RustDesk, sagt es
# der Compiler: „cannot find type sockaddr_ctl“.)
cargo update -q -p tokio --precise 1.52.0
MIO="$(awk '/^name = "mio"$/{getline; gsub(/[^0-9.]/,""); print}' Cargo.lock | grep '^1[.]' | head -1)"
cargo update -q -p "mio@$MIO" --precise 1.2.0
# Seit Dezember 2026 verlangen auch neuere socket2 (0.6.7) und getrandom (0.4.4) libc ab
# 0.2.190 (am 17.12.2026 brach daran der TestFlight-Bau). Beide deshalb mit festhalten.
pin() { local v; v="$(awk -v n="$1" '$0=="name = \""n"\""{getline; gsub(/[^0-9.]/,""); print}' Cargo.lock | grep "^$2" | head -1)"
        [ -n "$v" ] && [ "$v" != "$3" ] && cargo update -q -p "$1@$v" --precise "$3"; return 0; }
pin socket2 '0[.]6[.]' 0.6.3
pin getrandom '0[.]4[.]' 0.4.3
cargo update -q -p libc --precise 0.2.183

# ── RustDesks Abhängigkeiten (aom, ffmpeg, libjpeg-turbo, libvpx, libyuv, opus)
# Ohne IPHONEOS_DEPLOYMENT_TARGET: vcpkg baut dabei auch Werkzeuge für den Mac selbst,
# und die Variable machte sie zu iOS-Programmen. Das Mindestziel iOS 17 steht für die
# Bibliotheken in den eigenen Triplets (triplets/).
if [ ! -f vcpkg_installed/arm64-ios/lib/libvpx.a ]; then
  echo "Baue die Abhängigkeiten fürs Gerät (rund 5 Minuten) …"
  env -u IPHONEOS_DEPLOYMENT_TARGET VCPKG_ROOT="$VCPKG" "$VCPKG/vcpkg" install --triplet arm64-ios --overlay-triplets="$HIER/triplets" --x-install-root="$RD_DIR/vcpkg_installed" > /tmp/rdu-vcpkg.log 2>&1 \
    || { tail -20 /tmp/rdu-vcpkg.log; exit 1; }
fi
if [ ! -f vcpkg_installed_sim/arm64-ios-simulator/lib/libvpx.a ]; then
  echo "Baue die Abhängigkeiten für den Simulator …"
  env -u IPHONEOS_DEPLOYMENT_TARGET VCPKG_ROOT="$VCPKG" "$VCPKG/vcpkg" install --triplet arm64-ios-simulator --overlay-triplets="$HIER/triplets" --x-install-root="$RD_DIR/vcpkg_installed_sim" > /tmp/rdu-vcpkg-sim.log 2>&1 \
    || { tail -20 /tmp/rdu-vcpkg-sim.log; exit 1; }
fi
# RustDesks Bauskript sucht unter $VCPKG_ROOT/installed/arm64-ios – auch für den Simulator.
mkdir -p vcpkg-wurzel vcpkg-wurzel-sim/installed
ln -sfn "$RD_DIR/vcpkg_installed" vcpkg-wurzel/installed
ln -sfn "$RD_DIR/vcpkg_installed_sim/arm64-ios-simulator" vcpkg-wurzel-sim/installed/arm64-ios
# vcpkg baut libvpx auch für den Simulator als Geräte-Code; Xcode nimmt eine Bibliothek
# mit gemischten Plattformen nicht. Einmal umstempeln (wie ios/rdkern/bauen.sh).
SIMVPX="$RD_DIR/vcpkg_installed_sim/arm64-ios-simulator/lib/libvpx.a"
if [ ! -f "$SIMVPX.gestempelt" ]; then
  T="$(mktemp -d)"; mkdir "$T/o"
  (cd "$T/o" && ar -x "$SIMVPX")
  DOPPELT=$(ar -t "$SIMVPX" | grep '\.o$' | sort | uniq -d | wc -l | tr -d ' ')
  [ "$DOPPELT" = 0 ] || { echo "libvpx enthält $DOPPELT gleichnamige Objektdateien – Umstempeln würde welche verlieren"; exit 1; }
  python3 "$PROJ/ios/rdkern/sim-stempel.py" "$IPHONEOS_DEPLOYMENT_TARGET" "$T"/o/*.o > /dev/null
  (cd "$T/o" && ar -crs ../libvpx.a ./*.o)
  cp "$T/libvpx.a" "$SIMVPX" && touch "$SIMVPX.gestempelt"
  rm -rf "$T"
  echo "libvpx (Simulator): umgestempelt"
fi

# ── Bauen. `cargo rustc --crate-type staticlib`: RustDesk will sonst auch eine dynamische
# Bibliothek, deren Binden scheitert; gebraucht wird nur die statische.
echo "Baue fürs Gerät …"
VCPKG_ROOT="$RD_DIR/vcpkg-wurzel" cargo rustc --lib --crate-type staticlib \
  --features flutter,hwcodec --release --target aarch64-apple-ios > /tmp/rdu-geraet.log 2>&1 \
  || { grep -E "^error" -A12 /tmp/rdu-geraet.log | head -60; exit 1; }
# Simulator: ohne Hardware-Dekodierung (ihr Bauskript kennt das Ziel nicht), und zwei
# Pakete brauchen das Ziel in clangs Schreibweise.
echo "Baue für den Simulator …"
VCPKG_ROOT="$RD_DIR/vcpkg-wurzel-sim" \
BINDGEN_EXTRA_CLANG_ARGS="--target=arm64-apple-ios$IPHONEOS_DEPLOYMENT_TARGET-simulator -isysroot $(xcrun --sdk iphonesimulator --show-sdk-path)" \
  cargo rustc --lib --crate-type staticlib --features flutter --release --target aarch64-apple-ios-sim > /tmp/rdu-sim.log 2>&1 \
  || { grep -E "^error" -A12 /tmp/rdu-sim.log | head -60; exit 1; }

G="$RD_DIR/target/aarch64-apple-ios/release/liblibrustdesk.a"
S="$RD_DIR/target/aarch64-apple-ios-sim/release/liblibrustdesk.a"
for lib in "$G" "$S"; do
  n=$(nm -gU "$lib" 2>/dev/null | grep -cE " _(rdk_start|rdp_start|rdk_argon2id)$" || true)
  [ "$n" = 3 ] || { echo "In $lib fehlt rdk_start, rdp_start oder rdk_argon2id"; exit 1; }
done
rm -rf "$AUS"
xcodebuild -create-xcframework -library "$G" -headers "$KOPF" -library "$S" -headers "$KOPF" -output "$AUS" > /dev/null
echo "fertig: $AUS – RustDesk $RD_TAG ($(du -sh "$AUS" | cut -f1))"
