#!/usr/bin/env bash
# Build BackOtter's own squashfs layer, stacked on the slimmed base layer from
# slim-base-layer.sh: casper/ubuntu-server-minimal.backotter.squashfs.
#
# Usage: sudo [BKO_BIN=DIR] [BKO_HOLT_BIN=DIR] [BKO_RESCUE_BIN=DIR] [BKO_ARCH=amd64|arm64] ./build-backotter-layer.sh SOURCE_ISO SLIM_DIR OUT_DIR
#        sudo [BKO_BIN=DIR] [BKO_HOLT_BIN=DIR] [BKO_RESCUE_BIN=DIR] ./build-backotter-layer.sh --refresh-from PARENT_IMG SOURCE_ISO SLIM_DIR OUT_DIR
#        [BKO_ARCH=amd64|arm64] ./build-backotter-layer.sh --settings
#
# --settings prints what BKO_ARCH changes (the bin directory, the machine, and
# mksquashfs's options: arm64's are plain xz, as slim-base-layer.sh's) and
# exits.  An arm64 layer is built on an arm64 host: the chroots run the base's
# own binaries (docs/design/arm64.md, A4).
#
# SOURCE_ISO must be the ISO SLIM_DIR was built from: the packages come from
# its pool/, which pins them to exactly the base layer's release.  The few the
# ISO lacks come from the network, each named below: from Ubuntu's archive (its
# release pocket, whose packages never change) and from apt.bcachefs.org.
# BackOtter's archivers, restic-bko and rustic-bko (both required, statically
# linked), come from BKO_BIN/linux/, as the other platforms' come from
# BKO_BIN/PLATFORM/ for make-img-bsd.sh; BKO_BIN defaults to
# ~/backotter-work/bko-bin in the home of the user who ran sudo.  bko-holt
# (static) comes from BKO_HOLT_BIN/linux/, by default ~/backotter-work/holt-bin
# there, as for make-img-bsd.sh.  BKO_ARCH=arm64 takes the three from the
# sets' linux-arm64/ instead (docs/design/arm64.md, A2: linux/ is amd64's;
# A4 builds the arm64 image); either way each must be an ELF of BKO_ARCH's
# machine, and so must the base's /usr/bin/dash.  bko-rescue (static, as
# bko-holt) comes from BKO_RESCUE_BIN/linux/ (linux-arm64/), by default
# rescue-bin beside BKO_HOLT_BIN (~/backotter-work/rescue-bin, written only by
# img-refresh-rescue.sh),
# with the same ELF-machine check.  Every image carries it, as bko-holt (the
# user, 2026-12-14; it is a tool on the image, not yet the console: that is
# docs/design/rescue-tui.md's RT13), so a layer without it is refused, for
# BKO_ARCH=arm64 too (build-holt.sh linux-arm64 with HOLT_CRATE=rescue on an
# arm64 host, then img-refresh-rescue.sh COMMIT linux-arm64, fill it).
# bko-mondo (static), which restores a Mondo Rescue backup with bko-holt
# (docs/design/mondo-unpack.md, "In the rescue image"), comes from beside
# bko-holt, BKO_HOLT_BIN/linux/ (linux-arm64/), where img-refresh-holt.sh puts
# the two together with their record, holt-mondo: "commit HEX", then each one's
# SHA-256 and its path in the image.  A layer without bko-mondo is refused, and
# so is one whose record isn't of that folder's COMMIT, or whose bko-holt or
# bko-mondo isn't the one in the record.  The image keeps the record, as it is,
# in /usr/lib/backotter/holt-mondo.
# OUT_DIR receives:
#   ubuntu-server-minimal.backotter.squashfs   the layer
#   ubuntu-server-minimal.backotter.manifest   package list of base + layer
#   ubuntu-server-minimal.backotter.size       unpacked size of the layer
#   ubuntu-server-minimal.backotter.holt-api.json   the layer's `bko-holt
#       --version --json`, run in the chroot, for the marker's dump_schemas
#       (make-img.sh then runs no binary of the layer, so an arm64 image can
#       be made on an amd64 host)
#   report.txt
#
# --refresh-from PARENT_IMG (docs/design/img-speed.md §4.1, D1): the layer is
# PARENT_IMG's own (a BackOtter image built from the same ISO and slim, C5:
# its provenance.json must say so, BKO_PARENT_PROVENANCE, by default the one
# beside PARENT_IMG, or above it for a test/ copy), unpacked as root (owners,
# xattrs and the overlay whiteouts kept), with only BackOtter's five binaries
# and the record of bko-holt and bko-mondo replaced (bko-rescue, which a parent
# from before 2026-12-14 lacks, added), and nothing from the network.  The binaries get the same checks
# as in a full build, by the same code, run in the image's root (the layer
# read-only on the base, as casper stacks them); the manifest is the parent's,
# and report.txt keeps the parent's package and module sections
# (BKO_PARENT_REPORT, by default layer-report.txt beside its provenance).
# img_inputs.py refresh-check then holds the images made from it to C2 and C3.
#
# The layer is the upper directory of an overlay mounted on SLIM_DIR/rootfs,
# so it holds only what differs from the base (deletions are overlay
# whiteouts, which squashfs keeps and casper's overlay honours).  It must
# always be rebuilt together with the base: installing packages writes the
# layer's own /var/lib/dpkg/status and /etc/passwd, which hide the base's,
# and so do depmod's module indexes.  Everything else is added as new files
# (drop-ins), never as edited copies of base files; those files live under
# stick/layer/ next to this script.
#
# What the layer does:
#   - adds wpasupplicant (Wi-Fi), efibootmgr, zfsutils-linux, openssh-server
#   - adds the mkfs tools a restore needs beyond the base's: dosfstools (EFI
#     system partitions), jfsutils, nilfs-tools, f2fs-tools, bcachefs-tools,
#     and a bcachefs kernel
#     module built by DKMS for the image's kernel.  The module isn't signed,
#     so it loads only with Secure Boot off.  Its build (compiler, kernel
#     headers, DKMS) happens in a throwaway overlay; only the module lands
#     in the layer.
#   - adds bzip2 and lzop, which bko-mondo runs for a Mondo backup packed with
#     them (xz is in the base)
#   - adds ping, nano, less, rsync and ifconfig, for whoever sits at the
#     console (the user, 2027-01-01), whose shell there is the base's bash with
#     its completion (stick/layer's bashrc); rsync's service stays off
#   - adds, for them too (the user, 2027-01-02): smartmontools, ddrescue,
#     cifs-utils and nfs-common, nvme-cli, ntfs-3g and exfatprogs, acl and attr,
#     psmisc and lsof, parted and hdparm.  Nothing of these runs until someone
#     types it: their services and two udev rules are off (TOOL_MASK_UNITS,
#     DISABLE_UNITS, MASK_RULES), and `mount -t ntfs` stays the kernel's
#     driver (tame_tools)
#   - adds restic-bko, rustic-bko, bko-holt, bko-mondo and bko-rescue in
#     /usr/local/bin
#   - swap in compressed RAM only: systemd-zram-generator's zram0, half of
#     RAM at most 8 GiB (docs/design/rescue-ram.md, R4); never a disk's
#   - tty1 and serial consoles run /usr/lib/backotter/console as root;
#     tty2-tty6 are root shells
#   - a PC whose graphics driver finds no display gets the picture turned on at
#     its HDMI, DVI and VGA ports (docs/design/plymouth.md, "No display found")
#   - DHCP on wired interfaces; nothing waits for the network at boot
#   - sshd installed but off, with no host keys in the image; remote access
#     is turned on from the console with a one-time password, or at boot if
#     the stick's config partition has SSH keys (add-ssh-key.sh)
#   - ZFS pools are never imported or mounted automatically
#   - nothing assembles, activates, scrubs, trims or clears on the machine at
#     boot (docs/design/ro-boot.md): udev's md, LVM and bcache rules are
#     masked by empty files in /etc/udev/rules.d (make-img.sh puts the same
#     files in the initrd), and so are hdparm's and NVMe over network's (which
#     the initrd doesn't have), e2scrub, fstrim, xfs_scrub, and the
#     services that delete firmware crash records and the hibernation variable
#   - the boot splash's theme, bko (docs/design/plymouth.md): stick/layer's
#     bko.plymouth and watermark.png, and every PNG of the base's spinner
#     theme (plymouth-theme-spinner, which the slim installs) but
#     emblem-warning.png, copied in; the build fails if the base has no
#     spinner theme, or lacks lock.png, entry.png, bullet.png or the throbber
#     frames, without which two-step silently shows no splash.  And
#     drop-ins that put plymouth-start's, plymouth-quit's and
#     plymouth-read-write's client calls under timeout(1), so a stuck daemon
#     leaves none of them failed; the daemon itself is killed at 240 s of
#     uptime by the initrd's splash watchdog (make-img.sh, stick/initrd),
#     since a stuck daemon blocks PID 1 and no unit could
#   - the base's /boot/initrd.img-KVER, not the packages' triggers' rebuild of
#     it, which the layer drops (keep_base_initrd; plymouth.md)
#   - cloud-init disabled; the ISO's package repository source removed
#     (make-img.sh drops pool/ and dists/), and so are the build's own
#     sources for Ubuntu's archive and apt.bcachefs.org
#
# Needs: Linux, root, squashfs-tools 4.6 or later, and HTTP(S) access to
# archive.ubuntu.com and apt.bcachefs.org.

set -euo pipefail

LAYER=ubuntu-server-minimal.backotter
# From the ISO's pool.
PACKAGES=(wpasupplicant efibootmgr zfsutils-linux openssh-server jfsutils)
# From Ubuntu's archive, release pocket, main and universe: only these may
# come from there (apt preferences pin everything else away).
ARCHIVE=http://archive.ubuntu.com/ubuntu/
# systemd-zram-generator (universe): compressed swap in RAM, zram0
# (docs/design/rescue-ram.md, R4; its config is stick/layer's).
# bzip2 (main) and lzop (universe): bko-mondo's unpackers.
ARCHIVE_PACKAGES=(dosfstools nilfs-tools f2fs-tools systemd-zram-generator bzip2 lzop)
# For whoever sits at the console, and for nothing of BackOtter's own (the user,
# 2027-01-01 and 2027-01-02; docs/design/rescue-tui.md, "More tools"): ping, nano,
# less, rsync and ifconfig, which the minimal server lacks; smartctl; ddrescue
# (gddrescue is GNU's); SMB and NFS shares; nvme; NTFS and exFAT; ACLs and extended
# attributes; killall, fuser, pstree and lsof; parted and hdparm.
TOOL_PACKAGES=(iputils-ping nano less rsync net-tools smartmontools gddrescue cifs-utils nfs-common
    nvme-cli ntfs-3g exfatprogs acl attr psmisc lsof parted hdparm)
ARCHIVE_PACKAGES+=("${TOOL_PACKAGES[@]}")
# What those need and the base may lack.  These may come from the archive too, or apt's
# pin keeps them away and the install stops; apt itself picks the ones it needs.  Not
# every name is in both releases: libntfs-3g90 is 26.10's (amd64), libntfs-3g89t64
# 26.04's (arm64), whose base also lacks libwrap0 and fuse3.
TOOL_NEEDS=(keyutils libevent-core-2.1-7t64 liblsof0 libnfsidmap1 libntfs-3g90 libntfs-3g89t64
    libnvme1t64 libparted2t64 libtalloc2 libwbclient0 rpcbind uuid-runtime libwrap0 fuse3 libfuse3-4)
# The release's -updates and -security pockets, whatever they have newer than
# the above: the base is up to date with them (slim-base-layer.sh), so the
# layer must be too.  Through another host of Ubuntu's, which serves the same
# archive, so that apt's preferences can tell it from the release pocket.
UPDATES=http://security.ubuntu.com/ubuntu/
# bcachefs, from its own repository: the tools into the layer, and the DKMS
# source of the same version to build the module from.  Pinned to the version
# boot-tested; the repository keeps only its latest, so a new release there
# fails the build until this is bumped (1.39.7 -> 1.40.1 on 2026-12-14, when
# 1.39.7 was gone).  Since 1.40, bcachefs-tools also needs the repository's
# bcachefs-archive-keyring of the same version (a keyring file, inert on the
# image, which has no apt.bcachefs.org source), and no longer libsodium.  The
# keyring is pinned beside the tools: unpinned, apt takes the newest one and
# can't satisfy the tools' "= VERSION" (2026-12-16, keyring 1.40.2 beside
# 1.40.1).  Its postinst only repoints /etc/apt/sources.list.d/
# apt.bcachefs.org.sources, which the build never has (its sources live under
# /tmp), so it does nothing here.  The pin adds no new way to fail: the
# keyring is built from the tools' own source package, so the repository
# should drop a version's keyring only with its tools and DKMS source, and
# then the build stops until this is bumped, as above.
# apt.bcachefs.org builds for some Debian and Ubuntu releases, by codename,
# and the Ubuntu release takes the one built against its libraries.  26.10
# (stonking) has none of its own (checked 2026-12-14): Debian forky's is the
# same 1.40.1, with the same dependencies as resolute's (in 1.39.7, forky's
# was linked against libsodium26 as stonking is, and resolute's and
# questing's wanted libsodium23, which stonking no longer has).
# RELEASE=DIST words, not an associative array: --settings runs under the
# Mac's bash 3.2 too (testvm/test2/tests/test_arm64_image.py).
BCACHEFS_DIST=(resolute=resolute stonking=forky)
BCACHEFS_REPO=""                             # https://apt.bcachefs.org/DIST/, once the release is known
BCACHEFS_SUITE=bcachefs-tools-release
BCACHEFS_KEY=keys/apt.bcachefs.org.asc       # from https://apt.bcachefs.org/apt.bcachefs.org.asc
BCACHEFS_KEY_FPR=64DA57BD19CDE340D3B2DA48F7578FFBB284AA61
BCACHEFS_VERSION=1.40.1
BCACHEFS_DEB_VERSION=1:$BCACHEFS_VERSION
# The stick must never import or mount the pools of the machine it rescues on
# its own; BackOtter imports them explicitly when restoring.
MASK_UNITS=(
    zfs-import-cache.service zfs-import-scan.service zfs-mount.service
    zfs-share.service zfs-zed.service
    systemd-networkd-wait-online.service   # nothing on the stick needs network-online
    # Nor touch its disks unasked (docs/design/ro-boot.md): e2scrub_reap
    # lvremoves leftover e2scrub snapshots in its VGs at boot, and the timers
    # snapshot, trim or repair whatever is mounted.
    e2scrub_reap.service e2scrub_all.timer fstrim.timer xfs_scrub_all.timer
    # Nor its NVRAM: pstore moves the firmware's crash records to the stick's
    # RAM and deletes them, and hibernate-clear deletes HibernateLocation, so a
    # hibernated system would no longer find its image.
    systemd-pstore.service systemd-hibernate-clear.service
    # Nor its hardware clock (RTC_DIRECTIVES): timesyncd has no setting that
    # keeps the kernel from copying the clock to the RTC once it syncs.
    systemd-timesyncd.service
)
# Nor may the console's tools run anything on their own: smartd on the machine's disks
# (it has ConditionVirtualization=no, so no test in QEMU would ever show it running), nor
# NVMe disks attached over the network or Fibre Channel.
TOOL_MASK_UNITS=(smartmontools.service nvmf-autoconnect.service nvmefc-boot-connections.service
    nvmf-connect-nbft.service)
MASK_UNITS+=("${TOOL_MASK_UNITS[@]}")
# The machine's hardware clock (docs/design/ro-boot.md, "The RTC"): the stick
# never sets it.  chrony's rtcsync (Ubuntu's chrony.conf has it) tells the
# kernel the clock is synced, and the kernel then copies the system time to
# the RTC every 11 minutes, in UTC: a machine whose RTC keeps local time (one
# that also boots Windows) comes back with its clock off by its time zone.
# chrony keeps NTP for the stick's own clock; no_rtc_sync comments these out
# of every file in /etc/chrony (rtcfile and rtcautotrim write the RTC too).
# chrony's directives are case-insensitive.
RTC_DIRECTIVES='rtcsync|rtcfile|rtcautotrim'
# udev rules masked by stick/layer's empty files of the same name (see them).
MASK_RULES=(64-md-raid-assembly.rules 69-lvm.rules 69-bcache.rules 85-hdparm.rules 70-nvmf-autoconnect.rules)
# remote-access and key-access start ssh.service; rsync is here as a command.
# rpcbind (port 111, open to the network), nfs-client.target and uuidd are off
# but not masked: an NFS 3 mount with locks starts rpcbind when it needs it.
DISABLE_UNITS=(ssh.service ssh.socket rsync.service rpcbind.socket rpcbind.service nfs-client.target
    uuidd.socket uuidd.service)
ENABLE_UNITS=(backotter-key-access.service)
# The boot splash's theme (docs/design/plymouth.md, "Where everything goes"):
# bko.plymouth and watermark.png are stick/layer's; the rest is copied from
# the base's spinner theme at build time (plymouth_theme).
SPINNER_THEME=usr/share/plymouth/themes/spinner
BKO_THEME=usr/share/plymouth/themes/bko
# The only base files the layer may hide (as overlay whiteouts).
ALLOWED_WHITEOUTS=(/etc/apt/sources.list.d/cdrom.sources)
# Same settings as slim-base-layer.sh; see the comment there.
MKSQUASHFS_OPTS=(-comp xz -Xbcj x86 -b 1M -Xdict-size 1M -noappend -no-progress)
# arm64's, as slim-base-layer.sh's: plain xz (no BCJ filter).
MKSQUASHFS_OPTS_ARM64=(-comp xz -b 1M -Xdict-size 1M -noappend -no-progress)

ARCHIVERS=(restic-bko rustic-bko)

here=$(dirname "$(realpath "$0")")
die() { echo "build-backotter-layer: $*" >&2; exit 1; }
# Under sudo, $HOME is root's: the default is the invoking user's.
BKO_BIN=${BKO_BIN:-$(getent passwd "${SUDO_USER:-root}" | cut -d: -f6)/backotter-work/bko-bin}
BKO_HOLT_BIN=${BKO_HOLT_BIN:-$(getent passwd "${SUDO_USER:-root}" | cut -d: -f6)/backotter-work/holt-bin}
# (Beside holt-bin by default: ~/backotter-work/rescue-bin when holt-bin is the default.)
BKO_RESCUE_BIN=${BKO_RESCUE_BIN:-$(dirname "$BKO_HOLT_BIN")/rescue-bin}
# The bin directory of BKO_ARCH, its ELF e_machine (bytes 18-19, little-endian),
# and the kernel's name for it (uname -m), which DKMS's build paths use.
case ${BKO_ARCH:=amd64} in
    amd64) BIN_OS=linux ELF_MACHINE=3e00 KERNEL_MACHINE=x86_64 ;;
    arm64) BIN_OS=linux-arm64 ELF_MACHINE=b700 KERNEL_MACHINE=aarch64
           MKSQUASHFS_OPTS=("${MKSQUASHFS_OPTS_ARM64[@]}") ;;
    *) die "BKO_ARCH: amd64 or arm64, not $BKO_ARCH" ;;
esac
elf_machine() { od -An -tx1 -j18 -N2 "$1" 2>/dev/null | tr -d ' \n'; }

# --settings: what BKO_ARCH changes, and nothing else (no root needed).
if [[ ${1:-} == --settings ]]; then
    declare -p BKO_ARCH BIN_OS ELF_MACHINE KERNEL_MACHINE MKSQUASHFS_OPTS
    exit 0
fi
REFRESH_FROM=""
if [[ ${1:-} == --refresh-from ]]; then
    [[ $# -eq 5 ]] || die "usage: $0 --refresh-from PARENT_IMG SOURCE_ISO SLIM_DIR OUT_DIR"
    [[ -f $2 ]] || die "no such parent image: $2"
    [[ $BKO_ARCH == amd64 ]] || die "--refresh-from: amd64 only (BKO_ARCH=$BKO_ARCH)"
    REFRESH_FROM=$(realpath "$2")
    shift 2
fi
[[ $# -eq 3 ]] || die "usage: $0 SOURCE_ISO SLIM_DIR OUT_DIR"
SOURCE_ISO=$(realpath "$1")
SLIM=$(realpath "$2")
OUT=$3
[[ $EUID -eq 0 ]] || die "must run as root"
[[ -f $SOURCE_ISO ]] || die "no such ISO: $SOURCE_ISO"
[[ -d $SLIM/rootfs ]] || die "$SLIM has no rootfs/ (run slim-base-layer.sh first)"
# A full build needs the base's spinner theme (plymouth_theme): refused here,
# not after the apt install and the DKMS build.  (plymouth_theme checks again.)
[[ -n $REFRESH_FROM || -d $SLIM/rootfs/$SPINNER_THEME ]] ||
    die "the base has no $SPINNER_THEME: build the slim with plymouth (slim-base-layer.sh; docs/design/plymouth.md, PL3)"
[[ -d $here/layer ]] || die "missing $here/layer"
[[ -f $here/$BCACHEFS_KEY ]] || die "missing $here/$BCACHEFS_KEY"
for c in mksquashfs findmnt mountpoint; do
    command -v "$c" >/dev/null || die "missing $c"
done
# The five binaries, for a full build and a refresh alike: each there, and an
# ELF of BKO_ARCH's machine (that each is static shows when it runs in the
# image's root, check_bins_run).  Checked before anything is made, so a
# missing one (no rescue-bin set yet, say) refuses the build at once, and so
# does a bko-holt or bko-mondo that isn't the one of their record (MONDO_COMMIT is
# both's commit).
check_bin_files() {
    local f d s
    for f in "${ARCHIVERS[@]/#/$BKO_BIN/$BIN_OS/}" "$BKO_HOLT_BIN/$BIN_OS/bko-holt"; do
        [[ -x $f ]] || die "no $f"
        [[ $(elf_machine "$f") == "$ELF_MACHINE" ]] || die "$f is no $BKO_ARCH binary (BKO_ARCH=$BKO_ARCH)"
    done
    f=$BKO_RESCUE_BIN/$BIN_OS/bko-rescue
    # (-f, as img-one.sh's bko-bin.sha256 and img_inputs.py take it: there is there, its mode
    # aside; install_bins gives it 755, and the ELF check or --version fails a bad one loudly)
    [[ -f $f ]] || die "no $f: every image carries bko-rescue (fill rescue-bin with stick/img-refresh-rescue.sh COMMIT $BIN_OS from build-holt.sh's HOLT_CRATE=rescue build)"
    [[ $(elf_machine "$f") == "$ELF_MACHINE" ]] || die "$f is no $BKO_ARCH binary (BKO_ARCH=$BKO_ARCH)"
    d=$BKO_HOLT_BIN/$BIN_OS f=$BKO_HOLT_BIN/$BIN_OS/bko-mondo
    [[ -f $f && -f $d/holt-mondo ]] || die "no $f with its record, holt-mondo: the Linux image carries bko-mondo (stick/img-refresh-holt.sh COMMIT CODE $BIN_OS puts it there, from build-holt.sh's HOLT_CRATE=mondo build)"
    [[ $(elf_machine "$f") == "$ELF_MACHINE" ]] || die "$f is no $BKO_ARCH binary (BKO_ARCH=$BKO_ARCH)"
    MONDO_COMMIT=$(head -n 1 "$d/COMMIT" 2>/dev/null) && [[ $MONDO_COMMIT =~ ^[0-9a-f]{40}$ ]] ||
        die "$d has no COMMIT (a refresh cut short): rerun stick/img-refresh-holt.sh"
    s=$(awk '$1 == "commit" { print $2; exit }' "$d/holt-mondo")
    [[ $s == "$MONDO_COMMIT" ]] || die "$d/holt-mondo is of commit ${s:-none}, COMMIT beside it says $MONDO_COMMIT: bko-holt and bko-mondo go into an image from one commit only (stick/img-refresh-holt.sh)"
    for f in bko-holt bko-mondo; do
        grep -qxF "$(sha256sum <"$d/$f" | cut -d' ' -f1)  /usr/local/bin/$f" "$d/holt-mondo" ||
            die "$d/$f is not the one in the record of that commit, $d/holt-mondo: rerun stick/img-refresh-holt.sh"
    done
    [[ $(holt_mondo "$d") == "$(cat "$d/holt-mondo")" ]] || die "$d/holt-mondo isn't the record of bko-holt and bko-mondo alone: rerun stick/img-refresh-holt.sh"
}
# holt_mondo DIR: the record of the bko-holt and bko-mondo in DIR, of MONDO_COMMIT
# (img-refresh-holt.sh, img-xcopy.sh and img_inputs.py write or read the same text).
holt_mondo() {
    local a
    echo "commit $MONDO_COMMIT"
    for a in bko-holt bko-mondo; do
        echo "$(sha256sum <"$1/$a" | cut -d' ' -f1)  /usr/local/bin/$a"
    done
}
check_bin_files
[[ ! -f $SLIM/rootfs/usr/bin/dash || $(elf_machine "$SLIM/rootfs/usr/bin/dash") == "$ELF_MACHINE" ]] ||
    die "$SLIM's base is not $BKO_ARCH's (its /usr/bin/dash: BKO_ARCH=$BKO_ARCH)"
# The image's one kernel, which the bcachefs module is built for (in a chroot
# uname -r is the build host's).
kernels=("$SLIM"/rootfs/lib/modules/*/)
[[ ${#kernels[@]} -eq 1 && -d ${kernels[0]} ]] || die "the base must have exactly one kernel in /lib/modules"
KVER=$(basename "${kernels[0]}")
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
# remove_old_out: an OUT_DIR an earlier run of this script made goes, and
# nothing else.  A run that died can leave its chroots' binds in it, the
# build host's own /dev among them (cleanup says so): with one mounted it is
# refused, and the rm never leaves OUT_DIR's file system either way, so it
# can't unlink the host's device nodes.
remove_old_out() {
    local left
    [[ -e $OUT ]] || return 0
    [[ -e $OUT/.build-backotter-layer ]] || die "$OUT exists and was not made by this script"
    left=$(mounts_under "$(realpath "$OUT")") || die "can't list the mounts (findmnt failed)"
    [[ -z $left ]] ||
        die "$OUT still has mounts from an earlier run; unmount them first, innermost first:"$'\n'"$left"
    rm -rf --one-file-system "$OUT"
}
remove_old_out
mkdir -p "$OUT"
touch "$OUT/.build-backotter-layer"
OUT=$(realpath "$OUT")
REPORT=$OUT/report.txt
: >"$REPORT"
log() { echo "$*" | tee -a "$REPORT"; }

work=$OUT/work
upper=$work/upper
root=$work/merged

mounts=()
# cleanup (on any exit before the end): unmount what is still mounted,
# innermost first, each with a few tries (a chroot's /dev stays busy for a
# moment after its last process, as unmount_from says), then lazily as the
# last resort; then say what is still mounted in OUT_DIR, if anything, so
# that it is no surprise when the next run refuses it.  Status 1 then.
cleanup() {
    local k m n idx=("${!mounts[@]}") left
    for ((k = ${#idx[@]} - 1; k >= 0; k--)); do
        m=${mounts[idx[k]]}
        n=0
        while mountpoint -q -- "$m" && ((n++ < 5)); do
            umount -- "$m" 2>/dev/null || sleep 1
        done
        if mountpoint -q -- "$m"; then
            echo "build-backotter-layer: $m is still busy: unmounting it lazily" >&2
            umount -l -- "$m" || true
        fi
    done
    mounts=()
    if ! left=$(mounts_under "$OUT"); then
        echo "build-backotter-layer: can't list the mounts left in $OUT (findmnt failed): check by hand" >&2
        return 1
    fi
    if [[ -n $left ]]; then
        echo "build-backotter-layer: still mounted in $OUT (unmount them by hand before the next run with it):" >&2
        sed 's/^/  /' <<<"$left" >&2
        return 1
    fi
}
trap cleanup EXIT
mount_on() { mount "$@"; mounts+=("${!#}"); }
# unmount_from N: unmount mounts[N] and everything mounted after it.  Right
# after the module build, the build root's /dev has been busy for a moment
# (with nothing left running in the chroot), so each gets a few tries.
unmount_from() {
    local i n
    for ((i = ${#mounts[@]} - 1; i >= $1; i--)); do
        n=0
        until umount "${mounts[i]}" 2>/dev/null; do
            ((++n < 10)) || die "can't unmount ${mounts[i]}"
            echo "build-backotter-layer: ${mounts[i]} is busy, trying again" >&2
            sleep 1
        done
        unset 'mounts[i]'
    done
}
# chroot_api ROOT: the host's /proc, /sys and /dev in ROOT, and a tmpfs on its
# /run holding the host's resolver configuration, for apt's downloads (the
# base's /etc/resolv.conf points there).  Whatever package scripts leave in
# /run stays out of the layer, as it would at boot.  The binds are private:
# a bind of the host's (shared) /dev would join its peer group, and the next
# chroot's /dev/pts would show up in it too, and on the host's /dev/pts.
chroot_api() {
    local m
    for m in proc sys dev dev/pts; do
        mount_on --bind "/$m" "$1/$m"
        mount --make-private "$1/$m"
    done
    mount_on -t tmpfs tmpfs "$1/run"
    mkdir -p "$1/run/systemd/resolve"
    cp -L /etc/resolv.conf "$1/run/systemd/resolve/stub-resolv.conf"
}
# rtc_lines ROOT: the lines of ROOT's chrony configuration that would have
# the RTC set (RTC_DIRECTIVES), as FILE:LINE:TEXT; none when it has no chrony.
rtc_lines() {
    local f files
    [[ -d $1/etc/chrony ]] || return 0
    mapfile -d '' -t files < <(find "$1/etc/chrony" -type f -print0 | sort -z)
    for f in "${files[@]}"; do
        awk -v f="${f#"$1"}" -v re="^[[:space:]]*($RTC_DIRECTIVES)([[:space:]]|\$)" \
            'tolower($0) ~ re { print f ":" FNR ":" $0 }' "$f"
    done
}
# no_rtc_sync ROOT: RTC_DIRECTIVES commented out of ROOT's chrony
# configuration, each with a note (each file rewritten in place: its owner and
# mode stay).  Refused when chrony.conf reads settings from outside
# /etc/chrony (an include or confdir elsewhere), or /etc/chrony holds a
# symbolic link: neither is looked at here.
no_rtc_sync() {
    local f files out n=0
    if [[ ! -f $1/etc/chrony/chrony.conf ]]; then
        log ""
        log "== RTC: no chrony.conf; systemd-timesyncd masked"
        return 0
    fi
    out=$(find "$1/etc/chrony" -type l)
    [[ -z $out ]] || die "/etc/chrony holds symbolic links, which no_rtc_sync doesn't follow:"$'\n'"$out"
    out=$(awk 'tolower($1) ~ /^(include|confdir)$/ { for (i = 2; i <= NF; i++) if ($i !~ /^\/etc\/chrony\//) print $i }' \
        "$1/etc/chrony/chrony.conf") || die "can't read $1/etc/chrony/chrony.conf"
    [[ -z $out ]] || die "chrony.conf reads settings from outside /etc/chrony (${out//$'\n'/ }): no_rtc_sync doesn't look there"
    mapfile -d '' -t files < <(find "$1/etc/chrony" -type f -print0 | sort -z)
    for f in "${files[@]}"; do
        [[ -n $(awk -v re="^[[:space:]]*($RTC_DIRECTIVES)([[:space:]]|\$)" 'tolower($0) ~ re { print; exit }' "$f") ]] ||
            continue
        awk -v re="^[[:space:]]*($RTC_DIRECTIVES)([[:space:]]|\$)" \
            'tolower($0) ~ re { print "# BackOtter: the stick never sets the machine'"'"'s RTC (docs/design/ro-boot.md)"; print "#" $0; next }
             { print }' "$f" >"$f.bko-rtc" &&
            cat "$f.bko-rtc" >"$f" && rm -f "$f.bko-rtc" || die "can't rewrite $f"
        n=$((n + 1))
    done
    out=$(rtc_lines "$1")
    [[ -z $out ]] || die "chrony would still set the RTC:"$'\n'"$out"
    log ""
    log "== RTC: chrony keeps NTP, with no ${RTC_DIRECTIVES//|/, } ($n file(s) changed); systemd-timesyncd masked"
}
# write_source DIR NAME URI SUITES KEY [COMPONENTS]: a deb822 apt source, for
# component main unless COMPONENTS says otherwise.
write_source() {
    printf 'Types: deb\nURIs: %s\nSuites: %s\nComponents: %s\nSigned-By: %s\n' \
        "$3" "$4" "${6:-main}" "$5" >"$1/$2.sources"
}
# The host part of a URI: what an apt preference's "Pin: origin" matches.
uri_host() { local h=${1#*://}; echo "${h%%/*}"; }
in_root() { chroot "$root" "$@"; }

# --- The console's tools (TOOL_PACKAGES) ---------------------------------------------
# tame_tools: what their packages bring that would act by itself, or change a
# mount of BackOtter's own, goes from $root (all files of the layer's own, so no
# whiteouts).  A file that is no longer there stops the build: look at it again.
# dpkg is told too, as a running stick can upgrade a package: what to leave out is
# stick/layer's 50-backotter-tools, and the modes are overrides in dpkg's own list.
#   - ntfs-3g's mount helpers: mount(8) runs /usr/sbin/mount.TYPE when there is
#     one, so bko-store's read-only look at an NTFS, and bko-holt's mount of one,
#     would go through FUSE and not the kernel's driver.  `ntfs-3g DEV DIR` works,
#     and so does the type fuse.ntfs-3g, by the base's mount.fuse3.
#   - hdparm's sleep hook, which sends the disks their settings as its udev rule does.
#   - setuid root, as only root uses them here (fusermount3 is the layer's own on
#     arm64, which has no fuse3 in its base; amd64's base file stays as it is).
#   - the NVMe host's names, which nvme-cli's postinst makes: from the build
#     host's hardware UUID, and every stick would have the same.
tool_excludes() { sed -n 's/^path-exclude=//p' "$root/etc/dpkg/dpkg.cfg.d/50-backotter-tools"; }
tame_tools() {
    local f files plain=(/usr/bin/ntfs-3g /usr/sbin/mount.nfs /usr/sbin/mount.cifs)
    files=$(tool_excludes) || die "no list of the files that dpkg leaves out"
    while IFS= read -r f; do rm "$root$f"; done <<<"$files"
    [[ ! -f $upper/usr/bin/fusermount3 ]] || plain+=(/usr/bin/fusermount3)
    for f in "${plain[@]}"; do in_root dpkg-statoverride --update --add root root 755 "$f"; done
    rm -f "$root"/etc/nvme/host{nqn,id}
}
# check_tools: each of them runs, and nothing of theirs acts by itself.
check_tools() {
    local c f files needs
    for c in "bash --version" "nano --version" "rsync --version" "less --version" "ping -V" "ifconfig lo" \
             "smartctl --version" "ddrescue --version" "mount.cifs -V" "mount.nfs -V" "nvme version" \
             "ntfs-3g --version" "mkntfs --version" "getfacl --version" "setfacl --version" \
             "getfattr --version" "setfattr --version" "killall --version" "pstree --version" "fuser -V" \
             "lsof -v" "parted --version" "hdparm -V"; do
        # shellcheck disable=SC2086
        in_root $c >/dev/null 2>&1 </dev/null || die "$c fails in the image"
    done
    # (exfatprogs' -V gives 1, or 16: so a file system in a file, made and checked.)
    in_root sh -c 'truncate -s 8M /run/exfat && mkfs.exfat /run/exfat && fsck.exfat -n /run/exfat && rm /run/exfat' \
        >/dev/null 2>&1 || die "mkfs.exfat or fsck.exfat fails in the image"
    # (Status 1 when one of TOOL_NEEDS isn't there, as is usual.)
    mapfile -t needs < <(in_root dpkg-query -W -f '${Package}\n' "${TOOL_NEEDS[@]}" 2>/dev/null)
    files=$(in_root dpkg -L "${TOOL_PACKAGES[@]}" "${needs[@]}") || die "can't list the files of the console's tools"
    while IFS= read -r f; do
        case $f in
            */systemd/system/*.wants/* | */systemd/system/*.requires/*) die "a package starts a unit at boot by itself: $f" ;;
            */systemd/system/*/*) ;;
            */systemd/system/*.*)
                [[ $(in_root systemctl is-enabled "${f##*/}" 2>/dev/null </dev/null || true) != enabled* ]] ||
                    die "${f##*/} is enabled: the console's tools start nothing at boot (TOOL_MASK_UNITS, DISABLE_UNITS)" ;;
            */systemd/system-sleep/* | */systemd/system-shutdown/*)
                [[ ! -e $root$f ]] || die "$f would run by itself (tame_tools)" ;;
            */udev/rules.d/*.rules)
                # The harmless ones; any other must be masked (a renamed hdparm rule, say).
                case ${f##*/} in
                    65-persistent-net-nbft.rules | 70-nvmf-keys.rules | 71-nvmf-*.rules | 99-nfs.rules) ;;
                    *) [[ " ${MASK_RULES[*]} " == *" ${f##*/} "* ]] || die "$f is new: see what it does, then mask it (MASK_RULES) or name it here" ;;
                esac ;;
            */sbin/mount.cifs | */sbin/mount.smb3 | */sbin/mount.nfs | */sbin/mount.nfs4 | */sbin/mount.fuse | */sbin/mount.fuse3) ;;
            */sbin/mount.* | */bin/mount.*)
                [[ ! -e $root$f && ! -L $root$f ]] || die "$f would change what mount does with that type (tame_tools)" ;;
        esac
        [[ -L $upper$f || ! -f $upper$f || ( ! -u $upper$f && ! -g $upper$f ) ]] || die "setuid or setgid: $f"
    done <<<"$files"
    # dpkg leaves a file out only by the very name that the package has.
    while IFS= read -r f; do
        grep -qxF -- "$f" <<<"$files" || die "no package has the file $f (50-backotter-tools)"
    done < <(tool_excludes)
    for f in "$root"/etc/nvme/host{nqn,id}; do
        [[ ! -e $f ]] || die "${f#"$root"} is the build host's: every stick would have it"
    done
}

# --- What a full build and a refresh share -------------------------------------------
# install_bins DIR: the five binaries into DIR/usr/local/bin, as root, mode 755
# (bko-rescue new to a refreshed parent that had none gets the same), and the
# set's record of the commit that bko-holt and bko-mondo are of, with their sums.
HOLT_MONDO=usr/lib/backotter/holt-mondo
install_bins() {
    local a
    for a in "${ARCHIVERS[@]}"; do
        install -D -o root -g root -m 755 "$BKO_BIN/$BIN_OS/$a" "$1/usr/local/bin/$a"
    done
    install -D -o root -g root -m 755 "$BKO_HOLT_BIN/$BIN_OS/bko-holt" "$1/usr/local/bin/bko-holt"
    install -D -o root -g root -m 755 "$BKO_RESCUE_BIN/$BIN_OS/bko-rescue" "$1/usr/local/bin/bko-rescue"
    install -D -o root -g root -m 755 "$BKO_HOLT_BIN/$BIN_OS/bko-mondo" "$1/usr/local/bin/bko-mondo"
    install -D -o root -g root -m 644 "$BKO_HOLT_BIN/$BIN_OS/holt-mondo" "$1/$HOLT_MONDO"
}
# Run in the image's root: a binary that needs the build host's libraries
# (not static after all) fails here, not on a stick.
check_bins_run() {
    local a mondo_v
    restic_v=$(in_root restic-bko version | head -n 1) && [[ $restic_v == *backotter* ]] ||
        die "restic-bko isn't BackOtter's restic: $restic_v"
    rustic_v=$(in_root rustic-bko --version) && [[ $rustic_v == *backotter* ]] ||
        die "rustic-bko isn't BackOtter's rustic: $rustic_v"
    holt_v=$(in_root bko-holt --version) && [[ $holt_v == "bko-holt "[0-9]* ]] ||
        die "bko-holt --version says: $holt_v"
    rescue_v=$(in_root bko-rescue --version) && [[ $rescue_v == "bko-rescue "[0-9]* ]] ||
        die "bko-rescue --version says: $rescue_v"
    mondo_v=$(in_root bko-mondo --version) && [[ $mondo_v == "bko-mondo "[0-9]* ]] ||
        die "bko-mondo --version says: $mondo_v"
    # The image's two are the set's (each checked as it lay there) and the record's.
    [[ $(holt_mondo "$root/usr/local/bin") == "$(cat "$root/$HOLT_MONDO")" ]] ||
        die "/$HOLT_MONDO isn't of the image's bko-holt and bko-mondo"
    for a in bko-holt bko-mondo; do
        cmp -s "$BKO_HOLT_BIN/$BIN_OS/$a" "$root/usr/local/bin/$a" || die "$BKO_HOLT_BIN/$BIN_OS/$a changed during the build"
    done
    [[ $(head -n 1 "$BKO_HOLT_BIN/$BIN_OS/COMMIT") == "$MONDO_COMMIT" ]] || die "$BKO_HOLT_BIN/$BIN_OS/COMMIT changed during the build"
    # bko-mondo's unpackers, where it looks for them first and with its -dc.
    for a in bzip2 lzop; do
        [[ $(in_root sh -c "echo backotter | /usr/bin/$a -c | /usr/bin/$a -dc") == backotter ]] ||
            die "the image's /usr/bin/$a is missing, or doesn't pack and unpack: a Mondo backup may need it"
    done
    # (A refresh cuts its parent's report at a line that begins "== Archivers".)
    log ""
    log "== Archivers, bko-holt, bko-mondo and bko-rescue"
    log "  $restic_v"
    log "  $rustic_v"
    log "  $holt_v"
    log "  $mondo_v, of bko-holt's commit ${MONDO_COMMIT:0:12}"
    log "  $rescue_v"
}
# The dump schemas the layer's bko-holt load reads, in its own words, for the
# marker's dump_schemas (holt-json.md's open question 11).  Run here, on a
# host of the layer's architecture, so make-img.sh needn't run it.
holt_api() {
    in_root bko-holt --version --json >"$OUT/$LAYER.holt-api.json" &&
        grep -q '"dump_schemas":\[' "$OUT/$LAYER.holt-api.json" ||
        die "the layer's bko-holt names no dump_schemas in --version --json: refresh holt-bin (img-refresh-holt.sh) to a bko-holt at or after ae051fb"
    # And it fetches kept LUKS2 headers (open question 12): marker.py refuses a
    # bko-holt without that feature too, this only sooner.
    grep -q '"features":\[[^]]*"luks_headers"' "$OUT/$LAYER.holt-api.json" ||
        die "the layer's bko-holt lists no luks_headers in its features: refresh holt-bin (img-refresh-holt.sh) to a bko-holt at or after 3100b25"
    # And it reads a snapshot's own layout, and leaves system.json out of the
    # restore (open question 15).
    grep -q '"features":\[[^]]*"snapshot_layout"' "$OUT/$LAYER.holt-api.json" ||
        die "the layer's bko-holt lists no snapshot_layout in its features: refresh holt-bin (img-refresh-holt.sh) to a bko-holt at or after 134286f"
    # And it refuses the disk of a backup that bko-store mounted through a
    # loop device.
    grep -q '"features":\[[^]]*"loop_mounts"' "$OUT/$LAYER.holt-api.json" ||
        die "the layer's bko-holt lists no loop_mounts in its features: refresh holt-bin (img-refresh-holt.sh) to a bko-holt of this stick/'s version"
}
# plymouth_theme ROOT: the bko theme's PNGs into ROOT/$BKO_THEME, which
# stick/layer's files are in already, from the base's spinner theme
# (ROOT/$SPINNER_THEME: the slim's plymouth-theme-spinner).  Copied, not
# linked: Ubuntu's initramfs hook and make-img.sh's cpio take only the chosen
# theme's own directory.  Every PNG but emblem-warning.png (two-step draws
# its Secure-Boot-off badge only when the file is there; the look has none)
# and the names stick/layer has (the spinner's watermark.png is a link to
# Ubuntu's logo; ours wins).  A link is followed, but only a relative one: an
# absolute one would name a file on the build host (ROOT is an overlay mount,
# not a chroot).  So is a relative one, or a link in the spinner directory's
# own path, that leads out of ROOT: each PNG and the directory must resolve
# inside it.  Then two-step's must-haves: without lock.png, entry.png or
# bullet.png, or with no throbber frames, it fails with no error and plymouth
# shows bgrt (PL1b).
plymouth_theme() {
    local src=$1/$SPINNER_THEME dst=$1/$BKO_THEME p n r top copied=0 frames
    [[ -f $dst/bko.plymouth && -f $dst/watermark.png ]] ||
        die "no $BKO_THEME/bko.plymouth or watermark.png: stick/layer's files are missing"
    [[ -d $src ]] ||
        die "the base has no $SPINNER_THEME: build the slim with plymouth (slim-base-layer.sh; docs/design/plymouth.md, PL3)"
    top=$(realpath "$1")
    r=$(realpath "$src")
    [[ $r == "$top"/* ]] || die "$SPINNER_THEME resolves to $r, outside the base's tree here"
    for p in "$src"/*.png; do
        [[ -e $p || -L $p ]] || continue
        n=${p##*/}
        [[ $n == emblem-warning.png || -e $dst/$n ]] && continue
        if [[ -L $p && $(readlink "$p") == /* ]]; then
            die "$SPINNER_THEME/$n is a link to $(readlink "$p"), outside the base's tree here"
        fi
        # (realpath fails on a dangling link on macOS, where the unit test runs too.)
        r=$(realpath "$p" 2>/dev/null) || r=""
        [[ -n $r && -f $r ]] || die "$SPINNER_THEME/$n is no file"
        [[ $r == "$top"/* ]] || die "$SPINNER_THEME/$n resolves to $r, outside the base's tree here"
        install -o root -g root -m 644 "$r" "$dst/$n"
        copied=$((copied + 1))
    done
    for n in lock.png entry.png bullet.png throbber-0001.png; do
        [[ -f $dst/$n ]] || die "$BKO_THEME has no $n (the base's $SPINNER_THEME has none): two-step would show no splash"
    done
    frames=("$dst"/throbber-[0-9]*.png)
    log ""
    log "== Plymouth theme bko: $copied PNGs from the base's spinner theme (${#frames[@]} throbber frames)"
}
# overlay_opaque DIR: true if DIR, in an overlay's upper, hides the lower's
# directory (trusted.overlay.opaque y; x only marks xwhiteouts inside).  Read
# with Python, which needs no attr package; a host whose Python has no
# getxattr (not Linux) has no overlay xattrs to read.
overlay_opaque() {
    local v
    v=$(python3 -c 'import os, sys
try:
    print(os.getxattr(sys.argv[1], "trusted.overlay.opaque").decode())
except (AttributeError, OSError):
    pass' "$1") || die "cannot read $1's overlay xattrs"
    [[ $v == y ]]
}
# keep_base_initrd UPPER BASE: the base's /boot/initrd.img* show through, not
# the layer's.  The packages' initramfs triggers make dracut rebuild the base's
# /boot/initrd.img-KVER in the merged root, and the rebuild lands in the upper
# (39 MB in the image of 2026-12-17; more with plymouth in the base).  Nothing
# in the image boots or reads it (the image boots casper's initrd), so the
# layer keeps the base's, as slim-base-layer.sh keeps its own old one
# (docs/design/plymouth.md, "The base's /boot/initrd.img").  Here that means
# dropping the upper's copy, with the overlay unmounted: putting the old file
# back through the overlay would leave a full copy of it in the upper.  Only
# files and links go (a whiteout is check_whiteouts' to refuse), and /boot
# with them if nothing else of the layer's is in it, so the base's /boot shows
# through whole.  A /boot that stays must not be opaque (trusted.overlay.opaque
# y, from a delete and re-create): the base's initrd would not show through it.
keep_base_initrd() {
    local up=$1/boot base=$2/boot p n dropped=()
    [[ -f $base/initrd.img-$KVER ]] || die "the base has no /boot/initrd.img-$KVER"
    if [[ -d $up ]]; then
        for p in "$up"/initrd.img*; do
            [[ -f $p || -L $p ]] || continue
            n=${p##*/}
            if [[ -L $p ]]; then dropped+=("$n"); else dropped+=("$n ($(du -k "$p" | cut -f1) KB)"); fi
            rm -f "$p"
        done
        rmdir "$up" 2>/dev/null || true
        if [[ -d $up ]] && overlay_opaque "$up"; then
            die "the layer's /boot is opaque: the base's initrd.img-$KVER would not show through"
        fi
    fi
    log ""
    if ((${#dropped[@]})); then
        log "== /boot: the base's initrd.img-$KVER; the layer's rebuild dropped: ${dropped[*]}"
    else
        log "== /boot: the base's initrd.img-$KVER; the layer had none of its own"
    fi
}
# Everything in the layer must be additions; overlay whiteouts are character devices.
check_whiteouts() {
    mapfile -t whiteouts < <(cd "$upper" && find . -type c | sed 's#^\.##' | sort)
    unexpected=$(comm -23 <(printf '%s\n' "${whiteouts[@]}") <(printf '%s\n' "${ALLOWED_WHITEOUTS[@]}" | sort))
    [[ -z $unexpected ]] || die "the layer would hide base files:"$'\n'"$unexpected"
}
pack_layer() {
    du -sx --block-size=1 "$upper" | cut -f1 >"$OUT/$LAYER.size"
    mksquashfs "$upper" "$OUT/$LAYER.squashfs" "${MKSQUASHFS_OPTS[@]}" >/dev/null
    log ""
    log "== Layer"
    log "Files:      $(find "$upper" -type f | wc -l)"
    log "Hides:      ${whiteouts[*]}"
    log "Unpacked:   $(awk -v b="$(cat "$OUT/$LAYER.size")" 'BEGIN { printf "%.1f MB", b / 1048576 }')"
    log "Squashfs:   $(awk -v b="$(stat -c %s "$OUT/$LAYER.squashfs")" 'BEGIN { printf "%.1f MB", b / 1048576 }')"
    rm -rf --one-file-system "$work"
}

# --- A refresh (--refresh-from) --------------------------------------------------------
if [[ -n $REFRESH_FROM ]]; then
    pdir=$(dirname "$REFRESH_FROM")
    [[ $(basename "$pdir") == test ]] && pdir=$(dirname "$pdir")
    prov=${BKO_PARENT_PROVENANCE:-$pdir/provenance.json}
    prep=${BKO_PARENT_REPORT:-$(dirname "$prov")/layer-report.txt}
    # C5: the parent was built from this very ISO and slim.
    python3 "$here/img_inputs.py" same-base --provenance "$prov" --iso "$SOURCE_ISO" --slim "$SLIM" \
        --image "$REFRESH_FROM" || die "no refresh from $REFRESH_FROM"
    mkdir -p "$work/parent" "$root"
    xorriso -osirrox on -indev "$REFRESH_FROM" \
        -extract "/casper/$LAYER.squashfs" "$work/parent/$LAYER.squashfs" \
        -extract "/casper/$LAYER.manifest" "$work/parent/$LAYER.manifest" >/dev/null 2>&1 &&
        [[ -s $work/parent/$LAYER.squashfs && -s $work/parent/$LAYER.manifest ]] ||
        die "can't extract the layer from $REFRESH_FROM"
    # As root: owners, xattrs and the whiteouts (character devices) as they were.
    unsquashfs -n -d "$upper" "$work/parent/$LAYER.squashfs" >/dev/null || die "can't unpack $REFRESH_FROM's layer"
    rm -f "$work/parent/$LAYER.squashfs"
    for f in "${ARCHIVERS[@]}" bko-holt; do
        [[ -f $upper/usr/local/bin/$f ]] || die "$REFRESH_FROM's layer has no /usr/local/bin/$f"
    done
    log "== Refreshed from $REFRESH_FROM: its layer, the binaries swapped (img-speed.md §4.1)"
    log ""
    if [[ -f $prep ]]; then
        # The parent's sections up to its binaries': the packages and the module.
        awk '/^== Archivers/ { exit } { l[n++] = $0 } END { while (n > 0 && l[n - 1] == "") n--
             for (i = 0; i < n; i++) print l[i] }' "$prep" | tee -a "$REPORT"
    else
        log "(no report of the parent's layer at $prep)"
    fi
    install_bins "$upper"
    # The image's root, as casper stacks it: the layer on the base, read-only.
    mount_on -t overlay overlay -o "ro,lowerdir=$upper:$SLIM/rootfs" "$root"
    # (A refresh changes nothing but the binaries, img_inputs.py's C2: a parent
    # from before no_rtc_sync keeps its RTC sync until a full layer build.)
    rtc=$(rtc_lines "$root")
    if [[ -n $rtc ]]; then
        log ""
        log "== RTC: the parent's layer lets chrony set the machine's RTC (${rtc%%$'\n'*}): a full layer build stops it (no_rtc_sync)"
    fi
    chroot_api "$root"
    check_bins_run
    holt_api
    unmount_from 0
    trap - EXIT
    check_whiteouts
    cp "$work/parent/$LAYER.manifest" "$OUT/$LAYER.manifest"
    pack_layer
    exit 0
fi

mkdir -p "$upper" "$work/overlay-work" "$root" "$work/iso"

mount_on -t overlay overlay \
    -o "lowerdir=$SLIM/rootfs,upperdir=$upper,workdir=$work/overlay-work" "$root"
mount_on -o loop,ro "$SOURCE_ISO" "$work/iso"
[[ $(readlink "$root/etc/resolv.conf") == ../run/systemd/resolve/stub-resolv.conf ]] ||
    die "the base's /etc/resolv.conf isn't systemd-resolved's stub"
chroot_api "$root"
had_cdrom_dir=no
[[ -d $root/cdrom ]] && had_cdrom_dir=yes
mkdir -p "$root/cdrom"
mount_on --bind "$work/iso" "$root/cdrom"
printf '#!/bin/sh\nexit 101\n' >"$root/usr/sbin/policy-rc.d"
chmod 755 "$root/usr/sbin/policy-rc.d"
export DEBIAN_FRONTEND=noninteractive
# needrestart's apt hook would inspect the build host's processes through /proc.
export NEEDRESTART_SUSPEND=1

# --- Packages ------------------------------------------------------------------------
# cdrom.sources is the base layer's entry for the ISO's repository (file:///cdrom,
# signed with the ISO's one-time key).  Beside it, for what the ISO lacks:
# Ubuntu's archive (the same release's pocket, checked against the base's own
# archive key) and apt.bcachefs.org (checked against the key in this
# checkout).  Preferences pin both to the packages named above.
apt_dir=/tmp/backotter-apt
mkdir -p "$root$apt_dir"/{sources,preferences,lists/partial,gnupg}
chmod 700 "$root$apt_dir/gnupg"
cp "$root/etc/apt/sources.list.d/cdrom.sources" "$root$apt_dir/sources/"
suite=$(sed -n 's/^Suites: *//p' "$root/etc/apt/sources.list.d/cdrom.sources")
[[ $suite =~ ^[a-z]+$ ]] || die "can't tell the release from cdrom.sources (Suites: $suite)"
for d in "${BCACHEFS_DIST[@]}"; do
    if [[ ${d%%=*} == "$suite" ]]; then BCACHEFS_REPO=https://apt.bcachefs.org/${d#*=}/; fi
done
[[ -n $BCACHEFS_REPO ]] || die "no apt.bcachefs.org repository is chosen for $suite (BCACHEFS_DIST)"
cp "$here/$BCACHEFS_KEY" "$root$apt_dir/bcachefs.asc"
fpr=$(in_root env GNUPGHOME="$apt_dir/gnupg" gpg --batch --quiet --show-keys --with-colons \
    "$apt_dir/bcachefs.asc" | awk -F: '$1 == "fpr" { print $10; exit }')
[[ $fpr == "$BCACHEFS_KEY_FPR" ]] || die "$BCACHEFS_KEY is key $fpr, not $BCACHEFS_KEY_FPR"
write_source "$root$apt_dir/sources" ubuntu "$ARCHIVE" "$suite" /usr/share/keyrings/ubuntu-archive-keyring.gpg \
    "main universe"
write_source "$root$apt_dir/sources" updates "$UPDATES" "$suite-updates $suite-security" \
    /usr/share/keyrings/ubuntu-archive-keyring.gpg "main restricted universe"
write_source "$root$apt_dir/sources" bcachefs "$BCACHEFS_REPO" "$BCACHEFS_SUITE" "$apt_dir/bcachefs.asc"
cat >"$root$apt_dir/preferences/backotter" <<EOF
Package: *
Pin: origin "$(uri_host "$UPDATES")"
Pin-Priority: 500

Package: *
Pin: origin "$(uri_host "$ARCHIVE")"
Pin-Priority: -1

Package: ${ARCHIVE_PACKAGES[*]} ${TOOL_NEEDS[*]}
Pin: origin "$(uri_host "$ARCHIVE")"
Pin-Priority: 500

Package: *
Pin: origin "$(uri_host "$BCACHEFS_REPO")"
Pin-Priority: -1

Package: bcachefs-tools bcachefs-archive-keyring
Pin: origin "$(uri_host "$BCACHEFS_REPO")"
Pin-Priority: 500
EOF
# The base's own sources, preferences and package lists play no part.
apt_opts=(-o "Dir::Etc::SourceList=/dev/null" -o "Dir::Etc::SourceParts=$apt_dir/sources"
          -o "Dir::Etc::Preferences=/dev/null" -o "Dir::Etc::PreferencesParts=$apt_dir/preferences"
          -o "Dir::State::Lists=$apt_dir/lists")
in_root apt-get "${apt_opts[@]}" -q --error-on=any update >/dev/null
before=$(in_root dpkg-query -W -f '${Package}\n' | sort)
in_root apt-get "${apt_opts[@]}" -y -q --no-install-recommends install \
    "${PACKAGES[@]}" "${ARCHIVE_PACKAGES[@]}" \
    "bcachefs-tools=$BCACHEFS_DEB_VERSION" "bcachefs-archive-keyring=$BCACHEFS_DEB_VERSION" >/dev/null
added=$(comm -13 <(echo "$before") <(in_root dpkg-query -W -f '${Package}\n' | sort))
log "== Packages added (KB, name)"
# shellcheck disable=SC2086  # one package name per word
in_root dpkg-query -W -f '${Installed-Size}\t${Package}\n' $added | sort -rn |
    sed 's/^/  /' | tee -a "$REPORT"
rm -rf "$root$apt_dir"
# pool/ and dists/ are not on BackOtter's image, so the base's entry must go:
# this one deletion becomes a whiteout in the layer.
rm "$root/etc/apt/sources.list.d/cdrom.sources"

# --- The bcachefs module -------------------------------------------------------------
# Built by DKMS in a throwaway overlay on the layer so far, so the compiler,
# the kernel's headers and DKMS itself never reach the layer; only the module
# does.  The toolchain, and the headers for exactly KVER, come from the
# release with its -updates and -security, as the base is: not
# linux-headers-generic, which bcachefs-kernel-dkms depends on and which would
# be the newest kernel's.  So the DKMS package isn't installed, only unpacked.
kb=$work/kmod
kb_root=$kb/root
mkdir -p "$kb/upper" "$kb/overlay-work" "$kb_root"
kb_mounts=${#mounts[@]}
mount_on -t overlay overlay -o "lowerdir=$root,upperdir=$kb/upper,workdir=$kb/overlay-work" "$kb_root"
chroot_api "$kb_root"
in_kb() { chroot "$kb_root" "$@"; }
kb_apt=/tmp/backotter-kmod-apt
mkdir -p "$kb_root$kb_apt"/{sources,preferences,lists/partial}
cp "$here/$BCACHEFS_KEY" "$kb_root$kb_apt/bcachefs.asc"
# universe for rust-src and bindgen (below).
write_source "$kb_root$kb_apt/sources" ubuntu "$ARCHIVE" "$suite $suite-updates $suite-security" \
    /usr/share/keyrings/ubuntu-archive-keyring.gpg "main universe"
write_source "$kb_root$kb_apt/sources" bcachefs "$BCACHEFS_REPO" "$BCACHEFS_SUITE" "$kb_apt/bcachefs.asc"
kb_apt_opts=(-o "Dir::Etc::SourceList=/dev/null" -o "Dir::Etc::SourceParts=$kb_apt/sources"
             -o "Dir::Etc::Preferences=/dev/null" -o "Dir::Etc::PreferencesParts=$kb_apt/preferences"
             -o "Dir::State::Lists=$kb_apt/lists")
in_kb apt-get "${kb_apt_opts[@]}" -q --error-on=any update >/dev/null
# -updates lists a kernel's headers only while that kernel is recent.
in_kb apt-cache "${kb_apt_opts[@]}" show "linux-headers-$KVER" >/dev/null 2>&1 ||
    die "$suite-updates no longer has linux-headers-$KVER: rebuild the base from a newer ISO"
# Since 1.40 the module is mostly Rust, with no C-only build.  It uses the
# kernel's own Rust only from kernel 7.4; on older ones (the image's 7.0)
# it builds its vendored copy of the kernel's Rust crates, with the release's
# rustc (1.89 or later) and its matching rust-src, and bindgen (libclang).
in_kb apt-get "${kb_apt_opts[@]}" -y -q --no-install-recommends install \
    dkms gcc make "linux-headers-$KVER" rustc rust-src bindgen >/dev/null
mkdir "$kb_root$kb_apt/deb"
in_kb chown _apt "$kb_apt/deb"     # apt downloads as _apt
in_kb sh -c "cd $kb_apt/deb && apt-get ${kb_apt_opts[*]} -q download bcachefs-kernel-dkms=$BCACHEFS_DEB_VERSION" >/dev/null
in_kb sh -c "dpkg-deb -x $kb_apt/deb/bcachefs-kernel-dkms_*.deb /"
# Unsigned: a key made up here would be no more trusted than no signature.
echo 'sign_file=/nonexistent' >"$kb_root/etc/dkms/framework.conf.d/backotter-unsigned.conf"
in_kb dkms add -m bcachefs -v "$BCACHEFS_VERSION" >/dev/null
# Build it here: the module's build would first fetch a prebuilt one from
# module.bcachefs.org (given a URL that fails, it doesn't).
kb_dkms=/var/lib/dkms/bcachefs/$BCACHEFS_VERSION/$KVER/$KERNEL_MACHINE
in_kb env BCACHEFS_MODULE_URL=file:///nonexistent \
    dkms build -m bcachefs -v "$BCACHEFS_VERSION" -k "$KVER" >/dev/null ||
    { tail -n 20 "$kb_root$kb_dkms/log/make.log" >&2; die "the bcachefs module didn't build"; }
# DKMS keeps the module's debug info (bcachefs's dkms.conf says STRIP=no, to
# keep a prebuilt module's signature): 19 MB rather than 2 MB.
in_kb sh -c "zstd -dq -c $kb_dkms/module/bcachefs.ko.zst >/tmp/bcachefs.ko &&
             strip --strip-debug /tmp/bcachefs.ko && zstd -q /tmp/bcachefs.ko -o /tmp/bcachefs.ko.zst"
cp "$kb_root/tmp/bcachefs.ko.zst" "$work/bcachefs.ko.zst"
unmount_from "$kb_mounts"
rm -rf --one-file-system "$kb"
install -D -o root -g root -m 644 "$work/bcachefs.ko.zst" "$root/lib/modules/$KVER/updates/dkms/bcachefs.ko.zst"
in_root depmod "$KVER"
log ""
log "== bcachefs module for $KVER: $(du -k "$work/bcachefs.ko.zst" | cut -f1) KB"

# --- Configuration ----------------------------------------------------------------
# Files from stick/layer/, as root; mode 755 if executable in the checkout.
while IFS= read -r -d '' f; do
    rel=${f#"$here/layer/"}
    mode=644
    [[ -x $f ]] && mode=755
    install -D -o root -g root -m "$mode" "$f" "$root/$rel"
done < <(find "$here/layer" -type f -print0)
plymouth_theme "$root"
install_bins "$root"
chmod 600 "$root/etc/netplan/50-backotter-wired.yaml"   # netplan warns otherwise
chmod 440 "$root/etc/sudoers.d/backotter"
in_root visudo -cq -f /etc/sudoers.d/backotter || die "sudoers file rejected"

tame_tools
# (Disabled first: no link that starts them stays, nor the name smartd.service.)
in_root systemctl disable "${TOOL_MASK_UNITS[@]}" >/dev/null 2>&1
in_root systemctl mask "${MASK_UNITS[@]}" >/dev/null 2>&1
no_rtc_sync "$root"
in_root systemctl disable "${DISABLE_UNITS[@]}" >/dev/null 2>&1
in_root systemctl enable "${ENABLE_UNITS[@]}" >/dev/null 2>&1
# openssh-server's postinst generated host keys; every stick makes its own.
rm -f "$root"/etc/ssh/ssh_host_*

# --- Checks --------------------------------------------------------------------------
in_root dpkg --audit | grep . && die "dpkg --audit reports problems"
for c in wpa_supplicant efibootmgr zpool zfs sshd mkfs.vfat mkfs.jfs mkfs.nilfs2 mkfs.f2fs mkfs.bcachefs; do
    in_root sh -c "command -v $c" >/dev/null || die "missing $c after install"
done
check_tools
# And the bash that bko-rescue's shell starts has completion.  In a session of its
# own: an interactive bash would take this terminal.
setsid -w chroot "$root" env -i PATH=/usr/sbin:/usr/bin HOME=/root TERM=vt100 \
    bash --rcfile /usr/lib/backotter/bashrc -ic 'complete -p -D' >/dev/null 2>&1 </dev/null ||
    die "bash with /usr/lib/backotter/bashrc has no completion"
# zram (docs/design/rescue-ram.md, R4): the generator, and stick/layer's config for it.
[[ -x $root/usr/lib/systemd/system-generators/zram-generator ]] ||
    die "systemd-zram-generator installed no /usr/lib/systemd/system-generators/zram-generator"
grep -qx '\[zram0\]' "$root/etc/systemd/zram-generator.conf" 2>/dev/null &&
    grep -qx 'zram-size = min(ram / 2, 8192)' "$root/etc/systemd/zram-generator.conf" ||
    die "/etc/systemd/zram-generator.conf is missing, or isn't stick/layer's"
# bko.lowmem's bigger zram (boot-menu.md, LR2): lowmem-zram runs before the
# setup unit's zram-generator --setup-device, which reads the configuration
# then (so a drop-in in /run counts).
grep -qE '^ExecStart=.*/zram-generator --setup-device' \
    "$root/usr/lib/systemd/system/systemd-zram-setup@.service" 2>/dev/null ||
    die "systemd-zram-setup@.service doesn't run zram-generator --setup-device: bko.lowmem's zram size (lowmem-zram) relies on it"
grep -qx 'ExecStartPre=-/usr/lib/backotter/lowmem-zram' \
    "$root/etc/systemd/system/systemd-zram-setup@zram0.service.d/60-backotter-lowmem.conf" 2>/dev/null ||
    die "systemd-zram-setup@zram0.service's lowmem-zram drop-in is missing, or isn't stick/layer's"
# A stuck plymouthd must leave no failed unit (docs/design/plymouth.md,
# "Failure visibility"; PL10): stick/layer's 60-backotter-stuck-splash.conf
# drop-ins run the base's own plymouth-quit, plymouth-read-write and
# plymouth-start (its ExecStartPost) commands under "timeout -k 2 15", which
# must end (17 s) before the unit's start timeout.  A base whose command or
# timeout differs gets them looked at again.
for spec in "plymouth-quit:ExecStart:/usr/bin/plymouth quit" \
            "plymouth-read-write:ExecStart:/usr/bin/plymouth update-root-fs --read-write" \
            "plymouth-start:ExecStartPost:/usr/bin/plymouth show-splash"; do
    u=${spec%%:*}.service key=${spec#*:} cmd=${spec#*:*:}
    key=${key%%:*}
    grep -qx "$key=-$cmd" "$root/usr/lib/systemd/system/$u" 2>/dev/null ||
        die "$u's $key is not \"-$cmd\": its stuck-splash drop-in replaces that command"
    # The drop-in's empty "$key=" clears every $key= of the base: one is all it may drop.
    [[ $(grep -c "^$key=" "$root/usr/lib/systemd/system/$u") -eq 1 ]] ||
        die "$u has more than one $key=: its stuck-splash drop-in would drop the others"
    grep -qx "$key=-/usr/bin/timeout -k 2 15 $cmd" \
        "$root/etc/systemd/system/$u.d/60-backotter-stuck-splash.conf" 2>/dev/null ||
        die "$u's stuck-splash drop-in is missing, or isn't stick/layer's"
    t=$(sed -n 's/^Timeout\(Start\)\{0,1\}Sec=//p' "$root/usr/lib/systemd/system/$u" | tail -n 1)
    [[ -z $t || $t == 0 || $t == infinity || ( $t =~ ^[0-9]+s?$ && ${t%s} -gt 17 ) ]] ||
        die "$u's start timeout ($t) is not over 17 s: its stuck-splash drop-in's client would outlast it"
done
# A PC that thermald can't manage must leave no failed unit (the same section):
# stick/layer's drop-in, which counts on the base's Restart=.  Only a base with
# thermald: Ubuntu 26.04's arm64 has none.
if [[ -e $root/usr/lib/systemd/system/thermald.service ]]; then
    grep -qx 'Restart=on-failure' "$root/usr/lib/systemd/system/thermald.service" ||
        die "thermald.service has no Restart=on-failure: its unsupported-pc drop-in counts on it"
    f=etc/systemd/system/thermald.service.d/60-backotter-unsupported-pc.conf
    cmp -s "$here/layer/$f" "$root/$f" ||
        die "thermald.service's unsupported-pc drop-in is missing, or isn't stick/layer's"
fi
# The picture turned on when no display is found (docs/design/plymouth.md, "No
# display found"): nothing enables it, its udev rule starts it.
for f in usr/lib/backotter/force-screen etc/systemd/system/backotter-force-screen.service \
         etc/udev/rules.d/62-backotter-force-screen.rules; do
    cmp -s "$here/layer/$f" "$root/$f" || die "/$f is missing, or isn't stick/layer's"
done
vermagic=$(in_root modinfo -k "$KVER" -F vermagic bcachefs) || die "no bcachefs module for $KVER"
[[ $vermagic == "$KVER "* ]] || die "the bcachefs module is for ${vermagic%% *}, not $KVER"
for u in "${MASK_UNITS[@]}"; do
    [[ $(in_root systemctl is-enabled "$u" 2>/dev/null || true) == masked ]] ||
        die "$u is not masked"
done
for r in "${MASK_RULES[@]}"; do
    [[ -f $root/etc/udev/rules.d/$r ]] || die "/etc/udev/rules.d/$r is missing: $r is not masked"
done
for u in "${DISABLE_UNITS[@]}"; do
    [[ $(in_root systemctl is-enabled "$u" 2>/dev/null || true) == enabled ]] &&
        die "$u is still enabled"
done
for u in "${ENABLE_UNITS[@]}"; do
    [[ $(in_root systemctl is-enabled "$u" 2>/dev/null || true) == enabled ]] ||
        die "$u is not enabled"
done
in_root bash -n /usr/lib/backotter/console
in_root bash -n /usr/lib/backotter/remote-access
in_root bash -n /usr/lib/backotter/key-access
in_root sh -n /usr/lib/backotter/lowmem-zram
in_root sh -n /usr/lib/backotter/force-screen
check_bins_run

in_root dpkg-query -W -f '${binary:Package}\t${Version}\n' >"$OUT/$LAYER.manifest"
holt_api
rm -f "$root/usr/sbin/policy-rc.d"
# With tries, as after the module build: the merged root, like the build
# root's /dev, can be busy for a moment once the chroots are done, and a
# merged root left mounted fails the rm of work/ at the end.
unmount_from 0
trap - EXIT
[[ $had_cdrom_dir == yes ]] || rmdir "$upper/cdrom" 2>/dev/null || true
# apt's caches, package lists and AppStream's catalog are just caches: drop
# the layer's copies so the base's show through unchanged.
rm -rf "$upper/var/cache/apt" "$upper/var/lib/apt/lists" "$upper/var/lib/swcatalog"
keep_base_initrd "$upper" "$SLIM/rootfs"
check_whiteouts

# --- Pack the layer -------------------------------------------------------------------
pack_layer
