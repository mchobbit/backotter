# Every btrfs snapshot backed up and restored, unless the user says no

Status: proposed 2026-12-25, not built.  **Stages 1 and 2 agreed by the user
2026-12-25** (relayed), to be built after a separate review; the rest is a
proposal.  ZFS has its own document,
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
4. It is a transactional system's running or next slot, or nested in one.
5. It is nested in a live one, reached, and not a snapshot.

A parent UUID says nothing here: a root after a rollback, and `@` after a
Timeshift restore, have one and are live by 1.  In doubt a subvolume is live.
Everything else waits for `snapshots`: first the unreached subvolumes that
aren't snapshots (they may be the only copy of something, so they get the room
first), then the snapshots, in the chain's order of today (`plan_among`).

A live subvolume that is unreached or is now a shared snapshot (a default slot
waiting for a reboot; `@` when the source was booted into a snapshot) is
filled at the end of the restore stage by the same method as before.  Its
failure fails the stage.  `set-default` moves there with it.  So do
`thin_restore`, `rawpart_restore`, `root_meta_cmds` and the atimes' listing,
all before boot.

**The live system is complete** when load has checked, after boot:

- every stage to boot ended without a failure, for this backup and these
  disks (the marks load keeps already);
- each live subvolume is at its path, a subvolume (inode 256), with the
  read-only flag and default the plan gives;
- each of the plan's mounts is there under the target, and none has turned
  read-only;
- the default boot entry's kernel and initramfs exist and aren't empty;
- `syncfs` succeeds on every target file system, the ESP too.

Load then prints "The live system is complete" and writes the event
`live_complete`.  Without it, no snapshot is begun.  The check can't prove that
the firmware starts the machine; the tests do that.

### The `snapshots` stage

1. Mount TOP, with the compression options of the target's own mounts.
2. Hold the reserve and choose what is made ("When not all of them fit").
3. For each subvolume chosen, in the chain's order:
   - Check the room again.
   - The base is the nearest relative already restored: today's rule, then
     parent-UUID links in either direction.  So an old root shares with the
     live one.  Without a relative it is made empty and restored in full.
   - Make it as `TOP/.bko-holt-new-<ID>`, then
     `rustic-bko restore --exact --clone-from …`, as today.
   - Only when that ends without error: rename it to its place, then set its
     read-only flag.  **So a subvolume with its real name is a whole one.**
4. The top level's own files: `restore SNAP:<row's path> TOP`, never with
   `--exact` or `--delete` (the live subvolumes are in TOP), with `!X` and
   `!X/**` for each reached subvolume X.  Files that lie directly beside a
   snapshot, in a directory of its own (`info.xml`, `info.json`,
   `owner.json`), come last and only for units made whole.  So Snapper
   and Timeshift list no snapshot that isn't there.  The main restore leaves
   `/.snapshots/N/info.xml` to this step.
5. Always, whatever failed: placeholders deleted, quotas turned on, TOP
   unmounted.

Boot has changed some live files by now (initramfs, `fstab`).  That is safe:
`--exact` compares every file of a new snapshot with the backup, and the
clone check reads a file before it is shared.  It costs one more copy of
those files.  An mtime check would not do: load itself edits files and puts
their times back.

**What the clone check costs**: each file that is cloned is read once more
from the target disk; nothing comes from the repository.  That is the figure
the restore prints as cloned, at most the snapshot's size.  `--exact` reads
the whole base anyway, so at worst it doubles that reading.

**An archiver without the check**: load doesn't pass `--clone-from` at all.
Bases still share, since `--exact` compares everything.  Files that moved
since are written in full, and the plan says so.  How load tells the two
archivers apart is for the session that prepares the patches to propose.

### When not all of them fit

Per btrfs; each has its own room.

**The reserve** is what the live system keeps free: 10 % of the file system
made here, but not more than the source had free, and at least 1 GiB.  Under
10 % free bko-backup makes no snapshots and reads the file system live, so the
restored system shouldn't start below that.  The source's own free space caps
it because what fitted a disk has to fit one of the same size.

**The choice** goes through the units newest first, the ones that aren't
snapshots before all others.  A unit is taken if its size fits what is left
above the reserve; if not, it is **skipped, and the older ones are still
tried**.  Not stopping at the first is the user's rule as put to them, and it
helps where it matters: one snapshot taken while a 50 GiB file existed must
not cost all those before it.

- *Size* is `adds_most_bytes` ("What the backup records"), measured in this
  same order.  So the sum over the first N is right for every N, however many
  are left out after them and in whatever order they are then made.
- After a skipped unit K, a later one may hold files it shared with K alone.
  At most that is K's `adds_most_bytes` less its `only_most_bytes`, so that
  difference is taken off the room once, when the next unit is taken.
- **Newest is the highest subvolume ID.**  btrfs gives a new subvolume a higher
  ID than any there, so IDs compare across Snapper's root and home, Timeshift
  and plain ones; every dump has them; no clock is involved.  A unit's is the
  highest of its members'.  Creation times aren't in the dump,
  come from a clock that may be wrong, and after a restore are all that day's.
  The one flaw: what an earlier restore made late (below) has a higher ID than
  its age.

**When it is made.**  In the plan, from the estimate: that names what will be
skipped before the erase.  Again as the stage begins, from the free space that
is really there, now that the live system is on the disk.  If the two differ
the stage says so.

**Then they are made in the chain's order**, oldest of the chosen first, which
keeps the IDs in order.  Bases are found among those made, by the same rule:
the oldest chosen one starts from the live subvolume.

**What is left over is used.**  `adds_most_bytes` is the cautious figure, so
there is often room at the end.  The stage then chooses again among the
skipped ones, from the real free space, until nothing more is chosen.  These
come after newer ones, so their IDs are out of order; the end says so.

**While one is written**, its estimate may be wrong.  Two things hold the
reserve:

- *Data*: an unnamed file of the reserve's size (`O_TMPFILE`, `fallocate`),
  held until the stage ends.  The archiver gets `ENOSPC` at the reserve, not
  at a full disk.  The file is gone if load dies.
- *Metadata*, which no file can hold: load looks each second at btrfs's own
  figures (`BTRFS_IOC_SPACE_INFO`) and stops its archiver when metadata and
  unallocated space together have under 1 GiB left.  Without that btrfs can
  turn the whole file system read-only.

The unit being made is then deleted.  Since the chain begins with the oldest,
going on as before could lose the newest: so from here the stage makes the
rest **one at a time, newest first**.  At the second such failure it ends.

**Without figures** (an older backup, or `why` is set): if the source's whole
use and the reserve fit here, all are made in the chain's order.  Otherwise
one at a time, newest first, from the start, and the plan says that it can't
tell which.

**Never skipped**: what the default boot entry, fstab or the default subvolume
name, since that is live.  Another boot entry of a skipped snapshot is dead
and named with it.  A subvolume nested in a skipped one is skipped with it; one
that needs an unmounted subvolume around it is only taken together with that.

**Told apart**: a skipped unit gives exit status 7, like a failed one.  One
left out by choice (`--fs-snapshots none`) doesn't.

| Again | What is chosen |
|---|---|
| Try again, `--only snapshots` | anew, from the free space now, among all that aren't there under their real names.  Nothing is written if nothing fits.  One that hit the reserve is tried again only if there is more room than then |
| `--through boot` | the stage doesn't run; the end says so |
| A new restore to a bigger disk | everything afresh, by that disk's size; nothing is remembered from the smaller one |
| `--no-space-check` | the same choice and the same reserve; only the refusal becomes a warning |

ZFS needs the same choice, by `createtxg`; its document must take this up
before its snapshots are built.

### When a snapshot fails

| Cause | That one | The others |
|---|---|---|
| No room: it reached the reserve | deleted, `btrfs subvolume sync` | one at a time, newest first; the second time none |
| Anything else (a damaged backup file, an attribute refused) | kept as `.bko-holt-new-<ID>`, read-only | go on; one based on it takes the next nearest relative |
| Not in the backup | never made, never made empty | go on |

A kept one may be the only readable copy of nearly everything it held, and its
name and place keep Snapper, Timeshift and btrbk from taking it for a good one.

- Close still runs.  Load ends with a **new exit status, 7**: "the system was
  restored and is complete; N snapshots were not".  Statuses 0 to 6 and 101
  are taken.  Every caller treats it as not a plain success.
- The end shows, with each name and reason:

  ```
  WARNING: your system was restored and is complete, but 3 of its 14
  snapshots were not:
    timeshift-btrfs/snapshots/2026-11-02_10-00-01 (@, @home): skipped, no room
    timeshift-btrfs/snapshots/2026-11-09_10-00-01 (@, @home): skipped, no room
    .snapshots/12: failed: a file in the backup is damaged; what could be
      restored is in .bko-holt-new-311
  11.9 GiB were kept free for the system.  All 3 are still in the backup.
  "Try again" does only the missing ones.
  ```

- `--json`: `snapshot_skipped` and `snapshot_failed` per snapshot (`path`,
  `cause`, `kept_as`), and `snapshots_missing` in `end`; the plan has
  `snapshots_skipped`.
- **Try again** runs only this stage: what has its real name stays, a
  `.bko-holt-new-<ID>` is made exact again (today's "earlier attempt" branch),
  the rest is chosen anew.  After a restart, `--only open` and `--only
  snapshots` do the same.
- A snapshot's own dead boot entry (grub-btrfs, Limine, Nobara's) is named
  with it.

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
  or kernel may do better.  Refusal text 2 below isn't built.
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
| `adds_bytes`, `adds_disk_bytes` | each not live | of each file the extents that neither the live system nor one before it has |
| `adds_most_bytes`, `adds_most_disk_bytes` | each not live | the whole of every file that load writes: not one with the same inode and extents in the snapshot's base, nor one whose extents a file of its clone source has |
| `only_most_bytes`, `only_most_disk_bytes` | each not live | of these, the files no later one has either |
| `live_bytes`, `live_disk_bytes`, `live_sure_bytes` | the btrfs's `space` | the live system alone |
| `metadata_bytes`, `secs`, `why` | the same | all copies of the metadata in use; how long it took; why something is null |

`space` is an object of its own everywhere, so that the folder sizes of the
last stage fit beside these without changing them.

**Why two figures per snapshot.**  What a restore writes lies between them.
`--exact` rewrites whole blobs (about 1 MiB), not 4 KiB blocks, and
`--clone-from` shares whole files only.  Tumbleweed shows it: snapshot 3 held
0.2 MiB of its own on the source and 52.0 MiB after the restore; the seven
wrote 145 MiB together (btrfs-snapshots.md).  The lower figure alone is too
low; full sizes (7 × 1.1 GiB) are far too high.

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
them in the source's order, so that they get their IDs, and makes no more once
the disk is full.  So each figure is what is written when its turn comes.  The
oldest carries what all the others share: if it is deleted again for a live one,
it frees less than its figure, and more may be missing than the warning names.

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
- The state is the dump's, a little before the files are read; the reserve
  covers that.  bko-backup measures its own snapshots, so there it is exact.
- The fields go in holt-json.md.  Older loads ignore them; a newer one takes
  their absence as "not recorded".  They hold no names, so redaction passes
  them, as it does `used_bytes`.

### The recorded figures or the backup's blob lists

**The recorded figures are the primary ones.**  They cost nothing at the
restore, work on a slow link and in a plan without a repository, and as a pair
they bracket what load's method writes.  The blob lists would give one exact
number, but need a new archiver command and every tree of the backup.  If the
tests show the pair too wide to be useful, that command is the next step.

**Older backups**: first the dump's own numbers.  If the whole source btrfs
(`bytes_used`, or `uncompressed_bytes` where nothing compresses) and the
reserve fit, all fits, and nothing is read.  That is the usual case, a disk no
smaller.  Otherwise load runs `rustic-bko ls --json --long` over the backup
and adds up sizes: the live paths, and per snapshot, in that order, the files
whose path, size and mtime neither the live system nor one before it has.  That
is `adds_most_bytes` nearly, and `only_most_bytes` comes with it, so the
choice works as above.  It fetches the backup's trees, which the restore
fetches again (these runs use `--no-cache`).  On a slow link it may take
minutes; nobody has measured it.  The plan-only run does the same, since its
answer has to be the committed run's.

At the check in the source:

```rust
// Recommended: give this check a progress bar.  With an older backup it
// reads all of the backup's trees, which takes minutes on a slow link, and
// nothing shows meanwhile.
```

### The verdict

Per target btrfs, before anything is written, in a plan and a real run alike.
*Size* is what the file system made here can hold: its devices, divided by
the data profile's copies.  *Need* uses the compressed figures if the target
compresses (`btrfs_forces_zstd`, a compression property, or fstab), else the
uncompressed ones, plus the metadata.  The *reserve* is the one from "When not
all of them fit".

| Case, first match | Load |
|---|---|
| `live_sure_bytes` > size | **refuses** |
| live need + reserve > size | warns: the live system may not fit, and no snapshot will |
| some units aren't chosen | warns, and names each: *won't fit* if it wouldn't by `adds_bytes` either, else *is tried last* |
| else | one line with the figures |
| no figures | warns only if the source used more than the target holds |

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

### Every new refusal, with its text (for the user to approve)

1. Nothing compresses on the target (code `live_wont_fit`, exit 4):

   > btrfs UUID (/, /home): the live system's files take at least 412.0 GiB,
   > uncompressed, as nothing compresses them here, and the file system made
   > here holds 238.5 GiB at most.  They can't fit.  Nothing was written.
   > Restore to a bigger disk.

2. The target compresses (same code):

   > btrfs UUID (/, /home): the live system's files take at least 412.0 GiB,
   > even compressed as on the source, and the file system made here holds
   > 238.5 GiB at most.  They can't fit.  Nothing was written.  Restore to a
   > bigger disk.

3. A ZFS pool with neither compression nor deduplication (same code):

   > zpool rpool: the live datasets' files take at least 412.0 GiB, and the
   > pool made here holds 238.5 GiB at most.  They can't fit.  Nothing was
   > written.  Restore to a bigger disk.

Today's two stay, for dumps without figures: fit's `data_wont_fit` and the top
level's `uncompressed_bytes` problem.

The snapshots' warning, not a refusal (as stage 1's, with the choice above, will
have it; what is built now is under "By itself"):

> WARNING: btrfs UUID: not all 14 snapshots fit.  The file system made here
> holds 119.0 GiB; the live system takes 61.2 GiB, and 11.9 GiB are kept free
> for it.  That leaves 45.9 GiB; the snapshots need 81.4 to 96.0 GiB.  The live
> system comes first, then the newest snapshots that fit.  These 5 don't:
> timeshift-btrfs/snapshots/2026-11-02_10-00-01: won't fit (…)
> .snapshots/3: is tried last, if there is room (…)
> They stay in the backup and are named again at the end (exit status 7).
> `--fs-snapshots none` restores no snapshot at all.

**By itself**: this stage brings load's `--fs-snapshots none` for the
snapshots saved today, so that the option exists.  The choice and the reserve
are stage 1's; alone, stage 1 has no figures and goes by "Without figures".
Until then load makes them in the source's order (btrfs-snapshots.md), and the
warning says so:

> btrfs UUID: WARNING: not all 14 snapshots may fit: the file system made here can
> hold 119 GiB; the live system takes about 61.2 GiB, and 11.9 GiB should stay
> free.  That leaves 45.9 GiB, and the snapshots need 81.4 GiB to 96.0 GiB.  Load
> restores the live system first, then the snapshots in the order in which the
> source made them, till the disk is full.  By the estimate these will or may be
> missing: .snapshots/9/snapshot (won't be there: 4 GiB to 5 GiB), ...  The restore
> goes on without them, names them at its end and ends with exit status 7; they
> stay in the backup.  Restore to a bigger disk to have them all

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
| New backup, load since 2026-12-14 | leaves `/.bko-holt/**` out: as today, its notes still say "not in the backup" |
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
- **Quotas** are turned on after the snapshots, as today, so no limit stops
  one.  If the stage is cut off, quotas are off until Try again.
- **Incremental `btrfs send`**, btrbk's too, needs a new full send: the
  received UUID can't be kept.  Setting it by ioctl would claim something
  nobody checked, so load doesn't.
- **A power cut among the snapshots** leaves `.bko-holt-new-<ID>` in the top
  level.  The system starts; Try again finishes or the user deletes it.
- A snapshot nested in a read-only live subvolume needs that one writable for
  the moment of the rename.

## What stays impossible

Subvolume UUIDs, parent and received UUIDs, creation times and generations,
ctimes.  IDs often match, not always (the plan says which).  Files that shared
parts of their contents on the source share them only if they are whole copies.

## Stages

Each can be tested and merged by itself.

| | What | Done when |
|---|---|---|
| 1 (agreed) | **Live first**, for the snapshots saved today: the `snapshots` stage, the completeness check, the reserve and the choice, the failure rule, exit 7, Try again | the failure tests below pass on Tumbleweed and Garuda |
| 2 (built, but for the last) | **The space check**, with the recorded sizes (btrfs and ZFS), the skipped ones named before the erase, `--no-space-check` and load's `--fs-snapshots none` | the estimate tests below give their errors |
| 3 | **Restore of unreached subvolumes**: the row, step 4, `NotMade` replaced | BigLinux with a hand-made row |
| 4 | **The dump and the backup tools** write the row: stick, BackShot1, then bko-backup | BigLinux and Nobara end to end |
| 5 | **Leaving out**: the switch at the backup, patterns, kinds, tags, the screens | plan and dump name each one left out |
| 6, 7 | the two fork changes | the same results, less time |
| then | ZFS, its own document | |
| last | **Sizes of large folders** (below) | |

3 comes before 4 so that no released backup holds what no load can restore.
btrfs is complete after 5.

These decisions change: stick-stacks.md D8; biglinux.md Decision 3 (its option
C is this); nobara.md gap (a); bko-backup's `uncovered_subvol`; bs1-backup's
header.  Restore output changes in 1 and 3, so both need the user's approval
and an fsmeta comparison.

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
named):

- a target too small for the snapshots: the live system starts, the reserve is
  free, the newest are there, the skipped ones are those the plan named (or
  fewer), exit 7, no `.bko-holt-new-*`, `snapper list` shows only whole ones;
- one with a big file of its own in the middle: it is skipped, older ones are
  made;
- figures made too low by hand: the archiver stops at the reserve, that one is
  deleted, the rest come newest first, the file system stays writable;
- a disk of the source's size, the source 97 % full: every snapshot is made;
- no figures and a small disk: the newest are made;
- after a small disk: Try again with room freed adds the next ones; a second
  restore to a big disk makes all;
- a data file of the repository damaged that only one snapshot uses: that one
  kept apart and named, the others good; then repaired, and Try again finishes;
- a snapshot at the base of others fails: the others are still right;
- the power cut in the middle of the third snapshot: the system starts; the
  stick's Try again finishes;
- metadata short: no snapshot begun, the file system still writable;
- a MicroOS slot waiting for a reboot: restored before boot, and started.

**The estimate against what is really used** after the restore, the error
stated in the document: btrfs without snapshots, with Tumbleweed's eight, with
BigLinux's Timeshift ones, each also with `compress=zstd`; a VM image changed
in small places; reflinked files; ZFS.  Also the walk's time with 10, 100 and
1000 snapshots, the 60 s limit reached, and the `ls` walk over a slow link.
**No refusal** for any backup whose restore then fits.

**Contents**: fsmeta of every unmounted subvolume against the source;
`timeshift --list` and `snapper list` the same; a file changed by boot with its
size and time kept, right in every snapshot; a subvolume name with a space,
`[` and a newline; nothing stored twice (`ls` of the backup); a second backup
reads no unchanged file.

**Units**: the live rule per line, with BigLinux, Tumbleweed, Garuda, MicroOS,
Aeon and a rollback; the choice against every subset of a small made-up set
(never more than the room, never an older one taken where a newer one of its
size was skipped); each row of the version table; golden plans change only
for `biglinux`, and for systems with shared snapshots by the new stage.

## Choices

Decided by the user, 2026-12-25 (relayed):

| | Choice | Decision |
|---|---|---|
| 1 | Only the snapshots don't fit | go on with a clear warning; reserve, newest first, names before and after |
| 2 | A way past the new refusal | `--no-space-check` |
| 3 | A snapshot that failed for another reason than room | kept under its temporary name; deleted if the disk is full |
| 4 | A read-only snapshot on a `nofail` or `noauto` fstab line | not live |

Open:

| | Choice | Recommended |
|---|---|---|
| 5 | Skip reading back equal trees (stage 6)? | yes, but decide with stage 1's times |
| 6 | The limit for measuring: 60 s?  Stage 2 needs some limit | yes, checked by the test with 1000 snapshots |
| 7 | The reserve: 10 % of the file system, at most what the source had free, at least 1 GiB? | yes |
