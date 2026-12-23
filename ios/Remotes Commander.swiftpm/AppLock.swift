import SwiftUI
import LocalAuthentication
import UIKit

/// Face ID / Touch ID lock: asked at start and whenever the app comes back to
/// the front. While locked (also in the app switcher) nothing is visible.
/// Falls back to the device code when Face ID fails or isn't set up.
@MainActor
final class AppLock: ObservableObject {
    @Published private(set) var locked: Bool
    @Published private(set) var busy = false
    @Published var message: String?
    @Published var enabled: Bool {
        didSet {
            UserDefaults.standard.set(enabled, forKey: "sshc.faceid")
            if !enabled { locked = false }
        }
    }

    init() {
        let on = UserDefaults.standard.object(forKey: "sshc.faceid") as? Bool ?? true
        enabled = on
        locked = on
    }

    /// "Face ID", "Touch ID" or "Gerätecode" – whatever this device offers.
    var methodName: String {
        let ctx = LAContext()
        _ = ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        switch ctx.biometryType {
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        default: return tr("Gerätecode", "passcode")
        }
    }

    var available: Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
    }

    func lock() {
        if enabled { locked = true }
    }

    func unlock() async {
        guard locked, !busy else { return }
        let ctx = LAContext()
        ctx.localizedCancelTitle = tr("Abbrechen", "Cancel")
        var error: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            // No Face ID and no device code: there is nothing to check with.
            locked = false
            message = nil
            return
        }
        busy = true
        defer { busy = false }
        do {
            if try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: tr("Remotes! Commander entsperren", "Unlock Remotes! Commander")) {
                locked = false
                message = nil
            }
        } catch let e as LAError where e.code == .userCancel || e.code == .appCancel || e.code == .systemCancel {
            message = tr("Abgebrochen.", "Canceled.")
        } catch {
            message = error.localizedDescription
        }
    }
}

/// Puts the lock screen above everything the app shows. The view under it (App.swift) lies
/// below every sheet and full-screen cover: a remote screen, a web page or the host editor
/// that was open would stay visible and usable. A window of its own covers them all.
@MainActor
final class LockCover {
    private var windows: [UIWindow] = []
    private var before: UIWindow?
    private var asked = false

    /// `hidden`: the app is not in front (the app switcher takes its picture then).
    func update(_ lock: AppLock, hidden: Bool) {
        let wanted = lock.locked || (lock.enabled && hidden)
        guard wanted else {
            guard !windows.isEmpty else { return }
            windows.forEach { $0.isHidden = true }
            windows = []
            if asked { before?.makeKey() }
            before = nil
            asked = false
            return
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        for scene in scenes where !windows.contains(where: { $0.windowScene === scene }) {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = .dark
            window.rootViewController = UIHostingController(rootView: LockScreen().environmentObject(lock).tint(Haus.mint))
            window.isHidden = false
            windows.append(window)
        }
        // Really locked, not just out of sight for a moment: the keys go to the lock screen,
        // not to what lies under it.
        if lock.locked, !asked, let window = windows.first {
            asked = true
            before = scenes.flatMap(\.windows).first { $0.isKeyWindow && !windows.contains($0) }
            before?.endEditing(true)
            window.makeKey()
        }
    }
}

struct LockScreen: View {
    @EnvironmentObject var lock: AppLock

    var body: some View {
        VStack(spacing: 18) {
            Image(systemName: "lock.fill")
                .font(.largeTitle)
                .foregroundStyle(Haus.mint)
                .frame(width: 92, height: 92)
                .background { RoundedRectangle(cornerRadius: 22).fill(Haus.mintFlaeche).overlay(RoundedRectangle(cornerRadius: 22).strokeBorder(Haus.mintLinie)) }
                .accessibilityHidden(true)
            Text(tr("Remotes! Commander ist gesperrt", "Remotes! Commander is locked")).font(.title2.weight(.semibold))
            Text(tr("Hosts und offene Verbindungen sind verdeckt.", "Hosts and open connections are hidden.")).foregroundStyle(Haus.leise)
            if lock.busy {
                ProgressView().frame(minHeight: 48)
            } else {
                Button {
                    Task { await lock.unlock() }
                } label: {
                    Label(tr("Mit \(lock.methodName) entsperren", "Unlock with \(lock.methodName)"), systemImage: lock.methodName == "Face ID" ? "faceid" : lock.methodName == "Touch ID" ? "touchid" : "lock.open")
                }
                .buttonStyle(.haupt)
            }
            if let m = lock.message {
                Label { Text(m) } icon: { HausForm(.gelb) }.font(.subheadline)
            }
        }
        .multilineTextAlignment(.center)
        .foregroundStyle(Haus.text)
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Haus.grund.ignoresSafeArea())
    }
}
