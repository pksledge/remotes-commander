import Foundation

// What the on-screen keyboard did to the hidden text field, as keys for the remote
// machine. Typing only ever adds a character at the end or takes one away – but
// dictation and the word suggestions rewrite what is already there ("hallo wie" turns
// into "Hallo, wie geht"). So the field's text is compared as a whole: what is the same
// at the start stays, the rest of the old text is deleted, the rest of the new typed.

enum TypedText {
    /// From what the remote machine has (`sent`) to what the field shows now: so many
    /// times backspace, then this text.
    static func steps(from sent: String, to shown: String) -> (backspaces: Int, text: String) {
        let (old, new) = (Array(sent), Array(shown))
        var same = 0
        while same < old.count, same < new.count, old[same] == new[same] { same += 1 }
        return (old.count - same, String(new[same...]))
    }

    /// The field starts with this, so that a backspace in an "empty" field still
    /// changes something and can be passed on.
    static let rest = " "

    /// Time to start the field afresh: it is empty (the backspace took the rest away)
    /// or has grown long. Never in the middle of a word – dictation is still busy there.
    static func startsAfresh(_ shown: String) -> Bool {
        shown.isEmpty || (shown.count > 400 && shown.last?.isWhitespace == true)
    }
}
