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
        tv.nativeBackgroundColor = UIColor(red: 0x04 / 255, green: 0x07 / 255, blue: 0x0a / 255, alpha: 1)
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
                    Button(tr("Dateien", "Files"), systemImage: "folder") { files = FilesTarget(host: session.host) }
                    Divider()
                    Button(tr("Neu verbinden", "Reconnect"), systemImage: "arrow.clockwise") { reconnect() }
                    Button(tr("Trennen", "Disconnect"), systemImage: "xmark.circle", role: .destructive) { session.disconnect() }
                    Divider()
                    // tmux on the server keeps what runs alive through a lost
                    // connection; counts from the next connect of this host.
                    Toggle(isOn: Binding(
                        get: { app.usesTmux(session.host) },
                        set: { app.setTmux($0, for: session.host) }
                    )) {
                        Label(tr("In tmux ausführen (übersteht Abbrüche)", "Run in tmux (survives disconnects)"), systemImage: "rectangle.stack")
                    }
                    if app.usesTmux(session.host), session.status == .connected {
                        Button(tr("tmux-Sitzung \(session.tmuxName) beenden", "End tmux session \(session.tmuxName)"), systemImage: "trash", role: .destructive) {
                            session.endTmuxSession()
                        }
                    }
                    Divider()
                    Button(tr("Schrift größer", "Larger text"), systemImage: "textformat.size.larger") { setFont(fontSize + 1) }
                    Button(tr("Schrift kleiner", "Smaller text"), systemImage: "textformat.size.smaller") { setFont(fontSize - 1) }
                    Button(tr("Strg+C senden", "Send Ctrl+C"), systemImage: "stop.circle") { session.send([0x03]) }
                } label: {
                    Label(tr("Mehr", "More"), systemImage: "ellipsis.circle")
                }
            }
        }
        .alert(tr("Passwort für \(session.target.user)@\(session.target.host)", "Password for \(session.target.user)@\(session.target.host)"), isPresented: $askPassword) {
            SecureField(tr("Passwort", "Password"), text: $password)
            Button(tr("Verbinden", "Connect")) {
                session.connect(password: password)
                password = ""
            }
            Button(tr("Abbrechen", "Cancel"), role: .cancel) {}
        } message: {
            Text(tr("Das Passwort wird nicht gespeichert.", "The password is not saved."))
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
        HausStatusleiste(zustand: session.status.zustand, text: statusText, laeuft: session.status.laeuft) {
            switch session.status {
            case .failed, .ended:
                Button(tr("Neu verbinden", "Reconnect")) { reconnect() }
                    .font(.subheadline.weight(.semibold)).tint(Haus.mint).frame(minHeight: 44)
            case .needsPassword:
                Button(tr("Passwort eingeben", "Enter password")) { askPassword = true }
                    .font(.subheadline.weight(.semibold)).tint(Haus.mint).frame(minHeight: 44)
            default: EmptyView()
            }
        }
    }

    private var statusText: String {
        switch session.status {
        case .needsPassword: return tr("Wartet auf Passwort", "Waiting for password")
        case .connecting: return tr("Verbinde …", "Connecting …")
        case .connected:
            return app.usesTmux(session.host) ? tr("Verbunden mit \(session.target.host) · tmux \(session.tmuxName)", "Connected to \(session.target.host) · tmux \(session.tmuxName)") : tr("Verbunden mit \(session.target.host)", "Connected to \(session.target.host)")
        case .reconnecting(let n):
            return app.isActive ? tr("Verbindung unterbrochen – verbinde neu (Versuch \(n))", "Connection lost – reconnecting (attempt \(n))") : tr("Verbindung unterbrochen – verbinde neu, sobald die App vorn ist", "Connection lost – reconnecting once the app is in front")
        case .ended(let s): return s
        case .failed(let s): return s
        }
    }

    private var snippetMenu: some View {
        Menu {
            Section(tr("Meine Snippets", "My snippets")) {
                ForEach(app.vault.snippets) { s in
                    Button(s.name) { run(s.command) }
                }
            }
            ForEach(Library.categories, id: \.self) { cat in
                Menu(tr(cat)) {
                    ForEach(Library.entries.filter { $0.category == cat }, id: \.name) { e in
                        Button(tr(e.name)) { run(e.command) }
                    }
                }
            }
        } label: {
            Label(tr("Snippet einfügen", "Insert snippet"), systemImage: "text.badge.plus")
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

extension TerminalSession.Status {
    var zustand: HausZustand {
        switch self {
        case .connected: return .gruen
        case .failed: return .rot
        case .needsPassword, .reconnecting: return .gelb
        case .connecting, .ended: return .grau
        }
    }

    /// Something is under way by itself.
    var laeuft: Bool {
        switch self {
        case .connecting, .reconnecting: return true
        default: return false
        }
    }

    /// In a word or two, for lists.
    var wort: String {
        switch self {
        case .needsPassword: return tr("wartet auf das Passwort", "waiting for the password")
        case .connecting: return tr("verbindet …", "connecting …")
        case .connected: return tr("verbunden", "connected")
        case .reconnecting: return tr("unterbrochen, verbindet neu …", "interrupted, reconnecting …")
        case .ended: return tr("beendet", "ended")
        case .failed: return tr("nicht verbunden", "not connected")
        }
    }
}
