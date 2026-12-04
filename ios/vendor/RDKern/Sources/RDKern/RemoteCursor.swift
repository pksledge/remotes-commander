import CoreGraphics
import Foundation

/// What the other side's mouse pointer looks like (Remote Desktop, later RustDesk): the
/// usual arrow, none, or a shape of the other side's – the text cursor, a hand over a
/// link, the arrows for resizing – as a picture with the point in it that clicks.
public struct RemoteCursor: @unchecked Sendable {
    public enum Kind: Sendable { case arrow, hidden, shape }

    public let kind: Kind
    /// The shape (kind == .shape), in the other side's pixels.
    public let image: CGImage?
    public let width: Int
    public let height: Int
    /// The point in the shape that clicks, in its pixels from the top left.
    public let hotX: Int
    public let hotY: Int

    public static let arrow = RemoteCursor(kind: .arrow, image: nil, width: 0, height: 0, hotX: 0, hotY: 0)
    public static let hidden = RemoteCursor(kind: .hidden, image: nil, width: 0, height: 0, hotX: 0, hotY: 0)

    /// A shape from RGBA bytes (not premultiplied), row by row; nil if they don't fit.
    public static func shape(rgba: [UInt8], width: Int, height: Int, hotX: Int, hotY: Int) -> RemoteCursor? {
        guard width > 0, height > 0, rgba.count >= width * height * 4,
              let provider = CGDataProvider(data: Data(rgba.prefix(width * height * 4)) as CFData),
              let image = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                                  space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        return RemoteCursor(kind: .shape, image: image, width: width, height: height,
                            hotX: min(max(hotX, 0), width - 1), hotY: min(max(hotY, 0), height - 1))
    }
}
