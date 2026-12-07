#!/bin/bash
# What a Tiny Hat guest shows, for make-tinyhat.sh's build.txt and
# docs/design/tinyhat.md's checks (TH1).  Run as root in the guest
# (bash -s STAGE <probe.sh).  "BKO key=value" lines are what the builder
# tests; the rest is evidence.  It reads only, but for ls/find/stat.
stage=${1:-probe}
kv() { printf 'BKO %s=%s\n' "$1" "$2"; }
sec() { printf '\n--- %s\n' "$*"; }
boot_s=$(( $(date +%s) - $(cut -d. -f1 /proc/uptime) ))
kv stage "$stage"
kv cmdline "$(cat /proc/cmdline)"
kv boot_id "$(cat /proc/sys/kernel/random/boot_id)"
kv uptime_s "$(cut -d. -f1 /proc/uptime)"
kv running "$(systemctl is-system-running 2>/dev/null)"
kv firmware "$([ -d /sys/firmware/efi ] && echo uefi || echo bios)"
kv user "$(id -un)"
kv version_id "$(. /etc/os-release; echo "$VERSION_ID")"
kv kernel "$(uname -r)"
kv persistroot "$(cat /run/tinyhat/persistroot 2>/dev/null)"
kv bootdev "$(cat /run/tinyhat/bootdev 2>/dev/null)"
kv toram "$([ -e /run/tinyhat/toram ] && echo yes || echo no)"
kv roots "$(cd /persist 2>/dev/null && echo $(ls -d root-* 2>/dev/null))"
kv mark "$(cat /etc/bko-mark 2>/dev/null)"
kv home_mark "$(cat /home/tinyhat/bko-home 2>/dev/null)"
kv home_mark_owner "$(stat -c %U:%G /home/tinyhat/bko-home 2>/dev/null)"
kv whiteout_gone "$([ -e /usr/share/licenses/dropbear/LICENSE ] && echo no || echo yes)"
kv opaque_dir "$(echo $(ls -A /usr/share/licenses/zlib 2>/dev/null))"
kv package "$(pacman -Q tree 2>/dev/null)"
kv dropbear "$(systemctl is-active dropbear.service 2>/dev/null)"
kv dropbear_args "$(tr '\0' ' ' </proc/$(pgrep -o -x dropbear 2>/dev/null)/cmdline 2>/dev/null)"
kv serial_getty "$(systemctl is-active serial-getty@ttyS0.service 2>/dev/null)"
kv firewall_ports "$(tr '\n' ' ' </var/lib/tinyhat/firewall-ports 2>/dev/null)"
kv root_shadow "$(getent shadow root | cut -d: -f2)"
kv persist_service "$(systemctl is-active tinyhat-persist.service 2>/dev/null)"
kv p1_mount "$(findmnt -rno TARGET,OPTIONS -S /dev/vda1 | head -1)"
kv vda2_writes "$(awk '{ print $5 " writes, " $7 " sectors" }' /sys/block/vda/vda2/stat 2>/dev/null)"
kv xfs_mounted "$(ls /sys/fs/xfs 2>/dev/null | grep -v '^stats$' | tr '\n' ' ')"
kv machine_id "$(cat /etc/machine-id 2>/dev/null)"
kv failed "$(systemctl --failed --plain --no-legend 2>/dev/null | awk '{ print $1 }' | tr '\n' ' ')"

sec os-release; cat /etc/os-release
sec uname; uname -a
sec "mounts (findmnt)"; findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS
sec "/ in mountinfo"; awk '$5 == "/"' /proc/self/mountinfo
sec "overlay module parameters"
for p in /sys/module/overlay/parameters/*; do echo "${p##*/}=$(cat "$p" 2>/dev/null)"; done
sec "kernel config (overlay, squashfs, xfs, loop)"
if [ -r /proc/config.gz ]; then zcat /proc/config.gz | grep -E '^(# )?CONFIG_(OVERLAY_FS|SQUASHFS|XFS|BLK_DEV_LOOP|IA32_EMULATION|ACPI_BUTTON)'; else echo "no /proc/config.gz"; fi
sec "loop devices"; losetup -l 2>&1
for l in /sys/block/loop*/loop/backing_file; do [ -r "$l" ] && echo "$l: $(cat "$l")"; done
sec "/sys/fs/xfs (mounted XFS devices)"; ls /sys/fs/xfs
sec "vda2 I/O since boot (/sys/block/vda/vda2/stat: reads ... writes ...)"; cat /sys/block/vda/vda2/stat 2>&1
sec "blockdev --getro"; for d in /dev/vda /dev/vda1 /dev/vda2 /dev/vda3; do echo "$d $(blockdev --getro "$d" 2>&1)"; done
sec lsblk; lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,UUID,PARTUUID,MOUNTPOINTS 2>&1
sec "sfdisk -d"; sfdisk -d /dev/vda 2>&1
sec "xfs_info /persist"; xfs_info /persist 2>&1
sec "/run/tinyhat"; ls -la /run/tinyhat 2>&1; for f in /run/tinyhat/*; do [ -f "$f" ] && echo "$f: $(head -c 200 "$f")"; done
sec "/persist (THDATA)"; ls -la /persist 2>&1; find /persist -maxdepth 2 2>/dev/null | sort
sec "the upper, 3 levels"; find /persist/root-*/upper -maxdepth 3 2>/dev/null | sort | head -200
sec "upper: whiteout, opaque dir, xattrs"
for f in /persist/root-*/upper/usr/share/licenses/dropbear/LICENSE /persist/root-*/upper/usr/share/licenses/zlib /persist/root-*/upper/usr/share/licenses/dropbear /persist/root-*/upper/etc /persist/root-*/upper/root; do
    [ -e "$f" ] || [ -L "$f" ] || continue
    stat -c '%F %t:%T %a %u:%g %n' "$f"
    if command -v getfattr >/dev/null; then getfattr -h -d -m - -e hex "$f" 2>/dev/null | grep -v '^#'; fi
done
command -v getfattr >/dev/null || echo "(no getfattr in the guest)"
sec "units"; systemctl list-units --type=service --state=running --plain --no-legend 2>&1
sec "failed units"; systemctl --failed --plain --no-legend 2>&1
sec "ordering cycles and failures in this boot's journal"; journalctl -b --no-pager -o cat 2>/dev/null | grep -i -E 'ordering cycle|job .* deleted to break|Failed to start|failed with result' | head -40
sec "machine-id in the upper"; ls -la /persist/root-*/upper/etc/machine-id 2>&1
sec "getty units"; systemctl list-units --all --plain --no-legend 'serial-getty@*' 'getty@*' 2>&1
sec "dropbear"; systemctl cat dropbear.service 2>&1; ls -la /etc/dropbear 2>&1
sec "firewall"; tinyhat-firewall status 2>&1
sec "journald"; journalctl --header 2>/dev/null | grep -E 'File path|Head timestamp|Tail timestamp' | head; ls -la /var/log/journal /run/log/journal 2>&1 | head -20
sec "timesync"; ls -la /var/lib/systemd/timesync 2>&1; timedatectl show 2>&1 | head
sec "mDNS / resolved"; resolvectl status 2>&1 | head -30; ss -lunp 2>&1 | grep -E ':5353|:5355' ; hostnamectl hostname 2>&1
sec "network"; ip -br addr 2>&1; networkctl 2>&1 | head
sec "pacman"; ls -la /var/lib/pacman/sync 2>&1; pacman -Q | wc -l
sec "THDATA files changed in this boot (newer than boot at $boot_s)"
find /persist -xdev -newermt "@$boot_s" 2>/dev/null | sort | head -200
sec "mount units, and what mounts p1 under /media"; systemctl list-units --type=mount --all --plain --no-legend 2>&1
grep -rl -E 'media|udisks|automount' /usr/lib/udev/rules.d /etc/udev/rules.d 2>/dev/null | head
sec "grubenv on p1"
esp=$(findmnt -rno TARGET -S /dev/vda1 | head -1)
if [ -n "$esp" ]; then echo "(p1 is mounted at $esp)"; tr -d '#' <"$esp/tinyhat/grubenv" | tr -s '\n'
elif mkdir -p /run/bko-esp && mount -o ro /dev/vda1 /run/bko-esp; then tr -d '#' </run/bko-esp/tinyhat/grubenv | tr -s '\n'; umount /run/bko-esp; fi
rmdir /run/bko-esp 2>/dev/null
exit 0
