import SwiftUI

/// `{{Name}}` placeholders in snippets, as in the Windows/Mac app: each name is asked
/// once before the snippet runs (spaces inside the braces don't matter), then filled in.
enum Placeholders {
    static func names(in command: String) -> [String] {
        var out: [String] = []
        var rest = command[...]
        while let open = rest.range(of: "{{") {
            let after = rest[open.upperBound...]
            guard let close = after.range(of: "}}") else { break }
            let name = after[..<close.lowerBound].trimmingCharacters(in: .whitespaces)
            if isName(name) && !out.contains(name) { out.append(name) }
            rest = after[close.upperBound...]
        }
        return out
    }

    /// A placeholder name, not a Go template as in `docker ps --format "{{.Names}}"` or
    /// `{{if .State.Health}}`: begins with a letter, only letters, digits, spaces, `_`, `-`,
    /// and is no template keyword (as in the Windows/Mac app).
    static func isName(_ name: String) -> Bool {
        let keywords: Set<String> = ["if", "else", "end", "range", "with", "define", "template", "block"]
        guard let first = name.first, first.isLetter else { return false }
        guard name.allSatisfy({ $0.isLetter || $0.isNumber || $0 == " " || $0 == "_" || $0 == "-" }) else { return false }
        return !keywords.contains(String(name.split(separator: " ").first ?? ""))
    }

    static func fill(_ command: String, _ values: [String: String]) -> String {
        var out = ""
        var rest = command[...]
        while let open = rest.range(of: "{{") {
            let after = rest[open.upperBound...]
            guard let close = after.range(of: "}}") else { break }
            let name = after[..<close.lowerBound].trimmingCharacters(in: .whitespaces)
            out += rest[..<open.lowerBound]
            if let v = values[name] {
                out += v
            } else {
                out += rest[open.lowerBound..<close.upperBound]
            }
            rest = after[close.upperBound...]
        }
        out += rest
        return out
    }
}

/// A snippet waiting for its placeholders.
struct PendingSnippet: Identifiable {
    let id = UUID()
    let command: String
    let run: @MainActor (String) -> Void
}

/// Asks for the placeholders, shows the finished command, then runs it.
struct PlaceholderSheet: View {
    let pending: PendingSnippet
    @Environment(\.dismiss) private var dismiss
    @State private var values: [String: String] = [:]

    var body: some View {
        let names = Placeholders.names(in: pending.command)
        NavigationStack {
            HausFormular {
                Section(tr("Befehl", "Command")) {
                    Text(Placeholders.fill(pending.command, values))
                        .font(.footnote.monospaced())
                        .foregroundStyle(Haus.leise)
                }
                Section(tr("Werte", "Values")) {
                    ForEach(names, id: \.self) { name in
                        TextField(name, text: Binding(get: { values[name] ?? "" }, set: { values[name] = $0 }), prompt: Text(verbatim: "")).beschriftet(name)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                    }
                }
            }
            .navigationTitle(tr("Werte für das Snippet", "Values for the snippet"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button(tr("Ausführen", "Run")) {
                        pending.run(Placeholders.fill(pending.command, values))
                        dismiss()
                    }
                }
            }
        }
    }
}
