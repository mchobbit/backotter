# bko-backup's QEMU proofs

They prove, on a real guest, that what bko-backup backs up of a running
system comes back whole (docs/design/bko-backup.md, build steps BB5 to BB7,
and docs/design/distribution.md, step DI1; their results are under those
steps there). Each is HoltTest1's round trip
(testvm/holttest1d) with its `backup` phase replaced: the guest, booted from
a throwaway overlay with a blank second disk, backs itself up onto that disk
while it runs; `bko-holt load` restores the snapshot, planned from the
snapshot's own layout, in the rescuer; then `verify` compares the restored
disk with the source (fsmeta.py, judge.py) and boots it. What the running
system changed after the backup began is taken from the restored side first,
and listed (`bb5-churn.py`).

| Proof | Backs up with | Also holds |
|---|---|---|
| `bb5` | `bko-backup-proof` (test-only, Cargo feature `proof`) | every file system of the tree read, nothing left mounted or snapshotted; faults F7, F15, F16, and SW: a killed run's leftovers swept |
| `bb6` | `bko-backup run`, twice, the state written by hand | tags, system.json, store files, logs; no secret in any process's arguments or environment (F11); faults F2, F3, F4, F8, F10, F14, F18 |
| `bb7` | `bko-backup setup --answers`, `run`, setup again, the timer's service | setup's files, timer, `status`, the recovery words open the repository, F11; then another machine's ID, a LUKS header changed under the backup, a token-only LUKS volume |
| `di1` | the package's folder: `setup --answers`, a run whose whole bundle is replaced while `rustic-bko` copies, the next run, a run by the timer | every `bko-holt` and `rustic-bko` a run starts (the kernel's record, and each process's SHA-256) comes from the bundle it began with; then the same with the tarball's folder, and the second bundle's `setup` replacing the first there; a half-replaced bundle, with dpkg's or rpm's lock held (exit 4) and without (exit 1), nothing new in the repository; no copy, mount or process left; on Fedora, SELinux enforcing, no denial, and the timer's runs are in `unconfined_service_t` |

The faults run on the source under `--snapshot`, so nothing they write is
kept. The F numbers are the spec's table "Planted faults". Later build steps
were proved with scripts that aren't here.

## Running one

On an amd64 farm host, as `m`, never as root, from a copy of the tree in
`~/backotter-work/NAME-wt/src`, never from the shared `~/backotter-work/testvm`:
the run patches the copy's ht1.sh (`bb5-patch.sh`; run.sh refuses elsewhere).
From the checkout, at the commit to prove (`HOST` from `testvm/pick-host`):

    ssh m@HOST mkdir -p backotter-work/NAME-wt/src
    rsync -a --delete --exclude .git --exclude target ./ m@HOST:backotter-work/NAME-wt/src/
    git rev-parse HEAD | ssh m@HOST 'cat > backotter-work/NAME-wt/src/.head'

There, the binaries once, into `NAME-wt/proof-bin` (`--holt`: bko-holt built
from the copy too, not the promoted one), then a guest:

    cd ~/backotter-work/NAME-wt/src/testvm/bko-backup-proof
    WEAR_TAG=bko-backup:build ~/backotter-work/cmp-run.sh --reserve 1 6 "$PWD/build.sh" --holt
    ./run.sh bb7 debian12 RUN
    ./run.sh bb6 ubuntu26-luks RUN F2 F3 F4 F14
    ./run.sh di1 debian13 RUN
    ./run.sh di1 fedora44 RUN

`run.sh` calls `cmp-run.sh --reserve` itself, with ram-size.sh's figures for
the guest and `EXTRA_GIB` (8) more of the RAM disk; run it with
`setsid -f` and a log, as it takes long. `PHASES` picks phases (after a fix
of bko-holt, `rebuild verify`), `PORT` the guests' ssh port. Two proofs on
one host at the same time each need a `PORT` of their own, a free one of
2690-2699 (`ss -Hltn` shows those in use): two of the same STEP have the same
default.

`di1` is for amd64 guests with systemd, python3 and a /usr that can be
written: debian13, and fedora44 for SELinux enforcing (rocky10 has it too).
Its second bundle is the first with a line appended to each program. The
source gets `DI1_BALLAST_MIB` (512) of random data, so that a backup lasts
long enough to be caught at work; one that ends before its bundle was
replaced fails the proof, it never passes as proved. What was seen of each
run is in the report's folder, `bb5/watch-NAME.json`.

It exits as ht1.sh does: 0 with `RESULT: PASS`. The report and the logs are
in `/bkoscratch/holttest1d/RUN/GUEST/`; a failure's disks stay there too.
Every password and passphrase is a throwaway: the repository's is random for
each run, and the guests are the farm's test guests.
