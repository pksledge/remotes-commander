import Combine
import CoreGraphics
import Foundation

// The remote picture zoomed on a phone or tablet: two fingers pull it larger or push it
// smaller around the point between them, and move the larger picture around; in
// trackpad mode the visible part follows the pointer to the edge.
//
// This file is the decision alone, like PointerPad.swift: the view (RemoteSurface.swift)
// reports where the fingers are, this says where the picture is drawn. So it can be
// tried without a device (werkzeuge/zeiger-harness).

@MainActor
final class SurfaceZoom: ObservableObject {
    /// 1 = the whole picture fits the screen; up to `maxScale` times that.
    @Published private(set) var scale: CGFloat = 1
    /// Where the zoomed picture's centre is, measured from the fitted picture's centre (points).
    @Published private(set) var shift: CGSize = .zero

    static let maxScale: CGFloat = 5
    /// How close to the screen's edge the pointer may come before the picture moves along.
    static let margin: CGFloat = 40

    /// While two fingers are down: the scale they started at and the point of the
    /// picture between them (0…1 of its width and height).
    private var start: (scale: CGFloat, anchor: CGPoint)?

    var zoomed: Bool { scale > 1.001 }

    /// The picture's rectangle on screen. `fitted` is where it is when the whole of it fits.
    func rect(fitted: CGRect, room: CGSize) -> CGRect {
        Self.place(fitted: fitted, room: room, scale: scale, shift: shift)
    }

    /// A side larger than the room always covers it (no black edge comes in); a side
    /// smaller than the room stays centred.
    static func place(fitted f: CGRect, room: CGSize, scale s: CGFloat, shift: CGSize) -> CGRect {
        guard f.width > 0, f.height > 0 else { return f }
        let (w, h) = (f.width * s, f.height * s)
        var cx = f.midX + shift.width
        var cy = f.midY + shift.height
        cx = w > room.width ? min(max(cx, room.width - w / 2), w / 2) : room.width / 2
        cy = h > room.height ? min(max(cy, room.height - h / 2), h / 2) : room.height / 2
        return CGRect(x: cx - w / 2, y: cy - h / 2, width: w, height: h)
    }

    /// Two fingers started moving; `point` is the middle between them.
    func begin(at point: CGPoint, fitted: CGRect, room: CGSize) {
        let r = rect(fitted: fitted, room: room)
        guard r.width > 0, r.height > 0 else { return }
        start = (scale, CGPoint(x: (point.x - r.minX) / r.width, y: (point.y - r.minY) / r.height))
    }

    /// The fingers are `factor` times as far apart as when they started, their middle at
    /// `point`: the point of the picture that was between them stays between them.
    func change(factor: CGFloat, at point: CGPoint, fitted: CGRect, room: CGSize) {
        guard let start, fitted.width > 0, fitted.height > 0 else { return }
        let s = min(max(start.scale * factor, 1), Self.maxScale)
        let (w, h) = (fitted.width * s, fitted.height * s)
        let cx = point.x - start.anchor.x * w + w / 2
        let cy = point.y - start.anchor.y * h + h / 2
        settle(scale: s, shift: CGSize(width: cx - fitted.midX, height: cy - fitted.midY), fitted: fitted, room: room)
    }

    /// The fingers went up. Almost unzoomed counts as the whole picture.
    func end() {
        start = nil
        if scale < 1.02 { reset() }
    }

    /// The whole picture again.
    func reset() {
        start = nil
        scale = 1
        shift = .zero
    }

    /// Moves the zoomed picture so that `point` (on screen) stays `margin` away from the
    /// screen's edge – for the pointer of the trackpad mode.
    func keepVisible(_ point: CGPoint, fitted: CGRect, room: CGSize) {
        guard zoomed, start == nil else { return }
        let m = Self.margin
        var d = CGSize.zero
        if point.x < m { d.width = m - point.x } else if point.x > room.width - m { d.width = room.width - m - point.x }
        if point.y < m { d.height = m - point.y } else if point.y > room.height - m { d.height = room.height - m - point.y }
        guard d != .zero else { return }
        settle(scale: scale, shift: CGSize(width: shift.width + d.width, height: shift.height + d.height), fitted: fitted, room: room)
    }

    /// Takes scale and shift as they end up on screen (kept inside the room).
    private func settle(scale s: CGFloat, shift wanted: CGSize, fitted: CGRect, room: CGSize) {
        let r = Self.place(fitted: fitted, room: room, scale: s, shift: wanted)
        let placed = CGSize(width: r.midX - fitted.midX, height: r.midY - fitted.midY)
        if s != scale { scale = s }
        if placed != shift { shift = placed }
    }
}
