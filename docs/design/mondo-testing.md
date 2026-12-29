# Mondo restores: guesses, warnings and tests, the plan

2026-12-22.  How `bko-mondo layout` gets from "refuses what the backup
doesn't say" to "makes an educated guess and says so", and how that is tested
with every Linux system bko-holt supports.  It builds on mondo-layout.md,
mondo-unpack.md and mondo-options.md.

Status, 2026-12-25: stage 0 is built, with the strict rule in
`mondo/src/layout/silent.rs` ("Never silent").
What was run for it: the unit and command tests, the rule in full (183,365 runs,
none silent), holt's plan of the three accepted layouts and its refusal of the
drafts, and `layout`, `--check` and `--accept` on the three real backups, whose
layouts are as before but for format, levels, texts and tokens.  In VMs, Debian
12, Ubuntu 24.04 (Secure Boot) and Rocky 10 (LVM, SELinux) were restored by the
steps the page prints: five tries of `load` on the draft, with `--commit` and
`--erase` too, left a disk with old data on it as it was, byte for byte; after
`--accept` the files came out as in the restores of 2026-12-22, and each disk
started alone.  The last fixes of the reviews came after that; they changed
nothing in these three layouts.  Stage 1 is done too: records modelled for every
guest with a dump, and held against eleven small real backups made for it ("The
calibration: what came out", "Tier 1: what came out").  Nothing new was restored in
it.  Stage 2 is done: all eleven cells pass ("Stage 2: what came out"), and the user
approved what these restores write on 2026-12-24.  Stage 3 is done as well: its six cells
restored systems that started, five pass, and `zorin18` differs by one journal, where the
source's own disk is behind ("Stage 3: what came out").  The user approved what they write on
2026-12-25.  So twelve of the 19 are proven, and MX Linux 25 with a row of its own.  Stages 4
to 7 are a plan.  A backup by Mondo 3.3, of `debian13-sv`, was restored as a whole system on
2026-12-27 and passes ("Older systems and Mondo 3.3").  "Today" below means before stage 0, unless a line says otherwise.

## In one screen

**Goal.**  A Mondo backup of any of the 19 systems in `layout`'s list is
accepted, also when Mondo left out things bko-holt needs.  What is missing is
guessed.  Every guess is shown with what happens if it is wrong, and no disk
is erased before the guesses are accepted.  That last part wasn't so before
stage 0: bko-holt loaded a layout that nobody had accepted, and only `bko-mondo
unpack` noticed, when the disks were already erased.

**"Supported from Mondo"** has three grades, and `layout` says which one the
system has:

| Grade | What was done |
|---|---|
| proven | a real Mondo backup of it was restored onto empty disks, booted, and was compared with the original |
| records only | `layout` was tested on records real Mondo wrote there; nothing was restored |
| modelled | only on records we wrote ourselves from a dump of the system |

Since 2026-12-25 12 of the 19 are proven, none with encrypted disks or RAID:

- since stage 0 Debian 12, Ubuntu 24.04 and Rocky 10;
- since stage 2 Debian 13, Ubuntu 26.04, Linux Mint 22, Zorin OS 18, KDE neon 24,
  elementary OS 8, Devuan 6 and Kali;
- since stage 3 Fedora 44, with `/` on btrfs.

Debian 13 has four layouts, two of them on btrfs.  Rocky 10 and Fedora 44 have two each, and so
have Mint, whose second is on F2FS, and Zorin, whose second is on NILFS2.  The others have
one.  MX Linux 25 is proven too.
It isn't one of the 19: it goes by Debian's name, and has its own row.

The other 7 are accepted by name, with no restore behind them.  5 only have guests (test VMs
of ours) whose disks `layout` refuses (encryption), and 2 have no guest.

**Stages.**  A *cell* is one guest backed up by real Mondo, restored onto empty
disks, booted and compared.  Times are guest time for one pass without
failures ("Estimates").

| Stage | What | Cells | Time | Of the 19 proven after it |
|---|---|---|---|---|
| 0 | the gate before erasing; the warnings; the "never silent" rule, made strict | 0 | minutes, no guest | 3 |
| 1 | records modelled from the guests' dumps; 13 small real backups to check the model (done) | 0 | 1 h | 3 |
| 2 | the 19: those with plain disks; two old file systems (done) | 11 | 6 h | 11 |
| 3 | btrfs, F2FS, NILFS2 (done) | 6 | 3 h | 12 |
| 4 | encrypted disks; the rest of the 19 | 14 | 9 h | 19 |
| 5 | software RAID, several disks, thin volumes | 5 | 3 h | 19 |
| 6 | 19 more systems that start with GRUB | 19 | 10 h | 19, and up to 19 more |
| 7 | 7 systems with other boot loaders | 7 | 5 h | the same, and up to 7 more |

That is 62 restores and about 39 hours of guest time.  Allow twice that for
failures.  Mostly two run at once, one each on chopin and cinqcent: only small
guests fit the other hosts.

**What Mondo can back up**, of the 69 Linux systems bko-holt supports, by
reading its source: 37 as it is, 14 with a workaround, 18 not at all.  The 18
stay refused, with a text that says why.

**Not in this plan**: bko-rescue's screens (step 4 of "Order of work" in
mondo-options.md).  Until they exist a Mondo restore is typed command by
command.

**Decisions needed** (at the end, each with a recommendation): encrypted
disks; how far beyond the 19; whether acceptance is needed every time; where
the tests run; two missing guests; unpacking programs in the rescue image;
the old systems that most real Mondo backups come from; the gate.

**Words.**  *Corpus*: `holt/tests/corpus`, one `bko-holt dump` for each of our
guests, with names and ids replaced.  *Fixture*: a small set of recorded files a
unit test reads.  *fsmeta*: `testvm/compare/fsmeta.py`, which lists every file
of a tree with its owner, mode, times, xattrs and checksum.  *ESP*: the EFI
system partition.  *Subvolume* is "sv" in tables.  *Open point*: a guess or a
loss that the user has to accept.

## How sure each fact is

- **seen**: read in our source, a dump, a listing or a script on 2026-12-22;
- **source**: read in Mondo's or Mindi's source, 3.2.2 with 3.0.2 (commit
  `45142f0`) unless 3.3 is named, not run;
- **real**: seen in a real backup or restore (mondo-layout.md);
- **knowledge**: from general knowledge, not checked;
- **proposed**: this plan's own.

## 1. Guesses and warnings

### Rules

1. **Guess** where a value is missing, a sensible one can be worked out, and
   being wrong can be noticed or repaired: the backup is still there.
2. **Ask** (`needs_answer`, with the `--set` to give) where there are several
   sensible values and nothing speaks for one.
3. **Refuse** only where
   - the wrong disk, or another system, could be erased;
   - protection would go without the user having chosen that;
   - the backup is damaged, partial or not a full one;
   - two records contradict each other and nothing tells which is right;
   - bko-holt can't make the thing at all, or nothing about it was recorded.
4. Every refusal names a way on: a `--set`, or `The files in the backup can
   still be restored: mount an empty file system, and give its mount point to
   ``bko-mondo unpack --target DIR```.  `unpack` wants a mount there, not just an
   empty directory: else it could fill the disk of the system it runs on.
5. A guess is never a note.  If a value could be wrong and matters, it is an
   open point, and `layout` ends with 4 until it is accepted.
   One exception, settled by the user on 2026-12-23: labels that are lost, and
   new GUIDs and names of GPT partitions, stay notes when nothing in the backup
   refers to them.
6. The grade of the system is part of the page.

### Four levels

A field `level` in each entry of `mondo.open` (built in stage 0):

| Level | Heading on the page, exactly |
|---|---|
| `stop` | `If one of these is wrong, the restore can stop halfway, with the disks already erased:` |
| `start` | `If one of these is wrong, the restored system may not start:` |
| `loss` | `These will be gone or unprotected after the restore:` |
| `differs` | `These may differ from the old machine:` |

They are shown in that order.  A level without entries isn't shown.  Above
them, once:

```
Mondo didn't record everything that is needed to make this machine again.
bko-mondo filled in N things itself.  Read them before you erase a disk.
```

If there are losses too, the second sentence goes on: `bko-mondo filled in N
things itself, and M things will be missing.`  On the page every line is broken
at 78 columns, headings and grade too: a console breaks a longer one in a word.

Each entry has the four parts it has today, always in this form, and names the
**value** that was used (`inode size 256, block size 4096`, not only `the
usual 14 features` as today), so that a changed value changes the text:

```
  btrfs on vda3: 2 subvolumes, root and home
      why:       Mondo doesn't record subvolumes; these are named in /etc/fstab
      if wrong:  a subvolume that isn't in fstab comes back as a directory
      change it: --set vda3.subvolumes=root,home
```

(Such was the plan.  What stage 3 says of a btrfs is longer, and has no `--set`:
mondo-layout.md, "btrfs".)  `change it` is left out where there is no `--set`.  A value that
is the one used now has `(used now)` behind it: to copy that line changes nothing.  How to
give another one is said once, at the end: the layout is made again, in a new file.  Where
Mondo's log is missing, that is said once, above the list.

The end is one of:

```
Nothing has been written to a disk.  To go on with these guesses:
    bko-mondo layout --accept FILE --media ...
```

That command shows the list again and wants the word `accept` typed.  The page
never prints a line with `--hash`: that form asks nothing, and is for a front
end that has shown the points itself and takes the token from `--json`.  With
a terminal on stdin `--accept` refuses `--hash`.

```
Mondo recorded everything that is needed.  There is nothing to accept.
```

The grade is one line below the system's name:

| Grade | Line |
|---|---|
| proven | `Restores of this system from Mondo backups have been tested.` |
| proven, other disks | `Restores of this system have been tested, but not with disks like these (LUKS).` |
| proven, without Mondo's log | `Restores of this system have been tested, but not from a backup without a usable log of Mondo's.` |
| records only | `No Mondo backup of this system has been restored in a test yet; only its records were tested.` |
| modelled | `No Mondo backup of this system has been tested.  Keep the old disk until the restored system has started.` |
| not sure which system it is | `It isn't sure which system this is, so nothing can be said of tests with it.` |

All but the first are also open points, `system_unproven`, level `start`.  All
backups that were restored had their log, so without its list of partitions no
layout is called tested.  The last line is for a backup whose `/etc/os-release`
can't be read or isn't there, where the copy in `/usr/lib` was used
(`os_release_copy`).

"Disks like these" is decided by what kinds of disks were proven: firmware,
kind of table, logical partitions, 4096-byte sectors, more than one disk, kinds
of file systems, LVM, stripes.  One proven row must have all that the machine
has, and LVM must be on both or on neither.  Since stage 3 the same goes for a `/` on btrfs,
F2FS or NILFS2, and such a file system anywhere else is one more kind of disk (mondo-layout.md,
"How well it is tested").  So a UEFI Debian 12 isn't proven by the BIOS one, and Debian 14 not
at all.

### The levels of today's codes

| Level | Codes |
|---|---|
| `stop` | ext_inodes, lvm_layout, lvm_unchecked, disk_size, not_mounted, may_not_fit, an overruled size |
| `start` | ext_features, xfs_features, fat_bits, fs_uuid, boot_disk, efi_entry, efi_fallback, generator, table, sector_size, types, bios_boot, bootable, hardware_name, device_name, mount_missing, fstab_differs, kernel_missing, no_entries, efi_shim, efi_grub, no_labels, os_release_copy, os_answered, system_unproven, disk_left_out where the system waits for the disk, part_saved where a directory is missing that the system needs to start, everything else overruled |
| `loss` | part_saved, starts, disk_left_out, mount_missing where the system starts without the disk, mount_empty, empty_partition, empty_lv, efi_fallback_owner, encrypted_home |
| `differs` | lvm_uuids, lvm_start, running_kernel, not_known, disk_id, much_kept, not_understood |

This table first had everything overruled at `start`.  But a size given too
small (`VG/LV.extents`, a partition's or a disk's `sectors`) stops the restore
halfway: "the files don't fit".  By the rule below that is `stop`, and it is
built so.

Two reviews changed four more on 2026-12-23:

- `not_mounted` was `loss`.  But its files go into the file system above, and
  if they don't fit there, the restore stops halfway: `stop`.
- `disk_left_out` is `start` if a line of fstab without `nofail` and `noauto`
  names what isn't made: systemd waits for it and then stops, as it does for
  `mount_missing`.  With one of the two words it stays `loss`.
- `os_release_copy` was a note, and it is a guess: `start`.
- `efi_grub` and `no_entries` are new.  shim without the GRUB beside it, and a
  GRUB that takes its menu from `/boot/loader/entries` without a file there,
  don't start, and went unsaid.

A recheck on the same day widened two, and no level changed:

- `not_mounted` is also about shares (NFS, SMB, sshfs and the like), which went
  unsaid, and about a second place of a file system, by hand or by a `bind` of
  fstab, that has at least 1000 files in the backup or one over 64 MiB.
  With less it stays the note `mounted_twice`: the snap of Firefox binds a few
  dictionaries, and that is an ordinary, sound system.
- `mount_missing` is also about a data disk that is made empty with `--set
  vdb.use=yes`, though fstab mounts it with its log on another device.

Since 2026-12-25 `not_mounted` is also about what was mounted on top of a file system that
fstab has: its files go into that one, and what was in that itself isn't in the backup.  The
second is a loss, but the first can stop the restore halfway, as for the others of this code:
`stop`.  (`subvolume_differs`, the same on a btrfs, is `loss`, and its text has nothing of the
room.  `may_not_fit` counts these files where they go, for both.)

Stage 2 has three new codes and a second level for `mount_missing` (`loss`).
`os_answered` (`start`) and that level are in "The two of stage 2" below.
`lvm_start` (`differs`) is about a volume group that doesn't begin where LVM usually has it
begin: a damaged number passed unseen ("Never silent").
`may_not_fit` (`stop`) came out of the cell `elementary8`: hard links across Mondo's
sets come back as separate files, and 9.7 GiB of files became 12.5 GiB on a root file
system of 11.4 GiB.  `unpack` stopped after 76 s, with the disk already erased.  Now the
page warns before that, but only where the number of sets makes it likely; of the
fixtures and the whole backups there are so far, that is `elementary8` alone.  (That was
the first backup of it.  The one that was restored in the end had 9.8 GiB, and they became
12.5 on a larger disk.)
mondo-layout.md, "Room".

Two came out of a review on 2026-12-24.  `part_saved` (`loss` or `start`): a backup of some
directories alone (`-I`), or from a list of files (`-J`), was taken without a word about all
that wasn't saved (mondo-layout.md, "Paths that Mondo leaves out").  At first it told only
of what was missing altogether; since a third review also where a part of `/usr`, `/etc`,
`/boot`, `/var` or of a mounted disk was saved (`-I /usr/lib`).  `much_kept`
(`differs`): one damaged digit of `df` could give root nearly half of a file system.  And
`sector_size` can also come up with a log now, where `df` contradicts it.

Stage 3 has eleven new codes, on btrfs, F2FS and NILFS2: mondo-layout.md, "Levels".

| Level | Codes |
|---|---|
| `start` | btrfs_features, f2fs_features, nilfs2_features; btrfs_default where it decides which subvolume `/` is; subvolume_differs where an entry of the boot menu has another one |
| `loss` | btrfs_lost, which every btrfs has; btrfs_devices, subvolume_differs, swap_file, nilfs2_checkpoints |
| `differs` | btrfs_default else, btrfs_names, grub_env |

This follows each code's own text on what a wrong guess leads to (seen:
`ext_inodes` "the restore can run out of inodes", `starts` "a partition that
isn't recorded is lost", `no_labels` "doesn't start until it is relabelled").
A test holds a table of code, level and text, so that one can't change without
the other.

`disk_id` becomes `start` when fstab or the command line has a `PARTUUID=` on
an MBR disk, which is made from it.

Two losses are notes, and need no acceptance: labels, and the GUIDs and names of
GPT partitions, that nothing in the backup refers to.  Settled by the user on
2026-12-23: nearly every restore has them, and a warning that is always there
stops being read.

### When they are shown

1. By `layout`, when it makes the file.
2. By `--check`, and before `--accept`.
3. By bko-rescue on the Review screen, next to the disks to be erased, once
   it has such a screen (not in this plan).
4. After the restore, by `bko-mondo unpack`, under `Check these now:`, with
   the `start` and `loss` entries only.  They are never written into the
   restored system.

**The gate** (stage 0).  bko-holt doesn't know the `mondo` block and shouldn't
(mondo-layout.md, principle 6).  But `load` refuses a file whose `format` isn't
its own (seen, `holt/src/load/layout.rs`).  So:

- `layout` with open points writes `"format": "bko-mondo-draft"`.  Nothing can
  load that.  `--accept` writes the same layout with `"format": "bko-holt"`.
  With nothing to accept, `layout` writes the second at once.  The golden files
  that holt's test plans are the accepted form.
- Test: an unaccepted layout given to `load --commit` leaves the disk as it
  was, byte for byte.
- Not caught by it: a layout edited by hand after it was accepted.  `--check`
  and `unpack --layout` find that, as today, so the printed commands have
  `--check` before `load`.

bko-holt needs no change.

**Accepting** stays as built otherwise: a token over the layout, the answers
and all open points.  `level` goes into it, so layouts accepted before must be
accepted again.  In fact they must be made again (`layout_old`): their format
lets `load` take them whether anyone accepted them or not.  The format itself
isn't in the token but held against it.  Accepting guesses never accepts giving up encryption; that
needs its own `--set`.

**Unattended.**  No front end runs one yet: `-Z nuke` is designed, not built.
The rules for it stay (mondo-layout.md, "An unattended restore"): `--layout
FILE`, `layout --check` ends with 0 before the first write, and `-F
--yes-erase` accepts no guess.  New: a key file for each container that gets a
new passphrase, and `load --json`, which refuses before the first write when
one is missing (seen, `key_needed`).

### What becomes of each refusal

| Code | Becomes | Stage |
|---|---|---|
| all of media.rs (tape, differential, a missing or damaged medium, mixed backups) | stays: files would be missing.  A restore from tape isn't planned | |
| `os_unknown` | an answer: `--set os=ID:VERSION`, level `start`, if everything else reads well | 2 |
| `os_unsupported` | stays for systems bko-holt can't restore.  Rows of the matrix leave it stage by stage.  An unlisted release of a listed system stays refused | 2, 6, 7 |
| `arch` | stays | |
| `partial_backup` | stays; `unpack` into an empty file system is the way on.  But signs of ZFS, btrfs, LUKS or RAID are looked at first: today a Proxmox or TrueNAS backup is called partial, when the reason is ZFS | 0 |
| `partition_image` | a data partition: left out, level `loss`.  One the system needs: stays | 5 |
| `luks` | a guess: encrypted again with a new passphrase (below) | 4 |
| `zfs` | stays for the system's own file systems: neither pools nor datasets are recorded (source).  A data pool: left out with `--set POOL.left-out=yes`, level `loss` | 4 |
| `btrfs` | a guess: one device, subvolumes from fstab and the mounts.  Done; more than one device stays refused, and so does what can't be true or can't be made (mondo-layout.md, "btrfs") | 3 |
| `md` | a guess from `mdstat`, raidtab and `mdadm.conf`.  Refused if the members can't be told | 5 |
| `multipath`, `dmraid` | stays: no guest, and the wrong disk is a real risk.  Mondo's source has one sample mountlist with multipath, for a test of the refusal | |
| `fs_unsupported` | F2FS, NILFS2 (done) and JFS with mkfs's defaults, `start`; bcachefs, ReiserFS and others stay | 3, 6 |
| `whole_disk` | an LVM physical volume or a data file system on a whole disk: made.  Otherwise stays | 5 |
| `lvm_segment` | thin volumes from `/etc/lvm/backup`: made.  Mirrors and LVM's RAID: as linear only by `--set`, `loss`.  Caches and snapshots: left out, `loss` | 5 |
| `lvm_stale` | a guess from the other LVM records, `differs`, if every volume that fstab names is in both; else stays | 5 |
| `not_understood` | stays for a line that decides a place, a size or a UUID.  A line that decides neither: level `differs`, shown word for word | 0 |
| `unreadable` | as if the file weren't there, if another record has the value; else stays | 0 |
| `records_disagree` | stays, with its `--set` | |
| `disk_unreadable` | stays for a disk of the system.  A data disk: left out, `loss` | 5 |
| `loader` | other loaders, one at a time.  None found: stays | 7 |
| `esp` | an ESP that isn't in fstab: guessed when exactly one partition has the type and the files say where it was mounted.  Its UUID is new, and `start` | 7 |
| a kernel not named `vmlinuz-VERSION` (today `partial_backup`) | taken when the names tell which modules are its own | 6 |
| `kernel_old` | stays: no system here has a kernel that old, so a guess couldn't be tested | |
| `needs_uuid` | stays; the `--set` is there | |
| `reference` | in fstab with `nofail` or `noauto`: the line stays and does nothing, `loss`.  Otherwise stays | 2 |
| `fs_small` | stays | |
| `bios_boot` | stays where GRUB has no room; the user can choose another table with `--set` | |
| `needs_log`, `needs_answer` | stay: they are questions, not refusals | |
| `self_check`, `not_a_layout`, `layout_other_backup`, `layout_bad`, `hash`, `output`, `usage`, `layout_not_accepted` | stay: they are about the file or the program | |

Of the new names above `os` is built; `subvolumes` and `left-out` are proposed.

**The two of stage 2** are built (2026-12-23), and no real backup has needed
either yet: they are tested on the fixtures and on modelled records.  Each of the 13
modelled machines that are taken is also tried without os-release: the refusal
names the right system among those it offers, an answer of the other family is
refused, and with the right one the disks are the same as before.

`os_unknown`.  The refusal now says what the other files say of the system: the
name of the newest kernel, the directories in `EFI/`, `/etc/mx-version`, and what
only one of the two families has.  Missing parts, encryption, RAID, btrfs and ZFS
are looked for first, so nobody answers for nothing there.  A refusal about the
loader, a place or a size can still come after the answer.

- `--set os=ID:VERSION` takes only what `layout` takes (`SYSTEMS` in `refuse.rs`),
  Kali also without a version.  It is no way round an os-release that can be
  read: there the answer is a wrong argument.  Nor round Proxmox, TrueNAS and
  image-based systems, which are known by their files without os-release too.
- An answer of the **other family** is refused: `rocky:10` where only dpkg's lists
  or Debian's place for the loader of programs are, `debian:12` where only Red Hat's
  `grub2` is.  So is one of a family of which nothing is there, as in a system
  that is of neither, and one against a `VERSION_ID` that the file still has.  Within a
  family nothing is that sure: a kernel's name that speaks for another system, or
  another release, is held against the answer in the open point, `os_answered`.
- **What a wrong answer does**: `load` picks its way of making GRUB and the
  initramfs by the `ID` (read in `holt/src/load/commands.rs`), so another system
  may not start.  And the backup has no os-release that can be used, so neither
  has the restored system, until the package with that file is installed again.
- The grade is always `unsure`: nobody's word is a test.
- An os-release that is there and isn't understood keeps its code,
  `not_understood`, and takes the same answer.

`reference`.  It is taken where the log's list of mounts is there and has nothing
at that place, nor has the mountlist or `df`.  Then the files that the backup has
from there were on the file system above, and go there again.  The refusal stays

- for the system's own directories, whatever the options say;
- where something was mounted there, `x-systemd.automount` too;
- without that list: Mindi leaves a disk that was opened by hand, by a name without
  a digit, out of the mountlist (source), so the files could be from an
  encrypted one.  The refusal says so.  Nothing in `signs.rs` is softer than before.

Without files at that place it was a note before, and is one still: many sound
machines have a line for a USB disk.  How seldom this helps (source, `mindi`
1208 to 1289): for a `UUID=` or `LABEL=` that no disk has Mindi stops, before it
looks at the options, so there is no backup.  A device's name that isn't there
gets a row in the mountlist with the size -1, unless the line has `noauto`; that row
is refused as `not_understood`, as before.  What is left is mostly `noauto`: the
disk was attached and not mounted, or the line has a device's name.

**One text was wrong** before stage 0 (seen, `mondo/src/layout/refuse.rs`).  Nine
systems that bko-holt restores were in neither of its two lists: `guix`,
`opensuse-microos`, `aeon`, `qubes`, `org.gnome.os`, `ubuntu-core`,
`tinyhat`, `puppy` and `zimaos`.  Their refusal said "bko-holt can't restore
it".  Now the reason comes from `matrix.tsv` (mondo-layout.md, "Refusals").

**Where stage 0 stays strict**, though a line or a file "decides no place, size
or UUID": os-release with a line that isn't understood (it decides the system),
`mondorestore.cfg` (the firmware and what the backup holds), and a crypttab that
can't be read (nothing else says for certain that nothing was encrypted).

**Systems that say they are another.**  MX Linux, Proxmox VE and TrueNAS have
Debian's name in os-release (seen in the dumps), and `layout` looks no further.
Before stage 1 Proxmox and TrueNAS were refused only because of our guests'
disks: ZFS, and an ESP that isn't mounted.  A Proxmox on LVM (its installer
offers that: knowledge) would have passed as Debian 13 once stage 5 allows thin
volumes.  Now each is known by its own files, whatever is on its disks:

| System | By | Then |
|---|---|---|
| Proxmox VE | `/usr/bin/pveversion`, which our scripts run in both guests | `os_unsupported`, with its name |
| Proxmox Backup Server | `/usr/sbin/proxmox-backup-manager`, or dpkg's `proxmox-backup-server.md5sums` (**knowledge, not seen on a machine**) | the same, but bko-holt can't restore it from its own backups either (docs/design/proxmox.md) |
| Proxmox Mail Gateway | `/usr/bin/pmgversion`, or dpkg's `pmg-api.md5sums` (**knowledge, not seen on a machine**) | the same |
| TrueNAS | `/data/freenas-v1.db` or `/usr/local/bin/truenas-grub.py`, as bko-holt knows it (`holt/src/truenas.rs`) | the same |
| MX Linux | `/etc/mx-version` | restored as the Debian it is, with a line on the page and rows of its own in the matrix: a proven Debian 13 says nothing of MX, nor MX of Debian |

**That MX has `/etc/mx-version` was knowledge until stage 2**: a dump has no list of
files, so `make.py` puts it there.  The real backup of `mx25` has it.  Without it MX
passes as Debian 13, as before.  antiX has Debian's `ID` too and still passes as Debian (knowledge; none
was ever seen here).

Since stage 2 Backup Server and Mail Gateway are refused.  Before that, Backup
Server 3, made from Debian 12, could even get the grade `proven`.  No such machine
was ever seen here, so their marks are from knowledge of the packages, two for
each.  If both are wrong it passes as Debian, as before.  Of dpkg it is the
`.md5sums`, not the `.list`, which stays when a package is removed and its settings
are kept.  A Debian that only has the **client**, `proxmox-backup-client`, is
taken: a test has its files.  A Proxmox VE with a Backup Server on it is called
Proxmox VE.  The matrix has a row for each, without a guest.

### Encrypted disks

**Until stage 4 nothing that hints at encryption gives a plain layout.**  Any
of these refuses the backup, whatever else is missing: a name in crypttab; a
`/dev/mapper/` or `/dev/dm-` device in the mountlist, fstab, the mounts, `df`,
`i-want-my-lvm`, `/etc/lvm/backup`, `system.devices`, the kernel's command
lines, `RESUME=` or fdisk's list that is no volume of LVM's; `crypto_LUKS` as a
type; a partition of LUKS's type that nothing uses; `rd.luks`, `cryptdevice`
and their like; `cryptomount` and the modules `luks` and `cryptodisk` in GRUB's
files; a key in `/etc/cryptsetup-keys.d` or an old initramfs-tools `cryptroot`.
A file that isn't understood is searched for such words all the same, and a line
that a later one overrides counts like the last.  The rules for RAID, btrfs and ZFS are alike.  All are in `signs.rs`.

Two more count only where a better source is missing:

- `GRUB_ENABLE_CRYPTODISK=y`, if neither `/etc/crypttab` nor the log's mounts
  and disks are there.  elementary OS and Mageia write it on every machine
  (seen in the dumps), so with one of those sources it says nothing, and isn't
  noted either.  A `y` in any line of any of GRUB's files counts, also if a later
  one says `n`, which can stand in an `if` that wasn't true; so does a value that
  only the shell knows, and a file that can't be used but has the word in it.  The
  layout itself has the last value, as `grub-mkconfig` does.
- More `dm-` devices in `/proc/partitions` than volumes, if fdisk's list is
  missing.  That list has each mapped device by its name (seen in `rlvm`), but
  for LVM's private ones (knowledge); the kernel's has those too, so a thin
  pool or a snapshot would look like encryption.

Not refused, only noted: a device that was mounted by hand, isn't in fstab and
has no files in the backup, such as an encrypted stick.  Without the log's list
of mounts nobody can tell it from the system's, and then it is refused too.

**A plain system must not look encrypted.**  `mondo/tests/model.rs` has every
dump of a Linux system in bko-holt's corpus as the backup that Mondo would have
made there ("Tier 1").  A row of the matrix is then answered as it says, a
`made` one also without the log and without crypttab; and no dump of any system
is refused for something that its disks don't have.  Six `made` rows have no
dump there: for Mint and Zorin on ext4 those of the same systems on F2FS and NILFS2
stand in, with an ext4 of the same size; of `debian13-old`, `debian13-sv` and
`rocky10-old`, which `made.sh` makes, the restored backups are among the fixtures;
Fedora 45 has none.  (A rougher form of this was `layout/corpus.rs` in stage 0; the
model does all it did, so it is gone.)

Too strict on purpose: `/etc/lvm/backup` or `system.devices` that still has a
group on an encrypted disk which is no longer there.  The user can only go on
with `unpack`.

Mondo records neither the header nor the cipher nor the key slots (source).
The container's UUID is usually known from `/etc/crypttab` or the command
line.  What `layout` would do (proposed; decision 1):

- It makes the container again: same UUID, LUKS2 with cryptsetup's defaults.
- LUKS1 stays LUKS1 if something in the backup says so.  If nothing does, and
  GRUB itself has to open the container, it is asked for.
- It is made without encryption only by `--set NAME.encryption=none`.

What opens it afterwards depends on what opened it before (what `load` does is
seen, `holt/src/load/commands.rs`):

| Before | After | Entry |
|---|---|---|
| a passphrase | a new one | below |
| a key file that is in the backup | the same key file: `load` makes the container with a temporary key and adds the restored file at the end.  A passphrase that was there besides is gone | `loss`: `only the key file opens this disk now.  Add a passphrase after the restore, with cryptsetup luksAddKey` |
| the same, and GRUB itself reads `/boot` out of the container | the key file, and a new passphrase for GRUB's own question | both; `load --json` doesn't report it when that passphrase is missing (seen), so `layout` and its printed command must |
| a key file that isn't in the backup, a TPM or a FIDO2 key | a new passphrase; the old way doesn't work | `start` |

**The passphrase is given before anything is erased.**  On a terminal `load`
asks for it only after it has written the partition table (seen: stage
`partition` comes before `assemble`), and an unattended run would hang there.
So the command `layout` prints always has `--key-file NAME=FILE`.  The front
end asks for the passphrase twice, puts it into a file in its private tmpfs,
and uses `load --json`.  Making `load` itself ask earlier would be a change to
`holt/src`; it isn't needed for this.

```
  LUKS on vda3: made again, with the new passphrase that you give to load
      why:       Mondo doesn't record the encryption or its passphrases
      if wrong:  the old passphrase and the TPM won't open this disk
      change it: --set vda3.encryption=none leaves the disk UNENCRYPTED
```

With `none`, level `loss`: `vda3 was encrypted.  It will NOT be encrypted
after the restore: anyone who has the disk can read it.`

**Encryption that isn't in crypttab** must not get lost quietly either:

- A `/dev/mapper` name that no record ties to a partition stays refused, as
  today (`luks`, "it is no LVM volume").
- Swap with a new random key at each start (crypttab with `/dev/urandom`) isn't
  LUKS.  It is made as it was, without a passphrase; `load` can do that
  (`random_key_crypt`, seen).
- Home directories encrypted for each user (eCryptfs, gocryptfs, EncFS) that
  were unlocked during the backup are in it as readable files (knowledge:
  Mondo reads what is mounted).  `layout` said nothing about them (seen:
  it looked only at mounts whose source is below `/dev`).  Built in stage 0,
  because the plain layouts had this gap: a `loss` entry, `encrypted_home`:
  `/home/NAME was encrypted.  Its files will be readable on the new disk.`  The
  same for a `.fscrypt` directory at the top of a file system.  Tested with
  records made by hand only.

## 2. The systems

69 of the 82 rows in `SUPPORTED` (`holt/src/osrel.rs`) are Linux (seen, 2026-12-27).
All 69 are below.

**Mondo** says whether Mondo can make a backup there:

- **native**: Mondo finds the boot loader, the kernel and the ESP by itself
  (source).  It may still have to be built, and the trials needed small
  replacements and files everywhere ("The backup recipe").  Whether a
  distribution's own package exists wasn't settled: mondorescue.org answered
  503 on 2026-12-22;
- **workaround**: needs more, one of:
  - *ESP*: on UEFI Mindi wants a FAT file system mounted at exactly
    `/boot/efi`, or that `mount /boot/efi` works; else it stops, and Mondo with
    it (source: `mindi` 2253 to 2260, `libmondo-archive.c` 381; and real, on
    `endeavouros-grub`: `ERROR: You have to mount your (U)EFI partition when using
    mindi`, of which the user sees `Failed to generate boot+data disks`).  A user's
    way round is a line for `/boot/efi` in fstab, or a bind mount there: with the
    ESP bound at `/boot/efi` the backup of the same guest was made, and no record
    shows it (real);
  - *loader*: `-l RAW` for a loader Mondo doesn't know;
  - *kernel*: `-k FILE` where Mindi doesn't find the running one;
  - *musl*: a C library Mondo wasn't written for; the build may fail;
- **no**: not expected ever;
- **not settled**: whether Mindi finishes with ZFS as `/`.  It doesn't matter
  here: `layout` refuses these in any case.  With F2FS and btrfs it does (real).

Someone who really used Mondo on a "workaround" machine must have found the
same trick, so such backups will be rare.

Mondo has run on fourteen of them: Debian 12 and 13, Ubuntu 24.04 and 26.04, Mint 22,
Rocky 10, Fedora 44 and EndeavourOS ("Stage 1"), and MX Linux 25, Zorin 18, neon 24,
elementary 8, Devuan 6 and Kali ("Stage 2").  **Today** is what `layout` does
with that guest since stage 2, on modelled records where there is a dump; "real" where
Mondo's own records of that guest gave the same; "**proven**" where such a backup was
restored and the user approved it.  **Target** "records" means tier 2 without a
restore.  Guests' layouts are from their dumps in `holt/tests/corpus`; "no
dump" means from the build script or design document, and that tier 1 can't
model it until a dump was taken.  "held": Test2 doesn't restore this guest yet
(`testvm/test2/holds.json`), so a failure here may be bko-holt's own.

### The 19

| System | Guest: firmware, disks | Mondo | Today | Target | Stage |
|---|---|---|---|---|---|
| Debian 12 | `debian12`: BIOS, MBR, ext4 | native, real | **proven** | keep | 0 |
| | `truenas25`: ZFS, an appliance, ESP not mounted | no | `os_unsupported` | refused as TrueNAS: done | 1 |
| Debian 13 | `mx25`: BIOS, MBR, ext2 `/`, ext4 `/boot` | native, real | **proven**, as MX Linux | keep | 2 |
| | `debian13-4kn`: UEFI, 4096-byte sectors, ext4 | native, real | **proven** | keep | 2 |
| | `debian13-old`: BIOS, MBR with logical partitions, ext4 as an older system made it; from `testvm/mondo/made.sh`, no guest of its own | native, real | **proven** | keep | 2 |
| | `debian13`: BIOS, MBR, btrfs, one sv | native, real | **proven** | keep | 3 |
| | `debian13-sv`: the system of `debian13` with 7 sv, 3 of them mounted; from `made.sh` | native, real | **proven** | keep | 3 |
| | `debian13-stack`: UEFI, 2 disks, RAID 1, on it LUKS2, LVM, ext4 `/`, XFS `/srv`; 2 ESPs | native | `luks` | proven | 5 |
| | `debian13-hostile`: UEFI, LUKS opened by a key file in `/`, ext4, XFS | workaround: `PARTLABEL="..."` in fstab, at which Mindi stops; real without it | `luks` | proven | 4 |
| | `debian13-zfs`: BIOS, ZFS | not settled | `zfs` | refused | 1 |
| | `proxmox9`, `proxmox9-mirror`: ZFS; no disk and no ESP in fstab | no | `os_unsupported` | refused as Proxmox: done | 1 |
| Debian 14 | `debian14`: UEFI, LUKS2 XFS, btrfs `/home`, ZFS data pool; no dump, held | native | `luks` | proven, pool left out | 4 |
| Ubuntu 24 | `ubuntu24-uefi`: UEFI, ext4 | native, real | **proven** | keep | 0 |
| | `ubuntu24-luks`: UEFI, LUKS, LVM, ext4 | native, real | `luks` | proven | 4 |
| | `ubuntu24`: BIOS, ZFS | not settled | `zfs` | refused | 1 |
| Ubuntu 26 | `ubuntu26-uefi`: UEFI, ext4 | native, real | **proven** | keep | 2 |
| | `ubuntu26-luks`: LUKS, LVM, ext4 | native | `luks` | proven | 4 |
| | `lubuntu2604`: LUKS2 ext4, dracut; no dump, held | native | `luks` | proven | 4 |
| | `kubuntu2604` (chopin only): LUKS2, btrfs, 3 sv; no dump, held | native | `luks` | proven | 4 |
| | `linuxlite82` (chopin only): LUKS1 ext4, LUKS1 swap; no dump | native | `luks` | proven | 4 |
| | `ubuntu26-raid`: UEFI, 4 disks, RAID 10, LVM, ext4 | native, real | `md` | proven | 5 |
| | `ubuntu26-zfs`, `ubuntu26-zfsmirror` | not settled | `zfs` | refused | 1 |
| Linux Mint 22 | `mint22-ext4`: BIOS, MBR, ext4; from `made.sh` | native, real | **proven** | keep | 2 |
| | `mint22`: BIOS, MBR, F2FS | native, real | **proven** | keep | 3 |
| Zorin OS 18 | `zorin18-ext4`: BIOS, MBR, ext4; from `made.sh` | native, real | **proven** | keep | 2 |
| | `zorin18`: BIOS, MBR, NILFS2 | native, real | **proven**; one journal differs | keep | 3 |
| KDE neon 24 | `neon24`: UEFI, ext4, swap file | native, real | **proven** | keep | 2 |
| elementary OS 8 | `elementary8`: UEFI, LVM, ext4 | native, real | **proven**, on a disk 4 GiB larger | keep | 2 |
| | `elementary8-luks`: LUKS, LVM | native | `luks` | proven | 4 |
| TUXEDO OS 24 | `tuxedo` (cinqcent only): UEFI, ext3 `/boot`, LUKS2, LVM, ext4; no dump, held | native | `luks` | proven | 4 |
| Devuan 6 | `devuan6`: BIOS, MBR, ext3, ext4 `/boot`, sysvinit | native, real | **proven** | keep | 2 |
| Kali | `kali`: UEFI, ext4, no shim | native, real | **proven** | keep | 2 |
| Rocky 10 | `rocky10-lvm`: BIOS, GPT, XFS, LVM | native, real | **proven** | keep | 0 |
| | `rocky10`: BIOS, MBR, XFS | native | passes | records; not done | 2 |
| | `rocky10-old`: the system of `rocky10` on XFS without the newer features; from `made.sh` | native, real | **proven** | keep | 2 |
| | `rocky10-raid5`: BIOS, 3 disks, RAID 1 `/boot`, RAID 5 with LVM, XFS | native | `md` | proven | 5 |
| | `rocky10-thinlvm`: thin volumes; held | native, real | `lvm_segment` | proven | 5 |
| AlmaLinux 10 | `alma` (cinqcent only): LUKS2, LVM, XFS; no dump | native | `luks` | proven | 4 |
| CentOS Stream 10 | `centos` (cinqcent only): XFS on 3 LUKS2 partitions; no dump | native | `luks` | proven | 4 |
| Fedora 44 | `fedora44`: BIOS, MBR, btrfs, 3 sv, 2 of them mounted, ext4 `/boot` | native, real | **proven** | keep | 3 |
| | `fedora44-uefi`: UEFI, btrfs, XFS `/boot` | native, real | **proven** | keep | 3 |
| | `fedora44-raid`: UEFI, 2 disks, RAID 1 for all, the ESP too (metadata 1.0), btrfs | native | `md` | proven | 5 |
| | `kinoite44`: an ostree system with Fedora's name | no | `os_unsupported` | refused: done | 1 |
| Fedora 45 | `kinoite45`: an ostree system with Fedora's name | no | `os_unsupported` | refused: done | 1 |
| | none found with Mondo's disks; to build | native | by its disks | proven | 4 |
| Nobara 44 | none found on the hosts; LUKS2, LVM, ext4 | native | `luks` | proven | 4 |
| Ultramarine 45 | `ultramarine45` (chopin, copland): UEFI, LUKS2, btrfs, 2 sv, ext4 `/boot`, SELinux | native | `luks` | proven | 4 |

The variants `mint22-ext4` and `zorin18-ext4` have the disks most users of these two
have.  `testvm/mondo/made.sh` copies the system of `mint22` and `zorin18` onto ext4 that
their own `mkfs` makes ("Counting guesses").  They aren't added as guests.

### 25 more with GRUB 2

Refused today by name (`os_unsupported`), whatever their disks.  The first
guest is the one restored; those after "Later" give records only.

| System | Guest: firmware, disks | Mondo | What `layout` must learn |
|---|---|---|---|
| Arch Linux | `arch`: BIOS, MBR, ext4.  Later `pearos2611`: UEFI, LUKS | native | mkinitcpio; kernel names (1) |
| Artix | `artix-s6`: BIOS, ext4.  Later `artix-dinit`: JFS | native | as Arch; JFS |
| Alpine 3 | `alpine325`: BIOS, MBR, XFS, ext4 `/boot`.  Later `alpine324-uefi`, `-lvm`, `-luks`; no dump of these three | workaround: musl | mkinitfs; kernel names (1) |
| Peppermint | `peppermint` (chopin, cinqcent): UEFI, LUKS1, ext4; no dump | native | only the fallback loader |
| SparkyLinux 8 | `sparky` (chopin only): UEFI, LUKS1, ext4; no dump | native | the Debian family's |
| CachyOS | `cachyos`: BIOS, JFS, ext4 `/boot`.  `cachyos-zfs`: refused | native | JFS; kernel names (1) |
| Void | `void-musl`: BIOS, btrfs, ext4 `/boot`.  `void-zbm`, `void-zbm-enc`: ZFS, refused | workaround: musl | dracut without BLS |
| openSUSE Tumbleweed | `tumbleweed`: BIOS, MBR, btrfs, many sv | native | sv below `/@`; the default sv |
| openSUSE Leap 16 | `leap16`: UEFI, btrfs, root in a snapshot | native | `/@/.snapshots/1/snapshot` as root |
| Mageia 10 | `mageia10`: UEFI, ext4, ESP at `/boot/EFI`.  Later `mageia10-luks`; no dump | workaround: ESP | that ESP |
| PCLinuxOS | `pclinuxos`: UEFI, ext4, ESP at `/boot/EFI`.  `pclinuxos-bios` (native): XFS | workaround: ESP | that ESP; its mkinitrd |
| EndeavourOS | `endeavouros-grub`: UEFI, ext4, ESP at `/efi`.  `endeavouros`: systemd-boot, stage 7 | workaround: ESP; real | kernel names (1); dracut |
| Manjaro | `manjaro`: UEFI, btrfs, 4 sv | native | kernel names (2) |
| BigLinux | `biglinux`: UEFI, btrfs | native | kernel names (2) |
| Garuda | `garuda`: UEFI, btrfs | native | kernel names (1); dracut |
| Obarun | `obarun` (cinqcent only): LUKS, XFS, ESP at `/boot`; no dump | workaround: ESP | kernel names (1) |
| Gentoo | `gentoo`: UEFI, LVM, ext4, XFS `/home`, ESP at `/efi`.  `gentoo-systemd`: LUKS, ESP at `/boot`, kernel `kernel-VERSION` | workaround: ESP | its family; that kernel name |
| Chimera | `chimera`: BIOS, XFS, ext4 `/boot`.  `chimera-uefi`: systemd-boot, stage 7.  `chimera-zfs`: refused | workaround: musl | initramfs-tools on a system that isn't Debian's |
| AnduinOS 2 | `anduinos2`: UEFI, btrfs, several sv | native | dracut on Ubuntu |
| Linux Mint 27 | none; its installer makes UEFI, LUKS2, ext4 | native | the Debian family's: Ubuntu 26.04 with initramfs-tools |
| LMDE 7 | none; its installer makes UEFI, LUKS2, LVM, ext4, swap | native | the Debian family's: Debian 13, under Linux Mint's `ID` |
| Parrot OS 7 | `parrot7` (cinqcent only): UEFI, LUKS1, btrfs, `/boot` in it; no dump | native | the Debian family's |
| OpenMandriva ROME | none; its installer makes UEFI, LUKS1, ext4, `/boot` in it | native | dracut without shim |
| openmamba | `openmamba` (cinqcent only): UEFI, LUKS1, btrfs, `/boot` in it; no dump | native | dracut with `/boot/grub` |
| MocaccinoOS | none; its installer makes UEFI, LUKS1, ext4, `/boot` in it | native | its kernel's name, `kernel-vanilla-x86_64-VERSION-mocaccino` |

The last six joined bko-holt's list after this plan was written, and were added from
their design documents, LMDE 7 on 2026-12-27 and the others on 2026-12-26.  Mondo never
ran on them, and the plan's 19 cells and hours of stage 6 don't count them.

Kernel names: `layout` takes only `/boot/vmlinuz-V` where V is a version and
`/usr/lib/modules/V` is there (seen, `boot.rs`).  (1) has no version in the name
(`vmlinuz-linux`, `vmlinuz-lts`); (2) has a short one (`vmlinuz-7.1-x86_64`)
with no modules of that name (seen in the dumps).  Without the change they
would be refused as `partial_backup`.  ESPs at `/efi` and `/boot` are read
already; `/boot/EFI` isn't.

Target: proven, in stage 6.  Where Mondo can't be built, "modelled", and the
row stays refused with a text that says so.

### 7 with another boot loader

On UEFI Mondo always takes the loader to be GRUB, and stops if there is no
GRUB configuration.  Only `-l RAW` gets past that (source).  A user of these
systems must have used `-l RAW`, so such backups will be rare.  All but the
BIOS Slackware are "workaround".

| System | Guest: loader, disks | Needed besides `-l RAW` |
|---|---|---|
| Pop!_OS 24 | `pop24`: systemd-boot, ext4 | |
| Solus 4 | `solus49`: systemd-boot, ext4 | ESP (at `/boot`, not in fstab, so it isn't in the mountlist either); `-k` |
| AerynOS | `aerynos`: systemd-boot, F2FS | ESP (at `/efi`); probably `-k` |
| KaOS | `kaos` (cinqcent only): Limine; no dump | ESP (at `/boot`); `-k` |
| Omarchy | `omarchy`: Limine, LUKS, btrfs | ESP (at `/boot`); probably `-k` |
| PikaOS 4 | `pikaos4`: rEFInd, XFS, ext4 `/boot`.  Later `pikaos4-luks`: btrfs | |
| Slackware 15 | `slackware15`: BIOS, LILO, ext4; LILO is native to Mondo, no `-l` needed.  `slackware15-uefi`: ELILO, XFS | its kernel is `vmlinuz-huge-VERSION`, which `layout` must learn |

Target: proven, in stage 7, if the user wants it (decision 2).

### 18 that Mondo can't have backed up

Mondo is installed into the running system, reads `/etc/fstab`, and restores
files into file systems it made itself.  None of that fits these.  That no
Mondo backup of them exists is knowledge, not proof.

| System | Guest | Why not |
|---|---|---|
| Vanilla OS 3 | `vanilla3` | two read-only roots in thin volumes, renewed as images |
| Bazzite 44 and 45, Aurora 45 | none; Kinoite is their base (`kinoite44`, `kinoite45`) | ostree |
| SteamOS 3 | `steamos3` | A/B images, read-only |
| KDE Linux | `kdelinux`, `kdelinux-luks` | an image; no fstab (Mindi stops without one) |
| GNOME OS | `gnomeos51`, `gnomeos51-tpm` | verity images |
| Ubuntu Core 24 | `uc24`, `uc24-fde` | snaps; no packages can be installed |
| openSUSE MicroOS | `microos` | read-only root, a snapshot for each update |
| Aeon | `aeon` | the same, with a TPM |
| Qubes OS | `qubes43` | dom0 has no network; thin volumes; Xen |
| Tiny Hat | `tinyhat64` | a squashfs and an overlay; no fstab |
| Puppy | none found | the same kind |
| EasyOS 7 | `easyos` (czerny only) | the same kind, with containers |
| ZimaOS | none found | A/B images |
| deepin 25 | `deepin25` | read-only system parts under an overlay |
| Nitrux 7 | `nitrux7` | a read-only root under an overlay; no dpkg database |
| openKylin 3 | `openkylin`, `openkylin-custom` (chopin only) | ostree |
| NixOS 26 | `nixos2605` | no `/sbin` and `/usr/bin` as Mondo expects; bcachefs |
| Guix System | `guix15` and 4 more | the same paths |

**Their test** needs no Mondo.  A modelled backup of each guest that has a dump
(`tests/model.rs`), and a small one by hand, an os-release and a few names, for
each of them (`grade.rs`), must be refused with this text, never planned:

`the system is ...; bko-holt can restore it from a BackOtter backup, but Mondo
Rescue can't back up systems of this kind, so this backup can't be complete`

The same for `kinoite44`, `kinoite45`, `truenas25` and Proxmox, whose os-release says
Fedora or Debian: they must not pass as the plain system.  For Proxmox two more
modelled backups have LVM instead of ZFS, one of them with a thin volume; else
ZFS alone would get it refused, and the test would prove nothing.  Backup Server,
Mail Gateway and a Debian with Backup Server's client are modelled on `debian13-4kn`
by the names of their packages; the first two must be refused, the third made.

**Counted**: 19 + 25 + 7 + 18 = 69.  By the column "Mondo", for each system's
first guest: 37 native (19 + 17 + 1), 14 workaround (0 + 8 + 6), 18 no.

## 3. What else varies

No cross product: with 45 systems, 2 firmwares, 2 tables, 8 kinds of volume
and 5 compressors it would be thousands of restores.  Instead **each usual
value is restored for real at least once, on the system where it is most
usual**.  The rare ones, and combinations, are tested on records.

| What | Values | Restored for real on | Records only |
|---|---|---|---|
| Firmware, table | BIOS+MBR, BIOS+GPT, UEFI+GPT; logical partitions | done, and every stage; logical: `debian13-old` (2) | UEFI+MBR; MBR over 2 TiB |
| Sectors | 512, 4096 | `debian13-4kn` (2) | |
| ext2, ext3, ext4 | each as `/`; ext4 of an older release | `mx25`, `devuan6`, `debian13-old` (2) | small ones |
| XFS | with today's features; with older ones | done; `rocky10-old` (2) | other feature sets |
| btrfs | one sv, named sv, sv under `/@`, root in a snapshot; a default sv that isn't the top, an sv not in fstab | 3 (`debian13-sv` for the last two), 6 | more than one device: refused |
| F2FS, NILFS2, JFS | as `/` | 3, 6 | |
| LVM | linear; UEFI with LVM; thin | done; `elementary8` (2); 5 | striped, mirrored, cached, a stale `/etc/lvm/backup` |
| RAID | 1, 5, 10, with LVM on top; metadata 1.0 and 1.2 | 5 | 0, 6, metadata 0.90, a degraded array, RAID 10 with another layout than mdadm's default |
| LUKS | below LVM, below btrfs, plain; 1 and 2; a key file in the backup; swap with a random key; on RAID | 4; on RAID: `debian13-stack` (5) | a key file elsewhere, TPM, a name without a digit (Mindi leaves it out of the mountlist: source) |
| Disks | 1, 2, 3, 4 | 5 | a data disk without files |
| Target disk | same size; larger; smaller | larger: `kali` (2) | smaller: `load --fit` and its refusal |
| Archive | afio or star; gzip, bzip2, lzop, lzma, none | unpacked: done.  Stage 2 alternates; lzma: `debian13` (3); `.xz` of 3.3: `debian13-sv`, 2026-12-27 | |
| Slices | a file cut into pieces | one 300 MB file in each source | damaged slices: exist in `unpack`'s tests |
| Media | one ISO; several; a directory | several ISOs: `ubuntu26-uefi` (2) | missing and mixed media: exist |
| SELinux | labels in the backup | done; `fedora44`, `centos` | star without them: `no_labels` |
| Mondo | 3.2.2; 3.3 | everywhere; `debian13-sv`, 2026-12-27 | 3.3 of any other system; 2.x and 3.0 from their source |
| Log | there | everywhere | missing, cut, of an older fdisk |

**Mondo 3.3** isn't released; only a development snapshot was looked at.  Its
records differ for btrfs: a correct mountlist line, a list of subvolumes in the log and
scripts that make them, but only if `subvol=` comes first in the options (source, and real).
`layout` doesn't read any of these yet.  One backup by it was restored
("Older systems and Mondo 3.3"; not counted in the 62).

### Sources made to defeat a guess

Our guests are nearly all fresh installs, on which the usual defaults are right
almost by construction: 67 of the 80 ext file systems in the Linux dumps have
one of two feature sets, and all have 256-byte inodes (seen).  So four cells
have a source that contradicts the guess.  Three are small guests, copied in a
work directory onto file systems made on purpose:

| Name | From | What is odd | Stage |
|---|---|---|---|
| `debian13-old` | a Debian 13 with BIOS | MBR with logical partitions; ext4 with the features of Debian 11 and far more inodes than usual; `/boot` with 1024-byte blocks | 2 |
| `rocky10-old` | `rocky10` | XFS without the newer features | 2 |
| `debian13-sv` | `debian13` | btrfs whose default sv isn't the top one; an sv mounted by hand, one not mounted, a snapshot | 3 |
| `debian13-hostile` | as it is | a key file in `/`, and swap with a random key added | 4 |

A pass here means: the restored system starts, and the page named the
difference beforehand and said truly what it leads to.

## 4. The tests

### Tier 1: modelled records

`holt/tests/corpus/GUEST/src.json` holds dumps of our guests: bko-holt's own
truth about a machine.  A script turns each into the records Mondo 3.2.2
would have written there, `layout` makes a layout of those, and that is
compared with the dump.  No guest and no Mondo needed.

- **Where**: `mondo/tests/model/make.py` writes the records, in the form of the
  fixtures.  `mondo/tests/model.rs` runs `layout` on them, with Mondo's log and
  without, and `mondo/src/layout/judge.rs` compares ("Judging a guess").  The
  same comparison takes a real backup with its `dump.json`.
- **Needs python3**, in `cargo test` too.  Where it isn't there these tests fail and
  say so; they are never skipped in silence.  To leave them out on purpose:
  `cargo test -- --skip layout::model`, which cargo counts as filtered out.
- **Made from the dump**: `mountlist.txt`, `mondorestore.cfg`,
  `i-want-my-lvm`, the log's `fdisk -l`, `df`, `df -i`, `/proc/partitions`,
  `mdstat`, swaps and command line, `/etc/fstab`, os-release, and the names of
  kernels and loaders.
- **From templates**, since a dump doesn't hold them: `mke2fs.conf`, the frame
  of `grub.cfg`, `/etc/lvm/backup/VG`.  The comparison mustn't count what came
  from a template as proof.
- **Mondo's faults are modelled too** (source, and since the calibration real but
  for the first and the last): partitions whose device has no digit in its name left
  out, but never an LVM volume; LVM sizes as whole percents rounded down, or no
  `lvcreate` lines at all if the group's name has a `-`; a RAID's size as `-1`; the
  broken, doubled lines for btrfs subvolumes; an ESP that isn't in fstab left out.
- **Calibration**: the model counts for one kind of disks only after a real
  backup of that kind agreed with it.  Eleven small real backups in stage 1 gave
  that, each with a `bko-holt dump` taken in the same boot, not redacted: the
  three proven guests, and one for each new kind ("Stage 1").  The corpus dumps
  can't serve: their ids and names are made up, and they are from other days,
  with other kernels (seen: debian12's has 6.1.0-54, the fixture 6.1.0-58).
  Compared is the text of each record.  What differs must be on a short list
  with a reason each; a UUID, a kernel or a size may not be on it, as they are
  the same in one boot.
- **Until then** a result of this tier is "uncalibrated" for that kind.  Since
  2026-12-24 that is so only for JFS (6) and ZFS (refused in any case).
  Sectors of 4096 bytes left the list with the cell `debian13-4kn`, ext3 with `devuan6`,
  ext2 with `mx25`, NILFS2 with `zorin18`.  Else the model and the
  parser could share one misreading of Mondo's source and agree.
- **Guests without a dump**: 13 that have a cell, marked in the matrix.  They
  get their dump in that cell, so for them tier 2 comes first.
- **Besides**: the sample `mountlist-md.txt`, `mdstat.txt`, `raidtab-md.txt`
  and `mountlist-mpath.txt` of Mondo's own tests (seen, `mondo/test` in its
  source) become inputs for the parsers.
- **Limit**: it tests our reading of Mondo's source, not Mondo.  Wherever
  tier 2 disagrees, the model is corrected.

**The calibration** of one guest, or of several:

    python3 -I mondo/tests/model/calibrate.py --keep KEEP \
        --note mondo/tests/model/calibrated.tsv DIR/GUEST ...

DIR/GUEST has the medium or its `.iso`, `dump.json`, and what a backup of `/etc`
alone leaves out, read in the guest: `names`, `files/`, `odd`, `loaders`.  It
says of each record `same`, `same but for` a reason, `not compared` with the
reason, or DIFFERENT with the lines, and ends with 1 if one is different.  What it
lets pass is `ALLOWED` in the script (what a dump leaves out by design: file systems
on no disk, comments, Mindi's RAM disks, how full a disk is, how the backup was
made).  Where only a part of a record can be compared, `PARTS` says which.  What
isn't compared at all is in `SKIPPED`; a record that is in none of these lists
counts as different, so a new one can't be passed over.

`--self-test`, which `cargo test` runs on eight dumps, alters each UUID, kernel and
size there is in the records, and in every record that is compared something else that
counts: a loader's name in `BOOTX64.CSV`, a word of the ESP's `grub.cfg`, a tenth of
the files below a mount point.  It must see every change: on the eleven real dumps it
saw 601 of 601.  Without a dump it fails.
`--note` adds the guests without a difference to `calibrated.tsv`, and their kinds of
disks leave the column `uncalibrated` in `results.tsv`.  `--keep` leaves them as
fixtures, and

    BKO_MONDO_JUDGE=KEEP cargo test --lib judge_these -- --ignored --nocapture

holds their layouts against their dumps.  The same runs in `cargo test` on the
fixtures that these backups became ("Tier 2"), so a change of the model that the real
records don't bear out fails there, without any medium.

**The calibration: what came out**, 2026-12-23.  All 11 backups agree with the model
in every record that is compared, but for what `ALLOWED` and `PARTS` name.  These are
not compared, and the script says so of each:

| Record | Why |
|---|---|
| `mke2fs.conf`, the system's and Mondo's copy | a dump doesn't have it.  The model takes one of another machine, and it is a different one on 8 of the 11 |
| the rest of the log | its sections are compared one by one, with the lines on what was left out; `layout` reads nothing else |
| a file of `/etc/default/grub.d` by itself | a dump has what the files set together, not their names.  That is compared, as part of `/etc/default/grub` |
| the backup's serial number | Mondo makes up a new one each time |
| `dump.json`, `templates`, `stops` | not Mondo's |

And of these only a part:

| Record | What is compared |
|---|---|
| `grub.cfg` in `/boot` | modules, UUIDs with the command they are for, kernels, language |
| LVM's file in `/etc/lvm/backup` | all values, not the frame and the times |
| `BOOTLOADER.MBR` | the first 16 bytes, where GRUB's core is, and the disk's signature |
| `grubenv` | its line `env_block=`, the one that `layout` reads |
| the numbers of files | below a mount point with ext, XFS or FAT: exactly.  In the file system of `/`: the sum, to a factor of two, since a dump has an old number of inodes there.  With btrfs, F2FS and NILFS2: nothing, a dump has no number |
| the numbers of big files | in `/boot` and below other mount points: exactly.  Elsewhere a dump lists none |

From the start all mountlists and
`mondorestore.cfg` did: the `-1` of an array, btrfs's doubled lines, LUKS as
`/dev/dm-0` in the mountlist and `/dev/mapper/dm_crypt-0` elsewhere, and a boot device
cut off to `/dev/mapper/vda`.  Two more runs were to end without a backup, and did,
with the words that the model has: `debian13-hostile` as it is, whose fstab has
`PARTLABEL="..."` (`Your system uses a LABEL partition ..., but you lack the tool to
support it`), and `endeavouros-grub` without the way round ("The backup recipe").
There is nothing of theirs to compare.

What the model had wrong, each corrected for every guest:

| Record | We thought | It is |
|---|---|---|
| log, `/proc/mdstat` | always there | only where `md` is loaded: built into the kernels of Ubuntu, Mint, Fedora and Red Hat, a module on Debian and Arch.  Else `No pseudo file /proc/mdstat` |
| `i-want-my-lvm` | a thin pool isn't in it | it is, like any volume |
| log, fdisk | lists all that LVM has | not LVM's private devices (`_tmeta`, `_tdata`, `-tpool`) |
| the same | the line `I/O size` is the disk's | it follows what is below: 64 KiB for a thin pool, 512 KiB and 1 MiB for RAID 10, and volumes inherit it |
| log, `/proc/partitions` | by kind of device | an array comes before the volumes on it |
| `i-want-my-lvm`, its first lines | `/usr/sbin/lvm` | `/usr/bin/lvm` on Arch's family and on Fedora from 42 |
| `grub.cfg` (not Mondo's) | a bare frame | the entry's name has the UUID of `/`; `cryptomount` for a `/boot` on LUKS; the volume as `lvmid/...`, in `search` too; Red Hat's `kernelopts` |
| `grub.cfg` on the ESP (the same) | always one plain `search.fs_uuid` | for a `/boot` on LUKS `cryptomount -u` before it and `cryptouuid/...` in it, for one on LVM `lvmid/...` |
| `BOOTX64.CSV` (the same) | the label is the directory's name | Ubuntu's says `Ubuntu`.  Its size, which a dump has, must fit |
| numbers of files (the same) | an ext has 12 inodes of its own | 11, and one more with `orphan_file` |
| `mdadm.conf` (the same) | in `/etc` | in `/etc/mdadm` on Debian's family |
| names (the same) | | crypttab's key file; `vmlinuz.old` in `/boot`; Ubuntu 26.04 has dracut, and `initramfs-tools-core` beside it; Arch's microcode images, its fallback image and its one `ld-linux`; an empty `VERSION_CODENAME` on Fedora |

And the calibrator took six harmless things for a difference: numbers of inodes for
sizes; the example of a UUID in crypttab's own comment; a kernel called `linux`; the
order of lines in os-release and `mdadm.conf`; `/etc/default/grub` without its
drop-ins; F2FS's inodes, which no dump has.  None of the eleven is let off a UUID, a
kernel or a size.

**The cells of stage 2** (2026-12-24): `debian13-4kn`, `elementary8`, `debian13-old`,
`devuan6`, `kali` with its newest and with an older kernel, `mint22-ext4`, `mx25`,
`neon24`, `rocky10-old`, `ubuntu26-uefi` and `zorin18-ext4` agree with the model too.  They
brought two things it didn't have: the log's line `Excluding paths`, with all that Mondo
leaves out, and that Mondo counts the files of mounted snaps, which a dump leaves out.  And
one harmless difference: `memtest86+`'s files in `/boot` and its two entries in GRUB's menu,
which a dump doesn't have, and which are no kernel for `layout` either.

**The small backups of stage 3** (2026-12-24): `debian13-sv`, `fedora44-uefi` and `zorin18`,
of `/etc` alone, and `debian13`, `fedora44` and `mint22` of stage 1 agree with the model as
well.  What they showed:

- Mindi finishes with NILFS2 as `/`, and its mountlist has an ordinary row;
- Fedora's `grub.cfg` on the ESP is a small one, `search` and `configfile $prefix/grub.cfg`,
  as Debian's.  The model had it wrong;
- Mondo records no subvolume, default subvolume, read-only flag, snapshot, `chattr +C` or
  feature of a btrfs.  What else it lacks is in mondo-layout.md, "btrfs".

**The cells of stage 3** (2026-12-25): the whole backups of the six that were restored agree
with the model too, and brought nothing that it hadn't.

**What the real records, and the model corrected by them, showed of `layout`**:

| Fault | Now |
|---|---|
| `/etc/default/grub.d/*.cfg` wasn't read, though it overrides `/etc/default/grub` (Debian has `init-select.cfg` there) | read, in the order of the names; one that can't be read is `not_known` |
| a thin pool was refused as `not_understood`, because LVM hides its spare part | `lvm_segment`: "the volume rl_rocky10-thinlvm/pool00 is of the type thin-pool; only linear and striped ones can be made."  Never plain ones instead |
| on Ubuntu 26.04 the lost name of `/usr/bin/dracut` changed the initramfs program without a word, and with it there was a false alarm that two are installed | what dpkg has installed decides |

**Tier 1: what came out** (2026-12-23, and since stage 3; `mondo/tests/model/results.tsv`, which
`BKO_MONDO_WRITE=1 cargo test --lib layout::model` writes and the plain test
checks).  86 rows of the matrix have a dump (`ultramarine45`'s and `mageia10-luks`'s since
2026-12-26).  Each gives what its row says, once
five rows were corrected:

| Result | Rows | |
|---|---|---|
| made | 18 | `debian12`, `mx25`, `debian13-4kn`, `ubuntu24-uefi`, `ubuntu26-uefi`, Mint and Zorin on ext4, `neon24`, `elementary8`, `devuan6`, `kali`, `rocky10`, `rocky10-lvm`; since stage 3 `debian13`, `mint22`, `zorin18`, `fedora44`, `fedora44-uefi`.  No value differs from the dump in silence, with Mondo's log or without |
| refused for their disks | 13 | `luks` 6, `zfs` 4, `md` 3 |
| refused by name | 55 | `os_unsupported` |

All 18 are of kinds that are calibrated, since 2026-12-24 `mx25`'s ext2 and `zorin18`'s
NILFS2 too.  Of the systems that `layout` doesn't take, AnduinOS 2, openSUSE Leap 16 and
Tumbleweed have btrfs with more subvolumes, 6, 10 and 8 of them.  A test gives their records another
system's name, only to compare what is said of the btrfs: no value differs in silence.
The corrected rows:

| Row | Was | Is | Why |
|---|---|---|---|
| `truenas25`, `proxmox9`, `proxmox9-mirror` | `zfs` | `os_unsupported` | known by name now |
| `mx25` | system "Debian 13" | "MX Linux 25" | a grade of its own |
| `debian13-hostile` | Mondo: native | workaround | its fstab has `PARTLABEL="..."`, and Mindi stops at the quote and asks for the device's name (source; real) |

The column `mkfs` (who made the file systems) is filled in for the 19, from the
scripts that build the guests.  With stage 3 the five rows with btrfs, F2FS and NILFS2 on
one disk give `made`, and `fedora44-raid` `md` instead of `btrfs`: with its btrfs taken,
RAID is the reason.  These five are `proven` since 2026-12-25, and so is `debian13-sv`, whose
row is new and has no dump in the corpus.  `fedora44-raid` was never restored, and stays as it
was.

**Faults of `layout` that the model found**, each fixed, with a test:

| Fault | Now |
|---|---|
| the doubled lines that Mindi writes for btrfs subvolumes, and the size `-1` it gives an array, were `not_understood`, with a raw line as the reason | `md` says what is wrong, and since stage 3 a doubled line of btrfs is read as a right one.  On another file system it is `not_understood` still |
| without Mondo's log the disk was guessed up to 1 MiB larger than it must be, which was more than the real disk had on 5 of the 13: `load` would have refused the machine's own disk | just as large as what is recorded, and the table behind it |
| systems made from Ubuntu with a directory of their own on the ESP, such as KDE neon: that `EFI/ubuntu/grub.cfg` was missing, which Ubuntu's signed GRUB reads, went unsaid | `efi_grub` |

**What the dumps don't hold**, so that the model makes it up or leaves it out: os-release's
`NAME` and `ID_LIKE`; `mke2fs.conf`; the text of `grub.cfg` (only its modules, UUIDs,
language and default kernel) and of `BOOTX64.CSV` (only its size); the checksums of loaders
(only which are the same); lists of names, and so how many files are below a directory (only
the inodes in use); comments in `fstab`, `system.devices` and SELinux's `config`; the
numbers of an array's members; the inodes of F2FS, NILFS2 and btrfs; file systems that are
on no disk.  The names of a machine's kernels and modules, its UUIDs and its sizes it does
hold, and those are compared.

#### Random machines

2026-12-25.  Two reviews found faults on machines that nobody had thought of: a subvolume
mounted by hand at a second place, a place mounted twice, a hidden one.  So
`mondo/src/layout/chance.rs` makes machines with one btrfs or two, each with some of eleven
subvolumes at some of fifteen places: by fstab and by hand, on top of each other and below
each other, twice at one place, the top level by hand, an ext4 in between, `noauto`, two
subvolumes on one line, a path as nobody should write it, a snapshot of Timeshift's, and
places without files.  The same number always gives the same machine.

For each one the test works out by itself, from `mount`'s lines, what the kernel showed at
each place, and from the layout what `load` mounts there.  Then it holds what the page says
against that: a subvolume that gets none of its files is told of, and no other; so are files
that go into another subvolume, the mixed ones, and those that become plain files; a second
place is only called so if there is a first; and nothing that a record names is missing in
silence.  1,500 machines run with each `cargo test`, more with `BKO_MONDO_MACHINES=N`.

As many machines have an ext4, an XFS and a FAT in fstab, three of them one below the other,
and on top of these, above them or in their stead a tmpfs, a share, another disk, a directory
of `/` or one another; some are automounts, and some logs have only `mount`'s lines or only
those of `df`.  Of each place the page must say that something else was there, what it was and
where the one below was to be seen besides, if and only if the kernel would have shown it so
(60,000 machines without a fault, 2026-12-25).

That the test knows what `load` mounts is checked with bko-holt itself, by the ignored test
`load_mounts_the_places_that_the_layout_has`.  Its first run writes the layouts and a list of
jobs into the directory `BKO_MONDO_PLANS`, bko-holt's `bs2_plan` plans them all
(`BS2_PLAN_JOBS`), and the second run reads the plans: each is made without a problem, each
subvolume of the layout is made, each mount is the one that the test expects, and `unpack`
finds what it looks for.

2026-12-25: 12,000 machines without a fault, and bko-holt's plans of 11,000 as expected.  The
code of the day before refused 716 of the first 1,500, 636 of them as `self_check`; now none
is refused.  Besides what the reviews had named, the check found:

- a place that fstab gives to one btrfs, with the other one mounted on it by hand, was called
  a damaged record, since the mountlist has fstab's place, mounted or not;
- a second btrfs that is left out, for want of files, was taken for a second device of the
  first one, and the backup was refused;
- a `noauto` line whose place had something of another device on it: `load` mounts that line
  then, and the layout went by the device's own mounts alone.

### Tier 2: records of real Mondo

The real `mondoarchive` runs in the guest.  Its records become a fixture.

- **Where**: `mondo/tests/fixtures/layout/NAME/`, cut by the `cut.py` that is
  there.  NAME is the guest's.  Up to 300 KB each.
- **There now**: beside `deb`, `ubuefi` and `rlvm` eight of the eleven of stage 1, each under
  270 KB with its whole dump.  Three are made (`debian12`, `rocky10-lvm`, `ubuntu24-uefi`), five
  refused for their true reason; all join in "Never silent".  And twelve
  whole backups of stage 2, all made.  Eleven are those that were restored and approved, one
  for each proven row: `debian13-4kn` (220 KB), `debian13-old` (180), `devuan6` (172),
  `elementary8` (288), `kali` (188), `mint22-ext4` (200), `mx25` (196), `neon24` (228),
  `rocky10-old` (208), `ubuntu26-uefi` (232) and `zorin18-ext4` (180). The twelfth,
  `kali-old-kernel` (180), is of the first round.  It was restored too, but its cell didn't
  pass, and no row goes by it.  And the six whole ones of stage 3, all made, restored and
  approved, one for each proven row: `debian13` (180), `debian13-sv` (188), `fedora44` (224),
  `fedora44-uefi` (240), `mint22` (204) and `zorin18` (176).  Two of these fixtures,
  `devuan6` and `debian13-sv`, are now of later backups of the same guests, of 2026-12-26,
  which were restored and judged since.  Until 2026-12-25 backups of `/etc`
  alone had these names, three from stage 1 and three made for stage 3.  `elementary8` was
  refused at first: without fdisk on the
  guest Mindi has no size for a PV (mondo-layout.md, "A size of -1").  Of a whole backup the
  fixture also has `room`: how many sets have files on which directories.
- **With each**: `truth.txt`, as today, and `dump.json`, a `bko-holt dump` of
  the guest taken just before the backup.  Not `src.json`: in the trials that is
  fsmeta's list.
- **Cheap form** where no restore is planned: a backup with `-I /etc`.  Mondo
  writes a full mountlist into one of those (real).  The list of names then
  comes from `find` in the guest, and the fixture's README says so.  All of stage 1's
  are so.  `layout` refuses such a medium itself: `partial_backup`, unless the disks are
  a reason before that.
- Golden files `NAME.json` and `NAME.plan`, and holt's test that plans them
  (`holt/tests/mondo_layouts.rs`), as today.

### Tier 3: a real restore

One cell is one guest:

1. Start the guest from its `fresh-install` snapshot, on an overlay, with a
   second disk for the backup.  Put in the usual awkward files: ACLs, xattrs,
   hard links, sparse files, odd names, one of 300 MB.
2. Install Mondo by the recipe; `bko-holt dump`; back up; shut down.
3. Read the source disk's metadata with `testvm/compare/fsmeta.py`.
4. Start the rescue system with empty disks and no network.  `layout`,
   compare with the dump, `--accept`, `load --through mount`,
   `unpack --layout`, `load --only boot`, `load --only close`.
5. `bko-mondo check`, then fsmeta on the target, compared with step 3.
6. Boot without the backup disk.  Log in; the same mounts, swap and SELinux
   mode as before; no unit failed that hadn't failed before.
7. `bko-holt dump` of the restored system, compared with that of step 2.

- **Where**: `testvm/mondo/cell.sh GUEST` and `testvm/mondo/recipe.sh`, run
  from a copy `~/backotter-work/mondo-wt` on a host picked by
  `testvm/pick-host`, under `cmp-run.sh --reserve D M` with
  `WEAR_TAG=mondo:RUN:GUEST`.
- **Not from nothing.**  HoltTest1 (`testvm/holttest1d/ht1.sh`) already does
  most of a cell: overlay, dump, fsmeta, a rescue VM with blank disks, `load`
  stage by stage, the restored disk's own boot, typed passphrases, and the
  preparation some guests need.  `cell.sh` starts as a copy of it with Mondo's
  backup and `unpack` in place of rustic-bko's.  A copy, because its runs record
  the SHA-256 of `ht1.sh` and `judge.py` (seen), and an edit could make passed
  HoltTest cells count as not run.  The restore scripts of 2026-12-22
  (`/home/m/mondostuff/trial-layouts-20261222/restore`) fill the gaps.
- **Data**: in `/mnt/bko-ram` while it runs.  A pass keeps the records, the
  layout, both dumps and the comparison, in `/bkoscratch/mondo/RUN/GUEST`;
  the ISOs are deleted.  A failure keeps everything.  That directory gets its
  line in `testvm/janitor-rules.tsv` together with `cell.sh`.  What
  `records.sh` uses today has its lines there: `/bkoscratch/mondo-s1/GUEST`
  (archived after 14 days), `/mnt/bko-ram/mondo-s1-GUEST` (only listed: the
  script deletes it) and `~/backotter-work/mondo-files` (kept).  The hosts get
  those rules only from `main`, so until the merge these directories are
  cleaned by hand; the janitor leaves what no rule names alone.
- **The rescue images share file system ids with two guests**: the one for UEFI with
  `ubuntu26-uefi`, the one for BIOS with `debian13`.  With such a guest's disk beside it
  a UUID could mean either.  So for `ubuntu26-uefi` the rescue system gets new ids first,
  alone in its machine (`testvm/mondo/new-ids.sh`), and a disk that is made from
  `debian13` is made by the other image.
- `testvm/holttest1d/judge.py` compares two dumps, and two fsmeta lists (its
  header, seen).  It is called as it is.  `testvm/mondo/judge.py` sorts its
  `DIFF` lines into the classes below, and holds the restored machine against the
  layout besides ("The judge of a cell").

### In the real rescue image

`testvm/mondo/stick.sh` restores a saved backup in BackOtter's own Linux rescue image
instead of the test rescuer: a `--test` image, on an overlay, whose console
`holttest1d/img-boot.py` answers.  The steps are `rescuer.sh`'s, so that what differs from a
cell is the image.  Its header has the options and the results.  Three things are its own:

- **Which programs ran** is recorded by absolute path and SHA-256, and what was handed in
  must be what runs.  A watcher in the image looks once a second at what runs, and a run in
  which it didn't see bko-mondo is HARNESS.  (In the first three, 2026-12-27, it saw systemd
  alone.  It gave all links in `/proc` to one `readlink`, and the image's, of uutils 0.12,
  ends at the first that it can't read, as a kernel thread's: so it looks, the program itself
  wasn't tried.)  The report says in which steps each program was seen.  The image of
  2026-12-17 has neither bko-mondo nor `bzip2` nor `lzop` (seen); from the next one that is
  built on they are in it (mondo-unpack.md, "In the rescue image").  With `IMAGE_ONLY=1`
  nothing is handed in, and a missing program ends the run; so does a bko-mondo or bko-holt
  that isn't the one of the image's record.
- **No other disk may change.**  The backup's disk and one that has nothing to do with it
  can be written to, and their ext4 says that its journal needs a replay.  A plain
  `mount -o ro` changes such a disk (tried); both must have the same SHA-256 afterwards.
- **With `--guided`** the restore is `bko-stick-mondo`'s, the command that a person uses
  (mondo-guided.md).  `guided.py` sits at the image's console, waits for the words of each
  screen, and types the answers.  All else is as without it, and two things are looked at
  besides: nothing is written to a disk before the word ERASE, and the calls that write are
  those of the page.  The command has `unpack`'s report as JSON; `guided.py watch` makes the page
  of it that `judge.py` reads, with the time of the command's own file, by which `judge.py` tells
  what came after `unpack`.  It ends before anything is judged, and if it failed that is
  HARNESS.  Written on 2026-12-29; it hasn't run in an image yet.  Three saved reports of
  2026-12-27 (`bz`, `rlvm`, `ubuefi`), turned into JSON and back by it, are judged as the originals.
- **The comparison** is `stick-judge.py`'s, on `judge.py`'s rules, for the backups of
  2026-12-22, of whose sources only the files were recorded, and of two what `blkid`,
  `sfdisk`, `tune2fs`, `xfs_info`, `pvs`, `lvs` and `efibootmgr` said: the same tools are
  asked on the restored system.  Their files unpacked anew (2026-12-27, on Bigfoot, without a
  boot stage) needed no rule that `judge.py` hadn't.  With the boot stage `rlvm` needed one, for
  the SELinux user of GRUB's files (mondo-unpack.md, "btrfs, F2FS and NILFS2").  What nothing
  was recorded of is called "not checked", in the last line after PASS too.  There is no run
  without the files' record.
- **A btrfs** is judged by the rules of a cell, the same functions of `judge.py`, with what
  `volumes.py` read of the source (`--volumes`): the subvolumes with their numbers, read-only
  flags and snapshots, the default one, the files in all of them, what is compressed, and what
  lies below the mount points.  A lost subvolume or default one that an open point names is
  "guessed wrong", as in a cell.  Without `--volumes` such a restore ends as HARNESS once the
  layout is there, before a disk is written (seen), and `stick-judge.py` says HARNESS too.
  Its profiles must be those that the source's `truth.txt` has from `btrfs filesystem df`.  Its
  features, node size and checksum type nothing recorded: they are "not checked", and that open
  point stays "guess".
- **What btrfs leaves unpacked by itself** is proven for each file (`repack.py`).  Which files
  btrfs packs goes by the kernel that writes them.  So once both records of the restored disk
  are made, and it is still in the same machine, `stick.sh` has the image write each file that
  was compressed on the source and isn't now once more: with plain writes, onto a new btrfs on
  a blank disk of its own, made and mounted as the restored one was.  The record has for each
  path the SHA-256 of what was read back from there, and whether btrfs packed it.
  - `judge.py` takes a path only by its own line, with the SHA-256 of the restored file, that
    says it stayed unpacked.  Any other path that lost its compression is COMPARE, even a
    single one; btrfs's own mark (`FS_NOCOMP_FL`) still counts.  Size and kernel version excuse
    nothing.
  - The record counts only if it is of the same btrfs and the same kernel, by what others wrote
    down; if the scratch btrfs had the same options, node size, sector size, checksum and
    features; and if every file of up to the same size that did come back packed was packed
    there too.  Else a btrfs that packs nothing would excuse all.  A file with a compression
    property or flag of its own is never excused by it.
  - **The restore must have used the source's compression**, or the record doesn't count: with a
    weaker one the same files stay unpacked on the scratch btrfs too.  `restore/mounted` (findmnt,
    before the files are unpacked) is held against what `mount` said in Mondo's log of the same
    places: `compress`, `compress-force`, `nodatacow`, `nodatasum` and `max_inline`.  Another
    value is COMPARE, also if no file lost its compression; what the log doesn't say is "not
    checked", and then the record doesn't count.
  - The scratch btrfs gets the restored one's features by `mkfs.btrfs -O`, each named, as
    `bko-holt` does.  Not compared, since they have no say in what gets packed: the flags that
    come from use (`DEFAULT_SUBVOL`, `COMPRESS_LZO`, `COMPRESS_ZSTD`), the options that each
    mount has for itself (`noatime`, `nodev` and the like), and how the list of free space is
    kept (`space_cache`).  Tried with 13 kinds of btrfs in the image and in the test rescuer
    (`kinds/` of the records below): each gave a proof that `judge.py` can take.
  - The restored disk is never written to for this: it is set read-only and mounted so, and its
    counters of writes and discards must be the same afterwards, or there is no proof and the
    run is HARNESS.  Tried in the test rescuer (`guards/` of the records below): a `dd` to that
    disk, a scratch disk that isn't blank or is the restored one, and a restored system mounted
    writable are each refused.
  - `cell.sh` makes no such proof: a cell whose restore runs on a kernel like that is COMPARE.
- **The mounts** of the restored system must have the options that Mondo's log has, all of them
  and no other, as the layout took them from there.  The dump can't show that: `judge.py` lets
  its options be fewer.  Until 2026-12-27 `stick-judge.py` didn't look at them, and a btrfs
  without `compress=zstd` would have passed.  Where the log has no options for a mount, they are
  "not checked".  The log's and the restored system's were the same in the four restores in the
  image that are kept whole.
- `stick-judge-test.py DIR` plants faults in the records of the restore of a btrfs below: 108
  tests, none wrong (2026-12-27).  Among them: a path without proof, a proof with another
  checksum, one that says that it packed, one made with other settings, and a restore with
  another compression whose proof was made in the same way; each is COMPARE.  Others plant what
  a sound restore can have, such as a default subvolume or `noatime` on `/home`, and stay a PASS.

#### lzop and btrfs in the image

2026-12-27, on `cinqcent`, with `IMAGE_ONLY=1` and the private test image of febc2ba57.  Records:
`/home/m/mondostuff/stick3-20261227`, and of the first tries `stick2-20261227`.  **Both pass**, `lzop`
twice and `btrfs` three times.  One fault of the product was found on the way, and is open.

**`lzop`: pass**, with a backup of `debian12`.

- **The backup**: `PACK="-L -3 -s 4480m" cell.sh debian12 backup`: 99 sets, all `.lzo`, two big
  files, one ISO of 1.63 GB (`iso/`).  `debian12` is the smallest guest that fits: both its ext4,
  `/boot` and `/`, have 4096-byte blocks by the dump.
- **The image's own `lzop` unpacked it**: `/usr/bin/lzop` 1.04, whose SHA-256 (e9c46175...) is that
  of the file in the image's list of files.  Nothing was handed in, bko-mondo has no unpacker for
  lzop of its own, and the watcher saw that very program run during `room` and `unpack`.
- **The restored system** started from its own disk alone, systemd `running`, no unit failed.  The
  image, the backup and the bystander have the same SHA-256 as before.
- **Every difference has a cause that is known from afio cells** ("Stage 2: what came out"):
  the fractions of a second, times of access, names that Mondo can't back up, what it leaves
  out, the device nodes, hard links between sets, holes, one lost inode flag (`+i`), what the
  source wrote meanwhile, and what the boot stage writes.  The comparison has no COMPARE, and nothing "not checked".

**The first try with `lzop` stopped at `mount`, and that fault is open.**  Its source was
`debian13-old` (66 sets, `bko-mondo check --layout` read them all).

- **The fault isn't `lzop`'s.**  `/boot` of that source is an ext4 of 1000 MiB with 1024-byte blocks,
  without `orphan_file`.  The layout guesses that it has it (`ext_features`).  The image's mke2fs
  1.47.4 then makes an orphan file of 1000 blocks, and the image's kernel 7.3 refuses to mount
  that: "orphan file too big: 1024000".  Tried without a backup, in the image: refused with 600
  and 1000 MiB; mounted with 512 MiB, with 4096-byte blocks, and without the feature.  In the
  test rescuer (mke2fs 1.47.2, kernel 6.12) the file has a quarter of the size, and all of these
  are mounted: so no cell met it.  An ordinary restore by `bko-holt load` of a machine with such
  a file system, 1024-byte blocks, over 512 MiB and with `orphan_file`, should fail the same way
  in this image (not tried).  Not mended: it is the product's, and the user's decision.
- **The kept `report.txt` doesn't say so**: as the reason it has the end of `bko-holt`'s hint about
  reporting a bug, and nothing of the orphan file.  `causes/orphan-image.txt` and
  `restore/dmesg` have it.  Since then `stick.sh` and `cell.sh` give the error itself, and the
  report has the kernel's words when it refuses a file system.

**`btrfs`: pass.**  Not checked, since nothing recorded it on the source: the features, node size and
checksum type of its btrfs.

- **The backup** is the one of `debian13-sv` by Mondo 3.3 ("The restore of the backup by 3.3", below).
  The restored system started from its own disk alone, systemd `running`.  The image, the backup
  and the bystander are unchanged.
- **As in the test rescuer**: `@rootfs` and `@home` are as they were.  `@old` and `@byhand` aren't
  in the backup, though Mondo's log lists them; the snapshot, `.snapshots` and `srv/nested` are
  directories; the default subvolume is the top level.  The four `btrfs.compression` came back.
- **4,956 of 38,242 files that btrfs had compressed aren't now.**  In the test rescuer they were
  4,850, each with btrfs's own mark that it was tried and got no smaller.  In the image none has
  it, and the first try was COMPARE for that alone.
- **The cause is the kernel, not the restore**, and that is now proven for each file by the rule
  above.  Written anew on the image's kernel 7.3, with `compress=zstd:1` as in the restore, all
  4,956 stayed unpacked, and all 15,649 others of up to 2,028 bytes got packed.  All three
  restores had the same record, file by file; the third (`again/`) had its scratch btrfs made
  with the features of the restored one, and its compression held against the source's.  It took
  7 seconds, and the restored disk's counters didn't move.  An earlier test by hand had the same
  outcome, and on 6.12 the same files as in its cell (`causes/packed.txt` of `stick2-20261227`).

### The backup recipe

What the trials needed (seen, `/home/m/mondostuff/trial-*`):

- Mondo and Mindi built on the guest with `CFLAGS="-O2 -g -fcommon -std=gnu99"`;
- `mr-parted2fdisk` replaced by plain `fdisk`;
- a wrapper for `cp --parents`, one for `star -xattr` (star 1.6 wants
  `-xattr-linux`), and on Rocky `cat` for `buffer`;
- `EXTRA_SPACE=1600000` in `mindi.conf`, a static busybox, and links for
  `genisoimage` and `wodim`;
- files of syslinux, which Mindi won't go without (source, `mindi` 542 to
  577 and 3073; and seen in the logs): `isolinux.bin` and `ldlinux.c32` on every
  machine; on UEFI also `syslinux.efi`, `ldlinux.e64` and `libutil.c32`.  The
  Debian guest had them from the packages `isolinux`, `syslinux` and
  `syslinux-common`; where Rocky's and the UEFI ones came from isn't written
  down.  Mindi 3.0.2 uses GRUB for its own medium only on RHEL 6 and 7 and
  Debian 8.  It asks the program `pbdistrocheck` for that, which wasn't there
  in the trials;
- `mondoarchive -O -i -N -z -d DIR -s SIZE -S ... -T ... -E "/mnt/work" -K 5`,
  with the compressor of the cell.

Each cell has its own compressor and kind of set, so that every kind is there.  Those of
stage 3 (all with `-s 4480m`):

| Cell | Options | |
|---|---|---|
| `debian13` | `-Y -3` | afio, lzma: its first whole restore |
| `debian13-sv` | `-R` | star, bzip2 |
| `fedora44` | `-3` | afio, bzip2 |
| `fedora44-uefi` | `-0` | afio, not compressed |
| `zorin18` | `-L -3` | afio, lzop |
| `mint22` | `-G -3` | afio, gzip |

So one fixed set of all these files goes to every guest, with its checksums in
`recipe.sh`, and the recipe is the same everywhere.  For the "workaround: ESP"
systems a wrapper answers Mindi's `mount /boot/efi` by binding the ESP there,
because a new line in fstab would change a record.  Tried on `endeavouros-grub`: Mindi
finishes, and the mountlist still has the ESP at `/efi` alone.

- **fdisk** on the guest.  elementary OS has none, and then the backup can't be restored
  with its disk (mondo-layout.md, "A size of -1").

None of these changes what a record says, but for `mr-parted2fdisk`: the real
one can print another table.  One cell of stage 2 also runs the original and
keeps both texts.

### Older systems and Mondo 3.3

Nobody has a real backup of Debian 11, Rocky
Linux 9 or openSUSE Leap 15.6 here, nor one by Mondo 3.3.  `testvm/mondo/old.sh NAME PORT`
makes them, the whole system each, and holds what `bko-mondo unpack --target` writes
against the source.  There is no restored machine, so this proves the reading and nothing
of a layout.  The one by 3.3 was restored as a whole system besides: "The restore of the
backup by 3.3", below.

| NAME | From | Mondo | Options | |
|---|---|---|---|---|
| `debian11` | the maker's cloud image | 3.2.2 | | afio, bzip2 |
| `rocky9` | the same, the one with LVM | 3.2.2 | `-R -G -3` | star, gzip |
| `leap15.6` | the same | 3.2.2 | `-Y -3` | afio, lzma |
| `debian13-sv` | the disk that `cell.sh debian13-sv made` leaves | 3.3 | `-Y -3` | afio, xz |

- **The images** are in `testvm/mondo/clouds.tsv`, with the maker's checksum list.
  `cloud-fetch.sh NAME DIR` downloads one, from the hosts in the table only; its SHA-256
  then goes into the table, and `old.sh` takes no image without that.  The machine gets a
  key made for the run, and no password.  It is never published.
- **Debian 11's packages**: seen on 2026-12-27, security.debian.org still lists the security
  updates of bullseye, but seven of the files that the guest needs are gone there (404).
  Debian's archive has them, so `old.sh` takes these lists and files from there.  The rest of
  bullseye still comes from deb.debian.org, and from the archive once that has no lists either.
  Signatures are always checked.  The lists' date is not, for the lines of the archive alone.
  Tried with apt on another machine: all 111 files that the packages then asked for are there,
  and without Debian's key apt refuses the list.
- **What is compared**: `unpacked.py`, by the reasons of `judge.py`, but none that has to do
  with a layout or with bko-holt's boot stage.  A subvolume that no mount of the source's
  fstab shows is in neither tree: `comparison.txt` has a line `known gap` for each, with the
  number of its files, and says whether the log on the medium lists it.  The result says
  how many there are: with `debian13-sv` two are right, `@old` and `@byhand`.
- **btrfs's own property** `btrfs.compression` can't be set on the ext4 that `old.sh` unpacks
  onto.  With `debian13-sv` `unpack` says so of 4 paths, and they come back without it.  That is
  the test's doing.  `unpacked.py` takes it as a reason only for a path that was on a btrfs,
  had the property, lost nothing else, and is on no btrfs now, by `fsmeta.py`'s word for each
  file.  `unpack`'s own report must also say of that same path that the property is not
  supported.  A property that is lost without a word stays `COMPARE`, and `unpacked-test.py`
  takes such lines out of the report to try it.  The run of 2026-12-27 is from before that
  rule: its report says `COMPARE`, and judged again it is `READ`.
- **`rocky9`, the first run** (2026-12-27): every regular file that the system hadn't written
  to since came back with the source's contents.  What else differed, and why:
  - a socket, which star doesn't store; and room that journald had set aside, which star saves
    as a hole (mondo-unpack.md, "star sets" and "Holes").  `judge.py` reads star's own word
    in the log.  Of the hole it reads the map and the data in the set: the length, the bytes
    of holes and the SHA-256 of the file that they make must be those of the restored one;
  - the ESP a second time, at `/efi` (mondo-unpack.md, "The ESP twice").  `unpacked.py` allows
    it only if the log has both mounts, and if each file is as at `/boot/efi`;
  - the stand-ins of the maker's image in `/dev` (mondo-unpack.md, "Two more systems");
  - the modes on the FAT at `/boot/efi`: the test's own fault.  `rescuer.sh` mounted it without
    the `umask=0077` of the source's fstab, so the record had 0755 where Mondo saw 0700.  It
    goes by fstab now; the records of that run still have it.

  **A source's record made before that change (cbe8eafaa, 2026-12-27) can't be used again**
  if the machine's fstab gives its FAT a `umask`, `fmask`, `dmask`, `uid` or `gid`.  The
  restored disk is always recorded anew, so its FAT would have 0700 where the old record has
  0755, and each path there would be a false `COMPARE`.  `cell.sh GUEST restore` keeps the old
  `src-meta.json.gz`, and `stick.sh --src` takes the one it is given.  Make the record of the
  source again first, with today's `rescuer.sh`, or the whole backup if its disk is gone.
  Known to be such: `debian13-4kn`, `elementary8` and `kali` of stage 2, and `fedora44-uefi`
  of stage 3.  Two old records, one of each side, still fit each other.

  Two lines of that run's own report stay `COMPARE`: it is from before `bko-mondo` was mended
  (2026-12-27), and calls the socket "gone or unreadable".  `unpacked-test.py DIR` plants
  faults in the records of that run, of `leap15.6`, and of `debian13-sv` by 3.3.  With the plants for all this
  `judge-test.py` has 382 tests on stage 2 (SUB is `judged-a7a36efe`: the cells themselves
  have older reports) and 81 on stage 3 (`judged-final`), none wrong.
- **`leap15.6`, the first run** (2026-12-27): every difference has its reason.  New is
  libblkid's cache in `/dev`; the stand-ins of the maker's image are there too, as on `rocky9`
  (mondo-unpack.md, "Two more systems").  `unpacked.py sets` asks for the set with the cache and
  with `blkid.conf`, since `compare` reads both files in it.
- **A layout** that is refused, with a code and status 3, is no failure.  With any other
  end but 0 and 4, `layout-result` and the result say `FAILED`.
- **A backup that never ends**: Mondo asks some questions without end, and its log fills the
  RAM disk.  Above `ROOM` the run stops it; `log/tails` has the ends of its logs.
- **Mondo 3.3** is the development snapshot of 2026-03-07.  As it is, it makes no backup on
  any machine: `src33.sh` says what is changed for that, in five places, and `recipe.sh`
  works around two more faults (`MONDO=3.3`).  None changes a record.  Tried on 2026-12-27
  with a small backup (`-I`) on an ARM machine, in namespaces of its own and with stand-ins
  for disks, mounts and btrfs: Mondo finished, and `bko-mondo check` found no damage.
  That backup had few sets.  The first whole system, `debian13-sv` with 117 sets, had all of
  them saved, and then Mondo waited without end: the counters that its threads share lie
  among the bits that say which set is ready, and set 32 changes the count of threads that
  run.  That is the fifth change.  Tried the same day, on an ARM machine, with a stand-in for
  Mindi and sets of 1 MiB instead of 16, so that little data makes many: without the change,
  31 sets finished and 46 never did; with it, 101 sets (a BIOS machine) and 201 (UEFI)
  finished, with big files, the ISO and the clean-up.  The same day the whole `debian13-sv` was
  backed up with it on the farm: 117 sets, one ISO of 1.7 GB, in 11 minutes.

#### The restore of the backup by 3.3

2026-12-27, on `czerny`: **pass**, in the first try.  That backup of `debian13-sv` was restored
onto a blank disk by the steps that the page prints.  The system started from that disk alone,
systemd `running`, and the judge is the one of every other cell.  No rule was added to it for
this.  `bko-mondo` and `bko-holt` are those of c930b72aa.

- **How**: `cell.sh debian13-sv kept OLD MADE`.  OLD is what `old.sh` left, with the ISO file
  (its `ISO=N`); MADE is what `cell.sh debian13-sv made` left of the source.  The cell puts
  the ISO file on a disk, takes the records of the source from OLD, and goes on as `restore`
  does.  How the backup was made it reads in Mondo's log: `-3 -Y -s 4480m`.
- **What is weaker than in another cell**: `old.sh` doesn't write down the state of the running
  source (units, mounts, swap, changed packages).  So the restored system is held against the
  state of MADE: the same disk, two and a half hours earlier, before Mondo and its packages were
  on it.  `cell.sh` checks that both have the same file systems on the same partitions.  The
  dump and the files are those of the source at the backup.  The source's disk is gone.
- **Lost, as the page says** (`btrfs_lost`, `btrfs_default`): `@old` and `@byhand` aren't in the
  backup, one file with two names in each.  The log of 3.3 lists both, but Mondo saves what it
  finds in the directories, and nothing had mounted these two.  (In stage 3 `@byhand` was mounted
  by hand, and came back.)  The snapshot, `.snapshots` and `srv/nested` come back as directories
  with their files.  The default subvolume is the top level now, and was `@rootfs`.  `judge.py`
  says of a lost subvolume that Mondo's log lists it, if it does; that excuses nothing.
- **`btrfs.compression` came back** on all 4 paths, with the source's value: `srv/packed`,
  `srv/packed/fewer`, and in the snapshot `srv/packed` and `srv/packed/numbers`.  Both files are
  packed again.  `unpack` had nothing to say of it.
- **The features of `/boot`'s ext4** were guessed right, `metadata_csum_seed` too.  In the cells
  by 3.2.2 that one is off: it needs GRUB 2.12, and 3.2.2's `bootloader.ver` is empty (seen, in
  `debian13-sv`'s of 2026-12-27).  3.3's says `grub-install (GRUB) 2.12-9+deb13u4`.
- **Packed by btrfs**: 33,392 of 38,242 files again.  The other 4,850 btrfs tried after the
  restore, and they got no smaller; 3 are packed that weren't.
- **Else** it differs in what "Stage 2: what came out" names for afio, such as the fractions of
  a second.  The restored system uses 1.65 GB.
- **What it doesn't prove**: 3.3 with another system, with UEFI, with star or another packer,
  or without the repair of its counters, without which it makes no backup of this size.  It is
  one restore, and no row of `matrix.tsv` goes by it.

What 3.3's media have that 3.2.2's haven't (source, `mindi` 1473 to 1530 and 2417 to 2455;
all but `mbr.bin` seen in that small backup, and the first two in the one of `debian13-sv`).
bko-mondo reads none of it today:

- the log on the medium has the whole of `btrfs subvolume list -a /`, below "btrfs
  subvolumes layout is:": every subvolume with its number and its parent, those too that
  nothing mounts.  With 3.2.2 such a one is lost without a word of it in the records;
- `tmp/create-btrfs-subvol`, `tmp/mount-btrfs-subvol` and `tmp/umount-btrfs-subvol` in
  `all.tar.gz`: scripts.  They are right only where a single subvolume lies directly in
  the top of the btrfs, as openSUSE's `@`; with Debian's `@rootfs` and `@home` the names
  run into one another.  The list in the log is the better source;
- both only if fstab has `subvol=` as the *first* option.  `old.sh` puts it there;
- `tmp/mbr.bin` and `tmp/gptmbr.bin`, syslinux's, if the machine has them: nothing of the
  machine's own.

Other differences: `-Y` makes `.xz`, not lzma, though the record is still `use-lzma`; with
`-z` there is no list of ACLs, for the program is looked up by a wrong name, but the lists
of attributes have the ACLs in them; `mountlist.txt` has one line for a btrfs that fstab
mounts several times, where 3.2.2 has several that run on; and `bootloader.ver` has GRUB's
version.  bko-mondo read all of these in the backup of `debian13-sv`.

### Judging a guess

The comparison is one program for all tiers.  It walks the layout and the
truth and puts every value in one class:

| Class | When | Counts as |
|---|---|---|
| same | equal, and no open point names it | right |
| guessed right | equal, and an open point names its path | right; counted |
| guessed wrong | different, an open point names **this very path**, and the page shows the value that was used | allowed; counted, and looked at |
| known gap | different, and on the list of values nobody could notice | allowed; the list has a reason for each |
| **silent** | different, and none of these | **a fault, always** |

Where values can't be compared as text, meaning is compared: subvolumes as a
set of path and mount point, LVM sizes within one extent, file system
features by whether the source's kernel and GRUB can read them.  Partition
starts and sizes are compared exactly.

**Counting guesses.**  Out of it comes a table for each guess: how often right,
how often wrong, on which systems.

- What came from a template (tier 1's `mke2fs.conf`, for one) isn't counted.  So
  the rates for ext and XFS features come from tier 2 and 3 only.
- A guest counts for a file system only if its own installer or its own tools
  made it (column `mkfs` of the matrix).  `mx25`, `mint22`, `zorin18`, `neon24`, `elementary8`,
  `elementary8-luks` and `pop24` had theirs made by the build host's `mkfs`
  (seen, `testvm/make-from-live.sh`).  In all of these but `mx25`, which are
  based on Ubuntu 24.04, the ext4 has two features (`metadata_csum_seed`,
  `orphan_file`) that the `ubuntu24` guests, with the same e2fsprogs, don't have
  (seen).  So the guess will probably be wrong there, in a way no real user
  meets.
- A guess that is wrong on more than one system in five is looked at by hand:
  either it gets better, or it becomes a question.
- "If wrong" on the page must describe what the wrong ones really did.  The
  sources made to defeat a guess are there to show that.

**The first table**, from tier 1 and the five real backups that are made, is
`mondo/tests/model/guesses.tsv`, written and checked like `results.tsv`.  In short, on
the 13 machines; a machine counts once for each guess, as wrong if one of its values
was:

| Guess | Log | Right | Wrong | Wrong on |
|---|---|---|---|---|
| `ext_features`: features, block and inode size (the real ones only) | with, without | 2 | 0 | |
| `xfs_features` (the same) | with, without | 1 | 0 | |
| `efi_entry`: the loader's path and the entry's name | with, without | 4 | 0 | |
| `starts`: where the partitions begin | without | 13 | 0 | |
| `table`: MBR or GPT | without | 13 | 0 | |
| `types`: the partitions' types | without | 12 | 1 | `rocky10-lvm`: `/boot` has the type XBOOTLDR; GRUB doesn't look at it |
| `sector_size` | without | 12 | 1 | `debian13-4kn`, whose sectors have 4096 bytes |
| `bootable`, `bios_boot` | without | 6, 1 | 0 | |
| `running_kernel` | without | 13 | 0 | |
| `ext_inodes` | without | 5 | 0 | |
| `fat_bits` | without | 3 | 0 | |
| `lvm_unchecked`: the group's volumes | without | 2 | 0 | |
| `lvm_unchecked`: the name of the host that made it | without | 0 | 1 | `rocky10-lvm`: its installer's, `localhost.localdomain`.  LVM only shows it |
| `disk_size` | without | 4 | 9 | always as small as can be, on purpose: `load` takes a larger disk |
| `disk_id`: the GUID of the table | without | 0 | 7 | always a new one, and it says so |

Not counted: `ext_features` and `xfs_features` of modelled records, and what the
build host's `mkfs` made.  The name of the firmware's entry proves something on the
real `ubuntu24-uefi` alone: in a modelled `BOOTX64.CSV` it is the dump's own.  The three
that are wrong more than one time in five are looked at: `disk_size` and `disk_id` are
so by design, and the third does nothing.  A wrong `sector_size`
stops at `load`, which refuses a disk with other sectors.

The cells of stage 2 are in `guesses.tsv` too.  New there, on real machines:

| Guess | Wrong on | What it was, and what it did |
|---|---|---|
| `running_kernel`, without the log | `kali-old-kernel` | an older kernel than the newest was running.  The page names it as one that may have been it |
| `ext_features`: features | `debian13-old`, `devuan6`, `kali` with either kernel, `ubuntu26-uefi` | `orphan_file` that it hadn't, or no `metadata_csum_seed` that it had: mondo-layout.md, "Not decided: what else tells the features".  All of them started |
| the same: block size | none | `/boot` of `debian13-old` had 1024 and not 4096: by `df`, so it isn't a guess any more.  `free_blocks`, `reserved_blocks` and the size of the groups went by the wrong one, in silence |

Those of stage 3, on the four real btrfs machines (`debian13`, `debian13-sv`, `fedora44`,
`fedora44-uefi`):

| Guess | Log | Right | Wrong | Wrong on |
|---|---|---|---|---|
| `btrfs_features`: features, sizes, checksum | with, without | 3 | 0 | not counted on `debian13-sv`, whose btrfs `made.sh` made |
| the same: profiles | with, without | 4 | 0 | |
| `btrfs_default` | with, without | 3 | 1 | `debian13-sv`: its default one is `@rootfs`, set there to defeat the guess.  fstab and the command line name `@rootfs`, so it starts all the same |
| `btrfs_devices` | without | 4 | 0 | |
| `f2fs_features`, `nilfs2_features` | with, without | | | not counted: the build host's `mkfs` made both.  They are the same as on the source |

**What follows from a guessed block size** counts as wrong in the same way as the block
size, and not as silent: the numbers of blocks, if they come to the same number of bytes,
and what only mke2fs makes (the groups, the first block, the room to grow).  But only
if the page says so at that guess, which the test asks (`Blocks` in `judge.rs`).  With
the right block size mke2fs's own number of blocks in a group is ordinary: eight for each
byte of a block.

**Known gaps** are in `judge.rs`, each with a reason, and one that no machine needs
fails the tests: `GAPS` (7 kinds of value that nobody could notice, that `load`
works out itself, or that older dumps don't have), `NEVER` (what no backup has, so that it is
always null or not there) and
`NOTED` (labels, and names of partitions, that only a note tells of).  What an open
point is about isn't a gap where the layout lacks a whole volume or segment, and a
loader's size and the disk's boot program are never one.

**What newer dumps say.**  Since 2026-12-19 a dump has `boot.package_db`.  A layout has it too,
by the names in the backup, and it must be the dump's; only a dump without the key is a gap.
Since 2026-12-24 a dump says with `storage.covered_by_recorded` that it looked for file systems
that another mount hid.  Mondo's records can't tell that, so no layout may have the key: it is
in `NEVER`, and `load` goes by the order of the mounts, as with an older dump.  A `covered_by`
that a dump has at a mount still counts as a difference without a word.
Since 2026-12-26 a dump also says how much a btrfs held, each of its subvolumes, and the
datasets of a ZFS pool: `load` checks by that whether the files fit.  Mondo's records don't have
it, so with a layout `load` has nothing to check by, as with an older dump; bko-mondo makes its
own count (`may_not_fit`).  Only `/storage/btrfs/*/space` is in `NEVER`, since only that is
needed.  What a subvolume held is excused by the open point `btrfs_lost`, which is about all of
`subvolumes`, and no recorded machine with ZFS gets a layout.

The judge of a cell goes by the same.  If neither dump has `package_db`, that is a known gap,
but only for the value that the source's own files and its family give, as `boot.rs` works it
out: `dpkg` on MX Linux, though rpm's database is there too.  Null, another value, a list of
packages beside it, or a key that only the restored system's dump lacks is SILENT.
`rejudge.sh` judges a kept cell by the layout that is made today, and takes one as the same if
only `package_db`, `dpkg` or `rpm`, is new in it.  `load` reads that only with a list of
packages, which no layout has.  Any other difference makes it another layout: also null where a
key was missing, which `load` doesn't take for the same, one more null in a list, or 1 for true.

### The judge of a cell

`testvm/mondo/judge.py cell` reads what a cell left and gives each difference a class and
its reason.  It ends with 0, with 3 for SILENT, with 4 for COMPARE, or with 5 for HARNESS.

- **HARNESS, exit 5: the evidence itself is no good.**  A record is missing, cut short, or
  of another guest or another backup: `unpack`'s report without its end, a `check` that
  didn't read every set, a state of the system without its last section, a row of
  `judge_these` for another guest, a start of the backup that doesn't go with the dump.
  Such a cell proves nothing, whatever else it says.  It counts as failed, and is the
  test's to mend.
- **The restored machine is held against the accepted layout.**  Wherever that has a value,
  the restored machine must have the same one.
- **An open point excuses only a difference between the source and the layout**: a guess
  that was wrong.  It never excuses one between the layout and the restored machine.  There
  `load` didn't make what the page said, and that is SILENT, with an open point or without.
- **On the ESP the boot stage writes the loaders anew.**  Which files these are goes by what
  the source had there: `esp_stage` of `holttest1d/judge.py` says it.  Another date of one is
  named only if its bytes are the old ones, or those that `loader_holds` there expects,
  such as the shim of the restored system's own package.  Any other bytes count, and so does a
  loader that is missing, one that the source hadn't, and the date of another system's.  The
  `grub.cfg` beside them must have the old bytes, or the very ones that `grub-install` writes
  for the restored file system with `/boot`: its UUID, LVM's hint and the directory (`stub`).
  Of the kept cells only `elementary8` needs that: its installer's names the GRUB on the ESP.
  With LUKS or RAID below only the old bytes are right, as `grub-install` writes more then.
  Other bytes than the old ones, of a loader or of `grub.cfg`, are right only in the directory
  that the layout's own entry for the firmware names, and in `EFI/BOOT` if what was there was
  this system's.  A loader there was, if it had the bytes of this system's packages, or of a
  loader in that directory.  The `grub.cfg` there was, if it had the bytes of the one in that
  directory, and if each loader beside it was this system's and is now its packages'.  The
  loaders alone don't tell: Debian 13 and MX 25 have the same signed ones.
- **The judge has a test of its own**, `testvm/mondo/judge-test.py`.  It takes the kept
  records of real cells, first judges them as they are, and then plants one fault after the
  other in a copy: another block size, a partition too many, a lost link, half an initrd, a
  report that is cut, a record of another guest.  The judge must find each, in its class and
  for its own reason.  The records aren't in the repository.

**Of a btrfs** neither a dump nor `fsmeta.py` shows all: not the files of a subvolume that
nothing mounts, nor which files are compressed, nor what lies below a mount point.  So
`testvm/mondo/volumes.py` reads that from the source and from the restored disks, in the
rescue system, and `judge.py` compares it: the subvolumes with their paths, IDs, read-only
flags and snapshots, the default one, the files in all of them, the compressed files, and
what lies below each mount point, where a file goes that was unpacked before its file
system was mounted.  A lost subvolume is excused by `btrfs_lost` alone, and never one that a
record of Mondo's names; a lost default one by `btrfs_default` alone.  What it excuses with a
reason of ours is by two sections: mondo-layout.md, "btrfs" (the top directory's time), and
mondo-unpack.md, "Two more systems" (the time of a place where something was mounted by
hand).  `judge-test.py` has 347 tests on the cells of stage 2 with that, and 81 on those of
stage 3, none wrong (2026-12-27): records of stage 2 that are made into a btrfs, on both
sides, since no kept cell of that stage has one.

It has to be given the newest judgement of the cells, by its name:

    judge-test.py /home/m/mondostuff/stage2 judged-a7a36efe
    judge-test.py /home/m/mondostuff/stage3 judged-final

Without the name it takes the layouts of the day of the restore.  Those of stage 2 are of an
older bko-mondo, and then `devuan6`, `elementary8` and `kali` are wrong as they were kept (seen):
two layouts don't say yet that `/media` is left out, and for the third bko-mondo's tests had no
reason yet for the name of an LVM device.

**A class for what the source changed meanwhile: "as Mondo read it".**  The source runs
while it is backed up, and its record is made after that.  So a file can have another mode,
owner or ACL in that record than Mondo saw, though the restore is right.  It counts as named,
and as no fault, only if both of this is so:

1. the file was changed on the source after the backup began, by its `ctime`;
2. the backup's own records of the file, its header in the set and Mondo's ACL list, both
   have exactly the value that was restored.  For an ACL they are Mondo's two lists.

The `ctime` alone is no reason: a restore that got a mode wrong would hide behind it.
Seen on `ubuntu26-uefi`: `/etc/fwupd/fwupd.conf` has mode 0640 in the source's record and
0644 after the restore.  Mondo's list for its set has 0644 too: fwupd set the other one
while the backup ran.

The SELinux label of a mount point itself is judged the same way, without the `ctime`: the
backup has the label of what was mounted there (mondo-unpack.md, "Mount points").  It counts
as named where Mondo's list has exactly the label that was restored, or none for a directory
that the backup left out and that came back without one.  What is below it isn't excused.

### Never silent

**Whatever is removed from a backup or damaged in it, the result is a
refusal, the same layout, or an open point that names each value that
changed.**

Before stage 0 `mondo/src/layout/whole.rs` tested a weaker rule (seen):

- it passed as soon as *any* open point or note differed, also one about
  something else;
- it damaged files and emptied them, but never took one away;
- it damaged one thing at a time;
- it had a list, `ONE_SOURCE`, of 17 kinds of values that could change unseen,
  `/storage/fstab/` as a whole among them.

`mondo/src/layout/silent.rs` tests the rule as it stands:

1. For each changed value **both** must hold: an open point names its path or
   one above it, and that open point's text isn't in the undamaged run and has
   the new value in it.  Without the second, `ext_features`, which is there for
   every ext4 backup and names three paths, would excuse all damage to
   `mke2fs.conf`.  A value that is gone, null, true or false needs no words of
   its own.  Nor does what goes by a block size that is a guess now, by the same rule
   as in `judge.rs` ("Judging a guess").  A volume counts by its group and name, a PV by its device, as the
   pages have them.  And the text of a guess must have its values even where they
   are the right ones, as the starts are on all these machines; else a text that
   says nothing would pass here and fail a user.  Of a volume group, a volume or
   an entry of the firmware's it needs only what the rest follows from: `BELOW`
   in the test says which.  `fstab_differs` shows only the lines that differ.
2. Each source is taken away, then each pair of sources, and each is made
   unreadable: every record, every section of the log, every file, and every
   directory `layout` counts files below.  The list of them is made from what
   `gather` returns: a new field of `Backup`, `Log` or `Names` doesn't compile
   before the test has a place for it, and each name in `names::SMALL` is tried
   as unreadable also where the machine hadn't got the file.  What can't be read
   must be named by its own name, in a text that isn't in the undamaged run, even
   if no value changed.  In the pairs, files that
   `layout` only counts go by their directory, not one by one.  Damage is one at
   a time: two damaged sources at once, or one damaged and one missing, aren't
   tried.
   A refusal passes only for one of seven reasons (`REASONS` in the test), or as
   a `reference` that says that the list of mounts is missing, where it is, or as
   `needs_log` for logical partitions, where the log's list of tables is gone; and
   where one source can't be read, the refusal names it.  A plain machine that
   is called encrypted for want of a file fails the test.
3. An open point that has **no path** (`not_understood`, `encrypted_home`,
   `system_unproven`, `no_labels`, `not_mounted`) excuses no change.  One of the
   undamaged run must still be there, whatever is damaged.  So must one with
   paths, as long as a value it was about is as before.  `disk_left_out` has the
   paths of the fstab lines that are null because of it.
   What is gone and no value of a layout shows is told by words alone: `UNSEEN` in the test has
   the code and the words, and a run without them fails if the undamaged one has them.  Its
   one entry is what lay in a btrfs's top level beside the subvolumes (`btrfs_lost`).
4. The undamaged layouts are held against the machines as bko-holt dumped them,
   with the ids from `truth.txt`: mondo-layout.md, "Tests".  What a dump has and
   a layout never has is listed, with the reason (`NEVER`), and what `load` makes
   in the usual way then, with the usual value (`ORDINARY`: 25 for XFS's
   `imax_pct`, no attributes of a GPT partition).  A guest with another value
   fails until the page or the list says something about it.
5. An undamaged backup has exactly the open points listed for it.  One more is a
   failure too, or the warnings stop being read.
6. All of it on the three first fixtures and on fifteen machines made from them, three with
   btrfs, one of these beside a partition that could be its second half, one with an encrypted stick, one that was backed up only in part and one from a
   list of files, and on two without os-release, with the user's answer.  One pair and one
   damage in eleven in the normal test, all with `--ignored`. "All" is every source and
   pair, and of each file every line, but no more than 150 places to cut it and 250 bits to
   flip.  Since stage 1 the modelled machines that `layout` takes join in ("Tier 1"), 13 and
   since stage 3 18, and the real backups that it takes, 21 now: three of stage 1, twelve of
   stage 2 and six of stage 3: each source of them alone in the normal test, all the rest
   with `--ignored`.
7. Twenty machines that must be refused.  Five are the real backups of stage 1
   with LUKS, md, a thin pool or a system that isn't taken.  (Three with btrfs and F2FS are
   taken since stage 3.)  Fifteen are
   made: LUKS below LVM (four ways of naming
   it), below `/`, `/boot`, `/home/ann`, swap and a data disk that fstab has by its
   UUID with `nofail`, and open but unused; `/` on
   md, a btrfs of two disks and ZFS, and a data pool.  Each source of them is taken away, and
   each pair.  Whatever is missing, the result is a refusal, or the page has the
   word: encrypted, RAID, btrfs, ZFS, thin, or that it isn't sure which system
   this is.  At first 7 of the 60,064 runs gave a
   plain layout without a word.  One of 23 pairs in the normal test.  Once, by
   hand, one in three of all sets of **three** missing sources too: about 150,000
   runs, none silent.

The full test had 183,365 runs at the end of stage 0, none silent, and with the 13
modelled machines 295,866.  With the real backups of stage 1 it is 385,499 runs, in
478 s (2026-12-23).  The first time one of them was silent: on Ubuntu 26.04 with both
`/usr/bin/dracut` and dpkg's list of dracut gone (the table below).  Since that was
mended, none.  With what stage 2 added it is 421,736 runs, in 527 s, none silent.
With the first two whole backups of stage 2 it is 447,019, in 615 s.  One of them was
silent the first time: a digit of `pe_start` in LVM's file, which on `elementary8` has
room behind its last extent.  At first that went on the list below, and since 2026-12-24
any number but LVM's usual one has an open point (`lvm_start`).  With all six, one was
silent the first time too: a flipped bit in the name of the kernel that ran, so that it was
none (the table below).

250 bits of a file are few for a log of 20 KB.  So once, by hand, with up to 8000 flips for
each file (979,799 runs, 2026-12-24; damage alone, on the machines that are taken).  That
found what the fewer had always missed: a type of an MBR partition, the device of a mount,
three numbers of LVM's, the language of GRUB's menu and a swap on a disk that isn't made
(the table below).  All are told of now, refused, or on the list.  And the test flips each
bit of each digit where the layout goes by numbers: in the log's lines that begin with a
device (`mount`, `df`, `df -i`, fdisk, `/proc/swaps`), and in the group's own numbers in
LVM's file.  That made 518,359 runs, in 744 s, none silent; and by
hand, with up to 8000 flips, 1,014,824 runs of damage alone, none silent either.  With the
two backups of less than a whole system it is 557,686 runs.  One was silent the first time:
the log of a backup with `-J`, cut off in its second line (the table below).  Since that was
mended, none, in about 15 minutes; nor in 203,532 runs with up to 8000 flips and 6000 cuts, on
those two and on `deb`, `ubuefi` and `rlvm`.

With the fixtures of all eleven cells it is 621,091 runs (2026-12-24).  One was silent the
first time: the os-release of `mint22-ext4`, cut off right behind `VERSION_CODENAME=`.  A line
that is there and says nothing passed for one that says something, and the layout had no
codename without a word.  On Kali an empty `VERSION_ID=` did the same.  Both are told of now
(`not_known`), and a test empties each line of os-release on every real machine that is
taken.  Since that was mended, none, in 891 s.

With stage 3 it is 769,324 runs, in 165 s with a release build, none silent (2026-12-24).
The first time 53 were, all on machines with btrfs, by three faults (the last rows of the
table below).  250 flips hit few of the bits that name a subvolume, so the test flips each
of them too, in the log and in fstab, on two real machines.  A review found what no run could
show: a second device whose partition has another type, and files in the top level beside the
subvolumes.  Since then a machine has the first, with each bit of that disk's lines flipped,
and `UNSEEN` the second.  Three more faults came up by that, all told of now: without the log
nothing was said of the top level where fstab names no subvolume; a partition that a damaged
type made an extended one; and a disk that fdisk's damaged list hadn't got any more, though
`/proc/partitions` has.  With them it is 779,520 runs, none silent; again so on 2026-12-25,
after the second review.

With the records of the six restored backups of stage 3 for those of `/etc` alone it is 782,392
runs, in 173 s (2026-12-25).  One was silent the first time: a bit in the type of the mount by
hand on `debian13-sv`, whose log is longer now, so that another of its bits was flipped.
`btrfs` became `ctrfs`, and `mounts` in the layout has that word.  The page did tell of the
mount: `not_mounted` was there with its place, since such a mount is none of the btrfs's.  The
test didn't know that this point tells of it, so what was mended is the test's list, and
another test flips each bit of that word.  Since then none is silent.

Two machines have something on top of a file system that fstab has, a disk on `/boot` and a
tmpfs above the ESP (2026-12-25).  That is told of as long as the log has one of the two lists
that show it, with each bit of its line flipped in the one or the other.  With neither it is
`not_mounted` too: whether something was mounted isn't known.  The lists below didn't change.

**The lists.**  Both say why, by source and kind of value, and an entry that no
run of the full test needs is a failure.  A note is enough for one kind: a
`RESUME=` that names no swap of the layout (`not_found`); at worst the first
start waits half a minute.  In two cases an open point with another path tells of it:
`shimx64.efi` that is gone (`efi_shim`, or `efi_fallback` if GRUB is gone too) and
`grubx64.efi` where there is no shim (`efi_fallback`).  Since stage 3 there are four more
for btrfs: a subvolume that was mounted by hand, whose one record, the log, is damaged or
gone (`btrfs_lost` lists the subvolumes that are made, or `mount_empty` says that it stays
empty); a place that a damaged fstab hasn't got any more, or has under another name
(`fstab_differs`); one that the log and fstab have differently (`subvolume_differs`); and a
mount by hand whose type is damaged in the log, so that it is none of the btrfs's any more
(`not_mounted` names its place, 2026-12-25).
Nothing at all is said in 42 cases:

| What was done | Value | Why nobody can notice, or needs to |
|---|---|---|
| `conf.d/resume` is missing | `resume` | many systems have no such file, and the restored one hasn't either |
| `mmx64.efi`, `fbx64.efi`, `BOOTX64.EFI` or `BOOTX64.CSV` on the ESP is missing | its line in `esps[].contents`, and that another is its copy | the backup's own list of names is the only one; what isn't in it doesn't come back, and the entry that is made starts without it.  Of any other file there it is told: `efi_shim`, `efi_grub`, `efi_fallback` |
| a file of GRUB's below `EFI/ubuntu/grub` is missing | the same | only elementary OS has all of GRUB on the ESP, in that directory; `load` installs it again, in `/boot/grub` (docs/design/elementary.md) |
| a file of `/etc/default/grub.d` is missing | `GRUB_DISTRIBUTOR` | as with `conf.d/resume` |
| `shim.efi` on the ESP, Red Hat's second name for `shimx64.efi`, is missing (`fedora44-uefi`) | the same | the entry starts `shimx64.efi` |
| one of three copies on the ESP can't be read | `same_as` | it names the third one |
| `grubenv` is damaged or missing, on btrfs | whether GRUB keeps variables in the btrfs itself | the restored system has the file as it is, and GRUB goes by that |
| the log altered, a swap in memory (`zram`) | that swap | the system makes it itself when it starts |
| `/etc/lvm/backup` is missing or can't be read | the device hint | LVM doesn't go by it, and on a disk that was made on another machine it is the name it had there |
| `/etc/default/grub` damaged, so that the line is gone | `GRUB_ENABLE_CRYPTODISK` | many systems have no such line, the restored file has none either, and `load` asks for it only about an encrypted disk, which no layout has: other sources say that there was none |
| `/etc/hostname`, `/etc/default/grub`, `grub.cfg`, os-release altered | the name, `GRUB_DISTRIBUTOR`, the menu's language, `version_codename`, `version_id` after the dot | the restored file says the same |
| the log altered | the GPT disk GUID, the options of a mount, the free and reserved blocks of an ext file system | only the log has them.  `df`'s three numbers and `Use%` must still agree, to the percent, and what is kept for root can be a tenth of the file system at most |
| the log altered | a mount at a place that isn't in fstab, with no files below it | `load` mounts by fstab, and nothing is written there; with files `not_mounted` says so |
| the mountlist altered | the UUID of a file system on a volume that fstab and the command line have by its name, and that GRUB doesn't look for | nothing looks for it by the UUID.  The test asks each time whether that is so |
| `/etc/lvm/backup` altered | ids of the group and its volumes, who made them and when, `max_pv`, `max_lv`, `seqno`, `metadata_copies`, the device hint; `dev_size` by less than 1 KiB | LVM's file alone has them, and none says where data lie: two are limits that the group keeps to (one that it doesn't keep to is refused), one counts its changes, one is on how many disks LVM keeps its records.  The volume gets the size of its partition, not `dev_size` |

**What can't be noticed** is one class: a value that a single source has, altered
into another that is just as possible there.  A lost one isn't in it: that is
told, also when the line, the file or the section is gone, but for the first
ten rows of the table.  Sizes, places, types,
file system UUIDs that something names, features, mount points and what `/` is
on on aren't in it either: they have a second source, or it is refused.  fstab's second source is
Mondo's own copy: a mount point damaged in the same way in both would pass, and
so would a changed option if there is no copy.

**What the rule found** in `layout`, all silent before stage 0's last step:

| What was lost or damaged | Now |
|---|---|
| the host's name, `GRUB_DISTRIBUTOR`, the menu's language, `RESUME=`, the version's name | `not_known` |
| the log's mounts or swaps, whole or one of them; `df`, and with it free blocks, reserved blocks and a FAT's clusters | `not_known` |
| a loader that can't be read, so that nobody knows whose copy it is | `not_known` |
| a line of fstab gone, doubled or altered: mount point, options, order | `fstab_differs` |
| a UUID in the mountlist's swap row, so that fstab's line finds no swap | `mount_missing` names both |
| a line of fstab that is null because its disk or group isn't made | `disk_left_out` has its path |
| the mountlist cut off before `/boot`, where fstab has `/` by a device's name: `/` got `/boot`'s UUID, the one in `grub.cfg` | refused, `needs_uuid` |
| the running kernel, or the command line: another one was called the running one | `running_kernel` |
| the running kernel's name in the command line, so that it is no version (`vmlinuz-&.17.0-...`): then no kernel ran, by the layout.  Red Hat's rescue entry is such a name | `running_kernel` (2026-12-24, when a line more in the modelled logs moved the bits that are flipped) |
| the image or the modules of a kernel | `kernel_missing` |
| `shimx64.efi` | `efi_shim`; with GRUB gone too, `efi_fallback` |
| `grubx64.efi` or `grub.cfg` beside shim | `efi_grub` |
| `EFI/ubuntu/grub.cfg` on KDE neon (by the modelled machines) | `efi_grub`, also when the whole directory `EFI/ubuntu` is gone: first that was let pass as something nobody can notice, but such a system may not start |
| a file of `/etc/default/grub.d` that can't be read | `not_known` |
| `/usr/bin/dracut`, or initramfs-tools' files, on Ubuntu 26.04 (the same) | dpkg's own list says which of the two is installed; with that gone too, `generator` |
| the line `VERSION_ID` on Kali, which is taken without it (the same) | `not_known` |
| `mke2fs.conf` cut off in the first word of `base_features`, with an ext2 (the same): it wasn't silent, but ended as `self_check`, a fault of bko-mondo's own | the usual features, in `ext_features` |
| all files of `/boot/loader/entries`; one of them | `no_entries`; the note `no_entry` |
| `/etc/os-release`, damaged or gone, where the copy in `/usr/lib` can be read | `os_release_copy`, and the grade says that the system isn't sure |
| `VERSION_ID`, so that Ubuntu 26.04 looked like 24.04, which was tested: `system_unproven` was gone | the codename must fit the version of a system that was tested, else the grade is `unsure` |
| the UUID of `/` in the mountlist, where only GRUB looks for it (`/boot` in `/`, on a volume; elementary OS): only a note told of it, and the system wouldn't start | `fs_uuid` has both UUIDs, and the one of GRUB as `--set` |
| the log's mounts and `df`, both | `not_mounted`: whether something was mounted by hand isn't known |
| what a machine was encrypted with, or on RAID, btrfs or ZFS, in 7 pairs of sources | refused |
| `/etc/lvm/backup`: LVM's host, time and version, and where the volumes lie, were made up without a word | `lvm_uuids`, `lvm_layout` |
| single lines of `/etc/lvm/backup` (`max_pv`, `creation_host`, a PV's `device`) | refused |
| a digit in a row of `df` | the row isn't used |
| a digit of `df`'s column of available blocks, with which the numbers still agreed: nearly half of `/boot` was kept for root (2026-12-24) | the percentage must be exact, and `much_kept` tells of more than a tenth |
| `df`'s numbers on 4096-byte sectors, so that they weren't whole blocks (2026-12-24) | `sector_size` |
| the log's line with the directories that the backup was made of (`-I`), or with the user's list of files (`-J`) (2026-12-24) | `part_saved`, by what the file lists have and by the note `left_out` |
| the log cut off behind its first line, which has what was excluded and not yet what the backup was made of (the full test found it, 2026-12-24) | `part_saved`, that the log doesn't say it |
| a digit of `pe_start` in `/etc/lvm/backup`, where there is room behind the last extent (`elementary8`) | `lvm_start` for any that isn't LVM's 1 MiB; refused if it is where LVM has its label |
| one bit of a number of `df`, so that it was odd: blocks of 1024 bytes were taken as proven | two of the three numbers must be odd; with one, `ext_features` says that it is only a hint |
| the device in a line of `mount`: `/` on `/boot`'s | `not_known`, with what `df` has |
| the type of an MBR partition in fdisk's list, 83 to 82 | refused: the name beside it is another's |
| the number of an extended or a BIOS boot partition there | refused: `/proc/partitions` has another |
| `max_lv` in LVM's file, less than the volumes there are | refused; LVM takes no such group |
| the end of the line `set lang=` in `grub.cfg` | `not_known` |
| the device of a swap in the mountlist, so that it is on a disk that isn't made | `disk_left_out` says that the disk had swap |
| `df`, on a machine with blocks of 1024 bytes (`debian13-old`): 4096 was taken | `ext_features` says what goes by the block size |
| `/etc/default/grub` cut off inside a command | the line isn't understood |
| `/etc/selinux/config` gone, or its word damaged, in a backup without labels | `no_labels` stays |
| a second copy that can't be read (Mondo's of fstab and `mke2fs.conf`, `/etc/mdadm.conf`) | in the note `not_read` |
| btrfs (2026-12-24, by the full test of stage 3): the log's line for `/`, or for a place that fstab has, where something was mounted by hand too: `backup_sources` had no `/`, and it ended as `self_check` | what fstab has is in the list, whatever the log shows |
| one bit of a subvolume's name in the log's mounts: the files would have gone into another one than fstab has | they go by fstab, and `subvolume_differs` says what the log has |
| one bit of the ID of a subvolume that no other source has | the page has the IDs, in `btrfs_lost` |

**That it bites** was tried with faults put in one at a time and taken out
again, each time with the normal test: the path of `not_known` for swaps
dropped; the text of `starts` made constant; every file that can't be read
taken for one that isn't there; `encrypted_home` left out without a log.  Each
made one to four of the four tests fail.  The second passed at first: the
guessed starts are the right ones on all three machines.  Hence the last
sentence of 1.  For stage 3 the same was done with 35 faults, in the rules for btrfs, F2FS and
NILFS2, in the room count, in `unpack`'s new refusal and in what tells hard links from a
snapshot's files.  Two passed at first: the level of a default subvolume that decides
whether the system starts, and a NILFS2 with other segments.  The tests have both now, and
each of the 35 makes one to seven of them fail.  After the review 27 more, in the rules that
its ten findings changed.  One passed at first: a wrong least size of F2FS, since the test took
the number from the code.  It has the measured ones now, and each of the 27 makes at least one
test fail.  After the second review 22 more, in the rules that it changed.  Seven passed at
first.  Three only a random machine beyond the first 1,500 would have shown; two are about a
second btrfs that the backup has no files from; and nothing tested what is said of a btrfs
without the log, nor `verify`'s new check.  Each has a test now, and each of the 22 makes at
least one fail.  For what was mounted on top of a file system it was 21.  Without the call
that tells of it 12 tests fail, among them the second and the random machines.  One passed at
first: that a btrfs is told of twice.  It has a test now, and each of the 21 makes at least one
fail.

### Failures

A cell ends in one of these, in `result.json` with the stage and the first
error line:

| Result | Meaning | Who |
|---|---|---|
| PASS | all criteria | |
| REFUSED | `layout` refused; the row must say with which code | expected, or a fault in `layout` |
| SILENT | a silent difference | fixed before any other failure of that cause; no further stage starts |
| BACKUP | Mondo couldn't make the backup | our recipe, or a fact about Mondo for the matrix |
| LAYOUT, LOAD, UNPACK, BOOT, COMPARE | the step that failed | bko-mondo or bko-holt |
| ROOM | the page's own count (`bko-mondo check --layout`) says that the files don't fit on the layout's file systems, or that it isn't certain; stopped before any disk was written.  The cell goes on from the same backup with a larger disk and the report's `--fit` words, and has that result too | expected where hard links or a full disk explain it; else a fault in the count |
| HARNESS | our scripts; or the cell's evidence is missing, cut short or of another guest ("The judge of a cell") | the test |

Each failure becomes a fixture or a unit test before it is fixed, if records
alone can show it.  A cell is run again only for what the fix touched.
Mondo's own faults are written down here; nobody is contacted.

### Who does it

As `CLAUDE.md` has it: code and fixes by High-effort agents on Opus; each
failure gets a fixer at once, grouped by cause, who commits after unit tests
and starts no farm run; an adversarial review of each change to what a restore
writes, so of each new kind in stages 2 to 7, and of any change to `holt/src`.
No stage is meant to need one there.  If it does, the change also makes
HoltTest's passed cells run again, and is the user's to decide.

### What counts as proven

The layout has no silent difference; the restored system boots by itself;
`check` finds nothing; every difference in fsmeta is one that mondo-unpack.md
or mondo-options.md ("What can't come back") names; every difference between
the two dumps was an open point or is in that list; and the user approved the
output of that kind of restore.

**The matrix as a file.**  Section 2 goes into `mondo/tests/matrix.tsv`:
system, guest, stage, expected result, who made its file systems, grade.  A test
fails if a Linux row of `SUPPORTED` is missing there, or if a grade "proven" has
no fixture, one of another guest, or other disks than its fixture.  `layout` takes its grade line from the same file, so page and tests
can't differ.  Built in stage 0.  A row has a guest's disks too, from its dump
where there is one, and whether Mondo can make a backup there.  Its column
`expect` is this section's "Today", and `mondo/tests/model.rs` holds it to that
wherever there is a dump.

## 5. The stages

Each ends with a commit, this document brought up to date, and a report.
A stage's restores start only when the one before has met its criterion;
code and fixtures may go ahead.

### Stage 0: the gate, the warnings and the strict rule

- **Code**: the gate (`bko-mondo-draft`); levels, headings and the grade line;
  the used values in each entry; `matrix.tsv`; the nine missing names; the new
  refusal text for the 16; `partial_backup`, `unreadable` and `not_understood`
  as in the table; `encrypted_home`; the strict rule in `silent.rs`.
- **Done when** the three real backups give the same layouts as before, apart
  from format, levels, texts and tokens; `load` refuses an unaccepted one; and
  no removal or pair of removals is silent.
- **Time**: tests only.  **Needs**: OK for the wording above, and decision 8.
- **State**, 2026-12-23: all of the code is there and the three conditions are
  met.

### Stage 1: every system, on modelled records

- **Real records first**, backups with `-I /etc` and nothing restored:
  `debian12`, `ubuntu24-uefi` and `rocky10-lvm` for the calibration;
  `debian13` and `fedora44` (btrfs, one subvolume and three), `mint22` (F2FS),
  `ubuntu24-luks`, `debian13-hostile` (key file), `ubuntu26-raid`,
  `rocky10-thinlvm`, at least one of each new kind, before any code is written for
  it; and `endeavouros-grub`, whose ESP is at `/efi`, to see whether the way round
  Mindi's check works.  They also show whether Mindi finishes with F2FS as `/`.
- **Code**: `make.py`, the comparison, the calibration; Proxmox, TrueNAS and MX
  recognised.
- **Done when** the calibration holds; each guest with a dump gives the result
  in its row, or the row is corrected; and there is a first table of how often
  each guess is right, without those for ext and XFS features.
- **Time**: 13 runs, 50 minutes together: 1.5 to 7.5 minutes for a backup, with the
  guest's start and Mondo built in it.  **Needs**: OK for the runs.
- **State**, 2026-12-23: done.
  - 11 backups were made and all agree with the model ("The calibration: what came
    out").  The two others are the two that Mindi was to stop at, and it did.
  - The way round the check of `/boot/efi` works, and Mindi finishes with F2FS and
    with btrfs as `/`.
  - `layout` refuses each medium itself, as it must: six of the guests for their
    backup being of `/etc` alone, and the others for their disks: "/ is on btrfs"
    (`debian13`, `fedora44`), "dm_crypt-0 is encrypted" (`ubuntu24-luks`),
    "vda2_crypt is encrypted" (`debian13-hostile`), "/dev/md0 is on Linux software
    RAID" (`ubuntu26-raid`).  With the names that a backup of everything would have,
    `debian12`, `rocky10-lvm` and `ubuntu24-uefi` are made, with nothing silent, and
    `mint22`, `rocky10-thinlvm` and `endeavouros-grub` are refused as F2FS, as a thin
    pool and as a system that isn't taken.
  - Each of the 84 rows with a dump gives its result, and the table of guesses is
    made ("Tier 1: what came out", "Judging a guess").
  - **Not calibrated**: sectors of 4096 bytes, ext2, ext3, NILFS2, JFS, ZFS.  The
    first three came with stage 2 (`debian13-4kn`, `mx25`, `devuan6`).

### Stage 2: the 19, plain disks

Done on 2026-12-24.  This was the plan:

- **Cells**: `mx25`, `debian13-4kn`, `ubuntu26-uefi`, `neon24`, `elementary8`,
  `devuan6`, `kali`, Mint and Zorin with ext4, `debian13-old`, `rocky10-old`.
  Records only: `rocky10`.  (Not done: its system was restored as `rocky10-old`.)
- **Code**: `testvm/mondo/`; `os_unknown` and `reference` as in the table (built:
  "The two of stage 2"); what the cells turn up.
- **Done when** all eleven pass.  Then 11 of the 19 are proven: Debian 12 and
  Rocky 10 (before), Ubuntu 24 (before) and 26, Debian 13 (by `debian13-4kn`,
  not by `mx25`), Mint, Zorin, neon, elementary, Devuan, Kali.
- **Time**: 11 cells, 6 h.  **Needs**: OK for the runs; decision 6; approval of
  the output.
- **Order**: `debian13-4kn` first: small, and it times the recipe.  Then
  `elementary8`: big, and FAT and LVM together, listed as not proven.  After
  these two the estimates are made again, before the rest is promised.

#### Stage 2: what came out

2026-12-24.  Each cell is a real Mondo backup of the guest, restored onto blank disks by the
steps that the page prints, started alone, and compared with the source by `judge.py`.

**The user approved what these restores write on 2026-12-24.**  With that the eleven are
`proven` in `matrix.tsv`, each with the records of the backup that was restored as its
fixture.  The rest of what the cells left isn't in the repository.

| Cell | Result |
|---|---|
| `debian13-4kn`, `debian13-old`, `devuan6`, `mx25`, `rocky10-old`, `zorin18-ext4` | pass |
| `elementary8` | on disks of the old size `bko-mondo check --layout` says that the files don't fit, before anything is written; on a disk 4 GiB larger, with `--fit vda=fill-lv`, pass |
| `kali`, `mint22-ext4`, `neon24`, `ubuntu26-uefi` | pass |

- **Which code**: `devuan6`, `zorin18-ext4` and `elementary8` were restored with the final
  code (`elementary8`'s backup was made before it).  `debian13-4kn`, `debian13-old`, `mx25`
  and `rocky10-old` were restored with the code just before; what differs is the room count,
  the warning `part_saved`, tests and documents, not what is written.  The last row was
  restored with the first code of the stage, before the changes for holes and for the block
  size.  Its layouts were made again with the final code and judged again; it wasn't restored
  again.
- **In the first round three failed**: `debian13-old` (`/boot` got blocks of 4096 bytes, not
  1024), `rocky10-old` and `mx25` (a lost hole each).  All three are mended.
- **No unit failed that hadn't before**, and mounts, swap and packages are the same.
- **`elementary8` needed a larger disk.**  Its files don't fit on one of the old size,
  since names of hard links come back as separate files.  It is proven on a disk 4 GiB
  larger, and on no other.
- **The two old ones have rows of their own.**  `debian13-old` is Debian 13 as well, but
  with BIOS, an MBR and logical partitions, which `debian13-4kn` hasn't.  `rocky10-old` is
  the system of the guest `rocky10` on other file systems.  `rocky10` itself was never
  backed up, so its row stays `modelled`.  But a grade goes by the system and the kinds of
  its disks, so a Rocky 10 with BIOS, an MBR, XFS and swap is proven now.  Which features
  its XFS had is still a guess and an open point (`xfs_features`).
  By the same rule a Debian 13 with UEFI and sectors of 512 bytes is proven by
  `debian13-4kn`: 512 is no word of its own, and all other proven disks had it.
- **Never tried in a cell**: a target with too few inodes; real Proxmox Backup Server and Mail
  Gateway machines; an old kernel on file systems that got newer features.

**What differs after a restore**, on every one of them:

- Files that changed while Mondo ran are as Mondo read them.  Those made after its list are
  missing, and some deleted meanwhile are back, also those that the system's own clean-up
  deleted ("Stage 3: what came out").
- The contents of `/tmp`, `/run` and other mounted places, and a file with a newline in its
  name, aren't in the backup.
- Access times and `chattr` flags are lost.  Other times lose the fraction of a second, but
  not with star.
- Hard links whose names are in different sets come back as separate files.
- Holes of files up to 64 MiB are filled (mondo-unpack.md, "Holes").
- 340 to 490 device nodes lie in the on-disk `/dev`, below the mounted one.
- Initramfs and GRUB's files are made anew.  Hash seeds of ext4 and, on GPT, the partitions'
  GUIDs are new.

And by system (the files that the test itself planted aren't counted):

| Cell | Besides |
|---|---|
| `ubuntu26-uefi` | 11,243 files (391 MiB) of mounted snaps, kept; 743 MB more by hard links; 74 files' holes filled; `metadata_csum_seed` off |
| `neon24` | `orphan_file` and `metadata_csum_seed` off; labels that nothing uses lost; 7 files' holes filled |
| `kali` | `metadata_csum_seed` off; 30 MB more by hard links; 1 file's holes filled |
| `mint22-ext4` | 332 files' holes filled, 64 MiB; one of them is the 4 KiB hole of `libwebkit2gtk`, a big file |
| `debian13-old` | newer features of ext4: `orphan_file` on three file systems, `metadata_csum_seed` on two |
| `rocky10-old` | newer features of XFS on two file systems: `rmapbt`, `inobtcount`, `bigtime`, `nrext64`; the labels of `/dev`, `/proc`, `/run` and `/sys` are those of what was mounted there |
| `mx25` | `metadata_csum_seed` off; `locale-archive` has more holes than before |
| `elementary8` | 36,712 names of hard links are separate files, 2.95 GB more; `orphan_file` and `metadata_csum_seed` off; 5 files' holes filled |
| `debian13-4kn` | `metadata_csum_seed` off; the partitions' names and two labels lost |
| `zorin18-ext4` | 185 files' holes filled, 73 MiB |
| `devuan6` | `metadata_csum_seed` off; 1 file's holes filled |

### Stage 3: btrfs, F2FS, NILFS2

Done on 2026-12-25.  This was the plan:

- **Cells**: `debian13`, `debian13-sv`, `fedora44`, `fedora44-uefi`, `mint22`,
  `zorin18`.
- **Done when** all six pass, and Fedora 44 is proven: 12 of 19.
- **Time**: 6 cells, 3 h.  **Needs**: approval of the output: a new kind.

#### Stage 3: what is built

- **`layout`** takes these file systems (mondo-layout.md, "btrfs", "F2FS and NILFS2").  The
  six guests' layouts are made from real records, five of them also from modelled ones, and
  no value differs from the dump in silence.  `bko-holt load` plans all six without a
  problem (run, on a copy of holt whose test had their names).
- **`unpack`** refuses a btrfs whose mounts don't show the layout's subvolumes
  (mondo-unpack.md, "Refusals").  What it writes is unchanged.
- **A review** of 2026-12-24 found ten faults in it, mended since.  The worst: a subvolume
  mounted by hand that is reachable at its own place too was in `backup_sources`, `load`
  didn't mount it, and `unpack` stopped with the disks already erased.  The six guests'
  layouts kept every value; four have longer texts.
- **A second review** of 2026-12-25 made some 11,000 machines at random and found six kinds
  of fault more, most of them with mounts by hand: the layout failed
  its own check, `unpack` would have stopped after the erase, or files went elsewhere than the
  page said.  All are mended, and such machines are a test now ("Random machines").  Again no
  value of the six guests' layouts changed.  In the texts of the four with btrfs, `btrfs_lost`
  has the word "files" now.
- **The room count** knows the three (mondo-unpack.md, "Room").
- **Real records**: `debian13-sv`, `fedora44-uefi` and `zorin18` of `/etc` alone, and of
  `debian13-sv` also a backup of everything, up to the point where the `bko-mondo` of that
  day refused a btrfs.  It is the source of mondo-layout.md's table, "What a backup has of it".
  The fixtures are of the cells' backups now ("Tier 2").
- **The cells' scripts** have the six guests, their options ("The backup recipe") and the
  judge for subvolumes ("The judge of a cell").  The rescue system for BIOS has the ids of
  `debian13`'s disk, so for that cell it gets new ones first.

#### Stage 3: what came out

2026-12-25.  Each cell is a real Mondo backup of the whole guest, restored and compared like
those of stage 2.  Each system was restored and started, systemd `running`, both Fedoras with
SELinux enforcing.

**The user approved what these restores write on 2026-12-25.**  With that the six are `proven`
in `matrix.tsv`, each with the records of the backup that was restored as its fixture, and
Fedora 44 is the twelfth of the 19.

| Cell | Result |
|---|---|
| `debian13`, `debian13-sv`, `fedora44`, `fedora44-uefi`, `mint22` | pass |
| `zorin18` | differs by one journal, below: the source's own disk is behind |

- **Which code**: they ran with the program from before the two reviews above.  The layouts
  that the present code makes of the same six backups have the same values, and the reviews
  changed nothing that `unpack` writes.
- **`zorin18` ran twice**, the second time to keep the source's disk and the archives for the
  proof below.  The fixture is of the first run.
- **What it proves**: `/` on btrfs for Debian 13 and Fedora 44, on F2FS for Mint 22, on NILFS2
  for Zorin 18, each with `/boot` on ext4, or on XFS (`fedora44-uefi`).  No other system with
  such disks is proven by it, nor these with `/boot` or only data on them, nor `/` in the top
  level of a btrfs (mondo-layout.md, "How well it is tested").

**What a restore loses**, and what the page says of it.  This was written before the restores,
by the records and the plan, and the comparison found nothing against it:

| Lost | Where | On the page |
|---|---|---|
| snapshots and subvolumes that nothing mounts, as such.  Their files come back in directories, or not at all | `debian13-sv`, `fedora44`, `fedora44-uefi` | `btrfs_lost` |
| read-only flags, quotas, `chattr +C`, shared data | `debian13-sv` | `btrfs_lost` |
| what lay in the top level beside the subvolumes, if anything did | the four with btrfs | `btrfs_lost` |
| the default subvolume, if it wasn't what is guessed | `debian13-sv` | `btrfs_default` |
| a label that nothing names | `fedora44`, `fedora44-uefi` | the note `no_label` |
| checkpoints | `zorin18` | `nilfs2_checkpoints` |

What differs after every restore is in "Stage 2: what came out".  By system, besides (the files
that the test itself planted aren't counted):

| Cell | Besides |
|---|---|
| `debian13` | `metadata_csum_seed` off on `/boot`; 2 files' holes filled |
| `debian13-sv` | the same feature off; `@old`, which no directory led to, is lost with its 3 files; the snapshot and two nested subvolumes are plain directories, so 1.62 GB are in use instead of 1.14; the default subvolume is the top level |
| `fedora44` | 1,163 names of hard links are separate files; the subvolume `var/lib/portables` is a directory; 1 file's holes filled |
| `fedora44-uefi` | 1,150 names of hard links are separate files; the same subvolume; `exchange` and `parent` off on the XFS of `/boot`; new GUIDs and no names of the partitions; 1 file's holes filled |
| `mint22` | `orphan_file` and `metadata_csum_seed` off on `/boot`; 11 files' holes filled |
| `zorin18` | the same two features off; 490 names of hard links are separate files |

**What the comparison found besides** (all measured on the six cells; none of it is on the
page):

- **Which files btrfs packs.**  The mount options are the old ones, but the kernel that writes
  a file decides whether it is packed.  The contents are the same.  `debian13` has no
  compression.

  | Cell | Packed before, not now | Packed now, not before |
  |---|---|---|
  | `debian13-sv` | 4,850 | 0 |
  | `fedora44` | 3 | 73 |
  | `fedora44-uefi` | 14 | 8,617 |

  So the judge lets one file in fifty differ, and one byte in fifty, without counting the
  bytes of the three largest that differ.  On 2026-12-26 Fedora's `lto1` alone, 41 MB of
  1,424, came back unpacked in two restores, in the second with one more file of 2 MB.  Any
  three files may do so now, however large.  The four largest of any of these cells are over
  the limit again.  Of Mondo's big files none may differ: they come back in another way than
  those of a set, and of the four on either Fedora only `rpmdb.sqlite`, 77 MB, was packed.
  Beside 4 GB of another big file a share of the bytes wouldn't show that it was lost.

  On these three btrfs also has its own mark `m`, for "tried, and it doesn't get smaller", on
  other files than before.  `lsattr` shows it.

- **The UUID of a btrfs's device** is new, on all four.  It isn't the file system's own UUID,
  which is the old one.
- **What a clean-up deleted on the source** after Mondo had made its list is there again: on
  `zorin18` 23 files `/var/cache/man/*/index.db`, which `systemd-tmpfiles` had deleted.  In a
  second run the source was switched off before its clean-up, and none of them differed.
- **One journal of `zorin18`**, archived by journald at the source's start, differs from the
  source's switched-off disk in 4 bytes of its header.  The restored file is the one that the
  running source showed, before the backup and after it, and that Mondo's archive has, byte
  for byte.  It is the source's disk that is behind.  The untouched image of `zorin18` does
  the same without Mondo.  Which step on NILFS2 loses the change isn't known.
- **Two times on `debian13-sv`**: those of the empty places that two nested subvolumes have
  inside the snapshot, `.snapshots` and `srv/nested`.  btrfs makes these times up at each
  look, so they can't be compared, and nothing is lost.

### Stage 4: encrypted disks

- **Cells**: `ubuntu24-luks`, `ubuntu26-luks`, `lubuntu2604`, `linuxlite82`,
  `kubuntu2604`, `elementary8-luks`, `tuxedo`, `alma`, `centos`, `nobara44`,
  `ultramarine45`, `fedora45`, `debian14`, `debian13-hostile`.
- **Code**: the container as above; crypttab and command line; a left-out data
  pool, whose files `unpack` must then leave out and list, not write into the
  root file system.
- The harness gives `load` its key file, and types the passphrase when the
  restored system starts, so these cells go first in any mixed run.
- `kubuntu2604` and `ultramarine45` need stage 3's btrfs too.  Four of these
  guests are held in Test2: where one fails, first see whether bko-holt restores
  that guest from a BackOtter backup.
- **Done when** all pass: 19 of 19.  A run with `--json` and no key file must
  stop before the first write, and no path without `encryption=none` may write
  an unencrypted disk; both get tests of their own, and so do a key file that
  isn't in the backup, swap with a random key, and a `/dev/mapper` name nobody
  explains.
- **Time**: 14 cells, 9 h.  **Needs**: decision 1; two guests to be built;
  approval of the output.

### Stage 5: RAID, several disks, thin volumes

- **Cells**: `ubuntu26-raid`, `fedora44-raid`, `rocky10-raid5`,
  `debian13-stack`, `rocky10-thinlvm`.
- **Code**: arrays from `mdstat` with raidtab as a check (raidtab may be old:
  source); disks without files; volumes from `/etc/lvm/backup`.  Array name,
  bitmap, data offset and the layout of RAID 10 aren't recorded: guesses.
  `ubuntu26-raid` has mdadm's default layout (258, seen), so only records can
  test another.
- `debian13-stack` has LUKS between RAID and LVM, so it needs stage 4's code and
  a passphrase as well.
- **Done when** all pass, and each disk is only ever erased by its own `--map`.
- **Time**: 5 cells, 3 h.  **Needs**: approval of the output.

### Stage 6: 19 more with GRUB

- **Order**: Peppermint and Sparky (the Debian family's), AnduinOS, Mageia,
  PCLinuxOS, Arch, Artix, EndeavourOS, Manjaro, BigLinux, Garuda, Obarun,
  Gentoo, CachyOS, Leap, Tumbleweed; last Alpine, Void and Chimera, where
  Mondo may not build.
- **Code**: families for Arch, SUSE, Mageia and Gentoo in `refuse.rs`; an ESP at
  `/boot/EFI`; kernels whose name isn't their version; mkinitcpio; JFS.
- **Done when** each is proven, or its row says why Mondo can't.
- **Time**: 19 cells, 10 h.  **Needs**: decision 2; approval by family.

### Stage 7: other loaders, and Mondo 3.3

- **Code**: systemd-boot first (three systems and two later guests), then
  Limine, LILO, rEFInd, ELILO; an ESP that isn't in fstab.
- **The judge of a cell** counts `loader/random-seed` on the ESP as a fault, though `bootctl
  install` writes a new one: `loader` in `judge.py` has to name it first.
- **Done when** as in stage 6.
- With systemd-boot alone, as recommended: Pop!_OS, Solus and AerynOS, 3 cells,
  2 h, and 41 systems taken in all.
- **Time**: 7 cells, 5 h.  **Needs**: decision 2; approval by loader.

### Estimates

| Part | Minutes | Basis |
|---|---|---|
| Mindi | 1.5 | the logs of `ubuefi` and `rlvm` |
| packages and building Mondo | 1 | 40 to 87 s in six runs of stage 2.  3 to 5 on `debian13-old` and `rocky10-old`; on Rocky star has to be built too |
| dump; the restored system's boot and dump; the rescue VM | 4.5 | `estimates.tsv`: bko-holt's whole own test takes 2.65 for `debian12`, 9.13 for `mint22` |
| fsmeta twice, second boot | 3 | a guess |
| **for every cell** | **10** | the sum |
| writing the backup, for each GiB used | 2.5 | 2.0 on `debian12` (1.5 GiB in 3), 2.8 on `rlvm` (1.8 GiB; 6.6 with Mindi), at most 2.2 on `ubuefi` (5.0 GiB; 12.4 with Mindi and its retries) |
| unpack, check and the rest, for each GiB used | 1 | unpack 14 to 131 s |

A cell is 10 minutes and 3.5 for each GiB used: 12 for `debian13-4kn` (0.6 GiB),
39 for `neon24` (8.2), and more with bzip2.  A RAID cell counts 10 more.  Used space is from the
dumps, or the size of the guest's image; for Nobara 44 and Fedora 45 it is a
guess.  Compressed btrfs holds more than it shows.

**Measured in stage 1**: the guest's start took 9 to 54 s, the packages and Mondo's
build 18 to 196 s (star, which has to be built on Rocky, 143 of them), the dump and the
lists 2 to 27 s, `mondoarchive -I /etc` 47 to 237 s, and copying up to 55 s.

**Measured in stage 2's first two cells**: `debian13-4kn` 7 minutes, `elementary8` 28, of
which 15 for writing the backup of 9.7 GiB.  So the table is on the safe side for gzip.
"Packages and building Mondo" was 8 minutes there, a guess, and is about 1.  bzip2,
Mondo's default, takes about twice gzip's time for each set: on one host, Mindi
included, 6.4 s (`debian13-old`) against 3.5 (`debian13-4kn`).

**Measured in the last cells of stage 2**, with bzip2 in some and the building of
`bko-mondo` not counted: 11 minutes (`debian13-4kn`) to 65 (`zorin18-ext4`), 23 to 44 for the
others.  RAM: 4 to 27 GiB.

**Room.**  A cell needs what HoltTest1 needs for that guest
(`testvm/holttest1d/ram-sizes.tsv`, seen: 2 to 24 GiB) and the ISOs besides, as
Mondo needs the archives and the finished ISO at the same time: this broke the
`ubuefi` trial (seen, its log: an ISO of 3.3 GiB, 2.5 free).  An ISO was 0.7 to
0.9 of the used space.  **Small ISOs need more room, not less**: each of them can be
started from, so each has the kernel and Mindi's `initrd.img` with the system's firmware
files, up to 1.4 GB.  Of an ISO of 2 GB that leaves little for the archives.  The cells
use `-s 4480m`.  Even one of `/etc` alone was 1.0 to 1.5 GB on six of the eleven guests of stage 1 (70 to
450 MB on the others): Mindi puts the system's firmware files into its `initrd.img`.
With the guest it took up to 11 GiB of the RAM disk.

| Host | One job gets at most | For example |
|---|---|---|
| chopin, cinqcent | 29 GiB (seen, `cmp-run.sh --ceiling`) | `neon24` about 23, `tuxedo` 27; one at a time |
| copland, cage; czerny and clementi have the same RAM disk | 9 GiB (seen for the first two) | `debian13-4kn`, `devuan6`, `kali`, `debian13`, both Fedora 44, `rocky10-*`, `debian13-stack` |

`biglinux`, `garuda` and `pop24`, perhaps `omarchy` and `pclinuxos`, may not
fit 29: those run on chopin with
`--reserve-ssd` (409 GB free on 2026-12-22).  Cinqcent can't: it had 67 GB free,
under the 80 GiB that must stay free.

**Tied to one host**: cinqcent for `alma`, `centos`, `kaos`, `obarun` and
`tuxedo`; chopin for `kubuntu2604`, `linuxlite82` and `sparky`.

## 6. Risks and decisions

### Risks

- **The model repeats our mistakes.**  Hence the calibration, and "modelled"
  is never called supported.
- **Our Mondo isn't the users'.**  Ours is patched and built on new systems.
  Real backups are older, made by packages of 2.x and 3.x on systems that are
  mostly not in our list at all (CentOS 6 and 7, Debian 8 to 11: knowledge).
  All 62 restores pass, and such a user is still refused: decision 7.
- **Too many warnings are not read.**  Hence levels, order, and the test that
  no open point is added unnoticed.
- **Guests change** with updates.  Fixtures don't, and carry their dump.

### Decisions

1. **Encrypted disks**: make them again with a new passphrase, or refuse as
   mondo-options.md question 14 has it?  *Recommended: make them again, with the
   passphrase given before anything is erased.*  7 of the 19 we only have as
   encrypted installs (Debian 14, TUXEDO, AlmaLinux, CentOS, Fedora 45, Nobara,
   Ultramarine), and encrypted laptops are common.  Unencrypted only by an
   explicit `--set`.
2. **Beyond the 19**: stages 6 and 7?  *Recommended: stage 6 yes, by family;
   stage 7 only systemd-boot, until someone has such a backup.*  Mondo itself
   refuses all of these but LILO unless told `-l RAW`.
3. **Accept every time?**  Every ext4 or XFS restore has at least one guess,
   so even proven systems need `--accept`.  *Recommended: keep it.*  Look again
   after stage 4, when real backups show how often those guesses are right.
4. **Where it runs**: *recommended: own scripts under `cmp-run.sh`, two big
   cells at a time, started when the user says so; no new t2 family before
   stage 4 is done.*  Running a whole stage at once over all the hosts would
   need the farm claim.
5. **Two guests are missing**: Fedora 45 (none found) and Nobara 44 (a build
   script, but no guest in any host's `vms` directory).  *Recommended:
   build both in a work directory; publish nothing.*
6. **The rescue image**: `bko-mondo` reads afio, star and gzip itself, but
   calls `bzip2`, `lzop` or `xz` for backups made with those (seen,
   `mondo/src/codec.rs`).  These three weren't found in the package lists of
   `stick/*.sh`; the finished image wasn't looked at.
   *Recommended: check the image before stage 2; add what is missing in the
   next image round.*  Until then cells bring the programs along.
   **Decided** (the user, 2026-12-27): `bzip2` and `lzop` go into the image;
   `xz` is there (mondo-unpack.md, "In the rescue image").
7. **The systems real Mondo backups come from.**  RHEL, Oracle Linux, SLES,
   Debian 11, CentOS 7, Leap 15 and older ones are refused, as bko-holt itself
   doesn't support them (seen: `load` refuses the name too).  Their files can be
   unpacked.  Three steps, each its own yes or no:
   - *Real records from three of them*, Rocky 9, Debian 11 and Leap 15, to test
     the readers on older tools and that the refusal reads well: 3 backups, 1
     to 2 h, after stage 2.  It needs downloads of their images.
     *Recommended: yes.*
   - *RHEL 10*, Rocky 10's twin.  That needs a row in bko-holt's own list first
     (`holt/src/osrel.rs`).  *Recommended: later, on its own branch.*
   - *A real old Mondo backup*, if the user has one: *worth more than several cells; the sooner the better.*
8. **The gate**: may `layout` write an unaccepted layout in a form that
   `bko-holt load` refuses?  *Recommended: yes.*  Without it the warnings can be
   skipped until the disks are erased.  Settled with "Build stage 0", and built.

mondo-options.md question 14 still recommends refusing LUKS; it changes when
decision 1 is made.

**Approvals.**  The user approved on 2026-12-22 what the restores wrote then,
on 2026-12-24 what those of stage 2 write, and on 2026-12-25 what those of stage 3 write.
Stages 4 to 7 each add a kind of output,
and each needs its own approval, with the fsmeta comparison in hand.

### Not settled

- Whether Mondo builds and runs on musl, and on any system but the eight of
  stage 1 and the six that stage 2 added.
- Whether Mindi finishes on a system with JFS or ZFS as `/`.  It has no
  refusal for them (source).  With NILFS2 it does (real, `zorin18`).
- Whether what mkfs.btrfs makes for the rescue system's kernel suits the GRUB of an older
  system: its features go by the restored one's kernel, but its other choices are the rescue
  system's.
- Whether a `/` that holds more than `/etc` is backed up without a fault on
  EndeavourOS: its backup had `/etc` alone.  (On Fedora 44 it is, since stage 3.)
- Whether a device excluded with `-E` stays in the mountlist: Mindi calls
  `mr-read-all-link` for that, which its source hasn't got, and the logs say
  `command not found`.  No guest had such a device in its fstab.
- Where Rocky's `isolinux.bin` came from in the trial, and whether EL10 ships
  syslinux at all.
- Whether the readable files of an unlocked eCryptfs home are in a Mondo
  backup, as we think.
- Which distributions ever had official packages.
- Whether each Linux dump holds enough for the model.  (It does, but for what
  "Tier 1: what came out" lists.)
- Whether a copy of `ht1.sh` is less work than new scripts.  An hour's look at
  the start of stage 2 tells.
- Whether an answer can choose a new partition table where GRUB has no room.
