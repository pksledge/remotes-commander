//! Gives the setup program its icon in Explorer (the same ">_" icon as the app).

#[path = "../src/icon.rs"]
mod icon;

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=../src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("setup.ico");
    if let Err(e) = write_ico(&ico) {
        println!("cargo:warning=Symbol konnte nicht erzeugt werden: {e}");
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico.to_str().unwrap())
        .set("ProductName", "Remotes! Commander")
        .set("FileDescription", "Remotes! Commander – Installation")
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
