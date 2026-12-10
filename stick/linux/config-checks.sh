# Run after checks.sh when the image is attached as a USB stick (a CD has no
# partitions).
#
# Finds the config partition the way docs/design/stick-config.md says: on the
# disk casper mounted at /cdrom only (run from RAM, the stick live_medium
# names), as the marker describes it.  "rw" also
# checks stick.json, writes a file and reads it back after remounting.
cat >/run/bko-config.sh <<'EOF'
src=$(findmnt -n -o SOURCE /cdrom) || { echo "nothing mounted on /cdrom"; exit 1; }
# Run from RAM (toram), /cdrom is a tmpfs: the stick is the one bko-stick-lib's live_medium names (docs/design/rescue-ram.md, R3c).
where="/cdrom is $src"
if ! test -b "$src"; then
  where="/cdrom is $src (run from RAM)"
  src=$(bash -c '. /usr/local/bin/bko-stick-lib && live_medium') || { echo "$where, and live_medium finds no stick"; exit 1; }
  where="$where, live_medium names $src"
fi
parent=$(lsblk -no PKNAME "$src" | head -n 1)
disk=/dev/${parent:-${src#/dev/}}
eval "$(python3 -c 'import json; m = json.load(open("/cdrom/.disk/backotter.json")); p = m["config_partition"]; print("num=%s sectors=%s label=%s serial=%s image_id=%s" % (p["number"], p["sectors"], p["label"], p["fat_serial"], m["image_id"]))')"
part=
for f in /sys/class/block/${disk#/dev/}/*/partition; do
  test "$(cat "$f")" = "$num" && part=/dev/$(basename "$(dirname "$f")")
done
test -n "$part" || { echo "no partition $num on $disk ($where)"; exit 1; }
test "$(cat /sys/class/block/${part#/dev/}/size)" = "$sectors" || { echo "$part: not $sectors sectors"; exit 1; }
test "$(blkid -o value -s TYPE "$part")" = vfat || { echo "$part: not FAT"; exit 1; }
test "$(blkid -o value -s LABEL "$part")" = "$label" || { echo "$part: label is not $label"; exit 1; }
test "$(blkid -o value -s UUID "$part")" = "$serial" || { echo "$part: serial is not $serial"; exit 1; }
case ${1:-find} in
find) echo "$where; config is $part, $label $serial" ;;
rw)
  mnt=/run/bko-cfg; mkdir -p $mnt
  mount -o flush,nosuid,nodev,noexec "$part" $mnt || exit 1
  got=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["image_id"])' $mnt/backotter/stick.json)
  test "$got" = "$image_id" || { umount $mnt; echo "stick.json is for image $got"; exit 1; }
  stamp=$(date -u +%FT%TZ)
  echo "$stamp" >$mnt/backotter/boot-test.txt && sync && umount $mnt || exit 1
  mount -o ro "$part" $mnt || exit 1
  test "$(cat $mnt/backotter/boot-test.txt)" = "$stamp"; r=$?
  ls $mnt/backotter | tr "\n" " "; umount $mnt; exit $r ;;
settings)
  mnt=/run/bko-cfg; mkdir -p $mnt
  mount -o ro "$part" $mnt || exit 1
  # An image before 8903893c (settings.json since) ships settings.toml: its format and schema lines.
  o=$mnt/backotter/settings.toml
  if test ! -e $mnt/backotter/settings.json && test -e $o; then
    grep -qx 'format = "backotter-settings"' $o && grep -qx 'schema = 1' $o; r=$?
    test $r -eq 0 && echo "warning: settings.toml, no settings.json (an image before 8903893c); format backotter-settings, schema 1"
    umount $mnt; exit $r
  fi
  python3 - $mnt/backotter/settings.json <<'PY'; r=$?
import json, sys
raw = open(sys.argv[1], "rb").read()
s = json.loads(raw.decode("utf-8-sig"))
assert (s["format"], s["schema"], s["name"], s["machines"]) == ("backotter-settings", 1, None, {}), s
# What README.txt tells a user to do, saved by an editor that adds a byte-order mark.
s["name"] = "drawer stick"
s["machines"]["0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90"] = {"repository_url": "sftp://nas.local/backotter/lovelace"}
e = json.loads(("\ufeff" + json.dumps(s, indent=2)).encode().decode("utf-8-sig"))
assert e["name"] == "drawer stick" and len(e["machines"]) == 1, e
print("format backotter-settings, schema 1; parses as shipped and as edited per README.txt")
PY
  umount $mnt; exit $r ;;
esac
EOF
check config-partition 'sh /run/bko-config.sh find'
check config-rw 'sh /run/bko-config.sh rw'
check config-settings 'sh /run/bko-config.sh settings'
# GRUB pins casper to the stick it was loaded from (docs/design/ro-boot.md,
# "Two sticks"): live-media= is /cdrom's partition, by its PARTUUID, and
# /cdrom's source the kernel's name for it (bko-holt stick reads it).
check live-media 'p=$(tr " " "\n" </proc/cmdline | sed -n "s|^live-media=/dev/disk/by-partuuid/||p"); t=$(tr " " "\n" </proc/cmdline | sed -n "s|^live-media-timeout=||p"); s=$(findmnt -nro SOURCE /cdrom); u=$(lsblk -no PARTUUID $s); echo "live-media ${p:-none} (timeout ${t:-none}), /cdrom $s ${u:-no PARTUUID}"; test -n "$p" && test "$p" = "$u" && test -n "$t" && test "$(readlink -f $s)" = "$s"'
