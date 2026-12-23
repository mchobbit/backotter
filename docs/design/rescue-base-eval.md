# Linux rescue image base: Ubuntu vs Porteus, antiX, Alpine, SliTaz, EasyOS

Status: evaluation only, 2026-12-06. Nothing has been built or changed.

## Verdict

**Keep Ubuntu.** Alpine 3.25 is the only real alternative: it is smaller, read-only by
design, can run fully in RAM, and has a fresher ZFS. The cost of switching is losing
Secure Boot and rewriting the whole Linux image build, the layer and its boot tests.
Porteus, antiX, SliTaz and EasyOS each fail at least one hard requirement; see the table.

Revisit Alpine if either of these happens:

- we decide the stick may require Secure Boot off; or
- casper breaks our read-only patches again.

The Alpine plan is sketched at the end.

## What the image needs

Taken from `stick/make-img.sh`, `stick/slim-base-layer.sh`, `stick/build-backotter-layer.sh`
and the stick specs (`stick-config.md`, `stick-backup.md`, `stick-backup-boot.md`,
`stick-restore-boot.md`, `rescue-disk.md`, `rescue-tui.md`, `img-speed.md`, `ui.md`).

| # | Requirement | Ubuntu 26.10 today |
|---|---|---|
| R1 | One newest kernel, newest-ZFS (one-kernel rescue) | 7.3.0-11; zfs 2.4.4-1ubuntu4 with Ubuntu's 7.3 patches, signed module shipped with the kernel |
| R2 | bcachefs tools + module | apt.bcachefs.org 1.39.7 (forky suite, no stonking suite); module built by DKMS at layer time, unsigned |
| R3 | btrfs, XFS, F2FS, ext, JFS, NILFS, vfat tools; cryptsetup LUKS1/2; LVM incl. thin; mdadm; sgdisk/sfdisk/partx; efibootmgr; grub-install | all packaged |
| R4 | UEFI + BIOS, hybrid image, Secure Boot | Canonical-signed shim, GRUB and kernel replayed byte-identical; SB boots (bcachefs.ko only loads with SB off) |
| R5 | Never write the stick or the target disks at boot (no GPT rewrite, no journal replay, no swap) | casper needs `nopersistent` plus an appended-initrd patch (iso9660-only probe, no `13swap`, `find_livefs` fix, udev masks) |
| R6 | GPT layout p1 ISO 9660, p2 ESP, p3 FAT `BACKOTTER`; p4 added later (btrfs on a stick, XFS on mybig512) | done by make-img.sh and bko-stick-backup |
| R7 | Wired DHCP + optional sshd (key-access, remote-access) | netplan + systemd units |
| R8 | Our binaries: restic-bko (static Go), rustic-bko (musl), bko-holt and bko-rescue (static glibc) | any libc works; python3 and bash needed by our scripts |
| R9 | GUI later: QtQuick on cage over simpledrm | Qt6 + cage in the archive |
| R10 | OS security updates each round (full build if os_epoch > 14 days) | `full-upgrade` from -updates/-security |
| R11 | Headless, scriptable build on the Debian trixie farm hosts; amd64 + arm64 | yes; 5.4 min build, 18.5 min with boot tests and compression |
| R12 | Size | ~1.28 GB image (0.99 GB xz); image area on the stick 1.19 GiB |
| + | Runs entirely from RAM after boot (an advantage, not required) | casper `toram` exists; not used today |

## Comparison

Facts are as of 2026-12-06. "SB" means Secure Boot.

| | Ubuntu 26.10 (today) | Alpine 3.25 | antiX 26.1 | Porteus 5.01 / 5.1-α | SliTaz 5.1-RC1 | EasyOS 7.5.7 |
|---|---|---|---|---|---|---|
| Base / libc | Ubuntu, glibc | own, **musl** | Debian 13, glibc, no systemd | Slackware 15.0 / -current, glibc | own, **glibc 2.20 (2014)**, gcc 6.3 | Devuan Excalibur, glibc |
| Kernel | 7.3.0, security updates every few weeks | linux-lts **7.3.7**, linux-stable 7.3.8, also 6.18 | **5.10** default, 6.6 max (custom) | 7.0.12 (5.01 respin), 7.0.9 (α4) | 6.12.120 | custom 7.2.12 |
| OpenZFS | 2.4.4 + Ubuntu patches, signed, kernel-matched | **2.4.5**, prebuilt `zfs-lts` matched to the kernel | backports zfs-dkms 2.4.4 on antiX headers (untested) | none; SBo SlackBuild 2.4.4, built by us | **none** (zfs-fuse 0.7) | none; Debian zfs-dkms on Barry's kernel |
| bcachefs | apt.bcachefs.org 1.39.7 + our DKMS build | tools 1.38.0 + `bcachefs-src` (akms), module built by us | **impossible** (kernel < 6.16) | -current only (1.39.7), not in Porteus | **none** | none in Debian/Devuan |
| Storage tools | current | current (lvm2 2.03.44, cryptsetup 2.8.8, btrfs/xfs 7.3, thin-tools 1.3.4, mdadm 4.6) | trixie (cryptsetup 2.7.5, lvm2 2.03.31) | **2022** on 5.01 (cryptsetup 2.4.3, btrfs 5.16, thin-tools 0.9) | **~2020** (btrfs 5.7, xfs 5.6, no thin-tools) | trixie (not verified shipped) |
| Live boot vs the stick | casper; read-only only with our patches + `nopersistent` | **read-only by design**: nlplug-findfs mounts media `MS_RDONLY`, root is tmpfs; writes only on `lbu commit` | **writes by default** (`savestate`, gfxsave); `nosavestate`/`noremaster` unproven | aufs; **auto-mounts every partition** unless `noauto`; saves changes to media | RAM boot; persistence opt-in (`home=`); read-only not documented | **writes**: first boot grows the ext4 partition and moves easy.sfs |
| Runs from RAM | `toram` option | root in RAM; modloop/apk repo stay on the stick unless copied (not verified) | `toram` | `copy2ram` | **always** | `qfix=lock1`, partial |
| UEFI + BIOS | yes, hybrid GPT | yes (isolinux + GRUB EFI), hybrid | yes, but dd'd ISO reportedly loses UEFI | not documented for a dd'd image | yes; GPT CRC broken in Oct 2026 ISOs | Limine, **MBR only** |
| Secure Boot | **yes** (MS-signed shim) | no (own shim + MOK, or SB off) | no ("signing not available") | no | no | no |
| Qt6 + cage | yes | cage 0.3.1, Qt 6.12 | trixie cage 0.2.0, Qt 6.8 | no (SBo wlroots 0.15) | no (Qt5, Xorg only) | X11/JWM; Debian debs unverified |
| Headless build on trixie | yes (ours) | `aports/scripts/mkimage.sh` in an `alpine-chroot-install` chroot (packaged in trixie) | Build-iso (8 stars, trixie undocumented) | make_iso.sh from inside Porteus only | metier, SliTaz-native only | woofQ2 as root, ~35 min |
| Security practice | USN, -security pocket | CVE tracker + secdb, point releases every few weeks, 2-year branches | Debian security + kernel respins after major CVEs | core respins every 2-5 months, no advisories | package bumps in news posts | none; next whole release |
| Health / bus factor | Canonical | TSC + Council, volunteer core team | one lead (anticapitalista) + ~9 volunteers | few volunteers; site still says v5.0 | ~3 active people; dormant 2018-2025 | **one person**, travelling, uploads broken for weeks |
| Licence / marks | Ubuntu trademark policy; remixes allowed if rebranded | no published trademark policy | none published | none published | GPL, none published | GPLv3; names claimed as trademarks |
| Firmware / NICs | linux-firmware; we cut SoC and switch firmware | split linux-firmware 20261124 incl. rtl_nic | trixie-backports 20260916 | r8169/igc/e1000e present | split firmware 20261019 | unverified |
| ISO size | 1.28 GB image | **378 MB** standard | 660 MB core | 510-590 MB | **89 MB** core | 1.2 GB |
| Hard failures | none | SB; bcachefs module ours | bcachefs, old kernel, stick writes, SB | old tools, no ZFS, stick writes/mounts, SB, no build path | no ZFS/bcachefs/thin, 2014 libc, no GUI, SB | stick writes + resize, MBR, one maintainer, SB |

## Per distro

**Alpine 3.25** (released 2026-12-03). It covers R1, R3 and R5-R12. Its live boot does by design what
we patch casper to do: the media is mounted read-only, the root is a tmpfs, and nothing
partitions, resizes or adds persistence. ZFS 2.4.5 is the first release that supports
kernel 7.3, and Alpine ships it prebuilt for the kernel; Ubuntu carries 2.4.4 with its own
7.3 patches. musl matches rustic-bko. The static glibc bko-holt and bko-rescue run
unchanged. cage and Qt6 QtQuick are packaged.

Against it:

- **No Microsoft-signed shim.** The stick would need SB off, or a shim of our own
  (Microsoft review) and MOK enrolment on every machine.
- **bcachefs is still our job.** We would build the module with akms against each linux-lts
  release, as on Ubuntu today. Alpine's tools are 1.38.0, behind upstream 1.39.x, so we would
  likely package newer tools ourselves.
- **Governance.** A volunteer team with no written trademark position.

Sources:

- [releases](https://alpinelinux.org/releases/)
- [3.25 news](https://phoronix.com/news/Alpine-Linux-3.25)
- [zfs packages](https://pkgs.alpinelinux.org/packages?name=zfs*&branch=v3.25&arch=x86_64)
- [bcachefs packages](https://pkgs.alpinelinux.org/packages?name=bcachefs*&branch=v3.25&arch=x86_64)
- [nlplug-findfs.c](https://raw.githubusercontent.com/alpinelinux/mkinitfs/master/nlplug-findfs/nlplug-findfs.c)
- [mkimg.base.sh](https://raw.githubusercontent.com/alpinelinux/aports/master/scripts/mkimg.base.sh)
- [alpine-chroot-install in trixie](https://packages.debian.org/trixie/alpine-chroot-install)
- [UEFI Secure Boot wiki](https://wiki.alpinelinux.org/wiki/UEFI_Secure_Boot)
- [security tracker](https://security.alpinelinux.org/)
- [ISO sizes](https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/)

**antiX 26.1** (2026-09-29). It has Debian trixie's userland, so its tools are fine, and the
GUI stack is packaged. But the antiX layer adds three problems:

- **Kernels.** antiX ships custom 5.10 and 6.6 kernels and nothing newer. That makes the
  bcachefs DKMS module (6.16 or newer) impossible, and hardware support is about three years
  behind.
- **Stick writes.** A LiveUSB writes state files to the stick at first boot (`savestate`).
- **Secure Boot.** It has no signing.

A plain Debian trixie live-build would give the same packages without these problems.

Sources:

- [release](https://linuxiac.com/antix-26-1-released-as-a-debian-13-based-systemd-free-linux/)
- [kernel pool](https://repo.antixlinux.com/trixie/pool/main/l/linux-upstream/)
- [boot params](https://robin-antix.codeberg.page/antiX-FAQ/antiX23/boot-params.html)
- [Build-iso](https://github.com/antiX-Linux/Build-iso)
- [SB statement](https://dev1galaxy.org/viewtopic.php?pid=26004)

**Porteus.** Stable 5.01 sits on Slackware 15.0 storage tools from 2022. 5.1 has waited for
a Slackware release that has not come: 15.1 was never released, and Slackware 16 is only at
Alpha 1. Other problems:

- **ZFS.** Porteus ships none. A SlackBuild would have to be built by us every round.
- **Boot behaviour.** The live system mounts every partition it finds and is built to save
  changes to the stick.
- **Build.** There is no build path off-Porteus.

Sources:

- [mirror](https://mirrors.dotsrc.org/porteus/x86_64/current/)
- [cheatcodes](https://www.porteus.org/component/content/article/57-general-information/117-cheatcodes-what-they-are-and-how-to-use-them.html)
- [SBo openzfs](https://slackbuilds.org/repository/15.0/system/openzfs/)
- [Slackware 16 α](https://phoronix.com/news/Slackware-16-Alpha)

**SliTaz 5.1-RC1** (2026-12-04). It is active again, tiny (89 MB) and always in RAM.
But it is built on glibc 2.20 and gcc 6.3, and its storage tools date from about 2020. It
has:

- no OpenZFS;
- no bcachefs;
- no thin-provisioning-tools;
- no Qt6, no cage and no Wayland;
- no advisories.

Its October ISOs also shipped a broken GPT CRC.

Sources:

- [Dec 2026 news](https://www.slitaz.org/en/news/december-2026.php)
- [Nov 2026 news](https://www.slitaz.org/en/news/november-2026.php)
- [zfs search](https://pkgs.slitaz.org/search.sh?package=zfs)
- [Oct 2026 toolchain](https://www.slitaz.org/en/news/october-2026.php)

**EasyOS 7.5.7** (2026-12-02). It is an MBR drive image whose first boot grows its ext4
partition to fill the stick. That rules out both the read-only rule and our GPT p1-p4
layout. It is one person's project, and that person has just announced irregular work. It
also has:

- a custom kernel;
- no Secure Boot;
- an X11/JWM desktop.

Sources:

- [7.5.7](https://bkhome.org/news/202612/easyos-excalibur-series-version-757.html)
- [how it works](https://easyos.org/tech/how-easy-works.html)
- [resize](https://bkhome.org/news/202502/fix-resize-partition-in-nvme-drive.html)
- [SB off](https://easyos.org/install/prepare-your-computer-for-booting-linux.html)
- [legal](https://easyos.org/about/legal-disclaimers-miscellania.html)

## Why keep Ubuntu

1. **Secure Boot works.** Only Ubuntu boots with SB on. The ZFS, LUKS, LVM and mdadm
   restore paths work on machines whose owners will not touch firmware settings. Only
   bcachefs needs SB off today.
2. **The hard part is already paid for.** casper's write paths and the two-stick UUID
   problems have been fixed, and the image boot-tests in bios, uefi, uefi-secureboot and
   both cdrom modes.
3. **Updates and arm64 are handled.** Security updates and kernel-matched signed ZFS come
   from one vendor. The arm64 image follows the same scripts.

Known costs of staying:

- Ubuntu's ZFS lags Alpine by a point release.
- bcachefs needs an outside repo plus a DKMS build. The repo has no stonking suite and keeps
  only its newest version.
- The image is 3x Alpine's size.
- casper's text is patched, so a casper update can break the build. The build already
  refuses to continue when that happens.

## If we ever switch: Alpine plan and cost

Rough work, about 2-3 weeks of agent time plus a full boot-test pass:

1. **Base build.** Replace `slim-base-layer.sh` and `build-backotter-layer.sh` with an
   `mkimage.sh` profile (`mkimg.backotter.sh`) run in an `alpine-chroot-install` chroot on
   the farm. Packages come from `world`; the drop-ins come from an apkovl, or are baked into
   the rootfs.
2. **Image assembly.** Rewrite the parts of `make-img.sh` that are casper-specific:
   - the initrd patch, layerfs and `nopersistent` go away;
   - our GPT p1-p3 layout, ESP grub.cfg, per-build identity and PARTUUID pin move to
     mkinitfs/nlplug-findfs options (`alpine_dev=`, `modloop=`);
   - check that a dd'd GPT image with extra partitions boots in all modes, which is untested
     today.
3. **Boot-time services.** Port the layer from systemd and netplan to OpenRC and ifupdown-ng:
   - getty overrides, key-access and the stick-backup start;
   - masked ZFS, LVM and md auto-assembly, so OpenRC's `lvm`, `mdadm-raid` and `zfs-import`
     services stay off.
4. **bcachefs.** Build the module with akms at layer time, and package bcachefs-tools 1.39.x
   ourselves.
5. **Secure Boot.** Decide on SB: tell users to turn it off, or sign our own shim and kernel.
   Drop `uefi-secureboot` from `boot-modes.sh`, or replace it with an enrolled-MOK mode.
6. **Copy to RAM.** Copy modloop and the apk repo to RAM at boot (or check an existing
   option), so the stick can be pulled after boot.
7. **Tests.** Re-run the whole boot-test matrix and ImgTest2All, then BackShot1 on the A100
   and mybig512 R8.

Risks:

- **Secure Boot.** It is lost for everyone, not just bcachefs users.
- **musl-specific bugs** in python3 or our bash scripts.
- **Unknown drivers.** Alpine's linux-lts config has not been read; NVMe, r8125, igc and
  mpt3sas are likely there but unchecked.
- **arm64.** It would need its own port, though Alpine supports aarch64 well.

## Hardware coverage: Ubuntu vs Alpine kernel configs (measured 2026-12-06)

This compares Ubuntu 26.10's `config-7.3.0-11-generic` (from the slim) with Alpine 3.25's
`config-7.3.7-1-lts` (from `linux-lts-7.3.7-r1.apk`). It counts options set to `y` or `m`.

| | built in | modules | total |
|---|---|---|---|
| Ubuntu generic | 3,375 | 6,764 | 10,139 |
| Alpine linux-lts | 2,466 | 3,560 | 6,026 |

4,218 options enabled in Ubuntu are off in Alpine. Only 105 go the other way.

Most of the gap is niche hardware: I2C sensors, embedded keyboards, IIO, CAN and Mellanox
offloads. Missing options by area:

| Area | Options off in Alpine |
|---|---|
| Input | 216 |
| USB | 169 |
| Pinctrl/GPIO/LPSS | 139 |
| NICs | 64 |
| Wi-Fi | 40 |
| SCSI/HBA | 34 |
| DRM | 29 |
| USB4/Type-C | 23 |
| ATA | 21 |
| MD/DM | 19 |
| NVMe | 11 |

Some of them matter to a restore tool:

- `MD_LINEAR` (linear md arrays) and `MD_LLBITMAP`;
- dm-era, dm-clone, dm-zoned and dm-ebs;
- `ISCSI_IBFT` (iSCSI boot firmware tables).

So Alpine's kernel would see less hardware, and fewer kinds of source layout, than Ubuntu's.

## Not verified

- **Alpine:** whether a dd'd GPT image with extra partitions
  boots, akms inside a chroot, and the cryptsetup build options on musl.
- **antiX:** whether `nosavestate` + `noremaster` give zero writes.
- **Porteus:** linuxrc's mount mode. Its forum returned 403.
- **EasyOS:** its kernel config and package list.
- **Ubuntu:** whether 26.10's zfs 2.4.4 carries its own patches for 7.3.
