import AVFoundation
import RDKern
import SwiftUI

// Remote Desktop inside the app: the Windows machine's screen, mouse and keyboard,
// without Microsoft's Windows App. The connection is the Rust core vendor/rdp_core
// (IronRDP), reached through ios/rdkern and the package ios/vendor/RDKern.

/// What a Remote Desktop screen connects to.
struct RdpTarget: Identifiable {
    let id = UUID()
    let title: String
    let host: String
    let port: Int
    /// Empty user or password: the screen asks before it connects (the sign-in is part
    /// of connecting, there is no later step for it).
    var user: String
    var password: String
    var domain: String

    /// The target for a host, or nil with the reason when something is missing.
    static func make(for h: Host, sshConfig: String) -> (target: RdpTarget?, missing: String?) {
        let typed = h.address.trimmingCharacters(in: .whitespaces)
        let addr = SSHConfig.resolve(typed, in: sshConfig).hostName ?? typed
        guard !addr.isEmpty else { return (nil, "Für Remotedesktop fehlt die Adresse am Host.") }
        let signIn = h.shareSignIn
        let (domain, user) = split(signIn.user)
        return (RdpTarget(title: "\(h.displayName) · Remotedesktop", host: addr, port: h.rdpPort == 0 ? 3389 : h.rdpPort,
                          user: user, password: signIn.password, domain: domain), nil)
    }

    /// "DOMÄNE\benutzer" → the two parts; anything else is the user alone (also
    /// "benutzer@domäne", which Windows takes as it is).
    static func split(_ typed: String) -> (domain: String, user: String) {
        let t = typed.trimmingCharacters(in: .whitespaces)
        guard let cut = t.firstIndex(of: "\\") else { return ("", t) }
        return (String(t[..<cut]), String(t[t.index(after: cut)...]))
    }

    /// The desktop size to ask for, from the room the screen has (in points): as large
    /// as the room, but never so small that Windows becomes unusable on a phone, and
    /// never larger than the protocol and the line take well.
    static func desktop(for room: CGSize) -> (width: Int, height: Int) {
        guard room.width >= 100, room.height >= 100 else { return (1280, 800) }
        var scale = max(1, 720 / min(room.width, room.height))
        if max(room.width, room.height) * scale > 2048 { scale = 2048 / max(room.width, room.height) }
        let w = Int((room.width * scale).rounded()) & ~3
        let h = Int((room.height * scale).rounded()) & ~1
        return (max(w, 640), max(h, 480))
    }

    /// "Scharfes Bild" (Einstellungen › Remotedesktop): the desktop in the screen's real
    /// pixels, and Windows told to draw that much larger, so text is as large as with
    /// `desktop(for:)` but sharp. `scale` 0: as `desktop(for:)` (switched off, or the
    /// screen has no more pixels than that).
    static func sharpDesktop(for room: CGSize, screenScale: CGFloat) -> (width: Int, height: Int, scale: Int) {
        let plain = desktop(for: room)
        guard UserDefaults.standard.object(forKey: sharpKey) as? Bool ?? true,
              room.width >= 100, room.height >= 100 else { return (plain.width, plain.height, 0) }
        // As many pixels as the screen has – within what the protocol takes at the start.
        let px = min(screenScale, 4096 / room.width, 2304 / room.height)
        let (w, h) = (Int((room.width * px).rounded()) & ~3, Int((room.height * px).rounded()) & ~1)
        let percent = Int((100 * Double(w) / Double(plain.width)).rounded())
        guard percent >= 110 else { return (plain.width, plain.height, 0) }
        return (w, h, min(percent, 500))
    }

    static let sharpKey = "rc.rdpScharf"
    static let soundKey = "rc.rdpTon"
    static var soundWanted: Bool { UserDefaults.standard.object(forKey: soundKey) as? Bool ?? true }
}

/// The certificates of Remote Desktop machines as this device first saw them:
/// "host:port" → SHA-256. Kept per device and not synced, like the web certificates.
/// Windows machines sign their own certificate, so the first one is taken and
/// remembered; another one later is not signed in to before the person said so.
enum RdpCerts {
    private static let key = "rc.rdpCerts"

    static func id(host: String, port: Int) -> String {
        "\(host.lowercased()):\(port)"
    }

    static func known(host: String, port: Int) -> String? {
        (UserDefaults.standard.dictionary(forKey: key) as? [String: String])?[id(host: host, port: port)]
    }

    static func remember(_ fingerprint: String, host: String, port: Int) {
        guard !fingerprint.isEmpty else { return }
        var all = (UserDefaults.standard.dictionary(forKey: key) as? [String: String]) ?? [:]
        all[id(host: host, port: port)] = fingerprint.lowercased()
        UserDefaults.standard.set(all, forKey: key)
    }
}

@MainActor
final class RdpModel: ObservableObject {
    /// The remote desktop's size in its pixels; zero until the first picture is there.
    @Published var picture: CGSize = .zero
    /// What the machine's pointer looks like (text cursor, hand, …), and its number.
    @Published var cursor: RemoteCursor = .arrow
    private var cursorNumber: UInt64 = 0
    /// Pictures put on screen in the last second.
    @Published var shownRate = 0
    @Published var status: RdpLink.Status = .connecting
    @Published var text = "Verbindet …"
    /// The sign-in form is shown (nothing is connecting).
    @Published var asking = false
    @Published var askNote = ""
    @Published var user: String
    @Published var password: String
    /// The certificate the machine showed, and the one remembered before (if any).
    @Published var shownCertificate = ""
    @Published var knownCertificate = ""
    /// The first certificate of this machine was just remembered.
    @Published var remembered = false
    /// Text copied over there arrived in this device's clipboard (shown briefly).
    @Published var clipNote = ""

    let target: RdpTarget
    /// Brings the pictures to the screen, past SwiftUI (RemoteSurface.swift).
    let feed = FrameFeed()
    let pad = PointerPad()
    /// Two fingers zoom and move the picture.
    let zoom = SurfaceZoom()
    private(set) var link: RdpLink?
    private var room: CGSize = .zero
    private var begun = false
    private var pump: Task<Void, Never>?
    private var ticks = 0
    /// Waits for the room to stay as it is before another desktop size is asked for.
    private var refit: Task<Void, Never>?
    private var clipNoteUntil = Date.distantPast
    /// Plays the other side's sound (nil: switched off, or no loudspeaker).
    private var speaker: RdpSpeaker?
    private var soundReported = false
    /// Pixels per point of this screen (2 or 3).
    private var screenScale: CGFloat { UITraitCollection.current.displayScale > 0 ? UITraitCollection.current.displayScale : 2 }

    init(target: RdpTarget) {
        self.target = target
        user = target.user
        password = target.password
    }

    /// The room the screen has; the first call starts the connection, later ones (the
    /// device turned, a workspace side got wider) ask for a desktop of the new size.
    func room(_ size: CGSize) {
        // A cover that is still sliding in reports no size yet; the next call brings it.
        guard size.width >= 100, size.height >= 100 else { return }
        room = size
        guard begun else {
            begun = true
            begin()
            return
        }
        // Turning reports several sizes in a row: only the one that stays counts.
        refit?.cancel()
        refit = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(600))
            guard !Task.isCancelled else { return }
            self?.fitDesktop()
        }
    }

    /// A desktop as large as the room, if the machine takes another size while connected;
    /// otherwise the picture keeps its size and is scaled.
    private func fitDesktop() {
        guard let link, status == .connected, link.resizable() else { return }
        let want = RdpTarget.sharpDesktop(for: room, screenScale: screenScale)
        // The machine rounds a little; a difference of a few pixels is not worth a new layout.
        if abs(Int(picture.width) - want.width) <= 4, abs(Int(picture.height) - want.height) <= 4 { return }
        link.resize(width: want.width, height: want.height)
    }

    /// Sends this device's clipboard over: read only when the person asks, so iOS does
    /// not ask about pasting at every connection.
    func sendClipboard() {
        guard let link, let text = UIPasteboard.general.string, !text.isEmpty else { return }
        link.sendClipboard(text)
        showClipNote("Zwischenablage hinübergeschickt – drüben mit Strg+V einfügen")
    }

    private func showClipNote(_ text: String) {
        clipNote = text
        clipNoteUntil = Date().addingTimeInterval(3)
    }

    /// Connects if user and password are there, otherwise asks for them.
    func begin() {
        if user.trimmingCharacters(in: .whitespaces).isEmpty || password.isEmpty {
            asking = true
            return
        }
        start()
    }

    /// (Re)starts the connection from the beginning.
    func start() {
        stop()
        asking = false
        picture = .zero
        cursor = .arrow
        cursorNumber = 0
        status = .connecting
        text = "Verbindet …"
        knownCertificate = RdpCerts.known(host: target.host, port: target.port) ?? ""
        let (domain, name) = target.domain.isEmpty ? RdpTarget.split(user) : (target.domain, user.trimmingCharacters(in: .whitespaces))
        let size = RdpTarget.sharpDesktop(for: room, screenScale: screenScale)
        let sound = RdpTarget.soundWanted
        link = RdpLink(host: target.host, port: target.port, user: name, password: password, domain: domain,
                       width: size.width, height: size.height, knownCertificate: knownCertificate, name: UIDevice.current.name,
                       scale: size.scale, audio: sound)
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
            bgra: false
        )) { [weak self] size in
            self?.picture = size
        }
        if sound { speaker = RdpSpeaker(link: link) }
        // Everything else is asked a few times a second.
        pump = Task { [weak self] in
            while !Task.isCancelled {
                self?.tick()
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop() {
        refit?.cancel()
        refit = nil
        pump?.cancel()
        pump = nil
        feed.stop()
        speaker?.stop()
        speaker = nil
        link?.close()
        link = nil
    }

    /// The person looked at the changed certificate and takes it: remembered, connected again.
    func acceptChangedCertificate() {
        RdpCerts.remember(shownCertificate, host: target.host, port: target.port)
        start()
    }

    private func tick() {
        guard let link else { return }
        #if targetEnvironment(simulator)
        // For the check in the simulator: say once that sound came, and the desktop's size.
        if let speaker, speaker.heard > 48_000, !soundReported {
            soundReported = true
            print("rdp-ton: Ton kommt an (\(speaker.heard / 48) ms), Bild \(Int(picture.width))×\(Int(picture.height)) bei Fläche \(Int(room.width))×\(Int(room.height)) pt, Skalierung \(screenScale)")
        }
        #endif
        let (s, t) = link.status()
        let was = status
        if s != status { status = s }
        if t != text, !t.isEmpty { text = t }
        if shownCertificate.isEmpty || s == .certificateChanged {
            let c = link.certificate()
            if c != shownCertificate { shownCertificate = c }
        }
        switch s {
        case .signInRefused:
            // Back to the form, with the reason; the refused password is not kept.
            askNote = t
            password = ""
            stop()
            asking = true
            return
        case .connected:
            if was != .connected, knownCertificate.isEmpty, !shownCertificate.isEmpty {
                // Signed in for the first time: this is the machine's certificate from now on.
                RdpCerts.remember(shownCertificate, host: target.host, port: target.port)
                knownCertificate = shownCertificate
                remembered = true
            }
            #if targetEnvironment(simulator)
            if was != .connected { previewPointer() }
            #endif
        default:
            return
        }
        if let (n, c) = link.pointer(after: cursorNumber) {
            cursorNumber = n
            cursor = c
            #if targetEnvironment(simulator)
            print("zeiger-test: Stand \(n): \(c.kind) \(c.width)x\(c.height) Klickpunkt \(c.hotX),\(c.hotY)")
            #endif
        }
        // Copied over there: here at once, for pasting into any app.
        if let clip = link.takeClipboard() {
            UIPasteboard.general.string = clip
            showClipNote("Text von drüben ist in der Zwischenablage")
        }
        if !clipNote.isEmpty, Date() > clipNoteUntil { clipNote = "" }
        ticks += 1
        if ticks % 5 == 0 {
            let rate = feed.shownPerSecond
            if rate != shownRate { shownRate = rate }
        }
    }

    #if targetEnvironment(simulator)
    /// "--vorschau-zeiger <x> <y>" (with --vorschau-rdp): a finger drags the pointer into
    /// the top left corner and then to x, y (pixels of the desktop), as a hand would – for
    /// a preview picture of the other side's pointer shape there. Simulator only.
    private func previewPointer() {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "--vorschau-zeiger"), args.indices.contains(i + 2),
              let x = Double(args[i + 1]), let y = Double(args[i + 2]) else { return }
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(6))
            guard let pad = self?.pad else { return }
            pad.began()
            pad.moved(to: CGSize(width: -99999, height: -99999), scale: 1)
            pad.ended()
            try? await Task.sleep(for: .milliseconds(600))
            pad.began()
            pad.moved(to: CGSize(width: x, height: y), scale: 1)
            pad.ended()
            print("zeiger-test: Zeiger bei \(pad.position), Bild \(self?.picture ?? .zero)")
        }
    }
    #endif

    /// What the fingers did goes to the machine; positions are pixels of its desktop.
    func send(_ event: PointerEvent) {
        guard let link else { return }
        switch event {
        case .move(let x, let y):
            link.mouse(.move, x: x, y: y)
        case .down(let button, let x, let y):
            link.mouse(.down, button: button == .left ? .left : .right, x: x, y: y)
        case .up(let button, let x, let y):
            link.mouse(.up, button: button == .left ? .left : .right, x: x, y: y)
        case .wheel(let steps):
            link.wheel(dx: 0, dy: steps)
        }
    }
}

struct RdpScreen: View {
    let target: RdpTarget
    /// One side of a workspace: that screen has the button to close, this one doesn't.
    let embedded: Bool
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: RdpModel
    @State private var typing = ""
    /// The part of `typing` the other side already has.
    @State private var typed = ""
    @FocusState private var keyboard: Bool
    @State private var scrollMode = false
    /// The fingers move a pointer (like a trackpad) instead of clicking where they are.
    @AppStorage("rc.zeigermodus") private var pointerMode = true

    init(target: RdpTarget, embedded: Bool = false) {
        self.target = target
        self.embedded = embedded
        _model = StateObject(wrappedValue: RdpModel(target: target))
    }

    var body: some View {
        NavigationStack {
            GeometryReader { geo in
                ZStack {
                    Color.black.ignoresSafeArea()
                    content(in: geo.size)
                    if !model.clipNote.isEmpty {
                        VStack {
                            Text(model.clipNote)
                                .font(.footnote)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 6)
                                .background(.ultraThinMaterial, in: Capsule())
                                .padding(.top, 8)
                            Spacer()
                        }
                        .allowsHitTesting(false)
                        .transition(.opacity)
                    }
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
                .onAppear { model.room(geo.size) }
                .onChange(of: geo.size) { _, size in
                    // The keyboard takes room away; the desktop keeps the size of the whole screen.
                    if !keyboard { model.room(size) }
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
                    if model.status == .connected, !model.asking {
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
                            Button("Windows-Taste") { model.link?.press(.windows) }
                            Button("Strg+Alt+Entf") { model.link?.ctrlAltDel() }
                            Button("Alt+F4") { model.link?.press(.f4, modifiers: .alt) }
                            Button("Zwischenablage senden") { model.sendClipboard() }
                            Button("Zwischenablage eintippen") {
                                if let t = UIPasteboard.general.string { model.link?.type(t) }
                            }
                            Divider()
                            Button("Ganzes Bild zeigen", systemImage: "arrow.down.right.and.arrow.up.left") { model.zoom.reset() }
                            Button("Neu verbinden", systemImage: "arrow.clockwise") { model.start() }
                            Section(pointerMode
                                ? "Steuerung: Mauszeiger. Finger bewegen = Zeiger, tippen = Klick, halten = Rechtsklick, halten und ziehen = Ziehen."
                                : "Steuerung: Berührung. Tippen klickt dort, wo der Finger ist.") {}
                            Section("Zwei Finger: auseinanderziehen vergrößert, zusammenschieben verkleinert, gemeinsam schieben verschiebt das Bild.") {}
                            Section(info) {}
                        } label: {
                            // Remote Desktop always goes to Windows.
                            Image(systemName: KeysSymbol.windows)
                        }
                        Button {
                            typed = TypedText.rest
                            typing = TypedText.rest
                            keyboard.toggle()
                        } label: {
                            Image(systemName: "keyboard")
                        }
                    }
                }
            }
        }
        .onDisappear { model.stop() }
    }

    /// What the menu says about the session.
    private var info: String {
        var lines = ["\(target.host):\(String(target.port))"]
        if model.picture != .zero { lines.append("\(Int(model.picture.width)) × \(Int(model.picture.height)) · gezeigt \(model.shownRate)/s") }
        if !model.knownCertificate.isEmpty {
            lines.append((model.remembered ? "Zertifikat gemerkt: " : "Zertifikat: ") + String(WebCerts.groups(model.knownCertificate).prefix(19)) + " …")
        }
        return lines.joined(separator: "\n")
    }

    @ViewBuilder
    private func content(in size: CGSize) -> some View {
        if model.asking {
            signIn
        } else {
            switch model.status {
            case .connected:
                if model.picture != .zero {
                    RemoteSurface(feed: model.feed, picture: model.picture, pointerMode: pointerMode, scrollMode: scrollMode, pad: model.pad, zoom: model.zoom, cursor: model.cursor) {
                        model.send($0)
                    }
                } else {
                    waiting("Angemeldet, warte auf das Bild …")
                }
            case .connecting:
                waiting(model.text)
            case .certificateChanged:
                certificateChanged
            case .signInRefused:
                waiting(model.text)
            case .failed, .closed:
                VStack(spacing: 14) {
                    note(symbol: "exclamationmark.triangle", title: model.status == .failed ? "Die Verbindung kam nicht zustande" : "Die Verbindung ist beendet", text: model.text)
                        .frame(maxHeight: 220)
                    Button("Neu verbinden") { model.start() }
                        .buttonStyle(.borderedProminent)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var signIn: some View {
        VStack(spacing: 12) {
            Image(systemName: "lock.shield").font(.largeTitle).foregroundStyle(Theme.accent)
            Text("Anmeldung an \(target.host)").font(.headline)
            Text(model.askNote.isEmpty
                ? "Remotedesktop meldet sich schon beim Verbinden an. Das Kennwort wird nur für diese Verbindung verwendet und hier nicht gespeichert."
                : model.askNote)
                .font(.subheadline).multilineTextAlignment(.center)
                .foregroundStyle(model.askNote.isEmpty ? Color.secondary : Theme.danger)
            TextField("Benutzer (auch DOMÄNE\\benutzer)", text: $model.user)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textFieldStyle(.roundedBorder)
            SecureField("Kennwort", text: $model.password)
                .textFieldStyle(.roundedBorder)
                .onSubmit { model.begin() }
            Button("Verbinden") { model.begin() }
                .buttonStyle(.borderedProminent)
                .disabled(model.user.trimmingCharacters(in: .whitespaces).isEmpty || model.password.isEmpty)
        }
        .frame(maxWidth: 360)
        .padding(24)
    }

    private var certificateChanged: some View {
        ScrollView {
            VStack(spacing: 12) {
                Image(systemName: "exclamationmark.shield").font(.system(size: 40)).foregroundStyle(Theme.danger)
                Text("Das Zertifikat dieses Rechners hat sich geändert").font(.headline).multilineTextAlignment(.center)
                Text("\(target.host):\(String(target.port)) zeigt ein anderes Zertifikat als das, das dieses Gerät sich gemerkt hat. Das kommt nach einer Neuinstallation oder Erneuerung des Zertifikats vor – oder wenn sich etwas zwischen dieses Gerät und den Rechner geschoben hat. Es wurde nichts angemeldet.")
                    .font(.subheadline).multilineTextAlignment(.center).foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 6) {
                    Text("Gemerkt").font(.caption).foregroundStyle(.secondary)
                    Text(WebCerts.groups(model.knownCertificate)).font(.system(.caption, design: .monospaced))
                    Text("Jetzt gezeigt").font(.caption).foregroundStyle(.secondary)
                    Text(WebCerts.groups(model.shownCertificate)).font(.system(.caption, design: .monospaced))
                }
                .padding(12)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 10))
                Button("Neues Zertifikat annehmen und verbinden") { model.acceptChangedCertificate() }
                    .buttonStyle(.bordered)
                    .disabled(model.shownCertificate.isEmpty)
            }
            .frame(maxWidth: 460)
            .padding(24)
            .frame(maxWidth: .infinity)
        }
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
}

/// The loudspeaker for a Remote Desktop session: an audio engine that takes the sound
/// from the session (rdp_core's short buffer) at the device's pace. Mixes with what else
/// plays and keeps to the silent switch, as sound from a remote machine should.
final class RdpSpeaker {
    private let engine = AVAudioEngine()
    /// Frames that had sound so far (for the simulator's check line; read loosely).
    private(set) var heard = 0

    /// The session gives the sound interleaved; the engine wants one buffer per channel.
    private let scratch = UnsafeMutablePointer<Float>.allocate(capacity: 2 * 4096)

    init?(link: RdpLink) {
        let rate = 48_000.0
        guard let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2) else { return nil }
        let scratch = self.scratch
        weak var me: RdpSpeaker?
        let node = AVAudioSourceNode(format: format) { _, _, frames, buffers -> OSStatus in
            let list = UnsafeMutableAudioBufferListPointer(buffers)
            guard list.count >= 2,
                  let left = list[0].mData?.assumingMemoryBound(to: Float.self),
                  let right = list[1].mData?.assumingMemoryBound(to: Float.self) else { return noErr }
            var done = 0
            let total = Int(frames)
            while done < total {
                let n = min(4096, total - done)
                me?.heard += link.pullAudio(into: scratch, frames: n, rate: Int(rate), channels: 2)
                for f in 0..<n {
                    left[done + f] = scratch[2 * f]
                    right[done + f] = scratch[2 * f + 1]
                }
                done += n
            }
            return noErr
        }
        do {
            try AVAudioSession.sharedInstance().setCategory(.ambient, options: [.mixWithOthers])
            try AVAudioSession.sharedInstance().setActive(true)
            engine.attach(node)
            engine.connect(node, to: engine.mainMixerNode, format: format)
            try engine.start()
        } catch {
            return nil
        }
        me = self
    }

    deinit {
        engine.stop()
        scratch.deallocate()
    }

    func stop() {
        engine.stop()
    }
}
