#!/usr/bin/env bash
# rebuild-one.sh GUEST [DISK MEM SLOT]: build GUEST from scratch with today's
# builder into REBUILD_DIR/vms/GUEST, then boot it once and say how it came
# up. The existing ~/backotter-work/vms/GUEST is only read (its ISOs and
# keys, linked or copied in). Run as root by cmp-run.sh, in a systemd scope,
# from a fixed copy of testvm/, so edits to the checkout don't reach a
# rebuild under way:
#   rm -rf /bkoscratch/rebuild/testvm; mkdir -p /bkoscratch/rebuild
#   cp -a ~/backotter-work/testvm /bkoscratch/rebuild/testvm
#   WEAR_TAG=rebuild:TAG CMP_CMD=/bkoscratch/rebuild/testvm/rebuild-one.sh ~/backotter-work/cmp-run.sh TAG SLOTS GUEST=DISK%MEM ...
# REBUILD_DIR (default /bkoscratch/rebuild) holds that testvm/ and vms/;
# sudo drops it from the environment, so another one goes in CMP_CMD:
# CMP_CMD="env REBUILD_DIR=DIR DIR/testvm/rebuild-one.sh".
# Builders that don't need root run as m, with TMPDIR=/mnt/bko-ram for their
# small scratch; the root ones (make-from-live.sh, make-debian-zfs.sh,
# make-debian-stack.sh, make-debian-hostile.sh, make-chimera-zfs.sh) without a TMPDIR, so in /tmp: theirs would reach the
# guest's chroot. Images go to REBUILD_DIR. Results: REBUILD_DIR/vms/GUEST/rebuild-build.json and
# rebuild-boot.json; exit 0 only if it built and booted.
#
# Two read-only modes, for testvm/rebuild-on (docs/design/img-speed.md F12),
# which seeds a build host's /bkoscratch/rebuild-inputs from Chopin's; they run
# from anywhere (also sent over ssh as bash -s) and touch nothing:
#   rebuild-one.sh --inputs GUEST
#       the rebuild-inputs folders GUEST's build reads: "own NAME" for the one
#       it takes as SRC (GUEST's, then the folder it shares: elementary8 for
#       elementary8-luks, ...), "uses NAME" for each other one its recipe or
#       ISO check names; exit 2 when there is no recipe.
#   rebuild-one.sh --input-files DIR
#       the names of the files in DIR (a guest's vms/ folder) the build would
#       take as its inputs when GUEST has no rebuild-inputs folder.
#
# Inputs from vm-store (docs/design/iso-store.md 3.3): a build (and
# `rebuild-one.sh --ensure GUEST`, which stops there and says what it got)
# runs testvm/inputs-ensure, as m, for each folder it reads, before staging:
# /bkoscratch/rebuild-inputs/NAME becomes a link to the entry in.NAME's live
# copy here (fetched from Chopin when this host lacks it), held while this
# script's pid runs and released when it exits.  A real folder there is
# unpublished inputs and is used as it is, as before.  Its own folder: GUEST's
# entry, else the one it shares; when neither exists (inputs-ensure's "no such
# entry") its vms/ folder, as before; an entry that exists but can't be had
# here stops the build.  The VIDs go into build.log and rebuild-build.json.
# proxmox9, proxmox9-mirror and qubes43 write their prepared ISO into
# --iso-dir, which a store link (0555) refuses: they get
# /bkoscratch/rebuild-derived/NAME, a real folder of reflink copies of the
# entry's files (refreshed when a size or mtime differs) where the prepared
# ISO stays.  For tests: BKO_INPUTS_ENSURE (inputs-ensure), BKO_REBUILD_ONE_IN
# (the inputs folder), BKO_REBUILD_DERIVED (the derived folder),
# BKO_REBUILD_DERIVED_COPY=full (copies where reflink can't).
set -u
IN=${BKO_REBUILD_ONE_IN:-/bkoscratch/rebuild-inputs}
DER=${BKO_REBUILD_DERIVED:-/bkoscratch/rebuild-derived}
# What of a SRC folder is an input: not the guest's own outputs and records.
input_file() {
    case $1 in
    openSUSE-MicroOS.*.qcow2) return 0 ;;   # microos's input image, not a guest's disk
    *.qcow2|root-password|id_ed25519*|*.log|*.log.*|*.exit|*.start|image-state|vm-run-options|uefi-vars.fd|\
    *-passphrase|*-passphrase-slot1|geli-*.key|*.verified|*.png|*.json|*.part|*.raw|update*|vmupdate*|install-media.*|*.try1|rebuild*) return 1 ;;
    esac
    return 0
}
# The rebuild-inputs folder a guest shares with another, used when it has none of its own.
shares() {
    case $1 in
    elementary8-luks) echo elementary8 ;;   # built from elementary8's ISO
    void-zbm-enc) echo void-zbm ;;          # built from void-zbm's inputs
    slackware15-uefi) echo slackware15 ;;   # built from slackware15's tree
    pclinuxos-bios) echo pclinuxos ;;       # built from pclinuxos's ISO and RPM
    kdelinux-luks) echo kdelinux ;;         # built from kdelinux's sysupdate set
    gnomeos51-tpm) echo gnomeos51 ;;        # built from gnomeos51's ISO and feed copy
    omnios60-mirror) echo omnios60 ;;       # built from omnios60's cloud image
    mageia10-luks) echo mageia10 ;;         # its Live ISO is in mageia10's folder
    guix15-lvm|guix15-zfs) echo guix15 ;;   # built from guix15's installation ISO
    tinyhat64|tinyhat32) echo tinyhat ;;    # built from the tinyhat folder's written images
    alpine325) echo alpine324 ;;            # built with alpine324's Arch ISO and keys
    arch-gptauto) echo arch ;;              # built from arch's ISO and key
    gentoo-btrfs) echo gentoo ;;            # gentoo's OpenRC stage3
    gentoo-luks|gentoo-ugrd) echo gentoo ;; # gentoo's OpenRC stage3
    gentoo-sdboot|gentoo-uki) echo gentoo-systemd ;;   # gentoo-systemd's systemd stage3
    esac
}
MODE=build
case ${1:-} in
--inputs) MODE=inputs; shift; [ $# = 1 ] || { echo "usage: rebuild-one.sh --inputs GUEST" >&2; exit 2; } ;;
--ensure) MODE=ensure; shift; [ $# = 1 ] || { echo "usage: rebuild-one.sh --ensure GUEST" >&2; exit 2; } ;;
--input-files)
    [ $# = 2 ] && [ -d "$2" ] || { echo "usage: rebuild-one.sh --input-files DIR (a folder)" >&2; exit 2; }
    for f in "$2"/*; do
        [ -f "$f" ] || continue
        [ -e "$f.part" ] && continue        # an unfinished download: the builder fetches it
        input_file "${f##*/}" && echo "${f##*/}"
    done
    exit 0 ;;
-*) echo "rebuild-one.sh: unknown option $1" >&2; exit 2 ;;
esac
G=$1 SLOT=${4:-1}
R=${REBUILD_DIR:-/bkoscratch/rebuild} HOME_M=/home/m
T=$R/testvm W=$R/vms/$G
# The copy in R, never the checkout's (whose vms/ is the guests' own).
[ $MODE != build ] || [ "$(readlink -f "$0")" = "$(readlink -f $T/rebuild-one.sh)" ] ||
    { echo "run $T/rebuild-one.sh, or set REBUILD_DIR to this copy's" >&2; exit 2; }
# TMPDIR=/mnt/bko-ram only for the builders run as m: the root ones chroot
# into the guest, where that path doesn't exist.
RAMTMP=/mnt/bko-ram; unset TMPDIR
export COMPARE_SLOT=$SLOT SUDO_USER=m
# The image's name: make-freebsd.sh calls it freebsd$major.qcow2 whatever the
# guest, make-ghostbsd.sh ghostbsd$major.qcow2, make-hardenedbsd.sh
# hardenedbsd$major.qcow2.
IMG=$G; case $G in freebsd15-ufs|freebsd15-geli|freebsd15-geli-bios|freebsd15-geli-ufs) IMG=freebsd15 ;; ghostbsd26-zfs) IMG=ghostbsd26 ;; hardenedbsd15-zfs) IMG=hardenedbsd15 ;; esac
# Built already (only booted again below): no inputs needed.
BUILT=""; [ $MODE = build ] && [ -e $W/$IMG.qcow2 ] && [ "$(cat $W/build.exit 2>/dev/null)" = 0 ] && BUILT=1
# Inputs (the header): inputs-ensure for each folder read, as m, the holds tied to this pid.
ENSURE=${BKO_INPUTS_ENSURE:-$(dirname "$(readlink -f "$0")")/inputs-ensure}
TOK=rebuild-$G-$$ HELD="" USED=()
ie() {
    if [ "$(id -u)" = 0 ]; then runuser -u m -- env PATH="$PATH:/usr/sbin:/sbin" "$ENSURE" "$@"
    else "$ENSURE" "$@"; fi
}
release_inputs() {
    [ -z "$HELD" ] || ie --release $TOK >/dev/null ||
        echo "== $G: inputs-ensure --release $TOK failed; its holds end with this pid" >&2
}
# ensure_in NAME: 0 linked here (or a real folder: unpublished inputs), 4 no such entry,
# else it failed (inputs-ensure said why).  NAME=in.NAME@VID (or =real) goes into USED.
ensure_in() {
    local out rc
    if [ ! -x "$ENSURE" ]; then     # an older copy of testvm/: the folders as they are
        [ -d $IN/$1 ] && { USED+=("$1=as-found"); return 0; }
        return 4
    fi
    HELD=1
    out=$(ie --token $TOK --pid $$ "$1"); rc=$?
    [ $rc = 0 ] && USED+=("$1=${out##*$'\t'}")
    return $rc
}
# Its own folder, else the one it shares (shares()), else (no entry for either) its vms/ folder.
SRC=$HOME_M/backotter-work/vms/$G S=$(shares $G)
if [ $MODE = inputs ] || [ -n "$BUILT" ]; then
    if [ -d $IN/$G ]; then SRC=$IN/$G
    elif [ -n "$S" ] && [ -d $IN/$S ]; then SRC=$IN/$S
    fi
    [ $MODE = inputs ] && SRC=$IN/$G    # (a stand-in: own names it)
else
    if [ $MODE = build ]; then [ -d $T ] || { echo "no $T" >&2; exit 2; }; fi
    trap release_inputs EXIT
    for n in $G $S; do
        ensure_in $n; rc=$?
        case $rc in
        0) SRC=$IN/$n; break ;;
        4) ;;
        *) echo "$G: in.$n is an entry, but this host can't have it (inputs-ensure exit $rc): not building from anything else" >&2
           exit 2 ;;
        esac
    done
    [ "$SRC" = $HOME_M/backotter-work/vms/$G ] && echo "== $G: no entry in.$G${S:+ or in.$S}: its inputs from $SRC"
fi
if [ $MODE = build ]; then [ -d "$SRC" ] || { echo "no $SRC" >&2; exit 2; }; fi
asm() { runuser -u m -- env TMPDIR="$RAMTMP" PATH="$PATH:/usr/sbin:/sbin" "$@"; }
note=()

case $G in
debian12)   cmd=(asm $T/make-debian.sh 12.0.0 ext4 "$W") ;;
debian13)   cmd=(asm $T/make-debian.sh 13.0.0 btrfs "$W") ;;
devuan6)    cmd=(asm $T/make-debian.sh --devuan --init openrc 6.1.1 ext3 "$W") ;;
# kali: from Kali's netinst ISO, SHA256SUMS(.gpg) and kali-signing-key.gpg in
# /bkoscratch/rebuild-inputs/kali (linked and copied in below, so nothing is
# downloaded); kali-rolling's packages as they are at the rebuild.
kali)       cmd=(asm $T/make-debian.sh --kali 2026.3 ext4 "$W") ;;
debian13-zfs) cmd=($T/make-debian-zfs.sh "$W" debian13-zfs) ;;
debian13-stack) cmd=($T/make-debian-stack.sh "$W" debian13-stack) ;;
# debian13-hostile, debian13-4kn (OtterGrind1 round 4's C-GUESTS): host-built
# from trixie's archive like debian13-stack, root; nothing in rebuild-inputs.
debian13-hostile) cmd=($T/make-debian-hostile.sh "$W" debian13-hostile) ;;
debian13-4kn) cmd=($T/make-debian-hostile.sh --4kn "$W" debian13-4kn) ;;
ubuntu24)   cmd=(asm $T/make-ubuntu.sh 24.04 "$W") ;;
ubuntu24-uefi) cmd=(asm $T/make-ubuntu.sh --uefi --name ubuntu24-uefi 24.04.5 "$W") ;;
ubuntu24-luks) cmd=(asm $T/make-ubuntu.sh --uefi --luks --name ubuntu24-luks 24.04.5 "$W") ;;
ubuntu26-uefi) cmd=(asm $T/make-ubuntu.sh --uefi --name ubuntu26-uefi 26.04.1 "$W") ;;
ubuntu26-zfs) cmd=(asm $T/make-ubuntu.sh --uefi --zfs-guided --name ubuntu26-zfs 26.04.1 "$W") ;;
ubuntu26-zfsmirror) cmd=(asm $T/make-ubuntu.sh --zfs-mirror --name ubuntu26-zfsmirror 26.04.1 "$W") ;;
ubuntu26-raid) cmd=(asm $T/make-ubuntu.sh --uefi --raid --name ubuntu26-raid 26.04.1 "$W") ;;
ubuntu26-luks) cmd=(asm $T/make-ubuntu.sh --uefi --luks --name ubuntu26-luks 26.04.1 "$W") ;;
fedora44)   cmd=(asm $T/make-fedora.sh 44-1.7 "$W") ;;
fedora44-uefi) cmd=(asm $T/make-fedora.sh --uefi --name fedora44-uefi 44-1.7 "$W") ;;
fedora44-raid) cmd=(asm $T/make-fedora.sh --uefi --raid --name fedora44-raid 44-1.7 "$W") ;;
# kinoite44: the :44 tag as it is at the rebuild, so newer content than the
# guest's (kinoite44.digest says which).
kinoite44)  cmd=(asm $T/make-fedora.sh --ostree quay.io/fedora/fedora-kinoite:44 --name kinoite44 44-1.7 "$W") ;;
# kinoite45: the same, with the :45 tag as it is at the rebuild.
kinoite45)  cmd=(asm $T/make-fedora.sh --ostree quay.io/fedora/fedora-kinoite:45 --name kinoite45 45-1.4 "$W") ;;
rocky10)    cmd=(asm $T/make-rocky.sh 10.0 "$W") ;;
rocky10-lvm) cmd=(asm $T/make-rocky.sh --lvm 10.0 "$W") ;;
rocky10-raid5) cmd=(asm $T/make-rocky.sh --raid5 10.0 "$W") ;;
rocky10-thinlvm) cmd=(asm $T/make-rocky.sh --thinlvm 10.0 "$W") ;;
tumbleweed) cmd=(asm $T/make-opensuse.sh 20261030 "$W") ;;
# leap16: Agama from Leap 16.1's offline ISO (Build60.2, pinned in
# make-opensuse.sh), its .sha512(.asc) in /bkoscratch/rebuild-inputs/leap16;
# the packages as on the ISO.
leap16)     cmd=(asm $T/make-opensuse.sh leap 16.1 "$W") ;;
# microos: openSUSE's MicroOS VM image of snapshot 20261111, its .sha256 and
# .sha256.asc, from /bkoscratch/rebuild-inputs/microos (only the current
# snapshot's is served); the packages as in the image (vm-update updates it).
microos)    cmd=(asm $T/make-opensuse.sh microos 20261111 "$W") ;;
# aeon: tik from openSUSE's Aeon installer of snapshot 20261111 (Aeon-Installer...raw.xz,
# its .sha256 and .sha256.asc), from /bkoscratch/rebuild-inputs/aeon (only the
# current snapshot's is served), on a new swtpm TPM; the packages as on the stick.
aeon)       cmd=(asm $T/make-opensuse.sh aeon 20261111 "$W") ;;
alpine324)  cmd=(asm $T/make-bootstrap.sh alpine "$W") ;;
# alpine325: alpine324's from Alpine 3.25.0's minirootfs (pinned in
# make-bootstrap.sh, checked against Alpine's key), with the Arch ISO taken
# from alpine324's rebuild-inputs folder (shares()), the minirootfs
# downloaded; apk's v3.25 packages as they are at the rebuild.
alpine325)  cmd=(asm $T/make-bootstrap.sh alpine325 "$W") ;;
void-musl)  cmd=(asm $T/make-bootstrap.sh void "$W") ;;
# void-zbm: glibc Void on ZFS, booted by ZFSBootMenu; a root builder, its inputs
# (Void's ROOTFS, ZBM's release EFI, zbm-kcl, all pinned in the builder) from
# /bkoscratch/rebuild-inputs/void-zbm, copied into W; xbps's packages at the rebuild.
void-zbm)   cmd=($T/make-void-zfs.sh "$W" void-zbm) ;;
# void-zbm-enc: the same with the guide's native encryption; void-zbm's inputs;
# a new zfs-passphrase each build (typed at ZFSBootMenu's prompt by console-boot.py).
void-zbm-enc) cmd=($T/make-void-zfs.sh "$W" void-zbm-enc --encrypt) ;;
chimera)    cmd=(asm $T/make-bootstrap.sh chimera "$W") ;;
chimera-uefi) cmd=(asm $T/make-bootstrap.sh chimera-uefi "$W") ;;
chimera-zfs) cmd=($T/make-chimera-zfs.sh "$W" chimera-zfs) ;;
# gentoo: its stage3 at the pinned date, from /bkoscratch/rebuild-inputs/gentoo
# (Gentoo prunes autobuilds); the tree and packages as they are at the rebuild.
gentoo)     cmd=(asm $T/make-bootstrap.sh gentoo "$W") ;;
# gentoo-systemd: the same, with the systemd stage3 from
# /bkoscratch/rebuild-inputs/gentoo-systemd.
gentoo-systemd) cmd=(asm $T/make-bootstrap.sh gentoo-systemd "$W") ;;
# gentoo-btrfs (gentoo's stage3), gentoo-sdboot and gentoo-uki (gentoo-systemd's),
# from the rebuild-inputs folder each shares (shares()).
gentoo-btrfs) cmd=(asm $T/make-bootstrap.sh gentoo-btrfs "$W") ;;
gentoo-sdboot) cmd=(asm $T/make-bootstrap.sh gentoo-sdboot "$W") ;;
gentoo-uki) cmd=(asm $T/make-bootstrap.sh gentoo-uki "$W") ;;
# gentoo-luks and gentoo-ugrd (gentoo-finish.md GF6a, GF7): gentoo's stage3.
gentoo-luks) cmd=(asm $T/make-bootstrap.sh gentoo-luks "$W") ;;
gentoo-ugrd) cmd=(asm $T/make-bootstrap.sh gentoo-ugrd "$W") ;;
artix-dinit|artix-s6) cmd=(asm $T/make-bootstrap.sh $G "$W") ;;
nixos2605)  cmd=(asm $T/make-bootstrap.sh nixos "$W") ;;
# slackware15, slackware15-uefi: Slackware 15.0's frozen tree (series a, ap,
# d, l, n), in /bkoscratch/rebuild-inputs/slackware15 (slackware64/ and
# CHECKSUMS.md5 with its .asc), checked by make-bootstrap.sh against
# Slackware's key; the 15.0 patches come later, by vm-update.
slackware15) cmd=(asm env SLACKWARE_TREE=$IN/slackware15 $T/make-bootstrap.sh slackware "$W") ;;
slackware15-uefi) cmd=(asm env SLACKWARE_TREE=$IN/slackware15 $T/make-bootstrap.sh slackware-uefi "$W") ;;
# pclinuxos, pclinuxos-bios: PCLinuxOS's KDE ISO and the openssh-server RPM in
# /bkoscratch/rebuild-inputs/pclinuxos (both SHA-256s pinned in make-bootstrap.sh,
# with the Arch ISO it boots), by pclinuxos/install.sh; the ISO's packages only.
pclinuxos)  cmd=(asm $T/make-bootstrap.sh pclinuxos "$W") ;;
pclinuxos-bios) cmd=(asm $T/make-bootstrap.sh pclinuxos-bios "$W") ;;
arch)       cmd=(asm $T/make-arch.sh 2026.10.01 "$W") ;;
cachyos)    cmd=(asm $T/make-arch.sh --cachyos --root-fs jfs 2026.10.01 "$W") ;;
# arch-gptauto: UEFI + GPT, systemd-boot, the ESP mounted only by systemd's
# gpt-auto generator (stick-stacks E7); arch's ISO and key (shares()).
arch-gptauto) cmd=(asm $T/make-arch.sh --gpt-auto 2026.10.01 "$W") ;;
# cachyos-zfs: from CachyOS's live ISO in /bkoscratch/rebuild-inputs/cachyos-zfs
# (or the guest's own dir); CachyOS's and Arch's packages as they are at the rebuild.
cachyos-zfs) cmd=(asm $T/make-cachyos-zfs.sh --iso-dir "$SRC" 260809 "$W") ;;
# pikaos4: from PikaOS's live ISO in /bkoscratch/rebuild-inputs/pikaos4 (or the
# guest's own dir), its SHA-256 pinned in the builder; the ISO's packages only.
pikaos4)    cmd=(asm $T/make-pikaos.sh --iso-dir "$SRC" pikaos4 "$W") ;;
# pikaos4-luks: from pikaos4's ISO (Btrfs on LUKS2, BOOTX64 mode); a new
# console-passphrase each build.
pikaos4-luks) cmd=(asm $T/make-pikaos.sh --iso-dir $IN/pikaos4 pikaos4-luks "$W") ;;
# proxmox9, proxmox9-mirror: Proxmox's automated installer, from the ISO, its
# .asc, the release key and the assistant's .deb in /bkoscratch/rebuild-inputs/proxmox9
# (all pinned in the builder), read from their copies in /bkoscratch/rebuild-derived/proxmox9
# (derive, below), where the prepared ISO is made per first-boot.sh and kept.
proxmox9|proxmox9-mirror) cmd=(asm $T/make-proxmox.sh --iso-dir $DER/proxmox9 $G "$W") ;;
# truenas25, truenas25-mirror: TrueNAS's installer (its JSON-RPC API) from the
# 25.10.6 ISO, then the 25.10.7 and 25.10.8 .update files (truenas25-mirror: 25.10.8
# only), each a new boot environment, in /bkoscratch/rebuild-inputs/truenas25
# (SHA-256 pinned in the builder).
truenas25|truenas25-mirror) cmd=(asm $T/make-truenas.sh --iso-dir $IN/truenas25 $G "$W") ;;
# qubes43: Qubes OS's installer from the R4.3.2 ISO in /bkoscratch/rebuild-inputs/qubes43,
# with its .DIGESTS(.asc) and the release and master keys (all pinned in the builder;
# read from their copies in /bkoscratch/rebuild-derived/qubes43 (derive, below), where the
# prepared ISO is made per qubes/install-grub.cfg and kept), driven by a kickstart and
# keys; the ISO's templates only (no updates: dom0 has no network). Needs nested SVM
# and ~11 GiB of memory; its boot check is the builder's own check boot (below).
qubes43)    cmd=(asm $T/make-qubes.sh --iso-dir $DER/qubes43 $G "$W") ;;
# vanilla3: from Vanilla OS's live ISO in /bkoscratch/rebuild-inputs/vanilla3 (or
# the guest's own dir), its SHA-256 pinned in the builder; the system image
# ghcr.io/vanilla-os/gnome:latest as it is at the rebuild (pulled by albius;
# the builder's abroot upgrade --force fills root B from it). ~22 GiB at its peak.
vanilla3)   cmd=(asm $T/make-vanilla.sh --iso-dir "$SRC" vanilla3 "$W") ;;
# steamos3: Valve's recovery image and its own installer, unattended (its SHA-256
# pinned in the builder; Valve publishes none), then the one OS update into slot
# B from Valve's servers as they are at the rebuild.  Reserve 34 9 (SSD).
steamos3)   cmd=(asm $T/make-steamos.sh steamos3 $IN/steamos3/steamdeck-oobe-repair-20260707.10-3.8.14.img.bz2 "$W") ;;
# kdelinux: KDE Linux installed by kdelinux/install.sh from the rescue stick's
# test image (the newest ~m/backotter-work/images/linux/test/*.img) under QEMU,
# V1 202611240254 then V2 202611270255 by systemd-sysupdate, both from the
# mirrored sysupdate sets in /bkoscratch/rebuild-inputs/kdelinux/sysupdate (every
# SHA-256 pinned in the builder; upstream keeps 4 dailies). ~20 GB in W.
# kdelinux-luks: 202611270255 only, on LUKS2, a new LUKS passphrase,
# console-passphrase, each build (typed at systemd's prompt by console-boot.py).
kdelinux|kdelinux-luks) cmd=(asm $T/make-kdelinux.sh --iso-dir $IN/kdelinux $G "$W") ;;
# anduinos2: from AnduinOS's live ISO in /bkoscratch/rebuild-inputs/anduinos2 (or
# the guest's own dir), its SHA-256 pinned in the builder; the ISO's packages only.
anduinos2)  cmd=(asm $T/make-anduinos.sh "$SRC/AnduinOS-2.0.5-amd64.iso" "$W" anduinos2) ;;
# solus49: from Solus's Xfce live ISO in /bkoscratch/rebuild-inputs/solus49 (or
# the guest's own dir), its SHA-256 pinned in the builder (.sha256sum.sign
# checked on download); eopkg up from the Polaris repository at the rebuild.
solus49)    cmd=(asm $T/make-solus.sh "$SRC/Solus-Xfce-Release-2026-04-18.iso" "$W" solus49) ;;
# mageia10: DrakX's own auto_install from Mageia 10's classic DVD in
# /bkoscratch/rebuild-inputs/mageia10 (its SHA-512 and the release key's
# fingerprint pinned in the builder, the signed .sha512.gpg checked); the
# DVD's packages, then Mageia's online urpmi media.
mageia10)   cmd=(asm $T/make-mageia.sh mageia10 "$SRC/Mageia-10-x86_64.iso" "$W") ;;
# mageia10-luks: BackShot1's mageia-bootstrap.sh --luks (family S) from the
# Live Xfce ISO in mageia10's folder (SHA-512 pinned in it), on a rescue image
# from "make-img.sh --test" in /bkoscratch/rebuild-inputs/mageia10-rescue;
# Mageia's online packages as they are at the rebuild, a new LUKS passphrase,
# console-passphrase, each build. It installs in an 8 GiB VM, with ~12 GiB of
# scratch in /mnt/bko-ram: reserve 16 10.
mageia10-luks) cmd=(asm $T/make-mageia-luks.sh mageia10-luks "$SRC/Mageia-10-Live-Xfce-x86_64.iso" $IN/mageia10-rescue/rescue-test.img "$W") ;;
# kubuntu2604: BackShot1's kubuntu-bootstrap.sh (Calamares 3.3.14's "Erase
# disk" + "Encrypt system" + btrfs, replayed from the ISO's own squashfs) from
# Kubuntu 26.04.1's desktop ISO in /bkoscratch/rebuild-inputs/kubuntu2604 (its
# sha256 pinned in the bootstrap, SHA256SUMS(.gpg) beside it), on a rescue
# image from "make-img.sh --test" in /bkoscratch/rebuild-inputs/kubuntu2604-rescue;
# the ISO's packages, and openssh-server from Ubuntu's archive at the rebuild;
# a new LUKS passphrase, console-passphrase, each build.  It installs in an
# 8 GiB VM, with ~7 GiB of scratch in /mnt/bko-ram and the disk in W: reserve 10 10.
kubuntu2604) cmd=(asm $T/make-kubuntu.sh kubuntu2604 "$SRC/kubuntu-26.04.1-desktop-amd64.iso" $IN/kubuntu2604-rescue/rescue-test.img "$W") ;;
# lubuntu2604: BackShot1's lubuntu-bootstrap.sh (Calamares 3.3.14's "Erase
# disk" + "Encrypt system" + ext4, dracut's initramfs, replayed from the ISO's
# own squashfs layers) from Lubuntu 26.04.1's desktop ISO in
# /bkoscratch/rebuild-inputs/lubuntu2604 (its sha256 pinned in the bootstrap),
# on a rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/lubuntu2604-rescue; the ISO's packages, and
# openssh-server from Ubuntu's archive at the rebuild; a new LUKS passphrase,
# console-passphrase, each build.  It installs in an 8 GiB VM, with ~7 GiB of
# scratch in /mnt/bko-ram and the disk in W: reserve 10 10.
lubuntu2604) cmd=(asm $T/make-lubuntu.sh lubuntu2604 "$SRC/lubuntu-26.04.1-desktop-amd64.iso" $IN/lubuntu2604-rescue/rescue-test.img "$W") ;;
# peppermint: BackShot1's peppermint-bootstrap.sh (Peppermint OS's Devuan
# edition, Calamares 3.3.14's "Erase disk" + "Encrypt system" with runit: a
# 300 MiB ESP at /boot/efi, LUKS1 holding ext4 / with /boot inside, no swap;
# shim and GRUB at EFI/BOOT only) through realworld/peppermint-bootstrap-qemu.sh's
# PEPPERMINT_GUEST mode, from peppermint_devuan-amd64.iso in
# /bkoscratch/rebuild-inputs/peppermint (its size and SHA-512 pinned in the
# bootstrap), on a rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/peppermint-rescue; the ISO's packages, and
# cryptsetup-initramfs, runit-init and openssh-server from Devuan's archive
# at the rebuild; a new LUKS passphrase, console-passphrase, each build.  It
# installs in an 8 GiB VM, with ~5 GiB of scratch in /mnt/bko-ram and the
# disk in W: reserve 8 12 (make-peppermint.sh; docs/design/peppermint.md).
peppermint) cmd=(asm $T/make-peppermint.sh peppermint "$SRC/peppermint_devuan-amd64.iso" $IN/peppermint-rescue/rescue-test.img "$W") ;;
# sparky: BackShot1's sparky-bootstrap.sh (SparkyLinux 8.4 Xfce, Calamares
# 3.3.14's "Erase disk" + "Encrypt system": a 300 MiB ESP at /boot/efi, LUKS1
# holding ext4 / with /boot inside, no swap; shim and GRUB in EFI/Sparky with
# its NVRAM entry, EFI/debian and the fallback) through
# realworld/sparky-bootstrap-qemu.sh's SPARKY_GUEST mode, from
# sparkylinux-8.4-x86_64-xfce.iso in /bkoscratch/rebuild-inputs/sparky-8.4
# (its sha256 pinned in the bootstrap; the signed sum list beside it), on a
# rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/sparky-rescue; the ISO's packages, and
# openssh-server from Debian's archive at the rebuild; a new LUKS passphrase,
# console-passphrase, each build.  It installs in an 8 GiB VM, with ~5 GiB of
# scratch in /mnt/bko-ram and the disk in W: reserve 8 12 (make-sparky.sh;
# docs/design/sparky.md "The farm guest (sparky)").
sparky) cmd=(asm $T/make-sparky.sh sparky "$IN/sparky-8.4/sparkylinux-8.4-x86_64-xfce.iso" $IN/sparky-rescue/rescue-test.img "$W") ;;
# parrot7: BackShot1's parrot-bootstrap.sh (Calamares 3.3.14's "Erase disk" +
# "Encrypt system": LUKS1 with /boot inside, btrfs @ and @home, GRUB
# cryptodisk, replayed from the ISO's own squashfs) from Parrot OS 7.5's
# Parrot-home-7.5_amd64.iso in /bkoscratch/rebuild-inputs/parrot7 (its sha256
# pinned in the bootstrap, signed-hashes.txt beside it), on a rescue image
# from "make-img.sh --test" in /bkoscratch/rebuild-inputs/parrot7-rescue; the
# ISO's packages, and openssh-server from deb.parrotsec.io at the rebuild; a
# new LUKS passphrase, console-passphrase (typed at GRUB), each build.  It
# installs in an 8 GiB VM, with ~6 GiB of scratch in /mnt/bko-ram and the
# disk in W: reserve 8 12.  (Unpublished so far: docs/design/parrot.md, "The
# parrot7 guest".)
parrot7)    cmd=(asm $T/make-parrot.sh parrot7 "$SRC/Parrot-home-7.5_amd64.iso" $IN/parrot7-rescue/rescue-test.img "$W") ;;
# pearos2611: BackShot1's pearos-bootstrap.sh (Calamares 3.4.2's "Erase disk"
# + "Encrypt system": LUKS1 with /boot inside, GRUB cryptodisk, replayed from
# the ISO's own squashfs) from pearOS NiceC0re 2026.11's ISO in
# /bkoscratch/rebuild-inputs/pearos2611 (its sha256 pinned in the bootstrap;
# no signature exists), on a rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/pearos2611-rescue; the ISO's packages, and
# chwd-install's from the network at the rebuild; a new LUKS passphrase,
# console-passphrase, each build.  It installs in an 8 GiB VM, with ~6 GiB of
# scratch in /mnt/bko-ram and the disk in W: reserve 8 10.
pearos2611) cmd=(asm $T/make-pearos.sh pearos2611 "$SRC/pearOS-NiceC0re-2026.11-x86_64.iso" $IN/pearos2611-rescue/rescue-test.img "$W") ;;
# tuxedo: BackShot1's tuxedo-bootstrap.sh (tux-install.sh's encrypted
# whole-disk install: ext3 /boot, ESP, LUKS2 holding LVM "system"/"root",
# ext4 /; replayed from the ISO's own squashfs) from TUXEDO OS's
# TUXEDO-OS-202610191505.iso in /bkoscratch/rebuild-inputs/tuxedo (its
# sha256 pinned in the bootstrap), on a rescue image from "make-img.sh
# --test" in /bkoscratch/rebuild-inputs/tuxedo-rescue; the ISO's packages,
# and openssh-server from TUXEDO's archive at the rebuild; a new LUKS
# passphrase, console-passphrase, each build.  It installs in an 8 GiB VM,
# with ~7 GiB of scratch in /mnt/bko-ram (the stick's copy, the fake
# mybig512 with the 5.0 GB ISO) and the disk in W: reserve 8 10
# (docs/design/tuxedo.md "The farm guest").
tuxedo) cmd=(asm $T/make-tuxedo.sh tuxedo "$SRC/TUXEDO-OS-202610191505.iso" $IN/tuxedo-rescue/rescue-test.img "$W") ;;
# deepin25: BackShot1's deepin-bootstrap.sh --luks (deepin's own installer
# backend, its "full disk encryption": LUKS2 holding LVM SWAP, Roota and
# _dde_data; immutable deepin) through realworld/deepin-bootstrap-qemu.sh,
# from deepin-desktop-community-25.3.0-amd64.iso in
# /bkoscratch/rebuild-inputs/deepin25 (its sha256 pinned in the bootstrap),
# on a rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/deepin25-rescue; the ISO's packages, and
# openssh-server's debs from the network at the rebuild; a new LUKS
# passphrase, luks-passphrase (typed on the keyboard), each build.  It
# installs in an 8 GiB VM, with ~9 GiB of scratch in /mnt/bko-ram (the
# stick's copy, the fake mybig512 with the 7.2 GB ISO) and the 80 GiB NVMe
# disk and its copy (~36 GiB at the peak) in W: reserve 10 10
# (make-deepin.sh; docs/design/deepin.md "The farm guest").
deepin25) cmd=(asm $T/make-deepin.sh deepin25 "$SRC/deepin-desktop-community-25.3.0-amd64.iso" $IN/deepin25-rescue/rescue-test.img "$W") ;;
# ultramarine45: BackShot1's ultramarine-bootstrap.sh (Anaconda 45.30's Web UI
# "Use entire disk" + "Encrypt": ESP, ext4 /boot, LUKS2 holding btrfs root and
# home; replayed from the ISO's own installer) through
# realworld/ultramarine-bootstrap-qemu.sh's ULTRAMARINE_GUEST mode, from
# ultramarine-45-live-anaconda-x86_64.iso in
# /bkoscratch/rebuild-inputs/ultramarine45 (its sha256 pinned in the
# bootstrap; FyraLabs publish no signature; kept on czerny, with the
# installer study in reference/), on a rescue image from "make-img.sh --test"
# in /bkoscratch/rebuild-inputs/kubuntu2604-rescue (cinqcent's, the one the
# first build used); the ISO's packages only, no network; a new LUKS
# passphrase, console-passphrase, each build.  It installs in an 8 GiB VM,
# with ~6 GiB of scratch in /mnt/bko-ram (the stick's copy, the fake mybig512
# with the 4.3 GB ISO) and the 32 GiB disk (~6 GiB written) in W: reserve 8 10
# (make-ultramarine.sh; docs/design/ultramarine.md "The farm guest").
ultramarine45) cmd=(asm $T/make-ultramarine.sh ultramarine45 "$SRC/ultramarine-45-live-anaconda-x86_64.iso" $IN/kubuntu2604-rescue/rescue-test.img "$W") ;;
# debian14: BackShot1's debian14-bootstrap.sh (Debian 14 forky: ESP, ext4
# /boot, LUKS2 XFS /, LUKS2 btrfs /home, LUKS2 ZFS data pool tank, swap; shim
# and GRUB) through realworld/debian14-bootstrap-qemu.sh's DEBIAN14_GUEST
# mode, from the weekly debian-testing-amd64-netinst.iso of 2026-12-14 in
# /bkoscratch/rebuild-inputs/debian14 (its sha256 pinned in the bootstrap;
# DEBIAN14_ISO_SHA256 takes a later weekly build, checked against Debian's
# signed SHA256SUMS), on a rescue image from "make-img.sh --test" in
# /bkoscratch/rebuild-inputs/debian14-rescue (sha256 0c7c028e..., the one the
# first build used; both first kept on cinqcent in /bkoscratch/debian14-wt/
# inputs); the rest of forky from deb.debian.org on the day, so a rebuild
# needs the network and its packages move with testing; zfs-dkms builds the
# module in the chroot; a new LUKS passphrase, console-passphrase, each
# build.  Reserve 10 16 (make-debian14.sh; docs/design/debian14.md "The farm
# guest").
debian14) cmd=(asm $T/make-debian14.sh debian14 "$SRC/debian-testing-amd64-netinst.iso" $IN/debian14-rescue/rescue-test.img "$W") ;;
# guix15, guix15-bios, guix15-luks, guix15-lvm, guix15-zfs: from Guix's
# 1.5.0 installation ISO in /bkoscratch/rebuild-inputs/guix15 (its SHA-256
# pinned in the builder, its .sig checked on download), with 1.5.0's
# substitutes at the rebuild (guix15-luks, guix15-lvm: a new LUKS
# passphrase, console-passphrase, each build; guix15-zfs: zfs built in the
# install, never substituted, and its pool made on the first boot).
guix15|guix15-bios|guix15-luks|guix15-lvm|guix15-zfs) cmd=(asm $T/make-guix.sh --iso-dir $IN/guix15 $G "$W") ;;
# uc24, uc24-fde: Ubuntu Core 24's stock signed image in
# /bkoscratch/rebuild-inputs/ubuntu-core24 (its SHA-256 pinned in the builder,
# SHA256SUMS beside it), every snap refreshed from the store at the rebuild.
# uc24-fde's recovery key goes beside W (W.recovery), never over the guest's own
# in rebuild-inputs. Its boot check below boots on copies of W's uefi-vars.fd
# and tpm/ (vm-run-options' --guest-vars and --guest-tpm, under --ram), as
# every test boot of it does: the same machine, so it unlocks unattended.
uc24)       cmd=(asm $T/make-ubuntu-core.sh uc24 $IN/ubuntu-core24/ubuntu-core-24-amd64.img.xz "$W") ;;
uc24-fde)   cmd=(asm $T/make-ubuntu-core.sh --recovery-key-file "$W.recovery" uc24-fde $IN/ubuntu-core24/ubuntu-core-24-amd64.img.xz "$W") ;;
# tinyhat64: Tiny Hat 1.0.9's written x86_64 image in /bkoscratch/rebuild-inputs/tinyhat/1.0.9
# (its SHA-256 pinned in the builder; that release's SHA256SUMS beside it, whose .asc was
# checked with the signer's key from Arch Linux's keyring when it was fetched):
# THDATA made by Tiny Hat's first boot, the key and dropbear put on it offline
# (sudo: losetup, mount), then the package tree from Arch's mirrors as they
# are at the rebuild, and the marks.  ~1 GiB of scratch in /mnt/bko-ram:
# reserve 6 2.
tinyhat64)  cmd=(asm $T/make-tinyhat.sh tinyhat64 $IN/tinyhat/1.0.9/tinyhat-x86_64-1.0.9.img.gz "$W") ;;
# tinyhat32: the same from Tiny Hat 1.0.9's written i686 image beside it (its
# SHA-256 pinned in the builder, in the same SHA256SUMS), every boot under
# SeaBIOS (its kernel has no EFI; vm-run-options without --uefi, so the boot
# check below is SeaBIOS too); the package tree from archlinux32's mirrors as
# they are at the rebuild.  ~1 GiB of scratch in /mnt/bko-ram: reserve 6 2.
tinyhat32)  cmd=(asm $T/make-tinyhat.sh tinyhat32 $IN/tinyhat/1.0.9/tinyhat-i686-1.0.9.img.gz "$W") ;;
# gnomeos51, gnomeos51-tpm: upstream's raw pre-install (systemd-repart --image)
# of GNOME OS 51.1's ISO in /bkoscratch/rebuild-inputs/gnomeos51 (its SHA-256
# pinned in make-gnomeos.sh; GNOME publishes none), then the one update into
# slot B from the local copy of the feed's 51.1-66 files beside it
# (sysupdate-51.1-66: the signed SHA256SUMS and that build's usr, verity, UKI),
# so the build is the same whatever the feed holds today. gnomeos51-tpm's
# recovery key goes beside W (W.recovery), as uc24-fde's; its boot check boots
# on copies of W's uefi-vars.fd (GNOME's keys enrolled) and tpm/.
gnomeos51)  cmd=(asm $T/make-gnomeos.sh gnomeos51 $IN/gnomeos51/gnome_os_51.1-x86_64.iso "$W") ;;
gnomeos51-tpm) cmd=(asm $T/make-gnomeos.sh --recovery-key-file "$W.recovery" gnomeos51-tpm $IN/gnomeos51/gnome_os_51.1-x86_64.iso "$W") ;;
endeavouros) cmd=(asm $T/make-arch.sh --live endeavouros "$SRC/EndeavourOS_Titan-Nova-2026.08.15.iso" 2026.10.01 "$W") ;;
endeavouros-grub) cmd=(asm $T/make-arch.sh --live endeavouros-grub $IN/endeavouros/EndeavourOS_Titan-Nova-2026.08.15.iso 2026.10.01 "$W") ;;
manjaro)    cmd=(asm $T/make-arch.sh --live manjaro "$SRC/manjaro-xfce-26.1.1-minimal-260825-linux71.iso" 2026.10.01 "$W") ;;
# garuda: from Garuda's dr460nized live ISO in /bkoscratch/rebuild-inputs/garuda,
# its SHA-256 pinned in make-arch.sh; Garuda's, chaotic-aur's and Arch's packages
# as on the ISO.
garuda)     cmd=(asm $T/make-arch.sh --live garuda "$SRC/garuda-dr460nized-linux-garuda-260819.iso" 2026.10.01 "$W") ;;
# biglinux: from BigLinux's k618 live ISO in /bkoscratch/rebuild-inputs/biglinux,
# SHA-256 1d12186abab0a2cb33ee9f0edd30140cd8ed842aa081e90ad4f0e3d050e6ae90, pinned
# in make-arch.sh (BigLinux signs no ISO); its rootfs and desktopfs as on the ISO.
biglinux)   cmd=(asm $T/make-arch.sh --live biglinux "$SRC/biglinux_2026-10-03_k618.iso" 2026.10.01 "$W") ;;
mx25)       cmd=($T/make-from-live.sh mx ext2 "$SRC/MX-25.3_Xfce_x64.iso" "$W" mx25) ;;
mint22)     cmd=($T/make-from-live.sh mint f2fs "$SRC/linuxmint-22.3-xfce-64bit.iso" "$W" mint22) ;;
pop24)      cmd=($T/make-from-live.sh pop ext4 "$SRC/pop-os_24.04_amd64_intel_20.iso" "$W" pop24) ;;
zorin18)    cmd=($T/make-from-live.sh zorin nilfs2 "$SRC/Zorin-OS-18.1-Core-64-bit.iso" "$W" zorin18) ;;
neon24)     cmd=($T/make-from-live.sh neon ext4 "$SRC/neon-user-desk-20261025-1825.iso" "$W" neon24) ;;
elementary8) cmd=($T/make-from-live.sh elementary ext4 "$SRC/elementaryos-8.1-stable-amd64.20260219.iso" "$W" elementary8) ;;
elementary8-luks) cmd=($T/make-from-live.sh --luks elementary ext4 "$SRC/elementaryos-8.1-stable-amd64.20260219.iso" "$W" elementary8-luks) ;;
omarchy)    cmd=(asm $T/make-omarchy.sh 4.0.6 "$W") ;;
freebsd15)  cmd=(asm $T/make-freebsd.sh 15.1 zfs "$W") ;;
freebsd15-ufs) cmd=(asm $T/make-freebsd.sh 15.1 ufs "$W") ;;
freebsd15-geli) cmd=(asm $T/make-freebsd.sh --uefi-geli 15.1 zfs "$W") ;;
freebsd15-geli-bios) cmd=(asm $T/make-freebsd.sh --bios-geli 15.1 zfs "$W") ;;
freebsd15-geli-ufs) cmd=(asm $T/make-freebsd.sh --geli-ufs 15.1 ufs "$W") ;;
freebsd14)  cmd=(asm $T/make-freebsd.sh 14.5 zfs "$W") ;;
hardenedbsd15) cmd=(asm $T/make-hardenedbsd.sh 15 23 ufs "$W") ;;
hardenedbsd15-zfs) cmd=(asm $T/make-hardenedbsd.sh 15 23 zfs "$W") ;;
# ghostbsd26: its install VM takes 8 GB (INSTALL_MEMORY): reserve ~9 GiB.
ghostbsd26) cmd=(asm $T/make-ghostbsd.sh 26.2-R15.1p6 ufs "$W") ;;
ghostbsd26-zfs) cmd=(asm $T/make-ghostbsd.sh 26.2-R15.1p6 zfs "$W") ;;
aerynos)    cmd=(asm $T/make-aerynos.sh 2026.11 2026-11-02-unstable-stream "$W") ;;
openbsd8)   cmd=(asm $T/make-openbsd.sh 8.0 "$W") ;;
netbsd11)   cmd=(asm $T/make-netbsd.sh 11.1 "$W") ;;
alpinebsd)  cmd=(asm $T/make-netbsd.sh --alpinebsd 11.0 "$W") ;;
dragonfly6) cmd=(asm $T/make-dragonfly.sh 6.4.2 "$W") ;;
dragonfly6-uefi) cmd=(asm $T/make-dragonfly.sh --uefi 6.4.2 "$W") ;;
omnios58)   cmd=(asm $T/make-omnios.sh r151058 "$W") ;;
# omnios60, omnios60-mirror: OmniOS r151060's cloud image in
# /bkoscratch/rebuild-inputs/omnios60, checked by make-omnios.sh against its
# .sha256 (OmniOS signs neither). r151060 has illumos 18322's virtio notify fix.
omnios60)   cmd=(asm $T/make-omnios.sh r151060 "$W") ;;
omnios60-mirror) cmd=(asm $T/make-omnios.sh --rpool-mirror r151060 "$W") ;;
# oi2610: OpenIndiana's text ISO and its installer, driven over the console;
# oi2610-bios: OpenIndiana's supplemental cloud image. Both in
# /bkoscratch/rebuild-inputs/GUEST, their SHA-256s pinned in make-openindiana.sh
# (OpenIndiana signs neither); the packages as on the media (no pkg update).
oi2610)     cmd=(asm $T/make-openindiana.sh oi2610 "$SRC/OI-hipster-text-20261030.iso" "$W") ;;
oi2610-bios) cmd=(asm $T/make-openindiana.sh --cloud oi2610-bios "$SRC/OI-hipster-cloudimage-20261107.img.zst" "$W") ;;
sculpt2610) cmd=(asm $T/make-sculpt.sh 26.10 "$W") ;;
*) echo "no recipe for $G" >&2; exit 2 ;;
esac
# Never two VMs on one port: compare.py's boot uses 2230 + COMPARE_SLOT.
if [ $MODE = build ] && ss -ltnH "sport = :$((2230 + SLOT))" | grep -q .; then echo "port $((2230 + SLOT)) is taken" >&2; exit 2; fi
# The ISO: the recipe's .iso argument, wherever options put it.
ISO="" what=ISO
case $G in mx25|mint22|pop24|zorin18|neon24|elementary8|elementary8-luks|anduinos2|solus49|mageia10|mageia10-luks|kubuntu2604|lubuntu2604|peppermint|sparky|pearos2611|parrot7|tuxedo|deepin25|ultramarine45|debian14)
    for a in "${cmd[@]}"; do case $a in *.iso) ISO=$a ;; esac; done ;;
proxmox9|proxmox9-mirror) ISO=$IN/proxmox9/proxmox-ve_9.2-1.iso ;;
truenas25|truenas25-mirror) ISO=$IN/truenas25/TrueNAS-SCALE-25.10.6.iso ;;
qubes43) ISO=$IN/qubes43/Qubes-R4.3.2-x86_64.iso ;;
uc24|uc24-fde) ISO=$IN/ubuntu-core24/ubuntu-core-24-amd64.img.xz what=image ;;
tinyhat64) ISO=$IN/tinyhat/1.0.9/tinyhat-x86_64-1.0.9.img.gz what=image ;;
tinyhat32) ISO=$IN/tinyhat/1.0.9/tinyhat-i686-1.0.9.img.gz what=image ;;
steamos3) ISO=$IN/steamos3/steamdeck-oobe-repair-20260707.10-3.8.14.img.bz2 what=image ;;
gnomeos51|gnomeos51-tpm) ISO=$IN/gnomeos51/gnome_os_51.1-x86_64.iso ;;
esac
# The other folders the build reads: every one the recipe's words or the ISO name (a
# word with $IN/ in it, anywhere), less its own.
uses() {
    for a in "${cmd[@]}" "$ISO"; do
        while [[ $a == *"$IN/"* ]]; do
            a=${a#*"$IN/"}; n=${a%%/*}; n=${n%%[!A-Za-z0-9._-]*}
            [ -n "$n" ] && [ "$n" != $G ] && [ "$n" != "$S" ] && echo "$n"
        done
    done | awk '!seen[$0]++'
}
if [ $MODE = inputs ]; then
    # own: GUEST's folder, then the one it shares; uses: the others.
    echo "own $G"; [ -n "$S" ] && echo "own $S"
    uses | sed 's/^/uses /'
    exit 0
fi
# derive NAME: DER/NAME, a real folder of IN/NAME's files (reflink copies; one made
# again when its size or mtime differs from the input's, one the input lacks dropped),
# beside the prepared ISOs its builder makes and keeps there (*-auto-part-*.iso*,
# *-bko-*.iso*).  As m.
derive() {
    local py=(python3 -I - "$IN/$1" "$DER/$1")
    [ "$(id -u)" = 0 ] && py=(runuser -u m -- env BKO_REBUILD_DERIVED_COPY="${BKO_REBUILD_DERIVED_COPY:-}" "${py[@]}")
    "${py[@]}" <<'EOF'
import fcntl, fnmatch, os, shutil, sys
src, dst = sys.argv[1], sys.argv[2]
FICLONE, KEEP = 0x40049409, ("*-auto-part-*.iso*", "*-bko-*.iso*")
full = os.environ.get("BKO_REBUILD_DERIVED_COPY") == "full"
want = {}
for d, dns, fns in os.walk(src):
    for n in fns:
        p = os.path.join(d, n)
        r = os.path.relpath(p, src)
        if r != ".vm-store.json" and not any(fnmatch.fnmatch(n, k) for k in KEEP) and os.path.isfile(p):
            want[r] = p
if not want:
    sys.exit(f"derive: {src} has no files")
os.makedirs(dst, exist_ok=True)
new = 0
for r, p in sorted(want.items()):
    q, st = os.path.join(dst, r), os.stat(p)
    try:
        qs = os.stat(q)
        if (qs.st_size, qs.st_mtime_ns) == (st.st_size, st.st_mtime_ns):
            continue
    except FileNotFoundError:
        pass
    os.makedirs(os.path.dirname(q), exist_ok=True)
    tmp = q + ".derive-tmp"
    with open(p, "rb") as a, open(tmp, "wb") as b:
        try:
            fcntl.ioctl(b.fileno(), FICLONE, a.fileno())
        except OSError as e:
            if not full:
                b.close()
                os.unlink(tmp)
                sys.exit(f"derive: {p} can't be reflinked into {dst} ({e.strerror}): put {dst} on that "
                         f"file system (BKO_REBUILD_DERIVED), or BKO_REBUILD_DERIVED_COPY=full")
            shutil.copyfileobj(a, b, 1 << 20)
    os.chmod(tmp, st.st_mode & 0o7777 | 0o200)
    os.utime(tmp, ns=(st.st_atime_ns, st.st_mtime_ns))
    os.replace(tmp, q)
    new += 1
gone = 0
for d, dns, fns in os.walk(dst):
    for f in fns:
        r = os.path.relpath(os.path.join(d, f), dst)
        if r not in want and not any(fnmatch.fnmatch(f, k) for k in KEEP):
            os.unlink(os.path.join(d, f))
            gone += 1
print(f"== {dst}: {len(want)} input file(s) from {src}, {new} copied anew, {gone} dropped")
EOF
}
if [ $MODE = ensure ] || [ -z "$BUILT" ]; then
    for n in $(uses); do
        ensure_in $n; rc=$?
        case $rc in
        0) ;;
        4) echo "== $G: no entry in.$n and no folder $IN/$n here: the build may miss what it reads there" ;;
        *) echo "$G: in.$n can't be had here (inputs-ensure exit $rc): not building" >&2; exit 2 ;;
        esac
    done
    case $G in
    proxmox9|proxmox9-mirror) derive proxmox9 || exit 2 ;;
    qubes43) derive qubes43 || exit 2 ;;
    esac
    [ ${#USED[@]} = 0 ] || echo "== $G: inputs: ${USED[*]}"
fi
if [ $MODE = ensure ]; then
    echo "SRC $SRC"
    exit 0
fi
[ -z "$ISO" ] || [ -f "$ISO" ] || { echo "no $what $ISO" >&2; exit 2; }
leftovers() {  # what a failed root builder may leave: this build's loop devices; mounts, pools, arrays, VGs and LUKS volumes of any build on the host
    { losetup -a | grep -F "$W"; findmnt -rno TARGET | grep -E '^/mnt/(bko-debian-zfs|bko-debian-stack|bko-debian-hostile|bko-chimera-zfs|live-)'
      zpool list -H -o name 2>/dev/null | grep -E '^bko(dz|cz)'
      # make-from-live.sh --layout distinst: VG "data" on a loop device (or in cryptdata), LUKS volume "cryptdata".
      pvs --devicesfile "" --noheadings -o vg_name,pv_name 2>/dev/null | awk '$1 == "data" && $2 ~ /^\/dev\/(loop|mapper\/cryptdata$)/ { print "vg-data:" $2 }'
      ls /dev/md 2>/dev/null | grep '^bkos'; dmsetup ls 2>/dev/null | awk '$1 ~ /^bkos/ || $1 == "cryptdata" || $1 == "vda2_crypt" { print $1 }'; } | tr '\n' ' '
}

mkdir -p $R/vms && chown m:m $R $R/vms
if [ -e $W/$IMG.qcow2 ] && [ "$(cat $W/build.exit 2>/dev/null)" = 0 ]; then
    echo "== $G: already built; booting it again"
else
    # A fresh WORK_DIR: a failed attempt's leftovers would stop the builder.
    if [ -e $W ]; then mv $W $W.failed-$(date +%s); fi
    install -d -o m -g m $W
    # The inputs: everything in SRC but the guest's own outputs. Big files
    # are linked (only read), small ones copied (some builders rewrite them).
    for f in "$SRC"/*; do
        [ -f "$f" ] || continue
        [ -e "$f.part" ] && continue        # an unfinished download: the builder fetches it
        b=${f##*/}
        input_file "$b" || continue
        if [ "$(stat -Lc %s "$f")" -gt $((64 << 20)) ]; then ln -s "$(readlink -f "$f")" $W/$b
        else cp -L "$f" $W/$b; fi
    done
    # Debian's builder reads debian-signing-key.gpg, the old one debian-cd-key.gpg.
    [ -e $W/debian-cd-key.gpg ] && [ ! -e $W/debian-signing-key.gpg ] && cp $W/debian-cd-key.gpg $W/debian-signing-key.gpg
    chown -h m:m $W/* 2>/dev/null
    for l in $W/*; do [ -L "$l" ] && [ ! -e "$l" ] && { echo "$l: target gone" >&2; exit 2; }; done
    echo "== $G: building: ${cmd[*]}"
    # What builds it, for rebuild-build.json: the commit this copy of testvm/ is of
    # (sync-hosts.sh's stamp), and the builder script as it is now.
    tree=$(awk 'NR == 1 { print $1 }' $T/.backotter-commit 2>/dev/null | tr -cd 'A-Za-z0-9._-')
    sum=none
    for b in "${cmd[@]}"; do
        case $b in $T/make-*.sh) sum=$(sha256sum <"$b" | cut -d' ' -f1); break ;; esac
    done
    t0=$(date +%s)
    { [ ${#USED[@]} = 0 ] || echo "== rebuild-one.sh: inputs: ${USED[*]}"; } >$W/build.log
    (cd $W && "${cmd[@]}") >>$W/build.log 2>&1
    rc=$?
    echo $rc >$W/build.exit; chown m:m $W/build.log $W/build.exit
    echo "== $G: builder exit $rc after $(( $(date +%s) - t0 )) s"
    tail -5 $W/build.log
    left=""; [ $rc = 0 ] || left=$(leftovers)
    printf '{"guest": "%s", "build_exit": %d, "build_s": %d, "leftovers": "%s", "inputs": "%s", "testvm_commit": "%s", "builder_sha256": "%s"}\n' \
        $G $rc $(( $(date +%s) - t0 )) "$left" "${USED[*]-}" "${tree:-none}" "${sum:-none}" >$W/rebuild-build.json
    [ -n "$left" ] && echo "== $G: left behind: $left"
    [ $rc = 0 ] && [ -e $W/$IMG.qcow2 ] || { echo "== $G: build failed"; exit 1; }
fi

# Hardware the builder should have recorded: if it didn't and the old guest
# has some, borrow it for the boot, and say so (a finding about the builder).
if [ ! -e $W/vm-run-options ] && [ -e $HOME_M/backotter-work/vms/$G/vm-run-options ]; then
    cp $HOME_M/backotter-work/vms/$G/vm-run-options $W/vm-run-options.borrowed
fi
[ -e $W/vm-run-options.borrowed ] && [ ! -e $W/vm-run-options ] &&
    note+=("vm-run-options not written by the builder; borrowed the old guest's: $(cat $W/vm-run-options.borrowed)")

echo "== $G: booting it"
rm -f $W/rebuild-boot.json $W/vm-run.*.qcow2 $W/rebuild-boot-console.log.monitor
if [ $G = sculpt2610 ]; then
    asm $T/sculpt-check.sh $W >$W/rebuild-boot.log 2>&1; brc=$?
    printf '{"guest": "%s", "boot": {"sculpt_check_exit": %d}}\n' $G $brc >$W/rebuild-boot.json
elif [ $G = qubes43 ]; then
    # No network in dom0, so no SSH: bko-qubes-check.service's serial lines.
    asm $T/make-qubes.sh --check-only $G $W >$W/rebuild-boot.log 2>&1; brc=$?
    printf '{"guest": "%s", "boot": {"qubes_check_exit": %d}}\n' $G $brc >$W/rebuild-boot.json
else
    python3 -I - "$T/compare" "$W" "$IMG" "${note[@]+"${note[@]}"}" >$W/rebuild-boot.log 2>&1 <<'EOF'
import json, shlex, sys
from pathlib import Path
sys.path.insert(0, sys.argv[1])
w = Path(sys.argv[2]); notes = sys.argv[4:]
try:
    import compare as c     # in the try: it exits at import on a bad COMPARE_SLOT
    # The BSDs' and OmniOS's way to power off, where Linux's poweroff isn't one.
    ssh = c.VM.ssh
    # (In sh: DragonFly root's shell is csh.)
    OFF = "sync; sh -c 'PATH=/sbin:/usr/sbin:$PATH; poweroff || halt -p || shutdown -p now || shutdown -y -i5 -g0'"
    c.VM.ssh = lambda self, cmd, *a, **k: ssh(self, OFF if cmd == "sync; poweroff" else cmd, *a, **k)
    cfg = c.GuestConfig(w)
    cfg.base = w / f"{sys.argv[3]}.qcow2"
    borrowed = w / "vm-run-options.borrowed"
    if borrowed.exists() and cfg.options is None:   # in memory only: W keeps what the builder wrote
        opts, cfg.options = shlex.split(borrowed.read_text()), []
        while opts:
            o = opts.pop(0)
            if o == "--disk" and opts:
                cfg.disks.append(w / opts.pop(0))
            elif o == "--guest-vars" and opts:
                cfg.vars = w / opts.pop(0)
            elif o == "--guest-tpm" and opts:
                cfg.tpm = w / opts.pop(0)
            else:
                cfg.options.append(o)
    b = c.boot([cfg.base] + cfg.disks, cfg, cfg.source_hardware(cfg.hardware({})), w / "rebuild-boot-console.log")
except BaseException as e:
    b = {"ssh": False, "error": repr(e)}
json.dump({"guest": w.name, "boot": b, "notes": notes}, open(w / "rebuild-boot.json", "w"), indent=1)
print(json.dumps(b))
sys.exit(0 if b.get("ssh") else 1)
EOF
    brc=$?
fi
chown m:m $W/rebuild-boot* 2>/dev/null
tail -3 $W/rebuild-boot.log
echo "== $G: boot check exit $brc"
exit $brc
