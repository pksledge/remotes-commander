//! Setup for Remotes! Commander (formerly SSH Commander): installs the program for the current Windows user
//! (no administrator rights needed), adds Start menu and desktop shortcuts and an
//! entry under Settings › Apps, from which it can be removed again.
//! Started with `--uninstall` it removes everything again.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../../src/icon.rs"]
mod icon;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The finished program, built with `cargo build --release` before this setup.
/// The German guide, placed next to the program as LIESMICH.txt.
static README: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../README.txt"));
/// Licence (AGPL-3.0), where to get the source of this version, and the third-party
/// licences – next to the program, as in every package.
static LICENSE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../LICENSE"));
static SOURCE_NOTE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../QUELLTEXT.txt"));
static NOTICES: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../THIRD-PARTY-NOTICES.txt"));
const LICENSE_FILES: [&str; 3] = ["LICENSE.txt", "QUELLTEXT.txt", "THIRD-PARTY-NOTICES.txt"];

static APP_EXE: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/release/remotes_commander.exe"));

/// Built with MinGW (make-windows-quer.sh), the program loads WebView2's loader as a DLL
/// of its own instead of having it linked in (as with MSVC): it goes next to the program.
#[cfg(target_env = "gnu")]
static WEBVIEW2_LOADER: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/release/WebView2Loader.dll"));
const WEBVIEW2_DLL: &str = "WebView2Loader.dll";

const APP_NAME: &str = "Remotes! Commander";
/// The program's earlier name: its data folder keeps it (so nothing is lost), and old
/// shortcuts and files under it are tidied away on update.
const OLD_NAME: &str = "SSH Commander";
const EXE: &str = "Remotes! Commander.exe";
const ICO: &str = "Remotes! Commander.ico";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const REG_KEY: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RemotesCommander";
/// SSH Commander's key, which Remotes! Commander builds up to 1.4.1 used as well.
const LEGACY_REG_KEY: &str = r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\SSHCommander";

const BG: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x2b);
const SURFACE: Color32 = Color32::from_rgb(0x24, 0x28, 0x38);
const SURFACE_HI: Color32 = Color32::from_rgb(0x2f, 0x34, 0x48);
const TEXT: Color32 = Color32::from_rgb(0xe6, 0xe8, 0xef);
const TEXT_DIM: Color32 = Color32::from_rgb(0x8d, 0x93, 0xa8);
const ACCENT: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x97);
const DANGER: Color32 = Color32::from_rgb(0xf0, 0x6c, 0x75);
const INK: Color32 = Color32::from_rgb(0x14, 0x16, 0x21);

enum Step {
    Ask,
    Done,
    Failed(String),
}

struct Setup {
    uninstall: bool,
    dir: String,
    desktop: bool,
    start_menu: bool,
    launch: bool,
    remove_data: bool,
    step: Step,
    icon: Option<egui::TextureHandle>,
    shot: Option<(PathBuf, u32)>,
}

fn default_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("Programs")
        .join(APP_NAME)
}

/// Where an existing installation lives, if there is one.
fn installed_dir() -> Option<PathBuf> {
    // Only an entry of this very program counts: SSH Commander and Remotes! Commander can
    // both be installed, and earlier Remotes! Commander builds used SSH Commander's key.
    let keys: &[&str] = if REG_KEY == LEGACY_REG_KEY { &[REG_KEY] } else { &[REG_KEY, LEGACY_REG_KEY] };
    keys.iter().find_map(|key| {
        let out = powershell(&format!(
            "$e = Get-ItemProperty -Path '{key}' -ErrorAction SilentlyContinue; if ($e.DisplayName -eq '{APP_NAME}') {{ $e.InstallLocation }}"
        ))
        .ok()?;
        let p = out.trim().to_string();
        (!p.is_empty()).then(|| PathBuf::from(p))
    })
}

fn hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd;
}

/// Runs a PowerShell script and returns what it printed, or its error text.
fn powershell(script: &str) -> Result<String, String> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    hidden(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Quotes a value for a single-quoted PowerShell string.
fn ps(s: &Path) -> String {
    format!("'{}'", s.to_string_lossy().replace('\'', "''"))
}

fn write_icon(path: &Path) -> Result<(), String> {
    let mut frames = Vec::new();
    for size in [16u32, 32, 48, 256] {
        let img = image::RgbaImage::from_raw(size, size, icon::pixels(size)).ok_or("Symbol")?;
        frames.push(
            image::codecs::ico::IcoFrame::as_png(img.as_raw(), size, size, image::ExtendedColorType::Rgba8)
                .map_err(|e| e.to_string())?,
        );
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    image::codecs::ico::IcoEncoder::new(file).encode_images(&frames).map_err(|e| e.to_string())
}

fn install(dir: &Path, desktop: bool, start_menu: bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Der Ordner konnte nicht angelegt werden: {e}"))?;
    let exe = dir.join(EXE);
    std::fs::write(&exe, APP_EXE).map_err(|e| {
        format!("Das Programm konnte nicht kopiert werden ({e}). Ist {APP_NAME} noch geöffnet? Bitte schließen und erneut versuchen.")
    })?;
    #[cfg(target_env = "gnu")]
    std::fs::write(dir.join(WEBVIEW2_DLL), WEBVIEW2_LOADER)
        .map_err(|e| format!("Der WebView2-Lader konnte nicht kopiert werden ({e}). Ist {APP_NAME} noch geöffnet?"))?;
    // The files under the old name go (the new ones replace them).
    for old in [format!("{OLD_NAME}.exe"), format!("{OLD_NAME}.ico")] {
        let _ = std::fs::remove_file(dir.join(old));
    }
    let ico = dir.join(ICO);
    write_icon(&ico).map_err(|e| format!("Das Symbol konnte nicht gespeichert werden: {e}"))?;
    let _ = std::fs::write(dir.join("LIESMICH.txt"), README);
    for (name, text) in LICENSE_FILES.iter().zip([LICENSE, SOURCE_NOTE, NOTICES]) {
        let text = text.replace("@FASSUNG@", VERSION);
        std::fs::write(dir.join(name), windows_lines(&text))
            .map_err(|e| format!("{name} konnte nicht gespeichert werden: {e}"))?;
    }
    let uninstaller = dir.join("Deinstallieren.exe");
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if me != uninstaller {
        std::fs::copy(&me, &uninstaller)
            .map_err(|e| format!("Das Deinstallationsprogramm konnte nicht kopiert werden: {e}"))?;
    }

    let script = install_script(dir, desktop, start_menu);
    powershell(&script).map_err(|e| format!("Verknüpfungen oder App-Eintrag konnten nicht angelegt werden: {e}"))?;
    Ok(exe)
}

/// Text with Windows line endings, so Notepad shows it as written.
fn windows_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// The PowerShell steps of an installation: Apps entry and shortcuts.
fn install_script(dir: &Path, desktop: bool, start_menu: bool) -> String {
    let exe = dir.join(EXE);
    let ico = dir.join(ICO);
    let uninstaller = dir.join("Deinstallieren.exe");
    let size_kb = (APP_EXE.len() / 1024 + 4096) as u32;
    let mut script = format!(
        "$ErrorActionPreference = 'Stop'
$ws = New-Object -ComObject WScript.Shell
function Link($folder) {{
  $s = $ws.CreateShortcut([IO.Path]::Combine([Environment]::GetFolderPath($folder), '{APP_NAME}.lnk'))
  $s.TargetPath = {exe}; $s.WorkingDirectory = {dir}; $s.IconLocation = {ico}
  $s.Description = 'Fernverbindungen verwalten'; $s.Save()
}}
function Unlink($folder) {{
  $p = [IO.Path]::Combine([Environment]::GetFolderPath($folder), '{APP_NAME}.lnk')
  if (Test-Path -LiteralPath $p) {{ Remove-Item -LiteralPath $p -Force }}
}}
# An entry this program left under SSH Commander's key (builds up to 1.4.1) moves to its own.
$l = Get-ItemProperty -Path '{LEGACY_REG_KEY}' -ErrorAction SilentlyContinue
if ($l -and $l.DisplayName -eq '{APP_NAME}') {{ Remove-Item -Path '{LEGACY_REG_KEY}' -Recurse -Force }}
New-Item -Path '{REG_KEY}' -Force | Out-Null
$v = @{{ DisplayName = '{APP_NAME}'; DisplayVersion = '{VERSION}'; Publisher = '{APP_NAME}';
  InstallLocation = {dir}; DisplayIcon = {ico};
  UninstallString = '\"' + {uninst} + '\" --uninstall' }}
foreach ($k in $v.Keys) {{ New-ItemProperty -Path '{REG_KEY}' -Name $k -Value $v[$k] -PropertyType String -Force | Out-Null }}
foreach ($k in 'NoModify','NoRepair') {{ New-ItemProperty -Path '{REG_KEY}' -Name $k -Value 1 -PropertyType DWord -Force | Out-Null }}
New-ItemProperty -Path '{REG_KEY}' -Name EstimatedSize -Value {size_kb} -PropertyType DWord -Force | Out-Null
",
        exe = ps(&exe),
        dir = ps(dir),
        ico = ps(&ico),
        uninst = ps(&uninstaller),
    );
    script.push_str(if start_menu { "Link 'Programs'\n" } else { "Unlink 'Programs'\n" });
    script.push_str(if desktop { "Link 'Desktop'\n" } else { "Unlink 'Desktop'\n" });
    script
}

fn uninstall(dir: &Path, remove_data: bool) -> Result<(), String> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'
foreach ($folder in 'Programs','Desktop') {{
  foreach ($n in @('{APP_NAME}')) {{
    $p = [IO.Path]::Combine([Environment]::GetFolderPath($folder), $n + '.lnk')
    if (Test-Path -LiteralPath $p) {{ Remove-Item -LiteralPath $p -Force }}
  }}
}}
if (Test-Path -Path '{REG_KEY}') {{ Remove-Item -Path '{REG_KEY}' -Recurse -Force }}
"
    );
    powershell(&script).map_err(|e| format!("Verknüpfungen konnten nicht entfernt werden: {e}"))?;
    let old_exe = format!("{OLD_NAME}.exe");
    let old_ico = format!("{OLD_NAME}.ico");
    let fixed = [EXE, ICO, old_exe.as_str(), old_ico.as_str(), "LIESMICH.txt", WEBVIEW2_DLL];
    for name in fixed.into_iter().chain(LICENSE_FILES) {
        let p = dir.join(name);
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| {
                format!("{name} konnte nicht entfernt werden ({e}). Ist {APP_NAME} noch geöffnet?")
            })?;
        }
    }
    if remove_data {
        // Version 2 keeps its data under its own name; the old folder may still be there.
        for name in [OLD_NAME, "Remotes Commander"] {
            if let Some(cfg) = dirs::config_dir().map(|d| d.join(name)) {
                let _ = std::fs::remove_dir_all(cfg);
            }
        }
    }
    // This program may itself sit in the folder, so it and the folder go a moment after
    // it exits. Only our own file is deleted; the folder is removed only if it is then empty.
    let me = std::env::current_exe().ok();
    if let Some(me) = me.filter(|m| m.parent() == Some(dir)) {
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/c").arg(format!(
            "ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"",
            me.to_string_lossy(),
            dir.to_string_lossy()
        ));
        hidden(&mut cmd);
        let _ = cmd.spawn();
    } else {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(())
}

impl Setup {
    fn heading(&mut self, ui: &mut egui::Ui, title: &str, sub: &str) {
        let tex = self.icon.get_or_insert_with(|| {
            let img = egui::ColorImage::from_rgba_unmultiplied([128, 128], &icon::pixels(128));
            ui.ctx().load_texture("icon", img, egui::TextureOptions::LINEAR)
        });
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((tex.id(), Vec2::splat(56.0))));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new(title).size(22.0).strong().color(TEXT));
                ui.label(RichText::new(sub).color(TEXT_DIM));
            });
        });
        ui.add_space(18.0);
    }
}

fn accent(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(INK).strong()).fill(ACCENT).min_size(Vec2::new(120.0, 34.0))
}

fn plain(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(TEXT)).fill(SURFACE_HI).min_size(Vec2::new(100.0, 34.0))
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin::same(28)))
            .show(ui, |ui| {
                match &self.step {
                    Step::Ask if self.uninstall => {
                        self.heading(ui, "Remotes! Commander entfernen", "Das Programm wird von diesem PC entfernt.");
                        card(ui, |ui| {
                            ui.label(RichText::new("Installiert in").small().color(TEXT_DIM));
                            ui.label(RichText::new(&self.dir).monospace().color(TEXT));
                            ui.add_space(8.0);
                            ui.checkbox(&mut self.remove_data, "Gespeicherte Hosts, Snippets und Einstellungen ebenfalls löschen");
                            ui.label(
                                RichText::new("Ihre SSH-Schlüssel im Ordner .ssh bleiben in jedem Fall erhalten.")
                                    .small()
                                    .color(TEXT_DIM),
                            );
                        });
                    }
                    Step::Ask => {
                        let sub = format!("Version {VERSION} · wird nur für Ihr Benutzerkonto installiert, ohne Administratorrechte.");
                        self.heading(ui, "Remotes! Commander installieren", &sub);
                        card(ui, |ui| {
                            ui.label(RichText::new("Zielordner").small().color(TEXT_DIM));
                            ui.add(egui::TextEdit::singleline(&mut self.dir).desired_width(f32::INFINITY));
                            ui.add_space(10.0);
                            ui.checkbox(&mut self.start_menu, "Eintrag im Startmenü");
                            ui.checkbox(&mut self.desktop, "Verknüpfung auf dem Desktop");
                            ui.checkbox(&mut self.launch, "Remotes! Commander nach der Installation starten");
                        });
                    }
                    Step::Done if self.uninstall => {
                        self.heading(ui, "Entfernt", "Remotes! Commander wurde von diesem PC entfernt.");
                    }
                    Step::Done => {
                        self.heading(ui, "Installation abgeschlossen", "Remotes! Commander ist jetzt eingerichtet.");
                        card(ui, |ui| {
                            ui.label(RichText::new("Sie finden das Programm im Startmenü unter „Remotes! Commander“.").color(TEXT));
                            ui.label(
                                RichText::new("Entfernen können Sie es jederzeit unter Einstellungen › Apps.")
                                    .color(TEXT_DIM),
                            );
                        });
                    }
                    Step::Failed(msg) => {
                        let msg = msg.clone();
                        self.heading(ui, "Das hat nicht geklappt", "Es wurde nichts Wichtiges verändert.");
                        card(ui, |ui| {
                            ui.label(RichText::new(msg).color(DANGER));
                        });
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.step {
                            Step::Ask => {
                                let label = if self.uninstall { "Entfernen" } else { "Installieren" };
                                let go = ui.add(accent(label)).clicked();
                                if ui.add(plain("Abbrechen")).clicked() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                if go {
                                    self.run();
                                }
                            }
                            Step::Done | Step::Failed(_) => {
                                if ui.add(accent("Fertig")).clicked() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                if matches!(self.step, Step::Failed(_)) && ui.add(plain("Zurück")).clicked() {
                                    self.step = Step::Ask;
                                }
                            }
                        });
                    });
                });
            });

        if let Some((path, frames)) = &mut self.shot {
            *frames += 1;
            ctx.request_repaint();
            if *frames == 60 {
                let path = path.clone();
                let c2 = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b(), 255]).collect();
                    let _ = image::save_buffer(&path, &bytes, w as u32, h as u32, image::ExtendedColorType::Rgba8);
                    c2.send_viewport_cmd(egui::ViewportCommand::Close);
                });
            }
        }
    }
}

impl Setup {
    fn run(&mut self) {
        let dir = PathBuf::from(self.dir.trim());
        if self.uninstall {
            self.step = match uninstall(&dir, self.remove_data) {
                Ok(()) => Step::Done,
                Err(e) => Step::Failed(e),
            };
            return;
        }
        if dir.as_os_str().is_empty() {
            self.step = Step::Failed("Bitte einen Zielordner angeben.".into());
            return;
        }
        self.step = match install(&dir, self.desktop, self.start_menu) {
            Ok(exe) => {
                if self.launch {
                    let _ = Command::new(&exe).current_dir(&dir).spawn();
                }
                Step::Done
            }
            Err(e) => Step::Failed(e),
        };
    }
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::NONE)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let uninstall = args.iter().any(|a| a == "--uninstall");
    // `--print-script` shows the installation steps without doing them (for checking).
    if args.iter().any(|a| a == "--print-script") {
        println!("{}", install_script(&default_dir(), true, true));
        return Ok(());
    }
    // `--still` updates an installation without a window (over SSH, by a script): into
    // the folder it is in already, shortcuts kept as they are (the start menu entry is
    // always made). Says what it did; ends with 1 if it failed.
    // `--warten`: the app itself started the update and is closing – its program file
    // is free a moment later, so it is tried again for up to a minute. `--starten`:
    // afterwards the new version is started.
    if args.iter().any(|a| a == "--still") {
        let dir = installed_dir().unwrap_or_else(default_dir);
        let desktop = dirs::desktop_dir().is_some_and(|d| d.join(format!("{APP_NAME}.lnk")).exists());
        let wait = args.iter().any(|a| a == "--warten");
        let started = std::time::Instant::now();
        let result = loop {
            match install(&dir, desktop, true) {
                Err(_) if wait && started.elapsed() < std::time::Duration::from_secs(60) => std::thread::sleep(std::time::Duration::from_millis(500)),
                other => break other,
            }
        };
        match result {
            Ok(exe) => {
                println!("{APP_NAME} {VERSION} installiert: {}", exe.display());
                if args.iter().any(|a| a == "--starten") {
                    let _ = std::process::Command::new(&exe).spawn();
                }
                return Ok(());
            }
            Err(e) => {
                println!("Installation fehlgeschlagen: {e}");
                std::process::exit(1);
            }
        }
    }
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(|p| (PathBuf::from(p), 0));
    let dir = if uninstall {
        installed_dir()
            .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)))
            .unwrap_or_else(default_dir)
    } else {
        installed_dir().unwrap_or_else(default_dir)
    };
    let title = if uninstall { "Remotes! Commander entfernen" } else { "Remotes! Commander – Installation" };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([620.0, 420.0])
            .with_resizable(false)
            .with_icon(egui::IconData { rgba: icon::pixels(64), width: 64, height: 64 }),
        ..Default::default()
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            cc.egui_ctx.all_styles_mut(|s| {
                s.spacing.item_spacing = egui::vec2(8.0, 8.0);
                s.visuals.widgets.inactive.weak_bg_fill = SURFACE_HI;
                s.visuals.widgets.inactive.bg_fill = SURFACE_HI;
                s.visuals.extreme_bg_color = Color32::from_rgb(0x16, 0x18, 0x24);
                s.visuals.selection.bg_fill = Color32::from_rgb(0x1f, 0x8f, 0x62);
                s.visuals.override_text_color = Some(TEXT);
            });
            Ok(Box::new(Setup {
                uninstall,
                dir: dir.to_string_lossy().into_owned(),
                desktop: true,
                start_menu: true,
                launch: true,
                remove_data: false,
                step: Step::Ask,
                icon: None,
                shot,
            }))
        }),
    )
}
