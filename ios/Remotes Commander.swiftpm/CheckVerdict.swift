import Foundation

// One line of "Verbindung prüfen" and what a whole report comes to ("Alle prüfen").
// Nothing but text and rules in here, so it can be checked on its own
// (werkzeuge/zeiger-harness). The same rules as the PC's and the Mac's (src/check.rs).

struct CheckLine: Identifiable, Equatable, Sendable {
    enum Mark: Sendable { case ok, warn, fail, info }

    let id = UUID()
    let mark: Mark
    let what: String
    let detail: String

    static func == (a: CheckLine, b: CheckLine) -> Bool {
        a.mark == b.mark && a.what == b.what && a.detail == b.detail
    }
}

/// A finished report in one line.
///
/// ok: everything set up for the host answers. warn: a connection would come about, but
/// something is worth a look (the second address is silent). fail: something set up for
/// the host doesn't answer on the way the app takes, or no way answers at all. info:
/// nothing with a port of its own to check.
struct CheckVerdict: Equatable, Sendable {
    let mark: CheckLine.Mark
    let text: String

    /// The way labels a line's "what" can start with.
    static let wayLabels = ["Erste Adresse", "Zweite Adresse", "Adresse"]

    static func way(of what: String) -> String? {
        wayLabels.first { what == $0 || what.hasPrefix($0 + " ·") }
    }

    static func of(_ lines: [CheckLine]) -> CheckVerdict {
        // The way a connection takes ("Weg der App": "Erste Adresse: pve").
        let taken = lines.first { $0.what == "Weg der App" && $0.mark == .info }
            .flatMap { way(of: String($0.detail.split(separator: ":").first ?? "")) }
        func line(_ l: CheckLine) -> String { "\(l.what): \(l.detail)" }
        let fails = lines.filter { $0.mark == .fail }
        // A silent second way is no failure as long as the other one is taken.
        func elsewhere(_ l: CheckLine) -> Bool {
            guard let taken, let w = way(of: l.what) else { return false }
            return w != taken
        }
        let serious = fails.filter { !elsewhere($0) }
        let named = serious.filter { $0.what != "Weg der App" }
        if let first = named.first ?? serious.first {
            let more = named.count - 1
            return CheckVerdict(mark: .fail, text: more > 0 ? "\(line(first)) (und \(more) weitere)" : line(first))
        }
        if let first = fails.first {
            return CheckVerdict(mark: .warn, text: "\(line(first)) – nur ein Ausweichweg, die App nimmt den anderen")
        }
        if let first = lines.first(where: { $0.mark == .warn }) {
            return CheckVerdict(mark: .warn, text: line(first))
        }
        var names: [String] = []
        for l in lines where l.mark == .ok {
            var name = l.what
            if let r = l.what.range(of: " · "), way(of: String(l.what[..<r.lowerBound])) != nil {
                name = String(l.what[r.upperBound...])
            }
            if !names.contains(name) { names.append(name) }
        }
        if names.isEmpty { return CheckVerdict(mark: .info, text: "Nichts mit eigenem Port zu prüfen") }
        return CheckVerdict(mark: .ok, text: names.joined(separator: ", "))
    }
}

/// How many hosts of "Alle prüfen" are in order, have something to look at, …
struct CheckCounts: Equatable, Sendable {
    var ok = 0
    var warn = 0
    var fail = 0
    var nothing = 0
    var running = 0

    mutating func add(_ mark: CheckLine.Mark) {
        switch mark {
        case .ok: ok += 1
        case .warn: warn += 1
        case .fail: fail += 1
        case .info: nothing += 1
        }
    }

    /// "7 in Ordnung · 2 mit Hinweis · 1 nicht in Ordnung".
    var text: String {
        var parts: [String] = []
        if ok > 0 { parts.append("\(ok) in Ordnung") }
        if warn > 0 { parts.append("\(warn) mit Hinweis") }
        if fail > 0 { parts.append("\(fail) nicht in Ordnung") }
        if nothing > 0 { parts.append("\(nothing) ohne prüfbaren Port") }
        if running > 0 { parts.append("\(running) in Arbeit") }
        return parts.joined(separator: " · ")
    }
}
