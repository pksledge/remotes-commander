import Foundation

// The maintenance look of "Alle prüfen" and "Verbindung prüfen": how full a server's
// disks are, how many updates are waiting, and whether it wants a restart. It only
// looks: no package lists are fetched, nothing is installed, no root is needed. The same
// scripts, rules and words as src/upkeep.rs in the Windows/Mac app – a test there
// compares the scripts below with src/upkeep.sh and src/upkeep.ps1. Nothing but text and
// rules in here (werkzeuge/zeiger-harness); asking the host: SSHRun.swift.

struct Upkeep: Equatable, Sendable {
    struct Disk: Equatable, Sendable {
        var name: String
        /// Kilobytes.
        var free: UInt64
        var percent: Int

        /// Nearly full: nine tenths and not much left, or as good as full however big it is.
        var tight: Bool { percent >= 97 || (percent >= 90 && free < 100 * 1024 * 1024) }
    }

    var system = ""
    /// The fullest first.
    var disks: [Disk] = []
    /// nil: this system didn't say.
    var updates: Int?
    var security = 0
    /// Age of the package lists in days.
    var lists: Int?
    var reboot: Bool?
    var upDays: Int?

    /// Package lists older than this many days are named.
    static let oldLists = 7

    /// Reads the script's answer. nil: it isn't one.
    static func parse(_ text: String) -> Upkeep? {
        var u = Upkeep()
        var ours = false
        var seen: Set<String> = []
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line == "rc2=1" {
                ours = true
            } else if line.hasPrefix("df ") {
                // The same file system mounted in several places counts once.
                if let (source, d) = disk(String(line.dropFirst(3))), seen.insert(source).inserted { u.disks.append(d) }
            } else if let eq = line.firstIndex(of: "=") {
                let value = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
                switch line[..<eq] {
                case "os": u.system = value
                case "updates": u.updates = Int(value)
                case "security": u.security = Int(value) ?? 0
                case "lists": u.lists = Int(value)
                case "reboot": u.reboot = Int(value).map { $0 > 0 }
                case "up": u.upDays = Int(value).map { $0 / 86_400 }
                default: break
                }
            }
        }
        u.disks.sort { $0.percent != $1.percent ? $0.percent > $1.percent : $0.free < $1.free }
        return ours ? u : nil
    }

    /// One line of `df -Pk`, if it is a file system that can run full.
    private static func disk(_ line: String) -> (String, Disk)? {
        let w = line.split(whereSeparator: \.isWhitespace).map(String.init)
        guard w.count >= 6, let at = (1..<(w.count - 4)).first(where: { i in
            w[i..<(i + 3)].allSatisfy { UInt64($0) != nil } && w[i + 3].hasSuffix("%")
        }) else { return nil }
        let source = w[..<at].joined(separator: " ")
        let name = w[(at + 4)...].joined(separator: " ")
        guard let size = UInt64(w[at]), let free = UInt64(w[at + 2]), let percent = Int(w[at + 3].dropLast()) else { return nil }
        let not = ["tmpfs", "devtmpfs", "udev", "none", "overlay", "shm", "efivarfs", "devfs", "log2ram", "/dev/fuse"]
        let odd = not.contains(source)
            || ["/dev/loop", "/dev/sr", "map ", "com.apple."].contains { source.hasPrefix($0) }
            || source.contains("://")
            || (name.hasPrefix("/System/Volumes/") && name != "/System/Volumes/Data")
            || ["/Library/Developer/", "/private/var/run/", "/snap/"].contains { name.hasPrefix($0) }
        // Small ones don't matter – but a full /boot holds up kernel updates.
        let small = size < 1024 * 1024 && !name.hasPrefix("/boot")
        if odd || small || name.isEmpty { return nil }
        return (source, Disk(name: name == "/System/Volumes/Data" ? "Macintosh HD" : name, free: free, percent: percent))
    }

    /// "82 GB", "1,4 TB".
    static func size(_ kb: UInt64) -> String {
        let gb = Double(kb) / (1024 * 1024)
        let point = { (s: String) in tr(s.replacingOccurrences(of: ".", with: ","), s) }
        if gb >= 1000 { return point(String(format: "%.1f TB", gb / 1024)) }
        if gb >= 10 { return String(format: "%.0f GB", gb) }
        if gb >= 1 { return point(String(format: "%.1f GB", gb)) }
        return "\(kb / 1024) MB"
    }

    /// Something of it wants a hand.
    var wantsAttention: Bool { reboot == true || security > 0 || disks.contains { $0.tight } }

    /// "83 % belegt · 12 Updates · Neustart nötig" – for the host's row.
    var short: String {
        var parts: [String] = []
        if let d = disks.first { parts.append(tr("\(d.percent) % belegt", "\(d.percent) % used")) }
        switch updates {
        // Old lists know of no new updates: "up to date" would say too much.
        case 0? where (lists ?? 0) > Self.oldLists: parts.append(tr("Paketlisten veraltet", "package lists outdated"))
        case 0?: parts.append(tr("aktuell", "up to date"))
        case 1?: parts.append(tr("1 Update", "1 update"))
        case let n?: parts.append(tr("\(n) Updates", "\(n) updates"))
        case nil: break
        }
        if reboot == true { parts.append(tr("Neustart nötig", "restart needed")) }
        return parts.joined(separator: " · ")
    }

    /// The lines of the report.
    var lines: [CheckLine] {
        var v: [CheckLine] = []
        func add(_ mark: CheckLine.Mark, _ what: String, _ detail: String) { v.append(CheckLine(mark: mark, what: what, detail: detail)) }
        // All that are tight; otherwise the fullest one says enough.
        let tight = disks.filter(\.tight)
        for d in tight.isEmpty ? Array(disks.prefix(1)) : tight {
            add(d.tight ? .warn : .info, tr("Speicher", "Storage"), tr("\(d.percent) % belegt, \(Self.size(d.free)) frei auf \(d.name)", "\(d.percent) % used, \(Self.size(d.free)) free on \(d.name)"))
        }
        if let n = updates {
            var text = n == 0 ? tr("keine offen", "none pending") : tr("\(n) offen", "\(n) pending")
            if n > 1, security > 0 { text += tr(", davon \(security) für die Sicherheit", ", \(security) of them security updates") }
            if let days = lists, days > Self.oldLists { text += tr(" – Stand der Paketlisten: vor \(days) Tagen", " – package lists are \(days) days old") }
            add(security > 0 ? .warn : .info, "Updates", text)
        }
        let up: String? = upDays.map { n in
            n == 0 ? tr("läuft seit heute", "running since today") : n == 1 ? tr("läuft seit 1 Tag", "running for 1 day") : tr("läuft seit \(n) Tagen", "running for \(n) days")
        }
        switch reboot {
        case true?: add(.warn, tr("Neustart", "Restart"), [tr("nötig, damit eingespielte Updates wirken", "needed for installed updates to take effect"), up].compactMap { $0 }.joined(separator: " – "))
        case false?: add(.info, tr("Neustart", "Restart"), [tr("nicht nötig", "not needed"), up].compactMap { $0 }.joined(separator: " – "))
        case nil: if let up { add(.info, tr("Betrieb", "Uptime"), up) }
        }
        if !system.isEmpty { add(.info, "System", system) }
        return v
    }

    /// What several looks add up to: "Neustart nötig: 2 · 15 Updates auf 3 Hosts".
    static func sum(_ all: [Upkeep]) -> String {
        var parts: [String] = []
        let restart = all.filter { $0.reboot == true }.count
        if restart > 0 { parts.append(tr("Neustart nötig: \(restart)", "Restart needed: \(restart)")) }
        let waiting = all.compactMap(\.updates).filter { $0 > 0 }
        let n = waiting.reduce(0, +)
        if n == 1 { parts.append(tr("1 Update", "1 update")) }
        else if waiting.count == 1 { parts.append(tr("\(n) Updates auf 1 Host", "\(n) updates on 1 host")) }
        else if n > 0 { parts.append(tr("\(n) Updates auf \(waiting.count) Hosts", "\(n) updates on \(waiting.count) hosts")) }
        let full = all.filter { $0.disks.contains { $0.tight } }.count
        if full > 0 { parts.append(tr("wenig Platz: \(full)", "low storage: \(full)")) }
        return parts.joined(separator: " · ")
    }

    /// Made up for the preview.
    static func example(_ index: Int, windows: Bool) -> Upkeep {
        let gb: UInt64 = 1024 * 1024
        return Upkeep(system: windows ? "Microsoft Windows 11 Pro" : "Debian GNU/Linux 13 (trixie)",
                      disks: [windows ? Disk(name: "C:", free: 380 * gb, percent: 61) : index % 6 == 1 ? Disk(name: "/srv", free: 41 * gb, percent: 92) : Disk(name: "/", free: 210 * gb, percent: 24 + (index * 13) % 50)],
                      updates: [0, 12, 3, 0, 0, 2][index % 6], security: index % 6 == 1 ? 4 : 0, lists: 0, reboot: index == 2, upDays: 3 + index * 9)
    }

    /// For Linux and macOS, in one piece through any login shell (no single quotes inside).
    static var posix: String { "sh -c '\(sh)'" }

    /// For Windows, in one piece no shell has a say in.
    static var powershell: String {
        "powershell -NoProfile -NonInteractive -OutputFormat Text -EncodedCommand \(Data(ps.utf16.flatMap { [UInt8($0 & 0xFF), UInt8($0 >> 8)] }).base64EncodedString())"
    }

    // src/upkeep.sh
    static let sh = #"""
export LC_ALL=C PATH="$PATH:/usr/sbin:/sbin"
echo rc2=1
(. /etc/os-release 2>/dev/null && echo "os=$PRETTY_NAME") || true
command -v sw_vers >/dev/null 2>&1 && echo "os=macOS $(sw_vers -productVersion)"
(df -Pkl 2>/dev/null || df -Pk 2>/dev/null) | sed "s/^/df /"
[ -r /proc/uptime ] && echo "up=$(cut -d. -f1 /proc/uptime)"
if command -v apt-get >/dev/null 2>&1; then
  u=$(apt-get -s -o Debug::NoLocking=true dist-upgrade 2>/dev/null | grep "^Inst ")
  echo "updates=$(printf "%s" "$u" | grep -c "^Inst ")"
  echo "security=$(printf "%s" "$u" | grep -ci "security")"
  l=$(stat -c %Y /var/lib/apt/lists/partial /var/lib/apt/lists 2>/dev/null | sort -n | tail -1)
  [ -n "$l" ] && echo "lists=$(( ($(date +%s) - l) / 86400 ))"
elif command -v dnf >/dev/null 2>&1; then
  echo "updates=$(dnf -q -C check-update 2>/dev/null | sed "/^Obsoleting/,\$d" | grep -c "^[^ ].* .* ")"
elif command -v pacman >/dev/null 2>&1; then
  echo "updates=$(pacman -Qu 2>/dev/null | grep -vc "\[ignored\]")"
elif command -v zypper >/dev/null 2>&1; then
  echo "updates=$(zypper -n --no-refresh lu 2>/dev/null | grep -c "^v ")"
elif command -v apk >/dev/null 2>&1; then
  echo "updates=$(apk list -u 2>/dev/null | grep -c .)"
elif command -v sw_vers >/dev/null 2>&1; then
  echo "updates=$(defaults read /Library/Preferences/com.apple.SoftwareUpdate LastUpdatesAvailable 2>/dev/null || echo 0)"
fi
if [ -f /run/reboot-required ] || [ -f /var/run/reboot-required ]; then echo reboot=1
elif [ -e /run/systemd/container ] || [ -e /.dockerenv ]; then echo reboot=0
elif r=$(uname -r); [ -e "/boot/vmlinuz-$r" ]; then
  n=$(ls /boot/vmlinuz-* 2>/dev/null | sed "s/.*vmlinuz-//" | grep -v -e rescue -e "\.old\$" | sort -V | tail -1)
  [ "$n" = "$r" ] && echo reboot=0 || { echo reboot=1; echo "kernel=$n"; }
elif [ -d "/usr/lib/modules" ] && [ ! -d "/usr/lib/modules/$r" ] && command -v pacman >/dev/null 2>&1; then echo reboot=1
fi
echo end=1

"""#

    // src/upkeep.ps1
    static let ps = #"""
$ErrorActionPreference='SilentlyContinue';$ProgressPreference='SilentlyContinue'
'rc2=1'
$o=Get-CimInstance Win32_OperatingSystem
'os='+$o.Caption
'up='+[int64]((Get-Date)-$o.LastBootUpTime).TotalSeconds
Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3 AND Size>0'|%{$u=$_.Size-$_.FreeSpace;'df {0} {1} {2} {3} {4}% {0}' -f $_.DeviceID,[int64]($_.Size/1KB),[int64]($u/1KB),[int64]($_.FreeSpace/1KB),[math]::Ceiling(100*$u/$_.Size)}
try{$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher();$s.Online=$false;$r=$s.Search('IsInstalled=0 and IsHidden=0').Updates;$n=0;$k=0;foreach($x in $r){$n++;foreach($c in $x.Categories){if($c.CategoryID -eq '0fa1201d-4330-4fa8-8ae9-b877473b6441'){$k++;break}}};"updates=$n";"security=$k"}catch{}
$b=(Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired') -or (Test-Path 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending')
'reboot='+[int]$b
'end=1'

"""#
}
