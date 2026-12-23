//! The language of the user interface: German or English.
//!
//! Every visible text carries both versions right where it is used:
//! `t!("Speichern", "Save")` for a plain text, `tf!("{n} Hosts", "{n} hosts")` for one
//! with values in it (same arguments as `format!`). Which one shows is decided at the
//! moment the text is needed, so a change in the settings takes effect with the next
//! frame. The compiler sees both versions: none can go missing or lose a value.
//!
//! The choice is kept per device in `sprache.txt` next to the data (not synchronised:
//! one computer may run in English and another in German). Without a choice the app
//! follows the system language – German if it starts with `de`, English otherwise.
//! `RC_LANG=de|en` overrides both (screenshots, tests).

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

static EN: AtomicBool = AtomicBool::new(false);
/// The stored choice, read once at the start (0 System, 1 German, 2 English).
static CHOICE: AtomicU8 = AtomicU8::new(0);

/// True while the interface is English.
#[inline]
pub fn en() -> bool {
    EN.load(Ordering::Relaxed)
}

/// What the person chose in the settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    System,
    German,
    English,
}

impl Choice {
    fn word(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::German => "de",
            Choice::English => "en",
        }
    }
    fn parse(s: &str) -> Choice {
        match s.trim() {
            "de" => Choice::German,
            "en" => Choice::English,
            _ => Choice::System,
        }
    }
    /// The name shown in the settings, in its own language (as language pickers do).
    pub fn label(self) -> &'static str {
        match self {
            Choice::System => crate::t!("Systemsprache", "System language"),
            Choice::German => "Deutsch",
            Choice::English => "English",
        }
    }
}

fn file() -> Option<std::path::PathBuf> {
    crate::model::data_dir().map(|d| d.join("sprache.txt"))
}

fn stored() -> Choice {
    file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Choice::parse(&s)).unwrap_or(Choice::System)
}

/// The current choice (System if none was made).
pub fn choice() -> Choice {
    match CHOICE.load(Ordering::Relaxed) {
        1 => Choice::German,
        2 => Choice::English,
        _ => Choice::System,
    }
}

fn keep(c: Choice) {
    CHOICE.store(match c { Choice::System => 0, Choice::German => 1, Choice::English => 2 }, Ordering::Relaxed);
    EN.store(resolve(c), Ordering::Relaxed);
}

/// Whether a system language (BCP 47, e.g. `de-DE`, `en-US`) means German.
fn is_german(tag: &str) -> bool {
    let t = tag.trim().to_ascii_lowercase();
    t == "de" || t.starts_with("de-") || t.starts_with("de_")
}

fn resolve(c: Choice) -> bool {
    if let Ok(v) = std::env::var("RC_LANG") {
        match v.trim() {
            "en" => return true,
            "de" => return false,
            _ => {}
        }
    }
    match c {
        Choice::German => false,
        Choice::English => true,
        Choice::System => !sys_locale::get_locale().map(|l| is_german(&l)).unwrap_or(true),
    }
}

/// Reads the stored choice and sets the language; called once at the start.
pub fn init() {
    keep(stored());
}

/// Stores a new choice and switches at once.
pub fn set(c: Choice) {
    if let Some(f) = file() {
        let _ = std::fs::write(f, format!("{}\n", c.word()));
    }
    keep(c);
}

/// The English of a text that sits in a fixed list or a `const` (the snippet library,
/// menu entries, messages): there no `t!` can choose at run time, so the place that
/// shows it calls `tr`. A text not in the table stays as it is.
pub fn tr(de: &str) -> &str {
    if !en() {
        return de;
    }
    TABLE.iter().find(|(d, _)| *d == de).map(|(_, e)| *e).unwrap_or(de)
}

static TABLE: &[(&str, &str)] = &[
    ("Meine Snippets", "My snippets"),
    ("Pakete (apt)", "Packages (apt)"),
    ("VM starten", "Start VM"),
    ("VM herunterfahren", "Shut down VM"),
    ("SSH-Dienst neu starten", "Restart SSH service"),
    ("ZIP entpacken", "Extract ZIP"),
    ("Immer maximal (256 Bit)", "Always maximum (256-bit)"),
    ("Immer an (128 Bit)", "Always on (128-bit)"),
    ("Wirt / VM", "Host machine / VM"),
    ("Eigene Seite (https)", "Custom page (https)"),
    ("Aktualisieren", "Refresh"),
    ("Alle Container", "All containers"),
    ("An Fenster anpassen", "Fit to window"),
    ("Angemeldete Benutzer", "Logged-in users"),
    ("Arbeitsspeicher", "Memory"),
    ("Archiv entpacken", "Extract archive"),
    ("Archiv-Inhalt ansehen", "View archive contents"),
    ("Archive", "Archives"),
    ("Aufräumen", "Clean up"),
    ("Automatisch", "Automatic"),
    ("Autorisierte Schlüssel", "Authorized keys"),
    ("Bekannt", "Known"),
    ("Benutzer & Rechte", "Users & permissions"),
    ("Benutzer anlegen", "Add user"),
    ("Besitzer ändern", "Change owner"),
    ("Cluster-Status", "Cluster status"),
    ("Container", "Containers"),
    ("Container betreten", "Enter container"),
    ("Container neu starten", "Restart container"),
    ("Container-Log", "Container log"),
    ("DNS prüfen", "Check DNS"),
    ("Dateien", "Files"),
    ("Dateien ausführlich auflisten", "List files in detail"),
    ("Der Schlüssel in Windows Hello fehlt (PIN zurückgesetzt, Hello neu eingerichtet oder Daten von einem anderen PC). Die Daten dieses PCs lassen sich damit nicht mehr öffnen – der Abgleich oder ein Backup bringt sie zurück.", "The key in Windows Hello is missing (PIN reset, Hello set up again, or data from a different PC). The data of this PC can no longer be opened with it – sync or a backup brings it back."),
    ("Der Tresor ist gesperrt – erst mit Windows Hello bestätigen.", "The vault is locked – confirm with Windows Hello first."),
    ("Der Zugangsschlüssel enthält ungültige Zeichen – bitte unter „Adresse oder Zugangsschlüssel ändern“ neu einfügen.", "The access key contains invalid characters – please paste it again under “Change address or access key”."),
    ("Dienst neu starten", "Restart service"),
    ("Dienst-Status", "Service status"),
    ("Dienste & Logs", "Services & logs"),
    ("ED25519-Schlüssel von sshid.io eintragen", "Add ED25519 key from sshid.io"),
    ("Eingehängte Laufwerke", "Mounted drives"),
    ("Fehler seit dem Start", "Errors since boot"),
    ("Fehlgeschlagene Anmeldungen", "Failed logins"),
    ("Fehlgeschlagene Dienste", "Failed services"),
    ("Firewall-Status", "Firewall status"),
    ("Geplante Aufgaben", "Scheduled tasks"),
    ("Größte CPU-Verbraucher", "Top CPU consumers"),
    ("Größte Dateien", "Largest files"),
    ("Größte Ordner hier", "Largest folders here"),
    ("Größte Speicherverbraucher", "Top memory consumers"),
    ("Herunterfahren", "Shut down"),
    ("Hoch", "High"),
    ("Images aktualisieren", "Update images"),
    ("Internet prüfen", "Check internet"),
    ("Kennwort ändern", "Change password"),
    ("Kernel-Meldungen", "Kernel messages"),
    ("Knoten-Ressourcen", "Node resources"),
    ("Laufende Aufgaben", "Running tasks"),
    ("Laufende Container", "Running containers"),
    ("Laufende Dienste", "Running services"),
    ("Laufwerke", "Drives"),
    ("Laufzeit und Last", "Uptime and load"),
    ("Letzte Anmeldungen", "Recent logins"),
    ("Letzte Änderungen", "Recent changes"),
    ("Log eines Dienstes", "Log of a service"),
    ("Log live mitlesen", "Follow log live"),
    ("Mittel", "Medium"),
    ("Netzgerät", "Network device"),
    ("CPU-Info", "CPU info"),
    ("IP-Adressen", "IP addresses"),
    ("DNS-Server", "DNS servers"),
    ("ZFS-Pools", "ZFS pools"),
    ("Netzwerk", "Network"),
    ("Netzwerke", "Networks"),
    ("Neu starten", "Restart"),
    ("Neueste zuerst", "Newest first"),
    ("Neustart nötig?", "Restart needed?"),
    ("Nicht bestätigt.", "Not confirmed."),
    ("Niedrig", "Low"),
    ("Offene Ports", "Open ports"),
    ("Ordner packen", "Pack folder"),
    ("Originalgröße (100 %)", "Original size (100 %)"),
    ("Paket installieren", "Install package"),
    ("Paket suchen", "Search package"),
    ("Paketlisten aktualisieren", "Update package lists"),
    ("Prozess suchen", "Find process"),
    ("Prozessbaum", "Process tree"),
    ("Prozesse", "Processes"),
    ("Prozessmonitor", "Process monitor"),
    ("Rechte ansehen", "View permissions"),
    ("Ressourcen je Container", "Resources per container"),
    ("Routen", "Routes"),
    ("SSH-Konfiguration prüfen", "Check SSH configuration"),
    ("Schlüssel", "Keys"),
    ("Shell im Container", "Shell in container"),
    ("Speicher", "Storage"),
    ("Speicher & Dateien", "Storage & files"),
    ("Speicherplatz", "Disk space"),
    ("Speicherverbrauch", "Storage usage"),
    ("Stack neu starten", "Restart stack"),
    ("Stack starten", "Start stack"),
    ("Stack stoppen", "Stop stack"),
    ("Stack-Logs", "Stack logs"),
    ("Stack-Status", "Stack status"),
    ("Strecken", "Stretch"),
    ("Syslog ansehen", "View syslog"),
    ("System aktualisieren", "Update system"),
    ("Systeminfo", "System info"),
    ("Uhrzeit und Zeitzone", "Time and time zone"),
    ("Ungenutztes aufräumen", "Clean up unused"),
    ("Unterschiede", "Differences"),
    ("Verbindungen", "Connections"),
    ("Verfügbare Updates", "Available updates"),
    ("Verlauf", "History"),
    ("Versionen", "Versions"),
    ("Wenn möglich an", "On if possible"),
    ("Wenn möglich aus", "Off if possible"),
    ("Wer bin ich", "Who am I"),
    ("Wie der Server es vorgibt", "As the server specifies"),
    ("Windows Hello geht nicht über Remotedesktop. Am PC selbst oder über RustDesk/NoMachine (Konsolensitzung) bestätigen – dort lässt sich in den Einstellungen auch ein Master-Kennwort für Remotedesktop festlegen.", "Windows Hello does not work over Remote Desktop. Confirm at the PC itself or via RustDesk/NoMachine (console session) – there you can also set a master password for Remote Desktop in Settings."),
    ("Windows Hello gibt es nur unter Windows.", "Windows Hello is only available on Windows."),
    ("Windows Hello ist für dieses Windows-Konto nicht eingerichtet. In Windows unter Einstellungen → Konten → Anmeldeoptionen eine PIN (oder Gesicht/Fingerabdruck) einrichten – bis dahin bleiben die gespeicherten Daten gesperrt.", "Windows Hello is not set up for this Windows account. In Windows, set up a PIN (or face/fingerprint) under Settings → Accounts → Sign-in options – until then the saved data stays locked."),
    ("Zu sudo hinzufügen", "Add to sudo"),
    ("Zuletzt geänderte Dateien", "Recently modified files"),
    ("Zweige", "Branches"),
    ("Älteste zuerst", "Oldest first"),
    ("Öffentliche IP", "Public IP"),
];

/// Picks the German or the English text.
#[macro_export]
macro_rules! t {
    ($de:expr, $en:expr $(,)?) => {
        if $crate::i18n::en() { $en } else { $de }
    };
}

/// `format!` in German or English: `tf!("{n} Hosts", "{n} hosts")`, `tf!("{} Hosts", "{} hosts", n)`.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() { format!($en $(, $arg)*) } else { format!($de $(, $arg)*) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_language() {
        assert!(is_german("de-DE"));
        assert!(is_german("de"));
        assert!(is_german("DE_at"));
        assert!(!is_german("en-US"));
        assert!(!is_german("dea"));
        assert_eq!(Choice::parse("en\n"), Choice::English);
        assert_eq!(Choice::parse("de"), Choice::German);
        assert_eq!(Choice::parse("irgendwas"), Choice::System);
    }

    // Tests run in parallel and other tests read German texts: the switch stays off here.
    #[test]
    fn macros() {
        let n = 3;
        assert_eq!(t!("Speichern", "Save"), "Speichern");
        assert_eq!(tf!("{n} Hosts", "{n} hosts"), "3 Hosts");
        assert_eq!(tf!("{} Hosts", "{} hosts", n), "3 Hosts");
    }
}
