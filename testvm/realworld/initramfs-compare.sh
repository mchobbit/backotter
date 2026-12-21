#!/usr/bin/env bash
# Compare a guest's dracut initramfs on two of its disk images: the source's
# and the restored one.  fsmeta and judge leave the remade image out (a boot
# stage's file), so this is what shows its etc/crypttab and etc/cmdline.d
# (docs/design/centos.md, "The swap's crypttab line").
#
# Usage: sudo initramfs-compare.sh [--key FILE] [--want-crypttab N]
#            SOURCE_IMAGE RESTORED_IMAGE OUT_DIR
#
# --want-crypttab N: etc/crypttab must also have N lines in every image of
# both disks, a 0-rescue one apart (generic, so it has none); without it,
# two images that both lack the file count as the same.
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
# image has the rescue machine's drivers too).  1: one differs, or hasn't N
# lines.  2: it couldn't compare.  If a disk can't be unmounted again, it
# stays mounted on OUT_DIR/mnt, and the command to finish by hand is printed.
set -uo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
die() { echo "initramfs-compare: $*" >&2; exit 2; }
key=() want=""
while [[ ${1:-} == --* ]]; do
    case $1 in
    --key) [[ -r ${2:-} ]] || die "no key file ${2:-}"; key=(--key "$2") ;;
    --want-crypttab) [[ ${2:-} =~ ^[1-9][0-9]*$ ]] || die "--want-crypttab takes a number of lines, 1 or more"; want=$2 ;;
    *) die "no option $1" ;;
    esac
    shift 2
done
[[ $# -eq 3 ]] || die "usage: sudo $0 [--key FILE] [--want-crypttab N] SOURCE_IMAGE RESTORED_IMAGE OUT_DIR"
[[ $EUID -eq 0 ]] || die "run as root"
[[ -f $1 && -f $2 ]] || die "no image $1 or $2"
[[ ! -e $3 ]] || die "$3 exists"
command -v unmkinitramfs >/dev/null || die "no unmkinitramfs (initramfs-tools-core)"
src=$1 dst=$2
mkdir -p "$3" || exit 2
out=$(cd "$3" && pwd) mnt=""

# shellcheck disable=SC2317 # the trap's
cleanup() {  # never rm -rf's the mount point: it may still be the guest's disk
    local said
    rm -rf "${out:?}/tree"
    if [[ -n $mnt ]] && ! said=$("$HERE/../vm-umount" "$mnt" 2>&1); then
        # Nothing to undo when vm-mount itself failed and undid its work.
        if [[ $said != *"was not mounted by vm-mount"* ]] || mountpoint -q "$mnt"; then
            echo "initramfs-compare: couldn't undo vm-mount ($said): a disk may still be on $mnt; finish with: sudo $(realpath "$HERE/..")/vm-umount $mnt" >&2
            return
        fi
    fi
    [[ ! -d $out/mnt ]] || rmdir "$out/mnt" || echo "initramfs-compare: $out/mnt left as it is" >&2
}
trap cleanup EXIT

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
    [[ -s $b.modules ]] || die "$b lists no dracut modules"
    (cd "$d" && find . -printf '%P %y %m %u:%g %l\n') | LC_ALL=C sort >"$b.files"
}

take source "$src"
take restored "$dst"
rc=0 counted=0
while read -r n; do
    if [[ ! -f $out/source/$n || ! -f $out/restored/$n ]]; then
        echo "FAIL $n: only on one of the two"; rc=1; continue
    fi
    facts source "$n"; facts restored "$n"
    if [[ -n $want && $n != *-0-rescue-* ]]; then
        counted=$((counted + 1))
        for k in source restored; do
            l=$(wc -l <"$out/$k/$n.crypttab")
            [[ $l -eq $want ]] || { echo "FAIL $n: the $k image's crypttab has $l lines, not $want"; rc=1; }
        done
    fi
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
[[ -z $want || $counted -gt 0 ]] || die "no image to have $want crypttab lines"
exit "$rc"
