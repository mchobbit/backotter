# The guided Mondo restore: how its four parts fit together

Status: version 1, 2026-12-29.  The design is mondo-guided.md; the user approved building its
version 1 with every recommended choice (D1 to D14).  This paper fixes what passes between the
parts, so that each can be written and tested without the others.  Where it differs from the design,
the last section says so.

| Part | File | It |
|---|---|---|
| the search | `bko-store scan --mondo`, `bko-store release --mondo` | finds media, mounts them read-only, lets them go |
| the guide | `bko-mondo-guide` | decides from data, and makes the texts of the screens |
| the command | `bko-stick-mondo` | asks, runs the programs in their order, keeps the log |
| the way in | `/usr/lib/backotter/console` | a line in the first notes, and an item in the menu |

The programs that restore are `bko-mondo` and `bko-holt`, unchanged.

Words: `W` is the run folder (section 4).  "null" and "true" are JSON's.  A **node** is a device's
path by the kernel's name, such as `/dev/sdb`.

---

## 1. Rules for all parts

1. Only `bko-stick-mondo` starts a program that writes to a disk, and only
   `bko-holt load ... --commit` and `bko-mondo unpack`.  The search only mounts read-only.  The
   guide mounts nothing and writes no file.
2. A document has `format` and `schema` (1).  A reader refuses another `format` or a higher
   `schema`, and passes over fields that it doesn't know.
3. **What isn't understood stops the run.** That is an exit code not listed here, output that isn't
   the JSON that was expected, a word in `next` that the command doesn't know.  Before ERASE the
   command then says that nothing was erased, and ends.  After ERASE it shows screen F.
4. Text from a backup or a disk goes to the screen only through the guide.  The guide takes out
   control characters and anything else that isn't printable (a byte that isn't UTF-8 becomes `?`),
   and cuts a name after 60 characters with `...`.  Paths that are given to a program are never
   changed so.
5. No line of a screen is wider than 80 columns.  A longer path has a line of its own and is folded.
6. Sizes on screens: as `lsblk` writes them for this computer's disks (`931.5G`), as `bko-mondo`
   writes them for the old computer's (`16 GiB`).
7. Python: 3.11 or newer, the standard library only.  The image has 3.14.
8. Both Python programs can be loaded as a module by a test (`SourceFileLoader`), as `bko-store` is
   now.  Places they read are constants at the top, one a line and in quotes (`SYS_BLOCK`,
   `DEV_DISK`, `UDEV_DATA`, `MOUNTINFO`), which a test sets.  `bko-stick-mondo` has the paths of the
   programs it runs as constants in the same way (`HOLT`, `MONDO`, `STORE`, `GUIDE`, `STACKSPY`,
   `RUNS`).  A test of the whole command changes these lines in a copy.  No variable of the
   environment changes which program is run or which disks are seen.
9. A decision that could have gone the other way has a marker above its line
   (`testvm/list-decisions`).  These names are given out here, so that no two parts use one name
   with two texts.  The user's, all of 2026-12-29: `mondo-two-words` (D2), `mondo-read-before-erase`
   (D3), `mondo-no-smaller-disk` (D5), `mondo-no-usb-target` (D6), `mondo-damaged-word` (D7), in the
   guide; `mondo-menu-item` (D1) in the console.  "Default, not asked.": `mondo-new-room-from-1-gib`
   and `mondo-no-entry` in the guide, `mondo-fat-utf8` and `mondo-ntfs-loop` in `bko-store`,
   `mondo-dry-run` in the command.

---

## 2. The search: `bko-store scan --mondo`

```
bko-store scan --mondo [--base DIR] [--exclude-disk DISK]... [--json]
bko-store release --mondo [--base DIR] [--keep PATH]...
```

| Option | Meaning |
|---|---|
| `--base DIR` | where it mounts.  Without it `/run/bko-store/mondo` |
| `--exclude-disk DISK` | a disk that isn't looked at, by its node or name: the BackOtter stick.  May be given more than once.  A partition's name means its disk.  A name that no disk has now (the stick was pulled) is told on standard error, and is no fault |
| `--keep PATH` | a medium's `mounted_at`: it stays mounted, and so does the file system it is on |
| `--json` | taken and changes nothing, as for `scan` |

`--mondo` with `--no-mount` is a usage error.

The base is **below** `/run/bko-store`, so the other tools' search passes over these mounts
(`foreign` in `bko-store`) and their `release` leaves them alone.  `BKO_STORE_BASE` isn't read: only
one `bko-stick-mondo` runs at a time (`stick_lock`).

| Exit | Meaning |
|---|---|
| 0 | it looked at everything it could, also if it found nothing |
| 1 | it couldn't work: `lsblk` failed, the base can't be made, or a mount of an earlier search is still in use.  The reason is on standard error, and nothing on standard output |
| 2 | usage |

On standard error it writes one line for each file system as it starts on it,
`bko-store: looking at NODE`, for the log.  The command doesn't read them.

### What it does, in this order

1. Everything an earlier search left below its base is released, as by `release --mondo`.
2. `lsblk` as `scan` calls it, and the same walk.  Kinds: those of `KINDS`, and `rom`.
3. **Excluded** are `--exclude-disk`'s disks, what isn't a real disk (`zram`, `ram`, `nbd`: no
   `/sys/block/NAME/device`), and loop devices, each with all that is on them.  That includes a
   volume that is only partly on such a disk.  They aren't in the document, with one exception: a
   btrfs that is also on an excluded disk is in `not_looked_at`, as `copy`.
4. Each file system once: a btrfs by its UUID, and a copy of one as `scan` does it.  A btrfs seed
   counts as part of the btrfs built on it, if that one has a medium or was mounted already.  A
   disk that has an ISO 9660 or UDF itself and also a partition with the same UUID is looked at
   once, as the disk.
5. Each is mounted at `BASE/fs/NAME` (`NAME`: the last part of the node), with the options below.  A
   file system that is mounted already, but not below `/run/bko-store`, is bound there:
   `mount --bind`, then `mount -o remount,bind,ro,nodev,nosuid,noexec`.  The search sees what that
   mount shows.  With several such mounts it takes one of the whole file system before one of a part
   of it.  If another mount hides it, that is `mount_failed`.  A btrfs of which only a subvolume is
   mounted is mounted at `BASE/fs/NAME` once more, whole, with `ro,subvolid=5,nodev,nosuid,noexec` (the
   kernel takes no other `rescue=` for a btrfs that is mounted).  If that fails, or for a part of
   another file system, the part is searched, and it is in `not_looked_at` as `partial`.
6. It looks for media: the top folder, and folders up to 4 levels below it.  `/a/b/c/d/x.iso` is
   found, `/a/b/c/d/e/x.iso` isn't.  Folders in the order of their names, the higher ones first.  No
   symbolic link is followed, and no other mount is entered (a btrfs subvolume is).  If there are
   folders further down, `limits` says so: nobody looked into them.
   - a folder with a readable `archives/THIS-CD-NUMBER` is a medium.  What is below it isn't looked
     at;
   - each regular file whose name ends in `.iso`, in upper or lower case, is mounted at `BASE/iso/N`
     (N from 0) with `ro,loop,nodev,nosuid,noexec`, as `iso9660`, and if that fails as `udf`.
     Without `archives/THIS-CD-NUMBER` it is unmounted at once, and N is used again;
   - after 200 such files on one file system it opens no more of them there, and says so in `limits`.
     It still looks for folders that are media, which costs no mount.
7. A file system without a medium is unmounted.

| File system | Options, with `nodev,nosuid,noexec` |
|---|---|
| ext2 | `ro,loop` |
| ext3, ext4 | `ro,noload,loop` |
| XFS, F2FS | `ro,norecovery,loop` |
| btrfs | `ro,rescue=nologreplay,subvolid=5` |
| exFAT, ISO 9660, UDF | `ro` |
| FAT | `ro,utf8` |
| NTFS | `ro,loop` |

`scan` without `--mondo` keeps `RO_OPTS` as it is.

`archives/THIS-CD-NUMBER` is read as `bko-mondo` does: at most 4 KiB, not through a symbolic link,
a whole number from 1 to 4294967295 with white space around it taken off.  Otherwise it is no medium.

### The document

```json
{"format": "bko-store-mondo", "schema": 1,
 "base": "/run/bko-store/mondo",
 "drives": 1,
 "disks": [
  {"name": "/dev/sdb", "type": "disk", "model": "WD Elements", "serial": "WX1234",
   "size_bytes": 2000398934016, "tran": "usb"}],
 "looked_at": [
  {"device": "/dev/sdb1", "fstype": "ext4", "label": "backups",
   "uuid": "0a1b2c3d-0000-4000-8000-000000000001", "size_bytes": 2000397795328,
   "disks": ["/dev/sdb"], "how": "mount", "iso_files": 3, "media": 3}],
 "not_looked_at": [
  {"device": "/dev/sda3", "fstype": "crypto_LUKS", "label": null, "size_bytes": 499000000000,
   "disks": ["/dev/sda"], "code": "encrypted", "why": "encrypted, not looked at"}],
 "limits": [
  {"device": "/dev/sdc1", "what": "iso_files", "max": 200}],
 "bad_isos": [
  {"device": "/dev/sdb1", "path": "/old/half.iso", "why": "wrong fs type, bad option, bad superblock",
   "size_bytes": 441061376}],
 "media": [
  {"id": 0, "kind": "iso_file", "device": "/dev/sdb1", "fstype": "ext4", "label": "backups",
   "disks": ["/dev/sdb"],
   "folder": "/backups", "name": "mondorescue-1.iso",
   "size_bytes": 882122752, "mtime_ns": 1766836200000000000,
   "mounted_at": "/run/bko-store/mondo/iso/0", "fs_mounted_at": "/run/bko-store/mondo/fs/sdb1",
   "loop": "/dev/loop3",
   "number": 1, "last": false,
   "serial": "0a7e50a9250b06f0d842049d40b764071c102a96...word.",
   "hostname": "deb13", "made": "Sun Dec 27 11:35:28 UTC 2026", "records": true}]}
```

| Field | What |
|---|---|
| `drives` | how many optical drives the computer has, with or without a disc |
| `disks` | each disk that is named anywhere in this document, once, as `lsblk` has it.  `type` is `disk` or `rom` |
| `*.disks` | the nodes of **all** disks a file system is on: below LVM and RAID, and every member, seed and copy of a btrfs, as `bk_disks` in `bko-stick-restore` finds them |
| `looked_at[].how` | `mount`, or `bind` for one that was mounted already |
| `looked_at[].iso_files` | how many `.iso` files it opened |
| `not_looked_at[].code` | `encrypted` (LUKS, BitLocker), `lvm` (a physical volume with no active volume; or with some, if others of its group aren't active, or LVM can't tell), `raid` (a RAID member that isn't in an active array), `zfs`, `no_driver` (the kernel can't mount this type), `type` (a file system the search doesn't know), `copy` (a copy of a btrfs), `mount_failed`, `read_failed`.  Swap, what `lsblk` finds nothing on, and an opened container (its content is looked at) aren't listed.  With `read_failed` the file system is in `looked_at` too: a part of it couldn't be read, and the rest was looked at.  `partial` is the same for a file system of which only the mounted part was seen |
| `not_looked_at[].why` | one line for the screen |
| `limits[].what` | `iso_files`: more than `max` files.  `folders`: there are folders more than `max` levels down |
| `bad_isos` | an `.iso` file that couldn't be mounted, or whose `archives/THIS-CD-NUMBER` couldn't be read, with its size.  One that isn't Mondo's isn't listed |

Each of `media`:

| Field | What |
|---|---|
| `id` | its place in this list, from 0 |
| `kind` | `iso_file`; `folder` (a folder, or a file system's top, with a disc's content); `disc` (in a drive); `written` (an ISO file written to a disk or partition) |
| `folder` | the folder it is in, from the file system's top: `/` or `/backups`.  For kind `folder` the folder **above** the medium's own.  null for `disc` and `written`, and for a file system whose top is the medium |
| `name` | the file's or folder's name.  null where `folder` is null.  A byte that isn't UTF-8 is a surrogate (`surrogateescape`), so writers use ASCII JSON |
| `size_bytes`, `mtime_ns` | of the ISO file, else null |
| `mounted_at` | what `bko-mondo --media` gets |
| `fs_mounted_at` | the mount that the medium's file system has.  The same as `mounted_at` for `disc` and `written` |
| `loop` | the loop device of the ISO file, else null |
| `number` | of `archives/THIS-CD-NUMBER` |
| `last` | true if there is no `archives/NOT-THE-LAST` |
| `serial` | `archives/SERIAL-STRING` without white space at its ends (at most 4 KiB), null without one.  This and the next two can have surrogates, as `name` |
| `hostname` | the first line of `HOSTNAME` at the medium's top, at most 255 bytes, else null.  Mondo puts it on every medium |
| `made` | `datestamp` in `tmp/mondorestore.cfg` of `images/all.tar.gz`, as it is written there, else null.  Only the first 256 MiB of what is packed in it are read.  Any fault gives null |
| `records` | true if `images/all.tar.gz` is there, also if it can't be read |

**An LVM group of which only some volumes are active.**  `lvs --readonly` gives each volume of the
group with the node that it has when it is active (`lv_dm_path`), and `lsblk` the nodes that are there.
A pool isn't counted: its volumes show what is in it.  `pvs --readonly` says which group a physical
volume is of.  If either doesn't name the group, it is `lvm` as well.  The active volumes are searched
all the same.

The search doesn't put media together and judges none.  That is the guide's part (`group`).

### `release --mondo`

It unmounts first what is at `BASE/iso/*`, then what is at `BASE/fs/*`, and takes the empty folders
away.  A file system is kept if a `--keep` path is at or below its mount, or if the ISO file of a
kept medium is on it (the loop device's `backing_file`).  One line each on standard output, as
`release` has it now:  `released TOP`, `kept TOP`, `busy TOP: WHY`.  Exit 1 if one is busy, else 0.

After a choice the command calls it with `--keep` for each medium of the chosen backup.  At the end
of a run that restored, or stopped before ERASE, it calls it without.  Screen U keeps the media.

---

## 3. The guide: `bko-mondo-guide`

```
bko-mondo-guide WORD [ARGUMENTS]
```

| Exit | Meaning |
|---|---|
| 0 | the answer is on standard output |
| 1 | a file can't be read or isn't what it should be: `bko-mondo-guide: ...` on standard error |
| 2 | usage |
| 3 | only `answer`: the typed text is none of the answers |

An exit of 0 says only that there **is** an answer.  What it says is in `next`.

### The document of a word

Every word but `facts` (a document of its own) and the ones that print text (`get`, `show`,
`answer`, `list`, `limits`, `systems`) prints one JSON document:

```json
{"format": "bko-mondo-guide", "schema": 1, "word": "guesses", "next": "accept",
 "screen": ["Mondo didn't write down everything.  BackOtter filled in 5 points:", ""],
 "prompt": "> ",
 "answers": [{"key": "accept", "do": "accept", "value": null},
             {"key": "d", "do": "details", "value": null},
             {"key": "q", "do": "stop", "value": null}],
 "again": "Type accept to go on, d for the details, or q to stop:"}
```

| Field | What |
|---|---|
| `next` | what the command does now.  Each word's list is below |
| `screen` | the lines to show, without a line's end.  Empty if there is nothing to show |
| `prompt` | what stands before the cursor, or null if nothing is asked |
| `answers` | what can be typed.  `key` "" is Enter alone.  `key` null takes any text that no other key took: one line of 1 to 200 printable characters.  `do` says what it means, `value` is what it chooses |
| `again` | the line after an answer that isn't one of these.  The command puts `You typed: ...` before it |

Keys are compared exactly.  Where a capital letter is meant as well, there is an entry for it.  `q`
is in every list that isn't for after ERASE.  Its `do` is `stop`.

A document can have more questions in it (`questions`, `warning`): each is an object with `screen`,
`prompt`, `answers` and `again`.

### Words for the shell

| Word | Output |
|---|---|
| `get FILE FIELD` | a field's value.  `FIELD` is a path with dots, and numbers for lists: `chosen.media_dirs`, `questions.0.name`.  A list of plain values: one a line.  true and false: `yes` and `no`.  null, an empty list or no such field: nothing.  An object: exit 1.  A value with a line's end in it: exit 1 |
| `show FILE [FIELD]` | the lines of `screen` of the document, or of the object at `FIELD` |
| `answer FILE TYPED [FIELD]` | `DO`, a tab, `VALUE` (empty for null), a line's end.  Exit 3: no such answer |
| `list FILE` | of `check.json` or `unpack.json`: every item of `incomplete`, one a line: `CODE`, two spaces, the path (without one `set N`), two spaces, the text.  Before them `N not listed` if `unlisted` isn't 0.  Then the same for `notes`, then `check_now` with `what` and `risk` |
| `kernel-errors --dmesg FILE --since SECONDS --disk NODE...` | the lines of the kernel's log with an error of one of these disks or of a partition of them, from SECONDS after the start on.  None: nothing.  The command asks it for the target after a failed step (`cause` is `target` then), and for the backup's disks before it leaves out a second read |

So the command needs no JSON of its own.

**Words that let something be written.** `accept`, `damaged` and `ERASE` are constants in the
command too.  It goes on only if the typed text is that constant **and** `answer` gives `accept`,
`damaged` or `erase`.  A mistake in one of the two programs alone can't take another word for ERASE.

### `facts [--systems FILE]`

What the disks are now.  It starts `lsblk` and `pvs --readonly`, and reads `/dev/disk/by-id` and
`/sys`.  It opens no disk.

```json
{"format": "bko-mondo-facts", "schema": 1,
 "disks": [
  {"name": "/dev/nvme0n1", "by_id": "/dev/disk/by-id/wwn-0x0025", "model": "KINGSTON NV2",
   "serial": "50026B", "wwid": "eui.0025", "size_bytes": 1000204886016, "sector": 512,
   "tran": "nvme", "usb": false, "read_only": false, "real": true,
   "table": {"type": "gpt", "id": "6f3c0a52-0000-4000-8000-000000000001"},
   "contents": [
    {"device": "/dev/nvme0n1p2", "type": "part", "fstype": "ext4", "label": "data",
     "uuid": "0a1b2c3d-0000-4000-8000-000000000002",
     "partuuid": "0a1b2c3d-0000-4000-8000-000000000003",
     "size_bytes": 999000000000, "system": "Debian GNU/Linux 13 (trixie)",
     "group": null, "also_on": []}]}],
 "probe": ["/dev/nvme0n1p2"]}
```

| Field | What |
|---|---|
| `disks` | every device of `lsblk`'s type `disk`, in its order.  No loop device and no optical drive |
| `by_id` | the link that `bko-holt` would name (`by_id` in `holt/src/load/target.rs`): one of the whole disk, the first that starts with `wwn-`, else one with the serial number in it, else the first; null without one |
| `usb` | true for `tran` `usb` and for `mmcblk*`: `find_disks`' rule (DECISION usb-disks-are-external) |
| `real` | `real_disk`'s rule: `/sys/block/NAME/device` is there |
| `contents` | the disk itself if it has a file system or is a member of something, and everything below it in `lsblk`'s tree |
| `group` | the name of the LVM group, array, btrfs or pool that this member belongs to, else null |
| `also_on` | the other disks that this group is on |
| `system` | from `--systems`, else null |
| `probe` | ext, XFS and btrfs devices that aren't mounted: what the command gives to `os_of` |

`--systems FILE`: lines `DEVICE`, a tab, `NAME`, which the command made with `os_of`.  So a list of
disks is made in two calls: `facts`, `os_of` for each of `probe`, `facts --systems`.  The command
leaves out devices of the disks that hold media (they are mounted) and of the stick.

If `pvs` isn't there or fails, groups are told by `lsblk`'s tree alone.  Then `group_unknown` is true
for each physical volume whose disks it didn't name, and the ERASE screen says so.

### `group SCAN [--backup KEY]` : screens 1 and 2

`SCAN` is `scan --mondo`'s document.  The answer is kept as `W/found.json`.  Besides the common
fields:

```json
{"scan": {"format": "bko-store-mondo", "schema": 1},
 "backups": [
  {"key": "3f9a0c11d2e4", "hostname": "deb13", "made": "Sun Dec 27 11:35:28 UTC 2026",
   "serial": "0a7e50a9250b06f0d842049d40b764071c102a96...word.",
   "state": "complete", "count": 3, "here": [1, 2, 3], "missing": [], "more_after": null,
   "twice": [], "copy_of": null, "kind": "iso_file",
   "places": [{"device": "/dev/sdb1", "folder": "/backups", "disks": ["/dev/sdb"]}],
   "media": [0, 1, 2],
   "media_dirs": ["/run/bko-store/mondo/iso/0", "/run/bko-store/mondo/iso/1",
                  "/run/bko-store/mondo/iso/2"],
   "disks": ["/dev/sdb"]}],
 "chosen": null,
 "held_disks": ["/dev/sdb", "/dev/sdc"],
 "doubts": [{"disk": "/dev/sda", "what": "sda3 (encrypted, not looked at)"}]}
```

| Field | What |
|---|---|
| `scan` | the whole document of the search |
| `state` | `complete`; `missing` (a number isn't there, or the last one isn't: then `more_after` is the highest number that is there); `twice` (one number twice in one folder); `not_last` (a medium says that it is the last, and there are higher ones) |
| `count` | how many media the backup has.  null if that isn't known |
| `twice` | `{"number": 2, "names": ["a-2.iso", "b-2.iso"]}` |
| `copy_of` | the `key` of an earlier entry with the same `serial`, else null |
| `media`, `media_dirs` | in the order of their numbers.  Each of `media_dirs` gets a `--media` of its own |
| `disks` | the disks of this backup's media |
| `held_disks` | the disks of **every** medium in the document, also of incomplete and single ones |
| `chosen` | the backup that `next` is about, for `one`; else null |
| `doubts` | what on each disk the search couldn't see: `not_looked_at`, `limits`, and `bad_isos` that aren't empty files.  It stands with the disk on screens 5 and 7 and in `places`: "It can hold a Mondo backup that wasn't seen: ...".  Of a limit `folders` the entry also has `folders`, the number, and the text is a sentence of its own: "It was searched for a Mondo backup only up to 4 folders down."  Nearly every system disk has that.  The last search that saw the disk counts.  A disk that no search saw has "It wasn't searched for a Mondo backup." |

Which media belong together:

1. Media with the same `serial`, in the same folder of the same file system, are one backup.
2. A backup that has parts in several folders and is whole in none of them is put together from all
   of them, if no number is there twice.  If one is, each folder stays an entry of its own.
3. Media without a `serial` belong together if they are in the same folder and their names are the
   same before the number (`x-1.iso`, `x-2.iso`).  A disc or folder without one is an entry of its
   own.
4. Discs, and ISO files written to disks, count as one folder.

`key` is made from the serial and the places (file system UUID or device, and folder), so it is the
same after another search of the same disks.  Order of the list: the file systems' order in the
search, then the folder; a copy comes after its first.

| `next` | When | What the command does |
|---|---|---|
| `one` | one complete backup and no other entry; or `--backup KEY` is there and complete | on to step 2 with `chosen` |
| `several` | one or more complete ones, and others | asks; `do` `backup`, `value` the key; then `group SCAN --backup KEY`.  Entries that aren't complete stand below the list with what is missing, and have no number |
| `incomplete` | there are entries, and none is complete | screen 2; `do` `look` or `stop`.  With several entries, one after the other |
| `discs` | as `incomplete`, and all its media are discs, and `drives` is 1 | the text of the design's "Discs"; `do` `look` or `stop` |
| `none` | no medium | the text for none; `do` `look`, `limits` or `stop` |
| `gone` | `--backup KEY` isn't there or isn't complete | the text; `do` `look` or `stop` |

`screen` begins with the lines for what was looked at and what wasn't, in every case but with
`--backup`.

### `layout-said OUT --exit N [--systems FILE] [--asked]` : step 2

`OUT` is the output of `bko-mondo layout ... --json`, `N` its exit code, `FILE` that of
`bko-mondo systems --json`.  `--asked`: the command line had answers of the person's.

| `next` | When | What the command does |
|---|---|---|
| `check` | 0 or 4 with a layout | step 3 |
| `system` | 3, `os_unknown` | asks; `do` `set`, `value` `os=ID:VERSION`; step 2 again |
| `questions` | 3, `needs_answer` | asks each of `questions`.  Each has `name`; `do` `text`, and the typed text is the value.  `--set NAME=TEXT` for each, then step 2 again |
| `again` | 2, `usage`, with `--asked` | shows the text, and asks the last questions again |
| `media` | 3 with a code of the media (below) | the text, and what helps; `do` `look` or `stop` |
| `cannot` | any other 3 | the word `cannot` with `reason`: screen U |
| `stop` | anything else | shows it and ends |

`reason` has the program's text, and `code` its code.  The codes of the media: `not_a_medium`,
`medium_missing`, `medium_twice`, `mixed_backups`, `no_records`, `set_missing`, `set_twice`,
`differential`, `media_type`, `unknown_suffix`, `slice0`, `unreadable`.  The answers are kept in the
file `answers`, one `NAME=TEXT` a line, and go to every later `layout` call that makes a file, and
to no other.

### `describe CHECKED --found F --booted bios|uefi` : screen 3

`CHECKED` is the output of `bko-mondo layout --check W/layout.json ... --json`.  `next` is always
`ask`; `do` is `yes` or `no` (Enter is `no`).  After `no` the command goes back to the list if there
were several backups, else it stops.  `warning` is null, or the question about BIOS and UEFI, asked
after `yes`; its `do` are `yes` and `no`.

What starts the machine: with BIOS the disk whose `boot_code` isn't null; with UEFI the disk of the
first of `boot.esps`.  If neither is there, no disk is said to.

### `guesses CHECKED` : screen 4

`next` is `none` (`accepted` is true or `layout.mondo.open` is empty) or `accept`; `do` is `accept`,
`details` or `stop`.  After `details` the command shows `W/layout.txt` and asks again.  `points` is
the number of points.  Every point of `open` is on the screen: with a plain line if its code has
one, else with its `what`.  A level that isn't known stands under `stop`'s heading.

### `disks CHECKED --facts F --found G... --stick DISK [--pick OLD=NODE[,FIT]]... [--no-entry]` : screen 5

It asks for one thing at a time.  The command calls it again with what was chosen so far.  `--found`
is given for **each** search of this run (`found.json`, `found-2.json`), so a disk that once showed
a Mondo medium stays held.  `--stick` may be missing (a system started from a disc).

| `next` | When | What the command does |
|---|---|---|
| `disk` | an old disk has no pick | asks; `do` `disk`, `value` the node; adds `--pick OLD=NODE` |
| `room` | the last pick is at least 1 GiB larger than the old disk, and a place of `room` has `fit` for it | asks; `do` `room`, `value` the `fit` words or `unused`; the pick becomes `OLD=NODE,FIT` |
| `done` | every old disk has a pick | keeps the answer as `W/choice.json` |
| `none` | no disk can be offered, or fewer than are needed | shows it; `do` `look` or `stop` |

`about` is the old disk that is asked for.  `do` `back` drops all picks; it is there from the second
question on.  With `next` `room` left out for lack of `fit`, the next screen begins with "The new
room stays unused", and why.  Exit 2: a pick that isn't one of the disks offered.

The old disks are `layout.storage.disks[]`.  A disk is in `offered` or in `refused`, with the first
reason that fits:

| Order | `code` | When |
|---|---|---|
| 1 | `stick` | it is `--stick` |
| 2 | `backup` | it is in `chosen.disks` of the last `--found` |
| 3 | `medium` | it is in `held_disks` of any `--found`, or has the same model, serial number, WWID and size as a disk that was |
| 4 | `read_only` | the kernel can't write to it |
| 5 | `usb` | it is on USB, or an SD card |
| 6 | `twin` | another disk, held or not, has the same size, model, serial number and WWID; none counts as the same as none |
| 7 | `sector` | another sector size than the old disk's |
| 8 | `smaller` | smaller than the old disk, by any number of bytes |
| 9 | `taken` | picked for another old disk |

A disk that isn't `real`, or has the size 0, is in neither list, as `find_disks` leaves it out.

With `done`:

```json
{"picks": [{"old": "vda", "old_bytes": 17179869184, "disk": "/dev/nvme0n1",
            "by_id": "/dev/disk/by-id/wwn-0x0025", "disk_bytes": 1000204886016,
            "larger_by_bytes": 983025016832, "fit": "vda=fill", "fit_for": "/ (ext4 on vda3)"}],
 "targets": ["/dev/nvme0n1"],
 "load_options": ["--map", "vda=/dev/disk/by-id/wwn-0x0025",
                  "--only-disk", "/dev/disk/by-id/wwn-0x0025",
                  "--erase", "/dev/disk/by-id/wwn-0x0025",
                  "--fit", "vda=fill"]}
```

`firmware` is the layout's (`uefi` or `bios`).  With `--no-entry`, `no_entry` is true and `load_options`
ends with `--no-nvram`, `--removable`: no start entry is made in the firmware.  The command
gives it only for a layout with UEFI.

`load_options` is the **only** place where these options are made.  The command writes it to
`W/options`, one argument a line, reads that file before each `load`, and adds nothing but the
stage, `--commit`, `--json` and `--expect-plan`.  A disk without a `by_id` stands there by its node.

### `still-chosen --checked D --choice C --before F0 --facts F --found G... [--stick DISK] [--after-erase] [--erased yes]` : steps 9 and 11a

Whether the chosen disks are still those that they were in `F0`: before step 9 the facts of the choice,
in step 11a those of the ERASE screen.  `next` is `same` or `changed`, with `changed` (one line each)
and `cause`: `target` if each of the changes is a disk that is gone or read-only now, else `other`.
Compared are all fields of each chosen disk, and what is on the disk and its partitions, but not the
volumes in them, nor what is mounted.  Then the rules of the table above are asked again.  With
`--after-erase` its table, its content and its link in `/dev/disk/by-id` don't count.

`--erased yes`, here and at `check`, `confirm` and `same-disks`: this run has erased a disk before.  The
texts then say "Nothing more was erased."

### `ids CHECKED --facts F --choice C --found G [--restored NODE]...` : step 6

Compares the layout's IDs with those on all disks.  The IDs: `content.uuid` of each partition and of
each of `storage.dm_devices` (file systems, swap, physical volumes), without regard to capital
letters.  Not a partition table's ID.

| `next` | When | What the command does |
|---|---|---|
| `ok` | no ID is on another disk than a target | on.  `same` lists the targets that have one |
| `other_disk` | an ID is on another disk | shows it; `do` `back` (screen 5) or `stop` |
| `backup_disk` | an ID is on a disk of the chosen backup.  It wins over `other_disk` | shows it; only `stop` |

`--restored` names the disks that this run of the command has restored onto: only the words change.

### `plan PLAN --exit N --choice C --facts F [--after-erase]` : steps 6, 8 and 11a

`PLAN` is the output of `LOAD --json`.

| `next` | When | What the command does |
|---|---|---|
| `ok` | 0, `ok` is true, no problem, and the plan's disks are the chosen ones | on; `hash` is `plan_sha256` |
| `no_entry` | as `ok`, the layout has UEFI, the choice has no `no_entry`, and the plan says that the firmware can't be written to (`here.efivars` is false) | says so, calls `disks` again with `--no-entry`, and makes the plan again |
| `choose` | 4: `target_too_small`, `sector_size`, `read_only`, `boot_disk`, `running_root`, `no_such_disk` | shows it; `do` `back` or `stop` |
| `in_use` | 4: `in_use`, `held_unreleasable` | shows it; `do` `look` (the plan again), `back` or `stop` |
| `same_ids` | 4: `duplicate_vg` | the text of `other_disk`; `do` `back` or `stop` |
| `close` | 4: only `ours_busy` | `LOAD --only close --commit --json`, then the plan again.  A second `close` in a row is `stop` |
| `stop` | any other code, 2, 3, or a plan whose disks aren't the chosen ones; with `--after-erase` also one that would erase a disk again | shows it and ends |

With several problems the lowest row of this table wins, but for `close`, which needs to be alone.
`reason` is one line, for a plan after the erase that isn't `ok`: the restore has failed then.

**The plan's disks are the chosen ones** if each `disks[]` with a `target` is one of `picks`:
`source.name`, `target.path` (the node), `target.size_bytes`, `target.serial` (without white space
at its ends; null and "" are the same); each pick is there once; and `erase` has just the names
after `--erase` in `load_options`.

**`--after-erase`** is for the plan of step 11a.  `bko-holt` leaves a disk's partitions as they are if they
are the ones that it made in step 11, and its plan says so: `target.will_erase` is false.  If that isn't
so for one of the disks, step 12 would erase it, and `ERASE` was typed for what was on it before.  A disk
without a serial number can be another one by then, and `still-chosen --after-erase` doesn't compare what
is on it.  A missing `will_erase` counts as true.

The command itself then runs `bko-stick-stacks esp-unmounted W/plan.txt /mnt/bko-target` for a UEFI
layout.  A line of output means `stop`.

### `there --found G` : is the backup still there?

`next` is `yes` or `gone`; `why` is one line.  It looks at `chosen`: each medium's `mounted_at` and
`fs_mounted_at` are mounts of the same device as in the search; each ISO file has its `size_bytes`
and `mtime_ns`; and three blocks of 4 KiB (the first, one in the middle, the last) of each disk or
drive can be read past the kernel's memory (`O_DIRECT`).  The command gives it 60 seconds
(`timeout`); no answer is `gone`.  It is the only word that opens a disk, for reading only.

### `check CHECK --exit N --checked D --choice C --found G --there T --dmesg FILE --since SECONDS [--go-on] [--fits-asked] [--erased yes]` : screen 6

`CHECK` is the output of `bko-mondo check --layout ... --json`.  `FILE` is `dmesg`'s output with its
times, `SECONDS` what `/proc/uptime` said when the step began.

| `next` | When, in this order | What the command does |
|---|---|---|
| `stop` | 1, 2, 3, or not such a document | shows the text and ends |
| `cable` | there is damage, and `there` says `gone`, or the kernel's log has a new read error for this backup; not with `--go-on` | asks; `do` `again` (step 7), `go_on` (`check` again with `--go-on`; only if the backup is there), `stop` |
| `inodes` | a file system doesn't fit, and `larger_by_bytes` is null | says what is short (room or inodes) and shows the end of screen U, with `mkfs.ext4 -N` and a number if it is inodes; only `stop` |
| `bigger` | one has `fits` `no`, and the picked disk doesn't make up for it | asks; `do` `back` or `stop` |
| `unsure` | one has `fits` `unsure`, and the picked disk doesn't make up for it | asks; `do` `back`, `go_on` (the command goes on; with damage it calls `check` again with `--fits-asked`), `stop` |
| `damage` | there is damage | asks; `do` `damaged`, `other` (only if another complete copy was found; `value` its key), `stop` |
| `ok` | else | asks; `do` `go_on` (Enter) or `stop` |

- **The disk makes up for it** if `room[].fit` is the `fit` of a pick, and that pick's
  `larger_by_bytes` is at least `room[].larger_by_bytes`.
- **Damage** is an item of `incomplete.items` with `set_damaged`, `after_damage`, `data_damaged`,
  `mismatch`, `list_damaged` or a code that isn't in the design's table, or an `unlisted` that isn't
  0.  In `inodes`, `bigger` and `unsure` the damage is on the screen as well.
- **A new read error** is a line of the log at or after `SECONDS` with the word `error` in it, in
  any case, and as a whole word the kernel's name of one of the backup's disks, their partitions,
  drives or loop devices.
- `damaged_files` is the number of paths with damage, `not_saved` that of files that weren't in the
  backup.
- `--fits-asked` takes `unsure` for answered.

### `confirm --plan P --exit N --choice C --facts F --found G... --checked D --check K --ids I [--restored NODE]... [--stick DISK] [--erased yes]` : screen 7

`next` is `ask`, or `stop` where `plan` would not say `ok`.  `do` is `erase`, `back` or `stop`;
`value` of `erase` is null.  The answer is kept as `W/disks-shown.json`.  It has `hash` (the
plan's), `targets`, and `shown`: from `facts`, each target and each held disk with all its fields
but `system`.

The screen also has the plan's notes with "WARNING", what the search couldn't see of a target, and that
no start entry is made, where that is so.

### `same-disks --shown S --facts F [--erased yes]` : step 10

`next` is `same`, or `changed` with `changed` (one line each).  Compared are the disks of `shown`,
field by field: a difference in any one, a disk that isn't there, or a new disk that is a twin of a
target (above) is `changed`.  `facts` is called without `--systems` for it.

### `events EVENTS --exit N --stage STAGE...` : steps 11, 12, 14, 15

`EVENTS` is the output of `LOAD ... --commit --json`, one JSON object a line.  `--stage` is given
for each stage that has to be done at the end.

| `next` | When |
|---|---|
| `ok` | the exit is 0, `end` has `exit` 0, and each `--stage` has a `stage_done` or was skipped as `done` or `nothing` |
| `untouched` | no `ok`, every line could be read, and there is no `stage` event |
| `failed` | anything else |

`began` lists the stages with a `stage` event, `step` is the stage that failed or null, `reason` one
line (`failed.text`, else the first problem's `text`, else "bko-holt ended without saying why"),
`code` is `failed.code` or the first problem's.  So after step 11 `untouched` means "nothing was
erased", and `failed` "may have been erased".

`warnings` has the text of each `warning` event, once.  The command writes them to the log, and those of
the boot step to `W/warnings.txt`.  `entry_failed` is true if the boot stage failed at the
firmware's start entry (`efi_vars`, or `cmd_failed` of `efibootmgr`): only then is "Do it without a
start entry" offered.

### `copied UNPACK --exit N --check K --choice C --found G --there T --dmesg FILE --since SECONDS [--go-on]` : step 13

`UNPACK` is the output of `bko-mondo unpack ... --json`.

| `next` | When, in this order | `cause` |
|---|---|---|
| `failed` | 1, 2, 3, or not such a document | `full` (`stopped` has "No space left"); `target` (another 1); `backup` (3 with a code of the media, or `there` says `gone`, or the backup had a new read error); `other` |
| `unread` | damage that `check` didn't have | `backup` |
| `not_all` | something in `incomplete` | null |
| `ok` | else | null |

**Damage that `check` didn't have**: a damaged item whose `code`, `path`, `path_hex` and `set`
aren't those of an item of `check`.  The `text` isn't compared: it can differ.  If `unlisted` isn't
0 in one of the two, the lists can't be compared; then it is `unread` if `there` says `gone`, if
there is a new read error, or if there are more damaged items (with `unlisted`) than `check` had.

Two items can be the same in those four (a set that is damaged at two places).  So each item of `check`
stands for one item of `unpack` only.  And if there is damage at all, `unread` is also the answer if
`there` says `gone` or there is a new read error.  With `--go-on` read errors don't count: the person has
chosen to go on with what could be read.

`losses` has the lines of screen 9 for what isn't as it was.

### `finished`, `failure`, `cannot`, `places`, `same-place`

| Word | Makes | `do` |
|---|---|---|
| `finished --checked D --choice C --facts F --found G --copied V --booted B --ram yes\|no --run W [--no-entry] [--warnings FILE]` | screen 9.  `--ram`: the stick can be taken out now.  `--warnings`: those of the boot step, one a line | `start`, `logs`, `poweroff`, `menu` |
| `failure --cause CAUSE --step TEXT --reason TEXT --choice C --found G --erased yes\|maybe [--in-doubt] [--copy-ended] [--count N]` | screen F.  `CAUSE`: `backup`, `target`, `full`, `step`, `other`.  `--in-doubt`: a target can be another disk now, so it isn't named as the erased one.  `--copy-ended` with `backup` offers `g`.  From `--count 2` (the same reason twice; for `step` and `other` the same step with the same words) Enter isn't an answer, and `r` runs it again | `again`, `go_on`, `logs`, `menu`, `poweroff` |
| `cannot --reason TEXT [--found G]` | screen U, with a `--media` for each of the backup's folders, a line each with `\` at its end | `stop` |
| `places --facts F [--found G]... [--choice C] [--stick DISK]` | the question where the logs go.  The stick is there if it has a BACKOTTER partition (FAT).  Others: a file system that is mounted nowhere, is ext4, FAT, exFAT, btrfs or XFS, and is on a USB disk that isn't held and isn't a target.  `places` lists the devices, and `shown` has each with its file system and its disk, without what is on the disk's other partitions | `save` (`value` the device), `stop` |

`same-place --shown P --device NODE --facts F [--found G]... [--choice C] [--stick DISK]` comes after the
answer, with facts from after it, and P is the document of `places`.  `next` is `same`, with the file
system in `fstype` for `mount`, or `changed`, with a text: the place isn't offered any more, or its disk or
its file system is another one.  The question can stay open for hours, and the backup's disk can have that
name by then.  After `changed` the command asks again.

### `limits`, `systems FILE`

Plain text, for `bko-stick-mondo --help` and `--systems`, and the key `?`.  `limits` is the text of
the design's section 9.  `systems` prints the names in `bko-mondo systems --json`, folded, and
nothing of its own.

---

## 4. The run folder

`W` is `/run/backotter/stick-mondo/YYYYMMDD-HHMMSS` (UTC), mode 0700; files 0600.  `/run/backotter`
has 0700 too.  A second run in the same second adds `-2`.  A file is never written over: a second
one is `NAME-2.EXT`, and so on.  The newest is the one in use.

| File | Written by | What |
|---|---|---|
| `run.log` | the command | all that was on the screen, each command with its arguments, its exit code and time, each answer.  Keys that are progress aren't in it, but for the last line of each step |
| `lsblk-start.txt`, `lsblk-end.txt` | the command | `lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,UUID,MODEL,SERIAL,WWN,TRAN,RO,MOUNTPOINTS` |
| `scan.json` | `scan --mondo` | what is on the disks |
| `found.json` | `group` | what the search found, with the backups.  Has `scan.json` in it |
| `systems.json` | `bko-mondo systems --json` | |
| `answers` | the command | `NAME=TEXT` for `--set`, a line each |
| `layout.json` | `bko-mondo layout --output` | the layout |
| `layout-out.json`, `layout-checked.json` | steps 2 and 3 | what `bko-mondo` printed |
| `layout-said.json`, `describe.json`, `guesses.json` | the guide | |
| `layout.txt` | `bko-mondo layout --check` without `--json` | the program's whole page |
| `os.tsv`, `facts.json` | the command, `facts` | |
| `choice.json` | `disks`, the answer with `done` | |
| `options` | the command | `load_options`, an argument a line |
| `ids.json` | `ids` | |
| `plan.json`, `plan.txt` | `LOAD --json`, its `text` | |
| `plan-said.json` | `plan` | |
| `there.json`, `dmesg.txt` | | `dmesg.txt` is made anew after each long step |
| `check.json`, `check-said.json` | step 7 | |
| `check.txt`, `unpack.txt` | `bko-mondo-guide list FILE` | everything in `incomplete` and `notes`, in lines |
| `still-chosen.json` | steps 9 and 11a | |
| `warnings.txt` | step 14 | what `bko-holt` warned of in the boot step, if anything |
| `disks-shown.json` | `confirm` | what the ERASE screen was made of |
| `partition.events`, `make.events`, `boot.events`, `close.events` | steps 11, 12, 14, 15 | |
| `unpack.json`, `copied.json` | step 13 | |
| `bko-holt-log/` | a copy of `/run/bko-holt/log/` | |
| `places.json`, `same-place.json` | `places`, `same-place` | |
| `RESULT` | the command | below |

What the programs write to standard error goes to `run.log`, but for lines with a percent.

`RESULT` is four lines, always written, also when the command stops:

```
RESTORED
the reason, or an empty line
the last step's name
/dev/nvme0n1
```

The first line is one of:

| Word | Meaning | Exit of `bko-stick-mondo` |
|---|---|---|
| `RESTORED` | the system is restored | 0 |
| `PARTLY` | it is restored, but not everything | 5 |
| `STOPPED` | nothing was erased | 1 |
| `FAILED` | it failed after ERASE | 2 |

If step 11 ends with `untouched`, the word is `STOPPED`: ERASE was typed, but nothing was erased.

These are the exit codes that `bko-stick-restore` has for the same things.  A usage error, a dry run,
and "another run is going", end with 1 and make no run folder.  The last line of `RESULT` has the
targets with a space between them, or is empty.

The logs are saved as one file, `bko-mondo-logs-YYYYMMDD-HHMMSS.tar.gz`, with the folder
`YYYYMMDD-HHMMSS/` in it.

---

## 5. The order in `bko-stick-mondo`

`LOAD` is `/usr/local/bin/bko-holt load W/layout.json` and the lines of `W/options`.  `MEDIA` is
`--media DIR` for **each** of `chosen.media_dirs`: `bko-mondo` takes one folder after each
`--media`, and refuses a second one ("unknown argument").  Neither program is looked up in `PATH`.

| Step | Commands |
|---|---|
| start | root?  With `bko.dry-run` on the kernel's command line it says so and ends, exit 1.  `stick_lock bko-stick-mondo 1`.  The run folder.  Screen 0.  `bko-store release --base "${BKO_STORE_BASE:-/run/bko-store}"`: what bko-rescue's search left on this console.  If `/run/bko-holt` has marks and a layout of an earlier run is known: "Closing what an earlier run left", below |
| 1 | `bko-store scan --mondo --exclude-disk STICK`; `group`; `release --mondo --keep ...` |
| 2 | `bko-mondo layout MEDIA [--set ...]... --output W/layout.json --json`; `layout-said` |
| 3 | `bko-mondo layout --check W/layout.json MEDIA --json`, and once without `--json`; `describe`; `guesses` |
| 4 | `bko-mondo layout --accept W/layout.json --hash TOKEN MEDIA --json </dev/null`, with `token` of step 3.  Left out if `guesses` says `none` and `loadable` is true |
| 5 | `facts`, `os_of`, `facts --systems`; `disks`, as often as it asks |
| 6 | `ids`; `LOAD --json`; `plan` |
| 7 | `bko-mondo check --layout W/layout.json MEDIA --json`; `there`; `check` |
| 8 | `LOAD --json`; `plan` |
| 9 | `facts --systems`; `still-chosen` (before step 8's plan); `confirm` |
| 10 | `facts`; `same-disks`; `there` |
| 11 | `LOAD --only partition --commit --json --expect-plan HASH`; `events --stage partition` |
| 11a | `facts`; `still-chosen --after-erase`; `LOAD --json`; `plan --after-erase`: the new `HASH` |
| 12 | `LOAD --through mount --commit --json --expect-plan HASH`; `events --stage format --stage mount` |
| 13 | `bko-mondo unpack --layout W/layout.json MEDIA --json`; `there`; `copied` |
| 14 | `LOAD --only boot --commit --json`; `events --stage boot` |
| 15 | `LOAD --only close --commit --json`; `events --stage close` |
| the logs, if asked for | `facts`; `places`; the question; `facts`; `same-place`; `mount -t FSTYPE -o rw,nodev,nosuid,noexec`; `umount`.  From the start again after `changed` |

- `HASH` of step 11 is `hash` of `W/disks-shown.json`, the document of the ERASE screen, and of nothing
  else.  That of step 12 is of the plan of step 11a.
- After ERASE each program is started with `setsid --wait`, so that the terminal's Ctrl-C doesn't reach it.
- `--commit` stands in the program in one function only, which refuses to run before the typed word
  is ERASE.  Its one exception is `--only close`.
- Before ERASE, Ctrl-C, a hang-up and `TERM` stop the command.  After it Ctrl-C and a hang-up are
  ignored.

**Closing what an earlier run left.** A new start of the command can't know the options of the run
before it, unless that run's folder is still there.  It takes the newest folder in
`/run/backotter/stick-mondo/` with an `options` file and no `RESULT` of `RESTORED` or `PARTLY`, and
runs `LOAD --only close --commit --json` with **that** folder's `layout.json` and `options`.  Without
such a folder it closes nothing; the plan then says `ours_busy`, and `close` does it with the new
options.

### What the command says itself

These texts are in `bko-stick-mondo`: screen 0; the first two lines of screen 1; the progress of
screens 6 and 8, and "No progress for 5 minutes"; the question after a failed boot step; "You typed:
..."; "-- Enter: back --" after the details and the limits; the messages of Ctrl-C, of the lock and of
saving the logs; "Enter: end   l: save the logs".  All others come from the guide.

**Progress.** `bko-mondo` writes to standard error `bko-mondo check: 37%, file set 43` and
`bko-mondo unpack: 37%, WHAT`.  A line `bko-mondo unpack: counting: 12%, WHAT` belongs to "count the
files once more".  Any other line that starts with `bko-mondo` is a message for the log.  The time
left is shown from 2 % and 30 seconds on: `gone * (100 - percent) / percent`, in minutes, at least
1.  No new line for 5 minutes: the text for that, once.

### Options

```
bko-stick-mondo [--help | --systems]
```

It needs root and a terminal on its standard input.  No option answers a question.

---

## 6. What is used of `bko-mondo` and `bko-holt`

Read from their code and from the records of 2026-12-27, but for the fields of M1, which are new
since 2026-12-29.

`bko-mondo` (mondo-layout.md, mondo-unpack.md, `mondo/README.md`, "For programs"):

| Document | Fields that are read |
|---|---|
| all | `format`, `schema`, `exit` |
| `bko-mondo-error` | `code`, `text`, `needs[]` (`name`, `why`, `offer` or null), `faults[]` (`path`, `text`).  `needs` and `faults` can be null |
| `bko-mondo-layout` | `token`, `accepted`, `loadable`, `media.serial`, `media.made`, `media.count`; `room[]` only with `--check`, else null; `layout` |
| `layout` | `host.hostname` (or null), `os`, `firmware.mode`, `storage.disks[]` (`name`, `size_bytes`, `logical_sector_size`, `boot_code`, `partition_table.type`, `partitions[]`), `storage.dm_devices[]`, `storage.mounts[]`, `boot.loader`, `boot.esps[].device` |
| `layout.mondo` | `backup.system`, `backup.made`, `grade` (`name`, `text`), `open[]` (`code`, `level`, `what`, `why`, `risk`, `change`) |
| `bko-mondo-check`, `bko-mondo-unpack` | `stopped` (a text or null), `counts`, `incomplete` and `notes` (`items[]`: `code`, `path`, `path_hex`, `set`, `text`; `unlisted`), `check_now`, `room` |
| `room[]`, in both | `mounted_at`, `also_mounted_at`, `on`, `holds_bytes`, `holds_inodes` (null: no limit), `fit` (`vda=fill`, `vda=fill-lv` or null) |
| `room[]`, only `check` | `needs_bytes`, `needs_at_least_bytes`, `needs_at_most_bytes`, `needs_inodes`, `fits` (`yes`, `unsure`, `no`), `larger_by_bytes` (null: it fits, or a larger disk alone doesn't help), `remedy` (null if it fits) |
| `bko-mondo-systems` | `systems[]`: `os` (`debian:13`; `kali` alone), `name` (`Debian 13`) |

`grade.name` is `proven`, `proven_other_disks` or `modelled`.  Only `proven` gets the line "have
been tested" on screen 4.  An older layout has no `grade`; the guide then says nothing of tests.

The ESP (`room` has FAT too) can be in `room` with `fit` null.  No document has the names of the
media.

`bko-holt` (holt-json.md):

| Document | Fields that are read |
|---|---|
| `bko-holt-plan` | `ok`, `exit`, `plan_sha256`, `disks[]` (`source.name`; `target`: `path`, `by_id`, `size_bytes`, `serial`, `contents`, `unread`, or null), `erase`, `problems[]` (`code`, `text`, `uses`, `vg`), `text` |
| `bko-holt-events` | `start`, `stage`, `skip` (`state`), `stage_done`, `problems`, `failed` (`stage`, `code`, `text`), `silent`, `end` (`exit`, `stopped`) |
| `bko-holt-error` | `exit`, `code`, `text` |

`erase` has the names given with `--erase`, as they were given.  A plan has a row in `disks` for
each old disk that is used.

### Data for tests

Real records, not in the repository:
`/home/m/mondostuff/stick-image-20261227/restores/{bz,rlvm,ubuefi}/restore/` with `layout-json.out`
and `draft-check.out` (JSON; `check.out`, `unpack.out` and `plan.out` there are text), and refusals
in `old-20261227/*/restore/layout-json.out`.  A JSON of `check` is in
`old-20261227/debian13-sv/restore/check-media.out`, without `room`.  Plans and events of BackOtter's
own backups are in `testvm/rescue/scenarios/`.  There is none yet of a Mondo layout, and none of
these has M1's fields.  A test puts a cut-down copy in `testvm/test2/tests/fixtures/mondo-guide/`,
with made-up host names.

The disks of the test in the image (`stick.sh --guided`) need serial numbers.  Two of one size
without them are twins, and neither is offered.

---

## 7. What the image has

Looked up on 2026-12-29 in files on Bigfoot.  Nothing was loaded or mounted for it.

| | amd64 | arm64 |
|---|---|---|
| looked at | `backotter-live-linux-dev.20261217.2dd7d12-amd64.img`, `unsquashfs` | the slim base layer of 2026-12-20 |
| kernel | 7.3.0-11-generic | 7.0.0-48-generic |
| exFAT | `exfat.ko` | `exfat.ko` |
| NTFS | `ntfs.ko` and `ntfs3.ko` | `ntfs3.ko` |
| UDF, ISO 9660 | `udf.ko`, `isofs.ko` (Joliet and zisofs are on) | the same |
| FAT, loop devices, optical drives | built in | built in |
| `python3`, `lsblk`, `blkid`, `losetup`, `dmesg`, `findmnt`, `flock`, `tar`, `gzip` | there | there |
| `pvs` | not looked at | there |

- `mount -t ntfs` finds a driver on both: `ntfs` on amd64, and on arm64 `ntfs3`, by its other name
  `fs-ntfs`.  So the search mounts with `lsblk`'s own word.
- The modules come with `linux-modules`, and `stick/slim-base-layer.sh` takes no file system's
  module away.
- The newest image (2026-12-27, kernel 7.3.0-15) isn't on Bigfoot.  Its records show Python 3.14.8
  and mounts of ISO files.
- `FAT_DEFAULT_UTF8` is off.  Without `utf8` a name in Cyrillic on a FAT disk is shown as `?` and
  can't be opened.

---

## 8. Will and won't

Each line has a test.  Letters: S `test_store_scan_mondo.py`, G `test_mondo_guide.py`, M
`test_stick_mondo.py`, C `test_console_launcher.py`, L `test_stick_lib_shared.py`; all in
`testvm/test2/tests/`.  I: only a run in the image shows it (`stick.sh --guided`), so it isn't
proven by the unit tests.

**The search**

| | Test |
|---|---|
| It will find an ISO file up to 4 folders down, whatever its name, and a folder or disc with a medium's content | S |
| It will name every medium it finds, with its disks, also one of a backup that isn't complete | S |
| It won't find one deeper down, or behind a symbolic link.  It will say that there are folders further down | S |
| It will say so if not every volume of an LVM group is active, or it can't be told | S |
| It will say which file systems it didn't look at, and why | S |
| It will stop after 200 ISO files on one file system, and say so | S |
| It won't use a mount option other than those in section 2, and each has `ro` | S |
| It won't leave a mount open that can be written through, also not one of a file system that someone else has mounted for writing | S |
| It won't leave anything mounted if it stops with an error | S |
| It won't change a byte on any disk | I |
| It won't look at the disk that `--exclude-disk` names, or at a volume that is partly on it | S |
| It will name all disks under a medium, for LVM, RAID and a btrfs of several disks too | S |
| It won't unmount what someone else mounted | S |
| `release --mondo` will unmount the ISO files before the file systems, and keep the chosen ones | S |
| `scan` and `release` without `--mondo` will do what they did | the tests of `bko-store` as they are |

**The guide**

| | Test |
|---|---|
| It won't write a file, mount anything or start anything but `lsblk` and `pvs` | G |
| It won't offer the stick, or a disk on which any search of this run found any Mondo medium | G |
| It won't offer a USB disk, an SD card, a read-only disk, a smaller one, one with other sectors, or one that can't be told from another | G |
| It will give the same internal disks as `find_disks` | G |
| It will name each disk that isn't offered, with the reason | G |
| It will show every guess, also one whose code it doesn't know | G |
| It will take a loss with a code that it doesn't know for damage | G |
| It will show damage and lack of room together | G |
| It will take "doesn't fit" for good only if the picked disk is large enough and its new room goes there | G |
| It will say `changed` if any field of a target or held disk differs | G |
| It won't take a plan after the erase that would erase a disk again | G |
| It will say `changed` if the place for the logs isn't on the disk that was shown | G |
| It won't let a control character through, or a line over 80 columns | G |
| It will take a problem or refusal that it doesn't know for `stop` | G |
| It will say of each disk that it offers or erases what the search couldn't see on it | G |
| It will say `changed` if a chosen disk isn't the same any more, or couldn't be chosen now | G |
| It will show the plan's warnings before ERASE | G |

**The command**

| | Test |
|---|---|
| It won't call `bko-holt` with `--commit` before ERASE is typed, but for `--only close` | M |
| It won't erase without `--expect-plan` and the hash behind the ERASE screen, or make a file system without that of a plan made after the erase, for the same disks | M |
| It will give every `load` of a run the same options, but for a start entry that failed and was given up | M |
| It won't take what was typed before a question was on the screen | M |
| It won't let Ctrl-C reach `bko-holt` after ERASE | M |
| It won't erase if the disks or the backup changed while the question was open | M |
| It won't call a copy finished that met damage the check didn't | M |
| It won't make the system start after such a copy, unless the person types `g` | M |
| It will ask again after a wrong word | M |
| It will go on if the terminal goes away after ERASE, and keep the log whole | M |
| It won't run while another of the stick's tools does | M, L |
| It won't change a restored file | I |
| It will save the logs only after the person chose where, and only on the disk that was shown | M |
| It won't write any more after the erase if the plan would erase a disk again | M |
| It won't start in a dry run | M |

**The way in**

| | Test |
|---|---|
| The first notes and the menu's item `m` will name the Mondo restore | C |
| The menu will still ask `Choose [1-6]: ` | C |
| The item won't start in a dry run, and the first notes don't name the command there | C |

The console starts `/usr/local/bin/bko-stick-mondo` on its terminal and shows no result screen of
its own: the command has one.  `do` `menu` ends the command.  The console then shows its menu after a whole
restore (exit 0), else first asks "Press Enter for the menu, or type s for a shell here": the menu
clears the screen, and the last text can have commands to type.  A shell shows its prompt.

---

## 9. Where this differs from the design

| The design | Here | Why |
|---|---|---|
| `--media DIR...`, also on screen U | `--media` before each folder | `bko-mondo` refuses it otherwise (`mondo/src/cli.rs`) |
| `found.json` comes from the search | the search gives the media, `bko-mondo-guide group` the backups; `found.json` is the guide's, with the search's document in it | section 7 of the design gives the grouping to the guide.  Both can be tested alone |
| FAT is mounted `ro` | `ro,utf8` | names that aren't Latin can't be opened without it.  Still to be tried in the image |
| NTFS is mounted `ro` | `ro,loop` | whether the drivers write nothing to an NTFS that wasn't closed properly wasn't checked.  Through a read-only loop device they can't |
| the search uses the folder of `bko-store scan` | a folder of its own below it | the other search and its `release` leave it alone |
| the date and the name on screen 1 have no source | `HOSTNAME` and `mondorestore.cfg` on the medium | no program gives them before step 2.  From step 3 on `bko-mondo`'s are shown |
| the console could source `bko-stick-lib` | it takes `hard_reboot` and `hard_poweroff` alone out of it | the library has its own `menu`, `cmdline_has` and an exported variable |
| screen 5 lets a disk of any larger size ask about the new room | from 1 GiB on | "0 GiB larger" helps nobody |
| the new room's words need the whole read, or M1 | `layout --check --json` has them | M1 |
| `check` compared by code, path and set | also by `path_hex`, never by `text` | the texts can differ (`mondo/README.md`) |
| nothing on a backup among several that is incomplete | it stands below the list, without a number | else nobody would learn of it |
| nothing on how an earlier run's options are known | its run folder has them | `--only close` needs the same `--map` |
| after a run that left something open, `--only close` with that run's options | only if that run got as far as the erase (`partition*.events` in its folder) and didn't end well | a run that stopped before ERASE opened nothing |
| "again" with the same media needs no new read | that, no disk was connected or exchanged since the search, and the kernel's log has no error of the backup's disks since the read (`kernel-errors`) | the design's "and there was no read error" |
| the first draft of a refused `layout` stays, the next one is `layout-2.json` | the next one is `layout.json`, if the refused try left no file | nothing is written over; the first name that is free is taken |
| Enter at a question without a usual answer: not said | it asks again, but for "is this the computer?", where it is "no" | |
| `find_stick` finds the stick | the command looks itself, each time | `find_stick` ends the command if the stick is out or has no BACKOTTER partition |
| the logs of a run are in RAM: every end says so | not after Enter or `p` on the last screen, which has said it | the computer restarts at once |
| `dmesg.txt` is one file | one more after each step that needs it | nothing is written over |
| (design corrected) one hash for the erase and the format step | a hash for each | the first one fails if something held the disk before the erase |
| the logs may go to disks "that hold no Mondo backup" (design corrected) | also to one that couldn't be searched whole, with a line that says so | an encrypted partition next to a FAT one would rule out most sticks |
| a UEFI system on a computer started with BIOS: "`load` can't make the boot entry then" (design corrected) | `--no-nvram --removable` | the boot step would fail each time, after the erase |
| `rescuer.sh`'s steps, so `--guided` could take any program that is handed in | `--guided` needs `IMAGE_ONLY=1` | the command runs only the image's own programs |
