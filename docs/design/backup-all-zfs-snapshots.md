# Every ZFS snapshot and dataset backed up and restored

Status: **proposed 2026-12-25, not built**.  The second half of
[backup-all-snapshots.md](backup-all-snapshots.md): the user's decisions, the
failure rule, exit status 7, the space check and the switches are there and
hold here.  Its stages come first and don't wait for these.

ZFS facts come from the OpenZFS 2.4.5 manual pages, unless marked *unchecked*
(from memory; Z0 below tests them).

## What is lost today

| | Now |
|---|---|
| Snapshots, holds, bookmarks | lost, and not in the dump (it lists file systems and volumes only) |
| Inactive boot environments (BEs) by ZFSBootMenu's, TrueNAS's and beadm's rules | saved, restored as full copies, not clones |
| FreeBSD's inactive BEs (bectl) | the stick: come back empty; BackShot1 refuses (D9) |
| `canmount=noauto` or `off`, or `legacy`, and nothing mounts it | made empty, noted over 1 MiB; bko-backup refuses `noauto` ones |
| Volumes (zvols: Proxmox's VM disks), and their snapshots | **made empty**: archivers read files |
| Datasets whose key isn't loaded | bko-backup refuses unless left out; a locked BE comes back empty, with a warning |

The volumes and unmounted datasets are live data, so they matter more than any
snapshot.

## The method

| | Files, oldest first, in place | **Files, live first, history beside it, then swapped in** | `zfs send -R` streams in the repository |
|---|---|---|---|
| Live system first | no: a snapshot can only be taken of what the dataset holds now, so the live state comes last | yes | no: a package ends with the newest state.  Only by restoring the live files first and receiving everything again beside them |
| Room at the restore | least | live + what snapshots hold + what the live state wrote since the oldest | about twice the live data |
| A failure in the middle | no system | the live system untouched | the dataset, or all after the damage |
| Deduplicated with the files | yes | yes | no (*unchecked*: a header before each record) |
| Single files | yes | yes | no: receive the whole first |
| Another pool shape, older features | any | any | shape yes; the pool must have the stream's features |
| Stock restic | reads files | reads files | gets one opaque file |
| Encrypted, key not loaded | impossible | impossible | possible (`send -w`), but later non-raw increments aren't |
| GUIDs, so incremental sends go on | lost | lost | kept |
| Time per snapshot | a walk of all its files | the same | what changed |

**Recommended: files, live first, with the history built beside it.**  Both
stream variants fail the user's order or need the room twice, and one damaged
place in a stream loses more than a file.  Streams win on GUIDs and time; raw
streams stay possible later for datasets nobody can unlock (choice Z-c).

Files in place is what one would build first, and it's the order ZFS likes.
It is rejected for the user's rule alone: until the last snapshot of the root
dataset is done there is no system.

### Swapping the history in

Per dataset D with snapshots, in the `snapshots` stage, after the live system
is complete.  Datasets go one by one, so a cut loses one's work at most.

1. `zfs snapshot D@bko-files` at the end of restore; `D@bko-live` after boot.
2. `zfs clone -o canmount=noauto D@bko-live D-bko-new`.  It costs nothing and
   shares everything with the live state.  D's own properties are set on it,
   its `canmount` only in 6.
3. For each snapshot, oldest first (`createtxg`): `rustic-bko restore --exact`
   of its files into the clone, mounted privately with `noatime`; then
   `zfs snapshot` with its user properties, and its holds.  A failed one is
   rolled back to the one before and skipped, its name kept for the warning.
4. The live state again: `--exact` from the backup, then the paths that
   `zfs diff D@bko-files D@bko-live` lists (what boot changed), copied from
   `D@bko-live`.
5. **Compare** the clone with `D@bko-live`: every name, type, owner, mode,
   time, attribute, and the contents of the paths copied in 4.  If anything
   differs the clone isn't swapped in.
6. Swap, as `zfs-promote(8)` shows it: promote the clone, rename D away and
   the clone to D (`-u`), move D's children over, set `bootfs` again.  Then
   destroy the old D and `@bko-live`.

- **Until 6, D isn't touched**: a full pool, a fault or a power cut costs the
  history only.  6 is a few renames, seconds; a power cut among those of the
  root dataset can leave a machine that doesn't start until the stick's Try
  again finishes them.  A user property on both datasets says where it was.
- If 5 fails, the clone stays as `D-bko-new`, `canmount=noauto`, its snapshots
  readable, and is named in the warning.  Nothing is thrown away.
- **Room**: a small dataset with a `refreservation` of the margin is held
  while the stage runs.  When the pool runs out, the snapshot being made is
  rolled back, no more are begun, and 4 to 6 keep those made; if there's no
  room even for 4, the clone is destroyed and all are named.
- Datasets without snapshots go through none of this.

### Live, on ZFS

A dataset is live if the source had it mounted; or it is `bootfs`, or in the
active BE; or fstab names it; or it is `canmount=on` with its key loaded; or
a volume that fstab, swap or a boot entry uses.  In doubt it is live.  The
rest is restored at the start of `snapshots`: other BEs and unmounted datasets
first, then the history.

## In the backup

- The dump lists snapshots and bookmarks: name, `guid`, `createtxg`,
  `creation`, own user properties, holds, `clones`, and the sizes below.
- A snapshot's files are at `/.bko-holt/zfs/<dataset>@<snapshot>`, an unmounted
  dataset's at `/.bko-holt/zfs/<dataset>@`.  No dataset's name can hold an `@`,
  so none of these lies inside another.  Why `/.bko-holt/`: an older load
  leaves it out.
- Each has a `backup_sources` row, `from: null`, with the mount command:
  `mount -t zfs -o ro,nosuid,nodev,noexec DS@SNAP DIR`, as bko-backup mounts
  its own today (illumos: `mount -F zfs -o ro`).  Not `.zfs/snapshot`: it can
  be switched off (`snapdir=disabled`), and its automounts come and go.
- bko-backup snapshots unmounted datasets with the rest; `canmount=noauto` no
  longer refuses.  Its own `@bko-backup-*` aren't saved.  The stick reads the
  pool it imported read-only.
- BE copies stay at `/run/bko-be/NAME`, so that older loads restore them.
- **A pool can have hundreds of snapshots.**  Without help each is read in
  full in the first backup, and each new one again.  So the main document's
  two fork changes (stages 6 and 7: compare with the origin's tree; skip equal
  trees) are *needed* here, not a refinement.  Even then every snapshot's
  directories are walked.  That is the price of files, and Z0 measures it.

## Clones and boot environments

A clone needs its origin snapshot, so datasets joined by origins are one
family, built on one first clone of the live state.  Walk the source's tree:
at a snapshot others were cloned from, `zfs clone` them there, then fill each
in the same way.  The active BE is swapped in last.  `origin` is then as on the
source, also after a promotion there.  Until that is built (Z3), BEs come back
as full copies, as today, and the plan says so.

- **Docker's ZFS layers** are unmounted legacy clones, often many.  As full
  copies they could be many times their size, so they stay left out *and named*
  until Z3.
- **An origin left out by choice**: the clone comes back as a plain dataset,
  said.

## Properties, holds, bookmarks

- Own and received properties, user properties too: on datasets as today; on
  snapshots with `zfs snapshot -o`.  `canmount=off` datasets keep it.
- Holds: `zfs hold TAG`, last.
- **Bookmarks aren't made**: one marks a moment for later incremental sends by
  a GUID that no longer exists.  The plan names them.

**Not as on the source**: every GUID, `createtxg`, creation times (all today),
ctimes and inode numbers.  Who notices (*unchecked*):

| Software | Effect |
|---|---|
| Incremental sends, syncoid, zrepl, TrueNAS and Proxmox replication | no common snapshot any more: they need a new full send, or a new target |
| sanoid | goes by creation time: keeps old ones longer, then removes many together |
| zfs-auto-snapshot | goes by name and count: nothing |

The result says so once if there are holds or bookmarks, the usual trace of
replication.

## Volumes

- A volume is read as an image, like the raw LVs of today (`load/rawvol.rs`),
  at `/.bko-holt/zvol/<name>@.img`, sparse, and its snapshots as images of
  their own (`<name>@<snapshot>.img`), which deduplicate against it.
- Restore: live volumes in the restore stage.  Their snapshots by the clone
  and swap above, only differing blocks written (`thin_restore` does that for
  thin LVs).
- A running VM's disk is saved as a power cut would leave it.  bko-backup
  takes it from its own snapshot; the stick reads it at rest.
- Swap volumes stay empty, as today.
- **Room and time**: these are often the biggest things on the machine.  At
  the 35 MiB/s Nobara's raw volume was read with (nobara.md), 500 GiB take
  about 4 hours.  proxmox.md puts them out of scope: choice Z-a.

## Encryption

- Key loaded: as any other.  A clone always uses its origin's key.  That
  promotion makes the clone the encryption root, and that children can then
  move under it, is *unchecked*: Z0.
- Key not loaded: its files can't be read, its snapshots' neither.  The backup
  asks for the key or for the user's word to leave it out, as today, and the
  dump says "left out by choice" or "locked".

## The space check

**Built 2026-12-26** (`add_sizes` in report/zfs.rs, load/space.rs).
Corrections: `logicalreferenced` less 10 % only raises the doubt; load refuses
if the backup's own listing doesn't fit either, as for btrfs
(backup-all-snapshots.md, "The space check").  *Size* for a refusal is all that
the pool's devices hold, one of each mirror's; the source's share of usable
space is for the warning alone.  ZFS on Linux only: elsewhere the figures are
recorded and nothing is checked.  Snapshots aren't in a backup yet, so load says
nothing of them, and the dump records only `logicalreferenced`: the figures for
snapshots below come with their restore.

The figures are ZFS's own properties, no measuring: per dataset `referenced`,
`logicalreferenced`, `usedbysnapshots`; per snapshot `referenced` and
`written`; and for the live state `written@<oldest>`, what it wrote since.

- Live alone: the live datasets' `referenced`.  Everything: that, plus
  `usedbysnapshots`, plus `written@<oldest>` (written once more in step 4).
  A changed blob is about 1 MiB and a record at most 128 KiB by default, so
  the real use is higher, how much Z0 measures.  The warning says "at least".
- **Sure**, and so refused: only without compression and deduplication, from
  `logicalreferenced` less 10 % (it counts metadata).
- *Size*: the new pool's, by the source's share of usable space (`used` +
  `available` of the root dataset against the pool's `size`), as load makes
  the same vdev layout.
- The commands take 15 to 20 ms a dataset on a small machine (report/zfs.rs).
  They share the 60 s with btrfs, datasets before snapshots; then null and
  `why`.

## Platforms

| | Backup by | Notes |
|---|---|---|
| Linux | stick, bko-backup, BackShot1 | all of it |
| FreeBSD and its kin | stick, BackShot1 | BEs from `bectl`; this ends D9 |
| illumos | stick | `/var/run/bko-be`, its own `mount`; zones' BEs are a family like the others |
| NetBSD | as today | no guest has ZFS; nothing here is promised for it |

## Stages

| | What | Done when |
|---|---|---|
| Z0 | **A trial by script** on pools in files: the swap with children, an encryption root, clones, holds, `bootfs`; its times and room with 10 and 300 snapshots | the *unchecked* points here are settled |
| Z1 | **Unmounted datasets** saved and restored; FreeBSD's BEs | live data is no longer lost |
| Z2 | **Snapshots** saved, and restored beside and swapped in (after stages 1, 2, 6 and 7 of the main document) | |
| Z3 | **Origins**: BEs and other clones as clones; Docker's layers | |
| Z4 | **Volumes**, then their snapshots | Proxmox with a VM |

Z1 and Z4 don't depend on Z2; Z4's live volumes could come first.

These decisions change: zfsbootmenu.md Decision 3, truenas.md Decision 4
(clones as full copies, no snapshot remade); freebsd-bs1.md D9; bko-backup's
refusal of `noauto`; proxmox.md's scope (Z4).

## Tests

- A pool too small for the history; a damaged backup file of one snapshot; the
  power cut in step 3, step 4 and between two renames of 6.  Each time the
  system starts afterwards (after the renames, with Try again), and the result
  names what is missing.
- After the restore: fsmeta of the live system and of every snapshot; the
  names in order, holds and user properties; `zfs rollback` to the newest
  works; `origin` of each BE as on the source, and each BE starts.
- A file changed by boot is right in D, and has the old contents in the
  snapshots.
- Room and time against the estimate, with the error stated.
- Guests: Ubuntu on ZFS, ZFSBootMenu, Proxmox, TrueNAS, FreeBSD with two BEs,
  OpenIndiana; one of them encrypted.

## Open choices

| | Choice | Recommended |
|---|---|---|
| Z-a | Volumes (VM disks) saved by default? | yes: they are live data, and today's loss is silent but for a note.  The backup says their size first |
| Z-b | GUIDs lost, so replication starts anew: acceptable? | yes; the only way to keep them is streams |
| Z-c | Raw streams for datasets whose key nobody has? | later, if asked for |
| Z-d | If Z0 finds the swap unsafe with children or encryption: history left beside, under another name, or files in place with the live state last? | beside: it keeps the user's order |
