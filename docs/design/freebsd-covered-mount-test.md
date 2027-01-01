# FreeBSD: a file system mounted over a line of fstab through a link: run sheet

Written 2026-12-30, **run the same day (see Results).** It starts only on the user's word.

What it answers: does commit `84f89a004` (`fix/holt-geom-order`) put the files of a file system that
was mounted by hand back onto it, in a real FreeBSD restore, where bko-holt without it puts them onto
another? The fix changes what a restore writes, so the user's OK for the merge rests on this.

## The case

The guest is `freebsd15` (root on ZFS) with a blank second disk of 1 GiB. Before the dump, the test's
script changes the run's throwaway copy: two UFS partitions on that disk, `/link` a link to `/`, and

- **A** (`vtbd1p1`): fstab mounts it at `/link/data`, so at `/data`. Two files.
- **B** (`vtbd1p2`): mounted by hand over it at `/data`, in no line of fstab. Six entries, with other
  owners, modes and times, a hard link, a symlink and an extended attribute.

Both are mounted when the dump is made. The harness makes a BSD's backup in a rescue guest, with the
source's disks mounted read-only by the dump's fstab, which would show A. So for this test it mounts B
at `/data`: what a backup of the running system has there. A's own files are hidden on the running
system, so no backup has them.

| | base must show | fix must show |
|---|---|---|
| A, restored | B's files | empty; a note says that it is made anew, EMPTY, and why |
| B, restored | empty | B's files, as they were; a note says that it is mounted for the restore |
| The files compared with the source (mtree) | FAIL: B's are missing | PASS |
| The run | FAIL, by that alone | PASS; after the boot, A is at `/data` as fstab says |

Checked without a guest, 2026-12-30: with a real `freebsd15` dump to which this case was added, base
plans `mount ... vtbd1p1 .../data` and nothing for B; fix plans `vtbd1p2`, and both notes.

## The two sides

- **base** = `fa287244c`, `origin/main` of 2026-12-30, 18:00.
- **fix** = `9a4c4dd33` (`fix/holt-geom-order-main`): base with `fix/holt-geom-order` merged in
  (`--no-ff`, no conflict, no other change). holt's `other::` tests pass there (319).
- The scripts are from `fix/freebsd-covered-mount-test`. It changes one shared script: `ht1-bsd.sh`
  takes `HT_BSD_HOOK=FILE`, refused without `HT_NO_T2_ROW=1`. The lines are in `# t2-only: bsd-hook`
  blocks, so no Test2 cell's key moves (compared for every variant). `check-manifests.py` and
  `gate/layers.json` got the new block's and folder's names. No stic input is touched;
  `gate:selftest` comes due when the branch is merged, as after any edit in `testvm/`.

## Host, room, time

One host, picked in step 2. A run reserves 3 GiB of RAM disk and 3.5 GiB of memory; base and fix run one
after the other. Base must FAIL, so it keeps its disks, about 2 GiB (a guess) on `/bkoscratch`; the
janitor clears them after 7 days.

**About 20 minutes**: two builds of 2 minutes (measured 2026-12-27, cage and copland), two runs of 5
to 6 (an ordinary `freebsd15` run took 286 s on cinqcent, 373 s on cage; the case adds a little, a
guess), the rest copying and reading. Over 40 minutes: stop.

## The run

On Bigfoot as `m`, each block by itself, also through `ssh bigfoot`. It uses a private copy: no farm
claim, no sync-hosts, no t2, nothing published. **Stop and say so** when a step shows something else.

### 1. The commits, and is the farm free?

```bash
cd ~/git/backotter && git fetch -q origin && printf '%s\n' "BASE=$(git rev-parse --verify fa287244c^{commit})" "FIX=$(git rev-parse --verify 9a4c4dd33^{commit})" "TEST=$(git rev-parse --verify origin/fix/freebsd-covered-mount-test)" WT=backotter-work/fcm-wt > ~/backotter-work/fcm.env; cat ~/backotter-work/fcm.env; . ~/backotter-work/fcm.env; git diff --stat $BASE $FIX; testvm/ottergrind/farm-claim show
```

Three full hashes; four files changed, all in `holt/src`; no live claim (a live one: ask the user).

### 2. The host

```bash
cd ~/git/backotter && H=$(testvm/pick-host --reserve 3 3.5 --guest freebsd15 --guest freebsd15-ufs --field name) && echo "H=$H" >> ~/backotter-work/fcm.env && echo "$H"
```

### 3. The copy

```bash
. ~/backotter-work/fcm.env; cd ~/git/backotter && ssh -n m@$H.local "mkdir $WT && mkdir $WT/base-src $WT/fix-src $WT/logs && echo $TEST > $WT/COMMIT" && git archive $TEST testvm stick | ssh m@$H.local "tar -x -C $WT" && git archive $BASE holt | ssh m@$H.local "tar -x -C $WT/base-src" && git archive $FIX holt | ssh m@$H.local "tar -x -C $WT/fix-src" && ssh -n m@$H.local "$WT/testvm/freebsd-covered-mount/fcm.sh guest"
```

Prints the guest's folder. `mkdir ... File exists`: an earlier try's; leave it, set `WT` in `fcm.env` to
`backotter-work/fcm2-wt` and do this step again. (The `ssh` after a `|` must not get `-n`.)

### 4. Build both, and check

```bash
. ~/backotter-work/fcm.env; ssh -n m@$H.local "cd $WT/testvm/freebsd-covered-mount && ./fcm.sh build base && ./fcm.sh build fix && ./fcm.sh check"
```

Two different SHA-256 sums, then `check: ok`.

### 5. Start base, then fix

```bash
. ~/backotter-work/fcm.env; ssh -n m@$H.local "cd $WT && { setsid -f testvm/freebsd-covered-mount/fcm.sh both > logs/both.log 2>&1 < /dev/null; sleep 2; cat logs/both.pid; }"
```

Prints a PID: the only program this test may stop.

### 6. Wait (look every few minutes)

```bash
. ~/backotter-work/fcm.env; ssh -n m@$H.local "cd $WT/logs && cat both.log; cat both.exit 2>/dev/null || tail -n 2 run-base.log run-fix.log 2>/dev/null"
```

At the end two lines, `base: exit 1, RESULT: FAIL (...)` and `fix: exit 0, RESULT: PASS`, then `0`. A
last line `1`: a run refused to start or was stopped; its `run-SIDE.log` says why.

### 7. The result

```bash
. ~/backotter-work/fcm.env; ssh -n m@$H.local "$WT/testvm/freebsd-covered-mount/fcm.sh table --files; cd /bkoscratch/holttest1d && grep -E '^(FAIL|RESULT)' fcm-base/freebsd15/report.txt fcm-fix/freebsd15/report.txt | cut -c1-400"
```

## Pass or fail

- **Pass**: all ten lines of the table are `ok`. The files below it are for the user's OK: A and B in the
  source, then as each side restored them.
- **Base doesn't show the fault**: the test didn't see it, and fix's PASS proves nothing. Not tested.
- **A FAIL on fix**: report its lines; mend nothing here.
- **HARNESS**: not bko-holt's. Find the cause and start step 5 once more; twice the same: stop.

To stop, with the PID of step 5, after `ps` shows that it is this test's:
`. ~/backotter-work/fcm.env; ssh -n m@$H.local "ps -o pid,args -p PID && kill -TERM PID"`. The run ends
with a FAIL line and frees its room by itself.

## The other half: ordinary restores

HoltTest2 with `--ref fix/holt-geom-order-main`, started apart from this. **`freebsd15` has no ESP** (it
starts by BIOS, and its dump lists none), so it can't show that an ESP keeps its loader. Add
`freebsd15-geli-ufs`, which starts by UEFI from an ESP and has a UFS `/data` in fstab.

## Afterwards

Nothing to clean by hand: a run frees its RAM disk, and the janitor clears the records (2 days, 7 after
a FAIL) and the copy (21 days). Before that, put the table and the files under "Results" here.

## Not tested

- The same with B on a gmirror or a ZFS dataset, over a directory above A, in GELI, or listed in fstab
  too: only the unit tests have these.
- A backup made by the running system itself: the rescue guest makes it, mounted as described above.
- UFS as the root, UEFI, and the rescue image: `freebsd15` has a ZFS root and starts by BIOS.
- HardenedBSD, GhostBSD, and real hardware.

## Results

Run on 2026-12-30, 18:24 to 18:47, on cinqcent, from gmkthree by plain commands through `ssh bigfoot`.
base and fix ran at the same time. **All ten lines of the table are `ok`.**

| | base | fix |
|---|---|---|
| A, restored | B's files | empty, and the plan says so |
| B, restored | empty | its own files: owners, modes, times, the links and the attribute as in the source |
| The run | FAIL (2: mtree, attributes), all of B's files | PASS; after the boot A is at `/data` |

**Ordinary restores with fix** (`9a4c4dd33`), by hand with the same scripts, not by t2 (its slot was
taken): `freebsd15` PASS, `freebsd15-geli-ufs` PASS (UEFI, an ESP, UFS root and `/data` on GELI).

Merged into `main` as `9b12a2fdc` on the user's word ("Yes, merge it then").
