# Two unmounted ESPs with one PARTUUID: run sheet

Written 2026-12-30, **run the same day (see Results).** It starts only on the user's word.

What it answers: does `fix/holt-twin-esp` bring back each of two such ESPs with its own files, in a real
stick backup and restore, where bko-holt without it loses the files of one? The fix changes what a
restore writes, so the user's OK for the merge rests on this.

## The case

The farm's `alpine324-uefi` (its disk is only read) with two disks of 160 MiB made by the test. Each has
two ESPs that nothing mounts, with a file of its own and one that all four have with other bytes:

| | disk 8 | disk 9 |
|---|---|---|
| one PARTUUID, two volume IDs | `8.1` | `9.1` |
| one PARTUUID, one volume ID | `8.2` | `9.2` |

Boot A: the stick reads the four ESPs and runs `bko-stick-backup`, which goes through `source open`
because these ESPs aren't mounted. Boot B: `bko-stick-restore` onto three blank disks of the same sizes
and serials, then the four ESPs are read again. HoltTest's own backup (`ht1.sh`) isn't used: it mounts
the source itself. The restored Alpine isn't started.

- **base** = `40125d937`, `origin/main` of 2026-12-30. It must show that an ESP of each pair hasn't its own files.
- **fix** = `95e80ab5d` (`fix/holt-twin-esp`). All four have their own files, PARTUUIDs and volume IDs;
  every check of the backup passes, and the restore says PASS.

## Host, room, time

Two hosts, one for each side, at the same time. A run reserves 4 GiB of RAM disk and 8 GiB of memory
(`alpine324-lvm`'s round trip took 3.5 and used the same VMs). Not copland: it hasn't the rescue image.

**About 12 minutes**: copying 1 (a guess), a build of 2 (measured 2026-12-27, cage and copland), a run of
5 to 7 (a guess from `alpine324-lvm` on chopin, 2026-12-10: boot and backup 2 minutes, boot, dry run
and restore 3.5). Over 30 minutes: stop.

## The run

On Bigfoot as `m`, each block by itself. It uses private copies: no farm claim, no sync-hosts, no t2,
nothing published. **Stop and say so** when a step shows something else.

### 1. The commits, the farm, the hosts

```bash
cd ~/git/backotter && git fetch -q origin && T=$(git rev-parse --verify origin/fix/holt-twin-esp-test) && HS=$(testvm/pick-host --reserve 4 8 --guest alpine324-uefi --exclude copland --count 2 --field name | xargs) && printf '%s\n' "base=$(git rev-parse --verify 40125d937^{commit})" "fix=$(git rev-parse --verify 95e80ab5d^{commit})" "TEST=$T" "HS='$HS'" 'WT=backotter-work/tesp-wt; set -- $HS; Hbase=$1 Hfix=$2' > ~/backotter-work/tesp.env; cat ~/backotter-work/tesp.env; testvm/ottergrind/farm-claim show
```

Three full hashes, two different hosts, no live claim (a live one: ask the user).

### 2. The copies

```bash
. ~/backotter-work/tesp.env; cd ~/git/backotter && for S in base fix; do h=H$S; H=m@${!h}.local; ssh -n $H "mkdir $WT && mkdir $WT/$S-src $WT/logs && echo $TEST > $WT/COMMIT" && git archive $TEST testvm stick | ssh $H "tar -x -C $WT" && git archive ${!S} holt | ssh $H "tar -x -C $WT/$S-src" && echo "$S on $H: copied"; done
```

`mkdir ... File exists`: an earlier try's; leave it, set `WT` in `tesp.env` to `backotter-work/tesp2-wt`
and do this step again. (The `ssh` after a `|` must not get `-n`.)

### 3. Build, check, start

```bash
. ~/backotter-work/tesp.env; for S in base fix; do h=H$S; ssh -n m@${!h}.local "cd $WT/testvm/twin-esp && ./tesp.sh build $S && ./tesp.sh check $S && { setsid -f ./tesp.sh run $S > ../../logs/run-$S.log 2>&1 < /dev/null; sleep 2; cat ../../logs/$S.pid; }" & done; wait
```

Two different SHA-256 sums, twice `check: ok`, and two PIDs: the only programs this test may stop.

### 4. Wait (look every two minutes)

```bash
. ~/backotter-work/tesp.env; for S in base fix; do h=H$S; echo "== $S"; ssh -n m@${!h}.local "cd $WT/logs && tail -n 1 run-$S.log | cut -c1-200; cat $S.exit 2>/dev/null"; done
```

At the end `0` for both: the run went to its end. Another number: `run-SIDE.log` says why.

### 5. The result

```bash
. ~/backotter-work/tesp.env; for S in base fix; do h=H$S; ssh -n m@${!h}.local "$WT/testvm/twin-esp/tesp.sh table $S"; done
```

- **Pass**: every line is `ok`.
- **"no fault shown" on base**: the test didn't see the fault, and fix proves nothing. Not tested.
- **`NOT` on fix**: report the line and the `FAIL` lines of `logs/fix/results.txt`; mend nothing here.
- **HARNESS**, or no record: not bko-holt's. Find the cause, once more in a `tesp2-wt`; twice the same: stop.

To stop, after `ps` shows that the PID of step 3 is this test's: `ssh -n m@HOST.local "ps -o pid,args -p
PID && kill -TERM PID"`. The run frees its room by itself; the janitor clears the copy after 21 days.

## Not tested

Copies on a RAID, an ESP with a real loader, the first boot of the restored system, and real hardware.

## Results

Run on 2026-12-30, 19:38 to 19:49, from gmkthree by plain commands through `ssh bigfoot`: base on chopin,
fix on cinqcent. **Every line is `ok`.**

| | base | fix |
|---|---|---|
| one PARTUUID, two volume IDs | `8.1` came back with no files, `9.1` with its own | both with their own |
| one PARTUUID, one volume ID | `8.2` came back with no files, `9.2` with its own | both with their own |
| the restore | exit 0, `RESULT: PASS`: the loss isn't said | exit 0, `RESULT: PASS` |
| places in the backup | two, for four ESPs | four |
