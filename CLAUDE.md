# BackOtter: rules for Claude sessions

These rules apply to every Claude account and every machine that works on this
repo or drives the test farm. Named procedures are in docs/ (OtterGrind1:
docs/ottergrind1.md; a new controller machine: docs/ottergrind1-setup.md).

## Repo and git
- The main machine is the user's Mac (farm-claim label `mac-main`). There,
  work on `main` and commit there; do not create your own branches or
  worktree branches, except an OS branch (see "OS branches"). Any other machine, for any work, works on a branch and
  never commits to `main` (see "Two controllers"); Bigfoot may also merge
  branches into `main` (see "Merging on Bigfoot" below). If you cannot tell which
  machine you are on, ask. The forks (restic, rustic, rustic_core) commit on
  their branch `backotter` (main machine, and Bigfoot: see "Fork commits on
  Bigfoot" below).
- gmkthree (user, 2026-12-29) is for code audits only. It is not a farm host or
  a controller: it never drives the farm, runs sync-hosts or takes the farm
  claim. It commits only on its own branches, never on `main` or the forks'
  `backotter`. Heavy builds and tests there run in `bko.slice` (4 GB, 2 cores),
  since the machine also runs Plex and Samba.
  It may log in to the six farm hosts (user, same day) for its own builds and
  code tests: spread them with `testvm/pick-host --reserve`, start `holt-warm`
  tags with `gmkthree-`, and keep to "Farm etiquette". No t2 runs from there.
  It may ask Bigfoot to run farm tests (user, 2026-12-30), with
  `testvm/bigfoot` or a Claude session on Bigfoot over SSH; Bigfoot is then the
  controller, and its rules here hold. It has a full login there (`ssh
  bigfoot`), for that only: never touch Bigfoot's pools or other services, and
  leave farm-wide runs and image work to a Claude session on Bigfoot.
- Push when you think it's appropriate, without asking (user, 2026-12-25), in
  accordance with the best practices at
  https://gitmore.io/resources/checklists/git-workflow-standards-checklist
  Here that means:
  - Push finished commits soon, and any branch with new commits at least daily.
    A commit of unfinished work says WIP.
  - Before pushing `main` or a fork's `backotter`: fetch, merge what is new, and
    have the tests of what changed pass. A push takes every commit on the
    branch, other sessions' too: look at `git log origin/main..main` first.
  - Never push secrets (the forks are public). Read the staged diff before
    committing; if a secret gets out, tell the user at once so it's revoked.
  - Never force-push `main` or a branch that others use, and never rewrite pushed
    commits. A fork's `backotter`, rebased onto a release, is force-pushed only
    when the user asks. On a branch of your own: `--force-with-lease`.
  - Where the checklist and this file differ, this file stands: commits go
    straight on `main` on the main machine, with no pull requests, and merges
    are `--no-ff`. A named procedure's own limits on pushing stand too.
  - A second controller pushes only its own `og1/<YYYYMMDD>`, `og2/<YYYYMMDD>`
    or `rg1/<YYYYMMDD>` branch and the branches its sessions made (`fix/...`,
    `feat/...`, `os/...`), never with `--force`, and never `main`, except
    Bigfoot's merges.
- Merging on Bigfoot (user, 2026-12-26): Claude on Bigfoot may merge finished
  branches into `main` and push `main`. Only merges (`--no-ff`): its own
  commits still go on its branch. The push rules above hold: fetch first, and
  have the tests of what changed pass.
  - Merge in a separate worktree at `origin/main`, never by switching the
    shared checkout to `main`.
  - If the push is refused because `main` moved, fetch and merge again; never
    force it.
  - A conflict: resolve it only with the user, or `git merge --abort`.
  - What a branch needs before it merges (the OS gate, the user's approval of
    restore output, a named procedure's own OK) is unchanged.
- Fork commits on Bigfoot (user, 2026-12-26): Claude on Bigfoot may commit to the
  forks (`~/git/rustic_core`, `~/git/rustic`, `~/git/restic`) on their branch
  `backotter`, and push it. The rules for the forks and for pushing hold as on
  the main machine, and:
  - Fetch first, and start only from a clean fork that is level with
    `origin/backotter`. If the push is refused because it moved, fetch and
    rebase your own unpushed commits; never force it.
  - Before the push: a separate review, the fork's tests of what changed, and,
    for restore output, the user's approval.
  - Order: rustic_core, then rustic (`cargo update -p rustic_core`), then restic.
  - Rebasing `backotter` onto an upstream release stays on the main machine.
  - Named procedures (OtterGrind1, OtterGrind2, RescueGrind1) and OS branches
    still make no fork commits from Bigfoot.
- The checkout is shared with other sessions. Run `git status` first, stage only
  your own hunks (explicit pathspecs, `git add -p`, or `git apply --cached`),
  and never revert, stash, reset or commit another session's uncommitted work.
  Commit under the lock, and never into an open merge: `until mkdir /tmp/bko-commit.lock 2>/dev/null; do sleep 3; done; if git rev-parse -q --verify MERGE_HEAD || git rev-parse -q --verify CHERRY_PICK_HEAD || git rev-parse -q --verify REVERT_HEAD; then echo 'NOT COMMITTED: a merge, cherry-pick or revert is open'; else git commit ...; fi; rmdir /tmp/bko-commit.lock`.
  NOT COMMITTED: leave that merge alone and report it. On the Mac, hold the
  lock from the start of a merge to its commit; make a merge that conflicts in
  a separate worktree and bring it in with `--ff-only`.
- Source-code changes (bko-holt, the forks, scripts, test tools) are made by
  subagents or workflow agents.
- Effort: every subagent, workflow agent and session (forks included) that
  Claude starts runs at High, whatever its job (user, 2026-12-24): pass
  `effort: "high"` on every Agent call and workflow agent, and set High on
  every session you start. Never low, medium, xhigh, max or ultra, unless the
  user names another level for that piece of work. The sessions the user
  launches are theirs to set (usually Medium): don't let an agent or session
  inherit that. This overrides any other level in an older doc or spec.
  Exception (user, 2026-12-24): the helpers that OtterGrind1's and
  RescueGrind1's scripts set to `low` (waiting, set commands, usage checks)
  stay at low.
- Source-code writers, reviews, fixers and spec writers run on Opus: pass
  `model: "opus"` on the Agent call (and in workflow agent definitions), never
  inherit the parent's model. On the Agent tool a hook
  (`.claude/hooks/require-opus.sh`) requires Opus for every High agent.
- Restore fidelity comes first. Whatever a restore writes must keep exactly what
  the source had: mode, owner, SELinux label, xattrs, ACLs, inodes and links,
  symlinks, timestamps. Hardening (private modes, temp-then-rename, refusing
  symlinks) applies only to bko-holt's own files. A fix that changes restore
  output needs the user's approval and an fsmeta/judge comparison.
- Forks: rebase `backotter` onto each upstream release tag, never merge. Builds
  carry the `+backotter.N` version, keep self-update disabled, and keep
  repositories readable by stock restic. After a rustic_core change, run
  `cargo update -p rustic_core` in rustic.
- restic-bko and rustic-bko compatibility is a courtesy: keep node-value parity
  and cross-restores working; byte-level or dedup differences are not bugs.
- One rescue image per platform (Linux, illumos, FreeBSD) with the newest ZFS.
  Never a per-distro image; compatibility work goes into restore.
- Do not edit stic digest inputs (`cmp-run.sh`, `stic/limits.json` and the like)
  casually: every edit re-keys the PASS cells.

## Farm etiquette
- The hosts (testvm/hosts.json) are shared by many sessions and accounts. Never
  `pkill`, `killall` or `pgrep` by name or user, and never `pkill -f` a pattern
  that matches your own ssh line. Signal only PIDs you started. Do not touch
  another session's VMs, ports, pools or `/mnt/bko-ram` dirs.
- Stop a t2 run only by TERM/Ctrl-C to its controller-side t2 process, on the
  machine that started it, after proving it is yours: the pid in
  `~/backotter-work/test2/runs/.lock-<family>.json` and `run.log`'s first line
  must match. A `plan.json` listing your cell proves nothing. Never kill a run's
  host processes or `rm -rf` its dirs.
- `testvm/sync-hosts.sh` runs only from the primary checkout on `main` (a
  second controller: on its `og1/`, `og2/` or `rg1/` branch), never from a worktree, never with
  testvm/ or stick/ dirty, only while no t2 run of yours is live, and, while a
  farm claim is live, only by its holder: it asks the claim itself and refuses
  otherwise (`SYNC_HOSTS_IGNORE_CLAIM=1` is the user's override only). Always
  name the hosts; a bare `sync-hosts.sh` also syncs bigfoot. The last sync
  wins: a controller that takes the claim syncs its own head before it runs.
  It refuses uncommitted files in testvm/ or stick/ and names them
  (`SYNC_HOSTS_IGNORE_DIRTY=1` is the user's override only). A host that fails
  with "run it again" has no commit stamp: sync it again before any run there.
  To test other work, rsync it to `~/backotter-work/<name>-wt` on a host and run
  from there.
- Spread jobs with `testvm/pick-host --reserve D M --guest G`; never default to
  chopin+cinqcent and never route around the small hosts' ceilings.
- Heavy test work goes in `/mnt/bko-ram` under `cmp-run.sh --reserve D M` (as
  `m`, not root), with `WEAR_TAG=FAMILY:RUN[:CELL]`. A pass deletes the bulk; a
  failure's state moves to `/bkoscratch`.
- No admission overcommit or memory-risky tuning in unattended or scheduled
  runs; only live with the user.
- Every `apt-get install` gets `-y`.
- Refresh guests by updating them (`vm-update --ship GUEST` on a cache host;
  Chopin commits and publishes), never by copying images. sculpt2610 uses
  `testvm/sculpt-update`, never vm-update. Do not vm-update redox. Leave
  haiku6*, freebsd15-builder, iso and old alone.
- Only Chopin talks to Bigfoot (the image store). Never run guests from Bigfoot,
  never put a farm cache there, never touch its pools or the vm-store master.
  A controller machine needs no access to Bigfoot. Exception (user, 2026-12-08):
  Bigfoot itself may be the second controller (`linux-og`). As a controller it
  only drives the farm over ssh; the rules above still hold for it.
  Exception (user, 2026-12-13): the ZFS dataset `DantePool/backotter-backshots`
  (`/media/DantePool/backotter-backshots`, owner m) is BackShot1's network
  backup store (its REST server), for every testbed.
  Use only that dataset; never touch DantePool's other datasets.
  Exception (user, 2026-12-27): the five `-arm64` guests may run on Bigfoot,
  in `bko.slice`, by `testvm/arm64/a6-run.sh` or by a t2 run that names
  `--hosts bigfoot`; never another guest, never in a batch or by default.
- The testbeds x13, a100 and g3 each have a USB keyboard that is driven over WiFi
  (a Raspberry Pi: `root@x13keyboard.local` and so on), for keys where SSH can't
  reach: firmware, boot menus, passphrase prompts.  Read docs/usb-keyboards.md
  before you use one: the keys go to a real PC, perhaps in another session's test.
  Any test that needs typing on a testbed uses that testbed's own keyboard (user,
  2027-01-02): `x13keyboard` for x13, `g3keyboard` for g3, `a100keyboard` for
  a100.  Hold the testbed's claim, and run `usbkbd status` on its Pi before the
  test starts.  For a disk passphrase let BackShot1 type (`bs1-all` does so by
  itself; by hand `BS1_TYPE_KEY=drive`).  Ask a person to type only if the Pi
  can't: say why.
- Choubox is no longer a farm host (user, 2026-12-13): it is the BackShot1
  testbed `g3`, renamed that day, a disabled row under its old name in
  testvm/hosts.json. The user approved wiping it, its data saved on Bigfoot.
- Never attach images with raw `qemu-nbd`: take `/run/lock/backotter-nbd.lock`
  or use `vm-mount`. One compare.py at a time. Wrap ssh to a slirp guest in
  `timeout`. Wait on exit files, not `pgrep -f`.
- Never bind the host's `/dev` into a chroot that upgrades systemd.
- Choose disks by serial; NVMe names swap at boot.
- Bulky leftovers must fall under `testvm/janitor-rules.tsv`; add new record
  dirs there.
- Scratch folders (user, 2026-12-27): delete build folders (`target`) and copies
  of the repo or test images from your scratchpad as soon as the review or test
  that needed them ends. Keep only small logs and scripts.

## Testing
- Test loops exist to debug: every FAIL, HARNESS or flake gets a High-effort
  fixer at once, grouped by cause. Not fixed: bugs in another session's
  uncommitted work, and items needing the user (report those).
  Exception (user, 2027-01-01): in automated nightly tests (NightOtter,
  docs/design/nightly-rotation.md) nothing is fixed at night and no Claude
  session or fixer starts by itself. The night's report lists the failures;
  they are fixed when the user asks.
- Token cuts: never read a whole log, console or report (grep, tail, jq);
  fixers commit after unit and local checks and never start or wait for farm
  reruns; adversarial review only for changes to `holt/src`, the forks or
  restore output; light models for start, classify and lines-review agents.
- Pass `--harness-stop 4` on loop runs and resumes; a freeze uses the policy
  value (no flag). Name every host with `--hosts` when a non-default host
  should take part.
- Use `testvm/holt-warm test TAG` for holt cargo tests (one tag per concurrent
  user). Run the test suite once (the fixer, not the reviewer). Keep
  `t2 self-test` green.
- Long workflows: watch them with `testvm/compare/wfwatch.sh RUN_DIR 20` and
  resume on STALL; an interrupt kills the session's workflows, so check and
  resume them afterwards. Retest only the affected cells.
- Never SendMessage a running workflow agent (it forks a duplicate); steer it
  through files or its next prompt.
- In a series of restore tests, runs that need a person at the keyboard or a
  console go first.  A testbed's USB keyboard does the typing where it can (see
  "Farm etiquette"); those runs need not go first.

## Two controllers
- A controller is the machine whose t2 drives the farm. t2's locks and run dirs
  (`~/backotter-work/test2/runs`) are local to it, so two controllers cannot see
  each other's runs.
- Controllers so far: the user's Mac (`mac-main`, commits on main) and Bigfoot
  (`linux-og`, user m, works on `og1/<YYYYMMDD>` (OtterGrind1),
  `og2/<YYYYMMDD>` (OtterGrind2) or `rg1/<YYYYMMDD>` (RescueGrind1; user,
  2026-12-20) branches).
- Only one OtterGrind1 or OtterGrind2, or any other farm-wide run (BkoTest2All, SweepTest2,
  HoltTest2All, a `t2 batch`, a sync-hosts round), at a time, on either
  machine, scheduled tasks included. The farm claim enforces it:
  `testvm/ottergrind/farm-claim take|refresh|release|show --owner LABEL`
  (one JSON file on Chopin). Take it before such a run, refresh it while the
  run lives, release it after. Always give `--purpose`: a take is refused while
  this machine's own claim stands for another purpose, since it may be another
  session's. Release only a claim that your own take got. Never `--force` another owner's claim; that is
  the user's call. Each machine has its own label (the claim also records a
  per-machine id, so a copied label is refused) and exports it as
  `FARM_CLAIM_OWNER` in the shell that starts Claude Code.
- The claim is advisory: plain t2 words do not read it; sync-hosts.sh does.
  Before a second controller's run, the user makes sure the main machine has
  no farm-wide run or scheduled farm task in the window (the second account
  cannot see the main machine's schedule).
- Nightly and weekly scheduled items run on Bigfoot only (user, 2027-01-01).
  The Mac has none: the user deleted them, and no session there makes new ones.
  So a scheduled run on Bigfoot needs no check by the user beforehand; it takes
  the farm claim if it uses the farm, and waits or skips if the claim is held.
  A farm-wide run started by hand on the Mac must take the claim, as above.
- BackShot1's testbeds have a claim each, apart from the farm claim:
  `backshot1`, `bs1-all` and `bs1-d7` take it on Chopin by themselves, right
  after the local lock, and a step is refused while another controller has it
  (`backshot1 --on x13 claim show`). It lasts 12 h after the last step; hand a
  testbed over sooner with `backshot1 --on x13 claim release`.
  `BS1_IGNORE_CLAIM=1` (Chopin unreachable) and
  `farm-claim take|release --testbed SERIAL --force` are the user's alone. A
  checkout from before the claim, and scripts started by hand on the machine,
  bypass it: merge `origin/main` before driving a testbed.
- The main machine's sessions keep committing on `main`. The second machine
  works on a branch `og1/<YYYYMMDD>`, `og2/<YYYYMMDD>` or `rg1/<YYYYMMDD>` cut from `origin/main`, merges
  `origin/main` into it at each cycle start (clean merges only), pushes that
  branch to origin after each commit, and the main machine or Bigfoot merges
  it back (docs/ottergrind1.md "Two controllers"). The second machine makes no fork
  commits in these runs, no `vm-store publish` and adds no guests; those go to the report.
- holt-warm tags start with the claim label (warm dirs live on the hosts).
- Accepted guest lines and controller ledger rows move between controllers
  only with `testvm/ottergrind/merge-controller-state` (a union, never a copy
  over), with the user's OK.
- Before a run on any controller: `testvm/ottergrind/preflight --owner LABEL`.
- Rescue images (IMG; user, 2026-12-12): Bigfoot (`linux-og`) is the image
  controller, not the Mac. Image rounds (`img-round.sh`), the holt-bin,
  bko-bin and rescue-bin refreshes and promotions that feed them
  (`img-refresh-holt.sh`, `img-refresh-rescue.sh`, `promote-bins.sh`),
  ImgTest2/ImgTest2All and `img-publish.sh` run from Bigfoot, under its farm
  claim; the Mac runs none of them. "On the Mac" in those scripts' comments
  and in img-speed.md now means Bigfoot. Each still needs the user's say-so.
  A round builds from Bigfoot's branch head with `origin/main` merged in
  (clean) and pushed first, so the images name a commit that is on origin;
  sync-hosts from that head while holding the claim. The ledger rows
  img-round and img-publish read (C4) are Bigfoot's; Mac rows move only with
  `merge-controller-state` and the user's OK. Every t2 run of a round
  (HoltTest2, SticTest2, ImgTest2All and their prerequisites) runs from the
  clean worktree `~/backotter-work/loop-wt`, checked out (detached) at the
  branch head, never from the shared checkout: a PASS from a copy with
  another session's uncommitted files doesn't count for ImgTest2 or C4
  (the committed rule). Copy the bin round to every host t2 will use
  (`build-round.sh --dist-only`, for a host that built none of it) before
  SticTest2.
- Procedure: docs/ottergrind1.md. Setup of a new controller:
  docs/ottergrind1-setup.md.

## OS branches
- A new Linux OS for bko-holt's supported list is developed on its own branch
  `os/<name>` (e.g. `os/mocaccino`), in its own worktree
  `~/git/backotter-os-<name>`, on any machine, only when the user's prompt
  says so and names the base. Procedure, gate and the session prompt:
  docs/os-branches.md (user, 2026-12-12).
- An OS branch commits only to itself (never `main`, `og1/*`, `og2/*`, `rg1/*`, never
  the forks), merges `origin/main` in at each day's start (clean merges
  only), and is pushed by the push rule in "Repo and git". It never runs
  `testvm/sync-hosts.sh`, takes the farm claim, publishes images or adds
  guests; it tests from a `~/backotter-work/<name>-wt` copy.
- It merges when the OS passes the gate in docs/os-branches.md; the main
  machine or Bigfoot merges it into `main` (`--no-ff`) and deletes it.

## Rust version
- The minimum is Rust 1.95 (user, 2026-12-28), for every bko* program (bko-holt,
  bko-backup, bko-rescue, bko-mondo) and the rustic forks: rustic_core 0.15.0
  needs it. Going above 1.95 is the user's decision.
- Every release build has the flag against Rust issue 164297 (a fault that
  silently makes wrong code): docs/rust-fault-164297.md.

## Naming
- BackOtter abbreviates to `bko`/`BKO` (restic-bko, BKO-CHECK), never `bo`/`BO`.
- Rescue images are IMG (`.img`, `backotter-live-<platform>-<version>-<arch>.img`,
  built by `stick/make-img.sh`). "ISO" means only real ISOs.
- Named procedures (OtterGrind1, BkoTest2All, SticTest1, GuestTest1, HoltTest1*,
  CarpetBeater, BackShot*) mean their defined runs. Do not widen SweepTest2.
  Exception (user, 2026-12-08): after OtterGrind2's first run, its `rescue`
  and `og2:replay` gate layers join GateTest2 and SweepTest2.
  Exception (user, 2026-12-27): SweepTest2, and so BkoTest2All, also runs
  HoltTest2's seven `+rescue` tests (about 65 guest-minutes); not the `+json` ones.
- BackShot1's testbeds are a100 (once "thinkpad"), x13 and g3 (once
  "choubox"). A run is asked for as "Run BackShot1 on x13" (user, 2026-12-13);
  with no testbed named, ask which, never assume one. Naming it is the user's
  OK to erase that machine's internal disk, for that one run. Stop and ask at
  anything unexpected: data that doesn't look like a test install, or another
  session using the machine. A request that names an OS or layout:
  testvm/realworld/backshot1/README.md, "Asking for a run".
