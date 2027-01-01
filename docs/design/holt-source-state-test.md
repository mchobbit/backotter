# A source open whose state file or lock can't be used: run sheet

Written 2026-12-30, **run the same day (see Results).** It starts only on the user's word.

What it answers: on the real stick, with a real ZFS system opened, does `fix/holt-source-state` refuse
a dump that can't read source open's state file, and a close that can't take the lock, and do both work
again afterwards? Restores aren't tested: the fix changes none.

## The case

The guest is `void-zbm-enc` (an encrypted ZFS root and a second, inactive boot environment,
`void-6.18`). `testvm/realworld/stacks-spike.py` boots the newest Linux test image in QEMU with a
throwaway copy of the guest's disk, runs `stacks-spike/state.sh` there, and compares the disk's SHA-256
before and after. The script opens the disk and dumps it, then:

| | base must say | fix must say |
|---|---|---|
| Half a state file: the dump | `NOT`: no boot environment | `ok`: refused, and why |
| the close | `ok`: `state_unreadable, said` | the same |
| The state file put back: the dump | `ok`: `/run/bko-be/void-6.18` | the same |
| A folder in the lock's place: the close | `NOT`: closed | `ok`: `state_unwritable, said` |
| the disks | `NOT`: read-write, closed | `ok`: read-only, open |
| The folder removed: the close, disks, pools | `ok` | `ok` |

- **base** is the image's own bko-holt (`dev.20261228.a155ae9`, which has both faults).
- **fix** is built from the branch and put in its place on the booted stick.
- Both use the branch's `bko-stick-lib`, so "said" (the reason is on the screen) isn't a difference here.

## Room and time

One host. A run reserves 5 GiB of RAM disk and 7 GiB of memory (`--plan`); base and fix run one after the
other. **About 10 to 12 minutes**: the build 3 (measured on clementi, 2026-12-30), two runs of about 3
(a guess: this script has never run on a stick), the rest copying and reading. Over 25 minutes: stop.

## The run

On Bigfoot or gmkthree as `m`, each block by itself. A private copy: no farm claim, no sync-hosts, no t2,
no mount on the host. **Stop and say so** when a step shows something else.

### 1. The commit, the host, the copy

```bash
cd ~/git/backotter && git fetch -q origin && T=$(git rev-parse --verify origin/fix/holt-source-state-test) && H=$(testvm/pick-host --reserve 5 7 --guest void-zbm-enc --field name) && printf '%s\n' "T=$T" "H=$H" WT=backotter-work/holtstate-wt > ~/backotter-work/holtstate.env && cat ~/backotter-work/holtstate.env && ssh -n m@$H.local "mkdir backotter-work/holtstate-wt && ls backotter-work/images/linux/test/" && git archive $T testvm stick holt docs README.md | ssh m@$H.local "tar -x -C backotter-work/holtstate-wt"
```

### 2. Build the fix

```bash
. ~/backotter-work/holtstate.env; ssh -n m@$H.local "cd $WT/holt && RUSTFLAGS='-C llvm-args=-unroll-runtime=false' nice ~/.cargo/bin/cargo +1.95.0 --offline build -q --release -j6 --target x86_64-unknown-linux-musl --bin bko-holt 2>&1 | grep -A5 ^error; sha256sum target/x86_64-unknown-linux-musl/release/bko-holt"
```

### 3. Start base, then fix

```bash
. ~/backotter-work/holtstate.env; ssh -n m@$H.local "cd $WT && { setsid -f testvm/realworld/stacks-spike/state-both.sh > both.log 2>&1 < /dev/null; sleep 2; cat both.log; }"
```

Prints `pid PID`. To stop, after `ps -o pid,args -p PID` shows that it is this script: `kill -TERM -- -PID` there.

### 4. Wait until `both.log` says `end`, then the result

```bash
. ~/backotter-work/holtstate.env; ssh -n m@$H.local "cd $WT && grep -E 'exit|^end|FAILED' both.log; testvm/realworld/stacks-spike/state-both.sh table"
```

## Pass or fail

- **Pass**: base ends `exit 1` with exactly the three `NOT` lines of the table; fix ends `exit 0` with nine
  `ok` lines; both have `all_same: true` (the disk wasn't written).
- **Base has no `NOT`**: the test doesn't see the faults, and fix's result proves nothing.
- **`state: STOPPED`**: the open or the first dump failed, before the test. Find the cause; twice: stop.

Afterwards, once `both.log` says `end`: `. ~/backotter-work/holtstate.env; ssh -n m@$H.local "rm -rf ~/backotter-work/holtstate-wt"`,
and the lines of step 4 go here, under "Results". Not tested: a restart as the way out, deepin's layers.

## Results

Run on 2026-12-30 on chopin at a149bac72, from gmkthree by plain commands through `ssh bigfoot`; the two runs took
under three minutes. **Pass**, as "Pass or fail" says it:

- **base**: `exit 1` with exactly the three `NOT` lines: a dump with no boot environment, a close without
  its lock, the disks read-write.
- **fix**: `exit 0`, nine `ok` lines: the dump refused, the close refused with the reason on the screen,
  the disks still read-only; with the file and the lock put right, dump and close work.
- Both: `all_same: true`, `clean_poweroff: true`.
