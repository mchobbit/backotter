# Stick backup and restore beyond plain disks

Status: approved 2026-12-08 with every recommendation (D1-D8; Q1: ahead of
the rest of the Clonezilla plan, CL8's opener first as S2); D2 changed the
same day by the user: a degraded array or pool is backed up, not refused.  Q2, the
installs for the hardware runs, is settled at S7.  S1 done 2026-12-08
(every guest held; see "S1 results"); S2 and S3 built and run (their
results below).  D9-D11 decided by the user 2026-12-08: the filesystems
the installed system never mounts but boots from are backed up, fstab's
ESP first in the dump, `source open`'s vfat options.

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

- **First:** `blockdev --setro` on every internal disk (partitions
  inherit it), before any cryptsetup, mdadm, LVM or ZFS command and the
  dump; `--setrw` after the close.  libcryptsetup writes a repaired LUKS2
  header back even on `open --readonly` (S1).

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
  needs repair stops the run.  Activation writes no metadata (S1).  A
  thin pool can't go in that list (the kernel refuses a read-only
  thin-pool table): its `_tmeta`/`_tdata` are activated read-only and the
  pool and thin LVs made by `dmsetup` with the pool's `read_only` feature
  (S1's THIN=dm).
- **ZFS:** `zpool import -N -o readonly=on -R /mnt/bko-src POOL` (with
  `-f` when the pool's hostid isn't the stick's, which every guest pool
  needed: a read-only import writes nothing, labels and hostid unchanged,
  S1), `zfs load-key` for each encryption root with
  a typed passphrase, then each `canmount=on` dataset mounted by its
  `mountpoint`, parents first, in one path-ordered list with fstab's
  lines (an fstab mount over a dataset's parent would hide it; audit
  open-4); one the fstab filesystem has no directory for is hidden on
  the installed system too, so it is mounted before that line, with a
  note.  A dataset with mountpoint `legacy` (no fstab line) or `none`
  is looked into read-only: one holding files is named in `unmounted`
  (nothing says where the installed system has it), an empty one noted
  (audit open-3).  Volumes (a VM's disk, a swap) aren't opened, but
  Ubuntu's keystore: each is named in `unmounted` with its size, and an
  fstab line on one stops the run.  The root dataset is the pool's `bootfs`,
  or ZFSBootMenu's `org.zfsbootmenu` properties, else the one dataset
  with mountpoint `/` and canmount not off (Ubuntu sets no `bootfs`).  A DEGRADED pool is
  imported the same way and backed up (D2); no resilver, scrub, `clear`
  or `replace` runs.  A pool that won't import read-only stops the run.
- **btrfs:** `btrfs device scan` of internal devices only, then mounts by
  fstab's own options plus `ro,rescue=nologreplay` (so `subvol=` lines mount the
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
  subvolumes, `canmount=off` datasets, ZFS volumes, and swap.  D9 (the user,
  2026-12-08): the filesystems the installed system never mounts but
  needs to boot (ESP copies, ESPs outside fstab, ABRoot's `init`) are
  mounted read-only by the opener itself and backed up.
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
  no kept header in load today (holt/src/luksheader.rs keeps LUKS2
  only; S1 read the code); there load makes a new volume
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

Decided by the user, 2026-12-08 (S3's "For the user" and S4's coverage
exceptions):

- **D9. Filesystems the installed system never mounts.** The mirrored
  ESP copies (ubuntu26-raid's three, grub-multi-install's), ABRoot's
  `init` LV, and the ESPs outside fstab (systemd's gpt-auto,
  clr-boot-manager's, proxmox-boot-tool's) are BACKED UP: `source open`
  mounts each read-only in the tree, the dump describes it, the backup
  holds its files and load recreates and fills it, so the restored
  machine boots from any disk.  Inactive ZFS boot environments
  (`canmount=noauto` roots the boot menu can boot) are BACKED UP too,
  the user's decision of 2026-12-16 (F6): `source open` mounts each
  read-only on the stick, the dump describes it, the backup holds its
  files and load recreates and fills it, as for the ESP copies (see
  "F6" under "Still owed").  ABRoot's other root and D8's subvolumes
  keep their treatment (listed, not backed up); swap stays skipped.
  Any other filesystem
  nothing mounts still stops the run (`uncovered`), or is listed with
  `--allow-uncovered`.
- **D10. The order of `boot.esps`.** The dump lists first the ESP fstab
  mounts at /boot/efi (else /efi, else /boot when that is the ESP), then
  the rest in a stable order (mounted ones by mount point, then the ones
  nothing mounts by device), not in mount order.  This changes running
  dumps on machines with several ESPs (debian13-stack's /boot/efi2 came
  first); an fsmeta/judge comparison of restores from the old and the new
  dump is required before it ships (written with S6, run later).
- **D11. vfat in `source open`.** fstab's options that shape the tree,
  and the installed kernel's FAT defaults (utf8, iocharset) for a line
  that doesn't say (S3's fix C), approved, subject to an fsmeta/judge
  comparison of a stick backup against a running backup of the same
  guest (written with S6, run later).

## S1 results (2026-12-08)

**Runner:** `testvm/realworld/stacks-spike.py` copies each guest disk
(`qemu-img convert -O raw`) into /mnt/bko-ram and hashes it, boots the
Linux stick image (dev.20261207.3bf42c7, its bko-holt 0.2.6) under OVMF
with the copies as NVMe (serial `BKOS1D<N>`), runs a layer script from
`testvm/realworld/stacks-spike/` as root, powers off and hashes again.
Each script opens the layers, runs `bko-holt dump --only-disk` in a
chroot of the opened root (as bko-stick-backup does) and closes in
lib.sh's EXIT trap.  `--drop-disk N` leaves a disk out (degraded).  The
negative control (`write-control.sh`, 1 MiB to disk 0) gives
`same=false`.  Hosts: chopin, cinqcent, cage, czerny, copland.

**Every guest held:** every attached disk the same, script rc 0 (bar the
two refusals meant to fail), clean poweroff, nothing left open.

| Guest | Layers (script) | Disks | Runs | Same |
|---|---|---|---|---|
| ubuntu26-uefi | plain (`dump-plain.sh`) | 1 | noop, dump, write control | yes; control no, as meant |
| ubuntu26-luks | LUKS2, LVM (`luks.sh`) | 1 | 3, with and without setro | yes |
| alpine324-luks | LUKS2, LVM | 1 | 3 + 2 lab | yes |
| debian13-hostile | LUKS1, ext4 (added LUKS1 case) | 1 | 3 | yes |
| rocky10-lvm | LVM linear, BIOS (`lvm.sh`) | 1 | 2 | yes |
| alpine324-lvm | LVM linear | 1 | 2 | yes |
| vanilla3 | LVM thin, ABRoot (added thin case) | 1 | THIN=dm, THIN=lvm, THIN=ro | yes; THIN=ro rc 1, kernel refuses |
| fedora44 | btrfs subvolumes, BIOS (`btrfs.sh`) | 1 | 2 + log-tree lab | yes |
| leap16 | btrfs, snapper, quotas | 1 | 2 | yes |
| ubuntu26-raid | md RAID10, LVM (`md.sh`) | 4 | 2 whole, drop 1 | yes |
| rocky10-raid5 | md RAID1 /boot + RAID5, bitmaps, LVM | 3 | whole, drop 0, drop 2, drop 0+1 | yes; drop 0+1 refused, rc 1 as meant |
| debian13-stack | md RAID1, LUKS2, LVM (`stack.sh`) | 2 | 2 whole, drop 1, drop 0 | yes |
| ubuntu26-zfs | ZFS bpool + rpool (`zfs.sh`) | 1 | 2 | yes |
| ubuntu26-zfsmirror | ZFS mirror, keystore, md RAID1 /boot, BIOS | 2 | 2 whole, drop 1 | yes |
| void-zbm-enc | ZFS native encryption, ZBM | 1 | 2 | yes |

**Open and close that held** (log dirs in `~/backotter-work/stickstacks/`
on the hosts; full commands in each script's header):

- **Guard:** `blockdev --setro` on each internal disk first (luks.sh);
  `--setrw` the last close step.
- **LUKS:** `cryptsetup open --readonly --key-file /run/... DEV
  luks-<UUID>`; LUKS2 shows `ro 1`, attr `L--r`.
- **LVM:** every command with `--devicesfile ""` and `--config 'devices
  { use_devicesfile=0 global_filter=[ "a|^PV$|"..., "r|.*|" ] scan_lvs=0
  hints="none" multipath_component_detection=0 } global {
  metadata_read_only=1 event_activation=0 thin_check_options=[ "-q" ] }
  backup { backup=0 archive=0 } activation { monitoring=0
  read_only_volume_list=[...] }'`, then `vgchange -ay
  --ignoremonitoring`; LVs `-Ri-a-----`.  Thin (THIN=dm): `lvchange -ay
  -y` of `_tmeta` and `_tdata` (read-only component activation), `dmsetup
  create VG-POOL-tpool` with table `thin-pool ... 0 1 read_only`, each
  thin LV `dmsetup create --readonly ... thin ... <thin_id>`.  Close:
  `dmsetup remove` thin LVs, tpool, then `vgchange -an`.
- **md:** `mdadm --assemble --readonly --config=none /dev/md/<name>
  --uuid=<UUID> <internal members>`, `--run` when short, never `--force`;
  then `array_state` readonly, `ro` 1, `sync_action` idle after 5 s.
  Close `mdadm --stop`.  Superblocks, event counts and bitmaps unchanged.
- **btrfs:** `btrfs device scan --forget`, scan of internal members,
  `dump-super` (`log_root`), a private `subvolid=5` mount to find the
  root, then fstab's options less the writing and control ones plus
  `ro,rescue=nologreplay`.  Close: umount, `btrfs device scan --forget`.
- **ZFS:** `zpool import -f -N -o readonly=on -R /mnt/bko-src -d DEV...
  ID` (internal devices only; refused while a pool of that name is
  imported here already); `zfs load-key` (void: `-L
  file:///run/...`, its keylocation is inside the encrypted root; Ubuntu:
  `cryptsetup open --readonly` of the keystore zvol, ext4 `ro,noload` on
  /run/keystore/rpool, then `zfs load-key`); `zfs mount` the root, then
  canmount=on datasets parents first, in path order with fstab's lines.  Close: keystore umount and close,
  `zpool export`, only while the pool of that name has the ID imported.
- **Mounts:** ext `ro,noload` (after `dumpe2fs`: no needs_recovery), XFS
  `ro,norecovery` (after `xfs_logprint -t`: clean), btrfs
  `ro,rescue=nologreplay`, vfat `ro`.  Internal = every disk under it
  by `lsblk -s`.  A mount point is taken as the kernel names it (fstab's
  or a dataset's `/home/`, `//home` and `/./home` are /home): the close
  looks for it in mountinfo (QA 24).
- **Names:** pass 1 under neutral names, mount the root alone, read
  crypttab and mdadm.conf, `release_mnt`, close everything, pass 2 under
  the installed names, then mount by fstab.  Held on luks, md and stack.
- **Close order:** `release_mnt` first (mounts spread into chronyd,
  udevd, logind, resolved, networkd, dbus-broker), `umount -R`, then the
  layers in reverse.

**Writes found and stopped:**
- LUKS2 header auto-repair: with one header copy damaged, `luksDump` and
  `open --readonly` both write the repaired header back (cryptsetup
  2.8.7; `--readonly` only makes the dm table read-only).  `blockdev
  --setro` on the whole disk stops it; the volume still opens.  Healthy
  headers wrote nothing even unguarded (luks-lab.sh, RAM loop files).
- btrfs: a plain `ro` mount replays a log tree (the image changes,
  `log_root` goes to 0).  `ro,rescue=nologreplay` writes nothing.  Bare
  `nologreplay` is gone from the stick's kernel 7.3 (mount fails).
- Nothing else wrote: no md resync or recovery, VG seqno unchanged, ZFS
  labels L0-L3 (uberblocks included) identical, LUKS header regions
  identical after every step.
- The stick opened nothing at boot (md and LVM udev masks hold, no pool
  imported); udev only registers btrfs devices.

**[check] marks:**
- LVM activation writes no metadata: yes, for linear LVM alone, on LUKS,
  on md and on md + LUKS; thin only as THIN=dm (THIN=lvm wrote nothing
  but nothing stops a write; `read_only_volume_list` on a pool: EINVAL).
- ZFS read-only import with `-f` writes nothing: yes, healthy and
  DEGRADED; the pool keeps the guest's hostid; `-R` gives
  `cachefile=none`.
- LUKS1 has no kept header in load: confirmed from the code
  (luksheader.rs:187-188), not a run.  LUKS1 open and dump work.
- [inferred] ZFS intent log not replayed: untested (guests shut down
  cleanly).

**S2 must:**
- Set every internal disk read-only first (above).  Covers bko-holt's
  own cryptsetup in the chroot (`--keep-luks-header`, untested under it).
- Use `ro,rescue=nologreplay`; `btrfs device scan --forget` first; find
  the root from a private top-level mount (the subvolume the kernel
  command line's `rootflags=subvol=`/`subvolid=` names, snapshot or not:
  a rolled-back root is one; else the default subvolume, or the
  non-snapshot one with /etc/fstab and os-release; audit open-1, open-2), released and
  unmounted before the dump; keep fstab's options; keep `degraded` once
  multi-device btrfs is in scope (D2).
- Take LUKS names from crypttab, else `cryptdm=`, `rd.luks.name=`,
  `luks.name=`, Arch's `cryptdevice=` (grub defaults, kernel cmdline,
  /etc/default/limine, loader entries, grub.cfg; for the volume `/` is
  on limine.conf too), else `luks-<UUID>`; alpine has no crypttab.
  `cryptdevice=` and `cryptroot=` may give the device by any tag or path,
  and mean the volume `/` is on.
  Reopening costs 2-3 s of KDF a LUKS2 volume; the key stays in RAM.
- md: `--config=none`, assemble under mdadm.conf's names (else the dump
  carries the invented ones), stop any inactive leftover of a failed
  assembly.
- LVM: one `--config` string per VG (two `activation {}` blocks merge
  badly); name non-thin LVs, not the VG, when a thin pool is there; THIN=dm
  in Rust (sizes from `_tdata`, chunk in sectors, `thin_id`, `--`
  escaping, LVM-style dm UUIDs); refuse a pool whose health is F/D or
  needs_check.
- ZFS: always `-f` (guests are never exported); root fallback to the
  dataset at `/`; open md beside pools (zfsmirror's /boot); order md,
  pools, keystore and keys, datasets, fstab; keep the altroot out of the
  dump, or S3 strips it.
- Internal test by `lsblk -s` down to the disks (PKNAME fails on dm, md,
  zvol and whole-disk filesystems); match disks by serial.
- D5 from `luksDump --dump-json-metadata` tokens (or bko-holt's own
  probe/luks.rs tokens), never luksDump's text; LUKS1 clevis by the
  LUKSMETA magic.

**S3 must allow or fix:**
- Running-system fields: `read_only` on dm, md (`array_state` readonly)
  and disks; `ro` mounts with norecovery/noload/rescue=nologreplay;
  btrfs `compress=` absent from read-only super_options; dm and md
  numbering in the stick's order; THIN=dm leaves the pool LV's device
  out.
- The stick shows through: `host.hostname` "backotter", `swaps` the
  stick's zram0 (the guest's swap is absent), loop0/1, sr0, zram0,
  `boot.cmdline`, kernel release.  Filter offline in bko-holt (read
  /etc/hostname, honour `--only-disk`) or allow them.
- Wrong, not allowed: BIOS guests (rocky10-lvm, fedora44) dump as UEFI
  via shim from the stick VM's NVRAM.  Boot BIOS guests' sticks under
  SeaBIOS in QEMU, or detect the installed loader.
- ZFS: altroot `/mnt/bko-src` in dataset mountpoints and pool
  properties; `cachefile=none`, `readonly=on`; the image's zpool.cache
  carries the installer's hostid.
- Degraded: `md.members` and `disks` lack the missing members and the
  missing disk's partition table, and `warnings` is empty.  D2's full
  member list and warning come from the opener (`mdadm --examine` slots,
  the ZFS labels' vdev tree).
- btrfs subvolume paths mix `<FS_TREE>/x` and `x/y` forms: check on the
  running guest.

**S4 must:**
- Replace `refuse_unhandled`, `find_roots`, `is_internal_dev`,
  `refuse_unmounted` and `mount_installed`: all stop at dm, md, LVM,
  btrfs subvolumes or ZFS.
- Fix v1's `mount_installed`: `findmnt -enro SOURCE,TARGET,...` shifts
  columns when SOURCE is empty (a nofail line whose disk is missing); put
  SOURCE last or use `-P`.
- `release_mnt` before every close, the btrfs top-level and
  /run/keystore mounts included.
- Coverage exceptions, decided 2026-12-08 (D9): ubuntu26-raid's three
  unmounted ESP copies and ABRoot's `init` are mounted and backed up;
  ABRoot's future root and ZFS noauto boot environments (void-zbm-enc's
  `void-6.18`) are named in run.log like D8.
- Since 2026-12-22 the backup also holds the layout's own `backup_sources`
  against what is open (bko-store `gaps`): one that isn't, and that the opener
  didn't name, is on the confirm screen and in the last line (stick-backup.md,
  "Raw volumes").
- D2 gap: a plain partition fstab needs, on the missing disk
  (debian13-stack drop 0: /boot/efi, not nofail).  stack.sh warns and
  skips it when an array is degraded; decide.
- Don't read btrfs "state E" in dmesg (every rescue=nologreplay mount
  prints it) as an error.
- Stick (S4/S7, stick/): mask lvm2-monitor.service (its boot `vgchange
  --monitor y` runs without metadata_read_only), set event_activation=0
  in lvm.conf, mask the mdcheck timers.

**S5 must:** decide snapper snapshots under a mounted /.snapshots
(backed up as plain directories today; rustic runs without
`--one-file-system`) and leap16's qgroups; recreate Ubuntu's ZFS keystore
zvol with its LUKS header (D4); try `--keep-luks-header` under setro.

**Still open:** ZIL replay; a degraded VG (missing PV,
`--activationmode`), thin pools needing repair or with external origins;
stale or kicked md members, mid-resync arrays, 0.90 metadata; multi-device
and degraded btrfs; qubes43 (thin behind LUKS and Xen) and guix15-lvm not
run; TPM-only LUKS only in the lab; the `blkdebug` read-error case (S6);
copland has no stick image in `~/backotter-work/images/linux/test`.

**Commits:** runner c099d2af; btrfs e4f8cb2b; stack 235a6c84; luks
ac37746a; md f5209428; zfs 3e2b1a7a; lvm 105cfe78.

## S2 built (2026-12-08)

`bko-holt source open --disk DISK... [--key-file NAME=FILE]... [--altroot
DIR] [--allow-uncovered] [--json]` and `bko-holt source close [--json]`
(holt `src/source/`; document `bko-holt-source`, holt-json.md).  It does
section 1's order with S1's commands and "S2 must" above; every command
goes through an injectable host, and the unit tests run each layer on fake
devices (degraded md and ZFS, thin LVM, crypttab renames, D3 and D5
refusals, partial opens closed again, close twice, the stick refused).
Where it departs from the plan:

- Key files only: no passphrase prompt (S4's stick script prompts and
  hands the file over).  `NAME` matches a UUID, `luks-UUID`, a crypttab
  name, a device, a ZFS dataset or `POOL/keystore`; the files named for a
  volume are tried first, then the rest.
- A filesystem on the disks that the installed system doesn't mount
  stops the open (`uncovered`) unless `--allow-uncovered`, which lists it
  in `unmounted` instead.
- An fstab, crypttab or mdadm.conf that is there but can't be read stops it
  too (`config_unreadable`); with `--allow-uncovered` it counts as empty, and
  a note says so.  Unsaid, an all-btrfs machine's /home would only be listed
  as not mounted.  deepin's fstab stops it either way.
- Refusals are the `bko-holt-source` document itself (`ok` false,
  `refused`, exit 1), not a `bko-holt-error`; bad arguments and
  `not_root` (new) are `bko-holt-error`, exit 2.
- Refused for now: a partial VG (`vg_partial`), a multi-device btrfs with
  a device missing, a seed's too, two built on one seed (`btrfs_unhandled`:
  Linux mounts one at a time; one whose seeds are all here is opened, and
  the seed counts as mounted with it, QA 66), IMSM and DDF md containers (`md_unhandled`).  A stale
  md member (fewer events) is left out and named in `degraded`.
- D3 is checked up front for every ext3/4, XFS and btrfs on the stack,
  mounted or not; D5 for LUKS2 from `luksDump --dump-json-metadata`, for
  LUKS1 from luksDump's keyslots plus clevis's LUKSMETA slots.
- md names: mdadm.conf's, else the superblock's name (`/dev/md/NAME`),
  else `/dev/md/bko-<uuid8>`.  ABRoot's present root from `vos-boot`'s
  grub.cfg, as lvm.sh does.
- md arrays of whole disks, partitioned inside (QA 25, 2026-12-24): with
  metadata 1.0 and 0.90 the array's data starts where the disk does, so
  the kernel shows the array's partitions on each disk of a RAID1 until
  mdadm, which removes them, assembles from the disk itself.  blkid gives
  the disk `linux_raid_member` and leaves its table out (util-linux 2.41.5
  on image files, GPT and MBR).
- Two or more disks of such an array are refused (`md_unhandled`,
  `source/halves.rs`), alike or not, before anything is opened: load makes
  no partitions in an array (`md_partitions`), but one disk has all of
  them, and of its backup load makes a plain disk with the same
  partitions, UUIDs and files (seen on real arrays).  So is a data array
  beside a system disk.  `--allow-uncovered` lists the other disk of that
  one instead, but not of an array that any part of the system's root is
  on: a device of its btrfs or a seed device under that, a disk that its
  LV is on, or a device of its ZFS pool.
- Those are disks whose superblocks name one array and that have a file
  system in common, at the same place, however much else differs (swap
  space doesn't count); and a spare, or a disk that is still being rebuilt
  (not one that is only marked as written to, as after a power cut), with
  the other's table or none that can be read.  A disk that lost its table
  is looked at where the others have their partitions.  An MBR whose last
  partition ends past the array can be the array's, as the kernel cuts it
  short there; a GPT that was written for the whole disk can't.  A 0.90
  superblock that is where the last partition's own would be is the disk's
  if it is for more than that partition has.
- The refusal names a disk to back up from only where all that tells agrees
  that the array went on with it and without the others: it has more
  events, it no longer lists them and they still list it, and of the file
  systems that they have in common some were written to later on it and
  none on another.  An ext tells when in its superblock, an XFS in its log,
  at whose end the inodes it changed last are, with their times
  (`source/logged.rs`); in LVM each of them does; and an XFS and a btrfs
  count what was written.  A disk that is a spare, still being rebuilt or
  not reached yet by a sync from the first one, or that lists bad blocks,
  is never the one: the refusal says so, and names the other, unless
  something tells that it is the older one, or nothing that they have in
  common tells.  Either will do, if the machine runs on the array, where
  events, lists, times and counts are the same and no sync is left to do.
  Else (nothing but LUKS in common, a clock that was set back, RAID given
  up, a power cut) it can't be told: back up from the disk that the machine
  runs on now.  Each of these also names the running system as another way.
  (By reckoning, 15 ms to get to a place and 7 to read a MiB, a hard disk
  with 100 logical volumes takes no more than some eight seconds to tell.)
- One of its disks alone is opened as the disk it looks like.  So is any
  that an older array left its superblock on (`parted mklabel` leaves a
  0.90 one): by itself no disk tells which it is.  A note names the array
  and when the superblock was last written, and says that if the machine
  does run on that array, the backup is of one half, maybe an old one,
  which load restores as a plain disk.  It adds what else is known: that the
  disk is a spare, an unfinished copy (with metadata 0.90 a spare may be
  one) or one with bad blocks, and that the array went on without it, if
  another disk that is opened says so.  Two such disks with nothing in
  common, so with uses of their own, aren't refused for it.
- An array that ran and was stopped leaves its disks without partitions.
  One of them alone is refused until its table is read again
  (`partitions_unread`, which says how).  Where the installed system's
  fstab names a partition of the array (`/dev/md0p1`), no disk has it: the
  refusal says to name it by its UUID there.
- As before are metadata 1.1 and 1.2, whose disks show no partitions, so
  that there is no other way to back them up, and other levels, firmware
  RAID and arrays on partitions.  A note warns of each array that is
  opened and has partitions: its files are backed up, but load makes no
  partitions in an array, so it doesn't restore that layout.
- Inactive boot environments (canmount noauto, mountpoint /) are listed in
  `unmounted`, so the caller can say they aren't backed up.

Review fixes (2026-12-08, after f676ca61's two reviews):

- lsblk `-p` prints KNAME as a path: kernel names are kept bare (every
  `--disk` form panicked or missed on a real host; the fakes now print
  what lsblk prints).
- md: `--run` always (spares made the member count wrong); `missing` from
  the kernel's `md/degraded`; an array a failed assembly left inactive
  (no `/dev/md/NAME`: udev skips inactive arrays) is stopped through its
  members' sysfs holders before the guard lifts, and close finds an array
  the same way when its link is gone.  Members one event behind are still
  left out as stale (S1's rule; mdadm would take them).
- LVM: any LV, hidden ones included, other than linear, striped, thin and
  a thin pool's own parts stops the run (`lvm_unhandled`): LVM keeps RAID
  and mirror sub-LVs, snapshot COW, VDO and pvmove writable whatever
  `read_only_volume_list` says.  `--poll n` on every activation and
  `use_lvmpolld=0`.  LVs LVM skips at activation (thin snapshots, `k`)
  stay closed and are listed (`lv`).  A thin pool's health is read off
  its metadata superblock (`needs_check`) and `thin_check -q` on the
  read-only `_tmeta`: LVM's health columns are blank offline.
- LUKS2 with integrity (dm-integrity) is refused (`luks_unhandled`), and
  so is one whose online re-encryption was interrupted: opening it repairs
  it first, which writes.  Every LUKS volume there is looked at before a
  key is asked for.
- holt never takes two block devices for one disk by itself, whatever their
  WWNs, serial numbers and contents: only every byte compared would tell a
  copy that has changed since from a second path, and one taken for a path
  is a disk left out of the backup.
- So `source open` refuses two devices with one identity (LUKS volume, PV,
  md member, ZFS vdev, btrfs device, root), with `--allow-uncovered` too.
  Where their disks have one WWN it says that they may be one disk by two
  paths: `--disk` without one of them opens it all by the other, or shut down
  and disconnect one.  A disk left out that has the WWN of an opened one gets
  a note, as it may be a copy that has changed; the dump's `--only-disk`
  warns of it the same.
- The dump has every disk.  Of those with one WWN (no maker's default) it
  warns: a restore asks for a target for each, and the way to a dump of one
  disk is to shut down and disconnect a path.  It never says which path, or
  that one can go while the system runs: a use may not show (an external
  journal, another mount namespace, a guest).  Not of those under a
  multipath map.
- A disk with a partition table and none of its partitions is refused
  (`partitions_unread`): nothing on it would be opened or named.  Not one
  that holds something as a whole (FAT, a RAID or pool member), nor one
  whose table is empty; but a RAID member that can be a half of a RAID1
  that is partitioned inside is, until its table is read again.  All the
  disk's paths are named at once.
- A GPT the kernel doesn't take (`parttable::unshown`) is named by what is
  wrong: its primary copy damaged and the backup good (`partx -u DISK` shows
  the partitions with nothing written), made for another sector size (a dock)
  or for a larger disk.  Refused the same, or with `--allow-uncovered` noted,
  listed in `unmounted` (fstype `gpt`), and named in a `no_root` or
  `fstab_device_missing`.  A GPT whose start is gone too, or a protective MBR
  with no copy of a GPT (a wiped disk, more often than not), is only noted
  and listed; so is a disk that can't be read (fstype `unknown`).  The dump
  warns of each, md arrays too, that it has none of the partitions, but not
  where the disk is held, mounted or holds something as a whole.  (A FAT, exFAT
  or NTFS is none of that where the disk's first sector has a protective MBR:
  it was there before the GPT.)
- An LV and a snapshot of it that LVM activates (no `k`) hold one
  filesystem twice: refused (`btrfs_copies`, `two_roots`), as nothing says
  which is wanted; removing it or `lvchange --setactivationskip y` is the
  way out.
- LVM: a volume group with an exported or foreign one's name is opened and
  closed with that one's PVs filtered out (LVM's own answer, `--select
  vg_uuid=`, exits 0 when it matches nothing and passes over a thin pool's
  hidden LVs).  Two that could both be opened are refused.
- Only ext2/3/4, XFS, btrfs and vfat are mounted from fstab; any other
  type (bcachefs, f2fs, ...) is `fs_unhandled`, or listed with
  `--allow-uncovered`.  A line whose device is neither a tag nor in /dev is
  passed over with a note: a mount of an image file or a directory, or of
  the directories mergerfs pools, which
  the tree has as it is, or a share (GlusterFS, Ceph, 9p, ...).
- `source open` and `close` hold a lock (`source.json.lock`) for their
  whole run; one meeting the other's is `busy`.
- Names: unless crypttab names every LUKS volume, each otherwise, and the
  one `/` is on by a tag, the installed system's /boot, /efi and
  /boot/efi are probed for
  loader entries, grub.cfg and limine.conf (Limine's lines don't choose
  the btrfs root).  Under a wrong name another disk's files are backed
  up as the machine's: a volume gets only a name that is certain, and
  else stays `luks-<UUID>`.  The volume `/` is on, known by where `/`
  was found, has fstab's name for `/`, if that is no LV that `/` is on
  as well (a btrfs on both).  Where fstab has a tag there, it
  is called as crypttab has it by a tag, then as the configuration has
  (grub's defaults, /etc/kernel/cmdline, /etc/default/limine), then an
  entry or Limine's line that boots it, then crypttab by /dev/sda2, and
  a comment last; crypttab by /dev/sda2 goes before the entries where a
  line that boots the system has no name for it, or none was read.  Such
  a line
  has its UUID, or is `cryptdevice=` or `cryptroot=` with any tag or
  path of its, as these open no other volume: the kernel numbers
  /dev/sda2 as it finds the disks, on the stick maybe in another order.
  One whose `root=` is /dev/mapper/NAME doesn't boot the system where it
  calls the volume `/` is on otherwise, nor does one with its `root=` on
  a seed device of the root's btrfs.  /etc/default/limine isn't read
  at boot and may be left over: it doesn't give a volume here a name that
  an entry or a comment has for another, or crypttab for a disk that is
  gone, nor one where the entries that boot the system have another.
  `rd.luks.uuid=` and `luks.uuid=` open a volume and don't name it: by
  them it is `luks-<UUID>`, unless crypttab, by /dev/sda2 too, or a line
  with its UUID has a name for it.  One that crypttab has for another
  volume here isn't its where only a comment has it; nor is one that
  fstab mounts as another filesystem than `/`'s, where crypttab or a line
  that counts has it for another here, or it is the `luks-<UUID>` of one.
  No other volume gets that name, whatever crypttab or an old entry has.
  Another is called as crypttab has it, else as the configuration has,
  but for a line that has that name for one here: it is of other days.
  An entry may be old, or another system's: its name counts only where
  neither crypttab nor the configuration has it for another volume, nor
  an earlier line another for this one; a comment's and Limine's, never.
  Where the configuration has no command line, a name that every entry
  booting the system has, and no file for another volume here, counts as
  the configuration's, also against crypttab's line for a disk that is
  gone.  Where crypttab has a name for a volume here and the
  configuration, or an entry that boots the system, has it by UUID for
  another here that crypttab doesn't name, or where two here have the tag
  on crypttab's line, one may be an old disk, and the open is refused
  (`names_differ`).  So it is with a name that fstab uses, where the
  configuration has it for one and an entry that boots the system for
  another (one of Limine's where that is /etc/default/limine), or where
  one of the two is the volume `/` is on and no line with that `root=`
  names it so.  Where the files call two volumes here alike, or one
  that fstab mounts otherwise than it is called, some are of other days:
  another volume than the root's then gets no name of crypttab's or an
  entry's that may be of those (by /dev/sdb1; one that crypttab or a line
  that boots the system, or without a configuration any file, has for a
  volume that isn't here as well), and what fstab needs is refused as
  missing.
  One name never goes to two: a system copied to
  another disk keeps its names, so where `luks-<UUID>` is another
  volume's, or may be, the one with that UUID is opened as
  `bko-luks-<UUID>`.
- Roots: a btrfs root inside another (nspawn, containers) is content; with
  several ZFS boot environments at `/` and no bootfs, the canmount=on one;
  other boot environments' children are left unmounted and listed.
- fstab `noauto` lines whose device is away are listed like nofail ones.
- Coverage exception decided here (reversible): ABRoot's other root is
  listed in `unmounted`, like another boot environment, not refused.

## S2 results (2026-12-08)

**Runner:** S1's `stacks-spike.py`, image dev.20261207.3bf42c7, with
`--holt` a static linux-amd64 build of this head (holt-warm's tree on
cinqcent, Rust 1.94.1, `+crt-static`) and `stacks-spike/source.sh`
(73725279), which does only `bko-holt source open --disk SERIAL...
--key-file NAME=FILE... --json`, `bko-holt dump --only-disk` in a chroot
of the opened root, and `bko-holt source close --json`; then it checks no
state file, md, dm, pool or mount is left and every disk is read-write
again.  Strict coverage first; when `uncovered` is the only refusal, the
open is run again with `--allow-uncovered`.  Hosts by pick-host:
cinqcent, chopin.  First pass with f676ca61+dcad6125's build; five bugs
found, fixed in d02bf24b, and the affected guests run again with its build
(sha256 a2a9b2aa...).

**Every guest held:** every attached disk hashed the same, clean poweroff,
nothing left open after close or after a refused open.

| Guest | Run | Same | Open | What the document says |
|---|---|---|---|---|
| ubuntu26-luks | whole | yes | ok | luks, vg; reopened under crypttab's name |
| alpine324-luks | whole | yes | ok | luks (luks-keyfile), vg |
| debian13-hostile | whole | yes | ok (2nd) | LUKS1 `vda2_crypt`; /data by `PARTLABEL=data,\040"x"` (1st: fstab_device_missing, bug) |
| rocky10-lvm | whole | yes | ok | vg; XFS `ro,norecovery` |
| alpine324-lvm | whole | yes | ok | vg; swap listed |
| vanilla3 | whole | yes | ok (2nd), allow-uncovered | thin by hand; root vos-b (btrfs), vos-a listed as ABRoot's other root; `init` LV uncovered (1st: two_roots, bug) |
| fedora44 | whole | yes | ok | btrfs subvol root, /home; "/" in `mounts` (1st: missing, bug) |
| leap16 | whole | yes | ok | btrfs `@/.snapshots/1/snapshot`, 10 subvolume mounts; `@` listed (D8) |
| ubuntu26-raid | whole | yes | ok, allow-uncovered | md0 (mdadm.conf's name), vg; 3 ESP copies uncovered |
| ubuntu26-raid | drop 1 | yes | ok, allow-uncovered | `degraded` md0 raid10 3 of 4, `missing` 1; note once (1st: twice, bug) |
| rocky10-raid5 | whole | yes | ok | md boot + pv00, vg |
| rocky10-raid5 | drop 0, drop 2 | yes | ok | both arrays in `degraded`, 2 of 3 |
| rocky10-raid5 | drop 0+1 | yes | refused, as meant | `needs_force` (pv00, 1 of 3); boot listed degraded; everything closed |
| ubuntu26-zfs | whole | yes | ok (2nd) | bpool, rpool; /home, /root, /srv, /usr/local, /var/* mounted (1st: all "inside another boot environment", bug) |
| ubuntu26-zfsmirror | whole | yes | ok | md /boot, pool, keystore, zfs_key |
| ubuntu26-zfsmirror | drop 1 | yes | ok | `degraded` md0 and rpool (DEGRADED, vdev UNAVAIL) |
| void-zbm-enc | whole | yes | ok | zfs_key; `void-6.18` listed as another boot environment |
| debian13-stack | whole | yes | ok | md 0/1, LUKS, vg; /boot/efi and /boot/efi2 |
| debian13-stack | drop 0 | yes | ok | both md degraded; /boot/efi `missing` with the WARNING (D2 gap: listed, not refused) |
| debian13-stack | drop 1 | yes | ok | both md degraded; /boot/efi2 `missing` (nofail) |

**Bugs found and fixed (d02bf24b, each with a unit test):**
- ZFS: Ubuntu's `rpool` and `rpool/USERDATA` (canmount=off, mountpoint /)
  were taken for other boot environments, so the root's own /var, /srv,
  /usr/local and the homes were left unmounted: a backup would have
  missed them.  A canmount=off dataset or an ancestor of the root is no
  boot environment; a dataset goes with its nearest one.
- fstab `KEY="VALUE"`: only a pair of quotes is taken off (the GPT name
  `data, "x"` lost its last quote); by-* link names decode udev's `\xNN`.
- btrfs: unmounting our own top level dropped the root's "/" from
  `mounts`.
- ABRoot on btrfs (vanilla3's thin LVs): the candidates now carry the
  filesystem label (was `two_roots`).
- The second pass's notes replace the first's (degraded md noted twice).

**Departures and harness notes:**
- Two zfsmirror runs never booted: the run name (`--tag` repeating the
  guest) made QMP's socket path longer than 108 bytes.  Use short tags;
  the runner could cap the name.  Their saved copies were removed.
- Strict coverage refuses stock ubuntu26-raid (three unmounted ESP copies)
  and vanilla3 (`init`): S4's coverage exceptions, still to decide; the
  rest of each run is with `--allow-uncovered`.
- Not rerun on d02bf24b (paths unchanged): ubuntu26-luks, alpine324-luks,
  rocky10-lvm, alpine324-lvm, rocky10-raid5 (4 runs).

**S3 needs:** the dumps above come through the command now (layout.json
per run in the logs); compare them with the running guests' dumps, with
S1's "S3 must" list (running-system fields, the stick showing through,
ZFS altroot in mountpoints, degraded members).  ubuntu26-zfs's dump now
holds every dataset of the root, which S1's never had by this command.

## S3 results (2026-12-08)

**Runner:** for each S1 guest, the running dump (`stacks-running.sh`:
the guest booted with `vm-run --snapshot`, disk serials BKOS1D<N>,
`bko-holt dump --only-disk`) against the offline dump (`stacks-spike.py
--bus virtio [--bios]` with `stacks-spike/source.sh`: `bko-holt source
open`, `dump --only-disk` in a chroot of the opened root, `source close`),
compared by `stacks-dumpdiff.py`, whose normalizer takes out the
booted-environment fields (`--rules` lists each with its reason).  BIOS
guests' sticks boot under SeaBIOS (`--bios`); rocky10-lvm also once under
OVMF.  Stick image dev.20261207.3bf42c7; bko-holt static linux-amd64
(holt-warm's tree on cinqcent, Rust 1.94.1, `+crt-static`).  Hosts by
pick-host: cinqcent, chopin.

**Rounds:** Compare (0716dfa3, d02bf24b's build) found six offline-only
bugs (A-F below); fixed in 1f34befb, reviewed, review fixes a2da6f63;
rerun of every guest on a2da6f63's build; two more fixes 04e4507f and two
normalizer rules fd59807a; rerun of the ten guests with a vfat mount plus
rocky10-raid5 as the control on 04e4507f's build (sha256 e8f6c412...).
The running dumps were not made again: every change is in `source open`
or behind the offline test (`Sys::source`), so the running dump is
unchanged (unit tests dump the same trees both ways).

**Every run held:** disks hashed the same before and after, the script
exited 0, clean poweroff (15 runs on a2da6f63, 11 on 04e4507f).

| Guest | Stick | Compare | Now | Normalized beyond run_time, kernel, cmdline |
|---|---|---|---|---|
| ubuntu26-luks | UEFI | 1 | 0 | nvram, loader_evidence, firmware_live, rig_machine, runtime_devices, swaps, read_only, mount_state, fs_live, udev_links, kernel_names, devno, dm_discard, zone_alias |
| alpine324-luks | UEFI | 4 | 0 | as ubuntu26-luks, bar fs_live and zone_alias |
| debian13-hostile | UEFI | 3 | 0 | as ubuntu26-luks |
| rocky10-lvm | BIOS | 1 | 0 | nvram, loader_evidence, rig_machine, runtime_devices, swaps, read_only, mount_state, udev_links, kernel_names, devno, dm_discard |
| rocky10-lvm | UEFI | 1 | 0 | as with the BIOS stick (firmware.mode bios, loader grub from the disks) |
| alpine324-lvm | UEFI | 4 | 0 | as alpine324-luks |
| vanilla3 | UEFI | 12 | 0 | as ubuntu26-luks, plus thin_pool_dev |
| fedora44 | BIOS | 1 | 0 | nvram, loader_evidence, rig_machine, runtime_devices, swaps, read_only, mount_state, fs_live, udev_links, devno |
| leap16 | UEFI | 2 | 0 | as fedora44, plus firmware_live |
| ubuntu26-raid | UEFI | 1 | 0 | as ubuntu26-luks |
| rocky10-raid5 | BIOS | 1 | 0 | as rocky10-lvm, plus fs_live (md events) |
| ubuntu26-zfs | UEFI | 36 | 0 | as ubuntu26-luks bar kernel_names and dm_discard, plus zfs_live, zfs_alloc |
| ubuntu26-zfsmirror | BIOS | 9 | 0 | as rocky10-raid5, plus zfs_live, zfs_alloc, zone_alias |
| void-zbm-enc | UEFI | 18 | 0 | as ubuntu26-zfs bar zone_alias |
| debian13-stack | UEFI | 5 | **1** | as ubuntu26-luks; left: `boot.esps` order (class 3 below) |

**Bugs fixed (offline only, each with unit tests):**
- A hostname: the stick kernel's "backotter"; now the installed system's
  (/etc/hostname, Slackware's /etc/HOSTNAME, OpenRC's conf.d/hostname).
- B loader and firmware: BootCurrent, LoaderInfo and shim's MOK
  variables were the stick's boot (via_shim true on Alpine and Void, a
  BIOS machine reported UEFI from a UEFI stick).  Now NVRAM's first entry
  for the system's own ESPs (Windows Boot Manager's passed over), else the
  ESP's files, shim beside GRUB (shimx64.efi, SUSE's shim.efi) meaning
  shim; UEFI vs BIOS from the disks (`efi::machine_is_uefi`: an NVRAM
  entry for a system ESP, else MBR boot code without an ESP is BIOS, an
  ESP without it UEFI, else as the stick booted); the stick's volatile
  variables are dropped from `boot.efi` (`efi::offline_boot`).
- C fstab options: `source open` mounted non-btrfs filesystems with the
  clean options alone (vfat lost umask/fmask/dmask and utf8, ext4 errors=
  and noatime).  Now fstab's options that shape the tree or the mount
  (`parse::fs_options_fat`), never noacl, nouser_xattr or errors=panic;
  a vfat line silent on utf8 and iocharset gets the installed kernel's
  defaults from its config (`parse::fat_defaults`: Ubuntu's no utf8 and
  iso8859-1, Debian's and Vanilla's utf8 and ascii; utf8 without a
  config); a refused mount falls back to the clean options, keeping utf8.
- D ZFS altroot: dataset mountpoints carried /mnt/bko-src, hiding the boot
  environments (ZFSBootMenu bes, inactive-BE backup_sources); stripped.
- E ZFS read-only import: allocated 0; now the root dataset's used
  (within 1% of the running value; raidz parity and thick zvols' reservations
  make it rougher; normalized as zfs_alloc, load's one-disk fit reads it).
- F ABRoot: the dump read the lower /etc (empty fstab, no machine-id, no
  abroot.json); `source open` records the overlay upper and the offline
  dump reads /etc through it (upper wins, whiteouts and opaque directories
  hide, links resolved from their place in /etc).  Nothing is mounted over
  the tree: the backup still reads the lower /etc.

**Normalizer rules added in the reprove** (`stacks-dumpdiff.py`):
`loader_evidence` (the reasons name the running system's own boot or the
disks; name, package and via_shim still compared) and `zfs_alloc`.

**For the user:**
- Class 3, the running dump: debian13-stack lists `boot.esps` in mount
  order (systemd mounted /boot/efi2 first), and load runs grub-install on
  `esps[0]`.  Ordering by fstab or by BootOrder's ESP changes the running
  dump, so it waits for your approval.  It is S3's only open difference.
  Approved 2026-12-08 as D10 (fstab's ESP first), with an fsmeta/judge
  comparison of restores old vs new before it ships.
- C changes what a stick backup reads (vfat modes and names, as the
  running system has them).  No production path uses `source open` yet;
  before S4 wires it into `bko-stick-backup`, it needs your approval and
  an fsmeta/judge comparison.  Approved 2026-12-08 as D11, the comparison
  (stick backup vs running backup) still to run.
- Fields load reads that an offline dump cannot have: `os.kernel_release`
  (reformat's oldest kernel), `boot.cmdline` (resume_offset, LILO's root),
  `storage.swaps` (a swap file not in fstab is lost offline), devno
  (LILO's numbers).
- A UEFI machine read from a BIOS-booted stick records no firmware
  variables (a warning says so).

**S4 and S5 need:**
- `bko-stick-backup` on `bko-holt source open`: the offline fixes key on
  its state file (/run/bko-holt/source.json); the stick's own
  `mount_installed` path writes none, so A, B, D, E and F do nothing
  there yet, and C lives only in the opener.
- ESPs not in fstab (systemd's gpt-auto /efi, clr-boot-manager's /boot,
  proxmox-boot-tool's) are not mounted by the opener, so the offline dump
  has no inventory of them and falls back to how the stick booted.
- A dual-boot ESP whose first NVRAM entry is another distribution's loader
  names that loader offline.
- TrueNAS data pools (altroot /mnt on the running system) would still
  differ after the strip (unchecked).
- S2's coverage exceptions (ubuntu26-raid's ESP copies, vanilla3's init):
  decided as D9, to be built in the Holt phase.

## Holt phase (2026-12-09): D9, D10, what S4 and S5 call

Built and unit-tested on the Mac only.  Nothing has run on the farm (the
user's instruction, 2026-12-09).

- **D10** (9ea3cd99): `boot.esps` starts with fstab's /boot/efi ESP
  (else /efi, else /boot when that is the ESP).  The rest follow by
  mount point, then by device.
- **D9** (93b6b73e).  `source open` mounts read-only:
  - ABRoot's init LV at /boot/init;
  - clr-boot-manager's ESP at /boot;
  - gpt-auto's ESP at /boot or /efi;
  - every other ESP that nothing mounts at `/run/bko-esp/PARTUUID`, on a
    tmpfs over the root's /run that carries its mode, owner, xattrs and
    times.

  The document lists them in `extra`, and the state file lists the
  `/run/bko-esp` ones as `tree_esps`.  The dump puts those in boot.esps
  (with `mounted_at`) and in backup_sources (`from` null, a vfat mount
  hint).  Load mounts them for the restore.  The boot stage then
  unmounts them, removes the directories, and keeps /run's times.  Load
  also now mounts gpt-auto's ESP at /efi or /boot when no fstab line
  does (holt-json.md, `bko-holt-source`).
- **(c)** `dump --keep-luks-header all` (d68ec16e).  The rest was there:
  load's `luksHeaderRestore` (`luks_keep_header`), `--key-file NAME=FILE`
  (LUKS and ZFS), LUKS1 made anew with the dumped UUID, several `--map
  SRC=DST`, and `--fit-largest`.

**What S4 calls** (`bko-stick-backup`):

1. `bko-holt source open --disk SERIAL... --key-file NAME=/run/...
   --json`.  Key files go in RAM, mode 600, and are named in argv only by
   path.  Drop `--allow-uncovered`: D9's filesystems no longer need it.
2. `chroot_dump` as now, adding `--keep-luks-header all --luks-header-dir
   /run/backotter/luks-headers` to DUMP_EXTRA.  Its `unbind` unmounts
   only the stick's binds: `umount --recursive "$SRC/run"` takes the
   bind on top, not the tmpfs under it.
3. The backup of `$SRC` as now.  `/run` is now a mount in the tree; the
   whole tree is read, so the ESP copies are backed up.
4. The kept headers can't go in the read-only tree.  Make them a second
   snapshot: `rustic-bko backup /run/backotter/luks-headers --as-path
   /.bko-holt/luks-headers`, tagged with the main snapshot's ID.
5. `bko-holt source close --json`.

**What S5 calls** (`bko-stick-restore`):

1. `bko-holt luks-headers LAYOUT DIR --repo R --password-file /run/... 
   --snapshot HEADER_SNAPSHOT`.
2. `bko-holt load LAYOUT --luks-header-dir DIR --key-file NAME=FILE...
   --map SERIAL=DST... [--fit-largest PCT]`.

**To run later** (farm, then the user's OK):

- QEMU cases:
  - `ubuntu26-raid`: open lists `esp_copy` for the second ESP; the backup
    holds `/run/bko-esp/*`; the restore fills both ESPs; the guest boots
    from each disk alone.
  - `vanilla3`: `abroot_init` at /boot/init.
  - `solus*`: `esp_cbm`.
  - A gpt-auto guest (systemd-boot, no fstab ESP line): `esp_gpt_auto`.
  - `proxmox9` (ZFS root, proxmox-boot-tool): `esp_copy` for both ESPs.
  - A dump under `source open` for each S3 guest: matches S3's except
    the added sources.
  - `--keep-luks-header all` under setro on `ubuntu26-luks` (S5's
    question).
  - `t2 self-test`, and the holt-warm cargo tests on Linux.
- fsmeta/judge comparisons, before shipping:
  - D10: restores from old and new dumps of a two-ESP guest
    (`debian13-stack`).
  - D9's load: restores of a running gpt-auto guest, old and new.
  - D11: a stick backup and a running backup of the same guest.
  - Restored /run's mode, owner, xattrs and mtime against the source.

## S4 built (2026-12-09)

Built and unit-tested on the Mac only (the user's instruction: no farm use).
`bko-stick-backup` and `bko-stick-lib` take stacked disks through `source
open`/`close`; stick-backup.md, "Stacked disks", says how.  One departure
from "What S4 calls": the kept LUKS2 headers go into the main snapshot
(`--add-file /.bko-holt/luks-headers/FILE=...`, as system.json does), not a
second snapshot, so `bko-holt luks-headers --snapshot` takes the backup's own
ID.  Unit tests: testvm/test2/tests/test_stick_backup_stacks.py (a fake
bko-holt and lsblk).

Written, to run later (farm, then the user's OK):
- stick-backup-qemu.py: Q5 (now a backup), Q35 (each stacks guest), Q36
  (degraded), Q37 (PARTIAL by blkdebug), Q38 (refusals), Q39 (the serial
  console and the VT's keyboard note).
- D10: `testvm/realworld/stacks-d10-compare.py` (two ht1.sh runs of
  debian13-stack, bko-holt c5b5bc06 and 9ea3cd99).
- D11: `testvm/realworld/stacks-d11-running.sh` (the running guest's backup
  of its vfat mounts) and `stacks-d11-compare.py` (against Q35's
  `--save-repos`).
- Open: a plain-disk guest whose ESP nothing mounts (solus, if its disks are
  plain) still takes v1's path, which refuses that ESP; D9's `esp_cbm` is
  reached only on stacked disks.

## S5 built (2026-12-09)

Built and unit-tested on the Mac only (no farm use).  `bko-stick-restore`
restores a stacked backup as section 4 says; `bko-stick-stacks` (new, beside
it, python) does the layout work.  In the order the restore runs:

- **PARTIAL and degraded marks.**  The list and the newest backup's line say
  "degraded source: NAME" for a `degraded:NAME` tag and "PARTIAL: N file(s)
  missing" for `partial:N`; the confirm screen and RESULT say it again.
  `restore-refused` and `restore-asks` are said in the list (stick-backup.md,
  "What the dump warns of").
- **D2, a degraded source.**  The opener's document comes from the snapshot
  (/.bko-holt/source-open.json; absent is fine).  `bko-stick-stacks heal`
  writes two layouts.  The healthy one adds a disk for each missing member: a
  copy of a member's disk that was there (same table and partitions, new
  disk and partition GUIDs, a new vfat serial and swap UUID, nothing else on
  it).  A missing ZFS mirror leaf's path names the new disk (/dev/vdb3: vdb),
  so a missing disk that held both an md member and a pool leaf comes back
  as one disk.  The degraded one is the dump as it is for md (load builds the
  array with `missing` slots) and the pool without its missing leaves (a
  one-leaf mirror becomes a plain disk vdev).  A raidz short a member can't
  be built degraded: refused.  When every group heals and the PC has enough
  internal disks, the healthy layout is used, and each added disk is asked
  for in the disk menu ("missing when the backup was made").  Otherwise the
  restore says why and asks for `DEGRADED`.
- **D4, kept headers.**  A layout with `storage.luks_headers` has them
  fetched into RAM (`bko-holt luks-headers ... --snapshot ID`, the backup's
  own snapshot, as S4 put them there) and given to load with
  `--luks-header-dir`.
- **The keys, before the plan and ERASE.**  Only when the layout has LUKS or
  ZFS encryption (`needs-keys`), and only with a bko-holt whose load has
  `--json` (else: "write a newer image").  load's JSON plan gives the
  questions (`keys[]`):
  - `old_passphrase` (a kept header): tried against the header file with
    `cryptsetup open --test-passphrase` (a --passphrase-file, then a
    passphrase typed already, then typed: three tries).  cryptsetup's
    "can't tell" stops it.
  - `passphrase` (LUKS1, LUKS2 without a kept header, a ZFS root): typed
    twice, MIN to MAX bytes; Enter takes the one typed last.
  - `temporary`: nothing asked.
  - `key_file_elsewhere` and any value the script doesn't know: refused,
    nothing changed.

  Each answer is a file in the run's dir under /run (umask 077, no final
  newline, read with `read -s`), named to load by path only, as
  `--key-file NAME=FILE` for each of the group's names.  The run's `keys`
  and `luks-headers` dirs are deleted on every exit.  `--key-file` and
  `--passphrase-file` (repeatable, for test benches) are new options.
- **Several disks.**  Unchanged, except that a disk a serial or `--map`
  gives is never offered for another one in the menu.
- **Re-enrol.**  `bko-stick-stacks tokens` lists the plan's `tokens[]`
  (containers made anew) and each kept header's systemd-tpm2, -fido2,
  -pkcs11 and clevis tokens (kept, but sealed to the old machine).  The
  confirm screen, the result screen ("Enrol again: ...", with the
  systemd-cryptenroll or clevis command) and RESULT (`re-enrol:`) name them.

Local checks: testvm/test2/tests/test_stick_restore_stacks.py (heal on the
corpus's ubuntu26-raid and ubuntu26-zfsmirror with a disk dropped, NVMe
names, raidz; keys, tokens, needs-keys; the key questions against a fake
cryptsetup, no passphrase in argv or logs; the order of the steps).  The
healed and degraded layouts of both guests were also planned by a scratch
copy of golden_plans.rs's planner (`common::plan`, fake rescue system):
exit 0 for all four.  The healthy raid10 plans `mdadm --create
--raid-devices=4` over four disks, and the zfsmirror's pool is a two-leaf
mirror again.

Written, to run later (farm, then the user's OK), in stick-backup-qemu.py:
- Q37 gains a restore `--dry-run` that must mark the backup PARTIAL.
- Q40: the round trips (Tests, below), ROUNDTRIP's 12 guests, each:
  - backup;
  - restore onto blank disks of the same serials and sizes under the
    guest's own firmware, after a `--dry-run` that leaves them hashing the
    same;
  - first boot with the passphrase typed by console-boot.py;
  - `bs1-manifest --compare` against the source's manifest: nothing
    unexpected.
- Q41: degraded ubuntu26-raid and ubuntu26-zfsmirror, restored whole (and
  booted healthy), then built degraded after `DEGRADED`.
- Q42: a stand-in TPM2 token beside the passphrase.  The backup passes, and
  the restore names the enrolment.

Open, for the farm runs to show:
- A clone's ESP comes back as an empty vfat: a mirrored-ESP setup copies
  it at the next update.
- A clone's swap gets a new UUID, which an fstab naming the missing disk's
  swap by UUID won't find.
- The healthy md layout is built `--assume-clean`, as every load-built
  array is.
- The restored guests boot on NVMe disks (the stick sees them so).
  Not the Alpine guests (HN2, 2026-12-10): their mkinitfs features
  (testvm/bootstrap/alpine.sh) have no nvme and load's rebuild keeps
  them, so boot C boots them on their own bus (virtio-blk, the same
  serials; stick-backup-qemu.py OWN_BUS_BOOT_PREFIXES).  Whether load
  should add the target's disk driver to mkinitfs features is open (a
  restore-output change: the user's call).

## S4-S5 code (2026-12-09)

All of S4 and S5 is written and unit-tested on the Mac; nothing has run on
the farm (the user's instruction).  Commits: Holt phase 0e1fc873, 9ea3cd99
(D10), 93b6b73e (D9), d68ec16e (`--keep-luks-header all`), df17d65d; S4
5461c8cc; S5 09bf8a05; review fixes 124f1901 (holt), 4464dc33 (scripts),
544130aa (Q38's /run case).

What is built:
- `bko-holt source open` mounts D9's filesystems read-only (`abroot_init`,
  `esp_cbm`, `esp_gpt_auto`, `esp_copy` under /run/bko-esp on a tmpfs that
  carries the root's /run metadata), each only over an empty, unmounted
  directory of the root: nothing the root has is hidden from the backup.
  gpt-auto's mount options are the installed generator's (fmask=0177 or
  umask=0077).
- The dump (D10: fstab's ESP first) lists the tree ESPs in boot.esps once
  (proxmox-boot-tool's and TrueNAS's own reading wins) and in
  backup_sources with source open's options; a dump in an opened source
  marks an ESP at /efi or /boot with no fstab line `"gpt_auto": true`.
- load mounts the tree ESPs with those options (less ro) and removes them
  first in the boot stage; it mounts a `gpt_auto` ESP where the dump had it.
  A running dump's restore is unchanged (no gpt-auto mount: that would need
  your approval); GRUB never installs onto a tree ESP.
- `bko-stick-backup` opens stacked disks through `source open` (passphrases
  asked into RAM, never argv), keeps every LUKS2 header in the snapshot,
  tags degraded:NAME and partial:N (PARTIAL says which paths are left out
  and which are in it without metadata).
- `bko-stick-restore` heals or builds degraded (a missing disk's fstab vfat
  or swap UUID goes to the disk added in its place), fetches kept headers,
  checks every old passphrase (typed, `--passphrase-file` or `--key-file`,
  all in RAM) against its header before ERASE, and lists what to enrol
  again (TPM2/FIDO2/clevis tokens, LUKS1's other keyslots).
- Deferred, pre-existing: load creates every md array `--assume-clean`,
  RAID5/6 included (parity of never-written stripes stays wrong).
- Open, needs your decision (farm run 2026-12-10, Q35/Q38/Q40
  rocky10-raid5): an md array with an internal write-intent bitmap is
  written when it starts and when it stops, read-only or not.  The kernel's
  md-bitmap `load` and `flush` both end in `bitmap_update_sb`, which writes
  the bitmap superblock (4 KiB after the md superblock) to every active
  member with no read-only check, and `blockdev --setro` doesn't stop it
  (the block layer only warns on a write to a read-only device).  The bytes
  are the same as before (`qemu-img compare`: identical; S1's sha256 check
  held), but each member's QEMU run overlay holds one 64 KiB cluster per
  array.  No mdadm option or md sysfs knob avoids it (`bitmap_type=none`
  makes the start fail).  Options: (a) assemble md over throwaway
  device-mapper snapshots of its members (the `xfslog.rs` way, copy-on-write
  in RAM), with the dump and the opener's document naming the real
  partitions, not the snapshots; or (b) accept the same-bytes rewrite of md
  bitmap superblocks: the QEMU check allows overlay writes identical to the
  base in those ranges only, with a warning.  ubuntu26-raid and
  debian13-stack have no bitmap (mdadm adds one only to arrays over
  100 GB); Anaconda always adds one.

Farm runs owed (all under `cmp-run.sh --reserve`, from a copy of this
checkout at ~/backotter-work/stickstacks-wt, hosts by `pick-host`, then your
OK; BKO_HOLT is a linux bko-holt built from HEAD, IMG a current image):

1. holt on Linux: `testvm/holt-warm test mac-main-stacks` (expect no
   failures; on the Mac 12 tests fail only there, and the lib tests build
   only with ovlorigin's `open_tree_sees_beneath` gated to Linux), then
   `testvm/test2/t2 self-test`.
2. The QEMU cases, on two hosts (S6), sized by the script (`--room`, since
   2026-12-16; a fixed 17 left solus49 0.7 GiB):
   `R=$(python3 testvm/realworld/stick-backup-qemu.py --room --cases
   Q5,Q35,Q36,Q37,Q38,Q39,Q40,Q41,Q42 --keep-failed --keep-max 2)` ("21 8"),
   hosts by `testvm/pick-host --reserve $R --guest ...`, then on each
   `cmp-run.sh --reserve $R python3
   $HOME/backotter-work/stickstacks-wt/testvm/realworld/stick-backup-qemu.py IMG
   ~/backotter-work/vms/ubuntu26-uefi ~/backotter-work/vms/ubuntu26-luks
   /mnt/bko-ram/stacks --holt BKO_HOLT --work-max ${R% *} --keep-failed --keep-max 2
   --cases Q5,Q35,Q36,Q37,Q38,Q39,Q40,Q41,Q42` (the script by its absolute
   path: cmp-run.sh runs CMD in ~/backotter-work; one guest's files peak at
   up to 16.3 GiB with the bases (Q40 solus49; Q41 13.8), and
   --keep-failed keeps a failed guest's only, at most --keep-max GiB in
   all; kept files count inside --work-max and in --room's D; a --work-max
   under --room's D is refused at once: the script's docstring).
   Each must PASS; besides each case's own checks, look at:
   - Q35: proxmox9 lists each ESP once in boot.esps; ubuntu26-raid has its
     `esp_copy`; vanilla3 `abroot_init`; solus `esp_cbm` (or v1's refusal on
     plain disks, the open question in "S4 built"); a gpt-auto guest
     `esp_gpt_auto` with its generator's options.
   - Q36 and Q41 drop disk 1 and disk 0 (fstab's ESP); Q41's disk-0 whole
     restore boots with /boot/efi mounted.
   - Q37: PARTIAL ends checked (the second retag), its words and the
     restore's dry-run mark.
   - Q38: the new ubuntu26-raid /run case refuses, disks unchanged.
3. fsmeta/judge comparisons, before shipping:
   - D10 (decision 2): `stacks-d10-compare.py OLD_RUN NEW_RUN` on two
     `ht1.sh debian13-stack` runs, bko-holt c5b5bc06 against 9ea3cd99 (the
     steps are in the script's docstring); every difference must be in an
     ESP, written by load's boot stage (judge.py's BOOT_STAGE, as fsjudge
     excuses it) or one the two sources already have (2026-12-10: the first
     run's 351 differences outside the ESPs were all of those).
   - D11 (decision 3), per vfat guest G (ubuntu26-luks, debian13-stack,
     ubuntu26-raid, leap16; not fedora44, a BIOS install with no vfat,
     whose running side stops at "mounts no vfat"): Q35 for G alone with
     `--save-repos /mnt/bko-ram/d11-G/repos`, then
     `stacks-d11-running.sh --guest G --rustic RUSTIC_BKO --out
     /mnt/bko-ram/d11-G/running`, then `sudo stacks-d11-compare.py --rustic
     RUSTIC_BKO --stick /mnt/bko-ram/d11-G/repos/G --running
     /mnt/bko-ram/d11-G/running --work /mnt/bko-ram/d11-G/compare --json
     ~/backotter-work/stickstacks/d11-G/compare.json` (the docstrings have
     the rest).  No difference outside atimes.
   - The restored /run's mode, owner, xattrs and mtime against the source:
     Q40's ubuntu26-raid round trip (`bs1-manifest --compare`); check that
     its manifest has /run itself, else compare `stat` and `getfattr` of
     /run by hand.

## S6 farm runs (20261210)

The user said "Do it" on 2026-12-10.  Every run was from a clean export of
HEAD in ~/backotter-work/stickstacks-wt (c74797a9 first, 01ef10a6 for the
retests), under `cmp-run.sh --reserve` as m, WEAR_TAG
STICKSTACKS:20261210:CELL.  No farm claim, no sync-hosts, no image built or
published, nothing pushed.  Records are under
~/backotter-work/stickstacks/20261210/ on each host; failure state under
/bkoscratch/stickstacks/20261210-*.

Inputs: TEST_IMG backotter-live-linux-dev.20261209.f5c0310-amd64.img,
rustic-bko 0.12.0+backotter.7, BKO_HOLT built from HEAD (sha256 ca46dc0c
first, 4272c2d1 for the retests).

### Per track

- holt-warm and t2 self-test (cinqcent, the Mac).  holt-warm PASS twice
  (1531 then 1633 passed, 0 failed).  The self-test failed first in five
  test files that assumed Linux (os.getxattr, /proc/meminfo, bash 3.2,
  APFS holes, the 104-byte socket path).  Fixed in the tests, 01ef10a6.
  Retest: self-test all ok.  One flake is left: the snapcore subtests of
  test_vm_update.TestInGuest sometimes pass their 6 s timeout on the Mac
  (runs take 1.7 to 5.6 s).
- QEMU host 1 (chopin) and host 2 (cinqcent).  Both hosts gave the same
  results.  First runs: Q5 and Q39 PASS; Q35-Q38 and Q40-Q42 FAIL.
  Retest at 01ef10a6: Q37 PASS; the other failures are below.
- D10 (cinqcent).  Two `ht1.sh debian13-stack` runs, c5b5bc06 against
  9ea3cd99, both PASS on their own.  The compare first failed on its own
  check 3 (boot-stage rewrites and source noise counted as D10's).  Fixed
  f646ab28.  Retest on the same runs: PASS, 6 differences in the ESPs
  (mtime), 340 from the boot stage, 11 the sources already had, 0
  elsewhere; judge.py 0 DIFF.  **D10 cleared.**
- D11 ubuntu26-luks (cinqcent): PASS, /boot/efi 12 paths identical bar
  atimes.
- D11 debian13-stack (cinqcent): PASS, /boot/efi and /boot/efi2, 14 paths
  each, identical bar atimes.
- D11 leap16 (cinqcent): FAIL on one difference only: the SELinux label.
  The running side reads security.selinux dosfs_t on all 13 ESP paths (the
  policy's genfscon label; vfat stores no xattrs); the stick records none.
  Mode, owner, mtime, names and content match.  Needs the user's call.
- D11 ubuntu26-raid (cinqcent): BLOCKED by F1 below; the stick made no
  backup, so nothing was compared.
- D11 fedora44: not applicable (a BIOS install, no vfat).  Dropped from the
  D11 list, ab1b734c.

**D11 is not cleared**: leap16 needs a decision, ubuntu26-raid waits on F1.

### Fixed (on main, not pushed)

- 9b63464a: `bko-holt load`'s usage names --json, so bko-stick-restore's
  probe finds it.  Encrypted restores ran in the retest; Q42 shows the
  TPM2 re-enrol note on its confirm screen.  A stick needs a bko-holt from
  9b63464a or later.
- 2df0f51c: `source close` retries a pool export that is busy right after
  its unmounts.  ubuntu26-zfs and void-zbm-enc now close (Q35 PASS for both).
- facadbba: bko-stick-restore leaves zvols and RAM disks out of a backup's
  disks, so the zfsmirror restore matches by serial; Q35-Q41's D4 count
  takes Ubuntu's keystore.
- 7886a967: Q37's PARTIAL names /usr/bin/ld.gold, not /usr/bin (rustic_core
  names the parent directory; worked around in bko-stick-backup), and the
  restore finds a PARTIAL backup.  Q37 PASS on retest.
- e6e78d00: Q38 no longer crashes (the truncate of a removed file) and
  counts the extra disk right.
- 7d3da2c5: Q38's log-tree prep no longer flushes the log tree away.  It
  only looks right: see N1.
- e8444d08: --keep-failed keeps only a failed guest's files, --keep-max
  bounds them, Q41's clean-up always runs, the script logs its checkout.
- f646ab28: stacks-d10-compare.py check 3 (above).
- ab1b734c: fedora44 off the D11 list.
- 01ef10a6: the self-test files (above).

### Still failing after the retest

- F1 (holt; needs the user).  `source open` does not mount the ESP copies:
  tree_esps (holt/src/source/extra.rs ~422) gives up because the root's
  /run is not an empty, unmounted directory.  ubuntu26-raid's root holds
  installer leftovers in /run (Subiquity, dated 2026-08-26).  So the
  backup refuses ubuntu26-raid (Q35, Q36, Q40, Q41) and proxmox9 (Q35).
  Unverified because of it: esp_copy, proxmox9's boot.esps, Q36's md
  degraded warning, Q41's disk-0 boot, the /run metadata check, D11
  ubuntu26-raid.  Q38's ubuntu26-raid /run case refuses, but on the ESP
  message, not on /run.  Where the copies go when /run has contents is a
  design decision.
- F2 (needs the user).  rocky10-raid5: md rewrites its bitmap superblock
  (same bytes) on a read-only start and stop.  Q35, Q38 drop01, Q40.  The
  options are in "S4-S5 code" (63cff513).
- F6 (restore output; needs the user's OK and a judge comparison).  The
  restore writes /.bko-holt/source-open.json into the restored root.
  bko-stick-backup adds it with --add-file and load's restore globs leave
  out only system.json and luks-headers.  Every Q40 restore, Q41 and Q42
  end FAIL on it, so Q42's "Enrol again:" and Q41's "Built DEGRADED" lines
  (printed on PASS only) are never seen, and no restored disk was booted.
- F7 (restore output; needs the user).  leap16: ten subvolume mount-point
  directories inside snapper snapshot 1 come back with the restore's time
  as mtime; the snapshot's copy of /.bko-holt too.
- N1 (holt).  btrfs log tree not refused.  On host 2 the prep's log tree
  never reached the disk (the overlay's superblock still says log_root 0),
  so the backup ran and passed.  The prep should check the superblock with
  an O_DIRECT read.  Host 1 reads it as a missing refusal; settle that
  first.
- N2 (holt).  The zfsmirror restore's boot-loader stage (`load
  --only-disk`) refuses the restore's own keystore zvol and its mapping as
  "here already", exits 4 and leaves md0 and rpool open (Q40, Q41).  The
  same rule as facadbba belongs in load's here-already check.
- N3 (restore output; needs the user).  void-zbm-enc: the restore leaves
  /run/bko-be in the restored root.
- N4 (harness).  Q40 gives alpine324-luks's restore no --key-file, so it
  stops at "no passphrase was given".
- N5 (harness).  Q41 zfsmirror peaked at 30.0 GiB under a 17 GiB
  reservation and filled cinqcent's /mnt/bko-ram (ENOSPC at 16:50Z; files
  moved to /bkoscratch by hand).  drop1's restored disks stay until the
  guest ends, outside --keep-max.  Another session may have hit ENOSPC then.
  Fixed by 826948b3 (one backup and one restore at a time, --work-max).
  The 20261210b reruns measured it: Q41 13.5 GiB with nothing kept (19.2
  with 5.8 kept, no STOP under --work-max 22), Q40 solus49 16.3, ubuntu26-raid
  12.4 (chopin qemu1-logs/q4*/run.log; cinqcent qemu2 B3.log, C2.log).
  --work-max 17 stopped Q41 at 17.1 with 5.9 kept, as designed (the STOP
  deleted the kept failure).  So `--reserve 17 8 --work-max 17` with
  --keep-max 2-3, kept files counting inside it (the script's docstring).
- F12/H1 (needs the user).  STACKS names solus, the farm has solus49 (run
  through a symlink).  solus49 is on plain disks, so v1 refuses its ESP
  nothing mounts and esp_cbm is not reached: the open question in "S4
  built".
- F13/B1 (needs the user).  No gpt-auto guest: gnomeos51 has no fstab and
  source open refuses it.  esp_gpt_auto is unverified.  Needs a guest (for
  example Arch with systemd-boot and no ESP line) or D9 widened.

### For the user

- Decisions: F1 (ESP copies when /run has contents), F2 (option a or b),
  F6, F7 and N3 (restore-output changes), the leap16 SELinux label (ignore
  it on vfat, or record the genfs label), solus (F12) and a gpt-auto guest
  (F13).
- Fork follow-up: rustic_core's archiver names an unreadable file by its
  parent directory (crates/core/src/archiver/file_archiver.rs); the fix is
  to attach path.join(node.name()).
- Owed after these: the fixes for N1, N2, N4, N5, the reruns, D11
  ubuntu26-raid, then S7: the image round and the Thinkpad runs, each wipe
  only after the user's yes (D7).

### H3 (20261211)

H3: arch-gptauto's gpt-auto ESP was opened with umask=0077, while
systemd 262 mounts it with fmask=0177,dmask=0077.  The fix is 8149eebe.
The user approved it on 2026-12-11, provided an fsmeta/judge comparison of
old against new came first.  That comparison ran on chopin
(arch-gptauto's only host) from an export of 08fd160e in
~/backotter-work/stickstacks-h3-wt, under `cmp-run.sh --reserve` as m,
WEAR_TAG STICKSTACKS:20261211h3:CELL.  No farm claim and no sync-hosts.
OLD is bko-holt at 4cbd6b5e (sha256 592cd6dd, the same bytes as
20261210b's build).  NEW is bko-holt at 08fd160e (sha256 6679ab82).  Each
run's log shows its sha256.  holt-warm mac-main-h3 (copland) passed 1547
tests with 0 failures.

**PASS.**  The user approved the result on 2026-12-11.
- Judge: `stacks-judge.py --backup-by-each`.  This mode, added in
  08fd160e and 7ad64937, has OLD and NEW each make their own backup and
  restore it.  Both backups and both restores PASS; D8 found 0 unexpected
  of 41776.  fsjudge of the source against NEW: 0 differences.  OLD's
  restore against NEW's: 0 unexpected, 13 from the boot stage.  The
  dumps are the same, apart from one intended line: the ESP's
  super_options (fmask=0077 becomes 0177).  The restored vfat is the
  same under both, since vfat stores no modes.  H3 changes only what the
  snapshot records, and what each restore's D8 holds against it.
- D11 with the judge's backups: OLD's FAILs on mode for 8 paths; NEW's
  PASSes, 16 paths identical.
- D11 proper (Q35 with --save-repos, the running side, the compare) with
  NEW: PASS.  Q35 passed 20 of 20 checks; 16 paths identical.  The ignored
  differences are atimes and loader/random-seed (f9402018).
- Q40 --roundtrip-guests arch-gptauto with NEW: PASS.  The restored guest
  boots, and bs1-manifest --compare finds nothing unexpected.

/boot modes in each snapshot, and in the running system's own backup.
Every path is owned by 0:0.

| path | OLD | NEW | running |
|---|---|---|---|
| boot, EFI, EFI/BOOT, EFI/Linux, EFI/systemd, loader, loader/entries, loader/keys (dirs) | 0700 | 0700 | 0700 |
| EFI/BOOT/BOOTX64.EFI | 0700 | 0600 | 0600 |
| EFI/systemd/systemd-bootx64.efi | 0700 | 0600 | 0600 |
| initramfs-linux.img | 0700 | 0600 | 0600 |
| vmlinuz-linux | 0700 | 0600 | 0600 |
| loader/loader.conf | 0700 | 0600 | 0600 |
| loader/entries.srel | 0700 | 0600 | 0600 |
| loader/entries/arch.conf | 0700 | 0600 | 0600 |
| loader/random-seed | 0700 | 0600 | 0600 |

Records are in chopin:~/backotter-work/stickstacks/20261211h3/: judge/,
d11cmp-{old,new}.*, modes-*.txt, d11-q35/, d11-compare.*, q40/, steps.txt.
The RAM bulk was deleted after the pass; nothing went to /bkoscratch.

### zfsmirror GRUB (20261211)

The bug: Q41 ubuntu26-zfsmirror drop1 restored onto 0,1 got GRUB only on the
disk the heal added.  debconf's grub-pc/install_devices still named /dev/vda
and /dev/vdb, but the stick sees the disk as nvme0n1, so only vdb resolved.
72400c69 and 06a2e5aa (boot stage only) fix it: when an entry is stale, the
boot set's GRUB disks are added too.  b4960767 changes the harness.  A
SeaBIOS guest's whole Q41 restores now check each restored disk's MBR for
GRUB on the host, then run boot C a second time in reverse order.

The retest ran on cinqcent (from pick-host) at b4960767, exported to
~/backotter-work/stickstacks-zm-wt.  It ran under `cmp-run.sh --reserve 17 8
--work-max 17` as m, WEAR_TAG STICKSTACKS:20261211zm:CELL.  No claim, no
sync-hosts.  bko-holt was built as in 20261210b's prep (sha256 1dfc780e;
the logs show it).  holt-warm mac-main-zm (copland): 1650 tests, 0 failures.

- Q41 ubuntu26-zfsmirror drop1 onto 0,1: **PASS**.  D8 found 0 unexpected
  of 152283.  Both disks' MBRs hold GRUB, and the guest boots with either
  disk first (bootindex d0,d1, then d1,d0: two boot ids).  md0 is [2/2]
  [UU] and mirror-0 is ONLINE.
- drop0 onto 0,1: PASS on the same checks, again in both orders.  The
  only FAIL is the known harness item: the /boot/efi check runs on this
  BIOS guest, which has no ESP (listed under "Still owed").
- drop1 onto 0 (DEGRADED): PASS.
- Q41 ubuntu26-raid: unchanged, 93 checks ok, 0 FAIL.
- Q40 ubuntu26-zfsmirror (whole disk): PASS, 46 checks ok.  D8 found 0
  unexpected, the root metadata is exact, the guest boots, and
  bs1-manifest finds nothing unexpected.

Records are in cinqcent:~/backotter-work/stickstacks/20261211zm/:
holtbuild.log, bin/, qemu/{Q41,Q40ZM}.log and qemu/*-logs/.  The RAM bulk
was deleted.  Cinqcent's / (which holds /bkoscratch) was full, with 942 MiB
free, so Q41's failure state was not kept.

## Decisions build and farm reruns (20261210b)

### Decisions (the user, 2026-12-10)

- E1 (F2): option (a).  Every md array source open assembles is built
  from throwaway dm snapshots of its members; md's writes go to a COW
  file in RAM.
- E2 (F1): no tmpfs over the root's /run.  The ESP copies mount read-only
  on the stick at /run/bko-holt/source/esp and are backed up as
  /run/bko-esp/<PARTUUID>, merged into the tree's snapshot.
- E3 (F6): load's restore leaves out /.bko-holt/source-open.json.
- E4 (F7): a btrfs alias's mount-point directories get the source's
  metadata back.
- E5 (leap16 D11): the SELinux label on vfat is ignored in D11.
- E6 (F12): STACKS names solus49; on plain disks an ESP nothing mounts
  sends the backup through source open.
- E7 (F13): a gpt-auto guest, arch-gptauto (Arch, systemd-boot, no ESP
  line in fstab).
- N3: load removes /run/bko-be.
- Fork fix: rustic_core names the unreadable file, not its directory.

### Built (on main, not pushed)

- N1, 0dfbbade: bko-holt was right; the harness lost the log tree.  The
  prep's SIGKILL dropped qcow2's cached L2 entries.  VM.cut() now stops,
  then quits; the prep reads log_root back from the image and fails if it
  is 0 (logtree_landed).
- E2, 3fdcf454: as decided.  bko-stick-backup backs up the tree, then the
  ESP dir with --as-path /run/bko-esp, then `rustic merge --delete` into
  one snapshot.  If the root has no /run, or its own /run/bko-esp, the
  ESPs go to coverage (a refusal).
- E6, b0f25949: unmounted_esps in bko-stick-lib; the plain path then goes
  through source open.
- E1, 19aef30e: snapshots bko-src-md-<kname>; close stops md first.  The
  dump splices them out, so members and holders read as before.  New
  refusal md_snapshot_failed.
- E3, ad7a9fb7 (238 golden plans re-blessed).
- N3, 790d910e: load already removed /run/bko-be in its boot stage; Q40
  failed because the D8 compare runs before that stage.  Fixed instead:
  the rmdir no longer moves the restored /run's mtime (a real fidelity
  bug), and meta_compare expects run/bko-be while a boot environment is
  mounted below it.
- E4, 2c626f95: the alias's mount-point directories pass the glob file
  as nodes (contents still left out).
- N2, e8ea148e: a zvol the layout makes counts as its pool's disks in the
  bystander check.
- E5, 0069d3b3 (stacks-d11-compare.py ignores selinux and atimes on
  vfat); N4, 6c904377 (Q40/Q41 pass the guest's key file); N5, 826948b3
  (Q41 frees as it goes, --work-max); bc0eb0d5 (STACKS: solus49,
  arch-gptauto).
- E7, 09fe34ad: arch-gptauto built on cinqcent and boot-checked
  (gpt-auto automount at /boot, fmask=0177,dmask=0077); shipped to
  Chopin.  Not published: see "For the user".
- Fork: rustic_core 47d8ccc5 (0.14.0+backotter.8) and rustic cae6e55
  (0.12.0+backotter.8), branch backotter, not pushed, no bin round.
  7886a967's workaround stays harmless.

### Reviews

- E1/E2/E6/N1: one defect, fixed 9b372580 (backup-esp.log and merge.log
  not cleared at run start).  Nits left: E1 reports md "discard": false
  (informational, nothing reads it); a failed act() in md_snapshot leaves
  a loop and COW file; the ESP-copies backup reads the copies in full
  each run.
- E3/N3/E4/N2: one defect, fixed 3ad7f8d2 (N2 let a bystander's zvol
  pass when zpool status could not be read).  Left: a zvol partition's
  parent still counts as a whole disk (safe side).
- Fork: no defects.

### Farm, first round (HEAD 9b372580, bko-holt 0918469f)

From stickstacks-wt exports, under `cmp-run.sh --reserve` as m, WEAR_TAG
STICKSTACKS:20261210b:CELL, --work-max equal to D.  No claim, no
sync-hosts.  Records under ~/backotter-work/stickstacks/20261210b/ on
each host; failure state under /bkoscratch/stickstacks/20261210b-*.

- QEMU host 1 (chopin): Q5, Q35 (16 guests), Q36, Q37, Q39 PASS; Q40
  PASS for solus49, debian13-stack, ubuntu26-zfs.  Q38, Q41, Q42 and Q40
  for the other 11 guests FAIL.
- QEMU host 2 (cinqcent): the same picture (arch-gptauto not on this
  host).
- Confirmed: N1 refuses (log_root on disk); E1 writes 0 bytes to every
  rocky10-raid5 member overlay; E2's copies are in the snapshot
  (ubuntu26-raid 3, proxmox9 1); E6 solus49 round trip boots; E3 D8 0
  unexpected everywhere; N2, N3, N4 hold; N5 Q41 peaked 19.2 GiB with
  5.8 kept, no STOP.
- New: H1 (holt) load's status counted the tree-ESP mounts the boot stage
  had unmounted, so every ubuntu26-raid restore ended "can't tell", exit
  2.  H2 (stick heal) Q41 drop0's grub-install found no ESP at
  /boot/efi.  H3 (holt) gpt-auto masks misread on systemd 262.  Harness:
  SeaBIOS cannot boot NVMe at -m 6144 (HN1); Alpine's initramfs has no
  nvme (HN2); boot A used fresh OVMF vars (HN3); first-boot churn in
  bs1-manifest (HN4); boot C's NIC slot (HN5); Q42 regex (HN6); Q38 onrun
  stale after E2 (HN7); sizing (NOTE2).
- D11: ubuntu26-raid PASS (czerny), leap16 PASS with 13 selinux paths
  ignored (cage).  arch-gptauto FAIL: H3's modes, plus loader/random-seed
  rewritten at every boot (harness).
- Judge (new tool stacks-judge.py, ea664f89; same backup restored by old
  79c803a4 and new bko-holt): see the table below.

### Fixes after round one (on main, not pushed)

- 6fe2d3c7 (H1, holt status only): tree-ESP mount points are excused
  once the boot marker exists.
- 29f23383 (H2): the healer sets the healed fstab line's resolves_to, so
  /boot/efi is mounted on the added disk's ESP for the restore.  Read as
  a bug fix inside S5's heal design; see "For the user".
- Harness: 7e3bca76 (HN1, boot C at 2 GiB for BIOS guests), 05289354
  (HN2, Alpine boots on virtio-blk), 0425fb94 (HN3, boot A on a copy of
  the guest's vars), 2c8dc7cf and 027b85c3 (HN5 NIC slot, snapper
  filelist), 4cbd6b5e (HN4 first-boot rules), 7822fdd2 (HN6), 1e36f705
  (HN7, plus a new REFUSED case ubuntu26-raid-ownesp), fb70ab81 (sizing:
  `--reserve 17 8 --work-max 17`, --keep-max 2-3 counts inside it),
  f9402018 (D11 random-seed), 6dccbea1 (judge: old open retried with
  --allow-uncovered).
- F3-F7, NOTE1: checked, no change (below).

### Retests (HEAD 4cbd6b5e, bko-holt 592cd6dd)

Only the failed cells.  Now PASS on both hosts: Q42; Q40 ubuntu26-raid
(restored /run equals the source's: 0o40755, 0:0, mtime 1787720502);
rocky10-lvm, fedora44, ubuntu26-zfsmirror, alpine324-luks, alpine324-lvm,
ubuntu26-luks, arch-gptauto, leap16; every Q41 ubuntu26-raid part
("Built DEGRADED" prints; drop0 boots with /boot/efi); Q38 except one
case.  Q41 peak 15.6 GiB with 2.0 kept.

Still failing:
- Q41 ubuntu26-zfsmirror drop1 onto 0,1 (restore output, holt or the
  heal).  The restore passes D8, but GRUB goes only on the disk the heal
  added; the disk that was in the backup gets zeros in its boot code.
  drop0 boots only because the added disk is first.  Seen on both hosts;
  needs a fixer.
- Q40 void-zbm-enc (harness): HN3 not enough.  OVMF deletes the guest's
  ZFSBootMenu entries in boot A, because only the stick has a bootindex.
  Fix: give the source disks a bootindex too, or boot the stick by
  BootNext.  2026-12-14: the disks have one now (after the stick's) when
  boot A runs on the guest's own NVRAM, and a check wants the guest's entry
  in the backup's layout.  deepin-stick-qemu.py's first run failed the same
  way; not yet rerun for either guest.
- Q38 ubuntu26-raid-ownesp (harness): bko-holt refuses as intended; the
  regex allows one device, the guest has three.
- Q41 zfsmirror drop0 (harness): the /boot/efi check is applied to a BIOS
  guest with no ESP.
- Q40 rocky10-raid5 (harness): boots now; bs1-manifest needs first-boot
  rules for hwdb.bin and /tmp's tmpfiles label.
- Judge ubuntu26-raid (harness): the oldopen/newopen dump check does not
  excuse what --allow-uncovered leaves out, or the discard nit.
- H3: fixed later, 8149eebe, approved 2026-12-11; see "H3 (20261211)".

### Judge comparisons (they gate shipping)

| item | guest | result |
|---|---|---|
| E1 | rocky10-raid5 | PASS: old open wrote 128 KiB per member, new 0; md members and slots identical; old vs new only E3's 2 paths |
| E1 | ubuntu26-raid | PASS: members and slots identical in all five dumps |
| E2 | ubuntu26-raid | PASS after H1: 39 /run paths and 3 ESP copies equal the source (atimes aside); old vs new 0 unexpected.  No pre-E2 backup exists (old refuses), so judged against the source |
| E3 | all judged guests | PASS: .bko-holt gone |
| E4 | leap16 | mtimes PASS; atimes of the 10 alias dirs are the boot stage's (F2, the user's call) |
| N3 | void-zbm-enc | PASS: /run mtime kept, no /run/bko-be |
| E6 | solus49 | PASS: fsjudge 0 differences, old vs new only E3 |
| H3 | arch-gptauto | PASS (H3 section) |
| F4 | every judged guest | stacks-judge's INTENDED rule F4 (20261216): an atime under the root's own /dev or /run that OLD and NEW differ on is intended only where NEW has the source's; anywhere else it stays unexpected (and fsjudge src new fails NEW) |
| E5, N1, N2, N4, E7, fork | | no restore-output change; no judge needed |

Pre-existing, seen in old and new alike, left as they are: symlink
atimes under dev/ and run/ (F4, atimes_cmd_in prunes T/dev, T/run);
restored FAT fills its partition on NVMe targets (F5, fat_geometry gives
no -g for 63-sector tracks); an inactive ZFS boot environment comes back
without contents (F6, by D9) and the pool label carries the stick's
hostid until first import; leap16's hidden var gets var_t (F7, d18b1e85,
on purpose); md discard false (F3, informational).

### For the user

- E2 changes restore output: /run now carries the source's /run plus
  /run/bko-esp/<PARTUUID>.  The judge passed.  APPROVED by the user,
  2026-12-11.
- F2: E4 restores mtime, not atime, on the alias directories.  Fixing it
  changes restore output.
- H2's reading: a healed disk-0 restore mounts /boot/efi on the added
  disk's ESP.  Also untested: a DEGRADED build with disk 0 missing will
  likely fail at grub-install the same way; a fix (use a surviving ESP
  copy) changes restore output.
- Alpine: should load add the target's disk driver (nvme) to mkinitfs
  features?  Restore output; if yes, drop 'alpine' from
  OWN_BUS_BOOT_PREFIXES so Q40 tests NVMe again.
- arch-gptauto publish: refused on Chopin (122 GiB free, floor 200).
  Options: VM_STORE_FLOOR_REFLINK=1 once, lower the floor, or free space.
  Until then it runs on Chopin only.  It is not registered in Test2.
- Q40 at 17 GiB is tight (solus49 alone 16.3): reorder ROUNDTRIP or use
  `--reserve 19 8 --work-max 19 --keep-max 2`.  Done 2026-12-16 (both, in
  the script): each guest's measured peak is in Q40_PEAK_GIB, Q40 runs its
  guests the largest first, `--room` prints the `--reserve D M` the chosen
  cases and guests need (peak plus ~10%, --keep-max under every guest but
  the first; Q40 alone with --keep-max 2: 18 8, the stacks cases together
  21 8), and a --work-max under it is refused at once.
- Optional, restore output: F4, F5, F6 (back up inactive boot
  environments, or export under the source's hostid).  F7: leave.
- Push: the main commits and the fork commits 47d8ccc5 and cae6e55.
  Until rustic_core is pushed, rustic builds only through the local-clone
  url.insteadOf.

### Still owed

- Fixers: Q41 zfsmirror drop1 GRUB on both disks; the four harness items
  above (void-zbm-enc boot A, Q38 regex, Q41 /boot/efi check, rocky10
  first-boot rules) and the judge dump-check excuse.  Then reruns of
  those cells on two hosts, and the judge on void-zbm-enc and Q41
  zfsmirror.
- arch-gptauto on a second host after publish.
- A bin round with rustic-bko +backotter.8.
- S7: docs, an image round, then the Thinkpad runs (D7), each wipe only
  after the user's yes.

## Finish (20261214og1)

Branch og1/20261214 (Bigfoot, cut from origin/main 35faa58d), pushed
(head f416d79a on 2026-12-16, origin/main merged in); the Mac merges.
Bins: round rel18 (rustic cae6e55 with rustic_core 47d8ccc5,
+backotter.8), already sealed on every host; no new bin build was needed.
Image: backotter-live-linux-dev.20261212.cf9c247-amd64.img.  bko-holt
1153a8c6 (holt/ unchanged since).

### Harness fixes

- Q38 ubuntu26-raid-ownesp: the refusal names several vfat ESPs (d54a9e71).
- Q41: /boot/efi checked only on UEFI guests (8a505965); zfsmirror PASS.
- Rocky 10 first boot: hwdb.bin mtime and /tmp's relabel excused only when
  the .updated stamps appear (403df503).
- Void: etc/adjtime excused when runit's hwclock shutdown script is in the
  baseline (eb41882e).  void-zbm-enc boots through ZFSBootMenu.
- stacks-judge: uncovered ESPs and md discard excused only where the old
  opener can't see them (d6352ae1).
- stacks-judge (20261216og1a): F4's rule, as E2's, for the atimes under
  the root's own /dev and /run (ubuntu26-raid: dev/fd, dev/stdin,
  dev/stdout, dev/stderr).  Boot O now boots on the NVRAM boot A uses (a
  copy of the guest's own store, boot_a_vars, its disks with a bootindex):
  on a fresh store void-zbm-enc's src-oldopen dump had no ZFSBootMenu
  entries and the src/oldopen check failed on boot.efi alone.  run.json
  says oldopen_nvram (own or fresh).
- Q41 drop0 cases restore DEGRADED onto the remaining disks (b3fd3850 ...);
  the ESP read uses `lsblk -nro` (ba054d6c; `-l` with `-r` read nothing).

### Restore-output changes (approved by the user, 2026-12-14)

- A1: a degraded restore with disk 0 missing uses a surviving ESP copy,
  mounts it at /boot/efi, and refuses before ERASE when no ESP or no
  loader survives.  Warns not to reconnect the missing disk.
- B1: load restores atimes on the btrfs alias directories (leap16).
- C1: load adds nvme/mmc to Alpine's mkinitfs features when the target is
  nvme*/mmcblk*; 'alpine' left OWN_BUS_BOOT_PREFIXES.

### Results

| check | code | host | result |
|---|---|---|---|
| Q38 | 35faa58d / d6352ae1 | cinqcent / chopin | PASS, 117 each |
| Q40 rocky10-raid5 | d6352ae1 / 2e3a3665 | chopin / cinqcent | PASS |
| Q40 void-zbm-enc | eb41882e manifest | cinqcent | PASS (chopin: FAIL only on adjtime, before eb41882e) |
| Q40 alpine324-luks, -lvm (NVMe) | 1153a8c6 / 2e3a3665 | chopin / cinqcent | PASS |
| Q40 leap16 | 1153a8c6 / 2e3a3665 | chopin / cinqcent | PASS |
| Q41 (drop0 incl.) | ba054d6c | cinqcent | PASS, 272 checks |
| Q41 | 2e3a3665 | chopin | 267 ok; FAILs only the broken ESP read fixed in ba054d6c |
| Q41, origin/main merged | 3a34cd03 (bko-holt 7c89ecda) | chopin and cinqcent | PASS; drop0 /boot/efi from the first disk's ESP on both |
| judge leap16 | 35faa58d vs 1153a8c6 | chopin | PASS; 10 alias-dir atimes now equal the source |
| judge ubuntu26-raid | 35faa58d vs 1153a8c6 | chopin | only F4 (5 symlink atimes, same in old) |

Unit, after the merge: holt 1858 pass (Rust 1.94.1 and 1.85.1), stick
234, realworld 92.  t2 self-test all ok after two test fixes: the Gentoo
cryptsetup stand-in didn't read its key (SIGPIPE under load, 54d75b4b),
and test_bs2_slim lacked deepin25 (main fails it too, 536d3aa3).

### For the user

- A1 makes no UEFI boot entry for the stand-in ESP (a note says so).
  Fixed 2026-12-16 (the user's yes): the restore makes it after load's
  boot stage (stick-restore-boot.md, A1).
- Optional: run the plan ESP check on whole (non-degraded) restores too.
  Done 2026-12-16 (the user's yes).
- F4 symlink atimes: excuse in the judge, or fix (restore output).
  Fixed in load (705f7ae9, 1397d521); the judge's F4 rule (20261216)
  takes OLD's old atimes under dev/ and run/ as intended where NEW's are
  the source's.
- BackShot2 now slims deepin25 (the ceiling rule); untried on deepin.
- arch-gptauto publish and Q40 sizing, as above.

### 2026-12-16

- void-zbm-enc judge rerun (20261216og1b, chopin, after 63ff9a37): PASS.
- Q40 sizes its own room from the guests chosen (59db4cd2).
- A1's boot entry (3212915f, 90f7c652, 717efd9f) and load's entry for a
  healed restore's lost ESP (6492b952, 27578d65, be126837).  The healed
  whole-disk boot entry is untested: it needs `--guest-vars` on a raid
  guest.
- deepin25 (BackShot2): slimming left it whole (bea482e8); the run was
  refused for space twice (chopin: 54 GiB needed, 49 free, even with
  SSD_FLOOR_GIB=15, b40936c2).  On hold (the user, 2026-12-16).
- Image round, HoltTest2 t2h-20261216T0952-2df7 from loop-wt at 84d4c019
  (cage, czerny, copland, clementi): gate:holt PASS, 114 cells PASS, 14
  skipped; holt, bko and rescue bins refreshed and promoted.  Images built
  and copied to every host: freebsd, netbsd, openbsd, dragonfly, illumos,
  haiku (dev.20261216.84d4c01).  linux failed in the layer step
  (bcachefs-archive-keyring 1.40.2 against tools 1.40.1), fixed in
  3f9d9346, not rebuilt.  ImgTest2All not run.  The round now belongs to
  the "Update BKO recovery images" session.
- Farm room: chopin's OS moved to a 512 GB SK900 (100 GB XFS root, the
  rest btrfs zstd:1 at /mnt/chopin-cold, holt-warm on it: 209 GB in 78
  GiB); /bkoscratch 49 -> 300 GB free.  Janitor rules tightened
  (48129d21: holt-warm days=3, faildays=N for BackShot2 and holttest1d),
  not yet installed on the hosts (`janitor farm install` after the Mac's
  merge).

### 2026-12-16, the Still-owed pass (Bigfoot)

- F5: built (the user's decision of 2026-12-16): `fat_geometry` tells an
  NVMe target (`/dev/nvmeN…`) `-g H/63` for a FAT of whole 63-sector
  tracks, so the restored FAT has the source's sector count instead of
  filling its partition (64/32 from the nvme driver); other targets as
  before.  The BPB's heads are mkfs.fat's for that size (63-sector rows),
  else 255: the dump doesn't record the source's.  Judge comparison owed
  (Q40's UEFI guests: their ESPs' `total_sectors` now the source's).
  Since the review of F5 (2026-12-16) the dump does record it (the vfat
  content's `heads` and `sectors_per_track`, BPB 0x1A and 0x18), and load
  gives mkfs.fat the source's `-g` on every Linux target (NVMe, eMMC,
  virtio, SCSI) where the source's count is whole tracks of it: the FAT's
  sector count and boot sector are the source's.  Older dumps (the
  corpus's): as above, so no golden plan changed.
- F6: built (the user's decision of 2026-12-16).  (a) `source open`
  mounts each inactive ZFS boot environment the dump lists
  (`zfs_be::list`, from the same `zfs list`) read-only on the stick,
  outside the tree, on a tmpfs of ours under its work directory (`be`,
  each dataset at its path below /run/bko-be), lists them in `extra`
  (kind `zfs_be`, with `at`) and in the state's `tree_bes`, and no longer
  in `unmounted`.  The dump, chrooted, gives those datasets back as not
  mounted (so they stay inactive BEs with their backup sources) and
  leaves their mounts out.  bko-stick-backup backs the directory up as
  /run/bko-be and merges it with the tree's snapshot, as the ESP copies;
  load already mounted the restored BEs at /run/bko-be and restored into
  them, so they now come back with their files.  None without a real
  /run in the root, beside a /run/bko-be of its own, for a BE whose key
  isn't loaded, or a dataset that won't mount (listed as before).
  (b) On Linux, load creates and imports each pool with spl_hostid set
  to the source's (its label's, `pools_from_labels[].hostid` in the
  dump, holt-json.md) and puts it back after, so the restored labels
  carry the source's hostid, not the stick's; when the parameter can't
  be set it warns and goes on.  The review of F6 (2026-12-16): the value
  is put back on a SIGHUP, SIGINT or SIGTERM to the `sh -c` too (a trap,
  once, a failed put-back a warning), under a lock (`flock
  /run/bko-holt-spl-hostid.lock`, one load at a time), spl loaded first
  (`modprobe zfs`); source open mounts a BE's children by path, parents
  first (as load), and only those whose name, path and place the state
  can read back (`state::tree_be_kept`), the rest as before with a note;
  bko-stick-lib's `be_copies_dir` refuses `.`/`..` components, not names
  with `..` in them.  Left as reported: BE paths nesting, illumos'
  min-ashift, the pool label's hostname (the stick's).  Golden plans
  re-blessed: the 12 Linux ZFS corpus guests' create and import lines.
- F5/F6 judge, 20261216og1c (chopin, `stacks-judge.py run
  --backup-by-each`; OLD bko-holt 4a669920 sha256 686625cf, NEW 92e60dbd
  e0b0f166; judge from 0c2da53c): PASS for void-zbm-enc, ubuntu26-zfs and
  ubuntu26-luks.  fsjudge src new 0 differences; old vs new 0
  unexpected; dump src new 0 DIFF lines; dump old new only the intended
  lines (F5: the ESP's clusters, heads, sectors_per_track, size_bytes,
  total_sectors, where OLD filled the partition; F6: the pools' label
  hostid; void-zbm-enc's inactive BE void-6.18 kernels and initramfs,
  its restored copy the source's, atimes aside).  stacks-judge's
  DUMP_INTENDED and OLD's backup not held to `zfs_be` (0c2da53c).
- Q40 with NEW (bko-holt 92e60dbd, chopin, 20261216og1c/qemu):
  void-zbm-enc, ubuntu26-zfs, ubuntu26-luks PASS, first boots included
  (void-zbm-enc's passphrase typed, `zfs_be` expected).
- Flakes: atimesback.rs's `sets_atimes_exactly_on_a_tree` and rootmeta's
  root-meta restore test failed under a du of their TMPDIR (95 and 14 of
  2000 with a tight du loop), as 077b1394's; Tree::hidden (c088e462),
  then 0 of 2000 each.
- holt suite (holt-warm linux-og-e13e, cinqcent, e13e44a1): 1892 lib
  tests and every integration binary PASS; after F5/F6 and their review
  (linux-og-f56): 1905 lib PASS.
- t2 self-test: all ok on f7a617a0 after origin/main was merged in
  (4a669920) and 7448bea4 (test_bs1_unlisted held the word 'unlisted'
  against the self-test's temp dir name; test_host_caps lacked
  debian14).
- zorin18's stored dump: there, on Chopin
  (/bkoscratch/test2/guest-dumps/zorin18/d3c88002….json and .pkgset,
  2026-12-16 10:11), for the generation `vm-update --reproject` asked
  for.  The reproject itself is the Mac's (Chopin's vm-update).
- arch-gptauto: Chopin's /bkoscratch has 381 GiB free now (the floor
  200), so `vm-store publish arch-gptauto` (from /bkoscratch/vms/
  arch-gptauto, built 2026-12-10) should go through; for the Mac.
- `janitor farm install` (48129d21's rules, with origin/main's): done on
  all six hosts after the Mac's merge (4894ba60).

### 2026-12-17, F6's leftovers (Bigfoot)

- BE paths nesting: `zfs_be::build` places an inactive BE at
  /run/bko-be/NAME, /run/bko-be/POOL/NAME where two pools share NAME, or
  /run/bko-be/DATASET where one pool has NAME twice.  Those can nest: a BE
  named after a pool (zroot's `tank` at /run/bko-be/tank) around pool
  tank's `void` (/run/bko-be/tank/void, zroot has a `void` too), or one
  pool's `rpool/ROOT/rpool` (/run/bko-be/rpool) around its
  `rpool/ROOT/old` and `rpool/BE2/old` (/run/bko-be/rpool/ROOT/old, …); a
  child's place (zroot's tank's /void) can be the other's very root.  What
  broke: source open mounted BEs in dataset order, so the inner one went
  first and the outer hid it (its files left out of the backup, and the
  outer's own directory of that name backed up under the inner's path,
  restored into the inner's dataset); with the outer first, its read-only
  mount has no mount point for the inner, and a missing one refused the
  whole open.  bko-stick-backup's merge only backs up what the stick's
  directory shows, so it inherits that; load mounts by path, parents
  first, and creates the inner's mount point inside the outer's restored
  dataset (`mkdir -p`; the boot stage's rmdir takes it out again), then
  restores the backup's files there.  Within one BE, two descendants at
  one place (a legacy one at its name, `var`, beside one at /var) hide
  each other on the source as at load.  Built (no restore output changes
  where nothing nests): `zfs_be::nested` and `zfs_be::shadowed`; source
  open leaves nesting BEs out, each with a note (they stay in
  `unmounted`, load makes them empty, as before F6), and doesn't mount a
  hidden descendant (the backup holds what it held: the top one's
  files); the dump warns of nesting BEs (sources kept: a running
  system's backup mounts them parents first).  Built (the user's OK of
  f6-leftover-1.patch): `zfs_be::build` places every BE at its whole
  dataset name when any two BEs' short places would nest, the booted,
  locked and busy ones' counted too (whole names never nest: a BE inside
  another isn't one), so such BEs are backed up and restored with their
  files.  Its review (2026-12-17): `nested`, source open's refusal and
  the dump's warning are gone (nothing `build` gives can nest, and load
  never asked); and since source open places the BEs by the pools it
  imported while the dump lists every imported pool, a pool imported
  beside those could flip the whole names on one side only (the backup's
  files at the short places, the dump's sources at the whole ones: a
  restore leaves them in the target's /run/bko-be and the BEs empty).
  `report::tree_bes_refusal` makes the chrooted dump refuse when a
  dataset of the state's `tree_bes` isn't a backup source at its very
  path (chroot_dump says why); no restore output changes.  Its message
  names each BE once by its root, a few and "and N more", and blames
  what the dump shows: its ZFS tools' error, else the pools imported
  beside the opener's (export those), else nothing (a bug to report).

- illumos' min-ashift (pre-existing): a pool whose ashift property is 0
  (automatic) is made under the least ashift its vdevs' labels have
  (`Builder::pool`; FreeBSD's installer raises the least to 12):
  Linux's /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift, FreeBSD's
  `sysctl vfs.zfs.min_auto_ashift` (OpenZFS keeps that legacy name beside
  vfs.zfs.vdev.min_auto_ashift; rec-freebsd15-geli ran it, so FreeBSD
  stays).  Every other family took Linux's /sys path: on illumos
  (oi2610, label ashift 9) the `cat` and the `echo >` fail, the create
  runs anyway, and nothing is set.  illumos' ZFS has no such setting
  (illumos-gate vdev.c: a new vdev takes its disk's ashift unless the
  pool is made with `-o ashift=`, which makes the property local, no
  longer the source's 0); NetBSD's is untried (no NetBSD ZFS guest in
  the corpus), and gets the same.  What's restored doesn't
  change (the setting never took); the plan's create line does.
  Built (the user's OK): Linux's path on Linux targets,
  FreeBSD's sysctl on FreeBSD's, nothing elsewhere, a note where the
  source's ashift was more than 9 (f6-leftover-2.patch; oi2610's
  plan.txt, plan+espfmt.txt and plan.json re-blessed).

- The pool label's hostname (the stick's): OpenZFS writes
  `utsname()->nodename` into every label it writes (spa_config.c
  `spa_config_generate`), from the txg sync thread, a kernel thread in
  the first UTS namespace; the pool history's host is the sync thread's
  too.  Tried on Bigfoot (OpenZFS 2.4.5, a 64 MiB file pool in the
  scratch directory, destroyed after): `zpool create`, `export` and
  `import` under `unshare --uts` with another hostname all left
  `bigfoot` in the labels (`zdb -l`) and in `zpool history -l`.  So
  only this system's own hostname reaches them, and only the last label
  write counts: the export's.  The restored system's first read-write
  import rewrites the labels (spa.c, `spa_ld_check_for_config_update`
  on an import) with its own hostname and hostid, so the stick's name
  lasts until the first boot; judge.py excuses label hostnames for that
  reason (its `storage...hostname` rule), so stacks-judge never shows
  them.  FreeBSD's is prison0's hostname, illumos' the global zone's:
  the same, global only.  Proposed, waiting for the user: on Linux,
  each restored pool's export under the source label's hostname
  (/proc/sys/kernel/hostname set and put back as F6's spl_hostid is,
  under a lock, traps, warnings), f6-leftover-3.patch; the 14 Linux ZFS
  corpus guests' close lines re-blessed.

### D7 driver (2026-12-17)

**As built** (2026-12-17): `testvm/realworld/backshot1/bs1-d7`, with the
user's choices: one stick (Q-D7 (b)) and "the harness lends the key".
Written and unit-tested offline; on g3 from 2026-12-17 (the first
install's first boot found the key bug, "The key lent is the drive's
own" below).  The design's
findings first, as they were, then what was built.

**The round trip on g3**, Q40's (stick-backup-qemu.py `stack_run`,
`rt_restore`) on the hardware, per install: (A) the install, a BackShot1
library restore; (B) boot the stick, the "before" manifest (`bko-holt
source open` read-only, `bs1-manifest`, close), `bko-stick-backup`, the
"writes nothing" checks; (C) wipe the internal disk, `bko-stick-restore`
(dry run, then `ERASE`); (D) the restored system's first boot; (E) the
stick again, the "after" manifest, `bs1-manifest --compare`: 0 unexpected.

What was found:

- **The library rows onto g3.**  All three are other lanes' `import: copy`
  rows: lib-debian13 from the X13's disk (214532A60C34, 256 GB NVMe),
  lib-fedora45 and lib-void-zbm from the A100's (S7XMNF0Y787118,
  512,110,190,592 bytes, the size of g3's TWSC exactly).  bs1-all moves no
  row between lanes (`check_records` parks it, "the record is under
  ..."); README.md's "A backup from another testbed" is the way: the
  record copied under g3's serial (`cp -Rp`), `put-run`, the steps one by
  one.  All three come up as `thinkpad` (taken before 2026-12-13).  The
  design added `thinkpad` to the conf's `FORMER_NAMES`; as built it does
  not ("No A100" below): g3's restored systems are found by g3's MACs.
- **Unlock.**  All three are `unlock: mybig512-label`, `attended: false`:
  each boot opens the volumes with `/backshot1/keys/disk-passphrase` from a
  file system labelled `mybig512` (families D, S and Z).  A drive labelled
  so, holding mybig512's key (`~/.ssh/backshot1/mybig512-disk-passphrase`),
  must be plugged in at every boot of them, the D7 restore's first boot
  too; else a person types that passphrase at g3 (ZBM's prompt on void).
  As built: the harness lends it on a partition of its own (below), as
  the label alone isn't enough: each record's `/etc/backshot1/luks-unlock`
  also says `fstype=xfs`.  The key at that path is not mybig512's,
  though: a restored row opens only with the drive's own (below, "The
  key lent").
- **The image.**  `backotter-live-linux-dev.20261217.2dd7d12-amd64.img`
  (1,284,833,280 bytes; cinqcent, both places).  `test/` holds `make-img.sh
  --test`'s, whose default is the serial-console entry (QEMU's); a testbed
  stick takes the plain one with BackShot1's keys (`stick/add-ssh-key.sh
  --host-key ~/.ssh/backshot1/ssh_host_ed25519_key IMG
  ~/.ssh/backshot1/id_ed25519.pub`), added to a copy on the controller
  before anything is written, so the stick gets checked bytes.
- **Where the backup goes.**  `bko-stick-backup` keeps its repository on
  the booted stick's own partition 4 (btrfs `BKOBACKUP`, made by its first
  run from the first MiB after partition 3 to the stick's end), never the
  REST store (`BACKUP_REPO` is BackShot1's phase 1's).  The password:
  `~/.ssh/backshot1/stick-backup-password`, into the stick's `/run`.
- **The conflict.**  Any other partition 4, or any partition after 4,
  stops `bko-stick-backup` with nothing written (stick-backup.md, "Growing
  the stick").  g3's drive `bs1-g3` is that stick's partition 4 (ext4, from
  16 GiB to the end, 101 GiB; 2026-12-16's flash kept it,
  `~/backotter-work/bs1-sticks/g3-20261216`), and backshot1's `drive-label`
  and `drive-info` (LANE_SH) take a drive only on the testbed's own stick.
  So the reflashed stick holds the D7 backups or BackShot1's drive, not
  both.

**Q-D7** was where BackShot1's drive goes while partition 4 is
bko-stick-backup's: (a) a second stick, (b) partition 4 taking turns, (c)
bko-stick-backup changed.  The user (2026-12-17): **(b), one stick**, and
the first boots unlocked by a key the harness lends, nobody typing.

**What the unlock looks for** (read 2026-12-17 from each row's backup,
read-only: `restic-bko --no-lock --no-cache dump` of
`/mnt/bs1-src/etc/backshot1/luks-unlock` in the mybig512 copies on
Bigfoot).  All three: `label=mybig512`, `path=/backshot1/keys/disk-passphrase`,
`fstype=xfs`, `wait=30`.  lib-debian13 (family D, initramfs-tools
keyscript) and lib-void-zbm (family Z, ZFSBootMenu's hook) mount it with
`mount -t xfs`; lib-fedora45 (family S) names it in crypttab as
`/backshot1/keys/disk-passphrase:LABEL=mybig512`, and systemd's keydev
mount probes the type (dracut adds `xfs` and `ext4`).  So relabelling
BKOBACKUP's btrfs `mybig512` would unlock Fedora only, and so would
BackShot1's own `drive-label mybig512` on an ext4 drive (bs1-all's
mybig512-label rows assume that one; no such row has run on hardware yet:
**the D and Z rows of bs1-all can't unlock from an ext4 drive**, a flaw
of bs1-all's to fix there, not here).

**The lent key, as built: a partition of its own, never BKOBACKUP.**
The stick's last 512 MiB (`KEY_MIB`) are kept out of partition 4 whatever
it holds (the drive or BKOBACKUP both end at `KEY_START`, a MiB boundary
512 MiB or a little more before the GPT's last sector).  Right before a
restored system's first boot (install's and roundtrip's), from the booted
stick: GPT entry 5, named `bs1-d7-key`, over that tail; XFS (`mkfs.xfs -c
options=lts_5.10.conf`, features every kernel since 5.10 mounts, ZBM's
too) labelled `mybig512`; the drive's key (next paragraph) at
`/backshot1/keys/disk-passphrase`, sent on ssh's stdin, its sha256
checked.  Right after the first boot (or its failure, by the EXIT trap on
every path) the whole partition is zeroed, from the restored system or the
stick; at the next step on the stick its GPT entry is deleted.  `bs1-d7
restore-label` does the same by hand.  BKOBACKUP is never written,
relabelled or mounted read-write by this; bko-stick-backup refuses any
partition after 4, and the entry is never there when it runs.  The proof,
each round trip (exit 6 if any fails): `rustic-bko snapshots --json` and
`check` (read-only, `--no-cache`) of partition 4's repository, its
`/backotter-backup.json` stick ID, and its btrfs generation, before the
lend and after the entry is gone, equal; then `bko-stick-backup
--dry-run` accepts partition 4.

**The key lent is the drive's own** (fixed 2026-12-17, after g3's first
`install lib-debian13`: phase2 passed, mybig512's passphrase was lent,
and the restored system sat at its unlock prompt; its LUKS opened only
with `~/.ssh/backshot1/disk-passphrase`, sha256 `f50d5c49...`, byte for
byte the drive `bs1-g3`'s `backshot1/keys/disk-passphrase`).  BackShot1's
phase2 runs `bs1-restore` from the drive, and its `layout_keys` gives
`bko-holt load` the drive's `keys/disk-passphrase` for every LUKS volume
(crypttab and dm-crypt names) and every ZFS encryption root with
`keyformat=passphrase`: the restored volumes take that key, not the
source's.  So for all three rows (lib-debian13's and lib-fedora45's LUKS2,
lib-void-zbm's `zroot`) the first boot needs the drive's key, and
roundtrip's `bko-stick-backup` opens the installed system with it and
`bko-stick-restore` gives it to the restored one.  bs1-d7 names it once
(`drive_key`): `backshot1/keys/disk-passphrase` taken from the drive's
saved copy that `drive-make` put on the drive (the newest core copy, else
the original; at roundtrip the drive is BKOBACKUP, and drive-to-backup's
core copy is the drive as install had it), its bytes checked against that
copy's `sums.txt` (made on g3 from the drive itself), into a private file
on Bigfoot removed on exit.  That one file is lent, put in
`/run/sbk-keys/NAME` for the stick tools and grepped for in their output,
for the LUKS rows.

**But a ZFS key file in the backup is the row's key** (fixed 2026-12-17,
after g3's first `install lib-void-zbm`: phase2 restored every file, then
`bko-holt load`'s boot stage refused: the restored `/etc/zfs/zroot.key` is
not the key `--key-file zroot=` gave).  `zroot` has
`keylocation=file:///etc/zfs/zroot.key`; the restore brings that file back
as the source had it (sha256 `13aae152...`, mybig512's key, the A100's),
and the BE's initramfs loads the pool's key from it, so bko-holt makes the
pool with the given key only if it is that file (`key_file_check`, one
`\n` at the end either way).  Restore output doesn't change: the key does.
`row_key` reads the backup's own record (phase 1's
`baseline/manifest.tsv` has the key file's SHA-256) and takes the drive's
key if it is that one, else the one file in `~/.ssh/backshot1/` matching
`*disk-passphrase` that is, by its bytes; none: exit 3 before g3 is asked
anything.  A row with no file-keyed ZFS root (LUKS) keeps the drive's
key.  When the row's key isn't the drive's, install stages it for `plan`
and `phase2` (`stage_key`, RLIB's `key_stage`): from the stick, the
drive's `keys/disk-passphrase` kept whole as `disk-passphrase.bs1-d7-drive`
(a hard link: inode, mode, times), the row's key renamed into its place,
the marker `state/staged` first; right after phase2, on any way out (the
EXIT trap) or at the next step that finds the marker (install,
save-drive, flash, drive-to-backup), the drive's own goes back
(`key_unstage`), its SHA-256 the saved copy's, so drive-to-backup's core
copy and every later check of the drive see the drive's own key.  That
row key is the one tested, lent (ZFSBootMenu's load-key.d hook loads
`zroot`'s key from the lent partition, the BE's initramfs from the
restored `zroot.key`: the same key) and given to the stick tools at
roundtrip.

**The key tested before it is lent.**  Right before the lend (install:
after phase2; roundtrip: after bko-stick-restore, before BKOBACKUP's
"before" proof), from the stick, read-only, the key on stdin (RLIB's
`key_test`): each LUKS container on the internal disk or its partitions,
`cryptsetup open --test-passphrase --key-file` (no mapping); each ZFS pool
on its partitions imported read-only (`zpool import -N -f -o readonly=on
-o cachefile=none -d PART POOL`: nothing is written, and `-f` only lets a
pool last imported by another boot in), every encryption root with
`keyformat=passphrase` checked with `zfs load-key -n -L file://KEY` (a
dry run), the pool exported again (any pool imported already: reported,
not used).  Every volume must open, and as many as the row's record
names (`baseline/unlock.txt`'s `drive` lines); else exit 3: no key
partition made, g3 not rebooted.  A LUKS container inside LVM or another
container isn't seen (none of the three rows has one).

GPT edits are `sfdisk` scripts of the whole table (no `last-lba` line,
`--no-reread --no-tell-kernel --wipe never`), sector 0 (the image's hybrid
MBR) saved before and written back after, `sfdisk -V`, partitions 1-3
compared before and after, `partx` for the one partition changed.  Every
remote action runs from one library (`RLIB`, sent base64 in the ssh
command, arguments plain words only) whose first act is `g3_here`: the
machine must have disk `TTSMA259LX00914`, else exit 96 and nothing runs.

**No A100** (the user, 2026-12-17: "Don't use A100, please.").  bs1-d7
takes no conf but its own copy of g3.conf (`SOURCE_HOST=g3`, g3's serials)
and refuses one that names the A100's disk (`S7XMNF0Y787118`) or its
names (`a100`, `thinkpad`) in `FORMER_NAMES`; every backshot1 call is
`--on` that conf, re-checked each time, with `BS1_HOST` and `BS1_STATE`
unset; an address `backshot1 where` gives under the A100's names is
refused.  So `thinkpad.local` (the A100's former name, and the library
rows' hostname) is never asked: a restored row on g3 is found by
backshot1's host sweep, by g3's MACs, and every step checks g3's disk
serial before it acts.  backshot1's sweeps (find-rescue, the host sweep)
look for g3's onboard MAC alone (`e0:51:d8:20:b1:d5`, enp1s0, g3.conf's
`ONBOARD_MACS`), never the two shared USB Ethernet adapters (backshot1's
`USB_MACS`), which may be on the A100: `bs1-d7 conf` adds
`USB_MACS_NONE=yes` to its copy of g3.conf, which makes backshot1 leave
the shared adapters out (a conf variable, unset in the environment like
the conf's others; every other conf keeps them).  Each bs1-d7 run refuses
unless the conf has `USB_MACS_NONE=yes` and `ONBOARD_MACS` exactly g3's,
checked again before every backshot1 call, and `backshot1 --on CONF macs`
(the sweeps' list as backshot1 makes it) says that MAC alone.  So the
sweep never asks a machine on the shared adapters, the A100 included.  A
g3-d7.conf written before 2026-12-17 lacks the line: `bs1-d7 conf` again.
The library records of
lib-fedora45 and lib-void-zbm live on Bigfoot under the A100's serial;
`install` only reads them and copies them under g3's (`cp -Rp`): files on
Bigfoot, not the A100.

**The restored row keeps its name** (g3, 2026-12-17: verify's "hostname is
g3, or the former choubox" FAILed on `thinkpad`).  The library records
predate phase 1's `baseline/hostname.txt`, so bs1-verify fell back to the
conf's names.  `install` reads the row's own name from its layout (the
backup's dump, `host.hostname`, up to the first dot) and, from the stick
before plan, writes it into the drive's record of the run as
`baseline/hostname.txt` (RLIB's `run_hostname`; one there already must say
the same).  bs1-verify's hostname check is that file's only reader
("hostname is the backup's, thinkpad"); the name never enters the conf, an
address or a backshot1 argument, so nothing finds a machine by it, and
other testbeds' verify is unchanged.

**No bytecode on g3.**  RLIB exports `PYTHONDONTWRITEBYTECODE=1` itself
(the controller's export stays on Bigfoot), so its own `python3 -B` and
whatever `tool_run` starts (bs1-verify --unlock, bs1-hold, bs1-xcheck and
their children) write no `.pyc` into the restored system, which has none
(a fresh Debian 13): the 2026-12-17 verify counted 40 and more added
`__pycache__` files, written at 12:48:11Z.  They came before unlock (the
lent marker went to scrubbed at 12:48:14Z, after the key scrub's session),
the drive's tools already ran under bs1-common's export, and the modules
(dbus, json, logging, pathlib, subprocess) are no BackShot1 tool's
imports.  Found (g3's journal, 2026-12-17): the restored Debian 13's own
`xfs_scrub_all.service`, a Python script started by its Persistent timer
(a month overdue since the backup of 2026-11-16), started at 07:48:11.448
local and the first `.pyc` followed at 07:48:11.51.  No BackShot1 process
wrote them, and nothing here can stop a timer of the restored system
before its first boot.

**Decided: the D7-only allowance** (the user's choice, 2026-12-17, of
"D7-only allowance").  BackShot1's verify (bs1-verify, bs1-manifest) stays
exactly as it is, and still FAILs such a restore; only `bs1-d7 install`
accepts it.  When `backshot1 verify` exits non-zero, install reads the
drive's record of the run from the restored system (RLIB's `verify_out`:
the newest `restores/STAMP/`, found as bs1-verify finds it, its
`verify.log` and `compare.txt`, and the rows of `baseline/manifest.tsv`
and that restore's `manifest-after.tsv` for the `.py` files under
`usr/lib/python3*`), copies them to the run dir's `verify/`, and accepts
(PYCHECK) only if: `verify.log` is that restore's, ended, with
`RESULT: FAIL: 1 checks` and the files check ("files differ outside what a
boot changes") its only FAIL line (n/a and skip are fine); in
`compare.txt`, the unexpected counts are 0 missing, 0 changed, 0 xattrs,
and every difference line after "files compared" is
`added: usr/lib/python3*/.../__pycache__/NAME.cpython-3XX.pyc` (or the
`__pycache__` folder itself, when it holds one of those .pyc: a folder the
same boot made); and each .pyc's `../NAME.py` is a file in the baseline's
manifest with the same row after (mode, owner, size, mtime, checksum,
xattrs).  Then the install marker gets `note=verify: only first-boot .pyc
caches added (N files, D7 allowance, user 2026-12-17)`, the files are
listed in the run dir's `verify-pyc-added.txt`, and install goes on to
xcheck.  Anything else: exit 6, as before.  `roundtrip`'s own
`bs1-manifest --compare` (before and after the stick round trip) stays
strict, with no allowance, and won't see this: its before manifest is
taken from the installed system after that first boot, so the `.pyc`
caches and xfs_scrub_all's timer stamp (`var/lib/systemd/timers/`) are in
the before state already; the round-tripped system's first boot finds the
timer not due and the caches current.

**The words** (on Bigfoot, as m; `bs1-d7` with no word prints them).
Every word that erases wants the exact serial (`--erase-serial`), checks
the previous step's marker (`~/backotter-work/bs1-d7/state`), takes g3's
BackShot1 lock and logs to `~/backotter-work/bs1-d7/runs/STAMP-WORD/d7.log`.
Exit codes: 0 done; 1 a step failed; 2 usage; 3 refused, nothing changed;
4 the lent key couldn't be taken back (`bs1-d7 restore-label`); 5 the drive
holds a run not saved on Bigfoot; 6 a D7 check failed.

- `conf`: `~/backotter-work/bs1-d7/g3-d7.conf`, g3.conf as it is, plus
  `USB_MACS_NONE=yes` ("No A100", above).
- `save-drive` (g3 up, either system): each run on the drive that Bigfoot
  lacks, `save-run`; then the whole drive (38 GB on 2026-12-16) as a tar
  in `~/backotter-work/bs1-d7/drive/original`, with every file's sha256 and
  metadata made on g3 and checked against the tar on Bigfoot (`OK` when
  they match).  Writes nothing on g3.
- `flash --erase-serial FC012A3B5455B` (g3 on its installed system): the
  image from cinqcent, its sha256 checked; BackShot1's keys added to a
  copy (`add-ssh-key.sh --host-key`: needs mtools on Bigfoot); on g3 the
  stick unmounted, wiped, the image written and read back, zeros to 4 GiB
  + 64 MiB, the backup GPT moved to the stick's end; the tables before
  and after in `~/backotter-work/bs1-d7/sticks-STAMP`.
- `drive-make --erase-serial FC012A3B5455B [--full]`: partition 4 (none,
  or a round trip's BKOBACKUP once that round trip passed) made the drive
  `bs1-g3` again, ext4, from the first MiB after partition 3 to
  `KEY_START`; the drive's contents put back and checked against the copy:
  by default its core (backshot1/'s files, `bin`, `keys`, `runs`: from
  the newest core copy, else the original without the installer caches),
  `--full` everything (the original, then the newest core over it).
- `install ROW --erase-serial TTSMA259LX00914`, rows in the order
  lib-debian13, lib-fedora45, lib-void-zbm: the record copied under g3's
  serial, `put-run --if-missing`, `to-stick`, the row's key staged on the
  drive when it isn't the drive's own, `plan`, `phase2`, the drive's key
  put back, the row's key tested against the restored disk (exit 3 if it doesn't
  open it), the key lent, `reboot`, `wait-host`, the key zeroed, `unlock` (must say
  `UNLOCK=drive`), `hold on`, `verify` (a failure passes only by the D7
  allowance, above), `xcheck RUN --half A` with the row's `extra_checks`.  Run again after a failed first boot (and
  `restore-label`), it starts over: `plan` and `phase2` anew (~10 min;
  phase2's one-shot BootNext was spent by the failed boot), then the key
  test, the lend and the boot.
- `drive-to-backup --erase-serial FC012A3B5455B` (on the stick): refuses
  (5) while the drive holds a run Bigfoot hasn't; a core copy of the
  drive (the two newest kept); then partition 4 renamed `BKOBACKUP`, its
  file system wiped and its first 65 MiB zeroed: bko-stick-backup's
  "stopped first run" case, which it finishes (`mkfs.btrfs`) in place.
- `roundtrip ROW --erase-serial TTSMA259LX00914 [--hash headers|full]`:
  as step 2 of the design below, with the drive's key tested (exit 3) and
  lent for the first boot and BKOBACKUP's proof around it; the D7 backup stays on partition 4 until
  the next `drive-make`.  Ends on the stick.
- `status` (exit 4 while a key is lent), `restore-label`.

**The command sequence** (from `~/git/backotter-stick` on Bigfoot; g3 up
on its Debian 14; `B=testvm/realworld/backshot1/bs1-d7`):

    sudo apt-get install -y mtools        # once, for add-ssh-key.sh
    $B conf
    $B save-drive
    $B flash --erase-serial FC012A3B5455B
    $B drive-make --erase-serial FC012A3B5455B
    # if the drive's bin lacks the new tools:
    #   testvm/realworld/backshot1/backshot1 --on ~/backotter-work/bs1-d7/g3-d7.conf stage TOOLS_DIR
    for ROW in lib-debian13 lib-fedora45 lib-void-zbm; do
        $B install $ROW --erase-serial TTSMA259LX00914 &&
        $B drive-to-backup --erase-serial FC012A3B5455B &&
        $B roundtrip $ROW --erase-serial TTSMA259LX00914 || break
        [ $ROW = lib-void-zbm ] && FULL=--full || FULL=
        $B drive-make --erase-serial FC012A3B5455B $FULL || break
    done
    $B status

**After D7.**  Partition 4 is the drive `bs1-g3` again with everything it
held (`--full`), the key's partition gone (the stick's last 512 MiB stay
unpartitioned; the next reflash takes them), g3 on its stick.  g3 is then
a normal BackShot1 testbed (g3.conf, unchanged): its internal disk holds
the restored lib-void-zbm, which boots only with the drive `bs1-g3`'s
key (typed at ZBM), so the next BackShot1 run there wipes it as usual.
`~/backotter-work/bs1-d7` (the markers, the drive copies with BackShot1's
keys, the step logs) is kept until the user removes it (janitor-rules.tsv:
infra; the image cache goes after 14 days).

**Time.**  Once: save-drive ~20 min (38 GB), flash ~5 min, drive-make
~2 min (core; `--full` ~30 min).  Per row: install ~30 min, drive-to-backup
~2 min, roundtrip ~70-90 min (`--hash headers`), drive-make ~2 min.
About 6 h for the three, unattended unless a first boot hangs.

**The design, for reference** (its step 0 and the second stick are
superseded by the words above):

**Q-D7, for the user: where is BackShot1's drive during the D7 runs?**

- **(a)** *(recommended)* A second USB stick, 8 GB or more, in another of
  g3's own ports (not a hub), which the driver formats by its serial
  (`--format-serial`): one partition, ext4, labelled `mybig512` from the
  start, the bs1-g3 tree copied onto it, mybig512's key as
  `keys/disk-passphrase` (g3's kept as `.own`).  backshot1's `DRIVE` mounts
  by label on any disk (mybig512 was a drive of its own until 2026-12-13),
  `bs1-restore` takes it as the drive, and `bko-stick-backup` and
  `-restore` leave a USB disk alone ("external").  Nobody types.  The user
  plugs it in and says that serial may be wiped; afterwards it stays g3's
  drive, or the bs1-g3 partition is made again.
- **(b)** No second device: per install, partition 4 is the ext4 drive for
  the install, then is deleted so that `bko-stick-backup` makes BKOBACKUP
  over it; the D7 first boot finds no drive, so a person types mybig512's
  passphrase at g3, three times; the next install's drive is made again,
  staged, `put-run`.  Each D7 backup goes when the next install takes the
  partition back.  About 30 min more, and the person at three moments.
- **(c)** `bko-stick-backup` taught to leave a foreign partition 4 alone
  and put BKOBACKUP elsewhere: a change to where the stick keeps backups
  (and `bko-stick-restore` looks), for the user to approve; not for this.

**Steps, with (a).**  The driver: `testvm/realworld/backshot1/bs1-d7`
(bash, backshot1's conventions), on Bigfoot.  BackShot1's own steps go
through `backshot1 --on CONF WORD`; the rest by ssh with backshot1's
options (the pinned `bs1-thinkpad` key).  Every word that erases wants the
serial it erases (`--erase-serial TTSMA259LX00914` for the internal disk,
`FC012A3B5455B` for the stick, `--format-serial` for the new drive), as
`cycle` does, and checks it on the machine before writing.  Unit tests:
`testvm/test2/tests/test_bs1_d7.py`, on fakes (usage, a wrong or missing
serial, the stick or the drive not found, a run on the drive not saved).

0. Once, g3 up on its Debian 14, both sticks in (~30 min):
   - `bs1-d7 conf`: `~/backotter-work/bs1-d7/g3-d7.conf`, g3.conf with
     `BACKUP_LABEL=mybig512` and `FORMER_NAMES="choubox thinkpad"`.
   - `bs1-d7 save-drive`: `backshot1 --on g3 list`, `save-run` for each
     run the controller lacks; stops at the first failure.
   - `bs1-d7 prep-drive --format-serial SERIAL`: on g3, as root.  Wipes the
     second stick.
   - `bs1-d7 flash --erase-serial FC012A3B5455B`: the keyed copy and its
     sha256 on Bigfoot; on g3 bs1-g3 unmounted, `wipefs -a` of it, the
     image written (`dd`, `oflag=direct`, `conv=fsync`) and read back by
     sha256, then zeros from the image's end to 4 GiB + 64 MiB (the range
     `bko-stick-backup` probes for an earlier partition 4); `sfdisk -d`
     before and after kept in `~/backotter-work/bs1-sticks/g3-DATE`.
     Wipes the stick, bs1-g3 with it.  ~5 min.
   - `backshot1 --on g3-d7.conf stage TOOLS_DIR` (bko-holt from 2dd7d12
     or later, static; the promoted rustic-bko).
1. `bs1-d7 install ROW --erase-serial TTSMA259LX00914`, ROW in the order
   lib-debian13, lib-fedora45, lib-void-zbm: the record copied under
   TTSMA259LX00914, `put-run --if-missing`, `to-stick`, whatever an
   earlier restore left of the internal disk let go (RLIB's
   `release_internal`: g3, 2026-12-17, a stopped phase2 left zroot and
   sda1 mounted, and the next phase2 refused), `plan`, `phase2`,
   `reboot`, `wait-host`, `hold on`, `verify`, `xcheck RUN --half A` with
   the row's `extra_checks`, `unlock` says `drive`.  Wipes the internal
   disk.  ~25-35 min.
2. `bs1-d7 roundtrip ROW --erase-serial TTSMA259LX00914 [--hash
   headers|full]`:
   - `to-stick`; what a stopped run left of the internal disk let go
     (`release_internal`, as install); on the stick, by ssh's stdin, mode 600, never an
     argument: the disk key (as built: the drive's own, above) as `/run/sbk-keys/NAME` (NAME from the
     run's layout: crypttab's name, or the ZFS encryption root) and the
     password as `/run/sbk-pw`;
   - the "writes nothing" baseline (below); the "before" manifest, fetched;
     void: `zfs get` of every BE's mountpoint, canmount and
     `org.zfsbootmenu:*`;
   - `bko-stick-backup --dry-run`, then `printf 'YES\n' | bko-stick-backup
     --password-file /run/sbk-pw --key-file NAME=/run/sbk-keys/NAME`:
     `RESULT: PASS`, exit 0, its snapshot ID kept (the first install's
     makes partition 4);
   - the baseline again: unchanged; nothing left open (dmsetup, zpool
     list, mounts);
   - the wipe, by serial: `wipefs -a` of each partition and the disk,
     `blkdiscard -f` (else zeros over the first and last 64 MiB);
   - `bko-stick-restore --snapshot ID --password-file /run/sbk-pw
     --passphrase-file /run/sbk-keys/NAME --dry-run`, then with `ERASE`:
     `RESULT: PASS`, D8's compare 0 unexpected, no passphrase in its
     output; the stick's partition 4 not written (its sector counters, in
     place of Q40's sha256: 116 GiB at USB speed is ~20 min);
   - `reboot` (the switch to "internal"), `wait-host`, `unlock` says
     `drive`, `hold on`, `xcheck` as in 1;
   - `to-stick`, the "after" manifest, `reboot`, `wait-host`;
     `bs1-manifest --compare before after` on Bigfoot: exit 0.
   - lib-void-zbm is F6's case: the backup has both BEs, the inactive one
     too, and after the restore both have the source's properties (the
     `zfs get` above) and ZBM lists both (`zbm-bes`).
   ~70-90 min with `--hash headers`.
3. After the last: the results here; Q-D7's drive kept or folded back.

**Writes nothing, on hardware.**  Q40 hashes the whole disk; g3's is 512
GB at the SATA SSD's ~500 MB/s, ~17 min a pass, two per round trip: ~1.7 h
for the three.  Proposed (`--hash headers`, the default): the kernel's own
counters of the disk (`/sys/block/sda/stat`: sectors written and
discarded), read in the stick's boot before the manifest and after the
backup, which any write through any partition, dm or ZFS device on it
moves; and sha256 of the disk's first and last 64 MiB and of each
partition's (GPT, LUKS2 headers, LVM metadata, ZFS labels L0-L3,
superblocks: where the known risks would write), seconds.  `--hash full`
adds the whole disk: +34 min a round trip.

**Who is needed.**  With (a): the user only for Q-D7 and the second
stick; nothing typed.  On a failure, as BackShot1: Esc as g3's stick
leaves, the power button.  With (b): three typed boots.

**Time.**  ~30 min once, then ~2 h per install: ~6.5 h for the three,
unattended with (a).

**Open risks.**

- NVMe sources onto g3's SATA disk, never done: each initramfs is remade
  by the restore's boot stage in a chroot on g3 (dracut's hostonly sees
  `ahci` there); ZBM's EFI image is its own, generic.
- Two USB disks at g3's firmware, which starts "the stick" whatever
  BootNext says: with the drive plugged in it might try that one first
  (no ESP: it should go on); the first `to-stick` shows.
- The first `bko-stick-backup` on a real stick after a reflash (Q20's
  probe): the zeros in step 0 are for it; should it still refuse, the
  driver stops (no `--wipe-old-backups` by itself).
- Three backups of one machine in one repository: each restore names its
  snapshot (`--snapshot`).
- `thinkpad` on the network twice (avahi's `thinkpad-2.local`): `find_host`
  goes by the disk's serial.

**Left unsafe or untested** (as built):

- None of it has run on g3: the GPT rewrite of the image's hybrid-MBR
  stick (sector 0 put back, partitions 1-3 compared, both checked in the
  tests on a file), `partx` on a stick whose partitions are mounted, and
  the GRUB/firmware behaviour with a fifth GPT entry, are first met there.
- XFS with lts_5.10 features in the three rows' initramfs and ZBM: the
  rows' own mybig512 drive was XFS too (that is why the records say
  `fstype=xfs`), so this is the format they were made with.
- A desktop that automounts BKOBACKUP at the restored first boot would
  move its btrfs generation: the proof then fails (exit 6) although the
  backup is intact; the snapshot list and check tell.
- bs1-all's mybig512-label rows of families D and Z (above).

### Still owed

- The linux image from 3f9d9346 or later (now better from 0c2da53c or
  later, so that it carries F5/F6's bko-holt), then ImgTest2All, then
  img-publish (the user).  The "Update BKO recovery images" session owns
  it; paused until the user says to go on.
- Done (86ee536e): bs1-d7 releases what an earlier failed restore left on
  the internal disk (`release_internal`) before install's plan and
  roundtrip's keys; refuses if anything also rests on another disk.

**D7 done (2026-12-17, g3, linux image dev.20261217.2dd7d12).**  All three
rows PASS: lib-debian13 (LVM-on-LUKS2), lib-fedora45 (LUKS2 + btrfs,
SELinux) and lib-void-zbm (encrypted ZFS, ZFSBootMenu, two BEs).  Each:
install by BackShot1 phase2 with the lent key, first boot `UNLOCK=drive`,
then bko-stick-backup to the stick's BKOBACKUP, wipe, bko-stick-restore,
lent-key first boot; internal-disk hashes and ZFS state unchanged by the
backup, 0 unexpected differences in the before/after manifest compare
(245187, 172380 and 115463 files), the lent key zeroed and its GPT entry gone,
BKOBACKUP untouched by the restore.  lib-debian13's install verify passed
by the D7 allowance (62 first-boot .pyc).  Partition 4 is the drive bs1-g3
again (`drive-make --full`).  Run dirs: ~/backotter-work/bs1-d7/runs on
Bigfoot.  Driver fixes made on the way: hostname from the backup's
record, symlinked .py sources, the snapshot ID from restorable.json, ssh
retries for the stick's PerSourcePenalties, each row's own key
(lib-void-zbm: the A100's, from its zroot.key; staged on the drive for
phase2 only).

- arch-gptauto publish: for the Mac (see above).
- HoltTest2 of the 12 Linux ZFS corpus guests (and every HoltTest cell:
  bko-holt and judge.py changed, so all are re-keyed); the next image
  round's HoltTest2 covers it.
- F6's review leftovers, done 2026-12-17/18 (see "2026-12-17, F6's
  leftovers"): BE places that would nest go under full dataset names
  (3296ddd9, the user approved); the dump refuses BE places that differ
  from source open's (bb4b65ae, message 2d033fa4; the dead nesting
  refusal of 622030fa removed); illumos plans write no Linux /sys
  min-ashift (6400238f, the user approved, oi2610 goldens re-blessed);
  the label hostname left as is (the user: first boot rewrites it; the
  patch stays in the side-session note).  Each holt change had an
  adversarial review; the holt suite passed.  Judge 20261217f6 (chopin,
  void-zbm-enc, OLD b1675825 vs NEW 6400238f, --backup-by-each, image
  dev.20261212.cf9c247): PASS; fsjudge src-new 0 differences, old-new 0
  unexpected, dumps 0 DIFF lines.
- Done 2026-12-18 (f07b0a83): stacks-judge.py writes the stick's
  boot.env (bko_default=advanced>more>bko-rescue-serial, bko_timeout=1,
  as `bko-holt stick --boot-default`) on each stick base, so release
  images (no menu timeout) boot to the serial rescue entry by themselves;
  live check on Chopin: dev.20261217.2dd7d12 under UEFI and BIOS and
  dev.20261212.cf9c247 under UEFI all reached ssh.  A stick base left in
  a reused WORK_DIR isn't rebuilt and gets no boot.env.
- deepin25: on hold.

## Steps

| | What | Done when | est. |
|---|---|---|---|
| S1 | Spike: open and close each layer read-only in QEMU by hand | each guest's disks hash the same (sha256) before and after open, dump and close; **done 2026-12-08**, every guest held | 0.5 d |
| S2 | `bko-holt source open` / `close` (CL8's first part; High subagent) | unit tests on fake devices; S1's hashes hold through the command; **done 2026-12-08**: every S1 guest held through the command (S2 results) | 2 d |
| S3 | Offline dump through the stack | each S6 guest's offline dump matches its running dump, bar the running-system fields; 2026-12-08: 13 of 14 guests match (15 runs, S3 results); debian13-stack's `boot.esps` order: D10 (fstab's ESP first), approved 2026-12-08 | 1 d |
| S4 | `bko-stick-backup`: the opener in place of `refuse_unhandled`, fstab's options, D3's checks, passphrase prompts (High subagent) | Q5 turns into a backup case; the refusal cases below; **code written 2026-12-09** (S4 built); decisions E1, E2, E6 built 2026-12-10 (19aef30e, 3fdcf454, b0f25949, N1 0dfbbade); 20261210b: Q5, Q35-Q37, Q39 PASS on two hosts, Q38 PASS bar a harness regex; H3 fixed 8149eebe | 1 d |
| S5 | `bko-stick-restore`: key files, kept headers, several disks, the re-enrol note (High subagent) | the round trips below; **code written 2026-12-09** (S5 built); E3, E4, N2, N3 built 2026-12-10, H1 6fe2d3c7, H2 29f23383; 20261210b retest: Q40 PASS for 13 guests, Q41 ubuntu26-raid PASS; left: Q41 zfsmirror drop1 (GRUB only on the added disk), void-zbm-enc boot A (harness) | 1 d |
| S6 | QEMU cases in `stick-backup-qemu.py` | every case below PASS on two pick-host hosts; **cases written 2026-12-09** (Q5, Q35-Q42); 20261210b: Q5, Q35-Q37, Q39, Q42 PASS on chopin and cinqcent; Q38, Q40 (void-zbm-enc, rocky10-raid5), Q41 (zfsmirror) left on harness fixes and one restore bug; D10 cleared, D11 cleared (ubuntu26-raid, leap16; arch-gptauto after H3); judges PASS bar the user's calls (Decisions build and farm reruns) | 1.5 d |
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
  (ro-boot.md) already keeps casper from mounting internal disks.  S1:
  none seen; the stick's udev masks hold (nothing opened at boot).
- **Name drift.** A mapping opened under another name than crypttab's
  would put the wrong name in the layout, and the restored initramfs
  wouldn't find its root.  S3's comparison catches it.
- **ZFS hostid and cachefile.** A read-only import from the stick must
  not leave the pool marked as the stick's.  S1: labels L0-L3 hash the
  same and `zdb -l` keeps the guest's hostid, state and txg.
- **Passphrases on a VT.** Non-US layouts: the existing note on the
  password prompt covers it; the restored system's own prompt is its own.

## Open questions

- **Q1.** Should this go ahead of the rest of the Clonezilla plan, with
  CL8's opener built first as S2 (*recommended*), or wait for the CL
  build?
- **Q2.** Which installs for the hardware runs (D7)?
