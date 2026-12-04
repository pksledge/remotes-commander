import Foundation

/// Reads snippets from another program: JSON exports, CSV/TSV tables
/// with a header row, and plain lists – the same rules as the Windows app.
enum SnippetImport {
    struct Found: Hashable {
        var name: String
        var command: String
        var group: String
    }

    static let nameKeys = ["name", "label", "title", "description", "alias", "key"]
    static let commandKeys = ["command", "script", "content", "cmd", "value", "body", "snippet"]
    static let groupKeys = ["group", "category", "folder", "tag", "tags", "package"]

    static func parse(_ text: String) -> [Found] {
        var t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if t.hasPrefix("\u{feff}") { t.removeFirst() }
        if t.isEmpty { return [] }
        var out: [Found]
        if (t.hasPrefix("[") || t.hasPrefix("{")), let obj = try? JSONSerialization.jsonObject(with: Data(t.utf8)) {
            out = []
            walk(obj, into: &out)
        } else if let rows = table(t) {
            out = rows
        } else {
            out = lines(t)
        }
        return out.compactMap { f in
            var f = f
            f.command = f.command.replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression)
            f.name = f.name.trimmingCharacters(in: .whitespaces)
            if f.name.isEmpty { f.name = guessName(f.command) }
            return f.command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : f
        }
    }

    private static func pick(_ o: [String: Any], _ keys: [String]) -> Any? {
        for k in keys {
            if let (_, v) = o.first(where: { $0.key.lowercased() == k }), !(v is NSNull) { return v }
        }
        return nil
    }

    private static func text(_ v: Any?) -> String {
        switch v {
        case let s as String: return s
        case let a as [Any]: return a.map { text($0) }.first { !$0.isEmpty } ?? ""
        case let o as [String: Any]: return text(pick(o, ["name", "label", "title"]))
        case let n as NSNumber: return n.stringValue
        default: return ""
        }
    }

    private static func walk(_ v: Any, into out: inout [Found]) {
        if let a = v as? [Any] {
            a.forEach { walk($0, into: &out) }
        } else if let o = v as? [String: Any] {
            if let cmd = pick(o, commandKeys) as? String {
                out.append(Found(name: text(pick(o, nameKeys)), command: cmd, group: text(pick(o, groupKeys))))
            } else {
                o.values.forEach { walk($0, into: &out) }
            }
        }
    }

    private static func table(_ t: String) -> [Found]? {
        guard let first = t.components(separatedBy: "\n").first else { return nil }
        let sep = ["\t", ";", ","].max { first.components(separatedBy: $0).count < first.components(separatedBy: $1).count }!
        guard first.contains(sep) else { return nil }
        let rows = split(t, Character(sep))
        guard let header = rows.first?.map({ $0.trimmingCharacters(in: .whitespaces).lowercased() }) else { return nil }
        func col(_ keys: [String]) -> Int? { header.firstIndex { keys.contains($0) } }
        guard let c = col(commandKeys) else { return nil }
        let n = col(nameKeys), g = col(groupKeys)
        func get(_ r: [String], _ i: Int?) -> String { i.flatMap { $0 < r.count ? r[$0] : nil } ?? "" }
        return rows.dropFirst().map { Found(name: get($0, n), command: get($0, c), group: get($0, g)) }
    }

    /// Delimited rows, honouring "quoted" fields that may span lines.
    private static func split(_ t: String, _ sep: Character) -> [[String]] {
        var rows: [[String]] = []
        var row: [String] = []
        var field = ""
        var quoted = false
        let chars = Array(t)
        var i = 0
        while i < chars.count {
            let c = chars[i]
            if c == "\"" && quoted && i + 1 < chars.count && chars[i + 1] == "\"" {
                field.append("\"")
                i += 1
            } else if c == "\"" && !quoted && field.isEmpty {
                quoted = true
            } else if c == "\"" && quoted {
                quoted = false
            } else if c == sep && !quoted {
                row.append(field)
                field = ""
            } else if c == "\r" && !quoted {
                // skip
            } else if c == "\n" && !quoted {
                row.append(field)
                field = ""
                if row.contains(where: { !$0.trimmingCharacters(in: .whitespaces).isEmpty }) { rows.append(row) }
                row = []
            } else {
                field.append(c)
            }
            i += 1
        }
        row.append(field)
        if row.contains(where: { !$0.trimmingCharacters(in: .whitespaces).isEmpty }) { rows.append(row) }
        return rows
    }

    /// "# Name" above multi-line commands; otherwise one per line, "Name: Befehl" etc.
    private static func lines(_ t: String) -> [Found] {
        var out: [Found] = []
        var current: Found?
        for raw in t.components(separatedBy: "\n") {
            let line = raw.replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression)
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("#") && !trimmed.hasPrefix("#!") {
                if let c = current { out.append(c) }
                current = Found(name: String(trimmed.dropFirst()).trimmingCharacters(in: .whitespaces), command: "", group: "")
                continue
            }
            if trimmed.isEmpty {
                if let c = current { out.append(c) }
                current = nil
                continue
            }
            if current != nil {
                if !current!.command.isEmpty { current!.command += "\n" }
                current!.command += line
                continue
            }
            out.append(named(trimmed))
        }
        if let c = current { out.append(c) }
        return out
    }

    private static func named(_ line: String) -> Found {
        let plain: (String) -> Bool = { s in
            let s = s.trimmingCharacters(in: .whitespaces)
            return !s.isEmpty && s.count <= 40 && s.rangeOfCharacter(from: CharacterSet(charactersIn: "$/|><&;=\"'`({[")) == nil
        }
        for sep in ["\t", " | ", " :: ", ": "] {
            if let r = line.range(of: sep) {
                let a = String(line[..<r.lowerBound]), b = String(line[r.upperBound...])
                if plain(a) && !b.trimmingCharacters(in: .whitespaces).isEmpty {
                    return Found(name: a.trimmingCharacters(in: .whitespaces), command: b.trimmingCharacters(in: .whitespaces), group: "")
                }
            }
        }
        return Found(name: "", command: line, group: "")
    }

    private static func guessName(_ cmd: String) -> String {
        let first = cmd.components(separatedBy: "\n").first?.trimmingCharacters(in: .whitespaces) ?? ""
        let words = first.split(separator: " ").filter { $0 != "sudo" }.prefix(3).joined(separator: " ")
        return words.count > 32 ? String(words.prefix(31)) + "…" : words
    }
}
