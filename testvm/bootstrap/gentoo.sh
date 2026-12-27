# Gentoo Linux: the stage3 make-bootstrap.sh checked against Gentoo's
# Release Engineering key, made bootable the way the handbook does it and
# the BackShot1 Thinkpad was (docs/design/gentoo.md): Portage's tree from
# emerge-webrsync, binary packages from the 23.0 binhost, gentoo-kernel-bin
# installed by installkernel[dracut,grub] (dracut makes the initramfs,
# grub-mkconfig the menu), GRUB in the ESP at /efi under the id gentoo,
# OpenRC services.  glibc, profile default/linux/amd64/23.0, merged usr.
# LAYOUT efi-lvm (gentoo): UEFI, GPT, a 1 GiB ESP at /efi, a swap
# partition, LVM vg0 with / on ext4 and /home on XFS.
# GENTOO_INIT=systemd (gentoo-systemd, LAYOUT luks-esp): the systemd stage3
# (profile .../23.0/systemd), the ESP as /boot, LUKS2 holding vg0 (root
# ext4, swap), opened at boot by systemd's dracut (its crypt module and
# systemd-cryptsetup, so sys-apps/systemd with USE=cryptsetup, a source
# build) with the key file dracut copies into the initramfs and
# rd.luks.uuid on GRUB's command line; installkernel's layout pinned to
# grub in /etc/kernel/install.conf; systemd-networkd and -resolved.
# GENTOO_METAL=yes (set only by testvm/realworld/gentoo-bootstrap.sh, never
# by make-bootstrap.sh): gentoo-systemd's install on a real machine, from
# the BackOtter rescue stick, into ROOT_MNT (not /mnt: the backup drive is
# mounted under it there).  The same steps, but the stage3 is the checked
# tarball on the backup drive (STAGE3, unpacked by GNU tar: the stick has
# no bsdtar), linux-firmware (the hardware's: its wired NIC's, its GPU's)
# and avahi with dbus (for HOSTNAME.local) are installed too, MAKEOPTS is
# the machine's CPUs, and the volume's passphrase is asked for at boot:
# crypttab's key field is none, and no key file is in the system or its
# initramfs (bs1-adopt's family S later gives systemd-cryptsetup the backup
# drive's).  GRUB's NVRAM entry is gentoo-bootstrap.sh's, made from the
# stick after this.  The part before this one (the disk, mkfs_root,
# mount_boot, install_ssh_key, check_root_module, finish) is
# gentoo-bootstrap.sh's, not bootstrap/common.sh's.
# GENTOO_METAL=yes with GENTOO_INIT=openrc and LAYOUT efi-btrfs
# (gentoo-bootstrap.sh --init openrc --layout btrfs; no guest has it): the
# OpenRC stage3 on a real machine, the gentoo guest's install with btrfs in
# place of LVM: a 1 GiB ESP at /efi, a swap partition, and one btrfs whose
# subvolume @ is / and @home /home (fstab's subvol=@ and subvol=@home, with
# the other layouts' defaults,noatime; no compression, as Gentoo's
# handbook leaves it).  sys-fs/btrfs-progs in place of lvm2 and xfsprogs,
# dracut's btrfs module in place of lvm, no lvm service and no getty on
# ttyS0 (a real machine may have no serial port); grub-mkconfig names the
# kernel /@/boot/... and puts rootflags=subvol=@ on its command line.
# LAYOUT efi-btrfs with GENTOO_METAL=no (gentoo-btrfs; gentoo-finish.md GF4
# and D5): that install as a guest, with what a long-lived Gentoo carries
# and no other guest has: installkernel[dracut] alone, so its compat layout
# (no install.conf of the owner's; the build runs grub-mkconfig, as such an
# owner does), two gentoo-kernel-bin slots (the newest and the newest of
# the series before it), the newest's .old copies (emerge --config runs
# installkernel again), and intel-microcode[initramfs]'s early image
# (/boot/intel-uc.img, which grub-mkconfig puts first on each initrd line);
# a getty on ttyS0 as the other guests, still no lvm service.
# LAYOUT efi-root (gentoo-sdboot, GF5): systemd, / ext4 on a partition of
# its own (no LVM, no LUKS), the ESP at /efi, systemd-boot instead of GRUB
# (sys-apps/systemd[boot], bootctl install), and installkernel[dracut,
# systemd,systemd-boot], whose bls layout has kernel-install put each
# kernel and dracut's initramfs on the ESP as MACHINE-ID/KV/linux and
# initrd, and a loader entry naming them with /etc/kernel/cmdline's options.
# LAYOUT efi-uki (gentoo-uki, GF8): gentoo-sdboot's install with another
# USE: gentoo-kernel-bin[generic-uki,-initramfs] and installkernel[systemd,
# systemd-boot,uki], so the prebuilt generic UKI goes to the ESP's
# EFI/Linux as it is (no initramfs or UKI is made on the machine), and
# systemd-boot finds it there; it has no root= of its own, so the root
# partition is GPT-typed for systemd's gpt-auto generator (common.sh).
# LAYOUT efi-luks-lvm (gentoo-luks, GF6a): OpenRC over LUKS, gentoo's
# install with / and /home in vg0 inside LUKS2 (and swap as an LV), /boot
# an ext4 of its own outside it (GRUB reads no LUKS2 by a key file) and
# the ESP at /efi: dracut's crypt module without systemd (its
# cryptroot-ask) opens / with the key file it copies into the initramfs
# (crypttab names it; install_items, as gentoo-systemd's), rd.luks.uuid
# on GRUB's command line; the lvm service in boot.  And a second LUKS2
# (common.sh's DATA_PART), ext4 at /srv/data, that OpenRC's dmcrypt
# service (in boot) opens as cryptdata from /etc/conf.d/dmcrypt with a
# key file on / (/etc/cryptsetup-keys.d/cryptdata.key, 64 random bytes;
# LUKS_KEY opens it too, as a passphrase would).
# LAYOUT efi-luks-btrfs (gentoo-ugrd, GF7 and D6): OpenRC, LUKS2 holding
# btrfs @ (/) and @home (/home), /boot ext4 and the ESP at /efi as
# gentoo-luks's, a swap partition; installkernel[ugrd,grub], so ugrd, not
# dracut, makes /boot/initramfs-KV.img, from /etc/ugrd/config.toml, whose
# [cryptsetup.cryptroot] pins the LUKS2's UUID and puts its key file in
# the image (include_key); no crypttab.  ugrd's host-only build runs in
# the install's chroot as bko-holt load's does in a rescue's (its first
# trial, gentoo-finish.md GF7's check); the image is read back with the
# live system's bsdtar (no dracut, so no lsinitrd) for the key file,
# cryptsetup and btrfs's module.
#
# Every input is checked: the stage3 by make-bootstrap.sh (gpgv), the tree's
# snapshot by emerge-webrsync (the gentoo-release key the stage3 ships), the
# binary packages by Portage (binpkg-request-signature, against getuto's
# keyring).  Only SOURCE_OK may be built from source: `emerge -p` first, and
# any other "[ebuild" line stops the build, by name, before anything is
# merged.  update/in-guest.sh's Linux.portage section has the same list
# (test2/tests/test_vm_update.py checks that they agree).
#
# The stage3 is unpacked with bsdtar (libarchive, on the Arch ISO; it reads
# the xz itself), as bootstrap/chimera.sh and void.sh do: it keeps any
# extended attributes, as the handbook's tar --xattrs-include='*.*' does.
# --numeric-owner: Gentoo's IDs, not the ISO's names for them.
# ping's privilege (ruled 2026-11-12 by the user: cap_net_raw or setuid
# root): Gentoo's iputils is USE=suid, as the Thinkpad's binary package, so
# ping is setuid root (4755) with no file capability; a later update may
# give it cap_net_raw instead (USE=filecaps).  ping_privilege fails the
# build, in the final checks, if ping has neither, and the facts say which.
#
# The chroot: arch-chroot's file systems, mounted once for the whole
# install (api_mounts: new proc, sysfs, devtmpfs, devpts and shm, and the
# live system's /run bound private, whose udev database dracut's host-only
# detection reads), and plain chroot.  Not arch-chroot itself: getuto's
# gpg --lsign-key of a subkey failed under it.  Not the handbook's binds
# (rslave /dev and /sys, a slave /run) either: with them, vg0/root was still
# in use after umount -R, and vgchange -a n failed.  The initramfs is
# checked for dracut's lvm module (and, over LUKS, its crypt module,
# systemd-cryptsetup and the key file).

# The packages Gentoo's binhost has no build of with this guest's USE
# flags (and gentoo-kernel-bin's ebuild, which installs a prebuilt kernel,
# and its virtual): the source builds the Thinkpad's install made.  And
# app-doc/info-manual, whose 31.1 the binhost lagged behind the tree on
# 2026-11-12 (vm-update --try's first run stopped on it).
# And sys-apps/systemd, for gentoo-systemd: the binhost's has no
# USE=cryptsetup; and net-libs/nghttp2, which curl's USE=http2 pulled in
# on 2026-11-12 and the binhost has only with USE=-systemd (gentoo-systemd's
# first vm-update --try stopped on it); and net-misc/rsync, whose 3.5.2-r1
# the binhost lagged behind the tree on, the same day (its second); and
# dev-python/charset-normalizer, whose 3.5.2 the binhost has only with
# USE=native-extensions, off by default (GuestTest2's gentoo try, 2026-11-17).
SOURCE_OK="sys-fs/lvm2 sys-boot/grub sys-kernel/dracut sys-kernel/installkernel sys-kernel/gentoo-kernel-bin virtual/dist-kernel net-dns/avahi app-doc/info-manual sys-apps/systemd net-libs/nghttp2 net-misc/rsync dev-python/charset-normalizer"
GENTOO_INIT='@GENTOO_INIT@'            # openrc (gentoo) or systemd (gentoo-systemd)
# And sys-apps/dbus, for systemd only: every build of it with USE=systemd
# that the binhost has is USE=X too, which gentoo-systemd is without (its
# updates stopped on 1.16.6 from 2026-12-14).  OpenRC's has a matching build,
# and keeps to it.
[[ $GENTOO_INIT != systemd ]] || SOURCE_OK="$SOURCE_OK sys-apps/dbus"
GENTOO_METAL=${GENTOO_METAL:-no}       # yes: gentoo-bootstrap.sh's real machine (above)
ROOT_MNT=${ROOT_MNT:-/mnt}             # where the new system is mounted
GENTOO_TMP=${GENTOO_TMP:-/tmp}         # emerge -p's plans, lsinitrd's lists (gentoo-bootstrap.sh: its own)
# GENTOO_METAL's source builds besides: linux-firmware, whose ebuild only
# copies files (the first Thinkpad's install built it from source).
METAL_SOURCE_OK="sys-kernel/linux-firmware"
# openrc: the Thinkpad's world set, less its firmware and microcode (a VM
# has neither) and sudo; openssh comes with the stage3.  systemd: the boot
# stack over LUKS, no XFS, and systemd's own network services.
if [[ $GENTOO_INIT == openrc ]]; then
    PACKAGES="sys-fs/lvm2 sys-fs/xfsprogs sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr net-misc/dhcpcd net-dns/avahi sys-kernel/installkernel"
else
    PACKAGES="sys-fs/lvm2 sys-fs/cryptsetup sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr sys-kernel/installkernel"
fi
KERNEL=sys-kernel/gentoo-kernel-bin
allowed=$SOURCE_OK
case $GENTOO_METAL in
no) ;;
yes)
    case $GENTOO_INIT/$LAYOUT in
    systemd/luks-esp|openrc/efi-btrfs) ;;
    *) echo "GENTOO_METAL=yes is gentoo-systemd's install (luks-esp) or OpenRC on btrfs (efi-btrfs), not $GENTOO_INIT on $LAYOUT"; false ;;
    esac
    ;;
*) echo "GENTOO_METAL=$GENTOO_METAL: yes or no"; false ;;
esac
# The boot setup: GRUB by grub-install and installkernel's grub layout
# (gentoo, gentoo-systemd, the metal ones), GRUB with installkernel's
# compat layout and grub-mkconfig run here (gentoo-btrfs), or systemd-boot
# (efi-root and efi-uki: its bls or uki layout).
BOOT=grub INITRD=dracut
case $GENTOO_INIT/$LAYOUT in
    openrc/efi-lvm|systemd/luks-esp) ;;
    # gentoo-luks: gentoo's, and cryptsetup (dracut's crypt, OpenRC's dmcrypt).
    openrc/efi-luks-lvm) PACKAGES="$PACKAGES sys-fs/cryptsetup" ;;
    # gentoo-ugrd: btrfs-progs, cryptsetup and ugrd, no LVM or XFS.
    openrc/efi-luks-btrfs)
        PACKAGES="sys-fs/btrfs-progs sys-fs/cryptsetup sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr net-misc/dhcpcd net-dns/avahi sys-kernel/installkernel sys-kernel/ugrd"
        INITRD=ugrd ;;
    openrc/efi-btrfs)
        # No LVM and no XFS: btrfs-progs instead (avahi comes below).
        PACKAGES="sys-fs/btrfs-progs sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr net-misc/dhcpcd sys-kernel/installkernel"
        # gentoo-btrfs: avahi (its services, as gentoo's) and the early
        # microcode image; installkernel's compat layout.
        [[ $GENTOO_METAL == yes ]] || { PACKAGES="$PACKAGES net-dns/avahi sys-firmware/intel-microcode"; BOOT=compat; } ;;
    systemd/efi-root) PACKAGES="sys-fs/dosfstools sys-boot/efibootmgr sys-kernel/installkernel" BOOT=bls ;;
    systemd/efi-uki) PACKAGES="sys-fs/dosfstools sys-boot/efibootmgr sys-kernel/installkernel" BOOT=uki ;;
    *) echo "gentoo.sh installs OpenRC on efi-lvm, efi-btrfs, efi-luks-lvm or efi-luks-btrfs, or systemd on luks-esp, efi-root or efi-uki, not $GENTOO_INIT on $LAYOUT"; false ;;
esac
if [[ $GENTOO_METAL == yes ]]; then
    PACKAGES="$PACKAGES sys-kernel/linux-firmware sys-apps/dbus net-dns/avahi"
    allowed="$allowed $METAL_SOURCE_OK"
fi
# What one boot setup alone needs from source (the first builds of these
# guests stopped on them, 2026-12-26), as in-guest.sh allows them by what is
# installed.  gentoo-btrfs: the microcode image, of which the binhost has no
# build, nor of the tool that makes it.  gentoo-sdboot and gentoo-uki:
# systemd[boot]'s build needs pyelftools, no binary of which was offered.
# gentoo-ugrd: ugrd itself.
case $BOOT in
compat) allowed="$allowed sys-firmware/intel-microcode sys-apps/iucode_tool" ;;
bls|uki) allowed="$allowed dev-python/pyelftools" ;;
esac
[[ $INITRD != ugrd ]] || allowed="$allowed sys-kernel/ugrd"

mkfs_root "$ROOT_PART"
if [[ $LAYOUT == efi-btrfs || $LAYOUT == efi-luks-btrfs ]]; then
    # The subvolumes made at the top level, then each mounted where it goes.
    mount -t btrfs "$ROOT_PART" "$ROOT_MNT"
    btrfs subvolume create "$ROOT_MNT/@"
    btrfs subvolume create "$ROOT_MNT/@home"
    umount "$ROOT_MNT"
    mount -t btrfs -o noatime,subvol=@ "$ROOT_PART" "$ROOT_MNT"
    mount -t btrfs --mkdir -o noatime,subvol=@home "$ROOT_PART" "$ROOT_MNT/home"
else
    mount -t "$ROOT_FS" "$ROOT_PART" "$ROOT_MNT"
fi
mount_boot
if [[ $GENTOO_METAL == no ]]; then
    curl -fsS "$SERVER/rootfs.tar.xz" | bsdtar -xpf - --numeric-owner -C "$ROOT_MNT"
else
    # The handbook's tar options (GNU tar's), from the drive.
    tar -xpJf "$STAGE3" --xattrs --xattrs-include='*.*' --numeric-owner -C "$ROOT_MNT"
fi
grep -q "^ID='\?gentoo'\?$" "$ROOT_MNT/etc/os-release" || { echo "/etc/os-release doesn't say Gentoo"; false; }
case $GENTOO_INIT in
openrc) [[ -x $ROOT_MNT/sbin/openrc ]] || { echo "the stage3 has no OpenRC"; false; } ;;
systemd) [[ -x $ROOT_MNT/usr/lib/systemd/systemd ]] || { echo "the stage3 has no systemd"; false; } ;;
*) echo "GENTOO_INIT=$GENTOO_INIT: openrc or systemd"; false ;;
esac
cp -L /etc/resolv.conf "$ROOT_MNT/etc/resolv.conf"
# gentoo-luks's second LUKS2: LUKS_KEY (the passphrase a person would
# type, and BackShot1's drive key) in one slot, a key file of its own on /
# (64 random bytes, root's only, as cryptroot's) in another, which dmcrypt
# opens it with; then ext4 in it at /srv/data.  common.sh's finish closes it.
if [[ -n ${DATA_PART:-} ]]; then
    install -d -m 700 "$ROOT_MNT/etc/cryptsetup-keys.d"
    (umask 0377; head -c 64 /dev/urandom >"$ROOT_MNT/etc/cryptsetup-keys.d/cryptdata.key")
    printf '%s' "$LUKS_KEY" | cryptsetup -q luksFormat --type luks2 --key-file - "$DATA_PART"
    printf '%s' "$LUKS_KEY" | cryptsetup luksAddKey --key-file - "$DATA_PART" "$ROOT_MNT/etc/cryptsetup-keys.d/cryptdata.key"
    cryptsetup open --key-file "$ROOT_MNT/etc/cryptsetup-keys.d/cryptdata.key" "$DATA_PART" cryptdata
    mkfs.ext4 -q -F /dev/mapper/cryptdata
    mount -t ext4 --mkdir /dev/mapper/cryptdata "$ROOT_MNT/srv/data"
fi

api_mounts() {
    mount -t proc -o nosuid,noexec,nodev proc "$ROOT_MNT/proc"
    mount -t sysfs -o nosuid,noexec,nodev,ro sys "$ROOT_MNT/sys"
    mount -t devtmpfs -o mode=0755,nosuid udev "$ROOT_MNT/dev"
    mount -t devpts -o mode=0620,gid=5,nosuid,noexec devpts "$ROOT_MNT/dev/pts"
    mount -t tmpfs -o mode=1777,nosuid,nodev shm "$ROOT_MNT/dev/shm"
    mount --bind --make-private /run "$ROOT_MNT/run"
}
api_mounts
# The chroot's own environment, not the live system's.  EMERGE_DEFAULT_OPTS
# only here: the guest's make.conf stays as the Thinkpad's.
in_gentoo() {
    chroot "$ROOT_MNT" /usr/bin/env -i HOME=/root TERM=dumb LC_ALL=C.UTF-8 \
        PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
        EMERGE_DEFAULT_OPTS="--color=n --nospinner --quiet-build=y" "$@"
}

# The Thinkpad's make.conf additions (MAKEOPTS for this VM's 4 CPUs, or
# the real machine's) and package.use.
if [[ $GENTOO_METAL == no ]]; then
    made_by="BackOtter's gentoo test guest (testvm/bootstrap/gentoo.sh), as the
# BackShot1 Thinkpad: binary packages first, UEFI."
    make_jobs=4
else
    made_by="BackOtter's gentoo-bootstrap.sh (testvm/realworld), as its gentoo-systemd
# test guest: binary packages first, UEFI."
    [[ $GENTOO_INIT == systemd ]] || made_by="BackOtter's gentoo-bootstrap.sh (testvm/realworld), as its gentoo
# test guest on btrfs: binary packages first, UEFI."
    make_jobs=$(nproc)
fi
cat >>"$ROOT_MNT/etc/portage/make.conf" <<EOF

# $made_by
MAKEOPTS="-j$make_jobs -l$make_jobs"
FEATURES="\${FEATURES} getbinpkg binpkg-request-signature"
ACCEPT_LICENSE="-* @FREE @BINARY-REDISTRIBUTABLE"
GRUB_PLATFORMS="efi-64"
EOF
mkdir -p "$ROOT_MNT/etc/portage/package.use"
# installkernel's USE picks its layout (its /usr/lib/kernel/install.conf):
# grub with grub, compat with neither grub nor systemd-boot, bls with
# systemd-boot, uki with uki.  systemd-boot is sys-apps/systemd[boot].
case $BOOT in
grub) ik_use="$INITRD grub" ;;
compat) ik_use="dracut" ;;
bls) ik_use="dracut systemd systemd-boot" ;;
uki) ik_use="systemd systemd-boot uki" ;;
esac
cat >"$ROOT_MNT/etc/portage/package.use/gentoo-guest" <<EOF
sys-kernel/installkernel $ik_use
net-dns/avahi -gtk -qt5 -qt6 -python -mono -introspection
sys-fs/lvm2 lvm
EOF
case $BOOT in
grub) [[ $GENTOO_INIT == openrc ]] || echo 'sys-apps/systemd cryptsetup' >>"$ROOT_MNT/etc/portage/package.use/gentoo-guest" ;;
compat) echo 'sys-firmware/intel-microcode initramfs' >>"$ROOT_MNT/etc/portage/package.use/gentoo-guest" ;;
bls) echo 'sys-apps/systemd boot' >>"$ROOT_MNT/etc/portage/package.use/gentoo-guest" ;;
uki) printf '%s\n' 'sys-apps/systemd boot' 'sys-kernel/gentoo-kernel-bin generic-uki -initramfs' >>"$ROOT_MNT/etc/portage/package.use/gentoo-guest" ;;
esac

in_gentoo emerge-webrsync
echo "BACKOTTER-GENTOO-TREE: $(cat "$ROOT_MNT/var/db/repos/gentoo/metadata/timestamp.chk")"
in_gentoo getuto

# source_builds: CATEGORY/NAME of each "[ebuild" line of emerge -p's plan on
# stdin (the version is the last -VERSION[-rN] of the name).
source_builds() {
    sed -n 's/^\[ebuild[^]]*\] *\([^ ]*\).*/\1/p' | sed -E 's/:.*//; s/-[0-9]+(\.[0-9]+)*[a-z]?(_(alpha|beta|pre|rc|p)[0-9]*)*(-r[0-9]+)?$//'
}
# plan_ok EMERGE-ARGS...: emerge -p made its plan of them with the binhost's
# index, and has no source build outside SOURCE_OK.  The index, not a
# "[binary" line: systemd[boot]'s plan is two allowed source builds and no
# more.  Portage keeps the index it fetched in /var/cache/edb/binhost, and
# leaves an older copy there when a fetch fails: so that goes first.
plan_ok() {
    rm -rf "$ROOT_MNT/var/cache/edb/binhost"
    in_gentoo emerge -p "$@" >"$GENTOO_TMP/plan"
    cat "$GENTOO_TMP/plan"
    grep -Eq '^\[(binary|ebuild)' "$GENTOO_TMP/plan" || { echo "emerge -p $* plans no package"; false; }
    grep -rqs '^CPV: ' "$ROOT_MNT/var/cache/edb/binhost" || { echo "emerge -p $* fetched no index of binary packages: no binhost?"; false; }
    bad=$(source_builds <"$GENTOO_TMP/plan" | grep -vxF -f <(printf '%s\n' $allowed) || true)
    [[ -z $bad ]] || { echo "source builds outside SOURCE_OK:" $bad; false; }
}
if [[ $GENTOO_INIT == systemd ]]; then
    # systemd again, with USE=cryptsetup (the stage3's has none).
    plan_ok --oneshot --newuse sys-apps/systemd
    in_gentoo emerge --oneshot --newuse sys-apps/systemd
fi
# gentoo-btrfs: two slots, the newest gentoo-kernel-bin the tree offers and
# the newest of the series before it (6.18.65 and 6.12.x, say): the tree
# keeps the older long-term series, where it drops a series' older
# versions soon.  OLDER is installed --oneshot, as an owner keeps a kernel
# that depclean hasn't removed yet.
OLDER=""
if [[ $BOOT == compat ]]; then
    NEWEST=$(in_gentoo portageq best_visible / ebuild "$KERNEL" || true)
    series=${NEWEST#"$KERNEL"-}; series=${series%%-r[0-9]*}; series=${series%.*}
    [[ -n $NEWEST && $series == [0-9]*.[0-9]* ]] || { echo "portageq has no visible $KERNEL"; false; }
    OLDER=$(in_gentoo portageq best_visible / ebuild "<$KERNEL-$series" || true)
    [[ -n $OLDER ]] || { echo "portageq has no visible $KERNEL older than series $series: one slot only"; false; }
    echo "BACKOTTER-GENTOO-KERNELS: $NEWEST $OLDER"
fi
plan_ok --noreplace $PACKAGES $KERNEL ${OLDER:+"=$OLDER"}

in_gentoo emerge --noreplace $PACKAGES

# fstab as the Thinkpad's (by UUID, noatime, the ESP root's only).  An
# ESP as /boot holds the initramfs, and with it the LUKS key: FAT has no
# modes of its own, so umask=0077 keeps it root's only there too.
uuid() { blkid -s UUID -o value "$1"; }
if [[ $LAYOUT == efi-lvm ]]; then
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /efi   vfat  umask=0077          0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      $ROOT_FS  defaults,noatime    0 1
UUID=$(uuid "$HOME_PART")  /home  xfs   defaults,noatime    0 2
EOF
elif [[ $LAYOUT == efi-btrfs ]]; then
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /efi   vfat  umask=0077          0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      btrfs  defaults,noatime,subvol=@      0 0
UUID=$(uuid "$ROOT_PART")  /home  btrfs  defaults,noatime,subvol=@home  0 0
EOF
elif [[ $LAYOUT == efi-luks-lvm ]]; then
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /efi   vfat  umask=0077          0 2
UUID=$(uuid "$BOOT_PART")  /boot  ext4  defaults,noatime    0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      $ROOT_FS  defaults,noatime    0 1
UUID=$(uuid "$HOME_PART")  /home  xfs   defaults,noatime    0 2
UUID=$(uuid /dev/mapper/cryptdata)  /srv/data  ext4  defaults,noatime  0 2
EOF
elif [[ $LAYOUT == efi-luks-btrfs ]]; then
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /efi   vfat  umask=0077          0 2
UUID=$(uuid "$BOOT_PART")  /boot  ext4  defaults,noatime    0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      btrfs  defaults,noatime,subvol=@      0 0
UUID=$(uuid "$ROOT_PART")  /home  btrfs  defaults,noatime,subvol=@home  0 0
EOF
elif [[ $LAYOUT == efi-root || $LAYOUT == efi-uki ]]; then
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /efi   vfat  umask=0077          0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      $ROOT_FS  defaults,noatime    0 1
EOF
else
    cat >"$ROOT_MNT/etc/fstab" <<EOF
UUID=$(uuid "$ESP_PART")  /boot  vfat  umask=0077          0 2
UUID=$(uuid "$SWAP_PART")  none   swap  sw                  0 0
UUID=$(uuid "$ROOT_PART")  /      $ROOT_FS  defaults,noatime    0 1
EOF
fi
# LUKS: crypttab names the key file, which dracut copies into the
# initramfs (install_items: its host-only crypttab is the one for /, the
# key file a file of the host's like any other), where systemd-cryptsetup
# opens / with it.  rd.luks.uuid on the command line names the volume;
# crypttab's name for it, cryptroot, wins.  GENTOO_METAL: no key file, so
# systemd-cryptsetup asks for the passphrase (key field none).
# gentoo-luks: crypttab and the key file as gentoo-systemd's, for dracut's
# crypt module without systemd (cryptroot-ask reads crypttab's key file
# from the image), and dmcrypt's entry for the data volume.  gentoo-ugrd:
# ugrd's config.toml instead of crypttab, and no rd.luks.uuid (ugrd opens
# what its config names).
LUKS_CMDLINE=""
if [[ $INITRD == ugrd ]]; then
    install -d -m 700 "$ROOT_MNT/etc/cryptsetup-keys.d"
    (umask 0377; printf '%s' "$LUKS_KEY" >"$ROOT_MNT/etc/cryptsetup-keys.d/cryptroot.key")
    mkdir -p "$ROOT_MNT/etc/ugrd"
    cat >"$ROOT_MNT/etc/ugrd/config.toml" <<EOF
# BackOtter's gentoo-ugrd test guest (testvm/bootstrap/gentoo.sh): ugrd
# opens / (LUKS2, btrfs @) with the key file it puts in the image.
[cryptsetup.cryptroot]
uuid = "$(uuid "$LUKS_PART")"
key_file = "/etc/cryptsetup-keys.d/cryptroot.key"
include_key = true
EOF
elif [[ -n $LUKS_PART ]]; then
    if [[ $GENTOO_METAL == no ]]; then
        install -d -m 700 "$ROOT_MNT/etc/cryptsetup-keys.d"
        (umask 0377; printf '%s' "$LUKS_KEY" >"$ROOT_MNT/etc/cryptsetup-keys.d/cryptroot.key")
        printf 'cryptroot\tUUID=%s\t/etc/cryptsetup-keys.d/cryptroot.key\tluks,discard\n' "$(uuid "$LUKS_PART")" >"$ROOT_MNT/etc/crypttab"
        mkdir -p "$ROOT_MNT/etc/dracut.conf.d"
        echo 'install_items+=" /etc/cryptsetup-keys.d/cryptroot.key "' >"$ROOT_MNT/etc/dracut.conf.d/10-backotter-luks.conf"
    else
        printf 'cryptroot\tUUID=%s\tnone\tluks,discard\n' "$(uuid "$LUKS_PART")" >"$ROOT_MNT/etc/crypttab"
    fi
    LUKS_CMDLINE=" rd.luks.uuid=$(uuid "$LUKS_PART")"
fi
if [[ -n ${DATA_PART:-} ]]; then
    cat >>"$ROOT_MNT/etc/conf.d/dmcrypt" <<EOF

# BackOtter's gentoo-luks test guest: the data volume (/srv/data), its key
# file on /.
target=cryptdata
source='UUID=$(uuid "$DATA_PART")'
key='/etc/cryptsetup-keys.d/cryptdata.key'
EOF
fi
echo "$GUEST_NAME" >"$ROOT_MNT/etc/hostname"
[[ $GENTOO_INIT != openrc ]] || sed -i "s/^hostname=.*/hostname=\"$GUEST_NAME\"/" "$ROOT_MNT/etc/conf.d/hostname"
printf '127.0.0.1\tlocalhost\n::1\t\tlocalhost\n127.0.1.1\t%s\n' "$GUEST_NAME" >"$ROOT_MNT/etc/hosts"
ln -sf ../usr/share/zoneinfo/UTC "$ROOT_MNT/etc/localtime"
install_ssh_key "$ROOT_MNT"
printf 'root:%s\n' "$ROOT_PASSWORD_HASH" | in_gentoo chpasswd -e

if [[ $GENTOO_INIT == openrc ]]; then
    # OpenRC: the Thinkpad's services (lvm in boot, for lvm2[lvm]), and a
    # getty on the serial console.  efi-btrfs: no lvm service; on a real
    # machine (GENTOO_METAL) no getty either (it may have no serial port).
    services="sshd dhcpcd dbus avahi-daemon"
    if [[ $GENTOO_METAL == no ]]; then
        ln -sfn agetty "$ROOT_MNT/etc/init.d/agetty.ttyS0"
        printf 'baud="115200"\nterm_type="vt100"\n' >"$ROOT_MNT/etc/conf.d/agetty.ttyS0"
        [[ $LAYOUT == efi-btrfs || $LAYOUT == efi-luks-btrfs ]] || in_gentoo rc-update add lvm boot
        [[ -z ${DATA_PART:-} ]] || in_gentoo rc-update add dmcrypt boot
        services="$services agetty.ttyS0"
    fi
    for s in $services; do in_gentoo rc-update add $s default; done
else
    # systemd: sshd, DHCP on the wired NIC by networkd, DNS by resolved (its
    # stub resolv.conf, linked at the end); the serial getty comes from
    # console=ttyS0.  A machine-id now, so that the first boot isn't
    # systemd's first boot (systemd-firstboot's questions).
    mkdir -p "$ROOT_MNT/etc/systemd/network"
    printf '[Match]\nName=en* eth*\n\n[Network]\nDHCP=yes\n' >"$ROOT_MNT/etc/systemd/network/50-wired.network"
    in_gentoo systemd-machine-id-setup
    in_gentoo systemctl enable sshd.service systemd-networkd.service systemd-resolved.service
    mkdir -p "$ROOT_MNT/etc/systemd/resolved.conf.d"
    if [[ $GENTOO_METAL == no ]]; then
        # No DNSSEC checks in resolved, in a guest: the DNS server that QEMU's
        # user network gives it (10.0.2.3) may not pass the signatures on.
        # resolved's default (allow-downgrade) then refuses signed names, such
        # as keys.gentoo.org ("no-signature"), and emerge --sync can't refresh
        # its keys (gentoo-sdboot, 2026-12-26).  Portage still checks the
        # tree's and the packages' own signatures.  A real machine
        # (GENTOO_METAL) keeps the default.
        printf '[Resolve]\nDNSSEC=no\n' >"$ROOT_MNT/etc/systemd/resolved.conf.d/10-backotter-dnssec.conf"
    else
        # avahi answers for HOSTNAME.local (BackShot1 reaches the machine
        # so), and resolved leaves mDNS to it.  dbus by its socket, if its
        # package left that to be enabled.
        printf '[Resolve]\nMulticastDNS=no\n' >"$ROOT_MNT/etc/systemd/resolved.conf.d/10-backotter-mdns.conf"
        in_gentoo systemctl enable avahi-daemon.service
        if [[ $(in_gentoo systemctl is-enabled dbus.socket 2>/dev/null || true) == disabled ]]; then
            in_gentoo systemctl enable dbus.socket
        fi
    fi
fi

# GRUB, then the kernel: installkernel runs dracut (host-only, as
# /usr/lib/dracut/dracut.conf.d/01-gentoo.conf has it) and grub-mkconfig.
# The install VM boots by BIOS: no EFI variables to write.  So GRUB under
# its own name, as the Thinkpad's, and again at the fallback path
# (EFI/BOOT/BOOTX64.EFI) that the firmware boots with no boot entries, as
# vm-run --uefi's does.  (GENTOO_METAL: gentoo-bootstrap.sh makes the NVRAM
# entry afterwards, with the stick's efibootmgr.)
# gentoo-systemd pins installkernel's layout in /etc/kernel/install.conf
# (read instead of /usr/lib/kernel's, whole, by installkernel and by
# systemd's kernel-install alike).  gentoo-btrfs (compat): installkernel
# runs dracut only, and grub-mkconfig is run here once the kernels are in.
# gentoo-sdboot and gentoo-uki (bls, uki): systemd-boot, by bootctl install
# into EFI/systemd and the fallback path alike, with no EFI variables
# either; installkernel's own install.conf (USE's), not pinned.  bootctl's
# and kernel-install's check that /efi is an ESP is relaxed: the live
# system's udev, not the chroot's, knows the partition.
case $LAYOUT in efi-lvm|efi-btrfs|efi-root|efi-uki|efi-luks-lvm|efi-luks-btrfs) efi=/efi ;; *) efi=/boot ;; esac
if [[ $BOOT == grub || $BOOT == compat ]]; then
    cat >>"$ROOT_MNT/etc/default/grub" <<EOF
GRUB_CMDLINE_LINUX="$SERIAL_CMDLINE$LUKS_CMDLINE"
GRUB_TIMEOUT=2
EOF
    if [[ $GENTOO_INIT == systemd ]]; then
        mkdir -p "$ROOT_MNT/etc/kernel"
        printf 'layout=grub\ninitrd_generator=dracut\nuki_generator=none\n' >"$ROOT_MNT/etc/kernel/install.conf"
    fi
    in_gentoo grub-install --target=x86_64-efi --efi-directory=$efi --bootloader-id=gentoo --no-nvram
    in_gentoo grub-install --target=x86_64-efi --efi-directory=$efi --removable
else
    # bls: kernel-install writes each loader entry's options from
    # /etc/kernel/cmdline (else from the live system's /proc/cmdline).
    if [[ $BOOT == bls ]]; then
        mkdir -p "$ROOT_MNT/etc/kernel"
        echo "root=UUID=$(uuid "$ROOT_PART") ro $SERIAL_CMDLINE" >"$ROOT_MNT/etc/kernel/cmdline"
    fi
    in_gentoo env SYSTEMD_RELAX_ESP_CHECKS=1 bootctl install --no-variables --esp-path=$efi
fi
case $BOOT in
grub) in_gentoo emerge --noreplace $KERNEL ;;
compat)
    in_gentoo emerge --noreplace $KERNEL
    in_gentoo emerge --oneshot --noreplace "=$OLDER"
    # The newest one's files installed again: installkernel keeps the ones
    # it replaces as vmlinuz-KV.old, initramfs-KV.img.old, ...
    in_gentoo emerge --config "=$NEWEST"
    in_gentoo grub-mkconfig -o /boot/grub/grub.cfg
    ;;
bls|uki) in_gentoo env SYSTEMD_RELAX_ESP_CHECKS=1 emerge --noreplace $KERNEL ;;
esac
mods=("$ROOT_MNT"/lib/modules/*)
nk=1; [[ $BOOT != compat ]] || nk=2
[[ ${#mods[@]} == "$nk" ]] || { echo "not $nk kernel(s): ${mods[*]}"; false; }
kvs=()
for m in "${mods[@]}"; do check_root_module "$m"; kvs+=("${m##*/}"); done
# KV: the newest (the only one but on gentoo-btrfs).
kv=$(printf '%s\n' "${kvs[@]}" | sort -V | tail -n 1)
# The kernel's name in /boot: installkernel's own script calls it
# vmlinuz-KV; under systemd's kernel-install, its 90-compat.install plugin
# (layout grub) calls it kernel-KV, which grub-mkconfig finds as well.  On
# an ESP that is /boot, grub.cfg's paths are the ESP's own (/kernel-KV);
# with / in btrfs's @, the filesystem's (/@/boot/vmlinuz-KV), and
# rootflags=subvol=@ on the command line.
image=vmlinuz; [[ $GENTOO_INIT == openrc ]] || image=kernel
boot_path='(/boot)?' root_module=lvm
[[ $LAYOUT != efi-btrfs ]] || boot_path=/@/boot root_module=btrfs
# The images: /boot/initramfs-KV.img (grub, compat), the ESP's
# MACHINE-ID/KV/initrd (bls), none (uki: the generic UKI has its own).
images=()
if [[ $BOOT == grub || $BOOT == compat ]]; then
    for k in "${kvs[@]}"; do
        for f in $image-$k initramfs-$k.img; do [[ -s $ROOT_MNT/boot/$f ]] || { echo "no /boot/$f"; false; }; done
        grep -Eq "^[[:space:]]*linux[[:space:]]+$boot_path/$image-$k " "$ROOT_MNT/boot/grub/grub.cfg" || { echo "grub.cfg has no $k"; false; }
        [[ $INITRD == ugrd ]] || images+=("/boot/initramfs-$k.img")
    done
    if [[ $LAYOUT == efi-btrfs || $LAYOUT == efi-luks-btrfs ]]; then
        grep -Eq "^[[:space:]]*linux[[:space:]].* rootflags=subvol=@( |\$)" "$ROOT_MNT/boot/grub/grub.cfg" ||
            { echo "grub.cfg's linux line has no rootflags=subvol=@"; false; }
    fi
else
    mid=$(cat "$ROOT_MNT/etc/machine-id")
    for f in EFI/systemd/systemd-bootx64.efi EFI/BOOT/BOOTX64.EFI; do
        [[ -s $ROOT_MNT$efi/$f ]] || { echo "bootctl install left no $efi/$f"; false; }
    done
    ! compgen -G "$ROOT_MNT/boot/initramfs-*" >/dev/null || { echo "an initramfs in /boot: not installkernel's $BOOT layout"; false; }
fi
if [[ $BOOT == compat ]]; then
    for f in vmlinuz-$kv.old initramfs-$kv.img.old intel-uc.img; do [[ -s $ROOT_MNT/boot/$f ]] || { echo "no /boot/$f"; false; }; done
    grep -Eq "^[[:space:]]*initrd[[:space:]]+$boot_path/intel-uc\.img " "$ROOT_MNT/boot/grub/grub.cfg" ||
        { echo "grub.cfg's initrd lines don't start with intel-uc.img"; false; }
    [[ ! -e $ROOT_MNT/etc/kernel/install.conf ]] || { echo "an /etc/kernel/install.conf: not the owner-less compat layout"; false; }
fi
if [[ $BOOT == bls ]]; then
    # kernel-install's: the entry MACHINE-ID-KV.conf naming MACHINE-ID/KV/linux
    # and initrd, with /etc/kernel/cmdline's root=.
    entry=$ROOT_MNT$efi/loader/entries/$mid-$kv.conf
    [[ -s $entry ]] || { echo "no loader entry $efi/loader/entries/$mid-$kv.conf"; false; }
    for f in linux initrd; do
        [[ -s $ROOT_MNT$efi/$mid/$kv/$f ]] || { echo "no $efi/$mid/$kv/$f"; false; }
        grep -Eq "^$f[[:space:]]+/$mid/$kv/$f\$" "$entry" || { echo "the loader entry names no /$mid/$kv/$f"; false; }
    done
    grep -Eq "^options[[:space:]].*root=UUID=$(uuid "$ROOT_PART")( |\$)" "$entry" || { echo "the loader entry's options have no root=UUID"; false; }
    images+=("$efi/$mid/$kv/initrd")
    root_module=systemd
fi
if [[ $BOOT == uki ]]; then
    ukis=("$ROOT_MNT$efi"/EFI/Linux/*"$kv"*.efi)
    [[ -s ${ukis[0]} ]] || { echo "no generic UKI for $kv in $efi/EFI/Linux"; false; }
    [[ ! -e $ROOT_MNT$efi/$mid/$kv/initrd ]] || { echo "an initrd made for $kv: not the generic UKI alone"; false; }
fi
for i in "${images[@]}"; do
    # Not grep -q: lsinitrd, cut off by its exit, would fail the pipe.
    in_gentoo lsinitrd -m "$i" >"$GENTOO_TMP/modules"
    grep -x $root_module "$GENTOO_TMP/modules" >/dev/null || { echo "${i##*/} ($i) has no $root_module module"; false; }
done
if [[ $INITRD == ugrd ]]; then
    # ugrd's image (a compressed cpio; the live system's bsdtar reads it):
    # the key file config.toml includes, cryptsetup, and btrfs's module
    # unless the kernel has it built in.
    bsdtar -tf "$ROOT_MNT/boot/initramfs-$kv.img" >"$GENTOO_TMP/files"
    want=('etc/cryptsetup-keys\.d/cryptroot\.key' 'cryptsetup')
    grep -qs kernel/fs/btrfs/btrfs.ko "$ROOT_MNT/lib/modules/$kv/modules.builtin" || want+=('btrfs\.ko(\.[a-z]+)?')
    for f in "${want[@]}"; do
        grep -E -- "(^|/)$f\$" "$GENTOO_TMP/files" >/dev/null || { echo "ugrd's initramfs-$kv.img has no ${f//\\/}"; false; }
    done
elif [[ -n $LUKS_PART ]]; then
    # dracut's crypt module, and systemd's with systemd-cryptsetup (or,
    # under OpenRC, none: cryptroot-ask).
    for m in crypt $([[ $GENTOO_INIT != systemd ]] || echo systemd); do
        grep -x $m "$GENTOO_TMP/modules" >/dev/null || { echo "initramfs-$kv.img has no $m module"; false; }
    done
    if [[ $GENTOO_INIT == openrc ]]; then
        ! grep -x systemd "$GENTOO_TMP/modules" >/dev/null || { echo "initramfs-$kv.img has systemd's module under OpenRC"; false; }
    fi
    in_gentoo lsinitrd "/boot/initramfs-$kv.img" >"$GENTOO_TMP/files"
    want=(' etc/crypttab' '/systemd-cryptsetup')
    [[ $GENTOO_INIT == systemd ]] || want=(' etc/crypttab' '/cryptroot-ask')
    [[ $GENTOO_METAL == yes ]] || want=(' etc/cryptsetup-keys.d/cryptroot.key' "${want[@]}")
    for f in "${want[@]}"; do
        grep -E -- "$f( |$)" "$GENTOO_TMP/files" >/dev/null || { echo "initramfs-$kv.img has no${f/\// .../}"; false; }
    done
    if [[ $GENTOO_METAL == yes ]]; then
        # No key in it, and its crypttab asks for the passphrase (dracut's
        # host-only copy names the device /dev/disk/by-uuid/UUID).
        ! grep -E -- 'cryptsetup-keys\.d/' "$GENTOO_TMP/files" >/dev/null || { echo "initramfs-$kv.img has a key file"; false; }
        in_gentoo lsinitrd -f etc/crypttab "/boot/initramfs-$kv.img" >"$GENTOO_TMP/crypttab"
        grep -E "^cryptroot[[:space:]]+(UUID=|/dev/disk/by-uuid/)$(uuid "$LUKS_PART")[[:space:]]+none[[:space:]]" "$GENTOO_TMP/crypttab" >/dev/null ||
            { echo "initramfs-$kv.img's crypttab doesn't ask for cryptroot's passphrase"; false; }
    fi
    grep -q "^[[:space:]]*linux[[:space:]].* rd\.luks\.uuid=$(uuid "$LUKS_PART")" "$ROOT_MNT/boot/grub/grub.cfg" ||
        { echo "grub.cfg's linux line has no rd.luks.uuid"; false; }
    # Not dracut's own choice of path, /boot/MACHINE-ID/K/initrd, which it
    # takes when /boot/loader/entries and /boot/MACHINE-ID exist.  (An
    # OpenRC install, gentoo-luks, may have no /etc/machine-id.)
    mid=$(cat "$ROOT_MNT/etc/machine-id" 2>/dev/null || true)
    [[ ! -e $ROOT_MNT/boot/loader/entries && ( -z $mid || ! -e $ROOT_MNT/boot/$mid ) ]] ||
        { echo "kernel-install made a BLS layout in /boot"; false; }
fi
# ping: cap_net_raw (getcap, the live system's: the Arch ISO has libcap),
# or setuid root (owner uid 0, setuid bit).  Prints which held.
ping_privilege() {
    local caps='' uid
    ! command -v getcap >/dev/null || caps=$(getcap "$1")
    uid=$(stat -c %u "$1") || return
    if [[ $caps == *cap_net_raw* ]]; then echo "cap_net_raw ($caps)"
    elif [[ $uid == 0 && -u $1 ]]; then echo "setuid root ($(stat -c '%a %U' "$1"))"
    else echo "$1 has neither cap_net_raw nor setuid root (${caps:-no file capability}; $(stat -c '%a uid %u' "$1"))" >&2; false
    fi
}
ping_held=$(ping_privilege "$ROOT_MNT/usr/bin/ping")

# What docs/design/gentoo.md's G1 settles, for the record.
echo "== facts"
echo "ping: $ping_held"
cat "$ROOT_MNT/usr/lib/kernel/install.conf" "$ROOT_MNT/etc/kernel/install.conf" 2>/dev/null | grep -v '^#' | grep . || true
ls -l "$ROOT_MNT/boot" "$ROOT_MNT/lib/modules/$kv" "$ROOT_MNT$efi"/EFI/*
# (gentoo-uki has no dracut: nothing on it makes an initramfs.)
[[ $BOOT == uki || $INITRD == ugrd ]] || in_gentoo dracut --version
if [[ $INITRD == ugrd ]]; then
    ls -d "$ROOT_MNT"/var/db/pkg/sys-kernel/ugrd-[0-9]*
    cat "$ROOT_MNT/etc/ugrd/config.toml"
fi
[[ -z ${DATA_PART:-} ]] || grep -v '^#' "$ROOT_MNT/etc/conf.d/dmcrypt" | grep .
echo "source-built:"; for d in "$ROOT_MNT"/var/db/pkg/*/*/; do [[ -e ${d}BINPKGMD5 ]] || echo "  ${d#"$ROOT_MNT"/var/db/pkg/}"; done
[[ $BOOT != grub && $BOOT != compat ]] || ls "$(ls -d "$ROOT_MNT"/var/db/pkg/sys-boot/grub-[0-9]*/)"
if [[ $GENTOO_INIT == openrc ]]; then
    in_gentoo rc-update show
else
    in_gentoo systemctl list-unit-files --state=enabled --no-pager
    if [[ $BOOT == grub ]]; then
        grep -h CMDLINE "$ROOT_MNT/etc/default/grub"
    else
        # systemd-boot's: loader.conf, the entries, the ESP's tree.
        cat "$ROOT_MNT/etc/kernel/cmdline" "$ROOT_MNT$efi"/loader/loader.conf "$ROOT_MNT$efi"/loader/entries/*.conf 2>/dev/null || true
        (cd "$ROOT_MNT$efi" && find . -type f | sort)
    fi
    in_gentoo systemctl --version | head -n 2
fi
echo "== end of facts"

rm -rf "$ROOT_MNT"/var/cache/binpkgs/* "$ROOT_MNT"/var/cache/distfiles/*
rm "$ROOT_MNT/etc/resolv.conf"
[[ $GENTOO_INIT == openrc ]] || ln -s ../run/systemd/resolve/stub-resolv.conf "$ROOT_MNT/etc/resolv.conf"
# Daemons the chroot left running (gpg's agents, from getuto and Portage's
# signature checks) would hold / open: this is the install VM's own live
# system, so they are stopped.
for p in /proc/[0-9]*; do
    if [[ $(readlink "$p/root" 2>/dev/null) == "$ROOT_MNT" ]]; then
        echo "stopping $(cat "$p/comm" 2>/dev/null) (pid ${p#/proc/}), left running in the chroot"
        kill "${p#/proc/}" 2>/dev/null || true
    fi
done
sleep 1
umount "$ROOT_MNT/run" "$ROOT_MNT/dev/shm" "$ROOT_MNT/dev/pts" "$ROOT_MNT/dev" "$ROOT_MNT/sys" "$ROOT_MNT/proc"
finish
