//! "Sicherheit und Freigaben": what the app does by itself and what it asks about first.
//! Everything here is the person's choice, kept per device (not synced), with a careful
//! default. Two things are no setting: a server whose key has changed is never accepted
//! silently, and a host's password goes to that host only.

use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;

use crate::app::App;
use crate::theme;

/// What a Remote Desktop computer may use of this one. On a host the whole set is
/// optional: without it the host is from before there was a choice and keeps all of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpShare {
    pub clipboard: bool,
    pub drives: bool,
    pub devices: bool,
    pub usb: bool,
    pub smartcards: bool,
}

impl RdpShare {
    /// As every host had it until 2.6.0.
    pub const ALL: RdpShare = RdpShare { clipboard: true, drives: true, devices: true, usb: true, smartcards: true };
}

impl Default for RdpShare {
    /// For new hosts: what is needed to work and to sign in, nothing that opens this computer.
    fn default() -> Self {
        RdpShare { clipboard: true, drives: false, devices: false, usb: false, smartcards: true }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum VncClipboard {
    Off,
    /// Only what was copied over there comes here.
    #[default]
    In,
    Both,
}

impl VncClipboard {
    pub const ALL: [(VncClipboard, &'static str); 3] = [(VncClipboard::Off, "off"), (VncClipboard::In, "in"), (VncClipboard::Both, "both")];

    fn parse(s: &str) -> Option<VncClipboard> {
        Self::ALL.iter().find(|(_, k)| *k == s).map(|(v, _)| *v)
    }

    pub fn label(self) -> &'static str {
        match self {
            VncClipboard::Off => t!("Aus", "Off"),
            VncClipboard::In => t!("Nur von dort hierher", "Only from there to here"),
            VncClipboard::Both => t!("Beide Richtungen", "Both directions"),
        }
    }
}

/// What happens to a RustDesk session whose other end could not be checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unproven {
    Abort,
    Ask,
    Allow,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Safety {
    /// A server seen for the first time: "" = show the fingerprint and ask, "accept" = take it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ssh_new_hosts: String,
    /// What a new host starts with.
    pub rdp_share_new: RdpShare,
    /// Take a backup in without showing first what comes with it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub import_overview_off: bool,
    /// "" = only from there to here, else as `VncClipboard::ALL` names it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub vnc_clipboard: String,
    /// "" = stop when a key is set for the server and ask when none is; "abort", "ask", "allow".
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rustdesk_unproven: String,
    /// Windows: the password for mstsc stays in Windows' store instead of until sign-out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rdp_password_stays: bool,
    /// No hint about new versions.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub update_hint_off: bool,
    /// Windows: web tabs without SmartScreen.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub web_unchecked: bool,
    /// Open a Vaultwarden account whose password is only weakly protected.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub weak_vault_ok: bool,
}

impl Safety {
    pub fn accepts_new_servers(&self) -> bool {
        self.ssh_new_hosts == "accept"
    }

    /// `host`: what the host says for itself ("" = as set here).
    pub fn vnc_clipboard(&self, host: &str) -> VncClipboard {
        VncClipboard::parse(host).or_else(|| VncClipboard::parse(&self.vnc_clipboard)).unwrap_or(VncClipboard::In)
    }

    /// `key_set`: a key is entered for the RustDesk server, so the other end can be checked.
    pub fn unproven(&self, key_set: bool) -> Unproven {
        match self.rustdesk_unproven.as_str() {
            "abort" => Unproven::Abort,
            "ask" => Unproven::Ask,
            "allow" => Unproven::Allow,
            _ if key_set => Unproven::Abort,
            _ => Unproven::Ask,
        }
    }
}

/// The settings for the places that have no vault at hand (threads, ssh's helper).
static NOW: RwLock<Option<Safety>> = RwLock::new(None);

pub fn set(s: &Safety) {
    *NOW.write().unwrap() = Some(s.clone());
}

pub fn now() -> Safety {
    NOW.read().unwrap().clone().unwrap_or_default()
}

/// A name or address as it may be handed to another program: no spaces, line breaks or
/// characters a shell gives a meaning, and not one that reads as an option ("-…").
pub fn plain_name(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_alphanumeric() || ".-_:%[]@+/~\\".contains(c))
}

/// Why a host can't be opened as it is written, or None. `address` may be empty (a host
/// that is only reached by its RustDesk or TeamViewer ID).
pub fn trouble_with(address: &str, users: &[&str], jump: &str) -> Option<String> {
    let control = |s: &str| s.chars().any(char::is_control);
    if control(address) || !address.trim().is_empty() && !plain_name(address) {
        return Some(t!("Die Adresse enthält Zeichen, die dort nicht hingehören (oder beginnt mit „-“)", "The address contains characters that do not belong there (or starts with “-”)").into());
    }
    if users.iter().any(|u| control(u) || u.trim().starts_with('-')) {
        return Some(t!("Der Benutzername enthält einen Zeilenumbruch oder beginnt mit „-“", "The user name contains a line break or starts with “-”").into());
    }
    if control(jump) || !jump.trim().is_empty() && !jump.split(',').all(plain_name) {
        return Some(t!("Der Sprung-Host enthält Zeichen, die dort nicht hingehören (oder beginnt mit „-“)", "The jump host contains characters that do not belong there (or starts with “-”)").into());
    }
    None
}

// ── The settings ────────────────────────────────────────────────────────

/// The switches for what a Remote Desktop computer may use.
pub fn share_switches(ui: &mut egui::Ui, s: &mut RdpShare) {
    use crate::kit::check;
    check(ui, &mut s.clipboard, t!("Zwischenablage", "Clipboard"));
    check(ui, &mut s.drives, t!("Laufwerke", "Drives"));
    check(ui, &mut s.devices, t!("Geräte wie Kamera oder Handy", "Devices such as a camera or phone"));
    check(ui, &mut s.usb, t!("USB-Geräte", "USB devices"));
    check(ui, &mut s.smartcards, t!("Smartcards und Sicherheitsschlüssel (YubiKey)", "Smart cards and security keys (YubiKey)"));
}

/// One of a few, side by side; true when another one was chosen.
fn choices<T: PartialEq + Copy>(ui: &mut egui::Ui, now: T, all: &[(T, &str)]) -> Option<T> {
    ui.horizontal_wrapped(|ui| all.iter().filter(|(v, l)| crate::kit::choice(ui, *v == now, l).clicked() && *v != now).map(|(v, _)| *v).last()).inner
}

fn on_off(ui: &mut egui::Ui, on: bool) -> bool {
    let mut v = on;
    ui.horizontal(|ui| {
        crate::kit::switch(ui, &mut v);
        ui.label(if v { t!("An", "On") } else { t!("Aus", "Off") });
    });
    v
}

impl App {
    /// "Sicherheit und Freigaben": what happens by itself, and what is asked first.
    pub(crate) fn safety_settings(&mut self, ui: &mut egui::Ui) {
        let mut s = self.vault.safety.clone();
        let key_set = !crate::rustdesk_tab::server_config(&self.vault.rustdesk_server).0.key().is_empty();
        let row = |ui: &mut egui::Ui, title: &str, hint: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() * 0.45).clamp(260.0, 420.0));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(title);
                    ui.label(RichText::new(hint).small().color(theme::TEXT_DIM()));
                });
                ui.vertical(|ui| add(ui));
            });
            ui.add_space(10.0);
        };
        row(ui, t!("Neue SSH-Server", "New SSH servers"), t!("Beim ersten Kontakt den Fingerabdruck zeigen und fragen. Ein geänderter Schlüssel wird nie still angenommen.", "Show the fingerprint and ask at first contact. A changed key is never accepted silently."), &mut |ui| {
            if let Some(accept) = choices(ui, s.accepts_new_servers(), &[(false, t!("Nachfragen", "Ask")), (true, t!("Still annehmen", "Accept silently"))]) {
                s.ssh_new_hosts = if accept { "accept".into() } else { String::new() };
            }
        });
        row(ui, t!("Remotedesktop: Freigaben für neue Hosts", "Remote Desktop: sharing for new hosts"), t!("Was der entfernte Rechner von diesem Gerät benutzen darf. Vorhandene Hosts behalten ihre Freigaben; ändern lässt es sich bei jedem Host.", "What the remote computer may use of this device. Existing hosts keep their sharing; it can be changed for each host."), &mut |ui| {
            share_switches(ui, &mut s.rdp_share_new);
        });
        #[cfg(windows)]
        row(ui, t!("Remotedesktop-Kennwort in Windows", "Remote Desktop password in Windows"), t!("Nur wenn die Windows-App (mstsc) die Verbindung öffnet, braucht sie das Kennwort in der Anmeldeinformationsverwaltung.", "Only when the Windows app (mstsc) opens the connection does it need the password in Credential Manager."), &mut |ui| {
            if let Some(v) = choices(ui, s.rdp_password_stays, &[(false, t!("Bis zum Abmelden", "Until signing out")), (true, t!("Dauerhaft", "Permanently"))]) {
                s.rdp_password_stays = v;
            }
        });
        row(ui, t!("VNC-Zwischenablage", "VNC clipboard"), t!("In welche Richtung kopierter Text bei VNC geht. Bei jedem Host lässt es sich anders einstellen.", "Which way copied text goes with VNC. Each host can be set differently."), &mut |ui| {
            let now = s.vnc_clipboard("");
            if let Some(v) = choices(ui, now, &VncClipboard::ALL.map(|(v, _)| (v, v.label()))) {
                s.vnc_clipboard = VncClipboard::ALL.iter().find(|(x, _)| *x == v).map(|(_, k)| k.to_string()).unwrap_or_default();
            }
        });
        row(ui, t!("RustDesk ohne geprüften Schlüssel", "RustDesk without a verified key"), t!("Wenn sich nicht prüfen lässt, wer am anderen Ende antwortet. Die Verbindung ist dann nicht verschlüsselt.", "When it cannot be verified who answers at the other end. The connection is then not encrypted."), &mut |ui| {
            if let Some(v) = choices(ui, s.unproven(key_set), &[(Unproven::Abort, t!("Abbrechen", "Stop")), (Unproven::Ask, t!("Nachfragen", "Ask")), (Unproven::Allow, t!("Zulassen", "Allow"))]) {
                s.rustdesk_unproven = match v {
                    Unproven::Abort => "abort",
                    Unproven::Ask => "ask",
                    Unproven::Allow => "allow",
                }
                .into();
            }
        });
        row(ui, t!("Übersicht beim Einlesen", "Overview when importing"), t!("Vor dem Übernehmen einer Datei zeigen, was dazukommt. Weitreichende SSH-Einträge werden immer einzeln bestätigt.", "Show what will be added before importing a file. Far-reaching SSH entries are always confirmed one by one."), &mut |ui| {
            s.import_overview_off = !on_off(ui, !s.import_overview_off);
        });
        #[cfg(windows)]
        row(ui, t!("SmartScreen in Web-Tabs", "SmartScreen in web tabs"), t!("Microsoft prüft aufgerufene Seiten und warnt vor gefährlichen. Gilt für neu geöffnete Tabs.", "Microsoft checks the pages you open and warns about dangerous ones. Applies to newly opened tabs."), &mut |ui| {
            s.web_unchecked = !on_off(ui, !s.web_unchecked);
        });
        row(ui, t!("Vaultwarden mit schwachem Schutz zulassen", "Allow Vaultwarden with weak protection"), t!("Konten auch dann öffnen, wenn der Server das Master-Kennwort nur mit wenigen Runden schützt (unter 100.000).", "Open accounts even if the server protects the master password with only a few rounds (fewer than 100,000)."), &mut |ui| {
            s.weak_vault_ok = on_off(ui, s.weak_vault_ok);
        });
        if crate::updates::HINT_ONLY {
            row(ui, t!("Hinweis auf neue Fassungen", "Notice about new versions"), t!("Fragt einmal am Tag bei GitHub nach der neuesten Fassung. Dabei wird nichts über Sie oder Ihre Hosts gesendet.", "Asks GitHub once a day for the latest version. Nothing about you or your hosts is sent."), &mut |ui| {
                s.update_hint_off = !on_off(ui, !s.update_hint_off);
            });
        }
        if s != self.vault.safety {
            let until_now = self.vault.safety.rdp_password_stays;
            self.vault.safety = s;
            self.dirty = true;
            set(&self.vault.safety);
            if until_now && !self.vault.safety.rdp_password_stays {
                self.sweep_rdp_passwords();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_from_before_keeps_everything_and_a_new_one_starts_careful() {
        assert!(RdpShare::ALL.drives && RdpShare::ALL.usb && RdpShare::ALL.devices);
        let new = Safety::default().rdp_share_new;
        assert!(new.clipboard && new.smartcards && !new.drives && !new.devices && !new.usb);
        // Settings from before this section, and one written by a later version.
        let old: Safety = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Safety::default());
        let part: Safety = serde_json::from_str(r#"{"rdp_share_new":{"drives":true},"spaeter":1}"#).unwrap();
        assert!(part.rdp_share_new.drives && part.rdp_share_new.clipboard && !part.rdp_share_new.usb);
    }

    #[test]
    fn the_host_decides_before_the_setting() {
        let mut s = Safety::default();
        assert_eq!(s.vnc_clipboard(""), VncClipboard::In);
        assert_eq!(s.vnc_clipboard("both"), VncClipboard::Both);
        s.vnc_clipboard = "off".into();
        assert_eq!(s.vnc_clipboard(""), VncClipboard::Off);
        assert_eq!(s.vnc_clipboard("in"), VncClipboard::In);
        assert_eq!(s.vnc_clipboard("unbekannt"), VncClipboard::Off);
    }

    #[test]
    fn an_unproven_rustdesk_session_stops_where_it_could_have_been_proven() {
        let mut s = Safety::default();
        assert_eq!(s.unproven(true), Unproven::Abort);
        assert_eq!(s.unproven(false), Unproven::Ask);
        s.rustdesk_unproven = "allow".into();
        assert_eq!(s.unproven(true), Unproven::Allow);
    }

    #[test]
    fn names_that_are_options_or_carry_more_than_a_name() {
        for good in ["192.0.2.23", "pve", "pve.fritz.box", "fe80::1%en0", "[fe80::1]", "büro-pc", "_gateway"] {
            assert_eq!(trouble_with(good, &["anna", "FIRMA\\anna", "a@example.org", "Max Muster"], ""), None, "{good}");
        }
        for bad in ["-oX=1", "a b", "a\nb", "a;b", "a`b`", "$(b)", "a|b"] {
            assert!(trouble_with(bad, &[], "").is_some(), "{bad}");
            assert!(trouble_with("pve", &[], bad).is_some(), "Sprung-Host {bad}");
        }
        assert_eq!(trouble_with("", &[""], "root@server1:22,backup"), None);
        assert!(trouble_with("pve", &["a\r\nb"], "").is_some());
        assert!(trouble_with("pve", &["-lroot"], "").is_some());
    }
}
