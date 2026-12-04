import Foundation

// Wake-on-LAN as the iPhone/iPad does it: not by itself (a broadcast from the phone
// does not reach the home network from outside – not over Tailscale either – and iOS
// lets an app broadcast only with an entitlement of Apple's), but through a host at
// home ("Weckhost"): in the home network the app signs in there over SSH and lets it
// send the magic packet. The Windows/Mac app sends it itself (wol.rs).
//
// This file only works out what to send and where; WakeRelay.swift does the SSH part.
// Kept free of the app's types so the check bench (werkzeuge/zeiger-harness) can test it.
enum WakePlan {
    /// A MAC address in any usual spelling as twelve hex digits, small letters
    /// ("00:11:22:33:44:55" → "001122334455"); nil when it isn't one (or all zeros or
    /// the broadcast address), as wol.rs `parse_mac`.
    static func macHex(_ text: String) -> String? {
        let hex = text.filter(\.isHexDigit).lowercased()
        let othersFine = text.allSatisfy { $0.isHexDigit || ":-. ".contains($0) }
        guard hex.count == 12, othersFine, hex != "000000000000", hex != "ffffffffffff" else { return nil }
        return hex
    }

    /// "001122334455" → "00:11:22:33:44:55", for what the app says.
    static func pretty(_ hex: String) -> String {
        stride(from: 0, to: hex.count, by: 2).map { i in
            String(hex[hex.index(hex.startIndex, offsetBy: i)..<hex.index(hex.startIndex, offsetBy: i + 2)])
        }.joined(separator: ":")
    }

    /// The broadcast addresses: the whole segment, and the machine's own /24 when its
    /// address – or, for a bare name, the one IP in its tags – is an IPv4 address.
    static func broadcasts(address: String, tags: String) -> [String] {
        var out = ["255.255.255.255"]
        let a = address.trimmingCharacters(in: .whitespaces)
        let candidates = isIPv4(a) ? [a] : tags.split(whereSeparator: { $0 == "," || $0 == " " }).map(String.init).filter(isIPv4)
        if candidates.count == 1 {
            let o = candidates[0].split(separator: ".")
            out.append("\(o[0]).\(o[1]).\(o[2]).255")
        }
        return out
    }

    static func isIPv4(_ s: String) -> Bool {
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts.allSatisfy { p in !p.isEmpty && p.count <= 3 && p.allSatisfy(\.isNumber) && (Int(p) ?? 999) <= 255 }
    }

    /// The marker the command prints when it has sent the packets.
    static let done = "rc-weck-ok"

    /// What the home host runs: python3 (on the Mac and on Linux there) sends the
    /// magic packet – six 0xFF and the MAC sixteen times – three times to each
    /// broadcast address on ports 9 and 7, as wol.rs does. Only checked values go in.
    static func command(macHex: String, broadcasts: [String]) -> String? {
        guard Self.macHex(macHex) == macHex, !broadcasts.isEmpty, broadcasts.allSatisfy(isIPv4) else { return nil }
        let script = "import socket,sys;p=bytes([255])*6+bytes.fromhex(sys.argv[1])*16;"
            + "s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);s.setsockopt(socket.SOL_SOCKET,socket.SO_BROADCAST,1);"
            + "[s.sendto(p,(a,q)) for a in sys.argv[2:] for q in (9,7) for i in range(3)];print(\"\(done)\")"
        return "python3 -c '\(script)' \(macHex) \(broadcasts.joined(separator: " "))"
    }
}
