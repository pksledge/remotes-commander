#!/bin/bash
# bauen.sh – baut den RustDesk- und den Remotedesktop-Kern für iPhone/iPad und den Simulator und legt ihn als
# ios/vendor/RDKern/RDKern.xcframework ab. Die App (ios/Remotes Commander.swiftpm)
# bindet ihn über das Paket ios/vendor/RDKern ein.
#
# Läuft auf dem Mac (Xcode, Rust mit den Zielen aarch64-apple-ios und
# aarch64-apple-ios-sim). Der Bilddecoder libvpx kommt aus vcpkg:
#     ~/RemotesCommander-build/vcpkg/vcpkg install libvpx:arm64-ios
# (vcpkg bricht dabei am Ende ab, wenn pkg-config fehlt; die Bibliothek liegt dann
# trotzdem unter packages/libvpx_arm64-ios/lib – das genügt.)
#
# Für den Simulator gibt es libvpx nicht fertig: Die Objektdateien der Geräte-Fassung
# sind derselbe arm64-Code, nur als „für iOS“ gestempelt. Sie werden hier für den
# Simulator umgestempelt (sim-stempel.py). Ohne libvpx baut der Kern ohne Bild.
set -euo pipefail
HIER="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
VCPKG="${RD_VCPKG:-$HOME/RemotesCommander-build/vcpkg}"
AUS="$HIER/../vendor/RDKern/RDKern.xcframework"
T="$HIER/target"
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

GERAET=""
for d in "$VCPKG/installed/arm64-ios/lib" "$VCPKG/packages/libvpx_arm64-ios/lib"; do
  [ -f "$d/libvpx.a" ] && GERAET="$d" && break
done
SIM="$T/vpx-sim"
if [ -n "$GERAET" ]; then
  echo "libvpx (Gerät): $GERAET"
  if [ ! -f "$SIM/libvpx.a" ] || [ "$GERAET/libvpx.a" -nt "$SIM/libvpx.a" ]; then
    rm -rf "$SIM" && mkdir -p "$SIM/o"
    (cd "$SIM/o" && ar -x "$GERAET/libvpx.a")
    DOPPELT=$(ar -t "$GERAET/libvpx.a" | grep '\.o$' | sort | uniq -d | wc -l | tr -d ' ')
    [ "$DOPPELT" = 0 ] || { echo "libvpx enthält $DOPPELT gleichnamige Objektdateien – Umstempeln würde welche verlieren"; exit 1; }
    python3 "$HIER/sim-stempel.py" "$IPHONEOS_DEPLOYMENT_TARGET" "$SIM"/o/*.o
    (cd "$SIM/o" && ar -crs ../libvpx.a ./*.o)
    rm -rf "$SIM/o"
    echo "libvpx (Simulator): umgestempelt nach $SIM"
  fi
else
  echo "WARNUNG: libvpx für iOS fehlt unter $VCPKG – der Kern baut OHNE Bild"
  SIM=""
fi

cd "$HIER"
RD_VPX_DIR="$GERAET" cargo build --release --target aarch64-apple-ios
RD_VPX_DIR="$SIM" cargo build --release --target aarch64-apple-ios-sim

rm -rf "$AUS"
xcodebuild -create-xcframework \
  -library "$T/aarch64-apple-ios/release/librdkern.a" -headers "$HIER/include" \
  -library "$T/aarch64-apple-ios-sim/release/librdkern.a" -headers "$HIER/include" \
  -output "$AUS" >/dev/null
echo "fertig: $AUS ($(du -sh "$AUS" | cut -f1))"
