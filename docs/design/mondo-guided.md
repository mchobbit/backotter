# Restoring an old Mondo Rescue backup with one guided command

Status: proposed, 2026-12-27.  Nothing here is built.  The decisions in section 10 are the
user's.

This is about someone who has an old Mondo Rescue backup (ISO files on a USB disk, or CDs or
DVDs) and wants the computer back.  They start BackOtter's Linux rescue image and type one
command, `bko-stick-mondo`.  It finds the backup, asks a few questions, and restores.

The parts exist and have been tested one by one in the image (`testvm/mondo/stick.sh`,
mondo-testing.md).  Today the person has to type about ten commands in the right order.  The
new command only **leads**: it runs the same `bko-mondo` and `bko-holt` commands.  What a
restore writes doesn't change.

Words used here:

| Word | Meaning |
|---|---|
| medium, media | one ISO file, one disc, or one folder with a disc's content |
| set | one of the archives on the media; a backup has from about 100 to many hundreds |
| layout | the file in which `bko-mondo layout` describes the old computer's disks |
| guess | something Mondo didn't record, which `bko-mondo` filled in; the program calls all such points "open" |
| target | a disk of this computer that will be erased and written |

## The rules

1. Before the person types ERASE, nothing is written to any disk.  All mounts are read-only.
2. A disk is erased only after the screen has shown its device name, model, serial number,
   size and content, and the person has typed `ERASE`.
3. The BackOtter stick and every disk that holds the backup are never offered as a target.
   If the person names one, the command refuses.
4. No target is chosen in advance.  Mondo records no serial numbers, so the command can't
   know which disk was which.  It never pairs disks by order or by size.
5. The whole backup is read once before anything is erased.
6. Every guess is shown, with what happens if it is wrong.
7. The command never changes a restored file, and never "repairs" the restored system.

---

## 1. What the user sees

The screens below are the exact words, with an example's values.  `>` marks what the person
types.  Text from the backup (names, labels) is printed without control characters, as
`bko-mondo`'s own report does (`render::plain`).

A screen that is longer than the terminal is shown a page at a time: `-- Enter: more --`.

### Screen 0: start

```
BackOtter: restoring a computer from a Mondo Rescue backup

This command finds the backup, asks which disk to restore onto, and restores.
Nothing is erased until you type ERASE.  You can stop before that with Ctrl-C.

Have ready:
  - the backup: a USB disk with its ISO files, or its disc
  - the disk to restore onto.  Everything on it will be erased.

If the old computer's own disk is still connected and you want to keep it,
switch the computer off and unplug that disk first.

Press Enter to go on.
```

### Screen 1: looking for the backup

```
Looking for Mondo backups.  Nothing is written.
  /dev/sdb1  (ext4, labelled backups)   ... a Mondo backup
  /dev/sda2  (ext4)                     ... none
  /dev/sda3  (LUKS)                     ... encrypted, not looked at
```

One backup found:

```
Found 1 Mondo backup:

  1. deb13: Debian GNU/Linux 13 (trixie), made Sun Dec 27 11:35:28 UTC 2026
     3 ISO files in backups/ on /dev/sdb (WD Elements, 1.8T, serial WX1234)
     all parts are there

Restore this one?  [y/N]
```

With several, each has a number and the question is `Which one?  1-3, or q to stop:`.  There
is no default answer.

None found:

```
No Mondo backup was found on any disk or disc.

A Mondo backup is one or more files such as mondorescue-1.iso, or a disc that
has a folder named "archives".  Plug in the disk, or put in the disc, and press
Enter to look again.

Enter: look again   f: name a folder   ?: what can't be restored   q: stop
```

### Screen 2: something is missing

```
This backup isn't complete.

  deb13, made Sun Dec 27 11:35:28 UTC 2026
  here:     disc 1, disc 3
  missing:  disc 2, and the ones after disc 3

BackOtter can't restore from part of a backup.  Copy the missing ISO files to
the same folder, or connect the disk that has them.

Enter: look again   q: stop
```

### Screen 3: the old computer

The first part of `bko-mondo layout`'s own page:

```
Backup of deb13: Debian GNU/Linux 13 (trixie), made Sun Dec 27 11:35:28 UTC 2026
Restores of this system from Mondo backups have been tested.
BIOS, GRUB

Disk vda, 16 GiB, MBR, starts the machine
  vda1   976 MiB  Linux       ext4   /boot
  vda2   1.9 GiB  Linux swap  swap   -
  vda3  13.1 GiB  Linux       btrfs  /, /home

Is this the computer you want back?  [y/N]
```

If the image was started another way than the old computer (section 4, "BIOS and UEFI"):

```
WARNING: the old computer started with BIOS.  This one was started with UEFI.
The restored system may not start here.  In this computer's firmware settings,
choose "Legacy" or "CSM" start, start BackOtter again, and then restore.

Go on all the same?  [y/N]
```

### Screen 4: the guesses

The second part of the same page, whole and unchanged, then:

```
These are guesses.  A wrong one can mean that the restored system doesn't start,
or that something is missing.  Each point above says what.  Your backup stays as
it is, so you can try again.

Type accept to go on with them, or press Enter to stop:
> accept
```

If a guess is of the level "the restore can stop halfway, with the disks already erased", the
line above the question is also:

```
1 of these guesses can stop the restore halfway, with the disks already erased.
```

With nothing to accept, this screen is left out.

### Screen 5: the disk to restore onto

```
The old computer had 1 disk.  Choose the disk that takes its place.

  1. /dev/sda  (Samsung SSD 870, 465.8G, serial S5Y1)
       on it now: sda1 ntfs "Windows", sda2 ext4
  2. /dev/nvme0n1  (KINGSTON NV2, 931.5G, serial 50026B)
       on it now: nothing that is recognised

Not offered:
  /dev/sdb  (WD Elements, 1.8T, serial WX1234): it holds the backup
  /dev/sdc  (SanDisk Ultra, 57.3G, serial 4C53): the BackOtter stick
  /dev/sdd  (Kingston DT, 14.4G, serial 60A4): connected by USB
  /dev/sde  (SATA DOM, 7.5G, serial 3JV1): smaller than the old disk (16 GiB)

Old disk vda (16 GiB, starts the machine) goes onto:  1-2, or q to stop
> 2
```

For a larger disk:

```
/dev/nvme0n1 is 915 GiB larger than the old disk.

  1. Give the new room to / (ext4 on vda3)
  2. Leave the new room unused

Choose 1-2:
```

Several disks: the question is asked once for each old disk.  A disk that was chosen isn't
offered again.  At the end:

```
  old disk sda (232.9 GiB, starts the machine)
     ->  /dev/nvme0n1 (KINGSTON NV2, 931.5G, serial 50026B)
  old disk sdb (400 GiB)
     ->  /dev/sda (Samsung SSD 870, 465.8G, serial S5Y1)
Right?  [y/N]
```

### Screen 6: reading the backup

```
Reading the whole backup, to see that it is good and that the files fit.
Nothing is erased yet.  This takes about as long as the restore itself.
You can leave the computer alone: it asks you once more before it erases.

  37%, set 43 of 0 to 116        running for 4 min, about 7 min left
```

All good:

```
The backup is readable.  The files fit:
  /      (btrfs on vda3)  the files take about 2.4 GiB, and it holds 11.5 GiB
  /boot  (ext4 on vda1)   the files take about 107.6 MiB, and it holds 926.3 MiB
```

Damage (`bko-mondo`'s own list, whole in the log):

```
Part of this backup is damaged or missing.  These files can't be restored, or
not whole:
  set 7 can't be read past a point: 312 files
  /home/ann/film.mkv: its data are damaged
  ... and 14 more: /run/backotter/stick-mondo/20261227-191500/check.txt

Everything else can be restored.

Type damaged to restore the rest, or press Enter to stop:
```

The files don't fit:

```
The files don't fit:
  /  (ext4 on vda3)  the files take about 14.2 GiB, and it holds 12.8 GiB

This needs a disk that is at least 2 GiB larger than the old one, and its new
room must go to /.

  1. Choose another disk
  2. Stop
```

Too close to say (always possible for btrfs):

```
It can't be said beforehand whether the files fit on / (btrfs on vda3).
If they don't, the restore stops halfway, with the disk already erased.
A larger disk avoids this.

  1. Choose another disk
  2. Try it on this one
  3. Stop
```

### Screen 7: the last question

```
THESE DISKS WILL BE ERASED

  /dev/nvme0n1
     model   KINGSTON NV2
     serial  50026B
     size    931.5G
     on it now:
       NAME        SIZE FSTYPE LABEL
       nvme0n1   931.5G
       nvme0n1p1   512M vfat
       nvme0n1p2   931G ext4   data

Then this is written to them:
  deb13: Debian GNU/Linux 13 (trixie), made Sun Dec 27 11:35:28 UTC 2026
  vda (16 GiB) -> /dev/nvme0n1, the new room goes to /

These are left alone:
  /dev/sda (Samsung SSD 870, ...)   /dev/sdb (the backup)   /dev/sdc (the stick)

Everything on the disks above will be erased.  Type ERASE to go on:
> ERASE
```

### Screen 8: restoring

```
Restoring.  Don't switch the computer off, and leave the backup connected.

  [done]  make partitions and file systems         2 s
  [now ]  copy the files                           37%, 4 min, about 7 min left
  [    ]  make the system start
  [    ]  close the disks
```

The four lines are printed one after another, not redrawn.  Only the line with the percent is
rewritten in place, and only on a terminal; a serial console or a pipe gets a new line at
most every 10 seconds.

### Screen 9: the end

All as in the backup:

```
RESTORED: deb13, onto /dev/nvme0n1.

Check these when it has started:
  ext4 on vda1: block size 4096, ...
      if wrong:  the system doesn't start if ...

1. Take the BackOtter stick out.
2. Unplug the backup's disk, and the old computer's disk if it is connected.
3. Press Enter to start the restored system.

Enter: start it   l: save the logs   p: power off   m: menu
```

Something wasn't restored as it was:

```
RESTORED, BUT NOT EVERYTHING: deb13, onto /dev/nvme0n1.

The system is there and was made to start.  Not as in the backup:
  /home/ann/film.mkv: its data are damaged
  /srv/a: 3 of its 4 names are in this set
  ... and 9 more: /run/backotter/stick-mondo/20261227-191500/unpack.txt
```

and then the same end as above.

Failed after ERASE:

```
THE RESTORE DIDN'T FINISH.

It stopped at: copy the files
Why: set 80 can't be read: Input/output error

/dev/nvme0n1 was erased and won't start as it is.  Your backup wasn't changed.

What you can do:
  - check the cable of the backup's disk
  - run this command again: it starts from the beginning, and erases
    /dev/nvme0n1 again

Enter: run it again   l: save the logs   m: menu   p: power off
```

### Screen U: a system that can't be restored whole

```
BackOtter can't make this computer again.
  the system is openSUSE Leap 15.6; <the reason that bko-mondo gives>

Its files are safe, and can be copied out of the backup:
  onto an empty disk, where you can read them or copy them elsewhere.
The result is a disk with files.  It doesn't start a computer.

  1. Copy the files onto an empty disk
  2. Stop
```

Choice 1 goes to screen 5 (one disk, "Choose the disk that takes the files"), screen 6 without
the room for the layout, screen 7 with `an empty ext4 file system, with the files of the
backup in it`, and screen 8 with two lines.  Section 4 has the commands.

---

## 2. Finding the backup

### What counts as a Mondo medium

`bko-mondo` recognises a medium by its content, not by its name, and so does the search:

| File | What the search takes from it |
|---|---|
| `archives/THIS-CD-NUMBER` | the medium's number.  Without it, it isn't a medium |
| `archives/SERIAL-STRING` | which backup it belongs to: the same on all media of one backup |
| `archives/NOT-THE-LAST` | there on every medium but the last |
| `images/all.tar.gz` | Mondo's records; on medium 1 |

Mondo names its files `PREFIX-1.iso`, `PREFIX-2.iso` (`libmondo-archive.c`).  Someone may have
renamed them, so the name is only shown, never trusted.

### Where it looks

1. Each file system on each disk but the BackOtter stick: its top folder, and folders up to
   **4 levels** deep, for files that end in `.iso` (upper or lower case).  At most 200 ISO
   files a file system.  A folder that is itself a medium (a Mondo USB stick, or a copy of a
   disc's content) counts too.
2. Each optical drive (`/dev/sr*`) with a disc in it.
3. A folder that the person names (`f`, or `--media DIR` on the command line).

An ISO file is looked into by mounting it read-only.  One that has no
`archives/THIS-CD-NUMBER` is let go at once.

The search looks in ext2/3/4, XFS, btrfs, F2FS, FAT, exFAT and NTFS: the list that `bko-store
scan` has (`RO_OPTS`).  Whether the image's kernel has the drivers for exFAT and NTFS wasn't
checked for this paper.  It matters, since many USB disks have one of them.  It is the first
thing to check when this is built.  If one is missing, the screen says:

```
  /dev/sdb1  (ntfs)  ... BackOtter can't read this kind of file system.
                         Copy the ISO files to a disk with ext4, FAT or XFS.
```

(A FAT32 disk can't hold a file of 4 GiB or more; DVD-sized ISO files can be larger.)

Encrypted disks (LUKS), LVM groups that aren't active and RAID members aren't opened.  They
are named on the screen as "not looked at".

### Always read-only

The mounts are the ones `bko-store scan` and `stick.sh` use now:

| File system | Options, with `nodev,nosuid,noexec` |
|---|---|
| ext3, ext4 | `ro,noload,loop` |
| ext2 | `ro,loop` |
| XFS | `ro,norecovery,loop` |
| btrfs | `ro,rescue=nologreplay` |
| F2FS | `ro,norecovery,loop` |
| FAT, exFAT, NTFS | `ro` |
| an ISO file or a disc | `ro` (an ISO file through `loop`) |

`loop` matters: `ro,noload` alone doesn't keep ext4 from clearing its orphan list or noting an
error (the comment at `RO_OPTS` in `bko-store`).  On top of that, `ro_guard` from
`bko-stick-lib` sets the partition itself read-only with `blockdev --setro`, and `ro_release`
undoes it at the end.  `stick.sh` already proves this way of mounting: the backup's disk has a
journal that wants a replay, and its SHA-256 must be the same afterwards.

The chosen backup stays mounted until the end.  All others are unmounted.

### Several media

`bko-mondo` wants all media of a backup in one call, in any order: `--media DIR...`.  The
search puts them together by `SERIAL-STRING`:

| What is found | What the command does |
|---|---|
| numbers 1 to N, and N has no `NOT-THE-LAST` | "all parts are there" |
| a number is missing, or the last one has `NOT-THE-LAST` | screen 2.  `bko-mondo` refuses it too (`medium_missing`) |
| the same number twice, same serial | takes one if `THIS-CD-NUMBER`, size and the first and last MiB of the ISO files are the same, and says which; else asks which.  `bko-mondo` would refuse both together (`medium_twice`) |
| media of one backup on two disks | taken together.  Both disks are held back as targets |
| a medium with no `SERIAL-STRING` | grouped with media in the same folder with the same name before the number; `bko-mondo` has the last word |

The search only sorts.  Whether a backup is good is `bko-mondo`'s answer.

### Discs

`bko-mondo` needs all media at the same time (`discs()` in `mondo/src/media.rs`).  So:

- a backup on **one** disc: works, straight from the drive;
- several discs, each in a drive of its own: works;
- several discs and **one drive**: the discs have to be copied to a disk first.
  mondo-options.md already says so ("First version").  The command says how:

```
This backup is on several discs, and this computer has 1 drive.  BackOtter needs
all discs at once.  Copy each disc to a file on a USB disk, on any computer:

  Linux:    dd if=/dev/sr0 of=mondo-1.iso bs=1M
            (then mondo-2.iso, and so on)

Then connect that disk here and run this command again.
```

Copying for the person is decision D4.

### Incomplete or damaged

- **A medium or a set is missing**: `layout`, `check` and `unpack` all refuse
  (`medium_missing`, `set_missing`).  Nothing can be restored from such a backup today, not
  even in part.  The screen says so plainly.
- **A set or a file is damaged**: `check` finds it before anything is erased and ends with 4.
  `unpack` restores the rest.  Screen 6 asks for the word `damaged`.
- **The records can't be read** (`no_records`): the backup can't be used.  Screen: "Mondo's own
  records in this backup can't be read: <text>.  Without them BackOtter can't restore it."
- **Differential** (`differential`), **tape and streams** (`media_type`): the program's text,
  and "This kind of backup can't be restored with BackOtter."

---

## 3. Choosing disks

### Which disks are offered

`find_disks` in `bko-stick-lib` sorts the disks already.  It leaves out the stick, read-only
disks and the disks in `HOLD_DISKS`; and it separates internal disks from USB and SD-card
ones.  The command puts every disk that holds one of the backup's media into `HOLD_DISKS`,
for a btrfs every disk of that file system (`bk_disks` in `bko-stick-restore`).

| Disk | Offered |
|---|---|
| internal, as large as the old one or larger | yes |
| internal, smaller | no (decision D5) |
| USB or SD card | no (decision D6) |
| the stick, the backup's disks, a read-only disk | never |
| a disk with another sector size (4096 instead of 512) | no: `bko-holt` refuses it (`sector_size`) |

All that aren't offered are listed with the reason, so that nobody wonders where a disk went.

There is no default answer, also with only one disk.

### How the choice is given to bko-holt

- `--map OLD=/dev/disk/by-id/...` for each old disk, never `/dev/sda`.  Names can change
  between two starts;
- `--only-disk DISK` for each target: `bko-holt` then leaves every other disk alone;
- `--erase DISK` for each target.  `bko-holt` wants it for a disk that isn't blank, and gives
  the code `erase_required` without it.

These options, and `--fit` below, are the same in **every** `load` command.  The command keeps
them in one list, and writes the list to its log.

A disk without a serial number or a by-id name (some virtual disks) is given by its `/dev`
name.  Then the command checks before each `load` that the size and model are still the same.

### Larger disks

`bko-holt` accepts a larger disk without any option and leaves the new room unused
(layload.md, "Disks of another shape").  To use the room it needs `--fit`:

| Words | What they do |
|---|---|
| `OLD=fill` | the largest partition of that disk takes all the new room |
| `OLD=fill-lv` | the same for `/` on LVM: the partition, the group and `/` grow |
| `OLD=PCT`, `--fit-largest PCT` | the largest partition may grow or shrink by up to PCT percent |

The person never sees these words.  `bko-mondo check --layout --json` names the right one for
each file system (`room[].fit`), or `null` where there is none.  The command offers "Give the
new room to X" only where there is a name.  Else it says "The new room stays unused", and why.

There is one catch.  Screen 5 comes before the whole backup is read, but `room[].fit` comes
from that read.  The words depend only on the layout, so the command could also get them
without the read.  That is change M1 in section 7.

### When the files don't fit

A restored file system can need more room than the old one had (mondo-layout.md, "Room").
`check --layout` ends with 7 if the files don't fit, or if that is too close to say.  Its
answer is about the layout's sizes, not about the disk that was chosen.  So with 7 the command
has to compare:

- the chosen disk is larger by at least what is needed, and its new room goes to the file
  system that lacks it: go on;
- else: screen 6, "The files don't fit".

How much larger is only in the text of `room[].remedy` today ("a disk that is at least 2 GiB
larger").  A program shouldn't read a number out of a sentence, and copying the formula would
let the two drift apart.  Change M1 adds the number to the JSON.

Where a file system lacks **inodes** (room for the number of files, not for their size), no
larger disk helps.  The command shows `remedy`, and offers only "copy the files" (screen U).

### Smaller disks

`load` can shrink an ext4 or XFS from a Mondo layout, since the layout knows how much was in
use.  It refuses to shrink btrfs, F2FS and NILFS2 (`data_unknown`).  Only the plan has been
tested on a smaller disk, never a restore (mondo-layout.md, "Not proven").  So the first
version doesn't offer it (D5).

A new disk "of the same size" can be a few megabytes smaller than the old one.  That is the
case that will hurt people first, so it is the first thing to add after version 1.

### Other names

The old disk may be `sda` and the new one `nvme0n1`.  `--map` takes care of it, and the boot
step makes the initramfs and GRUB's files anew.  What refers to a disk by its hardware name in
the restored files is one of the guesses (`hardware_name`, `device_name`) and is shown there.

### More than one disk

`--map` is given for every old disk.  `bko-holt` refuses a plan in which one has none
(`not_mapped`).  If there are fewer disks than the old computer had, the command stops at
screen 5: "The old computer had 2 disks, and only 1 here can be used."

No backup with more than one disk has been restored for real yet (mondo-layout.md, "Not
proven").  The screen says so before ERASE, until a test has done it (section 8).

### The old computer's own disk is still connected

The restored file systems get the old ones' IDs (UUIDs).  With both disks connected, two file
systems have the same ID.  The system may then start from, or write to, the wrong one.  An
LVM group of the same name on another disk is already refused by `bko-holt`
(`duplicate_vg`).  For a plain partition there is no such refusal.  `mkfs.btrfs` may refuse an
ID that is in use, and that would be **after** the erase (not tested).

So before screen 7 the command compares the layout's file system IDs with those on all disks
that aren't targets:

```
/dev/sda has the same file system IDs as the backup: it looks like the old
computer's own disk.  With both connected, the restored system can start from
the wrong one.

Switch the computer off, unplug that disk, start BackOtter again, and run this
command again.
```

It doesn't go on.  (If the person wants to erase that very disk, they choose it as the target.)

---

## 4. The steps

`W` is the run's own folder in RAM (section 6).  `MEDIA` is `--media DIR...` with all media.
`LOAD` is `bko-holt load W/layout.json` with all `--map`, `--only-disk`, `--erase` and `--fit`.

| # | What | Command | Exit codes and what they mean here |
|---|---|---|---|
| 1 | find | the search (section 2) | none found: ask again |
| 2 | describe | `bko-mondo layout MEDIA --output W/layout.json` | 0: no guesses.  4: guesses, the usual end.  3: refused, see below.  2: our mistake |
| 3 | read it | `bko-mondo layout --check W/layout.json MEDIA --json` | 0 or 4, as above; gives the guesses and the token |
| 4 | accept | `bko-mondo layout --accept W/layout.json --hash TOKEN MEDIA </dev/null` | 0.  Anything else: stop |
| 5 | choose disks | none | |
| 6 | check | `bko-mondo check --layout W/layout.json MEDIA --json` | 0: good, fits.  4: damage or something missing.  7: doesn't fit, or can't be said (**wins over 4**: look at the JSON for damage too).  3: refused |
| 7 | plan | `LOAD --through mount --json`, then `LOAD` for the log | 0.  4: the plan has problems, see below.  3: the layout can't be loaded |
| 8 | ask | none | the word ERASE |
| 9 | make | `LOAD --through mount --commit --json --expect-plan HASH` | 0.  1: failed after the erase.  4: refused, nothing erased |
| 10 | copy | `bko-mondo unpack --layout W/layout.json MEDIA` | 0: all of it.  4: finished, not everything as in the backup.  3: refused, nothing copied, **but the disk is already erased**.  1: stopped halfway |
| 11 | boot | `LOAD --only boot --commit` | 0.  Else: failed |
| 12 | close | `LOAD --only close --commit` | 0.  Else: the restore is there, but a disk is still in use |

Notes:

- **4 is not a failure** in steps 2, 3, 6 and 10.  A real backup nearly always ends with 4: files
  that changed while the backup was made, hard links across sets.  The command shows the
  list and calls it "not everything", not "failed".
- **The token** (steps 3 and 4) ties the acceptance to exactly the guesses that were shown.  If
  the file or the backup changed since, `--accept` refuses (`hash`).  `--hash` must not have a
  terminal on its standard input, hence `</dev/null`.  The person's own yes is the typed word
  `accept` on screen 4.
- **`--expect-plan`**: the hash of the plan that was shown (`plan_sha256`) goes to the first
  command that erases.  If the disks changed in between, `bko-holt` refuses (`plan_changed`)
  before it erases.  The option needs `--json`, so that command gives events and not text; and
  the hash is of the stages that a run would do, so the plan has to be asked for with the same
  `--through mount`.  That is as holt-json.md describes it.  It needs a test here.
- **The programs must be the image's own pair**, `/usr/local/bin/bko-mondo` and `bko-holt`.  Both
  have to come from one commit (`/usr/lib/backotter/holt-mondo`).  So the command doesn't use
  `copy_tools`, which prefers a `bko-holt` from the stick's settings partition.
- **One set of options.**  Each `load` gets the same list.

### When layout refuses (step 2, exit 3)

`bko-mondo`'s JSON has a code, a text and a list `needs` (`name`, `why`, `offer`).

| Code | What the command does |
|---|---|
| `os_unsupported` | screen U |
| `os_unknown` | "Which system was it?", with the supported ones as a list; then step 2 again with `--set os=ID:VERSION` |
| `needs_answer` | one question for each entry of `needs`: `why`, then `offer` as the choices, or a line to type; then step 2 again with all answers, into a new file (`layout-2.json`; `--output` never overwrites) |
| `luks`, `md`, `zfs`, `multipath`, `dmraid`, `partial_backup`, `partition_image`, `arch`, `loader`, `fs_unsupported` | screen U, with the program's own reason |
| the media's codes (`medium_missing`, `mixed_backups`, `no_records`, ...) | section 2 |
| `no_program` | "The image lacks a program that this backup needs: <name>."  Should not happen: bzip2 and lzop are in the image |
| any other | the text as it is, then the offer of screen U if `check` without a layout can read the backup |

An answer is a guess too: `bko-mondo` lists it among the points to accept (`os_answered`,
`overruled`), so it is on screen 4.

### When the plan has problems (step 7, exit 4)

Nothing has been erased.  The text of each problem is shown.  Then:

| Code | What the person can do |
|---|---|
| `target_too_small`, `sector_size`, `read_only`, `boot_disk`, `running_root`, `no_such_disk` | choose another disk (screen 5) |
| `in_use`, `held_unreleasable` | "This disk is in use: <what>."  Look again, or stop |
| `duplicate_vg` | the "old disk is still connected" text of section 3 |
| `ours_busy` | a run before this one left something open: the command closes it itself (section 5) |
| `kernel_cannot_mount`, `tool_missing`, `lvm_too_old` | stop, with the text; a newer image may help |
| any other | stop, with the text |

The command also checks the plan itself, as `bko-stick-restore` does: the disks in it must be
the ones that were chosen, and no other.  And a UEFI layout must have its EFI system partition
mounted for the boot step (`bko-stick-stacks esp-unmounted`).

### BIOS and UEFI

The layout has `firmware.mode`.  `/sys/firmware/efi` says how this computer was started.

| Old computer | Started now | What happens |
|---|---|---|
| UEFI | UEFI | normal; `load` makes the firmware's boot entry |
| BIOS | BIOS | normal |
| BIOS | UEFI | warning on screen 3 |
| UEFI | BIOS | warning on screen 3, with "choose UEFI start"; `load` can't make the boot entry then |

It is a warning and not a refusal, since the person may want to move the disk to another
computer.

### The files only (screen U)

For a backup whose system can't be made again.  The steps:

1. `bko-mondo check MEDIA --json`: reads all sets; its `media` part has the counts.
2. One target disk.  Same rules, same screen 7, same ERASE.
3. One partition over the whole disk, one ext4 file system, mounted at `/mnt/bko-target`.
   With as many inodes as the backup has files, and a quarter more, if that is more than
   `mkfs.ext4` makes by itself.
4. `bko-mondo unpack MEDIA --target /mnt/bko-target`.  Exit codes as in step 10.
5. Unmount.

This is the only place where the new command itself makes a partition and a file system.  It is
short, but it erases a disk, so it uses the same function for the question as the whole
restore does.

---

## 5. Stopping, failing, running again

### What is safe when

| When | What was written | What to do |
|---|---|---|
| before ERASE | nothing | Ctrl-C is fine at any time |
| after ERASE, before the copy | the target is erased | run again |
| during the copy | part of the files | run again |
| during boot or close | all files | the command tries these two again first |

Before ERASE, Ctrl-C and a closed SSH session end the command: "Stopped.  Nothing was changed."
After ERASE they are ignored, as in `bko-stick-restore`, so that a stray key doesn't leave
half a system.  A `TERM` still ends it, after it has closed the disks.

### Running again

Nobody resumes a half-done copy.  `bko-mondo unpack` wants an empty tree (`target`), and it is
right: half-written files can't be told from whole ones.  So a new run starts at the beginning.
The command does this by itself:

1. **Close what is open.**  If `/run/bko-holt` has the marks of a run, `LOAD --only close
   --commit`.  Without this the next plan says `ours_busy`.
2. **Offer the short way.**  If the last run ended well up to and including the copy, and only
   the boot step or the closing failed:

   ```
   The last run copied all files, and stopped at: make the system start.
     1. Try that step again
     2. Start from the beginning, and erase the disk again
   ```

   The boot step can be run again for the same restore (layload.md, "The marks").  Choice 1 is
   offered only if the disks, the layout and the options are the same as in the run's record.
3. **Else from the beginning**: find, read, choose, ERASE.  The answers of the last run are shown
   as "last time: 2", but never taken without being asked.  The backup needn't be read
   again (screen 6) if the same media with the same sizes and times were checked in this
   session: "This backup was checked 12 minutes ago, and was good.  Check again?  [y/N]".
   After an I/O error it is always checked again.
4. `LOAD --only partition --commit` first, then `LOAD --through mount --commit`.  Without the
   first, `load` would take the partitions for done (its marks) and keep the old file systems,
   with half the files in them.

After a restart of the computer the marks and the logs are gone (they are in RAM).  Then it is
simply a first run onto a disk that isn't blank.

A power cut after ERASE: the disk won't start.  The backup is unharmed.  Run again.

### Only one at a time

`stick_lock` lets only one of the stick's tools run (`/run/backotter/stick.lock`).  The new
command takes the same lock.  Its message has to name the new tool too.  The console looks at
the lock before it starts bko-rescue, whose search mounts disks.

### Time and progress

Measured in the image, in a virtual machine with its disks in RAM (records of 2026-12-27):

| Backup | check | copy | boot step | all other steps |
|---|---|---|---|---|
| Debian 12, lzop | 30 s | 31 s | 39 s | 4 s |
| Debian 13, btrfs, 2.7 GB of files | 46 s | 50 s | 14 s | 6 s |
| another run of Debian 13, btrfs, the slowest one | 182 s | 206 s | 45 s | 16 s |
| Rocky Linux 10, LVM | 88 s | 87 s | 107 s | 13 s |

So reading the backup first **doubles** the time.  On a real computer with a USB disk, 500 GB
will take hours, twice.  Nobody has measured that.  The reasons to do it all the same: the
erase comes after the proof that the backup can be read; and a file system that is too small
shows before, not after.  See decision D3.

`bko-mondo` gives its progress on standard error as `bko-mondo check: 37%, WHAT`, at least at
each set and at most every 2 seconds within one.  The command reads these lines, and adds the
time so far and the time left (after 2 % and 30 seconds; as a rough number: "about 7 min").

If no line comes for 5 minutes, it adds: "No progress for 5 minutes.  The backup's disk may
have a fault."  It doesn't stop anything.

The boot step has no percent.  It shows the time so far, and "this can take some minutes".

### Memory

The image was tested with 4 GB (3,908 MiB seen by the system).  The lowest free memory in any
run was 3,109 MiB, and no more than 7 MiB of swap were used.  `bko-mondo` itself needs under
11 MB for a usual backup, and is held to a fixed bound for the rest (512 MiB; 344 MB measured
with 4.3 million files).

Below 3.0 GiB of RAM the image runs from the stick instead of from RAM (`lowmem_mode`).  The
command works there too, but the stick has to stay in.  Screens 0 and 9 say so.  It has not
been tested with less than 4 GB.

Nothing large goes to RAM: the logs of a run are about 1 MB.

---

## 6. Logs

Each run has a folder `/run/backotter/stick-mondo/<UTC time>/`, readable by root only:

| File | What |
|---|---|
| `run.log` | everything that was on the screen, each command, each exit code, each answer |
| `found.json` | what the search found |
| `layout.json`, `layout.txt` | the layout, and its page with the guesses |
| `check.json`, `check.txt` | the answer about the backup and the room |
| `plan.json`, `plan.txt` | `bko-holt`'s plan |
| `unpack.txt` | `bko-mondo unpack`'s report, whole |
| `bko-holt-log/` | a copy of `/run/bko-holt/log/` |
| `dmesg.txt`, `lsblk-start.txt`, `lsblk-end.txt` | |
| `options` | the list of `load`'s options, for running again |
| `RESULT` | one word, the reason, the step, the targets |

`/run` is RAM: **all of this is gone when the computer is switched off.**  Every end of the
command says so.  To keep it, the person presses `l`:

```
Save the logs to:
  1. the BackOtter stick (its BACKOTTER partition)
  2. another USB disk or stick
  3. don't save

The logs have the names of files from your backup, and no contents of files.
```

- The BACKOTTER partition is FAT, so Windows and macOS can read it.  It is mounted for writing
  only for this, and only after the person chose it.
- "Another USB disk" lists only file systems that aren't the backup's and aren't a target's.
- It writes one file, `bko-mondo-logs-<time>.tar.gz`, and says "Saved.  You can take it out
  now." after `sync` and unmount.

After a restore the boot step also leaves `bko-holt`'s log in the restored system, in
`/var/log/bko-holt/`.  That is what it does today.  The new command adds nothing there: a restore
writes only what the source had, and what `bko-holt` already writes.

Over SSH (the console's item 2) the files can be copied too.  That login is an ordinary user and
the folder is root's, so it takes `sudo`.

---

## 7. What is reused, what is new

### The form

Two files in `stick/layer/usr/local/bin/`:

- **`bko-stick-mondo`** (bash, new): the questions, the order of the steps, the lock, the log,
  the end.  It sources `bko-stick-lib`.
- **`bko-mondo-guide`** (Python, new): all that decides something from data, and starts nothing
  that writes: group the media, name what is missing, list the disks with the reason for each
  that isn't offered, turn `check`'s JSON into "fits / doesn't / larger by", compare file system
  IDs, check the plan's disks, and make the texts of the screens.  It reads JSON and gives
  text or JSON.  So it can be tested without a disk.

`bko-stick-restore` has the same division, with its Python inside the shell script.  A file of its
own is easier to test.

### Reused as it is

From `bko-stick-lib`: `stick_lock`, `say`, `step`, `run`, `die`, `must`, `find_stick`, `live_medium`,
`one_stick`, `disk_words`, `find_disks`, `real_disk`, `ro_guard`, `ro_release`, `release_mnt`,
`confirm_word`, `json_get`, `hsize`, `lowmem_mode`.

From `bko-store`: the scan's `lsblk`, `RO_OPTS`, `loop_mounts`, `seeds_of`, `uuid_sub` and `mount_ro`.
A new word `bko-store scan --mondo` uses the same walk over the disks, and asks a second
function "is there a Mondo medium here?".  So there is one place that knows how to mount a
disk without writing to it.

`menu` in the library ends the whole run at a wrong key.  That is right after a long password
question, but not here: the new command asks again.  It gets its own small `ask`.

### Moved from bko-stick-restore into bko-stick-lib

`from_ram`, `stick_here`, `stick_look`, `bk_disks`, `printable`, and the screen "THESE DISKS WILL BE
ERASED" as one function `erase_screen`.  They stay the same; `bko-stick-restore` then calls them
there.  Two copies of the question before an erase would drift apart (decision D9).

### Files to change

| File | Change | Lines, about |
|---|---|---|
| `stick/layer/usr/local/bin/bko-stick-mondo` | new | 700 |
| `stick/layer/usr/local/bin/bko-mondo-guide` | new | 600 |
| `stick/layer/usr/local/bin/bko-store` | `scan --mondo` | 150 |
| `stick/layer/usr/local/bin/bko-stick-lib` | the functions moved in; the lock's text | 120 |
| `stick/layer/usr/local/bin/bko-stick-restore` | the same functions out | -110 |
| `stick/layer/usr/lib/backotter/console` | item 7, its result screen, the dry run's refusal | 60 |
| `stick/linux/checks.sh` | items 5 and 6 look for `Choose [1-6]`; item 7 | 10 |
| `stick/boot-test.py` | `OLD_MENU` takes `[1-7]` | 5 |
| `testvm/test2/tests/` | section 8 | 900 |
| `testvm/mondo/stick.sh`, `stick-inner.sh`, new `guided.py` | section 8 | 350 |
| `mondo/src/layout/room.rs`, `mondo/src/cli.rs` | M1, below | 60 |
| `docs/` | this file, mondo-testing.md, the user's guide | |

**M1, a small change to `bko-mondo`.**  Two things in its JSON, no change to what it restores:

- `room[].larger_by_bytes`: how much larger the disk has to be, the number that is in `remedy`
  now (`gain` in `room.rs`);
- `room[].mounted_at`, `on`, `fit` and `holds_bytes` also in `layout --check --json`, without the
  read of the whole backup.

### What this re-keys in the image

By `stick/img-inputs.tsv`:

- `stick/layer/**` is `base` for **Linux only**.  Every change there means a full build of the
  Linux image, and no other;
- `stick/linux/**` checks are `tests` for Linux: the image's tests run again;
- `stick/boot-test.py` is `tests` for **all seven** platforms.  The one-line change there would
  make all seven run their tests again.  So it goes in together with another change of that
  file, or the console keeps `Choose [1-6]` out of its way (decision D1 has a form that needs no
  change);
- M1 needs a new pair of `bko-mondo` and `bko-holt` from one commit in `holt-bin`, for Linux;
- `stick/img-one.sh`, `make-img.sh`, `grub/`, `initrd/` aren't touched.

To build the image once and not three times, all of it goes in before the next Linux image.

---

## 8. Tests

### Unit tests, no disk, no virtual machine

In `testvm/test2/tests/`, in the way of `test_stick_restore_anydisk.py` (fake `lsblk`, `blkid`,
`mount`... that read a JSON file; the script's functions run alone):

| File | What |
|---|---|
| `test_mondo_guide.py` | each decision in `bko-mondo-guide`, from saved JSON of real runs |
| `test_store_scan_mondo.py` | the search: names, depth, renamed files, an ISO that isn't Mondo's, two backups in one folder, one backup on two disks, a medium twice, one missing, no last one |
| `test_stick_mondo.py` | the whole command with **fake** `bko-mondo` and `bko-holt` on a terminal (a pty) |
| `test_console_launcher.py` | item 7; refused in a dry run |

The fakes write each call into a list, and end with the exit code the test gives them.  The
tests that matter most:

1. **Without the word ERASE no fake is ever called with `--commit`.**  For every answer that isn't
   `ERASE`: Enter, `erase`, `yes`, end of input, Ctrl-C.  For every screen.
2. The stick's and the backup's disks are never in `--map`, `--erase` or `--only-disk`.
3. Every `load` call of a run has the same options.
4. Each row of the tables in section 4: code in, screen out.
5. 7 together with damage: both are shown.
6. Text from the backup with control characters comes out harmless.
7. No screen is wider than 80 columns.

### In the private image

`stick.sh NAME ... --guided`: the same test as today, with the same two extra disks that must keep
their SHA-256, the same comparison of the files, the same start of the restored system.  Only
the middle differs.  `guided.py` sits at the console's screen (as `img-boot.py` does), waits for
the exact words of each screen, and types the answers.

It must reach the same result as the separate commands: the files are compared with the source
as now, and the list of `bko-holt` and `bko-mondo` calls in `run.log` must be the one that
`rescuer.sh steps` runs, plus the options.

First runs, one each:

| Backup | Why |
|---|---|
| Debian 12, lzop, BIOS | the simplest |
| elementary OS 8, UEFI | UEFI, a larger disk, "give the new room to /" |
| Rocky Linux 10, LVM | `fill-lv` |
| Debian 13, btrfs | "can't be said beforehand" |
| a backup cut into 3 ISO files | several media |
| a source with 2 disks | needs a new backup; not restored for real by anyone yet |
| a backup of a system that isn't supported | the files only |

A run like this took 242 seconds on 2026-12-27 (Debian 12, lzop).

### Faults to plant

Each must end on the right screen.  After each that stops before ERASE, **all** disks must have the
SHA-256 they had.

| Fault | Expected |
|---|---|
| no backup connected; then connected, Enter | found the second time |
| ISO 2 of 3 missing | screen 2 |
| two different backups in one folder | a list of two |
| a byte changed in a set | screen 6, "damaged"; with the word, the rest is restored |
| ISO cut off at half its size | screen 6 or a refusal, never a crash |
| an ISO file of something else, an empty `.iso`, 300 `.iso` files | passed over; the limit is told |
| `ERASE` not typed; `erase` typed | nothing changed |
| only the stick and the backup's disk are connected | "no disk here can be used" |
| the old disk is still connected (same IDs) | stops before ERASE |
| the target is too small | not offered |
| the files don't fit | screen 6, another disk |
| the backup's disk is pulled during the check; during the copy | stops; the second one says "erased" |
| the target gives write errors (`dmsetup`, `error`) | "didn't finish"; a second run onto a good disk works |
| the power is cut during the copy | a new run from the beginning works |
| the boot step is made to fail once | "Try that step again" works |
| two consoles start the command | the second one refuses |
| BIOS backup, image started with UEFI | the warning |
| a machine with 2 GiB of memory | runs, from the stick |

### On a real computer

No Mondo backup has been restored on real hardware.  One run on one of the testbeds should come
before the command is announced to anyone (decision D10).

---

## 9. What the first version leaves out

Shown by the command itself: `bko-stick-mondo --help`, and on the "none found" screen with the
key `?`:

```
This version can't restore:
  - from a network share (NFS, Windows).  Copy the ISO files to a USB disk first
  - from tape
  - several discs with one drive.  Copy the discs to a USB disk first
  - backups with a missing disc or file
  - differential backups (only what changed since a full one)
  - computers with encrypted disks (LUKS), software RAID (md), ZFS, or a btrfs
    on more than one disk.  Their files can be copied out
  - systems other than those that BackOtter knows (bko-stick-mondo --systems)
  - onto a disk that is smaller than the old one
  - onto a USB disk
```

`--systems` prints the list: Debian 12, 13, 14; Ubuntu 24.04, 26.04; Linux Mint 22; Zorin OS 18; KDE
neon; elementary OS 8; TUXEDO OS 24.04; Devuan 6; Kali; Rocky Linux, AlmaLinux and CentOS Stream
10; Fedora 44, 45; Nobara 44; Ultramarine 45.  It has to come from `bko-mondo`, not from a copy:
today the list is only in the text of the refusal `os_unsupported`.  A word for it is a third,
tiny part of M1.

Also left out, not shown: an entry in the image's start menu; screens in bko-rescue; German or any
other language; answers from a file (no unattended restore).  `bko-mondo` and `bko-holt` have
what an unattended one needs (mondo-layout.md, "An unattended restore").

### bko-rescue

mondo-options.md ("Order of work", step 4) planned Mondo screens in bko-rescue.  This command
comes first, since it is smaller and shows what the questions have to be.  `bko-store scan
--mondo` and `bko-mondo-guide` give JSON, so bko-rescue can use both later.

---

## 10. Decisions

| # | Question | Choices | Recommendation |
|---|---|---|---|
| D1 | Where does it start? | (a) only by typing `bko-stick-mondo` in the shell; (b) also item 7 in the text menu; (c) also an entry in bko-rescue's first screen or in the start menu | **(b)**.  But know this: the image starts bko-rescue, and the text menu is one step behind it (Shell, then `menu`).  So for now the instructions say "press the key for Shell, type `bko-stick-mondo`".  (c) should follow soon; it changes bko-rescue or the start menu of the image, and tests with them.  To leave `boot-test.py` alone, the menu's question can stay `Choose [1-6]: ` with an item `m) Restore from a Mondo Rescue backup` |
| D2 | Two typed words: `accept` for the guesses, `ERASE` for the disks? | (a) both; (b) only ERASE | **(a)**.  They are two different things.  Someone may accept the guesses and still have chosen the wrong disk |
| D3 | Read the whole backup before the erase? | (a) always; (b) ask; (c) never, `unpack` finds damage too | **(a)** in the first version.  It doubles the time, but the old disk's content is lost only once the backup is known to be good.  Later (b), with "yes" as the default |
| D4 | Several discs and one drive | (a) say how to copy them on any computer; (b) the command copies them, disc by disc, to a USB disk that the person chooses | **(a)** first.  (b) writes to one more disk and needs its own questions and tests; add it if someone asks |
| D5 | Smaller target disks | (a) not offered; (b) offered for ext4 and XFS, when `load` says that the data fit | **(a)**, until one restore onto a slightly smaller disk has been tested.  Then (b) at once: replacement disks are often a few megabytes smaller |
| D6 | USB disks as targets | (a) no; (b) with `--allow-usb`, shown in a list of their own | **(a)**.  The USB disk that is connected is most often the backup, or someone's other backup |
| D7 | A damaged backup | (a) refuse; (b) go on after the typed word `damaged`, with the list shown | **(b)**.  Often it is the only backup there is |
| D8 | An unsupported system: copy the files out? | (a) only say how; (b) offer it (screen U) | **(b)**.  It is what the person needs most in that moment.  About 150 lines and one more test |
| D9 | Move the shared functions into `bko-stick-lib`? | (a) move; (b) copy, and leave `bko-stick-restore` alone | **(a)**, as a commit of its own, with `bko-stick-restore`'s tests run before and after.  It touches a tool that works, but there should be only one ERASE screen |
| D10 | When may people be told of it? | (a) after the runs in the image; (b) after one restore on a real computer too | **(b)**.  It needs a testbed's disk, so it needs the user's word for that run |
| D11 | The change M1 in `bko-mondo` | (a) make it; (b) work without: ask about the new room after the check, and only show `remedy`'s sentence | **(a)**.  Small, adds only fields.  With (b) the command can't tell by itself whether a chosen larger disk is large enough |
| D12 | Damaged or missing media: restore in part when a disc is **missing** | (a) leave as it is: refused; (b) teach `bko-mondo unpack` to go on without a medium | **(a)** for now, **(b)** as the next piece of work on `bko-mondo`.  A lost disc is a likely thing with a ten-year-old backup, and today it makes all others useless |
| D13 | The name | `bko-stick-mondo`; `bko-mondo-restore`; `restore-mondo` | **`bko-stick-mondo`**, like `bko-stick-backup` and `bko-stick-restore` |

---

## Order of work

1. Check exFAT and NTFS in the image.  M1 in `bko-mondo`, with its tests.
2. Move the functions (D9).  No change in what `bko-stick-restore` does.
3. `bko-store scan --mondo` and `bko-mondo-guide`, with their unit tests.
4. `bko-stick-mondo`, with fake programs.  Then the text menu.
5. The Linux image (one build), `stick.sh --guided`, the seven runs, the planted faults.
6. A review of its own for steps 2 and 4: they decide what is erased.
7. A real computer (D10).  Then the user's guide.

New: about 1,600 lines of program and 1,250 of tests.  Nothing in `holt/`, and nothing in how
`bko-mondo` restores.

## What was checked, and what wasn't

Read in the code or in the records of real runs: the commands and their options, the exit codes, the
codes of the refusals, what `load` does with larger and smaller disks, the mount options, the
image's inputs, the times and the memory.

Not checked, and to be settled while building:

- whether the image's kernel has the drivers for exFAT and NTFS;
- what `mkfs.btrfs` does when the old disk with the same ID is connected;
- how long a large backup takes from a real USB disk;
- a Mondo USB stick (its content on a file system, no ISO file): no such backup was restored;
- a restore with less than 4 GB of memory, onto two disks, or onto a smaller disk.
