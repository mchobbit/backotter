# Build spec, stage 1b: the live system first, the other snapshots after boot

For docs/design/backup-all-snapshots.md, stage 1b. Written 2026-12-31 from the code at 2b92ce6dd (`feat/snapshots`, level with origin).
Corrected the same day after two critiques (critique-safety.md and critique-fit.md, cited as S-n and F-n); section 10 says what became of each finding.
Everything here comes from reading. Nothing was built, run or tested.

**How to read the citations.** Paths are below `holt/src/load/` unless they start with `holt/`, `rescue/`, `stick/`, `testvm/` or `docs/`.
No mark: I read that code myself. **[M]**: taken from one of the four map files here, not read again. **[NV]**: not verified by anyone.
**[K]**: from general knowledge of the kernel or of Snapper, not from this repo. D nnn: line of the design. SNAPDOC: docs/design/btrfs-snapshots.md.

**Words.** *Live*: a snapshot the system needs to start (`is_live`, commands/sharing.rs:17-21, 633-668). *Late*: every other one.
*TOP*: the btrfs's top level, mounted by load. *Whole*: made exact from the backup, without an error.

## 1. What 1b promises

1. Once boot has ended, a power cut, a full disk or a hanging archiver among the late snapshots leaves a machine that starts.
   Since slice 9 also a cut or a stop while a snapshot fills the disk: some space stays free (3.9). Not tried yet: whether a machine then gets to a login (section 6, 2).
2. The missing ones can be made later, also after a restart, without running restore or boot again.

What is cut serves neither promise (section 7).

## 2. The rules

| # | Rule |
|---|---|
| R1 | Of the snapshots, `restore` makes only the live ones. A failure there ends the run, as today. |
| R2 | A new stage, `snapshots`, stands between `boot` and `close`. It makes the late ones. A plan has it only if it has steps. |
| R3 | A snapshot that fails in it never stops the run: close still runs, and load ends with 7 and the names. |
| R4 | A list in the btrfs itself says whether the system was made bootable, and which late ones are whole. Close deletes it when nothing is missing. |
| R5 | Try again and Go on after boot: `snapshots`, then `close`; after a close or a restart first `open` and `mount`. Never restore or boot. |
| R6 | Whole ones stay. A subvolume in a snapshot's place that wasn't there when restore began, and that load didn't make, is never touched; that snapshot is named as missing. |
| R7 | Load keeps the repository's secrets in memory from the wipe until its last archiver run, and only if this run still has late snapshots to make. |

R1 brings back "live first", which the user chose against on 2026-12-26 because of the room it takes (`DECISION(oldest-snapshots-go-first)`,
late.rs:359-361; SNAPDOC 490-496). Without it, promise 1 fails for machines whose live snapshot is made from an old one. **Choice 1.**

"The live system is complete" needs no check of its own. Every live step's failure ends restore; boot has its own checks; each stage
ends with a sync of all targets (`settle_stage`, exec.rs:2980). `snapshots` refuses to start unless `boot.done` or the list's word `booted` (3.3)
is there. Load prints "The live system is complete. Now the other snapshots." as the stage begins.

## 3. How it works

### 3.1 Which snapshot is made from what

- Order: live first, then late, each group in today's order (`gen`, shared.rs:705-715). Decided once, in `plan_making` (shared.rs:663-877),
  because the IDs are given there. `interleave` (shared.rs:1109) orders each group by itself. `Facts` gets the live rule as a closure.
- **Family, origin and anchor are still found in today's order** (shared.rs:751-778); only then are they split into live and late. If the sort came first, a live copy of
  an old snapshot would find no base and be made as a full copy (shared.rs:783-789).
- Then each takes as base the first of its chain (`Plan::bases`, shared.rs:195-208) that is made before it; its nested ones go by that base too.
  MicroOS's waiting slot 7 so falls through its old slots to slot 3, the running root.
- One addition: a late snapshot that a live one was copied from has that live copy first in its chain. So the two still share.
- Room: today's worst example (two old snapshots, a writable copy of each) takes 150 MiB now, 450 with live first alone, **300 with the addition**
  (worked out from shared/mounted_tests.rs:983-1042, not run). The map says 150 is possible with "the nearest relative in either
  direction"; I don't get that, since `nearest` finds `@home` first (shared.rs:1056-1077).
- The dump works out the same order to measure sizes (holt/src/report/btrfs.rs:862-872), but knows no fstab lines there. It uses what it has of the live rule; where that differs from load's, only the estimate is off, and load then counts more (`made_from`).
- `--read-back` for every late one: boot has changed live files by then. Today only live and mounted ones have it (commands/sharing.rs:459-465).
  An archiver that compares by itself isn't slowed down (`compares`, snapshots.rs:678-682).

### 3.2 The stage's steps, per btrfs

First, on every btrfs with late snapshots: the word `booted` goes into the list, if `boot.done` is there (else it must be in it already; 3.3). If a list can't be written, no snapshot of any is begun, and load ends with 7. Then per btrfs:

1. Mount TOP (`subvolid=5,noatime`), note its times (`opening` and `keep_times`, commands/sharing.rs; `booted` has its line in the list by then, and has put back the time from before a cut, 3.3). Take the read-only flag off the live subvolumes that hold a late one's place, and off the top level, if they have it.
2. Each late one: `make`, `nest`, `fill`, `place`, then **its read-only flag at once**, then its files beside it (3.7). Those filled in place: `fill` and the flag only.
3. ID checks of the late ones, also of those already whole; the read-only flags again where one is missing.
4. Quotas on, groups, limits, rescan (commands/btrfs.rs:611-664).
5. Set the flags of step 1 again. Put TOP's times back, unmount.

Then once, for the whole stage: zero the secrets. If nothing is missing: the mark `RUN_DIR/snapshots.done`, as boot has `boot.done`; restore's start removes it.

- **A stop** (bko-rescue's, or a signal) leaves them as a cut does: step 5 doesn't run. Status and the next run's end text say that they may be writable, and quotas off.
- **Why the flags of step 1.** Boot sets them at its very end (`boot_tail`, commands/boot.rs:1248-1295), and `rename` needs its parent writable (snapshots.rs:697-719). `shared_ro_off`
  (commands/sharing.rs:398) is the pattern. A cut in the stage leaves these writable until Go on. No end text can say so: a run that is cut off has none, and after a failure step 5 still runs. In the corpus only slots' own `/etc` lie in a read-only subvolume, and no btrfs with subvolumes has a read-only top level; a user's can.
- **Why the flag at once.** After a cut the system is used, and a snapshot without its flag could be changed and still count as whole.
- Every step here is marked late, the mount of TOP as `Kind::Opens`, so none can end the stage. Today `ensure`, `set-default` and "quota on" have no such mark; the first two stay in restore.
- A failed sync at the stage's end still ends load with 1, as in every stage: the disk itself is failing then.
- TOP mounts, the archiver's profile, `restore.help` and the repository's environment are made in restore today (commands/restore.rs:346-402).
  The stage makes its own, since it may run alone.
- Close unmounts everything, so the late ones aren't mounted in the target after they are made.
- `space()` gets the format and restore steps only (commands.rs:338). It must get this stage's too, or the late snapshots drop out of the figures.
- Stays before boot: `ensure`, `set-default`, thin and raw volumes, the root's own metadata, the atimes' listing.
- **Boot must leave late ones alone**: `read_only_subvolumes` (commands/boot.rs:1299-1310) leaves out shared ones, but not those filled in place.
  Those would be read-only before they are filled.
- Quotas are off if the machine stops before step 4; Try again or Go on turns them on (D 750, accepted there). If all snapshots of a btrfs are live, its quotas stay in restore.

### 3.3 The list on the btrfs

**Built in slice 5** (`load/state.rs`, and `load/snapshots.rs` with `--late`); the plans have its steps since slice 8.

`TOP/.bko-holt-state`, mode 0600, plain text, on each btrfs with late snapshots. A first line for the reader, `backup "ID"` (resolved, never `latest`, unless the archiver doesn't say), then:

| Line | Means | Written |
|---|---|---|
| `booted` | the live system is complete | by the stage's start, on all btrfs's at once |
| `changed SECONDS` | TOP's time of change before the first late one is made | with `booted`; a later start of the stage puts it back |
| `ours UUID` | restore may fill or replace this subvolume | see below |
| `begun UUID` | it had no files when it was first filled in its place, so `aside` may empty it | by `fill` |
| `empty UUID` | load left it empty in its place; with files since, it counts as somebody else's | by `aside` |
| `whole UUID "PATH"` | this late snapshot is exact (the path as in JSON) | by `fill` |

- **Restore's start** makes the list, or takes `booted` out of the one there, before its first write. Each subvolume that stands in a late one's place then is `ours`: `format`'s empty ones, those filled in place,
  and an earlier restore's. So a second restore over a finished system makes them exact, as today (snapshots.rs:506-513). `whole` lines stay under today's rule: the same backup, by its ID (exec.rs:2382-2387).
  One thing more: not if the list said `booted`. The system may have been used since, and a writable snapshot changed; it is made exact again then. (Today a restart loses the marks, with the same outcome.)
- **Boot's start** takes `booted` out too. Without this, a cut in a second restore or boot would pass for a complete system.
- The empty ones that load itself leaves in a place (`aside --stays`) are `ours` too, but only while they are empty: who starts the system may store files there. Filling one takes `empty` away.
- `begun` goes once the snapshot was whole and a new restore begins: what is in it then may be its user's, so `aside` doesn't empty it.
- **`make` looks first**: a subvolume in the place that is neither `whole` nor `ours`, with files or not, is a failure of its own, "something else is there". `aside` then touches nothing there. (Today `make` clears it,
  `aside` makes it read-only, `rename` deletes an empty one: snapshots.rs:506-513, 857-858, 705-706.)
- **Order in `fill`**: `syncfs`, whose error is this snapshot's failure; the `whole` line; `syncfs`; only then the rename. Else a power cut leaves "whole" on the disk and empty files in the snapshot.
  A file's own fsync isn't enough: it may be only in btrfs's log tree, which status doesn't read [K].
- **`whole`, but gone from its path**: deleted since, by Snapper's cleanup or the user. Not made again, said once, not counted as missing.
- **Close** deletes all lists, after its own sync (exec.rs:2545) and before its unmounts, if `snapshots.done` is there. A failed flag or quota step keeps them; what the backup hasn't got doesn't.
  A cut can come between two lists, and the machine may restart. A btrfs without a list then counts as finished if another list says `booted` and this session ran no boot: the stage leaves it alone (`RUN_DIR/btrfs.ended`).
  (Found with the test on two real btrfs's. Before, the stage failed there at every try.) In the session that ran boot, a list that is gone is still an error.
- It replaces `RUN_DIR/btrfs.whole` and `btrfs.begun` for the late ones; the live ones keep those.
- **Status reads it** through a read-only mount of TOP. If a later power cut left a journal, a plain read-only mount would write to the disk:
  use `rescue=nologreplay` when the btrfs isn't mounted yet [NV: that this works in the rescue image and beside a mounted tree].
- **A hibernated system.** To mount its btrfs and add to it would destroy it at the next start [K]. So where the list says `booted`, `mount` first looks at the target's swap partitions with the probe that is there
  (holt/src/probe/misc.rs:21) and refuses: "start this system and shut it down". A swap *file* isn't seen; the end text asks for a full shutdown.
- **Limits.** `--through boot`, then `close`, then a restart: no `booted`, so Go on starts at restore as today, over whatever was changed since. The end text of such a run says: make the snapshots before you restart. Since 2027-01-02 status says first that the system may be complete, and names no stage that erases it (holt-json.md, `doubt`). The same for a power cut in the seconds between boot's end and the stage's first step.
  One filled in place and not whole is made exact again: changes made in it since are lost, and the end text says that it is unfinished.
  A `nofail` line with `subvolid=` for a late one may meet another subvolume with that ID after a cut; the ID check names it, but only at Go on.
  A LUKS container with only a temporary key can't be opened again after close (status.rs:821 [M]). The end text of a run that ends with 7 says what is needed then: the system's own key file, by `--key-file`.
  The system was used between a cut and Go on: TOP gets back the time of change that the restore gave it, not a later one.

### 3.4 Status, events, exit status

**Built in slice 5** (`load/snapstage.rs`, `status.rs`), and in slice 8 the two points on "due" and exit 7, and the texts: text mode's status, and a run that ends after boot or closes then, say that the system is complete, what is still to come, and how to make it (`Seen::to_come`). Different from the plan, or added to it:

- Status reads a list in a mount of its own, which no other program sees and which ends with the program that reads it: read-only, with `rescue=nologreplay`, so nothing is written to the btrfs, not even the end of its journal. Tried by hand on kernel 7.3.4, as root: beside the same btrfs mounted read-write, and on one left by a power cut. Not tried in the rescue image.
- `booted` counts if each list **that is there** has it. Close deletes the lists one by one, so a cut between two leaves only some.
- No list at all, with the restored tree mounted: the row is done. A system restored by an older load has none, and nothing says that one is missing.
- A list that still can't be read once the containers are open: no Go on, with the reason. The same where one list says `booted` and another doesn't: a write failed, or a second restore was cut off.
  `list-booted` doesn't take the word back from the others when one can't be written: after a restart Go on would then restore over a complete system.
- In these cases, and with a list of another backup, text mode's `--through restore` and further stop before `mount`, `restore` and `boot` too, unless this session's restore began on these targets. To restore over that system takes `--only restore`.
- Boot's start removes `snapshots.done`: that mark says that the live system is complete. It counts only for the backup that it is of.
- Also taught the new name: `keys_done_late` (or `--through close` after a complete restore asks for the keys again), `restored_nothing`, the check of `--repo-file`, `keptwipe.rs`, `kernelfs.rs`.
- `--repo` is asked for only by `--only snapshots`. Without `--repo` a plan has no steps of the stage, so `--through close` has nothing to run there.
- The check for hibernation (3.3) looks at swap partitions and volumes, not at a swap file. It is made before `mount` and before `snapshots`, also where a list can't be read.

- A row `snapshots`: done; "3 of 14 missing" with names; "not made yet". No row where the plan lacks the stage. `all_done: false`; `next: snapshots` while the tree is up, `mount` once it is closed (since 2027-01-02 `open`, where its containers are closed too, and `close` where something that the restore made is gone: never a stage that erases the system; `load/found.rs` decides it; holt-json.md, `next`).
- **With `booted` in all lists, the rows `restore` and `boot` read done.** Otherwise text mode's own advice after a restart, `--only open` and then `--through close` (exec.rs:4279), runs both again: `--through` goes by the rows
  (exec.rs:1989-1992), and the restore row says "Partly: opened here" (status.rs:1401-1417). `resume.stages` leaves both out as well, in both of its ways (status.rs:2090-2109, 2384-2401; the second takes every stage from `next` on).
- **The list can't be read while its container is closed.** `resume.stages` is then `["open"]` alone, with `ask_again: true`: the caller runs `open`, asks status again and takes the stages from that answer (D 362-364).
  A caller that doesn't know this stops after `open`; it never restores over a system in use.
- A list of another backup: no Go on. If the ID can't be asked, or there is no `--repo`, status takes it as the same and says so; the stage itself asks before it writes (`id_now` must ask for `snapshots` too, snapid.rs:78-93).
- The mark of the missing ones says of each whether this stage named it. The next run of the stage drops those, and keeps what the restore stage named: a live one without the ID that fstab goes by stops the start, however well this stage goes.
- **Which advice at the end.** "Now or later" only if the lists say `booted`. Else: make them before the restart, as load would restore over the system after it. That the system is complete is known by `boot.done`, or after a restart by the lists, which are read before close shuts their container.
- `own_files` in status: the list's place in the restored tree, where the top level is mounted in it (KDE Linux). The three comparing scripts leave it out.
- The "due" mark goes (exec.rs:3267-3274; status.rs:1389-1395, 1442-1444): it sends Try again through restore and boot.
- `snapshots_missing` also lists late ones not made yet, with the new state `not-made-yet` and their places. The three scripts that compare before boot
  leave those out by themselves then: they ask for `places` (stick/layer/usr/local/bin/bko-stick-lib:103-111; also bs1-common).
- Exit 7 and the event `failed` come from this stage, with its name. The condition is at exec.rs:3308, the name at 3311.
- `--through close` on a system without late snapshots: no heading, no `skip` event. `--only snapshots` there: "nothing to do", exit 0
  (bko-rescue may run every later stage; review.rs:914-917). Without `booted` or `boot.done`: refused, "boot first".
- A new entry `snapshots_stage` in `FEATURES` (jsonout.rs:63).

### 3.5 The secrets

Kept as the user decided on 2026-12-25 (D 375). Details:

- **Read** just before the wipe (exec.rs:2717), only if this run holds `snapshots`, the plan has it, and it isn't done.
  If a file can't be read: warn, go on with boot, and count the snapshots as missing.
- **Handed over** when an archiver step starts, not in the plan, so the plan's text and `plan_sha256` don't change. Password and sftp key: a file
  in memory, made for that run (needs the trial by hand before slice 2; reuse `anonymous` and `shown_in_proc`, holt/src/lukscopy.rs:558-596). REST: the `Address` itself, which
  zeroes itself (holt/src/repofile.rs:57-61); `read` refuses a symbolic link, so `/proc/.../fd/N` can't be used for it.
- **Zeroed** after the last archiver step, before any program of the restored system runs again, and on every return or panic.
- **Boot's programs** no longer inherit the archivers' and storage services' variables. Today they do: nothing is removed (exec.rs:114-118).
- **Core dumps** are off only with `--json` today (mod.rs:1272); the design says "already". Then for every writing run.
- **`snapshots` without boot** reads the files by their paths, zeroes the `--wipe-secret` ones afterwards, also on failure, and sends `keys_done` with its own stage name. It doesn't
  write the mark `keys.done`, which means that boot's key steps ran. A stage that is skipped as done, or refused, leaves the files to the caller, as boot does: after a refusal the next try needs them.
- **No `--password-file` in text mode**: the archiver would ask again after boot. The plan says so in advance.
- **Differences from the design, said plainly.** (a) In text mode a signal ends load at once: the kernel frees the memory, but nothing zeroes it first (D 399 wants that).
  (b) No `mlock` (D 396): our rescue image never turns swap on (stick/make-img.sh:1022), and the file in memory couldn't be locked as easily. On another live system with swap, a secret could reach it.

### 3.6 After the snapshots: the boot menu; and transactional systems

- **Transactional systems.** Boot's checks no longer *fail* for a missing old slot, as the design says; since 1a they warn (transactional.rs:274-300, `old_slots` 493-505).
  In boot that warning is now a plain line (built in slice 8): "a snapshot that isn't there yet: that entry starts once it is made". No second check after the stage: the end text names each missing one. (Lost: a word about a slot that is whole but has a boot entry for another kernel.)
- **Boot menu, only with grub-btrfs** (built in slice 8; slice 6 is dropped). Nothing runs in the restored system after boot. Instead, boot leaves the backup's own list of snapshots, `grub-btrfs.cfg`, as it is.
  Where the plan has late snapshots and the restored system has the package grub-btrfs (or BigLinux's grub-btrfs-timeshift), boot makes `/run/bko-holt/grub-btrfs` first, and its menu step gets
  `GRUB_BTRFS_GBTRFS_DIRNAME=/run/bko-holt/grub-btrfs`. grub-btrfs then writes its list there. Without late snapshots the step is as before.
  It is the same where boot runs by itself without `--repo` (`--only boot`, as `ht1.sh`, bko-rescue's Try again and a restore by hand have it): until 2027-01-01 that run lacked the variable, and grub-btrfs deleted Garuda's list.
- Why: with the late ones not made yet, grub-btrfs would delete the backup's list, or write one without them. And grub.cfg itself doesn't change with the snapshots: on the images of Garuda and BigLinux it was the same with and without them (tried by hand, 2026-12-31).
- So the menu keeps the source's dates; a list made anew had the day of the restore for each.
- Not Tumbleweed or AnduinOS: openSUSE's snapshot menus come from the backup (D 224), and docs/design/anduinos.md names no grub-btrfs.
- Limits. An entry of a late snapshot that is missing doesn't start, until grub-btrfs next makes its list. That goes for all of them after a restore by hand that never makes the late ones. A system that sets the variable in `/etc/default/grub-btrfs/config` goes by its own value, and grub-btrfs 4.11 doesn't know the variable: both make the list anew, as before.
  If the backup has no `grub-btrfs.cfg`, the restored system has none until grub-btrfs next runs. The machine starts without that file, and with an empty one (read in the sources; only "missing" was seen on real starts).
- Corrected: to write into the old grub.cfg isn't special to GRUB 2.12. All versions looked at (2.06 to 2.16) do that.

### 3.7 Files beside a snapshot (`info.xml`, `info.json`)

They stay in the main restore, unlike D 208-213. Today a failed snapshot's are deleted (`tidy`, snapshots.rs:887-905), so a later try couldn't bring them
back. Now they are renamed to `.bko-holt-<name>` in the same directory; but those of one that the backup hasn't got are deleted, as no later try makes it. Naming them back is a step of its own for each late one, also for one that is whole already, and never over a file that is there; its failure counts as one of that snapshot.
That keeps their metadata exact and needs no more archiver runs.

Limit: if the power fails before a late snapshot is made, Snapper's `info.xml` is there without its snapshot. Snapper doesn't list it while it is missing (seen on Tumbleweed, test 1). It lists it once it is there, and doesn't use its number again, as the directory stays: a new snapshot gets the next free number (both tried with Tumbleweed's Snapper 0.13.1 on a copy of test 1's disk, with snapshots made by btrfs in the place of Go on's). If its cleanup deletes that directory, Go on makes the snapshot without its `info.xml`.
Timeshift is a case for the design's stage 3, which brings its snapshots: it deletes all there is of a snapshot without `info.json` (comment above `tidy`), so a renamed one could be lost there.

### 3.8 bko-rescue

- Memory doesn't outlive a process, and Go on and Try again run each stage in one of its own (review.rs:903-927; restore.rs:2408). `--only boot` would wipe the password just typed, before
  `--only snapshots` starts. The design doesn't cover this. Rule: **if boot is still ahead, boot and all after it are one run, `--through close`.** After boot each stage may be its own run.
- **Go on by opening asks twice**: `runs_of` makes all runs from one answer today (review.rs:903-914). With `ask_again`: run `open`, ask status, then make the rest.
- After the wipe, `open`, `mount`, `snapshots` and `close` are allowed. The Repository step comes first, for the password. Today only mount, boot and close are (restore.rs:2358).
- `snapshots` is an optional row: three places take "all stages" for a whole restore (restore.rs:610-618, 676-683; demo.rs:1300 [M]).
- `bko-stick-restore` erases the disk after a restart, as today: promise 2 gives it nothing. Its text says so already (stick/layer/usr/local/bin/bko-stick-restore:1825-1829).
- An older bko-rescue with a new bko-holt turns Go on off where `resume.stages` has `snapshots` (plan.rs:1153-1161). **Not where it is `["open"]` with `ask_again`**: it knows `open`, doesn't read `ask_again`, runs `open` and shows "Done".
  So no image may have a bko-holt with slice 8 and a bko-rescue without slice 7.

### 3.9 When not all fit

The user's decision stands: go on, keep some space free, skip what would use it, prefer the newest, name the skipped before the erase and at the end.

- The plan chooses the order once. If the figures say that all fit beside the reserve: today's order. Else newest first, by today's order reversed (not by Snapper's number, D 286: after a rollback its number 1 is the newest state).
- "Fits": the sum of `adds_most_bytes`. Without figures: the source's `bytes_used` and the reserve.
- **The reserve is watched while an archiver writes** (D 301): `Host::run` (snapshots.rs:155-162), which waits for it anyway, looks at the free space ten times a second and stops it below the reserve. **Built in slice 9**, as the next part says.
- One that reaches the reserve, or finds no room, is deleted, and **the next is tried**.
- Every one is tried. (The design leaves out one whose `adds_bytes` are over the room already. Those are the source's figures, so that could leave out one that fits here. It costs time only.)
- Newest first, a late one is made from the nearest one of its family already made.
- **What can't be kept as decided.** If the figures were wrong in today's order, the newest may still be the one missing. The design's switch in mid-run would repair that; I propose not to build it. **Choice 2.**
- The order fixes IDs, and `format` needs those. So where not all fit, load works out the whole plan twice, as "How the order is chosen" says.

**How the order is chosen** (slice 10; `build` in load/commands.rs, `newest_first` in load/shared.rs).
- `build` makes the plan in the source's order. Its space check, which comes last, notes each btrfs that may not hold all. If there is one with snapshots made after boot, `build` makes the plan again, with the newest first on those btrfs's. Otherwise the first plan stands, so nothing changes where all fit.
- *Not all fit* if: the live system may not fit beside the reserve; or the sum of `adds_most_bytes` is over what is left. If figures are missing: if the source's `bytes_used` and the reserve are over the size.
- *What goes by an ID.* A late snapshot that a line of fstab (`noauto`, `nofail`) or a boot entry mounts by its ID, or a mounted one that needs its ID for another reason, is made before the newest, in the source's order. So it keeps its ID, and so do the live ones. Otherwise the line would find nothing to mount; or the snapshot would be filled in place, which could cost a live one its ID.
- *What each is made from.* The next newer one of its family; the newest from the live subvolume, or its nearest live relative. One that has a live copy is made from that copy. So two that were next to each other on the source still share.
- *The IDs.* The newest keeps its ID if it can. The older ones get the IDs after it, as an ID can't be lower than one given before. The plan has a note for each.
- *The names before the erase* are an estimate. The dump counts a file that several snapshots share for the oldest of them; newest first, it comes with the newest, or with the next one that finds room. So the sum is about the same, but not each one's part. The warning therefore names each one that may be missing by the most that it can take, also where one before it that it would be made from finds no room, and never one as surely missing. Where one family holds all the snapshots, those are usually all of them. Exact names need a second measurement in the dump, newest first.
- Where not all were measured and the source had more in use than fits, or there are no figures, it says that it isn't known which will be missing. Where the live system leaves less than what stays free, it names them all.
- *Those filled in place* still come before the others, as others may be made from them; the newest of them first.

**How the reserve is watched** (slice 9; `Room` and `watched` in load/snapshots.rs). The plan has the figure: `fill` of a late snapshot has `--keep-free BYTES`. A live one has none, as it must be made.
- At least 256 MiB stay free while a late one is written, or a tenth of a btrfs under 2.5 GiB, also where the reserve is less: a source with nothing free gave a reserve of 0, and so no watch. With less than about 200 MiB the watch comes too late (the table below). A source with less than 512 MiB free can so lose a snapshot that would just have fitted.
- Of a btrfs on a whole disk, or with one among its devices, the target's size counts. LUKS or an md array on whole disks that are bigger here counts as so much bigger.
- *Too little is left* if `statvfs` has less than the reserve; or if it has less than half of it once what is written but not on the disk yet is taken off (`bytes_may_use` and `bytes_reserved` of the data, in /sys/fs/btrfs/UUID/allocation).
- If so, the archiver is paused (SIGSTOP), what is written is brought to the disk, and load looks again: data that compresses takes less than the counters say. With enough room then, it goes on.
- Otherwise the archiver is killed, the step ends with 29, the snapshot is deleted, and the next is tried.
- If the step itself is ended (load passes a SIGTERM on to it alone), the kernel kills the archiver with it, also while it is paused.
- When the archiver has ended well, load syncs and looks once more: with less than the reserve free, the snapshot doesn't count as whole.
- Where /sys has no such counters (a btrfs that keeps data and metadata together), `statvfs` alone counts.

Measured by hand on Cinqcent, 2027-01-01 (kernel 7.3.4; btrfs's of 1 to 8 GiB in files, metadata twice, in RAM and on an SSD; `dd`, small files, and rustic-bko from a local repository):

| | Result |
|---|---|
| `statvfs` alone | wrong by all that is not on the disk yet: 1 to 2.5 GiB here. With eight fast writers it still said "4.5 GiB free" when the disk was full, so a watch by it never stopped them |
| `statvfs` less the two counters | right to 1 MiB for data that doesn't compress. The design's sum (unallocated and free in data chunks) gives the same, with more to read |
| the same, with zstd and data that compresses to half | 0.2 to 1.1 GiB too low, as the counters have it uncompressed. Stopped by that alone, rustic-bko left 1317 and 1453 MiB free where 1024 were to stay |
| so what isn't written may take half of the reserve | compressed: 1074 and 1079 MiB were left of 1024, which is right. Not compressed: 458 and 470 MiB, until the snapshot is deleted |
| so the writer is paused and all is brought to the disk before that is believed (Czerny, 2027-01-01) | 4.8 GB that compress to a quarter, 512 MiB to keep: at the lowest 1038 MiB were free and 987 not written, and 581 MiB were left at the end. So it went on, where it was stopped before |
| how fast rustic-bko writes | up to 1.4 GiB a second. Looking once a second it was 590 MiB past the limit, ten times a second 8 to 110 MiB. A look takes about 60 microseconds |
| the disk, copied as rustic-bko was stopped | 2 to 3 GiB free, as little of the snapshot was on it. It could be mounted, and took 300 MB of new files |
| after `btrfs subvolume delete`, `filesystem sync` and `subvolume sync` | not all room was back in 2 of 3 tries with 60,000 files; after one more `filesystem sync` it was. Load now does that too |

*The reserve's figure.* "What was free there" was the size less `bytes_used`, which counts the metadata once. In the corpus that is 0.4 to 1.9 GiB more than was free. On a disk of the same size, a nearly full source would so have lost a snapshot that fits. Now it is at most what the source's own `statvfs` said (`available_bytes` of its mount), if the dump has that.

## 4. The slices

Lines are changed lines with tests, my estimate; golden plans not counted. Each leaves the tree green. The stage appears only with slice 8; until then 2, 5, 6 and 7 are code that only tests call.

| # | Slice | Lines | Needs |
|---|---|---|---|
| 1 | Boot's programs get no repository variables; no core dumps | 200 | - |
| 2 | Secrets kept in memory | 450 | 1, the trial by hand |
| 3 | Scripts and testers know the stage | 400 | - |
| 4 | Live first, still inside restore | 550 | **Choice 1** |
| 5 | The list on the disk; the stage's name and status | 800 | - |
| 6 | Dropped: the boot menu again (3.6) | 0 | - |
| 7 | bko-rescue knows the stage | 550 | 5 |
| 8 | The late snapshots move behind boot | 650 | 1-7 |
| 9 | The reserve, watched while an archiver writes | 200 | 8, **Choice 3** |
| 10 | Which come first when not all fit | 350 | 9, **Choice 2** |
| 11 | The three scripts compare the late snapshots once load has made them | 200 | 8 |

About 4,350 in all. Slice 5 may be merged in two parts: the list and R6 (450), then the stage's name and status (350).
A decision of the user's gets its `DECISION(...)` marker in the slice that builds it.

First let batch 1 of the code review land: it has uncommitted work in `exec.rs`, `status.rs` and `commands/format.rs` (~/backotter-work/cr-b1). Slices 4, 5 and 8 meet it.
Its later issues 16 (quota limits), 51 (endless loop at restore.rs:1151) and 63 (signal in a clean-up step, exec.rs:2704) are in code 1b moves. **51 before slice 7, 63 before slice 8**, by whoever has that batch.

**Slice 1.** `exec.rs` `run_cmd_on` and its JSON twin (:984 [M]): remove a fixed list of names from every step that isn't the archiver's (`RUSTIC_*`, `RESTIC_*`, `OPENDAL_*`, `AWS_*`, `RCLONE_*`, `B2_*`, `AZURE_*`, `GOOGLE_*`, `ST_*`, `OS_*`); an archiver step's child bko-holt keeps them. `mod.rs:1272`: `no_core_dumps` for text mode too.
Tests: a boot step sees none, a `fill` step sees all. The list of names is fixed, with its sources in a comment. Useful alone.

**Slice 2.** *First, by hand:* both archivers read a password and an sftp key from `/proc/<pid>/fd/N` (a file in memory, mode 0600), over sftp, REST and a local repository [NV today]. If one can't, this slice needs another way.
Then new `load/reposecrets.rs` (`load/kept.rs` exists and is for boot's files): `read(opts)`, `give(cmd)`, zero on drop. `Cmd` gets marks for where the password and key files stand; no search in shell text. `anonymous` and `shown_in_proc` move to a shared file. exec has the hook before the wipe, not reached while no plan has the stage.
Tests: the value handed over is right, mode 0600, not inherited; the plan's text and hash don't change; a missing file gives a warning; zeroed after use, on an error and on a panic (the zeroing goes through a function that a test can watch).

**Slice 3.** `holttest1d/ht1.sh:5668` adds `snapshots` only if the plan has its heading, and `:5702` gives it `--repo`; a setting "ends with 7, and these are missing"; `resume_reboot` (:5779-5801) asks status again after `open` where `ask_again` says so. Lists in `ht1-offline.sh`, `ht1-lib.sh:625`, `ht1-json.sh`, `ht1-json.py`, `backshot2/bs2-offline.sh`, `test2/t2lib/plandiff.py`, `rows_holt.py`, `og2/og2lib/loadkill.py`, `rescuegrind/l5.py:341`, `rescue/holt_schema.py:47, 468-469` ([M] but the first two and holt_schema), and `holt_schema.py:296` (`not-made-yet`).
Fixed stage lists to look at, not all to change: `holttest1d/cmp-loop.sh:489`, `cmp-wd.sh:433`, `cmp-rig.py:113`; `rescue/make-disk-fixtures.py:354`; `test2/tests/test_restore_retry.py:70`. `bko-stick-restore:1825` greps `^next: mount`: still right after a close (3.4).
`bko-stick-lib` and `bs1-common`, both copies: `lacking ... text` also skips `not-made-yet`. The results of the three comparing scripts then say: "N snapshots were made after this comparison and weren't compared; load checked their contents". The comment at bko-stick-restore:2440-2444 ("nothing after the restore stage reads it").
Prep scripts for the guest tests of section 6: a damaged repository file, a small disk, a cut at the third snapshot. Tests: the self-tests of each; an old bko-holt gives the same run as today.

**Slice 4.** `shared.rs` `plan_making`, `Plan::bases`; `commands/btrfsplan.rs` `plan_of_snapshots` (524-557) and `report/btrfs.rs:862-872` pass the live rule, so that dump and load agree as far as the dump can tell (3.1). Out: `oldest`, `gone`, `needed`, `FREE`, `btrfs.made`, the retry loop (late.rs; exec.rs:2743-2765). `space.rs` note and `missing()`. Marker: a new `DECISION(live-snapshots-first)` in place of `oldest-snapshots-go-first`; SNAPDOC 487-520.
Watch: a second run of restore over finished snapshots could free room by deleting; that goes too, and the message says what to delete.
Tests: a live copy whose origin is late still shares; no "as X isn't there" in a normal MicroOS run; `in_which_order_they_are_made` and `a_live_copy_shares_with_the_old_one` change (150 becomes 300); MicroOS and KDE Linux golden plans; the three "room for a live one" tests go; `fill`'s order equals the dump's.
Safe alone: a full disk no longer costs a live one its place. **Changes restore output: first comparison for the user.**

**Slice 5.** *The list:* new `load/state.rs`; the steps at restore's start (beside `shared_ro_off`), boot's start, the stage's start and close; `snapshots.rs`: `make` looks first, `aside` leaves a stranger alone, `fill`'s order of `syncfs`, `rename`, the files beside. *Name and status:* `mod.rs` `Stage::Snapshots` after `Boot`, `--repo` needed for it when it has steps; `commands.rs` adds it only with steps, which is never yet; `status.rs`: the row, the restore and boot rows, both ways of `resume.stages`, `ask_again`, `next_stage`, `status_doc`; `snapid.rs`; the hibernation check in `mount`; `missing_text`; holt-json.md. Fixed lists in the tests of `again/table.rs:1862, 1947, 2214` and `again/mirror.rs:614`.
The new steps are in a plan only if it has the stage, and `make` looks for a list only when told to. Tests: no golden plan changes; the list written, read, half written, of another backup. After a restart, with the disk open and with LUKS: Go on is open, (asked again), mount, snapshots, close; `--only open` then `--through close` skips restore and boot. A second restore, or a boot, stopped half-way: Go on starts at restore.
On a loop device (shared/mounted_tests.rs): a stranger in the place, empty and with files; a second restore makes all exact; a listed one deleted; a stop between any two steps of `fill` and `place`.

**Slice 6.** Dropped after the trial by hand: a menu made again after the snapshots has no use for grub.cfg, and only loses the dates in `grub-btrfs.cfg`. Slice 8 has what took its place (3.6), and the quiet "not yet" of transactional systems.

**Slice 7.** `rescue/src/app/plan.rs:1059, 1072`; `restore.rs` rows, `was_last`, `Warned::add` (397-419), wipe rule, `try_again`, `no_entry`; `review.rs:903-927` (with `ask_again`); `demo.rs` (:1650 leaves out only `not-in-backup`), `strings.rs`. [NV: "Install without an entry" after a boot stage that ended well: `--through` would skip boot as done; then it must stay `--only boot`, with the snapshots asked for after.]
Tests: rows with and without the stage; boot ahead is one run; an encrypted disk after a restart: open, asked again, never restore or boot, and `["open"]` with `ask_again` never ends in "Done"; after the wipe the password is asked for, once; a good Try again clears the warning; an unknown stage still turns Go on off.

**Slice 8.** *First part built:* the steps, exec, and the boot menu's variable. What is left is at the end of this slice. The plan was: `commands/sharing.rs` splits `shared_snapshots` by live and late; `restore.rs`'s profile, help and environment steps become callable twice; `boot.rs` `read_only_subvolumes` (those filled in place); the parents' flags off and on; each late one's flag after `place`; quotas; `exec.rs`: accounting, exit 7, `unmount_leftovers` (2325 [M]), the end line; the secrets' hook is reached; `space()` gets the stage; `mount.rs:1126-1151` texts; the "due" mark goes, in this slice: before it, it offers the second try; after it, it would send Try again through restore and boot. If it grows past 650 lines, split off the quotas or the texts.
From slice 2, left for this one: `snapshots` run without boot wipes the `--wipe-secret` files afterwards, also on failure, and sends `keys_done` with its own stage name; the notice in the plan when text mode has no `--password-file`; the secrets aren't read when the stage is already done; every archiver step after boot that names a password file sets `password_at`.
From slice 4, left for this one: `--read-back` for every late one, since the live tree has changed by then.
From slice 5's first half, left for this one:
- `--late` on every step of a late one, `aside` and `id` too; the steps `list-begin`, `list-boot`, `list-booted`, `list-end` and `beside`. Exec sets `BKO_HOLT_BACKUP` (the name that `snapid::named` gives) for `list-begin` and `list-booted`, writes `snapshots.done`, and removes it as restore starts.
- The main restore leaves out `.bko-holt-state` and `.bko-holt-state.new` in the top level where that is mounted: a backup of an unfinished system has a list of its own, which would replace this one.
- A read-only flag, a quota or a mount for one that was deleted since: these steps are plain `btrfs` commands and would fail. They must look first whether the subvolume is there.
- `list-booted` goes by `boot.done` alone, not by whose it is: exec checks that it is these targets' before the stage begins.
- A top level that is itself read-only: its flag has to be off before `list-begin`, not only in the stage.
From its second half:
- `has_snapshots_stage` (commands.rs) goes: until now only tests turn the stage on. `Built::late` has all late ones, without `--repo` too.
- `snapshots.done` has to hold `status::restore_mark_text`: status takes no other text for the mark of these targets.
- A read-back after the stage passes whatever its row says (exec.rs): the run itself has to name what is missing, and end with 7.
- The end text of a run that stops after boot, where the stage is still to come.
- It ships only with slice 7's bko-rescue (3.8).
Tests: `late_tests.rs` moved to the new stage; each kind of failure ends with 7 and close done; a failed live one still ends restore; a stop in the stage, then `--through close`, makes only the rest; no step of it lacks the late mark; a scenario with a late one in a read-only live subvolume, and one with a read-only top level; two btrfs's, stopped in the second: both lists are there; plans of all systems without late snapshots are the same bytes.

Different from the plan, or added to it:
- Flags and quotas of a late one are set through the new verb `if-whole`: only on what the list says load made whole, so never on somebody else's subvolume in its place. Quotas of live subvolumes that wait for the stage look first whether the subvolume is there.
- All quota steps of a btrfs with late snapshots wait for its last snapshot, so they are in this stage.
- The stage says `booted` in all lists right after its mounts, before it asks anything of the archiver.
- A list that can't be begun ends the restore. One that can't be deleted lets close go on, and the run ends with 7.
- `--only snapshots` skips a stage that is done: once the lists are gone, nothing could tell which snapshot is whole.
- No late snapshot is mounted in the restored tree in this session; fstab does that at the first start.
- `space()` needs no steps of the stage: it counts from the plan of the snapshots.
- A signal or a stop during the clean-up of a failed snapshot, or while a full btrfs is freed, stops the run (issue 63 of the code review). It isn't taken for the reason why that snapshot is incomplete.

*Second part built:* the texts a person reads, the three documents, two faults in the stage (3.3: a cut between two lists; TOP's time after a stop or a cut), and the tests on two real btrfs's (`load/exec/tests/loop_tests.rs`, root only). What they showed: btrfs-snapshots.md, "What was run".

Left: the guest tests of section 6, and the comparison.
**Changes restore output: second comparison, and the guest tests of section 6.**

**Slice 9.** *Built:* 3.9, "How the reserve is watched". The test on a real btrfs (`some_space_stays_free_on_a_real_btrfs`) has a stand-in for the archiver. The built steps were also run by hand with the real one (Cinqcent, 2027-01-01; a btrfs of 4 GiB in RAM, a snapshot of 2.9 GiB that doesn't compress). To keep 1500 MiB free, rustic-bko was stopped with 733 MiB left, as what isn't written counts by half, and the step ended with 29. Once it was deleted, the same with 200 MiB to keep ended well with 564 MiB left. The plan was: `space.rs` `reserve` for exec, `Host::run` with the watch, `Run::state`. Tests: with a small reserve on a loop device the archiver is stopped, the snapshot deleted, exit 7; no reserve known: no watch.

**Slice 10.** *Built:* 3.9, "How the order is chosen". The figures aren't worked out early, as planned: the plan is made twice. The plan was: `space.rs` (early figures, `missing`), `shared.rs` (reversed order, its bases), `late.rs` (the next one is tried). Tests: both orders against every subset of a small set; one big one in the middle; no figures; the note's names are the ones skipped; `a_full_disk_ends_the_snapshots` changes. `testvm/holttest1d/judge.py:2967` must accept reversed IDs [M].

**Slice 11.** Built: `late_list`, `late_compare` and `late_snapshots`, the same text in `bko-stick-lib` and `bs1-restore`.
- *Before load's boot stage*, while the password is there: the backup's list of each late snapshot goes to a private directory, packed (about 10 bytes an entry). It isn't made with under 1 GiB of memory free.
  `bs1-restore`, whose repository may be on a network, gives each listing 10 minutes. After one that takes longer it asks for no more: the system can't start yet.
- *Between load's stages `snapshots` and `close`*: where there are late snapshots, load runs `--through snapshots`, then comes the comparison, then `--only close`. Each btrfs is mounted once more, read-only with `rescue=nologreplay`, in mounts that only the comparison sees, so the comparison writes nothing to it.
  Not after load's end, as first built: a container whose passphrase was typed at the stick can't be opened again, as boot wipes the key's file, and one with a temporary key stopped the opening of all.
- Compared: names, types, sizes, owners, modes, times and extended attributes (so labels and ACLs too), and the snapshot's own directory. Not the contents, which load reads back.
- The result names each one: the same, different, missing, not in the backup, or not compared and why.
- A difference, or one that isn't there though load said nothing of it: FAIL in all three. One that couldn't be compared: FAIL in the two tests, only said by `bko-stick-restore`, as the restore may be fine.
- A stop (SIGTERM) in the comparison: `bko-stick-restore` still runs close. `bs1-restore` leaves the tree mounted, as at every stop.
- `bko-realworld-1a` refuses every system with btrfs, so there it never has anything to do.
- Tried on a real btrfs in LUKS2 with rustic-bko, as root, with a stand-in for load: beside the same btrfs mounted read-write, with the key's file gone, and a snapshot with a colon in its name. Not yet in a guest with load itself.

## 5. What changes in the restored system

**Contents, modes, owners, labels, attributes, links and times: meant to be the same as today, for every layout.** That is the aim, not a result; the comparison has to show it.

| Layout | What differs |
|---|---|
| No btrfs snapshots that share | nothing; the plan is the same to the byte |
| Late snapshots only (Garuda 4, AnduinOS 2, Tumbleweed 1 in the golden plans) | nothing meant. The same IDs, all the source's: Garuda 264 to 267, AnduinOS 262 and 263, Tumbleweed 265. Garuda's `grub-btrfs.cfg` is the backup's, no longer a new one |
| A live one newer than a late one: MicroOS | subvolume IDs. Slot 7: source 284, today 286, then **284** (its `/etc` 285, and `etc.syncpoint` in that 286: the source's too). Slots 1, 2, 4, 5, 6: source 258, 269, 276, 279, 282; today 275, 277, 279, 282, 284; then 287, 289, 291, 294, 296 |
| KDE Linux | The `/etc` layers: `etc_202611270255.mstack` keeps 267; `.etc.1795820164`: source 262, today 268, then 266. The snapshot of `/home/tester`: source 266, today **266**, then 268: it loses the source's ID |
| Live copies of old snapshots | less sharing, so more room used; the same contents |
| Not all fit (slices 9, 10) | IDs reversed, but not of those that something goes by the ID of; which snapshots are missing: the oldest |
| Any with late ones, stopped after boot | the late ones missing, quotas off, `.bko-holt-state` in the top level; a failed one's `info.xml` has another name; a read-only live parent of a late one may be writable |
| A finished one | no trace: close deletes the list. The log in `/var/log/bko-holt` has nothing of the stage |

(The IDs are those of the golden plans, `holt/tests/corpus/*/plan.txt`; "today" is `main` at efe9af9eb. The new order came with slice 4, and slice 8 moved the steps and no ID. In both dumps no fstab line has `subvolid=`; MicroOS's quota groups go by path.)

Smaller risks, each to be looked at in the comparison:
- MicroOS slot labels: a mount point's label is taken from *another slot* first (`MP_LABEL_PY`, transactional.rs). In boot fewer slots are there, so the source of the label may change. `/boot/efi` had none any more then, as a vfat has no labels: it now gets that of the directory above it, as a new directory does. Compare it with the source's.
- The no-copy-on-write flag (`chattr +C`) of a file in a late snapshot is lost if the live system has another file there by then, without the flag (btrfs-snapshots.md, "Limits").
- The log in the restored system ends with boot (commands/boot.rs:258). This stage's part isn't in it.

**What the user is shown**, twice (after slice 4, after slice 8), old bko-holt beside new, from `ht1.sh` with `HT_HOLT_BIN` and `HT_NO_T2_ROW=1` (command in map-space-tests.md, section 6; not run):
1. Guests: tumbleweed with `prep/tumbleweed-snapper.sh`, garuda with `prep/garuda-snapper.sh`, microos (its own prep), kdelinux, anduinos2.
2. For each: `fsmeta-compare.txt`, `fsjudge.txt`, `snaps-judge.txt`, `report.txt` side by side: every line that only one has.
3. A table of all subvolume IDs: source, old, new. The space used, old and new.
4. MicroOS: labels of all mount points in every slot. Garuda: `grub.cfg` and `grub-btrfs.cfg`, old against new.
The three scripts (bko-stick-restore, bs1-restore, bko-realworld-1a) compare the rest before boot, as before, and the late snapshots before load's stage `close` (slice 11). `ht1.sh` compares everything, as before.

## 6. The tests that prove the promise (guests, after slice 8)

1. Power cut in the third snapshot (Tumbleweed): the machine starts and is used, and `snapper cleanup number` runs. By hand, a subvolume with files is put in one missing snapshot's place. Go on runs open, mount, snapshots, close, leaves that one alone, and doesn't bring back what was cleaned up. The same with LUKS.
2. A disk too small: the system starts, exit 7, the names; after slice 10 the newest are there. After slice 9: a cut while the disk fills up, and the machine still gets to a login.
3. A damaged repository file that one snapshot uses: that one is kept apart and named; repaired, Try again finishes.
4. MicroOS with an update waiting: slot 7 is there before boot, and started.
5. Garuda: the menu lists the restored snapshots, with the source's dates, and one of them starts.
6. A program of the restored system, run in boot, finds no secret in files, environment, command lines or open descriptors.
7. bko-rescue: boot fails after the password was wiped. Try again asks for it once more, and Go on finishes from boot without a second copy (backup-all-snapshots.md, "Try again and Go on").
8. A cut right after a snapshot is listed as whole: every file of it against the backup.
9. A second restore over a finished system, cut in the middle, then a restart: Go on starts at restore. Let through: exit 0, nothing missing.
10. A hibernated system: Go on refuses.

Kept risk, as the user accepted: programs of the restored system run as root in boot and could read load's memory.

## 7. Dropped or put off

| From the design | Proposal | Why |
|---|---|---|
| Change from mode 1 to mode 2 in mid-run, deleting whole ones (D 274) | drop | the plan's steps are fixed before the run; needed only when the figures are wrong |
| `live_complete` and a separate live check (D 178-186) | drop | the stage order and the word `booted` say it |
| The transactional check once more after the stage (D 174-176) | drop | the end text names each missing slot (3.6) |
| Not trying one that can't fit (D 271-272) | drop | it could leave out one that fits; costs time only |
| Second copy of the log (D 225) | drop | needs labels and atimes again; `/run`'s log and bko-rescue's have it all |
| Files beside in a run of their own (D 208) | drop | 3.7 does it with a rename |
| `mlock`; zeroing at a text-mode signal | drop | 3.5 |
| Bases in either direction (D 201) | one case only | 3.1 |
| Compression option on TOP's mount (D 197) | put off | not needed for the promise. [NV: whether late snapshots are written uncompressed today] |
| Comparing the late ones in the three scripts after load's end (D 443-446) | built, slice 11; before `close`, not after it | **Choice 4** |
| `snapshots_skipped` in the plan's JSON | put off | the note names them |
| Unreached subvolumes | the design's stage 3 | |
| `fit.rs` | nothing to do | done already [M] |

## 8. Where the design is out of date

- Boot's checks warn, they don't fail (3.6). Quota groups already go by the ID here, not the planned one (commands/btrfs.rs:433 [M]).
- The reserve: D 256 has no least amount; `reserve()` has 1 GiB on a smaller disk (space.rs:111-124).
- "No room" is told by the archiver's words or exit 28 (late.rs:97-99 [M]), not by the space measured. Slice 9 added the measuring.
- The record's one mark isn't enough: a second restore or boot must take back that the system is complete (3.3).
- Its line numbers for the callers are old; map-callers.md section 2 has today's.
- The live rule in the code has a point the design lacks: a writable copy that no snapshot tool made is live. The code's stands.

## 9. Not verified

Beside the marks above: rustic-bko over sftp with a key from `/proc`; restic's password file from there; how exact `statvfs` is with doubled metadata; whether deleting always works on a full btrfs;
whether `--only mount` leaves a system alone that was used since; whether any program run in boot's chroot makes a subvolume (that would shift the late ones' IDs).

## Choices for the user

Status, 2026-12-31:
- **1**: yes, live first. User, 2026-12-31. It replaces their choice of 2026-12-26.
- **2**: only when the figures say that not all fit. That is the design's own rule (its mode 1 and mode 2, agreed 2026-12-25).
- **3**: the values that load's warning uses. Default, not asked. Since 2027-01-01 at least 256 MiB while a late snapshot is written (3.9), also not asked.
- **4**: built, as the user decided on 2026-12-25 (backup-all-snapshots.md, "Who calls load"): slice 11, about 200 lines, after slice 8.


**1. Make the live snapshots first again?** On 2026-12-26 you chose the source's order, because live first can take more room.
- *Yes (recommended).* Then no late snapshot is needed before boot, and the promise holds for every machine. Cost: more room only for a writable copy of an old snapshot, or a MicroOS update waiting for a restart: 300 MiB instead of 150 in the worst example. On a nearly full disk, such a live copy might then not fit where it does today, and the restore stops. MicroOS and KDE Linux get some other subvolume IDs. About 250 lines of code go.
- *No.* Then whatever a live one is made from stays before boot too. No more room, the same IDs. But on just those machines a power cut among these snapshots still leaves one that doesn't start.

**2. Which order when not all fit?** You decided: the newest first. Open is when that order is used, since it changes the subvolume IDs of all but the newest.
- *Only when the figures say that not all fit (recommended).* A normal restore keeps its IDs. If the figures were wrong, the newest may be the one missing; load names it.
- *Always newest first.* The newest are always there, with one order to test instead of two. But every machine with several late snapshots gets other IDs.

**3. How much to keep free?** (the design's open choice 6)
- *Recommended: what load's warning uses today.* A tenth of the file system, at most 50 GiB; on a disk no smaller than the source's, at most half of what was free there; on a smaller disk at least 1 GiB.
  The last part differs from the design, which has no least amount.

**4. Compare the late snapshots in the stick's, BackShot1's and the real-world script too?** Today these scripts compare them with the backup before boot; then they aren't there yet. You decided (D 443-446) that they are compared after load's end.
- *Put it off, and let the result say so (recommended).* `--exact` and the read-back check the contents as they are made, and `ht1.sh` compares everything on guests. But on real machines nothing then compares owners, modes and labels of these snapshots.
- *Build it now.* About 200 more lines in shell and Python [rough]: the backup's listing is saved while the password is there, and the disk is opened once more after load. It could also be built for BackShot1 alone, which is the proof on real machines.

## 10. What became of the critiques' findings

Taken as proposed: S-1, 3, 6, 7, 8, 9, 10, 11, 15, 16; F-1, 2, 5, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17, 19. Taken in another form or rejected:

- **S-2, F-4 (menu step).** Both: another output name, then a rename; only with grub-btrfs. S-2's `setfiles` point (S-17) falls away, since that step isn't run.
- **S-4 (two btrfs's).** Restore makes the lists and close deletes them together. But `booted` is written by the stage's start on all of them, not by boot's end: boot's own sync comes after its last step, so a word written in boot could be on the disk
  before the system is. (Exec could write it after that sync, by one more hook; not worth it for this gap.) The hole of `--through boot`, then `close`, then a restart stays, as today, and is named (3.3).
- **S-5, F-11 (read-only parents).** Not "boot leaves the flags off" and not "it counts as live": Try again would fail on the first, and with the second a damaged old snapshot would stop the whole restore. The stage takes the flags off and sets them again.
- **S-12 (full disk and a cut).** The watch is built, but in slice 9, since it needs Choice 3. Promise 1 says what isn't covered until then.
- **S-13, F-19.** The results say it, and it is Choice 4.
- **S-14 (`subvolid=` with `nofail`).** Named as a limit; no code for so rare a case.
- **F-3 (repeated restore).** The rule isn't "a restore in this session", which a restart would forget: restore's start writes `ours` for what stands there. It also covers S-7's empty ones and those filled in place.
- **F-18 (size).** The total stays about as it was (4,350): the corrections add as much to slices 3 and 5 as the smaller menu step and F-12, F-17 save.
