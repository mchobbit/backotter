# Checks boot-test.py --platform dragonfly runs in the DragonFly image's root
# shell (sh), one line at a time (keep each check on one line).  Each check
# prints one line: "BKO-CHECK <name> <ok|FAIL> <detail>".  No Python here:
# the marker is read with sed.
#
# The longer checks are in /tmp/bko-checks.sh, typed first: boot-test.py
# types at 960 bytes a second here (its TYPING_RATE), so short lines keep it quick.
cat >/tmp/bko-checks.sh <<'EOF'
f=/.disk/backotter.json
field() { sed -n "s/^ *\"$1\": \"\([^\"]*\)\",*\$/\1/p" $f | head -n 1; }
askpass() { printf '#!/bin/sh\necho %s\n' "$1" >/root/.askpass; chmod 700 /root/.askpass; }
sshpw() {
  SSH_ASKPASS=/root/.askpass SSH_ASKPASS_REQUIRE=force ssh -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o NumberOfPasswordPrompts=1 "$@" </dev/null
}
case $1 in
kernel)
  k=$(field kernel); v=$(sysctl -n kern.version | head -n 1)
  case "$v" in "DragonFly v$k "*) echo "$v" | cut -c1-50 ;; *) echo "running $v, marker says $k"; exit 1 ;; esac ;;
remote-access)
  /usr/local/lib/backotter/remote-access >/tmp/ra.out 2>&1 || { tail -n 3 /tmp/ra.out; exit 1; }
  pw=$(sed -n 's/^Password: \([^ ]*\).*/\1/p' /var/run/backotter/remote-access)
  test -n "$pw" || { echo "remote-access showed no password"; exit 1; }
  askpass "$pw"; who=$(sshpw backotter@127.0.0.1 whoami 2>/tmp/ssh.err); rm -f /root/.askpass
  test "$who" = backotter || { tail -n 3 /tmp/ssh.err; exit 1; }
  echo "password login over SSH works" ;;
root-ssh-refused)
  # Root has the same one-time password: sshd must refuse it anyway.
  pgrep -x sshd >/dev/null || { echo "sshd isn't running"; exit 1; }
  pw=$(sed -n 's/^Password: \([^ ]*\).*/\1/p' /var/run/backotter/remote-access)
  askpass "$pw"; sshpw root@127.0.0.1 true 2>/tmp/ssh.err; r=$?; rm -f /root/.askpass
  test $r -ne 0 && grep -q "Permission denied" /tmp/ssh.err || { tail -n 3 /tmp/ssh.err; exit 1; }
  echo "refused with the right password" ;;
marker)
  test "$(stat -f %Lp $f)" = 444 || { echo "$f isn't read-only"; exit 1; }
  test "$(field platform)" = dragonfly && grep -q '^  "zfs": null,$' $f || { echo "platform or zfs wrong"; exit 1; }
  echo "$(field image_id) dragonfly $(field release), no zfs" ;;
dump-schemas)
  # The marker's dump_schemas against bko-holt's; none on both sides only
  # for an image from before markers named them (holt-json.md, oq11).
  d() { tr -d " \011\012\015" | sed -n 's/.*"dump_schemas":\(\[[0-9,]*]\).*/\1/p'; }
  m=$(d <$f); h=$(bko-holt --version --json | d)
  echo "marker ${m:-none}, bko-holt ${h:-none}"
  test "$m" = "$h" && { test -n "$m" || ! grep -q dump_schemas $f; } || exit 1 ;;
holt-features)
  # The marker's holt_features against bko-holt's api features; a marker
  # with none passes: an image from before markers named them (oq21).
  g() { tr -d " \011\012\015" | sed -n "s/.*\"$1\":\(\[[^]]*]\).*/\1/p"; }
  m=$(g holt_features <$f); h=$(bko-holt --version --json | g features)
  echo "marker ${m:-none}, bko-holt ${h:-none}"
  { test "$m" = "$h" && test -n "$m"; } || { test -z "$m" && ! grep -q holt_features $f; } || exit 1 ;;
rescue-profile)
  # bko-rescue's profile on this serial console (rescue-tui.md, RT9): a serial
  # console's rule, drawing ASCII; every image has one, so none fails.
  command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }
  p=$(bko-rescue --profile) || exit 1
  r=$(echo "$p" | sed -n 's/^rule //p'); l=$(echo "$p" | sed -n 's/^lines //p')
  echo "rule $r; lines $l"
  case $r in *"serial console"*) ;; *) exit 1 ;; esac
  case $l in "ascii "*) ;; *) exit 1 ;; esac ;;
esac
EOF
check kernel 'sh /tmp/bko-checks.sh kernel'
check firmware 'if test "$(sysctl -b machdep.efi_map 2>/dev/null | wc -c)" -gt 0; then echo UEFI; else echo BIOS; fi'
check hostname 'test "$(hostname)" = backotter && hostname'
check rootfs-ro 'mount | grep " on / (ufs, .*read-only" | cut -d" " -f1-3 | grep . && ! touch /.bko-rw-test 2>/dev/null'
check tmpfs 'for d in /etc /var /root /tmp; do mount | grep -q " on $d (tmpfs" || { echo "$d: not tmpfs"; exit 1; }; done; echo /etc /var /root /tmp'
check installer-gone '! grep -q "^installer:" /etc/master.passwd && grep -q "^root:\*:" /etc/master.passwd && echo "no installer, root locked"'
check pfi-gone 'test ! -e /etc/rc.d/pfi'
check tools 'for c in fdisk disklabel64 gpt newfs newfs_hammer2 hammer2 newfs_msdos mount_msdos cryptsetup lvm dmsetup camcontrol cpdup ssh; do command -v $c >/dev/null || { echo no $c; exit 1; }; done; echo all present'
# For whoever sits at the console (the user, 2027-01-01): bash with TAB completion, as
# bko-rescue's shell and the menu start it, and the usual small tools.
check user-tools 'for c in "bash --version" "ddrescue --version" "nano --version" "rsync --version" "smartctl --version" "less -V" "ifconfig lo0" "ping -c 1 127.0.0.1"; do $c >/dev/null 2>&1 </dev/null || { echo "$c fails"; exit 1; }; done; echo all run'
check menu-bash 'ENV=/var/run/backotter/shell-env bash --rcfile /usr/local/lib/backotter/bashrc -ic "complete -p -D && alias menu" >/dev/null 2>&1 </dev/null && echo "completion and the menu alias" || { echo "no bash, no completion or no menu alias"; exit 1; }'
check binaries 'restic-bko version | head -n 1 | grep backotter && rustic-bko --version | grep backotter'
check bko-holt 'bko-holt --version | grep "^bko-holt [0-9]"'
# bko-rescue (docs/design/rescue-tui.md, RT9): a tool every image carries, as bko-holt
# (the user, 2026-12-14), so an image without it fails; its own checks on this serial
# console: the raw-mode round trip, and a profile of a serial console drawing ASCII.
check bko-rescue 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --version | grep "^bko-rescue [0-9]"'
check rescue-tty 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --check-tty'
check rescue-profile 'sh /tmp/bko-checks.sh rescue-profile'
check dump-schemas 'sh /tmp/bko-checks.sh dump-schemas'
check holt-features 'sh /tmp/bko-checks.sh holt-features'
check network 'i=0; until a=$(ifconfig -a | awk "\$1 == \"inet\" && \$2 !~ /^127\./ { print \$2 }"); test -n "$a"; do i=$((i + 1)); test $i -lt 30 || exit 1; sleep 1; done; echo $a'
check console-screen 'ps -axo tt,command | awk "\$1 == \"v0\" && /backotter\/console/" | grep . && grep -q "^ttyv0.*getty bko.Pc" /etc/ttys'
check console-serial 'ps -axo tt,command | awk "\$1 == \"d0\" && /backotter\/console/" | grep . && { grep -q "^ttyd0.*getty bko.115200" /etc/ttys || { grep -q "^ttyd0.*getty bko.9600" /etc/ttys && echo "warning: ttyd0 at 9600 (an image before a1c5a0ea)"; }; }'
check root-shells 'test "$(grep -c "^ttyv[1-7].*getty al.Pc" /etc/ttys)" = 7 && ps -axo tt,command | awk "\$1 == \"v1\"" | grep csh'
check sshd-off-at-boot '! pgrep -x sshd >/dev/null && ! ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1'
check remote-access 'sh /tmp/bko-checks.sh remote-access'
check root-ssh-refused 'sh /tmp/bko-checks.sh root-ssh-refused'
check marker 'sh /tmp/bko-checks.sh marker'
check memory 'echo "$(( $(sysctl -n vm.stats.vm.v_free_count) * $(sysctl -n hw.pagesize) >> 20 )) MB free of $(( $(sysctl -n hw.physmem) >> 20 ))"'
