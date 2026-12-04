import RDKern
import SwiftUI
import UIKit
import UIKit.UIGestureRecognizerSubclass

// The picture of a remote screen (RustDesk, Remote Desktop) and the fingers on it.
//
// The pictures don't go through SwiftUI: at 30 a second, each of them several
// megabytes, that kept the main thread busy copying and SwiftUI busy comparing. A
// thread of its own waits for the next picture, wraps it as an image and hands it to a
// layer; the main thread only swaps the layer's contents.

/// Brings the pictures of a running session to a layer.
final class FrameFeed: @unchecked Sendable {
    /// Where the pictures come from. The calls run on the feed's own thread.
    struct Source: @unchecked Sendable {
        /// Waits for a picture newer than the given number (milliseconds at most).
        let wait: @Sendable (UInt64, Int32) -> UInt64
        let info: @Sendable () -> (number: UInt64, width: Int, height: Int)
        /// Copies the newest picture; returns its number, 0 if it didn't fit.
        let copy: @Sendable (UnsafeMutableRawBufferPointer) -> UInt64
        /// Blue-green-red (what the screen takes as it is) instead of red-green-blue.
        let bgra: Bool
    }

    /// Shows the pictures. Touched on the main thread only.
    let layer: CALayer = {
        let l = CALayer()
        l.contentsGravity = .resize
        l.magnificationFilter = .linear
        l.minificationFilter = .linear
        l.isOpaque = true
        l.backgroundColor = UIColor.black.cgColor
        // A new picture replaces the old one at once, without a cross-fade.
        l.actions = ["contents": NSNull(), "bounds": NSNull(), "position": NSNull()]
        return l
    }()

    private let lock = NSLock()
    private var run = 0
    private var latest: CGImage?
    private var scheduled = false
    private var size: (Int, Int) = (0, 0)
    private var shown = 0
    private var rate = 0
    private var rateSince = Date()
    private var onSize: (@MainActor (CGSize) -> Void)?

    /// Pictures put on screen in the last full second.
    var shownPerSecond: Int {
        lock.lock()
        defer { lock.unlock() }
        return rate
    }

    /// Starts showing what `source` delivers; `onSize` hears the picture's size when it
    /// is first known and whenever it changes.
    func start(_ source: Source, onSize: @escaping @MainActor (CGSize) -> Void) {
        lock.lock()
        run += 1
        let mine = run
        latest = nil
        scheduled = false
        size = (0, 0)
        shown = 0
        rate = 0
        rateSince = Date()
        self.onSize = onSize
        lock.unlock()
        let thread = Thread { [weak self] in self?.pump(source, mine) }
        thread.name = "Bild der Gegenstelle"
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    /// Stops; the thread ends by itself within its next wait.
    func stop() {
        lock.lock()
        run += 1
        latest = nil
        onSize = nil
        lock.unlock()
    }

    private func running(_ mine: Int) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return run == mine
    }

    private func pump(_ source: Source, _ mine: Int) {
        var last: UInt64 = 0
        while running(mine) {
            let number = source.wait(last, 250)
            guard number > last else { continue }
            let info = source.info()
            guard info.width > 0, info.height > 0 else {
                Thread.sleep(forTimeInterval: 0.01)
                continue
            }
            let bytes = info.width * info.height * 4
            let buffer = UnsafeMutableRawPointer.allocate(byteCount: bytes, alignment: 16)
            let copied = source.copy(UnsafeMutableRawBufferPointer(start: buffer, count: bytes))
            // 0: the picture changed its size between asking and copying – the next round takes it.
            guard copied != 0, let image = Self.image(buffer, info.width, info.height, bgra: source.bgra) else {
                buffer.deallocate()
                Thread.sleep(forTimeInterval: 0.005)
                continue
            }
            last = copied
            lock.lock()
            guard run == mine else {
                lock.unlock()
                return
            }
            latest = image
            let resized = size != (info.width, info.height)
            size = (info.width, info.height)
            let hand = !scheduled
            scheduled = true
            let notify = resized ? onSize : nil
            lock.unlock()
            if let notify {
                let s = CGSize(width: info.width, height: info.height)
                DispatchQueue.main.async { MainActor.assumeIsolated { notify(s) } }
            }
            // One hand-over at a time: if the main thread is busy, it takes the newest
            // picture when it gets to it and the ones in between are skipped.
            if hand {
                DispatchQueue.main.async { [weak self] in self?.present(mine) }
            }
        }
    }

    /// On the main thread: the newest picture becomes the layer's contents.
    private func present(_ mine: Int) {
        lock.lock()
        scheduled = false
        guard run == mine, let image = latest else {
            lock.unlock()
            return
        }
        latest = nil
        shown += 1
        if Date().timeIntervalSince(rateSince) >= 1 {
            rate = shown
            shown = 0
            rateSince = Date()
        }
        lock.unlock()
        layer.contents = image
    }

    /// Wraps the copied bytes as an image without copying them again; the image frees
    /// them when it goes.
    private static func image(_ buffer: UnsafeMutableRawPointer, _ width: Int, _ height: Int, bgra: Bool) -> CGImage? {
        let bytes = width * height * 4
        guard let provider = CGDataProvider(dataInfo: nil, data: buffer, size: bytes, releaseData: { _, data, _ in
            UnsafeMutableRawPointer(mutating: data).deallocate()
        }) else { return nil }
        let order: CGBitmapInfo = bgra
            ? CGBitmapInfo(rawValue: CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.noneSkipFirst.rawValue)
            : CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue)
        // Once the provider exists, it owns the buffer – also when the image fails.
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                       space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: order, provider: provider, decode: nil,
                       shouldInterpolate: true, intent: .defaultIntent)
    }
}

/// The layer of a feed as a view.
struct FrameView: UIViewRepresentable {
    let feed: FrameFeed

    final class Host: UIView {
        var shown: CALayer?

        override func layoutSubviews() {
            super.layoutSubviews()
            shown?.frame = bounds
        }
    }

    func makeUIView(context: Context) -> Host {
        let v = Host()
        v.backgroundColor = .black
        v.isUserInteractionEnabled = false
        attach(to: v)
        return v
    }

    func updateUIView(_ view: Host, context: Context) {
        if view.shown !== feed.layer { attach(to: view) }
    }

    private func attach(to view: Host) {
        view.shown?.removeFromSuperlayer()
        feed.layer.removeFromSuperlayer()
        feed.layer.frame = view.bounds
        feed.layer.contentsScale = view.traitCollection.displayScale
        view.layer.addSublayer(feed.layer)
        view.shown = feed.layer
    }
}

/// The remote picture, fitted into the room, with the fingers on it: either as a
/// touch screen (a tap clicks where the finger is) or as a trackpad that moves a
/// pointer (PointerPad).
struct RemoteSurface: View {
    let feed: FrameFeed
    /// The remote picture's size in its own pixels.
    let picture: CGSize
    let pointerMode: Bool
    let scrollMode: Bool
    @ObservedObject var pad: PointerPad
    /// Two fingers zoom and move the picture (SurfaceZoom.swift).
    @ObservedObject var zoom: SurfaceZoom
    /// What the other side's pointer looks like; the usual arrow until it says otherwise.
    var cursor: RemoteCursor = .arrow
    let send: (PointerEvent) -> Void

    @State private var dragging = false
    @State private var lastDrag: CGFloat = 0
    @State private var touching = false
    /// Two fingers are on the picture: the one-finger gestures send nothing meanwhile.
    @State private var twoFingers = false
    /// Where the last touch-mode drag stood (to let go of it when a second finger comes).
    @State private var dragAt: (Int, Int) = (0, 0)

    var body: some View {
        GeometryReader { geo in
            let fitted = Self.fit(picture, in: geo.size)
            let fit = zoom.rect(fitted: fitted, room: geo.size)
            ZStack(alignment: .topLeading) {
                Color.black
                FrameView(feed: feed)
                    .frame(width: fit.width, height: fit.height)
                    .offset(x: fit.minX, y: fit.minY)
                if pointerMode, picture.width > 0, picture.height > 0, cursor.kind == .shape, let image = cursor.image {
                    // The other side's own shape, at the picture's scale, its click point on the pointer.
                    let scale = fit.width / picture.width
                    Image(decorative: image, scale: 1)
                        .interpolation(scale >= 1.5 ? .none : .medium)
                        .resizable()
                        .frame(width: CGFloat(cursor.width) * scale, height: CGFloat(cursor.height) * scale)
                        .offset(x: fit.minX + (pad.position.x - CGFloat(cursor.hotX)) * scale,
                                y: fit.minY + (pad.position.y - CGFloat(cursor.hotY)) * scale)
                        .allowsHitTesting(false)
                } else if pointerMode, picture.width > 0, picture.height > 0, cursor.kind == .arrow {
                    PointerArrow()
                        .fill(.white)
                        .overlay(PointerArrow().stroke(.black, lineWidth: 1))
                        .frame(width: 14, height: 21)
                        .shadow(color: .black.opacity(0.5), radius: 1)
                        // The arrow's tip is the pointer.
                        .offset(x: fit.minX + pad.position.x / picture.width * fit.width,
                                y: fit.minY + pad.position.y / picture.height * fit.height)
                        .allowsHitTesting(false)
                }
            }
            .contentShape(Rectangle())
            .clipped()
            .gesture(pointerMode ? AnyGesture(trackpad(fit: fit).map { _ in () }) : AnyGesture(touch(fit: fit).map { _ in () }))
            .gesture(TwoFingerGesture(
                began: { point in
                    twoFingers = true
                    // What the first finger started is called off.
                    pad.cancel()
                    if dragging {
                        dragging = false
                        send(.up(.left, dragAt.0, dragAt.1))
                    }
                    zoom.begin(at: point, fitted: fitted, room: geo.size)
                },
                changed: { factor, point in zoom.change(factor: factor, at: point, fitted: fitted, room: geo.size) },
                ended: {
                    twoFingers = false
                    zoom.end()
                }
            ))
            .onAppear {
                pad.send = send
                pad.fit(picture)
                pad.scrolling = scrollMode
            }
            .onChange(of: picture) { _, size in pad.fit(size) }
            .onChange(of: scrollMode) { _, on in pad.scrolling = on }
            .onChange(of: pad.position) { _, p in
                // Zoomed in: the visible part follows the pointer to the edge.
                guard pointerMode, picture.width > 0, picture.height > 0 else { return }
                let r = zoom.rect(fitted: fitted, room: geo.size)
                zoom.keepVisible(CGPoint(x: r.minX + p.x / picture.width * r.width, y: r.minY + p.y / picture.height * r.height),
                                 fitted: fitted, room: geo.size)
            }
        }
    }

    static func fit(_ picture: CGSize, in room: CGSize) -> CGRect {
        guard picture.width > 0, picture.height > 0, room.width > 0, room.height > 0 else { return .zero }
        let s = min(room.width / picture.width, room.height / picture.height)
        let (w, h) = (picture.width * s, picture.height * s)
        return CGRect(x: (room.width - w) / 2, y: (room.height - h) / 2, width: w, height: h)
    }

    /// From a point of the view to the remote picture's pixels.
    private func remote(_ p: CGPoint, _ fit: CGRect) -> (Int, Int) {
        let x = (p.x - fit.minX) / max(fit.width, 1) * picture.width
        let y = (p.y - fit.minY) / max(fit.height, 1) * picture.height
        return (Int(min(max(x, 0), max(picture.width - 1, 0)).rounded()), Int(min(max(y, 0), max(picture.height - 1, 0)).rounded()))
    }

    /// The whole view is the trackpad: one gesture from finger down to finger up, the
    /// rest is decided by PointerPad.
    private func trackpad(fit: CGRect) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { v in
                guard !twoFingers else { return }
                if !touching {
                    touching = true
                    let number = pad.began()
                    // Still down and still in place after this time: held.
                    Task { @MainActor in
                        try? await Task.sleep(for: .milliseconds(450))
                        if pad.heldStill(number) { UIImpactFeedbackGenerator(style: .medium).impactOccurred() }
                    }
                }
                pad.moved(to: v.translation, scale: picture.width / max(fit.width, 1))
            }
            .onEnded { _ in
                touching = false
                pad.ended()
            }
    }

    /// The picture as a touch screen: tap = click there, long press = right click,
    /// drag = move with the button held – or, in scroll mode, the wheel.
    private func touch(fit: CGRect) -> some Gesture {
        let tap = SpatialTapGesture()
            .onEnded { e in
                guard !twoFingers else { return }
                let (x, y) = remote(e.location, fit)
                send(.down(.left, x, y))
                send(.up(.left, x, y))
            }
        let long = LongPressGesture(minimumDuration: 0.5)
            .sequenced(before: SpatialTapGesture(count: 1, coordinateSpace: .local))
            .onEnded { v in
                if case .second(_, let t?) = v {
                    let (x, y) = remote(t.location, fit)
                    send(.down(.right, x, y))
                    send(.up(.right, x, y))
                }
            }
        let drag = DragGesture(minimumDistance: 8)
            .onChanged { v in
                guard !twoFingers else { return }
                if scrollMode {
                    let step = v.translation.height - lastDrag
                    if abs(step) > PointerPad.wheelStep {
                        send(.wheel(step > 0 ? 1 : -1))
                        lastDrag = v.translation.height
                    }
                    return
                }
                if !dragging {
                    dragging = true
                    let (sx, sy) = remote(v.startLocation, fit)
                    send(.down(.left, sx, sy))
                }
                let (x, y) = remote(v.location, fit)
                dragAt = (x, y)
                send(.move(x, y))
            }
            .onEnded { v in
                lastDrag = 0
                if scrollMode || !dragging { return }
                let (x, y) = remote(v.location, fit)
                send(.up(.left, x, y))
                dragging = false
            }
        return drag.exclusively(before: long.exclusively(before: tap))
    }
}

/// Two fingers on the picture, as one gesture: where their middle is, and how many times
/// as far apart they are as when they started moving. One finger alone never starts it;
/// a third one is ignored.
final class TwoFingerRecognizer: UIGestureRecognizer {
    private var fingers: [UITouch] = []
    private var startMiddle: CGPoint = .zero
    private var startDistance: CGFloat = 1
    /// Distance now ÷ distance when the fingers started moving.
    private(set) var factor: CGFloat = 1

    private func measure() -> (middle: CGPoint, distance: CGFloat)? {
        guard fingers.count == 2, let v = view else { return nil }
        let a = fingers[0].location(in: v)
        let b = fingers[1].location(in: v)
        return (CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2), max(hypot(a.x - b.x, a.y - b.y), 1))
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        for t in touches where fingers.count < 2 && !fingers.contains(t) {
            fingers.append(t)
        }
        if state == .possible, let m = measure() {
            startMiddle = m.middle
            startDistance = m.distance
            factor = 1
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        guard let m = measure() else { return }
        factor = m.distance / startDistance
        if state == .possible {
            // A few points of wobble are still a two-finger tap, not a zoom.
            if hypot(m.middle.x - startMiddle.x, m.middle.y - startMiddle.y) > 6 || abs(m.distance - startDistance) > 6 {
                state = .began
            }
        } else {
            state = .changed
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) { lift(touches) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) { lift(touches) }

    private func lift(_ touches: Set<UITouch>) {
        fingers.removeAll { touches.contains($0) }
        if state == .began || state == .changed {
            if fingers.count < 2 { state = .ended }
        } else if fingers.isEmpty {
            state = .failed
        }
    }

    override func reset() {
        fingers = []
        factor = 1
    }
}

/// The recognizer above as a SwiftUI gesture; positions in the view's own coordinates.
struct TwoFingerGesture: UIGestureRecognizerRepresentable {
    let began: (CGPoint) -> Void
    let changed: (CGFloat, CGPoint) -> Void
    let ended: () -> Void

    /// Lets the recognizer run together with the one-finger gestures on the same view.
    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
            true
        }
    }

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator {
        Coordinator()
    }

    func makeUIGestureRecognizer(context: Context) -> TwoFingerRecognizer {
        let r = TwoFingerRecognizer()
        // The one-finger gestures hear the touches too; RemoteSurface calls them off.
        r.cancelsTouchesInView = false
        r.delegate = context.coordinator
        return r
    }

    func handleUIGestureRecognizerAction(_ recognizer: TwoFingerRecognizer, context: Context) {
        // With two fingers down this is the point between them.
        let middle = context.converter.location(in: .local)
        switch recognizer.state {
        case .began: began(middle)
        case .changed: changed(recognizer.factor, middle)
        case .ended, .cancelled, .failed: ended()
        default: break
        }
    }
}

/// A mouse arrow, tip at the top left corner.
struct PointerArrow: Shape {
    func path(in r: CGRect) -> Path {
        var p = Path()
        let (w, h) = (r.width, r.height)
        p.move(to: CGPoint(x: 0, y: 0))
        p.addLine(to: CGPoint(x: 0, y: h * 0.78))
        p.addLine(to: CGPoint(x: w * 0.30, y: h * 0.60))
        p.addLine(to: CGPoint(x: w * 0.52, y: h))
        p.addLine(to: CGPoint(x: w * 0.72, y: h * 0.92))
        p.addLine(to: CGPoint(x: w * 0.50, y: h * 0.54))
        p.addLine(to: CGPoint(x: w * 0.92, y: h * 0.54))
        p.closeSubpath()
        return p
    }
}
