================================================================================
  REMOTES! COMMANDER 2 – LIESMICH
================================================================================

Remotes! Commander verwaltet Ihre Rechner und öffnet jede Fernverbindung in
einem Tab: SSH und SFTP, Remotedesktop (RDP), VNC (auch Mac-Bildschirmfreigabe),
RustDesk, TeamViewer, PowerShell, Weboberflächen mit gespeicherter Anmeldung,
Dateifreigaben (SMB) und Wake-on-LAN.

BEDIENUNG
  Linksklick auf ein Verbindungszeichen   öffnet die Verbindung im Tab
  Rechtsklick                             öffnet sie im eigenen Fenster/Vollbild
  Strg+K                                  Verbinden mit … (Hosts suchen)

EINGEBAUT – OHNE ZUSATZPROGRAMM
  VNC, RustDesk (Bild, Maus, Tastatur, Zwischenablage), SSH, SFTP, PowerShell,
  Weboberflächen. Remotedesktop nutzt den Baustein von Windows.
  TeamViewer braucht das installierte TeamViewer; ohne es öffnet sich
  TeamViewers Web-Client im Tab. Ein am Host gespeicherter Sitzungslink
  (https-Link von teamviewer.com) lässt sich ebenfalls öffnen.

ARBEITSBEREICHE
  Zwei Verbindungen nebeneinander unter einem Namen, zum Beispiel das Terminal
  eines Rechners links und seine Weboberfläche rechts. Anlegen: in der
  Hostliste links unter „Arbeitsbereiche“, oder Rechtsklick auf einen Tab ›
  „Neben dem gezeigten Tab anzeigen“ und „Als Arbeitsbereich speichern“.

VERBINDUNG PRÜFEN UND ZWEITE ADRESSE
  „Verbindung prüfen“ am Host zeigt Zeile für Zeile, was antwortet und woran
  es scheitert (Name, Port, SSH-Hostschlüssel, Anmeldung, Webseiten).
  „Alle prüfen“ über der Hostliste prüft alle gezeigten Hosts auf einmal und
  zeigt je Host eine Zeile: in Ordnung, mit Hinweis oder nicht in Ordnung –
  Auffälliges steht oben, ein Klick zeigt die Einzelheiten. Verändert wird
  dabei nichts.
  Unter Host bearbeiten › Allgemein kann eine zweite Adresse stehen, etwa der
  Tailscale-Name. Antwortet die erste nicht, die zweite aber schon, verbindet
  die App über die zweite und sagt das.

WEBSEITEN MIT EIGENEM ZERTIFIKAT
  Mit dem Häkchen „Eigenes Zertifikat der Seite annehmen“ merkt sich die App
  beim ersten Öffnen das Zertifikat dieser einen Seite. Zeigt die Seite später
  ein anderes, wird sie nicht geladen und die Anmeldung nicht ausgefüllt; die
  App zeigt beide Fingerabdrücke und fragt nach. Das kommt nach einer
  Neuinstallation oder Erneuerung des Zertifikats vor.

DATEN
  Ihre Hosts liegen verschlüsselt unter %APPDATA%\Remotes Commander. Den
  Schlüssel dazu gibt Windows erst nach der Bestätigung mit Windows Hello
  frei (PIN, Gesicht oder Fingerabdruck) – beim Start und nach jedem Sperren.
  Ohne eingerichtetes Windows Hello bleibt die App gesperrt. Wird die PIN in
  Windows zurückgesetzt, lassen sich die Daten dieses PCs nicht mehr öffnen;
  der Abgleich oder ein Backup bringt sie zurück. Lässt sich die Datei einmal
  nicht geschützt speichern, schreibt die App nichts und meldet es. Über den Sync-Server
  gleichen sich alle Geräte (Windows, Mac, iPhone/iPad) ab. Die frühere
  Version (SSH Commander / Remotes! Commander 1) wird durch diese Installation
  ersetzt; ihre Daten unter %APPDATA%\SSH Commander bleiben unberührt.

ENTFERNEN
  Einstellungen › Apps › Remotes! Commander › Deinstallieren.
