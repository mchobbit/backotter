# OtterGrind2: the Phase 2 commits (applied 2026-12-21)

docs/design/ottergrind2.md §18: files OtterGrind1 syncs and uses (t2lib FAMILIES, preflight,
janitor-rules.tsv) waited for Phase 2 (after OtterGrind1 released the farm claim, with the user's
OK). OG2-2 wrote them here; **Phase 2 applied steps 1-5 below on Bigfoot's `og2/20261221`
(user's OK, 2026-12-21; commits listed under "Applied")**. They must be on `main` (merged by the
Mac) before any sync of main reaches hosts holding og2 dirs, else the janitor finds those
/bkoscratch dirs unclassified. This dir keeps the rows and diffs as applied, and the janitor row
added since (step 3's row 3): og2's tests check the live files against them (test_og2_janitor,
test_og2_plants' test_phase2_preflight_og2, test_og2_ledger's test_t2_takes_og2_after_phase2).
Each is a digest input or a synced file:

- `testvm/test2/t2lib/__init__.py` is keyed by gate:selftest (`testvm/test2/t2lib/*.py`,
  layers.json "selftest" harness): the FAMILIES edit re-keys gate:selftest once (§6, decision 4).
- `testvm/test2/t2` (UNIT_DIRS) and `testvm/test2/gate/layers.json` (selftest's harness list) are
  gate:selftest inputs too.
- `testvm/janitor-rules.tsv` and `testvm/janitor` are synced to every host and run nightly there.

Before Phase 2 og2 held its ledger rows in `OG2_ROOT/runs/RUN/ledger-held.jsonl` (og2lib/ledger.py);
`og2 ledger-flush RUN` writes them now (it still holds them on a checkout whose t2lib lacks og2).

## Applied

- Steps 1-2 (FAMILIES, UNIT_DIRS, gate:selftest's harness lines): eb492abf
- Steps 3-4 (janitor rows, the janitor's `fails` for og2): 0a4aea80 (the `host-check` row came
  later; see step 3). `janitor-fails.diff`'s
  second hunk applied with fuzz 1 (offset 39): main's `faildays` branch (48129d21) now sits
  between its context lines; the change itself is as written (checked by hand).
- Step 5 (preflight `--og2`): 9b001bfd, clean.
- Contradiction 1: kind `cache` for plant-*; contradiction 2: the selftest harness lines went
  with step 2, OG2-16 stays the only place new gate layers appear (resolved so for Phase 2, 2026-12-21).

## 1. FAMILIES (testvm/test2/t2lib/__init__.py:40)

Replace the line

    FAMILIES = ("gate", "stic", "holt", "guest", "img", "bs2")   # guest and img: reserved for later pieces; bs2: BackShot2 (docs/design/backshot2.md)

with

    FAMILIES = ("gate", "stic", "holt", "guest", "img", "bs2", "og2")   # guest and img: reserved for later pieces; bs2: BackShot2 (docs/design/backshot2.md); og2: OtterGrind2's sidecar rows (docs/design/ottergrind2.md §6)

Check after: `testvm/test2/t2 self-test` green; `testvm/og2/og2 self-test` green (test_og2_ledger's
`test_t2_takes_og2_after_phase2`; `test_hold_without_og2_family` keeps the hold tested).

## 2. og2's tests in t2's self-test (decision 4)

`testvm/test2/t2` (UNIT_DIRS, :696 when written):

    UNIT_DIRS = (os.path.join(HERE, "tests"), os.path.join(CHECKOUT, "testvm", "backshot2", "tests"),
                 os.path.join(CHECKOUT, "testvm", "og2", "tests"))

and in `testvm/test2/gate/layers.json`, gate `selftest`'s `harness`, after
`"tree:testvm/backshot2/**",`:

    "tree:testvm/og2/tests/*.py",
    "testvm/og2/og2lib/*.py",

(og2's tests import og2lib, so its modules are inputs of what the self-test runs. See
"Contradiction" below for §6's "layers.json only in OG2-16".)

## 3. Janitor rows (testvm/janitor-rules.tsv)

Insert these nine lines (Phase 2 inserted seven; rows 3 and 9 came later, below. Tab-separated, exactly
as in `janitor-rules.og2.tsv` beside this file, which must equal og2lib/janitor.py ROWS, as
test_og2_janitor checks) right after the line
`{HOME}/backotter-work/tmp	infra	-	keep	-` (the top infra block), above every general rule
(`{HOME}/backotter-work/*-wt` at :91 would otherwise take og2-wt as a 21-day leftover):

    /bkoscratch/og2/corpus	infra	-	keep	-	*	og2's merged fuzz corpora
    /bkoscratch/og2/runs/*/*	record	days=7,fails	archive-then-delete	results	*	an og2 job's kept dir
    /bkoscratch/og2/host-check/*	record	days=14	archive-then-delete	results	*	one host-check fault-guest run's result and log
    /bkoscratch/og2/plant-*	cache	hours=12	delete	-	*	og2 prove's throwaway copies
    /bkoscratch/og2/warm/*	cache	days=14	delete	-	*	og2's warm cargo dirs, S4a's plain copies
    /bkoscratch/og2/vendor/*	cache	days=30	delete	-	*	og2's vendored crates, one dir per lockfile
    /bkoscratch/og2/cache/*	cache	days=30	delete	-	*	og2-plant's GOMODCACHE and builds
    {HOME}/backotter-work/og2-wt	infra	-	keep	-	*	OG2_WT, the cycle's frozen copy
    {HOME}/backotter-work/og2-local/*	cache	days=2	delete	-	*	OG2_LOCAL: og2's overlaid copies and cargo dirs of by-hand builds

Row 3 (`/bkoscratch/og2/host-check/*`) was added after Phase 2 (Phase 2's 0a4aea80 applied the
other seven): each `host-check fault-guest` run leaves its `result.json`, `exit` and `log` in a
`fault-guest-STAMP/` dir of its own there, on the host it ran on (one janitor unit each, aged on
its own), which the row keeps 14 days: the controller's fault-guest.json names the log, host-check
trusts that record for 7 days (hostcheck.py MAX_AGE_S) and preflight the HOST.json that follows
for 7 more; then it is archived to Bigfoot's results set and deleted. A run before that layout
(2a74dda4 on) left `fault-guest-STAMP.{json,exit,log}` flat in `/bkoscratch/og2/host-check`:
files, which no row reaches (the janitor's units are dirs); remove them by hand, with the user's OK.

Row 9 (`{HOME}/backotter-work/og2-local/*`) was added after the first farm proofs: OG2_LOCAL (og2lib/
local.py, plants/check-local.sh, the OG2_CARGO=1 tests) holds overlaid copies and cargo target dirs,
all rebuildable; one `test_og2_regress_cargo` run left 7.7 GB on a host. Each dir in it is a unit.

Note: row 4 is kind `cache`, not §5.1's `leftover`: the janitor's own loader refuses
`leftover ... delete` ("delete is for rebuildable caches (kind cache) only", janitor
load_rules). See "Contradictions" below.

## 4. The janitor's `fails` for og2 (testvm/janitor)

`janitor-fails.diff` beside this file (`patch -p1` from the repo root): `og2_verdict()` reads
an og2 job dir's `verdict.json` (og2-host writes it): PASS, HARNESS, STOPPED release it after
days=7; FAIL (a finding) holds it until the file is 14 days old (§5.1 "7 days; 14 if a
finding"), then EXPIRED releases it. og2lib/janitor.py has the same rule; test_og2_janitor checks
the live janitor agrees and that the diff, reversed, still applies to it.

## 5. preflight `--og2` (testvm/ottergrind/preflight)

OG2-3 wrote og2's checks as `testvm/og2/preflight-og2` (also `og2 preflight`): og2's controller
dirs, host-check results not older than 7 days, no OG2-PLANT or OG2-OVERLAY in holt/ or rescue/
(nor in og2-wt), the plants' and the overlay's markers, no stray `*.wrap`.  preflight itself is
OtterGrind1's, synced to the farm and in use, so §18 holds its edit for Phase 2:
`preflight-og2.diff` beside this file (`patch -p1` from the repo root) adds `--og2`, which runs
preflight-og2 and adds its lines; without `--og2` preflight runs exactly the checks it runs today.
preflight is no Test2 digest input (layers.json names no testvm/ottergrind path), so the edit
re-keys nothing.  test_og2_plants' test_phase2_preflight_og2 checks the live preflight (and
that the diff, reversed, still applies).  OG2-12 (`ottergrind2.js`, docs) calls `preflight --og2`.

## Contradictions found while building OG2-2 (the spec is not edited)

1. §5.1's janitor row `/bkoscratch/og2/plant-*	leftover	hours=12	delete` cannot load:
   the janitor allows `delete` for kind `cache` only. Proposed: kind `cache` (a plant copy is an
   rsync of og2-wt plus a patch: rebuildable), as `janitor-rules.og2.tsv` has it.
2. §6 says og2 touches `layers.json` only in OG2-16, while decision 4 puts og2's tests into
   gate:selftest's harness (`tree:testvm/og2/tests/*.py`), which is a layers.json edit. Proposed:
   decision 4's selftest harness lines go with the FAMILIES commit in Phase 2 (they re-key
   gate:selftest only, as decision 4 says); OG2-16 stays the only place new gate layers appear.
   (Its `rescue` layer went in ahead of it, 2026-12-23, by the user's word.)
