import SwiftUI
import UIKit
import CryptoKit
import CommonCrypto
import Security

// The built-in VNC viewer: RFB 3.8 (also 3.3/3.7), sign-in with nothing, the VNC
// password (type 2) or the Mac's user name and password (Apple's type 30), pictures as
// Raw, CopyRect or Hextile. The same rules as the Windows app's viewer (src/vnc).

struct VNCTarget: Identifiable, Hashable {
    let id = UUID()
    let title: String
    let host: String
    let port: Int
    let user: String
    let password: String
    let viewOnly: Bool
}

/// A picture handed from the network thread to the screen.
struct VNCFrame: @unchecked Sendable {
    let image: CGImage
}

enum VNCState: Sendable, Equatable {
    case connecting
    case connected(String)
    case closed(String)
}

struct VNCError: Error {
    let text: String
}

// MARK: - Small numbers for Apple's sign-in

/// An unsigned big number, enough for the Diffie-Hellman of Apple's VNC sign-in.
struct BigNum {
    var limbs: [UInt32] // little-endian

    init(_ bytes: [UInt8]) {
        var l: [UInt32] = []
        var i = bytes.count
        while i > 0 {
            var v: UInt32 = 0
            let start = max(0, i - 4)
            for b in bytes[start..<i] { v = (v << 8) | UInt32(b) }
            l.append(v)
            i = start
        }
        limbs = l
        trim()
    }

    init(limbs: [UInt32]) {
        self.limbs = limbs
        trim()
    }

    mutating func trim() {
        while let last = limbs.last, last == 0 { limbs.removeLast() }
    }

    var isZero: Bool { limbs.isEmpty }
    var bitCount: Int {
        guard let top = limbs.last else { return 0 }
        return (limbs.count - 1) * 32 + (32 - top.leadingZeroBitCount)
    }

    func bit(_ i: Int) -> Bool {
        let w = i / 32
        return w < limbs.count && (limbs[w] >> UInt32(i % 32)) & 1 == 1
    }

    func bytes(_ n: Int) -> [UInt8] {
        var out = [UInt8](repeating: 0, count: n)
        for i in 0..<n {
            let w = i / 4
            if w < limbs.count { out[n - 1 - i] = UInt8((limbs[w] >> UInt32((i % 4) * 8)) & 0xff) }
        }
        return out
    }

    static func cmp(_ a: BigNum, _ b: BigNum) -> Int {
        if a.limbs.count != b.limbs.count { return a.limbs.count < b.limbs.count ? -1 : 1 }
        var i = a.limbs.count - 1
        while i >= 0 {
            if a.limbs[i] != b.limbs[i] { return a.limbs[i] < b.limbs[i] ? -1 : 1 }
            i -= 1
        }
        return 0
    }

    static func mul(_ a: BigNum, _ b: BigNum) -> BigNum {
        if a.isZero || b.isZero { return BigNum(limbs: []) }
        var r = [UInt32](repeating: 0, count: a.limbs.count + b.limbs.count)
        for i in 0..<a.limbs.count {
            var carry: UInt64 = 0
            let ai = UInt64(a.limbs[i])
            for j in 0..<b.limbs.count {
                let t = ai * UInt64(b.limbs[j]) + UInt64(r[i + j]) + carry
                r[i + j] = UInt32(t & 0xffff_ffff)
                carry = t >> 32
            }
            r[i + b.limbs.count] = UInt32(carry)
        }
        return BigNum(limbs: r)
    }

    /// a mod m by shifting and subtracting, bit by bit.
    static func mod(_ a: BigNum, _ m: BigNum) -> BigNum {
        if cmp(a, m) < 0 { return a }
        var r = BigNum(limbs: [])
        var i = a.bitCount - 1
        while i >= 0 {
            r = r.shl1(a.bit(i))
            if cmp(r, m) >= 0 { r = r.sub(m) }
            i -= 1
        }
        return r
    }

    func shl1(_ low: Bool) -> BigNum {
        var out = [UInt32](repeating: 0, count: limbs.count + 1)
        var carry: UInt32 = low ? 1 : 0
        for i in 0..<limbs.count {
            out[i] = (limbs[i] << 1) | carry
            carry = limbs[i] >> 31
        }
        out[limbs.count] = carry
        return BigNum(limbs: out)
    }

    func sub(_ b: BigNum) -> BigNum {
        var out = limbs
        var borrow: Int64 = 0
        for i in 0..<out.count {
            var t = Int64(out[i]) - borrow - (i < b.limbs.count ? Int64(b.limbs[i]) : 0)
            if t < 0 { t += 1 << 32; borrow = 1 } else { borrow = 0 }
            out[i] = UInt32(t)
        }
        return BigNum(limbs: out)
    }

    static func powmod(_ base: BigNum, _ exp: BigNum, _ m: BigNum) -> BigNum {
        var result = BigNum(limbs: [1])
        var b = mod(base, m)
        for i in 0..<exp.bitCount {
            if exp.bit(i) { result = mod(mul(result, b), m) }
            b = mod(mul(b, b), m)
        }
        return result
    }
}

// MARK: - The connection

final class VNCClient: @unchecked Sendable {
    let target: VNCTarget
    var onState: (@Sendable (VNCState) -> Void)?
    var onFrame: (@Sendable (VNCFrame) -> Void)?

    private var input: InputStream?
    private var output: OutputStream?
    private let writeLock = NSLock()
    private var width = 0
    private var height = 0
    private var fb: [UInt8] = []
    private var running = true
    private(set) var size = CGSize.zero

    init(target: VNCTarget) {
        self.target = target
    }

    func start() {
        let t = Thread { [self] in
            do {
                try run()
            } catch let e as VNCError {
                onState?(.closed(e.text))
            } catch {
                onState?(.closed(error.localizedDescription))
            }
        }
        t.start()
    }

    func stop() {
        running = false
        input?.close()
        output?.close()
    }

    // MARK: reading and writing

    private func read(_ n: Int) throws -> [UInt8] {
        guard let input else { throw VNCError(text: "Keine Verbindung") }
        var out = [UInt8](repeating: 0, count: n)
        var got = 0
        while got < n {
            let k = out.withUnsafeMutableBufferPointer { p in input.read(p.baseAddress! + got, maxLength: n - got) }
            if k <= 0 {
                throw VNCError(text: running ? (input.streamError?.localizedDescription ?? "Der Server hat die Verbindung geschlossen") : "Beendet")
            }
            got += k
        }
        return out
    }

    private func u8() throws -> UInt8 { try read(1)[0] }
    private func u16() throws -> Int { let b = try read(2); return Int(b[0]) << 8 | Int(b[1]) }
    private func u32() throws -> UInt32 { let b = try read(4); return UInt32(b[0]) << 24 | UInt32(b[1]) << 16 | UInt32(b[2]) << 8 | UInt32(b[3]) }

    func write(_ bytes: [UInt8]) {
        writeLock.lock()
        defer { writeLock.unlock() }
        guard let output else { return }
        var sent = 0
        while sent < bytes.count {
            let k = bytes.withUnsafeBufferPointer { p in output.write(p.baseAddress! + sent, maxLength: bytes.count - sent) }
            if k <= 0 { return }
            sent += k
        }
    }

    private func be16(_ v: Int) -> [UInt8] { [UInt8((v >> 8) & 0xff), UInt8(v & 0xff)] }
    private func be32(_ v: UInt32) -> [UInt8] { [UInt8(v >> 24), UInt8((v >> 16) & 0xff), UInt8((v >> 8) & 0xff), UInt8(v & 0xff)] }

    // MARK: the session

    private func run() throws {
        onState?(.connecting)
        var i: InputStream?
        var o: OutputStream?
        Stream.getStreamsToHost(withName: target.host, port: target.port, inputStream: &i, outputStream: &o)
        guard let i, let o else { throw VNCError(text: "Keine Verbindung zu \(target.host)") }
        input = i
        output = o
        i.open()
        o.open()

        // Version
        let ver = try read(12)
        let minor = Int(String(decoding: ver[8..<11], as: UTF8.self)) ?? 3
        let use = minor >= 8 ? 8 : (minor >= 7 ? 7 : 3)
        write(Array(String(format: "RFB 003.%03d\n", use).utf8))

        // Security
        var type: UInt8
        if use >= 7 {
            let n = Int(try u8())
            if n == 0 { throw VNCError(text: try reason()) }
            let offered = try read(n)
            var ours: [UInt8] = target.password.isEmpty ? [1, 2] : [2, 1]
            if !target.user.trimmingCharacters(in: .whitespaces).isEmpty { ours.insert(30, at: 0) } else { ours.append(30) }
            guard let pick = ours.first(where: { offered.contains($0) }) else {
                throw VNCError(text: "Der Server verlangt eine Anmeldung, die diese App nicht kann (\(offered.map(String.init).joined(separator: ", ")))")
            }
            type = pick
            write([pick])
        } else {
            let t = try u32()
            if t == 0 { throw VNCError(text: try reason()) }
            type = UInt8(t & 0xff)
        }
        switch type {
        case 1: break
        case 2:
            if target.password.isEmpty { throw VNCError(text: "Der Server verlangt ein VNC-Kennwort – im Host eintragen") }
            let challenge = try read(16)
            write(Self.vncAuth(password: target.password, challenge: challenge))
        case 30:
            try appleSignIn()
        default:
            throw VNCError(text: "Anmeldeart \(type) wird nicht unterstützt")
        }
        if use >= 8 || type != 1 {
            if try u32() != 0 {
                throw VNCError(text: use >= 8 ? (try reason()) : "Anmeldung abgelehnt")
            }
        }

        // Init
        write([1]) // shared
        width = try u16()
        height = try u16()
        _ = try read(16)
        let nameLen = Int(try u32())
        let name = String(decoding: try read(min(nameLen, 4096)), as: UTF8.self)
        fb = [UInt8](repeating: 0, count: width * height * 4)
        size = CGSize(width: width, height: height)

        // 32 bits, little-endian true colour: bytes B, G, R, x in memory.
        write([0, 0, 0, 0, 32, 24, 0, 1] + be16(255) + be16(255) + be16(255) + [16, 8, 0, 0, 0, 0])
        let encodings: [Int32] = [5, 1, 0, -223] // Hextile, CopyRect, Raw, DesktopSize
        var setEnc: [UInt8] = [2, 0] + be16(encodings.count)
        for e in encodings { setEnc += be32(UInt32(bitPattern: e)) }
        write(setEnc)
        onState?(.connected(name))
        request(incremental: false)

        while running {
            let msg = try u8()
            switch msg {
            case 0:
                _ = try u8()
                let rects = try u16()
                for _ in 0..<rects {
                    let x = try u16(), y = try u16(), w = try u16(), h = try u16()
                    let enc = Int32(bitPattern: try u32())
                    switch enc {
                    case 0: try raw(x, y, w, h)
                    case 1: try copyRect(x, y, w, h)
                    case 5: try hextile(x, y, w, h)
                    case -223:
                        width = w
                        height = h
                        fb = [UInt8](repeating: 0, count: w * h * 4)
                        size = CGSize(width: w, height: h)
                    default:
                        throw VNCError(text: "Unbekannte Bildkodierung \(enc)")
                    }
                }
                publish()
                request(incremental: true)
            case 1:
                _ = try read(3)
                let n = try u16()
                _ = try read(n * 6)
            case 2:
                break
            case 3:
                _ = try read(3)
                let n = Int(try u32())
                let text = String(decoding: try read(min(n, 1 << 20)), as: UTF8.self)
                DispatchQueue.main.async { UIPasteboard.general.string = text }
            default:
                throw VNCError(text: "Unbekannte Nachricht \(msg)")
            }
        }
    }

    private func reason() throws -> String {
        let n = Int(try u32())
        return String(decoding: try read(min(n, 4096)), as: UTF8.self)
    }

    private func request(incremental: Bool) {
        write([3, incremental ? 1 : 0] + be16(0) + be16(0) + be16(width) + be16(height))
    }

    private func publish() {
        let data = Data(fb)
        guard let provider = CGDataProvider(data: data as CFData),
              let img = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                                space: CGColorSpaceCreateDeviceRGB(),
                                bitmapInfo: CGBitmapInfo(rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue),
                                provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return }
        onFrame?(VNCFrame(image: img))
    }

    // MARK: pictures

    private func put(_ x: Int, _ y: Int, _ px: ArraySlice<UInt8>) {
        guard x < width, y < height else { return }
        let o = (y * width + x) * 4
        fb[o] = px[px.startIndex]
        fb[o + 1] = px[px.startIndex + 1]
        fb[o + 2] = px[px.startIndex + 2]
        fb[o + 3] = 255
    }

    private func fill(_ x: Int, _ y: Int, _ w: Int, _ h: Int, _ px: [UInt8]) {
        for yy in y..<min(y + h, height) {
            for xx in x..<min(x + w, width) {
                let o = (yy * width + xx) * 4
                fb[o] = px[0]; fb[o + 1] = px[1]; fb[o + 2] = px[2]; fb[o + 3] = 255
            }
        }
    }

    private func raw(_ x: Int, _ y: Int, _ w: Int, _ h: Int) throws {
        let data = try read(w * h * 4)
        for row in 0..<h {
            let yy = y + row
            guard yy < height else { continue }
            let src = row * w * 4
            let n = min(w, width - x) * 4
            if n <= 0 { continue }
            let dst = (yy * width + x) * 4
            fb.replaceSubrange(dst..<dst + n, with: data[src..<src + n])
        }
    }

    private func copyRect(_ x: Int, _ y: Int, _ w: Int, _ h: Int) throws {
        let sx = try u16(), sy = try u16()
        let old = fb
        for row in 0..<h {
            let s = ((sy + row) * width + sx) * 4
            let d = ((y + row) * width + x) * 4
            let n = w * 4
            guard sy + row < height, y + row < height, s + n <= old.count, d + n <= fb.count else { continue }
            fb.replaceSubrange(d..<d + n, with: old[s..<s + n])
        }
    }

    private func hextile(_ rx: Int, _ ry: Int, _ rw: Int, _ rh: Int) throws {
        var bg: [UInt8] = [0, 0, 0, 255]
        var fg: [UInt8] = [255, 255, 255, 255]
        var ty = ry
        while ty < ry + rh {
            let th = min(16, ry + rh - ty)
            var tx = rx
            while tx < rx + rw {
                let tw = min(16, rx + rw - tx)
                let sub = try u8()
                if sub & 1 != 0 {
                    try raw(tx, ty, tw, th)
                } else {
                    if sub & 2 != 0 { bg = try read(4) }
                    fill(tx, ty, tw, th, bg)
                    if sub & 4 != 0 { fg = try read(4) }
                    if sub & 8 != 0 {
                        let n = Int(try u8())
                        let colored = sub & 16 != 0
                        for _ in 0..<n {
                            let px = colored ? try read(4) : fg
                            let xy = try u8(), wh = try u8()
                            fill(tx + Int(xy >> 4), ty + Int(xy & 15), Int(wh >> 4) + 1, Int(wh & 15) + 1, px)
                        }
                    }
                }
                tx += 16
            }
            ty += 16
        }
    }

    // MARK: sign-in

    /// The VNC password answer: DES of the challenge with the password as key, each key
    /// byte's bits mirrored (VNC's way).
    static func vncAuth(password: String, challenge: [UInt8]) -> [UInt8] {
        var key = Array(password.utf8.prefix(8))
        while key.count < 8 { key.append(0) }
        key = key.map { b in
            var r: UInt8 = 0
            for i in 0..<8 where b & (1 << i) != 0 { r |= 1 << (7 - i) }
            return r
        }
        var out = [UInt8](repeating: 0, count: 16)
        var moved = 0
        CCCrypt(CCOperation(kCCEncrypt), CCAlgorithm(kCCAlgorithmDES), CCOptions(kCCOptionECBMode), key, 8, nil, challenge, 16, &out, 16, &moved)
        return out
    }

    /// Apple's sign-in (type 30): Diffie-Hellman, MD5 of the shared secret as AES key,
    /// user name and password in 128 bytes, AES-128-ECB.
    private func appleSignIn() throws {
        let g = try u16()
        let n = try u16()
        guard n > 0, n <= 1024 else { throw VNCError(text: "Ungültige Schlüssellänge vom Mac") }
        let prime = try read(n)
        let serverPub = try read(n)
        let p = BigNum(prime)
        var secretBytes = [UInt8](repeating: 0, count: 32)
        _ = SecRandomCopyBytes(kSecRandomDefault, 32, &secretBytes)
        let x = BigNum(secretBytes)
        let clientPub = BigNum.powmod(BigNum(limbs: [UInt32(g)]), x, p).bytes(n)
        let shared = BigNum.powmod(BigNum(serverPub), x, p).bytes(n)
        let key = Array(Insecure.MD5.hash(data: Data(shared)))
        var creds = [UInt8](repeating: 0, count: 128)
        _ = SecRandomCopyBytes(kSecRandomDefault, 128, &creds)
        let u = Array(target.user.trimmingCharacters(in: .whitespaces).utf8.prefix(63))
        let pw = Array(target.password.utf8.prefix(63))
        creds.replaceSubrange(0..<u.count, with: u)
        creds[u.count] = 0
        creds.replaceSubrange(64..<64 + pw.count, with: pw)
        creds[64 + pw.count] = 0
        var enc = [UInt8](repeating: 0, count: 128)
        var moved = 0
        CCCrypt(CCOperation(kCCEncrypt), CCAlgorithm(kCCAlgorithmAES128), CCOptions(kCCOptionECBMode), key, 16, nil, creds, 128, &enc, 128, &moved)
        write(enc + clientPub)
    }

    // MARK: input

    func pointer(_ mask: UInt8, _ x: Int, _ y: Int) {
        if target.viewOnly { return }
        write([5, mask] + be16(max(0, min(x, width - 1))) + be16(max(0, min(y, height - 1))))
    }

    func key(_ sym: UInt32, _ down: Bool) {
        if target.viewOnly { return }
        write([4, down ? 1 : 0, 0, 0] + be32(sym))
    }

    func tap(_ sym: UInt32) {
        key(sym, true)
        key(sym, false)
    }

    func type(_ text: String) {
        for s in text.unicodeScalars {
            let v = s.value
            let sym: UInt32 = v == 10 ? 0xff0d : (v < 0x100 ? v : 0x0100_0000 + v)
            tap(sym)
        }
    }

    func clipboard(_ text: String) {
        let b = Array(text.utf8)
        write([6, 0, 0, 0] + be32(UInt32(b.count)) + b)
    }
}

// MARK: - The screen

@MainActor
final class VNCModel: ObservableObject {
    @Published var image: CGImage?
    @Published var state: VNCState = .connecting
    let client: VNCClient

    init(target: VNCTarget) {
        client = VNCClient(target: target)
        client.onFrame = { [weak self] f in
            Task { @MainActor in self?.image = f.image }
        }
        client.onState = { [weak self] s in
            Task { @MainActor in self?.state = s }
        }
        client.start()
    }
}

struct VNCScreen: View {
    let target: VNCTarget
    /// One side of a workspace: that screen has the button to close, this one doesn't.
    let embedded: Bool
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: VNCModel
    @State private var typing = ""
    @FocusState private var keyboard: Bool
    @State private var dragging = false
    @State private var scrollMode = false
    @State private var lastDrag: CGFloat = 0

    init(target: VNCTarget, embedded: Bool = false) {
        self.target = target
        self.embedded = embedded
        _model = StateObject(wrappedValue: VNCModel(target: target))
    }

    var body: some View {
        NavigationStack {
            GeometryReader { geo in
                ZStack {
                    Color.black.ignoresSafeArea()
                    if let img = model.image {
                        let fit = fitRect(CGSize(width: img.width, height: img.height), in: geo.size)
                        Image(decorative: img, scale: 1)
                            .resizable()
                            .frame(width: fit.width, height: fit.height)
                            .position(x: fit.midX, y: fit.midY)
                            .gesture(input(fit: fit))
                    } else {
                        VStack(spacing: 12) {
                            if case .closed(let why) = model.state {
                                Image(systemName: "exclamationmark.triangle").font(.largeTitle).foregroundStyle(.orange)
                                Text(why).multilineTextAlignment(.center).foregroundStyle(.secondary)
                            } else {
                                ProgressView()
                                Text("Verbindet mit \(target.host) …").foregroundStyle(.secondary)
                            }
                        }
                        .padding()
                    }
                    // The on-screen keyboard types into this field; what is typed goes over.
                    TextField("", text: $typing)
                        .focused($keyboard)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .opacity(0.01)
                        .frame(width: 1, height: 1)
                        .onChange(of: typing) { old, new in
                            if new.count < old.count {
                                model.client.tap(0xff08) // backspace
                            } else if new.count > old.count {
                                model.client.type(String(new.dropFirst(old.count)))
                            }
                            if new.count > 64 || new.isEmpty { typing = " " }
                        }
                        .onSubmit {
                            model.client.tap(0xff0d)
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
                            model.client.stop()
                            dismiss()
                        }
                    }
                }
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button {
                        scrollMode.toggle()
                    } label: {
                        Image(systemName: scrollMode ? "scroll.fill" : "scroll")
                    }
                    Menu {
                        Button("Esc") { model.client.tap(0xff1b) }
                        Button("Tab") { model.client.tap(0xff09) }
                        Button("Zwischenablage senden") {
                            if let t = UIPasteboard.general.string { model.client.clipboard(t) }
                        }
                    } label: {
                        Image(systemName: "command")
                    }
                    Button {
                        typing = " "
                        keyboard.toggle()
                    } label: {
                        Image(systemName: "keyboard")
                    }
                }
            }
        }
        .onDisappear { model.client.stop() }
    }

    private func fitRect(_ img: CGSize, in area: CGSize) -> CGRect {
        guard img.width > 0, img.height > 0 else { return .zero }
        let s = min(area.width / img.width, area.height / img.height)
        let w = img.width * s, h = img.height * s
        return CGRect(x: (area.width - w) / 2, y: (area.height - h) / 2, width: w, height: h)
    }

    /// From a point in the shown picture (its own coordinates) to the remote screen.
    private func remote(_ p: CGPoint, _ fit: CGRect) -> (Int, Int) {
        let size = model.client.size
        let x = Int(p.x / max(fit.width, 1) * size.width)
        let y = Int(p.y / max(fit.height, 1) * size.height)
        return (x, y)
    }

    /// Tap = click, long press = right click, drag = move with the button held – or,
    /// in scroll mode, the mouse wheel.
    private func input(fit: CGRect) -> some Gesture {
        let tap = SpatialTapGesture()
            .onEnded { e in
                let (x, y) = remote(e.location, fit)
                model.client.pointer(0, x, y)
                model.client.pointer(1, x, y)
                model.client.pointer(0, x, y)
            }
        let long = LongPressGesture(minimumDuration: 0.5)
            .sequenced(before: SpatialTapGesture(count: 1, coordinateSpace: .local))
            .onEnded { v in
                if case .second(_, let t?) = v {
                    let (x, y) = remote(t.location, fit)
                    model.client.pointer(4, x, y) // right button
                    model.client.pointer(0, x, y)
                }
            }
        let drag = DragGesture(minimumDistance: 8)
            .onChanged { v in
                let (x, y) = remote(v.location, fit)
                if scrollMode {
                    let step = v.translation.height - lastDrag
                    if abs(step) > 24 {
                        let (sx, sy) = remote(v.startLocation, fit)
                        model.client.pointer(step > 0 ? 8 : 16, sx, sy)
                        model.client.pointer(0, sx, sy)
                        lastDrag = v.translation.height
                    }
                    return
                }
                if !dragging {
                    dragging = true
                    let (sx, sy) = remote(v.startLocation, fit)
                    model.client.pointer(0, sx, sy)
                }
                model.client.pointer(1, x, y)
            }
            .onEnded { v in
                lastDrag = 0
                if scrollMode { return }
                let (x, y) = remote(v.location, fit)
                model.client.pointer(0, x, y)
                dragging = false
            }
        return drag.exclusively(before: long.exclusively(before: tap))
    }
}
