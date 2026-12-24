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

    /// The way labels a line's "what" can start with, in both languages.
    static let wayLabels = ["Erste Adresse", "Zweite Adresse", "Adresse", "First address", "Second address", "Address"]

    /// The line that says which way the app takes, in either language.
    static func isRoute(_ l: CheckLine) -> Bool {
        l.what == "Weg der App" || l.what == "Route taken by the app"
    }

    static func way(of what: String) -> String? {
        wayLabels.first { what == $0 || what.hasPrefix($0 + " ·") }
    }

    static func of(_ lines: [CheckLine]) -> CheckVerdict {
        // The way a connection takes ("Weg der App": "Erste Adresse: pve").
        let taken = lines.first { isRoute($0) && $0.mark == .info }
            .flatMap { way(of: String($0.detail.split(separator: ":").first ?? "")) }
        func line(_ l: CheckLine) -> String { "\(l.what): \(l.detail)" }
        let fails = lines.filter { $0.mark == .fail }
        // A silent second way is no failure as long as the other one is taken.
        func elsewhere(_ l: CheckLine) -> Bool {
            guard let taken, let w = way(of: l.what) else { return false }
            return w != taken
        }
        let serious = fails.filter { !elsewhere($0) }
        let named = serious.filter { !isRoute($0) }
        if let first = named.first ?? serious.first {
            let more = named.count - 1
            return CheckVerdict(mark: .fail, text: more > 0 ? tr("\(line(first)) (und \(more) weitere)", "\(line(first)) (and \(more) more)") : line(first))
        }
        if let first = fails.first {
            return CheckVerdict(mark: .warn, text: tr("\(line(first)) – nur ein Ausweichweg, die App nimmt den anderen", "\(line(first)) – only a fallback route, the app uses the other one"))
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
        if names.isEmpty { return CheckVerdict(mark: .info, text: tr("Nichts mit eigenem Port zu prüfen", "Nothing with its own port to check")) }
        return CheckVerdict(mark: .ok, text: names.joined(separator: ", "))
    }
}

extension CheckVerdict {
    /// Worth a look, too, when the connection is fine but the machine wants a hand.
    func with(_ upkeep: Upkeep?) -> CheckVerdict {
        mark == .ok && upkeep?.wantsAttention == true ? CheckVerdict(mark: .warn, text: text) : self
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
        if ok > 0 { parts.append(tr("\(ok) in Ordnung", "\(ok) OK")) }
        if warn > 0 { parts.append(tr("\(warn) mit Hinweis", "\(warn) with a note")) }
        if fail > 0 { parts.append(tr("\(fail) nicht in Ordnung", "\(fail) not OK")) }
        if nothing > 0 { parts.append(tr("\(nothing) ohne prüfbaren Port", "\(nothing) without a port to check")) }
        if running > 0 { parts.append(tr("\(running) in Arbeit", "\(running) in progress")) }
        return parts.joined(separator: " · ")
    }
}
