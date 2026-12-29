export const meta = {
  name: 'ottergrind2',
  description: 'OtterGrind2: multi-day find-and-fix loop: Test2 as the net, og2 grinding (fuzzing and the other sources) in lanes beside it, bundled High fixers, batched review, fork items for the forks team; then a frozen BkoTest2All with og2 replay --all and REPORT.md; holds the farm claim; no fork commits, never pushes main',
  whenToUse: 'When the user says "OtterGrind2 until <deadline>" (or a smoke run, or the S1-only run). Procedure, inputs and args: docs/ottergrind2.md. Run testvm/ottergrind/preflight and testvm/og2/preflight-og2 first.',
  phases: [
    { title: 'Guard', detail: 'preflight, farm claim, usage guard' },
    { title: 'Prove', detail: 'og2 prove --canary: two plants must be found' },
    { title: 'Start', detail: 'sync, the due t2 words, then the og2 grind, detached' },
    { title: 'Wait', detail: 'scripted waiters' },
    { title: 'Collect', detail: 'og2 collect, dedup, the stop test (a smoke), the minimize window, bundle' },
    { title: 'Classify', detail: 't2 rows and og2 bundles' },
    { title: 'Triage', detail: 'a High fixer per bundle or grouped t2 bug; fork items; sweep replay' },
    { title: 'Review', detail: 'small bundles batched, others one each' },
    { title: 'Close', detail: 'notes and loop summary' },
    { title: 'Freeze', detail: 'fresh BkoTest2All, og2 replay --all and the VM replays on the frozen head' },
    { title: 'Report', detail: 'fork-prompt, final report, claim released' },
  ],
}

// docs/ottergrind2.md is the procedure; docs/design/ottergrind2.md (rev 7) the spec.  The skeleton
// and helpers are ottergrind1.js's, duplicated on purpose (spec §8.2: no edit to ottergrind1.js
// while OtterGrind1 may run).

// ---- arguments (docs/ottergrind2.md "Inputs") ------------------------------------------------
const A = args || {}
const ISO = /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d)?Z$/
const need = (k) => { if (!A[k]) throw new Error(`ottergrind2: arg ${k} is required (docs/ottergrind2.md)`); return A[k] }
const isoArg = (k) => { const v = need(k); if (!ISO.test(v)) throw new Error(`ottergrind2: ${k} must be ISO UTC like 2026-12-20T15:00:00Z, got ${v}`); return isoOf(epochOf(v)) }
// UTC arithmetic without Date (a workflow script must stay deterministic for resume).
const epochOf = (t) => {
  const m = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d)(?::(\d\d))?Z$/.exec(t)
  let y = +m[1]; const mo = +m[2], d = +m[3]
  if (mo <= 2) y -= 1
  const era = Math.floor(y / 400), yoe = y - era * 400
  const doy = Math.floor((153 * (mo + (mo > 2 ? -3 : 9)) + 2) / 5) + d - 1
  const doe = yoe * 365 + Math.floor(yoe / 4) - Math.floor(yoe / 100) + doy
  return (era * 146097 + doe - 719468) * 86400 + (+m[4]) * 3600 + (+m[5]) * 60 + (+(m[6] || 0))
}
const isoOf = (s) => {
  const days = Math.floor(s / 86400), r = s - days * 86400, z = days + 719468
  const era = Math.floor(z / 146097), doe = z - era * 146097
  const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36524) - Math.floor(doe / 146096)) / 365)
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100))
  const mp = Math.floor((5 * doy + 2) / 153), d = doy - Math.floor((153 * mp + 2) / 5) + 1, mo = mp + (mp < 10 ? 3 : -9)
  const p = (n) => String(n).padStart(2, '0')
  return `${yoe + era * 400 + (mo <= 2 ? 1 : 0)}-${p(mo)}-${p(d)}T${p(Math.floor(r / 3600))}:${p(Math.floor((r % 3600) / 60))}:${p(r % 60)}Z`
}
const shift = (t, min) => isoOf(epochOf(t) + min * 60)
const q = (s) => `'${String(s).replace(/'/g, `'\\''`)}'`     // one shell word

const LABEL = need('label')                       // names the notes dir and og2's runs
if (!/^[A-Za-z0-9._-]+$/.test(LABEL)) throw new Error(`ottergrind2: label ${LABEL}: letters, digits, . _ - only`)
const OWNER = need('claim_owner')                 // this controller's farm-claim label: mac-main, linux-og
const REPORT_BY = isoArg('report_by')             // REPORT.md written by then
const CUTOFF = A.cutoff ? isoArg('cutoff') : shift(REPORT_BY, -13 * 60)   // §8.4: report_by - 13 h
const HARD_STOP = A.hard_stop ? isoArg('hard_stop') : shift(REPORT_BY, 30)
if (!(epochOf(CUTOFF) < epochOf(REPORT_BY) && epochOf(REPORT_BY) <= epochOf(HARD_STOP))) throw new Error('ottergrind2: want cutoff < report_by <= hard_stop')
const FREEZE_DONE_BY = shift(REPORT_BY, -120)
const FREEZE_GUARD = shift(REPORT_BY, -105)
const CYCLE_GUARD = shift(CUTOFF, 60)
const SMOKE = !!A.smoke                           // §17: one short cycle, no freeze
const CYCLE_H = A.cycle_hours || (SMOKE ? 5 : 12) // decision 6
const GRIND_H = A.grind_hours || Math.max(1, CYCLE_H - 2)
if (GRIND_H >= CYCLE_H) throw new Error('ottergrind2: grind_hours must be below cycle_hours (collect and classify need the rest)')
const START = A.start || 1
const MAXC = A.max_cycles || (SMOKE ? 1 : 12)
const MAX_FAILS = A.max_agent_failures || 3
const WORK = A.work || '~/backotter-work'
const MAC_ROOT = A.mac_root || `${WORK}/test2`
const OG2_ROOT = A.og2_root || `${WORK}/og2`
const REPO = A.repo || '~/git/backotter'
const D = A.notes_dir || `${WORK}/og2-${LABEL}`
const LOOP_WT = A.loop_wt || `${WORK}/loop-wt`
const BRANCH = A.branch || 'main'
const REMOTE = A.remote || 'origin'
const ON_MAIN = BRANCH === 'main'
if (!ON_MAIN && !/^og2\/\d{8}$/.test(BRANCH)) throw new Error(`ottergrind2: branch ${BRANCH}: main (the Mac) or og2/<YYYYMMDD> (a second controller; spec §8.7)`)
if (ON_MAIN && OWNER !== 'mac-main') throw new Error(`ottergrind2: only the main machine (mac-main) runs on main; ${OWNER} runs on og2/<YYYYMMDD> (CLAUDE.md "Repo and git")`)
const MERGE_MAIN = !ON_MAIN && (A.merge_main === undefined ? true : !!A.merge_main)
const HOSTS = A.hosts || 'chopin,cinqcent,cage,czerny,copland,clementi'               // t2's
const GRIND_HOSTS = A.grind_hosts || 'chopin,cinqcent,copland,cage,czerny,clementi'   // og2's (§8.6)
const ALL_HOSTS = [...new Set([...HOSTS.split(','), ...GRIND_HOSTS.split(',')])].join(' ')
const ROUND = A.round || ''
const IMAGES = A.images || ''
const FORK_FIXES = false                          // §8.2: hard-wired, no arg (the forks are another team's)
if (A.fork_fixes) throw new Error('ottergrind2: there is no fork_fixes arg: fork fixes are off on every controller (spec §8.2, §12)')
const ALL_SOURCES = ['S1', 'S2', 'S3', 'S4', 'S5', 'S6']
const ITEMS = ['S1', 'S2', 'S2bb', 'S3bb', 'S4a', 'S4bbb', 'S5', 'S6', 'RM', 'RMvm']   // og2lib/budgets.py ITEMS
// og2 dispatch --sources takes a source (S4: S4a and S4bbb) or a budget item (S4a alone: smoke 1, §17).
const SOURCE_WORDS = [...ALL_SOURCES, ...ITEMS.filter(i => !/^RM/.test(i) && !ALL_SOURCES.includes(i))]
const SOURCES = A.sources || ALL_SOURCES
if (!Array.isArray(SOURCES) || !SOURCES.length || SOURCES.some(s => !SOURCE_WORDS.includes(s))) throw new Error(`ottergrind2: sources: a list of ${SOURCE_WORDS.join(', ')} (replay and minimize, RM, always run)`)
const S1_ONLY = SOURCES.length === 1 && SOURCES[0] === 'S1'
// §17.1: the S1-only run: S1 takes the window less RM (130 of 144: holt 105, rescue 25), RM 14, RMvm 0.
const S1_ONLY_BUDGETS = { S1: 130, RM: 14, RMvm: 0 }
const BUDGETS = A.budgets || (S1_ONLY ? S1_ONLY_BUDGETS : null)
if (BUDGETS && Object.keys(BUDGETS).some(k => !ITEMS.includes(k))) throw new Error(`ottergrind2: budgets: items ${ITEMS.join(', ')}`)
const LANES = A.lanes || null
const SRC_FLAG = [...SOURCES, 'RM'].join(',')     // replay and minimize open every window (§5.4)
const NIGHTLY = A.nightly || 'nightly-2026-10-31'
const CANARY = A.canary_plants === undefined ? 2 : A.canary_plants
if (CANARY !== 0 && CANARY !== 2) throw new Error('ottergrind2: canary_plants: 2 (og2 prove --canary proves two) or 0 (no prove: only when the user says so)')
const PROVE_HOST = A.prove_host || ''
const MAXB = A.max_bundles || 12                  // §5.6 runaway guard
const HANDOFF = A.handoff_ssh || ''
const CONTROLLER = OWNER === 'linux-og' || OWNER === 'mac-main' ? OWNER : ''
if (OWNER !== 'linux-og' && !HANDOFF) throw new Error('ottergrind2: handoff_ssh is required off Bigfoot (§5.5: the DEST of PROMPT.md, e.g. m@mac.local)')
const TOOLS = A.tools || ''                       // restic=ABS,rustic=ABS: the round's binaries (sources with [bb])
const TOOL_VERSIONS = A.tool_versions || ''
const C1_FRESH = A.c1_fresh === undefined ? !SMOKE : !!A.c1_fresh   // decision 9: false after a passed OG1 freeze on this head within 3 days
const SMOKE_T2 = A.smoke_t2 || ''                 // §17: the net words beside a smoke (e.g. GateTest2 stale and three HoltTest2 cells)
const PRE = A.preflight === undefined ? true : !!A.preflight
const PRE_ARGS = A.preflight_args || ''           // e.g. --allow-dirty on the Mac's shared checkout (the launcher's call)
const PRIOR = A.prior_notes || []
const APPROVED = A.approved_output_changes || []
const DEFERRED = A.deferred || ''
const CONTEXT = A.context || ''
const COAUTHOR = A.coauthor || 'Claude Opus 5.5 <noreply@anthropic.com>'
// Every agent runs as Opus at High effort (user, 2026-12-22; §8.2): no agent() call may leave its effort to the session's.
const M_LIGHT = A.model_light || 'opus'           // Start, Classify, lines review, stop, close
const M_WAIT = A.model_wait || 'opus'             // waiters, scripted commands, the usage check
const E_LIGHT = A.effort_light || 'high'          // the M_LIGHT and M_WAIT agents; never max, xhigh or ultra
const M_FIX = A.model_fix || 'opus'               // fixers, re-fixers, reviews, freeze start, report (§8.2)
const E_FIX = A.effort_fix || 'high'              // never max, xhigh or ultra
if (['max', 'xhigh', 'ultra'].includes(E_FIX)) throw new Error('ottergrind2: effort_fix: never max, xhigh or ultra (CLAUDE.md)')
if (['max', 'xhigh', 'ultra'].includes(E_LIGHT)) throw new Error('ottergrind2: effort_light: never max, xhigh or ultra (CLAUDE.md)')
const WAITS = A.wait_rounds || (CYCLE_H + 8)
const FWAITS = A.freeze_wait_rounds || 14
const PAUSE_PCT = A.usage_pause_pct === undefined ? 90 : A.usage_pause_pct
const USAGE_WAITS = A.usage_wait_checks === undefined ? 5 : A.usage_wait_checks
const CLAIM_H = A.claim_hours || 8
const RETRY_PAUSE_S = A.retry_pause_s === undefined ? 300 : A.retry_pause_s   // before a dead agent's second start
if (!(RETRY_PAUSE_S >= 0 && RETRY_PAUSE_S <= 540)) throw new Error('ottergrind2: retry_pause_s: 0 to 540')
const MIN_WALL = A.minimize_wall_min || 40        // a minimize window's minutes at most (it ends with its last job)
const STOP_TEST = A.stop_test === undefined ? SMOKE : !!A.stop_test   // §17 criterion 5: a TERM in mid-run
const T2 = './testvm/test2/t2'
const OG = `${REPO}/testvm/ottergrind`
const OG2 = `${REPO}/testvm/og2/og2`              // controller words on the branch head (bundle, replay, fork-item, prove)
const OG2_WT = `${LOOP_WT}/testvm/og2/og2`        // the grind, from the clean detached loop-wt
const OG2_ENV = `OG2_ROOT=${OG2_ROOT} T2_MAC_ROOT=${MAC_ROOT}`
const CLAIM = `${OG}/farm-claim`
const CLAIM_TAKE = `${CLAIM} take --owner ${OWNER} --hours ${CLAIM_H} --purpose 'OtterGrind2 ${LABEL} until ${HARD_STOP}'`
const CLAIM_REFRESH = `${CLAIM} refresh --owner ${OWNER} --hours ${CLAIM_H} --quiet`
const runOf = (c) => `og2-${LABEL}-c${c}`
const STAMP = `${D}/out/launch.stamp`             // this launch's start: what is older is an earlier launch's

// The grind's window in minutes: min(grind_hours, cutoff - now - 30 min); under 30: no grind (§8.4).
const wallSh = (cutoff, hours) => `WMIN=$(python3 -c 'import calendar,sys,time;c=calendar.timegm(time.strptime(sys.argv[1],"%Y-%m-%dT%H:%M:%SZ"));print(max(0,min(int(sys.argv[2])*60,int((c-int(sys.argv[3]))/60)-30)))' ${cutoff} ${hours} $(date -u +%s))`
const WALL_SH = wallSh(CUTOFF, GRIND_H)
const grindArgs = (run, cutoff, sources, budgets, hosts) => [
  `--run ${run}`, `--hosts ${hosts || GRIND_HOSTS}`, '--after-net 20m', `--cutoff ${cutoff}`, `--sources ${sources}`,
  budgets ? `--budgets ${budgets}` : '', LANES ? `--lanes ${D}/out/lanes.json` : '',
  TOOLS ? `--tools ${TOOLS}` : '', TOOL_VERSIONS ? `--tool-versions ${TOOL_VERSIONS}` : '',
].filter(Boolean).join(' ')
// Every detached run: one foreground call; t2-detached.py --run appends the run's own pid ("PID FAMILY LOG")
// to the pidfile (with '&' and $! it could be a wrapper's: a shell with job control, smoke 0).
const runSh = (pids, family, logf) => `python3 ${OG}/t2-detached.py --run ${pids} ${family} ${logf}`
// og2 grind = dispatch + collect + dedup + its og2 ledger rows (OG2_WORD names the run; ledger.py).
const GRIND_SH = (c) => `${WALL_SH}; if [ "$WMIN" -ge 30 ]; then cd ${LOOP_WT} && OG2_WORD=OtterGrind2 ${OG2_ENV} ${runSh(`${D}/out/c${c}.pids`, 'og2', `${D}/out/c${c}-og2.log`)} ${OG2_WT} grind ${c} --wall "$WMIN"m ${grindArgs(runOf(c), CUTOFF, SRC_FLAG, BUDGETS ? `${D}/out/budgets.json` : '')}; else echo "no grind: under 30 min to the cutoff"; fi`
// The freeze's VM replays (§8.4; og2-fault-guest, OG2-7): 'vm-queue --freeze on' makes the next stage take
// every VM SIG; a grind of RMvm alone stages them and runs them beside BkoTest2All, one at a time in
// cinqcent's narrow lane (og2lib/lanes.py: its narrow lane holds one VM job), for at most 6 h; VmHook hands
// the queued SIGs out in wall-sized slices until RMvm's share is spent. Its jobs end by report_by - 2 h.
// The share: og2 grind scales a budget by wall/10 h (budgets.scaled at 144 * W / GRIND_HOURS); a VM job
// holds 2 slots, so one VM job for the whole wall W is 2 * W slot-hours = B * W / 10 h, B = 20 whatever W:
// at the 6 h wall that is 12 slot-hours, 6 guest-hours, ~36 fault-guest cases (CASE_MIN 10).
const FREEZE_VM_BUDGET = 2 * 10                    // = 2 slots * GRIND_HOURS (og2lib/budgets.py)
const FREEZE_VM_HOSTS = GRIND_HOSTS.split(',').includes('cinqcent') ? 'cinqcent' : GRIND_HOSTS
const FREEZE_RUN = `og2-${LABEL}-freeze`
const FREEZE_VM_CUTOFF = shift(FREEZE_DONE_BY, 30)
const VMQ = `${OG2_ENV} ${REPO}/testvm/og2/og2-fault-guest vm-queue`
const FREEZE_VM_SH = (c) => `${wallSh(FREEZE_VM_CUTOFF, 6)}; N=$(${VMQ} --freeze on | tail -n 1 | awk '{print $1}'); if [ "\${N:-0}" -gt 0 ] && [ "$WMIN" -ge 30 ]; then printf '%s\\n' '{"RMvm": ${FREEZE_VM_BUDGET}}' > ${D}/out/freeze-vm-budgets.json && cd ${LOOP_WT} && OG2_WORD=OtterGrind2 ${OG2_ENV} ${runSh(`${D}/out/freeze.pids`, 'og2', `${D}/out/freeze-og2-vm.log`)} ${OG2_WT} grind ${c} --wall "$WMIN"m ${grindArgs(FREEZE_RUN, FREEZE_VM_CUTOFF, 'RM', `${D}/out/freeze-vm-budgets.json`, FREEZE_VM_HOSTS)}; else echo "no freeze VM replay: \${N:-0} VM case(s), $WMIN min to report_by - 2 h"; fi`

const COMMIT_RULE = ON_MAIN
  ? `Repo ${REPO}, branch main: edit and commit in ${REPO} itself, on main only; never create a branch, NEVER git push.`
  : `Repo ${REPO}, branch ${BRANCH} (this is the second controller: docs/ottergrind2.md "Two controllers"): edit and commit in ${REPO} itself, on ${BRANCH} only (check 'git -C ${REPO} branch --show-current' first), never on main, never create another branch. After each commit, still under the commit lock, push that branch and nothing else: git -C ${REPO} push ${REMOTE} ${BRANCH}:refs/heads/${BRANCH} (never --force, never main; a rejected push: report it, do not rebase). ${MERGE_MAIN ? `Only the cycle Start and freeze agents merge ${REMOTE}/main into ${BRANCH}.` : `Never merge ${REMOTE}/main into it.`} The main machine merges ${BRANCH} into main.`

const RULES = `
STANDING RULES (the user's; break none; the full set is CLAUDE.md, docs/ottergrind2.md and docs/design/ottergrind2.md §12):
- ${COMMIT_RULE} Stage only your own hunks (explicit pathspecs, or git apply --cached of your own diff); other sessions may have uncommitted files: never touch, stage, stash, reset or revert them. Commit under the lock, and never into an open merge: until mkdir /tmp/bko-commit.lock 2>/dev/null; do sleep 3; done; if git -C ${REPO} rev-parse -q --verify MERGE_HEAD || git -C ${REPO} rev-parse -q --verify CHERRY_PICK_HEAD || git -C ${REPO} rev-parse -q --verify REVERT_HEAD; then echo 'NOT COMMITTED: a merge, cherry-pick or revert is open'; else git commit ...; fi; rmdir /tmp/bko-commit.lock . If it says NOT COMMITTED, a merge is half done there, probably another session's: leave it alone and report it. End every commit message with a blank line, then: Co-Authored-By: ${COAUTHOR}
- No fork commits on either controller. A t2 row or og2 finding whose cause is in restic-bko or rustic-bko is Classify kind \`user-fork\` → \`og2 fork-item\`. No new guests, no vm-store publish. Never build, fuzz, plant, patch or test a fork (restic, rustic, rustic_core): restic-bko and rustic-bko run as built, black boxes; their findings are fork items for the forks' team, handed off by PROMPT.md, which the user pastes.
- Never pkill/killall/pgrep by name or user; kill only PIDs you started. Never signal t2, bs2 or og2 host jobs or host runners, never rm their /mnt/bko-ram or /bkoscratch dirs. A t2 run is stopped only by TERM to its controller-side t2 pid on THIS machine, after the pid in ${MAC_ROOT}/runs/.lock-<family>.json and run.log's first line match; the og2 grind only by TERM to the pid in ${OG2_ROOT}/.lock-dispatch.json ('${OG2_ENV} ${OG2} stop' proves it).
- Farm claim: this run holds the farm claim as owner ${OWNER} (${CLAIM}). Run sync-hosts.sh, og2 prove and start t2 runs or the og2 grind only right after '${CLAIM_REFRESH}' exits 0 (it fails unless the claim is ours; 'check' is no proof). Exit 2: another owner holds it: start nothing and stop. Run sync-hosts.sh as 'FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh HOST...'.
- Farm: t2 hosts ${HOSTS}, og2 grind hosts ${GRIND_HOSTS}. Name them on every t2 run (--hosts ${HOSTS}, two words; less a host t2's own preflight refused in this cycle or the freeze, and no other) and wherever a host list is given. Bigfoot is never a test or grind host; only Chopin talks to Bigfoot. apt-get always -y. No vm-store push. testvm/sync-hosts.sh runs only from ${REPO} on ${BRANCH} with the host list named (never bare), never from a worktree, never with testvm/ or stick/ dirty, only while no t2/bs2 run or og2 grind of this machine is live and no host has /bkoscratch/test2/batch-running.json, and only right after the claim refresh exits 0. Only the cycle Start agent moves ${LOOP_WT}. holt-warm tags start with ${OWNER}- . Heavy work in /mnt/bko-ram under cmp-run.sh reservations (og2 does that itself). No admission overcommit or memory-risky tuning (unattended run). No install or fetch (spec §7.3: the user's).
- Restore fidelity first: never change restore output for hardening.${APPROVED.length ? ` The user pre-approved output changes ONLY for: ${APPROVED.join(', ')}.` : ''} Any other fix that changes what a restore writes: do not make it (spec §9: commit the failing test #[ignore]d with the SIG, put the fix as a patch in user_item, set output_change=true).
- The loop may add holt corpus cases and og2 regression tests (holt/tests/og2_regress.rs, rescue/tests/og2_regress.rs, fixtures). og2 code, shims or plant switches never go into committed holt or rescue sources; D9 is not edited.
- Bins: ${ROUND ? `the bin round is ${ROUND}` : 'use the promoted bin round (BUILD-INFO in ~/backotter-work/bko-bin on chopin)'}. Promote nothing, rebuild no rescue image, build no bin round. Images: ${IMAGES ? `the current images are ${IMAGES}` : 'the current published images'}; never rebuilt, never vm-updated, never booted in place (the fault guest runs only under --snapshot, by og2).
- Out of scope unless the user said otherwise: BackShot1, any bs2 word or BackShot2 run (og2's own bs2lib runs are covered by the approval, family og2, BS2_NO_LEDGER=1), physical testbeds, git push of main, promoting holt-bin or bko-bin.
- Notes: ${D}/NOTES.md (append; create if missing), logs and pidfiles in ${D}/out. og2's store: ${OG2_ROOT} (findings.jsonl, findings/SIG/, findings/bundles/, fork-items/); og2 words take ${OG2_ENV} in front. Nightly toolchain: ${NIGHTLY}. t2 usage and --harness-stop 4: docs/ottergrind1.md.${PRIOR.length ? ` Earlier rounds' notes (tail only): ${PRIOR.join(' ')}.` : ''} Keep t2 self-test green.
- Deadlines: no new cycle work after ${CUTOFF}; the final report by ${REPORT_BY}; nothing of this run may still run at ${HARD_STOP}.${DEFERRED ? `\n- Deferred (list them in the report, do not work on them): ${DEFERRED}` : ''}${CONTEXT ? `\n- Run context from the user: ${CONTEXT}` : ''}
- TOKEN RULES: never read a whole log, serial console, report or findings store into your context: grep -n/-c, tail -n 40, head, wc, jq or python3 one-liners; write long findings to files under ${D}/out and quote only short excerpts. Do not re-read files.
- SUBAGENT RULE: ending your turn ends you for good. NEVER use Monitor or run_in_background to wait, and never return 'waiting'. Wait only with foreground Bash loops (until <cond>; do sleep 30; done, timeout 600000), repeated as needed.
- Start every t2 run detached, as one foreground Bash call: cd ${LOOP_WT} && ${runSh('PIDFILE', '<Family>', 'LOG')} ${T2} <Family> ... --hosts ${HOSTS} . It returns at once, and has written "PID <Family> LOG" to PIDFILE with t2's own pid (no '&', no $!: that can be a wrapper's pid; a plain background start breaks t2's stop). One run after another: ${OG}/run-after.sh PID CUTOFF_UTC ${T2} ... as the command of the same t2-detached.py call.
`
// t2 refuses a whole run (exit 2) when one host fails its preflight: what the Start and freeze agents do then.
const refusedHost = (more) => `Start the first run and see that it passed t2's preflight before the others: until grep -qE ' run t2|preflight refuses' LOG || ! kill -0 PID 2>/dev/null; do sleep 5; done . If its log says "t2: preflight refuses: HOST: why; ...", t2 started nothing on any host: start that run again at once with the same word, --hosts ${HOSTS} less the hosts it named, and a new log name (…-2.log), and give the later runs the same shorter list; never leave the net out for one host, never lower or work around t2's floor, and free nothing on the host. Look at the later runs' logs the same way (not at one that is meant to start later). Name each dropped host with t2's reason in ${D}/NOTES.md, in reason and in dropped ({host, family, why}).${more || ''}`

// ---- schemas ----------------------------------------------------------------------------------
const CMD_SCHEMA = { type: 'object', properties: { exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['exit_code', 'output'] }
const USAGE_SCHEMA = { type: 'object', properties: { available: { type: 'boolean' }, pct: { type: 'number' }, limit: { type: 'string' }, resets: { type: 'string' }, note: { type: 'string' } }, required: ['available', 'pct'] }
const WAIT_SCHEMA = { type: 'object', properties: { done: { type: 'boolean' }, exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['done', 'exit_code', 'output'] }
// FIX: OtterGrind1's, plus regress_test, bundle, sigs, swept (spec §8.2) and the facts §5.6's
// small-bundle rule needs (files, diff_lines, only_checks, unsafe_code, touches_load, output_change).
const FIX_SCHEMA = { type: 'object', properties: {
  id: { type: 'string' }, fixed: { type: 'boolean' }, commits: { type: 'array', items: { type: 'string' } },
  retest: { type: 'string' }, makes_due: { type: 'string' }, user_item: { type: 'string' }, summary: { type: 'string' }, touches_restore: { type: 'boolean' },
  regress_test: { type: 'string' }, bundle: { type: 'string' }, sigs: { type: 'array', items: { type: 'string' } }, swept: { type: 'array', items: { type: 'string' } },
  files: { type: 'array', items: { type: 'string' } }, diff_lines: { type: 'number' }, only_checks: { type: 'boolean' },
  unsafe_code: { type: 'boolean' }, touches_load: { type: 'boolean' }, output_change: { type: 'boolean' },
  user_item_sigs: { type: 'array', items: { type: 'string' } } },
  required: ['id', 'fixed', 'commits', 'retest', 'summary', 'touches_restore'] }
const DROPPED = { type: 'array', items: { type: 'object', properties: { host: { type: 'string' }, family: { type: 'string' }, why: { type: 'string' } }, required: ['host', 'why'] } }
const START_SCHEMA = { type: 'object', properties: {
  stop: { type: 'boolean' }, reason: { type: 'string' }, now_utc: { type: 'string' }, commit: { type: 'string' }, round: { type: 'string' },
  pidfile: { type: 'string' }, og2_run: { type: 'string' }, dropped: DROPPED,
  runs: { type: 'array', items: { type: 'object', properties: { family: { type: 'string' }, run_id: { type: 'string' }, cells: { type: 'string' }, log: { type: 'string' } }, required: ['family', 'log'] } } },
  required: ['stop', 'reason', 'now_utc', 'runs', 'pidfile', 'og2_run'] }
const KINDS = ['bug', 'flake', 'lines-only', 'harness', 'upstream', 'infra', 'weak-test', 'output-change', 'known', 'regressed', 'unminimized', 'user-fork']
const MOVE_KINDS = ['flake', 'harness', 'upstream', 'infra', 'output-change', 'known', 'user-fork']
// CLS: OtterGrind1's, plus kinds weak-test, output-change, known, regressed, unminimized, user-fork and
// sig, source, bundle, merged_from (spec §8.2); og2's bundles (as og2 bundle wrote them, after Classify's
// merges) and the SIGs Classify moved out of them.
const CLS_SCHEMA = { type: 'object', properties: {
  now_utc: { type: 'string' }, results: { type: 'string' },
  auto_accepted: { type: 'array', items: { type: 'string' } },
  failures: { type: 'array', items: { type: 'object', properties: {
    id: { type: 'string' }, family: { type: 'string' }, run_id: { type: 'string' }, cell: { type: 'string' }, host: { type: 'string' },
    kind: { type: 'string', enum: KINDS },
    evidence: { type: 'string' }, records: { type: 'string' }, tool: { type: 'string', enum: ['restic', 'rustic', ''] }, tool_version: { type: 'string' },
    sig: { type: 'string' }, source: { type: 'string' }, bundle: { type: 'string' }, merged_from: { type: 'array', items: { type: 'string' } } },
    required: ['id', 'family', 'run_id', 'cell', 'kind', 'evidence'] } },
  bundles: { type: 'array', items: { type: 'object', properties: {
    id: { type: 'string' }, file: { type: 'string' }, files: { type: 'array', items: { type: 'string' } }, sigs: { type: 'array', items: { type: 'string' } },
    cks: { type: 'array', items: { type: 'string' } }, handoff: { type: 'string' }, kind: { type: 'string', enum: KINDS }, class: { type: 'string' },
    regressed: { type: 'boolean' }, count: { type: 'number' }, deferred: { type: 'boolean' }, after: { type: 'string' },
    source: { type: 'string' }, merged_from: { type: 'array', items: { type: 'string' } } },
    required: ['id', 'file', 'sigs', 'handoff'] } },
  moved: { type: 'array', items: { type: 'object', properties: {
    sig: { type: 'string' }, kind: { type: 'string', enum: MOVE_KINDS }, bundle: { type: 'string' }, summary: { type: 'string' }, evidence: { type: 'string' } },
    required: ['sig', 'kind', 'summary'] } },
  notes: { type: 'string' } }, required: ['now_utc', 'results', 'failures', 'bundles', 'moved', 'notes'] }
const LINES_SCHEMA = { type: 'object', properties: { guest: { type: 'string' }, verdict: { type: 'string', enum: ['accepted', 'bug', 'unsure'] }, accepted_cmd: { type: 'string' }, reason: { type: 'string' } }, required: ['guest', 'verdict', 'reason'] }
const REV_SCHEMA = { type: 'object', properties: { ok: { type: 'boolean' }, problems: { type: 'array', items: { type: 'object', properties: { sev: { type: 'string', enum: ['S1', 'S2', 'S3'] }, bundle: { type: 'string' }, where: { type: 'string' }, what: { type: 'string' }, fix: { type: 'string' } }, required: ['sev', 'where', 'what'] } }, not_small: { type: 'array', items: { type: 'string' } }, summary: { type: 'string' } }, required: ['ok', 'problems', 'summary'] }
const FZ_SCHEMA = { type: 'object', properties: { started: { type: 'boolean' }, reason: { type: 'string' }, now_utc: { type: 'string' }, commit: { type: 'string' }, round: { type: 'string' }, pidfile: { type: 'string' }, logs: { type: 'string' }, families: { type: 'string' }, dropped: DROPPED }, required: ['started', 'reason', 'now_utc'] }

// ---- agents that die ---------------------------------------------------------------------------
// agent() gives null when its agent died (an API error: smoke 0 lost two fixers to a refused connection) or
// was skipped.  ask() pauses (a scripted sleep, which also shows that agents answer again), starts it once
// more, told to look first at what the dead one left, and keeps the list for Close, the report and the result.
const died = []
const AGAIN = `AN EARLIER AGENT HAD THIS SAME TASK AND DIED before it answered (an API error, not the task's fault). Before anything else look at what it left, and go on from there; do nothing twice:
- 'git -C ${REPO} status --short', 'git -C ${REPO} log --oneline -8', and 'git diff' of your task's files only. Uncommitted changes there that are plainly this task's are its work: take them over, finish them or take them out yourself. A commit that names your task is its commit: check it, do what is missing, return it as yours. Any other change is another session's: leave it alone.
- Runs it started (the pidfile, locks and logs your task names): return the live ones as this task's; start none a second time.
- Files and notes it wrote (${D}/NOTES.md, ${D}/out): do not add the same section twice.
Then do the task:

`
const ask = async (prompt, opts, how) => {
  const first = await agent(prompt, opts)
  if (first !== null && first !== undefined) return first
  const d = { label: opts.label, again: 'not started again' }
  died.push(d)
  if (how === 'once') { log(`${opts.label}: the agent died`); return null }
  for (let i = 0, up = !RETRY_PAUSE_S; i < 3 && !up; i++) {
    up = !!(await agent(`Run exactly this one shell command as a single foreground Bash call (timeout 600000 ms) from ${REPO}, and nothing else: sleep ${RETRY_PAUSE_S}
Return its exit code and its output (the last 20 lines at most).`, { label: `${opts.label}:pause${i}`, phase: opts.phase || 'Guard', model: M_WAIT, effort: E_LIGHT, schema: CMD_SCHEMA }))
  }
  const r = await agent(how === 'same' ? prompt : AGAIN + prompt, { ...opts, label: `${opts.label}:again` })
  d.again = r !== null && r !== undefined ? 'the second one answered' : 'the second one died too'
  log(`${opts.label}: the agent died; ${d.again}`)
  return r
}
const diedText = () => died.length ? died.map(d => `${d.label} (${d.again})`).join(', ') : 'none'

// ---- scripted commands and guards ---------------------------------------------------------------
const runCmd = (label, cmd, phase, toMs) => ask(`Run exactly this one shell command as a single foreground Bash call (timeout ${toMs || 120000} ms) from ${REPO}, and nothing else: ${cmd}
Return its exit code and its output (the last 20 lines at most).`, { label, phase: phase || 'Guard', model: M_WAIT, effort: E_LIGHT, schema: CMD_SCHEMA }, 'same')
// A scripted command that may outlive one Bash call: started detached, its exit code to a file, waited for.
// Started once per launch and tag (a log newer than out/launch.stamp: it was): an agent that takes over from a
// dead one, or a resumed workflow, only waits.
const longCmd = (label, cmd, tag, maxMin, phase) => ask(`Run one scripted command that may take up to ${maxMin} minutes, and nothing else.
1. Start it detached, as one foreground Bash call from ${REPO}: if [ ${D}/out/${tag}.log -nt ${STAMP} ]; then echo 'started already'; else mkdir -p ${D}/out && rm -f ${D}/out/${tag}.exit && { nohup bash -c ${q(`(${cmd}); echo $? > ${D}/out/${tag}.exit`)} > ${D}/out/${tag}.log 2>&1 & }; fi
CMD: ${cmd}
2. Wait for ${D}/out/${tag}.exit with foreground Bash loops (until test -s ${D}/out/${tag}.exit; do sleep 30; done, timeout 540000 ms), repeated, at most ${maxMin} minutes in all. Never signal anything.
Return exit_code = the number in ${D}/out/${tag}.exit (-1 if it never came) and output = the last 15 lines of ${D}/out/${tag}.log.`, { label, phase: phase || 'Guard', model: M_WAIT, effort: E_LIGHT, schema: CMD_SCHEMA }, 'same')

const usageOk = async (where) => {
  if (!PAUSE_PCT) return true
  for (let i = 0; i <= USAGE_WAITS; i++) {
    const u = await ask(`${i ? 'First wait about 55 minutes: run "sleep 540" as a foreground Bash call (timeout 600000 ms) six times in a row, and also run "' + CLAIM_REFRESH + '" once. Then ' : ''}Read this Claude account's plan usage: use ToolSearch with the query "get_usage" to find a usage tool (for example mcp__ccd_session_mgmt__get_usage) and call it. Return available=true and pct = the HIGHEST percent used among the plan limits that apply (5-hour, weekly, per-model weekly), with that limit's name and reset time. If no such tool exists, or every limit is not_applicable or unavailable, return available=false, pct=0 and say why in note. Do nothing else.`,
      { label: `usage:${where}:${i}`, phase: 'Guard', model: M_WAIT, effort: E_LIGHT, schema: USAGE_SCHEMA }, 'once')
    if (!u || !u.available) { if (!i) log(`usage guard at ${where}: no reading (${u ? u.note || '' : 'agent failed'}); going on`); return true }
    if (u.pct < PAUSE_PCT) { if (i) log(`usage ${u.pct}% at ${where}: going on`); return true }
    log(`usage ${u.pct}% (${u.limit || '?'}, resets ${u.resets || '?'}) >= ${PAUSE_PCT}% at ${where}: paused (check ${i + 1} of ${USAGE_WAITS + 1})`)
  }
  return false
}

const deadlines = { cutoff: CUTOFF, report_by: REPORT_BY, hard_stop: HARD_STOP }
if (A.launch) {   // the plan's figures for the launch confirmation (§8.4's example)
  const h = Math.max(0, (epochOf(CUTOFF) - epochOf(isoArg('launch'))) / 3600)
  deadlines.grind_hours = h
  deadlines.cycles = Math.floor(h / CYCLE_H)
  deadlines.slot_hours = deadlines.cycles * 144
}
log(`OtterGrind2 ${LABEL} on ${BRANCH} as ${OWNER}: sources ${SOURCES.join(',')}${S1_ONLY ? ' (S1-only budget)' : ''}${SMOKE ? ', smoke' : ''}; cutoff ${CUTOFF}, report by ${REPORT_BY}, hard stop ${HARD_STOP}`)

phase('Guard')
const setupLines = [`mkdir -p ${D}/out && touch ${STAMP}`]
if (BUDGETS) setupLines.push(`printf '%s\\n' ${q(JSON.stringify(BUDGETS))} > ${D}/out/budgets.json`)
if (LANES) setupLines.push(`printf '%s\\n' ${q(JSON.stringify(LANES))} > ${D}/out/lanes.json`)
setupLines.push(`printf '\\n## OtterGrind2 ${LABEL} launched (%s): branch ${BRANCH}, owner ${OWNER}, sources ${SOURCES.join(',')}, cutoff ${CUTOFF}, report_by ${REPORT_BY}, hard_stop ${HARD_STOP}${SMOKE ? ', smoke' : ''}\\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`)
const setup = await runCmd('setup', setupLines.join(' && '))
if (!setup || setup.exit_code !== 0) return { stopped: 'setup', setup, deadlines }

if (PRE) {
  // preflight --og2 runs OG2-3's testvm/og2/preflight-og2 (Phase 2 applied testvm/og2/phase2/preflight-og2.diff);
  // a checkout from before Phase 2 runs the two side by side.
  const base = `${OG}/preflight --owner ${OWNER} --branch ${BRANCH} --hosts ${HOSTS} --no-forks${ROUND ? ' --round ' + ROUND : ''}${PRE_ARGS ? ' ' + PRE_ARGS : ''}`
  const pf = await runCmd('preflight', `cd ${REPO} && if grep -q -- '--og2' ${OG}/preflight; then ${base} --og2 && ${OG2_ENV} ${REPO}/testvm/og2/preflight-og2 --hosts ${GRIND_HOSTS}; else ${base} && ${OG2_ENV} ${REPO}/testvm/og2/preflight-og2 --hosts ${GRIND_HOSTS}; fi`, 'Guard', 300000)
  if (!pf || pf.exit_code !== 0) {
    log(`preflight failed: ${pf ? pf.output.slice(-400) : 'agent failed'}; nothing started`)
    return { stopped: 'preflight', preflight: pf, deadlines }
  }
}
const took = await runCmd('claim:take', CLAIM_TAKE)
if (!took || took.exit_code !== 0) {
  log(`farm claim not taken: ${took ? took.output.slice(-300) : 'agent failed'}; nothing started`)
  return { stopped: 'farm claim', claim: took, deadlines }
}
log(`farm claim: ${took.output.trim().split('\n').pop()}`)

// ---- prove: the first cycle of a launch (§8.3 phase 2, §10) -------------------------------------
let proof = null
if (CANARY && !A.freeze_only) {
  phase('Prove')
  proof = await longCmd('prove:canary', `${CLAIM_REFRESH} && ${OG2_ENV} ${OG2} prove --canary --host ${PROVE_HOST || GRIND_HOSTS} --run og2-${LABEL}-prove-$(date -u +%Y%m%dT%H%M%SZ)${TOOLS ? ' --tools ' + TOOLS : ''}`, 'prove', 240, 'Prove')
  if (!proof || proof.exit_code !== 0) {
    log(`og2 prove --canary: a plant was MISSED or the prove failed (${proof ? proof.output.slice(-300) : 'agent failed'}): the run stops before any grind`)
    await runCmd('prove:note', `printf '\\n## STOPPED (%s): og2 prove --canary failed; see ${D}/out/prove.log\\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Prove')
    const rel = await runCmd('claim:release', `${CLAIM} release --owner ${OWNER}`, 'Prove')
    return { stopped: 'prove', proof, deadlines, claim_released: !!(rel && rel.exit_code === 0) }
  }
  log(`og2 prove --canary: ${proof.output.trim().split('\n').filter(l => /og2 prove/.test(l)).join('; ').slice(0, 300)}`)
}

// ---- fixers, fork items, review -------------------------------------------------------------------
const FIRST_LOOK = `First 'git -C ${REPO} status --short' and 'git -C ${REPO} log --oneline -8': this task may have been begun before (a resumed run, an agent that died). An uncommitted change in your task's files that is plainly this task's fix: take it over. A commit that names your task: check it, finish it, return it. Any other change is another session's: leave it alone.`
const BUILD_RULE = `Every cargo build writes gigabytes to a host's SSD: while you work run only the tests you need ('testvm/holt-warm test TAG -- FILTER'), and the whole suite once, before the commit.`
const fixPrompt = (c, text, extra) => `You are a High-effort fixer in OtterGrind2 ${LABEL} (cycle ${c}) for backotter. ${RULES}
${FIRST_LOOK}
TASK: ${text}
${extra || ''}
Do: confirm from the records (do not rerun anything to reproduce unless the records cannot show the cause), find the root cause, write a failing test first where the code has tests, make the smallest correct fix, run the unit tests and the local checks of what you touched (t2 self-test, holt cargo test via testvm/holt-warm, og2 self-test --no-inventory, shellcheck, py tests) and commit. ${BUILD_RULE} Do NOT start or wait for any farm rerun (no t2 Family run, no og2 grind or prove): the next cycle reruns every cell your commit makes due, and that is the proof; say in retest which cells it makes due. Flakes get a real fix too unless the cause is clearly outside the repo. Do not run sync-hosts.sh. If out of reach, say exactly why. Set touches_restore=true if any commit changes holt/src (non-test code) or anything that changes what a restore writes; false for harness, test, guest-spec, docs-only changes. Return the schema.`

const bundlePrompt = (c, b, tag) => `You are a High-effort fixer in OtterGrind2 ${LABEL} (cycle ${c}), bundle ${b.id}: ${(b.files && b.files.length ? b.files : [b.file]).join(', ')}. ${RULES}
${FIRST_LOOK}
Then read ${b.handoff} (HANDOFF.md, at most 6 KB): it holds each SIG's summary, top frames, minimized input, its regress test (already written and failing, by og2 regress), the failing output and the replay command. Then that file and its tests. Do NOT read job logs or the findings store: the HANDOFF holds what you need.
SIGs: ${b.sigs.join(' ')}${b.kind === 'weak-test' ? '\nThis is a weak-test bundle (a surviving mutant): write the test only, no code change, then run ' + OG2_ENV + ' ' + OG2 + ' check-weak <your commit> (it must report the mutant killed).' : ''}
Three tasks (spec §5.6):
1. Make every listed regress test pass with the smallest fix.
2. Look in the same file for the same pattern (the same unchecked read, the same arithmetic, the same missing bound), and fix and test each instance (list them in swept).
3. Change nothing outside that file and its tests, and nothing that changes restore output (spec §9: that is an output-change user item: output_change=true; the fix as 'git diff' in ${D}/out/user-item-${b.id}.patch, taken out of the checkout again, that path in user_item; the SIGs only it would fix in user_item_sigs; the test committed #[ignore]d with its SIG). The loop marks those SIGs as user items: they are not bundled again.
A panic on hostile input becomes an Err, never a new panic or abort; a debug-only overflow in size arithmetic that is known (H2-03) stays known; making it checked changes release output: user_item.
Local checks only: holt via 'testvm/holt-warm test ${tag}' (your own tag), rescue via '~/.cargo/bin/cargo +1.95.0 test --locked --offline' in rescue (on this controller), then '${OG2_ENV} ${OG2} replay ${b.sigs.map(s => '--sig ' + s).join(' ')}': every listed SIG must pass (it says so when another fixer's replay holds the same copy, and waits: let it). ${BUILD_RULE} Commit (one commit for the bundle, message naming the SIGs). No farm rerun, no og2 grind or prove, no sync-hosts.sh.
Return the schema: id=${b.id}, bundle=${b.id}, sigs (the SIGs your fix makes pass), regress_test (the test names), swept, files (every NON-test file your commits change), diff_lines (added+removed lines of your commits, from git show --numstat), only_checks (true when the change only adds checks, returns errors or clamps values), unsafe_code (any unsafe block touched), touches_load (anything under holt/src/load), output_change, touches_restore (true when a commit changes non-test holt/src or restore output).`

// §5.6: small = one parser file and its tests, only checks/errors/clamps, at most 60 diff lines.
const isSmall = (fx) => !!(fx && (fx.files || []).length === 1 && typeof fx.diff_lines === 'number' && fx.diff_lines <= 60 &&
  fx.only_checks && !fx.unsafe_code && !fx.touches_load && !fx.output_change)

const reviewPrompt = (c, what, items) => `Adversarial review (read-only: change nothing, run nothing heavy) of OtterGrind2 ${LABEL} cycle ${c}: ${what}. ${RULES}
${items}
Read 'git show' of each commit and only what you need around it${/bundle/.test(what) ? ' (the diffs, the HANDOFFs and the tests)' : ''}. Hunt for: wrong root cause, a panic turned into a silent wrong value instead of an error, restore-output changes not pre-approved, swallowed errors, bounds too tight for valid input (a real disk's table, a real dump), tests that do not test the change, weakened or skipped tests, other sessions' hunks swept in, Test2 re-keying more cells than needed. S1 = breaks backups/restores or test validity; S2 = real bug likely to bite; S3 = minor. Name the bundle of each problem. List in not_small any bundle that is not small by the rule (one parser file and its tests, only checks/errors/clamps, at most 60 diff lines, no load, no restore output, no unsafe). ok=true only if no S1/S2. Return the schema.`

const userItems = []
const reviewOne = async (c, id, what, fx, isRefix) => {
  if (!fx || !fx.commits || !fx.commits.length || !fx.touches_restore) return { fix: fx }
  const rv = await ask(reviewPrompt(c, `${isRefix ? 'the refix of ' : ''}${id}`, `Item ${id}: ${String(what).slice(0, 1500)}\nFixer said: ${JSON.stringify(fx).slice(0, 4000)}\nCommits: ${fx.commits.join(' ')}`),
    { label: `c${c}:review:${id}${isRefix ? ':2' : ''}`, phase: 'Review', schema: REV_SCHEMA, model: M_FIX, effort: E_FIX })
  const bad = rv ? rv.problems.filter(p => p.sev !== 'S3') : []
  log(`c${c} review ${id}${isRefix ? ' (refix)' : ''}: ${rv ? (rv.ok ? 'ok' : bad.length + ' S1/S2') : 'agent failed'}`)
  return { fix: fx, review: rv, bad }
}
// One refix at most; S1/S2 again after it: a user item (§5.6, §8.3 Review).
const refixed = async (c, id, what, fx, bad, prompter) => {
  if (!bad || !bad.length) return null
  const fx2 = await ask(prompter(`Review of your earlier fix for ${id} (commits ${fx.commits.join(' ')}) found: ${JSON.stringify(bad)}. Original item: ${String(what).slice(0, 1500)}`, 'Fix the review problems in new commits; if you disagree with a finding, show evidence.'),
    { label: `c${c}:refix:${id}`, phase: 'Review', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
  const r2 = await reviewOne(c, id, what, fx2, true)
  if (r2.bad && r2.bad.length) { userItems.push({ c, id, why: 'S1/S2 again after the refix', problems: r2.bad }); log(`c${c} ${id}: S1/S2 again after the refix: a user item`) }
  return { refix: fx2, review2: r2.review }
}
const reviewed = async (c, label, what, fx) => {
  const r = await reviewOne(c, label, what, fx, false)
  if (!r.bad || !r.bad.length) return r.review ? { ...fx, review: r.review } : fx
  const rf = await refixed(c, label, what, fx, r.bad, (t, e) => fixPrompt(c, t, e))
  return { ...fx, review: r.review, ...rf }
}

// Fork items are scripted (§5.6): Classify's user-fork row is enough, no agent judges or writes one.
// --round: a must-have README field (og2lib/forkitem.py MUST_HAVE); the round the cycle's Start named.
const roundNow = () => lastRound || ROUND || 'promoted'
const forkItems = []
const forkT2 = async (c, f) => {
  const cells = String(f.cell).split(/\s+/).filter(Boolean)
  const runs = String(f.run_id).split(/\s+/).filter(Boolean)
  const out = []
  for (let i = 0; i < cells.length; i++) {
    const run = runs[Math.min(i, runs.length - 1)] || f.run_id
    const cmd = `cd ${REPO} && ${OG2_ENV} ${OG2} fork-item --t2-row ${q(`${f.family}:${run}:${cells[i]}`)}${f.tool ? ' --tool ' + f.tool : ''}${f.tool_version ? ' --tool-version ' + q(f.tool_version) : ''} --round ${q(roundNow())} --summary ${q(String(f.evidence).slice(0, 200))}${f.records ? ' --explain ' + q(f.records) : ''}`
    const r = await runCmd(`c${c}:fork-item:${cells[i]}`, cmd, 'Triage')
    log(`c${c} user-fork ${f.family} ${cells[i]}: fork item ${r && r.exit_code === 0 ? 'written' : 'NOT written: ' + (r ? r.output.slice(-200) : 'agent failed')}`)
    forkItems.push({ c, t2_row: `${f.family}:${run}:${cells[i]}`, ok: !!(r && r.exit_code === 0) })
    out.push(r)
  }
  return { c, f, fork_items: out }
}
const forkSig = async (c, m) => {
  const r = await runCmd(`c${c}:fork-item:${m.sig}`, `cd ${REPO} && ${OG2_ENV} ${OG2} fork-item ${q(m.sig)} --round ${q(roundNow())} --summary ${q(String(m.summary).slice(0, 200))}${m.evidence ? ' --evidence ' + q(m.evidence) : ''}`, 'Triage')
  log(`c${c} user-fork ${m.sig}: fork item ${r && r.exit_code === 0 ? 'written' : 'NOT written'}`)
  forkItems.push({ c, sig: m.sig, ok: !!(r && r.exit_code === 0) })
  return { c, moved: m, fork_item: r }
}

// t2's non-PASS rows: OtterGrind1's triage, with user-fork to og2 fork-item and output-change to the user.
const triage = (c, f) => (async () => {
  if (f.kind === 'user-fork') return forkT2(c, f)
  if (['upstream', 'known', 'unminimized'].includes(f.kind)) { log(`c${c} ${f.kind} ${f.cell}: recorded`); return { c, f, note: f.kind } }
  if (f.kind === 'output-change') { userItems.push({ c, id: f.cell, why: 'output-change (§9)', evidence: f.evidence }); log(`c${c} output-change ${f.cell}: a user item`); return { c, f, note: 'user item' } }
  if (f.kind === 'lines-only') {
    const r = await ask(`Guest-lines review, OtterGrind2 ${LABEL} cycle ${c}. ${RULES}
GuestTest2 run ${f.run_id}, guest ${f.cell}, host ${f.host || '?'}: TO-CLASS (new log lines are all that is wrong; the ledger row itself says FAIL), matching nothing accepted before. Evidence: ${f.evidence}. Records: ${f.records || ''}.
Read every new line (t2 guest-lines ${f.run_id} --show ${f.cell}); decide adversarially: benign churn (accept) or a defect in the guest, its update, or our harness (bug). Default to bug if a line shows an error our code could cause. If all benign, run '${T2} guest-lines ${f.run_id} --accept ${f.cell}' from ${LOOP_WT} (one guest per call). Return the schema.`, { label: `c${c}:lines:${f.cell}`, model: M_LIGHT, effort: E_LIGHT, phase: 'Triage', schema: LINES_SCHEMA })
    if (r && r.verdict !== 'accepted') {
      let fx = await ask(fixPrompt(c, `Guest ${f.cell}, GuestTest2 run ${f.run_id}: lines review says ${r.verdict}: ${r.reason}. Evidence: ${f.evidence}. Records: ${f.records || ''}`), { label: `c${c}:fix:${f.cell}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
      fx = await reviewed(c, f.cell, f.evidence, fx)
      log(`c${c} fix ${f.cell}: ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') : 'NOT fixed') : 'agent failed'}`)
      return { c, f, lines: r, fix: fx }
    }
    log(`c${c} lines ${f.cell}: ${r ? r.verdict : 'agent failed'}`)
    return { c, f, lines: r }
  }
  const fx = await ask(fixPrompt(c, `${f.kind.toUpperCase()} in ${f.family} run ${f.run_id}, cell ${f.cell} on ${f.host || '?'}: ${f.evidence}. Records: ${f.records || ''}`,
    f.kind === 'infra' ? 'Classed infra: confirm it really is the host or network; if so change no code and say what the user should look at; if our code made it worse (missing retry or timeout), fix that.' : ''),
    { label: `c${c}:fix:${f.cell}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX }).then(x => reviewed(c, f.cell, f.evidence, x))
  log(`c${c} fix ${f.cell}: ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') : 'NOT fixed') : 'agent failed'}`)
  return { c, f, fix: fx }
})()

// ---- og2 bundles (§5.6) ---------------------------------------------------------------------------
const CLASS_RANK = { asan: 0, oom: 1, panic: 2, timeout: 3 }
const rankOf = (b) => [b.regressed ? 0 : 1, (b.class && b.class.replace(/^asan-.*/, 'asan') in CLASS_RANK) ? CLASS_RANK[b.class.replace(/^asan-.*/, 'asan')] : 9, -(b.count || b.sigs.length)]
const byRank = (a, b) => { const x = rankOf(a), y = rankOf(b); for (let i = 0; i < x.length; i++) if (x[i] !== y[i]) return x[i] - y[i]; return 0 }
// Two live bundles never name the same file, across cycles too: each bundle waits for the last one on its files.
const liveFiles = new Map()
const onFiles = (files, fn) => {
  const prev = Promise.all(files.map(f => liveFiles.get(f) || Promise.resolve()))
  const p = prev.then(fn)
  const settled = p.then(() => {}, () => {})
  for (const f of files) liveFiles.set(f, settled)
  return p
}
const closedSigs = new Set()
// §9: a SIG whose fix changes restore output is the user's: og2 keeps it open and bundles it no more.
const markUser = async (c, id, sigs, why, patch) => {
  if (!sigs.length) return null
  const r = await runCmd(`c${c}:user-item:${id}`, `cd ${REPO} && ${OG2_ENV} ${OG2} user-item ${sigs.map(q).join(' ')} --why ${q(String(why || 'its fix changes restore output').slice(0, 400))}${patch && /^[^\s']+\.patch$/.test(patch) ? ' --patch ' + patch : ''}`, 'Triage')
  log(`c${c} user item ${id}: ${sigs.join(' ')}: ${r && r.exit_code === 0 ? 'marked in the store' : 'NOT marked: ' + (r ? r.output.slice(-200) : 'agent failed')}`)
  return r
}
// A bundle no sweep closed (no commit, a dead fixer, merged into another) must not stay live: og2 bundle would
// hold its SIGs, and any later bundle on its file, back for good.
const bundleDone = (c, id, why) => runCmd(`c${c}:bundle-done:${id}`, `cd ${REPO} && ${OG2_ENV} ${OG2} bundle-done ${q(id)} --why ${q(why)}`, 'Triage')
const sweep = async (c, b, fx) => {
  // §5.6 sweep replay: every other open SIG whose CK file is FILE or whose stack passes through it.
  const outs = []
  for (const file of (b.files && b.files.length ? b.files : [b.file])) {
    const r = await runCmd(`c${c}:sweep:${b.id}:${file}`, `cd ${REPO} && ${OG2_ENV} ${OG2} replay --open --file ${q(file)} --bundle ${b.id} --commit ${fx.commits[fx.commits.length - 1]} --json | python3 -c 'import json,sys;d=json.load(sys.stdin);print("CLOSED",*d.get("closed",[]));print("OPEN",*d.get("still_open",[]))'`, 'Triage', 600000)
    const m = r && /^CLOSED(.*)$/m.exec(r.output || '')
    const closed = m ? m[1].trim().split(/\s+/).filter(Boolean) : []
    for (const s of closed) closedSigs.add(s)
    outs.push({ file, exit_code: r ? r.exit_code : null, closed })
  }
  const n = outs.reduce((a, o) => a + o.closed.length, 0)
  log(`c${c} sweep after ${b.id}: ${n} SIG(s) closed${n ? ' (' + outs.flatMap(o => o.closed).join(' ') + ')' : ''}`)
  return outs
}
const runBundle = (c, b, tag) => onFiles(b.files && b.files.length ? b.files : [b.file], async () => {
  const sigs = b.sigs.filter(s => !closedSigs.has(s))
  const merged = async () => { for (const id of (b.merged_from || []).filter(x => x !== b.id)) await bundleDone(c, id, `merged into ${b.id}`) }
  if (!sigs.length) {
    log(`c${c} ${b.id}: every SIG closed by an earlier sweep: no fixer`)
    await bundleDone(c, b.id, 'every SIG closed by an earlier sweep')
    await merged()
    return { c, bundle: b, skipped: 'swept' }
  }
  const bb = { ...b, sigs }
  const fx = await ask(bundlePrompt(c, bb, tag), { label: `c${c}:fix:${b.id}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
  log(`c${c} fix ${b.id} (${sigs.length} SIG${sigs.length > 1 ? 's' : ''}): ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') : 'NOT fixed') : 'agent failed'}`)
  const fixes = !!(fx && fx.commits && fx.commits.length)
  const sw = fixes ? await sweep(c, bb, fx) : []
  if (fx && fx.output_change) {
    const named = (fx.user_item_sigs || []).filter(s => sigs.includes(s))
    const rest = sigs.filter(s => !(fixes && (fx.sigs || []).includes(s)) && !closedSigs.has(s))
    const us = named.length ? named : rest
    userItems.push({ c, id: b.id, why: 'output-change (§9)', sigs: us, user_item: fx.user_item })
    await markUser(c, b.id, us, fx.summary, fx.user_item)
  }
  if (!fixes) await bundleDone(c, b.id, fx ? 'the fixer committed nothing' : 'its fixer died, twice')
  await merged()
  return { c, bundle: bb, fix: fx, sweep: sw }
})
const bundleWhat = (b) => `bundle ${b.id} (${(b.files && b.files.length ? b.files : [b.file]).join(', ')}), SIGs ${b.sigs.join(' ')}, HANDOFF ${b.handoff}`
const reviewBundles = async (c, done) => {
  const need = done.filter(x => x && x.fix && x.fix.commits && x.fix.commits.length && x.fix.touches_restore)
  const small = need.filter(x => isSmall(x.fix))
  const large = need.filter(x => !isSmall(x.fix))
  const batches = []
  let cur = [], lines = 0
  for (const x of small) {
    if (cur.length && (cur.length >= 4 || lines + x.fix.diff_lines > 240)) { batches.push(cur); cur = []; lines = 0 }
    cur.push(x); lines += x.fix.diff_lines
  }
  if (cur.length) batches.push(cur)
  log(`c${c} review: ${small.length} small bundle(s) in ${batches.length} batch(es), ${large.length} on their own`)
  const one = async (x) => {
    const r = await reviewOne(c, x.bundle.id, bundleWhat(x.bundle), x.fix, false)
    const rf = await refixed(c, x.bundle.id, bundleWhat(x.bundle), x.fix, r.bad, (t, e) => bundlePrompt(c, x.bundle, `${OWNER}-og2-refix`) + `\nREFIX: ${t}\n${e}`)
    return { id: x.bundle.id, review: r.review, ...rf }
  }
  const batch = async (bt, i) => {
    const ids = bt.map(x => x.bundle.id)
    const rv = await ask(reviewPrompt(c, `batch ${i + 1}: small bundles ${ids.join(', ')}`, bt.map(x => `- ${bundleWhat(x.bundle)}; commits ${x.fix.commits.join(' ')}; ${x.fix.diff_lines} diff lines; fixer: ${String(x.fix.summary).slice(0, 400)}`).join('\n')),
      { label: `c${c}:review:batch${i + 1}`, phase: 'Review', schema: REV_SCHEMA, model: M_FIX, effort: E_FIX })
    log(`c${c} review batch${i + 1} (${ids.join(',')}): ${rv ? (rv.ok ? 'ok' : rv.problems.filter(p => p.sev !== 'S3').length + ' S1/S2') : 'agent failed'}`)
    const res = []
    for (const x of bt) {
      const id = x.bundle.id
      if (!rv) { res.push(await one(x)); continue }          // no batch verdict: a review of its own
      if ((rv.not_small || []).includes(id)) { res.push(await one(x)); continue }
      const bad = rv.problems.filter(p => p.sev !== 'S3' && p.bundle === id)
      const rf = await refixed(c, id, bundleWhat(x.bundle), x.fix, bad, (t, e) => bundlePrompt(c, x.bundle, `${OWNER}-og2-refix`) + `\nREFIX: ${t}\n${e}`)
      res.push({ id, review: rv, ...rf })
    }
    return res
  }
  const rs = await parallel([...batches.map((bt, i) => () => batch(bt, i)), ...large.map(x => () => one(x))])
  return rs.filter(Boolean).flat()
}
const cycleBundles = (c, bundles, last) => (async () => {
  const sorted = [...bundles].sort(byRank)
  const start = last ? sorted : sorted.filter(b => !b.deferred).slice(0, MAXB)
  const wait = sorted.filter(b => !start.includes(b))
  if (wait.length) {
    log(`c${c}: ${wait.length} bundle(s) wait for the next cycle (max_bundles ${MAXB}): ${wait.map(b => b.id).join(' ')}`)
    await runCmd(`c${c}:bundles-wait`, `printf '\\n### Cycle ${c}: bundles waiting (max_bundles ${MAXB})\\n%s\\n' ${q(wait.map(b => `- ${b.id} ${b.file} ${b.sigs.join(' ')}`).join('\n'))} >> ${D}/NOTES.md`, 'Triage')
  }
  const done = await Promise.all(start.map((b, i) => runBundle(c, b, `${OWNER}-og2-b${i % MAXB}-${c % 2}`).catch(e => ({ c, bundle: b, error: String(e) }))))
  const reviews = await reviewBundles(c, done)
  return { c, bundles: done, reviews, waiting: wait.map(b => b.id) }
})()

// ---- loop bookkeeping (OtterGrind1's) --------------------------------------------------------------
const pending = []
const cycles = []
let paused = null
const track = (p) => { pending.push(p) }
const waitCmd = (pf, guard) => `${CLAIM_REFRESH}; echo "$(date -u +%FT%TZ) refresh exit $?" >> ${D}/out/claim.log; ${OG}/t2-wait.sh ${pf} 520${guard ? ' ' + guard : ''}`
const waiter = (label, ph, pf, guard) => ask(`Run exactly this command up to 6 times in a row, each as one foreground Bash call with timeout 600000 ms, stopping early when it exits 0 or 4: ${waitCmd(pf, guard)}
Do nothing else (never signal any process). Return done=true if the last call exited 0, its exit code, and its output.`,
  { label, phase: ph, model: M_WAIT, effort: E_LIGHT, schema: WAIT_SCHEMA }, 'once')          // the wait loop starts the next
let failRun = 0
const seen = (x) => { failRun = x ? 0 : failRun + 1; return x }
const tooManyFails = () => failRun >= MAX_FAILS
const stopRuns = (label, ph, pidfile, why) => ask(`Stop OtterGrind2 ${LABEL}'s live runs (${why}). ${RULES}
For each line "<pid> <family> <log>" of ${pidfile}, if the pid is alive:
- family og2 (the grind): it must be the pid in ${OG2_ROOT}/.lock-dispatch.json; run '${OG2_ENV} ${OG2} stop' (it proves the pid and sends TERM; it touches the hosts' stop files through the dispatcher). If og2 stop refuses where /proc is missing (macOS), check 'ps -o command= -p <pid>' shows og2 grind or og2 dispatch and the lock's pid matches, then kill -TERM <pid>.
- family og2-replay: 'ps -o command= -p <pid>' must show og2 replay; then kill -TERM <pid>.
- any t2 family: the pid in ${MAC_ROOT}/runs/.lock-<family>.json and the run's run.log first line must match it; then kill -TERM <pid>.
Never anything else, never a host process. Wait (foreground sleep chunks of at most 9 min, up to 30 min) until those pids are gone; a pid that does not match: leave it and say so. Append a short 'Stopped (${why})' section to ${D}/NOTES.md with 'date -u' and what was stopped. Return a one-line summary.`, { label, phase: ph, model: M_LIGHT, effort: E_LIGHT })
const abortRun = async (where, pidfile) => {
  log(`${MAX_FAILS} agents in a row returned nothing (at ${where}): stopping the run`)
  const st = pidfile ? await stopRuns(`abort:stop`, 'Report', pidfile, `agents failing at ${where}`) : null
  const note = await runCmd('abort:note', `mkdir -p ${D} && printf '\n## STOPPED (%s): ${MAX_FAILS} agents in a row failed at ${where}; live pids in ${pidfile || '(none)'}: check them; relaunch as a new run\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Report')
  const rel = await runCmd('abort:release', `${CLAIM} release --owner ${OWNER}`, 'Report')
  return { aborted: where, stopped: st, note, claim_released: !!(rel && rel.exit_code === 0), deadlines }
}

const classifyPrompt = (c, st, extra) => `Classify cycle ${c} of OtterGrind2 ${LABEL}. ${RULES}
t2 runs: ${JSON.stringify(st.runs.filter(r => r.family !== 'og2'))} (pidfile ${st.pidfile}). ${extra}
A. t2 rows: read each run's report/ledger rows (t2 ledger show, the run's report; grep, do not cat). For EVERY non-PASS row (FAIL, FLAKY-FAIL, TO-CLASS, HARNESS, LOST, invalid, stop) decide kind: bug, flake (flakes still get a fixer), lines-only (TO-CLASS in the run's report and in t2 ledger show: a GuestTest2 row where new log lines are all that is wrong, logs its only unmet need; no fixer unless the lines review finds a defect; count it apart from FAIL in results), harness, upstream, infra, output-change, known, or user-fork. user-fork: a FAIL in a fork:* or fork-root:* gate layer, or a stic or any other cell, whose cause is in restic-bko or rustic-bko (not our harness): one entry per cell (never grouped), with tool (restic or rustic), tool_version, and records = a file you write with '${T2} explain CELL' (${D}/out/c${c}-explain-<cell>.txt; cell's / as _). A user-fork row never goes to a fixer; you write no fork item yourself.
A guest row they show as FAIL is never lines-only and never auto-accepted, also with extra.to_class_only true: an after:* need at LIMIT-NEW (a failed unit, a down service, a wrong mount or kernel; its fails name it) is a fault that was there before the update too. Kind bug: a fixer mends it, or classes it in testvm/test2/guest/limits.json with the reason. The rerun of a real FAIL that has only new lines left is kind flake.
AUTO-ACCEPT: a lines-only (TO-CLASS) row whose every new line matches a line form already accepted for that guest or a sibling (search ${WORK}/test2/guest-baselines, ${D}/NOTES.md${PRIOR.length ? ', ' + PRIOR.join(', ') : ''}, and the accepted-lines history under testvm/test2): accept it with '${T2} guest-lines <run> --accept <guest>' from ${LOOP_WT} (one guest per call), list it in auto_accepted; not a failure.
GROUP the other failures that share a root cause or code area into ONE entry (all cells space-separated in cell, all run ids in run_id). Do not list a failure a fixer in this run is already working on (${D}/NOTES.md) unless it is new evidence.
B. og2: the cycle's findings are ${D}/out/c${c}-findings.tsv; its bundles ${D}/out/c${c}-bundles.json (og2 bundle's JSON: bundles with id, file, sigs, cks, handoff, deferred, after; waiting). Read the bundle list, not SIG by SIG. Return every bundle (deferred ones too, with deferred=true) with its class (panic, abort, oom, timeout, asan-*, ...), regressed, count (times seen) and kind (bug, regressed, weak-test, flake). You may MERGE two bundles that share one cause (files = both files, merged_from = their ids) and MOVE a SIG out of a bundle as flake, harness, upstream, infra, output-change, known or user-fork (list it in moved, with a one-line summary and an evidence path); never split a bundle, never write a fork item. Every fork SIG in the findings TSV without an item dir in ${OG2_ROOT}/fork-items/ also goes in moved as user-fork. No bundles file (no grind this cycle): bundles=[].
Fix nothing. Append a 'Cycle ${c}' section to ${D}/NOTES.md (t2 results, og2 SIGs new/known/fork, bundles). Return the schema.`

const droppedText = (ds) => ds.map(d => `${d.host} (${d.family ? d.family + ': ' : ''}${d.why})`).join(', ')
const hostsLess = (ds) => HOSTS.split(',').filter(h => !(ds || []).some(d => d.host === h)).join(',') || HOSTS

const say2 = (what, x) => log(`${what}: ${x ? (x.exit_code === 0 ? x.output.trim().split('\n').pop() : 'exit ' + x.exit_code + ': ' + x.output.slice(-300)) : 'agent failed'}`)
// §17, criterion 1: what the store holds of each finding of the cycle (and of its stop test).
const verdictsSh = (c, run) => `for R in ${run}${STOP_TEST ? ` ${run}stop` : ''}; do ${OG2_ENV} ${OG2} findings --run $R; done > ${D}/out/c${c}-verdicts.txt 2>&1; tail -n 1 ${D}/out/c${c}-verdicts.txt`

// ---- the cycles -----------------------------------------------------------------------------------
let used = 0, aborted = null, lastRound = ROUND
for (let c = START; used < MAXC && !A.freeze_only; c++) {
  if (!(await usageOk(`c${c}`))) { paused = { at: `cycle ${c} start`, args_for_relaunch: { ...A, start: c, canary_plants: 0 } }; break }
  const fresh = (c === START && C1_FRESH && START === 1 && !SMOKE)
  const st = await ask(`Start cycle ${c} of OtterGrind2 ${LABEL} for backotter: the t2 net first, then the og2 grind. ${RULES}
Cutoff for starting work: ${CUTOFF}. Steps:
0. '${CLAIM_TAKE}' (yours again: a refresh). Exit 2 (another owner): start nothing, return stop=true with its output as reason.
1. 'date -u'. Check this machine's t2 family locks (${MAC_ROOT}/runs/.lock-*.json, the pids alive) and og2's (${OG2_ROOT}/.lock-dispatch.json): never start a family (or a grind) whose run is still live. '${T2} batch status' must show no live batch, and no host may have /bkoscratch/test2/batch-running.json: if one does, start nothing and return stop=false, runs=[], og2_run='', reason saying so.${MERGE_MAIN ? `
1b. Bring ${BRANCH} up to date with main, under the commit lock: git -C ${REPO} fetch ${REMOTE}; if ${REMOTE}/main has commits ${BRANCH} lacks, git -C ${REPO} merge --no-edit ${REMOTE}/main. Only a clean merge: on any conflict or refusal, git -C ${REPO} merge --abort, change nothing else, and note it in ${D}/NOTES.md (the user resolves it). After a merge, push ${BRANCH} as the commit rule says and note the merged range.` : ''}
2. Create ${LOOP_WT} as a detached worktree of ${REPO} if missing, else git -C ${LOOP_WT} checkout --detach ${BRANCH}. If ${BRANCH}'s head differs from the hosts' sync stamp (~/backotter-work/testvm/.backotter-commit on each host) and step 1 allows it, run '${CLAIM_REFRESH}' and, if it exits 0, FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${ALL_HOSTS} from ${REPO} (on ${BRANCH}, testvm/ and stick/ clean); then '${T2} guest-fingerprints --reproject'.${c === START ? ` Check every host of ${HOSTS} is ready like any farm host (sync stamp, vm-store cache, holt-bin and bko-bin, cmp-run.sh links; testvm/HOSTS.md); note what is missing in NOTES.md.` : ''} Name the round in round (${ROUND || 'the promoted one'}).
3. The t2 net: ${SMOKE ? `this is a smoke run (spec §17): start only these t2 words: ${SMOKE_T2 || '(none given: start no t2 run)'}.` : fresh ? `this is cycle 1: a FRESH BkoTest2All (docs/ottergrind1.md "BkoTest2All"), staggered: HoltTest2All first; GuestTest2All about 15 min later (an sh -c 'sleep 840; exec ...' under t2-detached.py); SticTest2All ${ROUND || '<round>'}; GateTest2All ${ROUND || '<round>'}; ImgTest2All${IMAGES ? ' on ' + IMAGES : ''} (if it cannot run beside HoltTest2, start it with run-after.sh on the Holt pid, cutoff ${CUTOFF}, and --lock-wait 2h). Read the estimates first ('${T2} plan <Family>All ...'): start only what fits before ${shift(CUTOFF, 30)}, in the order Holt, Stic, Guest, Gate, Img, and say what was left out.` : `what is due per family (t2 plan HoltTest2 stale, SticTest2 ${ROUND || '<round>'} stale, GuestTest2 stale, GateTest2 ${ROUND || '<round>'} stale, ImgTest2 stale) and its estimates; start only what fits before ${shift(CUTOFF, 30)} (Holt, then Stic, Guest, Gate, Img). Nothing due: no t2 run this cycle (the grind still runs).`}
4. Run '${CLAIM_REFRESH}' (exit 2: start nothing, return stop=true). Start the t2 runs from ${LOOP_WT}, each with --harness-stop 4 and --hosts ${HOSTS}, detached as the rule above says, LOG ${D}/out/c${c}-<family>.log, PIDFILE ${D}/out/c${c}.pids.
4b. ${refusedHost(SMOKE ? ` This is a smoke: keep at least two of the grind hosts (${GRIND_HOSTS}) among the net's hosts; with fewer left, start the net on what is left all the same and say in reason that the smoke's net is short.` : '')}
5. Then the og2 grind (after the t2 runs, and only once each has passed t2's preflight, is meant to start later, or was started again: og2 waits for their first host jobs itself, --after-net 20m, and its log's "--after-net" line and dispatch.json's "net" say whether they came). Run this, as written, as one foreground Bash call:
GRIND: ${GRIND_SH(c)}
If it printed "no grind", og2_run=''; else og2_run=${runOf(c)} and add {family: 'og2', run_id: '${runOf(c)}', log: '${D}/out/c${c}-og2.log'} to runs.
6. If no t2 run and no grind started (the cutoff is near or passed): return stop=true. Else return the schema at once; pidfile = ${D}/out/c${c}.pids; commit = ${LOOP_WT}'s HEAD. Do not wait for the runs.`, { label: `c${c}:start`, phase: 'Start', model: M_LIGHT, effort: E_LIGHT, schema: START_SCHEMA })
  if (!seen(st)) { log(`c${c} start agent failed`); if (tooManyFails()) { aborted = await abortRun(`c${c} start`, null); break } continue }
  log(`c${c} start: ${st.reason} (${st.runs.length} runs${st.og2_run ? ', grind ' + st.og2_run : ''}) at ${st.now_utc}`)
  if (st.round) lastRound = st.round
  if ((st.dropped || []).length) log(`c${c}: the net runs without ${droppedText(st.dropped)}`)
  if (st.stop) break
  if (!st.runs.length) { log(`c${c}: nothing started`); break }
  used++

  let done = false, guardHit = false
  for (let w = 0; w < WAITS && !done && st.pidfile; w++) {
    const r = seen(await waiter(`c${c}:wait${w}`, 'Wait', st.pidfile, CYCLE_GUARD))
    if (!r && tooManyFails()) break
    done = !!(r && r.done)
    if (r && r.exit_code === 4) { guardHit = true; break }
  }
  if (tooManyFails()) { aborted = await abortRun(`c${c} wait`, st.pidfile); break }
  if (guardHit) {
    log(`c${c}: runs still live at ${CYCLE_GUARD} (cutoff + 1 h): stopping them for the freeze`)
    const sr = await stopRuns(`c${c}:stop`, 'Wait', st.pidfile, `past the cycle guard ${CYCLE_GUARD}`)
    log(`c${c} stop: ${sr ? String(sr).slice(0, 300) : 'agent failed'}`)
  } else if (!done) log(`c${c}: runs still live after waiting; classifying what exists`)

  // A cycle is the last before the cutoff when the next one could not grind (§5.6: all bundles start then).
  const last = !!(SMOKE || used >= MAXC || ISO.test(st.now_utc || '') && epochOf(st.now_utc) + CYCLE_H * 3600 + 3600 > epochOf(CUTOFF))
  let col = null, min = null
  if (st.og2_run) {
    phase('Collect')
    const R = `${OG2_ROOT}/runs/${st.og2_run}`
    col = seen(await runCmd(`c${c}:collect`, `cd ${REPO} && { test -e ${R}/findings.tsv || { ${OG2_ENV} ${OG2} collect ${st.og2_run} && ${OG2_ENV} ${OG2} dedup ${st.og2_run}; }; } && cp ${R}/findings.tsv ${D}/out/c${c}-findings.tsv && wc -l ${D}/out/c${c}-findings.tsv`, 'Collect', 600000))
    say2(`c${c} collect`, col)
    if (col && col.exit_code === 0) {
      // §17, criterion 5: a TERM to a dispatcher in mid-run, on the grind's own og2-wt and warm builds, while no
      // fixer commits; before the minimize window, so that what its jobs find is minimized with the rest.
      if (STOP_TEST) {
        const t = await longCmd(`c${c}:stop-test`, `${CLAIM_REFRESH} && cd ${LOOP_WT} && ${OG2_ENV} ${OG2_WT} stop-test ${c} --run ${st.og2_run} --hosts ${GRIND_HOSTS}`, `c${c}-stop-test`, 60, 'Collect')
        say2(`c${c} stop-test`, t)
      }
      // §5.3: the cycle's findings minimized and replayed 3 times before its fixers start.
      min = await longCmd(`c${c}:minimize`, `${CLAIM_REFRESH} && cd ${LOOP_WT} && ${OG2_ENV} ${OG2_WT} minimize ${c} --run ${st.og2_run} --hosts ${GRIND_HOSTS} --wall ${MIN_WALL}m${last ? ' --last-cycle' : ''}`, `c${c}-minimize`, 2 * MIN_WALL + 30, 'Collect')
      say2(`c${c} minimize`, min)
      // --fresh, in the launch's first cycle: no fixer of an earlier launch is alive, so none of its bundles is live.
      const B = `${D}/out/c${c}-bundles.json`
      col = seen(await longCmd(`c${c}:bundle`, `cd ${REPO} && ${OG2_ENV} ${OG2} bundle ${c} --run ${st.og2_run} --max-bundles ${MAXB}${last ? ' --last-cycle' : ''}${c === START ? ' --fresh' : ''} --json > ${B} && { ${verdictsSh(c, st.og2_run)}; python3 -c 'import json,sys;d=json.load(open(sys.argv[1]));b=d.get("bundles",[]);print("bundles",len(b),"waiting",len(d.get("waiting",[])),"sigs",sum(len(x.get("sigs",[])) for x in b))' ${B}; }`, `c${c}-bundle`, 60, 'Collect'))
      say2(`c${c} bundle`, col)
    }
  }

  const cls = seen(await ask(classifyPrompt(c, st, `${col && col.exit_code !== 0 ? `og2's collect or bundle failed (exit ${col.exit_code}): note it as a harness item and classify what exists. ` : ''}${min && min.exit_code !== 0 ? `og2 minimize failed (exit ${min.exit_code}, ${D}/out/c${c}-minimize.log): a harness item too. ` : ''}If a t2 run stopped (harness stop, host loss), rerun only its unfinished cells by name from ${LOOP_WT} with --harness-stop 4 --hosts ${hostsLess(st.dropped)} (only if before the cutoff ${CUTOFF}, after '${CLAIM_REFRESH}' exits 0) and wait (sleep chunks of at most 9 min) before classifying. `), { label: `c${c}:classify`, phase: 'Classify', model: M_LIGHT, effort: E_LIGHT, schema: CLS_SCHEMA }))
  const fails = (cls && cls.failures) || []
  const bundles = (cls && cls.bundles) || []
  const moved = (cls && cls.moved) || []
  log(`c${c} classified: ${cls ? cls.results : 'agent failed'}; ${fails.length} t2 to triage (${fails.filter(f => f.kind === 'user-fork').length} user-fork), ${bundles.length} bundle(s), ${moved.length} SIG(s) moved out`)
  cycles.push({ c, start: st, collect: col, classify: cls })
  for (const f of fails) track(triage(c, f))
  for (const m of moved) {
    if (m.kind === 'user-fork') track(forkSig(c, m))
    else if (m.kind === 'output-change') {
      userItems.push({ c, id: m.sig, why: 'output-change (§9)', sigs: [m.sig], evidence: m.evidence })
      track(markUser(c, m.sig, [m.sig], m.summary))
    }
  }
  if (bundles.length) track(cycleBundles(c, bundles, last))
  if (!cls && tooManyFails()) { aborted = await abortRun(`c${c} classify`, null); break }
  if (last) break
}

const triaged = (await Promise.all(pending.map(p => p.catch(e => ({ error: String(e) }))))).filter(Boolean)
if (aborted) return { ...aborted, died, cycles, triaged, fork_items: forkItems, user_items: userItems }
if (paused) {
  const pn = await runCmd('pause:note', `mkdir -p ${D} && printf '\\n## PAUSED by the usage guard (%s): at ${paused.at}; relaunch with start=${paused.args_for_relaunch.start}\\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Guard')
  log(`paused at ${paused.at}; the farm claim stays (it expires ${CLAIM_H} h after the last refresh); relaunch with the args in the result`)
  return { paused, cycles, triaged, note: pn, deadlines }
}

phase('Close')
const close = await ask(`Close OtterGrind2 ${LABEL}'s cycle loop (before the ${SMOKE ? 'report: a smoke has no freeze' : 'freeze'}). ${RULES}
Cycles: ${JSON.stringify(cycles.map(x => ({ c: x.c, runs: x.start.runs, og2_run: x.start.og2_run, results: x.classify && x.classify.results, auto: x.classify && x.classify.auto_accepted }))).slice(0, 8000)}
Triage, bundles and reviews: ${JSON.stringify(triaged).slice(0, 16000)}
Fork items written: ${JSON.stringify(forkItems).slice(0, 3000)}. User items: ${JSON.stringify(userItems).slice(0, 3000)}
Agents that died and were started once more: ${diedText()}. For a fixer whose second start died too, look with 'git status' and 'git diff --stat' at what it left uncommitted in its task's files and list it in the notes; commit and revert nothing.
Do: (1) check each commit exists on ${BRANCH}; list 'git log ${REMOTE}/${BRANCH}..${BRANCH}' (or ${REMOTE}/main..${BRANCH}); (2) check '${OG2_ENV} ${OG2} status' shows no grind live (the corpus merge is og2-host's, after each job); every fork item above has its dir under ${OG2_ROOT}/fork-items/; (3) if no t2 run or grind of this machine is live, no host has a batch beacon, and '${CLAIM_REFRESH}' exits 0, run FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${ALL_HOSTS} from ${REPO} and '${T2} guest-fingerprints --reproject'; (4) append 'loop summary' to ${D}/NOTES.md: per cycle runs and results, og2 SIGs found, fixed (by a fixer or the sweep) and open, each bundle with its fix commit and review, the bundles that waited, fork items, user items, deferred items, still-FAIL cells; (5) return a plain summary with 'date -u'.`, { label: 'close', phase: 'Close', model: M_LIGHT, effort: E_LIGHT })

let fz = null, fdone = false
const FZC = START + used                          // the freeze VM grind's cycle number (names its jobs)
if (!SMOKE) {
  phase('Freeze')
  if (!(await usageOk('freeze'))) {
    log('paused before the freeze; relaunch with freeze_only: true')
    return { paused: { at: 'freeze', args_for_relaunch: { ...A, freeze_only: true, canary_plants: 0 } }, cycles, triaged, close, deadlines }
  }
  fz = seen(await ask(`Start the FREEZE of OtterGrind2 ${LABEL}. ${RULES}
Loop summary: ${String(close).slice(0, 6000)}
The freeze proves ONE frozen head: nobody in this run commits to ${BRANCH} until it ends (if 'git status' or a live agent shows otherwise, wait up to 30 min, then freeze at what is committed). Steps:
0. '${CLAIM_TAKE}'; exit 2: start nothing, return started=false.
1. date -u. No t2 run or og2 grind of this machine may be live; wait for one (sleep chunks of at most 9 min, up to 60 min).
${MERGE_MAIN ? `1b. Under the commit lock: git -C ${REPO} fetch ${REMOTE}; merge ${REMOTE}/main into ${BRANCH} if it has new commits, clean merges only (conflict: merge --abort and freeze without it; say so); push ${BRANCH}. The frozen head is ${BRANCH} after this step.
` : ''}2. No fork was touched, so no bin round is built: use ${ROUND || lastRound || 'the promoted round'}. Do not promote.
3. From ${REPO} on ${BRANCH}, after '${CLAIM_REFRESH}' exits 0: FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${ALL_HOSTS}, then '${T2} guest-fingerprints --reproject'. git -C ${LOOP_WT} checkout --detach ${BRANCH}; record the commit.
4. Start a FRESH BkoTest2All with the policy harness stop (NO --harness-stop 4): SweepTest2 <round> (Gate, Stic, Holt, Guest) and ImgTest2All${IMAGES ? ' on ' + IMAGES : ''} (docs/ottergrind1.md "BkoTest2All"), both with --hosts ${HOSTS}; it must finish by ${FREEZE_DONE_BY} (drop ImgTest2All first if not, and say so). Beside it, og2's freeze replay (spec §8.4), in-process and host kinds on this controller: cd ${LOOP_WT} && ${OG2_ENV} ${runSh(`${D}/out/freeze.pids`, 'og2-replay', `${D}/out/freeze-og2-replay.log`)} ${OG2_WT} replay --all . The t2 runs detached as the rule above says, from ${LOOP_WT}: LOG ${D}/out/freeze-<family>.log, PIDFILE ${D}/out/freeze.pids.
4b. ${refusedHost()}
5. After the BkoTest2All runs are started, the VM kinds' freeze replay (og2-fault-guest vm-queue --freeze on, then an RMvm-only grind, run ${FREEZE_RUN}): run '${CLAIM_REFRESH}' and, if it exits 0, this, as written, as one foreground Bash call from ${REPO}:
FREEZE_VM: ${FREEZE_VM_SH(FZC)}
It starts nothing when no VM SIG waits ("no freeze VM replay"); say which in reason.
6. Return the schema at once.`, { label: 'freeze:start', phase: 'Freeze', schema: FZ_SCHEMA, model: M_FIX, effort: E_FIX }))
  log(`freeze: ${fz ? fz.reason + ' at ' + fz.now_utc + ' commit ' + fz.commit + ' round ' + fz.round + ((fz.dropped || []).length ? '; without ' + droppedText(fz.dropped) : '') : 'start agent failed'}`)
  if (fz && fz.round) lastRound = fz.round
  if (fz && fz.started && fz.pidfile) {
    for (let w = 0; w < FWAITS && !fdone; w++) {
      const r = seen(await waiter(`freeze:wait${w}`, 'Freeze', fz.pidfile, FREEZE_GUARD))
      if (!r && tooManyFails()) return { ...(await abortRun('freeze wait', fz.pidfile)), cycles, triaged, close, freeze: fz }
      fdone = !!(r && r.done)
      if (r && r.exit_code === 4) { log(`freeze: guard ${FREEZE_GUARD} passed with the freeze live`); break }
    }
  }
}

phase('Report')
// PROMPT.md for the forks' team (§5.5): scripted, before the report points to it.
const fp = await runCmd('fork-prompt', `cd ${REPO} && ${OG2_ENV} ${OG2} fork-prompt --notes ${D} --label ${LABEL} --round ${q(lastRound || 'promoted')}${CONTROLLER ? ' --controller ' + CONTROLLER : ''}${HANDOFF ? ' --handoff-ssh ' + q(HANDOFF) : ''} > ${D}/out/fork-prompt.out; rc=$?; tail -n 5 ${D}/out/fork-prompt.out; exit $rc`, 'Report')
log(`fork-prompt: ${fp ? (fp.exit_code === 0 ? 'PROMPT.md written' : 'exit ' + fp.exit_code + ': ' + fp.output.slice(-200)) : 'agent failed'}`)
// The report's data (scripted): each og2 run's slot-hours per budget item (runs/RUN/dispatch.json "used"),
// S1's per-target table (og2 fuzz-table --json: slot_h, the coverage end point cov/cov_max, rising,
// new_by_window, known_hits; §17.1), and after a freeze the VM SIGs it had to replay; then the freeze
// mark comes off so the next run's windows stage their capped VM queue again.
const SLOT_PY = `import json,os,sys;r,p=sys.argv[1:3];ns=sorted(n for n in (os.listdir(r) if os.path.isdir(r) else []) if n.startswith(p) and os.path.isfile(os.path.join(r,n,"dispatch.json")));[print(n,k,round(v,2),sep="\\t") for n in ns for k,v in sorted((json.load(open(os.path.join(r,n,"dispatch.json"))).get("used") or {}).items())]`
// ... and what each grind's --after-net saw of the net (dispatch.json "net": og2lib/dispatch.py after_net).
const NET_PY = `import json,os,sys;r,p=sys.argv[1:3];ns=sorted(n for n in (os.listdir(r) if os.path.isdir(r) else []) if n.startswith(p) and os.path.isfile(os.path.join(r,n,"dispatch.json")));ds=[(n,json.load(open(os.path.join(r,n,"dispatch.json"))).get("net") or {}) for n in ns];[print(n,d.get("state") or "no --after-net","; ".join(" ".join((x["family"],x["run"] or "-",x["state"])) for x in d.get("runs") or ()) or "-",sep="\\t") for n,d in ds]`
const rdata = await runCmd('report:data', `cd ${REPO} && { python3 -c ${q(SLOT_PY)} ${OG2_ROOT}/runs og2-${LABEL}- > ${D}/out/slot-hours.tsv && python3 -c ${q(NET_PY)} ${OG2_ROOT}/runs og2-${LABEL}- > ${D}/out/net.tsv; a=$?; ${OG2_ENV} ${OG2} fuzz-table --json > ${D}/out/fuzz-table.json; b=$?;${SMOKE ? '' : ` ${VMQ} > ${D}/out/freeze-vm-queue.txt; ${VMQ} --freeze off;`}${cycles.filter(x => x.start.og2_run).map(x => ` ${verdictsSh(x.c, x.start.og2_run)};`).join('')} wc -l ${D}/out/slot-hours.tsv; [ $a -eq 0 ] && [ $b -eq 0 ]; }`, 'Report')
log(`report data: ${rdata ? (rdata.exit_code === 0 ? 'written' : 'exit ' + rdata.exit_code + ': ' + rdata.output.slice(-200)) : 'agent failed'}`)
const dropped = [...cycles.map(x => [`c${x.c}`, x.start.dropped]), ['freeze', fz && fz.dropped]].filter(x => (x[1] || []).length).map(([w, ds]) => `${w}: ${droppedText(ds)}`)
const smokeEvidence = SMOKE ? ` Judge by the criteria as §17 has them, and by this evidence: 1: ${D}/out/prove.log; ${D}/out/cN-verdicts.txt (a finding line with NO is not met), the job results in ${OG2_ROOT}/runs/RUN/results.jsonl of every run (RUN, RUNstop, RUNm1, RUNm2). 4: the hosts' wear records by tag (testvm/compare/wear-report.py): every og2: tag of this label, the prove, stop and minimize runs too; the holt-warm: tags of its fixers beside them, as a figure of their own; the swap rule is t2's (testvm/test2/README.md "The swap rule is per host"): a "swap rule:" note in a report of this run's t2 runs means it tripped; also say how much the og2 jobs swapped (wear-report.py --mem); the waits from cmp-run.sh's wait lines. 5: ${OG2_ROOT}/runs/RUNstop/stop-test.json (ok, ended_s, residue, problems) and ${D}/out/cN-stop-test.log; ${D}/out/claim.log for the refreshes. The claim is released after you: write "claim released: see the last section", which a scripted step then adds to REPORT.md with the release's exit code and 'farm-claim show'; judge the rest of criterion 5 and say that it holds only if that section says released.` : ''
const report = await ask(`Final report of OtterGrind2 ${LABEL}${SMOKE ? ' (a smoke run, spec §17: no freeze; check its exit criteria one by one)' : ''}. ${RULES}
${SMOKE ? '' : `Freeze start: ${JSON.stringify(fz)} ; freeze finished: ${fdone}. `}Loop summary: ${String(close).slice(0, 5000)}
og2 prove --canary: ${proof ? proof.output.slice(-400) : 'not run'}. fork-prompt: ${fp ? 'exit ' + fp.exit_code : 'agent failed'}. User items: ${JSON.stringify(userItems).slice(0, 3000)}
Hosts t2's preflight refused, which the net ran without (name them in the report): ${dropped.length ? dropped.join('; ') : 'none'}.
Do: (1) date -u. ${SMOKE ? '' : `If the freeze is still live, report what exists and say so; then stop it by TERM on its controller-side pids from ${D}/out/freeze.pids, each after matching its lock (t2: ${MAC_ROOT}/runs/.lock-<family>.json and run.log's first line; og2-replay: 'ps -o command=' shows og2 replay; og2, the freeze VM grind ${FREEZE_RUN}: '${OG2_ENV} ${OG2} stop', as the stop rule says), so nothing runs at ${HARD_STOP}, and wait for them to exit. Never signal host runners. (2) Read every freeze row: counts per family (TO-CLASS apart from FAIL); every non-PASS row with its kind and evidence; og2 replay --all's result (tail of ${D}/out/freeze-og2-replay.log); the VM replay's (tail of ${D}/out/freeze-og2-vm.log, or the FREEZE_VM line's "no freeze VM replay"), and the VM SIGs it left out (${D}/out/freeze-vm-queue.txt less those its run replayed). `}FIX NOTHING; commit nothing but notes. (3) Write ${D}/REPORT.md, plain short sentences for the user: OtterGrind1's report (docs/ottergrind1.md "Report format": the frozen commit, branch and round; freeze counts; per cycle bugs, fix commits, retests; upstream and infra items; deferred items; items needing the user; agents that died (${diedText()}) and what of their work is missing; what is unpushed: git log ${REMOTE}/main..${BRANCH}${ON_MAIN ? '' : `; that ${BRANCH} waits for the main machine to merge it, and what ${REMOTE}/main has that it lacks`}), plus (spec §8.3 Report): the net beside each grind (${D}/out/net.tsv: run, state, its t2 runs, as the grind saw them when it began; only "started" and "part" mean a t2 run had host jobs then: with none, ended or waited-out, claim a net for that cycle only from a t2 run's own report, and say when it ran), per source the slot-hours (${D}/out/slot-hours.tsv: run, budget item, slot-hours), targets, coverage end points (S1 only: ${D}/out/fuzz-table.json from og2 fuzz-table --json, cov and cov_max per target, rising, new_by_window keyed by run; take the og2-${LABEL}-* runs), SIGs found (${D}/out/cN-findings.tsv; each one's status, minimized input or mark, replays and regress test: ${D}/out/cN-verdicts.txt), fixed (fixer or sweep) and open, known-site counts (fuzz-table's known_hits, the TSVs' known rows), bundles and the ones that waited, weak tests, the canary proofs, user items (output changes as patches), and a section "For the forks' team" listing every fork item and pointing to ${D}/out/fork-items/PROMPT.md (the user pastes it; the loop sent nothing).${S1_ONLY ? ` This is the S1-only run (spec §17.1): add its data table: per target (from ${D}/out/fuzz-table.json) new SIGs per window, the coverage end point, the slot-hours; per cycle SIGs, CKs, bundles against max_bundles ${MAXB}, SIGs per bundle, sweep closes; per bundle the agents started (fixer, reviewer, refixer), their tokens where known, fixed or not; per host the packing loss and every t2 wait line on an og2 reservation (grep cmp-run.sh's wait lines).` : ''} End with a clear verdict: ${SMOKE ? 'did the smoke meet every exit criterion of spec §17 (list each, PASS or FAIL with evidence)?' + smokeEvidence : `is the frozen head fit to promote into holt-bin and rebuild the rescue images from, and what must be fixed first if not.${ON_MAIN ? '' : ` The verdict is for ${BRANCH} at the frozen commit; once the main machine merges it, main reruns what the merge makes due before promoting.`}`} Do NOT promote, rebuild or push main. Must be written by ${REPORT_BY}. (4) Return the report text.`, { label: 'report', phase: 'Report', model: M_FIX, effort: E_FIX })

// The release's own proof goes into the report: it was written before it (§17, criterion 5).
const rel = await runCmd('claim:release', `R=$(${CLAIM} release --owner ${OWNER} 2>&1); rc=$?; S=$(${CLAIM} show 2>&1); for f in ${D}/REPORT.md ${D}/NOTES.md; do test ! -e $f || printf '\n## The farm claim after the run (%s)\n\nrelease: exit %s: %s\nshow: %s\n' "$(date -u +%FT%TZ)" "$rc" "$R" "$S" >> $f; done; echo "$R"; echo "$S"; exit $rc`, 'Report')
log(`farm claim: ${rel ? rel.output.trim().split('\n').pop() : 'release agent failed (it expires by itself)'}`)
return { label: LABEL, branch: BRANCH, sources: SOURCES, smoke: SMOKE, deadlines, proof, cycles, triaged, fork_items: forkItems, user_items: userItems, close, freeze: fz, freeze_done: fdone, fork_prompt: fp, report, died, claim_released: !!(rel && rel.exit_code === 0) }
