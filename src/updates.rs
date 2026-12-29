//! Updates from the own Update-Zentrale (https://updates.example.com): it says
//! whether there is a newer version for this platform and hands out its files.
//!
//! Nothing is taken on the Zentrale's word. `SHA256SUMS.txt` must carry an Ed25519
//! signature made with the release key (signed on the build Mac by
//! `update-zentrale/veroeffentlichen.sh`, never on the server); the file loaded must
//! have the checksum written there. Only then is anything put in place:
//! - Windows: the setup with `--still --warten --starten` once the app has closed;
//! - Linux: the `.deb` through `pkexec dpkg -i` (asks for the password);
//! - Mac: the app in the checked package replaces this one (quarantine removed, so
//!   Gatekeeper does not stop it although it is not notarized); without a package for
//!   the Mac, only a hint with the page.
//! The iPhone/iPad app is updated by TestFlight.
//!
//! `RC_UPDATE=0` switches the check off; `RC_UPDATE_URL` names another Zentrale (tests).

use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

pub const PROGRAM: &str = "remotes-commander-2";
const ZENTRALE: &str = "https://updates.example.com";
/// The release key and its reserve (base64 of the 32 bytes).
const KEYS: [&str; 2] = ["YJWlVwJf/WD+wUJVn0QrIq7ni8H0SslNtrBrlFP/TbU=", "1ZAUQh2vowmP8Z0PprsHStzK0MzrLMth73ivB74RemA="];
const SUMS: &str = "SHA256SUMS.txt";

pub fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

/// The public version has no Zentrale of its own: it only says that GitHub has a newer
/// release, and loads nothing.
pub const HINT_ONLY: bool = HINT_REPO.is_some();
const HINT_REPO: Option<&str> = Some("https://github.com/pksledge/remotes-commander");

/// Asks GitHub for the latest release: its number and page. Sent along is only the name
/// of the program.
fn latest_release(repo: &str, current: &str) -> Result<State, String> {
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo.trim_start_matches("https://github.com/"));
    let mut resp = agent().get(&url).header("User-Agent", "Remotes-Commander").header("Accept", "application/vnd.github+json").call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = Vec::new();
    resp.body_mut().as_reader().take(1 << 20).read_to_end(&mut body).map_err(|e| format!("{url}: {e}"))?;
    read_release(&serde_json::from_slice(&body).map_err(|e| e.to_string())?, repo, current).ok_or_else(|| "GitHub: Antwort unvollständig".into())
}

fn read_release(v: &serde_json::Value, repo: &str, current: &str) -> Option<State> {
    let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    // Nothing but a number, and only a page of this project.
    if version.is_empty() || version.len() > 30 || !version.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)) {
        return None;
    }
    Some(if later(&version, current) { State::Hint { page: format!("{repo}/releases/tag/v{version}"), version } } else { State::Current })
}

/// The background check for GitHub's releases, once a day, as long as it is wanted.
fn watch_releases(repo: &'static str, current: &'static str, ctx: eframe::egui::Context) -> Receiver<State> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        let mut last: Option<std::time::Instant> = None;
        loop {
            // Switched on again later: asked soon after, not only the next day.
            if !crate::safety::now().update_hint_off && last.is_none_or(|t| t.elapsed() > Duration::from_secs(24 * 3600)) {
                last = Some(std::time::Instant::now());
                let state = latest_release(repo, current).unwrap_or_else(State::Failed);
                let stop = matches!(state, State::Hint { .. });
                if tx.send(state).is_err() {
                    return;
                }
                ctx.request_repaint();
                if stop {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
    rx
}

pub fn enabled() -> bool {
    !std::env::var("RC_UPDATE").is_ok_and(|v| v == "0")
}

fn base() -> String {
    std::env::var("RC_UPDATE_URL").unwrap_or_else(|_| ZENTRALE.into()).trim_end_matches('/').to_string()
}

/// One file of a version, as the Zentrale lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

/// What the Zentrale has for this platform.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    pub newer: bool,
    /// Its page (for the Mac's hint).
    pub page: String,
    pub files: Vec<File>,
}

/// Reads the answer of `/api/<programm>/neueste`.
pub fn parse_offer(v: &serde_json::Value) -> Option<Offer> {
    let files = v["dateien"]
        .as_array()?
        .iter()
        .filter_map(|f| {
            Some(File {
                name: f["name"].as_str()?.to_string(),
                size: f["groesse"].as_u64().unwrap_or(0),
                sha256: f["sha256"].as_str().unwrap_or("").to_lowercase(),
                url: f["url"].as_str()?.to_string(),
            })
        })
        .collect();
    Some(Offer {
        version: v["fassung"].as_str()?.to_string(),
        newer: v["neuer"].as_bool().unwrap_or(false),
        page: v["seite"].as_str().unwrap_or("").to_string(),
        files,
    })
}

/// The file that brings the new version here: the setup on Windows, the `.deb` on
/// Linux, the `.dmg` on the Mac.
pub fn package<'a>(offer: &'a Offer, platform: &str) -> Option<&'a File> {
    offer.files.iter().find(|f| match platform {
        "windows" => f.name.eq_ignore_ascii_case("Remotes-Commander-Setup.exe"),
        "linux" => f.name.ends_with("_amd64.deb"),
        "mac" => f.name.ends_with(".dmg"),
        _ => false,
    })
}

/// "1.2.3" as numbers; a pre-release counts below its release.
fn version_key(v: &str) -> (Vec<u64>, bool) {
    let (main, pre) = match v.trim().trim_start_matches('v').split_once('-') {
        Some((m, _)) => (m.to_string(), true),
        None => (v.trim().trim_start_matches('v').to_string(), false),
    };
    (main.split('.').map(|p| p.parse().unwrap_or(0)).collect(), !pre)
}

/// `a` is a later version than `b`.
pub fn later(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (version_key(a), version_key(b));
    let n = x.0.len().max(y.0.len());
    x.0.resize(n, 0);
    y.0.resize(n, 0);
    x > y
}

/// The signature of `SHA256SUMS.txt` is by the release key (or its reserve).
pub fn signature_ok(sums: &[u8], sig_b64: &str) -> bool {
    let Ok(sig) = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim()) else { return false };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else { return false };
    let sig = Signature::from_bytes(&sig);
    KEYS.iter().any(|k| {
        base64::engine::general_purpose::STANDARD
            .decode(k)
            .ok()
            .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
            .and_then(|b| VerifyingKey::from_bytes(&b).ok())
            .is_some_and(|key| key.verify(sums, &sig).is_ok())
    })
}

/// The checksum `SHA256SUMS.txt` gives for `name` ("<hex>  <name>" per line).
pub fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.trim_end().split_once(char::is_whitespace)?;
        (file.trim_start().trim_start_matches('*') == name).then(|| hash.to_lowercase())
    })
}

/// The signed list says which version it is for: it lists a file named after it
/// (`FASSUNG-1.2.3.txt`, written by `veroeffentlichen.sh`). Without that an old, truly
/// signed version could be handed out as a new one.
pub fn names_version(sums: &str, version: &str) -> bool {
    sum_for(sums, &format!("FASSUNG-{version}.txt")).is_some()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(600))).timeout_connect(Some(Duration::from_secs(8))).build().into()
}

fn get(agent: &ureq::Agent, url: &str, most: u64) -> Result<Vec<u8>, String> {
    let mut resp = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = Vec::new();
    resp.body_mut().as_reader().take(most).read_to_end(&mut body).map_err(|e| format!("{url}: {e}"))?;
    Ok(body)
}

/// Asks the Zentrale what there is for this platform since `current`.
pub fn check(current: &str) -> Result<Offer, String> {
    let url = format!("{}/api/{PROGRAM}/neueste?plattform={}&seit={current}", base(), platform());
    let body = get(&agent(), &url, 1 << 20)?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| tf!("Antwort der Update-Zentrale unlesbar: {e}", "Update center response unreadable: {e}"))?;
    let mut offer = parse_offer(&v).ok_or(t!("Antwort der Update-Zentrale unvollständig", "Update center response incomplete"))?;
    // Never take an older one, whatever the Zentrale says.
    offer.newer = offer.newer && later(&offer.version, current);
    Ok(offer)
}

/// Loads the package and checks it: signature of the checksums, the package's
/// checksum against them and against the Zentrale's answer. Returns where it lies.
pub fn fetch(offer: &Offer, file: &File) -> Result<PathBuf, String> {
    let agent = agent();
    let by_name = |n: &str| offer.files.iter().find(|f| f.name == n).map(|f| f.url.clone());
    let sums_url = by_name(SUMS).ok_or(t!("Die Fassung ist nicht signiert (SHA256SUMS.txt fehlt) – sie wird nicht eingespielt", "The version is not signed (SHA256SUMS.txt missing) – it will not be installed"))?;
    let sig_url = by_name(&format!("{SUMS}.sig")).ok_or(t!("Die Fassung ist nicht signiert (Signatur fehlt) – sie wird nicht eingespielt", "The version is not signed (signature missing) – it will not be installed"))?;
    let sums = get(&agent, &sums_url, 1 << 20)?;
    let sig = get(&agent, &sig_url, 4096)?;
    if !signature_ok(&sums, &String::from_utf8_lossy(&sig)) {
        return Err(t!("Die Signatur der Prüfsummen stimmt nicht – nichts eingespielt", "The signature of the checksums is invalid – nothing installed").into());
    }
    if !names_version(&String::from_utf8_lossy(&sums), &offer.version) {
        return Err(tf!("Die signierten Prüfsummen gehören nicht zur Fassung {} – nichts eingespielt", "The signed checksums do not belong to version {} – nothing installed", offer.version));
    }
    let want = sum_for(&String::from_utf8_lossy(&sums), &file.name).ok_or_else(|| tf!("{} steht nicht in den signierten Prüfsummen", "{} is not in the signed checksums", file.name))?;
    if !file.sha256.is_empty() && file.sha256 != want {
        return Err(t!("Die Update-Zentrale nennt eine andere Prüfsumme als die signierte – nichts eingespielt", "The update center reports a different checksum than the signed one – nothing installed").into());
    }
    let data = get(&agent, &file.url, 512 << 20)?;
    let got = hex(&Sha256::digest(&data));
    if got != want {
        return Err(tf!("{}: Prüfsumme stimmt nicht – nichts eingespielt", "{}: checksum does not match – nothing installed", file.name));
    }
    let dir = crate::model::data_dir().ok_or(t!("Kein Datenordner", "No data folder"))?.join("updates").join(&offer.version);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&file.name);
    std::fs::write(&path, &data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Where the background check stands.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Nothing newer (or not asked yet).
    Current,
    /// Loaded and checked, ready to be put in place.
    Ready { version: String, path: PathBuf },
    /// Newer, but there is no package for this platform to load (Mac only).
    Hint { version: String, page: String },
    Failed(String),
}

/// Asks in the background: shortly after the start, then once a day.
pub fn watch(current: &'static str, ctx: eframe::egui::Context) -> Receiver<State> {
    if let Some(repo) = HINT_REPO.filter(|_| std::env::var_os("RC_UPDATE_URL").is_none()) {
        return watch_releases(repo, current, ctx);
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        loop {
            let state = match check(current) {
                Ok(o) if !o.newer => State::Current,
                Ok(o) => match package(&o, platform()) {
                    // The Mac without a package in this version: at least say so.
                    None if platform() == "mac" => State::Hint { version: o.version.clone(), page: o.page.clone() },
                    None => State::Current,
                    Some(f) => match fetch(&o, f) {
                        Ok(path) => State::Ready { version: o.version.clone(), path },
                        Err(e) => State::Failed(e),
                    },
                },
                Err(e) => State::Failed(e),
            };
            let stop = matches!(state, State::Ready { .. } | State::Hint { .. });
            if tx.send(state).is_err() {
                return;
            }
            ctx.request_repaint();
            if stop {
                return;
            }
            std::thread::sleep(Duration::from_secs(24 * 3600));
        }
    });
    rx
}

/// The version the question was answered with "Später" for (per device, a small file
/// in the data folder): it does not ask again for that one, only for the next.
pub fn seen() -> Option<String> {
    let f = crate::model::data_dir()?.join("update-gesehen.txt");
    std::fs::read_to_string(f).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

pub fn mark_seen(version: &str) {
    if let Some(d) = crate::model::data_dir() {
        let _ = std::fs::write(d.join("update-gesehen.txt"), version);
    }
}

/// Puts the checked package in place. Windows: the setup waits for this app to close
/// and starts it again – the caller closes the app right after. Linux: `pkexec`.
pub fn install(path: &std::path::Path) -> Result<String, String> {
    if cfg!(windows) {
        std::process::Command::new(path).args(["--still", "--warten", "--starten"]).spawn().map_err(|e| tf!("Setup ließ sich nicht starten: {e}", "Setup could not be started: {e}"))?;
        Ok(t!("Das Update wird eingespielt; Remotes! Commander startet gleich neu.", "The update is being installed; Remotes! Commander restarts shortly.").into())
    } else if cfg!(target_os = "linux") {
        let out = std::process::Command::new("pkexec").arg("dpkg").arg("-i").arg(path).output().map_err(|e| tf!("pkexec fehlt ({e}) – bitte selbst einspielen: sudo dpkg -i {}", "pkexec is missing ({e}) – please install manually: sudo dpkg -i {}", path.display()))?;
        if out.status.success() {
            Ok(t!("Update eingespielt – gilt beim nächsten Start.", "Update installed – takes effect at the next start.").into())
        } else {
            Err(tf!("Nicht eingespielt ({}). Von Hand: sudo dpkg -i {}", "Not installed ({}). Manually: sudo dpkg -i {}", String::from_utf8_lossy(&out.stderr).trim(), path.display()))
        }
    } else {
        // The Mac: the app in the checked package takes the place of this one, and a
        // helper starts it once this one has closed. Where that does not work (the app
        // lies somewhere it cannot write), the package is opened as before.
        // The package lies in updates/<fassung>/: the app in it must carry that version.
        let version = path.parent().and_then(|d| d.file_name()).and_then(|n| n.to_str());
        match mac_running_app().and_then(|app| mac_prepare(path, &app, version).map(|staged| (app, staged))) {
            Ok((app, staged)) => {
                mac_swap_after_exit(&app, &staged, std::process::id(), true)?;
                return Ok(t!("Das Update wird eingespielt; Remotes! Commander startet gleich neu.", "The update is being installed; Remotes! Commander restarts shortly.").into());
            }
            Err(e) => crate::startlog::note(&tf!("Mac-Update: Austausch nicht möglich ({e}) – das Paket wird geöffnet", "Mac update: replacement not possible ({e}) – the package is being opened")),
        }
        let done = std::process::Command::new("/usr/bin/open").arg(path).status().map_err(|e| tf!("Das Paket ließ sich nicht öffnen: {e}", "The package could not be opened: {e}"))?;
        if done.success() {
            Ok(t!("Das Paket ist geöffnet: Remotes! Commander beenden und das Programm in „Programme“ ziehen.", "The package is open: quit Remotes! Commander and drag the program into “Applications”.").into())
        } else {
            Err(tf!("Das Paket ließ sich nicht öffnen – es liegt hier: {}", "The package could not be opened – it is located here: {}", path.display()))
        }
    }
}

/// The .app this program runs from (…/X.app/Contents/MacOS/x).
#[allow(dead_code)]
fn mac_running_app() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.ancestors().nth(3).ok_or(t!("Programmordner unbekannt", "Program folder unknown"))?.to_path_buf();
    if app.extension().and_then(|e| e.to_str()) != Some("app") {
        return Err(tf!("läuft nicht aus einem .app ({})", "not running from an .app ({})", app.display()));
    }
    Ok(app)
}

#[allow(dead_code)]
fn plist_value(app: &std::path::Path, key: &str) -> Option<String> {
    let out = std::process::Command::new("/usr/libexec/PlistBuddy").arg("-c").arg(format!("Print :{key}")).arg(app.join("Contents/Info.plist")).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Opens the checked package, checks the app in it (signature, same bundle id as
/// `current`, and `version` where given) and copies it next to `current` as
/// ".<name>.neu". Returns that copy. Nothing of `current` is touched.
#[allow(dead_code)]
pub fn mac_prepare(dmg: &std::path::Path, current: &std::path::Path, version: Option<&str>) -> Result<PathBuf, String> {
    use std::process::Command;
    let parent = current.parent().ok_or(t!("kein Ordner", "no folder"))?;
    let name = current.file_name().and_then(|n| n.to_str()).ok_or(t!("kein Name", "no name"))?;
    let staged = parent.join(format!(".{name}.neu"));
    let mount = dmg.with_extension("mnt");
    let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mount).status();
    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    let attached = Command::new("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-quiet", "-mountpoint"]).arg(&mount).arg(dmg).status().map_err(|e| e.to_string())?;
    if !attached.success() {
        let _ = std::fs::remove_dir(&mount);
        return Err(t!("Das Paket ließ sich nicht öffnen", "The package could not be opened").into());
    }
    let result = (|| {
        let new = std::fs::read_dir(&mount).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.extension().and_then(|e| e.to_str()) == Some("app")).ok_or(t!("Im Paket liegt kein Programm", "There is no program in the package"))?;
        let signed = Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new).status().map_err(|e| e.to_string())?;
        if !signed.success() {
            return Err(t!("Die Signatur des Programms im Paket stimmt nicht", "The signature of the program in the package is invalid").to_string());
        }
        let (id_new, id_old) = (plist_value(&new, "CFBundleIdentifier"), plist_value(current, "CFBundleIdentifier"));
        if id_new.is_none() || id_new != id_old {
            return Err(t!("Das Programm im Paket ist ein anderes als dieses", "The program in the package is not the same as this one").to_string());
        }
        if let Some(v) = version {
            if plist_value(&new, "CFBundleShortVersionString").as_deref() != Some(v) {
                return Err(tf!("Das Programm im Paket trägt nicht die Fassung {v}", "The program in the package is not version {v}"));
            }
        }
        let _ = std::fs::remove_dir_all(&staged);
        let copied = Command::new("/usr/bin/ditto").arg(&new).arg(&staged).status().map_err(|e| e.to_string())?;
        if !copied.success() {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(tf!("{} ist nicht beschreibbar", "{} is not writable", parent.display()));
        }
        let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&staged).status();
        Ok(staged.clone())
    })();
    let _ = Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&mount).status();
    let _ = std::fs::remove_dir(&mount);
    result
}

/// Starts a helper apart from this process: it waits until `pid` has ended, puts
/// `staged` in the place of `app` (the old one goes only once the new one is there)
/// and, with `start`, opens it.
#[allow(dead_code)]
pub fn mac_swap_after_exit(app: &std::path::Path, staged: &std::path::Path, pid: u32, start: bool) -> Result<(), String> {
    const HELPER: &str = r#"pid="$1"; app="$2"; neu="$3"; start="$4"
i=0
while kill -0 "$pid" 2>/dev/null; do sleep 0.5; i=$((i+1)); [ "$i" -gt 240 ] && exit 1; done
alt="$app.alt.$$"
if mv "$app" "$alt"; then
  if mv "$neu" "$app"; then rm -rf "$alt"; else mv "$alt" "$app"; fi
fi
[ "$start" = 1 ] && /usr/bin/open "$app"
exit 0
"#;
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(HELPER)
        .arg("rc-update")
        .arg(pid.to_string())
        .arg(app)
        .arg(staged)
        .arg(if start { "1" } else { "0" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| tf!("Der Helfer für das Update ließ sich nicht starten: {e}", "The update helper could not be started: {e}"))
}

/// `--update-probe [fassung]`: asks the Zentrale as the given (or this) version would,
/// loads and checks the package – puts nothing in place. Returns the exit code.
pub fn probe(current: &str) -> i32 {
    println!("Update-Zentrale {} · Programm {PROGRAM} · Plattform {} · eigene Fassung {current}", base(), platform());
    let offer = match check(current) {
        Ok(o) => o,
        Err(e) => {
            println!("FEHLER {e}");
            return 2;
        }
    };
    println!("Neueste Fassung {} – {}", offer.version, if offer.newer { "neuer" } else { t!("nicht neuer", "not newer") });
    if !offer.newer {
        return 0;
    }
    // The Mac only gets the hint; checked all the same, for the probe.
    let Some(file) = package(&offer, platform()) else {
        println!("Kein Paket für {} in dieser Fassung", platform());
        return 1;
    };
    match fetch(&offer, file) {
        Ok(path) => {
            println!("{} geladen, Signatur und Prüfsumme in Ordnung: {}", file.name, path.display());
            println!("{}", if platform() == "mac" { t!("Mac: ersetzt würde das Programm mit „Jetzt aktualisieren“ in der App", "Mac: the program would be replaced with “Update now” in the app") } else { t!("Eingespielt würde es mit „Jetzt aktualisieren“ in der App", "It would be installed with “Update now” in the app") });
            let _ = std::fs::remove_file(&path);
            if let Some(dir) = path.parent() {
                let _ = std::fs::remove_dir(dir);
            }
            0
        }
        Err(e) => {
            println!("FEHLER {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(later("2.2.10", "2.2.9"));
        assert!(later("2.3", "2.2.9"));
        assert!(!later("2.2.7", "2.2.7"));
        assert!(!later("2.2.6", "2.2.7"));
        assert!(later("2.2.7", "2.2.7-beta.1"));
        assert!(!later("2.2.7-beta.1", "2.2.7"));
    }

    #[test]
    fn the_answer_is_read_and_the_package_picked() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"fassung":"2.2.7","neuer":true,"seite":"https://x/p","dateien":[
              {"name":"Remotes-Commander.exe","groesse":1,"sha256":"AA","url":"https://x/a"},
              {"name":"Remotes-Commander-Setup.exe","groesse":2,"sha256":"bb","url":"https://x/b"},
              {"name":"remotes-commander_2.2.7_amd64.deb","groesse":3,"sha256":"cc","url":"https://x/c"},
              {"name":"Remotes-Commander-macOS.dmg","groesse":4,"sha256":"dd","url":"https://x/d"}]}"#,
        )
        .unwrap();
        let o = parse_offer(&v).unwrap();
        assert_eq!((o.version.as_str(), o.newer, o.files.len()), ("2.2.7", true, 4));
        assert_eq!(o.files[0].sha256, "aa");
        assert_eq!(package(&o, "windows").unwrap().url, "https://x/b");
        assert_eq!(package(&o, "linux").unwrap().url, "https://x/c");
        assert_eq!(package(&o, "mac").unwrap().url, "https://x/d");
    }

    #[test]
    fn only_what_the_release_key_signed_counts() {
        use ed25519_dalek::{Signer, SigningKey};
        let sums = b"aa  A.exe\nbb  B.deb\n";
        // A key of its own is not the release key.
        let other = SigningKey::from_bytes(&[7; 32]);
        let sig = base64::engine::general_purpose::STANDARD.encode(other.sign(sums).to_bytes());
        assert!(!signature_ok(sums, &sig));
        assert!(!signature_ok(sums, "kein base64"));
        assert_eq!(sum_for("aa  A.exe\nbb  B.deb\n", "B.deb").as_deref(), Some("bb"));
        assert_eq!(sum_for("aa *A.exe\n", "A.exe").as_deref(), Some("aa"));
        assert_eq!(sum_for("aa  A.exe\n", "C"), None);
    }

    #[test]
    fn the_signed_list_says_which_version_it_is_for() {
        let sums = "aa  FASSUNG-2.6.1.txt\nbb  Remotes-Commander-Setup.exe\n";
        assert!(names_version(sums, "2.6.1"));
        assert!(!names_version(sums, "2.7.0"), "an old list handed out as a new version");
        assert!(!names_version("bb  Remotes-Commander-Setup.exe\n", "2.6.1"));
    }

    /// The public version asks its own project (the export rewrites names, not this one).
    #[test]
    fn the_hint_goes_to_the_project_itself() {
        let owner: String = ["pks", "ledge"].concat();
        assert!(HINT_REPO.is_none_or(|r| r == format!("https://github.com/{owner}/remotes-commander")));
    }

    #[test]
    fn a_release_on_github_becomes_a_hint_to_its_own_page() {
        let repo = "https://github.com/x/y";
        let read = |tag: &str| read_release(&serde_json::json!({ "tag_name": tag, "html_url": "https://example.org/anderswo" }), repo, "2.6.1");
        assert_eq!(read("v2.7.0"), Some(State::Hint { version: "2.7.0".into(), page: "https://github.com/x/y/releases/tag/v2.7.0".into() }));
        assert_eq!(read("v2.6.1"), Some(State::Current));
        assert_eq!(read("v3/../../z"), None);
        assert_eq!(read_release(&serde_json::json!({}), repo, "2.6.1"), None);
    }

    #[test]
    fn the_published_checksums_of_2_2_7_carry_the_release_signature() {
        let sums = include_bytes!("testdaten/SHA256SUMS-2.2.7.txt");
        let sig = include_str!("testdaten/SHA256SUMS-2.2.7.txt.sig");
        assert!(signature_ok(sums, sig));
        assert_eq!(sum_for(&String::from_utf8_lossy(sums), "Remotes-Commander-Setup.exe").as_deref().map(|h| &h[..8]), Some("a633ab4a"));
        // One changed byte: no longer.
        let mut bad = sums.to_vec();
        bad[0] ^= 1;
        assert!(!signature_ok(&bad, sig));
    }

    /// The real 2.2.7 on the Zentrale: found from 2.2.6, loaded and checked.
    #[test]
    #[ignore = "braucht die Update-Zentrale"]
    fn the_published_version_is_signed() {
        assert_eq!(probe("2.2.6"), 0);
    }
}
