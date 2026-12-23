# Mondo restores: guesses, warnings and tests, the plan

2026-12-22.  How `bko-mondo layout` gets from "refuses what the backup
doesn't say" to "makes an educated guess and says so", and how that is tested
with every Linux system bko-holt supports.  It builds on mondo-layout.md,
mondo-unpack.md and mondo-options.md.

Status, 2026-12-23: stage 0 is built, with the strict rule in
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
nothing in these three layouts.  Stages 1 to 7 are a plan.  "Today" below means before stage 0, unless
a line says otherwise.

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

Today 3 of the 19 are proven: Debian 12, Ubuntu 24.04 and Rocky 10, each with
one plain layout.  The other 16 are accepted by name, with no test behind them:
6 have a guest (a test VM of ours) whose disks `layout` should take, 8 only
have guests whose disks it refuses (btrfs, encryption, F2FS, NILFS2), and 2
have no guest.

**Stages.**  A *cell* is one guest backed up by real Mondo, restored onto empty
disks, booted and compared.  Times are guest time for one pass without
failures ("Estimates").

| Stage | What | Cells | Time | Of the 19 proven after it |
|---|---|---|---|---|
| 0 | the gate before erasing; the warnings; the "never silent" rule, made strict | 0 | minutes, no guest | 3 |
| 1 | records modelled from the guests' dumps; 10 small real backups to check the model | 0 | 3 h | 3 |
| 2 | the 19: those with plain disks; two old file systems | 11 | 6 h | 11 |
| 3 | btrfs, F2FS, NILFS2 | 6 | 3 h | 12 |
| 4 | encrypted disks; the rest of the 19 | 14 | 9 h | 19 |
| 5 | software RAID, several disks, thin volumes | 5 | 3 h | 19 |
| 6 | 19 more systems that start with GRUB | 19 | 10 h | 19, and up to 19 more |
| 7 | 7 systems with other boot loaders | 7 | 5 h | the same, and up to 7 more |

That is 62 restores and about 39 hours of guest time.  Allow twice that for
failures.  Mostly two run at once, one each on chopin and cinqcent: only small
guests fit the other hosts.

**What Mondo can back up**, of the 61 Linux systems bko-holt supports, by
reading its source: 31 as it is, 14 with a workaround, 16 not at all.  The 16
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

`change it` is left out where there is no `--set`.  A value that is the one
used now has `(used now)` behind it: to copy that line changes nothing.  How to
give another one is said once, at the end: the layout is made again, in a new
file.  Where Mondo's log is missing, that is said once, above the list.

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
has, and LVM must be on both or on neither (mondo-layout.md, "How well it is
tested").  So a UEFI Debian 12 isn't proven by the BIOS one, and Debian 13 not
at all.

### The levels of today's codes

| Level | Codes |
|---|---|
| `stop` | ext_inodes, lvm_layout, lvm_unchecked, disk_size, not_mounted, an overruled size |
| `start` | ext_features, xfs_features, fat_bits, fs_uuid, boot_disk, efi_entry, efi_fallback, generator, table, sector_size, types, bios_boot, bootable, hardware_name, device_name, mount_missing, fstab_differs, kernel_missing, no_entries, efi_shim, efi_grub, no_labels, os_release_copy, system_unproven, disk_left_out where the system waits for the disk, everything else overruled |
| `loss` | starts, disk_left_out, mount_empty, empty_partition, empty_lv, efi_fallback_owner, encrypted_home |
| `differs` | lvm_uuids, running_kernel, not_known, disk_id, not_understood |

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
| `btrfs` | a guess: one device, subvolumes from fstab and the mounts | 3 |
| `md` | a guess from `mdstat`, raidtab and `mdadm.conf`.  Refused if the members can't be told | 5 |
| `multipath`, `dmraid` | stays: no guest, and the wrong disk is a real risk.  Mondo's source has one sample mountlist with multipath, for a test of the refusal | |
| `fs_unsupported` | F2FS, NILFS2 and JFS with mkfs's defaults, `start`; bcachefs, ReiserFS and others stay | 3, 6 |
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

New names above (`os`, `subvolumes`, `left-out`) are proposed.

**One text was wrong** before stage 0 (seen, `mondo/src/layout/refuse.rs`).  Nine
systems that bko-holt restores were in neither of its two lists: `guix`,
`opensuse-microos`, `aeon`, `qubes`, `org.gnome.os`, `ubuntu-core`,
`tinyhat`, `puppy` and `zimaos`.  Their refusal said "bko-holt can't restore
it".  Now the reason comes from `matrix.tsv` (mondo-layout.md, "Refusals").

**Where stage 0 stays strict**, though a line or a file "decides no place, size
or UUID": os-release with a line that isn't understood (it decides the system),
`mondorestore.cfg` (the firmware and what the backup holds), and a crypttab that
can't be read (nothing else says for certain that nothing was encrypted).

**Systems that say they are another.**  MX Linux, Proxmox and TrueNAS have
Debian's name in os-release (seen in the dumps), and `layout` looks no further.
Proxmox and TrueNAS are refused today only because of our guests' disks: ZFS,
and an ESP that isn't mounted.  A Proxmox on LVM (its installer offers that:
knowledge) would pass as Debian 13 once stage 5 allows thin volumes.  Stage 1
recognises them by their own files (`/etc/pve`, TrueNAS's middleware,
`/etc/mx-version`: to be checked in the guests).  Proxmox and TrueNAS are
refused by name.  MX gets a line and a grade of its own, and never makes Debian
13 proven.

### Encrypted disks

**Until stage 4 nothing that hints at encryption gives a plain layout.**  Any
of these refuses the backup, whatever else is missing: a name in crypttab; a
`/dev/mapper/` or `/dev/dm-` device in the mountlist, fstab, the mounts, `df`,
`i-want-my-lvm`, `/etc/lvm/backup`, `system.devices`, the kernel's command
lines, `RESUME=` or fdisk's list that is no volume of LVM's; `crypto_LUKS` as a
type; a partition of LUKS's type that nothing uses; `rd.luks`, `cryptdevice`
and their like; `cryptomount` and the modules `luks` and `cryptodisk` in GRUB's
files; a key in `/etc/cryptsetup-keys.d` or an old initramfs-tools `cryptroot`.
The rules for RAID, btrfs and ZFS are alike.  All are in `signs.rs`.

Two more count only where a better source is missing:

- `GRUB_ENABLE_CRYPTODISK=y`, if neither `/etc/crypttab` nor the log's mounts
  and disks are there.  elementary OS and Mageia write it on every machine
  (seen in the dumps), so with one of those sources it says nothing, and isn't
  noted either.
- More `dm-` devices in `/proc/partitions` than volumes, if fdisk's list is
  missing.  That list has each mapped device by its name (seen in `rlvm`), but
  for LVM's private ones (knowledge); the kernel's has those too, so a thin
  pool or a snapshot would look like encryption.

Not refused, only noted: a device that was mounted by hand, isn't in fstab and
has no files in the backup, such as an encrypted stick.  Without the log's list
of mounts nobody can tell it from the system's, and then it is refused too.

**A plain system must not look encrypted.**  `layout/corpus.rs` turns every
dump of a Linux system in bko-holt's corpus into what a Mondo backup of it would
say.  A row of the matrix is then answered as it says, a `made` one also without
the log and without crypttab; and no dump of any system is refused for
something that its disks don't have.  Three `made` rows have no dump: for Mint
and Zorin on ext4 those of the same systems on F2FS and NILFS2 stand in, with
the type changed; Fedora 45 has none.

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

61 of the 74 rows in `SUPPORTED` (`holt/src/osrel.rs`) are Linux (seen).
All 61 are below.

**Mondo** says whether Mondo can make a backup there:

- **native**: Mondo finds the boot loader, the kernel and the ESP by itself
  (source).  It may still have to be built, and the trials needed small
  replacements and files everywhere ("The backup recipe").  Whether a
  distribution's own package exists wasn't settled: mondorescue.org answered
  503 on 2026-12-22;
- **workaround**: needs more, one of:
  - *ESP*: on UEFI Mindi wants a FAT file system mounted at exactly
    `/boot/efi`, or that `mount /boot/efi` works; else it stops, and Mondo with
    it (source: `mindi` 2253 to 2260, `libmondo-archive.c` 381).  A user's way
    round is a line for `/boot/efi` in fstab;
  - *loader*: `-l RAW` for a loader Mondo doesn't know;
  - *kernel*: `-k FILE` where Mindi doesn't find the running one;
  - *musl*: a C library Mondo wasn't written for; the build may fail;
- **no**: not expected ever;
- **not settled**: whether Mindi finishes with ZFS as `/`.  It doesn't matter
  here: `layout` refuses these in any case.

Someone who really used Mondo on a "workaround" machine must have found the
same trick, so such backups will be rare.

Nobody has run Mondo on any of them but Debian 12, Ubuntu 24.04 and Rocky 10.
**Today** is what `layout` should do with that guest since stage 0, by reading
its code; only the three proven ones were run.  **Target** "records" means tier 2 without a
restore.  Guests' layouts are from their dumps in `holt/tests/corpus`; "no
dump" means from the build script or design document, and that tier 1 can't
model it until a dump was taken.  "held": Test2 doesn't restore this guest yet
(`testvm/test2/holds.json`), so a failure here may be bko-holt's own.

### The 19

| System | Guest: firmware, disks | Mondo | Today | Target | Stage |
|---|---|---|---|---|---|
| Debian 12 | `debian12`: BIOS, MBR, ext4 | native, real | **proven** | keep | 0 |
| | `truenas25`: ZFS, an appliance, ESP not mounted | no | `zfs` | refused as TrueNAS | 1 |
| Debian 13 | `mx25`: BIOS, MBR, ext2 `/`, ext4 `/boot` | native | passes | proven | 2 |
| | `debian13-4kn`: UEFI, 4096-byte sectors, ext4 | native | passes | proven | 2 |
| | `debian13`: BIOS, MBR, btrfs, one sv | native | `btrfs` | proven | 3 |
| | `debian13-stack`: UEFI, 2 disks, RAID 1, on it LUKS2, LVM, ext4 `/`, XFS `/srv`; 2 ESPs | native | `luks` | proven | 5 |
| | `debian13-hostile`: UEFI, LUKS opened by a key file in `/`, ext4, XFS | native | `luks` | proven | 4 |
| | `debian13-zfs`: BIOS, ZFS | not settled | `zfs` | refused | 1 |
| | `proxmox9`, `proxmox9-mirror`: ZFS; no disk and no ESP in fstab | no | `zfs` | refused as Proxmox | 1 |
| Debian 14 | `debian14`: UEFI, LUKS2 XFS, btrfs `/home`, ZFS data pool; no dump, held | native | `luks` | proven, pool left out | 4 |
| Ubuntu 24 | `ubuntu24-uefi`: UEFI, ext4 | native, real | **proven** | keep | 0 |
| | `ubuntu24-luks`: UEFI, LUKS, LVM, ext4 | native | `luks` | proven | 4 |
| | `ubuntu24`: BIOS, ZFS | not settled | `zfs` | refused | 1 |
| Ubuntu 26 | `ubuntu26-uefi`: UEFI, ext4 | native | passes | proven | 2 |
| | `ubuntu26-luks`: LUKS, LVM, ext4 | native | `luks` | proven | 4 |
| | `lubuntu2604`: LUKS2 ext4, dracut; no dump, held | native | `luks` | proven | 4 |
| | `kubuntu2604` (chopin only): LUKS2, btrfs, 3 sv; no dump, held | native | `luks` | proven | 4 |
| | `linuxlite82` (chopin only): LUKS1 ext4, LUKS1 swap; no dump | native | `luks` | proven | 4 |
| | `ubuntu26-raid`: UEFI, 4 disks, RAID 10, LVM, ext4 | native | `md` | proven | 5 |
| | `ubuntu26-zfs`, `ubuntu26-zfsmirror` | not settled | `zfs` | refused | 1 |
| Linux Mint 22 | a variant with ext4, to build | native | passes | proven | 2 |
| | `mint22`: BIOS, MBR, F2FS | native | `fs_unsupported` | proven | 3 |
| Zorin OS 18 | a variant with ext4, to build | native | passes | proven | 2 |
| | `zorin18`: BIOS, MBR, NILFS2 | native | `fs_unsupported` | proven | 3 |
| KDE neon 24 | `neon24`: UEFI, ext4, swap file | native | passes | proven | 2 |
| elementary OS 8 | `elementary8`: UEFI, LVM, ext4 | native | passes | proven | 2 |
| | `elementary8-luks`: LUKS, LVM | native | `luks` | proven | 4 |
| TUXEDO OS 24 | `tuxedo` (cinqcent only): UEFI, ext3 `/boot`, LUKS2, LVM, ext4; no dump, held | native | `luks` | proven | 4 |
| Devuan 6 | `devuan6`: BIOS, MBR, ext3, ext4 `/boot`, sysvinit | native | passes | proven | 2 |
| Kali | `kali`: UEFI, ext4, no shim | native | passes | proven | 2 |
| Rocky 10 | `rocky10-lvm`: BIOS, GPT, XFS, LVM | native, real | **proven** | keep | 0 |
| | `rocky10`: BIOS, MBR, XFS | native | passes | records | 2 |
| | `rocky10-raid5`: BIOS, 3 disks, RAID 1 `/boot`, RAID 5 with LVM, XFS | native | `md` | proven | 5 |
| | `rocky10-thinlvm`: thin volume; no dump, held | native | `lvm_segment` | proven | 5 |
| AlmaLinux 10 | `alma` (cinqcent only): LUKS2, LVM, XFS; no dump | native | `luks` | proven | 4 |
| CentOS Stream 10 | `centos` (cinqcent only): XFS on 3 LUKS2 partitions; no dump | native | `luks` | proven | 4 |
| Fedora 44 | `fedora44`: BIOS, MBR, btrfs, 2 sv, ext4 `/boot` | native | `btrfs` | proven | 3 |
| | `fedora44-uefi`: UEFI, btrfs, XFS `/boot` | native | `btrfs` | proven | 3 |
| | `fedora44-raid`: UEFI, 2 disks, RAID 1 for all, the ESP too (metadata 1.0), btrfs | native | `btrfs` | proven | 5 |
| | `kinoite44`: an ostree system with Fedora's name | no | image-based | refused | 1 |
| Fedora 45 | none found; to build | native | by its disks | proven | 4 |
| Nobara 44 | none found on the hosts; LUKS2, LVM, ext4 | native | `luks` | proven | 4 |
| Ultramarine 45 | `ultramarine45` (chopin, copland): LUKS2, btrfs, SELinux; no dump, held | native | `luks` | proven | 4 |

The variants: `testvm/make-from-live.sh` takes the root file system as an
argument (seen), so `mint ext4` and `zorin ext4` give the disks most users of
these two have.  They are built in a work directory, not added as guests.  The
script makes file systems with the build host's `mkfs` (seen); for these two it
must be the live system's own ("Counting guesses").

### 19 more with GRUB 2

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
| EndeavourOS | `endeavouros-grub`: UEFI, ext4, ESP at `/efi`.  `endeavouros`: systemd-boot, stage 7 | workaround: ESP | kernel names (1); dracut |
| Manjaro | `manjaro`: UEFI, btrfs, 4 sv | native | kernel names (2) |
| BigLinux | `biglinux`: UEFI, btrfs | native | kernel names (2) |
| Garuda | `garuda`: UEFI, btrfs | native | kernel names (1); dracut |
| Obarun | `obarun` (cinqcent only): LUKS, XFS, ESP at `/boot`; no dump | workaround: ESP | kernel names (1) |
| Gentoo | `gentoo`: UEFI, LVM, ext4, XFS `/home`, ESP at `/efi`.  `gentoo-systemd`: LUKS, ESP at `/boot`, kernel `kernel-VERSION` | workaround: ESP | its family; that kernel name |
| Chimera | `chimera`: BIOS, XFS, ext4 `/boot`.  `chimera-uefi`: systemd-boot, stage 7.  `chimera-zfs`: refused | workaround: musl | initramfs-tools on a system that isn't Debian's |
| AnduinOS 2 | `anduinos2`: UEFI, btrfs, several sv | native | dracut on Ubuntu |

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

### 16 that Mondo can't have backed up

Mondo is installed into the running system, reads `/etc/fstab`, and restores
files into file systems it made itself.  None of that fits these.  That no
Mondo backup of them exists is knowledge, not proof.

| System | Guest | Why not |
|---|---|---|
| Vanilla OS 3 | `vanilla3` | two read-only roots in thin volumes, renewed as images |
| Bazzite 44 | none; `kinoite44` is its base | ostree |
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
| NixOS 26 | `nixos2605` | no `/sbin` and `/usr/bin` as Mondo expects; bcachefs |
| Guix System | `guix15` and 4 more | the same paths |

**Their test**, in stage 1, needs no Mondo.  A modelled backup of each guest
that has a dump, and a small one by hand (an os-release and a few names) for
the others, must be refused with this text (proposed), never planned:

`the system is ...; bko-holt can restore it from a BackOtter backup, but Mondo
Rescue can't back up systems of this kind, so this backup can't be complete`

The same for `kinoite44`, `truenas25` and Proxmox, whose os-release says
Fedora or Debian: they must not pass as the plain system.  For Proxmox a second
modelled backup has LVM with thin volumes instead of ZFS; else ZFS alone would
get it refused, and the test would prove nothing.

**Counted**: 19 + 19 + 7 + 16 = 61.  By the column "Mondo", for each system's
first guest: 31 native (19 + 11 + 1), 14 workaround (0 + 8 + 6), 16 no.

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
| Archive | afio or star; gzip, bzip2, lzop, none | unpacked: done.  Stage 2 alternates | lzma; `.xz` of 3.3 |
| Slices | a file cut into pieces | one 300 MB file in each source | damaged slices: exist in `unpack`'s tests |
| Media | one ISO; several; a directory | several ISOs: `ubuntu26-uefi` (2) | missing and mixed media: exist |
| SELinux | labels in the backup | done; `fedora44`, `centos` | star without them: `no_labels` |
| Mondo | 3.2.2 | everywhere | 3.3; 2.x and 3.0 from their source |
| Log | there | everywhere | missing, cut, of an older fdisk |

**Mondo 3.3** isn't released; only a development snapshot was looked at.  Its
records differ for btrfs: a correct mountlist line and scripts that make
subvolumes, but only if `subvol=` comes first in the options (source).  So it
gets fixtures made by its own Mindi, and one restore in stage 7 if it builds
(not counted in the 62).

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

- **Where**: `mondo/tests/model/make.py` and `mondo/tests/model.rs`.
- **Made from the dump**: `mountlist.txt`, `mondorestore.cfg`,
  `i-want-my-lvm`, the log's `fdisk -l`, `df`, `df -i`, `/proc/partitions`,
  `mdstat`, swaps and command line, `/etc/fstab`, os-release, and the names of
  kernels and loaders.
- **From templates**, since a dump doesn't hold them: `mke2fs.conf`, the frame
  of `grub.cfg`, `/etc/lvm/backup/VG`.  The comparison mustn't count what came
  from a template as proof.
- **Mondo's faults are modelled too** (source): device names without a digit
  left out; LVM sizes as whole percents rounded down; a RAID's size as its
  smallest member's; the broken, doubled lines for btrfs subvolumes; an ESP
  that isn't in fstab left out.
- **Calibration**: the model counts for one kind of disks only after a real
  backup of that kind agreed with it.  Ten small real backups in stage 1 give
  that, each with a `bko-holt dump` taken in the same boot, not redacted: the
  three proven guests, and one for each new kind ("Stage 1").  The corpus dumps
  can't serve: their ids and names are made up, and they are from other days,
  with other kernels (seen: debian12's has 6.1.0-54, the fixture 6.1.0-58).
  Compared is the text of each record.  What differs must be on a short list
  with a reason each; a UUID, a kernel or a size may not be on it, as they are
  the same in one boot.
- **Until then** a result of this tier is "uncalibrated" for that kind: btrfs,
  LUKS, RAID, thin volumes, F2FS, and NILFS2 and JFS until stages 3 and 6.  Else
  the model and the parser could share one misreading of Mondo's source and
  agree.
- **Guests without a dump**: 13 that have a cell, marked in the matrix.  They
  get their dump in that cell, so for them tier 2 comes first.
- **Besides**: the sample `mountlist-md.txt`, `mdstat.txt`, `raidtab-md.txt`
  and `mountlist-mpath.txt` of Mondo's own tests (seen, `mondo/test` in its
  source) become inputs for the parsers.
- **Limit**: it tests our reading of Mondo's source, not Mondo.  Wherever
  tier 2 disagrees, the model is corrected.

### Tier 2: records of real Mondo

The real `mondoarchive` runs in the guest.  Its records become a fixture.

- **Where**: `mondo/tests/fixtures/layout/NAME/`, cut by the `cut.py` that is
  there.  NAME is the guest's.  Up to 200 KB each, as now.
- **With each**: `truth.txt`, as today, and `dump.json`, a `bko-holt dump` of
  the guest taken just before the backup.  Not `src.json`: in the trials that is
  fsmeta's list.
- **Cheap form** where no restore is planned: a backup with `-I /etc`.  Mondo
  writes a full mountlist into one of those (real).  The list of names then
  comes from `find` in the guest, and the fixture's README says so.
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
  the ISOs are deleted.  A failure keeps everything.  That directory needs a
  line in `testvm/janitor-rules.tsv`.  The hosts get those rules only from
  `main`, so until the merge the directory is cleaned by hand; the janitor
  leaves what no rule names alone.
- `testvm/holttest1d/judge.py` compares two dumps, and two fsmeta lists (its
  header, seen).  It is called as it is; `testvm/mondo/judge.py` only sorts its
  `DIFF` lines into the classes below.  Not tried.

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

So one fixed set of all these files goes to every guest, with its checksums in
`recipe.sh`, and the recipe is the same everywhere.  For the "workaround: ESP"
systems a wrapper answers Mindi's `mount /boot/efi` by binding the ESP there,
because a new line in fstab would change a record.  Not tried; stage 1 tries it
once.

None of these changes what a record says, but for `mr-parted2fdisk`: the real
one can print another table.  One cell of stage 2 also runs the original and
keeps both texts.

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
  made it.  `mx25`, `mint22`, `zorin18`, `neon24`, `elementary8`,
  `elementary8-luks` and `pop24` had theirs made by the build host's `mkfs`
  (seen, `testvm/make-from-live.sh`).  In all of these but `mx25`, which are
  based on Ubuntu 24.04, the ext4 has two features (`metadata_csum_seed`,
  `orphan_file`) that the `ubuntu24` guests, with the same e2fsprogs, don't have
  (seen).  So the guess will probably be wrong there, in a way no real user
  meets.  `matrix.tsv` notes who made the file systems.
- A guess that is wrong on more than one system in five is looked at by hand:
  either it gets better, or it becomes a question.
- "If wrong" on the page must describe what the wrong ones really did.  The
  sources made to defeat a guess are there to show that.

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
   its own.  A volume counts by its group and name, a PV by its device, as the
   pages have them.  And the text of a guess must have its values even where they
   are the right ones, as the starts are on all three machines; else a text that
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
   A refusal passes only for one of seven reasons (`REASONS` in the test), and
   where one source can't be read, the refusal names it.  A plain machine that
   is called encrypted for want of a file fails the test.
3. An open point that has **no path** (`not_understood`, `encrypted_home`,
   `system_unproven`, `no_labels`, `not_mounted`) excuses no change.  One of the
   undamaged run must still be there, whatever is damaged.  So must one with
   paths, as long as a value it was about is as before.  `disk_left_out` has the
   paths of the fstab lines that are null because of it.
4. The undamaged layouts are held against the machines as bko-holt dumped them,
   with the ids from `truth.txt`: mondo-layout.md, "Tests".  What a dump has and
   a layout never has is listed, with the reason (`NEVER`), and what `load` makes
   in the usual way then, with the usual value (`ORDINARY`: 25 for XFS's
   `imax_pct`, no attributes of a GPT partition).  A guest with another value
   fails until the page or the list says something about it.
5. An undamaged backup has exactly the open points listed for it.  One more is a
   failure too, or the warnings stop being read.
6. All of it on the three fixtures and on eight machines made from them, one
   with an encrypted stick.  One
   pair and one damage in eleven in the normal test, all with `--ignored`.
   "All" is every source
   and pair, and of each file every line, but no more than 150 places to cut it
   and 250 bits to flip.  The fixtures of tiers 1 and 2 join them in stage 1.
7. Fourteen machines that must be refused: LUKS below LVM (four ways of naming
   it), below `/`, `/boot`, `/home/ann` and swap, and open but unused; `/` on
   md, btrfs and ZFS, and a data pool.  Each source of them is taken away, and
   each pair.  Whatever is missing, the result is a refusal, or the page has the
   word: encrypted, RAID, btrfs or ZFS.  At first 7 of the 60,064 runs gave a
   plain layout without a word.  One of 23 pairs in the normal test.  Once, by
   hand, one in three of all sets of **three** missing sources too: about 150,000
   runs, none silent.

The full test had 183,365 runs on 2026-12-23, none silent, in 432 s with the
machine busy with other work.

**The lists.**  Both say why, by source and kind of value, and an entry that no
run of the full test needs is a failure.  A note is enough for one kind: a
`RESUME=` that names no swap of the layout (`not_found`); at worst the first
start waits half a minute.  Nothing at all is said in 26 cases:

| What was done | Value | Why nobody can notice, or needs to |
|---|---|---|
| `conf.d/resume` is missing | `resume` | many systems have no such file, and the restored one hasn't either |
| `mmx64.efi`, `fbx64.efi`, `BOOTX64.EFI` or `BOOTX64.CSV` on the ESP is missing | its line in `esps[].contents`, and that another is its copy | the backup's own list of names is the only one; what isn't in it doesn't come back, and the entry that is made starts without it.  Of any other file there it is told: `efi_shim`, `efi_grub`, `efi_fallback` |
| `/etc/default/grub` damaged, so that the line is gone | `GRUB_ENABLE_CRYPTODISK` | many systems have no such line, the restored file has none either, `load` doesn't use it, and other sources say that no disk was encrypted |
| `/etc/hostname`, `/etc/default/grub`, os-release altered | the name, `GRUB_DISTRIBUTOR`, `version_codename`, `version_id` after the dot | the restored file says the same |
| the log altered | the GPT disk GUID, the options of a mount, the free and reserved blocks of an ext file system | only the log has them.  `df`'s three numbers and `Use%` must still agree |
| the mountlist altered | the UUID of a file system on a volume that fstab and the command line have by its name | nothing looks for it by the UUID |
| `/etc/lvm/backup` altered | ids of the group and its volumes, who made them and when, `max_pv`, the device hint | LVM's file alone has them |

**What can't be noticed** is one class: a value that a single source has, altered
into another that is just as possible there.  A lost one isn't in it: that is
told, also when the line, the file or the section is gone, but for the first
three rows of the table.  Sizes, places, types,
file system UUIDs that something names, features, mount points and what `/` is
on aren't in it either: they have a second source, or it is refused.  fstab's second source is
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
| the image or the modules of a kernel | `kernel_missing` |
| `shimx64.efi` | `efi_shim`; with GRUB gone too, `efi_fallback` |
| `grubx64.efi` or `grub.cfg` beside shim | `efi_grub` |
| all files of `/boot/loader/entries`; one of them | `no_entries`; the note `no_entry` |
| `/etc/os-release`, damaged or gone, where the copy in `/usr/lib` can be read | `os_release_copy`, and the grade says that the system isn't sure |
| the log's mounts and `df`, both | `not_mounted`: whether something was mounted by hand isn't known |
| what a machine was encrypted with, or on RAID, btrfs or ZFS, in 7 pairs of sources | refused |
| `/etc/lvm/backup`: LVM's host, time and version, and where the volumes lie, were made up without a word | `lvm_uuids`, `lvm_layout` |
| single lines of `/etc/lvm/backup` (`max_pv`, `creation_host`, a PV's `device`) | refused |
| a digit in a row of `df` | the row isn't used |
| `/etc/default/grub` cut off inside a command | the line isn't understood |
| `/etc/selinux/config` gone, or its word damaged, in a backup without labels | `no_labels` stays |
| a second copy that can't be read (Mondo's of fstab and `mke2fs.conf`, `/etc/mdadm.conf`) | in the note `not_read` |

**That it bites** was tried with faults put in one at a time and taken out
again, each time with the normal test: the path of `not_known` for swaps
dropped; the text of `starts` made constant; every file that can't be read
taken for one that isn't there; `encrypted_home` left out without a log.  Each
made one to four of the four tests fail.  The second passed at first: the
guessed starts are the right ones on all three machines.  Hence the last
sentence of 1.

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
| HARNESS | our scripts | the test |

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
no fixture.  `layout` takes its grade line from the same file, so page and tests
can't differ.  Built in stage 0.  A row has a guest's disks too, from its dump
where there is one, and whether Mondo can make a backup there.  Its column
`expect` is this section's "Today" and isn't tested before stage 1.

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

- **Real records first**, ten backups with `-I /etc` and nothing restored:
  `debian12`, `ubuntu24-uefi` and `rocky10-lvm` for the calibration;
  `debian13` (btrfs), `mint22` (F2FS), `ubuntu24-luks`, `debian13-hostile` (key
  file), `ubuntu26-raid`, `rocky10-thinlvm`, one of each new kind, before any
  code is written for it; and `endeavouros-grub`, whose ESP is at `/efi`, to
  see whether the way round Mindi's check works.  They also show whether Mindi
  finishes with F2FS as `/`.
- **Code**: `make.py`, the comparison, the calibration; Proxmox, TrueNAS and MX
  recognised.
- **Done when** the calibration holds; each guest with a dump gives the result
  in its row, or the row is corrected; and there is a first table of how often
  each guess is right, without those for ext and XFS features.
- **Time**: 10 small backups, 3 h.  **Needs**: OK for the runs.

### Stage 2: the 19, plain disks

- **Cells**: `mx25`, `debian13-4kn`, `ubuntu26-uefi`, `neon24`, `elementary8`,
  `devuan6`, `kali`, Mint and Zorin with ext4, `debian13-old`, `rocky10-old`.
  Records only: `rocky10`.
- **Code**: `testvm/mondo/`; `os_unknown` and `reference` as in the table;
  what the cells turn up.
- **Done when** all eleven pass.  Then 11 of the 19 are proven: Debian 12 and
  Rocky 10 (before), Ubuntu 24 (before) and 26, Debian 13 (by `debian13-4kn`,
  not by `mx25`), Mint, Zorin, neon, elementary, Devuan, Kali.
- **Time**: 11 cells, 6 h.  **Needs**: OK for the runs; decision 6; approval of
  the output.
- **Order**: `debian13-4kn` first: small, and it times the recipe.  Then
  `elementary8`: big, and FAT and LVM together, listed as not proven.  After
  these two the estimates are made again, before the rest is promised.

### Stage 3: btrfs, F2FS, NILFS2

- **Cells**: `debian13`, `debian13-sv`, `fedora44`, `fedora44-uefi`, `mint22`,
  `zorin18`.
- **Code**: subvolumes from fstab's `subvol=` and the mounts, checked against
  the names; the default subvolume guessed as the top one, unless the command
  line has no `rootflags=subvol=`; compression left to the mount options.
  Snapshots, quotas and more devices aren't recorded (source): `loss`.  mkfs
  defaults for F2FS and NILFS2.
- **Done when** all six pass, and Fedora 44 is proven: 12 of 19.
- **Time**: 6 cells, 3 h.  **Needs**: approval of the output: a new kind.

### Stage 4: encrypted disks

- **Cells**: `ubuntu24-luks`, `ubuntu26-luks`, `lubuntu2604`, `linuxlite82`,
  `kubuntu2604`, `elementary8-luks`, `tuxedo`, `alma`, `centos`, `nobara44`,
  `ultramarine45`, `fedora45`, `debian14`, `debian13-hostile`.
- **Code**: the container as above; crypttab and command line; a left-out data
  pool, whose files `unpack` must then leave out and list, not write into the
  root file system.
- The harness gives `load` its key file, and types the passphrase when the
  restored system starts, so these cells go first in any mixed run.
- `kubuntu2604` and `ultramarine45` need stage 3's btrfs too.  Five of these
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
- **Done when** as in stage 6.
- With systemd-boot alone, as recommended: Pop!_OS, Solus and AerynOS, 3 cells,
  2 h, and 41 systems taken in all.
- **Time**: 7 cells, 5 h.  **Needs**: decision 2; approval by loader.

### Estimates

| Part | Minutes | Basis |
|---|---|---|
| Mindi | 1.5 | the logs of `ubuefi` and `rlvm` |
| packages and building Mondo | 8 | a guess: never timed |
| dump; the restored system's boot and dump; the rescue VM | 4.5 | `estimates.tsv`: bko-holt's whole own test takes 2.65 for `debian12`, 9.13 for `mint22` |
| fsmeta twice, second boot | 3 | a guess |
| **for every cell** | **17** | the sum |
| writing the backup, for each GiB used | 2.5 | 2.0 on `debian12` (1.5 GiB in 3), 2.8 on `rlvm` (1.8 GiB; 6.6 with Mindi), at most 2.2 on `ubuefi` (5.0 GiB; 12.4 with Mindi and its retries) |
| unpack, check and the rest, for each GiB used | 1 | unpack 14 to 131 s |

A cell is 17 minutes and 3.5 for each GiB used: 19 for `debian13-4kn` (0.6 GiB),
46 for `neon24` (8.2).  A RAID cell counts 10 more.  Used space is from the
dumps, or the size of the guest's image; for Nobara 44 and Fedora 45 it is a
guess.  Compressed btrfs holds more than it shows.  A backup of stage 1 without
a restore counts 17.  Mondo built once for each family and kept would save most
of its 8 minutes.

**Room.**  A cell needs what HoltTest1 needs for that guest
(`testvm/holttest1d/ram-sizes.tsv`, seen: 2 to 24 GiB) and the ISOs besides, as
Mondo needs the archives and the finished ISO at the same time: this broke the
`ubuefi` trial (seen, its log: an ISO of 3.3 GiB, 2.5 free).  An ISO was 0.7 to
0.9 of the used space.  A backup in ISOs of 2 GB may need less (not tried).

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

**Approvals.**  The user approved on 2026-12-22 what the restores write now.
Stages 2 to 7 each add a kind of output, and each needs its own approval, with
the fsmeta comparison in hand.

### Not settled

- Whether Mondo builds and runs on musl, and on any system but the three.
- Whether the way round Mindi's `/boot/efi` check works: read, not run.
- Whether Mindi finishes on a system with F2FS, NILFS2, JFS or ZFS as `/`.  It
  has no refusal for them (source).  Stage 1 shows it for F2FS.
- Where Rocky's `isolinux.bin` came from in the trial, and whether EL10 ships
  syslinux at all.
- Whether the readable files of an unlocked eCryptfs home are in a Mondo
  backup, as we think.
- Which distributions ever had official packages.
- Whether each Linux dump holds enough for the model.
- Whether a copy of `ht1.sh` is less work than new scripts.  An hour's look at
  the start of stage 2 tells.
- Whether an answer can choose a new partition table where GRUB has no room.
