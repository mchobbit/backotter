# One layout for every backup location

Status: approved by the user 2026-12-07, open questions 1-3 as recommended.
Steps 2-4 built 2026-12-09 (step 1 was built before); not yet run on real
hardware or in QEMU: that waits for the image round that promotes rel17
(rustic-bko with `--add-file`).

As built, beside the spec:
- `restorable.json` stays at partition 4's top as GRUB's flag only
  (stick-restore-boot.md), its machine `backotter/machines/<id>`; nothing
  reads its snapshot any more.
- `store.json` carries `"format": "backotter-store"`.  `backups.txt` lines
  are `bkoYYMMDDHHMM  checked|unchecked  HOST  ID8  [TAGS]`, oldest first,
  rewritten from the repository at each run's end.  TAGS are the snapshot's
  own of what it lacks: `excluded:NAME` (a folder's path, or a volume
  VG/LV), `partial:N`, `degraded:NAME`, `restore-refused`, `restore-asks`
  (stick-backup.md).  `machine-info` counts a checked backup with one of
  them, but `excluded:` a path, in `checked_partial`, never in `checked`.
- `<install-id>` folders keep their names; system.json's
  `machine.install_id` is a UUID (holt reads only UUIDs): the folder's own
  when it is one, `root-<uuid>`'s uuid, else a uuid5 of the folder name
  (`bko-store system-id`).
- The helper is `stick/layer/usr/local/bin/bko-store` (python3): system.json,
  store.json, backups.txt, open question 46's IDs, and `scan --json` for
  bko-rescue.
- The scan (bko-rescue, Type a location): `bko-store scan --json` mounts each
  filesystem read-only with no log replayed (an ext, XFS or F2FS through a
  read-only loop device, as ext4 can write to one mounted `ro,noload`),
  lists `backotter/` stores (and
  an old stick's `backups/machines/`), and leaves mounted only those that
  hold one (a btrfs on several devices once; a btrfs seed device with
  the btrfs built on it, whose backups are the newer ones, and by itself
  only when that one holds no store or doesn't mount).  Before the disks are
  planned, and at the session's end, bko-rescue has `bko-store release`
  unmount them all but the chosen repository's, so a store on a target
  disk doesn't make its partition in use; the list is looked for again if
  Type a location comes back.  A typed `.../backotter/machines/<id>` is
  taken as its `repo/` (open question 3).
- The found list (review of 2026-12-09; approved 2026-12-09 by the user;
  built 2026-12-10): rescue-screens.md's "Type a location" as approved,
  one dialog, a row per disk (store), the first row chosen.  The password
  is tried on each machine's repository there, and Which machine? lists
  those it opens (skipped when it opens one).  The first build's two
  screens, a row per machine and no row chosen, are gone.
- An old stick's folder (open question 2's answer, approved 2026-12-09
  by the user: bko-rescue reads it read-only until the image round after
  next; built 2026-12-10): bko-rescue reads it as bko-stick-restore does.
  `bko-store scan` gives an old folder's README.txt "Checked snapshot:"
  ID, its `layouts/STAMP.json` and its `layout.json` (regular files, not
  symlinks).  Its snapshots, of `/mnt/bko-src`, go to load as
  `ID:/mnt/bko-src`; the layout is the newest `layouts/` one saved no
  later than the snapshot, else `layout.json`, copied into the session's
  directory (never the snapshot's `/mnt/bko-src/.bko-holt/system.json`,
  the installed system's own); the snapshots open question 46 would tag
  are shown unchecked, in memory.  Nothing in the folder is moved, tagged
  or written.  A layout that kept LUKS2 headers is refused there, as
  bko-stick-restore refuses it.  The same holds for an old stick's
  snapshots in a folder bko-stick-backup moved to the one layout (review
  fix, 2026-12-10): `bko-store scan` gives any folder's `layouts/` and
  `layout.json`, and bko-rescue reads every snapshot not of `/` as
  bko-stick-restore does (`ID:PATH`, the folder's saved layout, no
  headers), whatever the folder's layout.  A snapshot with no one path
  (none, or several) can't be chosen on Which backup?, but for one that
  bko-stick-backup merged (2026-12-22): `/` and, beside it, only
  `/run/bko-esp`, `/run/bko-be` (stick-backup.md, stick-stacks.md) or
  paths at or below `/.bko-holt` (raw volumes' images).  That one is of
  `/`, and goes to load by its ID.  Such parts without `/`, and any
  snapshot labelled `bko-raw`, are what a stopped backup left: not a
  backup, so not listed (its part of `/` alone is, as unchecked), nor by
  bko-stick-restore.  Tests: bko-rescue's app/tests/found.rs
  (a Gigastone-shaped folder, its files compared before and after),
  app/scan.rs, test_stick_backup_store.py and test_stick_restore_stacks.py.
- The BSD rescue sticks' store (freebsd-stick-backup.md, step 4; built
  2026-12-27) is bko-holt's `src/backupstore.rs`, a library for its
  `stick-backup` (step 5) and for bko-rescue's list (step 6).  It writes
  store.json, the two README.txt files, backups.txt, excluded.txt, logs/ and
  system.json, and makes the same `bko-store-scan` document.  What differs
  between systems (which file systems there are, a read-only mount) is its
  trait `scan::Host`; FreeBSD's stick has one (below).  Differences from `bko-store`:
  a store.json that a power cut left empty, all NULs or cut short is written
  anew (without it no scan lists the store), any other that isn't ours, or is
  of a later schema, is refused, and the scan skips a later schema's store
  and says why; a backup is recorded as checked only when its snapshot's tags
  say what it lacks; no symbolic link below the file system's top is
  followed; white space or a control character in a tag is written in octal
  in backups.txt; a list of snapshots with an entry that isn't one is
  refused; the scan asks the system whether its own mounts are read-only; old
  sticks' folders, raw volumes and `snapshot_root` are left out; the
  machine's README.txt has the same `Machine:`, `Folder:`, `Last backup:` and
  `Checked snapshot:` lines, and a restore by hand its caller gives.
  Its mounts go in `/run/bko-store` on Linux and in `/var/run/bko-store`
  elsewhere (`Host::scan_root`).
- bko-rescue on the FreeBSD stick (step 6; built 2026-12-28) runs `bko-holt
  store scan` and `store release`, as the Linux stick's runs `bko-store`
  (`app/scan.rs`, `Looker`).  The host is `src/stick/slice4/scan.rs`.  It
  looks at one file system only: partition 4 of the stick that was started,
  found by its place.  Differences from Linux's scan:
  - it repairs nothing first: a partition that a power cut left unclean is
    mounted read-only as it is;
  - backups from before a new image was written, with no table entry, are read
    through a `gnop` device, so a restore needs no write to the stick;
  - FreeBSD mounts a device once only, so a second console's scan gets a
    read-only `nullfs` mount of the first one's;
  - it refuses while a backup runs, and says so (the backup's lock);
  - `release --keep` leaves the file `.kept` in the console's folder.  `store
    release --all`, which the console runs before a backup, frees every
    console's mounts, but none while a restore reads one (`.kept`);
  - bko-rescue also gives the partition back at its own end and before a
    shell, since a backup can't start while it is mounted.
  `bko-holt store` runs it by hand.  Tests: holt/tests/backup_store.rs gives
  both programs the same input, and gate:holt runs it with a rustic-bko and
  bko-rescue's reader too.

## Decision

Every place BackOtter keeps backups (partition 4 of the stick, a partition
on another disk such as `foo1024`, mybig512, an sftp server) uses the same
layout, so bko-holt, bko-rescue, bko-stick-backup, bko-stick-restore and a
person at a shell read all of them one way.

The user first proposed one folder per backup (`bko2612071638/` holding the
JSON and the backup itself). Chosen instead (2026-12-07): one restic/rustic
repository per machine per location, where each backup is a snapshot, because
a folder per backup stores every backup in full. Estimate for a 40 GB machine
changing about 1 GB between backups: 10 backups take 400 GB as folders and
about 49 GB as snapshots; on a 512 GB stick that is about 10 backups as
against well over 100.

## Layout

```
<top of the filesystem>/backotter/
  README.txt                       plain text: what this is, how to restore by hand
  store.json                       {"schema": 1, "created": ...}
  machines/<install-id>/
    repo/                          the restic/rustic repository
    backups.txt                    plain text, one line per snapshot (see below)
    README.txt                     hostname, OS, disks, how to restore this machine
    raw-stored.tsv                 what the raw volumes' images took (stick-backup.md, "Raw volumes"), if any
    logs/<UTC stamp>/              each run's logs
```

- **Each snapshot describes itself.** `/.bko-holt/system.json`, the layout
  dump, LUKS headers and the keyboard layouts (Q33) go inside the snapshot
  with `--add-file` (holt-json.md open question 23). A snapshot can never be
  separated from its own layout.  The layout also keeps the root
  directory's own metadata (`snapshot_root`), which a snapshot of `/` has
  no node for, and load puts it back after the restore (stick-backup.md,
  B1, approved 2026-12-09 by the user; built 2026-12-09).  An installed
  system's own `/.bko-holt` is kept exactly when load would restore it
  (stick-backup.md, B6, approved 2026-12-09 by the user; built 2026-12-09).
- **"Checked" is the snapshot's tag**: `bko-unchecked` until the run's
  read-back passes, then removed. No separate `restorable.json`.
- **`backups.txt` is for people**, one line per snapshot, e.g.
  `bko2612071638  checked  thinkpad  1a2b3c4d`. It can always be rebuilt from
  the repository, and the repository wins where they differ.
- `<install-id>` as in stick-config.md (`/var/lib/backotter/install-id`, or
  `root-<root filesystem UUID>` for a machine that never ran BackOtter).

## What it simplifies

- bko-rescue's disk scan ("Scan this computer's disks for backups") looks
  for `backotter/store.json` on every partition, p4 of its own stick
  included. The partition 4 source needs no reader of its own (gap survey
  2026-12-07, decision 1 becomes this).
- Decisions 2 and 3 of the same survey mostly go away: bko-stick-restore and
  bko-rescue read the same thing, and bko-stick-restore can retire once
  bko-rescue passes its Q25-Q33 cases.
- Open question 28's "(none: choose a backup)" row applies everywhere.

## Open questions (all answered)

1. **One repository per machine, or one per location?** Approved 2026-12-07: per
   machine. Each machine keeps its own password, and one machine's owner
   can't read another's backups. Cost: identical OS files across machines
   are stored once per machine.
2. **Old sticks** (bko-stick-backup's btrfs BKOBACKUP, e.g. the Gigastone of 2026-12-07; not mybig512, whose XFS p4 holds only BackShot1's `backshot1/runs/`) have
   `/backups/machines/<install-id>/` with `layouts/` and `restorable.json`.
   Approved 2026-12-07: bko-stick-backup moves a machine's folder to the new layout
   at its next run (same repository, rename only); bko-rescue reads the old
   layout read-only until the next image round after that.  The user kept
   this answer on 2026-12-09 (approved 2026-12-09 by the user: read them
   read-only until the image round after next); bko-rescue's reader built
   2026-12-10.
   On an old stick a failed read-back leaves its snapshot untagged; only
   README.txt's "Checked snapshot:" says which passed.  The old-layout
   reader treats newer snapshots as `bko-unchecked` (stick-config.md).
   A rename alone would make them count as checked: holt-json.md open
   question 46, approved 2026-12-08: before it renames, the move tags
   `bko-unchecked` every snapshot newer than README.txt's "Checked
   snapshot:" (every snapshot with no README.txt; the newest only with a
   README.txt but no usable ID), so the rename is no longer "rename only".
3. **Where on an sftp server or a plain directory?** Approved 2026-12-07: the
   `backotter/` folder at the path the user gives, same layout.  An
   `sftp://HOST/PATH` address's PATH is always from `/`, not from the
   login's home (approved 2026-12-10 by the user): rustic-bko reaches an
   sftp server through opendal, whose root is always absolute, so
   `sftp://nas.local/backotter/lovelace` is `/backotter/lovelace` on
   the server.  bko-rescue reads it so (built 2026-12-10, rescue's
   app/repo.rs `sftp_env`), and bko-holt's own runs too (built
   2026-12-14, holt/src/sftp.rs, `--ssh-key`; holt-json.md's open
   question 49).

## BackShot1 and mybig512

Unaffected. BackShot1 keeps its own `backshot1/runs/DISTRO-STAMP/` with a fresh
repository per run: a test harness wants each run independent, and it restores
through bs1-restore, not bko-rescue. bko-rescue's scan won't list those runs
(no `backotter/store.json`), which is right. A later hardware test restoring
through bko-rescue backs up into a `backotter/` folder on mybig512's p4
beside `backshot1/`.

## Order

1. Fork release round with `--add-file` (rustic_core fabc1069, rustic
   74f17fb, restic 297d0581b), holt-json.md open question 23.  Built.
2. bko-stick-backup writes the new layout (stick-backup.md "On the new
   partition" changes).  Built 2026-12-09, with the move of an old
   stick's folder (open questions 2 and 46).
3. bko-rescue's scan and store reader.  Built 2026-12-09 (rescue/src/app/scan.rs);
   the found list as rescue-screens.md has it, and the old-layout reader,
   built 2026-12-10.
4. Tests: stick-backup-qemu.py's Q cases on the new layout, a migration
   case from an old stick, a bko-rescue restore from p4 and from a second
   disk.  Written 2026-12-09: the Q cases moved to the new layout and Q34
   (the move) added; not run (they need the rel17 image).  Unit tests:
   testvm/test2/tests/test_stick_backup_store.py, bko-rescue's
   app/scan.rs and app/tests/found.rs.  Not written yet: a QEMU restore by
   bko-rescue from p4 and from a second disk.
