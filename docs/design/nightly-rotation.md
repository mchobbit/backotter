# A nightly rotation for the intensive tests

**DECIDED 2027-01-01, being built on `feat/nightotter`. Nothing is scheduled or
started. Section 9 holds the user's decisions and the changed plan. Where it
differs from sections 1 to 8, section 9 stands.**

**Who does what (user, 2027-01-01).** The stuck-job fault (decision 2, build
step 1) is fixed from the Mac. The user plans to ask the Claude on Bigfoot to
build and schedule the rotation. No Mac session builds or schedules it. The
other decisions in section 8 are still open.

## 1. Recommendation

1. **Run one seventh of the farm tests each night from 22:00, shared out by
   measured minutes.** That is 15 to 17 guests (test systems) a night, and
   every guest once a week. Expect it to finish between about 22:50 and 00:10.
2. **First fix the fault that made the last full run so long.** One test job
   waited 8 hours for room on the RAM disk while five of the six hosts had nothing left to
   do. Without that fault, the whole farm list should fit in one night.
3. **Drive it from Bigfoot with a plain timer, not with Claude.** A night with
   no failure costs no tokens: you get one phone message.
4. **Leave out no QEMU guest because of passwords.** Scripts already type every
   password there.
5. **Keep the laptops out of the rotation.** They are what really takes 24
   hours or more. Most of their typing can go; section 6 says which.
6. **Still do a full run before a release.** A rotation tests a different
   version of the code each night, so it never proves one version on every
   system.

The main new parts are a small script that picks the night's guests, a stop
time, and a timer. The rest exists.

## 2. Where the time goes

### The farm needs about 4 hours, not 24

The best record is the full run on Bigfoot of 31 December: SweepTest2
`t2w-20261231T1624-089d`, its remainder `t2w-20270101T0140-b72a`, then
ImgTest2All `t2i-20270101T0209-da6f`. Times are UTC; add 1 hour for local time.

| Part | Test jobs | Job-minutes | From | To |
|---|---|---|---|---|
| SticTest2 and its gate layers | 108 | 306 | 16:25 | 17:48 |
| HoltTest2, all but one job | 129 | about 860 | 16:25 | 18:35 |
| GuestTest2 | 116 | 1,481 | 16:35 | 20:05 |
| **One HoltTest2 job, `ubuntu24-luks`** | 1 | 2 | **waited from about 17:25** | **01:37** |
| Remainder of the sweep | 7 | 6 | 01:40 | 02:08 |
| ImgTest2 and its 19 guests | 33 | 149 | 02:09 | 02:42 |

- The run took **10.3 hours**. For **5.5 of them** (20:05 to 01:35) no test ran.
- Without the stuck job it would have taken about 4.5 hours.
- GuestTest2's minutes include about 330 minutes of waiting for room.

**Why the job waited.** It needs 9 GB of RAM disk, which is all that Clementi
can ever give one job. From 19:57 no other test was running there, but 8.9 MB
of leftover files stayed on the RAM disk. The free room then rounded down to
8.9 GB, so the job never fitted. Clementi's SSD had over 200 GB free, but the
script chose between RAM disk and SSD only once, at the start. The job began
when those leftovers went, at 01:34.

### The longest single jobs

These are medians of up to five runs since 1 December, without waiting.

| Job | Minutes |
|---|---|
| `holt:qubes43` | 48 |
| `guest:slackware15-uefi` | 44 |
| `holt:garuda` | 40 |
| `holt:deepin25` | 27 |
| `holt:leap16+reformat-ext4` | 24 |
| `guest:mageia10-luks` | 22 |

No run can be shorter than its longest job. For a small night, that job sets
the finish time.

### What limits a run

| Limit | Finding |
|---|---|
| Memory | The main limit. Jobs queue for room on every host. |
| Longest job | 48 minutes. It matters only on small nights. |
| Start-up | 20 minutes is usual (bko-holt's own tests come first). It was 64 minutes on 27 December. |
| Disk space | Not a limit now. Chopin's `/bkoscratch` is 76% full, with 445 GB free. The others are 72% to 80% full. |
| Disk wear | HoltTest2 wrote 881 GB to the six SSDs in that full run. |
| Processor speed | Chopin and Cinqcent are still held to 2.8 GHz of 3.3. Chopin restarted at 06:47 today and is still held, so a restart alone did not clear it. |

### The laptops take the 24 hours

BackShot1All restores whole systems on three laptops, one after another on
each. Its own estimates, typing waits not counted:

| Laptop | Rows ready | Estimate | Rows that need typing |
|---|---|---|---|
| a100 | 40 | 20.5 h | 7 |
| x13 | 17 | 11.9 h | 6 |
| g3 | 10 | 10.3 h | 0 |

The run started on 31 December at 18:41 UTC (`20261231-184158`) was still going
after 14.6 hours. It had asked for a typed passphrase 30 times. Waiting for a
laptop to come back after a restart took about 9 hours, added over the three
laptops. Most of that is waiting for someone to type.

Repairs and repeat runs add more. On 27 and on 31 December the
ledger has several separate HoltTest2 runs in one day, many of them partial.

### Records used, and what is missing

- The t2 ledger of all six hosts, Bigfoot and both controllers: 15,264 rows
  without BackShot2.
- Run folders on the Mac and Bigfoot, the HoltTest2 queue logs on the hosts,
  and BackShot1All's journal.
- t2's own plans of today for the lists of guests and tests.
- Missing: any record of a real `t2 batch` run (neither controller has one), and
  any real night of about 16 guests. The night figures below are therefore
  simulated.

## 3. Which rotation

### What "testing an OS" means

The repo's lists hold **128 guests**. Of these, **113 can run now**; 15 are on
hold (`testvm/test2/holds.json`). Several guests can be one OS with different
disks: Debian 13 has five.

Testing a guest means all of its tests that exist:

- GuestTest2: does the guest update and boot cleanly? (108 guests)
- SticTest2: do restic-bko and rustic-bko keep every file property? (88 guests)
- HoltTest2: does a whole-machine restore boot and match? (124 tests, with
  variants)

Together that is **1,727 job-minutes**, a median of 13 minutes a guest. The
heaviest guest (`qubes43`) needs 63.

Some tests belong to no single OS. They get one night a week, the lightest:

- GateTest2, the code tests: only what is due.
- ImgTest2, the rescue images: only what is due.
- The seven `+rescue` tests, when the rescue program on the hosts is current.

### The comparison

I simulated each rotation with the measured minutes on the six hosts. On a full
run the simulation gave 3.1 hours where the real one took 3.7, so the times
below have 20% added. They also include 20 to 65 minutes of start-up.

| Rotation | Nights per cycle | Guests a night | Job-minutes a night | Hours a night | Expected finish |
|---|---|---|---|---|---|
| 12 a night, fixed | 10 | 12 (last night 5) | 97 to 255 | 0.6 to 2.2 | 22:35 to 00:10 |
| One seventh, by count | 7 | 17 (last night 11) | 165 to 334 | 0.7 to 2.2 | 22:40 to 00:10 |
| **One seventh, by minutes** | **7** | **15 to 17** | **246 to 247** | **0.8 to 2.2** | **22:50 to 00:10** |
| Everything in one night | 1 | 113 | 1,727 | 3.4 to 4.2 | 01:25 to 02:15 |

The last row needs the stuck-job fix, and about half an hour more for the
images.

Estimated average work per host per night, in job-minutes (the simulation runs
three jobs at once on Chopin and Cinqcent, two on the others):

| Rotation | Chopin | Cinqcent | Cage | Copland | Czerny | Clementi |
|---|---|---|---|---|---|---|
| 12 a night | 48 | 42 | 48 | 24 | 24 | 24 |
| One seventh, by count | 60 | 60 | 60 | 42 | 42 | 42 |
| One seventh, by minutes | 63 | 62 | 59 | 41 | 41 | 41 |

`testvm/hosts.json` confirms six default farm hosts, so 12 a night is 2 per
host. But a host finishes two guests in under an hour. Twelve a night is safe,
and leaves most of the night unused.

**Why one seventh by minutes:**

- Each night is the same size, so the finish time is easy to predict.
- A week matches GuestTest2's own rule, which wants each guest tried every 7
  days.
- Each night can mix Linux, BSD and other systems. A fault that affects every
  system then shows on the first night.

### How guests are picked

The ledger already records when each test last ran, so there is no separate list
to keep. Each night:

1. Take guests whose last failure has had a fix since, or whose own files
   changed.
2. Then take the guests tested **longest ago**, until the night's minutes are
   used up.
3. Keep a mix: at least one BSD or illumos guest, and at least one encrypted
   one.

**Do not use "oldest PASS first".** 32 guests have had no GuestTest2 PASS in
14 days, many because new log lines wait for a person to accept them. They
would come first every night and block the rest.

A code change to bko-holt makes almost every HoltTest2 result out of date
(117 of 148 today). "Changed" therefore cannot mean that, or every guest would
move up.

### The full HoltTest2 that is due

It is not started. If you approve the rotation, its first week would run every
HoltTest2 guest once. That does not replace a full run if you need one version
proved everywhere.

## 4. What can be reused

| Piece | What it does today | Use here |
|---|---|---|
| `t2 WORD GUEST...` | Runs named guests fresh, spread over the hosts | Runs the night's guests |
| t2's ledger | Records every result and time | Is the rotation's memory |
| `t2 batch` | Runs several words at once, resumes, gives a report of at most 120 lines | Runs the night |
| `farm-claim` | Lets one controller at a time use the farm | Taken before, released after |
| `pushover.sh` | Phone message; on the Mac and Bigfoot | Morning message |
| `SweepTest2`, `BkoTest2All` | Full runs | **Unchanged**, on request |
| Scheduled Claude tasks | Mac sync at 05:05 daily; fork rebase Monday 06:13; the weekly guest update is switched off | Not used; they cost tokens |

`t2 batch` has three gaps for this job:

- It refuses any checkout that is not on `main`. Bigfoot works on a branch.
- It has no stop time.
- It compares a night with the batch before. In a rotation that batch held
  other guests, so every failure would look new.

**Name.** You choose. My proposal is **NightOtter**. Others: NightTest2,
OtterWatch. No existing named run changes its meaning.

## 5. Running safely unattended

**Controller: Bigfoot.** It is always on and can run timers with nobody logged
in. The Mac sleeps with its lid closed, and a sleeping Mac starts nothing. The
night uses its own clean copy of the code, so it never touches another
session's work.

**Which version is tested.** The hosts hold a synced copy of the test scripts,
and the rules forbid syncing from a separate copy of the code. So at first the
night tests the version already on the hosts, if it is part of `main`. The
report says how many commits behind `main` that is. Decision 5 offers the
alternative.

| Situation | What happens |
|---|---|
| Another session holds the farm claim | Try at 22:00, 23:00, 00:00 and 01:00. Then skip the night and say so. The claim was held at 22:00 on two of the last four nights (28 and 31 December). Never use `--force`. |
| A night is missed or cut short | Nothing to repair. Guests not tested are still the longest ago, so they come next. |
| Stop time | Start nothing new after 03:30. At 04:30, tell its own t2 process to stop. Running jobs finish. This leaves room before the 05:05 sync. |
| Bigfoot restarts | The next night carries on or sets aside the unfinished run, then goes on. |
| The code changes during a cycle | Each result names the version it tested. The report shows how many guests passed on a version older than the newest bko-holt change. |
| Disk space | t2 already refuses a host with under 80 GB free. The report warns below 150 GB. |
| Memory | The normal reservations only. No overcommit and no tuning. |
| Disk wear | About 126 GB a night over six SSDs: the same in a week as one full run. Full runs on top add to that. |
| BackShot1All is running from Bigfoot | The night may run beside it, but does no sync. |
| Broken farm | t2's own rule stops the run after a few faults of the test system itself. |

**Morning report.** One phone message, and a file of at most 30 lines on
Bigfoot:

- guests tested, passed and failed, and the finish time;
- each new failure, in one line;
- failures already known, as a count;
- log lines waiting for you, as a count, not as failures;
- where the cycle stands, and anything skipped.

The log-line count matters. In the full run, 36 of GuestTest2's 48 failure
records were only new log lines to accept.

**Who looks at failures, and the token cost.**

- A night with no new failure: no Claude, no tokens.
- A night with new failures: you start one session when you want. It follows
  `BATCH.md`: one report, then at most 10 short log extracts.
- No session starts by itself, and nothing is fixed at night.

## 6. Passwords

### QEMU guests: nothing to exclude

The table lists every guest that asks for a password or passphrase. Where a
prompt appears, a script types the same characters at the same prompt as a
person would. So the restore is unchanged and the test proves as much.

| Guests | Why typing is needed | Who types now | Verdict |
|---|---|---|---|
| `debian13-stack`, `debian13-hostile`, `elementary8-luks`, `ubuntu24-luks`, `ubuntu26-luks`, `mageia10-luks`, `pikaos4-luks`, `ultramarine45` | Linux asks for the disk passphrase at boot | `console-boot.py`, on the serial console | Automated |
| `pearos2611`, `guix15-luks`, `guix15-lvm` | GRUB asks, before Linux starts | `console-boot.py` | Automated |
| `freebsd15-geli`, `freebsd15-geli-bios`, `freebsd15-geli-ufs` | FreeBSD's loader asks | `console-boot.py` | Automated |
| `openbsd8-crypt` | OpenBSD's boot loader asks | `console-boot.py` | Automated |
| `ubuntu26-zfsmirror`, `void-zbm-enc` | ZFS or ZFSBootMenu asks | Console scripts | Automated |
| `omarchy`, `deepin25` | A graphical prompt asks | `type-luks-passphrase.py`, through QEMU's keyboard | Automated |
| `qubes43` | Its disk is encrypted | The harness passes the passphrase; the disk is checked without booting it | Automated |
| `aeon`, `gnomeos51-tpm` | Unlocked by a security chip; a recovery key after a restore | A virtual chip; a script types the key | Automated |
| The seven `+rescue` tests | bko-rescue asks questions on a console | `rescue-drive.py` | Automated |
| `debian14`, `kubuntu2604`, `lubuntu2604`, `openkylin`, `peppermint`, `sparky` | As above | The same scripts | Automated, but on hold for other reasons |
| `debian13-hostile-l2`, `freebsd15-geli-bootpool`, `kdelinux-luks`, `linuxlite82` | As above | The same scripts | Automated, but not in Test2's lists; run by hand |

Evidence: every guest in the first eight rows that has a HoltTest2 passed it on
31 December, with nobody typing. `openbsd8-crypt` and `aeon` have no HoltTest2;
their SticTest2 passed that day.

### Laptops: BackShot1 rows

These are not farm tests. **A run erases the laptop's disk, so each run needs
your OK, whatever is automated here.**

"Saved backup" below means: the backup of that system already contains the
setting that reads the passphrase from the key file on the rescue stick. A
restore of it then starts by itself. I checked that record for every row marked
so.

**Group 1: can be automated now. Use the saved backup instead of installing the
OS again.**

| Row | Why it needs typing today |
|---|---|
| `bs-kubuntu`, `bs-mint27`, `bs-xubuntu` (waiting) | First start after the install, before the key setting exists |
| `bs-lubuntu`, `bs-mx`, `bs-lmde7`, `bs-openkylin` (waiting) | The same |
| `bs-alma`, `bs-centos`, `bs-ultramarine`, `bs-nobara` (all waiting for a laptop) | The same. Nobara already has two such rows. |
| `lib-ubuntu2610-zfs` | The old backup has no key setting. Last night's run made one that has (`ubuntu-26.10-20261231-190506`). |

- What is lost: the OS installer is not tested again. It is not BackOtter's code.
- What stays: the restore and its checks are the same.
- Size: small. It changes rows in `rows.json`, with no new code. `bs-kubuntu`'s
  backup must first be copied from the old drive's copy on Bigfoot.
- Without typing, the four g3 rows could go back to g3.

**Group 2: needs work.**

| Row | Why it needs typing | What it would take |
|---|---|---|
| `lib-kaos-x13` | Its start-up system asks; the boot loader is Limine | Small to medium: the method for Gentoo and Void exists, but only for GRUB |
| `lib-alpine-luks` | Alpine's start-up system reads a key only from inside itself | Medium: a small added script that fetches the key from the stick |
| `lib-vanilla-x13` | Vanilla OS's own start-up script asks for `/var` | Medium: a change inside its two-system layout, which updates can undo |
| `bs-rhel` (waiting) | First start after the install | Small once it has run once; it also needs your Red Hat download |
| FreeBSD `bsd-zfs-bootpool-geli` (run by hand) | First start after the install | Small: use its saved backup `freebsd-15.2-20261219-083232`, whose full run restarted untyped (the README's record; I did not open the backup) |

For the first three, a restored system would start by the key file and not by a
typed passphrase. That proves a little less: nobody would see the typed prompt
work. Keep one typed run of each before a release.

**Group 3: needs a person, or a device that acts as a keyboard.**

| Row | Prompts at each start |
|---|---|
| `lib-manjaro-cryptodisk` | 2 |
| `bs-pearos`, `lib-nitrux-x13`, `bs-parrot` | 1 |
| `bs-peppermint`, `bs-sparky` (waiting) | 1 |
| `lib-linuxlite-g3` (waiting) | 3 |
| `bs-openmamba` (waiting) | 2 |
| `bs-mocaccino`, `bs-openmandriva`, `bs-q4os` (waiting) | Not recorded yet; GRUB asks |
| FreeBSD `bsd-zfs-geli` (run by hand) | 1 at each of 3 starts |

Here the boot loader asks before any system starts, so no setting inside the
system can answer. Guix has a method that replaces GRUB's own file. **I advise
against copying it here.** It would replace the boot loader the test is meant
to check, so the test would prove less.

A small USB device that acts as a keyboard is the honest answer. It types what
a person types, so neither the restore nor the proof changes. The driver
already announces each prompt (`NEED-PASSPHRASE`), which could trigger it.

- Needed: one device per laptop, a small program, and a trial of each prompt.
- Size: medium, plus hardware. I have not priced it.
- Risks: it types blind unless it can also see the screen, and the device holds
  the test passphrase. Use it on test laptops only.

**After group 1**, typing would remain on the a100 for 3 rows (Manjaro, Alpine,
Parrot) and on the x13 for 4 (Vanilla, KaOS, pearOS, Nitrux). Today it is 7
and 6.

## 7. Build steps, in order

"Small" is under about 100 lines with tests, "medium" about 100 to 300.

| # | Step | Size | Needs |
|---|---|---|---|
| 1 | Stuck jobs: a job that has waited 30 minutes for the RAM disk goes back to the queue if the SSD has room, and then works there. Done from the Mac (`ht1-queue.sh`). | Small | Approved |
| 2 | `t2 batch`: accept a clean copy at a commit of `main`; add a stop time | Small to medium | Decision 1 |
| 3 | The picker: read the ledger, choose the guests, write the night's batch file; a `plan` mode that starts nothing | Medium | Decisions 1, 3 |
| 4 | The report: compare each test with its own last result; count log lines apart; phone message | Small | Step 2 |
| 5 | The night script on Bigfoot: claim, run, stop, release | Small | Steps 2 to 4 |
| 6 | One trial evening with you present, 12 guests, started by hand | None | Your OK |
| 7 | Switch on the timer; after 7 nights, compare real times with section 3 | Small | Your OK |
| 8 | Separate: swap the group 1 laptop rows | Small | Decision 7 |
| 9 | Separate: try one keyboard device on one laptop | Medium | Decision 8 |

Steps 1 and 8 help even if you reject the rotation. Step 1 changes the queue
script, so t2 will first rerun a few check guests, as it does for any such
change.

## 8. Decisions for you

1. **Which rotation?** Recommended: one seventh a night, by minutes. The
   alternatives are 12 a night (a 10-night cycle), or everything in one night
   once a week.
2. **Fix the stuck-job fault first, whatever you decide on the rest?**
   **Answer (user, 2027-01-01): yes, fix it first.**
3. **Use "tested longest ago" as the order, with fixed and changed guests moved
   up?** Recommended: yes.
4. **Drive it from Bigfoot, with a timer and no Claude, from 22:00 to 04:30?**
   Recommended: yes.
5. **Which version should it test?** Recommended: for the first two weeks, the
   version already on the hosts. Later you could allow a nightly sync to the
   newest `main`; that needs a change to the sync rule in `CLAUDE.md`.
6. **What is it called?** Recommended: NightOtter.
7. **Replace the group 1 laptop rows by their saved backups?** Recommended: yes,
   and install those systems afresh only when you ask for it.
8. **Try a USB keyboard device on one laptop?** Recommended: yes, but after the
   rotation works. Until then those rows need you.
9. **Keep a full run before each release?** Recommended: yes.

## 9. The user's decisions, and the plan as built

All decided by the user on 2027-01-01.

### Answers to section 8

1. One seventh of the guests each night, shared out by measured minutes.
2. The stuck-job fix is done from the Mac (`3e9e7d2d8`).
3. Order: tested longest ago first. Guests whose failure has been fixed since,
   or whose own files changed, move up. Never "oldest PASS first". A general
   bko-holt change does not count as "changed".
4. Bigfoot drives it with a systemd user timer, without Claude: start at 22:00
   local time, nothing new after 03:30, a stop of its own t2 runs at 04:30.
   (As built, a SIGINT: a TERM ends a GuestTest2 or SticTest2 run at once and
   leaves its `drive.py` going.  `testvm/test2/BATCH.md`, "A stop time".)
5. The night tests the version on the hosts, if it is part of `main`, and never
   runs `sync-hosts.sh`. The report says how many commits behind it is.
6. The name is NightOtter.
7. and 8. The laptop rows and the USB keyboard are not part of this.
9. A full run before a release stays, started only when the user asks.

### What changed afterwards: updates, binaries and images

The user wants the guests, the bko* programs and the rescue images kept up to
date. Doing all of it every day was rejected, for these reasons:

- A full update round is estimated at 5.5 hours for 98 guests.
- 58 versions published on 2026-12-14 took 143 GiB. At that rate 98 guests need
  about 240 GiB. Chopin had about 224 GiB above its 200 GiB floor.
- If the programs change each night, no version is ever tested on every guest.
- A rescue image is someone's last resort, so it carries tested programs only.

So the plan is:

| When | What | Driven by |
|---|---|---|
| Every night | Update that night's guests, boot them, publish them, then test them | NightOtter, no Claude |
| Every morning | The report also says whether the programs and images are behind `main` | NightOtter, no Claude |
| Every Sunday | Sync the hosts, build one set of programs, test it, then build and test the images from it | A procedure of its own: `docs/nightotter-weekly.md` |
| Every Monday | Report new restic, rustic and rustic_core releases, with advice | `fork-release-report` |

Nothing goes public without the user's approval.

### The order of a night

Commands, setup and the times: `testvm/nightotter/README.md`.

1. Check the hosts' version. Take the farm claim. Check for an unfinished run of
   another session, and fetch the results of an unfinished night of its own. If
   that fails, the night is blocked, and later nights leave that run alone, so that
   t2's 12-hour rule can set it aside.
2. **Publish** what an earlier night merged and booted too late to publish, for at
   most 30 minutes, by the rules of step 5.
3. **Update** the night's guests (`GuestTest2 update GUEST...`, `--allow-update`), but
   only those that can be published afterwards (see "Open").
   The round refuses while another Test2 run is unfinished, so it runs alone.
   It needs a `--try` PASS within 7 days. A guest without one is first tried.
   If that gives no PASS, the guest is not updated but is still tested.
   (A round that names its guests doesn't check the 7 days itself: NightOtter
   asks the plan of the round without names, which does.)
4. **Boot check** (`GuestTest2 GUEST...`) of the merged guests: a merged guest
   has not booted yet. On Chopin only: the other hosts don't have the merged
   version yet.
5. **Publish** the ones that pass, by name, on Chopin, and relink the caches.
   The other hosts take guests from the published store, so without this they
   would test the old version. Never `--changed`: it would also publish guests
   that are on hold. Never a guest on hold, or one the store has not had before.
   When the store has no room (exit 4), publishing stops and the report says so.
   Exit 0 is no proof: the store's list must say that the new version is the latest.
   Publishing ends at 02:15 and relinking at 02:45, so the tests keep their time.
6. **Test** the night's guests (SticTest2, HoltTest2, and GuestTest2 of those
   that weren't booted in step 4).
7. Copy the published versions from Chopin to Bigfoot. This is limited to 00:30 to
   07:30.
8. Release the claim, write the report, send the message.

If the time runs out, the tests come before the updates: an update that could
not end by 01:00 is not started.

Holds are the union of two files: `holds.json` of the hosts' version, and the one
of `origin/main`. Without both, the night is skipped.

### Corrected after the review of 2027-01-01

An independent review found faults before the first night. What changed in the
behaviour:

- NightOtter refreshes and releases only the claim that its own take got
  (`farm-claim --if-started --if-purpose`). Bigfoot's sessions share one label.
- A night whose tests t2 refused is not "done". The refused part is tried once more,
  without the hosts that the refusal names.
- "Merged, but not published" comes from the ledger and the store's list, in every
  report until it is resolved.
- GateTest2, ImgTest2 and the +rescue tests have a week each. Only NightOtter's own
  runs count, because other sessions run them nearly every day.
- A night stopped by hand is final. Only a restart or a crash lets it go on.

A second check found seven more points. What changed:

- One bad host no longer stops a whole step: t2 batch's refusal names it, and the step
  runs without it. Updates that were refused make the night not "done" too, and so do a
  batch that hasn't ended and tests for which there was no time.
- The outcome and the debt of a report are saved together. A report that is still owed
  comes with the next start.
- A batch of NightOtter's that outlives its night keeps the claim, and the next start
  waits for it. Runs by hand are systemd units too, so this should be rare.
- Extras that are refused or lost count as a turn after two nights.

### Corrected while building

- **Old guest versions are removed already.** This section said that nothing is
  removed until the user approves a rule. But since 2026-12-01 vm-store has one
  (`testvm/store/README.md`): Chopin and the other hosts keep a guest's latest
  version only, once Bigfoot has it. So a week's updates add much less than 240 GiB
  there, if the copy to Bigfoot succeeds each night. Bigfoot itself keeps every
  version, so that is where the space goes.

### Open

- **Guests whose latest version didn't come from an update.** 17 guests on 2027-01-02
  that t2 would otherwise update (their latest version begins with `i`). An update of such a guest is published, but
  the store keeps the old version as the latest, so no other host would get it. They are
  tested, but not updated, until the user decides on `--set-latest`.
- **Publishing a guest whose boot check only waits for log lines** (TO-CLASS). Off until
  the user decides: `PUBLISH_TO_CLASS` in `testvm/nightotter/nolib/night.py`. In the
  ledger, the first test after a merge was a PASS for 58 merges and TO-CLASS for 56. So
  with the setting off, about half of the merged guests would stay unpublished.
- **Merged, but not published.** When the boot check of a merged guest fails, or the
  store is full, Chopin has another version of that guest than the store and the other
  hosts. Nothing undoes that merge. Each report names the guest until it is resolved.
- **The +rescue tests** need a `rescue-bin` built from the commit that is tested. So
  they can run only after the Sunday procedure has built one from the commit it
  synced, and until the next sync.
