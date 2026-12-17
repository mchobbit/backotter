# OtterGrind2

OtterGrind2 is OtterGrind1's successor: a multi-day, unattended find-and-fix
loop on the farm. Test2 is still the net, started first each cycle; beside
it og2 grinds for obscure bugs (fuzzing and the other sources of the spec),
deduplicates and minimizes what it finds, writes a failing regression test,
and a High fixer per bundle fixes it. It ends with a freeze (a fresh
BkoTest2All and `og2 replay --all`) on one frozen head and a final report.
This page is the procedure, for any Claude account on either controller. The
design is [design/ottergrind2.md](design/ottergrind2.md) (rev 7, approved);
OtterGrind1's procedure is [ottergrind1.md](ottergrind1.md), and everything
this page does not change is as there. The house rules are in CLAUDE.md.

The forks (restic, rustic, rustic_core) are another team's: OtterGrind2
makes no fork commit on either controller. Every finding in restic-bko or
rustic-bko becomes a fork item, handed to the user in `PROMPT.md` at the
end; the user pastes it to the forks' team.

## How the user starts it

"OtterGrind2 until <deadline>" (or "run OtterGrind2"). A smoke run
("OtterGrind2 smoke 0") and the S1-only run ("the S1-only OtterGrind2",
OG2-15a) are the same script with other args (below). Ask only for what the
user left out of the inputs, and confirm the deadlines in one short message
before you launch; that confirmation also says that the launch covers og2's
own bs2lib runs (spec §12, "Covered by the approval").

The deadline is `report_by`, in the user's zone: convert it to UTC. Then
`cutoff` = report_by minus **13 h** (the freeze 8-9 h, the report 2 h, the
last collect and classify 1 h; spec §8.4) and `hard_stop` = report_by +
30 min. The script computes both when you leave them out. Worked example
(spec §8.4): "until Sunday 16:00" (+0100) said Tue 2026-12-15: report_by
`2026-12-20T15:00:00Z`, cutoff `2026-12-20T02:00:00Z`, hard stop
`2026-12-20T15:30:00Z`; a launch Tue 14:00Z gives 108 h, 9 cycles of 12 h,
about 1,300 grind slot-hours. Say the three times back in the user's zone
and in UTC.

## Inputs

| Input | Workflow arg | Meaning |
|---|---|---|
| Report deadline | `report_by` (ISO UTC, required) | REPORT.md is written by then. |
| Cycle cutoff | `cutoff` (default report_by - 13 h) | No new cycle work after it; the freeze starts then. |
| Hard stop | `hard_stop` (default report_by + 30 min) | Nothing of this run live then. |
| Run label | `label` (required; letters, digits, `.`, `_`, `-`) | Names the notes dir `WORK/og2-LABEL` and og2's runs `og2-LABEL-cN`. |
| Claim owner | `claim_owner` (required) | `mac-main` on the Mac, `linux-og` on Bigfoot. |
| Branch | `branch` (`main` on the Mac; `og2/<YYYYMMDD>` elsewhere) | The script refuses `main` for any owner but `mac-main`, and any branch that is not `main` or `og2/<8 digits>`. |
| Fork-item hand-off | `handoff_ssh` (required off Bigfoot) | The `DEST` PROMPT.md names (spec §5.5); on Bigfoot it is `m@bigfoot.local`. |
| t2 hosts | `hosts` (default `chopin,cinqcent,cage,czerny,copland,clementi`) | Named on every t2 run. |
| Grind hosts | `grind_hosts` (default `chopin,cinqcent,copland,cage,czerny,clementi`) | og2's lanes (spec §7.1); Bigfoot never. |
| Sources | `sources` (default `["S1","S2","S3","S4","S5","S6"]`) | `["S1"]` is the S1-only run (§17.1). Replay and minimize (`RM`) always run. |
| Budgets | `budgets` (an object `{item: slot-hours}`) | Default og2's (spec §8.5); with `sources: ["S1"]` §17.1's `{"S1":130,"RM":14,"RMvm":0}`. Items: S1 S2 S2bb S3bb S4a S4bbb S5 S6 RM RMvm. |
| Lanes | `lanes` (an object, og2's lanes JSON) | Default og2's table (spec §7.1). |
| Cycle | `cycle_hours` (12; smoke 5), `grind_hours` (cycle_hours - 2) | The grind window `W` of a cycle is min(grind_hours, cutoff - now - 30 min); under 30 min no grind. |
| Bundles | `max_bundles` (12) | The runaway guard (spec §5.6). |
| Canary | `canary_plants` (2; 0 skips the prove, only when the user says so) | `og2 prove --canary` before the first cycle of a launch. `prove_host` (default: `testvm/pick-host` over the grind hosts). |
| Bin round | `round` (default: the promoted round), `tools` (`restic=ABS,rustic=ABS`), `tool_versions` | The `[bb]` sources need `tools`, the round's binaries by absolute path. Never rebuilt or promoted. |
| Cycle 1 | `c1_fresh` (default true; false for smoke) | Decision 9: set false when an OtterGrind1 freeze PASSed on the same head within 3 days; cycle 1 then runs only what is due. |
| Smoke | `smoke` (false), `smoke_t2` (text) | §17: one cycle, no freeze; `smoke_t2` names the net words beside it (e.g. `GateTest2 stale` and three HoltTest2 cells). |
| Preflight | `preflight` (true), `preflight_args` (text) | The Guard runs it too (below); `preflight_args` adds flags, e.g. `--allow-dirty` on the Mac's shared checkout when the launcher has looked at what is dirty. |

Other args, as OtterGrind1's: `repo`, `work`, `mac_root`, `og2_root`
(`WORK/og2`), `notes_dir` (`WORK/og2-LABEL`), `loop_wt`, `remote`,
`merge_main` (true on a branch), `start`, `max_cycles` (12; smoke 1),
`freeze_only`, `prior_notes`, `approved_output_changes`, `deferred`,
`context`, `coauthor`, `model_light` (sonnet), `model_wait` (haiku),
`model_fix` (opus) and `effort_fix` (high; the script refuses max, xhigh
and ultra), `nightly` (`nightly-2026-10-31`), `wait_rounds`,
`freeze_wait_rounds`, `usage_pause_pct`, `usage_wait_checks`, `claim_hours`,
`max_agent_failures`, `launch` (the launch time, only to print the plan's
figures). There is no `fork_fixes` arg: the script refuses one.

## Before launch (the main session)

### On Bigfoot (`linux-og`, the recommended controller; decision 8)

1. The user makes sure the Mac has no farm-wide run or scheduled farm task
   between now and the hard stop (CLAUDE.md "Two controllers"); you cannot
   see the Mac's schedule.
2. Cut the run's branch from `origin/main` (one dated branch per run; spec
   §18):

   ```sh
   cd ~/git/backotter && git fetch origin && git switch -c og2/20261215 origin/main
   git push origin og2/20261215:refs/heads/og2/20261215
   ```

   `FARM_CLAIM_OWNER=linux-og` is exported in the shell that started Claude
   Code.
3. `testvm/ottergrind/preflight --owner linux-og --branch og2/20261215
   --hosts HOSTS --no-forks --og2` (Phase 2 adds `--og2`, which runs
   `testvm/og2/preflight-og2`; until then run `testvm/og2/preflight-og2
   --hosts GRIND_HOSTS` after it). Fix every FAIL first. `og2:host-check`
   FAILs when a grind host's `host-check` result is missing or older than 7
   days: run `testvm/og2/host-check` (OG2-1).
4. `mkdir -p ~/backotter-work/og2-LABEL/out` and start its `NOTES.md` with
   the inputs.
5. Launch the Workflow with `scriptPath: testvm/ottergrind/ottergrind2.js`:

   ```json
   {"label": "20261215", "claim_owner": "linux-og", "branch": "og2/20261215",
    "report_by": "2026-12-20T15:00:00Z", "round": "rel17"}
   ```

### On the Mac (`mac-main`, on `main`)

As above, without the branch: preflight with `--owner mac-main`, and
`handoff_ssh` is required (the address the forks' team copies the fork
items from):

```json
{"label": "r1", "claim_owner": "mac-main", "report_by": "2026-12-20T15:00:00Z",
 "round": "rel17", "handoff_ssh": "m@mac.local"}
```

### Then, on either

6. The watchdog, as OtterGrind1: `testvm/compare/wfwatch.sh RUN_DIR 20` in
   the background; exit 2 (STALL): inspect, resume with `resumeFromRunId`.
7. Tell the user to follow `NOTES_DIR/NOTES.md`.

## The script (testvm/ottergrind/ottergrind2.js)

1. **Guard.** Writes `out/budgets.json` and `out/lanes.json` when given;
   runs `preflight --owner LABEL --branch B --hosts H --no-forks [--og2]`
   and `testvm/og2/preflight-og2 --hosts GRIND_HOSTS` (a FAIL: nothing
   started); `farm-claim take` (purpose `OtterGrind2 LABEL until HARD_STOP`;
   refused: nothing started).
2. **Prove** (first cycle of a launch): `og2 prove --canary --host H --run
   og2-LABEL-prove`, two plants rotated per launch (spec §10), scripted and
   waited for. A miss stops the run before any grind; the claim is released.
3. **Cycles**, `c` from `start`:
   - **Start** (light): OtterGrind1's Start (claim, locks, batch beacons; on
     a branch the clean merge of `origin/main`, pushed; `loop-wt`; sync and
     reproject over the t2 and grind hosts), then the t2 net: cycle 1 a
     fresh BkoTest2All (unless `c1_fresh` is false), later cycles what is
     due, a smoke only `smoke_t2`. Then the grind, detached, from `loop-wt`:

     ```sh
     OG2_WORD=OtterGrind2 OG2_ROOT=... T2_MAC_ROOT=... nohup python3 testvm/ottergrind/t2-detached.py \
         ~/backotter-work/loop-wt/testvm/og2/og2 grind C --wall Wm --run og2-LABEL-cC \
         --hosts GRIND_HOSTS --after-net 20m --cutoff CUTOFF --sources S1,...,RM \
         [--budgets out/budgets.json] [--lanes out/lanes.json] [--tools ...] > out/cC-og2.log 2>&1 &
     echo "$! og2 out/cC-og2.log" >> out/cC.pids
     ```

     `og2 grind` is `og2 dispatch` plus collect, dedup and the run's `og2`
     ledger rows (held until Phase 2's FAMILIES line; `og2 ledger-flush
     RUN` writes them then). `OG2_WORD=OtterGrind2` names the run for the
     ledger.
   - **Wait**: OtterGrind1's waiters on `cN.pids` (t2 runs and the grind).
   - **Collect** (scripted): collect and dedup if the grind did not get
     that far, `out/cN-findings.tsv`, then `og2 bundle C --run RUN
     --max-bundles N [--last-cycle] --json > out/cN-bundles.json` (the
     regress tests are written by it, spec §5.6).
   - **Classify** (light): t2's non-PASS rows as OtterGrind1, plus kinds
     `output-change`, `known`, `user-fork` (a fork:\* or fork-root:\* gate
     FAIL, or any cell, caused in restic-bko or rustic-bko: one entry a
     cell, with the tool, its version and a `t2 explain` file); og2's
     bundles from the bundle list: it may merge two bundles of one cause
     or move a SIG out (flake, harness, upstream, infra, output-change,
     known, user-fork); never splits one, never writes a fork item.
   - **Triage** (background; the next cycle does not wait):
     - `user-fork`: `og2 fork-item --t2-row FAMILY:RUN:CELL --tool T
       --tool-version V --summary S --explain F` or `og2 fork-item SIG
       --summary S --evidence F`, scripted, no agent, no code change.
     - `output-change`: a user item. `upstream`, `known`, `unminimized`:
       recorded.
     - other t2 rows: OtterGrind1's fixers and review.
     - bundles: at most `max_bundles` start (regressed first, then asan,
       oom, panic, timeout, then by count); the rest wait one cycle, listed
       in NOTES.md; in the last cycle before the cutoff all start. One Opus
       High fixer per bundle, from its HANDOFF.md, with the three tasks of
       spec §5.6 and a holt-warm tag `OWNER-og2-bI-P` of its own. Two live
       bundles never name the same file (a bundle waits for the last one on
       its files, across cycles too). After each bundle commits, the sweep
       replay (`og2 replay --open --file FILE --bundle B --commit C
       --json`) marks closed SIGs; a later bundle whose SIGs are all closed
       starts no fixer.
   - **Review** (Opus High, read-only, only when a commit touches non-test
     holt/src or restore output): the cycle's small bundles (one parser
     file and its tests, only checks, errors or clamps, at most 60 diff
     lines, no `load`, no `unsafe`, no restore output) in batches of at
     most 4 or 240 diff lines; every other bundle a reviewer of its own.
     S1/S2: one refix and a second review; S1/S2 again is a user item.
4. **Close**: OtterGrind1's, plus that no grind is live and every fork item
   has its dir.
5. **Freeze** (not in a smoke): BkoTest2All as OtterGrind1 (no bin round:
   no fork was touched) and `og2 replay --all` beside it, family
   `og2-replay` in `freeze.pids`.
6. **Report**: `og2 fork-prompt` writes `NOTES_DIR/out/fork-items/PROMPT.md`
   (scripted); then REPORT.md: OtterGrind1's report, plus per source
   slot-hours, targets, coverage end points, SIGs found, fixed and open,
   bundles and those that waited, weak tests, the proofs, user items, and
   "For the forks' team" pointing to PROMPT.md. The S1-only run adds §17.1's
   data table; a smoke checks §17's exit criteria one by one. Then
   `farm-claim release`.

## Standing permissions and Never (spec §12)

Allowed without asking:
- commits on the run's branch: `main` on the Mac; `og2/<YYYYMMDD>` on
  Bigfoot, pushed after each commit, never `--force`;
- `sudo -n` on grind hosts for loop images, their mounts and kills of og2's
  own tools' pids; `--ram` guests and `--snapshot` fault guests on ports
  3600-3619; `/bkoscratch/og2/` and `/mnt/bko-ram/og2-*` under cmp-run.sh;
- plants in throwaway copies; fork items and `PROMPT.md` in the notes dir;
- holt corpus cases and og2 regression tests and fixtures.

Covered by the approval (the user's approval of the spec and their go for
each launch): og2's own bs2lib runs, S5's tiers and S4a's rescuer cases, as
family `og2` with `BS2_NO_LEDGER=1`; never a `bs2` row or word. Without the
go those sources are off (`sources`), never asked mid-run.

Only when the user says so: `git push` of main; promoting holt-bin or
bko-bin; rescue images; `vm-store push`; any other bs2 word or BackShot run;
spec §7.3's installs and any new fetch; restore-output changes (spec §9);
edits to hosts.json or other digest inputs. Fork items reach the forks' team
only by the user pasting `PROMPT.md`.

Never:
- any commit to restic, rustic or rustic_core, on either controller;
- a `vm-store publish` or a new guest, on either controller;
- fork fuzzing, overlays, plants, sanitizer, Miri or mutant runs, or a fork
  build; a change to a fork tree, binary or round;
- og2 code, shims or plant switches in committed holt or rescue sources;
- a vm-update, publish or in-place boot of debian13-stack; a resync or
  re-add of its own arrays; a dm table, md array, LVM VG or mount over a
  failing device on a host's kernel;
- a signal to a pid og2 did not start and record;
- a ledger row, finding, fork item or known SIG from a plant job;
- everything under OtterGrind1's Never ([ottergrind1.md](ottergrind1.md)).

## By hand (spec §8.8)

The same steps without the Workflow tool, for a short run or a stuck
workflow:
1. `testvm/ottergrind/farm-claim take --owner LABEL --hours 8 --purpose
   'OtterGrind2 RUN until HARD_STOP'`; refresh it at least every few hours.
2. `testvm/og2/og2 prove --canary --host H` (a miss: stop).
3. The due t2 words, detached from loop-wt ([ottergrind1.md](ottergrind1.md)
   "The script", Start).
4. `OG2_WORD=og2-grind testvm/og2/og2 grind C --wall 10h --hosts H,H
   --after-net 20m --cutoff CUTOFF` detached under t2-detached.py, its pid
   in `cN.pids` with family `og2`.
5. `testvm/ottergrind/t2-wait.sh cN.pids 520 GUARD`, repeated.
6. `og2 bundle C --run RUN --json`; classify by hand; one High subagent per
   bundle with the OG2 RULES (the script's `RULES` text) and its HANDOFF.md;
   `og2 fork-item` for every user-fork row; review as above.
7. Close, Freeze, Report as the script; `og2 fork-prompt --notes NOTES_DIR
   --label L --round R ...`; `farm-claim release`.

## Smoke runs and the S1-only run (spec §17)

A smoke is a 4-6 h workflow run holding the claim: `"smoke": true` (one
cycle of `cycle_hours` 5, no freeze), grinding on named hosts beside a small
net:

```json
{"label": "smoke0", "claim_owner": "linux-og", "branch": "og2/20261216",
 "report_by": "2026-12-16T20:00:00Z", "cutoff": "2026-12-16T19:00:00Z",
 "smoke": true, "sources": ["S1"], "grind_hosts": "cinqcent,copland,clementi",
 "smoke_t2": "GateTest2 stale; HoltTest2 with three cells on cinqcent, copland, clementi"}
```

Smoke 0 runs S1 alone (after milestone 0), smoke 1 milestone 1's sources
(no S3, S4b, S5, S6), smoke 2 all of them. A smoke's `cutoff` is given
explicitly (report_by - 13 h makes no sense for a 5 h run). Its report
checks §17's five exit criteria; a failed criterion is fixed and the smoke
rerun.

The S1-only run (OG2-15a, §17.1) is the first real run: after smoke 0
passed, on its own dated branch, two cycles:

```json
{"label": "s1-20261217", "claim_owner": "linux-og", "branch": "og2/20261217",
 "report_by": "2026-12-18T15:00:00Z", "sources": ["S1"], "max_cycles": 2}
```

With `sources: ["S1"]` and no `budgets`, the script writes §17.1's budget
(S1 130, RM 14, RMvm 0 slot-hours of the 144) and the report adds the data
table (per target, per cycle, per bundle, per host) that sets `max_bundles`,
the small-bundle limits and S1's lanes in the next spec rev. A failed verdict
stops milestone 1's farm work until the loop is fixed and OG2-15a rerun.

## Stop, pause and resume

As OtterGrind1, plus the grind: stop it only by TERM to the pid in
`~/backotter-work/og2/.lock-dispatch.json` (`testvm/og2/og2 stop` proves it
on Linux; on macOS, where it has no `/proc`, check `ps -o command= -p PID`
shows `og2 grind` or `og2 dispatch` and the lock's pid matches, then `kill
-TERM PID`). The dispatcher touches every host's stop file and exits once
its jobs end (at most 10 min). Never signal og2-host or its jobs. A relaunch
after a usage pause carries `canary_plants: 0` in `args_for_relaunch` (the
launch was proven); a relaunch after a stop is a new launch with a new
canary.

## Notes dir

`~/backotter-work/og2-LABEL/`: NOTES.md (per cycle, bundles that waited,
PAUSED/STOPPED), `out/` (`cN.pids`, `cN-*.log`, `cN-og2.log`,
`cN-findings.tsv`, `cN-bundles.json`, `cN-explain-*.txt`, `budgets.json`,
`prove.log`, `freeze.pids`, `fork-items/PROMPT.md`), REPORT.md. og2's store
is `~/backotter-work/og2/` (findings, bundles, fork items, runs, proofs).

## Two controllers

As OtterGrind1 (CLAUDE.md "Two controllers"): one farm-wide run at a time,
enforced by the farm claim. Neither controller makes a fork commit, so both
run the same loop. Bigfoot works on `og2/<YYYYMMDD>`: it merges `origin/main`
at each cycle start and before the freeze (clean merges only), pushes the
branch after each commit, and the Mac merges it back (`git merge --no-ff
origin/og2/DATE` under the commit lock, then reruns what the merge made due;
[ottergrind1.md](ottergrind1.md) "Merging the branch back"). Bigfoot's
findings store is merged into the Mac's with `og2 merge-findings DIR`, and
controller state with `merge-controller-state`, each with the user's OK.

## Testing the script

`python3 testvm/ottergrind/tests/test_ottergrind2.py` (needs node): `node
--check` of the script wrapped as the Workflow tool runs it (a bare `node
--check` refuses any workflow script: it has top-level `return`); the RULES
on `main` and `og2/<date>` say "No fork commits" and none of OtterGrind1's
fork, publish or guest grants; dry runs on a fake world
(`tests/og2-fixtures/harness.mjs`: stub farm-claim, preflight, og2 and t2
that only log, canned agents): a fork:rustic FAIL goes to `og2 fork-item`,
three small bundles to one reviewer and a large one to its own, an
overflow bundle closed by the sweep, `max_bundles`, batch limits, refix and
user item, a prove miss, smoke, the S1-only budget, and the grind's flags
against the real `og2 dispatch --dry`. No host is asked.

## Farm proofs that wait for Bigfoot

Everything below needs the farm (and so the farm claim, on Bigfoot as
`linux-og` unless the user says otherwise). None of it has run: each built
step was proven locally only. Run them in this order; a step's later rows
need the earlier ones.

| # | Step | Proof on the farm | Needs first | Done when | Status |
|---|---|---|---|---|---|
| 1 | OG2-1 | §7.3's installs (nightly on the grind hosts, Miri on chopin and cinqcent, cargo-fuzz and cargo-mutants), the one fetch, the fault-guest check (debian13-stack `--snapshot`: dm modules, `dmsetup targets`, mdadm, lvm, python3, a `snapshot=off` scratch disk across a QMP quit, QEMU's temp file and overlay allowance), ports 3600-3619; `testvm/og2/host-check` | the user's OK of the install list; OtterGrind1 not holding the claim | host-check green and `~/backotter-work/og2/host-check/HOST.json` per grind host; `cargo +nightly-2026-10-31 fuzz --version`; `cargo miri --version` on chopin and cinqcent; an offline fuzz-workspace build; the pinned vm-store object unchanged; cargo-fuzz `panic=abort` and `fuzz_mutator!` checked | waiting |
| 2 | Phase 2 | the held commits of `testvm/og2/phase2/` (FAMILIES with gate:selftest's og2 lines, the preflight `--og2` diff, the janitor rows and `fails` diff), on main (merged by the Mac) before any sync reaches hosts with og2 dirs; then `og2 ledger-flush RUN` for held rows | row 1 | t2 self-test green; `preflight --og2` runs preflight-og2; `janitor plan` classifies every og2 path | waiting |
| 3 | OG2-2 | a live `og2 dispatch` under both lane states (narrow with the net live, wide idle): og2-wt pushed, lanes respected, stop files, TERM | rows 1-2 | seen in smoke 0 (criteria 4 and 5) | waiting |
| 4 | OG2-3 | `og2 prove --host H` of a patch plant and of a wrapper plant under `sudo -n`; the copy cleaned up | row 1 | both found, `proofs.jsonl` rows, no copy left | waiting |
| 5 | OG2-13 (S1) | S1's plants (OG2-4: GPT entry size, JSON depth, FileSource short read, KNOWN survival, shell_quote, mountinfo, holt overlay, secrets, rescue ESC, rescue overlay) each found within budget | rows 1, 4 | every S1 row of spec §10 found, in proofs.jsonl and NOTES | waiting |
| 6 | OG2-11a | regress, replay, bundle and the sweep on two plant findings in plant copies on a grind host (if its local proof did not cover the host side) | row 5 | as OG2-11a's proof | waiting |
| 7 | OG2-12 | a real workflow run of ottergrind2.js: claim, preflight `--og2`, the canary, the net, the grind, collect, bundles, fixers, review, fork items, report, claim released | rows 1-5 | smoke 0's report (row 8) | waiting |
| 8 | OG2-14 smoke 0 | §17: S1 alone, 8 targets 30 min each then every other target 15 min, beside `GateTest2 stale` and three HoltTest2 cells on cinqcent, copland, clementi | rows 1-7 | all five exit criteria of §17 (criterion 3 for t2 fork rows only) | waiting |
| 9 | OG2-15a | the S1-only run (§17.1): `sources: ["S1"]`, `max_cycles` 2, freeze and REPORT.md with its data table | row 8 | the report's verdict and data table; then the spec rev with `max_bundles`, small-bundle limits and S1's lanes | waiting |
| 10 | OG2-16 | the `rescue` and `og2:replay` gate layers in layers.json on the run's branch; each FAILs in a plant copy; a GateTest2 run of the two PASSes on the head | row 9 | t2 self-test green; GateTest2 PASS | waiting |
| 11 | OG2-13 (milestone 1) | the plants of OG2-5 (S2 rows but P7 md/LVM), OG2-7 (EIO zero-fill, md `raid_disks`, LVM extent size, restore done early, any-exit-is-success, failed mkfs ignored; overlay past D ends the guest; no dm device, og2 QEMU or scratch disk after 100 jobs), OG2-11b (a wrapper plant's fork item and PROMPT.md) | rows 1-2 | every milestone-1 row of §10 found | waiting |
| 12 | OG2-14 smoke 1 | milestone 1's sources (no S3, S4b, S5, S6) | row 11 | §17's exit criteria | waiting |
| 13 | OG2-13 (milestone 2) | the plants of OG2-6 (FreeBSD extattr, omnios ACL, Linux ACL wrappers), OG2-8 (pack-truncating, exit-swallowing, exit-3, flaky errors and drops, rule 5; no loop device or mount after 100 jobs), OG2-9 (unaligned start, ext4 `-b` dropped, fit by under 1 MiB), OG2-10 (lzma `get_unchecked`, racy counter, luksfetch weak test, weak-commit) | rows 1-2 | every milestone-2 row of §10 found | waiting |
| 14 | OG2-14 smoke 2 | every source; `lanes` and `budgets` set from it | row 13 | §17's exit criteria | waiting |
| 15 | OG2-15 | the first multi-day OtterGrind2 with every source | row 14 | the report's verdict | waiting |
