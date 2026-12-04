#!/bin/bash
# Baut das Linux-Paket von Remotes! Commander (.deb für Ubuntu 22.04 und neuer, x86_64)
# in einem Ubuntu-22.04-Container. Braucht nur Docker – unter Windows in WSL:
#
#   wsl -d Ubuntu -- bash make-linux-deb.sh      (im Projektordner)
#
# Am Mac (Apple-Chip, Docker Desktop) ebenso: bash make-linux-deb.sh – der Container
# läuft dort als amd64 (Rosetta), das Paket ist dasselbe; der erste Bau dauert länger.
#
# Ergebnis: dist/linux/remotes-commander_<Fassung>_amd64.deb und das Programm allein.
# Bauordner und Cargo-Zwischenstand liegen in Docker-Volumes (rc-linux-target,
# rc-linux-cargo), damit ein zweiter Bau nur übersetzt, was sich geändert hat.
set -euo pipefail
HIER="$(cd "$(dirname "$0")" && pwd)"
BILD=rc-linux-bau
# Immer x86_64, auch auf einem Rechner mit Apple-Chip.
PLATTFORM=--platform=linux/amd64
# RC_BAU_CACHE: eigenes Cache-Volume für /target (der öffentliche Bau nimmt ein anderes,
# sonst hält Cargo Übersetztes aus dem anderen Quellstand für aktuell).

docker build -q $PLATTFORM -t "$BILD" -f "$HIER/linux/Dockerfile.bau" "$HIER/linux" >/dev/null
mkdir -p "$HIER/dist/linux"
docker run --rm $PLATTFORM --network host \
  -v "$HIER:/src" \
  -v "$HIER/dist/linux:/aus" \
  -v "${RC_BAU_CACHE:-rc-linux-target}:/target" \
  -v rc-linux-cargo:/opt/cargo/registry \
  "$BILD" bash -c "tr -d '\r' < /src/linux/paket.sh | bash"
