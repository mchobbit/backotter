#!/usr/bin/env bash
# Compare a guest's dracut initramfs on two of its disk images: the source's
# and the restored one.  fsmeta and judge leave the remade image out (a boot
# stage's file), so this is what shows its etc/crypttab and etc/cmdline.d
# (docs/design/centos.md, "The swap's crypttab line").
#
# Usage: sudo initramfs-compare.sh [--key FILE] SOURCE_IMAGE RESTORED_IMAGE OUT_DIR
#
# Run as root on a farm host, with both VMs off.  Each image is mounted read-only in turn
# (vm-mount --ro, with its nbd lock), its /boot/initramfs-*.img copied to
# OUT_DIR/{source,restored}/ (not kdump's, which kdumpctl remakes at a boot)
# and it is unmounted again.  The copies are unpacked here by unmkinitramfs.
# In OUT_DIR, for each image NAME: NAME.crypttab.diff, NAME.cmdline.diff
# (etc/cmdline.d, each file with its name), NAME.modules.diff (dracut's
# modules) and NAME.files.diff (every path), each empty when the same.
#
# Exit 0: every image is on both, with the same crypttab and cmdline.d (a
# difference in the modules and files is printed, not judged: the restored
# image has the rescue machine's drivers too).  1: one differs.  2: it
# couldn't compare.
set -uo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "initramfs-compare: $*" >&2; exit 2; }
key=()
if [[ ${1:-} == --key ]]; then
    [[ -r ${2:-} ]] || die "no key file ${2:-}"
    key=(--key "$2"); shift 2
fi
[[ $# -eq 3 ]] || die "usage: sudo $0 [--key FILE] SOURCE_IMAGE RESTORED_IMAGE OUT_DIR"
[[ $EUID -eq 0 ]] || die "run as root"
[[ -f $1 && -f $2 ]] || die "no image $1 or $2"
[[ ! -e $3 ]] || die "$3 exists"
command -v unmkinitramfs >/dev/null || die "no unmkinitramfs (initramfs-tools-core)"
src=$1 dst=$2
mkdir -p "$3" || exit 2
out=$(cd "$3" && pwd) mnt=""
trap '[[ -z $mnt ]] || "$HERE/../vm-umount" "$mnt" >/dev/null 2>&1; rm -rf "$out/mnt" "$out/tree"' EXIT

take() {  # SIDE IMAGE: its initramfs images into OUT/SIDE
    local f n=0
    mkdir -p "$out/mnt" "$out/$1"; mnt=$out/mnt
    "$HERE/../vm-mount" --ro "${key[@]}" "$2" "$mnt" >"$out/$1-mount.log" 2>&1 || die "can't mount $2 ($out/$1-mount.log)"
    for f in "$mnt"/boot/initramfs-*.img; do
        [[ -f $f && $f != *kdump.img ]] || continue
        cp "$f" "$out/$1/" || die "can't copy $f"
        n=$((n + 1))
    done
    "$HERE/../vm-umount" "$mnt" >>"$out/$1-mount.log" 2>&1 || die "can't unmount $2 ($out/$1-mount.log)"
    mnt=""
    ((n > 0)) || die "$2 has no /boot/initramfs-*.img"
}

facts() {  # SIDE NAME: what it holds, in OUT/SIDE/NAME.{crypttab,cmdline,modules,files}
    local t=$out/tree b=$out/$1/$2 d f
    rm -rf "$t"
    unmkinitramfs "$b" "$t" 2>"$b.err" || die "can't unpack $b ($b.err)"
    # With a microcode archive in front, the rest is in main/.
    d=$t; [[ ! -d $t/main ]] || d=$t/main
    [[ -e $d/usr/lib/dracut || -e $d/lib/dracut ]] || die "$b isn't a dracut image"
    { [[ ! -f $d/etc/crypttab ]] || cat "$d/etc/crypttab"; } >"$b.crypttab"
    for f in "$d"/etc/cmdline.d/*; do [[ ! -f $f ]] || { echo "# ${f##*/}"; cat "$f"; }; done >"$b.cmdline"
    sort "$d"/usr/lib/dracut/modules.txt >"$b.modules" 2>/dev/null || sort "$d"/lib/dracut/modules.txt >"$b.modules"
    (cd "$d" && find . -printf '%P %y %m %u:%g %l\n') | LC_ALL=C sort >"$b.files"
}

take source "$src"
take restored "$dst"
rc=0
while read -r n; do
    if [[ ! -f $out/source/$n || ! -f $out/restored/$n ]]; then
        echo "FAIL $n: only on one of the two"; rc=1; continue
    fi
    facts source "$n"; facts restored "$n"
    for k in crypttab cmdline modules files; do
        diff -u --label "source $n $k" --label "restored $n $k" "$out/source/$n.$k" "$out/restored/$n.$k" >"$out/$n.$k.diff"
        case $?:$k in
        0:*) echo "ok   $n: $k the same ($(wc -l <"$out/source/$n.$k") lines)" ;;
        1:crypttab | 1:cmdline) echo "FAIL $n: $k differs"; cat "$out/$n.$k.diff"; rc=1 ;;
        1:*) echo "note $n: $k differs: $(grep -c '^-[^-]' "$out/$n.$k.diff") only the source's, $(grep -c '^+[^+]' "$out/$n.$k.diff") only the restored one's ($out/$n.$k.diff)" ;;
        *) die "diff of $n's $k" ;;
        esac
    done
done < <(cd "$out" && find source restored -name '*.img' -printf '%f\n' | sort -u)
exit "$rc"
