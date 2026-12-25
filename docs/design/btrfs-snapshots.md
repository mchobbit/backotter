# bko-holt load: btrfs snapshots that share their extents

Status: **approved 2026-11-10** (approach A, the chain forward with
`--clone-from`, `--exact` always verifying, as recommended).  Built:
`holt/src/load/shared.rs` and its use in `commands.rs`; rustic_core
0.13.0+backotter.8 / rustic 0.11.4+backotter.9 `restore --exact` and
`--clone-from` (`crates/core/src/commands/restore/exact.rs`); tests
`testvm/compare/exact-rt.sh` and HoltTest1's `HT_SOURCE_PREP` with
`testvm/holttest1d/prep/tumbleweed-snapper.sh`.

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
4. For each shared snapshot, in source ID order, one step (a `sh -c`, shown
   in full in the plan; one longer than an argument may be, 128 KiB on
   Linux, is written to `RUN_DIR/restore.sh` by a step before it and run
   from there: some 60 nested subvolumes with the long names Docker gives
   its own are enough, or 1500 placeholders in step 5; `Cmd::sh`, QA 23):
   - If the main restore left its directory (so the backup has it):
     `rmdir`, then `btrfs subvolume snapshot TOP/BASE TOP/PATH`, then
     `rustic-bko … restore --numeric-id --exact --clone-from
     LIVE_BACKUP_PATH=TOP/LIVE SNAP:BACKUP_PATH TOP/PATH`.
   - If not: `btrfs subvolume create TOP/PATH`, empty as today, and a note
     at run time that the backup didn't have it.
   - A subvolume nested in it (transactional-update's `/etc` in each slot)
     is made in it before its restore, which fills both.  What the snapshot
     has in that place goes first (`rm -rf`), and so does the empty
     directory btrfs left above it, if there is one (`rmdir`, where the
     inode is 2), as in `format` (QA 23).
   - First, placeholders up to the source's ID, when the next free ID is
     below it, so the ID comes out the same.  When the next free ID is
     already past it, the snapshot gets the next free ID, and the plan's
     note says `ID 271 on the source, 284 here`.  The next free ID is known
     when the plan is made: it is the highest ID left after `format`, plus
     one.  `format`'s top-level mount is the filesystem's only mount, and
     when btrfs mounts it again it counts from the highest ID that's left.
     Each step checks the ID it got, and says so in the log if it differs
     from the plan's.
5. Deletes the placeholders made in this stage, then runs `btrfs subvolume
   sync`.
6. Sets `ro=true` on the read-only shared snapshots.  Nothing writes to them
   after this point.
7. Quotas, if the source had them: `quota enable`, the higher-level qgroups
   (snapper's `1/0`), the assignments and the limits.  A shared snapshot's
   `0/ID` uses its ID here, not the source's.  Then one `quota rescan -w`.
8. The atime list (`atimes before`), pruning the read-only shared snapshots.
   They can't change, so they don't need to be walked.

`boot`:
- Its atime walks prune the same paths.  This takes away point 4's growth.
- Its read-only loop skips the shared snapshots, which are already
  read-only.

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

New option: `--btrfs-snapshots shared|copy`, default `shared`.  `copy` is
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

## Mounted snapshots (proposed 2026-12-25, not built)

The user asked: "Make mounted snapshots share space too".  A snapshot with an
fstab line or a mount of its own (a Timeshift snapshot at `/mnt/old`) is no
shared snapshot (`plan_among` takes unmounted subvolumes only), so the main
restore writes it in full.  This section is a design from reading the code.
Nothing in it has been run.

**Recommendation: fill it in place, not the snapshot step.**  `format` makes
it and `mount` mounts it as today.  Only `restore` changes: the main restore
leaves its contents out, and a `restore --exact --clone-from` of a live
subvolume then fills the empty subvolume that is already mounted.

The sequence of approach A (left out, `btrfs subvolume snapshot`, made exact)
costs more here than for a snapper snapshot:
- **IDs.**  A subvolume made after the restore can't get back an ID below one
  `format` made.  Above, a changed ID is harmless because fstab never names a
  snapper snapshot.  It names this one, and a line may say `subvolid=`
  (`genfstab` writes it beside `subvol=`): with another ID the restored
  system's own mount fails.
- **Stages.**  `mount` would have to leave it out and `restore` mount it, also
  under `--only`, on Try again and after a reboot of the rescue system.

Filling in place leaves the ID, `parent_uuid`, placeholders, qgroups, default
subvolume, mounts, read-only flags and atime lists as they are today, and adds
nothing to "Known differences".  What it costs:
- Metadata isn't shared: about 0.5 KiB per file (approach B's estimate).
- Only whole files are shared.  One changed in part since (a VM image, a
  database), and a `nodatacow` one, is written in full, so the restore can
  still need more room than the source had, though never more data than today.

### Which snapshots

A **filled snapshot** M meets all of these.  Its **live subvolume** B is what
it clones from.

1. *A mount of its own.*  M is in the plan's mounts exactly once (from fstab,
   or `BtrfsWay::Mount` or `Unheld`), on a system whose tree is fstab's
   (`fstab_tree`), and not at a place the boot needs (`for_the_boot`: `/`,
   `/usr`, `/etc`, `/boot`, `/nix` ...).
2. *A copy by its own record.*  Its btrfs `ro` property is set, or it lies at
   Timeshift's place, `timeshift-btrfs/snapshots/NAME/@...` (Timeshift's are
   writable).  A `parent_uuid` alone proves nothing: a live `@home` has one
   after a Timeshift restore.  Nor does a mount's `ro` option: a rescue's
   `source open` mounts everything read-only.
3. *A live relative.*  B is a subvolume that the main restore fills: in the
   plan's mounts, and itself not a copy by (2), but `/` always counts.  It is
   the one the fewest `parent_uuid` links away, in either direction, over all
   the listed subvolumes, those not made included (so this is worked out
   before `btrfs_plans` drops them); then the lowest source ID.  A poor
   choice costs sharing, never contents.
4. *Both are in the backup.*  `storage.backup_sources` has a row at each one's
   mount point with that subvolume, neither hidden, in doubt nor moved
   (`elsewhere.rs`).
5. *Nothing below it.*  No mount point, the backup's or load's, lies below
   M's, and no subvolume is nested in M: `!MP/**` would leave their files out.

Anything else is restored in full, as today.  The plan's notes give the reason
if M meets (2), isn't at one of (1)'s places, and has a `parent_uuid` or a
listed child, or lies at Timeshift's place: no live relative, mounted twice, a
file system below it, two subvolumes with one UUID, a `subvolid=` that
contradicts `subvol=`, a dump without `backup_sources`.  For any other
subvolume the plan says nothing and stays as it is, byte for byte.

A writable clone mounted read-write (`/srv/test` of `/srv/prod`) counts as
live, so it stays a full copy.  The rule prefers that to holding back a live
subvolume until after the main restore.

By layout:
- **Snapper** (Tumbleweed, Leap, Garuda): `/` never; unmounted snapshots as
  above.  `N/snapshot` on an fstab line at `/mnt/old` is read-only: filled
  from `/`.  Mounted by hand while `/.snapshots` shows it, it is `Twice` and
  stays a shared snapshot.
- **After `snapper rollback`**: the new root has a parent, and is at `/`:
  never.  The read-only snapshot it was made from, if mounted, is filled from
  `/`, its child.  The old root, writable, if mounted: in full, unnoted.
- **MicroOS, Aeon**: the booted slot is at `/`: never, though it is read-only
  and has a parent.  Its `/etc` is reached through it, and is `/etc` besides.
  Another slot mounted has its own `/etc` nested: in full, with a note.
- **Timeshift**: `X/@` at `/mnt/old` is filled from `/`, `X/@home` from
  `/home`.
- **After a Timeshift restore**: `@` and `@home` are snapshots of `X/@` and
  `X/@home`, writable and at their usual paths: live, in the main restore.
  That holds with `X/@home` mounted too.  Then `X/@home` is the filled one,
  from `/home`, its child.  Its own parent, the `@home` from before, lies in
  another Timeshift snapshot that the backup may not have.
- **Booted into a snapshot** (Timeshift's, Nobara's recovery root): it is at
  `/`: never.
- **btrbk and the like**: read-only snapshots: filled from their origin.

### What changes, stage by stage

`partition`, `assemble`, `format`, `mount`, `boot` and `close` don't.
`restore`:

1. The check before anything is written covers `--exact` and `--clone-from` for
   filled snapshots too (`archiver_lacks`, and the stage's own).  It is the
   only refusal, and `--btrfs-snapshots copy` avoids it.
2. `restore.globs` gets `!MP/**` per filled snapshot, escaped, after the
   aliases' lines (`Plan::globs`).  MP itself stays in.  `landing.rs` counts
   them as `apart`, or it would warn that their files go nowhere.
3. The main restore, as today.
4. The top level is mounted (`subvolid=5,noatime`) if the btrfs has shared or
   filled snapshots.  Cloning goes through this one mount: before Linux 5.18
   `FICLONE` between two mounts of a btrfs fails.
5. Per filled snapshot, in source ID order, `rustic-bko … restore
   --strict-exit --numeric-id --exact --clone-from B_MP=TOP/B SNAP:MP TOP/M`.
   B is never a filled one, so their order among themselves doesn't matter.
6. The shared snapshots, as today.  One may have M as its base or clone
   source, so M has to be full by now.  M never needs one of them.
7. Unmounted; the rest as today.  Quotas stay where they are: in `format` when
   there are no shared snapshots, else after them.

How far M has moved from B doesn't matter.  M starts empty and gets the
backup's node tree, and B only supplies the contents of files whose content
lists are the same.

- **Aliases and nesting**: M seen again through another mount is an alias,
  left out as today.  M nested in B (`@home/.snaps/s1`) works: `clone_sources`
  skips what is at or below the destination.
- **Mount options**: `mount` drops `ro` already.  Compression goes for the
  whole btrfs, so writes through TOP get it.
- **`--only`, no `--repo`**: which snapshots are filled depends on the layout
  and `--btrfs-snapshots` only.  Without `--repo` nothing changes: a restore by
  hand fills M through its mount.
- **`--btrfs-snapshots copy`**: none are filled; today's plan.
- **`--snapshot ID:PATH`**: both paths go below PATH (`snapshot_path`).

**If a fill fails**, the stage fails, as it does today when the main restore
fails on one of M's files.  M is there with its ID, mounted and partly filled,
and everything live is already restored, which is better than today.  Try
again runs the main restore and the fill once more; `--exact` corrects what is
there and removes what the backup doesn't have.  After `boot` has made M
read-only, `restore` run again by itself fails on it, as today.

### Golden plans

None change.  Of the 121 dumps in `holt/tests` (30 btrfs), the only mounted
subvolumes that are read-only or at Timeshift's place are the slots at `/` of
`microos`, `microos-fresh` and `aeon-synthetic`.  `biglinux`, `garuda`,
`anduinos2`, `kdelinux` and `tumbleweed` have snapshots, none of them mounted.
A new corpus entry would show the feature: `biglinux` with a Timeshift
snapshot on an fstab line.

### Before it is built: a wrong clone source

`clone_sources` (rustic_core) takes a file below `DIR` as holding the
backup's contents if it exists and has the right size.  With `/` as `DIR`, the
backup's `/var/x` comes from `@/var`, but `DIR/var/x` is what the root itself
holds under that mount.  Since those files come back too (E4, above), one of
the same size and other contents would be cloned into a snapshot that has
`@/var`'s version, with no error.  It takes an unlikely set of files, but the
result is silent, and today's shared snapshots have the same fault.  Found by
reading, not reproduced.

Fix it first, in the fork (main machine): compare the mtime as well, which
the main restore has just set.  Until then, a B that has mount points let
through below its alias (`alias_mounts`) gives a full copy, with a note.

### Tests

Unit tests, each with the mutation it catches:

| Test | Fails if |
|---|---|
| A read-only snapshot of `@home` at `/mnt/old`: glob and fill there; every other stage equal to `copy`'s | M goes into `plan.shared` |
| Main restore, fill, then a shared snapshot whose origin is M | the last two are swapped |
| `@home` after a Timeshift restore, `X/@home` mounted: `@home` in the main restore, `X/@home` filled from `/home` | the rule goes by `parent_uuid`, or looks at parents only |
| MicroOS's `/`, and a read-only `/usr` subvolume | the check of places is dropped |
| X's parent is a snapshot that isn't made | links are followed after those are dropped |
| A file system below MP; a subvolume nested in M; M on two lines; M hidden; no row in `backup_sources`: `copy`'s commands, and a note | that check is dropped (one case each) |
| A writable clone at `/srv/test`: the plan unchanged, no note | (2) is dropped |
| `source open`'s read-only mounts: `@home` stays live | a mount's `ro` counts |
| `copy`; no `--repo`; `ID:PATH`; `--only restore`; MP with a space and `[` | each option or the escaping is forgotten |
| An archiver without `--exact`, filled snapshots only | the check asks for shared ones only |
| No landing warning | they are left out of `apart` |
| All golden plans | anything else changes |

`exact-rt.sh`, on a real btrfs: a fill of an empty subvolume, compared with
the source (hard links, a `+C` file, xattrs, one file changed in part); its ID
and parent kept; an unchanged file at the same physical extent as B's; run
twice; the same-size file under a mount point, from above.

### What a real restore must check

HoltTest1 `biglinux` with a second preparation that puts a Timeshift snapshot
on an fstab line, and Tumbleweed with a read-only `N/snapshot` on one that has
`subvolid=`.  Restore output changes, so before merging this needs an
fsmeta/judge comparison and the user's approval.
- fsmeta: M and B exact, SELinux labels and times included.
- `btrfs filesystem du`: M's exclusive data close to the source's.
- The restored system mounts M from its own fstab; IDs and qgroups match.
- `restore` run a second time changes nothing in M.

### Open choices

1. **In place, or the snapshot sequence as asked?**  In place.  The sequence
   shares metadata and partly changed files too, at the price of IDs.
2. **Share partly changed files as well?**  `cp -a --reflink=always` from B
   before the fill would (approach B), but `--exact` then reads all of M back.
   Not now; worth it if someone keeps VM images in mounted snapshots.
3. **Timeshift's place counts, though its snapshots are writable?**  Yes.  It
   is the case most likely to be met, and one isn't a live subvolume unless it
   is at `/`.
4. **Writable clones elsewhere?**  Full copies.
5. **Two mounted snapshots of a subvolume that isn't in the backup?**  Full
   copies.  One could be filled from the other, but one of them would have to
   count as live.
