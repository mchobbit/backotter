# bko-holt load: btrfs snapshots that share their extents

Status: **approved 2026-11-10** (approach A, the chain forward with
`--clone-from`, `--exact` always verifying, as recommended).  Built:
`holt/src/load/shared.rs` and its use in `commands.rs`; rustic_core
0.13.0+backotter.8 / rustic 0.11.4+backotter.9 `restore --exact` and
`--clone-from` (`crates/core/src/commands/restore/exact.rs`); tests
`testvm/compare/exact-rt.sh` and HoltTest1's `HT_SOURCE_PREP` with
`testvm/holttest1d/prep/tumbleweed-snapper.sh`.  Snapshots with a mount of
their own share too since 2026-12-25 ("Mounted snapshots", at the end; its
restore output is not approved yet).

Results, 2026-11-10 on cinqcent: exact-rt.sh PASS; HoltTest1 tumbleweed
with eight snapper snapshots after a rollback (run `bkoexact`) PASS, no
`AlreadyExists` in load.log.  The seven shared snapshots wrote 145 MiB of
data between them (each about 1.1 GiB in full before); their exclusive
sizes, restored (source): 1: 11.2 (0.2), 2: 70.2 (64.0), 3: 52.0 (0.2),
4–7: 3.8–3.9 (0.0–0.1) MiB.  What's left over is whole-file: a file changed
in place on the source that is in neither the base nor the live root is
written again.  Rebuild 163 s, verify 96 s.  Follow-up to
BackShot1's openSUSE Tumbleweed pass (run
opensuse-tumbleweed-20261108-20261110-165711, commit 81922b2).

## The problem

The backup holds a whole machine as the archiver saw it: `/` and everything
mounted below it.  On openSUSE (and on any system that uses snapper with
`/.snapshots` mounted), the snapshots are subvolumes nested in the mounted
`@/.snapshots`, so the backup holds each of them as a full tree at
`/.snapshots/N/snapshot`.  The repository deduplicates them.  The restore does
not.

What `load` does today, on Tumbleweed (root `@/.snapshots/1/snapshot` at `/`,
`@/.snapshots` at `/.snapshots`):

1. `format` makes every subvolume in the source's ID order.  A snapshot is
   made as a `btrfs subvolume snapshot` of its origin, which is still empty
   at that point.
2. `restore` runs one `rustic-bko restore` of the whole tree.  It writes each
   snapshot's files one by one into its subvolume, so each one takes the full
   5.8 GiB, and `snapper list` shows 5.83 GiB exclusive for each.
3. The root is restored twice: once at `/` and again at
   `/.snapshots/1/snapshot`, because that path is the same subvolume seen
   through `/.snapshots`.  The second pass collides with the first, which
   gave 21,850 `AlreadyExists` symlink warnings in
   `/var/log/bko-holt/load.log`.
4. `boot` takes longer for each snapshot (291 s, then 393 s).  Its atime walk
   (`atimes_cmd`, run twice) stats every path under the target, every
   snapshot included.
5. The restore needs room for every snapshot in full.  A machine with many
   snapshots can run out of space where the source never did.

## The approaches

| | (A) Snapshot, then restore the changes | (B) Reflink copy, then restore the changes | (C) Dedupe afterwards |
|---|---|---|---|
| How | After the main restore, each snapshot is made as a `btrfs subvolume snapshot` of a subvolume already restored, then made to match its backup by an in-place restore | Snapshots are made empty in `format`, as today; each is filled with `cp -a --reflink=always` from a restored one, then made to match its backup | Restore as today, then share identical extents (`FIDEDUPERANGE`) |
| Data written per snapshot | Only what differs | Only what differs | All of it, then freed |
| Metadata per snapshot | Shared, except the leaves that differ | Every inode, dirent and extent ref is new: about 0.5 KiB per file, about 100–150 MiB on Tumbleweed | All of it, never shared |
| `snapper list` exclusive | Close to the source's (tens of MiB) | Metadata plus the changes (about 150 MiB+) | Metadata (about 150 MiB+) |
| Peak space | Live data plus the changes | Live data plus the changes, plus the metadata | Every snapshot in full: the same failure as today |
| Time per snapshot | About 20 s (read and hash the existing tree) | Clone plus walk, about 60 s | Write it all, then read it twice |
| Subvolume IDs | The source's if snapshots come after every other subvolume (the usual case); otherwise new IDs | The source's, as today | The source's, as today |
| `parent_uuid` | Each snapshot is a snapshot of the one before it in its family (below) | As today | As today |
| Changes to rustic-bko | `--exact` and `--clone-from` (below) | `--exact` (below) | None, but a dedupe tool, or code for it in bko-holt |

**Recommendation: (A).**  It is the only approach whose result looks like the
source's: snapshots that share metadata as well as data.  It writes the least,
needs the least room, and is the fastest.  It costs two things: a snapshot's ID
can change when other subvolumes were made after it, and its `parent_uuid`
names the snapshot before it instead of the live root.  As far as I know,
snapper, grub2-snapper-plugin, grub-btrfs and limine-snapper-sync all work by
path and read neither value; the build checks this in their sources.  fstab
never names a snapper snapshot.  The times in the table are estimates; the
rehearsal measures them.  (B) is the fallback if exact IDs and parents matter more than
metadata sharing.  (C) still runs out of space where today's restore does,
so it is rejected.  So are btrfs send streams in the backup: they don't fit
rustic-bko's file-level format, and no other filesystem could restore them.

Whichever approach is chosen, the fix for point 3 is the same: the main
restore leaves out every path where a mounted subvolume shows up a second
time.

## Design (approach A)

### Words

- **Alias**: a path in the backup where a subvolume mounted somewhere else
  shows up again, because it is nested in another mounted subvolume of the
  same filesystem, and no mount covers that path.  Tumbleweed:
  `/.snapshots/1/snapshot`, which is `/`.  The same rule as `compare.py`'s
  `btrfs_aliases()`, computed from the mounts `load` itself makes (fstab, with
  a mount that names no `subvol=` or `subvolid=` resolved to the default
  subvolume).  "No mount" means none of any filesystem the backup read
  (`shared::backup_mount_points`: `storage.backup_sources`' paths, else
  fstab's but for swap, `noauto` and bind lines): the backup holds another
  filesystem's files where it was mounted (audit meta-1).
- **Backup path** of an unmounted subvolume: where the backup holds its
  contents.  That is the mount point of the deepest mounted subvolume of the
  same filesystem that contains it, plus the rest of its path, provided no
  other mount covers that path.  `@/.snapshots/2/snapshot`, under
  `@/.snapshots` mounted at `/.snapshots`, has the backup path
  `/.snapshots/2/snapshot`.  A subvolume with no backup path isn't in the
  backup, and is handled as today.
- **Shared snapshot**: an unmounted subvolume with a backup path that either
  - has a `parent_uuid` naming a subvolume in the layout, or
  - sits in a snapper slot, `X/.snapshots/<N>/snapshot`.

  The second case covers snapper's original root (`1/snapshot`, which has
  no parent) once a rollback has left it unmounted.  A subvolume nested
  inside a shared snapshot rules that snapshot out (it falls back to today's
  handling, with a note), unless it is an unmounted one in a snapper slot
  (`restore` step 4).  So does any shared snapshot whose base can't be
  found.
- **Family**: the shared snapshots in one snapper `.snapshots` directory; for
  any other shared snapshot, those with the same origin (`parent_uuid`).
- **Base** of a shared snapshot: the subvolume it is snapshotted from before
  its changes are restored.  In order of preference:
  1. the family member before it, in the order their contents were last
     written (`gen`; consecutive snapper snapshots differ least).  That is
     ID order, but after a rollback, where snapper's old root (`1`) was
     written last;
  2. its origin, if that is restored before it (mounted, or an earlier shared
     snapshot);
  3. for a snapper slot, the subvolume mounted at `X`, the directory that
     holds the `.snapshots`.

  Made in that order too; a snapshot keeps its source ID when nothing
  made before it took a later one.  Families interleave by source ID (each
  member after its base), keeping each family's own order.
- **Clone source**: the restored tree of the family's live subvolume (for
  snapper, the subvolume mounted at `X`).  It is passed to each snapshot's
  restore as `--clone-from`, below.

### Which way the chain runs

A chain from the oldest snapshot forward has one weakness when it starts
from the live root.  A file added after snapshot *j* that is still in the
live root isn't in snapshot *j*−1, so restoring snapshot *j* writes it again
instead of sharing the live root's copy.  On Tumbleweed that means every
package updated since the oldest snapshot.  There are three ways out:

1. **Oldest snapshot in full, chain forward, live root last, made from its
   ancestor** (the BackShot1 session's proposal).  Every file is shared.
   But the live root is mounted at `/` before the restore, and its ID comes
   before the snapshots.  Making it last would mean restoring every
   subvolume through the top level, mounting afterwards, and changing the
   live root's ID.  That rebuilds the stage order for a gain that (3) gets
   too.
2. **Newest first, from the live root, chain backward.**  Every file is
   shared too, but the snapshots are created newest first, so their IDs come
   out in reverse order.
3. **Chain forward from the live root, with `--clone-from` the live root**
   (chosen).  A file that differs from the base but whose contents equal a
   file in the live root is cloned (`FICLONE`) from that file, not written.
   The match uses the content lists in the backup, so nothing is read to
   find it.  That shares whole files, which is what snapper snapshots differ
   by: package files.  IDs stay in order, and the stages don't change.

What (3) can't share is a file that is in neither the base nor the live
root, but is in several snapshots, partly rewritten in each.  Only the first
copy has its blocks shared with later ones.  That is rare outside databases
and VM images, which snapper's default configs leave out of `/`.

### What changes, stage by stage

`format`, for a btrfs with shared snapshots:
- Makes every other subvolume as today, in ID order, with placeholders for
  the gaps.  A shared snapshot's ID is a gap only when a later subvolume
  needs the IDs below it burnt.
- Doesn't enable quotas.  Quotas are switched on after the restore (below),
  so the qgroup accounting doesn't slow down the restore or the snapshot
  creation.
- A mounted subvolume whose origin is a shared snapshot (the root after
  `snapper rollback`) is made as a plain subvolume.  The note says that it
  was a snapshot of `@/.snapshots/K/snapshot`, which is restored later.
- A subvolume nested in one made as a snapshot: btrfs leaves an empty
  directory in a snapshot wherever its origin has a subvolume nested, or
  such a directory, at that moment, and nothing can be made in it.  The
  plan keeps track of them (`Nesting`, `commands.rs`) and removes the one in
  the way with `rmdir`, there or above, with the directories down to it.
  Where the origin's was nested only later there is none, so nothing is
  removed (QA 23).  One above or below the place of a shared snapshot goes
  here too: the main restore makes the directories down to there.

`restore`:
1. Writes `RUN_DIR/restore.globs`: `!ALIAS` and `!ALIAS/**` per alias, and
   `!BACKUP_PATH/**` per shared snapshot (a glob excludes only what it
   matches, not what is below it).  A mount point below an alias (another
   filesystem, or another subvolume, mounted there) is let through again
   right after the alias's line, `MP/**` and `MP`, with `**` first in the
   file (`shared::alias_globs`, audit meta-1).  The main restore then leaves
   each shared snapshot's directory empty if the backup has it, and absent
   if the backup doesn't.
2. Runs the main restore as today, with `--glob-file RUN_DIR/restore.globs`.
3. Mounts the top level (`subvolid=5`) with `noatime`, so that reading the
   existing trees doesn't dirty their inodes.
4. For each shared snapshot, in source ID order, a few steps (`bko-holt
   btrfs-snapshot`, `load/snapshots.rs`, its verbs `make`, `nest`, `fill` and
   `place`):
   - It is made under a temporary name at the top level,
     `.bko-holt-unfinished-ID` (its ID on the source): `btrfs subvolume
     snapshot TOP/BASE`.  If BASE isn't there, because it failed or the backup
     hasn't got it, the one that BASE was made from is taken, and so on, at
     last the live subvolume.
   - A subvolume nested in it (transactional-update's `/etc` in each slot)
     is made in it next.  What the snapshot has in that place goes first.
     The empty directories btrfs left go too (`load/unflag.rs`, "A subvolume
     nested in the live one").
     So does whatever isn't a directory on the way there.  Where the live
     subvolume has a symlink now in the place of a directory, the nested one
     would be made where that leads, and come back as a plain directory.  In a
     snapshot found in its place nothing is removed for that.  With a symlink
     on the way the nested one comes back as a directory then, and a warning
     says so.  With a file there the step fails, and the snapshot isn't made
     exact.
   - `rustic-bko … restore --numeric-id --exact --clone-from
     LIVE_BACKUP_PATH=TOP/LIVE SNAP:BACKUP_PATH` makes it, and what is nested
     in it, exact.
   - Now it is whole, and moves to its place (a rename), where the main
     restore made an empty directory.  It keeps its ID and UUID, and the
     directory it is in keeps its times.
   - If the backup hasn't got it, it isn't made, and a warning says so.
   - Its ID comes out the same where that is possible: while the ID it gets is
     below the source's, it is deleted and made again.  When the next free ID
     is already past it, the snapshot gets the next free ID, and the plan's
     note says `ID 271 on the source, 284 here`.  The next free ID is known
     when the plan is made: it is the highest ID left after `format`, plus
     one.  `format`'s top-level mount is the filesystem's only mount, and
     when btrfs mounts it again it counts from the highest ID that's left.
     Each step checks the ID it got, and says so in the log if it differs
     from the plan's.  "IDs that fstab goes by" (below) has more.
   - Its UUID goes into `RUN_DIR/btrfs.whole`.  When the stage runs again in
     the same session, one that is listed there stays as it is.  One that
     isn't, but is in its place with files, is made exact there: after a
     restart that list is gone, and it may be whole.  So it is never emptied or
     deleted, even if that fails.  One that was left under the temporary name is
     gone on with, so that it keeps what it shares.
5. `btrfs subvolume sync`, where quotas follow, so that what was deleted is
   gone by then.
6. Sets `ro=true` on the read-only shared snapshots.  Nothing writes to them
   after this point.
7. Quotas, if the source had them: `quota enable`, the higher-level qgroups
   (snapper's `1/0`), the assignments and the shared snapshots' own limits.
   A shared snapshot's `0/ID` uses the ID it has here, asked for when the step
   runs.  Then one `quota rescan -w`.  Every other limit waits for `boot`.
8. The atime list (`atimes before`), pruning the read-only shared snapshots.
   They can't change, so they don't need to be walked.

`boot`:
- Its atime walks prune the same paths.  This takes away point 4's growth.
- Its read-only loop skips the shared snapshots, which are already
  read-only.
- At its end it sets the quota limits, with the top level mounted for that.
  Files that share blocks on the source (reflinks, deduplicated files) are
  written in full, so they can count for more here, and the restore would stop
  at a limit ("Disk quota exceeded").  A limit that the files take up already is
  set all the same, and a warning says so: btrfs accepts it, and then refuses
  every write there.
- Without shared snapshots, or without `--repo`, full quotas go on here too, before
  the limits.  Simple quotas have their groups and members from `format`, as
  they count only what is written while they are on.
- So that a stage can run again, `restore` first takes off all limits that an
  earlier attempt set, and `boot` those that it sets itself.

snapper's `info.xml` files sit in `@/.snapshots/N/`, outside the snapshot
subvolumes, so the main restore puts them back as before.  Nothing special
is needed for them.

Which snapshots are shared depends on the layout and `--btrfs-snapshots`
only, never on `--repo`: each stage may run on its own (`--only`, as
HoltTest1 runs them), and `format` must leave out what `restore` will make.
Without `--repo` the plan's notes say so, and which paths a restore by hand
leaves out (the aliases); restoring by hand, give `--btrfs-snapshots copy`,
and `format` makes the snapshots for a restore in full.  A `--snapshot
ID:PATH` (a backup of a source mounted at PATH) puts each snapshot's path,
and `--clone-from`'s, below PATH.

New option: `--btrfs-snapshots shared|copy`, default `shared`: for snapshots
with a mount of their own too ("Mounted snapshots").  `copy` is
today's behaviour, aliases left out.  It's for a stick whose rustic-bko
predates `--exact`, or a layout this design gets wrong.  With `shared`, the
`restore` stage first checks that `rustic-bko restore --help` lists
`--exact`.  If it doesn't, the stage refuses before writing anything, and says
to use `--btrfs-snapshots copy`.

### rustic-bko: `restore --exact`

Today a restore over a tree that is already there has three problems.  It
writes into a file in place, which corrupts the file's other hard links.  It
sets every node's metadata unconditionally: each `chown` or `utimensat`
dirties the inode, so btrfs copies every metadata leaf and nothing stays
shared.  And it leaves the destination directory's own metadata alone unless
the target is fresh.  `--exact` (rustic_core 0.13.0+backotter.8, rustic
0.11.4+backotter.N) makes the destination exactly the node tree, writing
only what differs:

- It implies `--delete` and `--verify-existing`.  A file whose size and mtime
  match is still read and compared, blob by blob.  At 1–2 GB/s that is about
  5–10 s for Tumbleweed's 5.8 GiB, which is what makes "same size and mtime,
  different contents" safe.
- An existing regular file with more than one link is first replaced by a
  reflink clone of itself (`FICLONE` to a temporary file in the same
  directory, then renamed over).  The clone still shares its extents, and no
  write can reach the other names.  The metadata pass then makes the links
  the node tree has.  Where reflinks aren't supported, the file is removed
  instead.
- Metadata is set only where it differs from what's there: owner, mode,
  atime and mtime, extended attributes (the SELinux label among them), ACLs
  and flags.  A flag that would block a change (`i`, `a`) comes off first,
  and is put back if the node has it.
- The destination directory itself gets the node's metadata.  Here it is the
  snapshot subvolume's root directory.
- Symlinks, special files, and entries of another type: replaced, as the fork
  already does.  An identical symlink stays.

`--clone-from SNAPPATH=DIR` (usable with `--exact` only).  Before the
restore, rustic-bko walks the backup's tree at `SNAPPATH`, which is metadata
only, from the cache.  It maps each regular file's content list to its path
under `DIR`.  A file the restore would write whose content list is in the
map is instead cloned whole from `DIR/PATH` with `FICLONE`, then given its
own metadata.  `DIR` must hold `SNAPPATH` as restored, unchanged since:
here, the live root right after the main restore, before `boot`.  A clone
that fails (for example a file that has changed size) falls back to writing
the file.

None of this needs ordering in rustic-bko.  The order lives in bko-holt's
plan.

restic-bko is unchanged.  `load` restores only with rustic-bko, and this flag
is restore-side, so node parity and cross-restores aren't affected.

## Known differences from the source

These belong in `compare.py`, `bs1-manifest` and the layout comparison as
expected differences, not failures:

- A shared snapshot's `parent_uuid` names its base, not the source's origin.
  The first in each family usually keeps the source's origin.
- A shared snapshot's ID differs from the source's when a subvolume after it
  was made in `format`.  The plan notes which.
- After a rollback, the mounted root has no parent.
- ctime, as for every restored file.
- ~~The mount-point directories inside the live root that the backup held
  only through its alias (Tumbleweed's `/.snapshots`, `/home`, `/var`,
  … under their mounts) get their times from the mount stage's `mkdir`, as
  on every system without such an alias.~~  Since stick-stacks.md E4
  (2026-12-10) the restore lets those directories through again from the
  alias (`Plan::alias_mount_point_globs`, `**` first in the glob file),
  so they get the source's mode, owner, times and extended attributes; on
  a system without such an alias the backup has no record of them and they
  keep the mount stage's `mkdir`'s.  compare.py's backups leave the aliases
  out.  Since 2026-12-15 their contents come with them (`DIR/**`, and after
  it any exclusion below DIR again, `shared::excluded_again`): what the
  subvolume itself holds under the mount, which only the alias shows
  (MicroOS's booted slot's own `/var` and `/usr/local`, written by
  transactional-update before `@/var` and `@/usr/local` covered them;
  HoltTest2 microos lost 19 `/usr/local` directories without it).

## Onto another filesystem

`load` always restores btrfs onto btrfs today.  A future way of restoring
onto XFS or ext4 (a `--reformat`) can't keep snapshots.  Its plan must say
plainly that it drops them, name them, and leave them out of the restore,
rather than restore them as directories.

Built with `--reformat MOUNT=TYPE` (`reformat.md`, 2026-11-14): its plan
names each snapshot and alias of the reformatted btrfs, and the restore's
`--glob-file` leaves them out.

## Tests

- **Unit tests** (`commands.rs`): aliases, backup paths, which subvolumes
  are shared snapshots, bases, and ID assignment.  Synthetic layouts cover:
  plain Tumbleweed; several snapshots; a rollback (root `5/snapshot`, ID
  after the snapshots, with the unmounted `1/snapshot` from before it); a
  subvolume made after a snapshot (so the ID moves); a `/home` snapper
  config; a qgroup limit on a snapshot; read-only and read-write snapshots;
  a subvolume nested in a snapshot (falls back); `--btrfs-snapshots copy`;
  no `--repo`.
- **Golden plans**: `tumbleweed/plan.txt` changes (its snapshot 2 is shared,
  ID 265, exact).  A new corpus entry, `tumbleweed-snapper`: a real dump of
  the Tumbleweed guest after several snapshots and a `snapper rollback`.
  It is collected as `holt/tests/corpus/README.md` says, and blessed with
  `BKO_HOLT_GOLDEN=bless`.
- **rustic-bko**: tests in rustic_core for `--exact`: hard links broken,
  then remade; same size and mtime but different contents gets fixed; a
  restore over an identical tree changes nothing (no write and no inode
  change, checked by ctime); destination metadata; immutable files;
  `--clone-from` clones a file added since the base (checked with
  `FIEMAP`: the same physical extents as the source file) and writes one
  whose content list isn't in the map.
- **QEMU rehearsal** on Chopin or Cinqcent, under `cmp-run.sh` reservations,
  in RAM: the Tumbleweed guest in a `--keep` overlay, given about five
  snapshots (zypper changes and `snapper create`) and a rollback, then a
  HoltTest1-style round trip.  It passes when:
  - `snapper list` on the restored guest shows each snapshot's exclusive
    size within a small factor of the source's (tens of MiB, not GiB);
  - `btrfs qgroup show` agrees;
  - `load.log` has no `AlreadyExists`;
  - the file comparison passes, with the differences listed above;
  - the restored guest boots, and `snapper rollback` to a restored snapshot
    still works.
- **BackShot1** on the Thinkpad's Tumbleweed install, if the user wants it
  after the QEMU pass.

## Open questions for the user

1. Approach A, accepting new IDs in the rare case and `parent_uuid` pointing
   at the previous snapshot?  Or approach B, which keeps both but leaves about
   150 MiB+ exclusive per snapshot?
2. `--exact` always verifies existing contents (about 5–10 s per snapshot on
   Tumbleweed).  Keep that, or trust size and mtime by default?  Trusting is
   faster, and slightly less safe.
3. A snapper slot with no parent (the original root, after a rollback) is
   treated as a shared snapshot of the live root.  On restore it gains a
   parent it didn't have.  Acceptable?
4. Which way the chain runs: forward with `--clone-from` (recommended), or
   newest first (every file shared, but snapshot IDs in reverse order)?

## Mounted snapshots (built 2026-12-25; the restore output is not approved yet)

A snapshot can have a mount of its own: an fstab line, or a mount somebody made
by hand (a Timeshift snapshot at `/mnt/old`).  Before this, `format` made it
empty and the main restore wrote all of its files, sharing nothing.  Now the
`restore` stage makes it from the live subvolume, as it makes an unmounted
one, so the two share what is the same in both.  Where that would cost the
snapshot an ID that something goes by, it is **filled in place** instead.

`--btrfs-snapshots copy` still gives the old way for all of them.

### Which snapshots

A mounted subvolume M is made as a snapshot if all of this holds.

1. *The tree is fstab's* (`fstab_tree`), and M isn't at a place the system
   needs to start (`for_the_boot`: `/`, `/usr`, `/etc`, `/boot` ...).
2. *Its own record says that it is a copy.*  It is read-only (the btrfs
   property, not a mount option) and linked to another subvolume by
   `parent_uuid`, either way; or it lies where Timeshift keeps its own,
   `timeshift-btrfs/snapshots/NAME/@...` (those are writable).  A
   `parent_uuid` alone proves nothing: a live `@home` has one after a rollback.
3. *A live subvolume is related to it* and mounted where the backup has it.  It
   is the nearest one by `parent_uuid` links, either way, also through
   subvolumes that load doesn't make.  What is at `/` is always live.
4. *The backup has all of its files at one place*: `storage.backup_sources`
   has it there, nothing hid it, and fstab mounts it once.
5. *Nothing lies in it*: no nested subvolume, no mount.

If only (3), (4) or (5) fails, or two subvolumes have the same UUID, M is
restored as a full copy, and a note gives the reason.  If (1) or (2) fails, M is
live and nothing changes.  A writable copy (`/srv/test` of `/srv/prod`) is live
too: somebody works in it.

### What the stages do

- `format` leaves M out.  It keeps M's ID free where it can (a placeholder, as
  for unmounted ones).
- `mount` makes M's mount point, and mounts M only if it is there already: an
  earlier `restore` made it, and the rescue system was restarted since.  So
  `--only mount`, Try again and a restart need nothing special.  `status`
  doesn't count M as missing before it is made.
- `restore`:
  1. The main restore leaves out `MP` and `MP/**`, so nothing is written into
     the directory below the mount.
  2. The filled ones come first, as others may be made from them.  Then all other
     snapshots in the source's ID order, mounted or not, live or not, by the same
     steps.
  3. The read-only property, the default subvolume and quotas, as for
     unmounted ones.
  4. Each is mounted where the source had it.  `boot` and `close` find it
     there.
- The plan says if the ID changes, and gives the old and the new one.

**Filled in place.**  M keeps its ID if nothing that is made before it
takes a later one.  If M would lose it, and one of these goes by it, or may, M is filled
in place:
- a line of fstab with that `subvolid=`;
- a mount that no line of fstab made (what made it is unknown);
- the default subvolume;
- a qgroup of M's with a limit, or in another qgroup.

`format` then makes M and `mount` mounts it, as any subvolume.  The main restore
leaves out `MP/**`, and `restore --exact --clone-from` fills it.  M then shares
only whole files that are the same in both, and no metadata.  A note says so.
There is no option for it.

### Three examples

| Source | Before | Now |
|---|---|---|
| (a) Timeshift's `.../@` on an fstab line at `/mnt/old` | made empty; all files written | a snapshot of the root, made exact, then mounted; with `subvolid=` in the line and an ID that can't be kept, filled in place |
| (b) a read-only snapshot of `@home`, mounted by hand | made empty; all files written | a snapshot of `@home`; filled in place if the ID can't be kept |
| (c) the root is itself a snapshot, after a rollback | in the main restore | the same: it is at `/` |

### What is live, and what may fail

The live system must be complete.  A snapshot that isn't a part of it, and fails,
must not cost it.

All snapshots are made in the source's order, live or not.  So each is made from
what it was taken of, shares the most, and keeps its ID where that is possible.
(For two days load made the live ones first.  That could need three times the room,
450 MiB instead of 150: a live copy of an old snapshot shares with that, not with
`@home`.  The user chose the simpler way on 2026-12-26.)

**A live one that finds no room.**  Load then deletes other snapshots, and tries the
live one again after each:
- *Only those that aren't live and that this run made*, or tried and couldn't finish.
- *The oldest first*, by the ID on the source: the newer ones are worth more.  One
  after the other, with `btrfs subvolume sync` after each, until the live one fits.
  One that shares nearly all its files frees next to nothing.  That is expected, and
  the next one goes.
- *Never* one that a live one still to be made, or this one, is made from or
  clones from.  That is mostly the newest one before it.  So a live one may still not
  fit though the disk has old files that it could do without.  (Load makes no
  snapshot that has another nested in it: that one is a full copy.)
- One whose ID a line of fstab goes by, or that is filled in place, is emptied, not
  deleted.
- Each is named as it goes and again at the end, as skipped for want of room.  The
  run ends with 7.  They are still in the backup.
- After that no other snapshot is made on that btrfs, but for those that a live one
  is made from.  If one of these finds no room, others go for it in the same way: a
  live copy would need that room itself.
- If nothing is left to delete, the stage fails.  It names what it deleted, and says
  to use a bigger disk, or, where an earlier run made some, to delete those by hand.

*What counts as made by this run.*  Each snapshot that this run of the `restore`
stage made whole is in `RUN_DIR/btrfs.made`.  The stage starts without that file.  A
snapshot that was whole before the stage began isn't in it.  Nor is one that was
found in its place with files, after a restart for example.  Neither is ever deleted.
A second run on a disk that is too small can therefore fail where the first, had it
got that far, would have deleted old ones.  Then delete some of them by hand, or take
a bigger disk.

**What this gives up:**
- On a disk that is nearly full, old snapshots may be written and then deleted again.
  That costs time and wear.
- A run that is interrupted may have made old snapshots, but not yet every live one.
  The system may not start then.  Run the stage again: it goes on from there.

Live is:
- what is mounted where the system needs it to start, whatever its record says;
- the default subvolume, also where it is filled in place;
- a transactional system's slots that it needs: the one that ran, the next one,
  and the one health-checker goes back to;
- on another system whose tree isn't fstab's (SteamOS, ABRoot ...), every
  snapshot, as any of them may be a slot.  On KDE Linux, only the writable
  ones: `/etc` and its older versions;
- a writable copy of a live subvolume that neither snapper nor Timeshift made,
  mounted or not: a container's or a virtual machine's, for example;
- a mounted snapshot that may be a part of the system (a read-only `/srv/www`).
  It is filled in place.  That is so without a line in
  fstab too, as a systemd unit may mount it: the dump doesn't record the units;
- a snapshot that a line of fstab without `nofail` and `noauto` mounts, wherever
  that is, also below `/mnt` or `/media` (the user, 2026-12-26), and whether or not
  it was mounted at the dump (`Plan::needed`).  Such a line stops the start if its
  subvolume isn't there.  The same goes for a snapshot in which such a one is
  nested.  Below `/mnt`, `/media`, `/run` and `/tmp` it is still made as a
  snapshot; elsewhere it is filled in place;
- a snapshot that holds the source of a bind mount in fstab, if that line has
  neither `nofail` nor `noauto`.

Not live is any other read-only snapshot that nothing mounts, or that snapper made.
Nor is a mounted one if it is read-only, or Timeshift's, and its line has
`nofail` or `noauto` (the user, 2026-12-25); or if it has no line and is below
`/mnt`, `/media`, `/run` or `/tmp`.

If a live one fails, the stage fails, as for any live subvolume.  The text and the
`failed` event name the snapshot, and the line of fstab that needs it, by its place.
They also say what to do: run the stage again, which goes on from there; or take a
bigger disk.

**The system must start.**  At the end of the stage a subvolume is there for each
line without `nofail` and `noauto`, also where it, or the snapshot that it is nested
in, isn't in the backup: an empty one then (`btrfs-snapshot ensure`, before the
read-only flags are set).  If none can be made, the stage fails.

What a live one is made from isn't live for that alone: if the base failed, the
live subvolume takes its place.

### When a snapshot fails

`Cmd::late` marks the steps of each snapshot, and `Late::is_live` the live ones
(`load/late.rs`).  What follows is of those that aren't live.  This is stage
1a of docs/design/backup-all-snapshots.md, without the reserve and the watch
over the free space: the user hasn't settled their values yet.  Their place is
`late::Run::state`.

- The stage goes on with the next snapshot, and `boot` still runs.
- *Nothing else is made until all snapshots are* (`Run::owed`).  Every new subvolume
  takes the next ID.  A copy of what failed, or an empty subvolume in its place,
  would take the ID of the next snapshot, and a line of fstab with that `subvolid=`
  would mount the wrong one.  So what failed stays as it is, under its temporary
  name, with its ID.  Only if the disk is full is it deleted at once.  The rest of
  this list comes after the last snapshot.
- *What is left of it* (`btrfs-snapshot aside`).  If the disk is full, the failed
  one is deleted.  If it failed for another reason, what could be restored stays
  under the temporary name, read-only.  That is `.bko-holt-unfinished-ID`; or, where the
  source has a subvolume whose name starts so, left by an earlier restore,
  `.bko-holt-unfinished-2-ID`, `-3-ID` and so on (`free_prefix`).  The run says how to get there (mount the
  btrfs with `-o subvolid=5`), that it takes up space, and that it may be
  deleted.
- *Only what load made and didn't finish is deleted or emptied*: what has the
  temporary name and isn't listed as whole, and in a snapshot's own place what
  `fill` began when it was empty (`RUN_DIR/btrfs.begun`).  One that is whole but
  can't be moved to its place stays under the temporary name, and the run says
  that it is complete.  One that was found in its place with files stays there.
  What is nested in a deleted one goes with it, found by walking it, not by
  reading what a btrfs command prints; but not if it is a snapshot of its own
  that is whole.
- *Nothing in its place can be taken for a good one.*  Snapper's `info.xml`
  beside it goes: without it snapper doesn't list it.  It is in the backup, and
  a later restore of the snapshot brings it back.  The run names each file that
  it deleted.  One with a mount leaves an empty subvolume in its place, so that
  fstab's line for it still mounts and the system starts.
- *Timeshift's `info.json`* tells of the `@` and the `@home` of a snapshot.  It
  goes only if neither is there and none is still to come.  Otherwise it stays,
  and the run says that Timeshift still lists that snapshot.  Timeshift then
  restores the subvolumes that it finds.  Without the file it would take the
  snapshot for a broken one and delete all of it, the good subvolume too, the
  next time it makes one (its source: `SnapshotRepo.remove_invalid`,
  `restore_execute_btrfs`).
- *A full disk ends the snapshots of that file system.*  "No space left" and a
  full quota count.  Those not begun are skipped, and named.  Snapshots of
  another btrfs go on.
- *It is named* as it fails and again at the end of the run, with the cause and
  the temporary name.  The names are kept in `RUN_DIR/snapshots.failed` until a
  restore, format or partition stage runs, and in memory, in case that file
  can't be written.
- *A second try* goes on with what is under the temporary name, or starts from
  the base again, so the snapshot shares as much as at the first try.  One that
  is filled in place deletes what an earlier try had kept of it; if it can't, a
  warning says so, and the snapshot is complete all the same.  The same for the
  copy (`...-copy`) that a stopped `aside` left.
- *By hand*, from the plan's text: the note of a snapshot's first step has the
  `aside` command.  If one of its steps fails, run that once all are made.  With
  `BKO_HOLT_SNAPSHOT=free` it makes room for a live one, at any time.
- *Each step makes sure* that the btrfs with the right UUID is mounted where it
  works.  If the source's old disk, with the same UUID, is mounted too, the kernel
  gives the new one another UUID for the moment.  The step then goes by the one on
  the disk (`metadata_uuid`).
- *Exit status 7* (`EXIT_SNAPSHOTS`), if the run's stages include `restore`,
  also when an earlier run did the restore: the live system is restored, not all
  snapshots are.  A run without it, `--only close` for example, names them and
  ends with 0.  Under `--json`, `failed` has the code `snapshots_failed` and
  lists them.
- *`boot` comes first.* Until `close` has run after `boot` (or the tree was
  unmounted by hand then), the restore stage counts as done, so `--through
  restore` and then `--through close`, as the stick does it, restores nothing
  twice before the system can start.  From then on status says that the restore
  is partly done, with the names, and that `all_done` is false.  Try again, or
  the same load with `--through close`, runs `restore`, `boot` and `close`
  again.  Whole snapshots stay as they are.
- *The scripts that call load go on after 7* (`load_through` in `bko-stick-lib`
  and `bs1-common`): boot and close run, and the comparison with the backup
  leaves out the places that status names (`snapshots_missing`: `at`, `gone`,
  `kept_at`).  Then `bko-stick-restore` says `RESULT: PARTIAL` with the names and
  ends with 5; `bs1-restore` and `bko-realworld-1a`, which are tests, fail with
  them.  If status can't name them, a difference may be theirs: the scripts say
  so, and don't call the restored files wrong.
- *Running the stick's restore again* goes on where it was only in the same boot,
  and only if load has no container to make anew (no LUKS2 header was kept).
  Otherwise it erases the finished system and starts over.  The end of the run
  says which of the two it is.
- *A boot entry for it* (MicroOS and Aeon: an old slot) is a warning in the boot
  stage's check, not a mismatch, whether nothing or an empty subvolume is in the
  slot's place.
- A snapshot that the backup hasn't got is no failure ("What the backup hasn't
  got").

Limits:
- After a restart the lists of whole and begun ones are gone.  A mounted snapshot
  that an earlier run left half made in its place is then taken for one that may
  be whole: it is made exact again, but if that fails it stays, and the run says
  that it may not be complete.
- What isn't marked still ends the stage: the live system's own steps, and
  switching quotas on.
- An empty subvolume takes up the IDs before its own only if a line of fstab goes by
  it.
- Each deletion for a live one starts its restore again.  With many small snapshots
  that can take hours.
- Old snapshots may leave the boot stage too little room: there is no reserve yet.
- What a live one is made from is never deleted for it, though that could be once the
  live one is begun.
- By hand, `aside` with `BKO_HOLT_SNAPSHOT=free` may fail on a read-only snapshot.

**If the snapshots move to a stage after `boot`** (stage 1b), the steps can move
as they are, but the live tree has changed by then: `boot` writes fstab,
crypttab, the initramfs, the boot loader's files and `/var/log/bko-holt`.  A
changed UUID keeps a file's size, so `--clone-from` could take such a file for
the backup's.  Then load must always read back what an archiver without the fix
below cloned.

### IDs that fstab goes by

A line of fstab, or a boot entry's `rootflags=`, may have `subvolid=ID`.  Load doesn't
rewrite that.  So, for both ("line" below):

- One that failed, or found no room, keeps its ID: what has it stays in its place,
  empty.  The next run restores the files into that subvolume.  That is so also
  where nothing mounts it at the restore (`nofail`, not mounted at the dump).
- If the disk is full before its turn, an empty subvolume takes the ID in its turn.
- The plan gives such an ID to no other subvolume.  If a snapshot can't have its own
  (one with a higher ID was made before it), a note says so and what to write there:
  the line finds nothing to mount.  A mounted snapshot is filled in place then, and
  keeps the ID.
- Once all are made, a step looks whether each has the ID that its line goes by
  (`btrfs-snapshot id`), also where the plan knew that it can't.  If not, the run ends
  with 7, and says which subvolume that line would mount, and what to write there:
  `subvol=PATH`.  A line without `nofail` or `noauto` stops the start: there it says to
  change that before the restart, in which file, and how to mount that again.

Of the boot entries load knows only what the dump has under `boot`: not each entry of
a `grub.cfg`.  The subvolume at `/` keeps its ID, as `format` makes it.

### The wrong clone source

`--clone-from PATH=DIR` takes a file below DIR as the backup's if the path and
the size are right.  It doesn't compare the contents.  If the live subvolume
holds another file there, the snapshot gets the wrong contents, with exit status
0.  This was reproduced (rustic-bko 0.12.0+backotter.8 and .11).

The proper fix is in the archivers: compare a source's contents with the
backup's before cloning.  A fixed one has the word `compared` in its `restore
--help`.  `Snap::compares` (`load/snapshots.rs`) is the one place that says so.

With any other archiver, load guards mounted snapshots and live ones itself: a second
`restore --exact` without `--clone-from` reads every file and rewrites a wrong
one, and keeps the sharing of all others.  The cost is one more read of the
snapshot from the target disk, until the fixed archiver is on the sticks: both
runs read every file, as `--exact` compares all that is there.  Two whole
restores took 56 s instead of 36 and 37 s (2026-12-26, a shared host).  (At
first, load looked for the cases where a wrong source is impossible and saved
the read there.  That took more code than it was worth.)

The plan is made before the archiver is asked, so it is the same for both.  Its
line for the step says "then read back, unless the archiver compares them
itself".  The step decides as it runs, by the help that the `restore` stage has
just saved (`RUN_DIR/restore.help`).

*What it doesn't cover*: unmounted snapshots that aren't live, which used `--clone-from` before
this.  Reading each of those back too could take hours on a machine with many.
They wait for the fix in the archivers.

### What the backup hasn't got

A backup may have been made without `/mnt` or `/srv`.  `restore SNAP:/mnt/old`
then fails, "Node `old` not found in tree", and writes nothing.  Any other fault
of the archiver looks the same to load, so the step asks once more, with `ls
SNAP:PATH`, and goes on only if that names the path as missing:

- The snapshot's own path is missing: it isn't made, and a warning says so.  One
  that is live, or has a mount, stays as an empty subvolume; what was found in its
  place with files stays as it is.  The files beside it
  go (snapper's `info.xml`), also if the backup has those, and the warning names
  them.  Exit status 0, as the backup's maker left it out.  Status lists it with
  the `state` `not-in-backup`, so that a comparison can leave those files out.
  If what was begun of it can't be removed, that is a failure (7; of a live one,
  the stage's).
- Only the live subvolume's path (`--clone-from`) is missing: the snapshot is
  restored without cloning, so in full.

### A subvolume nested in the live one

btrfs takes no nested subvolume along into a snapshot.  It leaves an empty
directory in its place, with the inode number 2, in which nothing can be made and
whose mode and times can't be set.  Where the source's snapshot is older than the
nested subvolume (systemd made `/var/lib/machines` one), it has a real directory
there.  Before, its files failed with "Permission denied" at every try, and an
empty one with mode 0700 came back as 0755 with exit status 0.

`load/unflag.rs` walks each new snapshot before the archiver fills it, and now
removes those directories.  That is so for unmounted snapshots too.

### Another user's changed file in /tmp or /var/tmp

Linux can refuse even root to open another user's file in a sticky directory
that others may write in, if the open asks to create it (`O_CREAT`;
`fs.protected_regular`, which systemd sets to 1, Debian and Ubuntu to 2, so the
rescue images too).  rustic-bko opens a file that way to rewrite it.  A new
snapshot starts as a copy of the live subvolume, so a user's file in `/var/tmp`
that had changed since the snapshot failed it at every try, "Permission denied"
(tried on a real btrfs, 2026-12-25, rustic-bko 0.12.0+backotter.11; restic-bko
isn't affected).

`load/unflag.rs` now also takes the sticky bit off those directories in the
copy, before each `restore --exact` (the one that reads back too), which puts it
back with the directory's mode.  Nothing else runs there meanwhile.  Load doesn't change
the sysctl.  The fix at the root is the archiver's: open a file that is there
without `O_CREAT`.  Only that also helps the main restore when it runs over a
system that has been in use since.

### A mount below an unmounted snapshot's place

`/snaps/1/user`, where `@s/1` is a snapshot, made that snapshot fail after the
disks were erased, each time: `mount` makes the directory, so `/snaps/1` isn't
empty.  Now such a snapshot isn't shared (`plan_making`): `format` makes it, the
main restore fills it in full, and a note says so.

### What was run

Unit and plan tests: `load/shared/mounted_tests.rs`, `load/unflag.rs`,
`load/exec/tests/late_tests.rs` (the stage's own executor and the steps' own
code, `load/snapshots.rs`, on a pretended btrfs), `status.rs` and
`transactional.rs`.  Five golden plans changed, only in the form of the steps:
anduinos2, garuda, kdelinux, microos and tumbleweed.  The scripts' tests:
`test_restore_retry.py`, `test_bs1_load_wipes.py`, `test_stick_restore_stacks.py`,
`test_console_launcher.py`, `test_rescue_drive.py` and rescuegrind's
`test_l5.py`; bko-rescue's: `rescue/src/app/tests/snapshots.rs`.

The plans' own steps on a real btrfs (Copland, 2026-12-25, rustic-bko
0.12.0+backotter.11): `@rootfs` (70 MB) with a Timeshift snapshot on an fstab
line, `@home` with a read-only snapshot mounted by hand and an unmounted one of
that, and the top level mounted.  Contents, modes, owners, times, extended
attributes, hard links, flags, IDs, parents and `ro` were compared with the
source.

| | Space used | IDs |
|---|---|---|
| `copy` | 159 MB | all kept |
| `shared` | 85 MB | all kept |
| `shared`, both mounted ones filled in place | 112 MB (`copy`: 160 MB) | theirs kept; the unmounted one's changed, as noted |

- The only difference from the source, with `copy` too: the main restore
  doesn't give the no-copy-on-write flag (`chattr +C`) back.  (restic-bko loses
  that flag where a directory or a symlink stood in the file's place.)
- Without the second restore, a file that `/home` hides in the root gave the
  snapshot wrong contents.  With it, all were right.
- Restored a second time over the first: IDs kept and nothing mounted twice.

What happens when a snapshot fails, on a real btrfs too, with load's own
executor (Copland, 2026-12-26): a Timeshift layout with a chain of three
read-only snapshots and one that the backup hasn't got, and a Snapper one with
`etc` nested in each snapshot and quotas on.

- The middle one of a chain failed: load ended with 7, the next one was made
  from the nearest that was there, and what there was of the failed one was in
  the top level.  `--through close` then ran boot and close alone and ended with
  7; status named the snapshot; the same load again made it and left the others
  alone, and ended with 0.
- The disk filled up: the snapshot that met it was deleted, no other was begun,
  and the live system had no difference.  With room again, the next load made
  all of them.
- After a restart (no marks): each was made exact again, with the ID it had.
- After a restart and then "No space left" for one of them: all were still there,
  complete, and the run named the one that failed.
- A mounted snapshot failed and was tried again: 87 MB were in use after that, as
  after a run without a failure.
- Plain lines of fstab for a snapshot that the backup hasn't got and for an
  unmounted one: each had a subvolume, and both mounted.
- A user's file in a sticky `/var/tmp` that had changed since the snapshot, with
  `fs.protected_regular` 2, as the rescue stick has it: no failure (it was one at
  every try before the sticky bit was taken off first).
- With the simpler order (Cinqcent, 2026-12-26; the steps, not load's executor): two
  old snapshots and a writable copy of each, with one file of 150 MB in all four, took
  150 MB.  On a full disk the oldest was deleted, and the live one then had room for
  its files.  A full btrfs may refuse to rename a subvolume, so nothing is moved
  before it is deleted.  One that a line goes by was emptied and kept its ID.  A
  failed one took no ID of the next one.  25 rounds in which 53 steps were killed at
  random, some while they made room: all right after the last try.
- Not run on a real btrfs: a full quota, which is told by its words as a full
  disk is (unit test).

### What is still to be checked

Whole restores passed with the commit before the steps became code of bko-holt's
(4f171d906, 2026-12-26), and the six systems that were started came up: a chain
of three Snapper-like snapshots, also with one that failed and with one that the
backup hadn't got, Timeshift snapshots on an fstab line and by hand, a root after
a rollback, a failing archiver and a full disk.  They are to be run again with
this one.  A changed file of a user's in a sticky directory has been tried on a
real btrfs, but not in a whole restore.  Before merging, the restore output needs
an fsmeta/judge comparison and the user's approval.
