# bko-holt load: rebuilding a machine's disks from bko-holt dump's JSON

Status: built (`holt/src/load/`): the argument parsing, the layout
contract, disk mapping with its refusals, the commands of every stage, `plan`
and `status`, and the writing stages, which run with `--commit`.  HoltTest1All
(`testvm/holttest1d/README.md`) round-trips whole machines of every system
bko-holt supports, and has which pass.  This document began as Debian 13's
design; the other systems follow it, with their own tools where Linux's
don't apply (`holt/README.md`).  The decisions taken so far are listed at the
end.

This was first written as two tools, `bko-laydump` and `bko-layload`.  They
are now one binary, `bko-holt`, with the subcommands `dump` and `load` (see
"Code layout").

## Goal

`bko-holt dump` (in `holt/`) records a machine's disk layout and boot setup
as JSON.  `bko-holt load` takes that JSON and rebuilds the layout on
blank disks: partition tables, md arrays, LUKS containers, LVM, ZFS pools,
filesystems, mounts, and, after the files are back, the boot loader.  The
restored machine should boot as before, with the same identifiers wherever
the tools allow it, so its fstab, crypttab, GRUB configuration, initramfs and
even its old UEFI boot entries keep working untouched.

It works in stages and does nothing it isn't told to.  Its `restore` stage
runs the archiver (rustic-bko) to put the files back.  An experienced
administrator can instead prepare the disks, stop, restore the files with the
archiver by hand, and come back for the boot loader.

Non-goals for version 1:

- Copying file data itself.  The archiver does that, in `restore` or by
  hand, between `mount` and `boot`.
- Disks of another shape: fewer or more disks.  Bigger disks are accepted,
  with the extra space left unused (see "Mapping disks"), and a disk a little
  smaller or bigger can be used with `--fit-largest PCT` or `--fit
  SRC=PCT|fill`, which resize one partition per disk (see "Fitting a disk of another size").  Resizing
  anything else is version 2's, carefully.
- Changing the layout: another filesystem, another RAID level, dropping
  encryption.  (Another filesystem type on the same partition is
  `--reformat MOUNT=TYPE`: `reformat.md`.)
- Key material.  LUKS and ZFS keys are never in the JSON, and TPM2/FIDO2
  enrollments can't be restored at all (see "Encryption").
- A source system bko-holt doesn't support: dump and load share one list
  (`SUPPORTED` in `holt/src/osrel.rs`).

## Where it runs

- Mainly on the rescue stick: the Linux image, one kernel and one OpenZFS
  (see the one-kernel decision), so its tools are newer than the machine's.
- On QEMU guests, for test backups and restores (`testvm/compare`).
- Never on the machine being backed up.

It doesn't check the os-release of the system it runs on.  It checks the JSON
instead: `"format": "bko-holt"` (or the older `"bko-laydump"`), a schema it
knows, and a source it supports (`os.id` and `os.version_id` on the list in
`holt/src/osrel.rs`).

### Newer tools than the machine

The stick's mkfs, mdadm, cryptsetup, LVM and OpenZFS are newer than the
machine's.  Their defaults turn on features an older target kernel may not
know, and the restored machine then can't mount its own root.  So load
never relies on a default.  It passes every feature explicitly, turning off
those the source didn't have, as "A stick newer than the machine" in
`stick-config.md` already requires for ZFS pools.  The details per layer are
under "Feature sets" below.

It also reads back each filesystem and swap area it makes, with bko-holt
dump's own probe, and compares it with the JSON (see "Feature sets").  If the
stick's mkfs turned on something the source didn't have (a default added
since this was written), that check catches it and the format stage stops.
The audit of each layer against the Linux image's real tools is
`docs/design/fs-features.md`.

## Stages

| Stage | Does | Writes to |
|---|---|---|
| `plan` | Reads the JSON, maps source disks to target disks, runs every check, prints every command the later stages would run | nothing |
| `status` | Reports what exists on the target disks, what's mounted where, and which stage comes next | nothing |
| `partition` | Wipes old signatures; writes each disk's partition table | partition tables |
| `assemble` | Creates md arrays, LUKS containers, LVM PVs/VGs/LVs and ZFS pools, and opens them | the new block layers |
| `open` | `--only open` alone (never `--through`): opens what `assemble` made and a reboot or `close` left closed, making nothing (holt-json.md's J14, RT10o) | no new layer: a pool's import, an md array's start (its superblocks' events), LVs that close made read-only writable again, a renamed pool's mountpoint; it stops arrays the rescue system assembled from the members |
| `format` | Makes filesystems and swap; creates btrfs subvolumes and ZFS datasets | filesystems |
| `mount` | Mounts the target tree under the target directory | mounts only |
| `restore` | Runs the archiver (rustic-bko, `--repo`) to restore a snapshot into the target tree; without `--repo`, the administrator restores by hand | the target tree, by the archiver |
| `boot` | Fixes up the restored system, rebuilds the initramfs, installs the boot loader, adds missing UEFI boot entries | the restored system, NVRAM |
| `snapshots` | (Only where the system has btrfs snapshots that it starts without, and with `--repo`: live-first.md.)  Makes those, and switches quotas on after them | subvolumes |
| `close` | Unmounts, exports pools, deactivates VGs, closes LUKS, stops md arrays | nothing on disk |

`plan` and `status` never write.  Every other stage is a dry run that prints
its commands unless `--commit` is given.

### Stages check the disks, not just a state file

load keeps a state file of finished stages (under `/run/bko-holt/`,
named after the layout's `generated` time and host), but it doesn't trust
it.  Each stage first reads the target disks with bko-holt dump's scanner and
decides from what is actually there:

- Its work is already done and matches the JSON: it says so and moves on, so
  re-running after an interruption is safe.
- Its prerequisites aren't there (`format` with no partitions, `boot` with an
  empty root): it refuses.
- Something else is there (a disk that isn't blank, a filesystem with another
  UUID): it refuses unless that disk was named with `--erase`.

`assemble` is the exception: it can't make again what it made (mdadm and
cryptsetup need it closed, pvcreate refuses a group's PV).  Run again over
an attempt that stopped or failed, it first takes down what that one opened,
the last made first: `vgchange --activate n` and the physical volumes'
labels off, `cryptsetup close`, `mdadm --stop`, `zpool export`, `geli
detach`.  Not what was open as that attempt began (`assemble.unfinished`
names it), nor a softraid volume: over those it fails, as over what an
`assemble` made that ended, and the failure says how to start again (`--only
partition` with `--erase`).  After a reboot, what it made is opened by
`--only open` instead (RT10o): each array, container,
volume group and pool read back as the layout's (type and identifier),
then `mdadm --assemble`, `cryptsetup open`, `vgchange --activate y`,
`zpool import -N`, `geli attach` or `bioctl -c C`, each skipped when it
is open already.  An array that can do without a member (RAID 1, 4, 5, 6 or
10) is opened without one that is blank or that mdadm finds behind the
others, and a warning names it and how to put it back (`mdadm NODE
--add`); `close` then counts the array as made.  `open` takes the disks as
this session's (their partition records), so the stages after it run as they
would have.

With a kept LUKS2 header (below, "Encryption") `assemble` also clears the
container first, and the header that then goes back opens what was there
before, so run over a finished restore it would lose it.  So there, in text
mode too, a run or a plan in which `assemble` would run is refused before
anything is written (`load/keptwipe.rs`), unless the disk is blank; or is
named with `--erase` and the partition stage runs in the same run; or this
session's partition stage wiped it (its record) and nothing has gone on to
`mount` since (`RUN_DIR/emptied`, written at that stage's end, removed once
`mount`, `restore` or `boot` is reached, or `close` with the tree mounted)
and no such container is still open.  So an `assemble` that failed runs
again; a restore that began, finished or failed, or one from before a
reboot, is opened with `--only open` or started again with `--only
partition` and `--erase`.  `assemble`'s first command looks at all of these
containers once more before any is cleared: each closed, and with no LUKS
header unless `RUN_DIR/emptied` is there (the partition stage zeroes each
partition's first 4 MiB).

What the disks show isn't all a stage does: `partition`, `assemble` and
`format` go on after their structure is there (the protective MBR's
active flag, `zpool reguid`, tune2fs, the features' read-back, btrfs's
subvolumes, default and quotas, keystores).  So each writes
`RUN_DIR/STAGE.unfinished` (the layout and targets, as the copy marks) as
it begins (where it can't, the stage doesn't begin, and the run ends 1)
and removes it after its last command: while it's there, its
row is "partly" whatever the disks show, and `--through` or Try again
runs it again (audit exec-1, exec-3); status's `next` names it even
once close's row reads done, and `mount` is refused while `assemble`'s or
`format`'s is there, as nothing would show later what is missing (QA 3).
An `assemble` or `format` whose first command failed and changed nothing
removes it too, and `left/DISK` (below) is as before.  Run again,
`partition` needs no
`--erase` for the table its own first attempt wrote: its mark also names
each target's size and kernel serial and WWID (device/serial or the
block device's own serial, as virtio-blk gives it; device/wwid or its
own wwid), which must be the same now, and a target with neither must be
blank or as that stage leaves a disk (the layout's table, nothing on it
or its partitions, and zeros where the stage zeroes each partition
before its sfdisk: the first 4 MiB and the last 1 MiB), so another used
disk that came up under the kernel name is still refused, a copy of the
table over data no probe names too.  `format` first unmounts the btrfs top levels and
keystore that attempt left mounted.  `restore` and `boot` do the same with
the top levels (`RUN_DIR/btrfs/UUID`, this layout's alone) before they change
anything, for a run killed in them; one that is in use stays, and the stage
fails and says so.  It does too, before it unmounts any, while a process other
than load and what started it names one or a path below it in its arguments: a
command of the killed run may live on (the archiver, waiting for the network)
and would then write into `/run`.  A second load run by hand at the same time
isn't noticed between two of its commands.  `close` does the same before its
own commands, and takes off `format`'s keystore too: what is under them can't
be closed while they are mounted, and Start again's `partition` can't wipe it
(audit r2rerun-3).  This layout's top levels are those of every btrfs in the
dump, one that `--reformat` now makes another type of too: Start again may
follow another choice than the run that was killed.  Where the disk is also in
use elsewhere (mounted outside `--target`, or swap), `partition` says `in_use`
and names that use, not `ours_busy`: close alone wouldn't free it.
While one is mounted close's row is "not done" ("still
open") and status's `open.mounted` names it, as on plain partitions it may be
all that is open, and bko-rescue runs close only where something is.
Nor do the file systems on the disks say that `format` ran: `partition`
zeroes each partition's first 4 MiB (none on the BSDs, illumos and Haiku),
and an md array whose data starts past that gives an earlier restore's back,
UUIDs and all, when `assemble` makes it again.  So `format`'s row is "not
done" while one there is older than this session's `partition`, by its
contents (`RUN_DIR/left`, "The marks" below; QA 3).
The boot stage likewise removes `boot.done` as it begins (audit
rewrite-6), and writes `boot.started` with the copy marks' text.  Once
the tree is closed close's row reads done, and the rows of mount, restore
and boot can't see the tree, so status's `next` reads the marks too: while
this session's restore stage began and didn't end (`restore.started`
without `restore.done`), its boot stage did (`boot.started` without
`boot.done`), the open stage took the disks and no boot stage ended since,
or load made something on them and the copy and the boot stage haven't
both ended since, `next` is mount, not "nothing" (audit list A, entry 1),
or `open` when what assemble made is there, closed (audit review
P-2).  Once both have ended, and `close` failed, `next` is `close`; but while
snapshots are still to be made by the stage `snapshots`, it is that stage, or
what comes before it: `mount` or `open`.  It is never `partition`, `assemble`
or `format` then, also where something that the restore made is gone: it is
`close`, and status says what is missing and how to go on without erasing the
system (2027-01-02).  Nor does it then say to run `--through` with the `--erase`
that it was given: after a restart that would begin with `partition`.  Where load can't tell whether the system there is complete,
and perhaps in use, status says so before it names `restore` or `boot`.  One place
decides whether the system is complete, or may be: load/found.rs.  Text mode
and `--json` name the same stage (2027-01-01; holt-json.md, `next`).  With the copy complete (`restore.done`), Go on's stages from there
are mount, boot, close, not the copy again (audit review P-1).  Both marks
name the snapshot too, by the ID that `latest` was as the copy began: a
later run with another `--snapshot` neither skips the copy as done nor
copies over it, but is refused, saying which one is there; a copy that
wrote nothing (a mistyped ID) is no snapshot's (holt-json.md, "The copy
marks (J10)").
A reboot clears these marks, and the rows decide as before (after one
between `assemble` and `format`'s end, nothing tells what an md array gave
back from what `format` made).  All of them are in "The marks", below.
A shared btrfs snapshot of the live system that an earlier restore stage made is
kept and made exact again (audit meta-3).  For the other snapshots a list on the
btrfs itself says which are whole, and whether the live system is complete
(`.bko-holt-state`; live-first.md, 3.3): a reboot doesn't clear it, `close` deletes it.

So a lost state file (a reboot in the middle) costs nothing, and the state
file mainly helps `status` explain what happened.

### The marks

load's stages may be run one by one, each by load or by hand, onto one disk
or several in a session.  Two rules hold however that goes (QA 3): nothing
that a restore may be in is made anew without `--erase` naming the disk, and
nothing is copied over another backup's files.  The marks in `RUN_DIR`
(`/run/bko-holt`; a reboot clears it, but on Haiku) that they need, and the
others:

| Mark | Written | Gone | What goes by it |
|---|---|---|---|
| `left/DISK` | as `partition` or `format` begins, and as `partition`, `assemble` or `format` ends, stops or fails (not `assemble` or `format` whose first command failed and changed nothing) | its contents, as soon as `mount`, `restore`, `boot` or (with the tree mounted) `close` has ended well: the volumes are there, whoever made them (the file stays: load made something on the disk, `boot` or `close` ended with files there that load didn't copy, and that an `assemble` or a `format` stage ended: `assembled`, only if no file system showed in what it made, and `formatted`; these two go as `partition` begins, and status goes by them: what this session made, and copied nothing into, is no earlier system) | what may be made anew without `--erase`, and whether `format` is due (below); whether the copy was made by hand, and `boot` has ended on it; `next` |
| `made/DISK` (not on Linux, nor where every target shows the layout's own identifiers) | as `partition`, `assemble` or `format` ends: the kind and identifier of what is on each partition of the targets; not where something the stages made shows no identifier | as one of the three begins | `status` alone: whether a target with none of the layout's identifiers (an MBR with signature 0, and UFS and HAMMER2, which get an identifier of their own: NetBSD, OpenBSD, DragonFly) still holds what load made there, so that the rows are shown.  Only the kind and the identifier of each are compared: what changed behind an identifier that stayed (files, a dd that misses the superblock) isn't seen.  Beside a next stage, status says to name the disk with `--erase`, and which stages then make anew.  Any other run without `--erase` is refused on it (`load/asmade.rs`) |
| `copied/DISK` | as `restore` begins: the snapshot; as it ends, that the copy is whole | as `partition` begins or `format` ends; after a copy that wrote nothing it names the one it named before | which backup's files are there; in text mode, whether the copy of them ended |
| `partitioned/TARGET` | as `partition` ends | as `partition` begins | the target's table is load's ("Safety", 2) |
| `STAGE.unfinished` (`partition`, `assemble`, `format`) | as STAGE begins; `assemble`'s says too what of what it makes was open then, and the members of the arrays that hold what they held (below) | as it ends, or its first command failed and changed nothing; `assemble`'s and `format`'s also as `partition` begins, and where `left` goes | STAGE's row is "partly", and `--through` runs it again; `mount` is refused (not for `partition`'s) |
| `emptied` | as `partition` ends, where a kept LUKS2 header is to go back | as `mount`, `restore`, `boot` or (with the tree mounted) `close` is reached, and as `partition` begins | `assemble` may clear that container |
| `restore.started`, `restore.done` | as `restore` begins, and ends: the snapshot | as `partition` begins; the first also as `format` ends, the second as `assemble`, `format` or `restore` begins | whether the session's last copy is whole; `next` |
| `snapshots.done` | as `snapshots` ends, where none is missing but those that the backup hasn't got: the layout and the targets | as `partition`, `assemble`, `format`, `restore` or `boot` begins | `close` deletes the lists on the btrfs's; the rows, `next` |
| `snapshots.failed` | as `restore`, `snapshots` or `close` ends, where btrfs snapshots are missing: the layout and the targets, and a line of JSON with the names | as `partition` or `restore` begins, as `format` ends, and as `snapshots` ends with none missing | the rows, `next` and the exit status (btrfs-snapshots.md, "When a snapshot fails") |
| `boot.started`, `boot.done` | as `boot` begins, and ends: the session's last one, whose the first says | as `restore` begins (under `--json`, `partition` too) or `format` ends; the second also as `boot` begins | `boot`'s row; `next`.  `boot.done` also says if the stage saw that no btrfs has a list of snapshots still to be made, which nobody can see once the disks are closed |
| `keys.done` | once `boot`'s key steps have run | as `partition`, `assemble` or `restore` begins | they aren't run again |
| `kept.for` | as `boot` begins, and once `restore`'s copy has ended (before any btrfs snapshot is made); as `partition` or `format` begins on the same disks: that it did | once `partition` or `format` has ended well on the same disks | whose the files are that `boot` puts back (below) |
| `opened` | as `open` ends | as `partition` begins | `next` |
| `partitioned.boot`, `format.began` (Haiku) | as `partition`, or `format`, begins and ends | the second as `partition` begins | whether the system restarted since; which disk it is; that what is in the partitions is older |

`kept.for` says which restore the files are of that load keeps in `RUN_DIR`
for the boot stage to put back (`load/kept.rs`): LVM's devices file
(`lvm-devices`, its directory's time beside it), the metadata of GRUB's files
(`grub-meta`), which paths of /boot and /etc/kernel had no SELinux label
(`no-label`), the times of EasyOS's running flags, what Slackware's mkinitrd
changes beside its image (`slackware-initrd`), that the fallback loader was a
copy of GRUB (`fallback-is-grub`), health-checker's state file
(`health-check.state`), and every path's atime (`atimes.before.gz`).  A boot
stage that stopped leaves them, and one run again for the same restore uses
them, for the tree has by then what the first one's programs wrote.

- The same restore is the same layout (host and dump time) on the same disks,
  by size, serial number and WWID, whatever their names are now.  A disk that
  has neither number, or has another's, goes by its name too; under another
  name it can't be told, and counts as another, which the warning says.  Where
  the tree is mounted matters to the atimes alone, which are listed again.
- `slackware-initrd` holds ld.so.cache, ldconfig's aux-cache, their
  directories' times and the initrd tree's `/dev`, as restored.  It is made as
  `slackware-initrd.new` and renamed, and renamed back before it is removed, so
  under its own name it is always whole, and the stage run again keeps it.
  Once they are put back it goes, and a later run keeps the tree's anew.
- What isn't in that copy wasn't in the backup, or `/var` or `/boot` wasn't
  mounted when it was made.  So it says too which directories `/var/cache` and
  `/boot` were (inode and birth time; device and inode where there is no birth
  time).  Where they are others by now, the stage run again adds what is there,
  before mkinitrd runs, and the put-back removes only what mkinitrd made in the
  same `/var/cache`.  The cost: on a file system without birth times whose
  device number changed in between, a `/var/cache/ldconfig` that mkinitrd made
  and the source hadn't got stays.
- `fallback-is-grub` (only with `--reformat`, where the dump doesn't say that
  the fallback loader is a copy of GRUB) is there where a compare before
  `grub-install` found that it is.  After it the two differ, so the stage run
  again goes by the file, which goes once the fallback is renewed, or a stage
  with `--removable` has ended.  That it was no copy isn't kept: a compare
  after `grub-install` says so too, and the first may have been made with the
  ESP not mounted.
- `health-check.state` is health-checker's state file as restored, with its
  time, there while the stage sets the file's ID in place.  It is made as
  `health-check.state.new` and renamed, and goes once the file has its time
  back.  The stage run again makes the file from it, but only where the file is
  the copy or its beginning, whatever the ID: that is all a stop can leave.
  Where the file has any other text, another `/var` is mounted, or it was
  changed since.  Nothing tells which, and the copy may be the only good one:
  the stage fails, changes neither, and names the copy, for the user to mount
  the right `/var` or remove the copy.  Not noticed, and so made from the copy,
  which is used up: a file that was only cut short by hand, and another
  `/var`'s that has the same text but for the ID (from an earlier restore of
  the same system), is empty, or is a beginning of the copy.  A new restore
  clears the copy once its last copy command has ended, not as the stage
  begins.  Where the file isn't there (`/var` not
  mounted), the stage fails too, keeps nothing new and leaves the copy.  A copy
  that isn't a regular file with a `LAST_WORKING_SNAPSHOT` line isn't used: the
  stage fails.
- After a reboot of the rescue system these are gone, and the stage run again
  can't tell: it keeps mkinitrd's files, leaves the fallback as it is, and takes
  health-checker's file as it finds it.
- `partition` and `format` remove the files only once they have ended well, and
  `restore` only once its copy has: one that failed first (a wrong password)
  has cost nothing.  Until `partition` or `format` ends, the mark has a
  `since` line, which goes again where the stage failed and what is on the
  disks is as it was.  Where it stays (a stage that failed part way, or was
  killed), nothing tells whether the tree is another one by now: `boot` uses
  the files, and warns; the line goes once `boot` has ended well, or where
  nothing is kept any more.
- `boot`, or `restore` after its copy, removes another restore's files, and
  says which before it does: in a warning where there was more than the
  atimes.  The mark keeps a `lost` line for it, so that the other restore's
  own boot stage says so too, once where only the name of its disk is another.
  `partition` and `format` write one as well where only its name tells the
  disk.  Once `restore`, or `format`, has made that restore's tree anew, its
  line goes.  While they are removed the mark says
  `clearing`: after a kill then, what is left is no one's.
- The atimes' list stays when the boot stage ends, for one run again: a new one
  would have the atimes that load's own look at the tree gave.
- No mark tells that a tree was restored anew by hand, for the same layout and
  targets, after a boot stage that stopped: LVM's file, Slackware's, the mark of
  the fallback, health-checker's (where the text is the same) and the atimes are
  the first copy's then.  Nor do the printed
  commands ask, run by hand: the plan names the files to remove first where
  they are another restore's, and says where they may be this one's own, which
  must stay.

`left` goes by contents (`load/anew.rs`).  A UUID or a name doesn't tell who
made what is there, nor what was put into it since: an earlier restore of
the machine, load's own half-made one and one finished by hand look the
same.  So `left` has the SHA-256 of what is in each file system of the
layout, in each partition of the disk (one that the backup doesn't have or
restore too) and on the disk itself: the first 8 MiB, or a container's first
48 MiB (an md member's from where its data starts) and, further in, where the
dump has them, the first 8 MiB of what is in a container or an array inside
it and of each logical volume there (as much more as a container in one goes
in), and that one's last; on the members of an array of stripes, all of the
rows that are part of it.  The first use of any file system shows there (each
kind made with load's options, mounted and given one file, 2026-12-24), but
for an F2FS, whose checkpoints big zones put further in, and a FAT12 or FAT16
behind many reserved sectors: of an F2FS it is its checkpoints too, and of a
FAT 8 MiB from its first FAT on.
As "older" it has what `partition` found or an array gave back, as "made" what
`format` made (or passed over, if `left` had it), as "begun" the arrays,
containers, volume groups and pools that `assemble` had made when it stopped
(not one where load can't tell where a volume in it is: past the smallest
member of a raid0, in a linear array, or in a group in another's volume).
Those go as `assemble` ends or `format` begins: from then on a restore may be
in one.
As "held" it has the members of an array that `assemble` made of members
that didn't agree (below): which half of a mirror is read is chance, so while
they hold just that, `format` is due and `mount` refused, whatever the array
shows.  Whatever is recognised there (swap isn't) and isn't in `left` as one
of the first three may hold a restore:

| Stage | Without `--erase` | With `--erase` naming the disk |
|---|---|---|
| `partition` | refused (`erase_required`), unless the disk is blank, or its table is load's and all that is in it is in `left` | wipes it |
| `assemble`, `format` | refused (`remake_after_restore`) over anything that isn't in `left`; but an md array with the dump's UUID, its data and stripes where the dump has them, is made again, as it holds what it held, while its members agree | make it anew |
| `mount` | refused while a file system there is "older": `format` is due; and while `assemble` or `format` stopped or failed: what it didn't come to may be missing | the same |
| `restore` | refused (`other_snapshot`) where `copied` names another backup, and, on a disk this session's load made something on, where files are in the tree, or were as `boot` or `close` ended, and `copied` names none: they were copied by hand; and (`tree_not_targets`) while a failed boot stage's mounts are still on the tree's /dev, /proc, /sys or /run: `close`, then `mount`, take them off, or `umount --recursive` of those places alone where a container couldn't be opened again once closed (`key_lost`) | the same: a copy deletes nothing |
| `open`, `boot`, `close` | make nothing | make nothing |

An array's members agree when each that the dump has is there and their
superblocks say the same: stopped, with as many events, each in its place
and nobody else in one, nothing to resync, rebuild or reshape and no bad
blocks.  `mdadm --create --assume-clean` takes them all for the same, so md
would read from one that dropped out, or was replaced, too.  `--only open`,
which the refusal names, starts the array from the others.

It's asked for the plan, and again as each stage's turn comes, as what is in
an array or a container shows only once that is open: the stages before it
have run then, and it has written nothing.  Where all that `assemble` does is
make arrays again that hold what they held, the plan leaves `format`'s to its
turn, for the file systems beside them too: all may be there by then, and
`format` is done.  Status asks it for Go on, which
isn't offered over a copy made by hand: `boot` and `close` finish that.

DISK is a hash of the disk's size, serial and WWID, and its kernel name.  A
disk that came loose and is back under another name is found by the first,
unless another disk that is there has the same, or had as the mark was
written (USB bridges may give every disk one serial).  Then, as for a disk
with neither serial nor WWID, the name alone tells, and with such a twin the
mark isn't sure: a refusal by it names no snapshot to go on with, and
status none.

Known, and so before the marks too:

- Equal disks that nothing tells apart (no serial and WWID, or the same ones)
  whose names swap in the session: `copied` is read for the wrong one, so
  one backup may be copied over the other, or taken for it.  (Nothing is
  made anew, as that goes by the contents.)
- A `latest` whose snapshot isn't known: a run warns (WARNING), and takes
  it and an ID for one backup.
- After a reboot no mark says whose files are there, nor that a stage
  hadn't ended: bko-rescue asks (rescue-screens.md, "Resume offer"), load
  by hand goes on over them.
- Files copied by hand aren't seen where load made nothing in this session
  or its own copy has begun, nor by a plan or status while a tree that was
  closed by hand isn't mounted again.
- `STAGE.unfinished` is the session's last run's alone: that `format` stopped
  on one disk between its last mkfs and its end (subvolumes, their default,
  quotas) isn't seen once another disk's `format` has begun.

And `--erase` is needed where load can't know its own again: for what it had
made as it was killed (SIGKILL, a crash; a Ctrl-C, SIGTERM or SIGHUP stops
it), for the arrays, containers, groups and pools of an `assemble` that
ended (another `--only assemble`, or `--only partition`), and for a ZFS pool
or a softraid volume that a stopped `assemble` made, once anything but the
next `assemble` exported or detached it (`--only close` too).  What somebody
finished by hand after a stopped `assemble` or `format` is mounted by hand
too.

`load/again/table.rs` runs every stage by load, stopped and by hand, onto one
disk and two, and then each stage once more.  `random.rs` there, and beside
`mirror.rs`, does all that in any order, by chance, and what may happen to a
mirror's halves; its `--ignored` tests do so for `BKO_HOLT_RANDOM=SECONDS`.

### `plan`

Checks, in this order, and reports all failures at once:

1. The JSON's format, schema and source system are ones load supports.
2. Every source disk maps to exactly one target disk (see "Mapping disks"),
   each at least as big, with the same logical sector size.  With
   `--fit-largest PCT` or `--fit SRC=PCT|fill` a smaller target is allowed
   too, and the layout is fitted to it (see "Fitting a disk of another size").
3. No target disk is in use, and each is named with `--erase` unless it's
   blank (see "Safety").  Off Linux the system's tools say what is in use
   (`mount`, `swapctl` or illumos' `swap`, `zpool`, ...): one that gives no answer, asked
   twice, isn't "nothing".  The disks it leaves in doubt are refused, with
   `--erase` too (`TargetDisk::use_unknown`): all of them without the mounts
   or swap; only those that may hold a vdev (ZFS, GELI, LUKS or unreadable
   content) without the pools, on Linux too while ZFS is loaded.
4. The stick's tools can recreate every feature the source had: ext4, XFS
   and btrfs feature names, LUKS ciphers and KDFs, md metadata versions,
   ZFS pool features (the check `stick-config.md`'s "Is this stick good
   enough?" makes at backup time, made again here).  Not checked: that the
   rescue system's kernel can mount what its mkfs makes (PCLinuxOS's XFS has
   metadir, which needs Linux 6.13; an older kernel fails in `mount`, after
   `format`: docs/design/pclinuxos.md, PC6).  Built so far for
   filesystems: a recorded feature bko-holt's probes can't name (ext's
   `FEATURE_I19`, XFS's `incompat_bit15`, btrfs's `compat_ro_bit9`, F2FS's
   `feature_bit20`, NILFS2's `compat_bit3`) is a problem, since load can't
   ask mkfs for it or read it back.
5. Everything in the layout is something version 1 can build (see "Out of
   scope").
6. Each mounted filesystem's recorded used space fits in its new size.  With
   same-size or bigger disks it always does; with a fit it's the
   check that decides whether a shrink is allowed at all.

Then it prints the commands of every later stage, with the target devices
filled in.

### `partition`

Per disk: `wipefs -a` on the disk (its O_EXCL open also refuses a disk
something still holds, before anything else writes), then zeroes with `dd`
through the disk's own node: its first 4 MiB and last 1 MiB, and the first
4 MiB (all of it, when smaller) and last 1 MiB of each partition the new
table will have.  wipefs erases only the magic it recognizes on the device
it's given, and the old partitions' content is still there: a PV label, a
LUKS header, an md superblock (1.0 and 0.90 at the end), ZFS labels (two at
each end) or a filesystem's superblock at a new partition's start or end
would be found by udev, LVM autoactivation, md's incremental assembly or a
pool import as soon as the kernel showed the partition.  Zeroed before the
table is written, the kernel never shows them.  Then `udevadm settle`, and
the table:

- GPT: written with `sfdisk` from a script built from the JSON, with the
  disk GUID (`label-id`), each partition's start, size, type GUID, partition
  GUID, name and attributes, and the same number of entries.  On a bigger
  disk, the backup header goes to the disk's end (`sfdisk` does that for a
  new table; dump's `backup_at_end` says whether the source had it there).
  libfdisk's script has no escapes (a `"` always opens or closes the
  string) and newer libfdisk unhexmangles `name=`, so a name with a double
  quote or a backslash is left out of the script and set right after it by
  `sfdisk --part-label -- DISK N NAME`, from argv as it is (before the
  protective MBR's bytes, which sfdisk rewrites with a GPT).  status counts
  the stage done only when those names are on the disk, so a stage stopped
  between the two runs again.  A name with a newline, carriage return or
  NUL is a problem: no plan line holds it.
- MBR: the disk signature, primaries, the extended partition and its logical
  partitions at their recorded sectors, types and boot flags.  One with no
  partition is written as a sector where the dump has its boot code, and is
  refused where it hasn't; a FAT on a whole disk has no table to write
  (holt-json.md "What a disk holds itself").  The other systems'
  write-table makes no extended partition, nor a table with a partition past
  the target's end: the plan refuses both (load/unmakeable.rs).
- Hybrid MBRs are recreated from `protective_mbr.entries` (audit cmds-4,
  fit-1).  sfdisk writes a plain protective MBR (one 0xEE entry, in slot
  1); after it, the partition stage writes the source's four entries over
  it (load/biosboot.rs, `hybrid_mbr`; the bytes from
  `writetable::pmbr_area`): each in its slot (`number`), with its type,
  active flag, start, length and CHS bytes (dump's `chs_start` and
  `chs_end`; computed as fdisk does for a dump without them).  The MBR's
  boot code area is left as before, and so is the disk signature, put back
  on its own.  On a bigger target an 0xEE entry that reached the source's
  end reaches the target's (its CHS end too, unless both are past CHS's
  reach); one that covered less (gdisk's hybrids) stays as it was.  A
  plain protective MBR (one 0xEE entry in slot 1) gets only its active
  byte, as before.  `--fit-largest` moves each hybrid entry with the
  partition it names exactly, and refuses the fit when an entry covers
  bytes the fit moves or cuts without naming one partition, or would pass
  32 bits.  What isn't written back, and is said in a WARNING (plan and
  dump): an extended entry and its logical partitions in that MBR, whose
  EBRs load doesn't make.  The write-table path for the other systems,
  load/writetable.rs, writes the same entries.

Partitions keep their exact sectors, so alignment and every offset recorded
inside them stay valid.  The BIOS boot partition and the gap after the MBR
are left empty: `boot` writes GRUB there where its arm installs GRUB for
BIOS.  A Linux dump doesn't record the MBR's 440 bytes of code, so no other
BIOS boot code comes back; the plan's WARNING notes name each shape that
loses it (`boot`, "BIOS boot code that isn't written back").

Raw GPT partitions (`raw_partition` in the dump, `src/rawpart.rs` and
`load/rawvol.rs`; docs/design/gnome-os.md, GN3: a DPS usr or usr-verity
slot, or on GNOME OS one holding nothing load can make) come back as their
bytes, as raw volumes do (`assemble`, below).  Their size is exact: a plan
whose raw partition isn't its `raw_partition.size_bytes` is a problem, and
`--fit-largest` refuses when the largest partition is raw.  `format` and
`mount` leave them alone.  The backup holds each as
`/.bko-holt/rawpart/PARTUUID.img`, put there by whoever runs the backup
(`bko-holt rawpart-stage`, holt/README.md); `restore` leaves
`/.bko-holt/rawpart` out of the tree and pipes the archiver's `dump` of
each image to `bko-holt raw-write --size N --sha256 H`, which writes only
the chunks that differ; a short stream or another SHA-256 fails the stage.
An empty slot (sysupdate's `_empty`) keeps its GPT entry, and gets zeros
(`raw-write --size 0`) instead of its old bytes.

Then `partprobe`/`udevadm settle`, and a check that the kernel shows every
partition at its recorded start and size (dump's `matches_kernel`).

### `assemble`

Bottom-up, in the order the topology needs: md first, then LUKS, then LVM.
ZFS pools come in this stage too, since a pool is the layer its datasets
live on.

- md: `mdadm --create` with the level, member count, metadata version,
  layout, chunk size, data offset, bitmap, name, homehost and UUID, and the
  members in their recorded roles.  It runs with `--assume-clean` (the members
  are blank, so there's nothing to resync); a resync would only slow the
  restore down.
- LUKS: see "Encryption".  Opened under the name crypttab gives it, so the
  restored system's crypttab matches what's open.
- LVM: from metadata, not from `lvcreate`.  load writes a VG metadata file
  from the JSON (`storage.lvm.volume_groups`, which carries every segment as
  LVM recorded it), then runs `pvcreate --uuid ... --restorefile` per PV and
  `vgcfgrestore`.  That keeps the VG, PV and LV UUIDs, the extent size and
  every LV's exact extents.  Then `vgchange -ay`.  Every LVM command load
  runs sees the group's own PVs only (`--devicesfile "" --devices PV,...`),
  so a group elsewhere on the machine, or a PV with one of the group's
  UUIDs on another disk, is never what it acts on.
  Groups that no device of the dump shows (2027-01-01, `load/unseen.rs`):
  - None of a group's volumes was active at the dump, as on a system without
    LVM's tools.  The dump has the group from its PVs' metadata.  `assemble`
    makes it with the same commands as any other.  Its volumes still need
    `--accept-empty` (below).  Status looks for each volume's node, and names
    the volume `VG/LV`, as it has no device name from the dump.  If one
    volume or more was active, those alone show the group, as before.
  - A group has no volume at all.  It is made too, with its UUIDs.  Where it
    is all that `assemble` makes, status looks for it on its PVs: each has
    its UUID, and one of them names the group.
  Before that, `--through` skipped a stage with only such a group to make, as
  status said "nothing to do", and `close` then failed.  `--only assemble`,
  which doesn't ask status, made the group, and so did `--through` where the
  stage had something else to make, such as the open LUKS container that the
  group is in (seen in guests on 2027-01-01, with 3e9e7d2d8).
  Groups that LVM can't make or activate are refused by every run that would
  partition or assemble, so before anything is written (the user,
  2027-01-01).  With `--accept-empty` too, as no answer makes LVM take them.
  Tried with LVM 2.03.31:
  - an exported group: `vgchange --activate y` fails;
  - two groups of one name: `vgcfgrestore` of the second asks a question
    while the first has an active volume, and fails without a terminal;
  - a PV whose extents end past its device, on the source and here:
    `pvcreate --restorefile` fails.  (If only the target is too small, the
    refusal is about that.)
  Each refusal says what to do on the source before a new dump: `vgimport`,
  `vgrename`, or `pvresize`.  For a PV bigger than its device it also names a
  target that gives it the room, where there is one, as that needs no source: a
  bigger disk, with `--fit SRC=fill` if the PV is on the disk's largest
  partition, or in LUKS on it (2027-01-02).  It names `--leave-out-disk` too where load
  takes that.  If the source is gone, `--leave-out-vg` restores everything
  but the group, and the rescue stick's menus offer it; the refusal gives the words to type, or says why the system
  can't do without the group ("Command line" below).
  `dump` warns of each such group, by the same rule (`unseen.rs`
  `refusals`), while the source can still be corrected ("What dump must
  record first" below).  It knows the source's devices only.  So its warning
  of a PV bigger than its device says "unless" that device gets the room
  where it is restored: load accepts the layout then.
  The seqno: vgcfgrestore commits the file's seqno + 1, and each of close's
  `lvchange`s (read-only, activation skip) one more (lvm2 2.03.31).  The
  restored root's `/etc/lvm/backup/VG` is the source's, at the source's
  seqno, and the first LVM command on the restored system that sees the
  group at another (its boot's `vgchange -aay --autoactivation event`, even
  a `vgs`) archives that file and the group in `/etc/lvm/archive`, making
  the directory, and writes the backup anew (LVM's `check_current_backup`;
  BackShot1, Xubuntu 26.04 on x13).  So the file's seqno is the source's
  less one and less close's lvchanges, at least 0, and close checks the group's
  seqno after them, before `vgchange -an`: a warning, on the terminal and
  in the log, where it isn't the source's (the rescue system's LVM may
  commit otherwise; a resumed load's open and close add to it) or where
  `vgs` fails, never a failure.  Two kinds of group keep the dump's seqno in the file, and come
  out above the source's, unchecked: one with thin pools (`lvcreate`
  commits a pool or a thin LV two or three times), and one the fit changed
  (its PVs' sizes, a fill-lv's LV: the restored backup describes the group
  before the fit, and a seqno other than its own is what makes LVM write it
  anew).  Not counted either: the restore stage's thin snapshots, and a
  resumed load's open and close, which runs close's lvchanges again.
  Thin pools (Vanilla OS's `vos-root`, Proxmox's `pve/data`:
  docs/design/vanillaos.md, Decision 3) are left out of that metadata
  file: the pool, its `_tdata`/`_tmeta`, `lvol0_pmspare` and its thin LVs.
  After `vgchange -ay`, `lvcreate --type thin-pool` makes each pool again by
  name, empty, with the dump's data and metadata sizes (exact, in `m`/`k`/`s`
  units), chunk size, discards, `--zero` and `--poolmetadataspare` (a
  striped data LV with `-i`/`-I`), then `lvcreate --type thin -V` each thin
  LV by name and virtual size, in the source's `device_id` order.  lvm2
  2.03's lvcreate refuses `--errorwhenfull` with `--type thin-pool`, so a
  source pool with ERROR_WHEN_FULL gets `lvchange --errorwhenfull y` right
  after its lvcreate, and the others nothing (a new pool queues when full,
  and `lvchange --errorwhenfull n` on it fails as "already unset").  Tags go
  on as `--addtag`; activation skip and read-only are set by `lvchange` in
  close, before the group's `vgchange -an`.  A pool or thin LV with
  autoactivation off on the source (`NOAUTOACTIVATE`, Proxmox VE 9's guests)
  gets `lvchange --setautoactivation n` once made: lvcreate refuses the
  option with thin pools, thin LVs and snapshots, and a snapshot doesn't
  take it from its origin (LVM 2.03.31, tried 2026-12-03).  The group's own
  flag and its linear LVs' are kept by vgcfgrestore.  The flag stops `-aay`
  alone; load activates with `--activate y`.  The PVs', the group's and its
  other LVs' UUIDs are kept; the pool's, its sub-LVs' and the thin LVs'
  UUIDs and device ids are new (nothing on Vanilla or Proxmox names them).
  External origins, a snapshot whose origin isn't a thin LV of its pool in
  the dump, a pool on RAID or cache, a striped metadata LV, a pool of more than one segment and a pool LV on a PV that
  isn't allocatable are refused; so is a rescue system without the
  `thin-pool` segment type, `thin_check` or dm-thin-pool.  So is a pool
  made smaller than the data or metadata its source had in use
  (`data_used_bytes`, `metadata_used_bytes`): that, not the sum of the thin
  LVs' virtual sizes, is the fit.  One thin LV alone may be bigger than its
  pool.  The pool's own devices (`_tdata`, `_tmeta`, `-tpool`, the pool LV and
  the sub-LVs under them) show the superblock of the thin LV written first
  into the pool; load makes nothing from that, and holds it to no size.  Each
  thin LV is held to its own.
  Thin snapshots (Qubes OS's revisions, docs/design/qubes.md) aren't made
  here but by `restore`, each once its origin's content is there:
  `lvcreate --snapshot` in origin order, resized where its size isn't its
  origin's, with the source's activation skip and autoactivation, then its own raw
  image.  So assemble is done without them, and `restore` with `--repo` only
  with them (one that isn't active, by activation skip after a reboot of the
  rescue system, is found by `lvs`); without `--repo` no stage's row asks for
  them.  A snapshot the dump didn't read as a raw volume is refused.  So is any other
  LV, thin, linear or striped, that wasn't active when the dump was made and
  that the dump didn't activate (it warns of it): nothing read what it holds,
  so it would come back empty, or with whatever its place on the target disks
  holds.  `--accept-empty VG/LV` takes that for one LV, with a note: a thin
  LV is made empty; a linear or striped one has its signatures and its first
  4 MiB and last 1 MiB cleared (what `partition` does to a disk) and holds
  its place's old bytes between; a thin snapshot is made as an empty thin LV
  of its own, and snapshots of it from that.  A Qubes volatile volume and a
  thin LV the dump shows to have nothing in it are made empty.
  An LV that was active and holds a closed LUKS container, a PV of no volume
  group in the dump, or a member of no md array in it, gets a note: nothing
  is made on it and nothing puts its content back (`closed_lv_note`).  The
  same three on a partition or a whole disk get a note as well (the PV's
  since 2027-01-01, `closed_leaf_note`), and `close` doesn't want them there
  (below).  The same holds for a partition or a whole disk with an old member of an array
  that ran without it at the dump (2027-01-01, `old_member_note`): it was
  removed from the array, or left out when the array started.  Its array UUID
  is a running array's, but the array doesn't list it.  A member that the
  array lists is no old one, whether in a slot or a spare; one listed as
  faulty is left out of `mdadm --create`, as before.  The note says that the
  device isn't put in the array again, how to add it, and with how many of
  its devices the array comes back if it was degraded.  An old member on an
  LV gets no note: `close` doesn't look at LVs.  Since
  2026-12-28 a restore in place over the LUKS container or the md member is
  refused too, until `--accept-empty VG/LV` (`only_copy`, `lost_lv`), as is one
  over a filesystem on an md array that runs on an LV.  So it is, since that day, on a data disk of a system whose backup is its own tree
  (KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core), where the backup has the
  image of a raw volume beside it; `--leave-out-disk` is the other way there.
  Where the volume group is on that system's own disk too, that way isn't
  there, and what was mounted on the data disk is refused as well: an LV, and
  on KDE Linux, Tiny Hat and Ubuntu Core a plain partition or an md array too
  (`on_a_tied_disk`; the user, 2026-12-28).
- Raw volumes (`raw_volume` in the dump, `load/rawvol.rs`): an unmounted LV
  that is a Qubes volume, a thin snapshot or the origin of one, or that
  holds a partition table or nothing load can make, comes back as its
  bytes.  So does one that wasn't active and that dump activated to read it
  (`activated`), whatever it holds but swap: nothing mounts it, so no backup
  of files has it (a stopped Proxmox container's ext4).  A volume group or
  ZFS pool that lies in raw volumes alone comes back with them and isn't
  made.  So an active, unmounted LV that is a PV of a volume group lying on
  such LVs alone, none of whose own LVs is active (a guest's, straight on
  its disk), is raw too.  The backup holds each as a sparse image at
  `/.bko-holt/raw/VG/LV.img`; `format` leaves the LV alone, and `restore`
  leaves those images out of the tree and pipes the archiver's `dump` of
  each to `bko-holt raw-write`, which writes only the chunks that differ
  from what the LV holds: zero runs stay unprovisioned and a snapshot keeps
  sharing its origin's blocks.  Without `--repo`, neither snapshots nor raw
  volumes are made, and the plan says so.
  What is on one is held to no mkfs's rules, since load makes nothing there,
  but a filesystem bigger than the volume is a plan problem, as on every
  device but a thin pool's own (`load/sizes.rs`, which says what else load
  makes nothing of): the dump is inconsistent then, and says so in its
  `restore_refused`.
  With `--repo`, `plan` and every run with a stage up to `restore` first
  list the snapshot's `/.bko-holt` (`load/rawlist.rs`: one `ls` of that
  directory alone, rustic's or restic's): a raw volume's or raw partition's
  image that isn't there, or isn't its exact size, is a plan problem, and
  so is a listing that fails, so nothing is erased for a backup that can't
  fill it.  A plan that would have the archiver ask for the password says
  it didn't look; a run with `--commit` looks.  An image may have its
  SHA-256 beside it, `VG/LV.img.sha256`, as `sha256sum` prints it, made by
  whoever made the image: `restore` then reads it back first (a failure
  stops it there) and `raw-write --sha256-file` fails on an image of
  another one.  Without it, the length is all that is checked.
- ZFS: `zpool create -d` with exactly the recorded features, the
  `compatibility` property, `ashift`, the vdev tree (mirrors, raidz, log,
  cache and spare vdevs) and the other locally set pool properties.  It's
  created with `-R` (an altroot under the target directory) and
  `cachefile=none`.  Then `zpool reguid -g` puts back the pool's GUID.

### `format`

- Filesystems and swap: see "Feature sets" and "Identity".  Each one is read
  back with bko-holt dump's probe right away, after its mkfs and the
  commands that finish it (tune2fs, nilfs-tune, jfs_tune), and compared
  with the JSON (see "Feature sets").  The plan shows it as a `# check:`
  line.
- btrfs: subvolumes created with their recorded paths and IDs where btrfs
  allows it, read-only flags and properties set, and the default subvolume.
  With `--repo`, snapshots the backup holds below a mounted subvolume
  (snapper's `/.snapshots/N/snapshot`) wait for `snapshots`, after `boot`, which
  makes each one a snapshot of the one before it and restores only its changes, so
  they share their extents; quotas go on after them
  (docs/design/btrfs-snapshots.md; `--btrfs-snapshots copy` restores each in
  full instead).  So does a snapshot with a mount of its own.  One that the system
  needs to start is made in `restore`.  Another that fails is left out and named, and
  the run ends with 7, but the live system is restored and starts.  Timeshift's snapshots (`timeshift-btrfs/snapshots/NAME/@*`
  at the top level, where no mount reaches them: BigLinux,
  docs/design/biglinux.md) are outside the backup, so they are not made
  (an empty one would only be deleted by Timeshift as incomplete); the
  plan says so in a note.  A source whose default is the top level but
  whose superblock has the `default_subvol` flag gets `set-default` of the
  top level, so the flag comes back too.  A default the dump couldn't read
  (null, with that flag) is the subvolume the source had mounted where
  fstab names none, else at /, with a note; a plan problem when it isn't
  in the dump's list (the user, 2026-12-22).  The top level's own `ro`
  (subvolume 5, which `btrfs subvolume list` never shows: dump's
  `top_level.readonly`, true on SteamOS's two rootfs; docs/design/steamos.md,
  S3) is set last, in the boot stage's tail after the atimes are put back,
  since nothing can be written to the filesystem after it.
- An LV that was active but mounted nowhere, holding a filesystem load can
  make, is made and stays empty (a running container's root filesystem is
  mounted in the container alone); the plan has a note for each.
- ZFS: datasets and volumes created top-down with every locally set
  property, encryption roots with their key format and location, and
  `canmount`/`mountpoint` exactly as recorded.

### `mount`

Mounts the target root at the target directory (`--target`, default
`/mnt/bko-target`) the way the restored system will mount itself: from the
JSON's fstab, with btrfs subvolumes and ZFS datasets, ordered by mount point.
Swap isn't activated.  The ESP and `/boot` are mounted, because the archiver
restores their files like any others.

An fstab line whose spec the dump couldn't resolve (`resolves_to` null: a
dump made before bko-holt read the quotes in a tag value as libblkid and
systemd do) is mounted from the device the dump's mounts show at its mount
point, when that is the file system itself (its root, or the btrfs subvolume the line's `subvol=`
names; not ZFS, not a bind), of the line's type, and no other fstab line
there resolves: the backup's files under it are that file system's, and
restored into the one below they'd be hidden by the restored system's own
mount.  A Note says so.  Otherwise the line isn't mounted, with a Note.

The tree is the backup's (`storage.backup_sources`), which fstab need not
cover (audit cmds2-1, cmds2-7; load/unlisted.rs):

- A filesystem the source had mounted with no fstab line (a systemd
  `.mount` unit, Proxmox VE's directory storage, gpt-auto's /home, one
  mounted by hand) is mounted at its backup source's path, as the source
  had it (its root, or the btrfs subvolume; vfat with the source's
  options, btrfs with its `subvol=` and compression), on generic Linux
  (not the systems with a tree of their own, `ABRoot` or the BSDs).  A
  Note says so.  One load can't mount so (not a filesystem load makes, a
  directory of one bound there, not restored, an ostree system's) is said
  in a Note: its files go into the filesystem below.  The ESP a running
  system's dump has at /efi or /boot with no fstab line (gpt-auto's) is
  left as before, with a Note (stick-stacks.md D9).
- A line (without `x-systemd.automount`) at whose path nothing was mounted
  when the source was dumped (no mount and no backup source there): what the
  backup has at that path is the filesystem below's.  The line's own isn't
  mounted there, or it would get those files, over its own of the same
  names, and the one below would lose them.  It gets its files where it was
  read, if it was, and a Note says so, and that the restored system mounts it
  there again over those below.  One that comes back empty has no directory for
  what fstab mounts below it; the Note names those, to be made by hand if `mount`
  complains (systemd makes them itself).  Mounted all the same:
  - a `noauto` line at /boot, below it, at /efi or of an ESP, since the boot
    stage writes there, with a Note that the backup has none of their files;
  - a line without `noauto` there, and at another place that the boot stage
    needs (`BOOT` in load/elsewhere.rs: /etc, /usr but not /usr/local,
    /nix/store ...), unless its filesystem (of a btrfs that subvolume) was read
    elsewhere;
  - any line of a dump without backup sources, which can't tell, and one
    without `noauto` where none is of `/`, on ostree, on a system whose
    backup is its own tree, and off Linux.
- A line that names a btrfs subvolume (`subvol=`, `subvolid=`) that the
  source didn't have either (a deleted snapshot's, with `nofail`) isn't
  mounted, with a Note: its mount would fail after the disks were written.
  Only where the dump lists that btrfs's subvolumes, every one that was
  mounted among them, and nothing of that btrfs was mounted there; never /.

A btrfs whose superblock has `compress_zstd` while no compression property
and no fstab `compress` option says so is mounted with
`compress-force=zstd` added, so its files come back compressed as they
were; SteamOS's two rootfs always are, whatever their property says
(docs/design/steamos.md, S3).  The plan has a problem, before anything is
partitioned, for a btrfs whose top level's files can't fit as the restore
writes them: uncompressed (dump's `top_level.uncompressed_bytes`) where
nothing compresses them, else at the source's ratio.

It ends by printing the mount tree and the archiver's target directory.  The
restore's job is to fill exactly that tree.

### `boot`

Runs only after a restore, and checks that one happened first: the target
root's `etc/os-release` matches the JSON's `os`, and `/boot` holds at least
the kernel the source was running (`boot.kernels.installed[].running`).
Then, chrooted into the target (with `/dev`, `/proc`, `/sys`, `/run` and
efivarfs bound in):

1. Identifier fix-ups (only with `--new-uuids`, or where a layer couldn't
   keep its old identifier; see "Identity"): rewrite fstab, crypttab and
   `mdadm.conf`, and regenerate `/etc/zfs/zpool.cache`.
2. Key files: containers and encryption roots that were created with a
   temporary key get the restored key file added and the temporary key
   destroyed (see "Keys follow the original system").  If the restore didn't
   bring the key file back, `boot` stops here and says which one is missing.
   A ZFS key file inside the restored tree (`keylocation=file://` on the
   pool's own datasets, ZFSBootMenu's `/etc/zfs/zroot.key`) must be the
   `--key-file` the pool was made with, byte for byte, or `boot` stops; for
   a passphrase or hex key, one newline more or less at the end is the same
   key (libzfs reads the first line and drops its newline: the ZFSBootMenu
   guide's `echo ... > /etc/zfs/zroot.key` leaves one).  The restored file
   is never rewritten.
3. The initramfs, remade by the source's own generator, as the dump's
   `boot.initramfs.generator` names it (the restore changed identifiers the
   image embeds: crypttab, mdadm.conf, the zpool cache, LVM and md UUIDs):
   - Debian's family (and Chimera): `update-initramfs -u -k all`.  A dump
     with no generator load knows gets it only where the source has it
     (`boot.initramfs.update_initramfs`), otherwise the plan has a problem.
     An older dump whose package list is empty (rpm had failed) gets
     dracut, with a note, on the systems with rpm whose own tool it is
     (`RPM_DRACUT`; the user, 2026-12-22), not on PCLinuxOS.  A list of
     names no rpm database of its system has (dpkg's or pacman's, read in
     its place) is a problem, and so is an empty one whose source had an
     update-initramfs (`foreign_package_list`).  No list at all isn't: such
     a dump couldn't read it, and found the generator by its program.
     With RESUME unset or `auto` and a swap device, the resume device a
     restored image's resume hook had picked (its `zz-resume-auto`) goes
     in conf.d while it runs (`UPDATE_INITRAMFS_RESUME`).  With a swap in
     a LUKS container of its own in crypttab (Calamares's encrypted swap),
     it runs inside `CRYPT_SWAPS_VIEW`: cryptsetup's cryptroot hook gives
     an image the resume device's line in cryptroot/crypttab, from RESUME
     or else from /proc/swaps, where the source had that swap on and the
     chroot has none.  So when a restored `/boot/initrd.img-*`'s
     cryptroot/crypttab has the container's line, the target's
     /proc/swaps shows its open mapping (`/dev/dm-N`; a file of the
     rescue's bound over it, nothing turned on or written on the target;
     its line as the kernel writes it, the path padded with spaces, since
     the hook takes the device with `cut -d " " -f 1`) while the
     initramfs is remade, and a remade set without the line is a
     warning.  unmkinitramfs unpacks into the target's /tmp, whose times
     are put back.  No such line: the command as it was (Linux Lite 8.2
     on g3, 2026-12-19);
   - dracut (Fedora, Rocky, Mageia, Void, EndeavourOS, Garuda, openSUSE):
     `dracut --force --kver K` for each kernel in `/lib/modules` (Mageia's
     dracut writes `/boot/initrd-K.img` by default; EndeavourOS with
     GRUB, by eos-dracut, and Garuda, by garuda-dracut-support, name each
     image after its kernel's package: their own `dracut-rebuild`);
   - mkinitcpio (Arch and its family): `mkinitcpio -P`; mkinitfs (Alpine):
     `mkinitfs K` for each kernel, after adding `nvme` or `mmc` to
     mkinitfs.conf's features when a disk restored onto needs it and they
     lack it (`load/mkinitfs.rs`);
   - Gentoo (docs/design/gentoo.md, docs/design/gentoo-finish.md):
     installkernel's `install.conf` names the generator and the layout.
     With the `grub` or `compat` layout, dracut makes each kernel's image
     under installkernel's name, `dracut --force /boot/initramfs-K.img K`,
     for each kernel that had one, and puts the restored image's mode and
     owner back after it (`DRACUT_ONE_IMAGE_KEEP_MODE`: dracut's umask
     would leave installkernel's 0644 image 0600; GF1); `none` makes
     nothing, and its note names kernels that still have an image in
     /boot.  ugrd (GF7) remakes each `/boot/initramfs-K.img` in the chroot
     as installkernel's hook does, `ugrd --no-rotate --kver K` into a new
     file that gets the old image's mode, owner, ACL, xattrs and SELinux
     label (`cp --attributes-only`) and then replaces it
     (a failed run leaves the restored one), with the restored
     `config.toml` as it is, host-only and validated against the restored
     mounts; refused without ugrd installed, with a detached header or a
     key file missing at the dump.  An image that is a symlink stays one:
     the file it leads to is remade, or the step fails if that isn't a
     regular file of the restored system.  The `bls` layout with systemd-boot
     (GF5): dracut remakes the initrd each systemd-boot entry names on the
     ESP, `ESP/TOKEN/KVER/initrd` (plain `DRACUT_ONE_IMAGE`: the ESP is
     vfat), only for entries under this machine's entry token (else its
     machine ID); another system's or a hand-written entry is kept with a
     note, and none under the token while others exist (a reinstalled
     ESP) is refused.  The kernel's version is KVER, or the entry's
     own `version` where only that has modules (`version_by_entry` in the
     dump); where an older dump has the entry's without saying so, the
     image stays, with a note.  The `uki` layout (GF8): only the dist-kernel's
     prebuilt `generic-uki` with no generator, kept as restored in
     `ESP/EFI/Linux` (each checked against the dump's size, or noted where
     the dump has none), nothing remade.  Refused by name: genkernel, an unknown generator (images in
     /boot, no install.conf, no dracut), dracut- and ukify-made UKIs, other
     layouts, an image at `/lib/modules/K/initrd` (but not the kept
     generic UKI's own, from the backup); at plan time also a ZFS
     root and split-usr (a musl CHOST is a note).  HoltTest1 has passed on
     the guests of GF1-GF8; the five new ones aren't published yet
     (gentoo.md, "Status").  installkernel's `.old` copies come back as they were,
     with a note;
   - booster (PikaOS, docs/design/pikaos.md; `booster.yaml`'s keys under
     `boot.initramfs.booster`): `booster build --force --kernel-version K
     /boot/booster.img-K` for each kernel that had one, host-only as the
     source's were, without Pika's `update-initramfs` wrapper; the
     `.dpkg-bak` and `.bak` copies come back as they were;
   - mkinitrd (Slackware's generic kernel, docs/design/slackware.md;
     `boot.initramfs.mkinitrd`): the source's own command again, from
     `/boot/initrd-tree/command_line` (else mkinitrd.conf, read with -F),
     for each kernel, `-o` as recorded; the huge kernel has no initrd
     (`none`);
   - mkinitrd-rh (PCLinuxOS's Red Hat mkinitrd 6, whose images' init is
     nash, docs/design/pclinuxos.md; `boot.initramfs.mkinitrd_rh`):
     `mkinitrd -f /boot/initrd-K.img K` for each kernel that has an image
     mkinitrd made and its modules, with installkernel's `INITRDOPTS` last.
     Another kernel's image stays as restored, with a note, as do
     bootloader-config's `.old` copies.  mkinitrd reads /'s type from the
     rewritten fstab and the drivers from this machine's /sys, and nothing
     it changes outside /boot stays, but /tmp's time: the keymap
     directory's time and an owner's `delete.map` are kept, and a tmpfs is
     over /etc/blkid meanwhile.  It exits 0 even when it can't find the
     root device, so an image without its driver shows at boot (or in
     `rewrite --check`, with `--reformat`).  The installer's graphical boot
     splash isn't remade.  Where dracut made the images that boot, dracut
     makes each again as `/boot/initrd-K.img` (no guest has it).  A root on
     LUKS, LVM or md is a problem in the plan;
   - geninitrd (Slackware -current, docs/design/slackware.md;
     `boot.initramfs.geninitrd`): each `/boot/initrd-VERSION.img` made
     again by what geninitrd's setup.01.mkinitrd runs for that kernel
     (`mkinitrd -F /etc/mkinitrd.conf -k V -o IMAGE` with a mkinitrd.conf,
     else mkinitrd_command_generator.sh's command with `-L -R -o IMAGE`,
     run), not geninitrd itself; dracut and an override script leave the
     restored images as they are, with a note;
   - nothing where the image is prebuilt with the kernel (AerynOS; Solus,
     whose `initrd-com.solus-project.*` come built in the kernel's package), comes
     with the image (ostree) or is in the store (NixOS, Guix System: each
     generation's kernel and initrd are store items, named by grub.cfg).
4. The boot loader, as `boot.loader` recorded it:
   - GRUB on BIOS: `grub-install` on the target disks that map to debconf's
     `grub-pc/install_devices`, then `update-grub`.  Mageia
     (docs/design/mageia.md, decision 11): after its `grub2-install`,
     `/boot/grub2/install.sh`, which grub2-common's updates run again, is
     made to name that disk by its `/dev/disk/by-id` link, only when it is
     the one line `grub2-install /dev/X`; a USB disk, or one with no such
     link, leaves it as restored, with a log line.  PCLinuxOS's, which
     grub2's updates run, the same way.  NixOS: the store's own
     GRUB's `grub-install`, grub.cfg kept.  Guix System, whose store holds
     no GRUB: the rescue's `grub-bios-setup --directory` on the source's own
     `boot.img` and `core.img`, restored in `/boot/grub/i386-pc`, grub.cfg
     kept; on UEFI nothing runs in the chroot (the ESP's
     `EFI/Guix/grubx64.efi` comes back; only the NVRAM entry is made).
   - GRUB on UEFI: `grub-install --target=x86_64-efi` into the mounted ESP,
     with the bootloader ID taken from the directory of the entry the firmware
     booted (`\EFI\DEBIAN\SHIMX64.EFI` gives `debian`), with shim when
     `boot.loader.via_shim` says the source booted through shim, then
     `update-grub` on Debian's family, elsewhere `grub-mkconfig` (Fedora's
     `grub2-mkconfig`) into the restored grub.cfg.  This also embeds the restored LV's
     `(lvmid/VG-UUID/LV-UUID)` when /boot/grub is on LVM (Gentoo's
     Thinkpad).  On Gentoo through shim it refuses: it would write an
     unsigned GRUB over the signed one.  So it does on Gentoo with
     Secure Boot on and no shim (the owner's own keys, GF1), and on a
     Gentoo with no ESP in the dump where fstab names one, instead of
     falling back to `/boot/efi`.
     The ID keeps its case (BigLinux's `\EFI\BigLinux`).  On BigLinux with
     /boot on btrfs, `btrfs filesystem defragment --nocomp -r` of /boot
     and /usr/share/grub follows, as its installer's `btrfs-fix` does, so
     GRUB reads its files uncompressed.
     GRUB 2 through shim with `/boot/grub2` (Fedora, Rocky, openSUSE
     Tumbleweed and Leap 16, docs/design/leap16.md) runs no
     `grub2-install` or `shim-install`: the restored ESP already holds
     shim, the signed GRUB and MokManager (openSUSE's `EFI/opensuse` and
     the fallback `EFI/boot`), which either would rewrite, so only
     `grub2-mkconfig -o /boot/grub2/grub.cfg` and the boot entries run.
     GRUB 2 without shim on Mageia (`os.id` mageia, docs/design/mageia.md,
     decision 5), whose `EFI/mageia/grubx64.efi` is `grub2-install`'s own
     image and names /boot's partition by its number, is installed again:
     `grub2-install --target=x86_64-efi --efi-directory=/boot/EFI
     --bootloader-id=mageia --no-nvram`; `EFI/BOOT/BOOTX64.EFI` is renewed
     only when it is a copy of that GRUB (in the dump's ESP inventory, or,
     with `--reformat`, by the restored files' bytes; `--removable` writes
     it); then `grub2-mkconfig -o /boot/grub2/grub.cfg`, and the `mageia`
     boot entry by efibootmgr.  On UEFI `install.sh` names no disk and is
     left alone.
     GRUB 2 without shim on PCLinuxOS (`os.id` pclinuxos alone, whatever
     `via_shim` says, docs/design/pclinuxos.md) is installed again the same
     way, with `--bootloader-id=pclinuxos` and the same rule for
     `EFI/BOOT/BOOTX64.EFI`; a source that booted through somebody's shim
     gets a note that the new image is unsigned.  os-prober is off for
     `grub2-mkconfig` by a bind of `/usr/bin/true`, or of `/bin/true` where
     there is none, as on PCLinuxOS.
     Qubes OS (`os.id` qubes, docs/design/qubes.md), GRUB 2 without shim
     booting Xen, installs no GRUB either (`EFI/qubes/grubx64.efi` and the
     fallback come back with the ESP): `grub2-mkconfig` in the chroot with
     os-prober off, `20_linux_xen` making Xen's entries from the restored
     `/etc/default/grub`; the stage fails if the menu has no Xen entry, and
     "Qubes OS" goes in the NVRAM when the source's had none.  Shim, no
     `boot.xen`, no `20_linux_xen`, or an `rd.luks.uuid=` the layout doesn't
     have are problems in the plan.
     On AnduinOS (`boot.loader.mok` recorded, or shim and `anduinos-grub`) it runs no
     `--target=x86_64-efi` install: the restored ESP already holds shim and
     the GRUB signed by the machine's own MOK, which a fresh `grub-install`
     would replace with an unsigned one, so it keeps them and runs only
     `update-grub` and the boot entries, with a note: other hardware with
     Secure Boot on must enroll the MOK again (`mokutil --import`).
   - GRUB's core in a BIOS boot partition (AnduinOS installs both): a
     `grub-install --target=i386-pc` on each disk whose BIOS boot partition
     held GRUB's core in the dump, before `update-grub`.  The other UEFI
     arms (the generic one, GRUB 2 through shim, the rest) write no BIOS
     GRUB: see "BIOS boot code that isn't written back" below.
   - systemd-boot: `bootctl install`.  For Gentoo's `bls` and `uki`
     layouts it runs in `BOOTCTL_KEEP_ETC`, which puts
     `/etc/kernel/entry-token` back as the source had it (bootctl would
     write one).
   - LILO (Slackware on BIOS, `boot.lilo`): `lilo -t -v`, then `lilo -v`,
     in the chroot, on a copy of lilo.conf (`/etc/lilo.conf.bko-holt`,
     removed after) in which each image whose root= is a /dev/ path gets
     `root=PATH` last in its append=: lilo stores root= as the device's
     number under the running kernel, and virtio_blk's major is dynamic
     (254 under the rescue, 253 under Slackware's huge kernel), so the
     kernel finds root by name instead.  The user's lilo.conf is kept as it
     was.  Only boot= a whole disk, by kernel name.
   - ELILO (Slackware on UEFI, `boot.elilo`): nothing installed; after the
     mkinitrd step the new initrd is copied over each ESP copy of it
     (`EFI/Slackware`, `EFI/BOOT`), and the "Slackware" NVRAM entry for
     `\EFI\Slackware\elilo.efi` is made (an older copy of it deleted
     first, efi-dedupe).
   - clr-boot-manager (Solus, docs/design/solus.md; `os.id` solus and
     `boot.loader.manager` clr-boot-manager, before the systemd-boot arm):
     nothing runs in the chroot.  The restored ESP (mounted at `/boot`
     from the dump, as it isn't in fstab) holds shim as
     `EFI/com.solus-project/bootloaderx64.efi` and the fallback,
     systemd-boot as `grubx64.efi`, MokManager, every kernel and initrd CBM
     copied and the loader entries (`root=PARTUUID=`, which format keeps);
     `bootctl install` would replace the signed chain and CBM in the rescue
     chroot would see the stick's ESP (`LoaderDevicePartUUID`) or, with
     `--path`, write a plain systemd-boot over the fallback.  Only the NVRAM
     entry "Solus Linux Bootloader" is made, when the dump had none for it;
     notes say Solus's key must be enrolled again on other hardware with
     Secure Boot on (`solus-enroll-me.cer`) and the next `eopkg up` runs
     CBM itself.  A Solus dump from BIOS is refused.
   - proxmox-boot-tool (Proxmox VE, docs/design/proxmox.md;
     `boot.proxmox_boot`, before any loader arm): the ESPs listed in
     `/etc/kernel/proxmox-boot-uuids` aren't mounted or backed up; format
     made each with its volume ID, and the chroot runs `proxmox-boot-tool
     init /dev/disk/by-uuid/ID` for each in the list's order (`bootctl
     install`, which makes its NVRAM entry; `efi_entries` doesn't make it
     again), then one `proxmox-boot-tool refresh`, then writes the list back
     as dumped.  With `--no-nvram`, `init` runs in a mount namespace of its
     own over an empty tmpfs in efivarfs' place (systemd 257's `bootctl
     --graceful` fails with efivarfs only unmounted).  GRUB modes, shim, an
     ID with no device and a Proxmox other than 9 are problems in the plan.
   - TrueNAS (docs/design/truenas.md; `boot.truenas`, before any loader
     arm): every boot environment under `boot-pool/ROOT` is recreated with its
     user properties and `bootfs`, filled from the archive (the inactive ones
     through their `/run/bko-be/V` backup sources, unmounted first), and
     `readonly=on` is held back until the end of this stage.  The chroot runs
     `grub-install --target=i386-pc` on each boot disk, and with each
     unmounted ESP (formatted with its volume ID) mounted only for it
     `grub-install --target=x86_64-efi --bootloader-id=debian --no-nvram`
     and a copy to `EFI/boot/bootx64.efi`; then one `update-grub` (os-prober
     off) and no initramfs rebuild.  `efi_entries` makes `TrueNAS-N`.
   - MX Linux and antiX beside another system on the ESP: `grub-install`
     goes to `EFI/MX` (`EFI/antiX`).  Then `EFI/debian/grub.cfg`, where the
     Debian that it leads to isn't restored, gets the content of
     `EFI/MX/grub.cfg` (docs/design/mx.md, "An ESP shared with a real
     Debian").
   - rEFInd (PikaOS): nothing installed.  Its binaries, drivers, theme and
     `refind.conf` (in `EFI/refind` and `EFI/BOOT`) come back with the ESP,
     and `refind_linux.conf` with /boot; only the NVRAM entry is made, when
     the source had one (not in "BOOTX64 mode").  The plan refuses rEFInd
     through shim, and makes it a problem when `refind_linux.conf` names a
     `root=UUID=` or `rd.luks.name=` UUID the layout doesn't have.
   - ZFSBootMenu (Void, docs/design/zfsbootmenu.md; `boot.zfsbootmenu`):
     nothing installed.  Its EFI images (unified kernel images, the
     release's in `EFI/ZBM`) come back with the ESP, with a note giving
     each one's SHA-256 as dumped.  Step 3 remade the booted boot
     environment's initramfs; the other boot environments, restored
     through their own backup sources under `/run/bko-be` and unmounted
     when the stage starts, keep their `/boot` as restored.  Only the NVRAM
     entries are made.  The plan refuses a boot environment pool missing
     from the layout, a bootfs missing from its datasets, and no image on
     an ESP that fstab mounts; with `--no-nvram` or `--removable` and no
     image at `EFI/BOOT/BOOTX64.EFI`, a note says the copy won't boot by
     itself.
5. UEFI boot entries (see "UEFI boot entries").
6. Where step 4 ran `grub-install`, `update-grub` or `grub-mkconfig` (or
   Fedora's `grub2-` ones), the files they made anew get their metadata back
   (`bko-holt grub-meta`, `load/grubmeta.rs`).  A new file has the mode of
   load's umask, root's owner and no ACLs of its own: MX's 0664
   core.efi, grub.efi and load.cfg came back 0644.  `grub-meta keep`, before
   the chroot, lists the mode, owner and extended attributes (ACLs among
   them) of each regular file in /boot/grub or /boot/grub2 in
   `RUN_DIR/grub-meta`.  `grub-meta back`, after the SELinux labels and
   before the atimes are put back, sets what differs, and removes the list.
   The policy's labels stay: the kept one goes only on a file without any.
   What can't be put back is a warning, and the list stays then.  A file the
   backup hadn't got keeps what GRUB gave it, and contents and mtimes stay
   the new ones.
   A boot stage run again after one that stopped uses that one's list for
   the files GRUB may have made anew since: another file than the list was
   made of (its inode and birth time), that wasn't given an mtime from
   before it was made, as an archiver does.  Any other is listed as it is
   now, for the tree may have been restored anew by hand.  No clock of the
   earlier run is asked.  A list that isn't whole is discarded, with a
   warning.  Whose the list is: "The marks", `kept.for`.  A rescue system started
   again after a boot stage that stopped halfway has lost the list, and load
   can't say so: boot.started and the other marks were in `RUN_DIR` too, and
   in the tree GRUB's newer files look the same after a stage that ended.
   That boot stage run again leaves those files the mode GRUB gave them.
7. The SELinux labels: where the restored system has a policy that isn't
   `disabled`, `setfiles` in the chroot labels /boot, load's log and
   /etc/kernel, for what this stage wrote there has no label (initramfs
   images, GRUB's files, bootctl's entry-token). It takes whole
   directories, and gives a path whose label is another than the policy's
   the policy's. But what was restored in /boot or /etc/kernel without a
   label keeps none, also where this stage made the file again (user,
   2026-12-27; `bko-holt no-label`, `load/nolabel.rs`): Qubes OS's dom0 has
   a policy, a kernel without SELinux, and labels on /boot and its
   lost+found alone. `no-label keep`, before the chroot, lists the paths
   without one in `RUN_DIR/no-label` (none without an /etc/selinux/config,
   nor of an ESP); `no-label back`, right after setfiles, takes theirs off
   again. What is made anew where the source had nothing keeps the policy's
   label. A boot stage run again, after one that stopped or one that ended
   (`no-label.done`), goes by the first one's list; what was given a label
   after one that ended keeps it. With that gone, a path that was last
   written as it was made isn't listed, for an archiver gives it the
   source's mtime (`made_there`).

On ABRoot (Vanilla OS 3, `boot.abroot`: docs/design/vanillaos.md) the
stage runs none of 1 to 4 and no chroot.  The master grub.cfg on /boot,
each root's `abroot.cfg`, kernels and initramfs in the init LV, shim and
GRUB on the ESP all come back with the restore, every UUID, label and LV
name they hold kept; Vanilla's `update-grub` is a stub that fails, its
initramfs is ABRoot's own, and the roots are read-only images.  The mount
stage has already mounted ABRoot's tree beyond fstab's (the init LV at
`boot/init`, the other root at `part-future`, and /var, which mount-sys
mounts by label).  The gate is the present root's `/abimage.abr` (else
`var/lib/abroot`).  Then: the atimes; a check script that the master
grub.cfg's default entry leads to the root the dump's grub.cfg booted next
and each root's `abroot.cfg` to its own kernel, initramfs and filesystem
in the restored tree (a backup taken across an upgrade's grub.cfg swap
fails here); the UEFI entries the dump recorded (Vanilla's own is
`\EFI\vanilla\shimx64.efi`; none for a source booted by the fallback
path); the log in
/var/log/bko-holt; and the tail every Linux boot stage ends with.  The
plan refuses an ABRoot dump with `operation.lock` (an upgrade was
running), BIOS boot, ABRoot v1's `/.system` or a layout without thin
provisioning and two roots, no grub.cfg default, a default leading to an
empty root, and `--new-uuids`.

On SteamOS 3 (`boot.steamos`: docs/design/steamos.md) the stage likewise
runs none of 1 to 4 and no chroot: no mkinitcpio, `grub-install`,
`update-grub` or `steamcl-install`.  The ESP (steamcl and the boot records
`SteamOS/conf/A.conf` and `B.conf`), both efi partitions (each slot's
GRUB, grub.cfg and partsets) and both rootfs (their kernels and initramfs
in `/boot`) come back with the restore, every PARTUUID, partition name and
type, btrfs fsid, ext4 UUID and vfat volume ID kept.  The mount stage has
already mounted the eight partitions by partlabel beyond fstab's: the slot
the dump ran from (`boot.steamos.self`, never the boot records) at `/`,
`/var` and `/efi`, the ESP at `/esp`, home at `/home`, and the other slot
at `/var/mnt`, `/var/mnt/var` and `/var/mnt/efi`, each rootfs through
`compress-force=zstd`.  The gate is the restored rootfs's
`etc/steamos-atomupd/manifest.json`.  Then: the atimes; a check script
that the target's GPT matches every partsets file on both efi partitions,
each slot's grub.cfg searches for its own rootfs (fsid or PARTUUID) and
names a kernel and initramfs in that rootfs's `/boot`, steamcl and
`efi/boot/bootx64.efi` are on the ESP, the boot records select the dump's
slot by steamcl's own rule, no factory reset is asked for and the two
rootfs fsids differ (a mismatch fails the stage); the UEFI entries the
dump recorded (steamcl's `\EFI\steamos\steamcl.efi`; none for a source
booted by the fallback path); the log in
`home/.steamos/offload/var/log/bko-holt`, which the restored system binds
at /var/log; and the tail, which sets each rootfs's top-level `ro` back as
the dump recorded it.  The plan refuses dm-verity, a pending factory
reset, dirlock policies, two rootfs of one fsid, a missing role or one
holding another filesystem, a dump taken while an update was written, BIOS
boot, `--new-uuids`, `--fit`, `--fit-largest` and `--new-machine`, and
another used disk unless `--leave-out-disk` names it.

On GNOME OS 51 (`boot.sysupdate`, layout `gnomeos-usr-ab`:
docs/design/gnome-os.md, "What GN4 built") the stage likewise runs none
of 1 to 4 and no chroot: the restored tree has no `/usr` (its two slots
are raw partitions, above) and no fstab.  shim, systemd-boot, the UKIs
with their boot counters, their addons and `loader/` come back with the
ESP.  The mount stage has already mounted, with no fstab, the btrfs root's
top level (`subvol=/`, as the backup has it) from its partition or, when
encrypted, from `/dev/mapper/root`, and the ESP at `/boot`, where the
dump's backup sources have it (gpt-auto's automount), with the dump's FAT
time option; `/usr` is not mounted.  The gate is the restored
`etc/machine-id` (also `status`'s, which skips the fstab check).  Then:
the atimes; `bko-holt gnomeos-check LAYOUT ESP DISK`, which writes
nothing: the restored GPT's slots (PARTUUIDs, names, types) and their
root hashes must be the dump's, every `EFI/Linux/gnomeos_*.efi` profile's
and addon's `usrhash=` a slot's (never the empty slot's), the booted
version's UKI there and booting the booted slot, and shim's and
systemd-boot's sizes the dump's, so a `bootctl install` fails it; the UEFI
entry for `\EFI\org.gnome.os\shimx64.efi` (`efi-dedupe`, `efibootmgr`);
the log in /var/log/bko-holt; and the atimes back.  The plan refuses
`--new-uuids` (usrhash and PARTUUIDs are tied), a layout other than
`gnomeos-usr-ab`, BIOS boot, a slot partition that isn't raw or a
non-empty one without an image, an encrypted root without a kept header
(see "Encryption"), `--reformat`, a backup source other than `/`, the ESP
and the raw partitions, and a `/` that isn't the btrfs top level.  Under
`--fit-largest` only the root grows.  The plan's notes say what the TPM2
seal needs (below) and that bko-holt enrols no Secure Boot keys
(`loader/keys` comes back for systemd-boot's own).

A transactional-update system (openSUSE MicroOS and Aeon; dump's
`boot.transactional`: `/` read-only in fstab, a read-only snapper slot at
`/`, tukit installed; docs/design/aeon.md, "The transactional arm") takes
its own arm before the Fedora and via-shim systemd-boot ones, and likewise
regenerates nothing in a snapshot: no chroot, initramfs, `grub2-mkconfig`,
`grub2-install`, `shim-install`, `sdbootutil` or relabel of the root.  It
checks instead that the restored boot files lead to restored kernels and
subvolumes and name only the filesystems and LUKS containers load made:
GRUB (MicroOS) the ESP's stub, the booted slot's `grub.cfg` and each
`grub-snapshot.cfg`; BLS (Aeon) each entry's kernel and initrd on the ESP
and its `rootflags=subvol=`, an entry for the default slot (its boot
counter, `+LEFT-DONE`, taken off), and the slot's `usr/lib/modules/KVER`
for each `/DIR/KVER/linux-*` kernel.  A mismatch stops the stage.  It
rewrites health-checker's `LAST_WORKING_BTRFS_ID` (GRUB's path; BLS keeps
none) to the restored ID of `LAST_WORKING_SNAPSHOT`, labels the booted
slot's mount points the backup couldn't see, writes the source's BIOS GRUB
back where the disk has one, then the UEFI entries, the log in
/var/log/bko-holt (in `@/var`) and the tail.  A pending update stays
pending, and the plan says which slot the restored machine boots; on BLS
it also says that sdbootutil's default (`LoaderEntryDefault`) is NVRAM's,
not restored, and what a TPM2-sealed LUKS2 root needs after the restore.

#### KDE Linux (systemd-sysupdate, UKIs, etc-mstack)

Detailed in docs/design/kde-linux.md; `load/kdelinux.rs` is the code.

- **Format:** `mkfs.btrfs -O squota` when the source had the `simple_quota`
  feature. `btrfs_quota` then relies on that alone and never runs a full
  `quota enable`. Subvolumes are made in path order, nested ones included,
  and the snapshots' read-only flags are set once each is made.  The `/etc` layers are
  made in `restore`, the user's own snapshots in `snapshots`.
- **Mount:** the top level (`subvol=/`) at the target, then the ESP at
  `@system/boot`.
- **Gate:** the restored marker is `@system/etc/machine-id` (a file only the
  restore writes), not `etc.mstack.v`, which the format stage creates.
- **Boot stage:** no initramfs, no `bootctl install`, no chroot; the ESP, the
  UKIs, `loader.conf`, the image files and the `/etc` layers come back as
  they were. A check script requires each UKI's image file at the dumped
  size, the booted version's UKI and image, each `etc_V.mstack` with its
  `rw/data`, each `@system/.etc.<epoch>` as a subvolume, the `layer@0`
  symlink and the two EFI loaders. Then NVRAM entries (unless `--no-nvram`),
  the log in `@system/var/log/bko-holt`, and the generic tail.
- **Not restored, said in the plan:** `LoaderConfigTimeout`,
  `LoaderSystemToken` and `LoaderEntryDefault` (the restored machine boots
  the newest version).
- **Refused in v1:** a layout other than RootFSv3 with etc-mstack, a
  `VARIANT_ID` other than `testing`, BIOS, `--new-uuids`, `--fit-largest`,
  an active systemd-homed home, and an image file too big for the target.

### BIOS boot code that isn't written back

Audit B5 (2026-12-19, option 3): each shape below is found from the dump
alone and gets a WARNING note in the plan (text mode's `# Notes (the
plan's):` block, repeated on stderr at the end of a run; `--json`'s
`notes`, code `other`).  Nothing is refused, and no stage writes anything
else because of them; notes aren't in `plan_sha256`.

- A UEFI source whose disk boots by BIOS too (GRUB's core in its BIOS boot
  partition: cloud images, "both firmwares" installs), restored by a boot
  stage that writes no BIOS GRUB to that disk (`bios_core_note`, audit
  cmds2-3): the disk boots by UEFI only; the note gives the
  `grub-install --target=i386-pc` (Fedora's `grub2-install`) to run by
  hand.  The arms that write it (AnduinOS's, the transactional one,
  TrueNAS's) get no note; a BIOS boot partition with no core in the dump
  gets none either (`grub_core_partition_devices`' plain note, where those
  arms call it).
- A BIOS source whose MBR holds boot code that isn't GRUB's (syslinux's
  mbr.bin, install-mbr, a Windows MBR) and starts GRUB installed to a
  partition (`partition_grub_note`, audit r2fields-8): the restored MBR
  has no code; the note says how to put a generic MBR or GRUB back, and
  that the boot stage's `grub-install` to the partition has no `--force`.
- A hybrid MBR (`hybrid_mbr_note`, audit fit-1 and cmds-4): see
  `partition`.
- A Puppy that booted by BIOS (load/puppy.rs, `puppy_bios_note`, audit
  niche-2): only Puppy's UEFI boot is restored and no NVRAM entry is made;
  the note gives the `efibootmgr` line to make one by hand.

dump warns of the last three (report.rs, `warn_boot_code`); the first
depends on which boot arm load picks, so only the plan says it.

### UEFI boot entries

On the same machine with the original partition GUIDs, the firmware's old
entries (`boot.efi.entries`) already point at the right partition and file,
and keep working.  So `boot` changes NVRAM as little as it can:

1. For each recorded entry whose partition GUID belongs to a restored
   partition: if an entry with the same description, partition GUID and file
   still exists, leave it; if not, create it (`efibootmgr --create` with the
   recorded description, disk, partition and file, and its optional data:
   UCS-2 text as `--unicode`, anything else by `--append-binary-args`).
   Optional data that the dump doesn't hold whole (a wrong digit in it, a
   `load_option_hex` that lost or gained digits, or none at all) isn't
   guessed at: the entry is made without it, and a note says so.  A wrong
   digit before it does no harm.
2. Restore the recorded `BootOrder` for these entries, keeping every other
   entry where the firmware has it.
3. Never delete or change entries that don't point at a restored partition:
   another operating system's (the stale "Windows Boot Manager" on Chopin,
   say), the firmware's own (USB, network), or the rescue stick's.

`grub-install` and `bootctl install` would create entries of their own;
`boot` runs them with `--no-nvram` / `--no-variables` and does the above
instead, so the result doesn't depend on their habits.  With `--no-nvram`,
step 1 to 3 are skipped (and `--removable` is the way such a machine finds
its loader).

### `close`

Unmounts the target tree, exports the pools (setting `cachefile` back to its
recorded value first), deactivates the VGs, closes the LUKS containers, and
stops the md arrays.  The disks are then ready for a reboot into the
restored system.

`close` takes what is already closed as closed, so it can run again, and
after a stop or a failure in an earlier stage (bko-rescue's Start again runs
`--only close` first): with nothing mounted at the target itself it runs
`bko-holt umount-tree` there instead of `umount --recursive` (umount-tree
first follows the links and `..` on the target's path, which mountinfo has
without them; until 2026-12-30 it found nothing mounted there), and each
closer asks first whether its pool is imported (`zpool list`), its mapping
open (`cryptsetup status`), its group there (`vgs`) or its array's node
there, and says so and goes on when it isn't.  What is there and won't let
go (a busy tree, a pool still in use) fails the stage as before.  A pool
assemble made and left imported is load's own, as a mount under the target
is: `--only partition --erase` refuses its disk until `--only close` has
exported it, and a failed assemble's hint says so.  So is what a killed run
left mounted in `RUN_DIR` (a btrfs top level, the keystore), which close
unmounts first.  Close's read-back
wants everything made as well as nothing open; when format's row was not
done as close began (a stop before format), close that leaves nothing open
ends 0 with a note naming `--only partition --erase`, while a "not made"
after a format that read done, or after a copy began (`restore.started`),
is still close's failure; status then names partition next, not
assemble (after a stop marked unfinished, or after an assemble that ended
when its md, LUKS, LVM or ZFS labels are on the targets' raw devices and
no copy began: audit review P-3 and its residual).
Four things on a partition or a whole disk are not "not made", as load makes
nothing of them and the plan's note says so (`Built::left_blank`, 2027-01-01):
a LUKS container that was closed at the dump, a member of an md array that
wasn't running then, an old member of one that ran without it, and an LVM PV
of no volume group in the dump.  Close's row then reads done and says which
isn't there and why ("/dev/vdb2 has no LUKS container: ..."), and `close`
ends 0 and prints the same, also in its log.  Anything else that isn't there
is a failure, named after "not made:", but for a member that its md array can
do without (2027-01-02, `mdlacks.rs` `runs_without`).  Close then reads done
and ends 0, and names each such member, says with how many of its devices the
array runs, whether the next disk failure would lose it, and how to put the
member back (`mdadm --add`).  If close fails for another reason, its line names
them too, last.

- **What is looked at:** only whether a device still has the array's
  superblock (its UUID).  A member that the kernel put out of the array during
  the restore, after a write error say, still has it, so close reads done and
  doesn't name it; nor one that is behind the others.  The open stage leaves
  out and names one that is behind.  `cat /proc/mdstat` shows a member that was
  put out with `(F)`, but only while the array runs on: after a restart it isn't
  in the array, and isn't listed by name.  `mdadm --detail` on the restored
  system then shows only that the array is degraded, with `removed` in that
  place.
- **What counts are the array's places** (`raid_disks` of them), not its
  members.  RAID 1 can do without all but one of them, RAID 4 and 5 without
  one, RAID 6 without two; RAID 0 and linear need all.  If too few are left,
  close fails.
- **RAID 10** depends on which places are left.  The layout's number in the dump
  says how many near and far copies there are, and the array runs while each of
  the sets of places that hold the same has one left (the kernel's own rule,
  `_enough` in raid10.c).  So one of four with two near copies, that lacked
  place 0 at the dump, runs without place 2 or 3, and not without place 1; a
  whole one runs without 0 and 2.  Where the number can't be read, or is one
  that mdadm doesn't make, it can do without one of those it had at the dump.
- **A place that was empty at the dump,** as the array was degraded, counts as
  one that isn't left, but isn't named: RAID 5 that had two of its three members
  fails without one of those two.  Until 2027-01-02 it read done.
- **A spare or a write journal has no place.**  So any number of them may be
  missing, with a member or without one (until 2027-01-02 they counted too, and
  RAID 5 without a member and its spare failed).  A mirror without both of its
  members fails, also if its spare is there, unless the spare's own superblock
  says that md has put it in a place since and rebuilt it there.
- **A spare that is still there** takes the empty place by itself, as md rebuilds
  onto it once the array runs and can be written to.  The text of a missing member
  says so, before how to put that member back.
- **A missing spare** is named as one.  So is a missing write journal, and close
  ends 0 there as before, but the array may not start by itself without it, or
  only read-only; its text has the commands that give it a journal again.
  Where a member or a spare is missing too, its text says that the journal goes
  back first: without one the array takes no other device.
- **Two members with the same place:** the dump was made while `mdadm
  --replace` ran.  Load makes the array with the later one, so nothing is
  missing without the other, and nothing is said of it.
- **Names:** the text has the array's md name and UUID beside the kernel's name
  for it at the dump, as `md127` may be another array on the restored system.
  The command to put a member or a spare back is `mdadm "$(readlink -f
  /dev/disk/by-id/md-uuid-UUID)" --add DEVICE`.  mdadm's udev rule makes that
  link for an array that runs.  The shell follows it to `/dev/mdN`, as mdadm
  4.4 refuses the link itself ("cannot be set as devname.  Reason: Too long or
  empty"): but for the kernel's own names it takes only `/dev/md/NAME`,
  `/dev/md_NAME` or `NAME`, with a NAME of at most 32 characters from
  `A-Za-z0-9.-_`.  If the link isn't there, mdadm ends with an error and
  changes nothing.
- Under `--json` each such text is also a `warning` event of close, after its
  last command: bko-rescue shows it on its last screen, or behind
  < Warnings >.

A volume group that `--leave-out-vg` left out is said there too, with its
volumes, where they were mounted and what the backup has of them.
Close's other steps ask first too: each md member's `bko-holt
md-lbs` runs only when `mdadm --examine` finds a superblock on it (a member
of an array assemble never made has none, and is skipped, said, 0), and an
LV's ACTIVATION_SKIP or read-only flag is set only when `lvs` finds the LV
(skipped, said, when its group is closed or it was never made); where
they find it, a failure still fails close.

`close` runs only when asked: `--through close` (the normal full run) or
`--only close`.  `--through boot` stops after `boot` and leaves everything
open, so an administrator can look around the restored tree or chroot into
it first.

Skipping `close` is mostly harmless (md, LVM and LUKS survive an unclean
stop), except for ZFS: a pool the stick imported and didn't export is
marked as in use by the stick's host ID.  The restored system's initramfs
then refuses to import it without `-f`, and the first boot stops at an
initramfs prompt.  So whenever a pool is still imported, the end of `boot`
and every `status` say so plainly ("rpool is still imported: run `--only
close` before rebooting, or the restored system won't import it").  That
warning can't be turned off.  load never reboots anything itself.

## Logs

Each stage logs every command it ran, with its output and exit status, and
every check and its result.  Logs name devices, identifiers and paths, never
keys or passphrases.  They go to:

1. `/run/bko-holt/` while the stages run, since `partition`, `assemble`
   and `format` run before there is any target filesystem to write to;
2. the restored system's `/var/log/bko-holt/`, copied there once `mount`
   has mounted it and again after each later stage, so the machine keeps the
   record of how it was rebuilt;
3. on the rescue stick, the restore log on its config partition
   (`restore-logs/` in `stick-config.md`), the only storage that survives a
   reboot when a rebuild fails before the target is mounted.

## Command line

```
bko-holt load LAYOUT.json [--through STAGE | --only STAGE] [--commit]
            [--map SRC=DST]... [--erase DEV]... [--fit-largest PCT]
            [--fit SRC=PCT|SRC=fill|SRC=fill-lv]...
            [--target DIR] [--new-uuids] [--key-file NAME=FILE]...
            [--accept-empty VG/LV]... [--accept-luks-defaults DEV]...
            [--no-inactive-bes]
            [--no-nvram] [--removable]
            [--leave-out-disk SRC]... [--leave-out-vg NAME|UUID]...
            [--only-disk DISK]... [--exclude-disk DISK]...
            [--repo REPO [--password-file FILE] [--snapshot ID]
             [--archiver PROGRAM]]
```

- With neither `--through` nor `--only`, it runs `plan`.  A whole restore is
  `--through close` with `--repo`.  By hand, it's `--through mount`, the
  archiver run by the administrator into the target tree, then `--only boot`
  and `--only close`.  A run that includes `restore` without `--repo` is
  refused (exit 2).
- `--through STAGE` runs every stage up to and including STAGE, skipping
  those already done.  `--only STAGE` runs just that stage; `open` runs
  only that way.
- `--commit` lets the writing stages write.  Without it they print their
  commands.  The plan of a whole restore (`--through close` or `--through
  boot` without `--commit`) ends with exit 0 if nothing is wrong with it, with
  `--json` and without.  At `boot` it says what it can't know yet: the
  system's files aren't back, so what the commands will find in them isn't
  known, and the real run stops there if they are missing.  Until 2027-01-01
  text mode ended there with exit 1.  Two things are as before: a plan that is
  refused ends with exit 4, and `--only boot` in text mode needs the files,
  also without `--commit`, as nothing in that run restores them.
- `--map SRC=DST` maps a source disk (its kernel name in the JSON, e.g. `vda`)
  to a target disk (`/dev/nvme0n1`, or a `/dev/disk/by-id` link).  A path
  that leads to no device is no disk, even if its last part is a disk's
  name (`/mnt/backups/sda`).
- `--erase DEV` allows a target disk that isn't blank to be wiped.  It names
  the whole disk, once per disk, in any form `--map` takes (`/dev/sdb`,
  `sdb`, or a `/dev/disk/by-id` link).  There's no "erase everything" flag.
- `--fit-largest PCT`: a target disk a little smaller or bigger than its
  source may be used, by contracting or expanding each disk's largest
  partition by at most PCT percent (1 to 50).  Linux layouts only; `plan`
  prints what it changed (see "Fitting a disk of another size").
- `--fit SRC=PCT` and `--fit SRC=fill` (2026-12-07, RT10n): the same fit
  for one source disk SRC, by at most PCT percent (1 to 99), or `fill`: no
  cap, so the largest partition takes all a bigger disk's room, or shrinks
  as far as the data lets it.  Once per disk; a disk's own `--fit` wins over
  `--fit-largest`.  An SRC that isn't a disk of the layout is refused, and so
  is `--fit` with `--reformat`; an SRC of the layout with no target here
  gets a note that nothing is fitted for it.
- `--fit SRC=fill-lv` (2026-12-10, holt-json.md's open question 37): fill's
  partition geometry on a bigger disk whose largest partition holds LVM (on
  it, or inside LUKS on it), the physical volume's new extents all going to
  one logical volume, the root's (else the largest), and its filesystem
  growing with it.  It only grows, and is refused where no LV can grow (a
  smaller disk, no LVM, a thin root, a filesystem that didn't fill its LV
  or already is the most its mkfs makes):
  holt-json.md's "Fill that grows one LV too".
- `--target DIR`: where `mount` builds the tree, default `/mnt/bko-target`.
- `--new-uuids`: give every layer new identifiers, and have `boot` rewrite
  everything that names them.  Off by default.
- `--key-file NAME=FILE`: a LUKS container's (by its crypttab name) or a ZFS
  encryption root's (by dataset) key or passphrase from a file, instead of a
  prompt.
- `--accept-empty VG/LV`: an LV whose content the dump couldn't read
  (inactive then, and not activated for the dump), or a raw volume whose image
  the backup hasn't (2026-12-22), comes back empty rather
  than being a problem; `plan` says as what (see `assemble`).  Not a raw
  volume that load makes something on (a LUKS container, LVM, md, ZFS, a
  btrfs over other devices too): that is refused with it or without, and the
  source must be dumped and backed up again (qubes.md).  One name each
  time; one that answers for nothing is a problem.  Also what no backup has
  and a target holds now (`only_copy`; only-copy-rule.md): `DEV`, a partition,
  disk, array or LV by its name in the layout (`sda3`); a ZFS pool, one of its
  devices, or a volume or dataset of it (with all below it); a partition,
  array or container with content that only udev has a name for, which is
  erased, with nothing made there; and a target that isn't blank (`/dev/vdb`),
  for what bko-backup left out.  Also a boot area the
  dump has no copy of (2026-12-22, `boot_area_missing`; load/bootarea.rs):
  a partition, or the whole source disk for boot code in none; the restore
  goes on without it, and `plan` says what is left to do.  A disk that
  `dump --disk` was given by a link has the rest of that path in its name
  and its partitions' (`disk/by-id/ata-X1`), and is named so here.
- `--accept-luks-defaults DEV` (the user's decision, 2026-12-22): a LUKS2
  container whose header metadata the dump couldn't read (`json_error` in
  its content) is made with cryptsetup's defaults rather than being a
  problem (`luks_unread`); `plan` says what isn't kept.  DEV is its name in
  the layout (`sda3`), or `VG/LV`; one each time, and a name that isn't
  such a container is a problem.  Its data offset is the device's size less
  the opened container's, its sector size the opened container's logical
  one (load/luksunread.rs `geometry`; the same as recorded for every LUKS2
  container of the corpus), so what was in it fits; where the dump doesn't
  show them (not exactly one LUKS2 mapping on it, dm-integrity between,
  no room for a header) the problem stays, with the flag too.  A kept
  header is written back without it: its metadata is read from the kept
  file, the copy whose checksum is right, never worked out from sizes,
  since what is cleared before a kept header goes on (`kept_wipe`) depends
  on it.  Where neither copy can be read, that is `luks_unread` too, and
  the flag makes the container anew, the kept header not written back;
  not for a container Ubuntu Core or GNOME OS seals (its encrypted
  partitions, its root), whose TPM and recovery keys open only the source's
  volume key: there the problem stays (another container on such a system,
  a data disk's, is as anywhere else).  Where GRUB reads /boot from
  a container made so, its passphrase's keyslot is PBKDF2 (GRUB before 2.14
  opens no argon2id one).
  Each stage needs the same.
- `--leave-out-vg NAME|UUID` (the user, 2027-01-01; load/leftvg.rs): for a
  volume group that LVM can't make or activate ("assemble" above), when the
  source is gone and nobody can put the group right there.  The refusal stays
  the default and names this option.
  - **What is made:** nothing of the group, nor of what was on its volumes
    alone (a container, an array, another group).  The partition, array or
    container that it was on is made and left blank.  Everything else is
    restored as without the option.
  - **What is said:** the plan names the group, its volumes and where they
    were mounted, and says what the backup has of them.  Close says it again.
    A restore that made the rest ends with exit 0; anything else missing is
    still a failure.
  - **Files that the backup has** of a filesystem there go into the filesystem
    above, as with `--leave-out-disk`.  That one needs the room: load doesn't
    check it, and the plan says how much they took on the source, if the dump
    has the figure.  An image of a volume stays in the backup.
  - **The start of the restored system:** the boot stage adds `nofail` to the
    group's lines in /etc/fstab (swap too, and bind mounts of something in
    there) and /etc/crypttab, with `bko-holt rewrite --nofail`.  Without that
    the system would stop at its first start.  `--leave-out-disk` only tells
    the user to do it.  No other line changes, and none that has `nofail`,
    `noauto` or `x-systemd.automount`.  A line with an identifier that the dump
    has on no device gets it too, if the dump couldn't look into a volume of
    the group: it may be there.  What something else mounted (a mount unit, a
    script) stays as it is, and the plan says so.  With `resume=` on the
    kernel's command line for swap in the group, each start may wait for it
    for a while; the plan says so.
  - **Refused, with the reason:** for a group that load can make; where the
    system's own /, /usr, /boot, /var, /etc or the like is on the group, or may
    be, or what the initramfs mounts; where the kernel's command line names the
    group; where something that is restored is partly on it (an array, a btrfs,
    another group, an XFS's log), or an imported ZFS pool is on it at all; and
    where the group has such a line but load can't edit the file (NixOS and
    Guix System make it anew; KDE Linux, SteamOS and the others with a boot
    stage of their own).
  - **Two groups of one name:** give the UUID.  Only that one is left out, and
    the other is made.
  - **A virtual machine's own group,** inside a raw volume, comes back with the
    volume's image.  It can't be left out, and doesn't count as another group of
    that name (2027-01-02).
  - **An only copy:** a target that this run wipes may hold the group right
    now.  If the backup has nothing of one of its volumes, that is refused
    until `--accept-empty` names the group's device (`only_copy`,
    only-copy-rule.md).
  - Each stage needs the same: all of them, and `status`, then work from one
    layout without the group, so also after a reboot and in a run again after
    a stop.
  - bko-rescue (Linux, BSD, illumos and Haiku sticks alike) and the Linux
    stick's bko-stick-restore offer it (the user, 2027-01-01; it comes with the
    next images).  They ask only when the refusal has a way in its JSON
    (`leave_out_vg`, holt-json.md, "Plan problems"), with load's reason and
    its list of what is missing.  No is the default.  The yes answers nothing
    else: an only copy and the erase are asked about on their own.
- `--leave-out-disk SRC`: a backup that is the system's own tree only:
  SteamOS (steamos.md), and since 2026-12-15 (audit r2bugreport-1, -2;
  load/unbacked.rs) KDE Linux, Tiny Hat, Puppy, EasyOS and Ubuntu Core,
  and since 2026-12-23 ZimaOS.
  The source disk SRC, which holds none of the tree and so is not in the
  backup (an SD card, a data disk), gets no target and isn't made; a target
  that is that disk is refused.  A ZFS pool on it goes with it, if the
  whole pool is on left-out disks (2026-12-28); not one that was imported
  with a device that the dump doesn't have, or that a kept disk has an old
  part of (a detached half's labels).  Without the
  flag such a disk is a plan problem, which names it.  So is, since 2026-12-24, one that the backup has a
  raw volume's image of (an LV that is a virtual machine's disk) but not the
  files that were mounted beside it, or (2026-12-25) of a ZFS pool that was
  imported there; left out, that image isn't written
  either.  Where nothing was mounted or imported there, the disk is made, and
  what is on another LV of it (a filesystem mounted nowhere, a LUKS container
  that was closed, a member of an md array that wasn't running), or on a
  partition of an md array there that nothing had mounted, is refused
  only in a restore in place, until `--accept-empty` names it or
  `--leave-out-disk` the disk (`only_copy`; the user, 2026-12-28); bko-rescue
  and bko-stick-restore offer both.  The rule behind these, for every kind of
  device, for a ZFS pool's volumes and unmounted datasets, and for what only
  udev has a name for (BitLocker, ReiserFS), is in only-copy-rule.md.  So a disk
  with raw volumes alone may be left out too.  Such a pool whose disk can't be left out, as it is on the system's
  own disk, wholly or with one device, is refused until `--accept-empty`
  names one of its devices.  SRC is the layout's name for it (`sdb`, or
  `disk/by-id/ata-X` where `dump --disk` was given a link).  Each stage
  needs the same.  Any other system's (2026-12-22, load/unmakeable.rs): a
  disk whose partition table load can't make and that the system doesn't
  need; what the backup has of it goes into the filesystem above.  On NixOS
  and Guix System the initrd mounts some places by what was built into it:
  those whose fstab line has `x-initrd.mount` (NixOS's /nix/store, /var/lib,
  /var/lib/nixos and /var/log) and the store.  A disk with one can be left
  out all the same (2026-12-30), for the files are all restored and the old
  disk may be there still; the dump's warning, the plan's problem and the
  note say that without it the system won't start by itself until its
  configuration is changed (with the old disk attached it may: the store
  there can lack the backup's generation), and how (from an installer, with
  /boot and the ESP mounted too; NixOS: `nixos-enter` and
  `nixos-rebuild boot`; Guix: `chroot` and `guix system reconfigure`), as
  fstab, which the note else says to edit, is made anew there.  A path of
  the system on a device that the dump has on no disk may be on any of them,
  so none is left out then: FreeBSD's `/dev/ufs/usr`, in a slice's bsdlabel,
  or an image file's device, as the file may be there.  Not so FUSE, a CD
  drive, a memory disk, or a disk that wasn't attached, by its plain name
  (`/dev/da5p1`).
- `--only-disk DISK` and `--exclude-disk DISK` (2026-12-05) name disks
  attached here, unlike `--leave-out-disk`, which names one in the layout:
  `--only-disk` the disks load may use, `--exclude-disk` one to leave alone
  (the rescue stick, a backup drive).  Every other disk `--only-disk`
  doesn't name, and every one `--exclude-disk` names, is a bystander: never
  a target, even when its WWID or serial is a source disk's, and never
  written; a `--map` to one or an `--erase` of one is a problem
  (`target_bystander`, `erase_bystander`), and so is a layout whose making
  would touch one where load's commands can't be kept off it
  (`bystander_touched`: a Proxmox ESP's volume ID on one, or, as for any
  disk that is no target, a node the layout makes already there on one;
  "Safety", 3).  DISK is a kernel name, a /dev path, a
  /dev/disk/by-* link or the disk's serial; a partition, no such disk, a
  serial of none or of two, or one disk in both lists is refused (exit 2).
  A path the kernel hides under an NVMe disk (nvme0c0n1 under nvme0n1) is
  no disk here, with or without the flags: never a target, not by --map
  either.
  `plan` and `status` list the bystanders.  `dump` takes both flags too.
  Each stage needs the same.  bko-rescue passes `--only-disk` for each
  disk confirmed on Review, from Review's plan on (holt-json.md's open
  question 48, approved 2026-12-09 by the user), as bko-stick-restore
  does per target.
- `--no-inactive-bes` (illumos layouts only; at every stage): the boot
  environments that weren't booted come back empty, not as full copies, and
  the booted one is the bootfs (openindiana.md, FO3).
- `--repo REPO`: the repository `restore` restores from (rustic-bko's
  `--repository`), with `--password-file FILE` (else rustic-bko asks),
  `--snapshot ID` (default `latest`) and `--archiver PROGRAM` (default
  `rustic-bko`).  `restore` runs `ARCHIVER --repository REPO restore
  --numeric-id --target-metadata SNAPSHOT TARGET`, BackOtter's restore
  flags (`--target-metadata`: the target's root gets the snapshot's root's
  metadata even when a run before filled it, as Go on after a reboot
  finds it), and `plan` checks that `ARCHIVER --version` says it's
  BackOtter's.
- `--no-nvram`: `boot` writes no UEFI variables (QEMU guests without
  persistent variables).  `--removable` also installs to the removable-media
  path `EFI/BOOT/BOOTX64.EFI`.

Exit status: 0 done, 1 a stage failed, 2 bad arguments, 3 the layout isn't
one load supports, 4 `plan` found problems (nothing written), or in text
mode `format` or `restore` was refused as its turn came, after the stages
before it had run, 7 the live system is restored, but some of its btrfs
snapshots aren't (holt-json.md, "Exit statuses"; a script that gets it before `close`
goes on to `--through close`).

## Safety

The tool erases disks.  So:

1. Dry run by default.  Nothing is written without `--commit`.
2. A disk that isn't blank is only wiped when named with `--erase` (blank
   means no partition table, no signature in its first and last MiB, no
   holders, and no read error there: a disk that can't be read may be the
   failing one with the only copy of the files).  Naming it on the command
   line is the confirmation; load doesn't ask again.
3. These are refused even with `--erase`:
   - the disk the stick booted from (found the way `stick-config.md`'s
     "Finding the config at boot" finds it);
   - any disk with a mounted partition or active swap, unless load made
     those itself in an earlier stage of this layout (mounted under
     `--target`, or at its own places in `RUN_DIR` by a run that was killed);
   - any disk holding the running system's `/`;
   - any disk whose holders (below) can't all be let go of.
   The plan is refused, for every stage, while a node the layout makes
   (`/dev/md/NAME`, an inactive array's too, `/dev/mapper/NAME`, an LV, a
   pool by its name here) is there and isn't wholly on the targets: an
   older restore's container left open on another disk, the old disk's array
   that a rescue system started, an array with one member on a target
   (`bystander_touched`; QA 3).  It isn't what `assemble` makes, and the
   stages would write to it, mount it and close it.  The problem names the
   node, its disk and the commands that close it.
   And the plan is refused when a volume group with a name or UUID the
   layout's has, or a PV with one of its PVs' UUIDs, is on a disk that
   isn't a target (most often the source's own disk, still attached):
   load's own commands wouldn't see it, but the restored system's tools in
   `boot` (its initramfs generator; GRUB, which finds LVs by UUID) and its
   first boot would find it twice.  LVM has no in-core name to give the
   layout's for a while, as ZFS has (a pool of the layout's name imported
   here is imported as NAME_bko).  The way out is to disconnect that disk,
   or `vgimportclone` its group (a new name and new UUIDs; `vgrename`
   keeps the UUIDs).
4. Holders, with `--erase` only.  A disk whose partitions (or itself) are
   held in sysfs (LVM, LUKS/dm-crypt, md, other device-mapper) or are vdevs
   of an imported ZFS pool, none of which load made in an earlier stage of
   this layout, is refused without `--erase` ("give --erase DISK to let go
   of what holds it").  A rescue system's udev starts these at boot: LVM
   autoactivates an old volume group, md assembles an old array
   (BackShot2's leftovers set, L3 and L6; backshot2.md).  With `--erase`
   the partition stage lets go of them first, from the top of each stack
   down, then wipes the disk as before.
   A target that carries this layout's own identifiers (its partition
   table's, as the source's own disk does on a bare-metal restore, or only
   the layout's filesystem and container UUIDs) goes the same way, with the
   same refusals, mounted partitions and swap included, when the partition
   stage will run.  The stage runs under `--only partition`, and under
   `--through` (and the plan) unless status shows it done on every target.
   Done is each table the source's, every partition at its sectors and
   every GPT name set after the script in place (the check `--through`
   skips it by), and, on a disk named with `--erase`, a record that this
   rescue session's partition stage wrote that table:
   `RUN_DIR/partitioned/DISK` (`/run/bko-holt` on Linux), which the stage
   writes once its commands have run (and removes before they start),
   naming the layout (host and dump time), the source disk, the target and
   the table and partitions written.  A partition made there since the dump
   doesn't change that, but Haiku numbers it too, and on NetBSD it may have
   the wedge name of one of the layout's.  So on Haiku, and on a NetBSD GPT,
   a run of any stage after partition but close that leaves the table as it is is
   refused unless that table is the layout's, entry for entry, with none that
   Haiku skips and with NetBSD's wedges where the entries are (target.rs
   `kept_table_problems`).  A source disk with no table (its
   content on the whole disk) has no table to check, but its target is
   wiped and zeroed by the partition stage too: named with `--erase`, it
   counts (in status, as one of the disks the stage is done on or not) only
   by its record, which says the disk was wiped.  The target is named by
   what sysfs says of it, which holds while the disk stays attached: its
   kernel name, its size, and its serial and WWID: its driver's
   (`device/serial`, `device/wwid`), else the block device's own
   (`/sys/block/NAME/serial`, a virtio disk's; `/sys/block/NAME/wwid`, an
   NVMe namespace's), empty when there are none; not by
   udev's `ID_SERIAL_SHORT` or `ID_WWN`, which change with udev's database
   and would make a rerun wipe a disk load had restored.  The source's own
   disk as found has the source's table (or, with no table, the source's
   filesystem) too, the usual case on a bare-metal restore, but no record,
   so with `--erase` the stage runs on it: what the old system has there
   (an active volume group, an LV mounted elsewhere) is let go of or
   refused, and the disk is wiped as asked; the plan says so ("the
   partition stage runs: --erase and no record that load wrote this table",
   or "wiped this disk"), and status shows the stage not done (or partly,
   for some of the disks).  A rerun after the stage, in the same session,
   finds the records, so it lets go of nothing and refuses nothing.  A
   record of a target with neither serial nor WWID names it by kernel
   name and size alone: the erase gate takes it only while that target
   still carries the table the record says (each partition at its
   sectors), or, for a source disk with no table, while it has no table
   and no partitions and holds nothing but that disk's content (its type
   and UUID; a ZFS member's pool by its name) or nothing at all
   (review-today P-8), so another disk of that size that came up under the
   name is refused without `--erase`.  Nor is a record enough where a
   restore may be on the disk ("The marks", above).
   RUN_DIR is a tmpfs: a reboot forgets the records along with the
   session's mounts, imports and activations, so after one the disks count
   as found again and `--erase` starts over; so does a disk that comes back
   under another kernel name.  Once the partition stage runs with
   `--erase`, `--through` skips no stage after it as done (a stage the
   layout needs nothing from is still skipped): before the wipe (and in a
   dry run), status would read the old system's filesystems, `/etc/fstab`
   and `/etc/os-release` as done.  Without `--erase`, a run that would
   wipe such a target with no record, or make something anew on it (the
   partition stage, or assemble's or format's creating commands, runs) is
   refused (`erase_required`, the gate holt-json.md's J19 describes, in
   text mode too since audit mut-1): taken as found, it was wiped whenever
   the partition stage ran.  A run that wipes nothing (later stages, as a
   resume after a reboot runs them) takes it as found, as before, unless
   this session's records (a partition record, `restore.started`) put the
   same source disk on another disk: then the run is still refused,
   naming that disk and `--map SRC=DISK` (without `--map` the mapping takes
   the source's own disk by its identity, and `--only restore` would write
   the backup's older files over the old system in place).  The same
   after a reboot, which clears those records: with no `--map` for the
   source disk, when another attached disk (known by its WWID or serial to
   be another disk) carries that source disk's identifiers, as an earlier
   restore onto it leaves them, the run is refused, naming that disk; give
   `--map SRC=DISK` to go on there, or `--map SRC=OWN` to mean the source's
   own disk in place.  A `--through`
   run that skips partition, format and restore as done on such a disk
   (the source's own disk unchanged, with no `--erase`) still ends 0, but
   with a WARNING that nothing was restored and that `--erase` wipes and
   restores.  Load's
   own is anything in the disk's stack mounted under `--target`, or a pool of the layout's imported there, from an
   earlier partial run, or this layout's btrfs top level or keystore that a
   killed run left mounted in `RUN_DIR`: never let go of; when the partition stage won't
   run, nothing is refused either, and when it will (`--only partition`,
   say), the plan refuses a disk named with `--erase` that has it ("load's
   own is on it ... `--only close` first lets go of it"), rather than
   wipefs failing on it.  Without `--erase` such a target is taken as it
   is when it has a record or the run wipes nothing, and refused
   otherwise.  `plan` works the
   chain out from `/sys/block/*/holders` and `slaves`, the mount table, the swaps, the PVs
   and `zpool status`, and prints each step; nothing runs without
   `--commit`.  The whole plan is refused, naming the device and the other
   disk, if any device in the chain (every LV of a volume group in it, too):
   - is mounted or in use as swap (a pool: any of its datasets mounted);
   - is open beyond what's stacked on it (`dmsetup info`'s open count);
   - also sits on a disk that isn't named with `--erase` (a volume group
     with a PV elsewhere, an md array with a member elsewhere, a LUKS
     mapping on an LV of such a group, a pool with a vdev elsewhere).
   The stick and the backup drive are never reached: neither is ever a
   target named with `--erase` (the stick is refused as a target, a local
   backup drive is mounted while load restores from it), and no step
   touches a device that sits on any other disk.  The steps, the commands load's own close stage runs
   for what it makes (plain, so the plan reads as typed), after a `udevadm
   settle`:
   `zpool export POOL`; `cryptsetup close NAME`; `vgchange --devicesfile ""
   --devices PVS --activate n VG` (LVM seeing that group's PVs only, so a
   same-named group elsewhere is never the one stopped); `mdadm --stop
   /dev/mdN`; `dmsetup remove NAME` (other device-mapper).  Then `udevadm
   settle`, and the partition stage as before: `wipefs --all`, whose O_EXCL
   open fails on a disk anything still holds, so if a step didn't take, or
   something started it again, nothing is written.  Each command refuses a
   device in use, and the stage stops there.
   Autoactivation racing back: the old PV label (sector 1 of the old
   partition) survives the release; nothing in it is erased.  `wipefs
   --all` on the disk erases the old table and re-reads it, so the old
   partitions leave the kernel and udev has no device that starts at the
   label.  After that, LVM (and blkid) look for a label only in a device's
   first four sectors.  A new partition that starts where an old PV did
   would show it again, but the partition stage zeroes each new partition's
   first 4 MiB, and the disk's own, through the disk before sfdisk writes
   the table (8b7e177); anywhere else the old label is inside a new
   partition, not at its start, and is never seen (a loop device on Chopin,
   2026-11-13: `blkid -p` found LVM2_member on a new partition at the old
   PV's start without the zeroing, nothing with it, and nothing on one
   starting 1 MiB before).  The same holds for md 1.1/1.2 and LUKS headers
   at a partition's start; md 0.90/1.0 superblocks at an old partition's
   end are seen only by a new partition ending there, whose last 1 MiB is
   zeroed too.
5. A target disk smaller than its source is refused unless `--fit-largest
   PCT` or `--fit SRC=PCT|fill` says by how much the layout may be fitted to it (see "Fitting a disk
   of another size"); one with another logical sector size is always refused.
6. `boot` refuses to run on a target root that doesn't hold the restored
   system (see `boot`).
7. Each stage reads the disks back before doing anything (see "Stages check
   the disks, not just a state file").

In QEMU guests the same rules hold.  Test harnesses pass `--map` and
`--erase` for the guest's blank disks like anyone else.

## Mapping disks

Version 1 needs the same number of disks as the source, each at least as big
(or within a fit of it), with the same logical sector size.

A source disk maps to a target disk:

1. by `--map`, when given; otherwise
2. by identity: the same WWID, or the same serial and model.  That's a
   restore onto the same machine, or onto its disks moved to another.

Anything left unmapped is an error that lists the source disks (name, size,
model, serial) and the candidate target disks.  load never guesses by size
or order: two same-size disks swapped would put the wrong data on each.

QEMU guests' disks have QEMU's serials, so test restores always use `--map`.

A bigger target keeps the source's partitions where they were and leaves the
rest unused.  For GPT that means a new backup header at the new disk's end,
and the last usable LBA moved by the growth: the source's tail (the sectors
from its last usable LBA to its backup header: FreeBSD's 4 KiB-aligned end,
illumos' 16 KiB entry reserve) is kept, never less than the backup's
entries and header (`writetable::gpt_last_kept`; user, 2026-12-21).  For
MBR nothing changes.  `--fit-largest PCT` or `--fit
SRC=PCT|fill` will grow the largest partition into that space instead; growing a pool, an md array or
anything else is version 2's job.

## Fitting a disk of another size

`--fit-largest PCT` (an integer 1 to 50, with an optional `%`) lets a target
disk a little smaller or bigger than its source be used: per disk, the
largest partition contracts or expands by at most PCT percent of its own
size, and everything else keeps the size it had.  The motivating case is a
replacement disk a gigabyte smaller than the one that died: `/boot` 300 MB,
swap 16 GB, `/` the rest.

`--fit SRC=PCT` (1 to 99) is the same for one source disk, and `--fit
SRC=fill` takes off the cap: a bigger disk's room all goes to the largest
partition (still within an MBR's reach), and a smaller disk shrinks it as
far as the data lets it ("Does the data still fit" is then the only limit).
That is what bko-rescue passes (rescue-screens.md).  Each disk takes its own
`--fit` if it has one, else `--fit-largest`'s PCT; the rules below are the
same for all three, with "PCT percent" read as no limit for `fill`.  The
problems and notes name the flag the disk was given.

Nothing is resized in place.  `load` remakes every filesystem with mkfs and
the archiver refills it, so the fit only chooses other numbers before
anything is erased, in one pure function of (the dump, the targets' sizes,
PCT) in `holt/src/load/fit.rs`.  It rewrites the dump `load` works from, once,
where every stage reads it (`target::prepare`), so `partition`, `assemble`,
`format`, `mount`, `boot`, `close` and `status` all see the same table.

Without the flag nothing changes at all: the same commands, the same output,
except that the "target is smaller" problem now names the flag.

- **Scope.** Linux-family layouts, the ones whose table goes on with an
  `sfdisk` script.  A BSD, illumos or Haiku layout (`other/`, whose table
  `bko-holt write-table` writes itself) is still refused a smaller target,
  and a bigger one is left as it is, with a note.
- **Which partition.** Per disk, independently: the largest by sectors, which
  an MBR's extended container never is.  An exact tie is refused, naming
  them.  Nothing else on the disk is resized: `/boot`, the ESP, swap and
  every UUID, GUID, label and attribute keep their values.
- **Shrinking.** If the last partition already ends inside the new disk, no
  partition changes at all (only the source's own slack was lost), and a note
  says so.  Otherwise the overrun is rounded up to a whole MiB; that much is
  refused if it's more than PCT percent of the largest partition.  The
  largest keeps its start and loses it from its end; the partitions after it
  move down by as much and keep their sizes, since swap at the end of a disk
  is common.
- **Growing.** The room past the last partition, rounded down to a whole MiB,
  capped at PCT percent of the largest partition, and on an MBR by the last
  sector a partition entry can reach (its start and its sector count are
  both 32-bit, so `sfdisk` refuses a table that goes further).  Whatever is
  left over stays unused, with a note.
- **What the largest partition may hold.** A filesystem among ext2/3/4, XFS,
  btrfs on one device, f2fs, JFS and NILFS2; LUKS with one of those inside;
  or LVM as below, directly or inside LUKS.  Swap, an md member, ZFS, btrfs
  over several devices, bcachefs, anything else, and any layout where the
  largest partition or one that would have to move is an MBR logical or
  extended partition, are refused with the reason.  So is moving a partition
  whose bytes the dump holds to put back where they were (an unmounted ESP, a
  boot area): a BIOS boot partition is not one of those, since `grub-install`
  in the `boot` stage makes it again (where its arm installs GRUB for BIOS).  A FAT that moves is the one other
  thing that knows where it is: its BPB records its partition's first
  sector, which `mkfs.fat` is given as `-h`, so the fit writes the new one
  down, and refuses the move if what's recorded was never the partition's
  own start.
- **Everything the size is pinned to changes with it.** The partition's
  sectors and end, the disk's size, a GPT's last usable and backup LBAs (and
  its protective MBR's own entry), XFS's `size=` and `agsize=`, `mke2fs -E
  resize=` and the ext block count, btrfs, f2fs, JFS and NILFS2 sizes, the
  LUKS payload offset (unchanged, so the plaintext device loses the
  difference) and LVM's `dev_size`, `pe_count` and segments.  A filesystem
  the source left smaller than its container keeps that slack; one that
  filled its container fills it again, up to the most its mkfs makes: f2fs
  16 TiB; an ext 2^32 - 1 blocks without `64bit`, or with a `resize_inode`
  that has no reserved blocks, and without `meta_bg` only as many groups as
  have their descriptors in 3/4 of one (768 GiB with 1 KiB blocks and
  `64bit`, 192 TiB with 4 KiB ones) and beside its inode table (a bigalloc's
  gets smaller as it grows: its inodes stay).  No feature of the source's
  is changed to go past that: a note gives the reason and what stays unused.
  A bigalloc that shrinks keeps its inodes as well, and a group has room for
  32768 at most with 4 KiB blocks, which is what `mkfs.ext4 -O bigalloc`
  gives it: where they need more groups than are left the plan refuses it
  (`ext_size`) and says how big it has to be.
  XFS gets one more rule: a last
  allocation group that would be a stub (under 16 MiB, xfsprogs'
  `XFS_AG_MIN_BYTES`) is left out, because `mkfs.xfs` leaves it out too, and
  the dump has to say what the tool will make.  Where that last group is the
  one `mkfs.xfs` puts the internal log in (group `agcount/2`, so the last of
  two) it has to hold the log as well, or it goes the same way.  JFS sizes its own log from
  the device, so the size written down for it is the fit's arithmetic rather
  than the byte-exact figure `mkfs.jfs` will record (nothing reads it back:
  `mkfs.jfs` takes no size).
- **LVM.** The partition (or the LUKS inside it) is a PV of a volume group
  that lies wholly on that one partition; a VG with more than one PV is
  refused.  Shrinking takes nothing at all where the room the PV already
  leaves past its last extent covers what the disk lost; otherwise it takes
  the group's free extents first, from the highest down, and if they don't
  cover it the largest logical volume gives up the rest from its end, which
  PCT limits as well.  That volume must be linear, hold a
  filesystem the fit resizes, and never be swap or a raw volume; a tie for largest is
  refused.  The extents that go are dropped and the ones above them
  renumbered downwards in order, keeping `pe_start` and the extent size, with
  the segments, `pe_count` and `dev_size` worked out again.  A striped,
  cached, RAID or snapshot volume that would have to change or move is
  refused.  Growing adds extents, which stay free in the group, and no
  logical volume changes, except that a group with thin pools gives them
  all to its largest one.  A thin pool may shrink to the data its source had
  in use and no further (a dump without that figure is refused); its thin
  LVs keep their virtual sizes.  So growing never grows what is mounted
  there: the size verdicts say so (`sizes[].grow.mount_stays`, as for a
  filesystem that didn't fill its device, or that already is the most its
  mkfs makes), and the screens name the
  partition, not `/` (holt-json.md's open question 37).
- **Does the data still fit.** For every filesystem that would shrink, the
  dump's own figures (`storage.mounts`' `size_bytes` and `used_bytes`, but
  not those of a mount that another one hid, which are the other's; else the
  superblock's free blocks) must leave `shrink + max(1 GiB, 5% of what's
  used)` free, at plan time, before anything is erased.  Figures the dump
  doesn't have refuse the shrink.  Working from free space rather than
  capacity accounts for each filesystem's own overhead.
- **Reporting.** `plan` prints a `# Fit` block: each disk's old and new
  geometry, what shrank or grew, what moved, and the data-fit figures.  A
  table an earlier stage wrote with a fit is recognised on the disk
  (`fit::wrote`: the geometry a fit of this layout onto a disk of that size
  comes to, for some PCT from 1 to 99 or for `fill`, and no other, so a partition somebody resized by
  hand is nothing of ours and keeps the rows it always had), so a later
  stage run without the same flag is refused with that reason instead of
  reading the disk as the source's.  `--erase` for that disk clears the
  refusal, since the table is then wiped anyway.  The partition record
  (`target::records`) keeps a `fit FLAG` line for each fitted disk, so the
  refusal names the very flag that wrote it; without that line (a table one
  of the forms writes the same) it names the least `--fit` that gives that
  table, one flag a client can pass back, and the text adds the
  `--fit-largest` that writes the same on this disk: `--fit vda=8, or
  --fit-largest 8 on this disk`.  The fit line is left out when a
  stage compares the record, so a run with the same fit by the other form
  goes on.

## Identity

Restoring the old identifiers is what keeps the restored system's own
configuration valid.  Not every layer allows it:

| Layer | Original kept by | Notes |
|---|---|---|
| GPT disk GUID, partition GUIDs | `sfdisk` script (`label-id`, `uuid=`) | |
| MBR disk signature | `sfdisk` script (`label-id`) | Gives the PARTUUIDs `SIG-NN` back too |
| ext2/3/4 | `mke2fs -U`, `-E hash_seed=` | The hash seed too, so directory indexes match |
| XFS | `mkfs.xfs -m uuid=` | A `meta_uuid` source needs `xfs_admin -U` after mkfs |
| btrfs | `mkfs.btrfs -U`, `--device-uuid` | `--device-uuid` only for single-device filesystems |
| FAT (ESP) | `mkfs.fat -i` (volume ID) | `-a` too where the source's FAT isn't whole clusters (PCLinuxOS's ESP, by dosfstools 3.0.28), so mkfs.fat keeps its FAT and sector counts |
| swap | `mkswap -U -L` | |
| LUKS | `cryptsetup luksFormat --uuid --label --subsystem` | |
| md | `mdadm --create --uuid --name --homehost` | dump's `mdadm_uuid` is already in mdadm's form |
| LVM PV, VG, LV | `pvcreate --uuid --restorefile`, `vgcfgrestore` | Plain `vgcreate`/`lvcreate` can't set UUIDs |
| ZFS pool | `zpool reguid -g GUID` after `zpool create` | In OpenZFS 2.3 and later |
| ZFS vdevs | Can't be kept | They get new GUIDs; only the zpool cache names them, and `boot` regenerates it |

With `--new-uuids`, every layer gets fresh identifiers, and `boot` rewrites
everything that names the old ones:

- `fstab`, `crypttab` and `mdadm.conf`;
- the zpool cache;
- `/etc/initramfs-tools/conf.d/resume`;
- `/etc/kernel/cmdline`, and GRUB's configuration through `update-grub`;
- the initramfs.

The UEFI boot entries are created for the new partition GUIDs.  The old
ones, which now point at no partition, are left alone (load never deletes
an entry) and listed by `status`, for the administrator to remove with
`efibootmgr -b NNNN -B`.

Names (md array names, VG and LV names, pool names, filesystem labels,
partition names) are always kept.

## Feature sets

Never the stick's defaults: every feature on or off as the source had it.

- **ext2/3/4**: `mke2fs -t TYPE -O none,F1,F2,...` from dump's
  `features`, minus the ones that record state rather than design
  (`needs_recovery`, `orphan_present`).  `uninit_bg` (e2fsprogs 1.42's
  default: RHEL 7, Ubuntu 16.04) is named too, except beside
  `metadata_csum`, where mke2fs leaves it off whatever it's asked.  The
  errors behaviour (`tune2fs -e`, in the superblock) goes to `-e` when it's
  remount-ro or panic; continue, mke2fs's own, adds nothing, so those plans
  are as before.  Plus block size (`-b`), inode size
  (`-I`), inode count (`-N`), cluster size (`-C`, with bigalloc, whose `-g`
  and `-E resize=` then count clusters a group), flex group
  size (`-G`), reserved blocks (`-m`/`-r`), casefold encoding (`-E
  encoding=`), and the hash seed and default hash (`-E hash_seed=`, through
  `tune2fs` if mke2fs can't).  `resize2fs` can grow one past the most that
  mke2fs makes with its features ("Fitting a disk of another size"), to
  where its `resize_inode` has no reserved blocks left, say; mke2fs leaves
  `resize_inode` out then, turns `meta_bg` on, or refuses the size.  The plan
  refuses such an ext (`ext_size`), fitted or not, and says what to do on the
  source.
  With `orphan_file`, that file's size too (`-E orphan_file_size=BLOCKS`):
  "The size of ext4's orphan file", below.
- **XFS**: every feature xfsprogs 6.18 can choose is named, `0` or `1`:
  `-m crc=,finobt=,rmapbt=,reflink=,inobtcount=,bigtime=,metadir=`,
  `-i sparse=,nrext64=,exchange=`, `-n ftype=,parent=` and `-l
  lazy-count=`.  exchange and parent matter most: 6.18 turns them on by
  default (by the running kernel), and Rocky 10's XFS, /boot included, has
  neither.  The Debian 13 rescuer's mkfs.xfs 6.13.0 and the Linux image's
  6.18.0 both take all three, off or on (tried 2026-11-14); an xfsprogs
  older than 6.13 would refuse metadir.  Plus block, sector and inode size,
  data size and AG size (AG count without them), stripe unit and width,
  internal or external log, its size, version and stripe unit, directory
  block size, and imaxpct (`-i maxpct=`, dump's `imax_pct`).  A V4 XFS
  (no crc) without projid32bit (RHEL 6's mkfs.xfs made them) gets `-i
  projid32bit=0`: mkfs.xfs turns it on unasked, and the read-back would
  stop the format after the wipe.  ASCII case-insensitive names (the
  version bit asciici, `mkfs.xfs -n version=ci`) get `-n version=ci`;
  plan's kernel check tries them first (below).
- **btrfs**: `mkfs.btrfs -O` with each of the nine features mkfs.btrfs can
  choose, on (`F`) or off (`^F`); `--mixed` if the source had mixed block
  groups; `--csum`; node and sector size; data and metadata profiles from
  `allocation_profiles`.  One that has fewer devices here than it had (a
  mirror with a dead disk) is made on those, a profile that takes more of
  them as dup (metadata) or single (data), and the plan warns with the
  numbers.  One built on a seed device isn't made again: the plan stops, and
  `--accept-empty` puts all its files on its own devices and leaves the
  seed's empty (`load/seeds.rs`; holt-json.md, "A btrfs on seed devices").
- **F2FS**: `mkfs.f2fs -O` with the source's features mkfs.f2fs can set.
  It can't be asked to leave one off (`-O` has no `^`), so a later
  f2fs-tools default would slip through: the read-back is its only guard.
  On a device of over 16 TiB it is given that size, the most it makes
  (`-w 512 DEV 34359738368`): a whole disk, or LUKS or an md array on whole
  disks, may be that big here though the source's wasn't.
- **NILFS2**: every feature `F` or `^F`; block size, blocks per segment,
  reserved percentage.
- **JFS**: nothing to choose (mkfs.jfs makes 4 KiB blocks only).  The
  journal size isn't recorded, so it's mkfs.jfs's; JFS's format hasn't
  changed since jfsutils 1.1.  After jfs_tune sets the UUID, the superblock
  version goes back to the source's 1.
- **bcachefs**: `--version=` the source's version_min (its version without
  one), and its options as recorded.
- **FAT**: FAT size, sector size, cluster size, reserved sectors, FAT count,
  hidden sectors.
- **swap**: page size (`--pagesize`).
- **md, LUKS, LVM, ZFS**: as in `assemble` and "Encryption".

#### The size of ext4's orphan file

An ext4 with the feature `orphan_file` has a file of its own, which nobody
sees, where the kernel lists files that were deleted while still open.  With
more blocks, more processors can write there at once.  None of the user's
files are in it.  The dump has its size as `orphan_file_blocks`, in blocks of
the file system.  What dump and load do (2026-12-27), each with its test:

| Will, or won't | Test |
|---|---|
| dump **will** record the size for every ext4 with `orphan_file` | `probe/ext.rs` `orphan_file_size` |
| dump **won't** stop or warn where it can't read the size: it leaves it out | the same |
| load **will** make the file as big as the source's, however small that is, whenever the dump has the size | `load/commands/tests/ext.rs` `an_ext4s_orphan_file_is_as_big_as_the_sources`; with a real mke2fs, `tests/realtools.rs` `load_makes_an_ext4s_orphan_file_as_big` |
| load **won't** make it bigger than 512 blocks or 8 MiB, the most that every kernel mounts.  Where the source's was bigger, a note in the plan **will** say so | the same two; `a_smaller_orphan_file_than_the_sources_is_said` |
| `--fit` and `--fit-largest` **won't** change the size, though they change the number of blocks (resize2fs doesn't either).  They never change the block size | `a_fitted_ext4_keeps_the_sources_orphan_file` |
| Where the layout doesn't have the size (an older dump, or Mondo's), load **will** ask for 512 blocks (8 MiB at most) if the file system has 2^21 blocks or more, which is 8 GiB with 4096-byte blocks.  The plan **won't** have a note about it, but for the next two rows | `an_orphan_file_of_unknown_size_is_the_usual_one`; `an_orphan_file_of_unknown_size_is_said_where_it_may_differ` |
| With blocks of 32 or 64 KiB, those 8 MiB are 256 or 128 blocks, most likely fewer than the source had: there a note **will** say that the size isn't known | the same two |
| It **will** ask for the same where mke2fs might make one that doesn't mount ("Too big", below; with bigalloc clusters of more than 512 blocks, at any size), and there too a note **will** say that the size isn't known | the same two |
| Anywhere else without the size, load **won't** ask for one: mke2fs chooses, and the command is as it always was | `an_orphan_file_of_unknown_size_is_the_usual_one` |
| `--reformat MOUNT=ext4` **won't** carry a size over, as the file system is a new one.  On 8 GiB or more it **will** ask for 512 blocks, and on less it **won't** ask | `load/reformat.rs` `a_new_ext4_of_8_gib_has_the_usual_orphan_file` |
| format **will** stop if the file reads back with another number of blocks than load asked for.  It **won't** compare where load didn't ask, or where the size can't be read | `load/readback.rs` `ext4` |
| The trial mount before the restore ("Whether this kernel can mount it") **won't** use the size: its image is a small one | `load/kernelfs.rs` `the_trial` |

Why load doesn't leave it to mke2fs.  By itself, mke2fs makes 32 blocks in a
file system of fewer than 2^17 blocks, and from there on:

| mke2fs | under 2^21 blocks | 2^21 blocks and more |
|---|---|---|
| 1.47.0 to 1.47.3 | a 4096th of the blocks, so 32 to 511 | 512 |
| 1.47.4 (the Linux image's) | the blocks divided by the block size | 2, by a mistake in a macro |

- **Too small**: an ext4 of 8 GiB or more with 512 blocks came back with 2.
- **Too big**: with 1024-byte blocks and 513 MiB to 2 GiB, or 2048-byte
  blocks and 2052 MiB to 4 GiB, 1.47.4 makes more than 512 blocks.  Every
  version does with bigalloc clusters of more than 512 blocks.  Linux 6.19 to
  7.3, and older stable kernels that got the same check, refuse to mount that
  ("orphan file too big").
- The first form of the kernel's check (Linux 6.18, and stable kernels that
  got it) refuses more than 8 MiB, which is less than 512 blocks where they
  are over 16 KiB.  Asked for more than 8 MiB, 1.47.4 makes 8 blocks.

There is no note where an older dump's ext4 of 2^21 blocks or more gets 512,
because nothing is wrong there: every mke2fs but 1.47.4 makes 512 at that
size, so most likely the source had them.  A source whose mke2fs was 1.47.4
had 2, and gets 512, which every kernel mounts.  With blocks of 32 or 64 KiB
the source most likely had 512 too, but gets 256 or 128, so there is a note;
so is there with bigalloc clusters of more than 512 blocks, where mke2fs
rounds its own 512 up to a whole cluster.

One rare case is left, by the sources, not tried: a dump without the size, of
an ext4 with blocks of 32 or 64 KiB, over 32 GiB but under 2^21 blocks,
restored with mke2fs 1.47.0 to 1.47.3 on a kernel with the 8 MiB check.  That
mke2fs makes up to 16 or 32 MiB, and the mount is refused.  The Linux image's
mke2fs doesn't.

#### The read-back

The read-back after each one is the real guarantee.  format reads the new
device with bko-holt dump's own probe (`holt/src/load/readback.rs`) and
compares it with the source's content in the JSON: its type, UUID (in any
case), label, block size (btrfs's sector size; FAT's FAT size, sector and
cluster size; swap's page size), JFS's superblock version and bcachefs's
version_min against the version format was asked for, XFS's asciici
(a version bit), and the size of ext4's orphan file where mke2fs was given
one ("The size of ext4's orphan file").  Features are
compared within the set mkfs can choose: ext's settable features, every
named XFS feature, the nine btrfs ones and mixed_groups, F2FS's settable
ones, every NILFS2 one, and in all of them any bit the probe can't name.
Bits that record state are left out (ext's `needs_recovery` and
`orphan_present`, XFS's `needsrepair`), and so are XFS's `meta_uuid` (the
UUID changed after mkfs; the UUID itself is compared), F2FS's version (the
f2fs-tools release that made it) and bcachefs's version and superblock
size, which grow once a newer kernel mounts it.  A difference stops the
stage with a message naming the device and the feature, and saying the
rescue image's mkfs turned it on (or off).  The plan prints the check as a
`# check: DEVICE is TYPE ...` line after the commands that make the device;
with `--commit` bko-holt makes it itself.

### Whether this kernel can mount it (2026-12-02)

A source newer than the rescue system has features its kernel can't mount:
pclinuxos-bios's XFS has metadir (Linux 6.13), and on the Debian 13
rescuer's 6.12 load partitioned and formatted the disk, then failed in the
mount stage.  Every plan now asks first, before any stage writes
(`holt/src/load/kernelfs.rs`), for each filesystem that format makes and a
`mount` command names: what --reformat and a fit made of the
layout, not the source's.

- **The type.** ext4, XFS, btrfs, F2FS, bcachefs, NILFS2, JFS or FAT that
  isn't in /proc/filesystems, has no module in the running kernel's
  `modules.dep`, and that `modprobe fs-TYPE` didn't bring, is a problem (a
  bcachefs source on a kernel without it).
- **The features.** A table of the features that stop a mount read-write,
  with the first release that has each (XFS's sparse to metadir, ext4's
  metadata_csum_seed to casefold, btrfs's free_space_tree,
  block_group_tree and simple_quota, F2FS's casefold; casefold is in doubt
  on every kernel, since it needs CONFIG_UNICODE, and so are XFS's V4
  format, one without crc, which needs CONFIG_XFS_SUPPORT_V4, and XFS's
  ASCII case-insensitive names, which need CONFIG_XFS_SUPPORT_ASCII_CI,
  off in Debian's 6.19), says which
  are in doubt here, and nothing else.  With none in doubt nothing is run.
  Otherwise the kernel itself is asked: in a mount and a PID namespace of
  its own (`unshare -m -p -f`), on a tmpfs of at most 256 MiB, load's own
  mkfs command, without
  the source's UUID, label and size, makes the filesystem on a sparse image
  and `mount -o loop` mounts it.  Where that fails, it's made again without
  the newest feature in doubt, then without the two newest, and so on until
  it mounts, and then once more with them all.
- **Refused** (`kernel_cannot_mount`, exit 4) only when it fails both times
  with them and mounts in between without: the problem names the device,
  the type, the features, the running kernel and what's needed.  That rules
  out a missing loop device, mkfs, tmpfs or driver, and takes no version's
  word: Rocky 10.2's 6.12.0-211 has metadir backported and is passed, as a
  table of versions would not.
- **Anything less is a note** (`kernel_mount_unchecked`), never a problem:
  no unshare or loop device, a mkfs that fails or hangs (the trial has 20
  seconds), under 384 MiB of memory available.  The note of a failed mkfs
  (xfsprogs before 6.13, say) adds that format may fail too.

The trial runs in a plan as in a writing run, since the plan is what a run
is decided on; it takes 0.1 to 0.7 s, about 66 MiB of tmpfs for an XFS (its
log) and 5 or less for the others, and it writes to no disk.  What it makes
goes with its namespaces, within its 20 seconds whatever happens: it keeps
the time itself, as process 1 of its PID namespace, and when that ends the
kernel kills all it started, so a mkfs or a mount that hangs, or a bko-holt
that's killed, leaves no process to keep the mount namespace (a copy of
every mount bko-holt sees).  Only a process asleep in the kernel that
SIGKILL can't wake would outlive it.  It isn't run for a
layout of another family, under --sysroot, not as root, for a filesystem
that's mounted at its place already, nor for `restore`, `boot` or `close`
alone (a run that can't mount must still be able to close).  The restored
system is made as before: not one option of a command changes, and no plan
in the corpus did.

Not covered: mount options of fstab that the kernel doesn't know, a block
size above its page size, btrfs profiles and checksums, NILFS2's features,
a mkfs too old for the options load gives it (a note at most), and features
newer than the table (a probe that can't name one refuses it already).
Of bcachefs only the type is asked, not its on-disk version.

Run 2026-12-02 on Cage, in throwaway guests with a 33 GiB blank target:
the Debian 13 rescuer (6.12.118, xfsprogs 6.13) refused pclinuxos-bios with
exit 4 in the plan, under --json and with `--through mount --commit`, the
target's first 8 MiB and last 4 MiB unchanged and no mount or loop device
left; `--reformat /=ext4` planned it with no problem.  Ubuntu 26.04's 7.0
ran no trial, and load made and mounted it.  Ubuntu 24.04's 6.8 and Debian
12's 6.1, given Debian 13's mkfs.xfs, refused pclinuxos-bios and alpine324
(parent, exchange); Debian 12's also a btrfs with simple_quota, Debian 13's
mkfs.btrfs.  Rocky 10.2 refused neither, with its own mkfs.xfs or Debian
13's.  All 81 of the corpus's Linux dumps (74 of them
with a filesystem to make) planned on the Debian 13 rescuer
and on the Linux image's 7.3.0: one finding, pclinuxos-bios on 6.12; on
Ubuntu 26.04's 7.0, which has no bcachefs, nixos2605's.

Run again the same day, after a review, with pclinuxos-bios's dump edited:
a V4 root (no crc, inodes of 256 bytes) was refused by Rocky 10.2 (built
without CONFIG_XFS_SUPPORT_V4; plan and `--through mount --commit`, the
target unchanged), and made and mounted by Debian 13's 6.12 with no note;
an ext4 with casefold was refused by Rocky 10.2 (no CONFIG_UNICODE), and
made and mounted by Debian 13's.  With a mkfs.xfs that never returns, on
the Debian 13 rescuer, Rocky 10.2, Alpine 3.24 (busybox's sh and unshare)
and the Linux image (7.3.0), the plan ended after 20 seconds (40 under
--json, which makes its checks twice) with the note, and no process or
namespace was left; nor 18 seconds after a bko-holt killed (SIGKILL) during
it.

### ZFS on every rescue image (checked 2026-12-01)

One image per platform, with that platform's newest ZFS, restores every
distro on it, and no distro needs an image of its own (OpenIndiana's was the
one considered).  Two things make that hold, on every platform alike:

1. **The image's ZFS knows every feature the source's has.**  Newer ZFS
   reads older pools, so the image is the newest release.  `plan` checks it
   (item 4 above): `zpool upgrade -v` on the rescue system must list every
   feature a source pool has enabled or active, and every file its
   `compatibility` property names must be in the rescue system's
   `compatibility.d`.  If not, the plan has a problem naming them: the image
   is older than the source, and a newer one is needed.
2. **The pool gets the source's feature set, no more.**  `zpool create -d`
   (every feature off), then `-o feature@F=enabled` for each feature the
   source had enabled or active, its `compatibility` and other local
   properties as `-o`, and `ashift` (from the vdev labels when the property
   is 0).  A feature the image knows and the source didn't stays off, so the
   source's own ZFS imports the pool, and its boot loader reads it.  A
   legacy pool (its `version` a number other than 5000, such as 28) is made
   at that version with `-o version=N` and no feature flags, since zpool
   create would otherwise make it 5000.  The
   boot code is the source's own: on FreeBSD, the freebsd-boot partition's
   bytes go back with the partition table; on illumos, `installboot` runs
   from the restored `/boot`; on Linux, GRUB, ZFSBootMenu or a kernel on the
   ESP come back with the restore.

Per platform:

- **Linux**: OpenZFS 2.4.4 on the image (Ubuntu 26.10 base, kernel 7.3.0, since 2026-11-21; the same 47 features as 2.4.1).  ubuntu24 (OpenZFS 2.2.2, the
  oldest ZFS guest) gets exactly its 39 features; ubuntu26-zfs's `bpool`,
  the pool GRUB reads, gets its 11 and none of the 36 it has disabled.
- **illumos**: OmniOS r151060 (since 2026-11-27, 5a756d97, for the
  illumos 18322 vioblk lost-notify fix; r151058 before).  illumos-gate
  master, illumos-joyent (SmartOS) and OmniOS r151060 have the same
  `zfeature_common.c` (27 features, last changed 2025-01-13, checked again
  2026-12-01), so the move added no feature: r151060's `zpool upgrade -v`
  lists the same 27 as r151058.  OpenIndiana Hipster builds from gate
  master, so an OpenIndiana pool's features are all the image's.  The
  illumos loader's `features_for_read` covers all 27 (zfsimpl.c, which
  holds it, last changed 2024-09-22), so a pool load makes boots on OpenIndiana too.
  illumos has no `compatibility.d` and no `compatibility` pool property,
  so a source pool's `compatibility=` that names a file always gets the
  plan's problem there, unless it is an absolute path that exists.  The OpenIndiana guests' dumps bear it out:
  oi2610's rpool has the same 27 features, and oi2610-bios's (from OI's
  cloud image) has all 27 disabled.  OpenIndiana is a supported source
  since 2026-11-14 (docs/design/openindiana.md), with this image as its
  rescuer.
  One difference shows at the boot stage: OmniOS's `bootadm
  update-archive` remakes `etc/versions/build` from `build.*` fragments
  and deletes it when there are none, as on OpenIndiana, so load gives
  it a fragment of itself for the run (its mtime kept).  When
  illumos gets a feature the image lacks, the plan check says so and the
  image moves to the OmniOS release that has it.
- **FreeBSD**: 15.1-RELEASE (OpenZFS 2.4).  FreeBSD 14 is older; FreeBSD
  15.1 and GhostBSD 26.2 are on 15.1-RELEASE.  HardenedBSD 15 follows
  15-STABLE, whose `zfeature_common.c` is still 15.1's (47 features), so
  its pools fit too.  FreeBSD 16-CURRENT already has two more (`anyraid`,
  `draid_failure_domains`): a pool from it, or from a later 15-STABLE that
  takes them, gets the plan check's problem, and the image moves to the
  FreeBSD release that has them.
- NetBSD, OpenBSD and DragonFly have no ZFS root to restore (DragonFly's is
  HAMMER2; NetBSD's ZFS isn't a root in any guest).

Proof (2026-11-14): HoltTest1 `+img` round trips from the shipped rescue
images (gen 20261112, bko-holt 0.2.4), on Chopin and on Cinqcent:
ubuntu24, freebsd14 and omnios58 each PASS on both, the restored disk
booting by itself, its dump agreeing with the source's, and each pool's
enabled-and-active feature set the source's exactly (rpool 39, zroot 39,
rpool 27), none newly active; ghostbsd26-zfs too (zroot's 47 feature
states identical).  The plan check is unit-tested in `load/plan.rs`; given
a ubuntu24 dump with two invented features and `compatibility=grub2,` plus
a file no system has, a bko-holt from main names all three, and the
unedited dump gets none.  Round trips with that bko-holt in the standard
rescuers PASS too (ubuntu24 on both hosts, omnios58 and freebsd14 on
Cinqcent, the latter after the hosts' move to ZFS 2.4.4), and the images get the check with their next build
(ImgTest2's panel has a ZFS root on each platform).

Proof (2026-12-01): the real `zpool upgrade -v` output of the illumos
rescuer (OmniOS r151060d, 27 features) and of the FreeBSD one (the pinned
image, 15.1-RELEASE-p7, ZFS 2.4.2, 47 features) are unit-test fixtures in
`holt/tests/fixtures/zpool-upgrade-v/`.  On each rescuer, bko-holt 0.2.6
planned the omnios60 or freebsd15 corpus dump with two invented features
and a `compatibility` file no system has: it exited 4 with both problems,
naming both features and the missing file (on FreeBSD the listed file
that exists, `openzfs-2.4-freebsd`, was not flagged), and the target was
not written.  The unedited dumps planned with no problem.  HoltTest2 round
trips since the move to r151060: omnios60 and omnios60-mirror PASS on
Chopin 2026-11-27 (t2h-20261127T2230-6abb) and on Czerny 2026-11-30
(t2h-20261130T0707-d859); omnios60 `+img` PASS on Cinqcent 2026-11-30
(t2h-20261130T0732-f06a-img) and on Chopin 2026-12-01
(t2h-20261201T0633-794b-img).  The FreeBSD-family ZFS guests: HoltTest2
PASS for hardenedbsd15-zfs on Chopin and ghostbsd26-zfs on Cinqcent
2026-11-24 (t2h-20261124T2150-56af), and PASS for hardenedbsd15-zfs
(t2h-20261127T1109-a9f0) and ghostbsd26-zfs (t2h-20261127T1021-5a3b) on
Chopin 2026-11-27, with img-speed I12's trial builds of bko-holt.  A
rescue system whose `zpool upgrade -v` gives no feature table the plan
can read still refuses nothing, but the plan now says so in a note
(`zfs_features_unchecked`, newer than 0.2.6), since the feature check
wasn't made.  One where it fails (ZFS's kernel module missing, say) is
refused since 2026-12-22 (`tool_failed`), before the wipe: `zpool create`
would fail too, with the disks already erased.  So is an lvm that fails, for
a layout with volume groups.

## Encryption

The JSON records how each container was made but never a key.

- LUKS: `cryptsetup luksFormat` with the recorded type (1 or 2), cipher, key
  size, sector size, data offset (`--offset`), header and keyslot area sizes,
  label, subsystem and UUID, and the KDF (argon2id, argon2i or pbkdf2) and
  cost of the source's passphrase keyslot: on deepin the one its own
  `usec-full-crypt` token names, else the first that no token names and
  that isn't known to be a key file's (crypttab's: "Keys follow the original
  system", below).  With
  none, a token's slots being made for machine keys, the KDF is cryptsetup's
  default, benchmarked on this machine.  A LUKS2 container GRUB reads /boot
  through has a rule of its own, next.  The keys follow how the original
  system unlocked itself (below).
- A LUKS2 container GRUB reads /boot through (`GRUB_ENABLE_CRYPTODISK=y`,
  /boot's file system on it): GRUB asks for the passphrase, and GRUB before
  2.14 opens no argon2 keyslot.  So the new passphrase's keyslot is always
  PBKDF2.  load either copies its iterations and hash from one keyslot of
  the source, or, where the dump leaves in doubt that they are the
  passphrase's, copies nothing: cryptsetup benchmarks the iterations on this
  machine, and a note says so and why, and names the hash (GRUB may take
  longer to open it than the source's; on a machine slower than the source
  it may get fewer iterations).  The rule
  (`luks_grub_passphrase_keyslot`):
  1. The keyslot that deepin's `usec-full-crypt` token, and no other,
     names is the passphrase's.  PBKDF2: it is copied, whatever the other
     keyslots are.  argon2: nothing is copied, whatever GRUB's version, as
     for any passphrase whose keyslot is argon2: its cost says nothing of
     PBKDF2's, and another keyslot's isn't the passphrase's.
  2. Else the passphrase's is one of the keyslots no token names, and none
     that is known to be a key file's: one the dump found a key file
     opening, or that crypttab's `key-slot=` names for its key file.  (When
     all of them are known ones, none is left out.  With no key file named
     in crypttab, `key-slot=` leaves none out, and its keyslot isn't the
     typed passphrase's for sure: systemd tries
     `/etc/cryptsetup-keys.d/NAME.key` in it by itself.)
  3. Of those, the PBKDF2 one with the most iterations is copied (the first
     of equals), which has at least the passphrase's.  Nothing is copied:
     - when none of them is PBKDF2;
     - when one of them is argon2 and the source's GRUB is 2.14 or later, or
       the dump doesn't give its version: the passphrase's may be that one,
       and every PBKDF2 one a key file's, whose cost can be far below what a
       typed passphrase needs (the dump's record of crypttab's own key file
       counts only where that has the first keyslot, 7, and the dump doesn't
       try one only the initramfs knows of);
     - when the PBKDF2 ones don't all have the same hash: the one with the
       most iterations may be a key file's, and GRUB may not open a keyslot
       by its hash (`grub-install` and the like take a LUKS2 container to
       need sha256: read in GRUB's source, not booted).
  4. Where 3 has one to copy, the keyslots left out in 2 are looked at too,
     as a key file may hold the typed passphrase itself, and the keyslots
     left be other keys'.  Nothing is copied either:
     - when a PBKDF2 one of them has another hash than the one to copy,
       however many iterations each has: GRUB may know only one of the two,
       and the iterations of two hashes don't compare (sha256 gets about
       three times as many in the same time as sha512);
     - when a PBKDF2 one of them, of the same hash, has more than twice the
       iterations of the one to copy (up to twice, it is copied:
       cryptsetup benchmarks a keyslot's count as the machine is just then,
       so two made on one machine differ by chance);
     - when one of them is argon2, GRUB is as in 3, and the hash to copy is
       neither sha256 nor the source's volume key digest's, which GRUB
       checked, so GRUB may not know it.  (With either of those it is copied:
       argon2's cost doesn't compare with PBKDF2's.  Under 100000 iterations
       a note says that they may be another key's, and how to have them
       benchmarked afterwards: cryptsetup's benchmark gives millions, or
       hundreds of thousands on a slow machine, so a lower count was
       somebody's choice, as for a random key.)
  5. A benchmarked keyslot's hash, and the volume key's digest's with it:
     sha256, when a difference of hashes is among the reasons; else the one
     the PBKDF2 keyslots that may be the passphrase's have.  But the
     source's digest's, which GRUB checked, when there are none, or when an
     argon2 keyslot may be the passphrase's and theirs isn't sha256.
  6. The container's key size is the copied keyslot's, or with none copied
     the first's, in the dump's order, of those that may be the
     passphrase's (1 and 2).  Only when there are none is it the dump's
     first keyslot's: that one can be unbound (`cryptsetup luksAddKey
     --unbound`), with a key of its own, of another size than the volume
     key.
  7. Where the dump found crypttab's key file opening the first keyslot that
     no token names, and crypttab has no `key-slot=` (the user's decision,
     2026-12-28), that keyslot is left out altogether: 3 chooses among the
     rest, and 4 doesn't look at it, however many iterations it has.  Left
     out too are the PBKDF2 ones under 100000 iterations, a random key's;
     where only such ones are left, nothing is copied, and a note says so.
     Nor is it when the one to copy has a hash that is neither sha256 nor
     the source's volume key digest's, which GRUB checked: the one GRUB
     opened may be among those left out, and GRUB may not know this hash.
     The benchmarked keyslot's hash is the digest's then.
     (Where it is the only keyslot no token names, it stays, as in 2.)

  Known limits: an older GRUB with argon2 patched in is taken for the
  release when its package has GRUB's usual name, or it isn't in the system
  at all (Libreboot's), so a key file's PBKDF2 cost can then be copied,
  unsaid; of several PBKDF2 keyslots of one hash the strongest may be a key
  file's, which costs GRUB more time than the source's did; with two
  keyslots that deepin's token names, or one that another token names too,
  rule 2 holds, and those stay out; and rule 1 copies deepin's keyslot with
  whatever hash it has, unsaid also where GRUB may not know it (sha512, say,
  beside another keyslot's sha256 and a sha256 digest), though deepin's
  installer itself writes sha256 and makes a /boot of its own, outside the
  container.
- Tokens (systemd-tpm2, systemd-fido2, clevis) can't be restored: they're
  bound to hardware or to keys the backup doesn't hold.  `plan` lists them,
  and `status` reminds the administrator to enroll them again after the
  first boot (`systemd-cryptenroll`).
- Kept LUKS2 headers (`dump --keep-luks-header DEV`; by default on Ubuntu
  Core and GNOME OS, where the TPM-sealed key lives in the header's
  token): `luksHeaderRestore` of the header the dump kept (beside the
  layout, or `--luks-header-dir`), no luksFormat and no token change, then
  opened with `--key-file`.  So the tokens come back and nothing is
  re-enrolled, and the volume key is the source's.  LUKS1 and
  `--new-uuids` are refused.  Without the key file, the plan's
  `KeptHeaderKeyNeeded` problem says which key opens it: on Ubuntu Core
  `bko-holt recovery-key-file`'s; on GNOME OS the recovery key as text,
  the dashed groups exactly with no newline (`printf %s KEY > FILE`,
  `--key-file NAME=FILE`; docs/design/gnome-os.md, "What GN4 built").  On
  the same TPM, firmware and Secure Boot keys, GNOME OS's restored root
  unlocked unattended in HoltTest1 (cell c, "What GN7 found"); on a new
  TPM the recovery key is typed once and the plan's note gives GNOME OS
  51's three re-seal commands.  bko-holt never re-seals.
- ZFS native encryption: each encryption root is created with its recorded
  `encryption` and `keyformat`, and its key as below.

### A LUKS2 header with a read error

With one bad 4 KiB block in either copy of the header, cryptsetup mostly
refuses the container ("ambiguous signatures"), and `cryptsetup repair` fails
too ("Blkid scan failed"); where they don't, their exit 0 doesn't say that the
block can be read again (2.7.5 and 2.8.4, 2026-12-22, a dm device with one bad
block).  A mapping that is open keeps working: copy the data off it before it
is closed.  A closed container is opened by a copy of its header:

1. Copy the header area, the first 16 MiB unless the container was made with
   other header sizes (more does no harm), to a file on another disk, with
   zeros for what can't be read: `ddrescue -d -b 4096 -s 16777216 DEV FILE
   MAP`, then `truncate -s 16777216 FILE`.  Not
   with `dd conv=noerror,sync`: Ubuntu 26.04's (uutils) stops at the bad
   block, exits 0 and leaves a short file.  With any tool, check the file's
   size (`stat -c %s FILE`).  FILE has the keyslots in it: only root may read
   it, and it goes when it is no longer needed.
2. `cryptsetup open --header FILE DEV NAME`: cryptsetup repairs FILE, and
   writes nothing to DEV.  Mount it without its journal's replay, which a
   plain read-only mount writes to DEV: `mount -o ro,noload` for ext4, `-o
   ro,norecovery` for XFS.  Only if that fails, or files are missing or wrong
   for want of the replay, use a plain `mount -o ro`.  Copy the data to another
   disk.  Close it with `cryptsetup close --header FILE NAME`, and don't run
   `cryptsetup status NAME` before the data is copied: a plain `close` or
   `status` reads DEV's own header and may write to it.  "No key available"
   here can mean that the bad block is in that passphrase's keyslot; another
   keyslot's passphrase may still open it.
3. Replace the disk.  Only if it must go on for now, and still takes writes:
   `cryptsetup luksDump FILE` (which repairs FILE), then `cryptsetup
   luksHeaderRestore DEV --header-backup-file FILE`.  It asks to confirm
   ("does not contain LUKS2 header. Replacing header can destroy data"):
   expected here, as DEV's own header can't be read; check that DEV is the
   right device, then answer YES.  Its exit 0 is no
   proof: check with `cryptsetup open --test-passphrase DEV`.

### Keys follow the original system

load asks for keys the way the original system asked for them at boot,
as its crypttab and its encryption roots' `keylocation` recorded it:

- Containers that shared one passphrase at boot (crypttab lines with
  `keyscript=decrypt_keyctl` and the same key name in the third field) get
  one prompt between them, and the same new passphrase.
- Containers whose crypttab line says `none` (or `-`), containers not in
  crypttab, and encryption roots with `keylocation=prompt` get a prompt each.
- Containers and encryption roots unlocked by a key file (a path in
  crypttab's third field, or `keylocation=file://...`) have a problem: that
  file usually lives on the root filesystem, which the archiver restores only
  after `assemble` created them.  So load creates them with a temporary
  random key kept in `/run/bko-holt/`, and in `boot`, once the restored
  key file exists, adds it (`cryptsetup luksAddKey`, `zfs change-key -o
  keylocation=file://...`) and destroys the temporary key.  The restored
  system then unlocks exactly as before, and nobody has to handle the key
  file.  One such container GRUB reads /boot through (the loader is
  GRUB, `GRUB_ENABLE_CRYPTODISK=y`, /boot or, with none of its own, / on
  it, at any depth, every device of a multi-device btrfs: Manjaro's
  Calamares, openSUSE) also gets a new passphrase, asked for in `assemble`
  (`cryptsetup luksAddKey` with the temporary key, at its cost) or given by
  `--key-file`: GRUB asks for a passphrase before any initramfs can read
  the key file, and the source had that keyslot beside the key file's.
  Should the temporary key be gone when `boot` adds the key file (a reboot
  cleared `RUN_DIR`), `cryptsetup` asks for that passphrase instead.
- A container crypttab gives no key file (`none`, or no line) that
  mkinitcpio's `encrypt` hook opens with a key file of its own (the dump's
  `boot.initramfs.encrypt_key`: FILES lists /crypto_keyfile.bin, or
  `cryptkey=rootfs:PATH`'s PATH; pearOS's Calamares, docs/design/pearos.md)
  had that key file's keyslot beside the passphrase's.  The hook's
  container is the one under / whose LUKS device a `cryptdevice=` of the
  boot entries (not /proc/cmdline, the running kernel's) names by its
  device part: `UUID=`, `PARTUUID=`, `LABEL=` or a /dev path the dump
  records; the mapper name after it isn't trusted.  Entries naming no
  container, or one not under /, are stale or another's and left out; the
  stock hook honours one `cryptdevice=`, so entries naming two containers
  under / give neither a keyslot, and a note.  The source's header must
  have had two keyslots or more that no token holds (LUKS1's active ones;
  LUKS2's not named by a systemd-tpm2, -fido2 or -recovery token), else
  the key file had none of its own and a note says so.  Such a container
  is made as a GRUB-read one above: the temporary key and a new
  passphrase (asked for in `assemble`, or `--key-file`'s), and `boot` adds
  the restored key file and removes the temporary key.  Its key is still a
  `passphrase` in the plan's keys.  A key file the dump didn't find is a
  note, and no keyslot.  Not for `sd-encrypt` (systemd's initramfs reads
  crypttab.initramfs and `rd.luks.key=`, not FILES's file by itself), a
  `cryptkey=` on a device, or another FILES entry no `cryptkey=rootfs:`
  names; nor for a dump made before the field existed (2026-12-12).
- The same for a container crypttab gives no key file whose keyslot the
  key file dracut's `install_items` carries had (the dump's
  `boot.initramfs.dracut_key`: /crypto_keyfile.bin, or `rd.luks.key=`'s
  path with no key device, in `install_items`; MocaccinoOS's Calamares,
  docs/design/mocaccino.md; recorded only on the systems
  `keyboard::DRACUT_KEY_SYSTEMS` names, any other dracut system's dump and
  restore being as before the field): each container under / that an `rd.luks.uuid=`
  (or `rd.luks.name=UUID=`) of the boot entries names by its LUKS UUID
  (dracut opens them all: no one-container rule), and only where the dump
  found that the key file opens it (`dracut_key.opens`, `cryptsetup open
  --test-passphrase`), never by a keyslot count.  A dump without `opens`
  (older, or not as root, or under --sysroot) gets a note and no keyslot;
  so does one whose `opens` leaves the container out (its device not
  found), its note saying that.
  `opens` is the answer of the dump's one test of that file on that
  device, the same one its `content.key_files` record (below) reads
  (`crate::lukskeys::test_key`, run once per key file and device; a
  container crypttab gives a key by load's own rule is left out, nothing
  tried: the line `Layout::crypttab_entry` takes for it, named as its
  open mapping or `UUID=` it, the one rule both use,
  `load::layout::crypttab_line`; a line naming its device another way,
  `/dev/vda2`, isn't load's line, and that container is tried; a key
  file that isn't a plain file, the record's rule `plain_file`, is tried
  nowhere: null and a warning): true
  where cryptsetup's exit 0 named a key slot no token holds (on a header
  where no token holds a key slot, LUKS1 as MocaccinoOS's, exit 0
  alone), false on exit 2,
  and null (tried, the answer unknown) for anything else: a token's slot,
  no slot named beside a token, another exit (no memory for argon2), the
  time limit, a header the dump can't read, a key file that isn't a
  plain one; a dump warning says why.  A
  LUKS2 header where a token (systemd-tpm2's) holds a key slot is tried
  with `--disable-external-tokens`, so a token is never that evidence.  A
  null gets a note saying the dump tried and the answer isn't known, and
  no keyslot; nor does a record naming the file stand in for a false or
  null `opens` by its keyslot count.  Whether that
  initramfs opens it with the file by itself (crypttab says `none`, no
  `rd.luks.key=`) doesn't matter: the keyslot was the source's.  Where
  the dump's `content.key_files` names that file too (below), it is the
  same one key file: its slot goes back as the record says (the slot
  number, the cost), one `luksAddKey` either way.
- A container crypttab gives no key (`none`, `-`, empty, or no line) that
  a key file opened on the source though nothing at boot reads it
  (Calamares's luksbootkeyfile with crypttab's `none`: Linux Lite 8.2's
  `/crypto_keyfile.bin` in key slot 1 of each LUKS1 volume,
  docs/design/linuxlite.md "The key file's key slot"; MocaccinoOS's and
  pearOS's the same file).  Which file is a key of which container is
  known only by trying it, so dump tries (`crate::lukskeys`, as root, not
  under --sysroot): on each LUKS device no crypttab line gives a key, each
  candidate (`/crypto_keyfile.bin`, `boot.initramfs.encrypt_key`'s file,
  `boot.initramfs.dracut_key`'s file (an `rd.luks.key=` path need not be
  /crypto_keyfile.bin), and the key files crypttab names for other
  containers; an absolute path
  written plainly (no `//`, `/./`, `..` or trailing `/`), not under /dev,
  /proc, /sys or /run, a regular file of 1 byte to 8 MiB, no symbolic link
  on its path) with `cryptsetup open --test-passphrase --verbose
  --key-file=FILE` on a private copy of its header (`crate::lukscopy`: no
  mapping, and nothing written to the device, where cryptsetup would repair
  a damaged header copy;
  `--disable-external-tokens` on a LUKS2 header with tokens, and a slot a
  token holds is never a key file's; a LUKS2 device whose tokens the dump
  hasn't isn't tried).  Exit 2 ("No key available") is "not a key"; any
  other failure or the time limit (no memory for an argon2 slot, a
  cryptsetup older than 2.4 on a LUKS2 header with tokens) is a dump
  warning naming the device and file, and nothing is recorded of it.
  Each file is tried on a device once (`lukskeys::test_key`):
  `dracut_key.opens` (above) is that same answer, but for a slot a token
  holds, or none named beside a token's: unknown there, with a warning.
  What opened is recorded in the device's content: `key_files`, each
  `{"key_file", "slot", "iterations"}` (the slot from cryptsetup's "Key
  slot N unlocked.", null when it doesn't say, only on a header where no
  token holds a key slot; `iterations`, LUKS1 only,
  that slot's PBKDF2 count read from the header).  No field when nothing
  opened, when nothing was tried (--sysroot, not root), and in a dump made
  before it existed (2026-12-20): load then adds nothing new, the plan
  exactly as before (the hook's file above as it was).  So a judge
  comparison needs both dumps live and as root.
  load (`load/lukskeys.rs`) acts on the record only.  It takes
  mkinitcpio's hook file (or dracut's `install_items` one, above) when
  the record names it (when two recorded files
  hold the same key, one slot, the hook's is kept), else the first
  recorded file (with dracut, its `install_items` file first when the
  record has it though `dracut_key` gives a note, unless `opens` said
  false or null for it: then never that file, and the plan has the
  refusal's note, not one to add it by hand; mkinitcpio's hook file gets
  no such preference, the first recorded file as before); a hook file the
  record doesn't name gets no slot (a note).  With an `rd.luks.key=` file and a
  `/crypto_keyfile.bin` that both open the container, dracut's file gets
  its recorded slot and `/crypto_keyfile.bin` a note (add it by hand).
  Only when the source's header had two keyslots or more no token holds,
  as the hook's needs (dracut's file: `dracut_key.opens` instead, above,
  never a count): with one (the key file's alone), a note, and the
  container gets the new passphrase alone.  It makes the container as
  the hook's above: the temporary key and a new passphrase (assemble's,
  or `--key-file`'s), and `boot` adds the restored file and removes the
  temporary key.  The slots are the source's: the key file goes back in
  its recorded slot (`luksAddKey --key-slot=N`); made with the temporary
  key, that key takes the highest other slot (LUKS1 7, LUKS2 31) and the
  new passphrase the lowest other one (slot 0 for Linux Lite); made with
  `--key-file`, its key takes the lowest other slot (`--key-slot` said to
  luksFormat only when that isn't 0).  A null slot: the temporary key in
  the highest slot and the passphrase in slot 0 still (with `--key-file`,
  cryptsetup's own choice), and the key file takes the lowest free one.
  The key file's slot gets the source's cost: LUKS1 the recorded
  iterations (`--pbkdf-force-iterations`), LUKS2 that keyslot's KDF,
  memory, threads and time (or PBKDF2 hash and iterations) from the
  header's record.  The new passphrase's LUKS2 cost comes from the first
  keyslot no token holds and no recorded key file opened (when GRUB reads
  /boot through it, by that rule, above; LUKS1: still
  `keyslot_iterations`, the first active slot's, which is the key file's
  should it come first: the dump has no other slot's count; Calamares
  puts the passphrase in slot 0).  The boot step first checks the
  restored file is a regular file in the restored tree reached through no
  link (`bko-holt key-path --expect`, below); if not, it adds no slot of
  it, prints a `warning:` the terminal sees, and goes on (the temporary key is still removed, the new
  passphrase's slot stays: crypttab doesn't name the file, so nothing at
  boot needs it; an initramfs that carries it asks for the passphrase
  instead).  The same check guards dracut's `install_items` key file,
  recorded or not (its keyslot comes from the dump's test,
  `dracut_key.opens`).  A recorded path the restore doesn't bring back or not
  written plainly, a slot the LUKS version hasn't or a token holds, a
  `key_files` that isn't a list, a container whose name can't keep a
  temporary key or whose passphrase is a key group's: a note each, no
  slot of it added.  A second recorded file on another slot: a note, no
  slot (one key file per container).
- Where the dump recorded which slot crypttab's key file opens
  (`content.crypttab_key_file`, holt-json.md; 2026-12-25), that file's
  keyslot goes back with the source's number and cost: LUKS1 the recorded
  iterations, LUKS2 that keyslot's KDF, memory, threads and time (or
  iterations), and its PBKDF2's hash or else the volume key digest's, as
  without the record.  The other keys keep out of its number as for a
  recorded `key_files` slot, above: the temporary key takes the highest
  other slot, the passphrase GRUB asks for (or `--key-file`'s) the lowest.
  Their cost is the first keyslot's that no token holds.  Where that is the
  key file's, and a passphrase stays in the container (`--key-file`'s, or the
  one GRUB asks for), it is the next one's: the passphrase keeps its own (the
  user's decision, 2026-12-28; until then it got the key file's, which can be
  far too low for a passphrase).  Passed over on the way: a PBKDF2 keyslot
  under 100000 iterations, a random key's, unless the key file's own has
  fewer still; in LUKS2 a keyslot whose key has another size than the volume
  key (`luksAddKey --unbound`; one of the same size can't be told, and lends
  its cost); in LUKS1 one that clevis holds.  Where several other keyslots
  are left, the passphrase takes the first usable one's cost, since the dump
  can't tell whose it is.  With none left, the cost is the
  key file's, as before: the key file may hold the passphrase itself.  LUKS1's
  is the record's `other_iterations`, which the dump has only where the key
  file's slot is the first active one.  Where GRUB reads /boot through a LUKS2
  one, its rule 7, above, decides.
  Where the source had that one slot only
  and `--key-file` gives a key, that key has slot 0 and the file
  cryptsetup's choice.  crypttab's `key-slot=` decides the numbers where it
  is there.  With no record, or one that doesn't fit, all is as in the next
  items: the cheapest keyslot's cost (LUKS1: a benchmark).
- Every key file the boot stage gives a keyslot (crypttab's, the encrypt
  hook's, a recorded one) is read as the restored system reads it: each
  symbolic link on its path followed inside the restored tree, as a chroot
  there would follow it, never in the rescue system (whose own file an
  absolute link would otherwise name, and whose tree a relative link's
  `..` could climb into above it).  The key steps run before /dev, /proc,
  /sys and /run are bound into the tree, so each starts with `bko-holt
  key-path T KEY` (crate::keylink; called as `"${BKO_HOLT:-bko-holt}"`,
  exec giving a key step `BKO_HOLT`, so the plan names no machine's path),
  and cryptsetup gets the file it prints.  A plain file (every guest so
  far) is itself: the same keyslot, at the same cost, as before; only the
  plan's text gained the call.  It refuses a loop, a missing or dangling
  path, a directory, FIFO or device, and a path that leads under /dev,
  /proc, /sys or /run or through them (the dump's rule, below): exit 3
  with no link on the path, 4 with one.  Then, where the temporary key
  would be removed next (crypttab's key file, GRUB's cryptodisk, the
  hook's file the dump didn't record), the step fails before any keyslot
  is added, so the temporary key stays, still opens the container, and
  the boot stage can run again once the file is put back as the source
  had it; for a link, its text says to start again from the format stage
  with `--key-file NAME=FILE` (and the same at the boot stage) otherwise,
  since a `--key-file` given to the boot stage alone can't add a keyslot
  to a container the temporary key made.  With crypttab's `key-slot=N` it
  says instead to put a key in keyslot N by hand (`luksAddKey
  --key-slot=N`, with the temporary key) and run the boot stage again with
  `--key-file NAME=FILE`: a format stage that sees no link leaves keyslot
  N free for the key file again.  With `--key-file` a key file
  with no link on its path fails the step the same way, as a missing key
  file always failed it; one refused with a link gets no keyslot and a
  `warning:` once `--key-file`'s key is shown to open the container (with
  crypttab's `key-slot=N`, to open keyslot N, the only one the restored
  boot tries), as the plan's note for a link the dump found, else fails,
  nothing changed.  After a format stage without `--key-file` (the
  container made with the temporary key), that `--key-file` step also
  removes the temporary key's keyslot, once the key file's keyslot is in
  place (or, for a link or a refused recorded key file, `--key-file`'s
  key opens the container), while the run still has the key; that key
  is tested again right before the removal (a failed luksAddKey ends the
  step first) and must still open it after, else the step fails
  (2026-12-21, crypttab-key-link.md).
  A recorded key file crypttab doesn't name warns and adds none, with
  `--key-file` or without (another keyslot opens it: `--key-file`'s, or
  the new passphrase asked for beside the temporary key).  The dump records where a crypttab key file behind a
  link leads (`key_file_resolved`, `key_file_regular`, holt-json.md "A
  crypttab key file behind a link"): one leading under /dev, /proc, /sys
  or /run (or through them), dangling, a loop or not a regular file is
  refused at plan time as one on another device is
  (`key_file_unrestorable`; with `--key-file` a note, and no boot step of
  it).  docs/design/crypttab-key-link.md.
- Volumes OpenRC's dmcrypt opens (`/etc/conf.d/dmcrypt`, the dump's
  `storage.dmcrypt`) and ugrd's containers (`config.toml`'s
  `[cryptsetup.NAME]`, `boot.initramfs.ugrd`) are crypttab's when
  crypttab doesn't name them: a key file among them gets the temporary
  key and its keyslot in `boot` (Gentoo, gentoo-finish.md GF6a and GF7).
  load refuses a dmcrypt entry whose device the layout doesn't restore,
  whose key file wasn't there or isn't in the backup, and a detached
  header or loop file.  What dmcrypt's `options=` tell cryptsetup of the key
  (`-l`/`--keyfile-size`, `--keyfile-offset`, `-S`/`--key-slot`) makes its
  keyslot as crypttab's `keyfile-size=`, `keyfile-offset=` and `key-slot=`
  do.  Where the dump recorded which slot dmcrypt's key file opens
  (`content.crypttab_key_file`; 2026-12-26), that slot comes back as
  crypttab's does, above, and the new passphrase never takes its cost:
  LUKS2, the first keyslot's that no token holds and no recorded key file
  opened, or, when `key_files` has all the others, the first of those (such
  a file holds the passphrase itself: `gentoo-luks`); LUKS1, the first
  active slot's, or, where that is the key file's, the record's
  `other_iterations`.  With no record: as in the next item.
- The restored keyslots of such a container (as on Manjaro's GRUB-read
  path, and the hook's without a recorded slot) aren't the source's slot
  for slot (a recorded one is, above): without `--key-file`, slot 0 is
  empty once the temporary key is removed, slot 1 is the new passphrase
  (LUKS2: at the cost the rule above gives it on the GRUB-read path, else
  the source's first keyslot's; LUKS1: its PBKDF2
  iterations), and slot 2 the key file at the cost of the source's
  keyslot crypttab's `key-slot=` names, else of its keyslot no token names
  asking for the least memory (LUKS1: cryptsetup's default); with `--key-file`,
  slot 0 is its key and slot 1 the key file.  Functionally the same: the
  passphrase opens it at GRUB, the key file in the initramfs.  A
  `--key-file` holding the key file's own bytes already opens it, so no
  second keyslot is added and the only one is binary: GRUB's prompt can't
  be answered by typing.

The new passphrases may differ from the old ones.  `--key-file NAME=FILE`
gives a container's or encryption root's key from a file instead of a
prompt, for scripted test restores.  A container made with it keeps that
keyslot, and its crypttab key file, once restored, gets one beside it
(unless it opens the container already), as the source had both.

## The JSON as a contract

Once `load` reads it, `dump`'s output is an interface:

- load reads `"format": "bko-holt"` (and `"bko-laydump"`, the same document
  from before the rename) and refuses any `schema` it doesn't know.
- New fields don't change the schema number.  Renaming or removing a field,
  or changing what it means, does.
- The fields load reads are listed in a schema description kept next to
  dump's code and tested both ways: dump's tests check its output has
  them, and load's tests read fixtures made by dump.

### What dump must record first

Gaps found while writing this, to close before load's stages need them.  All
five were closed on 2026-11-05 (bko-holt 0.2.0):

1. **ZFS**: every locally set and received property of every pool and
   dataset (`zpool get`/`zfs get -s local,received all`), with user
   properties and encryption roots.  Today it asks for a fixed list of
   columns, which loses everything else.  It also needs the full vdev tree of
   each imported pool, including log, cache and spare vdevs.
   When `zpool` or `zfs` fails, or runs out of its 10 minutes for a walk
   through the datasets, the dump says so in `storage.zfs.tools.error`, and
   load refuses the layout.  It also refuses one without a pool's vdev tree
   (`zpool status` failed), one with a pool that wasn't imported, whose
   labels alone are on the disks (`commands::unimported_pools`, which the
   dump asks too: exported and destroyed ones, and any while `zpool list`
   gave no answer; not a hot spare's or cache device's label, an imported
   pool's namesake or a pool inside raw volumes), and one with an encrypted
   clone outside its encryption root.
   Each is a warning that is also in the layout's `restore_refused`
   (`Sys::warn_refused`), so `dump` prints it on standard error and
   bko-stick-backup says it before it asks and ends PARTIAL
   (stick-backup.md, "What the dump warns of").  With no ZFS, or a zfs that
   answers, nothing is said.  bko-rescue waits an hour for a bug report,
   whose dump may need up to five such walks.
   Volume groups that LVM can't make or activate ("assemble" above) are warned
   of in the same way since 2027-01-01: what is wrong, that load refuses the
   layout, what to do on the source, and `--leave-out-vg` for when the source
   is gone.  The dump's warning of volumes that weren't active doesn't suggest
   `--accept-empty` for such a group, as load doesn't take it there.  A layout
   from before these warnings loads, or is refused, as it was.
2. **btrfs**: subvolume flags (read-only), properties (compression), and
   qgroups.
3. **XFS**: the external log's device, when there is one.
4. **ext4**: the RAID stride and stripe width hints (`-E stride=,stripe_width=`).
5. **EFI**: the raw device path of each boot entry, so `boot` can recreate
   entries whose device path isn't a plain HD/File pair (dump keeps only
   its text form today).

Already there and enough: LUKS cipher, sector size, KDF and data offset; md
level, layout, chunk, bitmap, data offset and member slots; LVM metadata
with every segment; GPT and MBR tables with every identifier; ext4, XFS and
btrfs geometry and features.

## Out of scope for version 1

`plan` refuses layouts that need any of these, and says which:

- a different number of disks, or a different logical sector size; a disk
  smaller than the source, unless a fit (`--fit-largest PCT`, `--fit
  SRC=PCT|fill`) fits the layout to it;
- LVM cache volumes, RAID LVs and (classic) snapshots, and external
  origins and thin pools on RAID or cache (version 1 builds linear and
  striped LVs, and thin pools on them by lvcreate, with their thin
  snapshots: `assemble`);
- ZFS dRAID and special/dedup vdevs;
- filesystems load can't make: on Linux it makes ext2/3/4, XFS, btrfs,
  f2fs, nilfs2, JFS (not with an external log), bcachefs (on one device,
  unencrypted), FAT and swap, and on the other systems their own (UFS/FFS,
  HAMMER2, BFS, ZFS).  NTFS and exFAT partitions, say a Windows install next
  to Linux, are left empty, and `plan` says so (and refuses to erase one that
  nothing had mounted on its own disk, until `--accept-empty`);
- multipath, dm-integrity and dm-verity devices;
- a PCLinuxOS root on LUKS, LVM or md RAID (its nash image;
  docs/design/pclinuxos.md).

## Testing

The same layers as dump's tests:

1. `plan` and `status` read only: tested on the fake Debian 13 trees
   dump's scenarios already build.
2. Each writing stage: root-only tests on loop devices in throwaway guests,
   like `holt/tests/root_stack.rs`.  Each one builds a layout, dumps it with
   dump, tears it down, rebuilds it with load on fresh loop devices,
   dumps again, and requires the two dumps to agree on every identifier and
   feature (ZFS vdev GUIDs excepted: see "Identity").
3. Whole machines: HoltTest1D (`testvm/holttest1d/README.md`) dumps a
   Debian 13 guest, backs it up with rustic-bko, runs load through `close`
   from the rescue image on blank disks, boots the result, and compares its
   dump, files and boot with the original's.  `testvm/compare` does the same
   with its own Python `recreate()`; load is meant to replace that code, and
   so gets exercised in every compare round.  HoltTest1All does the same
   for a guest of every supported system.

## Code layout

`holt/`, named after an otter's den, is one crate, `bko-holt`, with one
binary:

- the library: the JSON reader and writer, the on-disk parsers and the
  device scanner (`src/`), shared by both halves;
- `bko-holt dump`, the dumper (`src/report.rs` and the probes);
- `bko-holt load` (`src/load/`): `layout.rs` reads the dump, `target.rs`
  scans the disks here and maps source disks onto them, `commands.rs` works
  out every stage's commands, `plan.rs` and `status.rs` are those stages.

One binary, because the halves share the parsers (load checks every write by
reading it back with dump's) and the rescue stick ships one file.  The cost
is that the half that erases disks is also on every machine that's backed
up, which is why `plan` is the default, nothing is written without
`--commit`, and disks in use are refused.

It keeps dump's rules: no dependencies, builds with cargo alone, and
the system's own tools for every write.

## Decisions (2026-11-05)

- load runs the archiver's restore itself, in its `restore` stage, when given
  `--repo`, and never copies file data itself.  Without `--repo` an
  administrator can still prepare the disks and drive the archiver by hand.
  (Changed later on 2026-11-05: at first the restore was to stay outside.)
- It runs on the rescue stick, and on QEMU guests for test restores.
- Version 1 rebuilds the same shape: the same disks, each the same size or
  bigger, with the extra space left unused.  Resizing is version 2's.
- The original identifiers are the default; `--new-uuids` gives new ones.
- `holt/` holds one crate and one binary, `bko-holt`, with `dump` and `load`
  subcommands.  (Changed later on 2026-11-05: at first `bko-laydump` and
  `bko-layload` were to stay two tools.)
- The default target directory is `/mnt/bko-target`, for now.
- `close` runs only when asked (`--through close` is the full run), and an
  imported pool left behind is always warned about (see `close`).
- Logs go to the restored system's `/var/log/bko-holt/`, and on the stick
  to its restore logs too (see "Logs"); not to `/boot`.
- Keys follow how the original system unlocked itself (see "Keys follow the
  original system").

## Decisions (2026-11-09)

- A target disk a little smaller or bigger is taken with `--fit-largest PCT`,
  which resizes exactly one partition per disk, the largest, and leaves every
  other partition, every identifier and every other layer alone (see "Fitting
  a disk of another size").  Without the flag everything is as it was.
- The fit is one pure function of the dump, the targets' sizes and PCT,
  applied once to the dump every stage then works from, so no two stages can
  disagree about the geometry.
- Whether the data still fits is decided from free space, not capacity, with
  `max(1 GiB, 5%)` to spare; figures the dump doesn't have refuse the shrink.
