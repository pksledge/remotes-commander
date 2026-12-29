import Foundation
import RDKernC

/// One connection to a RustDesk peer: the Swift face of rdkern (ios/rdkern).
///
/// Every call returns at once; what waits for the network runs on threads of the Rust
/// library. Ask `status()` a few times a second and copy the picture when its number
/// changed.
///
/// Sendable although it holds a pointer: the Rust side guards everything behind it
/// with a lock, and every function may be called from any thread.
public final class RustDeskLink: @unchecked Sendable {
    public enum Status: Int32, Sendable {
        case connecting = 0
        case needPassword = 1
        case need2fa = 2
        /// The last 2FA code was wrong; the peer waits for another one.
        case need2faAgain = 3
        case connected = 4
        case failed = 5
        /// Was connected, then the link ended.
        case closed = 6
    }

    public enum MouseKind: Int32, Sendable { case move = 0, down = 1, up = 2 }
    public enum Button: Int32, Sendable { case none = 0, left = 1, right = 2, middle = 4 }

    /// Modifier keys held with a click or a key.
    public struct Modifiers: OptionSet, Sendable {
        public let rawValue: Int32
        public init(rawValue: Int32) { self.rawValue = rawValue }
        public static let shift = Modifiers(rawValue: 1)
        public static let control = Modifiers(rawValue: 2)
        public static let alt = Modifiers(rawValue: 4)
        public static let meta = Modifiers(rawValue: 8)
    }

    /// Special keys (RustDesk's own numbers).
    public enum Key: Int32, Sendable {
        case backspace = 2, delete = 5, down = 6, end = 7, escape = 8
        case f1 = 9, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12
        case home = 21, left = 22, pageDown = 25, pageUp = 26, enter = 27, right = 28, space = 30, tab = 31, up = 32
        case insert = 58
    }

    /// Whether this build can show the picture (the video decoder is linked in).
    public static var hasVideo: Bool { rdk_has_video() }

    private let handle: OpaquePointer

    /// Starts reaching `peer`. Empty `rendezvous`: RustDesk's public servers with `key`.
    /// Without a password the link stops at `.needPassword`. `trust` is what `takeTrust()`
    /// gave after an earlier login to this peer (empty = nothing kept).
    public init?(rendezvous: String, relay: String, key: String, peer: String, password: String, name: String, deviceID: Data, trust: String = "") {
        let h: OpaquePointer? = deviceID.withUnsafeBytes { raw in
            rdk_start(rendezvous, relay, key, peer, password, name, raw.bindMemory(to: UInt8.self).baseAddress, Int32(raw.count), trust)
        }
        guard let h else { return nil }
        handle = h
    }

    private init(handle: OpaquePointer) {
        self.handle = handle
    }

    /// A file session to the peer: no picture, its folders and transfers (the `files…`
    /// calls). Signing in as with a screen session (`status`, `sendPassword`, `sendCode`).
    /// nil with the own core, which has no file session.
    public static func files(rendezvous: String, relay: String, key: String, peer: String, password: String, name: String) -> RustDeskLink? {
        guard let h = rdk_files_start(rendezvous, relay, key, peer, password, name) else { return nil }
        return RustDeskLink(handle: h)
    }

    /// Asks for a folder's entries ("/" on a Windows peer: its drives). The answer is
    /// the next `filesListing()`.
    public func filesList(_ path: String) {
        rdk_files_list(handle, path)
    }

    /// The newest listing as JSON (see rdkern.h); "" before the first one.
    public func filesListing() -> String {
        var cap: Int32 = 65536
        while true {
            var buf = [CChar](repeating: 0, count: Int(cap))
            let n = rdk_files_listing(handle, &buf, cap)
            if n < cap { return n > 0 ? String(cString: buf) : "" }
            cap = n + 1
        }
    }

    /// Full paths on both sides. Return the job's number for `filesJob`.
    public func filesDownload(remote: String, local: String) -> Int32 {
        rdk_files_download(handle, remote, local)
    }

    public func filesUpload(local: String, remote: String, replace: Bool) -> Int32 {
        rdk_files_upload(handle, local, remote, replace)
    }

    public func filesMakeFolder(_ path: String) -> Int32 {
        rdk_files_mkdir(handle, path)
    }

    public func filesRemove(_ path: String, folder: Bool) -> Int32 {
        rdk_files_remove(handle, path, folder)
    }

    public func filesRename(_ path: String, to name: String) -> Int32 {
        rdk_files_rename(handle, path, name)
    }

    public enum JobState: Sendable, Equatable {
        case running
        case done
        case failed(String)
    }

    /// Where a job stands, and its bytes (total 0 = not known yet).
    public func filesJob(_ id: Int32) -> (state: JobState, done: UInt64, total: UInt64) {
        var done: UInt64 = 0
        var total: UInt64 = 0
        var code: Int32 = 0
        let text = read { code = rdk_files_job(handle, id, &done, &total, $0, $1) }
        switch code {
        case 0: return (.running, done, total)
        case 1: return (.done, done, total)
        default: return (.failed(text.isEmpty ? "Die Gegenstelle hat abgelehnt." : text), done, total)
        }
    }

    public func filesCancel(_ id: Int32) {
        rdk_files_cancel(handle, id)
    }

    /// A link without a peer that shows a moving test pattern of that size at that
    /// rate – for trying the display.
    public static func pattern(width: Int, height: Int, fps: Int) -> RustDeskLink? {
        rdk_start_pattern(Int32(clamping: width), Int32(clamping: height), Int32(clamping: fps)).map(RustDeskLink.init(handle:))
    }

    deinit {
        rdk_free(handle)
    }

    private func read(_ capacity: Int = 512, _ fill: (UnsafeMutablePointer<CChar>, Int32) -> Void) -> String {
        var buf = [CChar](repeating: 0, count: capacity)
        fill(&buf, Int32(capacity))
        return String(cString: buf)
    }

    /// Where the link stands, and the text to it (the step, or why it failed or ended).
    public func status() -> (Status, String) {
        var code: Int32 = 0
        let text = read { code = rdk_status(handle, $0, $1) }
        return (Status(rawValue: code) ?? .failed, text)
    }

    /// The ID server could not vouch for the peer, and the link is not encrypted. Nothing was
    /// signed in; the link waits for `goOn()` or `close()`.
    public var waitsUnproven: Bool { rdk_secured(handle) == 2 }

    public func goOn() {
        rdk_go_on(handle)
    }

    public func submit(password: String) {
        rdk_password(handle, password)
    }

    public func submit(code: String, trust: Bool) {
        rdk_code(handle, code, trust)
    }

    /// After a login that asked the peer to trust this device: what the peer handed over
    /// so the code isn't asked next time. To be kept safely and passed to `init` for
    /// this peer. Given out once; nil when there is nothing new.
    public func takeTrust() -> String? {
        var n: Int32 = 0
        let text = read(256) { n = rdk_trust_take(handle, $0, $1) }
        return n > 0 ? text : nil
    }

    /// The peer's pointer, if its look changed since number `after`: the new number and
    /// the look; nil while it stays as it was.
    public func cursor(after: UInt64) -> (number: UInt64, cursor: RemoteCursor)? {
        var kind: Int32 = 0, w: Int32 = 0, h: Int32 = 0, x: Int32 = 0, y: Int32 = 0
        let n = rdk_cursor(handle, &kind, &w, &h, &x, &y, nil, 0)
        guard n != after else { return nil }
        guard kind == 2 else { return (n, .arrow) }
        // A larger buffer than asked: the look may have changed in between.
        var bytes = [UInt8](repeating: 0, count: max(Int(w) * Int(h) * 4, 1) * 4)
        let again = bytes.withUnsafeMutableBufferPointer {
            rdk_cursor(handle, &kind, &w, &h, &x, &y, $0.baseAddress, Int32(clamping: $0.count))
        }
        // Grew beyond the buffer in between: nothing taken over, the next call tries again.
        if kind == 2, Int(w) * Int(h) * 4 > bytes.count { return nil }
        guard kind == 2, let shape = RemoteCursor.shape(rgba: bytes, width: Int(w), height: Int(h), hotX: Int(x), hotY: Int(y))
        else { return (again, .arrow) }
        return (again, shape)
    }

    /// The newest picture's number (0 = none yet) and its size in pixels.
    public func frameInfo() -> (number: UInt64, width: Int, height: Int) {
        var w: Int32 = 0
        var h: Int32 = 0
        let n = rdk_frame_info(handle, &w, &h)
        return (n, Int(w), Int(h))
    }

    /// Waits until there is a newer picture than number `after`, the link ended or the
    /// time is up; returns the newest picture's number. For a thread of its own, never
    /// the main thread.
    public func waitFrame(after: UInt64, timeoutMs: Int32) -> UInt64 {
        rdk_frame_wait(handle, after, timeoutMs)
    }

    /// Copies the newest picture (blue, green, red, 255) into `buffer`; returns its
    /// number, 0 if there is none or the buffer is too small.
    public func copyFrame(into buffer: UnsafeMutableRawBufferPointer) -> UInt64 {
        guard let base = buffer.bindMemory(to: UInt8.self).baseAddress else { return 0 }
        return rdk_frame_copy(handle, base, Int32(clamping: buffer.count))
    }

    /// The shown display: where it sits among the peer's displays, and its size. Mouse
    /// positions are in these coordinates.
    public func display() -> (x: Int, y: Int, width: Int, height: Int) {
        var x: Int32 = 0, y: Int32 = 0, w: Int32 = 0, h: Int32 = 0
        rdk_display(handle, &x, &y, &w, &h)
        return (Int(x), Int(y), Int(w), Int(h))
    }

    public func displays() -> (count: Int, current: Int) {
        var current: Int32 = 0
        let n = rdk_displays(handle, &current)
        return (Int(n), Int(current))
    }

    public func switchDisplay(_ index: Int) {
        rdk_switch_display(handle, Int32(index))
    }

    /// "user@host · platform version".
    public func peer() -> String {
        read { _ = rdk_peer(handle, $0, $1) }
    }

    /// Codec and frame rate, and a note of the peer if there is one.
    public func stats() -> String {
        read { _ = rdk_stats(handle, $0, $1) }
    }

    public func mouse(_ kind: MouseKind, button: Button = .none, x: Int, y: Int, modifiers: Modifiers = []) {
        rdk_mouse(handle, kind.rawValue, button.rawValue, Int32(clamping: x), Int32(clamping: y), modifiers.rawValue)
    }

    /// Wheel steps (positive = up / left).
    public func wheel(dx: Int, dy: Int) {
        rdk_wheel(handle, Int32(clamping: dx), Int32(clamping: dy))
    }

    /// Typed text, as the keyboard produced it.
    public func type(_ text: String) {
        rdk_text(handle, text)
    }

    public func press(_ key: Key, modifiers: Modifiers = []) {
        rdk_key(handle, key.rawValue, modifiers.rawValue)
    }

    /// A letter or digit with modifiers, for shortcuts like Ctrl+C.
    public func press(_ character: Character, modifiers: Modifiers) {
        guard let scalar = character.unicodeScalars.first else { return }
        rdk_char(handle, scalar.value, modifiers.rawValue)
    }

    public func ctrlAltDel() {
        rdk_ctrl_alt_del(handle)
    }

    public func sendClipboard(_ text: String) {
        rdk_clipboard_send(handle, text)
    }

    /// Text the peer put on its clipboard since the last call.
    public func takeClipboard() -> String? {
        var n: Int32 = 0
        let text = read(16384) { n = rdk_clipboard_take(handle, $0, $1) }
        return n > 0 ? text : nil
    }

    /// Ends the link. The object can still be asked for its status.
    public func close() {
        rdk_close(handle)
    }
}
