# VitruvianOS 0.7.0 (V\OS): research and design

2026-12-27, branch `os/vitruvian` (docs/os-branches.md).

**Gate state:** this design doc is a draft. Nothing has been installed,
rehearsed or restored, and no ISO has been downloaded. Everything below was
read in the project's source code, not seen on a running system.
"Unverified assumptions" lists what an installed system must confirm.

VitruvianOS is Debian with a desktop and API from BeOS and Haiku. It has
Debian's kernel, systemd, apt, initramfs-tools and GRUB. Its own part is the
`vos` packages under `/system` and a set of DKMS kernel modules, Nexus. It is
not Haiku: BackOtter's Haiku image has nothing to do with it.

## In short

- 0.7.0 comes in two bases: Debian 13 (`trixie`) and Debian testing
  (`testing`). This doc is about the `trixie` amd64 ISO.
- The source of 0.7.0 never writes `/etc/os-release`. If the ISO agrees, the
  file is Debian 13's own, and bko-holt already takes the system as Debian 13,
  as it does antiX. Later source expects `ID=vitruvian`, which bko-holt
  refuses today. This is the first thing to check (A1).
- The installer's default is GPT, a BIOS boot partition, a 512 MiB ESP, an ext4
  root holding `/boot`, and a swap partition as big as the RAM. It has no
  encryption.
- The boot loader is unusual: one GRUB image made by `grub-mkstandalone`, with
  no shim, normally with no firmware boot entry. The firmware starts the copy at
  `EFI/BOOT/BOOTX64.EFI`.
- Files carry many `user.beos.*` extended attributes, and the desktop depends
  on them. The restore comparison must cover them.
- Reading bko-holt's code, its Debian path seems to cover the default layout
  with no new restore step. A rehearsal must prove it.

## Sources

| What | Where | Read at |
|---|---|---|
| Main source | https://github.com/VitruvianOS/Vitruvian | tag `0.7.0`, commit `08836051cf5f324a2cbffe081569a6acef428960` |
| Nexus | https://github.com/Numerio/Nexus (submodule `src/system/kernel/nexus`) | commit `52d3af9546fc8d383c5ccae5f3ada326aa121762`, the one 0.7.0 names |
| Wiki source | https://github.com/VitruvianOS/vos-wiki | head, 2026-12-27 |
| Package repository | https://repo.v-os.dev | indexes, 2026-12-27 |
| Later source | the main source's `master` | commit `d3906bb`, 2026-12-27 |

`wiki.v-os.dev` didn't resolve on 2026-12-27, so the wiki was read from its
source. The wiki is older than the code in places: it calls XFS and Btrfs
roadmap items, but the 0.7.0 installer offers both. Where they differ, this doc
follows the code.

File names below are in the main source at 0.7.0. "The helper" is
`data/libexec/vos-install-helper`, the shell script that does the install.

## Release and checksum

0.7.0 was published on 2026-12-15.

| | |
|---|---|
| ISO | `vos-0.7.0-trixie-amd64-uefi.iso`, 1401948160 bytes |
| sha256 | `991264d31ddd8db34193ceb66771e1d7d5e5467f801a006872189e1b459c76ee` |
| Download | https://github.com/VitruvianOS/Vitruvian/releases/download/0.7.0/vos-0.7.0-trixie-amd64-uefi.iso |
| Signature | none among the release's files, only `SHA256SUMS` beside the ISO. The sum proves an intact download, not who made it. |

The sum in `SHA256SUMS` and the digest GitHub's API gives agree. The release
also has arm64 ISOs, ready-made disk images (`.raw.zst`), and the same set on
Debian testing.

The project's FAQ calls the system alpha. Releases come every few weeks (0.6.0
in August 2026, 0.6.3 in October, 0.7.0 in December), and the installer is
changing quickly ("After 0.7.0"). The bootstrap must pin one release.

## The system

- **Base:** `debootstrap` of Debian `trixie` or `testing`, with contrib,
  non-free and non-free-firmware (`build/scripts/lib/chroot.sh`).
- **Kernel:** Debian's `linux-image-amd64` by default. The build can take
  `rt-amd64` instead (`packages.sh`, `get_kernel_flavour`), and the README says
  amd64 ships PREEMPT_RT. Which one the ISO has is unverified (A2).
- **Kernel modules:** `nexus-dkms` builds `nexus`, `area` and
  `nexus_node_monitor` for each kernel. Without them the desktop doesn't start.
- **Initramfs:** initramfs-tools, with a hook of its own (`vos-fsck`) that
  picks the root's fsck by the type in `/etc/fstab`.
- **GRUB packages (amd64):** `grub-common`, `grub2-common`,
  `grub-efi-amd64-bin`, `grub-efi-ia32-bin` and `grub-pc-bin`. The list has no
  `grub-efi-amd64`, `grub-pc`, `shim-signed` or `efibootmgr`.
- **Secure Boot:** must be off, since GRUB is unsigned and there is no shim.
- **apt:** Debian's mirrors and `repo.v-os.dev`. On 2026-12-27 that repository
  had only `stable-nightly` and `testing-nightly`, described as "unvetted CI
  output"; its `trixie` and `testing` suites gave 404. So an `apt upgrade`
  probably moves a 0.7.0 system to nightly packages (which suite the ISO names
  is unverified). The bootstrap must install from the
  ISO alone, and a test system must not be upgraded before it is compared.

## The installer's layout

The Installer program builds a partition plan (`TargetSetupWindow.cpp`,
`_BuildPlan`) and passes it to the helper's `--full-install`. "Erase disk,
create ESP and root" with every default gives:

| Partition | Start | Size | Type | Contents |
|---|---|---|---|---|
| p1 | 1 MiB | 1 MiB | BIOS boot | empty after a UEFI install |
| p2 | 2 MiB | 512 MiB | ESP | FAT32, label `ESP`, `/boot/efi` |
| p3 | 514 MiB | the rest | Linux | ext4, label `vitruvian-root`, `/`, holding `/boot` |
| p4 | after p3 | the RAM's size | Linux swap | label `swap` |

The last 1 MiB is left free. The partitions get no GPT names.

- **ext4:** `mkfs.ext4 -q -F -O
  ^orphan_file,^metadata_csum_seed,^casefold,^encrypt,^verity -L
  vitruvian-root`; the rest is Debian 13's `mke2fs.conf`.
- **Other choices:** an XFS or Btrfs root; an MBR table; a swap file or no swap;
  no ESP; formatting an existing partition. XFS is made with `reflink=0` and
  `nrext64=0`, for GRUB 2.12's sake.
- **Btrfs:** subvolumes `@` (the default subvolume) and `@home`, and the marker
  file `/etc/vos/btrfs-subvols`.
- **Encryption:** none. The plan format has `luks_create`, but 0.7.0 fails it as
  "not yet implemented".
- **Boot loader choice:** follows the running firmware: UEFI under UEFI, the MBR
  under BIOS. A removable disk gets both.
- **"Register a firmware boot entry":** off unless the person ticks it.

The ready-made disk images have another layout: a 128 MiB ESP, an ext4 root made
with `-I 512` and `^ea_inode`, no swap, and GRUB only at the fallback path. They
are out of scope.

## What the helper does, in order

A bootstrap script must replay this for the ISO's own files, and stop if the
checksum of the helper, `vos-partition-lib.sh` or `vos-firstboot-commit` isn't
the pinned one.

1. **Partition and format** with `sfdisk`, by the plan. Each partition is
   appended and wiped with `wipefs`.
2. **Copy** the live root with `rsync -aAX` and
   `/usr/share/vos/installer/excludes.list`. There is no `-H`, so hard links
   become separate files, and a replay must do the same.
3. **Identity:** a new `/etc/machine-id` and new SSH host keys.
4. **`/etc/fstab`:** all by UUID.
   - `/`: `errors=remount-ro`, check 1 (on XFS and Btrfs `defaults`, check 0)
   - `/tmp`: a tmpfs, `defaults,nosuid,nodev`
   - swap
   - `/boot/efi`: `umask=0077,shortname=mixed,nofail`, check 2
5. **`/etc/default/grub`** copied from `/usr/share/vos/grub/grub`. It has
   `GRUB_DISTRIBUTOR="Vitruvian"`, `GRUB_CMDLINE_LINUX="rw"`, no submenu and
   os-prober off.
6. **Live packages** purged, and the live initramfs hooks removed.
7. **Resume:** `RESUME=UUID=<swap>` in
   `/etc/initramfs-tools/conf.d/resume`, and `resume=UUID=<swap>` in
   `/etc/vos/resume-cmdline`. With a swap file these hold the root's UUID and
   the file's offset (`RESUME_OFFSET=`, `resume_offset=`).
8. **`update-initramfs -u -k all`**, and the links `/vmlinuz` and `/initrd.img`.
9. **Account:** `vos-firstboot-commit` sets the host name, locale, keyboard,
   user, groups and autologin. Then the live user goes, root is locked if it got
   no password, and SSH is turned off unless the person keeps it.
10. **Boot loader**, below.

### The boot loader

- The helper writes `/boot/grub/grub.cfg` itself. Its entries are "Vitruvian",
  "Vitruvian (Safe Mode)", "Vitruvian (Recovery)" and the firmware settings. The
  first kernel update replaces that file with `update-grub`'s, which adds the
  Safe Mode and Recovery entries from `/etc/grub.d/15_vos`.
- `grub-mkstandalone` makes `EFI/Vitruvian/grubx64.efi`. The menu inside it finds
  the root by UUID and reads the root's `/boot/grub/grub.cfg`. A full copy of the
  installer's menu follows, for when that fails.
- The same file is copied to `EFI/BOOT/BOOTX64.EFI`, if nothing was there.
  `EFI/Vitruvian/installed-by-vos` is an empty marker.
- With the firmware entry ticked, the helper also runs `grub-install
  --bootloader-id=Vitruvian --recheck` from the live system, without
  `--boot-directory` and with its errors hidden. The package list has no
  `efibootmgr`, so this probably fails, and the install goes on. **The rehearsal
  should leave it unticked, as the default is.**
- Under BIOS: `grub-install --target=i386-pc` to the disk, with no `grub-pc`
  package and so no debconf answer.

## What is special for a backup

1. **Extended attributes.** Nexus keeps BeOS attributes as ordinary
   `user.beos.*` attributes (`nexus_xattr.h`): file types, icons, application
   signatures, folder names, hidden flags. They are on files, on folders and on
   `/home` and `/system` themselves. If they are lost, the files are all there
   but the desktop is damaged. The wiki says `user.<name>` with a separate
   `.type`; the code disagrees, and is right.
2. **Their size.** ext4 without `ea_inode` holds about 4 KiB of attributes per
   file beside what fits in the inode; XFS and Btrfs hold more. Restoring an XFS
   or Btrfs system with `--reformat /=ext4` could therefore run out of room for a
   file's attributes. Like for like has no such risk.
3. **Attribute indexes.** `/system/indexes/<file system UUID>/` holds marker
   files with attributes. They name no inode numbers. They need the restored
   file system to keep its UUID, which bko-holt does.
4. **Attributes written at boot.** `vos-attrs-sync` can write attributes again
   when a package's list has changed. Compare the restored files before their
   first boot.
5. **DKMS modules** are ordinary files under `/lib/modules/<kernel>/updates`.
   The restore keeps the kernel, so nothing needs building.

## bko-holt

Read in `holt/src` at `aee2baf97`; no test has been run.

### Recognising the system

| os-release on the ISO | What bko-holt does today | What we would do |
|---|---|---|
| Debian 13's own (0.7.0's source suggests it) | takes it as Debian 13 | as for antiX: no row, a comment on the Debian 13 row, a scenario |
| `ID=vitruvian` (later source expects it) | refuses it | a `SUPPORTED` row, and `vitruvian` in `DEBIAN_GRUB_IDS` and any other Debian list |

The `testing` ISO would be taken as Debian 14 by its `forky` codename. It is not
part of this work.

### The restore, step by step

- **Layout:** partitions, ext4 with its features, labels and UUIDs, FAT32 and
  swap are all in the generic path.
- **Loader found:** with no boot entry, `detect_loader_on` finds GRUB by
  `EFI/Vitruvian/grubx64.efi`. `esp_bootloader_id` picks `Vitruvian`, the only
  directory there with a GRUB.
- **GRUB written:** `grub-install --target=x86_64-efi
  --bootloader-id=Vitruvian --no-nvram` in the chroot. `grub2-common` has the
  tool and `grub-efi-amd64-bin` the modules. The fallback is a byte copy of
  `EFI/Vitruvian`'s, so bko-holt renews it too (`fallback_is_grub_copy`).
- **BIOS:** with no debconf answer, `grub_bios_devices` falls back to the disk
  whose MBR held GRUB. That suits this system.
- **Swap file and hibernation:** bko-holt already says that `resume_offset=`
  must be set again after a restore. Here the number is in two files of
  V\OS's own as well: `/etc/vos/resume-cmdline` and
  `/etc/initramfs-tools/conf.d/resume`. The default swap partition avoids this.

### What the restore would change

Both follow from bko-holt's ordinary Debian path. The user must approve them
with the fsmeta/judge comparison.

1. **The ESP's GRUB files.** The standalone image is replaced by
   `grub-install`'s, in both places, and `/boot/grub/x86_64-efi` appears on the
   root. Both kinds read the same `/boot/grub/grub.cfg`.
2. **`/boot/grub/grub.cfg`.** The installer's file is replaced by `update-grub`'s.
   `resume=` is then no longer on the kernel command line, because
   `/etc/default/grub` doesn't have it. The initramfs still has `RESUME=`. The
   source's own first kernel update does the same.

The other way is to keep the restored GRUB files as they are. The image finds the
root by UUID, so it would start. But it would need code for this one system, and
it could fail after `--reformat`, because the image loads only the old file
system's driver by name. **Recommendation:** use the ordinary path.

## Plan

1. **Look at the ISO** (needs the user's OK for the download: 1.4 GB). Settle A1
   to A4 from its squashfs, without installing.
2. **Bootstrap:** `testvm/realworld/vitruvian-bootstrap.sh` and its `-qemu.sh`
   rehearsal, taking `SERIAL ISO KEYS_DIR HOSTNAME` as sparky-bootstrap.sh does.
   Run the ISO's own helper with a pinned plan if it works without the desktop.
   It refuses to run without `/etc/vos/live`, which the live root has. That is
   closer to the real installer than a rewrite.
3. **Rehearse in QEMU** under UEFI: install, start, adopt. Check the desktop too:
   `janus.service` running and `/dev/nexus` there.
4. **bko-holt:** the row or the comment, and `holt/src/scenarios/vitruvian.rs`.
5. **HoltTest1**, with the fsmeta/judge comparison, including `user.beos.*` on
   `/home`, `/system` and a file with an icon. Then the user's approval.
6. **BackShot1** on a testbed, only after the user names it and says yes.

## Unverified assumptions

| # | Assumption | How to settle it |
|---|---|---|
| A1 | The trixie ISO's `/etc/os-release` is Debian 13's own. The source has nothing that writes another, and `repo.v-os.dev` lists no `base-files`. But later source says "Ours says ID=vitruvian". A file inside a `.deb` wasn't looked at. | the ISO |
| A2 | The kernel is Debian's 6.12 `amd64`, not `rt-amd64`. | the ISO |
| A3 | `efibootmgr` isn't on the ISO, so a default install has no boot entry. | the ISO, then the rehearsal's NVRAM |
| A4 | The ISO's helper is the tag's, byte for byte. | the ISO |
| A5 | The helper runs from a script, without the desktop. | rehearsal |
| A6 | `grub-install` works in the restored system with only the `-bin` packages. | HoltTest1 |
| A7 | `update-grub` in the chroot writes 15_vos's entries with the right root. It calls `findmnt` on `/`. | HoltTest1, on ext4 and on Btrfs |
| A8 | Nothing the desktop needs depends on inode numbers. Only the indexes were checked. | the restored desktop |
| A9 | The desktop starts in QEMU with a virtual graphics card. | rehearsal |

## After 0.7.0

`master` has changed the installer a good deal since: a separate home partition,
"Upgrade, keep data", a menu of other operating systems, Btrfs compression, an
external XFS log, and new contents in `installed-by-vos`. A bootstrap for 0.7.0
won't fit the next release unread. The default layout must be checked again then.

## Decisions for the user

1. **Release:** pin 0.7.0 trixie amd64 now (recommended), or wait for the next
   release, whose installer will differ.
2. **Layout:** the installer's default, ext4 with a swap partition (recommended).
   Btrfs can follow as a second case.
3. **No encryption:** the installer offers none, so the BackShot1 run would be on
   an unencrypted disk, as antiX's was.
4. **GRUB:** the ordinary `grub-install` and `update-grub` path (recommended), or
   keep the restored files.
