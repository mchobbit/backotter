export const meta = {
  name: 'rescuegrind1',
  description: 'RescueGrind1: multi-day find-and-fix loop on the seven rescue images (grind builds in rg-LABEL dirs, layers L1 L2 L3 L5 L6 via testvm/rescuegrind/rg, a High fixer per grouped bug), then a freeze on one frozen head (a candidate set of all seven, the full matrix) and REPORT.md; holds the farm claim; never touches images/P, never promotes or publishes',
  whenToUse: 'When the user says "RescueGrind1 until <deadline>" (or the short run RG1-8). Procedure, inputs and args: docs/rescuegrind1.md. Run testvm/ottergrind/preflight and rg preflight first.',
  phases: [
    { title: 'Guard', detail: 'farm claim and usage guard' },
    { title: 'Start', detail: 'merge, the -wt tree, the grind world' },
    { title: 'Build', detail: 'grind builds of the touched platforms, fan-out' },
    { title: 'Run', detail: 'due layer cells, detached' },
    { title: 'Wait', detail: 'scripted waiters' },
    { title: 'Classify', detail: 'non-PASS cells, grouped by cause' },
    { title: 'Triage', detail: 'fixer per grouped bug, review' },
    { title: 'Freeze', detail: 'candidate set of all seven, the full matrix' },
    { title: 'Report', detail: 'final report, claim released' },
  ],
}

// ---- arguments (docs/rescuegrind1.md "Workflow args") -------------------------------------------
const A = args || {}
const ISO = /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d)?Z$/
const need = (k) => { if (!A[k]) throw new Error(`rescuegrind1: arg ${k} is required (docs/rescuegrind1.md)`); return A[k] }
const iso = (k) => { const v = need(k); if (!ISO.test(v)) throw new Error(`rescuegrind1: ${k} must be ISO UTC like 2026-12-20T16:00:00Z, got ${v}`); return isoOf(epochOf(v)) }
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

const ALL_PLATS = ['linux', 'freebsd', 'netbsd', 'openbsd', 'dragonfly', 'illumos', 'haiku']
const ALL_LAYERS = ['L1', 'L2', 'L3', 'L4', 'L5', 'L6']
const SHORT = !!A.short                            // RG1-8: Linux and haiku, L1 L2 L6, two cycles
const LABEL = need('label')                        // names the notes dir, e.g. 20261220 or short1
const OWNER = need('claim_owner')                  // this controller's farm-claim label: mac-main, linux-og
const REPORT_BY = iso('report_by')                 // REPORT.md written by then
const CUTOFF = A.cutoff ? iso('cutoff') : shift(REPORT_BY, SHORT ? -4 * 60 : -10 * 60)   // §7.4: report_by - 10 h
const HARD_STOP = A.hard_stop ? iso('hard_stop') : shift(REPORT_BY, 30)
if (!(epochOf(CUTOFF) < epochOf(REPORT_BY) && epochOf(REPORT_BY) <= epochOf(HARD_STOP))) throw new Error('rescuegrind1: want cutoff < report_by <= hard_stop')
const CYCLE_GUARD = shift(CUTOFF, 60)               // cycle runs still live then are stopped (the freeze needs the farm)
const FREEZE_GUARD = shift(REPORT_BY, -105)        // waiters stop waiting for the freeze then
const PLATS = A.platforms ? String(A.platforms).split(',') : (SHORT ? ['linux', 'haiku'] : ALL_PLATS)
for (const p of PLATS) if (!ALL_PLATS.includes(p)) throw new Error(`rescuegrind1: platform ${p}: one of ${ALL_PLATS.join(', ')}`)
const LAYERS = A.layers ? String(A.layers).split(',') : (SHORT ? ['L1', 'L2', 'L6'] : ['L1', 'L2', 'L3', 'L5', 'L6'])
for (const l of LAYERS) if (!ALL_LAYERS.includes(l)) throw new Error(`rescuegrind1: layer ${l}: one of ${ALL_LAYERS.join(', ')}`)
// L4 (bko-rescue's screens) waits on RT13 (launchers, test hooks) and RT14 (HT_VARIANT=rescue): not built.
if (LAYERS.includes('L4')) throw new Error('rescuegrind1: L4 is off until RT13 and RT14 are built (docs/design/rescuegrind1.md §4.4; the user schedules them)')
const BRANCH = A.branch || 'main'
if (BRANCH !== 'main' && !/^(rg1|og1)\/\d{8}$/.test(BRANCH)) throw new Error(`rescuegrind1: branch ${BRANCH}: main, rg1/<YYYYMMDD> or og1/<YYYYMMDD> (docs/rescuegrind1.md "Two controllers")`)
const ON_MAIN = BRANCH === 'main'
const MERGE_MAIN = !ON_MAIN && (A.merge_main === undefined ? true : !!A.merge_main)
const HEAD = A.head || ''                          // cycle 0's commit (D5: the OtterGrind1 frozen commit); empty: the branch head
const MAXC = A.max_cycles || (SHORT ? 2 : 10)
const MAX_IDLE = A.max_idle || 30
const MAX_BUILDS = A.max_builds || 6               // grind builds a cycle (a runaway guard)
const MAX_FAILS = A.max_agent_failures || 3
const WORK = A.work || '~/backotter-work'
const REPO = A.repo || '~/git/backotter'
const D = A.notes_dir || `${WORK}/rg-${LABEL}`
const WT = A.tree || `${WORK}/rg1-wt`               // the committed tree the hosts run from (rsynced, -wt rule)
const REMOTE = A.remote || 'origin'
const HOSTS = A.hosts || 'chopin,cinqcent,cage,czerny,copland,clementi'
const SEED = A.seed || LABEL                       // L5's draws
const L5_SOURCE = A.l5_source || 'alpine324'
const APPROVED = A.approved_output_changes || []
const CONTEXT = A.context || ''
const COAUTHOR = A.coauthor || 'Claude Opus 5.5 <noreply@anthropic.com>'
const M_LIGHT = A.model_light || 'sonnet'
const M_WAIT = A.model_wait || 'haiku'
const M_FIX = A.model_fix || 'opus'
const E_FIX = A.effort_fix || 'high'               // never max/xhigh
if (['max', 'xhigh', 'ultra'].includes(E_FIX)) throw new Error('rescuegrind1: effort_fix max, xhigh or ultra is never used (CLAUDE.md)')
const WAITS = A.wait_rounds || 20
const FWAITS = A.freeze_wait_rounds || 12
const PAUSE_PCT = A.usage_pause_pct === undefined ? 90 : A.usage_pause_pct
const USAGE_WAITS = A.usage_wait_checks === undefined ? 5 : A.usage_wait_checks
const CLAIM_H = A.claim_hours || 8
const RG = `${REPO}/testvm/rescuegrind/rg`
const OG = `${REPO}/testvm/ottergrind`
const CLAIM = `${OG}/farm-claim`
const CLAIM_TAKE = `${CLAIM} take --owner ${OWNER} --hours ${CLAIM_H} --purpose 'RescueGrind1 ${LABEL} until ${HARD_STOP}'`
const CLAIM_REFRESH = `${CLAIM} refresh --owner ${OWNER} --hours ${CLAIM_H} --quiet`
const T2ENV = `eval "$(${RG} t2 env --label ${OWNER} --notes ${D})"`   // the isolated t2 world (§5.1)
// What `rg build P` reserves (cmp-run.sh --reserve D M), full or --refresh, for the picks: its figure on a
// host with no set of P yet (10.5 and 6.0), D rounded up.  test_rescuegrind1_js.py holds them to rg's own.
const BUILD_LINUX = '11 10'                        // over the small hosts' ceilings (§2, 2.31): the big ones only
const BUILD_VM = '6 10'                            // the six a builder VM makes

const config = { label: LABEL, owner: OWNER, branch: BRANCH, head: HEAD, cutoff: CUTOFF, report_by: REPORT_BY, hard_stop: HARD_STOP,
  platforms: PLATS, layers: LAYERS, hosts: HOSTS, notes_dir: D, tree: WT, max_cycles: MAXC, max_builds: MAX_BUILDS, short: SHORT, seed: SEED }
if (A.plan_only) return { plan_only: true, config }

const COMMIT_RULE = ON_MAIN
  ? `Repo ${REPO}, branch main: edit and commit in ${REPO} itself, on main only; never create a branch, NEVER git push.`
  : `Repo ${REPO}, branch ${BRANCH} (the second controller: docs/rescuegrind1.md "Two controllers"): edit and commit in ${REPO} itself, on ${BRANCH} only (check 'git -C ${REPO} branch --show-current' first), never on main, never create another branch. After each commit, still under the commit lock, push that branch and nothing else: git -C ${REPO} push ${REMOTE} ${BRANCH}:refs/heads/${BRANCH} (never --force, never main; a rejected push: report it, do not rebase). ${MERGE_MAIN ? `Only the Start and freeze agents merge ${REMOTE}/main into ${BRANCH}.` : `Never merge ${REMOTE}/main into it.`}`

const RULES = `
STANDING RULES (the user's; break none; the full set is CLAUDE.md, docs/rescuegrind1.md and docs/design/rescuegrind1.md §11):
- ${COMMIT_RULE} Stage only your own hunks (explicit pathspecs); never touch, stage, stash, reset or revert other sessions' files. Commit under the lock, and never into an open merge: until mkdir /tmp/bko-commit.lock 2>/dev/null; do sleep 3; done; if git -C ${REPO} rev-parse -q --verify MERGE_HEAD || git -C ${REPO} rev-parse -q --verify CHERRY_PICK_HEAD || git -C ${REPO} rev-parse -q --verify REVERT_HEAD; then echo 'NOT COMMITTED: a merge, cherry-pick or revert is open'; else git commit ...; fi; rmdir /tmp/bko-commit.lock . If it says NOT COMMITTED, a merge is half done there, probably another session's: leave it alone and report it. End every commit message with a blank line, then: Co-Authored-By: ${COAUTHOR}
- Never pkill/killall/pgrep by name or user; kill only PIDs you started. Never signal t2 or rg host jobs; never rm their /mnt/bko-ram dirs. A run of this loop is stopped only by TERM to its controller-side pid on THIS machine (the pidfile lines).
- Farm claim: this run holds it as ${OWNER} (${CLAIM}). Start farm work (rg build, rg fanout, rg l1/l2/l3/l5/l6, t2 words, sync-hosts.sh) only right after '${CLAIM_REFRESH}' exits 0; exit 2 (another owner): start nothing and stop.
- Hosts ${HOSTS}; Bigfoot is never a test host. Pick hosts with testvm/pick-host --reserve D M; never route around a host's ceiling. A linux image build needs more RAM disk than a small host has: seed and build linux only on one of those 'testvm/pick-host --all --reserve ${BUILD_LINUX}' prints. FreeBSD's builder VM is kept on two hosts only: seed and build freebsd only on one of those 'testvm/pick-host --all --reserve ${BUILD_VM} --guest freebsd15-builder' prints (rg build refuses any other, exit 2). Heavy work in /mnt/bko-ram under cmp-run.sh reservations (rg does this). No admission overcommit (unattended run). apt-get always -y.
- THE GRIND WORLD (§5): rescue images are built ONLY by '${RG} --host H build P --label ${OWNER} --tree ${WT}' into ~/backotter-work/rg-${OWNER}/ on the hosts. NEVER write, move, pin, seed into or rebuild images/P; never run stick/img-one.sh, img-round.sh, img-publish.sh, promote-bins.sh, img-refresh-*.sh or vm-store publish yourself. Nothing is promoted or published: those are the user's, after the report. t2 words of the grind run only in the isolated t2 world (${T2ENV}; never the real T2_MAC_ROOT for grind images).
- Trees: the hosts run ${WT} (committed files only, made by 'git -C ${REPO} archive <commit> | tar -x', rsynced to each host's ${WT}; never the shared checkout with uncommitted files). testvm/sync-hosts.sh only as OtterGrind1 does: from ${REPO} on ${BRANCH}, testvm/ and stick/ clean, hosts named, right after the claim refresh, while nothing of this run is live.
- Restore fidelity first: never change restore output for hardening.${APPROVED.length ? ` Pre-approved output changes ONLY: ${APPROVED.join(', ')}.` : ''} Any fix that would change restore output: do not make it; user_item.
- ${ON_MAIN ? 'Fork fixes go to user_item (RescueGrind1 makes no fork commits, §1).' : 'No fork commits, no vm-store publish, no new guests on this controller: user_item.'} No physical testbeds (a100, x13, g3), no BackShot runs.
- Notes: ${D}/NOTES.md (append; create if missing), logs and pidfiles in ${D}/out. Keep 't2 self-test' and the rescuegrind tests (python3 -m unittest in testvm/rescuegrind/tests) green.
- Deadlines: no new cycle work after ${CUTOFF}; REPORT.md by ${REPORT_BY}; nothing of this run live at ${HARD_STOP}.${CONTEXT ? `\n- Run context from the user: ${CONTEXT}` : ''}
- TOKEN RULES: never read a whole log, serial console, results.json or report into context: grep, tail -n 40, jq, python3 one-liners. Write long findings to ${D}/out and quote short excerpts.
- SUBAGENT RULE: ending your turn ends you for good. Never use Monitor or run_in_background to wait; wait only with foreground Bash loops (timeout 600000), repeated.
- Start every long rg or t2 word detached so it outlives you: nohup python3 ${OG}/t2-detached.py ${RG} --host H <word> ... > LOG 2>&1 & and append "<pid> <word> <log>" to the cycle's pidfile.
`

// ---- what each layer runs (rg words; docs/rescuegrind1.md "Layers") ----------------------------
const LAYER_WORDS = {
  L1: (p, run) => `${RG} --host H l1 ${p} --label ${OWNER} --tree ${WT} --parts ${p === 'linux' ? 'profiles,release,modes' : 'profiles,release'} --run ${run}`,
  L2: (p, run) => `${T2ENV}; ${RG} l2 run <the platform's wide cells from 'rg l2 list --json'> --label ${OWNER} --tree ${WT} --notes ${D} --hosts ${HOSTS} --harness-stop 4 (L2 runs on the controller: no --host; first 'rg l2 tree --label ${OWNER} --notes ${D} --commit <commit>')`,
  L3: (p, run) => p === 'linux' ? `${RG} --host H l3 linux --label ${OWNER} --tree ${WT} --run ${run}` : null,
  L5: (p, run) => p === 'linux' ? `${RG} --host H l5 linux --label ${OWNER} --tree ${WT} --source ${L5_SOURCE} --seed ${SEED} --run ${run}` : null,
  L6: (p, run) => `${RG} --host H l6 ${p} --label ${OWNER} --tree ${WT} --run ${run}`,
}
const layerPlan = (plats, layers, run) => plats.flatMap(p => layers.map(l => ({ p, l, cmd: LAYER_WORDS[l](p, run) })).filter(x => x.cmd))
const words = (plan) => plan.map(x => `  ${x.l} ${x.p}: ${x.cmd}`).join('\n')

// ---- schemas --------------------------------------------------------------------------------------
const CMD_SCHEMA = { type: 'object', properties: { exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['exit_code', 'output'] }
const USAGE_SCHEMA = { type: 'object', properties: { available: { type: 'boolean' }, pct: { type: 'number' }, limit: { type: 'string' }, resets: { type: 'string' }, note: { type: 'string' } }, required: ['available', 'pct'] }
const WAIT_SCHEMA = { type: 'object', properties: { done: { type: 'boolean' }, exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['done', 'exit_code', 'output'] }
const START_SCHEMA = { type: 'object', properties: { stop: { type: 'boolean' }, reason: { type: 'string' }, now_utc: { type: 'string' }, commit: { type: 'string' } }, required: ['stop', 'reason', 'now_utc', 'commit'] }
const BUILD_SCHEMA = { type: 'object', properties: {
  built: { type: 'array', items: { type: 'object', properties: { platform: { type: 'string' }, mode: { type: 'string' }, sha256: { type: 'string' }, host: { type: 'string' }, minutes: { type: 'number' } }, required: ['platform', 'mode'] } },
  failed: { type: 'array', items: { type: 'object', properties: { platform: { type: 'string' }, evidence: { type: 'string' } }, required: ['platform', 'evidence'] } },
  test_hosts: { type: 'string' }, note: { type: 'string' } }, required: ['built', 'failed'] }
const RUN_SCHEMA = { type: 'object', properties: { pidfile: { type: 'string' }, started: { type: 'array', items: { type: 'string' } }, left_out: { type: 'string' }, now_utc: { type: 'string' } }, required: ['pidfile', 'started'] }
const KINDS = ['bug', 'flake', 'harness', 'infra', 'upstream', 'image', 'unsupported-profile', 'silent-wrong']
const CLS_SCHEMA = { type: 'object', properties: {
  results: { type: 'string' },
  failures: { type: 'array', items: { type: 'object', properties: {
    id: { type: 'string' }, layer: { type: 'string' }, platform: { type: 'string' }, cells: { type: 'string' }, host: { type: 'string' },
    kind: { type: 'string', enum: KINDS }, evidence: { type: 'string' }, records: { type: 'string' } }, required: ['id', 'layer', 'platform', 'cells', 'kind', 'evidence'] } },
  notes: { type: 'string' } }, required: ['results', 'failures', 'notes'] }
const FIX_SCHEMA = { type: 'object', properties: {
  id: { type: 'string' }, fixed: { type: 'boolean' }, commits: { type: 'array', items: { type: 'string' } },
  platforms: { type: 'array', items: { type: 'string' } }, build: { type: 'string', enum: ['none', 'refresh', 'full'] },
  makes_due: { type: 'string' }, user_item: { type: 'string' }, summary: { type: 'string' }, touches_restore: { type: 'boolean' } },
  required: ['id', 'fixed', 'commits', 'platforms', 'build', 'makes_due', 'summary', 'touches_restore'] }
const REV_SCHEMA = { type: 'object', properties: { ok: { type: 'boolean' }, problems: { type: 'array', items: { type: 'object', properties: { sev: { type: 'string', enum: ['S1', 'S2', 'S3'] }, where: { type: 'string' }, what: { type: 'string' } }, required: ['sev', 'where', 'what'] } }, summary: { type: 'string' } }, required: ['ok', 'problems', 'summary'] }
const FZ_SCHEMA = { type: 'object', properties: { started: { type: 'boolean' }, reason: { type: 'string' }, commit: { type: 'string' }, pidfile: { type: 'string' }, set: { type: 'string' } }, required: ['started', 'reason'] }

// ---- guards ---------------------------------------------------------------------------------------
const runCmd = (label, cmd, ph) => agent(`Run exactly this one shell command as a single foreground Bash call (timeout 120000 ms) from ${REPO}, and nothing else: ${cmd}
Return its exit code and its output (the last 20 lines at most).`, { label, phase: ph || 'Guard', model: M_WAIT, effort: 'low', schema: CMD_SCHEMA })

const usageOk = async (where) => {
  if (!PAUSE_PCT) return true
  for (let i = 0; i <= USAGE_WAITS; i++) {
    const u = await agent(`${i ? 'First wait about 55 minutes: run "sleep 540" as a foreground Bash call (timeout 600000 ms) six times in a row, and run "' + CLAIM_REFRESH + '" once. Then ' : ''}Read this Claude account's plan usage: ToolSearch "get_usage", call the usage tool. Return available=true and pct = the HIGHEST percent used among the plan limits that apply, with its name and reset time. No such tool, or no limit applies: available=false, pct=0, say why in note. Do nothing else.`,
      { label: `usage:${where}:${i}`, phase: 'Guard', model: M_WAIT, effort: 'low', schema: USAGE_SCHEMA })
    if (!u || !u.available) return true
    if (u.pct < PAUSE_PCT) return true
    log(`usage ${u.pct}% (${u.limit || '?'}) >= ${PAUSE_PCT}% at ${where}: paused (check ${i + 1} of ${USAGE_WAITS + 1})`)
  }
  return false
}

let failRun = 0
const seen = (x) => { failRun = x ? 0 : failRun + 1; return x }
const tooManyFails = () => failRun >= MAX_FAILS

const waitCmd = (pf, guard) => `${CLAIM_REFRESH}; ${OG}/t2-wait.sh ${pf} 520 ${guard}`
const waiter = (label, ph, pf, guard) => agent(`Run exactly this command up to 6 times in a row, each as one foreground Bash call with timeout 600000 ms, stopping early when it exits 0 or 4: ${waitCmd(pf, guard)}
Do nothing else (never signal any process). Return done=true if the last call exited 0, its exit code, and its output.`, { label, phase: ph, model: M_WAIT, effort: 'low', schema: WAIT_SCHEMA })
const stopRuns = (label, ph, pidfile, why) => agent(`Stop RescueGrind1 ${LABEL}'s live runs (${why}). ${RULES}
For each line "<pid> <word> <log>" of ${pidfile}: if the pid is alive and its command line (ps -o args= -p PID) is that word's (an rg or t2 invocation started by this run), send it TERM (kill -TERM <pid>), nothing else, never a host process. Wait (foreground, at most 9 min a call, up to 30 min) until they are gone. Append a 'Stopped (${why})' section to ${D}/NOTES.md with 'date -u'. Return a one-line summary.`, { label, phase: ph, model: M_LIGHT })

const abortRun = async (where, pidfile) => {
  log(`${MAX_FAILS} agents in a row returned nothing (at ${where}): stopping the run`)
  const st = pidfile ? await stopRuns('abort:stop', 'Report', pidfile, `agents failing at ${where}`) : null
  await runCmd('abort:note', `mkdir -p ${D} && printf '\\n## STOPPED (%s): ${MAX_FAILS} agents in a row failed at ${where}; pids in ${pidfile || '(none)'}\\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Report')
  const rel = await runCmd('abort:release', `${CLAIM} release --owner ${OWNER}`, 'Report')
  return { aborted: where, stopped: st, claim_released: !!(rel && rel.exit_code === 0) }
}

// ---- the run --------------------------------------------------------------------------------------
phase('Guard')
const took = await runCmd('claim:take', CLAIM_TAKE)
if (!took || took.exit_code !== 0) {
  log(`farm claim not taken: ${took ? took.output.slice(-300) : 'agent failed'}; nothing started`)
  return { stopped: 'farm claim', claim: took, config }
}
log(`farm claim: ${took.output.trim().split('\n').pop()}`)

// world init refuses a host without bko-mondo of the commit: the Linux image carries it beside bko-holt.
const MONDO_STEP = `bko-mondo of that commit C (40 hex) must be in /bkoscratch/mondo-build/bin/linux (bko-mondo.build names it) on each host before its world init. Where it is not: on one build host H empty ~/backotter-work/mondo-src and fill it ('git -C ${REPO} archive --add-virtual-file="COMMIT:C" C LICENSE mondo holt/src | ssh H tar -C backotter-work/mondo-src -xf -'), run there 'HOLT_CRATE=mondo ${WT}/testvm/holttest1d/build-holt.sh --reserved ${LABEL}-mondo linux', then copy bko-mondo and bko-mondo.build to that folder on the other hosts`

const startPrompt = (c) => `Start cycle ${c} of RescueGrind1 ${LABEL}. ${RULES}
Steps: 0. '${CLAIM_TAKE}' (ours again: a refresh); exit 2: return stop=true with its output. 1. 'date -u'; past ${CUTOFF}: return stop=true. No run of this loop may be live (${D}/out/*.pids pids alive): return stop=false and say so.${MERGE_MAIN ? `
1b. Under the commit lock: git -C ${REPO} fetch ${REMOTE}; if ${REMOTE}/main has commits ${BRANCH} lacks, git -C ${REPO} merge --no-edit ${REMOTE}/main (clean merges only; a conflict: merge --abort, note it in NOTES.md); push ${BRANCH} as the commit rule says.` : ''}
2. The commit: ${c === 0 && HEAD ? HEAD : `${BRANCH}'s head`}. Make ${WT} from it on this machine (rm -rf ${WT}; mkdir -p ${WT}; git -C ${REPO} archive <commit> | tar -x -C ${WT}; echo <commit> > ${WT}/.backotter-commit) and rsync -a --delete it to ${WT} on each host of ${HOSTS} (after the claim refresh).${c === 0 ? `
3. Cycle 0 only: mkdir -p ${D}/out; '${RG} preflight --hosts ${HOSTS} --label ${OWNER} --notes ${D}' (a FAIL: fix what the procedure says, docs/rescuegrind1.md "Before launch", else stop=true); '${RG} t2 init --label ${OWNER} --notes ${D}'; ${MONDO_STEP}; on each host '${RG} --host H world init --label ${OWNER} --tree ${WT} --commit <commit>'; then for each of ${PLATS.join(',')} on one build host (pick-host) '${RG} --host H seed P --label ${OWNER} --tree ${WT}' unless the grind already has a finished set of it.` : ''}
Append a 'Cycle ${c} start' section to ${D}/NOTES.md. Return the schema (commit = the full sha).`

const buildPrompt = (c, commit, todo) => `Build step of RescueGrind1 ${LABEL} cycle ${c} (light, scripted; rescuegrind1.md §5.2). ${RULES}
Commit ${commit}, tree ${WT}. Platforms to build: ${JSON.stringify(todo)} (mode refresh: bko-holt or bko-rescue only changed; full: stick/ changed, or img-digest's base or tests digest moved, or no grind parent). At most ${MAX_BUILDS} builds this cycle: past that, build the first ${MAX_BUILDS} and list the rest in note.
For each: '${CLAIM_REFRESH}' (exit 2: stop, return what you have); pick a build host (testvm/pick-host --reserve ${BUILD_LINUX} for linux, --reserve ${BUILD_VM} for any other platform; a host whose grind world has the parent for a refresh); '${RG} --host H world init --label ${OWNER} --tree ${WT} --commit ${commit}' there if its holt-bin is not ${commit}'s (first: ${MONDO_STEP}); then '${RG} --host H build P --label ${OWNER} --tree ${WT}${' '}[--refresh] --run c${c}-P' (foreground, timeout 600000 ms per call; if it takes longer, run it detached with t2-detached.py and wait in foreground sleep loops). Exit 7 (the real images changed): STOP everything, write it to NOTES.md at the top, return it in failed. A build that fails: in failed with the last 20 lines of its log as evidence (a bug entry, kind image). Then fan the new sets out to the hosts that will test them: '${RG} fanout P --from H --to H2,H3 --label ${OWNER} --tree ${WT}'. Record each build (platform, mode, sha256 of the test image, host, minutes) from out/builds.jsonl. Return the schema.`

const runPrompt = (c, commit, plan, run) => `Run step of RescueGrind1 ${LABEL} cycle ${c} (light). ${RULES}
Commit ${commit}. Start these layer cells, each detached (nohup python3 ${OG}/t2-detached.py <word> > ${D}/out/${run}-<layer>-<platform>.log 2>&1 &), each right after '${CLAIM_REFRESH}' exits 0, the host H for each chosen by testvm/pick-host --reserve D M with the D M the word's --dry-run prints (run the word with --dry-run first, foreground; a refusal: note it, do not start it), on a host that has the grind set (rg status --host H). Passphrase and console cases go first (L3 before L5 before the rest on Linux). Append "<pid> <layer>.<platform> <log>" per started word to ${D}/out/${run}.pids:
${words(plan)}
If now plus the cells' estimates (docs/design/rescuegrind1.md §8) passes ${shift(CUTOFF, 30)}, start only what fits (L6, then L1, L2, L3, L5) and say what was left out. Return the schema at once: pidfile ${D}/out/${run}.pids (empty string if nothing started). Do not wait.`

const classifyPrompt = (c, run) => `Classify RescueGrind1 ${LABEL} cycle ${c} (light). ${RULES}
Read the cells this cycle ran: ${D}/out/${run}.pids (each log's last lines), and on the hosts ~/backotter-work/rg-${OWNER}/out/{l1,l3,l5,l6}.jsonl rows of run ${run} (jq; 'l3.py classify' and 'l5.py classify' on a record dir print the non-PASS entries), L2's from the isolated world (${T2ENV}; t2 ledger show). Never cat a results.json or serial log whole.
For EVERY non-PASS cell decide kind: ${KINDS.join(', ')} (silent-wrong: exit 0 and a judge diff, the worst, list it first; image: a grind build or the image itself; unsupported-profile: L1 hardware profiles.tsv should mark unsupported, a user item). GROUP failures sharing a root cause into ONE entry (cells space-separated). Do not list what a fixer of this run already works on (NOTES.md) unless new evidence. Fix nothing. Append a 'Cycle ${c}' section to ${D}/NOTES.md. Return the schema.`

const fixPrompt = (c, f) => `You are a High-effort fixer in RescueGrind1 ${LABEL} (cycle ${c}). ${RULES}
TASK: ${f.kind.toUpperCase()} in ${f.layer} on ${f.platform}, cells ${f.cells}${f.host ? ' on ' + f.host : ''}: ${f.evidence}. Records: ${f.records || ''}
Fixer rules (rescuegrind1.md §7.3): confirm from the records (do not rerun to reproduce unless the records cannot show the cause); find the root cause; a failing test first where the code has tests; the smallest correct fix; unit and local checks of what you touched (holt: testvm/holt-warm test ${OWNER}-rg1-${c}; rescue: ~/.cargo/bin/cargo +1.95.0 test --locked --offline in a warm dir on a build host under cmp-run.sh --reserve; py and shell tests); commit. NEVER build images, start farm runs or wait for them: say which platforms your commits touch (platforms), whether their images need a refresh (holt/src or rescue/src only) or a full build (stick/ changed), and which cells they make due (makes_due). A fix that changes restore output: do not make it, user_item. A fork bug: user_item with the evidence. kind silent-wrong: the highest priority; never weaken a judge to pass it. Set touches_restore=true if a commit changes holt/src or rescue/src (non-test code), fork code, restore output, or what an image does to internal disks at boot. Return the schema.`

const reviewed = async (c, f, fx) => {
  if (!fx || !fx.commits || !fx.commits.length || !fx.touches_restore) return fx
  const rv = await agent(`Adversarial review (read-only: change nothing, run nothing heavy) of a RescueGrind1 fixer's commits. ${RULES}
Cycle ${c}, item ${f.id}: ${String(f.evidence).slice(0, 1500)}. Fixer said: ${JSON.stringify(fx).slice(0, 4000)}
Read 'git show' of ${fx.commits.join(' ')}. Hunt: wrong root cause, regressions on the other six platforms, restore-output changes not approved, the ro-boot guarantee (an image must not write internal disks at boot), weakened tests or judges, other sessions' hunks swept in. S1 breaks restores or test validity; S2 a real bug likely to bite; S3 minor. ok=true only with no S1/S2. Return the schema.`, { label: `c${c}:review:${f.id}`, phase: 'Triage', schema: REV_SCHEMA, model: M_FIX, effort: E_FIX })
  const bad = rv ? rv.problems.filter(p => p.sev !== 'S3') : []
  if (!bad.length) return { ...fx, review: rv }
  const fx2 = await agent(fixPrompt(c, { ...f, evidence: `Review of your earlier fix (${fx.commits.join(' ')}) found: ${JSON.stringify(bad)}. Original: ${f.evidence}` }), { label: `c${c}:refix:${f.id}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
  return { ...fx, review: rv, refix: fx2 }
}

const triage = (c, f) => (async () => {
  if (f.kind === 'upstream' || f.kind === 'unsupported-profile') { log(`c${c} ${f.kind} ${f.cells}: recorded for the report`); return { c, f, note: f.kind } }
  const fx = await agent(fixPrompt(c, f), { label: `c${c}:fix:${f.id}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX }).then(x => reviewed(c, f, x))
  log(`c${c} fix ${f.id}: ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') + ' -> ' + (fx.platforms || []).join(',') + ' ' + fx.build : 'NOT fixed') : 'agent failed'}`)
  return { c, f, fix: fx }
})()

// What the fixers' commits make due next cycle: platforms to rebuild, and the cells to run.
const dueFrom = (results) => {
  const build = {}, cells = []
  for (const r of results) {
    const fx = r && r.fix && (r.fix.refix && r.fix.refix.fixed ? r.fix.refix : r.fix)
    if (!fx || !fx.fixed) continue
    for (const p of fx.platforms || []) {
      if (!PLATS.includes(p) || fx.build === 'none') continue
      build[p] = build[p] === 'full' || fx.build === 'full' ? 'full' : 'refresh'
    }
    if (fx.makes_due) cells.push(fx.makes_due)
  }
  return { build, cells }
}

const cycles = []
let triaged = [], due = { build: Object.fromEntries(PLATS.map(p => [p, 'refresh'])), cells: [] }, idle = 0, aborted = null, paused = null
for (let c = 0; c < MAXC && idle < MAX_IDLE; c++) {
  if (!(await usageOk(`c${c}`))) { paused = { at: `cycle ${c}`, args_for_relaunch: { ...A } }; break }
  phase('Start')
  const st = seen(await agent(startPrompt(c), { label: `c${c}:start`, phase: 'Start', model: M_LIGHT, schema: START_SCHEMA }))
  if (!st) { if (tooManyFails()) { aborted = await abortRun(`c${c} start`, null); break } continue }
  log(`c${c} start: ${st.reason} at ${st.now_utc} (${st.commit})`)
  if (st.stop) break
  const todo = Object.entries(due.build).map(([platform, mode]) => ({ platform, mode }))
  if (!todo.length && !due.cells.length && c > 0) { idle++; log(`c${c}: nothing due`); continue }
  phase('Build')
  const b = todo.length ? seen(await agent(buildPrompt(c, st.commit, todo), { label: `c${c}:build`, phase: 'Build', model: M_LIGHT, schema: BUILD_SCHEMA })) : { built: [], failed: [] }
  if (!b) { if (tooManyFails()) { aborted = await abortRun(`c${c} build`, null); break } continue }
  log(`c${c} build: ${b.built.map(x => x.platform + ':' + x.mode).join(' ') || 'none'}${b.failed.length ? '; FAILED ' + b.failed.map(x => x.platform).join(' ') : ''}`)
  const rebuilt = b.built.map(x => x.platform)
  // Due (§5.2): cycle 0 the whole matrix of the layers that are on; later the rebuilt platforms' smoke (L1, L6) and the fixers' named cells.
  const plan = c === 0 ? layerPlan(PLATS, LAYERS, `c${c}`) : layerPlan(rebuilt, LAYERS.filter(l => l === 'L1' || l === 'L6'), `c${c}`)
  const named = c === 0 ? '' : due.cells.join('; ')
  phase('Run')
  const run = `c${c}`
  const rs = seen(await agent(runPrompt(c, st.commit, plan, run) + (named ? `\nAlso the cells the fixers named (their rg or t2 words, same rules): ${named}` : ''), { label: `c${c}:run`, phase: 'Run', model: M_LIGHT, schema: RUN_SCHEMA }))
  if (!rs) { if (tooManyFails()) { aborted = await abortRun(`c${c} run`, null); break } continue }
  log(`c${c} run: ${rs.started.length} started${rs.left_out ? '; left out: ' + rs.left_out : ''}`)
  let guardHit = false
  for (let w = 0; w < WAITS && rs.pidfile; w++) {
    const r = seen(await waiter(`c${c}:wait${w}`, 'Wait', rs.pidfile, CYCLE_GUARD))
    if (!r && tooManyFails()) break
    if (r && r.done) break
    if (r && r.exit_code === 4) { guardHit = true; break }
  }
  if (tooManyFails()) { aborted = await abortRun(`c${c} wait`, rs.pidfile); break }
  if (guardHit) await stopRuns(`c${c}:stop`, 'Wait', rs.pidfile, `past the cycle guard ${CYCLE_GUARD}`)
  phase('Classify')
  const cls = seen(await agent(classifyPrompt(c, run), { label: `c${c}:classify`, phase: 'Classify', model: M_LIGHT, schema: CLS_SCHEMA }))
  const fails = ((cls && cls.failures) || []).concat(b.failed.map((x, i) => ({ id: `build-${x.platform}-${c}-${i}`, layer: 'build', platform: x.platform, cells: `build:${x.platform}`, kind: 'image', evidence: x.evidence })))
  log(`c${c} classified: ${cls ? cls.results : 'agent failed'}; ${fails.length} to triage`)
  phase('Triage')
  const results = await Promise.all(fails.map(f => triage(c, f).catch(e => ({ c, f, error: String(e) }))))
  triaged = triaged.concat(results)
  due = dueFrom(results)
  cycles.push({ c, start: st, build: b, run: rs, classify: cls, due })
  if (cls && !fails.length && c > 0) { log(`c${c}: a clean cycle: to the freeze`); break }
  if (st.now_utc && st.now_utc >= CUTOFF) break
}
if (aborted) return { ...aborted, config, cycles, triaged }
if (paused) return { paused, config, cycles, triaged }

phase('Freeze')
const fz = seen(await agent(`Start the FREEZE of RescueGrind1 ${LABEL} (rescuegrind1.md §5.3). ${RULES}
Cycles: ${JSON.stringify(cycles.map(x => ({ c: x.c, results: x.classify && x.classify.results, built: x.build && x.build.built }))).slice(0, 6000)}
One frozen head: nobody in this run commits to ${BRANCH} until the report. Steps: 0. '${CLAIM_TAKE}'; exit 2: started=false. 1. No run of this loop live (${D}/out/*.pids). ${MERGE_MAIN ? `Under the commit lock merge ${REMOTE}/main into ${BRANCH} (clean only) and push. ` : ''}The frozen head is ${BRANCH}'s head now; make ${WT} from it and rsync it to the hosts (as the Start step does).
2. The candidate set: build ALL of ${PLATS.join(',')} from the frozen head, '${RG} --host H build P ... --run freeze-P' (full where img-digest's base moved since cycle 0's baseline, else --refresh), fanned out to the test hosts. The candidate set stays in the grind dir (never images/P).
3. The full matrix, every layer that is on (${LAYERS.join(',')}), started detached as the Run step does, pidfile ${D}/out/freeze.pids:
${words(layerPlan(PLATS, LAYERS, 'freeze'))}
It must end by ${shift(REPORT_BY, -120)}: if it would not, leave out L2's wide Linux cells first, then L5, and say so. Return the schema at once.`, { label: 'freeze:start', phase: 'Freeze', schema: FZ_SCHEMA, model: M_FIX, effort: E_FIX }))
log(`freeze: ${fz ? fz.reason + ' commit ' + (fz.commit || '?') : 'start agent failed'}`)
let fdone = false
if (fz && fz.started && fz.pidfile) {
  for (let w = 0; w < FWAITS && !fdone; w++) {
    const r = seen(await waiter(`freeze:wait${w}`, 'Freeze', fz.pidfile, FREEZE_GUARD))
    if (!r && tooManyFails()) return { ...(await abortRun('freeze wait', fz.pidfile)), config, cycles, triaged, freeze: fz }
    fdone = !!(r && r.done)
    if (r && r.exit_code === 4) break
  }
}

phase('Report')
const report = await agent(`Final report of RescueGrind1 ${LABEL} (rescuegrind1.md §12). ${RULES}
Freeze: ${JSON.stringify(fz)}; finished: ${fdone}. Cycles and fixes: ${JSON.stringify({ cycles: cycles.map(x => ({ c: x.c, results: x.classify && x.classify.results, built: x.build && x.build.built })), triaged: triaged.map(t => ({ f: t.f && { id: t.f.id, kind: t.f.kind, cells: t.f.cells }, fix: t.fix && { fixed: t.fix.fixed, commits: t.fix.commits, user_item: t.fix.user_item } })) }).slice(0, 16000)}
Do: (1) date -u. If the freeze is still live, stop it (TERM to the pids of ${D}/out/freeze.pids, each after checking its command line is this run's word), so nothing runs at ${HARD_STOP}. (2) Read the freeze's rows (jq on the hosts' out/*.jsonl of run freeze, the isolated world's L2 rows): FIX NOTHING; commit nothing but notes. (3) Write ${D}/REPORT.md, plain short sentences: the frozen commit and branch; per platform the candidate image's sha256 and build mode, each layer's counts, every non-PASS cell with its cause; silent-wrong cases FIRST if any; unsupported profiles; size against size-budget.tsv; layers that were off and why (L4: RT13/RT14 not built${LAYERS.length < 5 ? '; ' + ALL_LAYERS.filter(l => l !== 'L4' && !LAYERS.includes(l)).join(',') + ': not asked for this run' : ''}); per cycle the bugs, fix commits and what they made due; build and matrix times measured (§7.4, §8 estimates against them); items needing the user; what is unpushed. Verdict per platform and overall: is the frozen head fit to promote holt-bin and rescue-bin from, to build an image round from, and to publish once ImgTest2All release passes on that round? If not, what must be fixed first. Give the user's commands after the report (§5.4: promote, img-round.sh run, ImgTest2All release, img-publish.sh) WITHOUT running any of them.${ON_MAIN ? '' : ` Say the verdict is for ${BRANCH} at the frozen commit; the main machine merges it and reruns what the merge makes due.`} Must be written by ${REPORT_BY}. (4) Return the report text.`, { label: 'report', phase: 'Report', model: M_FIX, effort: E_FIX })

const rel = await runCmd('claim:release', `${CLAIM} release --owner ${OWNER}`, 'Report')
log(`farm claim: ${rel ? rel.output.trim().split('\n').pop() : 'release agent failed (it expires by itself)'}`)
return { label: LABEL, config, cycles, triaged, freeze: fz, freeze_done: fdone, report, claim_released: !!(rel && rel.exit_code === 0) }
