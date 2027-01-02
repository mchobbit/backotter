# Backing up to the stick itself (`bko-stick-backup`)

Status: approved 2026-12-05 and built (v1, plain partitions); "Leaving a
folder out" added by the user the same day.  Stacked disks (LUKS, LVM, md,
btrfs, ZFS) added by stick-stacks.md and run on the farm 2026-12-10 to
2026-12-15: see "Stacked disks" below; step 2's "Plain ... only" is v1's
plain path, which such disks no longer take.  Scope chosen by the user:
plain partitions first ("Plain only, first").  The other three choices were
left open; this takes the recommendations (password typed at the
stick, a script before any bko-rescue screen, a restore to prove the backup).
"As built" below lists where the code differs from the first draft.

## What the user does

1. Write the stock Linux image (`backotter-live-linux-<version>-amd64.img`)
   to a large stick, e.g. 256 GB.  The image fills its first few GB.
2. Boot the machine from it and start `bko-stick-backup`, one of two ways
   (docs/design/stick-backup-boot.md, since 2026-12-06):
   - at the GRUB menu, pick **Back up this PC to this stick** (or its
     serial-console twin): the stick starts it by itself on its console,
     once, before anything else;
   - or boot a rescue entry and pick **5) Back up this PC to this stick** in
     the console's menu.  Its options (`--exclude`, `--dry-run`, ...) are for
     the shell, the menu's item **1) Shell**: run `bko-stick-backup` there.
   It asks for the password (twice on a first run; on the PC's own screen
   and keyboard the prompt names the US keyboard layout it is typed with) and
   `YES` on its confirm screen, which names the disks.
3. On the first run the stick adds a fourth partition on the rest of itself,
   formats it btrfs, and backs up the machine's internal disks to it.  Later
   runs reuse the partition and add a snapshot to the same repository.
4. When it prints `You can turn this PC off now, and then take the stick
   out.`, do so.  Above that line is the result: `RESULT: PASS.  The backup
   is complete, and all of it was read back from the stick.`, or `RESULT:
   PARTIAL.` with a list of what the backup lacks.  Started from the
   GRUB entry or item 5, the result screen says what next: after a PASS,
   Enter powers the PC off (`r` reboots, `m` shows the menu); after
   anything else Enter shows the menu, its reason still on screen above.

5. To restore (docs/design/stick-restore-boot.md, since 2026-12-06):
   boot the stick and pick **Restore this PC from this stick** at the GRUB
   menu, or **6) Restore this PC from this stick** in the console's menu.
   Neither is offered until the stick holds a finished backup.  It names
   the backup it found (the last one whose read-back check passed; `o`
   lists the others), asks for the password, and shows the disks it will
   erase; type `ERASE`.  After PASS, take the stick out and press Enter:
   the PC starts the restored system.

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
bko-stick-backup [--password-file FILE] [--exclude PATH]... [--leave-out VG/LV]...
                 [--try-anyway] [--wipe-old-backups] [--poweroff] [--dry-run]
```

- `--password-file` is for test benches driving it over SSH; the file must
  be in RAM (tmpfs), never on a disk.  Without it the password is read from
  the terminal: twice when the repository is new, once after, opening the
  repository to check it before anything is backed up.
- `--dry-run` does every check and prints what it would do, writing
  nothing (not even partition 4).
- `--poweroff` shuts the machine down after a PASS.
- `--exclude PATH` leaves PATH's contents out of the backup (see "Leaving a
  folder out").
- `--leave-out VG/LV` leaves a raw volume out: a restore gives it back empty,
  and the run ends PARTIAL (see "Raw volumes").
- `--try-anyway` goes ahead when the room estimate says it may not fit,
  without asking what to leave out.  `YES` is asked for all the same.
- `--wipe-old-backups` is the only way to format partition 4 over a
  filesystem found where it would go (see "Growing the stick"); the
  confirm screen names what it will overwrite.

`bko-stick-backup` and `bko-realworld-1a` mount the same places
(`/mnt/bko-src`, `/mnt/bko-config`), so both take one lock,
`/run/backotter/stick.lock` (flock, in `bko-stick-lib`), before any mount
and hold it to the end; a second run of either is refused, naming the
first.  A run unmounts at the end only what it mounted itself: one refused
because something is already mounted there leaves it mounted.

## Order of work

Every check that can refuse comes before the first write, so a refused
machine leaves the stick and the disks byte-for-byte as they were.

1. **Find the stick**: the disk casper mounted at `/cdrom` (stick-config.md,
   "Finding the config at boot", step 1) and its marker.  No guessing: if
   it can't be named exactly, stop.
2. **Find the source**, as `bko-realworld-1a` does: internal disks are
   those that aren't the stick and aren't on USB or SD; other USB drives
   are listed and left alone.  Plain ext2/3/4, XFS, vfat and swap take
   this path; LUKS, LVM, md, btrfs and ZFS go through `bko-holt source
   open` ("Stacked disks" below), and anything else stops it, naming the
   partition.  Exactly one installed system.  An ext3/4 journal that needs
   replaying stops it ("Start this PC normally, shut it down properly, and
   try again"); every
   ext3/4 is checked (`dumpe2fs -h`, `needs_recovery`) just before it is
   mounted, the root and each fstab filesystem alike, since a read-only
   ext4 mount replays the journal in memory and backs up a state the disk
   doesn't hold.  A
   filesystem on the internal disks that the installed system's fstab
   doesn't mount stops it, since it wouldn't be in the backup.
3. **Check the stick's room**: under 4 GiB after the image's partitions, the
   stick is refused before anything else is asked ("this stick is too small
   for backups ... Use a 16 GB stick or larger").  The free space after the
   last partition must be at least the installed system's used bytes plus 10% and 4 GiB,
   on the first run.  Later runs need only what is new, since rustic
   dedups against the repository: 4 GiB + max(0, used now - the latest
   snapshot's total size) + 5% of used now, against the btrfs's free
   space (the snapshot size comes from `rustic-bko snapshots --json`, so
   this check follows the password).  run.log states the estimate and its
   parts.  If it doesn't fit, see "Leaving a folder out": on a terminal what
   to leave out is asked here, before the confirm screen; without one it is
   refused unless `--try-anyway`.
   **The password** comes next, still before any write: on a later run it
   must open the repository (`rustic-bko snapshots`, partition 4 mounted
   `ro,rescue=nologreplay`), so a wrong one stops the run here.  Typed, it
   gets three tries: a new one that isn't typed twice the same, and a known
   one that doesn't open the repository.  One from `--password-file` gets one.
4. **Dump the layout** to RAM (`bko-holt dump` in the chroot, into
   `/run/backotter/stick-backup/<stamp>/`), so a dump that fails stops the
   run before any write; it is copied to partition 4 later.  The dump gets
   `--only-disk` for each internal disk.  A bko-holt from 2026-12-05 on
   refuses it when the installed system mounts something at a system path
   from another disk ("--only-disk leaves out D, which the system being
   dumped needs (why): name it too"); the run stops with that message, not
   just "bko-holt dump failed" (bko-realworld-1a likewise).
5. **Confirm**: one screen ("What the screen says") naming the installed
   system, its disks (model, serial, size), the stick, and what happens to
   partition 4: added, added where old backups are, which are then LOST
   (`--wipe-old-backups`), finished after a run that was stopped, or kept with
   its backups; and what is left out, whether an
   option, an answer or the last backup's list says so.  Type `YES`: always,
   on every path, and nothing on the stick is written before it (until
   2027-01 an answer about room or last time's folders took its place).
   Nothing on the internal disks is ever written.
6. **Grow the stick, first run only** (next section).
7. **Back up**: the installed system is mounted read-only by its fstab
   (since step 2), the dump from step 4 is copied across, then
   `rustic-bko backup --set-atime yes` with `RUSTIC_STRICT_EXIT=true`,
   then partition 4 is unmounted and mounted again (so that the stick is
   read, not this PC's memory; the log is in RAM meanwhile; a program that
   still holds it stops the run), then
   `rustic-bko check --read-data`.
8. **Finish**: unmount everything, `btrfs filesystem sync`, `sync`,
   `blockdev --flushbufs` on the stick, and only then print the result and the
   last line.  A partition 4 that can't be unmounted makes it a FAIL.

## What the screen says

Since 2027-01 (the user: both sticks should look and work the same) the screen
has the FreeBSD stick's words, in the same order, with Linux's own facts
added.  The FreeBSD stick's program is `bko-holt`'s `stick::backup`.

- **One plain line a step** ("Looking at the stick", "Saving this PC's
  files"...).  The commands, their output, exit statuses and the times (UTC)
  go to `run.log` alone, with every line of the screen too.  So does the room
  estimate with its parts.
- **Always on the screen:** every question, every warning, and everything that
  went wrong.  `bko-stick-lib` has the split: `PLAIN=yes` sends `say`, `step`
  and `run` to the log alone; `tell` and `warn` write to both.
  `bko-stick-restore` and `bko-realworld-1a` leave `PLAIN` at `no`: their
  screens are as they were.
- **The confirm screen** (`confirm_screen`): this PC; its disks, a line each
  with model, size and serial; the disks left alone; the stick, and what
  happens to its partition 4; how much there is and how much room; what is
  NOT saved, which makes the backup PARTIAL; what is never saved (swap, and
  what `source open` lists as unmounted); what a restore will refuse or ask;
  the dump's other warnings, at most eight (the log has all).
- **What fstab mounts and isn't here**, as the FreeBSD stick has it: a disk
  that may be absent (`nofail` or `noauto`; a CD or floppy drive not counted)
  is under "Notes", and a share of another computer (NFS, SMB, sshfs...) under
  "Never saved, and that is no fault".  Neither makes the backup PARTIAL.  A
  file system that the PC needs and a degraded array or pool has lost does: it
  is in the PARTIAL list and the snapshot's tags.  Any other disk that isn't
  here stops the run, an `auto` line's too.
  Only Linux has the lines about LUKS2 headers, raw volumes, ESPs that the
  system doesn't mount, and a folder in the old layout.
  Swap is named whether or not the PC has any.
- **A confirm screen longer than the terminal** stops at each page ("Enter: go
  on").  Then the disks, the stick and its partition 4 come once more, so that
  they are on the screen with the question; so many disks that even that is too
  long are named without their models.  Six disks fit at 80x25.  A terminal that
  doesn't say how high it is gets no pages.
- **Long lines are folded at words**, to the terminal's width, or 80 columns
  where it doesn't say; never within the name of a device, a path or a command
  to type.  The log, a file and a pipe get them whole.
- **Keys typed ahead answer no question**: on a terminal they are dropped
  before the YES and before each numbered or y/Enter question.  Before a
  password or passphrase the echo goes off first, so that one typed early
  neither counts nor shows from then on; it comes back on after the answer,
  and after Ctrl-C.  The same between tries, and for the questions for
  the backup's password and the encrypted volumes' passphrases in
  bko-stick-restore.  Its menus, its y/Enter questions and its ERASE take
  nothing typed ahead either.  Answers that come through a pipe count as before.
- **How long it takes.** Before the backup it writes 64 MiB to partition 4,
  each MiB flushed (`bko-store write-speed`), and says the speed, how much
  there is to save at most, and how long that takes; under 10 MB a second it
  says that the stick is slow.
- **How far it is**, for the system's files, each raw volume and the check:
  `  37% (3.9 GiB of 10.6 GiB), about 7 minutes left`, one line written over
  every 4 seconds on a terminal, else a line a minute.  It comes from
  rustic-bko's `--json-progress`, through `bko-store progress`; with a
  rustic-bko that hasn't got it there is no such line.  With it rustic-bko
  leaves read errors out of its own log, so `progress` adds them there, each
  with its cause: the PARTIAL list is read from that log.  `progress` runs
  rustic-bko itself and reads its errors and its output apart: in one pipe a
  line of progress could split an error's, and its file went unnamed.
  A step that saves files or a raw volume and ended well (exit 0, or 3 for
  files it couldn't read) ends at `100% (6.5 GiB of 6.5 GiB)`, as how much
  there was to read was only counted before; one that failed or was stopped
  stays at the last line it had.  The check ends with its own count.
- **Partition 4 is wanted by others too**: at the stick's start each console
  looks for backups, and mounts partition 4 read-only for that.  The run takes
  such a mount under `/run/bko-store` off, waits up to 10 seconds for one that
  is still being read, and tries its own mount up to five times, a second
  apart.  Any other holder is left alone.  Then it stops, and says that the
  partition is in use, and where it is mounted if a console has it.
- **A run that wrote nothing** ends `STOPPED: why.` and "Nothing was written",
  not `RESULT: FAIL`; its exit status is still 1.
- **`RESULT: FAIL.`** is kept for a run that wrote to the stick, and says
  whether something of it may be used again.  If it fails after the
  read-back passed and the backup was marked checked, it says "but the backup
  itself is good", and what failed.  It says that only when the stick has
  confirmed what was written to it, the mark included (below).  If the stick
  gives an error by then, it says "Don't rely on this backup", with both
  reasons.  If the stick is gone when the first failure comes, it says that,
  and the log has the first failure.  On a stick that can't confirm anything
  (below) it says "RESULT: FAIL, after the backup was read back and marked as
  checked", and not that the backup is good.
- **A command that fails** is named with its exit status and its own reason
  (rustic-bko's message and its cause, else its last line); the log has the
  command whole.
- **Ctrl-C** (or a signal) says "Stopping...", ends the command that runs,
  closes the disks and ends like any other stop, with the reason "stopped by
  you (Ctrl-C)".  A second Ctrl-C meanwhile does nothing.  Ctrl-\ does the
  same as Ctrl-C.  Ctrl-Z does nothing, here and in bko-stick-restore: the
  terminal may drop what was typed of a line.
- **A full stick, a stick that is pulled out** are said as that, with what to
  do; what the command said is in the log.  A stick is full too when btrfs has
  no room left for its own records, whatever `df` shows.  What the log on the
  stick can't take any more goes to the one in RAM, from the first line on that
  it didn't take.
- **The stick has to be there to the end.** If it was pulled out, put back or
  not, before it said that it has everything, or if btrfs or the stick reports
  an error then, the run is a FAIL and exits 1, whatever the check had found.
  The error's own words are on the screen.  "Put it back in" is said only of a
  stick that is gone; after an error: "Try again, and use another stick if it
  happens again".
- **How the stick is asked.**  Three times the stick gets the SCSI command to
  write out its own memory (SYNCHRONIZE CACHE; `bko-store flush`): after YES,
  before the first write; after the saving, once partition 4 is unmounted and
  before the check reads it back; and at the end.  Linux itself sends that only
  to a disk that says it has such a memory, and many sticks say nothing.  Its
  answer:
  - **Done**: the run goes on.
  - **No such command** (any ILLEGAL REQUEST, but not one of an earlier
    command): the run waits 10 seconds by itself before the check and at the
    end.  The result, still PASS, has the line "This stick can't confirm that it
    has everything.  This run waited 10 seconds for it at the end."
    After a "done" it is a FAIL: one of the two answers isn't so.
  - **No clear answer**: it was reset, it is busy or not ready, the command was
    aborted, an error on the bus, no answer in time, or a refusal with no reason
    given.  (usb-storage makes that last one host error 7 with a hardware error
    of its own.)  The stick is asked again, five times in all, a second apart.
    - After YES: the same answer each time may be a good stick's that hasn't the
      command.  The run says "This stick can't confirm that it has saved
      everything" with the answer, and asks whether to go on; Enter stops.
      Without a terminal it stops, unless it has `--accept-unconfirmed`.  Where
      it goes on, that very answer counts as "no such command" from then on, and
      no other.  Answers that differ stop the run.  A reset is no answer: it is
      left out when they are compared.
    - Later: a FAIL.
  - **The stick's own error** (medium, hardware, or any error of an earlier
    command): the run stops at once, with a FAIL if it wrote something.  The
    stick isn't asked again, as it says that only once, and its next answer could
    be good with the data lost.

  An answer may take a while.  After YES the run asks for about 2 minutes at
  most, later for about 5; after 3 seconds the screen says what it waits for.

  A stick that says it has a memory and refuses the command would make each flush
  of a filesystem on it an I/O error.  So `bko-store flush` tells the kernel to
  send it none (`queue/write_cache`), until the stick is unplugged.  An SD card in
  a card slot takes no SCSI commands: the kernel flushes it.
- **What is guaranteed.**
  - Where the stick has that command, a backup is marked as checked only after
    the stick said that it has all of it, and all of it was then read back.  The
    README, `backups.txt`, `restorable.json` and the PASS in the log on the stick
    come after that mark.
  - PASS and PARTIAL on the screen say also that the stick then confirmed the
    mark and the rest.  Where it didn't say so at the first try, or can't, what
    was written since the check (the mark, `restorable.json`, the README, the
    log) is read back from the stick as well, and must be the same: a stick that
    was reset may have lost it, and say "done" all the same.  If that can't be
    done (a program holds partition 4, say), it is a FAIL too, and says why.
  - If that last confirmation fails, the screen says FAIL and the exit status is
    1.  The mark and the log's PASS may be on the stick all the same.  They are
    then true of the backup itself, which was confirmed and read back before;
    what was written after it isn't confirmed.
  - Of a stick without the command, one whose unclear answer the person agreed
    to, or an SD card in a slot, the run has only what the kernel reports and
    what it reads back.  That may come from the stick's own memory.
  - Nothing can say what a stick doesn't report, or what it loses later.
- After a run the whole log is also in RAM, in
  `/run/backotter/stick-backup/<stamp>/run.log`.

## Growing the stick

The image is xorriso's hybrid ISO9660 with a hybrid MBR and a GPT whose
backup header sits at the end of the image, not of the stick.

- Partition 4 is ours if its GPT name is `BKOBACKUP`, it holds a btrfs
  labelled `BKOBACKUP`, and that btrfs has `/backotter-backup.json` naming
  this stick's `stick_id` (from BACKOTTER's `stick.json`).  Any other
  partition 4, or any partition after 3, stops it with nothing written.
- **A partition 4 a stopped first run left** (power cut between the GPT and
  the marker) counts as ours to finish if it is named `BKOBACKUP`, starts
  exactly where this run would put it (the first 1 MiB boundary after
  partition 3), and either holds no filesystem signature at all, or is a
  btrfs labelled `BKOBACKUP` with no marker and no files or subvolumes.
  The confirm screen says "was left unfinished by a run that was stopped.  It
  holds nothing".  Anything else stays refused.  The marker is written before the
  `backups` subvolume, so a run stopped later than that is a normal
  later run.
- **Old backups under a rewritten image**: with no partition 4 in the GPT,
  the region where it would start is probed first (`blkid -p` at that
  offset, then a scan of each MiB up to 4 GiB for a btrfs superblock
  magic).  Any filesystem signature there refuses the run, with nothing
  written; if it is a btrfs labelled `BKOBACKUP` the message says the old
  backups are still on the stick and how to mount them read-only.
  `--wipe-old-backups`, named on the confirm screen, is the only way past.
  The probe also finds a btrfs by a superblock mirror alone (64 MiB or
  256 GiB in, its bytenr checked), from 64 MiB before that offset on.
  That is the usual re-flash: the 2026-12-06 image's tail (padding, backup
  GPT) runs 0.19 MiB past partition 4's start, over the first superblock,
  and on the real stick the probe missed it.  The message then says so and
  gives a copy-off that writes nothing to the stick (a read-only mount
  can't work: the kernel reads only the first superblock):
  `mkdir -p DIR && l=$(losetup -r -f --show -o OFFSET /dev/sdX) &&
  btrfs restore -u 1 $l DIR`, DIR on another disk with the old btrfs's used
  bytes free (Q20 runs it; btrfs restore needs DIR to exist).
  `--wipe-old-backups` still formats over it, with `mkfs.btrfs -f`.
- Before the first write: `sgdisk`, `partx`, `mkfs.btrfs` and `btrfs` (and
  the other tools it calls) must all be there.
- Before writing: `sgdisk --backup` of the table and a copy of sector 0, both
  to `/run`; once BACKOTTER is mounted read-write (for `stick_id`) both
  are copied to `backotter/stick-backup/<stamp>/` on it too, and the
  recovery message (`dd` sector 0 back, `sgdisk --load-backup`) points
  there, so they survive a reboot.
- On a stick from an image whose `stick.json` has `stick_id` null (every
  stick, the first time), a new UUID is written there first
  (stick-config.md's own rule for the first write to a stick).
- `sgdisk -e` (backup GPT to the end of the stick), then
  `sgdisk -a 2048 -n 4:0:0 -t 4:8300 -c 4:BKOBACKUP -G` (1 MiB aligned;
  `-G`: new disk and partition GUIDs, so that two sticks written from one
  IMG are told apart from then on: ro-boot.md, "Two sticks").  The old and
  new PARTUUIDs go to `/run/backotter/moved-partuuids` as soon as sgdisk
  has succeeded and sector 0 is checked, before the checks that can stop
  the run, and udev is told.  A firmware boot entry that names the stick's
  EFI partition by its old GUID (one the firmware made when the stick was
  first booted, or one made by hand) is stale from then on: pick the stick
  again in the firmware's boot menu.  BackShot1's `bs1-to-stick` isn't
  affected: it makes a new entry for the stick's EFI partition on every
  run.
- **Sector 0 must come out unchanged**: it is the hybrid MBR that BIOS
  boots through.  sgdisk always rewrites it (it sizes the protective
  0xEE entry to the whole stick and drops xorriso's second, bootable
  entry), so the saved copy always goes back, and the run stops if it
  doesn't read back byte for byte.  INT, TERM and HUP are ignored from the
  save until the read-back, and a pending flag makes the exit handler put
  sector 0 back if the run ends in between anyway.  Then `sgdisk -v`, and
  partitions 1-3 must be exactly as before but for their GUIDs.
- udev usually adds the new partition itself; else `partx -a --nr 4` (the
  stick's other partitions are in use; no re-read of the whole table).
  Wait for the device node, and check the kernel's start and size against
  the GPT's.
- `mkfs.btrfs -L BKOBACKUP -m dup -d single` (metadata twice: a cheap stick
  is the likeliest thing to lose a sector).  No `-f`, so mkfs itself
  refuses a signature the probe missed; only `--wipe-old-backups` adds it.
- Mount `noatime` (no compression: rustic's packs are compressed and
  encrypted already).  Write `/backotter-backup.json` (`stick_id`, `image_id`, created) first,
  then create subvolume `backups`, so read-only btrfs snapshots can be
  added later without moving anything.

## On the new partition

The one layout of backup-store.md (built 2026-12-09; before it, the
`/backups/machines/<install-id>/` folder below):

```
/backotter-backup.json
/restorable.json                          GRUB's flag only: a finished backup is on the stick
/backotter/                               subvolume
/backotter/store.json                     {"format": "backotter-store", "schema": 1, "created": ...}
/backotter/README.txt                     what this is, how to restore by hand
/backotter/machines/<install-id>/repo/      the rustic-bko repository
/backotter/machines/<install-id>/backups.txt  one line per snapshot, checked or unchecked
/backotter/machines/<install-id>/layout.json  moved folders only: the old layout's newest dump (bko-stick-restore's fallback)
/backotter/machines/<install-id>/logs/<UTC stamp>/      run.log, rustic logs, RESULT, layout.json
/backotter/machines/<install-id>/README.txt   hostname, OS, disks, how to restore
/backotter/machines/<install-id>/excluded.txt what the last run left out, if anything
```

Each snapshot is of `/` (`--as-path /`) and carries
`/.bko-holt/system.json` (`--add-file`): the layout dump, keyboard and time
settings, `layouts_since`.  A snapshot is saved tagged `bko-unchecked`; the
tag comes off when its read-back passes (check --read-data, a dump of the
system.json compared byte for byte, and `bko-holt snapshot-layout` reading
it as a restore does).  An old stick's `/backups/machines/<install-id>/`
moves at its next run, after the confirm screen: first the snapshots
README.txt doesn't name as checked are tagged `bko-unchecked` (holt-json.md
open question 46), then a reflink copy to `backotter/machines/.<id>.moving`
(btrfs can't rename between subvolumes), compared by listing, renamed, and
the old folder removed.  `layouts/` is no longer written; a moved folder
keeps its old one.  The tagging fails closed: when `bko-store q46` can't
say which snapshots to tag (it fails, or names something that isn't a
snapshot ID), the run stops before anything moves.  A
`backups/machines/<install-id>/` found beside a moved
`backotter/machines/<install-id>/` (a move that stopped before the removal
finished) is removed only when it is the moved one's old copy: its
repository, if it still has one, has the same `config`, and it holds no
snapshot file and no `logs/` folder the moved one hasn't; the confirm
screen says it will be removed.  Otherwise (an older image's run since the
move, a folder that never held a repository) it is left as it is, and the
run and the confirm screen say why (review of 2026-12-09).

Before partition 4's first mount, any mount of it under `/run/bko-store`
(bko-rescue's look for backups, `bko-store scan`, read-only) is unmounted:
btrfs shares one superblock between a device's mounts, so this run's
read-write mount would make that one writable too.

An installed system's own `/.bko-holt` (B6; approved 2026-12-09 by the
user: keep it exactly when bko-holt load would keep it, so the restore
matches the source).  Load restores a snapshot's `/.bko-holt` only when
the layout has raw volumes (`storage.dm_devices[].raw_volume`,
load/commands.rs `restore`, `has_raw_volumes`), and then all of it but
what it never restores from any snapshot: `system.json`, `luks-headers/`
and the images in `raw/` (with raw partitions, in `rawpart/` too).  Load
tells the backup tool's files from the system's by those paths alone.  So
the backup keeps the system's own `/.bko-holt` exactly then (`bko-store
raw-of` reads the layout as load does), less those paths: the snapshot's
own `system.json` and kept LUKS2 headers go in at them (`--add-file`
refuses a path the backup already has, and merges into a directory it
has, which keeps the system's own folder's metadata), and an image left in
`raw/` would be taken for a raw volume's.  The restore gives back the same
`/.bko-holt` either way.  One path is shared and can't be told apart: a
stacked run adds its own `/.bko-holt/source-open.json`, which load
restores into the system on every stacked run, raw volumes or not (its
`!/.bko-holt` glob leaves out that one path, not what is under it: Q40
rocky10-lvm, 2026-12-09, where D8 caught it); a system's own file of that name
(only a restore of such a backup leaves one) is left out with a WARNING,
and the restore gives back the run's instead.  Otherwise (no raw volumes,
or a `/.bko-holt` that isn't a directory, under which `--add-file` can't
put files) it is left out whole, with a note in the log, as load leaves it
out.  Load's globs (approved 2026-12-10 by the user): always
`!/.bko-holt/source-open.json` (built 2026-12-10, ad7a9fb7: the stacked
run's document no longer comes back), and `!/.bko-holt/**` beside
`!/.bko-holt` when the layout has no raw volumes, so nothing under it
comes back either (built 2026-12-14; holt-json.md, "bko-holt-luks-headers").
Built 2026-12-09 (bko-stick-backup, bko-store `raw-of`; tests:
test_stick_backup_store.py `BkoHoltDir`, `test_raw_of_*`).  The images
themselves go in beside it ("Raw volumes" below).

**The root directory's own metadata** (B1; approved 2026-12-09 by the
user: keep it in system.json at backup time and put it back at restore).
A snapshot of `/` has no node for its root: rustic-bko's archiver gives
the backed-up directory none where `--as-path /` makes it the snapshot's
root (rustic_core archiver.rs), and `restore --target-metadata` leaves a
destination as it is for a whole snapshot (rustic's restore.rs).  Checked
2026-12-09 on czerny with rustic-bko 0.12.0+backotter.7: a directory of
mode 0751 and an old mtime, backed up with `--as-path /` and restored whole
into an empty directory, came back 0775 with the time of the restore;
backed up by its path and restored as `SNAP:PATH`, 0751 and its own mtime.
The old layout's snapshots (`/mnt/bko-src`) keep it as that node, and
their `SNAP:/mnt/bko-src` restore gives it back.

Built 2026-12-09:

- **Backup.**  `bko-store system-json --root "$SRC"`, before the backup
  step, reads the root's own metadata (an lstat, its xattrs, two ioctls on
  a read-only descriptor: no atime moves) into the system.json's layout as
  `snapshot_root`: `schema` 1, `mode` (permission bits), `uid`, `gid`,
  `atime_ns`, `mtime_ns`, `ctime_ns` (recorded only: nothing sets it),
  `xattrs` (each `name` and `hex` value: the SELinux label, POSIX ACLs and
  every other one), `flags` (the inode flags rustic-bko keeps, its
  `INODE_FLAGS`) and `projid`, each `null` where the file system has none.
  The run's log names the mode, owner, xattr count and SELinux label.
- **Restore.**  Both `bko-store layout-of` (bko-stick-restore) and
  `bko-holt snapshot-layout` (bko-rescue, the README) hand load the whole
  layout, `snapshot_root` with it.  Load's restore stage, after the
  archiver (and the shared snapshots, thin volumes and raw partitions) and
  before it lists the atimes for the boot stage to put back, runs `bko-holt
  root-meta TARGET --mode ... --owner ... --atime ... --mtime ... [--xattr
  NAME=HEX]... [--flags 0x...] [--projid N]` (holt/src/load/rootmeta.rs):
  a restricting flag on the target's root taken off for the moment, then
  owner, every xattr (one in `user.`, `trusted.`, `security.` or the POSIX
  ACLs that the source hadn't removed; a file system's own, as ext4's
  `system.data`, left alone), mode after the ACLs, project ID, atime and
  mtime, and the inode flags last as rustic-bko sets them (casefolding only
  warns: a file system changes it only on an empty directory).  Any
  failure fails the step (exit 1), as the archiver's strict exit does; a
  project ID or inode flag the target's file system can't hold (none
  there, or EINVAL, ENOTTY, EOPNOTSUPP) only warns, as the archiver's
  Unsupported does, and a flag set refused that way is tried one flag at
  a time (review fix, 2026-12-10).  A
  rerun (Go on, Try again) does the same.  Not for a snapshot named
  `ID:PATH` (the old layout's: its root has its node; a note instead), nor
  on a system that isn't Linux (a note); without `--repo` the plan's note
  gives the command to run by hand.  A `snapshot_root` this bko-holt can't
  read (another schema, a bad value) refuses the plan.
- **Review answers** (approved 2026-12-10 by the user; both built
  2026-12-14):
  - *btrfs compression on `/`.*  The source's `btrfs.compression` is put
    back with the other xattrs (step 3), but setting the inode flags last
    (step 7) can change it again: on btrfs the compression flags and the
    property are one setting.  So step 7 becomes three: the inode flags
    without the restricting bits (immutable, append-only), then
    `btrfs.compression` set again to the source's value, then immutable
    and append-only last through `FS_IOC_FSSETXATTR`, which keeps the
    other flags and the property (`FS_IOC_SETFLAGS` where the file
    system refuses it as unsupported).  Built 2026-12-14 (rootmeta.rs
    `apply`, steps 7a-7c; the property set again only where step 3 set
    it and 7a ran; tests pin the order of the calls).
  - *A snapshot named `ID:/`* counts as a whole-snapshot ID: its root has
    no node either, so root-meta runs for it as for a bare ID.  Built
    2026-12-14 (rootmeta.rs `whole_snapshot`, used by `root_meta_cmds`
    and `root_meta_by_hand_note`); `ID:PATH` with any other path keeps
    the note.
- **Check.**  bko-stick-restore, right after `--through restore`, runs
  `bko-store root-compare LAYOUT TARGET` beside D8's compare: mode, owner,
  mtime, xattrs, flags and project ID against `snapshot_root` (not the
  atime, which reads of `/` move until the boot stage puts it back); a
  difference fails the restore's check (exit 3).  A stick whose bko-holt
  has no `root-meta` (an older image's) gets a WARNING before the confirm
  screen, and that check then fails.
- **Tests.**  holt: load/rootmeta.rs (the layout's form and the command
  line, refusals, the order of the calls on a fake, an immutable root,
  file systems without flags or project IDs, the plan's step between the
  archiver and the atimes, the old layout's note, the by-hand note, and a
  fake archiver's restore into a real directory followed by `root-meta`).
  test_stick_backup_store.py: `--root`'s record, `layout-of` carrying it,
  `root-compare`, and the scripts' order.  stick-backup-qemu.py Q40 (each
  ROUNDTRIP guest; rocky10-lvm and fedora44 run SELinux enforcing): the
  source's `/` recorded in boot A (`bko-store root-meta`, the disks opened
  read-only), the restored `/` in boot B once the restore passed, before
  anything boots it, and every field (mode, owner, atime, mtime, xattrs
  with the label, flags, project ID) must match; and the restore's own
  root-compare line must say it matches.  testvm/compare/fsmeta.py already
  records and compares `/` (its `.` entry) for every other round trip.
- **First run, 2026-12-09 (cinqcent, image 20261209.f5c0310 with a
  bko-holt built from ede14329 via `--holt`, Q40 rocky10-lvm alone):**
  the source's `/` 0555 root:root `system_u:object_r:root_t:s0`; the
  restore's root-compare said "is the backup's" (mode, owner, mtime, the
  SELinux label, flags, project ID).  Q40 still failed, not on the root:
  D8 found `/.bko-holt` and `/.bko-holt/source-open.json` restored (load
  leaves out `/.bko-holt` by its own path only, so a stacked run's
  source-open.json comes back: a load change, approved 2026-12-10 by the
  user and built 2026-12-10, ad7a9fb7, B6 above), so
  boot B's own record of `/` didn't run.  On the way it found two bugs,
  fixed: stacked_disks' `lsblk -lnro` (util-linux 2.41 refuses it, so every
  stacked disk was refused, 5ae226f1) and the read-back's `--password-file`
  in /run (261affd5).  Logs: cinqcent /bkoscratch/rootmeta-20261209.
- **Not kept:** ZFS's DOS attributes on the root (fsmeta's `dosflags`,
  ZFS only), which rustic-bko keeps for other nodes; seldom set on a Linux
  root.  A ZFS round trip (ubuntu26-zfs in Q40) whose fsmeta shows one is
  the reason to add them.

Until partition 4 is mounted read-write the log is in RAM only
(`/run/backotter/stick-backup/<stamp>`), so a refused run writes nothing;
from then on it is in `logs/<stamp>/`, with copies of both scripts
(`bko-stick-backup`, `bko-stick-lib`) and the boot's journal minus sudo's
lines.

`<install-id>` is the installed system's `/var/lib/backotter/install-id`
(stick-config.md: not `/etc/machine-id`, which VM clones share).  A machine
that never ran BackOtter has none, and this command writes nothing to the
internal disks, so there the folder is `root-<root filesystem UUID>`, which
the next run finds again.  Several machines can share one stick.  BACKOTTER is
untouched in v1: writing `machines/<install-id>/system.json` for bko-rescue
needs the backup tool's system.json writer (`bko-holt`'s `stick_write`
exists as a library function, no command yet), so restoring from the stick
goes through `bko-holt load` directly, as in `bko-realworld-1a`.
README.txt's command adds `--only-disk <disk>` for each internal disk when
the stick's bko-holt load takes it (layload.md; bko-holt from 2026-12-05 on,
so not before the next image round), and then load writes to no other disk,
the stick included.  bko-realworld-1a's load gets the same, gated the same
way (`holt_has_only_disk` in bko-stick-lib).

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
   /, and each /home/<user>, each resolved to its real path inside the
   installed system first (a /home that is a symlink, relative or not, is
   measured and left out where it points), then de-duplicated.  The
   folders the system can't boot without are never offered, mount points
   included (/bin, /boot*, /efi, /etc, /lib*, /sbin, /usr, and the
   pseudo-filesystems /dev, /proc, /run, /sys; /lost+found), nor a path with
   a comma (a tag can't hold it).  If it doesn't fit, each candidate that
   frees enough on its own (by the same estimate as step 3 of "Order of
   work", first run or later) goes in a list, smallest first, with its
   size; then "Try anyway" (the estimate ignores compression and dedup; a
   backup that runs out leaves the repository consistent and never touches
   the internal disks) and "Stop".  If no one candidate is enough, it says
   so and lists the nine largest.  The list comes before the confirm screen,
   and again until what is left fits.  It has no default: Enter alone, as
   anything else that isn't a number of it, stops the run.  Picking one
   starts nothing: the confirm screen shows it, and asks for `YES`.  Without
   a terminal, a run that doesn't fit
   and has no `--exclude` is refused, the message naming the folders that
   would make it fit.
3. **`--exclude PATH`** (repeatable, a path in the installed system) for
   scripted runs and tests; it must be one of the same candidates, so the
   never-offered folders are refused here too.  If the
   rest still doesn't fit, the same list (or refusal) follows.
4. **What leaving out means**: the folder's contents go, the folder itself
   stays, with its owner, mode and times; for /home, each /home/<user>
   folder stays too (empty), so the users' logins still work after a
   restore.  rustic-bko globs anchored at the backed-up tree:
   `--glob '!/mnt/bko-src/home/*/*'` for /home, `--glob '!/mnt/bko-src/P/*'`
   for any other P (glob characters in P escaped).  A relative glob
   (`!home/*/*`) matches nothing when the source is an absolute path.
5. **Recorded loudly**: a snapshot tag `excluded:<path>`, and `chosen:<path>` (blanks, commas and
   backslashes in it as fstab writes them, `\040`, `\054`, `\134`, since
   rustic-bko and bko-stick-restore split tags there), a PARTIAL
   paragraph at the top of the machine's README.txt, `excluded.txt` beside
   it, lines in run.log, and the result: PARTIAL, exit 3, with `what is in
   <path> (<size>): you left it out`.  A later run on a terminal names the earlier exclusion and asks,
   before the question of room and the confirm screen (1. leave it out
   again, 2. save everything, 3. stop; no default); without a terminal only
   `--exclude` leaves anything out, and the run says the last one left
   something out.

## As built (2026-12-05)

Where the code differs from the first draft above, the text has been
updated; in short:

- `stick_id` is written to BACKOTTER's `stick.json` on a stick's first run
  (it is null in every image), so BACKOTTER is not untouched.
- sgdisk always rewrites sector 0; it always goes back from the saved copy.
- The password is asked (and an old repository opened) before the confirm
  screen, so every refusal, a wrong password included, comes before a write.
- Review fixes (2026-12-05, second round): the shared lock and
  own-mounts-only unmount; every ext3/4 checked for a dirty journal; /efi
  and mount points in the never-offer filter, symlinks resolved; the
  old-backups probe and `--wipe-old-backups`, no `mkfs -f`; the later-run
  estimate and `--try-anyway`; sector 0's signal block and pending
  restore; the dump before the confirm screen; half-made partition 4
  finished; the saved GPT and sector 0 on BACKOTTER; tool check before the
  first write.  `BKO_STICK_BACKUP_TEST_STOP=after-partition` (tests only)
  stops a run right after partition 4 is added, for Q11.
- **Was open, in the image, not this command; fixed by
  docs/design/ro-boot.md (approved 2026-12-05)**: casper's initramfs
  mounted every partition read-only while it looked for the live medium,
  and the kernel replays a dirty ext3/4 journal even on a read-only mount
  (Q13's first run: "recovery required on readonly filesystem ...
  recovery complete" at 2.4 s).  So a machine that crashed had its
  journals replayed, a write to the internal disks, by the boot itself,
  before `refuse_dirty` could see them.  Now the initrd probe-mounts only
  ISO 9660, and Q13 dirties the data ext4's journal before the stick
  boots (the seed boot's `xfs_io -x -c 'shutdown -f'`), checks the boot
  left it dirty, and checks nothing wrote the data disk at all.
- **Two sticks (2026-12-05, found on real hardware):** with two BackOtter
  sticks plugged in, the system could come up from the other stick than the
  one the firmware booted, so this command would have grown the wrong one.
  The image now boots from, and mounts at /cdrom, the stick it was loaded
  from (docs/design/ro-boot.md, "Two sticks"), and `find_stick`
  (bko-stick-lib, shared with `bko-realworld-1a`) refuses before any
  write, naming what to unplug, when the boot's `live-media=` isn't
  /cdrom's partition, when an identical copy of the stick is plugged in,
  or, with no `live-media=` (an older image), when any other BackOtter
  stick is.  The first run gives the stick its own GUIDs (`sgdisk -G`), so
  two sticks written from one IMG are refused only until one of them has
  had its first run.  A refusal stands for the rest of the boot
  (`/run/backotter/refused-two-sticks`): unplugging one of the sticks
  doesn't change which one the system came up from.  Q16-Q19 and Q1-Q3 PASS on Chopin 2026-12-05 (runs
  20261205-224031, -224855, -225255), and Q10 (-225635); Q16, Q18 and
  Q19 again, with the refusal that stands and the wider Q19, in run
  20261205-233217.
- No unit test against `testvm/rescue/fake-bin`: the refusals are tested
  for real in QEMU (Q6-Q8, Q38), which fake commands for lsblk, sfdisk, sgdisk,
  blkid and mount would only imitate.
- The rehearsal's stick is a sparse qcow2 (an overlay per case), and its
  guest is `ubuntu26-uefi` (ext4 root, vfat ESP, swap): no plain guest with
  an XFS /srv exists.

## Stacked disks (2026-12-09, stick-stacks.md S4)

Built on the Mac 2026-12-09; run in QEMU on two farm hosts 2026-12-10 to
2026-12-15 (stick-stacks.md, "Finish (20261214og1)", has the results).

- **Which path.** Disks holding LUKS, LVM, md RAID, btrfs or ZFS
  (`stacked_disks`, from lsblk's FSTYPEs) go through `bko-holt source
  open` (`open_source` in bko-stick-lib); plain partitions keep v1's path
  exactly (`refuse_unhandled`, `find_roots`, `mount_installed`,
  `refuse_unmounted`).  An image whose bko-holt has no `source open` stops
  with "write a newer image to the stick".
- **Opening.** `bko-holt source open --altroot /mnt/bko-src --disk
  /dev/D... [--key-file NAME=FILE]... --json`.  The tree it mounts, D9's
  filesystems included, is what is backed up.  Its document goes into the
  snapshot at `/.bko-holt/source-open.json`, and into the run's log dir
  with `source-close.json` and its log.
- **Passphrases.** A LUKS volume or ZFS encryption root no key file opens
  (`no_key`) is asked for: on a VT after the US-keyboard note, never
  echoed, three tries a volume.  Each answer goes to a file in
  `$WORK/keys` (RAM, mode 600, no final newline), named for its volume,
  and is passed only by path; a refused open closes what it opened, so
  each try is a new open.  bko-holt tries the file typed last first on the
  next volume, so one passphrase used everywhere is typed once.  Ubuntu's
  ZFS keystore (a LUKS zvol) is asked for as any LUKS volume is, and the
  pool's key comes from it.  `--key-file NAME=FILE`
  (FILE in RAM) gives them for test benches.  `$WORK/keys` is removed on
  every exit.
- **Refusals** in the plain path's words (`source_refusal`): a journal or log that
  needs replaying (D3: ext3/4, XFS, btrfs), a volume only a TPM2, FIDO2,
  PKCS#11 or clevis key opens (D5), an array that won't start without
  `--force`, a filesystem nothing mounts, two installed systems or none,
  an fstab, crypttab or mdadm.conf that can't be read, three wrong
  passphrases.
- **LUKS2 headers (D4).** `dump --keep-luks-header all --luks-header-dir
  $WORK/luks-headers`; each header is added to the main snapshot at
  `/.bko-holt/luks-headers/FILE` (`--add-file`, as system.json is) and read
  back byte for byte.  The Holt phase suggested a second snapshot; one
  snapshot is simpler, and `bko-holt luks-headers --snapshot` reads the
  main one.  README.txt gives the by-hand commands.
- **Degraded (D2).** A degraded md array or ZFS pool is backed up as it
  is, with a warning before the backup and after the result, the snapshot
  tagged `degraded:NAME`, which RESULT, README.txt and restorable.json's
  `degraded` repeat.
- **PARTIAL: anything it lacks (2027-01, the user).** PASS says "complete".
  So whatever a checked backup lacks makes it `RESULT: PARTIAL`, exit 3, and
  the result screen names each thing on a line of its own: what couldn't be
  read, what a restore will refuse or ask about, a file system that isn't
  open here, a ZFS volume or another boot environment (below), and what the person left out: a folder, a
  volume or `--leave-empty`.  Those say "you left it out": a choice, no
  damage.  After a PARTIAL, Enter on the console opens the menu instead of powering the PC
  off, and `--poweroff` doesn't.  The backup is kept, listed and restored as
  any other.  Before, a folder left out, `--leave-empty` and a file system
  not open ended PASS, exit 0; a backup made then stays what it was: its
  tags are the same.
- **A ZFS volume's content** (a virtual machine's disk, say) is in no backup:
  a restore makes the volume again, empty.  Since 2027-01-02 (the user; both
  sticks) that is a lack: the confirm screen and the result name each one with
  its size, and the run ends PARTIAL, exit 3.  RESULT, README.txt and
  backups.txt name it too, and the snapshot is tagged `excluded:POOL/NAME`,
  with no second tag, so bko-rescue and bko-stick-restore say that it was left
  out and comes back empty, and not that the person chose it.  What fstab
  mounts from it (nofail or noauto: any other line on a volume still stops the
  run) is said on its line.  Ubuntu's keystore is opened, so it is none.  Nor
  is a volume for swap: it stays under "Never saved, and that is no fault".
  FreeBSD tells one by the property `org.freebsd:swap`.  Linux has no such
  mark, so `bko-holt source open` looks at what is on the volume: a swap area
  and nothing else known is swap, in use or not, as with a partition or a
  logical volume.  A hibernated system is swap if fstab swaps on the volume.
  Encrypted swap shows no swap area, so a volume that fstab swaps on through
  `/dev/mapper` is swap too if nothing known, or only LUKS, is on it.
  Anything less sure counts as a lack: a volume that can't be read, all or in
  part, one that holds something unknown though fstab names the volume itself,
  a partition table, or a swap area that doesn't fit the volume.
- **Another boot environment whose files aren't saved** is a lack too, since
  2027-01-02 (the user; the FreeBSD stick saves only the one that the PC
  starts, and says so).  The Linux stick saves the other ZFS boot environments
  that the boot menu offers (stick-stacks.md, F6), and one that is saved is no
  lack.  `bko-holt source open` lists the others, and each makes the run
  PARTIAL:
  - its key, or that of a dataset in it, isn't loaded;
  - it won't mount, or its name or mount point can't be written in the state
    file;
  - `org.zfsbootmenu:active=off` hides it from the boot menu;
  - it lies beside the installed system's in the pool's `ROOT`, but nothing
    marks it as one that can be started (`mountpoint=legacy`, or TrueNAS's
    next one);
  - it is ABRoot's other root (Vanilla OS);
  - the installed system has no `/run` to keep them in, or its own
    `/run/bko-be`: then none of them is saved.

  In one that is saved, each dataset whose files aren't saved is a lack by
  itself: one that no mount point leads to, or that another covers.  A dataset
  that holds no files is none (the stick looks into it, read-only); one that
  can't be looked into is.  The confirm screen and the result name each with
  its size and why.  RESULT, README.txt and backups.txt name it, and the
  snapshot is tagged `excluded:NAME`, alone, as for a volume.  A restore makes
  it again, empty: bko-holt load makes every dataset and ABRoot's root of the
  layout.
- **A ZFS dataset that the PC doesn't mount at its start** is a lack too, since
  2027-01-02, as on the FreeBSD stick, unless it is known to hold no files.
  That is one with `canmount=off` or `noauto`, with `mountpoint=none`, or with
  `mountpoint=legacy` and no line in fstab (Docker or a script may mount it).
  The stick looks into each, read-only.  One without files is no fault: most
  ZFS PCs have a few that only hold others (`rpool/ROOT`).  Empty folders are no
  files: one stays behind where another dataset was mounted.  A symbolic link or
  a device counts as a file.  One with files is a lack, and so is one that can't
  be looked into: its key isn't loaded, it won't mount, or a folder in it can't
  be read.  It is named and tagged as a boot environment is, and a restore
  makes it again, empty.
- **A disk or partition of a ZFS pool that isn't opened** is a lack: its ZFS
  label can't be read, or `zpool import` doesn't list its pool.  It is tagged
  `excluded:/dev/NAME`.  A restore doesn't make that pool again, and may refuse
  until you accept that.  A pool that was destroyed is no fault, and neither is
  a spare or a cache disk.
- **A ZFS dataset that fstab mounts something over** is a lack as well, since
  2027-01-02, if it may hold files.  Its mount point is then on the file system
  below only, so the PC shows none of them.  The words are "this PC mounts
  FOLDER over it"; the rest is as for the datasets above.  Open: if FOLDER is on
  another disk partition (`/boot/efi`, say), a restore makes the dataset again,
  empty, and also leaves the empty folder that it mounted it at on that
  partition.  The check after the restore finds a folder that the backup doesn't
  have, so the restore ends in FAIL, with the system restored.
- **A btrfs subvolume that the PC doesn't mount** is a lack too, since
  2027-01-02, unless it shows inside one that is mounted (then it is backed up)
  or is known to hold no files.  If another mount hides it there (an old
  subvolume at `@/home`, say, with `@home` mounted at `/home`), it is a lack too,
  in the words "this PC mounts /home over it".  The stick looks into each,
  read-only.  A subvolume
  in it counts as one of its own, so one that only holds others is no fault.  It
  is tagged `excluded:PATH`, its path in the file system with no slash before
  it, and a restore makes it again, empty.  Snapshots are no fault.  A subvolume
  counts as a snapshot if it lies where Timeshift, snapper or Nobara's updater
  keep theirs, whatever it holds.  That includes the old system that Timeshift
  puts there after a rollback, and the subvolumes inside it (Docker's layers,
  say).  It also counts as one if it is read-only and btrfs knows what it was
  made from, but not if `btrfs receive` made it: another PC's backup, sent here,
  is read-only and has a parent too.  One that was made from another and can be
  written to may be a system put back from a snapshot, so that one counts as a
  lack.  openSUSE Leap and Tumbleweed have
  one such subvolume after every installation: `@`, in which the installer
  leaves `etc/snapper/configs/root`, snapper's settings for `/`.  Nothing reads
  that file: the running system is in a subvolume inside `@` and has its own
  copy.  So it is no fault (the user, 2027-01-02), or every backup of such a PC
  would be PARTIAL.  The exception holds only if the system's root lies inside
  the subvolume, a regular file at that path is all that the subvolume holds
  beside folders and other subvolumes, and the system's root has a regular file
  at that path too.  One more file, a link in its place, no copy in the running
  system or a folder that can't be read makes the backup PARTIAL.  The contents
  of the two files aren't compared, and a restore makes `@` again without that
  file.  The confirm screen lists the subvolume as no fault and names the file.
  The stick doesn't look at files beside the subvolumes, in the top level itself.
- **An LVM volume that LVM doesn't start by itself** ("activation skip", as
  thin snapshots have it) was never passed over: the run asks whether to leave
  it out, and stops where no one answers (see "A volume that can't be stored").
  Left out, the backup is PARTIAL.  That is so for a snapshot too, as a restore
  makes it again and refuses to do so empty without being told.
- **The volumes, or the boot environments, can't be listed** (`zfs list`
  fails): some that aren't saved may be there, so the run ends PARTIAL since
  2027-01-02.  It says which pools, and why.  The snapshot is tagged
  `unlisted:volumes` or `unlisted:boot-environments`, since there is no name
  to give.
- **PARTIAL (D2).** When rustic-bko leaves files out (exit 3 under
  RUSTIC_STRICT_EXIT; only on stacked disks: a plain run still stops), the
  run lists them (`unreadable.txt` in its log dir, the first 20 on the
  result screen), tags the snapshot `partial:N` before the check tag comes
  off, writes restorable.json with `partial`, and ends `RESULT: PARTIAL`,
  exit 3, the backup kept and checked.  The console shows its failure
  screen for exit 3.
- **What the dump warns of (2026-12-22, the user: option A with all its
  defaults).** `bko-holt dump` prints each warning on standard error after
  the layout ("bko-holt dump: warning: ..."), still with exit 0.  Those that
  say load refuses the dump (`Sys::warn_refused`) are also in the layout's
  `restore_refused`, `{"text", "accept"}`: `accept` is the load option that
  answers the refusal, or null; the key is there only with such warnings.
  Among them, whatever of the system's ZFS the dump couldn't learn and load
  then refuses (2026-12-24): a `zpool` or `zfs` that fails or hangs with ZFS
  mounted or pools imported (`storage.zfs.tools.error`, or a pool without its
  vdev tree), an encrypted clone outside its encryption root, and any pool
  whose labels are on the disks but that isn't imported, exported and
  destroyed ones too: the warning says to import it, or to leave its disks
  out (`--exclude-disk`) or clear its labels.  So too an imported pool on an
  LV the dump takes as a raw volume, a thin snapshot or the origin of one
  (load/rawvol.rs `dump_warnings`), and, on FreeBSD with `--only-disk` or
  `--exclude-disk`, one with a device on a disk left out (other/freebsd.rs
  `warn_split_pools`).  Also a filesystem bigger than
  its device (not what a thin pool's own devices show, a thin LV's), and an
  XFS whose internal log or geometry mkfs.xfs won't make (load/sizes.rs, one
  check for the dump and load).
  `bko-store warnings LAYOUT` sorts them: `refused`, `ask` (the restore
  needs a decision: it asks about `--leave-out-disk`, and stops, naming the
  option, without `--accept-empty` or `--accept-luks-defaults`),
  `warning`, `kept` (advice to keep the LUKS2 header files, which the backup
  does: log only).  The confirm screen shows what a restore will
  refuse and ask about, and the first eight of the rest, `--dry-run`'s too;
  the log has all.  With a `refused` or an `ask` the backup still runs,
  since its files are worth having, and ends `RESULT: PARTIAL`, exit 3, its
  snapshot checked and tagged `restore-refused` or `restore-asks`, which
  RESULT, README.txt and restorable.json (`restore`: `refused` or `asks`)
  say too, and the restore's list.  `partial:N` still counts unreadable
  paths only.  What load refuses without any warning in the dump isn't found
  here: a trial plan at backup time is for later (the user, 02.6).
- **Closing.** `bko-holt source close --json` at the finishing step and in
  the EXIT trap (whatever stopped the run, after a refused open too); a
  close that fails says so and asks for a reboot of the stick.
- The machine's folder: by install-id as before, else `root-UUID` of the
  root filesystem (a ZFS root: its dataset's GUID).
- **md arrays (E1, 2026-12-10).** Each array `source open` assembles is
  built from throwaway dm snapshots of its members, so md's bitmap writes
  go to a COW file in RAM and the members are never written.
- **ESP copies (E2, 2026-12-10).** ESPs the installed system doesn't mount
  (a RAID's copies on the other disks) are mounted read-only on the stick
  and backed up as `/run/bko-esp/<PARTUUID>`, merged into the snapshot.
  Copies that share a PARTUUID (cloned disks) go by their volume IDs, else
  their kernel names.

## Raw volumes (2026-12-22)

The dump marks what it recognised nothing on: an LVM volume
(`raw_volume`: a virtual machine's disk, Nobara's reserve) or a GPT
partition (`raw_partition`: GNOME OS's and ZimaOS's slots).  Only an image
brings one back, and load refuses a backup without it.  Until this the stick
left them out and still ended "the backup is checked" (audit
2026-12-22, issue 01).  Built, with unit tests
(test_stick_raw_volumes.py); no stick has run it yet (Q43, Q44).

- **Stored whole.**  After the tree, each device is read once, straight into
  the repository (`bko-store raw-read DEV | rustic-bko backup - --force
  --stdin-filename /.bko-holt/raw/VG/LV.img`; a partition's is
  `/.bko-holt/rawpart/PARTUUID.img`), a snapshot of its own labelled
  `bko-raw`; one more has the volumes' `.sha256` files.  All are then merged
  with the tree's into the run's one snapshot.  `--force`: without it a
  stopped run's empty image would be the next one's parent, and be taken for
  unchanged.  The reader's exit status counts before the archiver's, which
  takes a dead reader's end for the image's.
- **Checked** before `bko-unchecked` goes: `raw-check` looks for each image,
  its size and its checksum file, as load's plan will.  A raw partition's
  SHA-256 must be the dump's.
- **A volume that can't be stored** (LVM doesn't start it, or nothing could
  read it) stops the run before the first write, unless the person leaves it
  out by its name: `y` on a terminal, `--leave-out VG/LV` without one.  A read
  error halfway fails the run and names that option; what is stored already is
  used again.  A raw partition can't be left out.
- **Left out** means PARTIAL, exit 3: the volume is named at the end, in
  RESULT, README.txt and backups.txt, and the snapshot is tagged
  `excluded:VG/LV`.  bko-stick-restore finds each volume the backup hasn't in
  load's plan (`raw_image_missing`, `lv_unread`), says it comes back EMPTY and
  asks y before ERASE, apart from the y for a `--accept-empty` given to it, so
  that a script's answer isn't taken for one it never gave; so an older "checked" backup without them can be
  restored too.  Not one whose layout has something on such a raw volume that
  load would make (a LUKS container, say): load's plan refuses that, names no
  volume to ask about, and says to dump and back up again (qubes.md).
- **In use:** a raw volume with something of the installed system open on it (a
  holder in /sys, a btrfs, bcachefs or ZFS pool) always stops the run: its
  image, written back, would damage that.
- **A file system the layout lists that isn't open on the stick** doesn't stop
  the run: the confirm screen and the result name it ("it isn't open here"),
  and the run ends PARTIAL, exit 3 (until 2027-01 exit 0).  The snapshot is tagged `excluded:<path>` too, written
  as a folder's is, so bko-rescue marks it incomplete and asks before it uses it.
- **Room:** the images count in the estimate, a thin volume by what is in it
  (`mapped_bytes`).  `raw-stored.tsv` in the machine's folder says what earlier
  runs stored, so a later run counts only what is new.  The menu of "Leaving a
  folder out" offers volumes too.
- **Leftovers:** a run that stops before the merge removes its own `bko-raw`
  snapshots (`forget`, never `prune`), and the next run any it couldn't.
- **The restored system** gets two empty folders the source didn't have,
  `/.bko-holt` and `/.bko-holt/raw`; the compare after a restore expects them,
  and their absence too (the volumes were on a disk left out).
- **Snapshots of a volume that comes back empty** share nothing with it any
  more and are written whole; load refuses the plan when the thin pool can't
  hold that (qubes.md).

An LV of another type (RAID, say) needs no question here: `source open` stops
the run at one, active or not, before anything is dumped.  Swap with a new random
key at each start is stored whole like the rest (the confirm screen says
`--leave-out` loses nothing).

## deepin 25 (2026-12-14)

deepin 25's root partition has no os-release: `/usr` and `/etc` are layers
on it and on a second filesystem, `/persistent` (deepin.md).  Since
`85841928`, `find_roots` tells such a root by its fstab, its deployments and
`/persistent` (`DEEPIN_ROOTS`), and `bko-stick-backup` opens it with
`bko-holt source open` even on plain partitions; the hostname, os-release and
install-id are read through the layers.  `bko-stick-restore` names the deepin
on a disk it is about to erase the same way, without `source open`: it mounts
`/persistent`'s filesystem, looked for on that disk only, read-only and
through a read-only loop device, and works the default deployment's layers
out itself (`deepin_view`).  Anything missing or damaged there gives "deepin
(version unreadable)", never a failed restore; an encrypted deepin shows as
any locked LUKS partition does.  `bko-realworld-1a` still doesn't take a
deepin, which would need `source open` and its close around the test's own
mounts and wipe; it now says so instead of "no installed system".  The loop
device is there because ext4's orphan cleanup writes to an uncleanly stopped
filesystem even under `ro,noload` (seen 2026-12-14 on a test image); the first
look at each partition, the same for every system, still mounts it that way.
No stick has been booted with any of this.

## Tests

### Q: QEMU rehearsal on the farm (via `testvm/pick-host`)

The stick is a 256 GiB sparse raw file holding the shipped image, attached
as a USB disk; the machine is a plain-partition guest (ext4 root, XFS
`/srv`, vfat ESP, swap).  `--password-file` in RAM.

| # | Case | Pass means |
|---|------|------------|
| Q1 | First run, UEFI | partition 4 made, backup + `check --read-data` exit 0, PASS |
| Q2 | Boot the grown stick again, UEFI and BIOS | both reach the stick's shell (the grow didn't break booting) |
| Q3 | Second run | same repository, second snapshot, check exit 0 |
| Q4 | Restore from partition 4 with `bko-holt load --erase`, boot the guest | guest boots, compare finds 0 unexpected differences |
| Q5 | The LUKS guest (`ubuntu26-luks`, LVM on LUKS), its passphrase typed at the prompt (stdin piped from its file in the stick's RAM) | PASS; every disk hashes the same in the stick before and after, its overlay empty; nothing left open, the disks read-write again; no passphrase in the output, the stick's logs or RAM files; the LUKS2 header in the snapshot, the disk's byte for byte (since 2026-12-09: stacked disks are backed up, stick-stacks.md; until then Q5 was a refusal) |
| Q6 | Image on a 4 GiB stick | "this stick is too small for backups", nothing written |
| Q7 | Foreign partition 4 already on the stick | refused, nothing written |
| Q8 | Wrong password on a later run | refused before any backup |
| Q9 | Stick pulled mid-backup, rerun | repository checks clean, the rerun completes |
| Q11 | A first run stopped after adding partition 4 (test hook), then rerun | the rerun names "finish the partition a stopped run left" and passes |
| Q12 | A used stick (Q1's) with the image written over its first sectors | refused, nothing written, the old backups named; with `--wipe-old-backups` PASS |
| Q13 | A non-root ext4 in fstab with its journal dirty before the stick boots (the seed boot's `shutdown -f`, then a clean poweroff) | the boot replays nothing (`needs_recovery` still set, no "recovery required" in dmesg or on the console); refused, naming it; stick and disks byte-identical, the data disk's overlay empty |
| Q14 | A second `--dry-run` while a run is going | refused for the lock; the first run still passes |
| Q15 | A later run where the system uses more than half the btrfs's free space | passes without the menu (the later-run estimate) |
| Q16 | An identical copy of the stick plugged in too (ahead of it on the USB bus); then the stick that isn't /cdrom unplugged (deleted from Linux's view) | refused ("an identical copy of this stick is plugged in"), and refused again after the unplug ("an earlier run in this boot stopped"); both sticks and the disk hold no writes |
| Q17 | A stick of an image from before the two-stick fix (no `live-media=`) booted, with a current stick plugged in | refused ("another BackOtter stick is plugged in"); nothing written anywhere |
| Q18 | A stick of another build plugged in too | a boot faked to name the other stick's partition (a bind mount over /proc/cmdline) is refused; then a run passes; partition 4 only on the booted stick, the other's overlay holds no writes |
| Q19 | Two sticks of one image: S grown by a first run alone, T not; S booted beside the ungrown T, T booted beside S, then S beside the grown T | S's first run gives its partition 1 a new PARTUUID, and a later run in that boot isn't refused; S's runs pass on S (two snapshots) and T's passes (no refusal: the GUIDs differ); each time /cdrom is the booted stick, `live-media=` names its partition 1's PARTUUID, and the other holds no writes |
| Q20 | A used stick with the image written over it again, its tail over the old partition 4's first superblock (zeros added up to it if the image's tail stops short) | refused, nothing written, naming the superblock's mirror; the printed copy-off command copies the repository to another disk, where `check --read-data` passes; with `--wipe-old-backups` PASS |
| Q21 | The GRUB entry "Back up this PC to this stick (serial console)" (picked through stick-backup-boot.md's `bko_entry` hook), a first run, everything typed on the serial console | the console starts the run at boot; password twice, `YES`, PASS, and Enter on the result screen powers the VM off; Q1's checks; exactly one run (one log dir in RAM, one on partition 4) though tty1 ran the console too, which says "The backup is running on ttyS0."; a restore from a rescue-entry boot, compared and booted |
| Q22 | Q21's stick from the rescue entry (serial console), menu item 5 | no run at boot, the menu `[1-6]` (the stick holds Q21's backup: item 6 too); item 5's run PASSes and adds a snapshot; `m` returns to the menu; a `--dry-run` with tty3 as its terminal shows the keyboard note right before the password prompt (read from `/dev/vcs3`), and no run on ttyS0 shows it (Q21, Q22, Q24) |
| Q23 | An 8 GiB stick from the backup entry | "It may not fit" at boot, and the list of what to leave out, before the password; the test picks Stop ("you chose to stop"); the failure's result screen, Enter shows the menu; nothing written (overlays) |
| Q24 | `no` at the confirm screen of the run at boot | "YES wasn't typed", Enter shows the menu (`[1-5]`, no item 6: no backup on the stick); `^D` there ends the console and systemd restarts its getty: the menu again, no second run (one log dir); nothing written |
| Q32 | The restore offered only with a backup (stick-restore-boot.md): GRUB's menu read off the serial console under OVMF and SeaBIOS (`graphics=off`), and the console's menu; a 32 GiB stick fresh, after a first run's PASS, after a first run killed in its backup step, and with restorable.json and README.txt's checked snapshot deleted | fresh: no restore entry, no item 6, `[1-5]` (both firmwares); after the PASS: both entries, item 6, `[1-6]` (both firmwares); half-made: none, and `bko-stick-restore` refuses ("This stick holds no backups"); deleted: item 6 but no entries, and a dry run says the newest backup's check can't be confirmed |
| Q25 | The GRUB entry "Restore this PC from this stick (serial console)" onto a blank disk with the guest's serial, typed on the serial console | started at boot, the backup named, found by serial without a list; password, `ERASE`, PASS; D8's compare and Q4's (taken while the restore is stopped at its D8 step) find 0 unexpected differences; partition 4's sha256 unchanged, the stick's overlay empty; one run though tty1 ran the console ("The restore is running on ttyS0."); the stick unplugged (QMP `device_del`), Enter reboots by sysrq, and the same VM boots the restored guest |
| Q26 | Menu item 6 from the rescue entry, over the guest's own disk | `[1-6]`; two wrong passwords asked again, then the right one; the confirm screen names the OS on the disk; `no`: "Nothing was changed", Enter shows the menu; `^D`'s getty restart starts no run; the disk's sha256 unchanged, both overlays empty |
| Q27 | A second guest (its own install-id and hostname, disk serial BKOSECOND) backed up to the same stick | each guest's restore finds its own folder by its disk's serial, without a list; the restored systems are the right ones |
| Q28 | A larger replacement disk of another serial | the list of the stick's backups, the target disk asked for, "This backup was made on another disk"; load with `--map` and `--fit-largest`; PASS; it boots, its largest partition grown |
| Q29 | A second snapshot (a marker file added), then `o` picks the older | PASS; RESULT names the older snapshot; the marker isn't in the restored tree |
| Q30 | Refusals: an identical copy of the stick plugged in; a stick with no partition 4; a 2 GiB target; three wrong passwords | each refused, exit 1, "Nothing was changed", no shell error; every overlay empty |
| Q31 | A backup with `--exclude /home` | the confirm screen says /home comes back empty; PASS; /home/<user> restored empty, owner and mode kept |
| Q33 | A later backup frozen in its read-back check, then QEMU killed (review finding 1) | two snapshots; the default is the checked one ("The newest checked backup"), the newer only under `o`, marked "not checked"; Enter restores the older, PASS |
| Q35 | A first backup of each stacks guest (`ubuntu26-luks`, `alpine324-luks`, `rocky10-lvm`, `alpine324-lvm`, `fedora44`, `leap16`, `ubuntu26-raid`, `rocky10-raid5`, `debian13-stack`, `ubuntu26-zfs`, `ubuntu26-zfsmirror`, `void-zbm-enc`, and D9's `vanilla3`, `solus`, `proxmox9`), each passphrase file given with `--key-file` | each PASS, checked, but `proxmox9` and `vanilla3`, PARTIAL for what they hold that isn't saved (`LACKING_GUESTS` in the script says what); Q5's disk, closing and leak checks; the opener's document (`/.bko-holt/source-open.json`), one LUKS2 header per LUKS2 volume (each the disk's byte for byte, where its device exists after the close) and each filesystem D9 mounted in the snapshot (`esp_copy` on ubuntu26-raid and proxmox9, `abroot_init` on vanilla3, `esp_cbm` on solus) |
| Q36 | D2: `ubuntu26-raid` and `ubuntu26-zfsmirror` with disk 1, then with disk 0 left out | PASS; PARTIAL naming `/boot/efi` for `ubuntu26-raid` without disk 0, which fstab mounts it from; the warning before the backup and after the result, the snapshot tagged `degraded:NAME`, in RESULT and restorable.json; the disks unchanged |
| Q37 | D2: `rocky10-lvm`'s disks as raw copies, the one holding a file's data under QEMU's `blkdebug` (EIO on one sector of the file, found by a preparing boot: filefrag, the LV's mapping, the partition's start) | exit 3, `RESULT: PARTIAL` listing the file, unreadable.txt on partition 4; the backup checked, tagged `partial:N`, in restorable.json; the file not in the snapshot; the copies hash the same on the host |
| Q38 | Refusals: a dirty XFS log (`rocky10-lvm` mounted read-write by a preparing boot, QEMU killed after an fsync); a btrfs log tree (`fedora44`, the same); every keyslot bound to a TPM2 token (`ubuntu26-luks`, a stand-in token imported with the token plugins off); three wrong passphrases; an md RAID5 that won't start without `--force` (`rocky10-raid5`, disks 0 and 1 left out); an ext4 nothing mounts (an extra disk beside `ubuntu26-luks`) | each refused, exit 1, in v1's words, "Nothing was written"; disks and stick unchanged (sha256 in the stick, overlays empty); nothing left open; no passphrase in any log |
| Q39 | The passphrase on the serial console: menu item 5 over `ubuntu26-luks` (this checkout's scripts put in first) | the passphrase asked before the password, no keyboard note on ttyS0, PASS; a `--dry-run` on tty3 shows the keyboard note right before the passphrase prompt; stopped there (TERM), nothing is left open |
| Q43 | Raw volumes, written 2026-12-22, not run: `ubuntu26-luks` with a second disk, a VG on it holding a 200 MiB LV of random bytes and one with a GPT | PASS; both images in the one snapshot, the disks unchanged |
| Q44 | The same disk with a thin volume and its snapshot, which LVM doesn't start; written 2026-12-22, not run | refused, naming the snapshot and `--leave-out`, nothing written; with `--leave-out` exit 3, `RESULT: PARTIAL`, tagged `excluded:rawvg/snap` |
| Q45 | `ubuntu26-zfs` with a ZFS volume of random bytes and one for swap that nothing uses | PARTIAL for the first alone, named on the confirm screen and in the result, tagged `excluded:POOL/NAME`; restored as Q40's are, both volumes are there again, of their size and empty |
| Q46 | `void-zbm-enc` with its other boot environment hidden from the boot menu (`org.zfsbootmenu:active=off`), a dataset without files in it, and a `mountpoint=legacy` dataset with files outside it | PARTIAL for the boot environment and the one with files, and nothing else: both named on the confirm screen and in the result, tagged `excluded:zroot/ROOT/void-6.18` and `excluded:zroot/docker`; restored as Q40's are, both are there again, empty |
| Q47 | `fedora44` with a btrfs subvolume that nothing mounts and that has a file in it, an empty one in that, a read-only snapshot of it, two that `btrfs receive` made (the second on top of the first), and one with a file at the root's `/home`, which `home` is mounted over (Q35 and Q40 have the guest as it is: PASS) | PARTIAL for the one with the file, the received ones and the hidden one, each tagged `excluded:PATH`; the empty one and the snapshot listed as no fault; restored as Q40's are, the four are there again, empty |
| Q48 | `rocky10-lvm` with a volume in its group that LVM doesn't start by itself, an ext4 with a file in it (Q35 and Q40: PASS as it is) | refused, naming it and `--leave-out`, nothing written; with `--leave-out` PARTIAL for it alone; restored as Q40's are, it is there again, of its size and empty, and LVM doesn't start it |
| Q49 | `void-zbm` with a dataset at `/boot/efi/data`, which the EFI partition is mounted over | PARTIAL for it alone, named on the confirm screen and in the result, tagged `excluded:zroot/data`; not restored (see the open point above) |
| Q50 | `leap16` with one more file in `@`, beside the one that its installer leaves there (Q35 and Q40 have the guest as it is: PASS) | PARTIAL for `@` alone, named on the confirm screen and in the result, tagged `excluded:@` |
| Q43r | Q43's backup restored as Q40's are (`rt_restore`), onto blank disks of the guest's and a blank second disk of its size and serial; written 2026-12-23 for the fsmeta/judge comparisons, not run | PASS, D8's compare 0 unexpected; each `rawvg` LV hashes (sha256) as the preparing boot hashed it on the source; `judge.py` of bko-holt's dump of the restored disks (boot B, before their first boot) against its dump of the source exits 0; the restored guest boots |
| Q44r | Q44's `--leave-out` backup restored the same way, the volume the backup hasn't answered `y`; written 2026-12-23, not run | PASS; `rawvg/snap` comes back all zeros, its size kept; `thin` hashes as the source's |
| Q10 | A stick too small for the guest with its /home (6 GiB seeded in a /home/<user>), `--exclude /home` | without it refused, naming /home; with it PASS, tag and final message; the restored guest boots with /home/<user> empty, owner and mode kept |

`testvm/realworld/stick-backup-qemu.py` runs them; Q35-Q39 only when named
in `--cases`, with the stacks guests in `--vms` (default
~/backotter-work/vms) and a bko-holt that has `source open` (the image's or
`--holt`'s); `--stack-guests` narrows Q35, `--save-repos DIR` keeps each
PASS's machine folder for stick-stacks D11's comparison.  Each guest disk is
an overlay attached as NVMe with serial BKOS1D<N> (stacks-spike.py's).
Written 2026-12-09, not run yet (no farm use that day).  Q9 kills QEMU 8 s into
the backup step (the boot medium can't really be pulled from a live system
that reads its squashfs from it).  `--holt BKO_HOLT` runs them with that
bko-holt on the stick (BACKOTTER's backotter/bin and /usr/local/bin) in
place of the image's; Q1 then checks the run used it and that README.txt
has `--only-disk` exactly when its load takes it, and Q4's and Q10's
restores add `--only-disk` as README.txt does.

**RAM disk.**  The harness keeps every case's logs (`*.out`,
`console-*.log`, `ssh-*.log`, `results.txt`) and deletes its disk images and
overlays as soon as it ends, pass or fail; each shared base (the stick
copies) goes after its last case.  `--keep-failed` keeps a failed case's
files, and then every base, for debugging.  Before this a full run held
everything to the end and needed ~26 GiB, which overflowed Chopin's 30 GiB
tmpfs on 2026-12-05.  The harness logs WORK_DIR's peak (allocated bytes,
sampled every 2 s): the full Q1-Q19 run of 2026-12-06 on Cinqcent peaked at
**15.3 GiB, in Q10** (its 6 GiB seeded /home, the stick's backup and the
restored disk at once; next comes Q1-Q4's chain, ~11 GiB with the bases
then left: its stick held 8.2 GiB with Q4's restored disk), and took 37
minutes.  Run it with `cmp-run.sh --reserve 17 8` (the peak plus ~10%; 8 GiB
of memory for the one 6 GiB guest at a time), which only the big hosts'
ceilings (29 GiB) hold, not the small hosts' (9).  Each base is made only
for the cases that use it, so a run of a few cases needs less: Q21 and Q22
together peaked at 10.0 GiB, Q23 and Q24 at 2.9 GiB (2026-12-06, Chopin).

### R: The real run (the user's 256 GB stick)

On the Thinkpad with a plain install (no LUKS/LVM; the current install may
need replacing first).  The user writes the image to the stick.  Q1, Q2 and
Q3 on real hardware, then the proof: wipe and restore the Thinkpad from the
stick's partition, and `bs1-verify` the result.  The wipe is outside
BackShot1's standing permission, so it waits for the user's go-ahead.

## Building it

1. Move `bko-realworld-1a`'s shared parts into `bko-stick-lib`; realworld-1a
   unchanged in behaviour.
2. Write `bko-stick-backup` (the refusals are tested in QEMU, Q6-Q8).
3. Rehearse Q1-Q9 with the script copied onto a test image's layer
   (`stick/add-ssh-key.sh` for the SSH key).
4. Ship it in the next image round, so the stock image has it, then R.

## Later (not v1)

- Every stack bko-holt dumps (LUKS, LVM, md RAID, btrfs, ZFS and the rest):
  planned in stick-stacks.md; the backup side built 2026-12-09 ("Stacked
  disks" above), the restore side is S5.
- A bko-rescue screen for it, and `system.json` on BACKOTTER so bko-rescue
  restores from the stick's own partition.
- Read-only btrfs snapshots of `backups` after each run, and pruning.
- `check --read-data-subset` on later runs once the repository is large.
- A random password with 12 recovery words, instead of a typed one.
