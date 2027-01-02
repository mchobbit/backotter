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

1. Boot the PC from the stick, and pick **Back up this PC** in the first menu
   (freebsd-boot-screen.md; key `U`), as on Linux.
   Or, once BackOtter runs, pick `5) Back up this PC to this stick`
   in the console's menu: Tab and then `s` on bko-rescue's first screen opens
   a shell, and `menu` there opens that menu.  (A new stick's first screen
   starts in a text field, which would take the `s` without the Tab.)
2. The stick shows what it found: the system, its disks (model, serial,
   size), the used space, the room on the stick, and what won't be saved.
3. Type a backup password, twice on the first run, once later.  A wrong one
   can be typed again twice; then the run stops, with nothing written.
   Ctrl-C at the question stops it too, and the result says "stopped by you
   (Ctrl-C)", as anywhere else in the run.
4. The confirm screen names the disks and says what happens to partition 4.
   Where it is longer than the screen it stops at each page, and then says the
   disks, the stick and partition 4 once more, above the question.
   Type `YES`.  Until here nothing has been written.
5. The backup runs, then the read-back check.
6. The result is `PASS`, `PARTIAL` or `FAIL`, and one line says where the
   run's log is: in the run's folder on partition 4, or in memory when the
   stick is gone.  A run that wrote nothing has no such line.  After PASS,
   Enter powers the PC off; `r` reboots, `m` opens the menu.

### Restoring

1. Boot the PC from the stick.  bko-rescue starts, as today.
2. It lists the backups on this stick by computer and date.  Pick one and
   type its password.
3. Pick the target disk and confirm as bko-rescue asks today.
4. After success, take the stick out and reboot.

The console's menu also has `6) Restore this PC`, which starts bko-rescue.
It has the name that the Linux stick's item 6 has.

### Where it differs from Linux

- There is no plain-text restore program like `bko-stick-restore`.
- Partition 4 can't be written by a Linux PC (section 2).
- On a BIOS PC whose own disk is encrypted for booting (GELIBOOT), the
  stick's loader first asks for that disk's passphrase, before our menu.
  Pressing Enter on an empty answer goes on **[lab]**.  The README and the
  backup's first screen say so.  A UEFI boot didn't stop there **[lab]**, so
  the screen says it only where `machdep.bootmethod` is BIOS.

### How the menu entry works

Built in step 6 (2026-12-28), and joined the same day with BackOtter's boot
screen, which was made at the same time.  The boot screen's row came on
2027-01-01 (user: "Build the row", and make the stick's use the same as the
Linux stick's).

- **The row** "Back up this PC" is the second one on BackOtter's boot screen,
  as on the Linux stick.  Item 5 of the console's menu does the same later.
  bko-rescue has no row for it: its shell opens that menu.
- **What both loader menus run** is `M.boot()` in
  `stick/freebsd/loader/backotter-backup.lua`.  It sets `bko.stick-backup=1` in
  the kernel's environment and boots, not single user.  If the boot fails, it
  takes the variable away again: whatever is started next is no backup.  The
  default, by Enter or where a countdown ends, stays the rescue.
- **The entry in FreeBSD's own menu** is for when the boot screen can't come.
  The image's `/boot/lua/loader.lua` loads `/boot/lua/local.lua` by itself, after
  `loader.conf` and before the menu, and that puts the boot screen in the menu's
  place first and then adds this entry to FreeBSD's menu.  It is the second
  line there, key `U` (`B` and `R` are FreeBSD's), as on the boot screen.  The first line is called
  "Boot BackOtter rescue".  If adding it fails, FreeBSD's menu comes up
  without the entry.
- **The console** (`stick/bsd/console`) reads the variable with `kenv` and
  starts the backup once per boot, on the primary console only: the first name
  in the sysctl `kern.console`.  The release image's is the screen (`ttyv0`).
- **The first screen** of bko-rescue also shows the stick's backups when the
  stick knows other machines: a row below those.
- **What was typed during a backup** is forgotten before the result's
  question, on the Linux stick too: after PASS, Enter powers the PC off.
- **The other consoles** show the menu while a backup runs, and say on which
  console.  They don't start bko-rescue, whose look for backups would mount
  partition 4.  A backup is known by its lock.  A look for backups takes the
  same lock, so the texts name both.
- **Before a backup** the console runs `bko-holt store release --all`.  It
  puts away the mounts that looks for backups left, and refuses while a
  restore reads one.  Then the backup isn't started.
- **Items 5 and 6** are there where the system is FreeBSD and has
  `bko-stick-backup`.  All the other sticks keep `Choose [1-4]`.
- After PASS: Enter powers off, `r` reboots, `m` opens the menu.  After
  PARTIAL or FAIL: Enter opens the menu, `r` reboots, `p` powers off.
- **bko-rescue** lists the backups by `bko-holt store scan`: backup-store.md.

### What the console's menu says

- **The disks**: for each its name, size, "USB" and model, and "(this stick)"
  behind the one that the running system's root is on, so that nobody takes
  the stick for the PC's disk.  The facts are what the kernel knows already
  (`kern.disks`, `mount`, `kern.geom.conftxt`, `geom disk list`,
  `camcontrol devlist -v`): no disk is opened for them.  They get 5 seconds.
  What isn't known by then is left out, and the menu comes all the same.
  Only FreeBSD's list has this; the other BSD sticks and illumos' keep names.
- **Below the disks**, "Running from this stick: leave it plugged in.": this
  stick always runs from itself, never from memory.
- **Items 3 and 4 while a backup, or a look for backups, runs on another
  console** ask first, with the words of the Linux stick: "A backup is running
  on ttyv0.  Stopping it now leaves it unfinished." and "y: reboot all the same
  Enter: back to the menu" ("power off" for item 4).  Only a typed `y` goes on.
  Whose run it is comes from its lock, and what and where from `ps`.  A restore
  that bko-rescue runs on another console takes no lock, so it isn't known
  here, and isn't asked about.
- **A key that isn't on the list** brings "That isn't on the list." above the
  next question.  This one is true of every BSD stick's menu.

## 2. Partition 4's file system

**Recommendation: UFS2 without soft updates and without a journal, straight
in the slice (no BSD label inside), named `BKOBACKUP`, mounted `noatime`.**

### Why not soft updates

This reverses the obvious choice.  Step 3 repeated the first lab's test, 24
power cuts for each variant, at 0.2 to 40 seconds.  A guest wrote small files,
each with `fsync`, and said so on the console once `fsync` had ended.  A file
it had named and that was gone or wrong afterwards counts as lost **[lab]**:

| UFS2 variant | Files | Named | Lost after `fsck_ffs -p` | Cuts where `-p` gave up | Lost after a full repair |
|---|---|---|---|---|---|
| soft updates | each in a new folder | 13,653 | **13,653** | 0 | - |
| soft updates + journal | each in a new folder | 12,495 | **12,495** | 0 | - |
| soft updates | in 7 old folders | 15,735 | **3,806** | 0 | - |
| soft updates + journal | in 7 old folders | 14,911 | **3,332** | 0 | 3,332 |
| soft updates | new folders, and `fsync` of every folder up to the root | 9,499 | 0 | 0 | - |
| soft updates + journal | the same | 11,626 | 0 | 0 | - |
| none, as `newfs` makes it | each in a new folder | 15,004 | 0 | **16** | **1,679** |
| none, as `newfs` makes it | in 7 old folders | 13,667 | 0 | **6** | **583** |
| **none, every inode prepared** | each in a new folder | 13,851 | 0 | 2 | 0 |
| **none, every inode prepared** | in 7 old folders | 14,588 | 0 | 0 | 0 |

A backup program makes the repository's folders once and then only writes
files into them, so the last line is the usual case.

**Why soft updates lose synced files.**  It isn't a fault of the lab: the
files' names were missing from the raw stick before any fsck ran.  With soft
updates, `fsync` of a file writes the file and its name in its own folder.  It
doesn't write the names of new folders further up.  Those follow about 30
seconds later for each level, and `sync` doesn't wait for them.  Until then
nothing leads to the file.  A folder that has grown has the same gap, which is
why files in old folders are lost too **[lab]**.  Syncing every folder up to
the root closes it, but rustic doesn't do that.  Afterwards `fsck_ffs -p` calls
the file system clean, so nobody is told.

**Why "none" alone isn't enough.**  `newfs` prepares only the first 256 inodes
of each cylinder group, and the kernel prepares the others when they are
needed.  How far it got is written late when soft updates are off.  After a
cut, fsck takes every inode past the old mark as unused.  `fsck_ffs -p` then
gives up, and the full repair deletes the files.  The first bad inode was
number 257, the first one past the mark **[lab]**.

**So the program runs** `newfs -O 2 -c 32768 -i 524288`: groups of 128 MiB with
256 inodes each, all prepared by `newfs`.  A slice of 4 GiB then has 8,192
inodes and one of 53 GiB about 108,000; a backup needs a few.  This was
added in step 3, and accepted.  The program gives the number of free inodes
before the `YES` and while partition 4 is mounted; step 5 refuses or warns
when a backup could run out of them.

In the 2 cuts where `-p` still gave up, a folder was being made at that very
moment.  The full repair lost no named file there.

Details for the builder:

- `newfs` on 15.1 turns soft updates on unless told otherwise.  `newfs` then
  `tunefs -n disable` turned them off **[lab]**.  The program reads the flags
  and the number of inodes back, and refuses to go on if they are wrong.
- Folder writes are then synchronous, so creating many files is slower.  The
  times are in "What step 3 measured".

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
clean can't be mounted for writing anyway, unless soft updates are on
**[lab]**.  If that quick repair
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
  `stick_id`.  bko-rescue needs no entry and writes none: it reads the
  backups through a `gnop` device at that place (backup-store.md);
- any other file system: refused, unless `--wipe-old-backups` is given, which
  the confirm screen names;
- a `BKOBACKUP` with another signature beside it, or larger than its place:
  refused as BackOtter's own damaged backups.  `--wipe-old-backups` gives them
  up too, with the same warning.  It never wipes backups that the program
  recognises and can use;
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
3. Write `stick_id` to `stick.json` on slice 3 if it has none.  A
   `stick.json` that a power cut took away in the middle of its rename is
   written again from `stick.json.new`.
4. Add the slice.  Read sector 0 back: only entry 4's 16 bytes may differ.
   Otherwise take the entry out again with `gpart delete`, compare, and stop:
   only if `gpart add` ran, and the disk's name, serial, model and size are
   still the stick's.
   The saved sector is never written back from the running stick: FreeBSD
   refuses to write to a disk whose root is mounted, and with
   `kern.geom.debugflags=16` the write works but the running system loses its
   root **[lab]**.  If `gpart delete` doesn't help, the program names the saved
   copy and how to write it back on another computer.
5. Clear the first and the last MiB of the slice, `newfs`, turn soft updates off, check the flags, mount, write the marker.

**A stopped run** is finished by the next one when slice 4 is at the exact
place and holds nothing, or an empty `BKOBACKUP` without a marker.  The
confirm screen says so.  Anything else is refused.

**After a new image**, `stick.json` has a new `stick_id` and the marker still
the old one.  Before the entry goes back, slice 3 gets
`backotter/stick-backup/keep-backups.json` with the new ID; it goes once the
marker has that ID, at the latest in the next run.  So a run stopped in
between is finished by the next, and a marker of any other stick is still
refused.

**Known fault, not fixed for now** (user, 2026-12-27; stick-promises.md, W6 and
N11).  When the main superblock of a `BKOBACKUP` is damaged, the program sees
nothing in its place, and formats it after the `YES`.  What a repair would need
was tried and is on the branch `feat/fsb-slice-sb`, not reviewed:

- `newfs` with our options puts copies of the superblock at sector 192 of the
  slice and then every 262,144 sectors (128 MiB) **[lab]**;
- an unfinished `newfs` leaves the number 0x19960408 in the main one, so it can
  be told from damage **[lab]**;
- `fsck_ffs -y -b SECTOR` puts the main one back from a copy, and switches soft
  updates on again **[lab]**.

The slice ends at 2 TiB on larger sticks, MBR's limit.  It has at least 4 GiB,
so a stick needs 8 GiB (8.6 GB): one sold as "8 GB" has about 7.45 GiB and is
refused.  The program says "use a 16 GB stick or larger", and the README must
too (step 6).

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

**Built (step 2):** `bko-holt source open` and `source close` on the FreeBSD
stick (`holt/src/source/freebsd/`; holt-json.md, "On FreeBSD").  It finds the
PC's disks and its one system, opens it at `/mnt/bko-src`, and closes it
again, also after a refusal, a stop signal or a killed run.

Settled or corrected while building it:

- **Which disks are internal.**  USB is told by the disk's attachment
  (`umass`), a memory card by its description.  What can't be told counts as
  internal, and is then refused by name if it isn't the PC's.  A disk in a
  Thunderbolt or eSATA case therefore counts as internal: disconnect it.
- **RAID is found by its metadata**, not by asking GEOM.  The stick's
  `loader.conf` turns graid off and gmirror isn't loaded, so neither shows
  in the GEOM tree.  The last sectors of each disk and partition say what
  they belong to.
- **A pool with a missing disk** (W16 of stick-promises.md): a mirror or raidz
  that still has all its data is opened read-only as it is, named in
  `degraded`, with a warning, as on Linux.  One that ZFS can't open is
  refused.
- **Swap partitions** are looked at too, but only for GELI and RAID.
- **What the PC mounts at its start** is worked out as its own start scripts
  do it: `/`, fstab, the running boot environment's own datasets, `zfs mount
  -a`, then fstab's `late` lines.  Pools count when they hold `/` or are in the
  PC's `zpool.cache`; another pool on its disks is refused.
- **ZFS after a crash**: a UFS that wasn't shut down properly is refused, but
  a ZFS pool doesn't show it: a running FreeBSD never exports its root pool,
  so the label always says "active".  The open can't warn about the last few
  seconds; only a general remark on the screen can.
- **`-f`**: added only when ZFS says that another system used the pool last:
  one whose host ID isn't the stick's, as a PC's with its own `/etc/hostid`
  can be.  Read-only it writes nothing on FreeBSD either **[lab]**.
- **Names**: `/dev/nvd0p4` in the fstab of a PC upgraded from FreeBSD 13 is
  `/dev/nda0p4`, by the stick's own link, and only with one NVMe disk.
- **Names with a space or an accent** (`tank/My Files`) work, for datasets
  and for fstab's lines (`\040`).  `mount -p` can't show them: it prints a
  space as it is and an accent as a broken letter **[lab]**.  So bko-holt
  writes those lines again from the kernel's own table, getfsstat(2)
  (`holt/src/fsstat.rs`), for the open and for every dump, live ones too.
  Without such a name the text is used as it is.  A restore of such a
  dataset and of such a UFS line works and starts **[lab]**; `load close`
  finds them by `mount`'s words then.  Refused by name: a mount
  point with a tab, a line break or bytes that aren't UTF-8, and an fstab
  name written in another of vis(3)'s ways (`\s`), with the advice to
  write `\040`.
- **A mount point that is a link** (`/home` to `/usr/home`) is followed
  inside the tree.
- **Another root set for the loader** (`vfs.root.mountfrom`; without that,
  `rootdev` and `currdev`) is refused.  It is looked for once everything is
  mounted, as `/boot` may be a file system of its own.  In `loader.env`,
  `rootdev`, `currdev` and `uefi_rootdev` count beside a
  `vfs.root.mountfrom` too: they choose which `/boot` is read.
  - **`disk0p2`**, the loader's own name for a partition, is compared with the
    root's by the partition's number on a PC with one internal disk.  With
    more disks, or a number other than `disk0` before the root's own partition
    number, it can't be told which disk is meant: refused.
  - **What is read** (`holt/src/other/loaderconf.rs`, as config.lua does):
    `/boot/defaults/loader.conf` and every file or directory that
    `loader_conf_files`, `loader_conf_dirs`, `product_vars` and
    `local_loader_conf_files` name, in whichever file they are set; the
    `loader.env` in `/efi/freebsd` of each internal EFI partition;
    `/boot.config` and `/boot/config`; and `/.mount.conf` in the root, by
    which the kernel goes on to another root.
  - **Refused too**, as it can't be told what they start: a file there that is
    a Lua program; a loader command that sets a root or a list of files, or
    that isn't one of those known to choose nothing (`set`, `autoboot`, `load`,
    `echo` and the like), in `exec=`, or in `NAME_before`, `NAME_after` or
    `NAME_error` of a module that is loaded; a `/boot.config` that names a
    loader or a disk; `.ask` in `/.mount.conf`; `uefi_rootdev`; a line
    for any of these with more than two quotes, which the loaders up to
    FreeBSD 14.3 and MidnightBSD's read otherwise than 15's; and two files
    of one directory that disagree (they are read in no fixed order).
  - **Not read**: the loader's own programs (`/boot/lua`, `/boot/loader.rc`).
    `/boot/lua/local.lua`, which is the user's, is named in a note.  Nor the
    UEFI variables: the PC's boot order, and `LoaderEnv` and `NextLoaderEnv`,
    which name other files on the EFI partition; nor `nextboot.env` there.
    Nor what a person types in the loader's menu.
- **Another root for one start only** (`nextboot`): the usual one is opened,
  and a warning says so.  `/boot/nextboot.conf` counts unless its switch,
  `nextboot_enable`, is NO: in its first line, or on ZFS in the pool's label.
- **A boot environment for one start only** (`bectl activate -t`): the usual
  one is opened, and a warning says so before the YES.
- **A mirror with one half on a USB disk**: the import is told to use the
  internal disk only, but the kernel finds the other half by its ID, on any
  disk **[lab]**.  So after the import each device of the pool must be on an
  internal disk; else it is refused by name: disconnect that disk.  Nothing
  was written to it: the pool is open read-only.
- **Swap of a missing disk**: when a pool lacks a disk, fstab may still name
  that disk's swap, or the disk that is left has another number now.  Such a
  swap line has no device in the dump, with a warning (in the open's notes
  too), and doesn't stop it: the PC starts without it too.  Only a line that
  the missing disk explains: its name is that of the disk in the pool's
  label, or of a disk here that has another name now, or its label has the
  same number (`gpt/swap1` beside `gpt/zfs1`).  Any other is refused.
- **Closing undoes its own mounts only.**  Each is recorded with its source
  and the file system's ID, compared before the unmount and looked
  for after it.  What a person mounted over one, or from the pool at another
  place, is named and stops the close: `zpool export` would unmount that too
  **[lab]**.
- **Closing after a backup**: `zpool export` right after ZFS's own unmounts can
  say "pool is busy", as ZFS lets go of them a moment later; the next try
  works **[lab]**.  So close unmounts each file system itself, last first, and
  tries a busy pool five times, a second apart.  What really holds one (a
  program, a nullfs mount, a snapshot looked into) is named, and nothing is
  forced.  While a program has a ZFS volume open, `zpool export` waits without
  a word **[lab]**, so close looks for that first.
- **A disk without a GPT**: refused when it has a UFS or a BSD label; a ZFS
  pool on whole disks is taken.

### The layout dump

`bko-holt dump` must describe the PC, not the stick.  Two ways were tried:

- **In a chroot**: fails; `mount -p` shows the stick's paths **[lab]**.
- **In a jail on the tree**: works for UFS with today's bko-holt.  The backup
  then restored and booted **[lab]**.  For ZFS it fails: a jail sees no pools
  **[lab]**.  It would also run the PC's own, perhaps older, tools.

**Built (step 1):** dump's FreeBSD part has a "source tree" mode, as Linux has
(`SourceChroot`): `bko-holt dump --altroot /mnt/bko-src`
(`holt/src/other/tree.rs`).  It runs the stick's tools outside, reads files
under the tree (a link there never leads out of it), and takes the tree's
prefix off every mount point.  One way for UFS and ZFS.  The jail stays the
fallback for UFS.

What the caller must do first, or the dump refuses:

- mount the system's `/` at the tree, and everything the system itself mounts
  at its start under it: fstab's lines; the ZFS datasets of `zfs mount -a`;
  and, each by its name, the datasets below the started boot environment with
  `canmount=noauto` and a real mount point, which `zfs mount -a` leaves out;
- import its pools with `-R` at the same directory: the one it starts from and
  those its `zpool.cache` lists;
- mount nothing of another disk outside the tree.

The rule behind the ones below: whatever the PC mounts at its start is
described rightly, or refused by name.  Nothing passes in silence.

- **The stick's own disk** is left out by itself: it is the disk under the
  rescue system's own `/`.  If that can't be told, dump refuses.  It also
  refuses when something of the stick is mounted in the tree, or another disk
  outside it.  Other disks that aren't the PC's (USB, SD) are the caller's to
  leave out, with `--exclude-disk` or `--only-disk`; one that has something
  mounted in the tree can't be left out.
- **ZFS datasets**: what the PC mounts at its start is what `rc.d/zfs` and
  `rc.d/zfsbe` mount, when `zfs_enable` is set: each dataset with
  `canmount=on` and a real mount point, and each below the started boot
  environment whose `canmount` isn't `off`.  One of these that isn't mounted
  at its place in the tree is refused by name, except in a boot environment
  that isn't started (a warning names it), and except where the PC can't
  mount it either: its mount point is missing in a read-only dataset.  Any other dataset (D6:
  `canmount=noauto`, no real mount point) is never refused: the dump gives it
  as a live one does, `"mounted": "no"` beside its `canmount` and
  `mountpoint`, even when the opener has it mounted somewhere to look into
  it.  The backup command tells them by these three fields.
- **Pools**: one that the PC imports at its start (its `zpool.cache` lists it)
  and that isn't imported is refused by name.  Any other pool gets the same
  warning as in a live dump.
- **fstab**: disk names can differ between the stick's boot and the PC's own
  (`da0` becomes `da1`).  Each line is told for sure or refused by name, never
  guessed.  Refused are:
  - a device that isn't here, or that dump can't resolve (`/dev/diskid/...`);
  - one that isn't what is mounted at that place;
  - a label that two disks have (installers name each disk's `swap0`), that
    only a disk left out has, or that GEOM has on another partition;
  - a `da` name that nothing confirms, and an NVMe disk's `nvd` name or an SD
    card's name when there are several such disks and nothing confirms it.

  What confirms a name is the PC's own word: the path in a ZFS label, or the
  `/` that was found by the same name as fstab has.  `noauto` lines are never
  refused; one that can't be told has no device.  `failok` excuses a device
  that isn't here, and nothing else.
- **`nvd` names**: FreeBSD 14 and later call an NVMe disk `nda0` and keep
  `nvd0` as a link to it.  A PC upgraded from 13 may still have `nvd0` in its
  fstab: dump follows the link.
- **Links in the tree**: a mount point such as `/home`, a link to `usr/home`,
  is followed inside the tree first.
- **os-release**: `/etc/os-release` points into `/var/run` and is made anew at
  each start, so the file on the disk may be old or missing.
  `freebsd-version` alone isn't enough: it gives no name or ID, and GhostBSD's
  version comes from its own `ghostbsd-version`.  So dump makes it as the
  system does: from the tree's `/etc/rc.d/os-release` and that version.  The
  file on the disk is the second choice, for a script dump doesn't know; with
  neither, dump refuses.
- **Kernel version and architecture**: read from the tree's kernel file, never
  from the stick.  Which kernel that is comes from `loader.conf`, the files of
  `/boot/loader.conf.d` and `loader.conf.local`.
- **Host ID** (it decides the warnings about pools of another system): from
  the tree's `/etc/hostid`, as `rc.d/hostid` makes it.
- **BIOS or UEFI**: a boot entry that names the PC's EFI partition; else the
  one kind of boot code its disks have; else its last start
  (`/var/run/dmesg.boot`); else how the stick started.  The dump's
  `boot.loader.evidence` says which.  The stick's own boot entries are left
  out of `boot.efibootmgr`.
- **Read-only**: `ro`, `noatime` and the pool's `altroot`, `readonly` and
  `cachefile` are the opener's; the dump gives the system's own.
- **Swap** is what fstab turns on, volumes (`/dev/zvol/...`) included, and the
  volumes with the property `org.freebsd:swap=on`.
- **GELI**, on a partition or a whole disk, is refused by name until step 8.

Offline against live, the same system each time **[lab, 2026-12-27]**: UFS by
BIOS, UFS by UEFI, and ZFS, each with the stick started by UEFI and by BIOS.
Only these fields differ:

| Field | Why |
|---|---|
| `/dev` (devfs), memory, network and nullfs file systems among the mounts | only the running system has them; their fstab lines are in both |
| order of the ZFS mounts | `zfs mount -a` mounts in no fixed order, live too |
| used, free and available space | a running system writes; a read-only pool doesn't count its own space, so the allocated size comes from its datasets, as on Linux |
| `alloc_space` of the pool's vdevs | a read-only pool doesn't give it |
| first line of `boot.loader.evidence` | says how BIOS or UEFI was told |
| `boot.efibootmgr` | the machine's NVRAM as the stick sees it, without `BootCurrent` and the stick's own entries; none when the stick started by BIOS |

load's plans from both dumps were the same for the UFS BIOS system and the ZFS
one.  The PC's disk images kept their SHA-256.

### What each version takes

| Found on the PC | First version | Later |
|---|---|---|
| One FreeBSD on UFS, GPT | yes | |
| One FreeBSD on ZFS, one or more disks in the pool | yes | |
| ZFS pool with a missing disk, all data there | yes, with a warning, and marked (W16) | |
| ZFS pool that lacks a disk it needs | refused | |
| GELI under UFS, ZFS or swap | refused | step 8 |
| ZFS's own encryption | refused | after GELI |
| Swap | noted, not read | |
| gmirror, graid, gstripe, gconcat, gjournal | refused | only once load makes them |
| MBR disk with a BSD label inside | refused | when dump and load are shown to handle it |
| A file system the system doesn't mount, not ZFS | refused | |
| A ZFS dataset the system doesn't mount at start | named; PARTIAL if it holds files (D6); folders alone, where others are mounted, are none | |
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
because data is missing.  `source open` lists each of these in `unmounted`, and
its `partial` says which of them count.  Snapshots get a warning only, as on Linux.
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
| MidnightBSD 4 | refused by name, for now | bko-holt supports it on its own system; from the stick nothing was built or tried (below) |
| Any other | refused by name | dump's list decides, not a second list |

The stick's own ZFS must be at least as new as the PC's.  A pool with features
the stick doesn't know is refused with that reason.

**What MidnightBSD would take**, by reading the code (2026-12-28; not tried):

- `source open` must take the ID, and know MidnightBSD's own partition types
  (`disks.rs` knows only FreeBSD's): today its boot partition would count as
  data of an unknown kind, and the backup would end PARTIAL.
- `dump --altroot` (`tree.rs`) makes os-release anew as the PC's `rc.d` script
  does.  It knows the commands `freebsd-version` and `ghostbsd-version`, not
  `midnightbsd-version`.
- The stick's kernel calls an NVMe disk `nda0`, MidnightBSD's calls it `nvd0`.
  The name table for that exists; it needs a test with MidnightBSD's dump.
- Boot code: the restore must take MidnightBSD's own from the restored system.
- Guests: UFS and ZFS, a backup from the stick, a restore that boots, and the
  comparison of the two systems.  Its restore output needs the user's approval.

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
can leave folders out, as on Linux, or use a larger stick.  "Growth" compares
like with like: each backup notes what its files took on the PC's disks
(`backup.used_bytes` in system.json), as rustic-bko's own count of a snapshot
is uncompressed and ZFS's isn't.  It compares the same folders, too: one that
the last backup left out and this one doesn't is new, all of it.

What a run that was cut off stored stays, and is used again (D22): it is taken
off the estimate, if this run saves all that that one did, and `rustic-bko repair index` lists it before the backup.

**Time.**  The user's stick wrote 4.4 MB/s on 2026-12-27.  At that speed
10 GB takes about 40 minutes and 100 GB over 6 hours.  So:

- after the `YES` the program writes a 64 MiB test file, times it, deletes it,
  and says about how long writing takes, for the most it should have to write;
  how far it is and what is left show as it goes;
- under 10 MB/s it says a USB 3 stick or drive would be much faster;
- a stronger compression could save writing time.  In the lab 979.5 MiB of
  new data became 365.1 MiB at the default level.  Other levels weren't
  measured; keep the default until step 7 does.

**Password.**  Typed without echo, kept in a RAM file of mode 600, never on a
command line or in a log.  A later run opens the repository with it before
any write, so a wrong one stops there.  A lost password can't be recovered;
the first run says so.  At the PC's own screen it says that the keyboard is the
US layout, as Linux does.  What is typed must be UTF-8, or it is refused:
changed, it would be a password that nobody knows.

**Backup and check.**  `rustic-bko backup --set-atime yes --as-path /` with
`RUSTIC_STRICT_EXIT=true`, the layout as `/.bko-holt/system.json`, tag
`bko-unchecked`.  Then `check --read-data`, `system.json` read back and
compared byte for byte, and `bko-holt snapshot-layout`.  Only then does the
tag go.  The slice is unmounted and mounted again before the check, so that
it reads the stick and not memory: on a store of 436 MiB the check read
443 MiB from the stick, by QEMU's count, and a pack damaged there failed it
**[lab]**.  While either step runs, a line says how far it is, every 4 s.  Once
it ended well that line says all of it, "100%"; the check's numbers there are
rustic-bko's own, so one that had read less couldn't say so.

rustic-bko ends with 0 when a folder has a name whose file isn't there, and
only warns.  So its warnings are read as well: that one is a file missing by
name, those known to mean nothing are passed over, and any other makes the
backup PARTIAL in its own words.

**How the stick is asked.**  The rules and the words are the Linux stick's
(stick-backup.md on the branch `feat/linux-stick-screens`, `456d4387f`).  Three
times the stick gets the SCSI command to write out its own memory (SYNCHRONIZE
CACHE): after the `YES`, before the first write; after the saving, once
partition 4 is unmounted and before the check reads it back; and at the end.
FreeBSD sends that by itself only when the whole disk is closed, and the
stick's own system still runs from it.  Its answer:

- **Done**: the run goes on.
- **No such command** (any ILLEGAL REQUEST, but not one of an earlier command):
  the run waits 10 seconds by itself before the check and at the end.  The
  result, still PASS, has the line "This stick can't confirm that it has
  everything.  This run waited 10 seconds for it at the end."  After any "done"
  in this run it is a FAIL: one of the two answers isn't so.
- **No clear answer**: it was reset, it is busy or not ready, the command was
  aborted, an error on the bus, or no answer in time.  The stick is asked again,
  five times in all, a second apart, and the screen says so.
  - After the `YES`: the same answer each time, and at least twice, may be a good
    stick's that hasn't the command.  A reset is no answer: it is left out when
    they are compared, and a stick that gives only resets stops the run.  The run
    says "This stick can't confirm that it has saved everything" with the
    answer, and asks whether to go on; Enter stops.  Without a terminal it
    stops, unless it has `--accept-unconfirmed`.  Where it goes on, that very
    answer counts as "can't confirm" from then on, with the same two waits, and no
    other.  Answers that differ stop the run.
  - Later: a FAIL, unless the stick says "done" in the end.  That counts before
    the read-back.  At the end, what was written last is then read back too
    (below).
- **The stick's own error** (medium, hardware, or any error of an earlier
  command): the run stops at once, with a FAIL if it wrote something.  The stick
  isn't asked again, as it says that only once, and its next answer could be good
  with the data lost.

A stick that hangs: no more tries after the `YES` once 30 seconds are over (10
for each answer, and it is asked twice at least), later after 2 minutes (60 for
each answer).  `camcontrol` gets 30 seconds more to end by itself.  So it takes
at most about 1½ minutes after the `YES`, and about 3½ later.  After 3 seconds
the screen says "Waiting for the stick to answer (up to 2 minutes)", or 4.  For a
disk that the kernel asks, no limit is known, and the line names none.

It is asked with `camcontrol cmd`, which asks once and shows the stick's answer.
The kernel's own flush (`DIOCGFLUSH`, da(4)) isn't used for a stick: it asks
once more by itself after an error, and passes on only the last answer, as a
plain number; and it says "done" without asking where it believes that nothing
was written, or once it has found that the stick has no such command.

**Where FreeBSD can't tell the answers apart** (read in 15.0's `scsi_da.c`,
`umass.c` and `usb_msctest.c`):

- A USB stick that failed this command when it was plugged in isn't given it
  again.  The kernel answers "no such command" for it (code 24h), whatever the
  failure was.
- A stick that says that the command failed, and then, asked why, that there is
  no error (NO SENSE): the kernel makes "done" of it.
- A stick that hangs, an error on the bus and a stick pulled out look alike:
  "request completed with an error".  The run then looks whether the stick is
  still there.
- An SD card in a card slot, or another disk that isn't a SCSI one, is asked
  through the kernel.  Its errors don't say whether they may pass: each is
  taken as the disk's own.  A disk that has no such command gets the 10 seconds;
  the Linux stick takes the kernel's word for it there.  Before partition 4 is
  made there is nothing to ask it through.
- An error that the stick reports to an ordinary read or write goes to the
  kernel, which may try again and say nothing.  Before the read-back, that finds
  what was lost.

**What is guaranteed:**

- Where the stick has that command, a backup is marked as checked only after the
  stick said that it has all of it, and all of it was then read back.  The
  README, `backups.txt`, `restorable.json` and the PASS in the log on the stick
  come after that mark.
- PASS and PARTIAL on the screen say also that the stick then confirmed the mark
  and the rest.  Where it didn't say so at the first try, or can't, what was
  written last is read back from the stick as well, and must be the same: the
  mark (the files in `repo/snapshots`), `restorable.json`, the README,
  `backups.txt` and the machine's other texts, and this run's log.  A stick that
  was reset may have lost some of it, and say "done" all the same.  Partition 4 is
  mounted read-only for that; FreeBSD keeps nothing of it in the PC's memory once
  it is unmounted.  If it can't be read, that is a FAIL too, and says why.
- If that last confirmation fails, the screen says FAIL and the exit status is
  1.  The mark and the log's PASS may be on the stick all the
  same.  They are then true of the backup itself, which was confirmed and read
  back before; what was written after it isn't confirmed.
- Of a stick without the command, or one whose unclear answer the person agreed
  to, the run has only what the kernel reports and what it reads back.  That may
  come from the stick's own memory.
- Nothing can say what a stick doesn't report, or what it loses later.

**The command** (`bko-holt stick-backup`; `bko-stick-backup` on the stick):

| Option | What it does |
|---|---|
| `--dry-run` | every check, what it would do, no write (W11) |
| `--exclude FOLDER` | leaves out what is in FOLDER; PARTIAL (W12) |
| `--leave-empty PARTITION` | goes on without a partition that it can't save; PARTIAL (W12, W15) |
| `--leave-out POOL/VOLUME` | says that you know this ZFS volume's contents aren't saved; they never are (W5) |
| `--try-anyway` | goes on when it may not fit (W13) |
| `--accept-unconfirmed` | goes on with a stick that gives the same error each time it is asked to write out its own memory (W3) |
| `--wipe-old-backups` | writes over something else, or over damaged backups, in partition 4's place (N11) |
| `--password-file FILE` | the password, from a file in memory only |
| `--poweroff` | turns the PC off after PASS or PARTIAL |

Without a terminal it needs `--password-file`, and `YES` on standard input.

The order: the stick; the PC's disks; the dump; load's own plan of it (W14);
the older backups, read-only, and the password; the room, with the choices
(leave a folder out, try anyway, stop); a new password; the confirm screen;
`YES`; partition 4; speed; backup; check.  Older backups that a new image left
without a table entry are looked at through gnop(4), so that a wrong password
stops before the first write there too.

What it holds on to: a lock, so that no second run starts (exit 2); it is held
too while a command of a killed run still works.  A run after a killed one
first unmounts and closes what that one left.

**On a terminal**, as Linux does it:

- Long lines are folded at words, to the terminal's width, or 80 columns where
  it doesn't say; never within the name of a device, a path or a command to
  type.  The log, a file and a pipe get them whole.
- A confirm screen longer than the terminal stops at each page ("Enter: go
  on").  Then this PC, its disks, the stick and its partition 4 come once more,
  so that they are on the screen with the question.  Where even that is too
  long, the PC's disks and the ones left alone are named without their models,
  and where that is too long still, only counted ("12 disks, named above").
  What counts is the rows on the screen: a name or a command longer than the
  terminal is wide takes several.  A terminal that doesn't say how high it is
  (a serial line) gets no pages.
- Keys typed ahead answer no question: they are dropped before each password,
  the `YES`, each page and each numbered question.  Answers that come through a
  pipe count.
- What is typed doesn't show from the start until the last password is known,
  but for the answers to numbered questions; so neither does a password typed
  too early, nor while a wrong one is being tried.  (With `--password-file`
  nothing is hidden.)  The terminal is put back as it was before the confirm
  screen, and however the run ends before that: an error, a stop, a second
  Ctrl-C, a panic in the program.  `Ctrl-\` stops the run as Ctrl-C does, and
  Ctrl-Z does nothing, in the whole run: a stopped one would hold the disks.
  Only the signals that no program can act on (`kill -9`, `kill -STOP`) leave
  it; `stty sane`, or the stick's own menu, then puts it back.  The menu hides
  what is typed from the choice on, until the program takes over.
- A password is asked for up to three times.  One from a file or through a
  pipe gets one try.
- The stick is named as the PC's disks are: `/dev/da0`, model, size and serial.

**Which PC is it?**  The folder on the stick is the install ID if the PC has
one, else `root-` and UFS's own ID, or the **pool's** GUID on ZFS.  Linux
takes the root dataset's GUID.  Here an update can start another boot
environment, and the same PC would then look like another one.

**Folders you can leave out**: file systems of their own, the ones at the top,
in `/var` and in `/home`, and `/usr/src`, `/usr/ports`, `/usr/obj` and
`/usr/doc`.  Never `/etc`, `/boot`, `/usr/local`, `/var/db` or what else the
system needs.

**Tags on the snapshot**: `excluded:/FOLDER` and beside it `chosen:/FOLDER`
(you left it out: bko-rescue says so only by that tag), `excluded:DATASET`,
`left-empty:PARTITION`, `degraded:POOL`, `partial:N` (N things missing),
`restore-refused` or `restore-asks`, and `bko-unchecked` until it is checked.

**Results.**

| Result | Exit | Meaning |
|---|---|---|
| PASS | 0 | complete and checked; also with a pool's missing disk, as a warning |
| PARTIAL | 3 | checked, but the listed things are missing, or a restore will refuse or need a decision |
| FAIL | 1 | don't rely on this backup; older ones are untouched |
| STOPPED | 1 | refused, or stopped by you, before anything was written |
| | 2 | a wrong option, not root, not this stick, or another run is going on |

**Errors.**

- *Stick full*: FAIL; older backups stay, and what was stored stays (D22).
- *A stop or a failure at the last tag change*: the list of snapshots is looked
  at.  A backup that is marked as checked counts; "don't rely on this backup"
  is never said of it, unless the stick can't be unmounted.
- *`repo/` with keys or data but no `config`*: it stops before the `YES` and
  names the folder (D23).
- *Stick pulled out or failing*: FAIL; the next run repairs with `fsck -p`.
  The program speaks of damage only when `fsck_ffs` itself ran on the stick and
  gave up, and names no device that may be another disk's by then.
- *A file that can't be read*: listed, PARTIAL.
- *Ctrl-C*, and SIGTERM and SIGHUP: held back, and looked at between two steps;
  then it closes everything and ends FAIL.  A command that writes, such as
  `newfs`, is finished first.  A second Ctrl-C ends the program at once.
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
- **N3** write to external USB disks or SD cards, or back them up (it reads
  their labels and lists them);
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

**The menus** (step 6): `testvm/realworld/freebsd-menus-qemu.py` drives the
loader's menu, the console and bko-rescue's own screens on a private image.
Since BackOtter's boot screen was joined in, the script puts that aside in its
image, so that FreeBSD's menu comes; only `row` and `item5` have it in its
place.  Its cases are run by name.  Results of 2026-12-28, and of 2027-01-01 on
an image with the boot screen's own row (`full:freebsd15:uefi` and
`countdown` on 2027-01-02; `older` wasn't run again):

| Case | What it shows | Result |
|---|---|---|
| `menu:bios`, `menu:uefi` | On the serial console: the default starts the rescue and no backup; `P` (since 2027-01-01 `U`) starts the backup, once per boot, on the first console; nothing written before `YES`; keys typed while a stand-in for a backup runs don't answer the result screen | PASS |
| `row:bios`, `row:uefi` | The stick as users have it: `U` on BackOtter's boot screen starts the backup, once per boot, on the first console, up to its password question; nothing written | PASS |
| `item5:bios`, `item5:uefi` | The same stick, as the test copy has it: the countdown's end starts the rescue and no backup; Tab, `s`, `menu` and item 5 on a new stick start the backup, up to its password question; nothing written | PASS |
| `wait:bios`, `wait:uefi` | The release image's settings: BackOtter's boot screen starts nothing in 60 s, and Enter starts the rescue; FreeBSD's menu in its place starts the rescue by itself | PASS |
| `countdown:uefi` | BackShot1's stick: `bs1-to-stick`'s own code sets the 10 s on a stick with the release image's settings (on its file: no guest has python3); FreeBSD's UFS reads two other bytes and is clean; that stick then starts by itself | PASS |
| `screen:bios`, `screen:uefi` | The same as `menu` with the release image's settings, on the screen | PASS, screenshots looked at |
| `full:freebsd15-ufs:bios` | A backup from the loader's entry and one from item 5, both listed by bko-rescue; the newest restored through its own screens to a blank disk, which boots; 0 writes to the PC's disk by the backups | PASS |
| `full:freebsd15:uefi` | The same with ZFS | PASS |
| `older` | After a new image over the stick: the older backups are listed, and one is restored and boots, without a write to the partition table | PASS |

`full` and `older` also show that a backup's start gets
partition 4 back while the other console's bko-rescue reads it.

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
| 5 | `stick-backup`: room, password, confirm, backup, check, results; **built, 2026-12-28**: section 7, and the results at the end | large |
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
  backed up and the run ends PARTIAL.  Folders, at any depth, aren't files: a
  pool's top dataset that isn't mounted keeps the folder where each of its
  datasets is.  A link, a device node or a socket counts as a file, and so does
  a folder that can't be read.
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
  output; the user has approved it (2026-12-28, as the coordinating session
  reports).

Taken while building step 5 (2026-12-28), for the user to confirm.  Until then
each is the choice that protects the data best.

- **D10.** On ZFS the PC's folder on the stick is named by the pool's GUID,
  not the root dataset's as on Linux: an update that starts another boot
  environment must not make it another PC.
- **D11.** A partition that can't be saved stops the run until the person names
  it with `--leave-empty`.  The backup is then always PARTIAL, with the tag
  `left-empty:NAME`, whatever the partition held.
- **D12.** A mirror without one of its disks is saved, and ends PARTIAL: load
  refuses to make it without that disk.  Said before the `YES`, with the
  repair.
- **D13.** Every menu comes before the confirm screen, and `YES` is typed after
  it whatever was chosen.
- **D14.** Backups that a new image left without a table entry are opened
  read-only (gnop) before the `YES`, so that a wrong password writes nothing.
- **D15.** Too few free inodes count as "it may not fit".
- **D16.** Only listed folders may be left out, never the system's own.  One
  inside another that is left out too is named and counted once, with it.
- **D17.** A new password is asked for only once the backup may fit, or the
  person has chosen to try anyway.
- **D18.** If bko-holt is killed, its rustic-bko ends with it.
- **D19.** When the PC's disks can't be closed after a good backup, that is a
  warning.  When the stick can't be unmounted, it is a FAIL.  So it is when
  the stick is pulled out after that, put back or not, before it has said that
  it has written out its own memory, or when it gives an error then: what was
  written last may not be on it.  The screen says to put it back in only when
  it is out; after an error, to try again, and to use another stick if it
  happens again.  A run that failed already says that too, and
  then no longer that "the backup itself is good".  The Linux stick does the
  same with the branch `feat/linux-stick-screens` (`9ae761ff9`); without it, it
  ends with PASS and a warning.  A stick that has no such command is no FAIL:
  the program waits 10 seconds before the read-back, and again before the
  result and before it turns the PC off, and then says so in one line, not as a warning, in the Linux stick's
  words.
- **D20.** The stick's speed is measured with a 64 MiB file, right after the
  `YES`; the first write to partition 4 but for making it.
- **D21.** Left out, and still a PASS: `/.bko-holt` (a restore makes its own),
  `.zfs`, UFS's `.snap`, and datasets that hold no files.  Said on the screen
  before the `YES`: the folder by name, the snapshots, and how many such
  datasets there are; the log names them.
- **D22.** What a run that was cut off stored stays on the stick, and the next
  one uses it.  A pack that isn't whole is moved to `cut-off/` beside `repo/`;
  after the next run that reads everything back (PASS or PARTIAL) those are
  deleted that don't match their names.
  When the stick is full, the run removes the packs that it was just writing
  and couldn't finish, as nothing can use them.  One case goes further: with
  little room, the store is made anew, which the screen says before the `YES`.
  All of this must hold:
  - the repository holds no snapshot;
  - nothing else says that there was a backup: no `backups.txt`, `README.txt`
    or `excluded.txt`, no entry for this PC in `restorable.json`, no log of a
    read-back check, and no word of one in `last-run.json`;
  - `last-run.json` says that the run that was cut off saved a folder that is
    left out now, or that it ended because the stick was full.  In the second
    case with no other folder left out, the backup must also fit then.

  Each run writes `last-run.json` in the PC's folder before it stores anything:
  the folders left out, the newest snapshot, how much runs with another choice
  had stored, whether there was a backup, and later whether the stick was full.
  Without it nothing is deleted.  The estimate takes off what a cut-off run
  stored only while this run saves all that that one did.  After a full stick
  with older backups on it, what no later backup uses stays until the stick is
  made anew (N10).
- **D23.** `repo/` that holds anything but no `config` stops the run before the
  `YES`, and nothing is written over it: backups may be in it.  So does a
  repository without any snapshot, or that is gone, while something else says
  that there was a backup (the list in D22), and one that lacks a snapshot
  that `backups.txt` names, by its ID or, if somebody changed its tags, by its
  name (its time).  Only "not found" means that a trace isn't there: any other
  error counts as one.  The program says that the backups' files are
  damaged, and touches nothing (N13).  It gives the commands, for the stick's
  own shell, that move the PC's folder to `backotter/ID.set-aside`, so that a
  new run starts anew.  A new store is made beside `repo/` and renamed, so that
  a first run that is cut off can't leave one without its `config`.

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

### Step 6's choices, for the user to confirm

Taken while building (2026-12-28), each as the safer or simpler choice:

- **M1.** After a new image, a restore reads the older backups without putting
  partition 4 back in the table.  A restore writes nothing to the stick.
- **M2.** bko-rescue doesn't run the quick repair on partition 4 before it
  reads it.  UFS can be read as a power cut left it.  If a backup then says
  that partition 4 was left unfinished, or will be added, and the stick had
  backups, type no `YES`: that would format it (stick-promises.md, W6).
- **M3.** While bko-rescue holds a chosen backup open for a restore, a backup
  isn't started on another console.
- **M4.** A backup from the first menu runs on the first console only.  On
  the release image that is the screen, also for a PC driven over a serial
  line; there, use item 5.
- **M5.** The first line of FreeBSD's own menu reads "Boot BackOtter rescue", not "Boot
  Multi user".
- **M6.** The README's part about backups to the stick is on every stick's
  settings partition, the other BSDs' too.  It says which two sticks do it.
- **M7.** W25 isn't built (stick-promises.md, "W25 in bko-rescue").

## What was checked, 2026-12-27

On chopin, in throwaway QEMU guests, with a FreeBSD 15.1-RELEASE-p8 rescue
image (dev.20261227.59f522a) on a virtual USB 2 stick.  Everything was deleted
afterwards.  A power cut was QEMU killed with SIGKILL, the stick a raw file.

| Check | Result |
|---|---|
| Add slice 4 with the root mounted | works; one sector written; entries 1 to 3 and boot code unchanged |
| Boot with slice 4 | UEFI and BIOS both boot |
| Power cuts, soft updates on, with or without the journal (11 cuts) | the files just written were lost every time |
| Power cuts, soft updates off (2 cuts) | no file lost; repeated in step 3, below |
| Read-only open of UFS, ZFS, GELI | 0 writes each |
| Backup of a UFS guest to slice 4, 3.9 GiB in 29,006 files | 12.5 s; `check --read-data` passes |
| Restore of it with `bko-holt load` to a blank disk | done twice; the second disk boots to its login by BIOS (the first was spoilt by the lab's own kill, see section 9) |
| `mtree` of the source and the first restored tree | the same but for UFS's own journal file, the root folder's and `/var/log`'s times, two sockets, and load's log |
| New image over the stick | the old backup is found and passes the check |

Not checked: a real stick; ZFS and GELI from backup to restore; ACLs and
extended attributes in that comparison; `zpool import -f`; Linux reading the
slice; the loader's menu entry; bko-rescue with slice 4; compression levels.
The GELI check used a disk made for it, with a key file, not a passphrase.

## What step 3 measured, 2026-12-27

On chopin, FreeBSD 15.1-RELEASE-p8 in the same image, the stick a raw file on a
USB 2 port of QEMU.  The scripts are `testvm/realworld/fsb_cuts.py` and
`testvm/realworld/freebsd-slice-qemu.py`.  The table of file systems is in
section 2.

**Real backups.**  The stick's own rustic-bko made a repository and then one
small backup after another, and the power was cut at 0.2 to 40 seconds:

| UFS2 variant | Cuts | Backups finished before the cut | Repositories fit for use afterwards |
|---|---|---|---|
| soft updates | 24 | 1,081 | **0** |
| none, as `newfs` makes it | 24 | 997 | 24 |
| none, every inode prepared | 24 | 964 | 24 |

"Fit for use": `fsck_ffs -p` ended well, every finished backup was there,
`check --read-data` passed, the next backup finished, and the check passed
again.  These repositories were too small to reach inode 257, so the second
line doesn't show section 2's inode problem.

**Cuts while partition 4 is added.**  48 cuts at chosen steps (saving, adding,
formatting, mounting), 16 of them with older backups from before a new image.
The next run finished all 48, sector 0 differed only in entry 4, and the older
backups were there every time.

**When `fsck_ffs -p` gives up.**  Files were written and the power cut, again
and again, until it did: after 26 cuts with `newfs`'s own geometry.  The
program refused with the text of W9 (D9).  A second refused run left
partition 4 the same byte for byte, and still damaged.  With our geometry it gave up in two
of four such runs, and not once in 40 cuts in each of the other two.

**Times** on a stick of 32 GiB held to 4 MB/s, for three limits on writes a
second.  This is not a real stick:

| Writes a second | Adding partition 4, all of it | `newfs` alone | 256 folders | 40 MB file |
|---|---|---|---|---|
| 30 | 34 s | 7 s | 37 s | 22 s |
| 100 | 12 s | 2 s | 10 s | 11 s |
| no limit | 7 s | 1 s | 5 s | 11 s |

The 256 folders are made once, for a new repository.  With soft updates they
take under 1 second, because they aren't on the stick yet when it ends.

Not checked: a real stick, its own cache, and pulling it out.

## What step 5 measured, 2026-12-28

On the farm, FreeBSD 15.1-RELEASE-p8 in the same image, the stick a raw file of
10 GiB on a USB 2 port of QEMU, the PC's disk a private overlay.  The script is
`testvm/realworld/freebsd-backup-qemu.py`; the names in the first column are
its cases.  After every run it checks that QEMU counted 0 writes to the PC's
disks, and that nothing of the PC is left open.

| Case | What is done | Result |
|---|---|---|
| `full` | dry run, a backup, the PC used and backed up again, a third backup without `/data`; the image's restic-bko reads it all (`check --read-data`); the second backup restored to a blank disk by the words of README.txt, compared, and booted alone | PASS for the seven systems in the next table |
| `dry` | dry runs with right and wrong options; a second run at the same time; "yes" for `YES` | the whole stick is the same byte for byte; the second run is refused |
| `small` | a stick of 4.2 GiB, and one of 8.1 GiB that is too full | the first is refused; the second gets the menu of W13 |
| `wrong` | a wrong password, also after a new image | the stick is the same byte for byte; then a good backup |
| `check` | the check's bytes by QEMU's count; then a pack changed on the stick, its time kept | 443 MiB read of the 436 MiB stored, twice; then FAIL: "the backup doesn't read back from the stick" |
| `pages` | a terminal of 20 rows and 80 columns; Enter, a password and `YES` typed ahead; Ctrl-C once and twice while nothing shows | PASS: what is typed while the disks are opened doesn't show and is no password; after Ctrl-C the terminal shows again what is typed; the page and the question wait for a key of their own; the disks, the stick and partition 4 stand above the question; no line is wider than 80 columns, and no password shows |
| `unread` | a file on a bad block | named, PARTIAL |
| `gone` | a folder with a name whose file isn't there | named, PARTIAL, though rustic-bko ends with 0 |
| `fullstick` | a first run fills the stick; then `/data` is left out.  A run that had room by the estimate is killed after 45 s, and run again; then its snapshots are deleted | FAIL, and why; then a good backup (PARTIAL).  The killed run's stored files are used, and it isn't called too large.  The store without snapshots is left as it is; the commands on the screen set it aside, and the next run is good |
| `partial` | another boot environment and a ZFS volume | both named before the `YES`, PARTIAL |
| `degraded` | a mirror without one of its disks | the warning, the repair, and that load refuses it: PARTIAL |
| `two` | a UFS PC and a ZFS PC on one stick; an external disk | two stores; the disk is listed and unchanged |
| `stops` | INT, KILL, TERM and HUP, 8 times at 4 points | the next run is good each time; all 9 finished backups whole |
| `pull` | the stick pulled out while files are saved | FAIL, and why, is on the screen; both PCs' finished backups whole; the next run is good |
| `letgo` | the stick is told to write out its own memory: a medium error, said once, after the `YES`, before the read-back, and after the mark; it gives up the command each time, and the person goes on or doesn't; it is pulled out at the end; at the end it does it only at the second try, or is slow, or has lost a byte of `restorable.json` and can't confirm; it has no such command (`mute`) | FAIL, and why, exit status 1, nothing about turning the PC off, and no read-back where it isn't confirmed; after the `YES`: STOPPED, and nothing written; the next run is good.  Without the command, and with the same error each time after a `y`: two waits, PASS; at the second try: what was written last is read back, PASS; slow: the line that it waits, PASS; the lost byte: FAIL |

| System (`full`) | Stick starts by | Restored disk boots by |
|---|---|---|
| FreeBSD 15.1, UFS | BIOS | BIOS |
| FreeBSD 15.1, UFS, with an EFI partition | UEFI | UEFI |
| FreeBSD 15.1, ZFS, with an EFI partition | UEFI | UEFI |
| GhostBSD 26, UFS | BIOS | BIOS |
| GhostBSD 26, ZFS | UEFI | BIOS |
| HardenedBSD 15, UFS | BIOS | BIOS |
| HardenedBSD 15, ZFS | UEFI | BIOS |

The farm's guests start by BIOS only, so the test gives two of them an EFI
partition as FreeBSD's installer makes it, in place of a part of the swap.
HardenedBSD gets a stick of 16 GiB: by W13's estimate its 2 GiB of files may
not fit on one of 10 GiB.

**What a restore changes.**  By `mtree` (size, mode, owner, links, times,
flags, SHA-256) and by a list of the ACLs and extended attributes, only this
differs: UFS's own journal file `.sujournal`; on ZFS `/boot/zfs/zpool.cache`,
which names the new pool's disk; `/var/log`'s time and load's log in it; and the
folder that the EFI partition is mounted on (time, and its mode by the umask of
the shell that load runs in), which the mount hides from the backup.

**A degraded mirror.**  load doesn't make a mirror without its missing disk, on
Linux either.  Such a backup is whole, but the person must repair the pool and
back up again to have one that `bko-rescue` restores.

**Other boot environments** are named and not saved (D2).  To save them as
Linux does takes a `bectl` rule in the dump, `source open` mounting each, a
second rustic-bko run merged into the snapshot, and load's side for FreeBSD.
That changes restore output, so the user sees a comparison first.

All cases were run once more on the code after step 5's review (`2954e64b8`,
the same day), and `pull`, `gone` and one `full` again after its last change
(`73acedb34`).  The stick was told to write out its own memory exactly once in
each run, by QEMU's count, and that was this program's order: without it
FreeBSD sent none.  The run that was killed had stored 2.8 GiB; after the next
one the store held 4.1 GiB, so all of it was used.

After the second review (`9346f90a2`, the same day) `full` on UFS (BIOS) and
ZFS (UEFI), `gone`, `pull`, `stops` and `fullstick` were run again.  In
`fullstick` the snapshots were deleted after a PASS: the program stopped, no
file on partition 4 changed, and its four commands, typed as they stand, made
way for a new first backup.  Only words on the screen changed after that, and `fullstick` ran once
more (`a5784c00d`).

On 2027-01-01, after the words, pages and last lines were changed
(`5d3c4609a`), `check`, `pages`, `stops` and `dry` passed; `wrong` passed one
small change earlier (`850fdf7f6`).

Not checked: a real stick and a real PC; a disk of more than 16 GiB; a
source with GELI (step 8); a stick that can't be told to write out its memory;
a password that isn't UTF-8 at a real console (unit tests only).
