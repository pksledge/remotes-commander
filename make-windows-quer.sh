#!/bin/bash
# Baut die Windows-Fassung von Remotes! Commander (Programm und Setup) ohne Windows-
# Rechner: in einem Linux-Container mit MinGW (Ziel x86_64-pc-windows-gnu). Braucht nur
# Docker – auf einem Mac (Apple-Chip, läuft dann als amd64) oder einem Linux-Rechner.
#
#   bash make-windows-quer.sh
#
# Ergebnis: dist/windows/Remotes-Commander-Setup.exe, das Programm allein, daneben
# WebView2Loader.dll (die MinGW-Fassung lädt WebView2s Lader als eigene Datei; das Setup
# legt sie mit ab – wer das Programm allein nimmt, braucht sie im selben Ordner) und LIESMICH.
# Der gewohnte Weg unter Windows (make-installer.cmd, MSVC) bleibt daneben bestehen.
# Bauordner und Cargo-Zwischenstand in den Docker-Volumes rc-win-target, rc-win-cargo.
set -euo pipefail
HIER="$(cd "$(dirname "$0")" && pwd)"
BILD=rc-windows-bau
PLATTFORM=--platform=linux/amd64
# RC_BAU_CACHE: eigenes Cache-Volume für /target (der öffentliche Bau nimmt ein anderes,
# sonst hält Cargo Übersetztes aus dem anderen Quellstand für aktuell).

docker build -q $PLATTFORM -t "$BILD" -f "$HIER/windows-quer/Dockerfile.bau" "$HIER/windows-quer" >/dev/null
mkdir -p "$HIER/dist/windows"
docker run --rm $PLATTFORM \
  -v "$HIER:/quelle:ro" \
  -v "$HIER/dist/windows:/aus" \
  -v "${RC_BAU_CACHE:-rc-win-target}:/target" \
  -v rc-win-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target \
  -e RD_VPX_DIR=/opt/vpx-mingw/lib \
  "$BILD" bash -euo pipefail -c '
    # Eine Arbeitskopie: das Setup bindet ../target/release/remotes_commander.exe ein.
    rm -rf /bau && mkdir /bau && cp -a /quelle/. /bau/ && rm -rf /bau/target /bau/dist
    cd /bau
    cargo build --release --target x86_64-pc-windows-gnu
    mkdir -p target/release
    cp /target/x86_64-pc-windows-gnu/release/remotes_commander.exe target/release/
    LADER="$(find /target/x86_64-pc-windows-gnu/release/build -path "*webview2-com-sys*" -path "*/out/x64/WebView2Loader.dll" -printf "%T@ %p\n" | sort -n | tail -1 | cut -d" " -f2-)"
    [ -f "$LADER" ] || { echo "WebView2Loader.dll nicht gefunden"; exit 1; }
    cp "$LADER" target/release/WebView2Loader.dll
    cargo build --release --target x86_64-pc-windows-gnu --manifest-path installer/Cargo.toml --target-dir /target/setup
    cp /target/x86_64-pc-windows-gnu/release/remotes_commander.exe /aus/Remotes-Commander.exe
    cp /target/setup/x86_64-pc-windows-gnu/release/Remotes-Commander-Setup.exe /aus/
    cp target/release/WebView2Loader.dll /aus/
    tr -d "\r" < README.txt | sed "s/$/\r/" > /aus/LIESMICH.txt
    ls -la /aus
  '
