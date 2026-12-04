import SwiftUI
import UIKit
import SwiftTerm

/// The terminal itself (SwiftTerm), wired to a session.
struct TerminalViewBox: UIViewRepresentable {
    @ObservedObject var session: TerminalSession
    var fontSize: Double
    /// Raised whenever the terminal should take the keyboard again (the screen
    /// came back, a sheet closed, the app was unlocked).
    var focus: Int = 0

    func makeCoordinator() -> Coordinator {
        Coordinator(session: session)
    }

    func makeUIView(context: Context) -> TerminalView {
        // The view lives with the session: coming back to the screen shows what was
        // there, including what arrived meanwhile.
        if let tv = session.terminalView {
            tv.removeFromSuperview()
            tv.terminalDelegate = context.coordinator
            context.coordinator.focus = focus
            return tv
        }
        let tv = KeyboardTerminalView(frame: .zero)
        tv.terminalDelegate = context.coordinator
        tv.font = UIFont.monospacedSystemFont(ofSize: fontSize, weight: .regular)
        tv.nativeBackgroundColor = UIColor(red: 0x12 / 255, green: 0x13 / 255, blue: 0x1b / 255, alpha: 1)
        tv.nativeForegroundColor = UIColor(red: 0xd6 / 255, green: 0xda / 255, blue: 0xe3 / 255, alpha: 1)
        session.attach(tv)
        context.coordinator.focus = focus
        return tv
    }

    func updateUIView(_ tv: TerminalView, context: Context) {
        if tv.font.pointSize != fontSize {
            tv.font = UIFont.monospacedSystemFont(ofSize: fontSize, weight: .regular)
        }
        if context.coordinator.focus != focus {
            context.coordinator.focus = focus
            // After a web page or a sheet had the keyboard, nothing gives it back
            // by itself: without this the terminal showed but took no keys.
            DispatchQueue.main.async {
                if tv.window != nil { _ = tv.becomeFirstResponder() }
            }
        }
    }

    final class Coordinator: NSObject, TerminalViewDelegate {
        let session: TerminalSession
        var focus = 0

        init(session: TerminalSession) {
            self.session = session
        }

        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            let bytes = Array(data)
            Task { @MainActor in self.session.send(bytes) }
        }

        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
            Task { @MainActor in self.session.resize(cols: newCols, rows: newRows) }
        }

        func setTerminalTitle(source: TerminalView, title: String) {
            Task { @MainActor in
                if !title.isEmpty { self.session.title = title }
            }
        }

        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}

        func scrolled(source: TerminalView, position: Double) {}

        func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
            if let url = URL(string: link) {
                UIApplication.shared.open(url)
            }
        }

        func bell(source: TerminalView) {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
        }

        func clipboardCopy(source: TerminalView, content: Data) {
            if let s = String(data: content, encoding: .utf8) {
                UIPasteboard.general.string = s
            }
        }

        func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}

        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    }
}

/// The terminal view, taking the keyboard whenever it gets onto the screen: a
/// hardware keyboard types into whatever is first responder, and after another
/// screen had that role nothing hands it back.
final class KeyboardTerminalView: TerminalView {
    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        DispatchQueue.main.async { [weak self] in
            if self?.window != nil { _ = self?.becomeFirstResponder() }
        }
    }
}

struct TerminalScreen: View {
    @EnvironmentObject var app: AppState
    @ObservedObject var session: TerminalSession
    @State private var password = ""
    @State private var askPassword = false
    @State private var fontSize: Double = 14
    @State private var pending: PendingSnippet?
    @State private var files: FilesTarget?
    @State private var focus = 0

    var body: some View {
        VStack(spacing: 0) {
            statusBar
            TerminalViewBox(session: session, fontSize: fontSize, focus: focus)
                .ignoresSafeArea(.container, edges: .bottom)
        }
        .background(Theme.terminal)
        .navigationTitle(session.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                snippetMenu
                Menu {
                    // The host's files, over a connection of their own: the terminal goes on beside them.
                    Button("Dateien", systemImage: "folder") { files = FilesTarget(host: session.host) }
                    Divider()
                    Button("Neu verbinden", systemImage: "arrow.clockwise") { reconnect() }
                    Button("Trennen", systemImage: "xmark.circle", role: .destructive) { session.disconnect() }
                    Divider()
                    // tmux on the server keeps what runs alive through a lost
                    // connection; counts from the next connect of this host.
                    Toggle(isOn: Binding(
                        get: { app.usesTmux(session.host) },
                        set: { app.setTmux($0, for: session.host) }
                    )) {
                        Label("In tmux ausführen (übersteht Abbrüche)", systemImage: "rectangle.stack")
                    }
                    if app.usesTmux(session.host), session.status == .connected {
                        Button("tmux-Sitzung \(session.tmuxName) beenden", systemImage: "trash", role: .destructive) {
                            session.endTmuxSession()
                        }
                    }
                    Divider()
                    Button("Schrift größer", systemImage: "textformat.size.larger") { setFont(fontSize + 1) }
                    Button("Schrift kleiner", systemImage: "textformat.size.smaller") { setFont(fontSize - 1) }
                    Button("Strg+C senden", systemImage: "stop.circle") { session.send([0x03]) }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
            }
        }
        .alert("Passwort für \(session.target.user)@\(session.target.host)", isPresented: $askPassword) {
            SecureField("Passwort", text: $password)
            Button("Verbinden") {
                session.connect(password: password)
                password = ""
            }
            Button("Abbrechen", role: .cancel) {}
        } message: {
            Text("Das Passwort wird nicht gespeichert.")
        }
        .sheet(item: $pending) { p in PlaceholderSheet(pending: p) }
        .fullScreenCover(item: $files) { t in FilesScreen(target: t) }
        // A reconnect that has nothing to sign in with asks, as the first connect does.
        .onChange(of: session.status) { _, s in
            if s == .needsPassword { askPassword = true }
        }
        // Whatever had the keyboard is gone: back to the terminal.
        .onChange(of: app.inputLocked) { _, locked in if !locked { focus += 1 } }
        .onChange(of: app.isActive) { _, active in if active { focus += 1 } }
        .onChange(of: askPassword) { _, shown in if !shown { focus += 1 } }
        .onChange(of: pending == nil) { _, gone in if gone { focus += 1 } }
        .onChange(of: files == nil) { _, gone in if gone { focus += 1 } }
        .onAppear {
            focus += 1
            fontSize = app.vault.terminalFontSize > 7 ? app.vault.terminalFontSize : 14
            if session.status == .needsPassword {
                askPassword = true
            } else if session.status == .connecting && !started && !session.isStarted {
                started = true
                session.connect(password: session.host.password.isEmpty ? nil : session.host.password)
            }
        }
    }

    @State private var started = false

    private var statusBar: some View {
        HStack(spacing: 8) {
            Circle().fill(statusColor).frame(width: 8, height: 8)
            Text(statusText).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            Spacer()
            if case .failed = session.status {
                Button("Neu verbinden") { reconnect() }.font(.caption)
            } else if case .ended = session.status {
                Button("Neu verbinden") { reconnect() }.font(.caption)
            } else if case .reconnecting = session.status {
                ProgressView().controlSize(.small)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(Theme.background)
    }

    // SwiftTerm hat einen eigenen Typ `Color`, daher ausdrücklich SwiftUI.
    private var statusColor: SwiftUI.Color {
        switch session.status {
        case .connected: return Theme.accent
        case .failed: return Theme.danger
        case .connecting, .needsPassword, .reconnecting: return Theme.warn
        case .ended: return .gray
        }
    }

    private var statusText: String {
        switch session.status {
        case .needsPassword: return "Wartet auf Passwort"
        case .connecting: return "Verbinde …"
        case .connected:
            return app.usesTmux(session.host) ? "Verbunden mit \(session.target.host) · tmux \(session.tmuxName)" : "Verbunden mit \(session.target.host)"
        case .reconnecting(let n):
            return app.isActive ? "Verbindung unterbrochen – verbinde neu (Versuch \(n))" : "Verbindung unterbrochen – verbinde neu, sobald die App vorn ist"
        case .ended(let s): return s
        case .failed(let s): return s
        }
    }

    private var snippetMenu: some View {
        Menu {
            Section("Meine Snippets") {
                ForEach(app.vault.snippets) { s in
                    Button(s.name) { run(s.command) }
                }
            }
            ForEach(Library.categories, id: \.self) { cat in
                Menu(cat) {
                    ForEach(Library.entries.filter { $0.category == cat }, id: \.name) { e in
                        Button(e.name) { run(e.command) }
                    }
                }
            }
        } label: {
            Image(systemName: "text.badge.plus")
        }
    }

    /// Runs a snippet; asks for its {{placeholders}} first.
    private func run(_ command: String) {
        if Placeholders.names(in: command).isEmpty {
            session.send(text: command + "\r")
        } else {
            let s = session
            pending = PendingSnippet(command: command) { s.send(text: $0 + "\r") }
        }
    }

    private func reconnect() {
        if session.target.key == nil && session.host.password.isEmpty {
            askPassword = true
        } else if session.target.key == nil {
            session.connect(password: session.host.password)
        } else {
            session.connect()
        }
        focus += 1
    }

    private func setFont(_ size: Double) {
        fontSize = min(max(size, 9), 28)
        app.vault.terminalFontSize = fontSize
        app.save()
    }
}
