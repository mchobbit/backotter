# The farm janitor

On 2026-11-30 the user said "nothing on the farm is ever cleaned up automatically" and asked
for that to be fixed. That day chopin was at 93%, cage at 90% and czerny at 89%. The biggest
users were run records (a BackShot2All leaves about 140 GB of kept case dirs on each host),
holt-warm's cargo dirs, leftovers of finished work, and parked work.
`testvm/janitor` is a retention pass that each host runs every night. The rules for it are
in a table.

## Rules: `testvm/janitor-rules.tsv`

The table has one row per path glob: `glob kind keep action dest [hosts] [note]`. Each
directory that matches is a *unit*. The first rule that matches a path decides what
happens to it.

- **kind**: one of
  - `record`: a run's evidence
  - `cache`: something that can be rebuilt
  - `leftover`: finished work
  - `parked`: paused work
  - `infra`: needed, and documented here only so that the plan's *unclassified* list
    means something
- **keep**: the unit stays while any of these holds:
  - `days=N`: something in the unit changed in the last N days (its mtime or ctime: a copy
    made with rsync -a keeps the source's old mtimes, its ctime says when it arrived)
  - `faildays=N`: as `days=N`, but only while the unit is not a passed run's record
    (`run_verdict`). A BackShot2 case (its parent a `RUN-tN` dir) passed when its verdict,
    as `fails` reads it, is PASS; FIXED (a FAIL a later replay fixed) or no row is not. Any
    other unit is read as a HoltTest1 run dir (`holttest1d/RUN`, one dir per guest, an
    earlier attempt's moved to `GUEST.N`): it passed when it has a guest dir and every one,
    earlier attempts too, has a `report.txt` whose last `RESULT:` line is `RESULT: PASS` and
    no `logs/kept.txt` saying `swept:` (rows_holt's PASS, but for the exit code, which is not
    on the host). A missing report or RESULT line (an interrupted guest) is not a pass.
    `days=2,faildays=7` keeps a passed run 2 days and any other 7.
  - `hours=N`
  - `newest=N`: the unit is one of the N most recently changed units of this rule
  - `fails`: the unit is a BackShot2 case whose newest row in its run, in
    `runs/RUN/*.jsonl`, is not PASS. The hold ends when a later PASS of the same case
    (a replay) arrives, or on `janitor release PATH`. A case with no row at all is held
    too.
- **action**: one of
  - `archive-then-delete`
  - `archive-only`
  - `delete`: allowed only for `kind cache`; the loader refuses it for anything else
  - `keep`
  - `report`
- **dest**: `results` (DantePool/backotter-results, for records) or `attic`
  (DantePool/backotter-attic, for everything else). Both are outside bt, so they are not
  in the gmk backups.

The defaults, as asked:

| What | Rule |
|---|---|
| BackShot2 cases, holttest1d runs (t2h-* and hand runs) | Kept 2 days when they PASSED, else 7 (`days=2,faildays=7`). BackShot2 cases also stay while they FAIL (`fails`). |
| Other records (`test2/guest-dumps`, `diag`, `h1-raw-*`, stickstacks, …) | Kept 7 days (or their row's days): they carry no pass/fail of their own |
| `test2/failed` | Kept 14 days |
| Named leftovers (imgspeed, bs2fix, prepog-*, imgspeed*-wt) | Kept 3 days |
| Leftovers known by their name's shape (`*-wt`, rel-*, *-holt, …) | Kept 14 to 21 days |
| holt-warm tags | Deleted after 3 idle days (a cold build brings them back); between the nights `holt-warm test` caps their size (below) |
| bko-audit's target and gocache | Deleted after 14 idle days |
| kdl-k1 (KDE Linux, paused to 2027-01-11) | Archived after 2 idle days, then deleted |

On 2026-12-16 the user cut holt-warm to 3 days and passed runs' records to 2, because chopin
filled up (65 holt-warm tags of 3-5 GiB each there).

**holt-warm.** A unit is one tag, `/bkoscratch/holt-warm/TAG`; the root itself is no unit and
stays (on chopin it is a bind mount of `/mnt/chopin-cold/holt-warm`, btrfs: the units are
plain dirs on it, so neither the mount guard, which looks for a mount *inside* a unit, nor
the symlink guard, nor `rm --one-file-system` treats them otherwise). Idle means nothing in
the tag changed (the newest mtime or ctime in it): every `holt-warm test TAG` touches
`TAG/.last-used` before its rsync and its build writes `target/`. A test that is running is
kept by the guards: its cmp-run.sh and `.holt-warm-host.sh test` command lines name the tag's
path, cargo has its cwd and files in it, and it changed in the last 6 hours.

The rule by age alone let them grow (2026-12-23: 63 tags, 215 GiB on chopin), so the user also
capped their size per host. That is no work of the janitor's, and needs no sync of the hosts:
each `holt-warm test TAG` starts, in the background on its host, a prune of the root to 80 GiB
(`BKO_HOLT_WARM_CAP`; 0: none). While the root holds more, the tag idle longest loses its cargo
target dirs, then the next. Its src and logs stay, until 3 days after that (the prune changed
the tag). Spared are TAG, every tag used or changed in the last 2 hours, and what is open,
locked or named on a command line, as here; so the root can stay above the cap, and
`/bkoscratch/holt-warm/.prune.log` then says so. By hand:
`testvm/holt-warm prune --cap 80 --dry-run`.

## Guards (in the script, whatever the rules say)

A unit is never touched while any of these is true:

- The glob reached it through a symlink below the rule's fixed prefix (glob follows
  them; the guards below compare path strings, so they could not see where it lands).
- It is a protected path, is inside one, or holds one (`PROTECTED`). The protected paths
  are:
  - guest bases: `vms`, `bko-store`, `bko-cache` (vm-store's own LRU), `vms-sata`, `fast`
  - BackShot2's `sources`, `rescuer-state` and `runs`
  - test2's `img-pin`, `ledger` and `runs`
  - holttest1d's `rescuer`, `bin` and `queue`
  - `rebuild-inputs` and `imgbuild` (the shared slim path)
  - `~/backotter-work/{vms,images,testvm,stick}`; images keep their own D6 rule,
    `stick/img-retain.sh`, which the janitor does not duplicate
  - `/mnt/bko-ram`
- A mount point is inside it.
- A process has a file, cwd or root in it (one `lsof` per pass, plus /proc).
- A process's command line names its path, or its basename when that is 8 characters or
  longer. t2 and bs2 jobs, and the cmp-run.sh jobs behind them, name their run.
- It, or anything in it, changed in the last 6 hours.
- It has a `.janitor-hold` file, or it matches `janitor hold` (`/bkoscratch/janitor/hold.txt`),
  which is the triage list.

## Archives

The host half runs as root and does three things:

1. **Pack.** Each unit due for archiving is packed with `tar --sparse --one-file-system |
   zstd -3`. Its sha256 is summed on the way, with a rate cap (`BKO_JANITOR_BWLIMIT`,
   30000 KiB/s).
2. **Stage.** The archive goes to Chopin's stage at `/bkoscratch/janitor/stage/HOST/`,
   along with `ID.sha256` and `ID.json` (each synced; the archive takes its name last). `ID` is
   the day, the first 12 digits of the archive's sha256 and the unit's path. Small hosts
   write there over ssh, as m, so only Chopin ever talks to Bigfoot (D2). The archive is
   summed again where it lands. Packing stops at the night's `--max-gib` (150), or when the
   stage would fall under 150 GiB free (Chopin's own runs need the room; four hosts pack at
   once).
3. **Forward.** On Chopin, the bigfoot-link host, `forward` rsyncs each staged archive with
   `--bwlimit` to `Bigfoot:/media/DantePool/backotter-{results,attic}/janitor/HOST/YYYYMM/`.
   The copy lands in `.part/` there, is sha256-checked, and takes its name only when that is
   free (an archive is never overwritten: one that is there with the right sum is taken as it
   is, one with another sum is reported). It is appended to `SHA256SUMS` and synced. Then
   `forward` writes a receipt (`/bkoscratch/janitor/receipts/HOST/ID.json`), logs the archive in
   `/bkoscratch/janitor/archived.tsv` and drops the staged copy. It forwards only in the
   night window 22:00-07:30 (`BKO_JANITOR_FORWARD_FROM`, `--until`), so a catch-up run after
   a daytime boot waits, because Bigfoot is the user's daily machine. It writes only into a
   dataset that is mounted (`mountpoint -q`); with the pool away the dir would be a plain dir
   on Bigfoot's system disk.

The local copy is deleted only by `finish`, and only when all of these hold:

- there is a receipt whose sum is the packed sum
- the unit's file count, newest mtime and newest ctime are unchanged since packing; otherwise it is
  packed again
- no guard holds it now

The timer (`bko-janitor.timer`) runs `host nightly` at 00:30 and again at 05:45. The steps
are finish, run, and on Chopin forward then finish again, then report. A small host's units
are deleted the first night after Chopin's forward has verified them.

## Crashes

On 2026-12-03 a host lost its disk, and 92 of 124 pending records came back empty; every
later pass died on the first one. Now:

- Pending records, receipts and `archived-only.json` are written to a temp, fsynced, renamed,
  and their directory fsynced. What a record or receipt stands for (the staged copy, the
  pending record) is unlinked only after that.
- A torn record (empty, not JSON, a key missing or of the wrong kind) stops nothing and
  deletes nothing. `finish` names it, moves it to `/bkoscratch/janitor/torn/` and exits 1, so
  it shows once; a record whose receipt is torn goes the same way. `run` skips it. `forward`
  reports a torn staged record every night and leaves the archive staged.
- The unit of a torn record packs again. Its id holds the archive's sum, so the repack of
  other contents on the same day has its own archive and its own receipt; only a repack of
  the very same bytes shares them, and for that the receipt is a true proof.
- A torn `archived-only.json` counts as empty: the archive-only units are archived again.

## Report and alarm

`janitor host report`, and the end of every nightly pass, prints one line:

    bko-janitor: ALARM|ok HOST /bkoscratch P% used, F GiB free

It says ALARM at 90% use, or when less than 80 GiB is free. The line goes to the journal,
so the farm telemetry push (testvm/telemetry, every 15 min) carries it to Bigfoot, where
`telemetry-read HOST --grep bko-janitor` finds it. The same figures are in
`/run/bko-janitor/alarm`, as `ALARM PCT FREE_GIB`. The report also lists held units (FAIL
holds, triage) and the backlog.

**Refusing to start runs.** Making t2 and bs2 refuse to start below a free-space floor is
**not wired** yet, because it does not fit cleanly. t2 starts on the Mac, which would need
an ssh read of every host's alarm file inside t2's planner; that is t2's code, not the
janitor's. cmp-run.sh's `ssd_floor_gib` already keeps SSD scratch off a short disk. The
simplest hook later is for `t2 run` and `bs2` to read `/run/bko-janitor/alarm` over the ssh
they already make.

## Use

    testvm/janitor farm install [--timer]       # copy to /usr/local/lib/bko-janitor on each host
    testvm/janitor farm plan --save ~/backotter-work/janitor   # dry run: dryrun-HOST.txt
    testvm/janitor farm report
    testvm/janitor farm run | forward | finish  # one pass by hand
    ssh HOST sudo /usr/local/lib/bko-janitor/janitor hold /bkoscratch/backshot2/RUN-t1/CASE

`farm install` must be run again after the rules change, because the hosts run the
installed copy, not the synced one. That is the same as the telemetry. To fetch an
archive back, unpack it on the host from Chopin:

    ssh bigfoot.local cat …/ID.tar.zst | zstd -dc | tar -x

Tests: `testvm/test2/tests/test_janitor.py`, which runs in `t2 self-test`.
