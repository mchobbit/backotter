# One disk for rescue and backups (`mybig512` as the rescue disk)

Status: built 2026-12-06 (R0-R6, R8 PASS); **reverted 2026-12-13** at the
user's request: mybig512 is a plain backup drive again (see "Reverted").

- Rework **mybig512 itself** (not a new drive): back it up (to Chopin; see below), make
  it a copy of the 64 GB rescue stick, add an XFS partition in the space
  left, restore the backups from that copy.
- The 64 GB stick stays as a **spare** boot medium.
- This becomes the **standard layout** for any future backup drive of this
  kind ("rescue disk" below).

Nothing touches mybig512 or the stick until the user says "Proceed" on R3.

**Where it runs (user, 2026-12-06):** R1-R5 run on **Chopin**, with mybig512
plugged straight into one of Chopin's USB 3 root ports (first planned for
the Thinkpad, then Bigfoot).  On the Thinkpad mybig512 sat behind a USB 2
hub (36 MB/s); its first cable on Chopin also linked at 480 Mb/s, and the
user's replacement cable gives 10 Gb/s UAS.  The stick never leaves the
Thinkpad: its image area is copied once to a file on Chopin (R0), and R4
writes that file.  A udev rule in /run (gone at reboot) keeps udisks from
mounting mybig512 or a `BACKOTTER` partition on Chopin meanwhile.

## The layout

The stick is the Linux image written raw (stick-config.md): GPT, partition 1
ISO 9660 (read-only, casper), 2 the EFI partition, 3 `BACKOTTER` (FAT16,
256 MiB).  The rescue disk keeps those three exactly, and adds:

| # | Contents | Start | Name / label |
|---|----------|-------|--------------|
| 1-3 | the image, as on the stick | as the image puts them | as the image |
| 4 | XFS, the backups | **16 GiB** | GPT name `bko-backups`, label `mybig512` |

- Partition 4 starts at a fixed 16 GiB, not right after partition 3, so a
  later, larger image fits in front of it (R9's refresh).
- Its GPT name isn't bko-stick-backup's, so bko-stick-backup refuses this
  disk ("partition 4 ... isn't bko-stick-backup's, so this leaves it
  alone"); R6 adds a test that it does.
- GRUB never reads partition 4, so mkfs.xfs's defaults are fine.
- BackShot1 keeps finding the drive by `LABEL=mybig512`.

## Steps

### R0. Facts, read-only

- The stick's partition table: where partition 3 ends; whether a
  bko-stick-backup partition 4 is on it (it isn't copied either way).
- mybig512: its USB serial, size, bytes used, and whether any file there
  carries ACLs or other xattrs (decides the copy flags).
- Chopin: room for about 240 GB beside the farm's work.

**Found, 2026-12-06:**

- The 64 GB stick (PNY, USB serial 07188A90D1861099): GPT, partitions 1-3
  only (no bko-stick-backup partition 4); the image area, through the
  backup GPT at the image's end, is sectors 0-2,490,403 (1.19 GiB).
  Copied to `/bkoscratch/mybig512-20261206/stick-head.img` on Chopin,
  sha256 `45d07ed6...7f6052ee`, the same as read on the Thinkpad.
- mybig512: Realtek RTL9210 NVMe bridge, USB serial `012345678921` (a
  generic serial, so R6 can't trust it alone), 1,000,215,216 sectors of
  512 bytes (logical and physical), one XFS partition: 239.5 GB in 34,007
  entries (16,625 files, 17,382 dirs, no symlinks, hard links or special
  files; owners root, 3 of `m`).  3,975 entries carry `security.selinux`,
  and no other xattr or ACL.
- Chopin: 502 GB free on `/` (XFS, the P3); 278 GB after R1.

### R1. Back up mybig512 to Chopin

- `rsync -aHAXS --numeric-ids`, local, from mybig512 mounted read-only
  into `/bkoscratch/mybig512-20261206/tree/`.
- A manifest made on the source (`manifest/make.sh`): `sha256sum` of every
  file, `find -printf` of every path's type, mode, owner, size, mtime and
  link count, and `getfattr -d -m -` of every xattr.
- Chopin's disk is XFS, not ZFS, so no snapshot: once R2 passes, the copy
  is made immutable (`chattr -R +i`) until the user says to drop it.

Done 2026-12-06: 239,472,987,228 bytes in 20 min 15 s, rsync exit 0.

### R2. Check the copy

- The same manifest made of the copy matches the source's: every file's
  sha256, every path's listing (directories' sizes aside: they are the
  file system's, not content), and every xattr compared file by file.
- `rsync -aHAXS --dry-run -i` from mybig512 to the copy lists nothing.

Done 2026-12-06: all identical (16,625 sha256 lines, 34,007 listing
lines, 3,975 xattr records); the copy, its manifests and stick-head.img are
`chattr +i`, and mybig512 is unmounted.

### R3. The user's go

I report R0-R2's numbers and ask.  Only an explicit "Proceed" from the user
in chat lets R4 wipe mybig512.

### R4. Make mybig512 a rescue disk

On Chopin, from stick-head.img:

1. `sgdisk --zap-all` on mybig512 (by its serial, never a `/dev` name
   alone).
2. Write stick-head.img to mybig512's first sectors (`dd`), and check them
   back against its sha256.
3. `sgdisk -e` (move GPT's backup header to the disk's end), then `-G`.
   New GUIDs are required: the menu hands casper `live-media=` by PARTUUID,
   and a byte-identical spare would collide (ro-boot.md, "Two sticks").
4. Give mybig512's `BACKOTTER` a new `stick_id` in `backotter/stick.json`
   (the stick's own is unchanged).
5. Add partition 4 at 16 GiB to the end, then `mkfs.xfs -L mybig512`.
6. Read back: the GPT, partition 1's ISO marker, BACKOTTER's keys.

Done 2026-12-06 on Chopin (the old GPT, first and last MiB saved beside the
copy as r4-*):

- stick-head.img written, read back with the same sha256.
- `sgdisk -e`, partition 4 (`-a 2048 -n 4:33554432:0 -t 4:8300 -c
  4:bko-backups`) and `-G` in one call, as bko-stick-backup does; sgdisk
  rewrote sector 0 (the image's hybrid MBR), which went back byte for byte.
  `sgdisk -v`: no problems; partitions 1-3 as on the stick, new GUIDs
  (partition 1 `052c8a3a-...`).
- BACKOTTER's stick.json had `stick_id: null` (the stick never ran
  bko-stick-backup); it is now `8e00c2fc-a5c4-4789-a512-ece5abb8e114`.
- Partition 4: 461 GB XFS, label mybig512, mkfs.xfs 6.13 defaults
  (reflink, rmapbt, bigtime, nrext64: kernel 5.19 or newer).
- **Found:** the stick holds the 2026-11-21 image (image_id
  a6c57365, kernel 7.3), from before the "Two sticks" fix: its EFI
  partition has no boot/grub/grub.cfg.  So until R9 puts a current image
  on mybig512, never boot with mybig512 and the spare stick both plugged in.

### R5. Restore the backups

`rsync -aHAXS --numeric-ids` from Chopin's copy
back to partition 4, and the R2 comparison against the source manifest:
0 differences.

Done 2026-12-06 on Chopin: 239,472,987,228 bytes, rsync exit 0 (40 min:
writes run at ~91 MB/s, the bridge's write cache being off); sha256 of
16,625 files, 34,007 listing entries and 3,975 xattr records identical to
the source's (compare.sh), and the dry run lists nothing.  The step's
"mount it on the Thinkpad first" was dropped: R8 mounts it there anyway.

### R6. Tool changes (a High-effort subagent, with tests)

They assume the stick and the backup drive are two disks:

- **bs1-restore / bs1-common `backup_disk`:** the "USB drive apart from the
  internal disk" and three-disk guards accept the backup drive being the
  booted disk.  They still refuse the internal disk, and any second
  `mybig512` label.
- **bs1-to-stick / find-rescue:** the rescue medium is "the disk with
  `BACKOTTER`", now mybig512.  thinkpad.conf names it by serial, and the
  spare stick stays allowed as a second named medium.  With both plugged
  in, refuse and say which to pull.
- **BootNext:** boot through the fallback `EFI/BOOT/BOOTX64.EFI` entry.
  Don't add an NVRAM entry per run.
- **bko-stick-backup:** a test that it refuses a disk whose partition 4
  isn't its own.
- **make-keys, add-ssh-key.sh:** work on mybig512's partition 3 unchanged.
  Check this, and fix it if not.
- **README:** the procedure.

Done 2026-12-06:

- **First boot from mybig512 (the A100, both sticks unplugged):** the
  unchanged `backshot1 to-stick` found one `BACKOTTER` disk, replaced its
  own "BKO rescue" entry (Boot0005, now mybig512's ESP `8f22adcf-...`) and
  set BootNext; casper mounted mybig512's partition 1 (`052c8a3a-...`) at
  /cdrom, and `LABEL=mybig512` mounts from partition 4.  bs1-to-stick
  replaces its entry each run, so entries don't pile up: the "fallback
  entry" item above is dropped.
- **617b2fc5:** bs1-restore's `stick_role` allows the stick being the
  backup drive (logged, and "(the same disk)" in the summary line); still
  refuses a stick that is the internal disk or has no disk.  The other
  BackShot1 tools needed no change.  thinkpad.conf has no STICK_SERIAL.
- **5d242bb0:** a test that bko-stick-backup refuses the rescue disk's
  partition 4 before any write; no code change was needed.
- Staged on mybig512 (the old one kept as bs1-restore.prev-20261206);
  `backshot1 plan vanilla-3.0-20261201-162746` from the rescue disk: plan
  only, exit 0, "internal: nvme0n1; backup drive: sda; stick: sda (the
  same disk)".
- Left: naming mybig512 beside the spare stick by serial (its bridge's
  serial is generic), and make-keys / add-ssh-key.sh on mybig512.

### R7. Standard tool: `stick/make-rescue-disk.sh`

`make-rescue-disk.sh DEVICE IMAGE --label LABEL [--serial SERIAL]`:

- Writes a built Linux image (not a stick copy) to a whole disk.
- Then does R4's steps 3-5 on it, keys and a new `stick_id` included.
- It refuses:
  - an internal disk;
  - a disk whose serial isn't the one given;
  - a disk holding a filesystem, unless `--wipe`.

This is the "future mybig512-type" path.

### R8. Rehearse, then prove

1. **QEMU:** a guest with one virtual USB disk made by R7 boots it, backs
   up, restores, and verifies.  This is BackShot1's QEMU lane with the
   stick and the drive merged.
2. **The A100:** one BackShot1 round with mybig512 as the only USB device,
   with the stick unplugged.  PASS ends the build.

Done 2026-12-06, **PASS** on the A100 (Alpine 3.24, ext4 + ESP, unlock
none), both sticks unplugged, mybig512 the only BackOtter disk: the repo's
BackShot1 scripts staged on it (the older ones kept in
backshot1/prev-20261206), phase 1 took run alpine-3.24.4-20261206-115029
(428 MiB), and `backshot1 cycle ... 1 --erase-serial S7XMNF0Y787118` ran
to-stick, plan, phase2, reboot and verify hands-free: "internal: nvme0n1;
backup drive: sda; stick: sda (the same disk)"; 9,424 files compared,
0 unexpected; the firmware's boot entries stayed at 42.  The step 2 QEMU
rehearsal was skipped: the real run came first.

The A100's own USB ports are all USB 2, so mybig512 runs at 480 Mb/s
there (about 36 MB/s); on Chopin it links at 10 Gb/s.

### R9. Later: refresh the image in place

`make-rescue-disk.sh --refresh DEVICE IMAGE` rewrites partitions 1-2 from a
newer image and keeps 3 and 4.  It refuses if the new image doesn't end
before 16 GiB.  Built when the next image round needs it.

## Rules

- **Chopin's copy stays** (immutable) until the user says to drop it.
  Not before R8 passes.
- **Don't boot with the spare stick and mybig512 both plugged in.**
  - After R4's `-G` they have different PARTUUIDs, so GRUB and casper pick
    the booted disk (the "Two sticks" fix).
  - The BackShot1 tools refuse anyway (R6).
- **No Secure Boot,** the same as the stick on the A100.
- **mybig512 becomes a single point of failure** for boot plus backups.
  The spare stick covers boot.  The backups have no second copy once
  Chopin's copy is dropped; that's the user's call then.

## Open

- Whether R7's rescue disk gets its own bko-rescue TUI entry. Not planned.

## Reverted (2026-12-13)

The user asked to take the boot setup off mybig512; the Thinkpad now boots
a separate 117 GB BackOtter stick.  Done from that stick's rescue system,
with nothing on mybig512 mounted (another session's Peppermint install had
just finished from it):

- Saved first: the GPT (`sgdisk --backup`) and the first 2 MiB, in
  `~/backotter-work/mybig512-20261213/` on the Mac.
- `wipefs -a` on partitions 1-3 (their ISO 9660 and FAT signatures) and
  `wipefs -t iso9660` on the whole disk; `sgdisk -d 1 -d 2 -d 3`; the boot
  code (bytes 0-439 of sector 0) zeroed.  `sgdisk -v`: no problems; MBR
  protective; the whole disk now probes as GPT only.
- Partition 4 unchanged: same start (sector 33,554,432), same GUID, GPT name
  bko-backups, XFS label mybig512.  `xfs_repair -n` exit 0; it mounts, 77
  runs, 269 GB used.  The first 16 GiB are free space.
- The firmware's dead `UEFI OS` entry for mybig512's old ESP (Boot0029,
  `8f22adcf-...`) deleted; "BKO rescue" points at the 117 GB stick.

The tool changes stay: bs1-restore's stick_role still accepts a stick that
is the backup drive, and works as before with a separate stick.  To make
mybig512 a rescue disk again, rerun R4 (the image is on Chopin as
stick-head.img, or use a current image).

