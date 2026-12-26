# Scenarios for fake-bko-holt

Each directory is a scenario, `FAKE_BKO_HOLT_SCENARIO`; each of its
subdirectories is one call (see `fake-bko-holt`'s header for the files).
The `demo-*` scenarios' events are holt-json.md's `bko-holt-events`,
schema 1, as a dry run writes them (`commit` false, `dry_run` true, each
`cmd` with `would: true` and no `cmd_done`, each `stage_done` unchecked):
the demo follows nothing else.  `demo` is recorded (RT10j: debian13-stack's
dry run under `BKO_HOLT_NO_COMMIT=1`, as bko-holt 0.2.6 at 3289bc3 wrote
it), the other `demo-*` hand-written (RT10h); all pass `holt_schema.py`,
the checker bko-holt's own documents pass.  A call with a file named
`invalid` is wrong on purpose: the checker must fail it, for the reason in
that file.

The `rec-GUEST` scenarios are whole runs recorded by HoltTest1's
`HT_VARIANT=json` (testvm/holttest1d/README.md, "The --json rebuild") on
one guest a family by `ht1-json.py record` (each's `recorded.txt` says
from what and when), in the run's order: `--version --json` and `load
... --commit --json` refused under `BKO_HOLT_NO_COMMIT=1`, the decoy
mapped without `--erase` refused by the checks (`problems`, `end` 4), the
whole run's `plan --json`, the dry run, then for each stage its own `plan
--json`, the stage's `--commit --json --expect-plan` run with that plan's
hash, and `status --json` after it; key and password files' paths as
`*`.  The same argv is asked more than once there, the answer moving on
(each stage's plan, each status), so they replay only with
`FAKE_BKO_HOLT_STATE` set (fake-bko-holt's header): call by call in order,
as a client staging the run would, each `--expect-plan` the hash of the
plan document it got just before; `ht1-json.py replay` does that, and
ht1-json-test.py replays every one.  `rec-debian13-stack` (LUKS on md,
UEFI, LVM), `rec-freebsd15-geli`, `rec-openbsd8-crypt` (softraid CRYPTO),
`rec-omnios58` (ZFS), `rec-haiku6`; the checker reads them all.

They are a staged run's, not RT12's flow (one `plan --json`, then one
`--through close --commit --expect-plan` run), which no guest has recorded
yet, nor a real `failed` or `stopping` stream: RT12's tests stage the run
as these do, or record those in a guest of their own.

The argv is a real one's (holt-json.md, "demo.rs and the fake"): `--repo`
and `--password-file`, since a real bko-holt refuses `--through close`
without `--repo`.

| Scenario | What `--demo`'s restore page sees |
|---|---|
| `demo` | every stage would run, boot and close too, `end` 0: Done, as a dry run (recorded: 92 commands) |
| `demo-fail` | the boot stage's `failed` (`cmd_failed`, grub-install, its tail), a stderr, `end` 1, exit 1 |
| `demo-slow` | stops in the restore stage for 60 s, its bar moving, for Cancel and signals |
| `demo-schema` | a `start` of schema 2, then waits: bko-rescue must stop it (`invalid`) |
| `demo-blocked` | `problems` (`not_root`, `key_needed`), `end` 4, exit 4: nothing ran |
| `demo-refused` | a `bko-holt-error` document as the whole of stdout (`layout_unreadable`), exit 2 |
| `demo-stopped` | `stopping`, then `end` with `stopped` true, exit 5: bko-holt stopped on request |

Two parts of these a real dry run never writes, kept so the demo's screens
can be seen: `demo-slow`'s progress (a dry run runs no archiver) and
`demo-fail`'s failure (a dry run runs no command, so it fails only on an
internal error).  RT12's tests get the `--commit` runs recorded in a guest
(`rec-*`, staged), and a real refusal by the checks (each `rec-*`'s
`refuse-decoy`).

## The stick scenarios (RT11)

`stick-*` are recorded by `../record-stick.py` from a real bko-holt
(RT10k, RT10p): `--version --json`, then `stick --json` on a Linux tree
booted from a stick whose config partition `stick/marker.py` made (256
MiB FAT16, partition 3, as the Linux image's) with machines put on by
mtools; each `recorded.txt` says from what and when.  Only `stick-left-out`
is from a bko-holt whose rows carry `layout` (open question 18); the
others are older, so bko-rescue says nothing of their layouts.  Re-record
only the scenarios you mean to (`record-stick.py BKO_HOLT OUT
stick-left-out`): `three()`'s machines carry no layout, so a current
bko-holt gives each of their rows `none`, and every test that picks
lovelace or babbage from them would then meet the Machine screen's
no-layout notice.  They can't simply get one either: stick-three's
recorded `no_layout` refusal is what other tests use.  `stick-three` and
`stick-this-computer` also hold `recovery-words * --json` calls, answered
by the words on standard input (the call's `stdin`: BIP39's test vector,
as bko-rescue sends it, each word completed; the fake takes a word's first
4 letters or more for it, as bko-holt does) and, for the good words,
writing the password to OUT (its `out`); the fake watches that OUT is
removed as it watches key files.  `stick-three` and `stick-layouts` hold
`stick --copy ID * --json` calls (holt-json.md's open question 8), as
does `stick-left-out`, run
on the same tree: what one wrote to OUT is its `out` (the fake writes it
to argv[3] and doesn't watch it: bko-rescue keeps the layout for the
session).

| Scenario | What the Machine screen sees |
|---|---|
| `stick-three` | lovelace (Debian 13, a password hint), babbage (Fedora 45, rest:), hopper (FreeBSD 15.0); none from this computer |
| `stick-this-computer` | the same, lovelace backed up from this computer |
| `stick-one` | lovelace alone, on a new computer |
| `stick-two-here` | lovelace twice (reinstalled under a new install ID), both with this computer's DMI UUID: neither is "this computer", note `this_computer_ambiguous` |
| `stick-failing` | lovelace ok; babbage `checksum_bad`, hopper `schema_unknown`, turing `checksum_missing` |
| `stick-empty` | the config partition, no machines yet |
| `stick-missing` | no partition 3 (a file-copying writer): `missing`, exit 1 |
| `stick-reformatted` | another FAT serial: `damaged`, exit 1 |
| `stick-layouts` | lovelace's system.json carrying holt/tests/corpus/debian13-stack's dump as its `layout`, babbage's none, hopper's a wrong checksum: `03-copy` writes lovelace's layout (the corpus dump, byte for byte), `04-copy-no-layout` `no_layout`, `05-copy-checksum-bad` `machine_not_ok`, `06-copy-no-machine` `no_such_machine` (each exit 1) |
| `stick-left-out` | each row's `layout` (holt-json.md's open question 18): lovelace's present (the corpus dump), babbage's left out for the stick's room (`stick_full`, 20 MiB with it), hopper's too big for any stick (`system_too_big`, 70 MiB), turing's none; `03-copy-stick-full`, `04-copy-too-big` and `05-copy-none` are each one's `no_layout` (exit 1) |
| `stick-invalid` | hand-written, wrong on purpose (`invalid`): a missing config with machines, a recovery verdict `ok` with a problem, two rows `this_computer`, a machine named `../../etc`, a layout `present` with a code, a `system_too_big` whose size isn't over 64 MiB, a copy made at boot that left files out without its note |

`luks-headers` is recorded by `../record-luks.py` from a real bko-holt and
a real rustic-bko (holt-json.md's open question 12): a repository whose two
backups hold LUKS2 header backups of two small test containers at
`/.bko-holt/luks-headers/FILE`, and uc24-fde's dump with the newest
headers' sizes and SHA-256 as the layout.  `02-fetch` is the newest
snapshot (both headers fetched, checked byte for byte and by `cryptsetup
luksDump`), `03-mismatch` the older one (`header_mismatch`),
`04-wrong-password` rustic-bko's own refusal (`header_fetch_failed`); 02 and
03 match only the right password (their `password`).  Re-recorded for the
review fixes with load's three restore globs (recorded.txt: no header and
no `.bko-holt` came back).  The fake makes the
call's DIR and its headers (test bytes of each row's size, never a real
header) and writes the document with that DIR; it watches them as key
files.  recorded.txt says what and when.

`snapshot-layout` is recorded by `../record-snaplayout.py` from a real
bko-holt and a real rustic-bko (holt-json.md's open question 15): four
backups of lovelace, each a staging root backed up with `--as-path /`:
one from before (no system.json), an older and a newest one holding
system.json at `/.bko-holt/system.json` with uc24-fde's dump, each with
its own LUKS2 headers (ubuntu-data-enc's differ), and one with no header.
`02-older` and `04-newest` are each snapshot's own layout (`out`, the
same JSON as its system.json's `layout`), `03-older-headers` the older
one's headers fetched against `02-older`'s layout, `05-before`
`no_system_json`, `06-other-machine` `system_refused`, `07-wrong-password`
`system_fetch_failed`, `08-headers-only` (a backup that kept headers but
no system.json: rustic-bko's "Node `system.json` not found")
`no_system_json`; 02 to 06 and 08 match only the right password.  It also
restored the older backup with load's glob file and a fourth with load's
four `--glob` arguments: no header, no system.json and no `.bko-holt` came
back.  A richer backup (modes, setuid, sticky, a hard link, a symbolic
link, a FIFO, set times, `.bko-holtx`, `etc/.bko-holt`) restored with the
four `--glob` arguments and without any gave the same tree and root
directory but for `/.bko-holt`.  Given a restic-bko, it records restic's
words for the same two missing paths, its dump run by hand
(recorded.txt).  `luks-headers`' recorded.txt is from before open
question 15, with three globs; record-luks.py now writes load's four.

The record scripts' staging roots are plain directories.  The backup
tool's staging (holt-json.md's open question 14) is `../stage-backup.sh`:
a tmpfs in a private mount namespace, the file systems bound read-only
at their paths, the headers and system.json under `/.bko-holt`, for
rustic-bko and restic-bko.  `../stage-test.py` proves it (root, in RAM)
against both archivers and bko-holt's `snapshot-layout` and
`luks-headers`; `../stage-recorded.txt` is its passing run.  It records
no scenario.  Excludes go to the script (`--exclude /PATH`, a system
path), never to the archiver after `--`: both archivers match an absolute
pattern against S's path, so the script puts S's path before it.
Off Linux (holt-json.md's open question 23) stage-backup.sh runs
`../addfile-backup.sh` where bash is installed (the BSDs' base systems
have none: run it directly there): no staging, the archiver's
`--add-file PATH=FILE` (both forks) for `/.bko-holt/system.json` and the
headers, and the mounts not backed up excluded by path.
`../addfile-test.py` proves it on Linux (root, a chroot in a private
mount namespace) for both archivers, restoring each backup with both
forks and stock restic and rustic, each tool's `check --read-data` of
both repositories, and the archivers' and the script's refusals;
`../addfile-recorded.txt` is its passing run.  `../addfile-mounts-test.py`
(no root) feeds each system's mount table format to the script's
readers.

The recovery calls (`stick-three`, `stick-this-computer`): `good` (exit 0,
OUT written), `unknown` (word 9 `ribbx`, suggest ribbon), `checksum` (two
words swapped), `count` (11 words), `short` (word 11 `tha`: thank,
that).  illumos' `two_sticks` can't be recorded through a Linux tree: its
document is the unit test's golden, `holt/tests/fixtures/stick-json/two-sticks.json`.

## The app's (RT11)

Hand-written by `../make-app-fixtures.py` for `../app-test.py`:

| Scenario | What it is |
|---|---|
| `app-three` | `stick-three`'s recorded calls (version, stick, recovery-words, stick --copy's refusal) and `report-bug`'s: its `out` is the report, written to `--output`'s file |
| `app-dry` | the same, its api document saying the dry-run lock took (`no_commit`, `dry_run` true) |

rustic-bko's answers are beside these, in `../rustic/NAME` (not here, so
holt_schema.py doesn't read them: they are rustic-bko's JSON, not
bko-holt's), for `../fake-rustic-bko`, which is fake-bko-holt with its own
scenario variable (`FAKE_BKO_RUSTIC_SCENARIO`).  Each answers `cat
config` and `snapshots --json` when the `--password-file` holds the right
password (a call's `password` file: `correct horse`, or the recovery key's
password, which `app-three`'s `recovery-words` writes), and rustic_core's
wrong-password error (C002, exit 1) otherwise: `lovelace` (its ID the
stick's, 14 backups), `mismatch` (another repository's ID), `shared`
(lovelace's and babbage's backups, for "Which machine?"), `unchecked`
(lovelace's, the second newest tagged `weekly` and `bko-unchecked`:
holt-json.md's open question 22; made by `make-disk-fixtures.py`),
`unchecked-newest` (lovelace's, the newest tagged `bko-unchecked`: open
question 28) and `unchecked-only` (that newest alone; both made by
`make-disk-fixtures.py` too).

## The disks scenarios (RT12)

Written by `../make-disk-fixtures.py`: each answers bko-rescue's plan and
status calls, by the argv shape `src/app/holt_args.rs` builds, from Disks
to Review, and holds `03-copy`, `stick-layouts`' recorded `stick --copy`
of lovelace's layout, which Disks runs before its first plan (the Rust
tests' fake answers it too).  `stick-three`'s `08-copy` is the refusal
(`no_layout`): app-three's and app-dry's Disks show it.

The fakes match calls by argv only, so some answers don't belong
together.  The `app-rec-*` plans were recorded against the HoltTest
share's dump (its sha256 is in each plan's `layout`), and their
`03-copy/out` is the corpus dump.  The copy documents say `dry_run`
false and name the recording host's temp path in `out`, as recorded.
Every other document in a dry scenario says `dry_run` false too.
bko-rescue reads none of this: it takes `dry_run` from the api document
only, and checks a copy by its exit, schema, version, install ID and
`bytes`.

Every api document bko-rescue accepts (one listing `stick_copy`), the
recorded ones too, lists `only_disk`, `wipe_secret`, `ssh_key` and
`repo_file`
(`make-disk-fixtures.py`'s `flag_features`; holt-json.md's open question
50), as today's bko-holt does: fake-bko-holt refuses `--only-disk`,
`--wipe-secret`, `--ssh-key`, `--repo-file` and `--fit` as an older bko-holt does when
its scenario's api document doesn't list them.  app-test.py's
`test_older_holt` copies app-three with them taken out.

| Scenario | What Disks to Review see |
|---|---|
| `app-rec-debian13` | recorded: rec-debian13-stack's whole-run plan for every plan, its status after partition for every status (a resume: Go on) |
| `app-lovelace` | hand-written: lovelace's Samsung and WD Red; here a Crucial 1 TB (much bigger), the WD Red (the same disk), a Kingston 480 GB with photos (4.3 % smaller: the offer), the stick |
| `app-lovelace-dry` | the same, its api `no_commit` true |
| `app-lovelace-luks` | app-lovelace, its layout keeping the 2 LUKS2 headers luks-headers' `02-fetch` returns and the copy counting them (hand-made), luks-headers' recorded `02-fetch` (any snapshot) as `04-luks-headers`, and `--luks-header-dir *` in every load: the fetch before the first plan |
| `app-lovelace-luks-older` | app-lovelace-luks, its api document snapshot-layout's (it lists `snapshot_layout`), and snapshot-layout's recorded `02-older` (any snapshot, `out` app-lovelace-luks' layout) as `05-snapshot-layout`: Disks asks the chosen backup for its own layout, then its headers; `03-copy` is never asked |
| `app-lovelace-unchecked` | app-lovelace, its api document snapshot-layout's, and snapshot-layout's recorded `05-before` (`no_system_json`, any snapshot) as `05-snapshot-layout`: with `../rustic/unchecked`, the backup tagged `bko-unchecked` stops on Disks' problem screen; `03-copy` and the plans are never asked (open question 22) |
| `app-lovelace-nosince` | app-lovelace-unchecked's bko-holt as recorded, its api listing `snapshot_layout` but not `layouts_since` (from before open question 32): with `../rustic/lovelace`, a backup that holds no layout of its own is planned from `03-copy`, and Disks says it can't tell whether that backup's check failed (open question 32).  The other app-lovelace scenarios that list `snapshot_layout` list `layouts_since` too (`since_feature`) |
| `app-lovelace-small` | hand-written: a WDC 320 GB (38.7 % smaller: the user decides) and a Transcend 64 GB (the data doesn't fit) |
| `app-rec-restore` | built from rec-debian13-stack: a fresh status, then the Restore's one `--through close --commit` run, its stream the recorded stages' under one start and end, the copy's progress a second apart: Done |
| `app-rec-dry` | the same with app-dry's api, its run the recorded dry run (05-dry) with open question 5's additions (the restore's archiver `runs_dry`, `stage_done`'s `would_restore`): the dry run's Done with its figures |
| `app-rec-dry-older` | the same, the recorded dry run as it is (a bko-holt before open question 5): Done says nothing of figures |
| `app-rec-notdry` | a dry run answered by a stream that commits (wrong on purpose): stopped at once |
| `app-rec-fail` | the run fails in boot (the mock's grub-install, `cmd_failed`, `end` 1); Try again's status, boot and close alone; Install without an entry's plan and runs |
| `app-rec-wiped` | holt-json.md's open question 25: `app-rec-fail`'s run with bko-holt's wipe and `keys_done` in boot (fake-bko-holt checks the key and password files go then); Try again and Install without an entry pass no secret, nor `--repo` or `--snapshot` |
| `app-rec-wiped-keys` | as `app-rec-wiped`, but Try again's plan asks for md1_crypt's passphrase again (`key_needed`): typed once, then status, plan, boot and close with it |
| `app-rec-snapshots` | a restore that lacks two btrfs snapshots (`snapshots_failed`, `end` 7; btrfs-snapshots.md, "When a snapshot fails"), the secrets wiped in boot: Done names them, Try again's status, and from the password on Go on's runs, which restore them |
| `app-rec-stop` | the copy waits 30 s, for Cancel and Stop; `stopped.events` is the stream the fake writes then |

The Restore's scenarios answer their calls in turn (`FAKE_BKO_HOLT_STATE`,
or the Rust tests' `in_turn`): Try again's status is another document
than the first one's.  RT12's flow isn't recorded by any guest, so its
streams are built from the staged run's recordings (each start's plan
hash the whole run's: every RT12 run carries `--repo`); the failure and
the stop are built, as the demo's are.
