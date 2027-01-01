# The Sunday round: programs and rescue images

**DRAFT, 2027-01-02. Not scheduled, and never run as a whole.** The first
Sunday round runs with the user present. After that the user decides whether it
runs by itself.

Once a week, Bigfoot moves the farm to the newest `main`, builds one set of bko*
programs, tests it, and builds and tests the rescue images from it. NightOtter
then tests that one version on every guest in the seven nights that follow.
The reasons are in [nightly-rotation.md](design/nightly-rotation.md), section 9.

It is a Claude session, not a plain script: a round can need judgement. It runs
by day, so that it ends before NightOtter starts at 22:00.

## Rules

- CLAUDE.md stands, above all "Two controllers" and "Farm etiquette".
- Nothing goes public without the user's yes, each time.
- One version for the whole round. What reaches `main` after step 2 waits a week.
- A failed step stops the steps after it. The farm keeps last week's programs and
  images. Nothing is fixed without the user.
- No `--force`, no memory overcommit, no lifted hold, no new guest.

## Is a round needed?

Skip a part when nothing it depends on has changed:

| Changed since the last round | Build |
|---|---|
| The forks (`origin/backotter` of rustic_core, rustic, restic) | A new bin round |
| `holt/`, or another bko* program's source | That program |
| Any program in the images, `stick/`, or the images' systems are close to 14 days old | The images |
| Only test scripts or documents | Nothing: steps 1 to 3 only |

## Steps

1. **Claim.** `farm-claim take --owner linux-og --purpose "weekly round"`.
   Refresh it while the round lives. If it is held, try again each hour until
   13:00, then skip the week and report. Run `testvm/ottergrind/preflight`.
2. **Fix the version.** In the primary checkout, on Bigfoot's `og1/` branch and
   with a clean tree, merge `origin/main` (clean merges only) and push. Merge that
   branch into `main` in a separate worktree, as "Merging on Bigfoot" says, and
   push. NightOtter refuses hosts whose commit is not part of `origin/main`.
   Run `t2 self-test` first: it must pass.
3. **Sync.** `testvm/sync-hosts.sh` from the primary checkout, naming the six
   farm hosts. Check that all six name the same commit.
4. **Build.** If the forks changed: fast-forward the clones, then
   `stick/build-round.sh ROUND`, then `--dist-only` to every host t2 will use.
   Build the bko* programs that changed, at the commit of step 2.
5. **Test the set**, from the clean worktree `~/backotter-work/loop-wt` at that
   commit: GateTest2 ROUND, then SticTest2 ROUND (due cells), then HoltTest2 on
   a small mixed set of guests. A `fail` stops here. New log lines do not.
6. **Promote.** `promote-bins.sh`, `img-refresh-holt.sh` and
   `img-refresh-rescue.sh`, all at the same commit.
7. **Images.** `stick/img-round.sh plan`, then `run`. The rounds of 2026-12-31
   took 28 and 52 minutes.
8. **Test the images.** ImgTest2All. It took about 35 minutes on 2027-01-01.
   The seven `+rescue` tests can run now too: they need a bko-rescue of exactly
   this commit.
9. **Release the claim**, by 21:30 at the latest.
10. **Report**, at most 30 lines: the version, what was built and tested, what
    failed, and one question: publish these images, yes or no?

If the user says yes, `stick/img-publish.sh --dry-run SET`, then without
`--dry-run`. Advise waiting until NightOtter's seven nights with these programs
are done, unless a fix is urgent.

## Open

- Which guests the small HoltTest2 set of step 5 holds.
- How long a whole round takes. It is not measured.
- Whether it may run by itself, after the first one.
