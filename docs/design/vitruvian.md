# VitruvianOS 0.7.0 (V\OS): research and design

2026-12-27, branch `os/vitruvian` (docs/os-branches.md).

**Gate state (2026-12-27):** the bootstrap's QEMU rehearsal passed, and
HoltTest1 restored the system to one that starts and gives its desktop
("HoltTest1: run vos1"). Only GRUB's files and what follows from them differ.
**The user approved that output on 2026-12-27.** No real machine has been used.

VitruvianOS is Debian with a desktop and API from BeOS and Haiku. It has
Debian's kernel, systemd, apt, initramfs-tools and GRUB. Its own part is the
`vos` packages under `/system` and a set of DKMS kernel modules, Nexus. It is
not Haiku: BackOtter's Haiku image has nothing to do with it.

## In short

- 0.7.0 comes in two bases: Debian 13 (`trixie`) and Debian testing
  (`testing`). This doc is about the `trixie` amd64 ISO.
- The ISO's `/etc/os-release` is Debian 13's own, so bko-holt already takes the
  system as Debian 13, as it does antiX. Later source expects `ID=vitruvian`,
  which bko-holt refuses today.
- The installer's default is GPT, a BIOS boot partition, a 512 MiB ESP, an ext4
  root holding `/boot`, and a swap partition as big as the RAM. It has no
  encryption.
- The boot loader is unusual: one GRUB image made by `grub-mkstandalone`, with
  no shim, normally with no firmware boot entry. The firmware starts the copy at
  `EFI/BOOT/BOOTX64.EFI`.
- Files carry many `user.beos.*` extended attributes, and the desktop depends
  on them. The restore comparison must cover them.
- Reading bko-holt's code, its Debian path seems to cover the default layout
  with no new restore step. HoltTest1 showed that it does.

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

## What the ISO holds

Read on Bigfoot on 2026-12-27 with `unsquashfs`, without starting it. The ISO is
at `bigfoot:~/backotter-work/vitruvian-iso/`; its size and sha256 are the ones
above.

- `/live/filesystem.squashfs`: 1272987648 bytes, zstd, about 3.0 GB unpacked.
- `/usr/lib/os-release` is Debian's: `ID=debian`, `VERSION_ID="13"`,
  `DEBIAN_VERSION_FULL=13.8`. There is no `/etc/lsb-release`. What tells
  V\OS apart is the package `vos` and the folders `/system` and `/etc/vos`.
- One kernel, `6.12.121+deb13-amd64`, Debian's ordinary one (not `rt`), with the
  three Nexus modules in `updates/dkms`.
- `initramfs-tools` 0.148.4, `systemd` 257.13, `e2fsprogs` 1.47.2.
- GRUB 2.12-9+deb13u4: `grub-common`, `grub2-common`, `grub-pc-bin`, and the
  `-bin` and `-unsigned` packages for amd64 and ia32 EFI. There is no
  `grub-efi-amd64`, `grub-pc`, shim, `efibootmgr` or os-prober.
- apt's V\OS source names the suite `stable-nightly`.
- The installer's files are the tag's, byte for byte. A bootstrap pins these:

  | File | sha256 |
  |---|---|
  | `/usr/libexec/vos-install-helper` | `c3b87358c0809b0cd3bd9fa5db1ceddcdda8a2477dee5a60fdc738be410a3b27` |
  | `/usr/libexec/vos-partition-lib.sh` | `7b822dcd2796e2b8a3b903ce85e57610de1f01d4203bee25aec394807b465dfc` |
  | `/usr/libexec/vos-firstboot-commit` | `0e9c8bf45907d23a898111d9b154c2cffe4b4bb86cc92cdcde67f5aae1dccb67` |
  | `/usr/share/vos/installer/excludes.list` | `3f8d934798f20f5a19b23d25265e58e4763d5181afbb716a68d442d0203d724c` |
  | `/usr/share/vos/grub/grub` | `528a3626f8f27df479023a16fb7415287a2b9c6afa634a548df2e85e273c9333` |
  | `/etc/grub.d/15_vos` | `eb7559cd5c6ffe334d8c3949e33f76b9376eda875441e70319bfd40700333008` |

- 327 files and folders have `user.beos.*` attributes. No file has another kind
  that an ordinary user can read (`security.*` wasn't looked at).
- 10 files have hard links, which the installer's copy makes separate files.

## The system

- **Base:** `debootstrap` of Debian `trixie` or `testing`, with contrib,
  non-free and non-free-firmware (`build/scripts/lib/chroot.sh`).
- **Kernel:** Debian's `linux-image-amd64`. The README says amd64 ships
  PREEMPT_RT, but this ISO doesn't.
- **Kernel modules:** `nexus-dkms` builds `nexus`, `area` and
  `nexus_node_monitor` for each kernel. Without them the desktop doesn't start.
- **Initramfs:** initramfs-tools, with a hook of its own (`vos-fsck`) that
  picks the root's fsck by the type in `/etc/fstab`.
- **Secure Boot:** must be off, since GRUB is unsigned and there is no shim.
- **apt:** Debian's mirrors and `repo.v-os.dev`. On 2026-12-27 that repository
  had only `stable-nightly` and `testing-nightly`, described as "unvetted CI
  output"; its `trixie` and `testing` suites gave 404. So an `apt upgrade`
  moves a 0.7.0 system to nightly packages: the ISO names `stable-nightly`. The
  bootstrap must install from the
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

The bootstrap runs the ISO's own helper, after checking its files' sums, so it
replays none of this.

1. **Partition and format** with `sfdisk`, by the plan. Each partition is
   appended and wiped with `wipefs`.
2. **Copy** the live root with `rsync -aAX` and
   `/usr/share/vos/installer/excludes.list`. There is no `-H`, so hard links
   become separate files.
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
  "Vitruvian (Safe Mode)", "Vitruvian (Recovery)", "Vitruvian (SSH Debug)" and
  the firmware settings. The
  first kernel update replaces that file with `update-grub`'s, which adds the
  Safe Mode and Recovery entries from `/etc/grub.d/15_vos`.
- `grub-mkstandalone` makes `EFI/Vitruvian/grubx64.efi`. The menu inside it finds
  the root by UUID and reads the root's `/boot/grub/grub.cfg`. A full copy of the
  installer's menu follows, for when that fails.
- The same file is copied to `EFI/BOOT/BOOTX64.EFI`, if nothing was there.
  `EFI/Vitruvian/installed-by-vos` is an empty marker.
- With the firmware entry ticked, the helper also runs `grub-install
  --bootloader-id=Vitruvian --recheck` from the live system, without
  `--boot-directory` and with its errors hidden. The ISO has no `efibootmgr`, so
  this can't make the entry, and the install goes on. **The rehearsal
  should leave it unticked, as the default is.**
- Under BIOS: `grub-install --target=i386-pc` to the disk, with no `grub-pc`
  package and so no debconf answer.

### Quirks of the installer, kept as they are

- The helper works with `umask 077`, so `/etc/hostname`, `/etc/default/keyboard`
  and `/boot/grub/grub.cfg` are readable by root only (seen). A restore must keep
  those modes, though `update-grub` writes `grub.cfg` anew.
- "Keep SSH enabled" doesn't enable SSH. It only stops the helper from disabling
  it, and the image already has it disabled.
- The image ships `/etc/ssh/sshd_config.d/debug.conf`, which allows root and
  password logins. The bootstrap's own drop-in makes root's login key-only.
- `/etc/resolv.conf` names 127.0.0.53, but the image has no systemd-resolved.
- At boot only `janus.service` runs of the desktop's units. It starts
  `app_server`, Tracker and Deskbar when a person logs in.

## What is special for a backup

1. **Extended attributes.** Nexus keeps BeOS attributes as ordinary
   `user.beos.*` attributes (`nexus_xattr.h`): file types, icons, application
   signatures, folder names, hidden flags. They are on files, on folders and on
   `/home` and `/system` themselves. If they are lost, the files are all there
   but the desktop is damaged. The wiki says `user.<name>` with a separate
   `.type`; the code disagrees, and is right.
2. **Their size.** ext4 without `ea_inode` holds about 4 KiB of attributes per
   file beside what fits in the inode; XFS and Btrfs hold more. The ISO already
   reaches that limit: by ext4's layout, `/system/servers/app_server` needs 4104
   bytes, 8 more than one 4096-byte block, so one small attribute must go in the
   inode. `/system/preferences/Locale` needs exactly 4096. The installer's 256-byte
   inodes have the room, and bko-holt keeps the inode size. HoltTest1 must check
   both files by name. Restoring an XFS
   or Btrfs system with `--reformat /=ext4` could therefore run out of room for a
   file's attributes, if a program has written bigger ones.
3. **Attribute indexes.** `/system/indexes/<file system UUID>/` holds marker
   files with attributes. They name no inode numbers. They need the restored
   file system to keep its UUID, which bko-holt does.
4. **Attributes written at boot.** `vos-attrs-sync` can write attributes again
   when a package's list has changed. Compare the restored files before their
   first boot.
5. **DKMS modules** are ordinary files under `/lib/modules/<kernel>/updates`.
   The restore keeps the kernel, so nothing needs building.

## bko-holt

Read in `holt/src` at `aee2baf97`. Its plans are tested in
`holt/src/scenarios/vitruvian.rs`, a restore in HoltTest1.

### Recognising the system

| os-release | What bko-holt does today | What we would do |
|---|---|---|
| Debian 13's own (the 0.7.0 trixie ISO) | takes it as Debian 13 | as for antiX: no row, a comment on the Debian 13 row, a scenario |
| `ID=vitruvian` (later source expects it; not in 0.7.0) | refuses it | a `SUPPORTED` row, and `vitruvian` in `DEBIAN_GRUB_IDS` and any other Debian list |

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

## Rehearsal (QEMU, on a KVM host)

`testvm/realworld/vitruvian-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME` runs the
ISO's own helper with the plan, options and account settings that the Installer
program sends by default. It runs in a chroot of the ISO's live system, with a
mount and a process namespace of its own, because `udevadm settle` doesn't wait
in a plain chroot. Nothing of the helper is changed or replayed. The script then
adds root's SSH key, the fixed host key and an enabled `ssh.service`.

Run it on Chopin from a `~/backotter-work/vitruvian-wt` copy of this branch:

```
cd /mnt/bko-ram && WEAR_TAG=vitruvian:rehearse DISK_DIR=/bkoscratch/vitruvian-wt \
  ~/backotter-work/cmp-run.sh --reserve 6 12 ~/backotter-work/vitruvian-wt/testvm/realworld/vitruvian-bootstrap-qemu.sh \
  /bkoscratch/rebuild-inputs/kubuntu2604-rescue/rescue-test.img \
  /bkoscratch/rebuild-inputs/vitruvian070/vos-0.7.0-trixie-amd64-uefi.iso /mnt/bko-ram/vitruvian-wt
```

The installed disk's image is 3.7 GB. Delete both directories on a pass.

**Result, 2026-12-27, at 502c2fa50: PASS, 72 checks.** The logs and screenshots
are in `bigfoot:~/backotter-work/vitruvian-iso/rehearsal-2026-12-27/`.

1. **rescue:** the script refused the USB drive, an unknown serial and a mounted
   disk, and left the disks unchanged. Then it installed. Nothing stayed mounted.
   Every `user.beos.*` attribute it compared was there. There was no new firmware
   entry.
2. **vitruvian:** with an empty variable store, the firmware started the disk by
   `EFI/BOOT/BOOTX64.EFI`. The layout, fstab, swap, resume settings, modules and
   `/dev/nexus` were as described above, and no unit had failed. `bs1-adopt` ran
   twice; the second run changed nothing. A typed login gave the desktop, with
   icons.
3. **rescue2:** the stick started again and found the disk unchanged and its root
   file system clean.

An earlier run the same day (a4644930b) installed too, but stopped at a check of
ours that could never pass.

**Known gap:** the script doesn't detect a Btrfs file system or a stopped md array
that covers both the named disk and another one. sparky-bootstrap.sh has the same
gap.

## The private guest vitruvian070

`testvm/make-vitruvian.sh vitruvian070 ISO TEST_IMG OUT_DIR` builds a guest for
HoltTest1. It is private: not registered, and not in the vm-store. ht1.sh reads it
through `HT_GUEST_DIR=OUT_DIR`. **Status (2026-12-27):** the first build installed,
but its check boot failed ("No saved firmware variables", below). It has not been
built again since the fix.

The install is the bootstrap's own, through the rehearsal's `VITRUVIAN_GUEST`
mode, with the rehearsal's checks at the rescue boot and the first boot. The disk
is a virtio one of the same size, and the firmware is OVMF without Secure Boot.
BackShot1's bs1-adopt is not run.

**What differs from a person's install:**

1. What the bootstrap adds: root's SSH key, a drop-in that lets root log in by key
   only, a host key made by the rehearsal, and an enabled `ssh.service`. Its header
   also lists the small differences that come from running without the live desktop.
2. Root and `tester` have one password. The installer locks root.
3. In `/boot/grub/grub.cfg`, the linux line of the first entry ends with
   `console=tty0 console=ttyS0,115200n8`. The rest of the file is as the installer
   wrote it, with its mode.
4. A new file, `/etc/default/grub.d/99-bko-test-guest.cfg`, has the same two words
   for `update-grub`. It has no effect until the restore runs `update-grub`. Then
   the restored system has the serial console too.

`update-grub` is not run on the source, because it would replace the installer's
menu. So the comparison shows what the restore changes for a real user ("What the
restore would change").

**No saved firmware variables.** V\OS's installer makes no firmware boot entry, so
the guest has no `uefi-vars.fd`. `vm-run` and ht1.sh then give each boot of the
source and of the restored disk a fresh variable store, with no Secure Boot keys.
The firmware starts `EFI/BOOT/BOOTX64.EFI`.

The first build (2026-12-27, Chopin) did keep the store from the install's first
boot, and its check boot ended in the UEFI shell. The same disk was then started
twice with `vm-run --snapshot`:

| Variable store | Result |
|---|---|
| The saved `uefi-vars.fd` | `Shell>` on the serial port; no SSH after 120 s |
| A blank `OVMF_VARS_4M.fd` | SSH after 10 s |

So the saved store was the cause. The probable reason, not looked into: its
automatic entries name the disk by the PCI address it had in the rehearsal's VM,
and `vm-run` puts the disk at another address.

**No login prompt on the serial port.** The image masks
`serial-getty@ttyS0.service` (read in the ISO), and the guest keeps that. HoltTest1
logs in by SSH, so it needs none. The builder's check boot writes a line to
`/dev/console` and looks for it on the serial port.

## HoltTest1: run vos1 (2026-12-27, Chopin)

`bko-holt` 0.2.6 built from `7af553010`, the guest from `0e76d9591`. The records
and screenshots are in
`bigfoot:~/backotter-work/vitruvian-iso/holttest-vos1/`.

HoltTest1's own verdict is FAIL (2), for the differences below. Every step of the
backup and restore passed. The restored disk started by itself from blank
firmware variables, no unit failed, and fstab and the swap were right.

**Files:** about 80600 compared.

- 4 differences, all in two files: the contents and times of
  `EFI/Vitruvian/grubx64.efi` and `EFI/BOOT/BOOTX64.EFI`.
- 337 more that HoltTest1 puts down to the boot stage: 330 under `/boot/grub`,
  the initramfs, and load's log.
- All 1546 `user.beos.*` attributes on 332 files are equal, names and values,
  those of `app_server` and `Locale` included. The modes of `/boot/grub` and
  `grub.cfg` are kept.

**The machine:** 36 of 577 fields differ, all from the new GRUB image and menu:

| | Source | Restored |
|---|---|---|
| First menu entry | `Vitruvian` | `Vitruvian GNU/Linux, with Linux 6.12.121+deb13-amd64` |
| Safe Mode, Recovery, SSH Debug | there | there, with the right root |
| Kernel words gone | `resume=UUID=<swap>` | |
| Kernel words new | | `ro` (before `rw`), `loglevel=3`, `systemd.show_status=0`, `rd.udev.log_priority=3` |
| `/boot/grub/x86_64-efi` | not there | there |

The initramfs still has its resume setting. Waking from hibernation wasn't tested.

**The desktop:** a typed login gave Tracker and Deskbar on the source and on the
restored disk alike. For this, tester's password was changed in throwaway copies of
both disks, because the typing tool can't type the guest's.

## An ESP shared with a real Debian

Fixed on 2026-12-27, at the user's request. **The restore output is approved**: the
user approved the fix on condition that the comparison below passed, and it did.

**The fault:** with `EFI/debian` on the ESP too, bko-holt's plan ran `grub-install
--bootloader-id=debian`. It would have written V\OS's GRUB over the other
system's, and left `EFI/Vitruvian` and the fallback with the old images. The
cause: V\OS's os-release says `ID=debian`, and load took the directory with that
name, or the one a boot entry of Debian's named, for V\OS's own.

**The rule now:** if the source is V\OS, `EFI/Vitruvian` is its own directory, there
or not, and every other one may be another system's. Neither the os-release ID nor a
boot entry changes that.

| | What load does |
|---|---|
| `grub-install` | `--bootloader-id=Vitruvian`, whatever else is on the ESP |
| `EFI/BOOT/BOOTX64.EFI` | renewed only if it was a copy of V\OS's GRUB; else left as restored |
| Debian's boot entry | made again as it was, for Debian's shim |
| V\OS's boot entry, if there was one | made again as it was |
| Debian's entry is first in the boot order, or no entry starts anything and the fallback is Debian's; and Debian's menu is on a file system that isn't restored | V\OS's entry is made first, a new one if it had none. For an entry this is the rule for every system beside another (docs/design/sparky.md); for the fallback it is V\OS's alone. |

The user asked for the fault to be fixed. The rules above, and what the plan says
below, are the fix's own.

**When the restored machine may not start V\OS**, the plan has a WARNING with the
`efibootmgr` command that makes an entry. It says to run that command in the rescue
system, because V\OS is installed without `efibootmgr`, and gives the ESP's PARTUUID,
because disk names can change. The first loader in the boot order decides, because a
GRUB without its menu stops there. The WARNING comes in these cases:

- The first loader is Debian's, and its menu may not be in the backup, or `--reformat`
  makes its file system again. With `--no-nvram` too, because the firmware may still
  have the source's entries.
- `--reformat` changes the file system GRUB reads, and the first loader may be an old
  GRUB of V\OS's own (`EFI/vos`, or `EFI/Vitruvian` on another ESP).
- No entry starts V\OS's GRUB, the fallback isn't written with it, and what started
  the source doesn't come back as it was. That can be an entry, or the fallback if no
  entry starts anything.

If the source's own start comes back, but the dump doesn't say whose the loader is, or
where its menu is under `--reformat`, the plan has a plain note instead.

**A loader of the user's own** (such as `EFI/vos`, with a boot entry): GRUB still goes to
`EFI/Vitruvian`, and `EFI/vos` is left as restored, so it goes stale if it was V\OS's. The
plan says that it "may be another system's".

**`--reformat` beside Debian's fallback** isn't refused for V\OS, and the plan doesn't
advise `--removable`, which would write over Debian's loader.

**How load knows V\OS:** `ID=debian`, and "Vitruvian" (in any case) as the first word of
`GRUB_DISTRIBUTOR` in the source's own `/etc/default/grub`, which the dump records
already. The ESP doesn't say it, because a real Debian on the same ESP sees the same
files. If a user has changed that name, load can't tell V\OS from Debian and does what
it did before. The plan then has a WARNING, if the name is a fixed text other than
Debian's, MX's or antiX's, both `EFI/debian` and `EFI/Vitruvian` have a GRUB, and
GRUB isn't written to `EFI/Vitruvian` already.

### The comparison (HoltTest1, 2026-12-27, Chopin)

Two copies of the guest vitruvian070 had Debian's signed shim and GRUB put in
`EFI/debian`. On A, the fallback was V\OS's and there was no boot entry. On B, Debian's
entry came first and the fallback was Debian's shim. Each was restored with the
`bko-holt` from before the fix (runs vsh1a, vsh1b) and with the fix (`bc8fae459`: vsh3a,
vsh3b). The later `95aef8d7b` changes only notes and WARNINGs.

| File on the ESP | A, before | A, fixed | B, before | B, fixed |
|---|---|---|---|---|
| `EFI/debian/grubx64.efi` | **overwritten** | unchanged | **overwritten** | unchanged |
| the rest of `EFI/debian` | unchanged | unchanged | unchanged | unchanged |
| `EFI/Vitruvian/grubx64.efi` | left old | renewed | left old | renewed |
| the fallback | left old | renewed | unchanged | unchanged |

Both restored disks started by themselves, B through Debian's boot entry as its source
did. A's dump differs from its source's in the 36 fields approved for vos1, and in no
other. B's differs in the same ones, and the list of evidence for the boot loader moves
down one line (37 fields). HoltTest1 says FAIL (2), as for vos1, because it counts
GRUB's renewed files.

There was no complete Debian on the disks, so this shows that Debian's files and entry
are kept, not that a whole Debian starts afterwards. Making a new entry for V\OS
(the table's last row) has unit tests only.

### Known limits

- If the ESP wasn't mounted when the dump was made, the dump has no list of its
  files. Load can't tell then whose the fallback is.
- A real Debian that was started by V\OS's boot entry gets its GRUB written to
  `EFI/Vitruvian`. The installer makes no such entry by default.
- If `EFI/Vitruvian` is only on a second ESP, GRUB goes to a new `EFI/Vitruvian` on the
  one at `/boot/efi`. The old one is left as restored. If the source has an entry for
  the old one, and Debian's menu is known to be gone, load makes that entry first, not
  a new one. With `--reformat` the plan then has a WARNING.
- MX and antiX have `ID=debian` too, and had the same fault. Their fix is of
  2026-12-28 (docs/design/mx.md, "An ESP shared with a real Debian").
- Some notes and WARNINGs can be missing or wrong; the commands aren't affected. There
  is no WARNING if the first entry starts a loader on another disk's ESP that wasn't
  mounted at the dump. Under `--reformat` the WARNING can give V\OS's old GRUB as the
  reason, though the entry's path is Windows's or Debian's. If the dump has no ESP at
  all, a note may be untrue. With `--no-nvram` there is an unneeded WARNING if an entry
  for the fallback file started the source.

## Real run: BackShot1 on g3 (2026-12-27)

The user named g3. Its disk TTSMA259LX00914 was erased, V\OS installed by
`vitruvian-bootstrap.sh`, backed up to the store on Bigfoot, and restored to the same
disk with `bko-holt` `bc8fae459` (run debian-13-20261227-171420, one round, I and R).
**PASS.**

- The installed and the restored system each started by themselves from the fallback
  loader, with no failed units, and with nexus's modules and janus running.
- Before the first start, the strict comparison found no differences. After it,
  80,614 files were compared, with nothing unexpected.
- The layout dump differs in 32 of 491 fields, all of the kinds approved for vos1:
  GRUB's menu and the kernel's words. `resume=` is no longer among those words; the
  initramfs has `RESUME=`. Hibernation wasn't tried. Since 2026-12-28, when a layout
  difference became a failed check, `bs1-layout` allows these by a rule of their own
  (`vitruvian_menu`): with it both this run and vos1 have no differences.
- **Not tested:** the desktop, since g3 shows no monitor on either HDMI port. The
  restored desktop did work in QEMU (vos1).
- The first try stopped before it erased anything: the stick's sshd shut the
  controller out for a while after logins as root. That is the driver's fault, not
  V\OS's (branch `fix/bs1-ssh-lockout`).

The row is `bs-vitruvian` in `testvm/realworld/backshot1/bs1-all/rows.json`.

## The gate

All of docs/os-branches.md's points are met. Each `holt/src` change had a separate review; the last one,
`d77469b59` (two WARNINGs that the review of `95aef8d7b` asked for), was read by the session.

## Unverified assumptions

A1 to A4 (os-release, the kernel, no `efibootmgr`, the helper being the tag's)
were settled by the ISO on 2026-12-27, and A5 and A9 (the helper runs without
the desktop; the desktop starts in QEMU) by the rehearsal. HoltTest1 settled A6
(`grub-install` works with only the `-bin` packages). All seven held.

| # | Assumption | How to settle it |
|---|---|---|
| A7 | On Btrfs too, `update-grub` in the chroot writes 15_vos's entries with the right root. On ext4 it does (vos1). | HoltTest1 on Btrfs, if we support it |
| A8 | Nothing the desktop needs depends on inode numbers. The restored desktop starts and shows its icons; searches by attribute weren't tried. | a query on the restored desktop |

## After 0.7.0

`master` has changed the installer a good deal since: a separate home partition,
"Upgrade, keep data", a menu of other operating systems, Btrfs compression, an
external XFS log, and new contents in `installed-by-vos`. A bootstrap for 0.7.0
won't fit the next release unread. The default layout must be checked again then.

## Decisions

The user chose "Build and rehearse" on 2026-12-27, with these as recommended:
0.7.0 trixie amd64; the default ext4 layout, Btrfs perhaps later; no encryption,
since the installer offers none.

The user approved the restore output of HoltTest1 run vos1 on 2026-12-27: GRUB's
ordinary images, menu and kernel words in place of the installer's. The same day
the user approved the shared-ESP fix, once its comparison passed.
