# What the rescue sticks promise about backing up to the stick

**The rule (user, 2026-12-27): "Unless the OS explicitly makes something
impossible, all promises must be identical."**

"More work", "another design" and "not in the first version" are not reasons
for a difference.  They make a gap, and a gap has a plan to close it
(section 4).

This list covers backing a PC up to the stick's own partition 4, and restoring
it from there.  It is for the Linux stick and the FreeBSD stick.  NetBSD,
OpenBSD and DragonFly sticks don't have this yet; when one gets it, it gets a
column here and the same promises.

Written 2026-12-27, from the code of that day.  The FreeBSD stick is being
built (freebsd-stick-backup.md): its backup side is there since 2026-12-28
(step 5), and so are its menus and README (step 6), on branches.

## 1. The promises

One wording for both sticks.  W1 to W9 and N1 to N7 keep their numbers from
freebsd-stick-backup.md.  Each says what the user gets, not how, so btrfs and
UFS may keep the same promise in different ways.  Where the sticks differed,
the wording here is the one that protects the user's data best, so some lines
are stricter than either stick today.

### The stick will

Backing up:

- **W1** open everything the PC opens at a normal start, or stop and name what
  it couldn't open.  Something the PC itself is set to start without, and that
  isn't there, is named before the `YES`.
- **W2** back up everything it opened, or name what it left out.
- **W3** say PASS only when nothing the PC keeps is missing, but for what W5
  names, and the backup was read back **from the stick** and checked.
  PARTIAL: checked, but something is missing, also when you chose to leave it
  out.  FAIL: don't rely on it.
- **W4** name every ZFS dataset the PC doesn't mount at start, back up the
  rest, and end PARTIAL if one of them holds files.
- **W5** say before the `YES` what is never saved, when the PC has it: ZFS
  snapshots, holds, bookmarks and clones, the contents of ZFS volumes,
  sockets, swap.  ZFS volumes also make it PARTIAL.
- **W6** keep the older backups on the stick, whatever happens to a new one.
- **W7** ask you to type `YES` before the first write to the stick, whatever
  you chose in a menu before.
- **W10** make every check that can refuse before the first write.  After a
  refusal the stick and the PC are as they were, and it says so.
- **W11** offer a dry run: every check, what it would do, and no write.
- **W12** let you leave out a folder, a volume or an empty partition by name,
  never the system's own folders, and name it before the `YES`, in the result,
  in the list of backups and at a restore.
- **W13** say before the `YES` if the backup may not fit, and let you leave
  something out, try anyway or stop.  A stick that fills up spoils no older
  backup.
- **W14** warn before the `YES` if a restore of this backup will be refused or
  will need a decision, and end PARTIAL.
- **W15** store a volume whose contents it doesn't know byte for byte, or stop
  and name it.
- **W16** back up a mirror or array with a missing disk as it is, with a
  warning before the `YES` and in the result, and mark the backup.
- **W17** save the other boot environments, or name each one that it couldn't
  save and end PARTIAL.
- **W18** stop at a wrong password before any write (the FreeBSD stick after
  three tries), ask for a new one twice, and say that a lost one can't be
  recovered.
- **W19** keep backups of several PCs, and several of each PC, on one stick.
- **W20** keep the older backups when a newer image is written to the stick,
  and use them again after your `YES`.
- **W21** leave on the stick a list of its backups, how to restore by hand,
  and backups that stock restic can read.
- **W22** say how long it will take, and say when the stick is slow.

After a power cut:

- **W9** go on as usual when the file system's own quick recovery is enough.
  When it isn't, say plainly that partition 4 is damaged and that BackOtter
  can't repair it, and stop (N13).

Restoring:

- **W8** restore `/`'s own mode, owner, flags, times, ACLs and extended
  attributes.
- **W23** choose no backup for you that wasn't checked, and mark such a backup
  in the list.
- **W24** name the disks it will erase, and write to them only after you have
  typed a confirmation.
- **W25** compare the restored files' owners, modes, times and other metadata
  with the backup, and say if they differ.
- **W26** give encrypted disks back so that the same passphrases open them, or
  say before the erase which won't.

### The stick won't

- **N1** write anything to the PC's disks during a backup.
- **N2** write to any disk but the stick it was started from during a backup.
  (A restore writes to the disks you pick and confirm.)
- **N3** write to external USB disks or SD cards during a backup, or back them
  up.  It reads what is on them (their labels) to tell them apart, and lists
  them.
- **N4** guess which disk a name means.  It refuses, by name.
- **N5** pass over an encrypted disk in silence.  It asks for the passphrase
  or key file, or refuses and names the disk.
- **N6** show or log a password, or store it on any disk.
- **N7** know about disks that aren't plugged in, or data it can't see.  The
  README says that checking this stays with you.
- **N8** repair the PC's disks, or force them open.  A file system that wasn't
  shut down cleanly is refused, with what to do.
- **N9** run twice at once, or go on when it can't tell which stick it was
  started from.
- **N10** delete older backups to make room.
- **N11** write over anything on the stick that isn't its own, or that it
  can't read, unless you name it with an option and the confirm screen says
  so.
- **N12** restore onto the stick itself, or onto the disk that holds the
  backup.
- **N13** recover a damaged backup, or repair a damaged partition 4.  This is
  the policy for the moment (user, 2026-12-27: "we can't recover from corrupted
  archives").  The README says so, and advises keeping a second copy of
  anything you can't lose.

## 2. Who keeps what today

The words:

- **Kept**: I found the code that keeps it, and a test that fails without it.
- **Untested**: the code keeps it, but no test was found.
- **Partly**, **not kept**: what differs is said.
- **BROKEN**: a known fault breaks the promise and backups can be lost.  The
  user decided (2026-12-27) to mark it and not fix it now.
- **Built, not merged**: FreeBSD code with unit tests, on a feature branch.
- **Planned**: in freebsd-stick-backup.md, no code seen.
- **Not planned**: that document doesn't say it.  It is a gap.

The sources:

- **[code]**: read in the code.
- **[test]**: a unit test.  I ran those of the four `test_stick_backup_*`
  files and `test_stick_raw_volumes.py` here: all pass (2 skipped).
- **[Qn]**: a QEMU case in `testvm/realworld/stick-backup-qemu.py`.  It was
  read, **not run** for this document.  stick-backup.md and stick-stacks.md
  hold the results on record.
- **[inferred]**: concluded, not shown.

File names: *backup*, *lib*, *restore* are `bko-stick-backup`,
`bko-stick-lib`, `bko-stick-restore` in `stick/layer/usr/local/bin/`.  *open*
is `holt/src/source/open.rs`.  *plain*, *stacks*, *store*, *raw*, *p4* are
`testvm/test2/tests/test_stick_backup_plain.py`, `..._stacks.py`,
`..._store.py`, `test_stick_raw_volumes.py` and `test_stick_backup_p4.py`.
*slice4* is `holt/src/stick/slice4.rs` on the branch `feat/fsb-slice`.  *run* is
`holt/src/stick/backup.rs` with its tests in `holt/src/stick/backup/tests.rs`,
each named after its promise; *fsource* is
`holt/src/source/freebsd/tests.rs`; **[B name]** is a case of
`testvm/realworld/freebsd-backup-qemu.py`, run on 2026-12-28 (results in
freebsd-stick-backup.md).  *readme* is
`testvm/test2/tests/test_freebsd_stick_backup.py`; *scan* is
`holt/src/stick/slice4/tests/scan.rs`; *found* is
`rescue/src/app/tests/found.rs`; **[M name]** is a case of
`testvm/realworld/freebsd-menus-qemu.py`, run on 2026-12-28.  "Step" is a build step in
freebsd-stick-backup.md.  Line numbers are those of
2026-12-27.

### Backing up

| | Linux stick | FreeBSD stick |
|---|---|---|
| **W1** | **Partly.**  A missing fstab device, or a file system the PC doesn't mount, stops it by name: lib 763, 1039; open 5320, 5622 [code]; plain 314, 435-449 [test], [Q38].  A missing `nofail`/`noauto` device goes on.  On stacked disks (LUKS, LVM, md, ZFS, btrfs) it is on the confirm screen; on plain partitions it is only a line that scrolls by (lib 760).  A disk that is read-only itself is skipped without a word (lib 516) [code]. | **Kept** for what this version opens; the rest is refused by name (*fsource* `a_ufs_pc_is_opened_and_closed`, `a_zfs_pc_is_opened_and_closed`, `fstab_lines_that_cannot_be_opened_are_refused`) [test] |
| **W2** | **Partly.**  Named on the confirm screen: what isn't mounted, isn't open, or is left out (backup 1743-1811) [code]; raw 443, 606; stacks 224-329 [test], [Q37].  Not named there: fstab lines skipped on plain partitions (as W1) [code]. | **Kept.**  *run* `w2_w4_w17_what_is_not_saved_is_named_first_and_makes_it_partial` [test] |
| **W3** | **Not kept.**  See "PASS, PARTIAL and FAIL" below. | **Kept.**  PASS only when nothing but W5's things is missing, and rustic-bko's messages were all kept (64 MiB of them); also PARTIAL when you left something out.  Partition 4 is unmounted and mounted again before all of it is read.  A file that rustic-bko misses with no more than a warning counts too.  *run* `w3_...` (10 tests) [test], [B full, unread, gone] |
| **W4** | **Partly.**  `legacy`/`none` datasets are looked into and those with files named (open 5082-5143) [code]; `holt/src/source/tests.rs` 8735 [test].  A `noauto` or `off` dataset with a real mount point is named, but not looked into (open 4859).  The run ends PASS, not PARTIAL (backup 2463-2465) [code]. | **Kept.**  *fsource* `what_is_not_saved_is_named`; *run* `w2_w4_w17_...` [test] |
| **W5** | **Partly.**  ZFS volumes and swap are named (open 4943) [code]; `holt/src/source/tests.rs` 8818 [test].  I searched for a word about ZFS snapshots, holds and bookmarks, and about sockets in a backup, and found none.  freebsd-stick-backup.md section 4 says Linux warns about snapshots: I couldn't confirm that. | **Kept.**  *run* `w5_...` (2 tests) [test], [B full] |
| **W6** | **BROKEN** (a damaged partition 4, below).  Otherwise a run only adds; nothing deletes an older backup, and a new one counts only after its check (backup 2316-2337) [code]; [Q3], [Q9].   | **BROKEN**, the same fault.  Otherwise kept: *run* `w6_n1_a_stop_at_any_point_closes_everything`, `w6_w19_n10_...`, `w13_w6_a_full_stick_fails_and_the_older_backups_stay` [test], [B stops, pull] |
| **W7** | **Partly.**  `YES` is typed on the usual path (backup 1857, 1861) [code], [Q1].  But after "It doesn't fit" or "leave out again", choosing a number starts the writing without `YES` (backup 1835-1854) [code]. | **Kept**, also after a menu.  *run* `w7_...` (2 tests) [test], [B dry] |
| **W10** | **Kept** for the checks found: they all come before backup 1863 [code]; stacks 478, raw 466, p4 173 [test]; [Q6]-[Q8], [Q12], [Q13], [Q38]. | **Kept.**  *run* `w10_every_refusal_comes_before_the_first_write` [test], [B dry, small, wrong].  One exception, which writes to nothing of yours: some refusals of partition 4 can be known only after its table entry is put back; it is then taken out again (*slice4*) |
| **W11** | **Kept.**  backup 1812-1820 [code]; [Q1] compares the stick's checksum. | **Kept.**  *run* `w11_a_dry_run_makes_every_check_and_writes_nothing` [test], [B dry] |
| **W12** | **Kept.**  backup 916-971, 1601-1611, 1743-1811; restore 1118 [code]; raw 378, 721; plain 574; store 343 [test]; [Q10], [Q31]. | **Kept** for folders and partitions.  A ZFS volume can be named, but its contents are never saved in this version (W5).  *run* `w12_...` (7 tests), `n4_w12_...` [test], [B full] |
| **W13** | **Partly.**  backup 1623-1667 [code]; raw 491, 502 [test]; [Q6], [Q15].  On compressed btrfs or ZFS growth comes out too small: what the disks use, compressed (lib 1078), less rustic-bko's uncompressed count (backup 246-256, 1704-1721).  What a cut-off first run stored isn't taken off the estimate, and a folder inside another one left out counts twice (backup 973, 1609) [code].  No case was found that fills a stick completely. | **Kept.**  Too few free inodes count too, as each file on UFS needs one.  A folder that was left out last time and isn't now counts as new.  What a cut-off run stored is taken off only while this one saves all that it did.  *run* `w13_...` (9 tests) [test], [B small, fullstick]: the last one really fills the stick |
| **W14** | **Kept.**  backup 1553-1560 [code]; stacks 399, 413, 478 [test]. | **Kept.**  load's own plan is made of the dump.  *run* `w14_...` (2 tests) [test] |
| **W15** | **Kept.**  backup 588-720, 2280-2297 [code]; raw 358, 364, 571 [test].  Its QEMU cases Q43 and Q44 haven't been run. | **Kept**, as a stop: it names the partition, and goes on only with `--leave-empty`, always as PARTIAL.  *run* `w15_a_partition_it_can_not_save_stops_it_until_you_name_it` [test] |
| **W16** | **Kept.**  backup 1442-1445, 1756 [code]; stacks 104; `holt/src/source/tests.rs` 1995, 2456 [test]; [Q36]. | **Kept.**  *fsource* `a_degraded_pool_is_opened_with_a_warning`; *run* `w16_...` [test], [B degraded].  But load refuses to make a mirror without its missing disk, on Linux too: the backup says before the `YES` that a restore will refuse it, how to repair the pool, and ends PARTIAL (W14).  Its files can be taken out by hand |
| **W17** | **Partly.**  They are saved (`holt/src/source/extra.rs` 717) [code]; tests 2789-3105 there [test].  One that can't be saved is only a note, and the run ends PASS [code]. | **Kept** as a name and PARTIAL; they aren't saved (D2, section 4 row 14).  *run* `w2_w4_w17_...` [test] |
| **W18** | **Kept.**  backup 1678-1703 [code]; [Q8]. | **Kept.**  *run* `w18_...` (2 tests) [test], [B wrong] |
| **W19** | **Kept.**  One folder a PC (backup, `MDIR`) [code]; store 452 [test]; [Q3]. | **Kept.**  *run* `w6_w19_n10_...`, `w19_...` (2 tests) [test], [B two] |
| **W20** | **Not kept.**  Partition 4 starts right after the image's own partitions (backup 1350), so a larger image can write over its start.  The program then refuses, says the old backups are still there and how to copy them off; only `--wipe-old-backups` goes on (backup 1352-1379) [code], [Q12], [Q20].  They are never used again on that stick. | **Kept.**  *slice4* `a_new_image_over_the_stick_keeps_the_backups` and `backups_from_before_a_new_image_outlive_a_stop_at_any_write` [test]; a new backup onto such a stick wasn't tried in QEMU.  bko-rescue lists and restores them also before the partition is added again, and writes nothing for that: *scan* `w20_a_new_image_over_the_stick_keeps_the_older_backups_for_a_restore` [test], [M older].  An image over 4 GiB isn't built: *readme* `test_w20_the_image_ends_before_the_backups_start` [test] |
| **W21** | **Kept.**  backup 2349-2426 [code]; store 300-343, stacks 760-777 [test]. | **Kept.**  *run* `w21_the_stick_has_a_list_and_the_way_to_restore` [test], [B full]: the image's restic-bko reads the repository |
| **W22** | **Not kept.**  No time and no word on a slow stick were found. | **Kept.**  *run* `w22_the_time_and_a_slow_stick_are_said` [test].  The time is "about", and worked out for the most it should have to write |

### After a power cut, and restoring

| | Linux stick | FreeBSD stick |
|---|---|---|
| **W9** | **Partly.**  A run killed in the middle leaves a sound repository, and the next run passes [Q9], [Q11].  When btrfs won't mount it says "can't mount" and stops (backup 1402) [code]: right, but it doesn't say that partition 4 is damaged and can't be repaired. | Quick recovery built, [B stops, pull]; when that isn't enough it says that partition 4 is damaged and can't be repaired, and stops (slice4 `when_the_quick_repair_gives_up_it_says_so_and_stops`) |
| **W8** | **Kept.**  `holt/src/load/rootmeta.rs`; backup 2084-2093; restore 2562 [code]; store 164, 926; rootmeta.rs 1578, 1959, 2151 [test]; [Q40].  A few ZFS-only file flags aren't kept. | Built, on a branch (`feat/fsb-root`); the user has approved the comparison (D5, 2026-12-28) |
| **W23** | **Partly.**  The newest checked backup is the default (restore 1951-2010) [code]; store 394 [test]; [Q33].  But when none was checked, bko-stick-restore says so and still makes the newest the default [code].  bko-rescue chooses none: `rescue/src/app/tests.rs` 6294, 6353 [test]. | **Kept** by the same bko-rescue.  It finds partition 4 by `bko-holt store scan`: *found* `w23_the_freebsd_sticks_own_backups_are_listed_by_computer`, and Linux's tests [test], [M full] |
| **W24** | **Kept.**  `ERASE` typed (restore 2522) [code].  bko-rescue asks for the last six characters of each disk's serial: `rescue/src/app/review.rs` 1510, `tests.rs` 3523, 3552 [test]. | **Kept** by the same bko-rescue, and Linux's tests [test], [M full] |
| **W25** | **Partly.**  bko-stick-restore does it (restore 2543-2592) [code], [Q40].  In bko-rescue, the program a normal start opens, I found no such comparison. | **Not kept**: it has only bko-rescue.  What it takes: section 4, row 10 |
| **W26** | **Partly.**  LUKS2: the headers are kept (backup 1541-1551) [code]; stacks 1009 [test].  LUKS1: made anew, so a second passphrase is lost. | Comes with GELI, step 8; the plan doesn't say it |

### The stick won't

| | Linux stick | FreeBSD stick |
|---|---|---|
| **N1** | **Kept.**  Each disk is set read-only first (lib 549; open 791) [code]; plain 204-248 [test]; [Q5], [Q13], [Q35] check the disks for writes. | **Kept.**  *run* `n1_...`, `w6_n1_...` [test]; every case of [B] ends with 0 writes to the PC's disks, by QEMU's count |
| **N2** | **Kept** by the code: writes go to `/dev/$STICK` only [code]; [Q5] and [Q35] check the PC's disks, [Q18] and [Q19] a second stick. | Built, for partition 4 (slice4 test 1185) |
| **N3** | **Untested.**  Disks on USB and SD cards are listed as "left alone" (lib 512-526) [code].  A PC whose own disk is eMMC is taken for one with an SD card, so its system isn't found [inferred from lib 519]. | **Kept.**  They are read for their labels, listed, and never written to; a pool that took a device from one is refused.  *run* `n3_external_disks_are_listed`; *fsource* `nothing_of_another_kind_is_opened` [test], [B two] |
| **N4** | **Partly.**  A device that isn't here, or `/` under another name, is refused (open 4713, 5320) [code]; `holt/src/source/tests.rs` 9268 [test].  But another fstab line with a name like `/dev/sdb1` is read in the stick's own numbering, with a note (open 4691; test 9204).  On plain partitions there isn't even a note (lib 742-767) [code]. | **Kept.**  *run* `n4_w12_a_name_that_fits_nothing_is_refused`; *fsource* `fstab_lines_that_cannot_be_opened_are_refused` [test] |
| **N5** | **Kept.**  LUKS and ZFS passphrases are asked for, three tries (lib 1561); a disk that only a TPM2, FIDO2 or clevis opens is refused by name (lib 1508) [code]; stacks 868-922 [test]; [Q5], [Q38], [Q39]. | Refuses by name: **an open gap**, see section 4 |
| **N6** | **Kept.**  RAM file, mode 600, no echo, removed at the end (backup 1233, 1681; lib 1537) [code]; stacks 1046 [test]. | **Kept.**  *run* `n6_the_password_is_in_no_text`; `real.rs` there, `n6_the_password_goes_by_a_private_file_only` (the arguments, the file's mode, no core dump) [test] |
| **N7** | **Kept.**  The README on the stick's config partition: *readme* `test_n7_what_the_person_must_check` [test] | **Kept**, the same file and test |
| **N8** | **Kept.**  lib 652-684 [code]; plain 69-102; `holt/src/source/tests.rs` 1995 [test]; [Q13]. | **Kept.**  *fsource* `nothing_of_another_kind_is_opened` (its case of a UFS that wasn't shut down cleanly) [test] |
| **N9** | **Kept.**  lib 46-55, 426-470 [code]; [Q14], [Q16]-[Q19].  Two different sticks are allowed when the start says which one was used. | **Kept.**  Two sticks: always refused (slice4 test `two_sticks_are_refused`).  Twice at once: the second is refused, exit 2 [B dry]; also while a command of a killed run still works |
| **N10** | **Partly.**  Nothing removes a finished backup [code]; [Q3] counts them.  But a `repo/` whose `config` is missing counts as new, and gets `init` (backup 1600, 2042-2044) [code]. | **Kept.**  Nothing removes a backup.  What a cut-off run stored is removed only from a store that has no backup and no trace of one (D22); a store without its `config`, or without a backup that something names, stops the run (D23).  *run* `w6_w19_n10_...`, `w13_n10_...`, `n10_...` (3 tests) [test], [B full, stops, fullstick] |
| **N11** | **BROKEN** (a damaged partition 4, below).  Otherwise another partition's name or file system is refused (backup 1382, 1399) [code]; p4 173 [test], [Q7]. | **BROKEN**, the same fault.  Otherwise kept: *slice4* `a_foreign_file_system_is_left_alone_unless_told`, `a_partition_4_of_another_kind_is_never_touched`, `a_file_system_that_is_not_provably_ours_is_refused` [test] |
| **N12** | **Kept** for the stick: `rescue/src/app/strings.rs` 646 [code]; `rescue/src/app/tests.rs` 2229 [test].  For another disk that holds the backup (strings.rs 647): **untested**. | **Kept**, also with a second console, and after a new image: `holt/src/other/load.rs` `n12_a_restore_never_goes_onto_the_freebsd_stick` [test].  bko-rescue lists it as "this stick, never a target" [M full] |
| **N13** | **Kept.**  It attempts no repair [code].  The README says so and advises a second copy: *readme* `test_n13_no_repair_and_a_second_copy` [test] | **Kept**: nothing beyond the quick recovery; the same README and test.  When snapshots are lost, the backup says that the files are damaged, and touches nothing: *run* `n10_n13_...` [test], [B fullstick].  bko-rescue says that partition 4 is damaged, not that there are no backups: *found* `n13_...` (2 tests); also when its superblock is so damaged that nothing is recognised, as long as the table has partition 4: *scan* `n13_a_damaged_superblock_is_never_no_backups` [test].  After a new image, with no entry, such backups can't be told from none (W6, N11) |

### PASS, PARTIAL and FAIL on Linux

The exit codes are the same on both sticks: PASS 0, PARTIAL 3, FAIL 1.  Linux
also has 2, for a wrong option, not being root, or a second run.  The meaning
differs:

| What is missing | Linux today | This list |
|---|---|---|
| A folder you left out | PASS, "Done, but ..." [Q10] | PARTIAL |
| A partition left empty (`--leave-empty`) | PASS, "Done, but ..." | PARTIAL |
| A listed file system that isn't open here | PASS | PARTIAL |
| The contents of ZFS volumes | PASS | PARTIAL |
| A dataset or btrfs subvolume that isn't mounted, with files in it | PASS | PARTIAL |
| A boot environment that couldn't be saved | PASS | PARTIAL |
| A volume you left out | PARTIAL | PARTIAL |
| An unreadable file, stacked disks | PARTIAL [Q37] | PARTIAL |
| An unreadable file, plain partitions | FAIL (backup 2174) | PARTIAL |
| A mirror's missing disk, all files read | PASS with a warning [Q36] | PASS with a warning |

Linux sets PARTIAL in backup 2463-2465, for unreadable files, refused restores
and left-out volumes only.

The read-back (backup 2275) reads all data, but partition 4 stays mounted and
nothing empties the memory first.  So it may check what is still in memory,
and miss a stick that stored it wrongly [inferred].

For a mirror with a missing disk nothing is missing from the backup, so PASS
with a warning is right.  freebsd-stick-backup.md, section 4, says "PARTIAL,
as Linux": Linux ends PASS there.

### A damaged partition 4

**BROKEN on both sticks: W6 and N11.**  Known fault, not being fixed for now
(user, 2026-12-27).  Until it is: if the stick says that partition 4 holds
nothing, that a stopped run left it unfinished, or (FreeBSD, after a new
image) "Partition 4 will be added", and it should hold backups, don't type
`YES`.

On Linux:

- If btrfs won't mount, the program says "can't mount" and stops (backup
  1402).  That fits the policy (N13), but it should say it more plainly (W9).
- **If the start of the file system is damaged, the older backups can be
  lost.**  The program then takes partition 4 for one that a stopped run left
  empty (backup 1389-1396).  The confirm screen says it will "finish the
  partition a stopped run left".  After `YES` it formats it (1967-1970).

How sure that is: the program's path is read in the code.  That `blkid` finds
nothing was tried here, on a btrfs superblock made by hand with one byte
changed.  That `mkfs.btrfs` then formats without objecting is inferred: it
isn't installed on this machine.  No test covers it.

The FreeBSD code has the same flaw [inferred from slice4 `look()`]: a
partition 4 on which it recognises nothing is "left unfinished" and will be
formatted.  With a new image on the stick, it is taken for a first run.

## 3. Differences that can't go away

One was found.

**Which PCs a stick can back up.**  Each stick reads disks with its own
system's drivers.

- FreeBSD has no btrfs, so the FreeBSD stick can't back up a Linux PC on
  btrfs, or read the backups on a Linux stick.
- Linux has no GELI, so the Linux stick can't open an encrypted FreeBSD disk.
  Its UFS driver has writing switched off in Debian's kernels 6.12 and 6.19
  (`CONFIG_UFS_FS_WRITE` is not set).

In words for the user: *use the Linux stick for a Linux PC and the FreeBSD
stick for a FreeBSD PC.  Each stick reads only the backups it made itself.*

How sure: UFS writing was looked up in this machine's kernel settings.  "No
btrfs" is from freebsd-stick-backup.md, section 2.  "No GELI" is general
knowledge; it wasn't tried on the stick.

All promises stay the same: each stick names and refuses what it can't open.

These look like such differences, but aren't:

- **UFS has no checksums and no second copy of its metadata; btrfs has.**  No
  promise says that damage heals itself.  Both promise to find it and name it.
- **On some BIOS PCs, FreeBSD's loader asks for the PC's own disk passphrase
  before our menu.**  That comes from how the loader is built.  Whether ours
  can be built without it must be tried.  It is in section 4.
- **The first menus differ a little.**  Both have "Restore this PC", "Back up
  this PC" and "Other Options...", and both sticks can also start a backup from
  item 5 of the console's menu.  The rest: freebsd-boot-screen.md, "Differences
  from the Linux stick's start".  No promise is about where a backup is
  started.
- **FreeBSD can't set a whole disk read-only as Linux does.**  N1 is about the
  result, and the lab measured no writes.
- **No plain-text restore program on FreeBSD.**  Both sticks have bko-rescue.
  Only what it lacks (W25) counts.

## 4. Differences that must go away

In the recommended order (7 and 11, FreeBSD's dry run, choices, warnings and
pools with a missing disk, were done in step 5).  "Approval" means that existing behaviour or restore
output changes, so the user decides first.

| | Stick | What changes | Size | Approval |
|---|---|---|---|---|
| 1 | both | **Not now** (user, 2026-12-27).  **Never format a partition 4 that can't be recognised** (W6, N11).  Only one that is really blank counts as "unfinished": look at the file system's spare superblocks too, and at the marker.  Else stop, and say it may hold backups. | small | behaviour: it stops where it formatted; a bug fix |
| 2 | both | **Say plainly that partition 4 is damaged and can't be repaired** (W9, N13), then stop.  Linux: better words than "can't mount".  A repair offer is off the list for the moment (user, 2026-12-27). | small | no |
| 3 | Linux | **Read the backup back from the stick, not from memory** (W3): unmount and mount partition 4 before the check, as FreeBSD plans. | small | no: the result can only get stricter |
| 4 | Linux | **PASS, PARTIAL and FAIL mean the same** (W3, W4, W17): the table in section 2.  Q10, Q31 and some unit tests change with it, and bko-rescue then calls such a backup incomplete. | medium | behaviour |
| 5 | Linux | **Say what is missing before the `YES`** (W1, W2, W4, W5, N4): snapshots, holds, bookmarks, sockets; skipped fstab lines on plain partitions; read-only disks.  Look into `noauto` datasets.  Refuse an fstab disk name that could mean another disk. | medium | N4 only: it refuses more PCs |
| 6 | Linux | **`YES` is always typed** (W7), also after the two menus. | small | behaviour |
| 9 | Linux | **A new image keeps the older backups** (W20): partition 4 starts at a fixed 4 GiB on new sticks.  The cost is up to 3 GiB of the stick.  Sticks in use stay as they are. | medium | behaviour |
| 10 | both | **bko-rescue compares the restored metadata with the backup** (W25), as bko-stick-restore does.  Not built in step 6, as it is more than a moderate change: see "W25 in bko-rescue" below. | medium | no: it reads only |
| 12 | FreeBSD | **GELI** (N5, W26): FreeBSD can open it, so refusing it is a temporary gap.  Step 8 closes it.  The user accepted that for the first version (D3). | medium | a new restore output |
| 13 | FreeBSD | **ZFS's own encryption** (N5).  Planned "after GELI", but no step has it. | medium | a new restore output |
| 14 | FreeBSD | **Other boot environments** (W17).  The user accepted for the first version that they are named and end PARTIAL (D2).  No step has them. | large | restore output |
| 15 | Linux | **Time and slow sticks** (W22); and bko-stick-restore chooses no backup for you when none was checked (W23). | small | W23: behaviour |
| 16 | Linux | **eMMC**: a PC whose own disk is eMMC is backed up, not taken for an SD card (N3, W1). | small | behaviour |
| 17 | Linux | **LUKS1 passphrases** (W26): keep the header, or say before the erase which passphrases are lost. | medium | restore output |
| 18 | FreeBSD | **The loader's question** on a BIOS PC with GELI: try a loader built without it. | small to try | no |
| 19 | Linux | **What step 5's review found on FreeBSD, and Linux has too** (W3, W12, W13, N10): a file that rustic-bko misses with exit 0 is named and PARTIAL (now only exit 3 is looked at, backup 2173-2186); growth, cut-off runs and nested folders in the estimate; a `repo/` without its `config`. | small | behaviour |

**W25 in bko-rescue.**  bko-stick-restore compares between two runs of
`bko-holt load`: after the files are restored and before the boot loader is
set up, which changes files on purpose.  bko-rescue starts one run that does
both.  So it takes:

1. a compare step inside `bko-holt load`, between those two, asked for by an
   option.  It joins the backup's list of files with the restored system's
   list, both from `rustic-bko ls`.  This is `meta_compare` and `compare()` of
   *lib*, about 300 lines, with their list of expected differences, in Rust;
2. BSD's own cases for that list: UFS and ZFS file flags, ZFS datasets that
   load mounts, FAT;
3. its result in load's JSON events and status (holt-json.md), and a result
   screen in bko-rescue: the restore is done, but these files differ;
4. runs for the time it adds: it lists every file twice.

It is one change for every platform's restore, so it needs its own review and
a round of restore tests.

Limits accepted for both sticks alike: ZFS snapshots, holds, bookmarks and the
contents of ZFS volumes aren't saved (W5).  backup-all-zfs-snapshots.md is the
plan for them.  When one stick saves them, so must the other.

## 5. The rule from now on

- Whoever changes a promise on one stick checks the other stick **in the same
  commit**: this list, the README and the test change with it.
- **No stick is released with a promise that the other lacks**, unless this
  list names it as impossible (section 3), or as an open gap that the user has
  accepted (section 4).
- Only the user accepts a gap.  So far: GELI (D3), and other boot environments
  and ZFS volumes' contents (D2), for FreeBSD's first version.
- "Impossible" needs the name of what in the operating system prevents it, and
  evidence.
- A promise counts as kept only with a test that fails when it becomes untrue.
- When a gap closes, its row in section 4 goes and its row in section 2 says
  "Kept", with the code and the test.
