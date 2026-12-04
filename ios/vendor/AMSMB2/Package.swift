// swift-tools-version:6.0
import PackageDescription

// AMSMB2 4.0.3 with libsmb2, kept in this repository (see HERKUNFT.md for
// where it comes from and what was changed). Differences to upstream's
// manifest: the library is an ordinary one – linked into the app, not a
// framework beside it –, and the test target with its dependency is gone.

let package = Package(
    name: "AMSMB2",
    platforms: [
        .iOS(.v14),
        .macOS(.v11),
    ],
    products: [
        .library(
            name: "AMSMB2",
            targets: ["AMSMB2"]
        ),
    ],
    targets: [
        .target(
            name: "libsmb2",
            path: "Dependencies/libsmb2",
            exclude: [
                "COPYING",
                "LICENCE-LGPL-2.1.txt",
            ],
            sources: [
                "lib",
            ],
            publicHeadersPath: "include",
            cSettings: [
                .headerSearchPath("include"),
                .headerSearchPath("include/apple"),
                .headerSearchPath("include/smb2"),
                .headerSearchPath("lib"),
                .define("_U_", to: "__attribute__((unused))"),
                .define("HAVE_CONFIG_H", to: "1"),
            ]
        ),
        .target(
            name: "AMSMB2",
            dependencies: [
                "libsmb2",
            ],
            path: "AMSMB2",
            swiftSettings: [
                .enableUpcomingFeature("ExistentialAny"),
            ]
        ),
    ]
)
