#!/bin/bash
# Install Nitrux 7.0.0 (nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso,
# the mesa ISO of 2026-10-08: OpenRC, Hyprland, NX Overlayroot) on a real
# machine from another running Linux (the BackOtter rescue stick), the way
# its own installer, Calamares 3.4.2 with kpmcore 26.04 and
# calamares-settings-nitrux 2.5.3, does "Erase disk" with "Encrypt system",
# for BackShot1 (docs/design/nitrux.md, decision 2).  The installer's exec
# sequence (the ISO's /etc/calamares/settings.conf) is replayed step by step
# from its settings, its module code and the image's own shell steps
# (linker, undebianize: run as the installer runs them), and the tools it
# runs on the live system (sfdisk, mkfs, cryptsetup, rsync, python3's toml)
# are the live system's own: the ISO's casper/filesystem.squashfs under a
# tmpfs overlay, chrooted into, as the live session is.  As root, on the
# rescue, with a wired network:
#
#   nitrux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding ISO or KEYS_DIR, not the
#             stick's
#   ISO       nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso; its size and
#             SHA-512 (the .sha512 Nitrux publishes, its .asc checked with
#             Nitrux's key when the ISO was fetched: docs/design/nitrux.md,
#             N1a) are checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login), ssh_host_ed25519_key{,.pub} (the fixed host key) and
#             disk-passphrase, the volumes' passphrase (printf '%s', no final
#             newline, printable ASCII: the one a person types at the
#             installer's "Encrypt system", and at GRUB's prompt at each boot)
#
# The disk, as Calamares 3.4.2 and kpmcore 26.04 make it (UEFI, GPT; the
# partition module's doAutopartition with partition.conf's partitionLayout,
# luksGeneration luks2, initialSwapChoice small; numbers from their source,
# layout_plan below):
#   p1  at 2 MiB, 100 MiB (efi.recommendedSize), GPT name ESP (efi.label),
#       FAT32 (mkfs.fat -F32 -I -v), no file system label (fatlabel -r),
#       type C12A7328 (ESP flag), /boot/efi, mounted umask=0077
#   then, between the ESP's end and the root's last sector R (below), with
#   T = R - start + 1 sectors: each its own LUKS2 container, GPT type Linux
#   filesystem (kpmcore knows no GPT type for LUKS2), GPT name and inner
#   file system label the entry's name, no end alignment:
#   p2  NX_ROOT    T*23/100 sectors: XFS (mkfs.xfs -f), at /, holding /boot
#   p3  NX_HOME    T*67/100 sectors: f2fs (mkfs.f2fs -f), at /home
#   p4  NX_VAR_LIB T*10/100 sectors: f2fs, at /var/lib
#   p5  SWAP       the rest, R+1 to the last usable sector L (L = the 67th
#       sector from the end, rounded down to the last 512-byte sector of a
#       4 KiB block): LUKS2 holding swap (mkswap; swaplabel "swap"), GPT
#       name SWAP (swapPartitionName).
#   The swap's size S: RAM (sysinfo's totalram) <= 4 GiB: 2 x RAM; <= 8 GiB:
#   8 GiB; else RAM; at most 8 GiB; times 1.1 (rounded); at most a tenth of
#   the space after the ESP.  The swap is made only when that space is more
#   than 15.21 GiB (welcome.conf's requiredStorage) + 600 MiB + S; R = L -
#   (S / sector + 1), rounded down the same way; with no swap R = L.
#   The swap IS encrypted: LUKS2 with the same passphrase (kpmcore's
#   createNewEncryptedPartition, as the layout's).  f2fs: kpmcore's mkfs.f2fs
#   takes no features, so partition.conf's "compression" and "encryption"
#   features set nothing (no -O); the mount options ask for zstd
#   compression all the same (mount.conf).
#   LUKS2: kpmcore's luksFormat (--use-random --key-size 512 --hash sha512
#   --batch-mode --force-password --type luks2, no --pbkdf: Calamares never
#   sets kpmcore's PBKDF), so the passphrase's key slot gets cryptsetup's
#   default for LUKS2, argon2id, at its benchmarked cost (memory up to 1
#   GiB, 2 s); each container is opened as luks-<LUKS UUID>.  luksbootkeyfile
#   (luks2Hash: argon2id) puts /crypto_keyfile.bin (2048 random bytes, mode
#   600) in a second slot of each, with --pbkdf argon2id: both slots are
#   argon2id.
#
# Argon2id and GRUB: GRUB opens NX_ROOT (/boot is on it: grubcfg sets
# GRUB_ENABLE_CRYPTODISK=y and cryptdevice=), so GRUB must derive the
# passphrase slot's argon2id key.  Debian's GRUB 2.14 reads LUKS2 argon2i and
# argon2id (its luks2 module and grub_crypto_argon2); this script does what
# Calamares does and nothing more: it prints the image's GRUB version and
# whether x86_64-efi/argon2.mod is there, and the QEMU rehearsal shows
# whether GRUB unlocks (single-threaded, it needs the slot's whole memory
# cost from the firmware: slow, and unproven on a real machine).
#
# Mounts (mount.conf): / xfs defaults,inode64 (and discard on an SSD),
# /home and /var/lib f2fs defaults,compress_algorithm=zstd:6,compress_chksum,
# atgc,gc_merge,lazytime, the ESP umask=0077, the swap "defaults"; fstab
# writes them, and /tmp a tmpfs when the root's disk is an SSD; crypttab has
# all four containers, each with /crypto_keyfile.bin and "luks";
# openrcdmcryptcfg appends /home's and /var/lib's to /etc/conf.d/dmcrypt
# (target, source=/dev/disk/by-uuid/<LUKS UUID>, key=/crypto_keyfile.bin);
# the initramfs opens / and the swap (resume=) with the key file
# (initramfscfg's encrypt_hook copies it in).  GRUB: grub-install
# --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Nitrux
# --force (an NVRAM entry "Nitrux"; installEFIFallback false: an empty
# EFI/boot only), grub-mkconfig, then undebianize's update-grub (Nitrux's:
# it takes "ro" off the kernel lines).  grubcfg's kernel line:
# grubcfg.conf's kernel_params (overlayroot=tmpfs:swap=1,recurse=0 ...
# quiet), cryptdevice=UUID=<root>:luks-<root>, root=/dev/mapper/luks-<root>,
# splash with Plymouth, resume=/dev/mapper/luks-<swap>, then the image's own
# parameters whose names aren't there yet (grubcfg compares names with the
# kernel_params entry, one string, as "amd_prefcore": the image's others
# come again); it sets only GRUB_CMDLINE_LINUX_DEFAULT, GRUB_DISTRIBUTOR
# 'Nitrux' and GRUB_ENABLE_CRYPTODISK=y: the image has an /etc/default/grub
# and overwrite is false, so grubcfg.conf's "defaults" (GRUB_DEFAULT=saved,
# GRUB_TIMEOUT=0 ...) are not written.
#
# OpenRC's dmcrypt is Nitrux's own /etc/init.d/dmcrypt (boot runlevel): it
# reads /etc/crypttab, not /etc/conf.d/dmcrypt (openrc-run only sources that
# as variables the script doesn't use), and runs "cryptsetup open --key-file
# KEY --try-empty-password OPTIONS SOURCE TARGET" for each line not open yet:
# crypttab's options field "luks" lands before the device.  Rehearsal 4's
# boot showed it opens /home and /var/lib all the same; the replay writes
# what the installer writes.
#
# Then (the rest of the sequence): the user "tester" (zsh, users.conf's
# defaultGroups, those missing made with groupadd), no autologin, the
# fixed BackShot test password TESTER_PASSWORD (the user's, 2026-12-14: one
# password for every BackShot test, fine to log; in no file of the new
# system), yescrypt; root locked (usermod -p '!': setRootPassword false);
# %sudo in /etc/sudoers.d/10-installer; the host name HOSTNAME (the users
# page's field) in /etc/hostname and /etc/hosts; the locale en_US.UTF-8, the time
# zone Europe/Paris, the US keyboard; greetd for Hyprland (the
# displaymanager module's toml rewrite, then nx-SP#04greetd's seds);
# gpu-vendor-check out of the default runlevel; linker; MODULES=dep;
# update-initramfs -k all -c -t; grubcfg; GRUB; packages removes calamares,
# calamares-settings-nitrux, casper, nitrux-live-user, rsync and
# python3-toml (--purge, then autoremove); undebianize (dpkg and apt gone,
# update-grub).  machineid does nothing (systemd, dbus, symlink all false):
# the image's IDs stay.  A stock installer-made system: GRUB asks for the
# passphrase before Linux, the initramfs opens / and the swap with the key
# file and OpenRC's dmcrypt /home and /var/lib (above), so that is the only
# prompt expected (BackShot1 family A, as Peppermint's).
#
# For BackShot1 only, before undebianize (after it there is no dpkg):
# openssh-server (Nitrux has none, nor an OpenRC service for it) from
# Debian's snapshot archive at the image's own snapshot (SNAPSHOT: iso-tool's
# debian.sources when the ISO was built; the image's /var/lib/apt/lists are
# that snapshot's testing), through the target's apt with
# lists of its own in the target's /run, signed-by the image's
# debian-archive-keyring: the InRelease's signature is checked by apt, each
# .deb's size and SHA-256 by this script against those signed lists, then
# dpkg -i in the target (only new packages: any upgrade but openssh-client's
# or any removal stops the run); avahi-daemon, efibootmgr and python3 the
# same way if the image lacks them (bs1-adopt can't install them on
# Nitrux); an OpenRC service "ssh" (openrc-run, sshd daemonizing, in the
# default runlevel), and avahi-daemon's if it has none; Nitrux's
# dnscrypt-proxy moved off port 5353 (below); port 22/tcp in
# firewalld's zone public (/etc/firewalld/zones/public.xml) unless the zone
# lets ssh in already; root by key only over SSH, the fixed host key.  The
# passphrase is read only by cryptsetup, from KEYS_DIR on its stdin: never
# printed, logged, copied or put on a command line, and checked to be in no
# file of the new system's /etc, /root or /boot.  Prints
# BKO-NITRUX-INSTALL-OK.
#
# Where this is not the installer:
#   - the erase before the table (swapoff, holders closed, wipefs, the
#     table's ends zeroed), as the other bootstraps do it; the live
#     session's start-calamares swapoff -a is moot (the rescue enables no
#     swap of the disk); the mount module's swapon of the new swap on the
#     live system is left out (it would swap the rescue onto the disk)
#   - a mount the mount module only warns about (an f2fs or xfs mount the
#     rescue's kernel refuses) stops the run: unpackfs would write into the
#     wrong file system
#   - networkcfg copies the live session's /etc/resolv.conf: the rescue's,
#     as a plain file, stands in; while apt fetches openssh-server the
#     rescue's is bound over it
#   - grub-mkconfig (bootloader) and update-grub (undebianize) run with
#     os-prober off (a /etc/default/grub.d drop-in while they run, gone
#     after), so the stick and the backup drive aren't listed
#   - a policy-rc.d while dpkg runs in the chroot (no daemon started), gone
#     after; the .debs and apt lists live in the target's /run only
#   - the users page's values: login and full name tester, HOSTNAME as the
#     host name, the fixed test password; the locale page's Europe/Paris and
#     en_US.UTF-8; the keyboard page's pc105 us
#   - the swap's size comes from the rescue kernel's MemTotal, which can
#     differ from the live kernel's by a few MiB: it changes S only on a
#     machine with 4 GiB of RAM or less
# What only the ISO can tell is checked here and stops the run when it
# differs: the ISO's size and SHA-512, each installer file this replay was
# written from by its SHA-256 (INSTALLER_SUMS: the settings package's files
# as calamares-settings-nitrux 2.5.3 has them, Calamares 3.4.2's module
# files as upstream's v3.4.2; every mismatch is listed before the run
# stops), the exec sequence, the versions of calamares, kpmcore and
# cryptsetup, the kernel, the branding's bootloaderEntryName; and, as the
# welcome page requires, welcome.conf's requiredRam.  The image's linker and
# undebianize are run as they are, their SHA-256 printed.
#
# Pins checked against the image (the ISO's casper/filesystem.squashfs),
# 2026-12-15, after the first rehearsal stopped at KPMCORE_PKG:
#   - kpmcore's package is libkpmcore13 26.04.0-1 (libkpmcore.so.13), not
#     libkpmcore12: KPMCORE_PKG changed
#   - all 37 INSTALLER_SUMS match: Debian's module files are upstream
#     v3.4.2's, the confs calamares-settings-nitrux 2.5.3's (no replay change)
#   - as pinned: calamares 3.4.2-1.1+b1, cryptsetup and cryptsetup-initramfs
#     2:2.8.6-2, os-release 7.0.0, the exec sequence, kernel_params,
#     bootloaderEntryName, no localecfg/networkcfg/hwclock/initramfscfg conf
#     and no /usr/lib/calamares or /usr/share/calamares/modules, the one
#     kernel 7.2.6-nitrux, /etc/default/grub, linker's /opt/7 and
#     undebianize's update-grub, the shellprocess confs, the live root's and
#     the target's tools, greetd, Hyprland, gpu-vendor-check, firewalld's
#     zone public (it lets ssh in), the keyring, SNAPSHOT (openssh-server
#     and avahi-daemon install there as new packages only)
#   - the image has no ssh-keygen (no openssh-client): it is checked after
#     openssh-server's install, no longer among the image's tools (that
#     check would have stopped the run after the erase)
#   - welcome.conf's requiredRam 4.00 is a required check: now checked
#     before the erase (95 % of it, as the welcome page's checkEnoughRam)
#   - /etc/init.d/dmcrypt is Nitrux's own (above)
# Rehearsal 2 (2026-12-15) stopped in the SSH step: dpkg-deb -f FILE
# Package Version prints "Package: x" lines.  deb_package_version uses
# dpkg-deb --show; the SSH step's other parses are functions with unit
# tests (apt_sim_installs, apt_show_size_sha, which reads all its input).
# Rehearsal 3 stopped at the grub.cfg check: the image's 42_nx_rescue adds a
# rescue entry (root=LABEL=NX_ROOT nx_rescue=1, no overlayroot, found by
# GRUB's search --label NX_ROOT) and 43_intel_xe_mode a submenu (with
# overlayroot): grub_linux_check judges each line and prints it.
# Rehearsal 5: avahi-daemon couldn't bind *:5353 ("Detected another IPv4
# mDNS stack", "bind() failed: Address already in use", both families):
# Nitrux's dnscrypt-proxy listens on 127.0.0.1:5353 and [::1]:5353 (its
# nitrux-dnscrypt-proxy.toml; NetworkManager's dnsmasq forwards there), a
# Go socket without SO_REUSEADDR.  Nothing in the image answers mDNS (no
# avahi-daemon, mdnsd, systemd-resolved or kdeconnectd; only avahi's
# client libraries and an AppArmor profile for an absent mdnsd), so avahi
# stays and dnscrypt-proxy moves to DNSCRYPT_PORT on the same loopback
# addresses (dnscrypt_move_port): the one change to Nitrux's own
# configuration for BackShot1's mDNS.

set -euo pipefail
USAGE="usage: nitrux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME"
ISO_SHA512=1959bc456778c8bd93834bd4248ed42c97b48be06c7b329e144e200607941b62e4db8e42e906d4e2b7fbbce4baabb1d9319d1bb8af6e90fd9c0d4a764b1f7439
ISO_BYTES=2793234432
ISO_NAME=nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso
# doAutopartition: the 2 MiB before the ESP on UEFI, efi.recommendedSize,
# the 67 sectors left for the backup GPT, welcome.conf's requiredStorage
# (15.21 GiB, as Calamares::GiBtoBytes makes it: qint64(15.21 * 2^30)).
ESP_GAP_BYTES=2097152
ESP_BYTES=104857600
GPT_OVERHEAD=67
REQUIRED_B=16331613143
# welcome.conf's requiredRam (4.00 GiB, a required check): GiBtoBytes(4.00);
# checkEnoughRam passes when the total memory is at least 95 % of it.
REQUIRED_RAM_B=4294967296
ESP_NAME=ESP
SWAP_NAME=SWAP
SWAP_LABEL=swap
# partitionLayout: name, file system, mount point, per cent.
LAYOUT="NX_ROOT xfs / 23
NX_HOME f2fs /home 67
NX_VAR_LIB f2fs /var/lib 10"
GUID_ESP=C12A7328-F81F-11D2-BA4B-00A0C93EC93B
GUID_LINUX=0FC63DAF-8483-4772-8E79-3D69D8477DE4
KEYFILE_BYTES=2048
LUKS2_HASH=argon2id
CRYPTTAB_OPTIONS=luks
DMCRYPT_CONF=etc/conf.d/dmcrypt
# mount.conf's options.
OPT_EFI=umask=0077
OPT_XFS=defaults,inode64
OPT_XFS_SSD=discard
OPT_F2FS=defaults,compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime
# grubcfg.conf's kernel_params (one string) and the branding's
# bootloaderEntryName (GRUB_DISTRIBUTOR, the EFI directory, the NVRAM entry).
KERNEL_PARAMS="amd_prefcore=enabled amd_pstate=active amdgpu.cik_support=1 amdgpu.ppfeaturemask=0xffffffff amdgpu.si_support=1 amdgpu.vm_update_mode=3 apparmor=1 audit=0 fsck.mode=skip hardened_usercopy=1 init_on_free=1 intel_iommu=on intel_pstate=enable kfence=off libahci.ignore_sss=1 lsm=capability,yama,bpf,apparmor,landlock modprobe.blacklist=iTCO_wdt,sp5100_tco nosgx nvidia_drm.modeset=1 nvme_core.default_ps_max_latency_us=0 nvme_core.multipath=Y overlayroot=tmpfs:swap=1,recurse=0 page_alloc.shuffle=1 pti=on quiet radeon.cik_support=0 radeon.si_support=0 randomize_kstack_offset=1 rcu_nocbs=all rcupdate.rcu_expedited=1 slab_nomerge usbcore.autosuspend=-1 vdso32=0 vsyscall=none vt.global_cursor_default=0 xhci_hcd.quirks=270336 zswap.compressor=zstd zswap.enabled=1 zswap.max_pool_percent=20 zswap.zpool=zsmalloc"
DISTRIBUTOR=Nitrux
EFI_ID=Nitrux
# The kernel in the image (no select-kernel step in 7.0.0).
KVER=7.2.6-nitrux
# users.conf: defaultGroups in its order, sudoersGroup, the shell, the
# displaymanager's greeter user and Hyprland.
GROUPS_WANTED="adm bluetooth cdrom dip fuse gamemode input lpadmin pipewire plugdev sambashare sudo video wheel"
SUDO_GROUP=sudo
USER_SHELL=/bin/zsh
GREETER_USER=_greetd
DE_EXEC=/usr/bin/Hyprland
DE_DESKTOP=hyprland
# services-openrc's disable list; packages.conf's remove list.
SERVICES_DISABLE=gpu-vendor-check
PKG_REMOVE="calamares calamares-settings-nitrux casper nitrux-live-user rsync python3-toml"
# The live user (undebianize deletes it).
LIVE_USER=nitrux
# The installer's package versions in the live root (its dpkg status).
CALAMARES_VERSION=3.4.2-1.1+b1
# kpmcore 26.04's package is libkpmcore13 (libkpmcore.so.13).
KPMCORE_PKG=libkpmcore13
KPMCORE_UPSTREAM=26.04.0
CRYPTSETUP_VERSION=2:2.8.6-2
# BackShot1's openssh-server: Debian's snapshot archive at the image's own
# snapshot (iso-tool's debian.sources for this build), signed by the
# image's debian-archive-keyring.
SNAPSHOT=20260725T202958Z
SNAPSHOT_SUITE=testing
DEBIAN_KEYRING=/usr/share/keyrings/debian-archive-keyring.gpg
# Nitrux's dnscrypt-proxy (its OpenRC service's -config) and the dnsmasq
# drop-in that forwards to it, both on port 5353, which avahi-daemon needs:
# moved to DNSCRYPT_PORT (unused in the image's /etc; loopback only).
DNSCRYPT_TOML=etc/dnscrypt-proxy/nitrux-dnscrypt-proxy.toml
DNSCRYPT_DNSMASQ=etc/NetworkManager/dnsmasq.d/05-dnscrypt-proxy-conf.conf
DNSCRYPT_PORT=5335
# settings.conf's exec sequence, which this script replays.
EXEC_SEQUENCE="partition mount unpackfs machineid locale keyboard localecfg luksbootkeyfile fstab openrcdmcryptcfg users displaymanager networkcfg hwclock services-openrc shellprocess@nx-SP#01linker shellprocess@nx-SP#02initrd initramfscfg initramfs grubcfg bootloader packages shellprocess@nx-SP#03rdpkg shellprocess@nx-SP#04greetd umount"
# What a person picks in the installer's pages.
TZONE=Europe/Paris
LOCALE=en_US.UTF-8
KEYMAP=us
KBMODEL=pc105
USERNAME=tester
# tester's: every BackShot test's one password (the user, 2026-12-14)
TESTER_PASSWORD=feedbeefdude
W=/run/bko-nitrux
umask 022    # the installer's: the files written below get its modes

die() { echo "nitrux-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# The installer's files this replay was written from (in the live root),
# by sha256: the settings package's as calamares-settings-nitrux 2.5.3
# (7b36f00d) has them, the modules' as Calamares v3.4.2 has them.
MODDIR=usr/lib/x86_64-linux-gnu/calamares/modules
INSTALLER_SUMS="
5a291e8aef00bfb5a791585c4d9904564c0f5e63079caed54184fa763109763d etc/calamares/settings.conf
dea4f9eb83ae9ccbdb160b79cc4754432166888cbbb0e0b9e54ea61f1d0bb8cc etc/calamares/modules/welcome.conf
dcb21296c515242e58dee6ec8fd91965027d077a0fec73474969a8e04a570c3f etc/calamares/modules/partition.conf
f107ea386b86ec3a89915f53807a21601c51ede66a981f6c88825680ee7fe337 etc/calamares/modules/mount.conf
07e59d2b155465b1d52fa969ceb332707f2333c8145af481b7d6a109ce6481ef etc/calamares/modules/unpackfs.conf
bee16370b8b32fdf734d5f9d30275b30eadf095045d9fce604cb1588e476e600 etc/calamares/modules/machineid.conf
aade7bd6708a19f36cec2734243b5d9e985c2fb9d347c419333a2dc2047ea292 etc/calamares/modules/locale.conf
fbf075fcc7b4b4fb9dbfe010a762b0f7f8cebf1f3ab55e54a2f10c8e8b39fd0f etc/calamares/modules/keyboard.conf
1e297a2ca708b44c44104c60938498e139f6f51d04a9351f153402f766bc4eee etc/calamares/modules/luksbootkeyfile.conf
b9bd7444c0242751e2987c3735045e40252c16b7c3de17f4d157c871823cc59b etc/calamares/modules/fstab.conf
fb8fd1336071c10331db1a87d6990dd23394e9782fe7d04bb758d0e30ee66970 etc/calamares/modules/openrcdmcryptcfg.conf
c0857ab61588b8587cd843d32ee7dc5a28d452e3a905519a6d4dd3881894da61 etc/calamares/modules/users.conf
7a8445ca2fc9a5e71b6ef2dc4beb7751037591887ff5b3bbad7c55e96bb291dc etc/calamares/modules/displaymanager.conf
7865d92aa60cb7b39d90ff3ca7a2b87d2863ddd54c95a501c6b3fbe475a36b87 etc/calamares/modules/services-openrc.conf
820f69dede18e287b88811c9ddd6ff6540256e06b841625bdfd3ee16a99ea4f1 etc/calamares/modules/shellprocess_nx-SP#01linker.conf
10ad9bb8e85a6bbac919cf69b6f4967b01755c7c2268f7a4e3188f77c049fe91 etc/calamares/modules/shellprocess_nx-SP#02initrd.conf
7589ab4358eae2b71eee61d9b51117433cc59eb2091a64d84c2d145b75811f73 etc/calamares/modules/shellprocess_nx-SP#03rdpkg.conf
4ce8802668f985cb0903f70a3cee39a593e4f9f99290c548368d90a5702c8a01 etc/calamares/modules/shellprocess_nx-SP#04greetd.conf
ec49d9a72ad9783810e6a6ce30bfda421686a87544c03be9864612613384145b etc/calamares/modules/initramfs.conf
580504b3171f5bd9b4f57a4d01fc1cbfa18df7ad9e869ffae3622bab124d8914 etc/calamares/modules/grubcfg.conf
4c5aade2e76d517a3bcf86848c2d3e07d49d72dd6b644535f173685fe9429b3b etc/calamares/modules/bootloader.conf
2744fde6137d3dea48d359ae136ebdcb65d379bc2ff406e9e157f487750d469b etc/calamares/modules/packages.conf
779cdb3240d8cd14473cf7d3f7dcb320806d9d4bcc51c9b8a123f73d90edbf3e etc/calamares/modules/umount.conf
0e54cf5108591e6cc156c26678265314806d5d74a0cca5ac70aae49cf5c98aa7 $MODDIR/mount/main.py
32d4d724506271f519f004a8f23cd27ecb714216dfd39e31040ebe978aff4e26 $MODDIR/unpackfs/main.py
d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17 $MODDIR/fstab/main.py
98d1c98f4b50d9774d83fd499b34111a3f5a803a9879699d473864838b5c608e $MODDIR/openrcdmcryptcfg/main.py
32db9f362a3e1c620990180e20edd460a36e41c4971849249c69767c1a9d06db $MODDIR/displaymanager/main.py
421d5ff47bb050e828fae449312e262c9f98b75de1b1c999b57fa5a41f7a926d $MODDIR/networkcfg/main.py
b9821643c4e177741dd24a8663ec3dfd198d9d1e2ed0c0136afa16824d78aea0 $MODDIR/hwclock/main.py
f331943ac14fe90c51d9c1906de59f58760feaa51df5e143add4885aa068a5cc $MODDIR/localecfg/main.py
de77be2df924e738b9ac4b6b1841b5ea002b01b41d38a7b8483fd239aac73b9d $MODDIR/services-openrc/main.py
d854512fe36321c7b9512c5e3d59b8897be6e7ab743bc02246b0e390bd3520ee $MODDIR/initramfscfg/main.py
01efa9fbb2405003b75dc3924de3b08d7e99e20bcb7558c7d29b691fef8c3395 $MODDIR/initramfscfg/encrypt_hook
612ea6295ff8ef486aae0cc8d137960d738c92cfb1f134155f0575f4c5707b12 $MODDIR/grubcfg/main.py
c3dc7f67c48efb6745caee9f5146fda1dc46f6b08520e5e9e34c6ac38f30b8a5 $MODDIR/bootloader/main.py
37533edd4defc8f16b23cdb6521061a85697b2b20c210189d0f3a4e82ac5248a $MODDIR/packages/main.py
"
# Modules this replay runs at their built-in defaults: no configuration of
# theirs anywhere Calamares looks.
CONFS_ABSENT="localecfg networkcfg hwclock initramfscfg"

# --- The installer's rules, as functions (the unit tests run them) -----------------------

# check_passphrase FILE: its shape, never its bytes: 8 to 512 of them,
# printable ASCII (typed at GRUB's prompt), no newline.
check_passphrase() {
    local n
    n=$(wc -c <"$1" | tr -d ' ')
    (( n >= 8 && n <= 512 )) || die "$1 is $n bytes: 8 to 512, please"
    [[ $(tail -c 1 "$1" | od -An -tx1 | tr -d ' ') != 0a ]] || die "$1 ends with a newline: it must be printf '%s' PASSPHRASE"
    [[ $(tr -dc '\r\n' <"$1" | wc -c | tr -d ' ') == 0 ]] || die "$1 has a newline or CR in it"
    ! LC_ALL=C grep -q '[^ -~]' "$1" || die "$1 has a character that isn't printable ASCII: it must be typeable at GRUB's prompt"
}

# bytes_to_sectors BYTES SECTOR_BYTES: Calamares::bytesToSectors (up to a
# whole sector, then up to a whole MiB).
bytes_to_sectors() {
    local b=$1 s=$2 m=1048576
    b=$(( (b + s - 1) / s * s ))
    b=$(( (b + m - 1) / m * m ))
    echo $(( b / s ))
}
# align_end_4k SECTOR_BYTES SECTOR: alignEndSectorTo4K (the last 512-byte
# sector of a 4 KiB block at or before SECTOR; other sector sizes as they are).
align_end_4k() {
    if [[ $1 != 512 ]]; then echo "$2"; else echo $(( $2 - ($2 + 1) % 8 )); fi
}
# swap_suggestion MEM_BYTES AVAILABLE_BYTES: swapSuggestion for "small":
# 2 x RAM up to 4 GiB, 8 GiB up to 8 GiB, else RAM; at most 8 GiB; times
# 1.1 (qRound64 of a double: awk's doubles, + 0.5, truncated); at most a
# tenth of AVAILABLE_BYTES.
swap_suggestion() {
    local mem=$1 avail=$2 g=1073741824 s
    if (( mem <= 4 * g )); then s=$((mem * 2)); elif (( mem <= 8 * g )); then s=$((8 * g)); else s=$mem; fi
    (( s <= 8 * g )) || s=$((8 * g))
    s=$(awk -v s="$s" 'BEGIN { printf "%.0f\n", int(s * 1.1 + 0.5) }')
    (( s <= avail / 10 )) || s=$((avail / 10))
    echo "$s"
}
# layout_plan SECTOR_BYTES TOTAL_SECTORS MEM_BYTES: doAutopartition's
# partitions, one line each, "NUMBER START SECTORS NAME", in the order
# kpmcore creates them (the ESP, LAYOUT's entries, the swap if any).
layout_plan() {
    local lss=$1 total=$2 mem=$3 first efi_n last avail swap req root_last t cur left n name pct s
    first=$(bytes_to_sectors "$ESP_GAP_BYTES" "$lss")
    efi_n=$(bytes_to_sectors "$ESP_BYTES" "$lss")
    last=$(align_end_4k "$lss" $((total - GPT_OVERHEAD)))
    echo "1 $first $efi_n $ESP_NAME"
    first=$((first + efi_n))
    avail=$(( (last - first + 1) * lss ))
    swap=$(swap_suggestion "$mem" "$avail")
    req=$((REQUIRED_B + 600 * 1048576 + swap))
    root_last=$last
    if (( avail > req )); then
        root_last=$(align_end_4k "$lss" $((last - (swap / lss + 1))))
    else
        swap=0
    fi
    t=$((root_last - first + 1)) cur=$first left=$((root_last - first + 1)) n=2
    while read -r name _ _ pct; do
        s=$((t * pct / 100))
        (( s <= left )) || s=$left
        (( s > 0 )) || continue
        echo "$n $cur $s $name"
        cur=$((cur + s)) left=$((left - s)) n=$((n + 1))
    done <<<"$LAYOUT"
    if (( swap > 0 )); then echo "$n $((root_last + 1)) $((last - root_last)) $SWAP_NAME"; fi
}

# fstab_module_disk PARTITION: the fstab and mount modules'
# disk_name_for_partition (NVMe and MMC: the pN suffix off; else the digits).
fstab_module_disk() {
    case ${1##*/} in
        nvme*|mmcblk*) printf '%s\n' "${1##*/}" | sed 's/p[0-9][0-9]*$//' ;;
        *) printf '%s\n' "${1##*/}" | sed 's/[0-9]*$//' ;;
    esac
}
# disk_ssd SYS_BLOCK DISK: yes when SYS_BLOCK/DISK/queue/rotational says 0.
disk_ssd() {
    if [[ -f $1/$2/queue/rotational && $(cat "$1/$2/queue/rotational") == 0 ]]; then echo yes; else echo no; fi
}

# fstab_line DEVICE MOUNTPOINT FS OPTIONS CHECK, crypttab_line NAME DEVICE
# PASSWORD OPTIONS: the fstab module's print_fstab_line and
# print_crypttab_line (Python's "{:41} {:<14} {:<7} {:<10} 0 {}" and
# "{:21} {:<45} {} {}").
fstab_line() { printf '%-41s %-14s %-7s %-10s 0 %s\n' "$1" "$2" "$3" "$4" "$5"; }
crypttab_line() { printf '%-21s %-45s %s %s\n' "$1" "$2" "$3" "$4"; }

# fstab_text ESP_UUID ROOT_MAP HOME_MAP VARLIB_MAP SWAP_MAP ROOT_OPTIONS
# ROOT_SSD: /etc/fstab: the partitions in disk order with the options the
# mount module mounted them with (check 2, / 1, the swap 0; the swap's
# "defaults": no mount recorded options for it), then /tmp on a tmpfs when
# the root's disk is an SSD (no tmpOptions: the module's default).  No
# SWAP_MAP (""): no swap line.
fstab_text() {
    cat <<'EOF'
# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a device; this may
# be used with UUID= as a more robust way to name devices that works even if
# disks are added and removed. See fstab(5).
#
# <file system>             <mount point>  <type>  <options>  <dump>  <pass>
EOF
    fstab_line "UUID=$1" /boot/efi vfat "$OPT_EFI" 2
    fstab_line "/dev/mapper/$2" / xfs "$6" 1
    fstab_line "/dev/mapper/$3" /home f2fs "$OPT_F2FS" 2
    fstab_line "/dev/mapper/$4" /var/lib f2fs "$OPT_F2FS" 2
    if [[ -n $5 ]]; then fstab_line "/dev/mapper/$5" swap swap defaults 0; fi
    if [[ $7 == yes ]]; then fstab_line tmpfs /tmp tmpfs defaults,noatime,mode=1777 0; fi
}

# crypttab_text PASSWORD MAPPER UUID [MAPPER UUID]...: /etc/crypttab as the
# fstab module writes it: a line for each LUKS container in disk order, its
# key PASSWORD (/crypto_keyfile.bin when that file is in the target, else
# none), crypttabOptions.
crypttab_text() {
    local pw=$1
    shift
    cat <<'EOF'
# /etc/crypttab: mappings for encrypted partitions.
#
# Each mapped device will be created in /dev/mapper, so your /etc/fstab
# should use the /dev/mapper/<name> paths for encrypted devices.
#
# See crypttab(5) for the supported syntax.
#
# NOTE: You need not list your root (/) partition here, but it must be set up
#       beforehand by the initramfs (/etc/mkinitcpio.conf). The same applies
#       to encrypted swap, which should be set up with mkinitcpio-openswap
#       for resume support.
#
# <name>               <device>                         <password> <options>
EOF
    while (( $# >= 2 )); do
        crypttab_line "$1" "UUID=$2" "$pw" "$CRYPTTAB_OPTIONS"
        shift 2
    done
}

# dmcrypt_append MAPPER UUID...: what openrcdmcryptcfg appends to
# /etc/conf.d/dmcrypt for each LUKS container that is neither / nor swap
# (/boot not apart: each gets the key file).
dmcrypt_append() {
    while (( $# >= 2 )); do
        printf '\ntarget=%s\nsource=/dev/disk/by-uuid/%s\nkey=/crypto_keyfile.bin\n' "$1" "$2"
        shift 2
    done
}

# grub_cmdline ROOT_UUID ROOT_MAP PLYMOUTH SWAP_MAP [EXISTING...]: grubcfg's
# kernel parameters (initramfs-tools: no systemd naming): KERNEL_PARAMS (one
# entry, named by its first word's name), cryptdevice= and root=, splash
# with Plymouth, resume= for the LUKS swap, then each EXISTING parameter
# (the image's GRUB_CMDLINE_LINUX_DEFAULT) whose name no entry has, nor
# quiet, resume or splash.
grub_cmdline() {
    local uuid=$1 map=$2 ply=$3 swap=$4 p q n have
    local params=("$KERNEL_PARAMS" "cryptdevice=UUID=$uuid:$map" "root=/dev/mapper/$map")
    shift 4
    [[ $ply != yes ]] || params+=(splash)
    [[ -z $swap ]] || params+=("resume=/dev/mapper/$swap")
    for p in "$@"; do
        n=${p%%=*}
        case $n in quiet|resume|splash) continue ;; esac
        have=no
        for q in "${params[@]}"; do [[ ${q%%=*} != "$n" ]] || have=yes; done
        [[ $have == yes ]] || params+=("$p")
    done
    printf '%s\n' "${params[*]}"
}

# grub_default_params FILE: the parameters of FILE's GRUB_CMDLINE_LINUX_DEFAULT
# lines, as grubcfg reads them (the line stripped, the value's quotes
# stripped at its ends, split on white space).
grub_default_params() {
    awk '{ sub(/^[ \t\r\f\v]+/, ""); sub(/[ \t\r\f\v]+$/, "") }
         /^GRUB_CMDLINE_LINUX_DEFAULT/ {
             v = $0; sub(/^GRUB_CMDLINE_LINUX_DEFAULT[ \t]*=[ \t]*/, "", v)
             sub(/^["\047]+/, "", v); sub(/["\047]+$/, "", v)
             n = split(v, a, /[ \t]+/); for (i = 1; i <= n; i++) if (a[i] != "") print a[i]
         }' "$1"
}

# grub_default_rewrite FILE CMDLINE DISTRIBUTOR: FILE as grubcfg's
# update_existing_config writes it: every line stripped; the first line
# whose key (leading #s dropped) is GRUB_CMDLINE_LINUX_DEFAULT,
# GRUB_DISTRIBUTOR or GRUB_ENABLE_CRYPTODISK becomes KEY=VALUE; the keys no
# line had are appended, in that order.  (No GRUB_SAVEDEFAULT: / is xfs.)
grub_default_rewrite() {
    awk -v cmd="$2" -v dist="$3" '
        BEGIN {
            n = 0
            k[++n] = "GRUB_CMDLINE_LINUX_DEFAULT"; v["GRUB_CMDLINE_LINUX_DEFAULT"] = "\047" cmd "\047"
            k[++n] = "GRUB_DISTRIBUTOR"; v["GRUB_DISTRIBUTOR"] = "\047" dist "\047"
            k[++n] = "GRUB_ENABLE_CRYPTODISK"; v["GRUB_ENABLE_CRYPTODISK"] = "y"
        }
        {
            line = $0; sub(/^[ \t\r\f\v]+/, "", line); sub(/[ \t\r\f\v]+$/, "", line)
            if (index(line, "=")) {
                key = line; sub(/^#+/, "", key); key = substr(key, 1, index(key, "=") - 1)
                sub(/^[ \t]+/, "", key); sub(/[ \t]+$/, "", key)
                if ((key in v) && !(key in done)) { print key "=" v[key]; done[key] = 1; next }
            }
            print line
        }
        END { for (i = 1; i <= n; i++) if (!(k[i] in done)) print k[i] "=" v[k[i]] }' "$1"
}

# locale_gen_rewrite FILE LOCALE: FILE as the localecfg module leaves
# /etc/locale.gen: unchanged, then a "Locales enabled by Calamares" block
# with each commented-out line for LOCALE (and en_US.UTF-8) that no active
# line has, uncommented, or "# Missing:" where FILE has none.
locale_gen_rewrite() {
    awk -v want="$2" '
        function trim(s) { sub(/^[ \t\r\n\f\v]+/, "", s); sub(/[ \t\r\n\f\v]+$/, "", s); return s }
        BEGIN { nv = 0; vals[++nv] = want; if (want != "en_US.UTF-8") vals[++nv] = "en_US.UTF-8"; ne = 0 }
        {
            c = ($0 ~ /^ *#/)
            l = $0; sub(/^ *#/, "", l); unc = trim(l)
            f = unc; sub(/#.*$/, "", f); f = trim(f)
            loc = ""
            if (split(f, fs, /[ \t\r\n\f\v]+/) == 2 && f != "") { loc = unc; sub(/[ \t\r\n\f\v].*$/, "", loc) }
            if (!c) seen[loc] = 1
            else for (i = 1; i <= nv; i++) if (loc != "" && index(loc, vals[i]) == 1) {
                if (!(loc in en)) order[++ne] = loc
                en[loc] = unc
            }
            print
        }
        END {
            printf "\n###\n#\n# Locales enabled by Calamares\n"
            for (i = 1; i <= ne; i++) if (!(order[i] in seen)) { print en[order[i]]; seen[order[i]] = 1 }
            for (i = 1; i <= nv; i++) if (!(vals[i] in seen)) printf "# Missing: %s\n", vals[i]
        }' "$1"
}

# locale_conf_text LOCALE: localecfg's /etc/locale.conf (and
# /etc/default/locale): the locale module's localeConf, a QVariantMap, so
# in key order, every key LOCALE.
locale_conf_text() {
    local k
    for k in LANG LC_ADDRESS LC_IDENTIFICATION LC_MEASUREMENT LC_MONETARY LC_NAME LC_NUMERIC LC_PAPER LC_TELEPHONE LC_TIME; do
        printf '%s=%s\n' "$k" "$1"
    done
}

# keyboard_default_text MODEL LAYOUT: Calamares 3.4.2's
# writeDefaultKeyboardData (/etc/default/keyboard), no variant, no
# additional layout (so no XKBOPTIONS line).
keyboard_default_text() {
    printf '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
    printf 'XKBMODEL="%s"\nXKBLAYOUT="%s"\nXKBVARIANT=""\nBACKSPACE="guess"\n' "$1" "$2"
}

# vconsole_rewrite FILE KEYMAP: the keyboard module's writeVConsoleData:
# FILE's lines (none when it is missing), each whose trimmed text starts
# with KEYMAP= replaced by KEYMAP=KEYMAP, and one appended when none was.
vconsole_rewrite() {
    if [[ -e $1 ]]; then
        awk -v km="$2" '{ t = $0; sub(/^[ \t\r\f\v]+/, "", t)
                          if (index(t, "KEYMAP=") == 1) { print "KEYMAP=" km; f = 1 } else print }
                        END { if (!f) print "KEYMAP=" km }' "$1"
    else
        printf 'KEYMAP=%s\n' "$2"
    fi
}

# x11_keyboard_text LAYOUT VARIANT: the keyboard module's writeX11Data, no
# additional layout.
x11_keyboard_text() {
    printf '# Read and parsed by systemd-localed. It'\''s probably wise not to edit this file\n'
    printf '# manually too freely.\n'
    printf 'Section "InputClass"\n'
    printf '        Identifier "system-keyboard"\n'
    printf '        MatchIsKeyboard "on"\n'
    printf '        Option "XkbLayout" "%s"\n' "$1"
    printf '        Option "XkbVariant" "%s"\n' "$2"
    printf 'EndSection\n'
}

# hosts_text HOSTNAME: the users module's /etc/hosts.
hosts_text() {
    printf '# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\nff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n'
    printf '# This host address\n127.0.1.1  %s\n' "$1"
}

# exec_sequence FILE: settings.conf's "- exec:" module names, in order, on
# one line.
exec_sequence() {
    awk '/^- exec:/ { on = 1; next } /^- / { on = 0 } on && /^ *- / { sub(/^ *- */, ""); sub(/[ \t\r]+$/, ""); printf "%s%s", sep, $0; sep = " " }
         END { print "" }' "$1"
}

# status_version STATUS PKG: PKG's version if dpkg's STATUS file has it
# installed (the image's dpkg-query is a policy wrapper until linker runs).
status_version() {
    awk -v p="$2" 'BEGIN { RS = ""; FS = "\n" }
        { pk = ""; st = ""; ve = ""
          for (i = 1; i <= NF; i++) {
              if ($i ~ /^Package: /) pk = substr($i, 10)
              else if ($i ~ /^Status: /) st = substr($i, 9)
              else if ($i ~ /^Version: /) ve = substr($i, 10)
          }
          if (pk == p && st ~ / installed$/) { print ve; exit } }' "$1"
}

# zone_allows_ssh FILE: firewalld zone FILE lets ssh in (its ssh service,
# or port 22/tcp).
zone_allows_ssh() {
    grep -qE '<service[[:space:]]+name="ssh"[[:space:]]*/?>|<port[[:space:]]+(port="22"[[:space:]]+protocol="tcp"|protocol="tcp"[[:space:]]+port="22")[[:space:]]*/?>' "$1"
}
# zone_add_port22 FILE: FILE with <port port="22" protocol="tcp"/> before
# its </zone>.
zone_add_port22() {
    awk '/<\/zone>/ && !done { print "  <port port=\"22\" protocol=\"tcp\"/>"; done = 1 } { print } END { if (!done) exit 1 }' "$1"
}

# openrc_ssh_text SHEBANG: BackShot1's OpenRC service for sshd.
openrc_ssh_text() {
    cat <<EOF
$1
# OpenSSH's sshd under OpenRC, for BackShot1 (nitrux-bootstrap.sh): Nitrux
# ships no OpenRC service for it.
description="OpenSSH server"
command="/usr/sbin/sshd"
pidfile="/run/sshd.pid"
extra_commands="checkconfig"

depend() {
	use logger dns net
	after firewalld
}

checkconfig() {
	checkpath -d -m 0755 -o root:root /run/sshd || return 1
	/usr/sbin/sshd -t || return 1
}

start_pre() {
	checkconfig
}
EOF
}
# openrc_avahi_text SHEBANG: an OpenRC service for avahi-daemon, where the
# image has none.
openrc_avahi_text() {
    cat <<EOF
$1
# avahi-daemon under OpenRC, for BackShot1's mDNS (nitrux-bootstrap.sh).
description="Avahi mDNS/DNS-SD daemon"
command="/usr/sbin/avahi-daemon"
command_args="-D"
pidfile="/run/avahi-daemon/pid"

depend() {
	need dbus
	use net
	after firewalld
}
EOF
}

# shellprocess_script FILE: a shellprocess configuration's script: entries
# (YAML double-quoted strings, \\ and \" unescaped), one a line, ${ROOT}
# as CommandList expands it in a chroot ("/").
shellprocess_script() {
    awk '/^script:/ { on = 1; next } /^[^ #-]/ { on = 0 }
         on && /^[ \t]*- "/ {
             l = $0; sub(/^[ \t]*- "/, "", l); sub(/"[ \t\r]*$/, "", l)
             out = ""
             for (i = 1; i <= length(l); i++) {
                 c = substr(l, i, 1)
                 if (c == "\\" && i < length(l)) { i++; c = substr(l, i, 1) }
                 out = out c
             }
             gsub(/\$\{ROOT\}/, "/", out); print out
         }' "$1"
}

# grub_linux_check CFG KVER ROOT_LUKS_UUID ROOT_MAP SWAP_MAP: grub.cfg's
# linux lines, each printed with its section (### BEGIN /etc/grub.d/...)
# and its verdict; nonzero when one fails.  No line keeps a standalone ro
# (undebianize's update-grub takes it off).  The one nx_rescue=1 line
# (42_nx_rescue, nitrux-rescue-mode: it xfsrestores NX_ROOT, so no
# overlayroot) has root=LABEL=NX_ROOT.  A recovery line ("single") is
# judged only for ro.  Every other line has overlayroot=tmpfs:swap=1,
# recurse=0 (43_intel_xe_mode's submenu too, with its own root=UUID=);
# 10_linux's have grubcfg's cryptdevice=, root= and resume= (no SWAP_MAP
# "": no resume=), and one of them boots /boot/vmlinuz-KVER.
grub_linux_check() {
    awk -v kver="$2" -v uuid="$3" -v map="$4" -v swap="$5" '
        function has(l, w) { return index(" " l " ", " " w " ") > 0 }
        /^### BEGIN \/etc\/grub\.d\// { sec = $3; sub(/^\/etc\/grub\.d\//, "", sec) }
        /^### END / { sec = "" }
        /^[ \t]*linux[ \t]/ {
            l = $0; gsub(/[ \t]+/, " ", l); sub(/^ /, "", l); sub(/ $/, "", l)
            why = ""
            if (has(l, "nx_rescue=1")) {
                kind = "rescue"; nres++
                if (!has(l, "root=LABEL=NX_ROOT")) why = why " no root=LABEL=NX_ROOT;"
            } else if (has(l, "single")) {
                kind = "recovery"
            } else {
                kind = "overlay"
                if (!has(l, "overlayroot=tmpfs:swap=1,recurse=0")) why = why " no overlayroot=tmpfs:swap=1,recurse=0;"
                if (sec == "10_linux") {
                    kind = "grubcfg"
                    if (index(l, "linux /boot/vmlinuz-" kver " ") == 1) nk++
                    if (!has(l, "cryptdevice=UUID=" uuid ":" map)) why = why " no cryptdevice=UUID=" uuid ":" map ";"
                    if (!has(l, "root=/dev/mapper/" map)) why = why " no root=/dev/mapper/" map ";"
                    if (swap != "" && !has(l, "resume=/dev/mapper/" swap)) why = why " no resume=/dev/mapper/" swap ";"
                }
            }
            if (has(l, "ro")) why = why " ro;"
            if (why != "") bad++
            printf "    linux [%s] %s %s: %s\n", (sec == "" ? "-" : sec), kind, (why == "" ? "ok" : "FAIL" why), l
        }
        END {
            if (nk < 1) { printf "    FAIL: no 10_linux line boots /boot/vmlinuz-%s\n", kver; bad++ }
            if (nres != 1) { printf "    FAIL: %d nx_rescue=1 lines, not 1\n", nres; bad++ }
            exit (bad > 0)
        }' "$1"
}

# deb_package_version FILE: a .deb's "Package Version", one line, by the
# target's dpkg-deb (FILE as the target sees it).  dpkg-deb --show, not -f:
# -f with two fields prints them as "Package: x" and "Version: y" lines.
deb_package_version() {
    in_root dpkg-deb --show --showformat='${Package} ${Version}\n' "$1"
}
# apt_sim_installs FILE: "PACKAGE VERSION" for each Inst line of apt-get
# -s's output FILE ("Inst P (V ARCHIVE [ARCH])", "Inst P [OLD] (V ...)").
apt_sim_installs() {
    awk '/^Inst / { v = $0; sub(/^[^(]*\(/, "", v); sub(/ .*$/, "", v); print $2, v }' "$1"
}
# apt_show_size_sha: "SIZE SHA256" of the first record of apt-cache show's
# output on stdin (all of it read: no early exit for pipefail to catch).
apt_show_size_sha() {
    awk -F': ' '!done && /^Size: / { s = $2 } !done && /^SHA256: / { h = $2 } /^$/ && s != "" { done = 1 }
                END { if (s != "") print s, h }'
}

# dnscrypt_move_port ROOT: Nitrux's dnscrypt-proxy off port 5353, the mDNS
# port avahi-daemon binds on every address: the toml's listen_addresses and
# the dnsmasq drop-in's two servers, from exactly the lines Nitrux 7.0.0
# ships, to DNSCRYPT_PORT on the same loopback addresses.  Each file is
# rewritten in place (its inode, mode and owner kept).  No toml: nothing to
# do.  Anything else unexpected: an error, nothing written.
dnscrypt_move_port() {
    local toml=$1/$DNSCRYPT_TOML conf=$1/$DNSCRYPT_DNSMASQ init=$1/etc/init.d/dnscrypt-proxy tmp
    local p=$DNSCRYPT_PORT old="listen_addresses = ['127.0.0.1:5353', '[::1]:5353']"
    if [[ ! -e $toml ]]; then
        echo "    dnscrypt-proxy: no /$DNSCRYPT_TOML, nothing on port 5353 to move"
        return 0
    fi
    if [[ ! -f $init ]] || ! grep -qF -- "-config /$DNSCRYPT_TOML" "$init"; then
        echo "    dnscrypt-proxy: /etc/init.d/dnscrypt-proxy doesn't run -config /$DNSCRYPT_TOML"; return 1
    fi
    if [[ $(grep -cxF "$old" "$toml") != 1 ]]; then
        echo "    dnscrypt-proxy: /$DNSCRYPT_TOML has no line $old"; return 1
    fi
    if [[ ! -f $conf || $(grep -cxE 'server=(127\.0\.0\.1|::1)#5353' "$conf") != 2 ]]; then
        echo "    dnscrypt-proxy: /$DNSCRYPT_DNSMASQ hasn't server=127.0.0.1#5353 and server=::1#5353"; return 1
    fi
    if [[ $(grep -vhE '^[[:space:]]*#' "$toml" "$conf" | grep -c 5353) != 3 ]]; then
        echo "    dnscrypt-proxy: port 5353 is in its files elsewhere too"; return 1
    fi
    if grep -vhE '^[[:space:]]*#' "$toml" "$conf" | grep -qE "[:#]$p([^0-9]|\$)"; then
        echo "    dnscrypt-proxy: port $p is in use in its files already"; return 1
    fi
    tmp=$(mktemp)
    if ! sed "s/^listen_addresses = \['127\.0\.0\.1:5353', '\[::1\]:5353'\]\$/listen_addresses = ['127.0.0.1:$p', '[::1]:$p']/" "$toml" >"$tmp" ||
       ! cat "$tmp" >"$toml" ||
       ! sed -E "s/^server=(127\.0\.0\.1|::1)#5353\$/server=\1#$p/" "$conf" >"$tmp" ||
       ! cat "$tmp" >"$conf"; then
        rm -f "$tmp"; echo "    dnscrypt-proxy: rewriting its files failed"; return 1
    fi
    rm -f "$tmp"
    if grep -vhE '^[[:space:]]*#' "$toml" "$conf" | grep -q 5353; then
        echo "    dnscrypt-proxy: port 5353 is still in its files"; return 1
    fi
    echo "    dnscrypt-proxy: 127.0.0.1 and ::1 port 5353 moved to $p (/$DNSCRYPT_TOML, /$DNSCRYPT_DNSMASQ): avahi-daemon binds *:5353"
}

# deb_ok FILE BYTES SHA256: FILE is that size and has that SHA-256.
deb_ok() {
    [[ -f $1 && $(wc -c <"$1" | tr -d ' ') == "$2" && $(sha256sum "$1" | awk '{ print $1 }') == "$3" ]]
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $ISO == /* && $KEYS == /* ]] || die "ISO and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
# The installer's firmwareType efi: GRUB for x86_64-efi (get_grub_efi_parameters).
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ $(cat /sys/firmware/efi/fw_platform_size 2>/dev/null || echo 64) == 64 ]] || die "the firmware isn't 64-bit: the bootloader module would install i386-efi"
[[ $(uname -m) == x86_64 ]] || die "this isn't an x86_64 machine"
[[ -s $ISO ]] || die "no $ISO"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
KEY=$KEYS/disk-passphrase
check_passphrase "$KEY"
for t in lsblk findmnt blkid blockdev wipefs udevadm sha512sum sha256sum chroot losetup cryptsetup find realpath cmp od tac stat efibootmgr awk; do
    command -v $t >/dev/null || die "this system has no $t"
done
grep -qw squashfs /proc/filesystems || modprobe squashfs 2>/dev/null || true
grep -qw overlay /proc/filesystems || modprobe overlay 2>/dev/null || true

step "checking $(basename "$ISO")"
[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die "$ISO is $(stat -c %s "$ISO") bytes, not $ISO_BYTES ($ISO_NAME)"
sum=$(sha512sum "$ISO" | awk '{ print $1 }')
[[ $sum == "$ISO_SHA512" ]] || die "$ISO's SHA-512 is $sum, not $ISO_SHA512 ($ISO_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the ISO
# or the keys (the backup drive), nor the stick's.
# Each check fails closed: a command that errors, or a block device whose
# disks can't be told, stops the run.
# on_disk SOURCE WHAT: dies if findmnt's SOURCE (a btrfs "[/subvol]" cut
# off) is on $DISK.  A source that is no block device (tmpfs, a network
# file system) is on no disk; a block device is on the disks under it
# (all of them: an md array or an LV may sit on several), a loop device on
# the one holding its backing file.
on_disk() {
    local s=${1%%\[*} d t l bf
    [[ -n $s ]] || die "can't tell what $2 is mounted from"
    [[ -b $s ]] || return 0
    d=$(lsblk -snlpo NAME,TYPE "$s" | awk '$2 == "disk" || $2 == "loop" { print $2, $1 }') ||
        die "lsblk can't tell which disk holds $2 ($s)"
    [[ -n $d ]] || die "can't tell which disk holds $2 ($s)"
    while read -r t l; do
        if [[ $t == disk ]]; then [[ $l != "$DISK" ]] || die "$2 is on $DISK"; continue; fi
        bf=$(losetup -nO BACK-FILE "$l" | sed 's/[[:space:]]*$//') && [[ $bf == /* ]] ||
            die "can't tell what file backs $l ($2)"
        bf=$(findmnt -nro SOURCE --target "$bf") || die "findmnt can't tell what holds $l's backing file ($2)"
        on_disk "$bf" "$2"
    done <<<"$d"
}
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
tran=$(lsblk -dno TRAN "$DISK") || die "lsblk can't tell how $DISK (serial $SERIAL) is attached"
[[ ${tran//[[:space:]]/} != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$ISO" "$KEYS"; do
    src=$(findmnt -nro SOURCE --target "$p") || die "findmnt can't tell what holds $p"
    on_disk "$src" "$p"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then on_disk "$src" "the stick"; fi
mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die "lsblk can't list what is mounted from $DISK"
if grep -q . <<<"$mps"; then die "something on $DISK is mounted"; fi
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }

# --- The live system: the ISO's filesystem.squashfs under a tmpfs, chrooted into ----------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.  The target is mounted inside the live root, at the
# installer's /tmp/calamares-root-*, so the live tools see it.
MAPS=()
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
teardown() {
    local pids
    findmnt -rn "$W" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroots"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
close_maps() {
    local m
    for m in ${MAPS[@]+"${MAPS[@]}"}; do
        if [[ -e /dev/mapper/$m ]]; then cryptsetup close "$m" || echo "nitrux-bootstrap: couldn't close $m" >&2; fi
    done
    MAPS=()
}
cleanup() {
    set +e
    teardown
    close_maps
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "nitrux-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=2G,mode=0700 bko-nitrux "$W"
mount --make-private "$W"
mkdir -p "$W"/{iso,lower,upper,work,live}
mount -o loop,ro "$ISO" "$W/iso"
SQFS=$W/iso/casper/filesystem.squashfs
[[ -f $SQFS ]] || die "$ISO has no /casper/filesystem.squashfs"
mount -t squashfs -o loop,ro "$SQFS" "$W/lower"
SQ=$W/lower L=$W/live
mount -t overlay overlay -o "lowerdir=$SQ,upperdir=$W/upper,workdir=$W/work" "$L"
osr=$L/usr/lib/os-release
[[ -f $osr ]] || osr=$L/etc/os-release
grep -qxE 'ID="?nitrux"?' "$osr" 2>/dev/null && grep -qxE 'VERSION_ID="?7\.0\.0"?' "$osr" ||
    die "the ISO's live root isn't Nitrux 7.0.0 (no ID=nitrux and VERSION_ID=\"7.0.0\" in its os-release)"
# shellcheck disable=SC1090  # the ISO's os-release
echo "image: $(. "$osr" && echo "${PRETTY_NAME:-$NAME}") ($ISO_NAME)"
CAL=$L/etc/calamares
mount --rbind /dev "$L/dev"; mount --make-rslave "$L/dev"
mount -t proc proc "$L/proc"
mount --rbind /sys "$L/sys"; mount --make-rslave "$L/sys"
mount -t tmpfs -o mode=0755 run "$L/run"
mkdir -p "$L/run/lock"
if [[ -d /run/udev ]]; then mkdir -p "$L/run/udev"; mount --bind /run/udev "$L/run/udev"; fi
mount -t tmpfs -o mode=1777 tmp "$L/tmp"
# casper's place for the medium (unpackfs.conf's source is
# /cdrom/casper/filesystem.squashfs).
mkdir -p "$L/cdrom"
mount --bind "$W/iso" "$L/cdrom"
live() { chroot "$L" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root LC_ALL=C "$@"; }
for t in sfdisk mkfs.fat fatlabel fsck.fat mkfs.xfs xfs_db mkfs.f2fs f2fslabel mkswap swaplabel cryptsetup rsync sed mktemp python3 udevadm partx; do
    live sh -c "command -v $t" >/dev/null || die "the live root has no $t"
done
live python3 -c 'import toml' 2>/dev/null || die "the live root's python3 has no toml (the displaymanager module's greetd needs it)"

# --- What only the ISO can tell: its installer's files, as replayed below ---------------
step "checking the installer's files against what this script replays"
bad=()
while read -r want f; do
    [[ -n $f ]] || continue
    f=${f//\$MODDIR/$MODDIR}
    if [[ ! -f $L/$f ]]; then bad+=("/$f: missing"); continue; fi
    got=$(sha256sum "$L/$f" | awk '{ print $1 }')
    [[ $got == "$want" ]] || bad+=("/$f: sha256 $got")
done <<<"$INSTALLER_SUMS"
if ((${#bad[@]})); then
    printf '    not the file this script replays: %s\n' "${bad[@]}" >&2
    die "${#bad[@]} of the live root's installer files aren't the ones this script was written from (above)"
fi
seq_got=$(exec_sequence "$CAL/settings.conf")
[[ $seq_got == "$EXEC_SEQUENCE" ]] || die "settings.conf's exec sequence is \"$seq_got\", not \"$EXEC_SEQUENCE\""
# The modules taken at their defaults have no configuration anywhere
# Calamares looks, and no settings.conf overrides /etc's.
for c in $CONFS_ABSENT; do
    [[ ! -e $CAL/modules/$c.conf && ! -e $L/usr/share/calamares/modules/$c.conf ]] ||
        die "the live root has a $c.conf, which this script doesn't replay"
done
for m in $EXEC_SEQUENCE; do
    m=${m%%@*}
    [[ ! -e $L/usr/lib/calamares/modules/$m ]] || die "the live root has /usr/lib/calamares/modules/$m (settings.conf's modules-search would take it)"
done
# The branding: bootloaderEntryName (GRUB_DISTRIBUTOR and the EFI id).
brand=""
for b in "$CAL/branding/nitrux/branding.desc" "$L/usr/share/calamares/branding/nitrux/branding.desc"; do
    [[ -f $b ]] && { brand=$b; break; }
done
[[ -n $brand ]] || die "the live root has no branding nitrux/branding.desc"
grep -qE "^[[:space:]]*bootloaderEntryName:[[:space:]]*\"?$DISTRIBUTOR\"?[[:space:]]*\$" "$brand" ||
    die "${brand#"$L"}'s bootloaderEntryName isn't $DISTRIBUTOR"
# grubcfg.conf's kernel_params, as this script has them.
kp=$(sed -n 's/^kernel_params: \["\(.*\)"\]$/\1/p' "$CAL/modules/grubcfg.conf")
[[ $kp == "$KERNEL_PARAMS" ]] || die "grubcfg.conf's kernel_params aren't the ones this script has"
STATUS=$L/var/lib/dpkg/status
[[ $(status_version "$STATUS" calamares) == "$CALAMARES_VERSION" ]] || die "the live root's calamares isn't $CALAMARES_VERSION ($(status_version "$STATUS" calamares))"
kv=$(status_version "$STATUS" "$KPMCORE_PKG")
[[ $kv == "$KPMCORE_UPSTREAM"-* ]] || die "the live root's $KPMCORE_PKG isn't $KPMCORE_UPSTREAM ($kv)"
[[ $(status_version "$STATUS" cryptsetup) == "$CRYPTSETUP_VERSION" ]] || die "the live root's cryptsetup isn't $CRYPTSETUP_VERSION"
echo "    calamares $CALAMARES_VERSION, $KPMCORE_PKG $kv, cryptsetup $CRYPTSETUP_VERSION; grub-efi-amd64-bin $(status_version "$STATUS" grub-efi-amd64-bin), grub-efi-amd64-signed $(status_version "$STATUS" grub-efi-amd64-signed), shim-signed $(status_version "$STATUS" shim-signed)"
[[ -f $L/usr/lib/grub/x86_64-efi/argon2.mod ]] && a2=yes || a2=no
echo "    GRUB's x86_64-efi/argon2.mod: $a2 (both key slots are argon2id: GRUB must derive it)"

# The welcome page's RAM check (required): the installer stops below 95 %
# of requiredRam.
mem=$(awk '/^MemTotal:/ { print $2 * 1024 }' /proc/meminfo)
[[ $mem =~ ^[0-9]+$ ]] || die "can't read MemTotal"
(( mem * 20 >= REQUIRED_RAM_B * 19 )) || die "this machine has $mem bytes of RAM: the installer wants at least 95 % of $REQUIRED_RAM_B (4.00 GiB)"

# --- partition: erase, the table, LUKS2, the file systems ------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
# What sits on $DISK's partitions, children first (each once: an md array on
# two partitions is listed under both).  Wiping one that also sits on
# another disk (an md array, an LV of a wider volume group) would write
# there too, so any such stops the run; the rest is taken down, and only
# then are the partitions and the disk wiped.
holders=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && !seen[$1]++' | tac) ||
    die "lsblk can't list what sits on $DISK"
while read -r n t; do
    [[ -n $n ]] || continue
    case $t in crypt|lvm|raid*) ;; *) die "$n on $DISK is a $t: this script takes down only crypt, lvm and raid holders" ;; esac
    others=$(lsblk -snlpo NAME,TYPE "$n" | awk -v d="$DISK" '$2 == "disk" && $1 != d { print $1 }' | sort -u | paste -sd ' ' -) ||
        die "lsblk can't tell which disks $n sits on"
    [[ -z $others ]] || die "$n ($t) on $DISK also sits on $others: take it down by hand first"
done <<<"$holders"
while read -r n t; do
    case $t in
    crypt) cryptsetup close "$n" ;;
    lvm) command -v dmsetup >/dev/null || die "this system has no dmsetup for $n"; dmsetup remove "$n" ;;
    raid*) command -v mdadm >/dev/null || die "this system has no mdadm for $n"; mdadm --stop "$n" ;;
    esac
done <<<"$holders"
lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" { f = 1 } END { exit f }' ||
    die "something still sits on $DISK's partitions"
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (old GPT backup header, signatures).
sectors=$(blockdev --getsz "$DISK")
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle

lss=$(blockdev --getss "$DISK")
total=$(( $(blockdev --getsize64 "$DISK") / lss ))
# The welcome page's storage check: the disk holds requiredStorage.
(( total * lss > REQUIRED_B )) || die "$DISK is $((total * lss)) bytes: the installer wants more than $REQUIRED_B (15.21 GiB)"
layout_plan "$lss" "$total" "$mem" >"$W/plan"
step "partitioning: doAutopartition's layout ($total sectors of $lss bytes, MemTotal $mem bytes)"
while read -r n s z name; do echo "layout: p$n start=$s size=$z name=$name"; done <"$W/plan"
grep -q " $SWAP_NAME\$" "$W/plan" && SWAPN=$(awk -v s="$SWAP_NAME" '$4 == s { print $1 }' "$W/plan") || SWAPN=""
[[ $(wc -l <"$W/plan") -ge 4 ]] || die "the layout has no room for NX_ROOT, NX_HOME and NX_VAR_LIB"

# kpmcore's sfdisk backend, each step as it runs it: the table
# (CreatePartitionTableJob), then for each partition a NewOperation:
# sfdisk --append, its GPT name, the file system (for LUKS2: luksFormat,
# open, the inner file system), the GPT type for its file system, the file
# system's label, its check; the ESP flag after the ESP's.  Each table
# change is followed by kpmcore's commit (udevadm settle, partx --update).
commit_table() {
    udevadm settle --timeout=5 || true
    live partx --update "$DISK" 2>/dev/null || true
    udevadm trigger --subsystem-match=block 2>/dev/null || true
    udevadm settle --timeout=5 || true
}
# pass_line: the passphrase and a newline, as kpmcore writes it to
# cryptsetup's stdin (never a command line).
pass_line() { cat "$KEY"; printf '\n'; }
printf 'label: gpt\nwrite\n' | live sfdisk --wipe=always "$DISK" >"$W/sfdisk.log" 2>&1 ||
    { tail -n 5 "$W/sfdisk.log"; die "sfdisk couldn't make the GPT"; }
grep -q 'Script header accepted' "$W/sfdisk.log" || die "sfdisk didn't accept the table's header"
commit_table
declare -A DEV MAP_OF LUKS_OF
while read -r n s z name; do
    p=$(part "$n")
    printf 'start=%s size=%s\nwrite\n' "$s" "$z" | live sfdisk --force --append "$DISK" >"$W/sfdisk-$n.log" 2>&1 ||
        { tail -n 5 "$W/sfdisk-$n.log"; die "sfdisk couldn't add partition $n"; }
    grep -q "Created a new partition $n" "$W/sfdisk-$n.log" || die "sfdisk didn't make partition $n ($(tail -n 1 "$W/sfdisk-$n.log"))"
    commit_table
    for _ in $(seq 20); do [[ -b $p ]] && break; sleep 1; udevadm settle; done
    [[ -b $p ]] || die "no $p after partitioning"
    live sfdisk --part-label "$DISK" "$n" "$name" >/dev/null 2>&1 || die "sfdisk couldn't name partition $n $name"
    commit_table
    DEV[$name]=$p
    if [[ $name == "$ESP_NAME" ]]; then
        live mkfs.fat -F32 -I -v "$p" >/dev/null
        live sfdisk --part-type "$DISK" "$n" EBD0A0A2-B9E5-4433-87C0-68B6B72699C7 >/dev/null 2>&1 || die "sfdisk couldn't type the ESP"
        live fatlabel "$p" -r >/dev/null 2>&1 || die "fatlabel -r $p failed"
        live fsck.fat -a -w -v "$p" >/dev/null 2>&1 || die "fsck.fat $p failed"
        # SetPartFlagsJob: the ESP flag.
        live sfdisk --part-type "$DISK" "$n" "$GUID_ESP" >/dev/null 2>&1 || die "sfdisk couldn't flag the ESP"
        commit_table
        continue
    fi
    # CreateFileSystemJob's type for luks2: kpmcore has none, so Linux
    # filesystem (sfdisk's default for --append already).
    live sfdisk --part-type "$DISK" "$n" "$GUID_LINUX" >/dev/null 2>&1 || die "sfdisk couldn't type partition $n"
    pass_line | live cryptsetup --use-random --key-size 512 --hash sha512 --batch-mode --force-password --type luks2 luksFormat "$p"
    u=$(live cryptsetup luksUUID "$p")
    [[ $u =~ ^[0-9a-f-]{36}$ ]] || die "$p's LUKS UUID is \"$u\""
    m=luks-$u
    pass_line | live cryptsetup open "$p" "$m"
    MAPS+=("$m")
    udevadm settle
    [[ -b /dev/mapper/$m ]] || die "no /dev/mapper/$m"
    MAP_OF[$name]=$m LUKS_OF[$name]=$u
    case $name in
    NX_ROOT) live mkfs.xfs -f "/dev/mapper/$m" >/dev/null
             live xfs_db -x -c 'sb 0' -c "label $name" "/dev/mapper/$m" >/dev/null ;;
    NX_HOME|NX_VAR_LIB) live mkfs.f2fs -f "/dev/mapper/$m" >/dev/null
             live f2fslabel "/dev/mapper/$m" "$name" >/dev/null ;;
    "$SWAP_NAME") live mkswap "/dev/mapper/$m" >/dev/null
             live swaplabel --label "$SWAP_LABEL" "/dev/mapper/$m" ;;
    *) die "no file system for $name" ;;
    esac
    udevadm settle
done <"$W/plan"
for name in NX_ROOT NX_HOME NX_VAR_LIB; do [[ -n ${MAP_OF[$name]:-} ]] || die "no $name"; done
ESP=${DEV[$ESP_NAME]}
ESP_UUID=$(blkid -s UUID -o value "$ESP")
[[ -n $ESP_UUID ]] || die "no UUID for $ESP"
SWAP_MAP=${MAP_OF[$SWAP_NAME]:-}
live sfdisk -d "$DISK" | sed 's/^/    /'
for name in NX_ROOT NX_HOME NX_VAR_LIB ${SWAPN:+$SWAP_NAME}; do
    live cryptsetup luksDump "${DEV[$name]}" | awk -v n="$name" '/^(Version|UUID):/ || /^[[:space:]]+(PBKDF|Memory|Threads|Time cost):/ { sub(/^[[:space:]]+/, ""); printf "    %s %s\n", n, $0 }'
done

# --- mount ------------------------------------------------------------------------------
# The partitions and mount.conf's extraMounts (efivarfs: the firmware is
# EFI), sorted by mount point, with mount.conf's options; the installer's
# mount point is tempfile.mkdtemp's.
TL=$(live mktemp -d /tmp/calamares-root-XXXXXXXX)
T=$L$TL
ROOTP=${DEV[NX_ROOT]}
root_ssd=$(disk_ssd /sys/block "$(fstab_module_disk "$ROOTP")")
ROOT_OPTS=$OPT_XFS
[[ $root_ssd != yes ]] || ROOT_OPTS=$OPT_XFS,$OPT_XFS_SSD
step "mounting the target at $TL (the root's disk an SSD: $root_ssd)"
mnt() { live mount "$@" || die "mount $* failed (the mount module would only warn, and unpackfs write into the wrong file system)"; }
mnt -t xfs -o "$ROOT_OPTS" "/dev/mapper/${MAP_OF[NX_ROOT]}" "$TL"
mkdir -p "$T/boot/efi"; mnt -t vfat -o "$OPT_EFI" "$ESP" "$TL/boot/efi"
mkdir -p "$T/dev"; mnt -o bind /dev "$TL/dev"
mkdir -p "$T/dev/pts"; mnt -o bind /dev/pts "$TL/dev/pts"
mkdir -p "$T/home"; mnt -t f2fs -o "$OPT_F2FS" "/dev/mapper/${MAP_OF[NX_HOME]}" "$TL/home"
mkdir -p "$T/proc"; mnt -t proc -o defaults proc "$TL/proc"
mkdir -p "$T/run"; mnt -t tmpfs -o defaults tmpfs "$TL/run"
mkdir -p "$T/run/udev"; mnt -o bind /run/udev "$TL/run/udev"
mkdir -p "$T/sys"; mnt -t sysfs -o defaults sys "$TL/sys"
mnt -t efivarfs -o defaults efivarfs "$TL/sys/firmware/efi/efivars"
mkdir -p "$T/var/lib"; mnt -t f2fs -o "$OPT_F2FS" "/dev/mapper/${MAP_OF[NX_VAR_LIB]}" "$TL/var/lib"

# --- unpackfs ---------------------------------------------------------------------------
step "unpackfs: rsync of casper/filesystem.squashfs to /"
mkdir -p "$L/tmp/bko-squashfs"; mount --bind "$SQ" "$L/tmp/bko-squashfs"
t0=$(date +%s)
set +e
live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ --exclude /run/ \
    /tmp/bko-squashfs/ "$TL/"
rc=$?
set -e
# 23: xattrs the ESP's FAT can't hold, which the installer lets pass.
[[ $rc -eq 0 || $rc -eq 23 ]] || die "rsync failed with $rc"
umount "$L/tmp/bko-squashfs"; rmdir "$L/tmp/bko-squashfs"
[[ $(stat -c %a "$T") != 777 ]] || chmod 755 "$T"
echo "copy took $(( $(date +%s) - t0 )) s (rsync $rc); used: / $(df -h --output=used "$T" | tail -n 1 | tr -d ' '), /home $(df -h --output=used "$T/home" | tail -n 1 | tr -d ' '), /var/lib $(df -h --output=used "$T/var/lib" | tail -n 1 | tr -d ' ')"
# Paths written below from outside the target (by this shell, or by the live
# root's tools, whose / isn't the target's) must land inside the target as
# this shell follows their links, so that no link (absolute, a relative one
# climbing out, or a linked parent directory) lands a write on the stick's
# or the live root's own files.  WRITE_FILES are written through (their own
# link followed): each must resolve inside the target.  WRITE_DIRS are the
# directories files are made, replaced or removed in: each must resolve
# inside the target.  A file removed before it is written anew counts by
# its directory only.  What only the target's own tools write (in_root)
# follows the target's links inside the target, and isn't listed.
# Checked here and again after the image's own scripts have run.
TR=$(realpath "$T")
WRITE_FILES="etc/fstab etc/crypttab etc/conf.d/dmcrypt etc/locale.gen etc/locale.conf etc/default/locale etc/timezone
    etc/hostname etc/hosts etc/vconsole.conf etc/X11/xorg.conf.d/00-keyboard.conf etc/default/keyboard
    etc/default/grub etc/sudoers.d/10-installer etc/greetd/config.toml etc/greetd/environments
    usr/sbin/policy-rc.d crypto_keyfile.bin
    etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf usr/share/initramfs-tools/hooks/encrypt_hook
    etc/init.d/ssh etc/init.d/avahi-daemon etc/firewalld/zones/public.xml $DNSCRYPT_TOML $DNSCRYPT_DNSMASQ
    root/.ssh/authorized_keys etc/ssh/sshd_config.d/10-backshot1.conf"
WRITE_DIRS="etc etc/default etc/default/grub.d etc/conf.d etc/greetd etc/init.d etc/firewalld etc/firewalld/zones
    etc/ssh etc/ssh/sshd_config.d root root/.ssh etc/NetworkManager/system-connections tmp usr/sbin run
    etc/X11/xorg.conf.d etc/initramfs-tools/conf.d usr/share/initramfs-tools/hooks etc/sudoers.d boot/efi"
check_writes() {
    local f r
    for f in $WRITE_FILES $WRITE_DIRS; do
        r=$(realpath -m -- "$T/$f") || die "the image's /$f doesn't resolve (a link loop?)"
        [[ $r == "$TR"/* ]] || die "the image's /$f resolves to $r, outside the target"
    done
}
check_writes
# in_root CMD...: in the target, as the installer's target_env_call runs it;
# stdin from nowhere (no terminal).
in_root() { chroot "$T" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C.UTF-8 DEBIAN_FRONTEND=noninteractive "$@" </dev/null; }
# shellprocess CMD: a shellprocess command in the target (dontChroot false:
# ${ROOT} is /), as CommandList runs it: /bin/sh -c.
# A command over its timeout (120 s in all four) fails the step.
shellprocess() { in_root timeout 120 /bin/sh -c "$1"; }
# shellprocess_run INSTANCE: each command of shellprocess_INSTANCE.conf, in
# order, the first failure stopping the run (none is set non-fatal).
shellprocess_run() {
    local c conf="$CAL/modules/shellprocess_$1.conf" n=0
    grep -qx 'dontChroot: false' "$conf" || die "shellprocess_$1.conf doesn't run in the target"
    while IFS= read -r c; do
        n=$((n + 1))
        echo "    $1 [$n]: $c"
        shellprocess "$c" >>"$W/shellprocess.log" 2>&1 || { tail -n 15 "$W/shellprocess.log"; die "$1's command $n failed"; }
    done < <(shellprocess_script "$conf")
    (( n > 0 )) || die "shellprocess_$1.conf has no script"
}
# (No ssh-keygen: the image has no openssh-client; it comes with
# BackShot1's openssh-server, and is checked there.)
for t in cryptsetup update-initramfs lsinitramfs grub-install grub-mkconfig update-grub locale-gen groupadd useradd usermod \
    chpasswd chown getent rc-update which bash; do
    in_root sh -c "command -v $t" >/dev/null || die "the image has no $t"
done
[[ -f $T/boot/vmlinuz-$KVER && -d $T/usr/lib/modules/$KVER ]] || die "the image has no /boot/vmlinuz-$KVER and its modules"
for k in "$T"/boot/vmlinuz-*; do
    [[ $k == "$T/boot/vmlinuz-$KVER" ]] || die "the image has another kernel than $KVER (${k#"$T"}): update-initramfs -k all would make more"
done
GRUB_DEFAULTS=$T/etc/default/grub
[[ -f $GRUB_DEFAULTS ]] || die "the image has no /etc/default/grub (grubcfg would write grubcfg.conf's defaults instead)"
[[ -f $T/usr/bin/linker && -f $T/usr/bin/undebianize ]] || die "the image has no /usr/bin/linker or /usr/bin/undebianize"
echo "    the image's linker: sha256 $(sha256sum "$T/usr/bin/linker" | cut -c1-64); undebianize: sha256 $(sha256sum "$T/usr/bin/undebianize" | cut -c1-64)"
grep -q '/opt/7 /usr/bin/dpkg' "$T/usr/bin/linker" || die "the image's linker doesn't link /usr/bin/dpkg to /opt/7"
grep -q 'update-grub' "$T/usr/bin/undebianize" && grep -q '/var/lib/dpkg' "$T/usr/bin/undebianize" ||
    die "the image's undebianize doesn't run update-grub and remove /var/lib/dpkg"
[[ $(status_version "$T/var/lib/dpkg/status" cryptsetup-initramfs) == 2:2.8.6-* ]] || die "the image has no cryptsetup-initramfs 2.8.6"
# no_daemons, daemons_back: a policy-rc.d while dpkg runs package scripts
# (nothing started in the chroot).
no_daemons() { printf '#!/bin/sh\nexit 101\n' >"$T/usr/sbin/policy-rc.d"; chmod 755 "$T/usr/sbin/policy-rc.d"; }
daemons_back() { rm -f "$T/usr/sbin/policy-rc.d"; }
# os-prober off while GRUB's menu is made (the stick and the backup drive
# not listed): a drop-in Debian's grub-mkconfig reads after /etc/default/grub.
NO_PROBER=$T/etc/default/grub.d/zz-bko-no-os-prober.cfg
grubd_made=no
prober_off() {
    [[ -d $T/etc/default/grub.d ]] || { mkdir "$T/etc/default/grub.d"; grubd_made=yes; }
    printf '# nitrux-bootstrap.sh, while it builds: no other disk in the menu\nGRUB_DISABLE_OS_PROBER=true\n' >"$NO_PROBER"
}
prober_back() {
    rm -f "$NO_PROBER"
    if [[ $grubd_made == yes ]]; then rmdir "$T/etc/default/grub.d"; grubd_made=no; fi
}

# --- machineid ------------------------------------------------------------------------------
step "machineid: nothing (systemd, dbus, symlink false; no entropy files)"
echo "    the image's /etc/machine-id: $( [[ -s $T/etc/machine-id ]] && cat "$T/etc/machine-id" || echo none ), D-Bus's: $( [[ -s $T/var/lib/dbus/machine-id ]] && cat "$T/var/lib/dbus/machine-id" || echo none )"

# --- locale (the time zone), keyboard, localecfg ------------------------------------------
step "time zone $TZONE, keyboard $KEYMAP, locale $LOCALE"
[[ -e $T/usr/share/zoneinfo/$TZONE ]] || die "the image has no zoneinfo for $TZONE"
in_root rm -f /etc/localtime
in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime
echo "$TZONE" >"$T/etc/timezone"
# keyboard (keyboard.conf: the default xorg file name): KEYMAP= in
# vconsole.conf, the X11 file, /etc/default/keyboard.
vconsole_rewrite "$T/etc/vconsole.conf" "$KEYMAP" >"$W/vconsole.conf"
cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"
mkdir -p "$T/etc/X11/xorg.conf.d"
x11_keyboard_text "$KEYMAP" "" >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"
if [[ -d $T/etc/default ]]; then
    keyboard_default_text "$KBMODEL" "$KEYMAP" >"$W/keyboard"
    cat "$W/keyboard" >"$T/etc/default/keyboard"
fi
# localecfg: locale.gen rewritten and locale-gen when the live system has an
# /etc/locale.gen; then locale.conf, and /etc/default/locale.
if [[ -e $L/etc/locale.gen ]]; then
    [[ -f $T/etc/locale.gen ]] || die "the image has no /etc/locale.gen (localecfg would fail)"
    locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" >"$W/locale.gen"
    cat "$W/locale.gen" >"$T/etc/locale.gen"
    in_root locale-gen >/dev/null
fi
locale_conf_text "$LOCALE" >"$T/etc/locale.conf"
[[ ! -d $T/etc/default ]] || locale_conf_text "$LOCALE" >"$T/etc/default/locale"

# --- luksbootkeyfile ----------------------------------------------------------------------
step "luksbootkeyfile: /crypto_keyfile.bin in a second slot of each container (--pbkdf $LUKS2_HASH)"
# The key file from the host's /dev/urandom, made with the safe umask (600);
# then for each container, / first: luksDump, luksAddKey with the
# passphrase on stdin, in the target.
(umask 077; head -c "$KEYFILE_BYTES" /dev/urandom >"$T/crypto_keyfile.bin")
[[ $(stat -c %s.%a "$T/crypto_keyfile.bin") == "$KEYFILE_BYTES.600" ]] || die "/crypto_keyfile.bin isn't $KEYFILE_BYTES bytes, mode 600"
for name in NX_ROOT NX_HOME NX_VAR_LIB ${SWAPN:+$SWAP_NAME}; do
    d=${DEV[$name]}
    [[ $(in_root cryptsetup luksDump "$d" | sed -n 's/^Version:[[:space:]]*//p') == 2 ]] || die "$d isn't LUKS2"
    chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin cryptsetup luksAddKey --pbkdf "$LUKS2_HASH" "$d" /crypto_keyfile.bin <"$KEY" ||
        die "luksAddKey on $d failed"
    in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin "$d" || die "/crypto_keyfile.bin doesn't open $d"
    slots=$(in_root cryptsetup luksDump "$d" | awk '/^Keyslots:/ { k = 1; next } /^[A-Z]/ { k = 0 } k && /^[[:space:]]+[0-9]+: luks2/ { n++ } END { print n + 0 }')
    pbkdfs=$(in_root cryptsetup luksDump "$d" | awk '/^Keyslots:/ { k = 1; next } /^[A-Z]/ { k = 0 } k && /PBKDF:/ { print $2 }' | sort -u | paste -sd ' ' -)
    [[ $slots == 2 ]] || die "$d has $slots key slots, not 2"
    [[ $pbkdfs == argon2id ]] || die "$d's key slots' PBKDFs are \"$pbkdfs\", not argon2id"
done

# --- fstab, openrcdmcryptcfg --------------------------------------------------------------
step "fstab, crypttab, /etc/conf.d/dmcrypt"
echo "fstab module: $(fstab_module_disk "$ROOTP") ssd=$root_ssd"
fstab_text "$ESP_UUID" "${MAP_OF[NX_ROOT]}" "${MAP_OF[NX_HOME]}" "${MAP_OF[NX_VAR_LIB]}" "$SWAP_MAP" "$ROOT_OPTS" "$root_ssd" >"$T/etc/fstab"
# The module's own test: the key file is in the target, so it is the key.
[[ -f $T/crypto_keyfile.bin ]] || die "no /crypto_keyfile.bin for the fstab module"
ct=()
for name in NX_ROOT NX_HOME NX_VAR_LIB ${SWAPN:+$SWAP_NAME}; do ct+=("${MAP_OF[$name]}" "${LUKS_OF[$name]}"); done
crypttab_text /crypto_keyfile.bin "${ct[@]}" >"$T/etc/crypttab"
mkdir -p "$T/etc/conf.d"
[[ -f $T/$DMCRYPT_CONF ]] && dm_had=yes || dm_had=no
dmcrypt_append "${MAP_OF[NX_HOME]}" "${LUKS_OF[NX_HOME]}" "${MAP_OF[NX_VAR_LIB]}" "${LUKS_OF[NX_VAR_LIB]}" >>"$T/$DMCRYPT_CONF"
grep -v '^#' "$T/etc/fstab" | sed 's/^/    fstab: /'
grep -v '^#' "$T/etc/crypttab" | sed 's/^/    crypttab: /'
echo "    /etc/conf.d/dmcrypt (the image had one: $dm_had), now ending:"
tail -n 8 "$T/$DMCRYPT_CONF" | sed 's/^/      /'

# --- users ------------------------------------------------------------------------------
step "users: $USERNAME (no autologin), host name $HOST"
# SetupSudoJob, SetupGroupsJob (each of defaultGroups made if missing:
# groupadd, not a system group), CreateUserJob, the groups, chown; the
# passwords; the host name.
printf '%%%s ALL=(ALL) ALL\n' "$SUDO_GROUP" >"$T/etc/sudoers.d/10-installer"
chmod 440 "$T/etc/sudoers.d/10-installer"
made=()
for g in $GROUPS_WANTED; do
    awk -F: -v g="$g" '$1 == g { f = 1 } END { exit !f }' "$T/etc/group" && continue
    in_root groupadd "$g"; made+=("$g")
done
echo "    groups made: ${made[*]:-none}"
[[ -x $T$USER_SHELL || -L $T$USER_SHELL ]] || die "the image has no $USER_SHELL"
in_root useradd -m -U -s "$USER_SHELL" -c "$USERNAME" "$USERNAME"
in_root usermod -aG "$(tr ' ' ',' <<<"$GROUPS_WANTED")" "$USERNAME"
in_root chown -R "$USERNAME:$USERNAME" "/home/$USERNAME"
# The password, hashed by libxcrypt's default method as SetPasswordJob's
# crypt_gensalt(NULL, ...) gives it (yescrypt); root's: usermod -p '!'
# (setRootPassword false: an empty root password disables root).  The
# password is the fixed test one, written to no file: the disk passphrase
# may be the same bytes, and the leak check below would find it.
printf '%s:%s\n' "$USERNAME" "$TESTER_PASSWORD" | chroot "$T" /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chpasswd -c YESCRYPT ||
    die "chpasswd -c YESCRYPT failed: the image's shadow can't make the installer's yescrypt hash"
[[ $(in_root getent shadow "$USERNAME" | cut -d: -f2) == '$y$'* ]] || die "$USERNAME's password isn't a yescrypt hash"
in_root usermod -p '!' root
echo "$HOST" >"$T/etc/hostname"
hosts_text "$HOST" >"$T/etc/hosts"
echo "    $USERNAME is UID $(in_root id -u "$USERNAME"), groups $(in_root id -nG "$USERNAME")"

# --- displaymanager (greetd) ----------------------------------------------------------------
step "displaymanager: greetd for Hyprland"
[[ -e $T/usr/bin/greetd || -e $T/usr/sbin/greetd ]] || die "the image has no greetd"
[[ -e $T/usr/share/xsessions/$DE_DESKTOP.desktop || -e $T/usr/share/wayland-sessions/$DE_DESKTOP.desktop ]] ||
    die "the image has no $DE_DESKTOP.desktop session (the module would look for another executable)"
[[ -e $T$DE_EXEC ]] || die "the image has no $DE_EXEC"
# DMgreetd (basicSetup false): desktop_environment_setup writes
# /etc/greetd/environments; set_autologin (no autologin) loads config.toml
# with python's toml, sets [terminal] vt "next" and default_session's user,
# picks the greeter's command, drops initial_session, dumps it back.  Run
# with the live root's python3 and toml, as the installer runs it.
mkdir -p "$T/etc/greetd"
live python3 -I - "$TL" "$GREETER_USER" "$DE_EXEC" <<'PY' || die "the displaymanager module's greetd step failed"
import os, sys, toml
root, greeter_user, de = sys.argv[1:4]
p = lambda x: os.path.join(root, x)
with open(p("etc/greetd/environments"), "w") as f:
    f.write(de)
    f.write("\n")
data = {}
if os.path.exists(p("etc/greetd/config.toml")):
    with open(p("etc/greetd/config.toml"), "r") as f:
        data = toml.load(f)
data["terminal"] = dict(vt="next")
if not data.get("default_session", None):
    data["default_session"] = {}
data["default_session"]["user"] = greeter_user
if os.path.exists(p("usr/bin/gtkgreet")) and os.path.exists(p("usr/bin/cage")):
    data["default_session"]["command"] = "cage -d -s -- gtkgreet"
elif os.path.exists(p("usr/bin/tuigreet")):
    data["default_session"]["command"] = "tuigreet --remember --time --issue --asterisks --cmd " + de
elif os.path.exists(p("usr/bin/ddlm")):
    data["default_session"]["command"] = "ddlm --target " + de
else:
    data["default_session"]["command"] = "agreety --cmd " + de
if "initial_session" in data:
    del data["initial_session"]
with open(p("etc/greetd/config.toml"), "w") as f:
    toml.dump(data, f)
PY

# --- networkcfg, hwclock, services-openrc --------------------------------------------------
step "networkcfg, hwclock, services-openrc"
# networkcfg: the live session's NetworkManager connections (the image's
# stand in: none new) and its /etc/resolv.conf (the rescue's, by its
# contents, stands in).
if [[ -d $L/etc/NetworkManager/system-connections && -d $T/etc/NetworkManager/system-connections ]]; then
    for c in "$L"/etc/NetworkManager/system-connections/*; do
        [[ -e $c || -L $c ]] || continue
        [[ ${c##*/} != LTSP && ! -e $T/etc/NetworkManager/system-connections/${c##*/} ]] || continue
        cp -P "$c" "$T/etc/NetworkManager/system-connections/"
    done
fi
[[ ! -d $L/etc/netplan ]] || die "the live root has /etc/netplan: networkcfg would write netplan files, which this script doesn't"
if [[ -s /etc/resolv.conf ]]; then
    rm -f "$T/etc/resolv.conf"
    cp -L /etc/resolv.conf "$T/etc/resolv.conf"
    chmod 644 "$T/etc/resolv.conf"
fi
in_root hwclock --systohc --utc 2>/dev/null || in_root hwclock --systohc --utc --directisa 2>/dev/null ||
    echo "    hwclock: neither the RTC nor the ISA method worked (the installer goes on too)"
# services-openrc: rc-update del for each disabled service that has an
# init script and whose runlevel exists (not mandatory: a failure warns).
for s in $SERVICES_DISABLE; do
    if [[ -e $T/etc/init.d/$s && -d $T/etc/runlevels/default ]]; then
        in_root rc-update del "$s" default >/dev/null 2>&1 || echo "    rc-update del $s default failed (the module warns and goes on)"
    else
        echo "    no /etc/init.d/$s (the module warns and goes on)"
    fi
done

# --- shellprocess nx-SP#01linker, nx-SP#02initrd ------------------------------------------
step "nx-SP#01linker: dpkg and apt back; nx-SP#02initrd: MODULES=dep"
shellprocess_run 'nx-SP#01linker'
in_root dpkg-query -W -f '${Version}' dpkg >/dev/null || die "dpkg doesn't work in the target after linker"
shellprocess_run 'nx-SP#02initrd'
grep -E '^(MODULES|COMPRESS|FSTYPE)=' "$T/etc/initramfs-tools/conf.d/nitrux-initramfs.conf" | sed 's/^/    /' || true
check_writes

# --- initramfscfg, initramfs --------------------------------------------------------------
step "initramfscfg (encrypt_hook) and initramfs (update-initramfs -k all -c -t)"
cp --preserve=mode,timestamps "$L/$MODDIR/initramfscfg/encrypt_hook" "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chown 0:0 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
chmod 755 "$T/usr/share/initramfs-tools/hooks/encrypt_hook"
(umask 077; printf 'UMASK=0077\n' >"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf")
in_root update-initramfs -k all -c -t >"$W/initramfs.log" 2>&1 || { tail -n 15 "$W/initramfs.log"; die "update-initramfs failed"; }
grep -iE 'warning|error' "$W/initramfs.log" | head -n 8 | sed 's/^/    /' || true
INITRD=/boot/initrd.img-$KVER
[[ -s $T$INITRD ]] || die "no $INITRD"

# --- grubcfg ------------------------------------------------------------------------------
step "grubcfg: /etc/default/grub's command line, GRUB_DISTRIBUTOR, GRUB_ENABLE_CRYPTODISK"
in_root sh -c 'which dracut' >/dev/null 2>&1 && die "the image has dracut: grubcfg would use systemd naming (rd.luks.uuid), which this script doesn't replay"
in_root sh -c 'which plymouth' >/dev/null 2>&1 && ply=yes || ply=no
mapfile -t existing < <(grub_default_params "$GRUB_DEFAULTS")
cmdline=$(grub_cmdline "${LUKS_OF[NX_ROOT]}" "${MAP_OF[NX_ROOT]}" "$ply" "$SWAP_MAP" ${existing[@]+"${existing[@]}"})
echo "    plymouth: $ply; the image's GRUB_CMDLINE_LINUX_DEFAULT: ${existing[*]:-(none)}"
grub_default_rewrite "$GRUB_DEFAULTS" "$cmdline" "$DISTRIBUTOR" >"$W/grub.default"
cat "$W/grub.default" >"$GRUB_DEFAULTS"
grep -E '^GRUB_' "$GRUB_DEFAULTS" | sed 's/^/    /'

# --- bootloader ---------------------------------------------------------------------------
step "bootloader: grub-install --bootloader-id=$EFI_ID, EFI/boot, grub-mkconfig"
prober_off
in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force \
    >"$W/grub-install.log" 2>&1 || { tail -n 15 "$W/grub-install.log"; die "grub-install failed"; }
grep -iE 'warning|error|secure boot|shim|efibootmgr' "$W/grub-install.log" | head -n 6 | sed 's/^/    /' || true
# vfat_correct_case: EFI and boot as the ESP has them, made when missing
# (installEFIFallback false: nothing copied into it).
efi=$T/boot/efi
cased() {
    local c
    for c in "$1"/*; do
        [[ -e $c && $(printf '%s' "${c##*/}" | tr 'A-Z' 'a-z') == "$(printf '%s' "$2" | tr 'A-Z' 'a-z')" ]] && { echo "$c"; return; }
    done
    echo "$1/$2"
}
efi_dir=$(cased "$efi" EFI)
mkdir -p "$efi_dir"
boot_dir=$(cased "$efi_dir" boot)
mkdir -p "$boot_dir"
in_root grub-mkconfig -o /boot/grub/grub.cfg >"$W/grub-mkconfig.log" 2>&1 || { tail -n 15 "$W/grub-mkconfig.log"; die "grub-mkconfig failed"; }
prober_back
efibootmgr -v >"$W/efibootmgr.txt" 2>&1 || true
nvram=$(grep -iE "^Boot[0-9A-F]{4}\*? +$EFI_ID([[:space:]]|\$)" "$W/efibootmgr.txt" | head -n 1 || true)
[[ -n $nvram ]] || die "grub-install made no NVRAM entry named $EFI_ID"
echo "    NVRAM: $nvram"
id_dir=$(cased "$efi_dir" "$EFI_ID")
[[ -d $id_dir ]] || die "grub-install made no EFI/$EFI_ID on the ESP"
find "$efi" -type f | sed "s|^$T|    ESP: |" | sort

# --- packages -----------------------------------------------------------------------------
step "packages: apt-get --purge remove the installer and the live system, autoremove"
dpkg_state() { in_root dpkg-query -W -f '${db:Status-Status} ${Package}\n' 2>/dev/null | awk '$1 == "installed" { print $2 }' | LC_ALL=C sort; }
before=$(dpkg_state)
no_daemons
# shellcheck disable=SC2086  # the list's words
in_root apt-get --purge -q -y remove $PKG_REMOVE >"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's remove failed"; }
grep -E "^Package '.*' is not installed, so not removed" "$W/packages.log" | sed 's/^/    /' || true
in_root apt-get --purge -q -y autoremove >>"$W/packages.log" 2>&1 ||
    { tail -n 15 "$W/packages.log"; die "the packages module's autoremove failed"; }
daemons_back
after=$(dpkg_state)
echo "    packages out: $(LC_ALL=C comm -23 <(echo "$before") <(echo "$after") | paste -sd ' ' -)"
gone=$(grep -xF -f <(tr ' ' '\n' <<<"$PKG_REMOVE") <<<"$after" | paste -sd ' ' -) || true
[[ -z $gone ]] || die "still installed after the packages module: $gone"
check_writes

# --- BackShot1's SSH, before undebianize ----------------------------------------------------
step "SSH for BackShot1: openssh-server from Debian's snapshot $SNAPSHOT, checked against its signed lists, dpkg -i"
[[ -s $T$DEBIAN_KEYRING ]] || die "the image has no $DEBIAN_KEYRING"
want=(openssh-server)
for p in avahi-daemon efibootmgr python3; do
    [[ -n $(status_version "$T/var/lib/dpkg/status" "$p") ]] || want+=("$p")
done
A=/run/bko-apt
mkdir -p "$T$A/lists/partial" "$T$A/cache/archives/partial" "$T$A/sources.list.d" "$T$A/preferences.d"
scheme=https
[[ -s $T/etc/ssl/certs/ca-certificates.crt ]] || scheme=http
printf 'deb [signed-by=%s check-valid-until=no] %s://snapshot.debian.org/archive/debian/%s %s main\n' \
    "$DEBIAN_KEYRING" "$scheme" "$SNAPSHOT" "$SNAPSHOT_SUITE" >"$T$A/sources.list.d/bko-snapshot.list"
cp -L /etc/resolv.conf "$W/resolv.conf"
mount --bind "$W/resolv.conf" "$T/etc/resolv.conf"
APT_OPTS=(-o "Dir::State::Lists=$A/lists" -o "Dir::Cache=$A/cache" -o Dir::Etc::SourceList=/dev/null
          -o "Dir::Etc::SourceParts=$A/sources.list.d" -o Dir::Etc::Preferences=/dev/null
          -o "Dir::Etc::PreferencesParts=$A/preferences.d" -o Acquire::Check-Valid-Until=false
          -o Acquire::Languages=none -o APT::Install-Recommends=false)
apt_bko() { in_root apt-get "${APT_OPTS[@]}" "$@"; }
apt_bko update >"$W/apt-bko.log" 2>&1 || { tail -n 5 "$W/apt-bko.log"; die "apt-get update of the snapshot failed: does the stick have a network?"; }
apt_bko -s install "${want[@]}" >"$W/apt-sim.txt" 2>&1 || { tail -n 10 "$W/apt-sim.txt"; die "apt can't install ${want[*]} from the snapshot"; }
grep -E '^(Inst|Remv|Conf) ' "$W/apt-sim.txt" | sed 's/^/    /'
! grep -qE '^Remv ' "$W/apt-sim.txt" || die "installing ${want[*]} would remove packages"
ups=$(grep -E '^Inst [^ ]+ \[' "$W/apt-sim.txt" | awk '{ print $2 }' | grep -vx openssh-client | paste -sd ' ' -) || true
[[ -z $ups ]] || die "installing ${want[*]} would upgrade the image's $ups"
apt_bko -y --download-only install "${want[@]}" >>"$W/apt-bko.log" 2>&1 || { tail -n 10 "$W/apt-bko.log"; die "downloading ${want[*]} failed"; }
debs=()
while read -r pkg ver; do
    f=$(find "$T$A/cache/archives" -maxdepth 1 -name "${pkg}_*.deb" | head -n 1)
    [[ -n $f ]] || die "apt downloaded no .deb for $pkg $ver"
    got=$(deb_package_version "${f#"$T"}")
    [[ $got == "$pkg $ver" ]] || die "${f##*/} is \"$got\", not $pkg $ver"
    meta=$(in_root apt-cache "${APT_OPTS[@]}" show "$pkg=$ver" | apt_show_size_sha)
    read -r size sha <<<"$meta"
    [[ -n $size && -n $sha ]] || die "the snapshot's lists give no Size and SHA256 for $pkg $ver"
    deb_ok "$f" "$size" "$sha" || die "${f##*/} isn't the snapshot's ($size bytes, sha256 $sha)"
    echo "    ${f##*/}: $size bytes, sha256 $sha (the signed lists')"
    debs+=("${f#"$T"}")
done < <(apt_sim_installs "$W/apt-sim.txt")
((${#debs[@]})) || die "apt would install nothing"
no_daemons
in_root dpkg -i "${debs[@]}" >"$W/dpkg-i.log" 2>&1 || { tail -n 15 "$W/dpkg-i.log"; die "dpkg -i of the snapshot's .debs failed"; }
daemons_back
umount "$T/etc/resolv.conf"
rm -rf "${T:?}$A"
cmp -s /etc/resolv.conf "$T/etc/resolv.conf" || die "/etc/resolv.conf isn't networkcfg's copy any more"
for p in openssh-server openssh-sftp-server openssh-client; do
    echo "    $p $(status_version "$T/var/lib/dpkg/status" "$p")"
done
[[ -n $(status_version "$T/var/lib/dpkg/status" openssh-server) ]] || die "openssh-server isn't installed"
in_root getent passwd sshd >/dev/null || echo "    (no sshd user: sshd -t below tells whether the privilege separation needs one)"
check_writes
grep -qE '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' "$T/etc/ssh/sshd_config" ||
    die "the system's /etc/ssh/sshd_config doesn't include sshd_config.d/*.conf"
install -d -m 700 "$T/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"
install -d -m 755 "$T/etc/ssh/sshd_config.d"
printf '# BackShot1: root by key only (nitrux-bootstrap.sh)\nPermitRootLogin prohibit-password\n' \
    >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"
rm -f "$T"/etc/ssh/ssh_host_*
install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key"
install -m 644 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub"
in_root sh -c 'command -v ssh-keygen' >/dev/null || die "the system has no ssh-keygen after openssh-server's install"
in_root ssh-keygen -A >/dev/null
in_root mkdir -p -m 755 /run/sshd
in_root /usr/sbin/sshd -t || die "sshd -t refuses the configuration"
# OpenRC: the image's own scripts' interpreter; BackShot1's "ssh" service
# (bs1-adopt starts "ssh" first), avahi-daemon's if the image has none.
in_root test -x /sbin/openrc-run || die "the image has no /sbin/openrc-run"
[[ -d $T/etc/runlevels/default ]] || die "the image has no /etc/runlevels/default"
openrc_ssh_text '#!/sbin/openrc-run' >"$T/etc/init.d/ssh"
chmod 755 "$T/etc/init.d/ssh"
# (openssh-server's postinst may have added its own script already.)
in_root rc-update add ssh default >/dev/null 2>&1 || true
[[ -L $T/etc/runlevels/default/ssh ]] || die "rc-update didn't put ssh in the default runlevel"
avahi_svc=no
if [[ -f $T/etc/init.d/avahi-daemon ]] && head -n 1 "$T/etc/init.d/avahi-daemon" | grep -q openrc-run; then
    avahi_svc=image
else
    openrc_avahi_text '#!/sbin/openrc-run' >"$T/etc/init.d/avahi-daemon"
    chmod 755 "$T/etc/init.d/avahi-daemon"
    avahi_svc=bootstrap
fi
in_root rc-update add avahi-daemon default >/dev/null 2>&1 || true
[[ -L $T/etc/runlevels/default/avahi-daemon || -L $T/etc/runlevels/boot/avahi-daemon ]] || die "avahi-daemon isn't in a runlevel"
echo "    OpenRC: ssh (bootstrap's), avahi-daemon ($avahi_svc's) in the default runlevel"
# avahi-daemon binds *:5353: Nitrux's dnscrypt-proxy moves off that port.
dnscrypt_move_port "$T" || die "dnscrypt-proxy's port 5353 can't be moved (avahi-daemon can't bind beside it)"
# firewalld's zone public: port 22/tcp unless it lets ssh in already.
if [[ -d $T/usr/lib/firewalld || -d $T/etc/firewalld ]]; then
    zone=$T/etc/firewalld/zones/public.xml
    [[ -f $zone ]] || zone=$T/usr/lib/firewalld/zones/public.xml
    [[ -f $zone ]] || die "the image has firewalld but no zone public"
    dz=$(sed -n 's/^DefaultZone=//p' "$T/etc/firewalld/firewalld.conf" 2>/dev/null | tail -n 1)
    echo "    firewalld: DefaultZone=${dz:-(unset)}; zone public from ${zone#"$T"}"
    if zone_allows_ssh "$zone"; then
        echo "    firewalld: zone public lets ssh in already"
    else
        mkdir -p "$T/etc/firewalld/zones"
        zone_add_port22 "$zone" >"$W/public.xml" || die "${zone#"$T"} has no </zone>"
        install -m 644 -o 0 -g 0 "$W/public.xml" "$T/etc/firewalld/zones/public.xml"
        zone_allows_ssh "$T/etc/firewalld/zones/public.xml" || die "port 22 isn't in /etc/firewalld/zones/public.xml"
        echo "    firewalld: port 22/tcp added to zone public (/etc/firewalld/zones/public.xml)"
    fi
else
    echo "    firewalld: not in the image"
fi
check_writes

# --- shellprocess nx-SP#03rdpkg, nx-SP#04greetd -------------------------------------------
step "nx-SP#03rdpkg: undebianize; nx-SP#04greetd"
prober_off
shellprocess_run 'nx-SP#03rdpkg'
prober_back
[[ ! -e $T/var/lib/dpkg ]] || echo "    (undebianize left /var/lib/dpkg)"
shellprocess_run 'nx-SP#04greetd'
sed 's/^/    greetd: /' "$T/etc/greetd/config.toml"
check_writes

# --- checks ---------------------------------------------------------------------------------
step "checking the install"
cfg=$T/boot/grub/grub.cfg
kre=$(sed 's/[.+]/\\&/g' <<<"$KVER")
grep -qE "^[[:space:]]*initrd[[:space:]](.*[[:space:]])?/boot/initrd\.img-${kre}\$" "$cfg" || die "/boot/grub/grub.cfg doesn't load $INITRD"
# Every linux line, judged (grub_linux_check); the rescue entry's logged.
echo "    grub.cfg's linux lines:"
grub_linux_check "$cfg" "$KVER" "${LUKS_OF[NX_ROOT]}" "${MAP_OF[NX_ROOT]}" "$SWAP_MAP" ||
    die "grub.cfg's linux lines aren't as expected (each judged above)"
echo "    rescue entry (42_nx_rescue): $(grep -m 1 -E '^[[:space:]]*linux[[:space:]].*[[:space:]]nx_rescue=1([[:space:]]|$)' "$cfg" | sed 's/^[[:space:]]*//')"
nodash=${LUKS_OF[NX_ROOT]//-/}
grep -qE "^[[:space:]]*cryptomount -u (${nodash}|${LUKS_OF[NX_ROOT]})" "$cfg" || die "/boot/grub/grub.cfg has no cryptomount for NX_ROOT"
! grep -q '^[[:space:]]*menuentry .*(on /dev/' "$cfg" || die "/boot/grub/grub.cfg lists another disk's system (os-prober ran)"
early=$(grep -rlaE "cryptomount -u (${nodash}|${LUKS_OF[NX_ROOT]})" "$efi_dir" 2>/dev/null | sed "s|^$efi/||" | paste -sd ' ' -) || true
[[ -n $early ]] || die "nothing on the ESP runs cryptomount for NX_ROOT: GRUB couldn't read /boot"
signed=no
[[ -f $id_dir/shimx64.efi ]] && signed=yes
echo "    GRUB: EFI/$EFI_ID has shim: $signed; cryptomount -u for NX_ROOT in: $early"
initrd_list=$(in_root lsinitramfs "$INITRD")
grep -qE '^(\./)?cryptroot/crypttab$' <<<"$initrd_list" || die "the initramfs has no cryptroot/crypttab: it couldn't open /"
grep -qE '^(\./)?crypto_keyfile\.bin$' <<<"$initrd_list" || die "the initramfs has no crypto_keyfile.bin (encrypt_hook): / would be a second prompt"
grep -qE '^(\./)?etc/crypttab$' <<<"$initrd_list" || die "the initramfs has no etc/crypttab (encrypt_hook)"
grep -qE '^(\./)?(usr/)?s?bin/cryptsetup$' <<<"$initrd_list" || die "the initramfs has no cryptsetup"
grep -qE 'overlayroot' <<<"$initrd_list" || die "the initramfs has no overlayroot"
[[ $(stat -c %a "$T$INITRD") == 600 ]] || die "$INITRD isn't mode 600 (calamares-safe-initramfs.conf's UMASK)"
echo "    $INITRD: cryptroot/crypttab, crypto_keyfile.bin, cryptsetup, overlayroot; $(du -h "$T$INITRD" | cut -f1)"
cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$T/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key any more"
[[ $(stat -c %a "$T/crypto_keyfile.bin") == 600 ]] || die "/crypto_keyfile.bin isn't mode 600"
[[ ! -e $T/usr/sbin/policy-rc.d && ! -e $NO_PROBER ]] || die "the build's policy-rc.d or os-prober drop-in is still there"
[[ ! -e $T/usr/bin/linker && ! -e $T/usr/bin/undebianize ]] || die "linker or undebianize is still in /usr/bin"
grep -qx GRUB_ENABLE_CRYPTODISK=y "$GRUB_DEFAULTS" || die "/etc/default/grub lost GRUB_ENABLE_CRYPTODISK=y"
! in_root getent passwd "$LIVE_USER" >/dev/null || echo "    (the live user $LIVE_USER is still in /etc/passwd)"
# The passphrase in no file of the new system's /etc, /root or /boot (read
# by grep from the key file: never a command line).
leaks=$(grep -rlaF -f "$KEY" "$T/etc" "$T/root" "$T/boot" 2>/dev/null || true)
[[ -z $leaks ]] || die "the passphrase is in $(paste -sd ' ' - <<<"$leaks")"

step "facts"
lsblk -o NAME,SIZE,FSTYPE,FSVER,LABEL,PARTLABEL,PARTTYPE "$DISK"
findmnt -rno TARGET,SOURCE,FSTYPE,OPTIONS -R "$T" | grep -vE " (proc|sysfs|tmpfs|efivarfs|devtmpfs|devpts) " | sed "s|^$T|/|; s|^//|/|"
grep -E '^GRUB_' "$GRUB_DEFAULTS"
grep -m 3 -E '^\s*(cryptomount|linux|initrd)\s' "$cfg"
ls -l "$T/etc/init.d/ssh" "$T/etc/runlevels/default/" | sed 's/^/    /'
in_root id "$USERNAME"
ls -l "$T/crypto_keyfile.bin" "$T/etc/crypttab" "$T$INITRD"
ssh-keygen -lf "$T/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$T/etc/ssh/ssh_host_ed25519_key.pub"
df -h "$T" "$T/home" "$T/var/lib" "$T/boot/efi"

step "unmounting (umount)"
sync
trap - EXIT
teardown
close_maps
rmdir "$W"
sync
echo BKO-NITRUX-INSTALL-OK
