# Run after config-checks.sh when boot-test.py --toram boots the "run from RAM"
# serial entry (docs/design/rescue-ram.md, R3): casper copied the squashfs
# files and .disk/ into a tmpfs at /cdrom and let go of the stick's partition
# 1, and the stick tools find the stick by bko-stick-lib's live_medium, the
# partition the command line's live-media= names.  toram-ram-used records what
# the copy holds in RAM.  /run/bko-stick-disk is for toram-pulled-checks.sh.
check toram-cmdline 'tr " " "\n" </proc/cmdline | grep -qx toram && echo "toram on the command line"'
check cdrom-in-ram 't=$(findmnt -nro FSTYPE /cdrom); c=$(cd /cdrom && LC_ALL=C ls -A | tr "\n" " "); n=$(cd /cdrom/casper && ls | grep -vc "\.squashfs$"); echo "/cdrom: $t holding ${c:-nothing}($(ls /cdrom/casper | tr "\n" " ")); $n not squashfs"; test "$t" = tmpfs && test "$c" = ".disk casper " && test "$n" = 0'
check toram-ram-used 'u=$(df -k --output=used /cdrom | tail -n 1 | tr -d " "); z=$(df -k --output=size /cdrom | tail -n 1 | tr -d " "); echo "the RAM copy holds $((u / 1024)) MiB, in a tmpfs of $((z / 1024)) MiB; $(free -m | awk "/Mem:/{print \$3 \" MB used of \" \$2}")"; test "$u" -gt 0'
check live-medium 'p=$(bash -c ". /usr/local/bin/bko-stick-lib && live_medium"); u=$(tr " " "\n" </proc/cmdline | sed -n "s|^live-media=/dev/disk/by-partuuid/||p"); n=$(cat "/sys/class/block/${p#/dev/}/partition" 2>/dev/null); d=$(lsblk -no PKNAME "$p" 2>/dev/null | head -n 1); echo "$d" >/run/bko-stick-disk; echo "live_medium ${p:-none} (partition ${n:-none} of ${d:-none}), live-media ${u:-none}"; test -n "$d" && test "$n" = 1 && test "$(readlink -f "/dev/disk/by-partuuid/$u")" = "$p"'
check stick-p1-unmounted 'p=$(bash -c ". /usr/local/bin/bko-stick-lib && live_medium"); m=$(findmnt -rn -S "$p" -o TARGET | tr "\n" " "); echo "${p:-none} mounted at: ${m:-nothing}"; test -n "$p" && test -z "$m"'
check find-stick 'o=$(bash -c "LOG=/dev/null RUN=/run/backotter; . /usr/local/bin/bko-stick-lib; find_stick && echo STICK=\$STICK CONFIG=\$CONFIG_DEV" 2>&1); echo "$o" | tail -n 2 | tr "\n" " "; echo "$o" | grep -q "^STICK=[a-z].* CONFIG=/dev/"'
