# Tiny Hat support

**Status: approved by the user 2026-12-04, every recommendation (decisions
1-9). Built 2026-12-07 (scheduled task `tinyhat-build-20261207`): TH1-TH6 and
TH9 built and passing on chopin and cinqcent, TH8 done, TH7 handed to the
sibling sessions' batched Test2 pass (list below); the bko-holt dirty-log fix done. All uncommitted. Tiny Hat 1.0.9 was released 2026-12-07 00:45Z;
per decision 3 everything is on 1.0.8, re-pin next (both guests; 1.0.9
renames the images `tinyhat-x86_64`, `tinyhat-i686`).**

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
  mkfs.xfs ...` **only** when the source's log, internal or on a device of its
  own, is under 64 MiB or the filesystem under 300 MiB, for any source (its
  size as mkfs.xfs makes it: without a last allocation group under 16 MiB,
  which mkfs.xfs leaves out before it looks), and for one allocation group.
  `jsonout::program_of` already reads through `env`. FAT16 and the volume id
  as they were.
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

## What TH1 found

**Download and trust (2026-12-07, on Chopin, `/bkoscratch/rebuild-inputs/tinyhat/`).**

- The signer key was assembled from Arch Linux's keyring repository
  (`keyring/packager/arodseth/8A9BC5819C54FEB3DC2A9B48C32217F6F13FF192/`,
  keyringctl's one-packet-per-file layout: the primary key, the uid and its
  self-certification, both subkeys and their bindings; third-party
  certifications left out) into `arodseth-8A9BC581...F192.gpg`.
- `gpg --verify SHA256SUMS.asc SHA256SUMS` (a throwaway GNUPGHOME): **GOODSIG,
  VALIDSIG 8A9BC5819C54FEB3DC2A9B48C32217F6F13FF192**, made 2026-11-26.
- `SHA256SUMS` lists `tinyhat64-1.0.8.img.gz` as f0b4c437...3f69 and
  `tinyhat32-1.0.8.img.gz` as 3accbaf7...562e, the pinned values; the
  downloaded file (710 191 095 B) hashes to f0b4c437...3f69. **Pass.**
- `SHA256SUMS` also lists `tinyhat-aarch64-1.0.8.img.gz` and
  `tinyhat-rpi4-1.0.8.img.gz`; they were not fetched.
- **1.0.9 is out** (GitHub's latest release, `v1.0.9`, 2026-12-07 00:45Z).
  Decision 3: build on 1.0.8, re-pin after TH8. Nothing of 1.0.9 was fetched.

**The image, read offline** (a read-only loop device, unsquashfs; nothing run
from it).

- `tinyhat64-1.0.8.img` is 768 606 208 B. MBR, label-id **0x7417a700**; p1
  start 2048, 32 768 sectors, type ef; p2 start 34 816, 1 466 368 sectors
  (716 MiB), type 83, bootable, ending exactly at the image's end. **There is
  no p3 in the image**, as the spec says.
- MBR code: GRUB's boot.img (`eb63 90...`). The gap after the MBR holds
  core.img: the last non-zero sector of 1-2047 is **438** (about 219 KiB),
  well under the 1 MiB `image_b64` bound.
- p1: FAT, volume id `1234-ABCD` (from `--invariant`), PARTUUID
  `7417a700-01`. Files: `EFI/BOOT/{BOOTX64.EFI,BOOTIA32.EFI,mmx64.efi,grubx64.efi}`,
  `tinyhat/grubenv` (1024 B, empty), `TINY_HAT_SECURE_BOOT.cer`; 22 % used.
- p2: XFS label `TINYHAT`, UUID 7417a700-0000-4000-8000-000000007417,
  bsize 4096, 183 296 blocks (716 MiB), **log 1024 blocks (4 MiB)**, agcount 4,
  crc=1 finobt=0 sparse=1 rmapbt=0 reflink=0 bigtime=1 inobtcount=0 nrext64=0
  exchange=0 metadir=0. **97 % full: 25 MiB free.** Every file is owned by
  uid 1014 gid 984 (the builder's own ids, not root), every mtime
  2146-05-04 (a fixed time), and `boot/grub/grub.cfg` is 0640: a restore must
  keep those as they are.
- p2 holds `boot/{vmlinuz (5.4 MiB), initramfs.img, amd-ucode.img,
  intel-ucode.img, memdisk, freedos.img, memtest86+/memtest.bin,
  grub/{grub.cfg,arch.cfg,themes/}}` and `tinyhat/root.sfs` (682 459 136 B,
  SHA-256 46d84773...eb85e80, squashfs 4.0 xz with the x86 filter, created
  2026-11-25 21:58:18 UTC (`mkfs_time` 1795643898), 65 346 inodes, exportable). `arch.cfg` is the one line
  `set tinyhat_arch=x86_64`.
- grub.cfg: loads `th_mode th_cmdline` from `(disk,msdos1)/tinyhat/grubenv`
  and `save_env`s `th_mode` at each boot (as the spec says); appends
  `$th_cmdline` to every Linux entry. The safe-mode entry already has
  `console=$th_serial,115200`. In a VM the menu says "disk drive".
- os-release (from the squashfs): `ID=tinyhat`, `ID_LIKE=arch`,
  `VERSION_ID=1.0.8`, `BUILD_ID=rolling`. Kernel modules
  `usr/lib/modules/7.3.5-tinyhat64`. The squashfs's xfsprogs is **7.2.1**
  (the spec guessed 6.18); Chopin's own mkfs.xfs is 6.13.
- `/etc/fstab` is comments only. `/etc/shadow`: root `!*` (locked).
- dropbear: the unit runs `dropbear -F -P /run/dropbear.pid -R`, and
  `dropbear.service.d/tinyhat.conf` adds **`-w`** (no root login); not
  enabled. nftables drops input but `tcp_open`/`udp_open` sets
  (`tinyhat-firewall`).
- `/usr/lib/tinyhat/persist` (`tinyhat-persist.service`) *can* make THDATA:
  on a disk with the id, a type-ef p1 and 2 partitions, it appends p3 with
  sfdisk when 64 MiB or more is free, then `TEST_DIR=1 TEST_DEV=1
  QA_CHECK_FS=xfs mkfs.xfs -q -f -K -l size=16m -L THDATA` (**upstream's own
  use of the test variables, verified**). In the guest the initramfs had
  already made it at boot 1 (below), so this is the fallback. Its `grow`
  extends the last partition with `sfdisk -N` when 64 MiB or more follows it
  and leaves `/persist/.tinyhat-grow` for `xfs_growfs` on the next mount
  (cell c). It also copies `/persist/shadow` over `/etc/shadow` and
  `/persist/timezone`, `vconsole.conf` into `/etc`.
  `tinyhat-pacman-restore.service` runs only when `/run/tinyhat/persistroot`
  exists (*inferred*: the initramfs found THDATA and put the upper on it).
- pacman.conf: `IgnorePkg` lists some 400 packages (all of Tiny Hat's own and
  the base), `SigLevel = Required DatabaseOptional TrustAll`, plus a local
  `[compat]` repository at `file:///var/lib/tinyhat/compat`.

**The guest** (`testvm/make-tinyhat.sh`, `testvm/tinyhat/probe.sh`, a
`rebuild-one.sh` recipe and inputs line; built 2026-12-07 with `rebuild-on
build tinyhat64 --reserve 6 2` on chopin and cinqcent, 243 s and 245 s, both
exit 0; both check boots, UEFI and SeaBIOS from one disk, PASS: SSH as root,
`/etc/bko-mark`, the whiteout `/usr/share/licenses/dropbear/LICENSE`, the
opaque `/usr/share/licenses/zlib`, package `tree`, `/home/tinyhat/bko-home`,
`root-1795643898` THDATA's only root directory). Chopin's copy is in
`~/backotter-work/vms/tinyhat64` (snapshot `fresh-install`,
`--uefi --no-secure-boot --memory 2048`). **Not in vm-store yet:** `vm-store
publish` refuses it, Chopin's `/bkoscratch` having 191 GiB free against the
200 GiB floor; nothing was deleted to make room.

**Booted-guest facts (the open questions):**

- **dropbear takes a key for a locked root** (`!*`) once `-w` is dropped;
  doas isn't needed (`permit nopass :wheel`, tinyhat in wheel).
- **Overlay:** `index=N metacopy=N redirect_dir=N nfs_export=N xino_auto=N`
  (and not set in `/proc/config.gz`), so a stale `trusted.overlay.origin` is
  harmless. `/` is `overlay lowerdir=/run/tinyhat/lower,
  upperdir=/run/tinyhat/data/root-1795643898/upper,workdir=...`, all
  detached; the live upper is `/persist/root-1795643898/upper`
  (1795643898 = the squashfs's `mkfs_time`). `/run/tinyhat/persistroot` and
  `/run/tinyhat/bootdev` (`/dev/vda2`) name them. The upper holds whiteouts
  (char 0:0, mode 0), `trusted.overlay.opaque=y`, `origin`, `impure`, and
  its root `trusted.overlay.uuid`, mode 0555.
- **The initramfs makes THDATA at boot 1** (boot 1's own changes, e.g.
  `etc/machine-id`, were already in its upper); p3 start 1 501 184, the rest
  of the 8 GiB disk; XFS crc, finobt, rmapbt, reflink, nrext64, exchange,
  parent all 1, 16 MiB log.
- **Mounts:** `/persist` = p3 rw (noatime, lazytime) with its binds; p2 is
  mounted but detached (`/sys/fs/xfs` lists it), root.sfs behind a read-only
  autoclear loop. **New:** udev rule `90-tinyhat-automount.rules` mounts p1
  **read-write** at `/media/vda1` (uid 1000), and any other vfat/ext/xfs but
  TINYHAT and THDATA; a second `mount -o ro` of p1 fails. zram swap. The
  journal is volatile (`/run/log/journal`).
- **Serial:** `th_cmdline=console=ttyS0,115200` gives `serial-getty@ttyS0`;
  GRUB then adds `th_mode=stick` to the grubenv.
- **p2 changes at every boot although mounted ro:** the superblock and log
  blocks (515 of 183 296 4 KiB blocks, `[0]` and `[91652,92165]`); counters
  and data blocks unchanged, log CLEAN. Cause unproven. judge.py must allow
  those blocks after a boot, not before.
- **Churn between boots:** pacman-gnupg sockets, `upper/etc` and `upper/var`
  directory times, `lastlog2.db`, `random-seed`, the catalog database, `wtmp`,
  `var/tmp/systemd-private-*`, `work/work`; p1's grubenv. The dropbear host
  key is made once. **timesyncd never runs** (an ordering cycle through
  `tinyhat-hwclock` and the gpg-agent sockets; `tinyhat-nettime` sets the
  clock), so `timesync/` stays empty. `is-system-running` is `degraded` with
  no failed unit (unexplained).
- **mDNS:** none on the link (networkd's default `-mDNS`, no avahi); the
  guest is reached by the forwarded port, as every guest is.

## What TH2 built

bko-holt's dump for Tiny Hat, live and offline (`dump --disk`); uncommitted.

- **Files:** `holt/src/tinyhat.rs` (new: detection, `boot.tinyhat`, refusals,
  warnings, `live()`, `offline()`); `holt/src/scenarios/tinyhat.rs` (new, 7
  scenarios, each through `bugreport::check_plan`'s redaction round trip);
  `scenarios.rs`, `lib.rs` (the module, dump's refusal check, a guard that
  refuses 1.0.6 and older, which would otherwise pass as Arch), `report.rs`
  (live dump after Ubuntu Core; its sources replace `backup_sources`),
  `other/offline.rs` (`tinyhat_report()`; the generic `esp_image` and
  `boot_code.gap_b64` skipped, so the boot bytes have one source),
  `osrel.rs` (row `("tinyhat","1","Tiny Hat 1")`), `redact/tables.rs`
  (labels `tinyhat`, `thdata`, `thconfig`, host name `tinyhat`), `README.md`,
  `main.rs` (usage).
- **`boot.tinyhat`:** `live`, `disk`, `disk_id`, `mode`; `partitions` (roles
  esp, boot, data: device, number, partuuid, type, bootable, start and size,
  fstype, label, UUID, tree path); `grubenv{th_mode, th_cmdline}`; `esp`
  (read off the partition with `fatfs`, nothing mounted: volume id, label,
  BOOTX64/BOOTIA32, grubenv); `boot` (`squashfs{size, sha256, mkfs_time,
  created, inodes, ...}`, `arch_cfg`, `kernel{version}`, `files`, offline
  `os_release`); `data{current_root, expected_root, persistroot, roots[],
  pacman_locked, size, available}`; `lower`; `packages{source, count,
  list}`; `boot_areas{mbr_code_kind, grub_core_lba, mbr_code_sha256,
  mbr_code_b64 (440 bytes), gap{first_sector 1, sectors, last_sector, bytes,
  sha256, image_b64}}` (bytes 440-511 never); `refusals`, `refusal_codes`,
  `warning_codes`.
- **Sources:** `/persist` (from `/persist`); `/run/tinyhat/boot` (hint: xfs
  `ro,nouuid,nodev,nosuid,noexec` on p2, which mounts beside the detached
  one); `/run/tinyhat/esp` (from udev's `/media/<p1>` when mounted there,
  else a vfat `ro` hint).
- **Refusal codes:** `iso`, `machine_save_file`, `no_thdata`,
  `persist_not_thdata`, `arch` (aarch64, rpi4, no `arch.cfg`), `duplicate`,
  `layout`, `boot_unread`, `data_unread`, `os_release`, `covered` (since
  2026-12-24: another disk mounted over one of the three). **Warnings:**
  `pacman_locked`, `persist_low_free` (< 5 %), `other_mount`, `upper_in_ram`,
  `machine_mode`, `i686_offline` (offline i686 accepted as data, with
  `os.machine=i686`, for TH9), `no_current_root`.
- **Tests:** `cargo test --lib` 1236 pass, 9 fail, the same 9 failing on a
  clean HEAD (unflag, exec stop, keystore, three mageia, rawvol);
  integration tests pass but `plan_json::corpus_plan_documents`, failing at
  HEAD too. All tinyhat, osrel, redact and readme tests pass.
- **Real image, offline:** the pristine image is refused `no_thdata` (exit
  3); a copy with a hand-made THDATA (root dir, a whiteout, a package) dumps
  clean: squashfs SHA-256 46d84773...eb85e80, root-1795643898, kernel
  7.3.5-tinyhat64, gap's last sector 438, 418 packages.
- **The guest, live** (`--ram`): exit 0, no refusal or warning; MBR and gap
  hashes equal the offline dump's; 419 packages; the dump about 21 KB.
- **Known limits:** an opaque `var/lib/pacman/local` in the upper isn't seen
  offline (xattrs not read); live mode `none` is refused even with THDATA on
  the disk (an offline dump still works).

## What TH4 built

Guest tools, tested on the real guest through overlays and copies in RAM on
Chopin (its disk and snapshot untouched); uncommitted, not synced.

- **`testvm/vm-mount`**, mode `tinyhat`: the disk by MBR id plus an XFS
  `TINYHAT` as p2 (two Tiny Hat disks in one mount refused; side by side at
  two mount points works); a read-only tmpfs root with p1 at
  `run/tinyhat/esp`, p2 at `run/tinyhat/boot`, p3 at `persist`, by device,
  XFS with `nouuid`. A never-booted disk mounts with a warning and an empty
  `/persist`. `vm-umount` needed nothing. **`vm-chroot` refuses** a Tiny Hat
  tree (a composed overlay would write THDATA's upper and work).
- **`compare/compare.py`:** the tree (`TINYHAT_DIRS`, the upper at
  `root-<mkfs_time>/upper`); XFS remade from `xfs_info` (UUID, label, sizes,
  AG count, log size, every feature), the test variables set only under
  mkfs.xfs's minimums; FAT16 keeps its volume id; `torture.sh` writes into
  the current upper. Chopin's mkfs.xfs 6.13 remade both XFS with identical
  `xfs_info`.
- **`update/pkgset.sh`** `base pm tinyhat` (pacman list, `tinyhat-version`,
  `tinyhat-sfs`, `tinyhat-kernel`); **`update/fingerprint.py`** kind
  `tinyhat` (adds `tinyhat-pacman`, a digest of the list). Every guest's
  `rules` hash changes with it: t2 will ask for `t2 guest-fingerprints
  --reproject`; other kinds' digests are the same.
- **`K-tinyhat`** (`test2/t2lib/guest_judge.py`, `check-image.sh`,
  `check-after.sh`): exactly one kernel, TINYHAT's, with its modules; after a
  boot the running kernel must be it. On the guest: 7.3.5-tinyhat64 all
  round.
- **`vm-update`** refuses tinyhat64 by name (a `NOT_UPDATED` table) for an
  update or `--try`, pointing at **`testvm/tinyhat-update --check`**, new:
  one read-only call to GitHub's latest-release API (User-Agent
  `tinyhat-update-check`), never a download; exit 0 current, 1 re-pin, 2
  can't tell. On Chopin: "pinned 1.0.8; Tiny Hat 1.0.9 is out ... re-pin",
  listing `tinyhat-x86_64-1.0.9.img.gz` and `tinyhat-x86_64_v3-1.0.9.img.gz`
  (1.0.9's new names, as the spec expected). On the Mac it exits 2
  (python.org's Python has no CA certificates).
- **Tests:** `test2/tests/test_tinyhat.py` (new, 29 OK); `test_vm_update`,
  `test_guest_judge`, `test_guest`, steamos, kdelinux 951 OK; gate, holt,
  stic, pclinuxos, qubes and others 420 OK.
- **compare.py round trip, both archivers:** restore and boot (degraded, as
  the source) with two known differences: 7 gnupg sockets (never restored),
  and **2 hard links lost**: overlayfs makes a whiteout a hard link to
  `work/work/#c`, and both archivers restore two separate 0:0 devices.
  Harmless to the boot; TH5's fixture covers it.
- **Found: ENOSPC on p2.** A read-write XFS mount reserves 8192 blocks
  (32 MiB) and TINYHAT has 25 MiB free; the source, mounted `ro`, reserves
  none. `cp -a` and restic-bko (with or without `--sparse`, `allocsize=64k`)
  truncate `root.sfs` on a TINYHAT of the exact geometry. After `xfs_io -x
  -c "resblks 0"` on the mount the restore fits (97 % used, `root.sfs`
  byte-identical) and boots. The reserve is a mount-time setting, not on
  disk, so this keeps decision 5's "files" and needs no raw fallback; TH3
  applies it in load.

## What TH3 built

bko-holt's load for Tiny Hat; uncommitted.

- **Files:** `holt/src/load/tinyhat.rs` (new: marker
  `run/tinyhat/boot/tinyhat/root.sfs`, the check script, `resblks 0`, the
  three mounts, problems, `tinyhat_boot`); `load/snapcore.rs` (the
  boot-areas writer takes `boot.snapcore` or `boot.tinyhat`: Tiny Hat's gap
  at sector 1, zeros up to p1, bytes 440-511 never; refuses a dump or a
  target table with p1 not at 2048, a gap reaching p1, a hash mismatch);
  `load/commands.rs` (`mkfs_xfs`'s `env TEST_DIR=1 TEST_DEV=1
  QA_CHECK_FS=xfs` only under 300 MiB or a log under 64 MiB, for any source;
  the three roots in place of fstab; `xfs_io -x -c 'resblks 0'` after
  TINYHAT's mount; the boot arm); `load/plan.rs` (the missing-tools check
  looks through `env`); `status.rs`, `other/mod.rs` (marker); `reformat.rs`
  (`--reformat` refused); `main.rs` (hidden helper `boot-areas`, an alias of
  `snapcore-boot-areas`, in `WRITING_HELPERS`); `tests/json_cli.rs`;
  scenarios and unit tests.
- **The plan** (from the guest's live dump): the table as the source's (id
  0x7417a700, p1 2048, p2 34 816 bootable, p3); `mkfs.fat -F 16 -i 1234ABCD
  ...`; both XFS behind the `env` line with the source's UUID, label, AG size
  and log; mounts by device with `nouuid`; `resblks 0`; the ESP mounted with
  the options the dump read it through (udev's, uid 1000); a boot stage of
  checks, `bko-holt boot-areas`, the log to `persist/state/bko-holt`; no
  chroot, grub-install, initramfs tool or efibootmgr. Notes: boot with the
  source disk detached; Secure Boot needs the certificate enrolled; nothing
  is regenerated; `--no-nvram`/`--removable` change nothing; a bigger target
  without `--fit-largest` is grown by Tiny Hat itself.
- **Refused:** `--new-uuids`, `--reformat`, any dump refusal, arch.cfg not
  x86_64 (i686 until TH9), p1 or p2 changing size or start (only THDATA may,
  under `--fit-largest`), p1 not at 2048, a gap or MBR-code hash mismatch.
- **xfsprogs:** the rescue image's mkfs.xfs 6.19.0 and the farm's 6.13 both
  make TINYHAT and THDATA through the `env` line; without it 6.13 says "Log
  size must be at least 64MB".
- **Tests** (`holt-warm test` on Chopin, Rust 1.94.1): lib 1267 passed, 0
  failed (1256 at the TH2 tree); every integration binary passed,
  golden_plans and `corpus_plan_documents` among them. **No corpus guest's
  golden plan changes** (none has an XFS under 300 MiB or a log under
  64 MiB).
- **Round trip** (Chopin, RAM): live dump of an overlay of the guest; a
  rustic-bko backup of the three roots from the rescue image (686 MB); `load
  --map vda=vdc --erase /dev/vdc --through close --commit` exit 0 in about
  14 s with the source disk still attached (duplicate labels and UUID coped
  with by device and `nouuid`). Read back: all 124 files equal by SHA-256;
  p2's owners (1014:984), modes (grub.cfg 0640) and 2146 mtimes kept; the
  table, PARTUUIDs, FAT id and XFS UUIDs equal; MBR code and sectors 1-2047
  byte-identical; p2 97 % used with `resblks 0` (decision 5 stays
  "files"). **Booted alone: UEFI PASS and SeaBIOS PASS** (marks, whiteout,
  opaque directory, `tree`, home file, `root-1795643898` alone, same
  machine-id, no failed unit). Repeated with the Debian 13 rescuer (6.13):
  UEFI PASS.
- **Differences:** gpg-agent sockets (not kept by the archivers); a
  directory's size (XFS's own format); the CHS bytes of the four partition
  entries (generic sfdisk behaviour, pre-existing). **One flake:** the
  first UEFI boot of the restored disk showed a login prompt but never
  answered SSH in 4 minutes; three later boots answered in 20-30 s. Watched
  in TH6.
- **For TH6:** an offline backup must read the ESP with the dump's mount
  options, or the restore's chown fails on vfat.

## What TH5 ran

SticTest1 `tinyhat64` (`testvm/stictest1/tinyhat64/`: `check.sh`,
`inner.sh`, `fixture.sh`, `facts.py`, `judge.py`; new, uncommitted, not
registered).

- **Fixture** (a scratch MBR disk with id 0x7417a700): p1 FAT16, the guest's
  geometry and id 1234-ABCD, its files plus FAT attribute cases; p2 TINYHAT,
  the guest's features and a 4 MiB log, sized as upstream sizes it (content
  + content/32 + 8 MiB, **which gives exactly the real 716 MiB from the real
  content: confirmed**), here 309 MiB with a 258 MiB stand-in `root.sfs`
  leaving 3.49 % free, the image's own ratio and under what a read-write
  mount reserves; owners 1014:984, 2146 mtimes, grub.cfg 0640; p3 THDATA
  made with upstream's own mkfs line, holding the guest's `/persist` and a
  `root-1795643898` upper written **by the guest's own overlayfs**: 5
  whiteouts (4 hard-linked to `work/work/#N`), 2 opaque directories, a
  redirect, origin, impure and uuid, mode 0555 root and mode 0 work/work,
  copied-up files with an ACL, a capability, xattrs and hard links; and the
  usual checklist (owners without names, setuid/sticky, 60 KB xattrs,
  capabilities v2 and v3, devices up to 511:262143, FIFO, socket, sparse
  files, odd names, project ids, far-past and 2146 times, i/a/d/A/S flags).
  Targets made as load makes them, TINYHAT mounted with `resblks 0`.
- **Results** (rel16 bins, restic-bko 628a7bc9, rustic-bko a193c2bb), 2026-12-07
  about 160 s each: **Chopin 36 PASS, 0 FAIL, 4 LIMIT; Cinqcent the same.**
  rr, uu, ru, ur and restores over existing files all PASS; the two tools'
  snapshots node-identical (319 nodes); the composed `/` the same as the
  source's; a restore broken on purpose caught (21 planted faults; its
  missing `resblks 0` reproduced TH4's ENOSPC); non-root PASS.
- **LIMITs:** hard-linked whiteouts; hard links of devices, FIFOs and
  symlinks (both archivers restore them as separate nodes, as upstream: the
  first pass of restic's restorer and rustic's `hardlink_key` take regular
  files only, although both forks store `device_id` for them; known since
  vanillaos.md, "Open, low"; harmless to overlayfs); birth times; whole-disk
  needs (HoltTest1's).
- **Found:** restored FAT times came back an hour early until every FAT was
  mounted `tz=UTC` (*inferred*: Tiny Hat sets the kernel's time zone after
  boot, and FAT keeps local time). TH3's ESP mount already passes `tz=UTC`.
- No archiver bug; four harness bugs of the check's own, fixed before the
  final run.

## What TH6 ran

HoltTest1 cells a-d by `testvm/holttest1d/ht1.sh` (rustic-bko only, as the
harness is), with the new bko-holt (static, sha256 0cf74b8f...) and a
private testvm copy on each host; nothing synced.

| Cell | Chopin | Cinqcent |
|---|---|---|
| a, UEFI, same size | **PASS** (th6a3) | **PASS** (th6a3) |
| b, SeaBIOS, the same restored disk | **PASS** (in th6a3) | **PASS** (in th6a3) |
| c, UEFI, 12 GiB target | **PASS** (th6c2) | **PASS** (th6c2) |
| d, UEFI, 6 GiB, `--fit-largest 30%` | **PASS** (th6d3) | **PASS** (th6d3) |

- Every run: fsmeta 0 differences but the boot stage's; the marks,
  whiteout, opaque directory, `tree 2.3.2-1`, home file, `root-1795643898`
  alone, machine id and dropbear's host key as the source's; the MBR code and
  sectors 1-2047 byte for byte; the boot wrote nothing of sectors 0-2047 and
  of p2 but its superblock and log (514 of 183 296 blocks); after the boot
  p1, p2 and THDATA as the source's but the settled churn; the dumps agree.
- Cell c: Tiny Hat grew p3 and its XFS at the first boot, 7 821 328 384 ->
  12 116 295 680 bytes. Cell d: THDATA fitted by -2 GiB, partition and XFS
  5 673 844 736 bytes.
- The SSH-banner flake of TH3 did not recur (16 runs, SSH in about 20 s).

**The settled judge allow-list** (`judge.py`, `--tinyhat-booted`,
`--tinyhat-grow`; R = `persist/root-<time>`). Before the boot: load's log
`persist/state/bko-holt`, missing sockets, and whiteouts hard-linked to
`work/work/#N` restored as separate devices (a generic rule, TH5's LIMIT).
After the boot: p1's grubenv; `R/upper/{etc,var}` directory times;
`lastlog2.db`, `random-seed`, the catalog database and their directories'
times; `wtmp`; `var/tmp/systemd-private-*`; `R/work`; `persist/pacman-gnupg`
sockets; and the atime of every upper path (relatime: every restored file's
atime is older than its ctime). Cell c also: `persist`'s times (the grow
mark), the gpg sockets and `var/lib/tinyhat/crashlogs` made while the binds
are down. The dump form allows XFS's `attr` version bit appearing, and, with
`--grow` or `--fit`, THDATA's size following the delta and its by-partuuid
links going missing (udev, after Tiny Hat resizes the mounted disk;
upstream). Not allowed, and unchanged in every run: dropbear's host key;
the journal (volatile) and `timesync` (empty) never show.

**Bugs, and what their fixers did:**

1. **The FAT16 ESP came back 8 sectors short** (32 768 -> 32 760): mkfs.fat
   rounds down to the target's reported geometry (63 sectors a track).
   Fixed in `load/commands.rs`: `mkfs_fat` passes `-g H/S` when the dumped
   count isn't a multiple of 63 (`fat_geometry()`), with tests. **It
   re-blessed 6 other guests' golden plans**: arm64-grub-shim,
   arm64-systemd-boot (`-g 8/32`), bs1-slackware-current,
   bs1-ubuntu2610-zfsenc, fedora44-raid, pclinuxos (`-g 64/32`); their
   HoltTest2 cells should rerun. `holt-warm` lib 1268 passed, 0 failed.
2. **XFS's `attr` bit set on the restored TINYHAT:** the kernel's doing,
   with any LSM loaded every new inode gets an empty attribute fork. Not
   avoidable from load and harmless; allowed in the judge (clearing it with
   xfs_db would make the superblock disagree with the inodes). Not tested on
   Debian 13's 6.12.
3. **THDATA's log is dirty at every Tiny Hat poweroff** (the guest's base
   image too); `vm-mount --ro` used `norecovery` and so the backup missed
   logged changes (a stale `/var/.updated`). Fixed in `testvm/vm-mount`
   (Tiny Hat `--ro` only): a dirty log is replayed into a throwaway
   device-mapper snapshot, never into the image; 2 tests. **The same flaw in
   bko-holt** (dump's offline reads with `norecovery` can read stale state;
   the offline backup hint `ro` replays the log into the source disk) went
   to a fixer of its own; see "What the dirty-log fix did".
4. A harness slip of its own (`qemu-img dd`'s `count`), fixed.

**Files:** `testvm/holttest1d/ht1.sh` (Tiny Hat's DELTA, a `gput` fallback
for dropbear without sftp, HEALTH, `TINYHAT_PROBE`, the ESP mounted with the
dump's options and `tz=UTC`, block checks, `tinyhat_verify`),
`testvm/holttest1d/judge.py`, `judge-test.py` (6 tests; 291 pass),
`testvm/vm-mount`, `testvm/vm-umount`, `test_tinyhat.py`,
`holt/src/load/commands.rs` and tests, `holt/src/scenarios/tinyhat.rs`, 12
corpus golden files.

## TH7: handed to the batched Test2 pass

By the standing rule, Test2 registration goes in the sibling sessions'
batched pass; this build registers nothing. What that pass adds for
`tinyhat64`:

- `testvm/test2/classes.json`: tinyhat64 in 1Obscure (and so 1All).
- `testvm/test2/holt/spec.json`: the plain cell and `+bigger`, `+smaller`
  (`ht1.sh` maps them to cells c and d: +4 GiB; -2 GiB with FIT_PCT 30);
  firmware UEFI, cell b's SeaBIOS boot is inside the plain cell.
- `testvm/test2/guest/spec.json`: tinyhat64 with kernel rule `K-tinyhat`
  (`test_guest.py` already knows it) and `vm-update` refused by name.
- `testvm/test2/stic/manifests.json` `entries.tinyhat64`:
  `{"os":"linux","bins":["linux/restic-bko","linux/rustic-bko"],
  "harness":["testvm/stictest1/tinyhat64/**","testvm/compare/fsmeta.py",
  "testvm/compare/nonroot-inner.sh","testvm/compare/rt-common.sh"],
  "judge":["testvm/stictest1/tinyhat64/judge.py","testvm/compare/verdict.py",
  "testvm/compare/expected-coverage.json","entry:testvm/test2/stic/limits.json#tinyhat64"]}`.
- `testvm/test2/stic/limits.json` `tinyhat64`, four needs by these names:
  "hard-linked whiteouts (overlayfs links each whiteout it makes to
  work/work's one)" and "hard links of devices, FIFOs and symlinks" (classed
  as vanilla3's), "birth times (statx btime on XFS and vfat)" (as
  kdelinux's), "whole-disk needs (the MBR's id and boot code, GRUB's core
  image in the gap, the boot)" (out of scope: HoltTest1 cells a-d).
- `testvm/test2/estimates.tsv`: `stic:tinyhat64` 160 s (TH5, chopin and
  cinqcent); holt cells from TH6's runs.
- `ram-sizes.tsv`: stic `--reserve 3 4`; holt 6 4 (`ram-size.sh`; peaks
  1.6-2.2 GiB of RAM disk, ~1.8 GiB anon), `+bigger` `--reserve 8`.
- `testvm/stictest1/README.md`: `tinyhat64 160` in the Estimates paragraph
  (drive.py reads it), a split-table line, and a paragraph (FAT mounted
  `tz=UTC`, `resblks 0`, upstream's mkfs line, the broken restore).
- The README's "HoltTest1 family" row.
- Corpus `holt/tests/corpus/tinyhat64` (the live dump and its golden plan:
  the `env` mkfs lines, `-g 2/32` on the FAT, no grub-install, no chroot).
- **Re-keying:** ht1.sh, judge.py, vm-mount, fingerprint.py and the new
  bko-holt re-key every holt cell; the 6 guests whose goldens TH6's FAT fix
  re-blessed (arm64-grub-shim, arm64-systemd-boot, bs1-slackware-current,
  bs1-ubuntu2610-zfsenc, fedora44-raid, pclinuxos) should rerun.
- Small hosts run tinyhat64 only once it is in vm-store.

## What TH7 did

Registered by a separate session on branch `tinyhat-th7` (2026-12-08), after
the batched pass did not happen. Only `tinyhat64`; `tinyhat32` is not
registered (see "Left").

- `classes.json`: tinyhat64 in `holt.families.Obscure` (so 1All), in
  `holt.uefi`, in `holt.variants.bigger`, and `holt.variants.smaller` (new),
  with `family_variants.Obscure`: `tinyhat64+bigger` and `+smaller`.
- **`+smaller` is a new Test2 variant** (it was HoltTest1's only): `words.py`
  `VARIANTS`, `holt/spec.json` linux `variants_run`. plan.py's and
  ht1-queue.sh's name patterns already took it. HoltTest2All now runs 97
  sources and 11 variant cells (7 more of `reformat-*`).
- `holt/spec.json` entry `tinyhat64` (linux, uefi, no per-guest files).
- `guest/spec.json` `tinyhat64`: kind `probe` (as truenas25: `update` false,
  `vm-update --probe` only, since NOT_UPDATED refuses `--try` and an update),
  rules S-none, L-none, K-tinyhat, B-lin, M-none (fstab is comments only),
  `established` true (a probe never runs new-guest.sh), `fw` uefi.
- `estimates.tsv` (holt plain, `+bigger`, `+smaller`: estimates, no timed
  HoltTest1 run was recorded; guest 150 s), `ram-sizes.tsv` (6 4; `bigger` 8 4;
  `smaller` 6 4), holttest1d README's 1Obscure row, `holttest1all.batch`.
- Counts: 97 sources, 103 guests (`plan.check_classes`, README, tests).
- stic was registered already (TH5; check.sh reserves 3 4).

- **Corpus** `holt/tests/corpus/tinyhat64` (`src.json`, `plan.txt`,
  `plan.json`, `plan+bigger.txt`; `index.tsv`, `variants.txt`): the dump of
  HoltTest1 run `th9reg` (chopin, PASS), built twice with the same sha256s,
  leakscan 0 findings on all six hosts and the Mac, blessed on chopin
  (125 plans of 109 dumps, only the two new ones differ, no invariant
  broken). `holt/tests/common/invariants.rs`: the `/ mounted` invariant
  accepts Tiny Hat's three mounts (THDATA, TINYHAT, the ESP) as it does
  Ubuntu Core's four. No `+smaller` golden (golden_plans.rs has none).

**Left:** tinyhat32's registration (offline-only, needs the squashfs-tools deb
in the rescuer, no 1All cell in the user's definition yet; not plainly in
scope); the estimates are guesses until a timed run; the six guests whose
golden plans TH6 re-blessed owe a HoltTest2 rerun (OtterGrind1's cycle);
no HoltTest2 or GuestTest2 run of tinyhat64 yet.

## What TH8 did

- `holt/README.md`: Tiny Hat 1 in the supported list (TH2).
- `docs/design/holt-json.md`: the hidden helper `boot-areas` (an alias of
  `snapcore-boot-areas`, run by Tiny Hat's boot stage) in both helper
  lists.
- This spec: every piece's findings above; the memory `tinyhat-support`.
- **For a Tiny Hat user, said once here:** a restore regenerates nothing and
  boots as the source did; boot the restored disk with the source detached
  (every Tiny Hat disk shares the label, XFS UUID and disk id); Secure Boot on
  a new machine needs `TINY_HAT_SECURE_BOOT.cer` enrolled in MokManager; a
  bigger target is grown by Tiny Hat itself at first boot unless
  `--fit-largest` sizes THDATA; `--new-uuids` and `--reformat` are refused.
- Open: does `dd` of a newer, larger image keep THDATA (not needed for
  support).

## What the dirty-log fix did

TH6's finding 3 in bko-holt; uncommitted.

- **Confirmed** on a read-only nbd attach of an overlay of the guest:
  `xfs_logprint -t` TINYHAT `<CLEAN>`, THDATA `<DIRTY>`; a `ro,norecovery`
  mount of THDATA saw 175 entries, the log-replayed view 224 (missing or old:
  `home/tinyhat/bko-home`, dropbear's host key, `pacman-gnupg`, directory
  times). The old offline hint (`ro` without `norecovery`) failed on the
  write-blocked device ("cannot mount read-only"), and on a writable one
  would have replayed the log into the source. Only Tiny Hat is an offline
  XFS source of `dump --disk`, so the fix is Tiny Hat's, its mechanism a
  module of its own.
- **Files:** `holt/src/xfslog.rs` (new: log state, a throwaway
  device-mapper snapshot, hidden helper `bko-holt xfs-mount DEVICE DIR`, 7
  tests); `tinyhat.rs` (offline reads by log state, refusal `xfs_log`,
  `sources_of()`); `scenarios/tinyhat.rs` (dirty THDATA; dirty without dm
  refused); `lib.rs`, `main.rs`, `holt/README.md`.
- **Behaviour (offline only; live dumps unchanged):** a clean log, or a
  filesystem the kernel already has, mounts `ro,norecovery,nouuid,...` (the
  offline backup hint too, which lacked `norecovery`); a dirty or unknown
  log is replayed into a snapshot (a sparse COW file in `/run/bko-holt`,
  loop, `dmsetup ... snapshot`, mounted `ro`, removed with the umount), and
  its backup hint carries `command: ["bko-holt","xfs-mount",DEV,PATH]`;
  no device-mapper: refused `xfs_log`, nothing mounted.
- **Tests:** `holt-warm` lib 1277 passed, 0 failed, every integration binary
  (golden_plans among them); no golden plan changed. Real: offline dump exit
  0, current state (224 entries, 419 packages); after each umount no dm, loop
  or COW left; p1-p3 and the guest qcow2 hashes unchanged, 0 bytes written.
- **Not covered:** the no-dm case on a real host (tests only). Noticed, not
  changed (pre-existing, live paths): `abroot::ro_options` mounts inactive
  XFS roots plain `ro`, replaying their log into the machine's own disk.
  Fixed since by 35776dc6 (rolog.md).

## What TH9 did

`tinyhat32`, offline only (decision 2); uncommitted.

- **The image** (SHA-256 3accbaf7...562e, as SHA256SUMS): 665 845 760 B; the
  same id and layout as tinyhat64's but p2 1 265 664 sectors; the gap's last
  non-zero sector 438. p1 holds **only `EFI/BOOT/BOOTIA32.EFI` and
  `tinyhat/grubenv`** (no shim, no BOOTX64, no certificate). p2: 158 208
  blocks, 4 MiB log, 97 % full, 1014:984, 2146 mtimes, grub.cfg 0640,
  `tinyhat_arch=i686`; root.sfs 583 376 896 B (845e8d6c...b461), `mkfs_time`
  1795643898 like tinyhat64's. Userland i386, pacman `Architecture = i686`
  with archlinux32's mirrors, kernel `7.3.5-tinyhat` (non-PAE).
- **The guest** (`make-tinyhat.sh tinyhat32`: its own pin, every boot under
  SeaBIOS, `--memory 2048`): built on chopin (183 s) and cinqcent (174 s),
  boot checks pass; serial getty, root by key once `-w` is dropped, `tree
  2.3.2-1.0`, THDATA made by the initramfs at boot 1, `degraded` with no
  failed unit, the boot writing only p2's superblock and log, as tinyhat64.
  `vm-update` refuses it by name.
- **bko-holt:** a live i686 is refused (`arch`: bko-holt is 64-bit; dump the
  disk offline from the 64-bit rescue image); `arch.rs` `check_x86_32` loads
  an i686 dump only if it is Tiny Hat's offline one, on an x86_64 rescue
  system; load checks BOOTIA32 for i686, notes "boots by BIOS only", and
  needs the MBR code and gap in the dump; the rest as tinyhat64's.
  `bugreport::check_plan` plans an i686 dump's round trip on x86_64.
  Scenario `tinyhat_i686_offline_load_plan`, refusal cases, unit tests.
  `holt-warm`: lib 1288 passed, 0 failed; every integration binary; no
  golden plan changed.
- **HoltTest1 cell b** (`ht1.sh`: an offline `dump --disk` in a throwaway
  Debian 13 rescuer, the restored disk dumped the same way after its boot):
  **chopin PASS (159 s), cinqcent PASS (156 s)**: the dump says
  `i686_offline`; fsmeta 0 differences but the boot stage's; MBR code and
  gap byte for byte; marks, whiteout, opaque directory, package, home file,
  `root-1795643898` alone, machine id and host key as the source's; the boot
  wrote only p2's superblock and log; the dumps agree. A tinyhat64
  regression run (th9reg, chopin) passed. The Debian 13 rescuer lacks
  `unsquashfs`: Debian's `squashfs-tools_4.6.1-1` deb, from cinqcent's apt
  cache, is in `/bkoscratch/holttest1d/bin/tinyhat/` on both hosts and
  installed only when missing.
- **Found:** a harness slip (the restored disk was dumped before its boot,
  the source after; fixed); `make-tinyhat.sh` didn't stop on a failed mount
  (fixed); some hosts' free loop devices are left read-only by something
  (chopin loop1, cinqcent loop1), which breaks XFS log replay through
  `losetup -f` (make-tinyhat.sh now clears the flag on its own);
  `rebuild-on build --testvm` twice into one `--dir` fails on a root-owned
  `__pycache__` (not fixed); `tinyhat-update --check` checks tinyhat64's pin
  only.
- **For TH7's batched pass, tinyhat32:** 1Obscure in `classes.json`;
  `holt/spec.json` the plain cell, BIOS, no `+bigger`/`+smaller`, needing the
  squashfs-tools deb (or `squashfs-tools` in `make-rescuer.sh`);
  `guest/spec.json` with `K-tinyhat`, BIOS, refused by vm-update; no SticTest1
  entry (tinyhat64's covers the file systems); estimates holt ~160 s, build
  ~180 s; `ram-sizes.tsv` `--reserve 3 4`; optional corpus `tinyhat32`.
