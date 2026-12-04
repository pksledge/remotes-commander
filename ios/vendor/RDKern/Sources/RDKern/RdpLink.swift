import Foundation
import RDKernC

/// One Remote Desktop connection to a Windows machine: the Swift face of the RDP part
/// of rdkern (ios/rdkern/src/rdp.rs, vendor/rdp_core).
///
/// The sign-in happens while connecting (NLA), so user and password go in at the start.
/// Every call returns at once; ask `status()` a few times a second and copy the picture
/// when its number changed.
///
/// Sendable although it holds a pointer: the Rust side guards everything behind it
/// with a lock, and every function may be called from any thread.
public final class RdpLink: @unchecked Sendable {
    public enum Status: Int32, Sendable {
        case connecting = 0
        case connected = 1
        case failed = 2
        /// The machine shows another certificate than the remembered one; nothing was signed in.
        case certificateChanged = 3
        /// User or password refused, or the account may not sign in remotely.
        case signInRefused = 4
        /// Was connected, then the session ended.
        case closed = 5
    }

    public enum MouseKind: Int32, Sendable { case move = 0, down = 1, up = 2 }
    public enum Button: Int32, Sendable { case none = 0, left = 1, right = 2, middle = 4 }

    /// Modifier keys held with a key (`meta` is the Windows key).
    public struct Modifiers: OptionSet, Sendable {
        public let rawValue: Int32
        public init(rawValue: Int32) { self.rawValue = rawValue }
        public static let shift = Modifiers(rawValue: 1)
        public static let control = Modifiers(rawValue: 2)
        public static let alt = Modifiers(rawValue: 4)
        public static let meta = Modifiers(rawValue: 8)
    }

    /// Keys by scan code (set 1; extended keys with 0xE000 added).
    public enum Key: Int32, Sendable {
        case escape = 0x01, backspace = 0x0E, tab = 0x0F, enter = 0x1C, space = 0x39
        case f1 = 0x3B, f2, f3, f4, f5, f6, f7, f8, f9, f10
        case f11 = 0x57, f12 = 0x58
        case home = 0xE047, up = 0xE048, pageUp = 0xE049, left = 0xE04B, right = 0xE04D
        case end = 0xE04F, down = 0xE050, pageDown = 0xE051, insert = 0xE052, delete = 0xE053
        case windows = 0xE05B
    }

    private let handle: OpaquePointer

    /// Starts connecting. `port` 0 = 3389, `domain` may be empty, `width`/`height` are
    /// the desktop size to ask for, `knownCertificate` the fingerprint this device
    /// remembers for the machine (empty = none yet). `scale`: how much larger the machine
    /// draws, in percent (200 with a Retina screen's pixels as the size; 0 = as usual).
    /// `audio`: the sound comes here (`pullAudio`).
    public init?(host: String, port: Int, user: String, password: String, domain: String, width: Int, height: Int, knownCertificate: String, name: String, scale: Int = 0, audio: Bool = false) {
        guard let h = rdp_start2(host, Int32(clamping: port), user, password, domain, Int32(clamping: width), Int32(clamping: height), knownCertificate, name, Int32(clamping: scale), audio ? 1 : 0) else { return nil }
        handle = h
    }

    /// The other side's sound for the loudspeaker: `frames` frames, `channels` floats each,
    /// at `rate`; silence where there is none. Returns the frames that had sound.
    @discardableResult
    public func pullAudio(into buffer: UnsafeMutablePointer<Float>, frames: Int, rate: Int, channels: Int) -> Int {
        Int(rdp_audio_pull(handle, buffer, Int32(clamping: frames), Int32(clamping: rate), Int32(clamping: channels)))
    }

    deinit {
        rdp_free(handle)
    }

    private func read(_ capacity: Int = 512, _ fill: (UnsafeMutablePointer<CChar>, Int32) -> Void) -> String {
        var buf = [CChar](repeating: 0, count: capacity)
        fill(&buf, Int32(capacity))
        return String(cString: buf)
    }

    /// Where the link stands, and the text to it (the step, or why it failed or ended).
    public func status() -> (Status, String) {
        var code: Int32 = 0
        let text = read { code = rdp_status(handle, $0, $1) }
        return (Status(rawValue: code) ?? .failed, text)
    }

    /// The certificate the machine showed (SHA-256 in hex); empty until it is known.
    public func certificate() -> String {
        read { _ = rdp_certificate(handle, $0, $1) }
    }

    /// The newest picture's number (0 = none yet) and the desktop's size in pixels.
    public func frameInfo() -> (number: UInt64, width: Int, height: Int) {
        var w: Int32 = 0
        var h: Int32 = 0
        let n = rdp_frame_info(handle, &w, &h)
        return (n, Int(w), Int(h))
    }

    /// Waits until there is a newer picture than number `after`, the link ended or the
    /// time is up; returns the newest picture's number. For a thread of its own, never
    /// the main thread.
    public func waitFrame(after: UInt64, timeoutMs: Int32) -> UInt64 {
        rdp_frame_wait(handle, after, timeoutMs)
    }

    /// Copies the newest picture (red, green, blue, 255) into `buffer`; returns its
    /// number, 0 if there is none or the buffer is too small.
    public func copyFrame(into buffer: UnsafeMutableRawBufferPointer) -> UInt64 {
        guard let base = buffer.bindMemory(to: UInt8.self).baseAddress else { return 0 }
        return rdp_frame_copy(handle, base, Int32(clamping: buffer.count))
    }

    /// The other side's pointer, if its look changed since number `after`: the new number
    /// and the look; nil while it stays as it was.
    public func pointer(after: UInt64) -> (number: UInt64, cursor: RemoteCursor)? {
        var kind: Int32 = 0, w: Int32 = 0, h: Int32 = 0, x: Int32 = 0, y: Int32 = 0
        let n = rdp_pointer(handle, &kind, &w, &h, &x, &y, nil, 0)
        guard n != after else { return nil }
        switch kind {
        case 1: return (n, .hidden)
        case 2:
            // A larger buffer than asked: the look may have changed in between.
            var bytes = [UInt8](repeating: 0, count: max(Int(w) * Int(h) * 4, 1) * 4)
            let again = bytes.withUnsafeMutableBufferPointer {
                rdp_pointer(handle, &kind, &w, &h, &x, &y, $0.baseAddress, Int32(clamping: $0.count))
            }
            // Grew beyond the buffer in between: nothing taken over, the next call tries again.
            if kind == 2, Int(w) * Int(h) * 4 > bytes.count { return nil }
            guard kind == 2, let shape = RemoteCursor.shape(rgba: bytes, width: Int(w), height: Int(h), hotX: Int(x), hotY: Int(y))
            else { return (again, .arrow) }
            return (again, shape)
        default: return (n, .arrow)
        }
    }

    /// Positions are pixels of the remote desktop.
    public func mouse(_ kind: MouseKind, button: Button = .none, x: Int, y: Int) {
        rdp_mouse(handle, kind.rawValue, button.rawValue, Int32(clamping: x), Int32(clamping: y))
    }

    /// Wheel steps (`dy` positive = up, `dx` positive = right).
    public func wheel(dx: Int, dy: Int) {
        rdp_wheel(handle, Int32(clamping: dx), Int32(clamping: dy))
    }

    /// Typed text, character by character, whatever keyboard layout the machine has.
    public func type(_ text: String) {
        rdp_text(handle, text)
    }

    public func press(_ key: Key, modifiers: Modifiers = []) {
        rdp_key(handle, key.rawValue, modifiers.rawValue)
    }

    /// A letter or digit with modifiers, for shortcuts like Ctrl+C. The key is found by
    /// its US position: on a machine with a German layout Y and Z are the other way round.
    public func press(_ character: Character, modifiers: Modifiers) {
        guard let scalar = character.unicodeScalars.first else { return }
        rdp_char(handle, scalar.value, modifiers.rawValue)
    }

    public func ctrlAltDel() {
        rdp_ctrl_alt_del(handle)
    }

    /// Offers this text as the clipboard over there: whoever pastes there gets it.
    public func sendClipboard(_ text: String) {
        rdp_clipboard_send(handle, text)
    }

    /// Text copied over there since the last call.
    public func takeClipboard() -> String? {
        var n: Int32 = 0
        let text = read(65536) { n = rdp_clipboard_take(handle, $0, $1) }
        return n > 0 ? text : nil
    }

    /// Whether the machine takes another desktop size while connected (known a moment
    /// after connecting).
    public func resizable() -> Bool {
        rdp_resizable(handle) != 0
    }

    /// Asks for another desktop size in pixels; `frameInfo()` reports it once it is there.
    public func resize(width: Int, height: Int) {
        rdp_resize(handle, Int32(clamping: width), Int32(clamping: height))
    }

    /// Ends the link. The object can still be asked for its status.
    public func close() {
        rdp_close(handle)
    }
}
