// Links the VP8/VP9 decoder (libvpx, built with vcpkg as RustDesk does) when
// its static library is present; without it the app builds without video.
//
// Windows: third_party/libvpx/vpx.lib (or RD_VPX_DIR) – built with MSVC, for the MSVC
//          target. Not part of the public source: build it with vcpkg
//          (`vcpkg install libvpx:x64-windows-static-md`, libvpx 1.16.0) and point
//          RD_VPX_DIR at its lib folder, see MECHANICS.md. Built with MinGW (x86_64-pc-windows-gnu, make-windows-quer.sh):
//          RD_VPX_DIR pointing at a folder with a MinGW libvpx.a.
// macOS:   RD_VPX_DIR pointing at a folder with libvpx.a (vcpkg arm64-osx / x64-osx).
// iOS:     RD_VPX_DIR pointing at a folder with libvpx.a (vcpkg arm64-ios).
// Linux:   RD_VPX_DIR, else the distribution's libvpx.a (Ubuntu: libvpx-dev), linked in
//          statically so the package needs no libvpx of the system it runs on.
use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(has_vpx)");
    println!("cargo:rerun-if-env-changed=RD_VPX_DIR");
    println!("cargo:rerun-if-changed=third_party/libvpx/vpx.lib");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let env_dir = std::env::var("RD_VPX_DIR").ok().map(PathBuf::from);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let found = match (os.as_str(), arch.as_str()) {
        // MinGW takes no MSVC library: a libvpx.a built with MinGW, from RD_VPX_DIR.
        ("windows", "x86_64") if env == "gnu" => {
            env_dir.is_some_and(|d| d.join("libvpx.a").exists() && std::fs::copy(d.join("libvpx.a"), out.join("libvpx.a")).is_ok())
        }
        ("windows", "x86_64") => {
            let dir = env_dir.unwrap_or_else(|| manifest.join("third_party").join("libvpx"));
            // The linker can't read library paths on a network share, so link
            // from a copy in the build folder.
            dir.join("vpx.lib").exists() && std::fs::copy(dir.join("vpx.lib"), out.join("vpx.lib")).is_ok()
        }
        // iOS (device and simulator) likewise: RD_VPX_DIR with a libvpx.a for that target
        // (ios/rdkern/bauen.sh sets it).
        ("macos", _) | ("ios", _) => env_dir.is_some_and(|d| d.join("libvpx.a").exists() && std::fs::copy(d.join("libvpx.a"), out.join("libvpx.a")).is_ok()),
        ("linux", _) => {
            let multiarch = match arch.as_str() {
                "x86_64" => "x86_64-linux-gnu",
                "aarch64" => "aarch64-linux-gnu",
                _ => "",
            };
            let dir = env_dir.unwrap_or_else(|| PathBuf::from(format!("/usr/lib/{multiarch}")));
            dir.join("libvpx.a").exists() && std::fs::copy(dir.join("libvpx.a"), out.join("libvpx.a")).is_ok()
        }
        _ => false,
    };
    if found {
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static=vpx");
        println!("cargo:rustc-cfg=has_vpx");
    } else {
        println!("cargo:warning=libvpx not found: building without video decoding");
    }
}
