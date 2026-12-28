#!/usr/bin/env bash
# Rehearse freebsd-bootstrap.sh end to end in QEMU (docs/design/freebsd-bs1.md,
# "The rehearsal", F6): the FreeBSD rescue stick formats and stages a lane
# drive through BackShot1's driver, installs FreeBSD (15.2) onto a blank NVMe
# disk with FreeBSD's own installer, detached, from the memstick's pkgbase
# repository on that drive, and then the disk alone boots by the NVRAM entry
# the bootstrap made, answering SSH as a100.  On any amd64 KVM host:
#
#   freebsd-bootstrap-qemu.sh [LAYOUTS] TEST_IMG MEDIA_DIR WORK_DIR [PORT]
#
# LAYOUTS is zfs (the default), ufs, zfs-geli, zfs-bootpool-geli (F11: the
# boot pool, family F's layout), or several, comma-separated, or all
# (zfs,ufs,zfs-geli; F6's three): each installs over the last on the same
# disk and NVRAM, as on the A100.  TEST_IMG is a FreeBSD rescue image from
# "make-img-bsd.sh --test freebsd" (copied, never written); MEDIA_DIR holds
# the release's memstick and its checksum: FREEBSD_RELEASE, 15.2 (the
# default since 2026-12-19) or 15.1.  For 15.2,
# FreeBSD-15.2-RELEASE-amd64-memstick.img and announce-15.2.asc, or, short
# of the signed announcement, FreeBSD's
# CHECKSUM.SHA512-FreeBSD-15.2-RELEASE-amd64 (unsigned: say where it came
# from), whose memstick line is checked, as Chopin's
# ~/backotter-work/img-media/freebsd-15.2/ does; its repository goes to
# tools/freebsd/media-15.2 and the bootstrap runs with --release 15.2 from
# the drive's backshot1/freebsd/media-15.2.  For FREEBSD_RELEASE=15.1,
# FreeBSD-15.1-RELEASE-amd64-memstick.img and announce-15.1.asc (the
# memstick's SHA-256 is checked against the signed announcement's), as
# ~/backotter-work/img-media/freebsd/ does; its repository goes to
# tools/freebsd/media and the bootstrap runs with --release 15.1 from the
# drive's backshot1/freebsd/media.  bko-holt and rustic-bko come from
# ~/backotter-work/holt-bin/freebsd/ and bko-bin/freebsd/ (HOLT=, RUSTIC=
# override).  The stick is the same 15.1-based image either way.
# Everything is written in WORK_DIR: BackShot1's keys (make-keys),
# the conf (a100-bsd.conf with this rehearsal's serials), the stick's copy
# (the keys added by add-ssh-key.sh --host-key), a 24 GiB NVMe disk (serial
# BKOBSDNVME01), an 8 GiB lane drive (BKOBSDLANE01), the stand-in mybig512
# (012345678921, GPT, its partition XFS, its GUID in NEVER_PARTUUIDS),
# OVMF's variables, TOOLS_DIR (tools/: bko-holt, rustic-bko and
# freebsd/media-15.2 or media, the memstick's usr/freebsd-packages),
# consoles and logs.
# The USB devices are on EHCI (FreeBSD 15.1 can't read QEMU's xHCI sticks:
# stick/freebsd/README.md), 4 GiB of RAM.  The boots:
#
#   refuse   the stick, the NVMe, the blank lane drive, the stand-in and the
#            memstick (read-only): the memstick's repository is copied out
#            to tools/freebsd/media-15.2 (or media); then format-lane,
#            format-lane --yes and stage --rescue must each refuse, naming
#            the stand-in, and the lane drive's and the stand-in's images
#            keep their SHA-256
#   rescue   the stick, the NVMe and the lane drive: format-lane shows and
#            writes nothing; format-lane of the NVMe's serial is refused;
#            format-lane --yes makes /dev/ufs/BS1BSD, and the NVMe and the
#            stick are as they were; stage --rescue, then the passphrase into
#            keys/; then freebsd-bootstrap.sh, detached, polled by its exit
#            file: BKO-FREEBSD-INSTALL-OK, nothing of the disk mounted or
#            attached, the lane drive still at /mnt/bs1-backup, the keys and
#            the passphrase gone from the stick's /tmp, BootNext set
#   LAYOUT   the disk alone, from NVRAM: root's SSH with the fixed host key,
#            host name a100, BootCurrent the bootstrap's entry, the
#            release's FreeBSD, root's password locked, one host key, the
#            layout's file systems and swap; zfs-geli: the loader's passphrase prompt typed
#            by console-boot.py, once; zfs-bootpool-geli: /boot on the plain
#            pool bootpool, zroot's provider a boot one without GELIBOOT,
#            keyed by the passphrase and loader.conf's /boot/encryption.key,
#            and loader.lua's "GELI Passphrase:" typed once (no local.lua
#            yet: bs1-adopt's family F comes later, bs1-qemu-bsd.py), the
#            kernel asking nothing more
#
# (a rescue boot again before each further layout).
#
# ghostbsd-zfs (F13; named, not in all): ghostbsd-bootstrap.sh in place of
# freebsd-bootstrap.sh, from the stick, with GhostBSD's ISO and its .sha256
# from GHOSTBSD_MEDIA (default ~/backotter-work/img-media/ghostbsd/: rsync
# them from chopin's /bkoscratch/vms/ghostbsd26/), staged by stage --rescue
# into the drive's backshot1/ghostbsd/media; polled by
# ghostbsd-install.exit; BKO-GHOSTBSD-INSTALL-OK.  The disk alone then
# answers as for the others, plus: BootCurrent "GhostBSD" on
# \EFI\ghostbsd\BOOTX64.EFI, os-release ID=ghostbsd, the user tester and no
# Setup Station, lightdm running, ifconfig_vtnet0 DHCP and 22/tcp through
# ipfw, / zroot/ROOT/default (one BE), swap on nda0p3 (glabel swap0), /boot/efi nda0p1
# from fstab; with GHOSTBSD_STOCK_ESP=1 (bs1-qemu-bsd.py --stock-esp), the
# bootstrap's --stock-esp, a stock install's ESP: no fstab line, nda0p1 not
# mounted (bko-holt keeps it as an image).  DIRTY_ESP=1: the blank NVMe's
# first 260 MiB from sector 40, where pc-sysinstall puts its ESP (and
# bsdinstall's ESP starts too), are 0xa5 bytes before anything is
# installed, so newfs_msdos leaves them in the ESP's free clusters, as an
# earlier install's leftovers are in the A100's GhostBSD ESP (2026-12-18:
# bko-holt's image of an unmounted FAT keeps only its metadata and
# allocated clusters).  With a GhostBSD layout in
# LAYOUTS, or WITH_GHOSTBSD=1 (set by bs1-qemu-bsd.py when a later layout is
# GhostBSD's), the VM has 8 GiB of
# RAM (the bootstrap's live system: 4 GB in an md), the NVMe 32 GiB and the
# lane drive 32 GiB (the ISO, 4.1 GB, and the runs).
#
# midnightbsd-zfs and midnightbsd-ufs (docs/design/midnightbsd.md, G7; named,
# not in all): midnightbsd-bootstrap.sh from the stick, with the sets that
# testvm/midnightbsd/make-dist.sh made, from MIDNIGHTBSD_MEDIA (default
# ~/backotter-work/midnightbsd-dist/), staged into the drive's
# backshot1/midnightbsd/media; polled by midnightbsd-install.exit;
# BKO-MIDNIGHTBSD-INSTALL-OK.  With one of them in LAYOUTS, or
# WITH_MIDNIGHTBSD=1 (bs1-qemu-bsd.py's), the conf is x13-bsd.conf's and the
# host x13, not a100-bsd.conf's and a100, the network port is an Intel one
# (e1000e: em(4), as the X13's own port; QEMU has no I219-V), and the lane
# drive is 16 GiB.  The disk alone then answers as for the others, plus:
# BootCurrent "MidnightBSD", MidnightBSD 4.1.0's kernel and userland, the
# disk by its name there, nvd0 (nda0 on the stick), and the layout's file
# systems and swap as MidnightBSD's installer lays them out.
#
# Every boot runs under
# testvm/console-boot.py, which types the passphrase at any GELI prompt; the
# prompts are counted: one at each zfs-geli or zfs-bootpool-geli boot (the
# stick's loader asks too over zfs-geli's GELIBOOT disk), none elsewhere;
# "GELI Passphrase for DEV" (GELIBOOT, the loader), "GELI Passphrase:"
# (loader.lua's geom_eli_passphrase_prompt) and the kernel's "Enter
# passphrase for DEV" all count.  (console-boot.py must match the second:
# it does from F11's change to it on.)  Prints
# PASS and exits 0 if all of that held.
#
# `all` on Chopin, 2026-12-08: 7 min, WORK_DIR's peak 4.8 GiB (the stick's
# copy 1.2, the NVMe 2.1, the lane drive 0.9, tools/ 0.8), so under
# `cmp-run.sh --reserve 6 6` from /mnt/bko-ram, with a --port of its own.

set -euo pipefail
LAYOUTS=zfs
case ${1:-} in
zfs | ufs | zfs-geli | zfs-bootpool-geli | ghostbsd-zfs | midnightbsd-zfs | midnightbsd-ufs | *,* ) LAYOUTS=$1; shift ;;
all) LAYOUTS=zfs,ufs,zfs-geli; shift ;;
esac
USAGE="usage: freebsd-bootstrap-qemu.sh [LAYOUTS] TEST_IMG MEDIA_DIR WORK_DIR [PORT]"
IMG=${1:?$USAGE}
MEDIA=${2:?$USAGE}
W=${3:?$USAGE}
PORT=${4:-22880}
HERE=$(cd "$(dirname "$0")" && pwd)
OVMF=/usr/share/OVMF
SERIAL=BKOBSDNVME01 LANE=BKOBSDLANE01 STICK=BKOBSDSTICK1 NEVER=012345678921 MSTICK=BKOMEMSTICK1
HOSTNAME_=a100
REL=${FREEBSD_RELEASE:-15.2}
case $REL in 15.1 | 15.2) ;; *) echo "freebsd-bootstrap-qemu: FREEBSD_RELEASE is 15.1 or 15.2, not \"$REL\"" >&2; exit 2 ;; esac
MEMSTICK=FreeBSD-$REL-RELEASE-amd64-memstick.img
# The drive's media directory (15.1's is freebsd/media, from before
# --release; another release's freebsd/media-R) and the bootstrap's
# --release, always named: its default is 15.2 since 2026-12-19.
MEDIA_SUB=media-$REL REL_ARG="--release $REL "
[[ $REL != 15.1 ]] || MEDIA_SUB=media
HOLT=${HOLT:-$HOME/backotter-work/holt-bin/freebsd/bko-holt}
RUSTIC=${RUSTIC:-$HOME/backotter-work/bko-bin/freebsd/rustic-bko}
export PATH=$PATH:/usr/sbin:/sbin
fails=()
die() { echo "freebsd-bootstrap-qemu: $*" >&2; exit 1; }
check() { if "${@:2}"; then echo "  ok    $1"; else echo "  FAIL  $1"; fails+=("$1"); fi; }
IFS=, read -r -a layouts <<<"$LAYOUTS"
for l in "${layouts[@]}"; do
    case $l in zfs | ufs | zfs-geli | zfs-bootpool-geli) ;; ghostbsd-zfs) WITH_GHOSTBSD=1 ;; midnightbsd-zfs | midnightbsd-ufs) WITH_MIDNIGHTBSD=1 ;;
    *) die "no layout \"$l\" (zfs, ufs, zfs-geli, zfs-bootpool-geli, ghostbsd-zfs, midnightbsd-zfs, midnightbsd-ufs)" ;; esac
done
GHOSTBSD_MEDIA=${GHOSTBSD_MEDIA:-$HOME/backotter-work/img-media/ghostbsd}
STOCK_ESP=
[[ ${GHOSTBSD_STOCK_ESP:-} != 1 ]] || STOCK_ESP=--stock-esp
MEM=4096 NVME_SIZE=24G LANE_SIZE=8G GISO=
if [[ ${WITH_GHOSTBSD:-} == 1 ]]; then
    MEM=8192 NVME_SIZE=32G LANE_SIZE=32G
    shopt -s nullglob
    isos=("$GHOSTBSD_MEDIA"/GhostBSD-*.iso)
    shopt -u nullglob
    ((${#isos[@]} == 1)) || die "GHOSTBSD_MEDIA ($GHOSTBSD_MEDIA) holds ${#isos[@]} GhostBSD-*.iso, not one"
    GISO=${isos[0]}
    [[ -s $GISO.sha256 ]] || die "no $GISO.sha256"
fi
MIDNIGHTBSD_MEDIA=${MIDNIGHTBSD_MEDIA:-$HOME/backotter-work/midnightbsd-dist}
CONF=a100-bsd.conf NIC=virtio-net-pci MIDNIGHT=
if [[ ${WITH_MIDNIGHTBSD:-} == 1 ]]; then
    MIDNIGHT=1 HOSTNAME_=x13 CONF=x13-bsd.conf NIC=e1000e
    [[ $LANE_SIZE != 8G ]] || LANE_SIZE=16G
    [[ -s $MIDNIGHTBSD_MEDIA/MANIFEST && -s $MIDNIGHTBSD_MEDIA/source ]] || die "MIDNIGHTBSD_MEDIA ($MIDNIGHTBSD_MEDIA) has no MANIFEST and source (testvm/midnightbsd/make-dist.sh's)"
fi

mkdir -p "$W"
W=$(cd "$W" && pwd)
rm -f "$W"/console-*.log "$W"/qemu-*.log
[[ -s $IMG ]] || die "no $IMG"
ANN=$MEDIA/announce-$REL.asc SUMS=$MEDIA/CHECKSUM.SHA512-FreeBSD-$REL-RELEASE-amd64
[[ -s $MEDIA/$MEMSTICK ]] || die "no $MEDIA/$MEMSTICK"
if [[ $REL == 15.1 ]]; then [[ -s $ANN ]] || die "no $ANN"
else [[ -s $ANN || -s $SUMS ]] || die "no $ANN or $SUMS"; fi
[[ -x $HOLT && -x $RUSTIC ]] || die "no $HOLT or $RUSTIC (HOLT=, RUSTIC=)"
command -v bsdtar >/dev/null || die "needs bsdtar (stage's tar)"
for t in qemu-system-x86_64 qemu-img sfdisk mcopy ssh-keygen; do command -v $t >/dev/null || die "needs $t"; done
if [[ -s $ANN ]]; then
    want=$(sed -n "s/^[[:space:]]*SHA256 ($MEMSTICK) = \([0-9a-f]\{64\}\)[[:space:]]*\$/\1/p" "$ANN" | head -n 1)
    [[ -n $want ]] || die "${ANN##*/} has no SHA256 line for $MEMSTICK"
    echo "== the memstick's SHA-256 against the announcement"
    [[ $(sha256sum <"$MEDIA/$MEMSTICK" | cut -d' ' -f1) == "$want" ]] || die "$MEMSTICK's SHA-256 isn't the announcement's"
else
    want=$(sed -n "s/^SHA512 ($MEMSTICK) = \([0-9a-f]\{128\}\)\$/\1/p" "$SUMS" | head -n 1)
    [[ -n $want ]] || die "${SUMS##*/} has no SHA512 line for $MEMSTICK"
    echo "== the memstick's SHA-512 against ${SUMS##*/} (unsigned)"
    [[ $(sha512sum <"$MEDIA/$MEMSTICK" | cut -d' ' -f1) == "$want" ]] || die "$MEMSTICK's SHA-512 isn't ${SUMS##*/}'s"
fi

# BackShot1's keys, a passphrase (lower-case letters and digits, no final
# newline, as BackShot1 keeps it), the conf.
K=$W/keys
rm -rf "$K"
BS1_KEYS=$K "$HERE/backshot1/make-keys" >/dev/null
(umask 077; openssl rand -base64 64 | tr -dc 'a-z0-9' | head -c 24 >"$K/disk-passphrase")
[[ $(wc -c <"$K/disk-passphrase") -eq 24 ]] || die "a short passphrase came out of openssl; run again"
PASS=$K/disk-passphrase

# The stand-in mybig512: GPT, one partition at 1 MiB holding XFS, its GUID
# one of NEVER_PARTUUIDS.
NEVER_UUID=$(cat /proc/sys/kernel/random/uuid)
rm -f "$W/never.raw" "$W/never.part"
truncate -s 320M "$W/never.part"
if command -v mkfs.xfs >/dev/null; then mkfs.xfs -q -L mybig512 "$W/never.part"; else printf XFSB | dd of="$W/never.part" conv=notrunc status=none; fi
truncate -s 330M "$W/never.raw"
sfdisk -q --label gpt "$W/never.raw" <<<"start=2048, size=655360, type=L, uuid=$NEVER_UUID"
dd if="$W/never.part" of="$W/never.raw" bs=1M seek=1 conv=notrunc,sparse status=none
rm -f "$W/never.part"

{
    cat "$HERE/backshot1/$CONF"
    echo "# freebsd-bootstrap-qemu.sh's serials (QEMU's serial= is da(4)'s and nda(4)'s ident)"
    echo "FORMER_NAMES="
    echo "INTERNAL_SERIAL=$SERIAL"
    echo "LANE_SERIAL=$LANE"
    echo "STICK_SERIAL=$STICK"
    echo "NEVER_SERIAL=$NEVER"
    echo "NEVER_PARTUUIDS=\"$NEVER_UUID\""
} >"$W/bs1.conf"

# The driver, run here as on the Mac: ssh through a wrapper that adds the
# forwarded port; the stick's address is known, not found by ARP.
mkdir -p "$W/bin" "$W/state"
printf '#!/bin/sh\nexec /usr/bin/ssh -p %s "$@"\n' "$PORT" >"$W/bin/ssh"
chmod 755 "$W/bin/ssh"
echo 127.0.0.1 >"$W/state/rescue-ip"
# (TMPDIR: stage's temporary tree, where GhostBSD's ISO is linked, not copied.)
mkdir -p "$W/tmp"
# (The testbed's claim in $W too, never on Chopin.)
b() { FARM_CLAIM_HOST=local FARM_CLAIM_ID=qemu TESTBED_CLAIM_DIR=$W/claims \
    BS1_CONF=$W/bs1.conf BS1_KEYS=$K BS1_STATE=$W/state BS1_LOCK_DIR=$W/lock TMPDIR=$W/tmp PATH=$W/bin:$PATH bash "$HERE/backshot1/backshot1" "$@" </dev/null; }

T=$W/tools
rm -rf "$T"
mkdir -p "$T/freebsd/$MEDIA_SUB"
# (By their names in TOOLS_DIR, whatever HOLT= and RUSTIC= are called.)
cp "$HOLT" "$T/bko-holt"
cp "$RUSTIC" "$T/rustic-bko"
if [[ -n $GISO ]]; then
    mkdir -p "$T/ghostbsd/media"
    for x in "$GISO" "$GISO.sha256"; do ln "$x" "$T/ghostbsd/media/" 2>/dev/null || cp "$x" "$T/ghostbsd/media/"; done
fi
if [[ -n $MIDNIGHT ]]; then
    mkdir -p "$T/midnightbsd/media"
    for x in "$MIDNIGHTBSD_MEDIA"/*; do
        [[ ! -f $x ]] || ln "$x" "$T/midnightbsd/media/" 2>/dev/null || cp "$x" "$T/midnightbsd/media/"
    done
fi

cp "$IMG" "$W/stick.img"
"$HERE/../../stick/add-ssh-key.sh" --host-key "$K/ssh_host_ed25519_key" "$W/stick.img" "$K/id_ed25519.pub" >/dev/null
rm -f "$W/stick.qcow2"
qemu-img create -q -f qcow2 -F raw -b "$W/stick.img" "$W/stick.qcow2" 16G
D=${DISK_DIR:-$W}
mkdir -p "$D"
INTERNAL=$(cd "$D" && pwd)/internal.qcow2
rm -f "$INTERNAL" "$W/lane.raw"
qemu-img create -q -f qcow2 "$INTERNAL" "$NVME_SIZE"
if [[ -n ${DIRTY_ESP:-} ]]; then
    qemu-io -f qcow2 -c "write -P 0xa5 20480 260M" "$INTERNAL" >/dev/null
    echo "  DIRTY_ESP: the NVMe's 260 MiB from sector 40 are 0xa5 bytes (the ESP's free clusters will be)"
fi
truncate -s "$LANE_SIZE" "$W/lane.raw"
cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"

OPTS=(-o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=30 -i "$K/id_ed25519" -o IdentitiesOnly=yes
      -o HostKeyAlias=bs1-thinkpad -o UserKnownHostsFile="$K/known_hosts" -o StrictHostKeyChecking=yes -p "$PORT")
on() { local who=$1; shift; timeout "${ON_T:-600}" ssh "${OPTS[@]}" "$who@127.0.0.1" "$@"; }

qemu_pid=
vm() {      # vm NAME refuse|rescue|disk: starts QEMU in the background, under console-boot.py
    local d=(-drive "if=none,id=internal,format=qcow2,file=$INTERNAL,discard=unmap" -device "nvme,drive=internal,serial=$SERIAL")
    case $2 in
    refuse|rescue)
        d+=(-drive "if=none,id=stick,format=qcow2,file=$W/stick.qcow2" -device "usb-storage,bus=ehci.0,drive=stick,serial=$STICK,bootindex=1"
            -drive "if=none,id=lane,format=raw,file=$W/lane.raw,discard=unmap" -device "usb-storage,bus=ehci.0,drive=lane,serial=$LANE") ;;
    esac
    if [[ $2 == refuse ]]; then
        d+=(-drive "if=none,id=never,format=raw,file=$W/never.raw" -device "usb-storage,bus=ehci.0,drive=never,serial=$NEVER"
            -drive "if=none,id=ms,format=raw,readonly=on,file=$MEDIA/$MEMSTICK" -device "usb-storage,bus=ehci.0,drive=ms,serial=$MSTICK")
    fi
    python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$PASS" -- \
        qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m "$MEM" -display none -monitor none -machine q35 \
        -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd" \
        -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd" \
        -device usb-ehci,id=ehci -device virtio-rng-pci "${d[@]}" \
        -nic "user,model=$NIC,mac=00:e0:4c:68:23:c3,hostfwd=tcp:127.0.0.1:$PORT-:22" \
        -serial stdio </dev/null >"$W/qemu-$1.log" 2>&1 &
    qemu_pid=$!
}
wait_ssh() {     # wait_ssh USER SECONDS
    local end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        kill -0 "$qemu_pid" 2>/dev/null || return 1
        ON_T=30 on "$1" true 2>/dev/null </dev/null && return 0
        sleep 5
    done
    return 1
}
vm_off() {      # vm_off USER CMD: CMD powers it off; then waits, and kills only this QEMU
    ON_T=30 on "$1" "$2" >/dev/null 2>&1 </dev/null || true
    for _ in $(seq 120); do kill -0 "$qemu_pid" 2>/dev/null || { qemu_pid=; return 0; }; sleep 1; done
    kill "$qemu_pid" 2>/dev/null; sleep 5; kill -9 "$qemu_pid" 2>/dev/null || true
    qemu_pid=
}
prompts() { { sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' "$W/console-$1.log" 2>/dev/null | grep -aoiE "${2:-GELI Passphrase( for|:)|Enter passphrase for}" || true; } | wc -l; }
trap '[[ -z $qemu_pid ]] || kill "$qemu_pid" 2>/dev/null || true' EXIT
sha() { sha256sum <"$1" | cut -d' ' -f1; }
# The first 8 MiB and the last 1 MiB of a disk on the stick, and its
# partition table if any: what a format would change.
print_disk() { on backotter "d=\$(for x in \$(sysctl -n kern.disks); do mdo diskinfo -v \$x 2>/dev/null | grep -q '^[[:space:]]*$1[[:space:]]*# Disk ident' && echo \$x; done); [ -n \"\$d\" ] || exit 1
    s=\$(mdo diskinfo \$d | awk '{ print \$3 }'); { mdo dd if=/dev/\$d bs=1m count=8 2>/dev/null; mdo dd if=/dev/\$d bs=1m skip=\$((s / 1048576 - 1)) count=1 2>/dev/null; mdo gpart backup \$d 2>/dev/null; } | sha256" </dev/null; }

echo "== refuse: the stick, $SERIAL, the blank lane drive, the stand-in mybig512 and the memstick"
lane0=$(sha "$W/lane.raw") never0=$(sha "$W/never.raw")
vm refuse refuse
wait_ssh backotter 400 || die "the stick never answered on SSH (console-refuse.log)"
check "it is the FreeBSD rescue stick" on backotter 'test -f /.disk/backotter.json && mdo true' </dev/null
echo "  the memstick's repository, out to tools/freebsd/$MEDIA_SUB"
# shellcheck disable=SC2016
on backotter "for x in \$(sysctl -n kern.disks); do mdo diskinfo -v \$x 2>/dev/null | grep -q '^[[:space:]]*${MSTICK}[[:space:]]*# Disk ident' && d=\$x; done
    l=\$(glabel status -s | awk '\$1 == \"ufs/FreeBSD_Install\" { print \$3; exit }')
    case \$l in \$d*) ;; *) echo \"the memstick (\$d) has no ufs/FreeBSD_Install\" >&2; exit 1 ;; esac
    mdo mkdir -p /mnt/bko-ms && mdo mount -r -t ufs /dev/\$l /mnt/bko-ms && mdo tar -cf - -C /mnt/bko-ms/usr/freebsd-packages . ; r=\$?; mdo umount /mnt/bko-ms; exit \$r" </dev/null |
    tar -xf - -C "$T/freebsd/$MEDIA_SUB"
check "the repository came out (offline/packagesite.pkg, $(find "$T/freebsd/$MEDIA_SUB/offline" -name '*.pkg' 2>/dev/null | wc -l) packages, FreeBSD-runtime-$REL.pkg)" \
    test -s "$T/freebsd/$MEDIA_SUB/offline/packagesite.pkg" -a -s "$T/freebsd/$MEDIA_SUB/offline/FreeBSD-runtime-$REL.pkg"
refused() {   # refused NAME CMD...: the driver's CMD fails, naming the stand-in
    local out rc=0
    out=$(b "${@:2}" 2>&1) || rc=$?
    printf '%s\n' "$out" >>"$W/refuse.log"
    check "$1 is refused, naming the stand-in's ident, XFS and GUID" \
        sh -c "test $rc -ne 0 && printf '%s' \"\$0\" | grep -q \"ident $NEVER is mybig512's\" && printf '%s' \"\$0\" | grep -q 'holds XFS' &&
               printf '%s' \"\$0\" | grep -qi \"GUID $NEVER_UUID is mybig512's\"" "$out"
}
: >"$W/refuse.log"
refused "format-lane $LANE" format-lane "$LANE"
refused "format-lane $LANE --yes" format-lane "$LANE" --yes
refused "stage --rescue" stage --rescue "$T"
vm_off backotter 'mdo shutdown -p now'
check "the lane drive's image is unchanged" test "$(sha "$W/lane.raw")" = "$lane0"
check "the stand-in's image is unchanged" test "$(sha "$W/never.raw")" = "$never0"

rescue() {
    echo "== rescue: the stick, $SERIAL and the lane drive"
    vm "$1" rescue
    wait_ssh backotter 400 || { fails+=("$1: the stick never answered"); return 1; }
}
rescue rescue || die "the stick never answered on SSH (console-rescue.log)"
nvme0=$(print_disk "$SERIAL") stick0=$(print_disk "$STICK")
out=$(b format-lane "$LANE" 2>&1) || true
printf '%s\n' "$out" >"$W/format.log"
check "format-lane $LANE shows the drive and writes nothing" sh -c "printf '%s' \"\$0\" | grep -q 'nothing written' && printf '%s' \"\$0\" | grep -q 'no partition table'" "$out"
out=$(b format-lane "$SERIAL" --yes 2>&1) && rc=0 || rc=$?
printf '%s\n' "$out" >>"$W/format.log"
check "format-lane $SERIAL --yes (the NVMe's) is refused" sh -c "test $rc -ne 0 && printf '%s' \"\$0\" | grep -q \"LANE_SERIAL is $LANE\"" "$out"
out=$(b format-lane "$LANE" --yes 2>&1) && rc=0 || rc=$?
printf '%s\n' "$out" >>"$W/format.log"
check "format-lane $LANE --yes makes /dev/ufs/BS1BSD" sh -c "test $rc -eq 0 && printf '%s' \"\$0\" | grep -q 'LANE-FORMATTED /dev/ufs/BS1BSD'" "$out"
check "the NVMe is as it was" test "$(print_disk "$SERIAL")" = "$nvme0"
check "the stick is as it was" test "$(print_disk "$STICK")" = "$stick0"
out=$(b stage --rescue "$T" 2>&1) && rc=0 || rc=$?
printf '%s\n' "$out" >"$W/stage.log"
check "stage --rescue stages backshot1/ (bko-holt --version)" sh -c "test $rc -eq 0 && printf '%s' \"\$0\" | grep -qi 'bko-holt'" "$out"
B=/mnt/bs1-backup/backshot1
on backotter "mdo sh -c 'umask 077; cat >$B/keys/disk-passphrase'" <"$PASS"
# (backshot1/ is root's alone, mode 700, as stage makes it.)
check "the bootstrap, its shim and the media are on the drive" on backotter "mdo test -x $B/freebsd/freebsd-bootstrap.sh -a -x $B/freebsd/bsddialog-bs1 -a -s $B/freebsd/$MEDIA_SUB/offline/packagesite.pkg" </dev/null
if [[ -n $GISO ]]; then
    check "GhostBSD's bootstrap and ISO are on the drive" on backotter "mdo test -x $B/ghostbsd/ghostbsd-bootstrap.sh -a -s $B/ghostbsd/media/${GISO##*/} -a -s $B/ghostbsd/media/${GISO##*/}.sha256" </dev/null
fi
if [[ -n $MIDNIGHT ]]; then
    check "MidnightBSD's bootstrap and sets are on the drive" on backotter "mdo test -x $B/midnightbsd/midnightbsd-bootstrap.sh -a -s $B/midnightbsd/media/MANIFEST -a -s $B/midnightbsd/media/base.txz" </dev/null
fi

first=1 prev=
for L in "${layouts[@]}"; do
    if [[ -z $first ]]; then
        rescue "rescue-$L" || break
        # The lane drive, as the driver's DRIVE mounts it, behind the guard.
        { cat "$W/bs1.conf"; cat "$HERE/backshot1/bs1-lane"; } | on backotter 'mdo sh -s -- guard --lane' >/dev/null ||
            { fails+=("rescue-$L: the guard refused"); break; }
        on backotter "mdo sh -c 'mkdir -p /mnt/bs1-backup; mount -p | grep -q \"[[:space:]]/mnt/bs1-backup[[:space:]]\" || { fsck -p -t ufs /dev/ufs/BS1BSD && mount -t ufs /dev/ufs/BS1BSD /mnt/bs1-backup; }'" </dev/null >/dev/null
    fi
    first=
    c=rescue; [[ $L == "${layouts[0]}" ]] || c=rescue-$L
    # The layout's bootstrap: FreeBSD's, GhostBSD's (ghostbsd-zfs) or
    # MidnightBSD's; and the disk's name in the installed system.
    nvme=nda0; [[ $L != midnightbsd-* ]] || nvme=nvd0
    if [[ $L == ghostbsd-* ]]; then
        bs=ghostbsd-bootstrap.sh run="mdo sh $B/ghostbsd/ghostbsd-bootstrap.sh $SERIAL ${L#ghostbsd-} $B/ghostbsd/media $B/keys $HOSTNAME_${STOCK_ESP:+ $STOCK_ESP}"
        rf=/var/run/backotter/ghostbsd-install ok=BKO-GHOSTBSD-INSTALL-OK label=GhostBSD file='nda0p1:/efi/ghostbsd/bootx64.efi' limit=3600
        media="$B/ghostbsd/media/${GISO##*/}" tmpw=/tmp/bko-bs1-ghost
    elif [[ $L == midnightbsd-* ]]; then
        bs=midnightbsd-bootstrap.sh run="mdo sh $B/midnightbsd/midnightbsd-bootstrap.sh $SERIAL ${L#midnightbsd-} $B/midnightbsd/media $B/keys $HOSTNAME_"
        rf=/var/run/backotter/midnightbsd-install ok=BKO-MIDNIGHTBSD-INSTALL-OK label=MidnightBSD file='(nda0p1|gpt/efiboot0):/efi/midnightbsd/loader.efi' limit=2400
        media=$B/midnightbsd/media/base.txz tmpw=/tmp/bko-bs1-midnight
    else
        bs=freebsd-bootstrap.sh run="mdo sh $B/freebsd/freebsd-bootstrap.sh $REL_ARG$SERIAL $L $B/freebsd/$MEDIA_SUB $B/keys $HOSTNAME_"
        rf=/var/run/backotter/freebsd-install ok=BKO-FREEBSD-INSTALL-OK label=FreeBSD file='(nda0p[0-9]+|gpt/efiboot0):/efi/freebsd/loader.efi' limit=2400
        media=$B/freebsd/$MEDIA_SUB/offline/packagesite.pkg tmpw=/tmp/bko-bs1-install
    fi
    echo "== $c: $bs $SERIAL $L (detached)"
    # The md devices before the run: the GhostBSD live system's md must be gone after it.
    mds0=$(on backotter 'mdo mdconfig -l' </dev/null 2>/dev/null | tr -d '\r') || mds0=
    t0=$SECONDS
    set +e
    on backotter "$run" </dev/null >"$W/bootstrap-$L.start" 2>&1
    rc=$?
    set -e
    tail -n 3 "$W/bootstrap-$L.start"
    if [[ $rc -ne 0 ]]; then fails+=("$L: $bs didn't start ($rc)"); vm_off backotter 'mdo shutdown -p now'; continue; fi
    st='' misses=0
    while [[ -z $st ]] && ((SECONDS - t0 < limit)); do
        sleep 15
        if out=$(ON_T=30 on backotter "mdo cat $rf.exit 2>/dev/null; true" </dev/null 2>/dev/null); then st=$out misses=0
        elif ((++misses >= 20)); then break; fi
    done
    on backotter "mdo cat $rf.out" </dev/null | tr -d '\r' | sed 's/\x1b\[[0-9;?]*[A-Za-z]//g' >"$W/bootstrap-$L.log" 2>&1 || true
    [[ $L != ghostbsd-* ]] || on backotter 'mdo cat /var/run/backotter/ghostbsd-pc-sysinstall.log' </dev/null >"$W/pc-sysinstall-$L.log" 2>&1 || true
    echo "  $bs: exit ${st:-none} after $((SECONDS - t0)) s (bootstrap-$L.log)"
    grep -E '^== |^NVRAM|BootNext' "$W/bootstrap-$L.log" | tail -n 8 || true
    check "$L: the install ran to the end (exit 0, $ok)" sh -c "test '$st' = 0 && grep -qx $ok '$W/bootstrap-$L.log'"
    entry=$(sed -n "s/^NVRAM: Boot\([0-9A-F]\{4\}\) $label, BootNext\$/\1/p" "$W/bootstrap-$L.log")
    on backotter 'mdo efibootmgr -v' </dev/null >"$W/efibootmgr-$L.txt" 2>&1 || true
    # (ufs: scriptedpart puts the ESP after the swap, nda0p2.)
    check "$L: BootNext is the new $label entry Boot${entry:-?}, on the ESP's loader" \
        sh -c "test -n '$entry' && grep -qx 'BootNext *: *$entry' '$W/efibootmgr-$L.txt' && grep -A1 -E '^[+ ]?Boot${entry}[* ] $label ' '$W/efibootmgr-$L.txt' | grep -qiE '$file'"
    check "$L: nothing of nda0 mounted, no pool imported, no GELI attached, /mnt/bko-install and the live system gone" \
        on backotter "! mount -p | grep -q '^/dev/nda0' && test -z \"\$(mdo zpool list -H 2>/dev/null)\" && test -z \"\$(mdo geli status -s 2>/dev/null)\" && test ! -e /mnt/bko-install && ! mount -p | grep -qE '/tmp/bko-bs1-(ghost|midnight)' && mdo sh -c 'test ! -e /tmp/bko-bs1-ghost/live && test ! -s /var/run/backotter/ghostbsd-live.md' && test \"\$(mdo mdconfig -l 2>/dev/null)\" = '$mds0'" </dev/null
    check "$L: the lane drive is still at /mnt/bs1-backup, its media readable" \
        on backotter "mount -p | grep -q '^/dev/ufs/BS1BSD[[:space:]]*/mnt/bs1-backup[[:space:]]' && mdo test -s $media" </dev/null
    # What that check saw, for a failure's diagnosis.
    on backotter "mount -p; mdo ls -l $(dirname "$media"); ls -l /dev/ufs; sysctl kern.geom.debugflags kern.geom.label.disk_ident.enable" </dev/null >"$W/lane-$L.txt" 2>&1 || true
    check "$L: the keys and the passphrase are gone from the stick's /tmp" on backotter "mdo sh -c 'test ! -e $tmpw/keys -a ! -e $tmpw/geli'" </dev/null
    if [[ $L == *-geli ]]; then
        on backotter "mdo sh -c 'cat >/tmp/bko-pw; grep -laF -f /tmp/bko-pw /var/run/backotter/freebsd-install.out /tmp/bsdinstall_log /tmp/bko-bs1-install/installerconfig; rm -f /tmp/bko-pw'" <"$PASS" >"$W/pw-stick-$L.txt" 2>&1 || true
        check "$L: the passphrase is in no install log or the installerconfig: $(tr '\n' ' ' <"$W/pw-stick-$L.txt")" test ! -s "$W/pw-stick-$L.txt"
    fi
    # The stick's loader asks too over a GELIBOOT disk (the last install's).
    n=$(prompts "$c") want=0
    [[ $prev != zfs-geli ]] || want=1
    check "$L: $n GELI prompt(s) at the stick's boot (want $want)" test "$n" -eq "$want"
    prev=$L
    vm_off backotter 'mdo shutdown -p now'
    ((${#fails[@]} == 0)) || break

    echo "== $L: the disk alone, from NVRAM"
    t0=$SECONDS
    vm "$L" disk
    if ! wait_ssh root "$([[ $L == ghostbsd-* ]] && echo 900 || echo 600)"; then
        fails+=("$L: the installed disk never answered on SSH (console-$L.log)")
        echo "  FAIL  the installed disk never answered on SSH (console-$L.log)"
        vm_off root 'shutdown -p now'
        break
    fi
    echo "  ok    root's SSH, with the fixed host key, $((SECONDS - t0)) s after power-on"
    # shellcheck disable=SC2016  # expanded on the installed system
    on root 'hostname; freebsd-version -ku; midnightbsd-version -ku 2>/dev/null | sed "s/^/MIDNIGHT /"; uname -r; efibootmgr -v; mount -p; swapctl -l; gpart show -l $(sysctl -n kern.disks); zpool list -v 2>/dev/null; zfs list 2>/dev/null; bectl list 2>/dev/null; geli status 2>/dev/null; ls /etc/ssh/ssh_host_*; pw usershow root; grep -i "^PermitRootLogin" /etc/ssh/sshd_config; cat /etc/rc.conf; echo "BOOT-LINK $(readlink /boot)"; grep -E "^(geli_|geom_eli_passphrase_prompt|vfs.root.mountfrom)" /boot/loader.conf; for p in $(geli status -s 2>/dev/null | awk "{ print \$3 }"); do echo "GELI-FLAGS $p $(geli dump /dev/$p 2>/dev/null | awk "\$1 == \"flags:\" { print \$2 }")"; done; sed "s/^/OSREL /" /etc/os-release; sed "s/^/FSTAB /" /etc/fstab; ls /etc/rc.conf.d | sed "s/^/RCCONFD /"; ps -axo comm | sed "s/^/PROC /"; id tester 2>&1 | sed "s/^/TESTER /"; grep "^autologin" /usr/local/etc/lightdm/lightdm.conf 2>/dev/null | sed "s/^/LIGHTDM /"; glabel status -s 2>/dev/null | sed "s/^/GLABEL /"' </dev/null >"$W/$L-facts.txt" 2>&1 || true
    check "$L: host name $HOSTNAME_" test "$(on root 'hostname -s' </dev/null)" = "$HOSTNAME_"
    cur=$(sed -n 's/^BootCurrent: *//p' "$W/$L-facts.txt")
    check "$L: the firmware booted Boot$cur, the bootstrap's Boot$entry" test -n "$entry" -a "$cur" = "$entry"
    # (GhostBSD's base: 15.1's, as before.)
    r=$REL; [[ $L != ghostbsd-* ]] || r=15.1
    if [[ $L == midnightbsd-* ]]; then
        check "$L: MidnightBSD 4.1.0, kernel and userland" test "$(grep -cx 'MIDNIGHT 4\.1\.0' "$W/$L-facts.txt")" = 2
    else
        check "$L: FreeBSD $r" grep -q "^${r//./\\.}-RELEASE" "$W/$L-facts.txt"
    fi
    check "$L: root's password locked" sh -c "grep -q '^root:\\*:' '$W/$L-facts.txt'"
    check "$L: one host key, the fixed one" sh -c "test \"\$(grep -c '^/etc/ssh/ssh_host_.*_key\$' '$W/$L-facts.txt')\" = 1 && grep -q '^/etc/ssh/ssh_host_ed25519_key\$' '$W/$L-facts.txt'"
    # (GhostBSD: per interface, as NetworkMgr writes it.)
    dhcp=DEFAULT; [[ $L != ghostbsd-* ]] || dhcp=vtnet0
    check "$L: PermitRootLogin prohibit-password, sshd enabled, DHCP" sh -c "grep -q '^PermitRootLogin prohibit-password' '$W/$L-facts.txt' && grep -q '^sshd_enable=\"YES\"' '$W/$L-facts.txt' && grep -q '^ifconfig_$dhcp=\"DHCP\"' '$W/$L-facts.txt'"
    # (zfsboot mounts it by its GPT label, /dev/gpt/efiboot0.)
    # (zfs-bootpool-geli: /boot is the link to bootpool/boot, so mount -p
    # shows /bootpool/boot/efi; its fstab entry is late, freebsd-bootstrap.sh.)
    if [[ $L == ghostbsd-* && -n $STOCK_ESP ]]; then
        check "$L: the ESP not mounted, as a stock install (--stock-esp)" sh -c "! grep -qE '^/dev/nda0p1[[:space:]]' '$W/$L-facts.txt' && ! grep -qE '^FSTAB [^#]*[[:space:]]/boot/efi[[:space:]]' '$W/$L-facts.txt'"
    else
        check "$L: the ESP at /boot/efi" sh -c "grep -qE '^/dev/(${nvme}p[0-9]+|gpt/efiboot0)[[:space:]]+(/bootpool)?/boot/efi[[:space:]]+msdosfs' '$W/$L-facts.txt'"
    fi
    case $L in
    ghostbsd-zfs) bes=$(on root 'bectl list -H | wc -l' </dev/null | tr -d ' ' || true)
        f=$W/$L-facts.txt
        check "ghostbsd-zfs: GhostBSD (os-release ID=ghostbsd)" grep -qE '^OSREL ID="?ghostbsd"?$' "$f"
        # (pc-sysinstall labels the swap: /dev/label/swap0 on nda0p3.)
        check "ghostbsd-zfs: / is zroot/ROOT/default, one BE ($bes), swap on nda0p3 (label/swap0)" \
            sh -c "grep -qE '^zroot/ROOT/default[[:space:]]+/[[:space:]]+zfs' '$f' && grep -qE '^/dev/label/swap0[[:space:]]' '$f' && grep -qE '^GLABEL +label/swap0 +N/A +nda0p3\$' '$f' && test '$bes' = 1"
        [[ -n $STOCK_ESP ]] || check "ghostbsd-zfs: /boot/efi is nda0p1, from fstab" grep -qE '^FSTAB /dev/nda0p1[[:space:]]+/boot/efi[[:space:]]+msdosfs' "$f"
        check "ghostbsd-zfs: the user tester, and Setup Station off (no rc.conf.d/initial_setup)" \
            sh -c "grep -q '^TESTER uid=' '$f' && ! grep -qx 'RCCONFD initial_setup' '$f'"
        check "ghostbsd-zfs: lightdm running, nobody logged in by it" sh -c "grep -qx 'PROC lightdm' '$f' && ! grep -qE '^LIGHTDM autologin-user=.+' '$f'"
        check "ghostbsd-zfs: ipfw's workstation rules let 22/tcp in" grep -qE '^firewall_myservices="?22/tcp' "$f"
        t1=$SECONDS; on root true </dev/null >/dev/null 2>&1 || true
        echo "  (an SSH login took $((SECONDS - t1)) s: F13's R5, mDNS lookups behind ipfw)" ;;
    zfs) bes=$(on root 'bectl list -H | wc -l' </dev/null | tr -d ' ' || true)
        check "zfs: / is zroot/ROOT/default, one BE ($bes), swap on nda0p2" \
            sh -c "grep -qE '^zroot/ROOT/default[[:space:]]+/[[:space:]]+zfs' '$W/$L-facts.txt' && grep -qE '^/dev/nda0p2[[:space:]]' '$W/$L-facts.txt' && test '$bes' = 1" ;;
    ufs) check "ufs: / is UFS on nda0, swap on nda0" \
            sh -c "grep -qE '^/dev/nda0p[0-9]+[[:space:]]+/[[:space:]]+ufs' '$W/$L-facts.txt' && grep -qE '^/dev/nda0p[0-9]+[[:space:]]' '$W/$L-facts.txt'" ;;
    midnightbsd-zfs) bes=$(on root 'bectl list -H | wc -l' </dev/null | tr -d ' ' || true)
        check "$L: / is zroot/ROOT/default, one BE ($bes), swap on nvd0p2" \
            sh -c "grep -qE '^zroot/ROOT/default[[:space:]]+/[[:space:]]+zfs' '$W/$L-facts.txt' && grep -qE '^/dev/nvd0p2[[:space:]]' '$W/$L-facts.txt' && test '$bes' = 1"
        # The pool as 4.1's own zpool makes it: OpenZFS 2.1's features.
        n=$(on root 'zpool get -H -o property,value all zroot | grep -c "^feature@.*[[:space:]]\(enabled\|active\)$"; zpool get -H -o value compatibility zroot' </dev/null | tr '\n' ' ' || true)
        check "$L: zroot has 4.1's 33 features, compatibility off ($n)" test "$n" = "33 off " ;;
    midnightbsd-ufs) check "$L: / is UFS on nvd0p2, swap on nvd0p3" \
            sh -c "grep -qE '^/dev/nvd0p2[[:space:]]+/[[:space:]]+ufs' '$W/$L-facts.txt' && grep -qE '^/dev/nvd0p3[[:space:]]' '$W/$L-facts.txt'"
        check "$L: / has soft updates and their journal" on root "mount | grep -q ' on / (ufs, .*journaled soft-updates'" </dev/null ;;
    zfs-geli) check "zfs-geli: / is zroot/ROOT/default on a GELI provider, the swap onetime (.eli)" \
            sh -c "grep -qE '^zroot/ROOT/default[[:space:]]+/[[:space:]]+zfs' '$W/$L-facts.txt' && grep -qE '^[[:space:]]+nda0p[0-9]+\\.eli' '$W/$L-facts.txt' && grep -qE '^/dev/nda0p2\\.eli[[:space:]]' '$W/$L-facts.txt'"
        ;;
    zfs-bootpool-geli)
        # zfsboot's boot-pool layout on UEFI: p1 ESP, p2 bootpool, p3 swap,
        # p4 zroot's provider.
        check "zfs-bootpool-geli: / is zroot/ROOT/default on nda0p4.eli, the swap onetime (nda0p3.eli)" \
            sh -c "grep -qE '^zroot/ROOT/default[[:space:]]+/[[:space:]]+zfs' '$W/$L-facts.txt' && grep -qE '^[[:space:]]+nda0p4\\.eli' '$W/$L-facts.txt' && grep -qE '^/dev/nda0p3\\.eli[[:space:]]' '$W/$L-facts.txt'"
        check "zfs-bootpool-geli: /boot is bootpool/boot, the pool bootpool on nda0p2 at /bootpool" \
            sh -c "grep -qx 'BOOT-LINK bootpool/boot' '$W/$L-facts.txt' && grep -qE '^bootpool[[:space:]]+/bootpool[[:space:]]+zfs' '$W/$L-facts.txt' && grep -qE '^[[:space:]]+nda0p2[[:space:]]' '$W/$L-facts.txt'"
        check "zfs-bootpool-geli: loader.conf loads /boot/encryption.key for nda0p4 and asks (geom_eli_passphrase_prompt)" \
            sh -c "grep -qiE '^geli_nda0p4_keyfile0_load=.*YES' '$W/$L-facts.txt' && grep -qE '^geli_nda0p4_keyfile0_name=\"*/boot/encryption\\.key\"*\$' '$W/$L-facts.txt' && grep -qiE '^geom_eli_passphrase_prompt=\"?YES' '$W/$L-facts.txt'"
        flags=$(sed -n 's/^GELI-FLAGS nda0p4 //p' "$W/$L-facts.txt")
        check "zfs-bootpool-geli: nda0p4 is a boot provider (BOOT) without GELIBOOT (flags ${flags:-?})" \
            test -n "$flags" -a $(( ${flags:-0} & 0x2 )) -ne 0 -a $(( ${flags:-0} & 0x80 )) -eq 0
        n=$(prompts "$L" 'Enter passphrase for')
        check "zfs-bootpool-geli: the kernel asked nothing ($n), the loader's passphrase served it" test "$n" -eq 0
        ;;
    esac
    case $L in
    *-geli)
        on root "cat >/tmp/bko-pw; grep -rlaF -f /tmp/bko-pw /etc/ /boot/ /root/ /var/log/ 2>/dev/null; rm -f /tmp/bko-pw" <"$PASS" >"$W/pw-installed.txt" 2>&1 || true
        check "$L: the passphrase is in no file of the installed /etc, /boot, /root or /var/log: $(tr '\n' ' ' <"$W/pw-installed.txt")" test ! -s "$W/pw-installed.txt" ;;
    esac
    n=$(prompts "$L") want=0
    [[ $L != *-geli ]] || want=1
    check "$L: $n GELI prompt(s) at the loader (want $want)" test "$n" -eq "$want"
    vm_off root 'shutdown -p now'
done

if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi
echo PASS
