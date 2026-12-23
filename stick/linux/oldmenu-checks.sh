# Run instead of two-stick-checks.sh when boot-test.py --other-stick
# --no-esp-menu boots under UEFI: the booted stick (serial BKOBOOT) has no
# boot/grub on its EFI partition, as on an image from before ESP_CFG, so its
# GRUB searches every disk and finds the other stick's menu first (serial
# BKOOTHER, hostname=bkoothers).  The system comes up from the other stick,
# by design.  That menu must name no partition (no live-media=), and the
# guard must refuse (docs/design/ro-boot.md, "Two sticks").
check other-stick-first 'o=$(lsblk -dnro NAME,SERIAL | awk "\$2 == \"BKOOTHER\" { print \$1 }"); b=$(lsblk -dnro NAME,SERIAL | awk "\$2 == \"BKOBOOT\" { print \$1 }"); echo "other ${o:-none}, booted ${b:-none}"; test -n "$o" && test -n "$b" && test "$(printf "%s\n" "$o" "$b" | sort | head -n 1)" = "$o"'
check other-stick-menu 'h=$(grep -o "hostname=[^ ]*" /proc/cmdline); echo "$h"; test "$h" = hostname=bkoothers'
check no-live-media 'l=$(tr " " "\n" </proc/cmdline | grep "^live-media"); echo "${l:-no live-media=}"; test -z "$l"'
check stick-backup-refuses 'o=$(bko-stick-backup --dry-run 2>&1 </dev/null); r=$?; echo "exit $r: $(echo "$o" | grep -o "STOPPED: [^.]*" | head -n 1)"; test $r -ne 0 && echo "$o" | grep -q "STOPPED: another BackOtter stick is plugged in"'
