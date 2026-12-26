# OtterGrind2

OtterGrind2 is OtterGrind1's successor: a multi-day, unattended find-and-fix
loop on the farm. Test2 is still the net, started first each cycle; beside
it og2 grinds for obscure bugs (fuzzing and the other sources of the spec),
deduplicates and minimizes what it finds, writes a failing regression test,
and a High fixer per bundle fixes it. It ends with a freeze (a fresh
BkoTest2All, `og2 replay --all` and the VM kinds' replays) on one frozen
head and a final report.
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
| Sources | `sources` (default `["S1","S2","S3","S4","S5","S6"]`) | A source or a budget item: `S2bb`, `S3bb`, `S4a`, `S4bbb` name one half of a source (smoke 1 is `["S1","S2","S4a"]`). `["S1"]` is the S1-only run (§17.1). Replay and minimize (`RM`, `RMvm`) always run. |
| Budgets | `budgets` (an object `{item: slot-hours}`) | Default og2's (spec §8.5); with `sources: ["S1"]` §17.1's `{"S1":130,"RM":14,"RMvm":0}`. Items: S1 S2 S2bb S3bb S4a S4bbb S5 S6 RM RMvm. These are cycle 1's; og2 rebalances the later cycles itself (below). |
| Lanes | `lanes` (an object, og2's lanes JSON) | Default og2's table (spec §7.1). |
| Cycle | `cycle_hours` (12; smoke 5), `grind_hours` (cycle_hours - 2) | The grind window `W` of a cycle is min(grind_hours, cutoff - now - 30 min); under 30 min no grind. |
| Bundles | `max_bundles` (12) | The runaway guard (spec §5.6). |
| Canary | `canary_plants` (2; 0 skips the prove, only when the user says so) | `og2 prove --canary` before the first cycle of a launch. `prove_host` (default: the grind hosts: `og2 prove` takes `pick-host`'s best). |
| Bin round | `round` (default: the promoted round), `tools` (`restic=ABS,rustic=ABS`), `tool_versions` | The `[bb]` sources need `tools`, the round's binaries by absolute path. Never rebuilt or promoted. |
| Cycle 1 | `c1_fresh` (default true; false for smoke) | Decision 9: set false when an OtterGrind1 freeze PASSed on the same head within 3 days; cycle 1 then runs only what is due. |
| Smoke | `smoke` (false), `smoke_t2` (text) | §17: one cycle, no freeze; `smoke_t2` names the net words beside it (e.g. `GateTest2 stale` and three HoltTest2 cells). |
| Preflight | `preflight` (true), `preflight_args` (text) | The Guard runs it too (below); `preflight_args` adds flags, e.g. `--allow-dirty` on the Mac's shared checkout when the launcher has looked at what is dirty. |

Other args, as OtterGrind1's: `repo`, `work`, `mac_root`, `og2_root`
(`WORK/og2`), `notes_dir` (`WORK/og2-LABEL`), `loop_wt`, `remote`,
`merge_main` (true on a branch), `start`, `max_cycles` (12; smoke 1),
`freeze_only`, `prior_notes`, `approved_output_changes`, `deferred`,
`context`, `coauthor`, `model_light`, `model_wait` and `model_fix`
(all opus), `effort_light` and `effort_fix` (both high; the script refuses
max, xhigh and ultra), `nightly` (`nightly-2026-10-31`), `wait_rounds`,
`freeze_wait_rounds`, `usage_pause_pct`, `usage_wait_checks`, `claim_hours`,
`max_agent_failures`, `retry_pause_s` (300: before a dead agent's second
start), `minimize_wall_min` (40), `stop_test` (true in a smoke), `launch` (the launch time, only to print the plan's
figures). There is no `fork_fixes` arg: the script refuses one.

Every agent runs as Opus at High effort (user, 2026-12-22): `model_fix` and
`effort_fix` set the fixers, reviewers, freeze start and report;
`model_light` (Start, Classify, lines review, stop, Close), `model_wait`
(waiters, scripted commands, the usage check) and `effort_light` (both
groups) set the rest.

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
   days: run `testvm/og2/host-check` (see "Farm proofs" 1). `scratch:HOST`
   FAILs when a t2 host has less free on `/bkoscratch` than t2's own
   preflight wants (t2 would refuse every run that names it): free some, or
   leave the host out of `--hosts` and the workflow's `hosts`.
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
2. **Prove** (first cycle of a launch): `og2 prove --canary --host
   GRIND_HOSTS --run og2-LABEL-prove-STAMP` (og2 takes pick-host's best for
   the plants' room, D 3 M 5; a fuzz plant's builds live in its RAM dir, not
   on the SSD), two plants rotated per launch (spec §10),
   scripted and waited for. STAMP is the UTC time: the rotation counts the
   canary runs in `proofs.jsonl`, so each launch needs a run of its own. A
   miss stops the run before any grind; the claim is released.
3. **Cycles**, `c` from `start`:
   - **Start** (Opus High): OtterGrind1's Start (claim, locks, batch beacons; on
     a branch the clean merge of `origin/main`, pushed; `loop-wt`; sync and
     reproject over the t2 and grind hosts), then the t2 net: cycle 1 a
     fresh BkoTest2All (unless `c1_fresh` is false), later cycles what is
     due, a smoke only `smoke_t2`. Then the grind, detached, from `loop-wt`:

     ```sh
     cd ~/backotter-work/loop-wt && OG2_WORD=OtterGrind2 OG2_ROOT=... T2_MAC_ROOT=... \
         python3 testvm/ottergrind/t2-detached.py --run out/cC.pids og2 out/cC-og2.log \
         ~/backotter-work/loop-wt/testvm/og2/og2 grind C --wall Wm --run og2-LABEL-cC \
         --hosts GRIND_HOSTS --after-net 20m --cutoff CUTOFF --sources S1,...,RM \
         [--budgets out/budgets.json] [--lanes out/lanes.json] [--tools ...] \
         [--tool-versions ...]
     ```

     The call returns at once; `--run` writes "PID og2 LOG" to `cC.pids` with
     the grind's own pid (the one in `.lock-dispatch.json`). `$!` after a
     `... &` can be a wrapper's pid instead, when the shell has job control
     (smoke 0). The t2 runs start the same way.

     A net run refused in t2's preflight for one host (`t2: preflight
     refuses: HOST: why`; t2 then starts nothing on any host) is started
     again at once on the hosts that pass. The dropped host is named in
     NOTES.md, in the result (`dropped`) and in the report; the net is never
     left out for it. A smoke keeps at least two grind hosts among the net's
     hosts, or says that its net is short.

     `--after-net 20m` waits for the first host job of each live t2 run. The
     log and `runs/RUN/dispatch.json`'s `net` (`og2 status` prints it) say
     what it saw: `started`; `part` (some started, the others ended without a
     host job); `ended` (all did: no net ran); `none` (no t2 run was live:
     none was wanted, or it ended before the grind looked); `waited-out`.
     With `none` or `ended` the grind goes on at once.

     `og2 grind` is `og2 dispatch` plus collect, dedup and the run's `og2`
     ledger rows (held until Phase 2's FAMILIES line; `og2 ledger-flush
     RUN` writes them then). `OG2_WORD=OtterGrind2` names the run for the
     ledger.

     The budgets rebalance by themselves (spec §8.5): each cycle's grind
     starts from the budgets the previous cycle of the launch used
     (`OG2_ROOT/runs/og2-LABEL-cN/budgets.json`, written by the live
     dispatch) and moves shares by the items' new SIGs (dedup's
     `new-sigs.json`) over the earlier cycles. The script passes no flag
     for it; `og2 grind ... --no-rebalance` keeps the budgets as given (by
     hand, or to compare). A run not named `PREFIX-cN` (the freeze's
     `og2-LABEL-freeze`) has no history and keeps its budget.
     A job that ends before its wall gives the rest of its share back (spec
     §8.5 "Charge"): the window fills up again, and `used` in
     `runs/RUN/dispatch.json` is real use. A minimize job starts only when a
     SIG was waiting at the dispatch's start (open or regressed, from S1,
     with an input and no `min.json`: `og2 dispatch` says "N SIG(s) staged
     for minimize jobs"); this window's finds are minimized right after it
     (Collect).

     Each host's first job of a window is a build job (class `build`, D 0.5
     M 5: one rustc of holt in the fuzz build takes 4.9 GiB, whatever cargo's
     `-j`); its other lanes start when that has ended, seconds when the
     builds are warm. So no build goes to zram under a fuzz job's M 2.5.

     When the net goes live, every host is brought down to its narrow lane at
     once (the small ones to nothing): waiting jobs leave and running ones
     over the lane are told to end, but for those within 5 min of their end.
     Their time is given back.
   - **Wait**: OtterGrind1's waiters on `cN.pids` (t2 runs and the grind).
   - **Collect** (scripted), in this order:
     1. collect and dedup if the grind did not get that far,
        `out/cN-findings.tsv`;
     2. in a smoke (or with `stop_test`), `og2 stop-test C --run RUN`: a
        short S1 dispatch of its own (run `RUNstop`) on every grind host,
        TERMed in mid-run; it measures when each host's last job ended
        (limit 3 min), then looks on all six grind hosts for loop and dm devices,
        mounts, og2 processes, `/mnt/bko-ram/og2-*` and what `janitor host
        plan` does not classify. `runs/RUNstop/stop-test.json`,
        `out/cN-stop-test.log`. About 10 min;
     3. the minimize window, `og2 minimize C --run RUN --wall 40m
        [--last-cycle]`: each open finding without a result gets a job of
        its own (runs `RUNm1`, and `RUNm2` for what the first left): the raw
        input replayed 3 times, `cargo fuzz tmin` (20 min at most), the
        small one replayed 3 times. It ends with its last job, and starts
        nothing when nothing waits. 0/3 is `flaky`, or `fixed` when a later
        commit than the finding's was replayed. `--last-cycle` marks what is
        left `unminimized`;
     4. `og2 bundle C --run RUN --max-bundles N [--last-cycle] [--fresh]
        --json > out/cN-bundles.json` (the regress tests are written by it,
        spec §5.6). `--fresh`, in a launch's first cycle, lets go the bundles
        an earlier launch left live. A SIG whose test passes on the head is
        marked fixed, not offered;
     5. `og2 findings --run RUN > out/cN-verdicts.txt`: each finding's
        status, minimized input or mark, replays and regress test; `NO` and
        exit 1 when one lacks a verdict.
   - **Classify** (Opus High): t2's non-PASS rows as OtterGrind1, plus kinds
     `output-change`, `known`, `user-fork` (a fork:\* or fork-root:\* gate
     FAIL, or any cell, caused in restic-bko or rustic-bko: one entry a
     cell, with the tool, its version and a `t2 explain` file); og2's
     bundles from the bundle list: it may merge two bundles of one cause
     or move a SIG out (flake, harness, upstream, infra, output-change,
     known, user-fork); never splits one, never writes a fork item.
   - **Triage** (background; the next cycle does not wait):
     - `user-fork`: `og2 fork-item --t2-row FAMILY:RUN:CELL --tool T
       --tool-version V --round R --summary S --explain F` or `og2
       fork-item SIG --round R --summary S --evidence F`, scripted, no
       agent, no code change. `--round` is one of the item's must-have
       fields: without it the item is incomplete (the t2-row form exits 1).
     - `output-change`: a user item, marked in the store too (`og2 user-item
       SIG... --why TEXT [--patch FILE]`): it stays open, is reported, and
       is never bundled again until `og2 user-item SIG --reopen`. `upstream`, `known`, `unminimized`:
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
       starts no fixer. A bundle whose fixer committed nothing or died is
       closed (`og2 bundle-done`), so that its SIGs are offered again. A
       weak-test bundle (a surviving mutant) gets the
       test only, then `og2 check-weak COMMIT`.
   - **Review** (Opus High, read-only, only when a commit touches non-test
     holt/src or restore output): the cycle's small bundles (one parser
     file and its tests, only checks, errors or clamps, at most 60 diff
     lines, no `load`, no `unsafe`, no restore output) in batches of at
     most 4 or 240 diff lines; every other bundle a reviewer of its own.
     S1/S2: one refix and a second review; S1/S2 again is a user item.
   - **An agent that dies** (an API error; smoke 0 lost two fixers): the
     script waits `retry_pause_s` (300 s) in a scripted sleep and starts it
     once more, told to look first at what the dead one left uncommitted,
     committed or running. Waiters and usage checks are not started again
     (their loops go on). A scripted command is started once a launch, so a
     second agent only waits for it. `died` in the result, NOTES.md and the
     report list every such agent. An agent you skip counts as one too.
4. **Close**: OtterGrind1's, plus that no grind is live and every fork item
   has its dir.
5. **Freeze** (not in a smoke): BkoTest2All as OtterGrind1 (no bin round:
   no fork was touched), and beside it og2's replay of every SIG (spec
   §8.4), in two parts:
   - `og2 replay --all` on the controller, from loop-wt: the in-process and
     host kinds. Family `og2-replay` in `freeze.pids`.
   - The VM kinds (fault guest, rescuer): `og2-fault-guest vm-queue
     --freeze on` (the next stage takes every VM SIG, no cap), then a grind
     of RMvm alone, run `og2-LABEL-freeze`, family `og2` in `freeze.pids`:

     ```sh
     og2 grind C --wall Wm --run og2-LABEL-freeze --hosts cinqcent --after-net 20m \
         --cutoff REPORT_BY-90min --sources RM --budgets out/freeze-vm-budgets.json  # {"RMvm": 20}
     ```

     W is min(6 h, report_by - 2 h - now). The VM jobs run one at a time
     in cinqcent's narrow lane while BkoTest2All runs (that lane holds one
     VM job; og2lib/lanes.py), each 60 min, each given the next slice of
     queued SIGs (6 fault-guest or 3 rescuer cases), until RMvm's share is
     spent. The budget: og2 grind scales a budget by W / 10 h, and a VM
     job holds 2 slots, so one VM job for the whole wall is 2 x W
     slot-hours = 20 x W / 10 h. So `{"RMvm": 20}` fits any W; at 6 h it is
     12 slot-hours, 6 guest-hours, about 36 fault-guest cases. With no
     cinqcent among the grind hosts the grind takes them all (then VM jobs
     run only in idle lanes). No VM SIG waiting: no grind. The spec's
     second phase, every idle lane in the gap between BkoTest2All's end and
     report_by - 2 h, is not scripted; the report lists the VM SIGs left
     out.
6. **Report**: `og2 fork-prompt` writes `NOTES_DIR/out/fork-items/PROMPT.md`
   (scripted). It names the fork builds' versions from `--restic-ver` and
   `--rustic-ver` when given; the script gives neither, so they come from
   the items' READMEs (their `tool` lines). Then, scripted: `out/slot-hours.tsv` (each og2 run's
   slot-hours per budget item, from its `runs/RUN/dispatch.json`),
   `out/net.tsv` (each grind's `net` from there: which t2 runs had host jobs
   when it began),
   `out/fuzz-table.json` (`og2 fuzz-table --json`: S1's targets, their
   slot-hours and the hours of them really fuzzed, restarts, jobs that
   ended early, coverage end points, new SIGs per window, known-site hits),
   `out/freeze-vm-queue.txt` (the VM SIGs the freeze had to replay), and
   `og2-fault-guest vm-queue --freeze off`. Then REPORT.md: OtterGrind1's
   report, plus per source slot-hours, targets, coverage end points (S1
   only), SIGs found, fixed and open, bundles and those that waited, weak
   tests, the proofs, user items, and "For the forks' team" pointing to
   PROMPT.md. The S1-only run adds §17.1's data table; a smoke checks §17's
   exit criteria one by one. Then `farm-claim release`, whose exit code and
   the `farm-claim show` after it are added to REPORT.md and NOTES.md under
   "The farm claim after the run" (`out/claim.log` has the refreshes).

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
2. `testvm/og2/og2 prove --canary --host H,H` (a miss: stop).
3. The due t2 words, detached from loop-wt ([ottergrind1.md](ottergrind1.md)
   "The script", Start).
4. `OG2_WORD=og2-grind testvm/og2/og2 grind C --wall 10h --hosts H,H
   --after-net 20m --cutoff CUTOFF [--sources ...] [--budgets F]` under
   `t2-detached.py --run cN.pids og2 LOG`, which puts its pid in `cN.pids`. Try the
   flags first with `og2 dispatch C --dry` (same flags, plus `--net live`
   or `--net idle`): it plans the window and asks no host.
5. `testvm/ottergrind/t2-wait.sh cN.pids 520 GUARD`, repeated.
6. `og2 minimize C --run RUN --hosts H,H` (a smoke: `og2 stop-test C --run
   RUN --hosts H,H` before it), then `og2 bundle C --run RUN --json` (add
   `--fresh` in the first cycle), `og2 findings --run RUN`; classify by hand; one High subagent per
   bundle with the OG2 RULES (the script's `RULES` text) and its HANDOFF.md;
   `og2 fork-item` for every user-fork row; review as above.
7. Close, Freeze, Report as the script (the freeze: `og2 replay --all`,
   and `og2-fault-guest vm-queue --freeze on` before the RMvm grind, `--freeze
   off` after it); `og2 fuzz-table`; `og2 fork-prompt --notes NOTES_DIR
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
(`"sources": ["S1","S2","S4a"]`: no S3, S4b, S5, S6), smoke 2 all of them;
smoke 1 and 2 need `tools` for the `[bb]` items. A smoke's `cutoff` is given
explicitly (report_by - 13 h makes no sense for a 5 h run). Its report
checks §17's five exit criteria; a failed criterion is fixed and the smoke
rerun. What each rests on:

| # | Evidence |
|---|---|
| 1 | `out/prove.log`, the runs' `results.jsonl`, `out/cN-verdicts.txt` (`og2 findings`, the stop test's finds included) |
| 2 | a bundle's regress test before and after its fix commit, `og2 replay` |
| 3 | `og2 fork-prompt`, the pinned object's size and mtime |
| 4 | `testvm/compare/wear-report.py` by `og2:` tag on each host; "swap rule" is t2's own (testvm/test2/README.md, `HostHolds`: more than 1 GiB swapped out to a real disk in 10 min, zram not counted, holds the host): a `swap rule:` note in a t2 report; cmp-run.sh's wait lines |
| 5 | `runs/RUNstop/stop-test.json`, `out/claim.log`, REPORT.md's last section |

The fixers' cargo builds are tagged `holt-warm:TAG`, not `og2:`; the report
gives them as a figure of their own.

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
its jobs end (at most 10 min). Never signal og2-host or its jobs. A run
stopped during the freeze leaves the freeze mark on: run
`testvm/og2/og2-fault-guest vm-queue --freeze off` before the next run, or
its first window stages every VM SIG. A relaunch
after a usage pause carries `canary_plants: 0` in `args_for_relaunch` (the
launch was proven); a relaunch after a stop is a new launch with a new
canary.

## Notes dir

`~/backotter-work/og2-LABEL/`: NOTES.md (per cycle, bundles that waited,
PAUSED/STOPPED), `out/` (`cN.pids`, `cN-*.log`, `cN-og2.log`,
`cN-findings.tsv`, `cN-bundles.json`, `cN-verdicts.txt`, `cN-stop-test.log`,
`cN-minimize.log`, `cN-bundle.log`, `user-item-BUNDLE.patch`, `launch.stamp`,
`claim.log`, `cN-explain-*.txt`, `budgets.json`,
`prove.log`, `freeze.pids`, `freeze-og2-replay.log`, `freeze-og2-vm.log`,
`freeze-vm-budgets.json`, `freeze-vm-queue.txt`, `slot-hours.tsv`, `net.tsv`,
`fuzz-table.json`, `fork-items/PROMPT.md`), REPORT.md. og2's store is
`~/backotter-work/og2/` (findings, bundles, fork items, runs, proofs, and
`vm-replay-freeze.json`, the freeze's mark, while it is on).

## Two controllers

As OtterGrind1 (CLAUDE.md "Two controllers"): one farm-wide run at a time,
enforced by the farm claim. Neither controller makes a fork commit, so both
run the same loop. Bigfoot works on `og2/<YYYYMMDD>`: it merges `origin/main`
at each cycle start and before the freeze (clean merges only), pushes the
branch after each commit, and the Mac or Bigfoot merges it back (`git merge --no-ff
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
that only log, canned agents): a fork:rustic FAIL goes to `og2 fork-item`
(with `--round`), three small bundles to one reviewer and a large one to
its own, an overflow bundle closed by the sweep, `max_bundles`, batch
limits, refix and user item, a prove miss, smoke, the S1-only budget,
budget items as sources, the freeze's VM replay shell (run against stubs),
the report's slot-hours, a dead agent's second start, the user items' marks,
the minimize window and the stop test, the release in the report, and the cycles' and the freeze's grind flags
against the real `og2 dispatch --dry`. No host is asked.

## Farm proofs that wait for Bigfoot

Everything below needs the farm, and so the farm claim: on Bigfoot as
`linux-og`, on its `og2/<YYYYMMDD>` branch, unless the user says otherwise.
None of it has run: each step was built and proven on the Mac only. Sync the
branch head first, holding the claim (`FARM_CLAIM_OWNER=linux-og
testvm/sync-hosts.sh HOST...`). `og2 dispatch` and `og2 prove` make
`~/backotter-work/og2-wt` on the hosts; host-side commands run from there.
`ABS` stands for the round's binaries by absolute path
(`restic=ROUND/bin/linux/restic-bko,rustic=ROUND/bin/linux/rustic-bko`),
`H` for a grind host. Run the sections in this order: a later one needs the
earlier ones. Note each one in NOTES with the date when it is done.

### 1. OG2-1: installs, the fetch, vendor, go mod

Needs the user's OK of the install list, and OtterGrind1 not holding the
claim. One host at a time, no t2 run live on it.

1. Spec §7.3's installs: nightly-2026-10-31 on the grind hosts; Miri,
   rust-src and llvm-tools on chopin and cinqcent; cargo-fuzz and
   cargo-mutants (`cargo +1.94.1 install --locked`).
2. The fuzz vendor dir: `testvm/og2/fuzz/og2-fuzz vendor-dir` prints it.
   `cargo vendor` into it on Chopin, then rsync it to each grind host.
3. og2-plant's Go modules, on Chopin: `cd testvm/og2/og2-plant &&
   GOMODCACHE=/bkoscratch/og2/cache/gomod GOFLAGS=-mod=mod go mod download
   golang.org/x/sys && GOMODCACHE=/bkoscratch/og2/cache/gomod go mod tidy`.
   Commit `go.sum` on the branch.
4. The fault-guest check, once, on cinqcent or a small host (never
   chopin), the branch head synced there first: `testvm/og2/host-check
   fault-guest HOST [--holt BIN]`. It starts `host-check fault-guest-here`
   on HOST detached under `cmp-run.sh --reserve 5 3`
   (`WEAR_TAG=og2:og2-1:faultguest`, as m) and polls it (`--wait`, 2 h). In
   `/mnt/bko-ram/og2-og2-1-faultguest` it boots debian13-stack `vm-run
   --snapshot` through console-boot.py (og2-fault-guest's own path): dm
   modules, `dmsetup targets` (error and linear missing: FAIL; flakey, dust
   or delay missing: WARN, their rows dropped), `lvm version`, `mdadm
   --version`, `python3 --version`; a 16 MiB pattern on a `snapshot=off`
   scratch disk, QMP quit, a second boot reads it back; QEMU's temp file
   (O_TMPFILE, unlinked or linked) and its bytes after a boot, and after
   one `dump.failing-disk` case when `--holt BIN` names a bko-holt on HOST
   (without it: after the second boot only; past 1.5 GiB: WARN, raise the
   allowance); the pinned vm-store object and the cache image's size and
   mtime unchanged. It always takes the guest down and removes its RAM dir.
   Result: `~/backotter-work/og2/host-check/fault-guest.json` on the
   controller (the host's result, exit and log:
   `/bkoscratch/og2/host-check/fault-guest-STAMP/`).
5. `testvm/og2/host-check [--hosts H,...] [--json]` (default: the six grind
   hosts), read-only: per host a PASS, WARN or FAIL line for the nightly
   with llvm-tools (Miri and rust-src on chopin and cinqcent), 1.94.1,
   `cargo fuzz --version`, `cargo mutants --version`, the fuzz vendor dir
   (non-empty), Go go1.26.10, og2-plant's GOMODCACHE (WARN only: S3
   withheld), ports 3600-3619, `sudo -n true`, `/mnt/bko-ram`, the kernel,
   and on fault-guest hosts step 4's `fault-guest.json` (missing, red or
   older than 7 days: WARN, the fault-guest units withheld). Writes
   `~/backotter-work/og2/host-check/HOST.json` (`ok`, `fails`, `warns`,
   `sources`: the §8.5 items it passed, `withheld`, `versions`). Exit 0 all
   green, 1 a FAIL, 2 bad usage, 3 an ssh or harness error. Run step 4
   first so the fault-guest hosts get their S4 sources.

Done when: `~/backotter-work/og2/host-check/HOST.json` says `ok` for each
grind host; `cargo +nightly-2026-10-31 fuzz --version` works; `cargo miri
--version` works on chopin and cinqcent.

### 2. Phase 2's held commits

The edits in `testvm/og2/phase2/` (its README.md): FAMILIES with
gate:selftest's og2 lines, the preflight `--og2` diff, the janitor rows and
the `fails` diff. They go on main (the Mac or Bigfoot merges them) before any sync
reaches hosts with og2 dirs. Then `og2 ledger-flush RUN` for each run's held
rows.

Done when: `t2 self-test` is green; `preflight --og2` runs preflight-og2;
`janitor plan` classifies every og2 path.

### 3. The leftover on chopin

An OG2-11a unit test (fixed in 8f505d04) started a real job twice on
2026-12-17, about 09:52Z and 10:02Z: run `og2-20261217-c1`, job
`replay-replay.host-001`, on chopin under `cmp-run.sh --reserve 3 2`. The
dispatchers were killed by pid. Its dir
`chopin:/bkoscratch/og2/runs/og2-20261217-c1/replay-replay.host-001`
(job.json, launcher.{pid,exit,log}; launcher pid 1545265, not running as of
2026-12-21). Check that nothing of it runs, then remove the dir with the
user's OK. Never reuse that run name. Do this before any og2 job runs on
chopin. **Done 2026-12-21** (the user's OK): the pid was not running;
`/bkoscratch/og2/runs/og2-20261217-c1` removed.

### 4. Milestone 0: S1, the loop, the first run

1. The S1 fuzz build, offline, on one host: `OG2_TREE=~/backotter-work/og2-wt
   CARGO_TARGET_DIR=/bkoscratch/og2/warm/fuzz-nightly-2026-10-31
   ~/backotter-work/og2-wt/testvm/og2/fuzz/og2-fuzz build holt`, then `build
   rescue`. Check whether cargo-fuzz builds with `panic=abort`; if so, known
   panics need -fork mode: commit `testvm/og2/fuzz/fork.conf`. Check
   `fuzz_mutator!`'s signature in the vendored libfuzzer-sys.
2. S1's plants (OG2-4, OG2-13): `testvm/og2/og2 prove s1-gpt-entry-size
   s1-json-depth s1-filesource-short-read s1-known-survival s1-shell-quote
   s1-mountinfo s1-holt-overlay-udev s1-secrets s1-rescue-esc
   s1-rescue-overlay --host cinqcent`. Done when each is found, with its
   `proofs.jsonl` row. A proof ends at its plant's finding; "also found: SIG"
   names what else it met on the way (a real bug, or the plant's knock-on:
   look at it).
3. OG2-3 on the farm: a patch plant (step 2) and a wrapper plant under
   `sudo -n` (`s2-p8-xattr-empty`, section 5 step 1); no plant copy left.
4. The canary: `testvm/og2/og2 prove --canary --host cinqcent`. It has no
   count flag: it always proves two plants.
5. OG2-11a's host side: real replay and minimize host jobs (`og2-fuzz
   tmin`, 3 replays), a live dispatch with the work hook, collect and absorb
   from real hosts. holt's lib tests do not compile on macOS, so the
   plant-copy proof runs on a Linux build host: `cd testvm/og2/tests &&
   OG2_CARGO=1 python3 -m unittest test_og2_regress_cargo`.
6. A short hand grind: `testvm/og2/og2 grind 1 --wall 60m --run
   og2-smoke-c1 --hosts cinqcent,copland,clementi --sources S1,RM`, then
   `og2 fuzz-table`. Check that the corpus reached chopin (the master).
   A fuzz job goes on after a finding until its wall (spec §4.1 "After a
   finding"). One that ended early says why in `artifacts/fuzz.json`
   (`ended_by`): `repeat` is one bug, its SIG named, that stops the target at
   every start and that the hook can't survive; fix it first, the target
   finds little until then.
7. OG2-2 live: `og2 dispatch` in both lane states (narrow with the net
   live, wide idle): og2-wt pushed, lanes kept, stop files, TERM. Smoke 0
   shows it (criteria 4 and 5).
8. Smoke 0 (OG2-14; the first workflow run of ottergrind2.js, OG2-12): the
   JSON in "Smoke runs" above. Done when all five exit criteria of spec §17
   hold (criterion 3 for t2 fork rows only).
9. OG2-15a, the S1-only run (§17.1): `sources: ["S1"]`, `max_cycles` 2,
   with its freeze and REPORT.md. Done when the report has its verdict and
   data table; then the spec rev sets `max_bundles`, the small-bundle limits
   and S1's lanes. A failed verdict stops milestone 1's farm work.
10. OG2-16 (built after OG2-15a): the `og2:replay` gate layer in
    layers.json on the branch (the `rescue` layer is in it since
    2026-12-23). `og2:replay` also runs the
    fixtures only a fuzz build shows, in the fuzz build (user, 2026-12-22;
    spec decision 21). Each of the two FAILs in a plant copy; a GateTest2
    run of them PASSes on the head; `t2 self-test` stays green.

### 5. Milestone 1: S2, S4a, OG2-11b

1. S2's wrapper plants, each with a fork item (OG2-5, OG2-11b):
   `testvm/og2/og2 prove s2-p8-xattr-empty --host H --tools ABS`, and the
   same for `s2-p9-mtime-nsec`. Done when each is found, its fork item is
   in the prove store, and its PROMPT.md passes §15's check.
2. S2's other plants: `testvm/og2/og2 prove s2-p1-json-del
   s2-p2-unbase64-pad s2-p3-shell-quote s2-p4-udev-space s2-p5-tz-lastweek
   s2-p6-gpt-crc127 s2-p7-ext-label --host H`. p1, p2 and p4 are fuzz jobs;
   p3, p5, p6 and p7 are prop jobs.
3. A real S2 and S2bb dispatch: loop images under `sudo -n`, glibc's TZ,
   sfdisk and sgdisk, the mkfs tools; bb.P8 and P9 over ext4, xfs and
   btrfs. On the Mac, P5 showed 3 differences with macOS libc (the DST wrap
   at t=-1, the southern J-day rule, signed /+10 transition times). Only
   glibc on the farm shows whether they are real.
4. One fault-guest job (OG2-7): `testvm/og2/og2 dispatch 1 --classes
   faultguest --wall 1h --hosts H`. In KEEP/faultguest.json `left` is [],
   `qemu_left` null, `scratch_left` [] and `harness` null; serial.log shows
   the console passphrase.
5. 100 fault-guest jobs. After each: `sudo -n dmsetup ls | grep og2-` is
   empty, no og2 QEMU runs (the qmp pids in KEEP/pids), no
   `/mnt/bko-ram/og2*/*/scratch*` is left. Then `jq -s
   '[.[]|select(.left!=[] or .qemu_left!=null or .scratch_left!=[])]|length'
   KEEP*/faultguest.json` prints 0.
6. Rescuer case time: `testvm/og2/og2-loadkill measure --target
   load.power-cut --cases 3 --holt PLAIN`, and the same with `--target
   load.archiver-killed` (PLAIN: a plain bko-holt, from `og2-fault-guest
   plain-holt`). Compare `case_time_s` with the estimate of about 10 min.
7. S4a's plants: `testvm/og2/og2 prove s4a-eio-zero-fill s4a-md-raid-disks
   s2-p7-lvm-extent s4a-restore-done-early s4a-any-exit-success
   s4a-mkfs-ignored --host H`.
8. A VM replay of a real S4a SIG (OG2-11b): `og2 regress SIG`, then
   `testvm/og2/og2-fault-guest replay testvm/og2/cases/SIG.case` (a
   rescuer SIG: `og2-loadkill replay`). RMvm's staging: `og2-fault-guest
   vm-queue --stage ~/backotter-work/og2-wt`.
9. Smoke 1 (section 7).

### 6. Milestone 2: S3, S4b, S5, S6

S3 (OG2-6):
1. Build and vet og2-plant (the Mac has no Go): `GO=GO sh
   testvm/og2/og2-plant/build.sh /bkoscratch/og2/cache/og2-plant-check
   linux freebsd netbsd openbsd dragonfly illumos` (GO: go1.26.10 by
   absolute path), then `go vet` per GOOS with `GOPROXY=off`.
2. Plants: `testvm/og2/og2 prove s3-freebsd-extattr s3-omnios-acl
   s3-linux-acl --host cinqcent --tools ABS --round-bin ROUND/bin`, then
   `testvm/og2/og2 fork-item SIG --prove RUN --json` for each SIG.
3. `testvm/og2/og2 dispatch 1 --dry --sources S3bb`, then one live window
   per unit (13 units). Check that the debian13 and debian13-zfs guests
   mount bcachefs, f2fs, jfs and nilfs2.

S4b (OG2-8), from `~/backotter-work/og2-wt/testvm/og2` on a host (`ABS`
here as `--restic PATH --rustic PATH`):
4. `WEAR_TAG=og2:soak:bb ../cmp-run.sh --reserve 3 2 python3
   og2lib/bbfault.py soak 100 --restic PATH --rustic PATH --work
   /mnt/bko-ram/og2-soak-bb`: exit 0 and `"left": false`. Then `sudo -n
   losetup -a | grep og2-soak-bb` and `grep og2-soak-bb /proc/mounts` are
   empty.
5. `python3 og2lib/bbfault.py exit-probe --restic PATH --rustic PATH --work
   /mnt/bko-ram/og2-exitprobe`: every row ok. Compare the tools' real check
   output with `fault-accept.tsv`.
6. Plants: `og2 prove s4b-kill-pack-truncate s4b-torn-pack-truncate
   s4b-enospc-exit0 s4b-rule5-leftover --host H`; in the fault guest, `og2
   prove s4b-eio-exit3 s4b-flaky-errors-exit0 s4b-flaky-drops-substitute
   s4b-powercut-pack-truncate --host H`. Add `--tools ABS` if prove asks
   for the tools.
7. One unplanted fault `bb.kill` job and one faultguest `bb.power-cut`
   job: KEEP/artifacts/bbfault.json and faultguest.json have `left: []`,
   and dm-flakey was found.

S5 (OG2-9):
8. Decided (user, 2026-12-20; design decision 20). The unplanted head
   accepts (exit 0) many cases outside the rules (of 800: wrong sector
   sizes 221, duplicate UUIDs 109, odd labels about 194, an LV bigger than
   its PVs 20). Wrong sector sizes and LVs bigger than their PVs/VG stay
   findings (`accepted:sector`, `accepted:lvbig`: about 2 SIGs on the first
   run, down from 10-12; 400 accepted-class draws on the head gave none,
   on the Mac 2026-12-20). Duplicate UUIDs are accepted: only a plan that
   differs from the dump is a finding (the invariants, the plan checks,
   `plan-uuid`). Odd labels are accepted only if given byte for byte and
   never run: the plan's words are run as sh reads them with nothing real
   run (og2lib/plansh.py; needs bash 4 or newer, else HARNESS), and the
   label's canary `og2c` running is `label-exec:VARIANT`, a label not
   given byte for byte `label-changed:VARIANT`.
9. Plants: `og2 prove s5-unaligned-start --host H`, `og2 prove
   s5-fit-under-1mib --host H`, `og2 prove s5-label-exec --host H`,
   `og2 prove s5-label-changed --host H`, `og2 prove s5-ext4-b-dropped
   --host H` (its tier-1 half).
10. A real `layout.tier0` job under `sudo -n`, with fresh tools under
    `/bkoscratch/backshot2/sources/*/tools`; then a live `og2 dispatch 1`.

S6 (OG2-10):
11. `RUSTUP_TOOLCHAIN=1.94.1 testvm/og2/og2 mutants-slices --count --tree
    ~/backotter-work/og2-wt` on a build host.
12. Plants: `og2 prove s6-lzma-miri --host chopin`, `og2 prove
    s6-tsan-racy-counter --host cinqcent`, `og2 prove s6-mutants-luksfetch
    --host chopin`, `og2 prove s6-weak-commit --host chopin`, `og2 prove
    s6-lzma-asan --host chopin`. s6-lzma-asan is an ASan fuzz job: it can
    go with S1's plants once the fuzz build is done.
13. The first real `san.tsan` job (offline `-Zbuild-std`; spec §14 Open 1).

### 7. Smoke 1 and smoke 2

- Smoke 1, after section 5: `"smoke": true`, `"sources": ["S1","S2","S4a"]`
  (no S3, S4b, S5, S6), with `tools` (S2bb needs them). Done when §17's exit
  criteria hold.
- Smoke 2, after section 6: every source, with `tools`. Done when §17's
  exit criteria hold; `lanes` and `budgets` are set from it.

### 8. OG2-15

The first multi-day OtterGrind2 with every source, after smoke 2. Done when
the report has its verdict.

### Mac-only limits

These cannot pass or run on the Mac; they are not regressions:
- og2 self-test has 4 known failures there: `stop_terms_a_proven_dispatcher`
  (needs /proc), `stop_file_mid_run_sigint` (timing),
  `phase2_preflight_diff`, and the wrapper plant under sudo.
- `og2 stop` needs /proc: on macOS it refuses. Stop by hand ("Stop, pause
  and resume").
- holt's lib tests do not compile on macOS (ovlorigin's `handle_at`): the
  `OG2_CARGO=1` proof is Linux only.
- No nightly, Go or glibc on the Mac: the fuzz wrappers are written, not
  compiled; og2-plant is not built; P5's macOS libc differences prove
  nothing.
