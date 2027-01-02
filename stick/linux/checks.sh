# Checks boot-test.py runs in the Linux image's root shell, one line at a time
# (keep each check on one line).  Each check prints one line:
# "BKO-CHECK <name> <ok|FAIL> <detail>".  A line that starts "[amd64] " or
# "[arm64] " is that image's alone (boot-test.py --arch).
check kernel 'uname -r'
check layers 'grep -o "layerfs-path=[^ ]*" /proc/cmdline'
check hostname 'test "$(hostname)" = backotter && hostname'
check rootfs 'findmnt -n -o FSTYPE /'
check secureboot 'od -An -t u1 /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c 2>/dev/null | awk "{print (\$5==1 ? \"enabled\" : \"disabled\")}" | grep . || { test -d /sys/firmware/efi && echo "UEFI without Secure Boot" || echo "no EFI (BIOS boot)"; }'
check snapd-gone '! dpkg-query -W -f="\${db:Status-Status}" snapd 2>/dev/null | grep -q "^installed"'
[amd64] check llvm-gone '! ls /usr/lib/x86_64-linux-gnu/libLLVM* >/dev/null 2>&1'
[arm64] check llvm-gone '! ls /usr/lib/aarch64-linux-gnu/libLLVM* >/dev/null 2>&1'
[amd64] check arm-firmware-gone 'test ! -e /usr/lib/firmware/qcom/x1e80100 && test ! -e /usr/lib/firmware/nvidia/tegra194'
[arm64] check x86-firmware-gone 'test ! -e /usr/lib/firmware/intel/sof && test ! -e /usr/lib/firmware/intel/ish && test ! -e /usr/lib/firmware/amdnpu'
[arm64] check arm-firmware-kept 'ls -d /usr/lib/firmware/qcom/x1e80100 /usr/lib/firmware/nvidia/tegra194'
check modem-firmware-kept 'ls -d /usr/lib/firmware/qcom/sdx61'
check switch-firmware 'ls /usr/lib/firmware/mellanox 2>/dev/null | wc -l | sed "s/$/ mellanox files/"'
check tools 'for c in python3 lvm mdadm cryptsetup sgdisk mkfs.ext4 mkfs.xfs mkfs.btrfs ssh; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; echo all present'
# For whoever sits at the console (the user, 2027-01-01): bash with TAB completion, as
# bko-rescue's shell starts it, and the usual small tools.
check user-tools 'for c in "bash --version" "nano --version" "rsync --version" "less -V" "ifconfig lo" "ping -c 1 127.0.0.1" "smartctl --version" "ddrescue --version" "mount.cifs -V" "mount.nfs -V" "nvme version" "ntfs-3g --version" "getfacl --version" "setfacl --version" "getfattr --version" "setfattr --version" "killall --version" "pstree --version" "fuser -V" "lsof -v" "parted --version" "hdparm -V"; do $c >/dev/null 2>&1 </dev/null || { echo "$c fails"; exit 1; }; done; echo all run'
# None of them does anything until someone types it: smartd, NVMe disks over the network and
# hdparm's hooks are off, nothing listens on port 111 (rpcbind, which an NFS 3 mount starts),
# none is setuid root, and no stick has the build host's NVMe names.
# smartd's unit never runs in a VM, so "masked" is the only sign of it here.
check user-tools-off 'for u in masked:smartmontools.service masked:nvmf-autoconnect.service masked:nvmefc-boot-connections.service masked:nvmf-connect-nbft.service disabled:rsync.service disabled:rpcbind.socket disabled:rpcbind.service disabled:nfs-client.target disabled:uuidd.socket; do s=$(systemctl is-enabled ${u#*:} 2>/dev/null); test "$s" = ${u%%:*} || { echo "${u#*:}: ${s:-unknown}"; exit 1; }; ! systemctl is-active -q ${u#*:} || { echo "${u#*:} runs"; exit 1; }; done; test ! -e /usr/lib/systemd/system-sleep/hdparm || { echo "hdparm has its sleep hook"; exit 1; }; for f in /usr/bin/ntfs-3g /usr/sbin/mount.nfs /usr/sbin/mount.cifs; do test ! -u $f || { echo "$f is setuid"; exit 1; }; done; for f in /etc/nvme/hostnqn /etc/nvme/hostid; do test ! -e $f || { echo "$f is there"; exit 1; }; done; l=$(ss -Hltun "sport = :111") || { echo "ss fails"; exit 1; }; test -z "$l" || { echo "port 111: $l"; exit 1; }; echo "9 units off, port 111 closed, none setuid"'
# arm64's base has no fuse3, so its fusermount3 is the layer's; amd64's is the base's, setuid.
[arm64] check user-tools-fuse 'test -x /usr/bin/fusermount3 && test ! -u /usr/bin/fusermount3 && echo "not setuid"'
# And mounts are as they were before ntfs-3g came: NTFS by the kernel's driver, not FUSE, as
# bko-store mounts one to look at it.  exFAT too.
check user-tools-mounts 'd=$(mktemp -d /run/bko-mounts.XXXXXX) && mkdir $d/m && truncate -s 8M $d/ntfs $d/exfat && mkntfs -F -Q -q $d/ntfs >/dev/null 2>&1 && mkfs.exfat $d/exfat >/dev/null 2>&1 || { echo "cannot make an NTFS and an exFAT"; exit 1; }; r=0; for t in ntfs exfat; do mount -t $t -o loop,ro,nodev,nosuid,noexec $d/$t $d/m || { r=1; continue; }; f=$(findmnt -n -o FSTYPE $d/m); umount $d/m; echo "$t: $f"; test "$f" = $t || r=1; done; rm -rf --one-file-system $d; exit $r'
check menu-bash 'ENV=/run/backotter/shell-env bash --rcfile /usr/lib/backotter/bashrc -ic "complete -p -D && alias menu" >/dev/null 2>&1 </dev/null && echo "completion and the menu alias" || { echo "no bash, no completion or no menu alias"; exit 1; }'
check python 'python3 -c "import sys; print(sys.version.split()[0])"'
check layer-tools 'for c in wpa_supplicant efibootmgr zpool zfs sshd; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; echo all present'
check fs-tools 'for c in mkfs.vfat mkfs.jfs mkfs.nilfs2 mkfs.f2fs mkfs.bcachefs; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; bcachefs version'
check binaries 'restic-bko version | head -n 1 | grep backotter && rustic-bko --version | grep backotter'
check bko-holt 'bko-holt --version | grep "^bko-holt [0-9]"'
# bko-mondo (docs/design/mondo-unpack.md, "In the rescue image"): the Linux image carries it, with
# bko-holt from one commit, by the record that the layer's build left; and the two unpackers that it
# runs, by the paths where it looks first (xz is the base's).  They pack and unpack here.
check bko-mondo 'r=/usr/lib/backotter/holt-mondo; c=$(sed -n "s/^commit //p" $r); echo "$c" | grep -Eqx "[0-9a-f]{40}" || { echo "no commit in $r"; exit 1; }; for f in /usr/local/bin/bko-holt /usr/local/bin/bko-mondo; do s=$(sha256sum "$f" | cut -d" " -f1); grep -qx "$s  $f" $r || { echo "$f is not the one in $r"; exit 1; }; done; v=$(bko-mondo --version) || { echo "bko-mondo does not run"; exit 1; }; echo "$v, with bko-holt from commit $c" | grep "^bko-mondo [0-9]"'
check unpackers 'for p in bzip2 lzop; do t=$(echo backotter | /usr/bin/$p -c | /usr/bin/$p -dc); test "$t" = backotter || { echo "/usr/bin/$p is missing, or does not pack and unpack"; exit 1; }; done; test -x /usr/bin/xz || { echo "no /usr/bin/xz"; exit 1; }; dpkg-query -W -f="\${Package} \${Version} " bzip2 lzop'
# bko-rescue (docs/design/rescue-tui.md, RT9): a tool every image carries, as bko-holt
# (the user, 2026-12-14), so an image without it fails; its own checks on this serial
# console: the raw-mode round trip, and a profile of a serial console drawing ASCII.
check bko-rescue 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --version | grep "^bko-rescue [0-9]"'
check rescue-tty 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --check-tty'
check rescue-profile 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; p=$(bko-rescue --profile) || exit 1; r=$(echo "$p" | sed -n "s/^rule //p"); l=$(echo "$p" | sed -n "s/^lines //p"); echo "rule $r; lines $l"; case $r in *"serial console"*) ;; *) exit 1 ;; esac; case $l in "ascii "*) ;; *) exit 1 ;; esac'
check dump-schemas 'd() { tr -d " \011\012\015" | sed -n "s/.*\"dump_schemas\":\(\[[0-9,]*]\).*/\1/p"; }; f=/cdrom/.disk/backotter.json; m=$(d <$f); h=$(bko-holt --version --json | d); echo "marker ${m:-none}, bko-holt ${h:-none}"; test "$m" = "$h" && { test -n "$m" || ! grep -q dump_schemas $f; }'
check holt-features 'g() { tr -d " \011\012\015" | sed -n "s/.*\"$1\":\(\[[^]]*]\).*/\1/p"; }; f=/cdrom/.disk/backotter.json; m=$(g holt_features <$f); h=$(bko-holt --version --json | g features); echo "marker ${m:-none}, bko-holt ${h:-none}"; { test "$m" = "$h" && test -n "$m"; } || { test -z "$m" && ! grep -q holt_features $f; }'
check bcachefs-module 'v=$(modinfo -F vermagic bcachefs) && test "${v%% *}" = "$(uname -r)" && modinfo -F filename bcachefs && modinfo -F version bcachefs'
# The module is unsigned: it must load with Secure Boot off (or no EFI), and
# the kernel must refuse it with Secure Boot on, for its signature.
check bcachefs-load 'sb=$(od -An -t u1 /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c 2>/dev/null | awk "{print \$5}"); test "$sb" = 1 && m=on || m=off; if modprobe bcachefs 2>/run/modprobe.err; then echo "loaded, Secure Boot $m"; test $m = off && grep -qw bcachefs /proc/filesystems; else echo "refused, Secure Boot $m: $(tail -n 1 /run/modprobe.err)"; test $m = on && grep -q "Key was rejected" /run/modprobe.err; fi'
check dpkg-audit 'test -z "$(dpkg --audit)"'
check zfs-no-autoimport 'for u in zfs-import-cache zfs-import-scan zfs-mount; do s=$(systemctl is-enabled $u.service 2>/dev/null); test "$s" = masked || { echo "$u: $s"; exit 1; }; done; echo masked'
# Booting writes to no disk but the stick (docs/design/ro-boot.md): the layer
# masks these units and udev rules, and make-img.sh appends a patched casper.
check ro-boot-units-masked 'n=0; for u in e2scrub_reap.service e2scrub_all.timer fstrim.timer xfs_scrub_all.timer systemd-pstore.service systemd-hibernate-clear.service; do s=$(systemctl is-enabled $u 2>/dev/null); test "$s" = masked || { echo "$u: ${s:-unknown}"; exit 1; }; n=$((n + 1)); done; echo "$n masked"'
check ro-boot-udev-masked 'for r in 64-md-raid-assembly.rules 69-lvm.rules 69-bcache.rules 85-hdparm.rules 70-nvmf-autoconnect.rules; do f=/etc/udev/rules.d/$r; test -f $f || { echo "$f missing"; exit 1; }; ! grep -Eqv "^[[:space:]]*(#|\$)" $f || { echo "$f has rules"; exit 1; }; if udevadm cat --help >/dev/null 2>&1; then udevadm cat $r 2>/dev/null | grep -qx "# $f" || { echo "udevadm cat $r: not $f"; exit 1; }; v="udevadm cat shows /etc"; else v="no udevadm cat, file test only"; fi; done; echo "5 empty, $v"'
check ro-boot-initrd 'n=$(grep -acF "[ \"\${1}\" = iso9660 ]" /cdrom/casper/initrd); echo "patched is_supported_fs ${n:-0} time(s)"; test "$n" = 1'
# The splash's theme (docs/design/plymouth.md, "Where everything goes"): in the initrd's
# appended archive (uncompressed, so grep finds its name; two-step.so, label-pango.so and
# plymouthd in the slim's compressed part are make-img.sh's build-time checks), and in the
# root for the shutdown splash and mode changes.  amd64: arm64 has no splash yet (OQ13).
[amd64] check initrd-plymouth 'n=$(grep -acF "usr/share/plymouth/themes/bko/bko.plymouth" /cdrom/casper/initrd); echo "the theme in the appended archive of the initrd: ${n:-0} time(s)"; test "${n:-0}" -ge 1'
[amd64] check plymouth-theme 'cd /usr/share/plymouth/themes/bko || exit 1; for f in bko.plymouth lock.png entry.png bullet.png throbber-0001.png; do test -s "$f" || { echo "no $f (or empty)"; exit 1; }; done; echo "bko.plymouth lock.png entry.png bullet.png throbber-0001.png"; grep -qx "ModuleName=two-step" bko.plymouth'
# Each build's own casper UUID (docs/design/ro-boot.md, "Two sticks"): the
# medium's and the initrd's are the marker's image_id.
check casper-identity 'i=$(python3 -c "import json; print(json.load(open(\"/cdrom/.disk/backotter.json\"))[\"image_id\"])"); c=$(cat /cdrom/.disk/casper-uuid*); n=$(grep -acF "$i" /cdrom/casper/initrd); echo "image $i, .disk/casper-uuid* $c, in the initrd $n time(s)"; test "$c" = "$i" && test "$n" = 1'
# A CD gets no live-media= (docs/design/ro-boot.md, "Two sticks"): Linux shows
# a CD no partitions, so a pin would name one that never comes.
check cd-unpinned 's=$(findmnt -nro SOURCE /cdrom); p=$(tr " " "\n" </proc/cmdline | grep "^live-media="); case $s in /dev/sr*) echo "CD $s, ${p:-no live-media=}"; test -z "$p" ;; *) echo "not a CD: $s" ;; esac'
# Swap in compressed RAM only (docs/design/rescue-ram.md, R4): zram0, half of
# RAM (all of it in low-RAM mode: bko.lowmem, or the initrd's mark
# /run/backotter-lowmem; boot-menu.md, LR2 and "Automatic low-RAM mode") at most 8 GiB, zstd; never
# a disk's (casper's 13swap is a no-op), and no unit from
# systemd-gpt-auto-generator, which finds no disk under the overlay root.
check swap-zram-only 's=$(swapon --show=NAME --noheadings | tr "\n" " "); echo "swap: ${s:-none}"; test "$s" = "/dev/zram0 "'
check zram0 'm=$(awk "/^MemTotal:/{print int(\$2 / 1024)}" /proc/meminfo); z=$(($(cat /sys/block/zram0/disksize) / 1048576)); a=$(grep -o "\[[a-z0-9-]*\]" /sys/block/zram0/comp_algorithm); w=$((m / 2)); k=half; if tr " " "\n" </proc/cmdline | grep -qx bko.lowmem; then w=$m; k="all (bko.lowmem)"; elif test -e /run/backotter-lowmem; then w=$m; k="all (automatic low-RAM mode)"; fi; echo "zram0 $z MiB $a, RAM $m MiB, $k"; test $w -gt 8192 && w=8192; test "$a" = "[zstd]" && test $((z - w)) -le 2 && test $((w - z)) -le 2'
check gpt-auto-none 'f=$(grep -rls "systemd-gpt-auto-generator" /run/systemd/generator /run/systemd/generator.early /run/systemd/generator.late 2>/dev/null | tr "\n" " "); echo "${f:-no units from systemd-gpt-auto-generator}"; test -z "$f"'
check wait-online-masked 'test "$(systemctl is-enabled systemd-networkd-wait-online.service 2>/dev/null)" = masked'
check cloud-init-off 'test -e /etc/cloud/cloud-init.disabled'
check cdrom-source-gone 'test ! -e /etc/apt/sources.list.d/cdrom.sources'
check network 'ip -brief -4 address show scope global | grep .'
check tty1-console 'systemctl cat getty@tty1.service | grep -q "login-program /usr/lib/backotter/console"'
# key-access (the keys, then the copy of the stick's settings in RAM) ends before
# a console starts, so bko-rescue never starts without that copy
# (docs/design/rescue-ram.md, L3): by PID 1's journal entries, key-access's start
# job done before the first entry of getty@tty1, serial-getty@ttyS0 or
# serial-getty@ttyAMA0 (arm64).
check key-access-before-console 'journalctl -b -o json --no-pager _PID=1 UNIT=backotter-key-access.service UNIT=getty@tty1.service UNIT=serial-getty@ttyS0.service UNIT=serial-getty@ttyAMA0.service | python3 -c "import json, sys; es = [json.loads(l) for l in sys.stdin if l.strip()]; t = lambda e: int(e[\"__MONOTONIC_TIMESTAMP\"]); ka = \"backotter-key-access.service\"; done = [t(e) for e in es if e.get(\"UNIT\") == ka and (e.get(\"JOB_TYPE\") == \"start\" and e.get(\"JOB_RESULT\") or e.get(\"MESSAGE_ID\") == \"39f53479d3a045ac8e11786248231fbf\")]; k = min(done) if done else None; f = {u: min(t(e) for e in es if e.get(\"UNIT\") == u) for u in (\"getty@tty1.service\", \"serial-getty@ttyS0.service\", \"serial-getty@ttyAMA0.service\") if any(e.get(\"UNIT\") == u for e in es)}; s = lambda x: \"none\" if x is None else \"%.3f s\" % (x / 1e6); print(\"key-access done at \" + s(k) + \"; \" + (\"; \".join(\"%s first at %s\" % (u, s(x)) for u, x in sorted(f.items())) or \"no console entries\")); sys.exit(0 if k is not None and f and all(x > k for x in f.values()) else 1)"'
# The backup at boot (docs/design/stick-backup-boot.md): item 5 of the console's
# menu (on tty1's screen when it shows the menu), and no bko.stick-backup on a
# normal boot, so no run started.
check console-item5 'f=/usr/lib/backotter/console; grep -qF "5) Back up this PC to this stick" $f && grep -qF "Choose [1-6]: " $f || { echo "not in $f"; exit 1; }; if grep -aqF "Choose [1-" /dev/vcs1 2>/dev/null; then grep -aqF "5) Back up this PC to this stick" /dev/vcs1 && echo "on tty1 and in $f"; else echo "in $f (tty1 shows no menu)"; fi'
check no-boot-backup '! grep -qw "bko[.]stick-backup" /proc/cmdline && test ! -e /run/backotter/boot-backup && echo "not on the command line, no run started"'
# The restore (docs/design/boot-menu.md, OQ3): item 6 is "Restore this PC" (this
# stick or any other disk), always shown, so tty1's menu (when it shows one) has
# item 6 and asks [1-6]; and neither bko.restore nor bko.stick-restore on a
# normal boot.
check console-item6 'f=/usr/lib/backotter/console; grep -qF "6) Restore this PC" $f || { echo "not in $f"; exit 1; }; if grep -aqF "Choose [1-" /dev/vcs1 2>/dev/null; then grep -aqF "6) Restore this PC" /dev/vcs1 && grep -aqF "Choose [1-6]: " /dev/vcs1 && echo "tty1: item 6, [1-6]" || { echo "tty1: no item 6 or not [1-6]"; exit 1; }; else echo "in $f (tty1 shows no menu)"; fi'
check no-boot-restore '! grep -qwE "bko[.](stick-)?restore" /proc/cmdline && echo "not on the command line"'
check tty2-root-shell 'systemctl cat autovt@tty2.service | grep -q "autologin root"'
check sshd-off-at-boot '! systemctl is-active -q ssh.service && ! systemctl is-active -q ssh.socket && ! ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1'
check remote-access '/usr/lib/backotter/remote-access >/run/ra.out 2>&1 || { tail -n 3 /run/ra.out; exit 1; }; pw=$(sed -n "s/^Password: //p" /run/backotter/remote-access); printf "#!/bin/sh\necho %s\n" "$pw" >/root/.askpass; chmod 700 /root/.askpass; who=$(SSH_ASKPASS=/root/.askpass SSH_ASKPASS_REQUIRE=force setsid -w ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null backotter@127.0.0.1 whoami </dev/null 2>/run/ssh.err); rm -f /root/.askpass; if test "$who" = backotter; then echo "password login over SSH works"; else tail -n 3 /run/ssh.err; journalctl -u ssh -n 4 --no-pager -o cat; exit 1; fi'
check root-ssh-refused '! SSH_ASKPASS=/bin/false SSH_ASKPASS_REQUIRE=force setsid -w ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o NumberOfPasswordPrompts=1 root@127.0.0.1 true </dev/null 2>/dev/null'
check failed-units 'n=$(systemctl --failed --no-legend | wc -l); systemctl --failed --no-legend | cut -c1-60; test $n -eq 0'
# The picture turned on when no display is found (docs/design/plymouth.md, "No display found"): the
# image has the script, its unit and its udev rule, and it turned nothing on.  With a serial console
# on the command line (most of these boots) it doesn't look at all, so that proves only that it
# leaves such a boot alone; on the others QEMU's card has a display, and it must have found it
# ("done", some 3 s after the card's driver).  An image from before it has none of the three.
check force-screen 'n=0; for f in /usr/lib/backotter/force-screen /etc/systemd/system/backotter-force-screen.service /etc/udev/rules.d/62-backotter-force-screen.rules; do test -s $f && n=$((n + 1)) || m="$m $f"; done; test $n -gt 0 || { echo "skipped: an image from before force-screen"; exit 0; }; test $n -eq 3 && test -x /usr/lib/backotter/force-screen || { echo "missing or not executable:$m"; exit 1; }; r=/run/backotter-screen; p=$(grep -H . /sys/class/drm/card*-*/status 2>/dev/null | sed "s|/sys/class/drm/||; s|/status:| |" | tr "\n" " "); if tr " " "\n" </proc/cmdline | grep "^console=" | grep -qv "^console=tty[0-9]"; then w="a serial console, so it did not look"; elif grep -H "^connected" /sys/class/drm/card*-*/status 2>/dev/null | grep -qv "/card[0-9]*-Unknown-"; then for i in 1 2 3 4 5 6 7 8 9 10; do test -e $r/done && break; sleep 1; done; test -e $r/done || { echo "ports: $p; it did not find the display"; exit 1; }; w="it found the display"; else w="no display of a graphics driver"; fi; echo "$w; ports: ${p:-none}; turned on: $(tr "\n" " " 2>/dev/null <$r/tried)"; test ! -e $r/tried'
# A boot with no splash stays plain (docs/design/plymouth.md, "Kernel line per entry"): no
# splash on the command line, and plymouth-start.service skipped by its condition (or not
# there: an image from before the plymouth slim).  boot-test.py --screen splash leaves it out.
check serial-plain 'case " $(cat /proc/cmdline) " in *" splash "*) echo "splash on the command line"; exit 1 ;; esac; l=$(systemctl show -P LoadState plymouth-start.service); r=$(systemctl show -P ConditionResult plymouth-start.service); s=$(systemctl show -P ActiveState plymouth-start.service); echo "no splash; plymouth-start.service $l, $s, condition $r"; test "$s" = inactive && { test "$l" = not-found || test "$r" = no; }'
# Nor has it a splash watchdog (docs/design/plymouth.md, "Failure visibility"): the initrd's
# script leaves at once without the word splash.  No line of its in the kernel log, no process.
# Left out with serial-plain; screen-checks.sh's splash-watchdog is its opposite.
check no-splash-watchdog 'w=$(dmesg | grep -F "backotter-splash-watchdog: "); p=$(grep -la "init-premount/[b]ackotter-splash-watchdog" /proc/[0-9]*/cmdline 2>/dev/null | tr "\n" " "); echo "kernel log: ${w:-no line of it}; processes: ${p:-none}"; test -z "$w" && test -z "$p"'
check marker 'cd /cdrom && grep "  ./.disk/backotter.json$" md5sum.txt | md5sum -c --quiet && python3 -c "import json; m = json.load(open(\".disk/backotter.json\")); print(m[\"image_id\"], m[\"platform\"], m[\"base\"][\"os\"], m[\"base\"][\"release\"], \"zfs\", m[\"zfs\"][\"version\"], len(m[\"zfs\"][\"features\"]), \"features\")"'
check memory 'free -m | awk "/Mem:/{print \$3 \" MB used of \" \$2}"'
