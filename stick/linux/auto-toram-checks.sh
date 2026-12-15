# Run after toram-checks.sh when boot-test.py --default-restore boots the top
# "Restore this PC" (toram bko.lowmem=auto bko.restore) in a guest with 2.5 GiB
# of MemTotal or more (docs/design/boot-menu.md, "Automatic low-RAM mode"): the
# RAM copy happened as before (toram-checks.sh), no mark, so no low-RAM mode:
# lowmem_mode is off, lowmem_cap caps nothing, and zram0 is half of RAM.
check auto-cmdline 'w=$(tr " " "\n" </proc/cmdline); echo "$w" | grep -E "^(toram|bko\.lowmem.*|bko\.restore)$" | tr "\n" " "; echo "$w" | grep -qx toram && echo "$w" | grep -qx bko.lowmem=auto && echo "$w" | grep -qx bko.restore && ! echo "$w" | grep -qxE "bko[.](lowmem|stick-backup|stick-restore)"'
check auto-memtotal 'k=$(awk "/^MemTotal:/{print \$2}" /proc/meminfo); echo "MemTotal $k kB, the edge 2621440"; test "$k" -ge 2621440'
check auto-no-mark 'if test -e /run/backotter-lowmem; then echo "/run/backotter-lowmem: $(cat /run/backotter-lowmem)"; false; else echo "no /run/backotter-lowmem"; fi'
check auto-lowmem-mode 'o=$(bash -c "LOG=/dev/null; . /usr/local/bin/bko-stick-lib && lowmem_mode"); echo "lowmem_mode: ${o:-off}"; test -z "$o"'
check auto-thread-cap 'o=$(env -u BKO_ARCHIVER_THREADS -u GOMAXPROCS -u RAYON_NUM_THREADS bash -c "LOG=/dev/null; . /usr/local/bin/bko-stick-lib && lowmem_cap && echo T=\$BKO_ARCHIVER_THREADS G=\$GOMAXPROCS R=\$RAYON_NUM_THREADS" 2>&1); echo "$o" | tr "\n" " "; echo "$o" | grep -qx "T= G= R="'
check auto-zram 'm=$(awk "/^MemTotal:/{print int(\$2 / 1024)}" /proc/meminfo); z=$(($(cat /sys/block/zram0/disksize) / 1048576)); w=$((m / 2)); test $w -gt 8192 && w=8192; echo "zram0 $z MiB, RAM $m MiB, half $w"; ! test -e /run/systemd/zram-generator.conf.d/90-backotter-lowmem.conf && test $((z - w)) -le 2 && test $((w - z)) -le 2'
check auto-boot-run 'test -d /run/backotter/boot-backup && test -e /run/backotter/boot-backup/ended && echo "the restore the boot started has ended (m at its question)"'
