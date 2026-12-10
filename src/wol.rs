//! Wake-on-LAN: wakes a switched-off machine by its network card's address (MAC).
//!
//! The "magic packet" is six bytes 0xFF followed by the MAC sixteen times, sent as a
//! UDP broadcast. It only reaches machines in the same network segment, and the machine
//! must have waking over the network switched on (BIOS/UEFI and network card).

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

/// Reads a MAC address in any usual spelling: `aa:bb:cc:dd:ee:ff`, `AA-BB-CC-DD-EE-FF`,
/// `aabb.ccdd.eeff` or twelve hex digits.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let others = text.chars().filter(|c| !c.is_ascii_hexdigit()).all(|c| matches!(c, ':' | '-' | '.' | ' '));
    if hex.len() != 12 || !others {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, b) in mac.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    // All zeros and the broadcast address are not a card's address.
    (mac != [0; 6] && mac != [0xff; 6]).then_some(mac)
}

/// The usual spelling: `aa:bb:cc:dd:ee:ff`.
pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

pub fn magic_packet(mac: &[u8; 6]) -> Vec<u8> {
    let mut p = vec![0xffu8; 6];
    for _ in 0..16 {
        p.extend_from_slice(mac);
    }
    p
}

/// The address of this computer's network card that leads to `target`, so the packet
/// leaves through the right one (a PC often has several: LAN, VPN, virtual switches).
fn local_side(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    s.connect((target, 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(a) if !a.is_unspecified() => Some(a),
        _ => None,
    }
}

/// Sends the magic packet. `address` is the machine's usual address (name or IP); it
/// only picks the network the packet goes into. Returns where it was sent.
pub fn wake(mac_text: &str, address: &str) -> Result<String, String> {
    let mac = parse_mac(mac_text).ok_or(t!("Die MAC-Adresse ist nicht lesbar (erwartet z. B. aa:bb:cc:dd:ee:ff).", "The MAC address is not readable (expected e.g. aa:bb:cc:dd:ee:ff)."))?;
    let packet = magic_packet(&mac);
    let target: Option<Ipv4Addr> = resolve_v4(address);
    let local = target.and_then(local_side);
    let socket = UdpSocket::bind((local.unwrap_or(Ipv4Addr::UNSPECIFIED), 0)).map_err(|e| tf!("Kein Netzwerkzugang: {e}", "No network access: {e}"))?;
    socket.set_broadcast(true).map_err(|e| e.to_string())?;
    // The whole segment (255.255.255.255) and the machine's own /24, on the two ports
    // network cards listen on. Sent three times: a single UDP packet may get lost.
    let mut targets = vec![Ipv4Addr::BROADCAST];
    if let Some(t) = target {
        let o = t.octets();
        targets.push(Ipv4Addr::new(o[0], o[1], o[2], 255));
    }
    let mut sent = 0;
    let mut last_error = String::new();
    for _ in 0..3 {
        for t in &targets {
            for port in [9u16, 7] {
                match socket.send_to(&packet, SocketAddr::from((*t, port))) {
                    Ok(_) => sent += 1,
                    Err(e) => last_error = e.to_string(),
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    if sent == 0 {
        return Err(tf!("Das Weckpaket konnte nicht gesendet werden: {last_error}", "The wake packet could not be sent: {last_error}"));
    }
    Ok(match local {
        Some(l) => tf!("Weckpaket an {} gesendet (über {l})", "Wake packet sent to {} (via {l})", format_mac(&mac)),
        None => tf!("Weckpaket an {} gesendet", "Wake packet sent to {}", format_mac(&mac)),
    })
}

fn resolve_v4(address: &str) -> Option<Ipv4Addr> {
    use std::net::ToSocketAddrs;
    let a = crate::reach::real_address(address);
    if let Ok(ip) = a.parse::<Ipv4Addr>() {
        return Some(ip);
    }
    (a.as_str(), 9).to_socket_addrs().ok()?.find_map(|s| match s.ip() {
        IpAddr::V4(v) => Some(v),
        _ => None,
    })
}

/// Looks the MAC of a machine up in this computer's neighbour table (`arp -a`). Works
/// while the machine is switched on and in the same network; it is pinged once first so
/// the table has it.
pub fn lookup_mac(address: &str) -> Result<String, String> {
    let ip = resolve_v4(address).ok_or(t!("Die Adresse des Hosts lässt sich nicht auflösen.", "The host's address cannot be resolved."))?;
    // One knock so the system learns the neighbour (any port; the answer doesn't matter).
    let _ = std::net::TcpStream::connect_timeout(&SocketAddr::from((ip, 445)), std::time::Duration::from_millis(400));
    let mut cmd = std::process::Command::new("arp");
    cmd.arg("-a").arg(ip.to_string());
    crate::app::hidden(&mut cmd);
    let out = cmd.output().map_err(|e| tf!("arp konnte nicht gestartet werden: {e}", "arp could not be started: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    mac_from_arp(&text, ip).ok_or_else(|| {
        t!("Nicht gefunden. Das geht nur, solange der Rechner eingeschaltet ist und im selben Netz steht (nicht über VPN oder Router hinweg).", "Not found. This only works while the computer is on and on the same network (not across VPN or routers).").to_string()
    })
}

/// Picks the MAC that stands in the line with `ip` (Windows: `198.51.100.85  aa-bb-…  dynamisch`,
/// macOS/Linux: `? (198.51.100.85) at aa:bb:… on en0`).
fn mac_from_arp(text: &str, ip: Ipv4Addr) -> Option<String> {
    let needle = ip.to_string();
    for line in text.lines() {
        let has_ip = line.split(|c: char| c.is_whitespace() || c == '(' || c == ')').any(|w| w == needle);
        if !has_ip {
            continue;
        }
        for word in line.split_whitespace() {
            let parts: Vec<&str> = word.split(['-', ':']).collect();
            if parts.len() == 6 && parts.iter().all(|p| !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_hexdigit())) {
                // macOS drops leading zeros ("a:b:c:…"): pad them back.
                let padded: Vec<String> = parts.iter().map(|p| format!("{p:0>2}")).collect();
                if let Some(mac) = parse_mac(&padded.join(":")) {
                    return Some(format_mac(&mac));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_spellings() {
        let want = Some([0xaa, 0xbb, 0xcc, 0x0d, 0xee, 0xff]);
        for t in ["aa:bb:cc:0d:ee:ff", "AA-BB-CC-0D-EE-FF", "aabb.cc0d.eeff", "AABBCC0DEEFF", " aa bb cc 0d ee ff "] {
            assert_eq!(parse_mac(t), want, "{t}");
        }
        for t in ["", "aa:bb:cc:dd:ee", "aa:bb:cc:dd:ee:ff:00", "zz:bb:cc:dd:ee:ff", "00:00:00:00:00:00", "ff-ff-ff-ff-ff-ff", "198.51.100.85"] {
            assert_eq!(parse_mac(t), None, "{t}");
        }
        assert_eq!(format_mac(&want.unwrap()), "aa:bb:cc:0d:ee:ff");
    }

    #[test]
    fn the_packet_is_six_ff_and_the_mac_sixteen_times() {
        let mac = [1, 2, 3, 4, 5, 6];
        let p = magic_packet(&mac);
        assert_eq!(p.len(), 102);
        assert!(p[..6].iter().all(|b| *b == 0xff));
        assert!(p[6..].chunks(6).all(|c| c == mac));
    }

    #[test]
    fn arp_tables_of_windows_and_mac() {
        let ip: Ipv4Addr = "198.51.100.85".parse().unwrap();
        let win = "\r\nSchnittstelle: 198.51.100.71 --- 0x12\r\n  Internetadresse       Physische Adresse     Typ\r\n  198.51.100.85          bc-24-11-0a-0b-0c     dynamisch\r\n  198.51.100.108           11-22-33-44-55-66     dynamisch\r\n";
        assert_eq!(mac_from_arp(win, ip).as_deref(), Some("bc:24:11:0a:0b:0c"));
        let mac = "? (198.51.100.85) at bc:24:11:a:b:c on en0 ifscope [ethernet]\n";
        assert_eq!(mac_from_arp(mac, ip).as_deref(), Some("bc:24:11:0a:0b:0c"));
        // The interface's own line and unfinished entries don't count.
        assert_eq!(mac_from_arp("? (198.51.100.85) at (incomplete) on en0\n", ip), None);
        assert_eq!(mac_from_arp(win, "198.51.100.109".parse().unwrap()), None);
    }
}
