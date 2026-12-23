# Run after config-checks.sh when boot-test.py --other-stick attaches a second
# image (serial BKOOTHER, on virtio-scsi, so that Linux numbers it first; its menu
# says hostname=bkoothers) beside the stick it boots (serial BKOBOOT): the
# system must come up from the booted one, through its own menu
# (docs/design/ro-boot.md, "Two sticks").
check other-stick-first 'o=$(lsblk -dnro NAME,SERIAL | awk "\$2 == \"BKOOTHER\" { print \$1 }"); b=$(lsblk -dnro NAME,SERIAL | awk "\$2 == \"BKOBOOT\" { print \$1 }"); echo "other ${o:-none}, booted ${b:-none}"; test -n "$o" && test -n "$b" && test "$(printf "%s\n" "$o" "$b" | sort | head -n 1)" = "$o"'
check cdrom-on-booted-stick 's=$(findmnt -nro SOURCE /cdrom); d=$(lsblk -no PKNAME "$s" | head -n 1); n=$(lsblk -dno SERIAL "/dev/$d"); echo "/cdrom is $s on $d, serial ${n:-none}"; test "$n" = BKOBOOT'
check booted-image 'i=$(python3 -c "import json; print(json.load(open(\"/cdrom/.disk/backotter.json\"))[\"image_id\"])"); echo "/cdrom image $i, booted image @BOOTED_ID@"; test "$i" = "@BOOTED_ID@"'
check booted-stick-menu 'h=$(grep -o "hostname=[^ ]*" /proc/cmdline); echo "$h"; test "$h" = hostname=backotter'
