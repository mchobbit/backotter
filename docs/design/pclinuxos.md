# PCLinuxOS support

**Status: Approved by the user 2026-11-27, every recommendation (decisions 1-10); the user said proceed 2026-11-27 (PC1-PC7, Medium effort; PC8 later per Decision 9).**

PC1 done 2026-12-02: both guests on two hosts and in vm-store, recipe rerun
("What PC1 found").
PC3 done 2026-12-02: both guests updated twice, the second time shipped from
a cache host ("What PC3 built"); they have no fingerprint yet.
PC4 done 2026-12-02 ("What PC4 built"); what waited for a PASS HoltTest1 run
(HoltTest2's source entries, the corpus) came with PC6.
PC5 done 2026-12-02: both SticTest1 checks PASS on Chopin, Cage and Copland
("What PC5 ran").
PC6 done 2026-12-02: HoltTest1 PASS for both guests, and for
`pclinuxos-bios` with `--reformat /=ext4`, on Chopin and Cage, after two
fixes; the corpus, HoltTest2 and GuestTest1's grades ("What PC6 ran").
PC7 done 2026-12-02: the docs, and PC1-PC6 checked again ("What PC2-PC6
found"). PC1-PC7 are done and pushed; holt-bin's bko-holt supports PCLinuxOS
since 2026-12-03 (04bedc01, sha256 3b5c4485..., on every farm host but
Copland, whose sshd resets connections).
PC8 is prepared, not run: the bootstrap, BackShot1's PCLinuxOS parts and
their rehearsals ("What PC8's preparation found"). The A100 waits for the
user.

This spec adds PCLinuxOS to bko-holt, to both archivers' tests and to the
QEMU lanes, the way Solus, Slackware and PikaOS were added
(docs/design/solus.md, slackware.md, pikaos.md). BackShot1 on the A100 is
the last step and is optional.

**Conventions.**

- est. marks an estimate.
- **Verified** marks a fact read from an upstream source, with its URL, or
  from a package's own files.
- *Inferred* marks a conclusion drawn from those facts that no source
  states.
- *Check* marks something only a booted ISO or a guest can settle. PC1
  settles each one before any code that depends on it is written.

**Sources, read 2026-11-27.**

- www.pclinuxos.com, its forum and its KnowledgeBase sit behind a
  Cloudflare bot challenge (HTTP 403). Nothing was read from them, and no
  attempt was made to get past the challenge.
- The facts below come from these sources instead:
  - DistroWatch (https://distrowatch.com/table.php?distribution=pclinuxos,
    and its `&pkglist=true&version=2026.11` page);
  - the NLUUG master mirror (https://ftp.nluug.nl/os/Linux/distr/pclinuxos/,
    called MIRROR below) and the freedif mirror
    (https://mirror.freedif.org/PCLinuxOS/);
  - PCLinuxOS Magazine (pclosmag.com);
  - the repo's repodata;
  - a few RPMs from `MIRROR/apt/pclinuxos/64bit/RPMS.x86_64/`, unpacked and
    read as text, never run: mylive-install 1.0.26, mkinitrd 6.0.93,
    bootloader-utils 1.16, drakxtools-backend 17.20, initscripts 9.27,
    rpm 6.1.0, mylivecd 0.9.14, pclinuxos-release 2026, dnf-sources-list 2.0
    and the kernel-6.18.65-pclos1 header.
- The raw notes and unpacked files are in this session's scratchpad
  (`pclos/x/`, `pclos/md/`). No ISO has been downloaded or booted.
- Code references are to local `main` at d4aea22.

**The briefing was out of date.** The request described PCLinuxOS as
"apt-rpm, draklive-install". In 2026 neither is true, and much of this
spec follows from that:

- **The package manager is DNF5.** apt-rpm and Synaptic are retired.
- **The installer is mylive-install**, an LMDE live-installer fork, since
  2023.07.
- **The initramfs is made by Red Hat's old nash-based mkinitrd**, not dracut.
- **The installer offers no LUKS and no LVM.**
- *Inferred:* **there is no Secure Boot support.** No shim or mokutil is
  shipped; no upstream page says so either way (see Open questions).
- **The ESP is mounted at `/boot/EFI`** (mylive-install's
  `frontend/partitioning.py:26`, `EFI_MOUNT_POINT = '/boot/EFI'`).

## Summary

**What PCLinuxOS gets.** PCLinuxOS (rolling; the ISOs are numbered 2026.11)
becomes a supported system for bko-holt and both archivers, with:

- two QEMU guests, `pclinuxos` (UEFI) and `pclinuxos-bios` (BIOS);
- a SticTest1 entry for each;
- a place in HoltTest1 **1Obscure**;
- golden plans and the Test2 registrations.

BackShot1 on the A100 (PC8) is an optional later step. It needs the A100
reinstalled from the rescue stick by a new `pclinuxos-bootstrap.sh`.

**What it brings that no supported system has:**

- **A third initramfs generator lineage.** Red Hat's mkinitrd 6.0.93,
  with `nash` as the image's init, writes `/boot/initrd-K.img` and is driven
  by `installkernel` and `bootloader-config`. bko-holt finds no generator
  today. Its `_` fallback (`load/commands.rs:7332`) would then run
  `update-initramfs`, which doesn't exist on PCLinuxOS, so the boot stage
  would fail.
- **GRUB 2 in `/boot/grub2` with no shim.** Today the UEFI arm for
  `/boot/grub2` (`commands.rs:6387`) assumes shim, as on Fedora, Rocky and
  openSUSE. It keeps the restored `grubx64.efi` and remakes only grub.cfg.
  That leaves an image with an old embedded prefix: the BackShot2 fail-002
  class of bug (the generic arm's comment, `commands.rs:6448-6457`; Guix's
  store-prefix patcher, `grubprefix.rs`, is the same class). Qubes 4.3 also
  boots GRUB 2 from `/boot/grub2` without shim, but it has its own arm
  ahead of this one (`commands.rs:6382-6385`).
- **An RPM system on sysvinit with chkconfig.** No supported system
  combines these. holt itself is init-agnostic. bs1-adopt,
  `compare/boot-state.sh` and ht1.sh's boot-state check know Debian's
  sysv-rc and Slackware's BSD-style rc, not Mandriva's `rc.d` with
  chkconfig.

**What already works:**

- `rpm -qa` for the package list (holt and bs1-common);
- `grub2-install`/`grub2-mkconfig` naming by `/boot/grub2`;
- BIOS `grub2-install --target=i386-pc`;
- NVRAM entries from `efi_entries()`;
- the readback's `initrd-*` listing;
- the `boot/initrd-*` and `boot/grub2/*` lines in bs1-manifest.

**Cost:** about 3.7 d (est.) without BackShot1. BackShot1 (PC8) adds
about 0.75 d and an hour of the user's time (≈ 4.45 d in all).

## Why

- **A generator whose images aren't dracut's.** nash images have no
  `lsinitrd`, no hooks and no `rd.*` options. Supporting them also covers
  any later RHEL-5/6-lineage generator, and it keeps the `_` fallback from
  running Debian's tool on a system that isn't Debian.
- **The non-shim `/boot/grub2` UEFI case.** It is a latent bug today: any
  GRUB 2 system that installs with plain `grub2-install` and no shim gets
  a restored loader that may not match its new grub.cfg. PCLinuxOS is the
  first supported system that reaches the `/boot/grub2` shim arm without
  shim (Qubes, the other non-shim `/boot/grub2` system, is caught by its
  own arm first).
- **A Mandriva-lineage system.** It carries rc.sysinit's boot-time
  rewrites (`/etc/mtab`, `/etc/issue`, speedboot). The
  BackShot1 manifest and the boot-state checks have to learn them.
- **Popularity.** It is DistroWatch rank 27 over six months (33 over 12
  months, 40 over 4 weeks), and still has an active user base with its own
  magazine.

## What PCLinuxOS is (as far as bko cares)

| | PCLinuxOS (2026.11 ISOs, rolling repo) | Nearest supported system |
|---|---|---|
| Release | **Verified.** Rolling repos, x86_64 only, with an ISO refresh every 1-4 months (*inferred* from the dates). Current ISOs, all named 2026.11 (MIRROR `iso/`): `pclinuxos64-kde-2026.11.iso` (4.0 GiB) and `-kde-darkstar-` (3.1 GiB), both dated 2026-11-21; `-MATE-` (3.7 GiB) and `-XFCE-` (3.5 GiB), both dated 2026-11-01. Checksums are **MD5 only**, one file per ISO named without `.iso` (`iso/pclinuxos64-kde-2026.11.md5sum`; `...iso.md5sum` is a 404; KDE's value is in Decision 6), with no SHA256 file and no GPG signature | Arch (rolling), Slackware -current |
| os-release | **Verified** (pclinuxos-release-2026): `ID=pclinuxos`, `ID_LIKE="mandriva"`, `VERSION_ID=2026`. Also `/etc/pclinuxos-release` ("PCLinuxOS release 2026 (PCLinuxOS) for x86_64"), plus Mandriva-compatible `mandriva-release`, `mandrake-release`, `redhat-release` and `/etc/sysconfig/system`. *Inferred:* VERSION_ID is the release package's year, so it changes to 2027 through an ordinary update | Arch (no version that means a stack) |
| Packages | **Verified.** rpm 6.1.0 with the **ndb** backend in **`/var/lib/rpm`** (`Packages.db`), not `/usr/lib/sysimage`. **DNF5**, with the "DNF Package Manager" GUI, has been the default since the 2025.08 ISOs (https://pclosmag.com/html/Issues/202510/page01.html, which gives no version; 5.4.8 is the repodata's). apt-rpm and Synaptic are retired (https://pclosmag.com/html/Issues/202605/page05.html, https://pclosmag.com/html/Issues/202606/page01.html); the apt pkglists stopped on 2026-08-06, and the 2026.11 ISO has neither. Repos are in **`/etc/repo.d/default.repo`** (not yum.repos.d): `type=rpm-md`, **`gpgcheck=0`**, sections `x86_64`, `kde6`, `mate`, `xfce4` on. Updates are `dnf check-update; dnf distro-sync`. Release tags look like `-1pclos2026`. Library packages use Mandriva's `lib64` names (`lib64nss-mdns2`) | Fedora (rpm + dnf), with other names and no signatures |
| Init | **Verified.** sysvinit 3.18, initscripts 9.27 Mandriva-style (`/etc/rc.d/rc.sysinit`, `/etc/rc.d/init.d/*`, `mandrake_everytime`, `mandrake_firstime`), chkconfig 1.3.37 (`chkconfig X on`, `service X start`). udev 262 without systemd, ConsoleKit 1.2.7, **no elogind** | Devuan and MX (sysvinit), but with chkconfig instead of `update-rc.d` |
| Kernel | **Verified.** The version is in the package *name*: `kernel-6.18.65-pclos1` installs `/boot/vmlinuz-6.18.65-pclos1`, `System.map-`, `config-`. `kernel-latest` is a virtual package, and the 6.12.y series is the alternative. The ISO has 6.18.64 (PC1; 6.18.60 was a misreading), the repo 6.18.65. The kernel's `%post` runs `depmod` and then `/sbin/installkernel V` | none (dnf's installonly is never involved) |
| Initramfs | **Verified** (mkinitrd-6.0.93 source). Red Hat **mkinitrd 6.0.93**, nash-based (the image's init is `#!/bin/nash`; nash is on the ISO). It has no dracut code. Its config is `/etc/sysconfig/mkinitrd`. The chain on a kernel install is `installkernel` → `bootloader-config --kernel-version V --initrd-options "$INITRDOPTS"` → drakx's `bootloader::mkinitrd` (`bootloader.pm:129`) → `mkinitrd -f /boot/initrd-V.img V [opts]`, options last, then `add_boot_splash` (a no-op unless the entry sets `vga`, as the installed entries do: `vga=788`, PC1). `INITRDOPTS` (`/etc/sysconfig/installkernel`) is `--with nvme_rdma --with nvme_fcloop --with nvme_loop --with nvmet_fc --with nvmet_rdma --with nvmet --with nvmem_core`: NVMe-over-fabrics and target modules, and nvmem_core, which isn't NVMe. **The PCIe `nvme` and `nvme_core` drivers are not in it**, and need not be: PC1 found them built into the kernel (`CONFIG_BLK_DEV_NVME=y`, `CONFIG_NVME_CORE=y`), as are ext4, btrfs and AHCI; `virtio_blk`, `xfs` and `f2fs` are modules, which an image holds only if mkinitrd's probe of `/sys` finds the root on them. A whole rebuild is `bootloader-config --action rebuild-initrds`, which the installer uses: `bootloader::rebuild_initrds` (`bootloader.pm:918`) loops over the grub entries, renames each image to `initrd-V.img.old` (`rebuild_initrd`, :176) and calls `bootloader::mkinitrd` with *the entry's own* `initrd_options`, not INITRDOPTS. It writes no loader configuration. So the installer's images are built without INITRDOPTS, a later kernel's with them, and an installed system keeps `initrd-V.img.old` files. The image is a newc cpio, gzip -9 (mkinitrd:1903-1906, `compress=1` at :81). dracut 112 is in the repo but **not on the ISO** | none. Slackware's `mkinitrd` is another program with the same name |
| LUKS in the initrd | **Verified** (mkinitrd ~549-590, ~1763-1800). It finds dm-crypt slaves of the root and checks them with `cryptsetup isLuks`. It emits `cryptsetup luksOpen` with `plymouth ask-for-password`, taking names from `/etc/crypttab`. It handles crypt on partitions, RAID and LVM. **Key files are ignored for the root**: it always asks. Non-root crypttab entries are opened by rc.sysinit's `init_crypto`, which does honour key files. cryptsetup 2.6.1 is on the ISO; lvm2 is in the repo only | Alpine mkinitfs (asks; family A) |
| Boot loader | **Verified.** grub2 and grub2-efi 2.14 (both on the ISO), os-prober, efibootmgr 0.12. Files are in `/boot/grub2/` (`grub.cfg`, `custom.cfg`), `/etc/default/grub`, `/etc/grub.d/` (`00_header` ... `41_custom`). **No shim, no mokutil**, and the live `bootx64.efi` is unsigned (`grub2-mkimage`). The ESP is mounted at **`/boot/EFI`**: mylive-install's `frontend/partitioning.py:26` (`EFI_MOUNT_POINT`), the fstab line it writes (`installer.py:570`, `/boot/EFI  vfat defaults 0 1`) and `configs/distribution/pclinuxos.yaml`'s `additional_efi_mountpoints`. drakx agrees: the EFI image is at **`/boot/EFI/EFI/pclinuxos/grubx64.efi`** (drakxtools-backend `bootloader.pm:263`), so the bootloader-id is `pclinuxos`. The magazine's installer article (https://pclosmag.com/html/Issues/202309/page06.html) says "/boot/efi" in its prose; the code is taken over it. `/boot/EFI` is a directory on the ext4 root, so its case matters; only the names inside the ESP are case-insensitive. *Inferred:* this grub2 is patched to look for `/boot/EFI` (the installer passes no `--efi-directory`, and upstream grub-install probes `BOOTDIR/efi`, then `BOOTDIR`), and Secure Boot has to be off. *Check:* both, and whether an `EFI/BOOT/BOOTX64.EFI` fallback is written | Fedora's grub2 layout, without its shim |
| Install | **Verified** (mylive-install 1.0.26; https://pclosmag.com/html/Issues/202309/page06.html). A GTK fork of the LMDE live-installer, run from the live session. There is **no unattended mode** (`main.py`: `--test --expert --version --welcome --fullscreen`; `tui_interface.py` exists but nothing calls it). **No LUKS, no LVM**: `config.yaml` has them commented out, and `initramfs_systems/initrd.yaml` says "luks not supported yet". Automated layout: ESP vfat 300 MB at `/boot/EFI`, an optional ext4 `/boot` of 1 GB, swap of 1024 MB, ext4 `/`, and an ext4 `/home` only on disks of 100 GB or more. Manual mode offers every `mkfs.*` on the live system: ext4, xfs, btrfs, f2fs, jfs, reiserfs. The user's password becomes root's too | Mint and MX (live copy then chroot steps) |
| What the installer does | **Verified** (`installer.py`; the distribution's commands are `configs/distribution/pclinuxos.yaml`'s `grub_prepare`, `grub_installation_efi`, `grub_installation_legacy` and `rebuild_initrds`), in order: (1) `rsync --archive --no-D --acls --hard-links --xattrs /union/* /target/` (`installer.py:123-146`), excluding `dev/* proc/* sys/* tmp/* run/* var/run/user/* mnt/* media/* lost+found source target` plus config's `exclude_dirs` (default `data/user/*`; var/run is on disk here, its comment says), with `unsquashfs /dev/loop0` as the fallback; (2) bind-mount dev, proc, sys, run, efivars; (3) fstab by `UUID=`; (4) `/etc/hostname`, `/etc/hosts`; (5) `locale.gen`; (6) `/etc/sysconfig/clock`; (7) `00-keyboard.conf`; (8) `scripts/cleanup.sh` (`grub_prepare`), which removes `/var/lib/speedboot/status` and writes `HOSTNAME=` in `/etc/sysconfig/network`; (9) `chroot /target grub2-install`, with no arguments on EFI and the disk on BIOS; (10) `/boot/grub2/install.sh`; (11) `resume=` in `/etc/default/grub`; (12) `grub2-mkconfig -o /boot/grub2/grub.cfg`, then `do_configure_grub` runs it again until `do_check_grub` passes, up to 5 retries (`installer.py:889-901`); (13) `bootloader-config --action rebuild-initrds`; (14) `chkconfig X on` for avahi-daemon, atd, cups, cups-browsed, crond, rsyslog, xinetd, vnstat, update-notifier | `make-from-live.sh`'s steps (Mint, MX and the rest) |
| Live media | **Verified** (mylivecd's `linuxrc`). `/livecd.sqfs` at the ISO root. BIOS boots through `isolinux/`, EFI through `isolinux/efiboot.img` and `/EFI/BOOT/bootx64.efi`. At run time it mounts `/initrd/cdrom` and `/initrd/loopfs`, with an overlay at `/union`. Boot options include `livecd=` and `unionfs=no` | MX's `/antiX/linuxfs` |
| sshd | **Verified.** openssh-server 9.8p1 is in the repo but **not on the ISO** (only openssh and openssh-clients are), with `/etc/rc.d/init.d/sshd` and `sshd_config.d/50-pclinuxos.conf` | Slackware (needs adding) |
| Network, mDNS | **Verified.** NetworkManager 1.58 (an init script), the legacy `network` service, dhcpcd. initscripts' `network-scripts` honour `HWADDR=` in `ifcfg-*` files. avahi 0.8 and `lib64nss-mdns2` are on the ISO, and the installer turns avahi-daemon on. ufw 0.36 is on the ISO. *Check:* whether `nsswitch.conf` has `mdns4_minimal`, whether ufw is on, and whether the image writes MAC-keyed names (`70-persistent-net.rules`, `ifcfg-*` with `HWADDR=`) | MX (NetworkManager, ufw) |
| Boot-time rewrites | **Verified** (rc.sysinit, mandrake_everytime). rc.sysinit truncates and refills `/etc/mtab` with `mount -f` on every boot, but in 2026.11 it is a symlink to `/proc/self/mounts` (PC1, in the image and on a booted guest), so that does nothing. `/etc/issue` and `issue.net` are rewritten when `REWRITEISSUE=rewrite`. `/var/lib/random-seed`, `utmp`, `wtmp` and `btmp`, `/var/lock` and `/var/run` are rewritten too. `/var/lib/speedboot/status` tracks the booted uname. `/etc/rc.d/init.d/rpmdb-rc` (off by default) would rebuild the rpmdb and rewrite `/usr/lib/rpm/macros`, which rpm's own `%post` edits with `sed -i`, so `rpm -V rpm` already shows it as changed | Slackware's `rc.M` list in bs1-manifest |
| MAC | **Verified.** No AppArmor, and a SELinux library without a policy. *Inferred:* no MAC is active | Arch |
| File systems | **Verified** (ISO list). e2fsprogs 1.47.4, xfsprogs 7.2.1, btrfs-progs 5.9 (old), f2fs-tools, jfsutils, reiserfsprogs, mdadm 3.4, dosfstools 3.0.28 | |

## What already works, and what doesn't

**bko-holt `dump`:**

- **osrel.** `SUPPORTED` (`holt/src/osrel.rs:166`) has no row, and
  `supported()` ignores `ID_LIKE`, so dump refuses with "this is PCLinuxOS
  and bko-holt dump supports only ...". New: `("pclinuxos", "*",
  "PCLinuxOS")` (Decision 4), with a test built from the real os-release.
  Refusal tests are kept for `openmandriva`, a Mageia that isn't 10
  (Mageia 10 has had its own row since d1a51241) and an unknown ID
  that has `ID_LIKE=mandriva`. The row's comment says why the version is
  `*`.
- **Packages.** `installed_packages()` (`boot/packages.rs:360`) already
  reads `/var/lib/rpm` through `rpm -qa` on the live source. *Check:* that
  rpm 6 with ndb answers the query form `rpm_packages()` uses
  (`packages.rs:108`).
  - `PACKAGES` (`packages.rs:403`) gains `nash` alone: only names no other
    guest has, so no other fingerprint changes (the file's rule, in its
    BigLinux and ARM64 comments). It already has `grub2`, `efibootmgr`,
    `mkinitrd` (Slackware's), and `bootloader-utils` and `grub2-efi`
    (Mageia's). `drakxtools-backend` is left out: the mageia10 guest has it
    (PC2 read its rpm database). `dnf` is left out: it would add a
    `boot.packages` key to every Fedora, Rocky and Qubes dump.
  - Kernels are named `kernel-VERSION-pclosN`, so they are matched by a
    pattern, not a name. `PACKAGES` matches exact names only (PC2), so the
    kernel packages are left out of `boot.packages` and are read from
    `/boot` instead, as now.
  - `loader.package`: `grub2-efi` (EFI) is in `arch.rs`'s list already
    (Mageia's). BIOS GRUB is `grub2`, a name openSUSE and Mageia have too,
    so `detect_loader` names it only where `nash` is installed. This only
    affects how the dump describes the loader.
- **The initramfs generator.** `initramfs_json_esps`
  (`boot.rs:1028-1111`) finds none, because neither mkinitcpio, booster,
  dracut nor initramfs-tools is installed. New: `mkinitrd-rh` (Decision 2
  names it). It must never be called plain `mkinitrd`: that is Slackware's
  generator (the slackware15-uefi corpus dump already lists `mkinitrd` in
  `boot.packages`), load's Slackware step matches it (`commands.rs:9587ff`),
  and `rewrite.rs:864` sends `"mkinitrd" | "geninitrd"` to
  `check_slackware_initrd`.
  - **When:** the `mkinitrd` package is installed and `/sbin/mkinitrd` is
    the shell script that writes a nash init (it starts with `#!` and has
    the line `#!/bin/nash` it writes).
    The test comes after the `is_slackware` dispatch (`boot.rs:1037-1043`),
    whose package is also named `mkinitrd`, and before dracut, because a
    user can install dracut from the repo and still boot mkinitrd's images
    (`bootloader-config` calls `mkinitrd` by name).
  - **Evidence:** `/etc/sysconfig/mkinitrd`, `INITRDOPTS` from
    `/etc/sysconfig/installkernel`, and each kernel's image, in
    `boot.initramfs.evidence` and `boot.initramfs.mkinitrd_rh` (`script`,
    `initrdopts`, `images`: each kernel and `made_by`, `nash`, `dracut`,
    `other` or null, from the first line of the image's init).
  - **If dracut is also installed:** the evidence says which tool made the
    images (a nash init or a dracut one), and holt goes by the running
    kernel's image, else the newest that could be read. With images of both
    kinds, load remakes that tool's and leaves the others, with a note;
    dracut's are remade under their own name (`dracut ... /boot/initrd-K.img
    K`), which PCLinuxOS's `10_linux` takes before `initramfs-K.img`.
- **Kernel images.** `kernels_json` knows `initrd-V.img` since Mageia's
  row, so `initrd_bytes` isn't null. The `.old` list has no `initrd-`
  prefix, so the `initrd-V.img.old` files that rebuild-initrds leaves
  would go unrecorded; it gains `initrd-`, and they are in
  `boot.kernels.old_copies`. The `/boot/vmlinuz` and
  `/boot/initrd.img` links that installkernel makes are already
  recorded.
- **The loader.** `grub_json` sets `boot.grub.dir` = `/boot/grub2`, because
  `/boot/grub` is absent. EFI on the A100: BootCurrent gives
  `\EFI\pclinuxos\grubx64.efi`. EFI on the `pclinuxos` guest, which has no
  NVRAM entry of its own (see Guests): BootCurrent is the firmware's entry
  for the disk, through `EFI/BOOT/BOOTX64.EFI`, a copy of `grubx64.efi`.
  Either way `via_shim` is false and the ESP is `mounted_at` `/boot/EFI`
  from fstab. BIOS: GRUB's boot.img in the MBR. All of this works today
  (*check* on the guests' dumps).
- **Redaction.** Nothing is needed: the installer's default hostname is
  `localhost`, already in `GENERIC_HOSTS`, and `pclinuxos` (the guests')
  is kept as the os-release ID's word.

**bko-holt `load`:**

- **osrel at load** (`load/layout.rs:244`): the same row covers it.
- **The initramfs, a new arm for `mkinitrd-rh`** in `initramfs()`
  (`commands.rs:7280`), before the `_` fallback.
  - For each `/lib/modules/K` with a `kernel/` directory that had an image,
    load runs `chroot T sh -c '. /etc/sysconfig/installkernel;
    mkinitrd -f /boot/initrd-K.img K $INITRDOPTS'`, options last as
    `bootloader::mkinitrd` passes them. That is the image a kernel update
    makes (installkernel's chain). It is a choice, not what the installer
    does: the installer's rebuild-initrds passes each grub entry's own
    `initrd_options` and not INITRDOPTS (Decision 2). Load doesn't run
    `bootloader-config --action rebuild-initrds`: it writes no loader
    configuration, but it picks kernels from the grub entries, not from
    `/lib/modules`, goes through drakx's Perl, and leaves an `.old` copy
    of each image.
  - PC1 found `nvme` and `nvme_core` built into the kernel, so no
    `--with nvme` is needed on an NVMe root.
  - mkinitrd reads the root's type and device from the target's
    `/etc/fstab`, so it must run after fstab is rewritten. The boot
    stage's order guarantees it (`rewrite` runs before the initramfs).
  - It finds the root's storage drivers from `/sys` in the chroot. That
    is the target machine, as for dracut's host-only images. It never
    probes an NVMe disk, though: `findstoragedriverinsys` skips a sysfs path
    without `block/`, which an NVMe namespace's is.
  - Nothing outside `/boot` may change, so the command keeps two things
    mkinitrd changes (PC2's review, "What PC2 built"): the mtime of the
    `keymaps/i386/include` directory it unpacks `delete.map` in (and a
    `delete.map` of the owner's), and `/etc/blkid`, under a tmpfs meanwhile.
- **The fallback.** The `_` arm (`commands.rs:7332`) runs
  `update-initramfs` whatever the distribution. New: it runs only when
  `update-initramfs` exists on the source. The plan is made before the
  restore, so the dump says: the generator is initramfs-tools, or
  (generator null or tiny-initramfs) `boot.initramfs.update_initramfs` is
  true, a key written only then. Otherwise the plan has a problem ("no
  initramfs generator bko-holt load knows ..."), not a boot stage that
  fails half-way. That change is for every
  system, and the existing corpus plans show whether it changes any of
  them (they mustn't change).
- **Readback.** `rewrite --check` lists `initrd-*` images
  (`initramfs_images`, `load/rewrite.rs:931-934`) and reads their modules
  with the generator's lister: `lsinitrd`, `lsinitcpio` or `lsinitramfs`
  (`rewrite.rs:874-877`), or `gzip -dc | cpio -it` for Slackware's
  (`check_slackware_initrd`, `rewrite.rs:1014ff`). New for `mkinitrd-rh`:
  the same `gzip -dc | cpio -it` with the restored system's tools, since
  mkinitrd 6 writes a gzip newc cpio (**Verified**, mkinitrd:1903-1906).
  Its modules are flat (`lib/modules/K/xfs.ko.gz`), not under
  `kernel/fs/`, so it has its own check: the image's init mounts / as the
  new type (`mkrootdev -t`), and the root's filesystem module and the
  drivers of the disk / is on (from the rescue's `/sys`: the disk's own
  and its controller's) are in it or built in. A driver that kernel
  doesn't have by that name is only logged. `initramfs_images` matches any
  `initrd-*`, so it skips `*.old` too (Gentoo's as well). As for every
  generator, `rewrite --check` runs only with `--reformat`; a plain
  restore's images are first tried at boot.
- **The `/boot/grub2` UEFI arm** (`commands.rs:6387`) gets a guard keyed
  on `os.id == "pclinuxos"` (an `is_pclinuxos()`, like `is_qubes()`), so
  PCLinuxOS alone falls through to the generic arm. Shim systems (Fedora,
  Rocky, openSUSE) keep today's behaviour: keep the ESP's images and remake
  only grub.cfg. The guard is not `boot.loader.via_shim`: that says how the
  source *booted* (a boot file named SHIM, MOK variables, or a fallback
  copy of shim; `boot.rs:1209-1313`, :1410), not that shim is installed. A
  Fedora machine whose firmware entry points at `grubx64.efi` directly,
  with Secure Boot off and no MOK variables, has `via_shim=false`, and a
  `via_shim` guard would send it to `grub2-install --target=x86_64-efi`,
  which the arm's comment says Fedora refuses. Every existing corpus plan
  must stay unchanged, and a scenario covers that Fedora case.
- **The generic UEFI GRUB arm** takes its name from `grub_tool("install")`
  (since Mageia's row), so a `/boot/grub2` system gets `grub2-install
  --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=pclinuxos
  --no-nvram`. `--efi-directory` comes from `mounted_at`, and the id from
  `bootloader_id()` (`commands.rs:7958`). `efi_entries()` then makes the
  NVRAM entry, as it does everywhere. `--removable` copies the image
  itself, as for non-Debian GRUB (`commands.rs:7669`).
- **BIOS.** `grub_bios_install` (`commands.rs:7203`) already runs
  `grub2-install --target=i386-pc DISK` for `/boot/grub2`. New (PC2):
  `/boot/grub2/install.sh` is made to name the disk GRUB went on, by its
  `/dev/disk/by-id` link, with Mageia's own rewrite (mageia.md, decision
  11). It is `grub2-install /dev/vda` on pclinuxos-bios, and `grub2`'s and
  `grub2-efi`'s %posttrans run it after an update when detectloader finds
  GRUB2, as Mageia's does. On UEFI it is plain `grub2-install`, untouched.
- **grub.cfg.** `update_grub()` (`commands.rs:6979`) already runs
  `grub2-mkconfig -o /boot/grub2/grub.cfg` with os-prober off, for any ID
  not in `DEBIAN_GRUB_IDS`. PCLinuxOS stays out of that list (it has an
  `update-grub` too, but `grub2-mkconfig` is what the installer runs).
  os-prober is turned off by binding `true` over it, and PCLinuxOS's is
  `/bin/true` only (`/bin` is a directory of its own): for PCLinuxOS load
  takes `/usr/bin/true`, else `/bin/true`.
- **Init.** Nothing is needed. holt restores sysvinit systems (Devuan, MX,
  Slackware) with no init code.
- **LUKS, LVM and md roots** (not from the installer, Decision 3). If a
  source has a LUKS root, mkinitrd in the chroot maps the open dm-crypt
  device back to a crypttab name. *Check* that the name the rescue opens
  it under is the crypttab name, or that mkinitrd's `UUID=${name#luks-}`
  fallback lands on the right UUID. mkinitrd also assembles LVM and md
  roots (lvm2 is in the repo, mdadm 3.4 on the ISO), and no guest proves
  either. Until a scenario and a guest prove them, a root on LUKS, LVM or
  md under `mkinitrd-rh` is a plan problem, refused by name, not restored
  half-right: "PCLinuxOS's root is on LUKS (or LVM, md RAID, or a stack
  named top first, "LVM on LUKS"); bko-holt
  has no tested way to rebuild a mkinitrd (nash) image that opens it, so
  it won't restore this machine". Each gets a scenario. Other mount points
  on LVM or md (not the root) are brought up by rc.sysinit, not the
  initrd, and are not refused.
- **The rescue image:** no change ([[one-kernel-rescue]]). mkinitrd, nash,
  grub2-install and efibootmgr run from the restored system in the chroot.

**Test tooling:**

- `testvm/update/pkgset.sh:177-189` takes the rpm branch when dnf is
  present and prints `base pm rpm` (:184-187), so it works as it is (the
  apt-rpm worry in the briefing no longer applies). `fingerprint.py`'s
  `LINUX_KINDS` (`update/fingerprint.py:99`) is keyed by that kind and
  already has `"rpm"` (PC3's `--try`: `base pm rpm`, 2,458 lines). It needed
  one change all the same: its `PACKAGES` mirrors holt's, which PC2 gave
  `nash`.
- `update/in-guest.sh`'s `Linux.dnf` section (`in-guest.sh:1321-1340`)
  runs Fedora's steps: `dnf -y upgrade --refresh`, plus Fedora-specific
  `mcelog` and `tpm2-tools` lines. New: a `# t2-section: Linux.pclos`
  section, matched by `ID=pclinuxos` before the dnf one:
  - `dnf -y distro-sync --refresh` (`--refresh` is what PCLinuxOS's
    `check-update` before it would do);
  - `kernel-latest`'s newest kernel installed by name (the metapackage
    isn't on the ISO), unless a newer one is installed. `kernel-devel-K`
    comes with it, and its scriptlet builds the dkms modules;
  - kernels beyond the newest two removed. They are separate package
    names (`kernel-V-pclosN`), so dnf's installonly limit never removes
    them. The section sorts them by version (`sort -V` on V), keeps the
    newest two and never removes the running one (`uname -r`);
    `kernel-devel-K` goes with each;
  - a check that each remaining `vmlinuz-K` has an `initrd-K.img`;
  - GRUB's saved default moved to the newest kernel's entry (PC3; a `step:`
    line). `/etc/default/grub` has `GRUB_DEFAULT=saved` and
    `GRUB_SAVEDEFAULT=true`, so GRUB boots the entry booted last, and a new
    kernel isn't booted until somebody picks it in the menu once: neither
    the package nor installkernel changes grubenv.
- `compare/boot-state.sh:40-43` picks sysv-rc by `/etc/rcS.d` (PCLinuxOS
  has one, a link to rc7.d) and
  Slackware's BSD-style rc (`slackware-rc`) by `rc.M` and
  `slackware-version`; neither fits. ht1.sh's BOOTSTATE (`ht1.sh:637-667`)
  has a `slackware-rc` arm (:661-664) and nothing for Mandriva's rc.d.
  New, both places, modelled on `slackware-rc`: an `rc.d-chkconfig` arm,
  ahead of the sysv-rc test, chosen when `/etc/rc.d/rc.sysinit` and
  `/etc/pclinuxos-release` exist and `chkconfig` does too. It keeps
  BOOTSTATE's contract:
  - line 1, `rc.d-chkconfig runlevel N`;
  - then, sorted, one `down NAME` per service the runlevel's `rcN.d` has an S
    link to whose daemon `pgrep -x` doesn't find, for the 13 whose daemon
    both scripts know, and else whose `/var/lock/subsys/NAME` (rc.local's is
    `local`) is missing. PC4 found that the links, not `chkconfig --list`,
    are what rc starts: chkconfig names avahi-daemon's and cups-browsed's
    links `S-1avahi-daemon` and then lists both as off at every runlevel,
    while they run; that a lock outlives a daemon that died; and that
    network-up, wpa (unconfigured), openvpn (unconfigured) and udev-post (no
    rules to add) keep neither lock nor daemon, so they are left out.
  - The boot state is taken once no `rc` and no `prcsys` (which starts the
    services in parallel) is running; sshd answers before cups and avahi are
    up.

  A restored machine may have no line its source lacked.

## Guests

Two guests (Decision 1), both from the KDE ISO (Decision 6), and both
booted to runlevel 3 with a ttyS0 getty. The desktop stays installed.

| | `pclinuxos` | `pclinuxos-bios` |
|---|---|---|
| Firmware, table | UEFI (OVMF, no Secure Boot: `vm-run-options` `--uefi --no-secure-boot`), GPT | BIOS, MBR |
| Partitions | The installer's Automated layout: ESP vfat 300 MB at **`/boot/EFI`**, swap 1024 MB, `/` ext4 the rest (the disk is under 100 GB, so no `/home`) | What Manual mode gives a user who asks for it: `/boot` ext4 1 GiB, swap 1024 MB, `/` **XFS** the rest |
| Loader | grub2-efi in `EFI/pclinuxos/` and again at the fallback `EFI/BOOT/BOOTX64.EFI`, with **no NVRAM entry**: the install VM boots by BIOS, so the guest boots through the firmware's entry for the disk, as `gentoo` and `slackware15-uefi` do | grub2 i386-pc in the MBR |
| Initramfs | mkinitrd-rh, `initrd-K.img` (ext4, virtio_blk as the probe finds it; INITRDOPTS adds only NVMe-oF and target modules) | mkinitrd-rh, with XFS's module in the image |
| Disk, RAM | 32 GiB qcow2 (`DISK_SIZE=32G` in the case; make-bootstrap.sh's default is 16 GiB, :115), 4 GiB RAM | the same |

The first is a default install. The second adds what's left: BIOS GRUB, a
separate `/boot` and a root module that is a loadable module in the image.

**How they are built** (Decision 1):

1. **Recommended: one install script that replays `installer.py`, used
   for the guests and the A100 alike.**
   - The script is `testvm/pclinuxos/install.sh [OPTIONS] DISK LAYOUT
     ISO` (PC1; LAYOUT `auto` or `manual-xfs`, the options in its header).
     It does `installer.py`'s steps 1-14 (in the table above), in the same
     order and with the same files:
     - it mounts `livecd.sqfs` under a tmpfs overlay, as the live session's
       `/union` is, and runs every live-side tool (parted, mkfs, blkid,
       rsync) chrooted there, so they are the ISO's own. The copy is the
       installer's own rsync command and exclude list, from that union
       (PC1 changed this from `unsquashfs`: the rsync path is the one the
       installer takes);
     - before that, it writes what the live session's boot writes into
       `/union` and the installer then copies (PC1 found these by diffing,
       below): mylivecd's `setupinit()` sed lines (rc.sysinit's depmod,
       `sysconfig/network`, `init.d/netfs`), `sysconfig/finish-install`,
       `service_harddrake --force` (xorg.conf, modprobe.conf,
       `harddrake2/*`) and an `ifcfg-ethN` per wired interface (udev's
       net_create_ifcfg: DEVICE, BOOTPROTO=dhcp, ONBOOT=yes; without it the
       installed system has no network);
     - it removes the guest user, adds the installer's (`tester`) with its
       groups, password, sudoers drop-in, and copies the installer's
       `sddm.conf` and gdm `custom.conf`;
     - it writes fstab by UUID as `write_fstab` does (Automated and Manual
       forms), `/etc/hostname`, `/etc/hosts`, `locale.gen`, the time zone,
       `/etc/sysconfig/clock` and the keyboard files (`00-keyboard.conf`,
       console-setup, vconsole.conf, default/keyboard, the GNOME override,
       rewritten with installer.py's own logic in the target's python3);
     - it runs `cleanup.sh` from the ISO's own mylive-install, unchanged;
     - it runs `grub2-install`, `grub2-mkconfig` (twice) and
       `bootloader-config --action rebuild-initrds` in the chroot;
     - it runs the same `chkconfig ... on` list.
   - **The EFI step differs by where it runs.** On the A100 (from the
     stick, with efivarfs bound) it is the installer's bare
     `grub2-install`, which writes the NVRAM entry. Under make-bootstrap
     the install VM is `-machine pc` without OVMF (`make-bootstrap.sh:
     504-512`): no `/sys/firmware/efi`, so a bare `grub2-install` would
     pick i386-pc or fail. There `install.sh` runs `grub2-install
     --target=x86_64-efi --efi-directory=/boot/EFI --bootloader-id=pclinuxos
     --no-nvram`, then the same with `--removable` for the fallback, as
     `bootstrap/gentoo.sh:262-281` and `chimera.sh:112-115` do. (Running
     the install under OVMF instead, as make-bootstrap's arm64 path does at
     :496-502, and keeping `uefi-vars.fd`, would give the guest its NVRAM
     entry, but it is a new x86 path in make-bootstrap for one guest.)
     drakx finds a UEFI GRUB only when `/sys/firmware/efi` exists
     (`common.pm` `is_uefi`, `bootloader.pm` `read`), so for `--no-nvram`
     `install.sh` gives the chroot an empty one (a tmpfs over
     `/sys/firmware`) for the `rebuild-initrds` step alone.
   - **A separate `/boot` gets no new initrd from the installer** (PC1):
     drakx reads each entry's initrd as grub.cfg names it on `/boot`'s own
     file system (`/initrd-K.img`), so `rebuild_initrd`'s rename to the
     `.old` name on `/` fails across file systems and `bootloader::mkinitrd`
     then skips an image that "already exists" (`bootloader.pm:136-138`,
     176-186). The system keeps the live image's initrd, built on the ISO
     builder's machine, with no `virtio_blk` and no `xfs`: a real install
     with a separate `/boot` and an XFS (or f2fs) root, or on virtio, can't
     mount its root. Where the installed image is still the live one,
     `install.sh` runs `mkinitrd -f /boot/initrd-K.img K`, as
     `rebuild_initrd` meant to (no options), and says so. This is a
     deviation from the installer for `pclinuxos-bios`; the Automated
     layout (no `/boot`) is rebuilt by the installer's own step.
   - Then it does what every bko guest gets:
     - openssh-server from pinned RPMs (Decision 5), and `chkconfig sshd
       on`;
     - `initdefault` 3 and an `s0:2345:respawn:/sbin/agetty ttyS0 115200
       vt100` line in `/etc/inittab`;
     - `console=ttyS0,115200n8` in `GRUB_CMDLINE_LINUX`;
     - root's generated password and key, and the `tester` user;
     - `BACKOTTER-INSTALL-OK` at the end.
   - It is run by `testvm/make-bootstrap.sh pclinuxos` and `pclinuxos-bios`
     from the Arch live ISO under serial control, as Slackware's and
     Gentoo's are, through a `testvm/bootstrap/pclinuxos.sh` that calls
     `testvm/pclinuxos/install.sh`, with the PCLinuxOS ISO on a second CD.
     The build runs mkinitrd inside a VM, so its probe of `/sys` sees a
     virtio disk, as the guest has.
   - PC1 compared it with the installer itself instead of a GUI install by
     hand: mylive-install's own engine (`InstallerEngine`, its
     `start_installation` and `finish_installation`, with a `Setup` as the
     GTK pages fill it) run headless in the real live session, booted under
     OVMF from a root login on tty2. The GUI only fills that `Setup`, so
     this is the installer's code path with its live environment, and
     scriptable. The trees were diffed (every entry's type, mode, owner,
     size and link; SHA-256 of `/etc`, `/boot`, `/root`, `/home`,
     `/var/lib` and the ESP); the results are under "What PC1 found".
2. **Extend `testvm/make-from-live.sh`**, the repo's live-ISO replay
   (Mint, Zorin, Pop!_OS, elementary, neon, MX): it unsquashes the live
   image onto a loop disk on the host and runs the installer's chroot
   steps there. It is the nearest model, but not recommended here:
   - mkinitrd 6 probes `/sys` in the chroot, which on the build host is a
     loop device, not the guest's virtio disk, so the images would be built
     for the wrong storage;
   - its DISTRO cases are casper and antiX live systems with apt, and its
     extra packages come from the online archive;
   - it can't run from the rescue stick, so the A100 would need `install.sh`
     anyway.
3. **Drive mylive-install's own engine in the live session.** The live
   session is booted with `console=ttyS0`. Then, from a serial login,
   `installer.py`'s engine runs headless with a `Setup` object built by a
   fetched Python script, as `make-pikaos.sh` runs pikainstall. This is
   the real installer. But it depends on a serial login existing in the
   live session (*check*), and on an internal API that changes with each
   mylive-install release. It also can't run from the rescue stick, so the
   A100 would need path 1 anyway. est. +0.5 d on the 3.7 d total.
4. **QEMU monitor `sendkey` through the GTK installer** (Guix's
   `console-type.py` pattern). This is the most fragile option and isn't
   recommended.

Each guest gets:

- `rebuild-one.sh` lines (recipe and ISO list, `rebuild-one.sh:188-191`,
  `259`);
- the ISO, its `.md5sum` and the openssh RPMs in
  `/bkoscratch/rebuild-inputs/pclinuxos/` on each host that builds, with
  SHA-256s pinned in the script;
- `holttest1d/ram-sizes.tsv` rows;
- a vm-store publish;
- a GuestTest1 grade.

Builds run in `/mnt/bko-ram` under `cmp-run.sh` reservations, picked by
`testvm/pick-host` ([[split-chopin-cinqcent]], [[work-in-ram]]).

**vm-update:** in-guest.sh's new `Linux.pclos` section (see "Test
tooling" above) and the `vm-update` header; fingerprint.py needs nothing.
Updates run in a `--keep` overlay and ship that overlay
([[update-guests-not-copy]]), if Decision 10 says to take them.
GuestTest2 gets:

- a `K-pclos` rule in `t2lib/guest_judge.py`: each `vmlinuz-K` has an
  `initrd-K.img` whose init is nash, and there are at most two kernels
  (`"K-pclos": 2` in `KERNELS_MAX`). That the newest is GRUB's default is
  L-grub's, which reads grubenv's `saved_entry`, and after the reboot
  `K-pclos` has the running kernel be the newest installed;
- an `S-dnf-pclos` rule: `default.repo`'s `x86_64` section on, `test` and
  `unstable` off, every section that is on (in any `/etc/repo.d/*.repo`)
  read over https, since nothing is signed, and no apt-rpm sources (the
  ISO's `/etc/apt` is an empty directory);
- the input both read, in `test2/guest/check-image.sh`, which is all the
  K-* and S-* rules see: `has_rule S-dnf-pclos && emit
  /etc/repo.d/*.repo` (and apt-rpm's sources, if any) beside the S-dnf
  line, and for K-pclos each `vmlinuz-K`, marked `no-initrd` without its
  image and `unknown-maker` when neither mkinitrd (the image's init is
  `#!/bin/nash`) nor dracut made it;
- `guest/known-lines.json#dnf-pclos` lines from PC3's `--try` logs (the
  section is the guests' `pm`).

## Tests

**SticTest1** (`testvm/stictest1/pclinuxos`, `pclinuxos-bios`): each
directory has its own identical copies of `inner.sh`, `fixture.sh`,
`judge.py` and `check.sh`, plus the helpers they import, as `pikaos4` and
`pikaos4-luks` each carry `fatattr.py`, `gpt.py` and `bkoshim.py`.
check-manifests requires `testvm/stictest1/GUEST/**` in each check's
harness (R5 (b), `test2/stic/check-manifests.py:17`). The scripts read the
layout from the guest, as Gentoo's and PikaOS's do.

- Built (PC4) from slackware15's check, which reads either layout from
  `sfdisk -d`, not gentoo's and pikaos4's, with an ext4 `/boot` added; so
  there is one `inner.sh`, no `fixture.sh` beside it, and `nracl.py`.
- `pclinuxos`: an ext4 fixture plus an ESP with chimera-uefi's
  `fatattr.py`. The ESP is mounted at `/boot/EFI`, a directory on the ext4
  root whose case matters; only the ESP's own `EFI/` is on FAT.
- `pclinuxos-bios`: gentoo's XFS fixture (project IDs, fsxattr options) with
  an ext4 `/boot`, which has features of its own.
- The guests have no `setcap` (no libcap tools): the fixture sets its three
  capabilities (v2, v3 with a rootid, permitted only) as xattrs.
- Real examples in both:
  - `/etc/mtab` as a symlink to `/proc/self/mounts`;
  - `/etc/rc.d/rc[0-6].d` links;
  - `/var/lib/rpm/Packages.db`;
  - `/boot/initrd-K.img`;
  - `/boot/grub2/i386-pc` or `EFI/pclinuxos`;
  - set-id binaries and shadow.
- Both archivers, on both hosts. `stic/manifests.json`, `limits.json`, and
  `check-manifests.py`'s count goes up by two.

**HoltTest1:** both guests join **1Obscure** (Decision 7). That means:

- `classes.json`'s `H.Obscure` and `uefi` (for `pclinuxos`);
- the holttest1d README's 1Obscure row;
- `batches/holttest1all.batch`'s `h1obscure` line, which already lists
  25 guests (:13), and the `estimates.tsv` rows for the two new runs; PC6
  records HoltTest1All's added time there (est. +2 × 25 min of queue).

Its checks:

- **Boot state:** the new `rc.d-chkconfig` boot-state arm.
- **What judge.py allows,** because the boot stage rewrites them
  (`PCLOS_STAGE`; the rest are BOOT_STAGE's own rules already):
  - `boot/initrd-*.img` (new content);
  - on `pclinuxos`, the ESP's `EFI/pclinuxos/grubx64.efi` and its
    directories' times (`grub2-install` writes it anew), and the fallback
    `EFI/BOOT/BOOTX64.EFI` where it was a copy of it and has the restored
    one's bytes; nothing else on the ESP;
  - `boot/grub2/grub.cfg`, `install.sh`;
  - `boot/grub2/i386-pc/*` and `core.img` on BIOS;
  - `var/log/bko-holt`, `/tmp`'s times.
  - **Held:** `boot/grub2/grubenv`'s bytes, which BOOT_STAGE's `/boot/grub2`
    rule would excuse (with `GRUB_DEFAULT=saved` they name the kernel that
    boots; `grub2-mkconfig` leaves them alone, run on both guests, PC4), but
    not under `--reformat` or `--new-uuids`: `saved_entry` holds the root's
    UUID.
  - **Not allowed:** the rc.sysinit list the plan had (`etc/mtab`,
    `etc/issue*`, `var/lib/random-seed`, `var/lib/speedboot/status`). Both
    records are of disks at rest, the restored one before its first boot, so
    none of them may differ. (`speedboot/status` isn't on the guests.)
- **Boot alone:** each restored disk boots by itself. The `pclinuxos`
  source had no NVRAM entry of its own (see Guests), so its restored disk
  boots as the source did, through the ESP's fallback loader, which load
  renews with `--removable`, and ht1.sh's NVBOOT records the entry it
  booted through. (bs1-qemu.py treats such a source the same way: a fresh
  store and no entry of its own, its `manjaro` case, `bs1-qemu.py:15-25`.)
  On
  `pclinuxos`, the restored `grubx64.efi`'s embedded prefix (and its
  fallback copy's) must name where the restored `/boot/grub2` is. PC4 read
  it: `(,gpt3)/boot/grub2`, a partition number and no UUID, so that is what
  ht1.sh's `pclos_boot_check` compares (`(,gptN)` of the partition
  `/boot/grub2` is on, and its path there). That is
  the test that the `is_pclinuxos()` guard is right. BIOS's core.img is
  compressed: its booting is the test. The same check wants the running
  kernel's image remade, its `mkrootdev -t` /'s type and that type's module
  in it where it is a module.
- **Reformat:** one 1Obscure case runs `pclinuxos-bios` with
  `--reformat /=ext4` (`HT_VARIANT=reformat-ext4`, HoltTest2's
  `pclinuxos-bios+reformat-ext4`). It proves that mkinitrd reads the
  rewritten fstab (`mkrootdev -t ext4`). ext4 is built into the kernel, so it
  puts no module in the image, as the plan had it; the plain
  `pclinuxos-bios` run proves XFS's module, and a `pclinuxos` run with
  `HT_REFORMAT=/=xfs` (by hand, no cell) would prove a new type's.

**Test2:**

- **Golden plans:** `holt/tests/corpus/pclinuxos/` and `pclinuxos-bios/`
  (`src.json`, `plan.txt`, `plan.json`, `index.tsv` rows), from live dumps
  of a PASS HoltTest1 run (`collect-dumps.sh --sources`), following the
  corpus README's "Adding a source".
- **Registrations:**
  - `holt/spec.json` (`{"kind": "linux", "firmware": ...}`; `pclinuxos`
    carries `"harness": ["testvm/holttest1d/nvboot-efivars.sh"]`, as the
    UEFI Linux entries do at `holt/spec.json:157-161`);
  - `guest/spec.json` (pm `dnf-pclos`, rules `S-dnf-pclos`, `L-grub`,
    `K-pclos`, `B-lin`, `M-lin`; the harness is `make-bootstrap.sh`,
    `testvm/bootstrap/**` (as the slackware15 entry has it), `testvm/pclinuxos/**`,
    `in-guest.sh#Linux.pclos`, `check-image.sh`, `boot-state.sh`,
    `new-guest.sh`; the judge entry is `known-lines.json#dnf-pclos`);
  - `guest/limits.json`: both guests' `after:shadow` lines, `/proc` and
    `/proc/sys/fs/binfmt_misc` each mounted twice (PC3's hooks);
  - `estimates.tsv`;
  - `t2lib/plan.py`'s counts (+2 sources, +2 guests);
  - `tests/fixtures/p2/world.py`;
  - the re-blessed p2 goldens.
- **Done when:**
  - two corpus builds give the same sha256;
  - `leakscan.py` finds 0 on both hosts and on the Mac;
  - no other plan changes. This matters most for the `/boot/grub2` arm's
    guard and the fallback change: Fedora's, Rocky's and the openSUSE plans must stay
    byte-identical;
  - Test2's own tests pass.

**Scenarios** (`holt/src/scenarios.rs`): fake trees for both guests, plus
these cases:

- a PCLinuxOS tree with dracut installed beside mkinitrd and nash images
  (it must still say `mkinitrd-rh`);
- a PCLinuxOS UEFI tree (it must run `grub2-install`);
- a Fedora shim tree (its plan must be unchanged);
- a Fedora tree that booted `grubx64.efi` straight from its firmware
  entry, with no MOK variables, so `via_shim=false` (its plan must be
  unchanged too: the guard is the os.id, not `via_shim`);
- a PCLinuxOS tree with `initrd-K.img.old` files (they are neither
  kernels' images nor read back);
- an RPM tree with no generator (a plan problem, not `update-initramfs`);
- PCLinuxOS trees with a LUKS, an LVM and an md root (each refused by
  name, Decision 3).

## BackShot1 on the A100 (PC8, optional)

The A100 is reinstalled with PCLinuxOS from the rescue stick, with no GUI
and nothing typed at the console. It uses the same `install.sh` as the
guests, so the guests rehearse the A100's install. Secure Boot must be off
in the A100's firmware, which the user sets when the run is due, as for
KDE neon. PCLinuxOS has no shim.

    sudo bash /mnt/bs1-backup/backshot1/pclinuxos/pclinuxos-bootstrap.sh SERIAL \
        /mnt/bs1-backup/backshot1/pclinuxos/pclinuxos64-kde-2026.11.iso \
        /mnt/bs1-backup/backshot1/keys a100

**What `testvm/realworld/pclinuxos-bootstrap.sh` does**, modelled on
`neon-bootstrap.sh`:

1. It checks the keys (`authorized_keys`, `ssh_host_ed25519_key{,.pub}`)
   and the tools: `unsquashfs` or a squashfs loop mount on the stick
   (*check* which the rescue image has).
2. It checks the ISO's SHA-256 against the value pinned in the script, and
   the pinned openssh RPMs in `backshot1/pclinuxos/rpms/`.
3. It requires exactly one disk with that serial (`lsblk -dnpo
   NAME,SERIAL`), never a USB disk. Then it erases that disk.
4. It runs `install.sh` with the installer's Automated layout on the A100's
   512 GB PM9C1a. That disk is over 100 GB, so it gets the installer's
   separate ext4 `/home` too. This is what a real user gets.
5. It runs the chroot steps, with `efivarfs` bound. Then:
   - the installer's bare `grub2-install` makes `EFI/pclinuxos` and its
     NVRAM entry, and the script checks both with `efibootmgr -v` (the
     explicit `--no-nvram` form is for make-bootstrap only);
   - `mkinitrd`'s image is checked for `nvme` and `nvme_core`;
   - os-prober stays off through a grub.d drop-in, so the stick and
     mybig512 stay out of grub.cfg.
6. Identity: hostname `a100` in `/etc/hostname` and in
   `/etc/sysconfig/network`. Root logs in by key only. The fixed host key
   is installed with mode 600 and owner 0, and the `tester` user gets a
   random password kept in `/root`.
7. It leaves the default runlevel at 5 with the display manager, as a real
   install has it. No one logs in during the cycle.
8. It tidies up, checks the host key again with `cmp`, and prints
   `BKO-PCLINUXOS-INSTALL-OK`.

There is also `pclinuxos-bootstrap-qemu.sh`, a rehearsal like
`neon-bootstrap-qemu.sh`:

- a test rescue image, a blank NVMe with a fake serial, and the ISO and
  keys on a USB drive laid out like mybig512, under OVMF;
- then the disk is booted alone from its NVRAM entry;
- it asserts SSH and the host key, and that `grub.cfg` names no other
  disk's system.

The README gets a section, "PCLinuxOS: mkinitrd and grub2, from the stick".

**Changes BackShot1 needs (est. 0.3 d of PC8):**

- **`bs1-adopt` `pkg_install`** (`bs1-adopt:160-191`): no change.
  PCLinuxOS reaches the existing `command -v dnf` arm, which runs `dnf
  install -y` with the Fedora column, and those are PCLinuxOS's names too:
  `openssh-server`, `python3`, `util-linux`, `avahi` (*check* each in the
  repo in PC1). `lib64nss-mdns2` is already on the ISO. A 12th column would
  touch every call site (:648, :661, :663, :707); only if PC1 finds a name
  that differs does a `distro == pclinuxos` branch go ahead of the dnf
  arm. The one gap is `install_tools`' efibootmgr `case $distro`
  (`bs1-adopt:674-680`), which has no dnf fallback: it gets a
  `pclinuxos) dnf install -y efibootmgr ;;` line.
- **`start_service`'s sysv arm** (`bs1-adopt:440-444`). Today it runs
  `update-rc.d ... || true`, which silently fails here, so a service
  starts but isn't enabled at boot. New: `chkconfig --add NAME;
  chkconfig NAME on` when `chkconfig` exists and `update-rc.d` doesn't,
  then `service NAME restart`. *Check* that `/etc/init.d` links to
  `/etc/rc.d/init.d` and that `service` exists. The names are already in
  the lists: `sshd`, `messagebus`, `avahi-daemon`.
- **mDNS.** If `nsswitch.conf` lacks `mdns4_minimal` (*check*), it gets
  the line Slackware's `slk_mdns` writes (`bs1-adopt:731-743`).
- **Hostname.** `set_hostname` (`bs1-adopt:494-511`) also writes
  `HOSTNAME=` in `/etc/sysconfig/network`, as it does for OpenRC's
  `conf.d/hostname`.
- **Firewall.** `open_firewall` already handles an active ufw. *Check*
  that it isn't on by default.
- **Sleep.** There is no elogind, so `no_sleep` and `hold_awake` do
  nothing. *Check* whether SDDM's greeter, or ConsoleKit and upower,
  suspends an A100 that no one has logged in to. If it does, bs1-adopt
  writes a system-wide PowerDevil default with suspend off, listed in
  bs1-manifest.
- **`bs1-common`.**
  - `package_list` already uses `rpm -qa` (`bs1-common:489`).
  - `system_settled` (`bs1-verify:87-105`) gets a PCLinuxOS arm that waits
    for `/etc/rc.d/rc` to end, as `rc_m_running` waits for Slackware's
    `rc.M`. It knows the end by `/var/lock/subsys/local` (*check*).
  - `failed_units` stays empty on sysvinit.
- **`bs1-manifest`.** It gets `PCLINUXOS_SOURCE="etc/pclinuxos-release"`
  with `PCLINUXOS_REMADE` and `PCLINUXOS_EXPECTED`, gated like Slackware's
  (`bs1-manifest:287-290`, `866-871`). They hold only what the generic
  `EXPECTED` doesn't already cover: `etc/mtab` (:79), `var/lib/*` (so
  `random-seed` and `speedboot/status`), `var/lock/*` (:91) and
  `boot/EFI/*` (:154, so `EFI/pclinuxos/grubx64.efi`) are there. The lists
  come from a plain reboot test on the guest, then the A100. The likely
  new entries are:
  - `etc/issue`, `etc/issue.net`;
  - `usr/lib/rpm/macros`, if rpmdb-rc is on;
  - `etc/sysconfig/network-scripts/ifcfg-*` and
    `etc/udev/rules.d/70-persistent-net.rules`, if PC1 finds the image
    writes them (see Risks).
- **LUKS:** none on the A100 (Decision 3). The installer offers none, so
  a real PCLinuxOS user has none.

**The run:** the usual cycle (phase1, plan, phase2, verify) with
`backshot1`. Done when:

- every phase passes with 0 unexpected;
- the package list is unchanged (no update runs during the cycle; a kernel
  update would change package *names*, `kernel-V-pclosN`, not only
  versions, and holt's package check reads them the same way);
- the A100 boots `EFI/pclinuxos/grubx64.efi` from its recreated NVRAM
  entry;
- the boot-state arm matches the source.

Before the A100 is touched, `bs1-qemu.py` must pass on `pclinuxos` on two
hosts, with its default NVMe internal disk, not `--virtio` (which is for a
guest whose initramfs has no NVMe driver, `bs1-qemu.py:314`, :327-330).
The restored image must hold `nvme` and `nvme_core`, since INITRDOPTS
doesn't add them. The source must boot from NVMe first, and the guest's
images were probed on virtio, so they likely lack `nvme`: the rehearsal's
source gets an NVMe-capable image first (`mkinitrd --with nvme` in its
throwaway overlay, or the disk `pclinuxos-bootstrap-qemu.sh` installed on
its NVMe). *Check* in PC8 which of the two bs1-qemu.py takes; the restored
image is then made by load's probe alone, which is what the A100 needs. The run waits for a slot when the A100 isn't
needed for BackShot1All.

## What PC1 found

PC1 ran 2026-11-27 (Medium effort). Each *check* above is settled here;
the spec's text above was corrected where it was wrong.

**Inputs, in `/bkoscratch/rebuild-inputs/pclinuxos/` on Chopin and
Cinqcent** (with the Arch ISO it boots, hard-linked from `gentoo/` on
Chopin):

- `pclinuxos64-kde-2026.11.iso`, 4,309,647,360 bytes, volume
  `livecd_2026112020:38`. MD5 `488ae2664b13c40a88fdfe4d298cc079`, as both
  NLUUG's and freedif's `.md5sum` say (both saved beside it). SHA-256
  `8844514243f1923dd4f03a4e8bff89f52c4c0998aa4bd910eb0b836a91a85dbb`,
  pinned in `make-bootstrap.sh` (`PCLINUXOS_ISO_SHA256`).
- `openssh-server-9.8p1-2pclos2024.x86_64.rpm`, SHA-256
  `9e8317306ca7e022215230a08e68b7d502d38bcc2f3445aa17451014b808f5ae`, the
  same as the repo's `primary.xml`; pinned in `make-bootstrap.sh`. It is
  the only RPM needed: every dependency (libwrap, rpm-helper, pam,
  openssh, openssh-clients) is on the ISO, and `rpm -i` installs it with
  no `--nodeps`.

**The image and the installer:**

- os-release as Verified above. The ISO's kernel is 6.18.64-pclos1.
- `nvme` and `nvme_core` are built into the kernel
  (`CONFIG_BLK_DEV_NVME=y`, `CONFIG_NVME_CORE=y`), as are ext4, btrfs and
  `ahci`; `virtio_blk`, `virtio_pci`, `xfs` and `f2fs` are modules. So an
  NVMe root needs nothing in the image, and Decision 2's `--with nvme` is
  dropped.
- The grub entries carry no `initrd_options`: drakx's `read_grub2`
  (`bootloader.pm:304-353`) never sets them, so `rebuild-initrds` runs
  plain `mkinitrd -f /boot/initrd-K.img K`. The installed images hold
  none of INITRDOPTS' modules; the live image's (made on the builder's
  machine, by installkernel) holds them all.
- The installed images, by mkinitrd's probe: `pclinuxos` (virtio, ext4)
  has `virtio_blk`, `virtio_pci` and their deps, no fs module (ext4 is
  built in); `pclinuxos-bios` has the same plus `xfs`. Both also carry
  `/etc/modprobe.preload`'s and the live session's loaded modules (fuse,
  uinput, vhost, snd, bluetooth, ...). The init is `#!/bin/nash`. The
  `.old` image is left beside each rebuilt one.
- A separate `/boot` gets no new image from the installer: see "How they
  are built". An installer bug; `install.sh` remakes the image there.
- `/boot/vmlinuz` and `/boot/initrd.img` links exist (from the image).
- The ESP is at `/boot/EFI` in the real installer's fstab
  (`UUID=... /boot/EFI  vfat defaults 0 1`). Under OVMF the bare
  `grub2-install` finds it with no `--efi-directory` (PCLinuxOS's grub2 is
  patched for `/boot/EFI`), writes `EFI/pclinuxos/grubx64.efi` and the NVRAM
  entry `pclinuxos` (`HD(1,GPT,...)/\EFI\pclinuxos\grubx64.efi`), and
  writes **no** `EFI/BOOT/BOOTX64.EFI` fallback. `grub2-mkconfig` under UEFI
  adds a "UEFI Firmware Settings" entry that a BIOS-run build doesn't.
- livecd.sqfs carries its builder's ESP in `/boot/EFI`; the installer
  removes only `/boot/EFI/EFI/*`, so every UEFI install's ESP also gets
  four empty "System Volume Information" folders.
- livecd.sqfs has no `/etc/machine-id` and a `/var/lib/dbus/machine-id`
  from 2011, which the installer copies unchanged: every PCLinuxOS
  install shares one D-Bus machine id. `install.sh` keeps it, as the
  installer does.
- The live image's host name is `localhost` (`/etc/hostname`,
  `HOSTNAME=`), already in `GENERIC_HOSTS`; the installer writes the one
  typed, and `cleanup.sh` copies it to `/etc/sysconfig/network`.
- mylive-install and mylivecd stay installed (`remove_packages` is
  commented out).
- `/etc/init.d` is a link to `rc.d/init.d`; `/sbin/service` and
  `/sbin/chkconfig` exist. The default runlevel is 5, the display manager
  `sddm` (`/etc/sysconfig/desktop`). `finish-install` (keyboard only) is
  armed for the first graphical login: rc.sysinit's livecd block writes it
  and the installer copies it.
- `nsswitch.conf` has `hosts: mdns4_minimal files nis dns`. ufw is linked
  in rc3.d but `ENABLED=no`, and `ufw status` is inactive.
- Network names: no MAC-keyed files on the guests. `ifcfg-eth0` has no
  `HWADDR=`; `75-persistent-net-generator.rules` and `write_net_rules`
  exist but skip QEMU's MACs (52:54:00), so a real NIC (the A100) may get a
  `70-persistent-net.rules` at its first boot (PC8). The NIC is `eth0`.
- `/etc/mtab` is a symlink to `/proc/self/mounts`.
- rpm 6.1 with ndb answers `rpm -qa --qf '%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n'`
  (holt's `rpm_packages()` form): 2,457 packages on `pclinuxos`. The
  kernel package is `kernel-6.18.64-pclos1-1-1pclos2026`. `dnf`, `nash`,
  `mkinitrd`, `bootloader-utils`, `drakxtools-backend`, `grub2`,
  `grub2-efi`, `efibootmgr`, `python3`, `avahi` are installed; there is no
  package named `util-linux` (PC8's bs1-adopt check).
- `/etc/repo.d/default.repo`: sections `x86_64`, `kde6`, `mate`, `xfce4`
  on, `kernel`, `test`, `nvidia340` and others off, all `gpgcheck=0`.
- openssh-server's sshd: `PermitRootLogin without-password`.
- The live session has no serial login (gettys on tty1-6 only); root logs
  in on tty2 with the password `root`. That is how the engine run below
  was driven (QEMU monitor `sendkey`).
- Secure Boot was not tried; the question stays open.

**The installer compared** (the engine run under OVMF, Automated layout,
against the `pclinuxos` guest; manifests of every entry):

- The partition table is identical (GPT; ESP 2-302 MB, swap 1024 MB, `/`
  from 1328 MB: the installer's `MB` units leave `/` unaligned, 2593750 %
  2048 != 0, on both), and so is fstab's form.
- Differences that remain, all expected:
  - the guest's bko additions (sshd and its links, `root/.ssh`, inittab,
    securetty, `GRUB_CMDLINE_LINUX`, grub.cfg's console, `EFI/BOOT`);
  - hardware-dependent files: `xorg.conf`, `modprobe.conf`,
    `modprobe.preload`, `harddrake2/*`, the initrd's modules (the engine
    ran on q35 with AHCI CDs, the build on `pc`);
  - the live session's run-time leftovers the installer copies and the
    replay doesn't: `var/lock/subsys/*`, `var/run/*.pid`, `wtmp`, `btmp`,
    `dmesg`, `root/.bash_history`, NetworkManager and alsa state,
    `70-persistent-cd.rules` (rc.sysinit and udev redo them at boot);
  - passwords, UUIDs, `random-seed`, `blkid.tab`, `issue`, `resolv.conf`,
    a gstreamer gconf timestamp;
  - the font caches in `/usr/lib/fontconfig/cache`, which the live session
    makes at run time: mode 644 there, 600 from the replay's
    `service_harddrake` (same content);
  - `cups-browsed`'s kill links (rc0, rc1, rc6): `K00` or `K49`, from the
    same `chkconfig cups-browsed on`. It isn't the replay: both engine runs
    and the `pclinuxos` guest have `K00`, `pclinuxos-bios` and the 2026-12-02
    rebuilds of both guests `K49`, and `chkconfig` run again in the booted
    `pclinuxos` gives `K00`. Its script has no `# chkconfig:` line, so
    chkconfig works the priority out from its LSB `Required-Stop` and
    `Should-Stop` (both answers can be right, some of those being
    unresolvable here: it warns "netfs is needed by cups-browsed").
    *Inferred:* it follows the order the directory is read in, which differs
    from one file system to the next. Harmless.
- The first replay lacked `ifcfg-eth0`, `finish-install`, the netfs edit
  and `xorg.conf`, and the installed system had no network: those are why
  `install.sh` writes the live boot's files.
- BIOS (`ref-bios.manifest` against `guest-bios.manifest`, 2026-11-28; both
  boot GRUB from the MBR; diffed 2026-12-02, with every directory's size left
  out, XFS's and ext4's counting differently). The engine ran the Automated
  layout, as under OVMF, so the two layouts differ by design:
  - the engine's is msdos, swap (`start=4096, size=1998848`) and one ext4 `/`
    (`start=2004992`); `pclinuxos-bios` is Manual mode's `/boot` ext4, swap
    and XFS `/` (2048, 2099200, 4196352). Hence fstab, `blkid.tab`, `core.img`
    (34581 and 34573 bytes), grub.cfg's paths and the two `lost+found`.
    Manual mode itself was never run by the engine: the replay of it is
    read from installer.py;
  - the initrd: the engine's is 28168513 bytes with the live image's kept as
    `.old`; the guest's is 20016394, made by `install.sh`'s own `mkinitrd -f`
    (the separate-`/boot` bug above), with no `.old`. The 8 MB are drakx's
    `add_boot_splash`, which is **not** a no-op here: the entries carry
    `vga=788`, so `bootloader::mkinitrd` runs `make-boot-splash` (read, and
    *inferred* as the cause: `pclinuxos`'s installed image is 28171971 bytes,
    a plain `mkinitrd -f` in the booted guest 19367021). The splashed image
    has Plymouth's graphical libraries, fonts and X11 locale/xkb data besides;
    mkinitrd itself calls `plymouth-populate-initrd` (38 Plymouth
    entries in the guest's image, 47 in `pclinuxos`'s), and
    `pclinuxos-bios` boots from a plain `mkinitrd -f` image. No module
    differs between the two guests' images but `xfs.ko.gz`, `pclinuxos-bios`'s own;
  - the rest is the UEFI list: the bko additions, hardware files, the live
    session's leftovers, passwords and UUIDs, `cups-browsed`'s links, the
    font caches (`prcsys.log` and `dhcpcd`'s lease too). The host name is
    `pclinuxos-bios` where the engine's was `pclinuxos`.
- `network-up status` gives status 1 in every boot check: `/etc/init.d/network-up`
  has `start` and `stop` only, and any other word prints its usage and exits 1.

**The guests** (`vms/` on Chopin and Cinqcent, the same bytes on both,
by SHA-256 and by their `.sha256` files: `pclinuxos.qcow2` 214c1284...6c03,
`pclinuxos-bios.qcow2` 35a48989...d78c; built 2026-11-27/28 from an
`install.sh`, `bootstrap/pclinuxos.sh` and `make-bootstrap.sh` whose SHA-256s
are the committed ones). Both boot
alone from their own disk (`pclinuxos` through the firmware's entry for
the disk and `EFI/BOOT/BOOTX64.EFI`, with an empty variable store) and
SSH answers; `compare.py`'s boot check on 2026-11-28, after the last write
to either image, passed for both on both hosts (`"ssh": true`, attempts 1).
In vm-store since 2026-12-02: `pclinuxos` icf53fc2dccee0d2e,
`pclinuxos-bios` id34442081bdad1db (published with `--no-relink`, `verify`
0 problems).

**The recipe** (2026-12-02, `rebuild-on build` with HEAD's testvm on Chopin,
in a private directory of the RAM disk): both build and boot
(`pclinuxos` 253 s, `pclinuxos-bios` 220 s; exit 0, `"ssh": true`). Each
differs from its published guest, over every entry's metadata and the
hashed files, only in UUIDs and the label id (fstab, `default/grub`,
grub.cfg, `blkid.tab`), passwords and keys, the initrd's size by under 4 KB,
harddrake's record, the gconf timestamp and, on `pclinuxos`, `xorg.conf` and
`cups-browsed`'s links. A `rebuild-on --dir` can't be used
for a second guest: it fails on the root-owned `compare/__pycache__` the
first left there (give each its own).

## Pieces to build (ordered, est.)

| # | Piece | Effort |
|---|---|---|
| PC1 | **Download and settle every *check*.** Fetch the KDE ISO (4.0 GiB) and its `.md5sum` from NLUUG into `/bkoscratch/rebuild-inputs/pclinuxos/` on Chopin, after the user's OK. Check the MD5 against both mirrors, then pin the ISO's SHA-256. Read it offline: `livecd.sqfs`'s os-release, `/sbin/mkinitrd`'s head, `/etc/sysconfig/{mkinitrd,installkernel}`, mylive-install's `cleanup.sh`, `nsswitch.conf`, ufw's chkconfig state, `/etc/machine-id` in the image, the default hostname, `/etc/init.d`, the default runlevel, MAC-keyed network names (`70-persistent-net.rules`, `HWADDR=` in `ifcfg-*`), and whether grub2 is patched to find `/boot/EFI`. Boot it once in QEMU and do the two GUI installs (one per layout), with an EFI-fallback check on the UEFI one; confirm the GUI's ESP mount point is `/boot/EFI` (not the magazine's `/boot/efi`) and list each image's modules (whether `nvme` and `nvme_core` are in, and whether the grub entries carry `initrd_options`). Fetch the openssh-server RPMs and their dependencies, pinning their SHA-256s. Write `testvm/pclinuxos/install.sh` and the two `make-bootstrap.sh` cases. Build both guests, diff them against the GUI installs, and copy them to a second host (with the same SHA-256s). Then `rebuild-one.sh`. Write "What PC1 found" here. **Done when** both guests boot alone on two hosts and SSH answers | 1.25 d (+0.5 d on Decision 1's path 3) |
| PC2 | **bko-holt, by a High-effort subagent** ([[effort-max-when-it-pays]]). The `SUPPORTED` row and the refusal tests; `PACKAGES` and `arch.rs`; the `mkinitrd-rh` generator with evidence; `initrd-V.img` and the `initrd-` `.old` prefix in `kernels_json`, and `*.old` skipped by `initramfs_images`; load's `mkinitrd-rh` arm; the guarded `_` fallback; the `is_pclinuxos()` guard on the `/boot/grub2` arm and `grub_tool("install")` in the generic arm; the nash readback; the LUKS, LVM and md root refusals; `GENERIC_HOSTS`; the scenarios above. **Done when** `cargo test` passes, both scenarios' plans have one `mkinitrd -f` per kernel and `grub2-install` (and no `update-initramfs` or `grub-install`), and every existing corpus plan is unchanged | 0.75 d |
| PC3 | **vm-update and GuestTest2 input.** `Linux.pclos` in in-guest.sh; check-image.sh's emit lines for `S-dnf-pclos` and `K-pclos`, and `"K-pclos": 2` in `KERNELS_MAX`; then `vm-update --try` on both guests, then (if Decision 10 says so) a real update in a `--keep` overlay that is shipped | 0.35 d |
| PC4 | **Golden plans and Test2 registrations,** as listed under Tests. The registrations wait for, or join, the sibling sessions' batched pass on `classes.json` and the p2 goldens | 0.4 d |
| PC5 | **SticTest1** entries and runs: both guests, both archivers, two hosts, 0 FAIL | 0.35 d |
| PC6 | **HoltTest1** 1Obscure runs on two hosts: the boot-state arm, the judge rules, the boot-alone (through the fallback) and GRUB-prefix checks, the `--reformat /=ext4` case, RAM peaks in `ram-sizes.tsv`, GuestTest1 grades | 0.5 d |
| PC7 | **Docs.** holt/README.md's supported list (`holt/tests/readme.rs` checks it), `osrel.rs`'s comment, `layload.md`'s boot stage (the mkinitrd-rh arm, the non-shim grub2 arm), the 1Obscure row and HoltTest1All, the SticTest1 and Test2 READMEs, and memory (the holttest1d index, a pclinuxos-support note) | 0.1 d |
| PC8 | ***Optional, later:* BackShot1 on the A100.** `pclinuxos-bootstrap.sh` and its QEMU rehearsal, the bs1-adopt, bs1-verify and bs1-manifest changes, `bs1-qemu.py` (default NVMe, image checked for `nvme` and `nvme_core`) on two hosts, then the run | 0.75 d + ~1 h of the user's time |
| | *≈ 3.7 d without PC8, ≈ 4.45 d with it* | |

**Order and commits.**

- PC2 can start beside PC1 from the source facts above. Its golden plans
  (PC4) wait for PC1's dumps.
- Each piece is committed on main ([[work-on-main]]) when its tests pass
  and the user says to commit. Nothing is pushed until the user says so.

**Costs** (est.):

- **PC1:** a 4 GiB download and two ~20 min builds. The qcow2s are about
  10 GiB each, per host.
- **PC5 and PC6:** about 1.5 h of queue per host.
- **The user's time:** none before PC8, except the OKs: the download, the
  decisions, the commits.

## What PC2 built

2026-12-02. `holt/src/boot/mkinitrd_rh.rs` (the dump's side),
`holt/src/load/mkinitrd_rh.rs` (load's: one `mkinitrd -f` per kernel, the
refusals, the readback's checks), `holt/src/scenarios/pclinuxos.rs` (the
scenarios), and the edits "What already works, and what doesn't" names,
corrected there where PC2 found otherwise:

- Mageia (d1a51241) had already made `initrd-V.img`, `grub_tool` in the
  generic arm, `grub2-efi` and `bootloader-utils`.
- Read in the guests' images: the initrds' modules are flat and gzipped;
  the init's `mkrootdev -t TYPE` comes from fstab; mageia10 has
  `drakxtools-backend` and no `nash`.
- BIOS needs Mageia's install.sh rewrite (above), which the plan had
  missed.
- mkinitrd only warns ("not a block device, skipping") about a root device
  it can't find and still exits 0, so an image without its driver shows at
  boot, or in the readback (`--reformat` only). PC6's plain runs are what
  prove the probe in the chroot.
- `mandrake_everytime` removes `/boot/*.old` at every boot, so a booted
  source has no `.old` image (both guests' dumps have no `old_copies`);
  one is there only between a rebuild-initrds and the next boot.
- **Not kept: drakx's boot splash.** `add_boot_splash` runs
  `make-boot-splash` on an image whose loader entry sets `vga` (the guests'
  `vga=788`), so the installer's image on `pclinuxos` has Plymouth's
  graphical libraries and fonts, and so would a kernel update's. Load's
  plain `mkinitrd` has only the Plymouth files mkinitrd packs itself, as
  pclinuxos-bios's image does: the restored machine boots without the
  graphical splash until its next kernel update. `make-boot-splash` also
  sets the Plymouth theme and runs `switch-themes -u`, so load doesn't run
  it.
- Run on both guests (throwaway overlays on Chopin): `dump` gave
  mkinitrd-rh, `grub2-efi` or `grub2`, and no warning; their dumps plan
  with no problem; and load's `mkinitrd` command, run on the running
  guest, exits 0 and adds INITRDOPTS' modules to what the image had, with
  `mkrootdev` as before. In the rescue's chroot it is PC6's to prove.
- A PCLinuxOS source that booted through somebody's shim gets
  `grub2-install` too (the guard is the os.id alone), with a note that the
  image is unsigned.

Fixed after PC2's review (2026-12-02). Run on Chopin in a chroot as load
makes it, a throwaway overlay of the `pclinuxos` guest mounted by a Debian 13
guest (kernel 6.12), with every entry's metadata compared before and after:

- The os-prober step stopped every PCLinuxOS boot stage (`special device
  .../usr/bin/true does not exist`, exit 32): now `/bin/true`, and
  `grub2-install` and `grub2-mkconfig` after it succeed.
- mkinitrd changed the mtime of `/usr/lib/kbd/keymaps/i386/include` (and
  would remove an owner's `delete.map` there) and rewrote
  `/etc/blkid/blkid.tab` and `.old` with the rescue system's devices
  (`BLKID_FILE=/dev/null` didn't stop it: what it runs reads another
  setting or none). With the command as it is now, only the image and
  `/tmp`'s mtime change, as they do for update-initramfs, and a planted
  `delete.map` keeps its inode, owner, mode and time. `grub2-install` and
  `grub2-mkconfig` change nothing outside `/boot`.
- Where dracut made the images that boot, each was remade under dracut's own
  choice of name: now under `/boot/initrd-K.img` ("If dracut is also
  installed"). By scenarios only: no guest has dracut, and whether
  PCLinuxOS's dracut 112 names its images `initrd-` itself wasn't read.
- The note that "the boot entry is made by efibootmgr" was there with no
  entry to make and with `--no-nvram`: it says only that grub2-install makes
  none.

## What PC3 built

2026-12-02. `Linux.pclos` in `update/in-guest.sh`, `S-dnf-pclos` and
`K-pclos` in check-image.sh, check-after.sh and guest_judge.py,
known-lines.json's `dnf-pclos`, `tests/test_pclinuxos.py`, and `nash` in
`update/fingerprint.py`. Nothing in pkgset.sh.

- **`vm-update --try`** on both guests (Chopin, a copy of HEAD, RAM disk):
  44 packages and one step, kernel 6.18.64 to 6.18.66, rebooted into it,
  mounted by the host, 290 s and about 1.5 GiB of overlay. One mirror
  (mirror.math.princeton.edu) serves every repository.
- **The removal**, which an update with two kernels doesn't reach: with
  6.12.120 installed first in a throwaway boot, the section removed it and
  its kernel-devel, and left 6.18.64 (running) and 6.18.66. Run again at
  once: "Nothing to do.", no step.
- `distro-sync` reinstalls `lib64xvid4` once: the ISO's copy and the
  repository's have one version and release.
- dkms's scriptlet prints `make clean.....(bad exit status: 2)` and
  `depmod....(bad exit status: 1)` on every kernel, and the module
  (broadcom-wl) is built and installed all the same: known lines.
- **The updates**, unsigned, over https (Decision 10). The first on Chopin
  (`vm-update` from a copy of HEAD whose fleet lock was a link to the
  real one, since no cache had a generation to ship from and Cinqcent's
  reservations were held by another session); the second, firefox and
  udisks2, on Cage with `--ship`: 486 and 493 MiB of overlay, merged on
  Chopin. Generations 3ae8e21b8a23 (`pclinuxos`) and f89e31f49f3e
  (`pclinuxos-bios`), update 2 of each, in vm-store as g3ae8e21b8a23118a and
  gf89e31f49f3e15ac (their zstd forms are 5.0 GB each; the raw images were
  13 GB), linked on Cinqcent and Cage.
- Each boots alone with SSH on Chopin and on Cage, on 6.18.66
  (`pclinuxos` through its fallback, `pclinuxos-bios` from the MBR).
  The judge on the second update's hooks: every image and after need PASS but
  `after:shadow`, a LIMIT (the `/proc` lines, PC4's limits.json).
  boot-state.sh calls them `sysv-rc` until PC6's arm.
- **No fingerprint:** vm-update's dump uses holt-bin's bko-holt
  (bf65165b), which refuses PCLinuxOS. Once a build with PC2 is there,
  `vm-update --probe --write-fingerprint` on both.
- `vms/G/G.qcow2.sha256` (PC1's) is stale since the updates: image-state
  holds the sums. Cinqcent's full copies from PC1 are moved aside to
  `/bkoscratch/pclos-pc3/aside/`, to be deleted by hand.

## What PC4 built

2026-12-02. Everything under Tests but what a PASS HoltTest1 run gives.

- **SticTest1** (`stictest1/pclinuxos`, `pclinuxos-bios`: the same five files
  in each, kept the same by a test). Run on Chopin with the shipped
  restic-bko and rustic-bko (0.20.0+backotter.1, 0.12.0+backotter.4): both
  exit 0, every need PASS, four LIMITs each (birth times, SELinux, NFSv4
  ACLs, whole-disk). 317 and 280 s; RAM-disk peaks 2.34 and 2.01 GiB, so
  `--reserve 3 4`. The second host is PC5's.
- **Boot state:** the `rc.d-chkconfig` arm in `compare/boot-state.sh` and
  ht1.sh's BOOTSTATE, run in both guests: 20 services up, no `down` line;
  with crond and cups stopped and ufw's lock removed, exactly those three.
- **ht1.sh:** `PCLOS_BOOT` (run in both guests) and `pclos_boot_check`;
  **judge.py:** `pclos_rules`, with `FsPclinuxos` in judge-test.py.
- **GuestTest2:** both guests' entries, `limits.json`'s `after:shadow`
  lines, and their own hook output as fixtures (UUIDs made up): every image
  and after need PASS but that LIMIT, with `state running` from the new arm.
- **Test2's counts:** 99 guests, 86 SticTest checks (with the arm64 ones); the
  p2 goldens; `estimates.tsv`'s guest rows (the SticTest ones are in
  stictest1/README.md); `batches/holttest1all.batch`; `ram-sizes.tsv`'s
  `pclinuxos-bios reformat-ext4` row (est.).
- Not set: a `t2 hold`. Until holt-bin has a bko-holt with PC2, a GuestTest2
  `--try` works but has no fingerprint ("What PC3 built").

**Left for the HoltTest1 step.** A HoltTest2 source without a corpus dump
fails golden_plans and test_plandiff (README "a guest registered before its
first run"), so these go in with the dumps, in one commit, after a PASS of
each guest:

1. `testvm/test2/classes.json`: both in `families.Obscure`, `pclinuxos` in
   `uefi`, `pclinuxos-bios` in `variants.reformat-ext4` (and `variants_why`).
2. `testvm/test2/holt/spec.json`: `pclinuxos` (`kind` linux, `firmware`
   uefi, `harness` `testvm/holttest1d/nvboot-efivars.sh`) and
   `pclinuxos-bios` (`kind` linux).
3. `testvm/test2/t2lib/plan.py`: 90 sources become 92 (three places).
4. `testvm/test2/estimates.tsv`: `holt:pclinuxos`, `holt:pclinuxos-bios`,
   `holt:pclinuxos-bios+reformat-ext4`, from the runs.
5. Tests: `tests/fixtures/p2/world.py` (drop its `GUEST_ONLY +=` line, 92
   sources), `test_plan.py` (`N_HOLT` 108, the estimates' name list, 113
   `holt:` rows, 92 sources, 7 reformat cells), `test_holt.py` (97 names),
   README's 90 and 6 cells, and the sentence naming them SticTest2's and
   GuestTest2's only; then the p2 goldens (`T2_GOLDEN=bless`, test_report).
6. The corpus, by its README's "Adding a source": SOURCES holds the two
   names; `testvm/test2/h1/collect-dumps.sh --sources SOURCES --out RAW` on
   the host that has the runs, `corpus_build` twice into two OUTs (the same
   sha256s), `collect-dumps.sh --scan` and leakscan on the Mac (0 findings),
   `src.json` in, index.tsv's two rows in guest order (between `openbsd8*`
   and `pikaos4`), `report` (`differ` names only these two, new),
   `bless` (plan.txt and, on Linux, plan.json), the plain check; the corpus
   README's paragraph and its 84 guests. Load's plan of both must have no
   problem, one `mkinitrd -f` per kernel (two on each guest) and
   `grub2-install`.
7. BackShot2 takes its sources from the corpus: run `testvm/backshot2/tests`
   and bless or skip as they say.
8. HoltTest1 README's 1Obscure row: the runs in place of "not run yet".
   ram-sizes.tsv: the peaks in place of the est. rows (three).

All of it was done with PC6 ("What PC6 ran"), but that BackShot2 skips both
guests (its `EXCLUDE`), as "Out of scope" has it.

## What PC5 ran

2026-12-02. Both SticTest1 checks from a copy of cdba05ed's testvm, with the
shipped restic-bko and rustic-bko (sha256 628a7bc9..., a193c2bb...), on Cage
and on Copland, beside PC4's two runs on Chopin of the same files. The guests
are vm-store's g3ae8e21b8a23118a and gf89e31f49f3e15ac. Nothing had to be
fixed.

| Host | `pclinuxos` | `pclinuxos-bios` |
|---|---|---|
| Chopin (PC4's `b` runs) | exit 0, 39 PASS, 4 LIMIT, 312 s, 2.31 GiB | exit 0, 37 PASS, 4 LIMIT, 293 s, 2.01 GiB |
| Cage | exit 0, 39 PASS, 4 LIMIT, 296 s, 2.37 GiB | exit 0, 37 PASS, 4 LIMIT, 276 s, 2.01 GiB |
| Copland | exit 0, 39 PASS, 4 LIMIT, 296 s, 2.33 GiB | exit 0, 37 PASS, 4 LIMIT, 280 s, 2.01 GiB |

The GiB are RAM-disk peaks, under the `--reserve 3 4`; no run hit its memory
limit (`mev=0,0,0`). The four LIMITs are stic/limits.json's.

**The judge catches what it should.** On copies of the Cage runs' records,
one change at a time made it FAIL the need the change belongs to: a mode, an
owner, an mtime, a missing file, user and trusted xattrs, a capability, an
ACL, an inode flag, a project ID, an `initrd-K.img`'s mode, the restore over,
the non-root run, a restore's and the node comparison's exit, a fixture item
skipped, and a FAT attribute (`pclinuxos`) or an fsxattr flag
(`pclinuxos-bios`).

Not run: the checks through `t2` (whose cells take the synced tree), and
Cinqcent.

## What PC6 ran

2026-12-02, on Chopin and Cage, in the RAM disk under cmp-run.sh, from a
private copy of main with a static bko-holt built from it (7c6d4498 of
cdba05ed, then ff52086e of 4e8e426a; not promoted, holt-bin's still refuses
PCLinuxOS), shipped rustic-bko a193c2bb.

| Run | Chopin | Cage |
|---|---|---|
| `pclinuxos` | `pc6a` PASS, 405 s, 16.0 GiB | `pc6b` PASS, 314 s, 16.0 GiB |
| `pclinuxos-bios` | `pc6a` PASS, 409 s, 15.9 GiB | `pc6b` PASS, 314 s, 15.9 GiB |
| `pclinuxos-bios`, `reformat-ext4` | `pc6r` PASS, 416 s, 16.0 GiB | `pc6s` PASS, 321 s, 16.1 GiB |

In each, 0 differences of files and of dumps, the restored disk booted alone
with SSH, `rc.d-chkconfig runlevel 3` with no service down, and the running
kernel's image remade. `pclinuxos`: both GRUBs on the ESP have the prefix
`(,gpt3)/boot/grub2`. `pclinuxos-bios`: `mkrootdev -t xfs` and `module HAVE
xfs`; reformatted, `mkrootdev -t ext4`. judge.py's `pclos_rules` excused what
"HoltTest1" lists and held grubenv and the rest of the ESP. The two
`pclinuxos-bios` plain runs were on 7c6d4498, which differs only in mkfs.fat
(so were the failed first runs, below); the other four on ff52086e. `ram-sizes.tsv` has the peaks (D 18 each); HoltTest1All
gains 814 s (a whole host's, one after the other), HoltTest2All the reformat
cell's 416 s too.

**What failed first, and the fixes:**

- `pclinuxos`, both hosts: the dumps differed in four fields of the ESP
  (`fat_sectors` 571 -> 576, `total_sectors` 585728 -> 585711, `clusters`,
  `size_bytes`). PCLinuxOS's dosfstools 3.0.28 doesn't align a FAT to
  clusters, and mkfs.fat 4.2 does. Load now gives it `-a` where the source's
  FAT isn't whole clusters (4e8e426a); mkfs.fat 4.2 then makes the source's
  numbers exactly (run by hand, and the reruns). No other corpus plan moved.
- `pclinuxos-bios`: load's mount stage failed. PCLinuxOS's xfsprogs (7.2.1 at
  the build) makes an XFS with metadir, and the Debian 13 rescuer's 6.12
  kernel says "Superblock has unknown incompatible features (0x100) enabled"
  (run by hand on the failed run's disk). A harness limit: Linux has metadir
  since 6.13, and BackOtter's images have newer kernels. ht1.sh now rebuilds
  that guest from the UEFI rescuer's system booted by SeaBIOS on its own
  kernel (`rescuer_kernel`, 7fc65a0c). Load itself had no check that the
  rescue system's kernel can mount what it is about to make: on an older
  rescue system it would fail after format, as here. It has one since
  (layload.md, "Whether this kernel can mount it").

**The corpus.** `holt/tests/corpus/pclinuxos` (`pc6b`) and `pclinuxos-bios`
(`pc6a`), and `pclinuxos-bios+reformat-ext4`'s plan: two builds with the same
sha256s, leakscan 0 on six hosts and the Mac, `differ` only the three new
plans, no broken invariant, all of `cargo test` ok with them (1075 unit
tests, 17 of golden_plans).

**GuestTest1's grades** (no grades file exists; they are here):

- `pclinuxos`: **solid**. It boots, takes SSH, passes `vm-update --try` (PC3),
  SticTest1 with both archivers on three hosts (PC5), HoltTest1 on two.
  Update 2, the same 1fd336d2... on Chopin, Cinqcent, Copland and Cage.
  GuestTest2's judge: every need PASS but `after:shadow`, a LIMIT.
- `pclinuxos-bios`: **solid**, on the same evidence (2f7fdd9f... on the four).
- Defects of both: no fingerprint until holt-bin has PC2; the restored
  machine lacks drakx's boot splash until its next kernel update (PC2).
  `pclinuxos-bios`: a rescue kernel before 6.13 can't mount its /.

**Unproven:** install.sh's rewrite on a guest (QEMU's virtio disk has no
/dev/disk/by-id name, so load left it, and said so); the second kernel's
remade image was never booted; HoltTest2's own queue (a run needs a bko-holt
with PC2 and 4e8e426a); `rewrite --check` ran only under `--reformat`.

## What PC2-PC6 found

PC7, 2026-12-02: PC1-PC6's commits and result logs read again, and the tests
rerun on a clean tree of cbbc5940 (`git archive`). What each piece found is
in its own section above; this is what held, what failed on the way, and
what nobody has run.

**Rerun on cbbc5940** (logs: Chopin `/bkoscratch/pclos-pc7`):

| Test | Result |
|---|---|
| `cargo test --no-fail-fast` (holt-warm, Chopin, Rust 1.94.1) | PASS, exit 0: 1075 unit tests, golden_plans 17, readme 3, realtools 19, every other target 0 failed |
| `t2 self-test` (Mac) | PASS, exit 0, "all ok": the unit tests, 306 skipped there, check-manifests 0 errors, leakscan 0 findings |
| `testvm/backshot2/tests`, each file alone | PASS, 34 of 34 |
| `judge-test.py` | PASS, 263, 1 skipped |
| PC5's deliberate errors, on Cage's records again | PASS: each caught, but for the two that have nothing to change (fsxattr on `pclinuxos`, the ESP on `pclinuxos-bios`) |
| `vm-store verify` of both guests, after update 2 | PASS, 0 problems |

PC6's own self-test run had two failures; with 7a215b7e in, none is left, the
BackShot2 placement test among them.

**Read and confirmed:** both guests' SHA-256s on Chopin, Cage, Cinqcent and
Copland (1fd336d2..., 2f7fdd9f...); the vm-update results; SticTest1's six
runs; HoltTest1's six PASS reports, and the three FAIL reports before them
(the ESP's four fields twice, load's mount stage once). ff52086e's source
tree is 4e8e426a's `holt/src`, and the six PASS runs used 7fc65a0c's ht1.sh
and judge.py byte for byte. 7a215b7e changes ht1.sh after them, only where
the last `rm` names its files; no HoltTest has run with it.

**The product bugs the tests found, all fixed:** os-prober's bind failed on
a tree with no `/usr/bin/true` (it would have stopped every PCLinuxOS
restore); mkinitrd changed files outside /boot; dracut's images went under
another name; the note of a boot entry nobody makes; and mkfs.fat's
alignment of the ESP. The first four came from PC2's review, the last from
PC6.

**Not confirmed, for want of a record:**

- The kernel's "unknown incompatible features (0x100)" message and the
  by-hand `mkfs.fat -a` were run by hand, and neither has a log. The corpus
  has `metadir=1`, and load's plan `-a`; the reruns PASS.
- PC2's own cargo logs are gone; the rerun stands for them.
- bko-holt 7c6d4498's file was replaced by ff52086e's; only the reports name
  it.

**Not run by anyone:**

- A real machine (PC8), and Secure Boot.
- The rescue images (`+img`), and HoltTest2, GuestTest2's and SticTest2's own
  queues through t2. holt-bin's bko-holt (bf65165b) refuses PCLinuxOS, so
  neither guest has a fingerprint.
- dracut on PCLinuxOS, an NVMe or USB disk, install.sh's rewrite on a real
  disk, the second kernel's remade image, and a booted restore of btrfs, f2fs
  or JFS.
- `rewrite --check` without `--reformat`, so a plain restore's image is first
  proven by the boot.

**Known limits:** load didn't check that the rescue system's kernel can
mount what it makes (metadir needs Linux 6.13; since fixed, layload.md);
the planner didn't keep
`pclinuxos-bios` off a host with no rescuer-uefi.qcow2 (since fixed:
`Planner.holt_files`, and ht1-queue.sh's `cant_why`); the graphical boot
splash isn't remade; and a killed mkinitrd can leave `delete.map.bko-holt`
(with `.delete.map.bko-holt.owner`, or `.none` where the owner has no
`delete.map`, or `/tmp/.delete.map.bko-holt`: the directory's mtime; the boot
stage run again puts all back, audit mut-9b), or the tmpfs until `close`'s
recursive umount. After an older bko-holt's kill (its mark is
`.delete.map.bko-holt`) with nothing aside, the run again can only compare
`delete.map` with what `delete.map.gz` unpacks to: an owner's file that is the
same is lost, and one mkinitrd had only begun to write stays.

**Left on the hosts, to delete by hand:** `/bkoscratch/pclos-pc3/aside`
(Cinqcent); `/bkoscratch/holttest1d/pc6a/pclinuxos.1` (Chopin), and
`pc6b/pclinuxos.1` and `pclinuxos-bios.1` (Cage), as root;
`/bkoscratch/pclos-pc6` (Chopin, with the raw dumps, and Cage).

## What PC8's preparation found

2026-12-03. `realworld/pclinuxos-bootstrap.sh` and its rehearsal, BackShot1's
PCLinuxOS parts, `tests/test_bs1_pclinuxos.py`, the README's "PCLinuxOS:
mkinitrd and grub2, from the stick". In QEMU only: no real machine, stick or
backup drive was touched, and nothing was promoted. "BackShot1 on the A100"
above is the plan as it was; where this differs, this holds.

**The *check* items, on the guest** (throwaway NVMe overlays under OVMF, on
Cinqcent, and the rehearsals):

- **The source needs no NVMe-capable initrd.** `nvme` and `nvme_core` are
  built in, the image's init waits for the root's UUID (`waitdev`), and the
  virtio-built guest boots from NVMe as it is. So `bs1-qemu.py` takes the
  plain `pclinuxos` guest; it also takes the rehearsal's own disk
  (`WORK_DIR/guest`: one qcow2, `id_ed25519`, `uefi-vars.fd`, and
  `--no-secure-boot` in `vm-run-options`).
- **Packages:** openssh-server, python3 (with sqlite3), avahi, efibootmgr
  (0.12), findmnt and lsblk (util-linux-ng) are in every install but
  openssh-server, which the bootstrap puts there. Only efibootmgr's arm was
  added.
- **chkconfig:** `--add` and `on` work for sshd; for a service that is on
  already they can move other links (messagebus K00 to K66), and chkconfig
  reads `S-1avahi-daemon` as off and then leaves both a K-1 and an S-1 link
  after an `off`. So `sysv_enable` runs them only where the runlevel has no
  start link: adopt changed no link in the rehearsal.
- **mDNS, ufw:** as PC1 said; nothing to do. `set_hostname` writes
  `/etc/sysconfig/network` too, though rc.sysinit reads `/etc/hostname`
  first.
- **The end of the boot** isn't `/var/lock/subsys/local`: rc.local makes it
  as it starts. `rc` waits for rc.local (seen with a 20 s sleep added to it),
  so `system_settled` waits until no process has `/etc/rc.d/rc` as an
  argument (`rc.d-finished`, which `bs1-verify` takes).
- **Sleep:** at SDDM's greeter there is no PowerDevil, and upowerd acts on a
  battery only; 30 minutes idle there
  (30.6 min up, the same boot, no suspend in the kernel's log) suspended
  nothing. So nothing was added to bs1-adopt. In QEMU: the A100's firmware
  and panel weren't asked.
- **Network names:** with a card whose MAC isn't QEMU's, the first boot
  writes `70-persistent-net.rules` (NAME="eth0"), and later boots leave it,
  so it is held. `ifcfg-eth0` gets no `HWADDR=`.
- **Boot churn** (plain reboot in runlevel 5, 266,875 files): the lists in
  bs1-manifest. `/var/run` is a directory on `/`, which no other supported
  Linux has but Guix.
- **os-prober:** `install.sh --no-os-prober` (a grub.d drop-in during the
  install, removed at its end); the guests' recipe doesn't use it.
- **`/var/tmp` is a link to `/tmp`:** bs1-qemu.py's access-time probe looked
  for `var/tmp` in the snapshot; it follows the link now.

**Found on the way:**

- The image ships SSH host keys (rsa, dsa and ecdsa of 2012, ed25519 of
  2016), and openssh-server's script makes only the missing types: every
  PCLinuxOS with openssh-server has the same host keys unless its owner
  replaces them. The bootstrap removes them and makes fresh ones; the two
  guests still have them.
- `chpasswd` through PAM fails on a pipe ("conversation type 7 not
  supported"), so the bootstrap uses `chpasswd -c SHA512`.
- hardware detection gives QEMU's default VGA X's `vesa` driver and
  `nokmsboot`, and X then fails unless the kernel's bochs driver is there
  first: on one rehearsal boot it wasn't, and SDDM gave up. The rehearsal's
  display is a virtio-vga, which gets `modesetting`, as its table does for
  the A100's N100 (8086:46d1).
- The bare `grub2-install` deletes entries labelled `pclinuxos` (*inferred*,
  as GRUB's does); entries for the wiped disk's old partitions are the
  bootstrap's to delete.

**The rehearsals** (rescue image dev.20261201.bf65165, test build; bko-holt
3b5c4485..., rustic-bko a193c2bb...):

| Run | Host | Result |
|---|---|---|
| `pclinuxos-bootstrap-qemu.sh`, `IDLE_MIN=30` (blank 120 GiB NVMe, XFS `mybig512`, e1000e, virtio-vga) | Chopin, RAM disk, `--reserve 23 9` | PASS, every check: installed in 142 s (install.sh 125 s), booted alone from its NVRAM entry, again with the drive, adopt twice (the second changed nothing, neither an init link), `bs1-to-stick` by efibootmgr 0.12 reached the stick, once |
| `bs1-qemu.py` on `pclinuxos` (default NVMe) | Cinqcent, SSD, `--reserve-ssd 30 6` | PASS: 266,756 files, 0 unexpected (0 missing, 2 added, 418 changed, 0 xattrs) |
| the same | Cage, RAM disk, 17 GiB | PASS: the same counts |
| `bs1-qemu.py` on the first run's disk (runlevel 5, `/home`, its own NVRAM entry) | Chopin, SSD | PASS: source and restored both booted `\EFI\pclinuxos\grubx64.efi` by the NVRAM entry; 237,388 files, 0 unexpected |

The plain guest has no entry of its own, so its restored boot goes through
`EFI/BOOT/BOOTX64.EFI`, as the source's did; only the last run proves the
entry load recreates. No restored image holds `nvme`: the kernel does. What
failed first: the bootstrap's `chpasswd` (boot1), SDDM on the default VGA
(boot2), and the access-time probe (Cinqcent's first run). Logs: Chopin's
`/bkoscratch/pclos-pc8/{boot1-failed,boot2-failed,boot3-logs,bs1-c-logs}`,
Cinqcent's `bs1-a-logs` and `bs1-a-failed.log`, Cage's `bs1-b-logs`, in the
same directory.

**After the review** (2026-12-03): a run stopped by TERM, HUP or INT ends
install.sh first and says 128 and the signal's number in `exit` (it said 0,
and install.sh wrote on); the wiped partitions' GUIDs stay in `old-partuuids`
beside the ISO until a run has done the NVRAM; a disk with an active thin
pool is released (Vanilla OS's, on the A100); `sysv_enable` goes on where
`runlevel` fails; `/var/run`'s directories are held. The rehearsal stops a
first run while it copies, on a disk with a thin pool and LUKS on it: PASS
on Chopin, its disk then in `bs1-qemu.py` too (237,389 files, 0 unexpected).
Logs: Chopin's `/bkoscratch/pclos-pc8fix`.

**Not run:** the A100; anything with a login; a kernel update between the
backup and the restore; `install.sh`'s guests' recipe again after the new
option (its default path is unchanged, by a test).

**PC8's rehearsals rechecked, 2026-12-14** (from `os/pclinuxos`; rescue
image dev.20261212.cf9c247 `--test`, bko-holt 0b642f72, the promoted
holt-bin's, built from 25848b09; rustic-bko 7098bc27):

- `pclinuxos-bootstrap-qemu.sh` PASS on Cinqcent, RAM disk, `--reserve 23 9`,
  to-stick included.
- `bs1-qemu.py` on the disk that run installed PASS on Cinqcent, SSD,
  `--reserve-ssd 30 6`: 237,389 files, 0 unexpected.  `bs1-qemu.py` on the
  plain `pclinuxos` guest was not repeated.
- HoltTest1: `pclinuxos` PASS (Cinqcent, run `pcl1`, 2026-12-13);
  `pclinuxos-bios` PASS (Chopin, run `pcl2`, 2026-12-14).  Its `pcl1` run
  FAILed on 31 `storage.other_devices` fields alone: QEMU's empty floppy
  drive was listed on the source's boot and not on the restored one.
  judge.py now leaves such a drive on one side only out, with a note
  (6d09bf09); `pcl2` listed it on both, so it did not exercise that.
- Not run: the A100.

**BackShot1 on g3, 2026-12-14: PASS** (the user: "Run BackShot1 on g3,
testing PCLinuxOS"; g3 in place of the A100: SATA disk TTSMA259LX00914,
UEFI, Secure Boot off).  `bs1-all` run 20261214-140824, row bs-pclinuxos,
halves I, R and B, from `os/pclinuxos`, bko-holt 0b642f72, rustic-bko
7098bc27:

- I: `pclinuxos-bootstrap.sh` installed from the stick.  The first try parked
  before the wipe: the row didn't copy the openssh-server RPM (3f69b4d3, which
  also checks a SATA disk's drivers and the NIC's).
- R (run pclinuxos-2026-20261214-142607): 237,405 files, 0 unexpected.
- B, `--load-wipes` (run pclinuxos-2026-20261214-144756): 237,408 files, 0
  unexpected.
- The user: a run on any testbed counts for the gate (2026-12-14).
- One check not applicable in both: failed units (init).  The restored system
  runs from `/dev/sda3` (kernel 6.18.64-pclos1).

## What the 2026-12-31 update changed: dracut

Found by GuestTest2 t2v-20261231T1624-089d, on both guests and both
attempts. PCLinuxOS's repository now replaces mkinitrd and nash with
`dracut-mkinitrd` and `dracut` (113-1pclos2027). The update keeps the old
image as `/boot/initrd-K.img.mkinitrd` and makes the images again with dracut.

- **Boot:** clean. dracut's initramfs hands its own `/dev/pts`, `/dev/shm`
  and `/run` on, and the boot scripts mount all three again over them.
  Harmless; `guest/limits.json` classes the three lines.
- **GuestTest2's image check** (`K-pclos`) wanted a nash init in each
  `initrd-K.img`; it takes dracut's too now, as its `lsinitrd` tells them.
- **What still expects nash images:**
  - SticTest1's check (`inner.sh`, `judge.py`), which fails without a nash
    init. Not changed yet.
  - bko-holt. With no `mkinitrd` package a dump says plain `dracut`, and load
    runs `dracut --force --kver K` with no image name (`DRACUT_EACH_KERNEL`).
    GRUB takes `initrd-K.img` before `initramfs-K.img`. **Not known:** which
    of the two PCLinuxOS's dracut writes when none is named. If it is
    `initramfs-K.img`, a restored system boots the source's own image, which
    may lack the new machine's disk driver. HoltTest1 on an updated guest
    settles it.

## Risks

- **No signatures anywhere.**
  - The ISOs have only an MD5.
  - The repos are `gpgcheck=0`, and the repodata is unsigned.
  - The first download is trusted through TLS to NLUUG and through the MD5
    matching on two mirrors. Every later rebuild is held to the pinned
    SHA-256s.
  - Updating a guest ([[images-take-os-updates]]) pulls unsigned packages
    over HTTPS. That is how every PCLinuxOS user updates, but it is weaker
    than any other supported system. Decision 10 asks whether to take
    them.
- **The install is a replay, not the installer.** `install.sh` copies
  `installer.py`'s steps. A mylive-install release that changes a step
  (LUKS turned on, say) drifts from it silently. PC1's diff against a GUI
  install is the guard, repeated when a new ISO is pinned.
- **mkinitrd in the rescue chroot.** mkinitrd 6.0.93 is from about 2009
  and probes `/sys` and `/proc` for the root's drivers. If it misses the
  restored disk's controller or the root filesystem's module, the
  restored system won't find its root. This matters most on the A100's
  NVMe: `INITRDOPTS`'s `--with` list names only NVMe-over-fabrics and
  target modules (and nvmem_core, which isn't NVMe), not the PCIe `nvme`
  and `nvme_core` drivers, and the probe of `/sys` doesn't find them
  either (it skips a path without `block/`, as an NVMe disk's is, and
  exits 0). It works because both are built into the kernel, as is Intel's
  VMD controller (`CONFIG_VMD=y` in 6.18.64-pclos1's `/boot/config`). A
  kernel with them as modules, or an NVMe controller behind another
  driver that is one, would not boot from the image, and only
  `--reformat` reads it back. The guests are virtio, so HoltTest1 can't
  show it; the PC8 rehearsal (NVMe) and the A100's install and readback
  would. The remedy would be `--with` the driver in load's command (see
  load's `mkinitrd-rh` arm).
- **The `/boot/grub2` arm's guard and the fallback change touch shared
  boot-stage code.** The guard is keyed on `os.id`, so no other system's
  plan can change through it; the fallback change applies to every
  system. Both are guarded by every existing corpus plan staying
  byte-identical, by the Fedora `via_shim=false` scenario, and by
  HoltTest1's existing Fedora and openSUSE runs.
- **MAC-keyed network names.** Mandriva-lineage systems have written
  `70-persistent-net.rules` and `ifcfg-*` files with `HWADDR=` (initscripts'
  network-scripts honour it). A restore onto a VM with another MAC
  (HoltTest1) could rename eth0 to eth1 and lose the network and SSH; on
  the A100 it would add churn lines. *Check* in PC1 whether the image
  writes either. If it does, the guests' restores are checked for a
  working interface, and bs1-manifest lists the files.
- **A shared machine-id.** If `livecd.sqfs` carries `/etc/machine-id`
  or `/var/lib/dbus/machine-id`, every install from it shares one.
  *Check* in PC1. If so, `install.sh` empties them, as the installer may
  do.
- **ISO churn.** ISOs are replaced every 1-4 months, and old ones leave
  the mirrors. The rebuild inputs keep ours. A lost ISO means the newest
  one, a new pin and a new PC1 diff.
- **Sleep on the A100.** With no elogind, BackShot1's sleep hold does
  nothing. A suspend in the middle of a run fails it. *Check* this first,
  in the rehearsal.
- **VERSION_ID is a year.** It changes to 2027 through an update, which is
  why the row is `*` (Decision 4). A row pinned to 2026 would start
  refusing every updated machine on the first update of 2027.

## Out of scope

- **LUKS, LVM and md RAID roots,** which the installer doesn't offer. A
  bs1-luks family for mkinitrd's nash init is also out: it would need a
  key fetch in an image that has no hooks, and holt's remake would lose
  it. A PCLinuxOS root on any of the three is refused by name
  (Decision 3).
- **dracut as PCLinuxOS's generator.** It is in the repo but not on the
  ISO. If a user switches to it, dump sees dracut's images and load remakes
  each under the name it has (the plain dracut arm only where Red Hat's
  mkinitrd isn't installed, so that nothing says what made which image).
  That is *check*ed by a scenario only, with no guest.
- **Secure Boot.** There is no shim to sign with (*inferred*, see Open
  questions).
- **Btrfs, f2fs, JFS and ReiserFS roots** from Manual mode. Btrfs and f2fs
  are generic. JFS and ReiserFS aren't in the rescue image's tools, and
  nothing is promised for them.
- **The MATE, Xfce and Darkstar ISOs.** They use the same base, so the
  desktop makes no difference to bko.
- **Community spins,** and Mageia and OpenMandriva. Those have other IDs
  and are refused.
- **apt-rpm systems** that were never moved to DNF. They would still
  restore, since holt reads `rpm -qa`, but vm-update and bs1-adopt support
  DNF only.
- **BackShot2 cases on PCLinuxOS:** later, through BackShot2All.
- **Changes to the rescue image.**

## Decisions for the user

1. **How the guests (and the A100) are installed.**
   - **Recommended: one `testvm/pclinuxos/install.sh`** that replays
     mylive-install's `installer.py` steps from `livecd.sqfs`. It runs from
     the Arch ISO for the guests (`make-bootstrap.sh`) and from the stick
     for the A100. PC1 diffs it once against a GUI install of each layout.
     It is rebuildable and unattended, one script covers both lanes, and
     the GUI has no answer file. Under make-bootstrap (a BIOS VM) its EFI
     step is the explicit `--no-nvram` install plus the `--removable`
     fallback, so the `pclinuxos` guest has no NVRAM entry of its own; on
     the A100 it is the installer's bare `grub2-install`.
   - Or extend `make-from-live.sh` (the nearest model; not recommended:
     mkinitrd would probe the build host's loop device, its cases are
     apt-based, and the stick would still need `install.sh`).
   - Or drive mylive-install's own engine headless in the live session
     (closer to the real installer; +0.5 d on the 3.7 d total; it relies
     on an internal API and a serial login, and the stick still needs the
     replay).
   - Or `sendkey` through the GTK installer (fragile; not recommended).
2. **The initramfs in load.**
   - **Recommended:** a new generator `mkinitrd-rh`, and per kernel
     `mkinitrd -f /boot/initrd-K.img K $INITRDOPTS` with installkernel's
     options (plus `--with nvme` if PC1 or PC8 shows the probe misses it).
     That is the image a kernel update makes through installkernel, built
     from `/lib/modules`, explicit and logged. It is a choice, not a copy
     of the installer: the installer's images are built by rebuild-initrds
     with each grub entry's `initrd_options` and without INITRDOPTS, whose
     modules are NVMe-over-fabrics ones a restored root never needs.
   - Or `bootloader-config --action rebuild-initrds`, as the installer
     runs it. That is one command, and it writes no loader configuration
     (`bootloader.pm:918`), but it picks kernels from the grub entries,
     goes through drakx's Perl and leaves an `initrd-K.img.old` beside each
     image.
   - Or keep the restored images unless something they were made from
     changes, as Slackware's do since 2026-11-25. That is fewer moving
     parts, but needs its own rules; it could come later.
3. **LUKS, LVM and md roots.**
   - **Recommended:** none. Guests, the A100 and holt all refuse a
     PCLinuxOS root on LUKS, LVM or md RAID by name (the message is under
     load's "LUKS, LVM and md roots"), with a scenario each, because the
     installer offers none of them and mkinitrd's mapping and assembly in
     the chroot are unproven.
   - Or a third guest, `pclinuxos-luks`, made by `install.sh` (not the
     installer), with the passphrase typed by `console-boot.py`, and
     BackShot1 family A if wanted. That is est. +0.75 d on the 3.7 d
     total, for a layout few PCLinuxOS users have. LVM and md would each
     need a guest of their own the same way.
4. **The supported version.**
   - **Recommended:** `("pclinuxos", "*", "PCLinuxOS")`. It is rolling,
     and VERSION_ID is the release package's year, which an update moves.
   - Or `"2026"`, so that 2027 is checked before it is claimed, as
     PikaOS's 5 is. That refuses every updated machine from the first
     update of 2027 until a row is added.
5. **openssh-server** (not on the ISO).
   - **Recommended:** fetch it and its dependencies once on Chopin, pin
     their SHA-256s in `install.sh`, and keep them in rebuild-inputs (and
     in `backshot1/pclinuxos/rpms/` on mybig512, copied by the user). The
     install is then offline and reproducible, and nothing unsigned is
     fetched at install time.
   - Or `dnf install openssh-server` from the chroot at install time. That
     is simpler, but each build gets whatever the mirror has that day.
6. **The ISO.**
   - **Recommended:** `pclinuxos64-kde-2026.11.iso` (4.0 GiB, MD5
     `488ae2664b13c40a88fdfe4d298cc079`), from NLUUG, checked against
     freedif's `.md5sum` too, with its SHA-256 pinned on first download.
     It is the flagship edition, and the A100 should run what most users
     run.
   - Or KDE Darkstar (3.1 GiB, the smallest).
   - Or Xfce (3.5 GiB).
7. **HoltTest1's group.**
   - **Recommended:** **1Obscure**, as Solus and Slackware did. The boot
     stack is shared with nothing else.
   - Or a new word, **1PC**.
8. **Guests.**
   - **Recommended:** two, `pclinuxos` (UEFI, the Automated layout) and
     `pclinuxos-bios` (BIOS, `/boot` plus an XFS root). Only both cover
     both grub2 targets and a root module the image has to carry.
   - Or `pclinuxos` only (about 0.5 d less, and BIOS isn't covered).
9. **BackShot1 on the A100 (PC8).**
   - **Recommended:** later, as its own step after PC1-PC7 pass and when
     the A100 isn't needed for BackShot1All. It needs Secure Boot off and
     about an hour of the user's time.
   - Or now, with PC1.
   - Or not at all.
10. **OS updates for the guests**, which are unsigned (`gpgcheck=0`,
    unsigned repodata, over HTTPS; see Risks).
    - **Recommended:** take them, as [[images-take-os-updates]] says images
      do and as every PCLinuxOS user does: `Linux.pclos` in a `--keep`
      overlay, shipped by vm-update. Each update's package list is in the
      guest's fingerprint, so what came in is on record, and HoltTest1 then
      tests the kernels and mkinitrd a real user has.
    - Or freeze the guests at the ISO plus the pinned openssh RPMs: nothing
      unsigned is fetched after the first, pinned download, but the guests
      drift from what users run and GuestTest2's K-pclos never sees a
      kernel update.
    - Or pin a dated snapshot of the repo in rebuild-inputs and update
      from that: reproducible, but a snapshot to keep and refresh by hand.

## Open questions

These are for PC1 to settle on the ISO; none needs the user:

- Does the live session give a serial login (path 3 of Decision 1), and
  under which user?
- Does mylive-install remove any live-only packages (mylive-install,
  mylivecd), or does an installed system keep them? `install.sh` does
  whatever the installer does.
- Does `grub2-install` with no `--efi-directory` find `/boot/EFI` (a
  patch to upstream's `BOOTDIR/efi` probe), write an
  `EFI/BOOT/BOOTX64.EFI` fallback, and make the NVRAM entry itself? The
  A100's install keeps whichever behaviour PCLinuxOS has.
- Does installkernel make `/boot/vmlinuz` and `/boot/initrd.img` links?
  (The image format is settled: a gzip -9 newc cpio, mkinitrd:1903-1906.)
- Do the installer's images hold `nvme` and `nvme_core` when the disk is
  NVMe, and do the grub entries carry `initrd_options`?
- Does the image write `70-persistent-net.rules` or `ifcfg-*` files with
  `HWADDR=`?
- Is `/etc/init.d` a link, is there a `service` command, what is the
  default runlevel, and which display manager does it use?
- Does `nsswitch.conf` have `mdns4_minimal`? Is ufw on?
- What is the installer's default hostname, for `GENERIC_HOSTS`?
- Does `rpm -qa --qf` on rpm 6.1 with ndb match the format that
  `rpm_packages()` and bs1-common read?
- Does anything (upstream's forum or KnowledgeBase, behind Cloudflare)
  say Secure Boot is unsupported? So far the only evidence is that no shim
  ships. If the user can read the forum in a browser, one look would
  settle it.
