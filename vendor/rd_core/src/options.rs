//! The per-session settings of the RustDesk remote window, with the names,
//! defaults and limits RustDesk uses (1.5.3, libs/hbb_common/src/config.rs:
//! `UserDefaultConfig::get` and `keys`). Saved as `key = value` lines.

use crate::proto::Writer;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// One of these values; the first is the default.
    Choice(&'static [&'static str]),
    /// A number between min and max.
    Range { min: f64, max: f64 },
    /// On or off.
    Toggle,
}

#[derive(Clone, Copy, Debug)]
pub struct OptDef {
    pub key: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub kind: Kind,
    pub default: &'static str,
    /// Whether this version acts on it (otherwise it is only kept).
    pub works: bool,
}

pub const GROUP_DISPLAY: &str = "Anzeige";
pub const GROUP_QUALITY: &str = "Bildqualität";
pub const GROUP_INPUT: &str = "Maus und Tastatur";
pub const GROUP_SESSION: &str = "Sitzung";

pub const DEFS: &[OptDef] = &[
    OptDef { key: "view_style", label: "Ansicht", group: GROUP_DISPLAY, kind: Kind::Choice(&["original", "adaptive"]), default: "original", works: true },
    OptDef { key: "scroll_style", label: "Bildlauf", group: GROUP_DISPLAY, kind: Kind::Choice(&["scrollauto", "scrolledge", "scrollbar"]), default: "scrollauto", works: true },
    OptDef { key: "edge-scroll-edge-thickness", label: "Randbreite für Bildlauf am Rand", group: GROUP_DISPLAY, kind: Kind::Range { min: 20.0, max: 150.0 }, default: "100", works: false },
    OptDef { key: "show_remote_cursor", label: "Entfernten Cursor anzeigen", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "zoom-cursor", label: "Cursor mitskalieren", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "follow_remote_cursor", label: "Entferntem Cursor folgen", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "follow_remote_window", label: "Entferntem Fenster folgen", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "displays_as_individual_windows", label: "Bildschirme in eigenen Fenstern", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "show_quality_monitor", label: "Qualitätsüberwachung anzeigen", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "collapse_toolbar", label: "Werkzeugleiste einklappen", group: GROUP_DISPLAY, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "image_quality", label: "Bildqualität", group: GROUP_QUALITY, kind: Kind::Choice(&["balanced", "best", "low", "custom"]), default: "balanced", works: true },
    OptDef { key: "custom_image_quality", label: "Eigene Bildqualität", group: GROUP_QUALITY, kind: Kind::Range { min: 10.0, max: 4095.0 }, default: "50", works: true },
    OptDef { key: "custom-fps", label: "Bilder pro Sekunde", group: GROUP_QUALITY, kind: Kind::Range { min: 5.0, max: 120.0 }, default: "30", works: true },
    OptDef { key: "codec-preference", label: "Bevorzugter Codec", group: GROUP_QUALITY, kind: Kind::Choice(&["auto", "vp8", "vp9", "av1", "h264", "h265"]), default: "auto", works: true },
    OptDef { key: "i444", label: "Echte Farben (4:4:4)", group: GROUP_QUALITY, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "keyboard_mode", label: "Tastaturmodus", group: GROUP_INPUT, kind: Kind::Choice(&["legacy", "map", "translate"]), default: "legacy", works: true },
    OptDef { key: "view_only", label: "Nur ansehen", group: GROUP_INPUT, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "swap-left-right-mouse", label: "Linke und rechte Maustaste tauschen", group: GROUP_INPUT, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "reverse_mouse_wheel", label: "Mausrad umkehren", group: GROUP_INPUT, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "trackpad-speed", label: "Trackpad-Geschwindigkeit (%)", group: GROUP_INPUT, kind: Kind::Range { min: 10.0, max: 1000.0 }, default: "100", works: true },
    OptDef { key: "allow_swap_key", label: "Strg und Befehlstaste tauschen", group: GROUP_INPUT, kind: Kind::Toggle, default: "N", works: false },
    OptDef { key: "disable_clipboard", label: "Zwischenablage deaktivieren", group: GROUP_SESSION, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "enable-file-copy-paste", label: "Dateien kopieren und einfügen", group: GROUP_SESSION, kind: Kind::Toggle, default: "Y", works: false },
    OptDef { key: "disable_audio", label: "Ton stummschalten", group: GROUP_SESSION, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "lock_after_session_end", label: "Nach Sitzungsende sperren", group: GROUP_SESSION, kind: Kind::Toggle, default: "N", works: true },
    OptDef { key: "privacy_mode", label: "Datenschutzmodus", group: GROUP_SESSION, kind: Kind::Toggle, default: "N", works: true },
];

pub fn def(key: &str) -> Option<&'static OptDef> {
    DEFS.iter().find(|d| d.key == key)
}

/// Plain words for the choice values.
pub fn value_label(v: &str) -> &str {
    match v {
        "original" => "Originalgröße",
        "adaptive" => "Fenster anpassen",
        "scrollauto" => "Automatisch",
        "scrolledge" => "Am Rand",
        "scrollbar" => "Bildlaufleiste",
        "balanced" => "Ausgewogen",
        "best" => "Beste Bildqualität",
        "low" => "Schnellste Reaktion",
        "custom" => "Benutzerdefiniert",
        "auto" => "Automatisch",
        "legacy" => "Klassisch",
        "map" => "Tasten übertragen",
        "translate" => "Übersetzen",
        other => other,
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionOptions {
    values: BTreeMap<String, String>,
}

impl SessionOptions {
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map(String::as_str).or(def(key).map(|d| d.default)).unwrap_or("")
    }

    /// Sets a value, keeping it inside RustDesk's limits.
    pub fn set(&mut self, key: &str, value: &str) {
        let Some(d) = def(key) else { return };
        let v = match d.kind {
            Kind::Choice(list) => list.iter().find(|x| **x == value).map(|x| x.to_string()),
            Kind::Range { min, max } => value.trim().parse::<f64>().ok().map(|n| format!("{}", n.clamp(min, max).round())),
            Kind::Toggle => Some(if matches!(value, "Y" | "true" | "1") { "Y" } else { "N" }.to_string()),
        };
        match v {
            Some(v) if v == d.default => {
                self.values.remove(key);
            }
            Some(v) => {
                self.values.insert(key.to_string(), v);
            }
            None => {}
        }
    }

    pub fn on(&self, key: &str) -> bool {
        self.get(key) == "Y"
    }

    pub fn num(&self, key: &str) -> f64 {
        self.get(key).parse().unwrap_or(0.0)
    }

    pub fn path() -> Option<PathBuf> {
        crate::config::app_data_dir().map(|d| d.join("session-options.txt"))
    }

    pub fn load() -> Self {
        let mut o = Self::default();
        if let Some(text) = Self::path().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    o.set(k.trim(), v.trim());
                }
            }
        }
        o
    }

    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let text: String = self.values.iter().map(|(k, v)| format!("{k} = {v}\n")).collect();
            let _ = std::fs::write(p, text);
        }
    }

    /// The OptionMessage the host receives with the login and on changes.
    /// BoolOption: 1 = no, 2 = yes. ImageQuality: 2 low, 3 balanced, 4 best.
    pub fn option_message(&self, can_vp8: bool, can_vp9: bool) -> Writer {
        let yes_no = |b: bool| if b { 2 } else { 1 };
        let mut w = Writer::new();
        match self.get("image_quality") {
            "best" => w.uint(1, 4),
            "low" => w.uint(1, 2),
            "custom" => w.uint(6, (self.num("custom_image_quality") as u64) << 8),
            _ => w.uint(1, 3),
        };
        w.uint(2, yes_no(self.on("lock_after_session_end")))
            .uint(3, yes_no(self.on("show_remote_cursor")))
            .uint(4, yes_no(self.on("privacy_mode")))
            .uint(7, yes_no(self.on("disable_audio")))
            .uint(8, yes_no(self.on("disable_clipboard")));
        // SupportedDecoding: ability_vp9 = 1, prefer = 4, ability_vp8 = 5.
        let prefer = match self.get("codec-preference") {
            "vp9" => 1,
            "h264" => 2,
            "h265" => 3,
            "vp8" => 4,
            "av1" => 5,
            _ => 0,
        };
        let mut dec = Writer::new();
        dec.uint(1, can_vp9 as u64).uint(4, prefer).uint(5, can_vp8 as u64);
        w.always_bytes(10, &dec.buf);
        w.uint(11, self.num("custom-fps") as u64);
        if self.on("view_only") {
            w.uint(12, 2);
        }
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_defaults() {
        let mut o = SessionOptions::default();
        assert_eq!(o.get("image_quality"), "balanced");
        assert_eq!(o.num("custom-fps"), 30.0);
        o.set("custom-fps", "500");
        assert_eq!(o.num("custom-fps"), 120.0);
        o.set("view_style", "nonsense");
        assert_eq!(o.get("view_style"), "original");
        o.set("view_only", "true");
        assert!(o.on("view_only"));
    }
}
