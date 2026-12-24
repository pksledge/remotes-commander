#!/bin/bash
# Schreibt „ios/Remotes Commander.xcodeproj“: die App aus „Remotes Commander.swiftpm“ und
# dazu das Widget (ios/Widget). Ein Swift-Paket allein kann kein Widget enthalten; ohne
# Widget lässt sich das Paket weiter direkt in Xcode öffnen.
#
# Fassung, Baunummer, Kennung und Team kommen aus Package.swift, die Texte der
# Berechtigungsfragen aus de.lproj/InfoPlist.strings – nichts davon steht zweimal. Das Projekt
# ist ein Bauergebnis (nicht in Git); vor jedem Bau neu schreiben, das dauert eine Sekunde.
# Braucht xcodegen (brew install xcodegen).
set -euo pipefail
cd "$(dirname "$0")"
PKG="Remotes Commander.swiftpm"
lies() { grep -m1 "$1:" "$PKG/Package.swift" | sed -E 's/.*"([^"]*)".*/\1/'; }
frage() { grep -m1 "^\"$1\"" "$PKG/de.lproj/InfoPlist.strings" | sed -E 's/^"[^"]*" = "(.*)";.*$/\1/'; }
export RC_VERSION="$(lies displayVersion)" RC_BUILD="$(lies bundleVersion)" RC_ID="$(lies bundleIdentifier)" RC_TEAM="$(lies teamIdentifier)"
export RC_NETZ="$(frage NSLocalNetworkUsageDescription)" RC_FACEID="$(frage NSFaceIDUsageDescription)" RC_ORT="$(frage NSLocationWhenInUseUsageDescription)"
for w in RC_VERSION RC_BUILD RC_ID RC_NETZ RC_FACEID RC_ORT; do
  [ -n "${!w}" ] || { echo "$w ist leer – Package.swift oder InfoPlist.strings geändert?" >&2; exit 1; }
done
command -v xcodegen >/dev/null || { echo "xcodegen fehlt: brew install xcodegen" >&2; exit 1; }
xcodegen generate --quiet --spec projekt.yml
# Dieselben Paketstände wie im Swift-Paket.
mkdir -p "Remotes Commander.xcodeproj/project.xcworkspace/xcshareddata/swiftpm"
[ -f "$PKG/Package.resolved" ] && cp "$PKG/Package.resolved" "Remotes Commander.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved"
echo "Projekt geschrieben: $RC_VERSION ($RC_BUILD)"
