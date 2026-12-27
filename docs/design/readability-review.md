# Readability review: bko-holt, bko-rescue, bko-backup and our rustic-bko patches

2026-12-23. The question was: what will slow down or mislead a new team member who has to understand and change this code next month?

Nothing was changed for this review: no source edits, commits, branches or farm runs. The suggested code was tried only in scratch copies.

| Code | Branch and commit the line numbers are for | Size without tests |
|---|---|---|
| bko-holt | `main`, a7a891b1 | 139,000 lines |
| bko-rescue | `main`, a7a891b1 | 28,000 lines |
| bko-backup | `bko-backup`, c26ec30b (not merged into `main`) | 32,000 lines |
| our rustic_core patches | `backotter`, 3cece1b2, against v0.14.0 | about 20,500 lines for both |
| our rustic patches | `backotter`, e8210670, against v0.12.0 | (counted above) |

Every quote and line number was checked against these commits. The counts and tests are from `main` at 52e73f34, 14 commits earlier.

## In short

The code is better explained than most. Module headers give reasons, planned commands carry their own "why", refusals have stable codes, and nearly everything can be tested without a disk. A newcomer will be held up by five things:

1. **Knowledge that is kept by hand in several places.** The special systems are listed in at least 12 places, and the lists have drifted apart ([entry 1](#1-the-systems-that-restore-their-own-way-are-listed-by-hand-in-at-least-12-places)). The search that decides whose repository this is exists twice ([entry 9](#9-the-search-that-decides-whose-repository-this-is-exists-twice-and-the-copies-end-differently)).
2. **Very long functions.** 47 functions in bko-holt are over 200 lines. The one that carries out a restore has 1,032 ([entry 6](#6-run_core-repeats-one-failure-block-16-times-and-15-of-its-exits-drop-earlier-warnings)).
3. **Failures that look like empty answers.** A failed command or read often comes back as "there is none" ([entry 2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none)).
4. **No map.** bko-holt has 65 files in `src/load` alone, and the documents name five of them ([entry 7](#7-bko-holt-has-no-map-of-its-code-and-nothing-says-what-adding-a-system-takes)).
5. **Reasons that can't be looked up.** 26 audit numbers in bko-holt's comments are explained nowhere in the repository ([entry 10](#10-comments-give-finding-and-decision-numbers-as-reasons-and-many-cant-be-looked-up)).

If you do only three things, do [entry 1](#1-the-systems-that-restore-their-own-way-are-listed-by-hand-in-at-least-12-places), [entry 3](#3-which-hidden-commands-refuse-a-dry-run-is-kept-in-three-lists-and-one-has-fallen-behind) and [entry 7](#7-bko-holt-has-no-map-of-its-code-and-nothing-says-what-adding-a-system-takes). Those are the traps a newcomer meets first: adding a distribution, adding a helper command, and finding the right file.

## The five criteria, tool by tool

| | bko-holt | bko-rescue | bko-backup | our fork patches |
|---|---|---|---|---|
| **Naming** | Good at type and function level. Poor inside the long functions, where one-letter names live for hundreds of lines. | Good for screens and steps. Answers and records are bare flags and tuples. | Types and functions say what they are. Inside the long functions, names are short or used twice. | Mostly clear. A few names hide an effect. |
| **Complexity** | The weakest point: 176 functions over 100 lines, 47 over 200. | Most functions are short. The long ones are the screens that decide what gets erased. | The weakest point: 24 functions switch off the length lint. | Our own files are cut small. Upstream functions that our patch grew are the hard part. |
| **Comments** | Unusually good at giving reasons. Weak on audit numbers, and the longest functions have no description. | Real reasons, but several headers tell how the program was built, not how it works. | Give the reason and the step of the design. A few no longer match the code. | Intent is explained nearly everywhere. Private codes are not. |
| **Structure** | One module per system works well. What the systems share has no home, and `commands.rs` holds seven subjects. | One loop runs every screen, which is easy to follow. All state sits in one struct. | Clean split into host, live system and pure decisions. Some knowledge lives in two places. | Good module split. The per-system interface isn't the uniform one the documents claim. |
| **Error handling** | Refusals are clear, coded and helpful. Failed commands and reads too often become empty answers. | Unknown values are refused, and shown. One dropped error matters. | Typed and well worded on the main path. The gaps are in clean-up and side reads. | Counted with care. illumos is the exception. |

## Probable bugs found on the way

This was not a bug hunt. These turned up while reading for clarity. Checked again on 2026-12-27: numbers 1 to 4 and 14 are fixed, 8 is partly fixed, and the other eleven are [still there](#what-is-still-there-on-2026-12-27). The first was proven by a test in a scratch copy. The others were found by reading the code, not by running it: a second reviewer followed each one, and I followed most of them again.

| | What happens | Good to know | Entry |
|---|---|---|---|
| 1 | ZimaOS: the plan tells the user to give `--leave-out-disk`, and load then refuses the option. | **fixed** in `main` since 2026-12-24 (6b051fa50, merged by 05c47a0bd) | [1](#1-the-systems-that-restore-their-own-way-are-listed-by-hand-in-at-least-12-places) |
| 2 | On systems other than Linux, a failed `mount` counts as "nothing mounted", so load no longer refuses a disk in use, even with `--erase`. | **fixed** in `main` since 2026-12-24 (56bbdde3a, merged by cd77f420f): with no answer, every disk is refused, also with `--erase` | [2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) |
| 3 | A disk that opens but gives I/O errors is dumped as blank. Nothing is said. | **fixed** in `main` since 2026-12-24 (de46f9d2a, merged by cd77f420f): the dump names the disk and says that something may be missing | [2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) |
| 4 | A failed `rpm -qa` gives a dump with no packages and no initramfs generator. A failed `snap changes` skips the check for a refresh in progress. | **fixed** in `main` since 2026-12-24 (6cfda24d8, merged by cd77f420f) for `rpm`, and since 2026-12-25 (b06992b43, merged by 87ea23670) for `snap changes`: both are said, and the generator is found by its program | [2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) |
| 5 | A dump made without root on a system whose crypttab is readable only by root records it as missing. Nothing is said. |  | [2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) |
| 6 | After `--reformat`, a `/boot/loader/entries` that can't be read leaves boot entries with the old filesystem type. Nothing is said. |  | [2](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) |
| 7 | Without `--json`, a stage's "unfinished" mark that can't be written goes unnoticed, and a later `--through` can take a stage that stopped half way for done. |  | [6](#6-run_core-repeats-one-failure-block-16-times-and-15-of-its-exits-drop-earlier-warnings) |
| 8 | When a stage fails at one of 15 places, warnings from earlier steps never reach the terminal. | **partly fixed**: one of the 15 places (470effae0); two new ones do the same | [6](#6-run_core-repeats-one-failure-block-16-times-and-15-of-its-exits-drop-earlier-warnings) |
| 9 | illumos: an ACL the backup may not read is recorded as "no ACL". A restore then loses its deny entries. |  | [12](#12-on-illumos-an-acl-that-may-not-be-read-is-recorded-as-no-acl) |
| 10 | illumos: with several failed attributes, only the first is reported, and `--strict-exit` can exit 0. |  | [15](#15-on-illumos-the-second-and-third-error-of-a-files-attributes-are-thrown-away) |
| 11 | bko-backup setup: if putting the old files back fails, the old password file is deleted and the message says it is back. | needs two failures in a row | [13](#13-a-failed-rollback-deletes-the-old-password-file-and-says-it-is-back) |
| 12 | With a full `/var/log`, `bko-backup status` calls a good run "stopped before its end". |  | [14](#14-when-the-runs-result-cant-be-written-nobody-is-told-and-status-calls-the-run-stopped) |
| 13 | A recovery key that is added but not recorded: the next setup says that only the password opens the repository. | rare | [39](#39-two-of-setups-mistakes-get-the-wrong-answer) |
| 14 | Enter at "The same again:" or at an existing repository's password ends the setup. | **fixed** in `main` since 2026-12-25 (1e6718b17, merged by 87ea23670): it asks again | [39](#39-two-of-setups-mistakes-get-the-wrong-answer) |
| 15 | A failed read of the last checked `system.json` can reset `layouts_since`. Nothing is said. | only when the state file has none | [38](#38-a-run-that-cant-read-the-last-checked-systemjson-goes-on-without-a-word) |
| 16 | bko-rescue: a running restore that can't be followed is passed over as if there were none. | rare | [37](#37-a-restore-that-is-still-running-is-passed-over-in-silence-when-it-cant-be-followed) |
| 17 | EasyOS: two checks of the boot area are missing from the plan, so a bad dump fails after the disks are written. | needs a faulty dump | [41](#41-easyoss-plan-promises-to-check-whatever-the-boot-stage-would-refuse-but-leaves-out-two-checks) |

Number 14 is also number 47 in the QA bug hunt of the same day (`~/backotter-work/qa-bko-20261223/REPORT.md`). That report's number 50 gives another cause for the message in 12. The others aren't in it.

### Found while bug 1 was fixed

All of these are older than that fix, and none is part of it. Each was found by one reviewer and checked by a second one who tried to refute it, by running dumps and plans of made-up machines. No real restore was run. "Decision" means that the right fix changes what is refused or accepted, so it needs your word. Line numbers are for `main` as of 2026-12-23, f41d49778.

Checked again on 2026-12-27: numbers 18 to 22 and 33 are fixed in `main`, 23 and 27 are partly fixed, and the other ten are [still there](#what-is-still-there-on-2026-12-27). The fixed ones were checked in the code and by their tests. You decided on 2026-12-24 to refuse in 18 to 21; what still only warns is said in each row.

**Files can be lost**

| | What happens | When | Where | Fix |
|---|---|---|---|---|
| 18 | KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core: a mounted filesystem on a second disk comes back empty after a restore, and the restore doesn't say so. The dump printed one line about it. | the disk has LVM and also holds a volume the dump saves as an image (a VM disk, say); rare | `load/unbacked.rs:604`, `load/rawvol.rs:896` | **fixed** in `main` since 2026-12-24 (1b7057cdf, merged by 692f43855): load refuses the disk until `--leave-out-disk` names it. This check still only warns where the disk can't be left out, because its volume group is on the system's disk too. |
| 19 | Ordinary Linux systems: a disk hidden under another one mounted at the same folder, or below a folder that was then covered, is in no backup and comes back empty. Neither the dump nor the restore says so. Restoring in place wipes its only copy. | two filesystems stacked while the backup is made; rare | `report/sources.rs:132`, `report.rs:2396`, `load/unbacked.rs:654` | **fixed** in `main` since 2026-12-24 (f77460434 and 2883e0fcc, merged by 692f43855): the dump and the restore both say so, and a restore in place is refused unless `--accept-empty` names the partition. If the backup could read the files at a second place, the restore puts them back (e90110008). A restore onto other disks still only warns. |
| 20 | KDE Linux, Tiny Hat, Ubuntu Core: an extra partition on the system's own disk that was mounted during the backup is wiped by a restore onto that disk. There is a warning, but bko-rescue's Review and the stick's question don't show it. Not mounted, the same partition is refused as "its only copy", and that text then advises to mount it and back up again. | an extra partition of the user's own; rare | `load/unbacked.rs:706`, `:534` | **fixed** in `main` since 2026-12-24 (a11d18f4f and ad527e6c7, merged by 692f43855): a restore in place is refused unless `--accept-empty` names the partition. A restore onto another disk still only warns. So does SteamOS, on purpose, except for a type of partition that load can't make (be43e8d1f), which it refuses. |
| 21 | The seven systems whose backup is their own partitions: if another disk is mounted over one of the system's own folders, the backup holds that disk's files under the system's name, and the system's own data is in no backup. | mounted by hand, such as a bigger disk over SteamOS's `/home`; rare | `zimaos.rs:642` and the other six modules | **fixed** in `main` since 2026-12-24 (f3d559ec3, merged by 692f43855): such a dump is refused on all seven. A network share, a tmpfs, an overlay or a ZFS dataset mounted there still only warns, and so does a disk mounted on a folder further down. |
| 36 | illumos: load doesn't see swap, so it doesn't refuse a disk that has a part in use as swap. With `--erase` it could wipe that disk under the running rescue system. Swap on a ZFS volume isn't affected. Found on 2026-12-27 by reading the code, not by running it. | a disk with swap on it that the rescue system uses; rare | `other/load.rs:570`: it asks `swapctl -l`, and illumos has `swap -l` | S |

**A backup that can't be restored**

| | What happens | When | Where | Fix |
|---|---|---|---|---|
| 22 | Every Linux system: a dump with `--only-disk` or `--exclude-disk` keeps the RAID, the open LUKS container or the ZFS pool of the disks it leaves out. load then refuses it, whatever option is given. | a left-out disk has one of these in use, such as an unlocked USB drive; likely for anyone who uses the option by hand | `report.rs:1991`, `:3193`, `report/sources.rs:221` | **fixed** in `main` since 2026-12-25 (eb02fefc8, merged by 87ea23670) |
| 23 | SteamOS, ZimaOS and the systems of 18: load says to leave out a disk with a ZFS pool, then refuses to. If the old machine is gone, the backup can't be restored. | a second disk from an old NAS, say; uncommon | `load/layout.rs:921`, `load/unbacked.rs:566`, `load/steamos.rs:695` | **partly fixed** (3d1c5b9db, merged by 692f43855 on 2026-12-24): load no longer advises what it refuses. It still can't leave the disk out, so the backup still can't be restored if the old machine is gone. Decision: may a disk be left out when its whole pool is on left-out disks? That relaxes your rule of 2026-12-03 (`steamos.md`). |
| 24 | The same systems: two data disks form a RAID that is itself partitioned, with LVM or LUKS on the partition. Both are left out as advised, and load still refuses. | very rare | `load/layout.rs:733` | S |
| 33 | Nearly every system: a disk with a ZFS pool that isn't imported while the dump is made makes load refuse the restore. The dump doesn't warn of it, and bko-rescue has no button that gets past it. | an old TrueNAS or Proxmox disk, a dual boot with FreeBSD on ZFS, or ZFS's module not loaded after a kernel update; uncommon | `load/commands.rs:3898`, `report/zfs.rs:609` | **fixed** in `main`: the dump warns and says what to do (89df53a2d, merged by 692f43855 on 2026-12-24). load still refuses, on purpose, but takes `--accept-empty` with one of the pool's devices, and bko-rescue asks for that yes (404eab717, merged by 87ea23670 on 2026-12-25). |

**Wrong or misleading words**

| | What happens | Where | Fix |
|---|---|---|---|
| 25 | bko-rescue calls the disk with the whole system on it "nothing mounted from it": ZFS roots, the BSDs, illumos, GNOME OS, KDE Linux, ZimaOS and others. With two old disks, only model and size tell them apart. | `load/jsonout.rs:647`, `rescue/src/app/disks.rs:53` | M |
| 26 | For a disk of another size bko-rescue names the wrong folder: "/opt grows" on ZimaOS, "/nix would shrink" on SteamOS. It means `/DATA` and `/home`. | `load/fit.rs:713` | S |
| 27 | "Mount it and back up again" is said of a data disk on systems whose backup never has it. | `load/unbacked.rs:217`, `:710`, `report.rs:2445`, `rescue/src/app/strings.rs:1243` | **partly fixed** (ad0bd1f2c, 5407d6fe1 and c99b3855e, merged by 692f43855 on 2026-12-24): load and bko-rescue say it right. The dump still gives this advice for a second disk. |
| 28 | For a disk whose table load can't make, those systems' plans name only one disk of a RAID or two-disk btrfs, offer to leave out a ZFS disk, and say that its files are restored elsewhere. | `load/unmakeable.rs:391`, `:408` | S |
| 29 | After a restore, the user is told to enrol the TPM again for an encrypted disk that was left out; the stick says that it was made anew. | `load/jsonout.rs:1220`, `stick/.../bko-stick-stacks:1076` | S |
| 30 | bko-rescue and the stick say that a SteamOS, KDE Linux or Tiny Hat backup "holds the system's own files only". The home folders are in it. | `rescue/src/app/strings.rs:1345`, `bko-stick-restore:609` | S |
| 31 | `report-bug` after a run with `--leave-out-disk` or `--pools` and no `--map` says that the target disks can't be matched, though the run was fine. | `load/mod.rs:1192`, `bugreport.rs:1126` | S |
| 32 | `holt-json.md` lacks the refusal code `zimaos` of `source open`. | `docs/design/holt-json.md:1754` | S |
| 34 | `report-bug` often says that a good run ended with exit 4, that two plans differ, or that finished stages are "not done", and asks the user to mention it. The cause is the renamed identifiers of the redacted layout. Same block as 31, so one fix. | `bugreport.rs:1078`, `:1125`, `:1141` | S |
| 35 | KDE Linux and SteamOS: for a disk of another size bko-rescue offers to shrink or grow the system partition. The restore is refused at the last check, since these two can't be resized yet. | `load/fit.rs:1046`, `:1120`, `load/kdelinux.rs:413`, `load/steamos.rs:585` | S |

The tests that show them are in `~/backotter-work/zimaos-leave-out/older-faults/`.

### What is still there on 2026-12-27

Every bug above that isn't marked as fixed, with its place in `main` 853a058f1, and in rustic_core 05d5b75c for 9 and 10. One reviewer read today's code for each, and a second one tried to prove the answer wrong. Nothing was run for these. Number 36 is new and not in this table.

| | What is left | Where today | Size |
|---|---|---|---|
| 5 | A crypttab that can't be read is still recorded as missing. For a dump made without root that does little harm, as load refuses such a dump anyway. As root, after a disk error, nothing is said and load takes the dump. | `report.rs:4478`, `:4423`, `:4503`; `sys.rs:1388` | S |
| 6 | Nothing has changed. Decision: may `bko-holt rewrite` fail when it can't read the folder, or should it only warn? | `load/rewrite.rs:603` | S |
| 7 | Nothing has changed. Decision: should load stop, as it does with `--json`, or only say so and go on? | `load/exec.rs:2319` | S |
| 8 | 16 places still drop the earlier warnings. They are in the log and in the `--json` events, but not on the terminal. Three of the places only run with `--json`. | `load/exec.rs:1837`, `:1903`, `:1943`, `:2203`, `:2237`, `:2279`, `:2334`, `:2387`, `:2428`, `:2656`, `:2835`, `:2874`, `:2893`, `:2978`, `:3041`, `:3077` | S |
| 9 | Nothing has changed, and BackOtter's restic does the same. FreeBSD and NetBSD already warn, so the fix can be copied from there. A backup with `--strict-exit` would then exit 3. | rustic_core `osattrs/illumos.rs:191`, `:333`; restic `internal/fs/attrs_illumos.go` | S |
| 10 | Nothing has changed. FreeBSD already joins the three errors. | rustic_core `osattrs/illumos.rs:748` | S |
| 11 | Nothing has changed. | `backup/src/state.rs:737` | S |
| 12 | Nothing has changed for a full `/var/log`. The other cause, number 50 of the QA bug hunt, is fixed (50299692d). | `backup/src/run/mod.rs:2511`, `backup/src/status.rs:68` | S |
| 13 | Nothing has changed, and it happens more often than the row says: for a repository that was there already, setup never records the key, so stopping that setup early is enough. | `backup/src/setup/mod.rs:1419` | S |
| 15 | Nothing has changed. | `backup/src/run/mod.rs:2027` | S |
| 16 | Nothing has changed. The running restore's lock usually stops a second one, so the harm is mostly confusion. | `rescue/src/app/restore.rs:2789` | S |
| 17 | Nothing has changed. | `load/easyos.rs:616`; Tiny Hat has the checks at `load/tinyhat.rs:387` | S |
| 23 | A second disk with a ZFS pool's label can't be left out, and no other option gets past the refusal. On ZimaOS that is so even where the backup has the image of a volume on that disk. | `load/layout.rs:1626`, `:1818` | S |
| 24 | Nothing has changed. A new dump with `--only-disk` should work, but it needs the old machine. | `load/layout.rs:1221`, `:1462` | S |
| 25 | Nothing has changed. By today's rule, the system's own disk gets these words in 24 of the 117 recorded dumps. | `load/jsonout.rs:657`, `rescue/src/app/disks.rs:53` | M |
| 26 | Nothing has changed. Fedora Kinoite shows "/etc" and Ubuntu Core "/snap" for the same reason. | `load/fit.rs:923` | S |
| 27 | The dump's advice for a second disk that nothing had mounted, for LVM volumes mounted nowhere, and for a RAID that isn't started. | `report.rs:2968`, `qubes.rs:961`, `wholedisk.rs:491` | S |
| 28 | Nothing has changed. For a ZFS disk, two messages of the same plan contradict each other. | `load/unmakeable.rs:680` | S |
| 29 | Nothing has changed. | `load/jsonout.rs:845`, `:1226`; `bko-stick-stacks:1076` | S |
| 30 | Nothing has changed. | `rescue/src/app/strings.rs:1810`, `bko-stick-restore:665` | S |
| 31 | Nothing has changed. It needs the left-out disk to be in the same computer. | `load/mod.rs:1384`, `bugreport.rs:1195` | S |
| 32 | Nothing has changed. It is the only code of `source` that is missing there. | `docs/design/holt-json.md:1950`, `source/open.rs:3702` | S |
| 34 | Nothing has changed. | `bugreport.rs:1147`, `:1213` | S |
| 35 | Nothing has changed. The refusal comes at Review, before anything is erased. | `load/fit.rs:1331`, `:1257` | S |

## How to read the entries

- **Effort:** S is under an hour, M under a day, L more. Your own review and the farm runs come on top.
- **Behaviour change:** whether anything a user can see would differ. None of the suggestions is meant to change what a restore writes; one that turned out to would need your approval and an fsmeta/judge comparison. Where one changes messages, refusals or exit codes, it says so, and that is your decision. For the splits in bko-holt's load, comparing the printed plan before and after is a quick first check.
- **Checked:** "compiled" means that the change was applied in a scratch copy on this Mac and built there. Code for Linux, the BSDs and illumos isn't built on a Mac. "No new test failures" means that only tests failed that also fail without the change here. "Sketch" means that the shape was compared with the present code by reading only.
- **Forks:** every change to a patch can cost something at the next rebase. The entries say where the lines are ours alone.

## All entries

**Start here.** The changes that would save a new team member the most time, or protect them from the most expensive mistakes.

| | Tool | What | Criterion | Effort | Behaviour |
|---|---|---|---|---|---|
| 1 | bko-holt | [The systems that restore their own way are listed by hand in at least 12 places](#1-the-systems-that-restore-their-own-way-are-listed-by-hand-in-at-least-12-places) | Structure | M | no change |
| 2 | bko-holt | [A command or read that fails comes back as "there is none"](#2-a-command-or-read-that-fails-comes-back-as-there-is-none) | Error handling | M | changes |
| 3 | bko-holt | [Which hidden commands refuse a dry run is kept in three lists, and one has fallen behind](#3-which-hidden-commands-refuse-a-dry-run-is-kept-in-three-lists-and-one-has-fallen-behind) | Structure | S | no change |
| 4 | bko-rescue | [A new choice about the disks must be reset by hand in a list 650 lines away](#4-a-new-choice-about-the-disks-must-be-reset-by-hand-in-a-list-650-lines-away) | Structure | M | no change |
| 5 | bko-rescue, bko-holt | [The values that decide what gets erased are bare yes/no flags](#5-the-values-that-decide-what-gets-erased-are-bare-yesno-flags) | Naming | S | no change |
| 6 | bko-holt | [`run_core` repeats one failure block 16 times, and 15 of its exits drop earlier warnings](#6-run_core-repeats-one-failure-block-16-times-and-15-of-its-exits-drop-earlier-warnings) | Error handling | M | changes |
| 7 | bko-holt | [bko-holt has no map of its code, and nothing says what adding a system takes](#7-bko-holt-has-no-map-of-its-code-and-nothing-says-what-adding-a-system-takes) | Structure | M | no change |
| 8 | bko-holt | [`commands.rs` holds seven subjects in 17,100 lines, some in the wrong section](#8-commandsrs-holds-seven-subjects-in-17100-lines-some-in-the-wrong-section) | Structure | L | no change |
| 9 | bko-backup | [The search that decides whose repository this is exists twice, and the copies end differently](#9-the-search-that-decides-whose-repository-this-is-exists-twice-and-the-copies-end-differently) | Structure | M | no change |
| 10 | all | [Comments give finding and decision numbers as reasons, and many can't be looked up](#10-comments-give-finding-and-decision-numbers-as-reasons-and-many-cant-be-looked-up) | Comments | S | no change |
| 11 | bko-holt | [Six doc comments sit on the wrong function](#11-six-doc-comments-sit-on-the-wrong-function) | Comments | S | no change |
| 12 | rustic_core fork | [On illumos, an ACL that may not be read is recorded as "no ACL"](#12-on-illumos-an-acl-that-may-not-be-read-is-recorded-as-no-acl) | Error handling | M | changes |

**High value.** Mostly long functions and duplicated rules in code that changes often, and three errors that go unreported.

| | Tool | What | Criterion | Effort | Behaviour |
|---|---|---|---|---|---|
| 13 | bko-backup | [A failed rollback deletes the old password file and says it is back](#13-a-failed-rollback-deletes-the-old-password-file-and-says-it-is-back) | Error handling | S | changes |
| 14 | bko-backup | [When the run's result can't be written, nobody is told, and `status` calls the run "stopped"](#14-when-the-runs-result-cant-be-written-nobody-is-told-and-status-calls-the-run-stopped) | Error handling | S | changes |
| 15 | rustic_core fork | [On illumos, the second and third error of a file's attributes are thrown away](#15-on-illumos-the-second-and-third-error-of-a-files-attributes-are-thrown-away) | Error handling | S | changes |
| 16 | bko-holt | [The refusal and warning code of the special systems is copied four to six times](#16-the-refusal-and-warning-code-of-the-special-systems-is-copied-four-to-six-times) | Structure | M | no change |
| 17 | bko-holt | [38 private functions are all called `s`, and they do four different things](#17-38-private-functions-are-all-called-s-and-they-do-four-different-things) | Naming | S to start | no change |
| 18 | bko-rescue | [The check that a retry writes only the confirmed disks is written out three times](#18-the-check-that-a-retry-writes-only-the-confirmed-disks-is-written-out-three-times) | Structure | S | no change |
| 19 | bko-rescue | [The reader of a real restore's events lives in `demo.rs`, which says it is still to be written](#19-the-reader-of-a-real-restores-events-lives-in-demors-which-says-it-is-still-to-be-written) | Structure | M | no change |
| 20 | rustic_core and rustic forks | [BACKOTTER.md has 73 bullets under one heading, and the map of the code comes last](#20-backottermd-has-73-bullets-under-one-heading-and-the-map-of-the-code-comes-last) | Structure | M | no change |
| 21 | bko-holt | [`boot_stage` hides 245 lines of GRUB installation in one arm of a `match`](#21-boot_stage-hides-245-lines-of-grub-installation-in-one-arm-of-a-match) | Complexity | M | no change |
| 22 | bko-holt | [`luks()` does seven jobs in 588 lines](#22-luks-does-seven-jobs-in-588-lines) | Complexity | M | no change |
| 23 | bko-holt | [`build_with` is one 811-line function that every new system is threaded through](#23-build_with-is-one-811-line-function-that-every-new-system-is-threaded-through) | Complexity | L | no change |
| 24 | bko-holt | [`status::read_as` works out seven rows in one 534-line function](#24-statusread_as-works-out-seven-rows-in-one-534-line-function) | Complexity | M | no change |
| 25 | bko-holt | [`fit::one_raw` fits a whole disk in 542 lines, with a rare case in the middle](#25-fitone_raw-fits-a-whole-disk-in-542-lines-with-a-rare-case-in-the-middle) | Complexity | M | no change |
| 26 | bko-holt | [`report-bug` doesn't show that a new section must be learned before redaction is sealed](#26-report-bug-doesnt-show-that-a-new-section-must-be-learned-before-redaction-is-sealed) | Complexity | M | no change |
| 27 | bko-holt | [`find_root` searches three kinds of storage and also words every refusal](#27-find_root-searches-three-kinds-of-storage-and-also-words-every-refusal) | Complexity | M | no change |
| 28 | bko-holt | [The scan for systems other than Linux keeps each disk's facts in four lists matched by position](#28-the-scan-for-systems-other-than-linux-keeps-each-disks-facts-in-four-lists-matched-by-position) | Complexity | M | no change |
| 29 | bko-rescue | [`review_screen` plans, filters, builds rows, words them and handles the answers in 227 lines](#29-review_screen-plans-filters-builds-rows-words-them-and-handles-the-answers-in-227-lines) | Complexity | M | no change |
| 30 | bko-rescue | [`review_problem` uses `Go::Swap(Step::Review)` as a hidden signal and picks its question three times](#30-review_problem-uses-goswapstepreview-as-a-hidden-signal-and-picks-its-question-three-times) | Complexity | M | no change |
| 31 | bko-backup | [Setup is one 735-line function whose step numbers run out of order](#31-setup-is-one-735-line-function-whose-step-numbers-run-out-of-order) | Complexity | L | no change |
| 32 | bko-backup | [The function that gives a run's order also spells out some of its steps](#32-the-function-that-gives-a-runs-order-also-spells-out-some-of-its-steps) | Complexity | M | no change |
| 33 | bko-backup | [The btrfs planner ends one file system's decision in nine places with `out.push(live(..)); continue;`](#33-the-btrfs-planner-ends-one-file-systems-decision-in-nine-places-with-outpushlive-continue) | Complexity | S | no change |
| 34 | rustic_core fork | [`restore_contents` repeats its give-up loop five times](#34-restore_contents-repeats-its-give-up-loop-five-times) | Complexity | M | no change |
| 35 | bko-holt | [Safety checks are named `d3`, `d5` and `d9_mount` after decision numbers](#35-safety-checks-are-named-d3-d5-and-d9_mount-after-decision-numbers) | Naming | S | no change |

**When you are next in the file.** Not worth a session of their own. Do them when you change that code anyway.

| | Tool | What | Criterion | Effort | Behaviour |
|---|---|---|---|---|---|
| 36 | bko-holt, bko-backup | [Decisions depend on the wording of messages](#36-decisions-depend-on-the-wording-of-messages) | Error handling | S | no change |
| 37 | bko-rescue | [A restore that is still running is passed over in silence when it can't be followed](#37-a-restore-that-is-still-running-is-passed-over-in-silence-when-it-cant-be-followed) | Error handling | S | changes |
| 38 | bko-backup | [A run that can't read the last checked `system.json` goes on without a word](#38-a-run-that-cant-read-the-last-checked-systemjson-goes-on-without-a-word) | Error handling | S | changes |
| 39 | bko-backup | [Two of setup's mistakes get the wrong answer](#39-two-of-setups-mistakes-get-the-wrong-answer) | Error handling | S | changes |
| 40 | bko-holt | [`format()` decides twice which filesystems it can make](#40-format-decides-twice-which-filesystems-it-can-make) | Structure | S | no change |
| 41 | bko-holt | [EasyOS's plan promises to check whatever the boot stage would refuse, but leaves out two checks](#41-easyoss-plan-promises-to-check-whatever-the-boot-stage-would-refuse-but-leaves-out-two-checks) | Structure | M | changes |
| 42 | bko-holt | [The rule for a FAT's owner options at restore is written three times](#42-the-rule-for-a-fats-owner-options-at-restore-is-written-three-times) | Structure | S | no change |
| 43 | bko-holt | [`luks-headers` and `snapshot-layout` repeat their argument checks, and one edits the other's message](#43-luks-headers-and-snapshot-layout-repeat-their-argument-checks-and-one-edits-the-others-message) | Structure | M | no change |
| 44 | bko-rescue | [The list "every constant above" misses 13 of 523, and those are never checked](#44-the-list-every-constant-above-misses-13-of-523-and-those-are-never-checked) | Structure | S | no change |
| 45 | rustic_core fork | [The per-system modules don't share one interface, though three places say they do](#45-the-per-system-modules-dont-share-one-interface-though-three-places-say-they-do) | Structure | M | no change |
| 46 | bko-holt | [`other_close` sorts a list it never uses, and marks an argument it does use as unused](#46-other_close-sorts-a-list-it-never-uses-and-marks-an-argument-it-does-use-as-unused) | Structure | S | no change |
| 47 | bko-holt | [`restore()` picks one sentence from eight overlapping flags, and one branch can never run](#47-restore-picks-one-sentence-from-eight-overlapping-flags-and-one-branch-can-never-run) | Complexity | M | no change |
| 48 | bko-holt | [Which evidence of the boot loader wins is hidden in 245 lines](#48-which-evidence-of-the-boot-loader-wins-is-hidden-in-245-lines) | Complexity | M | no change |
| 49 | bko-backup | [The function that deletes old backups does five jobs with nine short-named parameters](#49-the-function-that-deletes-old-backups-does-five-jobs-with-nine-short-named-parameters) | Complexity | M | no change |
| 50 | bko-rescue | [The help after a failed restore is a tuple of four strings in a fixed order](#50-the-help-after-a-failed-restore-is-a-tuple-of-four-strings-in-a-fixed-order) | Complexity | S | no change |
| 51 | rustic_core fork | [The "late flags pass" has no function of that name, and its order isn't explained where it runs](#51-the-late-flags-pass-has-no-function-of-that-name-and-its-order-isnt-explained-where-it-runs) | Complexity | S | no change |
| 52 | bko-holt | [Three more long functions, and where they would split](#52-three-more-long-functions-and-where-they-would-split) | Complexity | M each | no change |
| 53 | all | [Six data types are unnamed tuples, read back as `.0`, `.1` and `.2`](#53-six-data-types-are-unnamed-tuples-read-back-as-0-1-and-2) | Naming | S each | no change |
| 54 | bko-holt | [Slackware's and PCLinuxOS's facts travel in variables called `gentoo`](#54-slackwares-and-pclinuxoss-facts-travel-in-variables-called-gentoo) | Naming | S | no change |
| 55 | bko-backup | [In a run, `now` is a snapshot's ID and the clock is called `host_now`](#55-in-a-run-now-is-a-snapshots-id-and-the-clock-is-called-host_now) | Naming | S | no change |
| 56 | rustic_core fork | [`ReadChoice::Over(None)` means two opposite things, and its comment gives one](#56-readchoiceovernone-means-two-opposite-things-and-its-comment-gives-one) | Structure | S | no change |
| 57 | rustic_core fork | [Two names in the fork don't say what the functions do](#57-two-names-in-the-fork-dont-say-what-the-functions-do) | Naming | S | no change |
| 58 | all | [One- and two-letter names that live for hundreds of lines](#58-one--and-two-letter-names-that-live-for-hundreds-of-lines) | Naming | S each | no change |
| 59 | all | [Three comments say what the code no longer does](#59-three-comments-say-what-the-code-no-longer-does) | Comments | S | no change |

## Start here

### 1. The systems that restore their own way are listed by hand in at least 12 places

- **bko-holt · Structure · effort M**
- Behaviour change: no, if each list keeps its members
- Checked: compiled with three of the lists moved; no new test failures

Two of those lists, both asking "is this tree the system's own, not fstab's?":

`holt/src/load/unlisted.rs:310`

```rust
/// Whether this layout's tree is fstab's: a Linux system whose own
/// module doesn't build it (KDE Linux, GNOME OS, `SteamOS`, Ubuntu
/// Core, Tiny Hat, Puppy, `EasyOS`, `ABRoot`).
fn fstab_tree(&self) -> bool {
    let v = &self.layout.v;
    self.fam.is_none()
        && super::kdelinux::of(v).is_none()
        && super::gnomeos::of(v).is_none()
        && super::steamos::of(v).is_none()
        && super::snapcore::of(v).is_none()
        && super::tinyhat::of(v).is_none()
        && super::puppy::of(v).is_none()
        && super::easyos::of(v).is_none()
        && super::abroot::of(v).is_none()
}
```

`holt/src/load/unrecognised.rs:110`

```rust
/// The systems whose restore tree is their own partitions, made by their own
/// builders, not what fstab or the mounts say.
fn own_tree(v: &Value) -> bool {
    super::steamos::of(v).is_some()
        || super::kdelinux::of(v).is_some()
        || super::snapcore::of(v).is_some()
        || super::tinyhat::of(v).is_some()
        || super::puppy::of(v).is_some()
        || super::zimaos::of(v).is_some()
        || super::easyos::of(v).is_some()
}
```

**Why it hurts.** Someone adding a distribution has to find every list with grep, and nothing fails when one is missed. The two above disagree: the first leaves out ZimaOS, the second GNOME OS and ABRoot, and neither says why. ZimaOS's absence from the first and GNOME OS's from the second turned out to be harmless, but only reading their modules showed that. `own_tree` in `load/unbacked.rs:51` has the same name as the second and different members again.

One gap is a real bug. ZimaOS's plan tells the user to give `--leave-out-disk` (`load/zimaos.rs:462`), and `docs/design/zimaos.md:627` promises that it works. load then refuses the option, because the list in `unbacked.rs` has no ZimaOS. I confirmed it with a test in a scratch copy. It is fixed in `main` since 2026-12-24 (6b051fa50, merged by 05c47a0bd).

| List | It decides | Names | Left out |
|---|---|---|---|
| `commands.rs:10881` `boot_stage`, `other/mod.rs:337` `restored_marker`, `status.rs:889` | the boot steps; which file shows that the restore is done | 11 | none |
| `reformat.rs:648` | whether `--reformat` is refused | 10 | Ubuntu Core |
| `commands.rs:9265` and `commands.rs:9300` | whether mount passes over fstab | 8 | deepin, ostree, ABRoot |
| `unlisted.rs:313` `fstab_tree` | whether to look for mounts fstab doesn't list | 8 | deepin, ostree, ZimaOS |
| `unrecognised.rs:112` `own_tree` | whether an unknown filesystem matters | 7 | deepin, ostree, ABRoot, GNOME OS |
| `load/unbacked.rs:51` `own_tree` | whether another disk may be left out | 5 (6 with the fix) | those four, SteamOS (explained) and ZimaOS (in it with the fix) |
| `commands.rs:9642-9698` | which system's own mounts the mount stage adds | 9 | deepin, ostree |
| `commands.rs:9740` | whether the tree may have no `/` | 5 | |
| `commands.rs:12073` | which directory the access-time lists skip | 4 | |

**Better.** One enum. A `match` with no `_` arm makes the compiler ask each question of whoever adds a system.

```rust
// load/own_system.rs
/// The systems whose restore goes its own way.  To add one, add it here:
/// every `match` below then fails to compile until its question is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnSystem {
    Deepin, Ostree, UbuntuCore, AbRoot, KdeLinux, GnomeOs,
    SteamOs, TinyHat, Puppy, ZimaOs, EasyOs,
}

type Detector = fn(&Value) -> Option<&Value>;

impl OwnSystem {
    const DETECTORS: [(Self, Detector); 11] = [
        (Self::Deepin, deepin::of),
        (Self::Ostree, ostree::of),
        // ... one line for each system
    ];

    /// The system LAYOUT is of; None for one restored the common way.
    pub(crate) fn of(layout: &Value) -> Option<Self> {
        Self::DETECTORS
            .iter()
            .find(|(_, detect)| detect(layout).is_some())
            .map(|(system, _)| *system)
    }

    /// Whether fstab says what the restored tree is.  Where it doesn't, the
    /// system's own module mounts the tree.
    pub(crate) fn tree_is_fstabs(self) -> bool {
        match self {
            Self::Deepin | Self::Ostree => true,
            Self::UbuntuCore | Self::AbRoot | Self::KdeLinux | Self::GnomeOs | Self::SteamOs
            | Self::TinyHat | Self::Puppy | Self::ZimaOs | Self::EasyOs => false,
        }
    }
}

// unlisted.rs
fn fstab_tree(&self) -> bool {
    self.fam.is_none() && OwnSystem::of(&self.layout.v).is_none_or(OwnSystem::tree_is_fstabs)
}
```

**When doing it.** Move one list per commit and keep its present members, with a comment on any answer that would surprise. ZimaOS needs one decision of its own: `tree_is_fstabs` above says no for it, where load says yes today. `luksunread.rs:38` names two of the systems for a question about sealed LUKS keys and can stay as it is.

### 2. A command or read that fails comes back as "there is none"

- **bko-holt · Error handling · effort M**
- Behaviour change: new warnings and refusals when a read fails; nothing on a healthy machine
- Checked: a to d compiled, no new test failures; of e, the new method alone

`Runner::run` (`sys.rs:15`) gives `None` when a program is missing, when it fails, and when it runs past 30 seconds. Reads of files and devices do the same with an I/O or permission error. The next `unwrap_or_default()` turns that into an empty list. 42 of the 142 `sys.run(` calls outside tests do this on the spot. Many of them are harmless, but the call doesn't say which.

**Why it hurts.** A newcomer who reads "no mounts" or "no packages" believes it. In the five places below, something later depends on the answer. The good model is already in the code: `tool_error` in `report/zfs.rs:18-29` tells "isn't installed" from "failed", warns, and says what to do.

**a. A failed `mount` looks like nothing mounted.** On the systems other than Linux, this list is what makes load refuse a disk with mounted filesystems, even with `--erase`.

`holt/src/other/load.rs:496`

```rust
    _ => sys
        .run("mount", &["-p"])
        .map(|t| mounts::parse_fstab(&t))
        .unwrap_or_default(),
};
```

```rust
/// The mounts here, as this system lists them.
///
/// # Errors
///
/// Which list couldn't be read.  What is mounted isn't known then, which is
/// not the same as nothing being mounted.
fn mounts_here(sys: &Sys, fam: Family) -> Result<Vec<mounts::FstabEntry>, String> {
    match fam {
        // ... illumos, Haiku, NetBSD and OpenBSD the same way
        _ => sys
            .run("mount", &["-p"])
            .map(|t| mounts::parse_fstab(&t))
            .ok_or_else(|| "`mount -p` failed".to_string()),
    }
}

// scan
let (mount_list, mounts_unknown) = match mounts_here(sys, fam) {
    Ok(list) => (list, None),
    Err(why) => (Vec::new(), Some(format!("what is mounted on it isn't known: {why}"))),
};
// ... and for each disk: unknown counts as in use, as a disk isn't written on a guess.
let mut in_use: Vec<String> = mounts_unknown.iter().cloned().collect();
```

Load's Linux scan reads `/proc/self/mountinfo` and `/proc/swaps` the same way (`target.rs:355-366`).

**b. A disk that opens but can't be read is dumped as blank.** `read_ok` is set as soon as the device opens. `read_at` returns fewer bytes on an I/O error, every prober then answers "not mine", and the fallback to udev's records is skipped as well.

`holt/src/report.rs:246`

```rust
let Some(src) = sys.open_dev(&d.b.dev_path()) else {
    return d;
};
d.read_ok = true;
// ...
if !whole || d.table.is_none() || matches!(d.table, Some(Table::Mbr(_))) {
    d.contents = probe::probe_all(&src);
}
d
```

```rust
// bytes.rs: WatchedSource wraps a source and remembers where the first read
// inside it came back short.  report.rs, examine():
let Some(file) = sys.open_dev(&d.b.dev_path()) else {
    return d;
};
d.opened = true; // was read_ok
let src = WatchedSource::new(&file);
// ... the table, the boot code and the probes, unchanged
if let Some(at) = src.first_short() {
    sys.warn(format!(
        "{}: a read at byte {at} came back short (an I/O error): what this dump says of its partition table and content may be missing or wrong",
        d.b.name
    ));
}
```

`src/zimaos.rs:1326` already has a private version of this wrapper, `ShortReads`, which could use the shared one.

**c. An fstab or crypttab that can't be read is dumped as missing.** The comment says an unread file is not "passed off as a missing file", but the last arm does exactly that.

`holt/src/sys.rs:887`

```rust
/// The file's bytes; None if it can't be read.  One larger than
/// `READ_MAX` isn't read either, and that's said in the dump's warnings
/// rather than passed off as a missing file.
pub fn read_bytes(&self, abs: &str) -> Option<Vec<u8>> {
    match crate::bytes::read_bounded(&self.p(abs), READ_MAX) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            self.warn(format!("{abs}: larger than {READ_MAX} bytes, so not read"));
            None
        }
        Err(_) => None,
    }
}
```

```rust
/// The file's bytes; None if it isn't there or can't be read, which this
/// doesn't tell apart: right for /sys and /proc, whose attributes may refuse
/// a read as a matter of course.  For a file whose absence means something,
/// `read_or_warn`.
pub fn read_bytes(&self, abs: &str) -> Option<Vec<u8>> {
    self.read_checked(abs).ok().flatten()
}

/// The text of a file the dump draws conclusions from when it is missing
/// (fstab, crypttab): None if it isn't there, and None with a warning if it
/// is there and can't be read.
pub fn read_or_warn(&self, abs: &str) -> Option<String> {
    match self.read_checked(abs) {
        Ok(b) => b.map(|b| String::from_utf8_lossy(&b).into_owned()),
        Err(e) => {
            self.warn(format!("{abs} is there but can't be read ({e}): the dump records it as missing"));
            None
        }
    }
}
```

`read_checked` holds today's body, and returns the error unless it is "not found". Call `read_or_warn` for fstab (`report.rs:3105`), crypttab (`report.rs:3488`), OpenRC's dmcrypt (`report.rs:3514`) and modeenv (`src/snapcore.rs:687`).

**d. A failed `rpm` looks like a system with no packages.** The caller has just seen that an RPM database exists. The package list decides the initramfs generator and the boot loader's package, so the mistake shows at restore time, far from its cause.

`holt/src/boot/packages.rs:118`

```rust
pub(crate) fn rpm_packages(sys: &Sys) -> Vec<Package> {
    let Some(t) = sys.run(
        "rpm",
        &["-qa", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n"],
    ) else {
        return Vec::new();
    };
```

```rust
) else {
    let why = if sys.installed("rpm") { "`rpm -qa` failed" } else { "rpm isn't installed" };
    sys.warn(format!(
        "this system has an RPM database, but {why}: the dump lists no packages, and may not name the initramfs generator or the boot loader's package; make rpm work and dump again"
    ));
    return Vec::new();
};
```

`snap changes` on Ubuntu Core has the same gap (`src/snapcore.rs:913`): if it fails, the check that refuses a dump during a refresh is skipped without a word.

**e. A directory that can't be read looks empty after `--reformat`.** Every other failure in `rewrite.rs` goes to `self.errors`. With this one, boot entries keep the old filesystem type, and the later pass that looks for leftovers uses the same function, so it misses them too.

`holt/src/load/rewrite.rs:528`

```rust
fn read_dir(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    v.sort();
    v
}
```

```rust
/// What is in the directory P, sorted.  One that isn't there has nothing in
/// it: most of these belong to a tool the system may not have.  Any other
/// error is reported, since the files in it would be left unedited.
fn list(&mut self, p: &Path) -> Vec<PathBuf> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let entries = match std::fs::read_dir(p) {
        Ok(entries) => entries,
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => return Vec::new(),
        Err(e) => {
            self.errors.push(format!("{}: {e}", p.display()));
            return Vec::new();
        }
    };
    let mut v = Vec::new();
    for entry in entries {
        match entry {
            Ok(e) => v.push(e.path()),
            Err(e) => self.errors.push(format!("{}: {e}", p.display())),
        }
    }
    v.sort();
    v
}
```

Its 18 callers then need `&mut self`. `bko-holt rewrite` would exit 1 where it exits 0 today, so this one needs your decision.

**First step.** Say it where everyone looks, on the function itself:

```rust
/// The command's standard output when it exits 0.  None: it is missing, it
/// failed, or it ran past the time limit; this doesn't tell them apart.
/// Where an empty answer means something, ask `Sys::installed` and warn, as
/// `tool_error` in report/zfs.rs does.
fn run(&self, prog: &str, args: &[&str]) -> Option<String>;
```

### 3. Which hidden commands refuse a dry run is kept in three lists, and one has fallen behind

- **bko-holt · Structure · effort S**
- Behaviour change: no
- Checked: compiled; the 28 command-line tests pass

`holt/src/main.rs:127`

```rust
/// The hidden helpers load's stages run that write to a disk or a tree:
/// under `BKO_HOLT_NO_COMMIT` they refuse to run at all (load never runs them
/// without --commit, which the variable refuses, so only a bug or a hand
/// would).
const WRITING_HELPERS: [&str; 16] = [
    "snapcore-boot-areas",
    "boot-areas",
// ... 14 more names
        // Not in the usage: run by load's close, partition and boot stages.
        Some("snapcore-boot-areas" | "boot-areas") => {
            ExitCode::from(bko_holt::load::snapcore::boot_areas_main(&args[1..]))
        }
        Some("md-lbs") => ExitCode::from(bko_holt::mdsb::main(&args[1..])),
        Some("umount-tree") => ExitCode::from(bko_holt::load::umounttree::main(&args[1..])),
```

`holt/tests/json_cli.rs:694`

```rust
#[test]
fn no_commit_stops_the_writing_helpers() {
    for h in [
        "snapcore-boot-areas",
        "boot-areas",
        "md-lbs",
// ... 11 more names
    ] {
```

**Why it hurts.** While `BKO_HOLT_NO_COMMIT` is set, a helper that writes to a disk must refuse to run: that is the last guard against a bug or a command typed by hand. Whether it refuses depends on a list of names far from the `match` that runs it. Someone who adds a helper sees only the `match`. If they miss the list, their helper has no guard, and nothing complains. The test has a third, hand-copied list, which already lacks two of the 16 (`ovl-origin` and `root-meta`).

**Better.** One table, where each line has to say whether the helper writes.

```rust
/// A program of bko-holt's own that a plan's commands or a dump's mount
/// hints run, not in the usage.
struct Helper {
    name: &'static str,
    run: fn(&[String]) -> u8,
    /// It writes to a disk or a tree, so it refuses to run at all under
    /// `BKO_HOLT_NO_COMMIT`.
    writes: bool,
}

const HELPERS: &[Helper] = &[
    writer("write-table", load::writetable::main),
    writer("root-meta", load::rootmeta::main),
    reader("gnomeos-check", load::gnomeos::main),
    // Its read-write form refuses under BKO_HOLT_NO_COMMIT itself.
    reader("zfs-mount", load::zfsmount::main),
    // ... 22 in all
];

// main
if let Some(helper) = HELPERS.iter().find(|h| Some(h.name) == name) {
    if helper.writes && jsonout::no_commit().is_some() {
        eprintln!("{}", jsonout::helper_refusal(helper.name));
        return ExitCode::from(2);
    }
    return ExitCode::from((helper.run)(&args[1..]));
}
```

`writer` and `reader` are two one-line `const fn`s that fill in `writes`. If the table lives in the library, the test can loop over it instead of keeping its own list. The comments now on the `match` arms move to the lines of the table.

### 4. A new choice about the disks must be reset by hand in a list 650 lines away

- **bko-rescue · Structure · effort M**
- Behaviour change: no
- Checked: claims checked; sketch

`rescue/src/app/mod.rs:879`

```rust
/// Another snapshot or machine: the disks' choices and the keys go.
pub(crate) fn forget_disks(&mut self) {
    for (_, _, p) in self.keys.drain(..) {
// ...
    self.plan = None;
    self.map.clear();
    self.fit.clear();
    self.lv_refused.clear();
    self.reformat.clear();
    self.accept_empty.clear();
// ...
    self.confirmed.clear();
    self.disks_notice = None;
    // Another machine's start-up prompt, or the same one's again.
    self.boot_offered.clear();
}
```

**Why it hurts.** `App` has 78 fields side by side (`app/mod.rs:227`), and nothing says which of them belong to the chosen snapshot. Someone who adds a question about a disk must know that the answer has to be cleared here as well. If they forget, a yes given for one machine's disks carries over to the next machine's, and neither the compiler nor the struct warns them. `confirmed_erase` is already missing from this list; that is harmless today only because Review always sets it together with `confirmed`.

**Better.** Put the 19 fields in a struct of their own. Forgetting is then one line, and a new field is forgotten with the rest.

```rust
/// What was decided and found for the chosen snapshot's disks, from Disks to
/// Review.  Another snapshot or machine starts from the default
/// (`App::forget_disks`), so a choice added here is forgotten with the rest.
#[derive(Default)]
pub(crate) struct DiskChoices {
    /// The last plan bko-holt made.
    pub(crate) plan: Option<plan::Plan>,
    pub(crate) map: Vec<(String, String, String)>,
    pub(crate) accept_empty: Vec<String>,
    pub(crate) confirmed: Vec<plan::Disk>,
    pub(crate) confirmed_erase: bool,
    // ... the other 14, each with its present comment
}

/// Another snapshot or machine: the disks' choices and the keys go.
pub(crate) fn forget_disks(&mut self) {
    // These have files behind them, wiped before they are forgotten.
    for (_, _, p) in self.keys.drain(..) {
        sys::wipe_file(&p);
    }
    self.forget_headers();
    self.forget_layout();
    self.disk = DiskChoices::default();
}
```

Uses become `self.disk.map` and so on: about 156 in `app/*.rs` and 60 in the tests. `App` has three more lists of this kind: `forget_repository` and `forget_store` in `mod.rs`, and `forget_review` in `restore.rs:1607`.

### 5. The values that decide what gets erased are bare yes/no flags

- **bko-rescue, bko-holt · Naming · effort S**
- Behaviour change: no
- Checked: both compiled; bko-rescue's 492 tests pass

**bko-rescue: the answer on the Resume screen.** `Some(false)` means "start again, erasing the disks".

`rescue/src/app/mod.rs:356`

```rust
/// Resume's answer: Some(true) Go on, Some(false) Start again.
pub(crate) resume: Option<bool>,
```

`rescue/src/app/review.rs:580`

```rust
let go_on = self.resume == Some(true);
let again = self.resume == Some(false);
```

**Why it hurts.** The two answers do opposite things to the disks: one keeps what was restored, the other erases every target. At the place of use, `self.pass_round != Some(false)` sends the reader back to this comment to learn which is which. It is easy to read `Some(false)` as "not resuming", which is what `None` means.

```rust
/// What the user chose on Resume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResumeAnswer {
    /// Go on with the stages an earlier restore left.
    GoOn,
    /// Erase the targets and make everything anew.
    StartAgain,
}

/// Resume's answer; None: not asked, nothing of a restore was found.
pub(crate) resume: Option<ResumeAnswer>,

// review_screen
let go_on = self.resume == Some(ResumeAnswer::GoOn);
let again = self.resume == Some(ResumeAnswer::StartAgain);
```

`pass_round` takes the same type. Eleven places name `true` or `false` today.

**bko-holt: the check before a disk may be wiped.** Three flags in a row, and at the call they can be swapped without an error.

`holt/src/load/target.rs:2723`

```rust
fn check_target(
    src: &Disk,
    t: &TargetDisk,
    opts: &Options,
    ours: &LayoutUuids,
    own: bool,
    recorded: bool,
    wrote: bool,
    m: &mut Mapping,
    sys: &Sys,
) {
```

`holt/src/load/target.rs:4519`

```rust
check_target(d, tg, &o, &ours, false, recorded, false, &mut m, &s);
```

**Why it hurts.** `own`, `recorded`, `wrote` and `ours` all sound like "this disk is load's", but each is a different fact with its own refusal. This function stands between the user and a wiped disk, so the call should show which fact is which.

```rust
/// What ties a target to an earlier stage of this layout.
#[derive(Clone, Copy, Default)]
struct EarlierStage {
    /// Something of load's is on it now (`loads_own`): a mount under
    /// --target, or one of the layout's pools imported there.
    still_open: bool,
    /// It is this layout's by this session's record (`recorded_ours`).
    recorded: bool,
    /// This session's partition stage wrote it for this source disk:
    /// --erase, which would wipe the restore, is never the way on.
    written: bool,
}

// the test's call
check_target(d, tg, &o, &ours, EarlierStage { recorded, ..EarlierStage::default() }, &mut m, &s);
```

### 6. `run_core` repeats one failure block 16 times, and 15 of its exits drop earlier warnings

- **bko-holt · Error handling · effort M**
- Behaviour change: only if you want it: earlier warnings would also reach stderr
- Checked: helper compiled at the quoted place

`holt/src/load/exec.rs:1723`

```rust
if let Err(e) = write_mark(sys, &status::format_began_marker(), &text) {
    log_line(&mut log, &format!("FAILED: {e}"));
    ev.fail(
        jsonout::failed_event(
            Some(s.name()),
            None,
            FailureCode::WriteFailed,
            None,
            &FailFacts::default(),
            &e,
            log_at,
        ),
        t0,
    );
    return (EXIT_FAILED, out, format!("bko-holt load: format: {e}\n"));
}
```

**Why it hurts.** `run_core` is the function that carries out a restore. It is 1,032 lines long, and much of that is this block: log the failure, send the JSON event, return. The steps a stage takes are hard to find between the copies.

The copies also differ in a way nobody would notice. `err` holds the warnings of the commands that already ran. The return above builds a new string and loses them; the one at `exec.rs:2119` keeps them. Whoever adds a check will copy the nearest block and may lose the user's warnings.

**Better.**

```rust
/// Stage S failed on something other than one of its steps: TEXT goes to the
/// log and into the `failed` event (code CODE), and the event stream ends.
/// The caller returns `EXIT_FAILED` with ERR plus its own line, so that the
/// warnings of the steps already run still reach the terminal.
fn stage_failed(
    ev: &mut Events<'_>,
    log: &mut Option<std::fs::File>,
    t0: Instant,
    log_at: Option<&str>,
    s: Stage,
    code: FailureCode,
    text: &str,
) {
    log_line(log, &format!("FAILED: {text}"));
    let facts = FailFacts::default();
    ev.fail(jsonout::failed_event(Some(s.name()), None, code, None, &facts, text, log_at), t0);
}

// the quoted place
if let Err(e) = write_mark(sys, &status::format_began_marker(), &text) {
    stage_failed(ev, &mut log, t0, log_at, s, FailureCode::WriteFailed, &e);
    err += &format!("bko-holt load: format: {e}\n");
    return (EXIT_FAILED, out, err);
}
```

**When doing it.** In a first commit keep each site's present return, so that the output stays byte for byte the same. Three sites differ and need a look: `exec.rs:2003` passes a step number, `exec.rs:1650` logs no `FAILED` line, and `exec.rs:2138` logs less than it reports. The marker writes at the start and end of a stage can then become two functions.

**Also here.** In text mode, three marker writes (`exec.rs:1749`, `exec.rs:1838`, `exec.rs:2309`) fail without a word. Under `--json` they stop the run. docs/design/holt-json.md says text mode goes on without the copy's markers, but not without the "unfinished" one, and without that a later `--through` can take a stage that stopped half way for done. One line would at least leave a trace: `log_line(&mut log, &format!("note: {e}"));`

### 7. bko-holt has no map of its code, and nothing says what adding a system takes

- **bko-holt · Structure · effort M**
- Behaviour change: no
- Checked: documents only

The whole of what the design document says about `holt/src/load`, which has 65 files:

`docs/design/layload.md:2012`

```md
- `bko-holt load` (`src/load/`): `layout.rs` reads the dump, `target.rs`
  scans the disks here and maps source disks onto them, `commands.rs` works
  out every stage's commands, `plan.rs` and `status.rs` are those stages.
```

**Why it hurts.** A new team member gets five file names. holt/README.md has no layout section either, and bko-backup has no README at all. bko-rescue shows how useful one is: its README has a table of files (`README.md:224`), though it lacks `pending.rs`, `hostkey.rs`, `scan.rs` and `pipe/`. The hard part is already done, because all 65 files open with a line saying what they are.

**Better.** A table in holt/README.md, one row per group. For `src/load`:

| Group | Files |
|---|---|
| Entry and stages | `mod` (arguments), `plan`, `exec` (the writing run), `status`, `open`, `jsonout`, `codes` |
| The dump, the disks here, refusals | `layout`, `target`, `release`, `kernelfs`, `sizes`, `unmakeable`, `unbacked`, `unlisted`, `unrecognised`, `luksunread` |
| What the stages run | `commands`, `fit`, `reformat`, `rewrite`, `shared`, `rawvol`, `rawlist`, `zfs_be`, `espdir`, `keptwipe`, `lukskeys`, `readback`, `settle`, `biosboot` |
| Boot tools | `gentoo_bls`, `ugrd`, `dmcrypt`, `mkinitfs`, `mkinitrd_rh`, `zfsbootmenu`, `peppermint`, `truenas`, `qubes` |
| Systems restored their own way | `abroot`, `deepin`, `easyos`, `gnomeos`, `kdelinux`, `ostree`, `puppy`, `snapcore` (Ubuntu Core), `steamos`, `tinyhat`, `transactional`, `zimaos` |
| Hidden commands a plan runs | `atimesback`, `efidedupe`, `fatset`, `grubprefix`, `logcopy`, `luks1digest`, `rootmeta`, `umounttree`, `unflag`, `writetable`, `zfsmount` |
| Archiver settings | `archcap`, `archprofile` |

The eight files in `src/redact/` without a module comment need one line each.

**The checklist.** Adding a distribution is the most likely first task, and it starts at `SUPPORTED`. The rule that matters is in the first lines of a 98-line paragraph. The rest describes single systems, some of them a second time beside their rows.

`holt/src/osrel.rs:108`

```rust
/// The systems bko-holt supports, as os-release's ID and the major part of
/// `VERSION_ID` ("*": any, for a rolling release that numbers its snapshots),
/// with how people name them.  Each has a whole-machine test in `HoltTest1All`
/// (testvm/holttest1d/README.md says which guests pass).  The Ubuntu-based ones use Debian's
// ... 92 more lines, one system after the other
/// /boot, grub-mkconfig; nothing in load knows 66 (docs/design/obarun.md);
/// its scenario is `scenarios/obarun.rs`.
pub const SUPPORTED: &[(&str, &str, &str)] = &[
    ("debian", "13", "Debian 13"),
```

```rust
/// The systems bko-holt supports: os-release's ID, the major part of
/// `VERSION_ID`, and how people name them.  "*" takes any version; "" takes an
/// os-release with no `VERSION_ID`.  A derivative never counts by its
/// `ID_LIKE`: it needs a row of its own.  What a system is, how it boots and
/// where its design document is stand beside its row, and only there.
///
/// To add a system that boots with tools bko-holt knows (Obarun, a6e7f5d1, is
/// an example): the row, a scenario in `scenarios/`, the list in
/// holt/README.md, and a clause in `check_supported` if the major takes in too
/// much.
///
/// To add one with a backup tree of its own (EasyOS, eec2b28b), also:
/// - its module here: what it reads, `add_to_boot` and `refusal`;
/// - `report::build_with`, which calls the first two;
/// - `dump_with` in lib.rs, which calls `refusal`: without that line a refused
///   dump is written as a good one;
/// - `other/offline.rs` (`dump --disk`) and `source/open.rs` (the stick);
/// - `load/`: its restore, and the checks in commands.rs, reformat.rs,
///   status.rs and unrecognised.rs that ask which system this is.
pub const SUPPORTED: &[(&str, &str, &str)] = &[
```

### 8. `commands.rs` holds seven subjects in 17,100 lines, some in the wrong section

- **bko-holt · Structure · effort L**
- Behaviour change: no
- Checked: the first move, `mkfs.rs`, compiled whole

`holt/src/load/commands.rs:1436`

```rust
// ---- partition ----------------------------------------------------------
// ... 430 lines
pub(crate) const DRACUT_EACH_KERNEL: &str = concat!(
// ... 360 lines
fn drakx_install_sh(t: &str, disk: &str, os: &str, package: &str) -> Cmd {
// ... 220 lines
    fn partition(&mut self) -> Vec<Cmd> {
// ... 100 lines
// ---- assemble -----------------------------------------------------------
```

**Why it hurts.** The six section comments are the only map of this file, and they are partly wrong. Someone asked to change how an initramfs is rebuilt looks under "boot", but the dracut and GRUB scripts are in the partition section, 9,000 lines earlier. The LUKS keyslot helpers that assemble uses come after the close stage. 34 other files already add their own `impl Builder` block, so the way out is well tried.

**Better.** One module per subject, and one commit per module, moves only.

```rust
// load/commands.rs keeps Cmd, KeyAsk, Built, Names, build and Builder, and gains:
mod mkfs;       // 6440-7275: mke2fs to mkswap, functions without Builder
mod slackware;  // 15305-17110: LILO, ELILO, mkinitrd
mod initramfs;  // 1866-2250: the dracut, GRUB and DrakX scripts
mod luks;       // 433-610, 4363-5430, 15067-15274
mod partition;  // the rest of 1436-2550
mod assemble;   // 2551-6439 without the LUKS part
mod format;     // 7277-8946
mod mount;      // 8947-9773
mod restore;    // 9775-10592
mod boot;       // 10593-15066, with 21-59 and 15281-15304
pub use mkfs::*;
pub(crate) use initramfs::*;
```

The re-exports keep paths such as `commands::mkfs_xfs` working. Start with `mkfs` (it only needs `use super::*;`), then `slackware`, which the rest reaches through five methods. Pick a time when no other session has the file changed. This also settles where the pieces from [entry 21](#21-boot_stage-hides-245-lines-of-grub-installation-in-one-arm-of-a-match) and [entry 22](#22-luks-does-seven-jobs-in-588-lines) go.

### 9. The search that decides whose repository this is exists twice, and the copies end differently

- **bko-backup · Structure · effort M**
- Behaviour change: no
- Checked: compiled; all tests pass but three that need Linux

Setup's copy:

`backup/src/setup/mod.rs:602`

```rust
/// The newest snapshot's system.json, as Run step 1 reads it: of the
/// newest not tagged `bko-damaged`, a `bko-unchecked` one whose system.json
/// is missing or unreadable passed over.  One whose tree is no longer in
/// the index is passed over too, but when nothing else is found the first
/// such is the answer (`Missing`), never "no snapshot": the repository
/// holds snapshots, possibly another machine's.
fn newest_system(r: &Rustic, snaps: &[Snapshot]) -> Result<decide::NewestSystem, Stop> {
// ... the order, the limit of 64 and the parsing, as in the run
            Err(e) if crate::run::parse_lost_from_index(&e) => {
                lost.get_or_insert_with(|| s.id.clone());
                continue;
            }
// ...
    Ok(passed
        .or_else(|| {
            lost.map(|id| {
                decide::NewestSystem::Doc(
                    id,
                    Err("its tree is no longer in the repository's index".into()),
                )
            })
        })
        .unwrap_or(decide::NewestSystem::NoSnapshot))
}
```

**Why it hurts.** This search guards against writing into another machine's backups. The run has its own copy of the order, the limit of 64 and the rules for passing over a snapshot (`run/mod.rs:685-745`). Setup's comment says it reads "as Run step 1 reads it", but it doesn't: when every snapshot's tree is lost, setup refuses and the run goes on. docs/design/bko-backup.md says that both are meant; neither copy does. The comment also names the wrong variant: it says `Missing` where the code returns `Doc` with an error. Someone who changes one copy will miss the other, or will "fix" the difference.

**Better.** One search in `run/newest.rs`, and the difference stated where it is made.

```rust
/// What `find` found.
pub(crate) struct Newest {
    /// `NoSnapshot` too when every tree read is lost: LOST then names one.
    pub system: NewestSystem,
    /// The snapshot SYSTEM is of; None when only passed-over ones were read.
    pub of: Option<String>,
    /// The newest snapshot whose tree is lost.
    pub lost: Option<String>,
}

/// The newest snapshot not tagged `bko-damaged`, then the damaged ones; one
/// whose tree is lost, and one `decide::passes_over` takes, is passed over,
/// said.  With only such ones, the newest `passes_over` took is the answer.
pub(crate) fn find(r: &Rustic, snaps: &[Snapshot], say: &mut dyn FnMut(&str)) -> Result<Newest, Stop> {
    // ... the run's loop, as it is
}

// the run
// Every tree lost counts as no snapshot here: the repository's ID, checked
// above, already says it is the one setup recorded.
let newest = newest::find(&r, &snaps, say)?;
decide::install_id_check(&newest.system, &st.install_id)?;

// setup
// Every tree lost is refused here, unlike in a run: the repository holds
// snapshots, possibly another machine's.
let found = newest::find(&r, &snaps, &mut |_| {})?;
let newest = match (found.system, found.lost) {
    (NewestSystem::NoSnapshot, Some(id)) => {
        NewestSystem::Doc(id, Err("its tree is no longer in the repository's index".into()))
    }
    (system, _) => system,
};
```

A small `read_system(r, id)` beside it can serve the other places that read and parse a snapshot's `system.json`: `run/mod.rs:1635`, `run/mod.rs:1850`, `status.rs:173` and, if its messages may change, `cmd.rs:393`.

### 10. Comments give finding and decision numbers as reasons, and many can't be looked up

- **all · Comments · effort S**
- Behaviour change: no
- Checked: counted by script against docs/, the READMEs, CLAUDE.md and testvm/audit

This comment guards the rule for which disks may be wiped without `--erase`:

`holt/src/load/target.rs:2219`

```rust
// The same disk: its mark names its size and kernel identity as
// they are now, and, where it has no serial or WWID to tell it by,
// it is as that stage leaves a disk, its table and nothing on it (a
// blank one passes above), so another used disk that came up under
// its kernel name isn't wiped without --erase (Batch 6 concern 2;
// the table alone let an earlier restore's disk through: Batch 6
// re-check, exec-3 X4), nor one carrying a copy of the table over
// data the stage would have zeroed (open-findings-A entry 5).
// This session's record of T: a disk with no serial or WWID is
// named by it by kernel name and size alone, so it must also carry
// the table the record says load wrote (`partition_done`): another
// disk of that size that came up under the name, with this
// layout's identifiers but not its table, isn't wiped without
// --erase (open-findings-A entry 5; regression fixes, residual 5).
// A source disk with no table: the disk must hold nothing but what
// load puts there (`as_load_left_tableless`; review-today P-8).
```

**Why it hurts.** A newcomer will want to read the sources before changing a rule like this. The lists "Batch 6", "open-findings-A" and "review-today" aren't in the repository. The numbers also cut the sentences into pieces, so the real reasons get harder to see.

- bko-holt's comments outside tests use 62 different audit numbers. 26 of them (57 uses) are explained nowhere in the repository, for example `probe-1`, `cmds-1` and `r2stacks-1`. Only `git log --grep=probe-1` leads anywhere.
- The forks mention 46 audit numbers 95 times, and rules such as S2 and E1, which are defined in other repositories.
- bko-rescue has 22 such comments in 7 files.

**Better.** Say the reason, and drop the number unless a document in the same repository explains it. Then name the document.

```rust
// ... they are now, and, where it has no serial or WWID to tell it by, it is
// as that stage leaves a disk: its table and nothing on it (a blank one
// passes above).  So neither of these is wiped without --erase: another used
// disk that came up under its kernel name (the table alone would let an
// earlier restore's disk through), and a disk with a copy of the table over
// data the stage would have zeroed.
// This session's record of T names a disk with no serial or WWID by kernel
// name and size alone, so the disk must also carry the table the record says
// load wrote (`partition_done`).  Another disk of that size under the same
// name, with this layout's identifiers but not its table, isn't wiped
// without --erase.
// A source disk with no table: the disk must hold nothing but what load puts
// there (`as_load_left_tableless`).
```

**When doing it.** The numbers can stay in the names and comments of tests, where they tie a test to its commit. For the rest, one paragraph in each code map (docs/audit-ledger.md for holt, BACKOTTER.md for the forks) can say what the forms mean:

```md
Codes such as "audit cmds-1" are findings of the December 2026 audits. Their
lists aren't in this repository: `git log --grep=cmds-1` finds the commit that
fixed it, and docs/audit-ledger.md has the ones still open.
```

### 11. Six doc comments sit on the wrong function

- **bko-holt · Comments · effort S**
- Behaviour change: no
- Checked: all six read against both functions

`holt/src/load/exec.rs:1242`

```rust
/// The writing run, each step run by STEP, its events to EV.
/// `RUN_DIR/keys` wiped (holt-json.md's open question 25): each regular
/// file in it overwritten with zeros to its length, then the whole
/// directory removed; a symbolic link is removed, never followed.  Gone
/// already is done.
fn wipe_run_keys(sys: &Sys) -> Result<(), String> {
// ...
fn run_core(
    layout: &Layout,
```

`holt/src/load/commands.rs:1438`

```rust
/// GPT attribute bits as sfdisk names them.
/// The disk signature of a GPT disk's protective MBR (the dump's first
/// entry's uuid, blkid's SIGNATURE-01), when it isn't zero.
pub fn pmbr_signature(disk: Option<&Value>) -> Option<u32> {
// ...
pub fn gpt_attrs(a: u64) -> Result<String, u32> {
```

**Why it hurts.** Each time, a new function was inserted between a comment and its owner, and the two comments now read as one. An editor tells a newcomer that `wipe_run_keys` is "the writing run", and that a disk signature is "GPT attribute bits". `run_core`, the most important function of a restore, has no description.

**Better.**

```rust
/// `RUN_DIR/keys` wiped (holt-json.md's open question 25): each regular file
/// in it overwritten with zeros to its length, then the whole directory
/// removed; a symbolic link is removed, never followed.  Gone already is done.
fn wipe_run_keys(sys: &Sys) -> Result<(), String> {

/// The writing run, each step run by STEP, its events to EV: the exit status,
/// and the text for stdout and stderr.
fn run_core(

/// The disk signature of a GPT disk's protective MBR (the dump's first entry's
/// uuid, blkid's SIGNATURE-01), when it isn't zero.
pub fn pmbr_signature(disk: Option<&Value>) -> Option<u32> {

/// GPT attribute bits as sfdisk names them.
pub fn gpt_attrs(a: u64) -> Result<String, u32> {
```

The other four, text unchanged:

- `load/mod.rs:942`, the lines on `bko-holt load ARGS`: down to `main` (`load/mod.rs:956`).
- `commands.rs:9115`, "The device (kernel name) the dump's mounts show at FILE": to `mounted_device_at` (`commands.rs:9157`).
- `commands.rs:12414`, "AnduinOS with its own GRUB": to `anduinos_signed_grub` (`commands.rs:12547`).
- `commands.rs:13793`, "A store system ... with --removable": to `store_removable` (`commands.rs:13912`).

### 12. On illumos, an ACL that may not be read is recorded as "no ACL"

- **rustic_core fork · Error handling · effort M**
- Behaviour change: yes: a refused ACL read is warned about and counted
- Checked: confirmed by reading; not run on illumos

`crates/core/src/backend/osattrs/illumos.rs:189`

```rust
/// Errors that mean the file system or the user can't have this kind of
/// metadata, rather than that reading it failed.
fn unsupported(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::ENOSYS | libc::ENOTSUP | libc::EINVAL | libc::EPERM | libc::EACCES)
    )
}
// ...
    let mut entries = match get_ace(AclOf::Path(path)) {
        Ok(entries) => entries,
        Err(err) if unsupported(&err) => {
            debug!("no ACL for {}: {err}", path.display());
            return Ok(());
        }
```

**Why it hurts.** The name says that the filesystem has no ACLs, but the list includes "permission denied" (`EPERM`, `EACCES`). A file whose ACL couldn't be read goes into the snapshot as having none, with only a debug line. A later restore gives it the plain ACL of its mode, so entries that denied access are gone.

Four functions in the fork are called `unsupported`, each with its own list of errors, and this file uses two of them. FreeBSD and NetBSD had the same fault. They now have a separate `no_acls`, whose comment says that a refusal must be reported, so nobody can tell whether the difference on illumos is meant.

**Better.**

```rust
/// Errors reading an ACL that mean the file system has none, rather than that
/// reading it failed.  A refusal (`EACCES` where the ACL denies the user
/// `read_acl`, `EPERM`) is not among them: such an ACL is there, and a backup
/// that can't read it says so, as on FreeBSD and NetBSD.
fn no_acls(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc::ENOSYS | libc::ENOTSUP | libc::EINVAL))
}
```

**When doing it.** Use it in `strip_acl` too (`illumos.rs:772`). Rename the other two private ones for what they are: `no_system_extattrs` in `freebsd_netbsd.rs:217` and `no_attributes` in `haiku.rs:36`. The restic fork has the same list in `internal/fs/attrs_illumos.go:157` and should change with it. With `--strict-exit`, a backup that may not read an ACL would then exit 3. If today's behaviour is wanted, rename the function to `acl_unavailable` and say so in its comment.

## High value

### 13. A failed rollback deletes the old password file and says it is back

- **bko-backup · Error handling · effort S**
- Behaviour change: yes, only when putting a file back fails
- Checked: compiled; all tests pass but three that need Linux

`backup/src/state.rs:713`

```rust
if let Err(e) = r {
    // Back as they were: each earlier file, or none where there
    // was none.
    for (name, _) in &changes[..i] {
        let (_, old) = staged(dir, name);
        let p = dir.join(name);
        if old.exists() {
            let _ = std::fs::rename(&old, &p);
        } else {
            drop_file(&p, secret(name));
        }
    }
    clean(changes.len());
    let _ = sync();
    return Err(format!(
        "can't put {} in place: {e}; the earlier files are back",
        p.display()
    ));
}
```

**Why it hurts.** This function replaces the repository's password, the REST address and `config.json` as one change. If renaming a file back fails, the error is dropped, `clean` deletes the held `.old` copy, and the message still says "the earlier files are back". Whoever debugs a failed setup trusts that sentence and never looks for the lost password. It takes two failures in a row, so it is rare, but the file can't be replaced.

**Better.**

```rust
let mut stuck: Vec<String> = Vec::new();
for (name, _) in &changes[..i] {
    let (_, old) = staged(dir, name);
    let p = dir.join(name);
    if old.exists() {
        if let Err(back) = std::fs::rename(&old, &p) {
            stuck.push(format!("{} ({back})", old.display()));
        }
    } else {
        drop_file(&p, secret(name));
    }
}
for (j, (name, _)) in changes.iter().enumerate() {
    let (st, old) = staged(dir, name);
    drop_file(&st, secret(name));
    // From I on, NAME.old is a second link to the file still in place:
    // unlinked, never zeroed.  Before I, one still there is the only earlier
    // copy: kept.
    if j >= i {
        let _ = std::fs::remove_file(&old);
    }
}
// ... sync, as now
let end = if stuck.is_empty() {
    "the earlier files are back".to_string()
} else {
    format!(
        "these earlier files couldn't be put back, rename each to its name without .old before setup runs again (setup removes them): {}",
        stuck.join(", ")
    )
};
return Err(format!("can't put {} in place: {e}; {end}", p.display()));
```

The doc comment (`state.rs:649`) makes the same promise and needs the same exception. It should also say that an error from the last sync of the folder comes back with the new files already in place.

### 14. When the run's result can't be written, nobody is told, and `status` calls the run "stopped"

- **bko-backup · Error handling · effort S**
- Behaviour change: new lines in the log when a write fails; exit codes stay
- Checked: compiled; all tests pass but three that need Linux

`backup/src/run/mod.rs:2274`

```rust
let dir = logs.run_path(&name);
let _ = std::fs::write(dir.join("result.json"), report::run_doc(rep, done).pretty());
// ...
            let _ = store_logs.prune(store::LOGS_KEPT, &name);
// ...
let _ = logs.prune(store::LOGS_KEPT, &name);
if ctx.machine.is_some() {
    // The log just copied.
    let _ = h.sync_target();
}
```

**Why it hurts.** `bko-backup status` reads `result.json`. Without it, it reports "no result.json: the run was stopped before its end" (`status.rs:68`). With a full `/var/log`, a good and checked backup is therefore shown as one that was killed, and the log has no word of the real cause. The neighbouring lines do report their errors, so a newcomer can't tell whether these four were left out on purpose.

**Better.**

```rust
let result = dir.join("result.json");
if let Err(e) = std::fs::write(&result, report::run_doc(rep, done).pretty()) {
    rep.say(&format!(
        "{} not written ({e}): `bko-backup status` will show this run without its result",
        result.display()
    ));
}
// ... and the other three:
if let Err(e) = store_logs.prune(store::LOGS_KEPT, &name) {
    rep.say(&format!("the store's older logs weren't pruned: {e}"));
}
if let Err(e) = logs.prune(store::LOGS_KEPT, &name) {
    rep.say(&format!("older logs weren't pruned: {e}"));
}
if let Some(e) = h.sync_target() {
    rep.say(&e);
}
```

Change the text in `status.rs` to "the run was stopped before its end, or couldn't write it". The reading side has the same gap twice: an unreadable `result.json` (`store.rs:840`) and an unreadable log folder (`status.rs:164`) both come out as "none".

### 15. On illumos, the second and third error of a file's attributes are thrown away

- **rustic_core fork · Error handling · effort S**
- Behaviour change: yes: more warnings; `--strict-exit` can exit 1 where it exited 0
- Checked: confirmed by reading; not run on illumos

`crates/core/src/backend/osattrs/illumos.rs:755`

```rust
    restore_zfs_project(path, node, known_bko)
        .and(xattr_meta)
        .and(flags)
}
```

**Why it hurts.** `.and()` looks as if it combined the results, but it keeps only the first error. The first one here can be "this file system has no projects", which the caller warns about once and never counts. A real failure behind it is then never seen. Linux, FreeBSD and NetBSD join their errors with `RestoreErrors`, which this file already imports, so a reader who knows those modules expects the same.

**Better.**

```rust
let project = restore_zfs_project(path, node, known_bko);
RestoreErrors::result(
    [project, xattr_meta, flags]
        .into_iter()
        .filter_map(Result::err)
        .collect(),
)
```

What is restored doesn't change, nor does the order of the calls. The comment above the function (`illumos.rs:729-737`) says "The first of" and must change with it. Three more places in the file keep only the first error (`illumos.rs:326`, `illumos.rs:1304`, `illumos.rs:1388`); there a real error is always returned, so only its companions' text is lost.

### 16. The refusal and warning code of the special systems is copied four to six times

- **bko-holt · Structure · effort M**
- Behaviour change: no
- Checked: compiled with all six modules switched; no new test failures

`holt/src/puppy.rs:393`

```rust
/// Refusals and warnings, each with its code.
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub refusals: Vec<(&'static str, String)>,
    pub warnings: Vec<(&'static str, String)>,
}

impl Said {
    fn refuse(&mut self, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        if !self.refusals.iter().any(|(_, m)| *m == msg) {
            self.refusals.push((code, msg));
        }
    }

    fn warn(&mut self, sys: &Sys, code: &'static str, msg: impl Into<String>) {
        let msg = msg.into();
        sys.warn(msg.clone());
        if !self.warnings.iter().any(|(_, m)| *m == msg) {
            self.warnings.push((code, msg));
        }
    }
}
```

**Why it hurts.** This is word for word the same in `puppy.rs`, `easyos.rs`, `tinyhat.rs` and `zimaos.rs`, and so is the code that writes it to the JSON. The `refusal` function that reads it back stands in six files. A newcomer who adds a distribution copies the nearest module, and one who changes how refusals are reported has to find every copy. With no shared home, `easyos.rs` already borrows helpers from `puppy.rs` and `tinyhat.rs`, as if EasyOS depended on them.

**Better.** One module, `src/owntree.rs`:

```rust
//! What the modules of systems with a backup tree of their own share
//! (easyos, puppy, tinyhat, zimaos; the refusals also snapcore's and deepin's).

/// Refusals and warnings, each with its code.
#[derive(Debug, Clone, Default)]
pub struct Said { /* as above, with `refuse` and `warn` */ }

impl Said {
    /// O, a system's boot section, closed with `refusals`, `refusal_codes`
    /// and `warning_codes`; and the refusals' texts.
    pub(crate) fn finish(&self, o: Obj) -> (Value, Vec<String>) {
        let refusals: Vec<String> = self.refusals.iter().map(|(_, m)| m.clone()).collect();
        let codes = |v: &[(&'static str, String)]| v.iter().map(|(c, _)| *c).collect::<Vec<_>>();
        let json = o
            .set("refusals", refusals.clone())
            .set("refusal_codes", codes(&self.refusals))
            .set("warning_codes", codes(&self.warnings))
            .build();
        (json, refusals)
    }
}

/// Why the dump V can't be used, when it has boot.SECTION and that refused.
pub fn refusal(v: &Value, section: &str) -> Option<String> {
    let r: Vec<&str> = v
        .at(&["boot", section, "refusals"])
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!r.is_empty()).then(|| r.join("; "))
}

// puppy.rs keeps its public name, so no caller changes:
pub fn refusal(v: &Value) -> Option<String> {
    crate::owntree::refusal(v, "puppy")
}
```

As a second step, move `add_warning_code`, `puppy::safe_rel`, `puppy::count_upper` and `tinyhat::boot_areas_of` there too.

### 17. 38 private functions are all called `s`, and they do four different things

- **bko-holt · Naming · effort S to start**
- Behaviour change: no
- Checked: compiled in four files; no new test failures

`holt/src/qubes.rs:33`

```rust
fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}
```

`holt/src/zimaos.rs:397`

```rust
fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    v.at(path).and_then(Value::as_str)
}
```

`holt/src/load/unrecognised.rs:102`

```rust
fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}
```

`holt/src/probe/luks.rs:104`

```rust
fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| {
        x.as_str()
            .map(str::to_string)
            .or_else(|| x.as_u64().map(|n| n.to_string()))
    })
}
```

**Why it hurts.** About 2,100 calls read `s(e, "file")` or `s(d, &["os", "id"])`. A newcomer has to look up what `s` means in each file, and the answer varies: an owned string, a borrowed one, a value found along a path, or, in `probe/luks.rs`, a number turned into text. Code moved from one file to another can change its meaning and still compile. `strs` is copied into eight files of `load/` in the same way, and `u` into three.

**Better.** `Value` already has the borrowed forms, `get_str` and `str_at`. Add the owned one beside them:

```rust
// json.rs
/// The text at KEY, owned; None if there is none or it isn't text.
pub fn get_string(&self, key: &str) -> Option<String> {
    self.get_str(key).map(str::to_string)
}

// a caller
let id = e.get_string("file");        // was s(e, "file")

// probe/luks.rs: the one that differs gets a name that says so
/// The value at K as text; a number is written out.
fn text_or_number(v: &Value, k: &str) -> Option<String> {
```

Rename the one in `probe/luks.rs` at once. Replace the others in files you are changing anyway; a single commit over 2,100 calls would get in the way of every other session. 29 of the 38 are the owned form, five equal `str_at` and three equal `get_str`.

### 18. The check that a retry writes only the confirmed disks is written out three times

- **bko-rescue · Structure · effort S**
- Behaviour change: no
- Checked: compiled; all 492 tests pass

`rescue/src/app/restore.rs:1536`

```rust
let p = match self.plan_run(ui, &pl, s::PLANNING_REVIEW) {
    Ok(p) => p,
    Err(g) => return if g == Go::Back { Go::Stay } else { g },
};
let duid = matches!(self.wh.os, Os::OpenBsd | Os::NetBsd) && st.done("partition");
if let Err(what) = same_disks(&self.confirmed, &p, duid) {
    return self.disks_moved(ui, what);
}
if let Some(g) = self.keys_again(&p, Retry::Again) {
    return g;
}
```

**Why it hurts.** This is what stops a retry from writing to a disk nobody confirmed. It stands in "Try again" (above), in "Install without an entry" (`restore.rs:1760`) and in the new plan after the keys are wiped (`restore.rs:714`). The third copy leaves out `st.done("partition")` without saying why. Someone who adds a fourth way to retry, or makes the check stricter, has to find all three and work out whether that difference is meant.

**Better.**

```rust
/// A new plan for runs after Review: it must write only the disks confirmed
/// there (`same_disks`), and the keys it still needs after the wipe are asked
/// for again (`keys_again`).  Every retry goes through here.  PARTITIONED: the
/// partition stage is done, so on OpenBSD and NetBSD a disk's serial (its
/// DUID) may have changed.  Err is where to go instead.
fn replan_confirmed(&mut self, ui: &mut dyn Ui, pl: &Load, partitioned: bool, retry: Retry) -> Result<Plan, Go> {
    let p = match self.plan_run(ui, pl, s::PLANNING_REVIEW) {
        Ok(p) => p,
        Err(g) => return Err(if g == Go::Back { Go::Stay } else { g }),
    };
    let duid_written = partitioned && matches!(self.wh.os, Os::OpenBsd | Os::NetBsd);
    if let Err(what) = same_disks(&self.confirmed, &p, duid_written) {
        return Err(self.disks_moved(ui, what));
    }
    match self.keys_again(&p, retry) {
        Some(g) => Err(g),
        None => Ok(p),
    }
}

// replan_after_wipe
// The keys are wiped in the boot stage, so partition is done.
let p = match self.replan_confirmed(ui, &pl, true, Retry::Again) {
    Ok(p) => p,
    Err(g) => return Some(g),
};
```

### 19. The reader of a real restore's events lives in `demo.rs`, which says it is still to be written

- **bko-rescue · Structure · effort M**
- Behaviour change: no
- Checked: the move compiled

`rescue/src/demo.rs:24`

```rust
//! The events are holt-json.md's `bko-holt-events` (RT10h): `Follow`
//! reads them as a dry run's are read, and stops the fake unless `start`
//! says it is a dry run that doesn't commit; RT12 writes the real
//! follower in `app/`.
```

`rescue/src/app/restore.rs:42`

```rust
use crate::demo::{self, Failure, Follow, State};
```

**Why it hurts.** The Restore screen follows bko-holt through `demo::Follow`. A newcomer who has to handle a new event looks in `app/`, finds nothing, and reads here that the real reader is somewhere else. Someone tidying the demo could change what a real restore shows, or when a stage counts as done, without knowing it. The README lists `demo.rs` only as `--demo`.

**Better.** Move `demo.rs:884-1524` as it is to `app/events.rs`, with the two limits it uses.

```rust
//! bko-holt load's events (holt-json.md, `bko-holt-events`), read line by line
//! into what a gauge shows.  `Follow` is the one reader: the Restore screen
//! (restore.rs) feeds it a real run's events file, `--demo` (demo.rs) a fake's.
//! It decides nothing about the run: restore.rs's `judge` and demo.rs's own say
//! how it ended.
//!
//! An event or field it doesn't know is skipped; a value it acts on and doesn't
//! know fails closed.

// demo.rs's header, in place of the lines quoted above:
//! The events are read by the app's own reader (app/events.rs).  The page stops
//! the fake unless `start` says it is a dry run that doesn't commit.

// app/restore.rs
use super::events::{self, Failure, Follow, State};
```

Eight uses of `demo::` in `app/` become `events::`. `demo.rs` imports `Failure`, `Follow` and `NotDry`, and `NotDry::short` becomes `pub(crate)`. The tests of `Follow` move too, because they read its private fields.

### 20. BACKOTTER.md has 73 bullets under one heading, and the map of the code comes last

- **rustic_core and rustic forks · Structure · effort M**
- Behaviour change: no
- Checked: document only; counts checked

`BACKOTTER.md:13`

```md
## What it adds

- restic's generic attributes (`generic_attributes` in a tree's nodes), which
  stock rustic drops without a word: a node's `Metadata` carries them
... about 1,800 lines, no heading
`netbsd.rs`, `openbsd.rs`, `dragonfly.rs`, `illumos.rs`, `haiku.rs`, and
`other.rs` for the rest) defines the same functions and constants, those
of `other.rs`, which does nothing; `osattrs.rs` calls them without
`cfg`s. Beside them are helper modules. Three are built only on their
systems and make system calls: `bsd_held.rs` (the four BSDs),
`freebsd_netbsd.rs` and `illumos_idmap.rs`; so does `sparse.rs` (holes,
on Unix). The others hold formats and maps, with no `unsafe`, and are
```

**Why it hurts.** This is where a newcomer to the fork is sent. Between line 13 and line 1853 there is no heading: what a backup records, the order of a restore, `--exact`, the limits of single systems and notes on old versions follow each other in no stated order. The rules for restoring, for one, are spread from line 476 to line 1795. The paragraph that says which file does what comes after all of them.

**Better.** Put the map first, then the same bullets under headings.

```md
## Where the code is

| To change | Look in `crates/core/src/` |
|---|---|
| What a backup records of a file | `backend/ignore/mapper.rs`, then `fill` in `backend/osattrs.rs` and the system's `backend/osattrs/<system>.rs` |
| What a restore plans, removes or replaces | `commands/restore/prepare.rs`; `--exact` and `--clone-from` in `commands/restore/exact.rs` |
| How contents are written | `restore_contents` in `commands/restore.rs`, `commands/restore/files_writer.rs`, `backend/local_destination.rs` |
| The order metadata goes on | `restore_metadata` and `set_metadata` in `commands/restore.rs` |
| Which failures count as errors | `restore_error_counts` and `NotRoot` in `backend/osattrs/errors.rs` |

## What it adds

### Attributes a backup records
### What a backup reads, skips and counts
### The order of a restore
### What a missing attribute means (`known_bko`)
### `restore --exact`, `--delete` and `--clone-from`
### Rules of one system
### Speed and memory
### Known limits and accepted differences
```

Move the bullets without rewording them, so that the diff shows only moves, then check each "above" and "below". `rustic/BACKOTTER.md` has the same problem from line 9 to line 479. It is our own file, so a rebase never touches it.

### 21. `boot_stage` hides 245 lines of GRUB installation in one arm of a `match`

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: compiled; no new test failures

`holt/src/load/commands.rs:11094`

```rust
// Gentoo through shim: grub-install would put an unsigned GRUB
// where the signed one is.
// Solus (docs/design/solus.md, decision 4): clr-boot-manager's
// shim (bootloaderx64.efi), MokManager, systemd-boot (as
// grubx64.efi), every kernel and initrd it copied, and the
// ...
("systemd-boot", true) if solus => {
// ...
(_, true) if gentoo && via_shim => {
// ...
("grub", true) => {
    // Gentoo with no ESP in the dump but one in fstab (/efi,
    // say, which the boot that dumped didn't mount): /boot/efi
    // would be the wrong place, and the backup has none of the
    // ESP's files (GF1).
// ... about 240 more lines of this arm
```

**Why it hurts.** `boot_stage` has 823 lines, and its middle is one `match` on the boot loader. Most arms are a few lines, so whoever looks for systemd-boot or LILO loses sight of the `match` inside the GRUB arm. The comments have drifted as well: "Gentoo through shim" stands above the Solus arm, three arms before the one it explains, and the Proxmox comment runs into TrueNAS's. Someone who adds a boot loader works exactly here.

**Better.**

```rust
("grub", true) => self.grub_efi_install(&t, via_shim, &mut out),

/// GRUB on a UEFI machine: grub-install into this system's own directory on
/// the ESP, the fallback loader kept or renewed with it, then grub.cfg.
/// VIA_SHIM is whether the source was started through shim.
fn grub_efi_install(&mut self, t: &str, via_shim: bool, out: &mut Vec<Cmd>) {
    if let Some(p) = self.gentoo_esp_not_dumped() {
        self.problems.push(p);
    }
    // ... the rest of the arm, unchanged but for `&t` -> `t`
    self.remake_grub_cfg(t, out);
}

// back at its arm:
// Gentoo through shim: grub-install would put an unsigned GRUB where the
// signed one is.
(_, true) if gentoo && via_shim => {
```

`t.clone()` in grub-install's arguments becomes `t.to_string()`, and `mageia` and `pclinuxos` are read again inside. The arm for NixOS and Guix on BIOS, about 75 lines, can move the same way.

### 22. `luks()` does seven jobs in 588 lines

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: `make_temp_key` compiled in both places; the split is a sketch

`holt/src/load/commands.rs:4921`

```rust
(None, Some(k)) => {
    let tmp = format!(
        "{RUN_DIR}/keys/{}",
        temp_key_name(&open_as).unwrap_or_default()
    );
    out.push(Cmd::new(&[
        "mkdir",
        "-p",
        "-m",
        "700",
        &format!("{RUN_DIR}/keys"),
    ]));
    out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={tmp}"), "bs=64", "count=1", "status=none"]).why(format!(
        "{open_as} unlocks with the key file {k} on the restored system; until that's restored, a temporary key"
    )));
    Some(tmp)
}
```

**Why it hurts.** One function refuses containers it can't make, builds the `cryptsetup luksFormat` arguments, decides what will unlock the container, makes a temporary key, picks keyslots, adds a passphrase and opens the result. It has no doc comment. Names such as `c` (the header's content), `a` and `o` (the arguments of two commands) and `vk` have to be remembered over hundreds of lines. The block above appears twice in a row and differs only in its reason. Someone who adds a way to unlock has to read all of it.

**Better.** Lift out the copied block first, then split along the seven jobs.

```rust
/// The steps that make a random key for the container opened as OPEN_AS, in
/// `RUN_DIR/keys`; its path.  The boot stage puts the restored key file in its
/// place, so WHY says what the container is waiting for.
fn make_temp_key(open_as: &str, why: String, out: &mut Vec<Cmd>) -> String {
    let dir = format!("{RUN_DIR}/keys");
    let path = format!("{dir}/{}", temp_key_name(open_as).unwrap_or_default());
    out.push(Cmd::new(&["mkdir", "-p", "-m", "700", &dir]));
    out.push(
        Cmd::new(&["dd", "if=/dev/urandom", &format!("of={path}"), "bs=64", "count=1", "status=none"])
            .why(why),
    );
    path
}

/// Makes and opens the LUKS container the dump calls V: its header anew with
/// the source's parameters, or the kept header written back.
fn luks(&mut self, v: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
    // None: refused (the problem is pushed), or a kept header written back.
    let Some(ct) = self.luks_container(v, outs, out) else { return };
    let Some(mut format_args) = self.luks_format_args(&ct, out) else { return };
    let unlock = self.luks_unlock(&ct);        // tab key, group, GRUB, hook
    self.ask_luks_key(&ct, &unlock);           // notes, KeyAsk, --json problems
    let key = self.luks_first_key(&ct, &unlock, out);
    let slots = self.luks_keyslots(&ct, &unlock, key.is_some());
    self.luks_make(&ct, &mut format_args, key.as_deref(), &slots, out);
    self.luks_open(&ct, key.as_deref(), out);
}
```

Keep the order in which steps, notes and problems are pushed: the plan prints them in that order. `restored_key_files` (`commands.rs:11782`) works out the same unlock decision again for the boot stage and could share `unlock`.

### 23. `build_with` is one 811-line function that every new system is threaded through

- **bko-holt · Complexity · effort L**
- Behaviour change: no, if the order of reads, warnings and JSON keys stays
- Checked: `dmcrypt_json` compiled; `OwnTrees` is a sketch

`holt/src/report.rs:3727`

```rust
let boot = crate::abroot::add_to_boot(boot, abroot.as_ref());
let boot = crate::steamos::add_to_boot(boot, steamos.as_ref());
let boot = crate::truenas::add_to_boot(boot, truenas.as_ref());
let boot = crate::transactional::add_to_boot(boot, transactional);
let boot = crate::snapcore::add_to_boot(boot, snapcore.as_ref());
let boot = crate::tinyhat::add_to_boot(boot, tinyhat.as_ref());
let boot = crate::puppy::add_to_boot(boot, puppy.as_ref());
let boot = crate::zimaos::add_to_boot(boot, zimaos.as_ref());
let boot = crate::easyos::add_to_boot(boot, easyos.as_ref());
let boot = crate::qubes::add_to_boot(boot, crate::qubes::xen_json(sys));
let boot = crate::sysupdate::add_to_boot(boot, sysupdate.as_ref());
let boot = crate::deepin::add_to_boot(boot, deepin.as_ref());
```

**Why it hurts.** The function opens the devices, builds the storage sections, chooses what to back up, runs a block for each special system and assembles the boot section, all through shared variables such as `sources`, `disks` and `dm`. Someone who adds a system has three places to find here (read it, replace `sources`, add it to `boot`) and a fourth in `lib.rs:196`. Nothing points to the fourth. If the `refusal` line there is forgotten, `bko-holt dump` writes the refusal into the JSON and still succeeds. The file has had 101 commits since October, so this comes up often.

**Better.** Lift out the pieces that stand alone, and give the systems with a tree of their own one place.

```rust
/// The systems whose backup tree is their own partitions instead of the
/// mounts'.  At most one is Some on a real machine.
struct OwnTrees {
    steamos: Option<crate::steamos::Dump>,
    snapcore: Option<crate::snapcore::Dump>,
    // ... tinyhat, puppy, zimaos, easyos
}

/// OpenRC's dmcrypt: its entries resolved as crypttab's are, each key file's
/// presence, and what wasn't a plain setting.  None when the file has nothing
/// but comments (the package's stock file).
fn dmcrypt_json(sys: &Sys, ctx: &Ctx<'_>) -> Option<Value> {
    // ... lines 3509-3541 as they are
}

// build_with then reads as its steps:
let mut sections = device_sections(sys, &ctx, os, ...);      // disks, md, dm, lvm, loops
let (mut sources, mounts) = generic_sources(sys, &ctx, ...); // fstab, mounts, boot environments
let own = OwnTrees::read(sys, os, &sections, &mountinfo, &mut sources);
let dmcrypt = dmcrypt_json(sys, &ctx);
let boot = own.add_to_boot(boot_section(sys, &ctx, ...));
```

`OwnTrees::read` takes over `report.rs:3237-3342` in the same order, because each block sees the `sources` that the one before it left. Move the chain of `refusal` calls from `lib.rs` beside `OwnTrees`, so that both lists are seen together. The warning that a filesystem "is not in the backup tree" is written out seven times and can become one function.

### 24. `status::read_as` works out seven rows in one 534-line function

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: `partition_row` compiled; no new test failures

`holt/src/load/status.rs:647`

```rust
// partition: each table and partition as the source had them.
let (mut ok, mut total, mut why) = (0, 0, vec![]);
for (src, tgt) in &mapping.pairs {
    let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
        continue;
    };
// ... 34 lines
};
out.push((Stage::Partition, st, why.join("; ")));

// assemble: the device nodes and pools.
```

**Why it hurts.** This function decides what `status` prints, which stage `next` names and what each stage's read-back accepts, so it changes often. To fix the mount row one has to read past the rows for partition, assemble and format, and `ok`, `total`, `why` and `st` are declared anew for each. That the close row depends on the partition and assemble rows is easy to miss, because it looks them up again in `out`.

**Better.** One function per row. The seams are the present comments, at `status.rs:690`, `status.rs:756`, `status.rs:811`, `status.rs:872` and `status.rs:997`.

```rust
type Row = (Stage, State, String);

/// The partition stage's row: each table and partition as the source had them.
fn partition_row(
    layout: &Layout,
    mapping: &target::Mapping,
    system: &target::System,
    opts: &Options,
    sys: &Sys,
) -> Row {
    // ... lines 648-687 as they are
    (Stage::Partition, st, why.join("; "))
}

// read_as, after target::prepare and commands::build
let mut out = vec![partition_row(layout, &mapping, &system, opts, sys)];
let imported = imported_pools_on_targets(&mapping, &system);
out.push(assemble_row(layout, &built, &imported, opts, sys));
out.push(format_row(..));
out.push(mount_row(..));
// ... restore_row, boot_row, and close_row(&out, ..), which shows that it
// needs the rows before it
```

### 25. `fit::one_raw` fits a whole disk in 542 lines, with a rare case in the middle

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: `hybrid_mbr_moves` compiled; no new test failures

`holt/src/load/fit.rs:1798`

```rust
let mut follow: Vec<(usize, u64, u64)> = Vec::new();
let stays_below = big.start + big.sectors.min(new_sectors);
let big_end = big.start + big.sectors;
let old_total = old_size / sector;
let entries = table
    .at(&["protective_mbr", "entries"])
    .and_then(Value::as_array)
    .cloned()
    .unwrap_or_default();
for (ei, e) in entries.iter().enumerate().filter(|_| gpt) {
    let ty = s(e, "type").unwrap_or_default();
    let (Some(es), Some(en)) = (u(e, "start_lba"), u(e, "sectors")) else {
        continue;
    };
    let cant = |what: String| {
        no(why(
```

**Why it hurts.** The function reads the partitions, picks the one to resize, works out the new sizes, moves the entries of a hybrid MBR and records the edits, with about twenty variables alive at once. The hybrid MBR part alone is a hundred lines. Very few disks have one, yet everyone who changes the resizing reads through it. The names don't help: `P`, `One`, `ei`, `es` and `en` have to be learned first, and `one_raw` doesn't say that it fits one disk.

**Better.**

```rust
/// Where an entry of the hybrid MBR goes: its index, new start and length.
struct MbrMove {
    entry: usize,
    start: u64,
    sectors: u64,
}

/// (The comment at 1787-1796 goes here.)
fn hybrid_mbr_moves(
    entries: &[Value],
    disk: &str,
    big: &P,
    new_sectors: u64,
    moved: &[&P],
    old_total: u64,
    total: u64,
) -> Result<Vec<MbrMove>, Why> {
    // ... the loop, with `start` and `sectors` for `es` and `en`, and
    // `return Err(cant(..))` for `return cant(..)`
}

// one_raw
let follow = if gpt {
    match hybrid_mbr_moves(&entries, &t.disk, big, new_sectors, &moved, old_size / sector, total) {
        Ok(moves) => moves,
        Err(w) => return no(w),
    }
} else {
    Vec::new()
};
```

The next seams are reading the partitions (`fit.rs:1534-1572`, as `source_parts`) and choosing the largest (from `fit.rs:1609`). Rename `P` to `SourcePart`, `One` to `DiskFitting` and `one_raw` to `fit_disk` in the same change.

### 26. `report-bug` doesn't show that a new section must be learned before redaction is sealed

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: sketch; line ranges checked

`holt/src/bugreport.rs:1065`

```rust
let r = if a.no_redact {
    Collector::new().seal()
} else {
    c.seal()
};

// The plan and status, run against the redacted layout: what a
// developer gets from the bundle's own layout.  The plan of the
// original, mapped through the pseudonyms, must be the same.
if let (Some((path, v, text)), Some(o)) = (&layout, &run_opts) {
```

**Why it hurts.** `build` (`bugreport.rs:906`) has 323 lines. It gathers the last run, dumps, logs and attachments, seals the redactor, plans again twice, and writes the text. The most likely change is one more file or section. But the redactor replaces only names it has learned, so whatever is added after `c.seal()` can go out with a host name or serial number in the clear, and nothing at that line says so. The two objects are called `c` and `r`, which makes the turning point easy to miss.

**Better.** Let the shape say it.

```rust
pub fn build(sys: &Sys, a: &Args, now: &str) -> Bundle {
    let mut notes = Vec::new();
    let (vers, version_notes) = versions(sys);
    notes.extend(version_notes);

    // First gather everything the report will hold, and learn the names in it.
    // The dumps come before free text, so that what they hold keeps the
    // pseudonyms it gets without it.
    let mut collector = Collector::new();
    let last = last_load(sys, a, &mut collector, &mut notes);
    let own = learn_dumps(sys, &last, &mut collector, &mut notes);
    let files = gather_files(sys, a, &mut collector, &mut notes);

    // Sealed: nothing can be learned from here on.  A new section's text must
    // be learned above, or the names only it holds aren't redacted.
    let redactor = if a.no_redact { Collector::new().seal() } else { collector.seal() };

    let mut parts = vec![versions_part(vers), last_load_part(&last)];
    parts.extend(plan_parts(sys, a, &last, &redactor, &mut notes));
    parts.push(dump_part(own));
    parts.extend(files.into_parts());
    render(&parts, notes, &redactor, a.no_redact, now)
}
```

Keep the order of the learning calls and of `notes`. Until someone does the split, the comment above `redactor` is worth adding on its own.

### 27. `find_root` searches three kinds of storage and also words every refusal

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: sketch; branches compared by reading

`holt/src/source/open.rs:3310`

```rust
let mut frugal: Vec<String> = Vec::new();
let mut easyos: Vec<String> = Vec::new();
for d in plain {
    let opts = parse::clean_options(&d.fstype);
    match self.probe(
        &["mount", "-t", &d.fstype, "-o", opts, &d.name, &probe],
        &probe,
        |s| {
            (
                s.is_root(&probe) || s.is_deepin_root(&probe),
                s.is_deepin_root(&probe),
                s.puppy_dirs(&probe),
                crate::easyos::is_wkg_dir(&s.h.list(&format!("{probe}/easyos"))),
            )
        },
    )? {
        Some((false, _, dirs, wkg)) => {
            frugal.extend(
                dirs.into_iter()
                    .map(|x| format!("{}:{}", d.name, if x.is_empty() { "/" } else { &x })),
            );
            if wkg {
                easyos.push(format!("{}:/easyos", d.name));
            }
        }
        Some((true, deepin, _, _)) => cands.push((
            Root {
```

**Why it hurts.** Supporting a new distribution on the stick usually means teaching this function another kind of root, or another kind of install to refuse. Its 319 lines cover ZFS, btrfs subvolumes, plain filesystems, ABRoot's choice between two roots, three refusals and the advice for duplicate disks. Results travel through an unnamed four-part tuple, and through `cands`, whose second half is a filesystem label that only a later block explains. That the order of the refusals matters is hard to see.

**Better.**

```rust
/// A root found, and its filesystem's label (empty for ZFS), which is how
/// ABRoot's two roots are told apart.
struct RootFound {
    root: Root,
    label: String,
}

/// What the filesystems outside ZFS and btrfs hold (`plain_roots`).
#[derive(Default)]
struct PlainFound {
    roots: Vec<RootFound>,
    /// Puppy's frugal installs, "DEVICE:DIRECTORY": files, not a root.
    puppy: Vec<String>,
    /// EasyOS's working partitions, "DEVICE:/easyos": likewise.
    easyos: Vec<String>,
}

fn find_root(&mut self) -> R<Root> {
    let mut found = self.zfs_roots()?;
    let (btrfs, unlisted) = self.btrfs_roots()?;
    found.extend(btrfs);
    let plain = self.plain_roots()?;
    found.extend(plain.roots);
    if is_abroot_pair(&found) {
        return self.abroot_root(found);
    }
    if found.is_empty() {
        self.refuse_installs_without_root(&plain.puppy, &plain.easyos)?;
    }
    self.the_one_root(found, &unlisted)
}
```

Inside `plain_roots`, the tuple becomes a small struct with the fields `root`, `deepin`, `puppy_dirs` and `easyos`. `refuse_installs_without_root` keeps today's order (ZimaOS, EasyOS, Puppy) and the comment that gives the reason.

### 28. The scan for systems other than Linux keeps each disk's facts in four lists matched by position

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: sketch; reads compared by reading

`holt/src/other/load.rs:525`

```rust
let mut seen: Vec<(RawDisk, Vec<Found>, Vec<(String, String)>)> = Vec::new();
let mut tables = Vec::new();
let mut whole = Vec::new();
// What a mount's device may name inside a slice, beyond the disk's own
// partitions: FreeBSD's bsdlabel partitions (vtbd0s2a), for resolve.
let mut inner: Vec<Vec<Found>> = Vec::new();
for d in raw {
    let (table, found, labels, w, x) = match open(sys, &d) {
// ... 56 lines
    tables.push(table);
    whole.push(w);
    inner.push(x);
    seen.push((d, found, labels));
}
```

**Why it hurts.** To add one fact about a disk, a newcomer has to extend an unnamed five-part tuple, add another list, push to it in step with the others, and later index it as `[i]`. `w` and `x` mean nothing until they are pushed, nearly 60 lines further down. `freebsd.rs` and `geli.rs` spell out the same three-part tuple or give it another name, so a reader can't tell that it is one idea.

**Better.** `labelled.rs` already shows the form, with its `struct DiskSeen`.

```rust
/// A whole disk as dump and load read it, and as `resolve` takes it.
#[derive(Debug, Clone)]
pub struct ReadDisk {
    pub disk: RawDisk,
    pub table: Option<Table>,
    /// Its table's partitions.
    pub found: Vec<Found>,
    /// (partition, name): the partitions' GEOM labels (FreeBSD) or their
    /// disklabel64 names (`DragonFly`).
    pub labels: Vec<(String, String)>,
    /// What is straight on the disk, when it has no table.
    pub whole: Vec<Content>,
    /// FreeBSD's bsdlabel partitions inside a slice (vtbd0s2a): a mount may
    /// name one, though the disk's own table doesn't.  Only load reads them.
    pub inner: Vec<Found>,
}

// scan: the body of today's loop becomes read_for_load
let read: Vec<ReadDisk> = raw_disks(sys, fam)
    .into_iter()
    .map(|d| read_for_load(sys, fam, d))
    .collect();
```

`freebsd::resolve` takes `&[ReadDisk]` and looks through `found` and then `inner`, so the second copy, `rseen`, goes away. The tuple stands in seven places in `load.rs`, `freebsd.rs` and `geli.rs`.

### 29. `review_screen` plans, filters, builds rows, words them and handles the answers in 227 lines

- **bko-rescue · Complexity · effort M**
- Behaviour change: no
- Checked: compiled; all 492 tests pass

`rescue/src/app/review.rs:633`

```rust
let mut rows = Vec::new();
let mut seen: Vec<String> = Vec::new();
let mut unshown: Vec<String> = Vec::new();
let mut by_size: Option<String> = None;
let mut shown: Vec<plan::Disk> = Vec::new();
for pair in &p.disks {
    let Some(t) = &pair.target else { continue };
    if seen.contains(&t.node) || !(go_on || again || t.will_erase || !t.writes.is_empty()) {
        continue;
    }
    seen.push(t.node.clone());
    // A disk the run writes that can't be shown can't be
    // confirmed: Restore is blocked, never passed over.
    let Some(c) = p.candidate(&t.node) else {
        unshown.push(Clean::line(&t.node, NODE_MAX).as_str().to_string());
        continue;
    };
```

**Why it hurts.** This is the last screen before disks are erased, and the rule for which disks must be confirmed sits in the middle of text building for two display modes. Whoever changes a sentence reads past the erase rule, and whoever changes the rule has to find it among about fifteen variables. The rows depend only on the plan and on the answer from Resume, so they can be a plain function that a test calls without driving the screen.

**Better.**

```rust
/// The disks Review shows, each to be confirmed.
#[derive(Default)]
struct ReviewRows {
    rows: Vec<SerialRow>,
    /// The disk each row confirms, in the rows' order.
    shown: Vec<plan::Disk>,
    /// Plain mode's line for each row.
    plain: Vec<String>,
    /// Disks the run writes that the plan doesn't describe.  They can't be
    /// confirmed, so any of them blocks Restore.
    unshown: Vec<String>,
    /// What to type for the first disk with no serial of its own.
    by_size: Option<String>,
}

/// A row for every target the run writes, in the old disks' order.
fn review_rows(p: &Plan, go_on: bool, again: bool) -> ReviewRows {
    // ... the loop above, pushing to the struct's fields
}

// review_screen, after the plan
let problems = blocking_problems(&p, again && open, opens);
let mut r = review_rows(&p, go_on, again);
let shown = std::mem::take(&mut r.shown);
let mut d = self.review_dialog(&p, r, problems.first(), go_on, advanced, ui.full_screen());
// ... the loop over the answers, as it is
```

The answer loop stays where it is: as a function of its own it would need eleven parameters. The comment at `review.rs:595-604` moves onto `blocking_problems`.

### 30. `review_problem` uses `Go::Swap(Step::Review)` as a hidden signal and picks its question three times

- **bko-rescue · Complexity · effort M**
- Behaviour change: no
- Checked: compiled; all 492 tests pass

`rescue/src/app/review.rs:936`

```rust
let fixes = match x.code.as_str() {
    "lv_unread" if lv.is_some() => vec![(s::BTN_ACCEPT_EMPTY.to_string(), Go::Swap(Step::Review))],
    "only_copy" if fs.is_some() => vec![(s::BTN_ERASE_ONLY_COPY.to_string(), Go::Swap(Step::Review))],
// ...
let go = self.problem(ui, p);
if let (Go::Swap(Step::Review), Some(dev)) = (&go, &luks) {
    return self.luks_defaults_question(ui, dev);
}
match (go, lv, out, fs) {
    (Go::Swap(Step::Review), Some(lv), _, _) => {
        let text = s::accept_empty(Clean::line(&lv, cap::LINE).as_str());
        self.accept_empty(ui, lv, s::ACCEPT_EMPTY_TITLE, &text, s::BTN_LEAVE_EMPTY)
    }
```

**Why it hurts.** Everywhere else, `Go::Swap(step)` means "show this step instead". Here it means "the user pressed the button, now ask the question", and nothing says so. Which question comes next is held in four separate `Option`s (`lv`, `out`, `fs`, `luks`). They are examined once for the button, again for the advice and again for the question. Someone who adds a problem has to extend all three in step. Miss one, and the screen shows a button that does nothing, or the wrong advice about erasing data.

**Better.** Decide once what a yes would allow, and take button, advice and question from that.

```rust
/// What a yes on Review's help screen lets the restore do, for the plan
/// problems that have such a yes.
enum Consent {
    /// The LV comes back empty (`--accept-empty VG/LV`).
    EmptyLv(String),
    /// The device comes back empty, or is erased (`--accept-empty DEV`).
    EmptyDev(String),
    /// The LUKS2 volume gets cryptsetup's defaults.
    LuksDefaults(String),
    /// The old disks get no target (`--leave-out-disk`).
    LeaveOut(Vec<String>),
}

/// The help screen's yes button: review_problem takes it and asks the
/// consent's question.  It never reaches `App::steps`.
const ASK_CONSENT: Go = Go::Swap(Step::Review);

// review_problem, after the bystander case
let consent = self.consent_for(x);                         // None: no such yes
let words = consent.as_ref().map(|c| c.words(&x.code));    // the button, the advice
// ... `fixes` and `todo` from WORDS, else as today
let go = self.problem(ui, p);
match consent {
    Some(c) if go == ASK_CONSENT => self.ask_consent(ui, x, c),
    _ => go,
}
```

`consent_for`, `words` and `ask_consent` are each one `match`. The comments at `review.rs:914-928` move onto the variants.

### 31. Setup is one 735-line function whose step numbers run out of order

- **bko-backup · Complexity · effort L**
- Behaviour change: no
- Checked: `choose_install_id` compiled; all tests pass but three that need Linux

`backup/src/setup/mod.rs:801`

```rust
// The install ID: the earlier one, unless --new-id; that of the
// repository an earlier setup made and didn't finish; else one made
// now (a local store's `root-<uuid>` folder may yet be adopted).
let made = prev
    .made
    .as_ref()
    .filter(|m| o.new_id || prev.id.as_ref().is_none_or(|p| *p == m.install_id));
let mut install_id = match (&prev.id, o.new_id, made) {
    (p, _, Some(m)) if p.as_ref() != Some(&m.install_id) => {
        rep.note(format!(
            "install ID {}: that of the repository ({}) an earlier setup made and didn't finish",
            m.install_id, m.repository_id
        ));
        m.install_id.clone()
    }
// ... three more arms
// 4 (asked first). The target.
```

**Why it hurts.** Whoever adds or moves a question works here. The comments number the steps 1, 2, 4, 3, 2, 4, 5, 6, 7, 8, 9, 8, 5, 8, 10, 11, 2. These are the design document's numbers, not the order of the code, and nothing says so. About a dozen variables change several hundred lines after they are made. The most important rule, that nothing is made before every question is answered, can't be seen from the code's shape.

**Better.** One function per phase, and a comment that explains the numbers.

```rust
/// Setup, in the order things happen.  The numbers are those of bko-backup.md's
/// "Setup", which groups by subject: every question comes before anything is
/// made, so the target (4) is asked before the disks (3), and the bundle (2)
/// goes in place last.
fn steps(h: &mut dyn SetupHost, o: Options, ask: &mut dyn Ask, rep: &mut Report, started: &mut bool) -> Result<Done, Stop> {
    let machine = look_at_machine(h, ask, rep, started)?;                              // 1, 2 (found and checked)
    let made = machine.prev.made_for(o.new_id);
    let id = choose_install_id(&machine.prev, o.new_id, made, rep)?;
    let target = choose_target(&machine, &id, ask, rep)?;                              // 4 (asked)
    let recorded = choose_recorded(h, &machine, &target, ask, rep)?;                   // 3
    let staged = stage_bundle(h, &machine)?;                                           // 2 (beside the installed one)
    let reached = reach_target(h, &machine, &target, id, rep)?;                        // 4 (mounted, opened)
    let judged = judge_repository(h, &machine, &staged, reached, ask, rep)?;           // 5 (existing)
    let answers = ask_the_rest(&machine, &judged, ask, rep)?;                          // 6-9, the words shown
    let repository = make_repository(h, &machine, &staged, judged, &answers, ask, rep)?; // 5 (new), 8
    let hooks = choose_hooks(h, &machine, &recorded, &answers, ask, rep)?;             // 10
    write_state(h, &machine, staged, &repository, &recorded, answers, hooks, rep)?;    // 2, 11
    schedule_runs(h, &machine, &repository, ask, rep)                                  // 11
}
```

Each phase hands the next a small private struct. Start with `choose_install_id`, the lines quoted above: it has no ties to the rest, and as `if let` and `match` without tuples it is easier to follow. The comment that explains the numbers is worth adding today.

### 32. The function that gives a run's order also spells out some of its steps

- **bko-backup · Complexity · effort M**
- Behaviour change: no
- Checked: `forget_step` and `follow_id` compiled; all tests pass but three that need Linux

`backup/src/run/mod.rs:1116`

```rust
// The snapshot's ID now (step 14's tag on it, and off, saved it anew):
// as C's tracking left it; listed again, even after a signal, only when
// a tag change on it failed part-way.
if c.is_want {
    if c.unsure {
        if let Some(first) = rep.first_id.clone() {
            match opened.r.snapshots_after_stop() {
                Ok(snaps) => {
                    if let Some(s) = crate::rustic::parse::renamed(&snaps, &first) {
                        rep.id = Some(s.id.clone());
                    }
                }
                Err(e) => rep.note(format!(
                    "the snapshot's ID after step 14's tag change isn't known ({e}): it was first saved as {first}"
                )),
            }
        }
    } else if let Some(id) = c.id.clone() {
        rep.id = Some(id);
    }
}
let stepped = stepped?;
```

**Why it hurts.** A newcomer comes to `steps` (`run/mod.rs:803`, 378 lines) to learn the order of a run. Some steps are one call, others are written out in place, so the order is lost among message texts. `let stepped = stepped?;` shows the danger: step 14's error must be held back until the snapshot's new ID is recorded, and that rule has to be spotted in the middle of a long function.

**Better.** Give step 14 a function whose comment states the rule.

```rust
/// Step 14, and what it did said.  The run's own snapshot is tagged around the
/// prune, and each tag change saves it under a new ID: REP has that ID before
/// any error of the step is returned, so the result names a snapshot that is
/// there.
fn forget_step(h: &mut dyn Host, st: &State, opened: &Opened, host: &str, rep: &mut Report) -> Result<(), Stop> {
    let now = h.now();
    let mut own = owed::Tracked { want: rep.first_id.clone(), ..Default::default() };
    let stepped = forget::step(/* as now */);
    follow_id(&opened.r, &own, rep);
    let done = stepped?;
    // ... the notes of 1138-1161, as they are
    Ok(())
}

/// REP's snapshot ID as step 14's tag changes left it (OWN).  Listed again,
/// even after a signal, only when a tag change failed part-way.
fn follow_id(r: &Rustic, own: &owed::Tracked, rep: &mut Report) {
    // ... the block quoted above, with early returns
}

// the end of steps
record_pass(&st, &opened, &saved, rep)?;                             // 12
// 13, damage, ends the run where it is found (`owed::mark_damaged`).
stopped(h)?;
forget_step(h, &st, &opened, &host, rep)?;                           // 14
stopped(h)?;
```

Then a private struct for what steps 3 and 4 read (layout, headers, plan) takes `backup_step` from 11 parameters to about six.

### 33. The btrfs planner ends one file system's decision in nine places with `out.push(live(..)); continue;`

- **bko-backup · Complexity · effort S**
- Behaviour change: no
- Checked: compiled; the nine btrfs tests pass

`backup/src/snap/btrfs.rs:316`

```rust
for (uuid, es) in groups {
    let Some(fs) = fss.iter().find(|f| f.uuid == uuid) else {
        continue;
// ...
    if !loose.is_empty() {
        out.push(live(format!(
            "the dump doesn't say which subvolume {} is: it could be the top level, where the run's snapshot folder would be made while it is read live",
            loose.join(", ")
        )));
        continue;
    }
    let f = facts.get(&uuid).cloned().unwrap_or_default();
    if let Some(why) = &f.held {
        out.push(live(why.clone()));
        continue;
    }
```

**Why it hurts.** `plan` (`btrfs.rs:246`) has 294 lines, most of them the body of this loop. The rules are "the first one that forbids a snapshot decides", but the reader has to work that out from nine pairs of `push` and `continue`. A new rule that forgets its `continue` gives a file system two decisions.

**Better.** One function that returns the decision.

```rust
/// What the run does with one btrfs of the tree: ES are its entries with their
/// subvolume's ID and path, LOOSE those whose subvolume the dump doesn't say.
/// The rules of the Consistency model's btrfs, in order: the first that forbids
/// a snapshot decides, and says why.
fn plan_one(fs: &Fs, es: &[(&Entry, u64, String)], loose: &[String], /* ... */) -> Decision {
    // ...
    if !loose.is_empty() {
        return live(format!("the dump doesn't say which subvolume {} is: ...", loose.join(", ")));
    }
    if let Some(why) = &f.held {
        return live(why.clone());
    }
    // ... the other rules
}

// plan
let f = facts.get(&uuid).cloned().unwrap_or_default();
out.push(plan_one(fs, &es, &loose, entries, &devs, &f, swaps, pct));
```

That leaves 89 lines in `plan` and 209 in `plan_one`.

### 34. `restore_contents` repeats its give-up loop five times

- **rustic_core fork · Complexity · effort M**
- Behaviour change: no
- Checked: written out in full and compiled; no new test failures, the restore of damaged packs included

`crates/core/src/commands/restore.rs:1587`

```rust
    Err(err) => {
        let err = format!("pack {pack_id} not read: {err}");
        for (file_idx, _) in name_dests {
            writer.skip(file_idx, &err);
            p.inc(size);
        }
        continue;
    }
// ...
Err(err) => {
    let err = format!(
        "blob {id} from pack {pack_id} not decrypted: {err}"
    );
    for (file_idx, _) in name_dests {
        writer.skip(file_idx, &err);
        p.inc(size);
    }
    continue;
}
```

**Why it hurts.** One closure reads from an existing file, from a pack in one go, or blob by blob; then it decrypts, checks the hash and starts the writes. The third way is signalled by `one_by_one` together with an empty `read_data`, which a reader must carry across 60 lines. Each way of failing must call `writer.skip` and `p.inc` for every file. A new one that forgets either leaves a file open or the progress bar short.

**Better.** A type for where the blobs come from, and one function that gives a blob or the reason there is none.

```rust
// commands/restore/pack_reader.rs, a file of ours
/// Where the blobs of one pack part come from.
pub(super) enum PackSource {
    /// The one blob, decrypted, from the existing file `file_idx` at `at`.
    Matched { file_idx: usize, at: u64, data: Bytes },
    /// The pack's bytes from `offset`, encrypted.
    Part { offset: u32, data: Bytes },
    /// Reading the part failed: each blob is read alone.
    BlobByBlob,
}

/// The contents of the blob `id` at `bl`, checked against its id, or why the
/// files that were to get it go without.
pub(super) fn blob(&self, source: &PackSource, pack_id: &PackId, bl: &BlobLocation, id: &DataId) -> Result<Bytes, String>

// restore_contents, the reader task
let skip = |bl: &BlobLocation, name_dests: &[(usize, u64)], err: &str| {
    for (file_idx, _) in name_dests {
        writer.skip(*file_idx, &err);
        p.inc(bl.data_length().into());
    }
};
for (bl, (id, name_dests)) in blobs {
    match reader.blob(&source, &pack_id, &bl, &id) {
        Ok(data) => spawn_writes(s1, &bl, name_dests, &data),
        Err(err) => skip(&bl, &name_dests, &err),
    }
}
```

`PackReader` holds the backend, the destination and the count of packs that couldn't be read. Its `open` takes over the lines before the loop and `read_pack_part`; the three unit tests that call that function move with it.

**The cost in a rebase.** The closure is upstream's, but 195 of the function's 298 lines are already ours, so a rebase conflicts here anyway. In a file of our own, most of them would stop doing so. Upstream's "TODO: error handling!" still stands above code that now handles the errors; drop it.

### 35. Safety checks are named `d3`, `d5` and `d9_mount` after decision numbers

- **bko-holt · Naming · effort S**
- Behaviour change: no
- Checked: all three renamed, compiled; no new test failures

`holt/src/source/open.rs:1010`

```rust
    self.btrfs_layer()?;
    self.array_tables()?;
    self.d3()
}
// ...
/// D5: a volume with no keyslot a passphrase or key file opens.
/// INSTALLED: a name DEV has on the installed system too.
fn d5(&mut self, dev: &str, fsver: &str, installed: &str) -> R<()> {
```

**Why it hurts.** `self.d3()` is the last line of `open_layers`, and nothing says that it stops the run when a journal needs replaying. The comment on `d5` names one refusal, but the function also refuses LUKS2 metadata it can't read, an interrupted re-encryption and dm-integrity. The numbers don't identify anything either: 22 design documents number their decisions from D1, and D9 stands for six different ones. The module `d9.rs` follows one of them, `d9_mount` another, and three messages show users a bare "(D9)".

**Better.**

```rust
/// Refuses a LUKS volume `source open` can't open read-only with a typed
/// passphrase or a key file: one whose LUKS2 metadata can't be read, one whose
/// re-encryption was interrupted, one with integrity, and one with no keyslot
/// such a key opens (only a TPM2's, FIDO2's or clevis's: decision D5 in
/// docs/design/stick-stacks.md).  Runs before DEV's own key is asked for.
/// INSTALLED: a name DEV has on the installed system too.
fn refuse_unopenable_luks(&mut self, dev: &str, fsver: &str, installed: &str) -> R<()> {

/// Refuses an ext3/4 journal or an XFS log that needs replaying: a mount
/// without the replay would read stale files, and one with it would write to
/// the disk (decision D3 in docs/design/stick-stacks.md).
fn refuse_dirty_logs(&mut self) -> R<()> {

// source/extra.rs, was d9_mount
fn mount_and_list_extra(
```

There are five calls to change. When a comment cites a decision, name its document too. The bare numbers in eight user messages (`source/open.rs:1304` and `extra.rs:494`, for example) are a separate change, because it alters text that users see.

## When you are next in the file

### 36. Decisions depend on the wording of messages

- **bko-holt, bko-backup · Error handling · effort S**
- Behaviour change: no
- Checked: both compiled; no new test failures

**bko-holt matches its own text.** `status` drops one problem by a phrase in it, and two functions in two files ask whether a row begins with "not made: ".

`holt/src/load/status.rs:1143`

```rust
problems.retain(|p| !p.contains("isn't blank"));
```

`holt/src/load/exec.rs:1159`

```rust
fn closed_before_made(state: State, why: &str, format: State, copy_began: bool) -> bool {
    state == State::NotDone
        && why.starts_with("not made: ")
        && matches!(format, State::NotDone | State::Partly)
        && !copy_began
}
```

**Why it hurts.** Someone who rewords the message in `target.rs` has no sign that `status` filters on it. The other phrase decides which stage `next` names and whether close counts as failed. The problem already carries a code made for this.

```rust
// status.rs
// A target with something on it is what status expects to find once a stage has
// run: the rows say what is there.
problems.retain(|p| p.code != ProblemCode::NotBlank);

/// How close's row begins when nothing of load's is open but not everything was
/// made.  `closed_after_a_stop_in_making` and exec.rs's `closed_before_made`
/// tell the row by it.
pub(super) const NOT_MADE: &str = "not made: ";
```

**bko-backup matches rustic-bko's text, in four files outside its parser.**

`backup/src/run/check.rs:115`

```rust
fn only_missing_blobs(c: &crate::rustic::Checked) -> bool {
    c.findings.packs.iter().all(|p| !p.kind.is_damage())
        && c.findings
            .errors
            .iter()
            .all(|e| e.contains("is missing in index") || e.contains("check found errors"))
}
```

**Why it hurts.** A new rustic release can reword these messages. Whoever moves the fork looks in `rustic/parse.rs`, where the wording is said to live, and misses the other places. The unit tests feed them the old text, so nothing fails, and a repair would take harmless missing blobs for a reason to stop.

```rust
// rustic/parse.rs
/// A blob a snapshot needs that the index hasn't, in `check`'s and `prune`'s words.
pub(super) const BLOB_MISSING: &str = "is missing in index";
/// `check`'s closing line when it found any error.
pub(super) const FOUND_ERRORS: &str = "check found errors";

impl Findings {
    /// The errors besides missing blobs and `check`'s closing line.
    pub fn other_errors(&self) -> impl Iterator<Item = &String> {
        self.errors
            .iter()
            .filter(|e| !e.contains(BLOB_MISSING) && !e.contains(FOUND_ERRORS))
    }
}

// run/check.rs
fn only_missing_blobs(c: &crate::rustic::Checked) -> bool {
    c.findings.packs.iter().all(|p| !p.kind.is_damage())
        && c.findings.other_errors().next().is_none()
}
```

Give `Failed` the same kind of method for "a blob is missing" and "a tree is no longer in the index", used at `forget.rs:975` and `run/mod.rs:762`. Leave `rustic/mod.rs:740` alone: it looks for "check found errors!", with the exclamation mark.

### 37. A restore that is still running is passed over in silence when it can't be followed

- **bko-rescue · Error handling · effort S**
- Behaviour change: one new notice, only when the events file can't be opened
- Checked: compiled; all 492 tests pass

`rescue/src/app/restore.rs:1850`

```rust
let job = match self.sys.attach(&events, &stderr) {
    Ok(j) => j,
    Err(_) => return None,
};
```

**Why it hurts.** The user has just been told that a restore is still running, and pressed "Follow it". To the caller, `None` means "no earlier run", so the program goes on to "Which machine is this?" as if nothing were running. The error text is dropped, and no comment says that this is meant.

**Better.**

```rust
Err(e) => {
    // The load goes on by itself; only following it failed.  Say so before
    // the first screen, which would otherwise look as if nothing were running.
    let text = s::earlier_not_followed(Clean::line(&e, cap::LOG_LINE).as_str());
    let m = Message::new(Chrome::ours(s::SCR_RESTORE, s::EARLIER_TITLE).first(), Clean::text(&text, cap::PROBLEM));
    return match ui.message(&m) {
        Answer::Ok(()) | Answer::Back | Answer::Button(_) => None,
        a => Some(Go::of(a)),
    };
}

// strings.rs
pub fn earlier_not_followed(why: &str) -> String {
    format!("The restore goes on by itself, but it can't be shown here: {why}.\n\nDon't start another one until it has ended.")
}
```

`restore.rs:893-910`, which writes the file this depends on, also drops its errors. A comment that says why is enough there.

### 38. A run that can't read the last checked `system.json` goes on without a word

- **bko-backup · Error handling · effort S**
- Behaviour change: one new note in the run's result
- Checked: compiled together with [entry 9](#9-the-search-that-decides-whose-repository-this-is-exists-twice-and-the-copies-end-differently); all tests pass but three that need Linux

`backup/src/run/mod.rs:1848`

```rust
let checked_doc = match &checked {
    Some(c) if Some(&c.id) == o.newest_doc_of.as_ref() => o.newest_doc.clone(),
    Some(c) => match o.r.dump(
        &c.id,
        SYSTEM_JSON_AT,
        bko_holt::snaplayout::SNAPSHOT_SYSTEM_MAX,
    ) {
        Ok(Dumped::Bytes(b)) => String::from_utf8(b)
            .ok()
            .and_then(|t| bko_holt::json::parse(&t).ok()),
        _ => None,
    },
    None => None,
};
```

**Why it hurts.** Two values that the new backup carries on come from this file: the highest `sequence`, and `layouts_since`, the time from which the backups hold their own layout. `_ => None` treats a failed read like a snapshot without the file. Elsewhere in this file the same failure stops the run (`run/mod.rs:720`), so a reader assumes the same here.

**Better.** Go on, but say it. The state file usually holds both values too, so this isn't worth losing a backup over.

```rust
Some(c) => {
    let read = match newest::read_system(&o.r, &c.id) {
        Ok(newest::SystemRead::Found(NewestSystem::Doc(_, doc))) => doc,
        Ok(newest::SystemRead::Found(_)) => Err("it isn't there".to_string()),
        Ok(newest::SystemRead::TreeLost) => Err("its tree is no longer in the index".to_string()),
        Err(e) => Err(e.to_string()),
    };
    read.map_err(|e| {
        rep.note(format!(
            "the system.json of {}, the newest checked snapshot, can't be read ({e}): this backup's sequence and layouts_since are taken without it",
            c.id
        ));
    })
    .ok()
}
```

`run/mod.rs:1635`, the check for two machines sharing one repository, skips a snapshot it can't read in the same way.

### 39. Two of setup's mistakes get the wrong answer

- **bko-backup · Error handling · effort S**
- Behaviour change: yes: one more note; an empty password is asked again
- Checked: both compiled; all tests pass but three that need Linux

**a. The recovery key is added, but a failure to record that is dropped.**

`backup/src/setup/mod.rs:1271`

```rust
if made_new {
    // Setup again knows the key is there.
    let mark = Made {
        install_id: install_id.clone(),
        repository_id: cfg_id.clone(),
        recovery_key: true,
    };
    let _ =
        state::write_file(&paths.state, state::SETUP_MADE, made_json(&mark).as_bytes());
}
```

**Why it hurts.** The comment says that the next setup depends on this file, and the next line ignores whether it was written. If setup then stops early, the next one believes there is no recovery key and may tell the user that only the password opens the repository.

```rust
// No reason to stop: the key is added, and config.json says so once this
// setup ends.
if let Err(e) = state::write_file(&paths.state, state::SETUP_MADE, made_json(&mark).as_bytes()) {
    rep.note(format!(
        "the recovery key was added, but that couldn't be recorded ({e}): should this setup stop before its end, setup again won't know of it; the words open the repository all the same"
    ));
}
```

**b. Enter on an empty line asks again at two password prompts and ends setup at two others.**

`backup/src/setup/ask.rs:697`

```rust
let a = match self.secret("Password: ") {
    Ok(p) => p,
    Err(e) if e.code == "bad_password" => {
        self.show(&e.text);
        continue;
    }
    Err(e) => return Err(e),
};
let b = self.secret("The same again: ")?;
```

**Why it hurts.** `secret` returns an error for an empty line, and each caller has to know to compare its code with the string `"bad_password"`. Two do; "The same again:" and the prompt for an existing repository's password don't. Nothing says whether that is meant, and the next prompt may copy either pattern.

```rust
/// `secret`, asked again until it is a password the tool can use (an empty
/// line isn't: said).
fn secret_usable(&mut self, prompt: &str) -> Result<Pw, Stop> {
    loop {
        match self.secret(prompt) {
            Err(e) if e.code == BAD_PASSWORD => self.show(&e.text),
            r => return r,
        }
    }
}
```

All four prompts then call `secret_usable`. `BAD_PASSWORD` is a new constant for the code, used where `secret` makes it too.

### 40. `format()` decides twice which filesystems it can make

- **bko-holt · Structure · effort S**
- Behaviour change: no
- Checked: compiled; no new test failures

`holt/src/load/commands.rs:7452`

```rust
// Record only targets that format() actually formats (including
// supported bcachefs, and excluding unformatted non-Linux swap or
// unsupported bcachefs/jfs configurations).
let non_linux_swap = ty == "swap" && self.fam.is_some_and(|f| !f.on_linux());
let bad_fs = (ty == "bcachefs"
    && (c.get("encrypted").and_then(Value::as_bool) == Some(true)
        || num(&c, "nr_devices").unwrap_or(1) != 1))
    || (ty == "jfs" && c.get("external_log").and_then(Value::as_bool) == Some(true));
if !imaged
    && !non_linux_swap
    && !bad_fs
    && matches!(
        ty.as_str(),
        "ext2"
            | "ext3"
            | "ext4"
// ... 9 more types; and about 140 lines further down, in the match that formats:
    "bcachefs" => {
        if c.get("encrypted").and_then(Value::as_bool) == Some(true) {
            self.coded(
                Problem::new(
                    ProblemCode::Unsupported,
```

**Why it hurts.** The list `self.filesystems` is filled here, ahead of the `match` that does the formatting, and the arms of the `match` test the same conditions again. Someone who adds a filesystem, or a new refusal, can write a correct arm and never learn that this list needs the change too.

**Better.** Decide once, with the reason.

```rust
/// Why `format` can't make SRC's filesystem (content C, of type TY) again:
/// None when it can, or when TY's own arm there says so.
fn mkfs_refusal(src: &str, ty: &str, c: &Value) -> Option<Problem> {
    let set = |k: &str| c.get(k).and_then(Value::as_bool) == Some(true);
    let (text, what) = match ty {
        "bcachefs" if set("encrypted") => (
            format!("{src}: encrypted bcachefs isn't one bko-holt load can make"),
            "bcachefs_encrypted",
        ),
        // ... no devices, more than one device, and JFS with an external log
        _ => return None,
    };
    Some(Problem::new(ProblemCode::Unsupported, text).with("what", what))
}

// format()
if let Some(p) = mkfs_refusal(&src, &ty, &c) {
    self.coded(p);
    continue;
}
```

`bad_fs` and the refusals inside the two arms go away. Put the list below the check for unnamed features (`commands.rs:7483`), so that the problems keep their order.

### 41. EasyOS's plan promises to check whatever the boot stage would refuse, but leaves out two checks

- **bko-holt · Structure · effort M**
- Behaviour change: the EasyOS plan gains two problems, for dumps the boot stage refuses anyway
- Checked: compiled, with EasyOS using it

`holt/src/load/easyos.rs:586`

```rust
/// The boot areas' problems: what `bko-holt boot-areas` would refuse,
/// said at plan time (Limine's stage 1 in the MBR, its stage 2 in the
/// gap after it, up to the FAT at sector 2048).
fn easyos_area_problems(&mut self, e: &Value) {
```

**Why it hurts.** Tiny Hat's copy of this function also checks the 440-byte limit of the boot code and whether the gap reaches the first partition (`load/tinyhat.rs:353-386`). This one checks neither, so with a bad dump the refusal comes in the boot stage, after the disks are written. A reader who trusts the comment won't look further. The code that does the writing for all three systems is in `snapcore.rs`, where nobody working on EasyOS would look.

**Better.** One check in `load/bootareas.rs`, beside the code that writes.

```rust
pub(crate) enum Area {
    /// The MBR's first 440 bytes; the disk id and the table follow them.
    MbrCode,
    /// Sector 1 up to the first partition, at this sector.
    Gap { first_partition: u64 },
}

/// What `bko-holt boot-areas` would refuse of one area's bytes, said at plan
/// time, before any disk is written.
pub(crate) fn boot_area_problem(&mut self, os: &str, area: &Area, what: &str, b64: Option<&Value>, sha256: Option<&Value>) {
    // ... not base64; not what its SHA-256 says; then
    match area {
        Area::MbrCode if bytes.len() > 440 => { /* the problem */ }
        Area::Gap { first_partition: p1 } if 512 + bytes.len() as u64 > p1 * 512 => { /* the problem */ }
        _ => {}
    }
}
```

The step that runs `boot-areas` is built three times as well. Ubuntu Core's step says `snapcore-boot-areas`, so a shared method needs the subcommand's name and the reason as parameters for the plan's text to stay.

### 42. The rule for a FAT's owner options at restore is written three times

- **bko-holt · Structure · effort S**
- Behaviour change: no
- Checked: compiled, all three callers switched

`holt/src/load/easyos.rs:478`

```rust
/// The FAT's mount options for the restore: those of ownership and mode
/// the source mounted it with, where it was mounted (FAT keeps neither),
/// else "defaults" (EasyOS mounts it nowhere).
fn easyos_esp_options(&self) -> String {
    const OWNER: [&str; 5] = ["uid=", "gid=", "fmask=", "dmask=", "umask="];
    let from = self
        .layout
        .arr(&["storage", "backup_sources"])
        .iter()
        .find(|b| b.get("path").and_then(Value::as_str) == Some(ESP_AT))
        .and_then(|b| s(b, "from"));
    let mut kept: Vec<String> = Vec::new();
    if let Some(m) = from.and_then(|f| {
        self.layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target").as_deref() == Some(f.as_str()))
    }) {
// ... then the owner options of that mount, or "defaults"
```

**Why it hurts.** FAT stores no owner or mode, so these options decide what the restored files show, and the rule has to be the same everywhere. The copies for EasyOS and Puppy (`load/puppy.rs:263`) are identical. Tiny Hat's (`load/tinyhat.rs:207`) does the same in another style, which one learns only by comparing line by line. A fix in one file misses the other two.

**Better.** One method in `espdir.rs`, with the body quoted above:

```rust
/// The mount options for the FAT the backup has at ESP_AT: the ownership and
/// mode ones of the source's mount it was read from (`storage.backup_sources`'
/// `from`), else "defaults".
pub(crate) fn fat_owner_options(&self, esp_at: &str) -> String {
```

### 43. `luks-headers` and `snapshot-layout` repeat their argument checks, and one edits the other's message

- **bko-holt · Structure · effort M**
- Behaviour change: no
- Checked: `RepoFlags` compiled; the two `main` functions not switched

`holt/src/luksfetch.rs:684`

```rust
if let Some(why) = crate::recoverycmd::out_unsafe(dir) {
    let why = why.replace("OUT must be a new file", "DIR must be a new directory");
    return refuse(
        2,
        E::OutUnsafe,
        format!("bko-holt luks-headers: {dir}: {why}"),
    );
}
```

**Why it hurts.** The two commands read the same five flags and apply the same rules for secrets, in about 100 parallel lines each. A stricter password rule has to be made twice, and a missed one leaves a command that accepts what the other refuses. The message here is made by replacing words in another function's text. If someone rewords that text, `luks-headers` tells users about an `OUT` argument that it doesn't have.

**Better.**

```rust
/// The flags `luks-headers` and `snapshot-layout` share: the repository, how to
/// open it, and the snapshot.
#[derive(Default)]
pub(crate) struct RepoFlags {
    repo: Option<String>,
    password_file: Option<String>,
    ssh_key: Option<String>,
    snapshot: Option<String>,
    archiver: Option<String>,
}

impl RepoFlags {
    /// Where FLAG's value goes; None when it isn't one of these.
    pub(crate) fn slot(&mut self, flag: &str) -> Option<&mut Option<String>>

    /// The fetch they ask for, or why the flags are refused.  HOLDS ends the
    /// line said when --repo is missing ("the repository HOLDS").
    pub(crate) fn into_fetch(self, json: bool, holds: &str) -> Result<Fetch, String>
}

// recoverycmd.rs: the caller says what its argument must be
pub fn out_unsafe(out: &str, must_be: &str) -> Option<String>

// luksfetch.rs
if let Some(why) = crate::recoverycmd::out_unsafe(dir, "DIR must be a new directory") {
```

### 44. The list "every constant above" misses 13 of 523, and those are never checked

- **bko-rescue · Structure · effort S**
- Behaviour change: no
- Checked: compiled; the new test passes with the 13 added

`rescue/src/app/strings.rs:1919`

```rust
/// Every constant above, for the test that they're clean.
pub const ALL: &[&str] = &[
```

**Why it hurts.** A test goes through `ALL` to make sure that every console can draw every string. The list is kept by hand, about 700 lines below some of the strings, and recent ones aren't in it: the question about LUKS defaults and the screens for a stick plugged in again. A newcomer who adds a string with a curly quote sees the tests pass and believes it was checked. No file in the app changes more often.

**Better.** Let a test find what is missing.

```rust
/// ALL is kept by hand, and a constant left out of it is never checked by the
/// test above: this one reads the file and names what is missing.
#[test]
fn all_lists_every_constant() {
    let (above, rest) = include_str!("strings.rs").split_once("pub const ALL: &[&str] = &[").unwrap();
    let listed: Vec<&str> = rest.split_once("];").unwrap().0.split(',').map(str::trim).collect();
    let missing: Vec<&str> = above
        .lines()
        .filter_map(|l| l.strip_prefix("pub const ")?.split_once(": "))
        .filter(|(_, ty)| ty.starts_with("&str ="))
        .map(|(name, _)| name)
        .filter(|name| !listed.contains(name))
        .collect();
    assert!(missing.is_empty(), "not in ALL: {missing:?}");
}
```

The 13 are `PASS_AFTER_WIPE`, `LUKS_UNREAD_TODO`, `BTN_LUKS_DEFAULTS`, `LUKS_UNREAD_TITLE`, `BTN_USE_DEFAULTS`, `SCR_STICK`, `STICK_BACK_TITLE`, `BTN_NOT_NOW`, `PENDING_SAVED_TITLE`, `PENDING_NOT_SAVED_TITLE`, `PENDING_STICK_TOOL`, `OTHER_STICK_TITLE` and `PENDING_TWO_TITLE`.

### 45. The per-system modules don't share one interface, though three places say they do

- **rustic_core fork · Structure · effort M**
- Behaviour change: no
- Checked: compiled for macOS; the other systems by reading only

`crates/core/src/backend/osattrs.rs:963`

```rust
{
    let _ = owners;
    os::restore_attributes(path, node, known_bko)
}
#[cfg(target_os = "illumos")]
{
    os::restore_attributes(path, node, known_bko, owners)
}
// ...
{
    let _ = (known_bko, owners);
    os::restore_attributes(path, node)
}
```

**Why it hurts.** BACKOTTER.md and the lint reasons in `dragonfly.rs` and `openbsd.rs` say that every module has the same signatures and is called without `cfg`. In fact `restore_attributes` takes two, three or four arguments depending on the system, and `restore_acls` two or three. Someone who adds a system copies `other.rs`, as BACKOTTER.md suggests, and gets an error that shows only when building for that system.

**Better.** Make the documents true: every module takes all four, and ignores what it doesn't need.

```rust
// osattrs.rs
warn_unknown(node);
os::restore_attributes(path, node, known_bko, owners)

// other.rs
pub(super) fn restore_attributes(
    _path: &Path,
    _node: &Node,
    _known_bko: bool,
    _owners: bool,
) -> io::Result<()> {
    Ok(())
}
```

Besides `other.rs`, six modules get an argument more, and four of those also in `restore_acls`. Each system has to be built once. BACKOTTER.md should name the functions that stay under `cfg`, such as the FAT and XFS ones, which only Linux has.

### 46. `other_close` sorts a list it never uses, and marks an argument it does use as unused

- **bko-holt · Structure · effort S**
- Behaviour change: no
- Checked: compiled; no new test failures

`holt/src/other/load.rs:1538`

```rust
pub(crate) fn other_close(&mut self, _fam: Family) -> Vec<Cmd> {
    let mut out = Vec::new();
    let mut mps = self.mount_points.clone();
    mps.sort_by_key(|m| std::cmp::Reverse(m.matches('/').count()));
    let t = self.opts.target.clone();
    if _fam.on_linux() {
```

**Why it hurts.** This function decides how the restored tree is unmounted, so the sort looks like what sets the order. It does nothing: the order comes from `sort -r` in the shell script below, and `let _ = mps;` further down only silences the compiler. Someone who fixes an unmount problem changes the sort and sees no effect. `_fam` says "ignored", yet the function uses it four times.

**Better.**

```rust
/// The close stage's commands: everything under the target unmounted, deepest
/// first (the script's `sort -r`), then the closers, last first.
pub(crate) fn other_close(&mut self, fam: Family) -> Vec<Cmd> {
    let mut out = Vec::new();
    let t = self.opts.target.clone();
    if fam.on_linux() {
```

`load.rs:1316` has another `let _ =` for values nobody needs.

### 47. `restore()` picks one sentence from eight overlapping flags, and one branch can never run

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: sketch; compared with today's chain by hand

`holt/src/load/commands.rs:9946`

```rust
let only_bko = globs.is_empty()
    && pool_globs.is_empty()
    && reformat_globs.is_empty()
    && raw_globs.is_empty()
    && puppy_globs.is_empty()
    && twice_globs.is_empty();
let only_puppy = globs.is_empty()
    && pool_globs.is_empty()
    && reformat_globs.is_empty()
    && raw_globs.is_empty()
    && !puppy_globs.is_empty();
let args_only = only_bko;
let only_raw = globs.is_empty()
    && pool_globs.is_empty()
    && reformat_globs.is_empty()
    && !raw_globs.is_empty();
let only_pools = globs.is_empty() && !pool_globs.is_empty() && reformat_globs.is_empty();
let only_reformat = globs.is_empty() && pool_globs.is_empty();
// ...
if args_only {
// ...
} else {
// ...
    let why = if only_bko {
        format!("left out of the restore: {bko_why}")
    } else {
```

**Why it hurts.** The names promise "only this", but `only_pools` is also true when raw volumes are left out, and `only_reformat` when nothing is reformatted. Which sentence the plan shows depends on the order of a later `if` chain. `args_only` is `only_bko`, so the last `if` above can never be true. Someone who adds a kind of left-out path has to rework most of these.

**Better.** One struct with a flag for each kind, and one `match` for the sentence.

```rust
/// What the restore leaves out, beside the backup tool's own files.
#[allow(clippy::struct_excessive_bools)]
struct LeftOut {
    aliases: bool,
    /// Aliases whose mount-point directories are let through again.
    alias_mount_points: bool,
    pools: bool,
    /// NTFS and exFAT mounts, left empty.
    windows: bool,
    reformat: bool,
    raw_volumes: bool,
    raw_partitions: bool,
    /// Puppy's or EasyOS's overlayfs scratch.
    scratch: bool,
    easyos: bool,
}

impl LeftOut {
    /// The first sentence of the glob file's reason in the plan.
    fn why(&self) -> &'static str {
        match (self.aliases, self.pools || self.windows, self.reformat) {
            (false, false, true) => "left out of the restore (--reformat): ...",
            // ... each present sentence once
        }
    }
}
```

### 48. Which evidence of the boot loader wins is hidden in 245 lines

- **bko-holt · Complexity · effort M**
- Behaviour change: no
- Checked: sketch; order compared by reading

`holt/src/boot.rs:1368`

```rust
if let Some(info) = &e.loader_info {
    why.push(format!("LoaderInfo says {info:?}"));
    if info.starts_with("GRUB") {
        name = name.or(Some("grub"));
    } else if info.starts_with("systemd-boot") {
        name = Some("systemd-boot");
    } else if info.starts_with("Limine") {
        // Limine sets LoaderInfo ("Limine 12.9.6") too: the only word
        // left when the firmware booted its copy at the fallback
        // path, as with no NVRAM entry (cachyos-zfs under vm-run).
        name = Some("limine");
    }
}
if e.shim_variables {
    why.push("shim's MOK variables are set".into());
    shim = true;
}
if name.is_none() {
```

**Why it hurts.** Five kinds of evidence (the booted file, `LoaderInfo`, the ESP's files, the MBR's code, the packages) write to the same `name` in turn. Whether a later one replaces an earlier one or only fills a gap depends on `Some(..)` against `name.or(..)` in the middle of a branch. Here `LoaderInfo` overrules the booted file for systemd-boot and Limine, but not for GRUB. Nothing states the order.

**Better.** One step for each kind of evidence, and the order in one place.

```rust
/// What the evidence read so far says of the loader.
#[derive(Default)]
struct LoaderGuess {
    name: Option<&'static str>,
    shim: bool,
    /// boot.loader.evidence, in the order it was read.
    why: Vec<String>,
}

// detect_loader_on
let mut g = LoaderGuess::default();
// Best evidence first: what booted, then what the loader says of itself, then
// what lies on the ESP (only while no loader is named).
if e.uefi {
    g.read_boot_file(e, n);
    // systemd-boot's and Limine's overrule the booted file's name; GRUB's only
    // fills in where that file named no loader.
    g.read_loader_info(e);
    g.read_shim(e);
    if g.name.is_none() {
        g.read_esp_files(e, n);
    }
} else {
    g.read_mbr(e);
}
let package = g.read_packages(e, n);
```

### 49. The function that deletes old backups does five jobs with nine short-named parameters

- **bko-backup · Complexity · effort M**
- Behaviour change: no
- Checked: the three types below compiled; the split is a sketch

`backup/src/run/forget.rs:830`

```rust
let mut to_forget: Vec<(String, String, String)> = Vec::new();
for id in &sel.damaged {
    let Some(s) = snaps.iter().find(|s| &s.id == id) else {
        continue;
    };
// ...
        Ok(ch) => match lost(&ch) {
            Lost::Data => to_forget.push((id.clone(), s.time.clone(), missing_said(&ch))),
            Lost::Nothing => here.push((id.clone(), BLOBS_BACK.into())),
            Lost::Other(lines) => here.push((
```

**Why it hurts.** Whoever changes `forget::step` (`forget.rs:738`) must be sure which snapshots go. In 266 lines it applies the keep policy, decides whether a prune is due, checks the damaged snapshots, forgets some of them, and runs the prune. The three strings above are an ID, a time and a phrase, which only a helper elsewhere explains. `prune_gate` returns a `Result` inside a `Result`, whose inner error means "not due".

**Better.**

```rust
/// The repository and group step 14 works on, its policy and clock.
struct Group<'a> {
    r: &'a Rustic,
    state_dir: &'a Path,
    repository_id: &'a str,
    host: &'a str,
    keep: &'a Keep,
    now: i64,
}

/// A `bko-damaged` snapshot about to be forgotten, as run.log names it.
struct DamagedToForget {
    id: String,
    time: String,
    /// "still missing N blob(s)".
    missing: String,
}

/// Whether this run prunes.
enum PruneGate {
    /// It does: the snapshots, listed again.
    Due(Vec<Snapshot>),
    /// It doesn't: why, in short (said already).
    NotNow(&'static str),
}

// step, after the listing
let sel = select(&snaps, g.host, own.want.as_deref(), g.keep, g.now);
if !apply_keep_policy(g, &snaps, &sel, &mut done, say)? {
    return Ok(done);
}
// ... prune_gate, still_missing_blobs, forget_damaged, run_prune
```

Keep the comparison with `e.code` at `forget.rs:974`. The function that runs the prune can return a later read's error before the prune's own, so a local flag would judge that case wrongly.

### 50. The help after a failed restore is a tuple of four strings in a fixed order

- **bko-rescue · Complexity · effort S**
- Behaviour change: no
- Checked: compiled; all 492 tests pass

`rescue/src/app/restore.rs:1636`

```rust
let (title, what, why, todo, fix, again): (String, String, String, String, Option<Fix>, bool) = if stopped {
    let copying = matches!(end, End::Stopped { stage: Some(x) } if x == "restore");
    (s::STOPPED_TITLE.into(), s::STOPPED_WHAT.into(), s::stopped_why(copying), s::STOPPED_TODO.into(), None, true)
// ...
        "wrong_passphrase" => (s::PASSPHRASE_TITLE_HELP.into(), s::PASSPHRASE_WHAT.into(), s::PASSPHRASE_WHY.into(), s::PASSPHRASE_TODO.into(), Some(Fix::Passphrase), false),
        "archiver_failed" => (s::COPY_TITLE.into(), s::COPY_WHAT.into(), s::COPY_WHY.into(), s::COPY_TODO.into(), None, true),
```

**Why it hurts.** The usual change here is help for a new error code. That means four strings, an `Option` and a `bool` in the right order. Swapping "why" with "what to do" compiles, and gives wrong advice after a failed restore. The table can't be tested without driving the dialog, because it is worked out in the middle of the screen.

**Better.** Named fields, and the choice of words in a function of its own. The app's other help screens already do this with `Problem`.

```rust
/// A failed or stopped run's help, before its buttons.
struct StageHelp {
    title: String,
    what: String,
    why: String,
    todo: String,
    /// The fix offered, where one is known.
    fix: Option<Fix>,
    /// Try again may help.
    again: bool,
}

/// The help for END, by bko-holt's error code (rescue-screens.md, "A stage's
/// command failed").  A code this doesn't know gets the general words and Try
/// again.
fn stage_help_words(end: &End, stopped: bool, host: &str, plan: Option<&Plan>) -> StageHelp {
```

### 51. The "late flags pass" has no function of that name, and its order isn't explained where it runs

- **rustic_core fork · Complexity · effort S**
- Behaviour change: no
- Checked: compiled; the restore tests pass as before

`crates/core/src/commands/restore.rs:871`

```rust
for (path, node_type, late_attrs, xattrs) in late.file_flags {
    // set_metadata made it, so its path is in the destination.
    let Ok(target) = dest.path(&path) else {
        continue;
    };
    // BackOtter: these count as errors as root and not (restic's late
    // flags pass), unless the file system doesn't support them.
    if let Some(attrs) = late_attrs.fat_attrs {
        osattrs::restore_fat_attrs(&target, &node_type, attrs)
            .unwrap_or_else(|err| tally.io(&path, &err, NotRoot::Counted));
    }
// ...
    if let Some(flags) = flags {
        osattrs::restore_file_flags(&target, &node_type, flags, &xattrs)
            .unwrap_or_else(|err| tally.io(&path, &err, NotRoot::Counted));
    }
}
```

**Why it hurts.** Comments all over the restore refer to "the late flags pass", but it is a loop at the end of a 231-line function. Its list is called `file_flags`, though each entry also carries FAT, XFS and ZFS attributes. The file flags must go last, because they can make the file immutable. The loop doesn't say so.

**Better.**

```rust
/// BackOtter: what the late flags pass sets on one file.
#[derive(Debug)]
struct LateFile {
    /// Its path in the snapshot.
    path: PathBuf,
    node_type: NodeType,
    attrs: LateAttrs,
    /// The extended attributes its file flags depend on (`osattrs::flags_xattrs`).
    flags_xattrs: Vec<ExtendedAttribute>,
}

/// BackOtter: the late flags pass, once every file has everything else: a
/// read-only file refuses writes, and each write sets the archive flag again.
/// The file flags go last, since they can make the file immutable; the others
/// belong to different file systems (FAT, XFS, ZFS), so their own order doesn't
/// matter.  A failure counts, as root and not, unless the file system doesn't
/// support the attribute.
fn restore_late_attrs(dest: &LocalDestination, files: Vec<LateFile>, dirs: &mut DirChanges, tally: &mut RestoreTally) {
```

The loop is ours. Only the new call stands beside upstream's lines.

### 52. Three more long functions, and where they would split

- **bko-holt · Complexity · effort M each**
- Behaviour change: no
- Checked: sketch

These are over 200 lines too, but less urgent, because fewer changes pass through them.

| Function | Lines | What it does, in order: one function each |
|---|---|---|
| `commands.rs:15536` `lilo_root_copy` | 246 | moves `root=` by name into `append=`; renames the devices; refuses what can't be copied; writes the file |
| `load/rawvol.rs:415` `thin_restore` | 219 | the raw volumes; the script for one snapshot; its content |
| `load/gnomeos.rs:476` `check` | 279 | the slots; the `usrhash` of each UKI; matching the two; the files on the ESP |

For example, `thin_restore`:

`holt/src/load/rawvol.rs:525`

```rust
if let Some(o) = &l.origin {
    // (thin_problems says why.)
    if !is_raw {
        continue;
    }
    let k = if l.attrs.activation_skip { "y" } else { "n" };
// ... 17 lines
    let mut script = format!(
        "{exists} >/dev/null 2>&1 || {}",
        lvm(lvm_argv("lvcreate", &devices, &rest))
    );
// ... 30 lines
    if thin.no_autoactivation.contains(&l.name) {
        script += &format!(" && {}", lvm(no_autoactivation(&devices, &full)));
    }
// ... 40 lines, and then the volume's content:
if let Some(dm_val) = dm.as_ref().filter(|_| is_raw) {
    out.push(write(dm_val, &dev, l.bytes, chunk));
```

**Why it hurts.** The function's comment gives three jobs in one sentence. In the code, a hundred lines that build the shell script for one snapshot stand between "which volume is next" and "write its content", inside three nested loops. Someone who changes how the content is written has to find it under the snapshot's script.

**Better.** The loop keeps the order; each job has a name.

```rust
for l in &p.thins {
    // ... DM, the dump's device for it, and IS_RAW, as now
    if let Some(origin) = &l.origin {
        if !is_raw {
            continue; // (thin_problems says why.)
        }
        out.push(snapshot_cmd(&name, origin, l, p, &thin, &devices));
        self.closers.extend(read_only_closer(&full, l, &devices));
    }
    if let Some(dm) = dm.as_ref().filter(|_| is_raw) {
        out.push(self.raw_write_cmd(prefix, dm, &dev, l.bytes, chunk));
    }
}
```

### 53. Six data types are unnamed tuples, read back as `.0`, `.1` and `.2`

- **all · Naming · effort S each**
- Behaviour change: no
- Checked: four of the six compiled with all callers; `dataset_plan` and the ESPs are sketches

`rescue/src/app/mod.rs:329`

```rust
/// Each old disk put on a disk here: (old disk, node, what `--map`
/// names it by).
pub(crate) map: Vec<(String, String, String)>,
```

`rescue/src/app/review.rs:853`

```rust
let decided = self.fit.iter().any(|x| x.0 == f.disk && x.2);
```

`holt/src/load/commands.rs:2562`

```rust
type Planned = (Item, Vec<String>, Vec<(String, String)>);
// ... 1,500 lines
            .filter(|&i| left[i].1.iter().all(|x| have.contains(x)))
```

`crates/core/src/commands/restore/prepare.rs:254`

```rust
pub(super) fn remove_held(
    target: &Path,
    sets_flags: bool,
    replaced: &mut Replaced,
    remove: impl FnOnce(&Path, &mut Replaced) -> std::io::Result<()>,
) -> (std::io::Result<()>, std::io::Result<()>) {
```

**Why it hurts.** Most of the parts have the same type, so swapping two of them compiles. In `map` the order decides which disk is written. In `remove_held` one result says that the file couldn't be removed, the other that a file's other names, perhaps outside the destination, lost their immutable flag. At `left[i].1` a reader has to go back 1,500 lines to learn what `.1` is.

**Better.** A struct with named fields for each, for example:

```rust
/// An old disk and the disk here it goes on.
#[derive(Clone, Debug)]
pub(crate) struct Mapped {
    /// The old disk, as the backup names it.
    pub(crate) source: String,
    /// The disk here, by its kernel name.
    pub(crate) node: String,
    /// What `--map` and `--erase` call it (`plan::Disk::arg`).
    pub(crate) arg: String,
}

/// One thing the assemble stage makes, and what decides when.
struct AssembleItem {
    item: Item,
    /// The source devices it sits on: ready once all of them exist here.
    sits_on: Vec<String>,
    /// The source devices it makes, each with its node here.
    makes: Vec<(String, String)>,
}

/// BackOtter: how removing (or replacing) a name went, its file's restricting
/// flags held ([`remove_held`]).
#[must_use]
pub(super) struct Removal {
    /// Whether the name went.
    pub(super) removed: std::io::Result<()>,
    /// Whether the flags went back on the file, for its other names.
    pub(super) flags_put_back: std::io::Result<()>,
}
```

| Where | Today | Fields |
|---|---|---|
| `app/mod.rs:331` `map`; `app/mod.rs:335` `fit` | `(String, String, String)`; `(String, Fit, bool)` | `source`, `node`, `arg`; `source`, `fit`, `user_decided` |
| `commands.rs:2562` `Planned` (the name is also the whole plan's, `plan.rs:563`) | `(Item, Vec<String>, Vec<(String, String)>)` | `item`, `sits_on`, `makes` |
| `release.rs:161` `actions`, whose comment names three of the four parts | `(String, Action, Vec<String>, Vec<String>)` | `key`, `action`, `stops`, `disks` |
| `src/boot.rs:1700`, an ESP: a pair, a triple and a four-part tuple | `(String, Option<String>, Value, Option<Value>)` | `device`, `mounted_at`, `contents`, `systemd_boot` |
| `source/open.rs:4209` `dataset_plan`: two lists of the same type; the third part is a path in one and a key status in the other | `(String, String, String)` | `dataset`, `mountpoint`, `installed_path`; `dataset`, `mountpoint`, `key_status` |
| `prepare.rs:254` `remove_held` | `(io::Result<()>, io::Result<()>)` | `removed`, `flags_put_back` |

### 54. Slackware's and PCLinuxOS's facts travel in variables called `gentoo`

- **bko-holt · Naming · effort S**
- Behaviour change: no
- Checked: compiled; no new test failures

`holt/src/boot.rs:1093`

```rust
// Gentoo's and Slackware's generator is read from their own files,
// with fields of their own beside it; so is Red Hat's mkinitrd's
// (PCLinuxOS), after Slackware's, whose package has the same name.
let (gentoo_generator, gentoo) = if is_gentoo(sys) && !ostree {
    gentoo_initramfs(sys, packages)
} else if is_slackware(sys) {
    slackware_initramfs(sys, esps)
} else if ostree {
    (None, Vec::new())
} else {
    mkinitrd_rh(sys, packages).map_or((None, Vec::new()), |(g, f)| (Some(g.to_string()), f))
};
```

**Why it hurts.** Sixty lines further down the function says `for (k, v) in gentoo`, which reads as something that happens on Gentoo only. On Slackware and PCLinuxOS those are the fields load uses to remake the initramfs. Someone fixing Gentoo could change that loop and break two other systems without noticing.

**Better.**

```rust
// Three systems have their generator read from their own files, with fields of
// their own beside it: Gentoo, Slackware, and those with Red Hat's mkinitrd
// (PCLinuxOS; after Slackware, whose package has the same name).  Elsewhere the
// installed packages say which it is, below.
let (own_generator, own_fields) = if is_gentoo(sys) && !ostree {
```

### 55. In a run, `now` is a snapshot's ID and the clock is called `host_now`

- **bko-backup · Naming · effort S**
- Behaviour change: no
- Checked: compiled; all tests pass but three that need Linux

`backup/src/run/mod.rs:1069`

```rust
let id = rep
    .id
    .clone()
    .ok_or_else(|| failed("internal", "no snapshot"))?;
let mut now = id;
let mut snap = None;
for t in decide::pass_tags(rep.partial) {
    let s = opened.r.tag(&now, &t).map_err(|e| {
// ...
let host_now = h.now();
```

**Why it hurts.** 90 lines higher in the same function, `now` is the time (`run/mod.rs:983`). Here it is the ID the snapshot has at the moment, because each tag change saves the snapshot under a new ID, and that reason isn't given. Someone who adds a timestamp after step 12 will reach for `now` and get a snapshot ID, which compiles in a message.

**Better.**

```rust
// 12. Result.  Each tag change saves the snapshot anew, under a new ID.
let mut id = rep
    .id
    .clone()
    .ok_or_else(|| failed("internal", "no snapshot"))?;
let mut tagged = None;
for t in decide::pass_tags(rep.partial) {
    let s = opened.r.tag(&id, &t).map_err(|e| {
// ...
let now = h.now();
```

### 56. `ReadChoice::Over(None)` means two opposite things, and its comment gives one

- **rustic_core fork · Structure · effort S**
- Behaviour change: no
- Checked: compiled; the check tests pass

`crates/core/src/commands/check.rs:220`

```rust
/// BackOtter: what chooses the packs `read_data` reads.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ReadChoice<'a> {
    /// `read_data_subset`, and with `read_data_new` the parents of each
    /// checked snapshot (None: every pack is read in full).
    Over(Option<&'a [ReadOver]>),
    /// `--read-data-pack`: exactly these packs are read in full, and no
    /// other; one the index or the backend lacks is an error.
    Named(&'a BTreeSet<PackId>),
}
```

**Why it hurts.** Every plain check passes `Over(None)`, and the comment says that every pack is then read in full. That holds only when `opts.read_data_new` is set too. Otherwise the subset decides. The choice lives in two places, with three wrapper functions between the caller and the code.

**Better.** Say each choice by name.

```rust
pub(crate) enum ReadChoice<'a> {
    /// `read_data_subset` chooses among all packs.
    Subset,
    /// `read_data_new` for trees whose parents aren't known: every pack.
    Everything,
    /// `read_data_new`: the packs each snapshot adds over its parents, and
    /// `read_data_subset` among the rest.
    NewOver(&'a [ReadOver]),
    /// `--read-data-pack`: exactly these packs are read in full, and no other;
    /// one the index or the backend lacks is an error.
    Named(&'a BTreeSet<PackId>),
}
```

`check_repository_over` then goes away. No further line of upstream's changes.

### 57. Two names in the fork don't say what the functions do

- **rustic_core fork · Naming · effort S**
- Behaviour change: no
- Checked: the counters compiled, tests included; `XattrOptions` is a sketch

**The restore's error counter.**

`crates/core/src/commands/restore.rs:298`

```rust
fn io(&mut self, path: &Path, err: &std::io::Error, not_root: NotRoot) {
    osattrs::warn_restore(path, err);
    self.count(err, not_root);
}
// ...
fn count(&mut self, err: &std::io::Error, not_root: NotRoot) {
// ...
fn dest(&mut self, err: &local_destination::LocalDestinationErrorKind) {
// ...
const fn always(&mut self) {
```

**Why it hurts.** These calls decide what the user sees and the exit status under `--strict-exit`. `tally.io(..)` warns and may count, `tally.dest(..)` may count but doesn't warn, and `tally.always()` counts. At the call nothing tells them apart, so swapping one for another loses a warning or prints it twice.

```rust
fn warn_and_count(&mut self, path: &Path, err: &std::io::Error, not_root: NotRoot) {  // io
fn count_warned(&mut self, err: &std::io::Error, not_root: NotRoot) {                 // count
fn count_warned_dest(&mut self, err: &local_destination::LocalDestinationErrorKind) { // dest
const fn count_one(&mut self) {                                                       // always
```

**`set_extended_attributes_all`** (`local_destination.rs:712`) sets no more attributes than the function without `_all`. The difference is one flag about the SELinux label, and the restore passes `!known_bko, opts.exact` as two bare booleans.

```rust
/// BackOtter: how a restore gives a file its extended attributes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct XattrOptions {
    /// Names may be stock rustic's, with their namespace (`user.NAME`) on
    /// FreeBSD and NetBSD: in a snapshot not BackOtter's.
    pub(crate) stock_names: bool,
    /// An SELinux label the node doesn't have is removed too (`restore
    /// --exact`); otherwise the file keeps it.
    pub(crate) remove_selinux_label: bool,
}
```

Four systems read neither field, so the struct needs an `allow(dead_code)` there.

### 58. One- and two-letter names that live for hundreds of lines

- **all · Naming · effort S each**
- Behaviour change: no
- Checked: counted by script; lower bounds

In `luks()`, `v`, `a` and `vk` stay alive for about 465 lines:

`holt/src/load/commands.rs:4552`

```rust
fn luks(&mut self, v: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
```

**Why it hurts.** A short name is fine in a closure. Over several screens a reader has to keep a list of what each one is. Names of one or two letters that live for more than 100 lines: 86 in bko-holt, 19 in bko-backup, 6 in bko-rescue. The longest are `t0` (1,021 lines) and `p` (772) in `run_core`, `h` (717) in setup's `steps`, `ms` (490) in `mount`, and `t` and `v` (about 480) in `one_raw`.

**Better.** Splitting the functions above removes most of them. Where a function stays long, name the thing:

```rust
fn luks(&mut self, container: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
//   a  -> format_args      vk -> volume_key      c -> header
//   t0 -> run_started      p  -> planned         ms -> mounts
```

Don't rename them for their own sake: it touches lines that other sessions are working on.

### 59. Three comments say what the code no longer does

- **all · Comments · effort S**
- Behaviour change: no
- Checked: each compared with the code by reading

**a. bko-holt.** The comment lists a case that the condition doesn't skip.

`holt/src/ovlorigin.rs:1457`

```rust
for (i, e) in entries.iter().enumerate() {
    // An inode that holds the restored file's handle now, through any
    // of its names; or a paired name already warned of (left, failed).
    if done.contains(&e.id)
        || matches!(
            applied[i],
            Some(Applied::Rewritten(_) | Applied::Current | Applied::Failed(_))
        )
    {
        continue;
    }
```

**Why it hurts.** Names already reported as left are said to be skipped, but `Applied::Left` isn't in the pattern. The code is right: the warning further down needs those entries. A newcomer would take the missing variant for an oversight and add it, which silently drops that warning.

```rust
// Skipped: an inode that holds the restored file's handle now, through any of
// its names, and a paired name whose write failed (warned of above).  Not
// `Applied::Left`: that entry still holds the source's value, which may name an
// unrelated inode here, a second thing to warn of.
```

**b. bko-backup.** The comment on `Host::start` promises work that moved elsewhere.

`backup/src/run/mod.rs:156`

```rust
/// Step 0 and the system's part of step 1: the lock (a second run:
/// exit 4), automounts walked into, the namespace, the signal
/// handlers, then for a run the sweep and Solus's ESP.
///
/// # Errors
///
/// Why it couldn't start.
fn start(&mut self, how: Start, say: &mut dyn FnMut(&str)) -> Result<(), Stop>;
/// Step 1, once the `post` hooks a killed run left have run: a killed
/// run's snapshots swept (not in a dry run), Solus's ESP mounted.
///
/// # Errors
///
/// A leftover couldn't be removed.
fn sweep(&mut self, dry: bool, say: &mut dyn FnMut(&str)) -> Result<(), Stop> {
```

**Why it hurts.** The trait's comments are what a new `Host` is written from. The live `start` no longer removes a killed run's leftovers: `sweep` does, and only after the hooks that run left behind. A newcomer could put the sweep back and undo that order.

```rust
/// Step 0 and the system's part of step 1: the lock (a second run: exit 4;
/// `Status` takes none), for a run the automounts walked into, the namespace,
/// and the signal handlers (not for `Status`).  A killed run's leftovers aren't
/// touched here: the `post` hooks it left run first, then `sweep`.
```

**c. bko-rescue.** `app/mod.rs` and `lib.rs` open with the history of how they were built.

`rescue/src/lib.rs:5`

```rust
//! Built so far: RT1 and RT2 (the crate, the FFI and its header test, the
//! console spike), RT4 (the terminal layer proper and the sanitiser),
//! RT5 (the screen buffer with diffed redraw, and the golden-screen and
//! byte-stream harnesses), RT6 (the widgets, the `Ui` trait and the
//! full-screen runner, `Secret`), RT7 (plain mode), RT8 (`--demo` and the
//! pty harness) and RT11 (`app/`: the first screens, Machine to Snapshot,
//! their help screens and the bug report).

```

**Why it hurts.** The header names work packages, and the list of screens is out of date. What a newcomer needs is the order of the screens and what skips one. That is in docs/design/rescue-screens.md, "The flow", which neither file mentions.

```rust
// lib.rs
//! The restore itself is `app/`; the README's table says what each file holds.

// app/mod.rs
//! The app: the restore screens on the `Ui` trait.  The screens' order, and what
//! skips or repeats one, is rescue-screens.md's "The flow".  Each screen is a
//! `Step`; its method returns a `Go`, and `App::steps` does the moving.
//!
//! - here: Start, Machine, Type a location, Network, Repository (with Log in and
//!   the recovery key), Which machine?, Snapshot, the problems' help
//! - disks.rs: Disks, from bko-holt's plan (plan.rs) of a layout (layout.rs)
//! - review.rs: the Passphrases, Resume, Review; nothing is written before its yes
//! - restore.rs: the Restore, then Done or Failure
```

## Worth keeping, and copying

These are the patterns to point a newcomer to, and to follow when making the changes above:

- **bko-holt:** `Cmd::why`, which puts the reason for a step into the plan the user reads. `Sys` with `FakeRunner` (`holt/src/sys.rs:364`), so that a test can say "not installed" or "fails". `PROBERS` (`holt/src/probe/mod.rs:66`), one ordered table with the reason for its order. `tool_error` (`holt/src/report/zfs.rs:18`), which tells a missing tool from a failing one. `source open` (`holt/src/source/state.rs:10`), where every step is recorded before it is taken and has one matching undo.
- **bko-rescue:** one loop moves between screens, and `Step` and `Go` say what each move does (`rescue/src/app/mod.rs:518`). One function builds every bko-holt command line, and it can't pass `--commit` in a dry run (`rescue/src/app/holt_args.rs:206`).
- **bko-backup:** the decisions in `backup/src/run/decide.rs:369` are pure functions with their own tests. `around_pack_writes` (`backup/src/run/owed.rs:419`) numbers its steps as the design document does. One `Stop` type carries exit status, code and text (`backup/src/exit.rs:50`).
- **The forks:** `NotRoot::{Forgiven, Counted}` (`crates/core/src/backend/osattrs/errors.rs:276`), an enum where a bare flag would do. The head of `files_writer.rs`, which gives the fault that made the code necessary. The list of rules above `sparse::decide`.

## What this doesn't cover

- **Not every line was read.** Counted by the lines of functions outside tests, the reviewers read about 39% of bko-holt, 51% of bko-rescue and 59% of bko-backup, chosen by size, by how often the code changes and by what it can damage. Counts across a whole tool were made with scripts over all of it.
- **bko-holt, hardly or not read:** most of the smaller files in `src/load` (such as `rawvol`, `qubes`, `truenas`, `zfs_be`, `zfsbootmenu`, `settle` and `efidedupe`), large parts of `commands.rs`, `src/other` for softraid, illumos and bsdlabel, most of `src/redact`, and most probes.
- **bko-rescue, not read:** the repository, host key, keyboard and scan screens, the widgets and most of the terminal layer.
- **bko-backup, not read:** the configuration, the hooks that call databases, the LVM and ZFS snapshots, and most of `tree/`.
- **The forks:** several per-system files under `osattrs`. Upstream's own code was left out on purpose.
- **Left out altogether:** the tests themselves, `testvm/`, the restic fork, and bko-rescue-gui, which is a program of its own.
- **Nothing was run on the farm.** Suggestions for Linux, the BSDs and illumos need a build there before they are used.
