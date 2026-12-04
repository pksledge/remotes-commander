#!/bin/bash
# Läuft IM Bau-Container (make-linux-deb.sh startet ihn): baut Remotes! Commander für
# Linux und schnürt daraus ein .deb nach /aus. Der Quellstand liegt unter /src.
set -euo pipefail
cd /src
export CARGO_TARGET_DIR=/target

cargo build --release
EXE=/target/release/remotes_commander
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH=$(dpkg --print-architecture)
NAME=remotes-commander
WURZEL=$(mktemp -d)/${NAME}_${VERSION}_${ARCH}

mkdir -p "$WURZEL/DEBIAN" "$WURZEL/usr/bin" "$WURZEL/usr/share/applications" \
         "$WURZEL/usr/share/icons/hicolor/512x512/apps" "$WURZEL/usr/share/doc/$NAME"
install -m 755 "$EXE" "$WURZEL/usr/bin/$NAME"
strip "$WURZEL/usr/bin/$NAME" || true
# Das Symbol zeichnet das Programm selbst (wie beim Mac-Paket).
"$EXE" --write-icon /tmp/icon-1024.png
cp /tmp/icon-1024.png "$WURZEL/usr/share/icons/hicolor/512x512/apps/$NAME.png"
tr -d '\r' < linux/remotes-commander.desktop > "$WURZEL/usr/share/applications/$NAME.desktop"
# LIESMICH: der allgemeine Teil aus README.txt, Daten und Entfernen für Linux.
# PowerShell-Remoting ist unter Linux nicht eingebaut: es braucht PowerShell (pwsh).
tr -d "\r" < README.txt | perl -CSD -Mutf8 -0pe '
  s/, SSH, SFTP, PowerShell,\n  Weboberflächen\. Remotedesktop nutzt den Baustein von Windows\./,\n  Remotedesktop, Weboberflächen. SSH und SFTP nutzen den OpenSSH-Client des\n  Systems, PowerShell-Remoting braucht PowerShell (pwsh)./ or die "LIESMICH: Abschnitt EINGEBAUT nicht gefunden\n";
  s/\nDATEN\n.*\z/\n/s or die "LIESMICH: Abschnitt DATEN nicht gefunden\n";
' > "$WURZEL/usr/share/doc/$NAME/LIESMICH.txt"
tr -d "\r" < linux/LIESMICH-daten.txt >> "$WURZEL/usr/share/doc/$NAME/LIESMICH.txt"
# Lizenz (AGPL-3.0), Quelltext dieser Fassung (AGPL §6) und Fremdlizenzen.
install -m 644 LICENSE "$WURZEL/usr/share/doc/$NAME/LICENSE"
install -m 644 THIRD-PARTY-NOTICES.txt "$WURZEL/usr/share/doc/$NAME/THIRD-PARTY-NOTICES.txt"
sed "s/@FASSUNG@/$VERSION/g" QUELLTEXT.txt > "$WURZEL/usr/share/doc/$NAME/QUELLTEXT.txt"

# Was winit, OpenGL und die Zwischenablage zur Laufzeit nachladen; libvpx ist eingebaut.
cat > "$WURZEL/DEBIAN/control" <<EOF
Package: $NAME
Version: $VERSION
Section: net
Priority: optional
Architecture: $ARCH
Maintainer: Remotes Commander
Depends: libc6 (>= 2.35), libasound2, libgl1, libegl1, libx11-6, libxcursor1, libxrandr2, libxi6, libxkbcommon0, libxkbcommon-x11-0, xdg-utils, ca-certificates
Recommends: openssh-client
Description: Remotes! Commander – Fernzugriff in einem Fenster
 SSH, SFTP, Remotedesktop, VNC, RustDesk und Weboberflächen der eigenen Rechner,
 mit Abgleich über den eigenen Sync-Server. Ohne Kennwortspeicher (Secret Service)
 schützt ein Master-Kennwort die Daten.
EOF

mkdir -p /aus
dpkg-deb --build --root-owner-group "$WURZEL" "/aus/${NAME}_${VERSION}_${ARCH}.deb" >/dev/null
cp "$EXE" /aus/remotes_commander
echo "Fertig: /aus/${NAME}_${VERSION}_${ARCH}.deb"
ls -la /aus
