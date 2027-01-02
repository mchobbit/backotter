# Build plan, stage 3: restore the btrfs subvolumes that no mount shows

For docs/design/backup-all-snapshots.md, stage 3. Written 2027-01-01 from the code at dfebec2f2 (`feat/snapshots`, level with main), and corrected the same day after two reviews (section 10) and after the trial by hand (step 0, section 11).
It builds on docs/design/live-first.md (stage 1b). Everything here comes from reading, but for what is marked **[S0]**: step 0 ran it, with the programs that bko ships.

**How to read the citations.** Paths are below `holt/src/load/` unless they start with `holt/`, `stick/`, `testvm/` or `docs/`.
No mark: read in the code. **[M]**: taken from the two surveys made for this plan, not read again. **[T]**: from Timeshift's source at its tags 25.12.4 and 26.11.0, which are the same in what is said here. (The biglinux guest has 26.11.0 since its updates; its first snapshot was made by 25.12.4.) **[K]**: general knowledge, not from this repo. **[NV]**: not verified by anyone.
DESIGN: backup-all-snapshots.md. SNAPDOC: btrfs-snapshots.md. LIVE: live-first.md.

**Words**
- *Reached*: a subvolume that is mounted, or seen inside a mounted one with no other mount over it. The normal backup has it. Every other one is *unreached*.
- *The row*: the entry in the dump's `storage.backup_sources` with the path `/.bko-holt/btrfs/<UUID>`. It says that the backup has the btrfs's top level there, without the reached subvolumes.
- *TOP*: the btrfs's top level, mounted by load. *Late*: made in the stage `snapshots`, after boot. *Whole*: restored from the backup without an error.
- *The rest*: everything in the row that isn't made as a snapshot (R2): the other unreached subvolumes, and the files and directories of the top level itself.
- *The list*: `.bko-holt-state` in TOP (LIVE 3.3).

## 1. What stage 3 promises

1. With a row in the dump, load brings back everything the backup has below it: Timeshift's, Nobara's and btrbk's snapshots, old roots, unmounted subvolumes, and the top level's own files.
2. None of it can cost the machine its start. It comes after boot, and a failure there gives exit status 7. Two exceptions: a snapshot that the system itself needs to start is made before boot, and its failure stops the restore, as today; and a default subvolume in the rest (3.3).
3. Without a row nothing changes, but for three things in section 5: rule R7, a Timeshift date that failed in part (R6), and two more lines in the plan of a layout with raw volumes.

No released backup has a row yet. Stage 4 makes the backup tools write it. Until then a row is added by hand.

## 2. The rules

| # | Rule |
|---|---|
| R1 | The backup path of an unreached subvolume is the row's path and then its own path. It has none if there is no row, or if the row's `exclude` names it or a directory above it. |
| R2 | An unreached subvolume is made **as a snapshot**, as 1b makes its late ones, if it has files, nothing is nested in it, and it is related to a mounted live subvolume. **Everything else is the rest.** |
| R3 | The rest is restored by **one plain run of the archiver per btrfs**, with `--verify-existing`, and never with `--exact` or `--delete`. |
| R4 | The rest comes first in the stage, then the snapshots. |
| R5 | All of it is late, but for a snapshot (R2) that the system may start from: the default subvolume, or one that fstab needs. |
| R6 | Timeshift's `info.json` comes last: once every subvolume of that date that the backup has is whole and in its place. Not for a date of which the system starts from a part (3.6, point 8). |
| R7 | A snapshot that the backup hasn't got isn't made if the dump knows that it held files. Any other subvolume is made empty, as today. |
| R8 | The row never counts as "the backup has it" when load asks before it erases. So load asks as it does today. |

**Why R3 forbids `--exact`.** This is the most dangerous point of the stage. `--exact` also deletes what the backup doesn't have (rustic_core, `commands/restore.rs`: `resolved` sets `delete`).
On openSUSE the unreached `@` holds the mounted `@/home` and `@/var`. The row's backup leaves those out. So an exact restore of `@` would delete the restored `/home`. It does: every file in it was gone [S0].
A plain run doesn't go into a directory that it doesn't know. It deletes in one case only: where the backup has another type at a path, what is there goes (`replace_existing`), but of directories only an empty one. A directory with something in it stays, the file isn't restored, and the run fails [tried in slice 4a]. Load leaves every reached subvolume out by name (3.5), so that can't hit one.

**Why `--verify-existing`.** Without it the archiver takes a file with the right size and time for right, unread (`match_file`). It gives each file its full size first. So after a power cut, size and time may be on the disk and the contents not. In step 0 that was so for 19 of 300 files [S0]. The second try would accept such a file, and no later one would look again. The option exists. It costs reading what is there, so next to nothing on a first run.

**Why one run and not one per subvolume.** The top level's files need such a run anyway. It also fills the subvolumes, which `format` has already made, empty and with the source's IDs. So no new way of making a subvolume is needed.
The price: the rest shares nothing with the live system, so it takes its full size on the disk. R2 is there so that this rarely matters.

**Why R2 asks for files.** Some systems keep an empty read-only snapshot, and a start script copies it to `/` at every start (NixOS with a `root-blank` subvolume [K]). Such a one must be there before the first start. So one that the dump knows to have no files (`space.has_files` is false) is made by `format`, and filled with the rest.

## 3. How it works

### 3.1 The row

```json
{"path": "/.bko-holt/btrfs/<UUID>", "from": null, "device": "vda2", "fstype": "btrfs", "subvol": "/",
 "mount": {"device": "UUID=<UUID>", "fstype": "btrfs", "options": "ro,noatime,subvolid=5"},
 "exclude": ["/@", "/@home", "/@swapfile"], "note": "..."}
```

- Load takes an entry for the row if it has no `from`, its type is `btrfs`, and its path is exactly `/.bko-holt/btrfs/` and the UUID of an entry in `storage.btrfs`.
- `exclude` has plain paths from the top level, no patterns. It is a new field. Load reads it only to know what the backup lacks. Which subvolumes are reached, it works out itself, as now.
- A row is ignored if the backup also read the top level by a normal mount: then everything is reached. A mount that another one hid doesn't count: the backup read nothing there.
- A row of a btrfs that `--reformat` turns into another type is not restored. A note says so.
- A path that is reached keeps its usual backup path. The row is only asked where there is none (`shared::backup_path`).

**The row is not a mount.** It must not go into the plan's list of mounts: it would make aliases and count as a place in the restored system. So it is a lookup of its own, and these leave the row out:

| Where | Otherwise |
|---|---|
| `backup_mount_points` (shared.rs:466) | it counts as a mount point of the restored system |
| `landing.rs` `sources` (811) | the plan warns that its files go astray, and says to restore them by hand |
| `lost_subvolumes` (holt/src/covered.rs:903) | its `/` covers every path, so load no longer asks before it erases an unmounted subvolume. The user decided on that question: `DECISION(subvolume-not-in-backup)`, 2026-12-28 (R8) |
| `seen_apart` (holt/src/covered.rs:387) | the same for a mounted subvolume that another mount hides: each would count as read by the backup. But `exclude` names it, so no backup has it |
| layout.rs (2075) | the note for `--pools` shows the row's path as a place that isn't restored |

And these have to know it: `made_empty` (commands/btrfsplan.rs:479), or its note still says that the backup has none of them; `check_archiver` (commands/restore.rs:521), which must ask for `--target-metadata` and `--verify-existing`; and `gaps` in the stick's `bko-store` (832), which reports each source that it can't find, so the row too, as not backed up. That is true until stage 4.

**The main restore** never writes the row's files. It leaves out `/.bko-holt/**` already, but not where the layout has raw volumes (`own_globs`, commands/restore.rs:59). There it gets two more lines: `!/.bko-holt/btrfs/**` and `!/.bko-holt/btrfs`.

### 3.2 The unreached snapshots

Once they have a backup path, they go through 1b's steps with few changes (`plan_making`, `make`, `fill`, `place`, `aside`).

- "Related" goes by the parent UUIDs, either way, through any number of steps (`nearest`, shared.rs:1221, which mounted snapshots use already).
- *Its base*: as today (the one before it in its family, then its origin). Reached and unreached ones are treated alike: no extra rule. Each is made exact from the backup, so its contents don't depend on its base.
- *What it clones from*: its origin if that is mounted, else its nearest mounted relative.
- **Old roots, slice 7.** An old root often has no parent itself. After a Timeshift restore the old `@` moves in among the snapshots, and the new `@` is a copy of one of them [T]. For those the base is the nearest relative that is there by then. Until slice 7 they go with the rest, so in full.
- *`--btrfs-snapshots copy`*: no snapshots, so the one run restores all of them, in full. No extra rule.

*IDs.* They count on from the highest one that `format` makes.
- BigLinux's three keep 259, 260 and 261. An old root that is made as a snapshot gets a new ID; the plan has its usual note.
- **IDs of reached snapshots can change too, towards the source's.** Example: an unreached snapshot has the ID 300, and Snapper's have 270 to 299. Today `format` makes 300, so Snapper's get IDs after that. Once `format` no longer makes it, they keep their own. The same with R7.

*Restored in full, so without sharing* (limits, not faults):
- a snapshot with another subvolume nested in it. An old root may hold systemd's `var/lib/machines` [K], so this may not be rare; BigLinux's dump has none;
- btrbk's snapshots of a volume that nothing mounts. Many of those may not fit.

### 3.3 When: before boot or late

`is_live` (shared.rs:109) takes every writable copy that isn't Snapper's or Timeshift's for live. For unreached ones that is wrong: a failed copy of Nobara's old root would stop the whole restore.
For an unreached snapshot only the second half of that rule counts: it is live if the system may start it, or something nested in it. `DECISION(fstab-snapshot-is-live)` stays.
A live one is made in `restore`, so before the rest.

**The rest is always late**, also if fstab names a subvolume in it without `nofail` or `noauto`: a `/data` that was unmounted when the backup ran, or a snapshot that R2 doesn't make as one. `format` has made it, so the line mounts and the system starts. It is empty until the stage has run.
That departs from two things that the user agreed to: the design's rule that what fstab names is live (stage 1, 2026-12-25), and, for such a snapshot, the decision of 2026-12-26. **Choice 2.**

**The default subvolume.**
- It is a snapshot by R2: made before boot, and set as the default, as a shared one is today.
- It is in the rest, and Timeshift's or Nobara's: refused, as today (`set_default`, commands/btrfs.rs:561).
- It is in the rest, and another: the system would start from an empty root until the stage has run. Today it stays empty for good. The plan gets a note. I know of no system like that.

### 3.4 The stage's steps

Changes to LIVE 3.2 in **bold**:

1. Mount each TOP. Take the read-only flag off what holds a late one's place.
2. Write `booted` in all lists.
3. Note TOP's times.
4. **For each btrfs with a row: the rest (3.5).** If it ends well, TOP's new times are the right ones, and are noted in place of the old. If it fails, the old ones stay: TOP has those of the archiver's own writes then.
5. Per btrfs, each late snapshot: `make`, `fill`, **`fetch` (3.6)**, `place`, its read-only flag. **Then `beside`, for Timeshift once per date.**
6. **The read-only flags of the subvolumes in the rest, whether it ended well or not.** After the snapshots, as one may be put inside them.
7. IDs, quotas, flags, times, unmount, as now.

- The stage is in a plan too if there is only a rest.
- The boot stage must not make the rest's subvolumes read-only before they are filled (`filled_late`, commands/sharing.rs:697, gets them too).
- **Quotas wait for the stage if there is a rest.** Today `format` turns them on if no snapshot is shared (commands/btrfs.rs:552). A subvolume of the rest shared its data on the source and is written in full here, so a limit on exclusive data could stop it [NV: inferred].

**Built in slice 4b** (`commands/sharing.rs`, `late.rs`, `space.rs`, `snapstage.rs`), and what is different from the points above:

- **The boot stage and close get their steps for the list also where there is only a rest**, and without `--repo` too, as for late snapshots: an earlier run may have made the list.
- **`Kind::Rest` is one step for many names.** If it fails, each name becomes a failure of its own. Those that the step itself left out have their own cause, from its lines "X: not restored: WHY"; the others share the archiver's. A name that the list has as `whole` (for the top level's own files: `top`) didn't fail.
- **If the top level can't be mounted**, all of the rest is named as skipped.
- **The read-only flags (6) go through a new verb**, `btrfs-snapshot if-ours TOP PATH --run COMMAND`: it does nothing for a subvolume that was deleted since or is somebody else's. A plain `btrfs property set` would have failed, or set the flag on the user's own.
- **Quotas: with simple quotas only the rest's own groups wait.** Those quotas are on from `mkfs` on.
- **The archiver is asked before the restore stage** whether it knows `--target-metadata` and `--verify-existing`, and not only after boot.
- **In an estimate of the space** the rest counts as one thing, with 128 MiB more than it holds, as the step stops that much early. The top level's own files are named there without a figure.
- **Two btrfs's have a `/` each.** Status tells them apart by `at`.
- **After a restart** the list doesn't say why one was left out: status says "not restored yet" of it, and the next run gives the cause.
- **`--btrfs-snapshots copy` with a row**: what `format` makes empty is filled after boot, as the rest.

The order differs from the design, which has the top level's own files last (DESIGN, "The `snapshots` stage", 5). First is better:
- an unmounted `/data` matters more than old snapshots, also when the disk fills up;
- `timeshift-btrfs/snapshots/DATE` is there, with its own mode, owner and times, before its `@` is put in.

### 3.5 The rest: a new verb, `bko-holt btrfs-snapshot rest`

```
rustic-bko ... restore --numeric-id --target-metadata --verify-existing --glob-file RUN_DIR/rest.globs SNAP:/.bko-holt/btrfs/<UUID> TOP
```

**Built in slice 4a** (`load/snapshots/rest.rs`, and the words in `load/state.rs`); slice 4b put it in the plans (end of 3.4). What the plan needs to know of it, and what is different from the points below:

- `rest TOP [--sub PATH]... [--leave PATH]... [--keep-free BYTES] --from SNAPSHOT:/.bko-holt/btrfs/UUID --run ARCHIVER...`. `--sub`: each subvolume of the rest. `--leave`: the reached ones, and each snapshot of the btrfs that isn't in the rest, also one that isn't made. The step itself leaves out the files beside all of these. Its environment needs `RUSTIC_STRICT_EXIT=true`, as `fill`'s does: without it a run in which files failed would count as whole. `Sharing::by_archiver` sets it.
- `list-begin TOP [--record FILE]... [--rest [--sub PATH]...] BACKUP LATE...`: `--rest` also where the rest is only the top level's own files. The options come first, as a subvolume may be called like one.
- After a failure the step itself puts TOP's old times back. So one `keep_times` after it is right in both cases.
- `top` is written once the archiver has ended well, also if a subvolume was left out by point 2. Later runs then touch nothing, but name that one again and fail. Else Go on would write over the user's files at each try, or end with 0.
- After the run each subvolume is looked for in the backup, one `ls` each. One that isn't there is named as missing, also if somebody stored files in it, and the step fails: the dump says that the backup has it.
- If the run ends well with less than the reserve free, it counts: all is there. While it runs, load stops it early: by as much as was written since the last look, and by at least 128 MiB, also at the first look. So a try with less than 128 MiB beside the reserve stops at once, even if it had only a little to write. The run with the real archiver, in RAM, used at most 108 MiB of them (2027-01-02).
- **What the user stored in the top level itself before the rest ran is overwritten**, where the backup has a file of that name: the list has no word for that place. So is what is in a directory or a subvolume of the user's where the backup has a directory, and a second name (a hard link) that the user gave a restored file. Slice 4b's end text must say that files in the top level can be overwritten.
- The warning in "One line to leave out" is dropped where load makes events of the archiver's warnings (exec.rs), not in the step. The log keeps it.

1. If the list has the word `top`: done already.
2. Look at each subvolume of the rest. Three are left out and named as missing:
   - one that isn't there, or the archiver would make a plain directory;
   - one that isn't on the list as `ours` or `whole`: it is somebody else's (LIVE R6);
   - one that the list has as `empty`, with files in it now: the system was used since, and something stored files there. The subvolumes nested in it don't count, nor the directories, nor the files beside a snapshot, as load makes these itself.
3. Take the word `empty` off the others, and their read-only flags. Save the list, and sync. An earlier run may have set those flags; with them every further try would fail.
4. Write the globs. Left out, each with `!/X` and `!/X/**`: the reached subvolumes, the late snapshots, those of point 2, the files beside each Timeshift and Snapper snapshot (3.6), `.bko-holt-state` and `.bko-holt-state.new`.
5. Run it, and watch the free space (`--keep-free`).
6. If it ends well: sync, then write to the list `whole` for each subvolume, `top`, and TOP's new time in `changed`. Then sync again. Without the new `changed`, Go on after a cut would give the top level the wrong time.

- `--target-metadata` gives the top level its own mode, owner, times and attributes. Today it has those of `mkfs.btrfs`.
- Both lines are needed for each X. With `!/X` alone, the archiver would still restore what is in X, and X with it.
- The globs count from the row's path, not from the backup's root (rustic_core, `NodeStreamer` starts with an empty path) [S0].
- *Names.* They are escaped (`glob_literal`). The archiver cuts off white space at a glob's end, with `--glob` as well, and the line `!/X` can end with some. So **the last character, if it is white space, goes in braces: `!/two { }`**. That works for a space, a tab, CR, a line break and a no-break space [S0]. (A backslash helps for a space only. Before a tab it stops the whole run: "dangling '\'".) A name with a line break can't be written in a file, so it is given by `--glob`.
- *One line to leave out.* The archiver always says `[WARN] Note: additional entries exist in destination` here, as the list and the reached subvolumes aren't in the backup [S0]. Under `--json` load would pass it on as a warning. `rest` drops exactly this line.
- **`list-begin`** gets the rest's subvolumes too: each is `ours`, and also `empty` if it has no file in it then (nested subvolumes and directories don't count: a `/data` with Snapper's `.snapshots` is empty).
- **The word `top` lives as long as `whole` does** (`begin`, snapshots.rs:1326): a new restore keeps it only for the same backup, and only if the list didn't say `booted`. Kept wrongly, a new restore would skip the rest without a word.
- **The free space.** For a snapshot, what isn't on the disk yet may take half of the reserve, as the snapshot is deleted then (`Room::is_low`). Nothing of the rest is deleted, so here all of that counts. The archiver is paused and everything brought to the disk before load believes it, as now. With the margin of 128 MiB above, the full reserve stays free.

**When it fails**

| Cause | What load does |
|---|---|
| No room | Stops the archiver while the reserve is still free. **Nothing is deleted** (**Choice 3**). The snapshots after it are tried, and mostly find no room either, also at Try again |
| A damaged file in the backup, or another error | Keeps what is there, and goes on with the snapshots |
| The backup hasn't got the row's path, though the dump has a row | Names all of it as missing, and ends with **7**. The dump says that these files are there; to end with 0 would be a silent loss |
| A power cut or a stop | The system starts. Go on runs the whole step again |

- One that fails names every subvolume of the rest, and "the top level's own files". Load can't tell which of them are complete; the archiver's own message names the file.
- **A second try** reads what is there and writes what differs. So a file that somebody changed since the cut gets the backup's contents, and new files stay. 1b has the same limit for those filled in place; the end text says it.
- After `top` is on the list, no later try touches the rest again.

### 3.6 Timeshift's `info.json`

What Timeshift does with its folder for a date ([T], and on the biglinux guest where marked):
- `info.json` is there, but no `@`: the date is **listed** [S0]. It may even become the newest daily one, so that no new one is made [S0].
  Whoever restores it in Timeshift's window loses the running `@`: Timeshift moves that away first, puts nothing in its place, and reports success (read only, not tried). The command line refuses, "Target device not specified!", and changes nothing [S0]. With `@` there and `@home` not, the same happens to `/home`, if the user asked for it.
- `@` is there, but no `info.json`: Timeshift takes the date for broken and doesn't list it [S0]. It **deletes** the folder, with the whole snapshot and any file beside it, at its next `--check` [S0] or `--create` [T], also when no new snapshot is due. On BigLinux an hourly job runs `--check`. `--list` deletes nothing [S0].
- **If that `@` is read-only, Timeshift can't delete it** [S0]: it says so and goes on, each time, and the snapshot keeps every file. A file beside it may go, if it was put there before the snapshot (inferred from the source). An empty one can go: Linux removes an empty read-only subvolume as a folder [S0].
- An `info.json` that was cut short counts as none [S0].

So neither may be there without the other for long. 1b's way (the file comes with the main restore and is renamed if the snapshot fails) doesn't work here: Timeshift would delete the renamed file with its folder, and then also the snapshot that a later try puts there.

Instead:
1. The rest leaves out the files beside every snapshot: the names that `beside` gives (shared.rs:647).
2. `fetch` restores them as `.bko-holt-<name>` in the right folder. It **makes that file first, empty**: else the archiver takes the name for a folder's, prints an `[ERROR]` line, and ends with 0 all the same [S0]. Owner, mode, ACL, extended attributes and times are then the backup's [S0]. The archiver changes the folder's time [S0], so load puts that back after the last rename.
3. `beside`, which 1b has already, gives them their names: for Snapper once its snapshot is in its place, for Timeshift **once every subvolume of that date that the backup has is in its place** (R6).
4. If the backup hasn't got such a file, the snapshot is placed without it, as on the source.
5. For a snapshot in the rest, `fetch` and `beside` come after the rest is whole.
6. **Also for a reached Timeshift snapshot** (added with slice 3): if one part failed, Timeshift may delete the renamed `info.json` with its next run, and a later try would then make a snapshot that Timeshift deletes. Where the file is there, `fetch` does nothing and doesn't start the archiver. Each file is looked up by itself, first in the normal backup, then in the row: a snapshot with a mount of its own may have its `info.json` in the row only.
7. **For a snapshot that is live** (the system starts from it) `fetch` and `beside` come after `place`, in the restore stage, whatever else of its date is late. If they fail, the restore goes on, and the stage `snapshots` does them again; if that fails too, the run ends with 7. (Without another late snapshot there is no such stage until slice 4b. Then each btrfs with a row has one.)
8. **A date with a live part is not under R6.** It is listed from before boot on, and stays so, also if its other part fails or is still to come: without the file Timeshift would delete the live part, even while it is mounted [tried in the review of slice 3: `btrfs subvolume delete` refuses only the default subvolume]. That part isn't made read-only either, as the system runs from it.
9. **A new restore** deletes the row's files beside the snapshots when it begins (`list-begin --record`), as `fetch` leaves a file that is there, and the main restore doesn't write these. Not beside one that the same backup's restore made whole.

**A date that Timeshift would delete after a power cut.** 1b takes "whole, but gone" for deleted by the user: not made again, not missing (`is_deleted`). Here Timeshift could have done it, as `info.json` wasn't there yet. So **a Timeshift snapshot is read-only from the moment it is in its place until `beside` has given its date the `info.json`**. Then it gets the source's flag (Timeshift's own are writable). Timeshift can't delete it before that [S0], so what is gone was deleted by the user, and `is_deleted` stays right.
- This takes the place of a new word in the list (`shown`), which this plan had before step 0. It also keeps the snapshot, where the word only made load notice that it was gone.
- The flag goes on at once after the rename, as 1b does it. Before the rename it can't: Linux doesn't move a read-only subvolume to another folder [S0]. Only a power cut in that instant leaves a writable one.
- Go on, after a cut between `beside` and the flag, sets the source's flag: LIVE 3.2 sets missing ones only, so here it also takes one off.
- A new restore takes the flag off a reached one first, also where the source had it writable: the main restore sets its folder's owner and times, which a read-only subvolume refuses.
- Where the backup has no `info.json` for it, the snapshot gets the source's flag at once.
- For one in the rest `format` made the subvolume, and it is writable while it is filled. If Timeshift deletes it after a cut, it is named as missing.
- It is a default that no one asked the user about; section 5 shows it.

What follows:
- A part that the backup hasn't got doesn't keep the date from being listed. Load notes it in RUN_DIR (`btrfs.absent`); after a restart the stage finds out again.
- A date of which one part failed isn't listed. Its good part stays, read-only, until Try again has made the other. Until then each run of Timeshift's job says that it can't remove it. The end text says both.
- Nobara's `owner.json` comes with the rest. It is there even if a snapshot of its job fails. Load names the job's boot entry then (`dead_entries_note`).

`info.json` also has the subvolumes' IDs. Timeshift replaces them by what `btrfs subvolume list` says. A snapshot with another ID than its `info.json` says is listed, and Timeshift deletes it as any other [S0]. So other IDs do no harm.

### 3.7 What replaces `NotMade`

The two kinds (Timeshift, Nobara) and their special notes go. For a subvolume that isn't restored the plan and the result give one of two reasons:

| Reason | When |
|---|---|
| *left out when the backup was made* | the row's `exclude` names it |
| *not in this backup* | there is no row; or the archiver doesn't find it |

The design's third, *left out by choice, now*, comes with its option in stage 5.

- **A snapshot** for this rule: read-only and linked to another subvolume, either way, or in Timeshift's or Nobara's place (`is_snapshot`, shared.rs:1128; `nobara_job_path`). So a read-only original with a copy counts too, as in `lost_subvolumes` today.
- It isn't made, and neither are its folders, if the dump says that it has files. Timeshift's and Nobara's aren't made either way, as today.
- **Any other** is made empty, with the note of today. So is a snapshot of which the dump doesn't say whether it has files, as in every dump from before 2026-12-28. **Choice 1.**
- **Made empty all the same**: one that fstab needs, or the system wouldn't start; the default subvolume, unless it is Timeshift's or Nobara's, which is refused as today; and one with something in it that *is* made. Without that one, `format` would make a plain directory there (`Nesting::place`).
- There is **no new refusal**.
- The new text: `btrfs UUID: 3 snapshots are not in this backup, so they aren't made: PATH, PATH, PATH`.

### 3.8 Space, status, and who reads them

- **Space.** The subvolumes of the rest count in full, before the snapshots, and are named first if they may not fit (`after`, space.rs:570; today an unreached one isn't counted at all). The top level's own files aren't counted: the dump has no figure. The watch covers them.
- **A single snapshot that the backup lacks**, though the dump has a row: "not in this backup" when its turn comes, and that alone gives 0, as today (SNAPDOC, "What the backup hasn't got").
- **Status** names each late snapshot and each subvolume of the rest, and `/` for the top level's own files. The texts say "subvolumes" where not all are snapshots.
- **JSON.** In `snapshots_missing`, `at` is the path in the backup. That is also the place in the restored tree, *unless it starts with `/.bko-holt/`: then the tree doesn't show it*. Those of the rest get `"rest": true`.
- **The stick and BackShot1.** With raw volumes their list of tool files lacks `.bko-holt/btrfs` (`bko-stick-lib:1989` [M]), so a good restore would be called incomplete: add it. The comparison of late snapshots works for unreached ones by their `path`. The rest it reports as "not compared", until stage 4.
- **Without `--repo`** a note says how to restore the rest by hand, with the paths to leave out. It is to be done before the boot stage, as that makes what was read-only on the source read-only again.
- **bko-rescue**: its texts change, as Go on writes the backup's files over newer ones of the same name in the rest. (This said "nothing to change"; slice 5 found that wrong: see section 4.)
- **Try again, Go on, the secrets, hibernation**: as 1b has them.

### 3.9 Older and newer versions together

| Case | What happens |
|---|---|
| Older dump, new load | as today, but for R7 if the dump says which snapshots have files |
| Dump with a row, a load from before stage 3 | The system comes back, without the row's files. But that load counts the row as "the backup has it", so since 2026-12-28 it **no longer asks** before it erases them. They are in the backup. For stage 4 (section 7) |
| The same, a load from before 2026-12-14, or raw volumes in the layout | the files land in the root's `/.bko-holt/btrfs`, as the design says |
| The new load was cut off, an older one does Go on | The older one doesn't know `top`. It would delete the list and end with 0. So where there is a rest, the list's first line begins differently: an older load then says that it can't read the list, and doesn't go on. One that finds no late snapshot of its own (BigLinux) never looks at the list. The end text therefore says: go on with this stick or a newer one |
| The new load, a list from 1b | no `top`, so the rest runs |
| The new load, older scripts on a stick | they ship together: slice 5 goes in the same release as slice 4 |

## 4. The slices

Lines are changed lines with tests, my estimate; golden plans not counted. Each leaves the tree green and can be tested alone. Step 0 (section 6) comes before all.

| # | Slice | Lines | Needs |
|---|---|---|---|
| 1 | The judge and `ht1.sh` see what is missing | 300 | - |
| 2 | The row is read, and does no harm | 300 | - |
| 3 | Unreached snapshots, related to a mounted one | 550 | 1, 2 |
| 4a | The rest: the verb and its words in the list | 500 | 2, **Choices 2 and 3** |
| 4b | The rest in the stage; space, status, texts | 450 | 3, 4a |
| 5 | The stick, BackShot1, the JSON document, the README | 200 | 4b |
| 6 | What isn't in the backup: two reasons, `NotMade` goes | 300 | 4b, **Choice 1** |
| 7 | Old roots share | 200 | 4b |
| 8 | A guest with what BigLinux doesn't have | 200 | 7 |

About 3,000 in all. BigLinux passes ("done") after slice 5. Slices 3 to 5 go on main together: with slice 3 alone, Timeshift's folders would have the wrong mode and times.

Each decision gets its marker in the slice that builds it:

| Marker | Slice | Who decides |
|---|---|---|
| `rest-after-boot` | 4b | the user (Choice 2) |
| `rest-never-deleted` | 4a | the user (Choice 3) |
| `snapshot-not-in-backup` | 6 | the user (Choice 1) |
| `timeshift-date-listed-last` | 3 | Default, not asked; the user sees it in section 5 |
| `timeshift-read-only-until-listed` | 3 | Default, not asked; the user sees it in section 5 |
| `row-missing-in-backup` (exit status 7) | 4a | Default, not asked; the user sees it in section 5 |

**Slice 1** [M, but the first two]. Today a green HoltTest1 would prove little here: the judge excuses Timeshift's missing snapshots, and nothing compares the top level.
- `judge.py` `timeshift_left_out` (2958): excuses a missing snapshot only if load's plan has no row for it.
- `prep/biglinux-timeshift.sh`: works as it is; its comment says that load leaves the snapshots out.
- `judge.py`: the rules for holes in snapshots know Timeshift's places; `has_files` from true to false on an unreached subvolume is a difference.
- `ht1.sh`: adds the row to `share/layout.json` only, never to `dumps/src.json` (the restored system's own dump has none). A second archiver run with `--as-path`, then `merge`. An fsmeta record of the top level on both sides, without `@`, `@home` and `@swapfile`. `snaps_check` also looks at writable and unmounted snapshots.

**Slice 2.** The lookup (R1), and the table in 3.1. The globs for raw volumes. `exclude` in holt-json.md and `holt/README.md`.
Tests: a golden variant `biglinux+toprow` in `holt/tests/corpus/variants.txt`; plain `biglinux` stays the same. A row with raw volumes: nothing of it goes into `/`. A row of another UUID, and one beside a mounted top level: ignored. **With a row load asks before an erase exactly as without one**, for an unmounted subvolume and for a hidden one.
Until slice 4b the plan says what load doesn't restore yet.

**Slice 3.** `backup_path` knows the row; the live rule (3.3); `NotMade` lets through what the row has; `fetch`; `info.json` last, and the snapshot read-only until then, for reached Timeshift snapshots too (section 5). What R2 doesn't make as a snapshot is still made empty, with its note.
Tests: BigLinux; a date with `@home`; that date with `@home` failing, and with a cut between the two: `@` is there, read-only and without `info.json`, and the next try makes `@home`, puts `info.json` in place and makes both writable; a cut before the last flag; Nobara's three, none of them live; the default subvolume is an unreached snapshot; the newest first when not all fit; an unreached snapshot whose ID is higher than the reached ones'; one known to be empty is made by `format`. `copy` makes none.

**Slice 4a.** The verb `rest`; the words `top` and `empty` in `state.rs`; the list's first line; `list-begin` with the rest's paths.
Tests, as root on a real btrfs (`exec/tests/loop_tests.rs`):
- **a mounted subvolume nested in an unreached one keeps every file** (the danger of R3); the same for `@` in the top level;
- **a file with the right size and time and wrong contents is put right**;
- a read-only subvolume: a second try after a failure, and a second restore over a finished system;
- files that came into an empty one since: left alone, and named;
- a file in the backup where a directory now stands;
- names with a space, also at the end, `[`, `*` and a line break;
- mode, owner, ACL, extended attribute and times of the top level and of a folder in it, also after a failure;
- a stop before and after each write of the list; `changed` after Go on; `top` is gone after a new restore;
- a stranger in a subvolume's place, and one deleted since;
- too little room: the *full* reserve is free, nothing is deleted, exit 7;
- the backup lacks the row's path: exit 7.

**Slice 4b.** The steps in `commands/sharing.rs`; `filled_late`; quotas; space; status; texts.
Tests: a plan with only a rest; quotas with a limit and only a rest; a read-only subvolume of the rest after boot; the names in status, with and without the disk open; the old and the new list with an older load's reader.

**Slice 5.** As in 3.8. Also with raw volumes: the message of `bko-stick-backup` on what load keeps of the system's `/.bko-holt` has to name `btrfs/` among what it leaves out, and so has the backup's own list of excludes. `testvm/rescue/holt_schema.py` learns `rest`.

**Built in slice 5**, and what is different from 3.8:
- *bko-rescue did need changes.* Resume said "the system on these disks stays as it is. Only its other snapshots are made", while Go on writes over the rest. It now says to save elsewhere what was changed there, and Done says to store nothing there until then. The stage's label is "Restore other subvolumes". Where only the opened disks tell what is left (after a restart), and in the texts that don't know, both are named.
- *The comparison with the backup* (the stick's, BackShot1's and `bko-realworld-1a`'s) also left the row's files in `/.bko-holt/btrfs` as differences: `lacking_removed` counts them. Without raw volumes the tree never has `/.bko-holt`.
- *BackShot1 can't pass on a backup with a row* until stage 4: what isn't compared fails it, on purpose. The stick's own restore passes, and names it.
- `bko-store gaps` named the row's device as "None": an entry without a `source` is named by its `device`.

**Slice 6.** `NotMade` and its users (`commands/btrfsplan.rs`, `commands/btrfs.rs`, `commands.rs`, `space.rs`).
Tests: each reason; btrbk's snapshot isn't made; one known to be empty, and one of an older dump, are made empty; one that fstab needs; one with something in it that is made; the refusal for the default subvolume, with and without a row. Golden plan of `biglinux`: only the wording changes.

**Slice 7.** The base by `nearest` where today finds none. Tests: after a Timeshift restore the old root and the snapshots before it share with the live one.

**Slice 8.** A new prep: a date with `@home`, `@old`, an unmounted volume with a nested one, odd names, and a top-level file with an unusual owner, mode, ACL and time.

## 5. What changes in the restored system

**This list needs the user's yes**, and a comparison of old and new bko-holt by fsmeta and the judge before it goes on main.

| Layout | Today | With stage 3 |
|---|---|---|
| No row, all reached | | the same |
| No row, a read-only snapshot in an unmounted place, which the dump knows to have files | empty subvolume | not made (Choice 1); snapshots with lower IDs than it may so keep the source's IDs |
| No row, Timeshift or Nobara | not made | not made; other words |
| Timeshift's folder in the normal backup (top level mounted), and one part of a date failed | the date stays listed | not listed: its `info.json` gets another name, and its good part is read-only, until Try again has made the other part. If the system starts from the good part (the default subvolume, or fstab names it), the date stays listed, as today |
| Row: a Timeshift date of which the system starts from one part | that part is empty (fstab), or load refuses (the default subvolume) | that part before boot, and the date is listed from then on, also before its `@home` is there |
| No row, raw volumes in the layout, and the installed system has a `/.bko-holt/btrfs` of its own (left by an older load, 3.9) | restored | left out (slice 2 does so) |
| Row: Timeshift's, Nobara's, btrbk's snapshots | not made, or empty | restored, sharing with the live system; same IDs where possible |
| Row: reached snapshots beside those | | the same contents; some IDs nearer to the source's (3.2) |
| Row: old roots | empty, the source's ID | restored, sharing; a new ID |
| Row: other unmounted subvolumes, and snapshots that don't fit R2 | empty, a note | restored in full, the source's ID |
| Row: the top level | `mkfs`'s owner and mode, no files of its own | its files; its owner, mode, times and attributes |
| Row: a folder on the way to a subvolume (openSUSE's `@/boot`) | made by `mkdir`, with today's date | as on the source |
| Row: quotas | on from `format`, where no snapshot is shared | on at the end of the stage |

Also new, and not a change of files:
- A failure of any of these ends the run with 7, and doesn't stop the restore (but see 3.3 for a snapshot that the system starts from). So does a backup that lacks the row's files though the dump has the row.
- More room is needed: BigLinux's one snapshot from its first start adds 2.4 to 3.4 GB on the disk, by the figures of three dumps [M].
- BigLinux gets the stage `snapshots`, and so its boot menu stays the backup's (LIVE 3.6).

**Not kept**, as for all late snapshots: UUIDs, times of creation, `chattr +C` in rare cases. And for the rest: what its files shared with each other or with the live system. A subvolume of it with only a compression *property* gets that after its files are written, so they may be uncompressed.

## 6. The tests that prove it

**Step 0, done on 2027-01-01; the results are in section 11. It was: before any slice, by hand on a btrfs in a file** (`~/backotter-work/snapshots-1b/fail/try.sh`; needs root on Linux): a backup with `--as-path`, excludes and `merge`; then the command of 3.5. It must show:
- the globs count from the row's path;
- the backup has the top level's own mode, owner and times at the row's path, and the restore sets them;
- a mounted `@/home` inside an unreached `@` keeps all its files;
- one file restored under another name (`fetch`) keeps its owner, mode and times;
- a file with two names in one subvolume, and a file with the same inode number in another: neither is linked to the other (the archiver goes by device and inode);
- how long the run takes: it reads the lists of what it leaves out as well (`NodeStreamer`), on BigLinux those of three whole snapshots.

If one of the first five fails, slices 3 and 4 need another way.
And on a BigLinux guest: does its Timeshift behave as the source says (3.6)? That decides whether `fetch` is needed.

**Guests**, in this order. They need the farm, so the user's go; the run scripts of 1b also read the farm claim on Chopin.
1. Tumbleweed with a row: small (3 GiB at most). Its unreached `@` has files that are lost today, and it holds the mounted subvolumes.
2. **BigLinux with a hand-made row and today's prep. This is "done".** It passes when:
   - fsmeta finds no difference in the three snapshots and the top level;
   - `timeshift --list` is the same on both sides, also after Timeshift's hourly job has run;
   - the snapshots share with `@`, and one of them starts from the boot menu.
3. Failures on BigLinux: a power cut in the rest and one in a snapshot, each with the hourly job before Go on; a disk too small; a damaged file in the backup that one snapshot uses.
4. BigLinux with the new prep (slice 8).
5. Restore a snapshot with Timeshift on the restored system, back that up, and restore it again: the old root shares (slice 7).

Not on guests: layouts without a row. Their golden plans must be the same to the byte, but for R7 and the two lines for raw volumes.

## 7. Put off

| What | Until | Why |
|---|---|---|
| An unreached subvolume *inside* a reached one, hidden by another mount, with a row of its own (DESIGN, "One more source per btrfs") | stage 4, **before** any tool writes such a row | no recorded dump has one. Load ignores such a row for now, and the subvolume is made empty with a note, as today |
| Comparing the rest in the stick's and BackShot1's scripts | stage 4 | HoltTest1 compares it |
| Nobara on a guest | stage 4 | that stage tests Nobara from backup to restore anyway. Until then unit tests cover it, and no released backup has a row |
| Sharing for a snapshot with a subvolume nested in it, and for btrbk's snapshots of an unmounted volume | not planned | restored in full; needs new kinds of clone source |

**What stage 4 has to settle.**
- R8 makes load ask about files that the backup may well have. Stage 4 lifts that, once load looks into the backup before it erases.
- An older load counts the row as the files themselves, and doesn't ask (3.9). Either the row gets a form that older loads don't count, or the backup's README says it.
- bko-backup's own reader of the dump (`backup/src/tree/sources.rs`, `one`) wants a `source` in each entry, and the row has none.
- The writer has to match the form of 3.1 exactly. An entry at the row's path with a `from`, or of another type, is an ordinary source for load.

## 8. Where the design is out of date

- "First the unreached subvolumes, each like a snapshot under a temporary name": now one run, in their places (R3).
- Its step 5, the top level's own files last: now first (3.4). Its step 4, one run for all the files beside: now with each snapshot (3.6).
- "An unreached live subvolume is filled at the end of the restore stage": only if it is a snapshot (3.3, Choice 2).
- "Without a relative it is made empty and restored in full": that is the rest.
- A Timeshift date as one *unit*: now only its `info.json` waits for all its parts (R6).

**Found on the way, in today's code, and not fixed by this plan:**
- *The main restore after a power cut* trusts size and time as well, so a second try can leave a damaged file (R3). `--verify-existing` would cure it, at the cost of reading everything that is there.
- *Timeshift with the top level mounted*: `info.json` comes with the main restore, before boot. After a power cut before the snapshots, Timeshift lists dates whose `@` isn't there. To restore one in its window would move the running `@` away [T]. `fetch` could be used there too. (Slice 3 uses it only once a part has failed.)

(`tidy`, snapshots.rs:1121, kept `info.json` if only a date's `@home` came back. Slice 3 fixed that.)

## 9. Not verified

Beside the marks above:
- which files Tumbleweed's `@` has;
- whether late snapshots are written compressed where fstab asks for it (also open in LIVE, section 7);
- an empty snapshot that a start script copies: if the dump couldn't tell that it is empty (its time ran out), it is made late, and a power cut before that stops the start.

## 10. What became of the reviews

Two reviews, 2027-01-01. Their claims about the code that changed the plan were read again, and hold.

| Finding | Now |
|---|---|
| Damaged files accepted after a cut | `--verify-existing` (R3) |
| Go on mixes the backup into new files | the word `empty` (3.5); what remains is in Choice 2 |
| A snapshot that fstab needs comes after boot | said in 3.3, and part of Choice 2 |
| The refusal for a default subvolume fell away | it stays (3.3) |
| Half the reserve only | the full reserve (3.5). That nothing is deleted is Choice 3 |
| Half a Timeshift date is listed; a date deleted after a cut is never missed | R6, and the snapshot is read-only until its date has its `info.json` (3.6) |
| IDs of other snapshots change | said in 3.2 and section 5. The rule "never from an unreached one" is dropped |
| R7 breaks start scripts that copy an empty snapshot | R2 and R7 go by `has_files` |
| R7 turns a subvolume into a directory | such a one stays (3.7) |
| Quotas, read-only flags, `top`, the top level's time | 3.4 and 3.5. The flags are set after a failure too, which one review advised against: else the subvolumes of a backup with one damaged file stay writable for good |
| The row silences a question of the user's | R8 |
| Exit 0 though the backup lacks the row's files | 7 (3.5) |
| More readers of the row | 3.1 |
| Older and newer together | 3.9 |
| Snapshots before the rest; smaller slices; the judge first; fewer guests | section 4 and 6 |
| A line break in a name | `--glob` (3.5) |
| Choice 3, when to test Nobara, isn't the user's | decided: stage 4 (section 7) |
| Ask the user about half a date, and about exit 7 | not as questions of their own: both are in section 5, which needs a yes |

## 11. Step 0: what the trial by hand showed

2027-01-01, as root on czerny (Linux 7.3.4, btrfs-progs 7.3), with rustic-bko 0.12.0+backotter.19 and restic-bko 0.20.0+backotter.10, the programs of `bko-bin`. rustic-bko restored, as load always does, once from its own backup (two runs, `--as-path` and `merge`) and once from one by restic-bko (one run, the top level bound at the row's path, in a chroot: it has no `--as-path`). The two gave the same but for inode numbers.

| Point | Result |
|---|---|
| Globs count from the row's path | yes. Globs with the whole path leave nothing out |
| Both `!/X` and `!/X/**` are needed | yes. With the first alone, X came back with all its files |
| The top level's own mode, owner, times, ACL and extended attributes | in the backup at the row's path, and set by the restore |
| `@/home`, `@/var` and two more mounted ones inside an unreached `@` | the same after the run: contents, mode, owner, times, links. With no glob at all `@/home` also kept its files; with `--exact` it lost every one |
| The rest against the source, by fsmeta: 31 paths | no difference (hard links, a hole, fifo, device, immutable flag, odd names, ACL) |
| `fetch` | keeps all, if the empty file is made first (3.6) |
| Two names of one file, and the same inode number in three subvolumes | each pair is linked, and nothing across subvolumes |
| Right size and time, wrong contents | accepted without `--verify-existing`, put right with it. The same for the 19 files of a simulated power cut (the device as it was at a commit, before the data was written back) |
| A read-only subvolume in the rest, second run | fails with exit 1, also where nothing differs: the flag has to come off first (3.5, point 3) |
| A file added since, a file changed since | stays; gets the backup's contents |
| Time | 6.7 s to leave out three snapshots with 1.06 million paths in all, the repository in RAM; 0.2 s without them; 0.2 s for one `fetch`. BigLinux's `@` has about 600,000 paths, so about 11 s for three, by calculation. A slow disk or network takes longer |
| Timeshift 26.11.0 on the biglinux guest | as its source says (3.6), the command line's refusal included. 25.12.4 was only read, not run. `fetch` is needed |

Not tried: Timeshift's window; a folder that stands where the backup has a file; quotas with a limit.

## Choices for the user

Beside these, the list in section 5 needs a yes.

**1. Should load stop making empty copies of snapshots that the backup hasn't got?** Today it does so for Timeshift's and Nobara's only.
- *Yes, for every snapshot that is known to have had files (recommended).* An empty snapshot looks like something to go back to, and isn't. One rule in place of two special cases. Cost: about 300 lines, and a program that expects that snapshot no longer finds even an empty one. Backups from before 2026-12-28 don't say which had files, so they restore as now.
- *No, only for those two.* All restores without a row stay exactly as now. But btrbk's snapshots, for one, keep coming back empty.

**2. May what fstab names, but nothing had mounted during the backup, wait until after boot?** Example: a `/data` that was unmounted at the time. It changes what you agreed to on 2026-12-25: what fstab names belongs to the live system and comes before boot. It also takes in a rare snapshot of that kind, against your decision of 2026-12-26.
- *Yes (recommended).* The machine starts whatever happens to it. In a normal run you notice nothing, as all stages run before the restart. Cost: after a power cut or a failure, `/data` is empty or incomplete when the system starts; load says so and exits with 7. A service may then store files there. If load hadn't begun with the rest by then, Go on leaves those alone and names `/data` as missing. If it had, Go on writes the backup's files over those with the same name.
- *No, restore it before boot.* Then the machine never starts with an empty `/data`. But a damaged file or a full disk there stops the whole restore. It also takes a second version of the one run, about 150 lines more.

**3. If the disk fills up while the rest is written, keep what is there?** You decided on 2026-12-25 that a snapshot which finds no room is deleted. The rest can hold snapshots too: those with something nested in them, and all with `--btrfs-snapshots copy`.
- *Keep it, and name it as incomplete (recommended).* What came back of `/data` can be used. Load can't tell which parts are complete, so it could only delete all of it. Cost: incomplete snapshots stay under their real names, and the room they take is missing for the snapshots after them. The space kept free for the system stays free.
- *Delete all of the rest.* Nothing incomplete stays, and some snapshots may fit. But then nothing of `/data` is there either. About 100 lines more.
