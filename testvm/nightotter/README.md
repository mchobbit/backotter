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
| `... run --guests 4` | A trial evening with four guests, started now as a service of its own |
| `... run --now` | The same with a whole night's guests |
| `... report` | The last report. `report 2027-01-05`: that night's |
| `... status` | Whether a night runs, and the switches |
| `... skip` | Leaves out the next night only |
| `... pause` | No nights from now on |
| `... resume` | Nights again, after `pause` |
| `... collect` | Ends a night that was cut off: fetches its results, starts nothing |

- **To turn it off for good:** `systemctl --user disable --now nightotter.timer`.
- **To stop a night that is running:** `systemctl --user stop nightotter.service`.
  Jobs that are already on the hosts finish.  The farm claim is given back, and
  the report says that you stopped the night.  A night that you stopped doesn't
  start again, not even after a restart.

A skipped or paused night sends its report and message too.

A run that you start by hand goes on when you close the terminal.  It prints the name
of its service, how to follow its output and how to stop it.  If its main process
dies, systemd ends its `t2 batch` too, as for the night itself.  `--foreground` runs it in
the terminal instead.

`plan` and `run --dry-run` read t2's own plans, which takes about two minutes.
Those plans refresh this machine's copies of the hosts' ledgers and facts, as
`t2 ... plan` always does.  Nothing else is written.

## A night

| Time | Step |
|---|---|
| 22:00 | Checks the hosts' version, then takes the farm claim. If another owner has the claim, or another session's run is in the way, it tries again at 23:00, 00:00 and 01:00. Then it skips the night. |
| | Fetches the results of an earlier night that was cut off |
| | Chooses the guests |
| at most 30 minutes | **Publish** the guests that an earlier night merged and booted too late |
| until 00:00 | **Try**: GuestTest2 of the guests without a `--try` PASS of the last 7 days. An update needs one. |
| until 01:00 | **Update**: only the updates that should end by 01:00 |
| | **Boot check**: GuestTest2, on Chopin, of the guests that were merged |
| until 02:15 | **Publish**, one by one |
| until 02:45 | **Link** the other hosts to the new versions |
| until 03:30 | **Test**: SticTest2 and HoltTest2, and GuestTest2 of the guests not booted yet |
| 04:30 | Stops its own t2 run. The jobs on the hosts finish, and it waits for them until 05:30. |
| 00:30 to 07:30 | Chopin copies the new versions to Bigfoot, once the tests have ended |
| | Gives back the claim, writes the report, sends the message |

Each step is a `t2 batch` of its own, named `NightOtter-DATE-try`, `-update`,
`-boot` or `-test`.  `t2 batch status` and `t2 batch ls` show them.

**When t2 refuses a step**, or a part of it, NightOtter tries again.  If the refusal
names hosts, for example one with too little free space, it leaves those out.
Otherwise it waits 5 minutes and tries once more.  Chopin stays in for the updates and
the boot check, which only it can do.  If something is still refused, the night
doesn't count as done: the report and the message begin with the reason.  The second
try of a part is a batch of its own, for example `...-test2`.

**The farm claim.**  All sessions on Bigfoot have the same label, so "ours" may be
another session's claim.  NightOtter refreshes and gives back only the claim that it
took itself, known by its purpose and its start.  If that claim is lost, it
starts nothing more, stops its own batch and says so.  If Chopin doesn't answer, it
goes on until 10 minutes before the end that Chopin last confirmed: nobody else can
take the claim before that.

If only NightOtter dies and its `t2 batch` lives on, the next start knows that batch
by its lock and its name.  It keeps the claim and waits for the batch.  If another
session has the claim by then, it stops the batch.

**An unfinished run of an earlier night** is collected once.  If that fails, t2 would
start nothing beside it, so the night ends with "blocked by run X".  Later nights
leave that run alone.  12 hours after its last change, t2 sets it aside by itself.

**What it tests.**  The version that the hosts have.  All hosts must have the same
commit, and it must be part of `origin/main`.  NightOtter never runs
`sync-hosts.sh`.  The report says how many commits behind `main` that version is.

**What is on hold.**  A guest in `testvm/test2/holds.json`, in the hosts' version or in
the newer one of `origin/main`, is not updated, tested or published.  If either
file can't be read, the night is skipped.

**What it updates.**  Only a guest that can be published afterwards:

- The store must know it.
- The store's latest version of it must come from an update.  When it
  doesn't (its name begins with `i`), the store keeps the old version as the latest,
  although publishing says that it worked.  Only `--set-latest` changes that, and
  NightOtter never uses it: that is your decision.

The other guests are still tested.  The plan and the report list them as "not
updated", with the reason.

**What it publishes.**  A guest that was merged this night and whose boot check is a
PASS.  Afterwards the store's own list must say that the new version is the latest.
When the store has no room, publishing stops for the night.

A merged guest that isn't published stays on Chopin only.  Every report names it,
until the store has that version, or a newer one, as the latest.  If only the time was
missing, the next night publishes it first, by the same rules: NightOtter merged it,
GuestTest2 of exactly that version passed and never failed, and Chopin still has it.

**A setting that waits for your decision:** `PUBLISH_TO_CLASS` in `nolib/night.py`.
It says whether a guest is also published when its boot check only waits for
you to accept new log lines.  It is `False` now.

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
  Each of the three has its own week, and only NightOtter's own runs of it count.  If
  they give no result two nights in a row, that counts as a run.
  Those need a `rescue-bin` built from the version on the hosts.

It keeps no list of its own of who had a turn: t2's ledger says it.  Tests that
were left out or refused two nights in a row count as a turn too.

## The report

At most 30 lines, in `~/backotter-work/nightotter/nights/DATE/report.txt`.  Each test
is compared with its own last result before this night.

| Word | Meaning |
|---|---|
| New failure | It passed last time, never ran, or failed for another reason |
| Known failure | It failed last time for the same reason |
| Waiting for you | Only new log lines: `t2 guest-lines RUN --show` |
| The test system failed | HARNESS, LOST, INVALID or a result that NightOtter doesn't know: says nothing about the guest |
| Not run | Out of time, refused, or stopped by a stop rule |

Each planned test is in exactly one of these groups or in "Passed".

The first line says how the night ended:

| Ending | Meaning |
|---|---|
| done | It did all its steps |
| t2 refused ... | The updates, the boot check or tests didn't run; the reason follows. The rest was done. |
| unfinished | A batch still hasn't ended, or there was no time for the tests |
| skipped | It started nothing |
| blocked by run X | An earlier night's run is unfinished |
| stopped by hand | Final |
| cut off | The claim was lost, something broke, or Bigfoot went down and the time was over |

All but "done" end with exit code 1.

How a night ended is on disk before its report is made.  If NightOtter is killed in
between, its next start sends that report.

The same folder has `night.json` (each step), `night.log` and `batch-output.log`.

## After a restart of Bigfoot

The timer also starts five minutes after the machine does:

- **Before 03:30** the night goes on where it was.  Only a restart or a
  crash leads to this, never a stop by hand.
- **Later**, also after noon, it sends the report of the night that was cut off, or
  says that the night never started.  The next night fetches the missing results.

You can restart Bigfoot during a night.  A shutdown gives the services of a user
2 minutes, and NightOtter's own 8 minutes don't change that.  So in a shutdown it
waits at most 75 seconds for its batch.  If it is killed all the same, nothing is
lost: each step is on disk before the next one starts, the jobs on the hosts go on, and
a publish is looked up in the store.  A claim that it left behind is taken again after
the restart, or ends by itself within 3 hours.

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
