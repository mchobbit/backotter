// A dry workflow run of rescuegrind1.js on a fake world (RG1-7's proof; test_rescuegrind1_js.py runs it).
// No agent runs: agent() returns canned answers by label, so nothing touches a host, a claim or a stick.
//   node rg1-dryrun.mjs SCRIPT ARGS_JSON [--wrap-only OUT]
// Prints one JSON document: the result, every agent call (label, model, effort, phase, prompt length,
// flags read from its prompt) and the log lines.  --wrap-only writes the script wrapped as an async
// function module to OUT (for node --check) and exits.
import { readFileSync, writeFileSync } from 'node:fs'

const [script, argsJson, flag, out] = process.argv.slice(2)
const src = readFileSync(script, 'utf8').replace(/^export const meta/m, 'const meta')
const body = `return (async () => {\n${src}\n})()`
if (flag === '--wrap-only') {
  writeFileSync(out, `export default async function run(args, agent, phase, log) {\n${body}\n}\n`)
  process.exit(0)
}
const A = JSON.parse(argsJson)
const calls = [], logs = [], phases = []
let cls = 0
const answer = (label, prompt) => {
  if (label === 'claim:take' && (A._dry || {}).claim_refused) return { exit_code: 2, output: 'held by linux-og' }
  if (label.startsWith('claim:') || label.startsWith('abort:')) return { exit_code: 0, output: `${label} ok` }
  if (label.startsWith('usage:')) return { available: false, pct: 0, note: 'dry run' }
  let m
  if ((m = /^c(\d+):start$/.exec(label))) return { stop: false, reason: 'fake world', now_utc: '2026-12-18T00:00:00Z', commit: 'f'.repeat(40) }
  if ((m = /^c(\d+):build$/.exec(label))) {
    const todo = JSON.parse(/Platforms to build: (\[.*?\]) \(mode/.exec(prompt)[1])
    return { built: todo.map(t => ({ platform: t.platform, mode: t.mode, sha256: 'a'.repeat(64), host: 'chopin', minutes: 3 })), failed: [], test_hosts: 'chopin,cinqcent' }
  }
  if ((m = /^c(\d+):run$/.exec(label))) return { pidfile: `/fake/out/c${m[1]}.pids`, started: ['x'], now_utc: '2026-12-18T01:00:00Z' }
  if (/:wait\d+$/.test(label)) return { done: true, exit_code: 0, output: 'done' }
  if ((m = /^c(\d+):classify$/.exec(label))) {
    cls++
    if (cls === 1) return { results: '1 FAIL', notes: '', failures: [{ id: 'g1', layer: 'L3', platform: 'linux', cells: 'l3:linux:Q9', kind: 'bug', evidence: 'Q9 rerun FAIL' }] }
    return { results: 'all PASS', notes: '', failures: [] }
  }
  if (/:fix:/.test(label) || /:refix:/.test(label)) return { id: 'g1', fixed: true, commits: ['1234567'], platforms: ['linux'], build: 'refresh', makes_due: 'rg l3 linux --cases Q9', summary: 'fixed', touches_restore: true }
  if (/:review:/.test(label)) return { ok: true, problems: [], summary: 'fine' }
  if (label === 'freeze:start') return { started: true, reason: 'freeze started', commit: 'f'.repeat(40), pidfile: '/fake/out/freeze.pids', set: 'rg-x' }
  if (label === 'report') return 'REPORT: fit to promote (dry run)'
  throw new Error(`dry run: no canned answer for agent ${label}`)
}
const agent = async (prompt, o) => {
  calls.push({ label: o.label, model: o.model || '', effort: o.effort || '', phase: o.phase || '', n: prompt.length,
    fbsd: /freebsd only on [^.]*pick-host --all --reserve \d+ \d+ --guest freebsd15-builder'/.test(prompt),
    big: /linux only on [^.]*pick-host --all --reserve \d+ \d+' prints/.test(prompt),   // (the big hosts)
    reserve: [...prompt.matchAll(/--reserve (\d[\d.]*) (\d[\d.]*)([^;,.')]*)/g)].map(m => [+m[1], +m[2], m[3].trim()]),
    push: /git -C \S+ push /.test(prompt), never_push: prompt.includes('NEVER git push'), merge: /merge --no-edit/.test(prompt),
    words: (prompt.match(/rg --host H (l\d) (\w+)/g) || []).concat(prompt.match(/rg l2 run/g) || []),
    plats: (/Platforms to build: (\[.*?\]) \(mode/.exec(prompt) || [null, ''])[1] })
  return answer(o.label, prompt)
}
const phase = (p) => { phases.push(p) }
const log = (s) => { logs.push(s) }
const run = new Function('args', 'agent', 'phase', 'log', body)
let result, error = null
try { result = await run(A, agent, phase, log) } catch (e) { error = String(e && e.message || e) }
process.stdout.write(JSON.stringify({ result, error, calls, logs, phases }) + '\n')
