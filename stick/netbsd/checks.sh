# Checks boot-test.py --platform netbsd runs in the image's root shell, one
# line at a time (keep each check on one line, and lines short: NetBSD's tty
# takes 1 KB of input at most).  Each check prints one line:
# "BKO-CHECK <name> <ok|FAIL> <detail>".  /tmp/bko-ssh.sh logs in over SSH
# with the one-time password remote-access set: as backotter (must work), or
# as root (must be refused).
cat >/tmp/bko-ssh.sh <<'EOF'
pw=$(sed -n "s/^Password: \([^ ]*\).*/\1/p" /var/run/backotter/remote-access)
test -n "$pw" || { echo "no password in /var/run/backotter/remote-access"; exit 1; }
printf '#!/bin/sh\necho %s\n' "$pw" >/tmp/bko-askpass
chmod 700 /tmp/bko-askpass
SSH_ASKPASS=/tmp/bko-askpass SSH_ASKPASS_REQUIRE=force ssh -o StrictHostKeyChecking=no \
  -o UserKnownHostsFile=/dev/null -o NumberOfPasswordPrompts=1 "$1@127.0.0.1" whoami </dev/null 2>/tmp/bko-ssh.err
r=$?; rm -f /tmp/bko-askpass; exit $r
EOF
check kernel 'm=$(sed -n "s/.*\"kernel\": \"\([^\"]*\)\".*/\1/p" /.disk/backotter.json); echo "$(uname -sr) $(uname -v | cut -d" " -f3), marker $m"; test "$(uname -r)" = "$m"'
check hostname 'test "$(hostname)" = backotter && hostname'
check rootfs 'mount | grep " on / type ffs (.*read-only" && test "$(sysctl -n kern.root_device)" != "" && ! touch /.bko-w 2>/dev/null'
check rw-in-memory 'for d in etc var root home; do mount | grep -q " on /$d type null" || { echo "/$d: not a copy in memory"; exit 1; }; touch /$d/.bko-w && rm /$d/.bko-w || exit 1; done; mount | grep " on /dev type tmpfs" | cut -d" " -f1-5'
check rw-modes 'for x in /etc:drwxr-xr-x /var/tmp:drwxrwxrwt /tmp:drwxrwxrwt /root:drwxr-xr-x; do m=$(stat -f %Sp ${x%%:*}); test "$m" = ${x#*:} || { echo "${x%%:*} is $m"; exit 1; }; done; echo as on disk'
check network 'for i in $(seq 30); do a=$(ifconfig -a | awk "\$1 == \"inet\" && \$2 !~ /^127\\./ { print \$2 }"); test -n "$a" && { echo "$a"; exit 0; }; sleep 1; done; exit 1'
check console-screen 'ps -ax -o tty= -o command= | awk "/backotter\\/console/ { print \$1 }" | grep -E "^(tty)?E0\$"'
check console-serial 'ps -ax -o tty= -o command= | awk "/backotter\\/console/ { print \$1 }" | grep -E "^(tty)?00\$"'
check ttyE1-root-shell 'ps -ax -o tty= -o user= -o comm= | awk "\$1 ~ /^(tty)?E1\$/ && \$2 == \"root\" && \$3 ~ /sh\$/" | grep .'
check sshd-off-at-boot '! pgrep -x sshd >/dev/null && ! ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1 && echo "off, no host keys"'
check remote-access '/usr/local/lib/backotter/remote-access >/tmp/ra.out 2>&1 || { tail -n 3 /tmp/ra.out; exit 1; }; who=$(sh /tmp/bko-ssh.sh backotter); test "$who" = backotter && echo "password login over SSH works" || { tail -n 3 /tmp/bko-ssh.err; exit 1; }'
check root-ssh-refused '! sh /tmp/bko-ssh.sh root >/dev/null && grep -i -m 1 "denied" /tmp/bko-ssh.err'
check restic-bko 'restic-bko version'
check rustic-bko 'rustic-bko --version'
check bko-holt 'bko-holt --version | grep "^bko-holt [0-9]"'
# bko-rescue (docs/design/rescue-tui.md, RT9): a tool every image carries, as bko-holt
# (the user, 2026-12-14), so an image without it fails; its own checks on this serial
# console: the raw-mode round trip, and a profile of a serial console drawing ASCII.
check bko-rescue 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --version | grep "^bko-rescue [0-9]"'
check rescue-tty 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; bko-rescue --check-tty'
check rescue-profile 'command -v bko-rescue >/dev/null || { echo "no bko-rescue on this image (every image has one)"; exit 1; }; p=$(bko-rescue --profile) || exit 1; r=$(echo "$p" | sed -n "s/^rule //p"); l=$(echo "$p" | sed -n "s/^lines //p"); echo "rule $r; lines $l"; case $r in *"serial console"*) ;; *) exit 1 ;; esac; case $l in "ascii "*) ;; *) exit 1 ;; esac'
check dump-schemas 'd() { tr -d " \011\012\015" | sed -n "s/.*\"dump_schemas\":\(\[[0-9,]*]\).*/\1/p"; }; f=/.disk/backotter.json; m=$(d <$f); h=$(bko-holt --version --json | d); echo "marker ${m:-none}, bko-holt ${h:-none}"; test "$m" = "$h" && { test -n "$m" || ! grep -q dump_schemas $f; }'
check holt-features 'g() { tr -d " \011\012\015" | sed -n "s/.*\"$1\":\(\[[^]]*]\).*/\1/p"; }; f=/.disk/backotter.json; m=$(g holt_features <$f); h=$(bko-holt --version --json | g features); echo "marker ${m:-none}, bko-holt ${h:-none}"; { test "$m" = "$h" && test -n "$m"; } || { test -z "$m" && ! grep -q holt_features $f; }'
check tools 'for c in gpt dkctl disklabel fdisk newfs newfs_msdos fsck_ffs mount_msdos zpool zfs lvm raidctl cgdconfig ssh pax; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; echo all present'
# For whoever sits at the console (the user, 2027-01-01): bash with TAB completion, as
# bko-rescue's shell and the menu start it, and the usual small tools.
check user-tools 'for c in "bash --version" "ddrescue --version" "nano --version" "rsync --version" "smartctl --version" "less -V" "ifconfig lo0" "ping -c 1 127.0.0.1"; do $c >/dev/null 2>&1 </dev/null || { echo "$c fails"; exit 1; }; done; echo all run'
check menu-bash 'ENV=/var/run/backotter/shell-env bash --rcfile /usr/local/lib/backotter/bashrc -ic "complete -p -D && alias menu" >/dev/null 2>&1 </dev/null && echo "completion and the menu alias" || { echo "no bash, no completion or no menu alias"; exit 1; }'
check marker 'f=/.disk/backotter.json; grep -q "\"platform\": \"netbsd\"" $f && grep -q "\"zfs\": null" $f && sed -n -E "s/.*\"(image_id|release)\": \"([^\"]*)\".*/\\2/p" $f | tr "\n" " "'
check ro-boot-raidframe 'v=$(echo "x/d raidautoconfig" | crash 2>/dev/null | sed -n "s/^raidautoconfig: *//p"); r=$(sysctl -n hw.disknames | tr " " "\n" | grep "^raid"); echo "raidautoconfig ${v:-?}, raid devices: ${r:-none}"; test "$v" = 0 && test -z "$r"'
check memory 'echo "$(($(sysctl -n hw.physmem64) / 1048576)) MB; in memory: $(df -k /.backotter-rw | awk "NR == 2 { print \$3 }") KB"'
