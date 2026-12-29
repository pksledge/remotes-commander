import RDKern
import UIKit

// RustDesk's servers vouch for the other end with a signed key; only then is the connection
// encrypted as well. Without that the link stops before anything is signed in
// (`waitsUnproven`), and what happens then is the person's choice (Safety.rustdeskUnproven).

enum RustDeskProof {
    static var refusal: String {
        tr("Die Gegenstelle ließ sich nicht prüfen, und die Verbindung ist nicht verschlüsselt. Es wurde kein Kennwort gesendet. (Einstellungen › Sicherheit und Freigaben)",
           "The other end could not be checked, and the connection is not encrypted. No password was sent. (Settings › Security and sharing)")
    }

    /// Asks over whatever is on the screen; false if nobody can be asked.
    @MainActor static func ask(_ peer: String) async -> Bool {
        guard let top = await TopNote.settledTop() else { return false }
        return await withCheckedContinuation { done in
            let a = UIAlertController(title: tr("Gegenstelle nicht geprüft", "Other end not checked"),
                                      message: tr("RustDesk-ID \(peer): Es ließ sich nicht bestätigen, dass es dieser Rechner ist, und die Verbindung ist nicht verschlüsselt. Trotzdem anmelden?",
                                                  "RustDesk ID \(peer): it could not be confirmed that it is this computer, and the connection is not encrypted. Sign in anyway?"), preferredStyle: .alert)
            a.addAction(UIAlertAction(title: tr("Abbrechen", "Cancel"), style: .cancel) { _ in done.resume(returning: false) })
            a.addAction(UIAlertAction(title: tr("Trotzdem verbinden", "Connect anyway"), style: .destructive) { _ in done.resume(returning: true) })
            top.present(a, animated: true)
        }
    }
}
