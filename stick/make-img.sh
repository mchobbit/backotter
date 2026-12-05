#!/usr/bin/env bash
# Make BackOtter's rescue image from the stock Ubuntu Server live ISO.
#
# Usage: ./make-img.sh [--test] SOURCE_ISO SLIM_DIR LAYER_DIR [OUT_IMG]
#
# OUT_IMG defaults to backotter-live-linux-VERSION-ARCH.img in the current
# directory, or in OUT_IMG if that's a directory.  BackOtter has no releases
# yet, so VERSION is dev.DATE.COMMIT: the UTC build date and the commit stick/
# is at, plus .dirty if stick/ has uncommitted changes.  ARCH is SOURCE_ISO's.
#
# SLIM_DIR is slim-base-layer.sh's output and LAYER_DIR build-backotter-layer.sh's,
# both built from SOURCE_ISO.  The result is meant to be written raw to a USB
# stick, hence .img, but inside it is still a hybrid ISO9660 image like the
# stock one, so it also boots as a CD (a BMC's virtual media, say).  Compared
# with the stock ISO, the result:
#   - replaces casper/ubuntu-server-minimal.squashfs with the slimmed (and
#     updated) base, and casper/vmlinuz and casper/initrd with its kernel and
#     the casper initrd slim-base-layer.sh made for it
#   - appends a small archive to that initrd, so that it looks at no disk but
#     the live medium (docs/design/ro-boot.md): casper probe-mounts only ISO
#     9660, sets up no swap, and udev's md, LVM and bcache rules are masked
#   - adds casper/ubuntu-server-minimal.backotter.squashfs on top of it
#   - drops the stock ubuntu-server and installer layers (their copies of
#     /var/lib/dpkg/status don't match the slimmed base, and Subiquity needs
#     snapd), pool/ and dists/ (packages for offline installs),
#     install-sources.yaml (the installer's list of layers), and the stock
#     base's manifest.full (slim-base-layer.sh writes a new .manifest)
#   - gets a GRUB menu with BackOtter entries only: normal, safe graphics,
#     and serial console (console=ttyS0, for IPMI serial-over-LAN and tests;
#     ttyAMA0 on arm64, whose image also keeps the stock menu's $cmdline)
#   - adds /.disk/backotter.json, the image marker, and a third partition:
#     256 MiB of FAT16 labelled BACKOTTER, the stick's writable config
#     partition (see docs/design/stick-config.md), holding copies of the
#     layer's bko-holt and rustic-bko in backotter/bin/, and bko-realworld-1a's
#     logs once that has run
# The boot setup (BIOS and UEFI El Torito images, hybrid MBR/GPT, the appended
# EFI partition) is replayed from SOURCE_ISO unchanged, so the signed shim and
# GRUB still boot with Secure Boot on.
#
# --test makes the serial-console entry the default with a 3-second timeout,
# for boot-test.py.
#
# Needs: xorriso 1.5 or later, dosfstools, mtools, squashfs-tools 4.6 or
# later, python3 3.11 or later, cpio, and initramfs-tools' unmkinitramfs and
# lsinitramfs.

set -euo pipefail

PLATFORM=linux                  # the backotter-live-PLATFORM-... in the name
BASE=ubuntu-server-minimal
LAYER=$BASE.backotter
TIMEOUT=10
CONFIG_MIB=256                  # marker.py's, every image's: the tools take 30, a real-world run's logs tens more
DEFAULT=0
CONFIG_PART=3
BASIC_DATA_GUID=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7   # GPT "Microsoft basic data"
PATH=$PATH:/usr/sbin:/sbin      # mkfs.vfat, for users whose PATH lacks sbin

die() { echo "make-img: $*" >&2; exit 1; }

if [[ ${1:-} == --test ]]; then
    TIMEOUT=3
    DEFAULT=2   # the serial-console entry
    shift
fi
[[ $# -eq 3 || $# -eq 4 ]] || die "usage: $0 [--test] SOURCE_ISO SLIM_DIR LAYER_DIR [OUT_IMG]"
SOURCE_ISO=$1 SLIM=$2 LAYER_DIR=$3 OUT_IMG=${4:-.}
for f in "$SOURCE_ISO" "$SLIM/$BASE".{squashfs,manifest,size} "$SLIM"/{vmlinuz,initrd} \
    "$LAYER_DIR/$LAYER".{squashfs,manifest,size}; do
    [[ -f $f ]] || die "missing $f"
done
for c in xorriso unsquashfs python3 cpio unmkinitramfs lsinitramfs truncate; do
    command -v "$c" >/dev/null || die "missing $c"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
xorriso -osirrox on -indev "$SOURCE_ISO" \
    -extract /boot/grub/grub.cfg "$work/grub.cfg.stock" \
    -extract /md5sum.txt "$work/md5sum.txt.stock" \
    -extract /.disk/info "$work/disk-info.stock" 2>/dev/null
chmod u+w "$work"/*
arch=$(grep -owE 'amd64|arm64' "$work/disk-info.stock" | head -n 1)
[[ -n $arch ]] || die "can't tell the architecture of $SOURCE_ISO"
# What the architecture changes in the menu (docs/design/arm64.md, A4): the
# serial entry's console, the PC's first UART or arm64's PL011 (SBSA servers,
# QEMU's virt machine); and on arm64 the stock menu's quirks for Snapdragon
# laptops, which it keeps in GRUB's $cmdline.  And the layout: amd64's ISO
# has its ISO 9660 tree again at partition 1's start (partition_offset 16),
# arm64's stock one doesn't, so casper would mount the whole stick on /cdrom,
# and while it is, no partition of it (the config partition) can be mounted.
serial=ttyS0 grub_cmdline="" boot_extra=()
if [[ $arch == arm64 ]]; then
    serial=ttyAMA0 boot_extra=(-boot_image any partition_offset=16)
    [[ -z $(sed -n '/^set cmdline=/,/^fi$/p' "$work/grub.cfg.stock") ]] || grub_cmdline='$cmdline '
fi

# --- The output name ---------------------------------------------------------------
if [[ -d $OUT_IMG ]]; then
    version=dev.$(date -u +%Y%m%d)
    here=$(dirname "$0")
    if commit=$(git -C "$here" rev-parse --short=7 HEAD 2>/dev/null); then
        version+=.$commit
        [[ -z $(git -C "$here" status --porcelain -- . 2>/dev/null) ]] || version+=.dirty
    elif [[ -s $here/.backotter-commit ]]; then
        # A copy on a test host: testvm/sync-hosts.sh says which commit.
        version+=.$(head -n 1 "$here/.backotter-commit")
    fi
    OUT_IMG=$OUT_IMG/backotter-live-$PLATFORM-$version-$arch.img
fi
[[ -e $OUT_IMG ]] && die "$OUT_IMG already exists"

# --- The image marker and the config partition -------------------------------------
ubuntu=$(grep -oE '[0-9]+\.[0-9]+(\.[0-9]+)?' "$work/disk-info.stock" | head -n 1)
kernel=$(awk '$1 ~ /^linux-image-[0-9]/ { sub(/^linux-image-/, "", $1); print $1 }' \
    "$LAYER_DIR/$LAYER.manifest")
zfs=$(awk '$1 == "zfsutils-linux" { sub(/-.*/, "", $2); print $2 }' "$LAYER_DIR/$LAYER.manifest")
[[ -n $ubuntu && -n $kernel && -n $zfs ]] || die "can't tell the Ubuntu, kernel or ZFS version"
# OpenZFS's own list of the features its release supports.
unsquashfs -cat "$LAYER_DIR/$LAYER.squashfs" \
    "usr/share/zfs/compatibility.d/openzfs-${zfs%.*}" >"$work/zfs-features" 2>/dev/null ||
    die "the layer has no ZFS feature list for $zfs"
# The tools for the config partition: the very ones in the layer.
config_bins=()
for b in bko-holt rustic-bko; do
    unsquashfs -cat "$LAYER_DIR/$LAYER.squashfs" "usr/local/bin/$b" >"$work/$b" 2>/dev/null ||
        die "the layer has no $b"
    config_bins+=(--config-bin "$work/$b")
done
# The dump schemas the image's bko-holt load reads, in its own words, for the
# marker's dump_schemas: the layer's $LAYER.holt-api.json, which
# build-backotter-layer.sh wrote by running that bko-holt in the layer's
# chroot.  So nothing of the layer runs here, and an arm64 image can be made
# on an amd64 host (Chopin, as A4 did: Bigfoot has no mtools).  A layer from
# before that file: its bko-holt is run here, which needs a host of its
# architecture.
if [[ -f $LAYER_DIR/$LAYER.holt-api.json ]]; then
    cp "$LAYER_DIR/$LAYER.holt-api.json" "$work/holt-api.json"
else
    chmod 755 "$work/bko-holt"
    "$work/bko-holt" --version --json >"$work/holt-api.json" 2>/dev/null ||
        die "$LAYER_DIR has no $LAYER.holt-api.json and the layer's bko-holt can't run here: rebuild the layer (build-backotter-layer.sh writes that file), or build on a host of its architecture"
fi
case $arch in amd64) holt_arch=x86_64 ;; arm64) holt_arch=aarch64 ;; esac
grep -q "\"arch\":\"$holt_arch\"" "$work/holt-api.json" ||
    die "the layer's holt-api.json isn't an $arch bko-holt's (want platform.arch $holt_arch): a layer of another architecture?"
# The marker, stick.json and config.img; see marker.py.
image_id=$(python3 "$(dirname "$0")/marker.py" --platform "$PLATFORM" --base-os ubuntu \
    --base-release "$ubuntu" --kernel "$kernel" --config-part "$CONFIG_PART" \
    --config-mib "$CONFIG_MIB" "${config_bins[@]}" --holt-api "$work/holt-api.json" \
    --zfs-version "$zfs" --zfs-features "$work/zfs-features" "$work") || die "marker.py failed"

entry() {   # entry TITLE EXTRA_KERNEL_ARGS
    cat <<EOF
menuentry "$1" {
    set gfxpayload=keep
    linux  /casper/vmlinuz ${grub_cmdline}layerfs-path=$LAYER.squashfs hostname=backotter nopersistent $2 ---
    initrd /casper/initrd
}
EOF
}
{
    cat <<EOF
set timeout=$TIMEOUT
set default=$DEFAULT

loadfont unicode

set menu_color_normal=white/black
set menu_color_highlight=black/light-gray

EOF
    if [[ -n $grub_cmdline ]]; then
        sed -n '/^set cmdline=/,/^fi$/p' "$work/grub.cfg.stock"
        echo
    fi
    entry "BackOtter rescue" ""
    entry "BackOtter rescue (safe graphics)" "nomodeset"
    entry "BackOtter rescue (serial console $serial)" "console=tty0 console=$serial,115200n8"
    # The stock menu's firmware entries (UEFI only; arm64's menu, UEFI-only,
    # has no grub_platform test).
    if [[ $arch == arm64 ]]; then
        sed -n "/^menuentry 'Boot from next volume'/,\$p" "$work/grub.cfg.stock"
    else
        sed -n '/^grub_platform/,$p' "$work/grub.cfg.stock"
    fi
} >"$work/grub.cfg"

# --- The initrd: it looks at no disk but the live medium ----------------------------
# A read-only mount still replays an ext3/4 journal, an XFS log or a btrfs log
# tree, and casper probe-mounts the file systems of every disk while looking
# for the medium.  So the slim's initrd gets an archive appended that changes
# three things (docs/design/ro-boot.md): casper mounts only ISO 9660, which
# never writes; 13swap is a no-op; and the layer's empty udev rules mask md
# assembly, LVM autoactivation and bcache registration.  Done here, not in
# slim-base-layer.sh, so that the next image round carries it without a new
# slim.
unmkinitramfs "$SLIM/initrd" "$work/initrd.x" || die "unmkinitramfs failed on $SLIM/initrd"
# one PATTERN: the one file under the unpacked initrd at that path.
one() {
    local found
    mapfile -t found < <(find "$work/initrd.x" -path "$1" -type f)
    [[ ${#found[@]} -eq 1 ]] ||
        die "the slim's initrd has ${#found[@]} files at $1, not one: a new casper or initramfs-tools?"
    echo "${found[0]}"
}
helpers=$(one '*/scripts/casper-helpers')
casper_script=$(one '*/scripts/casper')
swap=$(one '*/scripts/casper-bottom/13swap')
# The stock function, whole and whitespace-exact (casper 26.10.2), from line
# start to line end.  Anything else is a casper this fix wasn't checked
# against, so stop rather than guess.
IFS= read -r -d '' stock_fs <<'EOF' || true
is_supported_fs(){
    [ -z "${1}" ] && return 1
    case ${1} in
        ext2|ext3|ext4|xfs|jfs|reiserfs|vfat|ntfs|iso9660|btrfs|udf)
            return 0
            ;;
    esac
    return 1
}
EOF
stock_fs=$'\n'$stock_fs
IFS= read -r -d '' ours_fs <<'EOF' || true
is_supported_fs(){
    # BackOtter (docs/design/ro-boot.md): the live medium is ISO 9660, which a
    # mount never writes; no other file system on any disk is mounted while
    # looking for it, so no journal or log is replayed.
    [ "${1}" = iso9660 ]
}
EOF
ours_fs=$'\n'$ours_fs
text=$(cat "$helpers"; echo .)   # the dot keeps the file's final newlines
text=${text%.}
rest=${text//"$stock_fs"/}
(( ${#text} - ${#rest} == ${#stock_fs} )) ||
    die "casper-helpers' is_supported_fs isn't the stock function, once: see docs/design/ro-boot.md"
# check_dev must still ask it before its probe mount, or the patch does nothing.
# shellcheck disable=SC2016  # the ${...} are casper's text, not ours
{
    [[ $(grep -cF 'is_supported_fs ${fstype}' "$casper_script") -eq 1 ]] ||
        die 'scripts/casper doesn'\''t call "is_supported_fs ${fstype}" exactly once: see docs/design/ro-boot.md'
    grep -qF 'mount -t ${fstype} -o ro,noatime "${devname}" $mountpoint' "$casper_script" ||
        die 'scripts/casper'\''s check_dev has no "mount -t ${fstype} -o ro,noatime "${devname}" $mountpoint": see docs/design/ro-boot.md'
}
grep -q '^prereqs)$' "$swap" || die "the slim's 13swap has no prereqs) case to copy"

stage=$work/initrd.stage
mkdir -p "$stage/scripts/casper-bottom" "$stage/etc/udev/rules.d"
# Written into a copy, so it keeps the stock file's mode.
cp -p "$helpers" "$stage/scripts/casper-helpers"
printf '%s' "${text/"$stock_fs"/"$ours_fs"}" >"$stage/scripts/casper-helpers"
# The stock header, so the ORDER script's prereqs call is answered the same.
{
    sed -n '1,/^esac$/p' "$swap"
    cat <<'EOF'

# BackOtter (docs/design/ro-boot.md): no swap.  The stock script swapons every
# swap partition on the machine's disks unless the user is ubuntu-server.
exit 0
EOF
} >"$stage/scripts/casper-bottom/13swap"
chmod 755 "$stage/scripts/casper-bottom/13swap"
# The layer's own masks (stick/layer), so there is one copy of them.
for r in 64-md-raid-assembly.rules 69-lvm.rules 69-bcache.rules; do
    install -m 644 "$(dirname "$0")/layer/etc/udev/rules.d/$r" "$stage/etc/udev/rules.d/$r" ||
        die "stick/layer has no etc/udev/rules.d/$r"
done
# The directories are in the stock initrd too, and an archive's entry for one
# sets its mode: the stock 755.  No entry for "." itself, which would set the
# root's.  The slim initrd's mtime on everything, so the same inputs make the
# same bytes.
find "$stage" -mindepth 1 -type d -exec chmod 755 {} +
find "$stage" -mindepth 1 -exec touch -h -r "$SLIM/initrd" {} +
(cd "$stage" && find . -mindepth 1 | LC_ALL=C sort | cpio -o -H newc -R 0:0 --quiet) >"$work/extra.cpio"
# The kernel unpacks concatenated archives in order, later files replacing
# earlier ones.  A cpio header must start on a 4-byte boundary, and the slim
# initrd's size isn't a multiple of 4 (checked on Chopin 2026-12-05), so pad
# it with zeros, which the kernel skips, to 512.
cp "$SLIM/initrd" "$work/initrd"
truncate -s %512 "$work/initrd"
extra_at=$(stat -c %s "$work/initrd")
cat "$work/extra.cpio" >>"$work/initrd"
# casper-helpers twice: in the slim's initrd, and in the archive after it.
# lsinitramfs can't list the result whole: its zstd stops at the bytes after
# the compressed archive (initramfs-tools 0.148, checked on Chopin
# 2026-12-05), so the appended archive is listed by cpio from its offset.
n=$(lsinitramfs "$SLIM/initrd" | grep -cx scripts/casper-helpers || true)
m=$(tail -c +$((extra_at + 1)) "$work/initrd" | cpio -t --quiet | grep -cx scripts/casper-helpers || true)
[[ $n -eq 1 && $m -eq 1 ]] ||
    die "the new initrd has scripts/casper-helpers ${n:-0} time(s) in the slim's archive and ${m:-0} in the appended one, not once each"

# md5sum.txt lists every file in the ISO9660 file system: drop the removed
# ones, then set the lines for the replaced and added ones.
grep -vE '^[0-9a-f]{32}  \./(pool/|dists/|casper/install-sources\.yaml$|casper/'"$BASE"'\.manifest\.full$|casper/'"$BASE"'\.ubuntu-server)' \
    "$work/md5sum.txt.stock" >"$work/md5sum.txt"
declare -A files=(
    [./.disk/backotter.json]=$work/backotter.json
    [./boot/grub/grub.cfg]=$work/grub.cfg
    [./casper/$BASE.squashfs]=$SLIM/$BASE.squashfs
    [./casper/$BASE.manifest]=$SLIM/$BASE.manifest
    [./casper/$BASE.size]=$SLIM/$BASE.size
    [./casper/vmlinuz]=$SLIM/vmlinuz
    [./casper/initrd]=$work/initrd
    [./casper/$LAYER.squashfs]=$LAYER_DIR/$LAYER.squashfs
    [./casper/$LAYER.manifest]=$LAYER_DIR/$LAYER.manifest
    [./casper/$LAYER.size]=$LAYER_DIR/$LAYER.size
)
for path in "${!files[@]}"; do
    awk -v p="$path" '$2 != p' "$work/md5sum.txt" >"$work/md5sum.tmp"
    echo "$(md5sum "${files[$path]}" | cut -d' ' -f1)  $path" >>"$work/md5sum.tmp"
    mv "$work/md5sum.tmp" "$work/md5sum.txt"
done
sort -k2 -o "$work/md5sum.txt" "$work/md5sum.txt"

maps=()
for path in "${!files[@]}"; do maps+=(-map "${files[$path]}" "${path#.}"); done
xorriso -indev "$SOURCE_ISO" -outdev "$OUT_IMG" \
    -rm_r /pool /dists -- \
    -rm /casper/install-sources.yaml "/casper/$BASE.manifest.full" -- \
    -find /casper -name "$BASE.ubuntu-server*" -exec rm -- \
    "${maps[@]}" \
    -map "$work/md5sum.txt" /md5sum.txt \
    -boot_image any replay "${boot_extra[@]}" \
    -append_partition "$CONFIG_PART" "$BASIC_DATA_GUID" "$work/config.img" 2>"$work/xorriso.log" ||
    { cat "$work/xorriso.log" >&2; die "xorriso failed"; }

echo "Wrote $OUT_IMG ($(du -h "$OUT_IMG" | cut -f1)), image $image_id"
