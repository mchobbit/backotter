# Every btrfs snapshot backed up and restored, unless the user says no

Status: proposed 2026-12-25.  **Stages 1 and 2 agreed by the user
2026-12-25** (relayed), revised the same day after a review; the rest is a
proposal.  Since 2026-12-26 most of stages 1a and 2 is built, and since
2027-01-01 stage 1b; the notes "As built" and [live-first.md](live-first.md)
say where that differs from the plan.  ZFS has its own document,
[backup-all-zfs-snapshots.md](backup-all-zfs-snapshots.md), whose stages come
after these.  Mounted snapshots that share with the live system are designed
in [btrfs-snapshots.md](btrfs-snapshots.md), "Mounted snapshots"; this builds
on them and doesn't repeat them.

Decided by the user, 2026-12-25 (relayed by the coordinating session):

- Every snapshot is saved and restored by default, unmounted ones too, on
  btrfs and ZFS.  Leaving any out is the user's choice, by one simple switch
  if they want, and is never silent.
- The live system is restored first and made sure of; then the snapshots.  If
  one fails, the live system is kept and a clear warning shown.
- There is a space check before the disk is erased.  The backup records each
  subvolume's and snapshot's size for it.
- If not all snapshots fit, load goes on with a clear warning: it keeps some
  space free for the live system, skips the snapshots that would use it,
  prefers the newest, and names the skipped ones before the erase and again at
  the end.  `--no-space-check` turns the check's refusal into a warning.
- A snapshot that fails because the disk is full is deleted; one that fails
  for another reason is kept under its temporary name.
- A read-only snapshot on a `nofail` or `noauto` fstab line isn't live.
- An archiver compares a file's contents with the backup's before it clones
  the file.
- Load keeps the repository's secrets, not the disks' passphrases, in its own
  memory until the snapshots are done ("Keep in memory").
- Later, backups also record the sizes of large folders (last stage).

Everything else here is a recommendation.

## Words

- **Reached**: a subvolume that is mounted, or seen inside a mounted one with
  no other mount over it (`shared::backup_path`).  Every other subvolume, the
  top level (ID 5) too, is **unreached**.
- **Live**: what the restored machine needs to start and work.  The rule is
  under "The live system first".
- **TOP**: the private mount of a btrfs's top level (`subvolid=5,noatime`)
  that load works through.
- **Unit**: what is restored or skipped together: a snapshot with all that is
  nested in it.  The subvolumes of one Timeshift date, one Nobara job or one
  entry of AnduinOS's snapshot manager are one unit: `@` without its `@home`
  is no restore point.
- **Family**: the snapshots of one original subvolume, following parent links
  up to a live one, whichever tool made them.

## What is lost today

| Layout | Now |
|---|---|
| Snapper, `.snapshots` mounted (openSUSE, AnduinOS) or nested in `@` (Garuda, CachyOS) | saved and restored, sharing |
| Snapper, a `@snapshots` subvolume that isn't mounted | lost, with every `info.xml` |
| Timeshift | lost: `timeshift-btrfs/` is in the top level.  Its `info.json` files are in no subvolume, but in the top level itself |
| btrbk | lost, unless its snapshot directory is mounted |
| Nobara's updater (`.nobara-updater/JOB/…`) | lost; its boot entry for going back is dead (nobara.md, gap (a)) |
| MicroOS, Aeon | saved: the slots and each slot's `/etc` are reached |
| Old roots after a rollback (`@old`, Timeshift's previous `@`) | lost; made empty |
| `/var/lib/machines`, `/var/lib/portables`, Docker | saved where nested in a mounted subvolume, else lost |
| Any other unmounted subvolume | lost; made empty with a note |
| A subvolume another mount covers; the top level's own files | lost |

bko-backup is stricter: it refuses the backup over an unreached subvolume
(`uncovered_subvol`), Timeshift's excepted.

## Fix first

1. **The clone check**, in both archivers (rustic-bko's `clone_sources`,
   restic-bko's `NewCloneSources`): they take any file of the right size.
   Patches are being prepared; they are committed on the main machine.
2. **A subvolume whose name has a space** is lost when the top level is
   mounted: `subvol=` keeps the kernel's `\040`, the mount's root doesn't.
   This design always mounts the top level, so it would always meet the fault.
3. `fix/btrfs-subvol-options` (untested) and `feat/btrfs-share-mounted`
   (unfinished), both merged into this branch: finish and test them.

Stage 1 below also repairs a fault of today's: **one failed snapshot stops
load before the boot stage.**  `shared_snapshots` ends in `|| exit` inside the
restore stage, so the thin volumes, raw partitions, the root's own metadata
and the boot loader never come.  All files are there and nothing starts.

## The backup

### One more source per btrfs

The dump adds one row to `storage.backup_sources` for each btrfs that has
something unreached worth keeping:

```json
{"path": "/.bko-holt/btrfs/<UUID>", "from": null, "device": "nvme0n1p2",
 "fstype": "btrfs", "subvol": "/",
 "mount": {"device": "UUID=<UUID>", "fstype": "btrfs",
           "options": "ro,noatime,subvolid=5"},
 "exclude": ["/@", "/@home", "/.bko-backup-snap"],
 "note": "subvolumes nothing mounts, and the top level's own files"}
```

- `exclude` names the topmost reached subvolumes, bko-backup's own folder and
  what the user left out.  So no file is stored twice.
- **No row** where the top level holds only reached subvolumes and the
  directories that lead to them (`has_own_files`, generalised).  Plain Fedora
  and openSUSE backups stay as they are.  An unreached subvolume with nothing
  in it (openSUSE's `@`) is recorded as empty.
- An unreached subvolume *inside* a reached one, hidden by another mount, gets
  its own row at `/.bko-holt/btrfs/<UUID>/<its path>`, `subvolid=` its ID.
- A mounted top level reaches everything: no row.

Why the top level, not one mount per subvolume: Timeshift's `info.json` and
Nobara's `owner.json` lie in the top level itself; it is one mount, not
dozens; and load already knows a top level that fstab mounts.

Why `/.bko-holt/`: an older load leaves that directory out, so it behaves as
it does now.  A path like `/run/bko-…` it would restore as files into the
root.  The path has no date, so the next backup finds each file's parent
there and doesn't read it again.

### Who reads it, and how

| Tool | How |
|---|---|
| Stick | `source open` keeps the top level it already mounts (read-only, no log replay).  A second archiver run, `--as-path` the row's path, is merged into the first, as boot environments' copies are |
| BackShot1 | the same second run, on a private read-only mount; it no longer stops at this row |
| bko-backup | snapshots the unreached subvolumes too (read-only, as the others) and binds them at the row's path.  `uncovered_subvol` goes |
| A user's own rustic-bko or restic-bko run | the row gives the mount command, the path and the excludes |

- **A run of its own** means that a snapshot that can't be read ends that run
  `partial:N`, the file or snapshot named, with the live system's backup whole
  beside it.  The way out is to leave that one out by name.
- **Atimes**: a `ro,noatime` mount changes none.
- **Deleted or changed meanwhile**: bko-backup reads its own snapshots, so
  neither can happen.  Elsewhere BackShot1's `hold_snapshotters` applies; one
  that vanishes is named and counted in `partial:N`.
- The 1000-subvolume and 10 % free limits of bko-backup stay (past them it
  reads live, and says so).

## The restore

### The live system first

Stages: partition, assemble, format, mount, restore, boot, **`snapshots`**
(new), close.  The new stage is listed only where there is something for it,
so other systems' plans don't change.  Boot comes before it so that a full
disk, a fault or a power cut among the snapshots leaves a machine that starts.

**A subvolume is live if any of these holds:**

1. An fstab line or mount unit names it, unless that line has `nofail` or
   `noauto` and the subvolume is a read-only snapshot.
2. The source had it mounted.  Exception: a read-only snapshot that only a
   hand-made mount showed.
3. It is the default subvolume, or the one the default boot entry names
   (`rootflags=subvol=`).
4. It is a transactional system's running slot, its next one, or the last
   working one that health-checker goes back to; or it is nested in one.
5. It is nested in a live one, reached, and not a snapshot in the sense of
   "Leaving snapshots out".  A parent UUID alone doesn't make it one: KDE
   Linux's `/etc` is a writable snapshot with a parent, and is live.
   (`plan_among` counts it as a snapshot; that is about sharing only.)

In doubt a subvolume is live.  Everything else waits for `snapshots`: first
the unreached subvolumes that aren't snapshots (they may be the only copy of
something), then the snapshots.

A live subvolume that is unreached or shares with another (a default slot
waiting for a reboot, KDE Linux's `/etc`) is filled at the end of the restore
stage, under a temporary name like the others.  Its failure fails the stage.
`set-default`, `thin_restore`, `rawpart_restore`, `root_meta_cmds` and the
atimes' listing all come before boot too.

**Transactional systems** (MicroOS, Aeon): boot's checks fail today for any
slot that isn't there (`check_script`, `bls_slots_script`, `hc_script`).  They
look only at live slots now.  The others are checked after the snapshots,
where a boot entry without its slot is a warning.

**The live system is complete** when the boot stage has ended without a
failure, each live subvolume is at its path with the read-only flag and the
default that the plan gives, and `syncfs` succeeds on every target file
system.  The boot stage has its own checks of kernels and entries.  Mounts
aren't checked: boot itself takes some down (all below the target's `/run`).
Load then prints "The live system is complete", writes the event
`live_complete` and **the record**.  Without it no snapshot is begun.  It
can't prove that the firmware starts the machine; the tests do that.

**The record** is `.bko-holt-state` in the top level of each btrfs that the
stage works on, readable by root only: the backup's ID, then for each
subvolume made whole its path and the UUID it has here.  Load's marks are in
`/run` and gone after a restart, and a real name proves nothing, since Snapper
may have used the number again.  Close deletes the record when nothing is
missing.

### The `snapshots` stage

1. Mount TOP, with the compression options of the target's own mounts.  Note
   the times of the top level and of each directory a snapshot goes into.
2. Choose the order ("When not all of them fit").
3. For each subvolume in it:
   - The base is the nearest relative already restored, by parent-UUID links
     in either direction.  So an old root shares with the live one.  Without a
     relative it is made empty and restored in full.
   - Make it as `TOP/.bko-holt-unfinished-<its ID on the source>`, then
     `rustic-bko restore --exact --clone-from …`, as today.
   - Only when that ends without error: remove the empty directory at its
     place, `mv -T`, set its read-only flag, add it to the record.
4. The files beside the snapshots (`info.xml`, `info.json`, `owner.json`,
   openSUSE's `grub-snapshot.cfg`): one run for all, only for units made
   whole, so that Snapper and Timeshift list none that isn't there.  In stage
   1 they come from where today's backup has them (`/.snapshots/N`), and the
   main restore leaves them out, except a live slot's.
5. From stage 3 on, the top level's own files: `restore SNAP:<row's path>
   TOP`, never with `--exact` or `--delete` (the live subvolumes are in TOP),
   with `!X` and `!X/**` for each reached subvolume X.
6. Always, whatever failed: delete the placeholders and the empty `N/` of
   units not made; turn quotas on; put the noted times back; unmount TOP.
   Quota groups go by the ID that each path has here, read now.  Today they go
   by the planned ID, which is wrong as soon as one snapshot is missing.
7. Wipe the secrets ("The repository's secrets").
8. **The boot menu**: where boot ran `grub-mkconfig` and grub-btrfs is there
   (Garuda, openmamba), run it again, since it lists the snapshots it finds.
   If it fails, the old `grub.cfg` and `grub-btrfs.cfg` are put back, with a
   warning.  Other menus (Limine's, openSUSE's) come from the backup.
9. Copy load's log into the restored system again.

A subvolume is deleted deepest first, as btrfs refuses one that holds others.

Boot has changed some live files by now (initramfs, `fstab`).  That is safe,
at the cost of one more copy of them: `--exact` compares every file of a new
snapshot with the backup, and the clone check reads a file before it is
shared.  An mtime check would not do: load edits files and puts their times
back.  The clone check reads each cloned file once more from the target disk,
nothing from the repository; at worst it doubles what `--exact` reads anyway.

**An archiver without the check**: load doesn't pass `--clone-from` at all.
Bases still share, since `--exact` compares everything.  Files that moved
since are written in full, and the plan says so.  How load tells the two
archivers apart is for the session that prepares the patches to propose.

### When not all of them fit

**As built** (2026-12-26): the space check's figures are not measured in mode 2's
order, newest first, but in the order in which load makes the snapshots now
("Why in the order of making").  So stage 1b can't use `adds_bytes` and
`adds_most_bytes` for mode 2 as they are: it needs figures measured newest
first, or another way to foresee what fits.  (Since 2027-01-01 load makes the newest
first where not all may fit, and its warning names every one that may be missing by the
most that each can take then.  As a file that several share may come with any of them, those
are often all: live-first.md, 3.9.)

Per btrfs.  In both modes the unreached subvolumes that aren't snapshots come
first (stage 3).

**The reserve** is what the live system keeps free: 10 % of the file system
made here, at most 50 GiB.  Where that file system isn't smaller than the
source's, also at most half of what the source had free: a restore writes a
little more than the source held, so to reserve all of it would cost a
snapshot on every disk of the same size.  There is no least amount, for the
same reason.  (As built, 2027-01-01, there is one while the snapshots are written: 256 MiB,
or a tenth of a smaller file system.  With less the watch comes too late.)

**The room** is the unallocated space and what is free in data chunks, less
the reserve, less the metadata still to come (twice with DUP), less one
metadata chunk (256 MiB below 50 GiB, else 1 GiB).  A flat 1 GiB would be a
least amount again.  A source with less free than this may still lose one.

| | When | Order | Base |
|---|---|---|---|
| Mode 1 | all `adds_most_bytes` together fit the room | today's, oldest first, so that IDs can be the source's | today's |
| Mode 2 | otherwise | newest first, one at a time | the next newer one of its family that was made; for the newest, the live one |

In mode 2 a unit that reaches the reserve is **deleted, named, and the next
older one tried**.  One snapshot taken while a 50 GiB file existed so doesn't
cost all those before it.  A unit whose lower figure (`adds_bytes`) is over
the room already is named without being tried.

**Mode 1 that reaches the reserve changes to mode 2.**  The unit being made is
deleted.  Those already made are whole and stay.  They are the oldest, though,
and the newest come first: so if a newer one then doesn't fit, the oldest of
them is deleted and the newer one tried again.

**Without figures** (an older backup, or `why` is set): mode 1 if the source's
whole use and the reserve fit here, else mode 2, and the plan says that it
can't tell which will be skipped.

The plan names the units that won't fit, by the estimate; the stage decides
again by the space that is really there, and says so if the two differ.

**Which is newer**: within one tool, by its own order (Snapper's number;
Timeshift's date; for others the subvolume ID).  Between tools the newest one
left of each is compared, and the highest ID wins.  IDs alone would be wrong
after a Timeshift restore, which moves the current `@` in among its
snapshots.  Creation times aren't in the dump, and after a restore are all
that day's.

**IDs in mode 2 are the reverse of the source's.**  That does no harm: load
assigns quota groups by path (step 6), a `subvolid=` in fstab or a boot entry
mostly names a live one, Snapper goes by numbers and btrbk by names and UUIDs.
(Where it names another, as with `noauto`, that one is made before the newest and keeps its
ID: 2027-01-01.)
Timeshift may keep IDs in `info.json` (to check in stage 3).  Only the rule
above is misled at a later restore, where a tool has no order of its own or
two tools are compared: it may then prefer an older one, and names what it
skips.

**While one is written**, load reads btrfs's own counters each second
(`/sys/fs/btrfs/UUID/allocation`; `bytes_may_use` has what isn't on the disk
yet) and stops its archiver when the room is used up, for data or metadata.
A file that holds the reserve would work against this: it turns unallocated
space into data chunks, and metadata then gets none.  What is written within
the second goes into the reserve and comes back with the deletion.  To be
tested on a loop device.

**Never skipped**: what the default boot entry, fstab or the default subvolume
names, since that is live.  A subvolume nested in a skipped one is skipped
with it; one that needs an unmounted subvolume around it is only made after
that one.

ZFS needs the same rule, by `createtxg`; its document must take this up
before its snapshots are built.

### When a snapshot fails

Whether it was room is decided by the space measured, not by the archiver's
message.

| Cause | That one | The others |
|---|---|---|
| No room: the reserve is reached | deleted, `btrfs subvolume sync` | mode 2 |
| Anything else (a damaged backup file, an attribute refused) | kept as `.bko-holt-unfinished-<ID>`, read-only | go on; one based on it takes the next nearest relative |
| Not in the backup | never made, never made empty | go on |

A kept one may be the only readable copy of nearly everything it held.  Its
place keeps Snapper, Timeshift and btrbk from taking it for a good one.
grub-btrfs may list it in the boot menu; the name says there what it is.

- Close still runs.  Load ends with a **new exit status, 7**: "the system was
  restored and is complete; N snapshots were not".  Statuses 0 to 6 and 101
  are taken.  A skipped one gives 7 too; one left out by choice doesn't.
- The end shows, with each name and reason:

  ```
  WARNING: your system was restored and is complete, but 3 of its 14
  snapshots were not:
    timeshift-btrfs/snapshots/2026-11-02_10-00-01 (@, @home): skipped, no room
    timeshift-btrfs/snapshots/2026-11-09_10-00-01 (@, @home): skipped, no room
    .snapshots/12: failed: a file in the backup is damaged; what could be
      restored is in .bko-holt-unfinished-311
  11.9 GiB were kept free for the system.  All 3 are still in the backup.
  "Try again" does only the missing ones.
  ```

- `--json`: `snapshot_skipped` and `snapshot_failed` per snapshot (`path`,
  `cause`, `kept_as`), and `snapshots_missing` in `end`; the plan has
  `snapshots_skipped`.
- A snapshot's own dead boot entry (grub-btrfs, Limine, Nobara's) is named
  with it.

### Doing the missing ones later

**Try again** runs this stage and close, never boot.  What the record names,
and is there with that UUID, stays.  A `.bko-holt-unfinished-<ID>` is made
exact again.  The rest is chosen anew, from the free space now.

**Go on after a restart** now runs the restore and boot stages again, over a
system that may have been in use since.  With the record there, for this
backup, it is `open`, `mount`, `snapshots`, `close`.  Status reads the record
through a read-only mount of the top level, so on an encrypted disk it is
asked again after `open`.

`--through boot` doesn't reach the stage, and the end says so.  A new restore,
to a bigger disk say, begins afresh.  `--no-space-check` changes neither the
order nor the reserve.

### The repository's secrets

Today boot zeroes the disks' key files and every `--wipe-secret` file before
anything of the restored system runs.  bko-rescue passes the repository's
secrets that way, and bko-stick-restore a password typed there, so this stage
couldn't open the repository.  Decided: load keeps them in memory.

| Secret | Comes from | Reaches the archiver after boot |
|---|---|---|
| Repository password | `--password-file` | `--password-file /proc/<load>/fd/N` |
| sftp key | `--ssh-key` | `OPENDAL_KEY=/proc/<load>/fd/N` |
| REST address with its login | `--repo-file` | the archiver's environment, as today |

- **`/proc/<load>/fd/N`** is a file in memory (`memfd_create`, mode 0600).
  Load makes it for one archiver run, after boot's last program has ended, and
  zeroes and closes it after.  Both archivers read a password file by its
  path.  A pipe would do for the password, not for the key: ssh checks the
  file's mode and may read it again.  (Tried here: OpenSSH 10.0's `ssh-keygen`
  reads a key from such a path at mode 0600 and refuses it at the default
  mode.  rustic-bko over sftp is still to be tested.)
- **The environment**: the other `OPENDAL_*` variables hold no secret.  One
  that the user exported (`RUSTIC_PASSWORD`, `AWS_*`) reaches every program
  load starts, today too; boot's programs no longer get the archivers' and
  storage services' variables.  Root can still read load's own first
  environment; no tool of ours puts a secret there.
- **Only when needed**: a run with both boot and something for `snapshots`
  ahead reads the files as the last act before the wipe.  Others keep nothing.
- **In load**: one buffer, locked so that it is never swapped (`mlock`).  Core
  dumps are off already.  Load's children are other programs and get no copy.
  It is zeroed after the last archiver run, before the boot menu, and at any
  other end of load, by a signal too.
- **No other copy**: bko-rescue wipes its files and forgets its copies at
  `keys_done`, as today.  bko-stick-restore has only the file, which its
  second run (`--through close`) still finds as it starts, and zeroes.
- `snapshots` run without boot zeroes the `--wipe-secret` files itself, and
  sends `keys_done` with its own name.  A file not given as `--wipe-secret`
  (bko-holt used by itself) stays and is read by its path, as today.
- **Try again and Go on** are new processes, so the caller asks again.
  bko-rescue's `secrets_wiped` then allows `open`, `mount`, `snapshots`, `boot`
  and `close`: passphrases are asked for before `open`, as today, and the
  Repository step comes before `snapshots`.
- **Texts**: "every key and password *file* is wiped before anything runs from
  the restored system" and `PASS_AFTER_WIPE` stay true.  `wiped_no_next` says
  when the *passwords* were wiped, which is later now: it becomes "The
  passwords and passphrases are wiped, so this restore can't go on from here",
  and no longer covers `snapshots`.  holt-json.md gets dated additions at
  principle 8, `keys_done` and the record of 2026-12-10: load holds the
  repository's secrets until the snapshots are done, and runs after the wipe
  may pass `--repo` and `--password-file` for `snapshots`.

What remains, and was accepted: programs of the restored system run as root
during boot and could read load's memory.  No part of the stage's work can
sensibly come from the repository before boot instead: keeping the snapshots'
data until then needs room on the target and a new archiver command, and an
archiver left waiting holds the same secrets.

### Who calls load

Each has to know the stage, exit 7, or both:

| Caller | Change |
|---|---|
| `rescue/src/app/plan.rs` 838, 843 | `snapshots` in `STAGES` and `GO_ON_STAGES` |
| `rescue/src/app/restore.rs` 2161, 2724 | the wipe rule above; end 7 with exit 7 is Done with the warning |
| the same, 2415 (Install without an entry) | runs boot, `snapshots`, close; asks for the password first |
| `bko-stick-restore` 2548, 2558 | exit 7 and `next: snapshots` give the warning, and its own result says so |
| `bs1-restore` 954, 963; `bko-realworld-1a` 335, 341 | exit 7 is a FAIL, with load's names |
| `ht1.sh` 5336, `ht1-offline.sh` 630 | the stage in their lists.  `ht1-bsd.sh` 2681 only with ZFS |
| `status.rs` 2005 | "complete and booted" is no longer the end |

**Status** shows `snapshots: 3 of 14 missing` with their names,
`next: snapshots` and `all_done: false`, never "every stage is done".

**Three scripts compare the restored files with the backup before boot**
(`bko-stick-restore` 2536, `bs1-restore` 733, `bko-realworld-1a` 318).  The
snapshots aren't there yet then.  So they leave those paths out, save the
backup's listing of them while the password is still there, and compare the
snapshots with that listing after load's end.  (Built: live-first.md, slice 11;
but before load's stage `close`, while the containers are still open.)

### What replaces `NotMade`

`NotMade {Timeshift, NobaraUpdater}` and its notes go.  A subvolume that isn't
restored has one of three reasons, which plan and result print:

- *left out by choice, when the backup was made*;
- *left out by choice, now*;
- *not in this backup* (an older one, or it couldn't be read then).

A snapshot not in the backup isn't made.  An unmounted subvolume that is no
snapshot is still made empty with a note, as today.

## The space check

A stage that can be built and merged by itself.

**Built 2026-12-26** (btrfs_sizes.rs, load/space.rs), without load's
`--fs-snapshots none`.  What building it changed:

- **The backup is asked before anything is refused.**  `live_sure_bytes` alone
  is no lower bound of the restore: it is the source's, and a backup may have
  less (folders left out, files deleted before they were read), which load
  can't tell from the dump.  So where the figure is over the size, load runs
  `rustic-bko ls --json --long` with the restore's own exclusions and adds up
  the files over 64 KiB without holes, hard links once.  It refuses only if
  that sum doesn't fit either, and names the lower of the two.  Where it can't
  ask (no `--repo`, restic, a password to type, a listing that fails), it warns.
  The listing is never run for a restore that the figures say fits.
- **Never refused where something compresses on the target**, by its
  settings or by a mark on one file: "less 10 %" is no bound, as another level
  or kernel may do better.  So the refusal
  planned for a target that compresses isn't built.
- **`live_sure_bytes` counts each file in full**, as the archiver writes each
  out (2026-12-26; it counted each block of the disk once), hard links once; and leaves
  out files of at most 64 KiB, which may go into the metadata.  A walk that ran
  out of time leaves a lower, still true figure.
- **"Adds" is against everything measured before**, of all families in one
  order; "adds most" against the snapshot's base and its clone source.  Nothing yet depends on what load leaves out.
- `only_most_bytes` isn't recorded: it needs the choice of stage 1.
  `seen` and `live` are, as a snapshot no mount shows isn't in a backup yet.
- The refusals' texts are the user's of 2026-12-26: one text for all file
  systems, details at the end.
- **fit.rs** goes by the live system and the snapshots that a backup has, with
  both copies of the metadata, where that is less than `used_bytes`.  Not by the
  live system alone: load still makes the snapshots before the system can
  start, so a shrink they don't fit would fail half-way.  With stage 1, drop
  the snapshots there.
- **Measured** (Fedora 44, 81,000 files, with compressed, reflinked, sparse and
  reserved data and 3 snapshots): 2920 to 3011 MiB by the figures where the new
  disk compresses, 2982 MiB after the restore; 4113 to 4204 MiB where it
  doesn't, 4225 MiB after it (0.5 % over the higher figure).  Reserved space
  comes back as written zeros, so the figures count it.  The walk took 1.4 s.
- Without figures load only warns, from the superblock; it doesn't list an
  older backup.

### What the backup records

Quotas are never turned on.  Where they are on, their figures are recorded as
today but not used: "exclusive" misses what two snapshots share and the live
system no longer has.  `used_bytes` (statvfs) counts the whole btrfs, with its
snapshots.  So the dump measures itself: it walks each subvolume's inode and
extent items (`BTRFS_IOC_TREE_SEARCH_V2`, metadata only), **the live ones
first, then the others in the order load makes them** (`shared::plan_among`
decides both): what the live system may need, then the other snapshots, in the
source's order.
It keeps one bit per 4 KiB of extents already seen (32 MiB of memory per TiB
of data) and a hash of each file's list of extents, with the subvolume it was
first seen in.  `btrfs filesystem du` can't count in an order.

| Field | In | Meaning |
|---|---|---|
| `full_bytes`, `full_disk_bytes` | each subvolume's `space` | its data as files hold it, each by itself, and as compressed on the source; no holes |
| `has_files` | each subvolume's `space` | whether it holds anything but directories (small files and links have no data of their own in the figures above) |
| `adds_bytes`, `adds_disk_bytes` | each not live | of each file the extents that neither the live system nor one before it has |
| `adds_most_bytes`, `adds_most_disk_bytes` | each not live | the whole of every file that load writes: not one with the same inode and extents in the snapshot's base, nor one whose extents a file of its clone source has |
| `only_most_bytes`, `only_most_disk_bytes` | each not live | of these, the files no later one has either |
| `live_bytes`, `live_disk_bytes`, `live_sure_bytes` | the btrfs's `space` | the live system alone |
| `metadata_bytes`, `secs`, `why` | the same | all copies of the metadata in use; how long it took; why something is null |

Not counted as live, since no restore writes it: files that a mount point
hides, files without a name (deleted but open), space reserved past a file's
end, and the parts of an extent that no file refers to any more.

**Why two figures per snapshot.**  `--exact` rewrites whole blobs (about
1 MiB), not 4 KiB blocks, and `--clone-from` shares whole files only.  On
Tumbleweed snapshot 3 held 0.2 MiB of its own on the source and 52.0 MiB after
the restore; the seven wrote 145 MiB together (btrfs-snapshots.md).  The lower
figure is too low; full sizes (7 × 1.1 GiB) are far too high.

**Reflinks and deduplicated files.**  The archiver writes every file out in full.
So what two files of the live system shared, they don't share after a restore, and
both count in full.  A snapshot keeps what it shares with the one it is made from,
file by file, and with the live subvolume that it clones from.  It doesn't keep what
its own files share with each other.  Measured on Fedora 44 (2026-12-26): a file of
954 MiB with three copies by `cp --reflink`, in a snapshot only, took 3.7 GiB.  Until
then the higher figure had such files once, and a restore that ran out of room was
foreseen to fit.  ZFS counts what a dataset's files refer to, cloned and
deduplicated blocks each time, so its figures don't have this fault.

**Why in the order of making** (2026-12-26; it was newest first).  Load makes
those that the live system needs first, then the others in the source's order, and
makes no more once the disk is full.  So each figure is what is written when its turn
comes.  The dump knows no lines of fstab or boot entries that make a snapshot live, so
load's order can differ there.  So each has `made_from`, what the dump took it to be made
from.  Where load makes it from another, it counts the figures of those in between too, but
no more than all its files.  A dump from before 2026-12-31 has no such field, and its
order was the source's.

The higher one can still be too low: a directory that was renamed, in snapshots only (the clone source is the live
system); any renamed directory, with an archiver that has no clone check.  The
reserve holds against those.

`live_sure_bytes` is what the live files take *at least*.  If nothing
compresses on the target: all their data, but not that of files with holes,
whose zeros may come back as holes.  If something does: of that, only extents
compressed with the target's own algorithm, less 10 %, and files btrfs marked
as not compressible.

- **Limit**: 60 s for all file systems together, at idle priority.  Live
  subvolumes come first, so their figures are there soonest.
- If time runs out, the dump isn't root's, or the ioctl fails, the figures not
  reached are null and `why` says so.  A backup never fails for this.
- The fields go in holt-json.md.  Older loads ignore them; a newer one takes
  their absence as "not recorded".  They hold no names, so redaction passes
  them, as it does `used_bytes`.

### The recorded figures or the backup's blob lists

**The recorded figures are the primary ones.**  They cost nothing at the
restore and work without a repository.  The blob lists would give one exact
number, but need a new archiver command and every tree of the backup: the next
step, if tests show the pair too wide.

**Older backups**: if the whole source btrfs (`bytes_used`, or
`uncompressed_bytes` where nothing compresses) and the reserve fit, all fits,
and nothing is read.  That is the usual case, a disk no smaller.  Otherwise
load runs `rustic-bko ls --json --long` over the backup, in a plan too, and
adds up sizes: the live paths, and per snapshot, in the same order, the files
whose path, size and mtime neither the live system nor a newer one has.  That
is `adds_most_bytes` nearly.  It fetches the backup's trees, which the restore
fetches again; on a slow link it may take minutes (not measured).

At the check in the source:

```rust
// Recommended: give this check a progress bar.  With an older backup it
// reads all of the backup's trees, which takes minutes on a slow link, and
// nothing shows meanwhile.
```

### The verdict

**As built** (2026-12-26; load/space.rs, and `live_wont_fit` in holt-json.md),
this differs from the plan below:

- No tag `bko-whole`: load asks the backup's own listing instead, before it
  refuses.
- A ZFS pool can be refused too, by the same two checks.
- The snapshots are named in the order in which load makes them: the newest first,
  since 2027-01-01.
- The refusal's text is the user's of 2026-12-26, not the one below.

Per target btrfs, before anything is written, in a plan and a real run alike.
*Size* is what the file system made here can hold: its devices, divided by
the data profile's copies.  *Need* uses the compressed figures if the target
compresses (`btrfs_forces_zstd`, a compression property, or fstab), else the
uncompressed ones.  *Reserve* and *room* are those of "When not all of them
fit".

| Case, first match | Load |
|---|---|
| `live_sure_bytes` > size, nothing compresses on the target, and the backup is whole | **refuses** |
| live need + metadata + reserve > size | warns: the live system may not fit, and, in a warning of its own that names them, no snapshot will |
| the snapshots don't all fit the room | warns, and names those that may not, newest first |
| else | one line with the figures |
| no figures | warns only if the source used more than the target holds |

- **The refusal must never stop a restore that would fit.**  If the target
  compresses, nobody can say how well, so it only warns.  A backup that left
  something out needs less than the source's figures.
- **A backup is whole** if it has a new tag, `bko-whole`.  The stick,
  BackShot1 and bko-backup set it with their check, when no entry failed and
  nothing was left out.  Today's tags can't tell: a good backup by the stick
  ends with none, and so does a user's own run of the archiver.
- **Load goes on when only the snapshots don't fit** (decided).  Whoever
  started it may be away, and a stopped restore is worse than one without some
  snapshots.  bko-rescue shows the warning before it asks to erase.
- `--no-space-check` makes the refusal a warning (decided), in case the check
  is wrong.  The choice and the reserve stay.
- **Never refused, only warned about**: a backup that left folders out of this
  file system or was partial (the figures are the source's); thin pools; any
  other file system type, where fit.rs's refusal for a shrink stays as it is.
- **How sure**: compression can go either way, reflinked and deduplicated
  files are written apart, and btrfs sets its own space aside.  That is why
  only the sure figure refuses.
- Where the live figure is recorded, fit.rs refuses a shrink neither for
  snapshots' sake nor for room to spare, only below what mkfs.btrfs makes: the
  check here has the last word, and asks the backup.  A tenth of the file system,
  1 GiB at least and 50 GiB at most, should stay free; with less it warns.

**The one new refusal** (for the user to approve; code `live_wont_fit`,
exit 4):

> btrfs UUID (/, /home): the live system's files take at least 412.0 GiB,
> uncompressed, as nothing compresses them here, and the file system made
> here holds 238.5 GiB at most.  They can't fit.  Nothing was written.
> Restore to a bigger disk.

Today's two stay, for dumps without figures: fit's `data_wont_fit` and the top
level's `uncompressed_bytes` problem.

The snapshots' warning, not a refusal (as stage 1's, with the choice above, will
have it; what is built now is under "By itself"):

> WARNING: btrfs UUID: not all 14 snapshots fit.  The file system made here
> holds 119.0 GiB; the live system takes 61.2 GiB, and 11.9 GiB are kept free
> for it.  That leaves 44.9 GiB; the snapshots need 81.4 to 96.0 GiB.  The live
> system comes first, then the newest snapshots that fit.  By the estimate
> these 5 don't:
> timeshift-btrfs/snapshots/2026-11-02_10-00-01: won't fit (…)
> .snapshots/3: is tried, if there is room (…)
> They stay in the backup and are named again at the end (exit status 7).
> `--fs-snapshots none` restores no snapshot at all.

**By itself**: this stage brings load's `--fs-snapshots none` for the
snapshots saved today, so that the option exists.  The order and the reserve
are stage 1's; alone, stage 1 has no figures and goes by "Without figures".
Where not all may fit, load makes the live ones first, then the others, the newest first
(live-first.md, 3.9), and the warning says so:

> btrfs UUID: WARNING: not all 14 snapshots may fit: the file system made here can
> hold 119 GiB; the live system takes about 61.2 GiB, and 11.9 GiB stay
> free.  That leaves 45.9 GiB, and the snapshots need 81.4 GiB to 96.0 GiB.  Load
> restores the live system first, then the snapshots, the newest first; one that finds
> no room is left out, and the next older one is tried.  By the estimate these may be
> missing: .snapshots/9/snapshot (up to 50 GiB), ...  What several of them share counts for
> each, so some of these may be there.  The restore goes on without those, names them at its end and ends with exit
> status 7; they stay in the backup.  Restore to a bigger disk to have them all

## Leaving snapshots out

At the backup (the stick, bko-backup's setup, BackShot1, dump) and at load:

| Option | |
|---|---|
| `--fs-snapshots all` | the default |
| `--fs-snapshots none` | leaves out every snapshot, btrfs and ZFS |
| `--leave-out-snapshots WHAT` (repeatable) | a pattern of the path (`timeshift-btrfs/**`, `rpool/home@hourly*`), or a kind: `snapper`, `timeshift`, `nobara` |

Not `--snapshots`: load's `--snapshot` already names the *backup* to restore.
`--btrfs-snapshots shared|copy` stays; it says how, not whether.

- **What counts as a snapshot here**: a Snapper slot, Timeshift's or Nobara's
  place, or a read-only subvolume with a parent UUID.  Never a live one.  In
  doubt it isn't one and stays in: a received subvolume without a parent, a
  writable copy, an old root.
- **Unmounted subvolumes that aren't snapshots stay in**: they are the user's
  own data.  A pattern can leave one out by name.
- `none` covers Snapper's too, which are saved today, with their `N/`
  directories, so that Snapper lists nothing that isn't there.
- **Recorded** in the dump (`storage.left_out`, and `"left_out": "choice"` on
  each subvolume) and as the backup's tag `snapshots:none`.  Such a backup
  counts as checked, not as partial.
- **Said** by the backup's summary, the plan and the result: "14 snapshots
  left out by choice, when the backup was made".  Load can't bring back what
  the backup left out, and says that too.

## Older and newer versions together

| | |
|---|---|
| Older backup, new load | no row: "not in this backup"; the rest as today, and live first |
| New backup, load since 2026-12-14 | leaves `/.bko-holt/**` out: as today, its notes still say "not in the backup".  But since 2026-12-28 it takes the row for the files themselves, and no longer asks before it erases an unmounted subvolume: for stage 4 to settle ([unreached-subvolumes.md](unreached-subvolumes.md), section 7) |
| New backup, load before that, or an older one with raw volumes in the layout | puts the unmounted subvolumes' files in the root's `/.bko-holt/btrfs`: they take room there, and could fill a small root.  A note in the backup's README |
| Older dump, new backup tools | no row and nothing more: dump and tools ship together |
| Stock restic or rustic | reads it all; a whole restore puts those files in `/.bko-holt/btrfs/UUID` |

The dump stays schema 1: only new keys.

## Cost

| | Figure | From |
|---|---|---|
| First backup | each unmounted snapshot is read and hashed in full.  BigLinux's three: up to three more roots at about 3.5 min each | estimate from biglinux.md (581,846 files) |
| Later backups | a snapshot already saved: directory walk only.  A new one: in full, as each new Snapper snapshot is today | parent.rs matches by path |
| Repository | only contents the live system lacks, and trees | trees: 2.3 MB per backup on Chopin for atimes alone (archiver-flags.md) |
| Restore | 163 s for Tumbleweed with 7 shared, root 5.8 GiB; about 20 s a snapshot | the 163 s measured, the 20 s an estimate (btrfs-snapshots.md) |
| Many or big ones | `--exact` reads the whole base each time.  30 snapshots of a 100 GiB `@home` at 1 to 2 GB/s: about 27 to 54 min | computed |
| Load on a live system | reading only, on private mounts | |

Two fork changes, each a stage of its own, take the last two costs away:

- *Restore*: tell `--exact` which backup path the base was restored from.
  Equal tree IDs are then skipped, not read back.  It weakens the approved
  "always compares", so it needs the user's yes.
- *Backup*: compare a new snapshot with its origin's tree in the same backup.
  Inode, size, mtime and ctime are the same in a snapshot.

## Risks

- **Old secrets come back.**  A file deleted long ago is still in old
  snapshots, now also in the backup, until `forget` and `prune`.  The first
  backup's summary says how many snapshots it holds and how far back they go.
- **The repository's password** is in load's memory while boot runs programs
  of the restored system as root (accepted; "The repository's secrets").
- **Quotas** are turned on after the snapshots, as today, so no limit stops
  one.  If the stage is cut off, quotas are off until Try again.
- **Incremental `btrfs send`**, btrbk's too, needs a new full send: the
  received UUID can't be kept.  Setting it by ioctl would claim something
  nobody checked, so load doesn't.
- **A power cut among the snapshots** leaves `.bko-holt-unfinished-<ID>` and
  the record in the top level.  The system starts; Go on finishes, or the user
  deletes them.
- A snapshot nested in a read-only live subvolume needs that one writable for
  the moment of the rename.

## What stays impossible

Subvolume UUIDs, parent and received UUIDs, creation times and generations,
ctimes.  IDs match the source's in mode 1 for most, never in mode 2 (the plan
says which).  Files that shared parts of their contents on the source share
them only if they are whole copies.

## Stages

Each can be tested and merged by itself.

| | What | Done when |
|---|---|---|
| 1a (built) | **A failed snapshot stops nothing**, in today's order (below) | the tests marked 1a pass on Tumbleweed |
| 1b (built; on main since 2027-01-01, dfebec2f2) | **Live first**, for the snapshots saved today: the `snapshots` stage, the live check and its record, the two modes, the secrets, Go on.  As built: [live-first.md](live-first.md) | the failure tests pass on Tumbleweed, Garuda and MicroOS |
| 2 (built, but for the last) | **The space check**, with the recorded sizes (btrfs and ZFS), the skipped ones named before the erase, `--no-space-check` and load's `--fs-snapshots none` | the estimate tests below give their errors |
| 3 (next) | **Restore of unreached subvolumes**: the row, step 5, `NotMade` replaced.  Build plan: [unreached-subvolumes.md](unreached-subvolumes.md) | BigLinux with a hand-made row |
| 4 | **The dump and the backup tools** write the row: stick, BackShot1, then bko-backup | BigLinux and Nobara end to end |
| 5 | **Leaving out**: the switch at the backup, patterns, kinds, tags, the screens | plan and dump name each one left out |
| 6, 7 | the two fork changes | the same results, less time |
| then | ZFS, its own document | |
| last | **Sizes of large folders** (below) | |

3 comes before 4 so that no released backup holds what no load can restore.
btrfs is complete after 5.

These decisions change: stick-stacks.md D8; biglinux.md Decision 3 (its option
C is this); nobara.md gap (a); bko-backup's `uncovered_subvol`; bs1-backup's
header.  Restore output changes in 1b and 3, so both need the user's approval
and an fsmeta comparison (1b has both, 2027-01-01).

### Stage 1a: the small first part

**As built** (btrfs-snapshots.md, "When a snapshot fails"): all but the reserve
and the watch over the free space.  Those came with stage 1b (live-first.md, 3.9).

The snapshots stay in the restore stage, in today's order.  A failure is noted
instead of ending the stage; the other live steps, boot and close follow.

- **In it**: the live rule (a live one's failure still stops); the temporary
  name and `mv -T`; delete or keep; the reserve and the watch, since boot needs
  room; the end text, the events and exit 7; boot's transactional checks
  lenient for a slot that failed.
- **It keeps the promise** for a damaged backup, a refused attribute, a lost
  connection and a full disk.  **It doesn't** for a power cut, a stop by the
  user or an archiver that hangs during the snapshots: as today, the machine
  then starts only once the stick has run boot.  That is what 1b is for.
- **It avoids** the secrets wholly (all is read before the wipe), the boot
  menu, the second log copy, the record, the new stage's name in the callers'
  lists, and most of the change to the three comparisons, which only leave out
  what is missing.
- **It still needs** exit 7 in every caller that judges load's end, now also
  after `--through restore` (`bko-stick-restore` 2519, `bs1-restore` 687,
  `bko-realworld-1a` 311), and status's line for the missing ones.
- Nothing of it is thrown away: 1b moves the same code behind boot.

### Later: sizes of large folders

Decided by the user; to be designed when its turn comes, after the restore
fixes and the space check.

- At most three levels deep: `/home/anna/Videos` is in, nothing below it.
  Always the first level (`/etc`, `/usr`, `/home`); below it only folders over
  about 100 MB, the rest added up as "other".  Snapshots and other mounted
  file systems are counted apart, so nothing counts twice.
- For people, and called approximate wherever shown.  Hard links, shared
  extents, sparse files and compression keep them from adding up to the space
  in use, so the space check never uses them.
- Open: adding up while the backup reads, or from its finished file list, so
  as not to walk twice; where the figures are then kept, as the dump is made
  before the files are read; and, if a walk is needed, its time limit (the
  reason recorded, never a failed backup).
- Folder names are private: redacted in bug reports and in anything meant for
  sharing, with a test.  The schema goes in holt-json.md; older loads ignore
  it and its absence is accepted.
- Leaving a folder out at the restore isn't approved.  It would be a proposal
  of its own.

## Tests

**Failures for real, then start the system** (HoltTest1, Tumbleweed unless
named; 1a: already in that stage):

- 1a: a data file of the repository damaged that only one snapshot uses, one
  at the base of others: it is kept apart and named, the others are right,
  exit 7; then repaired, and Try again finishes;
- 1a: a target too small for the snapshots: the live system starts, the
  reserve is free, no unfinished one is left.  In 1b also: the newest are
  there, the plan named the missing ones, `snapper list` shows only whole ones;
- one with a big file of its own in the middle: only it is skipped;
- figures made too low by hand: mode 1 changes to mode 2; the newest are
  there, the file system stays writable;
- a disk of the source's size, the source 90 % full, then with 2 GiB free: all
  are made;
- after a small disk: Try again with room freed adds the next ones; a backup
  of that system is restored again;
- a power cut in the middle of the third snapshot: the system starts and is
  used, Snapper makes one with a missing one's number; Go on finishes, runs
  neither restore nor boot, and leaves the new one alone;
- the watch, on a loop device: DUP metadata, a fast disk, a small reserve;
- MicroOS: a slot waiting for a reboot is restored before boot, and started; a
  missing old slot is a warning;
- Garuda: the boot menu lists the restored snapshots; `grub-mkconfig` made to
  fail: the old menu stays;
- KDE Linux: `/etc` is there before boot.

**The secrets**: a program of the restored system, run in boot, finds none in
any file, environment, command line or open descriptor; load's memory after
the last archiver run, and after a stop at each step, holds none; sftp, REST
and a local repository, both archivers; bko-rescue's Try again asks for the
password.

**The estimate against what is really used** after the restore, the error
stated in the document: btrfs without snapshots, with Tumbleweed's eight, with
BigLinux's Timeshift ones, with Snapper and Timeshift together, each also with
`compress=zstd`; a VM image changed in small places; reflinked files; files
hidden by a mount, deleted but open, or reserved past their end; ZFS.  Also
the walk's time with 10, 100 and 1000 snapshots, the 60 s limit reached, and
the `ls` walk over a slow link.  **No refusal** for any backup whose restore
then fits.

**Contents**: fsmeta of every unmounted subvolume against the source;
`timeshift --list` and `snapper list` the same; the top level's own times; a
file changed by boot with its size and time kept, right in every snapshot; a
subvolume name with a space, `[` and a newline; quota limits on the right
paths with one snapshot missing; nothing stored twice (`ls` of the backup); a
second backup reads no unchanged file.

**Units**: the live rule per line, with BigLinux, Tumbleweed, Garuda, MicroOS,
Aeon, KDE Linux and a rollback; both modes against every subset of a small
made-up set (never more than the room, never an older one kept where a newer
one of its size was skipped); the order after a Timeshift restore; each row of
the version table; golden plans change only for `biglinux`, and for systems
with shared snapshots by the new stage.

## Choices

Decided by the user, 2026-12-25 (relayed):

| | Choice | Decision |
|---|---|---|
| 1 | Only the snapshots don't fit | go on with a clear warning; reserve, newest first, names before and after |
| 2 | A way past the new refusal | `--no-space-check` |
| 3 | A snapshot that failed for another reason than room | kept under its temporary name; deleted if the disk is full |
| 4 | A read-only snapshot on a `nofail` or `noauto` fstab line | not live |
| 5 | The repository's secrets while boot runs | kept in load's memory until the snapshots are done |

Open:

| | Choice | Recommended | Needed for |
|---|---|---|---|
| 6 | The reserve: 10 % of the file system, at most 50 GiB, and on a disk no smaller at most half of what the source had free? | yes | 1a |
| 7 | Build stage 1 in two parts, 1a first? | yes | 1a |
| 8 | The limit for measuring: 60 s? | yes, checked by the test with 1000 snapshots | 2 |
| 9 | The text of the one new refusal | settled 2026-12-26 ("The space check") | 2 |
| 10 | Skip reading back equal trees (stage 6)? | yes, but decide with stage 1's times | 6 |
