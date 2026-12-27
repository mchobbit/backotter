# FreeBSD: backing a PC up to the stick itself

Status: approved by the user 2026-12-27, with every recommendation in
section 11 (GELI after the first version).  Being built, steps in section 10.  Asked for by the user
(2026-12-27): future FreeBSD rescue sticks let the user back the computer up
to partition 4 of the stick, just like Linux.

The Linux design is stick-backup.md, stick-backup-boot.md and
stick-stacks.md; the store on partition 4 is backup-store.md.  This document
says what is the same on FreeBSD, what differs, and why.

How sure each statement is:

- **[lab]**: checked for this document, in a throwaway guest ("What was
  checked").
- **[read]**: read in this repo's code or documents.
- **[inferred]**: neither.  A build step must check it first.

## In short

- The stick gets a fourth MBR slice, holding a UFS2 file system named
  `BKOBACKUP` **without soft updates**, starting at a fixed 4 GiB.
- On it goes the same `backotter/` store as on Linux, so stock restic and
  bko-rescue read it.
- The backup is a new Rust command in bko-holt.  The Linux scripts are not
  ported and not touched.
- The restore is bko-rescue, which already restores FreeBSD.  It needs to
  learn to find the backups on slice 4.
- The first version takes one installed FreeBSD, GhostBSD or HardenedBSD on
  UFS or unencrypted ZFS.  GELI comes second.  Everything else is refused by
  name before the first write.

## 1. What the user sees

### Backing up

1. Boot the PC from the stick.  In the loader's menu, pick **Back up this PC
   to this stick**.  A rescue boot gets the same from the console menu:
   `5) Back up this PC to this stick`.
2. The stick shows what it found: the system, its disks (model, serial,
   size), the used space, the room on the stick, and what won't be saved.
3. Type a backup password, twice on the first run, once later.
4. The confirm screen names the disks and says what happens to partition 4.
   Type `YES`.  Until here nothing has been written.
5. The backup runs, then the read-back check.
6. The result is `PASS`, `PARTIAL` or `FAIL`.  After PASS, Enter powers the
   PC off; `r` reboots, `m` opens the menu.

### Restoring

1. Boot the PC from the stick.  bko-rescue starts, as today.
2. It lists the backups on this stick by computer and date.  Pick one and
   type its password.
3. Pick the target disk and confirm as bko-rescue asks today.
4. After success, take the stick out and reboot.

The console menu also gets `6) Restore a backup`, which starts bko-rescue.

### Where it differs from Linux

- There is no plain-text restore program like `bko-stick-restore`.
- Partition 4 can't be written by a Linux PC (section 2).
- On a BIOS PC whose own disk is encrypted for booting (GELIBOOT), the
  stick's loader first asks for that disk's passphrase, before our menu.
  Pressing Enter on an empty answer goes on **[lab]**.  The README and the
  first screen say so.  A UEFI boot didn't stop there **[lab]**.

### How the menu entry works

The loader entry sets a kernel environment variable, `bko.stick-backup=1`.
`stick/bsd/console` reads it with `kenv` and starts the backup once per boot,
on the primary console only, as stick-backup-boot.md does on Linux.  The
default entry stays the plain rescue.  FreeBSD's loader menu is Lua, and a
`/boot/lua/local.lua` is the place to add an entry without changing base
files **[inferred]**.  Items 5 and 6 appear on FreeBSD only.

## 2. Partition 4's file system

**Recommendation: UFS2 without soft updates and without a journal, straight
in the slice (no BSD label inside), named `BKOBACKUP`, mounted `noatime`.**

### Why not soft updates

This reverses the obvious choice, because of what the lab showed.  Each test
wrote small files with `fsync`, made a repository, and then killed the
machine **[lab]**:

| UFS2 variant | Power cut | After `fsck_ffs -p` |
|---|---|---|
| soft updates + journal | at once | all files gone |
| soft updates + journal | 2 s after `sync` | all files gone |
| soft updates + journal | after 35 s | the top folder left, all files gone |
| soft updates | at once, and after 35 s | all files gone |
| none | at once | every file there |

Each time fsck ended well and called the file system clean.  So a backup tool
could have written a file, been told it was safe, and lost it.  Why `fsync`
didn't keep the folders above the files wasn't looked into.

Without soft updates, a real rustic backup was cut 3 seconds in.  All 4
repository files were there afterwards, `check` passed, the next backup
finished, and `check --read-data` passed **[lab]**.

Two details for the builder:

- `newfs` on 15.1 turns soft updates on unless told otherwise.  `newfs` then
  `tunefs -n disable` turned them off **[lab]**.  The program reads the flags
  back and refuses to go on if either is set.
- Folder writes are then synchronous, so creating many files is slower.
  Creating a repository (256 folders) on a real slow stick must be timed in
  step 3 **[not measured]**.  Packs are large files, so the backup itself
  should hardly change **[inferred]**.

### Why not the others

| Choice | Why not |
|---|---|
| ZFS | The stick would carry a pool next to the PC's own pools, which load exports, destroys and imports.  The UEFI loader looks for pools itself **[inferred]**.  It also needs more memory. |
| btrfs | FreeBSD has none. |
| ext4 | FreeBSD's driver writes no journal, so a power cut is worse **[inferred]**. |
| FAT32, exFAT | No protection from a power cut; FAT32 stops at 4 GiB a file. |

What UFS2 lacks against Linux's btrfs: no checksums on data and no second
copy of metadata.  The repository's own hashes find damage; nothing repairs
it.  The read-back check after each backup is therefore not optional.

### Power cuts

Before every mount the program runs `fsck_ffs -p`.  A file system that isn't
clean can't be mounted for writing anyway **[lab]**.  If that quick repair
gives up, the program says that partition 4 is damaged, that it can't repair
it and that the older backups may not be readable, and stops (D9).

### Marker and layout

As backup-store.md: `/backotter-backup.json` first (`stick_id`, `image_id`,
created), then `backotter/`.  The slice is ours only when all hold: MBR entry
4, type `freebsd`, start at 4 GiB, UFS2 labelled `BKOBACKUP`, and a marker
with this stick's `stick_id`.  It is always opened by its device on the boot
disk (`da0s4`), never by label: two sticks would both have the label.

### A new image over an old stick

Slice 4 starts at a **fixed 4 GiB**, not right after slice 3.  Images are
about 1.2 GB, so writing a newer image doesn't reach the backups.  The cost
is about 2.9 GiB of the stick left unused.

Checked **[lab]**: the image was written again over a stick with a backup.
The table entry was gone; adding it back at the same place made the old UFS
appear, clean, and the old repository passed `check --read-data`.

So the next run looks at 4 GiB, and:

- a UFS2 labelled `BKOBACKUP`: "This stick has older backups.  They will be
  kept."  After `YES` it writes the entry back and gives the marker the new
  `stick_id`.  bko-rescue offers the same before a restore;
- any other file system: refused, unless `--wipe-old-backups` is given, which
  the confirm screen names;
- nothing: a first run.

This is better than Linux, where a new image overwrites the start of the old
partition.  The image build must fail when an image exceeds 4 GiB.  Some
writing programs may erase the whole stick first; the README warns of it.

### Reading it on another system

- Any FreeBSD: yes.
- Linux: its `ufs` driver reads UFS2 read-only if the kernel has it
  **[inferred; not tried]**.  Don't promise it.
- The Linux rescue stick: not in this version.
- A Linux backup stick's btrfs can't be read by the FreeBSD stick.
- The repository can be copied anywhere and opened with stock restic.

## 3. Adding slice 4

`gpart add -t freebsd -a 1m -b 8388608 -i 4 DISK` works while the stick's own
root is mounted read-only, without `kern.geom.debugflags` **[lab]**.  It wrote
exactly one 512-byte sector, sector 0.  The boot code and entries 1 to 3 were
unchanged.  The stick then booted by UEFI and by BIOS **[lab]**.

The order, with every check that can refuse before the first write:

1. Find the stick: the disk under the mounted root's slice 2.  Refuse if the
   table isn't the three expected slices (plus ours), if the disk's sector
   size isn't 512 bytes, or if a second BackOtter stick is plugged in.  All
   sticks of one image share their root label, and every image has the same
   MBR disk id (0x90909090 **[lab]**), so neither tells two sticks apart.
2. Save sector 0 and `gpart backup` in RAM and on slice 3, with a short text
   saying how to put them back.
3. Write `stick_id` to `stick.json` on slice 3 if it has none.
4. Add the slice.  Read sector 0 back: only entry 4's 16 bytes may differ.
   Otherwise write the saved sector back and stop.
5. `newfs`, turn soft updates off, check the flags, mount, write the marker.

**A stopped run** is finished by the next one when slice 4 is at the exact
place and holds nothing, or an empty `BKOBACKUP` without a marker.  The
confirm screen says so.  Anything else is refused.

The slice ends at 2 TiB on larger sticks, MBR's limit.

## 4. The PC's own system

### Which disks

Internal disks are those that aren't the stick and aren't USB or SD.  Others
are listed and left alone.  Exactly one installed system must be found.

### Never writing to the PC

FreeBSD has no `blockdev --setro`.  The promise rests on opening everything
read-only, and the tests prove it by counting writes from outside.

| Layer | How it is opened | Writes counted **[lab]** |
|---|---|---|
| UFS | `mount -t ufs -o ro,noatime` | 0 |
| ZFS | `zpool import -N -o readonly=on -o cachefile=none -R /mnt/bko-src`, then `zfs mount` | 0 |
| GELI | `geli attach -r`, then UFS read-only | 0; a read-write mount is refused |

- **UFS not clean**: refused: "Start this PC normally, shut it down properly,
  and try again."  The stick never repairs the PC's disk.
- **ZFS**: a cleanly shut down pool imported without `-f` **[lab]**.  If ZFS
  says another system used it last, `-f` is added, still read-only; Linux
  measured that this writes nothing (stick-stacks.md, S1), FreeBSD must repeat
  it.  A read-only import doesn't replay ZFS's intent log, so after a crash
  the last seconds may be missing **[inferred]**; the screen says so.
- **GELI**: the passphrase goes through a file in RAM, mode 600, wiped after
  use.  Three tries a disk.
- **gmirror**: its module is never loaded, so nothing touches its metadata.
- **EFI partition**: mounted read-only by the system's own fstab.  One fstab
  doesn't name is kept by the dump as an image **[read]**.

### The layout dump

`bko-holt dump` must describe the PC, not the stick.  Two ways were tried:

- **In a chroot**: fails; `mount -p` shows the stick's paths **[lab]**.
- **In a jail on the tree**: works for UFS with today's bko-holt.  The backup
  then restored and booted **[lab]**.  For ZFS it fails: a jail sees no pools
  **[lab]**.  It would also run the PC's own, perhaps older, tools.

**Recommendation:** teach dump's FreeBSD part a "source tree" mode, as Linux
has (`SourceChroot`).  It runs the stick's tools outside, reads files under
the tree, and takes the tree's prefix off every mount point.  One way for UFS
and ZFS.  The jail stays the fallback for UFS.

Two known traps: disk names can differ between the stick's boot and the PC's
own (`da0` becomes `da1`), so an fstab line that doesn't resolve is refused
by name, not guessed; and `/etc/os-release` points into `/var/run`, which may
be empty offline, so `freebsd-version` is the second source **[inferred]**.

### What each version takes

| Found on the PC | First version | Later |
|---|---|---|
| One FreeBSD on UFS, GPT | yes | |
| One FreeBSD on ZFS, one or more disks in the pool | yes | |
| ZFS pool with a missing disk | refused | PARTIAL, as Linux |
| GELI under UFS, ZFS or swap | refused | step 8 |
| ZFS's own encryption | refused | after GELI |
| Swap | noted, not read | |
| gmirror, graid, gstripe, gconcat, gjournal | refused | only once load makes them |
| MBR disk with a BSD label inside | refused | when dump and load are shown to handle it |
| A file system the system doesn't mount, not ZFS | refused | |
| A ZFS dataset the system doesn't mount at start | named; PARTIAL if it holds files (D6) | |
| Two installed systems | refused | |
| Linux or Windows, alone or beside FreeBSD | refused; for Linux, "use the Linux stick" | |

A refusal names the partition and the reason, and nothing has been written.

### What is saved, and what isn't

rustic-bko saves mode, owner, times, hard links, file flags, ACLs and extended
attributes; the dump saves the partition table, boot code, file system
settings, pool and dataset properties **[read]**.  The restore output changes
in one place only: the top folder's own metadata comes back (D5).

Not saved, and said on the first screen when present:

- **ZFS snapshots, holds, bookmarks and clones** (the files as they are now
  are saved);
- **ZFS volumes' contents**: volumes come back empty;
- **other boot environments**: they come back empty.  `freebsd-update` makes
  them routinely, so many PCs have some;
- sockets, and swap's contents.

With volumes or other boot environments the run ends `PARTIAL`, not `PASS`,
because data is missing.  Snapshots get a warning only, as on Linux.
backup-all-zfs-snapshots.md is the plan that would close these gaps.

### The top folder's own metadata

Built 2026-12-27 (D5; `holt/src/other/rootmeta.rs`).

**Reading.**  `bko_holt::other::rootmeta::snapshot_root(DIR)` takes the path
of the mounted tree and returns the layout's `snapshot_root`.  It writes
nothing and moves no times.  `unread(&value)` lists what it couldn't read, a
line each, for the backup's screen and log.  By hand, on FreeBSD:
`bko-holt root-meta DIR --read`.

**For steps 2 and 5:** the source must be mounted with its own ACL option, as
its fstab or `tunefs` sets it (`acls` or `nfsv4acls` on UFS).  Without it the
kernel shows no ACLs, and rustic-bko saves none, for any file.  The reader
says so when `/` itself has such an ACL; it can't see the other files'.

**The schema.**  Linux documents are unchanged.  A FreeBSD one has the same
members, `schema` still 1, with Linux's own three empty (`xattrs` `[]`,
`flags` and `projid` null), and one more member, `freebsd`:

| Member of `freebsd` | What it holds |
|---|---|
| `schema` | 1 |
| `btime_ns` | the birth time, or null |
| `flags` | the file flags, as `chflags` sets them |
| `acls` | each ACL that says more than the mode: `type` (`access`, `default` or `nfs4`) and `entries` (`tag`, `id`, `perm`, `type`, `flags`: the numbers of `sys/acl.h`) |
| `xattrs` | `namespace` (`user` or `system`), `name` (or `name_hex`, when it isn't UTF-8) and `hex`, the value |
| `project` | ZFS's project, `id` and `inherit`, or null |
| `unread` | what couldn't be read: `what` and `why` |

| Who reads it | What happens |
|---|---|
| An older bko-holt | restores as before, and notes that it puts the top folder's metadata back on Linux only |
| A layout of another system with this member | a note, and nothing is set |
| A newer schema, or a bad value | the plan is refused by name.  That includes a system attribute with the name UFS stores an ACL under: its bytes would be an ACL nobody checked |

**Restoring.**  `bko-holt load` puts it back twice: after the files, and as
the last step of the boot stage, which itself changes the top folder.  Before
both it takes off what an earlier try put on the top folder and would get in
the way: the flags, the inheritance of a ZFS project, and an ACL that new
files inherit.  So Try again and Start again work, and a second run changes
nothing.

The order is: owner, project, extended attributes, mode, ACLs, times, flags.
Then it reads the folder back.  What the target's file system can't hold is a
warning that names it.  Any other difference makes the step fail, and with it
the stage: the restore stops before the boot stage, as on Linux.  An item that
can never be set therefore stops every try.  The files are restored by then,
and the message names the item.

**An access ACL the backup couldn't read** (a choice for the user).  With a
POSIX.1e ACL, the group digit of the mode isn't the group's rights but the
ACL's mask, the most that anyone named in the ACL can have.  Putting such a
mode back without its ACL could give the group more than it had.  So load
clears the group digit: 0770 comes back as 0700.  It warns, and says how to
put it right by hand.  It already did this for an ACL the target refuses.

**The log.**  The restored system gets load's log in `/var/log/bko-holt`.  It
is copied a second time after the last step, so it holds that step too.

A layout without `snapshot_root`, or a snapshot named `ID:PATH`, restores
exactly as before.

**The comparison** (for the user, before it goes to `main`).  FreeBSD 15.1 in
throwaway guests, 2026-12-27, all of it run again with the final code that
night.  Backup with `rustic-bko --as-path /`; restore
to a blank disk with bko-holt from before the change ("old") and after it
("new").

The special source's `/` had mode 0711, group 20, `schg` and `nodump`, an ACL
with a user and a group entry (on UFS a default ACL too), three extended
attributes, set times and, on ZFS, a project:

| `/` after the restore | UFS, old | UFS, new | ZFS, old | ZFS, new |
|---|---|---|---|---|
| Mode, group | 0755, 0 | as the source | 0755, 0 | as the source |
| `schg`, `nodump` | lost | as the source | lost | as the source |
| ACLs | lost | as the source | lost | as the source |
| User and system attributes | lost | as the source | lost | as the source |
| Access, modification and birth time | the restore's | as the source | the restore's | as the source |
| ZFS project | - | - | lost | as the source |
| After Try again, and Start again | not run | as the source | not run | as the source |
| In the booted system | boots | boots, `/` as the source | boots | boots, `/` as the source |

| Everything else | Old against new |
|---|---|
| A plain `/` (0755, no flags, no ACL) | only its three times differ: the restore's before, the source's now |
| All other files (`mtree` with SHA-256, ACLs, attributes) | the same, with a special and a plain `/`, but for load's own log, `zpool.cache` and the UFS journal, which every restore writes anew |
| Datasets and mounts below `/` (`/var/log` and `/home` with 0711, group, ACL, `nodump`, attribute) | already came back before, and still do.  `/var/log` gets a new mtime from load's log, as before |

The new restore of the special `/` was also run on FreeBSD 14.5 (ZFS) and
MidnightBSD 4.1 (UFS; bko-holt from this branch merged with
`os/midnightbsd`): `/` as the source after the restore, Try again, Start again
and the boot, and all other files the same.  Before each Try again some files
of `/`, two of them hard links, were deleted: they came back as the source had
them.

A booted system may write in `/` itself and so move its mtime.  With a plain
`/` it did, on UFS and ZFS, after the old and the new restore; `schg` prevents
it.

**What can't be put back:**

- the ctime (when the metadata last changed): no call sets it, on any file
  system;
- a birth time later than the mtime (a warning);
- what the target's file system doesn't have, when it isn't the source's kind:
  the other kind of ACL, a ZFS project on UFS, and on ZFS the flags `uchg`,
  `uappnd`, `uunlnk`, `opaque` and `arch` (a warning; refused flags share one);
- a mode's group digit when the access ACL is missing (above; a warning);
- what the backup couldn't read: `unread` names it for the backup's screen,
  and the restore warns of it again.

**Not tested in a guest:** a restore onto the other kind of file system, a
refused call and most unreadable items (unit tests with a simulated file
system only; an ACL hidden by the mount was tried in a guest); `uchg` (`schg`
was used); GhostBSD, HardenedBSD and MidnightBSD on ZFS; arm64; bko-rescue's
own Try again and Start again (the same `load` stages were run by hand).

## 5. Which systems count

| System | Counts | Why |
|---|---|---|
| FreeBSD 14, 15 | yes | supported by dump and load; guests exist |
| GhostBSD 26 | yes | same |
| HardenedBSD 15 | yes | same |
| MidnightBSD 4.1 | when its row in bko-holt is in `main` | not in this branch's `holt/src` |
| Any other | refused by name | dump's list decides, not a second list |

The stick's own ZFS must be at least as new as the PC's.  A pool with features
the stick doesn't know is refused with that reason.

## 6. The code

**Recommendation: Rust, inside bko-holt.**

| Way | Size **[estimate]** | Judgement |
|---|---|---|
| Port the Linux scripts | about 9,600 lines read, half rewritten | Needs bash and Python on an image that has neither.  They are built on lsblk, sgdisk, casper and btrfs.  Most lines would fork. |
| New POSIX sh | 2,000 to 3,000 | Smallest to start.  JSON, room sums and error paths are hard to test in sh. |
| Rust in bko-holt | 3,000 to 4,000 and as much again in tests | Fakes for commands already exist; one binary the image already carries; no new build line. |
| A new Rust program | the same, plus build and release work | No gain. |

The parts:

- `source open` / `close` for FreeBSD, behind the same command and document;
- the dump's source-tree mode;
- `store`: the store's files and the `bko-store-scan` list for FreeBSD;
- `stick-backup`: the run itself;
- `/usr/local/bin/bko-stick-backup`: a few lines of sh calling it, so the
  command has the same name as on Linux.

Shared with Linux: the store's format, the `source.json` document,
rustic-bko, load, bko-rescue.  Linux keeps `bko-store` (Python); a test feeds
both programs the same input and compares the files they write.  No Linux
file changes, except that bko-rescue calls the new scan where there is no
`bko-store`, a branch Linux never takes.

## 7. Running the backup

**Room.**  As Linux: a first run needs the used space plus 10% and 4 GiB; a
later one 4 GiB, plus growth, plus 5% of the used space.  UFS keeps 8% back
by default; free space is counted without it.  If it doesn't fit, the person
can leave folders out, as on Linux, or use a larger stick.

**Time.**  The user's stick wrote 4.4 MB/s on 2026-12-27.  At that speed
10 GB takes about 40 minutes and 100 GB over 6 hours.  So:

- the program times the first 64 MB it writes and shows an estimate, updated
  as it goes;
- under 10 MB/s it says a USB 3 stick or drive would be much faster;
- a stronger compression could save writing time.  In the lab 979.5 MiB of
  new data became 365.1 MiB at the default level.  Other levels weren't
  measured; keep the default until step 7 does.

**Password.**  Typed without echo, kept in a RAM file of mode 600, never on a
command line or in a log.  A later run opens the repository with it before
any write, so a wrong one stops there.  A lost password can't be recovered;
the first run says so.

**Backup and check.**  `rustic-bko backup --set-atime yes --as-path /` with
`RUSTIC_STRICT_EXIT=true`, the layout as `/.bko-holt/system.json`, tag
`bko-unchecked`.  Then `check --read-data`, `system.json` read back and
compared byte for byte, and `bko-holt snapshot-layout`.  Only then does the
tag go.  The slice is unmounted and mounted again before the check, so that
it reads the stick and not memory **[inferred to be enough]**.

**Results.**

| Result | Exit | Meaning |
|---|---|---|
| PASS | 0 | complete and checked |
| PARTIAL | 3 | checked, but the listed things are missing |
| FAIL | 1 | don't rely on this backup; older ones are untouched |

**Errors.**

- *Stick full*: FAIL, naming the space needed; older backups stay.
- *Stick pulled out or failing*: FAIL; the next run repairs with `fsck -p`.
- *A file that can't be read*: listed, PARTIAL.
- *Ctrl-C*: blocked only while sector 0 is written; otherwise it closes
  everything and ends FAIL.
- *Always*: unmount, export, detach, in reverse order.  If that fails, say
  what is still open; the PC's disk is still only open for reading.

## What the stick promises

The shared list for both sticks is stick-promises.md, and it covers the FreeBSD
stick too.

The user's rule (2026-12-27): the software does what we say it does, and
doesn't do what we say it doesn't.  So each line here is said to users in the
README in the same sense, and has a test that fails when the line is untrue.
Step 7 lists the test beside each line; a line without one is taken out of the
README or the first version isn't done.  Whoever changes the behaviour changes
the line, the README and the test in the same commit.

It will:

- **W1** open everything the PC would open at a normal start, or stop and name
  what it couldn't open;
- **W2** back up everything it opened, or name what it left out;
- **W3** end PASS only when the backup is complete, but for what W5 names, and
  was read back and checked; PARTIAL when it is checked but data is missing;
  FAIL otherwise;
- **W4** name every ZFS dataset the PC doesn't mount at start, back up the
  rest, and end PARTIAL if one of them holds files;
- **W5** say before the start what is never saved: ZFS snapshots, holds,
  bookmarks and clones, the contents of ZFS volumes, other boot environments,
  sockets, swap (volumes and boot environments also make it PARTIAL);
- **W6** keep the older backups on the stick, whatever happens to a new one
  (**BROKEN** for a damaged partition 4, known and not fixed for now, user,
  2026-12-27: stick-promises.md);
- **W7** ask for `YES` before the first write to the stick, but for its own
  notes in memory;
- **W8** restore `/`'s own mode, owner, flags, times, ACLs and extended
  attributes (D5);
- **W9** after a power cut, go on as usual when the quick repair of partition 4
  is enough; when it isn't, say that partition 4 is damaged and can't be
  repaired, and stop (D9).

It won't:

- **N1** write anything to the PC's disks during a backup;
- **N2** write to any disk but the stick it was started from during a backup
  (a restore writes to the disk the person picks and confirms);
- **N3** touch external USB disks or SD cards (it lists them);
- **N4** guess which disk a name means: it refuses, by name;
- **N5** back up an encrypted (GELI or ZFS) disk in the first version: it
  refuses;
- **N6** show or log the password, or store it on any disk (it is kept in
  memory while the program runs);
- **N7** know about disks that aren't plugged in, or data it can't see: the
  README says that this stays the person's to check.

## 8. The other BSD images

Not in this plan.  Their menu stays `1` to `4`.  The store, the room sums and
the run are written without FreeBSD commands in them, with the FreeBSD parts
behind a trait, so that NetBSD, OpenBSD and DragonFly can follow.  Their file
systems need the same power-cut test first: section 2 shows that "it has a
journal" is no proof.

## 9. Tests

**Unit** (fake commands and saved outputs): each refusal in section 4;
slice 4's states (none, ours, stopped, old, foreign); entry 4 only; soft
updates found on; room sums; two sticks; both store programs give the same
files.

**In QEMU on the farm** (the stick on EHCI, as a raw file):

| Test | What must hold |
|---|---|
| UFS, ZFS, GELI, each by UEFI and BIOS | PASS; 0 writes to the PC's disk; restored to a blank disk; boots |
| Second backup | adds one; both restore |
| Power cut in the table write, newfs, backup and check | the next run finishes; older backups pass `check --read-data` |
| New image over an old stick | the backups are found and kept |
| UFS not clean, gmirror, two systems, Linux disk, two sticks | refused; stick and disk unchanged |
| Wrong password, stick too small | refused before any write |
| Boot environments and a ZFS volume present | PARTIAL, naming them |

The power-cut test must use a raw file.  With qcow2, killing QEMU loses its
own tables: a restored disk didn't boot for that reason alone, and did after a
clean stop **[lab]**.

**Fidelity.**  Each restored system is compared with its source by fsmeta and
the judge, plus `mtree`, `getfacl` and extended attributes.  Any difference in
restore output goes to the user.

**One real run**, on a testbed the user names, since it erases that PC's disk,
with a real stick, including pulling the stick out during a backup.  QEMU
can't show what a cheap stick's own cache loses.

**An image round** is needed for the programs, the menu entry and the console
to reach users' sticks.  Only the user starts one.  Until then tests use a
private image.

## 10. Build steps

One agent each.  Effort is a rough estimate, before review.

| Step | What | Size |
|---|---|---|
| 1 | Dump's source-tree mode for FreeBSD; offline dumps compared with live ones, UFS and ZFS | medium |
| 2 | `source open` / `close` for UFS and ZFS, with every refusal | large |
| 3 | Slice 4: find, add, finish, re-find, format, marker; power-cut tests; time it on a real slow stick | medium |
| 4 | The store and the scan list in Rust; the same-files test against `bko-store` | medium |
| 5 | `stick-backup`: room, password, confirm, backup, check, results | large |
| 6 | bko-rescue lists slice 4's backups; loader entry, console items 5 and 6, image size check, README | medium |
| 7 | QEMU rehearsals for UFS and ZFS, fidelity, compression levels, a test beside each promise; **first version done** | medium |
| 8 | GELI: opener, dump, restore through bko-rescue, rehearsals | medium |
| 9 | The real run, then the image round, both when the user says so | small |

Steps 1, 3 and 4 don't depend on each other.  Step 2 needs step 1's tree
rules; step 5 needs 2, 3 and 4.

## 11. Decisions for the user

All four answered as recommended (user, 2026-12-27).  For D4, x13 now runs the
user's own FreeBSD: ask again before anything erases it.

- **D6** (user, 2026-12-27: agreed).  The stick opens everything the PC would
  open at a normal start, or refuses, naming what it couldn't open: the person
  can't mount anything on a PC that is switched off.  A ZFS dataset the PC
  itself wouldn't mount at start (`canmount=noauto`, no real mount point) is
  looked into read-only and named, as on Linux; if it holds files, the rest is
  backed up and the run ends PARTIAL.
- **D8** (user, 2026-12-27).  "Unless the OS explicitly makes something
  impossible, all promises must be identical", on the Linux stick and the BSD
  sticks alike.  More work or another design is no reason for a difference.
- **D9** (user, 2026-12-27; replaces D7 for the moment).  "Our policy is that
  we can't recover from corrupted archives."  The quick `fsck_ffs -p` after a
  power cut stays.  When it isn't enough, the program says that partition 4 is
  damaged and can't be repaired, and stops.
- **D7** (user, 2026-12-27; **set aside by D9**: offer the repair).  When the quick repair of
  partition 4 isn't enough after a power cut, the program explains, repairs
  only after `YES`, then checks the older backups.
- **D5** (user, 2026-12-27: yes).  With `--as-path /` a snapshot has no entry
  for `/` itself, so its mode, owner, flags, times, ACLs and extended
  attributes would be lost.  The backup records them (`snapshot_root`, as on
  Linux) and `bko-holt load` puts them back on FreeBSD.  This changes restore
  output: the user sees the comparison before it goes into `main`.

- **D1.** Partition 4 will be FreeBSD's own file system, UFS, so a Linux or
  Windows PC can't be relied on to open it.  Is that all right?
  *Recommended: yes.*  FreeBSD has nothing both safe in a power cut and
  shared with Linux.
- **D2.** Some ZFS data can't be saved yet: other boot environments and ZFS
  volumes.  Should the backup go on without them, say so, and end PARTIAL?
  *Recommended: yes*, rather than refusing the many PCs that have old boot
  environments.
- **D3.** May the first version leave out encrypted (GELI) disks, refusing
  them clearly, with GELI as the next step?  *Recommended: yes.*
- **D4.** Which testbed may be erased for the one real run?  *Recommended:
  x13*, if it still runs FreeBSD then.

## What was checked, 2026-12-27

On chopin, in throwaway QEMU guests, with a FreeBSD 15.1-RELEASE-p8 rescue
image (dev.20261227.59f522a) on a virtual USB 2 stick.  Everything was deleted
afterwards.  A power cut was QEMU killed with SIGKILL, the stick a raw file.

| Check | Result |
|---|---|
| Add slice 4 with the root mounted | works; one sector written; entries 1 to 3 and boot code unchanged |
| Boot with slice 4 | UEFI and BIOS both boot |
| Power cuts, soft updates on, with or without the journal (11 cuts) | the files just written were lost every time |
| Power cuts, soft updates off (2 cuts) | no file lost; step 3 must repeat this many more times |
| Read-only open of UFS, ZFS, GELI | 0 writes each |
| Backup of a UFS guest to slice 4, 3.9 GiB in 29,006 files | 12.5 s; `check --read-data` passes |
| Restore of it with `bko-holt load` to a blank disk | done twice; the second disk boots to its login by BIOS (the first was spoilt by the lab's own kill, see section 9) |
| `mtree` of the source and the first restored tree | the same but for UFS's own journal file, the root folder's and `/var/log`'s times, two sockets, and load's log |
| New image over the stick | the old backup is found and passes the check |

Not checked: a real stick; ZFS and GELI from backup to restore; ACLs and
extended attributes in that comparison; `zpool import -f`; Linux reading the
slice; the loader's menu entry; bko-rescue with slice 4; compression levels.
The GELI check used a disk made for it, with a key file, not a passphrase.
