# Restoring an old Mondo Rescue backup with one guided command

Status: version 1 is built, 2026-12-29, with the recommended choice for each decision in section 10
(user, 2026-12-29; D1: (b), so bko-rescue is as it was).  What the parts pass to each other, and where
the code differs from this paper, is in mondo-guided-interfaces.md; the user's guide is
docs/bko-stick-mondo.md.  What three reviews of the first draft changed is in section 11, and so is what
three reviews of the program changed.

Tested: each part, and the whole command on a terminal, with stand-ins for the disks, `bko-mondo` and
`bko-holt` (section 8, "Unit tests").  **Not tested yet**: anything in the image.  `stick.sh
--guided` is written, and hasn't run; so the six first runs, the planted faults, and a real
computer are all still to come.  Step 5 of "Order of work", the review, is done (2026-12-29).
Not built: the second piece, and what section 9 leaves out.

This is about someone who has an old Mondo Rescue backup and wants the computer back.  The backup
is on one disc, or in ISO files on a USB disk.  They start BackOtter's Linux rescue image and type
one command, `bko-stick-mondo`.  It finds the backup, asks a few questions, and restores.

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
| plan | what `bko-holt load` says it would do, before it does it; its hash is `plan_sha256` |

## The rules

1. Before the person types ERASE, the command writes to no disk.  Its mounts are read-only.  Two
   exceptions, both said on the screen: it closes what an earlier run left open on that run's
   target, and it saves the logs where the person says.
2. A disk is erased only after the screen has shown its name, model, serial number, size and
   content, and the person has typed `ERASE`.
3. The BackOtter stick, and **every** disk on which the search found **any** Mondo medium, are
   never offered as a target.  That includes other backups, and a second copy of this one.
4. No target is chosen in advance.  Mondo records no serial numbers, so the command can't
   know which disk was which.  It never pairs disks by order or by size.
5. The whole backup is read once before anything is erased.
6. Every guess can be read, with what happens if it is wrong.
7. The command never changes a restored file, and never "repairs" the restored system.
8. The command itself makes no partition and no file system.  Only `bko-holt` erases, and only
   with the hash of the plan that belongs to the ERASE screen.

## The flow

1. Find the backups, read-only.
2. Show the old computer: "Is this the computer you want back?"
3. Show the guesses: the word `accept`.
4. Choose a disk for each old disk, and what gets the new room.
5. Look at once for what would stop the restore: a disk with the same IDs, `bko-holt`'s plan.
6. Read the whole backup: is it damaged, do the files fit?
7. Make the plan again, show the disks: the word `ERASE`.
8. Look once more: same disks, backup still there.  Then erase, and make the file systems.
9. Copy the files, make the system start, close the disks.
10. Say what was restored, what wasn't, and what to do if the computer doesn't start.

A usual run asks for: Enter, `y`, `accept`, the disk, the new room, Enter (after the long read), `ERASE`, Enter.

---

## 1. What the user sees

The screens below are the exact words, with an example's values.  `>` marks what the person
types.  Text from the backup or from a disk (names, labels) is printed without control
characters.  A screen that is longer than the terminal is shown a page at a time.

A wrong answer never ends the command: it says what was typed and asks again.  `q` stops, and
so does the end of the input.

What was typed before a question was on the screen is no answer to it, at any question.  After a long
text that is no question (the details, the list of what can't be restored), and after the result of
the long read, the command waits for Enter: on a console of 24 lines the next screen would push the
text away.

### Screen 0: start

```
BackOtter: restoring a computer from a Mondo Rescue backup

This command finds the backup, asks which disk to restore onto, and restores.
Nothing is erased until you type ERASE.  You can stop before that with Ctrl-C.

Have ready:
  - the backup: a USB disk with its ISO files, or its disc.  If it is on
    several discs, they have to be copied to a USB disk first
  - the disk to restore onto.  Everything on it will be erased.

Is the old computer's own disk still connected?  It may have newer files than
the backup.  To keep them, switch the computer off and unplug that disk now.

The keyboard has the US layout.

Press Enter to go on.
```

The line about the keyboard comes only on the computer's own screen (`keyboard_note` tells that
from SSH).  If the layout was changed in bko-rescue's Keyboard screen, the line is left out.

### Screen 1: looking for the backup

```
Looking for Mondo backups.  Nothing is written.
  /dev/sdb1  (ext4, labelled backups)   ... a Mondo backup
  /dev/sda2  (ext4)                     ... none
  /dev/sda3  (LUKS)                     ... encrypted, not looked at
```

With one complete backup the command goes straight to screen 3.  With several:

```
Found 2 Mondo backups:

  1. deb13, made Sun Dec 27 11:35:28 UTC 2026
     3 ISO files in backups/ on /dev/sdb (WD Elements, 1.8T, serial WX1234)
     all 3 discs are there
  2. deb13, made Sun Dec 27 11:35:28 UTC 2026: another copy of 1
     3 ISO files in old/ on /dev/sdc (Samsung T7, 931.5G, serial S6X2)
     all 3 discs are there

Which one?  1-2, or q to stop:
```

None found:

```
No Mondo backup was found on any disk or disc.

A Mondo backup is one or more files such as mondorescue-1.iso, or a disc that
has a folder named "archives".  Plug in the disk, or put in the disc.  ISO files
have to be in the disk's top folder, or at most 4 folders down.

Enter: look again   ?: what can't be restored   q: stop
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

```
Backup of deb13: Debian GNU/Linux 13 (trixie), made Sun Dec 27 11:35:28 UTC 2026
3 ISO files in backups/ on /dev/sdb (WD Elements, 1.8T, serial WX1234)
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

`bko-mondo`'s own page is written for experts: it has the names of file system features, and
commands to type.  The command makes a short page of its own from the JSON
(`layout.mondo.open[]`: `code`, `level`, `what`, `risk`):

```
Mondo didn't write down everything.  BackOtter filled in 5 points:

  If one of these is wrong, the restored system may not start:
    - how the file systems on vda1 and vda3 were made (2 points)
    - which disk the computer starts from: vda

  These will be gone or unprotected after the restore:
    - swap file /swapfile: it isn't in the backup

  These may differ from the old computer:
    - the disk's ID

Your backup stays as it is, so you can try again.

d: details   q: stop   Type accept to go on:
> accept
```

- The headings are those of the program's levels (mondo-layout.md, "Levels").  The worst level,
  `stop`, comes first: "If one of these is wrong, the restore can stop halfway, with the disks
  already erased."
- A code that the tested backups gave has a plain line in `bko-mondo-guide`.  For any other, the
  program's own `what` is shown.  So no point is ever left out.
- `d` shows the program's whole page, with its reasons, page by page.  It is in the log too.
- With "tested" on screen 3, one line is added: "Restores of this system with such guesses have
  been tested."
- With nothing to accept, this screen is left out.

Someone who knows that a guess is wrong can't correct it here in the first version.  The details
name the option (`--set`), and the separate commands take it.

### Screen 5: the disk to restore onto

```
The old computer had 1 disk.  Choose the disk that takes its place.
Everything on the disk that you choose will be erased.

  1. /dev/sda  (Samsung SSD 870, 465.8G, serial S5Y1, SATA)
       sda1 ntfs "Windows"
       sda2 ext4, holds Ubuntu 22.04.5 LTS
  2. /dev/nvme0n1  (KINGSTON NV2, 931.5G, serial 50026B, NVMe)
       nothing that is recognised

Not offered:
  /dev/sdb  (WD Elements, 1.8T, serial WX1234): it holds the backup
  /dev/sdc  (Samsung T7, 931.5G, serial S6X2): it holds a Mondo backup too
  /dev/sdd  (SanDisk Ultra, 57.3G, serial 4C53): the BackOtter stick
  /dev/sde  (Kingston DT, 14.4G, serial 60A4): connected by USB
  /dev/sdf  (SATA DOM, 7.5G, serial 3JV1): smaller than the old disk (16 GiB)

Old disk vda (16 GiB, starts the machine) goes onto:  1-2, or q to stop
> 2
```

A disk that looks like the old computer's own (section 3) has one more line in this list:
`looks like the old computer's own disk`.

The search can't see everything (section 2): an encrypted partition, an ISO file that can't be
opened, a file system with too many ISO files.  A disk with something of that kind is still offered,
with a line here, on screen 7, and in the question where the logs go:

```
       It can hold a Mondo backup that wasn't seen: /old/m-1.iso on nvme0n1p1
       (it can't be opened).
```

A disk that wasn't there in the search has "It wasn't searched for a Mondo backup."

For a larger disk:

```
/dev/nvme0n1 is 915 GiB larger than the old disk.

  1. Give the new room to / (ext4 on vda3)
  2. Leave the new room unused

Choose 1-2:
```

With several disks, the question is asked once for each old disk, and a disk that was chosen
isn't offered again.  The pairs are shown on screen 7, which has `b` to go back.

### Screen 6: reading the backup

```
Reading the whole backup, to look for damage and to see that the files fit.
Nothing is erased yet.  This takes about as long as the restore itself.
You can leave the computer alone: it asks you once more before it erases.

  37%, set 43 of 0 to 116        running for 4 min, about 7 min left
```

Good:

```
No damage was found.  The files fit:
  /      (btrfs on vda3)  the files take about 2.4 GiB, and it holds 11.5 GiB
  /boot  (ext4 on vda1)   the files take about 107.6 MiB, and it holds 926.3 MiB

Mondo saved 21,344 files without a checksum.  Damage in those can't be seen.

Press Enter to go on, or type q to stop.
>
```

"No damage was found" and not "the backup is good": about half of the files can have no checksum
(`no_checksum`, mondo-unpack.md).  What `bko-mondo` notes about the records (`records`: a last set
that may be missing unseen, a set without a file list) is shown here in its own words, under
"Also:".

Files that never were in the backup.  This is common, and asks for nothing:

```
4 files weren't saved when the backup was made: they were gone, or couldn't be
read.  This is common.  They can't be restored:
  /var/lib/app/session.1
  ... and 3 more: /run/backotter/stick-mondo/20261227-191500/check.txt
```

Damage:

```
PART OF THIS BACKUP IS DAMAGED.

  damaged: 313 of 98,211 files, in /home, /usr
  WARNING: files in /usr are among them.  The system may not start without them.

  set 7 can't be read past a point: 312 files
  /home/ann/film.mkv: its data are damaged
  The whole list: /run/backotter/stick-mondo/20261227-191500/check.txt

Everything else can be restored.
Another copy of this backup is on /dev/sdc.

o: use the other copy   q: stop   Type damaged to restore the rest:
```

The warning comes if `/bin`, `/boot`, `/etc`, `/lib*`, `/sbin` or `/usr` is hit.  The line about
another copy, and `o`, come only if there is one.

The backup's disk gave read errors:

```
The disk with the backup (/dev/sdb) couldn't be read everywhere.
This can be a loose cable, or the disk is wearing out.  Nothing was erased.

  1. Read it again.  First try another cable or another USB port
  2. Go on with what could be read
  3. Stop.  If it happens again, copy the ISO files to another disk, and
     restore from there

Choose 1-3:
```

Choice 2 leads to the damage screen, and is there only if the disk still answers.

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
THIS DISK WILL BE ERASED

  /dev/nvme0n1
     model      KINGSTON NV2
     serial     50026B
     size       931.5G
     connected  NVMe
     on it now:
       nvme0n1p1   512M  vfat
       nvme0n1p2   931G  ext4  "data"   holds Debian GNU/Linux 13 (trixie)

  This looks like the old computer's own disk.  The backup was made
  Sun Dec 27 11:35:28 UTC 2026.  Files made or changed after that may be only
  on this disk, and will be lost.  To keep them, stop, and restore onto
  another disk.

Then this is written to it:
  deb13: Debian GNU/Linux 13 (trixie), made Sun Dec 27 11:35:28 UTC 2026
  vda (16 GiB) -> /dev/nvme0n1, the new room goes to /
  The backup was read 3 minutes ago: no damage was found.

These are left alone:
  /dev/sda (Samsung SSD 870, ...)   /dev/sdb (the backup)   /dev/sdd (the stick)

Everything on /dev/nvme0n1 will be erased.  This can't be undone.
b: choose another disk   q: stop   Type ERASE to go on:
> ERASE
```

With several disks the first line is `THESE 2 DISKS WILL BE ERASED`, each has its block, and the
last question names them all.

A disk's block gets these lines where they are true:

| When | Line |
|---|---|
| it has file system IDs of the backup | the paragraph above ("the old computer's own disk"), with "or an earlier restore of this backup" if this session made one there |
| it is part of an LVM group, a RAID, or a btrfs or ZFS that is also on a disk that isn't erased | `Part of a group with /dev/sdg.  What the group holds is lost on both.` |
| `bko-holt` couldn't read all of it (`unread` in the plan) | `Couldn't be read everywhere: there may be more on it than is shown.  The disk may be failing.` |
| `pvs` couldn't say which disks an LVM group is on | `Part of an LVM group that couldn't be read.  Data on other disks may be lost too.` |
| the search couldn't see all of it | the line of screen 5 about a backup that wasn't seen |
| the plan has notes with "WARNING" | `bko-holt, which makes the disk, warns of this:`, and each of them |
| no start entry can be made in the firmware (section 4, "BIOS and UEFI") | `This computer's firmware can't be written to now, so no start entry is made in it.` and what is done instead |
| several disks are erased | `No Mondo backup of a computer with several disks has been restored by us yet.` (until a test has) |

Anything but the word:

```
You typed: erase
Nothing was erased.  Type ERASE in capital letters, or q to stop:
```

On a keyboard with another layout, the person sees `You typed: ERQSE` and can find the right key.

### Screen 8: restoring

```
Restoring.  Leave the computer on, and leave the backup connected.

  [done]  erase the disk                           1 s
  [done]  make partitions and file systems         2 s
  [now ]  copy the files                           37%, 4 min, about 7 min left
  [    ]  make the system start
  [    ]  close the disks
```

The lines are printed one after another, not redrawn.  Only the line with the percent is
rewritten in place, and only on a terminal; a serial console or a pipe gets a new line at
most every 10 seconds.

If `bko-mondo unpack` has to count the files first (section 5, "Time"), that has a line of its own:
`[now ]  count the files once more`.

If no line of progress comes for 5 minutes:

```
No progress for 5 minutes.  You can wait.  If nothing changes for 30 minutes,
you may switch the computer off.  Your backup won't be harmed.  You then start
again from the beginning.
```

### Screen 9: the end

```
RESTORED: deb13, onto /dev/nvme0n1.

1. Take the BackOtter stick out.
2. Unplug the backup's disk, and the old computer's disk if it is connected.
3. Press Enter to start the restored system.

If it doesn't start (take a photo of this screen):
  - In the firmware's start menu, choose KINGSTON NV2.
  - In the firmware's settings, choose "Legacy" or "CSM" start: the old computer
    started with BIOS.
  - Start BackOtter again.  Your backup is unchanged, and you can restore again.
  - To ask for help, you need the logs of this run.  They are gone when the
    computer restarts.  Press l to save them now.

Enter: start it   l: save the logs   p: power off   m: menu
```

If the image runs from the stick and not from RAM, step 1 is "Leave the BackOtter stick in until the
screen goes dark, then take it out."

If something wasn't restored as it was, the first line is `RESTORED, BUT NOT EVERYTHING: ...`, and
then:

```
The system was made to start.  Not as in the old computer:
  4 files weren't saved when the backup was made
  313 files are damaged or lost (you typed "damaged")
  2 files couldn't be written as they were
  The whole list: /run/backotter/stick-mondo/20261227-191500/unpack.txt
```

If the boot step gave warnings, they are here as well (`The step that makes the system start gave 2
warnings:`).  The first line stays `RESTORED`: `bko-holt` calls the step done.  If no start entry was
made in the firmware, the screen says so, and how to start the disk from the firmware's menu.

What an expert can check in the restored system (`check_now` in the JSON) goes to the log, with one
line here: "What to check in the restored system: l saves it with the logs."

### Screen F: failed after ERASE

```
THE RESTORE DIDN'T FINISH.

It stopped at: copy the files
Why: the disk with the backup (/dev/sdb) couldn't be read any more

/dev/nvme0n1 was erased and won't start as it is.  Your backup wasn't changed.

What you can do:
  Try another cable or USB port for the backup's disk.  Then run it again.
  It starts from the beginning.

Enter: run it again   g: go on with what was copied
l: save the logs      m: menu      p: power off
```

`g` is there only for this cause, and only if the copy came to its end.  It runs the boot step and
ends with "RESTORED, BUT NOT EVERYTHING".  It is the way out if the backup's disk gets worse with
each reading.

The words after "Why" and "What you can do" depend on the cause:

| Cause | How the command knows | What it advises |
|---|---|---|
| the backup can't be read | the copy found damage that the check didn't (section 4) | another cable or port; if it happens again, copy the ISO files to another disk |
| the target can't be written | `unpack` ends with 1 and names the target; or `bko-holt` failed, and the kernel's log has a write error for that disk; or the target is gone or read-only in step 11a | "This disk seems to be failing.  Choose another." |
| the target is full | `unpack` ends with 1, "No space left" | a larger disk, with the new room for that file system |
| the boot step or the closing failed | the step | "Try that step again" (section 5) |
| anything else | | "Save the logs, and ask for help with them." |

After the same reason twice, Enter no longer runs it again: the person has to choose.  For the first
three rows the cause is the reason.  For the others it is the same step with the same words.

Right after a failure the command looks at the targets.  If one can be another disk now ("Running again"
below has the rule), no name stands before "was erased": "The disk was erased and won't start as it is."  And
below the advice: "If you run it again, it searches the disks for backups first, in case /dev/nvme0n1 is
another disk now."  A target that is gone isn't another disk.

In a second try the disk has been erased already.  So no screen of it says "Nothing was erased", but
"Nothing more was erased".

### Screen U: a system that can't be restored whole

```
BackOtter can't make this computer again.
  the system is openSUSE Leap 15.6; <the reason that bko-mondo gives>

Its files are safe.  They can be copied out of the backup, onto a disk that has
an empty Linux file system (ext4).  Someone who knows Linux can make one on
another computer.  Connect that disk here, and type these two commands.
They erase nothing:

  mount /dev/sdX1 /mnt/bko-target
  bko-mondo unpack --media /run/... --media /run/... --target /mnt/bko-target

sdX1 is the new disk's partition: "lsblk" shows it.  The result is a disk with
files.  It doesn't start a computer.  Any computer with Linux can read it;
Windows and Mac need extra software for that.

The backup stays open (read-only) until you switch the computer off.

Press Enter to end.
```

The folders of the chosen media are filled in.  `unpack` refuses a target that isn't empty or isn't
a mount point, so a wrong partition with files in it isn't written to.  The command makes the folder
`/mnt/bko-target` (in RAM) before it shows this screen.

This is all that the first version does for such a backup.  A guided copy is the **second piece of
work** (section 9), and should be there before people are told of the command: many real backups are of
systems that BackOtter doesn't know (mondo-testing.md, "Risks").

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
   files a file system; if there are more, the screen says so.  A folder that is itself a medium
   (a Mondo USB stick, or a copy of a disc's content) counts too.
2. Each optical drive (`/dev/sr*`) with a disc in it, and a disk or partition that an ISO file was
   written to directly.

An ISO file is looked into by mounting it read-only.  One that has no
`archives/THIS-CD-NUMBER` is let go at once.

The person can't name a folder in the first version.  For a folder, the command would have to find
out by itself which disks are under it, through loop devices, LVM and RAID, so that none of them is
offered as a target.  Without it, the search knows the disk of each medium, since it began there.

The search looks in ext2/3/4, XFS, btrfs, F2FS, FAT, exFAT and NTFS: the list that `bko-store
scan` has (`RO_OPTS`), and ISO 9660 and UDF, which are new.  Whether the image's kernel has the drivers
for exFAT and NTFS wasn't checked for this paper.  It matters, since many USB disks have one of
them.  It is the first thing to check when this is built.  If one is missing, the screen says:

```
  /dev/sdb1  (ntfs)  ... BackOtter can't read this kind of file system.
                         Copy the ISO files to a disk with ext4, FAT or XFS.
```

(A FAT32 disk can't hold a file of 4 GiB or more; DVD-sized ISO files can be larger.)

Encrypted disks (LUKS), LVM groups that aren't active and RAID members aren't opened.  They
are named on the screen as "not looked at", and where their disk is offered (screen 5).  The same goes for
a group of which only some volumes are active.  A file system with folders more than 4 levels down has "none
up to 4 folders down", and its disk a sentence that says so.

### Always read-only

The mounts are the ones `bko-store scan` and `stick.sh` use now:

| File system | Options, with `nodev,nosuid,noexec` |
|---|---|
| ext3, ext4 | `ro,noload,loop` |
| ext2 | `ro,loop` |
| XFS | `ro,norecovery,loop` |
| btrfs | `ro,rescue=nologreplay,subvolid=5`: the whole of it, whatever its usual subvolume is |
| F2FS | `ro,norecovery,loop` |
| FAT, exFAT, NTFS | `ro` |
| an ISO file or a disc | `ro` (an ISO file through `loop`) |

`loop` matters: `ro,noload` alone doesn't keep ext4 from clearing its orphan list or noting an
error (the comment at `RO_OPTS` in `bko-store`).  The loop device is itself read-only.

- `ro_guard` and `ro_release` aren't used, as `bko-stick-restore` doesn't use them either.
  They look for a mount by the partition's name, and a mount through a loop device has another
  name: `ro_release` would make a partition writable that is still in use.
- A file system that the person has mounted already is read through a read-only bind of that mount, as
  `choose_backup` in `bko-stick-restore` does.  A btrfs of which only a subvolume is mounted is mounted
  once more, whole and read-only.  Where only a part of a file system can be seen, the screen says so.
- The proof is a test: after the search, each kind of file system has the SHA-256 it had.

**Order of closing**: first the ISO files, then the file systems they are on.

The chosen backup stays mounted until the end.  All others are unmounted.  Their disks stay held
back as targets (rule 3), though nothing is mounted from them any more: `bko-holt` refuses only what
is mounted or in use, so here the command has to keep the list itself.

**bko-rescue's own search.**  Someone who comes from bko-rescue's shell may have file systems mounted
by its search, under `/run/bko-store`.  A target among them would be refused as `in_use`.  So the
command first runs `bko-store release` for this console, as bko-rescue does before it plans.

### Several media

`bko-mondo` wants all media of a backup in one call, in any order: `--media DIR...`.  The
search puts them together by `SERIAL-STRING` **and the folder** they are in:

| What is found | What the command does |
|---|---|
| numbers 1 to N, and N has no `NOT-THE-LAST` | "all N discs are there" |
| the same backup, complete, in two places | two entries in the list; the second says "another copy of 1".  They are never mixed |
| no place has all of them, but two places together do | taken together, if no number is there twice |
| a number is missing, or the last one has `NOT-THE-LAST` | screen 2.  `bko-mondo` refuses it too (`medium_missing`) |
| the same number twice in one folder | screen 2, with both names: "Move one of them away."  `bko-mondo` refuses both together (`medium_twice`) |
| a medium with no `SERIAL-STRING` | grouped with media in the same folder with the same name before the number; `bko-mondo` has the last word |

The search only sorts.  Whether a backup is good is `bko-mondo`'s answer.

### Discs

`bko-mondo` needs all media at the same time (`discs()` in `mondo/src/media.rs`).  So:

- a backup on **one** disc: works, straight from the drive;
- several discs, each in a drive of its own: works;
- several discs and **one drive**: the discs have to be copied to a disk first:

```
This backup is on several discs, and this computer has 1 drive.  BackOtter needs
all discs at once.  Copy each disc to a file on a USB disk, on another computer:

  Windows, Mac:  save each disc as an .iso file, with a program that burns discs
  Linux:         open a terminal in the USB disk's folder, and type
                     dd if=/dev/sr0 of=mondo-1.iso bs=1M
                 then the next disc, with mondo-2.iso, and so on

Then connect that disk here, and run this command again.
```

A command that copies the discs on this computer is decision D4.

### Incomplete or damaged

- **A medium or a set is missing**: `layout`, `check` and `unpack` all refuse
  (`medium_missing`, `set_missing`).  Nothing can be restored from such a backup today, not
  even in part.  The screen says so plainly.
- **A set or a file is damaged**: `check` finds it before anything is erased.  `unpack` restores
  the rest.  Screen 6 asks for the word `damaged`.
- **The records can't be read** (`no_records`): the backup can't be used.  Screen: "Mondo's own
  records in this backup can't be read: <text>.  Without them BackOtter can't restore it."
- **Differential** (`differential`), **tape and streams** (`media_type`): the program's text,
  and "This kind of backup can't be restored with BackOtter."

---

## 3. Choosing disks

### Which disks are offered

`bko-mondo-guide` sorts the disks by the rules of `find_disks` in `bko-stick-lib` (only real disks;
the stick, read-only disks and held ones left out; USB and SD card apart):

| Disk | Offered |
|---|---|
| internal, as large as the old one or larger | yes |
| internal, smaller | no (decision D5) |
| USB or SD card | no (decision D6) |
| the stick, any disk with a Mondo medium, a read-only disk | never |
| one that can't be told from another disk (below) | no |
| a disk with another sector size (4096 instead of 512) | no: `bko-holt` refuses it (`sector_size`) |

All that aren't offered are listed with the reason, so that nobody wonders where a disk went.
Someone who wants to use a disk with a Mondo backup on it has to stop and remove that backup first.

"Internal" means only "not USB and not an SD card".  A disk in a case with an eSATA or FireWire cable
counts as internal.  So screens 5 and 7 show how each disk is connected.

There is no default answer, also with only one disk.

**The disks of a medium**: the disk under its partition, and for a btrfs every disk of that file
system, as `bk_disks` in `bko-stick-restore` finds them.

**Disks that can't be told apart.**  The plan's hash has a disk's name, by-id link, size, serial number
and WWID, and nothing of its content.  Two disks of one size and model without those numbers, or
with the same ones (`serial_shared` in the plan), look alike to it.  If one of them is a held disk or
could be mixed up with a target, neither is offered: "can't be told from /dev/sdh.  Unplug the one
that you don't need."

### How the choice is given to bko-holt

- `--map OLD=/dev/disk/by-id/...` for each old disk.  The kernel's names can change between two
  starts.  A disk without such a link is given by its `/dev` name;
- `--only-disk DISK` for each target: `bko-holt` then leaves every other disk alone;
- `--erase DISK` for each target.  `bko-holt` wants it for a disk that isn't blank, and gives
  the code `erase_required` without it.

These options, and `--fit` below, are the same in **every** `load` command.  The command keeps
them in one list, and writes the list to its log.

### Larger disks

`bko-holt` accepts a larger disk without any option and leaves the new room unused
(layload.md, "Disks of another shape").  To use the room it needs `--fit`:

| Words | What they do |
|---|---|
| `OLD=fill` | the largest partition of that disk takes all the new room |
| `OLD=fill-lv` | the same for `/` on LVM: the partition, the group and `/` grow |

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
larger disk helps.  The command shows `remedy`, and then the end of screen U.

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
proven").  Screen 7 says so, until a test has done it (section 8).

### The old computer's own disk

The restored file systems get the old ones' IDs (UUIDs).  So the command compares the layout's IDs
with those on all disks, as soon as the targets are chosen (step 6 in section 4), **before** the long
read.  One ID in common is enough.  There are three cases:

**It is a target.**  Screens 5 and 7 say that it looks like the old computer's own disk, and that newer
files on it will be lost.

**It is another disk.**  With both connected, two file systems have the same ID.  The system may then
start from, or write to, the wrong one.  For an LVM group `bko-holt` refuses this itself
(`duplicate_vg`), for a plain partition it doesn't.  The command doesn't go on:

```
/dev/sda has the same file system IDs as the backup: it looks like the old
computer's own disk.  With both connected, the restored system can start from
the wrong one.

Switch the computer off, unplug that disk, start BackOtter again, and run this
command again.  Or go back, and choose that disk to be erased.

b: choose another disk   q: stop
```

**It is the disk that holds the backup.**  Then it can neither be erased nor unplugged:

```
The backup is on a disk that looks like the old computer's own disk (/dev/sda).
BackOtter doesn't erase the disk that the backup is on.  And if it stays
connected, the restored system can start from it instead of from the new disk.

Copy the ISO files to another disk, unplug /dev/sda, and run this command again.
```

---

## 4. The steps

`W` is the run's own folder in RAM (section 6).  `MEDIA` is `--media DIR...` with all media.
`LOAD` is `bko-holt load W/layout.json` with all `--map`, `--only-disk`, `--erase` and `--fit`.

| # | What | Command | Exit codes and what they mean here |
|---|---|---|---|
| 1 | find | the search (section 2) | none found: ask again |
| 2 | describe | `bko-mondo layout MEDIA --output W/layout.json --json` | 0: no guesses.  4: guesses, the usual end.  3: refused, see below.  2: see below |
| 3 | read it | `bko-mondo layout --check W/layout.json MEDIA --json` | 0 or 4, as above; gives the guesses and the token |
| 4 | accept | `bko-mondo layout --accept W/layout.json --hash TOKEN MEDIA </dev/null` | 0.  Anything else: stop |
| 5 | choose disks | none | |
| 6 | look ahead | compare the IDs (section 3); `LOAD --json` | 0.  4: the plan has problems, see below.  3: the layout can't be loaded |
| 7 | check | `bko-mondo check --layout W/layout.json MEDIA --json` | 0: no damage, fits.  4: sort by code, below.  7: doesn't fit, or can't be said (**wins over 4**: look at the JSON for damage too).  3: refused |
| 8 | plan | `LOAD --json` again: `HASH` | as step 6 |
| 9 | ask | are the chosen disks still those of step 5? (below) | the word ERASE.  Else a new search, then screen 5 |
| 10 | look again | same disks, backup still there (below) | any difference: nothing is erased, a new search, then screen 5 |
| 11 | erase | `LOAD --only partition --commit --json --expect-plan HASH` | below, "Was the disk erased?" |
| 11a | plan | are they still the same disks?  `LOAD --json` again: a new `HASH` | anything but a good plan for the same disks: failed, the disk is erased |
| 12 | make | `LOAD --through mount --commit --json --expect-plan HASH` | 0.  Else: failed, the disk is erased |
| 13 | copy | `bko-mondo unpack --layout W/layout.json MEDIA --json` | 0: all of it.  4: sort by code, below.  3: refused, nothing copied, **but the disk is already erased**.  1: stopped halfway |
| 14 | boot | `LOAD --only boot --commit --json` | 0.  Else: failed; ask **before** step 15 (section 5) |
| 15 | close | `LOAD --only close --commit --json` | 0.  Else: the restore is there, but a disk is still in use |

Notes:

- **The plan is `LOAD --json`, without `--through`.**  With a `--through` that writes, `bko-holt` gives
  a list of events, which has the hash but not the disks (`load/mod.rs`; bko-rescue does it this way
  too, `review.rs`).  The hash is of all stages, whatever `--through` says.  The plan has the text
  form in it (`text`), for the log.
- **The erase is one command of its own**, step 11, in a first run as in a later one.  `--only
  partition` always wipes; `--through` skips that stage if its records say it was done, and would
  keep old file systems with half the files in them.  With one way for both cases, the way that
  matters after a failure is the one that is tested every time.
- **A hash for each of steps 11 and 12.**  Step 11 has the one that belongs to the ERASE screen.  The plan
  also says what holds the disk (a mount, LVM, a RAID).  Step 11 lets go of that, so the plan after
  it is another one, and `bko-holt` would refuse step 12 with the first hash: `plan_changed`, with
  the disk already erased.  So the command makes a new plan after the erase, as bko-rescue does.
  What the person agreed to stays bound: the options are the same, the guide checks that the plan is for
  the chosen disks and no other, and that these are still the ones of the ERASE screen (step 11a).
  It also has to say that `bko-holt` won't erase a disk again: `will_erase` is false for a disk with the
  partitions that step 11 made.
  (An earlier version of this paper had one hash for both.)
- **Step 9 begins with a look at the chosen disks.**  Hours can have passed since the choice.  A disk
  without a serial number or a link could have been taken for another one, which was never searched for a
  backup.  So all fields of the choice are compared, and the rules of section 3 are asked again.
- **From step 11 on each program runs in a session of its own** (`setsid`).  `bko-holt` ends at a Ctrl-C of
  its terminal, also if the command that started it ignores the key.
- **The token** (steps 3 and 4) ties the acceptance to exactly the guesses that were shown.  If
  the file or the backup changed since, `--accept` refuses (`hash`).  `--hash` must not have a
  terminal on its standard input, hence `</dev/null`.
- **The programs must be the image's own pair**, `/usr/local/bin/bko-mondo` and `bko-holt`.  Both
  have to come from one commit (`/usr/lib/backotter/holt-mondo`).  So the command doesn't use
  `copy_tools`, which prefers a `bko-holt` from the stick's settings partition.

### Which losses are damage

`check` and `unpack` end with 4 if anything isn't as it was on the old computer.  One file that
vanished while Mondo was running is enough.  So the exit code alone says little; the command goes by
`incomplete.items[].code`:

| Group | Codes | What it leads to |
|---|---|---|
| not in the backup | `not_in_set`, `newline_name`, `big_file_missing`, `partition_image` | shown; no question |
| damage | `set_damaged`, `after_damage`, `data_damaged`, `mismatch`, `list_damaged`, and **every code not in this table** | the word `damaged` |
| couldn't be written as it was (`unpack` only) | `bad_name`, `unsupported`, `not_created`, `link_target`, `type_conflict`, `owner`, `mode`, `times`, `xattr`, `acl`, `unknown_name`, `no_such_path` | shown at the end |

If `incomplete.unlisted` isn't 0, that counts as damage too.  What is in `notes` never counts: hard
links across sets and files that changed during the backup are there, and don't change the exit code.

### Damage, or a cable?

`bko-mondo` treats a read error on the backup like damage at that place, and goes on with the next
set (mondo-unpack.md).  A backup disk that is pulled during the copy therefore ends with **4**, not
with 1, with most files missing.  So:

- **After `check`**, if there is damage: the command looks whether the backup is still there (below),
  and whether the kernel's log has new read errors for its disk, its drive or the loop devices on it.
  If so, screen "The backup's disk gave read errors", else the damage screen.
- **After `unpack`**, if there is damage: it compares with the check.  Both read the same bytes.
  Damage (code, path, set) that the check didn't have means that the backup couldn't be read this
  time.  That is "THE RESTORE DIDN'T FINISH".  The boot step isn't run, unless the person chooses `g`.
  This needs a test that both programs name the same damage in the same way, with every kind of
  damage: a difference in wording would call a good restore unfinished.

A code of its own for "can't be read" in `bko-mondo` would be cleaner, and `unpack` could stop at once.
It would change what `bko-mondo` does, so it is a decision (D14).

### Between ERASE and the first write (step 10)

The question can stay open for hours.  Right after the word, the command looks again:

1. **The same disks.**  It collects what screens 5 and 7 are made of once more: name, by-id link, size,
   model, serial number, WWID, partition table ID, partitions, file system types and IDs, of the
   targets and the held disks.  It must be the same, byte for byte.  Then `--expect-plan` checks name,
   link, size, serial number and WWID once more in step 11 (`plan_changed`).
2. **The backup is still there.**  The mounts are the same ones, on the same devices.  The ISO files have
   the same size and time.  And three blocks of each backup disk (start, middle, end) can be read
   from the disk itself, not from memory (`dd iflag=direct`).

If anything differs: "The disks changed while the question was open.  Nothing was erased."  Then
a new search, and screen 5 again, or screen 1 if the backup is gone.  A disk that is another one now has never
been searched for a backup.

### Was the disk erased?

Exit code 4 mostly means "nothing written", but not always: later stages can end with it too
(holt-json.md, "Exit statuses").  Code 5 is "stopped on request".  Since the erase is a command of
its own, the answer is simple:

- step 11 ended without a `stage` event for `partition`: nothing was erased;
- step 11 gave that event, or its events can't be read: "may have been erased" (0: "was erased");
- any later step: it was erased.

This is kept for each disk of each try.  The last screen has a list of those that were erased, and one of those
that may have been.

### When layout refuses (step 2)

`bko-mondo`'s JSON has a code, a text and a list `needs` (`name`, `why`, `offer`).

| Exit, code | What the command does |
|---|---|
| 3 `os_unsupported` | screen U |
| 3 `os_unknown` | "Which system was it?", with the supported ones as a list (from the new word of M1, since this refusal has them only in its text); then step 2 again with `--set os=ID:VERSION` |
| 3 `needs_answer` | one question for each entry of `needs`: `why`, a line to type, and `offer`, if there is one, as "perhaps: ...".  Then step 2 again with all answers, into a new file (`layout-2.json`; `--output` never overwrites) |
| 3 `luks`, `md`, `zfs`, `multipath`, `dmraid`, `partial_backup`, `partition_image`, `arch`, `loader`, `fs_unsupported` | screen U, with the program's own reason |
| 3, the media's codes (`medium_missing`, `mixed_backups`, `no_records`, ...) | section 2 |
| 3 `no_program` | "The image lacks a program that this backup needs: <name>."  Should not happen: bzip2 and lzop are in the image |
| 3, any other | the text as it is, then screen U |
| 2 `usage`, after an answer | "That can't be right: <text>", and the question again |
| 2 without an answer | our mistake: stop, with the text and the log |

An answer is a guess too: `bko-mondo` lists it among the points to accept (`os_answered`,
`overruled`), so it is on screen 4.

### When the plan has problems (steps 6 and 8, exit 4)

Nothing has been erased.  The text of each problem is shown.  Then:

| Code | What the person can do |
|---|---|
| `target_too_small`, `sector_size`, `read_only`, `boot_disk`, `running_root`, `no_such_disk` | choose another disk (screen 5) |
| `in_use`, `held_unreleasable` | "This disk is in use: <what>."  Look again, or stop |
| `duplicate_vg` | the "same IDs" text of section 3 |
| `ours_busy` | a run before this one left something open: the command closes it itself (section 5) |
| `kernel_cannot_mount`, `tool_missing`, `lvm_too_old` | stop, with the text; a newer image may help |
| any other | stop, with the text |

As step 6 comes before the long read, nearly all of these show within seconds.

The command also checks the plan itself: its targets must be the chosen disks, by name and link, and
no other.  And a UEFI layout must have its EFI system partition mounted for the boot step
(`bko-stick-stacks esp-unmounted`, on the plan's text).

### BIOS and UEFI

The layout has `firmware.mode`.  `/sys/firmware/efi` says how this computer was started.

| Old computer | Started now | What happens |
|---|---|---|
| UEFI | UEFI | normal; `load` makes the firmware's boot entry |
| BIOS | BIOS | normal |
| BIOS | UEFI | warning on screen 3 |
| UEFI | BIOS | warning on screen 3, with "choose UEFI start".  If the person goes on, each `load` gets `--no-nvram --removable` |

It is a warning and not a refusal, since the person may want to move the disk to another
computer.

`load` can't make the firmware's entry where the firmware can't be written to, and its boot step fails then,
after the erase.  So the command leaves the entry out from the start: `--no-nvram`, and `--removable`,
which also puts the start program into `EFI/BOOT` on the disk, where firmware looks by itself.
bko-rescue does the same for "Install without an entry".  The ERASE screen and the last screen say it.
It goes by the plan (`here.efivars`), so it also holds for a computer that was started with UEFI and
whose firmware can't be written to.

If only the boot step finds out that the entry can't be made, the question after it has a fourth
choice: "Do it without a start entry in this computer's firmware".

---

## 5. Stopping, failing, running again

### What is safe when

| When | What was written | What to do |
|---|---|---|
| before ERASE | nothing | Ctrl-C is fine at any time |
| after ERASE, before the copy | the target is erased | run again |
| during the copy | part of the files | run again |
| during boot or close | all files | the command offers that step again first |

Before ERASE, Ctrl-C and a closed SSH session end the command: "Stopped.  Nothing was changed."
After ERASE they are ignored, as in `bko-stick-restore`, so that a stray key doesn't leave
half a system.  A `TERM` still ends it, after it has closed the disks.

### Only the last steps failed

The boot step can be run again for the same restore (layload.md, "The marks").  But it needs the
restored files mounted: once closed, `--only boot` stops with "isn't there; restore the system
first".  So the command asks **before** it closes anything:

```
All files are copied.  This step failed: make the system start
  <the reason>

  1. Try that step again
  2. Save the logs
  3. Close the disks and stop.  To restore after that, start from the beginning

Choose 1-3:
```

(And 4, if it is the start entry that failed: section 4, "BIOS and UEFI".)

The first version doesn't open a closed restore again.  An expert can, with `--only open` (LVM),
`--only mount`, `--only boot`, `--only close`; the log has the options.

### Running again

Nobody resumes a half-done copy.  `bko-mondo unpack` wants an empty tree (`target`), and it is
right: half-written files can't be told from whole ones.  So a new run starts at the beginning:

1. **Close what is open.**  If `/run/bko-holt` has the marks of a run, `LOAD --only close --commit`.
   Without this the next plan says `ours_busy`.
2. **"Enter: run it again" on screen F** goes to screen 5, with the same backup and the guesses that
   were accepted.  The disks are chosen again, and ERASE is typed again.  But if a disk isn't
   as it was at the last search, there is a new search before screen 5, and the screen says so.  The same
   goes for every other way back to screen 5.  The command knows a disk by its size, model, serial number,
   WWN, partition table ID, partitions and file systems.  After a failure, a target counts as searched only
   if its size, model, serial number and WWN are the same, and nothing is on it that wasn't there at the search
   and that this run didn't make:
   - It has the partition table that this run made: the one that was there when the plan of step 11a was good.
     The file systems in it were made later, and aren't compared.
   - Or the erase failed, and there is only what was there before, or less.
   In doubt it searches again.  A target that is gone needs no search until it comes back.
3. **The backup is read again**, except in one case: the command didn't end in between, there was no new
   search, the media stayed mounted, and there was no read error.  The same size and time of a file don't prove that it can
   still be read.

A run of the command from the shell is always a first run.  A disk that isn't blank is no obstacle.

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

So the backup is read **twice**: for the check and for the copy.  It can be **three times**: if the
quick count can't prove that the files fit, `unpack` counts them once more before it writes
(`mondo/src/room.rs`, `enough`).  That is likely where a file system will be nearly full.  Its percent then
starts from 0 a second time, so screen 8 has a line of its own for it.

On a real computer with a USB disk, 500 GB will take hours, each time.  Nobody has measured that.
The reasons to read first all the same: the erase comes after the whole backup has been read; and a
file system that is too small shows before, not after.  See decision D3.

`bko-mondo` gives its progress on standard error as `bko-mondo check: 37%, WHAT`, at least at
each set and at most every 2 seconds within one.  The command reads these lines, and adds the
time so far and the time left (after 2 % and 30 seconds; as a rough number: "about 7 min").

The boot step has no percent.  It shows the time so far, and "this can take some minutes".

### Memory

The image was tested with 4 GB (3,908 MiB seen by the system).  The lowest free memory in any
run was 3,109 MiB, and no more than 7 MiB of swap were used.  `bko-mondo` itself needs under
11 MB for a usual backup, and is held to a fixed bound for the rest (512 MiB; 344 MB measured
with 4.3 million files).

Below 3.0 GiB of RAM the image runs from the stick instead of from RAM (`lowmem_mode`).  The
command works there too, but the stick has to stay in.  Screens 0 and 9 say so.  The restart at the
end has to be the kernel's own (`hard_reboot` in the console), since `systemctl` may no longer be in
memory once the stick is out.  None of this has been tested with less than 4 GB.

Nothing large goes to RAM: the logs of a run are about 1 MB.

---

## 6. Logs

Each run has a folder `/run/backotter/stick-mondo/<UTC time>/`, readable by root only:

| File | What |
|---|---|
| `run.log` | everything that was on the screen, each command, each exit code, each answer |
| `found.json` | what the search found |
| `layout.json`, `layout.txt` | the layout, and the program's whole page with the guesses |
| `check.json`, `check.txt` | the answer about the backup and the room |
| `plan.json`, `plan.txt` | `bko-holt`'s plan |
| `disks-shown.json` | what the ERASE screen was made of |
| `unpack.json`, `unpack.txt` | `bko-mondo unpack`'s report, whole |
| `bko-holt-log/` | a copy of `/run/bko-holt/log/` |
| `dmesg.txt`, `lsblk-start.txt`, `lsblk-end.txt` | |
| `options` | the list of `load`'s options |
| `RESULT` | one word, the reason, the step, the targets |

`/run` is RAM: **all of this is gone when the computer is switched off.**  Every end of the
command says so.  To keep it, the person types `l`.  The last screen and screen F offer it.  A run that ended by
itself before ERASE, or after a failed restore, asks "Enter: end   l: save the logs".  After `q` or Ctrl-C
before ERASE nothing went wrong, and it isn't asked.  After the answer the disks are looked at again: if the
place isn't on the disk that was shown any more, nothing is written, and it asks again.

```
Save the logs to:
  1. the BackOtter stick (its BACKOTTER partition)
  2. another USB disk or stick
  3. don't save

The logs have the names of files from your backup, and no contents of files.
```

- The BACKOTTER partition is FAT, so Windows and macOS can read it.  It is mounted for writing
  only for this, and only after the person chose it.
- "Another USB disk" lists only file systems on disks on which no Mondo backup was found and which aren't a
  target.  One that couldn't be searched, or not all of it, is in the list, and the list says so.
- It writes one file, `bko-mondo-logs-<time>.tar.gz`, and says "Saved.  You can take it out
  now." after `sync` and unmount.

After a restore the boot step also leaves `bko-holt`'s log in the restored system, in
`/var/log/bko-holt/`.  That is what it does today.  The new command adds nothing there: a restore
writes only what the source had, and what `bko-holt` already writes.

---

## 7. What is reused, what is new

### The form

Two files in `stick/layer/usr/local/bin/`:

- **`bko-stick-mondo`** (bash, new): the questions, the order of the steps, the lock, the log,
  the end.  It sources `bko-stick-lib`.
- **`bko-mondo-guide`** (Python, new): all that decides something from data, and starts nothing
  that writes: group the media, name what is missing, list the disks with the reason for each
  that isn't offered, make the short page of guesses, sort the losses, turn `check`'s JSON into
  "fits / doesn't / larger by", compare file system IDs, check the plan's disks, and make the
  texts of the screens.  It reads JSON and gives text or JSON.  So it can be tested without a disk.

### Reused as it is

From `bko-stick-lib`: `stick_lock`, `live_medium`, `one_stick`, `disk_words`, `real_disk`,
`keyboard_note`, `json_get`, `hsize`, `lowmem_mode`.  `find_stick` and `one_stick` print through
`say`, which the command replaces (next paragraph).

From `bko-store`: the scan's `lsblk`, `RO_OPTS`, `loop_mounts`, `seeds_of`, `uuid_sub`, and `release`.

### Not reused, and why

| Function | Why not | Instead |
|---|---|---|
| `say`, `run`, `step` | a clock time before each line, and all output of a command on the screen; and in the library's form a lost terminal takes the log with it | the command's own `say` (log only), `show` (screen and log, with `tee -p`) and `run` (output to files), set after sourcing the library, as `bko-stick-restore` does |
| `confirm_word`, `menu` | a wrong key ends the run | `ask` and `ask_word`, which say what was typed and ask again |
| `find_disks` | prints its own line, and gives names without reasons | the same rules in `bko-mondo-guide`, with a test that both give the same disks |
| `ro_guard`, `ro_release` | don't see a mount through a loop device | the mount options alone (section 2) |
| the ERASE screen of `bko-stick-restore` | it is woven together with the questions about BackOtter's own backups (missing members, passphrases, snapshots) | a screen of its own.  Shared is what finds the system on a partition, next paragraph |

### Moved from bko-stick-restore into bko-stick-lib

`os_of` (the name of the system on a partition) with the functions it calls, `from_ram` and
`stick_here`.  From the console: `hard_reboot` and `hard_poweroff`.  They stay the same (decision D9).

### `bko-store scan --mondo`

A new word that uses the same walk over the disks, and asks a second function "is there a Mondo medium
here?".  So there is one place that knows how to mount a disk without writing to it.  It needs more
than the walk has now:

- its own list of kinds (optical drives, which `KINDS` lacks) and of file systems (ISO 9660, UDF);
- `--exclude-disk`, for the stick;
- a read-only bind for what is mounted already;
- a release that unmounts the ISO files first, and then the file systems they are on (`release` takes
  only the folders directly below its own).

### Files to change

| File | Change | Lines, about |
|---|---|---|
| `stick/layer/usr/local/bin/bko-stick-mondo` | new | 650 |
| `stick/layer/usr/local/bin/bko-mondo-guide` | new | 700 |
| `stick/layer/usr/local/bin/bko-store` | `scan --mondo` | 250 |
| `stick/layer/usr/local/bin/bko-stick-lib` | the functions moved in; the lock's text | 100 |
| `stick/layer/usr/local/bin/bko-stick-restore` | the same functions out | -90 |
| `stick/layer/usr/lib/backotter/console` | a line in the first notes; the menu's item | 40 |
| `testvm/test2/tests/` | section 8 | 1,000 |
| `testvm/mondo/stick.sh`, `stick-inner.sh`, new `guided.py` | section 8 | 350 |
| `mondo/src/layout/room.rs`, `mondo/src/cli.rs` | M1, below | 70 |
| `docs/` | this file, mondo-testing.md, the user's guide | |

**M1, a small change to `bko-mondo`.**  Three things in its output, no change to what it restores:

- `room[].larger_by_bytes`: how much larger the disk has to be, the number that is in `remedy`
  now (`gain` in `room.rs`);
- `room[].mounted_at`, `on`, `fit` and `holds_bytes` also in `layout --check --json`, without the
  read of the whole backup;
- a word that lists the supported systems, as JSON.

### How the person finds the command

The image opens bko-rescue, whose first screen looks for BackOtter's own backups and doesn't mention
Mondo.  Someone who sees no backup there may think that theirs is lost.  Two places tell them:

- the console's first notes, which are up for 8 seconds before bko-rescue starts (`first_notes`; they are
  nearly always there, for the line about RAM).  One more line: "An old Mondo Rescue backup?  Choose
  Shell, then type: bko-stick-mondo";
- the text menu, with an item `m) Restore from a Mondo Rescue backup`.

The menu clears the screen.  So after an end that isn't a whole restore, item `m` first asks: Enter for the
menu, or `s` for a shell below the text.  Screen U has commands to type.

A line on bko-rescue's own "no backups" screen is decision D1.

### What this re-keys in the image

By `stick/img-inputs.tsv`:

- `stick/layer/**` is `base` for **Linux only**.  Every change there means a full build of the
  Linux image, and no other;
- `stick/boot-test.py` is `tests` for **all seven** platforms.  The menu's question therefore stays
  `Choose [1-6]: `, with the new item as a letter, and that file isn't touched;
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
| `test_store_scan_mondo.py` | the search: names, depth, renamed files, an ISO that isn't Mondo's, two backups in one folder, one backup on two disks, two copies, a medium twice, one missing, no last one, a disc, a file system mounted for writing by someone else |
| `test_stick_mondo.py` | the whole command with **fake** `bko-mondo` and `bko-holt` on a terminal (a pty) |
| `test_console_launcher.py` | the menu's item; refused in a dry run (the command itself is, too: `test_stick_mondo.py`) |

The fakes write each call into a list, and end with the exit code the test gives them.  The
tests that matter most:

1. **Without the word ERASE no fake is ever called with `--commit`.**  For every answer that isn't
   `ERASE`: Enter, `erase`, `yes`, end of input, Ctrl-C.  For every screen.  (Closing what an earlier
   run left open is the one exception, and has a test of its own.)
2. **No `--commit` with `--only partition` or `--through mount` without `--expect-plan`**: the first with the
   hash of the last plan before the ERASE screen, the second with that of the plan made after the erase.
3. The disks with any Mondo medium, used or not, and the stick are never in `--map`, `--erase` or
   `--only-disk`.
4. Every `load` call of a run has the same options, but for a start entry that failed and was given up.
5. Each row of the tables in section 4: code in, screen out.  A code that nobody knows is damage.
6. Damage that only `unpack` has: "didn't finish", and no boot step without `g`.  The real `bko-mondo`
   gives the same damage for `check` and `unpack`, for each kind of damage.
7. 7 together with damage: both are shown.
8. The two disks changed places, a disk changed its content, or the backup went away, while the ERASE
   question was open: nothing is erased.
9. The terminal goes away after ERASE: the restore goes on, and the log is whole.
10. A wrong word, then the right one.
11. Text from the backup with control characters comes out harmless.
12. No screen is wider than 80 columns.

### In the private image

(Written on 2026-12-29 and tried against the stand-ins, `Guided` in `test_stick_mondo.py`; no run in
an image yet.)

`stick.sh NAME ... --guided`, only with `IMAGE_ONLY=1`: the same test as today, with the same two extra disks that must keep
their SHA-256, the same comparison of the files, the same start of the restored system.  Only
the middle differs.  `guided.py` sits at the console's screen (as `img-boot.py` does), waits for
the exact words of each screen, and types the answers.

It must reach the same result as the separate commands.  The proof is the comparison of the files with
the source, as now.  Besides, the calls that **write** must be the ones that `rescuer.sh steps` runs, in
the same order: `--through mount`, `unpack --layout`, `--only boot`, `--only close`.  Two things differ
on purpose: `--only partition` before them, and the options `--json`, `--expect-plan`, `--erase`,
`--only-disk` and `--fit`.  `guided.py calls` compares them with `bko-mondo`'s own page.  At the
question about the erase the image is asked how much was written to each disk so far: nothing
but to the stick may have changed since before the command.

First runs, one each:

| Backup | Why |
|---|---|
| Debian 12, lzop, BIOS | the simplest |
| elementary OS 8, UEFI | UEFI, a larger disk, "give the new room to /" |
| Rocky Linux 10, LVM | `fill-lv` |
| Debian 13, btrfs | "can't be said beforehand" |
| a backup cut into 3 ISO files | several media |
| a source with 2 disks | needs a new backup; not restored for real by anyone yet |

A run like this took 242 seconds on 2026-12-27 (Debian 12, lzop).

### Faults to plant

Each must end on the right screen.  After each that stops before ERASE, **all** disks must have the
SHA-256 they had.

| Fault | Expected |
|---|---|
| no backup connected; then connected, Enter | found the second time |
| ISO 2 of 3 missing | screen 2 |
| two different backups in one folder | a list of two |
| a second copy on another disk | that disk isn't offered |
| a byte changed in the middle of a set, and a whole second copy | "damaged"; `o` reads the other copy; with the word, the rest is restored |
| ISO cut off at half its size | screen 6 or a refusal, never a crash |
| an ISO file of something else, an empty `.iso`, 300 `.iso` files | passed over; the limit is told |
| only the stick and the backup's disk are connected | "no disk here can be used" |
| the old disk is still connected (same IDs) | stops before the long read |
| the old disk is the target | the paragraph on screen 7 |
| two target disks of one model and size without a serial number | neither is offered |
| the target is one half of an LVM group | the line on screen 7 |
| the files don't fit | screen 6, another disk |
| the backup's disk is pulled during the check | "read errors", nothing erased |
| the same, while the ERASE question is open | nothing erased |
| the same, during the copy | "didn't finish", no boot step |
| the target gives write errors (made by QEMU, `blkdebug`; a `dmsetup` device is never offered) | "didn't finish", "choose another"; a second run onto a good disk works |
| the power is cut during the copy | a new run from the beginning works |
| the boot step is made to fail once, also with LVM | "Try that step again" works |
| two consoles start the command | the second one refuses |
| started from bko-rescue's shell after its search | no `in_use` |
| BIOS backup, image started with UEFI | the warning |
| a backup of a system that isn't supported | screen U; its two commands work as shown |
| a machine with 2 GiB of memory | runs, from the stick; restarts with the stick out |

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
10; Fedora 44, 45; Nobara 44; Ultramarine 45.  It comes from `bko-mondo` (M1), not from a copy.

Also left out:

- **a guided copy of the files only** (below);
- a folder that the person names (section 2);
- changing a guess (`--set`), except where `bko-mondo` can't go on without an answer;
- opening a restore again that was closed before the boot step (section 5);
- a choice of keyboard layouts: bko-rescue has one, and it stays set in its shell;
- an entry in the image's start menu; screens in bko-rescue; any other language than English; answers
  from a file (no unattended restore).

### The second piece: the files only, guided

It is the only place where the command itself would erase a disk, without `bko-holt`'s checks.  That is why
it isn't in the first version.  It needs, and has to get in a review of its own:

- one target disk, by the rules of section 3, but **USB disks are allowed**: files on an internal disk
  of a computer that doesn't start help nobody.  The stick and all disks with a Mondo medium stay
  excluded;
- the size **before** ERASE: `check` without a layout counts no room, so the command compares
  `counts.bytes` and the number of files with the disk, with a margin;
- the same screen 7 and step 10;
- a refusal if the disk or a part of it is mounted, swap, or held by LVM, RAID or LUKS, and the disk opened
  with `O_EXCL`, so that nothing can take it in between;
- one partition, one ext4 file system with enough inodes, and before the copy a look that
  `/mnt/bko-target` really is that partition;
- its own row in the test "nothing is written without ERASE".

About 250 lines, and 200 of tests.

### bko-rescue

mondo-options.md ("Order of work", step 4) planned Mondo screens in bko-rescue.  This command
comes first, since it is smaller and shows what the questions have to be.  `bko-store scan
--mondo` and `bko-mondo-guide` give JSON, so bko-rescue can use both later.

---

## 10. Decisions

| # | Question | Choices | Recommendation |
|---|---|---|---|
| D1 | Where does the person learn of it? | (a) nowhere, only the instructions; (b) a line in the console's first notes, and an item in the text menu; (c) also a line on bko-rescue's "no backups" screen | **(b)** now, **(c)** in the same image if bko-rescue is built anew for it anyway.  (c) changes a text of bko-rescue and its tests |
| D2 | Two typed words: `accept` for the guesses, `ERASE` for the disks? | (a) both; (b) only ERASE | **(a)**.  They are two different things.  Someone may accept the guesses and still have chosen the wrong disk |
| D3 | Read the whole backup before the erase? | (a) always; (b) ask; (c) never, `unpack` finds damage too | **(a)** in the first version.  It at least doubles the time, but the old content of the disk is lost only once the whole backup has been read.  Later (b), with "yes" as the default |
| D4 | Several discs and one drive | (a) say how to copy them on another computer; (b) the command copies them, disc by disc, to a USB disk that the person chooses | **(a)** first, and screen 0 says so.  (b) writes to one more disk and needs its own questions and tests.  It should be the third piece of work: someone with discs and only this computer can't go on without it |
| D5 | Smaller target disks | (a) not offered; (b) offered for ext4 and XFS, when `load` says that the data fit | **(a)**, until one restore onto a slightly smaller disk has been tested.  Then (b) at once: replacement disks are often a few megabytes smaller |
| D6 | USB disks as targets of a whole restore | (a) no; (b) with `--allow-usb`, shown in a list of their own | **(a)**.  The USB disk that is connected is most often the backup, or someone's other data.  For the files only (second piece): yes |
| D7 | A damaged backup | (a) refuse; (b) go on after the typed word `damaged`, with the list shown | **(b)**.  Often it is the only backup there is |
| D8 | An unsupported system: copy the files out? | (a) the first version says how, with two commands that erase nothing, and the guided copy is the second piece; (b) the guided copy in the first version | **(a)**.  Changed: the first draft had (b).  The guided copy is the only part that would erase without `bko-holt` |
| D9 | Move `os_of` and four small functions into `bko-stick-lib`? | (a) move; (b) copy | **(a)**, as a commit of its own, with `bko-stick-restore`'s tests run before and after.  Changed: the ERASE screen itself isn't moved |
| D10 | When may people be told of it? | (a) after the runs in the image; (b) after one restore on a real computer too; (c) and after the second piece | **(c)**.  Many who have such a backup have a system that BackOtter doesn't know.  The real computer needs a testbed's disk, so it needs the user's word for that run |
| D11 | The change M1 in `bko-mondo` | (a) make it; (b) work without: ask about the new room after the check, and only show `remedy`'s sentence | **(a)**.  Small, adds only output.  With (b) the command can't tell by itself whether a chosen larger disk is large enough |
| D12 | Restore in part when a disc is **missing** | (a) leave as it is: refused; (b) teach `bko-mondo unpack` to go on without a medium | **(a)** for now, **(b)** as a later piece of work on `bko-mondo`.  A lost disc is a likely thing with a ten-year-old backup, and today it makes all others useless |
| D13 | The name | `bko-stick-mondo`; `bko-mondo-restore`; `restore-mondo` | **`bko-stick-mondo`**, like `bko-stick-backup` and `bko-stick-restore` |
| D14 | Should `bko-mondo` tell "the medium can't be read" from "the data are damaged"? | (a) no: the command compares the copy's damage with the check's, and reads the kernel's log; (b) yes: a code of its own, and `unpack` stops with 1 | **(a)** now, (b) later.  (b) is cleaner and saves hours of a hopeless copy.  But it changes what `bko-mondo` does with a scratched disc, where going on is right |

---

## Order of work

1. Check exFAT and NTFS in the image.  M1 in `bko-mondo`, with its tests.
2. Move the functions (D9).  No change in what `bko-stick-restore` does.
3. `bko-store scan --mondo` and `bko-mondo-guide`, with their unit tests.
4. `bko-stick-mondo`, with fake programs.  Then the first notes and the text menu.
5. A review of its own for steps 3 and 4: they decide what is erased.
6. The Linux image (one build), `stick.sh --guided`, the six runs, the planted faults.
7. The second piece, the files only.  Then a real computer (D10), and the user's guide.

New in the first version: about 1,700 lines of program and 1,350 of tests.  Nothing in `holt/`, and
nothing in how `bko-mondo` restores.

---

## 11. What the reviews changed

Three reviews (loss of data, a worried user, fit with the code) challenged the first draft.  Each
point was looked up in the code.  Nearly all were right.

**Taken, and most important:**

- All disks with any Mondo medium are held back, not only the chosen backup's.
- The erase is one command of its own, always with the hash of the plan behind the ERASE screen.  In the
  first draft a second run erased without it.
- The plan is asked for with `LOAD --json`.  The first draft's form gives events, without the disks.
- After ERASE the command looks again at the disks and at the backup.
- Exit code 4 is sorted by code.  The first draft called a backup damaged for one vanished file, and
  gave wrong reasons for the 4.
- A backup disk that is pulled ends with 4, not 1.  The command now finds that out, and doesn't call
  such a restore finished.
- "Try that step again" comes before the closing.
- Screen 7 says when the target is the old computer's own disk and may have newer files.
- The IDs and the plan are looked at before the long read, not after it.
- A short page of guesses in plain words; advice by cause after a failure; what to do if the system doesn't
  start; a wrong word is asked for again.
- The guided copy of the files only, and naming a folder, moved out of the first version.

**Not taken, or in another way:**

| Proposal | Why |
|---|---|
| a new plan and hash before each erasing command | not taken then.  It was wrong: bko-rescue makes a new plan, and the first hash fails if something held the disk.  Taken after the reviews of the program (section 4, "Notes") |
| a hash of the first and last MiB of each target | disks that look alike are refused instead, and the IDs and partitions are compared after ERASE.  What is left is a swap between two disks that differ in their numbers, and the plan's hash sees that |
| `big_file_missing` counts as damage | the code is for a big file that is in Mondo's list and not on the media at all: it was gone when Mondo came to it (`mondo/src/check.rs`).  A file with a missing or damaged slice gives `data_damaged`, or a refusal (`slice0`).  It is shown, without a typed word |
| read `THIS-CD-NUMBER` afresh to see whether the backup is there | it would come from memory.  Blocks of the disk are read directly instead |
| a third kind of question to change a guess (`c`) | the first version stays small; the details name the option |
| a choice of the keyboard, and a harmless word to try it | the command shows what was typed and asks again, so a wrong layout costs seconds.  bko-rescue has the choice |
| copy the discs on this computer, in the first version | D4: it writes to one more disk.  The screens now say plainly what the first version takes |
| open a closed restore again for the boot step | the question comes before the closing, so it is rarely needed; the log has the commands |
| "may be missing" notes repeated on the ERASE screen | they are on screen 6, minutes before; screen 7 has one line about the check's result |

### What the reviews of the program changed

Three more reviews, on 2026-12-29, looked at the program after it was written.  All 26 points were right.
These changed the design:

- a new plan after the erase; a session of its own for each program after ERASE (section 4, "Notes");
- the disks are compared with the choice before the ERASE screen, and after the erase;
- no start entry where the firmware can't be written to, and a fourth choice where it failed;
- what the search couldn't see is said of each disk that is offered.  Such a disk isn't refused: one
  encrypted partition would be enough to rule a disk out;
- the plan's warnings are on the ERASE screen, and those of the boot step on the last one;
- Enter after the result of the long read, and after a long text;
- the logs can be saved after an end before ERASE;
- for lack of inodes the way out is an ext4 made with enough of them, `mkfs.ext4 -N`.

Still as it was, and to be decided if it matters in use: a restore whose boot step gave warnings is
called "RESTORED"; "look again" at a disk that is in use makes a new plan and no new search.

## What was checked, and what wasn't

Read in the code or in the records of real runs: the commands and their options, the exit codes, the
codes of the refusals and of the losses, what the plan's hash covers, the form of the plan and of the
events, what `load` does with larger and smaller disks, the mount options, the image's inputs, the
times and the memory.

Not checked, and to be settled in the image (the drivers for exFAT and NTFS are there:
mondo-guided-interfaces.md, section 7):

- `--only partition`, a new plan, and then `--through mount`, on a Mondo layout with `--fit`: bko-rescue
  does this with BackOtter's own backups;
- a UEFI system restored without a start entry: whether a computer starts it by itself;
- the boot step run a second time after a copy by `bko-mondo`;
- whether `check` and `unpack` name the same damage in the same way;
- how the kernel's log names a read error through a loop device;
- how long a large backup takes from a real USB disk;
- a Mondo USB stick (its content on a file system, no ISO file): no such backup was restored;
- a restore with less than 4 GB of memory, onto two disks, or onto a smaller disk.
