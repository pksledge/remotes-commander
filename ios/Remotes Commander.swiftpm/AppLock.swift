import SwiftUI
import LocalAuthentication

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
        default: return "Gerätecode"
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
        ctx.localizedCancelTitle = "Abbrechen"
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
            if try await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Remotes! Commander entsperren") {
                locked = false
                message = nil
            }
        } catch let e as LAError where e.code == .userCancel || e.code == .appCancel || e.code == .systemCancel {
            message = "Abgebrochen."
        } catch {
            message = error.localizedDescription
        }
    }
}

struct LockScreen: View {
    @EnvironmentObject var lock: AppLock

    var body: some View {
        ZStack {
            Theme.terminal.ignoresSafeArea()
            VStack(spacing: 18) {
                RoundedRectangle(cornerRadius: 22)
                    .fill(Theme.accent)
                    .frame(width: 92, height: 92)
                    .overlay(Text(">_").font(.system(size: 38, weight: .semibold, design: .monospaced)).foregroundStyle(Theme.terminal))
                Text("Remotes! Commander ist gesperrt").font(.title2.weight(.semibold))
                Text("Entsperren mit \(lock.methodName).").foregroundStyle(.secondary)
                if lock.busy {
                    ProgressView()
                } else {
                    Button {
                        Task { await lock.unlock() }
                    } label: {
                        Label("Entsperren", systemImage: lock.methodName == "Face ID" ? "faceid" : lock.methodName == "Touch ID" ? "touchid" : "lock.open")
                            .frame(minWidth: 200)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Theme.accent)
                    .foregroundStyle(Theme.terminal)
                }
                if let m = lock.message {
                    Text(m).font(.footnote).foregroundStyle(Theme.warn)
                }
            }
            .padding()
        }
    }
}
