# Backing up to the stick itself (`bko-stick-backup`)

Status: approved 2026-12-05 and built (v1, plain partitions); "Leaving a
folder out" added by the user the same day.  Scope chosen by the user:
plain partitions first ("Plain only, first").  The other three choices were
left open; this takes the recommendations (password typed at the
stick, a script before any bko-rescue screen, a restore to prove the backup).
"As built" below lists where the code differs from the first draft.

## What the user does

1. Write the stock Linux image (`backotter-live-linux-<version>-amd64.img`)
   to a large stick, e.g. 256 GB.  The image fills its first few GB.
2. Boot the machine from it, open the stick's shell, run `bko-stick-backup`.
3. On the first run the stick adds a fourth partition on the rest of itself,
   formats it btrfs, and backs up the machine's internal disks to it.  Later
   runs reuse the partition and add a snapshot to the same repository.
4. When it prints `Done: the backup is checked.  You can shut down and
   remove the stick.`, shut down and take the stick away.

Today none of this exists: the GRUB entries pass `nopersistent` so casper
never adds a partition, stick-config.md promises nothing but BACKOTTER is
ever written, and the stick's only offline backup, `bko-realworld-1a`,
writes to a separate external drive.  This spec changes that promise for
this one command: it alone may add partition 4, and only once.

## The command

`stick/layer/usr/local/bin/bko-stick-backup`, bash, beside
`bko-realworld-1a`, whose source checks, read-only mounts, chroot dump and
backup steps it reuses (moved into a shared `bko-stick-lib` sourced by
both, so the two can't drift).  It runs BACKOTTER's `backotter/bin/`
bko-holt and rustic-bko when present, else the image's.

```
bko-stick-backup [--password-file FILE] [--exclude PATH]... [--poweroff] [--dry-run]
```

- `--password-file` is for test benches driving it over SSH; the file must
  be in RAM (tmpfs), never on a disk.  Without it the password is read from
  the terminal: twice when the repository is new, once after, opening the
  repository to check it before anything is backed up.
- `--dry-run` does every check and prints what it would do, writing
  nothing (not even partition 4).
- `--poweroff` shuts the machine down after the "Done" line.
- `--exclude PATH` leaves PATH's contents out of the backup (see "Leaving a
  folder out").

## Order of work

Every check that can refuse comes before the first write, so a refused
machine leaves the stick and the disks byte-for-byte as they were.

1. **Find the stick**: the disk casper mounted at `/cdrom` (stick-config.md,
   "Finding the config at boot", step 1) and its marker.  No guessing: if
   it can't be named exactly, stop.
2. **Find the source**, as `bko-realworld-1a` does: internal disks are
   those that aren't the stick and aren't on USB or SD; other USB drives
   are listed and left alone.  Plain ext2/3/4, XFS, vfat and swap only;
   LUKS, LVM, md, btrfs, ZFS or anything else stops it, naming the
   partition.  Exactly one installed system.  An ext3/4 journal that needs
   replaying stops it ("boot it and shut it down properly first").  A
   filesystem on the internal disks that the installed system's fstab
   doesn't mount stops it, since it wouldn't be in the backup.
3. **Check the stick's room**: the free space after the last partition
   must be at least the installed system's used bytes plus 10% and 4 GiB,
   on the first run; later runs check the btrfs's free space the same way
   against the source's used bytes (dedup makes this an over-estimate).
   If it doesn't fit, see "Leaving a folder out".
   **The password** comes next, still before any write: on a later run it
   must open the repository (`rustic-bko snapshots`, partition 4 mounted
   `ro,rescue=nologreplay`), so a wrong one stops the run here.
4. **Confirm**: one screen naming the installed system, its disks (model,
   serial, size), the stick, and whether partition 4 will be created.
   Type `YES`.  Nothing on the internal disks is ever written.
5. **Grow the stick, first run only** (next section).
6. **Back up**: mount the installed system read-only by its fstab, dump the
   layout in a chroot (`bko-holt dump --only-disk ...`), then
   `rustic-bko backup --set-atime yes` with `RUSTIC_STRICT_EXIT=true`,
   then `rustic-bko check --read-data`.
7. **Finish**: unmount everything, `btrfs filesystem sync`, `sync`,
   `blockdev --flushbufs` on the stick, and only then print "Done".

## Growing the stick

The image is xorriso's hybrid ISO9660 with a hybrid MBR and a GPT whose
backup header sits at the end of the image, not of the stick.

- Partition 4 is ours if its GPT name is `BKOBACKUP`, it holds a btrfs
  labelled `BKOBACKUP`, and that btrfs has `/backotter-backup.json` naming
  this stick's `stick_id` (from BACKOTTER's `stick.json`).  Any other
  partition 4, or any partition after 3, stops it with nothing written.
- Before writing: `sgdisk --backup` of the table and a copy of sector 0, both
  to `/run`.
- On a stick from an image whose `stick.json` has `stick_id` null (every
  stick, the first time), a new UUID is written there first
  (stick-config.md's own rule for the first write to a stick).
- `sgdisk -e` (backup GPT to the end of the stick), then
  `sgdisk -a 2048 -n 4:0:0 -t 4:8300 -c 4:BKOBACKUP` (1 MiB aligned).
- **Sector 0 must come out unchanged**: it is the hybrid MBR that BIOS
  boots through.  sgdisk always rewrites it (it sizes the protective
  0xEE entry to the whole stick and drops xorriso's second, bootable
  entry), so the saved copy always goes back, and the run stops if it
  doesn't read back byte for byte.  Then `sgdisk -v`, and partitions 1-3
  must be exactly as before.
- udev usually adds the new partition itself; else `partx -a --nr 4` (the
  stick's other partitions are in use; no re-read of the whole table).
  Wait for the device node, and check the kernel's start and size against
  the GPT's.
- `mkfs.btrfs -L BKOBACKUP -m dup -d single` (metadata twice: a cheap stick
  is the likeliest thing to lose a sector).
- Mount `noatime` (no compression: rustic's packs are compressed and
  encrypted already).  Create subvolume `backups`, so read-only btrfs
  snapshots can be added later without moving anything, and write
  `/backotter-backup.json` (`stick_id`, `image_id`, created).

## On the new partition

```
/backotter-backup.json
/backups/                                 subvolume
/backups/machines/<install-id>/repo/      the rustic-bko repository
/backups/machines/<install-id>/layout.json            newest dump
/backups/machines/<install-id>/layouts/<UTC stamp>.json   each run's dump
/backups/machines/<install-id>/logs/<UTC stamp>/      run.log, rustic logs, RESULT
/backups/machines/<install-id>/README.txt   hostname, OS, disks, how to restore
/backups/machines/<install-id>/excluded.txt what the last run left out, if anything
```

Until partition 4 is mounted read-write the log is in RAM only
(`/run/backotter/stick-backup/<stamp>`), so a refused run writes nothing;
from then on it is in `logs/<stamp>/`.

`<install-id>` is the installed system's `/var/lib/backotter/install-id`
(stick-config.md: not `/etc/machine-id`, which VM clones share).  A machine
that never ran BackOtter has none, and this command writes nothing to the
internal disks, so there the folder is `root-<root filesystem UUID>`, which
the next run finds again.  Several machines can share one stick.  BACKOTTER is
untouched in v1: writing `machines/<install-id>/system.json` for bko-rescue
needs the backup tool's system.json writer (`bko-holt`'s `stick_write`
exists as a library function, no command yet), so restoring from the stick
goes through `bko-holt load` directly, as in `bko-realworld-1a`.

The password is never written anywhere.  It is the only way into the
backup; README.txt says so.

## Leaving a folder out

Added 2026-12-05 by the user: when the backup won't fit, offer to leave a
folder out so it does.

1. **Estimate**: the used bytes of each filesystem it backs up (the
   read-only mounts; swap not counted), plus the margin (10% and 4 GiB),
   against the room: the free space after the last partition on a first
   run, the btrfs's free space later.
2. **Candidates**, measured with `du -x -s --block-size=1` on the read-only
   tree: each mount point other than / and /boot*, each top-level folder of
   /, and each /home/<user>.  The folders the system can't boot without
   are never offered (/bin, /boot*, /etc, /lib*, /sbin, /usr, and the
   pseudo-filesystems /dev, /proc, /run, /sys; /lost+found), nor a path with
   a comma (a tag can't hold it).  If it doesn't fit, each candidate that
   frees enough on its own goes in a menu at the confirm screen, smallest
   first, with its size; then "Try anyway" (the estimate ignores
   compression and dedup; a backup that runs out leaves the repository
   consistent and never touches the internal disks) and "Stop".  If no one
   candidate is enough, the menu says so and has only those two.  Picking
   a number is the confirmation.  Without a terminal, a run that doesn't fit
   and has no `--exclude` is refused, the message naming the folders that
   would make it fit.
3. **`--exclude PATH`** (repeatable, a path in the installed system) for
   scripted runs and tests; it must be one of the same candidates.  If the
   rest still doesn't fit, the same menu (or refusal) follows.
4. **What leaving out means**: the folder's contents go, the folder itself
   stays, with its owner, mode and times; for /home, each /home/<user>
   folder stays too (empty), so the users' logins still work after a
   restore.  rustic-bko globs anchored at the backed-up tree:
   `--glob '!/mnt/bko-src/home/*/*'` for /home, `--glob '!/mnt/bko-src/P/*'`
   for any other P (glob characters in P escaped).  A relative glob
   (`!home/*/*`) matches nothing when the source is an absolute path.
5. **Recorded loudly**: a snapshot tag `excluded:<path>`, a "NOT BACKED UP"
   paragraph at the top of the machine's README.txt, `excluded.txt` beside
   it, lines in run.log, and the final message: `Done, but <path> (<size>)
   was NOT backed up.  Back it up separately.` instead of the plain Done
   line.  A later run on a terminal shows the earlier exclusion and offers
   it again as the default (1. leave it out again, 2. back up everything,
   3. stop); without a terminal only `--exclude` leaves anything out, and
   the log says the last run left something out.

## As built (2026-12-05)

Where the code differs from the first draft above, the text has been
updated; in short:

- `stick_id` is written to BACKOTTER's `stick.json` on a stick's first run
  (it is null in every image), so BACKOTTER is not untouched.
- sgdisk always rewrites sector 0; it always goes back from the saved copy.
- The password is asked (and an old repository opened) before the confirm
  screen, so every refusal, a wrong password included, comes before a write.
- A first run that stops after the GPT is written but before
  `/backotter-backup.json` (power cut, a full stick) leaves a partition 4
  that the next run refuses as not provably ours.  Removing it is by hand
  (or rewrite the image).
- No unit test against `testvm/rescue/fake-bin`: the refusals are tested
  for real in QEMU (Q5-Q8), which fake commands for lsblk, sfdisk, sgdisk,
  blkid and mount would only imitate.
- The rehearsal's stick is a sparse qcow2 (an overlay per case), and its
  guest is `ubuntu26-uefi` (ext4 root, vfat ESP, swap): no plain guest with
  an XFS /srv exists.

## Tests

### Q: QEMU rehearsal on the farm (via `testvm/pick-host`)

The stick is a 256 GiB sparse raw file holding the shipped image, attached
as a USB disk; the machine is a plain-partition guest (ext4 root, XFS
`/srv`, vfat ESP, swap).  `--password-file` in RAM.

| # | Case | Pass means |
|---|------|------------|
| Q1 | First run, UEFI | partition 4 made, backup + `check --read-data` exit 0, "Done" printed |
| Q2 | Boot the grown stick again, UEFI and BIOS | both reach the stick's shell (the grow didn't break booting) |
| Q3 | Second run | same repository, second snapshot, check exit 0 |
| Q4 | Restore from partition 4 with `bko-holt load --erase`, boot the guest | guest boots, compare finds 0 unexpected differences |
| Q5 | LUKS or LVM guest | refused; stick and guest disks byte-identical to before (sha256) |
| Q6 | Image on a 4 GiB stick | refused for room, nothing written |
| Q7 | Foreign partition 4 already on the stick | refused, nothing written |
| Q8 | Wrong password on a later run | refused before any backup |
| Q9 | Stick pulled mid-backup, rerun | repository checks clean, the rerun completes |
| Q10 | A stick too small for the guest with its /home (6 GiB seeded in a /home/<user>), `--exclude /home` | without it refused, naming /home; with it PASS, tag and final message; the restored guest boots with /home/<user> empty, owner and mode kept |

`testvm/realworld/stick-backup-qemu.py` runs them.  Q9 kills QEMU 8 s into
the backup step (the boot medium can't really be pulled from a live system
that reads its squashfs from it).

### R: The real run (the user's 256 GB stick)

On the Thinkpad with a plain install (no LUKS/LVM; the current install may
need replacing first).  The user writes the image to the stick.  Q1, Q2 and
Q3 on real hardware, then the proof: wipe and restore the Thinkpad from the
stick's partition, and `bs1-verify` the result.  The wipe is outside
BackShot1's standing permission, so it waits for the user's go-ahead.

## Building it

1. Move `bko-realworld-1a`'s shared parts into `bko-stick-lib`; realworld-1a
   unchanged in behaviour.
2. Write `bko-stick-backup` (the refusals are tested in QEMU, Q5-Q8).
3. Rehearse Q1-Q9 with the script copied onto a test image's layer
   (`stick/add-ssh-key.sh` for the SSH key).
4. Ship it in the next image round, so the stock image has it, then R.

## Later (not v1)

- Every stack bko-holt dumps (LUKS, LVM, md RAID, btrfs, ZFS and the rest).
- A bko-rescue screen for it, and `system.json` on BACKOTTER so bko-rescue
  restores from the stick's own partition.
- Read-only btrfs snapshots of `backups` after each run, and pruning.
- `check --read-data-subset` on later runs once the repository is large.
- A random password with 12 recovery words, instead of a typed one.
