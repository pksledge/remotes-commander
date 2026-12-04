# AMSMB2 mit libsmb2 – Herkunft und örtliche Änderungen

Dieser Ordner ist eine Kopie fremder Quellen. Die App („Remotes! Commander“) und
das Prüfprogramm `werkzeuge/smb-harness` bauen damit ihren SMB-Teil
(`SMBEngine.swift`).

## Woher

| | |
|---|---|
| AMSMB2 | https://github.com/amosavian/AMSMB2 |
| Fassung | Tag `4.0.3` |
| Commit | `1726aaaf7adf63d7d1d2a0c5d1b0e635028215c0` (13.08.2025) |
| libsmb2 | https://github.com/sahlberg/libsmb2 – als Submodul von AMSMB2 unter `Dependencies/libsmb2` |
| libsmb2-Commit | `aff9fa6ba9f41cfd3c15d184554601ec3f6d8d03` (09.08.2025, `libsmb2-6.2-110-gaff9fa6`) |
| Übernommen am | 18.11.2026 |

## Lizenz

- **libsmb2** (`Dependencies/libsmb2/lib`, `…/include`): GNU Lesser General Public
  License, Version 2.1 oder später. Die Erklärung dazu steht in
  `Dependencies/libsmb2/COPYING`, der Lizenztext in
  `Dependencies/libsmb2/LICENCE-LGPL-2.1.txt`.
- **AMSMB2** (`AMSMB2/*.swift`): Die Dateiköpfe nennen die MIT-Lizenz. Die
  Lizenzdatei des Projekts (`LICENSE`) ist die LGPL 2.1, und die README von
  AMSMB2 sagt dazu: Der eigene Code sei MIT-lizenziert, durch libsmb2 falle das
  Ganze unter LGPL 2.1.
- Für die App heißt das: Sie enthält LGPL-Code, hier **fest eingebunden**
  (statisch gelinkt). Die LGPL verlangt in dem Fall, dass der Empfänger die
  Bibliothek gegen eine geänderte Fassung tauschen und neu binden kann. Die
  Quellen dieser Kopie samt Änderungen liegen dafür hier im Projekt.

## Was übernommen wurde – und was nicht

Übernommen: `AMSMB2/*.swift` (alle elf Dateien), aus libsmb2 `lib/*.c`,
`lib/*.h`, `include/*.h`, `include/module.modulemap`, `include/apple/`,
`include/smb2/`, dazu `LICENSE`, `COPYING`, `LICENCE-LGPL-2.1.txt`.

Nicht übernommen, weil der Bau für iOS und macOS es nicht braucht: die Tests
beider Projekte, Beispiele, Hilfsprogramme und Dokumentation, die
Bauanleitungen anderer Systeme (`CMakeLists.txt`, `Makefile.*`,
`lib/libsmb2.syms`, `lib/ps2/`) und die Kopfdateien anderer Plattformen
(`include/amiga_os`, `esp`, `picow`, `ps2`, `ps3`, `xbox`, `xbox 360`).

Die C-Quellen von libsmb2 sind **unverändert**.

## Örtliche Änderungen

Jede Stelle ist im Quelltext mit `[Remotes! Commander]` markiert.

1. **`Package.swift` neu geschrieben.** Das Produkt ist eine gewöhnliche
   Bibliothek statt `type: .dynamic`. Grund: Die App ist ein
   `.swiftpm`-Paket; dessen Bau legt ein dynamisches Framework nicht in die
   App, sie hätte auf dem Gerät nicht gestartet. Das Testziel und seine
   Abhängigkeit (`swift-atomics`) sind entfallen.

2. **Antworten des Servers gehen nicht mehr verloren**
   (`AMSMB2/Context.swift`: `generic_handler`, `CBData`, `wait_for_reply`,
   `async_await`; `AMSMB2/Extensions.swift`: `POSIXError`).
   Vorher wurde eine Antwort verworfen, wenn der Socket schon zu war – und
   libsmb2 schließt ihn selbst, unmittelbar bevor es eine abgelehnte Anmeldung
   oder eine unbekannte Freigabe meldet. Außerdem wurde nach einem
   Socket-Fehler erst der Kontext zerstört und dann nach dem Fehlertext
   gefragt. Ergebnis war in beiden Fällen „Error code 1: “ ohne Text. Jetzt
   wird die Antwort samt NT-Status und Text im Augenblick des Eintreffens
   festgehalten; der NT-Status hängt am geworfenen `POSIXError` unter
   `POSIXError.smb2StatusKey` in `userInfo`. Bei einem Socket-Fehler wird der
   Grund gelesen, bevor der Kontext geht (und `SO_ERROR` gefragt, was libsmb2
   bei „Gegenstelle hat aufgelegt“ nicht tut – so wird aus einem
   geschlossenen Port wieder „Verbindung abgelehnt“).
   `SMB2Client.service(revents:)` ist dabei entfallen.

3. **`errno`** (`AMSMB2/Context.swift`, `wait_for_reply`). Innerhalb von
   `SMB2Client` meint der Name die gleichnamige Eigenschaft der Klasse, nicht
   die Fehlernummer des Systems; nach einem fehlgeschlagenen `poll` wurde so
   die falsche Zahl geprüft und gemeldet. Jetzt über `systemErrno()`.

4. **Eine Anfrage ohne Antwort beendet die Verbindung – sofort und ganz**
   (`AMSMB2/Context.swift`: `wait_for_reply`, neu `abandon()`;
   `AMSMB2/FileHandle.swift`: `lseek`).
   Vorher blieb eine Anfrage, deren Zeit abgelaufen war, in libsmb2 hängen –
   mit Zeigern auf den Stapel des Aufrufers, auf dessen Puffer und auf das
   Dateihandle. Folgen: (a) Das Schließen des Dateihandles wartete die Frist
   ein zweites Mal ab (aus 4 s wurden 8 s). (b) Beim späteren Trennen gab
   `smb2_free_all_fhs` das Handle frei, auf das die hängende Schließ-Anfrage
   noch zeigte; brach dann der Socket, rief `smb2_destroy_context` über
   dieses freigegebene Handle eine Funktion auf – Absturz (Signal 11 in
   `smb2_destroy_context`; der Hergang ist aus dem Quelltext hergeleitet und
   passt zum beobachteten Absturzbild). Jetzt wird der Kontext zerstört, solange der
   Aufrufer noch wartet: libsmb2 beantwortet dabei alles Offene mit
   „shutdown“, nichts bleibt hängen, und alles Weitere auf dieser Verbindung
   scheitert mit „nicht verbunden“.
   Die Frist selbst zählt jetzt die Zeit ohne Lebenszeichen und wird auf die
   Millisekunde eingehalten (vorher: „eine stille Sekunde, nachdem die Frist
   seit Beginn der Anfrage um ist“).

5. **Stücke von höchstens 1 MiB** (`AMSMB2/FileHandle.swift`:
   `optimizedReadSize`, `optimizedWriteSize`, neu `pieceSize`). Vorher so groß,
   wie der Server erlaubt (8 MiB bei Samba). Eine Übertragung kann nur
   zwischen zwei Stücken angehalten werden und meldet nur dort ihren Stand.

6. **Ordner auflisten unter der Sperre der Verbindung**
   (`AMSMB2/AMSMB2.swift`, `listDirectory`). Die Einträge liegen in Speicher,
   der der Verbindung gehört; eine zweite Anfrage auf derselben Verbindung,
   die sie beendet (Änderung 4), darf ihn nicht mitten im Lesen freigeben.

## Auf eine neuere Fassung wechseln

Neue Fassung holen, dieselben Dateien übernehmen, die sechs Änderungen
nachziehen (Suche nach `[Remotes! Commander]`), diese Datei anpassen. Danach
`werkzeuge/smb-harness/lauf.sh` laufen lassen – erst `lokal`, dann gegen einen
Samba-Server.
