# Run when boot-test.py --swap-disk attaches a disk (serial BKOSWAP) whose GPT
# partition 1 is a Linux swap partition (docs/design/rescue-ram.md, R4): the
# rescue system sees it and never turns it on.
check swap-disk-left-off 'd=$(lsblk -dnro NAME,SERIAL | awk "\$2 == \"BKOSWAP\" { print \$1 }"); p=$(lsblk -lnpo NAME,TYPE "/dev/$d" 2>/dev/null | awk "\$2 == \"part\" { print \$1; exit }"); t=$(blkid -p -o value -s TYPE "$p" 2>/dev/null); echo "${d:-no BKOSWAP disk}: ${p:-no partition} ${t:-?}, $(grep -c "^$p " /proc/swaps) time(s) in /proc/swaps"; test -n "$p" && test "$t" = swap && ! grep -q "^$p " /proc/swaps'
