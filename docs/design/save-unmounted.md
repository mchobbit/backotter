# Filesystems that nothing mounts: saved too

Status: proposed 2026-12-29, corrected the same day after three reviews. Design only, nothing is
built. The user asked for the backup to keep these files. Read in the code at 1b725d6e5; nothing
was run. **[K]** marks what comes from general knowledge of Linux and must be tested first. Short
file names are under `holt/src`, `holt/src/load`, `backup/src` and `stick/layer/usr/local/bin`.

Builds on [only-copy-rule.md](only-copy-rule.md), [rolog.md](rolog.md) (the safe read-only mount)
and [backup-all-snapshots.md](backup-all-snapshots.md) ("the btrfs document"), and doesn't repeat
them. ZFS is in [backup-all-zfs-snapshots.md](backup-all-zfs-snapshots.md).

## 1. What is lost today

Examples: a spare data partition, a `/boot` that fstab has as `noauto`, a second Linux.

| Way to back up | Today |
|---|---|
| Rescue stick | stops: "isn't mounted by the installed system" (`bko-stick-lib:1058`), or `uncovered` (`source/open.rs:5640`) |
| bko-backup | refuses with exit 3 (`coverage.rs:913`), until the user mounts it or leaves it out in setup. Setup doesn't offer to leave out one that the system needs, such as a `noauto` `/boot` (`coverage.rs:416`) |
| `bko-holt dump` with your own restic or rustic | warns (`report.rs:2906`), and the files are in no backup |
| Restore onto the same disks | refused until `--accept-empty`; then made again, **empty** |
| Restore onto other disks | made again, **empty**, with a note |

**How common it is isn't known.** None of the 119 recorded machines has such an ext4, XFS or btrfs
that the backup lacks, but they are test installs with one system each.

## 2. The rule

> BackOtter also saves each ext2, ext3, ext4 or XFS filesystem on the backed-up disks that nothing
> mounts, if a restore makes it again and it can be read without writing to the disk while nothing
> else uses it. What can't be saved is named and treated as today, and you can leave one out by
> name.

It doesn't guess what is old or important, and there is no size limit: sizes are shown. bko-backup
unlocks, starts and activates nothing; the stick opens what it opens today. The filesystem may be
on a partition, a whole disk, an active LVM volume, in an open LUKS container, or on a running md
array (a degraded one too).

## 3. What is saved, and what isn't

| Filesystem | |
|---|---|
| ext3, ext4, XFS | saved. `bko-holt ro-mount` reads them without writing: tested with crash images and SHA-256 (rolog.md) |
| ext2 | saved. ro-mount must learn it, with ext's checks |
| btrfs | in the btrfs document, stages 3 and 4; section 11 says what must change there |
| ESPs, ZFS datasets | the stick saves ESPs already (D9); ZFS has its own document |
| other FAT | as today. clonezilla-lessons.md CL2a plans to save it as an image |
| F2FS, bcachefs, JFS, NILFS2 | as today: a read-only mount of F2FS or bcachefs still writes (`source/open.rs:122`); the others aren't tested |

NTFS and exFAT stay out, because BackOtter can't restore them.

**A filesystem that has a row in `backup_sources` already** (openKylin's `/backup`, ABRoot's init
volume; `report/sources.rs:267`) stays as it is and gets no second row.

**Treated as today, with the reason said:**
- a locked container, an array that isn't running, an LVM volume that isn't active;
- what a restore doesn't make again: a partition inside an md array (`load/commands.rs:5537`), and
  a whole disk that also has an MBR table with partitions (`load/commands.rs:9698`);
- a filesystem with no UUID, or with one that another device has too (a clone);
- one with recorded errors (ext's `has_errors`, XFS's `needsrepair`): run fsck, or leave it out;
- ext4 with encrypted folders (`encrypt`): its file names would be saved scrambled;
- an ext journal on another device, or an ext whose state `dumpe2fs` can't tell (`rolog.rs:166`);
- in bko-backup, where `dmsetup`, `losetup`, `blockdev` or the kernel's snapshot target is missing;
- the backup's own target, another BackOtter store, the stick;
- for later: systems whose backup is their own tree (KDE Linux, Tiny Hat, Puppy and so on), and a
  filesystem hidden under another mount.

**An fstab `noauto` line.** The stick mounts it and saves it at fstab's path, as now. bko-backup
can't do that in general: the folder there may hold files of its own, which the backup has at that
path. It uses the private path of section 5.

## 4. Reading it without writing to the disk

**The stick** sets each disk read-only, then mounts with options that replay nothing, as now.
Nothing else runs there. It adds `errors=continue` for ext (gap 1 below).

**bko-backup reads each of these through a throwaway snapshot in RAM, clean or dirty.** That is
ro-mount's way for a dirty log today (`xfslog.rs:102`): the kernel replays the log into RAM, and
any other write lands there too. For a clean one it is new. One mechanism does three jobs: nothing
reaches the disk, not even an error that ext4 notes in its superblock; the disk is held while it
is read [K]; and the next run's sweep already removes what a killed run leaves (`sweep.rs:142`).
Other uses of ro-mount keep their way; an option, listed in its usage, chooses this one.

**Two gaps to close first:**
1. An ext filesystem can say `errors=panic` in its superblock. One bad folder could then crash the
   running server in the middle of its backup. ro-mount must always give `errors=continue`
   (`rolog.rs:52` doesn't; bko-backup.md:1849 names it).
2. The snapshot's file is in `/run`, with no limit (`xfslog.rs:120`), so a big log could fill
   `/run` and harm the running system. `/run` must have room for the whole log and 64 MiB more.
   Else it isn't saved.

**Is anything else using it?** A virtual machine or a container can use a volume that looks
unmounted. We would then save a mix of old and new blocks. Just before the snapshot is made:
1. The device still has the dump's number and UUID.
2. It can be opened for this program alone (`O_EXCL`; `backup/src/stick/live.rs:176` does that).
   This finds a mount in any container, and anything stacked on it. The check lets go at once, or
   it would block our own snapshot [K]. If something mounts it in that instant, making the
   snapshot fails, and it isn't saved [K].
3. No program has it, or a disk or layer below it, open for writing (`/proc/*/fd`). This finds
   QEMU, which `O_EXCL` may miss [K].

**After the read,** check 3 is done again, the superblock on the disk must be the same as before
(read past the cache, so that a virtual machine that mounted and unmounted an ext4 shows [K]), and
the snapshot must still be valid (`dmsetup status` [K]). Else the part is thrown away.
**Not seen:** a program that wrote and closed the disk during the read without mounting it, and
another computer on a shared disk (iSCSI, a cluster). ext's `mmp` feature is a sign of the latter:
not saved.

**While it is read, nobody can mount it** [K]. A nightly job that mounts a `noauto` disk would fail
with "busy". So bko-backup reads one at a time, and its result says: "sdb1 was held from 02:10 to
02:14". Choice 3.

**A hibernated Linux** is saved as it went to sleep. Its disk isn't touched, so it can still wake
up [K].

## 5. In the backup

**Path:** `/.bko-holt/fs/<UUID>`. It has no date, so a later backup finds the unchanged files.

**The dump gets a new list, `storage.unmounted_sources`:**

```json
{"path": "/.bko-holt/fs/<UUID>", "device": "sdb1", "fstype": "ext4", "uuid": "<UUID>",
 "used_bytes": 123456,
 "mount": {"device": "/dev/sdb1", "fstype": "ext4", "options": "ro,noload,...",
           "command": ["bko-holt", "ro-mount", "/dev/sdb1", "/.bko-holt/fs/<UUID>"]}}
```

**Why not `backup_sources`?** Because today's load takes a row there as proof that the files are
saved (`unbacked.rs:3370`, `rawvol.rs:1216`). An older load would drop its refusal and its warning,
leave `/.bko-holt` out, and give the filesystem back empty **in silence**. It doesn't know the new
list, so it refuses as today, which is the safe side.

**The proof is a record, not a folder.** A folder is there after a half-read disk too. So the
backup also writes `/.bko-holt/fs/saved.json`: the SHA-256 of this backup's `system.json`, and for
each UUID whether it was read whole and how many paths weren't. "Whole" means that the archiver
ended with exit 0, the checks after the read passed, and the kernel counted no ext error on it
(`errors_count` in `/sys/fs/ext4` [K]).

**An installed system's own old `/.bko-holt/fs`** (section 10) must never be taken for this
backup's. The stick keeps `/.bko-holt` when the layout has raw volumes (`bko-stick-backup:2122`),
so it leaves out `fs` there, as it does `raw/*`. With any archiver, the SHA-256 catches it.

**How the files get there.** Each filesystem gets its own archiver run with `--as-path
/.bko-holt/fs`, on the folder that holds the mount, so that the filesystem's own top folder is
saved with its owner and mode. `saved.json` is a last small part. `rustic-bko merge` makes one
snapshot. The stick does this for ESPs (`bko-stick-backup:2213`); bko-backup has no merge yet.
- **The parent is given by ID**: the newest checked snapshot of this machine that has the folder.
  Else rustic-bko takes the newest one, the main run's of minutes ago, which doesn't have it
  (`argv.rs:231`), and every backup reads every file again. The main run gets its parent by ID too.
- **A part that fails** never costs the main backup (choice 2). It is left out, the run ends
  PARTIAL (exit 5; the stick: 3), and names the filesystem and the reason. A part of which some
  files can't be read is kept, and the record says how many are missing. One that the system
  needs, such as `/boot`, still refuses the run.
- **The stick** merges as now, with `--delete`.
- **bko-backup finishes the main backup first**: saved, read back, `bko-unchecked` taken off, its
  LVM and btrfs snapshots removed. Then the parts, a merge without `--delete`, a read-back of what
  is new, and only then are the main snapshot and the parts forgotten. So a power cut in those
  hours still leaves a checked backup of the system.
- **Parts carry the tag `bko-part`**, the main snapshot never does. `status` and bko-rescue don't
  show them, and load refuses one, as `latest` may be a part. The next run, under the run's lock,
  forgets this machine's old ones: the keep policy never removes a plain unchecked snapshot.

## 6. What a restore does

Format already makes these filesystems again, with their UUID and label (`FILLED`,
`unbacked.rs:1004`). Only the filling is new:

1. **Before anything is erased,** load reads `saved.json` from the snapshot and looks for each
   row's folder. It lists that folder alone, and `rawlist.rs:125` must stop listing all of
   `/.bko-holt`.
2. **Space:** the row's `used_bytes` counts in the check. (The superblock's free blocks give the
   figure: `fit.rs:2924`.)
3. **After the boot stage,** in the `snapshots` stage that the btrfs document plans (its stage 1b):
   mount each new filesystem at `/run/bko-holt/fs/<UUID>`, fill it, unmount it. So a power cut
   while 500 GB are filled leaves a machine that starts, as the user decided for snapshots.
4. **One that the boot stage writes to** (a `noauto` line at `/boot`, below it or at `/efi`) comes
   earlier. Today load mounts it in the restored tree before the main restore
   (`unlisted.rs:601`, `:687`). Then the files of the folder below would go onto it, and ours on
   top. New, for one whose files the backup has: not mounted for the main restore, so that the
   folder's files go back to the root; filled at its private path; then mounted at its place for
   the boot stage. The note "it is made empty" goes.
5. `/.bko-holt/fs` is always left out of the main restore. Today that isn't so when the layout has
   raw volumes (`commands.rs:12841`).

- **fstab isn't changed.** The filesystem is there, filled and unmounted, as on the source.
- **If its disk is left out,** a note says how to get the files from the backup.
- **One can't be filled:** the system starts, the filesystem is named, and the run ends with exit
  7, as for a snapshot (`load/late.rs`). Only one of point 4 stops the run.

## 7. The `only_copy` refusal

It stays, with its code and its words. It goes away for a filesystem only when **the record says
that it was read whole, its folder is in the snapshot, and this plan makes and fills it.** A row
in the dump isn't enough. One function answers "is it saved?", for `unbacked`, `has_files` and the
"made empty" notes.

- **Not read whole:** refused, with a new reason: "12 files of it aren't in the backup".
- **No record, or another backup's:** refused, as today.
- **No repository to look in:** refused, and says to give `--repo`. A plan that would need the
  password says that it didn't look; a run that writes looks first.
- **`--accept-empty NAME`** is accepted also for one that is saved, so old scripts work. What the
  backup has of it is restored all the same, and a note says so.

## 8. The stick

- `source open` mounts these read-only outside the system's tree, as it does ESPs, also on plain
  partitions (`bko-stick-backup:1486`).
- The confirm screen lists each with its size, and the room estimate counts them (today
  `bko-stick-lib:1088` counts only what is in the tree). `--leave-out` takes a partition too, and
  the "doesn't fit" menu offers these first.
- `bko-stick-restore`'s check of the restored files covers them too.
- **A dirty log on one of these** stops the stick today. The user decided that on 2026-12-08 (D3),
  when such a filesystem stopped it anyway. The message says to boot the installed system and shut
  it down, which doesn't help here: that system never mounts it. Choice 2 asks again.
- **Two installed systems still stop the stick** (`bko-stick-backup:1480`): it would have to ask
  which is the main one. That is a proposal of its own.

## 9. bko-backup's setup (stage 3)

- A new setup lists each as "will be saved", with its size, and it can be left out by name. As
  today, that isn't offered for one that the system needs. Setup tries the mount, so that a damaged
  one shows while the user is there.
- **What an existing setup left out stays left out.** Setup and `status` say once that it can be
  saved now. One that turns up later is saved, and the result says so; today the run refuses.
- **Until stage 3** the refusal stays, and adds that a stick backup saves the filesystem.

## 10. Old and new versions, and by hand

| | |
|---|---|
| Old backup, new load | no list: as today |
| New backup, today's load | refuses or notes as today. Comes back empty after `--accept-empty`; the files are in the backup |
| The same, and the layout has raw volumes; or a load from before 2026-12-14 | the files also land in the restored system's `/.bko-holt/fs`, and could fill a small root. Said in the backup's README |
| Stock restic or rustic | reads all of it. By hand: mount the empty filesystem at `/mnt/x`, then `restic restore SNAPSHOT:/.bko-holt/fs/<UUID> --target /mnt/x`, and set the owner and mode of `/mnt/x` itself, which that command doesn't [K] |
| A backup with your own archiver | follow each row's `command`, back up its path, unmount. If the mount fails, take the folder away. There is no record, so a restore onto the same disks still asks; `--accept-empty` then fills it |

The dump's schema stays 1.

## 11. Cost, risks, and the other documents

- **Time and room:** the first backup reads everything. No rate for files was measured. A raw
  volume went over the network at 35 MiB/s (nobara.md); at that rate 100 GiB would take about 50
  minutes. Stage 2 measures it. Later backups walk the folders and read what changed.
- **A wrong "saved" loses data in silence.** Hence the record.
- **A damaged filesystem can crash the running kernel** [K]. Today's backup never mounts these.
  `errors=continue` and leaving out those with recorded errors lower the risk; the rest stays. On
  the stick a crash costs only that backup.
- **SELinux:** a running system may show other labels than the disk has, for files of another
  distribution [K]. If stage 3's test shows that, bko-backup doesn't save such a filesystem until
  it is solved.

**To correct in the btrfs document before its stages 3 and 4** (not done here), and in the ZFS one
where it applies:
- its rows go in the new list (with their `subvol` and `exclude`), not in `backup_sources`
  (`holt/src/covered.rs:924`, `zfslost.rs:241`), and count as saved only by the record;
- "bko-backup binds them at the row's path" can't work: `/.bko-holt` would have to be made in `/`,
  and `stage` refuses a folder with files in it (`build.rs:469`). It needs a run of its own;
- a btrfs of which nothing is mounted: the dump must first read its list of subvolumes, or they
  come back as plain folders (`load/commands.rs:10446`). That was about 450 lines here.

**Decisions that change,** for what can be saved: D9's last sentence in stick-stacks.md, with
`DECISION(unmounted-fs-stops-backup)`; later bko-backup's `uncovered`. clonezilla-lessons.md Q2 is
answered: such a filesystem is saved as files, not as an image.

## 12. Stages

Restore comes first, so that no released backup holds what no load can restore. Lines are rough
estimates.

| | What | Lines: code + tests | Done when |
|---|---|---|---|
| before | the btrfs document's stage 1b (agreed, not built): the stage after boot, which keeps the repository's password | counted there | its own tests |
| 1 | **load:** the list, the record, the fill, `/boot`, the space, `only_copy` | 500 + 600 | a hand-made backup of `debian13` with a second disk restores: fsmeta equal, the top folder too; an older load still refuses |
| 2 | **dump and stick** | 450 + 500 | stick backup and restore of the guests below |
| 3 | **bko-backup:** ro-mount's option and gaps, "is it in use?", runs, merge, parents, setup. BackShot1 stops refusing them | 750 + 750 | the live tests below |
| later | two systems on the stick; hidden filesystems; own-tree systems; F2FS | | each its own proposal |

**Real guests** (HoltTest1, and the stick's QEMU cases), each with a spare filesystem: `debian13`
(ext2, ext4 and XFS on partitions, a `noauto` `/boot`); `rocky10-lvm` (on an active volume,
SELinux); `debian13-stack` (in open LUKS, on md, also degraded); `ubuntu26-luks` with an extra ext4
disk. Two refusal tests change: Q38 in stick-backup.md and, in stage 3, F7 in bko-backup.md.
- **Every kind:** SHA-256 of the source disk before and after; clean, dirty, with orphans, with a
  planted ext4 error, and with `tune2fs -e panic` and a damaged folder.
- **Restore:** onto the same disks; onto blank ones; onto the same disks with no record, one of
  another backup, or one that says "not whole" (all three refused); a fault in the fill (exit 7,
  the system starts); power cut in the fill (it starts); `noauto` `/boot` with other files in the
  folder below (both come back in their own place).
- **Record:** one unreadable file; a raw-volume layout with an old `/.bko-holt/fs/<UUID>` in the
  root, with the filesystem saved and not saved.
- **Second backup:** an unchanged filesystem's files aren't read again.
- **Stage 3 also:** the snapshot over a clean and a dirty ext4 and XFS, with a mount tried
  meanwhile (all [K] of section 4); a volume that a running QEMU has; one mounted only in a
  container; a VM started during the read, on the partition and on the whole disk; a clone with the
  same UUID; a full `/run`, before and during the read; SIGKILL in ro-mount, in the read and before
  the merge (the main backup is there and checked, and no part is taken for it); labels on Fedora
  against the stick's.

## 13. Choices for the user

**First, a condition, not a choice:** filesystems that came back empty come back with their files.
That changes what a restore writes, so before stage 1 lands you see the fsmeta comparison and
approve it.

1. **How much, and when?** *Recommended: the btrfs document's stage 1b and its later stages first,
   then stages 1 and 2 here,* load and the stick, about 2,050 lines. Stage 1 needs 1b anyway, and
   a real loss that the recorded machines do show (Timeshift snapshots on `biglinux`) is on btrfs.
   None has a plain filesystem like these, and both backup tools stop today rather than leave one
   out in silence; mounting it before the backup saves it. The stick comes before bko-backup, as
   nothing else runs there and it merges parts already. Stage 3, about 1,500 lines, has most of
   the risk; decide it once these work. The cost: until then such a filesystem must be mounted or
   left out, and a PC with two Linux systems isn't covered, as the stick stops there.
2. **One of these can't be read** (a disk fault, in use, or on the stick a dirty log): leave it
   out, name it, and end PARTIAL, or stop the whole backup, as today? *Recommended: PARTIAL,* one
   rule for both tools. What section 3 lists as "treated as today" still stops it, and so does a
   dirty log on the system's own filesystems. The cost: only the result shows the gap. If you keep
   the stop, the message must say what helps: mount that filesystem once and unmount it, or use
   `--leave-out`.
3. **Only for stage 3: may bko-backup hold a filesystem while it reads it?** Nobody can mount it
   then, which can be hours the first time and is short later. *Recommended: yes.* The other way is
   LVM snapshots only, which leaves plain partitions out. Stage 3 also brings one new refusal: load
   doesn't restore a snapshot tagged `bko-part`, which no tool makes today.
