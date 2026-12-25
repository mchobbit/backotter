# Nitrux support (NX Overlayroot over XFS, NUTS updates, OpenRC)

2026-12-15. Asked for by the user: add Nitrux 7.x (the latest release) to
bko-holt's supported Linux OSes, on the branch `os/nitrux` (CLAUDE.md "OS
branches", docs/os-branches.md). This is the gate's first item: sources, the
installer's layout, what is read-only, how updates are applied, what a
restore must recreate, and the unverified assumptions. **Approved by the
user 2026-12-15 with every recommended decision** (the last section), along
with downloading the mesa ISO.

It is written against the other immutable systems bko-holt supports:
Vanilla OS (docs/design/vanillaos.md, ABRoot's A/B roots), Aeon/MicroOS
(docs/design/aeon.md, transactional btrfs snapshots), the ostree systems
(docs/design/bazzite.md, docs/design/gnome-os.md) and deepin 25
(docs/design/deepin.md, overlays mounted by the initramfs over filesystems
read as they are on disk). Puppy (docs/design/puppy.md) is the precedent for
an overlay whose upper and lower are read from their partitions, never
through the merged `/`.

**Conventions.** est. marks an estimate. Every Nitrux fact carries where it
comes from:

- **[src]**: a file in a `Nitrux/*` GitHub repository, read 2026-12-15 at
  these commits: `calamares-settings-nitrux` 93d5075e (package 2.6.2),
  `overlayroot` 2e61d351 (nx-overlayroot 0.50.3), `nuts-cpp` a96f222d,
  `nuts-cpp-settings` 979dcafc, `nuts-cpp-components` 7e097fc5,
  `nitrux-base-files` b20df75e, `nitrux-rescue-mode` 9c352007, `iso-tool`
  d05974be, `openrc-config` bd084d32. Copies were kept in the session's
  scratchpad, not in the repo.
- **[doc]**: nxos.org (the 7.0.0 announcement, the changelog feed, the
  documentation pages "immutable-architecture" and
  "automated-partitioning-options"), and the SourceForge project
  `nitruxos` (file listings, `Release/SHA512/*.sha512`,
  `Release/GPG_SIG/*.asc`).
- *check*: not seen in any source, or the sources disagree; settled on the
  first install (N1) before code that depends on it.

Nothing was downloaded beyond those text files, and nothing was installed.
When the image (once installed) and the sources disagree, the image wins.
Code references to this repo are to `origin/main` at 7e83c4a7.

## Summary

- **Release.** Nitrux 7.0.0 (2026-10-01, [doc]) is the newest. The ISOs
  on SourceForge are a re-spin dated 2026-10-08. 7.1.0 is in development
  (`nitrux-base-files` and Calamares' `branding.desc` already say 7.1.0,
  [src]), with no ISO yet. The target is the **mesa** ISO (for AMD and
  Intel GPUs, [doc]; "nvopen" is the NVIDIA one).
- **The disk** (Calamares' automated layout, [src] `partition.conf`):
  GPT; ESP at `/boot/efi`; **`NX_ROOT` XFS at `/`** (23%, holding
  `/boot`); **`NX_HOME` f2fs at `/home`** (67%); **`NX_VAR_LIB` f2fs at
  `/var/lib`** (10%); a swap partition `SWAP`. With encryption, each is
  its own LUKS2 container (*check*), and GRUB unlocks the root
  (`GRUB_ENABLE_CRYPTODISK=true`; `/boot` isn't separate).
- **What is read-only.** NX Overlayroot (a fork of Ubuntu's overlayroot,
  "tmpfs" mode only) runs in the initramfs from `overlayroot=tmpfs:swap=1,recurse=0`
  on the kernel line. It moves the real XFS root to **`/media/root-ro`**
  (read-only), puts a **tmpfs** upper at `/media/root-rw`, and mounts the
  overlay as `/`. With `recurse=0`, `/home` and `/var/lib` stay ordinary
  read-write mounts. Every other write under `/`, `/etc` included, is gone
  at the next boot.
- **How updates are applied.** NUTS (`nuts-cpp` 3.0.3) has no A/B scheme.
  It `xfsdump`s NX_ROOT into `/home/.nuts/xfs/`, downloads a signed OTA
  squashfs, and inside `overlayroot-chroot` (the real root, made writable)
  unpacks `.deb`s with dpkg, then runs `update-initramfs -c -k all` and
  `update-grub`. Rollback is a GRUB entry that boots a rescue mode, which
  runs `xfsrestore` from that dump onto NX_ROOT.
- **The backup is the real filesystems, as for deepin and Puppy.** The
  tree is NX_ROOT read at `/media/root-ro` (the real `/`), `/home`,
  `/var/lib` and the ESP at `/boot/efi`. It never includes the merged `/`
  or the tmpfs upper: they hold only this boot's changes, which Nitrux
  itself throws away.
- **The restore recreates the disk as it was and regenerates nothing.**
  Partitions, filesystem labels and UUIDs (NUTS and the rescue mode find
  NX_ROOT, NX_HOME and NX_VAR_LIB **by label**), the LUKS2 headers,
  `/boot`'s kernels and initramfs (which carry the crypttab and key file),
  GRUB on the ESP and in `/boot/grub`, and the NVRAM entry. Nothing is
  run in a chroot of the restored system unless UUIDs change.
- **bko-holt has most of the pieces:** XFS and f2fs in `load`
  (`holt/src/load/kernelfs.rs:290`, `commands::mkfs_f2fs`), OpenRC's
  dmcrypt (`holt/src/load/dmcrypt.rs`), kept LUKS headers, GRUB on
  Debian. New: detecting Nitrux and taking `/media/root-ro` as `/` for the
  backup, a `SUPPORTED` row, and whatever N1 finds in the installed
  system.
- ~5 d (est.) to "ready to merge", without waiting for the user.

## What Nitrux is (as far as bko cares)

| | Nitrux 7.0.0 | Nearest supported system |
|---|---|---|
| Release | 7.0.0, 2026-10-01; ISOs re-spun 2026-10-08. 7.1.0 in development, no ISO ([doc], [src] `nitrux-base-files`) | |
| ISO | `nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso`, 2,793,234,432 bytes, SHA-512 `1959bc45...5f7439` (`Release/SHA512/`), detached signature `Release/GPG_SIG/<iso>.asc`, key `4B9AC6E0DC32598D1352A2269BADD780C10AA9DB` (the one the announcement names). No official SHA-256. From `https://nxos.org/ftp_up/<name>` or SourceForge ([doc]) | |
| Base | Debian testing (forky) from snapshot.debian.org 20261105T143010Z, plus Nitrux's own repositories (suite `duke`) ([src] `iso-tool`) | Debian, Devuan |
| os-release | `NAME="Nitrux"`, `ID=nitrux`, `ID_LIKE=linux`, `VERSION_ID="7.1.0"`, `VERSION_CODENAME=nitrux` at the repo's head; 7.0.0's values are presumed the same but for the version (*check*) | |
| Kernel | `linux-nitrux-amd64` 7.2.6 with CachyOS patches; Calamares' `select-kernel` installs the znver4 build on an AVX-512 AMD CPU, else the x86-64-v3 one ([src]). `/boot/vmlinuz-*` and `/boot/initrd.img-*` on NX_ROOT. **x86-64-v3 means the guest's CPU model must offer AVX2** (*check* the farm hosts' `-cpu`) | |
| Init | OpenRC, through `/sbin/openrc-init` (`openrc-config`'s postinst links `/sbin/init` to it); systemd-sysv and sysvinit-core pinned away ([src]). agetty on tty2-6; no serial console configured | Gentoo (OpenRC), Devuan |
| Initramfs | initramfs-tools, `MODULES=dep`, `COMPRESS=zstd`, `FSTYPE=xfs,f2fs` ([src] `nx-SP#03initrd`); an `iso-tool` hook copies `/etc/crypttab` into it (`cryptroot/crypttab`) | Debian |
| Boot | GRUB by `grub-install`, `installEFIFallback: false`, **no shim** (tried and dropped in 2.6.0); GRUB and the kernel are unsigned, so Secure Boot is off ([doc] 7.0.0 notes). `GRUB_DISTRIBUTOR="Nitrux"`, so presumably `\EFI\Nitrux\grubx64.efi` and an NVRAM entry "Nitrux" (*check* the case). `GRUB_DEFAULT=saved`, `GRUB_TIMEOUT=0`, os-prober on, a long kernel line with `overlayroot=tmpfs:swap=1,recurse=0` ([src] `grubcfg.conf`). Nitrux's own `/usr/sbin/update-grub` removes `ro` from `grub.cfg` | Debian GRUB without shim |
| Installer | Calamares (settings 2.6.2): unpackfs from `/cdrom/casper/filesystem.squashfs`, then the shell steps `linker`, `select-kernel`, `undebianize`, `greetd`; removes calamares, casper, nitrux-live-user and rsync. `oem-setup: false`; no unattended mode found ([src]) | Peppermint, Nobara (Calamares) |
| Live session | casper, `username=nitrux hostname=live`; password presumed empty (*check*); sshd in the live system or the installed one not found in the sources (*check*) | |
| Apps | AppBox, Flatpak, Distrobox, NX AppHub ([doc]); they live under `/home` and `/var/lib`, so they are ordinary data to the backup | |
| Snapshots | no Timeshift, no btrfs; the only rollback is NUTS' xfsdump | |

## The installer's layout

From [src] `partition.conf`, `mount.conf` and `fstab.conf`. The docs page
gives other numbers (22%/68%/10%, a 300 MB ESP, swap from the rest), so the
real sizes are a *check* for N1. bko-holt doesn't care about the
percentages: it recreates what the source has.

| | plain | "Encrypt system" (the target) |
|---|---|---|
| ESP | FAT32, label `ESP`, `/boot/efi`, `umask=0077`, ~100-300 MiB | same, not encrypted |
| `NX_ROOT` | XFS, `/`, `defaults,inode64` (`discard` on SSD); holds `/boot` | LUKS2 → XFS (*check* the LUKS label and the mapper name, `luks-<UUID>` in Calamares) |
| `NX_HOME` | f2fs, `/home`, features `compression` and `encryption`; `compress_algorithm=zstd:6,compress_chksum,atgc,gc_merge,lazytime` | LUKS2 → f2fs, opened by a key file from the initramfs (*check*) |
| `NX_VAR_LIB` | f2fs, `/var/lib`, as `NX_HOME` | as `NX_HOME` |
| `SWAP` | swap ("small"), used by overlayroot's `swap=1` | LUKS2 or plain (*check*) |

`NX_ROOT`, `NX_HOME` and `NX_VAR_LIB` are GPT partition names, and NUTS
mounts NX_HOME and NX_VAR_LIB by **filesystem label** and demands that
NX_ROOT's label be unique and its filesystem XFS ([src] `nuts-cpp`
`SystemInterface.cpp`). So both the partition names and the filesystem
labels must come back.

**LUKS.** `luksGeneration: luks2`; `luksbootkeyfile` adds a key file
(`/crypto_keyfile.bin` in the root, *check*) to the containers with
`luks2Hash: argon2id`; `crypttabOptions: luks`; `openrcdmcryptcfg` writes
`/etc/conf.d/dmcrypt`. Upstream GRUB 2.12 can't derive an Argon2id key, so
how GRUB unlocks a root holding `/boot` is open: Debian's GRUB may carry the
Argon2 patches, or the passphrase slot may use PBKDF2 (the Calamares
changelog lists both "Use LUKS2 with Argon2id" and "Use luks1 because GRUB
doesn't support argon2id"). *Check* on N1 with `cryptsetup luksDump`: the
slots, their PBKDFs, and the tokens. bko-holt keeps the header as it is
either way, but the rehearsal must type the passphrase at GRUB **and** see
whether it is asked again by the initramfs (the key file should spare that).

## What is read-only, how it is updated, what a restore must recreate

### Read-only

| Path | Where it lives | At reboot |
|---|---|---|
| `/` (merged) | overlay: lower `/media/root-ro` (NX_ROOT, mounted `ro`), upper the tmpfs `/media/root-rw/overlay` | upper lost |
| `/etc`, `/usr`, `/opt`, `/var` (but `/var/lib`), `/root`, `/boot` | the overlay | changes lost |
| `/media/root-ro` | NX_ROOT itself, read-only | kept (it *is* the system) |
| `/home` | NX_HOME, read-write | kept |
| `/var/lib` | NX_VAR_LIB, read-write | kept |
| `/boot/efi` | the ESP, read-write (*check*: under the overlay, mounted on the merged tree) | kept |

The running `/etc/fstab` is overlayroot's rewrite; the real one is
`/media/root-ro/etc/fstab` ([src] `scripts/init-bottom/overlayroot`,
`overlayrootify_fstab`). Anything that reads fstab or `/proc/self/mountinfo`
from the running system sees the rewritten one, with `/media/root-ro` as
`ro,noauto`.

An administrator changes the system only through `overlayroot-chroot`,
which remounts `/media/root-ro` read-write and chroots into it ([src]).
There is no `chattr +i`, no image file and no second root: NX_ROOT is an
ordinary Debian tree.

### Updates (NUTS)

From [src] `nuts-cpp` and `nuts-cpp-settings` (`/etc/nuts-cpp.conf`:
`NUTS_DIR_DLS=/home/.nuts/downloads`, `NUTS_DIR_SQS=/home/.nuts/squashfs`,
`NUTS_DIR_BAK=/home/.nuts/backup`, `NUTS_DIR_XFS=/home/.nuts/xfs`):

1. Backup: `xfsdump -l0 -L Nitrux_Update_Tool_System-XFS_Backup -M NX_BAK-Vol-1`
   of NX_ROOT, zstd'd to `/home/.nuts/xfs/xfs-backup.xfs.zst`, with
   `xfs-backup.md5sum`.
2. Download the OTA (`Updates/ota-<date>-amd64.squashfs`, 1.6 GB so far,
   `MINTARGET=7.0.0`), checked by GPG and SHA-256, and mount it.
3. In `overlayroot-chroot`: mount NX_HOME and NX_VAR_LIB by label, unpack
   `var-lib-dpkg-<ver>.tar.xz` (dpkg's database), install the `.deb`s with a
   dpkg AppImage.
4. `nuts-cpp-ccu`: `update-initramfs -c -k all`, `update-grub`.

Rollback ([src] `nitrux-rescue-mode`): `/etc/grub.d/42_nx_rescue` adds
"Enter Rescue Mode (Restore NUTS Backup)", which boots with `nx_rescue=1`;
the initramfs's `local-top/nx-rescue-mode` runs `xfsrestore` from that file
onto NX_ROOT. So **`/home/.nuts/xfs/` is the system's only rollback**, and it
lives on NX_HOME.

**dpkg's database is on `/var/lib`**, a different filesystem from the
packages it describes (NX_ROOT). A backup taken while NUTS runs could pair a
new `/var/lib/dpkg` with an old root. Dump must refuse a system with a NUTS
run in progress (*check* how to tell: its lock or its log, `/var/log/nuts-cpp.log`
is on the tmpfs).

### What a restore must recreate

| Item | How | Regenerated? |
|---|---|---|
| GPT, partition names (`NX_ROOT`...), types, sizes, order | from the dump's layout | no |
| LUKS2 headers (UUIDs, key slots, the Argon2id key file slot) | kept header, as deepin and Peppermint | no |
| XFS on NX_ROOT: UUID, label `NX_ROOT`, `inode64` | `mkfs.xfs -m uuid=` (`commands::mkfs_xfs`); the label must be kept, as GRUB's rescue entry finds NX_ROOT by it (below) | no |
| f2fs on NX_HOME and NX_VAR_LIB: UUID, labels, features `extra_attr,compression,encrypt` (+ whatever `mkfs.f2fs` set) | `commands::mkfs_f2fs` with the source's features | no |
| Per-file f2fs compression flags (`FS_COMPR_FL`, `chattr +c`) and any fscrypt policies | *check* N1: whether any file carries them; bko-holt's archiver keeps inode flags (*check* that it keeps `c` on f2fs) | — |
| Swap: UUID, label `SWAP` | `mkswap -U -L` | no |
| The real root's files, `/boot` (kernels, initramfs with crypttab and key file), `/boot/grub` | from `/media/root-ro` | no, if every UUID is kept |
| ESP: `\EFI\Nitrux\grubx64.efi` (*check*), no fallback | from the backup | no |
| NVRAM entry "Nitrux" | load's boot stage | made again |
| `/home` (with `.nuts/`), `/var/lib` | from their filesystems | no |

GRUB's rescue entry (`42_nx_rescue`, package nitrux-rescue-mode: "Enter
Rescue Mode (Restore NUTS Backup)") finds NX_ROOT by its file system label:
`search --no-floppy --label --set=root NX_ROOT`, then `linux ...
root=LABEL=NX_ROOT nx_rescue=1`. A restore that loses the XFS label
`NX_ROOT` breaks that entry. With LUKS, GRUB sees the label only after its
`cryptomount` of the root's container. The nitrux boot should show whether
the entry finds NX_ROOT there.

If a UUID must change (a restore onto a new layout), the boot stage would
have to run `update-initramfs` and `update-grub` in a chroot of the real
root, as NUTS's `ccu` does. That isn't in scope for v1 (Decision 5).

## The design

### Detection

Nitrux is told by `ID=nitrux` in the real root's os-release
(`/media/root-ro/etc/os-release`, the same file as the merged one unless the
upper changed it), and its immutable layout by an overlay `/` whose lower
is `/media/root-ro`, with `overlayroot=` on `/proc/cmdline`. A Nitrux with
`overlayroot=disabled` (overlayroot's own switch) is an ordinary Debian-like
system and is read as one.

### dump

- The backup tree is the real filesystems at their own mount points:
  NX_ROOT at `/media/root-ro` (recorded as `/`), NX_HOME at `/home`,
  NX_VAR_LIB at `/var/lib`, the ESP at `/boot/efi`. The merged `/` and
  `/media/root-rw` are never read: the plan says in a note that this boot's
  unsaved changes under `/` are not in the backup, which is what Nitrux
  itself does at the next boot.
- fstab and crypttab are read from `/media/root-ro/etc/`, never the
  rewritten `/etc/fstab`.
- A switched-off Nitrux, opened from the rescue stick (`source open`), has no
  overlay: the same four filesystems are mounted at their places in a plain
  tree, as for deepin (`crate::source::view`).
- `/home/.nuts` stays in the backup (Decision 3).

### load

- Layout, LUKS, mkfs and the restore through the existing paths. Nothing new
  is expected beyond the f2fs features and any per-file flags N1 turns up.
- Boot stage: check that `/boot/grub/grub.cfg` names the restored root's
  UUID and an existing kernel and initramfs, make the NVRAM entry for
  `\EFI\Nitrux\grubx64.efi`, write its log. No chroot, no `update-grub`
  (Nitrux's own one would also rewrite `ro`).
- `SUPPORTED`: `("nitrux", "7", "Nitrux 7")`, taken by the major, so 7.1.0
  is claimed once a guest shows it (Decision 1).

## Guests and tests

- **N1, install and read** (QEMU, on a host from `testvm/pick-host`, under
  `cmp-run.sh --reserve` in `/mnt/bko-ram`, from `~/backotter-work/nitrux-wt`):
  install from the mesa ISO with Calamares' "Erase disk" plus "Encrypt
  system", UEFI (OVMF), Secure Boot off; then read every *check* above from
  the installed disk.
- **N2, the bootstrap** (Decision 2): a script that installs Nitrux the way
  Calamares does, so the guest and the BackShot1 install can be rebuilt;
  its QEMU rehearsal is the gate's second item.
- **N3, bko-holt support:** detection, dump's tree, the `SUPPORTED` row, a
  scenario in `holt/src/scenarios.rs` (a Nitrux tree with overlayroot's
  mounts and the encrypted layout), unit tests. By a High-effort Opus
  subagent, with an adversarial review.
- **N4, HoltTest and the fsmeta/judge comparison** of a restore of the
  guest, both boots (the passphrase at GRUB; the initramfs unlocking the
  rest by the key file), plus a NUTS-rescue-entry check that the rollback
  dump in `/home/.nuts/xfs` still restores (Decision 3). For the user's
  approval.
- **N5, BackShot1** on the testbed the user names (a100, x13 or g3), on the
  disk serial the user confirms.
- **N6,** the row in docs/design/bs1-all.md and the memory note; "ready to
  merge".

## Risks

- **AVX2.** The x86-64-v3 kernel won't boot on a CPU without AVX2. QEMU
  guests need `-cpu host` or a v3 model, and the BackShot1 testbed must
  have AVX2 (all three do, *check*).
- **Argon2id and GRUB.** If the installed root can't be unlocked by GRUB,
  the installer's encrypted default doesn't boot at all; we report it
  upstream and the gate's LUKS layout becomes the user's call.
- **The tmpfs `/`.** A user who changed `/etc` without `overlayroot-chroot`
  loses it at every reboot; our restore keeps that behaviour. Users may
  expect otherwise; the plan's note says so.
- **Moving target.** 7.1.0 may change the layout (the docs and config
  already disagree on sizes); the row claims 7 by its major only after a
  7.1 guest is checked.
- **Unsigned boot.** Secure Boot must be off on the testbed; we never
  change that ourselves.

## Unverified (settled on N1)

1. The real partition sizes, whether swap is encrypted, the ESP's size.
2. LUKS: the slots and PBKDFs, whether GRUB unlocks Argon2id, the key file's
   path, the mapper names, `/etc/conf.d/dmcrypt` versus `/etc/crypttab`.
3. The EFI directory and NVRAM entry name and case.
4. Whether the installed root's kernel line still has `ro` (Nitrux's
   `update-grub` removes it) and how overlayroot mounts the lower then.
5. The live user's password and whether sshd exists in the live system and
   the installed one (the bootstrap needs one of them).
6. 7.0.0's os-release values.
7. f2fs: the features `mkfs.f2fs` actually set, per-file compression flags,
   fscrypt policies.
8. Where the ESP is mounted under the overlay, and whether anything else
   (`/var/cache`, `/var/log`) is bound to a real filesystem.
9. How to tell a NUTS run in progress.
10. Whether a Calamares install can be driven non-interactively.

## Pieces to build (ordered, est.)

| | Piece | est. |
|---|---|---|
| N0 | this spec, the user's decisions | 0.5 d |
| N1 | ISO (after the user's OK), install in QEMU, read the unverified list | 0.5 d |
| N2 | `nitrux-bootstrap.sh` and its QEMU rehearsal | 1 d |
| N3 | holt: detection, dump's tree, row, scenario, tests; review | 1.5 d |
| N4 | HoltTest restore, fsmeta/judge comparison | 1 d |
| N5 | BackShot1 on the named testbed | 0.5 d |
| N6 | bs1-all row, memory note, report | 0.1 d |

## Out of scope

- The nvopen ISO and NVIDIA hardware.
- Restoring onto different UUIDs (re-running `update-initramfs` and
  `update-grub` in the real root).
- Secure Boot (Nitrux doesn't sign its GRUB or kernel).
- A farm guest in the vm-store (an OS branch adds none; the report asks the
  main machine).

## Decisions for the user

**Approved by the user 2026-12-15: every recommendation as written.**

1. **What is supported:** `nitrux` `7` by the major, Nitrux's encrypted
   and plain Calamares layouts with overlayroot on (recommended); or 7.0.0
   only, by the full version.
2. **How the guest is installed:** a bootstrap script that replays
   Calamares' steps from the live ISO or the rescue stick (recommended:
   rebuildable, and it installs the BackShot1 testbed without console work),
   with one Calamares GUI install read for comparison; or Calamares' GUI
   alone, driven by QMP keys and screenshots (brittle).
3. **`/home/.nuts`:** kept whole (recommended: it is the system's only
   rollback, and restore fidelity comes first); or its `downloads` and
   `squashfs` left out (smaller; the `xfs` dump kept).
4. **The tmpfs upper:** left out, with a note in the plan (recommended:
   Nitrux discards it at every boot); or refused while it holds changes
   (stricter, but every running system has some).
5. **Changed UUIDs:** refused in v1 (recommended); or regenerate the
   initramfs and grub.cfg in a chroot (+1 d).

## What the ISO showed (N1a, 2026-12-15)

The mesa ISO, read without booting: `bsdtar` for the ISO's files and
`unsquashfs -cat` for `casper/filesystem.squashfs`, on czerny. Where this
section and the sections above disagree, this one wins.

**The ISO.** `nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso`,
2,793,234,432 bytes, SHA-512 matches SourceForge's
`Release/SHA512/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.sha512`
(`1959bc45...5f7439`). `gpg --verify` with the detached `.asc`: **GOODSIG**
and VALIDSIG from `4B9AC6E0DC32598D1352A2269BADD780C10AA9DB` ("Nitrux
Latinoamericana S.C. (Nitrux Sign Key) <hello@nxos.org>", rsa3072, made
2026-01-07, expires 2027-03-25), signed 2026-10-08. The key came from
keyserver.ubuntu.com over HTTPS, and its fingerprint is the one the 7.0.0
announcement gives. The ISO, its `.sha512`, its `.asc` and the key
(`nitrux-key.asc`) are on czerny in `/bkoscratch/rebuild-inputs/nitrux7/`.

**os-release** (settles unverified item 6): `NAME="Nitrux"`, `ID=nitrux`,
`ID_LIKE=linux`, `VERSION_ID="7.0.0"`, `VERSION="7.0.0"`,
`PRETTY_NAME="Nitrux 7.0.0"`, `VERSION_CODENAME=nitrux`.

**The installer is Calamares 3.4.2**, with a different sequence from the
repository's head. The exec steps, in order: partition, mount, unpackfs,
machineid, locale, keyboard, localecfg, **luksbootkeyfile, fstab,
openrcdmcryptcfg** (`/etc/conf.d/dmcrypt`), users, displaymanager (greetd),
networkcfg, hwclock, services-openrc (disables `gpu-vendor-check`),
`nx-SP#01linker` (`/usr/bin/linker`: links `/usr/bin/apt*` and `dpkg*` to
`/opt/1..36`), `nx-SP#02initrd` (`MODULES=most` to `dep`), initramfscfg,
initramfs (`kernel: all`), grubcfg, bootloader, packages (removes calamares,
calamares-settings-nitrux, casper, nitrux-live-user, rsync, python3-toml),
`nx-SP#03rdpkg` (`undebianize`), `nx-SP#04greetd`, umount. There is **no
`select-kernel` step** in 7.0.0: the image has one kernel,
`7.2.6-nitrux` (`/boot/vmlinuz-7.2.6-nitrux`, an initrd of 145 MB built
with `MODULES=most`).

**`undebianize` takes dpkg and apt out of the installed system.** It
force-removes the apt packages, deletes dpkg's and apt's programs, `/etc/apt`,
`/etc/dpkg`, **`/var/lib/dpkg`**, `/var/lib/apt/lists`, `/var/cache/apt`,
deletes the live user `nitrux`, runs `update-grub`, and points every `apt*`
and `dpkg*` name at `/usr/bin/nx-pkgmgr-policy`. So the installed Nitrux has
no package database: whatever bko-holt reads from dpkg on Debian (the
package list in the report, `osrel`'s package checks) finds nothing, and
must not take that for damage (N3). NUTS brings its own dpkg (an AppImage)
and a `var-lib-dpkg-<ver>.tar.xz` with each update.

**No SSH.** Neither the live system nor the installed one has openssh-server
or dropbear (no `sshd`, no init script, no dpkg entry). The bootstrap must
add one, and there is no apt in the target to do it (Decision 2's script:
N2 decides how, e.g. Debian forky's `openssh-server` .debs at the image's
snapshot, checked by the signed lists' SHA-256, installed before
`undebianize`, with an OpenRC service).

**firewalld is on** (`firewalld-openrc` in the default runlevel, zone
`public`, `ReloadPolicy=INPUT:DROP`). *Check* N1b that zone `public` lets
port 22 in.

**`mountbinds`** (default runlevel, not in the live session) binds, at every
boot of the installed system: `/dev` → `/System/Devices`, `/boot` →
`/System/Boot`, `/etc` → `/System/Configuration`, `/usr/sbin`, `/usr/bin`,
`/opt` → `/System/Binaries/{Administrative,Standard,Optional}`, `/mnt`,
`/media` → `/System/Filesystems/{Internal,External}`, `/usr/lib` →
`/System/Libraries`, `/usr/share` → `/System/Shareable`, `/var` →
`/System/Variable`, and **`/home` → `/Users`**. They are aliases of the
overlay or of NX_HOME: dump reads none of them (the mount points themselves
are empty directories on NX_ROOT and come back as such), and `/Users` must
not be taken for a second home filesystem.

**Boot.** `/etc/default/grub` in the image: `GRUB_ENABLE_CRYPTODISK=y`,
`GRUB_DISTRIBUTOR="Nitrux"`, `GRUB_DISABLE_OS_PROBER=false`; grubcfg then
sets `GRUB_DEFAULT=saved`, `GRUB_TIMEOUT=0` (`countdown`),
`GRUB_DISABLE_SUBMENU=true`, and the kernel line with
`overlayroot=tmpfs:swap=1,recurse=0`. `bootloader.conf`: GRUB,
`installEFIFallback: false`, no bootloader id (so Calamares' branding
`bootloaderEntryName: Nitrux`). shim-signed is installed in the image but
the bootloader module doesn't use it. `/usr/sbin/update-grub` is Nitrux's:
`grub-mkconfig`, a `grub.cfg.bak` copy, then `sed 's/\bro\b//g'`, so the
installed kernel line has no `ro` (item 4: *check* N1b how overlayroot then
mounts the lower).

**initramfs.** initramfs-tools `0.150ubuntu7`, cryptsetup-initramfs 2.8.6,
Nitrux's `crypttab-initramfs-hook`, `nx-rescue-hook` with
`local-top/nx-rescue-mode`, overlayroot's hook and `init-bottom` script.
`luksopenswaphookcfg` writes `/etc/openswap.conf`.

**Users.** Calamares makes the user with `/bin/zsh`, groups `sudo` and
`wheel` among others, `setRootPassword: false` (root stays locked), a
12-character minimum with weak passwords allowed; the host name is
`<login>-Nitrux`. The live session is casper's `username=nitrux
hostname=live`.

**Versions** in the image: calamares 3.4.2-1.1+b1, cryptsetup 2:2.8.6-2,
f2fs-tools 1.16.0-2+b2, xfsprogs 6.19.0-1, xfsdump 3.2.0-2, openrc 0.63.3-1,
nuts-cpp 3.0.3-1, nx-overlayroot 0.50.3.

## Bootstrap (N2)

`testvm/realworld/nitrux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME` installs
7.0.0 from the rescue stick by replaying Calamares' exec sequence (Decision
2), as peppermint-bootstrap.sh does. The tools are the live root's own:
`casper/filesystem.squashfs` under a tmpfs overlay, chrooted into, with the
ISO bound at `/cdrom`. Before it touches the disk it checks:

- the ISO's size and SHA-512;
- the SHA-256 of every installer file the replay was written from
  (`INSTALLER_SUMS`). That is the confs of calamares-settings-nitrux 2.5.3
  (7b36f00d) and the module files of Calamares v3.4.2; every mismatch is
  listed before it stops;
- the exec sequence;
- grubcfg.conf's kernel_params;
- the branding's `bootloaderEntryName`;
- the calamares, kpmcore and cryptsetup versions;
- that the image has a single kernel;
- welcome.conf's `requiredRam` (4.00 GiB, a required check; the welcome
  page passes 95 % of it).

**Pins checked against the image, 2026-12-15.** The first rehearsal
(b5ac25f2) stopped after 6 s at the kpmcore pin. Every pin and assumption
was then checked against the ISO's `casper/filesystem.squashfs`:

- kpmcore's package is `libkpmcore13` 26.04.0-1 (`libkpmcore.so.13`), not
  `libkpmcore12`. `KPMCORE_PKG` changed.
- All 37 `INSTALLER_SUMS` match. Debian's module files are upstream
  v3.4.2's, and the confs are calamares-settings-nitrux 2.5.3's, so the
  replay doesn't change.
- These are as pinned:
  - calamares 3.4.2-1.1+b1, and cryptsetup and cryptsetup-initramfs
    2:2.8.6-2;
  - os-release 7.0.0, the exec sequence, kernel_params and
    `bootloaderEntryName`;
  - no default-taking module conf, and no `/usr/lib/calamares` or
    `/usr/share/calamares/modules`;
  - the single kernel 7.2.6-nitrux, `/etc/default/grub`
    (`GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"`), linker and undebianize;
  - the shellprocess confs, and the live root's and the target's tools;
  - greetd, Hyprland's session and gpu-vendor-check;
  - firewalld's zone public, which already lets ssh in;
  - the keyring and `SNAPSHOT`. A simulated install there, against the
    image's dpkg status, adds openssh-server, openssh-client,
    openssh-sftp-server, libwtmpdb0, avahi-daemon, libavahi-core7 and
    libdaemon0, all new, with no upgrade and no removal.
- The image has no `ssh-keygen` (no openssh-client). It was among the
  image's tools checked after the erase, which would have stopped the run.
  It is now checked after openssh-server's install.
- The RAM check is new (above).
- `/etc/init.d/dmcrypt` is Nitrux's own (below, Unlock path).

Rehearsal 2 got past the disk, unpackfs and GRUB. It stopped in the SSH
step: `dpkg-deb -f FILE Package Version` prints `Package:` and `Version:`
lines, so the .deb check never matched. The script now uses `dpkg-deb
--show`. That step's parses of apt's and dpkg-deb's output are now
functions with unit tests.

Rehearsal 3 ran the whole install, and every teardown check passed. It
stopped at the grub.cfg check, which wanted overlayroot on every kernel
line. The image's `/etc/grub.d` also has:

- `42_nx_rescue` (nitrux-rescue-mode): the entry "Enter Rescue Mode
  (Restore NUTS Backup)". It runs `search --no-floppy --label --set=root
  NX_ROOT`, then `linux ... root=LABEL=NX_ROOT nx_rescue=1`. It has no
  overlayroot on purpose: it xfsrestores NX_ROOT. Nitrux's update-grub
  takes `ro` off it too.
- `43_intel_xe_mode`: the submenu "Nitrux [Intel Xe mode]". Its linux lines
  carry overlayroot and their own `root=UUID=`.

The check is now `grub_linux_check`, which the rehearsal's nitrux boot also
runs on the guest's grub.cfg. It prints every linux line with its
`/etc/grub.d` section and its verdict:

- every line but the rescue entry has `overlayroot=tmpfs:swap=1,recurse=0`;
- 10_linux's lines have grubcfg's `cryptdevice=`, `root=` and `resume=`,
  and one of them boots the kernel;
- there is exactly one `nx_rescue=1` line, and it has `root=LABEL=NX_ROOT`;
- no line keeps a standalone `ro`.

bootstrap.log has the rescue entry's linux line.

The shellprocess steps run the commands read from their own confs, and the
image's own `linker` and `undebianize` (their SHA-256 is printed). Header
facts derived from the Calamares 3.4.2 and kpmcore 26.04 source:

- **Layout** (doAutopartition, swap "small"):
  - p1 is the ESP: 100 MiB at 2 MiB, GPT name `ESP`, FAT32 with no label.
  - p2 to p4 are NX_ROOT (xfs, 23%), NX_HOME (f2fs, 67%) and NX_VAR_LIB
    (f2fs, 10%), of the space between the ESP and the swap. Each size is
    rounded down to whole sectors, with no alignment.
  - p5 is `SWAP`: min(RAM rule, 8 GiB) × 1.1, capped at a tenth of the
    space after the ESP. It exists only when that space exceeds
    15.21 GiB + 600 MiB + swap.
  - Every LUKS partition has GPT type Linux filesystem.
  - kpmcore's mkfs.f2fs gets no `-O`, so partition.conf's f2fs features set
    nothing. The mount options (`compress_algorithm=zstd:6,...`) still ask
    for compression.
- **The swap is encrypted**: LUKS2 with the same passphrase. Its line is in
  crypttab, and the kernel line has `resume=/dev/mapper/luks-<swap>`.
  `luksopenswaphookcfg` is not in the exec sequence, so nothing writes
  `/etc/openswap.conf` (this corrects N1a's initramfs paragraph).
- **PBKDF**:
  - kpmcore's luksFormat passes no `--pbkdf`, so the passphrase slot gets
    cryptsetup 2.8.6's LUKS2 default, argon2id, at its benchmarked cost.
  - luksbootkeyfile adds `/crypto_keyfile.bin` with `--pbkdf argon2id`.
  - So every container has two argon2id slots.
  - GRUB must derive argon2id to open NX_ROOT (`/boot` is there). The
    script does exactly what Calamares does: it only prints whether
    `x86_64-efi/argon2.mod` is in the image. The rehearsal shows whether
    GRUB unlocks, and how long it takes.
- **grubcfg**:
  - The image has `/etc/default/grub`, and `overwrite` and
    `always_use_defaults` are false. So grubcfg.conf's `defaults`
    (`GRUB_DEFAULT=saved`, `GRUB_TIMEOUT=0`, `GRUB_DISABLE_SUBMENU`, ...)
    are **not** written; N1a's "Boot" paragraph is wrong there.
  - It writes only `GRUB_CMDLINE_LINUX_DEFAULT` (kernel_params, cryptdevice=,
    root=, splash with Plymouth, resume=, then the image's own parameters
    whose names aren't there yet), `GRUB_DISTRIBUTOR='Nitrux'` and
    `GRUB_ENABLE_CRYPTODISK=y`.
- **Boot loader**: `grub-install --target=x86_64-efi --bootloader-id=Nitrux
  --force` makes the NVRAM entry Nitrux. No fallback copy is made (only an
  empty `EFI/boot`). Then grub-mkconfig, then undebianize's `update-grub`,
  which removes `ro`.
- **Unlock path**: one prompt is expected, at GRUB.
  - cryptsetup-initramfs, with encrypt_hook's key file, opens `/` and the
    swap.
  - OpenRC's dmcrypt opens `/home` and `/var/lib`. It is Nitrux's own
    `/etc/init.d/dmcrypt` (boot runlevel), which reads `/etc/crypttab`, not
    openrcdmcryptcfg's `/etc/conf.d/dmcrypt` (openrc-run sources that only
    as variables the script ignores).
  - For each line not yet open it runs `cryptsetup open --key-file KEY
    --try-empty-password OPTIONS SOURCE TARGET`, so crypttab's options
    field `luks` lands before the device. Whether that opens `/home` and
    `/var/lib` was for the rehearsal's boot to show: rehearsal 4's did
    (below). The replay writes what the installer writes.

For BackShot1 only, before undebianize (after it there is no dpkg):

- openssh-server, and avahi-daemon, efibootmgr and python3 if the image
  lacks them, from Debian's snapshot archive at the image's own snapshot.
  - The snapshot is `20260725T202958Z` testing, from iso-tool's
    `debian.sources` for this build; the image's `/var/lib/apt/lists` are
    that snapshot's. The 2026-11-05 snapshot is not the image's.
  - They come through the target's apt, with private lists in the target's
    `/run`, `signed-by` the image's debian-archive-keyring.
  - Each `.deb`'s size and SHA-256 are checked against the signed lists,
    then `dpkg -i` installs them. Only new packages are allowed;
    openssh-client may be upgraded.
- An OpenRC service `ssh` (openrc-run, `sshd -t` first) in the default
  runlevel, and avahi-daemon's if the image has none.
- Nitrux's dnscrypt-proxy moved from port 5353 to 5335, on the same
  loopback addresses (What rehearsal 5 showed).
- Port 22/tcp in firewalld's zone public (`/etc/firewalld/zones/public.xml`),
  unless that zone lets ssh in already.
- Root logs in by key only, with the fixed host key.

**Where it is not the installer:**

- It erases the disk first (as the other bootstraps do).
- It never swaps on the new swap on the rescue (the mount module's swapon).
- A mount the mount module would only warn about stops the run.
- networkcfg's resolv.conf is the rescue's.
- os-prober is off (a `grub.d` drop-in, removed afterwards) during
  grub-mkconfig and undebianize's update-grub.
- A policy-rc.d is in place while dpkg runs.
- The users page's values are login tester, the host name HOSTNAME
  (Calamares would suggest `<login>-Nitrux`) and the fixed BackShot test
  password (`TESTER_PASSWORD`, in no file of the new system).
- Europe/Paris, en_US.UTF-8, us.
- The swap's size comes from the rescue's MemTotal.
- dnscrypt-proxy listens on 127.0.0.1 and `[::1]` port 5335, not 5353, so
  that avahi-daemon can bind the mDNS port (BackShot1's only change to
  Nitrux's own configuration).

**Rehearsal.** `testvm/realworld/nitrux-bootstrap-qemu.sh` runs three boots:
rescue, nitrux (the passphrase typed at GRUB, from NVRAM) and
nitrux-nodrive. It runs with OVMF's Secure Boot build (Secure Boot off),
`-cpu host` with KVM, 8 GiB, a 40 GiB NVMe (`BKONXTEST`), SSH port 3043.

- It checks:
  - the layout against `EXPECT_LAYOUT`;
  - the LUKS2 slots and PBKDFs;
  - the file systems and their labels;
  - the overlay root over `/media/root-ro`;
  - the installer's fstab (`/media/root-ro/etc/fstab`) and overlayroot's
    rewrite of it (`/etc/fstab`), crypttab and dmcrypt;
  - grub.cfg and `/proc/cmdline` (overlayroot, no `ro`);
  - one GRUB prompt and none from the initramfs;
  - BootCurrent `\EFI\Nitrux\`;
  - ssh and avahi under OpenRC (rc-status of both when either is down,
    and `NAME-avahi.txt`'s diagnostic of avahi-daemon at each boot);
  - UDP 5353 held by avahi-daemon alone, and dnscrypt-proxy's toml and
    dnsmasq's drop-in on port 5335;
  - no passphrase leak;
  - bs1-adopt twice (family A);
  - `UNLOCK=attended` on the nodrive boot;
  - on the nodrive boot, that bs1-adopt's record and files outlived the
    reboot and are in the real root.
- It prints the "Unverified" items above with what the boot shows of each
  (`unverified.txt`).
- bs1-adopt writes its changes to `/` through into the real root (What
  rehearsal 4 showed, fix 3).

On the host `testvm/pick-host --reserve 9 10` gives (czerny holds the ISO),
from a `~/backotter-work/nitrux-wt` copy:

```
cd /mnt/bko-ram && WEAR_TAG=nitrux:rehearse DISK_DIR=/bkoscratch/nitrux-wt \
  ~/backotter-work/cmp-run.sh --reserve 9 10 ~/backotter-work/nitrux-wt/testvm/realworld/nitrux-bootstrap-qemu.sh \
  <rescue test img> /bkoscratch/rebuild-inputs/nitrux7/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso /mnt/bko-ram/nitrux-wt
```

Settled only by the rehearsal:

- whether GRUB's rescue entry finds NX_ROOT by its label once it has run
  `cryptomount` on the root's LUKS container (the restore table, above);
- whether bs1-adopt's write-through lasts a reboot (rehearsal 4's fix 3,
  rehearsal 6's fix 2).

Settled from the image on 2026-12-15 (the pins list above): the module
files are upstream's, `GRUB_CMDLINE_LINUX_DEFAULT` is `quiet splash`,
openssh-server's dependencies at the snapshot are all new packages,
avahi-daemon is not in the image, and zone public lets ssh in.

## What rehearsal 4 showed (2026-12-15)

Rehearsal 4 (a053d450) installed Nitrux and booted it. Root's SSH answered
146 s after power-on. The layout, LUKS, crypttab, dmcrypt, grub.cfg,
`/proc/cmdline`, initramfs, users, greetd and firewalld checks all passed.
It settles these items:

- **LUKS2 and GRUB**:
  - All 8 key slots (two on each of p2 to p5) are argon2id, time cost 4
    or 5, 1 GiB of memory, 4 threads.
  - GRUB 2.14 opens NX_ROOT's slot after one prompt. The initramfs asks for
    nothing: the key file opens `/` and the swap.
  - Nitrux's dmcrypt opens `/home` and `/var/lib`, so the `luks` option in
    front of the device does no harm.
- **The swap** is LUKS2 like the rest.
- **The ESP** is 100 MiB vfat with no label.
- **f2fs** (`/home` and `/var/lib`): the features are encryption,
  extra_attr, inode_checksum, sb_checksum, compression and pin_file.
- **Boot loader**: `EFI\Nitrux\grubx64.efi` is plain GRUB, with no shim.
  The NVRAM entry is "Nitrux", and the firmware booted it.
- **The root**:
  - `/media/root-ro` is the XFS in luks-<NX_ROOT>, read-only.
  - `/media/root-rw` is a tmpfs holding the overlay's upper.
  - `/` is the overlay.
  - Nitrux's `/System/*` binds are overlay views of `/boot`, `/etc`,
    `/usr/sbin`, `/usr/bin`, `/opt`, `/mnt`, `/media`, `/usr/lib`,
    `/usr/share` and `/var`. `/Users` is NX_HOME's f2fs.
- **NUTS**: a fresh install has no `/home/.nuts`.

Three causes made its four FAILs:

1. **fstab.** `/etc/fstab` on the booted system is overlayroot's rewrite.
   The installer's file is `/media/root-ro/etc/fstab`. The rewrite:
   - comments out `/`'s line as `#/dev/mapper/luks-<root> /media/root-ro/
     xfs ro,defaults,inode64,discard,noauto 0 1`;
   - adds `/media/root-ro/ / overlay
     lowerdir=/media/root-ro/,upperdir=/media/root-rw/overlay/ 0 1`;
   - tags the ESP's line `# overlayroot:fs-unsupported` and `/tmp`'s
     `# overlayroot:fs-virtual`.

   The rehearsal now checks the installer's lines in
   `/media/root-ro/etc/fstab` and the rewrite's shape in `/etc/fstab`
   separately.
2. **avahi-daemon doesn't start**, at boot or at bs1-adopt's restart.
   OpenRC's start-stop-daemon reports "failed to start", so `avahi-daemon
   -D` exited non-zero. `/var/log` is on the overlay's tmpfs, so no log
   survived. Nothing in the files shows the cause:
   - avahi-daemon 0.8-18 depends on adduser, and its postinst makes the
     `avahi` user and group under the bootstrap's `dpkg -i`;
   - its package has had no init script since 0.8-8 (the bootstrap writes
     the OpenRC one);
   - `dbus-openrc` provides `dbus` for its `need dbus`;
   - the image's dbus reads `/usr/share/dbus-1/system.d`;
   - the image has AppArmor 4.1 with apparmor=1 on the kernel line, and
     avahi is built with chroot.

   So the rehearsal now writes `NAME-avahi.txt` at each boot and prints it
   when avahi-daemon isn't started: `id avahi`, `/run/avahi-daemon` and
   `/run/dbus`, `avahi-daemon --check`, a foreground `--debug` start as the
   service runs it and one with `--no-drop-root --no-chroot` (each under
   `timeout 8`), the D-Bus name and policy, the AppArmor profile, the conf,
   rc.log and messages. The "OpenRC started ssh and avahi-daemon" check
   prints both services' `rc-service status` when it fails.
3. **bs1-adopt on the overlay root.** What adopt wrote under `/` landed in
   the overlay's tmpfs, gone at the next boot. Its avahi failure then
   stopped it before its LUKS record was written. Against what the
   bootstrap already put in the real root, adopt's new writes are:
   - the elogind sleep drop-in;
   - `sshd_config.d/00-backshot1.conf`;
   - removing the rsa and ecdsa host keys that `ssh-keygen -A` made;
   - firewalld's mdns service in zone public;
   - `/etc/backshot1/luks-unlock`.

   The hostname, `authorized_keys`, the ed25519 key and the runlevel links
   are the same as the bootstrap's. The fix is in bs1-adopt:
   - `is_overlayroot` detects the overlay root: `overlayroot=` on
     `/proc/cmdline`, and `/` an overlay whose lowerdir is
     `/media/root-ro`.
   - On such a root, adopt stamps its start. On exit (any path), it
     remounts `/media/root-ro` rw and copies everything under `etc`,
     `root` and `boot` in the overlay's upper that is newer than the stamp
     into the real root, then remounts it ro.
   - Files came from the live view, with mode, owner and times (from the
     overlay's upper since rehearsal 6, below); a whiteout removes the
     file; NetworkManager's resolv.conf is skipped.
   - Services keep using the live overlay, which already has the same
     files.

   The nodrive boot now checks that the record and files are still there
   after the reboot, and are in `/media/root-ro`. The unit tests are in
   `testvm/test2/tests/test_bs1_nitrux.py`.

## What rehearsal 5 showed (2026-12-15)

The fstab checks pass. Everything that still failed came from avahi:
bs1-adopt stopped at "couldn't start any of: avahi-daemon", so there was no
LUKS record and no second adopt.

**The cause.** `NAME-avahi.txt` settled it. The avahi user, its runtime
directory, the D-Bus socket and its policy are all fine, and AppArmor is
not involved. Both `--debug` starts print "Detected another IPv4 mDNS
stack" (and IPv6), then "bind() failed: Address already in use", then
"Failed to create server: No suitable network protocol available".

The other socket isn't mDNS. It is Nitrux's dnscrypt-proxy:
- Its OpenRC service (default runlevel; rehearsal 5 shows it started) runs
  `-config /etc/dnscrypt-proxy/nitrux-dnscrypt-proxy.toml`.
- That toml has `listen_addresses = ['127.0.0.1:5353', '[::1]:5353']`.
- NetworkManager runs dnsmasq (`dns=dnsmasq`), on 127.0.0.1 and ::1 port
  53. Its drop-in `/etc/NetworkManager/dnsmasq.d/05-dnscrypt-proxy-conf.conf`
  forwards to `server=127.0.0.1#5353` and `server=::1#5353`.

avahi binds `0.0.0.0:5353` and `[::]:5353`. When that fails it warns about
"another mDNS stack" and tries again with SO_REUSEADDR. That only works if
the other socket set SO_REUSEADDR too. dnscrypt-proxy is a Go program, and
Go sets it on UDP sockets only for multicast addresses, so both families
fail.

**Nothing else in the image answers mDNS**, so nothing publishes
`<hostname>.local`. The image's squashfs (listing and `/etc`) has:
- no avahi-daemon, mdnsd, mDNSResponder, systemd-resolved or kdeconnectd;
- only avahi's client libraries (libavahi-client3, -common3, -glib1), which
  need a daemon;
- pipewire's module-zeroconf-discover (an avahi client), KF6 DNSSD, and an
  AppArmor profile `usr.sbin.mdnsd` with no `/usr/sbin/mdnsd` behind it;
- `hosts: files dns` in nsswitch (no nss-mdns);
- no other use of 5353 in `/etc` (dnsmasq.conf's `#port=5353` is a
  comment).

**The choice.** Keeping avahi and moving dnscrypt-proxy is the smallest
correct change; accepting another responder isn't possible, since there is
none. The two cannot share the port: avahi binds every address, and
dnscrypt-proxy's socket refuses a second binder. So the bootstrap's
`dnscrypt_move_port` moves dnscrypt-proxy to port 5335, on the same
loopback addresses, in both files:
- `listen_addresses = ['127.0.0.1:5335', '[::1]:5335']`;
- `server=127.0.0.1#5335` and `server=::1#5335`.

It starts only from exactly the lines Nitrux 7.0.0 ships (5353 in no other
line, 5335 in none), rewrites each file in place, and stops the run on
anything else.

Nothing else changes: DNS still goes dnsmasq → dnscrypt-proxy on
loopback, and NetworkManager's `98-set-dnscrypt-relay` rewrites only the
toml's anonymized-DNS block, so it keeps the new port. This is
BackShot1's only change to Nitrux's own configuration. A restore copies it
back like any other file. A Nitrux update that replaces the toml or the
drop-in would put dnscrypt-proxy back on 5353 and stop avahi again.

**What the rehearsal now shows:**
- A check at each boot: every UDP socket on 5353 is avahi-daemon's (the
  `ss -ulpn` lines are printed), and the two files name 5335 and not 5353.
- `NAME-avahi.txt` also has:
  - `ss` for UDP and TCP 5353 and UDP 5335;
  - the 5353 sockets in `/proc/net/udp{,6}`, traced by socket inode to the
    owning processes and their command lines (in case `ss -p` falls short);
  - `getent hosts <hostname>.local`;
  - dnscrypt-proxy's listen line, dnsmasq's server lines, and the
    dnscrypt-proxy service's status.

## What rehearsal 6 showed (2026-12-15)

Moving dnscrypt-proxy worked: avahi-daemon starts, and every install and
boot check passes. Only bs1-adopt failed, for two reasons.

1. **The wrong LUKS family.** adopt recorded `family=own` ("every LUKS
   volume unlocks with no one typing"). But GRUB asks for the passphrase:
   `GRUB_ENABLE_CRYPTODISK=y`, and `/boot` is inside the LUKS root. The
   right record is family A, initramfs-tools, GRUB's reason first, as on
   Peppermint, which has the same layout.

   bs1-common's `grub_luks_boot` decides this. It runs `findmnt -T
   /boot/grub` and walks that source down with `lsblk -s` to a LUKS
   mapping. On Nitrux, `/` is the overlay, and its source is the word
   `overlayroot`, not a device, so nothing was found.

   The fix: when that source isn't a device, `/boot/grub` is on an overlay
   whose lowerdir is `/media/root-ro` (`GRUB_OVERLAYROOT_LOWER`), and the
   lower has a `grub.cfg` there, the source is taken from
   `/media/root-ro/boot/grub` instead: `luks-<NX_ROOT>`, on nvme0n1p2.
   GRUB reads the real root, not the overlay. Both users of the function
   get the fix: adopt's `lk_grub_luks` (family A, GRUB's reason first) and
   `unlock_mode` (bs1-verify, the backup's evidence: attended).
2. **The write-through.**
   - `cp` skipped `/etc/hostname` and `/root/.ssh/authorized_keys` "as it
     was replaced while being copied". It was copying from the merged
     view, which reports the lower's inode numbers, into that same lower.
   - Remounting `/media/root-ro` ro failed: "mount point is busy".

   So adopt exited 1, and the second run did too. Now:
   - `ovl_apply` copies from the overlay's upper
     (`/media/root-rw/overlay/<path>`), the bytes and metadata adopt
     wrote, and never reads the merged view.
   - A file the lower already has with the same bytes, mode and owner is
     left alone. A second adopt rewrites its files with the same content,
     so its write-through prints and changes nothing.
   - After each copy, `ovl_same` checks that the lower's file matches the
     upper's (cmp, mode, owner; a link's target), and that a whiteout's
     file is gone. adopt's status depends only on that.
   - A failed ro remount is a warning. `/media/root-ro` then stays rw
     until the next boot, which mounts it ro again. Nitrux's own
     `overlayroot-chroot` leaves it the same way. Nothing is killed to
     free it.
   - An overlay with `metacopy=on` is refused, because its upper's files
     may hold no data. Nitrux's has no metacopy (its options:
     `lowerdir=/media/root-ro,upperdir=/media/root-rw//overlay,...,uuid=on`).

The unit tests are in `testvm/test2/tests/test_bs1_nitrux.py`:
- `GrubOverlayroot`: the lower's LUKS root is found; the lowerdir may have
  a trailing slash; another overlay, no overlay, an unencrypted lower or
  no grub.cfg in the lower finds nothing; `lk_grub_luks` puts GRUB's
  reason first.
- `WriteThrough`: the upper's bytes are copied, not the merged view's;
  identical files are left alone; a second run prints and changes
  nothing; a skipped copy fails; a busy ro remount only warns; metacopy
  is refused.

## Rehearsal PASS (gate item 2, 2026-12-15)

Rehearsal 7, commit c51b7e33, on czerny under `cmp-run.sh --reserve 9 10`
(`WEAR_TAG=nitrux:rehearse`, the disk on `/bkoscratch/nitrux-wt`), the
rescue image a copy of the 2026-12-11 `make-img.sh --test` image
(`/bkoscratch/rebuild-inputs/nitrux-rescue/rescue-test.img`): **PASS**, 59
checks. Logs: czerny `/bkoscratch/nitrux-wt/run7/` (runs 1-6 beside it).

| run | commit | result |
|---|---|---|
| 1 | b5ac25f2 | stopped before the erase: the kpmcore pin named `libkpmcore12` (the image has `libkpmcore13`) |
| 2 | 677397a7 | installed to the bootloader; stopped at the `.deb` identity check (`dpkg-deb -f` prints field names for two fields) |
| 3 | 88e756b1 | installed; the last self-check took 42_nx_rescue's entry (no overlayroot, by design) for a fault |
| 4 | a053d450 | **first boot**: GRUB opens the argon2id root (one prompt, SSH at 146 s), the initramfs asks nothing, dmcrypt opens /home and /var/lib; FAILs: the fstab check read overlayroot's rewrite, avahi didn't start, bs1-adopt's writes were in the tmpfs |
| 5 | 69d7e381 | fstab ok; avahi: UDP 5353 already bound |
| 6 | b5d983b7 | avahi ok (dnscrypt-proxy moved to 5335); bs1-adopt: family "own" (GRUB's prompt missed under the overlay), write-through skipped two files |
| 7 | c51b7e33 | **PASS**: install, first boot, bs1-adopt twice (family A, initramfs-tools, GRUB's reason first; the second run changes nothing), the drive-less boot (UNLOCK=attended; adopt's record and files still there after the reboot, and in `/media/root-ro`) |

What BackShot1's install changes in a stock Nitrux (the bootstrap's
deviations, all for BackShot1's access): openssh-server (+ client,
sftp-server, libwtmpdb0) and avahi-daemon (+ libavahi-core7, libdaemon0)
from the image's own Debian snapshot, installed before `undebianize`; an
OpenRC `ssh` and `avahi-daemon` service; root's key and the fixed host key;
**dnscrypt-proxy moved from 127.0.0.1/::1 port 5353 to 5335** (its toml
and NetworkManager's dnsmasq drop-in), so avahi can bind 5353. A Nitrux
update that replaces either file puts dnscrypt-proxy back on 5353 and
avahi stops starting; BackShot1 then needs the address instead of
`nxtest.local`.

## bko-holt support (N3, gate item 3, 2026-12-15, commit f3f285c4)

`crate::nitrux` (dump), `load/nitrux.rs` (the boot stage), the scenario
`holt/src/scenarios/nitrux.rs` (rehearsal 7's machine in small: its GPT,
LUKS2 headers, XFS and f2fs superblocks, mountinfo, fstab, crypttab,
grub.cfg and NVRAM entry).

### What dump records

- **Detection:** `ID=nitrux`. Under NX Overlayroot (`/` an overlay whose one
  lowerdir is `/media/root-ro`, that mounted, `overlayroot=tmpfs...` the
  last `overlayroot=` on `/proc/cmdline`) `boot.nitrux.mode` is
  `overlayroot`. Booted with `overlayroot=disabled` (or no overlay at `/`)
  it is `plain`, read as any system; opened by `source open`, `offline`.
  An overlay `/` that isn't overlayroot's tmpfs over `/media/root-ro` is
  refused. The kernel line is the whole of overlayroot's configuration:
  Nitrux's fork of the init-bottom script reads a builtin empty value and
  then `/proc/cmdline`, no `/etc/overlayroot.conf`.
- **The tree:** `backup_sources` is `/` (read from `/media/root-ro`, its
  `from`; its note says the merged `/` and the tmpfs upper are never read
  and this boot's unsaved changes aren't in the backup, Decision 4),
  `/boot/efi`, `/home`, `/var/lib`. mountbinds' `/Users` and `/System/*`
  are dropped (a bind of a filesystem outside those four is refused: the
  generic code took `/Users`, a bind of `/home` with root `/`, for a source
  of its own). Under overlayroot, a mount inside the real root
  (`/media/root-ro/...`) of one of the four is dropped too: NUTS's agent
  mounts NX_HOME and NX_VAR_LIB at `/media/root-ro/home` and `/var/lib` in
  overlayroot-chroot and may leave them, and the generic code would read
  them a second time and restore them into the XFS's own empty
  directories; one of another filesystem is refused. Each of the four
  missing is a refusal, and so is a `/` that isn't XFS. `/home/.nuts` is in `/home` and kept whole (Decision 3).
- **fstab, crypttab, `/etc/conf.d/dmcrypt`** are read from
  `/media/root-ro/etc/` under overlayroot (`nitrux::real_path`, three
  one-line hunks in report.rs), so `storage.fstab` is the installer's.
- **NUTS** (nuts-cpp a96f222d, read for the review): `applyUpdate` runs
  only in `nuts-helper` (the D-Bus service
  `/usr/lib/x86_64-linux-gnu/libexec/nuts-helper`, ISO squashfs). It
  creates `/var/run/nuts-cpp.lock` (`/run`; an empty file, no pid) first
  and removes it on every return of the function, failure or success; only
  `nuts-agent` (argv[0] `/usr/sbin/nuts-agent`, run as
  `overlayroot-chroot /usr/sbin/nuts-agent /run/nuts-agent-params.ini`, so
  under a shell whose argv[1] is overlayroot-chroot) writes the real root
  and `/var/lib`. The helper's signal handler doesn't remove the lock, so a
  helper killed part-way leaves it until the next start (NUTS itself then
  refuses to run). So: a running `nuts-agent` is a refusal; the lock with
  `nuts-helper` or `overlayroot-chroot` alive is a refusal; the lock with
  neither alive is stale and only a warning (nothing can be writing, and a
  refusal would block every dump until a restart). An idle `nuts-helper`
  without the lock is nothing. Warnings, not refusals: an
  `overlayroot-chroot` session without the lock (the real root writable),
  a running `xfsdump` (the helper's backup step before `applyUpdate`,
  writing under `/home/.nuts`, which the lock doesn't cover: the backup
  could hold that dump half-written), and
  `/run/nuts-cpp-pending-reboot`. Only live, not on `source open`.
- **No dpkg database** (undebianize): `boot.packages` is empty and nothing
  is said of it; no dump or load code takes an empty package list for
  damage (`boot::installed_packages` falls through; reformat's package use
  isn't reached, `--reformat` is refused for Nitrux).
- **`boot.nitrux`:** `mode`, `overlayroot` (the kernel line's value),
  `lower`, `root_uuid`, `root_label`, `root_luks_uuid`, `home_uuid`,
  `var_lib_uuid`, `home_label`, `var_lib_label`, `esp_uuid`, `grub_efi` (`EFI/Nitrux/grubx64.efi` on the
  ESP), `nuts` (what of NUTS was seen) and `refusals`.
- A warning when the LUKS2 headers aren't kept (`--keep-luks-header`),
  as for deepin: load then makes each container anew with the same UUID,
  the given passphrase and a keyslot for `/crypto_keyfile.bin`.

### What load does

- Partition, LUKS2 (`--uuid` and the source's cipher, sector size, offset,
  argon2id costs), mkfs and mount: the generic paths, unchanged. The plan
  for rehearsal 7's dump: `mkfs.xfs ... uuid=<NX_ROOT's> ... -L NX_ROOT`,
  `mkfs.f2fs -U <uuid> -l NX_HOME -O
  encrypt,extra_attr,inode_checksum,sb_checksum,compression` (every on-disk
  feature run 7's superblocks list; `pin_file` in
  `/sys/fs/f2fs/*/features` is the kernel's, not an on-disk bit), the ESP
  with its volume id, mounts with fstab's options.
- **Boot stage** (`nitrux_boot`): no chroot, no `update-initramfs`, no
  `update-grub`, no `grub-install`, no `--rbind` mounts. The restored
  `/crypto_keyfile.bin` gets its keyslot in each container load made anew
  (`restored_key_files`: `cryptsetup luksAddKey` from the rescue system,
  then the temporary key removed; nothing with kept headers). A check
  script (`check_script`, warns) fails the stage when:
  - nothing is mounted at `/`, `/home` or `/var/lib` in the target, or
    the filesystem there hasn't the dump's UUID or label (NUTS finds
    NX_ROOT, NX_HOME and NX_VAR_LIB by label, the rescue entry NX_ROOT);
  - `grub.cfg` is missing, or has no entry as 10_linux writes it: inside
    the entry a `cryptomount -u` of the root's container (dashed or
    GRUB's dashless form; the one before every entry, the font block's,
    doesn't count), and a `linux` line with `root=UUID=<root>` whose
    **last** `root=` is that or `/dev/mapper/luks-<container>` with
    `cryptdevice=UUID=<container>:` beside it. The booted root is the last
    `root=` (initramfs-tools' init takes the last), and on run 7 that is
    the mapper, after 10_linux's own `root=UUID=`. The Intel Xe entry
    (`root=UUID=` but no `cryptomount`) doesn't count. Unencrypted: an
    entry with `root=UUID=<root>`.
  - an entry that starts this system (its `linux` line names the root by
    UUID, label or container mapper, or it `search`es for the root's UUID
    or label) has another last `root=`, or a kernel or initramfs that isn't
    a non-empty file on the restored `/` (`($root)/...` and quoted paths
    are read as on `/`; another device's or one with a variable is only
    warned of);
  - `EFI/Nitrux/grubx64.efi` isn't on the ESP.
  Another system's entries (os-prober's: Nitrux ships
  `GRUB_DISABLE_OS_PROBER=false`; 40_custom's) are warnings only: their
  missing files, their `search` for another filesystem. Then the
  source's NVRAM entry (`Nitrux`, `\EFI\Nitrux\grubx64.efi`, unless
  `--no-nvram`), the log to `/var/log/bko-holt`, and the common tail.
- **Refused in the plan:** the dump's refusals, BIOS boot, `--new-uuids`
  (Decision 5), a dump without `boot.nitrux`, fstab's `/`, `/home`,
  `/var/lib` on a filesystem whose UUID isn't the one in `boot.nitrux`,
  any of the four missing from `backup_sources`, and a dump that found no
  `EFI/Nitrux/grubx64.efi` on the ESP (load installs no GRUB).

### Shared files changed (each a small hunk)

- `holt/src/osrel.rs`: the `SUPPORTED` row (after Void Linux: the tests
  pin the order of some neighbours) and an os-release test.
- `holt/src/lib.rs`: `mod nitrux`, `nitrux::refusal` in dump's refusal
  chain.
- `holt/src/report.rs`: fstab, crypttab and dmcrypt read through
  `nitrux::real_path`; `nitrux::read` after deepin's; the LUKS header
  warning; `nitrux::add_to_boot`.
- `holt/src/load/mod.rs`, `holt/src/load/commands.rs` (`boot_stage`
  dispatch), `holt/src/load/reformat.rs` (`--reformat` refused for Nitrux,
  like deepin).
- `holt/src/scenarios.rs`: `mod nitrux` and the `nitrux` dump in `DUMPS`
  (fit tests over every dump).
- `holt/README.md`: Nitrux 7 in the list of supported systems (its test
  holds the list to `SUPPORTED`).

### Review findings, fixed (adversarial review of f3f285c4)

1. The check required every grub.cfg entry's kernel and initramfs on the
   restored `/`. A multi-boot Nitrux (os-prober on) has entries whose files
   are on another disk; the check failed, the NVRAM entry was never made,
   and with no fallback loader the disk wouldn't boot. Now only Nitrux's
   own entries' files are required; others' are warnings (a scenario test
   with os-prober's entry, and a 40_custom one with quoted `($root)`
   paths). The earlier test's "Other" entry used Nitrux's own kernel path,
   which hid it.
2. Under overlayroot, a mount inside `/media/root-ro/` (NUTS's agent's
   NX_HOME and NX_VAR_LIB) stayed a source of its own: `/home` read twice,
   restored into the XFS. Now dropped when it is one of the four
   filesystems, refused otherwise (scenario test).
3. `root_label` was recorded but not checked: the check compares the
   labels of `/`, `/home`, `/var/lib` (`home_label`, `var_lib_label` added
   to `boot.nitrux`).
4. `grub_efi=false` failed only late in the boot stage: now a plan problem.
5. The `root=UUID=` and `cryptomount` checks were met by the Xe entry or
   the font block alone: now required in one entry, with the last
   `root=` and `cryptdevice=` checked (above).
6. An empty `findmnt` answer was skipped: now "nothing is mounted at ...",
   a failure (tested with a findmnt stand-in).
7. `overlayroot=` only from the kernel line: checked against the fork's
   init-bottom script, which reads no config file (above); nothing to change.
8. NUTS: checked against nuts-cpp's source (above). A lock with no NUTS
   process alive is now a warning, not a refusal; `xfsdump` and an
   `overlayroot-chroot` session are warnings.

### Restore output

None changed for any existing system: every hunk is behind `ID=nitrux`.
For Nitrux, nothing differs from the generic path except that nothing is
regenerated. One open item that affects Nitrux's restore output and is
not changed here:

- **f2fs per-file compression flag (`chattr +c`, `FS_COMPR_FL`).** /home
  and /var/lib are mounted with `compress_algorithm=zstd:6` and no
  `compress_extension`, so only files and directories flagged `+c` are
  compressed. Both archivers record the flag (restic-bko's
  `flags_linux.go`, rustic_core's `osattrs/linux.rs`) and set it after the
  data (rustic's late flags); f2fs refuses `+c` on a regular file that
  already has data (EINVAL), so such a file would come back with its
  contents intact but without the flag (and uncompressed), with an archiver
  warning. Whether a stock Nitrux has any `+c` file is unverified (run 7
  has no `lsattr` output): N4 should run `lsattr -R /home /var/lib` on the
  testbed before and after. If any appear, fixing it is an archiver change
  (set `FS_COMPR_FL` on an empty file before its data on f2fs) that needs
  the user's approval and an fsmeta/judge comparison.

### Tests

`holt/src/nitrux.rs` (kernel line, which root, binds), `osrel::tests::nitrux`,
and six scenario tests: the dump's tree and records (and the real root's
crypttab read when the merged one differs), the refusals (lock by both
paths with nuts-helper or overlayroot-chroot alive, nuts-agent, another
overlay, no `overlayroot=`, `/var/lib` unmounted, another filesystem inside
`/media/root-ro`; a stale lock, an overlayroot-chroot session, xfsdump and
a pending reboot only warn; NUTS's agent's mounts dropped), overlayroot=disabled, the plan
(LUKS UUIDs, mkfs lines, mounts, a boot stage with no chroot or
regeneration, the key file's keyslots, the NVRAM entry, `--no-nvram`), the
plan's refusals (`--new-uuids`, no `boot.nitrux`), and the check script
run on restored trees with a findmnt stand-in (whole; each of kernel,
initramfs, GRUB, grub.cfg missing; no 10_linux entry by the root's UUID;
the entries opening another container; another last `root=`; no
`cryptdevice=`; GRUB's dashless UUID; `/var/lib` unmounted, another
filesystem at `/home`, another label at `/`; os-prober's and a 40_custom
entry: warnings, the custom entry's files still required). Not tested: `source open` of a Nitrux
disk (mode `offline`), and a plain (unencrypted) install.

Results: `testvm/holt-warm test osnitrux` (chopin, Rust 1.94.1), every
target green: the library's 1771 tests, golden_plans, plan_json,
redact_dumps, readme and the rest.

## HoltTest (N4)

HoltTest1 (`ht1.sh`) of a Nitrux 7 guest, run by hand from the -wt copy,
with its fsmeta/judge comparison, for the user's approval. Prepared
2026-12-15. Nothing is run by the session that wrote this: the user runs
the commands below. The NUTS rescue-entry check of Decision 3 (the rollback
dump in `/home/.nuts/xfs` still restores) isn't part of this run and is
still open.

### What was added

- **`testvm/make-nitrux.sh NAME ISO TEST_IMG OUT_DIR`** builds the guest
  `nitrux7`. It runs the rehearsal (`realworld/nitrux-bootstrap-qemu.sh`,
  the whole N2 cycle: install from the rescue stick, first boot, bs1-adopt
  twice, the drive-less boot, PASS). As with deepin25, the guest is the
  NVMe disk as that last boot left it, so it is the system BackShot1 backs
  up on a testbed. OUT_DIR gets:
  - `nitrux7.qcow2`, the 40 GiB NVMe disk, serial BKONXTEST. A qcow2
    snapshot `fresh-install` is taken after the check boot.
  - `console-passphrase`, the rehearsal's LUKS passphrase. GRUB asks for
    it, and `ht1.sh`/`console-boot.py` type it.
  - `uefi-vars.fd`, the rehearsal's OVMF store with grub-install's entry
    `Nitrux`. There is no EFI/BOOT fallback, so the disk boots only this
    way, as on a testbed.
  - `vm-run-options`: `--uefi --no-secure-boot --guest-vars uefi-vars.fd
    --disk-bus nvme --disk-serials BKONXTEST --memory 4096`.
  - `id_ed25519` (root's key) and the logs and records.

  It then does one check boot the way `ht1.sh` boots the guest
  (`--snapshot`, the passphrase typed at GRUB) and writes
  `check-boot.txt`. It notes whether efivarfs is mounted at boot:
  `ht1.sh`'s NVBOOT runs efibootmgr without mounting it, so without it
  that check compares nothing. The boot must show:
  - BootCurrent on the `Nitrux` HD() entry;
  - OpenRC in the default runlevel;
  - the overlay `/` over the XFS NX_ROOT, f2fs NX_HOME and NX_VAR_LIB, the
    ESP and swap;
  - all four crypttab volumes open;
  - scp working;
  - GRUB asking for the passphrase once;
  - every tool `ht1.sh`'s checks run.

  The check boot also records root's login shell and
  `compare/boot-state.sh`'s view (`check-bootstate.txt`). **`lsattr.txt`**
  holds `lsattr -R -a` over `/home`, `/var/lib` (f2fs) and
  `/media/root-ro` (XFS): every entry with a flag other than `e`, and a
  summary per tree (entries, flagged entries, entries with `c`). This is
  the f2fs `+c` check that "Restore output" above asks for; a `c` there
  is also echoed into `check-boot.txt` as a note.
- **`testvm/vm-mount`** had a real break: Nitrux's fstab names `/`,
  `/home` and `/var/lib` by Calamares' `/dev/mapper/luks-UUID`, which are
  the guest's names, not the host's. Only `/` was mounted (by the root
  fallback). `/home` and `/var/lib` were skipped with a message, so
  `ht1.sh`'s backup, its fsmeta records and the restored side's mount
  would all have missed them. The fix applies only on `ID=nitrux`. A
  `/dev/mapper/NAME` is taken as the volume `--key` opened for the
  guest's crypttab line NAME, whose source is resolved among the image's
  partitions. vm-mount then requires `/home`, `/var/lib` and `/boot/efi`
  to be mounted (as for deepin) and prints a Nitrux line. NX_ROOT is at
  `/` as it is on disk, which is what bko-holt's dump backs up as `/`
  (`/media/root-ro` on the running system).
- **`ht1.sh`'s BOOTSTATE** on OpenRC had two bugs that are fixed for every
  OpenRC guest:
  - A supervise-daemon service shows `[  started 00:00:27 (0) ]` (uptime,
    restarts). That did not match `\[ *started *\]`, so it printed as
    "down" on both sides. Nitrux 7 runs most of its services that way
    (dbus, NetworkManager, elogind, greetd, agetty...), and those lines
    hid any real failure among them.
  - A `Stacked Runlevel: async` line was read as a service ("down
    Stacked"). It is now skipped; its services count in the runlevel they
    are stacked on.

  Neither change alters a guest whose services all show a plain
  `[ started ]`. Elsewhere, a supervised service that was "down" on both
  sides now shows as started.
- Tests: `testvm/test2/tests/test_nitrux_ht1.py` covers vm-mount's Nitrux
  branch over stubs (the mapped volumes; another ID as before; a volume
  not opened fails; a mapping name not in crypttab), BOOTSTATE on
  Nitrux's rc-status, and the lsattr filter. `test_deepin_tree.py`'s
  wiring test now stubs `guest_file`.

**Harness re-key.** `vm-mount` and `ht1.sh` are inputs of the holt spec's
`harness` (testvm/test2/holt/spec.json). When this branch merges, every
linux HoltTest cell is re-keyed and is due again. That is the main
machine's call at merge time.

### Room

The guest holds about 7.6 GB: / 6.9G, /home 431M, /var/lib 313M (run 7).

- **Build:** `--reserve 9 10`, the rehearsal's own figure. Its work dir
  (the stick's copy, the fake mybig512 with the 2.8 GB ISO) is in TMPDIR
  in the RAM disk. The install VM has 8 GiB. The NVMe disk (about 9 GiB
  written, incompressible LUKS data) goes to OUT_DIR on /bkoscratch.
  Takes about 25-30 minutes.
- **HoltTest:** `--reserve 15 5`. The run's dir R is in the RAM disk and
  holds:
  - the rustic-bko repo, about 3.5-4 GB;
  - the restored `dst-0.qcow2`, about 8-8.5 GB of LUKS data that doesn't
    compress;
  - the source's and the rescuer's overlays, under 1 GB;
  - the records.

  Memory: the guest's QEMU is 4 GiB plus overhead, the rescuer's 3 GiB
  (not at the same time), and the host's cryptsetup opens take 1 GiB of
  argon2id each, briefly. Only the big hosts fit this with
  `--needs rescuer-uefi --needs debs` (chopin, cinqcent on 2026-12-15).
  `HT_RAM=0` under `cmp-run.sh --reserve 0 5` puts R on /bkoscratch
  instead, for any host with about 25 GB free there.
  For the main machine's `ram-sizes.tsv` row, measure the run (pep1's
  formula: ceil(1.10 x peak + 0.25)).

### Commands, in order

From Bigfoot, in `~/git/backotter-os-nitrux` at this branch's head (clean).
One host does all of it, because the guest dir is local to it.

```
# 1. A host with room for the run (and so for the build); check the port is free there.
H=$(testvm/pick-host --reserve 15 5 --needs rescuer-uefi --needs debs) && echo "$H"
ssh "$H" 'ss -ltn | grep -E ":2698\b" || echo port-free; ls -d /bkoscratch/holttest1d/nx1 2>/dev/null'

# 2. The inputs, from czerny (through Bigfoot: the hosts needn't reach each other).
ssh "$H" 'mkdir -p /bkoscratch/nitrux-wt/inputs /bkoscratch/nitrux-wt/vms'
scp -3 m@czerny.local:/bkoscratch/rebuild-inputs/nitrux7/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso \
    m@czerny.local:/bkoscratch/rebuild-inputs/nitrux-rescue/rescue-test.img "$H":/bkoscratch/nitrux-wt/inputs/

# 3. The -wt copy.
rsync -a --delete --exclude .git --exclude target ./ "$H":backotter-work/nitrux-wt/

# 4. bko-holt from the -wt copy (a few minutes).
ssh "$H" 'mkdir -p /mnt/bko-ram/nitrux-holt && cd ~/backotter-work && WEAR_TAG=ht1:nx1:build-linux ./cmp-run.sh --reserve 3 4 env TMPDIR=/mnt/bko-ram/nitrux-holt HOLT_SRC=$HOME/backotter-work/nitrux-wt/holt HOLT_OUT=/bkoscratch/nitrux-wt/holt-bin HOLT_LOGS=/bkoscratch/nitrux-wt/holt-logs ~/backotter-work/nitrux-wt/testvm/holttest1d/build-holt.sh linux; rm -rf /mnt/bko-ram/nitrux-holt'

# 5. The guest (25-30 min); wait for "Done:" in the log.
ssh "$H" 'cd ~/backotter-work && WEAR_TAG=nitrux:guest setsid -f ./cmp-run.sh --reserve 9 10 env TMPDIR=/mnt/bko-ram ~/backotter-work/nitrux-wt/testvm/make-nitrux.sh nitrux7 /bkoscratch/nitrux-wt/inputs/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso /bkoscratch/nitrux-wt/inputs/rescue-test.img /bkoscratch/nitrux-wt/vms/nitrux7 >/bkoscratch/nitrux-wt/make-nitrux.log 2>&1 </dev/null'
ssh "$H" 'tail -n 25 /bkoscratch/nitrux-wt/make-nitrux.log'
ssh "$H" 'cat /bkoscratch/nitrux-wt/vms/nitrux7/check-boot.txt | grep -E "^(ok|FAIL|note)"; grep -E "^summary" /bkoscratch/nitrux-wt/vms/nitrux7/lsattr.txt'

# 6. HoltTest1, run nx1 (about an hour).
ssh "$H" 'test -e ~/backotter-work/vms/nitrux7 || ln -sn /bkoscratch/nitrux-wt/vms/nitrux7 ~/backotter-work/vms/nitrux7; cd ~/backotter-work && WEAR_TAG=ht1:nx1:nitrux7 HT_PORT=2698 HT_HOLT_BIN=/bkoscratch/nitrux-wt/holt-bin setsid -f ./cmp-run.sh --reserve 15 5 sudo -E ~/backotter-work/nitrux-wt/testvm/holttest1d/ht1.sh nitrux7 nx1 >/bkoscratch/nitrux-wt/ht1-nx1.log 2>&1 </dev/null'
ssh "$H" 'tail -n 5 /bkoscratch/nitrux-wt/ht1-nx1.log'
```

- **Step 1.** If no big host is free, use `pick-host --reserve 0 5
  --needs rescuer-uefi --needs debs` and add `HT_RAM=0` to step 6's
  environment, with `--reserve 0 5`. The build (step 5) still needs its
  `--reserve 9 10`.
- **Ports.** 2698 is the by-hand port no doc uses (2690-2697 are taken
  in other OS docs). A run with `RUN=debug` also takes 2699.
- **Step 4.** build-holt.sh puts the binary at `HOLT_OUT/bko-holt`, which
  `HT_HOLT_BIN=DIR` takes for linux (ht1-lib.sh's `ht_holt_pick`).
  `HT_HOLT=/bkoscratch/nitrux-wt/holt-bin/bko-holt` is the same file
  (Peppermint's pep1 used it).
- **A failed guest build** leaves `OUT_DIR/failed-<time>/` and
  `internal.qcow2`. Move both away before building again.
- **Afterwards,** remove the `vms/nitrux7` link unless the main machine
  takes the guest, and `/bkoscratch/nitrux-wt` on `$H` once it is
  approved. A by-hand run writes a HoltTest1 row (rule test1) to that
  host's ledger. No cell reads it.

### What to look at

The records are in `/bkoscratch/holttest1d/nx1/nitrux7/` on `$H`:
- `report.txt`: every phase ok.
- `logs/fsjudge.txt`: `judge.py fs` over fsmeta's records.
- `logs/judge.txt`: the dumps.
- `logs/fsmeta-compare.txt`: the raw comparison.
- `dumps/`, and `logs/backup-mount.log` (vm-mount's Nitrux line must be
  there, with no "skipping /home" or "skipping /var/lib").

To run the judges again:

```
K=/bkoscratch/holttest1d/nx1/nitrux7
python3 testvm/holttest1d/judge.py fs testvm/compare/fsmeta.py $K/src-meta.json.zst $K/dst-meta.json.zst
python3 testvm/holttest1d/judge.py $K/dumps/src.json $K/dumps/dst.json
```

**What a pass should look like:**

- **fsjudge:** no DIFF. The only `boot stage` line is
  `^var/log/bko-holt(/|$)` (load's log). Nitrux's boot stage regenerates
  nothing: no initramfs, no grub-mkconfig, no grub-install. A `boot
  stage` line for `boot/`, `boot/grub`, the ESP's `EFI/` or
  `var/lib/initramfs-tools` would be unexpected, even though BOOT_STAGE
  excuses it, and must be explained.
  - The tree compared is NX_ROOT at `/`, `/home`, `/var/lib` and the ESP.
    `/home` and `/var/lib` were missing before the vm-mount fix.
  - Inode flags are compared. A file that lsattr.txt shows with `c` would
    come back without it (see "Restore output"): a DIFF on its flags, and
    a warning in `logs/restore.log`. That is the archiver change to ask
    the user about, not a judge rule.
- **judge (dumps):** like pep1's. The LUKS containers are new (same UUID,
  the passphrase and `/crypto_keyfile.bin` slots, the source's argon2id
  costs). Their headers aren't kept, as in BackShot1 (only sysupdate and
  deepin keep them), and bko-holt's header note says so. Nothing else
  may differ.
- **The restored boot:** same as the source's:
  - GRUB asks once, and `console-boot.py` types the passphrase.
  - The initramfs opens `/` and swap by the key file, and OpenRC's
    dmcrypt opens `/home` and `/var/lib`.
  - NVBOOT boots the same `Nitrux` entry from the source's store copy.
    load ran with `--no-nvram`; the restored ESP keeps the source's
    PARTUUID.
  - `bootstate same`, with OpenRC's services now read as started, including
    supervised ones.
  - The keyfiles check passes for all four crypttab lines.
  - HEALTH passes: findmnt `--verify`, fstab's mounts, swap, crypttab
    open, `/var/log/bko-holt/load.log`.

**Known weak spots:**

- The serial "Please unlock disk" check is vacuous: Nitrux's kernel line
  has no serial console, so the initramfs never prints there.
- console-boot.py presses Enter after 30 s of quiet (up to 3 times) while
  GRUB derives its key. An Enter at GRUB's prompt after a wrong derivation
  would be a second try, which the logs would show as a second "Enter
  passphrase".
- `ht1.sh`'s guest wait is 600 s against GRUB's 141-146 s in run 7.
- `check-boot.txt` records root's login shell. If it isn't a POSIX sh or
  bash (the tester's is zsh), `ht1.sh`'s ssh snippets could misbehave, and
  the first run will show it.

### What only the main machine can do

An OS branch publishes and registers nothing. As for Peppermint
(docs/design/peppermint.md):

- `vm-store publish nitrux7` through Chopin.
- `testvm/rebuild-one.sh`'s recipe (`make-nitrux.sh nitrux7 ISO IMG W`,
  reserve 9 10).
- `testvm/test2/classes.json` (the holt family, the UEFI list).
- `testvm/test2/holt/spec.json`, an entry with kind linux, firmware uefi,
  harness `nvboot-efivars.sh` and `console-boot.py`.
- `testvm/test2/guest/spec.json`.
- `testvm/test2/estimates.tsv`.
- `testvm/holttest1d/ram-sizes.tsv`, a row of D 15 and M 5 until measured.
- The holttest1d README row.
- `testvm/test2/batches/holttest1all.batch`.
- `testvm/test2/holds.json`, until its corpus dump is added.
- `testvm/janitor-rules.tsv` for `/bkoscratch/nitrux-wt`.

## HoltTest run nx1 (czerny, 2026-12-15): FAIL on one cause

Guest `nitrux7` built by `make-nitrux.sh` on czerny (install 630 s, check
boot ok, SSH at 140 s; `/bkoscratch/nitrux-wt/vms/nitrux7`), this branch's
bko-holt 0.2.6 built from 9abbc8d5 + aa44d6ea (`build-holt.sh linux`, Rust
1.94.1), ht1.sh under `cmp-run.sh --reserve 0 5` with `HT_RAM=0` (no host
had 15 GiB of RAM disk free), `HT_PORT=2698`. Records:
`czerny:/bkoscratch/holttest1d/nx1/nitrux7/`; Test2 ledger row
`czerny-20261215T172434Z-e0d8fde9`. Peak: disk 9.6 GiB, memory 4.0 GiB anon.

- PASS: source boot through its NVRAM entry, dump, rustic-bko backup
  (2.7G), the three refusals, the dry run, every load stage (partition,
  assemble, format, mount, restore, boot, close), the restored disk booting
  alone through the source's NVRAM entry `\EFI\Nitrux\grubx64.efi`, boot
  state as the source's (openrc), crypttab's key files and the passphrase
  opening all four containers, health (5 fstab mounts, swap, 4 LUKS open).
- **fsmeta: 0 differences**, 3 from the boot stage (`var/log`,
  `var/log/bko-holt`, `var/log/bko-holt/load.log`): Nitrux's boot stage
  regenerates nothing, as designed.
- **lsattr** (the build's `lsattr.txt`): no file with f2fs's `c` on /home,
  /var/lib or the XFS root; the only flags are f2fs's own `N` (inline
  data) and `I` (indexed directory), which a user can't set and the
  filesystem makes itself. Open question 1 of N3 doesn't arise on a stock
  install.
- **FAIL: the dumps differ in 12 fields**, all the same: in each of the
  four containers, keyslot 1 (the `/crypto_keyfile.bin` slot load adds
  with `luksAddKey`, the header not being kept) has cryptsetup's benchmarked
  argon2id cost on the rescue VM instead of the source's: `kdf_cpus` 4 → 2,
  `kdf_memory` 1048576 → 903636..1008661, `kdf_time` 5 → 4. Keyslot 0 (the
  passphrase, made by `luksFormat`) already has the source's cost
  (`--pbkdf-memory`, `--pbkdf-parallel`, `--pbkdf-force-iterations`,
  holt/src/load/commands.rs:3362-3373). `restored_key_files`
  (commands.rs:8836) passes no cost to `luksAddKey`. This is generic: every
  restore that adds a key-file keyslot to a container it made anew does it.
  Fixing it changes restore output, so it waits for the user's decision.

## Key-file keyslot cost (user-approved 2026-12-15)

**On `main` in another way (2026-12-25).** `os/nitrux` was merged without
its keyslot code (2c1d0ad5, 47e2c3c4), which told the key file's keyslot by
elimination, in load: `main` had its own rule by then (8010806e, LUKS2: the
cost of the source's keyslot that asks for the least memory, the first on a
tie; LUKS1: a benchmark). The user then agreed to a small redo on that rule:
the dump finds out which keyslot crypttab's key file opens, by one test of
the file on each container (`content.crypttab_key_file`, holt-json.md "The
key slot of crypttab's key file"), and load gives it that number and cost
(`tabbed_key`, holt/src/load/lukskeys.rs; layload.md, "Keys follow the
original system"). On Nitrux: keyslot 1 at its own 5 iterations, not at
keyslot 0's 6. Without the record (an older dump, a file that opens nothing,
too costly a test) `main`'s rule stands; elimination isn't used, and there
is no `luks_pbkdf` note for it, no `keyslots_iterations` and no
`keyslots_numbers`. The rest of this section is the decision and the branch's
way, kept as the record of both.

The user's decision on nx1's one cause ("Yes, fix for all"): when load adds
a restored key file's keyslot (`restored_key_files`) to a LUKS container it
made anew (header not kept), the keyslot gets the source's cost for that
key, as luksFormat's passphrase keyslot already did, and the source's
keyslot number where it is free. A restore-output change, for every OS.

**Which source keyslot is the key file's.** The dump records each keyslot's
cost but not which key opens which (it never tries a key; doing so at dump
time would cost seconds and a GiB of memory per argon2id keyslot on the
live system and touch key material, and older dumps would still need a
fallback). So load tells it by elimination (`key_file_keyslot_cost`,
holt/src/load/commands.rs): of the keyslots no token names, the one that
isn't the passphrase's luksFormat copied (`luks_passphrase_keyslot`; LUKS1:
the first active one), or the only one there is. That is exact for the
installers' layouts: Calamares' passphrase in slot 0 and
`/crypto_keyfile.bin` in slot 1 (Nitrux, Manjaro, pearOS, Peppermint,
KaOS, debian13-hostile's pattern), and a container opened by its key file
alone (chimera-uefi, gentoo-systemd). Where it can't be told (three
unbound keyslots or more, every keyslot a token's, a LUKS1 dump made
before this change with two keyslots, a cost the dump lacks) the keyslot
gets cryptsetup's benchmark, as before, and a coded note says so
(`luks_pbkdf`, fields `dev`, `key_file`). A manual layout with the key
file in slot 0 and the passphrase in slot 1 would get the two costs
swapped; only a dump-time key test could tell it apart.

**What luksAddKey gets.** LUKS2: `--pbkdf`, `--pbkdf-memory`,
`--pbkdf-parallel`, `--pbkdf-force-iterations` (kdf_time, else
kdf_iterations) and, for PBKDF2, `--hash` (argon2 has none: luksAddKey's
default AF hash, as the source's luksAddKey had), each shell-quoted; and
`--key-slot=N` (without `--new-key-slot`, cryptsetup's backward-compatible
meaning: the new keyslot's number), the source keyslot's number. LUKS1:
`--pbkdf-force-iterations` and the number alone (its PBKDF and hash are
the header's). All three branches that add a keyslot (--key-file's, the
temporary key's, and the GRUB/hook passphrase branch, both its
luksAddKeys) take the same options.

**Slot numbers** (the review's item 1, 2026-12-15; `own_slots`). The
restored keyslots have the source's numbers, since judge.py compares
keyslot ids. A temporary key goes in the lowest keyslot the source
doesn't use (luksFormat `--key-slot=M`, within LUKS1's 8 and LUKS2's 32;
a token's keyslot counts as used), and is removed once the key file has
its own; the passphrase assemble asks for beside it (GRUB cryptodisk,
the encrypt hook) gets the source passphrase's number
(`luks_passphrase_keyslot`'s id; LUKS1 the first active slot); the key
file's luksAddKey its own. So: a key-file-only container (chimera-uefi,
gentoo-systemd) ends with the key file in 0 (before: 1); a Calamares
pair restored without --key-file through cryptodisk or the hook ends 0
passphrase, 1 key file (before: 1, 2); with --key-file (ht1, BackShot1)
luksFormat is unchanged (slot 0) and the key file goes in 1, as before.
Where a number can't be kept (the source had one keyslot, the key file's,
and --key-file's key took 0) the key file's keyslot gets cryptsetup's
lowest free one and the plan says so (a note); where the dump has no
numbers (a LUKS1 dump older than `keyslots_numbers`) every keyslot gets
cryptsetup's choice, as before. Nothing fails on an occupied keyslot: the
numbers are chosen at plan time from what load itself made, and a boot
stage run again adds nothing (the key test).

**LUKS1's dump.** It recorded only the first active slot's iterations, so
the probe (holt/src/probe/luks.rs) now records `keyslots_iterations`, every
active slot's PBKDF2 iterations in slot order, and `keyslots_numbers`,
their numbers; judge.py compares both. Older dumps without them fall back
as above (debian13-hostile's and pearos2611's corpus dumps: their golden
plans gain the note, their luksAddKey is unchanged).
testvm/realworld/stacks-judge.py excuses the two fields where OLD's dump
lacks them, in the "dump src oldopen newopen" pair alone
(`NEW_DUMP_FIELDS`).

**cryptsetup's limits, tried** (cryptsetup 2.7.5 on chopin, a file
container, CPUs faked to 2 through /sys/devices/system/cpu/online in a
user namespace, physical memory faked to 1 GiB with an LD_PRELOAD
sysconf): with `--pbkdf-force-iterations`, luksFormat and luksAddKey keep
`--pbkdf-parallel=4` and `--pbkdf-memory=1048576` as given (luksDump:
Threads 4, Memory 1048576); only a benchmarked keyslot is lowered ("Only 2
active CPUs detected, PBKDF threads decreased", "Not enough physical
memory detected, PBKDF max memory decreased", debug lines only). nx1
agrees: keyslot 0 (forced) kept 4 threads on the 2-CPU rescue VM. The
rescue image's cryptsetup is 2.8.4, whose lib/utils_pbkdf.c (read by the
review) skips the CPU and memory clamps for forced values too; only the
library's 4 GiB maximum applies. So
nothing is capped silently; a parallel cost above the CPUs only makes the
unlock slower. What can fail is computing argon2 with more memory than the
machine has ("Not enough available memory to open a keyslot"): the plan
says so ahead (plan.rs `pbkdf_memory_notes`: a `luks_pbkdf` note with
`memory_kib` and `available_kib` when a keyslot's source memory cost,
luksFormat's or a key file's, is above /proc/meminfo's MemAvailable; not
under --sysroot). bko-holt never lowers the cost.

**Restore output that changes.** Every restore that adds a key-file
keyslot to a re-made container whose key-file slot can be told: Nitrux's
four containers (keyslot 1: argon2id 4 threads, 1 GiB, time 5, as the
source), the Calamares LUKS1 systems restored with a new dump (Manjaro,
pearOS, Peppermint, KaOS when it has a key file; debian13-hostile: slot
1's iterations), and LUKS2 key-file-only containers (chimera-uefi,
gentoo-systemd: the key file's keyslot as their one source keyslot, where
the given key isn't the key file itself). A LUKS1 dump also gains
`keyslots_iterations` and `keyslots_numbers`. Golden plans re-blessed:
chimera-uefi and gentoo-systemd (the luksAddKey line gains the cost and
`--key-slot=0`, luksFormat's temporary key `--key-slot=1`),
debian13-hostile and pearos2611 (a `luks_pbkdf` note, "if one is added";
old dumps, so no numbers and the luksAddKey as before). Scenario
`luks2_grub_cryptodisk_keyslots_keep_the_source_numbers` and unit test
`restored_keyslots_keep_the_source_numbers` hold every branch's final
keyslot numbers to the source's. Scenario tests: the LUKS1
ones (OG4 C-LOAD, pearOS, Peppermint) give slot 1's 1000000 iterations;
`nitrux_plan` checks the cost and `--key-slot=1` in both branches and the
benchmark-and-note fallback with a third keyslot.

**HoltTest guests that exercise it** (a key-file keyslot added to a
re-made container at run time: ht1 gives each container the guest's
passphrase file with --key-file): nitrux7 (czerny), debian13-hostile
(LUKS1, `/keyfile1.bin` beside the passphrase; on chopin, cinqcent,
copland, cage, czerny and clementi; `--reserve 2 4`, ram-sizes.tsv) and
pearos2611 (LUKS1, the encrypt hook's `/crypto_keyfile.bin`; on chopin,
cinqcent, cage, czerny, clementi; `--reserve 19 4`, an estimate).
chimera-uefi and gentoo-systemd don't: their passphrase file is the key
file itself (vms/GUEST/luks-keyfile), so the key test finds it opens
already and adds nothing. The non-Nitrux rerun to pick: debian13-hostile
(small, every host, a typed console passphrase: run it first in a
series); the judge then compares the new `keyslots_iterations`, which
fails without this change.

## HoltTest runs nx2 and dh1 (czerny, 2026-12-15): PASS

bko-holt built from 47e2c3c4 (`/bkoscratch/nitrux-wt/holt-bin2`), both runs
with that binary from the `nitrux-wt` copy, `HT_PORT=2698`.

- **nx2, nitrux7** (`--reserve 0 5`, `HT_RAM=0`): RESULT PASS. fsmeta 0
  differences (3 from the boot stage, as nx1); **the dumps agree: 0
  differences, 13 ignored, of 1034 fields**. Keyslot 1 of all four
  containers is now as the source's: id 1, argon2id, 4 threads, 1048576
  KiB, time 5. Same NVRAM entry, boot state openrc, key files and
  passphrase open every container, health ok.
  Records: `czerny:/bkoscratch/holttest1d/nx2/nitrux7/`.
- **dh1, debian13-hostile** (LUKS1 with `/crypto_keyfile.bin`,
  `--reserve 2 4`): RESULT PASS. fsmeta 0 differences (342 from the boot
  stage, its usual initramfs rebuild); the dumps agree: 0 differences, 12
  ignored, of 910 fields; `keyslots_iterations` [1075462, 1075462] and
  `keyslots_numbers` [0, 1] on both sides. Its two slots have the same
  count, so this run shows the numbers and counts are kept, not that the
  elimination picks slot 1 over slot 0 (the unit and scenario tests do).
  Records: `czerny:/bkoscratch/holttest1d/dh1/debian13-hostile/`.

**Restore output approved by the user, 2026-12-15** ("Approve"), on nx2's
and dh1's fsmeta/judge comparison, with the key-file keyslot cost and
slot-number fix (2c1d0ad5, 47e2c3c4). Gate item 4 met.

## BackShot1 on x13 (2026-12-15)

- The bootstrap gave `tester` a random password (in `/root/tester-password`),
  and the user couldn't log in. It now sets the fixed BackShot test password
  (`TESTER_PASSWORD=feedbeefdude`, the user's rule of 2026-12-14) and writes
  it to no file. On x13, tester's password was set to the fixed one from the
  rescue before phase 1; the install is otherwise as the bootstrap made it.

**Phase 1's preflight stopped: `/ isn't on nvme0n1`** (bs1-backup's
root-on-disk check: `root_mount` was `/`, whose source is the word
`overlayroot`). Every BackShot1 step now asks bs1-common's
`is_overlayroot` (moved there from bs1-adopt: the one test of it; adopt
and `grub_luks_boot` use it, and `GRUB_OVERLAYROOT_LOWER` is gone for its
`OVL_RO`), and on overlayroot:
- *preflight and phase 1*: `root_mount` is `/media/root-ro`, so the
  root-on-disk checks see `luks-<NX_ROOT>` on nvme0n1p2; the coverage check
  needed nothing (the lower's mapper is mounted). The tree is the layout's
  (`internal_mounts`, as for ostree and Puppy): dump's `/` from
  `/media/root-ro`, `/boot/efi`, `/home`, `/var/lib`; before, the generic
  findmnt walk would have put the real root at `/media/root-ro` in the
  tree and nothing at `/`. The room count reads the same list. The
  baseline's `fstab` is `/media/root-ro/etc/fstab`, and
  `baseline/overlayroot.txt` records the kernel line's `overlayroot=` and
  the real root's filesystem (type, UUID).
- *the updater hold*: NUTS has no OpenRC service or timer (nuts-cpp: a
  person starts it through the D-Bus helper), so it isn't in `UPDATERS`
  or bs1-hold's list (both systemd units). Instead `nuts_busy` stops the
  preflight, phase 1 and verify while nuts-agent, an overlayroot-chroot,
  xfsdump/xfsrestore or the lock with nuts-helper runs, or
  `/run/nuts-cpp-pending-reboot` is there (a stale lock and a read/write
  `/media/root-ro` only warn), and phase 1 fails if `nuts_state` (lock,
  reboot mark, the writing programs, the lower's ro/rw, `/home/.nuts/xfs`)
  moved between before the layout and after the backup.
- *bs1-verify*: the same root-on-disk and tree; the restore's log at
  `/media/root-ro/var/log/bko-holt`; `nuts_busy`; and, where the baseline
  has `overlayroot.txt`, this boot must be NX Overlayroot's again with the
  same record. The tmpfs upper is in no record.
- *bs1-restore, check-boot, bs1-xcheck, bs1-manifest*: nothing to change.
  The restore runs from the stick against the dump's tree (its diff is of
  the snapshot's `/`, the real root, against the restored target);
  check-boot (`bs1-verify --boot`) is for systems with a second
  deployment or slot; xcheck reads the layout and the running system's
  LUKS, NVRAM and efibootmgr; the manifest reads only the tree.
Tests: `test_bs1_nitrux.py` (root_mount, the tree from the layout and its
refusal without one, overlayroot.txt, nuts_procs, nuts_busy, nuts_state,
the scripts' wiring). Not yet seen on x13: the boot churn the restored
`/home` and `/var/lib` show against the manifest's lists.

**Result: BackShot1 PASS on x13, run `nitrux-7.0.0-20261215-205248`**
(2026-12-15/16; bko-holt 0.2.6 from 47e2c3c4, rustic 0.12.0+backotter.8).
- Phase 1: PHASE 1 OK. `/media/root-ro`, `/boot/efi`, `/home`, `/var/lib`
  backed up, 160978 files, 2.7 GiB added (6.2 raw). The read-data check
  passed. UNLOCK=attended (family A, GRUB cryptodisk).
- Plan: PASS. It erases only nvme0n1 (serial 214532A60C34, confirmed by the
  user). luksFormat and luksAddKey use the source's argon2id cost (1048576
  KiB, 4 threads).
- Phase 2: RESULT PASS, 0 differences, every stage done, BootNext 0003
  (Nitrux).
- The restored boot: GRUB asked for the passphrase and the user typed it.
  Before that, wait-host had timed out because the machine was at the prompt,
  not failing to boot.
- Verify (first attempt): FAIL on 2 checks, both from the checks, not the
  restore. "The boot finished" asked Nitrux's Python `systemctl` stand-in
  (PID 1 is openrc-init), which says `offline`. "The package list is
  unchanged" compared two copies of `dpkg-query`'s refusal banner, which
  differs between runs; Nitrux keeps no dpkg database.
  Fixed in 6b142046: `is_systemd_booted` (PID 1 is systemd) in place of
  `command -v systemctl`; on Nitrux, `package_list` says it keeps no package
  database and gives VERSION_ID; verify marks an old banner baseline n/a.
- Verify (after restaging): RESULT PASS, 3 n/a (boot finished, failed units
  under OpenRC, the old banner baseline). The overlay root has the baseline's
  `overlayroot=` and real root (XFS 60478992-…). Also passed: the same swap;
  the firmware booted the restored ESP's entry; NUTS idle with no pending
  reboot; `bko-holt dump` works. Files against the manifest: 175347
  compared, missing 0, added 2, changed 7, xattrs 0, none unexpected.
- After the adopt reboot, the network didn't come up once: no ARP entry for
  any of x13's MACs. The next boot was fine. The cause is unknown, since
  NX Overlayroot keeps `/var/log` in the tmpfs and the boot's logs are lost.
  The restored boot's network came up.

## Sparky's key slots with the keyslot fix (approved 2026-12-16)

Merging origin/main brought in SparkyLinux (LUKS1 with `/crypto_keyfile.bin`).
The key-file keyslot fix (2c1d0ad5, 47e2c3c4) changes Sparky's restore, so
the user asked for a judge run first. HoltTest1 run `sj1` (chopin, bko-holt
built from the merge 9693f5e1) gave RESULT PASS. fsmeta found 0 differences
(the same 360 boot-stage paths as main's `spk1`). The judge found 0
differences, 8 ignored, of 624 fields. The restored key slots now match the
source: the passphrase in slot 0 with 5295838 iterations, the key file in
slot 1 with 5229804. On main, the restore had put them in slots 1 and 2, the
key file with a measured count (the difference approved on 2026-12-14).
Records: `chopin:/bkoscratch/holttest1d/sj1/sparky/`.
**The user approved this restore output on 2026-12-16** ("Approve").

## Debian 14's key slots with the keyslot fix (approved 2026-12-16)

Debian 14 came in from main, with an approved judged difference: the key-file
keyslot's argon2 cost on /home and tank. The user asked for a judge run.
HoltTest1 run `dj1` (cinqcent, bko-holt from os/nitrux c2257b1f) gave RESULT
PASS. fsmeta found 0 differences (368 from the boot stage, as deb14a). The
judge found 0 differences, 30 ignored, of 1222 fields; deb14a had 4. Slot 1 (the key file) of
/home and tank is now argon2id with 1048576 KiB and 4 CPUs, as on the source.
On main it had 937031 and 882039 KiB with 2 CPUs. Records:
`cinqcent:/bkoscratch/holttest1d/dj1/debian14/`.
**The user approved this restore output on 2026-12-16** ("Approve").
docs/design/debian14.md is updated to match.
