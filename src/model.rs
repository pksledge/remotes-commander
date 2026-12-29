//! Saved data: hosts, snippets, port-forwarding rules and the connection history.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Host {
    pub id: u64,
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub identity_file: String,
    pub group: String,
    pub tags: String,
    pub color: usize,
    pub startup_command: String,
    pub last_connected: u64,
    /// Forward the local SSH agent to the host (ssh -A).
    #[serde(skip_serializing_if = "is_false")]
    pub agent_forwarding: bool,
    /// Connect through another host first (ssh -J).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub jump_host: String,
    /// SSH is offered for this host (on unless turned off; older data has no field).
    #[serde(skip_serializing_if = "is_true", default = "yes")]
    pub ssh: bool,
    /// PowerShell remoting (WinRM) to this host's address.
    #[serde(skip_serializing_if = "is_false")]
    pub powershell: bool,
    /// Remote Desktop (RDP) to this host's address.
    #[serde(skip_serializing_if = "is_false")]
    pub rdp: bool,
    /// RDP port; 0 = 3389.
    #[serde(skip_serializing_if = "is_zero")]
    pub rdp_port: u16,
    /// Windows user name for PowerShell and RDP (e.g. DOMAIN\\name); empty = the SSH user.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub windows_user: String,
    /// RustDesk to this host, by its RustDesk ID (empty: the address, for direct IP access).
    #[serde(skip_serializing_if = "is_false")]
    pub rustdesk: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rustdesk_id: String,
    /// Stored passwords. The vault is encrypted on disk (DPAPI) and end-to-end for the
    /// sync server, so they live with the host; empty = asked when connecting.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub windows_password: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rustdesk_password: String,
    /// TeamViewer to this host by its TeamViewer ID.
    #[serde(skip_serializing_if = "is_false")]
    pub teamviewer: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub teamviewer_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub teamviewer_password: String,
    /// VNC (a Mac's Screen Sharing, or any VNC server) in the built-in viewer.
    #[serde(skip_serializing_if = "is_false")]
    pub vnc: bool,
    /// VNC port; 0 = 5900.
    #[serde(skip_serializing_if = "is_zero")]
    pub vnc_port: u16,
    /// The Mac's user name (Apple sign-in); empty = VNC password only.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vnc_user: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vnc_password: String,
    /// VNC: only watch, send no keys or pointer (RealVNC's SendKeyEvents/SendPointerEvents = 0).
    #[serde(skip_serializing_if = "is_false")]
    pub vnc_view_only: bool,
    /// VNC scaling as RealVNC names it: "" = FitAutoAspect, "Fit", "None".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vnc_scaling: String,
    /// Web pages of this host (Proxmox, a router, a NAS …) opened in a tab, with the
    /// sign-in filled in. New in version 2; older apps do not know the field.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub web: Vec<WebLogin>,
    /// Free notes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Shown under "Favoriten".
    #[serde(skip_serializing_if = "is_false")]
    pub favorite: bool,
    /// What kind of machine it is, for its picture: "", "linux", "windows", "mac",
    /// "router", "nas", "vm", "cloud".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// The network card's address, for Wake-on-LAN. New in schema 3.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mac: String,
    /// The host's file shares (SMB) are offered. New in schema 3.
    #[serde(skip_serializing_if = "is_false")]
    pub smb: bool,
    /// The share to open, e.g. "Daten" or "Daten/Bilder"; empty = the host's list of shares.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub smb_share: String,
    /// A second way to the same machine (its Tailscale name or address, say), taken
    /// when the first address doesn't answer. New in schema 6.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address2: String,
    /// When a session to this host last really stood (`last_connected` is the last
    /// attempt). New in schema 6.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub last_ok: u64,
    /// A TeamViewer session link (an https address on teamviewer.com), opened instead
    /// of the partner ID or besides it. It can carry a session's token, so it is never
    /// written to the history. New in schema 7.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub teamviewer_link: String,
    /// What puts the machine to sleep again, run over SSH after a session it was woken
    /// for (see awake.rs). Empty: not offered. New in schema 10.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sleep_command: String,
    /// The name of the Vaultwarden/Bitwarden entry the password is read from when
    /// connecting; the password itself is not stored here. New in schema 10.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vault_item: String,
    /// What a Remote Desktop session to this host may use of this computer. None: the host
    /// is from before there was a choice and keeps all of it. New in schema 11.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rdp_share: Option<crate::safety::RdpShare>,
    /// The clipboard with this host's VNC screen: "" = as in the settings, "off", "in"
    /// (only from there to here), "both". New in schema 11.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vnc_clipboard: String,
}

/// One web page of a host and how to sign in there.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WebLogin {
    /// A number of its own (schema 9): a workspace names its page by it, so the page
    /// stays the same one when it is renamed, moved or given another address – and no
    /// other page of the same name stands in once it is deleted. 0: not numbered yet
    /// (`number_web_pages` does that).
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub id: u64,
    pub label: String,
    pub url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub username: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
    /// Fill the sign-in form when the page shows one.
    #[serde(skip_serializing_if = "is_false")]
    pub fill: bool,
    /// Also press the sign-in button (once per tab).
    #[serde(skip_serializing_if = "is_false")]
    pub submit: bool,
    /// Accept the page's own certificate (Proxmox, PBS, routers).
    #[serde(skip_serializing_if = "is_false")]
    pub self_signed: bool,
}

impl WebLogin {
    /// The address with a scheme: "198.51.100.43:8006" becomes "https://198.51.100.43:8006".
    pub fn full_url(&self) -> String {
        let u = self.url.trim();
        if u.is_empty() || u.contains("://") { u.to_string() } else { format!("https://{u}") }
    }

    /// Scheme, host and port of the page: the sign-in is only ever filled in there.
    pub fn origin(&self) -> String {
        let u = self.full_url();
        let Some((scheme, rest)) = u.split_once("://") else { return String::new() };
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        format!("{}://{}", scheme.to_lowercase(), host.to_lowercase())
    }

    pub fn display_name(&self) -> String {
        if self.label.trim().is_empty() {
            self.origin().split("://").nth(1).unwrap_or("").to_string()
        } else {
            self.label.trim().to_string()
        }
    }
}

/// The fields of a host that only version 2 knows.
impl Host {
    pub fn has_v2_fields(&self) -> bool {
        !self.web.is_empty() || !self.notes.is_empty() || self.favorite || !self.kind.is_empty()
    }

    pub fn take_v2_fields(&mut self, from: &Host) {
        self.web = from.web.clone();
        self.notes = from.notes.clone();
        self.favorite = from.favorite;
        self.kind = from.kind.clone();
    }

    /// The fields that came with schema 3 (Wake-on-LAN, file shares).
    pub fn has_v3_fields(&self) -> bool {
        !self.mac.is_empty() || self.smb || !self.smb_share.is_empty()
    }

    pub fn take_v3_fields(&mut self, from: &Host) {
        self.mac = from.mac.clone();
        self.smb = from.smb;
        self.smb_share = from.smb_share.clone();
    }

    /// The fields that came with schema 6 (second address, last successful session).
    pub fn has_v6_fields(&self) -> bool {
        !self.address2.is_empty() || self.last_ok != 0
    }

    pub fn take_v6_fields(&mut self, from: &Host) {
        self.address2 = from.address2.clone();
        self.last_ok = from.last_ok;
    }

    /// The field that came with schema 7 (TeamViewer session link).
    pub fn has_v7_fields(&self) -> bool {
        !self.teamviewer_link.is_empty()
    }

    pub fn take_v7_fields(&mut self, from: &Host) {
        self.teamviewer_link = from.teamviewer_link.clone();
    }

    /// The fields that came with schema 10 (sleep command, entry in the password vault).
    pub fn has_v10_fields(&self) -> bool {
        !self.sleep_command.is_empty() || !self.vault_item.is_empty()
    }

    pub fn take_v10_fields(&mut self, from: &Host) {
        self.sleep_command = from.sleep_command.clone();
        self.vault_item = from.vault_item.clone();
    }

    /// The fields that came with schema 11 (what Remote Desktop shares, VNC's clipboard).
    pub fn has_v11_fields(&self) -> bool {
        self.rdp_share.is_some() || !self.vnc_clipboard.is_empty()
    }

    pub fn take_v11_fields(&mut self, from: &Host) {
        self.rdp_share = from.rdp_share;
        self.vnc_clipboard = from.vnc_clipboard.clone();
    }

    /// What Remote Desktop may use of this computer.
    pub fn rdp_shares(&self) -> crate::safety::RdpShare {
        self.rdp_share.unwrap_or(crate::safety::RdpShare::ALL)
    }

    /// The host with the address it is reached at.
    pub fn at(&self, address: &str) -> Host {
        Host { address: address.to_string(), ..self.clone() }
    }

    /// What "TeamViewer" does for this host, decided before anything is started.
    /// `installed`: TeamViewer is on this computer.
    pub fn teamviewer_way(&self, installed: bool) -> TeamViewerWay {
        let id = parse_partner_id(&self.teamviewer_id).is_some();
        let link = teamviewer_link(&self.teamviewer_link).is_some();
        match (id, link, installed) {
            (true, _, true) => TeamViewerWay::App,
            (false, true, true) => TeamViewerWay::LinkToApp,
            (_, true, false) => TeamViewerWay::LinkInTab,
            (true, false, false) => TeamViewerWay::Web,
            (false, false, _) => TeamViewerWay::Nothing,
        }
    }

    /// The share as Windows writes it: `\\\\rechner\\freigabe\\ordner`. `address` is the machine.
    pub fn smb_unc(&self, address: &str) -> String {
        let share = self.smb_share.trim().trim_matches(['/', '\\']).replace('/', "\\");
        if share.is_empty() { format!("\\\\{address}") } else { format!("\\\\{address}\\{share}") }
    }

    /// The share as a link (`smb://rechner/freigabe/ordner`), as a Mac or an iPhone opens it.
    pub fn smb_url(&self, address: &str) -> String {
        let share = self.smb_share.trim().trim_matches(['/', '\\']).replace('\\', "/");
        let share: Vec<String> = share.split('/').filter(|p| !p.is_empty()).map(|p| p.replace(' ', "%20")).collect();
        if share.is_empty() { format!("smb://{address}") } else { format!("smb://{address}/{}", share.join("/")) }
    }
}

fn yes() -> bool {
    true
}

impl Default for Host {
    fn default() -> Self {
        Host {
            id: 0,
            label: String::new(),
            address: String::new(),
            port: 0,
            username: String::new(),
            identity_file: String::new(),
            group: String::new(),
            tags: String::new(),
            color: 0,
            startup_command: String::new(),
            last_connected: 0,
            agent_forwarding: false,
            jump_host: String::new(),
            ssh: true,
            powershell: false,
            rdp: false,
            rdp_port: 0,
            windows_user: String::new(),
            rustdesk: false,
            rustdesk_id: String::new(),
            password: String::new(),
            windows_password: String::new(),
            rustdesk_password: String::new(),
            teamviewer: false,
            teamviewer_id: String::new(),
            teamviewer_password: String::new(),
            vnc: false,
            vnc_port: 0,
            vnc_user: String::new(),
            vnc_password: String::new(),
            vnc_view_only: false,
            vnc_scaling: String::new(),
            web: Vec::new(),
            notes: String::new(),
            favorite: false,
            kind: String::new(),
            mac: String::new(),
            smb: false,
            smb_share: String::new(),
            address2: String::new(),
            last_ok: 0,
            teamviewer_link: String::new(),
            sleep_command: String::new(),
            vault_item: String::new(),
            rdp_share: None,
            vnc_clipboard: String::new(),
        }
    }
}

fn is_true(b: &bool) -> bool {
    *b
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

/// The kinds of connection a host can have, for its pictograms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Ssh,
    PowerShell,
    Rdp,
    RustDesk,
    TeamViewer,
    Vnc,
    Web,
    Smb,
}

impl Protocol {
    /// A name that stays the same in saved data (workspaces).
    pub fn key(self) -> &'static str {
        match self {
            Protocol::Ssh => "ssh",
            Protocol::PowerShell => "powershell",
            Protocol::Rdp => "rdp",
            Protocol::RustDesk => "rustdesk",
            Protocol::TeamViewer => "teamviewer",
            Protocol::Vnc => "vnc",
            Protocol::Web => "web",
            Protocol::Smb => "smb",
        }
    }

    pub fn from_key(key: &str) -> Option<Protocol> {
        Protocol::ALL.iter().copied().find(|p| p.key() == key)
    }

    /// The order the pictograms are shown in.
    pub const ALL: [Protocol; 8] = [
        Protocol::Ssh,
        Protocol::Rdp,
        Protocol::Vnc,
        Protocol::RustDesk,
        Protocol::TeamViewer,
        Protocol::Web,
        Protocol::Smb,
        Protocol::PowerShell,
    ];

    /// Short name for chips and tabs.
    pub fn short(self) -> &'static str {
        match self {
            Protocol::Ssh => "SSH",
            Protocol::PowerShell => "PowerShell",
            Protocol::Rdp => "RDP",
            Protocol::RustDesk => "RustDesk",
            Protocol::TeamViewer => "TeamViewer",
            Protocol::Vnc => "VNC",
            Protocol::Web => "Web",
            Protocol::Smb => t!("Freigabe", "Share"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Protocol::Ssh => "SSH",
            Protocol::PowerShell => "PowerShell",
            Protocol::Rdp => t!("Remotedesktop", "Remote Desktop"),
            Protocol::RustDesk => "RustDesk",
            Protocol::TeamViewer => "TeamViewer",
            Protocol::Vnc => t!("VNC / Bildschirmfreigabe", "VNC / Screen Sharing"),
            Protocol::Web => t!("Weboberfläche", "Web interface"),
            Protocol::Smb => t!("Dateifreigabe (SMB)", "File share (SMB)"),
        }
    }
}

impl Host {
    pub fn has(&self, p: Protocol) -> bool {
        match p {
            Protocol::Ssh => self.ssh,
            Protocol::PowerShell => self.powershell,
            Protocol::Rdp => self.rdp,
            Protocol::RustDesk => self.rustdesk,
            Protocol::TeamViewer => self.teamviewer,
            Protocol::Vnc => self.vnc,
            Protocol::Web => !self.web.is_empty(),
            Protocol::Smb => self.smb,
        }
    }

    pub fn protocols(&self) -> Vec<Protocol> {
        Protocol::ALL.iter().copied().filter(|p| self.has(*p)).collect()
    }

    /// Arguments for TeamViewer: `--id <ID>`; `file_transfer` adds `--mode
    /// fileTransfer`. The stored password is *not* among them: a program's arguments
    /// can be read by every other program of the user (and end up in logs), and
    /// `--PasswordB64` is only an encoding. It is handed over through the clipboard
    /// instead (`remote::copy_secret`).
    pub fn teamviewer_args(&self, file_transfer: bool) -> Vec<String> {
        let id = parse_partner_id(&self.teamviewer_id).map(|v| v.to_string()).unwrap_or_default();
        let mut a = vec!["--id".to_string(), id];
        if file_transfer {
            a.push("--mode".into());
            a.push("fileTransfer".into());
        }
        a
    }

    /// The settings the built-in VNC viewer connects with.
    pub fn vnc_settings(&self) -> crate::vnc::settings::VncSettings {
        crate::vnc::settings::VncSettings {
            port: self.vnc_port,
            username: self.vnc_user.trim().to_string(),
            password: self.vnc_password.clone(),
            view_only: self.vnc_view_only,
            scaling: if self.vnc_scaling.is_empty() { "FitAutoAspect".into() } else { self.vnc_scaling.clone() },
            launcher: crate::vnc::settings::Launcher::BuiltIn,
            clipboard: crate::safety::now().vnc_clipboard(&self.vnc_clipboard),
            ..Default::default()
        }
    }

    /// A Remote Desktop connection file (.rdp) for mstsc: address, user, size or full
    /// screen, and what the person asked to bring along: clipboard, drives, smart cards
    /// (YubiKey as PIV card) and USB devices. Key names are mstsc's own.
    pub fn rdp_file(&self, fullscreen: bool, width: i32, height: i32) -> String {
        let port = if self.rdp_port == 0 { 3389 } else { self.rdp_port };
        let addr = self.address.trim();
        let full = if port == 3389 { addr.to_string() } else { format!("{addr}:{port}") };
        let share = self.rdp_shares();
        let all = |on: bool| if on { "*" } else { "" };
        // One field, one line: a line break in it would add a setting of its own.
        let line = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>();
        let full = line(&full);
        let mut lines = vec![
            format!("full address:s:{full}"),
            format!("screen mode id:i:{}", if fullscreen { 2 } else { 1 }),
            "use multimon:i:0".into(),
            "dynamic resolution:i:1".into(),
            "smart sizing:i:1".into(),
            format!("redirectclipboard:i:{}", share.clipboard as u8),
            format!("redirectsmartcards:i:{}", share.smartcards as u8),
            format!("drivestoredirect:s:{}", all(share.drives)),
            format!("devicestoredirect:s:{}", all(share.devices)),
            format!("usbdevicestoredirect:s:{}", all(share.usb)),
            "redirectprinters:i:0".into(),
            "audiomode:i:0".into(),
            "authentication level:i:2".into(),
            "prompt for credentials:i:0".into(),
            "autoreconnection enabled:i:1".into(),
        ];
        if !fullscreen {
            lines.push(format!("desktopwidth:i:{width}"));
            lines.push(format!("desktopheight:i:{height}"));
        }
        let user = self.windows_login();
        if !user.is_empty() {
            lines.push(format!("username:s:{}", line(user)));
        }
        lines.join("\r\n") + "\r\n"
    }

    /// The port a kind of connection reaches on the host's own address. None: that
    /// kind doesn't go there on a port of its own (RustDesk and TeamViewer go through
    /// their services, a web page has its own address).
    pub fn port_for(&self, kind: Protocol) -> Option<u16> {
        let or = |p: u16, d: u16| if p == 0 { d } else { p };
        match kind {
            Protocol::Ssh => Some(or(self.port, 22)),
            Protocol::Rdp => Some(or(self.rdp_port, 3389)),
            Protocol::Vnc => Some(or(self.vnc_port, 5900)),
            Protocol::PowerShell => Some(5985),
            Protocol::Smb => Some(445),
            Protocol::RustDesk | Protocol::TeamViewer | Protocol::Web => None,
        }
    }

    /// The port the reachability dot knocks on: SSH's, else RDP's (3389), else WinRM's
    /// (5985). A RustDesk-only host goes through RustDesk's relay, so it gets no dot.
    pub fn reach_port(&self) -> Option<u16> {
        if self.ssh {
            Some(if self.port == 0 { 22 } else { self.port })
        } else if self.rdp {
            Some(if self.rdp_port == 0 { 3389 } else { self.rdp_port })
        } else if self.powershell {
            Some(5985)
        } else if self.vnc {
            Some(if self.vnc_port == 0 { 5900 } else { self.vnc_port })
        } else if let Some(w) = self.web.first() {
            // The page's own port, when it is on this host's address.
            let origin = w.origin();
            let (scheme, rest) = origin.split_once("://")?;
            let (host, port) = match rest.rsplit_once(':') {
                Some((h, p)) => (h, p.parse().ok()?),
                None => (rest, if scheme == "http" { 80 } else { 443 }),
            };
            host.eq_ignore_ascii_case(self.address.trim()).then_some(port)
        } else {
            None
        }
    }

    /// The RustDesk ID to dial, without the spaces RustDesk shows it with; the address
    /// when no ID is set (RustDesk's direct IP access).
    pub fn rustdesk_target(&self) -> String {
        let id: String = self.rustdesk_id.chars().filter(|c| !c.is_whitespace()).collect();
        if id.is_empty() { self.address.trim().to_string() } else { id }
    }

    /// Arguments for RustDesk: `--connect <ID>`, as RustDesk's own desktop shortcuts
    /// use it; `--file-transfer <ID>` for its file window. A stored password is not among
    /// them, for the same reason as with TeamViewer: it goes through the clipboard.
    pub fn rustdesk_args(&self, file_transfer: bool) -> Vec<String> {
        let mode = if file_transfer { "--file-transfer" } else { "--connect" };
        vec![mode.to_string(), self.rustdesk_target()]
    }

    pub fn windows_login(&self) -> &str {
        let w = self.windows_user.trim();
        if w.is_empty() { self.username.trim() } else { w }
    }

    /// Arguments for powershell.exe: a remote session on this host (WinRM, port 5985),
    /// asking for the password in the console; the window stays open afterwards.
    pub fn powershell_args(&self) -> Vec<String> {
        let target = sh_ps(self.address.trim());
        let cred = match self.windows_login() {
            "" => String::new(),
            // A stored password comes in through the environment (POWERSHELL_SECRET_ENV),
            // never on the command line, and is removed from it right away.
            u if !self.windows_password.is_empty() => format!(
                " -Credential (New-Object System.Management.Automation.PSCredential({}, (ConvertTo-SecureString $env:{POWERSHELL_SECRET_ENV} -AsPlainText -Force)))",
                sh_ps(u)
            ),
            u => format!(" -Credential {}", sh_ps(u)),
        };
        vec![
            "-NoLogo".into(),
            "-NoExit".into(),
            "-Command".into(),
            format!("Enter-PSSession -ComputerName {target}{cred}; Remove-Item Env:{POWERSHELL_SECRET_ENV} -ErrorAction SilentlyContinue"),
        ]
    }

    /// Arguments for mstsc.exe (Remote Desktop) to this host.
    pub fn rdp_args(&self) -> Vec<String> {
        let port = if self.rdp_port == 0 { 3389 } else { self.rdp_port };
        let addr = self.address.trim();
        let v = if port == 3389 { addr.to_string() } else { format!("{addr}:{port}") };
        vec![format!("/v:{v}")]
    }
}

/// RustDesk's ID rule (RustDesk 1.5.3: `is_valid_custom_id` in libs/hbb_common/src/lib.rs,
/// text `id_change_tip`): letters a-z/A-Z, digits, '-' and '_', starting with a
/// letter, 6 to 16 characters; IDs the server hands out (only digits) count as well.
pub fn valid_rustdesk_id(id: &str) -> bool {
    let id: String = id.chars().filter(|c| !c.is_whitespace()).collect();
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let n = id.chars().count();
    (6..=16).contains(&n)
        && id.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// What a click on "TeamViewer" leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamViewerWay {
    /// The installed TeamViewer, with the partner ID.
    App,
    /// The session link, handed to the system: the browser passes it to the installed TeamViewer.
    LinkToApp,
    /// The session link in a tab of this app (TeamViewer's web pages): nothing is installed.
    LinkInTab,
    /// TeamViewer Web in a tab, the partner ID on the clipboard.
    Web,
    /// Neither a partner ID nor a session link.
    Nothing,
}

impl TeamViewerWay {
    /// The way in plain words, for the connection check.
    pub fn describe(self) -> &'static str {
        match self {
            TeamViewerWay::App => t!("TeamViewer ist installiert: Verbindung mit der Partner-ID, die Sitzung erscheint im Tab", "TeamViewer is installed: connects with the partner ID, the session appears in the tab"),
            TeamViewerWay::LinkToApp => t!("TeamViewer ist installiert: Der Sitzungslink geht an den Browser, der ihn an TeamViewer übergibt", "TeamViewer is installed: the session link goes to the browser, which hands it to TeamViewer"),
            TeamViewerWay::LinkInTab => t!("TeamViewer ist nicht installiert: Der Sitzungslink öffnet sich in einem Tab (TeamViewer Web, Anmeldung mit dem TeamViewer-Konto)", "TeamViewer is not installed: the session link opens in a tab (TeamViewer Web, sign in with your TeamViewer account)"),
            TeamViewerWay::Web => t!("TeamViewer ist nicht installiert: TeamViewer Web öffnet sich in einem Tab, die Partner-ID liegt in der Zwischenablage", "TeamViewer is not installed: TeamViewer Web opens in a tab, the partner ID is on the clipboard"),
            TeamViewerWay::Nothing => t!("Weder Partner-ID noch gültiger Sitzungslink hinterlegt – eine Verbindung käme nicht zustande", "Neither a partner ID nor a valid session link is set – a connection would not be possible"),
        }
    }
}

/// A TeamViewer session link as it may be opened: an https address on teamviewer.com
/// or one of its subdomains (get., start., web., login. …), without user name, port
/// or blanks. Nothing else is opened: the field travels with the sync, and the link is
/// handed to the browser.
pub fn teamviewer_link(input: &str) -> Option<String> {
    let s = input.trim();
    // No backslash anywhere: programs disagree on whether it ends the host.
    if s.len() > 2000 || s.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let rest = s.get(..8).filter(|p| p.eq_ignore_ascii_case("https://")).and_then(|_| s.get(8..))?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let plain = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    (plain && (host == "teamviewer.com" || host.ends_with(".teamviewer.com"))).then(|| s.to_string())
}

/// How a TeamViewer partner ID is read: text in the last
/// parentheses is used ("Büro-PC (123 456 789)"), all whitespace incl. U+00A0 removed,
/// the rest must be a whole number of at least 1.
pub fn parse_partner_id(input: &str) -> Option<i64> {
    let mut s: &str = input;
    if let Some(close) = s.rfind(')') {
        if let Some(open) = s[..close].rfind('(') {
            let inner = &s[open + 1..close];
            if !inner.is_empty() {
                s = inner;
            }
        }
    }
    let cleaned: String = s.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}').collect();
    match cleaned.parse::<i64>() {
        Ok(v) if v >= 1 => Some(v),
        _ => None,
    }
}

/// The environment variable a stored Windows password reaches PowerShell through.
pub const POWERSHELL_SECRET_ENV: &str = "RC_SECRET";

/// A value in single quotes for PowerShell.
fn sh_ps(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn is_untouched(s: &crate::safety::Safety) -> bool {
    *s == crate::safety::Safety::default()
}

fn is_false(b: &bool) -> bool {
    !*b
}

// ── Lists: search, sort, quick connect ────────────────────────────────────────

/// The four entries of the sort menu: (key, label, by name, reversed).
pub const SORT_ITEMS: [(&str, &str, bool, bool); 4] = [
    ("name-asc", "A–z", true, false),
    ("name-desc", "Z–a", true, true),
    ("date-desc", "Neueste zuerst", false, true),
    ("date-asc", "Älteste zuerst", false, false),
];

/// Default order: newest first.
pub const DEFAULT_SORT: &str = "date-desc";

/// (by name, reversed) for a saved sort key; unknown or empty keys give the default.
pub fn sort_mode(key: &str) -> (bool, bool) {
    let key = if key.is_empty() { DEFAULT_SORT } else { key };
    SORT_ITEMS
        .iter()
        .find(|s| s.0 == key)
        .map(|s| (s.2, s.3))
        .unwrap_or((false, true))
}

/// The name of a duplicate: strip a
/// trailing " Kopie" / " Kopie N" to get
/// the base; if no existing name is "<base> Kopie[ N]" the copy is "<base> Kopie", else the
/// last of those names (plain text order) plus one: " Kopie 2", " Kopie 3" …
pub fn copy_name(name: &str, existing: &[&str]) -> String {
    const WORD: &str = " Kopie";
    // (base, number) when `n` matches /(.+) Kopie( (\d+))?\s*$/.
    let split = |n: &str| -> Option<(String, Option<u32>)> {
        let t = n.trim_end();
        if let Some(i) = t.rfind(WORD) {
            let (base, rest) = (&t[..i], &t[i + WORD.len()..]);
            if base.is_empty() {
                return None;
            }
            if rest.is_empty() {
                return Some((base.to_string(), None));
            }
            if let Some(num) = rest.strip_prefix(' ').filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) {
                return Some((base.to_string(), num.parse().ok()));
            }
        }
        None
    };
    let base = split(name).map(|(b, _)| b).unwrap_or_else(|| name.trim_end().to_string());
    let mut same: Vec<&str> = existing.iter().copied().filter(|e| split(e).is_some_and(|(b, _)| b == base)).collect();
    same.sort();
    match same.last() {
        None => format!("{base}{WORD}"),
        Some(last) => {
            let next = split(last).and_then(|(_, n)| n).map(|n| n + 1).unwrap_or(2);
            format!("{base}{WORD} {next}")
        }
    }
}

/// Natural order, ignoring case:
/// runs of digits compare by value, so "Server2" comes before "Server10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    x.next();
                }
                let mut nb = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(d);
                    y.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then(ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Host search: label, address, tags and port, ignoring case.
pub fn host_matches(h: &Host, search: &str) -> bool {
    let q = search.to_lowercase();
    if q.is_empty() {
        return true;
    }
    // The port only counts when one was set; 22 means "not set".
    let port = if h.port != 0 && h.port != 22 { h.port.to_string() } else { String::new() };
    [
        h.label.as_str(),
        h.address.as_str(),
        h.tags.as_str(),
        port.as_str(),
        h.group.as_str(),
        h.username.as_str(),
        h.notes.as_str(),
        h.rustdesk_id.as_str(),
        h.teamviewer_id.as_str(),
    ]
    .iter()
    .any(|f| !f.is_empty() && f.to_lowercase().contains(&q))
        || h.web.iter().any(|w| w.label.to_lowercase().contains(&q) || w.url.to_lowercase().contains(&q))
}

/// Sorts hosts by name (`label || address`, natural order) or by the
/// last interaction (newest connection; ties by id, which grows with creation time),
/// then reversed when the sort item says so.
pub fn sort_hosts(hosts: &mut [Host], key: &str) {
    let (by_name, reverse) = sort_mode(key);
    if by_name {
        hosts.sort_by(|a, b| natural_cmp(a.display_name(), b.display_name()));
    } else {
        hosts.sort_by_key(|h| (h.last_connected, h.id));
    }
    if reverse {
        hosts.reverse();
    }
}

/// What quick connect reads from the search line: an optional leading `ssh`, then `[user@]address`
/// and `-p <port>` (only a whole number counts).
#[derive(Debug, Default, PartialEq)]
pub struct QuickTarget {
    pub is_ssh: bool,
    pub username: Option<String>,
    pub address: String,
    pub port: Option<u16>,
}

pub fn parse_quick(text: &str) -> QuickTarget {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut positional = Vec::new();
    let mut port = None;
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if w == "-p" {
            port = words.get(i + 1).and_then(|p| p.parse::<u16>().ok());
            i += 2;
            continue;
        }
        if let Some(p) = w.strip_prefix("-p").filter(|p| !p.is_empty()) {
            port = p.parse::<u16>().ok();
        } else if !w.starts_with('-') {
            positional.push(w);
        }
        i += 1;
    }
    let is_ssh = positional.first() == Some(&"ssh");
    let target = positional.get(if is_ssh { 1 } else { 0 }).copied().unwrap_or("");
    let parts: Vec<&str> = target.split('@').collect();
    let (username, address) = if parts.len() > 1 {
        (Some(parts[0].to_string()), parts[1].to_string())
    } else {
        (None, parts[0].to_string())
    };
    QuickTarget { is_ssh, username, address, port }
}

impl QuickTarget {
    /// Arguments for ssh (keep-alive first, like saved hosts).
    pub fn ssh_args(&self) -> Vec<String> {
        let mut a = keepalive_args();
        if let Some(p) = self.port {
            a.push("-p".into());
            a.push(p.to_string());
        }
        if let Some(u) = self.username.as_ref().filter(|u| !u.is_empty()) {
            a.push("-l".into());
            a.push(u.clone());
        }
        a.push("--".into());
        a.push(self.address.clone());
        a
    }

    pub fn title(&self) -> String {
        match &self.username {
            Some(u) if !u.is_empty() => format!("{u}@{}", self.address),
            _ => self.address.clone(),
        }
    }
}

impl Host {
    pub fn display_name(&self) -> &str {
        if self.label.trim().is_empty() { &self.address } else { &self.label }
    }

    pub fn subtitle(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ssh {
            parts.push("ssh".into());
        }
        if self.powershell {
            parts.push("powershell".into());
        }
        if self.rdp {
            parts.push("rdp".into());
        }
        if self.rustdesk {
            parts.push("rustdesk".into());
        }
        if self.teamviewer {
            parts.push("teamviewer".into());
        }
        if self.vnc {
            parts.push("vnc".into());
        }
        if !self.web.is_empty() {
            parts.push("web".into());
        }
        if parts.is_empty() {
            parts.push("ssh".into());
        }
        let user = if self.ssh { self.username.trim() } else { self.windows_login() };
        if !user.is_empty() {
            parts.push(user.to_string());
        }
        parts.join(", ")
    }

    pub fn target(&self) -> String {
        if self.username.is_empty() {
            self.address.clone()
        } else {
            format!("{}@{}", self.username, self.address)
        }
    }

    pub fn tag_list(&self) -> Vec<String> {
        self.tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// Arguments for the ssh program, without the program itself.
    pub fn ssh_args(&self) -> Vec<String> {
        let mut a = keepalive_args();
        if self.port != 0 && self.port != 22 {
            a.push("-p".into());
            a.push(self.port.to_string());
        }
        // "-" comes from the iOS app and means "ask for the password".
        if !self.identity_file.trim().is_empty() && self.identity_file.trim() != "-" {
            // Only the chosen key (tried first) – no agent keys that may be bound to
            // another machine (from="…") and use up the server's MaxAuthTries.
            a.push("-o".into());
            a.push("IdentitiesOnly=yes".into());
            a.push("-i".into());
            a.push(key_path(self.identity_file.trim()));
        }
        if self.agent_forwarding {
            a.push("-A".into());
        }
        if !self.jump_host.trim().is_empty() {
            a.push("-J".into());
            a.push(self.jump_host.trim().to_string());
        }
        if !self.username.trim().is_empty() {
            a.push("-l".into());
            a.push(self.username.trim().to_string());
        }
        self.ssh_end(a, Some(self.startup_command.trim()).filter(|c| !c.is_empty()))
    }

    /// The end of ssh's arguments: the machine and what runs there. "--" says that no more
    /// options follow, whatever the address looks like.
    fn ssh_end(&self, mut a: Vec<String>, command: Option<&str>) -> Vec<String> {
        if command.is_some() {
            a.push("-t".into());
        }
        a.push("--".into());
        a.push(self.address.trim().to_string());
        a.extend(command.map(str::to_string));
        a
    }

    /// Like `ssh_args`, but runs `command` right after logging in and then keeps an
    /// interactive shell open – the session stays until it is closed by hand.
    pub fn ssh_args_running(&self, command: &str) -> Vec<String> {
        let mut h = self.clone();
        h.startup_command = run_then_stay(command);
        h.ssh_args()
    }
}

/// The remote command for a snippet run: shows the command, runs it and leaves a
/// login shell open afterwards.
/// Whether `{{…}}` holds a placeholder name and not a Go template as in
/// `docker ps --format "{{.Names}}"` or `{{if .State.Health}}…{{end}}`: a name begins
/// with a letter and has only letters, digits, spaces, `_` and `-`, and is no template
/// keyword.
pub fn is_placeholder_name(name: &str) -> bool {
    const TEMPLATE_WORDS: [&str; 8] = ["if", "else", "end", "range", "with", "define", "template", "block"];
    name.chars().next().is_some_and(|c| c.is_alphabetic())
        && name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '_' || c == '-')
        && !TEMPLATE_WORDS.contains(&name.split_whitespace().next().unwrap_or(""))
}

/// The `{{Name}}` placeholders of a snippet, each once, in order of appearance.
pub fn placeholders(command: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = command;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        let name = after[..j].trim();
        if is_placeholder_name(name) && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
        rest = &after[j + 2..];
    }
    out
}

/// Puts the answers in for the placeholders (`{{Name}}` and `{{ Name }}` alike).
pub fn fill_placeholders(command: &str, values: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = command;
    while let Some(i) = rest.find("{{") {
        let after = &rest[i + 2..];
        let Some(j) = after.find("}}") else { break };
        let name = after[..j].trim();
        out.push_str(&rest[..i]);
        match values.iter().find(|(n, _)| n == name) {
            Some((_, v)) => out.push_str(v),
            None => out.push_str(&rest[i..i + 2 + j + 2]),
        }
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    out
}

/// The key part (base64) of a public key line such as "ssh-ed25519 AAAA… comment".
pub fn key_blob(public: &str) -> Option<&str> {
    let mut words = public.split_whitespace();
    while let Some(w) = words.next() {
        if w.starts_with("ssh-") || w.starts_with("ecdsa-") || w.starts_with("sk-") {
            return words.next().filter(|b| b.len() > 20);
        }
    }
    None
}

/// A shell script that puts a public key into ~/.ssh/authorized_keys only if that key
/// isn't there yet, and removes lines that carry the same key twice (the first stays).
/// The file is rewritten in place, so a link (Proxmox: /etc/pve/priv/authorized_keys)
/// stays a link. A copy of the old file is kept as authorized_keys.vorher.
pub fn key_install_script(public: &str) -> Option<String> {
    let blob = key_blob(public)?;
    let line = public.trim().replace('\'', "");
    Some(format!(
        // A missing ~/.ssh is made with 700, a missing authorized_keys with 600.
        r#"umask 077; f=~/.ssh/authorized_keys
if test ! -e ~/.ssh; then mkdir -p ~/.ssh; chmod 700 ~/.ssh; fi
if test ! -e "$f"; then touch "$f"; chmod 600 "$f"; fi
cp "$f" "$f.vorher"
grep -qF '{blob}' "$f" || printf '%s\n' '{line}' >> "$f"
awk '{{k=$0; for(i=1;i<NF;i++) if($i ~ /^(ssh-|ecdsa-|sk-)/){{k=$(i+1); break}}}} !seen[k]++' "$f" > "$f.neu" && cat "$f.neu" > "$f"; rm -f "$f.neu"
chmod 600 "$f"
echo "Schlüssel eingetragen. $(grep -c . "$f") Einträge, doppelte entfernt (vorher: $(grep -c . "$f.vorher"))."
"#
    ))
}

/// Wraps a script so it survives the trip through ssh's command line unchanged.
pub fn as_remote_script(script: &str) -> String {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(script.as_bytes());
    format!("echo {b64} | base64 -d | sh")
}

pub fn run_then_stay(command: &str) -> String {
    let command = command.trim();
    let first = command.lines().next().unwrap_or("");
    let shown = if command.lines().count() > 1 { format!("{first} …") } else { first.to_string() };
    let done = t!("fertig (Code %s) – die Sitzung bleibt offen", "done (code %s) – the session stays open");
    format!(
        "printf '\\033[36m$ %s\\033[0m\\n' {}; {}\nprintf '\\n\\033[90m── {done} ──\\033[0m\\n' \"$?\"; exec \"${{SHELL:-/bin/sh}}\" -l",
        sh_quote(&shown),
        command
    )
}

/// The remote command for the batch list: shows the command, runs it, says how it ended
/// and waits. A line end sent to it then opens a login shell – that is how a tab goes on
/// with it. (Not at once: whatever the login shell prints would mix with the answer.)
///
/// All of it is one word in single quotes without a quote or a line break inside, so any
/// shell passes it to `sh` unread, and where there is no `sh` (Windows) nothing of it runs.
/// The command itself runs as sshd would run it. The terminal counts as a dumb one: no
/// pager that waits for a key, no dialogs drawn in colour, questions as plain lines.
pub fn run_then_wait(command: &str) -> String {
    let coded = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("\\0{b:03o}") }).collect::<String>();
    let (before, after) = FINISHED[usize::from(crate::i18n::en())];
    let (shown, command, before, after) = (coded(&shown_command(command)), coded(command.trim()), coded(before), coded(after));
    let sh = [
        format!(r#"trap : INT QUIT; printf "\033[36m%b\033[0m\n" "{shown}""#),
        format!(r#"TERM=dumb PAGER=cat SYSTEMD_PAGER=cat GIT_PAGER=cat "${{SHELL:-/bin/sh}}" -c "$(printf %b "{command}")""#),
        format!(r#"printf "\n\033[90m%b%s%b\033[0m\n" "{before}" "$?" "{after}""#),
        r#"stty -echo 2>/dev/null; read -r rc_next; stty echo 2>/dev/null; exec "${SHELL:-/bin/sh}" -l"#.to_string(),
    ];
    format!("exec sh -c '{}'", sh.join("; "))
}

/// The first line `run_then_wait` prints.
pub fn shown_command(command: &str) -> String {
    let mut lines = command.trim().lines();
    let first = lines.next().unwrap_or("").replace('\t', " ");
    format!("$ {}{}", first.trim_end(), if lines.next().is_some() { " …" } else { "" })
}

/// Before and after the exit code in the line that says the command is through.
const FINISHED: [(&str, &str); 2] = [("── fertig (Code ", ") ──"), ("── done (code ", ") ──")];

/// The exit code, if this is that line.
pub fn finished_code(line: &str) -> Option<i32> {
    FINISHED.iter().find_map(|(a, b)| line.trim().strip_prefix(a)?.strip_suffix(b)?.parse().ok())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Snippet {
    pub id: u64,
    pub name: String,
    pub command: String,
    /// Category; empty means "Meine Snippets".
    pub group: String,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ForwardKind {
    #[default]
    Local,
    Remote,
    Dynamic,
}

impl ForwardKind {
    pub fn name(self) -> &'static str {
        match self {
            ForwardKind::Local => t!("Lokal", "Local"),
            ForwardKind::Remote => t!("Entfernt", "Remote"),
            ForwardKind::Dynamic => "Dynamisch (SOCKS)",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Forward {
    pub id: u64,
    pub label: String,
    pub host_id: u64,
    pub kind: ForwardKind,
    pub bind_port: u16,
    pub dest_host: String,
    pub dest_port: u16,
}

impl Forward {
    pub fn spec(&self) -> (String, String) {
        match self.kind {
            ForwardKind::Local => (
                "-L".into(),
                format!("{}:{}:{}", self.bind_port, self.dest_host, self.dest_port),
            ),
            ForwardKind::Remote => (
                "-R".into(),
                format!("{}:{}:{}", self.bind_port, self.dest_host, self.dest_port),
            ),
            ForwardKind::Dynamic => ("-D".into(), self.bind_port.to_string()),
        }
    }

    pub fn describe(&self) -> String {
        match self.kind {
            ForwardKind::Local => format!(
                "localhost:{}  →  {}:{}",
                self.bind_port, self.dest_host, self.dest_port
            ),
            ForwardKind::Remote => tf!(
                "entfernt :{}  →  {}:{}", "remote :{}  →  {}:{}",
                self.bind_port, self.dest_host, self.dest_port
            ),
            ForwardKind::Dynamic => tf!("SOCKS-Proxy auf localhost:{}", "SOCKS proxy on localhost:{}", self.bind_port),
        }
    }
}

/// One side of a workspace: a kind of connection to a host.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pane {
    pub host_id: u64,
    /// `Protocol::key`.
    pub kind: String,
    /// For a web page: which of the host's pages, by the page's number (schema 9).
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub web_id: u64,
    /// The page's address and label as they were when it was last found. Older apps
    /// (before schema 9) know the page only by these; here they say what is missing
    /// when the page is gone, and find a page that was numbered anew (see `web_page`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub web_label: String,
}

/// What a workspace's web side points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebPage {
    /// The host's page number `i` in its list.
    Found(usize),
    /// The page was deleted (or the host has none).
    Gone,
    /// An older entry without a number, and more than one page fits it.
    Unclear,
}

impl Pane {
    /// Which of the host's web pages this side means.
    ///
    /// With a number: that page, wherever it stands now and whatever it is called.
    /// Is there no page of that number, only a page with the very same address and
    /// label counts (the same page numbered anew, as after two devices' first sync);
    /// another page that merely has the same name does not.
    ///
    /// Without a number (saved before schema 9): by the address, else by the label –
    /// but only if exactly one page fits. Until 2.2.10 the first one that fitted was
    /// taken, which could quietly be another page.
    pub fn web_page(&self, h: &Host) -> WebPage {
        let one = |fits: &dyn Fn(&WebLogin) -> bool| -> Result<usize, usize> {
            let mut hits = h.web.iter().enumerate().filter(|(_, w)| fits(w)).map(|(i, _)| i);
            match (hits.next(), hits.next()) {
                (Some(i), None) => Ok(i),
                (None, _) => Err(0),
                (Some(_), Some(_)) => Err(2),
            }
        };
        let twin = |w: &WebLogin| w.url == self.web_url && w.label == self.web_label;
        if self.web_id != 0 {
            if let Some(i) = h.web.iter().position(|w| w.id == self.web_id) {
                return WebPage::Found(i);
            }
            return match one(&twin) {
                Ok(i) => WebPage::Found(i),
                Err(_) => WebPage::Gone,
            };
        }
        if self.web_url.is_empty() && self.web_label.is_empty() {
            return if h.web.is_empty() { WebPage::Gone } else { WebPage::Found(0) };
        }
        if !self.web_url.is_empty() {
            match one(&|w| w.url == self.web_url) {
                Ok(i) => return WebPage::Found(i),
                // Several pages at this address: the one that also has the label.
                Err(2) => {
                    return match one(&twin) {
                        Ok(i) => WebPage::Found(i),
                        Err(_) => WebPage::Unclear,
                    }
                }
                Err(_) => {}
            }
        }
        if self.web_label.is_empty() {
            return WebPage::Gone;
        }
        match one(&|w| w.label == self.web_label) {
            Ok(i) => WebPage::Found(i),
            Err(0) => WebPage::Gone,
            Err(_) => WebPage::Unclear,
        }
    }

    /// What to call the page this side was saved with, when it can't be found.
    pub fn web_hint(&self) -> &str {
        if self.web_label.is_empty() { &self.web_url } else { &self.web_label }
    }

    /// The page's place in the host's list, if this side means exactly one.
    pub fn web_index(&self, h: &Host) -> Option<usize> {
        match self.web_page(h) {
            WebPage::Found(i) => Some(i),
            WebPage::Gone | WebPage::Unclear => None,
        }
    }

    /// Points this side at the host's web page number `i` (or at none, if it isn't a web page).
    pub fn point_at_web(&mut self, h: &Host, i: usize) {
        match h.web.get(i).filter(|_| self.kind == Protocol::Web.key()) {
            Some(w) => {
                self.web_id = w.id;
                self.web_url = w.url.clone();
                self.web_label = w.label.clone();
            }
            None => {
                self.web_id = 0;
                self.web_url.clear();
                self.web_label.clear();
            }
        }
    }
}

/// The number a web page gets when it has none: worked out from the host, the page's
/// address and label, and `n` for the second, third … page that is alike. Two devices
/// that number the same page each for themselves (both updated, then synced) arrive
/// at the same number that way, so the sync sees one change, not two. FNV-1a, cut to
/// 53 bits like every id (safe for every JSON reader); the iOS app computes the same.
pub fn web_page_id(host_id: u64, url: &str, label: &str, n: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{host_id}\n{url}\n{label}\n{n}").bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (h & ((1 << 53) - 1)).max(1)
}

/// Gives every web page a number that has none, and brings the workspaces' web sides
/// up to date: a side that means exactly one page carries that page's number, address
/// and label afterwards. A side whose page is gone or unclear stays as it is – the
/// workspace says so when opened, and "Arbeitsbereich bearbeiten" asks for the page.
/// Returns whether anything changed.
pub fn number_web_pages(hosts: &mut [Host], workspaces: &mut [Workspace]) -> bool {
    let mut changed = false;
    for h in hosts.iter_mut() {
        // A number used twice within one host stays with the first page.
        let mut taken = std::collections::HashSet::new();
        for w in h.web.iter_mut().filter(|w| w.id != 0) {
            if !taken.insert(w.id) {
                w.id = 0;
            }
        }
        let host_id = h.id;
        for w in h.web.iter_mut().filter(|w| w.id == 0) {
            let mut n = 0;
            let id = loop {
                let id = web_page_id(host_id, &w.url, &w.label, n);
                if taken.insert(id) {
                    break id;
                }
                n += 1;
            };
            w.id = id;
            changed = true;
        }
    }
    for ws in workspaces.iter_mut() {
        for pane in [&mut ws.left, &mut ws.right] {
            if pane.kind != Protocol::Web.key() {
                continue;
            }
            let Some(h) = hosts.iter().find(|h| h.id == pane.host_id) else { continue };
            if let WebPage::Found(i) = pane.web_page(h) {
                let before = pane.clone();
                pane.point_at_web(h, i);
                changed |= *pane != before;
            }
        }
    }
    changed
}

/// Two connections side by side under one name ("Server 1 · Proxmox"). New in schema 6.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    pub left: Pane,
    pub right: Pane,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistoryEntry {
    pub time: u64,
    pub host_label: String,
    pub target: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    pub next_id: u64,
    pub hosts: Vec<Host>,
    pub snippets: Vec<Snippet>,
    pub forwards: Vec<Forward>,
    pub history: Vec<HistoryEntry>,
    /// "Verlauf leeren" as an event (schema 5): everything up to this moment (Unix
    /// seconds) is gone – on every device, also when another one still carries it.
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub history_cleared: u64,
    /// Saved pairs of connections (schema 6), synced like hosts.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<Workspace>,
    /// The certificates of web pages that bring their own, as this device first saw
    /// them: the page's origin ("https://pve:8006") → SHA-256 of the certificate. Kept
    /// per device like SSH's known hosts and not synced: each device sees for itself.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub web_certs: std::collections::BTreeMap<String, String>,
    /// Marks on SSH keys that every device follows (schema 8): retired keys and keys
    /// that belong to one device. Synced, and never taken back by a device that
    /// doesn't carry them; see `keymarks`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub key_marks: Vec<crate::keymarks::KeyMark>,
    /// The keys this device gives to the others, by fingerprint (per device, not
    /// synced). None: an earlier version shared every key in .ssh; at the first sync
    /// that is written down as it was, and from then on only what is listed is shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_keys: Option<Vec<String>>,
    pub terminal_font_size: f32,
    /// Scrollback: rows kept per tab, 0 = the maximum.
    /// None (older data) = the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scrollback_rows: Option<u32>,
    /// The hosts last ticked for a snippet, keyed by its command
    /// (so it works for the built-in library too).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub snippet_targets: std::collections::BTreeMap<String, Vec<u64>>,
    /// The host and snippet list order picked in the sort menu;
    /// empty = the default, newest first.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub list_sort: String,
    /// Colour scheme:
    /// empty = automatic, following the system,
    /// "hell" = light like the original, "dunkel" = the earlier dark SSH Commander colours.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ui_scheme: String,
    /// Size of the whole interface; 0 means 100 %.
    pub ui_zoom: f32,
    /// The RustDesk server settings for the built-in client (ID server, relay and the
    /// server's public key), synced so other devices need no RustDesk installed.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rustdesk_server: std::collections::BTreeMap<String, String>,
    /// Program for local terminals; empty means Windows PowerShell.
    pub local_shell: String,
    /// Seconds between keep-alive signals to servers; 0 means off. Only counts once
    /// chosen (`keepalive_chosen`); until then the default applies, see
    /// `Vault::keepalive`.
    pub keepalive_secs: u32,
    /// The person picked a keep-alive value in the settings.
    #[serde(skip_serializing_if = "is_false")]
    pub keepalive_chosen: bool,
    /// Don't record connections in the history.
    pub history_off: bool,
    /// Turns off "Markieren kopiert, Rechtsklick fügt ein" in the terminal.
    #[serde(skip_serializing_if = "is_false")]
    pub no_copy_on_select: bool,
    /// The permissions of the SSH keys were put right once (Mac and Linux, per device).
    #[serde(skip_serializing_if = "is_false")]
    pub ssh_rights_closed: bool,
    /// Don't pick up new entries of .ssh/config automatically (per device).
    pub no_auto_import: bool,
    /// Aliases from .ssh/config already taken over on this device; one the
    /// person deleted is not brought back automatically.
    pub imported_aliases: Vec<String>,
    /// "Sicherheit und Freigaben" (per device, not synced).
    #[serde(skip_serializing_if = "is_untouched")]
    pub safety: crate::safety::Safety,
    /// 2 = written by version 2, which knows the hosts' web pages, notes and favourites;
    /// 3 = also Wake-on-LAN and file shares.
    /// Older apps drop the field, which is how version 2 notices and keeps those fields.
    #[serde(skip_serializing_if = "is_zero_u32")]
    pub schema: u32,
    /// Host list as "liste" (default) or "kacheln".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host_layout: String,
    /// The detail panel beside the host list is hidden.
    #[serde(skip_serializing_if = "is_false")]
    pub details_hidden: bool,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

pub(crate) fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// The schema number version 2 writes.
pub const SCHEMA: u32 = 11;

/// Where this version keeps its data. On the first start the data of the earlier
/// version (SSH Commander / Remotes! Commander 1) is copied over; the old folder stays.
pub fn data_dir() -> Option<PathBuf> {
    // `RC_DATA_DIR` names another folder (tests, a second profile); nothing is copied there.
    if let Some(d) = std::env::var_os("RC_DATA_DIR") {
        let d = PathBuf::from(d);
        let _ = std::fs::create_dir_all(&d);
        return Some(d);
    }
    let base = dirs::config_dir()?;
    let dir = base.join("Remotes Commander");
    if !dir.exists() {
        let old = base.join("SSH Commander");
        let _ = std::fs::create_dir_all(&dir);
        if old.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&old) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_file() {
                        let _ = std::fs::copy(&p, dir.join(e.file_name()));
                    }
                }
            }
        }
    }
    Some(dir)
}

impl Vault {
    /// A new id. Time-based with a random part, so two synced devices practically
    /// never hand out the same one (stays below 2^53, safe for every JSON reader).
    pub fn new_id(&mut self) -> u64 {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let mut r = [0u8; 2];
        let _ = getrandom::fill(&mut r);
        let candidate = ms * 1000 + (u16::from_le_bytes(r) % 1000) as u64;
        self.next_id = (self.next_id + 1).max(candidate);
        self.next_id
    }

    pub fn host(&self, id: u64) -> Option<&Host> {
        self.hosts.iter().find(|h| h.id == id)
    }

    pub fn groups(&self) -> Vec<String> {
        let mut g: Vec<String> = self
            .hosts
            .iter()
            .map(|h| h.group.trim().to_string())
            .filter(|g| !g.is_empty())
            .collect();
        g.sort_by_key(|s| s.to_lowercase());
        g.dedup();
        g
    }

    pub fn log(&mut self, host_label: &str, target: &str, kind: &str) {
        if self.history_off {
            return;
        }
        self.history.insert(
            0,
            HistoryEntry {
                // Never at or before the moment the history was last cleared.
                time: now().max(self.history_cleared + 1),
                host_label: host_label.to_string(),
                target: target.to_string(),
                kind: kind.to_string(),
            },
        );
        self.history.truncate(200);
    }

    /// "Verlauf leeren": empties the history and notes when, so the sync carries the
    /// clearing to the other devices instead of bringing their copies back.
    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_cleared = now().max(self.history_cleared);
    }

    pub fn path() -> Option<PathBuf> {
        data_dir().map(|d| d.join("vault.json"))
    }

    pub fn load() -> Option<Vault> {
        // Encrypted with the Windows data protection (or an older plain file).
        let text = crate::protect::read(&Self::path()?)?;
        serde_json::from_str(&text).ok()
    }

    /// See `number_web_pages`.
    pub fn number_web_pages(&mut self) -> bool {
        number_web_pages(&mut self.hosts, &mut self.workspaces)
    }

    /// False: not written, the last good state is still on disk.
    pub fn save(&self) -> bool {
        let Some(path) = Self::path() else { return false };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        serde_json::to_string_pretty(self).is_ok_and(|text| crate::protect::write(&path, &text).is_ok())
    }

    /// Adds the hosts from ~/.ssh/config that are not in the vault yet. Returns how many.
    /// Takes the hosts of this computer's .ssh/config over (button: all that are missing).
    pub fn import_ssh_config(&mut self) -> usize {
        self.import_from_ssh_config(false)
    }

    /// `automatic`: only aliases never taken over before (a deleted host stays deleted).
    pub fn import_from_ssh_config(&mut self, automatic: bool) -> usize {
        let Some(path) = ssh_dir().map(|d| d.join("config")) else { return 0 };
        let Ok(text) = std::fs::read_to_string(path) else { return 0 };
        self.import_from_text(&text, automatic)
    }

    /// Hosts from this device's .ssh/config: one per block, named after its first alias.
    /// The alias is what ssh connects to, so the real hostname is only kept as a tag.
    pub fn import_from_text(&mut self, text: &str, automatic: bool) -> usize {
        let mut added = 0;
        for e in parse_ssh_entries(text) {
            let known = e.names.iter().any(|n| self.imported_aliases.iter().any(|a| a.eq_ignore_ascii_case(n)));
            for n in &e.names {
                if !self.imported_aliases.iter().any(|a| a.eq_ignore_ascii_case(n)) {
                    self.imported_aliases.push(n.to_lowercase());
                }
            }
            if (automatic && known) || self.has_host(&e) {
                continue;
            }
            let mut h = Host {
                label: e.names[0].clone(),
                address: e.names[0].clone(),
                port: e.port,
                username: e.user,
                tags: e.hostname,
                group: t!("SSH-Konfiguration", "SSH configuration").into(),
                ..Default::default()
            };
            h.id = self.new_id();
            h.color = (h.id as usize) % crate::theme::HOST_COLORS().len();
            self.hosts.push(h);
            added += 1;
        }
        added
    }

    /// Hosts from an ssh config file of another device or program (e.g. an export):
    /// the aliases mean nothing here, so the real address and key go into the host itself.
    #[cfg(test)]
    pub fn import_hosts_file(&mut self, text: &str) -> usize {
        let hosts = self.hosts_in_file(text);
        self.add_hosts(hosts)
    }

    /// The hosts in such a file that are not here yet (without a number so far).
    pub fn hosts_in_file(&self, text: &str) -> Vec<Host> {
        let mut found: Vec<Host> = Vec::new();
        for e in parse_ssh_entries(text) {
            if self.has_host(&e) {
                continue;
            }
            let address = if e.hostname.is_empty() { e.names[0].clone() } else { e.hostname.clone() };
            let h = Host {
                label: e.names[0].clone(),
                address,
                port: e.port,
                username: e.user,
                identity_file: e.identity,
                group: if e.group.trim().is_empty() { "Importiert".into() } else { e.group.trim().to_string() },
                startup_command: e.startup,
                ..Default::default()
            };
            if !found.iter().any(|f| f.address.eq_ignore_ascii_case(&h.address) && f.username == h.username) {
                found.push(h);
            }
        }
        found
    }

    pub fn add_hosts(&mut self, hosts: Vec<Host>) -> usize {
        let n = hosts.len();
        for mut h in hosts {
            h.id = self.new_id();
            h.color = (h.id as usize) % crate::theme::HOST_COLORS().len();
            self.hosts.push(h);
        }
        n
    }

    /// Whether a host for this entry is already there – under one of its aliases or,
    /// with the same user, under its real address.
    fn has_host(&self, e: &ConfigEntry) -> bool {
        self.hosts.iter().any(|h| {
            e.names.iter().any(|n| h.address.eq_ignore_ascii_case(n))
                || (!e.hostname.is_empty()
                    && (h.username.is_empty() || e.user.is_empty() || h.username == e.user)
                    && (h.address.eq_ignore_ascii_case(&e.hostname)
                        || h.tags.split(',').any(|t| t.trim().eq_ignore_ascii_case(&e.hostname))))
        })
    }

    pub fn demo() -> Vault {
        let mut v = Vault { terminal_font_size: 14.0, schema: SCHEMA, ..Default::default() };
        // Made up: without it the preview would show the server of the RustDesk installed here.
        for (k, x) in [("custom-rendezvous-server", "rustdesk.example.org"), ("key", "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=")] {
            v.rustdesk_server.insert(k.into(), x.into());
        }
        let web = |label: &str, url: &str, user: &str| WebLogin {
            id: 0,
            label: label.into(),
            url: url.into(),
            username: user.into(),
            password: "vorschau".into(),
            fill: true,
            submit: false,
            self_signed: true,
        };
        let add = |v: &mut Vault, h: Host| {
            let id = v.new_id();
            let color = v.hosts.len() % crate::theme::HOST_COLORS().len();
            v.hosts.push(Host { id, color, port: 22, ..h });
        };
        add(&mut v, Host {
            label: t!("Server 1 · Proxmox", "Host 1 · Proxmox").into(),
            address: "192.0.2.23".into(),
            username: "root".into(),
            group: t!("Rechenzentrum", "Data center").into(),
            tags: "proxmox, gpu".into(),
            kind: "vm".into(),
            favorite: true,
            notes: t!("Zwei Netzteile, USV an Steckdose 3.", "Two power supplies, UPS on outlet 3.").into(),
            web: vec![web("Proxmox VE", "https://192.0.2.23:8006", "root@pam")],
            last_connected: now().saturating_sub(540),
            ..Default::default()
        });
        add(&mut v, Host {
            label: t!("Sicherung · PBS", "Backup · PBS").into(),
            address: "192.0.2.67".into(),
            username: "root".into(),
            group: t!("Rechenzentrum", "Data center").into(),
            tags: "backup".into(),
            kind: "nas".into(),
            smb: true,
            smb_share: t!("Sicherung", "Backup").into(),
            mac: "bc:24:11:0a:0b:0c".into(),
            web: vec![web("Backup Server", "https://192.0.2.67:8007", "root@pam")],
            last_connected: now().saturating_sub(86_400 * 2),
            ..Default::default()
        });
        add(&mut v, Host {
            label: "Docker".into(),
            address: "192.0.2.14".into(),
            username: "root".into(),
            group: t!("Rechenzentrum", "Data center").into(),
            tags: "container".into(),
            kind: "linux".into(),
            favorite: true,
            web: vec![web("Portainer", "https://192.0.2.14:9443", "admin"), web("Grafana", "http://192.0.2.14:3000", "admin")],
            last_connected: now().saturating_sub(3_600 * 3),
            ..Default::default()
        });
        add(&mut v, Host {
            label: t!("Webserver", "Web server").into(),
            address: "203.0.113.10".into(),
            username: "deploy".into(),
            group: t!("Produktion", "Production").into(),
            tags: "web, nginx".into(),
            kind: "cloud".into(),
            last_connected: now().saturating_sub(86_400),
            ..Default::default()
        });
        add(&mut v, Host {
            label: t!("Datenbank", "Database").into(),
            address: "203.0.113.20".into(),
            username: "admin".into(),
            group: t!("Produktion", "Production").into(),
            tags: "postgres".into(),
            kind: "cloud".into(),
            ..Default::default()
        });
        add(&mut v, Host {
            label: t!("Büro-PC", "Office PC").into(),
            address: "192.0.2.40".into(),
            username: "user".into(),
            group: t!("Zuhause", "Home").into(),
            tags: "windows".into(),
            kind: "windows".into(),
            favorite: true,
            ssh: true,
            sleep_command: t!(r#"schtasks /run /tn "Schlafen""#, r#"schtasks /run /tn "Sleep""#).into(),
            powershell: true,
            rdp: true,
            rustdesk: true,
            rustdesk_id: "123 456 789".into(),
            mac: "02:00:00:00:00:40".into(),
            smb: true,
            last_connected: now().saturating_sub(1_200),
            ..Default::default()
        });
        add(&mut v, Host {
            label: "iMac".into(),
            address: "192.0.2.42".into(),
            username: "user".into(),
            group: t!("Zuhause", "Home").into(),
            tags: "mac".into(),
            kind: "mac".into(),
            vnc: true,
            vnc_user: "user".into(),
            ..Default::default()
        });
        add(&mut v, Host {
            label: t!("Laptop Mama", "Mom's laptop").into(),
            address: "192.0.2.41".into(),
            group: t!("Familie", "Family").into(),
            kind: "windows".into(),
            ssh: false,
            rustdesk: true,
            rustdesk_id: "123 456 789".into(),
            teamviewer: true,
            teamviewer_id: "1 234 567 890".into(),
            notes: t!("Ruft meist sonntags an. Erst RustDesk versuchen.", "Usually calls on Sundays. Try RustDesk first.").into(),
            ..Default::default()
        });
        add(&mut v, Host {
            label: "Router".into(),
            address: "192.0.2.1".into(),
            group: t!("Zuhause", "Home").into(),
            tags: t!("netz", "network").into(),
            kind: "router".into(),
            ssh: false,
            web: vec![web(t!("Oberfläche", "Web interface"), "http://192.0.2.1", "")],
            ..Default::default()
        });
        add(&mut v, Host {
            label: "Raspberry Pi".into(),
            address: "192.0.2.30".into(),
            username: "pi".into(),
            group: t!("Zuhause", "Home").into(),
            tags: "iot".into(),
            kind: "linux".into(),
            vnc: true,
            ..Default::default()
        });
        for (name, cmd) in [
            (t!("Speicherplatz", "Disk space"), "df -h"),
            (t!("Systemaktualisierung", "System update"), "sudo apt update && sudo apt upgrade -y"),
            (t!("Laufende Container", "Running containers"), "docker ps"),
        ] {
            let id = v.new_id();
            v.snippets.push(Snippet { id, name: name.into(), command: cmd.into(), group: String::new() });
        }
        let id = v.new_id();
        v.forwards.push(Forward {
            id,
            label: t!("Datenbank-Tunnel", "Database tunnel").into(),
            host_id: 2,
            kind: ForwardKind::Local,
            bind_port: 5433,
            dest_host: "localhost".into(),
            dest_port: 5432,
        });
        v.forwards[0].host_id = v.hosts[4].id;
        v.log("Webserver", "deploy@203.0.113.10", "SSH");
        v.log(t!("Server 1 · Proxmox", "Host 1 · Proxmox"), "https://192.0.2.23:8006", "Web");
        v.log("Büro-PC", "192.0.2.40", "RDP");
        v
    }

    pub fn starter() -> Vault {
        let mut v = Vault { terminal_font_size: 14.0, ..Default::default() };
        for (name, cmd) in [
            (t!("Speicherplatz", "Disk space"), "df -h"),
            (t!("Arbeitsspeicher", "Memory"), "free -h"),
            (t!("Laufende Container", "Running containers"), "docker ps"),
        ] {
            let id = v.new_id();
            v.snippets.push(Snippet { id, name: name.into(), command: cmd.into(), group: String::new() });
        }
        v.import_ssh_config();
        v
    }
}

/// One `Host` block of an ssh config: all its names plus what applies to them.
#[derive(Clone, Debug, Default)]
pub struct ConfigEntry {
    pub names: Vec<String>,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    pub identity: String,
    pub group: String,
    /// A command run right after connecting.
    pub startup: String,
}

pub fn parse_ssh_entries(text: &str) -> Vec<ConfigEntry> {
    let mut out: Vec<ConfigEntry> = Vec::new();
    let mut current: Option<ConfigEntry> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k.to_lowercase(), v.trim().trim_start_matches('=').trim().to_string()),
            None => continue,
        };
        match key.as_str() {
            "host" | "match" => {
                out.extend(current.take());
                if key == "host" {
                    let names: Vec<String> = value
                        .split_whitespace()
                        .filter(|n| !n.contains('*') && !n.contains('?') && !n.starts_with('!'))
                        .map(str::to_string)
                        .collect();
                    if !names.is_empty() {
                        current = Some(ConfigEntry { names, port: 22, ..Default::default() });
                    }
                }
            }
            _ => {
                let Some(e) = &mut current else { continue };
                let value = value.trim_matches('"').to_string();
                match key.as_str() {
                    "user" => e.user = value,
                    "port" => e.port = value.parse().unwrap_or(22),
                    "hostname" => e.hostname = value,
                    "identityfile" if e.identity.is_empty() => e.identity = value,
                    _ => {}
                }
            }
        }
    }
    out.extend(current);
    out
}

pub fn ssh_dir() -> Option<PathBuf> {
    // `RC_SSH_DIR` names another folder (tests, the preview): the real .ssh stays untouched.
    if let Some(d) = std::env::var_os("RC_SSH_DIR") {
        return Some(PathBuf::from(d));
    }
    dirs::home_dir().map(|h| h.join(".ssh"))
}

/// The folder .ssh, open to nobody else when it is made here.
pub fn make_ssh_dir(dir: &Path) {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    let _ = b.create(dir);
}

/// Writes a file that isn't there yet, readable by this person only from the first byte
/// (on Windows the person's folder sees to that).
pub fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    let done = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
    if done.is_err() {
        // Half a key helps nobody.
        let _ = std::fs::remove_file(path);
    }
    done
}

/// Puts right what earlier versions wrote with open permissions: the private keys in the
/// folder .ssh for this person only, the folder too. Returns how many keys were open.
#[cfg(unix)]
pub fn close_ssh_rights(dir: &Path, keys: &[PathBuf]) -> usize {
    use std::os::unix::fs::PermissionsExt;
    let open = |p: &Path| std::fs::metadata(p).map(|m| m.permissions().mode() & 0o077 != 0).unwrap_or(false);
    if open(dir) {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    keys.iter().filter(|p| p.starts_with(dir) && open(p) && std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).is_ok()).count()
}

pub fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    }
    p.to_string()
}

/// A key file's name without its folder, whichever computer wrote the path
/// (`C:\\Users\\x\\.ssh\\id_ed25519` and `/home/x/.ssh/id_ed25519` are both `id_ed25519`).
pub fn key_name(p: &str) -> String {
    p.trim().rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

/// The key file a host names, as it is found on this computer. The host list is the
/// same on every device (sync), but a path written on another one – `C:\\Users\\…` on a
/// Mac, `/Users/…` on a PC – leads nowhere here: then the key of the same name in this
/// computer's .ssh folder is taken, if there is one.
pub fn key_path(p: &str) -> String {
    key_path_with(p, ssh_dir().as_deref(), &|f| f.exists())
}

fn key_path_with(p: &str, ssh_dir: Option<&std::path::Path>, exists: &dyn Fn(&std::path::Path) -> bool) -> String {
    let own = expand_home(p);
    if exists(std::path::Path::new(&own)) {
        return own;
    }
    let name = key_name(p);
    if let Some(local) = ssh_dir.filter(|_| !name.is_empty()).map(|d| d.join(&name)) {
        if exists(&local) {
            return local.to_string_lossy().into_owned();
        }
    }
    own
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn ago(t: u64) -> String {
    let d = now().saturating_sub(t);
    match d {
        0..=59 => t!("gerade eben", "just now").into(),
        60..=3599 => tf!("vor {} Min.", "{} min ago", d / 60),
        3600..=86399 => tf!("vor {} Std.", "{} h ago", d / 3600),
        86400..=172799 => t!("vor 1 Tag", "1 day ago").into(),
        _ => tf!("vor {} Tagen", "{} days ago", d / 86400),
    }
}

/// Finds the ssh program, preferring the one that ships with Windows.
pub fn ssh_program(name: &str) -> String {
    let sys = PathBuf::from(r"C:\Windows\System32\OpenSSH").join(format!("{name}.exe"));
    if sys.exists() { sys.to_string_lossy().into_owned() } else { name.to_string() }
}

/// Keep-alive when none is set: 60 seconds. A set value of 0
/// turns it off ("Set to 0 to disable").
pub const DEFAULT_KEEPALIVE_SECS: u32 = 60;

impl Vault {
    /// The keep-alive in effect: the chosen value, else the default of 60 s.
    pub fn keepalive(&self) -> u32 {
        if self.keepalive_chosen || self.keepalive_secs > 0 { self.keepalive_secs } else { DEFAULT_KEEPALIVE_SECS }
    }
}

/// Keep-alive setting for every ssh call, set from the settings.
pub static KEEPALIVE_SECS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(DEFAULT_KEEPALIVE_SECS);

pub fn keepalive_args() -> Vec<String> {
    match KEEPALIVE_SECS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => Vec::new(),
        n => vec!["-o".into(), format!("ServerAliveInterval={n}")],
    }
}

/// Shows a folder in Explorer (Windows) or Finder (macOS).
pub fn open_folder(path: &std::path::Path) {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(path).spawn();
}

/// Quotes one argument for a POSIX shell (used on the Mac).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@=,+".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Default folder for backups: Documents\Remotes Commander\Backups (no cloud drive).
/// Where an earlier version already keeps them in Documents\SSH Commander\Backups,
/// that folder stays in use.
pub fn backup_dir() -> PathBuf {
    let docs = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
    backup_dir_in(&docs)
}

fn backup_dir_in(docs: &std::path::Path) -> PathBuf {
    let old = docs.join("SSH Commander").join("Backups");
    if old.is_dir() { old } else { docs.join("Remotes Commander").join("Backups") }
}

/// The last backup written or read on this device (kept next to vault.json, not synced).
pub fn last_backup() -> Option<PathBuf> {
    let file = Vault::path()?.with_file_name("last_backup.txt");
    let text = std::fs::read_to_string(file).ok()?;
    let p = PathBuf::from(text.trim());
    (!text.trim().is_empty()).then_some(p)
}

pub fn remember_backup(path: &std::path::Path) {
    if let Some(file) = Vault::path().map(|p| p.with_file_name("last_backup.txt")) {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, path.to_string_lossy().as_bytes());
    }
}

/// Where a tab key leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabTarget {
    Home,
    Files,
    Session(usize),
    Close,
    Stay,
}

/// Switching tabs by number: 1 → home, 2 → SFTP,
/// 9 → the last tab, otherwise tab `clamp(n − 2, 1, len) − 1`; nothing without tabs.
pub fn tab_by_number(n: u8, len: usize) -> TabTarget {
    match n {
        1 => TabTarget::Home,
        2 => TabTarget::Files,
        _ if len == 0 => TabTarget::Stay,
        9 => TabTarget::Session(len - 1),
        _ => TabTarget::Session((n as usize - 2).clamp(1, len) - 1),
    }
}

/// Stepping through tabs: positions are home, then each
/// tab; stepping wraps around. From home,
/// back goes to the last tab and forward to the first.
pub fn tab_by_offset(current: Option<usize>, delta: i32, len: usize) -> TabTarget {
    let t = len as i64 + 1;
    let i = match current {
        Some(c) if c < len => c as i64 + 1,
        _ => 0,
    };
    let s = (i + (delta as i64) % t + t) % t;
    if s == 0 { TabTarget::Home } else { TabTarget::Session(s as usize - 1) }
}

/// Hosts that stand for the same machine: the same address once `real` has said what
/// a name from .ssh/config points to ("speicher" and 192.168.1.20). What they share and
/// their ids, in the order of the list; only where there are two or more. Hosts
/// without an address (RustDesk or TeamViewer only) are left out.
/// Where a host really is, for telling whether two entries mean the same machine. A
/// bare name (an SSH alias) counts by the one IP address in its tags, where there is
/// exactly one – as on the iPhone/iPad, so every device finds the same, whatever its own
/// `.ssh/config` knows; else by what `real` makes of the address.
pub fn place_key(h: &Host, real: &dyn Fn(&str) -> String) -> String {
    let a = h.address.trim();
    if !a.contains('.') && !a.contains(':') {
        let ips: Vec<&str> = h.tags.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| t.parse::<std::net::Ipv4Addr>().is_ok()).collect();
        if ips.len() == 1 {
            return ips[0].to_string();
        }
    }
    real(a).trim().to_lowercase()
}

pub fn duplicate_hosts(hosts: &[Host], real: &dyn Fn(&str) -> String) -> Vec<(String, Vec<u64>)> {
    let mut groups: Vec<(String, Vec<u64>)> = Vec::new();
    for h in hosts {
        let address = h.address.trim();
        if address.is_empty() {
            continue;
        }
        let key = place_key(h, real);
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(h.id),
            None => groups.push((key, vec![h.id])),
        }
    }
    groups.retain(|g| g.1.len() > 1);
    groups
}

/// The hosts as a table for looking through and comparing with what really exists
/// (`--hostliste`): names, addresses, users, key names, kinds of connection. Nothing
/// secret is in it – no passwords, no RustDesk or TeamViewer IDs, no links, no notes,
/// and of a web page only where it is (scheme, host, port).
pub fn host_table(hosts: &[Host]) -> String {
    // A cell never breaks the table.
    let cell = |s: &str| {
        let t = s.trim().replace('|', "/").replace(['\n', '\r'], " ");
        if t.is_empty() { "–".to_string() } else { t }
    };
    let mut sorted: Vec<&Host> = hosts.iter().collect();
    sorted.sort_by(|a, b| natural_cmp(a.group.trim(), b.group.trim()).then_with(|| natural_cmp(a.display_name(), b.display_name())));
    let mut out = String::from(t!("| Name | Gruppe | Adresse | Zweite Adresse | SSH | Schlüssel | Weitere Verbindungen | Webseiten | Sprung-Host | Tags |\n|---|---|---|---|---|---|---|---|---|---|\n", "| Name | Group | Address | Second address | SSH | Key | Other connections | Web pages | Jump host | Tags |\n|---|---|---|---|---|---|---|---|---|---|\n"));
    for h in sorted {
        let ssh = if h.ssh {
            let user = h.username.trim();
            let port = if h.port == 0 || h.port == 22 { String::new() } else { format!(" Port {}", h.port) };
            format!("{}{port}", if user.is_empty() { t!("ja (ohne Benutzer)", "yes (no user)") } else { user })
        } else {
            String::new()
        };
        let key = match h.identity_file.trim() {
            "" => String::new(),
            "-" => t!("Kennwort statt Schlüssel", "Password instead of key").to_string(),
            f => key_name(f),
        };
        let mut more: Vec<String> = Vec::new();
        if h.rdp {
            let port = if h.rdp_port == 0 || h.rdp_port == 3389 { String::new() } else { format!(":{}", h.rdp_port) };
            let user = h.windows_login();
            more.push(tf!("Remotedesktop{port}{}", "Remote Desktop{port}{}", if user.is_empty() { String::new() } else { format!(" ({user})") }));
        }
        if h.vnc {
            more.push(if h.vnc_port == 0 || h.vnc_port == 5900 { "VNC".to_string() } else { format!("VNC:{}", h.vnc_port) });
        }
        if h.powershell {
            more.push("PowerShell".into());
        }
        if h.smb {
            more.push(t!("Dateifreigabe", "File share").into());
        }
        if h.rustdesk {
            more.push(if h.rustdesk_id.trim().is_empty() { t!("RustDesk (ohne ID)", "RustDesk (no ID)").to_string() } else { "RustDesk".to_string() });
        }
        if h.teamviewer {
            more.push("TeamViewer".into());
        }
        // Where a page is, without a user name that may stand in its address.
        let web: Vec<String> = h
            .web
            .iter()
            .map(|w| {
                let o = w.origin();
                match o.split_once("://") {
                    Some((scheme, rest)) => format!("{scheme}://{}", rest.rsplit('@').next().unwrap_or(rest)),
                    None => o,
                }
            })
            .filter(|o| !o.is_empty())
            .collect();
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            cell(h.display_name()),
            cell(&h.group),
            cell(&h.address),
            cell(&h.address2),
            cell(&ssh),
            cell(&key),
            cell(&more.join(", ")),
            cell(&web.join(", ")),
            cell(&h.jump_host),
            cell(&h.tag_list().join(", ")),
        ));
    }
    out.push_str(&format!("\n{} Hosts\n", hosts.len()));
    out
}

/// What `--hostliste` adds below the table: the machines that are in the list more
/// than once ("192.168.1.20: Speicher, speicher, speicher"). Empty when there are none.
pub fn duplicates_text(hosts: &[Host], real: &dyn Fn(&str) -> String) -> String {
    let groups = duplicate_hosts(hosts, real);
    if groups.is_empty() {
        return String::new();
    }
    let mut out = String::from(t!("\nMehrfach eingetragen (gleiche Adresse):\n", "\nEntered more than once (same address):\n"));
    for (address, ids) in &groups {
        let names: Vec<&str> = ids.iter().filter_map(|id| hosts.iter().find(|h| h.id == *id)).map(|h| h.display_name()).collect();
        out.push_str(&format!("- {address}: {}\n", names.join(", ")));
    }
    out
}

#[cfg(test)]
mod tests {
    /// One quoted word for any shell, whatever the command holds.
    #[test]
    fn the_batch_command_is_one_quoted_word() {
        let c = super::run_then_wait("echo 'a; b' \"$HOME\" | tr a b\nexit 3 # AFTER ä");
        let inner = c.strip_prefix("exec sh -c '").unwrap().strip_suffix('\'').unwrap();
        assert!(!inner.contains(['\'', '\n']) && inner.is_ascii(), "{c}");
        assert!(!inner.contains("tr a b") && !inner.contains("exit 3"));
        assert_eq!(super::shown_command("  a\tb \n c"), "$ a b …");
        assert_eq!(super::shown_command("a"), "$ a");
        assert_eq!(super::finished_code("── fertig (Code 127) ──"), Some(127));
        assert_eq!(super::finished_code("── done (code 0) ──  "), Some(0));
        assert_eq!(super::finished_code("── fertig (Code 0) – die Sitzung bleibt offen ──"), None);
    }

    #[test]
    fn hosts_for_the_same_machine_are_found() {
        use super::{duplicate_hosts, duplicates_text, Host};
        let host = |id: u64, label: &str, address: &str| Host { id, label: label.into(), address: address.into(), ..Default::default() };
        let hosts = vec![
            host(1, "Speicher", "192.168.1.20"),
            host(2, "speicher", "speicher"),
            host(3, "speicher", " 192.168.1.20 "),
            host(4, "backup", "backup"),
            host(5, "backup1", "192.168.1.30"),
            host(6, "server", "server"),
            host(7, "Laptop Mama", ""),
            host(8, "Laptop Papa", ""),
            host(9, "NAS", "NAS.fritz.box"),
            host(10, "nas", "nas.fritz.box"),
        ];
        // What .ssh/config says the names stand for.
        let real = |a: &str| match a {
            "speicher" => "192.168.1.20".to_string(),
            "backup" => "192.168.1.30".to_string(),
            "server" => "192.168.1.40".to_string(),
            other => other.to_string(),
        };
        let groups = duplicate_hosts(&hosts, &real);
        assert_eq!(groups, vec![("192.168.1.20".to_string(), vec![1, 2, 3]), ("192.168.1.30".to_string(), vec![4, 5]), ("nas.fritz.box".to_string(), vec![9, 10])]);
        let text = duplicates_text(&hosts, &real);
        assert!(text.contains("- 192.168.1.20: Speicher, speicher, speicher") && text.contains("- 192.168.1.30: backup, backup1"), "{text}");
        // Nothing twice: nothing said.
        assert_eq!(duplicates_text(&hosts[5..7], &real), "");
    }

    #[test]
    fn backups_go_to_the_new_folder_unless_the_old_one_is_there() {
        let docs = std::env::temp_dir().join(format!("rc-backup-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&docs);
        std::fs::create_dir_all(&docs).unwrap();
        assert_eq!(super::backup_dir_in(&docs), docs.join("Remotes Commander").join("Backups"));
        std::fs::create_dir_all(docs.join("SSH Commander").join("Backups")).unwrap();
        assert_eq!(super::backup_dir_in(&docs), docs.join("SSH Commander").join("Backups"));
        let _ = std::fs::remove_dir_all(&docs);
    }

    #[test]
    fn a_key_path_from_another_computer_finds_the_key_here() {
        use super::{key_name, key_path_with};
        use std::path::Path;
        assert_eq!(key_name(r"C:\Users\user\.ssh\id_ed25519_server"), "id_ed25519_server");
        assert_eq!(key_name("/Users/user/.ssh/id_ed25519_lab"), "id_ed25519_lab");
        assert_eq!(key_name(" id_rsa "), "id_rsa");
        let ssh = Path::new("/Users/x/.ssh");
        let here = |f: &Path| f == Path::new("/Users/x/.ssh/id_ed25519_server") || f == Path::new("/opt/keys/eigen");
        // Compared as paths: Windows joins with a backslash, the file is the same.
        let want = ssh.join("id_ed25519_server");
        // A PC's path on a Mac: the key of that name in .ssh here.
        assert_eq!(Path::new(&key_path_with(r"D:\Schluessel\.ssh\id_ed25519_server", Some(ssh), &here)), want);
        // Another Mac's or a Linux path: the same.
        assert_eq!(Path::new(&key_path_with("/home/user/.ssh/id_ed25519_server", Some(ssh), &here)), want);
        // A path that exists here is taken as it is, wherever it lies.
        assert_eq!(key_path_with("/opt/keys/eigen", Some(ssh), &here), "/opt/keys/eigen");
        // No key of that name here: the path stays, and ssh says what is missing.
        assert_eq!(key_path_with(r"C:\Users\user\.ssh\fehlt", Some(ssh), &here), r"C:\Users\user\.ssh\fehlt");
        assert_eq!(key_path_with("/weg/fehlt", None, &here), "/weg/fehlt");
    }

    #[test]
    fn the_host_table_tells_where_and_how_but_nothing_secret() {
        use super::{host_table, Host, WebLogin};
        let page = WebLogin { label: "Oberfläche".into(), url: "https://admin:geheim4@pve.example:8006/#v1:0:18:4".into(), username: "root@pam".into(), password: "geheim5".into(), ..Default::default() };
        let hosts = vec![
            Host {
                id: 1,
                label: "Server 1".into(),
                address: "198.51.100.43".into(),
                address2: "pve.tailnet.example.net".into(),
                port: 22,
                username: "root".into(),
                identity_file: "/Users/x/.ssh/id_ed25519_lab".into(),
                group: "Server".into(),
                tags: "proxmox, gpu".into(),
                password: "geheim1".into(),
                web: vec![page],
                notes: "Notiz mit geheim6".into(),
                ..Default::default()
            },
            Host {
                id: 2,
                label: "Büro|PC".into(),
                address: "198.51.100.71".into(),
                ssh: false,
                rdp: true,
                rdp_port: 3390,
                windows_user: "user".into(),
                windows_password: "geheim2".into(),
                rustdesk: true,
                rustdesk_id: "123456789".into(),
                rustdesk_password: "geheim3".into(),
                teamviewer: true,
                teamviewer_id: "987654321".into(),
                teamviewer_password: "geheim7".into(),
                teamviewer_link: "https://get.teamviewer.com/s1-geheim8".into(),
                smb: true,
                ..Default::default()
            },
        ];
        let t = host_table(&hosts);
        assert!(t.contains("| Server 1 | Server | 198.51.100.43 | pve.tailnet.example.net | root | id_ed25519_lab | – | https://pve.example:8006 | – | proxmox, gpu |"), "{t}");
        assert!(t.contains("| Büro/PC | – | 198.51.100.71 | – | – | – | Remotedesktop:3390 (user), Dateifreigabe, RustDesk, TeamViewer | – | – | – |"), "{t}");
        assert!(t.ends_with("\n2 Hosts\n"));
        // No password, no ID, no link, no note, no user name out of a page's address.
        for secret in ["geheim", "123456789", "987654321", "admin", "root@pam", "#v1"] {
            assert!(!t.contains(secret), "{secret} steht in der Tabelle:\n{t}");
        }
    }

    #[test]
    fn rustdesk_dials_the_id_without_spaces() {
        let mut h = super::Host { address: "10.0.0.5".into(), rustdesk: true, ..Default::default() };
        assert_eq!(h.rustdesk_args(false), vec!["--connect", "10.0.0.5"]);
        assert_eq!(h.rustdesk_args(true), vec!["--file-transfer", "10.0.0.5"]);
        h.rustdesk_id = "123 456 789".into();
        assert_eq!(h.rustdesk_args(false), vec!["--connect", "123456789"]);
        h.rustdesk_password = "pw".into();
        assert_eq!(h.rustdesk_args(false), vec!["--connect", "123456789"], "a password is never on the command line");
    }

    #[test]
    fn rdp_file_brings_clipboard_drives_and_smartcards() {
        let h = super::Host { address: "10.0.0.9".into(), windows_user: r"PC\user".into(), rdp: true, ..Default::default() };
        let f = h.rdp_file(false, 1600, 900);
        for line in ["full address:s:10.0.0.9", "screen mode id:i:1", "redirectclipboard:i:1", "redirectsmartcards:i:1",
                     "drivestoredirect:s:*", "desktopwidth:i:1600", r"username:s:PC\user"] {
            assert!(f.contains(line), "{line}");
        }
        assert!(h.rdp_file(true, 0, 0).contains("screen mode id:i:2"));
        // Only what the person shares.
        let mut h = super::Host { rdp_share: Some(crate::safety::RdpShare { clipboard: false, ..Default::default() }), ..h };
        let f = h.rdp_file(false, 1600, 900);
        for line in ["redirectclipboard:i:0", "redirectsmartcards:i:1", "drivestoredirect:s:\r\n", "devicestoredirect:s:\r\n", "usbdevicestoredirect:s:\r\n"] {
            assert!(f.contains(line), "{line}");
        }
        // A line break in a field adds no line of its own.
        h.address = "10.0.0.9\r\ndrivestoredirect:s:*".into();
        h.windows_user = "x\nremoteapplicationmode:i:1".into();
        let f = h.rdp_file(false, 1600, 900);
        assert!(!f.lines().any(|l| l == "drivestoredirect:s:*" || l.starts_with("remoteapplicationmode")), "{f}");
    }

    #[cfg(unix)]
    #[test]
    fn keys_are_for_this_person_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rc-rechte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        super::make_ssh_dir(&dir);
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        let key = dir.join("id_neu");
        super::write_private(&key, "geheim").unwrap();
        assert_eq!(mode(&key), 0o600);
        assert!(super::write_private(&key, "anderes").is_err(), "never over one that is there");
        // What earlier versions left open is closed; a key elsewhere stays as it is.
        let old = dir.join("id_alt");
        std::fs::write(&old, "x").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(super::close_ssh_rights(&dir, &[old.clone(), key]), 1);
        assert_eq!((mode(&dir), mode(&old)), (0o700, 0o600));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rustdesk_ids_like_rustdesk() {
        use super::valid_rustdesk_id;
        assert!(valid_rustdesk_id("1070 871 590"));
        assert!(valid_rustdesk_id("buero-pc_1"));
        assert!(!valid_rustdesk_id("1abcdef"));
        assert!(!valid_rustdesk_id("abc"));
        assert!(!valid_rustdesk_id("abcdefghijklmnopq"));
        assert!(!valid_rustdesk_id("büro-pc"));
    }

    #[test]
    fn only_teamviewer_addresses_are_session_links() {
        use super::teamviewer_link as l;
        assert_eq!(l("  https://get.teamviewer.com/s12345678 ").as_deref(), Some("https://get.teamviewer.com/s12345678"));
        assert!(l("HTTPS://Start.TeamViewer.com/device/1/mode/control?x=1&y=2#z").is_some());
        assert!(l("https://teamviewer.com/x").is_some());
        for bad in [
            "",
            "get.teamviewer.com/s1",
            "http://get.teamviewer.com/s1",
            "https://get.teamviewer.com.evil.example/s1",
            "https://evilteamviewer.com/",
            "https://user@get.teamviewer.com/",
            "https://get.teamviewer.com:8443/",
            "https://evil.example\\.teamviewer.com/",
            "https://evil.example\\@get.teamviewer.com/",
            "https://evil.example/?x=.teamviewer.com",
            "https://evil.example#.teamviewer.com",
            "https://get.teamviewer.com%2eevil.example/",
            "https://get.teamviewer.com/a b",
            "https://get.teamviewer.com./s1",
            "https://täamviewer.com/",
            "teamviewer10://control?device=1",
            "javascript:alert(1)",
        ] {
            assert_eq!(l(bad), None, "{bad}");
        }
    }

    #[test]
    fn teamviewer_takes_the_way_that_exists() {
        use super::TeamViewerWay as W;
        let id = super::Host { teamviewer: true, teamviewer_id: "123 456 789".into(), ..Default::default() };
        let link = super::Host { teamviewer: true, teamviewer_link: "https://get.teamviewer.com/s1".into(), ..Default::default() };
        let both = super::Host { teamviewer_link: link.teamviewer_link.clone(), ..id.clone() };
        assert_eq!(id.teamviewer_way(true), W::App);
        assert_eq!(id.teamviewer_way(false), W::Web);
        assert_eq!(link.teamviewer_way(true), W::LinkToApp);
        assert_eq!(link.teamviewer_way(false), W::LinkInTab);
        // Unattended access by ID stays the first way; without TeamViewer the link gets further than the ID.
        assert_eq!(both.teamviewer_way(true), W::App);
        assert_eq!(both.teamviewer_way(false), W::LinkInTab);
        let other = super::Host { teamviewer: true, teamviewer_link: "https://evil.example/".into(), ..Default::default() };
        assert_eq!(other.teamviewer_way(true), W::Nothing);
        assert_eq!(other.teamviewer_way(false), W::Nothing);
    }

    #[test]
    fn teamviewer_partner_ids_like_teamviewer() {
        use super::parse_partner_id;
        assert_eq!(parse_partner_id("Büro-PC (123 456 789)"), Some(123456789));
        assert_eq!(parse_partner_id("1\u{a0}234 567"), Some(1234567));
        assert_eq!(parse_partner_id("12a"), None);
        assert_eq!(parse_partner_id("-5"), None);
        assert_eq!(parse_partner_id("0"), None);
    }

    #[test]
    fn teamviewer_passes_id_and_base64_password() {
        let h = super::Host { teamviewer_id: "1 234 567".into(), teamviewer_password: "abc".into(), ..Default::default() };
        // The stored password never appears among the arguments, in no encoding.
        assert_eq!(h.teamviewer_args(false), vec!["--id", "1234567"]);
        assert_eq!(h.teamviewer_args(true), vec!["--id", "1234567", "--mode", "fileTransfer"]);
        assert!(!h.teamviewer_args(true).iter().any(|a| a.contains("abc") || a.contains("YWJj")));
    }

    #[test]
    fn tab_keys_pick_and_step_through_tabs() {
        use super::{tab_by_number, tab_by_offset, TabTarget::*};
        assert_eq!(tab_by_number(1, 3), Home);
        assert_eq!(tab_by_number(2, 3), Files);
        assert_eq!(tab_by_number(3, 3), Session(0));
        assert_eq!(tab_by_number(8, 3), Session(2));
        assert_eq!(tab_by_number(9, 3), Session(2));
        assert_eq!(tab_by_number(5, 0), Stay);
        assert_eq!(tab_by_offset(None, 1, 2), Session(0));
        assert_eq!(tab_by_offset(None, -1, 2), Session(1));
        assert_eq!(tab_by_offset(Some(1), 1, 2), Home);
        assert_eq!(tab_by_offset(Some(0), -1, 2), Home);
    }

    use super::{copy_name, host_matches, natural_cmp, parse_quick, sort_hosts, sort_mode, Host};

    #[test]
    fn a_workspace_finds_its_web_page_again() {
        use super::{Pane, Protocol, WebLogin};
        let page = |label: &str, url: &str| WebLogin { label: label.into(), url: url.into(), ..Default::default() };
        let mut h = Host { web: vec![page("Proxmox VE", "https://pve:8006"), page("Backup", "https://pbs:8007")], ..Default::default() };
        let mut p = Pane { host_id: 1, kind: Protocol::Web.key().into(), ..Default::default() };
        p.point_at_web(&h, 1);
        assert_eq!((p.web_url.as_str(), p.web_label.as_str()), ("https://pbs:8007", "Backup"));
        // Reordered and renamed: still the same page, by its address.
        h.web.swap(0, 1);
        h.web[0].label = "PBS".into();
        assert_eq!(p.web_index(&h), Some(0));
        // The address changed, the label didn't: found by the label.
        let mut moved = Host { web: vec![page("Proxmox VE", "https://pve:8006"), page("Backup", "https://pbs.lan:8007")], ..Default::default() };
        assert_eq!(p.web_index(&moved), Some(1));
        // Deleted: not quietly another page.
        moved.web.pop();
        assert_eq!(p.web_index(&moved), None);
        // A side that isn't a web page carries no page.
        p.kind = Protocol::Ssh.key().into();
        p.point_at_web(&h, 0);
        assert!(p.web_url.is_empty() && p.web_label.is_empty());
        assert_eq!(Protocol::from_key("rdp"), Some(Protocol::Rdp));
        assert_eq!(Protocol::from_key("telnet"), None);
    }

    /// A web side for page `n` of `h`, as the dialog saves it.
    fn web_side(h: &Host, n: usize) -> super::Pane {
        let mut p = super::Pane { host_id: h.id, kind: super::Protocol::Web.key().into(), ..Default::default() };
        p.point_at_web(h, n);
        p
    }

    fn web_page(label: &str, url: &str) -> super::WebLogin {
        super::WebLogin { label: label.into(), url: url.into(), ..Default::default() }
    }

    #[test]
    fn a_numbered_web_page_stays_the_same_page() {
        use super::{number_web_pages, WebPage, Workspace};
        let mut hosts = vec![Host { id: 1, web: vec![web_page("Proxmox VE", "https://pve:8006"), web_page("Backup", "https://pbs:8007")], ..Default::default() }];
        let mut ws: Vec<Workspace> = Vec::new();
        assert!(number_web_pages(&mut hosts, &mut ws));
        assert!(!number_web_pages(&mut hosts, &mut ws), "numbered once, then left alone");
        let (a, b) = (hosts[0].web[0].id, hosts[0].web[1].id);
        assert!(a != 0 && b != 0 && a != b && a < 1 << 53 && b < 1 << 53);
        ws.push(Workspace { id: 9, name: "Sicherung".into(), left: web_side(&hosts[0], 1), right: web_side(&hosts[0], 0) });
        assert_eq!(ws[0].left.web_id, b);

        // Renamed, moved to another address and put first: still that page – the old
        // way (address, then label) would have lost it.
        hosts[0].web[1].label = "PBS".into();
        hosts[0].web[1].url = "https://pbs.lan:8007".into();
        hosts[0].web.swap(0, 1);
        assert_eq!(ws[0].left.web_page(&hosts[0]), WebPage::Found(0));
        assert_eq!(ws[0].right.web_page(&hosts[0]), WebPage::Found(1));
        // Saving brings what older apps go by up to date.
        assert!(number_web_pages(&mut hosts, &mut ws));
        assert_eq!((ws[0].left.web_id, ws[0].left.web_url.as_str(), ws[0].left.web_label.as_str()), (b, "https://pbs.lan:8007", "PBS"));

        // Deleted, and another page takes its name: the side is empty, not that page.
        hosts[0].web.remove(0);
        hosts[0].web.push(web_page("PBS", "https://backup2.lan:8007"));
        number_web_pages(&mut hosts, &mut ws);
        assert_eq!(ws[0].left.web_page(&hosts[0]), WebPage::Gone);
        assert_eq!(ws[0].left.web_index(&hosts[0]), None);
        assert_eq!((ws[0].left.web_id, ws[0].left.web_label.as_str()), (b, "PBS"), "what was meant stays on record");
        // The very same page entered again (address and label): that is it.
        hosts[0].web.push(web_page("PBS", "https://pbs.lan:8007"));
        number_web_pages(&mut hosts, &mut ws);
        assert_eq!(ws[0].left.web_page(&hosts[0]), WebPage::Found(2));
        assert_eq!(ws[0].left.web_id, hosts[0].web[2].id);
    }

    #[test]
    fn two_web_pages_of_one_name_are_told_apart() {
        use super::{number_web_pages, WebPage, Workspace};
        let mut hosts = vec![Host { id: 4, web: vec![web_page("Portainer", "https://a:9443"), web_page("Portainer", "https://b:9443"), web_page("Portainer", "https://b:9443")], ..Default::default() }];
        let mut ws: Vec<Workspace> = Vec::new();
        number_web_pages(&mut hosts, &mut ws);
        let ids: std::collections::HashSet<u64> = hosts[0].web.iter().map(|w| w.id).collect();
        assert_eq!(ids.len(), 3, "even two pages that are alike in everything");
        ws.push(Workspace { id: 1, name: "B".into(), left: web_side(&hosts[0], 1), right: web_side(&hosts[0], 2) });
        hosts[0].web.swap(0, 2);
        assert_eq!((ws[0].left.web_page(&hosts[0]), ws[0].right.web_page(&hosts[0])), (WebPage::Found(1), WebPage::Found(0)));
        // The second one goes: its side is empty, the other "Portainer" pages don't stand in.
        hosts[0].web.remove(1);
        hosts[0].web[0].url = "https://c:9443".into();
        assert_eq!(ws[0].left.web_page(&hosts[0]), WebPage::Gone);
        assert_eq!(ws[0].right.web_page(&hosts[0]), WebPage::Found(0));
        // A number that turns up twice in one host (a file put together by hand) is set right.
        hosts[0].web[1].id = hosts[0].web[0].id;
        assert!(number_web_pages(&mut hosts, &mut ws));
        assert_ne!(hosts[0].web[0].id, hosts[0].web[1].id);
    }

    #[test]
    fn an_older_workspace_is_tied_to_its_page_only_without_doubt() {
        use super::{number_web_pages, Pane, Protocol, WebPage, Workspace};
        // As saved before schema 9: the address and the label, no number.
        let old = |url: &str, label: &str| Pane { host_id: 2, kind: Protocol::Web.key().into(), web_url: url.into(), web_label: label.into(), ..Default::default() };
        let h = Host {
            id: 2,
            web: vec![web_page("Proxmox VE", "https://pve:8006"), web_page("Portainer", "https://d1:9443"), web_page("Portainer", "https://d2:9443"), web_page("Root", "https://pve:8006")],
            ..Default::default()
        };
        // One page at that address: that one, whatever it is called now.
        assert_eq!(old("https://d2:9443", "Docker 2").web_page(&h), WebPage::Found(2));
        // Two at that address: the label says which – or nothing does.
        assert_eq!(old("https://pve:8006", "Root").web_page(&h), WebPage::Found(3));
        assert_eq!(old("https://pve:8006", "Wirt").web_page(&h), WebPage::Unclear);
        // The address is gone: by the label, if only one page has it. Until 2.2.10 the
        // first "Portainer" was taken.
        assert_eq!(old("https://alt:8006", "Proxmox VE").web_page(&h), WebPage::Found(0));
        assert_eq!(old("https://alt:9443", "Portainer").web_page(&h), WebPage::Unclear);
        assert_eq!(old("https://alt:9443", "Grafana").web_page(&h), WebPage::Gone);
        // Saved without either (a host with one page): its first page, as before.
        assert_eq!(old("", "").web_page(&h), WebPage::Found(0));

        let mut hosts = vec![h];
        let mut ws = vec![
            Workspace { id: 1, name: "klar".into(), left: old("https://d2:9443", "Docker 2"), right: old("https://alt:8006", "Proxmox VE") },
            Workspace { id: 2, name: "unklar".into(), left: old("https://alt:9443", "Portainer"), right: old("https://alt:9443", "Grafana") },
        ];
        number_web_pages(&mut hosts, &mut ws);
        assert_eq!((ws[0].left.web_id, ws[0].left.web_label.as_str()), (hosts[0].web[2].id, "Portainer"));
        assert_eq!((ws[0].right.web_id, ws[0].right.web_url.as_str()), (hosts[0].web[0].id, "https://pve:8006"));
        // In doubt nothing is tied: the side stays as saved and asks when opened.
        assert_eq!(ws[1].left, old("https://alt:9443", "Portainer"));
        assert_eq!(ws[1].right, old("https://alt:9443", "Grafana"));
    }

    #[test]
    fn every_device_works_out_the_same_page_number() {
        use super::web_page_id;
        // The iOS app has the same three lines (zeiger-harness): two devices that update
        // and number their pages apart must arrive at one number.
        assert_eq!(web_page_id(7, "https://pve:8006", "Proxmox VE", 0), 8898625772927792);
        assert_eq!(web_page_id(7, "https://pve:8006", "Proxmox VE", 1), 8899725284556003);
        assert_eq!(web_page_id(1765000000123, "http://198.51.100.27:9000/#!/home", "Küche · Portainer", 0), 2732408330181049);
    }

    #[test]
    fn page_numbers_are_written_and_older_files_still_read() {
        use super::{Pane, WebLogin};
        let w: WebLogin = serde_json::from_str(r#"{"label":"A","url":"https://a"}"#).unwrap();
        assert_eq!(w.id, 0);
        assert!(!serde_json::to_string(&w).unwrap().contains("\"id\""), "no number yet: nothing written");
        let w = WebLogin { id: 5, ..w };
        assert!(serde_json::to_string(&w).unwrap().contains("\"id\":5"));
        let p: Pane = serde_json::from_str(r#"{"host_id":1,"kind":"web","web_url":"https://a","web_label":"A"}"#).unwrap();
        assert_eq!(p.web_id, 0);
        let p = Pane { web_id: 5, ..p };
        let text = serde_json::to_string(&p).unwrap();
        assert!(text.contains("\"web_id\":5") && text.contains("\"web_url\":\"https://a\""), "{text}");
    }

    #[test]
    fn keepalive_defaults_to_60_seconds() {
        let mut v = super::Vault::default();
        assert_eq!(v.keepalive(), 60);
        v.keepalive_chosen = true;
        assert_eq!(v.keepalive(), 0); // chosen "Aus"
        v.keepalive_secs = 30;
        assert_eq!(v.keepalive(), 30);
    }

    #[test]
    fn docker_templates_are_no_placeholders() {
        let cmd = r#"docker inspect --format "Name={{.Name}} Health={{if .State.Health}}{{.State.Health.Status}}{{else}}kein{{end}}" {{CONTAINER}}"#;
        assert_eq!(super::placeholders(cmd), vec!["CONTAINER".to_string()]);
        let filled = super::fill_placeholders(cmd, &[("CONTAINER".into(), "web".into())]);
        assert!(filled.ends_with(" web") && filled.contains("{{.Name}}") && filled.contains("{{end}}"));
        assert!(super::placeholders(r#"{{index .Config.Labels "x"}}"#).is_empty());
    }

    #[test]
    fn placeholders_are_asked_once_and_filled_in() {
        use super::{fill_placeholders, placeholders};
        let cmd = "systemctl restart {{Dienst}} && journalctl -u {{ Dienst }} -n {{Zeilen}}";
        assert_eq!(placeholders(cmd), ["Dienst", "Zeilen"]);
        let v = vec![("Dienst".to_string(), "nginx".to_string()), ("Zeilen".to_string(), "50".to_string())];
        assert_eq!(fill_placeholders(cmd, &v), "systemctl restart nginx && journalctl -u nginx -n 50");
        assert!(placeholders("echo {{").is_empty());
    }

    #[test]
    fn key_install_adds_only_missing_and_drops_doubles() {
        use super::{key_blob, key_install_script};
        let k = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEp0pB0WX4xYHBSL7SkoDgUhof6kxEuWh+es5BM6lGPS #SSH ID";
        assert_eq!(key_blob(k), Some("AAAAC3NzaC1lZDI1NTE5AAAAIEp0pB0WX4xYHBSL7SkoDgUhof6kxEuWh+es5BM6lGPS"));
        let s = key_install_script(k).unwrap();
        assert!(s.contains("grep -qF 'AAAAC3NzaC1lZDI1NTE5AAAAIEp0pB0WX4xYHBSL7SkoDgUhof6kxEuWh+es5BM6lGPS'"));
        assert!(s.contains("!seen[k]++") && s.contains("cat \"$f.neu\" > \"$f\""));
        assert!(key_install_script("kein schlüssel").is_none());
    }

    #[test]
    fn duplicate_names_count_up() {
        assert_eq!(copy_name("Server1", &["Server1"]), "Server1 Kopie");
        assert_eq!(copy_name("Server1", &["Server1", "Server1 Kopie"]), "Server1 Kopie 2");
        assert_eq!(copy_name("Server1 Kopie", &["Server1", "Server1 Kopie", "Server1 Kopie 2"]), "Server1 Kopie 3");
        // The names are sorted as plain text, so "Kopie 10" sorts before "Kopie 9".
        assert_eq!(copy_name("A", &["A Kopie 9", "A Kopie 10"]), "A Kopie 10");
    }

    #[test]
    fn hosts_come_from_ssh_config_and_deleted_ones_stay_deleted() {
        let mut v = super::Vault::default();
        let cfg = "Host pve
  HostName 198.51.100.43
  User root
Host docker
  HostName 198.51.100.27
";
        assert_eq!(v.import_from_text(cfg, true), 2);
        assert_eq!(v.import_from_text(cfg, true), 0);
        v.hosts.retain(|h| h.address != "docker");
        // Automatic: a deleted host is not brought back …
        assert_eq!(v.import_from_text(cfg, true), 0);
        // … but a new entry in the config is.
        let more = format!("{cfg}Host nas
  HostName 198.51.100.58
");
        assert_eq!(v.import_from_text(&more, true), 1);
        // The button takes over everything that is missing.
        assert_eq!(v.import_from_text(&more, false), 1);
        assert_eq!(v.hosts.len(), 3);
    }

    #[test]
    fn chosen_key_jump_host_and_agent_reach_ssh() {
        let h = super::Host {
            address: "ziel".into(),
            username: "root".into(),
            identity_file: "C:/keys/id_ed25519_alt".into(),
            jump_host: "root@sprung".into(),
            agent_forwarding: true,
            ..Default::default()
        };
        let a = h.ssh_args().join(" ");
        assert!(a.contains("-o IdentitiesOnly=yes -i C:/keys/id_ed25519_alt"));
        assert!(a.contains("-A -J root@sprung -l root -- ziel"));
        // Hosts without the new options are stored exactly as before.
        let plain = serde_json::to_string(&super::Host::default()).unwrap();
        assert!(!plain.contains("jump_host") && !plain.contains("agent_forwarding"));
    }

    #[test]
    fn several_aliases_make_one_host_and_files_bring_no_duplicates() {
        let mut v = super::Vault::default();
        let cfg = "Host proxmox server pve
  HostName 198.51.100.43
  User root
  IdentityFile ~/.ssh/id_ed25519_server1
";
        assert_eq!(v.import_from_text(cfg, false), 1);
        assert_eq!(v.hosts[0].address, "proxmox");
        // The same machine from another program's export is not added twice …
        let export = "Host Wirt-1
  HostName 198.51.100.43
  User root
Host Freigaben
  HostName 198.51.100.58
  User root
  IdentityFile ~/.ssh/id_ed25519_nas
Host freigaben-kopie
  HostName 198.51.100.58
  User root
";
        assert_eq!(v.import_hosts_file(export), 1);
        // … and a file host carries its real address and key.
        let h = v.hosts.iter().find(|h| h.label == "Freigaben").unwrap();
        assert_eq!((h.address.as_str(), h.identity_file.as_str()), ("198.51.100.58", "~/.ssh/id_ed25519_nas"));
        assert_eq!(v.import_hosts_file(export), 0);
    }

    #[test]
    fn quick_connect_reads_user_address_and_port() {
        let t = parse_quick("ssh root@198.51.100.43 -p 2222");
        assert_eq!((t.is_ssh, t.username.as_deref(), t.address.as_str(), t.port), (true, Some("root"), "198.51.100.43", Some(2222)));
        let t = parse_quick("  pve  ");
        assert_eq!((t.is_ssh, t.username, t.address.as_str(), t.port), (false, None, "pve", None));
        // Only a whole number is a port; nothing readable means no address.
        assert_eq!(parse_quick("host -p abc").port, None);
        assert!(parse_quick("ssh").address.is_empty());
        assert!(parse_quick("").address.is_empty());
    }

    #[test]
    fn natural_order_and_sort_modes() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("Server2", "Server10"), Less);
        assert_eq!(natural_cmp("router 1", "Router 2"), Less);
        assert_eq!(natural_cmp("Server 1", "server 1"), Equal);
        assert_eq!(sort_mode(""), (false, true));
        let mk = |id, label: &str, last| Host { id, label: label.into(), last_connected: last, ..Default::default() };
        let mut hs = vec![mk(1, "Server10", 5), mk(2, "Server2", 9), mk(3, "Docker", 0)];
        sort_hosts(&mut hs, "name-asc");
        assert_eq!(hs.iter().map(|h| h.id).collect::<Vec<_>>(), [3, 2, 1]);
        sort_hosts(&mut hs, "");
        assert_eq!(hs.iter().map(|h| h.id).collect::<Vec<_>>(), [2, 1, 3]);
    }
}
