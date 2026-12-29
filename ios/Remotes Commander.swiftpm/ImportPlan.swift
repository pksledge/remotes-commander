import Foundation

// What a backup would bring in, worked out before anything is taken. Entries of an SSH
// configuration that reach further than one named server – they apply to every connection,
// or let ssh run a program or read another file – are listed one by one and are left out
// unless the person takes them. Free of screens, so that a check on the Mac can run it.

extension SSHConfig {
    /// Why an entry is asked about.
    enum Reach: Equatable {
        /// Applies to every connection: "Host *", or lines before the first entry.
        case all
        /// Applies by a condition ("Match").
        case condition
        /// Has ssh run a program or read another file; the words as they stand there.
        case runs([String])
    }

    private static let running = ["proxycommand", "localcommand", "knownhostscommand", "include", "permitlocalcommand"]

    /// The words of a line as ssh separates them: blanks, "=" and quotation marks. Every kind
    /// of line break counts.
    private static func lines(_ text: String) -> [[String]] {
        text.unicodeScalars.split { CharacterSet.newlines.contains($0) }.map { line in
            line.split { CharacterSet.whitespaces.contains($0) || $0 == "=" || $0 == "\"" || $0 == "'" || CharacterSet.controlCharacters.contains($0) }.map { String($0) }
        }
        .filter { $0.first.map { !$0.hasPrefix("#") } ?? false }
    }

    /// How far a block of `blocks` reaches; empty for an entry that names its servers.
    /// `first`: the block with the lines before the first "Host".
    static func reach(_ block: ConfigBlock, first: Bool) -> [Reach] {
        let all = lines(block.text)
        var out: [Reach] = []
        if first && !all.isEmpty { out.append(.all) }
        for words in all where words[0].lowercased() == "host" && !out.contains(.all) {
            // A pattern of nothing but placeholders fits every server, also beside other names.
            if words.dropFirst().contains(where: { w in !w.hasPrefix("!") && !w.unicodeScalars.contains { $0.properties.isAlphabetic || $0.properties.numericType != nil } }) { out.append(.all) }
        }
        if all.contains(where: { $0[0].lowercased() == "match" }) { out.append(.condition) }
        var seen: [String] = []
        for words in all where running.contains(words[0].lowercased()) && !seen.contains(words[0]) { seen.append(words[0]) }
        if !seen.isEmpty { out.append(.runs(seen)) }
        return out
    }
}

struct ImportPlan {
    struct ConfigEntry: Identifiable, Equatable {
        /// The block's place in the backup's configuration.
        let id: Int
        let title: String
        let text: String
        let reach: [SSHConfig.Reach]
    }

    var hosts: [Host] = []
    /// Hosts of the backup that this device has already.
    var hostsHere = 0
    var snippets: [Snippet] = []
    var rules: [Forward] = []
    var keys: [String] = []
    /// Entries of the SSH configuration that name their servers.
    var config: [ConfigEntry] = []
    /// Entries that are asked about one by one.
    var asked: [ConfigEntry] = []
    var servers: [String] = []
    /// Of these, how many show another key than the one remembered here.
    var serversChanged = 0

    /// `replace`: the hosts, snippets and rules of the backup take the place of those here.
    init(_ c: BackupContents, vault: Vault, keys mine: [(name: String, publicKey: String)], sshConfig: String, knownHosts: String, replace: Bool) {
        for h in c.vault.hosts {
            if !replace, vault.hosts.contains(where: { ImportPlan.same($0, h) }) { hostsHere += 1 } else { hosts.append(h) }
        }
        snippets = c.vault.snippets.filter { s in replace || !vault.snippets.contains { $0.name == s.name && $0.command == s.command } }
        rules = c.vault.forwards.filter { f in replace || !vault.forwards.contains { $0.label == f.label && $0.bindPort == f.bindPort } }
        let have = Set(mine.map { KeyMarks.fingerprint($0.publicKey) })
        keys = (c.keys ?? []).filter {
            let fp = KeyMarks.fingerprint($0.publicKey)
            return (fp.isEmpty || !have.contains(fp)) && KeyMarks.verdict(vault.keyMarks, fingerprint: fp, device: "") != .retired
        }.map(\.name)

        let own = !sshConfig.isEmpty
        let names = Set(SSHConfig.blocks(sshConfig).flatMap(\.names))
        for (i, b) in SSHConfig.blocks(c.sshConfig ?? "").enumerated() {
            let reach = SSHConfig.reach(b, first: i == 0)
            // Lines before the first entry come along only where there is no configuration yet.
            if b.names.isEmpty && i == 0 {
                if own || reach.isEmpty { continue }
            } else if b.names.contains(where: names.contains) {
                continue
            }
            let text = b.text.trimmingCharacters(in: .whitespacesAndNewlines)
            let entry = ConfigEntry(id: i, title: i == 0 ? tr("Zeilen vor dem ersten Eintrag", "Lines before the first entry") : String(text.prefix { !$0.isNewline }), text: text, reach: reach)
            if reach.isEmpty { config.append(entry) } else { asked.append(entry) }
        }

        let known = Set(knownHosts.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespaces) })
        for line in (c.knownHosts ?? "").components(separatedBy: "\n").map({ $0.trimmingCharacters(in: .whitespaces) }) where !line.isEmpty && !line.hasPrefix("#") && !known.contains(line) {
            let parts = line.split(separator: " ", maxSplits: 1).map(String.init)
            servers.append(parts[0])
            if parts.count == 2, KnownHosts.check(knownHosts, host: parts[0].lowercased(), key: parts[1]) == .mismatch { serversChanged += 1 }
        }
    }

    static func same(_ a: Host, _ b: Host) -> Bool {
        a.address.lowercased() == b.address.lowercased() && a.username == b.username && a.port == b.port
    }

    /// The backup's SSH configuration without the entries that were asked about and not taken.
    func sifted(_ text: String?, taken: Set<Int>) -> String? {
        guard let text, asked.contains(where: { !taken.contains($0.id) }) else { return text }
        let out = Set(asked.map(\.id)).subtracting(taken)
        return SSHConfig.blocks(text).enumerated().filter { !out.contains($0.offset) }.map(\.element.text).joined()
    }
}
