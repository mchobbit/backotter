# One disk for rescue and backups (`mybig512` as the rescue disk)

Status: draft, 2026-12-06.  The user's decisions, the same day:

- Rework **mybig512 itself** (not a new drive): back it up to Bigfoot, make
  it a copy of the 64 GB rescue stick, add an XFS partition in the space
  left, restore the backups from Bigfoot.
- The 64 GB stick stays as a **spare** boot medium.
- This becomes the **standard layout** for any future backup drive of this
  kind ("rescue disk" below).

Nothing touches mybig512 or the stick until the user says "Proceed" on R3.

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
- Bigfoot: which pool has room for about 215 GB plus a manifest, and the
  host mybig512 is plugged into for the copy (the A100 booted from the
  stick, by default).

### R1. Back up mybig512 to Bigfoot

- `rsync -aHAXS --numeric-ids` over SSH into a new dataset,
  `<pool>/mybig512-20261207`, with mybig512 mounted read-only.
- Beside it, a manifest made on the source: `sha256sum` of every file, plus
  `find -printf` of every path's type, mode, owner, size and mtime.
- A ZFS snapshot of the dataset once the copy ends, so nothing changes it
  later by mistake.

### R2. Check the copy

- `rsync -aHAXSc --dry-run` from mybig512 to Bigfoot lists nothing.
- The manifest checks on Bigfoot's side (`sha256sum -c`), 0 failures.

### R3. The user's go

I report R0-R2's numbers and ask.  Only an explicit "Proceed" from the user
in chat lets R4 wipe mybig512.

### R4. Make mybig512 a rescue disk

On a Linux host with both plugged in (the A100, booted from the stick):

1. `sgdisk --zap-all` on mybig512 (by its serial, never a `/dev` name
   alone).
2. Copy the stick's first sectors, through the end of partition 3, onto
   mybig512 (`dd`, read-only from the stick).
3. `sgdisk -e` (move GPT's backup header to the disk's end), then `-G`.
   New GUIDs are required: the menu hands casper `live-media=` by PARTUUID,
   and a byte-identical spare would collide (ro-boot.md, "Two sticks").
4. Give mybig512's `BACKOTTER` a new `stick_id` in `backotter/stick.json`
   (the stick's own is unchanged).
5. Add partition 4 at 16 GiB to the end, then `mkfs.xfs -L mybig512`.
6. Read back: the GPT, partition 1's ISO marker, BACKOTTER's keys.

### R5. Restore the backups

`rsync -aHAXS --numeric-ids` from Bigfoot back to partition 4, then the
manifest checks on mybig512 (`sha256sum -c`, 0 failures) and the `find`
listing compares equal.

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

### R9. Later: refresh the image in place

`make-rescue-disk.sh --refresh DEVICE IMAGE` rewrites partitions 1-2 from a
newer image and keeps 3 and 4.  It refuses if the new image doesn't end
before 16 GiB.  Built when the next image round needs it.

## Rules

- **The Bigfoot copy stays** (dataset plus snapshot) until the user says to
  drop it.  Not before R8 passes.
- **Don't boot with the spare stick and mybig512 both plugged in.**
  - After R4's `-G` they have different PARTUUIDs, so GRUB and casper pick
    the booted disk (the "Two sticks" fix).
  - The BackShot1 tools refuse anyway (R6).
- **No Secure Boot,** the same as the stick on the A100.
- **mybig512 becomes a single point of failure** for boot plus backups.
  The spare stick covers boot.  The backups have no second copy once R8's
  Bigfoot copy is dropped; that's the user's call then.

## Open

- Which Bigfoot pool (R0).
- Whether R7's rescue disk gets its own bko-rescue TUI entry. Not planned.
