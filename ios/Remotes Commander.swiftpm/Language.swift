import Foundation
import os

// The interface in German or English, like the program on the PC and the Mac (src/i18n.rs):
// both texts stand side by side where they are used – tr("Schließen", "Close") – and the
// choice is made when the text is shown. Nothing here is synced; every device has its own
// language. Texts the app reads back must be recognised in both languages.

/// What the person chose in the settings.
enum Language: String, CaseIterable, Identifiable {
    case system = ""
    case german = "de"
    case english = "en"

    static let key = "rc.language"

    var id: String { rawValue }

    /// The name shown in the settings, in its own language (as language pickers do).
    var label: String {
        switch self {
        case .system: return tr("Systemsprache", "System language")
        case .german: return "Deutsch"
        case .english: return "English"
        }
    }

    static var chosen: Language {
        Language(rawValue: UserDefaults.standard.string(forKey: key) ?? "") ?? .system
    }

    /// Takes effect at once; `RootView` watches `key` and builds the screens anew.
    static func choose(_ new: Language) {
        let old = chosen
        guard new != old else { return }
        // iOS picks the language of its own elements by this list when the app starts.
        // Untouched while the choice is the system's: the iOS settings write it too.
        if new == .system {
            UserDefaults.standard.removeObject(forKey: "AppleLanguages")
        } else {
            UserDefaults.standard.set([new.rawValue], forKey: "AppleLanguages")
        }
        show(english: english(new))
        UserDefaults.standard.set(new.rawValue, forKey: key)
    }

    static func english(_ choice: Language) -> Bool {
        switch choice {
        case .german: return false
        case .english: return true
        case .system:
            // German for a German system, English for every other language.
            let first = UserDefaults.standard.stringArray(forKey: "AppleLanguages")?.first ?? Locale.preferredLanguages.first
            return !(first ?? "en").lowercased().hasPrefix("de")
        }
    }

    static func show(english: Bool) { englishNow.withLock { $0 = english } }

    static var isEnglish: Bool { englishNow.withLock { $0 } }

    /// The region (dates, numbers) stays the one of the device.
    static var locale: Locale {
        var parts = Locale.Components(locale: .current)
        parts.languageComponents = Locale.Language.Components(identifier: isEnglish ? "en" : "de")
        return Locale(components: parts)
    }

    fileprivate static func atStart() -> Bool {
        #if targetEnvironment(simulator) || os(macOS)
        // RC_LANG=de|en as on the PC, for pictures and the harnesses; nothing is saved.
        if let word = ProcessInfo.processInfo.environment["RC_LANG"] { return word == "en" }
        #endif
        return english(chosen)
    }
}

private let englishNow = OSAllocatedUnfairLock(initialState: Language.atStart())

/// The text in the language of the interface.
func tr(_ de: String, _ en: String) -> String {
    Language.isEnglish ? en : de
}

/// For fixed lists that hold the German word only (the snippet library, kinds of hosts).
/// What isn't in the table stays as it is.
func tr(_ de: String) -> String {
    Language.isEnglish ? words[de] ?? de : de
}

private let words: [String: String] = [
    "CPU-Info": "CPU info",
    "IP-Adressen": "IP addresses",
    "DNS-Server": "DNS servers",
    "ZFS-Pools": "ZFS pools",
    "Systeminfo": "System info",
    "Laufzeit und Last": "Uptime and load",
    "Arbeitsspeicher": "Memory",
    "Uhrzeit und Zeitzone": "Time and time zone",
    "Angemeldete Benutzer": "Logged-in users",
    "Letzte Anmeldungen": "Recent logins",
    "Kernel-Meldungen": "Kernel messages",
    "Neu starten": "Restart",
    "Herunterfahren": "Shut down",
    "Speicher & Dateien": "Storage & files",
    "Speicherplatz": "Disk space",
    "Größte Ordner hier": "Largest folders here",
    "Größte Dateien": "Largest files",
    "Laufwerke": "Drives",
    "Eingehängte Laufwerke": "Mounted drives",
    "Dateien ausführlich auflisten": "List files in detail",
    "Zuletzt geänderte Dateien": "Recently modified files",
    "Prozesse": "Processes",
    "Prozessmonitor": "Process monitor",
    "Größte CPU-Verbraucher": "Top CPU consumers",
    "Größte Speicherverbraucher": "Top memory consumers",
    "Prozess suchen": "Find process",
    "Prozessbaum": "Process tree",
    "Netzwerk": "Network",
    "Routen": "Routes",
    "Offene Ports": "Open ports",
    "Verbindungen": "Connections",
    "Internet prüfen": "Check internet",
    "DNS prüfen": "Check DNS",
    "Öffentliche IP": "Public IP",
    "Firewall-Status": "Firewall status",
    "Dienste & Logs": "Services & logs",
    "Laufende Dienste": "Running services",
    "Fehlgeschlagene Dienste": "Failed services",
    "Dienst-Status": "Service status",
    "Dienst neu starten": "Restart service",
    "Log eines Dienstes": "Log of a service",
    "Log live mitlesen": "Follow log live",
    "Fehler seit dem Start": "Errors since boot",
    "Syslog ansehen": "View syslog",
    "Geplante Aufgaben": "Scheduled tasks",
    "Pakete (apt)": "Packages (apt)",
    "Paketlisten aktualisieren": "Update package lists",
    "System aktualisieren": "Update system",
    "Verfügbare Updates": "Available updates",
    "Paket installieren": "Install package",
    "Paket suchen": "Search package",
    "Aufräumen": "Clean up",
    "Neustart nötig?": "Restart needed?",
    "Laufende Container": "Running containers",
    "Alle Container": "All containers",
    "Ressourcen je Container": "Resources per container",
    "Container-Log": "Container log",
    "Shell im Container": "Shell in container",
    "Container neu starten": "Restart container",
    "Speicherverbrauch": "Storage usage",
    "Ungenutztes aufräumen": "Clean up unused",
    "Netzwerke": "Networks",
    "Stack starten": "Start stack",
    "Stack stoppen": "Stop stack",
    "Stack-Status": "Stack status",
    "Stack-Logs": "Stack logs",
    "Images aktualisieren": "Update images",
    "Stack neu starten": "Restart stack",
    "Versionen": "Versions",
    "Container": "Containers",
    "Speicher": "Storage",
    "Cluster-Status": "Cluster status",
    "Knoten-Ressourcen": "Node resources",
    "Container betreten": "Enter container",
    "VM starten": "Start VM",
    "VM herunterfahren": "Shut down VM",
    "Laufende Aufgaben": "Running tasks",
    "Letzte Änderungen": "Recent changes",
    "Aktualisieren": "Refresh",
    "Zweige": "Branches",
    "Unterschiede": "Differences",
    "Benutzer & Rechte": "Users & permissions",
    "Wer bin ich": "Who am I",
    "Benutzer anlegen": "Add user",
    "Zu sudo hinzufügen": "Add to sudo",
    "Kennwort ändern": "Change password",
    "Rechte ansehen": "View permissions",
    "Besitzer ändern": "Change owner",
    "Autorisierte Schlüssel": "Authorized keys",
    "ED25519-Schlüssel von sshid.io eintragen": "Add ED25519 key from sshid.io",
    "SSH-Dienst neu starten": "Restart SSH service",
    "SSH-Konfiguration prüfen": "Check SSH configuration",
    "Fehlgeschlagene Anmeldungen": "Failed logins",
    "Archive": "Archives",
    "Ordner packen": "Pack folder",
    "Archiv entpacken": "Extract archive",
    "Archiv-Inhalt ansehen": "View archive contents",
    "ZIP entpacken": "Extract ZIP",
    "Wirt / VM": "Host machine / VM",
    "Netzgerät": "Network device",
    "Eigene Seite (https)": "Custom page (https)",
    "Aufwecken": "Wake",
    "Freigabe": "Share",
    "Dateien": "Files",
    "Dateifreigabe": "File share",
    "Sitzungslink": "Session link",
    "Remotedesktop": "Remote Desktop",
    "Dateien über RustDesk": "Files via RustDesk",
]
