# Checks boot-test.py runs in the OpenBSD image's root shell (ksh as sh), one
# line at a time (keep each check on one line).  Each check prints one line:
# "BKO-CHECK <name> <ok|FAIL> <detail>".
check kernel 'sysctl -n kern.version | head -n 1'
check errata 'n=$(ls /var/syspatch 2>/dev/null | wc -l | tr -d " "); echo "$n syspatches: $(ls /var/syspatch 2>/dev/null | tr "\n" " ")"'
check root-device 'dmesg | grep "^root on"'
check hostname 'test "$(hostname)" = backotter && hostname'
check rootfs-ro 'mount | awk "\$3 == \"/\"" | grep "read-only"'
check mfs 'mount -t mfs | awk "{ printf \"%s \", \$3 }"; test "$(mount -t mfs | awk "{ print \$3 }" | sort | tr "\n" " ")" = "/dev /etc /home /root /tmp /var "'
check no-relink 'test ! -e /usr/share/relink && ! grep -q reorder_kernel /etc/rc && grep -x library_aslr=NO /etc/rc.conf.local'
check network 'i=0; until a=$(ifconfig -a | awk "\$1 == \"inet\" && \$2 != \"127.0.0.1\" { print \$2 }") && test -n "$a"; do i=$((i + 1)); test $i -lt 30 || exit 1; sleep 1; done; echo $a'
check console-screen 'grep "^ttyC0" /etc/ttys | grep -q backotter/autologin && ps -t C0 -o command= | grep -x "/bin/sh /usr/local/lib/backotter/console"'
check console-serial 'grep "^tty00" /etc/ttys | grep -q backotter/autologin && ps -t 00 -o command= | grep -x "/bin/sh /usr/local/lib/backotter/console"'
check softraid 'dmesg | grep -q "^softraid0 at root" && echo present'
check tools 'for c in fdisk disklabel newfs newfs_msdos fsck_ffs fsck_msdos mount_msdos bioctl vnconfig installboot growfs dump restore ssh sshd; do command -v $c >/dev/null || { echo missing $c; exit 1; }; done; echo all present'
# For whoever sits at the console (the user, 2027-01-01): bash with TAB completion, as
# bko-rescue's shell and the menu start it, and the usual small tools.
check user-tools 'for c in "bash --version" "ddrescue --version" "nano --version" "rsync --version" "smartctl --version" "less -V" "ifconfig lo0" "ping -c 1 127.0.0.1"; do $c >/dev/null 2>&1 </dev/null || { echo "$c fails"; exit 1; }; done; echo all run'
check menu-bash 'ENV=/var/run/backotter/shell-env bash --rcfile /usr/local/lib/backotter/bashrc -ic "complete -p -D && alias menu" >/dev/null 2>&1 </dev/null && echo "completion and the menu alias" || { echo "no bash, no completion or no menu alias"; exit 1; }'
check sshd-off-at-boot '! pgrep -x sshd >/dev/null && ! ls /etc/ssh/ssh_host_*_key >/dev/null 2>&1 && echo off, no host keys'
check remote-access '/usr/local/lib/backotter/remote-access >/tmp/ra.out 2>&1 || { tail -n 3 /tmp/ra.out; exit 1; }; pw=$(sed -n "s/^Password: \([^ ]*\).*/\1/p" /var/run/backotter/remote-access); printf "#!/bin/sh\necho %s\n" "$pw" >/tmp/askpass; chmod 700 /tmp/askpass; who=$(SSH_ASKPASS=/tmp/askpass SSH_ASKPASS_REQUIRE=force ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null backotter@127.0.0.1 whoami </dev/null 2>/tmp/ssh.err); if test "$who" = backotter; then echo "password login over SSH works"; else tail -n 3 /tmp/ssh.err; exit 1; fi'
check root-ssh-refused 'test -x /tmp/askpass && pgrep -x sshd >/dev/null || { echo "no askpass or no sshd to test with"; exit 1; }; SSH_ASKPASS=/tmp/askpass SSH_ASKPASS_REQUIRE=force ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o NumberOfPasswordPrompts=1 root@127.0.0.1 true </dev/null 2>/tmp/ssh-root.err; r=$?; rm -f /tmp/askpass; test $r -ne 0 && grep "Permission denied" /tmp/ssh-root.err'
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
check marker 'grep -q "\"platform\": \"openbsd\"" /.disk/backotter.json && sed -E -n "s/.*\"(image_id|release|kernel)\": \"([^\"]*)\".*/\2/p" /.disk/backotter.json | tr "\n" " "'
check memory 'top -b -d 1 | sed -n "s/^Memory: //p"'
