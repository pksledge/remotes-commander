import Foundation

// "Sicherheit und Freigaben": what the app does by itself and what it asks about first.
// The choices are the person's and stay on this device (they are neither synced nor taken
// from a backup). The Windows/Mac app has the same ones under the same names (src/safety.rs).
// Two things are no setting: a server whose key has changed is never accepted silently, and
// a host's password goes to that host only. Nothing but Foundation in here.

/// What a Remote Desktop computer may use of the device it is opened on. A host without
/// this is from before there was a choice and keeps all of it. On iPhone and iPad only the
/// clipboard exists; the rest applies on the computers the host is synced to.
struct RdpShare: Codable, Hashable {
    var clipboard = true
    var drives = false
    var devices = false
    var usb = false
    var smartcards = true

    /// As every host had it before.
    static let all = RdpShare(clipboard: true, drives: true, devices: true, usb: true, smartcards: true)

    init(clipboard: Bool = true, drives: Bool = false, devices: Bool = false, usb: Bool = false, smartcards: Bool = true) {
        self.clipboard = clipboard
        self.drives = drives
        self.devices = devices
        self.usb = usb
        self.smartcards = smartcards
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let new = RdpShare()
        clipboard = try c.decodeIfPresent(Bool.self, forKey: .clipboard) ?? new.clipboard
        drives = try c.decodeIfPresent(Bool.self, forKey: .drives) ?? new.drives
        devices = try c.decodeIfPresent(Bool.self, forKey: .devices) ?? new.devices
        usb = try c.decodeIfPresent(Bool.self, forKey: .usb) ?? new.usb
        smartcards = try c.decodeIfPresent(Bool.self, forKey: .smartcards) ?? new.smartcards
    }
}

/// Which way text goes between this device's clipboard and a VNC screen.
enum VncClipboard: String, CaseIterable, Sendable {
    case off
    /// Only what was copied over there comes here.
    case `in`
    case both

    var label: String {
        switch self {
        case .off: return tr("Aus", "Off")
        case .in: return tr("Nur hierher", "Only to here")
        case .both: return tr("Beide Richtungen", "Both directions")
        }
    }
}

/// What happens to a RustDesk session whose other end could not be checked.
enum Unproven: String, CaseIterable, Sendable {
    case abort, ask, allow

    var label: String {
        switch self {
        case .abort: return tr("Abbrechen", "Stop")
        case .ask: return tr("Nachfragen", "Ask")
        case .allow: return tr("Zulassen", "Allow")
        }
    }
}

struct Safety: Codable, Equatable {
    /// A server seen for the first time: "" = show the fingerprint and ask, "accept" = take it.
    var sshNewHosts = ""
    /// What a new host starts with.
    var rdpShareNew = RdpShare()
    /// Take a backup in without showing first what comes with it.
    var importOverviewOff = false
    /// "" = only from there to here, else as `VncClipboard` names it.
    var vncClipboard = ""
    /// "" = stop when a key is set for the server and ask when none is; else as `Unproven` names it.
    var rustdeskUnproven = ""
    /// Open a Vaultwarden account whose password is only weakly protected.
    var weakVaultOk = false

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        sshNewHosts = try c.decodeIfPresent(String.self, forKey: .sshNewHosts) ?? ""
        rdpShareNew = try c.decodeIfPresent(RdpShare.self, forKey: .rdpShareNew) ?? RdpShare()
        importOverviewOff = try c.decodeIfPresent(Bool.self, forKey: .importOverviewOff) ?? false
        vncClipboard = try c.decodeIfPresent(String.self, forKey: .vncClipboard) ?? ""
        rustdeskUnproven = try c.decodeIfPresent(String.self, forKey: .rustdeskUnproven) ?? ""
        weakVaultOk = try c.decodeIfPresent(Bool.self, forKey: .weakVaultOk) ?? false
    }

    var acceptsNewServers: Bool { sshNewHosts == "accept" }

    /// `host`: what the host says for itself ("" = as set here).
    func vncClipboard(for host: String) -> VncClipboard {
        VncClipboard(rawValue: host) ?? VncClipboard(rawValue: vncClipboard) ?? .in
    }

    /// `keySet`: a key is entered for the RustDesk server, so the other end can be checked.
    func unproven(keySet: Bool) -> Unproven {
        Unproven(rawValue: rustdeskUnproven) ?? (keySet ? .abort : .ask)
    }
}

/// Whether a host can be used as it is written.
enum HostText {
    /// A name or address as it may be handed to another program: no blanks, line breaks or
    /// characters a shell gives a meaning, and not one that reads as an option ("-…").
    static func plain(_ s: String) -> Bool {
        let s = s.trimmingCharacters(in: .whitespacesAndNewlines)
        return !s.isEmpty && !s.hasPrefix("-") && s.unicodeScalars.allSatisfy { u in
            u.properties.isAlphabetic || u.properties.numericType != nil || ".-_:%[]@+/~\\".unicodeScalars.contains(u)
        }
    }

    /// Line breaks and other control characters.
    static func control(_ s: String) -> Bool {
        s.unicodeScalars.contains { $0.properties.generalCategory == .control || $0.value == 0x2028 || $0.value == 0x2029 }
    }

    private static func empty(_ s: String) -> Bool { s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    /// What is wrong, or nil. An address may be empty: a host that is only reached by its
    /// RustDesk or TeamViewer ID. The same rules as `trouble_with` in the Windows/Mac app.
    static func trouble(addresses: [String], users: [String], jump: String) -> String? {
        if addresses.contains(where: { control($0) || !empty($0) && !plain($0) }) {
            return tr("Die Adresse enthält Zeichen, die dort nicht hingehören (oder beginnt mit „-“).", "The address contains characters that do not belong there (or starts with “-”).")
        }
        if users.contains(where: { control($0) || $0.trimmingCharacters(in: .whitespaces).hasPrefix("-") }) {
            return tr("Der Benutzername enthält einen Zeilenumbruch oder beginnt mit „-“.", "The user name contains a line break or starts with “-”.")
        }
        if control(jump) || !empty(jump) && !jump.split(separator: ",", omittingEmptySubsequences: false).allSatisfy({ plain(String($0)) }) {
            return tr("Der Sprung-Host enthält Zeichen, die dort nicht hingehören (oder beginnt mit „-“). Er lässt sich am Rechner ändern.", "The jump host contains characters that do not belong there (or starts with “-”). It can be changed on the computer.")
        }
        return nil
    }
}

extension Host {
    var trouble: String? {
        HostText.trouble(addresses: [address, address2], users: [username, windowsUser, vncUser], jump: jumpHost)
    }

    /// The Remote Desktop session may use this device's clipboard.
    var rdpClipboard: Bool { (rdpShare ?? .all).clipboard }
}
