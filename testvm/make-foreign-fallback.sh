#!/usr/bin/env bash
# Make a private UEFI guest whose ESP's fallback loader (EFI/BOOT/BOOTX64.EFI
# and what is beside it) is ANOTHER system's, from an Ubuntu guest of the
# farm, which is only read: the disk of a dual boot with Debian, for
# HoltTest1 (holttest1d/ht1.sh) of what bko-holt load's grub-install does to
# that fallback.  Ubuntu's grub-install writes the fallback path by default;
# load must leave another system's as restored (--no-extra-removable).  And
# (case other) of the directory load writes GRUB into when the guest was
# started through that other system's boot entry, and (case lost) of the
# boot order load leaves when the other system's entry is first and its
# system isn't in the backup.
#
# Usage: ./make-foreign-fallback.sh --case nvram|fallback|other|lost [--debian DIR] NAME BASE_DIR WORK_DIR
#   e.g. ./make-foreign-fallback.sh --case nvram ubuntu24-ffb-nvram \
#            ~/backotter-work/vms/ubuntu24-uefi /bkoscratch/gfb-wt/vms/ubuntu24-ffb-nvram
#
# NAME is the new guest: ubuntu..., as ht1.sh picks its checks by the name.
# BASE_DIR is the guest to derive it from, BASE_DIR/<its last part>.qcow2:
# one disk, not encrypted, UEFI (vm-run-options --uefi), os-release
# ID=ubuntu, Ubuntu's GRUB, shim and GRUB in EFI/ubuntu, and Ubuntu's shim at
# the fallback path (ubuntu24-uefi, GRUB 2.12; ubuntu26-uefi, 2.14).
# WORK_DIR must not exist; it is made whole at the end, by a rename.
# --debian DIR: where Debian's files are, laid out as its packages
# shim-signed, shim-helpers-amd64-signed and grub-efi-amd64-signed install
# them (default /: an amd64 farm host is a Debian 13 with them; else a
# directory the packages were unpacked in).
#
# The ESP gets:
#   EFI/debian    Debian's signed shimx64.efi, grubx64.efi, mmx64.efi and
#                 fbx64.efi, BOOTX64.CSV and a grub.cfg, as its grub-install
#                 leaves them
#   EFI/BOOT      in place of Ubuntu's files, Debian's shim (BOOTX64.EFI),
#                 grubx64.efi, mmx64.efi and fbx64.efi, as its grub-install
#                 --force-extra-removable leaves them
# EFI/ubuntu stays as it was.  The cases:
#   nvram     The usual dual boot: the guest boots through its own NVRAM
#             entry, \EFI\ubuntu\shimx64.efi.  The farm's Ubuntu guests keep
#             no store, so uefi-vars.fd is made here: OVMF's empty template
#             with one entry, Boot0000 "Ubuntu", HD(the ESP's number, start,
#             size and PARTUUID)/File(...), first in BootOrder (virt-fw-vars
#             --set-json; the same bytes as the entry shim's fallback writes).
#             EFI/debian/grub.cfg names a file system that isn't on this
#             disk, the other system's, so that a boot that came through the
#             fallback by mistake fails instead of passing unseen.
#   fallback  No entry: the firmware boots Debian's fallback, whose GRUB
#             reads EFI/debian/grub.cfg (its built-in prefix), here a copy of
#             EFI/ubuntu/grub.cfg, so it leads to this disk's system.
#             EFI/BOOT has no fbx64.efi: with it, shim started from EFI/BOOT
#             writes a boot entry for each EFI/*/BOOTX64.CSV, Ubuntu's too
#             (the base guests have theirs from that, and so does a dump of
#             them), and there would be an entry after all.
#   other     Ubuntu started from Debian's GRUB menu: uefi-vars.fd, made as
#             nvram's, has Boot0000 "debian" for \EFI\debian\shimx64.efi
#             and Boot0001 "Ubuntu" for \EFI\ubuntu\shimx64.efi, BootOrder
#             0000,0001.  The firmware starts Debian's shim and GRUB, whose
#             EFI/debian/grub.cfg is fallback's copy of EFI/ubuntu's, so it
#             leads to this disk's system, and BootCurrent is Debian's.  load
#             must write GRUB into EFI/ubuntu and leave EFI/debian as
#             restored.  EFI/BOOT is nvram's, fbx64.efi too: shim looks for
#             it only when started from EFI/BOOT, which neither entry does.
#             ht1.sh takes any entry on a disk as the source's own, so read
#             its "source booted through" line: it must name EFI/debian
#             (with EFI/debian broken the firmware goes on to Boot0001).  It
#             boots the restored disk on a new copy of this store, so through
#             EFI/debian again: that doesn't try EFI/ubuntu's loader.
#   lost      Debian's entry first, its system not in the backup: other's
#             two entries and BootOrder 0000,0001, but EFI/debian/grub.cfg
#             is nvram's (Debian's root on no disk here), so Debian's GRUB
#             stops at its grub> prompt, and the store also has BootNext
#             0001.  The source's one boot starts Ubuntu (BootCurrent 0001)
#             and OVMF deletes BootNext first, so the dump has Debian's
#             entry first in BootOrder, no BootNext, and a boot after it
#             would stop at grub>.  load (since fix/grub-own-dir) must put
#             Ubuntu's entry first.  ht1.sh's restored boot is on a new copy
#             of this store, BootNext and all, so it reaches Ubuntu whatever
#             load wrote: boot-on-load-nvram.sh (holttest1d) boots the
#             restored disk on the entries load wrote instead.
# All with Secure Boot off: ht1.sh boots on a guest's own store only so, and
# Debian's GRUB behind Debian's shim refuses Ubuntu's kernel under it.
#
# Results, in WORK_DIR: NAME.qcow2 (a standalone copy, compressed: the base
# may be updated or collected meanwhile), id_ed25519 and .pub, root-password,
# vm-run-options, uefi-vars.fd (not fallback's), esp-before.txt and esp.txt
# (the SHA-256 of each file under EFI/, before and after) and made.txt (what
# it was made from).  It is not a farm guest: not published, not registered, not
# updated.  ht1.sh finds it by a link ~/backotter-work/vms/NAME, to be
# removed after the runs.
#
# Runs as an ordinary user, with sudo -n for vm-mount, vm-umount and the
# mounted ESP.  It boots nothing.  Room: about 2 GB in WORK_DIR's parent.
# Needs: qemu-img, sudo, findmnt, blkid, python3; nvram and other also
# virt-fw-vars and OVMF's OVMF_VARS_4M.fd (OVMF_VARS names another); lost
# as other.

set -euo pipefail
export PATH=$PATH:/usr/sbin:/sbin

here=$(dirname "$(realpath "$0")")
die() { echo "make-foreign-fallback: $*" >&2; exit 1; }
usage() { die "usage: $0 --case nvram|fallback|other|lost [--debian DIR] NAME BASE_DIR WORK_DIR"; }

OVMF_VARS=${OVMF_VARS:-/usr/share/OVMF/OVMF_VARS_4M.fd}
# The other system's root, on no disk here (cases nvram and lost).
OTHER_UUID=0deb1a00-0000-4000-8000-00000000d13b

# boot_vars NEXT NUMBER START SECTORS PARTUUID TITLE=DIR...: virt-fw-vars
# --set-json's input, from Boot0000 on an entry TITLE for
# \EFI\DIR\shimx64.efi on that GPT partition for each TITLE=DIR, a
# BootOrder of them in that order, and BootNext the NEXTth entry (from 0;
# "-": none).  (EFI_LOAD_OPTION: attributes, the device
# path's length, the description, the path: a hard drive node, a file path
# node, the end node.)
boot_vars() {
    python3 -I - "$@" <<'PY'
import json, struct, sys, uuid
number, start, sectors = (int(x) for x in sys.argv[2:5])
hd = struct.pack("<BBHIQQ", 4, 1, 42, number, start, sectors) + uuid.UUID(sys.argv[5]).bytes_le + b"\x02\x02"
guid = "8be4df61-93ca-11d2-aa0d-00e098032b8c"   # EFI_GLOBAL_VARIABLE
variables, order = [], b""
for i, entry in enumerate(sys.argv[6:]):
    title, _, folder = entry.partition("=")
    name = f"\\EFI\\{folder}\\shimx64.efi\0".encode("utf-16-le")
    path = hd + struct.pack("<BBH", 4, 4, 4 + len(name)) + name + b"\x7f\xff\x04\x00"
    option = struct.pack("<IH", 1, len(path)) + f"{title}\0".encode("utf-16-le") + path
    variables.append({"name": f"Boot{i:04X}", "guid": guid, "attr": 7, "data": option.hex()})
    order += struct.pack("<H", i)
variables.append({"name": "BootOrder", "guid": guid, "attr": 7, "data": order.hex()})
if sys.argv[1] != "-":
    variables.append({"name": "BootNext", "guid": guid, "attr": 7, "data": struct.pack("<H", int(sys.argv[1])).hex()})
print(json.dumps({"version": 2, "variables": variables}))
PY
}

case_="" debian=/
while [[ ${1:-} == --* ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --case) case_=$2 ;;
        --debian) debian=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ $# -eq 3 ]] || usage
# The store's boot entries, TITLE=DIR, first to last (none: no store), and
# its BootNext, the index of one ("-": none).
next=-
case $case_ in
    nvram) entries=(Ubuntu=ubuntu) ;;
    fallback) entries=() ;;
    other) entries=(debian=debian Ubuntu=ubuntu) ;;
    lost) entries=(debian=debian Ubuntu=ubuntu) next=1 ;;
    *) die "--case is nvram, fallback, other or lost, not '$case_'" ;;
esac
name=$1
[[ $name =~ ^ubuntu[a-z0-9-]*[a-z0-9]$ && $name != *-arm64 ]] || die "NAME is ubuntu..., lower case, digits and dashes, not -arm64: not '$name'"
[[ -d $2 ]] || die "no such guest directory: $2"
base=$(basename "$2") basedir=$(realpath "$2")
[[ $name != "$base" ]] || die "NAME is the base guest's"
[[ -f $basedir/$base.qcow2 ]] || die "no $2/$base.qcow2"
for f in id_ed25519 id_ed25519.pub vm-run-options; do [[ -f $basedir/$f ]] || die "no $2/$f"; done
[[ ! -e $3 && ! -L $3 ]] || die "$3 already exists; move it away to make it again"
mkdir -p "$(dirname "$3")"
out=$(realpath "$(dirname "$3")")/$(basename "$3")
[[ $out/ != "$basedir"/* ]] || die "WORK_DIR is inside the base guest's directory"
read -ra opts <"$basedir/vm-run-options" || [[ ${#opts[@]} -gt 0 ]] || die "$2/vm-run-options is empty"
[[ " ${opts[*]} " == *" --uefi "* ]] || die "$base doesn't boot with UEFI (vm-run-options: ${opts[*]})"
for o in "${opts[@]}"; do
    case $o in
        --disk|--mok|--uefi-vars|--guest-vars|--guest-tpm) die "$base has $o in its vm-run-options: not a base for this" ;;
    esac
done
[[ ! -e $basedir/console-passphrase ]] || die "$base is encrypted: not a base for this"

shim=$debian/usr/lib/shim grubs=$debian/usr/lib/grub/x86_64-efi-signed/grubx64.efi.signed
for f in "$shim"/{shimx64,mmx64,fbx64}.efi.signed "$shim/BOOTX64.CSV" "$grubs"; do
    [[ -f $f ]] || die "no $f (Debian's shim-signed, shim-helpers-amd64-signed and grub-efi-amd64-signed; --debian DIR)"
done
grep -qaF 'shim.debian,' "$shim/shimx64.efi.signed" || die "$shim/shimx64.efi.signed isn't Debian's shim (no shim.debian in its SBAT)"
if ! grep -qaF 'grub.debian,' "$grubs" || ! grep -qaF /EFI/debian "$grubs"; then
    die "$grubs isn't Debian's GRUB (no grub.debian in its SBAT, or no /EFI/debian prefix)"
fi
need=(qemu-img sudo findmnt blkid python3)
if ((${#entries[@]})); then
    need+=(virt-fw-vars)
    [[ -f $OVMF_VARS ]] || die "no $OVMF_VARS (the ovmf package)"
fi
for t in "${need[@]}"; do command -v "$t" >/dev/null || die "needs $t"; done
sudo -n true || die "needs sudo -n (vm-mount)"

part=$(mktemp -d "$out.part.XXXXXX")
mp=$part/mnt
cleanup() {
    local rc=$?
    if mountpoint -q "$mp" 2>/dev/null; then sudo -n "$here/vm-umount" "$mp" >/dev/null 2>&1 || :; fi
    # Never an rm -rf over a guest still mounted.
    if mountpoint -q "$mp" 2>/dev/null; then
        echo "make-foreign-fallback: $mp is still mounted: sudo $here/vm-umount $mp, then remove $part" >&2
    else
        rm -rf --one-file-system "$part"
    fi
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

disk=$part/$name.qcow2
echo "Copying $base's disk"
qemu-img convert -c -O qcow2 "$basedir/$base.qcow2" "$disk"
install -m 600 "$basedir/id_ed25519" "$part/id_ed25519"
install -m 644 "$basedir/id_ed25519.pub" "$part/id_ed25519.pub"
[[ ! -f $basedir/root-password ]] || install -m 600 "$basedir/root-password" "$part/root-password"

mkdir "$mp"
sudo -n "$here/vm-mount" "$disk" "$mp" || die "vm-mount of the copy failed"
esp=$mp/boot/efi efi=$mp/boot/efi/EFI
dev=$(findmnt -nro SOURCE --mountpoint "$esp") || die "$base has no ESP mounted at /boot/efi"
grep -qxE 'ID="?ubuntu"?' "$mp/etc/os-release" || die "$base's os-release ID isn't ubuntu"
grubv=$(awk '$1 == "Package:" { p = $2 } p == "grub2-common" && $1 == "Version:" { print $2; exit }' "$mp/var/lib/dpkg/status")
[[ $grubv == *ubuntu* ]] || die "$base's grub2-common isn't Ubuntu's: '${grubv:-none}'"
opt=no
if grep -qaF -- no-extra-removable "$mp/usr/sbin/grub-install"; then opt=yes; fi

sums() { sudo -n sh -c 'cd "$1" && find EFI -type f -exec sha256sum {} +' sh "$esp" | sort -k 2; }
for f in ubuntu/shimx64.efi ubuntu/grubx64.efi ubuntu/grub.cfg BOOT/BOOTX64.EFI; do
    sudo -n test -f "$efi/$f" || die "$base's ESP has no EFI/$f"
done
sudo -n cmp -s "$efi/BOOT/BOOTX64.EFI" "$efi/ubuntu/shimx64.efi" || die "$base's fallback isn't EFI/ubuntu's shim"
! sudo -n test -e "$efi/debian" || die "$base's ESP has an EFI/debian already"
sums >"$part/esp-before.txt"

echo "EFI/debian, and Debian's shim and GRUB at the fallback path (case $case_)"
stub=$(sudo -n cat "$efi/ubuntu/grub.cfg")
uuid=$(sed -nE 's/^search\.fs_uuid ([0-9a-fA-F-]+) root( .*)?$/\1/p' <<<"$stub")
[[ $uuid =~ ^[0-9a-fA-F-]+$ ]] || die "$base's EFI/ubuntu/grub.cfg isn't grub-install's three lines: $stub"
[[ $case_ != nvram && $case_ != lost ]] || stub=${stub//"$uuid"/$OTHER_UUID}
printf '%s\n' "$stub" >"$part/grub.cfg"
put() { sudo -n cp -- "$1" "$efi/$2"; }
sudo -n mkdir "$efi/debian"
for f in shimx64 mmx64 fbx64; do put "$shim/$f.efi.signed" "debian/$f.efi"; done
put "$grubs" debian/grubx64.efi
put "$shim/BOOTX64.CSV" debian/BOOTX64.CSV
put "$part/grub.cfg" debian/grub.cfg
sudo -n find "$efi/BOOT" -mindepth 1 -delete
put "$shim/shimx64.efi.signed" BOOT/BOOTX64.EFI
put "$grubs" BOOT/grubx64.efi
put "$shim/mmx64.efi.signed" BOOT/mmx64.efi
[[ $case_ == fallback ]] || put "$shim/fbx64.efi.signed" BOOT/fbx64.efi
rm "$part/grub.cfg"
sums >"$part/esp.txt"

# What the test rests on: the fallback is EFI/debian's, and no file of EFI/ubuntu's changed.
sudo -n cmp -s "$efi/BOOT/BOOTX64.EFI" "$efi/debian/shimx64.efi" || die "the fallback isn't EFI/debian's shim"
! sudo -n cmp -s "$efi/BOOT/BOOTX64.EFI" "$efi/ubuntu/shimx64.efi" || die "Debian's shim and Ubuntu's are the same file"
cmp -s <(grep ' EFI/ubuntu/' "$part/esp-before.txt") <(grep ' EFI/ubuntu/' "$part/esp.txt") || die "EFI/ubuntu changed"

if ((${#entries[@]})); then
    facts=$(sudo -n blkid -p -o export "$dev") || die "blkid can't read $dev"
    fact() { sed -n "s/^PART_ENTRY_$1=//p" <<<"$facts"; }
    [[ $(fact SCHEME) == gpt ]] || die "$base's ESP isn't on a GPT disk"
    boot_vars "$next" "$(fact NUMBER)" "$(fact OFFSET)" "$(fact SIZE)" "$(fact UUID)" "${entries[@]}" >"$part/vars.json" || die "no boot entry made from: $facts"
    virt-fw-vars -i "$OVMF_VARS" --set-json "$part/vars.json" -o "$part/uefi-vars.fd" >/dev/null 2>&1 || die "virt-fw-vars --set-json failed"
    rm "$part/vars.json"
    # ht1.sh's own test of a store with an entry on a disk (GV_ENTRY).
    printed=$(virt-fw-vars -i "$part/uefi-vars.fd" --print 2>/dev/null) || :
    for e in "${entries[@]}"; do
        grep -E '^Boot[0-9A-F]{4} .*devpath=Partition\(' <<<"$printed" | grep -qiF "${e#*=}\\shimx64.efi" ||
            die "uefi-vars.fd has no entry for EFI/${e#*=} (virt-fw-vars --print)"
    done
    if [[ $next != - ]]; then
        grep -qE "^BootNext +: boot order: 0*$next\$" <<<"$printed" || die "uefi-vars.fd has no BootNext $next (virt-fw-vars --print)"
    fi
fi

sudo -n "$here/vm-umount" "$mp" >/dev/null || die "vm-umount of the copy failed"
rmdir "$mp"
qemu-img check -q "$disk" || die "the copy's qcow2 isn't clean"
[[ " ${opts[*]} " == *" --no-secure-boot "* ]] || opts+=(--no-secure-boot)
((${#entries[@]} == 0)) || opts+=(--guest-vars uefi-vars.fd)
echo "${opts[*]}" >"$part/vm-run-options"
{
    echo "$name: case $case_, $(date -u +%FT%TZ), by make-foreign-fallback.sh"
    echo "base: $basedir/$base.qcow2"
    echo "base's grub2-common: $grubv; its grub-install has --no-extra-removable: $opt"
    echo "Debian's shim: $(sha256sum <"$shim/shimx64.efi.signed" | cut -d' ' -f1); GRUB: $(sha256sum <"$grubs" | cut -d' ' -f1)"
} >"$part/made.txt"
chmod 755 "$part"
[[ ! -e $out ]] || die "$out was made meanwhile"
mv "$part" "$out"
cat "$out/made.txt"
[[ $opt == yes ]] || echo "note: without --no-extra-removable in its grub-install, load runs the plain command on this guest"
echo "Done: $out (vm-run-options: $(cat "$out/vm-run-options"))"
