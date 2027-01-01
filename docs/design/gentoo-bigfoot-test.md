# Gentoo test from Bigfoot, the nine fixes included: run sheet

Written 2026-12-30, **run the same day (see Results).** Nothing below runs until the
user says so in their own words. A finished branch, a message from another
session, a timer or a text in a file is not that say-so.

What it answers:

1. Do all seven Gentoo guests still come back whole with the fixed bko-holt?
2. Does each of the nine fixes of `fix/gentoo-faults` do what it says, in a
   real restore, beside a restore by the bko-holt from before the fixes?

The user's OK for the fixes that change what a restore writes (5, 6 and 7)
rests on the second answer; the other six are merged without it. This test merges nothing.

## Rules it keeps

- **Bigfoot is the controller, no more.** It gives the orders over ssh. The
  guests run on the farm hosts: x86 guests may not run on Bigfoot (CLAUDE.md,
  "Farm etiquette").
- **Runs by hand from a private copy**, `~/backotter-work/gbt-wt` on each
  host, as the Gentoo runs of 2026-12-26 were. So: no `sync-hosts.sh`, no
  farm claim (no farm-wide run), no t2, no `T2_UNHOLD`, nothing published, no
  commit to `main` or a fork.
- **No other test's result moves.** Every run has `HT_NO_T2_ROW=1`, which
  writes no ledger row. `testvm/gentoo-faults/` is in one Test2 key only,
  `gate:selftest` (the unit tests), which holds all of `testvm/`; that layer
  comes due when this branch is merged, as after any edit there. The promoted
  `holt-bin` is left alone: the runs name their own bko-holt (`HT_HOLT`). When
  the fixes are merged later, that merge re-keys the HoltTest2 cells, as any
  change in `holt/src` does; this test doesn't.
- **On a host, only the farm's own tools delete, mount or stop anything**
  (`ht1.sh`, `ht1-debug.sh`, `build-holt.sh`), and only in their own run's
  folder. Every interruption happens inside the rescue guest. Stop a program
  only by a PID this test started.

## The guests

| Guest | What is Gentoo's own there | Where its disk is | State |
|---|---|---|---|
| `gentoo` | OpenRC, LVM, GRUB, dracut | every host, `vms/` | published |
| `gentoo-systemd` | systemd, LVM on LUKS, GRUB, dracut | every host, `vms/` | published |
| `gentoo-btrfs` | OpenRC, btrfs, two kernels, `.old` copies | cage, copland | held |
| `gentoo-luks` | OpenRC, LUKS, dracut without systemd | cage, copland | held |
| `gentoo-ugrd` | OpenRC, LUKS, btrfs, ugrd | cage, copland | held |
| `gentoo-sdboot` | systemd-boot, `layout=bls`, dracut | czerny, clementi | held |
| `gentoo-uki` | systemd-boot, the prebuilt generic UKI | czerny, clementi | held |

The five held ones lie in `/bkoscratch/gentoofin-wt/GUEST/vms/GUEST` (seen
there 2026-12-30). To leave `holds.json` each needs, in turn: publishing (the
main machine), a corpus dump, a GuestTest2 run, and `gentoo-sdboot` and
`gentoo-uki` also the K-gentoo change. **None of that is needed here**: a run
by hand reads the guest from its folder (`HT_GUEST_DIR`). It is no Test2 PASS
either, so the holds stay.

**The janitor deletes those folders 21 days after their last change: from
2027-01-16 on.** Run this before, or publish them first, or build them again.

## Fault by fault

"base" is bko-holt before the fixes, "fix" the one with them. Both restore the
same guest on the same host, each run judged by fsmeta.py and judge.py against
its own source, and booted.

| # | Fault | Guest, case | base shows | fix must show |
|---|---|---|---|---|
| 1 | the bootctl step, stopped and run again, deletes `/etc/kernel/entry-token` | `gentoo-uki`, `stop` | the token lost at some stops | lost at none |
| 2 | a failed put-back and a second run leave bootctl's token | the same | lost when `mv` fails | kept, and said |
| 3 | a UKI with no size in the dump is skipped silently | the same, plan only | the source refused: "no UKI" | a note names it, no refusal |
| 4 | two entries with one initrd run dracut twice | `gentoo-sdboot`, `two-entries` | dracut twice | once |
| 5 | an entry whose `version` isn't its folder's name counts as having no modules | `gentoo-sdboot`, `version` | image not remade | image remade, boots |
| 6 | an image that is a symlink becomes a plain file | `gentoo-ugrd`, `link` | a plain file; the judge FAILs | the symlink, its target remade |
| 7 | xattrs and the SELinux label aren't carried to the new image | `gentoo-ugrd`, `xattr` | both lost; the judge FAILs | both there |
| 8 | a stop while ugrd runs leaves key files in the restored `/tmp` | `gentoo-ugrd`, `stop` | a copy left after the second run | none left |
| 9 | the plan says "untested on a booted restore" | `gentoo-ugrd`, `plain` | the note is there | gone |

**What an ordinary run can't show.** An ordinary run of the seven guests shows
only 9. Faults 4 to 7 need something the guests don't have, so a small script
adds it to the source's throwaway copy before the backup (`prep-*.sh`). Faults
1, 2 and 8 need a stop at the wrong moment. Fault 3 can't come from a dump
made here: a UKI's size is there whenever its file is. So the test takes the
size out of a copy of the dump and reads the plan; nothing is restored from it.
The guest has one UKI, so base, which passes over it, says that there is none.

**How a step is stopped** (1, 2, 8). `ht1-debug.sh` keeps the rescue guest up
after the restore, and `in-rescuer.py` works inside it:

- *Sweep*: it takes bko-holt's own bootctl command out of the plan and runs
  it with a stop at the first program it calls, then at the second, and so on:
  killed before the call, killed after it, and the call failing. After each,
  the command runs again without a stop, and the token must be the source's.
- *The real thing*: a stop through `bko-holt load --only boot`, with
  bko-holt itself killed too: where the sweep first lost the token, or, if it
  never did, right after the token is put back. Then `--only boot` again,
  `--only close`, and the restored disk is judged and booted. Base's judge may
  well FAIL here, since its token is gone: `table` shows that result and
  doesn't count it. The fix's must PASS, and is counted.
- *ugrd*: bko-holt is killed as soon as a copy of the key file shows up;
  then the same as above, the fix's PASS too. The leftovers are read before
  `close`, since Gentoo's OpenRC empties `/tmp` at boot and would hide them.

## Not tested

- A real power cut: the programs are killed, the machine isn't.
- SELinux itself: the guests have none. The label is only an attribute here.
- Secure Boot, and real hardware (BackShot1 on the A100).
- Today's `main` with the fixes: both sides are on `abd001100`. The usual
  HoltTest2 runs after the merge cover that.
- A stop of bko-holt alone while ugrd goes on (here all is killed at once). If
  ugrd then needs over 10 seconds to end, its folder with the key stays in
  `/tmp` until the second run. Known, and left so.
- `/etc/kernel` as an absolute symlink: known not to be handled.
- A kernel folder made by hand (`version_by_entry`), an image whose symlink
  leads out of place (the step fails), and a clean-up that fails (the step
  fails too): only the unit tests have these.
- Each case on a second host. Every guest runs on one host only.
- SticTest1, GuestTest2 and Test2's own HoltTest2 cells for Gentoo.

## The two commits, and what was checked

- **fix = `8ceb19483`**, the finished and reviewed `fix/gentoo-faults`: one
  commit a fault, in the order 1, 2, 3, 4, 8, 9, 5, 6, 7.
- **base = `abd001100`**, the commit that the first of them stands on. Not a
  newer `main`: `48a7e040b`, for one, has rewrites of `lib.rs`, `main.rs`,
  `source/`, `probe/`, `load/trial.rs` and `other/offline.rs` that the branch
  doesn't have. The two sides would then differ in more than the fixes, and a
  difference in a restore wouldn't say whose it is.

Checked against `8ceb19483` on 2026-12-30, by reading and by `gbt-test.sh`
(all ok, no guest): `expect.tsv` holds as it is, and the branch doesn't touch
`testvm/`. To know when reading the results:

- **5** is mended in the dump and in load, so the two sides' dumps differ
  there (`boot.gentoo.bls.kernels[].version`, `modules_installed`). That is
  right: each side restores from its own dump. The `version` case must have no
  `version_by_entry` in its dump: that key is for a kernel folder made by hand.
- **7** copies all attributes but the times, for ugrd's images only, not for
  dracut's. It does so with the `cp` of the restored Gentoo, and a `cp` built
  without xattr support leaves them out and says nothing. If `xattr` on fix
  shows `lost`, look at that first.

## Hosts, room, time

| Lane | Runs, one after another | Seconds (measured 2026-12-26/27 unless marked) |
|---|---|---|
| cage | `gentoo-btrfs` plain; `gentoo-ugrd` link and xattr, base and fix each | 203 + 4 x 195 = about 980 |
| copland | `gentoo-ugrd` plain, `gentoo-luks` plain; `gentoo-ugrd` stop, base and fix | 195 + 280 + 2 x 260 (guess) = about 1000 |
| czerny | `gentoo-sdboot` plain; two-entries and version, base and fix each | 5 x 154 = about 770 |
| clementi | `gentoo-uki` plain; stop, base and fix | 170 + 2 x 330 (guess) = about 830 |
| common | `gentoo` and `gentoo-systemd` plain | 240 (estimates.tsv, a guess) + 221 = about 460 |

- **copland was taken on 2026-12-30** (another session's `blu-rig`), so its
  lane runs on cage, after cage's own: the only other host with those disks.
  Nothing is started on copland. The steps below are for that.
- So cage needs **about 33 minutes**, the other three about 8 to 14, at the
  same time. With the copying, two builds and the reading: **about 50
  minutes** (guess). (With copland free: 17 and 35.)
  Added up it is about 67 minutes of host time.
- That is over the user's 15 minutes; they said yes to 35 on five hosts, and
  then to going on until the run is clean. Over an hour in all: stop, report.
- Room: 7 GiB of RAM disk and 4 GiB of memory a run; a `stop` 8 and 6. The
  small hosts take 9 and 12, so each does one run at a time.
- The first four lanes are where the disks are. `pick-host` picks the fifth.
- Disk: the two runs that must FAIL (base, 6 and 7) keep everything, about
  5 GiB each on cage's `/bkoscratch`; the janitor clears them after 7 days.

## Before the run

1. The user's say-so (given 2026-12-30: "Yes, run it", "Run the Gentoo test.").
2. `fix/gentoo-faults` still at `8ceb19483` (step 2 shows it). A later commit
   there: read it first, and correct `expect.tsv` and this sheet if need be.
3. No farm-wide run going on (step 1 below shows it).

## The run

On Bigfoot, as `m`. Each block is one step. **Stop and tell the user** when a
step shows something else than it says.

### 1. Is the farm free?

```bash
cd ~/git/backotter && git fetch origin && testvm/ottergrind/farm-claim show
```

Shows no claim, or an expired one. A live claim: ask the user, don't start.
This changes nothing in the checkout.

### 2. The two sides

```bash
cat > ~/backotter-work/gbt.env <<EOF
BASE=abd001100
FIX=$(git -C ~/git/backotter rev-parse --verify 8ceb19483^{commit})
TEST=$(git -C ~/git/backotter rev-parse --verify origin/claude/gentoo-bigfoot-test-352455)
WT=backotter-work/gbt-wt
EOF
cat ~/backotter-work/gbt.env
```

FIX and TEST must each show a full hash. They are fixed from here on, whatever
is fetched later. An empty one: that commit or branch is gone, so stop and ask.

```bash
. ~/backotter-work/gbt.env; cd ~/git/backotter && git log --oneline $BASE..$FIX && git diff --stat $BASE $FIX -- holt testvm; echo "since then:"; git log --oneline $FIX..origin/fix/gentoo-faults
```

Shows nine commits; changes in six files, all of them `gentoo_bls.rs`,
`ugrd.rs` or `holt/README.md`; and nothing after "since then:". If something
is there, or the branch is gone from GitHub because it was merged, FIX stays
as it is, but say it in the report; a new commit on one of the three Gentoo
files: stop and ask.

### 3. The hosts

```bash
. ~/backotter-work/gbt.env; cd ~/git/backotter && C=$(testvm/pick-host --reserve 7 4 --guest gentoo --guest gentoo-systemd --needs rescuer-uefi --needs debs --exclude cage,copland,czerny,clementi --field name) && echo "COMMON=$C" >> ~/backotter-work/gbt.env && echo "$C"
```

Prints one host's name (chopin or cinqcent; the other four are left out:
three have a lane of their own, and copland is taken).

### 4. The copies

```bash
. ~/backotter-work/gbt.env; cd ~/git/backotter && for h in cage czerny clementi $COMMON; do ssh m@$h.local "mkdir $WT && mkdir $WT/base-src $WT/fix-src $WT/bin $WT/logs && echo $FIX > $WT/COMMIT" && git archive $FIX testvm stick | ssh m@$h.local "tar -x -C $WT" && git archive $TEST testvm/gentoo-faults | ssh m@$h.local "tar -x -C $WT" && git archive $BASE holt | ssh m@$h.local "tar -x -C $WT/base-src" && git archive $FIX holt | ssh m@$h.local "tar -x -C $WT/fix-src" && echo "$h ok"; done
```

Prints `ok` for four hosts. Each run's `manifest.txt` names the commit in
`COMMIT`. `mkdir ... File exists`: an earlier try's copy is there. Don't delete
it: look whose it is, then set WT in `gbt.env` to another name
(`backotter-work/gbt2-wt`; `gbt.sh` takes `gbt-wt` and `gbt`NUMBER`-wt` only)
and do this step again on all four. The runs' records have the same names from
either copy: a second try's take the place of the first's, which stay as
`GUEST.1`. Until a case has run again, `table` shows the first try's.

### 5. Build both once, on cage, and hand them out

```bash
. ~/backotter-work/gbt.env; ssh m@cage.local "cd $WT && testvm/gentoo-faults/gbt.sh build base && testvm/gentoo-faults/gbt.sh build fix"
```

Two lines with a SHA-256, not the same one. (1 to 2 minutes each: a guess.)

```bash
. ~/backotter-work/gbt.env; for h in czerny clementi $COMMON; do ssh m@cage.local "tar -c -C $WT bin" | ssh m@$h.local "tar -x -C $WT"; done; for h in cage czerny clementi $COMMON; do ssh m@$h.local "cd $WT && sha256sum bin/*/bko-holt"; done
```

The same two sums on all four.

### 6. The check

```bash
. ~/backotter-work/gbt.env; for h in cage czerny clementi $COMMON; do echo "== $h"; ssh m@$h.local "$WT/testvm/gentoo-faults/gbt.sh check"; done
```

Each ends in `check: ok`. It starts nothing.

### 7. Start the lanes

```bash
. ~/backotter-work/gbt.env; for p in czerny:czerny clementi:clementi $COMMON:common; do h=${p%%:*} l=${p##*:}; ssh m@$h.local "cd $WT && setsid -f testvm/gentoo-faults/gbt.sh lane $l > logs/lane-$l.log 2>&1 < /dev/null; sleep 2; cat logs/lane-$l.pid"; done
```

```bash
. ~/backotter-work/gbt.env; ssh m@cage.local "cd $WT && setsid -f sh -c 'testvm/gentoo-faults/gbt.sh lane cage > logs/lane-cage.log 2>&1; [ \$(cat logs/lane-cage.exit) = 143 ] || testvm/gentoo-faults/gbt.sh lane copland > logs/lane-copland.log 2>&1' > /dev/null 2>&1 < /dev/null; sleep 2; cat logs/lane-cage.pid"
```

Prints three PIDs, then one. Keep them: they are the only programs this test
may stop. On cage, copland's lane follows by itself, with its PID in
`logs/lane-copland.pid`; a lane that was stopped by TERM starts no other.

### 8. Wait

```bash
. ~/backotter-work/gbt.env; for p in cage:cage cage:copland czerny:czerny clementi:clementi $COMMON:common; do h=${p%%:*} l=${p##*:}; echo "== $l: $(ssh m@$h.local "cat $WT/logs/lane-$l.exit 2>/dev/null || tail -n 1 $WT/logs/lane-$l.log")"; done
```

Look every five minutes. `0` means the lane came to its end, not that all is
well: that is step 9. `1` means that it stopped at a step: the last line of
`logs/lane-NAME.log` says why. If that was a `stop` step, its run may still be
up (see "A `stop` run that is left up"). After 45 minutes without an end, stop
(below).

### 9. Read the result

```bash
. ~/backotter-work/gbt.env; for h in cage czerny clementi $COMMON; do echo "== $h"; ssh m@$h.local "$WT/testvm/gentoo-faults/gbt.sh table"; done
```

One line a check: case, side, guest, expected, seen, `ok` or `NOT`.

For the user's OK on 5, 6 and 7, what the two sides wrote, beside each other:

```bash
. ~/backotter-work/gbt.env; ssh m@cage.local 'cd /bkoscratch/holttest1d; for c in link xattr; do for s in base fix; do echo "== $c $s"; grep -E "^(FAIL|RESULT)" gbt-$s-$c/gentoo-ugrd/report.txt; grep initramfs gbt-$s-$c/gentoo-ugrd/logs/probe-src.txt gbt-$s-$c/gentoo-ugrd/logs/probe-dst.txt; done; done'; ssh m@czerny.local 'cd /bkoscratch/holttest1d; for s in base fix; do echo "== version $s"; grep -E "^(FAIL|RESULT)" gbt-$s-version/gentoo-sdboot/report.txt; grep initrd gbt-$s-version/gentoo-sdboot/logs/probe-src.txt gbt-$s-version/gentoo-sdboot/logs/probe-dst.txt; done'
```

## Pass or fail

- **Pass**: every line of every `table` is `ok`. That includes base showing
  the fault. If base doesn't show it, the test didn't see the fault, and fix's
  `ok` proves nothing: report that case as not tested.
- **Expected FAILs**: `link` and `xattr` on base. (`stop` on base may FAIL its
  own judge; that isn't counted.) No others.
- **A FAIL on the fix side**: run the same case on base, on the same host
  (`gbt.sh run base CASE GUEST`). The same FAIL there is an old fault, else
  the fix's. Report both; mend nothing here.
- **HARNESS or a refusal to start** isn't bko-holt's: find the cause, run that
  one case again once. Twice the same: stop, report. A `stop` case first needs
  its old run ended (below) and its folder `logs/stop-SIDE-GUEST` renamed.

## Stop at once when

- a host's `/bkoscratch` has less than 20 GiB free, or another session's run
  waits for these hosts and the user wants it first;
- a run touches anything outside its own folders;
- the restored `gentoo` or `gentoo-systemd` (no fix is about them) FAILs.

To stop a lane, with its PID from step 7 and only after `ps` shows that it is
this test's:

```bash
. ~/backotter-work/gbt.env; ssh m@HOST.local "ps -o pid,args -p PID && kill -TERM PID"
```

A `run` step in progress ends with a FAIL line, if it had begun, and frees its
room by itself. A `stop` step (lanes copland, on cage, and clementi) that still waits for
its room leaves the line, and nothing stays. Once it has its room, it ends what
it is doing, and its run is left up.

### A `stop` run that is left up

This happens after a TERM, and when one of its steps fails. It is on purpose,
so that one can look. Its rescue guest may still run, and it keeps 8 GiB of RAM
disk and 6 GiB of memory **until someone ends it**: nothing else that needs the
RAM disk fits on that small host meanwhile. `gbt.sh check` names it.

```bash
. ~/backotter-work/gbt.env; ssh m@HOST.local "grep -h '^  end:' $WT/logs/stop-*.log"
```

Prints the command that ends it (`ht1-debug.sh GUEST done`). Look at its logs
first (`logs/stop-SIDE-GUEST`), tell the user, then run that command on the
host, without the word `end:`. If it says that a step is at work, wait for that
step's end.

## Afterwards

- Report: the tables, the comparison of step 9, what wasn't tested. Say
  plainly for each of 5, 6 and 7, which need the user's OK, what changes.
- Write the result under "Results" below, on a new branch
  `fix/gentoo-bigfoot-results` cut from
  `origin/claude/gentoo-bigfoot-test-352455`, and push it. Not on `main`.
- Clean-up: a `stop` run that is left up must be ended (above): `gbt.sh check`
  on cage and clementi names none. Otherwise none by hand: a run that came
  to its end has freed its RAM disk. The janitor clears
  the records after 2 days (7 after a FAIL) and the copies after 21. If the
  records should stay longer, copy `report.txt`, `logs/` and `dumps/` to
  `~/backotter-work/gbt-results/` on Bigfoot.
- `git -C ~/git/backotter status` shows what it showed before: this test
  changed nothing there.

## Starting it

A Claude session on Bigfoot does the run; gmkthree may open it since
2026-12-30 (CLAUDE.md, "Repo and git"). `testvm/bigfoot start` can't do this
test: it takes Test2's words only, and this one runs by hand.

**From gmkthree**, in a terminal, in a checkout that has `testvm/bigfoot`:

```bash
git fetch origin && testvm/bigfoot claude "$(git show origin/claude/gentoo-bigfoot-test-352455:docs/design/gentoo-bigfoot-test.md | sed -n '/^```prompt$/,/^```$/p' | sed '1d;$d')"
```

It opens Claude on Bigfoot with the prompt below. The user runs it, which is
the say-so; or, once the user has said so in their own words, the session on
gmkthree that prepared this runs it in a Terminal tab, where the user can
follow it and answer its questions. Nobody runs it before that.

Leave the terminal open until the report is there. If the connection breaks,
the lanes go on on their hosts, but nobody watches them: open
`testvm/bigfoot claude` again and have it go on from step 8 (`gbt.env` on
Bigfoot still has the names). Don't start the lanes a second time.

**On Bigfoot itself**: paste the prompt into a Claude session there.

```prompt
Please run the Gentoo test now. This session was opened from gmkthree, by the
Claude session that prepared the test, on the user's word of 2026-12-30: "Yes,
run it", then "Run the Gentoo test." and "If the Gentoo test reports errors:
Fix the problems that cause the errors, Run the tests again." It takes about
50 minutes on four farm hosts; over an hour in all, stop it and say so.

In ~/git/backotter: git fetch origin, then read CLAUDE.md, and the run sheet:
git show origin/claude/gentoo-bigfoot-test-352455:docs/design/gentoo-bigfoot-test.md
Follow it from top to bottom.

The two sides are fixed commits: abd001100 before the fixes, 8ceb19483 with
them. Don't take a newer main for either; the sheet says why. If something
doesn't fit the sheet or expect.tsv, correct it before you start anything, on
a branch fix/gentoo-bigfoot-results cut from
origin/claude/gentoo-bigfoot-test-352455 (set TEST in gbt.env to its commit),
and tell me what you changed. If a fix is missing, stop and ask me.

Mend no fault of bko-holt or of the scripts here: say what failed, with the few
lines that matter. The session on gmkthree has it mended and asks again.

Leave copland alone: another job has it, and its lane runs on cage. Leave
every other job on the hosts alone too.

Bigfoot only gives the orders; no guest runs on it. No farm claim, no
sync-hosts, no t2, nothing published, nothing merged, no commit to main or
the forks. Nothing that deletes, moves, mounts or formats runs on a host
outside the farm's own tools, but for renaming this test's own logs folder as
the sheet says. Stop only programs you started, by PID. If a stop run is left
up, tell me and end it as the sheet says. Work leanly: no large fan-out, never
a whole log.

At the end tell me in plain, short words: which guests passed, which of the
nine fixes hold, what wasn't tested, and for the fixes that change what a
restore writes, what the old and the new bko-holt wrote, side by side.
```

## Results

Run on 2026-12-30, 18:06 to 18:41, from gmkthree by plain commands through `ssh bigfoot` (the user's word:
"Run it without Claude"), on cage, czerny, clementi and chopin; copland's part ran on cage. base
`abd001100`, fix `8ceb19483`. **Every line of every table is `ok`.**

- **Ordinary restores**, fix side: all seven guests PASS.
- **The first try of the prepared cases** was refused by the `prep-*.sh` on both sides, before any
  restore: Gentoo writes `ID='gentoo'` with single quotes. Mended in `ef2f4aa64` and `992b782ed`, then
  run again; the table is the second try's.

| # | base | fix |
|---|---|---|
| 1 | the token lost at 7 of the sweep's stops, and after the real one | lost at none; the stopped restore PASSes |
| 2 | lost where `mv` fails (part of the sweep) | kept |
| 3 | the source refused | said in a note, no refusal |
| 4 | dracut twice | once; PASS |
| 5 | the image not remade (the source's own, same sha256) | remade, boots; PASS |
| 6 | `initramfs-*.img` a plain file; judge FAIL (type) | still the symlink, same times; its target remade; PASS |
| 7 | `security.selinux` and the user attribute lost; judge FAIL | both there, on the remade image; PASS |
| 8 | one key copy left in `/tmp` | none; PASS |
| 9 | the note is there | gone |
