import RDKern
import SwiftUI

// RustDesk inside the app: the peer's screen, mouse and keyboard, without the RustDesk
// app. The connection itself is the Rust core the Windows/Mac app uses (vendor/rd_core),
// reached through ios/rdkern and the package ios/vendor/RDKern.

/// What a RustDesk screen connects to.
struct RustDeskTarget: Identifiable {
    let id = UUID()
    let title: String
    /// The peer's RustDesk ID, or its address for a direct connection.
    let peer: String
    /// The stored password; empty = the screen asks.
    let password: String
    /// The server settings (rendezvous server, relay, key) as the vault keeps them.
    let server: [String: String]
    /// Instead of a peer: a moving test pattern of this size and rate, to try the
    /// display with (the simulator's preview).
    var pattern: (width: Int, height: Int, fps: Int)? = nil
    /// The host it belongs to (for the files of the peer).
    var host: Host? = nil

    /// The target for a host, or nil with the reason when something is missing.
    static func make(for h: Host, server: [String: String], sshConfig: String) -> (target: RustDeskTarget?, missing: String?) {
        let id = h.rustdeskId.filter { !$0.isWhitespace }
        let typed = h.address.trimmingCharacters(in: .whitespaces)
        let peer = id.isEmpty ? (SSHConfig.resolve(typed, in: sshConfig).hostName ?? typed) : id
        guard !peer.isEmpty else { return (nil, "Für RustDesk fehlt die RustDesk-ID oder die Adresse am Host.") }
        return (RustDeskTarget(title: "\(h.displayName) · RustDesk", peer: peer, password: h.rustdeskPassword, server: server, host: h), nil)
    }
}

/// What RustDesk peers handed this device after a 2FA login with "Diesem Gerät künftig
/// vertrauen": shown at the next login, it spares the code. One per peer ID, in the
/// keychain of this device only – never synced, never in a backup of another device.
enum RustDeskTrust {
    private static let service = "RemotesCommander.rustdeskTrust"

    private static func query(_ peer: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: peer]
    }

    static func kept(for peer: String) -> String? {
        var q = query(peer)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func keep(_ token: String, for peer: String) {
        SecItemDelete(query(peer) as CFDictionary)
        var item = query(peer)
        item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        item[kSecValueData as String] = Data(token.utf8)
        SecItemAdd(item as CFDictionary, nil)
    }
}

@MainActor
final class RustDeskModel: ObservableObject {
    /// The remote picture's size in its pixels; zero until the first picture is there.
    @Published var picture: CGSize = .zero
    /// What the peer's pointer looks like (text cursor, hand, …), and its number.
    @Published var cursor: RemoteCursor = .arrow
    private var cursorNumber: UInt64 = 0
    @Published var status: RustDeskLink.Status = .connecting
    @Published var text = "Verbindet …"
    @Published var stats = ""
    /// Pictures put on screen in the last second.
    @Published var shownRate = 0
    @Published var peer = ""
    @Published var displayCount = 0
    @Published var currentDisplay = 0

    let target: RustDeskTarget
    /// Brings the pictures to the screen, past SwiftUI (RemoteSurface.swift).
    let feed = FrameFeed()
    let pad = PointerPad()
    /// Two fingers zoom and move the picture.
    let zoom = SurfaceZoom()
    private(set) var link: RustDeskLink?
    /// The shown display's place among the peer's displays, and its size.
    private(set) var display = (x: 0, y: 0, width: 0, height: 0)
    private var pump: Task<Void, Never>?
    private var ticks = 0

    init(target: RustDeskTarget) {
        self.target = target
        start()
    }

    /// (Re)starts the connection from the beginning.
    func start() {
        stop()
        picture = .zero
        cursor = .arrow
        cursorNumber = 0
        status = .connecting
        text = "Verbindet …"
        if let p = target.pattern {
            link = RustDeskLink.pattern(width: p.width, height: p.height, fps: p.fps)
        } else {
            link = RustDeskLink(
                rendezvous: target.server["custom-rendezvous-server"] ?? "",
                relay: target.server["relay-server"] ?? "",
                key: target.server["key"] ?? "",
                peer: target.peer,
                password: target.password,
                name: UIDevice.current.name,
                deviceID: Self.deviceID(),
                trust: RustDeskTrust.kept(for: target.peer) ?? ""
            )
        }
        guard let link else {
            status = .failed
            text = "Die Verbindung ließ sich nicht starten."
            return
        }
        // The pictures: a thread of the feed waits for each one and puts it on screen.
        feed.start(FrameFeed.Source(
            wait: { link.waitFrame(after: $0, timeoutMs: $1) },
            info: { link.frameInfo() },
            copy: { link.copyFrame(into: $0) },
            bgra: true
        )) { [weak self] size in
            self?.picture = size
        }
        // Everything else is asked a few times a second.
        pump = Task { [weak self] in
            while !Task.isCancelled {
                self?.tick()
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop() {
        pump?.cancel()
        pump = nil
        feed.stop()
        link?.close()
        link = nil
    }

    /// Looks what the link has new besides pictures: its status, the display, the
    /// peer's clipboard.
    private func tick() {
        guard let link else { return }
        let (s, t) = link.status()
        if s != status { status = s }
        if t != text { text = t }
        guard s == .connected else { return }
        // The peer was told to trust this device: what it handed over is kept for next time.
        if let token = link.takeTrust() { RustDeskTrust.keep(token, for: target.peer) }
        display = link.display()
        if let (n, c) = link.cursor(after: cursorNumber) {
            cursorNumber = n
            cursor = c
        }
        ticks += 1
        if ticks % 5 == 0 {
            let st = link.stats()
            if st != stats { stats = st }
            let rate = feed.shownPerSecond
            if rate != shownRate { shownRate = rate }
            let d = link.displays()
            if d.count != displayCount { displayCount = d.count }
            if d.current != currentDisplay { currentDisplay = d.current }
            if peer.isEmpty { peer = link.peer() }
            if let clip = link.takeClipboard() { UIPasteboard.general.string = clip }
        }
    }

    /// This device's id towards RustDesk peers: random once, then kept, so a peer that
    /// was told to trust it (after a 2FA sign-in) recognises it again.
    private static func deviceID() -> Data {
        let key = "rc.rustdeskDeviceID"
        if let d = UserDefaults.standard.data(forKey: key), d.count == 32 { return d }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else { return Data() }
        let d = Data(bytes)
        UserDefaults.standard.set(d, forKey: key)
        return d
    }

    /// What the fingers did goes to the peer. Positions come in pixels of the shown
    /// picture and go out in the peer's coordinates (the display's place among its
    /// displays, and its size).
    func send(_ event: PointerEvent) {
        guard let link else { return }
        func place(_ x: Int, _ y: Int) -> (Int, Int) {
            let w = display.width > 0 ? CGFloat(display.width) : picture.width
            let h = display.height > 0 ? CGFloat(display.height) : picture.height
            return (display.x + Int((CGFloat(x) / max(picture.width, 1) * w).rounded()),
                    display.y + Int((CGFloat(y) / max(picture.height, 1) * h).rounded()))
        }
        switch event {
        case .move(let x, let y):
            let (px, py) = place(x, y)
            link.mouse(.move, x: px, y: py)
        case .down(let button, let x, let y):
            let (px, py) = place(x, y)
            link.mouse(.move, x: px, y: py)
            link.mouse(.down, button: button == .left ? .left : .right, x: px, y: py)
        case .up(let button, let x, let y):
            let (px, py) = place(x, y)
            link.mouse(.up, button: button == .left ? .left : .right, x: px, y: py)
        case .wheel(let steps):
            link.wheel(dx: 0, dy: steps)
        }
    }
}

struct RustDeskScreen: View {
    let target: RustDeskTarget
    /// One side of a workspace: that screen has the button to close, this one doesn't.
    let embedded: Bool
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: RustDeskModel
    @State private var typing = ""
    /// The part of `typing` the other side already has.
    @State private var typed = ""
    @FocusState private var keyboard: Bool
    @State private var scrollMode = false
    /// The fingers move a pointer (like a trackpad) instead of clicking where they are.
    @AppStorage("rc.zeigermodus") private var pointerMode = true
    @State private var password = ""
    @State private var code = ""
    @State private var trust = true
    /// The peer's files (a file session of its own, RustDeskFiles.swift).
    @State private var files: FilesTarget?

    init(target: RustDeskTarget, embedded: Bool = false) {
        self.target = target
        self.embedded = embedded
        _model = StateObject(wrappedValue: RustDeskModel(target: target))
    }

    var body: some View {
        NavigationStack {
            GeometryReader { geo in
                ZStack {
                    Color.black.ignoresSafeArea()
                    content(in: geo.size)
                    // The on-screen keyboard types into this field; what is typed goes over.
                    TextField("", text: $typing)
                        .focused($keyboard)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .opacity(0.01)
                        .frame(width: 1, height: 1)
                        .onChange(of: typing) { _, new in
                            // Compared with what the other side has, not with the last
                            // keystroke: dictation and suggestions rewrite earlier words.
                            let steps = TypedText.steps(from: typed, to: new)
                            for _ in 0..<steps.backspaces { model.link?.press(.backspace) }
                            if !steps.text.isEmpty { model.link?.type(steps.text) }
                            typed = new
                            if TypedText.startsAfresh(new) {
                                typed = TypedText.rest
                                typing = TypedText.rest
                            }
                        }
                        .onSubmit {
                            model.link?.press(.enter)
                            keyboard = true
                        }
                }
            }
            .navigationTitle(target.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if !embedded {
                    ToolbarItem(placement: .topBarLeading) {
                        Button("Schließen") {
                            model.stop()
                            dismiss()
                        }
                    }
                }
                ToolbarItemGroup(placement: .topBarTrailing) {
                    if model.status == .connected {
                        Button {
                            pointerMode.toggle()
                        } label: {
                            Image(systemName: pointerMode ? "cursorarrow" : "hand.tap")
                        }
                        Button {
                            scrollMode.toggle()
                        } label: {
                            Image(systemName: scrollMode ? "scroll.fill" : "scroll")
                        }
                        Menu {
                            Button("Esc") { model.link?.press(.escape) }
                            Button("Tab") { model.link?.press(.tab) }
                            Button("Strg+Alt+Entf") { model.link?.ctrlAltDel() }
                            Button("Zwischenablage senden") {
                                if let t = UIPasteboard.general.string { model.link?.sendClipboard(t) }
                            }
                            if model.displayCount > 1 {
                                Divider()
                                ForEach(0..<model.displayCount, id: \.self) { i in
                                    Button {
                                        model.link?.switchDisplay(i)
                                    } label: {
                                        Label("Bildschirm \(i + 1)", systemImage: i == model.currentDisplay ? "checkmark" : "display")
                                    }
                                }
                            }
                            Divider()
                            Button("Ganzes Bild zeigen", systemImage: "arrow.down.right.and.arrow.up.left") { model.zoom.reset() }
                            Button("Neu verbinden", systemImage: "arrow.clockwise") { model.start() }
                            Section(pointerMode
                                ? "Steuerung: Mauszeiger. Finger bewegen = Zeiger, tippen = Klick, halten = Rechtsklick, halten und ziehen = Ziehen."
                                : "Steuerung: Berührung. Tippen klickt dort, wo der Finger ist.") {}
                            Section("Zwei Finger: auseinanderziehen vergrößert, zusammenschieben verkleinert, gemeinsam schieben verschiebt das Bild.") {}
                            if !info.isEmpty {
                                Section(info) {}
                            }
                        } label: {
                            Image(systemName: KeysSymbol.of(model.peer))
                        }
                        Button {
                            typed = TypedText.rest
                            typing = TypedText.rest
                            keyboard.toggle()
                        } label: {
                            Image(systemName: "keyboard")
                        }
                        if let h = target.host {
                            // The peer's files: fetch them here, send files there.
                            Button {
                                files = FilesTarget(host: h, kind: .rustdesk, rustdesk: target)
                            } label: {
                                Image(systemName: "folder")
                            }
                        }
                    }
                }
            }
        }
        // A sheet, not a cover: the screen behind stays (a cover would end its session).
        .sheet(item: $files) { t in
            FilesScreen(target: t)
        }
        .onDisappear { model.stop() }
    }

    @ViewBuilder
    private func content(in size: CGSize) -> some View {
        switch model.status {
        case .connected:
            if model.picture != .zero {
                RemoteSurface(feed: model.feed, picture: model.picture, pointerMode: pointerMode, scrollMode: scrollMode, pad: model.pad, zoom: model.zoom, cursor: model.cursor) {
                    model.send($0)
                }
                .overlay(alignment: .bottom) {
                    // With the test pattern: what arrives and what gets on screen.
                    if target.pattern != nil {
                        Text(info).font(.system(.footnote, design: .monospaced)).padding(8)
                            .background(.black.opacity(0.7), in: RoundedRectangle(cornerRadius: 8)).padding(.bottom, 12)
                    }
                }
            } else if RustDeskLink.hasVideo {
                waiting("Verbunden, warte auf das Bild …")
            } else {
                note(symbol: "eye.slash", title: "Verbunden – ohne Bild", text: "Diese Fassung der App wurde ohne Bilddecoder gebaut.")
            }
        case .connecting:
            waiting(model.text)
        case .needPassword:
            ask(title: "Passwort der Gegenstelle", text: "Das Passwort, das RustDesk auf \(target.peer) zeigt oder fest hinterlegt hat. Es wird nicht gespeichert.") {
                SecureField("Passwort", text: $password)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { sendPassword() }
                Button("Anmelden") { sendPassword() }
                    .buttonStyle(.borderedProminent)
                    .disabled(password.isEmpty)
            }
        case .need2fa, .need2faAgain:
            // The ID is in the title: it is what the entry in the authenticator app is found by.
            ask(title: "Zwei-Faktor-Code für RustDesk-ID \(target.peer)",
                text: model.status == .need2faAgain
                    ? "Der Code war nicht richtig. Bitte den aktuellen Code aus der Authenticator-App eingeben – den Eintrag zur RustDesk-ID \(target.peer) (\(hostName))."
                    : "Die Gegenstelle verlangt den Code aus der Authenticator-App: den Eintrag zur RustDesk-ID \(target.peer) (\(hostName)).") {
                TextField("Code", text: $code)
                    .keyboardType(.numberPad)
                    .textFieldStyle(.roundedBorder)
                Toggle("Diesem Gerät künftig vertrauen", isOn: $trust)
                Text("Die Gegenstelle fragt dann so lange nicht mehr nach dem Code, wie dort eingestellt ist. Gilt bei Anmeldung mit dem festen Passwort.")
                    .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                Button("Bestätigen") {
                    model.link?.submit(code: code, trust: trust)
                    code = ""
                }
                .buttonStyle(.borderedProminent)
                .disabled(code.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        case .failed, .closed:
            VStack(spacing: 14) {
                note(symbol: "exclamationmark.triangle", title: model.status == .failed ? "Die Verbindung kam nicht zustande" : "Die Verbindung ist beendet", text: model.text)
                    .frame(maxHeight: 200)
                Button("Neu verbinden") { model.start() }
                    .buttonStyle(.borderedProminent)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// The host's name without the " · RustDesk" the title carries.
    private var hostName: String {
        target.title.replacingOccurrences(of: " · RustDesk", with: "")
    }

    /// What the menu says about the session: who, and how the picture runs.
    private var info: String {
        var lines: [String] = []
        if !model.peer.isEmpty { lines.append(model.peer) }
        var rate = model.stats
        if model.picture != .zero {
            rate += (rate.isEmpty ? "" : " · ") + "gezeigt \(model.shownRate)/s · \(Int(model.picture.width)) × \(Int(model.picture.height))"
        }
        if !rate.isEmpty { lines.append(rate) }
        return lines.joined(separator: "\n")
    }

    private func sendPassword() {
        guard !password.isEmpty else { return }
        model.link?.submit(password: password)
        password = ""
    }

    private func waiting(_ text: String) -> some View {
        VStack(spacing: 12) {
            ProgressView()
            Text(text).multilineTextAlignment(.center).foregroundStyle(.secondary)
        }
        .padding()
    }

    private func note(symbol: String, title: String, text: String) -> some View {
        VStack(spacing: 10) {
            Image(systemName: symbol).font(.largeTitle).foregroundStyle(.orange)
            Text(title).font(.headline)
            Text(text).font(.subheadline).multilineTextAlignment(.center).foregroundStyle(.secondary)
        }
        .padding(24)
    }

    private func ask<Fields: View>(title: String, text: String, @ViewBuilder fields: () -> Fields) -> some View {
        VStack(spacing: 12) {
            Image(systemName: "lock.shield").font(.largeTitle).foregroundStyle(Theme.accent)
            Text(title).font(.headline)
            Text(text).font(.subheadline).multilineTextAlignment(.center).foregroundStyle(.secondary)
            fields()
        }
        .frame(maxWidth: 360)
        .padding(24)
    }
}
