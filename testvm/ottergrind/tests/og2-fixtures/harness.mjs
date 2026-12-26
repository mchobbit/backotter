// A fake world for ottergrind2.js (docs/design/ottergrind2.md §15, OG2-12): runs the workflow
// script with the Workflow tool's hooks faked.  Scripted agents ("Run exactly this one shell
// command", "Run one scripted command") run their command for real, in bash, against the stub
// repo the test made (args.repo); every other agent gets the world's canned answer for its label.
// No host, claim, t2 or og2 run is real: the stubs only log their argv.
//
//   node harness.mjs SCRIPT ARGS.json WORLD.json OUT.json
//
// WORLD.json: {"env": {...}, "answers": [{"label": "^c1:start$", "value": {...}}, ...]}
// OUT.json:   {"result", "error", "calls": [{label, model, effort, phase, schema, prompt}], "logs"}
import fs from 'node:fs'
import { spawnSync } from 'node:child_process'

const [, , scriptPath, argsPath, worldPath, outPath] = process.argv
const world = JSON.parse(fs.readFileSync(worldPath, 'utf8'))
const wargs = JSON.parse(fs.readFileSync(argsPath, 'utf8'))
const src = fs.readFileSync(scriptPath, 'utf8').replace(/^export const meta =/m, 'const meta =')
const calls = [], logs = []

const sh = (cmd) => {
  const r = spawnSync('bash', ['-c', cmd], { env: { ...process.env, ...(world.env || {}) }, encoding: 'utf8', timeout: 120000 })
  const out = ((r.stdout || '') + (r.stderr || '')).split('\n').slice(-20).join('\n')
  return { exit_code: r.status === null ? -1 : r.status, output: out }
}

const agent = async (prompt, opts = {}) => {
  const rec = { label: opts.label || '', model: opts.model || '', effort: opts.effort || '', phase: opts.phase || '', schema: !!opts.schema, prompt }
  calls.push(rec)
  if (prompt.startsWith('Run exactly this one shell command')) {
    const m = /and nothing else: ([\s\S]*?)\nReturn its exit code/.exec(prompt)
    return sh(m[1])
  }
  if (prompt.startsWith('Run one scripted command')) {
    const m = /^CMD: (.*)$/m.exec(prompt)
    return sh(m[1])
  }
  for (const a of world.answers || []) {
    if (new RegExp(a.label).test(rec.label)) return a.value === '$null' ? null : a.value
  }
  if (rec.label.startsWith('usage:')) return { available: false, pct: 0, note: 'fake world' }
  if (/:wait\d+$/.test(rec.label)) return { done: true, exit_code: 0, output: 'fake world: done' }
  if (rec.label === 'close') return 'loop closed (fake world)'
  if (rec.label === 'report') return 'REPORT (fake world)'
  if (rec.label === 'freeze:start') return { started: false, reason: 'fake world', now_utc: '2026-12-20T02:00:00Z' }
  throw new Error(`fake world: no answer for agent ${rec.label}`)
}
const parallel = async (thunks) => Promise.all(thunks.map(t => Promise.resolve().then(t).catch(() => null)))
const pipeline = async (items, ...stages) => Promise.all(items.map(async (it, i) => {
  let v = it
  for (const s of stages) { try { v = await s(v, it, i) } catch { return null } }
  return v
}))
const budget = { total: null, spent: () => 0, remaining: () => Infinity }

// The Workflow tool refuses these (they break resume): so does the fake world.
const RealDate = Date
globalThis.Date = class extends RealDate {
  constructor (...a) { if (!a.length) throw new Error('new Date() in a workflow script'); super(...a) }
  static now () { throw new Error('Date.now() in a workflow script') }
}
Math.random = () => { throw new Error('Math.random() in a workflow script') }

const AsyncFunction = (async () => {}).constructor
let result = null, error = null
try {
  const fn = new AsyncFunction('args', 'agent', 'log', 'phase', 'parallel', 'pipeline', 'budget', src)
  result = await fn(wargs, agent, (m) => logs.push(String(m)), (p) => logs.push(`[phase] ${p}`), parallel, pipeline, budget)
} catch (e) {
  error = String(e && e.message || e)
}
globalThis.Date = RealDate
fs.writeFileSync(outPath, JSON.stringify({ result, error, calls, logs }, null, 1))
