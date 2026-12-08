# OtterGrind2: the Phase 2 commits, written now, committed then

docs/design/ottergrind2.md §18: files OtterGrind1 syncs and uses (t2lib FAMILIES, preflight,
janitor-rules.tsv) wait for Phase 2 (after OtterGrind1 releases the farm claim, with the user's
OK). They must be on `main` (merged by the Mac) before any sync of main reaches hosts holding og2
dirs, else the janitor finds those /bkoscratch dirs unclassified. OG2-2 wrote them here; nothing
below is in the tree's live files yet. Each is a digest input or a synced file:

- `testvm/test2/t2lib/__init__.py` is keyed by gate:selftest (`testvm/test2/t2lib/*.py`,
  layers.json "selftest" harness): the FAMILIES edit re-keys gate:selftest once (§6, decision 4).
- `testvm/test2/t2` (UNIT_DIRS) and `testvm/test2/gate/layers.json` (selftest's harness list) are
  gate:selftest inputs too.
- `testvm/janitor-rules.tsv` and `testvm/janitor` are synced to every host and run nightly there.

Until then og2 holds its ledger rows in `OG2_ROOT/runs/RUN/ledger-held.jsonl` (og2lib/ledger.py)
and `og2 ledger-flush RUN` writes them after.

## 1. FAMILIES (testvm/test2/t2lib/__init__.py:40)

Replace the line

    FAMILIES = ("gate", "stic", "holt", "guest", "img", "bs2")   # guest and img: reserved for later pieces; bs2: BackShot2 (docs/design/backshot2.md)

with

    FAMILIES = ("gate", "stic", "holt", "guest", "img", "bs2", "og2")   # guest and img: reserved for later pieces; bs2: BackShot2 (docs/design/backshot2.md); og2: OtterGrind2's sidecar rows (docs/design/ottergrind2.md §6)

Check after: `testvm/test2/t2 self-test` green; `testvm/og2/og2 self-test` green (test_og2_ledger's
`test_t2_refuses_og2_until_phase2` then takes its other branch).

## 2. og2's tests in t2's self-test (decision 4)

`testvm/test2/t2:696`:

    UNIT_DIRS = (os.path.join(HERE, "tests"), os.path.join(CHECKOUT, "testvm", "backshot2", "tests"),
                 os.path.join(CHECKOUT, "testvm", "og2", "tests"))

and in `testvm/test2/gate/layers.json`, gate `selftest`'s `harness`, after
`"tree:testvm/backshot2/**",`:

    "tree:testvm/og2/tests/*.py",
    "testvm/og2/og2lib/*.py",

(og2's tests import og2lib, so its modules are inputs of what the self-test runs. See
"Contradiction" below for §6's "layers.json only in OG2-16".)

## 3. Janitor rows (testvm/janitor-rules.tsv)

Insert these seven lines (tab-separated, exactly as in `janitor-rules.og2.tsv` beside this file,
which og2lib/janitor.py ROWS generates and test_og2_janitor checks) right after the line
`{HOME}/backotter-work/tmp	infra	-	keep	-` (the top infra block), above every general rule
(`{HOME}/backotter-work/*-wt` at :91 would otherwise take og2-wt as a 21-day leftover):

    /bkoscratch/og2/corpus	infra	-	keep	-	*	og2's merged fuzz corpora
    /bkoscratch/og2/runs/*/*	record	days=7,fails	archive-then-delete	results	*	an og2 job's kept dir
    /bkoscratch/og2/plant-*	cache	hours=12	delete	-	*	og2 prove's throwaway copies
    /bkoscratch/og2/warm/*	cache	days=14	delete	-	*	og2's warm cargo dirs, S4a's plain copies
    /bkoscratch/og2/vendor/*	cache	days=30	delete	-	*	og2's vendored crates, one dir per lockfile
    /bkoscratch/og2/cache/*	cache	days=30	delete	-	*	og2-plant's GOMODCACHE and builds
    {HOME}/backotter-work/og2-wt	infra	-	keep	-	*	OG2_WT, the cycle's frozen copy

Note: row 3 is kind `cache`, not §5.1's `leftover`: the janitor's own loader refuses
`leftover ... delete` ("delete is for rebuildable caches (kind cache) only", janitor
load_rules). See "Contradictions" below.

## 4. The janitor's `fails` for og2 (testvm/janitor)

`janitor-fails.diff` beside this file (`patch -p1` from the repo root): `og2_verdict()` reads
an og2 job dir's `verdict.json` (og2-host writes it): PASS, HARNESS, STOPPED release it after
days=7; FAIL (a finding) holds it until the file is 14 days old (§5.1 "7 days; 14 if a
finding"), then EXPIRED releases it. og2lib/janitor.py has the same rule; test_og2_janitor applies
the diff to a scratch copy of the janitor and checks both agree.

## 5. preflight `--og2` (testvm/ottergrind/preflight)

OG2-3 wrote og2's checks as `testvm/og2/preflight-og2` (also `og2 preflight`): og2's controller
dirs, host-check results not older than 7 days, no OG2-PLANT or OG2-OVERLAY in holt/ or rescue/
(nor in og2-wt), the plants' and the overlay's markers, no stray `*.wrap`.  preflight itself is
OtterGrind1's, synced to the farm and in use, so §18 holds its edit for Phase 2:
`preflight-og2.diff` beside this file (`patch -p1` from the repo root) adds `--og2`, which runs
preflight-og2 and adds its lines; without `--og2` preflight runs exactly the checks it runs today.
preflight is no Test2 digest input (layers.json names no testvm/ottergrind path), so the edit
re-keys nothing.  test_og2_plants' test_phase2_preflight_diff applies it to a scratch copy.
OG2-12 (`ottergrind2.js`, docs) calls `preflight --og2` once it is in.

## Contradictions found while building OG2-2 (the spec is not edited)

1. §5.1's janitor row `/bkoscratch/og2/plant-*	leftover	hours=12	delete` cannot load:
   the janitor allows `delete` for kind `cache` only. Proposed: kind `cache` (a plant copy is an
   rsync of og2-wt plus a patch: rebuildable), as `janitor-rules.og2.tsv` has it.
2. §6 says og2 touches `layers.json` only in OG2-16, while decision 4 puts og2's tests into
   gate:selftest's harness (`tree:testvm/og2/tests/*.py`), which is a layers.json edit. Proposed:
   decision 4's selftest harness lines go with the FAMILIES commit in Phase 2 (they re-key
   gate:selftest only, as decision 4 says); OG2-16 stays the only place new gate layers appear.
