//! The maintenance look of "Alle prüfen" and "Verbindung prüfen": how full a server's
//! disks are, how many updates are waiting, and whether it wants a restart.
//!
//! It only looks. The script (upkeep.sh, on Windows upkeep.ps1) reads what the system
//! already knows: it fetches no package lists, installs nothing and needs no root. That
//! is why the age of the package lists is said when they are old – the number of updates
//! is only as fresh as they are. The iOS app reads the same answer (Upkeep.swift).

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use crate::check::{Line, Mark};
use crate::model::Host;

const SH: &str = include_str!("upkeep.sh");
const PS: &str = include_str!("upkeep.ps1");
/// apt works out what an upgrade would do, Windows asks its update service: some seconds.
const LIMIT: Duration = Duration::from_secs(40);
/// Package lists older than this many days are named.
const OLD_LISTS: u32 = 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: String,
    /// Kilobytes.
    pub free: u64,
    pub percent: u32,
}

impl Disk {
    /// Nearly full: nine tenths and not much left, or as good as full however big it is.
    pub fn tight(&self) -> bool {
        self.percent >= 97 || (self.percent >= 90 && self.free < 100 * 1024 * 1024)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Upkeep {
    pub system: String,
    /// The fullest first.
    pub disks: Vec<Disk>,
    /// None: this system wasn't asked, or didn't say.
    pub updates: Option<u32>,
    pub security: u32,
    /// Age of the package lists in days.
    pub lists: Option<u32>,
    pub reboot: Option<bool>,
    pub up_days: Option<u64>,
}

/// The command for a Windows machine, in one piece no shell has a say in.
fn powershell() -> String {
    use base64::Engine;
    let bytes: Vec<u8> = PS.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("powershell -NoProfile -NonInteractive -OutputFormat Text -EncodedCommand {}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

fn posix() -> String {
    format!("sh -c {}", crate::model::sh_quote(SH))
}

/// Asks the host. Err: why nothing came of it.
pub fn look(h: &Host) -> Result<Upkeep, String> {
    let go = Arc::new(AtomicBool::new(false));
    let windows = h.kind == "windows";
    let mut o = crate::sshrun::run(h, &if windows { powershell() } else { posix() }, LIMIT, &go);
    // Not said to be a Windows machine, but it doesn't know "sh": then it is one.
    if !windows && matches!(o.code, Some(c) if c != 0 && c != 255) && !o.out.contains("rc2=1") {
        o = crate::sshrun::run(h, &powershell(), LIMIT, &go);
    }
    parse(&o.out).ok_or_else(|| crate::sshrun::trouble(h, &o).unwrap_or_else(|| t!("Das Gerät versteht die Abfrage nicht (kein Linux, macOS oder Windows mit Shell)", "The device does not understand the query (no Linux, macOS or Windows with a shell)").into()))
}

/// Reads the script's answer. None: it isn't one.
pub fn parse(text: &str) -> Option<Upkeep> {
    let mut u = Upkeep::default();
    let mut ours = false;
    let mut seen: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line == "rc2=1" {
            ours = true;
        } else if let Some(df) = line.strip_prefix("df ") {
            if let Some((source, d)) = disk(df) {
                // The same file system mounted in several places counts once.
                if !seen.contains(&source) {
                    seen.push(source);
                    u.disks.push(d);
                }
            }
        } else if let Some((key, value)) = line.split_once('=') {
            let n = || value.trim().parse::<u32>().ok();
            match key {
                "os" => u.system = value.trim().to_string(),
                "updates" => u.updates = n(),
                "security" => u.security = n().unwrap_or(0),
                "lists" => u.lists = n(),
                "reboot" => u.reboot = n().map(|n| n > 0),
                "up" => u.up_days = value.trim().parse::<u64>().ok().map(|s| s / 86_400),
                _ => {}
            }
        }
    }
    u.disks.sort_by(|a, b| b.percent.cmp(&a.percent).then(a.free.cmp(&b.free)));
    ours.then_some(u)
}

/// One line of `df -Pk`: the file system it is, and how full – if it is one that can
/// run full: no memory file systems, no container layers, no read-only images.
fn disk(line: &str) -> Option<(String, Disk)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    // The source may contain blanks (a Mac's device services): count from the first
    // run of "number number number percent%".
    let at = (1..words.len().checked_sub(4)?).find(|&i| words[i..i + 3].iter().all(|w| w.parse::<u64>().is_ok()) && words[i + 3].ends_with('%'))?;
    let source = words[..at].join(" ");
    let size: u64 = words[at].parse().ok()?;
    let free: u64 = words[at + 2].parse().ok()?;
    let percent: u32 = words[at + 3].trim_end_matches('%').parse().ok()?;
    let name = words[at + 4..].join(" ");
    const NOT: [&str; 10] = ["tmpfs", "devtmpfs", "udev", "none", "overlay", "shm", "efivarfs", "devfs", "log2ram", "/dev/fuse"];
    let odd = NOT.contains(&source.as_str())
        || source.starts_with("/dev/loop")
        || source.starts_with("/dev/sr")
        || source.starts_with("map ")
        || source.starts_with("com.apple.")
        || source.contains("://")
        || (name.starts_with("/System/Volumes/") && name != "/System/Volumes/Data")
        || name.starts_with("/Library/Developer/")
        || name.starts_with("/private/var/run/")
        || name.starts_with("/snap/");
    // Small ones don't matter – but a full /boot holds up kernel updates.
    let small = size < 1024 * 1024 && !name.starts_with("/boot");
    if odd || small || name.is_empty() {
        return None;
    }
    let name = if name == "/System/Volumes/Data" { "Macintosh HD".into() } else { name };
    Some((source, Disk { name, free, percent }))
}

/// "82 GB", "1,4 TB".
pub fn size(kb: u64) -> String {
    let gb = kb as f64 / (1024.0 * 1024.0);
    let point = |s: String| if crate::i18n::en() { s } else { s.replace('.', ",") };
    if gb >= 1000.0 {
        point(format!("{:.1} TB", gb / 1024.0))
    } else if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        point(format!("{gb:.1} GB"))
    } else {
        format!("{} MB", kb / 1024)
    }
}

impl Upkeep {
    /// Something of it wants a hand.
    pub fn wants_attention(&self) -> bool {
        self.reboot == Some(true) || self.security > 0 || self.disks.iter().any(Disk::tight)
    }

    /// "83 % belegt · 12 Updates · Neustart nötig" – for the host's row.
    pub fn short(&self) -> String {
        let mut parts = Vec::new();
        if let Some(d) = self.disks.first() {
            parts.push(tf!("{} % belegt", "{} % used", d.percent));
        }
        match self.updates {
            // Old lists know of no new updates: "up to date" would say too much.
            Some(0) if self.lists.is_some_and(|d| d > OLD_LISTS) => parts.push(t!("Paketlisten veraltet", "package lists outdated").into()),
            Some(0) => parts.push(t!("aktuell", "up to date").into()),
            Some(1) => parts.push(t!("1 Update", "1 update").into()),
            Some(n) => parts.push(tf!("{n} Updates", "{n} updates")),
            None => {}
        }
        if self.reboot == Some(true) {
            parts.push(t!("Neustart nötig", "restart needed").into());
        }
        parts.join(" · ")
    }

    /// The lines of the report.
    pub fn lines(&self) -> Vec<Line> {
        let mut v = Vec::new();
        let mut add = |mark, what: &str, detail: String| v.push(Line { mark, what: what.into(), detail });
        // All that are tight; otherwise the fullest one says enough.
        let tight: Vec<&Disk> = self.disks.iter().filter(|d| d.tight()).collect();
        let shown: Vec<&Disk> = if tight.is_empty() { self.disks.iter().take(1).collect() } else { tight };
        for d in shown {
            let text = tf!("{} % belegt, {} frei auf {}", "{} % used, {} free on {}", d.percent, size(d.free), d.name);
            add(if d.tight() { Mark::Warn } else { Mark::Info }, t!("Speicher", "Storage"), text);
        }
        if let Some(n) = self.updates {
            let mut text = match (n, self.security) {
                (0, _) => t!("keine offen", "none pending").to_string(),
                (1, 0) => t!("1 offen", "1 pending").to_string(),
                (n, 0) => tf!("{n} offen", "{n} pending"),
                (n, s) => tf!("{n} offen, davon {s} für die Sicherheit", "{n} pending, {s} of them security updates"),
            };
            if let Some(days) = self.lists.filter(|d| *d > OLD_LISTS) {
                text.push_str(&tf!(" – Stand der Paketlisten: vor {days} Tagen", " – package lists are {days} days old"));
            }
            add(if self.security > 0 { Mark::Warn } else { Mark::Info }, "Updates", text);
        }
        let up = match self.up_days {
            Some(0) => t!("läuft seit heute", "running since today").to_string(),
            Some(1) => t!("läuft seit 1 Tag", "running for 1 day").to_string(),
            Some(n) => tf!("läuft seit {n} Tagen", "running for {n} days"),
            None => String::new(),
        };
        match self.reboot {
            Some(true) => {
                let mut text = t!("nötig, damit eingespielte Updates wirken", "needed for installed updates to take effect").to_string();
                if !up.is_empty() {
                    text.push_str(&format!(" – {up}"));
                }
                add(Mark::Warn, t!("Neustart", "Restart"), text);
            }
            Some(false) => add(Mark::Info, t!("Neustart", "Restart"), [t!("nicht nötig", "not needed"), up.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" – ")),
            None if !up.is_empty() => add(Mark::Info, t!("Betrieb", "Uptime"), up),
            None => {}
        }
        if !self.system.is_empty() {
            add(Mark::Info, "System", self.system.clone());
        }
        v
    }

    /// Made up for the preview.
    pub fn demo(index: usize, h: &Host) -> Upkeep {
        let d = |name: &str, percent, free: u64| Disk { name: name.into(), percent, free: free * 1024 * 1024 };
        let windows = h.kind == "windows";
        Upkeep {
            system: if windows { "Microsoft Windows 11 Pro" } else if h.kind == "mac" { "macOS 27.3" } else { "Debian GNU/Linux 13 (trixie)" }.into(),
            disks: vec![if windows { d("C:", 61, 380) } else if index % 6 == 1 { d("/srv", 92, 41) } else { d("/", 24 + (index as u32 * 13) % 50, 210) }],
            updates: Some([0, 12, 3, 0, 0, 2][index % 6]),
            security: if index % 6 == 1 { 4 } else { 0 },
            lists: Some(0),
            reboot: Some(index == 2),
            up_days: Some(3 + index as u64 * 9),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debian_server_is_read() {
        let u = parse(
            "rc2=1\nos=Debian GNU/Linux 13 (trixie)\ndf Filesystem 1024-blocks Used Available Capacity Mounted on\ndf udev 49186364 0 49186364 0% /dev\n\
             df rpool/ROOT/pve-1 510657024 28023680 482633344 6% /\ndf rpool/main 2812365440 2329732096 482633344 83% /media/Main Storage\n\
             df rpool/main 2812365440 2329732096 482633344 83% /DATA\ndf overlay 2812364160 2329732096 482632064 99% /var/lib/docker/overlay2/x\n\
             df /dev/loop3 65536 65536 0 100% /snap/core/1\ndf /dev/sda2 498532 470000 28532 95% /boot\nup=394871\nupdates=3\nsecurity=0\nlists=12\nreboot=1\nend=1\n",
        )
        .unwrap();
        assert_eq!(u.disks.iter().map(|d| (d.name.as_str(), d.percent)).collect::<Vec<_>>(), [("/boot", 95), ("/media/Main Storage", 83), ("/", 6)]);
        assert_eq!((u.updates, u.security, u.lists, u.reboot, u.up_days), (Some(3), 0, Some(12), Some(true), Some(4)));
        assert!(u.wants_attention());
        assert_eq!(u.short(), "95 % belegt · 3 Updates · Neustart nötig");
        let lines = u.lines();
        assert_eq!((lines[0].mark, lines[0].detail.as_str()), (Mark::Warn, "95 % belegt, 27 MB frei auf /boot"));
        assert_eq!((lines[1].mark, lines[1].detail.as_str()), (Mark::Info, "3 offen – Stand der Paketlisten: vor 12 Tagen"));
        assert_eq!(lines[2].mark, Mark::Warn);
    }

    #[test]
    fn a_mac_and_a_windows_machine_are_read() {
        let u = parse(
            "rc2=1\nos=macOS 27.3\ndf /dev/disk3s1s1 482797652 13705676 76337428 16% /\ndf /dev/disk3s5 482797652 365337912 76337428 83% /System/Volumes/Data\n\
             df /dev/disk3s2 482797652 18932004 76337428 20% /System/Volumes/Preboot\ndf /dev/disk7s1 19531776 18964532 517676 98% /Library/Developer/CoreSimulator/Volumes/iOS\n\
             df devices -- file:///private/x/Data/ 1073741824 0 1073741824 0% /private/x/Devices\nupdates=0\nend=1",
        )
        .unwrap();
        assert_eq!(u.disks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Macintosh HD", "/"]);
        assert_eq!((u.updates, u.reboot), (Some(0), None));
        let u = parse("rc2=1\r\nos=Microsoft Windows 11 Pro\r\nup=390773\r\ndf C: 3380010704 3294433024 85577680 98% C:\r\nupdates=0\r\nsecurity=0\r\nreboot=0\r\nend=1\r\n").unwrap();
        assert_eq!(u.disks, [Disk { name: "C:".into(), free: 85_577_680, percent: 98 }]);
        assert_eq!(u.reboot, Some(false));
    }

    #[test]
    fn anything_else_is_no_answer() {
        assert_eq!(parse("Welcome to RouterOS\nbad command name sh"), None);
        assert_eq!(parse(""), None);
        // Cut off in the middle: what is there counts.
        assert_eq!(parse("rc2=1\ndf /dev/sda1 100").unwrap().disks, []);
    }

    #[test]
    fn big_disks_may_be_fuller() {
        let d = |percent, gb: u64| Disk { name: "/".into(), percent, free: gb * 1024 * 1024 }.tight();
        assert!(d(92, 20) && d(98, 400));
        assert!(!d(92, 900) && !d(89, 5));
        assert_eq!(size(85_577_680), "82 GB");
        assert_eq!(size(3 * 1024 * 1024 / 2), "1,5 GB");
        assert_eq!(size(2_200_420_224), "2,0 TB");
    }

    #[test]
    fn the_ios_app_asks_the_same() {
        let swift = include_str!("../ios/Remotes Commander.swiftpm/Upkeep.swift").replace("\r\n", "\n");
        for script in [SH, PS] {
            let script = script.replace("\r\n", "\n");
            assert!(swift.contains(&format!("#\"\"\"\n{}\n\"\"\"#", script)), "Upkeep.swift: {}", &script[..40]);
        }
    }

    #[test]
    fn the_scripts_change_nothing() {
        // Words that would change something, install, fetch or ask for a password.
        for word in ["sudo", "rm ", " > /", "install", "apt-get update", "apt update", "upgrade -y", "Remove-", "Set-", "Install(", "Installer", "Restart", "shutdown", "Download"] {
            assert!(!SH.replace("dist-upgrade", "").contains(word), "{word}");
            assert!(!PS.contains(word), "{word}");
        }
        // Said twice: apt only plays it through.
        assert!(SH.contains("apt-get -s "));
        // In one piece through any login shell: no single quotes inside.
        assert!(!SH.contains('\''));
    }

    /// `RC_LIVE_HOSTS="server win:office" cargo test live_look -- --ignored --nocapture`
    #[test]
    #[ignore = "asks real machines over SSH, read-only"]
    fn live_look() {
        for name in std::env::var("RC_LIVE_HOSTS").unwrap_or_default().split_whitespace() {
            let (kind, address) = name.split_once(':').unwrap_or(("server", name));
            let h = Host { address: address.into(), ssh: true, kind: if kind == "win" { "windows" } else { kind }.into(), ..Default::default() };
            match look(&h) {
                Ok(u) => {
                    println!("== {name}: {}", u.short());
                    u.lines().iter().for_each(|l| println!("   {:?} {}: {}", l.mark, l.what, l.detail));
                }
                Err(e) => println!("== {name}: – {e}"),
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_script_runs_here() {
        let o = std::process::Command::new("sh").args(["-c", &posix()]).output().unwrap();
        let u = parse(&String::from_utf8_lossy(&o.stdout)).unwrap();
        assert!(!u.disks.is_empty(), "{}", String::from_utf8_lossy(&o.stdout));
    }
}
