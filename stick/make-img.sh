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
#     9660, sets up no swap, and udev's md, LVM and bcache rules are masked;
#     and with toram casper copies only the squashfs files and .disk/ to RAM
#     (docs/design/rescue-ram.md, R3b)
#   - adds casper/ubuntu-server-minimal.backotter.squashfs on top of it
#   - drops the stock ubuntu-server and installer layers (their copies of
#     /var/lib/dpkg/status don't match the slimmed base, and Subiquity needs
#     snapd), pool/ and dists/ (packages for offline installs),
#     install-sources.yaml (the installer's list of layers), and the stock
#     base's manifest.full (slim-base-layer.sh writes a new .manifest)
#   - gets a GRUB menu with BackOtter entries only (docs/design/boot-menu.md):
#     at the top "Restore this PC" (bko-restore-ram: toram bko.lowmem=auto
#     bko.restore, on which the console starts the any-disk restore) and
#     "Back up this PC" (bko-backup-ram: toram bko.lowmem=auto
#     bko.stick-backup, on which the console starts bko-stick-backup,
#     docs/design/stick-backup-boot.md), both run from RAM
#     (docs/design/rescue-ram.md), except on a PC with under 3.0 GiB of
#     MemTotal, where bko.lowmem=auto makes the initrd skip the copy and the
#     system runs from the stick in low-RAM mode (boot-menu.md, "Automatic
#     low-RAM mode"); on a --test image they put the console on the serial
#     line too, for boot-test.py; and the submenu "Other Options..." (other),
#     whose entries run from the stick: Restore and Back up on the serial
#     console (bko-restore-serial, bko-backup-serial; console=ttyS0, for IPMI
#     serial-over-LAN and tests; ttyAMA0 on arm64, whose image also keeps the
#     stock menu's $cmdline), the plain BackOtter menu (bko-rescue), in safe
#     graphics (bko-rescue-nomodeset), on the serial console
#     (bko-rescue-serial), run from RAM (bko-rescue-toram, no
#     bko.lowmem=auto: run from RAM whatever the RAM) and both
#     (bko-rescue-toram-serial), bko-rescue's dry run (bko-rescue-dry-run:
#     bko.dry-run, on which the console runs bko-rescue --dry-run;
#     docs/design/rescue-tui.md, D14), GRUB's reboot (bko-reboot), GRUB's fwsetup
#     under UEFI (bko-fwsetup) and the stock menu's firmware entries (the
#     old Advanced and Something else submenus, folded in).  bko.lowmem,
#     low-RAM mode whatever the RAM (from the stick: the initrd skips the
#     copy for it even beside toram), is on no entry: a kernel argument for
#     scripts, tests and GRUB's e.  The restore entries are always shown:
#     bko.restore looks on every disk (restorable.json only puts this stick's
#     backup first).  GRUB waits for a key (no timeout, no default); on amd64
#     its menu is on the first serial port too, when there is one.  A stick's
#     config partition may name a harmless default and a timeout in
#     backotter/boot.env (bko-holt stick --boot-default; the paths of the
#     older menus, advanced>..., advanced>more>... and other>advanced>...,
#     are taken as the same entries under other>), and $bko_entry, which
#     nothing in an image sets, picks any entry by its path, such as
#     other>bko-backup-serial (the QEMU tests set it in their stick copy's
#     EFI partition grub.cfg).  The
#     default line is a fixed 64-byte field that boot-test.py patches in place.
#     On amd64 the menu is drawn in one of BackOtter's GRUB designs (stick/grub/themes/,
#     in /boot/grub/themes/; GRUB_DESIGN below; docs/design/plymouth.md, "GRUB theme"), unless
#     boot.env says bko_menu=text; entries whose console is the screen keep
#     GRUB's video mode (under BIOS a VBE framebuffer), the others boot BIOS in
#     VGA text; and those screen entries boot quiet, with BackOtter's Plymouth
#     splash (SCREEN below; docs/design/plymouth.md, "Kernel line per entry"),
#     whose theme the initrd's appended archive carries, taken from the layer,
#     with the splash watchdog (stick/initrd), which kills a plymouthd still
#     running 240 s after the boot last got on (the kernel's start, the RAM
#     copy's last growth, the switch to the real root)
#   - adds /.disk/backotter.json, the image marker, and a third partition:
#     256 MiB of FAT16 labelled BACKOTTER, the stick's writable config
#     partition (see docs/design/stick-config.md), holding copies of the
#     layer's bko-holt and rustic-bko in backotter/bin/, and bko-realworld-1a's
#     logs once that has run
#   - boots only from the stick the firmware chose, when two are plugged in
#     (docs/design/ro-boot.md, "Two sticks"): each build has its own casper
#     UUID (the marker's image_id, in /.disk/casper-uuid-generic and the
#     initrd's conf/uuid.conf), GPT disk GUID (the image_id too) and ISO 9660
#     UUID (the build time); the EFI partition gets a boot/grub/grub.cfg that
#     roots GRUB on its own stick; and the menu passes casper the partition
#     GRUB rooted on, that stick's partition 1 (live-media=; none on a CD)
# The boot setup (BIOS and UEFI El Torito images, hybrid MBR/GPT, the appended
# EFI partition) is replayed from SOURCE_ISO, so the signed shim and GRUB
# still boot with Secure Boot on.  The EFI partition's only change is that
# one grub.cfg, which no signature covers.
#
# --test makes the serial-console entry (other>bko-rescue-serial) the default
# with a 3-second timeout, and puts the top two entries' console on the
# serial line too (console=tty0 console=ttyS0), for boot-test.py.
#
# Needs: xorriso 1.5 or later, dosfstools, mtools, squashfs-tools 4.6 or
# later, python3 3.11 or later, cpio, and initramfs-tools' unmkinitramfs and
# lsinitramfs.

set -euo pipefail

PLATFORM=linux                  # the backotter-live-PLATFORM-... in the name
BASE=ubuntu-server-minimal
LAYER=$BASE.backotter
TIMEOUT=-1                      # GRUB waits for a key (boot-menu.md, D3)
CONFIG_MIB=256                  # marker.py's, every image's: the tools take 30, a real-world run's logs tens more
DEFAULT=                        # none: GRUB highlights the first entry
TEST=no                         # --test
DEFAULT_FIELD=64                # the default line's bytes, padded with spaces, for boot-test.py
BOOT_ENV_TIMEOUT=10             # boot.env's default without a usable bko_timeout
CONFIG_PART=3
BASIC_DATA_GUID=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7   # GPT "Microsoft basic data"
PATH=$PATH:/usr/sbin:/sbin      # mkfs.vfat, for users whose PATH lacks sbin

die() { echo "make-img: $*" >&2; exit 1; }

if [[ ${1:-} == --test ]]; then
    TIMEOUT=3
    DEFAULT='other>bko-rescue-serial'   # the serial-console entry
    TEST=yes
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
# SCREEN, the kernel words of a screen boot (docs/design/plymouth.md, "Kernel line
# per entry"): quiet, and Plymouth's splash in BackOtter's theme (plymouth.splash=bko;
# its files in the layer, and in the initrd's appended archive below), with simpledrm
# opened at once (=2: the bare word gives 1, Ubuntu's default already, and a firmware
# at 800x600 or 1024x768 showed 12 s of black, PL1b), systemd's status lines for Esc's
# view (OQ18) and the kernel's errors only.  On exactly the entries whose console is
# the screen (entry()'s "screen": no console=, no nomodeset); the serial entries,
# safe graphics and a --test image's top two stay plain.  arm64 gets none until an
# arm64 QEMU run shows its splash (PL1c, OQ13): its SPCR serial console forces
# plymouth to text.  With SCREEN set the slim's initrd must have two-step and the
# layer the theme, or the build stops ("Make-img.sh's checks"): else two-step would
# silently fall back to bgrt, the PC maker's logo.
SCREEN=
[[ $arch != amd64 ]] ||
    SCREEN='quiet splash loglevel=3 systemd.show_status=true plymouth.splash=bko plymouth.use-simpledrm=2'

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
[[ $image_id =~ ^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$ ]] ||
    die "marker.py's image_id isn't a UUID: $image_id"

# --- Which stick boots ----------------------------------------------------------------
# Two sticks plugged in (docs/design/ro-boot.md, "Two sticks"): the system must
# come up from the one the firmware booted, the stick bko-stick-backup then
# grows.  Two things could pick the other one: GRUB, whose embedded config
# searches every disk for /.disk/info when its prefix (/boot/grub on the EFI
# partition it was loaded from) isn't there; and casper, which mounts the
# first ISO 9660 in /sys/block order whose .disk/casper-uuid-* matches the
# initrd's, the same on every build until now.  So:
#   - the EFI partition gets boot/grub/grub.cfg (ESP_CFG), which roots GRUB
#     on its own stick's ISO 9660 and reads that one's grub.cfg;
#   - the menu (PIN_CFG) checks that $root is on the booted disk (ESP_CFG's
#     bko_boot_disk under UEFI; $root itself under BIOS, where GRUB doesn't
#     search), and if so gives casper live-media= with the PARTUUID of the
#     partition it rooted on, and live-media-timeout=, both read by casper's
#     find_livefs.  An older stick's GRUB that found this menu on another
#     stick gets no live-media=, and bko-stick-lib refuses.  Nor does a CD
#     (under BIOS GRUB's hd16 and up), whose partitions Linux never shows;
#   - each build has its own casper UUID and GPT disk GUID: the image_id.
#     Sticks written from one IMG share their PARTUUIDs until
#     bko-stick-backup's first run gives the stick new ones (sgdisk -G).
# Under Secure Boot GRUB loads no module from disk; regexp, probe, part_gpt
# and test are in Ubuntu's signed grubx64.efi (checked on 26.10's).  BIOS
# GRUB loads them from the ISO's boot/grub/i386-pc.  Anything missing, and
# the menu boots as it did before: no live-media=, casper's own search.
LIVE_MEDIA_TIMEOUT=30   # casper's tries (about a second each) before it looks at other disks
IFS= read -r -d '' PIN_CFG <<'EOF' || true
# Which stick boots (docs/design/ro-boot.md, "Two sticks"): the one this GRUB
# was loaded from.  Under UEFI the EFI partition's grub.cfg (ESP_CFG) names
# that disk, bko_boot_disk; Ubuntu's GRUB leaves $cmdpath empty.  Under BIOS
# GRUB doesn't search: $root is on the disk the BIOS booted.  When $root is
# on that disk, casper is told the GPT partition GRUB rooted on (or, rooted
# on the whole disk, partition 1 if that holds this image), which it mounts
# at /cdrom.  Otherwise (an older stick's GRUB, which searched every disk and
# found this menu on another stick, or a CD): no live-media=, so that
# bko-stick-lib can tell the system may be running from either.
insmod regexp
insmod probe
insmod part_gpt
set bko_media=
set bko_disk=
set bko_root_disk=
set bko_pin=
set bko_part_uuid=
if [ -n "$bko_boot_disk" ]; then
    set bko_disk="$bko_boot_disk"
else
    regexp --set=1:bko_disk '^\(([^,)]+)' "$cmdpath"
fi
regexp --set=1:bko_root_disk '^([^,]+)' "$root"
if [ -z "$bko_disk" -a "$grub_platform" = "pc" ]; then
    set bko_disk="$bko_root_disk"
fi
# A CD under BIOS: GRUB names a boot drive from 0x90 up hd16 or more (and
# cd0), and Linux sees no partitions on a CD, so live-media= would name one
# that never comes.  (Under UEFI a CD is cd0, which the tests below skip.)
if [ "$grub_platform" = "pc" ]; then
    if ! regexp '^hd([0-9]|1[0-5])$' "$bko_disk"; then
        set bko_disk=
    fi
fi
if [ -n "$bko_disk" -a "$bko_disk" = "$bko_root_disk" ]; then
    if regexp '^hd[0-9]+,gpt[0-9]+$' "$root"; then
        set bko_pin="$root"
    elif regexp '^hd[0-9]+$' "$bko_disk"; then
        if [ -e "($bko_disk,gpt1)/.disk/backotter.json" ]; then
            set bko_pin="$bko_disk,gpt1"
        fi
    fi
    if [ -n "$bko_pin" ]; then
        if probe --set=bko_part_uuid --part-uuid "($bko_pin)"; then
            if regexp '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' "$bko_part_uuid"; then
                set bko_media="live-media=/dev/disk/by-partuuid/$bko_part_uuid live-media-timeout=@TIMEOUT@"
            fi
        fi
    fi
fi
export bko_media

EOF
PIN_CFG=${PIN_CFG//@TIMEOUT@/$LIVE_MEDIA_TIMEOUT}
IFS= read -r -d '' ESP_CFG <<'EOF' || true
# BackOtter (docs/design/ro-boot.md, "Two sticks").  GRUB reads this from the
# EFI partition it was loaded from, $root, on the stick the firmware booted,
# instead of searching every disk for /.disk/info: root it on the same
# stick's ISO 9660, read that one's grub.cfg, and tell it the disk
# (bko_boot_disk).  If this stick has none, search as the stock config does;
# if that finds nothing either, $root is still this partition: read
# $cmdpath/grub.cfg as the stock config would, never this file again.
set bko_esp="$root"
set bko_esp_disk=
regexp --set=1:bko_esp_disk '^([^,]+)' "$root"
if [ -z "$bko_esp_disk" ]; then
    regexp --set=1:bko_esp_disk '^\(([^,)]+)' "$prefix"
fi
set bko_esp_root=
if [ -n "$bko_esp_disk" ]; then
    if [ -e "($bko_esp_disk,gpt1)/.disk/backotter.json" ]; then
        set bko_esp_root="$bko_esp_disk,gpt1"
    elif [ -e "($bko_esp_disk)/.disk/backotter.json" ]; then
        set bko_esp_root="$bko_esp_disk"
    fi
fi
if [ -n "$bko_esp_root" ]; then
    set root="$bko_esp_root"
    set bko_boot_disk="$bko_esp_disk"
    export bko_boot_disk
elif ! search --file --set=root /.disk/info; then
    search --file --set=root /.disk/mini-info
fi
if [ "$root" != "$bko_esp" ]; then
    set prefix=($root)/boot/grub
    source "$prefix/grub.cfg"
elif [ -e "$cmdpath/grub.cfg" ]; then
    source "$cmdpath/grub.cfg"
fi
EOF

# A per-stick boot default (docs/design/boot-menu.md, "Headless boxes"), for
# boxes reached only over the network: backotter/boot.env on this stick's
# config partition, GRUB's 1024-byte environment block, which
# `bko-holt stick --boot-default ID [--boot-timeout N]` writes and no image
# has.  load_env with a variable list loads only bko_default,
# bko_timeout and bko_menu, never code (checked under UEFI, Secure Boot
# lockdown and BIOS, boot-menu.md B1).  bko_menu=text keeps GRUB's plain
# text menu (GFX_CFG below; docs/design/plymouth.md OQ16), whatever the
# default.  The default is taken only when it is one of the harmless
# ids, the timeout only with it (BOOT_ENV_TIMEOUT if it isn't a number);
# anything else, and GRUB waits as usual.  The harmless ids of the older
# menus are aliases, made the same entry's path first: the menu before Other
# Options (advanced>bko-rescue, advanced>bko-rescue-nomodeset and
# advanced>more>bko-rescue-serial, -toram and -toram-serial; boot-menu.md,
# "Other Options and the low-RAM entries") and the one with Advanced inside
# Other Options (other>advanced>bko-rescue, -nomodeset, -serial, -toram and
# -toram-serial; "Automatic low-RAM mode"): a stick given a default then
# keeps booting it.  other>bko-restore and other>bko-backup, the low-RAM
# entries that menu had, are no ids now and were never harmless: ignored.  Read
# only from the stick PIN_CFG pinned (bko_pin): never a CD, never another
# stick's menu.  The -f test keeps a missing file's error off the screen.
# regexp and loadenv are in Ubuntu's signed GRUB; BIOS GRUB loads loadenv and
# fat from the ISO's i386-pc.  A default taken also takes GRUB's keys off the
# serial line (@SERIAL_KEYS@, SERIAL_KEYS below), amd64 only.
IFS= read -r -d '' BOOT_ENV_CFG <<'EOF' || true
# A per-stick boot default (docs/design/boot-menu.md): only a harmless id.
set bko_default=
set bko_timeout=
set bko_leaf=
if [ -n "$bko_pin" ]; then
    if [ -f "($bko_disk,gpt@CONFIG_PART@)/backotter/boot.env" ]; then
        load_env --skip-sig --file "($bko_disk,gpt@CONFIG_PART@)/backotter/boot.env" bko_default bko_timeout bko_menu
    fi
fi
# The older menus' paths: the same entries, now right under other>.
if regexp --set=1:bko_leaf '^advanced>(bko-rescue|bko-rescue-nomodeset)$' "$bko_default"; then
    set bko_default="other>$bko_leaf"
elif regexp --set=1:bko_leaf '^advanced>more>(bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' "$bko_default"; then
    set bko_default="other>$bko_leaf"
elif regexp --set=1:bko_leaf '^other>advanced>(bko-rescue|bko-rescue-nomodeset|bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' "$bko_default"; then
    set bko_default="other>$bko_leaf"
fi
if regexp '^other>(bko-rescue|bko-rescue-nomodeset|bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' "$bko_default"; then
    set default="$bko_default"
    if regexp '^[0-9]+$' "$bko_timeout"; then
        set timeout="$bko_timeout"
    else
        set timeout=@TIMEOUT@
    fi
@SERIAL_KEYS@
fi

EOF
BOOT_ENV_CFG=${BOOT_ENV_CFG//@CONFIG_PART@/$CONFIG_PART}
BOOT_ENV_CFG=${BOOT_ENV_CFG//@TIMEOUT@/$BOOT_ENV_TIMEOUT}

# GRUB's menu on the serial line too (boot-menu.md, "Headless boxes"): a box
# with only a serial cable sees the same menu.  With no COM port the test
# fails (one error line), and GRUB stays on the screen.  amd64 only: arm64's
# UART isn't GRUB's com0, and its firmware mirrors the EFI console to the
# PL011 itself (boot-menu.md OQ2; B1 couldn't check arm64).
SERIAL_CFG=
if [[ $arch == amd64 ]]; then
    IFS= read -r -d '' SERIAL_CFG <<'EOF' || true
# GRUB's menu on the first serial port too, when there is one.
if serial --unit=0 --speed=115200; then terminal_input console serial; terminal_output console serial; fi

EOF
fi
# SERIAL_KEYS, in BOOT_ENV_CFG's branch that takes boot.env's default: GRUB
# then reads keys from the console alone; its menu and countdown stay on the
# serial line.  A stick given a default must boot by itself, and in GRUB's
# menu any key stops the countdown: on the A100 (2026-12-16) `serial` found
# a UART with nothing on it, a stray byte read there stopped the countdown,
# and the menu waited for Enter.  The machine's own keyboard still stops
# it.  A stick without boot.env keeps serial keys.  A firmware that reads
# the port itself (OVMF, a BMC's console redirection) still hands its keys to
# GRUB's console: boot-test.py checks this under BIOS.  Only with SERIAL_CFG:
# on arm64 the menu stays as it was.
SERIAL_KEYS=
if [[ -n $SERIAL_CFG ]]; then
    SERIAL_KEYS=$'    # A default from boot.env boots by itself: no keys from a serial line nobody may be on.\n    terminal_input console\n'
fi
BOOT_ENV_CFG=${BOOT_ENV_CFG//$'@SERIAL_KEYS@\n'/$SERIAL_KEYS}

# BackOtter's look in GRUB (docs/design/plymouth.md, "GRUB theme"), drawn by
# gfxterm.  There can be several designs: each directory in stick/grub/themes/
# is one, all of them go into the image as /boot/grub/themes/NAME/, and
# GRUB_DESIGN, here and nowhere else, says which one the menu shows.  GRUB has
# the name in $bko_design.  Nothing sets that variable before this block; if
# something does one day and names no design in the image, the block takes
# GRUB_DESIGN's.
#   amd64 only: arm64's menu reaches its serial line only through the
# firmware's copy of the EFI text console, which gfxterm would take it off
# (plymouth.md OQ13).  After BOOT_ENV_CFG, so that a stick's boot.env can say
# bko_menu=text: today's plain menu on console and serial, for a box that
# sees GRUB only through its firmware's console redirection (a BMC, COM2;
# OQ16).  Under Secure Boot GRUB loads no module from disk, so on EFI only
# the signed grubx64.efi's built-in ones are used (gfxterm, gfxmenu, png,
# jpeg, efi_gop) and the only font is its memdisk's unicode.pf2, "GNU Unifont
# Regular 16", which the bare loadfont finds first (PL1a); BIOS GRUB loads
# vbe, png, jpeg and gfxmenu from the ISO's i386-pc.  gfxmode=auto keeps the
# GOP's mode on EFI (OVMF's 1280x800) and takes the EDID mode, else 640x480,
# on BIOS.  gfxterm then takes console's place on the screen (both draw there),
# and GRUB's own serial terminal (SERIAL_CFG) still gets the text menu and
# countdown.  Every step is guarded: no theme.txt (ESP_CFG's $cmdpath
# fallback leaves $prefix on the EFI partition), no font, or no video mode
# (a BIOS without VBE: one error line), and the menu is plain at once.  A
# missing or bad picture is not silent (an error and a 10 s "Press any key" at
# every menu level), hence the check below.
#   The first screen's rows are pictures, and its theme doesn't show an entry's
# title (theme.txt).  They are the entries' own pictures, in icons/: should
# one of the three be missing, options.txt, which shows titles, is the first
# screen's theme too.  A design that has the file drawn-rows.txt draws its
# rows in theme.txt itself, and has no icons/.  The theme and the design's
# directory are exported: submenus see only exported variables, and Other
# Options... sets its own theme from $bko_design_dir (empty with a plain menu):
# options-efi.txt or options-pc.txt, whose rows are pictures too, if the
# design has it and it fits the menu (GRUB_LEFT_OUT below), else options.txt.
#   background_image (gfxterm_background: built into the signed grubx64.efi,
# in the ISO's i386-pc) puts terminal.jpg under gfxterm's own window, which is
# black without it: GRUB shows that window after Enter while it loads the
# kernel and initrd, and for "c" and "e".  It needs gfxterm's video mode, so it
# comes after --append.
GRUB_DESIGN=hello
GFX_CFG=
themes_src=$(dirname "$0")/grub/themes
if [[ $arch == amd64 ]]; then
    IFS= read -r -d '' GFX_CFG <<'EOF' || true
# BackOtter's look (docs/design/plymouth.md, "GRUB theme"); bko_menu=text in boot.env keeps the plain menu.
if [ "$grub_platform" = "pc" ]; then insmod vbe; insmod png; insmod jpeg; insmod gfxmenu; insmod gfxterm_background; fi
set gfxmode=auto
set bko_design_dir=
if [ -z "$bko_design" -o ! -f "$prefix/themes/$bko_design/theme.txt" ]; then set bko_design=@GRUB_DESIGN@; fi
if [ "$bko_menu" != "text" -a -f "$prefix/themes/$bko_design/theme.txt" ]; then
    if loadfont unicode; then
        if terminal_output --append gfxterm; then
            terminal_output --remove console
            set bko_design_dir=$prefix/themes/$bko_design
            if [ -f "$bko_design_dir/terminal.jpg" ]; then background_image "$bko_design_dir/terminal.jpg"; fi
            set theme=$bko_design_dir/theme.txt
            for i in restore backup options; do
                if [ ! -f "$bko_design_dir/drawn-rows.txt" -a ! -f "$bko_design_dir/icons/$i.png" ]; then set theme=$bko_design_dir/options.txt; fi
            done
            export theme
        fi
    fi
fi
export bko_design_dir

EOF
    GFX_CFG=${GFX_CFG//@GRUB_DESIGN@/$GRUB_DESIGN}
    [[ -f $themes_src/$GRUB_DESIGN/theme.txt ]] || die "no GRUB design $GRUB_DESIGN in $themes_src"
    # Every design, whether the menu shows it or not, is complete and GRUB can read it.
    python3 "$(dirname "$0")/grub/check-theme.py" "$themes_src"/*/ ||
        die "a GRUB design in $themes_src is incomplete or has a picture GRUB can't read"
fi

# The default as a fixed field: `set default="ID"` padded with spaces after
# the closing quote to DEFAULT_FIELD bytes, so that boot-test.py can write
# any entry's path inside the quotes without moving the rest of the file.
printf -v default_line 'set default="%s"' "$DEFAULT"
((${#default_line} <= DEFAULT_FIELD)) || die "the default line is longer than $DEFAULT_FIELD bytes: $default_line"
printf -v default_line "%-${DEFAULT_FIELD}s" "$default_line"

# The stock menu's firmware entries ("Boot from next volume" and the like;
# UEFI only, and arm64's menu, UEFI-only, has no grub_platform test), less
# its "UEFI Firmware Settings", which bko-fwsetup replaces.
if [[ $arch == arm64 ]]; then
    stock_firmware=$(sed -n "/^menuentry 'Boot from next volume'/,\$p" "$work/grub.cfg.stock")
else
    stock_firmware=$(sed -n '/^grub_platform/,$p' "$work/grub.cfg.stock")
fi
# Its bare "grub_platform" line goes too: no command of that name is in Ubuntu's
# GRUB, so it only printed "can't find command" (inside Other Options now,
# on the serial line as well) before the $grub_platform test
# that follows it.
stock_firmware=$(awk '
    /^[[:space:]]*grub_platform[[:space:]]*$/ { next }
    /^[[:space:]]*menuentry[[:space:]]/ && /UEFI Firmware Settings/ { skip = 1 }
    !skip { print }
    skip && /^[[:space:]]*}[[:space:]]*$/ { skip = 0 }
' <<<"$stock_firmware")
[[ $stock_firmware != *fwsetup* ]] ||
    die "the stock menu runs fwsetup outside its \"UEFI Firmware Settings\" entry: a new ISO menu?"

# entry TITLE ID EXTRA_KERNEL_ARGS GFXPAYLOAD [CLASS].  CLASS, for the first screen's
# entries on amd64, names the entry's picture in the design (icons/CLASS.png).  GFXPAYLOAD (docs/design/plymouth.md,
# "Kernel line per entry"): "screen" for an entry whose console is the screen (no
# console=, no nomodeset), which keeps GRUB's video mode, so under BIOS too the kernel
# gets GRUB's VBE framebuffer (simpledrm); "text" for every other entry, which boots
# BIOS in VGA text as before gfxterm (vgacon; the risk Ubuntu's grub-gfxpayload-lists
# is for stays off them) and keeps the mode under EFI.  arm64's menu has no theme:
# keep, as before.  A "screen" entry also gets the SCREEN words after its own (none
# on arm64).  $bko_test_args, empty in every image, is the QEMU tests' (set in
# their stick copy's EFI partition grub.cfg, as $bko_entry is).
entry() {
    local payload='set gfxpayload=keep' words=$3
    case ${4-} in
        screen) [[ " $3 " != *" console="* && " $3 " != *" nomodeset "* ]] ||
                    die "entry $2: a screen entry with console= or nomodeset: $3"
                [[ -z $SCREEN ]] || words=${words:+$words }$SCREEN ;;
        text)   [[ " $3 " == *" console="* || " $3 " == *" nomodeset "* ]] ||
                    die "entry $2: a text entry with neither console= nor nomodeset: $3"
                # shellcheck disable=SC2016  # GRUB's variable, not the shell's
                [[ $arch == arm64 ]] ||
                    payload='if [ "$grub_platform" = "pc" ]; then set gfxpayload=text; else set gfxpayload=keep; fi' ;;
        *)      die "entry $2: gfxpayload ${4:-(none)}, not screen or text" ;;
    esac
    cat <<EOF
menuentry "$1" --id $2${5:+ --class $5} {
    $payload
    linux  /casper/vmlinuz ${grub_cmdline}layerfs-path=$LAYER.squashfs hostname=backotter nopersistent \$bko_media \$bko_test_args $words ---
    initrd /casper/initrd
}
EOF
}
indent() { sed 's/^./    &/'; }
{
    cat <<EOF
set timeout=$TIMEOUT
$default_line

loadfont unicode

set menu_color_normal=white/black
set menu_color_highlight=black/light-gray
# The submenus run in their own context, which sees only exported variables.
export menu_color_normal
export menu_color_highlight
# Extra kernel words for every entry: empty in every image; only the QEMU tests set it.
export bko_test_args

EOF
    printf '%s' "$SERIAL_CFG"
    printf '%s' "$PIN_CFG"
    if [[ -n $grub_cmdline ]]; then
        sed -n '/^set cmdline=/,/^fi$/p' "$work/grub.cfg.stock"
        echo 'export cmdline'
        echo
    fi
    printf '%s' "$BOOT_ENV_CFG"
    printf '%s' "$GFX_CFG"
    # Last, so that it wins over both defaults above.
    cat <<'EOF'
# An entry by its path, for the QEMU tests (docs/design/stick-backup-boot.md):
# other>bko-backup-serial, other>bko-rescue-serial and the like.
if [ -n "$bko_entry" ]; then set default="$bko_entry"; set timeout=1; fi

EOF
    # The top two run from RAM (casper's toram: the squashfs files copied
    # to RAM, or the stick when they don't fit; docs/design/rescue-ram.md),
    # but not on a PC with under 3.0 GiB of MemTotal: bko.lowmem=auto makes
    # the initrd's copy_live_to skip the copy there, and the system runs from
    # the stick in low-RAM mode (boot-menu.md, "Automatic low-RAM mode").
    # The console starts the any-disk restore on bko.restore and
    # bko-stick-backup on bko.stick-backup (stick-backup-boot.md).  On a
    # --test image their console is the serial line too (the last console=
    # is the primary one, where the console starts the run), so that
    # boot-test.py can boot them; a release image's stay on the screen.
    top='' top_gfx=screen
    [[ $TEST != yes ]] || top="console=tty0 console=$serial,115200n8 " top_gfx=text
    entry "Restore this PC" bko-restore-ram "${top}toram bko.lowmem=auto bko.restore" $top_gfx ${GFX_CFG:+restore}
    entry "Back up this PC" bko-backup-ram "${top}toram bko.lowmem=auto bko.stick-backup" $top_gfx ${GFX_CFG:+backup}
    echo "submenu \"Other Options...\" --id other${GFX_CFG:+ --class options} {"
    # The submenu's own theme; it ends with the submenu.
    # shellcheck disable=SC2016  # GRUB's variables, not the shell's
    [[ -z $GFX_CFG ]] || cat <<'EOF'
    if [ -n "$bko_design_dir" ]; then
        set theme=$bko_design_dir/options.txt
        if [ -f "$bko_design_dir/options-$grub_platform.txt" ]; then set theme=$bko_design_dir/options-$grub_platform.txt; fi
    fi
EOF
    {
        # Everything here runs from the stick, but the two run-from-RAM menus,
        # which copy whatever the RAM (no bko.lowmem=auto).  No entry has
        # bko.lowmem (boot-menu.md: the user removed the "(low RAM)" entries,
        # 2026-12-15); the serial twins never had it (LO3).
        entry "Restore this PC (serial console $serial)" bko-restore-serial \
            "console=tty0 console=$serial,115200n8 bko.restore" text
        entry "Back up this PC (serial console $serial)" bko-backup-serial \
            "console=tty0 console=$serial,115200n8 bko.stick-backup" text
        entry "BackOtter menu" bko-rescue "" screen
        entry "BackOtter menu (safe graphics)" bko-rescue-nomodeset "nomodeset" text
        entry "BackOtter menu (serial console $serial)" bko-rescue-serial "console=tty0 console=$serial,115200n8" text
        entry "BackOtter menu (run from RAM)" bko-rescue-toram "toram" screen
        entry "BackOtter menu (run from RAM, serial console $serial)" bko-rescue-toram-serial \
            "console=tty0 console=$serial,115200n8 toram" text
        # bko-rescue --dry-run on every console (docs/design/rescue-tui.md,
        # "Dry run", D14): the console sees bko.dry-run.
        entry "BackOtter rescue (dry run)" bko-rescue-dry-run "bko.dry-run" screen
        cat <<'EOF'
menuentry "Reboot" --id bko-reboot {
    reboot
}
if [ "$grub_platform" = "efi" ]; then
    menuentry "UEFI firmware settings" --id bko-fwsetup {
        fwsetup
    }
fi
EOF
        [[ -z $stock_firmware ]] || printf '%s\n' "$stock_firmware"
    } | indent
    echo '}'
} >"$work/grub.cfg"
# A design's theme file whose rows are pictures (a "# row:" line for each) must show this menu's
# very titles.  One for Other Options... that doesn't, say because Ubuntu's firmware entries have
# changed, stays out of the image, and GRUB shows the titles in its own font (options.txt).
GRUB_LEFT_OUT=
if [[ -n $GFX_CFG ]]; then
    rc=0
    GRUB_LEFT_OUT=$(python3 "$(dirname "$0")/grub/check-theme.py" --rows "$work/grub.cfg" "$themes_src"/*/) || rc=$?
    case $rc in
        0) ;;
        3) die "a GRUB design's first screen has other rows than the menu: draw it again (stick/art/make-grub-art.py)" ;;
        *) die "couldn't compare the GRUB designs' rows with the menu: check-theme.py --rows ended with exit code $rc" ;;
    esac
    [[ -z $GRUB_LEFT_OUT ]] ||
        echo "make-img.sh: warning: other rows than the menu's, so not in the image: ${GRUB_LEFT_OUT//$'\n'/ }" >&2
fi

# --- The EFI partition: GRUB reads its menu from its own stick ----------------------
# The stock ISO's appended partition 2, its UEFI El Torito image too, which
# -boot_image any replay would copy: its 512-byte blocks in SOURCE_ISO, as
# xorriso reports them.  It gets boot/grub/grub.cfg (ESP_CFG), so that the
# prefix GRUB looks for there exists, and GRUB doesn't search other disks.
xorriso -indev "$SOURCE_ISO" -report_el_torito as_mkisofs >"$work/boot.stock" 2>/dev/null ||
    die "xorriso can't report $SOURCE_ISO's boot setup"
# esp_interval REPORT: "TYPE FIRST LAST" of the report's appended partition 2.
esp_interval() {
    local lines
    mapfile -t lines < <(grep -E '^-append_partition 2 ' "$1")
    [[ ${#lines[@]} -eq 1 && ${lines[0]} =~ ^-append_partition\ 2\ ([0-9a-fx]+)\ --interval:local_fs:([0-9]+)d-([0-9]+)d:: ]] ||
        die "$1 doesn't have one appended partition 2 as a block interval: ${lines[*]:-none}"
    grep -qE "^-e '--interval:appended_partition_2_" "$1" ||
        die "$1: the UEFI El Torito image isn't appended partition 2"
    echo "${BASH_REMATCH[1]} ${BASH_REMATCH[2]} ${BASH_REMATCH[3]}"
}
read -r esp_type esp_first esp_last < <(esp_interval "$work/boot.stock")
[[ -n $esp_last ]] || die "can't tell where $SOURCE_ISO's EFI partition is"
dd if="$SOURCE_ISO" of="$work/esp.img" bs=512 skip="$esp_first" count=$((esp_last - esp_first + 1)) status=none ||
    die "can't copy $SOURCE_ISO's EFI partition"
export MTOOLS_SKIP_CHECK=1
mdir -b -i "$work/esp.img" ::/EFI/boot 2>/dev/null | grep -qiE '/boot(x64|aa64)\.efi$' ||
    die "$SOURCE_ISO's EFI partition has no EFI/boot/bootx64.efi or bootaa64.efi"
! mdir -i "$work/esp.img" ::/boot >/dev/null 2>&1 ||
    die "$SOURCE_ISO's EFI partition already has a /boot: a new ISO layout?  See docs/design/ro-boot.md, \"Two sticks\""
printf '%s' "$ESP_CFG" >"$work/esp-grub.cfg"
# GRUB's own parser on both configs: a syntax error would only show at boot,
# as a GRUB prompt.  grub-common has it; a host without it builds anyway.
if command -v grub-script-check >/dev/null; then
    for f in esp-grub.cfg grub.cfg; do
        grub-script-check "$work/$f" >"$work/script-check.log" 2>&1 ||
            { cat "$work/script-check.log" >&2; die "grub-script-check finds $f wrong"; }
    done
else
    echo "make-img: warning: no grub-script-check here (grub-common), so the GRUB configs' syntax isn't checked" >&2
fi
{ mmd -i "$work/esp.img" ::/boot ::/boot/grub && mcopy -i "$work/esp.img" "$work/esp-grub.cfg" ::/boot/grub/grub.cfg; } ||
    die "can't add boot/grub/grub.cfg to the EFI partition"

# --- The initrd: it looks at no disk but the live medium ----------------------------
# A read-only mount still replays an ext3/4 journal, an XFS log or a btrfs log
# tree, and casper probe-mounts the file systems of every disk while looking
# for the medium.  So the slim's initrd gets an archive appended that changes
# three things (docs/design/ro-boot.md): casper mounts only ISO 9660, which
# never writes; 13swap is a no-op; and the layer's empty udev rules mask md
# assembly, LVM autoactivation and bcache registration.  The same archive
# carries the two-stick parts (see "Which stick boots" above), the RAM copy's
# patch, and the splash's theme (docs/design/plymouth.md).  Done here, not in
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
# The two-stick parts (docs/design/ro-boot.md, "Two sticks"): this build's
# casper UUID replaces the slim's conf/uuid.conf; live-media-timeout= sets the
# LIVEMEDIA_TIMEOUT that find_livefs reads, which casper 26.10.2's command
# line parser never sets (init sources conf/conf.d/* in its own shell, before
# mountroot); and find_livefs mounts live-media='s device by the kernel's
# name for it.  casper mounts the path it is given, and /proc/self/mountinfo
# then names /cdrom's source by it: given /dev/disk/by-partuuid/..., bko-holt
# stick, which takes the disk from that name, wouldn't find the stick.  And
# find_livefs asks check_dev only once live-media='s device is there:
# check_dev's "[ -e "$devname" ] || continue", run by the initrd's busybox
# ash inside mountroot's while loop, ends find_livefs at once, so a device
# that never comes (a partition of a CD) kept casper from ever searching.
uuid_conf=$(one '*/conf/uuid.conf')
[[ $(<"$uuid_conf") =~ ^[0-9a-f-]{36}$ ]] || die "the slim's conf/uuid.conf isn't a UUID"
[[ $(find "$work/initrd.x" -path '*/conf/conf.d' -type d | wc -l) -eq 1 ]] ||
    die "the slim's initrd hasn't one conf/conf.d"
# init: the archive's own, at its top (not usr/sbin/init).
mapfile -t init_script < <(find "$work/initrd.x" -maxdepth 2 -name init -type f)
[[ ${#init_script[@]} -eq 1 ]] || die "the slim's initrd has ${#init_script[@]} init scripts at its top, not one"
# shellcheck disable=SC2016  # casper's and init's text, not ours
{
    grep -qxF 'for conf in conf/conf.d/*; do' "${init_script[0]}" ||
        die 'the initrd'\''s init doesn'\''t source conf/conf.d/*: see docs/design/ro-boot.md, "Two sticks"'
    stock_lm='        if check_dev "null" "${LIVEMEDIA}" "skip_uuid_check"; then'
    ours_lm='        if [ -e "${LIVEMEDIA}" ] && check_dev "null" "$(readlink -f "${LIVEMEDIA}" 2>/dev/null || echo "${LIVEMEDIA}")" "skip_uuid_check"; then'
    [[ $(grep -cxF "$stock_lm" "$casper_script") -eq 1 &&
        $(grep -cF 'if [ "${timeout}" -lt "${LIVEMEDIA_TIMEOUT}" ]; then' "$casper_script") -eq 1 ]] ||
        die 'scripts/casper'\''s find_livefs doesn'\''t try ${LIVEMEDIA} first, as one line, and wait ${LIVEMEDIA_TIMEOUT}: see docs/design/ro-boot.md, "Two sticks"'
}
# Run from RAM (docs/design/rescue-ram.md, R3b): the toram entry's casper
# copies the live medium into a tmpfs, but all of it, the kernel, the 80 MB
# initrd, boot/ and EFI/ too.  In the RAM case copy_live_to copies only what
# the system mounts from it, casper/*.squashfs (setup_overlay mounts the
# layerfs-path= chain and reads nothing beside it), and .disk/ (the marker,
# the casper UUID, and .disk/info, which casper-bottom reads), and sizes the
# tmpfs, and its test of MemFree + Cached (too little, and it warns and stays
# on the stick; on a splash boot, where quiet hides the warning, plymouth
# says it too), to that, with fs_size's 5% on top.  And before the copy, the
# automatic low-RAM mode (docs/design/boot-menu.md): with bko.lowmem=auto (the
# top entries) on a PC with under 3.0 GiB (3,145,728 KiB) of MemTotal it
# copies nothing, leaves /run/backotter-lowmem (MemTotal in KiB), and returns
# as when the copy doesn't fit, so casper goes on from the stick; with
# bko.lowmem (low-RAM mode whatever the RAM) it copies nothing either, and
# leaves no mark.  The stock
# function, whole and whitespace-exact (casper 26.10.2), and its toram
# caller, once each; anything else stops the build.
IFS= read -r -d '' stock_copy <<'EOF' || true
copy_live_to() {
    copyfrom="${1}"
    copytodev="${2}"
    copyto="${copyfrom}_swap"

    size=$(fs_size "" ${copyfrom} "used")

    if [ "${copytodev}" = "ram" ]; then
        # copying to ram:
        freespace=$(awk '/^MemFree:/{f=$2} /^Cached:/{c=$2} END{print f+c}' /proc/meminfo)
        mount_options="-o size=${size}k"
        free_string="memory"
        fstype="tmpfs"
        dev="/dev/shm"
    else
        # it should be a writable block device
        if [ -b "${copytodev}" ]; then
            dev="${copytodev}"
            free_string="space"
            fstype=$(get_fstype "${dev}")
            freespace=$(fs_size "${dev}")
        else
            [ "$quiet" != "y" ] && log_warning_msg "${copytodev} is not a block device."
            return 1
        fi
    fi
    if [ "${freespace}" -lt "${size}" ] ; then
        [ "$quiet" != "y" ] && log_warning_msg "Not enough free ${free_string} (${freespace}k < ${size}k) to copy live media in ${copytodev}."
        return 1
    fi

    # begin copying..
    mkdir "${copyto}"
    echo "mount -t ${fstype} ${mount_options} ${dev} ${copyto}"
    mount -t "${fstype}" ${mount_options} "${dev}" "${copyto}"
    cp -a ${copyfrom}/* ${copyto}
    if [ -e ${copyfrom}/.disk ]; then
        cp -a ${copyfrom}/.disk ${copyto}
    fi
    umount ${copyfrom}
    mount -r -o move ${copyto} ${copyfrom}
    rmdir ${copyto}
    return 0
}
EOF
# shellcheck disable=SC2016  # casper's text, not ours
{
    stock_copy=$'\n'$stock_copy
    stock_size='    size=$(fs_size "" ${copyfrom} "used")'
    stock_cp='    cp -a ${copyfrom}/* ${copyto}'
    IFS= read -r -d '' ours_size <<'EOF' || true
    if [ "${copytodev}" = "ram" ]; then
        # BackOtter (docs/design/boot-menu.md, "Automatic low-RAM mode"): the
        # top entries' bko.lowmem=auto on a PC with under 3.0 GiB of MemTotal:
        # no copy.  casper goes on from the stick, as when the copy doesn't
        # fit, and the mark in /run (moved into the system's /run) says the
        # system runs in low-RAM mode.  bko.lowmem itself (GRUB's e, scripts:
        # low-RAM mode whatever the RAM, LR2) means from the stick too: no
        # copy, and no mark (the system reads the argument).  `quiet` (a
        # splash boot's) silences log_warning_msg, so the splash shows the line
        # too, when plymouth runs (docs/design/plymouth.md, "Failure visibility").
        for bko_w in $(cat /proc/cmdline); do
            case "${bko_w}" in
                bko.lowmem)
                    log_warning_msg "BackOtter: bko.lowmem: low-RAM mode, running from the stick (no copy to RAM)"
                    command -v plymouth >/dev/null 2>&1 && plymouth --ping 2>/dev/null &&
                        plymouth display-message --text="Low-RAM mode (bko.lowmem): running from the stick" 2>/dev/null
                    return 1
                    ;;
                bko.lowmem=auto)
                    bko_kib=$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo)
                    if [ -n "${bko_kib}" ] && [ "${bko_kib}" -lt 3145728 ] 2>/dev/null; then
                        { echo "${bko_kib}" >/run/backotter-lowmem; } 2>/dev/null
                        log_warning_msg "BackOtter: ${bko_kib}k of RAM, under 3.0 GiB: low-RAM mode, running from the stick (no copy to RAM)"
                        command -v plymouth >/dev/null 2>&1 && plymouth --ping 2>/dev/null &&
                            plymouth display-message --text="Low-RAM mode: $((bko_kib / 1024)) MiB of RAM, under 3.0 GiB: running from the stick" 2>/dev/null
                        return 1
                    fi
                    ;;
            esac
        done
        # BackOtter (docs/design/rescue-ram.md, R3b): what the RAM copy holds.
        size=$(du -ks "${copyfrom}/${LIVE_MEDIA_PATH}"/*.squashfs "${copyfrom}/.disk" | awk '{ s += $1 } END { print s + int(s / 20) }')
    else
        size=$(fs_size "" ${copyfrom} "used")
    fi
EOF
    IFS= read -r -d '' ours_cp <<'EOF' || true
    if [ "${copytodev}" = "ram" ]; then
        # BackOtter (docs/design/rescue-ram.md, R3b): the squashfs files only.
        mkdir -p "${copyto}/${LIVE_MEDIA_PATH}"
        # BackOtter (docs/design/plymouth.md, "Run from RAM"): on a splash boot,
        # the copy's progress as the theme's system-upgrade bar.  Once a second,
        # du of the copy against the files' own size (not ${size}, which has 5%
        # on top, so the bar would stall at 95%), at most 99 until the copy is
        # done, and a line "UPTIME KIB TOTAL_KIB PERCENT" for each in
        # /run/backotter-toram-progress (moved into the system's /run), for the
        # tests and the splash watchdog, which gives the splash 240 s from the
        # KIB's last growth.  plymouth's calls have no time limit of their own: a
        # plymouthd that froze holds the loop at its next one, so the lines stop,
        # and the calls after cp, until the watchdog kills it.  Then 100, an empty
        # message and the boot-up mode again.  100 only when cp says the copy is
        # whole: a failed copy (a full tmpfs) ends on its real percent, though
        # casper goes on as stock casper does.  The
        # empty message clears the bar's "N% complete": two-step draws it as
        # the message line and keeps it through a mode change (it has no
        # hide-message), so it would stay over the spinner (PL10 F2).  The last
        # line's KIB stays a few KiB short of TOTAL_KIB, as .disk is copied
        # after this block.  No plymouth (a serial boot): no loop, no file,
        # nothing more on the console.
        bko_loop=
        if command -v plymouth >/dev/null 2>&1 && plymouth --ping 2>/dev/null; then
            bko_total=$(du -ks "${copyfrom}/${LIVE_MEDIA_PATH}"/*.squashfs "${copyfrom}/.disk" | awk '{ s += $1 } END { print s + 0 }')
            plymouth change-mode --system-upgrade 2>/dev/null
            (
                while :; do
                    bko_line=$(du -ks "${copyto}" | awk -v t="${bko_total}" -v u="$(cut -d' ' -f1 /proc/uptime)" '
                        { p = t > 0 ? int($1 * 100 / t) : 0; if (p > 99) p = 99; print u, $1, t, p; exit }')
                    echo "${bko_line}" >>/run/backotter-toram-progress
                    plymouth system-update --progress="${bko_line##* }"
                    sleep 1
                done
            ) >/dev/null 2>&1 &
            bko_loop=$!
        fi
        cp -a "${copyfrom}/${LIVE_MEDIA_PATH}"/*.squashfs "${copyto}/${LIVE_MEDIA_PATH}/"
        bko_cp=$?
        if [ -n "${bko_loop}" ]; then
            kill "${bko_loop}" 2>/dev/null
            wait "${bko_loop}" 2>/dev/null
            bko_line=$(du -ks "${copyto}" | awk -v t="${bko_total}" -v u="$(cut -d' ' -f1 /proc/uptime)" -v ok="${bko_cp}" '
                { p = t > 0 ? int($1 * 100 / t) : 0; if (p > 99) p = 99; if (ok == 0) p = 100; print u, $1, t, p; exit }')
            echo "${bko_line}" >>/run/backotter-toram-progress
            plymouth system-update --progress="${bko_line##* }" 2>/dev/null
            plymouth display-message --text="" 2>/dev/null
            plymouth change-mode --boot-up 2>/dev/null
        fi
    else
        cp -a ${copyfrom}/* ${copyto}
    fi
EOF
    IFS= read -r -d '' stock_nofit <<'EOF' || true
        [ "$quiet" != "y" ] && log_warning_msg "Not enough free ${free_string} (${freespace}k < ${size}k) to copy live media in ${copytodev}."
EOF
    stock_nofit=${stock_nofit%$'\n'}
    IFS= read -r -d '' ours_nofit <<'EOF' || true
        [ "$quiet" != "y" ] && log_warning_msg "Not enough free ${free_string} (${freespace}k < ${size}k) to copy live media in ${copytodev}."
        # BackOtter (docs/design/plymouth.md, "Failure visibility"): a splash
        # boot's quiet hides that warning, so the splash says it, in the
        # console's own words (the launcher's RAM line), when plymouth runs.
        if [ "${copytodev}" = "ram" ] && command -v plymouth >/dev/null 2>&1 && plymouth --ping 2>/dev/null; then
            plymouth display-message --text="Not enough RAM to copy the stick: running from it; leave it plugged in" 2>/dev/null
        fi
EOF
    ours_copy=${stock_copy/$'\n'"$stock_size"$'\n'/$'\n'"$ours_size"}
    ours_copy=${ours_copy/$'\n'"$stock_cp"$'\n'/$'\n'"$ours_cp"}
    ours_copy=${ours_copy/$'\n'"$stock_nofit"$'\n'/$'\n'"$ours_nofit"}
    copy_text=$(cat "$casper_script"; echo .)
    copy_text=${copy_text%.}
    copy_rest=${copy_text//"$stock_copy"/}
    (( ${#copy_text} - ${#copy_rest} == ${#stock_copy} )) ||
        die "scripts/casper's copy_live_to isn't the stock function, once: see docs/design/rescue-ram.md"
    [[ $(grep -cxF '        live_dest="ram"' "$casper_script") -eq 1 &&
        $(grep -cxF '        copy_live_to "${livefs_root}" "${live_dest}"' "$casper_script") -eq 1 ]] ||
        die 'scripts/casper doesn'\''t set live_dest="ram" for toram and call copy_live_to with it, once each: see docs/design/rescue-ram.md'
}

stage=$work/initrd.stage
mkdir -p "$stage/scripts/casper-bottom" "$stage/etc/udev/rules.d" "$stage/conf/conf.d"
cp -p "$casper_script" "$stage/scripts/casper"
casper_text=$(cat "$casper_script"; echo .)
casper_text=${casper_text%.}
casper_text=${casper_text/$'\n'"$stock_lm"$'\n'/$'\n'"$ours_lm"$'\n'}
printf '%s' "${casper_text/"$stock_copy"/"$ours_copy"}" >"$stage/scripts/casper"
[[ $(grep -cxF "$ours_lm" "$stage/scripts/casper") -eq 1 ]] || die "couldn't patch scripts/casper's find_livefs"
# shellcheck disable=SC2016  # casper's text, not ours
[[ $(grep -cF 'size=$(du -ks "${copyfrom}/${LIVE_MEDIA_PATH}"/*.squashfs' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF 'cp -a "${copyfrom}/${LIVE_MEDIA_PATH}"/*.squashfs' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF '[ "${bko_kib}" -lt 3145728 ]' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF 'BackOtter: bko.lowmem: low-RAM mode' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF 'display-message --text="Not enough RAM to copy the stick' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF 'plymouth change-mode --system-upgrade' "$stage/scripts/casper") -eq 1 &&
    $(grep -cF '>>/run/backotter-toram-progress' "$stage/scripts/casper") -eq 2 ]] ||
    die "couldn't patch scripts/casper's copy_live_to"
cp -p "$uuid_conf" "$stage/conf/uuid.conf"
echo "$image_id" >"$stage/conf/uuid.conf"
cat >"$stage/conf/conf.d/backotter-live-media.conf" <<'EOF'
# BackOtter (docs/design/ro-boot.md, "Two sticks"): casper's find_livefs tries
# only live-media= for its first LIVEMEDIA_TIMEOUT tries, but casper sets that
# from nothing.  GRUB passes live-media-timeout= with live-media=.
for bko_arg in $(cat /proc/cmdline); do
    case $bko_arg in
        live-media-timeout=*[!0-9]* | live-media-timeout=) ;;
        live-media-timeout=*) LIVEMEDIA_TIMEOUT=${bko_arg#live-media-timeout=} ;;
    esac
done
unset bko_arg
EOF
chmod 644 "$stage/conf/conf.d/backotter-live-media.conf"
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
# The splash's theme (docs/design/plymouth.md, "Where everything goes"): the
# layer's usr/share/plymouth/themes/bko, the very files the root has (a mode
# change reloads the PNGs from the root, PL1b), since Ubuntu's initramfs hook
# copies only the default.plymouth theme (bgrt) and plymouth.splash=bko picks
# only a theme the initrd has.  With SCREEN only.  two-step shows nothing
# without lock.png, entry.png and bullet.png, nor a spinner without its
# throbber frames, and falls back to bgrt without a word, so the build stops
# instead (and on the slim's two-step.so, label-pango.so and plymouthd, below).
plymouth_theme=usr/share/plymouth/themes/bko
if [[ -n $SCREEN ]]; then
    # No xattrs: the cpio carries none, and a build that isn't root can't write the
    # layer's trusted.overlay.* ones (unsquashfs then fails).
    unsquashfs -no-progress -no-xattrs -d "$work/layer-theme" "$LAYER_DIR/$LAYER.squashfs" "$plymouth_theme" \
        >"$work/unsquashfs.log" 2>&1 || { cat "$work/unsquashfs.log" >&2; die "can't take $plymouth_theme from the layer"; }
    for f in bko.plymouth lock.png entry.png bullet.png throbber-0001.png; do
        [[ -f $work/layer-theme/$plymouth_theme/$f && -s $work/layer-theme/$plymouth_theme/$f ]] ||
            die "the layer's $plymouth_theme has no $f: two-step would fall back to bgrt (an older layer?  See docs/design/plymouth.md, \"Make-img.sh's checks\")"
    done
    grep -qx 'ModuleName=two-step' "$work/layer-theme/$plymouth_theme/bko.plymouth" ||
        die "the layer's $plymouth_theme/bko.plymouth isn't a two-step theme"
    mkdir -p "$stage/${plymouth_theme%/*}"
    cp -R "$work/layer-theme/$plymouth_theme" "$stage/$plymouth_theme"
    find "$stage/$plymouth_theme" -type f -exec chmod 644 {} +
fi
# The splash watchdog (docs/design/plymouth.md, "Failure visibility"): a stuck
# plymouthd blocks PID 1 itself, so no systemd unit can end it.  The guard is
# stick/initrd's init-premount script, started right before plymouth's and left
# in the background, outside systemd, through the switch to the real root;
# it kills a plymouthd still running 240 s after the kernel's start, the RAM
# copy's last growth (copy_live_to's /run/backotter-toram-progress, above) or
# the switch to the real root, whichever is last.  The init runs only
# what scripts/init-premount/ORDER lists (mkinitramfs writes it), so the
# stock ORDER gets the watchdog's line first, before plymouth's: the init waits
# in plymouth's script for a plymouthd that freezes there.  With SCREEN only, as
# the theme: no other entry boots a splash.
watchdog=scripts/init-premount/backotter-splash-watchdog
if [[ -n $SCREEN ]]; then
    premount_order=$(one '*/scripts/init-premount/ORDER')
    [[ $(grep -cxF '/scripts/init-premount/plymouth "$@"' "$premount_order") -eq 1 ]] ||
        die "the slim's scripts/init-premount/ORDER doesn't run plymouth once, as mkinitramfs writes it: the splash watchdog's line goes before it (docs/design/plymouth.md, \"Failure visibility\")"
    mkdir -p "$stage/scripts/init-premount"
    cp -p "$premount_order" "$stage/scripts/init-premount/ORDER"
    {
        printf '%s\n' "/$watchdog \"\$@\"" '[ -e /conf/param.conf ] && . /conf/param.conf'
        cat "$premount_order"
    } >"$stage/scripts/init-premount/ORDER"
    install -m 755 "$(dirname "$0")/initrd/$watchdog" "$stage/$watchdog" ||
        die "stick/initrd has no $watchdog"
    # After the switch the initrd's programs are gone (run-init deletes them),
    # so the watchdog's loop runs on shell builtins alone.  It checks them at
    # boot and does nothing without them; here the build checks that this
    # initrd's busybox has them, run by the initrd's own loader and libraries.
    # A host of another architecture can't run it: then the boot's check is
    # the only one.
    wd_bb=$(one '*/usr/bin/busybox')
    wd_ld=$(one '*/usr/lib/*-linux-gnu/ld-linux*.so.*')
    case $arch/$(uname -m) in
        amd64/x86_64 | arm64/aarch64)
            wd_types=$("$wd_ld" --library-path "${wd_ld%/*}" "$wd_bb" sh -c \
                'for b in read kill echo trap; do type "$b"; done' 2>&1) ||
                die "the initrd's busybox doesn't run here: $wd_types"
            for b in read kill echo trap; do
                grep -qx "$b is a .*builtin" <<<"$wd_types" ||
                    die "the initrd's busybox sh has no $b builtin ($(grep "^$b " <<<"$wd_types" || echo "no answer")): its splash watchdog would do nothing after the switch to the real root (docs/design/plymouth.md, \"Failure visibility\")"
            done
            ;;
        *) echo "make-img.sh: can't run the $arch initrd's busybox on $(uname -m): the splash watchdog's builtins are left to its own check at boot" >&2 ;;
    esac
fi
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
# casper-helpers and uuid.conf twice: in the slim's initrd, and in the
# archive after it.  lsinitramfs can't list the result whole: its zstd stops
# at the bytes after the compressed archive (initramfs-tools 0.148, checked
# on Chopin 2026-12-05), so the appended archive is listed by cpio from its
# offset.
lsinitramfs "$SLIM/initrd" >"$work/initrd.slim.list" || die "lsinitramfs failed on $SLIM/initrd"
tail -c +$((extra_at + 1)) "$work/initrd" | cpio -t --quiet >"$work/initrd.extra.list" ||
    die "cpio can't list the appended archive"
for f in scripts/casper-helpers scripts/casper conf/uuid.conf; do
    n=$(grep -cx "$f" "$work/initrd.slim.list" || true)
    m=$(grep -cx "$f" "$work/initrd.extra.list" || true)
    [[ $n -eq 1 && $m -eq 1 ]] ||
        die "the new initrd has $f ${n:-0} time(s) in the slim's archive and ${m:-0} in the appended one, not once each"
done
grep -qx conf/conf.d/backotter-live-media.conf "$work/initrd.extra.list" ||
    die "the appended archive has no conf/conf.d/backotter-live-media.conf"
# A splash boot needs the slim's plymouth (docs/design/plymouth.md, "Make-img.sh's
# checks"): plymouthd, the two-step plugin and the pango label plugin two-step
# loads, in its own initrd (a slim from before plymouth has none of them).
if [[ -n $SCREEN ]]; then
    for f in two-step.so label-pango.so plymouthd; do
        grep -qE "(^|/)${f//./\\.}\$" "$work/initrd.slim.list" ||
            die "the slim's initrd has no $f, but the menu's screen entries boot a splash: a slim from before plymouth?  See docs/design/plymouth.md, \"Make-img.sh's checks\""
    done
    grep -qx "$plymouth_theme/bko.plymouth" "$work/initrd.extra.list" ||
        die "the appended archive has no $plymouth_theme/bko.plymouth"
    for f in scripts/init-premount/ORDER "$watchdog"; do
        grep -qx "$f" "$work/initrd.extra.list" || die "the appended archive has no $f"
    done
fi

# The medium's casper UUID: the stock ISO's one .disk/casper-uuid-* file,
# whatever casper's matches_uuid could find, gets this build's.
mapfile -t casper_uuids < <(xorriso -indev "$SOURCE_ISO" -find /.disk -name 'casper-uuid*' 2>/dev/null)
[[ ${#casper_uuids[@]} -eq 1 && ${casper_uuids[0]} == "'/.disk/casper-uuid-generic'" ]] ||
    die "$SOURCE_ISO has ${casper_uuids[*]:-no .disk/casper-uuid*}, not just /.disk/casper-uuid-generic: see docs/design/ro-boot.md, \"Two sticks\""
echo "$image_id" >"$work/casper-uuid"
# The ISO 9660's own UUID (its volume dates, which blkid and GRUB read as one)
# was the stock ISO's on every build.  casper skips a medium whose UUID it has
# tried (check_dev's $tried): an older stick booted beside a newer one found
# no live file system, and casper's search after live-media-timeout= would
# have shut the booted stick out the same way.  This build's own: the time,
# and two digits of the image_id.
vol_uuid=$(date -u +%Y%m%d%H%M%S)$(printf '%02d' $((16#${image_id:0:2} % 100)))
[[ $vol_uuid =~ ^[0-9]{16}$ ]] || die "can't make a volume UUID ($vol_uuid)"

# md5sum.txt lists every file in the ISO9660 file system: drop the removed
# ones, then set the lines for the replaced and added ones.
grep -vE '^[0-9a-f]{32}  \./(pool/|dists/|casper/install-sources\.yaml$|casper/'"$BASE"'\.manifest\.full$|casper/'"$BASE"'\.ubuntu-server)' \
    "$work/md5sum.txt.stock" >"$work/md5sum.txt"
declare -A files=(
    [./.disk/backotter.json]=$work/backotter.json
    [./.disk/casper-uuid-generic]=$work/casper-uuid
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
# GFX_CFG's designs, amd64 only: their theme files and pictures (checked above).
if [[ -n $GFX_CFG ]]; then
    while IFS= read -r f; do
        [[ $'\n'$GRUB_LEFT_OUT$'\n' != *$'\n'"$f"$'\n'* ]] || continue
        files[./boot/grub/themes/$f]=$themes_src/$f
    done < <(cd "$themes_src" && find . -type f \( -name '*.txt' -o -name '*.png' -o -name '*.jpg' \) | sed 's|^\./||')
fi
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
    -boot_image any gpt_disk_guid="$image_id" \
    -volume_date uuid "$vol_uuid" \
    -append_partition 2 "$esp_type" "$work/esp.img" \
    -append_partition "$CONFIG_PART" "$BASIC_DATA_GUID" "$work/config.img" 2>"$work/xorriso.log" ||
    { cat "$work/xorriso.log" >&2; die "xorriso failed"; }

# The result's EFI partition, its UEFI El Torito image too, must be ours, and
# its GPT disk GUID the image_id (xorriso takes the GUID's text form and
# writes it in GPT byte order; the partitions' GUIDs vary it minimally).
xorriso -indev "$OUT_IMG" -report_el_torito as_mkisofs -report_system_area plain >"$work/boot.out" 2>/dev/null ||
    die "xorriso can't report $OUT_IMG's boot setup"
read -r _ out_first out_last < <(esp_interval "$work/boot.out")
[[ -n $out_last ]] || die "can't tell where $OUT_IMG's EFI partition is"
dd if="$OUT_IMG" bs=512 skip="$out_first" count=$((out_last - out_first + 1)) status=none |
    cmp -s - "$work/esp.img" || die "$OUT_IMG's EFI partition isn't the one with boot/grub/grub.cfg"
guid=$(python3 -c 'import sys, uuid; print(uuid.UUID(sys.argv[1]).bytes_le.hex())' "$image_id")
grep -qE "^GPT disk GUID +: +$guid\$" "$work/boot.out" ||
    die "$OUT_IMG's GPT disk GUID isn't the image_id ($image_id): $(grep -E '^GPT disk GUID' "$work/boot.out")"
want="${vol_uuid:0:4}-${vol_uuid:4:2}-${vol_uuid:6:2}-${vol_uuid:8:2}-${vol_uuid:10:2}-${vol_uuid:12:2}-${vol_uuid:14:2}"
got=$(blkid -p -o value -s UUID "$OUT_IMG" 2>/dev/null || /sbin/blkid -p -o value -s UUID "$OUT_IMG" 2>/dev/null)
[[ $got == "$want" ]] || die "$OUT_IMG's ISO 9660 UUID is ${got:-unreadable}, not $want"

echo "Wrote $OUT_IMG ($(du -h "$OUT_IMG" | cut -f1)), image $image_id"
