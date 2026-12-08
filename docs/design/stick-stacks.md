# Stick backup and restore beyond plain disks

Status: approved 2026-12-08 with every recommendation (D1-D8; Q1: ahead of
the rest of the Clonezilla plan, CL8's opener first as S2); D2 changed the
same day by the user: a degraded array or pool is backed up, not refused.  Q2, the
installs for the hardware runs, is settled at S7.  Nothing is built.

`bko-stick-backup` and `bko-stick-restore` (stick-backup.md,
stick-restore-boot.md) handle plain partitions only: ext2/3/4, XFS, vfat and
swap.  This plan widens both to every Linux storage stack bko-holt already
dumps and loads: LUKS1 and LUKS2, LVM (thin pools included), md RAID,
btrfs (subvolumes, several devices) and ZFS (native encryption included),
alone or stacked (debian13-stack: md RAID1, LUKS2 on it, LVM on that).
The stick still writes nothing to the internal disks, and the backup
password and every disk passphrase still live only in RAM.

## Where it stands

- **Backup:** `refuse_unhandled` (bko-stick-lib) stops at anything but a
  plain partition, naming it.  `mount_installed` mounts the root and each
  fstab line read-only by type alone (`ro_opts`), ignoring fstab's
  options, so a btrfs `subvol=` line would mount the wrong tree.
- **Dump:** `bko-holt dump --only-disk` runs in a chroot of the installed
  system, with /dev, /proc, /sys and /run bound.  That works for plain
  partitions; through a stack opened by the stick it is untried.
- **Restore:** `bko-holt load` already makes every one of these stacks
  (`--key-file NAME=FILE`, `--luks-header-dir`, `--map`, `--fit-largest`).
  `bko-stick-restore` passes none of the key options yet.
- **BackShot1** backs up through every stack, but from the running system
  (`bs1-backup`), where everything is already open.  The stick boots the
  machine itself, so it has to open the stacks offline, read-only.
- **CL8** of clonezilla-lessons.md (approved, waiting for "Proceed") is
  exactly that: an offline Linux dump from the stick (unlock, assemble
  read-only, import pools read-only, mount read-only).  This plan builds
  CL8's opener first and wires the stick to it, so the stick, the rescue
  TUI and CL10 (failing-disk rescue) share one implementation.

## Design

### 1. Opening the source, read-only (`bko-holt source open` / `close`)

A bko-holt subcommand opens the internal disks layer by layer, never
writing, and records what it opened in `/run/bko-holt/source.json` for
`close` and for the stick's scripts.  Each layer:

- **LUKS:** `cryptsetup open --readonly`.  The passphrase is asked per
  volume on the terminal (or read from a file in /run); the last one typed
  is tried first on the next volume, so a machine with one passphrase
  everywhere asks once.  Three tries a volume.  Opened first under
  `luks-<UUID>`; once the root is mounted and its `/etc/crypttab` read,
  each mapping is closed and reopened under crypttab's name, so the dump
  sees the names the installed system uses.  A volume with no keyslot a
  passphrase opens (TPM2, FIDO2 or clevis only) stops the run, naming it
  (D5).  Plain dm-crypt swap with a random key is left closed and noted.
- **md:** `mdadm --assemble --readonly` per array, by its superblock UUID,
  only from internal members.  A degraded array is backed up (D2): it is
  assembled read-only from the members it has (`--run`), never with
  `--force`, never with a stale or kicked member, and no resync or
  recovery is started.  An array mid-resync or mid-reshape is assembled
  read-only the same way and nothing resumes it.  An array that won't
  start without `--force` (too few members, members that disagree)
  stops the run, naming its disks.
- **LVM:** `vgchange -ay` with `--devicesfile ""`, a `--config` that makes
  every LV read-only (`activation/read_only_volume_list`) and turns off
  metadata archiving and backup, only on internal PVs.  A thin pool that
  needs repair stops the run.  [check: that activation writes no metadata
  at all, by the sha256 test below.]
- **ZFS:** `zpool import -N -o readonly=on -R /mnt/bko-src POOL` (with
  `-f` when the pool's hostid isn't the stick's: a read-only import
  writes nothing [check]), `zfs load-key` for each encryption root with
  a typed passphrase, then each `canmount=on` dataset mounted by its
  `mountpoint`, parents first.  The root dataset is the pool's `bootfs`,
  or ZFSBootMenu's `org.zfsbootmenu` properties.  A DEGRADED pool is
  imported the same way and backed up (D2); no resilver, scrub, `clear`
  or `replace` runs.  A pool that won't import read-only stops the run.
- **btrfs:** `btrfs device scan` of internal devices only, then mounts by
  fstab's own options plus `ro,nologreplay` (so `subvol=` lines mount the
  right subvolume).  Subvolumes nothing mounts (snapper's snapshots, for
  one) are named in run.log and not backed up, as BackShot1 does (D8).
- **Logs that need replaying** stop the run with v1's "boot it and shut it
  down properly first" (D3): ext3/4 `needs_recovery` (as now), an XFS log
  that isn't clean, a btrfs whose superblock has a log tree (`log_root`
  isn't 0).  ZFS's intent log can't be checked cheaply; a read-only import
  doesn't replay it, so the last synchronous writes before a crash may be
  missing [inferred].  The docs say so.
- **The root:** as v1, across every opened filesystem: the one with
  `/etc/fstab` and an os-release.  Exactly one installed system.
- **Coverage:** as v1: every filesystem on the internal disks, through the
  stack, must be mounted by the installed system's fstab or ZFS
  properties, else the run stops naming it.  The exceptions are D8's
  subvolumes, `canmount=off` datasets, and swap.
- **Close:** in reverse order, on every exit path (the scripts' EXIT
  trap): unmount, export pools, deactivate VGs, stop arrays, close LUKS.
  Nothing stays active, so the restore's own arrays and pools never meet
  stale ones.

- **Degraded, as built (D2):** the run goes on with a warning on screen
  and in run.log naming the array or pool and its missing members; the
  snapshot is tagged `degraded:<name>` and `layouts/<stamp>.json` keeps
  the full member list.  A file that can't be read (a failing member) is
  skipped and listed in run.log and on the result screen, and the run
  ends PARTIAL, not PASS; the backup is kept.

### 2. The dump

`bko-holt dump --only-disk` in the chroot, as now.  What has to hold: the
dump reads the stack as it would on the running system (mapper names from
crypttab, VG and LV names, md names from mdadm.conf, the pool's cachefile
and hostid).  Step S3 proves it, by comparing each guest's offline dump
with a dump made on the running guest; the only differences allowed are
the running-system fields (kernel, command line, NVRAM order).

### 3. The backup

Unchanged: the tree mounted at /mnt/bko-src goes through
`rustic-bko backup` and `check --read-data`, the room check counts its
used bytes, and `--exclude` works as before.

### 4. The restore

- `bko-stick-restore` reads the layout's LUKS volumes and ZFS encryption
  roots and asks for what load needs, before the `ERASE` screen, held in
  RAM files under /run and given to load as `--key-file NAME=FILE`.
- **D4, keep the headers (recommended):** the backup keeps each LUKS2
  header (`dump --keep-luks-header`; it sits inside the encrypted
  repository), and load writes it back (`luksHeaderRestore`).  The
  restored disk then has the same UUIDs, the same keyslots and the same
  passphrases, so crypttab and the initramfs are as they were.  The
  person types the old passphrase once, so load can open it.  LUKS1 has
  no kept header in load today [check]; there load makes a new volume
  with the dumped UUID and the typed passphrase.
- TPM2 or FIDO2 enrolments can't follow a restore (they're sealed to the
  old machine's state).  The result screen says to re-enrol, naming the
  volumes.
- The restored system's first boot asks for its passphrase as it always
  did (attended), unless the install unlocks some other way.
- A backup made from a degraded array or pool (D2) restores the healthy
  layout, every member from the layout.  With fewer target disks than
  members, the restore says so and asks before building it degraded.
  The menu marks such backups "degraded source"; PARTIAL backups say
  how many files are missing.
- Several internal disks: `--map` by serial for each, as v1 already does
  for one disk, and `--fit-largest` for a smaller target.
- D8's compare (`meta_compare`) is unchanged: it compares trees.

### 5. Menus and prompts

GRUB and the console are unchanged: the restore entries still show only
when the stick holds a finished backup.  The passphrase prompts work on a
VT and on the serial console, with the US-keyboard note on a VT, like the
backup password's prompt.

## Decisions (recommendations first)

- **D1. Where the opener lives.** A bko-holt subcommand, shared with CL8,
  the rescue TUI and CL10 (*recommended*).  Or bash in bko-stick-lib:
  quicker to ship, but a second implementation to keep right.
- **D2. A degraded md array or ZFS mirror.** Back it up read-only with a
  warning, as in section 1 (*decided by the user, 2026-12-08*: a degraded
  machine is the one that most needs a backup).  Was: stop the run.
- **D3. Logs that need replaying.** Stop the run, as v1 does for ext
  (*recommended*).  Or back up without the replay, with a warning.
- **D4. LUKS on restore.** Keep the headers: same UUIDs, keyslots and
  passphrases (*recommended*: restore fidelity first).  Or new headers
  with passphrases typed at the restore.
- **D5. Volumes only a TPM2, FIDO2 or clevis key opens.** Stop, naming
  them, and say to add a passphrase or recovery keyslot first
  (*recommended*).  Or accept a recovery key typed at the stick.
- **D6. Order.** LUKS and LVM first (most of the Thinkpad's installs:
  Ubuntu, Mint, Pop!_OS, Kali, Fedora), then btrfs, then md, then ZFS
  (*recommended*).  Each layer ships when its QEMU cases pass.
- **D7. Hardware runs.** One per layer on the Thinkpad from installs
  BackShot1 already uses (an LVM-on-LUKS one, Fedora's btrfs, and a ZFS
  one), with your yes before each wipe (*recommended*).
- **D8. btrfs subvolumes nothing mounts.** Not backed up, named in
  run.log, as BackShot1 (*recommended*).  Or stop the run.

## Steps

| | What | Done when | est. |
|---|---|---|---|
| S1 | Spike: open and close each layer read-only in QEMU by hand | each guest's disks hash the same (sha256) before and after open, dump and close | 0.5 d |
| S2 | `bko-holt source open` / `close` (CL8's first part; High subagent) | unit tests on fake devices; S1's hashes hold through the command | 2 d |
| S3 | Offline dump through the stack | each S6 guest's offline dump matches its running dump, bar the running-system fields | 1 d |
| S4 | `bko-stick-backup`: the opener in place of `refuse_unhandled`, fstab's options, D3's checks, passphrase prompts (High subagent) | Q5 turns into a backup case; the refusal cases below | 1 d |
| S5 | `bko-stick-restore`: key files, kept headers, several disks, the re-enrol note (High subagent) | the round trips below | 1 d |
| S6 | QEMU cases in `stick-backup-qemu.py` | every case below PASS on two pick-host hosts | 1.5 d |
| S7 | Docs, an image round, the Thinkpad runs (D7) | stick-backup.md and stick-restore-boot.md updated; each hardware run PASS | 1 d + your time |

About 8 days est., in D6's order, one layer at a time.

## Tests

- **Round trips** (backup from the stick, wipe, restore from the stick,
  first boot, `bs1-manifest` compare, 0 unexpected):
  - LUKS + LVM: `ubuntu26-luks`, `alpine324-luks`;
  - LVM alone: `rocky10-lvm`, `alpine324-lvm`;
  - btrfs: `fedora44` (subvolumes), `leap16` (snapper);
  - md: `ubuntu26-raid`, `rocky10-raid5`;
  - all at once: `debian13-stack` (two disks);
  - ZFS: `ubuntu26-zfs`, `ubuntu26-zfsmirror`, `void-zbm-enc` (native
    encryption).
  Passphrases at the restored guest's first boot are typed over serial by
  `testvm/console-boot.py`.
- **Writes nothing:** every round trip hashes the internal disks before
  the backup and after it (sha256): identical.
- **Degraded:** `ubuntu26-raid` and `ubuntu26-zfsmirror` with one disk
  detached: the backup PASSes with the warning and the tag, the disks
  hash unchanged, and the restore to two disks builds a healthy array or
  mirror.  One case with a member that returns read errors (a QEMU
  `blkdebug` disk) ends PARTIAL, listing the files.
- **Refusals**, each with the disks and the stick unchanged: an array
  that won't start without `--force`, a dirty XFS log, a btrfs with a log tree, a TPM-only LUKS volume
  (`uc24-fde` or a swtpm-enrolled `ubuntu26-luks`), three wrong
  passphrases, a filesystem nothing mounts.
- **Regression:** Q1-Q33 and R on plain guests, unchanged.

## Risks

- **LVM or md writing behind our back** (metadata backups, a resync,
  autoactivation by udev on the stick).  S1 hashes every disk, and the
  stick's udev rules may need autoactivation off; v1's ro-boot work
  (ro-boot.md) already keeps casper from mounting internal disks.
- **Name drift.** A mapping opened under another name than crypttab's
  would put the wrong name in the layout, and the restored initramfs
  wouldn't find its root.  S3's comparison catches it.
- **ZFS hostid and cachefile.** A read-only import from the stick must
  not leave the pool marked as the stick's.  S1 checks the labels' hash.
- **Passphrases on a VT.** Non-US layouts: the existing note on the
  password prompt covers it; the restored system's own prompt is its own.

## Open questions

- **Q1.** Should this go ahead of the rest of the Clonezilla plan, with
  CL8's opener built first as S2 (*recommended*), or wait for the CL
  build?
- **Q2.** Which installs for the hardware runs (D7)?
