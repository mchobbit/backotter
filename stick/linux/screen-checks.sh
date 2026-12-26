# Checks boot-test.py --screen runs in the Linux image's root shell (on the serial getty the
# screen transport starts: docs/design/plymouth.md, "Tests"), one line at a time (keep each
# check on one line), after checks.sh.  Each line starts with a tag, and is typed (without it)
# only on such a boot: [splash] a splash boot (other>bko-rescue, -toram), [splash-toram] its
# run from RAM, [splash-bios] under BIOS; [safe] the safe graphics boot, [safe-bios] under BIOS.
# The splash's kernel words (make-img.sh's SCREEN) and plymouth-start.service run.
[splash] check splash-boot 'c=" $(cat /proc/cmdline) "; for w in quiet splash loglevel=3 systemd.show_status=true plymouth.splash=bko plymouth.use-simpledrm=2; do case $c in *" $w "*) ;; *) echo "no $w on the command line"; exit 1 ;; esac; done; r=$(systemctl show -P ConditionResult plymouth-start.service); a=$(cat /sys/class/tty/console/active); echo "SCREEN words; plymouth-start.service condition $r; consoles: $a"; test "$r" = yes && test "$a" = tty0'
# plymouth has quit: no daemon answers, plymouth-quit-wait.service ended with success, and
# getty@tty1 (the console) started after it (spec: "Hand-off to the console on tty1").
[splash] check splash-quit 'timeout 5 plymouth --ping >/dev/null 2>&1; p=$?; r=$(systemctl show -P Result plymouth-quit-wait.service); a=$(systemctl show -P ActiveEnterTimestampMonotonic plymouth-quit-wait.service); g=$(systemctl show -P InactiveExitTimestampMonotonic getty@tty1.service); echo "plymouth --ping: $p; plymouth-quit-wait.service $r, done at ${a:-0} us; getty@tty1 started at ${g:-0} us"; test "$p" != 0 && test "$r" = success && test "${a:-0}" -gt 0 && test "${g:-0}" -ge "${a:-0}"'
# The initrd's splash watchdog did its job (spec: "Failure visibility"): the kernel log has it
# watching plymouthd, seeing the switch to the real root and plymouthd's quit, once each, and no
# kill; and no process of it is left ([b]: not this check's own shell).  A watchdog that never
# started, or died on the way, leaves a line out, and that fails.
[splash] check splash-watchdog 'w=$(dmesg | grep -F "backotter-splash-watchdog: "); n() { echo "$w" | grep -c "backotter-splash-watchdog: $1"; }; s=$(n "watching plymouthd (pid "); r=$(n "the switch to the real root, seen at "); q=$(n "plymouthd (pid [0-9]*) has quit "); k=$(n ".*SIGKILL)"); p=$(grep -la "init-premount/[b]ackotter-splash-watchdog" /proc/[0-9]*/cmdline 2>/dev/null | tr "\n" " "); echo "kernel log: watching $s, the switch $r, plymouthd quit $q, kills $k; processes left: ${p:-none}"; echo "$w" | sed "s/backotter-splash-watchdog: //" | tail -n 2; test "$s" = 1 && test "$r" = 1 && test "$q" = 1 && test "$k" = 0 && test -z "$p"'
# tty1's font (the launcher's pick: docs/design/plymouth.md, "Console font", OQ20): the
# tallest Uni2-Terminus that leaves 80x24 on QEMU's screen (@SCREEN_PX@: boot-test.py's
# screendump of the console, WIDTHxHEIGHT), the doubled 32x16 (32x64) first; and tty1's cells
# are that screen's in that font (fbcon on the whole screen).  showconsolefont -i says
# WIDTHxHEIGHTxCOUNT (kbd 2.6 and later) or "width"/"height" lines.
[splash] check console-font 's="@SCREEN_PX@"; i=$(showconsolefont -C /dev/tty1 -i 2>&1 | tr "\n" " "); w=$(echo "$i" | sed -n "s/^\([0-9]*\)x\([0-9]*\)x.*/\1/p"); h=$(echo "$i" | sed -n "s/^\([0-9]*\)x\([0-9]*\)x.*/\2/p"); test -n "$w" || { w=$(echo "$i" | sed -n "s/.*[Ww]idth[^0-9]*\([0-9]*\).*/\1/p"); h=$(echo "$i" | sed -n "s/.*[Hh]eight[^0-9]*\([0-9]*\).*/\1/p"); }; set -- $(stty -F /dev/tty1 size 2>/dev/null); r=${1:-0} c=${2:-0}; test -n "$w" && test -n "$h" || { echo "showconsolefont -C /dev/tty1 -i: $i"; exit 1; }; case $s in [0-9]*x[0-9]*) x=${s%x*} y=${s#*x} ;; *) echo "no screen size from the host: $s"; exit 1 ;; esac; e=$(awk -v X=$x -v Y=$y "BEGIN { if (int(X / 32) >= 80 && int(Y / 64) >= 24) { print \"32x64\"; exit } n = split(\"16x32 14x28 12x24 11x22 10x20 10x18 8x16 8x14\", f, \" \"); for (i = 1; i <= n; i++) { split(f[i], d, \"x\"); if (int(X / d[1]) >= 80 && int(Y / d[2]) >= 24) { print f[i]; exit } } print \"none\" }"); echo "the screen ${x}x${y}; tty1: ${c}x${r} cells of ${w}x${h}; the rule: $e, $((x / w))x$((y / h)) cells"; test "${w}x${h}" = "$e" && test "$c" = $((x / w)) && test "$r" = $((y / h))'
# The RAM copy's bar (spec: "Run from RAM"): make-img.sh's copy_live_to patch wrote a line
# "UPTIME KIB TOTAL_KIB PERCENT" each second; PERCENT never falls, and ends at 100 (cp's
# copy whole).
[splash-toram] check toram-progress 'f=/run/backotter-toram-progress; test -s $f || { echo "no $f"; exit 1; }; awk "{ n++; p = \$4 + 0; if (n == 1) first = p; else if (p < last) bad = 1; last = p; t = \$1 } END { printf \"%d lines, %d%% to %d%% (the last at %s s of uptime)\", n, first, last, t; if (bad) printf \", and it fell\"; exit !(n >= 2 && first < 100 && last == 100 && !bad) }" $f'
# Not a look at the boot: it sets up splash-shutdown (boot-test.py, after the stick is pulled).
# reads-from-ram (toram-pulled-checks.sh) drops the page cache, so plymouth-poweroff's plymouthd
# starts cold and is up only as everything else has stopped: the splash then shows for less than
# the screendumps' step, some of the time.  This unit's stop holds the power-off until
# plymouth-poweroff.service is up (its show-splash has returned; 15 s at most), and 2 s more.
[splash-toram] check shutdown-hold 'systemd-run -q --unit=bko-shutdown-hold -p Type=oneshot -p RemainAfterExit=yes -p TimeoutStopSec=25 -p "ExecStop=/bin/bash -c \"until ((SECONDS >= 15)) || timeout 2 systemctl -q is-active plymouth-poweroff.service; do sleep 0.2; done; sleep 2\"" /bin/true; a=$(systemctl show -P ActiveState bko-shutdown-hold.service); e=$(systemctl show -P ExecStop bko-shutdown-hold.service); echo "bko-shutdown-hold.service $a; its stop: ${e:-nothing}"; test "$a" = active && case $e in *"is-active plymouth-poweroff.service"*) ;; *) exit 1 ;; esac'
# BIOS: GRUB handed the kernel a VBE framebuffer (gfxpayload=keep), which sysfb made a
# simpledrm device (spec: "GRUB theme", OQ8); the initrd's bochs may take over later.
[splash-bios] check bios-simpledrm 'test ! -d /sys/firmware/efi || { echo "an EFI boot"; exit 1; }; l=$(dmesg | grep -m 1 "Initialized simpledrm"); echo "${l:-no simpledrm in the kernel log}"; test -n "$l"'
# Safe graphics (spec: OQ5): the plain text boot, no splash, no quiet, nomodeset; plymouth
# skipped by its condition.
[safe] check safe-plain 'c=" $(cat /proc/cmdline) "; for w in splash quiet; do case $c in *" $w "*) echo "$w on the command line"; exit 1 ;; esac; done; case $c in *" nomodeset "*) ;; *) echo "no nomodeset"; exit 1 ;; esac; r=$(systemctl show -P ConditionResult plymouth-start.service); s=$(systemctl show -P ActiveState plymouth-start.service); echo "nomodeset, no splash, no quiet; plymouth-start.service $s, condition $r"; test "$s" = inactive && test "$r" = no'
# Under BIOS, VGA text (gfxpayload=text): vgacon, and no DRM card at all (no VBE framebuffer
# for simpledrm, and nomodeset keeps bochs off).
[safe-bios] check safe-vgacon 'n=$(cat /sys/class/vtconsole/vtcon*/name 2>/dev/null | tr "\n" ";"); d=$(ls /dev/dri 2>/dev/null | tr "\n" " "); echo "consoles: $n DRM: ${d:-none}"; case $n in *"VGA+"*) ;; *) exit 1 ;; esac; test -z "$d"'
