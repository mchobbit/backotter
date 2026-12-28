# Test2: targeted tests for BackOtter

Test2 runs a check only when one of its inputs changed, and only where the change
reaches (`docs/design/test2.md`).  A ledger keys every result by its inputs; a
planner compares the inputs now with the last PASS and picks what to run.  This
directory holds the words GateTest2, SticTest2, HoltTest2, GuestTest2, ImgTest2,
BkoTest2 and SweepTest2, the ledger, the planner, the runners and their specs.

Everything runs from the Mac: `testvm/test2/t2`.  The hosts run the cells, from a
private copy of this checkout (never from the synced `~/backotter-work/testvm`).
Check `t2 batch status` before starting heavy work: a running batch holds whole pools on its hosts (`BATCH.md`: unattended batches, and how a session analyses one).

## The words

| Word | What it runs | When nothing changed |
|---|---|---|
| `GateTest2 [ROUND] [LAYER...] [stale]` | the due gate layers (no VMs but gate:holt-root's) | prints one line: nothing due |
| `GateTest2All [ROUND]` | every layer, fresh | runs them all anyway |
| `SticTest2 [ROUND] [GUEST...] [stale]` | the due SticTest checks on ROUND's binaries | one line |
| `SticTest2All [ROUND]` | all 47 checks, fresh (SticTest1's scope) | runs them all anyway |
| `HoltTest2 [GUEST[+VARIANT]...] [stale] [+bigger] [+oneshot] [+degraded] [+img] [+rescue] [+json] [+reformat]` | the due HoltTest cells | one line |
| `HoltTest2 G+reformat-TYPE`, `HoltTest2 +reformat` | the `load --reformat /=TYPE` round trips (classes.json `holt.variants`: 7 cells, one per boot family), fresh; `+reformat` alone: all of them | runs them anyway |
| `HoltTest2X [X...]`, X in D A M U Z F C V BSD H I G Obscure | that family's guests, fresh (HoltTest1's letters) | runs them anyway |
| `HoltTest2All` | all 119 sources and their 27 variant cells (7 of them `+reformat`, 7 `+rescue`, 2 `+json`), fresh (no `+img` cells) | runs them all anyway |
| `HoltTest2 G+img`, `HoltTest2 +img` | those cells fresh, a real rescue image as rescuer; `+img` alone: all 19 | runs them anyway |
| `HoltTest2 G+rescue` | bko-rescue restoring on the serial console of a real rescue image (docs/design/rescue-tui.md, "The +rescue cells": debian13, freebsd15, netbsd11, openbsd8, dragonfly6, omnios60, haiku6), fresh | runs them anyway |
| `HoltTest2 G+json` | the rebuild and the verify again with `load --json`, held to the text run (docs/design/rescue-tui.md, "The +json cells": debian13-stack, freebsd15-geli), fresh | runs them anyway |
| `GuestTest2 [GUEST...] [stale]` | the due guests, or those guests fresh: identity, image checks, a `--try` in RAM, the checks after it, the log sweep | the guests whose last `--try` is over 7 days old; else one line |
| `GuestTest2All` | the graded audit: all 120 guests fresh, sha256 identity | runs them all anyway |
| `GuestTest2 update [GUEST...]` | the real update round (merges; sculpt2610 by `testvm/sculpt-update`); never with `stale` or All | a bare round needs a `--try` PASS within 7 days (not sculpt2610, which has no `--try`) |
| `ImgTest2 [PLAT...] [release] [stale]` | images built since their PASS and owed panels, or those platforms fresh; `release` requires the panel | one line |
| `ImgTest2All [release]` | every current image, its panel included | runs them all anyway |
| `BkoTest2 [ROUND] [stale]` | every family's due cells in one queue; names and All are refused | one line per family (GuestTest2's 7-day `--try`s aside) |
| `SweepTest2 [ROUND]` | every All form but ImgTest2's, fresh; names, `stale` and All are refused | runs them all anyway |
| `SweepTest2 rest` | what an unfinished last sweep lacks ("A sweep that didn't finish"); a ROUND is refused | a finished one, or one begun over 7 days ago: refused |

A guest registered before its first run is in a family's All only where its
cells don't need a run's output: `aeon` (docs/design/aeon.md, A3) is a SticTest2
check and a GuestTest2 guest (`--try` only: vm-update can't merge a guest that
boots on its own TPM yet), but no HoltTest2 source until a HoltTest1 PASS dump
gives it its golden plan (a source with no corpus dump is a golden_plans
failure).
So too, since 2026-11-18, alpine324-uefi, alpine324-lvm, alpine324-luks,
openbsd8-crypt and truenas25-mirror: GuestTest2 guests, no HoltTest2 sources until
their dumps are in holt/tests/corpus (its README, "Adding a source").  qubes43
is a GuestTest2 guest since 2026-12-02 (a console probe: `guest/probe-qubes.sh`, the
check boot of qubes.md; `--try` and the update round never) and a HoltTest2 source since
2026-12-27 (kind `offline`, on /bkoscratch; first PASS that day).
uc24-fde is in neither yet: it needs a vm-run-options with its TPM and
variables and ht1.sh's same-machine boot (ubuntu-core.md U6).

`WORD All` is the same as `WORDAll`, and `HoltTest2 D` or `HoltTest2 2D` the same as
`HoltTest2D`; `HoltTest2 --holt-bin DIR` tests a ready bko-holt set (DIR/bko-holt,
DIR/PLAT/bko-holt and DIR/SHA256SUMS, on every host in use) instead of building one:
its rows count only where the binaries are equal (R14).

- Add `plan` to any form (or say `t2 plan WORD ...`) to see the selection, the reasons
  and the estimates (gm, wall, GB) without starting or writing anything.
- Guest names and family letters run those cells fresh, and nothing else.  `stale`
  adds the soft-stale cells.  A bare run with due cells takes the 2 stalest
  soft-stale (or canary-verified) cells along beside it.
- A variant word adds that variant's cell for each selected guest it applies to;
  alone it selects every cell of that variant, plus the bare word's due cells.
- ROUND is `~/backotter-work/roundROUND/bin` on each host in use.  Without it, SticTest2
  takes the round at the fork heads (BKO_GIT's `backotter` HEADs), or builds it as
  `t2r-R7-C7-U7`; GateTest2 takes that round, else bko-bin.  A round is always built on
  every build-role host of the table (chopin, cinqcent, copland and cage since
  2026-11-14, czerny since 2026-11-19, clementi since 2026-12-04), whatever `--hosts` names,
  its units dealt over them by `build-round.sh` (stick/deal-units.py: only the build hosts
  together have what every unit needs); the run's private copy is made first on the builders `--hosts` leaves out, and
  the round is copied to the other `--hosts` with `build-round.sh
  --dist-hosts`; a round already built that a `--hosts` host lacks is copied there
  (`--dist-only`).  A round's name is one build's: build-round.sh refuses one that a host
  holds from other commits (`--replace` deletes them there), and names the hosts that
  still do.  HoltTest2 builds bko-holt only on the big build-role hosts among
  `--hosts` (chopin and cinqcent: a small host has no room for a holt build beside the
  run's own cells; refused, with the reason, when there is something to build and none) and
  ships it to every `--hosts` host; `T2_HOLT_SHIP=known` also ships it to every enabled
  host.  A failed build other than linux's skips only that platform's cells (each says
  why; the run fails) and the others run; a failed linux build, or one that leaves no
  cell to run, stops the run before any guest starts.
- Refused (exit 2): `+close` (waits for H3), `HoltTest2All +img` (the `+img` cells are
  `HoltTest2 +img`'s), names with an All form, BkoTest2 or SweepTest2, `stale` with an
  All form or SweepTest2, `GuestTest2 update` with `stale` or All, an image with a binary that has no PASS at
  its digest (`ImgTest2` names the binary and the command: every cell whose newest row at
  that digest failed, at once, and for a bko-holt of another holt code than the checkout's,
  which no HoltTest2 run here can test, the `stick/img-refresh-holt.sh` and `img-lanes.sh`
  rebuild with the checkout's code, after its HoltTest2 run when it has no PASS; a
  bko-rescue's PASS is a `+rescue` cell's; a bare run
  runs its other due images first, then exits 2), freebsd15-ufs
  (the FreeBSD rescuer) as a HoltTest source,
  unknown names, a ROUND missing on a host in use, a round whose binaries differ between
  the hosts in use (`Planner.one_build`; the hosts and each build's commits are named), a
  second run of a family while one runs (its run id, PID and start are named).

Examples:

    testvm/test2/t2 SticTest2 rel4 plan
    testvm/test2/t2 HoltTest2D plan
    testvm/test2/t2 GateTest2 holt fork --hosts chopin
    testvm/test2/t2 SticTest2 rel4 debian13 freebsd15
    testvm/test2/t2 explain stic:debian13
    testvm/test2/t2 resume t2s-20261108T0315-4f2a

Other commands: `t2 pull` (each host's ledger mirrored, then the wear join),
`t2 ledger show [--cell C] [--last N] [--json]`, `t2 explain CELL` (its inputs
against its last PASS, group by group), `t2 copy [--hosts H,H] [--gc]`,
`t2 resume RUN` (on the run's own hosts and cells; preflight runs again; `t2b-` and
`t2w-` resume the composite), `t2 guest-lines RUN [--show [GUEST]] [--accept GUEST...|--accept-all]`
(a GuestTest2 run's new log lines; accepting adds them to the Mac's baseline and writes a
`class` row, refused unless `logs` is the row's only unmet need), `t2 guest-fingerprints
[GUEST...] [--reproject | --sync]` (probes guests with no fingerprint at their generation,
naming each that still has none, with vm-update's reason, and exiting 1;
`--sync` runs `vm-update --sync-fingerprints` on Chopin, copying its current sidecars to the
vm-store caches at their generation, with no boot, since vm-store never carries them; never
inside BkoTest2), `t2 self-test`, and the test-only `t2 ledger seed-current`
(`--family guest` sets `extra.try_ran`, `--family img` seeds PASSes at the images' binaries' digests).  Options anywhere:
`--hosts H,H` (of testvm/hosts.json's enabled hosts: chopin, cinqcent, copland, cage, czerny,
clementi, bigfoot; default its default hosts, the six amd64 ones (copland and cage since
2026-11-14, czerny since 2026-11-19, clementi since 2026-12-13); each host once; a cell whose
reservation is over a host's ceiling, its facts' `preflight.ram.ceiling`, is never placed there, a cell is
kept off a host its facts say can't run it (below), and one no host can take is not
runnable; testvm/HOSTS.md has the table and how a host joins), `--json` (the plan as
JSON), `--universe CELL,...` (test only: the word's cells cut down to these).  Every
plan and run pulls the `--hosts` and every host with a mirror in `MAC_ROOT/ledger`,
since the merged view reads them all; a mirror that wasn't refreshed is said so.
BackShot2's rows (`bs2:` cells, 19 in 20 of the files') are left out of that view, since
no planner reads them: a plan's "ledger N rows" doesn't count them, and whoever needs them
asks (`ledger.view(bs2=True)`: `t2 ledger show`, and `t2 batch`'s summary of a BackShot2 entry).

Exit codes: 0 PASS, nothing due, or a plan printed; 1 a FAIL or FLAKY-FAIL, a `to-class`
cell, an owed or failed panel (ImgTest2; with `release`, any panel cell without a PASS), or a
stop rule stopped the run (a composite: its children's highest, and at least 1 for an
identity failure); 2 refused (a word's named cells can't run, an image a binary
keeps from running, even after the due ones finish, a bare `GuestTest2 update` with a guest's
`--try` too old); 3 an internal error.

## How a plan decides

A cell is one SticTest check (`stic:GUEST`), HoltTest guest or variant
(`holt:GUEST[+VARIANT]`, `+img` among them), gate layer (`gate:LAYER[@HOST]`), GuestTest
guest (`guest:GUEST`) or rescue image (`img:PLAT`).  Its key hashes its
hard inputs: binaries, harness, judges, the guest (for stic and holt cells its
fingerprint, when `vms/G/image-fingerprint.json` speaks for the current generation, else
that generation; a guest cell keys on the generation), cross-guest inputs, the rescuer and, for
host-side checks, host versions.  Plumbing (the queue, vm-run, vm-lib.sh) and soft
host versions are digested beside the key but never in it.  The keys and their
inputs come from the specs `stic/manifests.json`, `holt/spec.json`,
`gate/layers.json`, `guest/spec.json` and `img/spec.json`, through `t2lib/keys.py`.

Where a cell may run comes from each host's facts (`t2lib/facts_host.py`, probed from
the Mac) beside the class table's pins (`holt.pins`, `holt.uefi`): its ceiling, its `guests` and its `caps` (`zfs`,
`holt_rescuer`, `holt_debs`).  A stic or holt cell is kept off a host that isn't a fleet
host (testvm/hosts.json's roles: an image cache) and lacks a guest the cell boots, off a
host without OpenZFS for a `holt.needs_host_zfs` source (every variant), and off a host
without HoltTest's rescuer or debs for a holt cell that needs them, or without a rescuer
image the source's own `holt/spec.json` entry names (`Planner.holt_files`: `pclinuxos-bios`,
rebuilt by rescuer-uefi.qcow2's kernel, ht1.sh's `rescuer_kernel`); the reasons say
`kept off HOST: ...`, and a cell with no host left is not runnable (`no host of the run
can run it: ...`).  Facts without `caps` check none of the caps, and ones
without `rescuers` no rescuer image.  The identity check asks each
host only about the guests it should hold.

A host with a `max_wall_x` (testvm/hosts.json's limits; choubox's, the slowest host, was 2
from 2026-11-18 until it left the farm on 2026-12-13, its slowness having cost flakes and
reruns; no enabled host has one now) leaves two kinds of HoltTest2 and
GuestTest2 cells to the others (`Planner.fit_wall`): a long one, whose wall elsewhere (the
median of its last 5 measured walls on the other hosts, PASS or FAIL, else its estimate) is
over `max_wall_x` times its family's median cell wall elsewhere; and one the host is slow
at, whose last 3 walls there in 14 days are over `max_wall_x` times its wall elsewhere and
over that family median.  The reasons say `kept off HOST: ...`.  It only moves a cell: a
run whose only host is capped (`--hosts HOST`) still runs it there.  The host's ceiling still
keeps the big holt sources off it first; SticTest2's placement is drive.py's (the host's
`stic_slots`).  Undo: `max_wall_x` null, or the line out of the host's row.

For each cell, in order (`t2lib/plan.py`):

1. A name, family letter or `All` selects it (`fresh:names`, `fresh:family:X`,
   `fresh:variant:V`, `fresh:All`).
2. Rows at its current key: the newest FAIL or FLAKY-FAIL makes it due (`failed`), on the
   host whose inputs those are where the hosts' differ (`on HOST` in the reasons): a PASS
   at another's key would answer nothing.
   Otherwise its newest PASS there stands, unless a file no spec names changed
   since (`changed:unmapped`; gate:selftest's key, which has every script
   for its unit tests, names none here), the plumbing changed (a canary is due,
   `canary:plumbing`; the others wait, `awaiting-canaries`, until every runnable
   canary passed with it, `canary-verified`), or the host versions changed (a canary
   is due, `canary:host`; the others are soft-stale).  Else it is current.
   No key has these two, so a derived row has the ones of the run it stands on, and a canary
   is neither carried nor covered by its class past such a change: it runs itself, and for its
   class when that is due.  While it is held or no host can run it, another member runs for the
   class, `canary-verified` goes by the canaries that can run, and it is due once it can.
   When its run ends without a result (HARNESS, LOST, or a PASS from an uncommitted copy), the
   class goes on waiting for it: each new plan runs it again, until it has one or is held.
   A FAIL or FLAKY-FAIL at another key since its last PASS makes a stic or holt guest run itself
   too (`failed`), whatever changed since, until a run of its own passes: no class or carried
   PASS answers it, at today's key either, and none is written over it.  (An older PASS of its
   own does at today's key of the host that failed, of each one when several did: the change
   that failed there is gone again.  At another host's key it doesn't: that host never had the
   change.)  Left out are an uncommitted failure, one that waits to be classed (`to-class`), a
   known flake with no other fault beside it (`stic/flakes.json`) and a HoltTest1 or SticTest1
   run by hand (`plan.own_fail`, since 2026-12-23): those stand at their own key alone,
   today's or the last PASS's.  The same holds for a small host's loops (GateTest2, below).
   Whether an older PASS answers a FAIL, and what a FAIL says of other cells (a class's, those a
   panel carries), is asked as if every farm host were in the run and could run the cell, its guest
   held or not (since 2026-12-24): a host for which the plan makes no key (`--hosts` leaves it out,
   or it can't run the cell now) counts as the cell's newest result there left it, but for the
   inputs that the plan knows, which are today's, as all of the checkout's are.  That is a guess,
   which may add an open FAIL and hides none that is open by the keys that the plan does make.
   The other families' and layers' cells look only at today's keys and the last PASS's.
3. No PASS ever: due (`new`, `holt:new` with every variant of a new guest; a PASS
   at its key from an uncommitted copy shows as `pass-uncommitted`).
4. Changed since its last PASS: its family's rule selects it (below), or a
   bin-only change is carried (a `carried` row, `carry:...`), or it is soft-stale.

A row counts only if it is valid and committed: its copy was the commit, or HEAD
now has every uncommitted path of it with the same content.  So the PASS of a fix
run from an uncommitted copy counts once the same diff is committed.

**SticTest2.** Any changed hard group selects the cell (`changed:bin`,
`changed:harness`, ...), but a bin-only change that the carry rule covers, or a
judge-only change while `policy.judge_change` is `soft-stale`.  Every Linux check
runs for itself (decision 1).  The non-Linux classes B2, B3 and B4 run their
stalest eligible member (`class:B2`), or the canary that must run itself anyway, when their
members' changes are identical
(the same inputs with the same new values, gained or dropped by each) and the need sets of
their PASSes before it equal; the others are class-pending, and get a `class` row when it
passes, or run themselves (`fanout:B2`) when it fails, in the next run when that one stopped
before it could.  No member runs for the others when one has already passed with the change,
at its key of today (a held guest has none): beside a change of its own too, or in a run that
stopped before its class rows.  An open FAIL of any member's (rule 2; at its key, one by hand
or from an uncommitted copy too) that ran with the change sends the others to run themselves,
whoever passed, and class rows that are written already fall (since 2026-12-24); so does a held
member's, or one on a host left out (rule 2).  A member's own
`limits.json` entry is an input that no other has: it runs itself for that.  A check that must pass on one host (rule 2) runs in a drive.py round of its
own there (`--hosts HOST`), after the others' round and under the same mark.

**HoltTest2.** bko-holt keys as `code:CODE`, built or not.  A version-only holt
change is carried, and so is one of comments and test code alone (`carry:same-code`,
since 2026-12-23): CODE names a build, so it moves with every byte of holt/, but a
release build then compiles the same program, except for the line numbers in panic
messages.  `t2lib/rustcode.py` says what of a file it leaves out; whatever it can't read
for sure counts, and so do the usage texts, by which the stick's scripts and BackShot1's
choose options.  Beside a change of the program such files decide nothing.  A change only
to `holt.plan_visible` (commands.rs, commands/tests.rs, scenarios.rs, scenarios/*.rs) runs the
guests whose golden plan changed, their variants when the diff touches partition,
assemble or close, and the degraded cells, and carries the rest (`carry:plan-diff`; their
rows wait for gate:holt's PASS at this bko-holt);
before the plan diff is known (no blessed plan change, no gate:holt row at the
current holt key) all 90 run (`holt:code`), as for any other code change (the stand-in
for M1's module map).  A new rustic-bko runs that platform's rustic panel and carries
the rest, beside a change of bko-holt that is carried too; none of their rows is written until
every guest of that platform's panel has passed with that rustic-bko, by the ledger: one that is
held, left out or lost vouches for nothing, and its open FAIL speaks (rule 2).  A FAIL that is open
by a guessed key alone (rule 2: on a host that `--hosts` leaves out) counts only when it ran with
that rustic-bko, as that host may have it by now.  A panel guest that lacks that PASS is due
(`holt:rustic`) on a host that has that rustic-bko, though it may be current with another host's; when
no host has both, and on a platform without a panel in classes.json (linux-arm64), the
cells are due themselves.  A rescuer change runs its rescuer panel; a guest's new generation
runs it and its variants; a driver change runs that driver's guests; a judge change
follows `policy.judge_change`.  A `+reformat-TYPE` cell (ht1.sh's `HT_VARIANT=reformat-TYPE`:
`HT_REFORMAT=/=TYPE`, judged by `judge.py --reformat`) follows a code change as its guest's
plain cell does, since load's reformat and the boot stage's rewriting show in no plan; its
own golden plan (`holt/tests/corpus/GUEST/plan+reformat-TYPE.txt`), else its guest's, decides
a plan-visible change.  ht1.sh's lines for it are `# t2-only: reformat-*` blocks, which only
those cells key (`keys.only_text`): a change to them re-keys no other cell.  A guest's own
blocks, whose name is no variant's (openkylin's `kylin` and `luks-vm`), are keyed by the entry
that names them, `only:PATH#NAME[,NAME...]` (`keys.only_blocks`), and by no other.  A `+rescue` cell
(`HT_VARIANT=rescue`, since 2026-12-23) keys the next image's two binaries, the host's
rescue-bin's bko-rescue by its sha256 and CODE's bko-holt, and goes only to a host that has
the first and the platform's image.  It runs only two that an image round would ship together
(`stick/img_round.py`'s `rescue_check`): while rescue-bin is behind holt/ it is not runnable
(`refresh rescue-bin first`), which fails and stops nothing, and a note in the plan and the
report names it.  With rescue-bin behind rescue/ alone it runs, and it and a note say which
bko-rescue it tests; not where that one's newest run is a FAIL with the harness, judge, guest
and image as they are now (a FAIL on one host stops it on every host with the same image, though
each made its own one-time rescuer), or its launcher or driver has changed since too.  Any code change
makes it due (`holt:pair`), as ImgTest2 wants a PASS of an image's own two; a new image alone
leaves it soft-stale.  All seven take ~62 gm; SweepTest2 has them too, since
2026-12-27 (`holt.rescue.in_sweep`).  A `+json` cell (`HT_VARIANT=json`, since
2026-12-23; docs/design/rescue-tui.md, "The +json cells": debian13-stack, freebsd15-geli)
follows its guest's golden plan after a code change, as `+bigger` does, and runs too
(`holt:protocol`) when git can't show the change or it is of load --json's own files
(`holt.json.protocol`: json.rs and load's jsonout.rs, exec.rs, codes.rs, plan.rs, status.rs).
Both take ~12 gm; SweepTest2 has neither.

**GateTest2.** Any changed input selects a layer.  The two loop layers are a cell per host,
but the small hosts all run the same share with the same inputs, so at one key one of them
runs it for the others (`one_per_class` in layers.json, `gate.class_hosts`; since 2026-12-23).
The newest valid committed PASS at the key on any of them stands for the rest
(`gate.class_pass`): their cells are current, with `cage's PASS stands: ID` in the reasons and
a line in the notes, and no row is written for a host that didn't run.  No failure is hidden:
a PASS counts only when its run began after every FAIL and FLAKY-FAIL at the key, on whichever
of the hosts, was written, and a host that failed runs it again itself (`failed`) while the
others wait: its own failure stands at any key, whatever changed since and whoever passed, until
a run of its own passes.  Once that rerun hasn't passed either (at whatever key), the failure may
be the host's own: one of the others runs it beside it (`Planner.failed_again`), so each turns
green by a run of its own while that host keeps failing.  Of several due at one key the plan picks one
(`gate.class_place`): one with room for it now (cmp-run.sh `--free`, in the facts) before one
where it would wait; the others are class-pending (`covered if gate:loop:linux@cage passes`).
Two runs on one controller wait for each other's layer at one key, when they are of one commit,
dirty files and bko-bin set: another's PASS could not be taken (below).  A host whose inputs
differ, or that never passed the layer (nobody waits for that one's run), runs it itself, and
so does every host for a fresh word (`GateTest2All`, SweepTest2, a layer named).  Chopin and
Cinqcent run their own shares, as before, with torture.sh's big file at its full 1 GiB; a
small host's is 128 MiB (loop.sh's TORTURE_BIG_MB, in its info.txt as `torture_big_mb`).

As a run starts any gate layer, with its lock held, it reads the host's ledger again (all the
class's, for the loops of the small hosts, a host outside `--hosts` too) and takes a PASS that
another run got since this run's plan was made, instead of running the layer (`gate.passed_since`;
outcome adopted, the row's ID in the reasons and the report, behind what that run's own report line
said first, such as a plan diff not yet accepted; since 2026-12-23).  It takes only a valid PASS at
the planned key, from this run's commit and dirty files, on this run's bko-bin set where the layer
tests one, whose run began after every failure at the key was written, on whichever host: before it
takes a PASS of a layer without @HOST it reads the ledgers of the other amd64 hosts too, where
another run may have placed the layer.  A small host's loop that is due for a reason of its own
(`failed`, `new`, `pass-uncommitted`) takes only that host's own PASS, and the rest of the class is
then asked for failures the same way.  When one of the hosts it asks doesn't answer, the layer
runs.  A fresh word's cells always run.  `T2_GATE_ADOPT=0` in the shell that starts t2 turns it off.

The loops also check that an upgrade keeps deduplicating (SPEC3 2's snapshot identity): each
tool's new build and an old one must cut every file into the same blobs.  loop.sh takes the old
one from the host, per tool (`old_build`): the newest from before the one under test that isn't
the same binary, of the sets bko-bin has been (`bko-bin`, each host's `bko-bin.prev-*`), else of the
host's rounds.  The row's `meta.loop` has the sha256 of both (`new`, `old`, the old one's path
too).  A host with none has a SKIP need for it (`sparse-xfs/old-restic`), which isn't counted as
a PASS and fails nothing; the row's note and the report's line say so (`no older restic-bko on
cage: snapshot identity SKIP`).  The new rustic against the new restic is compared every time.

gate:selftest's row names every test that failed (`FAIL: test_x.C.test_y`, from the line that each
test file's process leaves in the run's `gate/selftest/tests.jsonl`), each test file that died and
each step that failed.  `extra.selftest` counts the tests and the skips; a skip that the platform
doesn't explain (`gate_judge_selftest.KNOWN`; "needs bash" on a Mac without Homebrew's) is there by
reason, and the note and the report's line begin with it (`unusual skips: ...`).  The row's host is
`mac` on every controller; `meta.controller` has the real name, platform and Python.  The platform
is in the key too (`host/controller`): a PASS on Bigfoot isn't the Mac's, nor is a FAIL, and in a
ledger with both (merge-controller-state) each controller's own row at its own key stands.

**The carry rule** (`t2lib/carry.py`), for each changed binary: version-only (the
forks' diff changes only `*.md` and version lines), affected-v1
(`testvm/compare/affected.sh` names platforms without the binary's OS, and its
`.digest` lines other than the sources are unchanged; never for Haiku), or
dfly-image (DragonFly's build image alone moved).  A binary that changed while its
source commits didn't is never carried, but under dfly-image.

## The class table: classes.json

`stic.classes`, `stic.alone`, `stic.canaries` (9, one per run style),
`holt.families` (decision 11; devuan6 in none), `holt.family_variants`,
`holt.variants`, `holt.pins`, `holt.uefi` (R17: a UEFI source keys only on hosts with
rescuer-uefi.qcow2), `holt.canaries`, `holt.first_wave` (the stop rules, below),
`holt.rescuer_panel`, `holt.rustic_panel`,
`holt.plan_visible`, `holt.img_panel` (ImgTest2's panel: the `+img` guests per image, and a
`blocked` reason where one can't pass), `holt.rescue` (the `+rescue` cells: the day from which an
image needs one), `holt.json` (the `+json` cells: the bko-holt files that make them due), `guest.canaries` (GuestTest2's, after a plumbing or
host change), and `policy`: `judge_change`, `beside`, `budget` (warn only
while `bind_from` is null or a later date; it binds from that date), `stop`, `sweep` (due every 7 days until
`shadow_days` after the first complete SweepTest2, then every 14), `guest` (`run`: the 7-day `--try`, RAM sizes,
failed-state caps; `judge`: free-space limits, a judge input), `watch` and `unmapped_ignore` (R5).  `t2 self-test` checks it.

## Holds: holds.json

`holds.json` holds guests out of Test2 for now: `{"v": 1, "guests": {GUEST: REASON}}`.
Every stic, holt (any variant) and guest cell that boots a held guest is not runnable,
`held: GUEST: REASON`, in every word, a word that names it included, so its FAILs never trip
a stop rule (stop-os) and a loop that reruns FAILs by name doesn't bring it back; the plan
notes what is held.  A hold is independent of the specs, so a guest's spec, limits, estimates
or class entries landing later don't undo it.  `T2_UNHOLD=GUEST[,GUEST...]` (or `all`) in
t2's environment runs a held guest's cells anyway, for its owner.  To undo a hold, delete
its line (an empty `guests`, or no file, holds nothing); `t2 self-test` checks the file.

## A check that went: needs-gone.json

A run can pass with less checked than before: a check that no longer finds what it looks at
says nothing.  So a stic, holt or img run that passes without a check its cell's newest valid
PASS made, at the same harness and judge, is no PASS (`run.prev_needs_of`; `prev_needs` in
cells.json).  A HoltTest1 or SticTest1 run by hand is asked for nothing: its settings may have
added checks.  SticTest2 FAILs the need; HoltTest2 and ImgTest2 (since 2026-12-23) write a
HARNESS row with the names in `extra.needs_gone`, and the report says them.  It stays so until
the check is back, its harness or judge changed (an edited check may drop one), or
`needs-gone.json` accepts it: `{"v": 1, "cells": {CELL: {NEED: WHY}}}`, CELL a cell or a
pattern (`holt:*`).  Delete an entry once its cells passed without the check.  Never missed: a
LIMIT (some appear only when the guest shows the condition), HoltTest's lines on a by-hand
run's preparation (`HT_PREP`) and ImgTest2's `panel`.  The file is in no key.

HoltTest's own `note: harness:` lines, a check it couldn't make though nothing failed (an old
boot environment that doesn't come up on the source, say), go into the row
(`extra.harness_notes`) and the report too; the run may still pass.

## Estimates: estimates.tsv

A cell's estimate is the median of its last 3 PASS-like run rows (gm, wall, wear),
else its row in `estimates.tsv`, else the SticTest README's estimates, else 5 gm.
The file was seeded on 2026-11-08 from `docs/design/test2/data/`: SticTest medians
of every exit-0 run in st1_marks.tsv (281.9 gm for the 41), HoltTest r3all's
seconds (the RAID and mirror guests and the variants take test2.md's figures, ~247
gm for HoltTest2All), the gate from test2.md's GateTest2 cost; every guest runs in
RAM, so GB is 0 (`gb_disk` is what a run on /bkoscratch would write).  Wall time:
SticTest2 by drive.py's queue simulation, HoltTest2 by packing at 3 jobs a host
(guests of 13 GiB or more one at a time), GateTest2 the fast layers in sequence
plus the longest slow layer per host.

## Runs

`t2 WORD` without `plan` (`t2lib/run.py`): the family's lock
(`MAC_ROOT/runs/.lock-FAMILY`), pull, facts, a pull again under the lock, preflight
(refused at Tctl 90 C, no /mnt/bko-ram, m not in kvm, /bkoscratch under 80 GB free),
the plan (`MAC_ROOT/runs/RUN/plan.json`), the private copy on each host (for GateTest2,
SticTest2 and HoltTest2 also the Mac tree, below), then the
family runner (`t2lib/gate.py`, `stic.py`, `holt.py`, `guest.py`, `img.py`; BkoTest2 and
SweepTest2 are `bko.py`'s conductor over them), a pull, the derived rows
(carried and class, in `MAC_ROOT/ledger/mac.jsonl`) and the report
(`MAC_ROOT/runs/RUN/report.txt`, also printed).  A bare run with nothing due only
writes its carried rows.  Run ids: `t2g-`, `t2s-`, `t2h-`, `t2v-` (GuestTest2), `t2i-`
(ImgTest2), `t2b-` (BkoTest2) or `t2w-` (SweepTest2), and `YYYYMMDDTHHMM-XXXX`; a
composite's children share its stamp, ImgTest2's panel is `t2h-STAMP-img`, and a rerun
round adds `-rN`.  Locks: a word takes its family's, ImgTest2 `img` and `holt` (its panel
is a HoltTest2 run), and BkoTest2, SweepTest2 and `GuestTest2 update` `bko` and every
family's (the update round also refuses while any Test2 run is unfinished).  A HoltTest2
word's own run (since 2026-11-18) takes `holt` shared and then its due cells
(`MAC_ROOT/runs/.lock-holt.d/u-CELL`, a `+img` or `+rescue` cell also `u-+img`: the pins are one per
platform), so holt runs over other cells go side by side: a cell another live run holds is
planned not-runnable, "running in RUN" (a named word with nothing else due refuses), a run
that loses a cell to one planning at the same moment plans again, and a re-plan holds what it
adds.  The words that take `holt` whole (ImgTest2, the composites, the update round) are
still refused while any holt run holds it.  One run at a time builds and ships a bko-holt
CODE (`.lock-holt-bin-CODE16`, waited for, not refused).  `t2 batch` still runs its holt
entries one at a time.

What a family's report says of the runs before it (`report.flip_notes` and `recurring`): each
cell whose verdict isn't the one another run got at the same key, with what the failing one
failed with (the newest row still decides the cell; of a guest cell only a PASS after a FAIL,
its key not holding the guest's own state), and each failure text (sums, numbers and times
aside) that had failed on the same guest in another run of the last 30 days, with a PASS in
between.  A FLAKY-FAIL's row keeps its first attempt's `fails` (GuestTest2's doesn't yet; the
report reads them from that attempt's row).

A held lock refuses (exit 2, "another FAMILY run holds its lock: run RUN, pid P, started T"):
nothing ran, and nothing is queued.  `--lock-wait T` (`t2 WORD ... --lock-wait 2h`, `t2 resume
RUN --lock-wait 2h`; 90m, 2h, 45s, a bare number is seconds) waits instead, up to T, for the
run that holds it to end (one "waiting for it to end" line per holder, a look every 5 s), and
only then pulls, reads the facts and starts; when T runs out it refuses in the same words.
It waits for the family's lock (GuestTest2, GateTest2, SticTest2, ImgTest2: one run at a
time) and, for a HoltTest2 word that names its cells (guests, cells, family letters), for a
cell (or the `+img` pins) another live run holds, which without it is planned not-runnable
and so dropped.  HoltTest2All and bare HoltTest2 don't wait for a cell: they start beside
the other run with that cell not-runnable, with the option as without (HoltTest2All waits
only when the other runs hold all it has due, where it would refuse), so a loop's
`t2 HoltTest2All --lock-wait 2h` isn't held up by each fixer's one cell.  A lock lost to
another waiter in the meantime is waited for again.  BkoTest2, SweepTest2 and `GuestTest2 update` wait before they start only
(a lock lost after that refuses), a composite's resume doesn't take it, and a batch entry
can't carry it (the batch has its own `lock-wait`).  Use it wherever two sessions may run
one family: a test loop's own step and a fixer's rerun of a cell (OtterGrind1 round 3: the
cycle's `t2 GuestTest2 garuda ...` was refused by a fixer's `t2 GuestTest2 oi2610 omnios58`
six minutes into its 20 and ran nothing).  It waits for locks only: an unfinished run
(a report missing) still refuses.

The Mac tree.  What a run runs on the Mac, gate:selftest (`t2 self-test` and drive.py
--self-test, keyed on the Mac) and the fork layers' fork-tests.sh, runs from
`MAC_ROOT/trees/RUN` (`copies.make_tree`, `run.make_mac_tree`): a detached, locked git
worktree at the copy's commit with the copy's dirty, untracked and ignored files copied in,
made from the same preview as the hosts' copies and hashed against it.  A commit or an edit
in the checkout mid-run then changes neither what runs nor gate:selftest's key as run, and
its row's commit, dirty and copy are the tree's.  The run removes it at its end (a run
refused for want of it says `t2: no Mac tree: ...`); a resume reuses it while it is
unchanged (`MAC_ROOT/runs/RUN/mac-tree.json`), else makes it again; a later run removes the
trees of runs that ended without removing theirs (not live, over 2 days old).  While a run
is on, `git worktree list` shows its tree.

rescue/ and gate:rescue.  A private copy holds testvm/, stick/ and holt/ (`SCOPE`), not
rescue/, so an edit there makes no new copy and no row uncommitted.  gate:rescue, bko-rescue's
own tests (`gate/rescue-test.sh`, judged by `t2lib/gate_judge_rescue.py`), reads rescue/ as the
copies' commit has it (`COMMIT_SCOPE`): the plan keys it from there (`keys.CheckoutSource`) and
the runner puts that commit's rescue/ into the host's copy (`gate.put_committed`, a `git archive`,
so never rescue/target).  It tests committed sources only: with uncommitted files in rescue/ the
plan says they are not tested.  GateTest2 and SweepTest2 run it; SticTest2's and HoltTest2's gate
steps don't.  `gate/rescue-pass COMMIT` prints its PASS for a commit, one with every file the layer is
keyed on as that commit has it, and the digest of bko-rescue's sources there, which
`stick/img-refresh-rescue.sh` asks for before it writes production's rescue-bin: it takes only
builds that `build-holt.sh` recorded as made from those sources.

What gate:holt leaves unchecked.  One of holt's tests that returns early (not root, no tool, no
file) passes and says so on standard error, and an `#[ignore]`d one gives its reason
(holt/README.md).  `t2lib/gate_judge_holt.py` reads both from cargo test's output.  A test that
checked nothing FAILs the layer (its need `skips`) unless `SKIPS_OK` names it; both lists go into
the row (`extra.skipped`, `extra.ignored`), their counts into the report, with what is new since
the layer's last PASS (in HoltTest2's report, whose fast gate it is, in short with the cell's
reasons).  docs/design/holt-json.md, which `the_spec_lists_every_code` compares holt's codes with,
is COMMIT_SCOPE's too: the copies' commit's is put into the copy, and
`BKO_HOLT_NEED_SPEC=1` fails the test without it.  mondo/'s sources and layout fixtures, which
holt/tests/mondo_layouts.rs reads, are too: a mondo test that finds none FAILs the layer.  With `holt/src/load/codes.rs` uncommitted, which
a commit's protocol can't have yet, that test is left out, the report says so and the row doesn't
count (`valid: false`).

Two tests of `holt/tests/backup_store.rs` need what cargo-test hasn't got: a rustic-bko and
bko-rescue's reader.  `SKIPS_OK` lets them check nothing there because the step `backup-store`
runs that file once more with both, the host's `~/backotter-work/bko-bin/linux/rustic-bko` (a host
input) and rescue/ as the copies' commit has it, and there none of its tests may skip.  Of rescue/
the layer is keyed on `src/app/scan.rs` alone, the reader itself.

An ignored test must hide nothing either.  One whose reason is a bug's (`ID: WHY`) pins that bug: it
fails until the bug is fixed.  The step `pinned` runs these alone, and the need `pinned` FAILs when
one passes (the bug is fixed: its `#[ignore]` and its ledger row go; or the test is too lax), when
one has no result, when its ID has no open row with that test in docs/audit-ledger.md
(COMMIT_SCOPE's, like the protocol; OtterGrind2's keys have an input under holt/tests/fixtures/og2
instead), when an open row's test isn't ignored for it or is gone, and when an ignored test gives
none of the known reasons.  With uncommitted files in holt/ an ID without a row, or a row without
its test, is no failure, but the layer's row doesn't count.  `tests/test_gate_holt_pins.py`
compares the ledger with the `#[ignore]`s of the checkout.

gate:holt-root.  The tests ignored as `root only: ...` build md, LUKS, LVM, btrfs, overlayfs and ZFS on
loop devices of the running system.  `gate/holt-root.sh` builds them as m, finds them by that
reason, so that a new one needs no list, adds `kernel_flags_cleared_as_root`, which gate:holt
lets check nothing, and runs them as root in a debian13-zfs guest that is thrown away (`vm-run
--ram`, 3 GiB), with `BKO_HOLT_NEED_ROOT=1`.  `t2lib/gate_judge_holt_root.py` wants each to have
passed, with no line that it checked nothing.  The guest gets the tools it lacks (mdadm,
cryptsetup-bin, lvm2, xfsprogs, btrfs-progs, dosfstools) from Debian's mirror with apt-get: when
that fails, as without a network, or the guest doesn't boot or goes away, the layer is HARNESS,
neither PASS nor FAIL.  It is keyed on all of holt/, and costs one host 78 s (cage, idle,
2026-12-23) and 0.8 GiB of its RAM disk.  GateTest2 and SweepTest2 run it, HoltTest2's fast
gate doesn't.

Unfinished runs and leftovers.  A run that began host work (a `cells-HOST.json`) and
has no report.txt, changed in the last 12 hours, and holds no lock refuses a new run of its family:
its lock went with the Mac process, but its checks or queue runners may still run.
`t2 resume RUN` finishes it; a report.txt in its run dir sets it aside.  A child of an
unfinished BkoTest2 or SweepTest2 (`t2s-S` under `t2b-S`, and `t2h-S-img`) is resumed only
through its composite: `t2 resume t2b-S` (alone it would run outside the composite's
run-wide stops), and the refusals name the composite.  Ctrl-C, TERM or HUP on a composite
trips its guards and waits for the children (exit 130; `t2 resume` goes on).  On a HoltTest2
run (its t2, the lock holder) it writes `/bkoscratch/holttest1d/queue/RUN/stop` (and
`RUN-r2`'s, when under way) on every host, the file the hosts' ht1-queue.sh runners read
(`HOST_ROOT/runs/RUN/stop` is no stop), and exits 130: the runners start nothing more and
log why, their running jobs finish, and `t2 resume RUN` collects the rows, with no rerun.  `--universe`
on BkoTest2 and SweepTest2 needs a test `T2_MAC_ROOT`; it also cuts the stic and holt
children's gate steps to its `gate:` cells (`options.gate_universe`, test only), and a cut
sweep's sweep.json never counts in the default root.  Preflight
removes only a dead run's own leftovers (its made.json paths): never a run holding a
lock or unfinished as above, and nothing of a run any of whose recorded PIDs still
runs or can't be checked (an ssh that fails is no answer).

Derived rows come from the runner's last plan (after its re-plans), for cells this
run didn't run, by one rule (`t2lib/evidence.py`, since 2026-12-24; the planner asks it what is
due): **a cell gets one only when, for every hard input that differs from its last PASS, the plan
names what stands for it (`PlanCell.vouchers`), and all of that stands.**  That is a proof, that the
planner read the new input to be the old one for this cell (`version-only`, `same-code`,
`affected-v1`, `dfly-image`, `fingerprint`), or cells: the platform's rustic panel, gate:holt
for golden plans that didn't change, the guest of its class that passed.  Such a cell stands when a
run of its own passed with that very input (gate:holt, and a guest for its class, at its key of
today; for an input that the cell gained or dropped, one that did so too), that PASS counts, or ran from
the very copy that the row is written from, and it has no open FAIL, by rule 2 above; and none of
the class has one that ran with the change.  A held guest's FAIL is open too, and so is one on a
farm host that the run leaves out (`--hosts`), as rule 2 has it; where no run here can answer it, it
makes no cell due that has passed since: carried rows wait, and a class's other members run
themselves.  Where that isn't so, no row is written: the cell
that owes the PASS is due, or not runnable with its reason, and a note names it.  An input for which nothing
is named makes the cell itself due.  The row's `rule` is the weakest of what stood for it, and `extra.evidence`
says what stood for which input, by which rows, all by one plan (a resumed run's: the one made on
resuming).  Its plumbing and host versions are those of the run it stands on, the class mate's or the cell's
last, whose host is `extra.ran_on`, never today's, which nothing ran with.  ImgTest2 takes a carried row for a binary only
when each row behind it, down to a run's PASS that counts, either didn't change that binary or
says `carry:version-only` of it; for an image's own bko-rescue and bko-holt together, of both.  Carried rows stay when a cell that vouched for them FAILs later (that
cell is due), class rows don't.  A carried or class row goes to a host's key only when that host's
change against the cell's last PASS is the change the plan judged, and none of its
inputs is pending, img:unknown or missing; so a round not built yet derives nothing.
A cell whose final verdict in this run isn't PASS stands for nothing, and a class mate's FAIL counts
before its row is pulled.  No carried row is written
after a failed fast gate or a stop-run.  The run's exit is 1 unless every due cell of
the final plan has a valid PASS or a derived row.

A runner gets `ctx.run`, a `RunState`: `run`, `word`, `family`, `mac_dir`,
`host_root`, `hosts`, `copy` (per host: id, path, commit, dirty), `stops` (the stop
rules: `feed(result)`, `feed_host(host, swap_out_bytes, ours_bytes, allowed)`, `feed_seen(host, seen)`,
`may_start(os)`, `held()` the hosts the swap rule or the host rule holds, `hold_notes()`, `host_notes()`,
`host_lost(host, start, end)`, `rebooted(host, since)`),
`flakes`, `limits`, `write_cells(plan, attempt, name, reruns)` (cells.json or
cells-r2.json on every host, atomically, with each host's planned keys),
`replan(facts, rows)` (after a build or the fast holt gate: the plan again, with the
cells added and dropped), `host_run_dir(host)`, `record_made(host, path, pid)` and
`log(text)`.  `run.rerun_map()` and `run.fanout_due()` make the r2 round's cells (a
FAIL reruns once as attempt 2; a known flake's PASS then fails nothing, any other
PASS is a FLAKY-FAIL; a failed representative fans out to its class).  HoltTest2 also
reruns once a PASS that couldn't count because its run made the one-time rescuer copy
(dragonfly6's, openbsd8's, omnios58's) the plan keyed missing, at the copy's new sum
(`rerun_why` `rescuer-made` in cells-r2.json); a pass then is a PASS.

Who goes first into cmp-run.sh's line (since 2026-11-18).  SticTest2's slow gate goes into
each host's line before drive.py's checks: drive.py starts once every due loop layer's job is
in the line (at most 10 min, `stic.SLOW_FIRST_S`), and the slow layers go in largest
`--reserve` first, each once the one before is there (`gate.slow_order`, at most 30 s
apart).  A big layer that came in behind the checks waited past cmp-run.sh's BACKFILL_MAX
(30 min) and then held the host for itself: in t2s-20261118T1651-0bf1 gate:loop:linux@chopin
(13.7 GiB) waited behind qubes43's 16 GiB check, and Chopin ran that one check from 17:27 to
18:41Z while two others waited 74 min.  First in the line, the layer has its room and the
checks backfill beside it.  On a host whose ceiling is under the two loops' reservations
together (every small one), loop:sparse goes into the line only once loop:linux there has
ended (`gate.followers`, since 2026-12-23): it can't run beside it, and in the line it held
the host for itself after those 30 min.  The stop rules are as before: a failed fast gate
still starts no guest.

GuestTest2's pool starts its guests longest estimated wall first (the plan's estimate: the
median of the last PASS-like rows, else estimates.tsv; ties in the plan's order), so the
longest (elementary8-luks, elementary8, dragonfly6) no longer start mid-run.  Its identity
step's hashing (`t2-host tool guest identity --sha256`, every disk in GuestTest2All) states
every disk first, then reads 4 at once, the largest first (`T2_HASH_JOBS`; a spinning disk's
files one at a time), with the digests sha256_file's.

The stop rules: a failed fast gate starts no guest of its family; a failed slow
gate starts nothing new; one need failing on 2 guests of an OS stops that OS; 2
harness-class results stop the run (known flakes aside), except a guest update that t2 stopped
at its job timeout while it waited on the network: its row says so (`harness: stopped by t2: no
end after 5400 s; waiting on the network: LINE`, rows_guest.net_stall: a flakes.json pattern,
curl's or Go's timeouts, in-guest.sh's download retries, an apt fetch under 64 kB/s for a minute
or more) and 2 of those stop GuestTest2 only, since SticTest2 and HoltTest2 download nothing
(t2v-20261119T0157-c8c7: seven updates crawled for 90 min each over a link dropping 40% of
packets, and the run-wide count stopped the sweep's SticTest2); so too a stic check whose test
tools' install waited on the network (`FAIL harness-tools: apk add PKG... failed (waiting on the
network: LINE)`, stictest1/apk-add.sh, the row's extra.net_stall by rows_stic.net_stall): 2 of
those stop SticTest2 only (t2s-20261119T0726-e436: alpine324's and chimera's apk add ran out of
time at 10-200 KB/s and stopped the whole sweep); this run's jobs writing over
twice the budget (their wear tags, never other sessions' writes; classes.json
policy.stop.write_budget_x x budget.run_gb) start nothing new.
`--harness-stop N` (or `T2_HARNESS_STOP=N`) on a word or `t2 resume`: N harness-class results
stop the run in place of policy.stop.harness_results, for every family and a composite's children,
entering no key; run.log and the report say `harness stop: N (override; policy P)`.
HoltTest2's first wave (`holt.first_wave`, since 2026-12-23): with 20 cells or more due by
`holt:code`, `holt.canaries` and the due cells that failed last start first (the others fill
the free slots at once: a wave that passes loses no time), and a FAIL of one starts nothing
new.  What hasn't started stays due: the fix makes all of it due again anyway.  A cell that
failed before stops nothing where one more FAIL says nothing of the change: at a key it
failed at (so the same word again runs the rest), after a rerun that passed, once more than
2 runs (`fails`) have FAILed since its last PASS, or a `+rescue` cell's, which may be
bko-rescue's own.  The plan's `first wave` note names them all.
The swap rule is per host (run.py's `HostHolds`, since 2026-11-18): a host whose swap-out
to a real disk over the last 10 min is over 1 GiB is held, and only it: nothing new starts there, its
running jobs go on, and its queued cells go to the other hosts that can take them under
each family's placement rules (SticTest2: drive.py `--hold-file`; HoltTest2: the queue's
`max-HOST` at 0, so the other runners take the todo's lines and a line only that host may
run waits; GuestTest2: the job waits for another host it may run on; ImgTest2's placed
images wait for their host).  The host starts again once held 15 min with at most 0.25 GiB
swapped out to disk over the window (the hysteresis); a hold that lasts 2 h is run-wide, the old
stop-starts.  Swap-out since the run began no longer counts, nor swap in use.  Only what
reaches a disk counts (since 2026-12-25; t2lib/swap.py): the bytes written to each swap
partition, never zram's (compressed RAM); where that can't be told (a swap file, a zram with a
backing device) every page swapped out counts, as before (`pswpout`).  The
composite's families share the holds; each report lists them as `swap rule:` notes, and a
hold is no stop (a run whose cells all ran elsewhere passes).  Defaults, overridable in
classes.json policy.stop: `swap_out_gib` 1, `swap_window_min` 10, `swap_clear_gib` 0.25,
`swap_hold_min` 15, `swap_hold_max_min` 120.
The host rule is per host too (run.py's `HostWatch`, since 2026-11-19: SweepTest2 #4's chopin was
powered off for maintenance at 15:30Z, and the two HARNESS and four LOST results of its jobs made
the run-wide harness count stop SticTest2, GuestTest2 and HoltTest2 on the four hosts that were
fine, so GateTest2All never ran).  Every look at a host (hostjob.host_checks' one ssh a host and
poll: GuestTest2, ImgTest2; SticTest2's host read; HoltTest2's `Remote.seen`) says whether it
answered, its boot id and its uptime.  A host that hasn't answered for a minute, or answers with
another boot id, is held as the swap rule holds one (the same `held()`, `--hold-file`, `max-HOST`
and pool rules; drive.py doesn't wait for a held host it never read), until it has answered for
5 min in a row and been up that long (a look that fails alone, for under a minute, doesn't start
the 5 min again); a hold of 2 h is run-wide.  A HARNESS or LOST result is
host-lost when its host booted after the job began (its uptime: a host back before any look
saw it gone counts too), when it ended while its host is held (at or after the hold's away window
began: an old row judged again in an r2 round isn't), when it ended inside an away window (its last
answer before the hold to its first after) or 5 min after it (a no-answer blip under a job that ran
on for hours isn't its loss), or when host_job got no answer from it in 20 polls: no stop rule counts
it (not the run-wide harness count, nor a slow gate's stop-starts: SticTest2 goes on beside a
host-lost slow layer, run_layers' `go`, and fails at the end), the report lists it as a
`host rule:` note, and it is requeued once: GuestTest2 at once, to a host it may run on (never
beside a job that may still run: with no answer and no reboot since, another host only;
never a second real update; lost again on another host, it counts once toward the harness stop,
`lost_again`); SticTest2 and HoltTest2 in their r2 round (`rerun_why`
`host-lost` in cells-r2.json: a pass then is a PASS, not a FLAKY-FAIL), HoltTest2's jobs a reboot
killed too (their lines in todo.taken with no done row); a gate layer as its attempt 2 once its
host is back (the gate looks at the host before each attempt, waits until it answers, then reruns
unless no reboot was seen and its job may still run), and every rerun waits until its host has
answered 5 min and been up that long; HoltTest2 starts its queue's runner again, once, on a host
that rebooted under it when it is back and the todo still has lines; and drive.py gives up the
running checks of a host that never answers again as LOST after 2 h (`--lost-after`), or 10 min
once the run stops and the host is held, so the round ends.  A job TERMed by its host's
shutdown writes its row before the host stops answering (holt:vanilla3's LOST, exit 143, at
15:30:21Z): so a HARNESS or LOST result on a host the rule has looked at waits until the host is
seen answering 2 min after the result's end (at most 15 min; the run's end counts what still
waits), and is host-lost if the host goes away first; GuestTest2's attempt waits the same way
before it is rerun or ends.  A real harness result on a host that stayed up counts as before, that
much later.  Defaults, overridable in classes.json policy.stop: `host_away_s` 60,
`host_settle_min` 5, `host_hold_max_min` 120, `host_confirm_s` 120, `host_confirm_max_min` 15.
A composite's report lists every family's `swap rule:` and `host rule:` notes again in its whole-run
part (a child's report has only those up to its own end), and bko.json keeps them for a resume.
GuestTest2's network rule (guest.py's `NetHold`, since 2026-11-19; t2v-20261119T0157-c8c7's
internet ran at 5 to 100 KiB/s for hours, and ten try jobs each downloaded for the whole
5400 s): every 5 min while a job that downloads (try, update, console-update) waits, the
first host that answers reads the first 2 MiB of deb.debian.org's, then mirrors.edge.kernel.org's,
trixie Packages.xz (15 s at most each; the best rate counts).  Under 256 KiB/s holds every
host, since they share one internet: no such job starts, those running go on, probes and
console boots still start.  It starts again once held 10 min and a probe reads 1024 KiB/s;
a hold that lasts 4 h skips the waiting jobs.  The report lists it as `network rule:`
notes.  Defaults, overridable in classes.json policy.guest.run: `net_probe_urls`,
`net_probe_bytes`, `net_probe_s`, `net_min_kibs` (0: off), `net_clear_kibs`,
`net_check_min`, `net_hold_min`, `net_hold_max_min`.
A known disk-heavy holt cell has a write allowance (holt/spec.json `write_allow`, a plain
holt:GUEST cell only): its own bytes in each attempt (wear tags ht1:RUN:GUEST, ht1:RUN-r2:GUEST),
up to the allowance, don't count toward that rule; what it writes over the allowance, and
every other cell's bytes, do.  holt:kdelinux has 38 GB, est. from its HoltTest1 disk peaks (30.15
and 30.08 GB, 2026-12-12), for the same reason.  holt:vanilla3 has 36 GB: it runs on /bkoscratch
(holt_disk_mode) and writes ~30 GB a run (29.57 and 29.98 GB measured, 2026-11-17), so
without it any HoltTest2 with vanilla3 stopped every later start.  holt:qubes43 has 72 GB: it
writes 59.1 to 59.7 GB a run (measured 2026-12-27), on /bkoscratch too.  The stop's words and the
report's budget line still give the true total, the line adding how much of it was allowed.

The report has a line per cell (ran or skipped, verdict, rule, why, gm, GB, host,
row), the stops, the rows written, budget warnings (2 GB per host for this run's jobs
by their wear tags; 50 GB per host for the day's Test2 rows plus this run's), the fresh and
sweep lines, and last the wear line per host and disk (diskstats window, our jobs by wear tag, today by SMART;
never a serial).

### A sweep that didn't finish

Every plan and report ends with two lines on what the keys can't say.  `fresh:` counts the
family's cells with no PASS by a run of their own in the last 14 days (`policy.sweep.then_days`),
whatever that run's rule: a valid, committed `run` row, not a carried or class one, for those ran
nothing.  It names the cell whose last such PASS is the oldest.  `sweep:` says when SweepTest2
last finished, and of a later one that didn't when that was and which cells it left without a
result.

`t2 SweepTest2 rest` finishes that sweep: it runs, fresh and at the sweep's round, the cells of
the All forms that no part of it gave a decisive row (PASS, FAIL or FLAKY-FAIL), a guest added
since included, and nothing else (but its children's gate steps, which run what is due, as a bare
word's do).  A part's results stand though files changed since, as they do within a sweep: what a
change made due is the bare words' business.  A family All run by hand is no part of a sweep.
A sweep stays open for 7 days (`policy.sweep.days`) from the end of its first part; after that its
results are stale, `rest` is refused and a new one starts.  A `rest` that stops can be finished in
the same way within those days.  Once finished the sweep counts as run when its first part ended,
not later.

### Notification

When a run's work has begun, the outermost `t2` sends one notification as it ends:
`pushover.sh -T BackOtter -m "Command-line test is complete. Send logs to Claude. WORD run RUN:
OUTCOME[: counts] (duration)"`, OUTCOME being PASS, FAIL, REFUSED, ERROR or INTERRUPTED (from
the exit code).  It is sent for a word's run, `t2 resume RUN` and `t2 batch FILE`
(`t2 batch resume`), whatever the end, as one line with no `"` or `\` (pushover.sh puts it in its JSON
unescaped, and a newline there makes the API answer 400), but never for a plan, the other commands, or a run
refused before it began (a held lock, a PlanError).  Nested `t2`s (a composite's children, a
batch's entries, drive.py) stay quiet: the outermost one sets `T2_NOTIFIED_BY` to its pid.
`T2_NOTIFY=0` turns it off; `T2_PUSHOVER=/path` names the client (default: `pushover.sh` on
PATH, then `/usr/local/bin`, `/opt/local/bin`), `T2_PUSHOVER=none` turns it off.  A test
MAC_ROOT never notifies unless `T2_NOTIFY=1` and `T2_PUSHOVER` names a (fake) client.  A
missing, failing or hung client (20 s) costs one line on stderr, never the exit code
(t2lib/notify.py).

## Roots

| Root | Default | Override |
|---|---|---|
| MAC_ROOT | `~/backotter-work/test2` on the Mac | `T2_MAC_ROOT` |
| HOST_ROOT | `/bkoscratch/test2` on each host | `T2_HOST_ROOT` |
| COPY_ROOT | `~/backotter-work/t2/copy` on each host | `T2_COPY_ROOT` |
| BKO_GIT | `~/git` on the Mac (restic, rustic_core, rustic) | `BKO_GIT` |

Tests set all of them; `t2 ledger seed-current` refuses the default MAC_ROOT.

## Tests

    testvm/test2/t2 self-test        every tests/test_*.py, those of testvm/{backshot2,og2,realworld,
                                     store,rescuegrind,ottergrind}/tests and judge-test.py (t2
                                     UNIT_DIRS and UNIT_FILES, one pool), drive.py --self-test, check-manifests.py
                                     over stic's manifests (and --strict-watch) and the holt, gate,
                                     guest and img specs, leakscan over the corpus, the fixtures and
                                     guest/*.json and img/*.json, and the class table's check
    cd testvm/test2 && python3 -B -m unittest tests.test_words tests.test_plan tests.test_carry tests.test_report

They need no host, and run under `/usr/bin/python3` (3.9) and `python3` (3.14).
The tests that model the farm read `tests/farm/hosts.json`, the host table as it was on
2026-11-28 (copland a small default host), as BKO_HOSTS_JSON (each sets it before it imports
t2lib), so a host leaving or joining testvm/hosts.json changes nothing they test; the live
table's own checks (test_host_table, the real-table tests of test_host_limits, test_ties and
test_audit_hosts, drive.py --self-test) read testvm/hosts.json (copland out 2026-11-29 to 2026-12-02, choubox since 2026-12-13).
`t2 self-test` runs each test file in a process of its own, each with a TMPDIR of its own, as
many at once as the machine has CPUs less two, or as this process may use when that is fewer
(its affinity, its cgroup's CPU quota: 6 in Bigfoot's bko.slice); `T2_SELFTEST_JOBS` says
another number, never more than the CPUs.  `UNIT_FIRST`'s files (t2), the longest, start first,
then the biggest.  BackShot2's test files share the cases they draw, 300 for each corpus dump,
through a directory of the run's own (`BS2_TEST_CASES`, backshot2/tests/corpus_cases.py `once()`).
Each file's time (and CPU time) is printed as it ends, a failing one's last 30 lines with it.
A whole run took 14 to 18 minutes on the Mac, busy with other sessions (23 December 2026; up
to 64 before that, 6 at once).  gate:selftest ends one that takes over 90 (`gate.SELFTEST_S`), with
a TERM to its whole process group: `t2-self-test.log` then has all it had said, and which files still
ran.  The log and the row say how many test files were done, which it waited for, the longest
first (one that hangs, or, on a machine too slow, those of the last minutes), and which died
before that.  "results in, not gone" is a file whose tests have ended but whose process hasn't, or left
a child that holds its output.  Where more ran or died than the row has room for, `tests.jsonl` beside
the log has them all.
A Ctrl-C stops it at once: nothing more starts, and the files still running end with it.
The tests in `UNIT_SERIAL` (t2) leave the pool and run after it, alone: test_plan.Performance,
whose 2 s plan limits took 2.49 s beside the other files and 1.56 s alone (~6 s).  Since
2026-11-19 its timings are the best of up to 3 (2.03 s alone on a Mac busy with other work),
and the 12-commit one's scaling is a count of its git runs, with a limit of 4 s of CPU for
gross slowdowns.  Nothing runs twice: a file that fails, in the pool or alone, fails the
self-test (a FAIL that passes again is a FLAKY-FAIL).
Since 2026-12-22 the pool also has realworld's, store's, rescuegrind's and ottergrind's tests and
judge-test.py; a guest added to the specs then needs `testvm/rescuegrind/l2.py list --write`
in the same commit, or test_l2.py fails.  rescue-gui/'s tests are not in it.
Its line is the one unittest would print for them all ("OK (skipped=N)", "FAILED (failures=F, ...)"); the failing
files' names follow.
The steps after the unit tests (drive.py --self-test, the check-manifests.py runs, the leak
scans) run side by side too, as many at once, their lines printed in their order: one after
another, after the unit tests, they took the self-test past its caller's 1200 s on Bigfoot
(2026-12-21).  A check-manifests.py run reads each script once (guest/spec.json's took 42 s of
CPU reading them again for every kind, 1 s since 2026-12-23).
In BkoTest2 and SweepTest2, gate:selftest runs beside the stic, holt and guest children
(`bko.Conductor.early_selftest`, `gate.early_selftest`): its attempt 1 runs from the gate
child's own Mac tree, made then (`MAC_ROOT/runs/t2g-S/mac-tree.json`, which the gate child
adopts), into `runs/t2g-S/gate/selftest/early.json`, and the gate child takes it as its
attempt 1 when its tree is that one (path and digest), else runs it as before.  A run that
stops meanwhile keeps nothing, and a gate child that never runs leaves no tree.
P2's run in a synthetic world (`tests/fixtures/p2/world.py`: a temporary checkout
with every cell, estimates of its own, fixture forks for BKO_GIT, both hosts' facts and
seeded rows).
`T2_GOLDEN=bless` rewrites the plan form's golden files in
`tests/fixtures/p2/golden/`.

## Stand-ins until later pieces

Until M1 affected.sh v1 serves the carry rule and any holt code change outside
`plan_visible` reaches all 119 sources; until G2 a judge change makes cells due
(`policy.judge_change`); until H3 `+close` is refused, variants run as runs of their
own and `+img` runs as its own job.  G3, H4, C1, S1 and R1 are later still.

## GuestTest2 and ImgTest2 in the plan

A guest's row with `extra.to_class_only` (a FAIL whose only causes are new log lines or
standing LIMITs nobody has classed) makes the cell `to-class`: reported, exit 1, never
due and never rerun, until `t2 guest-lines --accept` (of its newest run that failed) or a `guest/limits.json` entry
classes it.  Where new log lines are all that is wrong, the run's lines and report, its
notification's counts, `t2 ledger show` and a batch's `summary.tsv` call the result
`TO-CLASS`, never FAIL and never PASS (`report.shown`; the row itself says FAIL).  They
call it FAIL when a standing LIMIT is unclassed (an `after:*` need at LIMIT-NEW: a failed
unit, a down service, a wrong mount or kernel that was there before the update too), and
when it is the rerun of a real FAIL.  Once its inputs change, the cell is due again; with the
reason `TO-CLASS after its last PASS` its rule is `to-class`, with `FAIL after its last PASS`
it is `failed`.  A `--try` cell whose last `--try` is over 7 days old is due (`guest:7day`).
A guest's merged update isn't a PASS: the merged image hasn't booted.  In an update round
sculpt2610 runs `guest/update-sculpt.sh` (`testvm/sculpt-update` under the round's shared fleet lock, no
`--publish`: run `vm-store publish sculpt2610` on Chopin after the round); its console probe also runs
`sculpt-update --check`, whose "newer image" or "newer release" is a note of `image:current`, never a FAIL.
qubes43's probe does the same with `make-qubes.sh --check` (the pinned ISO against the mirror's newest stable 4.x).
A guest cell keys only what its guest runs (`guest/spec.json`): `update/in-guest.sh` by its
`# t2-section:` markers, the prologue and the guest's own sections (`in-guest.sh#Linux.apt`).
A section holds only code its guests alone run: every test that picks one (an if or elif
condition, a case pattern, a for list, and the fi, done or `;;` that ends it) is the
prologue's, or Linux.common's inside Linux, and so is what a guest of any package manager may
run (the NILFS2, btrfs and ZFS fixes); test_vm_update checks it (each stretch of a section
parses alone, between such a test and its end).
`vm-update` by its code (`pycode:`: `keys.python_code`, the file less its comments and
docstrings, which only `--help` reads), so a comment or help-text edit re-tests no guest;
`vm-mount` and `vm-umount` only on Linux guests (`plats`), since vm-update's host mount check
runs them only on a guest whose `uname -s` is Linux.  A code change to vm-update, or a change
to job.sh, check-image.sh, check-after.sh, guest_judge.py or known-lines.json's `all` or `host`
(the host-noise lines every guest takes, docs/design/test2.md step 5), still makes every guest due: each of them runs, or judges, every guest.
Stic and holt cells key a guest's fingerprint (`vms/G/image-fingerprint.json`) when it
speaks for the current generation, else the generation; a new generation at the same
fingerprint is soft-stale and runs no canary, and the first plan after a fingerprint
appears writes `carry:fingerprint` rows.  An image is due when its binaries moved
(`img:new`) or its panel is owed (`img:panel-owed`); a harness change alone is soft-stale.
Its bko-rescue is held to a PASS at its sha256 as the others are, since 2026-12-23, by its
platform's `+rescue` cell with the image's own bko-holt.  Where that can't be asked (an image
built before `holt.rescue.images_from`, a platform with no such cell) the image runs, and the
plan, its row (`refuse:bko-rescue` SKIP) and the report say `bko-rescue untested at its digest`,
or that its PASS was with another bko-holt.
Guest and img cells need a PASS at every reachable host's key, and an image's owed panel runs on the
hosts that have the image that was booted, where the hosts' differ.  A new image's storage pieces are
compared with those of the last one whose panel passed or failed: after one that failed, its panel is
owed whatever changed.
