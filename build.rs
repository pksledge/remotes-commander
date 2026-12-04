//! Gives the program its icon in Explorer, the taskbar and on shortcuts.

#[path = "src/icon.rs"]
mod icon;

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    // The commit it is built from, for "Über" and `--fassung`: from RC_COMMIT, else git,
    // else the file BAUSTAND (written next to the sources for a build without .git, as on
    // the Docker host). Mac, Windows and Linux can be compared by it.
    println!("cargo:rerun-if-env-changed=RC_COMMIT");
    println!("cargo:rerun-if-changed=BAUSTAND");
    println!("cargo:rerun-if-changed=.git/HEAD");
    let commit = std::env::var("RC_COMMIT")
        .ok()
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "--short=7", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .or_else(|| std::fs::read_to_string("BAUSTAND").ok().map(|t| t.trim().to_string()))
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "unbekannt".into());
    println!("cargo:rustc-env=RC_COMMIT={commit}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.ico");
    if let Err(e) = write_ico(&ico) {
        println!("cargo:warning=Symbol konnte nicht erzeugt werden: {e}");
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico.to_str().unwrap())
        .set("ProductName", "Remotes! Commander")
        .set("FileDescription", "Remotes! Commander – Fernverbindungen verwalten")
        .set("CompanyName", "Remotes! Commander")
        .set("LegalCopyright", "Remotes! Commander");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Symbol nicht eingebettet (Windows SDK / rc.exe fehlt?): {e}");
    }
}

fn write_ico(path: &std::path::Path) -> Result<(), String> {
    let mut frames = Vec::new();
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        frames.push(
            image::codecs::ico::IcoFrame::as_png(&icon::pixels(size), size, size, image::ExtendedColorType::Rgba8)
                .map_err(|e| e.to_string())?,
        );
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    image::codecs::ico::IcoEncoder::new(file).encode_images(&frames).map_err(|e| e.to_string())
}
