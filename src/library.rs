//! The built-in snippet library: common Linux server commands, by category.
//! Always available next to the person's own snippets; nothing here runs on its own.

/// (category, name, command)
pub const LIBRARY: &[(&str, &str, &str)] = &[
    // System
    ("System", "Systeminfo", "uname -a && cat /etc/os-release"),
    ("System", "Laufzeit und Last", "uptime"),
    ("System", "Arbeitsspeicher", "free -h"),
    ("System", "CPU-Info", "lscpu"),
    ("System", "Hostname", "hostnamectl"),
    ("System", "Uhrzeit und Zeitzone", "timedatectl"),
    ("System", "Angemeldete Benutzer", "who"),
    ("System", "Letzte Anmeldungen", "last -n 20"),
    ("System", "Kernel-Meldungen", "dmesg -T | tail -n 50"),
    ("System", "Neu starten", "sudo reboot"),
    ("System", "Herunterfahren", "sudo shutdown -h now"),
    // Speicher & Dateien
    ("Speicher & Dateien", "Speicherplatz", "df -h"),
    ("Speicher & Dateien", "Größte Ordner hier", "du -h --max-depth=1 . | sort -hr | head -n 20"),
    ("Speicher & Dateien", "Größte Dateien", "find / -xdev -type f -size +100M -exec ls -lh {} + 2>/dev/null | sort -k5 -hr | head -n 20"),
    ("Speicher & Dateien", "Laufwerke", "lsblk -f"),
    ("Speicher & Dateien", "Eingehängte Laufwerke", "findmnt -D"),
    ("Speicher & Dateien", "Dateien ausführlich auflisten", "ls -lah"),
    ("Speicher & Dateien", "Zuletzt geänderte Dateien", "find . -type f -mmin -60 -printf '%TY-%Tm-%Td %TH:%TM  %p\\n' | sort -r | head -n 30"),
    ("Speicher & Dateien", "Inodes", "df -i"),
    // Prozesse
    ("Prozesse", "Prozessmonitor", "htop || top"),
    ("Prozesse", "Größte CPU-Verbraucher", "ps aux --sort=-%cpu | head -n 15"),
    ("Prozesse", "Größte Speicherverbraucher", "ps aux --sort=-%mem | head -n 15"),
    ("Prozesse", "Prozess suchen", "ps aux | grep -i NAME"),
    ("Prozesse", "Prozessbaum", "ps -ejH"),
    // Netzwerk
    ("Netzwerk", "IP-Adressen", "ip -br addr"),
    ("Netzwerk", "Routen", "ip route"),
    ("Netzwerk", "Offene Ports", "sudo ss -tulpn"),
    ("Netzwerk", "Verbindungen", "ss -tunap | head -n 40"),
    ("Netzwerk", "Internet prüfen", "ping -c 4 1.1.1.1"),
    ("Netzwerk", "DNS prüfen", "getent hosts example.com"),
    ("Netzwerk", "Öffentliche IP", "curl -s https://ifconfig.me; echo"),
    ("Netzwerk", "DNS-Server", "resolvectl status || cat /etc/resolv.conf"),
    ("Netzwerk", "Firewall-Status", "sudo ufw status verbose || sudo nft list ruleset"),
    // Dienste & Logs
    ("Dienste & Logs", "Laufende Dienste", "systemctl list-units --type=service --state=running"),
    ("Dienste & Logs", "Fehlgeschlagene Dienste", "systemctl --failed"),
    ("Dienste & Logs", "Dienst-Status", "systemctl status DIENST"),
    ("Dienste & Logs", "Dienst neu starten", "sudo systemctl restart DIENST"),
    ("Dienste & Logs", "Log eines Dienstes", "journalctl -u DIENST -n 100 --no-pager"),
    ("Dienste & Logs", "Log live mitlesen", "journalctl -f"),
    ("Dienste & Logs", "Fehler seit dem Start", "journalctl -b -p err --no-pager"),
    ("Dienste & Logs", "Syslog ansehen", "sudo tail -n 100 /var/log/syslog"),
    ("Dienste & Logs", "Geplante Aufgaben", "crontab -l; systemctl list-timers"),
    // Pakete
    ("Pakete (apt)", "Paketlisten aktualisieren", "sudo apt update"),
    ("Pakete (apt)", "System aktualisieren", "sudo apt update && sudo apt upgrade -y"),
    ("Pakete (apt)", "Verfügbare Updates", "apt list --upgradable"),
    ("Pakete (apt)", "Paket installieren", "sudo apt install PAKET"),
    ("Pakete (apt)", "Paket suchen", "apt search PAKET"),
    ("Pakete (apt)", "Aufräumen", "sudo apt autoremove -y && sudo apt clean"),
    ("Pakete (apt)", "Neustart nötig?", "[ -f /var/run/reboot-required ] && echo 'Neustart nötig' || echo 'Kein Neustart nötig'"),
    // Docker
    ("Docker", "Laufende Container", "docker ps"),
    ("Docker", "Alle Container", "docker ps -a"),
    ("Docker", "Ressourcen je Container", "docker stats --no-stream"),
    ("Docker", "Container-Log", "docker logs --tail 100 -f CONTAINER"),
    ("Docker", "Shell im Container", "docker exec -it CONTAINER sh"),
    ("Docker", "Container neu starten", "docker restart CONTAINER"),
    ("Docker", "Images", "docker images"),
    ("Docker", "Speicherverbrauch", "docker system df"),
    ("Docker", "Ungenutztes aufräumen", "docker system prune"),
    ("Docker", "Netzwerke", "docker network ls"),
    ("Docker", "Volumes", "docker volume ls"),
    // Docker Compose
    ("Docker Compose", "Stack starten", "docker compose up -d"),
    ("Docker Compose", "Stack stoppen", "docker compose down"),
    ("Docker Compose", "Stack-Status", "docker compose ps"),
    ("Docker Compose", "Stack-Logs", "docker compose logs -f --tail 100"),
    ("Docker Compose", "Images aktualisieren", "docker compose pull && docker compose up -d"),
    ("Docker Compose", "Stack neu starten", "docker compose restart"),
    // Proxmox
    ("Proxmox", "Versionen", "pveversion -v"),
    ("Proxmox", "VMs", "qm list"),
    ("Proxmox", "Container", "pct list"),
    ("Proxmox", "Speicher", "pvesm status"),
    ("Proxmox", "Cluster-Status", "pvecm status"),
    ("Proxmox", "Knoten-Ressourcen", "pvesh get /nodes/$(hostname)/status"),
    ("Proxmox", "Container betreten", "pct enter ID"),
    ("Proxmox", "VM starten", "qm start ID"),
    ("Proxmox", "VM herunterfahren", "qm shutdown ID"),
    ("Proxmox", "Laufende Aufgaben", "pvesh get /cluster/tasks --noborder | head -n 25"),
    ("Proxmox", "ZFS-Pools", "zpool status"),
    // Git
    ("Git", "Status", "git status"),
    ("Git", "Letzte Änderungen", "git log --oneline -n 20"),
    ("Git", "Aktualisieren", "git pull"),
    ("Git", "Zweige", "git branch -a"),
    ("Git", "Unterschiede", "git diff"),
    // Benutzer & Rechte
    ("Benutzer & Rechte", "Wer bin ich", "id"),
    ("Benutzer & Rechte", "Benutzer anlegen", "sudo adduser NAME"),
    ("Benutzer & Rechte", "Zu sudo hinzufügen", "sudo usermod -aG sudo NAME"),
    ("Benutzer & Rechte", "Kennwort ändern", "passwd"),
    ("Benutzer & Rechte", "Rechte ansehen", "stat DATEI"),
    ("Benutzer & Rechte", "Besitzer ändern", "sudo chown -R BENUTZER:GRUPPE PFAD"),
    // SSH
    ("SSH", "Autorisierte Schlüssel", "cat ~/.ssh/authorized_keys"),
    ("SSH", "ED25519-Schlüssel von sshid.io eintragen", "[ -n '{{sshid-Name}}' ] && mkdir -p ~/.ssh && chmod 700 ~/.ssh && curl -fs https://sshid.io/{{sshid-Name}}/ED25519 >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys"),
    ("SSH", "SSH-Dienst neu starten", "sudo systemctl restart ssh"),
    ("SSH", "SSH-Konfiguration prüfen", "sudo sshd -t && echo OK"),
    ("SSH", "Fehlgeschlagene Anmeldungen", "sudo journalctl -u ssh --no-pager | grep -i 'failed' | tail -n 30"),
    // Archive
    ("Archive", "Ordner packen", "tar -czf archiv.tar.gz ORDNER"),
    ("Archive", "Archiv entpacken", "tar -xzf archiv.tar.gz"),
    ("Archive", "Archiv-Inhalt ansehen", "tar -tzf archiv.tar.gz"),
    ("Archive", "ZIP entpacken", "unzip DATEI.zip"),
];

/// The categories in library order.
pub fn categories() -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for (c, _, _) in LIBRARY {
        if !out.contains(c) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::LIBRARY;

    /// The snippet that fetches a key by account name puts that key on servers: a build for
    /// others must ask for the name, never bring one along, and stop when it is left empty.
    #[test]
    fn the_key_snippet_brings_no_foreign_account() {
        let (_, _, cmd) = LIBRARY.iter().find(|e| e.2.contains("https://sshid.io/")).expect("key snippet");
        let asked = crate::model::placeholders(cmd);
        let filled = crate::model::fill_placeholders(cmd, &[("sshid-Name".into(), "mein-konto".into())]);
        assert!(asked.len() <= 1 && !filled.contains("{{"), "{filled}");
        assert_eq!(asked, ["sshid-Name"], "{cmd}");
        assert!(filled.contains(".io/mein-konto/ED25519 "), "{filled}");
        assert!(cmd.starts_with("[ -n '{{sshid-Name}}' ] && "), "{cmd}");
    }
}
