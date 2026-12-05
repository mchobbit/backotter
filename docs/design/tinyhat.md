# Tiny Hat support

**Status: approved by the user 2026-12-04, every recommendation (decisions
1-9, the download of decision 9 included). The user said to proceed on Mon
2026-12-07 at 06:00 (scheduled task `tinyhat-build-20261207`): TH1-TH8, then
TH9. Nothing is built yet.**

Asked for by the user: add Tiny Hat (https://roboticoverlords.org/tinyhat/) to
bko-holt, both archivers' tests and the QEMU lanes, as PCLinuxOS, Mageia and
KDE Linux were (docs/design/pclinuxos.md, mageia.md, kde-linux.md). Its
closest relative here is Ubuntu Core (docs/design/ubuntu-core.md,
`holt/src/snapcore.rs`): `/` is an image, and the system is the files on a
few partitions found by label.

**Conventions.**

- est. marks an estimate.
- **Verified** marks a fact read in a primary source, named.
- *Inferred* marks a conclusion no source states.
- *Check* marks what only the image or a booted guest can settle. TH1 settles
  each before code depends on it.

**Sources, read 2026-12-04.**

- The home page, and the release page and notes of 1.0.2 to 1.0.8
  (https://github.com/xyproto/tinyhat/releases).
- The repository, https://github.com/xyproto/tinyhat, BSD-3: a shallow clone
  of `main` at f06bad2 (2026-12-04) and tag `v1.0.8` (39b10bf). Nothing in it was run.
  Paths below are the repository's **at v1.0.8**; `main:` says otherwise.
- `SHA256SUMS` and `SHA256SUMS.asc` of 1.0.8.
- Arch Linux's keyring repository (gitlab.archlinux.org, the file listing).
- **No image has been downloaded or booted.**
- Code references are to local `main` at ef734ab5.

## Summary

Tiny Hat is a written image, not an installed system. A small disk has an MBR
table with three partitions: a 16 MiB FAT16 ESP, an XFS partition labelled
`TINYHAT` holding the kernel, the initramfs, GRUB's configuration and one
squashfs of the whole root, and an XFS partition labelled `THDATA` that the
initramfs makes on the first boot. `/` is an overlay: the squashfs below,
`THDATA/root-<squashfs time>/upper` above. Userland is Arch's (glibc, systemd,
pacman), mostly rebuilt by the project.

**What it gets:** the 64-bit image becomes a supported system for bko-holt and
both archivers, with one QEMU guest, `tinyhat64`, tested under BIOS and UEFI,
a SticTest1 entry, HoltTest1 **1Obscure** cells and the Test2 registrations.
The 32-bit image is restorable offline from the rescue image if decision 2
says so. Nothing for aarch64 and rpi4.

**What it brings that no supported system has:**

- **XFS too small for mkfs.xfs.** `TINYHAT` has a 4 MiB log and `THDATA` a
  16 MiB one (and `THDATA` may be 64 MiB in all). mkfs.xfs makes nothing under
  300 MiB (`load/kernelfs.rs:287`) and, *inferred*, no log under 64 MiB, unless
  three test variables are set, as upstream sets them (*check* on the image's
  xfsprogs 6.18). `mkfs_xfs()` (`load/commands.rs:3646`) passes the
  source's `-l size=`, so today's plan would then fail at format.
- **GRUB on BIOS with no grub-install and no core.img file.** The image's
  builder writes boot.img to the MBR and core.img to the sectors after it
  (`scripts/mbr.py`). Neither exists as a file on the system, so Guix's way
  (grub-bios-setup from restored files) doesn't apply. Their bytes have to be
  in the dump, as Ubuntu Core's are (`boot.snapcore.boot_areas`), but for the
  MBR gap instead of a BIOS Boot partition.
- **A root overlay whose upper and lower are both unmounted.** The initramfs
  detaches `/run/tinyhat/boot` and, on a stick, `/run/tinyhat/data`. Only
  `/persist` (THDATA) is mounted later, by a service.
- **An MBR disk id that the boot depends on** (0x7417a700).

**Cost:** est. 4.75 d, plus 0.5 d for decision 2's offline `tinyhat32`.

## Why

- The user asked for it.
- It is the first supported "stick" system whose state is an overlay upper
  beside a read-only image, the shape of several small live distributions.
- It closes the small-XFS gap for every source, not only this one.

**Against, said plainly:** the oldest release read here is 1.0.2 (2026-10-20),
1.0.8 is of 2026-11-26; it has one author, releases about weekly, renames its images
in 1.0.9 and rewrites its initramfs in C there. Expect to look again at each
release. All that a Tiny Hat user can't download again is on `THDATA`.

## What Tiny Hat is (as far as bko cares)

| | Tiny Hat 1.0.8 | Nearest supported system |
|---|---|---|
| Base | **Verified** (README.md, distro.toml). Arch Linux (x86_64), archlinux32 (i686) and Arch Linux ARM package recipes plus its own (`TINYBUILD`s in fish); 32-bit, and since 1.0.8 the 64-bit image, built from source | Arch |
| os-release | **Verified** (`config/etc/os-release`, `mkrootfs.sh` finalize). `ID=tinyhat`, `ID_LIKE=arch`, `BUILD_ID=rolling`, and `VERSION_ID=1.0.8` added at build. First shipped in 1.0.7. The same for every architecture | none |
| libc, init | **Verified.** glibc; systemd (`init=/usr/lib/systemd/systemd`), default `multi-user.target`, autologin of user `tinyhat` on tty1 | Arch |
| Packages | **Verified** (`mkrootfs.sh`, release notes). pacman with a local database (`mklocaldb.py`), repositories Arch's (64-bit) or archlinux32's, `SigLevel` with `TrustAll`, `NoExtract` for docs and locales, and `IgnorePkg` for every package Tiny Hat builds itself. `pkg` (experimental) takes Arch and Alpine packages. Upstream says installs don't always work | Arch |
| Kernel | **Verified** (`packages/linux-tinyhat`). 7.3.5-tinyhat64, from tinyconfig plus fragments. Built in: XFS (V5 only), squashfs (xz, zstd), overlayfs, vfat, ext4, AHCI, ATA_PIIX, NVMe, virtio-blk/scsi/pci. virtio-net is a module. The kernel package's `vmlinuz` is excluded from the root: **the kernel is only on `TINYHAT:/boot/vmlinuz`**, modules only in the squashfs | none |
| Initramfs | **Verified** (`mkinitramfs.sh`, `tinyhat-mountroot/main.go`). Prebuilt, no generator on the system: one static program as `/init`, with sfdisk, partx, wipefs, mkfs.xfs. In `main:` it is rewritten in C | AerynOS, KDE Linux (prebuilt) |
| Table | **Verified** (`mkdisk.sh`). MBR, id 0x7417a700. p1 start 2048, 16 MiB, type ef; p2 start 34816, type 83, bootable; p3 type 83, made at first boot on the rest of the disk if at least 64 MiB is free | Slackware (MBR) |
| p1 | **Verified** (`mkimg.sh`). FAT16, `mkfs.fat --invariant`. `EFI/BOOT/BOOTX64.EFI` (Fedora's shim 16.1), `mmx64.efi`, `grubx64.efi`, `BOOTIA32.EFI`, `TINY_HAT_SECURE_BOOT.cer`, `tinyhat/grubenv`. No fstab line mounts it | Ubuntu Core's seed |
| p2 | **Verified** (`mkdisk.sh`). XFS, label `TINYHAT`, UUID 7417a700-0000-4000-8000-000000007417 (**the same on every disk of every version**), crc=1, finobt=rmapbt=reflink=0, bigtime=1, 4 MiB log, content + 1/32 + 8 MiB. Holds `boot/{vmlinuz,initramfs.img,amd-ucode.img,intel-ucode.img,memdisk,freedos.img,memtest86+/,grub/}` and `tinyhat/root.sfs` | none |
| p3 | **Verified** (`main.go` makeData, `persist`). XFS, label `THDATA`, 16 MiB log, random UUID. Holds `root-<squashfs creation time>/{upper,work}`, and `home iwd timesync bluetooth pacman-gnupg dropbear state bootsplash`, which `tinyhat-persist.service` bind-mounts over `/home`, `/var/lib/iwd` and the rest; optional `timezone`, `vconsole.conf`, `shadow` | KDE Linux's `/etc` uppers |
| Boot | **Verified** (`mkimg.sh`, `config/grub*.cfg`). GRUB 2.14 with `search --label TINYHAT`, prefix `/boot/grub`, modules built in. BIOS: core.img in LBA 1 up. UEFI: removable path only, no NVRAM entry. Both from the same disk. GRUB **writes** `th_mode` to the ESP's grubenv at every boot | Guix, Ubuntu Core |
| Secure Boot | **Verified** (`mkimg.sh`, `mksbkey.sh`). shim (Microsoft-signed, Fedora's) → GRUB and kernel signed by the author's own key; its certificate is on the ESP to be enrolled by hand in MokManager. Enrolment is in the machine's NVRAM | AnduinOS (MOK) |
| Modes | **Verified** (grub.cfg). `tinyhat.persist=stick` (default: THDATA, on a removable disk or a disk with the id), `machine` (a removable boot disk: XFS file `tinyhat/config.img` on another system's partition; else THDATA), `none` (RAM). The `.iso` is always `none` | none |
| To RAM | **Verified.** With enough RAM and no hypervisor the squashfs is copied to RAM and `TINYHAT` is unmounted; in a VM it stays attached through a loop device | none |
| Install | **Verified** (README.md). `dd` of the `.img`, Raspberry Pi Imager, Rufus, or the `.ova`. **There is no installer.** A fixed disk works (`isTinyhatDisk`) | none |
| Update | **Verified:** no updater exists in the repository (no sysupdate, no script). `pacman -Syu` leaves Tiny Hat's own packages, kernel and squashfs alone. A new release is a new image written over the disk. If its THDATA is found, the squashfs time names a **new** `root-` directory, and `pacman-restore` reinstalls the packages the old upper's database had and then **deletes the old upper** (its other `/etc` edits are lost; home and the bind-mounted state stay). *Check* whether p3 survives a `dd` of a larger image: the MBR is overwritten and p2 may reach into it | none |
| sshd | **Verified.** dropbear 2026.94, not enabled by the preset, run with `-w` (no root login); host keys persist. nftables drops input; `/var/lib/tinyhat/firewall-ports` lists open ports. `scp` is dropbear's, no sftp server; rsync is there. `sudo` is doas | Alpine-like |
| Accounts | **Verified.** `tinyhat`/`tinyhat`, root locked, shell fish; bash is there. Host name `tinyhat`. No mDNS responder found (*check*) | none |

### Variants

| Variant | 1.0.8 | 1.0.9 (`main:` README) |
|---|---|---|
| x86_64 | `tinyhat64-1.0.8.img.gz` 710 191 095 B; `.iso`, `.ova` | `tinyhat-x86_64`, and `-x86_64_v3` (AVX2) |
| i686 | `tinyhat32-1.0.8.img.gz` 609 483 633 B (wants SSE, the home page says). `CONFIG_EFI=n`; its UEFI loader is BOOTIA32 only | `tinyhat-i686` (SSE2) and `-i486` |
| x32 | dropped ("for now") | a wish in TODO.md |
| aarch64 | in SHA256SUMS but **not released** for 1.0.8 (1.0.7 had it, "needs more testing"): UEFI, GRUB `BOOTAA64.EFI`, no MBR code, same p2/p3 | planned |
| rpi4 | the same; Pi firmware FAT as p1, no GRUB | planned |

### Signatures and reproducibility

- **Verified:** each release has `SHA256SUMS` and a detached
  `SHA256SUMS.asc`. 1.0.8's is made by RSA key
  **8A9BC5819C54FEB3DC2A9B48C32217F6F13FF192**. The images themselves aren't
  signed.
- That key is **not** the one in the repository's `tinyhat-keyring`
  (962855F072C7A01846405864FCF3C8CB5CF9C8D4), and github.com/xyproto.gpg
  serves no key. Both fingerprints are listed under `packager/arodseth` in
  Arch Linux's keyring, so the trust path is **archlinux-keyring**. The
  signature has **not** been checked yet ("No public key"); TH1 does it, with
  the key out of the archlinux-keyring package, and pins the image's SHA-256.
- The README claims bit-identical builds. Not checked, and bko doesn't
  depend on it.

## What works today, and what breaks

**restic-bko, rustic-bko:** *inferred* to run: a glibc 64-bit Arch userland
with a new kernel, writable overlay root. `SUPPORTED` already has
systems whose uppers hold whiteouts (char 0:0) and `trusted.overlay.*`
attributes, and both archivers keep them (vanillaos.md, V6). What is new is
that those are the **whole system's** changes. `trusted.overlay.origin` names
the lower by file handle; a stale one is ignored without `index` or
`nfs_export` (*check* the kernel's defaults: `OVERLAY_FS_INDEX`,
`OVERLAY_FS_REDIRECT_DIR`, `OVERLAY_FS_METACOPY`; with metacopy a stale
origin would matter).

**bko-holt dump:**

- `osrel.rs`: no row, `ID_LIKE` is ignored, so it refuses.
- `mounts.rs:100` drops overlay and squashfs, so there is no `/`, and the only
  layout mount is `/persist` with its binds. p1 and p2 would not be backed up.
- `boot.rs`: no generator is found, the loader reads as no GRUB package, and
  the kernel list looks in an empty `/boot`.
- `bootcode.rs` identifies boot.img, and finds core.img at LBA 1
  (`grub_core_lba`), but nothing keeps the bytes.

**bko-holt load:**

- Format fails on both XFS (see Summary).
- The boot stage wants a chroot with grub-install and an initramfs generator;
  there is no root to chroot into.
- `restored_marker()` (`other/mod.rs:335`) wants `etc/fstab`.
- **Right as it is:** the MBR id (`label-id`, `commands.rs:873`), types,
  bootable flag and starts; XFS UUID, label and features; FAT.

**The existing Linux rescue image restores it** (*inferred*): it has XFS, vfat
and sfdisk, its xfsprogs 6.18 takes the test variables, and nothing has to be
run from the restored system. No new image is needed; only a newer bko-holt
on it.

## The design

### One tree convention

| Path in the tree | Partition | Found by |
|---|---|---|
| `/run/tinyhat/boot` | p2 `TINYHAT` | label, on the disk with the id; the initramfs's own mount point |
| `/run/tinyhat/esp` | p1 | p1 of that disk (bko's name: the system mounts it nowhere) |
| `/persist` | p3 `THDATA` | label; `tinyhat-persist.service`'s own mount point |

The backup is those three, and nothing under `/`. `storage.backup_sources`
lists them with mount hints, as for Ubuntu Core and SteamOS. A live backup
mounts p1 and p2 read-only there (p2 is already mounted `ro` behind a loop
device in a VM, so only `ro` works); an offline one mounts all three. The
live upper is read through `/persist`, never through `/`.

### Detection

All of: MBR id 0x7417a700; p2 XFS labelled `TINYHAT`; `tinyhat/root.sfs` and
`boot/grub/arch.cfg` on it. Live, also `ID=tinyhat`. Offline, os-release is
read from the squashfs with `unsquashfs -cat` (as `snapcore.rs:457` does), and
the architecture from `arch.cfg` (`tinyhat_arch=x86_64|i686`).
A new `holt/src/tinyhat.rs` holds it, with `boot.tinyhat` in the report.

### dump

- **Row:** `("tinyhat", "1", "Tiny Hat 1")` (decision 4).
- **Refuses:** booted from the `.iso` (no writable disk); mode `machine` with a
  save file (its `config.img` belongs to another system's backup); no THDATA
  (mode `none`, or never booted); an aarch64 or rpi4 disk; more than one
  `TINYHAT` or `THDATA` found.
- **Records:** the squashfs's size, SHA-256 and creation time; the `root-*`
  directories and which is current; the grubenv's `th_mode` and `th_cmdline`;
  `arch.cfg`; the kernel's version; the MBR's 440 bytes and sectors 1-2047
  up to the last non-zero one, base64 with SHA-256 (`image_b64`,
  `other/mod.rs:427`; under 1 MiB). Packages come from the live pacman
  database; offline, from the squashfs and upper.
- **Warns:** `pacman` running (`db.lck`); a mounted `/persist` with under 5 %
  free; other mounted filesystems that aren't in the tree.

### load

- **Partition:** as today. The id is kept; **`--new-uuids` is refused** (the
  initramfs tests the id, and GRUB and it find the labels). p3 may shrink or
  grow under `--fit-largest`; p1 and p2 never. On a bigger disk without it,
  Tiny Hat itself grows p3 at first boot when 64 MiB or more is free
  (`persist` grow): a plan note says so.
- **Format:** `mkfs_xfs` runs as `env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs
  mkfs.xfs ...` **only** when the source's log is under 64 MiB or the
  filesystem under 300 MiB, for any source. `jsonout::program_of` already
  reads through `env`. FAT16 and the volume id as they were.
- **Mount, restore:** the three roots.
- **Boot stage** (`tinyhat_boot`), regenerating nothing:
  1. Checks `boot/vmlinuz`, `boot/initramfs.img`, `boot/grub/grub.cfg`,
     `tinyhat/root.sfs` (size and SHA-256 against the dump) and
     `EFI/BOOT/BOOTX64.EFI`.
  2. Writes the MBR's 440 bytes and the gap back, each checked against its
     SHA-256. `snapcore-boot-areas` is generalised for it; it must never
     touch bytes 440-511, and must refuse if p1 doesn't start at 2048 or the
     gap's bytes would reach it.
  3. No NVRAM entry (the source has none).
  4. Its log to `/persist/state/bko-holt/` (appears as `/var/lib/tinyhat`).
- **Marker:** `run/tinyhat/boot/tinyhat/root.sfs`.
- **Notes in the plan:** boot with the source's disk detached (every Tiny Hat
  disk has the same label, XFS UUID and id); Secure Boot needs the
  certificate enrolled on a new machine.
- `bootcode.rs` needs nothing but the gap reader; `osrel.rs` a row; `boot.rs`
  and `load/commands.rs` one dispatch arm each.

### The small image's free space

p2 has content/32 + 8 MiB spare (about 30 MiB) and one 690 MB file. XFS's
speculative preallocation and an archiver that writes out of order could meet
ENOSPC. *Check* in TH5 on a filesystem of the exact size. Fallback: keep p2
raw (decision 5).

## Guests

**`tinyhat64`**, from `tinyhat64-1.0.8.img.gz`, by
`testvm/make-tinyhat.sh FLAVOR IMG WORK_DIR`:

1. Check the pinned SHA-256; `gunzip` into an **8 GiB** qcow2.
2. Set `th_cmdline=console=ttyS0,115200` in the ESP's grubenv
   (`grub-editenv`, from the host). grub.cfg appends it to every entry, so no
   file of the image is changed. systemd's getty generator then gives a
   serial login (*check*).
3. First boot (UEFI): the initramfs makes THDATA. Power off.
4. Offline, on THDATA: the farm's key (`home/tinyhat/.ssh` and, in the upper,
   `/root/.ssh`), `multi-user.target.wants/dropbear.service`, a
   `dropbear.service.d/tinyhat.conf` without `-w`, `state/firewall-ports`
   with `22/tcp`. *Check* that dropbear takes a key for a locked root; else
   log in as `tinyhat` and use doas.
5. Second boot: over SSH, `pacman -Sy` and one small package (so the upper
   has a database change), delete one image file (a whiteout), replace one
   directory (an opaque one), a file in home, `/etc/bko-mark`. Reboot twice
   and check them, once under UEFI and once under SeaBIOS.

One guest covers both firmwares, since one disk boots both. Secure Boot is
off; a Secure Boot cell would need MokManager driven by keys and is left out.
RAM 2 GiB; est. 1.5 GiB of qcow2, so it fits every host. Inputs in
`/bkoscratch/rebuild-inputs/tinyhat/`.

**What "update the guest" means:** there are no updates of the system between
releases, so `vm-update` treats it as it does sculpt2610: refused by name with
a pointer. A release is a rebuild: `testvm/tinyhat-update --check` compares
the pinned version with the newest release (a read-only API call) and says
when to re-pin. The fingerprint is the version, the squashfs's SHA-256 and
the pacman list. `pacman -Syu` is **not** run: upstream warns that it breaks
things, and a snapshot of Arch's mirrors isn't Tiny Hat. (Decision 6.)

**Guest tools:** vm-mount a `tinyhat` mode (id and labels; vm-chroot refused,
or a composed overlay `--ro`); `compare.py`'s tree; `pkgset.sh`,
`fingerprint.py` kind `tinyhat`, guest rule `K-tinyhat` (kernel = `TINYHAT`'s,
modules in the squashfs match its version).

## Tests

**SticTest1 `tinyhat64`:** a scratch MBR disk like the image's: FAT16; a small
XFS with a 4 MiB log sized as upstream sizes it, holding one incompressible
file that leaves the same slack; an XFS with a 16 MiB log holding an upper
with a whiteout, an opaque directory, a redirect, every `trusted.overlay.*`
attribute, hard links, ACLs, capabilities, and a work directory with mode 0.
Both archivers, two hosts, 0 FAIL.

**HoltTest1, 1Obscure (decision 7):**

| Cell | Firmware | Must show |
|---|---|---|
| a | UEFI | Boots alone; SSH; `/etc/bko-mark`, the whiteout, the opaque directory, the package, the home file; `root-<time>` unchanged and **no second THDATA or new root- directory** |
| b | SeaBIOS | The same from the same restored disk; MBR code and gap byte-identical |
| c | UEFI, 12 GiB target | p3 grown by Tiny Hat at first boot, data intact |
| d | UEFI, 6 GiB target, `--fit-largest` | p3 shrunk, data intact |

judge.py holds p1 (but grubenv, which GRUB writes), p2 and THDATA byte for
byte before the boot; after it, the journal, `timesync`, dropbear's seed and
`state` churn are allowed (settled in TH6).

**Test2:** corpus `holt/tests/corpus/tinyhat64` (plan shows the `env` mkfs
lines, no grub-install, no chroot), `classes.json`, `holt/spec.json`,
`guest/spec.json`, `stic/manifests.json`, `limits.json`, `estimates.tsv`,
`ram-sizes.tsv`, re-blessed goldens, in the sibling sessions' batched pass.
Scenarios: the refusals above, `--new-uuids`, a p1 not at 2048, a changed
gap hash, a 64 MiB THDATA, and a big XFS whose plan must not gain `env`.
Golden plans of other guests with a small XFS /boot may change (*check*).

**BackShot1:** not proposed. A USB stick on the A100 would work, but tests
nothing QEMU doesn't (decision 8).

## The i686, aarch64 and rpi4 images

- **Our binaries:** 64-bit only. The 32-bit kernel can't run them.
- **Native i686 would need:** restic `GOARCH=386` (easy), rustic-bko and
  bko-holt for `i686-unknown-linux-musl` (a Rust target no build host has),
  an `arch.rs` row, 32-bit audits of the forks' FFI and sizes, and a gate
  lane; est. 1.5-2 d and permanent upkeep, for machines with 128-512 MB of
  RAM where rustic's index may not fit. Also, the rescue image is 64-bit, so
  a true 32-bit PC couldn't boot it. **Not worth it.**
- **Offline is nearly free:** the 32-bit disk has the same layout, so the
  64-bit rescue image on any 64-bit PC can back up and restore the stick or
  disk. It needs only `arch.cfg`'s `i686` accepted, BOOTIA32 checked instead
  of BOOTX64, and one guest booted under SeaBIOS (a 64-bit KVM runs it).
- **aarch64:** not released at 1.0.8. The farm's one ARM64 host could take it
  later. **rpi4:** no bko precedent for Pi firmware. Both out of scope.

## Pieces to build (ordered, est.)

| # | Piece | Effort |
|---|---|---|
| TH1 | Download (the user's OK first), key from archlinux-keyring, signature and SHA-256 checked, image read offline, every *check* above that needs it; `make-tinyhat.sh`, `rebuild-one.sh` line, guest on two hosts and in vm-store; facts recorded here | 0.75 d |
| TH2 | dump (High): row, `tinyhat.rs`, sources, gap bytes, refusals, redaction, scenarios | 0.9 d |
| TH3 | load (High): small-XFS `env`, boot areas generalised, `tinyhat_boot`, marker, `--new-uuids` refusal, notes, scenarios | 1.0 d |
| TH4 | Guest tools: vm-mount, compare.py, fingerprint, `K-tinyhat`, `tinyhat-update --check`, vm-update's refusal | 0.6 d |
| TH5 | SticTest1, both archivers, two hosts | 0.4 d |
| TH6 | HoltTest1 cells a-d, two hosts | 0.6 d |
| TH7 | Corpus, golden plan, Test2 registration | 0.35 d |
| TH8 | Docs, memory | 0.15 d |
| TH9 | *Optional, decision 2:* `tinyhat32` offline: guest, i686 arm, HoltTest1 cell b | 0.5 d |
| | *4.75 d without TH9* | |

TH2 and TH3 follow TH1. Code goes to High-effort agents. Every build and test
job is placed with `testvm/pick-host`, after `t2 batch status`, in RAM under a
`cmp-run.sh` reservation (TH1 est. `--reserve 6 2`). Each piece is committed
only when the user says to, and not pushed unasked.

## Risks

- **A moving target.** 1.0.9 is under way: new image names, the initramfs
  rewritten in C (the same labels, id and layout by its source, not compared
  line by line). TH1 re-reads it if it is out by then.
- **mkfs.xfs's test variables** are an undocumented escape. Upstream depends
  on the same one, and it applies only where a plain mkfs would refuse.
- **ENOSPC on p2** (above; fallback decision 5).
- **Two disks, one identity.** A rescue session with source and target both
  attached has two `TINYHAT` and, in XFS, a duplicate UUID that won't mount
  without `nouuid`. load mounts by device; vm-mount must too.
- **Writing MBR bytes.** Wrong bounds would damage p1 or the table; hence the
  refusals and their scenarios.
- **`TrustAll` pacman and an image from one author's machine.** The guest has
  no inbound service beyond the farm's SSH; the image is data to the hosts
  (read through nbd and unsquashfs, as other guests' are).

## Out of scope

Native 32-bit binaries; aarch64, rpi4, x32, i486; the `.iso` and `.ova`; mode
`machine`; Secure Boot enrolment; FreeDOS and memtest entries beyond keeping
their files; upgrading a Tiny Hat disk.

## Decisions for the user

1. **How much support.**
   - **Recommended:** full support for the 64-bit image, TH1-TH8.
   - Or files only: both archivers on `/persist` and SticTest1, no bko-holt;
     to restore, write a fresh image and restore THDATA (est. 1.5 d).
2. **The 32-bit image.**
   - **Recommended:** TH9, offline only, after TH8 passes.
   - Or nothing; or native i686 binaries (est. 1.5-2 d more; not recommended).
3. **The version.**
   - **Recommended:** build on 1.0.8 now, re-pin to 1.0.9 when it is out (a
     rebuild and a HoltTest1 run).
   - Or wait for 1.0.9 (no date is announced).
4. **The supported row.**
   - **Recommended:** `("tinyhat", "1", "Tiny Hat 1")`, with the layout
     checked by its markers, and 1.0.6 and older refused (no os-release of
     their own).
   - Or `"*"`.
5. **p2 as files or raw.**
   - **Recommended:** files, as every other system, with raw as the fallback
     if TH5 meets ENOSPC.
   - Or raw from the start: exact, but a new raw-partition source.
6. **Guest updates.**
   - **Recommended:** none between releases; rebuild on a release.
   - Or `pacman -Syu` in the upper at each round.
7. **Where it goes.**
   - **Recommended:** HoltTest1 1Obscure and so 1All, cells a-d.
   - Or a and b only.
8. **BackShot1.** **Recommended:** none.
9. **The download** (TH1), to
   `chopin:/bkoscratch/rebuild-inputs/tinyhat/`, from
   `https://github.com/xyproto/tinyhat/releases/download/v1.0.8/`:
   - `tinyhat64-1.0.8.img.gz`, 710 191 095 bytes (0.71 GB), SHA-256
     f0b4c4377357bee63a9db3cc2ccb5855e5da2d9136ac7dd08847db24e9213f69;
   - `SHA256SUMS` (1478 bytes) and `SHA256SUMS.asc` (833 bytes);
   - the signer's public key, 8A9BC581...F192, a few kB, from Arch Linux's
     keyring repository (gitlab.archlinux.org/archlinux/archlinux-keyring);
   - only with decision 2: `tinyhat32-1.0.8.img.gz`, 609 483 633 bytes
     (0.61 GB), SHA-256
     3accbaf73df1076fcc19480072d1b0dd9bbf2fefb0019eda06bd4392f475562e.
   - **Recommended:** yes to all, the 32-bit one when TH9 starts.

## Open questions

- Does dropbear accept a key for a locked root? (TH1)
- Overlay options in this kernel: index, redirect_dir, metacopy. (TH1)
- Does 1.0.9 keep the MBR id, labels and the fixed XFS UUID? (TH1 or re-pin)
- Does `dd` of a newer, larger image keep THDATA? (Not needed for support;
  worth a line in the docs.)
