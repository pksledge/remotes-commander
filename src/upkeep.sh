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
