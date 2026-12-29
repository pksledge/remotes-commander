import Security
import SwiftUI
import UIKit

// Vaultwarden in the app: when a password from it is needed, the sheet that opens it, its
// settings and the entry's field in the host editor. The protocol is in Vaultwarden.swift.
//
// Server and e-mail stay on this device; the master password only if the person wants it
// kept, in the keychain. The entries live in memory until the app ends. A host carries
// only the entry's name, and what is filled in here is never saved.

@MainActor
final class Tresor: ObservableObject {
    static let shared = Tresor()

    struct Account: Codable, Equatable {
        var server = ""
        var email = ""
        /// Names this device to the server; made once.
        var device = ""

        var ready: Bool { !server.trimmingCharacters(in: .whitespaces).isEmpty && !email.trimmingCharacters(in: .whitespaces).isEmpty }
    }

    enum Answer { case opened, without, cancelled }

    @Published private(set) var opened: Vaultwarden.Opened?
    @Published private(set) var kept: Bool
    @Published var account: Account { didSet { if account != oldValue { changed(from: oldValue) } } }

    private var asking: Task<Answer, Never>?
    private var readAt = Date.distantPast
    /// Someone said no: what runs by itself (a command on many hosts) doesn't ask again.
    private var refusedAt = Date.distantPast
    private static let key = "rc.tresor"
    private let preview: Bool

    private init() {
        #if targetEnvironment(simulator)
        let args = ProcessInfo.processInfo.arguments
        preview = args.contains("--tresor") || args.contains("--tresor-offen")
        #else
        preview = false
        #endif
        account = UserDefaults.standard.data(forKey: Self.key).flatMap { try? JSONDecoder().decode(Account.self, from: $0) } ?? Account()
        kept = Store.get("kennwort") != nil
        if preview {
            account = Account(server: "https://vault.example.org", email: "admin@example.org")
            kept = false
        }
        #if targetEnvironment(simulator)
        if args.contains("--tresor-offen") {
            opened = .init(demo: [.demo(tr("Büro-PC", "Office PC"), "user"), .demo(tr("Datenbank", "Database"), "admin"), .demo("NAS", "admin"), .demo(tr("Webserver", "Web server"), "deploy")])
        }
        #endif
    }

    private func changed(from old: Account) {
        guard !preview else { return }
        if account.server != old.server || account.email != old.email {
            // Another account: what was kept belongs to the old one.
            opened = nil
            forget()
            Store.set("geraet", nil)
        }
        UserDefaults.standard.set(try? JSONEncoder().encode(account), forKey: Self.key)
    }

    func close() { opened = nil }

    func forget() {
        Store.set("kennwort", nil)
        kept = false
    }

    // MARK: What a connection needs

    /// Does this way to the host need a password from the vault?
    static func needed(_ h: Host, _ way: Way, app: AppState) -> Bool {
        guard !h.vaultItem.trimmingCharacters(in: .whitespaces).isEmpty else { return false }
        switch way {
        case .ssh: return h.ssh && h.password.isEmpty && TerminalSession.target(for: h, app: app).key == nil
        case .rdp: return h.rdp && windowsLacks(h)
        case .vnc: return h.vnc && h.vncPassword.isEmpty
        default: return false
        }
    }

    /// The same for the host's file share.
    static func neededForShare(_ h: Host) -> Bool {
        !h.vaultItem.trimmingCharacters(in: .whitespaces).isEmpty && windowsLacks(h) && !h.shareSignIn.user.isEmpty
    }

    /// Without a Windows user the one of the SSH profile signs in, with its password
    /// (`Host.shareSignIn`): then that is the password that counts.
    private static func windowsLacks(_ h: Host) -> Bool {
        h.windowsUser.trimmingCharacters(in: .whitespaces).isEmpty ? h.password.isEmpty : h.windowsPassword.isEmpty
    }

    private static func putWindows(_ password: String, in h: inout Host) {
        if h.windowsUser.trimmingCharacters(in: .whitespaces).isEmpty { h.password = password } else { h.windowsPassword = password }
    }

    /// Puts the password where this way looks for it.
    static func put(_ password: String, in h: inout Host, for way: Way) {
        switch way {
        case .ssh: h.password = password
        case .rdp: putWindows(password, in: &h)
        case .vnc: h.vncPassword = password
        default: break
        }
    }

    /// The host with the password of its entry, if this way needs it; asks for the master
    /// password when the vault is closed. `host` nil: the person cancelled. `why`: what is
    /// wrong with the entry. `byItself`: started by something that runs on; after a "no"
    /// it goes on without asking again.
    func filled(_ h: Host, _ way: Way, app: AppState, byItself: Bool = false) async -> (host: Host?, why: String?) {
        guard Self.needed(h, way, app: app) else { return (h, nil) }
        return await fill(h, byItself: byItself) { Self.put($0, in: &$1, for: way) }
    }

    func filledForShare(_ h: Host) async -> (host: Host?, why: String?) {
        guard Self.neededForShare(h) else { return (h, nil) }
        return await fill(h, byItself: false) { Self.putWindows($0, in: &$1) }
    }

    private func fill(_ h: Host, byItself: Bool, _ put: (String, inout Host) -> Void) async -> (host: Host?, why: String?) {
        if opened == nil {
            guard account.ready else {
                return (h, tr("Vaultwarden ist auf diesem Gerät nicht eingerichtet (Einstellungen › Vaultwarden).", "Vaultwarden is not set up on this device (Settings › Vaultwarden)."))
            }
            if byItself && Date().timeIntervalSince(refusedAt) < 300 { return (h, tr("Vaultwarden ist gesperrt.", "Vaultwarden is locked.")) }
            switch await unlock(for: h.displayName) {
            case .opened: break
            case .without: return (h, byItself ? tr("Vaultwarden ist gesperrt.", "Vaultwarden is locked.") : nil)
            case .cancelled: return (nil, nil)
            }
        }
        do {
            let p = try await password(h.vaultItem)
            var one = h
            put(p, &one)
            return (one, nil)
        } catch {
            return (h, error.localizedDescription)
        }
    }

    private func password(_ entry: String) async throws -> String {
        func now() throws -> String {
            let e = try Vaultwarden.find(opened?.entries ?? [], entry)
            guard let p = e.password else { throw Vaultwarden.Trouble(tr("„\(e.name)“ enthält kein Kennwort.", "“\(e.name)” contains no password.")) }
            return p
        }
        do { return try now() } catch {
            // Perhaps it was only just made or renamed: look once more, not at every host.
            guard Date().timeIntervalSince(readAt) > 60 else { throw error }
            try await readAgain()
            return try now()
        }
    }

    func readAgain() async throws {
        guard let o = opened else { return }
        readAt = Date()
        let entries = try await o.read()
        // Closed meanwhile: it stays closed.
        if opened != nil { opened?.entries = entries }
    }

    /// What is wrong with the entry, as far as the open vault tells.
    func trouble(_ entry: String) -> String? {
        guard let o = opened else { return nil }
        do {
            let e = try Vaultwarden.find(o.entries, entry)
            return e.password != nil || preview ? nil : tr("„\(e.name)“ enthält kein Kennwort.", "“\(e.name)” contains no password.")
        } catch { return error.localizedDescription }
    }

    // MARK: Opening it

    /// Several connections may need it at once: they all wait for the one answer.
    @discardableResult
    func unlock(for what: String = "") async -> Answer {
        if let asking { return await asking.value }
        let t = Task { await ask(what) }
        asking = t
        let a = await t.value
        asking = nil
        if a != .opened { refusedAt = Date() }
        return a
    }

    private func ask(_ what: String) async -> Answer {
        let known = Store.get("kennwort")
        guard UIApplication.shared.applicationState == .active, let top = TopNote.top else {
            // A shortcut runs without a window: only the kept password helps.
            guard let known, (try? await signIn(known, code: nil, keep: true)) != nil else { return .without }
            return .opened
        }
        return await withCheckedContinuation { done in
            let model = TresorAsk(what: what, known: known, tresor: self)
            let c = UIHostingController(rootView: TresorSheet(model: model))
            c.isModalInPresentation = true
            c.sheetPresentationController?.detents = [.medium(), .large()]
            c.overrideUserInterfaceStyle = top.traitCollection.userInterfaceStyle
            // The connection opens a screen of its own: only once this one is gone. And it
            // goes only once it is fully there – taken back while it still slides in, the
            // sheet below it (the host editor) would go instead.
            var there = false
            var answer: Tresor.Answer?
            let go = {
                guard there, let a = answer else { return }
                guard top.presentedViewController === c else { return done.resume(returning: a) }
                top.dismiss(animated: true) { done.resume(returning: a) }
            }
            model.finish = { a in
                answer = a
                go()
            }
            top.present(c, animated: true) {
                there = true
                go()
            }
        }
    }

    fileprivate func signIn(_ password: String, code: String?, keep: Bool) async throws {
        if account.device.isEmpty { account.device = UUID().uuidString.lowercased() }
        let (o, trusted) = try await Vaultwarden.signIn(.init(server: account.server, email: account.email, device: account.device, password: password,
                                                             code: code, trusted: Store.get("geraet"),
                                                             weakOk: AppState.current?.vault.safety.weakVaultOk ?? false))
        try Task.checkCancellation()
        opened = o
        readAt = Date()
        if let trusted { Store.set("geraet", trusted) }
        Store.set("kennwort", keep ? password : nil)
        kept = keep && Store.get("kennwort") != nil
    }

    // MARK: The keychain

    /// Only on this device and only while it is unlocked.
    private enum Store {
        private static func query(_ name: String) -> [String: Any] {
            [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "RemotesCommander.Vaultwarden", kSecAttrAccount as String: name]
        }

        static func get(_ name: String) -> String? {
            var q = query(name)
            q[kSecReturnData as String] = true
            var out: CFTypeRef?
            guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
            return String(data: d, encoding: .utf8)
        }

        static func set(_ name: String, _ value: String?) {
            SecItemDelete(query(name) as CFDictionary)
            guard let value else { return }
            var q = query(name)
            q[kSecValueData as String] = Data(value.utf8)
            q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            SecItemAdd(q as CFDictionary, nil)
        }
    }
}

// MARK: The sheet

@MainActor
private final class TresorAsk: ObservableObject {
    let what: String
    let tresor: Tresor
    @Published var password = ""
    @Published var code = ""
    @Published var wantsCode = false
    @Published var keep: Bool
    @Published var trouble: String?
    @Published var busy = false
    /// Signing in with the kept password: only a line, no fields.
    @Published var quiet: Bool
    var finish: (Tresor.Answer) -> Void = { _ in }
    private var work: Task<Void, Never>?
    private var over = false

    init(what: String, known: String?, tresor: Tresor) {
        self.what = what
        self.tresor = tresor
        keep = known != nil
        quiet = known != nil
        if let known {
            password = known
            go()
        }
    }

    var ready: Bool { !busy && !password.isEmpty && (!wantsCode || !code.trimmingCharacters(in: .whitespaces).isEmpty) }

    func go() {
        busy = true
        trouble = nil
        work = Task {
            do {
                try await tresor.signIn(password, code: wantsCode ? code : nil, keep: keep)
                end(.opened)
            } catch let c as Vaultwarden.CodeWanted {
                wantsCode = true
                quiet = false
                code = ""
                if c.wrong { trouble = tr("Der Code stimmt nicht oder ist abgelaufen.", "The code is wrong or has expired.") }
            } catch is CancellationError {
            } catch {
                quiet = false
                trouble = error.localizedDescription
            }
            busy = false
        }
    }

    func end(_ a: Tresor.Answer) {
        guard !over else { return }
        over = true
        if a != .opened { work?.cancel() }
        finish(a)
    }
}

private struct TresorSheet: View {
    @ObservedObject var model: TresorAsk
    @FocusState private var field: Field?
    private enum Field { case password, code }

    var body: some View {
        NavigationStack {
            HausFormular {
                Section {
                    if model.quiet {
                        HStack(spacing: 12) {
                            ProgressView()
                            Text(tr("Wird entsperrt …", "Unlocking …"))
                        }
                    } else {
                        SecureField(tr("Master-Kennwort", "Master password"), text: $model.password, prompt: Text(verbatim: "")).beschriftet(tr("Master-Kennwort", "Master password"))
                            .textContentType(.password)
                            .focused($field, equals: .password)
                            .submitLabel(.go)
                            .onSubmit { if model.ready { model.go() } }
                        if model.wantsCode {
                            TextField(tr("Code", "Code"), text: $model.code, prompt: Text(verbatim: "123456")).beschriftet(tr("Code der Authenticator-App", "Authenticator app code"))
                                .textContentType(.oneTimeCode)
                                .keyboardType(.numberPad)
                                .focused($field, equals: .code)
                        }
                        Toggle(tr("Auf diesem Gerät merken", "Remember on this device"), isOn: $model.keep)
                    }
                } header: {
                    VStack(alignment: .leading, spacing: 4) {
                        if !model.what.isEmpty {
                            Text(tr("Das Kennwort für \(model.what) kommt aus Vaultwarden.", "The password for \(model.what) comes from Vaultwarden.")).font(.subheadline).foregroundStyle(Haus.text)
                        }
                        Text(verbatim: model.tresor.account.email).font(.footnote).foregroundStyle(Haus.leise)
                    }
                    .textCase(nil)
                    .padding(.bottom, 4)
                } footer: {
                    if let t = model.trouble {
                        Label(t, systemImage: "xmark.octagon.fill").foregroundStyle(Haus.rotText)
                    } else if !model.quiet {
                        HausFuss(model.wantsCode
                            ? tr("Dieses Gerät braucht danach keinen Code mehr.", "This device needs no further code afterwards.")
                            : tr("Ohne Merken wird nach jedem Start der App einmal gefragt.", "Without this you are asked once after each start of the app."))
                    }
                }
                Section {
                    if !model.quiet {
                        Button { model.go() } label: {
                            if model.busy { ProgressView() } else { Text(tr("Entsperren", "Unlock")) }
                        }
                        .buttonStyle(.hauptBreit)
                        .disabled(!model.ready)
                    }
                    if !model.what.isEmpty {
                        Button(tr("Ohne Vaultwarden verbinden", "Connect without Vaultwarden")) { model.end(.without) }.buttonStyle(.nebenBreit)
                    }
                }
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
                .listRowInsets(EdgeInsets(top: 4, leading: 0, bottom: 4, trailing: 0))
            }
            .navigationTitle(tr("Vaultwarden entsperren", "Unlock Vaultwarden"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { model.end(.cancelled) } }
            }
            .onChange(of: model.wantsCode) { _, on in if on { field = .code } }
            .onAppear { if !model.quiet { field = .password } }
        }
        .tint(Haus.mint)
    }
}

// MARK: Settings and the entry of a host

/// The section "Vaultwarden" in the settings.
struct TresorSettings: View {
    @ObservedObject private var tresor = Tresor.shared
    @State private var reading = false
    @State private var trouble: String?

    private var wrong: String? {
        guard !tresor.account.server.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }
        do { _ = try Vaultwarden.baseURL(tresor.account.server); return nil } catch { return error.localizedDescription }
    }

    var body: some View {
        Section {
            TextField("Server", text: $tresor.account.server, prompt: Text(verbatim: "https://vault.example.org")).beschriftet("Server")
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.URL)
            TextField(tr("E-Mail-Adresse des Kontos", "Email address of the account"), text: $tresor.account.email, prompt: Text(verbatim: "")).beschriftet(tr("E-Mail-Adresse des Kontos", "Email address of the account"))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .keyboardType(.emailAddress)
            if let o = tresor.opened {
                Label(tr("Offen · \(o.entries.count) Einträge", "Open · \(o.entries.count) entries"), systemImage: "checkmark.circle.fill").foregroundStyle(Haus.mint)
                Button {
                    reading = true
                    Task {
                        do { try await tresor.readAgain(); trouble = nil } catch { trouble = error.localizedDescription }
                        reading = false
                    }
                } label: {
                    HStack {
                        Text(tr("Einträge neu laden", "Reload entries"))
                        if reading { Spacer(); ProgressView() }
                    }
                }
                .disabled(reading)
                Button(tr("Sperren", "Lock")) { tresor.close() }
            } else {
                Button(tr("Entsperren …", "Unlock …")) { Task { await tresor.unlock() } }
                    .disabled(!tresor.account.ready || wrong != nil)
            }
            if tresor.kept {
                Button(tr("Gemerktes Kennwort vergessen", "Forget remembered password"), role: .destructive) { tresor.forget() }
            }
        } header: {
            Text(verbatim: "Vaultwarden")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                if let t = wrong ?? trouble { Text(t).foregroundStyle(Haus.rotText) }
                HausFuss(tr("Ein Host nennt nur den Eintrag; das Kennwort holt die App beim Verbinden. Gilt für dieses Gerät.", "A host names only the entry; the app fetches the password when connecting. Applies to this device."))
            }
        }
    }
}

/// The section "Kennwort aus Vaultwarden" in the host editor.
struct TresorEntry: View {
    @Binding var name: String
    @ObservedObject private var tresor = Tresor.shared
    @State private var choosing = false

    private var set: Bool { !name.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        Section {
            TextField(tr("Eintrag", "Entry"), text: $name, prompt: Text(tr("leer = nicht benutzen", "empty = do not use"))).beschriftet(tr("Name des Eintrags", "Name of the entry"))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            if tresor.account.ready {
                Button(tr("Aus Vaultwarden wählen …", "Choose from Vaultwarden …")) {
                    Task {
                        if tresor.opened == nil { guard await tresor.unlock() == .opened else { return } }
                        choosing = true
                    }
                }
                // On the button: on the section every row of it would present its own.
                .sheet(isPresented: $choosing) { TresorChoice(name: $name) }
            }
        } header: {
            Text(tr("Kennwort aus Vaultwarden", "Password from Vaultwarden"))
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                if set, tresor.opened != nil {
                    if let t = tresor.trouble(name) { Text(t).foregroundStyle(Haus.gelb) } else { Text(tr("Eintrag gefunden, Kennwort vorhanden.", "Entry found, password present.")).foregroundStyle(Haus.mint) }
                }
                HausFuss(tr("Gilt für SSH, Remotedesktop, VNC und die Dateifreigabe, wo oben kein Kennwort steht.", "Applies to SSH, Remote Desktop, VNC and the file share where no password is entered above."))
            }
        }
    }
}

private struct TresorChoice: View {
    @Binding var name: String
    @ObservedObject private var tresor = Tresor.shared
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""

    var body: some View {
        NavigationStack {
            HausListe {
                let q = search.trimmingCharacters(in: .whitespaces)
                ForEach((tresor.opened?.entries ?? []).filter { q.isEmpty || $0.name.localizedCaseInsensitiveContains(q) || $0.user.localizedCaseInsensitiveContains(q) }) { e in
                    Button {
                        name = e.name
                        dismiss()
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(e.name).foregroundStyle(Haus.text)
                                if !e.user.isEmpty { Text(e.user).font(.footnote).foregroundStyle(Haus.leise) }
                            }
                            Spacer()
                            if e.name == name { Image(systemName: "checkmark").foregroundStyle(Haus.mint) }
                        }
                    }
                }
            }
            .searchable(text: $search, placement: .navigationBarDrawer(displayMode: .always))
            .navigationTitle(tr("Eintrag wählen", "Choose entry"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button(tr("Abbrechen", "Cancel")) { dismiss() } } }
        }
        .tint(Haus.mint)
    }
}
