# Run after config-checks.sh when boot-test.py --default-restore boots the top
# "Restore this PC" (toram bko.lowmem=auto bko.restore) in a guest with under
# 2.5 GiB of MemTotal (docs/design/boot-menu.md, "Automatic low-RAM mode"): the
# initrd's copy_live_to skipped the RAM copy and left /run/backotter-lowmem, so
# casper went on from the stick (partition 1 stays /cdrom), and the system is
# in low-RAM mode: bko-stick-lib's lowmem_mode says so, lowmem_cap caps the
# archiver at 2 threads, and zram0 is all of RAM (lowmem-zram's drop-in).
check auto-cmdline 'w=$(tr " " "\n" </proc/cmdline); echo "$w" | grep -E "^(toram|bko\.lowmem.*|bko\.restore)$" | tr "\n" " "; echo "$w" | grep -qx toram && echo "$w" | grep -qx bko.lowmem=auto && echo "$w" | grep -qx bko.restore && ! echo "$w" | grep -qxE "bko[.](lowmem|stick-backup|stick-restore)"'
check auto-memtotal 'k=$(awk "/^MemTotal:/{print \$2}" /proc/meminfo); echo "MemTotal $k kB, the edge 2621440"; test "$k" -lt 2621440'
check auto-no-ram-copy 's=$(findmnt -nro SOURCE /cdrom); t=$(findmnt -nro FSTYPE /cdrom); echo "/cdrom: $t on ${s:-nothing}"; test "$t" = iso9660 && test -b "$s"'
check auto-mark 'm=$(cat /run/backotter-lowmem 2>&1); echo "/run/backotter-lowmem: $m"; case $m in ""|*[!0-9]*) false ;; *) test "$m" -lt 2621440 ;; esac'
check auto-lowmem-mode 'o=$(bash -c "LOG=/dev/null; . /usr/local/bin/bko-stick-lib && lowmem_mode"); echo "lowmem_mode: ${o:-off}"; test "$o" = "automatic: under 2.5 GiB of RAM"'
check auto-thread-cap 'o=$(env -u BKO_ARCHIVER_THREADS -u GOMAXPROCS -u RAYON_NUM_THREADS bash -c "LOG=/dev/null; . /usr/local/bin/bko-stick-lib && lowmem_cap && echo T=\$BKO_ARCHIVER_THREADS G=\$GOMAXPROCS R=\$RAYON_NUM_THREADS" 2>&1); echo "$o" | tr "\n" " "; echo "$o" | grep -qx "T=2 G=2 R=2"'
check auto-zram 'm=$(awk "/^MemTotal:/{print int(\$2 / 1024)}" /proc/meminfo); z=$(($(cat /sys/block/zram0/disksize) / 1048576)); d=$(grep -h "^zram-size" /run/systemd/zram-generator.conf.d/90-backotter-lowmem.conf 2>/dev/null); echo "zram0 $z MiB, RAM $m MiB; drop-in: ${d:-none}"; test -n "$d" && test $((z - m)) -le 2 && test $((m - z)) -le 2'
check auto-boot-run 'test -d /run/backotter/boot-backup && test -e /run/backotter/boot-backup/ended && echo "the restore the boot started has ended (m at its question)"'
