#!/usr/bin/env bash
# Build a slimmed copy of the base layer of Ubuntu Server's live ISO
# (casper/ubuntu-server-minimal.squashfs) for the BackOtter rescue stick.
#
# Usage: sudo ./slim-base-layer.sh [--tiers "1 2 3"] SOURCE_ISO OUT_DIR
#
# It always starts from the untouched Ubuntu ISO, so the same cuts can be
# re-applied to every point release.  First it brings the base up to date:
# every package to the release's current version from Ubuntu's -security and
# -updates pockets, the kernel too, and the old kernel purged (the base keeps
# one).  The ISO's vmlinuz and initrd are for the old kernel, so the new
# kernel's (signed) vmlinuz and a casper initrd for it, made in a throwaway
# overlay with casper and initramfs-tools as Ubuntu's live builds make it,
# go beside the base for make-img.sh.  The base also gets the boot splash's
# engine (plymouth and its two-step plugin, docs/design/plymouth.md), so that
# the casper initrd carries it; its theme comes from BackOtter's layer.
# OUT_DIR receives:
#   rootfs/                          the slimmed tree
#   ubuntu-server-minimal.squashfs   the rebuilt layer
#   ubuntu-server-minimal.manifest   package list, in the format Ubuntu ships
#   ubuntu-server-minimal.size       unpacked size in bytes
#   vmlinuz, initrd                  the base's kernel, and casper's initrd for it
#   report.txt                       what was updated and removed, and the size change
#
# The cuts come in three tiers (see the TIER sections below):
#   1  software a rescue stick never runs: tracing and debug tools plus the
#      LLVM/Clang they drag in, snapd, kernel headers, and what that orphans
#   2  firmware for the other architecture's hardware: ARM SoCs' on an amd64
#      image, x86 SoCs' (whose drivers arm64's kernel doesn't build) on arm64's
#   3  firmware for hardware no PC contains: data-centre switch ASICs
#
# The image's architecture is the ISO's (amd64 or arm64), and the build host's
# must be the same: the chroots run the base's own binaries.  arm64's
# differences: tier 2's list, and mksquashfs without a BCJ filter.
# --settings ARCH prints what ARCH changes and exits (no root needed).
#
# IF TIER 3 TURNS OUT TO BE A MISTAKE, rebuild with --tiers "1 2".  That keeps
# the switch firmware and changes nothing else.
#
# Only tier 1 removes packages.  Tiers 2 and 3 delete firmware files and add
# dpkg path-exclude rules for them, the way Ubuntu's own minimized images drop
# documentation: purging the firmware packages instead would also remove the
# linux-firmware metapackage, and apt would then want to download
# linux-firmware-minimal.  The rules stay in the image, so reinstalling or
# upgrading those packages later keeps the same files out.
#
# Needs: Linux, root, xorriso, squashfs-tools 4.6 or later, and HTTP access
# to archive.ubuntu.com.

set -euo pipefail

TIERS="1 2 3"
LAYER=ubuntu-server-minimal
# The updates: Ubuntu's archive, the release's -updates and -security pockets.
ARCHIVE=http://archive.ubuntu.com/ubuntu/
ARCHIVE_COMPONENTS="main restricted universe multiverse"

# --- TIER 1: packages -------------------------------------------------------
# dpkg-query patterns; whatever is installed and matches gets purged.
TIER1_PURGE=(
    bpfcc-tools python3-bpfcc libbpfcc bpftrace bpftool crash   # tracing/debug
    linux-perf 'linux-tools-*'                                  # perf
    'libllvm[0-9]*' 'libclang-cpp[0-9]*' 'libclang1-[0-9]*'     # only for the above
    snapd                                                       # BackOtter uses no snaps
    'linux-headers-*'                                           # nothing on the stick compiles modules
    xauth                                                       # X11 forwarding; the stick has no display server
)
# Metapackages that depend on the purged packages and so go with them.  Any
# other package apt wants to remove stops the build.
TIER1_COLLATERAL=(linux-generic ubuntu-server-minimal)
# Left orphaned by the purge, but useful on a rescue stick: kept.
TIER1_KEEP=(
    openssh-client          # backups and restores over SSH
    hwdata pnp.ids usb.ids  # hardware names for lspci/lsusb and BackOtter's hardware report
)
# Commands that must survive slimming, if the stock layer had them.
REQUIRED_COMMANDS=(python3 lvm mdadm cryptsetup sgdisk sfdisk wipefs blkid lsblk
    mkfs.ext4 mkfs.xfs mkfs.btrfs mkfs.vfat grub-install ssh)

# --- TIER 2: ARM firmware ---------------------------------------------------
# Patterns under /usr/lib/firmware, matched as dpkg does ('*' also matches '/').
TIER2_EXCLUDE=(
    'qcom/*' 'a300_p*.fw.zst'            # Snapdragon SoCs and Adreno GPUs
    'nvidia/tegra*' 'nvidia/gk20a/*' 'nvidia/gm20b/*' 'nvidia/gp10b/*'  # NVIDIA Tegra
    'dpaa2/*'                            # NXP Layerscape networking
    'mediatek/mt81*' 'mediatek/sof/*' 'mediatek/sof-tplg/*'  # MediaTek Chromebook SoCs
    'vpu_[dp].bin.zst'                   # old names for mediatek/mt8173's video firmware
    'mediatek/mt7622*' 'mediatek/mt798*'  # MediaTek router SoCs (built-in Wi-Fi)
    'amlogic/*' 'meson/*' 'rockchip/*' 'imx/*' 'amphion/*' 'cnm/*'   # ARM SoC video and boot blobs
    'arm/*' 'powervr/*'                  # Mali and PowerVR GPUs
    's5p-mfc*' 'rcar_gen4_pcie*' 'r8a779x_usb3_*'  # Samsung Exynos, Renesas R-Car
)
# Exceptions inside qcom/: PCIe devices that do turn up in x86 machines.
TIER2_INCLUDE=(
    'qcom/sdx35/*' 'qcom/sdx61/*'        # 4G/5G modem cards (ThinkPads and others)
    'qcom/aic100/*' 'qcom/qdu100/*'      # Cloud AI 100 and X100 RAN accelerator cards
)
# arm64's tier 2: x86 SoCs' parts, none of whose drivers Ubuntu's arm64 kernel
# builds and none of whose files its modules ask for (docs/design/arm64.md,
# A4).  PCIe and USB parts stay (iwlwifi, ibt, ice, qat, i915/ for xe, amdgpu).
TIER2_ARM64_EXCLUDE=(
    'intel/sof*' 'intel/avs/*' 'intel/catpt/*'  # Intel SoCs' audio DSPs
    'intel/dsp_fw_*' 'intel/fw_sst_*' 'intel/IntcSST2.bin*'  # older ones (Skylake, Atom)
    'intel/ish/*' 'LENOVO/ish/*' 'HP/ish/*' 'dell/ish/*'  # Intel's sensor hub
    'intel/ipu/*' 'intel/ipu3-fw.bin*' 'intel/irci_*'     # Intel SoCs' cameras (IPU)
    'intel/vpu/*' 'amdnpu/*'                 # Intel's and AMD's NPUs
)

# --- TIER 3: firmware for hardware no PC contains -----------------------------
# Remove this tier (--tiers "1 2") if it turns out to be a mistake.
TIER3_EXCLUDE=(
    'mellanox/mlxsw_spectrum*' 'mellanox/lc_ini_bundle_*'  # Mellanox Spectrum switch ASICs
    'mrvl/prestera/*'                                       # Marvell Prestera switch ASICs
)

# --- Plymouth -----------------------------------------------------------------
# The boot splash's engine (docs/design/plymouth.md), installed after the
# updates with no Recommends.  two-step is in plymouth-theme-spinner, whose
# Depends bring the pango label plugin (plymouth-label), Ubuntu's fonts, cairo
# and pango.  No alternatives step: default.plymouth stays the package's
# (bgrt), plymouth's initramfs hook copies spinner, two-step and label-pango
# as they are, and the kernel line's plymouth.splash=bko picks BackOtter's
# theme, which comes from the layer.
PLYMOUTH_PACKAGES=(plymouth plymouth-theme-spinner)
# What the casper initrd must hold for two-step to draw; without them plymouth
# falls back to bgrt or text without a word (make-img.sh checks them again).
PLYMOUTH_INITRD_FILES=(two-step.so label-pango.so plymouthd)
# The casper initrd's zstd level.  mkinitramfs's default is 1; plymouth's
# libraries and fonts make the initrd 7.4 MiB bigger at 1 (plymouth.md, "PL1
# results"), 0.92 MiB at 19 (PL3's slim-20261220 against a same-day build
# without plymouth), for about 15 s of build time.
INITRD_COMPRESSLEVEL=19

# --- Compression -------------------------------------------------------------
# The highest ratio the kernel can read.  The kernel's squashfs mounts xz,
# zstd, lz4, lzo and gzip (not lzma), and its xz decoder has the x86 BCJ filter
# built in.  mksquashfs has no xz level option: it uses liblzma's default
# preset, and presets 6-9 differ only in dictionary size, which squashfs caps
# at the block size.  So 1 MiB blocks (the maximum) with a 1 MiB dictionary is
# exactly what "xz -9" would produce here.  -Xbcj x86 makes mksquashfs try the
# x86 filter on each block and keep whichever result is smaller.
MKSQUASHFS_OPTS=(-comp xz -Xbcj x86 -b 1M -Xdict-size 1M -noappend -no-progress)
# arm64's: plain xz.  The kernel's xz decoder has an ARM64 filter too, but
# Debian 13's mksquashfs 4.6.1 (Bigfoot's) has no -Xbcj arm64 (arm64.md, A0).
MKSQUASHFS_OPTS_ARM64=(-comp xz -b 1M -Xdict-size 1M -noappend -no-progress)

die() { echo "slim-base-layer: $*" >&2; exit 1; }

# arch_settings ARCH: tier 2's lists and mksquashfs's options for ARCH.
arch_settings() {
    case $1 in
        amd64) ;;
        arm64) TIER2_EXCLUDE=("${TIER2_ARM64_EXCLUDE[@]}")
               TIER2_INCLUDE=()
               MKSQUASHFS_OPTS=("${MKSQUASHFS_OPTS_ARM64[@]}") ;;
        *) die "the base is $1's: amd64 or arm64 only" ;;
    esac
}

while [[ $# -gt 0 ]]; do
    case $1 in
        --tiers) TIERS=$2; shift 2 ;;
        --settings)
            arch_settings "${2:-}"
            declare -p TIER2_EXCLUDE TIER2_INCLUDE MKSQUASHFS_OPTS
            exit 0 ;;
        -h|--help) sed -n '2,/^$/p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) die "unknown option $1" ;;
        *) break ;;
    esac
done
[[ $# -eq 2 ]] || die "usage: $0 [--tiers \"1 2 3\"] SOURCE_ISO OUT_DIR"
SOURCE_ISO=$(realpath "$1")
OUT=$2
for t in $TIERS; do [[ $t == [123] ]] || die "unknown tier '$t'"; done
has_tier() { [[ " $TIERS " == *" $1 "* ]]; }

[[ $EUID -eq 0 ]] || die "must run as root"
[[ -f $SOURCE_ISO ]] || die "no such ISO: $SOURCE_ISO"
for c in xorriso unsquashfs mksquashfs findmnt mountpoint; do
    command -v "$c" >/dev/null || die "missing $c"
done
# mounts_under DIR: the mount points at or under DIR, one a line (findmnt's
# TARGETs, their \xHH escapes undone).  Status 1 when findmnt fails.
mounts_under() {
    local all t
    all=$(findmnt -rn -o TARGET) || return 1
    while IFS= read -r t; do
        t=$(printf '%b' "$t")
        if [[ $t == "$1" || $t == "$1"/* ]]; then printf '%s\n' "$t"; fi
    done <<<"$all"
}
# remove_old_out: OUT_DIR is wiped on every run, so only reuse one this
# script created.  A run that died can leave its chroots' mounts in it (the
# host's /proc and /sys among them; cleanup says so): with one mounted it is
# refused, and the rm never leaves OUT_DIR's file system either way.
remove_old_out() {
    local left
    [[ -e $OUT ]] || return 0
    [[ -e $OUT/.slim-base-layer ]] || die "$OUT exists and was not made by this script"
    left=$(mounts_under "$(realpath "$OUT")") || die "can't list the mounts (findmnt failed)"
    [[ -z $left ]] ||
        die "$OUT still has mounts from an earlier run; unmount them first, innermost first:"$'\n'"$left"
    rm -rf --one-file-system "$OUT"
}
remove_old_out
mkdir -p "$OUT"
touch "$OUT/.slim-base-layer"
OUT=$(realpath "$OUT")
ROOT=$OUT/rootfs
FW=$ROOT/usr/lib/firmware
REPORT=$OUT/report.txt
: >"$REPORT"
log() { echo "$*" | tee -a "$REPORT"; }

log "Source ISO: $SOURCE_ISO"
log "Tiers:      $TIERS"

# --- Unpack -------------------------------------------------------------------
xorriso -osirrox on -indev "$SOURCE_ISO" \
    -extract "/casper/$LAYER.squashfs" "$OUT/stock.squashfs" \
    -extract /.disk/casper-uuid-generic "$OUT/casper-uuid" 2>"$OUT/xorriso.log" ||
    die "xorriso failed; see $OUT/xorriso.log"
casper_uuid=$(cat "$OUT/casper-uuid")
rm "$OUT/casper-uuid"
[[ $casper_uuid =~ ^[0-9a-f-]{36}$ ]] || die "the ISO's .disk/casper-uuid-generic isn't a UUID"
unsquashfs -q -n -d "$ROOT" "$OUT/stock.squashfs"
stock_squashfs=$(stat -c %s "$OUT/stock.squashfs")
rm "$OUT/stock.squashfs"
stock_size=$(du -sx --block-size=1 "$ROOT" | cut -f1)

in_root() { chroot "$ROOT" "$@"; }
ARCH=$(in_root dpkg --print-architecture 2>/dev/null) ||
    die "can't run the base's dpkg: is $SOURCE_ISO for this host's architecture?"
arch_settings "$ARCH"
[[ $ARCH == amd64 ]] || log "Arch:       $ARCH"
present_commands() {
    local c
    for c in "${REQUIRED_COMMANDS[@]}"; do
        if in_root sh -c "command -v $c" >/dev/null 2>&1; then echo "$c"; fi
    done
}
installed_only() {
    in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' "$@" 2>/dev/null |
        awk '$1 == "installed" { print $2 }' || true
}
commands_before=$(present_commands)

# --- Chroot setup ---------------------------------------------------------------
mounts=()
# cleanup (on any exit before the squashfs, and before it): unmount what is
# still mounted, innermost first, each recursively and with a few tries (a
# chroot's mount can stay busy for a moment after its last process), then
# lazily as the last resort; then say what is still mounted in OUT_DIR, if
# anything, so that it is no surprise when the next run refuses it.
# Status 1 then.
cleanup() {
    local k m n idx=("${!mounts[@]}") left
    for ((k = ${#idx[@]} - 1; k >= 0; k--)); do
        m=${mounts[idx[k]]}
        n=0
        while mountpoint -q -- "$m" && ((n++ < 5)); do
            umount -R -- "$m" 2>/dev/null || sleep 1
        done
        if mountpoint -q -- "$m"; then
            echo "slim-base-layer: $m is still busy: unmounting it lazily" >&2
            umount -R -l -- "$m" || true
        fi
    done
    mounts=()
    rm -f "$ROOT/usr/sbin/policy-rc.d"
    if ! left=$(mounts_under "$OUT"); then
        echo "slim-base-layer: can't list the mounts left in $OUT (findmnt failed): check by hand" >&2
        return 1
    fi
    if [[ -n $left ]]; then
        echo "slim-base-layer: still mounted in $OUT (unmount them by hand before the next run with it):" >&2
        sed 's/^/  /' <<<"$left" >&2
        return 1
    fi
}
trap cleanup EXIT
# api_mounts DIR: the host's /proc, and /sys read-only, in DIR; a /dev of
# its own (a tmpfs with the basic nodes, copied, and a devpts instance of its
# own), never the host's: upgrading systemd and udev in the chroot re-creates
# their static nodes (/dev/kvm and others) with the chroot's group IDs, which
# on the host are other groups; and a tmpfs on its /run holding the host's
# resolver configuration, for apt's downloads (the base's /etc/resolv.conf
# points into /run, at systemd-resolved's stub).  The binds are private: a
# bind of the host's (shared) /sys would join its peer group, and what a
# package script mounts on the chroot's (efivarfs, say) would turn up in the
# other chroot's and keep it busy.  Each is unmounted recursively.
api_mounts() {
    local n
    mount --bind /proc "$1/proc"
    mount --make-rprivate "$1/proc"
    mounts+=("$1/proc")
    mount --bind /sys "$1/sys"
    mount --make-rprivate "$1/sys"
    mount -o remount,bind,ro "$1/sys"
    mounts+=("$1/sys")
    mount -t tmpfs -o mode=755 tmpfs "$1/dev"
    mounts+=("$1/dev")
    for n in null zero full random urandom tty; do cp -a "/dev/$n" "$1/dev/"; done
    mkdir "$1/dev/pts" "$1/dev/shm"
    mount -t devpts -o newinstance,ptmxmode=0666,mode=620 devpts "$1/dev/pts"
    mounts+=("$1/dev/pts")
    ln -s pts/ptmx "$1/dev/ptmx"
    ln -s /proc/self/fd "$1/dev/fd"
    ln -s /proc/self/fd/0 "$1/dev/stdin"
    ln -s /proc/self/fd/1 "$1/dev/stdout"
    ln -s /proc/self/fd/2 "$1/dev/stderr"
    mount -t tmpfs tmpfs "$1/run"
    mounts+=("$1/run")
    mkdir -p "$1/run/systemd/resolve"
    cp -L /etc/resolv.conf "$1/run/systemd/resolve/stub-resolv.conf"
}
api_mounts "$ROOT"
# Keep maintainer scripts from starting or stopping services.
printf '#!/bin/sh\nexit 101\n' >"$ROOT/usr/sbin/policy-rc.d"
chmod 755 "$ROOT/usr/sbin/policy-rc.d"
export DEBIAN_FRONTEND=noninteractive
# needrestart's apt hook would inspect the build host's processes through /proc.
export NEEDRESTART_SUSPEND=1

# --- Updates -------------------------------------------------------------------------
# Ubuntu's archive, release, -updates and -security, through a sources
# directory of its own (removed before the squashfs is made); the base's own
# sources (the ISO's pool) play no part.
suite=$(sed -n 's/^Suites: *//p' "$ROOT/etc/apt/sources.list.d/cdrom.sources")
[[ $suite =~ ^[a-z]+$ ]] || die "can't tell the release from cdrom.sources (Suites: $suite)"
apt_dir=/tmp/backotter-apt
mkdir -p "$ROOT$apt_dir"/{sources,lists/partial}
cat >"$ROOT$apt_dir/sources/ubuntu.sources" <<EOF
Types: deb
URIs: $ARCHIVE
Suites: $suite $suite-updates $suite-security
Components: $ARCHIVE_COMPONENTS
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
apt_opts=(-o "Dir::Etc::SourceList=/dev/null" -o "Dir::Etc::SourceParts=$apt_dir/sources"
          -o "Dir::State::Lists=$apt_dir/lists" -o "Dpkg::Options::=--force-confold")
kernels=("$ROOT"/lib/modules/*/)
[[ ${#kernels[@]} -eq 1 && -d ${kernels[0]} ]] || die "the stock base hasn't exactly one kernel"
old_kver=$(basename "${kernels[0]}")
in_root apt-get "${apt_opts[@]}" -q --error-on=any update >"$OUT/upgrade.log" 2>&1 ||
    { tail -n 20 "$OUT/upgrade.log" >&2; die "apt-get update failed"; }
before=$(in_root dpkg-query -W -f '${Package}\t${Version}\n' | LC_ALL=C sort)
in_root apt-get "${apt_opts[@]}" -y -q full-upgrade >>"$OUT/upgrade.log" 2>&1 ||
    { tail -n 20 "$OUT/upgrade.log" >&2; die "apt-get full-upgrade failed; see $OUT/upgrade.log"; }
mapfile -t kernels < <(cd "$ROOT/lib/modules" && ls | grep -vxF "$old_kver" || true)
[[ ${#kernels[@]} -le 1 ]] || die "the upgrade installed more than one kernel: ${kernels[*]}"
kver=${kernels[0]:-$old_kver}
if [[ $kver != "$old_kver" ]]; then
    # The old kernel's packages (image, modules, headers): the base keeps one.
    mapfile -t old < <(installed_only "*$old_kver*")
    [[ ${#old[@]} -gt 0 ]] || die "no packages for the old kernel $old_kver"
    in_root apt-get -y -q purge "${old[@]}" >>"$OUT/upgrade.log" 2>&1 ||
        { tail -n 20 "$OUT/upgrade.log" >&2; die "purging kernel $old_kver failed"; }
    rm -rf "$ROOT/lib/modules/$old_kver" "$ROOT/usr/lib/modules/$old_kver"
fi
[[ -f $ROOT/boot/vmlinuz-$kver ]] || die "no /boot/vmlinuz-$kver"
updated=$(LC_ALL=C join -t $'\t' <(echo "$before") <(in_root dpkg-query -W -f '${Package}\t${Version}\n' | LC_ALL=C sort) |
    awk -F '\t' '$2 != $3' | wc -l)
log ""
log "== Updates, from $ARCHIVE $suite-updates and $suite-security"
log "Packages updated: $updated"
log "Kernel: $old_kver -> $kver"

# --- Plymouth ------------------------------------------------------------------------
# Installing it fires the initramfs trigger, and dracut rebuilds the base's own
# /boot/initrd.img with plymouth in it (34 to 42 MB).  Nothing in the image
# boots or reads that file (the image boots casper's initrd, below), so the
# one from before the install goes back, and the trigger's rebuild never
# reaches the squashfs.
log ""
log "== Plymouth"
boot_initrd=$ROOT/boot/initrd.img-$kver
[[ -f $boot_initrd && ! -L $boot_initrd ]] || die "no /boot/initrd.img-$kver"
boot_names=$(ls -A "$ROOT/boot")
boot_initrd_sum=$(sha256sum <"$boot_initrd")
cp -a "$boot_initrd" "$OUT/boot-initrd.saved"
pkgs_before=$(installed_only | LC_ALL=C sort)
in_root apt-get "${apt_opts[@]}" -y -q --no-install-recommends install "${PLYMOUTH_PACKAGES[@]}" \
    >"$OUT/plymouth.log" 2>&1 ||
    { tail -n 20 "$OUT/plymouth.log" >&2; die "installing ${PLYMOUTH_PACKAGES[*]} failed; see $OUT/plymouth.log"; }
mapfile -t plymouth_added < <(LC_ALL=C comm -13 <(echo "$pkgs_before") <(installed_only | LC_ALL=C sort))
[[ ${#plymouth_added[@]} -gt 0 ]] || die "installing ${PLYMOUTH_PACKAGES[*]} added no package: was plymouth in the stock base?"
# Nothing of casper's or initramfs-tools' may come in with plymouth: they
# belong only in the initrd's overlay (the final check sees only exact names).
for p in "${plymouth_added[@]}"; do
    [[ $p != casper* && $p != initramfs-tools* ]] ||
        die "installing ${PLYMOUTH_PACKAGES[*]} pulled $p into the base"
done
# A copy stays until tier 1's purge is done, which can fire the trigger again.
cp -a "$OUT/boot-initrd.saved" "$boot_initrd"
[[ $(sha256sum <"$boot_initrd") == "$boot_initrd_sum" ]] || die "putting the old /boot/initrd.img-$kver back failed"
[[ $(ls -A "$ROOT/boot") == "$boot_names" ]] ||
    die "installing plymouth changed /boot's names:"$'\n'"$(diff <(echo "$boot_names") <(ls -A "$ROOT/boot"))"
log "plymouth $(in_root dpkg-query -W -f '${Version}' plymouth); /boot/initrd.img-$kver kept as it was"
added=$(in_root dpkg-query -W -f '${Installed-Size}\t${Package}\n' "${plymouth_added[@]}" | sort -rn)
log "Added packages (KB, name):"
sed 's/^/  /' <<<"$added" | tee -a "$REPORT"
log "Total: ${#plymouth_added[@]} packages, $(awk '{ s += $1 } END { printf "%.1f MB", s / 1024 }' <<<"$added")"

# --- TIER 1 ------------------------------------------------------------------------
if has_tier 1; then
    log ""
    log "== Tier 1: packages"
    mapfile -t purge < <(installed_only "${TIER1_PURGE[@]}")
    [[ ${#purge[@]} -gt 0 ]] || die "tier 1: none of the packages are installed"

    # Everything the collateral metapackages pulled in stays, except what is
    # being purged; marking those manual keeps autoremove from taking them.
    mapfile -t meta_deps < <(in_root apt-cache depends --installed --no-suggests \
        --no-conflicts --no-breaks --no-replaces --no-enhances "${TIER1_COLLATERAL[@]}" \
        2>/dev/null | awk '/(Depends|Recommends):/ { gsub(/[<>]/, "", $2); print $2 }' | sort -u)
    keep=()
    for d in "${TIER1_KEEP[@]}" "${meta_deps[@]}"; do
        [[ " ${purge[*]} " == *" $d "* ]] || keep+=("$d")
    done
    # apt-mark rejects the whole list if one name isn't an installed package.
    mapfile -t keep < <(installed_only "${keep[@]}")
    in_root apt-mark manual "${keep[@]}" >/dev/null

    # Check the plan before acting on it.
    plan=$(in_root apt-get -s purge "${purge[@]}")
    if grep -q '^Inst' <<<"$plan"; then
        die "tier 1: apt wants to install packages:"$'\n'"$(grep '^Inst' <<<"$plan")"
    fi
    allowed=" ${purge[*]} ${TIER1_COLLATERAL[*]} "
    while read -r _ pkg _; do
        [[ $allowed == *" $pkg "* ]] || die "tier 1: apt would also remove $pkg"
    done < <(grep -E '^(Purg|Remv)' <<<"$plan")

    sizes() { in_root dpkg-query -W -f '${Installed-Size}\t${Package}\n' "$@" 2>/dev/null || true; }
    removed=$(sizes "${purge[@]}" "${TIER1_COLLATERAL[@]}")
    in_root apt-get -y -q purge "${purge[@]}" >/dev/null

    # Whatever that orphaned (TIER1_KEEP is already marked manual).
    mapfile -t orphans < <(in_root apt-get -s autoremove | awk '/^Remv/ { print $2 }')
    if [[ ${#orphans[@]} -gt 0 ]]; then
        removed+=$'\n'$(sizes "${orphans[@]}")
        in_root apt-get -y -q --purge autoremove >/dev/null
    fi
    in_root apt-get clean

    log "Removed packages (KB, name):"
    sort -rn <<<"$removed" | sed 's/^/  /' | tee -a "$REPORT"
    log "Total: $(awk '{ s += $1 } END { printf "%.1f MB", s / 1024 }' <<<"$removed")"
fi
# On arm64's base (26.04.1) the purge fires dracut's trigger too, and plymouth
# is in by then, so that rebuild has it: the file from before the plymouth
# install goes back once more.  No later step runs dpkg in the base.
if [[ $(sha256sum <"$boot_initrd") != "$boot_initrd_sum" ]]; then
    cp -a "$OUT/boot-initrd.saved" "$boot_initrd"
    [[ $(sha256sum <"$boot_initrd") == "$boot_initrd_sum" ]] ||
        die "putting the old /boot/initrd.img-$kver back after tier 1 failed"
    [[ $(ls -A "$ROOT/boot") == "$boot_names" ]] ||
        die "tier 1 changed /boot's names:"$'\n'"$(diff <(echo "$boot_names") <(ls -A "$ROOT/boot"))"
    log "Tier 1's purge rebuilt /boot/initrd.img-$kver; the one from before plymouth went back"
fi
rm -f "$OUT/boot-initrd.saved"

# --- TIERS 2 and 3 -----------------------------------------------------------------
# '*' must match '/' too, as in dpkg's path-exclude; bash's [[ == ]] does that.
matches_any() {
    local path=$1 pat
    shift
    for pat; do
        # shellcheck disable=SC2053  # unquoted: $pat is a pattern
        [[ $path == $pat ]] && return 0
    done
    return 1
}

# remove_firmware TIER EXCLUDE_ARRAY_NAME INCLUDE_ARRAY_NAME
remove_firmware() {
    local tier=$1
    local -n exclude=$2 include=$3
    local f rel bytes=0 count=0 pat
    while IFS= read -r -d '' f; do
        rel=${f#"$FW"/}
        if matches_any "$rel" "${exclude[@]}" && ! matches_any "$rel" "${include[@]}"; then
            bytes=$((bytes + $(stat -c %s "$f")))
            count=$((count + 1))
            rm "$f"
        fi
    done < <(find "$FW" \( -type f -o -type l \) -print0)
    {
        echo ""
        echo "# Tier $tier"
        for pat in "${exclude[@]}"; do echo "path-exclude=/usr/lib/firmware/$pat"; done
        for pat in "${include[@]}"; do echo "path-include=/usr/lib/firmware/$pat"; done
    } >>"$DPKG_CFG"
    log ""
    log "== Tier $tier: firmware"
    log "Removed $count files, $(awk -v b="$bytes" 'BEGIN { printf "%.1f MB", b / 1048576 }')"
}

DPKG_CFG=$ROOT/etc/dpkg/dpkg.cfg.d/50-backotter-firmware
if has_tier 2 || has_tier 3; then
    cat >"$DPKG_CFG" <<'EOF'
# Written by BackOtter's slim-base-layer.sh.  Keeps firmware the rescue stick
# cannot use out of this system, including on reinstalls and upgrades.
# path-include lines must follow the path-exclude lines they make exceptions to.
EOF
    # Stock linux-firmware already has some dangling symlinks and empty
    # directories; only the ones slimming creates count.
    broken_before=$(find "$FW" -xtype l | sort)
    empty_before=$(find "$FW" -mindepth 1 -type d -empty | sort)
    no_includes=()
    if has_tier 2; then remove_firmware 2 TIER2_EXCLUDE TIER2_INCLUDE; fi
    if has_tier 3; then remove_firmware 3 TIER3_EXCLUDE no_includes; fi
    # A kept file must not be a symlink into something removed.
    broken=$(comm -13 <(echo "$broken_before") <(find "$FW" -xtype l | sort))
    [[ -z $broken ]] || die "firmware symlinks left dangling:"$'\n'"$broken"
    # Repeat until nothing changes: removing a directory can empty its parent.
    while :; do
        removed_dir=no
        while IFS= read -r -d '' d; do
            grep -qxF "$d" <<<"$empty_before" && continue
            rmdir "$d"
            removed_dir=yes
        done < <(find "$FW" -mindepth 1 -type d -empty -print0)
        [[ $removed_dir == yes ]] || break
    done
fi

# --- vmlinuz and casper's initrd -----------------------------------------------------
# The initrd as Ubuntu's live builds make it (livecd-rootfs: casper installed,
# casper's settings in initramfs-tools' conf.d), in a throwaway overlay on the
# base, so that casper and initramfs-tools never reach it.  It carries the
# ISO's casper UUID, which casper matches against the medium's
# .disk/casper-uuid-generic, instead of a new one (CASPER_GENERATE_UUID).
ird=$OUT/initrd-build
ird_root=$ird/root
mkdir -p "$ird/upper" "$ird/work" "$ird_root"
mount -t overlay overlay -o "lowerdir=$ROOT,upperdir=$ird/upper,workdir=$ird/work" "$ird_root"
mounts+=("$ird_root")
api_mounts "$ird_root"
in_ird() { chroot "$ird_root" "$@"; }
in_ird apt-get "${apt_opts[@]}" -y -q --no-install-recommends install casper initramfs-tools \
    >"$OUT/initrd.log" 2>&1 || { tail -n 20 "$OUT/initrd.log" >&2; die "installing casper failed"; }
conf=$ird_root/etc/initramfs-tools
printf 'if [ -z "$BOOT" ]; then\n    export BOOT=casper\nfi\n' >"$conf/conf.d/default-boot-to-casper.conf"
echo "LAYERFS_PATH=$LAYER.backotter.squashfs" >"$conf/conf.d/default-layer.conf"
cat >"$conf/hooks/backotter-casper-uuid" <<EOF
#!/bin/sh
[ "\$1" = prereqs ] && exit 0
echo $casper_uuid >"\$DESTDIR/conf/uuid.conf"
EOF
chmod 755 "$conf/hooks/backotter-casper-uuid"
# zstd (Ubuntu's default) at INITRD_COMPRESSLEVEL; conf.d is read after initramfs.conf.
grep -q COMPRESSLEVEL "$ird_root/usr/sbin/mkinitramfs" ||
    die "this initramfs-tools' mkinitramfs has no COMPRESSLEVEL"
printf 'COMPRESS=zstd\nCOMPRESSLEVEL=%s\n' "$INITRD_COMPRESSLEVEL" >"$conf/conf.d/backotter-compress.conf"
in_ird mkinitramfs -o /tmp/initrd "$kver" >>"$OUT/initrd.log" 2>&1 ||
    { tail -n 20 "$OUT/initrd.log" >&2; die "mkinitramfs failed"; }
# plymouth's hook must have put two-step and its label plugin in.
ird_files=$(in_ird lsinitramfs /tmp/initrd) || die "lsinitramfs failed"
for f in "${PLYMOUTH_INITRD_FILES[@]}"; do
    grep -qE "(^|/)${f//./\\.}\$" <<<"$ird_files" || die "the casper initrd has no $f: plymouth's hook didn't run as expected"
done
echo "initrd: zstd -$INITRD_COMPRESSLEVEL; has ${PLYMOUTH_INITRD_FILES[*]}" >>"$OUT/initrd.log"
cp "$ird_root/tmp/initrd" "$OUT/initrd"
cp "$ROOT/boot/vmlinuz-$kver" "$OUT/vmlinuz"
chmod 644 "$OUT/initrd" "$OUT/vmlinuz"
for ((i = ${#mounts[@]} - 1; i >= 0; i--)); do
    [[ ${mounts[i]} == "$ird_root"* ]] || continue
    umount -R "${mounts[i]}"
    unset 'mounts[i]'
done
mounts=("${mounts[@]}")
rm -rf --one-file-system "$ird"
rm -rf "$ROOT$apt_dir"
in_root apt-get clean
log ""
log "== Boot files: vmlinuz-$kver ($(du -k "$OUT/vmlinuz" | cut -f1) KB), casper initrd ($(du -k "$OUT/initrd" | cut -f1) KB)"

# --- Checks --------------------------------------------------------------------------
in_root dpkg --audit | grep . && die "dpkg --audit reports problems"
in_root apt-get check -q >/dev/null || die "apt-get check failed"
commands_after=$(present_commands)
lost=$(comm -23 <(sort <<<"$commands_before") <(sort <<<"$commands_after"))
[[ -z $lost ]] || die "slimming removed required commands: $lost"
# casper and initramfs-tools stay in the throwaway overlay, plymouth or not
# (the stock base has initramfs-tools-core and -bin, beside dracut).
leaked=$(installed_only casper initramfs-tools)
[[ -z $leaked ]] || die "the base has ${leaked//$'\n'/ }: they belong only in the initrd's overlay"
for p in "${PLYMOUTH_PACKAGES[@]}"; do
    [[ -n $(installed_only "$p") ]] || die "$p is not installed in the base"
done
[[ $(sha256sum <"$boot_initrd") == "$boot_initrd_sum" ]] ||
    die "something after the plymouth install rebuilt /boot/initrd.img-$kver"

# (Nothing may be left mounted in the root that mksquashfs packs.)
trap - EXIT
cleanup || die "mounts are left in $OUT"

# --- Rebuild the layer ---------------------------------------------------------------
in_root dpkg-query -W -f '${binary:Package}\t${Version}\n' >"$OUT/$LAYER.manifest"
slim_size=$(du -sx --block-size=1 "$ROOT" | cut -f1)
echo "$slim_size" >"$OUT/$LAYER.size"
mksquashfs "$ROOT" "$OUT/$LAYER.squashfs" "${MKSQUASHFS_OPTS[@]}" >/dev/null
slim_squashfs=$(stat -c %s "$OUT/$LAYER.squashfs")

mb() { awk -v b="$1" 'BEGIN { printf "%7.1f MB", b / 1048576 }'; }
log ""
log "== Result"
log "                 stock        slimmed"
log "Unpacked:   $(mb "$stock_size")   $(mb "$slim_size")"
log "Squashfs:   $(mb "$stock_squashfs")   $(mb "$slim_squashfs")"
log "Packages:   $(wc -l <"$OUT/$LAYER.manifest") remain"
log "Compression: mksquashfs ${MKSQUASHFS_OPTS[*]}"
