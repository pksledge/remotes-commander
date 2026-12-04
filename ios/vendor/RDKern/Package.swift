// swift-tools-version: 5.9
// RDKern – the RustDesk and the Remote Desktop connection core for the iPhone/iPad app.
//
// RDKern.xcframework is built from ios/rdkern (Rust, with vendor/rd_core and
// vendor/rdp_core inside) by
// ios/rdkern/bauen.sh on a Mac; it is not kept in the repository. Licence of the
// core: AGPL-3.0.
import PackageDescription

let package = Package(
    name: "RDKern",
    platforms: [.iOS(.v16)],
    products: [
        .library(name: "RDKern", targets: ["RDKern"])
    ],
    targets: [
        .binaryTarget(name: "RDKernC", path: "RDKern.xcframework"),
        .target(
            name: "RDKern",
            dependencies: ["RDKernC"],
            path: "Sources/RDKern",
            // What Rust's standard library needs from the system on iOS, zlib for the
            // Remote Desktop part (compressed bitmaps), and the audio part of RustDesk's
            // own library (ios/rustdesk-unterbau).
            linkerSettings: [.linkedFramework("Security"), .linkedFramework("AudioToolbox"), .linkedLibrary("resolv"), .linkedLibrary("z")]
        )
    ]
)
