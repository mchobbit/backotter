# OtterGrind1

OtterGrind1 is the user's name for a multi-day, mostly automatic Test2 loop
on the farm: run the families, fix every bug, run what the fixes made due,
again and again. It ends with a freeze run on one frozen head and a final
report. This page is the whole procedure, for any Claude account on any
controller machine (macOS or Linux). Setting up a new controller is
[ottergrind1-setup.md](ottergrind1-setup.md). The house rules are in
CLAUDE.md.

Related: BkoTest2All (below) is OtterGrind1's freeze. CarpetBeater is a
one-pass checkup with no fix loop; the usual order is an OtterGrind1 first,
then CarpetBeater's other steps on that commit.

## How the user starts it

"OtterGrind1 until <deadline>" (or "run OtterGrind1", "do an OtterGrind").
Run this procedure. Ask only for what the user left out of the inputs below,
and confirm the deadlines in one short message before you launch.

The deadline is `report_by`: REPORT.md must be written by then. It is in the
user's time zone. Convert it to UTC; if this machine's `date` may not be in
the user's zone, ask which zone they mean. Then `cutoff` = report_by minus 12 h
(the freeze takes 8-9 h, the report about 2 h), and `hard_stop` defaults to
report_by + 30 min. Worked example: the user (Europe, +0100) says "until
Sunday 16:00" on Tue 2026-12-08: report_by `2026-12-13T15:00:00Z`, cutoff
`2026-12-13T03:00:00Z`, hard stop `2026-12-13T15:30:00Z`; the freeze runs
about Sun 03:00-12:00 local. Say these three times back in the user's zone
and in UTC.

## Inputs

| Input | Workflow arg | Meaning |
|---|---|---|
| Report deadline | `report_by` (ISO UTC, required) | REPORT.md is written by then. |
| Cycle cutoff | `cutoff` (ISO UTC, required) | No new cycle work after it; the freeze starts then. The freeze takes about 8-9 h and the report about 2 h, so cutoff is about report_by minus 11-12 h. |
| Hard stop | `hard_stop` (default report_by + 30 min) | Nothing of this run may be live then (other sessions' scheduled tasks). |
| Run label | `label` (required) | Names the notes dir, e.g. `r5` or `20261212`. |
| Claim owner | `claim_owner` (required) | This controller's farm-claim label, e.g. `mac-main`, `linux-og`. |
| Hosts | `hosts` (default `chopin,cinqcent,cage,czerny,copland,clementi`) | Named on every run. These are the table's default hosts (Clementi since 2026-12-13; Choubox left the farm that day). Bigfoot is never a test host for this run; only the `-arm64` guests may run there, by hand (CLAUDE.md, "Farm etiquette"). |
| Bin round | `round` (e.g. `rel16`; default: the promoted round) | Never promoted or rebuilt by the loop. |
| Images | `images` (e.g. `dev.20261201.bf65165`; default: current) | Never rebuilt by the loop. |
| Branch | `branch` (default `main`) | The second controller uses `og1/<YYYYMMDD>` ("Two controllers"). |
| Max cycles | `max_cycles` (default 12) | A safety cap. |
| Start cycle | `start` (default 1) | 1: cycle 1 is a fresh BkoTest2All. 2 or more when relaunching: only due cells run. |
| Coverage | `coverage` (text; none by default) | Agreed coverage items for a coverage track beside the cycles. Absent or `skip_coverage: true`: no coverage track. |
| Deferred items | `deferred` (text) | Known open items: listed in the report, not worked on. |
| Approved output changes | `approved_output_changes` (ids) | Restore-output changes the user pre-approved. Empty: none. |
| Run context | `context` (text) | Anything else the user said for this run (unproven fixes to include, pauses). |
| Earlier notes | `prior_notes` (paths) | Earlier rounds' NOTES.md on this machine, for the auto-accept search. |
| Merge main | `merge_main` (default true on a branch) | The second controller merges `origin/main` into its branch at each cycle start and before the freeze (clean merges only). |

Other args, with defaults: `repo` (`~/git/backotter`), `work`
(`~/backotter-work`), `mac_root` (`WORK/test2`; set it when T2_MAC_ROOT is
set), `notes_dir` (`WORK/og-LABEL`), `loop_wt`
(`WORK/loop-wt`), `remote` (`origin`), `forks_dir` (`~/git`), `fork_fixes`
(true on main, false on a branch), `coauthor` (the Co-Authored-By name),
`model_light` (`sonnet`), `model_wait` (`haiku`), `effort_fix` (`high`),
`model_fix` (`opus`: the model of fixers, re-fixers, reviews, the coverage
planner, the freeze start and the report),
`wait_rounds` (20), `freeze_wait_rounds` (14), `usage_pause_pct` (90; 0 turns
the guard off), `usage_wait_checks` (5), `claim_hours` (8), `resume_c1`
(`{runs, pidfile}`: classify a paused cycle 1 without rerunning it),
`freeze_only` (skip the cycles: close, freeze and report), `max_idle` (60:
cycles with nothing due, which do not count toward `max_cycles`),
`max_agent_failures` (3: agents in a row that return nothing stop the run).

## Standing permissions during an OtterGrind1

Allowed without asking:
- commits on the run's branch (main on the main machine; the second machine
  commits on `og1/<date>` and pushes that branch only);
- on the main machine only, local `vm-store publish` on Chopin and adding
  guests (farm disk images); on either, adding holt corpus cases;
- on the main machine only, fork fixes in rustic_core or rustic (branch
  `backotter`, never restic) when the bug is in rustic-bko: message starts
  "backotter:", taken under `/tmp/bko-fork-commit.lock`, unit-tested on a
  host, never pushed, flagged as a user item.

Only when the user says so: `git push` of main or the forks, promoting
holt-bin or bko-bin, rebuilding rescue images, `vm-store push` to Bigfoot,
any BackShot1/BackShot2/bs2/bs2all run, anything on the A100 or other
physical testbeds.

## Never

- Never pkill/killall/pgrep by name or user; signal only PIDs you started.
- Never signal t2/bs2 host jobs or host runners, or `rm -rf` their
  `/mnt/bko-ram` dirs. Stop a t2 run only by TERM to its controller-side pid,
  after the pid in `~/backotter-work/test2/runs/.lock-<family>.json` and
  `run.log`'s first line match.
- Never run `sync-hosts.sh` from a worktree, with testvm/ or stick/ dirty,
  while a run of this machine is live, or while another owner holds the farm
  claim.
- Never change restore output for hardening. A fix that changes what a restore
  writes is not made unless the user approved it; it goes to the report.
- Never turn on admission overcommit or memory-risky tuning (the run is
  unattended).
- Never start a second OtterGrind1 while another controller holds the claim.
- Never `farm-claim --force`; that is the user's call.
- Never use max, xhigh or ultra effort.
- Never read a whole log, serial console or report into context (grep -n/-c,
  `tail -n 40`, jq or python3 one-liners; long findings go to files in
  `NOTES_DIR/out`).
- Never SendMessage a running workflow agent.

## Before launch (the main session)

1. `testvm/ottergrind/preflight --owner LABEL --round ROUND --hosts HOSTS`
   (add `--branch og1/<date>` on the second machine). Fix every FAIL first
   ([ottergrind1-setup.md](ottergrind1-setup.md)). A host that is down or
   not on the farm yet (FAIL ssh:HOST): with the user's OK leave it out of
   `--hosts` and of the workflow's `hosts` arg.
   On the second machine, also ask the user to confirm the main machine has
   nothing farm-wide live or scheduled between now and the hard stop
   (scheduled tasks, BkoTest2All, batches, update rounds), or to move it. You
   cannot see the main machine's schedule; sync-hosts.sh refuses the main
   machine's syncs while you hold the claim, so its scheduled work would
   fail rather than wait.
2. `mkdir -p NOTES_DIR/out` and start `NOTES_DIR/NOTES.md` with the inputs.
3. Launch the Workflow with `scriptPath: testvm/ottergrind/ottergrind1.js` and
   the args, e.g.

   ```json
   {"label": "r5", "claim_owner": "mac-main",
    "cutoff": "2026-12-12T16:00:00Z", "report_by": "2026-12-13T04:30:00Z",
    "round": "rel16", "images": "dev.20261201.bf65165"}
   ```

   Second machine: add `"branch": "og1/20261210", "claim_owner": "linux-og"`.
4. Start the watchdog in the background on the run's transcript dir:
   `testvm/compare/wfwatch.sh RUN_DIR 20`, where RUN_DIR is
   `~/.claude/projects/<project-slug>/<session-id>/subagents/workflows/wf_<id>`.
   Exit 0: done. Exit 2: STALL (no agent transcript written for 20 min):
   inspect, then resume with `resumeFromRunId`. Exit 3: the dir is gone.
   Interrupting the main session kills its workflows: check and resume them.
5. The usage guard is in the script: before each cycle and before the freeze
   a light agent reads the plan usage (a `get_usage` tool, where the client
   has one). At `usage_pause_pct` or more it waits about an hour per check, up
   to `usage_wait_checks`; then the workflow returns `paused` with
   `args_for_relaunch`. Relaunch it as a NEW run with those args (not
   `resumeFromRunId`: the cached guard result would pause again). Where no
   usage tool exists (likely on a plain CLI install) the guard logs that and
   goes on, and nothing slows the run down: tell the user, who must make sure
   this account's plan carries several days of agents. If agents start
   returning nothing (a limit hit), `max_agent_failures` in a row stop the
   run: it tries to TERM what it started, writes STOPPED to NOTES.md and
   releases the claim, but those steps are agents too and may fail. Then
   t2 runs can stay live past the hard stop and the claim lingers up to
   `claim_hours`: check `NOTES_DIR/out/*.pids` and `farm-claim show` after
   any abnormal end.
6. Tell the user how to follow the run: `NOTES_DIR/NOTES.md` on this
   machine (no notifications reach them unless pushover.sh is set up here).

## The script (testvm/ottergrind/ottergrind1.js)

1. **Guard.** `farm-claim take` as `claim_owner`. Refused: the workflow ends,
   nothing started. A take is also refused while this controller's own claim
   stands for another job. A relaunch under the same label passes, with new
   deadlines too: the " until TIME" that ends the purpose isn't compared.
2. **Coverage** (only with `coverage`): a High planner finds which agreed
   items are done, partial or open, and writes one task per open item
   (items with overlapping files merged); a High fixer per task, test-first;
   review when it touches restore.
3. **Cycles**, `c` from `start`:
   - **Start** (light model): take the claim again (a refresh); `date -u`;
     check this machine's family locks (never start a family whose run is
     live), `t2 batch status` and the hosts' batch beacons (any controller's
     batch: start nothing); on a branch, merge `origin/main` (clean merges
     only, then push the branch); create or move `loop-wt`
     (`git checkout --detach BRANCH`); if the branch head differs from the
     hosts' sync stamp and nothing of ours is live, `farm-claim refresh`
     (exit 0 = ours) then `FARM_CLAIM_OWNER=LABEL testvm/sync-hosts.sh HOSTS`
     from the repo, then `t2 guest-fingerprints --reproject`. In the first cycle of a launch, check
     every host is ready (sync stamp, vm-store cache, holt-bin, bko-bin,
     cmp-run.sh links; testvm/HOSTS.md join steps).
     - Cycle 1: a fresh BkoTest2All, staggered: `t2 HoltTest2All`;
       `t2 GuestTest2All` about 15 min later; `t2 SticTest2All ROUND`;
       `t2 GateTest2All ROUND`; `t2 ImgTest2All` (after Holt via
       `run-after.sh` when they cannot run together, `--lock-wait 2h`).
       Like later cycles, only what fits before cutoff + 30 min.
     - Later cycles: what is due per family (`t2 plan <Family> ... stale`),
       with estimates. Nothing due and the cutoff more than 1 h away: wait up
       to 2 h, return no runs (the loop asks again; such idle cycles do not
       count toward `max_cycles`). If the estimate passes cutoff + 30 min:
       start only what fits, Holt > Stic > Guest > Gate > Img, or stop.
     - Every run: from loop-wt, `--harness-stop 4 --hosts HOSTS`, detached:

       ```sh
       cd ~/backotter-work/loop-wt && nohup python3 ~/git/backotter/testvm/ottergrind/t2-detached.py \
           ./testvm/test2/t2 HoltTest2 stale --hosts chopin,cinqcent,cage,czerny,copland,clementi \
           --harness-stop 4 > NOTES_DIR/out/c2-holt.log 2>&1 &
       echo "$! holt NOTES_DIR/out/c2-holt.log" >> NOTES_DIR/out/c2.pids
       ```

       `--hosts` and its list are two words (zsh once kept them as one and t2
       refused). Plain `nohup ... &` leaves SIGINT/SIGHUP ignored and breaks
       t2's stop; t2-detached.py restores them and calls setsid.
   - **Wait**: light waiters run
     `farm-claim refresh ...; testvm/ottergrind/t2-wait.sh PIDFILE 520 CUTOFF+1h`
     up to 6 times each, up to `wait_rounds` waiters (about 20 h).
     t2-wait.sh exits 0 when all pids are gone, 3 while they run, 4 past the
     guard time. Runs still live at cutoff + 1 h are stopped (TERM to their
     controller pids, each matched to its lock file) so the freeze has the
     farm.
   - **Classify** (light model): read each run's rows. A run that stopped
     early (harness stop, host loss; not HoltTest2's `first wave`, whose rest
     waits for the fix): rerun only its unfinished cells by name
     from loop-wt with `--harness-stop 4`, before the cutoff, and wait. Every
     non-PASS row (FAIL, FLAKY-FAIL, TO-CLASS, HARNESS, LOST, invalid, stop)
     gets a kind: bug, flake, lines-only, harness, upstream, infra. lines-only
     is GuestTest2's TO-CLASS, as the run's report and `t2 ledger show` print
     it: new log lines are all that is wrong. It is counted apart from FAIL,
     with no fixer unless its lines show a defect. A guest row they print as
     FAIL is never lines-only, also with `extra.to_class_only` true: a failed
     unit, a down service, a wrong mount or kernel that was there before the
     update too (an `after:*` need at LIMIT-NEW) is a bug, for a fixer who
     mends it or classes it in testvm/test2/guest/limits.json with the reason;
     the rerun of a real FAIL that has only new lines left is a flake.
     Auto-accept a lines-only row whose every new line matches a form already
     accepted for that guest or a sibling
     (`~/backotter-work/test2/guest-baselines`, this run's and earlier
     NOTES.md, the accepted-lines history under testvm/test2):
     `t2 guest-lines RUN --accept GUEST`, one guest per call.
     Group failures that share a cause or code area into one entry. Append a
     "Cycle c" section to NOTES.md. Fix nothing.
   - **Triage** (in the background; the next cycle does not wait):
     upstream: recorded. lines-only: a light reviewer reads every new line
     (`t2 guest-lines RUN --show GUEST`) adversarially, defaulting to bug when
     a line shows an error our code could cause; all benign: accept. Anything
     else, rejected lines, flakes and infra: one High fixer per grouped entry
     (infra: confirm it is the host or network, else fix the missing retry or
     timeout). Fixers run as Opus at High effort (`model_fix`,
     `effort_fix`).
   - **Fixer rules**: confirm from the records (reproduce only if they cannot
     show the cause); root cause; failing test first where there are tests;
     smallest fix; unit and local checks only (t2 self-test,
     `testvm/holt-warm test TAG`, shellcheck, py tests); commit. Never start or
     wait for a farm rerun: the next cycle's due cells are the proof; say which
     cells the fix makes due. No sync-hosts.sh. `touches_restore=true` when a
     commit changes non-test holt/src, fork code, or restore output.
   - **Review** (High, read-only) only when `touches_restore` and there are
     commits. S1 breaks backups/restores or test validity; S2 a real bug
     likely to bite; S3 minor. S1/S2 go back to a re-fixer.
   - A cycle with no failures and no open fixer goes straight to the freeze.
4. **Close**: check each fix commit exists on the branch; list unpushed
   commits; sync-hosts.sh and reproject if nothing is live; append a "loop
   summary" to NOTES.md (per-cycle runs and results, each bug with its fix
   commit and retest, coverage, accepted lines, upstream/infra, user items,
   deferred items, cells still FAIL).
5. **Freeze**: one frozen head, no commits until it ends (wait up to 30 min
   for committers, up to 60 min for live runs). On a branch, merge
   `origin/main` once more first (clean merges only). On the main machine, if the
   round committed to the forks, build a new unpromoted bin round
   (stick/build-round.sh, with a ROUND name of its own: one a host holds from
   other commits is refused) and sweep on it. sync-hosts.sh, reproject,
   `checkout --detach` loop-wt. Start BkoTest2All with the policy harness stop
   (no `--harness-stop 4`); it must end by report_by minus 2 h (drop
   ImgTest2All first if not). Logs `freeze-<family>.log`, pidfile
   `freeze.pids`. Waiters stop at report_by minus 1 h 45 min.
6. **Report** (High): if the freeze is still live, report what exists and stop
   it by TERM on its controller pids (each matched to its lock file), so
   nothing runs at the hard stop. Fix nothing. Write `NOTES_DIR/REPORT.md`.
   Then `farm-claim release`.

## BkoTest2All

The user's word for the biggest Test2 run, every family fresh:
`t2 SweepTest2 ROUND` (GateTest2, SticTest2, HoltTest2, GuestTest2 All) plus
`t2 ImgTest2All`. It is not one t2 word; run the two, from a clean checkout
of the frozen head, `t2 SweepTest2 ROUND plan` first. Do not widen SweepTest2.

## Report format (NOTES_DIR/REPORT.md)

Plain, short sentences:
- the frozen commit, branch and round;
- freeze counts per family (TO-CLASS apart from FAIL), every non-PASS cell
  with its cause;
- per cycle: bugs found, fix commits, retests;
- coverage items done and not done;
- new guests and corpus cases;
- accepted guest lines;
- upstream items and infra items;
- untested guests;
- deferred items;
- items needing the user;
- what is unpushed (`git log origin/main..BRANCH`, each fork's
  `origin/backotter..backotter`), and on the second machine that the branch
  waits to be merged into main, what main has that it lacks, and any
  merge of main that conflicted;
- a clear verdict: is the frozen head fit to promote into holt-bin and to
  rebuild the rescue images from, and what must be fixed first if not. On
  the second machine the verdict is for the branch at the frozen commit;
  after the merge, main reruns what the merge makes due before promoting.

Nothing is promoted, rebuilt or pushed (beyond the second machine's own
branch) until the user says so.

## Stop, pause and resume

- The user stops it: stop the workflow; then for each pid in the current
  `cN.pids` or `freeze.pids`, match its `.lock-<family>.json` and send TERM
  (or leave the runs to finish, as the user says). Write a "STOPPED" section
  to NOTES.md with the time, what was live, and the relaunch args.
  `farm-claim release` unless runs of yours are left live.
- Relaunch after a stop: a NEW run of the script with `start` = the next
  cycle (and `coverage` left out); fresh deadlines from the user.
- A stalled or killed workflow (watchdog STALL, a session interrupt):
  `resumeFromRunId` with the same script and args.
- A paused cycle 1 whose runs ended: relaunch with
  `"start": 2, "resume_c1": {"runs": [...], "pidfile": "..."}`: cycle 1 is
  classified, not rerun.
- Paused before the freeze: relaunch with `"freeze_only": true`.

## Notes dir

One new dir per run, `~/backotter-work/og-<label>/`: NOTES.md (append-only;
sections per cycle, PAUSED/STOPPED sections), `out/` (cycle logs, pidfiles,
reproject logs), REPORT.md. The usual t2 words a loop needs:
`t2 plan WORD`, `t2 ledger show --cell C --last N`, `t2 explain CELL`,
`t2 guest-lines RUN --show GUEST` / `--accept GUEST`, `t2 resume RUN
--harness-stop 4`, `--lock-wait 2h` to queue behind a held family lock.

## Two controllers

See CLAUDE.md "Two controllers". In short: one OtterGrind1 at a time,
enforced by `testvm/ottergrind/farm-claim`; the second machine runs it on
`og1/<YYYYMMDD>` (pushed to origin, merged by the main machine or Bigfoot) with
`fork_fixes` false; its sync-hosts.sh syncs its branch head while it holds
the claim, so when it releases the claim the next controller syncs its own
head before running.

What one controller cannot see of the other: t2's family locks, run dirs,
batches (except the hosts' batch beacon) and the holt-bin build lock live on
the controller. So the claim, the hosts' batch beacons and the user are the
only guards; the main machine's own farm-wide work (scheduled tasks
included) should take the claim too (`farm-claim take --owner mac-main --purpose 'WHAT'`) and
release it after.

**Merging the branch back** (on the main machine or Bigfoot, after the second
machine's REPORT.md, when the user says so):
1. `git fetch origin`; read `git log --oneline main..origin/og1/DATE` and
   the report.
2. Under the commit lock, from the primary checkout on main (on Bigfoot, from
   a separate worktree at `origin/main`: CLAUDE.md, "Merging on Bigfoot"):
   `git merge --no-ff origin/og1/DATE` (no rebase: the branch is published).
   A conflict: resolve it only with the user, or `git merge --abort`.
3. Retest: `t2 plan <Family> ... stale` per family and run what the merge
   made due before promoting anything from it.
4. Push main only when the user says so; delete the remote branch only when
   the user says so.

**Controller state after the run** (accepted guest lines, controller ledger
rows; with the user's OK and no t2 run live on the receiving side): copy the
other side's `test2/guest-baselines/` and `test2/ledger/mac.jsonl` into a
scratch dir and run `testvm/ottergrind/merge-controller-state DIR` (a union
per guest and rows appended once; never `rsync --update` over the live dir).
[ottergrind1-setup.md](ottergrind1-setup.md) step 4 has the commands.

**Rescue images** (the user, 2026-12-12): Bigfoot (`linux-og`) is the
image controller. The bin refreshes and promotions an image round needs, the
round itself (`stick/img-round.sh`), ImgTest2All and `stick/img-publish.sh`
run there, never on the Mac, each only when the user says so (as above). See
CLAUDE.md "Two controllers".
