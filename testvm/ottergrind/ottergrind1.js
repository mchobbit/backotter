export const meta = {
  name: 'ottergrind1',
  description: 'OtterGrind1: multi-day Test2 test-and-fix loop on the BackOtter farm (cycles of due runs, a High fixer per grouped bug), then a frozen BkoTest2All and REPORT.md; holds the farm claim; never pushes main, never promotes',
  whenToUse: 'When the user says "OtterGrind1 until <deadline>". Procedure, inputs and args: docs/ottergrind1.md. Run testvm/ottergrind/preflight first.',
  phases: [
    { title: 'Guard', detail: 'farm claim and usage guard' },
    { title: 'Coverage', detail: 'optional: planned coverage items, test-first' },
    { title: 'Start', detail: 'sync, reproject, start due runs' },
    { title: 'Wait', detail: 'scripted waiters' },
    { title: 'Classify', detail: 'non-PASS rows, auto-accept known lines' },
    { title: 'Triage', detail: 'fixer per grouped bug, review' },
    { title: 'Close', detail: 'notes and loop summary' },
    { title: 'Freeze', detail: 'fresh BkoTest2All on the frozen head' },
    { title: 'Report', detail: 'final report, claim released' },
  ],
}

// ---- arguments (docs/ottergrind1.md "Workflow args") ---------------------------------------
const A = args || {}
const ISO = /^\d{4}-\d\d-\d\dT\d\d:\d\d(:\d\d)?Z$/
const need = (k) => { if (!A[k]) throw new Error(`ottergrind1: arg ${k} is required (docs/ottergrind1.md)`); return A[k] }
const iso = (k) => { const v = need(k); if (!ISO.test(v)) throw new Error(`ottergrind1: ${k} must be ISO UTC like 2026-12-06T16:00:00Z, got ${v}`); return isoOf(epochOf(v)) }   // always with seconds: scripts compare them as strings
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

const LABEL = need('label')                       // e.g. r5 or 20261212; names the notes dir
const OWNER = need('claim_owner')                 // this controller's farm-claim label, e.g. mac-main, linux-og
const CUTOFF = iso('cutoff')                      // no new cycle work after it; the freeze starts then
const REPORT_BY = iso('report_by')                // REPORT.md written by then
const HARD_STOP = A.hard_stop ? iso('hard_stop') : shift(REPORT_BY, 30)   // nothing of this run live after it
const FREEZE_DONE_BY = shift(REPORT_BY, -120)     // the freeze must end by then (drop ImgTest2All first)
const FREEZE_GUARD = shift(REPORT_BY, -105)       // waiters stop waiting for the freeze then
if (!(epochOf(CUTOFF) < epochOf(REPORT_BY) && epochOf(REPORT_BY) <= epochOf(HARD_STOP))) throw new Error('ottergrind1: want cutoff < report_by <= hard_stop')
const CYCLE_GUARD = shift(CUTOFF, 60)              // cycle runs still live then are stopped (the freeze needs the farm)
const START = A.start || 1
if (A.resume_c1 && START < 2) throw new Error('ottergrind1: resume_c1 needs start >= 2 (cycle 1 is classified, not run again)')
const MAXC = A.max_cycles || 12                   // cycles that started runs
const MAX_IDLE = A.max_idle || 60                 // cycles with nothing due (each waits up to 2 h); the cutoff ends them first
const MAX_FAILS = A.max_agent_failures || 3       // agents in a row that return nothing: stop the run
const WORK = A.work || '~/backotter-work'
const MAC_ROOT = A.mac_root || `${WORK}/test2`    // t2's controller root (T2_MAC_ROOT, if set)
const REPO = A.repo || '~/git/backotter'
const D = A.notes_dir || `${WORK}/og-${LABEL}`
const LOOP_WT = A.loop_wt || `${WORK}/loop-wt`
const BRANCH = A.branch || 'main'
const REMOTE = A.remote || 'origin'
const ON_MAIN = BRANCH === 'main'
const MERGE_MAIN = !ON_MAIN && (A.merge_main === undefined ? true : !!A.merge_main)
const HOSTS = A.hosts || 'chopin,cinqcent,cage,czerny,copland,clementi'
const ROUND = A.round || ''                       // e.g. rel16; empty: the promoted round, found by the Start agent
const IMAGES = A.images || ''                     // e.g. dev.20261201.bf65165; empty: the current published images
const FORKS = A.forks_dir || '~/git'
const FORK_FIXES = A.fork_fixes === undefined ? ON_MAIN : !!A.fork_fixes
const PRIOR = A.prior_notes || []                 // earlier rounds' NOTES.md paths on this machine
const APPROVED = A.approved_output_changes || []  // restore-output changes the user pre-approved, by id
const DEFERRED = A.deferred || ''                 // known open items to list, not work on
const CONTEXT = A.context || ''                   // run-specific facts from the user (pauses, unproven fixes)
const COAUTHOR = A.coauthor || 'Claude Opus 5.5 <noreply@anthropic.com>'
const M_LIGHT = A.model_light || 'sonnet'         // Start, Classify, lines review
const M_WAIT = A.model_wait || 'haiku'            // waiters, guards
const M_FIX = A.model_fix || 'opus'              // fixers, re-fixers, reviews, coverage planner, freeze start, report
const E_FIX = A.effort_fix || 'high'              // fixers, reviews, planner, freeze start, report (never max/xhigh)
const WAITS = A.wait_rounds || 20                 // waiter agents per cycle (about 1 h each)
const FWAITS = A.freeze_wait_rounds || 14
const PAUSE_PCT = A.usage_pause_pct === undefined ? 90 : A.usage_pause_pct   // 0: no usage guard
const USAGE_WAITS = A.usage_wait_checks === undefined ? 5 : A.usage_wait_checks
const CLAIM_H = A.claim_hours || 8
const T2 = './testvm/test2/t2'
const OG = `${REPO}/testvm/ottergrind`
const CLAIM = `${OG}/farm-claim`
const CLAIM_TAKE = `${CLAIM} take --owner ${OWNER} --hours ${CLAIM_H} --purpose 'OtterGrind1 ${LABEL} until ${HARD_STOP}'`
const CLAIM_REFRESH = `${CLAIM} refresh --owner ${OWNER} --hours ${CLAIM_H} --quiet`

const COMMIT_RULE = ON_MAIN
  ? `Repo ${REPO}, branch main: edit and commit in ${REPO} itself, on main only; never create a branch, NEVER git push.`
  : `Repo ${REPO}, branch ${BRANCH} (this is the second controller: docs/ottergrind1.md "Two controllers"): edit and commit in ${REPO} itself, on ${BRANCH} only (check 'git -C ${REPO} branch --show-current' first), never on main, never create another branch. After each commit, still under the commit lock, push that branch and nothing else: git -C ${REPO} push ${REMOTE} ${BRANCH}:refs/heads/${BRANCH} (never --force, never main; a rejected push: report it, do not rebase). ${MERGE_MAIN ? `Only the cycle Start and freeze agents merge ${REMOTE}/main into ${BRANCH}.` : `Never merge ${REMOTE}/main into it.`} The main machine merges ${BRANCH} into main (docs/ottergrind1.md "Two controllers").`

const RULES = `
STANDING RULES (the user's; break none; the full set is CLAUDE.md and docs/ottergrind1.md):
- ${COMMIT_RULE} Stage only your own hunks (explicit pathspecs, or git apply --cached of your own diff); other sessions may have uncommitted files: never touch, stage, stash, reset or revert them. Commit under the lock, and never into an open merge: until mkdir /tmp/bko-commit.lock 2>/dev/null; do sleep 3; done; if git -C ${REPO} rev-parse -q --verify MERGE_HEAD || git -C ${REPO} rev-parse -q --verify CHERRY_PICK_HEAD || git -C ${REPO} rev-parse -q --verify REVERT_HEAD; then echo 'NOT COMMITTED: a merge, cherry-pick or revert is open'; else git commit ...; fi; rmdir /tmp/bko-commit.lock . If it says NOT COMMITTED, a merge is half done there, probably another session's: leave it alone and report it. End every commit message with a blank line, then: Co-Authored-By: ${COAUTHOR}
- Never pkill/killall/pgrep by name or user; kill only PIDs you started. Never signal t2/bs2 host jobs or host runners, never rm their /mnt/bko-ram dirs. A t2 run is stopped only by TERM to its controller-side t2 pid on THIS machine, after the pid in ${MAC_ROOT}/runs/.lock-<family>.json and run.log's first line match.
- Farm claim: this run holds the farm claim as owner ${OWNER} (${CLAIM}). Run sync-hosts.sh and start t2 runs only right after '${CLAIM_REFRESH}' exits 0 (it renews the claim and fails unless it is ours; 'check' is no proof: it also passes when the claim is free). Exit 2: another owner holds it: start nothing and stop. Run sync-hosts.sh as 'FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh HOST...' (it refuses while the claim is another owner's).
- Farm: hosts ${HOSTS}. Name them on every t2 run: --hosts ${HOSTS} (as two words: --hosts and the list; a host that is not default is left out otherwise), and wherever a host list is given (pick-host, sync-hosts, vm-store relink). Bigfoot is not a test host; only Chopin talks to Bigfoot. Pick hosts with testvm/pick-host. apt-get always -y. ${ON_MAIN ? 'Local vm-store publish (on Chopin) is allowed; vm-store push to Bigfoot is not.' : 'No vm-store publish and no vm-store push on this controller (a branch controller must not publish images or generations main has no spec for): put what needs one in user_item.'} testvm/sync-hosts.sh runs only from ${REPO} on ${BRANCH} with the host list named (never bare: that adds bigfoot; never from a worktree, never with testvm/ or stick/ dirty), only while no t2/bs2 run of this machine is live (its family locks in ${MAC_ROOT}/runs), no host has /bkoscratch/test2/batch-running.json (a live t2 batch, any controller's), and only right after the claim refresh above exits 0. Fixers edit and commit in ${REPO} (rule above). Only the cycle Start agent moves ${LOOP_WT}; a detached worktree ${WORK}/<name>-wt of your own is only for running checks at a fixed commit or rsyncing to a host, and you remove it after. holt-warm tags start with ${OWNER}- (warm dirs live on the hosts, shared by every controller). Heavy work in /mnt/bko-ram under cmp-run.sh reservations. No admission overcommit or memory-risky tuning (unattended run).
- Restore fidelity first: never change restore output for hardening.${APPROVED.length ? ` The user pre-approved output changes ONLY for: ${APPROVED.join(', ')}.` : ''} Any other fix that changes restore output: do not make it, put it in user_item.
- ${ON_MAIN ? 'The loop may add guests and corpus cases (farm disk images; no pushes of them).' : 'The loop may add holt corpus cases (in the repo). It adds no guests (no new farm disk images or vm-store entries from a branch): put a needed guest in user_item.'}
- Bins: ${ROUND ? `the bin round is ${ROUND}` : 'use the promoted bin round (BUILD-INFO in ~/backotter-work/bko-bin on chopin; ~/backotter-work/round* there)'}. Promote nothing, rebuild no rescue image. ${FORK_FIXES ? `A fork fix (${FORKS}/rustic_core, ${FORKS}/rustic, branch backotter; never restic) is allowed when the bug is in rustic-bko: message starts "backotter:", under /tmp/bko-fork-commit.lock, unit-tested on a host, never pushed; say so in user_item.` : 'No fork commits on this controller: a bug in restic-bko or rustic-bko goes to user_item with the evidence.'}
- Images: ${IMAGES ? `the current images are ${IMAGES}` : 'the current published images (vm-store / ImgTest2 say which)'}; do not rebuild them.
- Out of scope unless the user said otherwise: BackShot1, BackShot2/bs2/bs2all, the A100 and other physical testbeds, git push of main, promoting holt-bin or bko-bin, rebuilding images.
- Notes: ${D}/NOTES.md (append; create if missing), logs and pidfiles in ${D}/out. t2 usage, --harness-stop 4 and the lines-accept procedure: docs/ottergrind1.md.${PRIOR.length ? ` Earlier rounds' notes (tail only, ~200 lines): ${PRIOR.join(' ')}.` : ''} Keep t2 self-test green.
- Deadlines: cycles start no new work after ${CUTOFF}; the final report is written by ${REPORT_BY}; nothing of this run may still run at ${HARD_STOP}.${DEFERRED ? `\n- Deferred (list them in the report, do not work on them unless the same fault shows in a Test2 family): ${DEFERRED}` : ''}${CONTEXT ? `\n- Run context from the user: ${CONTEXT}` : ''}
- TOKEN RULES: never read a whole log, serial console or report into your context: grep -n/-c, tail -n 40, head, wc, jq or python3 one-liners that print only what you need; write long findings to files under ${D}/out and quote only short excerpts. Do not re-read files.
- SUBAGENT RULE: ending your turn ends you for good. NEVER use Monitor or run_in_background to wait, and never return 'waiting'. Wait only with foreground Bash loops (until <cond>; do sleep 30; done, timeout 600000), repeated as needed.
- Start every t2 run detached so it outlives you and keeps its signals: cd ${LOOP_WT} && nohup python3 ${OG}/t2-detached.py ${T2} <Family> ... --hosts ${HOSTS} > LOG 2>&1 & (plain nohup leaves SIGINT/SIGHUP ignored and breaks t2's stop). To start one run after another: ${OG}/run-after.sh PID CUTOFF_UTC ${T2} ... under the same t2-detached.py (CUTOFF_UTC with seconds, e.g. ${CUTOFF}).
`

// ---- schemas ----------------------------------------------------------------------------------
const CMD_SCHEMA = { type: 'object', properties: { exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['exit_code', 'output'] }
const USAGE_SCHEMA = { type: 'object', properties: { available: { type: 'boolean' }, pct: { type: 'number' }, limit: { type: 'string' }, resets: { type: 'string' }, note: { type: 'string' } }, required: ['available', 'pct'] }
const WAIT_SCHEMA = { type: 'object', properties: { done: { type: 'boolean' }, exit_code: { type: 'number' }, output: { type: 'string' } }, required: ['done', 'exit_code', 'output'] }
const FIX_SCHEMA = { type: 'object', properties: {
  id: { type: 'string' }, fixed: { type: 'boolean' }, commits: { type: 'array', items: { type: 'string' } },
  retest: { type: 'string' }, makes_due: { type: 'string' }, user_item: { type: 'string' }, summary: { type: 'string' }, touches_restore: { type: 'boolean' } },
  required: ['id', 'fixed', 'commits', 'retest', 'summary', 'touches_restore'] }
const START_SCHEMA = { type: 'object', properties: {
  stop: { type: 'boolean' }, reason: { type: 'string' }, now_utc: { type: 'string' }, commit: { type: 'string' },
  pidfile: { type: 'string' }, runs: { type: 'array', items: { type: 'object', properties: { family: { type: 'string' }, run_id: { type: 'string' }, cells: { type: 'string' }, log: { type: 'string' } }, required: ['family', 'log'] } } },
  required: ['stop', 'reason', 'now_utc', 'runs', 'pidfile'] }
const CLS_SCHEMA = { type: 'object', properties: {
  now_utc: { type: 'string' }, results: { type: 'string' },
  auto_accepted: { type: 'array', items: { type: 'string' } },
  failures: { type: 'array', items: { type: 'object', properties: {
    id: { type: 'string' }, family: { type: 'string' }, run_id: { type: 'string' }, cell: { type: 'string' }, host: { type: 'string' },
    kind: { type: 'string', enum: ['bug', 'flake', 'lines-only', 'harness', 'upstream', 'infra'] },
    evidence: { type: 'string' }, records: { type: 'string' } }, required: ['id', 'family', 'run_id', 'cell', 'kind', 'evidence'] } },
  notes: { type: 'string' } }, required: ['now_utc', 'results', 'failures', 'notes'] }
const LINES_SCHEMA = { type: 'object', properties: { guest: { type: 'string' }, verdict: { type: 'string', enum: ['accepted', 'bug', 'unsure'] }, accepted_cmd: { type: 'string' }, reason: { type: 'string' } }, required: ['guest', 'verdict', 'reason'] }
const REV_SCHEMA = { type: 'object', properties: { ok: { type: 'boolean' }, problems: { type: 'array', items: { type: 'object', properties: { sev: { type: 'string', enum: ['S1', 'S2', 'S3'] }, where: { type: 'string' }, what: { type: 'string' }, fix: { type: 'string' } }, required: ['sev', 'where', 'what'] } }, summary: { type: 'string' } }, required: ['ok', 'problems', 'summary'] }
const COV_SCHEMA = { type: 'object', properties: { items: { type: 'array', items: { type: 'object', properties: {
  id: { type: 'string' }, title: { type: 'string' }, status: { type: 'string', enum: ['done', 'partial', 'open'] }, evidence: { type: 'string' }, task: { type: 'string' }, files: { type: 'array', items: { type: 'string' } } }, required: ['id', 'title', 'status', 'task'] } } }, required: ['items'] }
const FZ_SCHEMA = { type: 'object', properties: { started: { type: 'boolean' }, reason: { type: 'string' }, now_utc: { type: 'string' }, commit: { type: 'string' }, round: { type: 'string' }, pidfile: { type: 'string' }, logs: { type: 'string' }, families: { type: 'string' } }, required: ['started', 'reason', 'now_utc'] }

// ---- guards -------------------------------------------------------------------------------------
const runCmd = (label, cmd, phase) => agent(`Run exactly this one shell command as a single foreground Bash call (timeout 120000 ms) from ${REPO}, and nothing else: ${cmd}
Return its exit code and its output (the last 20 lines at most).`, { label, phase: phase || 'Guard', model: M_WAIT, effort: 'low', schema: CMD_SCHEMA })

// The usage guard (replaces round 4's hourly session cron): read the plan usage before each cycle and
// before the freeze; at PAUSE_PCT or more, wait about an hour per check, up to USAGE_WAITS checks.
const usageOk = async (where) => {
  if (!PAUSE_PCT) return true
  for (let i = 0; i <= USAGE_WAITS; i++) {
    const u = await agent(`${i ? 'First wait about 55 minutes: run "sleep 540" as a foreground Bash call (timeout 600000 ms) six times in a row, and also run "' + CLAIM_REFRESH + '" once. Then ' : ''}Read this Claude account's plan usage: use ToolSearch with the query "get_usage" to find a usage tool (for example mcp__ccd_session_mgmt__get_usage) and call it. Return available=true and pct = the HIGHEST percent used among the plan limits that apply (5-hour, weekly, per-model weekly), with that limit's name and reset time. If no such tool exists, or every limit is not_applicable or unavailable, return available=false, pct=0 and say why in note. Do nothing else.`,
      { label: `usage:${where}:${i}`, phase: 'Guard', model: M_WAIT, effort: 'low', schema: USAGE_SCHEMA })
    if (!u || !u.available) { if (!i) log(`usage guard at ${where}: no reading (${u ? u.note || '' : 'agent failed'}); going on`); return true }
    if (u.pct < PAUSE_PCT) { if (i) log(`usage ${u.pct}% at ${where}: going on`); return true }
    log(`usage ${u.pct}% (${u.limit || '?'}, resets ${u.resets || '?'}) >= ${PAUSE_PCT}% at ${where}: paused (check ${i + 1} of ${USAGE_WAITS + 1})`)
  }
  return false
}

phase('Guard')
const took = await runCmd('claim:take', CLAIM_TAKE)
if (!took || took.exit_code !== 0) {
  log(`farm claim not taken: ${took ? took.output.slice(-300) : 'agent failed'}; nothing started`)
  return { stopped: 'farm claim', claim: took }
}
log(`farm claim: ${took.output.trim().split('\n').pop()}`)

// ---- fixers -------------------------------------------------------------------------------------
const fixPrompt = (c, text, extra) => `You are a High-effort fixer in OtterGrind1 ${LABEL} (cycle ${c}) for backotter. ${RULES}
TASK: ${text}
${extra || ''}
Do: confirm from the records (do not rerun anything to reproduce unless the records cannot show the cause), find the root cause, write a failing test first where the code has tests, make the smallest correct fix, run the unit tests and the local checks of what you touched (t2 self-test, holt cargo test via testvm/holt-warm, shellcheck, py tests) and commit. Do NOT start or wait for any farm rerun (no t2 Family run): the next cycle reruns every cell your commit makes due, and that is the proof; say in retest which cells it makes due. Flakes get a real fix too unless the cause is clearly outside the repo. Do not run sync-hosts.sh. If out of reach, say exactly why. Set touches_restore=true if any commit changes holt/src (non-test code), restic/rustic fork code, or anything that changes what a restore writes; false for harness, test, guest-spec, docs-only changes. Return the schema.`

const reviewed = async (c, label, what, fx) => {
  if (!fx || !fx.commits || !fx.commits.length || !fx.touches_restore) return fx
  const rv = await agent(`Adversarial review of a fixer's commits (read-only: change nothing, run nothing heavy). ${RULES}
Cycle ${c}, item ${label}: ${String(what).slice(0, 1500)}
Fixer said: ${JSON.stringify(fx).slice(0, 4000)}
Read 'git show' of each commit (${fx.commits.join(' ')}) and the surrounding code. Hunt for: wrong root cause, regressions on other platforms/distros/guests on the same code path, restore-output changes not pre-approved, swallowed errors, retries or timeouts too broad, tests that do not test the change, weakened or skipped tests, other sessions' hunks swept in, Test2 re-keying more cells than needed. S1 = breaks backups/restores or test validity; S2 = real bug likely to bite; S3 = minor. ok=true only if no S1/S2. Return the schema.`, { label: `c${c}:review:${label}`, phase: 'Triage', schema: REV_SCHEMA, model: M_FIX, effort: E_FIX })
  const bad = rv ? rv.problems.filter(p => p.sev !== 'S3') : []
  log(`c${c} review ${label}: ${rv ? (rv.ok ? 'ok' : bad.length + ' S1/S2') : 'agent failed'}`)
  if (!bad.length) return { ...fx, review: rv }
  const fx2 = await agent(fixPrompt(c, `Review of your earlier fix for ${label} (commits ${fx.commits.join(' ')}) found: ${JSON.stringify(bad)}. Original item: ${String(what).slice(0, 1500)}`, 'Fix the review problems in new commits; if you disagree with a finding, show evidence.'), { label: `c${c}:refix:${label}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
  return { ...fx, review: rv, refix: fx2 }
}

const triage = (c, f) => (async () => {
  if (f.kind === 'upstream') { log(`c${c} upstream ${f.cell}: recorded`); return { c, f, note: 'upstream' } }
  if (f.kind === 'lines-only') {
    const r = await agent(`Guest-lines review, OtterGrind1 ${LABEL} cycle ${c}. ${RULES}
GuestTest2 run ${f.run_id}, guest ${f.cell}, host ${f.host || '?'}: TO-CLASS (new log lines are all that is wrong; the ledger row itself says FAIL), matching nothing accepted before. Evidence: ${f.evidence}. Records: ${f.records || ''}.
Read every new line (t2 guest-lines ${f.run_id} --show ${f.cell}); decide adversarially: benign churn (accept) or a defect in the guest, its update, or our harness (bug). Default to bug if a line shows an error our code could cause. If all benign, run '${T2} guest-lines ${f.run_id} --accept ${f.cell}' from ${LOOP_WT} (one guest per call). Return the schema.`, { label: `c${c}:lines:${f.cell}`, model: M_LIGHT, phase: 'Triage', schema: LINES_SCHEMA })
    if (r && r.verdict !== 'accepted') {
      let fx = await agent(fixPrompt(c, `Guest ${f.cell}, GuestTest2 run ${f.run_id}: lines review says ${r.verdict}: ${r.reason}. Evidence: ${f.evidence}. Records: ${f.records || ''}`), { label: `c${c}:fix:${f.cell}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
      fx = await reviewed(c, f.cell, f.evidence, fx)
      log(`c${c} fix ${f.cell}: ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') : 'NOT fixed') : 'agent failed'}`)
      return { c, f, lines: r, fix: fx }
    }
    log(`c${c} lines ${f.cell}: ${r ? r.verdict : 'agent failed'}`)
    return { c, f, lines: r }
  }
  const fx = await agent(fixPrompt(c, `${f.kind.toUpperCase()} in ${f.family} run ${f.run_id}, cell ${f.cell} on ${f.host || '?'}: ${f.evidence}. Records: ${f.records || ''}`,
    f.kind === 'infra' ? 'Classed infra: confirm it really is the host or network; if so change no code and say what the user should look at; if our code made it worse (missing retry or timeout), fix that.' : ''),
    { label: `c${c}:fix:${f.cell}`, phase: 'Triage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX }).then(x => reviewed(c, f.cell, f.evidence, x))
  log(`c${c} fix ${f.cell}: ${fx ? (fx.fixed ? 'fixed ' + fx.commits.join(',') : 'NOT fixed') : 'agent failed'}`)
  return { c, f, fix: fx }
})()

const pending = []
const cycles = []
let open = 0
let paused = null
const track = (p) => { open++; pending.push(p.finally(() => { open-- })) }

// 520 s: with the claim refresh (up to 60 s) one call stays under the 600 s Bash timeout.
const waitCmd = (pf, guard) => `${CLAIM_REFRESH}; ${OG}/t2-wait.sh ${pf} 520${guard ? ' ' + guard : ''}`
const waiter = (label, ph, pf, guard) => agent(`Run exactly this command up to 6 times in a row, each as one foreground Bash call with timeout 600000 ms, stopping early when it exits 0 or 4: ${waitCmd(pf, guard)}
Do nothing else (never signal any process). Return done=true if the last call exited 0, its exit code, and its output.`,
  { label, phase: ph, model: M_WAIT, effort: 'low', schema: WAIT_SCHEMA })

// Agents that return nothing (a usage limit, an outage) MAX_FAILS times in a row end the run:
// stop what it started, note it, release the claim (each best effort: those agents may fail too).
let failRun = 0
const seen = (x) => { failRun = x ? 0 : failRun + 1; return x }
const tooManyFails = () => failRun >= MAX_FAILS
const stopRuns = (label, ph, pidfile, why) => agent(`Stop OtterGrind1 ${LABEL}'s live t2 runs (${why}). ${RULES}
For each line "<pid> <family> <log>" of ${pidfile}: if the pid is alive, check it is that run's controller-side t2 (the pid in ${MAC_ROOT}/runs/.lock-<family>.json, and the run's run.log first line, match it); only then send it TERM (kill -TERM <pid>), never anything else, never a host process. Wait (foreground sleep chunks of at most 9 min, up to 30 min) until those pids are gone; a pid that does not match: leave it and say so. Append a short 'Stopped (${why})' section to ${D}/NOTES.md with 'date -u' and what was stopped. Return a one-line summary.`, { label, phase: ph, model: M_LIGHT })
const abortRun = async (where, pidfile) => {
  log(`${MAX_FAILS} agents in a row returned nothing (at ${where}): stopping the run`)
  const st = pidfile ? await stopRuns(`abort:stop`, 'Report', pidfile, `agents failing at ${where}`) : null
  const note = await runCmd('abort:note', `mkdir -p ${D} && printf '\n## STOPPED (%s): ${MAX_FAILS} agents in a row failed at ${where}; live pids in ${pidfile || '(none)'}: check them; relaunch as a new run\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Report')
  const rel = await runCmd('abort:release', `${CLAIM} release --owner ${OWNER}`, 'Report')
  return { aborted: where, stopped: st, note, claim_released: !!(rel && rel.exit_code === 0) }
}

// ---- coverage track (optional; only with args.coverage) -----------------------------------------
let cov = null
if (A.coverage && !A.skip_coverage && !A.freeze_only) {
  phase('Coverage')
  cov = await agent(`Plan OtterGrind1 ${LABEL}'s coverage half (read-only; change nothing). ${RULES}
The coverage items the user agreed: ${A.coverage}
For each, find out from git log, the code, holt/tests/corpus and the guest specs whether it is done, partial or open. For every item not done, write a self-contained task for a High-effort fixer: what to build, test-first, which files, how to prove it (unit tests, holt corpus case, HoltTest2 cell by name). Split items with several independent parts into one item per part. Items whose files overlap must be merged into one. Return the schema.`, { label: 'coverage:plan', phase: 'Coverage', schema: COV_SCHEMA, model: M_FIX, effort: E_FIX })
  const covItems = cov ? cov.items.filter(i => i.status !== 'done') : []
  log(`coverage: ${cov ? cov.items.length + ' items, ' + covItems.length + ' to do: ' + covItems.map(i => i.id).join(', ') : 'plan agent failed'}`)
  for (const it of covItems) {
    track((async () => {
      const fx = await agent(fixPrompt('cov', `Coverage item ${it.id}: ${it.title}. ${it.task}. Status found: ${it.status}. ${it.evidence || ''} Files: ${(it.files || []).join(', ')}`, 'This is new coverage, not a reported failure: test first, then the fix or the new case; a new HoltTest2 cell or corpus case that FAILs on the branch head is a finding: fix it if in scope, else report it.'), { label: `cov:${it.id}`, phase: 'Coverage', schema: FIX_SCHEMA, model: M_FIX, effort: E_FIX })
      const r = await reviewed('cov', it.id, it.title + ': ' + it.task, fx)
      log(`cov ${it.id}: ${r ? (r.fixed ? 'done ' + r.commits.join(',') : 'NOT done') : 'agent failed'}`)
      return { c: 'cov', f: { cell: it.id, kind: 'coverage', evidence: it.title }, fix: r }
    })())
  }
}

// ---- classify a paused cycle 1 (args.resume_c1 = {runs, pidfile}) --------------------------------
const classifyPrompt = (c, st, extra) => `Classify Test2 cycle ${c} of OtterGrind1 ${LABEL}. ${RULES}
Runs: ${JSON.stringify(st.runs)} (pidfile ${st.pidfile}). ${extra}Read each run's report/ledger rows (t2 ledger show, the run's report; grep, do not cat).
For EVERY non-PASS row (FAIL, FLAKY-FAIL, TO-CLASS, HARNESS, LOST, invalid, stop) decide kind: bug, flake (flakes still get a fixer), lines-only (TO-CLASS in the run's report and in t2 ledger show: a GuestTest2 row where new log lines are all that is wrong, logs its only unmet need; no fixer unless the lines review finds a defect; count it apart from FAIL in results), harness, upstream, infra.
A guest row they show as FAIL is never lines-only and never auto-accepted, also with extra.to_class_only true: an after:* need at LIMIT-NEW (a failed unit, a down service, a wrong mount or kernel; its fails name it) is a fault that was there before the update too. Kind bug: a fixer mends it, or classes it in testvm/test2/guest/limits.json with the reason. The rerun of a real FAIL that has only new lines left is kind flake.
AUTO-ACCEPT: a lines-only (TO-CLASS) row whose every new line matches a line form already accepted for that guest or a sibling (search ${WORK}/test2/guest-baselines, ${D}/NOTES.md${PRIOR.length ? ', ' + PRIOR.join(', ') : ''}, and the accepted-lines history under testvm/test2): accept it with '${T2} guest-lines <run> --accept <guest>' from ${LOOP_WT} (one guest per call), list it in auto_accepted with the match; not a failure. Anything never accepted before is lines-only for review.
Do not list a failure a fixer in this round is already working on (see ${D}/NOTES.md) unless it is new evidence. Give evidence and record dirs. Fix nothing. GROUP: failures that share a root cause or the same code area (same script, same guest image, same harness step) are ONE entry: put all their cells space-separated in cell, all run ids in run_id, so one fixer handles them. Append a 'Cycle ${c}' section to ${D}/NOTES.md. Return the schema.`

if (A.resume_c1 && !A.freeze_only) {
  const st = A.resume_c1
  const cls = await agent(classifyPrompt(1, st, 'Cycle 1 was paused; its runs have ended. Do NOT rerun skipped cells now: the next cycle will. '), { label: 'c1:classify', phase: 'Classify', model: M_LIGHT, schema: CLS_SCHEMA })
  const fails = (cls && cls.failures) || []
  log(`c1 classified: ${cls ? cls.results : 'agent failed'}; ${fails.length} to triage, ${cls && cls.auto_accepted ? cls.auto_accepted.length : 0} auto-accepted`)
  cycles.push({ c: 1, start: st, classify: cls })
  for (const f of fails) track(triage(1, f))
}

// ---- the cycles -----------------------------------------------------------------------------------
let used = 0, idle = 0, aborted = null
for (let c = START; used < MAXC && idle < MAX_IDLE && !A.freeze_only; c++) {
  if (!(await usageOk(`c${c}`))) { paused = { at: `cycle ${c} start`, args_for_relaunch: { ...A, start: c, resume_c1: undefined, coverage: undefined } }; break }
  const full = (c === 1)
  const st = await agent(`Start Test2 cycle ${c} of OtterGrind1 ${LABEL} for backotter. ${RULES}
Cutoff for starting work: ${CUTOFF}. Steps:
0. '${CLAIM_TAKE}' (yours again: a refresh). Exit 2 (another owner): start nothing, return stop=true with its output as reason.
1. 'date -u'. Check this machine's t2 family locks (${MAC_ROOT}/runs/.lock-*.json, the pids alive): if a run of a family is still live, do not start that family again; another session's runs may coexist. '${T2} batch status' must show no live batch, and no host may have /bkoscratch/test2/batch-running.json (another controller's batch): if one does, start nothing and return stop=false, runs=[], reason saying so.${MERGE_MAIN ? `
1b. Bring ${BRANCH} up to date with main, under the commit lock: git -C ${REPO} fetch ${REMOTE}; if ${REMOTE}/main has commits ${BRANCH} lacks, git -C ${REPO} merge --no-edit ${REMOTE}/main. Only a clean merge: on any conflict or refusal (local changes), git -C ${REPO} merge --abort, change nothing else, and note it in ${D}/NOTES.md (the user resolves it). After a merge, push ${BRANCH} as the commit rule says and note the merged range.` : ''}
2. Create ${LOOP_WT} as a detached worktree of ${REPO} if missing, else git -C ${LOOP_WT} checkout --detach ${BRANCH}. If ${BRANCH}'s head differs from the hosts' sync stamp (~/backotter-work/testvm/.backotter-commit on each host) and step 1 allows it, run '${CLAIM_REFRESH}' and, if it exits 0, FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${HOSTS.split(',').join(' ')} from ${REPO} (on ${BRANCH}, testvm/ and stick/ clean); then '${T2} guest-fingerprints --reproject'.${c === START ? ` Check every host of ${HOSTS} is ready like any farm host (sync stamp, vm-store cache at latest for the due guests, ~/backotter-work/holt-bin and bko-bin, the cmp-run.sh/cmp-pop.sh links; testvm/HOSTS.md join steps); fix what is missing (vm-store relink-caches --hosts H from Chopin, sync-hosts.sh) and note it; if a family cannot use a host, say why in NOTES.md.` : ''}
3. ${full ? `This is cycle 1: a FRESH BkoTest2All (every cell runs again, nothing taken from earlier PASS rows; docs/ottergrind1.md "BkoTest2All"), staggered: HoltTest2All first; GuestTest2All about 15 min later (an sh -c 'sleep 840; exec ...' under t2-detached.py); SticTest2All ${ROUND || '<round>'}; GateTest2All ${ROUND || '<round>'}; and ImgTest2All${IMAGES ? ' on ' + IMAGES : ''} (if it cannot run beside HoltTest2, start it with run-after.sh on the Holt pid, cutoff ${CUTOFF}, and --lock-wait 2h). First read the estimates ('${T2} plan <Family>All ...'): if now + the estimate would pass ${shift(CUTOFF, 30)}, start only what fits, in the order Holt, Stic, Guest, Gate, Img, and say what was left out; nothing fits or the cutoff has passed: return stop=true.` : `Ask t2 what is due per family (t2 plan HoltTest2 stale, SticTest2 ${ROUND || '<round>'} stale, GuestTest2 stale, GateTest2 ${ROUND || '<round>'} stale, ImgTest2 stale) and its estimates. If nothing is due and the cutoff is more than 1 h away, wait (sleep chunks of at most 9 min) up to 2 h for fixers to make cells due, then return stop=false with runs=[]. If now + the estimated duration would pass the cutoff plus 30 min, start only what fits (prefer Holt, then Stic, Guest, Gate, Img) or return stop=true if nothing fits or the cutoff has passed.`}
4. Run '${CLAIM_REFRESH}' (exit 2: start nothing, return stop=true). Start from ${LOOP_WT}, each with --harness-stop 4 and --hosts ${HOSTS}, detached with t2-detached.py under nohup, log ${D}/out/c${c}-<family>.log, and append "<controller-pid> <family> <log>" per run to ${D}/out/c${c}.pids.
5. Return the schema at once; pidfile = the .pids path (an empty string when no run started); commit = ${LOOP_WT}'s HEAD. Do not wait for the runs.`, { label: `c${c}:start`, phase: 'Start', model: M_LIGHT, schema: START_SCHEMA })
  if (!seen(st)) { log(`c${c} start agent failed`); if (tooManyFails()) { aborted = await abortRun(`c${c} start`, null); break } continue }
  log(`c${c} start: ${st.reason} (${st.runs.length} runs) at ${st.now_utc}`)
  if (st.stop) break
  if (!st.runs.length) { idle++; continue }
  used++
  if (!st.pidfile) { log(`c${c}: runs started but no pidfile returned; not waiting, classifying what exists`) }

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

  const cls = seen(await agent(classifyPrompt(c, st, `If a run stopped (harness stop, host loss), rerun only its unfinished cells by name from ${LOOP_WT} with --harness-stop 4 --hosts ${HOSTS} (only if before the cutoff ${CUTOFF}, after '${CLAIM_REFRESH}' exits 0) and wait (sleep chunks of at most 9 min) before classifying. `), { label: `c${c}:classify`, phase: 'Classify', model: M_LIGHT, schema: CLS_SCHEMA }))
  const fails = (cls && cls.failures) || []
  log(`c${c} classified: ${cls ? cls.results : 'agent failed'}; ${fails.length} to triage, ${cls && cls.auto_accepted ? cls.auto_accepted.length : 0} auto-accepted`)
  cycles.push({ c, start: st, classify: cls })
  for (const f of fails) track(triage(c, f))
  if (!cls && tooManyFails()) { aborted = await abortRun(`c${c} classify`, null); break }
  if (cls && !fails.length && open === 0) { log(`c${c}: a clean cycle with no fixer open: going to the freeze early`); break }
}
if (idle >= MAX_IDLE) log(`${MAX_IDLE} idle cycles: going to the freeze`)

const triaged = (await Promise.all(pending.map(p => p.catch(e => ({ error: String(e) }))))).filter(Boolean)
if (aborted) return { ...aborted, cycles, triaged }
if (paused) {
  const pn = await runCmd('pause:note', `mkdir -p ${D} && printf '\\n## PAUSED by the usage guard (%s): at ${paused.at}; relaunch with start=${paused.args_for_relaunch.start}\\n' "$(date -u +%FT%TZ)" >> ${D}/NOTES.md`, 'Guard')
  log(`paused at ${paused.at}; the farm claim stays (it expires ${CLAIM_H} h after the last refresh); relaunch with the args in the result`)
  return { paused, cycles, triaged, note: pn }
}

phase('Close')
const close = await agent(`Close OtterGrind1 ${LABEL}'s cycle loop (before the freeze). ${RULES}
Cycles: ${JSON.stringify(cycles.map(x => ({ c: x.c, runs: x.start.runs, results: x.classify && x.classify.results, auto: x.classify && x.classify.auto_accepted }))).slice(0, 8000)}
Triage and coverage: ${JSON.stringify(triaged).slice(0, 16000)}
Do: (1) check each commit exists on ${BRANCH}; list 'git log ${REMOTE}/${BRANCH}..${BRANCH}' (or ${REMOTE}/main..${BRANCH} if the remote has no ${BRANCH}); (2) if no t2 run of this machine is live, no host has a batch beacon, and '${CLAIM_REFRESH}' exits 0, run FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${HOSTS.split(',').join(' ')} from ${REPO} and '${T2} guest-fingerprints --reproject'; (3) append 'loop summary' to ${D}/NOTES.md: per cycle runs and results, each bug with fix commit and retest, coverage items done/not done, accepted lines, upstream/infra, user items, deferred items, still-FAIL cells; (4) return a plain summary for the freeze agent with 'date -u'.`, { label: 'close', phase: 'Close' })

phase('Freeze')
if (!(await usageOk('freeze'))) {
  log('paused before the freeze; relaunch with freeze_only: true')
  return { paused: { at: 'freeze', args_for_relaunch: { ...A, freeze_only: true, resume_c1: undefined, coverage: undefined } }, cycles, triaged, close }
}
const fz = seen(await agent(`Start the FREEZE run of OtterGrind1 ${LABEL}. ${RULES}
Loop summary: ${String(close).slice(0, 6000)}
The freeze proves ONE frozen head: nobody in this run commits to ${BRANCH} or the forks until it ends (if 'git status' or a live agent shows otherwise, wait up to 30 min, then freeze at what is committed). Steps:
0. '${CLAIM_TAKE}'; exit 2: start nothing, return started=false.
1. date -u. No t2 run of this machine may be live; wait for one (sleep chunks of at most 9 min, up to 60 min).
${MERGE_MAIN ? `1b. Under the commit lock: git -C ${REPO} fetch ${REMOTE}; merge ${REMOTE}/main into ${BRANCH} if it has new commits, clean merges only (conflict: merge --abort and freeze without it; say so); push ${BRANCH}. The frozen head is ${BRANCH} after this step.
` : ''}2. Forks: ${FORK_FIXES ? `if this round committed to ${FORKS}/rustic_core or ${FORKS}/rustic, build a new unpromoted bin round the way the last round was built (stick/build-round.sh; ~/backotter-work/round* on chopin) and run the sweep on it; else use the promoted round.` : 'use the round named in the rules (no fork commits on this controller).'} Do not promote.
3. From ${REPO} on ${BRANCH}, after '${CLAIM_REFRESH}' exits 0: FARM_CLAIM_OWNER=${OWNER} testvm/sync-hosts.sh ${HOSTS.split(',').join(' ')}, then '${T2} guest-fingerprints --reproject'. git -C ${LOOP_WT} checkout --detach ${BRANCH}; record the commit.
4. Start a FRESH BkoTest2All with the policy harness stop (2, the default; NO --harness-stop 4): SweepTest2 <round> (Gate, Stic, Holt, Guest) and ImgTest2All${IMAGES ? ' on ' + IMAGES : ''} (docs/ottergrind1.md "BkoTest2All"), both with --hosts ${HOSTS}. Estimate its duration; it must finish by ${FREEZE_DONE_BY}. If it would not, drop ImgTest2All first and say so. Detached with t2-detached.py under nohup from ${LOOP_WT}: logs ${D}/out/freeze-<family>.log, pidfile ${D}/out/freeze.pids with one "<controller-pid> <family> <log>" line per t2 process.
5. Return the schema at once.`, { label: 'freeze:start', phase: 'Freeze', schema: FZ_SCHEMA, model: M_FIX, effort: E_FIX }))
log(`freeze: ${fz ? fz.reason + ' at ' + fz.now_utc + ' commit ' + fz.commit + ' round ' + fz.round : 'start agent failed'}`)
let fdone = false
if (fz && fz.started && fz.pidfile) {
  for (let w = 0; w < FWAITS && !fdone; w++) {
    const r = seen(await waiter(`freeze:wait${w}`, 'Freeze', fz.pidfile, FREEZE_GUARD))
    if (!r && tooManyFails()) return { ...(await abortRun('freeze wait', fz.pidfile)), cycles, triaged, close, freeze: fz }
    fdone = !!(r && r.done)
    if (r && r.exit_code === 4) { log(`freeze: guard ${FREEZE_GUARD} passed with the freeze live`); break }
  }
}

phase('Report')
const report = await agent(`Final report of OtterGrind1 ${LABEL}. ${RULES}
Freeze start: ${JSON.stringify(fz)} ; freeze finished: ${fdone}. Loop summary: ${String(close).slice(0, 5000)}
Do: (1) date -u. If the freeze is still live, report what exists and say so; then stop it by TERM on its controller-side t2 pids from ${D}/out/freeze.pids, each after matching its ${MAC_ROOT}/runs/.lock-<family>.json and run.log's first line, so nothing runs at ${HARD_STOP}, and wait for them to exit. Never signal host runners. (2) Read every freeze row: counts per family (TO-CLASS apart from FAIL); every non-PASS row with its kind and evidence. FIX NOTHING; commit nothing but notes. (3) Write ${D}/REPORT.md, plain short sentences for the user: the frozen commit, branch and round; freeze counts per family and every non-PASS cell with its cause; per cycle the bugs found, fix commits and retests; coverage items done and not done; new guests and corpus cases; accepted guest lines; upstream and infra items; untested guests; deferred items; items needing the user; what is unpushed (git log ${REMOTE}/main..${BRANCH} and each fork's ${REMOTE}/backotter..backotter)${ON_MAIN ? '' : `; that ${BRANCH} waits for the main machine to merge it, which ${REMOTE}/main commits it already has (git log --oneline ${BRANCH}..${REMOTE}/main lists what it lacks), and any merge of main that conflicted`}; and a clear verdict on whether the frozen head is fit to promote into holt-bin and rebuild the rescue images from, and what must be fixed first if not.${ON_MAIN ? '' : ` Say plainly that the verdict is for ${BRANCH} at the frozen commit; once the main machine merges it, main must rerun what the merge makes due (t2 plan ... stale) before promoting.`} Do NOT promote, rebuild or push main. Must be written by ${REPORT_BY}. (4) Return the report text.`, { label: 'report', phase: 'Report', model: M_FIX, effort: E_FIX })

const rel = await runCmd('claim:release', `${CLAIM} release --owner ${OWNER}`, 'Report')
log(`farm claim: ${rel ? rel.output.trim().split('\n').pop() : 'release agent failed (it expires by itself)'}`)
return { label: LABEL, branch: BRANCH, coverage: cov, cycles, triaged, close, freeze: fz, freeze_done: fdone, report, claim_released: !!(rel && rel.exit_code === 0) }
