# NightOtter

NightOtter updates and tests BackOtter's guests every night, by itself, from
Bigfoot.  Each night it takes about a seventh of them, so each guest that can run
is updated and tested once in seven nights.  It uses no Claude.  In the morning
there is one report and one phone message.

Why it is built so: `docs/design/nightly-rotation.md`, section 9.

## Commands

Run them from any checkout:

| Command | What it does |
|---|---|
| `testvm/nightotter/nightotter plan` | Shows what tonight would do. Starts nothing. |
| `... plan --nights 7` | The same for seven nights, and whether each guest has its turn |
| `... run --dry-run` | Shows tonight's guests and its batch files. Starts nothing. |
| `... run --guests 4` | A trial evening with four guests, started now |
| `... report` | The last report. `report 2027-01-05`: that night's |
| `... status` | Whether a night runs, and the switches |
| `... skip` | Leaves out the next night only |
| `... pause` | No nights from now on |
| `... resume` | Nights again, after `pause` |
| `... collect` | Ends a night that was cut off: fetches its results, starts nothing |

- **To turn it off for good:** `systemctl --user disable --now nightotter.timer`.
- **To stop a night that is running:** `systemctl --user stop nightotter.service`.
  Jobs that are already on the hosts finish.  The farm claim is given back, and
  the report says that the night was cut off.

A skipped or paused night sends its report and message too.

`plan` and `run --dry-run` read t2's own plans, which takes about two minutes.
Those plans refresh this machine's copies of the hosts' ledgers and facts, as
`t2 ... plan` always does.  Nothing else is written.

## A night

| Time | Step |
|---|---|
| 22:00 | Checks the hosts' version, then takes the farm claim. If another owner has the claim, or another session's run is in the way, it tries again at 23:00, 00:00 and 01:00. Then it skips the night. |
| | Fetches the results of an earlier night that was cut off |
| | Chooses the guests |
| until 00:00 | **Try**: GuestTest2 of the guests without a `--try` PASS of the last 7 days. An update needs one. |
| until 01:00 | **Update**: only the updates that should end by 01:00 |
| | **Boot check**: GuestTest2, on Chopin, of the guests that were merged |
| | **Publish**, one by one, then link the other hosts to the new versions |
| until 03:30 | **Test**: SticTest2 and HoltTest2, and GuestTest2 of the guests not booted yet |
| 04:30 | Stops its own t2 run. The jobs on the hosts finish, and it waits for them until 05:30. |
| 00:30 to 07:30 | Chopin copies the new versions to Bigfoot, once the tests have ended |
| | Gives back the claim, writes the report, sends the message |

Each step is a `t2 batch` of its own, named `NightOtter-DATE-try`, `-update`,
`-boot` or `-test`.  `t2 batch status` and `t2 batch ls` show them.

**What it tests.**  The version that the hosts have.  All hosts must have the same
commit, and it must be part of `origin/main`.  NightOtter never runs
`sync-hosts.sh`.  The report says how many commits behind `main` that version is.

**What it publishes.**  A guest that was merged this night, whose boot check is a
PASS or only waits for log lines, that isn't in `testvm/test2/holds.json`, and that
the store already had.  When the store has no room, publishing stops for the night.
A merged guest that isn't published stays on Chopin only, until a person publishes
it or a later night merges it again.

## How it chooses

- **The share** is a seventh of the minutes of all guests that can run: their
  GuestTest2, SticTest2 and HoltTest2 tests and their update.  The minutes are the
  median of the last five runs in the ledger.  Where there is none, it uses t2's
  estimate, else 8, 4, 8 and 15 minutes, and the plan says how many guests that
  concerns.
- **The order** is: tested longest ago first.  A failed test counts as tested, so
  a guest that fails doesn't come back each night.
- **Moved up**, on top of the share and for at most a quarter of it:
  - a guest whose own files changed since its last test
  - a guest whose last test failed, if a commit since then names the guest
- **Every night** has a BSD or illumos guest and an encrypted one.  The first comes
  from the guests' specs, the second from the passphrase files beside the guests'
  disks.  A guest whose passphrase isn't kept in such a file counts as not encrypted.
- **Once in seven nights**, the night with the fewest minutes also runs what is due
  of GateTest2 and ImgTest2, and HoltTest2's seven `+rescue` tests if they can run.
  Those need a `rescue-bin` built from the version on the hosts.

It keeps no list of its own of who had a turn: t2's ledger says it.

## The report

At most 30 lines, in `~/backotter-work/nightotter/nights/DATE/report.txt`.  Each test
is compared with its own last result before this night.

| Word | Meaning |
|---|---|
| New failure | It passed last time, never ran, or failed for another reason |
| Known failure | It failed last time for the same reason |
| Waiting for you | Only new log lines: `t2 guest-lines RUN --show` |
| The test system failed | HARNESS or LOST: says nothing about the guest |
| Not run | Out of time, or stopped by a stop rule |

The same folder has `night.json` (each step), `night.log` and `batch-output.log`.

## After a restart of Bigfoot

The timer also starts five minutes after the machine does:

- **Before 03:30** the night goes on where it was.
- **Later** it sends the report of the night that was cut off, or says that the
  night never started.  The next night fetches the missing results.

## Set it up

Do this once, on Bigfoot, as user `m`, when NightOtter is in `main`.

1. Sync the hosts to a commit that has NightOtter (`testvm/sync-hosts.sh`, by its
   own rules).  Until then every night is skipped, and the report says so.
2. Make its own worktree.  Nothing else may use it:

   ```
   mkdir -p ~/backotter-work/nightotter
   git -C ~/git/backotter worktree add --detach ~/backotter-work/nightotter/wt origin/main
   ```

3. Try one evening by hand, between noon and 03:30:

   ```
   ~/backotter-work/nightotter/wt/testvm/nightotter/nightotter run --guests 4
   ```

4. Turn on the timer, before 21:30 or after 03:30.  (systemd starts the service once
   as soon as the timer is on.  Between those times that would start a night.)

   ```
   mkdir -p ~/.config/systemd/user
   cp ~/backotter-work/nightotter/wt/testvm/nightotter/systemd/nightotter.* ~/.config/systemd/user/
   systemctl --user daemon-reload
   systemctl --user enable --now nightotter.timer
   ```

A trial that still runs at 22:00 doesn't stop that night: the night waits for it
until 01:00.

User `m` must be allowed to run services without being logged in: `loginctl
show-user m -p Linger` says `yes`.

The night checks out the hosts' version in its worktree by itself.  So a change of
NightOtter takes effect when the hosts are synced to it.  A change of the two systemd
files must be copied again.

## Files

| File | What it is |
|---|---|
| `nightotter` | The command |
| `nolib/data.py` | Reads t2's plans, ledger and facts |
| `nolib/pick.py`, `nolib/moved.py` | Choose the guests |
| `nolib/batches.py` | Writes the batch files |
| `nolib/night.py`, `nolib/ops.py` | The night, and what it does to the farm |
| `nolib/report.py` | The report |
| `systemd/` | The service and the timer |
| `tests/` | Unit tests, part of `t2 self-test`. They reach no host. |

`NIGHTOTTER_ROOT` names another state folder than `~/backotter-work/nightotter`.
`NIGHTOTTER_NOTIFY=0` sends no message.
