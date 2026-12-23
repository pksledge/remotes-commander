#!/usr/bin/env python3
"""Schreibt THIRD-PARTY-NOTICES.txt: alle fremden Bestandteile, die in die Pakete von
Remotes! Commander eingehen, mit Lizenz und Lizenztext.

    python3 werkzeuge/fremdlizenzen.py            # Datei neu schreiben
    python3 werkzeuge/fremdlizenzen.py --pruefen  # nur prüfen, ob sie aktuell ist

Rust-Crates kommen aus `cargo metadata` (nur normale Abhängigkeiten, je Zielplattform der
Pakete), dazu die Teile ohne Crate: libvpx und WebView2Loader.dll. Die Lizenztexte stammen
aus den Dateien der Crates im Cargo-Speicher; gleiche Texte stehen nur einmal da.
"""
import json
import os
import re
import subprocess
import sys

WURZEL = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
ZIEL = os.path.join(WURZEL, "THIRD-PARTY-NOTICES.txt")

# Programm → (Cargo.toml, Zielplattformen mit Kurzname)
PROGRAMME = [
    ("Remotes! Commander", "Cargo.toml", [
        ("x86_64-pc-windows-gnu", "Windows"),
        ("aarch64-apple-darwin", "macOS"),
        ("x86_64-apple-darwin", "macOS"),
        ("x86_64-unknown-linux-gnu", "Linux"),
    ]),
    ("Windows-Setup", "installer/Cargo.toml", [("x86_64-pc-windows-gnu", "Windows")]),
    ("Sync-Server", "server/Cargo.toml", [("x86_64-unknown-linux-gnu", "Linux")]),
]
# Eigene Pakete (dieses Repo) – keine Fremdbestandteile.
EIGENE = {"remotes_commander", "ssh_commander_setup", "sshc-sync-server", "rd_core", "rdp_core"}
LIZENZDATEI = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE|OFL|UFL|PATENTS)", re.I)


def metadaten(manifest, ziel):
    aus = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked",
         "--manifest-path", os.path.join(WURZEL, manifest), "--filter-platform", ziel],
        check=True, capture_output=True, text=True).stdout
    return json.loads(aus)


def erreichbar(meta):
    """Pakete, die über normale Abhängigkeiten von der Wurzel aus erreichbar sind."""
    knoten = {n["id"]: n for n in meta["resolve"]["nodes"]}
    gesehen, offen = set(), [meta["resolve"]["root"]]
    while offen:
        i = offen.pop()
        if i in gesehen:
            continue
        gesehen.add(i)
        for d in knoten[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                offen.append(d["pkg"])
    return gesehen


def lizenzdateien(paket):
    """Lizenzdateien im Ordner der Crate und eine Ebene darunter (etwa LICENSES/)."""
    ordner = os.path.dirname(paket["manifest_path"])
    funde = []
    for name in sorted(os.listdir(ordner)):
        pfad = os.path.join(ordner, name)
        if os.path.isfile(pfad) and LIZENZDATEI.match(name):
            funde.append((name, pfad))
        elif os.path.isdir(pfad) and name.upper() in ("LICENSES", "LICENSE"):
            for n in sorted(os.listdir(pfad)):
                p = os.path.join(pfad, n)
                if os.path.isfile(p):
                    funde.append((f"{name}/{n}", p))
        elif os.path.isdir(pfad) and name.lower() == "fonts":
            # Mitgelieferte Schriften: ihre Lizenzen liegen als .txt daneben (egui).
            for n in sorted(os.listdir(pfad)):
                p = os.path.join(pfad, n)
                if os.path.isfile(p) and n.lower().endswith(".txt"):
                    funde.append((f"{name}/{n}", p))
    if paket.get("license_file"):
        p = os.path.join(ordner, paket["license_file"])
        if os.path.isfile(p) and all(p != f for _, f in funde):
            funde.append((paket["license_file"], p))
    return funde


def text(pfad):
    with open(pfad, encoding="utf-8", errors="replace") as f:
        t = f.read().replace("\r\n", "\n").strip("\n")
    return "\n".join(z.rstrip() for z in t.split("\n"))


def sammeln():
    pakete = {}  # (name, version) → {paket, wo: set}
    for programm, manifest, ziele in PROGRAMME:
        for ziel, kurz in ziele:
            meta = metadaten(manifest, ziel)
            nach_id = {p["id"]: p for p in meta["packages"]}
            for i in erreichbar(meta):
                p = nach_id[i]
                if p["name"] in EIGENE:
                    continue
                e = pakete.setdefault((p["name"], p["version"]), {"paket": p, "wo": set()})
                e["wo"].add(f"{programm} ({kurz})" if programm != "Remotes! Commander" else kurz)
    return pakete


def libvpx_teil():
    ordner = os.path.join(WURZEL, "vendor", "rd_core", "third_party", "libvpx")
    teile = ["libvpx – VP8/VP9-Decoder (WebM Project), BSD-3-Clause, mit Patentlizenz",
             "  https://chromium.googlesource.com/webm/libvpx",
             "  Statisch eingebunden: Windows 1.15.2 (mit MinGW gebaut), macOS 1.16.0 (vcpkg),",
             "  Linux 1.11.0 (Ubuntu 22.04, libvpx-dev).", "",
             "----- LICENSE -----", text(os.path.join(ordner, "LICENSE"))]
    patents = os.path.join(ordner, "PATENTS")
    if os.path.exists(patents):
        teile += ["", "----- PATENTS -----", text(patents)]
    return "\n".join(teile)


def schrift_teil():
    return "\n".join([
        "Space Grotesk – Schrift der Oberfläche, SIL Open Font License 1.1",
        "  https://github.com/floriankarsten/space-grotesk",
        "  Schnitte 400 und 600, in das Programm eingebettet.", "",
        "----- OFL -----", text(os.path.join(WURZEL, "assets", "schrift", "OFL-SpaceGrotesk.txt"))])


WEBVIEW2 = """WebView2Loader.dll – Microsoft Edge WebView2 Loader 1.0.3800.47 (nur Windows)
  Liegt neben dem Programm. Herkunft: die Rust-Crate webview2-com-sys 0.39.1 (MIT), die
  sie unverändert aus Microsofts NuGet-Paket Microsoft.Web.WebView2 1.0.3800.47 mitbringt.
  https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47
  Weitergabe nach den Bedingungen dieses Pakets:

Copyright (C) Microsoft Corporation. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * The name of Microsoft Corporation, or the names of its contributors
may not be used to endorse or promote products derived from this
software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE."""


ZLIB = """This software is provided 'as-is', without any express or implied
warranty. In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution."""


def standardtexte(alle):
    """Die üblichen Lizenztexte ohne Urheberzeile, aus den Dateien der Crates gewählt
    (jeweils die häufigste Fassung) – für Crates, die keinen eigenen Text mitbringen."""
    def haeufigster(anfang):
        kandidaten = [t for t in alle if t.lstrip().startswith(anfang)]
        return max(set(kandidaten), key=kandidaten.count) if kandidaten else None
    return [
        ("MIT", haeufigster("Permission is hereby granted, free of charge")),
        ("Apache-2.0", haeufigster("Apache License")),
        ("BSL-1.0", haeufigster("Boost Software License - Version 1.0")),
        ("Zlib", ZLIB),
    ]


def erzeugen():
    pakete = sammeln()
    texte = {}       # Lizenztext → Nummer
    reihenfolge = []
    alle_texte = []  # jede gefundene Datei einzeln, für die Wahl der Standardtexte
    zeilen = []
    ohne = []
    for (name, version) in sorted(pakete, key=lambda k: (k[0].lower(), k[1])):
        e = pakete[(name, version)]
        p = e["paket"]
        lizenz = p.get("license") or "siehe Lizenzdatei"
        quelle = p.get("repository") or p.get("homepage") or f"https://crates.io/crates/{name}"
        nummern = []
        for _, pfad in lizenzdateien(p):
            t = text(pfad)
            if not t:
                continue
            alle_texte.append(t)
            if t not in texte:
                texte[t] = len(texte) + 1
                reihenfolge.append(t)
            nummern.append(texte[t])
        wo = ", ".join(sorted(e["wo"]))
        zeile = f"{name} {version}\n  Lizenz: {lizenz}\n  Quelle: {quelle}\n  In: {wo}"
        if nummern:
            zeile += "\n  Text: " + ", ".join(f"[{n}]" for n in sorted(set(nummern)))
        else:
            ohne.append(name)
            autoren = "; ".join(a.split(" <")[0] for a in p.get("authors") or []) or "die Autoren der Crate"
            zeile += f"\n  Text: Standardtext der genannten Lizenz (Teil D), Copyright (c) {autoren}"
        zeilen.append(zeile)

    kopf = """THIRD-PARTY NOTICES – Remotes! Commander

Remotes! Commander selbst steht unter der GNU Affero General Public License 3.0
(Datei LICENSE). Diese Datei nennt die fremden Bestandteile, die in den Paketen
(Windows, macOS, Linux, Sync-Server) enthalten sind, mit ihren Lizenzen.
Erzeugt von werkzeuge/fremdlizenzen.py aus Cargo.lock – nicht von Hand ändern.

This file lists the third-party components shipped with Remotes! Commander and their
licenses. Remotes! Commander itself is licensed under the GNU AGPL 3.0 (see LICENSE).
"""
    teile = [kopf, "=" * 78, "A. Bestandteile ohne Rust-Crate", "=" * 78, "",
             libvpx_teil(), "", "-" * 78, "", schrift_teil(), "", "-" * 78, "", WEBVIEW2, "",
             "=" * 78, f"B. Rust-Crates ({len(zeilen)})", "=" * 78, "",
             "\n\n".join(zeilen), "",
             "=" * 78, "C. Lizenztexte der Crates", "=" * 78]
    for n, t in enumerate(reihenfolge, 1):
        teile += ["", f"----- [{n}] " + "-" * (70 - len(str(n))), "", t]
    teile += ["", "=" * 78, "D. Standardtexte für Crates ohne eigene Lizenzdatei", "=" * 78]
    for spdx, t in standardtexte(alle_texte):
        if not t:
            raise SystemExit(f"Kein Standardtext für {spdx} gefunden")
        teile += ["", f"----- {spdx} " + "-" * (71 - len(spdx)), "", t]
    return "\n".join(teile) + "\n", ohne


def main():
    inhalt, ohne = erzeugen()
    if "--pruefen" in sys.argv:
        alt = open(ZIEL, encoding="utf-8").read() if os.path.exists(ZIEL) else ""
        if alt != inhalt:
            print("THIRD-PARTY-NOTICES.txt ist nicht aktuell: python3 werkzeuge/fremdlizenzen.py",
                  file=sys.stderr)
            sys.exit(1)
        print("THIRD-PARTY-NOTICES.txt ist aktuell.")
        return
    with open(ZIEL, "w", encoding="utf-8") as f:
        f.write(inhalt)
    print(f"Geschrieben: {ZIEL} ({len(inhalt) // 1024} KB)")
    if ohne:
        print(f"Ohne eigene Lizenzdatei ({len(ohne)}): {', '.join(sorted(set(ohne)))}")


if __name__ == "__main__":
    main()
