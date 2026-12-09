#!/bin/sh
# Builds "Remotes! Commander.app" and a disk image on a Mac.
# Needs: Rust (https://rustup.rs) and the Xcode command line tools (xcode-select --install).
# Result: dist/Remotes! Commander.app and dist/Remotes-Commander-macOS.dmg
set -e
cd "$(dirname "$0")"

# One app for both Apple Silicon and Intel Macs.
rustup target add aarch64-apple-darwin x86_64-apple-darwin
# libvpx for the built-in RustDesk client's picture (vcpkg, as RustDesk builds it).
VPX="${RD_VPX_ROOT:-$HOME/RemotesCommander-build/vcpkg/installed}"
# Without it the RustDesk tab would have no picture – so it stops here (2.2.8 went out
# like that). RD_OHNE_VPX=1 builds anyway, for a quick test.
for a in arm64-osx x64-osx; do
  if [ ! -f "$VPX/$a/lib/libvpx.a" ] && [ "${RD_OHNE_VPX:-}" != 1 ]; then
    echo "FEHLER: libvpx fehlt unter $VPX/$a – RustDesk hätte kein Bild. vcpkg einrichten (ios/rustdesk-unterbau/bauen.sh) oder RD_VPX_ROOT setzen."
    exit 1
  fi
done
RD_VPX_DIR="$VPX/arm64-osx/lib" cargo build --release --target aarch64-apple-darwin
RD_VPX_DIR="$VPX/x64-osx/lib" cargo build --release --target x86_64-apple-darwin

APP="dist/Remotes! Commander.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create \
  target/aarch64-apple-darwin/release/remotes_commander \
  target/x86_64-apple-darwin/release/remotes_commander \
  -output "$APP/Contents/MacOS/Remotes! Commander"

# Icon, drawn by the app itself.
ICONSET="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$ICONSET"
"$APP/Contents/MacOS/Remotes! Commander" --write-icon "$ICONSET/icon_512x512@2x.png"
for s in 16 32 128 256 512; do
  sips -z $s $s "$ICONSET/icon_512x512@2x.png" --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d "$ICONSET/icon_512x512@2x.png" --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Remotes! Commander</string>
  <key>CFBundleDisplayName</key><string>Remotes! Commander</string>
  <key>CFBundleIdentifier</key><string>com.example.sshcommander</string>
  <key>CFBundleExecutable</key><string>Remotes! Commander</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSAppleEventsUsageDescription</key><string>Öffnet Verbindungen auf Wunsch in einem eigenen Terminal-Fenster.</string>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsArbitraryLoadsInWebContent</key><true/></dict>
  <key>NSLocalNetworkUsageDescription</key><string>Verbindet sich mit Ihren Rechnern im Heimnetz (SSH, Remotedesktop, VNC, Weboberflächen) und mit dem Sync-Server.</string>
</dict>
</plist>
PLIST

# Licence (AGPL-3.0), where to get this version's source (AGPL §6) and the third-party
# licences: inside the app (before signing) and next to it in the disk image.
DOCS=$(mktemp -d)
cp LICENSE "$DOCS/LICENSE.txt"
cp THIRD-PARTY-NOTICES.txt "$DOCS/THIRD-PARTY-NOTICES.txt"
sed "s/@FASSUNG@/$VERSION/g" QUELLTEXT.txt > "$DOCS/QUELLTEXT.txt"
# LIESMICH: the general part of README.txt, then installing, data and removal on the Mac.
# PowerShell remoting is not built in here: it needs PowerShell (pwsh).
tr -d '\r' < README.txt | perl -CSD -Mutf8 -0pe '
  s/, SSH, SFTP, PowerShell,\n  Weboberflächen\. Remotedesktop nutzt den Baustein von Windows\./,\n  Remotedesktop, Weboberflächen. SSH und SFTP nutzen den OpenSSH-Client des\n  Systems, PowerShell-Remoting braucht PowerShell (pwsh)./ or die "LIESMICH: Abschnitt EINGEBAUT nicht gefunden\n";
  s/\nDATEN\n.*\z/\n/s or die "LIESMICH: Abschnitt DATEN nicht gefunden\n";
' > "$DOCS/LIESMICH.txt"
tr -d '\r' < macos/LIESMICH-daten.txt >> "$DOCS/LIESMICH.txt"
cp "$DOCS/LICENSE.txt" "$DOCS/QUELLTEXT.txt" "$DOCS/THIRD-PARTY-NOTICES.txt" "$APP/Contents/Resources/"

# Signing, in this order:
# 1. "Developer ID Application" (or RC_SIGN_ID naming one): with the hardened runtime and a
#    secure timestamp, as Apple's notary service wants it. With RC_NOTAR_PROFIL (a profile
#    stored once with `xcrun notarytool store-credentials <name>`) the disk image is then
#    notarized and the ticket stapled: Gatekeeper opens it without "Dennoch öffnen".
# 2. This Mac's "Apple Development" certificate: the app keeps the same identity from one
#    version to the next, and macOS remembers what it was allowed – the keychain, the
#    local network. Gatekeeper still stops it on another Mac (not notarized).
# 3. "Ad hoc" (RC_SIGN_ID=-, or no certificate): every build counts as a new program.
if [ -z "${RC_SIGN_ID:-}" ]; then
  SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Developer ID Application[^"]*\)".*/\1/p' | head -1)
  [ -n "$SIGN_ID" ] || SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | sed -n 's/.*"\(Apple Development[^"]*\)".*/\1/p' | head -1)
else
  SIGN_ID="$RC_SIGN_ID"
fi
DEVID=
case "$SIGN_ID" in "Developer ID Application"*) DEVID=1 ;; esac
if [ -n "$DEVID" ]; then
  # The app has no helpers or libraries of its own (one executable), so one signature
  # covers it; should some come in, they are to be signed first, inside out.
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP"
  codesign --verify --strict --deep "$APP"
  echo "Signiert mit: $SIGN_ID (Hardened Runtime)"
elif [ -n "$SIGN_ID" ] && [ "$SIGN_ID" != - ] && codesign --force --deep --sign "$SIGN_ID" "$APP" 2>/dev/null; then
  echo "Signiert mit: $SIGN_ID – nicht notarisiert, auf anderen Macs: „Dennoch öffnen“"
else
  codesign --force --deep --sign - "$APP"
  echo "Signiert mit: - (ad hoc) – nicht notarisiert, macOS fragt nach jedem Update neu"
fi

rm -f dist/Remotes-Commander-macOS.dmg
# Im Abbild neben der App eine Verknüpfung zu „Programme“ zum Hineinziehen.
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Programme"
cp "$DOCS"/*.txt "$STAGE/"
hdiutil create -volname "Remotes! Commander" -srcfolder "$STAGE" -ov -format UDZO dist/Remotes-Commander-macOS.dmg >/dev/null
rm -rf "$STAGE" "$DOCS"
if [ -n "$DEVID" ]; then
  codesign --force --timestamp --sign "$SIGN_ID" dist/Remotes-Commander-macOS.dmg
  if [ -n "${RC_NOTAR_PROFIL:-}" ]; then
    # Takes a few minutes; stops the build if Apple refuses (the log names the reason:
    # xcrun notarytool log <id> --keychain-profile "$RC_NOTAR_PROFIL").
    xcrun notarytool submit dist/Remotes-Commander-macOS.dmg --keychain-profile "$RC_NOTAR_PROFIL" --wait \
      | tee /dev/stderr | grep -q "status: Accepted" || { echo "FEHLER: Notarisierung abgelehnt"; exit 1; }
    xcrun stapler staple dist/Remotes-Commander-macOS.dmg
    spctl -a -t open --context context:primary-signature -vv dist/Remotes-Commander-macOS.dmg
    echo "Notarisiert und geheftet: Gatekeeper öffnet das Abbild ohne Rückfrage."
  else
    echo "Hinweis: Developer ID, aber RC_NOTAR_PROFIL fehlt – nicht notarisiert."
  fi
fi
echo "Fertig: $APP und dist/Remotes-Commander-macOS.dmg"
