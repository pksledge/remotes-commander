import Combine
import CoreGraphics
import Foundation

// The remote mouse under a finger, the way a trackpad works (and the way Microsoft's
// Windows App and RustDesk do it): the finger doesn't have to be where the pointer is.
// Moving the finger moves the pointer by the same way, a tap clicks where the pointer
// stands, holding still and then moving drags, holding still and letting go is the
// right button.
//
// This file is the decision alone – no drawing, no gesture: `began`, `moved`, `held`
// and `ended` come from the view (RemoteSurface.swift), what goes to the remote
// machine leaves through `send`. So it can be tried without a device
// (werkzeuge/zeiger-harness).

/// What goes to the remote machine. Positions are pixels of its picture.
enum PointerEvent: Equatable {
    case move(Int, Int)
    case down(PointerButton, Int, Int)
    case up(PointerButton, Int, Int)
    /// Wheel steps, positive = up.
    case wheel(Int)
}

enum PointerButton: Equatable {
    case left
    case right
}

@MainActor
final class PointerPad: ObservableObject {
    /// Where the pointer stands, in pixels of the remote picture.
    @Published private(set) var position: CGPoint = .zero
    /// The finger is holding the left button (a drag is going on).
    @Published private(set) var dragging = false

    /// The remote picture's size; the pointer stays inside.
    private(set) var size: CGSize = .zero
    /// One finger scrolls instead of moving the pointer.
    var scrolling = false
    var send: (PointerEvent) -> Void = { _ in }

    /// How far a finger may wander and still count as "held still" (points).
    static let slack: CGFloat = 8
    /// A wheel step for this much way of the finger (points).
    static let wheelStep: CGFloat = 24

    private var touching = false
    private var last: CGSize = .zero
    private var wandered: CGFloat = 0
    private var held = false
    private var scrolled: CGFloat = 0
    /// Counts the touches, so a "held" that comes late belongs to none of them.
    private(set) var touch = 0

    private var x: Int { Int(position.x.rounded()) }
    private var y: Int { Int(position.y.rounded()) }

    /// The picture got a size (or another one): the pointer starts in its middle and
    /// stays inside.
    func fit(_ size: CGSize) {
        guard size != self.size else { return }
        let first = self.size == .zero
        self.size = size
        position = first ? CGPoint(x: size.width / 2, y: size.height / 2) : clamp(position)
    }

    private func clamp(_ p: CGPoint) -> CGPoint {
        CGPoint(x: min(max(p.x, 0), max(size.width - 1, 0)), y: min(max(p.y, 0), max(size.height - 1, 0)))
    }

    /// A finger came down. Returns the touch's number, to hand back with `held`.
    @discardableResult
    func began() -> Int {
        touch += 1
        touching = true
        last = .zero
        wandered = 0
        held = false
        scrolled = 0
        return touch
    }

    /// The finger has been down for the holding time. Counts only if it is still the
    /// same touch and the finger stayed where it was.
    func heldStill(_ number: Int) -> Bool {
        guard touching, number == touch, wandered <= Self.slack, !scrolling else { return false }
        held = true
        return true
    }

    /// The finger is `translation` away from where it came down (points); `scale` is
    /// how many remote pixels one point is.
    func moved(to translation: CGSize, scale: CGFloat) {
        guard touching else { return }
        let step = CGSize(width: translation.width - last.width, height: translation.height - last.height)
        last = translation
        wandered = max(wandered, hypot(translation.width, translation.height))
        if scrolling {
            scrolled += step.height
            while abs(scrolled) >= Self.wheelStep {
                // Like a page under the finger: pulling down brings what is above.
                send(.wheel(scrolled > 0 ? 1 : -1))
                scrolled -= scrolled > 0 ? Self.wheelStep : -Self.wheelStep
            }
            return
        }
        // Held still first, then moved: the left button goes down where the pointer is.
        if held, !dragging, wandered > Self.slack {
            dragging = true
            send(.down(.left, x, y))
        }
        let before = (x, y)
        position = clamp(CGPoint(x: position.x + step.width * scale, y: position.y + step.height * scale))
        if (x, y) != before { send(.move(x, y)) }
    }

    /// A second finger came down (zooming): this touch does nothing more – no click, no
    /// right click. A drag going on is let go where the pointer stands.
    func cancel() {
        guard touching else { return }
        touching = false
        if dragging { send(.up(.left, x, y)) }
        dragging = false
        held = false
    }

    /// The finger went up.
    func ended() {
        guard touching else { return }
        touching = false
        defer {
            dragging = false
            held = false
        }
        if scrolling { return }
        if dragging {
            send(.up(.left, x, y))
        } else if wandered <= Self.slack {
            // It never really moved: a click – the right button if it was held.
            let button: PointerButton = held ? .right : .left
            send(.down(button, x, y))
            send(.up(button, x, y))
        }
    }
}
