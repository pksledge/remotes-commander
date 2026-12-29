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
        guard !peer.isEmpty else { return (nil, tr("Für RustDesk fehlt die RustDesk-ID oder die Adresse am Host.", "The host is missing the RustDesk ID or the address for RustDesk.")) }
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
    @Published var text = tr("Verbindet …", "Connecting …")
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
    /// What happens when the other end can't be checked (RustDeskProof.swift).
    private var unproven = Unproven.ask
    private var asking = false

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
        text = tr("Verbindet …", "Connecting …")
        let key = target.server["key"] ?? ""
        unproven = (AppState.current?.vault.safety ?? Safety()).unproven(keySet: !key.isEmpty)
        asking = false
        if let p = target.pattern {
            link = RustDeskLink.pattern(width: p.width, height: p.height, fps: p.fps)
        } else {
            link = RustDeskLink(
                rendezvous: target.server["custom-rendezvous-server"] ?? "",
                relay: target.server["relay-server"] ?? "",
                key: key,
                peer: target.peer,
                password: target.password,
                name: UIDevice.current.name,
                deviceID: Self.deviceID(),
                trust: RustDeskTrust.kept(for: target.peer) ?? ""
            )
        }
        guard let link else {
            status = .failed
            text = tr("Die Verbindung ließ sich nicht starten.", "The connection could not be started.")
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
        if link.waitsUnproven, s != .failed, s != .closed { return settle(link) }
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

    /// The other end could not be checked, and the link waits: goes on, asks or stops, as set.
    private func settle(_ link: RustDeskLink) {
        guard !asking else { return }
        switch unproven {
        case .allow: link.goOn()
        case .abort: refuse()
        case .ask:
            asking = true
            Task { [weak self] in
                let yes = await RustDeskProof.ask(self?.target.peer ?? "")
                guard let self, self.link === link else { return }
                self.asking = false
                // Also for the link's own next tries.
                if yes { self.unproven = .allow } else { self.refuse() }
            }
        }
    }

    private func refuse() {
        stop()
        status = .failed
        text = RustDeskProof.refusal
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
                        Button(tr("Schließen", "Close")) {
                            model.stop()
                            dismiss()
                        }
                    }
                }
                ToolbarItemGroup(placement: .topBarTrailing) {
                    if model.status == .connected {
                        PointerModeButton(on: $pointerMode)
                        ScrollModeButton(on: $scrollMode)
                        Menu {
                            Button("Esc") { model.link?.press(.escape) }
                            Button("Tab") { model.link?.press(.tab) }
                            Button(tr("Strg+Alt+Entf", "Ctrl+Alt+Del")) { model.link?.ctrlAltDel() }
                            Button(tr("Zwischenablage senden", "Send clipboard")) {
                                if let t = UIPasteboard.general.string { model.link?.sendClipboard(t) }
                            }
                            if model.displayCount > 1 {
                                Divider()
                                ForEach(0..<model.displayCount, id: \.self) { i in
                                    Button {
                                        model.link?.switchDisplay(i)
                                    } label: {
                                        Label(tr("Bildschirm \(i + 1)", "Screen \(i + 1)"), systemImage: i == model.currentDisplay ? "checkmark" : "display")
                                    }
                                }
                            }
                            Divider()
                            Button(tr("Ganzes Bild zeigen", "Show whole picture"), systemImage: "arrow.down.right.and.arrow.up.left") { model.zoom.reset() }
                            Button(tr("Neu verbinden", "Reconnect"), systemImage: "arrow.clockwise") { model.start() }
                            PointerHelp(pointerMode: pointerMode)
                            if !info.isEmpty {
                                Section(info) {}
                            }
                        } label: {
                            Label(tr("Tasten und mehr", "Keys and more"), systemImage: KeysSymbol.of(model.peer))
                        }
                        Button {
                            typed = TypedText.rest
                            typing = TypedText.rest
                            keyboard.toggle()
                        } label: {
                            Label(tr("Tastatur", "Keyboard"), systemImage: "keyboard")
                        }
                        if let h = target.host {
                            // The peer's files: fetch them here, send files there.
                            Button {
                                files = FilesTarget(host: h, kind: .rustdesk, rustdesk: target)
                            } label: {
                                Label(tr("Dateien", "Files"), systemImage: "folder")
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
                        Text(info).font(.footnote.monospaced()).padding(8)
                            .background(Haus.karte, in: RoundedRectangle(cornerRadius: 10)).padding(.bottom, 12)
                    }
                }
            } else if RustDeskLink.hasVideo {
                HausWarten(text: tr("Verbunden, warte auf das Bild …", "Connected, waiting for the image …"))
            } else {
                HausHinweis(zustand: .gelb, symbol: "eye.slash", titel: tr("Verbunden – ohne Bild", "Connected – without a picture"), text: tr("Diese Fassung der App wurde ohne Bilddecoder gebaut.", "This version of the app was built without a video decoder."))
            }
        case .connecting:
            HausWarten(text: model.text)
        case .needPassword:
            ask(title: tr("Passwort der Gegenstelle", "Password of the remote peer"), text: tr("Das Passwort, das RustDesk auf \(target.peer) zeigt oder fest hinterlegt hat. Es wird nicht gespeichert.", "The password RustDesk shows on \(target.peer) or has permanently set. It is not saved.")) {
                SecureField(tr("Passwort", "Password"), text: $password, prompt: Text(verbatim: ""))
                    .hausFeld()
                .beschriftet(tr("Passwort", "Password"))
                    .onSubmit { sendPassword() }
                Button(tr("Anmelden", "Sign in")) { sendPassword() }
                    .buttonStyle(.haupt)
                    .disabled(password.isEmpty)
            }
        case .need2fa, .need2faAgain:
            // The ID is in the title: it is what the entry in the authenticator app is found by.
            ask(title: tr("Zwei-Faktor-Code für RustDesk-ID \(target.peer)", "Two-factor code for RustDesk ID \(target.peer)"),
                text: model.status == .need2faAgain
                    ? tr("Der Code war nicht richtig. Bitte den aktuellen Code aus der Authenticator-App eingeben – den Eintrag zur RustDesk-ID \(target.peer) (\(hostName)).", "The code was not correct. Please enter the current code from the authenticator app – the entry for RustDesk ID \(target.peer) (\(hostName)).")
                    : tr("Die Gegenstelle verlangt den Code aus der Authenticator-App: den Eintrag zur RustDesk-ID \(target.peer) (\(hostName)).", "The remote peer asks for the code from the authenticator app: the entry for RustDesk ID \(target.peer) (\(hostName)).")) {
                TextField("Code", text: $code, prompt: Text(verbatim: ""))
                    .keyboardType(.numberPad)
                    .hausFeld()
                .beschriftet("Code")
                Toggle(tr("Diesem Gerät künftig vertrauen", "Trust this device from now on"), isOn: $trust)
                Text(tr("Die Gegenstelle fragt dann so lange nicht mehr nach dem Code, wie dort eingestellt ist. Gilt bei Anmeldung mit dem festen Passwort.", "The remote peer then stops asking for the code for as long as is set there. Applies when signing in with the permanent password."))
                    .font(.footnote).foregroundStyle(Haus.leise).multilineTextAlignment(.center)
                Button(tr("Bestätigen", "Confirm")) {
                    model.link?.submit(code: code, trust: trust)
                    code = ""
                }
                .buttonStyle(.haupt)
                .disabled(code.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        case .failed, .closed:
            HausHinweis(zustand: model.status == .failed ? .rot : .grau, titel: model.status == .failed ? tr("Die Verbindung kam nicht zustande", "The connection could not be established") : tr("Die Verbindung ist beendet", "The connection has ended"), text: model.text) {
                Button(tr("Neu verbinden", "Reconnect")) { model.start() }.buttonStyle(.haupt)
            }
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
            rate += (rate.isEmpty ? "" : " · ") + tr("gezeigt \(model.shownRate)/s · \(Int(model.picture.width)) × \(Int(model.picture.height))", "shown \(model.shownRate)/s · \(Int(model.picture.width)) × \(Int(model.picture.height))")
        }
        if !rate.isEmpty { lines.append(rate) }
        return lines.joined(separator: "\n")
    }

    private func sendPassword() {
        guard !password.isEmpty else { return }
        model.link?.submit(password: password)
        password = ""
    }

    private func ask<Fields: View>(title: String, text: String, @ViewBuilder fields: () -> Fields) -> some View {
        HausHinweis(symbol: "lock.shield", titel: title, text: text, weiter: fields)
    }
}
