export const meta = {
  name: 'rewrite-batch',
  description: 'Rewrite a batch of Rust files: plan, two isolated rewrites, old/new comparison, blind judge, combine, recheck',
  phases: [{ title: 'Plan' }, { title: 'Write' }, { title: 'Prove' }, { title: 'Judge' }, { title: 'Combine' }, { title: 'Review' }],
}
const P = '@S@/pipe'
const arr = { type: 'array', items: { type: 'string' } }
const obj = (properties) => ({ type: 'object', required: Object.keys(properties), properties })
const str = { type: 'string' }, num = { type: 'number' }, yes = { type: 'boolean' }
const DONE = obj({ status: { type: 'string', enum: ['done', 'failed'] }, summary: str, doubts: arr })
const PLAN = obj({ ok: yes, why_not: str, groups: { type: 'array', minItems: 1, maxItems: 7, items: str }, doubts: arr })
const VERS = obj({ identical: yes, differing_groups: arr, bugs_missed_that_old_caught: num, bugs_caught: num, slower_groups: arr, evidence: str })
const PROOF = obj({ bugs_planted: num, old_caught: num, medium: VERS, high: VERS, labels: obj({ X: { type: 'string', enum: ['original', 'medium', 'high'] }, Y: { type: 'string', enum: ['original', 'medium', 'high'] }, Z: { type: 'string', enum: ['original', 'medium', 'high'] } }), doubts: arr })
const SCORE = obj({ score: num, why: str })
const VERDICT = obj({ bugs: arr, groups: { type: 'array', items: obj({ group: str, X: SCORE, Y: SCORE, Z: SCORE, faults_of_best: arr }) } })
const FINAL = obj({ status: { type: 'string', enum: ['done', 'failed'] }, identical: yes, code_lines_before: num, code_lines_after: num, speed: str, bugs_planted: num, old_tests_caught: num, new_tests_caught: num, caught_by_old_missed_by_new: num, crate_tests: str, glue: arr, doubts: arr })
const FINDINGS = obj({ findings: { type: 'array', items: obj({ kind: { type: 'string', enum: ['behaviour', 'lost-test-check', 'false-comment', 'secrets'] }, where: str, what: str, example: str }) } })
const MENDED = obj({ status: { type: 'string', enum: ['done', 'failed'] }, identical: yes, per_finding: arr, checks: str, doubts: arr })
const run = (prompt, label, phase, schema, effort = 'high') => agent(`Read ${P}/RULES.md first; it binds you.\n${prompt}`, { label, phase, model: 'opus', effort, schema })

const results = []
for (const file of args) results.push(...await pipeline([file],  // one file at a time
  async (f) => {
    const n = f.replace('/src/', '-').replace(/\.rs$/, '').replace(/[^a-z0-9]+/gi, '-'), D = `${P}/files/${n}`
    const plan = await run(`File: ${P}/base2/${f}. Write ${D}/BRIEF.md (mkdir -p), a page two rewriters will follow: what the file does and who uses it (grep in ${P}/base2); its split into 3 to 6 groups of related functions, plus one last group "tests", with the exact functions and types of each; everything frozen, name by name; the subtle behaviour a rewrite could lose (order of errors, odd input, trimming, overflow, rounding, limits); what private names the tests may use. Then write ${D}/original.rs: the same file with a scaffolding line "// ---- group N: name" before each group; items may be moved whole to sit in their group, nothing else changes; rustfmt clean, and it must compile and pass its tests in place (copy ${P}/base2 to ${D}/plan-tree for that, delete it after). Return the groups' names in order, tests last. ok=false if old and new can't be proved the same by running them side by side.`, `plan:${n}`, 'Plan', PLAN)
    if (!plan || !plan.ok) return { f, n, D, plan, stop: 'not provable' }
    return { f, n, D, plan }
  },
  async (s) => {
    if (s.stop) return s
    const write = (who, effort) => run(`Brief: ${s.D}/BRIEF.md. Your folder: ${s.D}/${who}; copy ${P}/base2 to ${s.D}/${who}/tree and build with CARGO_TARGET_DIR=${s.D}/${who}/target. Don't look at any other folder under ${s.D} (another rewriter works beside you).
Using what you know now, scrap the old ${s.f} and do better.
1. The code: start from ${s.D}/original.rs (its groups, order and marker lines stay). Rewrite all groups but the tests, keep the OLD tests word for word, run them. 2. Then the tests: rewrite that group; run your tests on the OLD code first, then on yours. Keep every thing the old tests check; add what they miss.
Deliver ${s.D}/${who}/final.rs (whole file with marker lines) and NOTES.md. Delete tree and target.`, `rewrite-${effort}:${s.n}`, 'Write', DONE, effort)
    const [medium, high, tool] = await parallel([
      () => write('alder', 'medium'), () => write('birch', 'high'),
      () => run(`Brief: ${s.D}/BRIEF.md. You build the tools that prove the rewrites, in ${s.D}/cmp; don't look at ${s.D}/alder or birch. Old code: ${s.D}/original.rs. A good example of all of this is @S@/pipe/example-cmp (README.md, if still there); be as strict but only as big as this file needs. No dependencies; python3 may make corpora.
- compare NEW.rs [--quick]: old and new side by side in one program (two modules by #[path], sharing the real modules they use, stubbed only where needed), every frozen function on real input (fixtures in ${P}/base2, files of this machine) and generated input, damaged input included, with branches and error texts counted so that none is missed. Compares results, error texts, order of side effects and panics. Where the file reads files or devices or runs programs through a trait or a fake: log every call in order, and make the k-th call fail (error, empty, cut short, too big) for every k. Exit 0: no difference; 1: difference, with a replay line; 3: doesn't compile. Full run about a minute, at most 3.
- mutants/: 30 or more realistic planted bugs over all code groups, each a real change of behaviour; check-tool shows that compare catches every one, and that old against old gives no difference.
- kill CODE_WITH_TESTS.rs [--jobs N]: which planted bugs, put in the OLD code, that file's tests catch. A compile error is an ERROR, not a catch. Save the old file's own result as kill-old.txt.
- bench A.rs B.rs...: speed with the crate's release profile, rounds interleaved, median ratio to A, for the functions that see real amounts of input.
Run all of them for real; write README.md.`, `tool:${s.n}`, 'Write', DONE),
    ])
    const stop = !tool || tool.status !== 'done' ? 'no comparison tool' : (medium?.status !== 'done' && high?.status !== 'done') ? 'no rewrite' : undefined
    return { ...s, medium, high, tool, stop }
  },
  async (s) => {
    if (s.stop) return s
    const proof = await run(`Brief: ${s.D}/BRIEF.md; tools: ${s.D}/cmp (README.md). The versions: ${s.D}/original.rs, "medium" = ${s.D}/alder/final.rs, "high" = ${s.D}/birch/final.rs (one that is missing counts as not identical). Run for both rewrites, for real: compare (full), kill, bench against the original. A difference in behaviour rules the GROUP it sits in out: don't repair anything, report it. identical: no difference anywhere; differing_groups: the exact names of the groups that differ (empty with identical=false means that you can't tell, and rules the whole version out; a difference in how secrets are wiped counts). slower_groups: the exact names of the groups (of ${s.plan.groups.join(' | ')}) whose rewrite takes over 7 % more time than the original on any realistic load, in two bench runs, beyond what original against original shows; bench a group alone in the original's file if you can't tell which one it is. No excuses such as "it is only typed keys": report the number. Doubt the tools too: read both rewrites for behaviour the tools can't see and try it.
Then prepare a blind judging: draw labels X, Y, Z at random (python3 random.SystemRandom), copy the three versions to ${s.D}/judge/X.rs, Y.rs, Z.rs, rustfmt clean, same group markers, with nothing that tells who wrote which. Write the labels nowhere on disk; return them.`, `prove:${s.n}`, 'Prove', PROOF)
    return { ...s, proof, stop: proof ? undefined : 'proof failed' }
  },
  async (s) => {
    if (s.stop) return s
    const verdict = await run(`You are a merciless judge. ${s.D}/judge/X.rs, Y.rs, Z.rs are three versions of one Rust file of a backup tool, meant to behave the same: one original, two rewrites. You aren't told which is which and must not try to find out: read only these three files (and RULES.md); no repository, no git, no builds. Groups are marked "// ---- group N: name" (ignore the marker lines): ${s.plan.groups.join(', ')}.
Score each group of each version out of 10: elegance, simplicity, and above all how fast a competent human new to it understands and trusts it; honest useful comments; no needless helper, indirection, cleverness or length. Longer is not better; shorter only when also clearer. Tests: legibility, what they'd catch, no bloat, clear failures. Use the whole scale. Give two versions the same score when you hesitate between them. One group's score must not colour another's. Return one entry per group, with exactly these names, and any bug or difference you believe you see.`, `judge:${s.n}`, 'Judge', VERDICT)
    if (!verdict) return { ...s, stop: 'no verdict' }
    const lab = s.proof.labels, by = {}
    for (const k of ['X', 'Y', 'Z']) by[lab[k]] = k
    const has = (list, g) => list.some(x => x === g || x.startsWith(g + ' ('))
    // The user allows good groups of a version that differs in another one.
    const fine = (v, g) => (v.identical || (v.differing_groups.length > 0 && !has(v.differing_groups, g))) && !v.slower_groups.some(x => x === g || x.startsWith(g + ' ('))
    const table = verdict.groups.map(g => {
      const sc = { original: g[by.original].score, medium: g[by.medium].score, high: g[by.high].score }
      const tests = g.group === s.plan.groups[s.plan.groups.length - 1]
      const open = ['medium', 'high'].filter(w => fine(s.proof[w], g.group) && !(tests && s.proof[w].bugs_missed_that_old_caught > 0))
      const best = open.sort((a, b) => sc[b] - sc[a])[0]
      return { group: g.group, ...sc, winner: best && sc[best] >= sc.original + 1 ? best : 'original' }  // in doubt, the original
    })
    return { ...s, verdict, table }
  },
  async (s) => {
    if (s.stop) return s
    const changed = s.table.some(r => r.winner !== 'original')
    const final = await run(`Brief: ${s.D}/BRIEF.md; tools: ${s.D}/cmp. Winners, group by group: ${JSON.stringify(s.table.map(r => [r.group, r.winner]))} (original = ${s.D}/original.rs, medium = ${s.D}/alder/final.rs, high = ${s.D}/birch/final.rs, each with its NOTES.md).
Your folder: ${s.D}/combo; copy ${P}/base2 to combo/tree and work on ${s.f} there. Put the winners into one file, word for word, changing only the glue the mix needs; list all glue. Take out the marker lines. Items of groups that stay original keep the places they had in the old file. In every reviewed function (tests too) of over 10 lines, fn line to closing brace, make the first line of its body "// autorewritten" (its group was won by a rewrite) or "// autoreviewed: original kept" (its group stays original); no mark on shorter ones.
Deliver combo/final.rs and combo/step1.rs, step2.rs, ...: from the old file, each step replaces one more changed group${changed ? '' : ' (none changed here: so one step, the marks alone)'}; the marks of kept groups go into the last step; each step compiles without new warnings, is rustfmt clean and passes its tests; the last is identical to final.rs. If a planted-bug diff under testvm/ quotes this file (see RULES.md), re-make it for the new code: write it to combo/extra/ and list it in combo/EXTRA.tsv, one line "stepN.rs<TAB>extra/NAME.diff<TAB>its path in the repo", N being the step that breaks the old diff. If the tests of this file stand in a file of their own that was rewritten (see the brief), deliver that file the same way, with the step of the tests group. combo/STEPS.tsv: one line per step, "stepN.rs<TAB>group name<TAB>one plain sentence for the commit message".
Go through the old tests assertion by assertion: each is still checked in the new tests, or put it back. Check every new comment against the code.
Then repeat every check on final.rs: compare (full), kill, bench, clippy --all-targets, rustfmt; plant at least 15 of the bugs in the NEW code too and see that its tests catch what the old tests catch there; run the whole test suite of its crate, and the tests in other crates that use this file, once (narrow it if it would take 15 minutes, and say how).
Count lines of code without tests, before and after. If a load is over 7 % slower than the old file in two bench runs, mend it with the smallest legible change, or take the other rewrite's group if it scored at least 1 above the original and is not slower; repeat the checks and list it as glue. If a check fails and glue can't mend it, put that group back to the original and say so. The full comparison of final.rs must show no difference at all.`, `combine:${s.n}`, 'Combine', FINAL)
    log(`${s.f}: ${final?.status ?? 'no result'}; ${s.table.map(r => r.group + '=' + r.winner).join(', ')}`)
    return { ...s, final }
  },
  async (s) => {
    if (s.stop || !s.final || s.final.status !== 'done') return s
    const reviews = []
    for (let round = 1; round <= 2; round++) {
      const rev = await run(`Old file: ${P}/base2/${s.f}. New file: ${s.D}/combo/final.rs. The new one was rewritten for legibility and must behave EXACTLY as before: public names, signatures, output, error texts, side effects and their order, laziness, panics and overflow, wiping of secrets. (Its callers and helpers: ${P}/base2. If its tests stand in a file of their own, compare those too: see ${s.D}/BRIEF.md.)
Read both files whole, on your own: don't read the notes, verdicts or tools of the others. Go function by function and hunt for any input or state of the system for which the two differ. Then go through the OLD tests assertion by assertion: is each still checked somewhere? Then check every comment that is new against the code. Don't report style, or faults that the old file has too. Change nothing, build nothing. A concrete example for each finding, each traced twice; an empty list is a good answer if you have looked hard.`, `review-${round}:${s.n}`, 'Review', FINDINGS)
      if (!rev) { reviews.push({ round, error: 'no review' }); break }
      if (!rev.findings.length) { reviews.push({ round, findings: [] }); break }
      const mend = await run(`Brief: ${s.D}/BRIEF.md; tools: ${s.D}/cmp; the combined file: ${s.D}/combo/final.rs, with step1.rs, step2.rs, ... and STEPS.tsv beside it. An independent reviewer found: ${JSON.stringify(rev.findings)}
Trace each yourself. For a real one: a lost check goes back into the tests (show, with a planted bug, that it catches again what the old one caught); a false comment is put right; a difference in behaviour or in the wiping of secrets that is a slip of a line gets the old behaviour back if that is a small, legible change, else the group goes back to the original. Carry each change into every stepN.rs from the step that brought the group on, so that the last step is identical to final.rs and each step still compiles and is rustfmt clean. Then repeat on final.rs: compare (full), kill, rustfmt, clippy, the file's own tests; bench if program code changed. per_finding: one line each, what you found and did.`, `mend-${round}:${s.n}`, 'Review', MENDED)
      reviews.push({ round, findings: rev.findings, mend })
      if (!mend || mend.status !== 'done' || !mend.identical) break
    }
    return { ...s, reviews }
  },
))
return results
