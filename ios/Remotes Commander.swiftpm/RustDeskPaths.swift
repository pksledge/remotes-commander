import Foundation

// The paths of a RustDesk peer as RustDesk hands them over, and as the file browser
// shows them. The browser always works with "/"-paths (RemotePath). A Windows peer has
// "C:\Users\user": shown as "/C:/Users/user", and "/" is the list of its drives
// (that is what RustDesk answers for "/" on Windows). Mac and Linux peers keep theirs.
//
// The decision alone, without RustDesk: tried in werkzeuge/zeiger-harness.

struct RustDeskPaths: Sendable, Equatable {
    /// The peer runs Windows.
    let windows: Bool

    /// `peer` is what the peer said about itself ("user@host · Windows 1.5.3").
    init(peer: String) {
        let system = (peer.components(separatedBy: "·").last ?? peer).lowercased()
        windows = system.contains("windows")
    }

    init(windows: Bool) {
        self.windows = windows
    }

    /// From the browser's path to the peer's.
    func remote(_ path: String) -> String {
        guard windows else { return path.isEmpty ? "/" : path }
        let parts = path.split(whereSeparator: { $0 == "/" || $0 == "\\" }).map(String.init)
        guard let drive = parts.first else { return "/" }
        // "C:" alone is the drive's current folder for Windows; its root is "C:\".
        if parts.count == 1 { return drive + "\\" }
        return parts.joined(separator: "\\")
    }

    /// From the peer's path to the browser's.
    func local(_ path: String) -> String {
        if !windows {
            guard !path.isEmpty else { return "/" }
            return path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
        }
        let parts = path.split(whereSeparator: { $0 == "\\" || $0 == "/" })
        return parts.isEmpty ? "/" : "/" + parts.joined(separator: "/")
    }
}

/// A folder listing as the file session hands it over (JSON from rdk_files_listing).
struct RustDeskListing: Decodable, Sendable, Equatable {
    struct Entry: Decodable, Sendable, Equatable {
        let name: String
        /// 0 folder, 2 folder link, 3 drive, 4 file, 5 file link.
        let type: Int
        let hidden: Bool
        let size: UInt64
        /// Seconds since 1970.
        let time: UInt64

        var isFolder: Bool { type == 0 || type == 2 || type == 3 }
        var isLink: Bool { type == 2 || type == 5 }
    }

    /// Grows with every listing (or listing error) the peer sent; 0 = none yet.
    let n: UInt64
    let path: String
    let error: String?
    let entries: [Entry]

    static func parse(_ json: String) -> RustDeskListing? {
        guard !json.isEmpty, let data = json.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(RustDeskListing.self, from: data)
    }
}
