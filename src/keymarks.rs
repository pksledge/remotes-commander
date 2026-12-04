//! Marks on SSH keys that every device follows (schema 8).
//!
//! The sync used to know keys only as "everything any device has": a key deleted on one
//! device came back from the others at the next sync. A mark says what is to become of
//! a key, and it stays – also for a device that was offline for months:
//!
//! - **retired** ("veraltet"): the key is done with. No device takes it in again, every
//!   device removes its copy, it is no longer part of the shared keys. For good.
//! - **local** ("nur auf einem Gerät"): the key belongs to one device (`home`) and
//!   stays there; it isn't shared, and the other devices remove their copy.
//! - **shared**: a "local" taken back.
//!
//! A key is told by the fingerprint of its public part, never by its file name: the
//! same name can stand for another key on another device.

use base64::prelude::{BASE64_STANDARD, BASE64_STANDARD_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

use crate::crypto::KeyFile;

pub const RETIRED: &str = "retired";
pub const LOCAL: &str = "local";
pub const SHARED: &str = "shared";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct KeyMark {
    /// "SHA256:…" as `ssh-keygen -l` shows it.
    pub fingerprint: String,
    /// The key's name where it was marked – for the person, not for matching.
    pub name: String,
    /// `RETIRED`, `LOCAL` or `SHARED`.
    pub state: String,
    /// With `LOCAL`: the id of the device the key stays on.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub home: String,
    /// When it was marked (Unix seconds) and on which device (its name).
    pub at: u64,
    pub by: String,
}

/// What a device does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No mark, or shared again: synced as usual.
    Free,
    /// Done with: not taken in, the copy here is removed.
    Retired,
    /// Belongs to another device: not taken in, the copy here is removed.
    Elsewhere,
    /// Belongs to this device: stays here, isn't given to the others.
    HomeHere,
}

impl Verdict {
    /// The copy on this device goes.
    pub fn removes_here(self) -> bool {
        matches!(self, Verdict::Retired | Verdict::Elsewhere)
    }
}

/// The fingerprint of a public key line ("ssh-ed25519 AAAA… comment"); empty if the
/// line isn't one.
pub fn fingerprint(public: &str) -> String {
    let Some(blob) = public.split_whitespace().nth(1).and_then(|b| BASE64_STANDARD.decode(b).ok()) else {
        return String::new();
    };
    if blob.len() < 16 {
        return String::new();
    }
    format!("SHA256:{}", BASE64_STANDARD_NO_PAD.encode(Sha256::digest(&blob)))
}

/// "SHA256:" and the 43 characters of an unpadded base64 SHA-256.
pub fn valid_fingerprint(s: &str) -> bool {
    s.strip_prefix("SHA256:")
        .is_some_and(|b| b.len() == 43 && b.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'))
}

/// Which of two marks for the same key counts: retired is for good (the first one
/// stays); otherwise the later decision.
fn wins(a: &KeyMark, b: &KeyMark) -> bool {
    match (a.state == RETIRED, b.state == RETIRED) {
        (true, false) => true,
        (false, true) => false,
        (true, true) => (a.at, &a.by) <= (b.at, &b.by),
        (false, false) => (a.at, &a.state, &a.home) >= (b.at, &b.state, &b.home),
    }
}

/// A mark that says something. "Stays on one device" without saying which would take
/// the key from every device, the one it belongs to included: that is no mark.
fn in_force(m: &KeyMark) -> bool {
    m.state == RETIRED || (m.state == LOCAL && !m.home.is_empty())
}

/// Puts a mark in; the list stays sorted by fingerprint, one mark a key.
pub fn set(marks: &mut Vec<KeyMark>, mark: KeyMark) {
    if !valid_fingerprint(&mark.fingerprint) || (mark.state == LOCAL && mark.home.is_empty()) {
        return;
    }
    match marks.iter_mut().find(|m| m.fingerprint == mark.fingerprint) {
        Some(old) => {
            if wins(&mark, old) {
                *old = mark;
            }
        }
        None => marks.push(mark),
    }
    marks.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
}

/// The marks of two devices as one list. No "last synced state" is asked: a mark a
/// device doesn't carry (an older app dropped it, the device was away) is not a
/// decision against it.
pub fn merge(a: &[KeyMark], b: &[KeyMark]) -> Vec<KeyMark> {
    let mut out = Vec::new();
    for m in a.iter().chain(b) {
        set(&mut out, m.clone());
    }
    out
}

pub fn verdict(marks: &[KeyMark], fingerprint: &str, device_id: &str) -> Verdict {
    if fingerprint.is_empty() {
        return Verdict::Free;
    }
    match marks.iter().find(|m| m.fingerprint == fingerprint && in_force(m)) {
        Some(m) if m.state == RETIRED => Verdict::Retired,
        Some(m) if m.home == device_id => Verdict::HomeHere,
        Some(_) => Verdict::Elsewhere,
        None => Verdict::Free,
    }
}

/// The shared keys without the marked ones: a retired key and one that belongs to a
/// single device are not passed on – whoever put them there again.
pub fn shared_only(keys: Vec<KeyFile>, marks: &[KeyMark]) -> Vec<KeyFile> {
    keys.into_iter()
        .filter(|k| {
            let fp = fingerprint(&k.public);
            // A key without its public part can only be told by its name.
            let marked = if fp.is_empty() {
                marks.iter().any(|m| in_force(m) && m.name == k.name)
            } else {
                marks.iter().any(|m| in_force(m) && m.fingerprint == fp)
            };
            !marked
        })
        .collect()
}

/// A pasted list of keys, one a line: the fingerprint, then (optionally) the name.
/// Returns the keys and the lines that are not one.
pub fn parse_list(text: &str) -> (Vec<(String, String)>, Vec<String>) {
    let (mut keys, mut bad) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut parts = line.split_whitespace();
        // `ssh-keygen -l` puts the key length first ("256 SHA256:… comment (ED25519)").
        let fp = parts.find(|p| p.starts_with("SHA256:")).unwrap_or("");
        if valid_fingerprint(fp) {
            let name = parts.next().unwrap_or("").to_string();
            if !keys.iter().any(|(f, _)| f == fp) {
                keys.push((fp.to_string(), name));
            }
        } else {
            bad.push(line.to_string());
        }
    }
    (keys, bad)
}

/// Removes the key pairs in `dir` that are retired or belong to another device.
/// Returns their names. A file goes only when the fingerprint of its `.pub` carries
/// such a mark – never because of its name.
pub fn remove_here(dir: &Path, marks: &[KeyMark], device_id: &str) -> Vec<String> {
    let mut removed = Vec::new();
    if marks.is_empty() {
        return removed;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return removed };
    for e in rd.flatten() {
        let public = e.path();
        if public.extension().and_then(|x| x.to_str()) != Some("pub") || !public.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&public) else { continue };
        let v = verdict(marks, &fingerprint(&text), device_id);
        // A device that doesn't know who it is (the sync isn't set up) can't tell
        // whether a key that stays on one device stays on this one: it keeps it.
        if !v.removes_here() || (v == Verdict::Elsewhere && device_id.is_empty()) {
            continue;
        }
        let private = public.with_extension("");
        // The private part first: if that fails, the pair stays whole and is tried again.
        if private.is_file() && std::fs::remove_file(&private).is_err() {
            continue;
        }
        let _ = std::fs::remove_file(&public);
        removed.push(private.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    }
    removed.sort();
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two real public keys (made for this test, used nowhere).
    const KEY_A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl test-a";
    const KEY_B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJ0mN4yX3V0c0n8nO1cQdWvG1b2yq0v0rJmM0pVwq1Zk test-b";

    fn mark(fp: &str, state: &str, home: &str, at: u64) -> KeyMark {
        KeyMark { fingerprint: fp.into(), name: "k".into(), state: state.into(), home: home.into(), at, by: "PC".into() }
    }

    #[test]
    fn the_fingerprint_is_the_one_ssh_keygen_shows() {
        let fp = fingerprint(KEY_A);
        // What `ssh-keygen -lf` prints for these two keys.
        assert_eq!(fp, "SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU");
        assert_eq!(fingerprint(KEY_B), "SHA256:1xw/BbcjFTtXHB65NOcRomaThdqMQ1ddV/NPshgMVDg");
        assert!(valid_fingerprint(&fp), "{fp}");
        // The comment and blanks around don't change it; another key does.
        assert_eq!(fingerprint("  ssh-ed25519   AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n"), fp);
        assert_ne!(fingerprint(KEY_B), fp);
        assert_eq!(fingerprint(""), "");
        assert_eq!(fingerprint("ssh-ed25519"), "");
        assert_eq!(fingerprint("kein schlüssel hier"), "");
        assert!(!valid_fingerprint("SHA256:kurz"));
        assert!(!valid_fingerprint("MD5:aa:bb"));
    }

    #[test]
    fn retired_is_for_good_whatever_comes_later_or_from_where() {
        let fp = fingerprint(KEY_A);
        let retired = mark(&fp, RETIRED, "", 100);
        // A device that was away shares it again later, another keeps it for itself: no.
        for other in [mark(&fp, SHARED, "", 900), mark(&fp, LOCAL, "ipad", 900), mark(&fp, RETIRED, "", 500)] {
            assert_eq!(merge(&[retired.clone()], &[other.clone()]), vec![retired.clone()]);
            assert_eq!(merge(&[other], &[retired.clone()]), vec![retired.clone()], "either way round");
        }
        // A device that carries no mark at all (older app, long offline) doesn't lift it.
        assert_eq!(merge(&[retired.clone()], &[]), vec![retired.clone()]);
        assert_eq!(merge(&[], &[retired.clone()]), vec![retired]);
    }

    #[test]
    fn local_and_shared_follow_the_later_decision() {
        let fp = fingerprint(KEY_A);
        let kept = mark(&fp, LOCAL, "pc", 100);
        let again = mark(&fp, SHARED, "", 200);
        assert_eq!(merge(&[kept.clone()], &[again.clone()]), vec![again.clone()]);
        assert_eq!(merge(&[again.clone()], &[kept.clone()]), vec![again.clone()]);
        let later = mark(&fp, LOCAL, "pc", 300);
        assert_eq!(merge(&[again], &[later.clone()]), vec![later]);
        // Marks of different keys stand side by side, in a fixed order.
        let other = mark(&fingerprint(KEY_B), RETIRED, "", 50);
        let both = merge(&[kept.clone()], &[other.clone()]);
        assert_eq!(both.len(), 2);
        assert_eq!(both, merge(&[other], &[kept]));
        // Ordered by the bytes of the fingerprint ("+" before "1"), as the iOS app does.
        assert_eq!(both.iter().map(|m| m.fingerprint.as_str()).collect::<Vec<_>>(), vec![fp.as_str(), fingerprint(KEY_B).as_str()]);
        // Decided at the same moment on two devices: one winner, the same everywhere
        // (the cases of werkzeuge/keymarks-harness for the iOS app).
        let (tie_a, tie_b) = (mark(&fp, LOCAL, "ipad", 100), mark(&fp, LOCAL, "pc", 100));
        assert_eq!(merge(&[tie_a.clone()], &[tie_b.clone()]), vec![tie_b.clone()]);
        assert_eq!(merge(&[tie_b.clone()], &[tie_a.clone()]), vec![tie_b]);
        let tie_c = mark(&fp, SHARED, "", 100);
        assert_eq!(merge(&[tie_a.clone()], &[tie_c.clone()]), vec![tie_c.clone()]);
        assert_eq!(merge(&[tie_c.clone()], &[tie_a]), vec![tie_c]);
    }

    #[test]
    fn what_a_device_does_with_a_key() {
        let (a, b) = (fingerprint(KEY_A), fingerprint(KEY_B));
        let marks = vec![mark(&a, RETIRED, "", 1), mark(&b, LOCAL, "pc", 1)];
        assert_eq!(verdict(&marks, &a, "pc"), Verdict::Retired);
        assert_eq!(verdict(&marks, &a, "ipad"), Verdict::Retired);
        assert_eq!(verdict(&marks, &b, "pc"), Verdict::HomeHere);
        assert_eq!(verdict(&marks, &b, "ipad"), Verdict::Elsewhere);
        // A device that doesn't know who it is never counts as the key's home.
        assert_eq!(verdict(&marks, &b, ""), Verdict::Elsewhere);
        // "Stays on one device" without the device is no mark: it would take the key
        // from all of them. It isn't taken in, and one that got in says nothing.
        let mut list = Vec::new();
        set(&mut list, mark(&b, LOCAL, "", 5));
        assert!(list.is_empty());
        let broken = vec![mark(&b, LOCAL, "", 5)];
        assert_eq!(verdict(&broken, &b, "pc"), Verdict::Free);
        assert_eq!(verdict(&broken, &b, ""), Verdict::Free);
        assert_eq!(shared_only(vec![KeyFile { name: "gut".into(), private: "P".into(), public: KEY_B.into() }], &broken).len(), 1);
        assert_eq!(verdict(&marks, "SHA256:unbekannt", "pc"), Verdict::Free);
        assert_eq!(verdict(&marks, "", "pc"), Verdict::Free);
        assert_eq!(verdict(&[mark(&a, SHARED, "", 1)], &a, "pc"), Verdict::Free);
        assert!(Verdict::Retired.removes_here() && Verdict::Elsewhere.removes_here());
        assert!(!Verdict::HomeHere.removes_here() && !Verdict::Free.removes_here());
    }

    #[test]
    fn marked_keys_leave_the_shared_keys_whoever_put_them_back() {
        let key = |name: &str, public: &str| KeyFile { name: name.into(), private: "P".into(), public: public.into() };
        let marks = vec![mark(&fingerprint(KEY_A), RETIRED, "", 1)];
        // The same key under another name on another device: the fingerprint tells.
        let keys = vec![key("alt", KEY_A), key("alt_import", KEY_A), key("gut", KEY_B)];
        let left = shared_only(keys, &marks);
        assert_eq!(left.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), vec!["gut"]);
        // One that belongs to a single device isn't passed on either; shared again is.
        let local = vec![mark(&fingerprint(KEY_B), LOCAL, "pc", 1)];
        assert!(shared_only(vec![key("gut", KEY_B)], &local).is_empty());
        let again = vec![mark(&fingerprint(KEY_B), SHARED, "", 2)];
        assert_eq!(shared_only(vec![key("gut", KEY_B)], &again).len(), 1);
        // Without its public part a key is told by the name of the mark.
        let mut named = mark(&fingerprint(KEY_A), RETIRED, "", 1);
        named.name = "alt".into();
        let left = shared_only(vec![key("alt", ""), key("anders", "")], &[named]);
        assert_eq!(left.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), vec!["anders"]);
    }

    #[test]
    fn a_pasted_list_gives_fingerprints_and_names() {
        let fp = fingerprint(KEY_A);
        let fp2 = fingerprint(KEY_B);
        let text = format!("{fp} id_alt\n\n  256 {fp2} kommentar (ED25519)\n{fp} doppelt\nunsinn\nSHA256:zu-kurz name\n");
        let (keys, bad) = parse_list(&text);
        assert_eq!(keys, vec![(fp, "id_alt".to_string()), (fp2, "kommentar".to_string())]);
        assert_eq!(bad, vec!["unsinn".to_string(), "SHA256:zu-kurz name".to_string()]);
    }

    #[test]
    fn only_marked_pairs_leave_the_folder() {
        let dir = std::env::temp_dir().join(format!("rc-keymarks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, public: &str| {
            std::fs::write(dir.join(name), "PRIVAT").unwrap();
            std::fs::write(dir.join(format!("{name}.pub")), format!("{public}\n")).unwrap();
        };
        put("id_alt", KEY_A);
        put("id_gut", KEY_B);
        // Same name as a retired key's mark, but another key: stays.
        std::fs::write(dir.join("config"), "Host x").unwrap();
        std::fs::write(dir.join("known_hosts"), "x ssh-ed25519 AAAA").unwrap();
        let mut retired = mark(&fingerprint(KEY_A), RETIRED, "", 1);
        retired.name = "id_gut".into();

        assert!(remove_here(&dir, &[], "pc").is_empty(), "no marks, nothing goes");
        assert_eq!(remove_here(&dir, &[retired.clone()], "pc"), vec!["id_alt".to_string()]);
        assert!(!dir.join("id_alt").exists() && !dir.join("id_alt.pub").exists());
        assert!(dir.join("id_gut").exists() && dir.join("id_gut.pub").exists(), "the name of a mark never decides");
        assert!(dir.join("config").exists() && dir.join("known_hosts").exists());
        assert!(remove_here(&dir, &[retired], "pc").is_empty(), "nothing left to remove");

        // A key that belongs to this device stays; on another device it goes.
        let home = mark(&fingerprint(KEY_B), LOCAL, "pc", 1);
        assert!(remove_here(&dir, &[home.clone()], "pc").is_empty());
        assert!(dir.join("id_gut").exists());
        // A device without an id can't know whether it is the home: the key stays.
        assert!(remove_here(&dir, &[home.clone()], "").is_empty());
        assert!(dir.join("id_gut").exists());
        assert_eq!(remove_here(&dir, &[home], "ipad"), vec!["id_gut".to_string()]);
        assert!(!dir.join("id_gut").exists() && !dir.join("id_gut.pub").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
