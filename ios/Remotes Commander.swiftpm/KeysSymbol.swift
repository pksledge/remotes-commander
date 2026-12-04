import Foundation

/// The symbol of the special-keys menu: the system the keys go to – the Windows mark
/// for Windows, ⌘ for a Mac, a keyboard for anything else. `platform` is what the other
/// side said about itself ("user@host · Windows 1.5.3"), or "Windows" for Remote Desktop.
enum KeysSymbol {
    static let windows = "squareshape.split.2x2"

    static func of(_ platform: String) -> String {
        // The part after the last "·": the host name may well contain "Mac" or "Win".
        let system = (platform.components(separatedBy: "·").last ?? platform).lowercased()
        if system.contains("windows") { return windows }
        if system.contains("mac") || system.contains("os x") { return "command" }
        return "keyboard.badge.ellipsis"
    }
}
