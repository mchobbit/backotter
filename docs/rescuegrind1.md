# RescueGrind1

RescueGrind1 is the user's name for OtterGrind1's loop aimed at BackOtter's
seven rescue images (linux, freebsd, netbsd, openbsd, dragonfly, illumos,
haiku). It runs for days, mostly unattended: it builds unpromoted test images
in a grind directory of its own, boots them in many more ways than ImgTest2
does, restores with them, drives their stick flows and failure paths, fixes
every bug it finds, rebuilds only what the fixes touched, and retests. It ends
with a freeze (one frozen head, a candidate set of all seven images, the full
matrix) and a report. Nothing is promoted or published: that stays the
user's, after the report.

The design, its facts and its decisions (D1-D5, all approved 2026-12-10) are
[design/rescuegrind1.md](design/rescuegrind1.md). The loop's mechanics are
OtterGrind1's ([ottergrind1.md](ottergrind1.md)); this page says only where
RescueGrind1 differs, and how to start it. The house rules are in CLAUDE.md.

## Who runs it, and where

- **Bigfoot (`linux-og`) is the controller.** RescueGrind1 builds rescue
  images (grind ones), and Bigfoot is the image controller (CLAUDE.md "Two
  controllers", the user, 2026-12-12). The Mac runs no RescueGrind1.
- **Branch.** D5: a branch `rg1/<YYYYMMDD>` cut from the commit the run
  starts from (the last OtterGrind1 freeze's frozen head). The user approved
  the `rg1/<YYYYMMDD>` name on 2026-12-20, and CLAUDE.md names it with the
  `og1/` and `og2/` branches. The run uses `rg1/<YYYYMMDD>`, not the
  OtterGrind1 run's `og1/` branch. The script takes `main` or
  `rg1/<YYYYMMDD>`, still also `og1/<YYYYMMDD>` (the stopgap from before
  the name was approved; not to be used now), and refuses anything else.
- **The farm claim.** One farm-wide run at a time: the script takes the claim
  as `claim_owner` before anything, refreshes it before every farm step and
  releases it after the report. Never `--force`.
- **Sequencing (D5).** After an OtterGrind1 freeze, on its frozen head, under
  the claim OtterGrind1 releases.

## How the user starts it

"RescueGrind1 until <deadline>" (or "run RescueGrind1"). The short run (RG1-8)
is "RescueGrind1 short until <deadline>". Ask only for what the user left out
of the inputs below; confirm the deadlines in one short message.

The deadline is `report_by` (the user's zone; convert to UTC). `cutoff`
defaults to report_by minus 10 h (§7.4: the candidate build about 1.5 h, the
full matrix 5-6 h, the report 2 h, slack 1 h; estimates, RG1-8 measures
them); the short run's to minus 4 h. `hard_stop` is report_by + 30 min.
Example: "until Sunday 16:00" (+0100) on Thu 2026-12-17: report_by
`2026-12-20T15:00:00Z`, cutoff `2026-12-20T05:00:00Z`, hard stop
`2026-12-20T15:30:00Z`.

## Inputs (workflow args)

| Arg | Default | Meaning |
|---|---|---|
| `label` (required) | | Names the notes dir, e.g. `20261218` or `short1`. |
| `claim_owner` (required) | | The controller's farm-claim label: `linux-og` on Bigfoot. Also the grind world's label on the hosts (`~/backotter-work/rg-<claim_owner>/`). |
| `report_by` (required) | | ISO UTC; REPORT.md written by then. |
| `cutoff`, `hard_stop` | report_by - 10 h, + 30 min | As above. |
| `branch` | `main` | `rg1/<YYYYMMDD>` on Bigfoot (approved 2026-12-20). |
| `head` | the branch head | The commit cycle 0 builds from (D5: the OtterGrind1 frozen commit). |
| `platforms` | all seven | Comma list. |
| `layers` | `L1,L2,L3,L5,L6` | L4 is refused until RT13 and RT14 are built (below). |
| `hosts` | `chopin,cinqcent,cage,czerny,copland,clementi` | Named on every word. Bigfoot is never a test host. |
| `short` | false | RG1-8: linux and haiku, L1 L2 L6, two cycles, then the freeze and the report. |
| `max_cycles`, `max_builds` | 10, 6 | Safety caps (builds per cycle: a runaway guard). |
| `notes_dir` | `~/backotter-work/rg-<label>` | On the controller. |
| `tree` | `~/backotter-work/rg1-wt` | The committed tree the hosts run from (`git archive`, rsynced). |
| `seed`, `l5_source` | label, `alpine324` | L5's draws; L5's fixture (a BackShot2 preparation on the host). |
| `plan_only` | false | Return the computed config and start nothing (no agent at all). |
| others | as OtterGrind1 | `repo`, `work`, `remote`, `merge_main`, `coauthor`, `model_*`, `effort_fix` (`high`; max, xhigh and ultra refused), `wait_rounds`, `usage_pause_pct`, `claim_hours`, `approved_output_changes`, `context`. |

## Before launch (on Bigfoot)

1. Ask the user to confirm the Mac has nothing farm-wide live or scheduled
   until the hard stop (the second controller can't see its schedule).
2. `testvm/ottergrind/preflight --owner linux-og --hosts HOSTS --branch B`
   and `testvm/rescuegrind/rg preflight --hosts HOSTS --label linux-og
   --notes NOTES_DIR` (preflight-rg1: grind dirs, links, free room, no grind
   lock left). Fix every FAIL first.
3. Run the rescuegrind unit tests on Linux once:
   `cd testvm/rescuegrind/tests && python3 -m unittest` (those that need
   GNU tools or /proc skip themselves on macOS).  `t2 self-test` runs
   them too since 2026-12-22.
4. `mkdir -p NOTES_DIR/out` and start `NOTES_DIR/NOTES.md` with the inputs.
5. Launch the Workflow with `scriptPath: testvm/rescuegrind/rescuegrind1.js`,
   first with `"plan_only": true` (it returns the config and starts
   nothing), then for real, e.g.

   ```json
   {"label": "20261218", "claim_owner": "linux-og", "branch": "rg1/20261218",
    "head": "<OtterGrind1 frozen commit>", "report_by": "2026-12-20T15:00:00Z"}
   ```

   The short run (RG1-8): add `"short": true` (and a label like `short1`).
6. The watchdog, as OtterGrind1's: `testvm/compare/wfwatch.sh RUN_DIR 20`;
   resume a stalled or killed workflow with `resumeFromRunId`.

## The script (testvm/rescuegrind/rescuegrind1.js)

1. **Guard.** `farm-claim take`; refused: the workflow ends, nothing started.
2. **Start** (light, each cycle). The claim refreshed; on a branch,
   `origin/main` merged (clean merges only) and pushed; the tree `rg1-wt`
   made from the cycle's commit by `git archive` and rsynced to the hosts.
   Cycle 0 also: `rg preflight`, `rg t2 init` (the isolated t2 world in
   NOTES_DIR/t2), `rg --host H world init --commit C` on each host (which needs
   bko-mondo built from C there, `HOLT_CRATE=mondo build-holt.sh linux`), and
   `rg seed P` (the farm's current set copied read-only into the grind, so
   cycle 0 can refresh from it).
3. **Build** (light, scripted; §5.2). Cycle 0: every platform. Later: only
   the platforms the fixers' commits touch: a refresh when only `holt/src`
   or `rescue/src` moved, a full build when `stick/` did. At most
   `max_builds`. `rg --host H build P [--refresh]`, then `rg fanout` to the
   hosts that test it. H by `testvm/pick-host --reserve D M` with what the
   build reserves, full or refresh: `11 10` for Linux (over a small host's
   ceiling: a big host only), `6 10` for the others. FreeBSD builds only on
   the two hosts that keep its builder (`testvm/pick-host --all --guest
   freebsd15-builder`; `rg` refuses another, exit 2). A failed build is a bug
   entry (kind `image`). Exit 7 (the real images changed) stops everything.
4. **Run** (light). Cycle 0: the whole matrix of the layers that are on.
   Later: each rebuilt platform's smoke (L1, L6) and the cells the fixers
   named. Each word detached (`t2-detached.py`), its pid in `cN.pids`, the
   host by `pick-host` with the word's own `--dry-run` reservation.
5. **Wait** (`t2-wait.sh` on the pidfile, refreshing the claim; past the
   cycle guard, cutoff + 1 h, the runs are stopped by TERM to their pids).
6. **Classify** (light): bug, flake, harness, infra, upstream, image,
   unsupported-profile, silent-wrong (first). Grouped by cause.
7. **Triage**: one High Opus fixer per group (§7.3: never builds images or
   starts farm runs; names the platforms it touches, refresh or full, and the
   cells it makes due); a High review when a commit touches `holt/src`,
   `rescue/src`, fork code, restore output or the ro-boot guarantee.
   Upstream and unsupported-profile items are recorded for the report.
8. **Freeze** (High): one frozen head, a candidate set of all seven built
   from it (full where the base moved since cycle 0, else refresh), the full
   matrix of every layer that is on; it must end by report_by - 2 h (L2's
   wide Linux cells, then L5, are left out first).
9. **Report** (High): NOTES_DIR/REPORT.md as §12 says, with the verdict
   (fit to promote holt-bin and rescue-bin from, to build an image round
   from, to publish once ImgTest2All release passes?) and the user's commands
   for after it (§5.4), none run. Then the claim is released.

The usage guard and the agent-failure stop are OtterGrind1's.

## Layers (the rg words)

| Layer | Word | Platforms | Built |
|---|---|---|---|
| L1 boot matrix | `rg --host H l1 P --parts profiles,release[,modes]` | all seven (modes: Linux) | RG1-3 |
| L2 restore breadth | `rg l2 run CELL... --hosts H,H` (controller, the isolated world) | the platforms with wide sources | RG1-4 |
| L3 stick flows | `rg --host H l3 linux [--parts stick,toram,cross]` | Linux (the stick tools ship there only) | RG1-5 |
| L4 bko-rescue screens | none | | **off**: RT13 and RT14 are not in the repo (checked 2026-12-17: no `HT_VARIANT=rescue`, no launchers). The loop does not build them; the user schedules them, then RG1-10. |
| L5 adverse cases | `rg --host H l5 linux [--source S] [--seed N] [--plant any-exit-zero]` | Linux (fixtures are BackShot2 preparations of Linux sources) | RG1-6 |
| L6 image hygiene | `rg --host H l6 P` | all seven | RG1-2 |

Each layer word runs under `cmp-run.sh --reserve D M` with
`WEAR_TAG=rg1:RUN:LAYER.P`, works in /mnt/bko-ram, writes a line to the
grind world's `out/LAYER.jsonl` and its records to `out/LAYER/RUN/P`, and
snapshots the real images/P around itself (any change: exit 7). `--dry-run`
prints the plan, the reservation and the command, and starts nothing.

**L3** (`l3.py`): `stick` runs `stick-backup-qemu.py` Q1-Q42 on the grind
test image (its order puts the console and passphrase cases early; Q18 takes
the farm's current Linux test image, copied, as its other image; Q17 needs
`--old-img`, else SKIP); `toram` runs boot-modes.sh's six toram modes (the
stick pulled and plugged again, a restore from a second disk); `cross` boots
the image once and backs a small tree up with rustic-bko and restores it with
restic-bko, and the other way, judged for node values only (cross-tool
compatibility is a courtesy: byte and dedup differences, and hard-link
counts, are not judged). `l3.py classify RECORDS` lists a run's non-PASS
entries.

**L5** (`l5.py`): the test image booted as the rescuer as HoltTest2's `+img`
boots it (img-boot.py over vm-run, a per-run key), loading a BackShot2
preparation's backup (`/bkoscratch/backshot2/sources/SOURCE/prep`, read only)
onto sparse raw targets, with one fault per case: a wrong passphrase three
times (LUKS sources), a truncated pack, a flipped byte, targets too small,
the stick pulled (QMP device_del), a power cut (QMP quit; a fresh boot and a
rerun), the archiver killed (found as load's descendant by /proc), a failing
target (blkdebug write_aio EIO). Oracle: a coded failure, the status not
marking the restore done, and a rerun that refuses with a code or finishes
with the judges (vm-mount, fsmeta.py, judge.py fs) passing. Exit 0 with a
judge diff is SILENT-WRONG; an uncoded failure is a bug; exit 0 with the
judges passing where the fault should have stopped it is UNFIRED (recorded).
Open 5's answer: ht1.sh's `+img` rescuer has no hook for a blkdebug target or
a QMP socket, and adding one would re-key every holt cell, so L5 is its own
runner, shaped for OG2-7's `og2-loadkill` to share. The other six platforms'
L5 waits for a fixture of their own (and their own target naming).

## Never (beyond OtterGrind1's)

Write, move, pin or seed into `images/P`; run `img-one.sh` without the grind
`BKO_IMG_DIR` (only `rg build` builds); `img-round.sh`, `img-publish.sh`,
`promote-bins.sh`, the bin refreshes into the real dirs, `vm-store publish`;
fork commits; new guests; anything on a physical testbed (a100, x13, g3);
BackShot runs; a restore-output change. The isolated t2 world's ledger never
merges into the real one.

## Stop, pause and resume

As OtterGrind1's: stop the workflow, TERM each live pid of the current
`cN.pids` or `freeze.pids` (after checking its command line is this run's
word), write STOPPED to NOTES.md, `farm-claim release`. A paused run
(the usage guard) returns `args_for_relaunch`: relaunch as a NEW run. A
stalled or killed workflow: `resumeFromRunId`.

## Notes dir and janitor

`~/backotter-work/rg-<label>/` on the controller: NOTES.md (a section a
cycle), `out/` (logs, pidfiles), `t2/` (the isolated t2 world's MAC_ROOT),
REPORT.md. On the hosts: `~/backotter-work/rg-<claim_owner>/` (the grind
world: holt-bin, rescue-bin, images, out/ with builds.jsonl and the layers'
jsonl and records), `/bkoscratch/rg-<claim_owner>/t2` (the isolated host
root). The janitor rows are in testvm/janitor-rules.tsv (since RG1-1);
failed live state moves to `/bkoscratch/rg-<claim_owner>/fail/`.

## Farm proofs that wait for Bigfoot

Built and unit-tested on the Mac 2026-12-17 (no host touched). Each of these
needs a real farm run from Bigfoot under its claim, in this order, before
the first RescueGrind1:

1. **The unit tests on Linux** (step 3 of "Before launch").
2. **RG1-5 (L3)**: `rg --host H l3 linux --run proof-l3` on a grind Linux
   image: Q1-Q42 run once, every non-PASS classified (`l3.py classify`).
   Check: the reservation (`--room` plus the toram copies) holds; Q18 with the
   farm image as its other image; the cross lines on the real image (GNU
   find's `-printf`, `setfattr`, both tools' restore paths).
3. **RG1-6 (L5)**: `bs2-host source alpine324` prepared on the host (or an
   existing preparation); `rg --host H l5 linux --run proof-l5` (every case);
   then `--plant any-exit-zero --cases repo-flip,repo-truncate`, which must
   come out SILENT-WRONG (the RG1-6 proof). Check on the way (Open 5's
   *checks*): blkdebug's write_aio fires on a raw target; QMP device_del of
   the image's virtio disk works on q35 and pc; `sudo -n vm-mount` works for
   `m` under cmp-run.sh; the archiver is found by /proc; `l5.py room()`'s
   estimates against the measured peaks.
4. **RG1-7**: the workflow with `plan_only: true`, then a real launch.
5. **RG1-8, the short run**: `short: true` (linux and haiku; L1, L2, L6; two
   cycles; a freeze; REPORT.md with a verdict); measure the build and matrix
   times against §7.4 and §8.
6. **RG1-9**: the first full RescueGrind1, after an OtterGrind1 freeze.

## Two controllers

See CLAUDE.md "Two controllers" and OtterGrind1's. RescueGrind1 runs on
Bigfoot, its branch pushed after each commit and merged back by the main
machine or Bigfoot (`git merge --no-ff`) when the user says so, then the merge's due
cells rerun before anything is promoted. Controller state moves only by
`merge-controller-state` with the user's OK; the isolated world's ledger
never does.
