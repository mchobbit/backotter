# bko-holt's JSON protocol: what bko-rescue reads and how it drives load

Status: approved 2026-11-24 by the user, with every recommendation
(J1-J21), after two reviews (one against holt/src and the rustic fork, one
against the screens and the dry run's safety).  The spec `rescue-tui.md`'s D12 asks for
before RT10's code.  Nothing in it is built.

bko-rescue (the stick's restore program, `rescue/`) runs bko-holt as an
administrator would and reads JSON from it, never linking its code
(`ui.md`, "bko-holt stays a CLI").  This document fixes that interface:
the commands and flags, every JSON document and event, how secrets travel,
the stable problem and failure codes, the dry-run lock, how each screen of
`rescue-screens.md` is fed, and the holt changes that need, in steps
RT10a to RT10p.

**Conventions.**  est. marks an estimate.  *Check* marks a fact the code
doesn't settle, to be settled at the step named.  J1-J21 are the decisions
left to the user, each with a recommendation.  Code references are to main
at d001100 plus the uncommitted tree, read 2026-11-24.  "The screens" is
`rescue-screens.md`; "the demo" is `rescue/src/demo.rs` with
`testvm/rescue/fake-bko-holt`.

## Summary

- **One flag, `--json`, on `load` and three new commands.**  `load ...
  --json` writes one document (plan, status) or a stream of events (the
  writing stages) on standard output, nothing else.  `bko-holt --version
  --json` says which schemas this bko-holt speaks (J1); `bko-holt stick
  --json` reads the stick's config partition (D11); `bko-holt
  recovery-words` checks a typed recovery key (J21).  Without `--json`
  nothing changes: same text, same exit statuses, same prompts.
- **Seven document formats,** each with `format` and `schema`:
  `bko-holt-api`, `bko-holt-plan`, `bko-holt-status`, `bko-holt-events`
  (NDJSON), `bko-holt-stick`, `bko-holt-recovery`, and `bko-holt-error`
  for a run that fails before its document.  The events keep the
  provisional form RT8's demo reads (`start` ... `end`), with fields added;
  demo.rs's changes are listed under "Compatibility".
- **No prompts under `--json`.**  Every key a command would ask for is a
  `key_needed` problem, a missing repository password `password_needed`,
  every command's standard input is `/dev/null`, and load runs with no
  controlling terminal.  Secrets go as they do today, in 0600 files in a
  0700 directory in RAM, named by `--key-file` and `--password-file`;
  under `--json` bko-holt checks those files' modes and owners and refuses
  loose ones (J3).
- **Never over the old system without `--erase`** (J19).  Found in the
  code: a target carrying the layout's own identifiers (the machine's own
  disk on a same-machine restore) needs no `--erase` today, so `--commit`
  alone can luksFormat it or restore into its old filesystems.  Under
  `--json`, a plan or a run refuses any target that isn't blank unless it
  is in `--erase` or this session's partition record shows load wrote it.  The
  plan lists, per target, what the run would wipe and make.
- **The run is the plan reviewed** (J20): the plan carries a hash of its
  commands and the disks' identities; the writing run takes it with
  `--expect-plan` and refuses (`plan_changed`) when anything moved.
- **Stable codes** on every problem, note, refusal and failure, beside
  today's text.  The codes the screens act on are listed here; the rest
  are `other` with their text, and block like any problem (J4).  Every
  unknown value of an enum a screen acts on fails safe.
- **Disks of another size:** each disk carries a size verdict per source
  disk, with fit's own figures and fit's own decision on whether the data
  fits.  The 10 % offer is the UI's rule (J5).
- **Dry run:** `BKO_HOLT_NO_COMMIT=1` makes every command of bko-holt that
  writes to a disk refuse `--commit` (exit 2, a fixed message) before it
  reads the layout.  Two dry-run gaps found in the code: load without
  `--commit` stops at `boot` (no restored tree), and a writing run on a
  used disk stops at `not_blank` because `--erase` is never passed (J6,
  J11).
- **Stopping:** under `--json`, SIGTERM (and SIGHUP and SIGINT, open
  question 6) is honoured between commands and passed to the archiver's
  process group as SIGINT; `end` says `stopped`, exit 5 (J7).
- **The copy and resume:** today `restore` counts as done once `/etc/fstab`
  exists, so a stopped copy would be skipped by `--through` and booted.
  Under `--json`, restore is done only with a mark written after the
  stage's last command (J10).  `--only assemble` makes containers anew, so
  "open what exists" is a non-creating `open` stage (J14, built at RT10o):
  after a reboot Go on opens what the first session made, then mounts and
  copies again.  When a temporary key was lost to the reboot, or the disk
  is the source machine's own, Resume offers only Start again.
- **The dump gains** `keyboard` and `time` sections and every platform's
  mount sizes, so the stick can offer the machine's layout and show its
  times (J15).  The two sections are built (RT10l, 2026-12-07: "What
  RT10l built"), and the mount sizes and pool figures (RT10m, 2026-12-07:
  "What RT10m built").
- **Disks of another size:** `--fit SRC=PCT|fill` per disk, up to 99 %
  or no cap, and `sizes[].grow` are built (RT10n, 2026-12-07: "What
  RT10n built").
- **Size:** RT10's core (RT10a-RT10j) is ~8 d est., against the 3-4 d
  `rescue-tui.md` counted; with D11's `stick --json`, the dump's new
  sections, per-disk fit, the `open` stage and the recovery-words command
  (RT10k-RT10p) ~16 d.  The core is what RT12 needs; the rest can follow,
  and the screens already say what they show until then.

## What bko-holt does today

Read from the code, so the protocol is built on what's there.

### The commands

- `main.rs`: `dump`, `load`, `report-bug`, `recovery-key-file`, `-V`,
  `--license`, and hidden helpers the stages run (`snapcore-boot-areas`
  and its alias `boot-areas`, which Tiny Hat's boot stage runs, `md-lbs`, `umount-tree`, `efi-dedupe`, `grub-prefix`, `grub-meta`, `no-label`, `luks1-digest`,
  `raw-write`, `write-table`, `rewrite`, `fat-set`, `ufs-id`, `btrfs-snapshot`,
  `log-copy`, `atimes-back`, `root-meta`, and `key-path`, which reads only:
  the boot stage's key steps, docs/design/crypttab-key-link.md).  It dispatches on the first argument alone
  (`-V|--version` included).  `dump` already writes JSON (`format`
  `bko-holt`, `schema` 1, `report.rs`); its exit 3 means unsupported.
- `load/mod.rs`: `Options`, `parse_args`, `Stage` (plan, status, partition,
  assemble, format, mount, restore, boot, close).  Neither `--through` nor
  `--only` is `plan`; `--only status` is `status`; `--through STAGE` runs
  the writing stages from `partition` to STAGE; `--only STAGE` runs one.
  Exit statuses: 0 done, 1 a stage failed, 2 bad arguments (a layout that
  can't be read is 2 too), 3 a layout load can't take, 4 plan problems.
- `load::run` returns `(code, stdout, stderr)` as `String`s; `main_inner`
  prints stdout once the run is over.  `plan::run`, `status::run` and
  `exec::run` build those strings.  Nothing is shown while a run goes on.
- `plan::check` makes every check: `target::prepare` (scan, map, fit,
  holders), `commands::build`, the archiver, tools, LVM, thin, ZFS
  features, a report-bug layout, not root.  Problems and notes are
  `Vec<String>`, about 250 problem sites in all (85 in `commands.rs`, 24 in
  `target.rs`, 17 in `reformat.rs`, the rest across the families).
- `status::rows` gives `(Stage, State, why)` per stage, `State` one of done,
  partly, not done, nothing to do, unknown, and `next`.  `restore` counts as
  done once `/etc/fstab` and `/etc/os-release` (or the family's marker)
  exist in the mounted tree: a stopped copy has them too, and so has the
  old system on its own disk.  `boot` counts by a mark in RUN_DIR
  (`boot.done`), written after the stage's last command and removed as a
  committed boot stage begins (`boot.started` is written then, with the
  copy marks' text, and says whose both are; QA 3) or a `format` stage ends.
  partition, assemble and format are not done while their
  `RUN_DIR/STAGE.unfinished` mark (written as each begins, removed after
  its last command) is this layout's (audit exec-1, exec-3); a stage whose
  mark can't be written doesn't begin, and the run ends 1; mount is
  refused while assemble's or format's is there (QA 3).  Nor is format
  while a file system there is older than the session's partition stage
  (`RUN_DIR/left`, layload.md, "The marks"; QA 3).
- `exec::run`: the same checks first (exit 4 on any problem, nothing
  written; some are asked again as a stage's turn comes, "Exit statuses"
  below); `--commit` refused under `--sysroot` or not root (exit 1);
  `--through` skips a stage status shows done or nothing to do (no skip
  after a partition stage on an `--erase` disk); `--only` does what it's
  told, every time.  Without `--commit` each stage prints its commands.
  With it, each command runs through `run_cmd` (with `LC_ALL=C` added to
  its environment, in load's own process group, the terminal's stdin when
  the step gives none), its stdout and stderr collected and logged to
  `RUN_DIR/log/load.log`, which `boot` copies into the restored tree's
  `/var/log/bko-holt` (`log-copy`); a failure ends the run with the last 5 lines of the
  command's stderr.  After each stage the disks are read back and must
  show it done; a dry run's stages aren't read back.
- `plan::run` prints every stage's commands even when there are problems;
  `exec::run` stops at the problems before printing any (exit 4).
- The restore stage isn't only the archiver: after it come the live system's
  shared btrfs snapshots (placeholders deleted, `btrfs property set ... ro
  true`; the others have a stage of their own after `boot`, `snapshots`),
  `thin_restore` (raw volumes, LV snapshots) and the atimes'
  "before" capture that `boot` replays.  The archiver is often not load's
  direct child: the shared snapshots run it inside `sh -c` scripts, some
  of them only on one branch of an `if`, and FreeBSD's msdosfs roots wrap
  it in `sh -c '"$@" 2>err ...'`.
- `report-bug` (`bugreport.rs`): every load, plan and status included,
  records itself in `RUN_DIR/last-load.json` (args, exit, stderr tail,
  a repository URL's password `REDACTED` in both: "Secrets" 9),
  overwriting the last; report-bug redacts
  by `redact.rs`'s `Kind`s; `--no-redact`, `--stderr FILE`, `-- LOAD-ARGS`.
  `ISSUES` is `/issues/new/choose`.

### Every question, prompt and passphrase read

- **cryptsetup** without `--key-file`: `luksFormat` asks for the new
  passphrase (once: `--batch-mode` turns off its verify) and `open` asks
  again, on the terminal load inherits
  (`run_cmd`: no stdin given means the terminal's).  A container whose
  crypttab names a key file gets a temporary random key instead
  (`RUN_DIR/keys/NAME`), replaced in `boot`.  When GRUB reads /boot
  through that container (the loader is GRUB, `GRUB_ENABLE_CRYPTODISK=y`,
  /boot or / on it: Manjaro's Calamares, openSUSE), GRUB asks for a passphrase before the
  key file can be read, so assemble's `cryptsetup luksAddKey` asks for a
  new passphrase too (twice), a keyslot that stays beside the key file's;
  under `--json` that is a `key_needed` problem until `--key-file` gives
  it.  The same for a container crypttab gives no key file that
  mkinitcpio's `encrypt` hook opens with FILES's key file (pearOS:
  `boot.initramfs.encrypt_key`), or whose keyslot dracut's
  `install_items` key file had (MocaccinoOS: `boot.initramfs.dracut_key`),
  its key a `passphrase` as before, and for
  one whose LUKS content records a key file the dump found opening it
  (`content.key_files`: Linux Lite's Calamares, layload.md "Keys follow
  the original system"): luksFormat takes the temporary key, and
  assemble's `luksAddKey` asks for the new passphrase (twice).
- **GELI** without a key file: `geli.rs`'s `prompt` runs `sh -c` reading
  `/dev/tty` with echo off, into `RUN_DIR/keys/SRC.pass` (asked once).
  It reads `/dev/tty` itself, so a null stdin doesn't stop it.
  With no terminal, a text-mode `--commit` run is refused before the
  disks are erased (`key_needed`, 2026-12-28); a plan says nothing of it,
  so that it is the same with a terminal and without.
- **softraid** without `--key-file`: `bioctl` asks for the new passphrase,
  twice.
- **ZFS** `keyformat=passphrase` without `--key-file`: already a plan
  problem ("give its new key with --key-file").
- **A kept LUKS2 header** (Ubuntu Core, `--keep-luks-header`) without a key:
  a plan problem.  `recovery-key-file` reads the recovery key on stdin.
- **rustic-bko** without `--password-file`: asks for the repository
  password, on `/dev/tty`; an sftp repository's ssh may ask about a host
  key there too.
- **No confirmations.**  `--erase DEV` is the only one, on the command line
  (`layload.md`, "Safety", rule 2).  load never asks yes or no.

### `--commit`, `--erase` and the dry run

- `--commit` lets the writing stages write; without it they print.
- `--erase DEV` names a target that isn't blank, or is held (LVM, LUKS,
  md, a pool), as one load may wipe; it's resolved like `--map`'s
  targets, and one that isn't a target is a problem.
- **Found:** without `--commit`, `exec::run` still refuses `boot` when the
  target tree holds no restored system (the check comes before the commit
  test), so `load --through close` without `--commit` on a fresh machine
  ends at `boot` with exit 1.  A dry run can't tick through `boot` and
  `close` as `rescue-tui.md`'s "Dry run" says (J11).
  Under `--json` that was changed at once.  In text mode it stayed so until
  2027-01-01: since then a run without `--commit` that includes `restore`
  goes on to its end there too, and ends 0 (layload.md, "Command line").
- **Found:** without `--erase`, a target that isn't blank is a problem
  (exit 4), and load without `--commit` stops at the problems before
  printing a command.  So a dry run on a machine's used disk, with
  `--erase` never passed (`rescue-tui.md`, "Dry run"), stops at
  `not_blank` and prints no commands (J6).  (The plan itself still prints
  them, under its problems.)
- **Found: a target with the layout's own identifiers needs no
  `--erase`.**  `check_target` raises neither `held` nor `not_blank` when
  `TargetDisk::is_ours` (the source's table GUID or MBR signature, or only
  the layout's UUIDs), and without `--erase` `partition_counts_done` is the
  table check alone.  The source machine's own disk as found is "ours" as
  much as a disk an earlier stage wrote: only the `RUN_DIR/partitioned/`
  records tell the two apart, and a reboot forgets them.  So on a
  same-machine restore, `--through close --commit` without `--erase`
  skips `partition`, runs `cryptsetup luksFormat --batch-mode` over the
  user's own container (the mapper isn't open), or, for a plain disk,
  skips `format` (the UUIDs match) and `restore` (the old `/etc/fstab` is
  there) and runs `boot` on the old system.  The test
  `the_sources_own_disk_is_let_go_of_too` asserts the "neither refused
  nor let go of" half.  Under `--json` J19 closes it; text mode kept it
  (Principle 1) until audit mut-1 (2026-12-15) found it wiping the
  source's own changed disk without `--erase`, and now has the same gate
  for every run that would wipe or make something anew on such a disk.
- **Found: `--through` would skip a half-done copy.**  The restore row is
  done once `/etc/fstab` and `/etc/os-release` exist, and `--through` skips
  a done stage, so after a stop or an archiver failure a "Go on" or "Try
  again" with `--through close` would skip `restore` and boot a partial
  tree (J10).
- **Found: two commands write wherever they're told.**
  `recovery-key-file OUT` opened OUT with create and truncate (before
  ext-audit 004), so OUT a device took the key's 16 bytes; `report-bug
  -o DEV` writes a device as it is, by design.  Neither is a `--commit`.
  Since ext-audit 004 both refuse a symbolic link to a regular file and
  an existing regular file with other hard links, and
  `recovery-key-file` writes only a file, a pipe, a terminal or
  /dev/null (a socket only as /dev/stdout on the BSDs and illumos: by
  name, or on Linux through /dev/stdout, a socket can't be opened),
  every other device refused (below, item 11).

### What the dump records that the screens want

- `host.hostname`, `host.machine_id`, `host.dmi.*` (`product_uuid` is
  `system.json`'s `dmi.system_uuid`), `os`, `firmware`, `generated` (UTC),
  `tool.version`.
- `storage.mounts`: `size_bytes`, `used_bytes`, `available_bytes` on Linux
  (statvfs, `df -Pk` on 32-bit).  The BSDs, illumos and Haiku record mounts
  with no size (`holt/src/other/`).  ZFS pool `allocated`/`free` are left
  out.  fit falls back to an ext superblock's free blocks.
- `storage.covered_by_recorded` (2026-12-24, Linux only): true, in every dump
  that has looked for mounts that another one hides (`covered_by` in the
  entries of `storage.mounts`, holt/README.md).  `load` takes a dump with
  neither for an older one, which doesn't tell what was hidden, and goes by the
  order and the sizes of its mounts.
- `storage.mounted_over` (2026-12-25, Linux only, left out where empty): the
  mounts that are no disk's (a tmpfs, an overlay) over a directory of a disk with
  files in it, which another mount shows: `target`, `fstype`, and `seen_at`, the
  places where they are seen (holt/README.md).  `load` has a WARNING note for each
  whose files don't come back.
- `storage.only_seen_at` (2026-12-26, Linux only): in every dump with a filesystem,
  or a directory of one, mounted at two places, empty or not: the same three keys.
  Of two mounts of one directory one had such a mount on it: what is seen at
  `seen_at` isn't seen at `target`, and `mounted_over` doesn't have it.  That is
  where a mount hides directories alone, or what the dump got no answer for; where
  what hides it is an autofs, an overlay with a layer in that directory, or at /tmp,
  /var/tmp, /run, /dev, /proc or /sys; where only a bind of the directory shows it;
  and a tmpfs, ramfs, overlay or squashfs with anything in it at one of the two
  alone (not a single file that was bound there).  With an empty `seen_at`: the dump
  saw, through another mount, that the directory under the mount at `target` has
  nothing in it; that also for the mounts that `mounts` has.  `load` leaves out the
  second mount of a filesystem with something mounted below it only by this list: a
  dump without it can't tell, and what a mount hides counts as seen where the list
  doesn't say that it is empty (as in the dumps of its first day, which looked under
  no disk's mount).
- No keyboard: nothing in `holt/src` reads `vconsole.conf`,
  `/etc/default/keyboard` or any keymap file.  (Since RT10l the dump's
  `keyboard` section: `src/keyboard.rs`.)
- No time zone: only `storage.sys_tz_minuteswest` (Linux's `sys_tz`, for
  FAT's `time_offset`).  (Since RT10l the dump's `time` section:
  `src/tz.rs`; `sys_tz_minuteswest` stays.)
- `load` reads the dump by `format` and `schema` (exactly 1) and by path, so
  new top-level keys are ignored (`layout.rs` `from_json`).

### rustic-bko's `--json-progress`, as bko-holt would see it

From the fork (`~/git/rustic`, 0.12.0+backotter.4,
`src/config/progress_options.rs`, `src/commands/restore.rs`):

- `--json-progress` (or `RUSTIC_JSON_PROGRESS`), which conflicts with
  `--no-progress` (load passes `--no-progress` today).  Only byte-counting
  progress bars are shown; counters are hidden.
- On standard output, one object a line, every `--progress-interval`
  (default 10 s for logging): `{"message_type":"status",
  "seconds_elapsed","seconds_remaining"?, "percent_done"?, "total_bytes"?,
  "bytes_done"?, "error_count"}`.  No phase name, no schema, no file count.
- Errors don't come there.  `JsonProgress::error` writes
  `{"message_type":"error", ...}` on standard **error**, and only the
  backup calls it (rustic_core `archiver.rs`): a restore never does, so
  its `error_count` stays 0.  A restore's problems are `warn!` lines on
  standard error, `[WARN] restore PATH: ...` (rustic_core
  `commands/restore.rs`), the lines the msdosfs wrapper already reads.
- Restore also prints text on standard output: `Files:  N to restore, ...`,
  `Dirs: ...`, `restore done.`.  Its log (`info!`) is on standard error.
- A restore stage may run the archiver many times (one per shared btrfs
  snapshot), each with its own progress from 0.

### Signals and locks

None.  bko-holt installs no signal handler and no panic hook: SIGTERM ends
it at once, leaving a command (mkfs, the archiver) running or killed with
it.  Its children share its process group, so a terminal's Ctrl-C reaches
them all, and SIGINT to load alone reaches none (an `sh -c` wrapper
doesn't pass it on).  Nothing stops two loads running at once on the same
RUN_DIR.

## Principles

1. **The text CLI doesn't change.**  OtterGrind1, HoltTest, BackShot and
   the Test2 families run bko-holt in text mode; their output, exit
   statuses and prompts stay as they are.  Everything new is under
   `--json`, a new command, or `BKO_HOLT_NO_COMMIT`, which no test rig
   sets.  Golden plans (`holt/tests/golden_plans.rs`, the corpus) are the
   check.
2. **The JSON run is the text run.**  `plan --json` is `plan::check`'s result
   in another form, and `load --json` runs the same commands.  Every way a
   `--json` run differs from the text run with the same arguments is in
   one list, "What differs under `--json`" below, and nowhere else; a
   difference not on it is a bug.
3. **Restore fidelity first.**  Nothing in the protocol changes what is
   restored: no mark is written into the restored tree, no file mode or
   owner of the restored system is touched, the restored
   `/var/log/bko-holt` holds what a text run's would (but the argv line),
   and the size choices (fit, grow) are the user's, shown with figures,
   never a default that loses the source's geometry silently.
4. **Secrets never travel in the protocol,** in argv, in the environment,
   in a document, an event or the log: key files by path only, a
   `private` write's text never, a repository URL with a password refused.
5. **Every document is complete or absent.**  A run under `--json` writes
   exactly one document, or one event stream from `start` to `end`, or one
   `bko-holt-error`; never a mix, never text.
6. **Fail closed.**  Whatever a reader doesn't know (a code, an enum value,
   a field it needs that's missing) stops the action it would lead to; it
   never skips a question or counts a stage done.
7. **Against a buggy front end, not a hostile one.**  bko-rescue runs as
   root and could `dd` a disk itself; bko-holt's checks (the erase gate,
   the plan hash, the dry-run lock, the key-file checks) are there so a
   bug in bko-rescue can't turn into a wiped disk, not to stop a front end
   that means harm.
8. **A hostile backup owns the rescue host (known, open question 25).**
   A first step was decided 2026-12-09 by the user (open question 25),
   and its timing approved 2026-12-10 by the user: every key and password
   file, bko-rescue's and bko-holt's `RUN_DIR/keys`, is wiped right after
   the boot stage's key steps, before anything runs from the restored
   system (built 2026-12-10: "What open question 25's wipe built").
   For most families the boot stage chroots into the restored system,
   with the rescue host's `/dev`, `/proc`, `/sys` and `/run` bind-mounted
   into it, and runs the restored system's own programs there as root
   (`update-initramfs`, `grub-install`, `dracut`, `lilo`,
   `proxmox-boot-tool`, ...).  So it trusts the restored system: a backup
   made on a compromised machine (root there can change both the dump and
   the files) gets root on the rescue host by design, and no check in
   bko-holt takes that away.  Restore a backup only on a rescue host you
   would trust that machine with.  bko-holt's own steps still mustn't be
   the way out, above all for the families whose boot stage runs nothing
   from the restored system (transactional, Ubuntu Core, ostree, KDE
   Linux, ABRoot, Guix): a name from the layout must never make a host
   path outside `RUN_DIR` or the target (an LVM name must be one LVM
   makes, and an LV's node one `/dev/mapper` name LVM gives its own VG; a
   ZFS pool or dataset name must be one ZFS makes, a pool's ID that isn't
   a number counts as none, and a zvol's node, a dataset's mount point and
   a ZFS backup source's path have no `..` part; a
   btrfs UUID is one word under `RUN_DIR/btrfs`; an md or LUKS name is one
   word under `/dev/md` or `/dev/mapper`, never an option; a UUID stands in
   a step's script only quoted, and a LUKS or LVM one that load gives a
   volume is one cryptsetup or LVM takes, or the plan refuses; a file a step
   writes is absolute, without `..`, and regular), and a file a step
   writes from outside the chroot refuses a symbolic link at the file or
   its directory (a link higher up is followed).  The log's copy into
   the restored `/var/log/bko-holt` (`log-copy`) follows each link on the
   way inside the target, as a chroot would (`/var/log -> /persist/log` is
   the target's `/persist/log`), and replaces whatever is in the place of
   that directory or of a file of the log, never writing through it; the
   root it starts from (an ostree stateroot, Ubuntu Core's `system-data`)
   must have no link on its way, and a link into the target's `/dev`,
   `/proc`, `/sys` or `/run` (the host's own while the boot stage binds
   them in) gets no copy, only a line saying so; its `SELinux` labeller
   leaves the log alone when the path leaves the target.
   That is the line the
   fixes for the external audit of 2026-12-01 hold to (ext-audit 001-003).

### What differs under `--json`

The complete list (Principle 2).  Each is under `--json` only; text mode
keeps today's behaviour.

1. **The archiver's argv:** `--json-progress --progress-interval 1s` in
   place of `--no-progress`.
2. **No terminal:** every command's stdin is `/dev/null`, and load is
   started without a controlling terminal (bko-rescue's job: a new
   session, `setsid` or `systemd-run`), so `/dev/tty` can't be opened and a
   prompt fails at once.  The commands that would prompt are plan problems
   instead (`key_needed`, `password_needed`; GELI's `/dev/tty` prompt is
   never built).
3. **More plan problems,** each blocking: `key_needed`,
   `password_needed`, `key_file_unsafe`, `repo_has_password`,
   `erase_required`, `remake_after_restore`, `plan_changed`.
4. **Children in their own process group** each (`CommandExt::
   process_group(0)`), so the stop can signal the archiver inside an `sh
   -c` (J7).
5. **The restore stage is done only with its mark** (`restore.done`), in
   status's row and in `--through`'s skip (J10).  The copy marks are
   written in text mode too, where the row reads them only to see a copy
   that began and didn't end (audit meta-3) or is another snapshot's
   (J10); under `--json` a
   copy mark that can't be written fails the run (exit 1), where text mode
   goes on without it (not without a `STAGE.unfinished` mark: that fails
   the run in both).  A partition stage that runs removes both marks in
   either mode, and under `--json` `boot.done` as well (J10).
6. **A dry run's `boot` and `close`** print their commands instead of
   refusing `boot` for want of a restored tree (J11).  `boot`'s `stage` event
   then says what the plan can't know yet (`unseen`).
7. **The log** leaves out the archiver's progress lines (the last one
   kept), so the restored `/var/log/bko-holt` matches a text run's; a
   `private` write's text is logged as its size and SHA-256 only.
8. **The run records:** plan and status runs don't overwrite
   `RUN_DIR/last-load.json`; writing runs do, as now.
9. **SIGTERM, SIGHUP and SIGINT are caught** (J7, open question 6), and
   the core-dump limit is 0.
10. **The lock** `RUN_DIR/load.lock` is taken by writing runs (J8).

## Commands and flags

| Command | Writes on stdout | Exit statuses |
|---|---|---|
| `bko-holt --version --json` | `bko-holt-api` | 0 |
| `bko-holt load LAYOUT [--through plan] ... --json` | `bko-holt-plan` | 0, 2, 3, 4 |
| `bko-holt load LAYOUT --only status ... --json` | `bko-holt-status` | 0, 2, 3, 4 |
| `bko-holt load LAYOUT --through STAGE\|--only STAGE ... --json` | `bko-holt-events` | 0, 1, 2, 3, 4, 5 |
| `bko-holt load LAYOUT --only open ... --json` (RT10o) | `bko-holt-events` | as above |
| `bko-holt stick --json` (D11, RT10k) | `bko-holt-stick` | 0, 1, 2 |
| `bko-holt stick --copy INSTALL_ID OUT --json` (open question 8) | `bko-holt-stick-copy` | 0, 1, 2 |
| `bko-holt recovery-words OUT --json` (J21, RT10p) | `bko-holt-recovery` | 0, 1, 2 |
| `bko-holt report-bug ... --attach FILE` (RT10i) | text, as today | as today |

- **Where `--json` goes.**  For `load`, anywhere among load's arguments,
  like its other flags.  So that a bad argument is reported as a
  `bko-holt-error` too, a first pass walks load's argv with parse_args's
  own table of which flags take a value, so `--snapshot --json` names a
  snapshot called `--json` and isn't the flag; only a `--json` in a flag's
  place counts.  For the version, exactly `--version --json` or `-V
  --json`, handled in main.rs's `-V|--version` arm (main.rs dispatches on
  the first argument).  `stick` and `recovery-words` take it after the
  command.
- `--json` on `dump` is refused (exit 2, `json_not_here`): dump writes JSON
  already.  On `report-bug` it is refused the same way: the report is text
  for people.
- `--help` with `--json` prints the text help, exit 0: it is for people.
- New flags under this spec: `--json` (load), `--version --json`, `stick
  --json` (D11), `recovery-words` (J21), `--expect-plan SHA256` (J20),
  `--only open` (J14), `--fit SRC=PCT|fill` (J16), `report-bug --attach
  FILE`.  No flag changes meaning in text mode.
- `--accept-empty VG/LV` (2026-12-02, layload.md "Command line") is one of
  load's own flags, in either mode, as `--reformat` is: the problem it
  answers is `lv_unread` or, since 2026-12-22, a raw volume's
  `raw_image_missing` (their `lv` is the argument; one without an `lv` has
  no such answer), its own notes and the
  problem of a name that isn't such an LV are coded `other`, and it changes
  `plan_sha256` only where it changes a command (a linear or striped LV's
  wipe, a thin snapshot made as a thin LV).  bko-rescue passes it for each
  LV the user agreed to on Review.  `--accept-empty DEV` (2026-12-07,
  unrecognised.rs) names a device, or an LV by `VG/LV`, that `fs_unrecognised`
  refuses (its `dev`), a disk that has a GPT and is named as a whole
  included: it gets no filesystem and no mount; that disk's table and its
  partitions are made all the same.  It also names an
  `only_copy` refusal's `dev`: made anew, empty (a btrfs's seed device
  without its label, on any target), or without what no backup
  has of it (since 2026-12-24 one beside KDE Linux's, Tiny Hat's or Ubuntu
  Core's tree also by what it is on: its partition, a LUKS container's dm-N
  or the name it was opened under, an LV, an md array; that then names all
  that is on it, and lets through what `unsupported` refuses there for its
  type, whose `dev` it is); or, as `/dev/vda`, a target that isn't
  blank, where bko-backup left something out: erased; and a
  `zfs_stale_pool`
  refusal's `dev`: erased by the partition stage, as before the refusal
  (audit 2026-12-14 list A, entry 6); and a `zfs_not_imported` refusal's
  `dev`: that pool isn't made again (QA 2); and (2026-12-25) a device of a
  ZFS pool that `disk_not_in_backup` refuses for itself: the pool is made
  again, empty; and (2026-12-28) for an `only_copy` with `datasets` also the
  pool's name (all of it), or a volume's or dataset's (it and what is below
  it), unless a device or an LV has that name.  bko-rescue passes it for an
  `fs_unrecognised`, `only_copy`, `zfs_stale_pool` or `zfs_not_imported`
  refusal's `dev` the user agreed to on Review (audit 2026-12-14 list A,
  entries 4 and 6; never for an `fs_unrecognised` whose `mount` is `/`), and
  bko-stick-restore passes its own `--accept-empty DEV` through to every
  load, saying first, from these refusals' fields, what each holds.  Also
  (2026-12-22) a `boot_area_missing` refusal's `dev`, a partition or, for
  boot code in none, the whole source disk: restored without it; both
  programs pass it as they do the others.
- `--accept-luks-defaults DEV` (2026-12-22, layload.md "Command line")
  answers `luks_unread` (its `dev` is the argument): the container is made
  with cryptsetup's defaults, with a `luks_defaults` note of what isn't
  kept.  A name that isn't such a container is a problem coded `other`.  Its
  luksFormat gets the data offset and sector size of the opened container;
  where the dump doesn't show them the problem stays (`accept` false).  A
  header size cryptsetup makes none of is left out.  bko-rescue passes it
  for each such `dev` the user agreed to on Review, and bko-stick-restore
  passes its own through to every load.
- `--leave-out-vg NAME|UUID` (2027-01-01, layload.md "Command line"): a
  volume group that LVM can't make or activate (the `unsupported` problem with
  `vg` has the ways in its `leave_out_vg`) isn't made, and the rest is.  Its
  own problems are coded `other`, with `vg` as it was given, and `uuid` too
  where load can make the group.  Its note is `vg_left_out`.  A group that a
  target holds right now and that the backup lacks a volume of is `only_copy`,
  with `dev` the device that it was on, `type` and `container` `LVM2_member`,
  `vg` its name, `volumes` the volumes that the backup has nothing of, and no
  `why`.  Each stage needs the same.  bko-rescue (Disks and Review) and
  bko-stick-restore offer it since 2027-01-01, with the next images: only the
  ways that `leave_out_vg` has, No the default, and then on every load.
- `--leave-out-disk SRC` (2026-12-03, layload.md "Command line") likewise:
  its own notes and problems are coded `other`; the problem it answers is
  `disk_not_in_backup` (its `disks`, audit 2026-12-14 A6).  A disk that
  the backup has raw volumes' images of can be left out where that problem
  names it, and on ZimaOS; the note says that they aren't written.  A disk
  with a ZFS pool can be left out where the whole pool is on left-out disks
  (2026-12-28, the user; steamos.md): the pool goes with it.  Not one that
  was imported with a device that the dump doesn't have, nor an old part of
  a pool that is kept, nor a pool that a kept disk has an old part of: the
  problem says so.  Where a pool, an array, a
  volume group or a btrfs is on a kept disk too, the problem names the
  disks to leave out as well.  SRC is the disk's `name` in the layout (`disk/by-id/ata-X` where `dump --disk` was
  given a link), checked as `--accept-empty`'s is: never a /dev path, no
  `.` or `..` part, no part that starts with `-` or is empty, only letters,
  digits and `#+-.:=@_` in each.  bko-rescue
  passes it for each disk the user agreed to leave out (Disks' question,
  or Review's problem), on every plan and run after the yes, and drops
  that disk's `--map`.  Any other system's (2026-12-22, load/unmakeable.rs):
  a disk whose table load can't make and that the system doesn't need, the
  `unsupported` problem with `disk`.  Neither bko-rescue nor
  bko-stick-restore offers that (their question says that the disk's files
  aren't in the backup, which isn't so of one that was mounted): the
  problem's text says to run load by hand.
- `--no-inactive-bes` (2026-12-03, illumos) is another, in `args` when given;
  its notes and problems are coded `other`, and bko-rescue doesn't pass it yet.
- `--no-space-check` (2026-12-26): `live_wont_fit` is a note
  (`live_may_not_fit`), and the backup isn't asked how much it holds; in
  `args` when given.  bko-rescue doesn't pass it.
- `--only-disk DISK` and `--exclude-disk DISK` (2026-12-05; dump has both
  too) name disks attached here, not the layout's (that is
  `--leave-out-disk`): a kernel name, a /dev path, a /dev/disk/by-* link or
  a serial, resolved to the kernel name before anything else (a partition,
  no such disk, a serial of none or of two, a disk in both lists: exit 2,
  `bad_args`).  A disk `--exclude-disk` names or `--only-disk` doesn't is a
  bystander: never a target (the identity default passes it by), never
  written.  Their problems are `target_bystander`, `erase_bystander` and
  `bystander_touched`, their note `bystanders` (the plan document's
  `notes`; the status document's own `bystanders` field).  bko-rescue
  passes `--only-disk` for each disk confirmed on Review, on Review's plan
  and every load after it, never `--exclude-disk` (open question 48).
- `dump --keyboard-desktop` (RT10l): the `keyboard` section's `desktop`
  too (open questions 3 and 33).  Refused with `--disk` (exit 2): the
  systems it describes get no `keyboard` section.

### Standard input, output and error

- **stdin:** never read by `load` under `--json`.  Every command load runs
  gets `/dev/null` as its standard input (today: the terminal's when the
  step has none), so a prompt nobody sees fails at once instead of
  hanging.  That alone doesn't stop a program that opens `/dev/tty` itself
  (GELI's prompt, rustic-bko's password prompt, ssh's host-key question):
  what does is that bko-rescue starts load in a new session with no
  controlling terminal (`systemd-run`, `setsid`), the dry run's direct
  child included.  *Check* at RT10f that rustic-bko's sftp passes ssh
  `BatchMode=yes`, so an unknown host key fails rather than waits.
  (`recovery-words` reads its words on stdin: a pipe from bko-rescue.)
- **stdout:** the document or the events, UTF-8, nothing else.  Children's
  output never reaches it: it goes to the log (`--commit`) or nowhere.
  An error in writing it stops nothing (a full RAM disk, a reader gone),
  as the log's don't: never std's `print!`, which panics on a closed
  stdout.  The program's end tells the first one on stderr
  (`src/print.rs`), and a document cut short doesn't end with 0, unless
  the exit says what was done (the disks acted on, OUT written, a source
  closed).
- **stderr:** what text mode would print there (warnings, the report-bug
  hint, `bko-holt load: ...` lines), for the Raw output view.  Never
  parsed: everything the screens act on is in the document.

### Exit statuses

Unchanged, plus 5 under `--json` only, 6 on Haiku and 7 with btrfs snapshots:

| Exit | Meaning | Under `--json` |
|---|---|---|
| 0 | done (plan: no problems) | as text |
| 1 | a stage failed; `--commit` not allowed here; another load is running (J8); or the text or document of a plan, a status or a run without `--commit`, which is its result, was cut short | `failed`, then `end` |
| 2 | bad arguments, an unreadable layout, `BKO_HOLT_NO_COMMIT` refusing `--commit` | `bko-holt-error` |
| 3 | a layout load can't take (not JSON, another format or schema, unsupported OS, another architecture) | `bko-holt-error` |
| 4 | plan problems: nothing written.  Also when a stage, as its turn comes, would make anew or copy over what a restore or another backup may be in, or mount what is older than the partition stage, which an array or a container showed only once it was open, or what an assemble or format stage that stopped has left (J10, J19): the stages before it ran, and it wrote nothing | the plan with `problems`; for a writing run, `start`, `problems`, `end` (as a stage's turn comes, `problems` after its `stage`) |
| 5 | stopped on request (SIGTERM, SIGHUP or SIGINT, J7) | `end` with `stopped: true` |
| 6 | on a system that sees a new table's partitions only once restarted (Haiku; RT14), a committed run came to a stage after partition in the boot a partition stage ran in (its restart mark, `RUN_DIR/partitioned.boot`, names the boot by its identity, kept in rootfs at `/.bko-holt-boot-id`, not by the clock), whatever the run's shape: a `--through` past partition, one that skipped partition as done, an `--only format`.  Restart, then run the same load again, which goes on (partition done, by its records in `RUN_DIR`, which Haiku keeps on the boot volume).  `--only partition` ends 0.  Text mode too, its stderr saying so | `restart_needed`, then `end` |
| 7 | the live system is restored, but not all of its btrfs snapshots: some failed, or a full disk ended them (btrfs-snapshots.md, "When a snapshot fails").  The run's other stages ran.  A run ends so if one failed in it (in `snapshots`, or in `close` if a list couldn't be deleted), and if its stages have `restore` and an earlier run left some out; `--only boot`, `mount` or `close` only names those and ends 0.  Text mode too | `failed` with `snapshots_failed` and `missing`, then `end` |
| 101 | bko-holt panicked (Rust's own status). Text mode too kills the command it ran (of a shell command only the shell, and says so) and records the run for report-bug | `failed` with `internal`, then `end` (the panic hook, new under `--json`) |

## Versions and schemas

- **How bko-rescue finds the version** (J1): it runs `bko-holt --version
  --json` once at start.  A bko-holt from before RT10 prints `bko-holt
  0.2.6` and exits 0 to `-V`, and to `--version --json` prints the same
  text (main.rs looks at the first argument only): not JSON, so
  bko-rescue says this stick's bko-holt is too old for it and offers the
  shell.  That matters because `rescue-bin` and `holt-bin` are pinned
  separately (D5).  bko-rescue resolves one absolute path to bko-holt at
  start and uses it for the version check and every later run
  (`systemd-run`'s `PATH` isn't the caller's, and `sudo bko-rescue
  --dry-run` runs on installed systems with their own `PATH`), and checks
  that every document's and `start`'s `version` equals the api
  document's.
- **Schemas:** every document carries `format` and `schema` (an integer).
  A schema goes up only when a field is removed, renamed or changes
  meaning.  Adding a field, an event, a code, or a value to an enum
  doesn't bump it; readers skip fields and events they don't know, and
  every unknown value they would act on fails closed (Principle 6):
  - a problem code blocks the restore (its text shown);
  - a `state` counts as not done;
  - a `keys[].unlock` kind blocks (never skips asking);
  - a `sizes[].verdict` can't be taken;
  - a `refused` code refuses the disk;
  - a command `kind` is shown as its text and counts as writing;
  - a `skip.state` is shown as skipped for an unknown reason, and the
    run's result is then not "Done" without a status read;
  - a `failed.code` gets the general help text.
- **Negotiation** (J2): bko-holt writes exactly one schema per format in
  version 1 of the protocol, and lists it in the api document.  bko-rescue
  checks before its first plan that every format it reads has a schema it
  knows, and again on every document (`start` included: the demo already
  does).  A mismatch stops it before `--commit` can be passed.  When a
  schema 2 exists, `--json=2` asks for it; plain `--json` means the oldest
  still written, so an older bko-rescue keeps working.

### `bko-holt-api`

```json
{"format": "bko-holt-api", "schema": 1, "version": "0.3.0",
 "documents": {"plan": [1], "status": [1], "events": [1], "stick": [1], "recovery": [1], "stick_copy": [1], "luks_headers": [1], "snapshot_layout": [1], "error": [1]},
 "dump_schemas": [1],
 "features": ["no_commit_env", "stop", "progress", "candidates", "sizes",
              "stick", "recovery_words", "stick_copy", "luks_headers",
              "snapshot_layout", "open_stage", "fit_per_disk",
              "fit_fill_lv", "layouts_since", "stick_boot_default",
              "only_disk", "wipe_secret", "ssh_key", "repo_file",
              "loop_mounts", "snapshots_stage"],
 "platform": {"os": "linux", "arch": "x86_64"},
 "run_dir": "/run/bko-holt", "no_commit": false}
```

- `features` names what this bko-holt has of the later steps, so a screen
  that needs `fit_per_disk` or `open_stage` can say "not on this stick"
  instead of failing.  `fit_per_disk` (`--fit SRC=PCT|fill`, `fill` and
  `grow` in the verdicts) is listed since the RT10n review fixes;
  bko-rescue reads it and, without it, changes no size (a smaller disk
  can't be taken, a bigger one keeps the old sizes, each screen saying
  why).  `no_commit` is whether `BKO_HOLT_NO_COMMIT` is in
  force for this process.  An image build copies `features` into the
  stick's marker as `holt_features` (open question 21), so the backup
  tool can warn when a stick's bko-holt lacks `snapshot_layout` or
  `layouts_since` (open question 32: its `stick --json` passes each
  machine's `layouts_since` on), and the image's boot test checks the
  two lists are the same (`holt-features`).
- `only_disk`, `wipe_secret` and `ssh_key` (open question 50) name the
  flags bko-rescue passes that an older bko-holt refuses as unknown
  arguments: load's `--only-disk` and `--wipe-secret`, and `--ssh-key`
  (load, luks-headers, snapshot-layout) with an sftp repository at all.
  A bko-holt from before a name was listed may have the flag already:
  bko-rescue counts `open_stage` or `fit_per_disk` as `only_disk`, and
  `stick_boot_default` as `wipe_secret` (their commits came after the
  flag's); nothing older says `ssh_key`.  bko-rescue refuses, on Start,
  a bko-holt without `only_disk` (every plan from Review on passes
  `--only-disk`, a dry run's too) and, in a run that may write, without
  `wipe_secret` (every committing run passes it); and, on Repository,
  an sftp address when it lacks `ssh_key` (`holt_no_sftp`).  It never
  runs a command line whose flags its bko-holt lacks (holt_args.rs
  `needs`, `App::holt_cmd`).
- `repo_file` (bko-backup.md, BB12; 2026-12-22): `--repo-file FILE` (load,
  luks-headers, snapshot-layout) in place of `--repo`: FILE, a regular
  file of bko-holt's own user, mode 0600, holds one line, a rest-server's
  address with its login (`rest:http[s]://USER:PASSWORD@HOST[:PORT]/PATH`,
  the password percent-encoded).  The archiver gets it in its environment
  only, and its stderr, and its stdout as logged, have the password taken
  out; documents, plans and logs name FILE.  An address whose password has
  a raw '/', '?', '#', '\' or '@', or whose port isn't a number, is
  refused, as the archiver would quote it whole.  A FILE that isn't so is
  `key_file_unsafe`, its `name` the flag's, its `check` `address` when it holds something else.
  bko-rescue passes it for a REST address with a user's name in it, and
  refuses such a restore on Repository when bko-holt lacks `repo_file`
  (`holt_no_login`).  The write-time check (`schema_warnings`) gives
  `rest_login_unsupported` for such a repository when the stick's marker
  doesn't list it.
- `loop_mounts`: a disk whose file system is mounted through a loop device
  (`bko-store scan`, `mount -o loop`) counts as mounted, so the disk with
  the backup is refused (`backup_drive`).  The image build stops at a
  bko-holt without it.
- `snapshots_stage`: a plan may have the stage `snapshots`, between `boot` and
  `close`, and status may say `resume.ask_again` (live-first.md, 3.4).  A plan
  has the stage only if it has btrfs snapshots that the system starts without,
  and a `--repo`.
- `dump_schemas` lists the dump schemas this bko-holt's `load` reads
  (`layout.rs`'s `DUMP_SCHEMAS`).  An image build copies it into the
  stick's marker (`marker.py --holt-api`), so the backup tool can warn
  when a stick can't read a machine's dump (open question 11).  A
  bko-holt from before 2026-11-26 has no `dump_schemas`, and reads dump
  schema 1 only.

## The documents

Common rules:

- Every top-level document has `format`, `schema`, `version` (bko-holt's),
  `generated` (UTC, RFC 3339 with `Z`, as the dump's) and `dry_run` (true
  when `BKO_HOLT_NO_COMMIT` is in force).
- Sizes are bytes, as integers.  Kernel names (`sdb`) and paths
  (`/dev/disk/by-id/...`) are strings.  A field that isn't known is `null`,
  never left out, except where marked "optional".
- Every string that came from a disk or a program (models, labels, a
  command's stderr) is passed as it is, JSON-escaped.  bko-rescue strips
  control characters before showing any of it (`rescue-tui.md`,
  "Security"); bko-holt doesn't, so the log and the report see what was
  there.
- Every document goes through `redact::scrub_recovery_keys`, as text plans
  do.
- Hard limits for readers, `rescue-tui.md`'s ("Security"): a plan at most
  8 MiB, a status 64 KiB, an event line 64 KiB (`EVENT_LINE_MAX`, the
  demo's).  bko-holt keeps under them: in events, any argv element or
  `stdin` over 16 KiB (the shared snapshots' `sh -c` scripts can be
  bigger) is given as `{"bytes": N, "sha256": "…"}` in its place, the full
  text being in the plan and the log; a test over the corpus checks the
  largest plan stays under 8 MiB.
- A `private` write (`Cmd::private`: LILO's copy of `lilo.conf`, which can
  hold `password=`) never has its text in a document, an event or, under
  `--json`, the log: `stdin` is null and `stdin_bytes` and `stdin_sha256`
  stand for it; the plan's `text` shows `# (N bytes, private: not
  shown)` in its heredoc's place.
- A secret is hidden in everything load prints, in either mode (the text
  plan, a dry run's copy of lilo.conf, a Problem that quotes an item,
  standard error, every document and event) and in the log, text mode's
  included, which the restored system keeps as /var/log/bko-holt
  (`redact::scrub_passwords`, and `redact::scrub_value` over each string
  of a document; RustAudit1 HD1-01, audit P-7).  It is report-bug's rule
  (below): the value of a `password=`, `password2=`, `pass=`, `pass2=`,
  `passwd=`, `passphrase=` or `secret=` item (lilo.conf's, global or an
  image's, which the dump keeps in `boot.lilo`'s options for the copy; a
  mount's options) as `<password>`, also as `--KEY VALUE`, `"KEY":
  "VALUE"` and a line's `KEY: VALUE`; a CIFS user name's `%PASS` and
  curlftpfs's `user=USER:PASS` in a list of options; a URL's password as
  `REDACTED`; and a network mount's options field as `<mount-options>`
  (an fstab line that a heredoc writes, a mount command's `-o`).  The
  dump and the files load writes keep them as they are, and `plan_sha256`
  is over the commands, not this text.  A text plan with no secret in it
  is unchanged.

### `bko-holt-error`

The whole of stdout when a run can't produce its document: bad arguments,
an unreadable or refused layout, `BKO_HOLT_NO_COMMIT`, an unknown schema
asked for.

```json
{"format": "bko-holt-error", "schema": 1, "version": "0.3.0",
 "generated": "2026-11-24T10:00:00Z", "dry_run": true,
 "exit": 2, "code": "no_commit",
 "text": "bko-holt load: BKO_HOLT_NO_COMMIT=1 is set (a dry run), so --commit is refused; nothing was written to any disk"}
```

`code` is one of `bad_args`, `no_commit`, `layout_unreadable`,
`layout_not_json`, `layout_refused` (another format or schema, an
unsupported OS, a dump made without root), `arch_mismatch`,
`schema_unknown` (a `--json=N` this bko-holt doesn't write),
`json_not_here` (`--json` on a command that doesn't take it: `dump`,
`report-bug`), `out_unsafe` (`recovery-words`' or `stick --copy`'s OUT
isn't a new file in a private directory, RT10p), and `stick --copy`'s
refusals, exit 1: `config_not_ok`, `no_such_machine`, `two_machines`,
`machine_not_ok`, `no_layout`, `layout_refused` (the copy's own check)
and `copy_failed` ("bko-holt-stick-copy"), and `luks-headers`' refusals,
exit 1: `header_fetch_failed`, `header_mismatch`, and the layout's and
`copy_failed` ("bko-holt-luks-headers"), and `snapshot-layout`'s, exit 1:
`no_system_json`, `system_fetch_failed`, `system_refused`, `no_layout`,
`layout_refused` and `copy_failed` ("bko-holt-snapshot-layout"), and
`not_root` (exit 2: `source open` or `close` run by another user than
root).  `text` is the line text mode prints on stderr, without the
usage that follows it.  A reader following an events file must take a
first line with `format` `bko-holt-error` as the whole stream and show its
`text` (the demo fails it today as "an event with no \"event\"").

### `bko-holt-plan`

`load LAYOUT --json` with any of load's flags, `--commit` and `--erase`
included (they change nothing a plan does but `--erase`'s checks).  The
same checks as `plan::check`, in one document.

```json
{"format": "bko-holt-plan", "schema": 1, "version": "0.3.0",
 "generated": "2026-11-24T10:00:00Z", "dry_run": false,
 "ok": false, "exit": 4, "plan_sha256": "51d0…",
 "layout": {"path": "/run/bko-rescue/layout.json", "sha256": "9f2c…"},
 "args": ["load", "/run/bko-rescue/layout.json", "--map", "sda=/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1", "…", "--json"],
 "source": {"hostname": "lovelace", "os": {"id": "debian", "version_id": "13", "name": "Debian GNU/Linux 13 (trixie)"},
            "family": "linux", "arch": "x86_64", "boot_mode": "uefi", "loader": "grub",
            "generated": "2026-11-22T01:00:11Z", "dmi_uuid": "4c4c4544-…",
            "reformat_possible": true},
 "here": {"dmi_uuid": "5a6b…", "boot_mode": "uefi", "efivars": true, "arch": "x86_64",
          "privileged": true, "same_machine": false},
 "disks": [
   {"source": {"name": "sda", "size_bytes": 500107862016, "model": "Samsung SSD 870 EVO 500GB",
               "serial": "S6PNNX0T123456A", "wwid": "eui.…", "sector": 512, "table": "gpt",
               "mounts": ["/", "/boot/efi"], "system": true,
               "largest": {"partition": "sda3", "size_bytes": 499000000000, "holds": "LUKS2, ext4",
                           "mount": "/", "used_bytes": 41700000000}},
    "target": {"node": "nvme0n1", "path": "/dev/nvme0n1",
               "by_id": "/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1",
               "size_bytes": 1000204886016, "model": "CT1000P3PSSD8", "serial": "2318E6F3A9C1",
               "wwid": "eui.…", "sector": 512, "transport": "nvme", "removable": false,
               "matched_by": "map", "same_identity": false, "blank": true, "contents": [],
               "ours": false, "recorded": false, "erase": true,
               "will_erase": true, "writes": ["partition", "assemble", "format"],
               "size": {"verdict": "bigger", "change_pct": 107, "…": "see Disks of another size"}}}
 ],
 "candidates": [
   {"node": "nvme0n1", "target_of": "sda", "…": "as below, and as disks[].target"},
   {"node": "sdc", "path": "/dev/sdc", "by_id": "/dev/disk/by-id/usb-SanDisk_Ultra_4C53…",
    "size_bytes": 32015679488, "model": "SanDisk Ultra", "serial": "4C530001…", "wwid": null,
    "serial_shared": false, "sector": 512, "transport": "usb", "removable": true, "target_of": null,
    "ours": false,
    "blank": false, "contents": [{"dev": "sdc3", "type": "vfat", "label": "BACKOTTER", "size_bytes": 268435456, "used_bytes": null}],
    "refused": {"code": "boot_disk", "text": "sdc is the disk this system booted from; never a target"},
    "erase_needed": false, "sizes": []},
   {"node": "sdb", "path": "/dev/sdb", "by_id": "/dev/disk/by-id/ata-KINGSTON_SA400S37480G_50026B77…",
    "size_bytes": 480103981056, "model": "KINGSTON SA400S37480G", "serial": "50026B7784A1B2C3",
    "wwid": null, "serial_shared": false, "sector": 512, "transport": "sata", "removable": false,
    "target_of": null, "ours": false,
    "blank": false, "contents": [{"dev": "sdb1", "type": "ext4", "label": "photos", "size_bytes": 480102000000, "used_bytes": 212000000000}],
    "refused": null, "erase_needed": true,
    "sizes": [{"source": "sda", "verdict": "smaller", "fit_pct": 5, "change_pct": 4.3,
               "partition": "sda3", "mount": "/", "old_bytes": 499000000000, "new_bytes": 477500000000,
               "used_bytes": 41700000000, "margin_bytes": 2085000000, "needed_bytes": 43785000000,
               "most_bytes": 477500000000, "data_fits": true, "reason": null, "why": null}]}
 ],
 "erase": ["/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1"],
 "keys": [
   {"group": "cryptroot", "kind": "luks", "names": ["cryptroot", "cryptsrv"],
    "devices": ["sda3", "sdb1"], "holds": ["/", "/srv"],
    "unlock": "passphrase", "given": false, "new_ok": true,
    "min_bytes": 1, "max_bytes": 512, "shared_at_boot": true}
 ],
 "tokens": [{"container": "cryptroot", "kind": "systemd-tpm2"}],
 "reformat": [{"mount": "/srv", "type": "ext4", "to": {"xfs": null, "btrfs": null}},
              {"mount": "/", "type": "ext4", "to": {"xfs": {"code": "reformat_refused", "reason": "grub_reads", "text": "…"}}}],
 "fit": [],
 "problems": [
   {"code": "key_needed", "text": "cryptroot: give its new passphrase with --key-file cryptroot=FILE", "name": "cryptroot", "group": "cryptroot"}
 ],
 "notes": [
   {"code": "target_bigger", "text": "sda -> /dev/nvme0n1: the target is bigger; the extra 500 GB stays unused",
    "disk": "sda", "target": "nvme0n1", "bytes": 500097024000}
 ],
 "stages": [
   {"name": "partition", "commands": [
     {"kind": "run", "argv": ["wipefs", "--all", "/dev/nvme0n1"], "env": [["LC_ALL", "C"]], "why": "sda -> /dev/nvme0n1: clear the old table and signatures"},
     {"kind": "run", "argv": ["sfdisk", "--wipe", "always", "/dev/nvme0n1"], "env": [["LC_ALL", "C"]], "why": "…",
      "stdin": "label: gpt\n…", "stdin_bytes": 412, "private": false}
   ]},
   {"name": "assemble", "commands": []}
 ],
 "open": [
   {"kind": "check", "argv": [], "env": [], "why": "…", "dev": "/dev/nvme0n1p3"},
   {"kind": "run", "argv": ["sh", "-c", "[ -e /dev/mapper/cryptroot ] || cryptsetup open … || exit; …"],
    "env": [["LC_ALL", "C"]], "why": "LUKS on /dev/nvme0n1p3: opened as cryptroot, nothing made (…)"}
 ],
 "text": "# bko-holt load plan for /run/bko-rescue/layout.json\n…"}
```

Field by field:

- `ok`, `exit`: no problems, and the exit status the run ends with (0 or
  4).
- `plan_sha256` (J20): SHA-256 over a canonical form of what the run would
  do and to what: `stages` (every command's kind, argv, env, path, dev,
  and stdin's SHA-256), and each target's node, `by_id`, size, kernel
  serial and WWID (as the partition record reads them from sysfs: the
  driver's, else the block device's own, a virtio disk's serial or an NVMe
  namespace's WWID; off Linux, which has no sysfs, the scan's).  Not
  over `generated`, `text`, notes or candidates, nor a raw image's
  SHA-256 check (layload.md, "Raw volumes"), which only a run that lists
  the backup has, nor where a kept LUKS2 header's file is
  (`--luks-header-dir`, or beside the layout): its luksHeaderRestore is
  hashed with the SHA-256 the dump kept, which the plan checks the file
  against, in place of the file's path, so the same plan has the same hash
  on every run.  The writing run is
  given it as `--expect-plan` and recomputes it before its first command.
- `args`: the argument list as given, so Review can show it and Restore
  can be checked to be the same list with `--through close --commit`
  and `--expect-plan` added (`rescue-screens.md`, "The full argument
  list").  Paths only, no secrets (J3); a `--repo` URL with a user's
  password in it is refused under `--json` (`repo_has_password`), so it
  never reaches `args`, the log or `last-load.json`; nor does one in an
  address that isn't a URL (`rest:user:pass@...`), `REDACTED` there.
- `source`: from the dump.  `family` is `linux`, or `crate::other`'s
  family name (`freebsd`, `openbsd`, `illumos`, `haiku`, ...).
  `reformat_possible` is false where `--reformat` isn't built (not Linux;
  ostree, ABRoot, NixOS, Guix), so Review doesn't draw < Advanced >.
- `here`: this machine.  `dmi_uuid` read as the dump reads it;
  `same_machine` when it equals the source's.  `efivars`: UEFI variables
  are writable here (Failure's "Install without an entry" text, and the
  BIOS-mode advice).  *Check* the non-Linux readings at RT10c.  DragonFly's
  (2027-01-01) and its `boot_mode` are from `machdep.efi_map`, which is empty
  after a start by BIOS.
- `disks`: one per used source disk, in the dump's order.  `source.mounts`
  lists the mount points on it: fstab's first, then (since 2026-12-28, as
  many systems have no fstab line for their root) what else was mounted from
  it when the dump was made, without the second views of a directory
  (`alias_of`), then the mount points of a ZFS pool's datasets that weren't
  mounted, but none at `/` or where something else was.  A disk with a member
  of a mirror, a RAID, a volume group, a pool or a btrfs has all of its mount
  points.  `source.system` (since 2026-12-28; no such field: go by `/` in
  `mounts`) is true for a disk that held the system: `/`, or, where the backup
  is the system's own tree (Tiny Hat, Ubuntu Core, ZimaOS and others), any
  part of that tree (not the image of a raw volume or partition, which may be
  a data disk's).  `largest` is the partition `--fit-largest`
  would change (fit.rs's choice), with what it holds and the space used,
  or null where fit can't choose one.  `target` is null when the disk has
  none.  `matched_by` is `map`, `wwid` or `serial` (how map_disks found
  it), and `same_identity` whether the target is the source disk itself
  by WWID, or serial and model (target.rs `same_identity`), whatever
  matched it, so the overview marks disks matched by identity.  `erase`:
  named with `--erase`.  `contents`: what's on it now (below).  `size`: the
  size verdict for this pair (below), or null for the same size.
- `ours`: the target carries this layout's own identifiers
  (`TargetDisk::is_ours`).  True for a disk an earlier stage wrote and
  for the source's own disk as found alike; never read alone as "load's
  work" (J19).
- `recorded`: this session's partition record
  (`RUN_DIR/partitioned/NODE`) shows load wrote this layout's table there
  (`target::load_wrote`).  A reboot forgets it.
- `will_erase`, `writes` (J19): whether this run's `partition` stage wipes
  the target, and which stages would make something anew on it
  (`partition`, `assemble`'s creates, `format`), as exec would run them
  with `--through close`.  A stage is a target's where one of its steps
  makes something on a device that sits on the target's source disk, as
  the plan's own device graph says (an md array, LUKS, LVM or a pool on
  several disks is each one's), never by matching names in its argv.
  Review's ERASED list is the targets with
  `will_erase`, taken from here, never worked out by bko-rescue.
- `candidates`: every whole disk here, the plan's targets included (on
  the same machine, map_disks matches the old disks by WWID or serial
  without `--map`, and they must still be listed and sized).  `target_of`
  names the source disk a candidate is the target of in this plan, or
  null.  `serial_shared`: another disk here reports the same serial (some
  USB bridges give one serial to every disk), so a typed serial can't
  tell them apart and Review asks for the size and model too.
  `refused` is null, or a code and text:
  `boot_disk` (the stick), `running_root`, `in_use` (mounted or swap, so
  refused even with `--erase`; not where all that is mounted is what a killed
  run of this layout left in `RUN_DIR`), `use_unknown` (whether it's in use can't
  be told: a listing gives no answer; also even with `--erase`),
  `backup_drive` (holds the mount the
  local `--repo` is under: new, a special case of `in_use` with its own
  words), `read_only`, `sector_size` (against every source disk),
  `bystander` (`--only-disk` doesn't name it, or `--exclude-disk` does).  A held
  disk or one that isn't blank isn't refused: `erase_needed` says choosing
  it means `--erase`.  Under J19 that is every disk that isn't blank and
  has no record, `ours` included.  `sizes` has one verdict per used source disk, so
  the disk list for old disk 1 reads its row from `source: "sda"`.  Size
  is never a disk-level refusal: a disk too small for one old disk may
  suit another.
- `contents`: each signature the probes find, structured
  (`target::signatures_of` already reads them as text): `dev`, `type`,
  `label`, `size_bytes`, and `used_bytes` where the superblock says
  without mounting (ext's free blocks; XFS's and btrfs's counters,
  *Check* at RT10c which probes read them), else null (J13).
  bko-holt never mounts a candidate.
- `unread`, only on a disk (target or candidate) where it applies: why
  what is on it isn't known, the first of its devices that can't be opened
  or that gave a read error where the scan looks ("sdb1 can't be read at
  byte 0 (Input/output error (os error 5))").  Such a disk is never
  `blank`, whatever was found: it may be the failing one with the only
  copy of the files.  So it needs `--erase`, and bko-rescue says so where
  it lists the disk.
- `by_id`: on Linux, the disk's most stable `/dev/disk/by-id` link (`wwn-`
  first, then the transport's with the serial); bko-rescue passes it to
  `--map` and `--erase`, so a kernel name that moves between runs can't
  move a mapping.  Null where there is none.  *Check* at RT10c what each
  other platform offers (`/dev/diskid/`, `/dev/gpt/`, illumos's
  `c0t…d0` names, which are already stable); `path` is used there.
- `erase`: the targets named with `--erase`, as given.
- `keys`: one entry per question a person answers, grouped as `layload.md`,
  "Keys follow the original system", says: containers sharing one
  passphrase at boot (crypttab `keyscript=decrypt_keyctl` with one key
  name) are one group; every other container or encryption root is its
  own.  *Check* at RT10c: today's code makes no groups, so this is new
  grouping, with each name still taking its own `--key-file`.  Fields:
  `kind` (`luks`, `luks_kept_header`, `zfs`, `geli`, `softraid`), `names`
  (each a NAME `--key-file NAME=FILE` takes), `devices` (source names),
  `holds` (mount points under it), `unlock`:
  - `passphrase`: a new passphrase to ask for;
  - `old_passphrase`: only a key the container already has opens it
    (a kept header: its passphrase or, on Ubuntu Core, the recovery key
    through `recovery-key-file`); `new_ok` is then false;
  - `temporary`: the source unlocked it with a key file the restore
    brings back; load makes a temporary key itself, nothing to ask (a
    container GRUB reads /boot through, `GRUB_ENABLE_CRYPTODISK=y`, is
    `passphrase` instead: GRUB's prompt needs one);
  - `key_file_elsewhere`: the source's key file is on another device or
    outside the tree, or the dump found it behind a link the restored
    system can't read (`key_file_resolved`, "A crypttab key file behind a
    link"); a key file must be given (`key_file_unrestorable`).  For GELI
    keyed by key files alone, also when the dump doesn't say which key
    file, or one is under /dev, /proc, /sys or /run or behind such a link
    ("A GELI key file behind a link").

  `given`: a `--key-file` covers it.  `min_bytes` and `max_bytes`: what the
  tool takes and what the restored system's start-up prompt can take back
  (ZFS passphrases 8 to 512; cryptsetup reads a key file of up to 8 MiB,
  but its prompt takes 512 characters, so 512; *Check* GELI's and
  bioctl's at RT10c); bko-rescue's own cap stays 1 KiB.
  `shared_at_boot`: the source asked once for the group.
- `tokens`: TPM2, FIDO2, clevis and other LUKS2 tokens and ZFS or GELI
  equivalents not restored, to enrol again (Done screen).  Not those on a
  disk that `--leave-out-disk` or `--pools` leaves out: it stays as it is.
- `reformat`: for each mount point `--reformat` could name, the types it
  could become and, per type, null (allowed) or the refusal it would get,
  each worked out by `reformat::work_out` as a trial (pure, no disk read).
  Advanced shows "can't change" and the reason without a plan per press.
  Empty where `reformat_possible` is false.
- `fit`: with `--fit-largest` or `--fit` (J16), per disk what
  `Fit::report` prints, structured: disk, target, old and new size,
  partition, old and new sectors, moved partitions, and the data-fit
  figures.  `pct` is the disk's percentage, or `"fill"`; `flag` is the
  flag that fitted it (`--fit-largest 10`, `--fit vda=60`, `--fit
  vda=fill`).  Review's "Changes:" lines come from here.
- `problems`, `notes`: below ("Codes").
- `stages`: what the writing stages would run, in order, from
  `Built.stages`.  Each command's `kind`: `run` (argv, env, optional
  stdin), `write` (a file load writes: `path`, its text as `stdin`),
  `check` (a read-back load makes in-process: `dev`), `note` (`why` only).
  `env` lists `LC_ALL=C` first, which run_cmd adds to every command, then
  the step's own.  `private`: a write whose text is never shown (above).
  `archiver`: true on each command that runs the archiver, directly or
  inside a script.  The argv is the `--json` run's (`--json-progress` in
  the archiver's).
- `open` (open question 38, built 2026-12-09): what `--only open` would run
  (the open stage, J14), commands of the same shape as a stage's, from the
  same layout, mapping and keys as assemble's (`Built.open`): each
  container's read-back (`check`), then its guarded opening.  Listed for
  Go on's Commands screen; not hashed (`plan_sha256` is the writing
  stages'), so no recorded hash changed with it.  Empty when nothing would
  be opened (no container, pool or array that assemble makes).
- `text` (J18): what text mode's `bko-holt load` prints for these same
  arguments without `--json`, byte for byte, so Commands (`c`) shows what
  an administrator's plan would print, without a second run.  So it has
  the archiver's `--no-progress` (the run's argv is in `stages`), none of
  the `--json`-only problems (they are in `problems`), and a `private`
  write's text replaced as above.  The golden JSON check holds `text`
  equal to `plan.txt` with only that replacement.

### `bko-holt-status`

`load LAYOUT --only status --json` with the run's `--map` (and keys, so
names resolve): `status::rows`, structured.

```json
{"format": "bko-holt-status", "schema": 1, "version": "0.3.0",
 "generated": "2026-11-24T11:20:00Z", "dry_run": false, "exit": 0,
 "target": "/mnt/bko-target",
 "stages": [
   {"name": "partition", "state": "done", "why": ""},
   {"name": "assemble", "state": "not_done", "why": "missing: /dev/mapper/cryptroot"},
   {"name": "format", "state": "unknown", "why": ""},
   {"name": "mount", "state": "not_done", "why": "not mounted: /mnt/bko-target"},
   {"name": "restore", "state": "unknown", "why": "the tree isn't mounted, so this can't be seen"},
   {"name": "boot", "state": "unknown", "why": "the tree isn't mounted, so this can't be seen"},
   {"name": "close", "state": "not_done", "why": "not made: …"}
 ],
 "next": "assemble", "all_done": false,
 "marks": {"partitioned": ["nvme0n1"], "restore_started": true, "restore_complete": false, "boot": false, "snapshot": "3a91f0c2…"},
 "targets": [{"source": "sda", "node": "nvme0n1", "ours": true, "same_identity": false, "recorded": true, "resumable": true}],
 "temporary_keys": [{"name": "cryptsrv", "kept": true}],
 "resume": {"go_on": false, "why": ["vda -> /dev/nvme0n1: assemble would make what it makes anew there, over the copy this session's restore began on it; to start again, run --only partition with --erase /dev/nvme0n1, which wipes it first"], "stages": []},
 "open": {"containers": [{"source": "dm-1", "node": "/dev/mapper/cryptsrv"}], "pools": [], "mounted": []},
 "problems": []}
```

- `state`: `done`, `partly`, `not_done`, `nothing`, `unknown` (the words
  of `State::word`, snake case).  `why` as text mode prints it.  A `done`
  close can have one (2027-01-01): which containers of the source aren't on
  the targets, as load makes nothing of them, and why: "/dev/vdb2 has no LUKS
  container: ..." (layload.md, "close"); what is missing with a volume
  group that `--leave-out-vg` left out; and, since 2027-01-02, each member of an
  md array whose device hasn't the array's superblock, where the array can run
  without it, each spare like that, and its write journal, without which it may
  not start by itself.  The text says how to put each back: "/dev/vdb2 is
  missing from the md array md0 (HOST:NAME, UUID ...): ...".  A member that the
  kernel put out of the array during the restore still has the superblock, and
  isn't named.  A `not_done` close that says "not made: ..." names such members
  after that.
- `next`: the stage text mode names after `next:`, or null with
  `all_done` true ("nothing; every stage is done").  One function decides it
  for both modes (status.rs `next_of`, 2027-01-01).  Until then each mode
  changed what the rows gave in its own way, so after a `close` that failed
  text mode said mount or assemble, and the document `close`.
  - **The copy and the boot stage ran** (`restore_complete` and `boot`, or
    the boot stage on a copy made by hand), **and no btrfs snapshot is still
    to be made**, or the stage `snapshots` made them all (`snapshots.done`):
    `close`, whatever it left open or didn't find.  Not if the disk's table is
    gone since: then `partition`.  That the table is there but has no record
    (status with `--erase`, after a restart) changes nothing (2027-01-02).  If close's row says "not made", text mode
    adds that close will fail again until that is there, and how to go on.
  - **The system is complete, and its other snapshots are still to be made**
    (by this session's marks, or by the lists on the btrfs's after a reboot):
    `snapshots` while the tree is mounted; else `mount`, or `open` where what
    assemble made is closed.  Never `partition`, `assemble` or `format`, which
    would erase that system (user, 2027-01-02).  If something that the restore
    made is gone (a file system, or the disk's table), `next` is `close`:
    close fails until it is there, and erases nothing.  Text mode says before
    `next:` what is missing and how to go on, and `resume.why` has the same
    text.  The same holds after a reboot where load can't tell whether the
    system is complete, and anything that a restore makes is on a target (a file
    system or a container with the layout's identifier): a list can't be
    read, doesn't say that the system is complete, or is another backup's, or
    its btrfs is closed or gone.  A list says the same of a copy that was cut
    short and of a boot stage that ended with a restart before the stage
    `snapshots` began, so neither is taken for the other.  Nor does it matter
    which session it was: where this one restored another backup than the one
    asked for, and its boot stage ended, that system is kept too.
    One exception: status runs as root and sees no list there, this session's
    boot stage hasn't begun there, `--erase` names every target that has
    something of a restore on it, or that a btrfs with such snapshots belongs
    on, and each of them may be the source machine's own disk.  A first restore
    onto that disk looks the same, so `next` is `partition` there, and `doubt`
    says first that it erases the system if that is complete.  On a disk that
    is blank, or has only its partitions, nothing of this is said, whatever
    `--erase` names.  Nor is it of what this session's own load made there and
    copied nothing into: the marks tell that (`left/DISK`, layload.md, "The
    marks"), also where the session began after a restart, restored that disk
    before, or ran the open stage.
    Not run as root, status can't see any of it: `next` is then null,
    and `all_done` false, where the rows would give one of those three.
    One place decides all this, from facts named there: load/found.rs
    (`Found`).  A test goes through the states that a restore can be left in,
    builds each from its facts, and checks what both modes say
    (load/exec/tests/sweep_tests.rs).
    **What load can't know:** after a reboot with the disk's table and its
    partitions gone, nothing of a restore can be seen, so the disk passes for
    a blank one, and `next` is `partition`.  And where a list doesn't say that
    the system is complete, `doubt` says so, and Go on still restores and boots
    it, as after a power cut in the copy: if the boot stage had ended, that
    undoes what was changed since (live-first.md, 3.3).
  - **The boot stage ran on files that no mark tells of, and a list is there**
    that doesn't say that the system is complete: `snapshots`, and, once the
    tree is closed, `mount` or `open` (2027-01-02).  If something that the
    restore made is gone there, `close`, as above.  Where the boot stage saw
    that there is no list, as in a repair of the boot loader, it notes that in
    `boot.done`; so closed, every stage is done, in a LUKS container too.
  - **What assemble made is there, closed** (`Reading::openable`), and the
    rows give mount: `open`, as mount would fail on a closed container
    (audit review P-2).  `next` under `--json` was mount until 2027-01-01.
  - **The system's files are in the tree, and no mark of this session says
    who copied them:** `snapshots`, if the plan has that stage and it isn't
    done, else `close`, if the boot stage ran on them; `boot` if they
    were copied by hand onto file systems that load made, or if there is no
    `--repo`; else `restore`, which copies what is missing, as the copy may
    have been cut short.  Text mode's row reads `done` then, and it says why
    `restore` comes next all the same.
  - **Its readers** were looked at on 2027-01-01.  bko-rescue runs
    `resume.stages`, and uses `next` only without them.  It never runs a
    `next` of `open`, nor one of `boot` where Go on is refused and the copy
    isn't this session's: it shows `why`.  Where the plan has the stage
    `snapshots` and Go on is refused, it runs no `next` but one of the three
    that make the disks anew, and that only as Review confirmed it.  No script reads the document's
    `next`.  The stick's and the test scripts look in the text only for "next:
    nothing; every stage is done" and, with btrfs snapshots missing, "next:
    mount"; neither changed.

  A null `next` with `all_done` false comes after a
  reboot (open question 41, built 2026-12-09): close's row then reads done
  (nothing is open) and `next` is null, though the copy may not have
  finished, so `all_done` is false while a target this session has no
  record of is `resumable` (J14: it holds an earlier restore open could
  take) and there is no boot mark.  `next` stays as the rows give it, and
  text mode is unchanged (it has no `all_done`).  While this session's
  assemble or format stage began and didn't end (its `STAGE.unfinished`
  mark, layload.md), `next` is that stage even when close's row reads
  done, in text mode too, so `all_done` is false: a format stage stopped
  after its last mkfs (before its subvolumes, default and quotas) leaves
  nothing open and every UUID on its device (audit Batch 6 re-check,
  exec-1 J1, where Try again ended Done with nothing restored).  Else,
  while this session's marks say its restore of this layout onto these
  targets didn't reach the end of its boot stage, `next` is mount (the
  first of mount, restore, boot and snapshots not done) even when close's row reads
  done, in text mode too, so `all_done` is false: `restore.started`
  without `restore.done`, `boot.started` (which holds the copy marks'
  text) without `boot.done`, `opened` without `boot.done`, or this
  session's partition record, or its mark that load made something there,
  with no `restore.done` and `boot.done`
  since, nor a boot stage that ended on a copy made by hand (`left`,
  layload.md, "The marks"; QA 3): audit list A, entry 1 (`--only close`
  after a failed restore or boot stage, or a lone `--through format`, read
  "nothing; every stage is done").  With no marks (a reboot, a `--only close` repair after
  one) the rows decide, as before.  After a stop in assemble or format
  (its `STAGE.unfinished` mark) and a close that left nothing open
  (close's row says only "not made"), `next` is partition where the rows
  give assemble, in text mode too: assemble wouldn't know a closed pool it
  made, and close's note names `--only partition --erase` (audit review
  P-3).  The same after an assemble that ended (no mark: a `--through
  assemble`, then `--only close`) when a target's raw device carries an md,
  LUKS, LVM or ZFS label with the layout's identifier
  (`Reading::assembled_seen`) and no copy began in this session (no
  `restore.started`, as close's note needs): the partition stage zeroes
  what was there, so only an assemble stage made it.  After the partition stage alone,
  then close, assemble stays next.
  A target that this session's restore wrote but that shows none of the
  layout's identifiers (NetBSD, OpenBSD, DragonFly) is a problem, `other`,
  and `next` is null, while a stage is left to run: Go on gives no `--erase`,
  and would be refused.  Once every stage is done, and the target still holds
  what load made there (its `made` mark, layload.md), there is no problem and
  `all_done` is true; `resume.go_on` stays false, and `why` says so.  Text mode
  shows the rows and `next:` in both cases.  If it holds anything else, both
  refuse it.
  Where the plan has the stage `snapshots`, its row is `done`, `not_done` ("not
  made yet: " and the names), `partly` ("3 of 14 missing or not complete: " and
  the names), or `unknown` (the list on the btrfs that tells it can't be read,
  and `why` says why).  A plan without the stage has no such row.  While these
  snapshots are all that is left, the rows of `restore` and `boot` are `done`,
  also after a reboot, `all_done` is false, and `next` is `snapshots` while the
  tree is mounted, else `mount`, or `open` where what assemble made is closed.
- `doubt` (2027-01-02; left out where there is none): the system on the disks
  may be complete, and in use since, and load can't tell: why, in a sentence.
  Only where the plan has the stage `snapshots`, and this session's restore
  hasn't begun there, or was of another backup than the one asked for.  Either
  a list on a btrfs can't be read, two lists differ, or one is of another
  backup; or the lists don't say that the system is complete, as after a copy
  that was cut short, or a boot stage with a restart after it; or this session's
  boot stage alone ran there and didn't end, and then Go on is refused, with the
  same reason in `resume.why`; or there is no list, which is so after
  a restore that ended as well as before a copy began.  Without a list there is
  a `doubt` only before `restore` and `boot`, or where the tree is closed and
  `next` is null; not where the tree is mounted without the system's files.
  There is always one when `next` is `restore` or `boot` in such a case, with
  and without `--repo`.  Text mode prints it as "Careful: ..."
  before `next:`, with what to do, and then no other line of it says to copy
  over that system without this warning.  With a `doubt`, `all_done` is false,
  and text mode doesn't say that every stage is done.  Nothing is said of a disk that is
  blank or has only its partitions.  Not run as root, status can't see whether
  it is, so there it says so and to run it as root.
- `marks`: what this RAM session recorded: the partition stage's table
  records, the copy's start and complete marks (new, J10) and
  `boot.done`.  All are in RUN_DIR, so a reboot forgets them.
  `snapshot`: the one the copy begun on these targets is of, by its ID
  (`--snapshot`'s word where the archiver didn't say which it was), whatever
  its layout (each backup of a machine has its own); null when no copy
  began on them in this session, or its mark names none (an older
  bko-holt's, or a copy that wrote nothing).  With another `--snapshot`,
  `restore_complete` is false.
- `snapshots_missing`: the btrfs snapshots that couldn't be made in this
  session, or not completely, or are still to be made, each with `path`, `at` and `text` as in the
  `snapshot_failed` event, and:
  - `state`: `incomplete` (files are missing, or all of it), `inexact` (only its
    read-only flag, its quota, its mount or the ID that a line of fstab goes by), `not-in-backup` (no failure;
    one of the live system's may be among these), or `not-made-yet` (the stage
    `snapshots` is still to make it; its `text` is "PATH: not made yet".  Also
    after a reboot, by the list on the btrfs);
  - `gone`: the files beside it that were deleted or renamed with it (snapper's
    `info.xml`, say), by their places in the restored tree (by their names if no
    mount shows them);
  - `kept_as`: the temporary name that what there is of it has in the btrfs (null:
    nothing is left of it);
  - `kept_at`: where the restored tree shows `kept_as` (null: nowhere).

  Left out when there is none.  A caller that compares the restored tree with the
  backup leaves out each `at`, all below it, each of `gone`, and `kept_at`.  If
  all are `not-in-backup`, nothing below applies.  The row of the stage
  `snapshots` names them, `all_done` is false, and `resume.stages` is mount,
  snapshots, close.  Text mode says so too, before its `next:` line.
- `own_files`: load's own files in the restored tree until `close` deletes them, by their
  places in it (the list of the late snapshots, where a mount shows the btrfs's top level).
  Left out when there is none.  A caller that compares the tree with the backup leaves
  these out too.
- `targets`: per target, `ours` (`TargetDisk::is_ours`), `same_identity`
  and `recorded`, as the plan's.  `ours` alone is no evidence of load's
  work: the source machine's own disk is "ours" too.  `resumable`
  (RT10o's review): whether the open stage may take it with no record
  (`target::resumable`: the layout's table, `ours`, and known to be
  another disk than the source's own, `target::other_disk`: both have a
  WWID, or both a serial, and they differ).
- `temporary_keys`: the containers whose only key is one load made
  (`RUN_DIR/keys/NAME`, `unlock: temporary`), and whether that file is
  still there.  A reboot loses them; until `boot` has added the restored
  key file, those containers can't be opened again.
- `resume` (J14): whether "Go on" can be offered, with every reason it
  can't.  `go_on` is true only when every target is `recorded`, or is an
  earlier restore's (`target::resumable`: the layout's table, `ours`, and
  known to be another disk than the source's own) and Go on opens it
  (RT10o); and no temporary key is
  lost before `boot` ran (when Go on opens: `key_lost`'s texts); and no
  stage `--through` would run next makes something anew over this
  session's restore (`remake_after_restore`); and `marks.snapshot` isn't
  another than `--snapshot`'s (J10), nor was the copy there made by hand
  (`other_snapshot`), be it finished or not.  `stages` (RT10o): what Go
  on runs, in order, each `--only STAGE --commit`: when it opens, `open`,
  then `mount`, `restore` and `boot` unless done (or nothing, or this
  session's mark says so: a complete copy, a boot that ran on it), then
  `close`, never `assemble` or `format`; with both marks, `close` alone
  (or nothing when all is closed), nothing opened (RT10o's review); else the writing stages from
  `next`, but from mount with this session's copy complete (`restore.done`:
  a boot stage that failed, then close) without `restore`: mount, boot,
  close, as the opening stages skip it (audit review P-1; boot still
  refuses a tree without the restored system's marker file, and an
  assemble or format stage that runs again removes `restore.done`); empty
  without Go on.  Go on opens when an unrecorded target is
  an earlier restore's, or what assemble made is there but closed
  (`Reading::openable`).  With nothing to open, file systems not all
  there are no Go on (the first run stopped before format ended); behind
  containers that can't be told until they're open, and mount then fails
  on what's missing.  Nor is there one, in the session the partition stage
  ran in, before a format stage, or one from mount on, has ended
  (`RUN_DIR/left`, layload.md, "The marks"): the file systems there may be
  an earlier restore's.
  Otherwise the Resume screen offers only Start
  again: `--only close` if anything is open, then `--only partition` with
  every target in `--erase` (it wipes, and clears the copy marks), then
  `--through close`, `--erase` kept.  bko-rescue never works this out
  itself.
  Where the plan has the stage `snapshots`, `stages` has it before `close`,
  unless it is done and the restore isn't run again.  Where the live system is
  complete, by this session's marks or by the lists on the btrfs's, `restore`
  and `boot` are left out: they would undo what was changed in that system
  since.  After a reboot such a list can't be read while its container is
  closed.  `stages` is then `["open"]` alone, with `ask_again` true (left out
  otherwise): run it, ask status again, and take the stages from that answer.
  If the list still can't be read then, is of another backup, or says something
  else than the list on another btrfs, there is no Go on, and `why` says so.
  When it opens, `boot` is in `stages` wherever `restore` is, as restore takes
  the boot stage's mark away; and neither is where the boot stage ran on files
  that no mark tells of and its snapshots are still to come, be the tree mounted
  or closed (2027-01-02).
- `open`: what of the layout is open now (containers, imported pools,
  mounts under the target), for Resume and for "Shell" on Failure.
  `containers`: `{source, node}` objects, each device assemble makes
  (its name in the layout, `dm-1`) and the node it's open as here
  (`/dev/mapper/cryptsrv`).  `source` is `VG/LV` (`debvg/boot`) for a volume
  of a group that had no volume active at the dump, as the layout has no
  device for it (2027-01-01).  `pools` and `mounted`: strings (pool names,
  mount points).  `mounted` has what a killed run left mounted in `RUN_DIR`
  too (a btrfs top level, the keystore; 2026-12-27): it may be all that is
  open, and `--only close` takes it off.
- `problems`: the mapping problems status reports today (not-blank left
  out, as now); with any, exit 4 and `stages` empty, as text mode prints
  no rows.
- `bystanders` (2026-12-05; only with `--only-disk` or `--exclude-disk`,
  absent otherwise): the disks attached here those flags leave alone, as
  text mode's "left alone" line lists them: `{disk, flag, about}`, the
  kernel name, the flag that leaves it alone (`--only-disk`: not named by
  it; `--exclude-disk`: named), and `TargetDisk::describe` ("/dev/vdc
  (64 MiB, QEMU HARDDISK, serial SRC-ZFS)").
- Restore's row (J10): under `--json`, `done` only when the tree shows it
  as today (fstab and os-release, or the family's marker) **and**
  `restore.done` is there; with the tree's files and no mark it is
  `partly`, why "the copy didn't finish in this session" (`marks` says
  whether it started).  `--through` under `--json`
  skips by this same row, so a stopped or failed copy always runs again.
  Text mode's row is unchanged.  In both, with another snapshot's copy
  there, it is `partly`, why "this session's copy there is of snapshot
  3a91f0c2"; where nothing says whether it is another's (J10), `done`, why
  says so.

### `bko-holt-events`

`load LAYOUT --through STAGE|--only STAGE ... --json`.  One object a line,
each written and flushed as it happens.  The order: `start` first; per
stage `stage` or `skip`; inside a stage `cmd`, then `progress` and
`warning` while it runs, then `cmd_done`; `stage_done` or `failed`; `end`
last.  Close may have `warning`s after its last `cmd_done` too.

```text
{"event":"start","format":"bko-holt-events","schema":1,"version":"0.3.0","generated":"2026-11-24T11:21:00Z","pid":4711,"commit":true,"dry_run":false,"stages":["partition","assemble","format","mount","restore","boot","close"],"stage_commands":{"partition":6,"assemble":4,"format":7,"mount":9,"restore":3,"boot":21,"close":8},"plan_sha256":"51d0…","log":"/run/bko-holt/log/load.log","layout":{"hostname":"lovelace","generated":"2026-11-22T01:00:11Z"}}
{"event":"stage","stage":"partition","commands":6}
{"event":"cmd","stage":"partition","n":1,"of":6,"kind":"run","argv":["wipefs","--all","/dev/nvme0n1"],"env":[["LC_ALL","C"]],"why":"sda -> /dev/nvme0n1: clear the old table and signatures"}
{"event":"cmd_done","stage":"partition","n":1,"status":0,"signal":null,"secs":0.04}
{"event":"stage_done","stage":"partition","secs":2.1,"checked":true}
{"event":"skip","stage":"assemble","state":"nothing","why":""}
{"event":"stage","stage":"restore","commands":3}
{"event":"cmd","stage":"restore","n":3,"of":3,"kind":"run","argv":["rustic-bko","--repository","sftp://nas.local/backotter/lovelace","--password-file","/run/bko-rescue/k/1","--json-progress","--progress-interval","1s","restore","--numeric-id","a7f3c901","/mnt/bko-target"],"env":[["LC_ALL","C"],["RUSTIC_STRICT_EXIT","true"]],"why":"snapshot a7f3c901 of sftp://…","archiver":{"part":1,"parts":1}}
{"event":"progress","stage":"restore","n":3,"part":1,"parts":1,"bytes":4113000448,"total_bytes":61203000000,"secs":82,"errors":0}
{"event":"warning","stage":"restore","n":3,"source":"archiver","text":"restore /var/lib/x: setting extended attributes failed: …","item":"/var/lib/x"}
{"event":"cmd_done","stage":"restore","n":3,"status":0,"signal":null,"secs":1042.7}
{"event":"stage_done","stage":"restore","secs":1043.0,"checked":true}
{"event":"failed","stage":"boot","n":7,"code":"cmd_failed","program":"grub-install","argv":["grub-install","…"],"status":1,"signal":null,"text":"grub-install failed (exit status: 1):\n    EFI variables are not supported on this system.","tail":["EFI variables are not supported on this system."],"log":"/run/bko-holt/log/load.log"}
{"event":"end","exit":1,"stopped":false,"secs":1101.4}
```

Every event has `event`.  The rest:

| Event | Fields | Notes |
|---|---|---|
| `start` | `format`, `schema`, `version`, `generated`, `pid`, `commit`, `dry_run`, `stages` (names, strings, as the demo reads them), `stage_commands` (name to count), `plan_sha256` (this run's, J20), `log` (path, or null without `--commit`), `layout` (`hostname`, `generated`) | Always first.  `pid` is load's own, for a restarted bko-rescue to find it alive; the stop request takes the pid from the lock (J8).  In a dry run bko-rescue stops at once unless `dry_run` is true and `commit` false. |
| `problems` | `problems` (as the plan's), `exit` 4 | Only when the checks found problems: nothing ran, or, after a `stage`, that stage ran nothing (layload.md, "The marks").  Then `end`. |
| `stage` | `stage`, `commands`, `unseen` | A stage begins.  `unseen` (since 2027-01-01; only at `boot`, without `--commit`, where the target has no restored system yet): a sentence for people, that the plan can't say what the commands will find in the files, and that the real run stops there if they aren't back.  Text mode prints the same. |
| `skip` | `stage`, `state` (`done`, `nothing`), `why` | `--through` skipped it as text mode does ("done already"), by status's rows as `--json` reads them (restore needs its mark, J10).  Also `--only snapshots` where the plan has no such stage (`nothing`; exit 0).  `--through` says nothing of that stage then. |
| `cmd` | `stage`, `n`, `of` (within the stage), `kind`, `argv`, `env` (pairs, `LC_ALL=C` first), `why`, `path` (write), `dev` (check), `stdin_bytes`, `private`, `archiver` (`part`, `parts`, on a command tagged as running the archiver), `runs_dry` (the dry run's archiver only) | Without `--commit`, the same with `would: true` (false with it), and no `cmd_done`.  In a dry run under `BKO_HOLT_NO_COMMIT`, the restore's archiver command also has `runs_dry: true`: it runs read-only as `restore --dry-run` ("The dry run, end to end", step 6), its `progress` and `warning` events follow it, and it still has no `cmd_done`; `argv` is the plan's, without what load adds to run it dry.  Long argv elements as in "Common rules". |
| `progress` | `stage`, `n`, `part`, `parts`, `bytes`, `total_bytes` (null until known), `secs`, `errors` | From the archiver's `status` lines on its stdout (through an `sh -c` too), at most once a second for the first hour of the command, counted from the command's own start, then at most once every 5 s (open question 7); the last one always.  `errors` counts the `warning` events of this command so far (rustic's own `error_count` is 0 in a restore). |
| `warning` | `stage`, `n`, `source` (`archiver`, `cmd`), `text`, `item` (archiver only), `now` (true, or absent) | The archiver's `[WARN] restore PATH: ...` lines on its stderr (colour codes stripped, `item` the PATH); a `warns` command's `warning:` lines, which text mode prints on stderr.  With the boot stage's first command, or the restore stage's next one after its copy (`cmd` too): what an earlier boot stage had kept is discarded, was discarded, or may be of an earlier tree (layload.md, "The marks").  While a command runs, a target disk whose node in /dev is gone (`cmd`, 2026-12-28), with `now`: true, as the run may never end (a ZFS pool waits for its disk): bko-rescue shows it at once, after "Now:".  After close's last `cmd_done` and before its `stage_done` (`cmd`, 2027-01-02), with that command's `n`: one for each md member, spare or journal that close names as missing, with the text that status has in close's `why`. |
| `snapshot_failed`, `snapshot_skipped` | `stage` (`snapshots`; `restore` for one of the live system's that doesn't end the stage, as its ID isn't the one that a line of fstab goes by), `n`, `path`, `at` (or null), `cause`, `kept_as` (or null), `text` | A btrfs snapshot that isn't live failed, or isn't tried as its btrfs's top level couldn't be mounted.  The stage goes on without it: no `failed`.  `path` is its path in the btrfs (null: a step after all of them failed), `at` its place in the restored tree, as the backup has it (null: its files are there, only its flag or quota isn't), `kept_as` null: what is left of it is settled once all are made, and `failed`'s `missing` has it, `text` all of it as a sentence.  The command's `cmd_done` follows, with its status.  Added at schema 1. |
| `silent` | `stage`, `n`, `secs` | The command now running has written nothing for `secs` seconds: at 5 minutes, then each time as long again (10, 20, 40...).  No sign that it failed: a copy, a mkfs or a dd can be silent for hours, and load leaves it running.  Text mode says it on stderr and in the log. |
| `cmd_done` | `stage`, `n`, `status` (exit code, or null), `signal` (or null), `secs` | |
| `stage_done` | `stage`, `secs`, `checked`, `would_restore` (the dry run's `restore` only) | `checked`: after the read-back showed it done; false in a dry run, which reads nothing back.  `would_restore`, when the dry run's archiver ran (open question 5): `files` and `dirs` (to restore, from its `Files:`/`Dirs:` lines; null if it printed none), `bytes` (its `total restore size`, which rustic-bko prints rounded to a tenth of its unit, e.g. `293.0 KiB`, in bytes; null if none), `size` (that text, several joined by ` + `), `ran` (archiver commands run dry), `not_run` (the other archiver commands, a shared btrfs snapshot's script, left as `would`: the stage's, and those of `snapshots` if the run has it; their content isn't in the figures).  Absent otherwise. |
| `restart_needed` | `stage` (`partition`), `next` (the stage the run would have run: the first after partition it doesn't skip), `why` (as text mode's stderr line) | On Haiku only (RT14): it publishes a new table's partitions at boot, so the format stage would find no device for them.  Before any stage after partition of a committed run while the restart mark names this boot (after partition's `stage_done` in a `--through`, or first in an `--only` run); the run ends there, exit 6.  `--only partition` and a dry run don't stop. |
| `stopping` | `signal` | SIGTERM, SIGHUP or SIGINT was taken (open question 6; the first one's name); the run ends after the command now running (J7). |
| `keys_done` | `stage` (`boot`; `snapshots` in a run of that stage without `boot`, which wipes the `--wipe-secret` files at its end), `n` | Open question 25: the boot stage's key steps ran and its wipe of `RUN_DIR/keys` and of every `--wipe-secret` file (command `n`) did; right after that command's `cmd_done` (before keys.done is written, so a failure to write it comes as a `failed` after it), once a run, never in a dry run.  In `snapshots`, `n` is the last command that ended; only `stopping`, or events of snapshots that were skipped, may come between.  A `snapshots` stage that is skipped or refused wipes nothing and writes none.  The front end wipes any key and password file of its own it didn't pass as `--wipe-secret`; nothing waits for it.  An older bko-holt writes none. |
| `failed` | `stage`, `n` (or null), `code`, `program`, `argv` (both null when no step failed: the lock, a mark), `status`, `signal`, `text` (as text mode's stderr line), `tail` (the last 5 lines of the command's stderr, as now; every repository URL's password in them `REDACTED`, "Secrets" 9), `log`, `missing` (with `snapshots_failed` only: a list as status's `snapshots_missing`, those that the backup hasn't got too) | Then `end`.  Codes below. |
| `end` | `exit`, `stopped`, `secs`, `snapshots_missing` (how many failed; left out when it is 0) | Always last, also after a failure, a stop, problems or a panic (a panic hook writes `failed` with `internal`, then `end` with 101). |

- Only SIGKILL, power loss or a write error on stdout can leave a stream
  without `end`; bko-rescue then reads the exit status (Linux:
  `systemctl show -p ExecMainStatus`; elsewhere the wait or the run's lock)
  and says "bko-holt ended without its end event", as the demo does.
- A `progress` event is at most ~200 bytes, at most one a second for the
  command's first hour and one every 5 s after (open question 7, measured
  from the archiver command's own start): one events file, no rotation; a
  20-hour copy writes ~17,300 of them, ~3.3 MiB (~14 MiB at one a second).
  *Check* at RT10f against the stick's RAM (rescue-tui's follower reads 4
  MiB a tick).
- `n`/`of` count within the stage, not the run: the stages a `--through`
  run skips are known only when reached (status is read per stage).  The
  fake's run-wide `n`/`of` change with it (a meaning change at schema 1,
  allowed while the stream is provisional).
- `archiver.parts` is the number of commands in the stage tagged as
  running the archiver: an upper bound, since a shared snapshot's script
  runs it on one branch only; a part that doesn't run it shows no
  progress, and the next part's `progress` restarts the bar.

### `bko-holt-stick` (D11, RT10k)

`bko-holt stick --json`: the config partition of the disk this system
booted from, read the way `stick-config.md`'s "Finding the config at
boot" says (the boot disk only, never a scan for the label), mounted
nowhere: read through the whole disk's device at the partition's offset (on
Linux through the partition's own, past the page cache: the whole disk's
keeps an old copy when the partition is written to between two reads) by
a FAT reader of bko-holt's own (`src/fatfs.rs`: the dump's `probe/fat.rs`
reads boot sectors only, the *Check* settled at RT10k).

```json
{"format": "bko-holt-stick", "schema": 1, "version": "0.3.0", "generated": "…", "dry_run": false,
 "boot_disk": {"node": "sdc", "found_by": "cdrom_mount"},
 "config": {"state": "ok", "partition": 3, "label": "BACKOTTER", "why": null, "dev": "/dev/sdc3"},
 "config_from": "stick", "ram_copy": null,
 "image": {"image_id": "6f1c…", "platform": "linux", "built": "…", "system_schemas": [1], "dump_schemas": [1],
           "holt_features": ["no_commit_env", "…", "snapshot_layout"]},
 "stick": {"stick_id": "…", "name": "drawer stick"},
 "here": {"dmi_uuid": "5a6b…"},
 "machines": [
   {"install_id": "0b7e…", "path": "backotter/machines/0b7e…/system.json",
    "state": "ok", "why": null, "schema": 1, "known_schema": true,
    "hostname": "lovelace", "os": {"id": "debian", "version_id": "13"},
    "written": "2026-11-22T01:00:11Z", "sequence": 42, "dmi_uuid": "4c4c4544-…",
    "this_computer": false,
    "repository": {"kind": "sftp", "url": "sftp://nas.local/backotter/lovelace"},
    "repository_id": "a3f9…", "keyboard": null, "time": null,
    "password_hint": null,
    "layout": {"state": "present", "code": null, "bytes": null},
    "layouts_since": "2026-12-01T02:00:03Z"}
 ],
 "notes": [{"code": "settings_unknown_keys", "text": "backotter/settings.json has keys this bko-holt doesn't read, ignored: colour"}]}
```

- **The boot disk** (`found_by`): Linux, the disk casper mounted at
  /cdrom (`cdrom_mount`, mountinfo, then sysfs for partition N's start and
  size, as `stick/linux/config-checks.sh`), or, run from RAM (`toram`:
  /cdrom a tmpfs), the disk of the partition the command line's
  `live-media=/dev/disk/by-partuuid/…` names (`live_media`,
  docs/design/rescue-ram.md, R3c); FreeBSD, NetBSD, OpenBSD and
  DragonFly, the disk the root file system is on (`root_mount`: a GEOM
  label through `glabel status`, a wedge through `dkctl`, a DUID through
  `hw.disknames`, a devfs alias through its link or its device number);
  Haiku, /boot's (`boot_mount`); illumos, whose root is in RAM, the disk
  whose partition N has the marker's size and, in its first sector, its
  label and serial (`marker_scan`), and two such disks are `two_sticks`.
  On Linux the stick found is held to bko-stick-lib's two-stick guard
  (ro-boot.md, "Two sticks"; `two_sticks_linux`, 2026-12-09), read from
  udev's records (`/run/udev/data`, as lsblk reads them), no disk read,
  nothing written: `two_sticks` when a stick tool refused in this boot
  (`/run/backotter/refused-two-sticks`), when another disk with hardware
  behind it has a partition with the PARTUUID of the one this system runs
  from (an identical copy), when `live-media=` (through
  `moved-partuuids`) names a partition /cdrom's isn't, or, with no
  `live-media=`, when another such disk carries an ISO 9660 and a partition
  labelled BACKOTTER (the shell's look inside an ISO 9660 for
  `.disk/backotter.json` needs a mount, so isn't made).  `why` says which
  and names the disks; the copy made at boot never stands in.
  Partition N is the table's entry N (MBR slot N-1).  The marker is
  `/cdrom/.disk/backotter.json` on Linux, `/boot/.disk/…` on Haiku,
  `/.disk/…` elsewhere.
- **The copy made at boot** (`config_from`, `ram_copy`; rescue-ram.md,
  R5): on Linux, key-access copies the config partition's stick.json,
  settings.json (settings.toml too, an older stick's, so the copy gives
  the stick's note) and each machine's system.json, system.prev.json and
  their `.sha256` into `/run/backotter/config/` (`stick.rs`'s
  `RAM_COPY`, root only), each within the limit below, with
  `source.json` (format `backotter-config-copy`: `partuuid`,
  `fat_serial`, `label`, `image_id`, `copied`, `complete`, `bytes`,
  and `left_out`: the folders of `backotter/machines/` it didn't copy,
  `[{name, why}]`, `why` `not_install_id` or `over_limit` (past the
  first 64 install IDs by name), at most 100 of them, each name cut to
  64 characters; rescue-ram.md, L4).
  The stick is read whenever it is there: `config_from` `stick`.  When
  the stick this system was started from isn't there (none where /cdrom
  or `live-media=` says, or, found by `live_media`, a partition there
  that isn't the marker's: another stick in its place), the copy is
  read instead, the same way (each file its limit, each system.json its
  checksum): `config_from` `ram_copy`, `ram_copy` the copy's
  `partuuid`, `fat_serial`, `label`, `image_id` (the marker's, which
  source.json must match, with the serial and label, or the copy is
  `damaged`), `copied` (UTC, null when not one) and `complete` (false:
  the copy left files out for this computer's memory, with the note
  `ram_copy_incomplete`; a source.json whose `complete` is missing or
  isn't a boolean counts as false); the folders in `left_out` give the
  notes the stick itself would, with the same words
  (`machines_not_install_ids` by the count of `not_install_id`, and
  `machines_over_limit` by the install IDs copied plus the count of
  `over_limit`; an entry with another `why` counts for nothing, and no
  name is used); `boot_disk` and `config.dev` are null (there
  is nothing to write to), and the first note, `config_from_ram_copy`,
  says why the stick wasn't read.  The copy is taken only from a
  directory of this user's that no one else may write, and no file in
  it is read through a link.  Neither (no stick, no copy): the stick's
  own `missing` or `damaged`, as before.  `config_from` is null when
  `config.state` isn't `ok`, `ram_copy` null unless it is `ram_copy`.
  The BSDs', Haiku's and illumos' images make no copy.  A document from
  a bko-holt before R5 has neither member.  The copy is wiped if
  nothing later reads it (approved 2026-12-10 by
  the user; not built: this reader and bko-rescue's waiting reports
  still read it later, rescue-tui.md's "Passwords").
- `config.state`: `ok`; `missing` (no marker: not started from a stick;
  no partition N: a file-copying writer, or a CD); `damaged` (partition N
  of another size, not FAT, another FAT serial or label, stick.json
  missing, not JSON or for another image: repartitioned, reformatted or
  damaged); `two_sticks` (illumos: two disks match the marker; Linux: the
  two-stick guard above);
  `unreadable` (not root, or the disk can't be opened).  `why` says which,
  in words, null with `ok`.  Not `ok`: `stick` is null and `machines`
  empty.  `dev` is partition N's own device where the system names one
  (`/dev/sdc3`, `/dev/da0s3`, `/dev/dk2`, `/dev/sd0i`,
  `/dev/dsk/c2t0d0s3`, `/dev/disk/usb/0/0/2`), for bko-rescue's restore
  logs; null when it can't tell.
- `machines[]`, one per directory of `backotter/machines/` named by an
  install ID (a UUID: any other directory is left out, by count in the
  note `machines_not_install_ids`, its name never in a path), sorted by
  name, at most 64 (more: note `machines_over_limit`).  `state`: `ok`,
  `checksum_bad` (the file doesn't match its `.sha256`, or that isn't
  `sha256sum`'s line), `checksum_missing`, `schema_unknown` (a schema
  this bko-holt or the image's `system_schemas` doesn't read),
  `unreadable` (missing, over 64 MiB, not JSON, not `backotter-system`,
  its `machine.install_id` missing or not its directory's (named in `why`
only when it is a UUID), a string field over 4 KiB
  or a `keyboard`/`time` section over 16 KiB); any but `ok` can't be
  chosen, and `why` says why.  A damaged copy that still parses gives its
  fields (the hostname it names), so the screen can name it.
  `this_computer` compares `dmi_uuid` with `here.dmi_uuid` (case aside),
  when that names one computer: not a firmware placeholder (all zeros,
  all Fs, not a UUID, or `stick.rs`'s `DMI_UUID_PLACEHOLDERS`), and only
  when one row matches; two or more (cloned machines, or one reinstalled
  under a new install ID) are none, with the note
  `this_computer_ambiguous`, so nothing wrong is preselected.
  `here.dmi_uuid` is Linux's (sysfs, as read), null elsewhere, as the
  plan's `here`, so off Linux no row is "this computer" yet.
- `layout` (open question 18): whether the machine's system.json
  carries its disk layout, judged as `stick --copy` judges it.
  `present`: its `layout` is a JSON object.  `left_out`: it has no
  `layout`, and `layout_left_out` says why (the backup tool left it out
  for the stick's room, open question 16): `code` is `system_too_big` or
  `stick_full` (`stick.rs`'s `LAYOUT_LEFT_OUT_CODES`), null for any other
  code; `bytes` is the whole file's size when `code` is named and it is a
  number (for `system_too_big`, only over `SYSTEM_MAX`), else null.
  `none`: no `layout`, or one that isn't an object, and no reason.  `code`
  and `bytes` are null but for `left_out`.  The whole member is null when
  the file couldn't be judged (not JSON, not `backotter-system`, another
  install ID), so an `ok` row always has one.  The layout itself is never
  read here: `present` doesn't say load takes it (`stick --copy`'s
  `layout_refused` does), so the scan costs no more than the parse it
  already does.  A row from a bko-holt before this has no member.
- `layouts_since` (open question 22): system.json's `layouts_since`, the
  time of the machine's first snapshot that held its own system.json
  (stick-config.md's "system.json"), as `YYYY-MM-DDTHH:MM:SSZ` (UTC,
  whole seconds; `stick.rs`'s `is_utc_stamp`).  Null when system.json has
  none (every machine until the backup tool writes it); a null there is
  read as none (the writer leaves the key out).  Any other value
  makes the row `unreadable` ("its layouts_since isn't a time in UTC"),
  and the member null: bko-rescue would otherwise take a backup that
  holds no layout for one from before.  A row from a bko-holt before this
  has no member.  The api's `features` lists `layouts_since` since open
  question 32 (385dda00); bko-rescue says on Disks when it can't tell.
- `keyboard` and `time` are system.json's top-level sections of those
  names passed on as they are.  Until the backup tool writes them (or
  where it left one out), the dump's own sections in system.json's
  `layout` stand in (RT10l; `stick.rs`'s `SECTIONS_FROM_LAYOUT`, a
  default taken there), `at_setup` null in them.  Null when neither has
  one (a layout dumped before RT10l): the screens then say US English
  and UTC.  The 16 KiB limit holds for either.
  `password_hint` is system.json's top-level `password_hint`
  (rescue-screens' open question 2; the key is `stick.rs`'s `HINT_KEY`).
- `repository.drive` (bko-backup.md, "Targets and repository layout";
  2026-12-22): when system.json's `backup.repository.drive` is an object
  (a local backup drive, which bko-backup names by its file system, its
  `url` null), the row's `repository` carries it as `{uuid, label,
  serial, fstype, path, luks_uuid}`, each a string or null (`luks_uuid`,
  the LUKS container's, null for a drive that isn't encrypted and in a
  backup from before 2026-12-23; a member longer than
  `FIELD_MAX` makes the row `unreadable`), for bko-rescue to find the
  drive by; otherwise the row has no `drive`.  A settings.json override
  of the URL replaces the whole `repository`, the drive with it.
- `stick.name` and each row's `repository.url` take the stick's
  `backotter/settings.json` into account (open question 4, built
  2026-12-09; stick-config.md's "settings.json, and editing by hand"),
  read like stick.json (the same 64 KiB limit; on the copy made at boot,
  the copy's), with the crate's own `json.rs`, a UTF-8 byte-order mark
  skipped.  `name` is its `name` (null for none or `""`; at most
  `stick.rs`'s `NAME_MAX`, 128 bytes, no control character).  A row whose
  install ID has `machines[ID].repository_url` (IDs compared without
  regard to case) takes it as its `repository.url`; its `kind` stays when
  the URL starts with that kind and a colon (`sftp:`), else null; a row
  with no `repository` gets one.  The URL is passed on as a system.json's
  is (at most `FIELD_MAX`), and refused, with the note
  `settings_url_refused` naming the machine (never the URL), when it is
  empty, has a blank or a control character, starts with `-` (it would
  read as an option), or holds a password (load's
  `repo_has_password`); that machine's own URL stands and the rest of the
  file applies.  Keys starting with `_` are ignored without a word; any
  other key this bko-holt doesn't read is the note
  `settings_unknown_keys` (the first 8 named), not an error.  A file that
  can't be read (too big, not UTF-8, not JSON: "at line L (byte B)" of
  the file as it is), isn't `backotter-settings` schema 1, or breaks the
  schema (a `name` that isn't a string or null, `machines` not an object,
  a key there that isn't an install ID, one twice, an entry that isn't an
  object, a `repository_url` that isn't a string or null, a key twice in
  the same object) gives nothing, fail closed: the note
  `settings_unreadable` says why, `name` is null and no override applies;
  the stick stays usable.  An older stick's `settings.toml` is never read
  (nothing ever had a TOML reader): when it is there and settings.json
  isn't, the note `settings_ignored` says so ("…isn't read: this image
  reads backotter/settings.json…") and nothing applies.  No settings
  file: no note.
- Exit 0 when `config.state` is `ok`, 1 when not (the document says why),
  2 for bad arguments (`bko-holt-error`).  Allowed under
  `BKO_HOLT_NO_COMMIT` (it reads only).  `--sysroot DIR` reads a Linux
  tree instead, for tests (as dump's).
- The layout itself isn't in the document, only the row's `layout`
  state: `stick --copy` writes it to a file for load (below; open
  question 8, answered).
- `image` is what the marker says: `system_schemas`, and `dump_schemas`
  (the dump schemas the image's bko-holt load reads, open question 11),
  null when the marker is from before markers named them.  Such an image
  reads dump schema 1 only (`stick.rs`'s `DUMP_SCHEMAS_UNNAMED`).
  `holt_features` (open question 21) is the image's bko-holt's api
  `features`, as the image build took them (`marker.py --holt-api`); null
  when the marker is from before markers named them.  Informational: the
  running bko-holt is the image's, and `stick --copy` refuses a layout it
  can't read (`layout_refused`).
- `password_hint` is text the user wrote and may name things a report
  shouldn't hold: bko-rescue gives it to report-bug as text to strip
  (`--strip-file`, RT10i: a file of strings the Redactor replaces as
  "other identifiers"), and never writes it into its own log or a stick
  document.

### `bko-holt-stick-copy` (open question 8)

`bko-holt stick --copy INSTALL_ID OUT --json` (`--sysroot DIR` as
`stick`'s): the disk layout machine INSTALL_ID's system.json carries,
written to OUT for `load`.  It finds the config partition as `stick
--json` does, but reads and judges only the directories named by the ID
(the other machines are counted, not read).  It keeps the bytes of that
system.json, checks its `.sha256` on them, and parses the dump from those
same bytes: the stick isn't read again between the check and the write.

```json
{"format": "bko-holt-stick-copy", "schema": 1, "version": "0.3.0", "generated": "…", "dry_run": false,
 "install_id": "0b7e…", "path": "backotter/machines/0b7e…/system.json",
 "out": "/run/bko-rescue/s-1-0/layout.json", "bytes": 55497,
 "sha256": "…", "system_sha256": "…", "luks_headers": 0}
```

- What OUT holds: system.json's top-level `layout`, the whole `bko-holt
  dump` document (stick-config.md's system.json; a default chosen here,
  open question 10), printed again as dump prints it (json.rs's
  `pretty`).  It is the same JSON as the checked bytes, not always the
  same bytes: OUT is byte for byte the dump only when system.json holds
  it as dump printed it.  So OUT is a dump, and `load` takes it as it
  takes any: load, text mode and `report-bug` are unchanged.  `bytes` and
  `sha256` are OUT's, `system_sha256` the checked system.json's.
- Its own check: the `layout` must be a document `load`'s
  `Layout::from_json` takes (format `bko-holt`, a schema it reads, a
  supported OS, a dump made as root) before OUT is written.  A layout
  that kept LUKS2 headers (`storage.luks_headers` not empty: an Ubuntu
  Core's encryption, or `dump --keep-luks-header`) is copied, and
  `luks_headers` counts them: bko-rescue then fetches them from the
  backup ("bko-holt-luks-headers", open question 12).  One whose list
  couldn't be fetched (a file name dump never makes, two the same, no
  SHA-256, a size no header has: `luksfetch::entries`) is
  `layout_refused`, said at the copy, not at the first plan.
- The machine: INSTALL_ID must be a UUID (else exit 2, `bad_args`, not
  echoed), matched case aside among the machine directories `stick
  --json` would list.  `--copy` takes its two values whatever they are:
  `--copy ID -h --json` is `bad_args`, not the help.
- OUT is checked before the stick is read, as `recovery-words`' OUT
  (`recoverycmd::out_unsafe`): absolute, not there yet, in a real
  directory of bko-holt's effective user with no group or other bits;
  else exit 2, `out_unsafe`.  It is written `O_CREAT|O_EXCL`, mode 0600,
  synced; a write that fails after OUT was made is zeroed and removed.
- Refusals are `bko-holt-error` documents, exit 1: `config_not_ok` (the
  config partition isn't `ok`: its state and why), `no_such_machine`,
  `two_machines` (two directories named by the ID, case aside),
  `machine_not_ok` (its row isn't `ok`: `checksum_bad`,
  `checksum_missing`, `schema_unknown`, `unreadable`, with its why),
  `no_layout` (no `layout`, or one that isn't a document: a system.json
  of today; one the backup tool wrote without its layout for the stick's
  room says so in the words, from its `layout_left_out`, open question
  16; the row's `layout` said the same before the copy, open question
  18), `layout_refused` (load wouldn't take it, or its kept LUKS
  headers can't be fetched), `copy_failed` (OUT couldn't be written: nothing left there,
  or, when a file appeared there after the check, that file left as it
  is).
- Exit 0 when OUT is written, 1 refused, 2 bad arguments.  Read-only
  toward every disk; allowed under `BKO_HOLT_NO_COMMIT`.  Without
  `--json` it refuses (exit 2), as `stick` does.
- The layout names hosts, disks and paths as a dump does; no secret is in
  it (stick-config.md: no secret ever goes in system.json).  bko-rescue
  keeps OUT in the session's 0700 directory, removed with it.

### `bko-holt-luks-headers` (open question 12)

`bko-holt luks-headers LAYOUT DIR --repo REPO --password-file FILE
[--ssh-key FILE] [--snapshot ID] [--archiver PROGRAM] --json` (or
`--repo-file FILE` for `--repo`: `repo_file` above): the LUKS2
headers the dump
LAYOUT kept (`storage.luks_headers`: `dump --keep-luks-header DEV`, or
`--keep-luks-header all` for every LUKS2 container (a stick backup's,
stick-stacks D4), and an Ubuntu Core's encrypted partitions always),
fetched from the backup into
DIR for `load LAYOUT --luks-header-dir DIR` (`src/luksfetch.rs`).

```json
{"format": "bko-holt-luks-headers", "schema": 1, "version": "0.2.6", "generated": "…", "dry_run": false,
 "layout": "/run/bko-rescue/s-1-0/layout.json", "dir": "/run/bko-rescue/s-1-0/h",
 "snapshot": "a7f3c901", "repo_dir": "/.bko-holt/luks-headers",
 "headers": [{"device": "vda5", "label": "ubuntu-data-enc",
   "file": "luks2-header-bc000000-0000-4000-8000-00000000000c.img",
   "path": "/run/bko-rescue/s-1-0/h/luks2-header-bc000000-0000-4000-8000-00000000000c.img",
   "from": "a7f3c901:/.bko-holt/luks-headers/luks2-header-bc000000-0000-4000-8000-00000000000c.img",
   "bytes": 16777216, "sha256": "…"}]}
```

- Where they are: in the backup, in the same snapshot as the system's
  files, at `/.bko-holt/luks-headers/FILE` (`luksfetch::REPO_DIR`, beside
  Qubes's `/.bko-holt/raw`), FILE the name dump gave it.  The backup tool
  puts them there (stick-config.md, "LUKS2 headers in the backup"); the
  repository is encrypted.  load's restore leaves that directory out of
  every tree, whatever the layout kept (`!/.bko-holt/luks-headers/**`,
  `!/.bko-holt/luks-headers`, `!/.bko-holt/system.json`,
  `!/.bko-holt/source-open.json` (the opener's document a stick backup of
  stacked disks keeps, stick-stacks.md E3), and `!/.bko-holt/**` and
  `!/.bko-holt` when no raw volume is under it: six `--glob` arguments
  when nothing else is left out, else lines of its glob file): key
  material never
  lands on the restored disks, nor the backup tool's directories, even
  when the layout given is another backup's.  Approved 2026-12-10 by the
  user: `!/.bko-holt/source-open.json` always (built 2026-12-10,
  ad7a9fb7), and `!/.bko-holt/**` beside `!/.bko-holt` when the layout
  has no raw volumes (`!/.bko-holt` leaves out the one path it names,
  not what is under it: stick-backup.md, B6), built 2026-12-14
  (load/commands.rs's `restore`): a file under `/.bko-holt` that no
  other glob names no longer comes back.
- How: for each header, the archiver's `dump` of that one file, read-only
  toward the repository and every disk: `rustic-bko --repository REPO
  --password-file FILE --no-progress dump SNAPSHOT:/.bko-holt/luks-headers/FILE`
  (restic-bko's takes `SNAPSHOT PATH`; a `SNAPSHOT:SUBPATH` snapshot puts
  SUBPATH first, as load's raw volumes do).  `from` is what the dump was
  given.  At most the dump's `bytes` and one more are read (256 MiB when a
  dump from before `bytes` has none), into a buffer of at most 1 MiB at
  first that grows by copying, each old copy zeroed; the last is zeroed
  after.  An allocation that fails is `header_fetch_failed`, not an abort.
- The check, each file before it is kept (`luksfetch::check_bytes`, the
  shared check): the dump's `bytes`, then its `sha256`.  A header that
  isn't the dump's (another snapshot's: a layout that isn't the
  snapshot's own, such as the stick's copy for a backup that holds none,
  open question 15) is `header_mismatch`; one the archiver couldn't read (no such
  file, a wrong password, the repository not there) is
  `header_fetch_failed`, with the last line the archiver said (a URL's
  password redacted).
- DIR is checked before anything is read, as `stick --copy`'s OUT
  (`recoverycmd::out_unsafe`): absolute, not there yet, in a real
  directory of bko-holt's effective user with no group or other bits;
  else exit 2, `out_unsafe`.  It is made 0700, each header in it
  `O_CREAT|O_EXCL`, 0600, synced.  Any failure leaves nothing: what was
  written is zeroed and removed, and DIR too.  A layout that kept none:
  exit 0, DIR made, empty.
- Under `--json` the password file is required (nothing asks) and
  checked as load checks key files ("Secrets" 4); a `--repo` with a
  password in it is refused (exit 2, `bad_args`).  The layout must be one
  load takes (`layout_unreadable`, `layout_not_json`, `layout_refused`,
  exit 1), and its list one that can be fetched (`layout_refused`).
  Without `--json` it is the same, a line a header on stdout (a restore
  by hand), and the archiver may ask for the password.
- Exit 0 when every header is in DIR, 1 refused or failed (nothing left),
  2 bad arguments.  It writes no disk: allowed under `BKO_HOLT_NO_COMMIT`.
  `RLIMIT_CORE` is 0 for it and the archiver.
- The backup tool runs the same command on the snapshot it just made, as
  its read-back: the headers that snapshot holds are the ones its layout
  names.

### `bko-holt-snapshot-layout` (open question 15)

`bko-holt snapshot-layout OUT --repo REPO --password-file FILE [--ssh-key
FILE] [--snapshot ID] [--install-id ID] [--archiver PROGRAM] --json` (or
`--repo-file FILE` for `--repo`): the
disk layout the
snapshot's own system.json carries, read from the backup and written to OUT
for `load` (`src/snaplayout.rs`; stick-config.md's "Which copy wins", step
2).

```json
{"format": "bko-holt-snapshot-layout", "schema": 1, "version": "0.2.6", "generated": "…", "dry_run": false,
 "snapshot": "3be04d2a", "from": "3be04d2a:/.bko-holt/system.json",
 "install_id": "0b7e…", "sequence": 40, "written": "2026-11-20T02:00:03Z",
 "out": "/run/bko-rescue/s-1-0/layout.json", "bytes": 88170,
 "sha256": "…", "system_sha256": "…", "luks_headers": 2}
```

- Where it is: in every snapshot the backup tool makes, at
  `/.bko-holt/system.json` (`snaplayout::SYSTEM_PATH`, beside the kept
  headers' `/.bko-holt/luks-headers`), the same envelope as the stick's
  copy and always with its `layout` (stick-config.md, "Which copy wins").
  A `SNAPSHOT:SUBPATH` snapshot puts SUBPATH first, as `luks-headers`
  does.
- How: the archiver's `dump` of that one file, read-only toward the
  repository and every disk, as `luks-headers` reads a header (the same
  `luksfetch::Fetch` and `run_dump`).  At most
  `SNAPSHOT_SYSTEM_MAX` (`LAYOUT_MAX` and `SYSTEM_MAX`, 1088 MiB) and one
  more byte are read: the backup's copy has no stick to fit, so it may be
  bigger than a stick's.
- The check, as `stick --copy` checks the stick's: a
  `backotter-system` document, of a schema in `SYSTEM_SCHEMAS`, its
  `machine.install_id` a UUID and, with `--install-id`, that machine's
  (case aside); its `layout` an object `Layout::from_json` takes, and its
  kept headers a list `luksfetch::entries` takes.  No `.sha256`: the
  repository authenticates what it holds.  `luks_headers` counts the kept
  headers; bko-rescue then fetches them from the same snapshot.
- What OUT holds: that `layout`, printed as dump prints it, at most
  `LAYOUT_MAX`.  OUT is checked first as `stick --copy`'s is
  (`recoverycmd::out_unsafe`), written `O_CREAT|O_EXCL`, 0600, synced.
  `bytes` and `sha256` are OUT's, `system_sha256` the system.json's.
  `sequence` and `written` are system.json's, null when absent.
- Refusals, exit 1, nothing left in OUT: `no_system_json` (the snapshot
  holds no system.json: a backup from before the backup tool kept one; told
  only by the archiver's own words for a path a snapshot doesn't hold,
  rustic-bko's "Node `.bko-holt` not found in tree." or the same for
  `system.json`, both recorded by record-snaplayout.py; restic-bko's
  `path "…" not found in snapshot`, from its source and its dump run by
  hand 2026-11-26, since holt's restic-bko argv can't run yet; in text
  mode with no `--password-file` the archiver's words go to the terminal
  unread, and the line says so), `system_fetch_failed` (every other failure of the
  archiver: a wrong password, a repository or snapshot not there, a
  SUBPATH not there), `system_refused` (not JSON, not backotter-system,
  an unknown schema, no or a bad install ID, another machine's, too big),
  `no_layout`, `layout_refused`, `copy_failed`.  A caller may fall back
  to the stick's copy for `no_system_json` only.
- Arguments as `luks-headers`': under `--json` the password file is
  required and checked as load checks key files; a `--repo` with a
  password in it, an `--install-id` that isn't a UUID (not echoed): exit
  2, `bad_args`.  Without `--json` it is the same, one line on stdout, and
  the archiver may ask for the password.  It writes no disk: allowed under
  `BKO_HOLT_NO_COMMIT`.  `RLIMIT_CORE` is 0.
- The layout names hosts, disks and paths as a dump does; no secret is in
  it.  bko-rescue keeps OUT in the session's 0700 directory, as it keeps
  the stick's copy.

### `bko-holt-source` (stick-stacks S2)

`bko-holt source open --disk DISK... [--key-file NAME=FILE]... [--altroot
DIR] [--allow-uncovered] --json` and `bko-holt source close --json`: a
machine's internal disks opened offline, read-only, layer by layer, and its
installed system mounted read-only at the altroot (`/mnt/bko-src`) by its
own fstab and ZFS properties, for the stick's backup or a dump to read
(`src/source/`; stick-stacks.md section 1 and S2, the first part of
clonezilla-lessons.md's CL8).  Root and Linux only (else exit 2,
`not_root` or `bad_args`).

```json
{"format": "bko-holt-source", "schema": 1, "version": "0.3.0", "generated": "…", "dry_run": false,
 "action": "open", "ok": true, "altroot": "/mnt/bko-src",
 "state_file": "/run/bko-holt/source.json",
 "disks": [{"name": "vda", "dev": "/dev/vda", "serial": "QM001"}],
 "opened": [{"kind": "set_ro", "dev": "/dev/vda"},
            {"kind": "luks", "name": "dm_crypt-0", "dev": "/dev/vda3", "uuid": "…", "version": "2", "key": "any"},
            {"kind": "vg", "vg": "vg0", "lvs": ["root", "swap"]}],
 "root": {"kind": "dev", "dev": "/dev/mapper/vg0-root", "fstype": "ext4", "abroot": null,
          "os": {"id": "ubuntu", "version_id": "26.04", "pretty_name": "Ubuntu 26.04"}},
 "mounts": [{"target": "/", "source": "/dev/mapper/vg0-root", "fstype": "ext4", "options": "ro,noload"},
            {"target": "/boot", "source": "/dev/vda2", "fstype": "ext4", "options": "ro,noload"}],
 "extra": [{"kind": "esp_copy", "dev": "/dev/vdb1", "target": "/run/bko-esp/0b0b…",
            "at": "/run/bko-holt/source/esp/0b0b…", "fstype": "vfat",
            "options": "ro,umask=0077,utf8", "why": "an ESP the installed system never mounts (…)"}],
 "degraded": [], "unmounted": [{"kind": "swap", "name": "/dev/mapper/vg0-swap", "why": "swap: nothing to back up"}],
 "notes": [], "refused": [], "closed": [], "close_problems": []}
```

- Order (S1's): every disk `blockdev --setro` (checked with `--getro`)
  before any tool reads it; then md (`--assemble --readonly
  --config=none` by UUID from the internal members only, `--run`
  always, so a degraded array starts read-only, never `--force`; every
  array is assembled from throwaway device-mapper snapshots of its
  members, `bko-src-md-KNAME` with uuid `BKO-SRC-MD-KNAME`, their
  copy-on-write a sparse file in the work directory (RAM) let go once
  device-mapper has its loop device, because md rewrites a write-intent
  bitmap's superblock on a read-only start and stop, which `--setro`
  doesn't stop (stick-stacks E1); the document names the members, and
  the dump of the opened source leaves the snapshots and their loop
  devices out, showing each member holding its array), LUKS
  (`open --readonly`, as `luks-UUID`; LUKS2 with integrity refused), LVM
  (`--devicesfile ""`, a filter accepting only the PVs found,
  `read_only_volume_list`, `--poll n`, no lvmpolld, backup or archive;
  only linear, striped and thin LVs, any other kind in the VG, hidden
  ones included, refused; LVs LVM skips at activation, such as thin
  snapshots, left closed; thin LVs by hand with dmsetup and the pool's
  `read_only` feature, after the pool's metadata superblock shows no
  `needs_check` and `thin_check` passes where the stick has it), repeated
  while a layer shows another; then ZFS (`import -f -N -o readonly=on -R ALTROOT`, keys
  loaded from the key files or Ubuntu's keystore), btrfs (`device scan
  --forget`, then the internal devices only).  The one root: the
  filesystem with `/etc/fstab` and an os-release (a pool's `bootfs`, ZFS
  Boot Menu's active one or the dataset at `/`, the canmount=on one when
  several are; ABRoot's present root by `vos-boot`'s grub.cfg; on btrfs
  the subvolume the kernel command lines' `rootflags=subvol=` or
  `subvolid=` name (grub.cfg, loader entries, /etc/kernel/cmdline,
  grub's defaults, in the root and on its /boot, /efi and /boot/efi; a
  rolled-back root is a snapshot), the default among several named
  unless two are not snapshots, else with none named the default
  subvolume or the non-snapshot one, refused when that one's fstab
  mounts / from another subvolume holding a root; a btrfs root inside
  another, such as an nspawn machine, is its content); two are
  `two_roots`.  The names are read from the root, and from the installed
  system's /boot, /efi and /boot/efi (loader entries, grub.cfg,
  limine.conf) where the root leaves a LUKS volume without one: crypttab's,
  else that of the first kernel command line with the volume's UUID.  The
  volume `/` is on, if it has none by then, gets one from Limine's lines,
  fstab's `/` or `cryptdevice=` or `cryptroot=` with another tag or a path
  of its, if no other volume has it (docs/design/stick-stacks.md, "Names").
  When the installed
  system's crypttab, mdadm.conf or kernel command line names a mapping or array
  otherwise, everything is closed and opened again under those names, so
  that a dump sees what the system sees; a mapping name that cryptsetup
  refuses is passed over.  Then the rest by fstab (devices
  that resolve outside the named disks refused; only ext2/3/4, XFS,
  btrfs and vfat, the types with a write-free read-only mount S1 proved)
  and the pools' datasets, in one list in path order, so that a parent
  is mounted first whichever kind each is (another boot environment's
  children left out).  A dataset whose mount point the fstab
  filesystem above it has no directory for is hidden by it on the
  installed system (`zfs mount` made the directory below, so it was
  mounted first): it is mounted before that line here too, with a note
  (a WARNING when it holds files, which the backup then hasn't).  A dataset with mountpoint `legacy` that no fstab
  line mounts, or `none` (canmount on or noauto), is mounted read-only
  at the probe directory to look into: empty, a note; holding files,
  listed in `unmounted`; then unmounted.
- `extra` (stick-stacks D9): the boot filesystems the installed system
  never mounts, mounted read-only after fstab's so the backup holds them
  (`src/source/extra.rs`).  `target` is the path the backup has each at.
  Those mounted in the tree are in `mounts` too; an `esp_copy` is mounted
  on the stick, outside the tree, at `at`.  `kind` is one of:
  - `abroot_init`: ABRoot's init LV at /boot/init, labelled by
    abroot.json's thinInitVolume.
  - `esp_cbm`: clr-boot-manager's ESP at /boot, when nothing is mounted
    there.  It is the one with the GPT name ESP, else the ESP on the
    root's disk.
  - `esp_gpt_auto`: systemd's gpt-auto ESP at /boot, else /efi (an empty
    directory of the root; /boot only with no XBOOTLDR).  Only when fstab
    mounts no ESP, the root has the generator, and the ESP is on the
    root's disk.
  - `esp_copy`: every other ESP that nothing mounts (a RAID's copies,
    proxmox-boot-tool's), `target` `/run/bko-esp/PARTUUID`.  Two or more
    of them with one PARTUUID (cloned disks, since 2026-12-30) go by their
    FAT volume IDs instead, `/run/bko-esp/1234-ABCD`, or by their kernel
    names where those are the same too: at one place the last one mounted
    hid the others.  Since E2
    (the user, 2026-12-10) nothing is mounted over the root's /run: each
    is mounted read-only on the stick at `at`
    (`/run/bko-holt/source/esp/PARTUUID`, on a small tmpfs of the
    opener's), and bko-stick-backup backs that directory up as
    `/run/bko-esp` (`--as-path`) and merges it with the tree's snapshot
    (`rustic-bko merge`): the snapshot's /run is the root's own, contents
    and metadata.  Only a root with a real /run directory and no
    /run/bko-esp of its own takes them; else they are left to coverage
    (a note says why).  The state file lists them as `tree_esps`
    (`[{"dev": "vdb1", "path": "/run/bko-esp/…", "options", "at"}]`).  A
    dump chrooted into the tree reads them from there (and leaves their
    mounts at `at`, which the stick's /run bound into the tree shows, out
    of its mounts).  That dump puts them in `boot.esps` (after the
    mounted ones, `mounted_at` the path) and in `storage.backup_sources`
    (`from` null, a vfat `ro` mount hint).  Load mounts each restored one
    there for the restore.  Its boot stage then unmounts them, removes
    the directories, and puts /run's times back (`src/load/espdir.rs`).
  - `zfs_be` (stick-stacks F6, the user 2026-12-16): each dataset of an
    inactive ZFS boot environment (`zfs_be::list`'s: not mounted, its
    key loaded), `dev` the dataset, `target` its path below
    `/run/bko-be` (the BE's, then each child's at its mount point),
    `fstype` zfs, `options` `zfs_be::ro_options`'s.  As the ESP copies:
    mounted read-only on the stick at `at`
    (`/run/bko-holt/source/be/…`, on a small tmpfs of the opener's),
    backed up by bko-stick-backup as `/run/bko-be` and merged with the
    tree's snapshot; only with a real /run in the root and no
    /run/bko-be of its own (else a note, and they stay in `unmounted`);
    a BE whose key isn't loaded, or a dataset that won't mount, is left
    out with a note, and so is one whose name, `target` or `at` isn't a
    path of printable-ASCII components without a comma or backslash
    (what the state can read back).  A BE's children are mounted by
    path, parents first, as load mounts them.  The state file lists them
    as `tree_bes` (`[{"dataset", "path", "options", "at"}]`).  A dump chrooted into
    the tree gives those datasets `mounted` `no` in
    `storage.zfs.tools.datasets`, as the running system has them, so
    they stay inactive BEs with their backup sources, and leaves their
    mounts out; load mounts the restored BEs at /run/bko-be for the
    restore and its boot stage removes them (N3).
  None of these needs `--allow-uncovered`.  ABRoot's other root, a boot
  environment `zfs_be` doesn't take, D8's subvolumes and swap are still
  in `unmounted`.
- `opened`: what was opened, in order (`set_ro`, `md`, `luks`, `vg`,
  `pool`, `keystore`, `zfs_key`, `btrfs_scan`).  `key` is the key file's
  NAME, never its contents: no key or passphrase is read by bko-holt, put
  in a document or written to the log (`/run/bko-holt/source.log`).
- `degraded`: `{"kind": "md", "name", "uuid", "level", "raid_devices",
  "present", "missing", "stale"}` (`missing` is the kernel's
  `md/degraded` count where it has one; a member with fewer events is
  left out and named in `stale`), `{"kind": "zfs", "name", "health",
  "vdevs"}`.
  Open goes on; the caller warns.
- `unmounted`: what isn't backed up (D8): `subvolume` (btrfs subvolumes
  outside the mounted trees: snapshots, other roots), `dataset`
  (canmount off or noauto, other boot environments and their children,
  less those `extra`'s `zfs_be` mounted; mountpoint `legacy` with no
  fstab line or `none`, holding files, its key not loaded or not
  mountable to look),
  `volume` (a ZFS volume, such as a VM's disk or a swap, with its size in
  `why`; not a keystore, which is opened),
  `lv` (`VG/LV` LVM skips at activation, such as a thin snapshot),
  `swap`, `missing` (a nofail or noauto fstab entry whose device isn't
  here, or any entry that mounts an image file or directory the tree hasn't),
  `filesystem` (ABRoot's other root; one fstab has on a ZFS volume, or in
  a LUKS volume there, named by its spec, on a nofail or noauto line, on
  a degraded machine or with `--allow-uncovered`; with `--allow-uncovered`, a
  filesystem nothing mounts or one of a type with no proven write-free
  mount, with `fstype`; likewise a PV, `fstype` `LVM2_member`, of a
  volume group LVM passes over, which is never opened: another host's
  (system ID), a shared (lock type) or exported one, one whose metadata is
  on a PV that isn't here, or a PV `pvs` doesn't list (a clustered one's).
  One whose every LV has only noauto, nofail or swap lines in fstab, or is
  one LVM skips, is listed without `--allow-uncovered`; not one with an
  opened volume group's name.  For one with the installed system's own
  system ID, worked out from its LVM configuration, hostname and machine
  ID, or where that can't be, a nofail line doesn't count: the installed
  system mounts it.  Likewise a disk, `fstype` `gpt`, whose GPT the kernel
  doesn't take, or `unknown`, that can't be read).
- `notes`: what else there is to know, a line of text each; one that
  starts with `WARNING: ` says what the backup, or a restore of it, may
  lack.  Such a one is given for a btrfs that is a seed device with no
  btrfs built on it here (QA 66): another disk may hold one, with newer
  files; the seed is opened, and its own state is what is backed up.
- Refusals, exit 1, everything opened closed again (`closed`,
  `close_problems`): `refused` is `[{"code", "text", "dev"}]`, one of
  `key_file_unsafe`, `no_such_disk`, `not_a_disk`, `is_stick` (a disk
  with a BACKOTTER partition), `in_use` (anything mounted or open on it, a
  multipath map too; or a mapping here already with a LUKS volume's name),
  `partitions_unread` (a partition table none of whose partitions the
  kernel shows: a multipath path taken back without `blockdev
  --rereadpt`, a disk of a stopped RAID1 that is partitioned inside, a
  Windows dynamic disk; without `--allow-uncovered` also a
  GPT the kernel doesn't take: its primary copy damaged, made for another
  sector size or for a larger disk),
  `altroot_unsafe` (no directory, a mount point, or not its real path),
  `already_open` (a state file is there: close first;
  the other open's things are left alone), `busy` (another `source open`
  or `close` is running: each holds `/run/bko-holt/source.json.lock`
  throughout), `state_unwritable`,
  `guard_failed`, `md_unreadable`, `md_unhandled` (IMSM and DDF
  containers, two copies of one member, and two or more disks of a RAID1
  that is partitioned inside), `md_snapshot_failed` (no
  snapshot of a member to assemble from: no dm-snapshot, losetup or room
  in RAM), `needs_force`,
  `not_read_only`, `md_busy`,
  `luks_machine_only` (D5: no passphrase keyslot, only TPM2, FIDO2,
  PKCS#11 or clevis tokens), `luks_unhandled` (LUKS2 with integrity,
  an online re-encryption that was interrupted, or two volumes with one
  UUID),
  `luks_unreadable` (also LUKS2 metadata that isn't JSON bko-holt
  reads), `no_key`, `name_unsafe` (a LUKS, LVM or ZFS pool name its own
  tools wouldn't give, or a pool ID that isn't a number), `lvm_failed`,
  `lvm_unhandled` (a RAID, mirror, snapshot, cache, VDO, integrity or
  pvmove LV, which LVM keeps writable), `vg_partial`,
  `thin_pool_unhealthy` (`needs_check` set, or `thin_check` failing),
  `pool_import_failed` (also a pool here already that has the name of the
  disks' pool; it is left alone),
  `keystore_missing`, `zfs_failed`, `zfs_unhandled` (an fstab line on a
  ZFS volume, or on a LUKS volume there: volumes aren't opened;
  `--allow-uncovered` lists it in `unmounted` instead), `command_failed`,
  `log_replay` (D3:
  an ext3/4 journal needing recovery, a dirty XFS log, a btrfs log tree),
  `log_unknown`, `btrfs_missing_device`, `btrfs_unhandled` (built on a
  seed device, here or not: a restore can't make one), `btrfs_copies` (two devices with
  one filesystem's UUID and the same device ID, or one that can't be
  read: a copy, one disk by two paths, or an LV and its snapshot),
  `no_root`, `two_roots`,
  `puppy_frugal` (no installed root but a Puppy Linux frugal install:
  read it with `dump --disk`), `easyos_wkg` (no installed root but
  EasyOS's working partition: read it with `dump --disk`), `zimaos` (no
  installed root but ZimaOS's slots: read it with `dump --disk`),
  `mount_failed`, `close_failed`,
  `names_differ` (two LUKS volumes here would have one name, by crypttab
  or the kernel command lines; or the names differ still after opening
  again), `not_internal`,
  `config_unreadable` (the installed system's fstab, crypttab or
  mdadm.conf is there but can't be read, a disk error or more than 16 MiB;
  `--allow-uncovered` goes on, with a note, as if it were empty, but not
  without deepin's fstab; a byte that isn't UTF-8 is read as U+FFFD, and a
  mount point named with one is `target_unsafe`),
  `fstab_device_missing`, `root_line_elsewhere` (audit open-5: fstab's
  `/` line names a disk's kernel name, /dev/sda1, that is another device
  than the root was found on, as the stick numbers the disks (a name no
  device has here is let through: load mounts / from what was mounted
  there); no way past
  but fstab by UUID=, LABEL= or PARTUUID=; each other fstab or crypttab
  line by a kernel name gets a note naming the device and disk it was
  read as), `target_unsafe`, `fs_unhandled` (an fstab type
  other than ext2/3/4, XFS, btrfs, vfat; `--allow-uncovered` lists it in
  `unmounted` instead), `uncovered` (a filesystem on
  the disks the installed system doesn't mount; `--allow-uncovered` lists
  it in `unmounted` instead).
- The state file (`/run/bko-holt/source.json`, 0600, format
  `bko-holt-source-state`) records each step before it is taken.  A step
  that fails is undone at once and dropped; when it can't be undone it
  stays recorded, with a note, for the close.  An array or mapping of the
  rescue system's own that has the name already is never recorded.
  `source close` undoes the steps last first (unmount, after unmounting them
  in other mount namespaces too; dmsetup remove, `vgchange -an`, cryptsetup
  close, `mdadm --stop`, also of an array whose `/dev/md/NAME` isn't
  there, found by its members' sysfs holders, `zpool export` of the pool
  whose ID was recorded, never of another one with its name, `btrfs
  device scan --forget`),
  and sets the disks read-write again last, only when everything else
  closed.  Its document: `action` `close`, `ok`, `nothing_open` (no state
  file: exit 0), `closed`, `close_problems` (`[{"step", "why"}]`, exit 1),
  `left` (the steps still recorded: run close again), `refused`
  (`state_unreadable`, `busy`, and `state_unwritable` where the lock file is
  there but can't be taken, so that an open may be running: nothing is closed
  then).  Without a lock file, where none can be made, the close goes on.  A
  crash leaves the file unlocked.  Closing is idempotent: what is already gone
  counts as closed.
- Text mode: one line per mount, degraded layer and unmounted item on
  stdout; refusals on stderr.

### `bko-holt-recovery` (J21, RT10p)

`bko-holt recovery-words OUT --json`, the typed words on stdin (a pipe
from bko-rescue, at most 1 KiB): the recovery key screen's check, by
`recovery.rs`'s `check`, and the repository password it stands for, by
`recovery::password` (a compatibility contract that stays in holt).

```json
{"format": "bko-holt-recovery", "schema": 1, "version": "0.3.0", "generated": "…", "dry_run": false,
 "ok": false, "words": 12, "expected": 12, "problem": "unknown_words",
 "unknown": [{"position": 7, "short": false, "suggest": ["ribbon"]}],
 "checksum_ok": null, "written": false, "error": null}
```

- `problem`: null with `ok`, else `unknown_words` (`unknown` lists them:
  the position among the words typed, from 1; `short`, fewer than 4
  letters and the start of several words; `suggest`), `count` (all on the
  list, but `words` isn't `expected`), `checksum` (twelve list words that
  don't add up: `checksum_ok` false).  `checksum_ok` is true with `ok`,
  null when the words never got that far.
- With `ok`, the password goes to OUT: a new file (`O_CREAT|O_EXCL`,
  0600) in a directory of bko-holt's effective user with no group or other
  bits (bko-rescue's `k/`), no trailing newline; `written` true.  Without
  `ok`, nothing is written.  The words and the password never appear in
  the document.  `suggest` is at most three list words, by edit distance,
  only for a word not on the list.  A write that fails after `ok` is exit
  1 with `written` false and `error` saying why (the file removed).
- OUT is checked before a word is read (an OUT that isn't absolute isn't
  echoed: it may be a word typed in its place): an OUT that isn't absolute, is
  there already, or is in a directory that isn't a real one of ours with
  no group or other bits is exit 2, `bko-holt-error` code `out_unsafe`.
  A terminal on stdin, or more than 1 KiB, is exit 2, `bad_args`.
- Exit 0: `ok` and written; 1: not a recovery key (or the write failed);
  2: bad arguments.  Without `--json` it refuses (exit 2): the hand tool is
  `bko-recovery-words`, which isn't shipped.
- Allowed under `BKO_HOLT_NO_COMMIT` (it writes no disk).  It sets
  RLIMIT_CORE to 0 before it reads a word (Secrets, item 10), and reads
  them unbuffered into one buffer it wipes.
- `suggest` names list words near a mistyped one, so it gives most of a
  word of the key away: bko-rescue keeps the recovery document out of its
  logs and bug reports, as it does the words.
- Ubuntu Core's `old_passphrase` path is `recovery-key-file OUT` as it is:
  the key on its stdin, a pipe from bko-rescue, and OUT a new file in the
  same `k/` directory; under `BKO_HOLT_NO_COMMIT` it refuses an OUT that
  exists (below).

## Secrets

Passphrases, key files and the repository password never appear in argv,
in the environment, in a document or in an event.  Only their paths do.

**How they travel** (J3, recommended):

1. bko-rescue makes a new directory in RAM for the run, mode 0700, its
   own (`/run/bko-rescue/k/` on Linux, `/var/run/bko-rescue/k/` on the
   BSDs and illumos; Haiku: a `ramfs` it mounts on `/var/run/bko-rescue`
   before its session, unless one of its own is there already, and with
   none it writes no secret and stops, saying why: open question 1, built
   2026-12-09),
   checking the directory is new and its own, not one already there
   (RT8's finding on `secret::ram_dir`).
2. Each secret goes to a file there: created with `O_CREAT|O_EXCL`, mode
   0600, the bytes as typed, no trailing newline, at most 1 KiB, never
   empty.  One file per group; the group's names all point to it
   (`--key-file cryptroot=/run/bko-rescue/k/0 --key-file
   cryptsrv=/run/bko-rescue/k/0`).
3. bko-rescue passes `--key-file NAME=PATH` and `--password-file PATH`,
   each NAME once (a name in two groups takes the first group's file).
   bko-holt refuses a NAME given again with another PATH as an argument
   error; the same NAME=PATH again is accepted (ext-audit 013).
4. **Under `--json`, bko-holt checks each such file** among the plan's
   checks (after the arguments and the layout are read, before any
   command): an absolute path, a regular file (lstat, not a symlink),
   owned by bko-holt's effective user, no group or other permission bits,
   in a directory owned by that user with no group or other bits, not
   empty, at most 8 MiB, and for a group whose `unlock` is a passphrase,
   not ending in a newline (cryptsetup takes it as part of the passphrase;
   bioctl's copy adds its own).  The newline check reads the last byte
   alone (`pread` at size - 1), so bko-holt never holds a key.  A file
   that fails is a problem, `key_file_unsafe`, naming the check, not the
   content.  Text mode checks less, and only in a run that erases a disk:
   the file is there, can be read and isn't empty; and GELI's question has a
   terminal to be asked on (else `key_needed`).
5. bko-holt reads none of them itself, except the copies it already makes
   (softraid's `bioctl -p` copy, GELI's): they stay in `RUN_DIR/keys`,
   0600, and are removed by the stages that remove them today.
6. **Wiping:** bko-rescue keeps the files for the whole restore (a resume
   or Try again runs load several times) and removes them when the session
   ends: Done, power off, the shell's exit, Cancel, a caught signal or a
   panic (rescue-tui's `Secret` and the demo's Run already do this).  Each
   is overwritten with zeros to its length, then unlinked; the directory
   last.  A crash leaves them in RAM, which a reboot clears; bko-rescue
   removes a stale directory of its own at start.
7. **bko-holt's own temporary keys** (`RUN_DIR/keys/NAME`, made for
   containers the source unlocked by key file) are the only key those
   containers have until `boot` adds the restored key file.  Nothing in
   this spec removes them early: a failed run keeps them, so a Try again
   can open what the first run made.  A reboot loses them (RUN_DIR is a
   tmpfs), so status lists them (`temporary_keys`) and Resume then offers
   only Start again (J14).
8. **The environment:** bko-rescue starts bko-holt with a small, known
   environment (`PATH`, `LANG`/`LC_ALL`, `BKO_HOLT_NO_COMMIT` when
   dry-running), never its own, so a `RUSTIC_PASSWORD` set somewhere can't
   reach the archiver.  Through `systemd-run` that means `--setenv` for
   each (a unit doesn't inherit the caller's environment).  bko-holt
   itself leaves its environment as it is (an administrator may rely on it
   in text mode), but only the steps that run the archiver get the
   repository's variables of it (`RUSTIC_*`, `RESTIC_*`, `AWS_*`...:
   exec.rs `REPO_VARS`); the boot stage's programs get none.
9. **The repository URL:** a `--repo` with a password in it
   (`rest:https://user:pass@…`, `sftp://user:pass@…`) is refused under
   `--json`, `repo_has_password`: the password goes in the password file.
   Text mode takes one; its load.log has every such URL's password as
   `REDACTED`, in the run's arguments, the commands and their output
   (`text_repo_redacted`, ext-audit 006), so neither the log nor its copy
   in the restored /var/log/bko-holt holds it.  Nor does a failure's
   message: the `failed` event's `text` and `tail`, a `warning` event's
   `text`, text mode's failure and warning lines, luks-headers' and
   snapshot-layout's errors, `last-load.json` (its `args` and `stderr`,
   text mode's too) and report-bug's report, `--no-redact` or not.  Each
   redacts before it cuts (the last 5 lines, a 400-character cause, the
   record's last 64 KiB); where the cut comes first, as it is read (the
   archiver's last 16 KiB of standard error for luks-headers and
   snapshot-layout, a `--stderr` or `--attach` file's last 16 MiB), the
   line it splits is dropped, as its rest is no URL a redaction knows;
   every `--json` line gets the same redaction once more
   (`jsonout::line`).  A quoted URL (`{:?}`'s and Go's `"..."`, a
   shell's `'...'`, a JSON string of either) ends at its closing quote,
   so a password typed with a space or a quote in it is redacted whole.
   So is one with a `/`, `#` or `?` in it, where a URL's server part
   ends: all from its first `:` to the last `@` before the URL's end goes,
   and what Go says is wrong with it (`invalid port ":…" after host`,
   `invalid URL escape "%…"`; review of QA 30).  With no quotes a URL ends
   at white space.  Load's own lines don't depend on that: an address load
   knows (`--repo`'s value among the arguments, in a step's command and in
   its reason) is redacted by itself before it goes into one, and in an
   archiver's words its password goes wherever it stands as in the address
   (`:PASSWORD@`; `plan::KNOWN`).
   Only what is shown is: the archiver is given it as it is, and
   `plan_sha256` is of that.
   The rule for an address load knows is in `redact/address.rs` and guesses
   nothing: from the `:` after the login name to the last `@`, and from a
   `pass=` or `secret=` in it to its end.  So a folder with an `@` after a
   port goes too (`https://nas:80/me@home` is `https://nas:REDACTED@home`);
   a remote's or a bucket's name and folder (`rclone:gdrive:me@home`,
   `b2:bucket:me@home`) and `sftp:HOST:/me@home` stay, as does an `sftp://`
   address with a login name that load takes, which has no password.  `last-load.json`
   has the run's arguments and its error output so.  Of arguments load
   refuses it, and load's message, have the flags' names and the .json
   layout only: any other may be a password.
   The plan text mode prints has it `REDACTED` too: whoever runs its
   commands by hand puts it back.
10. **Core dumps:** under `--json`, and in text mode for every load but
    `plan` and `status` alone, bko-holt sets `RLIMIT_CORE` to 0 for itself
    and its children (cryptsetup and the archiver hold keys), and
    bko-rescue's unit has `-p LimitCORE=0`.  The `luks1-digest` helper,
    which reads a LUKS1 volume key, sets it itself too, and wipes the key
    and its HMAC states when done (ext-audit 006).
11. **Files written where they're told** (`recovery-key-file OUT`,
    `report-bug -o OUT`): bko-rescue always names a new file in its `k/`
    or its run directory; under `BKO_HOLT_NO_COMMIT` both refuse an OUT
    that exists (`O_EXCL` only), so a device can't be one.  Without the
    variable, text mode is as today with these refusals (ext-audit 004):
    `recovery-key-file` refuses an OUT that is a symbolic link to a
    regular file (or to nothing) and one that is, or links to, a block
    device, before it reads the key, and checks the file it opened is the
    one it looked at; `report-bug -o` refuses a link to a regular file.
    Both check what they opened: a regular file only as OUT's own (not a
    link, the same dev and ino), and only with no other hard links (its
    link count from the opened descriptor is 1; the user's decision,
    2026-12-06: another name for it could be anyone's, and would read the
    key or the report), else refused untouched, its mode kept (a file
    either makes anew, `O_EXCL`, has one name).  `recovery-key-file` then
    writes only what is on its allow-list (the user's decision, 2026-12-06), judged
    on the opened descriptor (fstat): a regular file, a FIFO, a socket, a
    terminal (a character device that isatty) or /dev/null (a character
    device with /dev/null's rdev).  Every other device is refused before
    a byte is written: a block device, and any other character device,
    such as a disk on FreeBSD and DragonFly or the raw /dev/rsd0c and
    /dev/rdsk/* nodes elsewhere (opened, never written; a directory is
    refused too).  `report-bug -o` writes any device or pipe as it is.
    A new or existing regular file, a pipe, /dev/null, and /dev/stdout
    while standard output is a pipe, a terminal or /dev/null are written
    as before; /dev/stdout redirected to a file is refused (on Linux a
    link to that file; on the BSDs and illumos its open gives that file,
    not the name's own).  Where OUT is standard output (the same dev and
    ino), `recovery-key-file`'s status line goes to standard error, so
    that stream carries the key alone.
12. **The LUKS2 headers a dump kept** are key material too: with an old
    passphrase, a header opens its volume.  `dump` writes them into
    `--luks-header-dir DIR` (default /run/bko-holt/luks-headers) only when
    DIR is a real directory (not a link) of bko-holt's effective user,
    made 0700 through its own descriptor (ext-audit 004), and, as sshd's
    StrictModes asks of a key file (the user's decision, 2026-12-06),
    every directory a lookup of DIR passes through, walked a part at a
    time as the kernel does (the directory a link sits in, then its
    target's), down from / (with `--sysroot ROOT`, from ROOT) is owned by
    root or that user, writable by neither its group nor others, and not
    sticky: never under /tmp, not even through a link there to a safe
    directory (another user could re-point it between the check and
    cryptsetup's write).
    The directories above are checked before anything is made and again
    after; else that header isn't kept, and the warning names the first
    directory that failed.  `luks-headers` writes them
    only to a new 0700 DIR, each 0600 (open question 12); bko-rescue's DIR
    is `h/` in its session's directory, and it wipes them as it wipes the
    key files (each zeroed to its length, then unlinked; the session's
    wipe goes into `h/`, and removes a link there without following it).
    Another snapshot fetches them again, the old ones wiped first.  load's
    restore never writes the backup's copies into the restored tree.

Why not a file descriptor or a pipe: `load` runs detached (`systemd-run`
on Linux, `setsid` elsewhere: `ui.md`, "The restore outlives the UI"),
and `systemd-run` hands a service no descriptors but its standard
streams (*Check* `--pipe`'s behaviour with a detached unit); every tool
load runs (cryptsetup, geli, bioctl, zpool's `keylocation=file://`,
rustic-bko) wants a file anyway, so bko-holt would write the same file
itself; and a resume needs the secret again in a later process.  J3 lists
`--key-fd` as the alternative.

## Codes

Problems, notes, refusals and failures each get a stable `code`, beside
the text they have today (unchanged, so text mode's output is the same).
In the code, `problems: Vec<String>` becomes `Vec<Problem>` (`code`,
`text`, subject fields), with `Display` giving the text and a
`From<String>` giving `other`, so the ~250 sites move over one by one and
every untouched site still compiles and prints the same (J4).  The codes
live in one file, `holt/src/load/codes.rs`, and a test checks this table
lists every one.

**Subject fields,** when the problem is about one: `disk` (source),
`target` (node), `name` (a key name), `group`, `mount`, `program`,
`stage`, and the figures named below.

### Plan problems (exit 4)

| Code | From | Fields | Screen and fix |
|---|---|---|---|
| `map_unknown_source` | target.rs `map_disks` | `disk` | internal: bko-rescue built a bad `--map` |
| `no_such_disk` | target.rs `map_disks` | `disk`, `target` | the disk went away: back to Disks |
| `not_mapped` | target.rs `map_disks` | `disk` | back to Disks |
| `target_twice` | target.rs `map_disks` | `disk`, `target` | back to Disks |
| `boot_disk` | target.rs `check_target` | `disk`, `target` | another disk |
| `running_root` | target.rs `check_target` | `disk`, `target` | another disk |
| `target_too_small` | target.rs `check_target` (smaller, no fit flag) | `disk`, `target`, `target_bytes`, `source_bytes` | the size offer (`sizes`) |
| `sector_size` | target.rs `check_target` | `disk`, `target`, `here`, `source` | another disk |
| `read_only` | target.rs `check_target` | `disk`, `target` | another disk |
| `in_use` | target.rs `check_target` (mounted, swap; or, 2026-12-22, a target this session's restore wrote that is held by something not told for the restore's own: never `held`, whose `--erase` would wipe the restore); `release_holders`, for a target with a killed run's mount in `RUN_DIR` that is mounted elsewhere or swap too: `uses` has only those others, which close leaves; plan.rs `geom_held` (FreeBSD, 2026-12-28), for a target that a GEOM class of another system keeps open (gmirror, GELI, graid3, graid, gjournal): `uses` has its nodes, the text the commands that let go of them | `disk`, `target`, `uses` | another disk, or the shell |
| `use_unknown` | target.rs `check_target`: a listing of what is mounted, swap or an imported pool's gives no answer, asked twice; or, on DragonFly, something mounted or swap is on no disk found here (a HAMMER1's label, a HAMMER2's `@LABEL` alone, a vinum volume, a `/dev/mapper` volume that `dmsetup` doesn't tell the disks of) or on a ccd, and `why` names it (`--erase` doesn't help; a disk this session's load wrote itself passes) | `disk`, `target`, `why` | disconnect a disk that is failing, or restart, then try again |
| `held` | target.rs `check_target` (without `--erase`) | `disk`, `target`, `uses` | `--erase` (Review's typed serial) |
| `not_blank` | target.rs `check_target` (not of a target this session's restore wrote: that is `other`, with no `--erase`) | `disk`, `target`, `contents` | `--erase` (Review's typed serial) |
| `held_unreleasable` | target.rs `release_holders` | `disk`, `target`, `why` | the shell |
| `ours_busy` | target.rs `release_holders` ("load's own is on it"); on FreeBSD also plan.rs `left_open` and `geom_held` (2026-12-28): an earlier restore's mounts, pool or GELI provider, without `--erase` too | `disk`, `target` | `--only close` first: Start again runs it before `partition` while status's `open` says anything is open; Try again does the same until the partition stage has ended; after that it follows `resume.stages` or `next`, and adds no close before them |
| `fitted_other_pct` | target.rs `fitted_already` (a table this layout's fit wrote with another percentage, or with `fill`) | `disk`, `target`, `partition`, `bytes`, `flag` (the flag that wrote it, always one flag a client can pass back: the record's `fit` line, else the least `--fit SRC=PCT` or `--fit SRC=fill` that gives that table; the text adds "or --fit-largest 8 on this disk" where that writes the same) | the same fit as before, or `--erase` to start again |
| `erase_not_target` | target.rs `map_disks` | `target` | internal |
| `duplicate_vg` | target.rs `map_disks` | `vg`, `dev`, `disks` | disconnect that disk, or the shell |
| `target_bystander` | target.rs `map_disks`: `--map SRC=DST` with DST a disk `--exclude-disk` names or `--only-disk` doesn't (a bystander, never a target) | `disk`, `target`, `flag` (`--exclude-disk` or `--only-disk`) | another disk, or other flags |
| `erase_bystander` | target.rs `map_disks`: `--erase` of a bystander | `target`, `flag` | internal |
| `bystander_touched` | target.rs `bystander_problems`: a node the layout makes (`/dev/md/NAME`, an inactive array's too, `/dev/mapper/NAME`, `/dev/VG/LV`, a pool by its name here; OpenBSD's `DUID.a`, by the disklabel UID of a disk or of a softraid volume on one) is there already and isn't wholly on the targets, or a Proxmox ESP's volume ID is on a bystander (proxmox-boot-tool finds ESPs by `/dev/disk/by-uuid`) | `target` (the disk that is no target), `flag` (null when neither flag leaves it alone), `dev` (a pool: its name) | the shell (the text has the commands that close it), or disconnect that disk |
| `pool_left_out` | target.rs `left_out_pool_problems` | `disk`, `pool` | another disk |
| `wedge_clash` | other/load.rs | `disk`, `target` | the shell |
| `layout_inconsistent` | sizes.rs: sizes in the dump that can't be made here, a damaged dump's most often.  `problems`: a filesystem, swap, LUKS container or md member bigger than its device, or an XFS whose geometry or internal log mkfs.xfs won't make.  What load makes nothing of (`unmade`: a raw volume's or raw partition's content, a ZFS volume's, NTFS and so on) is held to its device's size too, but not to what mkfs.xfs makes; what a thin pool's own devices show, a thin LV's superblock that may be bigger than the pool, is held to neither.  The dump marks each of these in `restore_refused`, by the same check (`warn`).  `past_target`, only where this run writes the table: what sfdisk would refuse after the wipe, a partition that ends past what its table on the target can hold (an MBR's: the disk's end; a GPT's: the last usable LBA it gets there), or a GPT whose last usable LBA is past the last one sfdisk gives it there.  commands.rs `luks`: a LUKS container assemble would make anew whose recorded UUID isn't one, so luksFormat would refuse it after the wipe.  other/haiku.rs `layout_problems` (2026-12-23): a Haiku dump by an older bko-holt, which misnumbered the partitions of a disk with an empty entry before a used one in its table, or with logical ones (one of a disk where the numbers are the same loads).  other/dfly.rs `layout_problems` (2026-12-28): a filesystem that the DragonFly system had mounted (`dev`: its name there), but from no partition of the dump (a whole disk, a volume, a label bko-holt doesn't read), or where no line of fstab mounts it, or one for another PFS of that HAMMER2; a GPT disk (`dev`) whose MBR has its 0xEE entry in a later slot than the first, where DragonFly uses that MBR; the dump marks these in `restore_refused`; and a DragonFly dump of a GPT disk (`dev`) by an older bko-holt, which numbered its slices from 1 and read no disklabel64 there.  None of these counts for a disk that `--leave-out-disk` leaves out | `dev` (the device or the partition); from `past_target` `disk` with it, or `disk` with `number` (a partition with no name) or with `last_usable_lba` (the GPT's own) | report |
| `fit_refused` | fit.rs `one` (about 50 refusal sites) | `disk`, `target`, `reason` (`other_family`, `no_table`, `no_partition`, `tied`, `logical`, `moves_bytes`, `fat_start`, `mbr_reach`, `table_too_small`, `inodes`, `xfs_ag`, `kept_luks_header`, `swap`, `member` (an md or ZFS member), `multi_device` (btrfs), `fs_unsupported`, `raw_partition` (a raw GPT partition, crate::rawpart: its size is exact), `no_usage`, `other`); an unknown or `other` reason shows the text | another disk |
| `fit_over_pct` | fit.rs `one` | `disk`, `target`, `needed_pct`, `given_pct` | a second plan with the needed percentage |
| `data_wont_fit` | fit.rs `data_fits` (new figures) | `disk`, `target`, `dev`, `mount`, `used_bytes`, `margin_bytes`, `needed_bytes`, `most_bytes`; a btrfs with `live_bytes` in its `space` (2026-12-26) is refused only under the 109 MiB that mkfs.btrfs takes, with `fstype` and `id` too: else `live_wont_fit` and the notes `live_may_not_fit` and `snapshots_may_not_fit` say whether it fits | another disk |
| `data_unknown` | fit.rs `data_fits` | `disk`, `dev` | another disk (where the space used comes from) |
| `key_needed` | new, `--json` only (cryptsetup, GELI, bioctl with no key), and GELI with no terminal; ZFS's existing one | `name`, `group`, `kind` | Passphrases |
| `kept_header_key_needed` | commands.rs `luks_keep_header` | `name` | Passphrases, "the passphrase this disk had" |
| `kept_header_requirement` | commands.rs `kept_requirements`: a kept LUKS2 header with a requirement (`config.requirements`) no cryptsetup restores (`opal`, `offline-reencrypt`): luksHeaderRestore would refuse it after the wipe | `dev`, `requirements` | report |
| `key_file_unrestorable` | commands.rs `needs_key_file`, `needs_key_file_link` | `name`, `key_file` | Passphrases (a key must be given) |
| `key_name_unusable` | commands.rs (temp key name) | `name` | report |
| `key_file_unsafe` | among the plan's checks (in text mode `check` is `missing`, `regular` or `empty`, and `empty` stands for a GELI or softraid passphrase whose first line is empty, or /dev/null, too: the tool reads one line.  A pipe, as `<(...)`, can be read only once, so nothing of it is checked: an empty one makes an empty passphrase) | `name`, `path`, `check` | internal (bko-rescue's files) |
| `password_needed` | new, `--json` only (`--repo` without `--password-file`) | | Repository |
| `repo_has_password` | new, `--json` only | | internal |
| `erase_required` | new (J19; in text mode too since audit mut-1, where the run would wipe it, or where this session's records, or with no `--map` another attached disk's identifiers, put its source disk on another disk): a target that isn't blank (one with a read error, `unread`, never is), not in `--erase`, no record of this session (a target with no serial or WWID: no record, or not the disk the record speaks of, which carries the recorded table or, for a source disk with no table, holds nothing but that disk's content: open-findings-A entry 5, review-today P-8); and one with a record, where `partition` would run and a restore may be on it (layload.md, "The marks"; QA 3) | `disk`, `target`, `ours`, `same_identity`; `recorded_on` or `carried_on` (text mode only, the other disks) | Review with the disk in the ERASED list, or Start again |
| `remake_after_restore` | new, `--json` only (J19): `assemble` or `format` would run again on a target this session's restore has begun on, with no `partition` in the same run wiping it first.  In text mode too, restore begun or not, unless `--erase` names the target: they would make anew what a restore may be in (layload.md, "The marks"; QA 3).  In text mode too, and with no restore begun (`load/keptwipe.rs`; "No remaking under a restore"): `assemble` would clear a container whose LUKS2 header the backup kept, on a target that nothing says was just emptied | `disk`, `target`, `stage` | Resume's Start again, or `--only open` |
| `other_snapshot` | in text mode too (J10): the run reaches `restore`, on a target this session's copy has begun on from another snapshot, with no `partition` or `format` in the same run making it anew first; it's asked again as `restore`'s turn comes, as `format` may read done by then.  Then also where files are in the tree, or were as a boot or close stage of load's ended, that this session's load didn't copy, on a disk it made something on: a copy made by hand, which the text says how to finish | `disk`, `target`, `snapshot` (that copy's; null where that isn't known: files copied by hand, or another disk there has the target's serial and WWID), `given` (this run's) | Resume's Start again, or that `--snapshot` |
| `tree_not_targets` | new (audit exec-2-only): `--only restore` or `--only boot`, where the mount a write at `--target` or at a mount point of the tree reaches (the deepest one on top at that place or above it, within `--target`) is on a disk here that is no target, or is a ZFS dataset whose pool's vdevs are on one and on none of the targets (another restore's tree mounted there, over the targets' or with none of theirs mounted; A25's gaps: a ZFS tree, and a place with nothing of the targets' reachable at it): the stage would write into that disk's tree.  A `--through` run isn't refused: its mount row doesn't count such a mount, nor one of the targets' that another mount hides, and its mount stage mounts theirs over it.  Since 2026-12-28 also a restore stage, `--through`'s too, where the mount row isn't done (the mount stage failed, or this system restarted): the copy would go into this system's own memory.  Since 2027-01-01 also a restore stage where something that the mount stage didn't mount is at `--target`'s dev, proc, sys or run itself: a boot stage that failed or was killed leaves this system's own there, and the copy would write into them | `path`, `disk` (the disk the mount, or its pool, is on); for the second cause `target` alone (the target directory); for the third `target` and `path` (the first such place; the text has all) | Start again (close first), or the mount stage before the stage; for the third the commands in the text: close, open where there are containers, mount; or, where a container couldn't be opened again once closed (`key_lost`), `umount --recursive` of those places |
| `open_refused` | new, `--json` `--only open` (J14, RT10o): a target this session has no partition record of isn't an earlier restore's (`target::resumable`): its table isn't the layout's, it doesn't carry the layout's identifiers, it is the source machine's own disk (`same_identity`), or it can't be told from it (no WWID or serial on either side to compare; RT10o's review) | `disk`, `target`, `why` (`table`, `not_ours`, `same_identity`, `unknown_identity`) | Resume's Start again |
| `key_lost` | new, `--only open` (J14, RT10o): a container whose only key was load's temporary one (no `--key-file` for it) can't be opened: the key's file is gone (a reboot), or, for LUKS and GELI, this session's boot replaced it with the restored key file | `name`, `kind`, `path` | Start again, or `--key-file NAME=FILE` with a key it opens with |
| `plan_changed` | new, `--expect-plan` (J20): the run's `plan_sha256` isn't the one given | `expected`, `got`, `targets` (the disks whose identity moved) | back to Disks: a new plan and Review |
| `archiver_missing` | plan.rs `archiver_problem` | `program` | report |
| `archiver_not_bko` | plan.rs `archiver_problem`; `archiver_lacks`: its `restore --help` lacks an option the restore stage gives it | `program`, `version` | report |
| `tool_missing` | plan.rs `missing_tools`: a step's program, or, for a run whose partition stage runs, one that only the `sh -c` text of a step of its stages runs (load/shtools.rs), unless the step does without it (`Cmd::may_lack`) | `program`, `stage` | report (a newer image) |
| `tool_failed` | plan.rs `failing_tools`: a tool the assemble stage needs is installed but doesn't work here, asked twice before the partition stage wipes anything: `lvm version` where that stage makes volume groups (or `lvm segtypes`, where it makes a thin pool), `zpool upgrade -v` where it makes pools (on Linux after `modprobe zfs`, where the module isn't loaded).  Only for a run whose partition stage runs; no option goes on, as for `tool_missing` (the user's decision, 2026-12-22) | `program`, `command` | report (a newer image) |
| `securelevel` | plan.rs `securelevel_problem`: FreeBSD's or MidnightBSD's rescue system has `kern.securelevel` above 0, so its kernel loads no modules and clears no `schg`, `sappnd` or `sunlnk` flag.  For a run that makes something anew on a target (a plan too), whatever the layout needs; no option goes on | `level` | start a rescue system that doesn't raise it |
| `lvm_too_old` | plan.rs `lvm_problem` | `version` | a newer image |
| `thin_unsupported` | plan.rs `thin_problems` | `why` | a newer image |
| `zfs_feature_unknown` | plan.rs `zfs_problems` | `pool`, `features` | a newer image |
| `zfs_compat_missing` | plan.rs `zfs_problems` | `pool`, `file` | a newer image |
| `kernel_cannot_mount` | kernelfs.rs `problems` (the running kernel can't mount what format would make) | `dev`, `type`, `mount`, `features` (empty: the kernel has no `type` at all; "the V4 format": an XFS without crc; "asciici": an XFS with ASCII case-insensitive names, which needs CONFIG_XFS_SUPPORT_ASCII_CI), `kernel`, `needs` (a text) | a newer image |
| `reformat_refused` | reformat.rs | `mount`, `type`, `reason` (`not_linux`, `own_tools`, `grub_reads`, `refind_reads`, `not_convertible`, `same_type`, `multi_device`, `mounted_elsewhere`, `no_fsck`, `old_kernel`, `hibernation`, `no_uuid`, `twice`, `edited`, `other`: the mount isn't one --reformat finds, never offered by bko-rescue, or fstab gives it another type than its filesystem's) | Advanced |
| `lv_unread` | rawvol.rs `unread_problems`, `thin_problems`: an LV that wasn't active when the dump was made, so its content isn't in the backup | `lv` (`VG/LV`), `bytes` | Review: `--accept-empty` with that LV, on an explicit yes |
| `luks_unread` | commands.rs `luks_defaults` (the user's decision, 2026-12-22): a LUKS2 container assemble would make anew whose header metadata the dump couldn't read (its content has `json_error`), so its cipher, key size, keyslot cost, tokens and persistent options aren't known; not LUKS1, and not a header the dump kept (written back whole, its metadata read from the kept file) unless neither copy in that file can be read | `dev` (the device or `VG/LV`, as `--accept-luks-defaults` takes it), `json_error`, `accept` (whether that flag can make it: false where the dump doesn't show its data offset and sector size, so what was in it can't be shown to fit, and for the containers Ubuntu Core and GNOME OS seal (its encrypted partitions, its root), whose TPM and recovery keys a new volume key would leave useless; not for another container there, a data disk's) | Review: unless `accept` is false, `--accept-luks-defaults` with `dev`, on an explicit yes (bko-rescue's < Use the defaults >, the focus on No); bko-stick-restore `--accept-luks-defaults DEV` |
| `opal_key_size` | commands.rs `luks` (`opal_key_too_big`): a LUKS2 container assemble would make anew that the cipher and the drive (OPAL) encrypt together (a `hw-opal-crypt` segment), whose recorded key is both keys', more than the cipher takes (768 bits for XTS's 512 and the drive's 256): luksFormat would refuse it after the wipe | `dev`, `key_bits` | report |
| `luks_inline_integrity` | commands.rs `luks` (`inline_integrity_refused`): a LUKS2 container assemble would make anew that has inline integrity (the requirement `inline-hw-tags`, cryptsetup 2.8), whose cipher works only with integrity (`aes-gcm-random`), or whose recorded key has the integrity's key in it and is more than the cipher takes (768 bits for XTS's 512 and HMAC-SHA256's 256): luksFormat without integrity would refuse it after the wipe | `dev` | report |
| `fs_unrecognised` | unrecognised.rs `unrecognised_problems`: a device with nothing recognised on it (`content` null) that fstab, the mounts or `backup_sources` name, on a disk being restored, or a whole disk with no partition table (which gets no target), or (2026-12-22) a whole disk with a GPT, of which the dump has the table alone (it gets its target; an older dump, or a disk "What a disk holds itself" leaves its table): one with something made over an older table, or a partitioned one that a line of fstab names by mistake; (2026-12-24) an md array with a GPT likewise; not for a `noauto` line, and `nofail` spares only a disk with no table; (2026-12-28, geom.rs `unplaced_problems`) a FreeBSD mount from something on the disks that load can't make (a gmirror volume, a partition of a BSD disklabel: `not_on_disks` in its entry of `storage.mounts` says what, and `stands_on` has the names of what is under it: `vtbd0p3`, `vtbd0`, ...), which fstab makes at each start, or `/` | `dev` (the device or `VG/LV`, as `--accept-empty` takes it), `mount`, `type`, `by` (`fstab`, `mounted`, `backup_sources`) | report, or the shell: `--accept-empty` with `dev` (never for `/`): bko-rescue's < It may come back empty > asks about that `dev` alone, the focus on No; bko-stick-restore `--accept-empty DEV` |
| `boot_area_missing` | bootarea.rs `boot_area_problems` (the user's decision, 2026-12-22): a boot area the dump has no copy of, and says why (its `esp_image_error`, `boot_code.error`, `boot_code.gap_error` or `boot_areas_error`: a read of it fell short; or `esp_image_too_big`), on a disk being restored: an ESP mounted nowhere, a boot partition's code, the code in a GPT disk's MBR (not illumos, whose installboot writes it) and between an MBR and the first partition (not Linux: there grub-install writes it), and the boot areas of Tiny Hat, EasyOS and Ubuntu Core where the source started by BIOS, or can only (Tiny Hat's 32-bit image).  A too big ESP only on FreeBSD, DragonFly, Haiku, Redox and Sculpt OS, whose load puts no loader on it; elsewhere a note | `dev` (the partition, or the whole source disk for code in none, as `--accept-empty` takes it), `what` (`esp`, `boot_code`, `mbr`, `gap`, `boot_areas`), `why` (`unread`, `too_big`), `boots` (whether the system starts without it: `yes`, `unsure`, `no`), `loader` (load puts the system's own loader on the new ESP), `again` (what is left to do after a restore without it, with the commands where bko-holt knows them; null where `boots` is `yes`) | `unread`: back up again; `too_big`: copy its files to another place first, or on FreeBSD mount it and back up again; on DragonFly copy the slice with `dd`, as its kernel misreads files on a mounted FAT; or `--accept-empty` with `dev` on an explicit yes: bko-rescue's < Go on without it > asks about that `dev` alone ("Restore without it?", the focus on No), and Done repeats `again`; bko-stick-restore `--accept-empty DEV` |
| `only_copy` | unbacked.rs `only_copy_problems` (audit r2stacks-3): a filesystem format makes anew that was mounted nowhere when the dump was made (the `not_restored` note's `unmounted_fs`), or, since 2026-12-24 (the user), that another mount hid (`covered`: all of it, or what no backup has of it), or, since 2026-12-25 (the user), of which only a directory was mounted, a bind (a dump of before 2026-11-11, without `backup_sources`, goes by its mounts for these and for one mounted nowhere, since 2026-12-28, but tells of no hidden one), or, since 2026-12-28 (the user), a btrfs with a subvolume that no mount showed (one refusal for the btrfs, which names them; not for a snapshot by its own record, read-only with a link to another subvolume, or Timeshift's or nobara-updater's by its path, nor for one that holds directories alone (`space.has_files` false) or, in a dump without that figure, that holds one that was shown), or, on KDE Linux, Tiny Hat and Ubuntu Core, a partition of the user's own on the system's disk that isn't of its tree, mounted (`not_in_tree`) or not (of any type, NTFS and exFAT and another system's ESP too, and what load makes nothing of: apart.rs), is on a target this run wipes or formats right now: the source's own disk restored in place, or its disk as another source disk's target (kernel names move; `target` is then that disk, not the one `dev` is mapped to), where it is the only copy; not on the target of a source disk that held the same type and UUID itself (a clone or another device of its btrfs, in the backup or looked for on its own account); not on a target this session's partition stage wrote.  Known by its type and UUID, and told from one that an earlier restore made there under the same UUID by what a new one has anew: an ext's and an XFS's creation time (`mkfs_time`; an XFS's in dumps since 2026-12-24, and none in one of the older format; with another time, only an XFS with nothing on it is a restore's, as `xfs_repair` can make the root inode anew, whose time it is), a btrfs's `generation` (that of a young one, below 10000, a new one soon reaches), bcachefs's internal UUID; load makes no NTFS and no exFAT, and leaves a FAT beside an own tree without files.  Of what load makes nothing of there (a LUKS container that wasn't open, a member of an md array that wasn't running, another system's filesystem as UFS, which it leaves empty since 2026-12-24; whatever the partition's type, but for LUKS that crypttab opens for swap) by its type and UUID alone (an md array there with a partition table is refused as a whole, by its members: load makes no partitions on it); what no probe knows (BitLocker, ReiserFS, HFS+) by its partition (its PARTUUID, or in an MBR its start), if that holds something that no probe knows still: a restore leaves it blank.  Since 2026-12-28 (the user; apart.rs `by_name`) the same on any system where the dump has a name for it (the device's `unrecognised.type`, udev's: BitLocker, ReiserFS; not in an older dump) and nothing had it mounted or open: a partition, what is in an open LUKS container, an md array or a partition of one, each known as a filesystem there would be, and a whole disk with no table, which needs no target, where another disk's target is that disk (by its WWID, or serial and model; with neither, one of its size that holds something no probe knows: `undated`).  Not an LV on an ordinary system: with nothing recognised on it, the backup has it byte for byte.  Since that day (the user; unbacked.rs `idle_left_empty`) also an NTFS or exFAT that nothing had mounted, on any system but SteamOS, where its place is left empty: known by its type and UUID, or by the container under it (not on an LV, which the backup has byte for byte; mounted, it isn't refused, and is left empty with a note).  Not what has no name (a boot loader's code): a note at most.  Since rank 6 of the audit's batch plan (crypto-1; list A item 8, A27's md and LUKS exclusions), also: such a filesystem on an md array or in a LUKS container, where the target holds right now the container under it as the dump found it, made at the same time (an md member's `creation_time`, a LUKS header's `format_id`, so an earlier restore's, made anew, isn't refused; from a dump that has no such time or `format_id` it is `undated`, since 2026-12-28; since 2026-12-25 (the user) also one on an LV, mounted nowhere, in part or hidden, known by the UUID of its physical volume, and one in a LUKS container on a disk or partition whose header the dump kept: load gives an earlier restore's the same, so both are `undated` (but an LV on LUKS that says which luksFormat made it), and a second restore in place asks again; not a snapshot nor a Qubes volatile volume; since 2026-12-28 (the user) also one in a LUKS container or on a running md array on an LV, and a LUKS container or an md member on an LV that was closed; all of these since that day (the user) also on a data disk of KDE Linux, Tiny Hat, Puppy, EasyOS or Ubuntu Core that the backup has a raw volume's image of and that `disk_not_in_backup` doesn't refuse, where `--leave-out-disk` with that disk is the other way, which the text names, and with them what was mounted on such an LV (whatever its type, `why` `own_tree`), where the volume group is on the system's own disk too, so that `disk_not_in_backup` can't leave the disk out and `--accept-empty` is the only way (on KDE Linux, Tiny Hat and Ubuntu Core so is a mounted plain partition, md array or partition of one on such a disk, whatever is under it); and one beside an own tree is refused there too, however many of LUKS, LVM and md it is on: it is known by what its partition shows, an LVM physical volume by its UUID, which load gives the new one too; its `dev` is VG/LV, md0, or the opened container's dm-N); and a container the dump found closed, which load makes nothing on (a LUKS container no crypt device was open on; an md member of no running array; a closed LUKS container on an md array whose data begins in the members' first 4 MiB; since 2026-12-28 (the user) an md array, wherever its data begins, with a partition that holds something, not swap, and that nothing mounted, by its members, as load makes no partitions on it and may erase it; since that day too on a data disk of KDE Linux, Tiny Hat, Puppy, EasyOS or Ubuntu Core, and on any system one on an LV, by the physical volume's UUID, so `undated`), where a target this run's partition stage wipes holds it right now (the same type and UUID, and creation time or `format_id` where both have one).  Also where that isn't known (the user's decisions, 2026-12-22): the place it was in can't be read and nothing was recognised there (`unread`, on its own source disk's target alone: the partition that begins where the source's did; where this system shows none there, any, or the disk itself, whose table may name one, or does; not on a target whose WWID or serial shows it is another disk), or one of its type and UUID is there and it can't be told whether an earlier restore made it (`undated`: a FAT with files on it, F2FS, JFS or NILFS2, a young btrfs, an XFS made at another time that isn't shown to be freshly made, one of a dump that doesn't have those figures, unless it uses less than at the dump and is shown to be freshly made, or one on LVM, or in LUKS whose header the dump kept or beside an own tree; and, where it was mounted nowhere, a newer one too, as what came onto that since is in no backup either: any but an ext made at another time, an ESP, and one that uses less than at the dump and is shown to be freshly made); for one on md or LUKS and for a closed container (on any target this run wipes, as for the plain one), `unread` where no target holds the container and its place on its own source disk's target can't be read.  Also since 2026-12-28 (the user: one rule, only-copy-rule.md; zfslost.rs `problems`), of an imported ZFS pool, one problem for each: its volumes (not one for swap, illumos' `POOL/dump`, or one of which the backup has all that is on it, as Ubuntu's keystore), and its datasets that nothing had mounted, or that another mount hid, and that are no source, where such a target has a device of the pool right now that holds its data (not a cache, a spare or a log), by the pool's GUID; with the GUID that the dump has for that device it is that pool, else `undated` (so too where the LUKS container or md array that it is in was made at another time, and in GELI, which has no ID and is known by its size and cipher, and off Linux by the scan's word where it couldn't be read; where the dump doesn't say how to find a device of the pool, `unread`, but not on a blank target or one known to be another disk; load gives a new pool the old one's GUID, but on illumos, and a device never).  Not a dataset whose `objects` is 2 at most, that refers to 1 MiB at most (FreeBSD's and MidnightBSD's dumps, since 2026-12-28: it is empty; no note names it, unless its snapshots hold more than 1 MiB by `used`, less its own data, what is below it and what a reservation keeps, and then only a note), nor one that refers to 256 KiB at most, nor a clone with 1 MiB at most of its own: a `not_restored` note names those.  In a layout of the rescue stick's (any pool has its `altroot`, `/mnt/bko-src`) also each dataset, mounted or not, of a pool that isn't under that, unless it is a source, and a volume of it that is none (`beside`).  On FreeBSD and illumos a dataset is hidden where a later one of `storage.mounts`, of another source, is at its `target` or above (not a `unionfs`, nor a `nullfs` of the place itself; illumos' `lofs` mounts aren't in the dump).  In a layout of bko-backup's (`snapshot_root`, and no pool with that `altroot`) that has `storage.left_out`, that asks about what it names, and this about nothing else but a dataset of 256 KiB to 1 MiB that an older one passed over; one without that list has every dataset with `canmount=on` and a path.  Not beside an own tree (`disk_not_in_backup`).  With `--reformat` it is still what the dump found that is looked for.  A closed container off Linux (a Linux disk beside the system's own) goes by the disk scan, as `zfs_stale_pool`'s: what it recognised, and any read error it met where it recognised nothing.  And left_out.rs `problems` (QA 22), where bko-backup's layout lists something as left out (`storage.left_out`): each target that this run erases something on and that isn't blank (nor one that can't be read), whatever is on it; not one this session's load wrote.  Such a target has this problem alone: no other `only_copy` or `zfs_stale_pool` about something on it.  Since 2026-12-28 a FreeBSD's or MidnightBSD's too (geom.rs `lost` and `unknown`, for all but ZFS): what nothing had mounted or attached, what another system has beside it, and (`type` empty, with `undated`) a partition with the dump's `unrecognised` (`type`: BitLocker, ReFS, APFS or HFS+, null where its first bytes don't say; no such key where it is blank or its type holds no files), or an older dump's with `content` null, where its place isn't blank: apart.rs `by_name` has none of a FreeBSD dump's, so each is asked about once | `dev` (the source device, as `--accept-empty` takes it: for one on md or LUKS the filesystem's md or device-mapper device; for a closed container its partition, disk, LV or md array; for a partition of an md array the array), `target`, `type` (the filesystem's, as the dump found it; for a closed container `crypto_LUKS` or `linux_raid_member`; of what no probe knows udev's name for it, or empty; empty for a partition table), `mount` (fstab's mount point, of a btrfs with `hidden`, `hidden_part` or `part` that of such a subvolume, or empty); since 2026-12-24 `why`, why no backup has the files: `unmounted` (mounted nowhere: it has none of them), `hidden` (another mount hid it: it has none of them), `hidden_part` (another mount hid it or subvolumes of it, but the backup has others of its files), `part` (since 2026-12-25: only directories of it, or of a subvolume of it, were mounted, by binds, and all of it nowhere: it has those alone; since 2026-12-28 also a btrfs with a subvolume mounted nowhere; a btrfs with that and a hidden subvolume is one problem, whose `text` and `way` name both, `hidden_part` or, of a subvolume mounted nowhere, as it was hidden), `own_tree` (it was mounted, beside the tree that is all a backup of that system ever has: it has none of them), `fuse` (since 2026-12-29, FreeBSD's and MidnightBSD's: something was mounted by FUSE, and the dump can't say from which device, so the backup may have its files; always `undated` or `unread`, and no `way`); with `unmounted`, `own_tree` and `fuse` it comes back empty (of an NTFS or exFAT, and of what load makes nothing of, only the partition or the LUKS container; on an LV or an md array nothing of it comes back, but what is there isn't cleared for certain), with the others without those files; and `way` (a phrase for people, within a sentence, as `mount it` or `unmount what hides it`: what to do before backing up again for that backup to have them; null: nothing simple would, or, on a system whose backup is its own tree, nothing at all).  Without `why` (an older bko-holt) it is `unmounted`; of a word a reader doesn't know it says only what is true of all of them; for one on md or LUKS, for a closed container and for an md array's partition, `container` (`crypto_LUKS`, `linux_raid_member` or, of an array on an LV, `LVM2_member`, the container found) and `container_at` (the target's device that holds it, kernel name, off Linux the disk scan's name for it; not with `unread`); `unread` (what can't be read and why) or `undated` (true), where that is the reason; `unrecognised` (true, since 2026-12-28), where no probe knows what is on it: the restore makes nothing in its place, and `way` is null; `left_empty` (true, since 2026-12-28), the same of an NTFS or exFAT that nothing had mounted, or that is beside an own tree; `partitions`, only for an md array: those of its partitions that nothing mounted, each with its type, as `md0p2 (ext4)` (the backup may have the others; where it is the system's own tree it has none, and those that were mounted, as `md0p1 (ext4, mounted at /srv)`, or of a type that the dump doesn't know, as `md0p3 (unknown type)`, are named too), with `why` `unmounted` (or `own_tree`, where only mounted ones are named) and `way` since that day; `datasets`, only for a ZFS pool (`type` `zfs`, `why` `datasets`, `dev` its first device, `pool` its name, `guid` its GUID; `way` null where a volume is among them, as mounting is no way to have that): what no backup has of it and `--accept-empty` doesn't name yet, all of it, each with `name`, `kind` (`volume`, `filesystem`), `bytes` (what it refers to, or null) and `hidden` (true, only where another mount hid it), and with them `names`, each name of a device of the pool that `--accept-empty` takes for all of it (not a cache's, a spare's or a log's), and `beside` (true), only where the rescue stick made the layout and hadn't opened this pool, as it was imported already; `lvs`, only where the problem is of several LVs (one problem for all those that a target holds alike): each one's own problem, whole, as it would be alone (`code`, `text`, `dev` as VG/LV and the rest), the first being the one that the fields beside it are of; for a btrfs's seed device (seeds.rs, 2026-12-24; on any target, so without `target` and `mount`: the restore leaves it empty) `seed_of`, the UUID of the btrfs built on it, which has its files in the backup (of several, as each `btrfs device add` on a mount of its own makes one, the UUID of each, with a space between: one problem for the device, as one yes is for all); and, only where the backup hasn't those either, or not all, `why` and `way`, of that btrfs (of several, of the first of which the backup hasn't them, so a reader says only what is true whichever it is; the text says it of each) (`hidden`, `hidden_part`, `own_tree`, or `left_out`: it isn't among what the backup reads); since 2026-12-28, where the disks that `dev` is on may be left out instead (beside a raw volume or a raw partition, on a data disk of a system whose backup is its own tree, and `target` was chosen for one of those disks: another's is erased all the same), `disks`, `os` and `images`, each as `disk_not_in_backup`'s, with `lvs` those of all of them and in each one's own its own: `--leave-out-disk` with each of `disks` answers it too, and then those `images` aren't written (missing: only `--accept-empty` does); for a target as a whole its path, `/dev/vda`, with `type` and `mount` empty, `left_out` (what isn't in the backup, in words: the first eight, and how many more) and `contents` (what the target holds, as the probe names it) | the shell: mount it (one that was hidden: `way`) and back up again, or, where no backup of that system would have it either, back it up another way first and then, or without that, `--accept-empty` with `dev` on an explicit yes: bko-rescue's < It may be erased > asks about that `dev` alone, with `lvs` about each in turn ("Erase its only copy?", with `unread` "Erase what can't be read?", with `left_out` "Erase this disk?", or "Erase what the backup lacks?" where the backup has part of it or `why` isn't known, and for a pool's `datasets`, the focus on No); bko-stick-restore `--accept-empty DEV`; with `disks`, `--leave-out-disk` with each instead, on an explicit yes: bko-rescue's < Leave the disk out > beside that fix, and bko-stick-restore once the disks are chosen |
| `zfs_stale_pool` | unbacked.rs `stale_pool_problems` (audit 2026-12-14 list A, entry 6; FIXES A14, Batch 3 concern 2): an exported pool with an imported pool's name but another GUID (the WARNING note "isn't the imported POOL ... but another pool of that name"; nothing restores it, no backup has it) holds its label right now on a target this run's partition stage wipes: the source's own disk restored in place with `--erase`, or its disk as another source disk's target (`target` is then that disk; not one whose source disk held a device of that pool itself, looked for on its own account), which would erase that pool and end with exit 0; for a pool on LUKS or md (review-today P-5, `stacked_stale_problem`), the target holds right now the container under it whose wipe erases it (the same type and UUID, an md member's creation time and a LUKS header's `format_id` too where both have one): a LUKS container load formats anew (also under LVM or md), or the members of an md array whose data begins in the first 4 MiB and ends in the last 1 MiB of each (so the stage zeroes all four labels; for a pool on a partition of the array, md9p1 as ZFS makes it on an md device given whole, the array's table goes with its front, and load makes no partitions inside an md array); not an LV on a plain PV, a LUKS2 header the dump kept, or an md array whose data begins past 4 MiB (they are put back where they were, the pool's front labels kept); not on a blank target or one holding something else (the note alone), not on a target this session's partition stage wrote, not on a run whose partition stage doesn't run.  Also where the pool's or the container's place can't be read and nothing was recognised there (`unread`, as `only_copy`'s; off Linux any read error the disk scan met, unless it recognised something where the pool was) | `dev` (the source device, as `--accept-empty` takes it: for a pool on LUKS or md, the device-mapper or md device the pool is on, or the array's partition), `target`, `pool` (its name, the imported pool's too), `guid` (the stale pool's), `live_guid` (the imported pool's); for a pool on LUKS or md, `container` (`crypto_LUKS` or `linux_raid_member`, the container found) and `container_at` (as `only_copy`'s; not with `unread`); `unread` (what can't be read and why), where that is the reason | the shell: import it under another name, as the dump's warning says (`zpool import -N GUID NEWNAME`, see where its datasets go and what it has lost, mount them), and dump and back up again, or restore onto another disk, or `zpool labelclear` it; or `--accept-empty` with `dev` on an explicit yes, which erases it as before: bko-rescue's < It may be erased > asks about that `dev` alone ("Erase an old pool?", naming the disk it is on, `pool` and both GUIDs; with `unread` "Erase what can't be read?"; the focus on No); bko-stick-restore `--accept-empty DEV` |
| `zfs_not_imported` | unbacked.rs `pool_not_imported` (QA 2): a ZFS pool the dump found by its labels that wasn't imported when it was made, nor another of its name (that one: `zfs_stale_pool`): no backup has it, and the dump doesn't say what it was made of. On any target. A destroyed pool (state 2) too. Not where a device of it has something else on it (mounted, with holders or partitions, active swap, or another signature: mkswap and `mkfs.xfs -K` leave an old pool's labels, and the dump then takes the device for the pool's; what only udev recognises, BitLocker say, is among `other_signatures` for it), nor one on a device that the dump doesn't describe (`commands::label_taken`, `report::pool_device_taken`): that is a plain refusal (`other`), which says what is there and what to do, and `--accept-empty` with such a device answers nothing, as a yes would give up what is there now too. The same refusal goes for the other old labels with something else on their device: of another pool of an imported one's name (else `zfs_stale_pool`), of an imported pool on a device it no longer has, and of a spare or cache device of no imported pool (else a note) | `dev` (a device of the pool, as `--accept-empty` takes it; any of its devices is taken), `pool` (its name), `guid` | import it and dump and back up again, or `--accept-empty` with `dev` on an explicit yes, after which nothing is made on its devices: bko-rescue's < It may come back empty > asks about that pool alone ("Restore without a pool?", the focus on No); bko-stick-restore `--accept-empty DEV` |
| `disk_not_in_backup` | unbacked.rs `other_disk_problems` (audit 2026-12-14 A6: KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core; ZimaOS since 2026-12-23) and load/steamos.rs `steamos_layout_problems`: a system whose backup is its own tree only, and a used disk of the layout that holds none of that tree, so a restore would erase its target and leave it empty; since 2026-12-24 (the user) also a disk that the backup has only raw volumes' images of (a virtual machine's disk on LVM), where a filesystem beside them, not one inside such an image, was mounted and would come back empty, and since 2026-12-25 (the user) where a ZFS pool beside them was imported, with a dataset mounted or not (SteamOS and ZimaOS refuse any other disk; what nothing had mounted or open beside such a volume is `only_copy`, where a target holds it); one problem for all such disks, with those that can only be left out together with one, as a volume group is on both (coded 2026-12-18; `other` before).  Not where that group is on the system's own disk too, so that nothing can be left out: what was mounted on an LV there is `only_copy` where a target holds it (2026-12-28, the user), and so is a mounted plain partition or md array there, on KDE Linux, Tiny Hat and Ubuntu Core.  But an imported ZFS pool whose disk can't be left out (on the system's own disk, wholly or with a device alone, if only a cache; or on one with a raw partition whose image the backup has) is a problem of its own (2026-12-25, the user), one a pool, on any target, new disks too, which `--accept-empty` with the name of one of its devices, or of what that is on, answers: the pool is made again, empty (not on SteamOS, which only warns of a partition on its own disk); not for a pool that load can't make whatever it is told (a device the dump lacks, plain dm-crypt, a partition of an md array, a special vdev), which has that refusal alone, and in the dump no option | `disks` (the layout's disks, as `--leave-out-disk` takes them; empty where load can't leave them out, as a pool of theirs has a part on another disk, the system's own say, and for such a pool: the text says what to do, and nothing is to be offered), `system` (the disks that stay, as `dump --only-disk` takes them; empty for such a pool), `os` (`KDE Linux`, `Tiny Hat`, `Puppy`, `EasyOS`, `Ubuntu Core`, `ZimaOS`, `SteamOS`), since 2026-12-24 `images` (what the backup has an image of on them, and nothing else: for each its `name`, `VG/LV` or a raw partition's device, and the `disks` of these that it is on; left out, it isn't written either, and stays in the backup; empty: the backup has nothing of these disks) | Disks (asked once, before a target is chosen) or Review: `--leave-out-disk` with each of `disks`, on an explicit yes (No is the default); else dump again with `--only-disk` |
| `raw_image_missing` | rawlist.rs `check`, and rawvol.rs `raw_stack_problems` for a raw volume that load makes something on: `--repo`'s snapshot, listed before anything is written, doesn't hold a raw volume's or raw partition's image as the plan needs it | `path` (the image; null: all of them), `why` (`missing`, also where the snapshot has no `/.bko-holt`; `size`; `unlisted`: the listing failed); with `size`, `have_bytes` and `need_bytes`; with a raw volume's `missing`, `lv` (one problem a volume) and `mount` (where fstab mounts it, which an empty one leaves to be made; null: nowhere); neither of these for a volume that load makes something on (a LUKS container, an md array, a volume group, a ZFS pool, a btrfs over other devices too; one problem for each thing made): `--accept-empty` is no answer there, and naming it changes nothing (2026-12-24) | another snapshot, or `--accept-empty` its `lv`, or report; without an `lv`, the text says what to do (dump and back up again) |
| `live_wont_fit` | load/space.rs `confirm` (2026-12-26): the live system's files take more than a btrfs or a ZFS pool made here can hold.  Refused only where the dump's figures (`storage.btrfs[].space`, a dataset's `space`) and the sizes in the backup's own listing (`ls`, asked for only then, once, for 2 minutes at most, with a line on stderr) both say so, each the least that a restore takes, and nothing there compresses them; so never of a dump without figures, nor where the backup can't be asked (`live_may_not_fit` then).  `--no-space-check` makes it that note too | `fstype` (`btrfs` or `zfs`), `id` (the btrfs's UUID, the pool's name), `mounts`, `needed_bytes` (the lower of the two), `most_bytes` | a bigger disk; where the disk is bigger already and only the partition too small, the text names `--fit-largest PCT` or `--fit`; `--no-space-check` by hand |
| `backup_unusable` | load/inbackup.rs `check` (2026-12-28): a run that erases the targets and restores from `--repo` asks the archiver once (`ls` of the file that shows the system's top directory, /etc/fstab mostly) before anything is written, and the snapshot can't be read (no repository there, a wrong password, no such snapshot) or doesn't have that file, also where the /DIR of a `--snapshot ID:/DIR` is a file or a symbolic link in the snapshot, or /etc a file (until 2026-12-30 a note, or nothing for an image-based system, and the disks were erased).  Of an image-based system without that file: whether the snapshot can be read, and DIR is a directory in it.  Not asked where the archiver would ask for the password itself or reads it from a pipe, nor under --json (bko-rescue has read the dump out of that snapshot before): a wrong one shows there when the restore stage begins.  No answer in 20 seconds is a note, and the run goes on; so is an /etc that is a symbolic link in the snapshot, which `ls` doesn't follow (a second question, `ls -l`, tells it from a file) | `why` (`unread`, `no_system`), `snapshot` | the text says it: the right password, repository or snapshot; `--snapshot ID:/DIR` for a system that was mounted at /DIR when it was backed up |
| `dump_misread` | misread.rs (audit 2026-12-14 list A item 14, records-1, records-7, open-5): what the dump read wrongly, which would fail after the wipe or come back as other bytes that the restored system names. `what`: `fs_type` (an fstab line the mount stage mounts whose type is no filesystem type: a dump before 7abd0f48 split it at a no-break or ideographic space; Linux only), `fat_label` (a FAT label that isn't ASCII, which mkfs.fat refuses under LC_ALL=C), `label` (a label read with U+FFFD that fstab, crypttab or a boot entry names by `LABEL=` or by-label; one nothing names is a plan note instead), `mount_point` (an fstab mount point read with U+FFFD; one only the mounts had is a note), `root_line` (fstab's `/` by a kernel name that the dump resolved to another filesystem than / was mounted from: a stick backup's numbering; one it resolved to nothing is mounted from the mounts' device, as before) | `what`, `dev`, and as they apply `mount`, `type`, `label`, `named_by` (`fstab`, `crypttab`, `the boot entries`), `spec`, `resolves_to` | none in place: fix the source (an ASCII or UTF-8 label, fstab by UUID=) and back up again, or dump again with this bko-holt (`fs_type`) |
| `from_bug_report` | plan.rs | | restore from the dump itself |
| `not_root` | plan.rs | | internal |
| `unsupported` | commands.rs and the families: a layout feature load doesn't build | `what`: the feature, among them `--new-uuids`, a filesystem type load can't make (its name), `bcachefs_encrypted`, `bcachefs_multi_device`, `jfs_external_log`, and (audit B2, each one the dump warns of too) `md_external_metadata` (an md array of firmware RAID: `external:` metadata, Intel IMSM or DDF, which `mdadm --create` refuses after the wipe), `bcache` (a bcache backing or cache device; also a bcachefs with `nr_devices` 0, which an older dump took bcache's superblock for), `xfs_realtime` (an XFS with `realtime_blocks` > 0: mkfs.xfs would get no `-r rtdev=`), `xfs_short_last_group` (an XFS of one whole allocation group and a last one under 16 MiB, as `xfs_growfs` leaves it: mkfs.xfs leaves that group out, and refuses the one left after the wipe, "at least 2 superblocks", where neither the size left (under 300 MiB) nor its internal log (under 64 MiB) is small enough to set fstests' variables; where one is, load makes the one group and says so in a note), `btrfs_seed` (seeds.rs, 2026-12-24: a btrfs built on a seed device that the source mounted by itself too, or that fstab or the boot configuration names), `btrfs_device_too_small` (a btrfs with fewer devices here than it had, on one under the 109 MiB that mkfs.btrfs takes), `btrfs_device_too_small` (`dev`; a device of a btrfs with seeds, or with fewer devices here, on which mkfs.btrfs makes none).  `ext_size`: an ext2/3/4 bigger than mke2fs makes with its features, as `resize2fs` can grow one (dump doesn't warn of it), or a bigalloc one that a fit makes too small for its inodes.  With `dev` too (2026-12-24), as `--accept-empty` takes it: a partition of the user's own beside KDE Linux's, Tiny Hat's or Ubuntu Core's tree, or what is on it, whose type load can't make; with that it is left empty (apart.rs; where a target holds it right now the plan has `only_copy` instead, with the same `dev`).  Without `what` (2026-12-22, unmakeable.rs, dump warns of each): `disk`, a disk whose table load can't make (on Linux an MBR with no partition, unless the dump has its boot code; a partition from sector 0, unless `whole_disk` says the disk is a FAT itself: "What a disk holds itself"; on the other systems (2026-12-23) an extended partition, or a table `write-table` can't put on the target, as one that goes past its end: refused only where this run writes the table, but an extended partition with Haiku's `/` in it always, other/haiku.rs), or `vg`, a volume group with a PV that is on no device of the dump, as one on a disk that keeps an older GPT, or a group none of whose PVs is in the dump for that reason; or (2027-01-01, unseen.rs, by one rule with the dump's warning in `restore_refused`) a group that LVM can't make or activate: an exported one, one of two with the same name (one problem for both), or one with a PV bigger than its device (layload.md, "assemble").  That one also has `why` (`exported`, `same_name` or `pv_too_big`), `says` (why LVM can't, a clause), `leave_out_vg`, an array of the ways to restore everything else, and `needed`, an array of the groups that the system can't do without, each `name`, `uuid`, `on` (its devices) and `why` (a clause).  A way is `vgs` (what `--leave-out-vg` takes, one for each group), `groups` (each `name`, `uuid`, `on`), `volumes` (`VG/LV`), `mounts`, and `missing`, clauses that say all that the restored system comes back without.  No way: an empty array | report; for `dev`, `--accept-empty` with it, by hand only; for `disk`, `--leave-out-disk` with it where the system doesn't need that disk, by hand only (the text says whether, and what to do else); for the `vg` of a group that LVM can't make or activate, `--leave-out-vg` with it (of two with one name the UUID, which the text has) where the system doesn't need the group: the menus offer what `leave_out_vg` has, and say why not for `needed` |
| `other` | every site not yet coded | | its text; blocks; Try again, Shell, Report |

### Notes

`target_bigger` (`disk`, `target`, `bytes`), `target_unread` (`disk`,
`target`: a target with a read error, `unread` above; `--erase` doesn't
take the note away), `fit_change` (with `fit`'s
figures; also a `--fit SRC=...` whose SRC has no target here, `disk`:
nothing is fitted for it), `fit_grow_elsewhere` (reserved: no bko-holt
writes it, as since RT10n each disk has its own `--fit` and a shrink
never grows another disk), `pool_renamed` (`pool`, `as`),
`partition_runs` (`--erase` and no record: the disk is let go of and
wiped), `release` (what holds a target is stopped first), `source_empty`
(`disk`: one that needs no target, as it holds nothing, or, since
2026-12-24 in the text, what only udev has a name for: `unrecognised`),
`luks_pbkdf`, `luks_defaults` (`dev`: `--accept-luks-defaults`'s
container, and what of the source's isn't kept),
`luks_integrity_dropped` (`dev`: a LUKS2 container with inline integrity,
the requirement `inline-hw-tags`, made anew without it),
`luks_keyslots_lost` (`dev`, `keyslots`, `back`: a LUKS container made
anew whose header had `keyslots` keyslots a passphrase or key file opens
(a token's own, in `tokens`, not counted; a passphrase's that deepin's token
or a `luks2-keyring` one marks is), and the most that come back, `back`; not
where a note of code `other` says so already),
`kept_header_requirement` (`dev`, `requirements`: a kept LUKS2 header's
that not every cryptsetup restores), `vg_left_out` (2027-01-01, a volume
group that `--leave-out-vg` left out: `name`, `uuid`, `on`, and `volumes`,
`mounts` and `missing` as in the `unsupported` problem's `leave_out_vg`),
`reformat` (`mount`, `from`, `to`), `token`
(a token not restored), `stays_attached` (softraid),
`zfs_features_unchecked` (`pools`: `zpool upgrade -v` answered with no
feature table bko-holt can read, so `zfs_feature_unknown` wasn't checked),
`kernel_mount_unchecked` (`dev`, `type`, `features`, `kernel`, `why`:
`driver`, `memory` or `trial`; `kernel_cannot_mount` couldn't be checked),
`raw_images_unchecked` (a plan that would have the archiver ask for the
password, so `raw_image_missing` wasn't checked; in `--json` documents
too since GN8, as the plain plan has it; in the plain plan alone, one
whose repository's address has `REDACTED` for its password, as
report-bug's plan of a recorded run. Where the plain plan lists the
images but `--json` doesn't (a password variable set, or one in the repo
URL beside `--password-file`), the document's `text` still lacks the
listing; those documents are refused by `password_needed` or
`repo_has_password` anyway),
`snapshot_unchecked` (the run goes on with this session's copy, and nothing
says whether that is of `--snapshot`'s, as one of the two is a word such as
`latest` and the archiver didn't say which snapshot it is; J10; or,
2026-12-28, the run goes on with a restore opened after a restart, which
left no record of the snapshot),
`duplicate_name` (`spec`, `mount` or `name`, `devices`, `picked`,
`picked_by`, `link`: an fstab or crypttab tag, or udev's link of one,
that more than one filesystem, LUKS header, swap area or partition held on
the source, the dump's `ambiguous`; the text says which of them the
mapped disks restore and, where two or more keep the name, suggests
renaming one), `bystanders` (`disks`: the disks attached here that
`--only-disk` and `--exclude-disk` leave alone, never a target and never
written; plan and status list them), `not_restored` (`device`, `what`:
`unmounted_fs`, a filesystem the dump saw mounted nowhere, or
`not_in_tree`, one mounted but outside the own tree that is the backup of
KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core or ZimaOS; `mount`, fstab's
mount point, where it has a line: format makes it anew and the restore puts
nothing in it, since no backup of files has its files; a filesystem on an
LV that was mounted nowhere is still `other`; load/unbacked.rs.  On KDE
Linux, Tiny Hat and Ubuntu Core both also of a partition beside the tree that
load leaves empty, and of what is on an LV or an md array there that load
makes nothing of: load/apart.rs.  And
`covered`, a filesystem that another mount hid when the dump was made, over
it at its mount point or over a directory above that: no backup of files
has its files, or not all of them; where the restore mounts it, it gets the
files that the backup has at that place instead (one of an own tree's
partitions, SteamOS's too, that another disk hid is in older dumps only: since
2026-12-24 the dump is refused, exit 3).  `covering`, a filesystem
that the backup was read from, where the restore mounts another at the
place (the one that it hid, or a third, as fstab says) or nothing, or leaves
out what the backup has there, as the boot stage needs the one that it hid
with its own files (at /boot, say; load/elsewhere.rs has the places): its own
files don't go back on it, and it comes back empty; or one that was hidden at
one place and read at another, where the restore mounts it at the hidden one
(`--reformat` makes it another type): it gets what was seen there.  `device`
is a ZFS
one's dataset; load/covered.rs.  And, by a last look at the finished plan
(load/landing.rs), where no other note says it: `astray`, a filesystem that
the backup has files of which the restore doesn't put back on it, at none of
the places where they were seen: with where they are in the backup, where they
go instead, or that they are left out, "(if anything)" where the dump can't
tell whether there are any; and `mixed`, one that gets files of another, or of
a share; or, since 2026-12-24, `btrfs_seed`, a btrfs's
seed device that `--accept-empty` leaves empty, or a seed that nothing is
built on, made an ordinary btrfs, all its files restored:
load/seeds.rs), `live_may_not_fit` (`fstype`, `id`, `needed_bytes`,
`most_bytes`: the live system may not fit the btrfs or ZFS pool made here, by
the dump's figures, and the restore goes on; load/space.rs, 2026-12-26),
`snapshots_may_not_fit` (`fstype`, `id`, `snapshots`: the paths of the btrfs
snapshots that by those figures may be missing at the end, often all of them;
empty if that isn't known; beside a `live_may_not_fit` too; `needed_bytes` with all of them, `most_bytes`: the restore
goes on, makes those that the live system needs, then the others, the newest first, and
leaves out each that finds no room; docs/design/live-first.md, 3.9), and `other` (among them, audit B5's
WARNING notes on BIOS boot code a restore doesn't write back: a disk that
boots by BIOS too, GRUB in a partition behind another MBR's code, a hybrid
MBR, a Puppy booted by BIOS; layload.md, "BIOS boot code that isn't
written back").  Done's
"after the first start" lines come from `token`, `pool_renamed`,
`reformat` and the `tokens` list.

### Failures (`failed.code`, exit 1)

| Code | When | Screen |
|---|---|---|
| `cmd_failed` | a command exited non-zero; or, of no step (`n`, `program` and `argv` null), `restore`, `boot` or `close` can't take off a btrfs top level (`close`: or the keystore) that a killed run left mounted, as `text` says | its program's help text, else the general one |
| `wrong_passphrase` | `cryptsetup open` exits 2 in `assemble` or `open` (*Check* GELI's `attach` and bioctl's codes at RT10f) | ask again |
| `archiver_failed` | the archiver exited non-zero; `tail` has its stderr (its `restore --help` check, which only a newer archiver passes, is `cmd_failed`) | Try again (the copy runs again) |
| `efi_vars` | a step that writes UEFI variables (`efibootmgr`, or a `grub-install` for an `*-efi` target without `--no-nvram`) failed and `here.efivars` is false | Install without an entry |
| `readback_failed` | a read-back found the device not as the source's | report |
| `not_done_after` | a stage ran but the disks don't show it done.  Not for close after a stop before format (format's row not done as close began, no `restore.started`): when close leaves nothing of load's open and its row says only "not made", it ends 0 with a note on standard error ("close: nothing of load's is open now, but the restore isn't made (...; format wasn't done as close began); to start again, run --only partition with --erase DEV"), no `failed` event (layload.md, `close`) | report |
| `no_restored_tree` | `boot` with no restored system in the tree (`--commit`) | Try again from Restore |
| `commit_refused` | `--commit` under `--sysroot` or not as root.  On Haiku (RT14) also a committed stage from partition on when the boot can't be told from the next (no identity at `/.bko-holt-boot-id`: `stage` partition or later), or, after partition, when the restart mark names no boot by its identity (an older bko-holt's `boot SECS`, by the clock, or a `boot_id` that is no identity): whether a restart came since can't be checked, so nothing is written, again and again; the text says to run the partition stage again from the shell (it erases the targets), restart, then go on (bko-rescue: Resume), and bko-rescue's Failure says the way on is the shell's (`REFUSED_TODO`) | internal |
| `write_failed` | a file load writes (a record, `boot.done`, a step's file), or a stage's writes not on the disks: a syncfs or fsync error, a file system the kernel made read-only, a ZFS pool suspended (holt/src/load/settle.rs) | report |
| `snapshots_failed` (exit 7) | the live system is restored, but not all of its btrfs snapshots; `text` names each and why, and `missing` lists them.  It comes at the end of the run, after the last stage's `stage_done`, so all of the run's stages ran.  Each had its own `snapshot_failed` or `snapshot_skipped` | no Failure: the stages go on to `close`, then Done names them and offers Try again (rescue-screens.md) |
| `lock_held` | another load holds the lock (J8); a `start`, then this, then `end` | wait, or the shell |
| `internal` | a panic | report |

The program's help texts (rescue-screens' "A stage's command failed")
stay in bko-rescue's `app/strings.rs`, keyed by `failed.program` and
`failed.stage`; bko-holt gives the facts, not the advice (rescue-screens'
open question 7).

## Disks of another size

The screens decided (2026-11-24): up to 10 % smaller or bigger is an offer;
a bigger shrink the user decides, when the data fits; a disk the data
doesn't fit can't be taken; growing has no upper limit.  bko-holt gives
the facts for that per (source disk, candidate) pair; the 10 % line is the
screens' policy and lives in bko-rescue (J5).

For each pair, `sizes[]` (and `disks[].target.size`) holds, every figure
fit's own (one rule, fit's, so the stick never does its own sums):

| Field | Meaning |
|---|---|
| `verdict` | `same`; `smaller_slack` (only unused space is lost: `--fit-largest 1` suffices, no partition changes); `smaller` (the largest partition shrinks, data fits); `bigger` (the extra stays free without a flag); `data_wont_fit`; `cant_resize` (fit can't change this layout: `reason` and `why` say, from `fit_refused`'s; since 2026-12-28 also any smaller disk for SteamOS and KDE Linux, `reason` `other`, as load takes no `--fit` for them).  Since RT10n a shrink over 50 % is `smaller`, with `fit_pct` 51 to 99; since its review fixes a shrink past 99 % whose data fits is `smaller` too, with `fit_pct` null and `fill` true (the data decides).  `beyond_limit` (the data fits, the shrink is past what `--fit` takes) is no longer written; a client still reads it from an older bko-holt |
| `fill` | true for a smaller disk only `--fit SRC=fill` takes (past 99 %, the data fitting; `fit_pct` null), else false |
| `fit_pct` | the smallest whole percentage `--fit-largest` (or `--fit SRC=PCT`) that makes the fit succeed, for a smaller disk; for a bigger one, the percentage that would use the whole extra; null where none does |
| `change_pct` | how much the largest partition changes, as a percentage of its size (one decimal): the figure the screens show ("/ by 4.3 %") and compare with 10 % |
| `partition`, `mount` | the largest partition and what's mounted on it (or on the file system inside it): the shortest mount point, a second view of a directory (`alias_of`) only where there is no other |
| `old_bytes`, `new_bytes` | its size now and with `fit_pct` |
| `used_bytes` | the space used at the backup, from the dump (null where the dump has none, and, since 2026-12-24, where another mount hid each of its own: the size there is the other's) |
| `margin_bytes` | the room fit wants beside the data (today max(1 GiB, 5 % of the space used): `SPARE_BYTES`, `SPARE_PCT`) |
| `needed_bytes` | the least size fit lets the file system shrink to, in fit's own terms: fit passes a shrink when its `free` (the statvfs size of a mount that none hid less used, else the superblock's free blocks) is at least the shrink plus the margin, and the shrink is taken from the file system's own size, so this is that size less `free`, plus `margin_bytes`.  statvfs's size leaves out the file system's metadata, so it comes out a little above `used_bytes` + `margin_bytes`; it is the figure that decides |
| `most_bytes` | the most the file system could get on this disk: the disk less the other partitions as they are, rounded down to fit's MiB, less what its container takes (LUKS header, LVM metadata) |
| `data_fits` | fit's own data test (the `data_fits` fit::one calls) on the shrink this disk needs, whatever the percentage: so `smaller` with `fill` has it true and `data_wont_fit` false.  A btrfs with `live_bytes` in its `space` (2026-12-26) has it false only where `live_sure_bytes`, with nothing compressing, is over `most_bytes`; its snapshots are not in `used_bytes`, and with `needed_bytes` over `most_bytes` it may not fit: the plan says (bko-rescue's screen says that it may not).  Null when fit has no usage (`reason` `no_usage`).  A unit test holds it equal to `needed_bytes <= most_bytes` over the corpus, whose dumps have no such figures |
| `reason` | for `cant_resize` and `data_wont_fit`, `fit_refused`'s reason code (or `data`), else null |
| `grow` | for a bigger disk, `{"possible", "to_bytes", "why", "mount_stays", "unused_bytes"}`: `possible` true and `to_bytes` the largest partition's size with `--fit SRC=fill` (J16), or `possible` false and `why`, fit's sentence (ZFS, another family, SteamOS and KDE Linux, a partition at an MBR entry's limit, no room past a whole MiB).  Null for any other disk (built RT10n).  `mount_stays` (since its review fixes): fit's sentence where what is mounted on the largest keeps its size and only the partition grows (an LVM physical volume: the new extents stay free in the volume group; a thin pool, which takes them; a filesystem that didn't fill its partition, or already is the most its mkfs makes), else null; so a screen names the partition, not `mount`, as what grows.  `unused_bytes`: what fill still leaves unused past the last partition (an MBR entry's reach), 0 where the largest takes the whole disk |
| `why` | a sentence, bko-holt's, for `cant_resize`, `data_wont_fit` (and an older bko-holt's `beyond_limit`) |

- Worked out by calling `fit::one` (private today: made `pub(crate)`)
  for the single pair at increasing percentages, 1 to `FIT_PCT_MAX` (99,
  since RT10n: `fit::one_by` with `By::Pct`), not `fit::fit`, which clones the whole dump per call.  It
  is a pure function of the dump and a size, so the figures are fit's own
  and the plan that follows agrees.  `most_bytes` and `margin_bytes` need
  fit to return figures it computes and drops today (`DataFit` has `used`,
  `free`, `need`, `shrink`).
- Without the flag, a smaller target is still the problem
  `target_too_small` once mapped; the verdict says before mapping whether
  a second plan with `fit_pct` would pass.
- The margin (rescue-screens' open question 15 proposes 10 % plus 2 GiB):
  whichever rule is chosen is fit's, so the stick shows bko-holt's verdict
  and never its own sums.  Changing it changes text-mode plans, so it
  waits until after OtterGrind1 (J5).
- Mount sizes on the BSDs, illumos and Haiku, and ZFS's pool figures, are
  in the dump since RT10m.  The verdicts take `used_bytes` from them (a
  pool's `allocated` for its one device; a disklabel's mounts added up).
  The verdict itself stays `cant_resize` (`other_family` on the other
  systems, a pool there included; `member` for a pool on Linux) for a
  smaller disk, as fit refuses, and `bigger` (kept) for a bigger one:
  fit doesn't change those tables or pools (open question 35).  The
  screens don't show that `used_bytes` yet (open question 36).
- Per disk and grow-to-fill are new flags (J16): `--fit SRC=PCT` fits one
  disk only, so a shrink on one disk no longer grows another's largest
  partition; `--fit SRC=fill` grows the largest to fill the disk, no upper
  limit; `--fit` takes 1 to 99, data deciding.  `--fit-largest PCT` keeps
  its meaning and its 1-50 range.
- RT10n must extend `fit::wrote` with them.  It searches 1 to `FIT_MAX`
  today, and it backs `fitted_already`, the guard that stops a later run
  writing over a fitted table without `--erase`: a table written at 51 to
  99 %, with `fill` or with one disk's own percentage would otherwise not
  be recognised.  `wrote` learns the per-disk percentage, `fill`, and 1 to
  99, and the partition record (`table_record_text`) names the flag that
  wrote it, so a resume passes the same one.
- Built (RT10n, ef6b1f6d: "What RT10n built").

### Fill that grows one LV too (open question 37's later step)

Phase A text, written 2026-12-09 (B5): the approved answer made concrete.
Approved 2026-12-10 by the user, with every open point as recommended
(37a to 37g, at the end).  Phase B built 2026-12-10: see "What fill-lv
built" after the open points; the farm proof is the user's, below.

- **The flag.**  `--fit SRC=fill` keeps its meaning: the largest partition
  grows, an LVM physical volume's new extents stay free (or go to its
  thin pool), and `grow.mount_stays` says so.  The new spelling is
  `--fit SRC=fill-lv`: the same partition geometry, and the new extents
  go to one logical volume, whose filesystem grows with it.  In fit,
  `By::FillLv`: `pct()` none, `flag()` `--fit vda=fill-lv`, `to_json()`
  `"fill-lv"` (the plan's `fit[].pct`), and the partition record's last
  line `fit --fit vda=fill-lv` (`records`), so `recorded_fit` hands a
  resume the same flag.  mod.rs's parser takes `fill-lv` beside `fill`
  (no `%`, once per SRC, the usual message gains "or SRC=fill-lv").
  `fill-lv` only grows: on a smaller disk, or where the largest
  partition holds no LVM (on it, or inside LUKS on it), the plan refuses
  it (`fit_refused`, "--fit
  vda=fill-lv: vda3 holds ext4, not LVM: --fit vda=fill grows it"), so
  the flag never means two things.  `--fit-largest` never grows an LV.
- **Telling fill from fill-lv on a resume.**  Their tables are the same,
  so `fit::wrote` still tries 1 to 99 and `fill` only, and gives `fill`
  for either; `fitted_already` keeps preferring the record's flag.  Two
  new guards, since the table can't tell them apart:
  - the record: where this session's record names `fill-lv` and the run
    gives another flag for that disk (or the record names another flag
    and the run gives `fill-lv`), the plan gives `fitted_other_pct`
    with `flag` the recorded one, the text adding "which also grew
    vg/root" (or "which left vg/root its size");
  - status, for a record lost to a reboot (it lives in `RUN_DIR`): for
    the one LV `fill-lv` grows on that disk, assemble's row compares the
    LV's size on the target with the plan's.  After a reboot status runs
    before `open`, so no LV is active and there is no node to read: the
    size comes from the PV's LVM metadata, without activating anything
    (`lvs --devicesfile '' --devices PV -o lv_size --units b`, the LV's
    extents times the group's extent size).  Where the PV is inside LUKS,
    status can't read it before `open` unlocks it; then the check moves
    to `--only open`'s gate, after the unlock and before the group is
    activated, and open refuses with the same text (Go on then offers
    only Start again).  A size it can't read either way is unknown, never
    a mismatch and never a match: the row says so and assemble isn't
    done.  A
    mismatch is "differs: vg/root is 950 GB there, this plan makes it
    450 GB (--fit vda=fill-lv made it)", assemble isn't done, and plan
    gives the same `fitted_other_pct`.  Only that LV, and only where the
    run fits the disk with `fill` or `fill-lv`: the usual runs read
    nothing new.
- **Which LV.**  The volume group on the largest partition, on one
  physical volume (several are `multi_device` already, for any fit): the
  PV on the partition itself, or inside LUKS on it (partition, LUKS, PV:
  the encrypted Mint, Pop!_OS, Kali and Fedora installs this question
  was asked for), the partition's LUKS header kept where it is as
  `resize_inside` keeps it today for `fill` (a kept LUKS2 header's
  `dynamic` segment rule included), so the opened device and then the
  PV gain what the partition gained.  The screen names it "LVM's vg/root
  inside LUKS on sda3".  In
  it, the LV whose filesystem is mounted at `/` (on the LV, or on LUKS on
  the LV); where none is, the largest LV by extents, by `largest_lv`'s
  rule (a pool's `_tmeta` and `_pmspare` left out, a tie refused).  Then:
  - a thin LV (`/` on a thin volume: Qubes, Fedora's thin installs): not
    grown, its size is virtual; `fill-lv` is refused ("/ is on thin LV
    qubes_dom0/root; the new room goes to its pool with --fit
    vda=fill"), and `fill` grows the pool as today;
  - a linear LV (every segment `striped`, one stripe): grows;
  - RAID or mirror, striped over more than one stripe, cache, writecache,
    VDO, integrity, a classic snapshot or the origin of one: refused
    ("version 1 grows a linear LV"), `fill` still offered;
  - LUKS on the LV: grows; the header stays where it is (as
    `resize_inside` does for a partition, a kept LUKS2 header's `dynamic`
    segment rule included), the opened device gains what the LV gained,
    the filesystem inside with it;
  - swap, a raw volume (`raw_volume`), a filesystem fit doesn't resize:
    refused, no fall back to the next largest.
  No other LV changes.  Where the group also has a thin pool and `/` is
  linear, `/`'s LV takes the new extents and the pool keeps its size.
- **Where the extents go.**  The PV's new extents, `old pe_count` to
  `new pe_count - 1`, all go to the chosen LV and only they: its last
  segment (by `start_extent`) is lengthened when it ends at the PV's old
  last extent, else a segment is added (`start_extent` the LV's extents,
  `extent_count` the gain, `striped`, one stripe, `[pv, old pe_count]`).
  The extents the group had free at the backup stay free where they
  were, and nothing moves, so no compaction: the mirror of the shrink's
  largest-LV path in `resize_vg` without `rewrite_lvs`' renumbering.  The
  tail both share (the LV's `size_bytes`, its dm device's `size_bytes`
  and `size`, LUKS, then `resize_fs`) becomes one helper.  vgcfgrestore
  makes the group from the fitted metadata as it does for a shrink;
  commands.rs needs nothing new (lvcreate is only for thin pools, which
  `fill-lv` leaves alone).
- **The filesystem.**  Load makes it anew (mkfs) at the plan's size.  One
  that filled its LV at the backup (its size the LV's, or one whose mkfs
  fills its device: btrfs on one device, f2fs, JFS, NILFS2) takes the
  whole new LV: ext2/3/4 by `ext_resized`'s groups, XFS by its blocks
  (the last allocation group rule).  One that didn't fill its LV keeps its
  size (`resize_fs`'s rule, restore fidelity), so growing the LV would
  only add room inside it: `fill-lv` is refused for it ("the ext4 on
  vg/root was 40 GB in a 50 GB LV at the backup, so it keeps its size")
  and the screen doesn't offer it.  The same for one that already is the
  most its mkfs makes.  Nothing shrinks, so no data check.
- **What the plan says.**  `sizes[].grow` gains `lv`: null where `fill`
  already grows what is mounted (`mount_stays` null), where the largest
  partition holds no LVM, or where `grow.possible` is false; else
  `{"possible", "name", "mount", "old_bytes", "to_bytes", "why"}`, fit's
  own outcome of `fill-lv` for the pair: `name` `vg/root`, `mount` its
  filesystem's mount (`/`, or `/home` for the largest), the LV's size now
  and with `fill-lv`, or `possible` false and fit's sentence.  The outer
  fields keep describing `fill`, so an older bko-rescue reads them as
  today.  The plan document's `fit[]` entry gains `lv` (`{"name",
  "mount", "what", "old_bytes", "new_bytes"}`, `what` as the report names
  it: "ext4", "xfs on LUKS"), null for any other flag, with the note
  "vg/root grows by 500 GB (all 119209 new extents), and its ext4 with
  it" in place of "which stay free in it"; the report's line "  vg/root
  (ext4) grows by 500 GB: 450 GB -> 950 GB".  `plan_sha256` covers it
  without a new field: the vgcfgrestore metadata and the mkfs size
  differ, and both are hashed.  `features` gains `fit_fill_lv` (the api
  document's and the image marker's `holt_features`), and bko-rescue
  offers the third row only where it is there.
- **Tests (phase B).**  fit: `fill_lv_grows_the_roots_lv_and_its_fs`
  (ext4 and XFS root LVs, a swap LV beside, the last segment lengthened
  and the added-segment case, the free extents of the backup kept where
  they were, the dm device's and the filesystem's new sizes),
  `fill_lv_takes_the_largest_without_root` (/home), LUKS on the LV,
  LVM inside LUKS on the partition (partition, LUKS, PV: the header
  kept, the opened device, the PV and the root LV grown),
  linear root beside a thin pool (the pool keeps its size), and the
  refusals: thin root, raid1, a snapshot's origin, swap largest, a tie,
  a filesystem that didn't fill its LV, no LVM, a smaller disk, two PVs.
  `wrote` on a `fill-lv` table (gives `fill`), the record guard and the
  status size check (target.rs, status.rs with a fake `lvs` reply from
  an inactive group; a PV inside a closed LUKS: unknown in status, the
  check in open's gate).  mod.rs
  `fit_per_disk_arguments` (`vda=fill-lv`; `vda=fill-lv%` and twice
  refused).  jsonout: `grow.lv`, `fit[].lv`, `fit_fill_lv`, and
  `plan_sha256` differing between `fill` and `fill-lv`.  bko-rescue: see
  rescue-screens.md's "A much bigger disk: grow an LV too".  HoltTest1:
  ht1.sh's `HT_FIT=fill-lv` with `HT_VARIANT=bigger` (a guest whose root
  is a linear LV: rocky10-lvm first; the guest list is the user's call),
  judged with
  `judge.py --fit` and the fsmeta comparison CLAUDE.md asks of a change to
  restore output: every file's metadata as the source's, only the grown
  LV's and its filesystem's sizes differ; then the same guest with
  `HT_FIT=fill` to show `fill` unchanged.  The farm runs are the user's.

Open points (answered: approved 2026-12-10 by the user, each as
recommended):

- **37a** The spelling.  *Recommended:* `fill-lv`.  Or `fill+lv`, or a
  separate `--fit-lv SRC`.
- **37b** No `/` in the group.  *Recommended:* the largest LV, named on
  the screen by its mount (`/home`), as approved.  Or offer it only for
  `/`.
- **37c** Thin root.  *Recommended:* refused (the pool takes the room
  with `fill`, as today).  Or grow the pool and the thin LV's virtual
  size with it (lvcreate -V at the new size: a commands.rs change).
- **37d** A filesystem that didn't fill its LV.  *Recommended:* refused,
  fidelity keeping its size.  Or grow the LV only (the room inside it).
- **37e** The little bigger offer (10 % or less).  *Recommended:* stays
  partition-only, as built; the much bigger screen alone has the third
  row.  Or the offer grows the LV where `grow.lv.possible`.
- **37f** The status size check after a reboot.  *Recommended:* as above
  (one LV, only with `fill`/`fill-lv`).  Or the record guard alone,
  accepting that a resume after a reboot with the other flag isn't
  caught.
- **37g** Estimate.  About 1.5 d (fit and the guards 0.75 d, bko-rescue
  0.5 d, docs and ht1.sh 0.25 d), plus the user's farm runs.

### What fill-lv built

Built 2026-12-10 (phase B, as the text above, 37a to 37g as
recommended).  `--fit SRC=fill` keeps its meaning and its plans: no
golden plan changed.

- **fit.rs:** `By::FillLv` (`grows_lv()`), `DiskFit.lv` (`LvFit`: name,
  mount, what, old and new bytes), `resize_vg`'s grow branch handing the
  new extents to `grow_lv` (last segment lengthened, else one added),
  `pick_lv` (/ by its mount, else the largest visible LV or pool data;
  thin, pool data, a snapshot's origin, raid and striped refused),
  `resize_luks` split out of `resize_inside`, `resize_lv_dev` the tail
  `rewrite_lvs` and `grow_lv` share (its LUKS arm only under fill-lv;
  fill, `--fit-largest` and a PCT that would shrink an LV holding LUKS
  are refused as before by the largest LV's content check, review of
  2026-12-10, `luks_on_a_shrinking_lv_is_refused_as_before`), the refusals (smaller disk, no
  LVM, a filesystem that didn't fill its LV, swap, a tie, two PVs, a
  raw LV), `fill_lv_at` for the guards, and `sizes[].grow.lv`
  (`GrowLv`, with one field more than the text above: `luks`, true
  where the PV is inside LUKS on the partition, for the screen's
  "inside LUKS on sda3").  The report's line "vg/root (ext4) grows by
  ...".
- **Guards:** target.rs's record guard (`fitted_other_pct`, "which also
  grew vg/root" / "which left vg/root its size"), `LvSize`, `lv_size_on`
  (`lvs --devicesfile "" --devices NODE ... -o lv_size VG/LV`) and
  `lv_sizes`, used by `fitted_already` (no record) and status.rs's
  assemble row ("differs: ...", or "can't be read", a PV in closed LUKS
  "can't be read until open unlocks its LUKS (open checks it then)");
  open.rs's `open_lv_size`, a gate step before `vgchange` for a VG that
  fill or fill-lv fitted, refusing a size the plan didn't make.
- **mod.rs** parser and usage, **jsonout.rs** `fit[].lv`, `fit_fill_lv`
  in `FEATURES` (and the stick marker's `holt_features`, stick.rs and
  its fixtures), the README and layload.md.
- **Tests (holt):** fit's `fill_lv_grows_the_roots_lv_and_its_fs`,
  `fill_lv_takes_the_largest_without_root`, `fill_lv_grows_luks_on_the_lv`,
  `fill_lv_grows_lvm_inside_luks_on_the_partition`,
  `fill_lv_leaves_a_thin_pool_beside_a_linear_root`, `fill_lv_refusals`;
  mod.rs `fit_per_disk_arguments`; status.rs
  `fill_and_fill_lv_are_told_apart`,
  `fill_lv_inside_closed_luks_waits_for_open`; jsonout's
  `fill_lv_in_the_plan` (`fit[].lv`, `grow.lv`, `fit_fill_lv`,
  `plan_sha256` differing, open's gate before vgchange for both flags);
  layout.rs `sample::fittable_lvm`.  Run 2026-12-10 through holt-warm:
  1531 passed, 0 failed, 6 ignored (the filtered fill set again after
  `grow.lv.luks`: 13 passed).
- **bko-rescue:** rescue-screens.md's "A much bigger disk: grow an LV
  too", built.
- **HoltTest1:** ht1.sh takes `HT_FIT=fill-lv` (with `HT_VARIANT=bigger`,
  directory `GUEST-bigger-fill-lv`, judged with `judge.py --fit BYTES
  --fit-lv`); judge.py's `--fit-lv` (`fit_lv_grow`: the LV's segments,
  size, dm device, LUKS and filesystem expected grown; what load refuses
  a problem), judge-test.py's `test_fill_lv_*` (4, pass).

**The farm proof (the user's to run; not run).**  On one host picked
for the guest, from a copy of this commit (branch-style: rsync, not
sync-hosts), with bko-holt built from this commit (holt-bin's promoted
one lacks `fill-lv`):

```sh
# On the Mac, at this commit:
H=$(testvm/pick-host --reserve 4 4 --guest rocky10-lvm)
rsync -a --delete --exclude target ./ m@$H:~/backotter-work/filllv-wt/
ssh m@$H 'cd ~/backotter-work/filllv-wt/holt && cargo build --release'
# On $H, as m, two runs, one after the other:
cd ~/backotter-work/filllv-wt
WEAR_TAG=holt:filllv1:rocky10-lvm testvm/compare/cmp-run.sh --reserve 4 4 \
  sudo env HT_VARIANT=bigger HT_FIT=fill-lv \
  HT_HOLT=$HOME/backotter-work/filllv-wt/holt/target/release/bko-holt \
  testvm/holttest1d/ht1.sh rocky10-lvm filllv1
WEAR_TAG=holt:filllv1:rocky10-lvm-fill testvm/compare/cmp-run.sh --reserve 4 4 \
  sudo env HT_VARIANT=bigger HT_FIT=fill \
  HT_HOLT=$HOME/backotter-work/filllv-wt/holt/target/release/bko-holt \
  testvm/holttest1d/ht1.sh rocky10-lvm filllv1
```

Each must end `RESULT: PASS` in
`/bkoscratch/holttest1d/filllv1/rocky10-lvm/report.txt` (fill-lv's in
`rocky10-lvm-bigger-fill-lv`, fill's in `rocky10-lvm-bigger-fill`): the
dump judged by `judge.py --fit 1073741824 --fit-lv` (fill-lv: /'s LV
`rl/root`, its dm device and its XFS 1 GiB bigger, nothing else but
the PV's) or `--fit 1073741824` (fill: the PV's extents free, no LV
changed), and verify's fsmeta comparison with no difference (every
file's metadata as the source's: restore output unchanged but for the
grown LV's and filesystem's sizes).  Then the RAM disk's copy is gone
(a pass) and `~/backotter-work/filllv-wt` can be removed.  Other guests
whose root is a linear LV (Fedora's, Mint's, Kali's) are the user's
choice.

## Stopping, resuming, the copy marks and the erase gate

### Stop (J7)

- Under `--json`, load installs a SIGTERM handler (`signal(2)` through
  FFI, setting an atomic flag; *Check* SIGTERM's number on every platform
  against rescue's FFI header test, Haiku's especially).  Text mode keeps
  the default action.  Since open question 6 the same handler takes
  SIGHUP and SIGINT (`sys::catch_stop_signals`; 1, 2 and 15 on every
  target, Haiku's too), and the first one taken is named in `stopping`,
  in load.log's `STOPPED: on request (SIG...)` and on standard error.
  Each child gets SIGINT and SIGHUP back at their defaults before its
  exec (one ignored by `nohup` or a script's background job would be
  inherited; a caught one goes back by itself).  A SIGHUP ignored when
  load starts (`nohup bko-holt load --json --commit ... &`, then a
  logout) stays ignored, for load and its children: the user ran nohup
  so that a hangup wouldn't stop it.  Load sends its SIGINT
  to the archiver's process group, never its own, so it never takes its
  own stop for a second one.
- Under `--json` each command runs in a process group of its own
  (`CommandExt::process_group(0)`, so its pgid is its pid).  Text mode
  keeps them in load's, so a terminal's Ctrl-C still reaches them.  The
  dry run's archiver (open question 5) is the exception: always the bare
  archiver, never an `sh -c`, it runs in load's group, so bko-rescue's
  SIGKILL to load's group (quitting a dry run) ends it too, and the
  stop's SIGINT goes to its pid.
- `Cmd` gains an `archiver` tag, set by the builders on each command that
  runs the archiver: the restore itself, the msdosfs wrapper, and each
  shared snapshot's `sh -c` script.
- The flag is checked before each command.  While a command tagged
  `archiver` runs, load sends SIGINT to its process group (`kill(-pgid)`),
  which reaches rustic-bko inside an `sh -c` too; rustic-bko then ends
  within seconds (*Check* at RT10g that it exits non-zero and leaves
  nothing half-written it wouldn't redo, and that the wrapper scripts
  pass its status on).  Other commands are left to finish (an
  interrupted mkfs or sfdisk helps nobody).
- Then `stopping`, the stage's `failed` is not written, and `end` with
  `stopped: true`, exit 5.  No later stage runs, `close` included: the
  tree stays as it was, for the Resume offer or the shell.  The restore
  mark isn't written, so the copy counts as not done (J10).
- **How bko-rescue stops it:** SIGTERM to load's pid as the lock names it
  (pid and start time, against a reused pid), never to a process group
  and never `systemctl stop`.  The transient unit is started with `-p
  KillMode=mixed` (a stop or a shutdown sends SIGTERM to load alone, and
  SIGKILL to the rest only after the timeout) and `-p
  TimeoutStopSec=300` (*Check* at RT10g against a large restore's
  SIGINT-to-exit time), `-p LimitCORE=0`, and the environment by
  `--setenv`.  The default `KillMode=control-group` would SIGTERM mkfs
  and the archiver directly on a shutdown.  Elsewhere `setsid` gives the
  same: no one signals load's children but load.

### One load at a time (J8)

A writing run takes `RUN_DIR/load.lock` (`O_EXCL`, its pid
and start time inside, removed at `end`; a lock whose pid is gone, or
alive with another start time, is taken over).  On Haiku, where no start
time tells a reused pid and `RUN_DIR` outlives a restart, the lock also
carries `"boot"`, the boot's identity (`/.bko-holt-boot-id`, RT14): one of
another boot is taken over whatever its pid.  One with no `"boot"` (an
older bko-holt's, or written where the identity couldn't be had) is taken
over there when it names the run's own pid (Haiku's team ids repeat from
boot to boot) or is older than the boot by the clock (the older bko-holt's
own test).  A second writing run
writes `start`, `failed` with `lock_held` and the holder's pid, and `end`.
A restarted bko-rescue knows a load is still running, and which events file
to follow, from its own `/run/bko-rescue/run.json` (load's pid and that
path), not from the lock: load takes the lock only once it has read the
layout.  Plan and status don't take it.  A text-mode
`--commit` run takes it as well since 2026-12-28 (J8 had it only refuse
while a live one was held): two of them started from two terminals on one
target wiped and wrote into each other, and both could end with "close
done".  The second is refused (exit 1, "another bko-holt load is running:
pid N") before anything is written.

### The copy marks (J10)

- When `restore` starts, load removes `RUN_DIR/restore.done` and writes
  `RUN_DIR/restore.started` (beside `boot.done`), naming the layout (host
  and dump time), the targets and the snapshot (its ID, below; the other
  marks with "the copy marks' text" name none).  A `partition` stage
  that runs removes
  both before its first command (the disks are new again), and under
  `--json` `boot.done` too; a `format` stage that ended removes
  `restore.started`, `boot.started` and `boot.done` (what the copy was in
  is new).
  `RUN_DIR/copied/DISK` for each target (DISK as in layload.md, "The
  marks") is written and removed with it, and names the
  snapshot on that disk, and as the copy ends that it is `whole`:
  `restore.started` is the session's only one, and a run onto another disk
  removes or replaces it (QA 3).
  The marks are written in text mode as well
  (in RAM), so a JSON run after a text run sees the truth.
- `restore.done`, with the same text, is written where `boot.done` is:
  after the stage's last command (the shared snapshots' read-only flags,
  `thin_restore`'s raw volumes and LV snapshots, the atimes' capture all
  come after the archiver) and after the stage's read-back.  Neither is
  ever written into the restored tree (Principle 3).
- Under `--json`, status's restore row is done only with `restore.done`
  (see `bko-holt-status`), and `--through`'s skip reads that row, so a
  stopped, failed or half-done copy always runs again.  A reboot forgets
  both marks, so after one the copy always runs again: the safe answer.
- Text mode's row and skip read the tree, as before, except that while
  `restore.started` is this layout's on these targets and `restore.done`
  isn't there, or a target's `copied/DISK` doesn't say `whole` (QA 3), the
  row is partly and `--through` runs the stage again (a
  restore stage that failed after the copy left the tree's files: audit
  meta-3, VM M2-T2).  The stage's own read-back reads the tree alone.
  In both modes, with `--repo`, the row is done only with the thin snapshots
  the stage makes (layload.md, "`assemble`").
- A copy is gone on with, and is done, only for the snapshot it is of, in
  both modes: the archiver deletes nothing, so another's over it would
  leave both backups' files there.  With `--repo` and another
  `--snapshot` than the marks', on any of the same targets, status has no
  Go on and a run that would copy there is `other_snapshot`, exit 4,
  nothing written, `--only restore` too.  A run whose plan has format
  make the disks anew first may still find it done: an md array made again
  gives back what it held.  So it asks again before the copy: exit 4, the
  tree mounted, nothing copied.  It is another snapshot with another path,
  or with two IDs neither of which is the start of the other; one reached
  through a copy of the repository has another ID, so it is another.
  Without `--repo`, or with marks that name none (an older bko-holt's), the
  layout and the targets alone decide.  After a reboot nothing says which
  it was: bko-rescue's Resume says so (rescue-screens.md, "7. Resume
  offer").
- `latest`, or another word (`latest~1`), is the ID the archiver gives for
  it (`load/snapid.rs`; `snapshots --json WORD`, once a run): the marks name
  that ID as the copy begins, and a later run compares the ID its own word
  has by then, so a `latest` that is a newer backup by now is another
  snapshot.  A run with an ID never asks, nor one that copies nothing.
  The question costs the copy nothing: it is asked only where the archiver
  has the password from what can be read again (a regular file, by
  `--password-file` or its own `*_PASSWORD_FILE`; its own `*_PASSWORD` or
  `*_PASSWORD_COMMAND`), so never where it would ask for it on the terminal,
  or has it from a pipe, nor with restic-bko's `sftp:`, whose ssh might ask;
  and it is given up after 20 s.
  Nor is it asked in a run without `--commit` with an address that has
  `REDACTED` for its password: report-bug's plan and status of a recorded run
  have that.
  Where it isn't asked, or doesn't say (it fails, an older one, an answer
  load can't read), the restore runs all the same: the mark names the word
  (an ID it named already stays), a word and an ID count as one snapshot, as
  the same word twice does, and two words that differ as two.  The run says
  so: a WARNING as the copy begins, and the note `snapshot_unchecked` in a
  run that goes on with such a copy.
- A copy that ended before it wrote anything (the archiver knows no such ID,
  or can't open the repository) is no snapshot's: `restore.started` then
  names the one it named before the stage, or none, and another snapshot
  goes on.  Load compares what lstat says of every path in the tree before
  the archiver's command and after it (`load/treestate.rs`; only where the
  mark would change, so on a first copy into file systems just made); where
  it can't read one, the mark stays.

### Never over the old system (J19)

Under `--json`, as plan problems: in the plan, and in every writing run,
with `--commit` or without (so the plan and a dry run show what the real
run would refuse).  The erase gate holds in text mode too, since audit
mut-1, for a run that would wipe (below):

- **The erase gate:** every target that isn't blank must be named in
  `--erase`, or have this session's partition record
  (`target::load_wrote`).  `TargetDisk::is_ours` is no exception: the
  source machine's own disk carries the layout's identifiers too.  A
  target that fails is `erase_required`, exit 4, nothing written.  So a
  same-machine restore always wipes the old disk, as layload.md's
  "Safety" rule 2 means, and the old filesystems' files never mix with the
  restored ones.
- **No remaking under a restore:** once `restore.started` is there for a
  target, a run that would run `assemble`'s creating commands or `format`
  on it without this same run's `partition` stage wiping it first
  (`--only assemble`, `--only format`, or `--through` after `--only
  close` left the containers closed: with this session's record,
  `--through` skips `partition` even with `--erase`) is
  `remake_after_restore`.  The ways on are `--only open` and
  `--only mount`, or Start again (`--only partition` with `--erase`, then
  `--through`), which wipes first.
- **Nor over what isn't load's own, in text mode too** (QA 3), whose users
  run single stages and make things by hand: a run in which `assemble` or
  `format` would make anew what a restore may be in, on a target that
  `--erase` doesn't name, has the same code, and one in which `partition`
  would wipe it is `erase_required`, record or not.  Load tells by the
  contents (layload.md, "The marks").  Without this, `--through mount` after
  `--only close` made the containers and pools a finished restore was in
  anew, and one over file systems made by hand formatted them.  An md array
  made again holds what it held, so where `assemble` makes arrays alone it
  runs, and the question is asked again if `format`'s turn does come: exit
  4, the arrays open, nothing formatted.
- **Nor under a kept LUKS2 header, restore begun or not**
  (`load/keptwipe.rs`; layload.md, "Stages check the disks").  `assemble` clears such a
  container before its header goes back, so a run or plan in which it would
  run has the same code, `stage` `assemble`, in text mode too, on each
  target with one, unless the target is blank; or is named with `--erase`
  and `partition` runs in the same run; or this session's `partition` wiped
  it, nothing has gone on to `mount` since (`RUN_DIR/emptied`), and none of
  these containers is open.  So it also comes where `restore.started` isn't
  there: a tree mounted and filled by hand, a disk this session has no
  record of wiping (an earlier boot's restore), an `assemble` that failed
  with a container still open.  A target that already has `erase_required`
  or `remake_after_restore` isn't given it twice.  The ways on are the same
  two.  bko-stick-restore and bs1-restore take the second: refused for this
  alone, they plan `--only partition` (no `--commit`), and after their own
  confirmation to erase the disk run it, then `--through restore`.
  bko-stick-restore does the same for `other_snapshot`, which it reads from
  its JSON plan, not from the words.
  bs1-restore `--load-wipes`, whose `--json` plan has the restore-begun
  `remake_after_restore` over a restore of this boot, or `other_snapshot`
  over one of another backup's that load began, takes the same way when
  that is its plan's only problem.  Not over files copied by hand
  (`other_snapshot` with no `snapshot`), and without the option it stops at
  every `other_snapshot`, nothing erased.
- The plan shows both ahead (`will_erase`, `writes`, and the problems), so
  Review's ERASED list is bko-holt's.
- Text mode got the erase gate (of `remake_after_restore`'s checks it has
  the contents' and the kept LUKS2 header's, above) after
  audit mut-1 and mut-10 (2026-12-15): without it a `--commit` with no
  `--erase` onto the source's own disk wiped it when the partition stage
  ran (its table changed since the dump, or for another target's sake),
  and `--through close` over it unchanged skipped partition, format and
  restore as done and ended 0 with nothing restored.  In text mode the
  gate refuses only a target the run would make something anew on (the
  plan's `writes`: `partition`, or `assemble`'s or `format`'s creating
  commands).  A reboot forgets the records, and text mode's `--only open`
  takes only `resumable` disks as this session's (not the source's own
  disk, not one with no serial or WWID, which most virtio disks are), so a
  gate on every run refused a legitimate resume (`--only mount`, `restore`,
  `boot`, `close`, an `--only boot` repair) with "give --erase", and
  `--only close` could not end 0 (the VM re-check of mut-1).  Those runs,
  and `--through` over stages status reads as done, wipe nothing and go
  on as before the gate; so does `--through close` over the source's own
  disk unchanged, which restores nothing, as it always did.  The way on
  for a run that would wipe is `--erase` the disk, or `--only open` after
  a reboot onto a `resumable` disk.
- Two residuals of that, closed in text mode (audit mut-1, residuals 1
  and 2).  A run that wipes nothing is still refused on a target with no
  record when this session's records put the same source disk on another
  disk (`target::recorded_elsewhere`: a partition record of this layout
  and source disk in `RUN_DIR/partitioned`, or `restore.started` of this
  layout naming another target for it).  Without `--map` the mapping takes
  the source's own disk by its identity, so a resume of a restore onto
  another disk (`--only restore`) went on over the old system in place,
  writing the backup's older files over it.  The `erase_required` text
  names the disks the records name and says to give `--map SRC=DISK`, or
  `--erase` to restore onto this one instead; its fields gain
  `recorded_on`.  A reboot clears the records, and then the run goes on as
  before.  And a `--through` run that skips partition, assemble, format
  and restore as done already, with no partition record of this session
  on its targets and no `restore.started` of this layout onto them (the
  source's own disk unchanged, with no `--erase`), still ends 0 but
  prints a WARNING on standard error (and in load.log) that nothing was
  restored, because the plan found nothing to do, and that `--erase`
  wipes and restores.  `--json` is unchanged: its gate already refuses
  both, and its restore row is done only with this session's
  `restore.done`, written with `restore.started`, so the warning has no
  `--json` path and no event.
- The same across a reboot, which clears those records (audit
  resume-no-map-in-place).  After a restore onto another disk and a
  rescue reboot, a resume with no `--map` (on disks with a WWID, or a
  serial and a model) lands on the source's own disk by its identity, and
  nothing on record tells it from a legitimate in-place resume of the own
  disks.  What does: the partition and format stages give a restore's disk
  the source's identifiers, so another attached disk carries them.  A run
  that wipes nothing is still refused on a target with no record when no
  `--map` names its source disk and another attached disk, not a target,
  not a bystander, and known to be another disk than the source's own
  (`target::other_disk`: its WWID or serial differs), carries that source
  disk's identifiers (its table's, or only the layout's UUIDs, one of them
  that disk's; `target::carried_elsewhere`).  The `erase_required` text
  names those disks and says to give `--map SRC=DISK` to go on with the
  restore there, or `--map SRC=OWN` to mean the source's own disk in place;
  its fields gain `carried_on`.  An in-place resume with no such disk
  attached goes on as before; with a spare earlier restore (or a clone)
  still attached it takes that `--map SRC=OWN`.  `--json` is unchanged.

### Resume after a reboot: the `open` stage (J14)

`--only assemble --commit` runs assemble's commands as for new disks: on
disks the first run made, that's a new `luksFormat`, `mdadm --create`,
`pvcreate`, `zpool create`, losing what the first run restored.  After a
reboot nothing is open, so assemble's row is not done and `--through`
would do the same.  J19's gate refuses both; Resume's "open
what exists" needs a stage that only opens:

- `open`, not in `Stage::WRITING` (so `--through` never runs it), run as
  `--only open --commit`: for each container, array, volume group and
  pool status finds made (by the layout's UUIDs), only opening it:
  `cryptsetup open`, `geli attach`, `bioctl -c C` with the passphrase
  file, `mdadm --assemble`, `vgchange -ay` with `--devices`, `zpool import
  -N -R TARGET`.  Nothing is made, formatted or wiped; a device status
  doesn't find as the layout's is left alone and named.
- Only LUKS has an opening command of its own in assemble today; md
  (`mdadm --create`), the pools (`zpool create`), the VGs, GELI and
  softraid are each made in one step, so `mdadm --assemble`, `zpool
  import`, `vgchange -ay --devices`, `geli attach` and bioctl's opening
  are new builders, each with its read-back.
- Then `--only mount --commit` (mount's commands are mkdir and mount of
  file systems that exist), and `status --json` sees the tree.
- Not after a reboot when a container's only key was a temporary one
  (status's `temporary_keys` with `kept` false and `boot` not done): it
  can't be opened, and Resume offers only Start again.  Nor on a target
  with no record that is the source's own disk (`same_identity`), or
  can't be told from it (no WWID or serial on either side to compare: a
  VM's virtio disk without a serial, a USB bridge that hides it; RT10o's
  review): the old
  system's own disk and load's work can't be told apart (`resume.go_on`
  false).
- Checked at RT10o: softraid's volume has no probe, so its opening reads
  the chunk's metadata magic itself (bioctl would make a new volume on a
  chunk without); GELI's providers by the probe's `geli`; Ubuntu Core's
  kept headers through `luks_keep_header`'s own opening.
- Built at RT10o ("What RT10o built"): `--only open` opens and takes the
  disks as this session's (their partition records, and the `opened`
  mark), so the stages after it run as within the first session.

## The dump's new facts (J15)

### `keyboard`

The shape rescue-screens' item 6 draws (`console`, `boot_prompt`, `xkb`,
`desktop`, `at_setup`, `canonical`, `notes`), as a new top-level section,
with every field nullable.  Read by `dump` from the files that item
lists, per platform, only files that are there, nothing run but
`svcprop` on illumos (*Check*; settled at RT10l: it works on omnios60).
`desktop` reads users' layouts only with
`--keyboard-desktop` (open question 3: new paths under `/home`), and never
writes a user name.  `at_setup` is the backup tool's to fill, not
dump's.  Haiku's binary `Key_map`: null in version 1.  Built at RT10l
(`src/keyboard.rs`), with `boot_prompt.xkb` added: the prompt's layout
in XKB's names, so bko-rescue needn't map `native` itself ("What RT10l
built").  Since the review of RT10l each Linux container is placed:
`where` `system` for one the running system opens after switch-root, and
no layout when two prompts take different ones (open question 34; "What
the review of RT10l changed").  Since open question 34 `prompts`, beside
`boot_prompt`, says which prompt asks for which container's passphrase,
in which layout ("What open question 34 built").

### `time`

Rescue-screens' item 7 (`zone`, `zone_from`, `zone_file`, `posix_rule`,
`utc_offset_seconds`, `abbreviation`, `measured_at`, `rtc`, `rtc_from`).
`posix_rule` is the TZif file's footer, which bko-holt reads itself (no
zoneinfo needed on the stick); `content-match` compares a copied
`/etc/localtime` with the zoneinfo tree, `zone1970.tab` names first.
`storage.sys_tz_minuteswest` stays as it is, for FAT.  Built at RT10l
(`src/tz.rs`), with `rtc_from` `default` where no file says and the
system's own default is UTC ("What RT10l built").

### Mount sizes everywhere

`size_bytes`, `used_bytes`, `available_bytes` for each mount on the BSDs
(`statfs`), illumos (`statvfs`) and Haiku (`df`, *Check* its output), as
Linux has them, and each imported pool's `size`, `allocated`, `free` in
`storage.zfs.tools.imported_pools` (`zpool list -Hp`).  Reading only.
Built at RT10m: the BSDs and illumos through `df -Pk`, Haiku through
`df MOUNT`'s exact block counts (*Check* settled on haiku6), the pools'
from the `zpool get -p` dump already runs ("What RT10m built").

### `raw_volume.activated` (2026-12-02)

`true` in a `storage.dm_devices[].raw_volume` whose LV wasn't active until
dump activated it (read-only, let go at the end); absent otherwise.  Since
2026-12-22 also where another dump did and this one leaves the LV as it
is: that one still runs, or left it active and it can't be let go (it is
open or read-write, not both, or `lvchange -an` failed; qubes.md, "A dump
that is ended early").  Whoever
makes the backup activates it then too, to copy its bytes to
`raw_volume.image`.  load doesn't read it.

### A virtio disk's `serial` (open question 43, built 2026-12-09)

A whole disk's `serial` is its driver's (`device/serial`: SCSI, SATA,
NVMe), else udev's `ID_SERIAL_SHORT`, else the block device's own
`/sys/block/NAME/serial` (virtio-blk, which has neither), trimmed, an
empty one none (blockdev.rs).  Partitions have none.  So a VM's disk
given a serial (QEMU's `serial=`, vm-run's `--disk-serials`, Proxmox's)
has one in the dump, the plan's `disks`/`candidates` and status, and J14
can tell it from the source's own: Go on after a reboot is offered on
it.  Dumps of guests that have serials (aeon, truenas25-mirror) gain them
once.  The partition record and `plan_sha256` name a target by
`device/serial`, else `/sys/block/NAME/serial`, not udev's, and by the
WWID likewise (`target::kernel_identity`; the record since 2026-12-17, the
hash since 2026-12-30).  Redaction is by
key (`serial`), so the new source is pseudonymised as the others are.

### A FAT's geometry (the review of F5, 2026-12-16)

A vfat content's `sectors_per_track` and `heads`: its boot sector's
`BPB_SecPerTrk` (offset 0x18) and `BPB_NumHeads` (0x1A), as written
(0 where the maker wrote none).  On Linux, load gives them to mkfs.fat as
`-g HEADS/SECTORS` on every target, so the restored FAT has the source's
sector count and the source's boot sector, whatever the target reports
(NVMe's 64/32, an eMMC's, a virtio disk's).  A FAT load gives `-a` (its
source's FAT no multiple of a cluster, as PCLinuxOS's dosfstools 3.0.28
makes it) always takes them: with `-a` mkfs.fat 4.2 rounds nothing to
whole tracks (PCLinuxOS's ESP, 16/63 and 585728 sectors, 2026-12-17).
Without `-a`, mkfs.fat rounds the count down to whole tracks of the
geometry, so it takes them where the source's count is whole tracks of
them, as an aligned mkfs.fat makes it; one that isn't keeps its count:
its heads, with the sectors per track load chose before.  A dump without
them (older), or with a zero: as before (`fat_geometry`).
Both are compared by HoltTest's judge, like the other FAT fields.

### A btrfs on seed devices (2026-12-24)

`btrfstune -S 1 A` makes a btrfs a seed; `btrfs device add B` on its mount
then makes a new one, with a UUID of its own, whose devices are both.  While
it is mounted (sysfs lists its devices), its `storage.btrfs` entry has
`seeds`: the `uuid` of the btrfs each is of, and its `device`.  Absent where
there are none, or nothing mounts it.  `devices` stays those with the entry's
own UUID, and the seed keeps its own entry.  A seed's content has `seeding:
true` (its superblock's flag).  A line of `warnings` says that a restore
stops at it, and how to take the seed out; not for a seed on a raw volume
(a thin snapshot), which comes back as it was, from its image.

load doesn't make that again (`load/seeds.rs`; the user's decision).  The
plan refuses it as `only_copy` with `seed_of`, or as `unsupported`,
`btrfs_seed`, where something of the source needs the seed's files on it.
Where no backup has the files of what is built on it either (another mount
hid it, or it is beside an own tree), both say so, and don't say that the
files would go to the added device.  Several btrfs on one seed device are
one `only_copy`, whose `seed_of` names them all.
bko-backup takes a seed for a device of what is built on it.

### A crypttab key file behind a link (2026-12-20)

`key_file_resolved` and `key_file_regular` in a `storage.crypttab[]`
entry whose `key_file` is a file the restore brings back (an absolute
path, no `..`, not `path:device`, not under /dev, /proc, /sys or /run)
with a symbolic link anywhere on its path (crate::keylink,
docs/design/crypttab-key-link.md).  `key_file_resolved`: the path it
leads to in the source's tree, every link followed as a chroot at the
root would follow it (an absolute link from the root, a relative one from
its directory, `..` at the root staying there; the running system's /, or
--sysroot's, /etc read through its overlay as `Sys` reads it); for a
dangling link, the part that isn't there, the rest of the path after it
as written (`..` included); for one that passes through /dev, /proc, /sys
or /run, the first path below one of them (`false` beside it), the rest
after it as written, unfollowed; null for a loop (more than 40 links).  `key_file_regular`: whether that is a regular file.  Both are
absent when no link is on the path (every dump so far), and in a dump made
before they existed: load then plans as before.  load refuses at plan time
(`key_file_unrestorable`, `name` and `key_file` as ever, the text naming
the link and where it leads) a link that leads under /dev, /proc, /sys or
/run, a dangling one, a loop and one to something other than a regular
file, unless `--key-file NAME=FILE` covers the container (then a note,
no boot step of that key file, and its `unlock` is `key_file_elsewhere`).  Whatever the dump says, the
boot stage resolves the key file again in the restored tree
(`bko-holt key-path`): the backup is taken apart from the dump.
`key_file_resolved` is redacted as `key_file` is.

### The size of ext4's orphan file (2026-12-27)

`orphan_file_blocks` in the content of an ext4 with the feature
`orphan_file`: that file's size in blocks of the file system, by its inode.
It is absent without the feature, where it can't be read, and in a dump made
before this existed.  load makes the file as big again.  What it does, and
what it does without the field: layload.md, "The size of ext4's orphan file".
The number is the source's own, also where load makes fewer.  An ext4 of
8 GiB or more that `--reformat` makes has 512 in the layout that load works
from.  The schema number stays: it is a new field.

### The key slot of crypttab's key file (2026-12-25)

`crypttab_key_file` in the content of a LUKS container that a crypttab
line gives a key file: which key slot that file opened when the dump was
made (crate::lukskeys), so that a restore can give it that slot's number
and cost again: `{"key_file": PATH, "slot": N, "iterations": COUNT}`.
`iterations` (that slot's PBKDF2 count, read from the header) is LUKS1's
only; of a LUKS2 slot, the cost is in the content's `keyslots`.  Nothing of
the key file but its path is recorded.  The dump tries the file once, with
`cryptsetup open --test-passphrase` on a private copy of the header; that
takes about as long as unlocking does, for each slot tried before the
file's own too.  Absent, and load then takes the cost and number it takes
for a dump made before this existed: the file isn't there, isn't a plain
file with no link on its path, or opened no slot (or a token's, or
cryptsetup named none); crypttab reads a part of it (`keyfile-offset=`,
`keyfile-size=`); more than four slots no token holds, or less than twice
the memory available that the largest slot asks for; the key tests before
it took 30 s together (one dump warning names the containers); a dump of a
`--sysroot`, or not as root.  Nor is there one for a key file that only
ugrd's config names, not crypttab.  A test that failed
otherwise is a dump warning.  load ignores a record of another file than
the crypttab line's, of a slot the header hasn't or a token holds, of
another slot than crypttab's own `key-slot=`, and a LUKS1 count that
a header can't hold (32 bits).  layload.md, "Keys follow the original system".

Where crypttab gives the container no key and OpenRC's dmcrypt does
(`storage.dmcrypt`, a key file on the system itself; since 2026-12-26), the
same field has the slot of dmcrypt's file, by the same rules.  Not tried
there: an entry with `header=` or `loop_file=`, a gpg key or one on
`remdev=`'s device, and one whose `options=` have cryptsetup read a part of
the file.  Unlike with crypttab's, `key_files` may be there too: another of
the system's key files (crypttab's for the root) may hold the container's
passphrase.  LUKS1 has `other_iterations` where the file's slot is the first
active one, whose count `keyslot_iterations` is: the PBKDF2 count of the
passphrase's slot, taken as the first other active one that no `key_files`
entry opened, else the first other one.  Since 2026-12-28 crypttab's record
has it too, by the same rule, but never the count of a slot clevis holds
(luksmeta, in the header's gap), nor one under 100000, a random key's, unless
the key file's own is lower still: absent where no other is left.

### A GELI key file behind a link (2026-12-21)

`keyfile_links` in a partition's `geli` record: for each of `keyfiles`
that is an absolute path in the restored tree (no `..`, not under /dev,
/proc, /sys or /run) with a symbolic link on its path, an object
`{"key_file": PATH, "key_file_resolved": ..., "key_file_regular": ...}`,
the last two as in a crypttab entry ("A crypttab key file behind a
link"), in `keyfiles`' order (docs/design/geli-zfs-key-link.md).  Absent
when no key file has a link (every dump so far), and in a dump made
before it existed: load then plans as before, and the boot stage's
`key-path` still refuses a bad link, after `geli init`.  load refuses at
plan time, where the restored key files are used (keyed by `both`, or by
`keyfile` without `--key-file`), a key file under /dev, /proc, /sys or
/run and one whose recorded link the crypttab rules above refuse (the
same links: under /dev, /proc, /sys or /run, dangling, a loop, not a
regular file).  That problem has no code (as GELI's other refusals, the
text names the provider, the key file and the link): not
`key_file_unrestorable`, which a boot stage run again after the key
steps drops (`keys_done`'s marker), while the refused provider isn't
planned at all.  Keyed by key files alone, the
provider's key ask says it (`unlock` `key_file_elsewhere`) and
`--key-file` covers it: nothing is refused then.  `key_file` and
`key_file_resolved` are redacted as crypttab's are.

### What a disk holds itself (2026-12-22)

Linux only (`src/wholedisk.rs`; the other systems' dumps are as before).
A filesystem, swap, a RAID member, a PV or a LUKS container made on a whole
disk leaves what an older partition table had elsewhere, and a FAT's own
first sector reads as an MBR.  The dump had that table then and, for a GPT,
not the content.  Now:

- **An older GPT, or the protective MBR one left**, that nothing can use: the
  kernel shows no partition of it, and the primary GPT is damaged or gone, or
  lists no partition while the disk is in use as a whole (mounted, one of a
  mounted btrfs's or bcachefs's devices, swap, held by an md array, LVM or
  dm-crypt; or, with none of these, named by an fstab `x-systemd.automount`
  line, itself or by another device of a btrfs or bcachefs on it, whose mount
  point waits with autofs alone, which the dump mounts later).  Then
  `partition_table` is null, `partitions` empty and `content` what is on the
  disk (and an LVM group's `physical_volumes[].device` names the disk).  The
  same for an md array that holds something itself.  In use, the content must
  be of the type in use (an automount's of type `auto`: that of what its line
  names, or of the one thing on the disk).  In no use, while the older GPT
  lists partitions, it must be newer than that GPT: part of its signature at
  least is where the GPT's first copy was (two sectors and 16 KiB: sectors 0
  to 33, or 0 to 5 of 4 KiB), which writing the GPT would have destroyed (the
  user's decision, 2026-12-23).  dump warns then which of the two it took.
  An md member with something newer on it is the member still, as its array's
  filesystem may show at its start.  Its array isn't in the dump, so a restore
  makes nothing of it: of a member in no use dump always warns, whatever the
  older GPT lists, where the table stays, and on a disk with no table (but not
  where the kernel shows a partition: the member is older).  Where an array of
  its UUID runs without the disk (a stale member), the warning names that
  array.  A closed LUKS container over what is left of a table is on the disk by its
  type alone, and a restore makes nothing of it, not even its header, so dump
  warns of it too, whatever that table lists (2026-12-24; of one on a disk
  with no table only load's notes say so).
  An array that is assembled but not started isn't in the dump either:
  it holds its members, whose older tables stay, and dump warns of the array,
  naming the disks and partitions it is on.  A swap area whose header the
  kernel would refuse is none: of one for 64 KiB pages a GPT leaves the magic,
  and puts its entries where the header was.  (The kernel takes a big-endian
  machine's, and `content` has its version and size as that reads them, on any
  device.)
  A ZFS pool that has the disk is no use here, as its mounts name no device:
  what is taken goes by the signatures.  The warnings do ask (`zpool status`):
  its disk, or the md array it is on, isn't said to be in use by nothing, and
  where the dump has something else of it (an older LUKS header; the older
  table, kept for its boot code), dump says that the pool uses it.  Where ZFS
  is loaded and zpool gives no answer, they say that a pool may.
  What such a disk holds in no use has no backup of its files, so
  `only_copy` looks for it on the disk itself, whatever table the target has,
  and asks too where that place can't be read.  dump says what it couldn't
  read there, as of a disk with no table.
  A bko-holt from before restores such a dump as any disk without a table.
  The table stays, and the dump is byte for byte as before (`tool.features`,
  below, and the warning of a disk in no use aside), where:
  - a partition is shown;
  - the primary GPT is good, and lists partitions or the disk is in no use;
  - the disk is in no use, the GPT's backup copy lists partitions, and what is
    on the disk may be older than they are (a btrfs, at 64 KiB; a JFS or an
    ISO 9660 image, at 32 KiB; an md 0.90 member, near the disk's end).  The
    dump has the table without those partitions, which the kernel doesn't
    show, so a restore makes a GPT with none, as before.  dump warns that it
    has neither them nor what is on the disk itself, and how to get either
    (of a disk with a good GPT too, whose partitions the kernel doesn't show,
    and of an md array);
  - the disk is in no use, under a protective MBR alone, and a sector that a
    copy of the GPT would be in can't be read: that GPT may be there, and list
    partitions (2026-12-24).  Refused, and marked, as before.  (In use, what
    is in use is what the disk holds, as over a copy that can be read);
  - sector 0 has boot code (a LUKS header, an XFS's superblock (the user's
    decision, 2026-12-24) or an md 1.1 one there, in a sector with no 0x55AA
    at its end, is none);
  - an MBR has any entry but 0xee ones;
  - nothing bko-holt recognises is on the disk;
  - load does better with it.  dump asks load itself (`load/trial.rs`): the
    plan of the disks and volumes, the mounts and fstab, with what is on the
    disk and with the table, each with the option load has for such a disk
    (`--leave-out-disk`, `--accept-empty`).  The table stays where load refuses
    nothing more for it, and refuses the content or makes nothing of it: a type
    load can't make (ISO 9660, erofs, a dm-verity hash tree, bcache, NTFS and
    exFAT, GELI, another system's filesystems), a feature or size it can't (an
    ext4 or F2FS with a feature dump can't name, an XFS with a realtime section
    or that mkfs.xfs makes otherwise, a filesystem bigger than its disk,
    encrypted or multi-device bcachefs, a JFS with an external log), a btrfs
    whose default subvolume dump couldn't read, one of two copies with one
    UUID, a pool that isn't imported, a volume group whose volumes aren't
    active or that lacks a PV, an XFS's log without the XFS.  Disks that hold
    parts of one volume group, pool or filesystem are asked about together.
    (On a system whose backup is its own tree, ZimaOS say, every disk with a
    pool's label keeps its table: load can only leave another disk out there.
    `--leave-out-disk` takes the pool out with the disk, imported or not,
    unless it is on a kept disk too.)  (2026-12-24; a list of what load can't make had
    fallen behind load.)  As a disk with no table it would have load refuse the
    whole layout, which no option answers.  With the table, a disk in no use
    comes back with an empty GPT, of which dump warns, naming what is on the
    disk and the way to have it in the dump, if there is one; or, under a
    protective MBR alone, is refused, marked, and `--leave-out-disk` leaves it
    out; one that is in use is refused, and marked, and `--accept-empty` takes
    its name.  Of a bcachefs on several disks that is one of them: the first
    that the mount's source names (`/dev/sdb:/dev/sdc`), or that has the UUID
    fstab does, is the `device` or `resolves_to` there.

  A closed LUKS container and an md member whose array doesn't run are taken,
  though load makes nothing of either: dump has words for each (above).

  An md array whose table stays is as a disk whose does (2026-12-24; before,
  dump and load said nothing of one, and the restore stopped at the mount,
  after the wipe): one that is mounted, or that a line of fstab but a `noauto`
  one names, is refused (`fs_unrecognised`),
  marked, and `--accept-empty` takes its name; so is a volume group whose PV
  it is (`unsupported`).  Of swap on it load has a note, and of what is on it
  in no use dump a warning.  An array with no table, with partitions that are
  in use, or with a GPT and nothing else on it has nothing new said of it.
- **A FAT on the disk itself** (`mkfs.vfat -I`, with its partition entry from
  sector 0 or none): `partition_table` and `partitions` stay as they were, and
  `partition_table` gets `whole_disk` (`true`; absent otherwise) and `entries`
  (the MBR's, as `protective_mbr.entries` has them, with `chs_start` and
  `chs_end`).  A bko-holt from before ignores both and refuses the disk
  (`unsupported`, `disk`) as it always did; without the table it would have
  run mkfs.fat without `-I`, which stops there with the disks wiped.  This one
  takes the disk as one with no table, what was tied to the partition tied to
  the disk (`Layout::from_json`), so the plan names the disk alone: `mkfs.fat
  -I`, of the source's sector count on a bigger disk too, then the disk
  signature and the entries (bytes 440 to 509) as the source's, on a bigger
  disk too (an entry for the whole source disk stays the FAT's size, as
  mkfs.fat 4.2's own entry does).  A FAT32's backup boot sector is its first
  sector's copy, into which mkfs.fat 4.2 puts its own signature and entry
  too: mkfs.fat is told the source's (`-b`, `-b 0` where it has none) and
  load writes the same bytes there, the first sector's (the dump has nothing
  of a source's copy that differs).  mkfs.fat 4.2 is told the size in KiB
  and adds the disk's own odd 512-byte sector, so load gives the size that
  comes out as the source's count on the disk here (`fat_disk_kib`); where
  none can (a count unaligned or of 1-sector tracks whose oddness differs
  from the disk's), the plan says so and stops before any write.  The
  read-back holds such a FAT to the source's `total_sectors` as well.  A FAT
  with anything in bytes 444 and 445 (a boot message that runs into them),
  which load would write as an MBR's zeros, keeps its table and its refusal
  as before.  Over an older GPT whose backup copy lists partitions, with the
  FAT in no use (by the disk or by its partition from sector 0), dump warns
  which of the two it took, as above (the user's decision, 2026-12-23).
- **FreeBSD's settings that name a disk** (2026-12-28): `boot.disk_settings`,
  a list of `{disk, file, settings}` (`ada1`, `/etc/rc.conf`,
  `["geli_devices"]`; the settings' names only), for load to warn where the
  new disk has another kind of name; not there when none does.
- **FreeBSD's boot0 in an MBR** (2026-12-28): `boot_code.bytes_444`, the two
  bytes between the disk's signature and the table (hexadecimal, `2202`),
  where boot0 keeps the time its menu waits (`boot0cfg -t`); not there when
  they are zeros.  load writes them back.
- **An MBR with boot code, no partition and nothing else on the disk**:
  `boot_code.code_b64`, the 440 bytes (as the other systems' dumps have for
  every disk).  load writes the sector itself, not sfdisk.  Without it (an
  older dump; a boot loader with more in other sectors, as GRUB's; a disk in
  use, or whose sector is an NTFS's, exFAT's, BitLocker's or ReFS's; anything
  but zeros in the rest of the disk's first 4 MiB or its last 1 MiB, which
  load zeroes: another loader's later stages (GRUB4DOS's grldr.mbr, Plop),
  the partitions of a table whose entries were wiped), the disk is refused
  as before, as a bko-holt from before refuses a dump with it.
- **`tool.features`**, beside `tool.version`: a list of what the bko-holt that
  made the dump does and one from before didn't, here `whole_disk_content`,
  the above.  load reads it for its words alone: where it refuses a disk for
  what a dump may lack of it, it adds that dumping again with this bko-holt
  first may be all it takes, and only if the dump is an older one's, without
  that feature (the user's decision, 2026-12-23).  Neither the dump of
  another system (the BSDs', illumos's, Haiku's) nor that of a disk read from
  outside its own (`os.read_offline`) has the list, or gets those words.

### What the file systems hold (2026-12-26)

For load's space check (backup-all-snapshots.md, "The space check").  The dump
reads a btrfs's own trees (`BTRFS_IOC_TREE_SEARCH_V2`: metadata only, no file
opened, nothing written) and asks ZFS for its properties, for 60 seconds at
most, all file systems together.  Not run: for a `--sysroot`, `--disk` or a bug
report, or by bko-backup's later dumps, which are only compared.  All of it is
absent in an older dump, and where a system can't measure; a figure that
wasn't reached is null or absent, with `why`, and a warning.

A figure counts regular files' data up to their sizes, in blocks of 4 KiB, once
per inode, and space reserved and never written, which a restore writes as
zeros; not holes, files that a mount hides or that have no name, or inline
files (those are metadata).
`..._disk_bytes` is the same as it is on the source's disk, compressed.

`storage.btrfs[].space`:

| Field | |
|---|---|
| `live_bytes`, `live_disk_bytes` | the live system: every subvolume whose files the restore puts back first (all that a mount shows, but for the snapshots made after it, or mounted where the system starts without them).  Files that share extents count in full, as the restore writes them so; null if not all of it was measured |
| `live_sure_bytes` | the least of that wherever nothing compresses: only files over 64 KiB without holes or reserved space, each in full.  With `why` set, as far as the walk came |
| `live_compressed` | whether a file or directory of it is marked for compression; null if not known |
| `metadata_bytes` | the metadata in use, one copy of it |
| `secs`, `why` | how long it took; why not all of it is there, or null |

`storage.btrfs[].subvolumes[].space`:

| Field | |
|---|---|
| `live`, `seen` | whether it is part of the live system; whether a mount shows it, so that a backup has it |
| `full_bytes`, `full_disk_bytes` | all it holds, each file by itself: reflinked and deduplicated files take their full size in a restore |
| `has_files` | whether it holds anything but directories, inline files and links too, which `full_bytes` doesn't count (2026-12-28) |
| `adds_bytes`, `adds_disk_bytes` | not of a live one: of each file the blocks that neither the live system nor a subvolume measured before it has.  Files of one subvolume that share blocks count each, as load doesn't keep that.  They are measured in the order in which load makes them, then the rest |
| `adds_most_bytes`, `adds_most_disk_bytes` | the same, of whole files: each but those that load doesn't write, which have the inode and the extents of one in the subvolume that it makes this from, or the extents of any in the live one that it clones from |
| `made_from` | not of a live one: the ID of the subvolume that the dump takes load to make this from, for `adds_most_bytes`; null where there is none.  Load may make it from another; it then counts more (2026-12-31; an older dump doesn't have it, and went by the source's order) |

`storage.zfs.tools.datasets[].space` (every platform): `logical_referenced_bytes`
(ZFS's `logicalreferenced`).  `storage.zfs.tools.space_why` says why one is
missing.  Where a btrfs is mounted too, ZFS gets half of the 60 seconds.

### Schema

The dump stays `bko-holt` schema 1: the sections are new keys, which
`load` ignores (it reads by path and checks `schema == 1` exactly, so a
bump would make every older stick refuse a newer dump).  HoltTest's
judge (`testvm/holttest1d/judge.py`) compares two dumps field by field
outside its `IGNORED` list, which covers `used_bytes`, `available_bytes`
and `free_blocks` but not a bare `free` or `allocated`.  What must go into
`IGNORED` in the same commit as the dump change: `time.measured_at`,
`time.utc_offset_seconds` and `time.abbreviation` (RT10l), and the
imported pools' `allocated` and `free` (RT10m), which differ between the
source's dump and the restored machine's.  (Settled at RT10l: the three
`time` fields are in `IGNORED`; nothing in `keyboard` differs between two
dumps of one machine.  RT10m added the pools' `allocated` and `free`;
their `size` is compared.  `tool.features` is there beside `tool.version`,
as a source dumped by an older bko-holt has none.)

## The dry run, end to end

### `BKO_HOLT_NO_COMMIT`

- **In force** when the variable is set and not empty and not `0` (J12:
  any other value counts as set, so a typo can't turn the lock off).
- **What it refuses:** `--commit` on `load`, whatever else is on the line,
  checked after `--help` and before the layout is read.  Exit 2, and on
  stderr (or as `bko-holt-error` under `--json`, code `no_commit`):

  ```text
  bko-holt load: BKO_HOLT_NO_COMMIT=1 is set (a dry run), so --commit is refused; nothing was written to any disk
  ```

  (the value as found replaces `1`; the run is still recorded in
  `RUN_DIR/last-load.json`, in RAM, hence "to any disk").  The hidden
  helpers that write (`raw-write`, `write-table`, `rewrite`, `md-lbs`,
  `snapcore-boot-areas`, `boot-areas`, `umount-tree`, `efi-dedupe`,
  `grub-prefix`, `grub-meta`, `no-label`, `luks1-digest`, `fat-set`, `ufs-id`, `btrfs-snapshot`, `log-copy`,
  `atimes-back`, `root-meta`) refuse to run at all under it, exit 2, `bko-holt HELPER:
  BKO_HOLT_NO_COMMIT is set (a dry run), so nothing is written`: load
  never runs them without `--commit`, so only a bug or a hand would.
- **What it narrows:** `recovery-key-file OUT` and `report-bug -o OUT`
  write only a new file under it (`O_EXCL`; an OUT that exists, a device
  included, is refused, exit 2), so neither can reach a disk.
- **What it doesn't refuse:** `plan`, `status`, the writing stages without
  `--commit` (which print; under `--json` the restore stage's archiver
  runs read-only, "The flow" step 6), `dump`, `report-bug` to a new file or stdout,
  `recovery-key-file` and `recovery-words` to a new file, `stick --json`.
  `--erase` is allowed without `--commit`, since it writes nothing then
  (J6; D14's lock 1 is the other half of that decision).
- It is in every document's `dry_run` and the api's `no_commit`, so
  bko-rescue can check the lock took before it shows the dry-run banner.
- The fake already refuses `--commit` under `=1`; it changes to the rule
  above (any non-empty value but `0`) and to the message.

### The flow

1. bko-rescue `--dry-run` resolves bko-holt's absolute path, sets
   `BKO_HOLT_NO_COMMIT=1` in the small environment it gives bko-holt, and
   checks `--version --json` (same path, same environment) says
   `no_commit: true`.
2. Machine, Repository, Snapshot: as for a restore (read only).
3. Disks: `plan --json` without `--map`; the real candidates and refusals.
4. Passphrases: asked, written as key files as for a restore (so
   `key_needed` goes, and the files are practised).
5. Review: `plan --json` with the full argument list, `--erase` included
   for every target that isn't blank (J6, J19) but never `--commit`; the
   serials are asked and checked as for a restore.  The button reads <
   Show what would happen >.
6. "Restore": `load ... --through close --json` without `--commit`, run as
   a **direct child** in a new session (`setsid`), not detached: nothing
   needs to outlive the UI, and the child gets exactly the environment of
   step 1 (a `systemd-run` unit wouldn't, without `--setenv`).  bko-rescue
   stops at once unless `start.dry_run` is true and `start.commit` false.
   The events are `cmd` with `would: true` per command, `stage_done` with
   `checked: false` per stage, `boot` and `close` included (J11), and `end`
   0.  The `restore` stage's archiver runs read-only (open question 5):
   its command (the restore itself, or the archiver inside the msdosfs
   wrapper; not the `restore --help` check, nor a shared btrfs snapshot's
   script, whose btrfs commands write) runs with `--dry-run --no-cache`
   added before `restore` at execution time, in exec.rs, not in the plan
   (the text plan, the plan document, `plan_sha256` and the goldens are
   unchanged); a glob file the stage would write is passed as its
   `--glob`s; and its destination is an empty directory of load's own,
   `RUN_DIR/dry-restore.PID` (load's pid: two dry runs at once never
   share one; 0700, in RAM, removed after, the stage failing if it isn't
   empty then, and a killed run's empty one removed by the next dry run
   once its pid is gone), never the target: rustic-bko 0.12.0+backotter.7's
   `restore --dry-run` makes a missing destination (`LocalDestination::
   new`) and compares one that exists, so it gives the figures of a
   restore into new file systems and writes nothing.  Like a real
   restore, it reads no profile of the machine's
   (`/etc/rustic/rustic.toml`, root's own) and runs none of their
   `[global.hooks]` (`run-before`, `run-after`): every rustic-bko run of
   bko-holt's is given an empty profile of its own, `-P
   RUN_DIR/archiver-profile.toml` (open question 5's open point,
   approved 2026-12-10 by the user; "The archiver's empty profile"
   below), which exec makes here, as the dry run runs no step's write.
   Checked 2026-12-09
   with the fork's build: into an existing empty directory it changes
   nothing (mode, times), with `--no-cache` it writes no cache, it prints
   no `status` lines (no `progress` then, though any that come are sent as
   for a real restore), and it prints `Files:  N to restore, ...` and
   `Dirs:   N to restore, ...` on standard output and `[INFO] total
   restore size: 293.0 KiB` on standard error.  Its `cmd` has `runs_dry:
   true` and no `cmd_done` (bko-rescue's demo takes a `cmd_done` in a
   dry run as a command that wrote); `stage_done` has `would_restore`.  A
   dry archiver that fails is the stage's `failed` with its code
   (`archiver_failed`), exit 1; a stop while it runs sends it SIGINT as in
   a real restore.  Every other command stays `would: true`, and the
   hidden write helpers stay refused.
7. Done says nothing was written.

D14 counted on "`--erase` is never passed" to keep used disks safe; the
code shows that never held for a disk with the layout's identifiers (the
machine's own), which needs no `--erase` today.  With J19, under `--json`
`--erase` is the one flag that lets a used disk be written, in a restore
and a dry run alike.  The dry run passes it (J6) and keeps both of D14's
locks on `--commit`, so a used disk is written only if both locks fail at
once.

## Bug reports and redaction

- `report-bug --attach FILE` (new, repeatable): a file of bko-rescue's,
  included and redacted as `--stderr`'s are (text, the same Redactor, the
  same pseudonyms).  bko-rescue attaches the events file, the last plan
  and status documents, and its own log.  Each is capped as `--stderr`
  is (the last 3000 lines).
- The Collector learns identifiers from the plan document too (new): the
  candidates' and targets' models' serials, WWIDs, `by_id` links and
  labels are this machine's, which the dump doesn't hold, so without
  this a report would show them.  *Check* at RT10i what report-bug's
  target-disk status already collects.
- `report-bug --strip-file FILE` (new): a file of strings, one a line,
  the Redactor replaces wherever they appear, as "other identifiers"
  (in values and text, never in a JSON section's object keys, which are
  bko-holt's own words: a hint "boot" mustn't leave the layout no
  layout; the summary counts them on a line of their own).
  bko-rescue writes it in its `k/` directory with the repository
  password hint and anything else the user typed that isn't a secret
  (a location name), and removes it with the keys.
- **The failed run is the one reported.**  Every load records itself in
  `last-load.json`, plan and status included, so the `status --json`
  bko-rescue runs right after a failure would make report-bug report the
  status run.  Under `--json`, plan and status runs don't record
  themselves; writing runs do, as now (text mode unchanged).
- A recorded load run whose args hold `--json` is re-run by report-bug in
  text mode (it strips `--json` and `--expect-plan`), so the report's plan
  and status read as they do now.
- `ISSUES` becomes `https://github.com/mchobbit/backotter/issues`
  (rescue-screens' item 5), in report-bug's help, its last line and the
  report hint, together.
- `--no-redact`'s first line names every `Kind`'s plural (hostnames,
  machine-ids, UUIDs and GUIDs, serial numbers and WWIDs, labels, user
  names, key-file paths, MAC addresses, e-mail and IP addresses, other
  identifiers, repositories and password-file paths), from `Kind::plural`, so it can't drift.
- Key files' contents never enter a report: report-bug reads none of the
  paths it redacts.  A `private` write's text is in the plan document and
  the log only as its size and SHA-256 (Common rules), so neither carries
  it into a report.  A `password=` item's value is `<password>` wherever
  it is in a report (the layout's and the dump's `boot.lilo` options, the
  plan, a log an older bko-holt wrote), `--no-redact` or not (RustAudit1
  HD1-01).  So is the value of a `password2=`, `pass=`, `pass2=`,
  `passwd=` (ncpfs; ecryptfs's `passphrase_passwd=`), `passphrase=` or
  `secret=` item (CIFS's and Ceph's mount options; audit r2bugreport-3,
  P-7), also as `--KEY VALUE` and `"KEY": "VALUE"` (a JSON member of
  that name too), and `password`, `password2`, `passphrase` and `secret`
  as a line's `KEY: VALUE`; a CIFS user name's `%PASS` and curlftpfs's
  `user=USER:PASS` in a list of options; and a URL's password
  (`REDACTED`).  A quote or backslash inside a word is in its value
  (`password=Ab'cd`); in a list of options (the key after a `,`) a value
  ends at its `,`.  In a mount's options field (fstab's and mountinfo's
  `options`, mountinfo's `super_options`, and those fields of such lines
  in a log or an attached file, one with a `# comment` after it too, and
  a mount command's `-o`) a value runs to its `,` (not `,,`) or white
  space, quotes and backslashes included.  A network mount's (cifs, smb3,
  smbfs, ceph, davfs, sshfs, curlftpfs, ncpfs, as a FUSE subtype too)
  options fields are `<mount-options>` whole; its type, source and mount
  point stay; on another line that names such a type as a word (findmnt
  with more columns), each list of options (`a=b,c`) is.  load's own
  output and log hide the same (Common rules).
- The password in an address among the reported run's own arguments is
  `REDACTED` in the report, `--no-redact` or not, by the rule for an
  address load knows ("Secrets", above; `redact::address::Known`): in what
  the run said, wherever it stands as in its address (`:PASSWORD@`), never
  as a word, as one that is a word of the report's too would be told by the
  gaps.  So an archiver may still name a piece of a password it took for a
  server (`lookup ss: no such host` for `p@ss/w0rd`), and in a file of
  another run's (`--attach`, `--stderr`) a password with a space, or in an
  address without `://`, isn't seen.  The `command:` line of a run whose
  arguments load refused has the flags' names and the .json layout only, and
  the report no plan of it.

## What each screen needs, and where it comes from

| Screen (rescue-screens.md) | Needs | From | Step |
|---|---|---|---|
| 1. Machine | machines, hostname, OS, written, sequence, DMI UUID, checksum state, this computer | `stick --json` | RT10k (D11) |
| 1. Machine, times | each machine's zone | dump `time`, via `stick --json` | RT10l |
| Type a location | nothing of bko-holt's | | |
| 3. Repository, keyboard offer | the layout at set-up and at the console | dump `keyboard` (`at_setup`, `canonical`) | RT10l |
| 3. Repository, password hint | `password_hint` | `system.json` (rescue-screens' open question 2), passed through by `stick --json`; kept out of reports by `--strip-file` | RT10k, RT10i |
| Recovery key | the words checked, unknown words' positions, the password written | `recovery-words OUT --json`; Ubuntu Core's kept header: `recovery-key-file OUT` | RT10p |
| 4. Snapshot | the zone, POSIX rule | dump `time` | RT10l |
| 5. Disks overview | old disks, matched by identity, candidates (targets included), refusals, contents | plan `disks`, `candidates` (`target_of`, `refused`, `contents`, `erase_needed`, `serial_shared`) | RT10c |
| One disk | per pair: a little smaller or bigger, much smaller, too small, much bigger | `candidates[].sizes` | RT10d |
| Too small for the data | used, needed, most | `sizes`' figures; `data_wont_fit` | RT10d |
| Where the space used comes from | mount sizes on every platform, pool figures | dump mounts, `imported_pools[]` `allocated`; `sizes[].used_bytes` | RT10m (built) |
| A much bigger disk: grow | grow to fill, what keeps its size, how far an MBR reaches | `--fit SRC=fill`, `sizes[].grow` (`mount_stays`, `unused_bytes`) | RT10n (built) |
| With a fix: a little smaller | the new sizes, no other disk changing | second plan's `fit`; per disk with `--fit` | RT10d, RT10n (built) |
| 6. Passphrases | groups, shared names, kept header, temporary keys, limits | plan `keys`, `tokens`; `key_needed` | RT10c |
| The keyboard at start-up | the boot prompt's layout, per passphrase | dump `keyboard.prompts`, else `keyboard.boot_prompt` | RT10l; open question 34 |
| 7. Resume offer | whether Go on is safe and why not, what's open, the copy marks | status `resume`, `targets`, `temporary_keys`, `open`, `marks`; the `open` stage | RT10e, RT10o |
| 8. Review | source, this computer, the ERASED list, changes, problems; the run bound to what was reviewed | plan `source`, `here`, `disks[].target.will_erase`/`writes`, `fit`, `notes`, `problems`, `plan_sha256` (`--expect-plan`) | RT10c |
| Commands | the text plan | plan `text` | RT10c |
| Advanced: another filesystem | per mount, which types and why not | plan `reformat`; `reformat_refused` | RT10c |
| 9. Restore | stages, commands, progress, log | events | RT10f |
| Cancel? | stop between commands, archiver stopped cleanly | SIGTERM to the lock's pid, `stopping`, `end.stopped` | RT10g |
| 10a. Done | tokens, renamed pools, reformats | plan `tokens`, `notes` | RT10c |
| 10b. Failure | stage, error in full, log, try again | `failed`; status `next`; `--only` | RT10f, RT10e |
| A stage's command failed | program, exit, BIOS or UEFI | `failed.program`, `failed.code` `efi_vars`, plan `here.efivars` | RT10f |
| The bug report | report with the run's files, the issue link | `report-bug --attach`; `ISSUES` | RT10i |
| Dry run banner | the lock in force | `dry_run`, api `no_commit`, `start.dry_run` | RT10a |

### Gaps bko-holt newly provides

From rescue-screens' "What the screens need from bko-holt", item by item:

1. A stop request: SIGTERM, between commands, SIGINT to the archiver,
   `end.stopped` (RT10g).
2. A copy-complete mark: `RUN_DIR/restore.done`, `marks.restore_complete`
   (RT10e); not on the target (Principle 3).
3. Safe re-runs of assemble and mount: not today (`--only assemble`
   makes anew, and after a reboot `--through` does too); refused under
   `--json` by J19's gate (RT10c); after a reboot the `open` stage
   (RT10o) opens instead.
4. Codes: `target_too_small`, `data_wont_fit` with figures, every code
   above; `keys[].new_ok` for a kept header (RT10b-RT10d).
5. `ISSUES` to `/issues`; `--no-redact`'s first line naming every kind
   (RT10i).
6. The keyboard layout in the dump (RT10l).
7. The time zone in the dump (RT10l).
8. A disk of another size: grow beyond 50 % (`--fit SRC=fill`), per
   disk (`--fit SRC=PCT`), a shrink decided by the data (`--fit` takes up
   to 99), `data_wont_fit` with figures, "the most" before a second plan
   (`sizes`), space used on every platform (RT10d, RT10m, RT10n).

Also new, found here: the erase gate (J19), the plan hash (J20), the
recovery key check (J21), the dry run's `boot`/`close` (J11), `--erase` in
a dry run (J6), no prompts under `--json` (GELI reads `/dev/tty` itself),
the lock (J8), candidates' contents (J13), Advanced's per-mount refusals
up front.

## Compatibility

### The text CLI

Unchanged, by construction:

- New behaviour sits behind `--json`, `--version --json`, `stick`,
  `recovery-words`, `--only open`, `--fit`, `--attach`, `--strip-file`,
  `--expect-plan`, or `BKO_HOLT_NO_COMMIT`.  None is used by OtterGrind1,
  HoltTest, BackShot or Test2.  The one text-mode change is J8's: a
  `--commit` run refuses while a live `load.lock` is held, which only a
  `--json` run makes (a text-mode one too since 2026-12-28).
- The sink refactor of `exec::run` (`ui.md`: the stages write to a sink)
  keeps a text sink that builds the same `String` the code builds today,
  printed at the end as now; printing text as it goes is a separate,
  later change (J9), so no stdout/stderr interleaving moves in RT10.
- `Problem`'s `Display` is today's string, so every text plan, status and
  error line is byte for byte the same; the golden plans
  (`holt/tests/golden_plans.rs`, `tests/corpus/*/plan*.txt`) and
  `load_cli.rs` must pass unchanged at every RT10 step.
- The dump grows two sections and the other platforms' mount sizes
  (RT10l, RT10m): new keys only; judge.py's `IGNORED` takes the time and
  pool fields that vary.  That is the one RT10 change a text-mode test
  sees, and it lands after OtterGrind1's freeze.
- The text-mode exposure J19 closed under `--json` (`--commit` without
  `--erase` onto the source's own disk) is closed in text mode too since
  audit mut-1, for a run that would wipe it or make something anew on it:
  the text plan and run refuse it (`erase_required`'s text).

### demo.rs and the fake

The demo's provisional stream is close to this one.  The changes, all in
RT10h:

- **demo.rs `Follow`:**
  1. `cmd`'s `n`/`of` are within the stage: the "(n of of)" text says
     "command n of of in this stage", or uses `start.stage_commands` for
     a run-wide count.
  2. `cmd` with `would: true` (no `cmd_done`) and `stage_done` with
     `checked: false`: shown as "would run" ticks, the dry run's form.
  3. `progress` has no `files`: the figures line leaves the file count out
     (J17); `part`/`parts` restart the bar per archiver run ("part 2 of
     21").
  4. `failed` gains `code`, `program`, `tail`; `end` gains `stopped`; new
     `stopping`, `warning` (its text on the restore's last screen:
     rescue-screens.md, "10a. Done"), `problems` (shown, the run blocked).
  5. `end` with exit 5 reads as stopped, and 101 as bko-holt's own
     failure ("bko-holt stopped on an internal error: report it"), not as
     a stage's failure.
  6. A first line that is a `bko-holt-error` document (no `event`, its
     `format` `bko-holt-error`) is the whole stream: shown as the refusal
     it is (exit 2 under `BKO_HOLT_NO_COMMIT`, exit 3), not failed as "an
     event with no \"event\"".
  7. `start` is checked as now (format, schema, `commit`), and also
     `dry_run`: the demo stops unless it is true, as RT12's dry run will;
     `pid` kept for Cancel once RT12 detaches load.
  8. Unknown events are skipped already; unknown fields too; unknown
     values fail closed (Principle 6).
- **The demo's argv** (`ARGS`): a real bko-holt refuses `--through close`
  without `--repo` ("restore needs --repo"), so the fake's scenarios gain
  `--repo` and `--password-file`, as RT12's real command lines have them.
  Until RT12 runs the real one, only the fake sees them.  `--demo --holt
  REAL` run as a user, not root, stops at `not_root` (exit 4, a
  `problems` event): the demo shows it as the run blocked.
- **The fake's scenarios** (`testvm/rescue/scenarios/`): today's four
  are hand-written with `commit: false` and `cmd_done` statuses, which a
  real run without `--commit` never writes, and run-wide `n`/`of`.  The
  fake's scenarios and the GOOD test in demo.rs change together.  After
  RT10f they are re-recorded from real runs: `demo` from a dry run
  (`would` ticks), and for RT12's tests, `--commit` runs recorded in a
  QEMU guest (`HT_VARIANT=json`, below), `demo-fail` from a run made to
  fail at `boot`, `demo-slow` from one stopped by SIGTERM.  The demo keeps
  refusing `commit: true`, so the recorded commit runs are RT12's, not
  the demo's.  `demo-schema` stays hand-written.
- **The fake's checks:** `BKO_HOLT_NO_COMMIT` as above (any non-empty
  value but `0`), with bko-holt's message; key files as now (its rules are
  the stricter bko-rescue side of J3's).

## Testing

- **Unit tests in holt** (`cargo test`, on the fake rescue systems
  `testutil::Tree` and `FakeRunner` give): each document for the sample
  layouts; every `Problem` site that gets a code has a test asserting the
  code and that its text is unchanged; the size verdicts against fit's own
  results for the same pairs; `--json` argument errors as
  `bko-holt-error`; `BKO_HOLT_NO_COMMIT`'s values, message and exit,
  for load and each helper; the key-file checks; the event sink's order
  (`start` first, `end` last, on success, failure, problems, stop and a
  panic) with a fake archiver script that writes rustic's status lines on
  stdout and its `[WARN] restore` lines on stderr, run directly and inside
  an `sh -c` wrapper (the stop's SIGINT must reach it there); the lock and
  text mode's refusal beside it; the erase gate on the source's own disk
  (`is_ours`, `same_identity`, no record: `erase_required`), on a recorded
  disk (passes) and after `restore.started` (`remake_after_restore`); the
  copy marks (a stop or a failure after the archiver leaves no
  `restore.done`, and `--through` then runs restore again); the plan hash
  (a disk's serial or size changed between plan and run: `plan_changed`);
  the log under `--json` (no progress lines, no `private` text).
- **Golden JSON:** beside each `tests/corpus/*/plan.txt`, a `plan.json`
  from the same arguments plus `--json`, compared after replacing
  `generated` and `version`; and `status.json` for the sample layouts.
  The text goldens stay as they are and must not change.  The corpus runs
  give `--repo` without `--password-file` and no `--key-file`, so most
  `plan.json`s have `ok: false` with `password_needed` and `key_needed`:
  blessed as they are, since that is what a `--json` run of those
  arguments is.  `text` in each `plan.json` must equal its `plan.txt`
  byte for byte, but for a `private` write's replaced text (J18).
- **A schema check shared by both sides:** a small checker in
  `testvm/rescue/holt_schema.py` (Python's stdlib only) that knows every
  document's and event's required fields and types.  It runs over the
  golden JSON, over the fake's scenario files, and over every recorded
  run, so the fake can't drift from bko-holt.
- **The fake kept in step:** its scenarios are recordings (above), each
  with the bko-holt version it came from; a test fails when a scenario's
  `start.version` is older than the protocol's schema allows.
- **`HT_VARIANT=json`** in HoltTest1 (`ht1.sh`, `ht1-bsd.sh`): the
  rebuild runs as today, then again in a second throwaway overlay with
  the same arguments and `--json`, events to a file; the judge's verdict
  must be the same, the events must pass the schema check and end with
  `end` 0, the commands in the events must be the text run's (but the
  archiver's flag), and the restored `/var/log/bko-holt` must be the text
  run's but its argv lines.  The `--json` run adds `--erase` for any
  target that isn't blank (J19); its key files are the text run's, and
  a guest whose text run types a passphrase gets a key file in both runs.  One guest per family: debian13 (LUKS, UEFI),
  freebsd15-geli, an OpenBSD softraid guest (openbsd8-crypt, settled at
  RT10j; debian13 was debian13-stack, below), omnios58 (ZFS), haiku.  A
  `BKO_HOLT_NO_COMMIT=1` dry run of each too: it must write nothing (the
  overlay's disk images compared before and after) and end 0.
- **HoltTest2 and OtterGrind1:** unchanged; RT10 lands in small commits,
  each with the text goldens passing, and none during a freeze run.
  (HoltTest2 has two of the `HT_VARIANT=json` runs since 2026-12-23:
  rescue-tui.md, "The +json cells".)

## Code changes in holt

| File | Change |
|---|---|
| `src/main.rs` | `--version --json` in the `-V\|--version` arm; `stick`; `recovery-words`; `--json` refused on dump and report-bug; NO_COMMIT for the helpers; the panic hook under `--json`; `dump --keyboard-desktop` (RT10l) |
| `src/load/mod.rs` | `--json` (found by parse_args's own flag table), `--expect-plan`, `--only open`, `--fit`; `Options.json`; NO_COMMIT check; the error document; no `last-load.json` for plan and status under `--json` |
| `src/load/codes.rs` (new) | `Problem`, `Note`, `Refusal`, `Failure` and their codes |
| `src/load/jsonout.rs` (new) | the documents and the event sink (json.rs's `Obj`); `plan_sha256` |
| `src/load/plan.rs` | `check` returns coded problems; plan document; `text`; `repo_has_password`; the key-file checks |
| `src/load/target.rs` | candidates (targets included), contents, `by_id`, `serial_shared`, `ours`/`recorded`/`will_erase`/`writes`, refusals as codes, `backup_drive`; the erase gate (J19) |
| `src/load/fit.rs` | `one` made `pub(crate)`; figures out (`needed`, `margin`, `most`); the pair search; per disk and fill, and `wrote` for them (RT10n) |
| `src/load/status.rs` | status document; `marks`, `targets`, `temporary_keys`, `resume`; restore's row with its mark under `--json`; `open` |
| `src/load/exec.rs` | the sink; streaming children (stdout and stderr read on threads); `/dev/null` stdin, a process group per child, `RLIMIT_CORE` 0 under `--json`; the archiver's progress and warnings; the log's filter; SIGTERM; the lock (and text mode's refusal beside it); `restore.started`/`restore.done`; `--expect-plan`; dry-run `boot` |
| `src/load/commands.rs`, `src/other/{geli,softraid}.rs` | `key_needed` under `--json`; the archiver's flag and tag; key groups; `open`'s commands (RT10o) |
| `src/sys.rs` | `signal`, `kill`, `setrlimit` FFI; `read_user_file` (the review of RT10l) |
| `src/keyboard.rs`, `src/tz.rs` (new); `src/report.rs`, `src/other/*.rs` | the `keyboard` and `time` sections (RT10l); mount sizes (RT10m) |
| `src/bugreport.rs`, `src/redact.rs` | `--attach`, `--strip-file`; the Collector on plan documents; `ISSUES`; `--no-redact`'s line; `-o` new-file-only under NO_COMMIT |
| `src/snapcore.rs` | `recovery-key-file` new-file-only under NO_COMMIT |
| `src/recovery.rs`, `src/recoverycmd.rs` (new) | `recovery-words OUT --json` (RT10p) |
| `src/stick.rs` (new) | `stick --json` (RT10k); `stick --copy` (open question 8); the machines' `keyboard` and `time` (RT10l) |

json.rs's writer (`Obj`, `compact`) already does what the documents
need; `compact()` gives one line per event.

## Steps

| | What it builds | Files | Tested by | est. | Needs |
|---|---|---|---|---|---|
| RT10a | `--json` parsing (parse_args's flag table), `bko-holt-error`, `--version --json`, `BKO_HOLT_NO_COMMIT` (load, helpers, the new-file-only writers), stdout discipline | main.rs, load/mod.rs, jsonout.rs, snapcore.rs, bugreport.rs | unit tests; text goldens unchanged | 0.5 d | this spec approved |
| RT10b | `Problem`/`Note` with codes: the table's codes, the rest `other` | codes.rs, plan.rs, target.rs, fit.rs, reformat.rs, commands.rs | a test per coded site; goldens unchanged | 1 d | RT10a |
| RT10c | plan document: source, here, disks (`ours`, `recorded`, `same_identity`, `will_erase`, `writes`), candidates (targets included, refusals, contents, `by_id`, `serial_shared`), erase, keys (groups), tokens, reformat options, stages (`archiver` tag, `private`), `text`, `plan_sha256` and `--expect-plan`; `key_needed`, `password_needed`, `key_file_unsafe`, `repo_has_password` and the erase gate (J19) under `--json` | plan.rs, target.rs, commands.rs, geli.rs, softraid.rs, jsonout.rs, exec.rs | golden `plan.json`; schema check; the gate's tests | 1.75 d | RT10b |
| RT10d | size verdicts per pair, fit's figures, `data_wont_fit`, `target_too_small` | fit.rs, target.rs | verdicts against fit's plans; goldens | 0.75 d | RT10c |
| RT10e | status document; `restore.started`/`restore.done` after the stage's last command; restore's row and `--through`'s skip by the mark under `--json`; `targets`, `temporary_keys`, `resume`, `open`; `remake_after_restore` | status.rs, exec.rs | unit tests; golden `status.json` | 0.5 d | RT10c |
| RT10f | the event sink: streamed children, `/dev/null` stdin, `RLIMIT_CORE`, the archiver's status lines read and re-emitted, its `[WARN]` lines as warnings, the log's filter and `private` elision, long argv bounded, failure codes, dry-run `boot`/`close`, the panic hook | exec.rs, commands.rs | sink tests with a fake archiver, direct and under `sh -c`; order on every path | 1.25 d | RT10c |
| RT10g | SIGTERM stop, a process group per child, SIGINT to the archiver's group, exit 5, the lock and text mode's refusal beside it; the unit's `KillMode=mixed` written down for RT12 | exec.rs, sys.rs | unit tests; a stopped run in a guest, under `systemd-run` | 0.75 d | RT10f |
| RT10h | the shared schema checker; the fake's NO_COMMIT rule; demo.rs's eight `Follow` changes; the scenarios' argv | testvm/rescue/, rescue/src/demo.rs | demo-test.py, pty-test.py; the checker on goldens and scenarios | 0.5 d | RT10f |
| RT10i | report-bug `--attach`, `--strip-file`, the Collector on plans, `last-load.json` only for writing runs under `--json`, `ISSUES`, `--no-redact`'s line | bugreport.rs, redact.rs, load/mod.rs | redact tests (`redact_dumps.rs`) | 0.5 d | RT10c |
| RT10j | `HT_VARIANT=json` and the dry-run check in HoltTest1; recorded runs into the fake's scenarios | ht1.sh, ht1-bsd.sh, scenarios | five guests, both runs | 0.5 d + runs | RT10g, RT10h; pick-host slots |
| | *Core, what RT12 needs: ≈ 8 d* | | | | |
| RT10k | `stick --json` (D11) | stick.rs, main.rs | fake config partitions; one image boot-test | 1 d | RT10a; the TOML question |
| RT10l | dump `keyboard` and `time`, every platform; judge.py's `IGNORED` (built aa54ac78, review fixes d7bffdb1: "What RT10l built", "What the review of RT10l changed") | report.rs, other/*.rs, judge.py | fixtures per platform; HoltTest1 on one guest per family | 1.5 d | after OtterGrind1's freeze |
| RT10m | mount sizes on the BSDs, illumos, Haiku; pool figures; judge.py's `IGNORED` for them (built e1e32776, review fixes 2d497576: "What RT10m built") | other/*.rs, report.rs, judge.py | fixtures; guests | 0.75 d | as RT10l |
| RT10n | `--fit SRC=PCT\|fill`, up to 99, data deciding; `fit::wrote` and the record for them; `sizes[].grow`; layload.md's fit section (built ef6b1f6d: "What RT10n built"; review fixes RT10N_FIX) | fit.rs, target.rs, mod.rs, layload.md | fit's tests, `fitted_already` at 51-99 % and fill; HoltTest1 `HT_VARIANT=bigger` with fill | 1.75 d | RT10d; J16 |
| RT10o | the `open` stage: new opening builders for md, LVM, ZFS, GELI, softraid, each with its read-back (built 2ed75ba4: "What RT10o built") | commands.rs, other/*.rs, status.rs | unit tests; a resume after a reboot in a guest per family | 2.5 d | RT10e; J14 |
| RT10p | `recovery-words OUT --json` (J21) | recovery.rs, recoverycmd.rs, main.rs | unit tests on recovery.rs's vectors; NO_COMMIT | 0.5 d | RT10a; J21; needed by RT11's Repository screen |
| | *All of RT10 ≈ 16 d* | | | | |

Source changes go through High-effort subagents, each step committed on
main when its tests pass, nothing pushed until the user says.  holt is
edited by other sessions every day: each brief names the functions it may
change.

### What RT10f and RT10g found

Built 2026-11-24 (exec.rs's run_cmd_json, the event sink, the lock and the
stop; sys.rs's signal, kill and setrlimit).  Tested by holt's unit tests
(a fake archiver writing rustic-bko's status and `[WARN] restore` lines,
direct and under `sh -c`, stopped by SIGINT to its group) and in a
debian13 rescuer (ht1-debug.sh): a `BKO_HOLT_NO_COMMIT=1` dry run with
`--erase` (26 `would` commands, boot and close included, vdb's first and
last MiB unchanged, end 0); a `--through close --commit --json
--expect-plan` run under `systemd-run -p KillMode=mixed -p
TimeoutStopSec=300 -p LimitCORE=0`, stopped by SIGTERM to the lock's pid
mid-copy; the same resumed to its end; and an uninterrupted `--json` run,
which HoltTest1's verify passes (fsmeta, boot, dumps).

- **The Checks settled.**  rustic-bko's sftp: opendal's sftp service runs
  ssh through openssh 0.11.6, whose master is started with `-o
  BatchMode=yes`, and its default known-hosts strategy is Strict
  (`StrictHostKeyChecking=yes`): an unknown host key fails, never waits.
  SIGINT to the archiver's group: rustic-bko (strict exit) exits 130 in
  0.45 s mid-restore; `end` 5, `ExecMainStatus=5`, no `restore.done`, the
  lock gone; TimeoutStopSec=300 is far above it.  SIGTERM is 15 and SIGINT
  2 on every platform (Haiku's per RT1); RLIMIT_CORE is 4, Haiku's 0.
  `--json-progress` beside `RUSTIC_STRICT_EXIT`: one status line a second
  from the first, `total_bytes` known at once; the log keeps one per
  archiver run.  `--glob-file` wasn't on debian13's restore (no btrfs
  snapshots): RT10j's guests have it.  A 20-hour copy's ~14 MiB of
  events fits the stick's RAM (rescue-tui's follower reads 4 MiB a
  tick); bko-holt keeps only the last status line's text in memory.
- **Decided:** the lock is taken by `--commit` runs only (a run without it
  writes nothing, and a dry run is bko-rescue's direct child); it is a
  line of JSON, `{"pid": N, "start": "S"}` (`start` Linux's
  /proc/PID/stat starttime, illumos's /proc/PID/psinfo `pr_start` (`ps`'s
  stime turns into a date after a day), the BSDs' `ps -o lstart` under
  `LC_ALL=C TZ=UTC` and no other environment, null on Haiku, where a lock
  older than the boot (`system_time()`) is stale), taken before the checks,
  so a second run's `failed` is `lock_held` whatever its plan would say,
  and let go just before `end`.  A takeover of a stale lock holds
  `load.lock.takeover` (`O_EXCL`; one older than 10 s is a dead run's)
  from its second look until its own lock is written, so two runs can't
  both take it over; a panic kills the running command's group before
  letting the lock go (review of 5aa58b0).  A stop asked for while a step that isn't
  the archiver's runs lets it end; if that step then fails, the run still
  ends `stopped` (the failure is in the log), never `failed`.  A stop
  asked for during the last step of the last stage comes too late: the
  run ends 0.  `cmd_done.status` is 0 for a `run` step, null for a
  `write`, `check` or `note`; on a failure, `cmd_done` comes before
  `failed`.  `failed.text` is the error as text mode words it after
  `bko-holt load: STAGE: `; `failed.program` is the step's program past
  a leading `chroot DIR` or `env A=B`, and `efi_vars` is a step that
  writes UEFI variables (efibootmgr, or grub-install or grub2-install for
  an `*-efi` target without `--no-nvram`; load's own all pass it) on a
  machine whose `here.efivars` is false: a BIOS grub-install's failure is
  `cmd_failed` (review of 5aa58b0).  `wrong_passphrase` is cryptsetup open's exit
  2 in assemble only: GELI's attach and bioctl's open there always use
  the key just made.  Every child under `--json` also gets SIGINT at its
  default (pre_exec), so a load started where SIGINT is ignored still
  stops its archiver.  The panic hook writes `start` itself when the
  panic came before it, and only for the main thread.
- **Found, not RT10's:** a copy that runs again after a stop or a failed
  archiver (J10's "always runs again"), text mode the same, leaves the
  restore root's own atime and mtime unlike the source's (fsmeta's
  `.`): rustic-bko restoring into a part-restored tree.  Resume and Try
  again inherit it; the boot, the dumps and every other file agree.

### What RT10h and RT10i found

Built 2026-11-24: `testvm/rescue/holt_schema.py`, the fake's rule and
scenarios, demo.rs's `Follow` (all eight changes) and its argv; report-bug's
`--attach` and `--strip-file`, the Collector on bko-holt documents,
`last-load.json` only for writing runs under `--json`, `ISSUES`, the
`--no-redact` line.  Tested by holt's cargo test and golden plans (text
goldens unchanged), redact_dumps over the corpus (its 98 plan documents
too), bko-rescue's cargo test, pty-test.py and demo-test.py.

- **The Check settled.**  report-bug's own `bko-holt dump` of the rescue
  system already lists every disk there (serials, WWIDs, partition labels
  and UUIDs), and the Collector learns it, so a plan document adds little
  when that dump works; it covers a dump that failed and the serials only
  a `by_id` link names.  An attached bko-holt document, and each event of
  an attached events file but `progress`, is learned with the dump's own
  key rules (`serial`, `wwid`, `label`, `hostname`); models are kept, as
  the summary says.
- **Decided:** `--strip-file` strings are replaced anywhere, inside words
  too, as other identifiers (`stripped1`...), never shown on the terminal;
  a line under 3 characters is left (a note says so); the flag is
  repeatable, and ignored under `--no-redact`, whose report replaces
  nothing.  `--no-redact`'s line takes each `Kind::plural` up to its
  parenthesis ("other identifiers").  A `--json` run whose arguments don't
  parse still records itself (no plan or status ran).  report-bug's re-run
  walks load's value flags, so `--snapshot --json` keeps its value.
  `ISSUES` changes the report hint text mode prints after a fatal error
  too, as this spec says ("together"): no test or rig reads it.
- **The demo** passes `--repo DEMO_REPO` (fixed: a typed address may hold
  a password) and `--password-file`, the password typed on its page or a
  fixed one when none was; it stops a run whose `start` doesn't say
  `commit` false and `dry_run` true (either left out included), or once a
  `cmd` comes without `would: true`.
- **The scenarios** are hand-written dry runs that pass the checker, three
  new (`demo-blocked`, `demo-refused`, `demo-stopped`).  Two parts no real
  dry run writes are kept so the screens can be seen: `demo-slow`'s
  progress and `demo-fail`'s failure.  Found: RT10j's plan to record
  `demo-fail` and `demo-slow` from `--commit` runs meets the demo's refusal
  of `commit: true`; those recordings can only be RT12's.
- **The checker** takes 0.2.6 as the first version that writes schema 1
  (bko-holt's version didn't change with RT10, so only `--version --json`
  tells a pre-RT10 one); a golden's `VERSION`, `GENERATED` and
  `PLAN_SHA256` stand-ins; `removable` null (no sysfs file).  Run on the
  built binary's own api, error, plan and status documents and a problems
  stream; a dry run's `would` stream needs root (as a user, `not_root`).
- Clippy runs only on Chopin (1.94; the farm's 1.85.1 has none): `-D
  warnings` fails on lints already there (29 in holt, 11 in bko-rescue,
  mostly `collapsible_if`), none in RT10h's or RT10i's lines.

### What RT10j found

Built 2026-11-24: `HT_VARIANT=json` in ht1.sh and ht1-bsd.sh (their
`# t2-only: json` blocks, `testvm/holttest1d/ht1-json.sh` the second pass,
`ht1-json.py` its checks, README "The --json rebuild"), and the fake's
scenarios recorded from it.  No holt change: bko-holt at 3289bc3 (built
for linux, freebsd, openbsd, illumos and haiku) passed every guest.
Tested by ht1-json-test.py, ht1-bsd-test.sh (78 cases), `t2 self-test`
(but test_gate's gate:holt row budget, which fails at 3289bc3 too), the
inputs of all 99 holt cells compared before and after (none moved), and
one whole run of each of the five, both runs, every check PASS: debian13-stack, freebsd15-geli,
openbsd8-crypt, omnios58, haiku6 (run rt10j2, on chopin, cinqcent,
copland, cage and czerny); a plain debian13 and freebsd15 with the new
drivers PASS as before (no json line).  bko-rescue's cargo test, demo-test.py
and pty-test.py on czerny, and holt_schema.py over the corpus, the
fixtures and every scenario (199 files), pass.

- **The Check settled.**  The OpenBSD softraid guest is
  `openbsd8-crypt`.  `debian13` is BIOS with no LUKS: the Debian 13 guest
  with LUKS and UEFI is `debian13-stack` (LUKS on md RAID, LVM, two
  disks, UEFI), which stood in.
- **Decided:**
  - The `--json` run is staged as the text run is, with its arguments
    and `--json`: before each stage its own `plan --json` (`ok`), then the
    stage with `--expect-plan` of that plan's hash, then `status --json`
    (the stage done, as the text run's check).  Before the stages,
    under `BKO_HOLT_NO_COMMIT=1`: `--version --json` (`no_commit`),
    `--commit --json` refused (exit 2, `no_commit`), the whole run's
    `plan --json`, and the dry run (`--through close --json`): ends 0,
    every command `would`, boot and close among them (J11), the same
    commands as the writing runs then ran, and the targets' and the
    decoy's qcow2 images (md5 on the host after a sync) unchanged.
  - "Its key files are the text run's": in both runs the passphrase file
    and the repository's password are copies in a 0700 directory of the
    rescuer (`/run/ht1-keys`, `ROOT/ht1-keys`), each 0600: the share's
    are 0644 on 9p, which J3's checks refuse, and the same path in both
    keeps the commands alike.  GELI's and softraid's (`/tmp/ht1-geli`,
    a 0700 tmpfs or mfs) passed as they were.  The targets are blank and
    the text run already gives `--erase` for each, so J19 asked for
    nothing more.
  - "The commands in the events must be the text run's": each command
    the events ran, rendered as `Cmd::shell` logs it (the archiver's
    `--json-progress --progress-interval 1s` as `--no-progress`; the wipe
    `keys_done` names, as the one line bko-holt logs for it), is in
    the text run's load.log in order (notes and read-backs not looked
    for), and the `--json` run's load.log is the text run's.
  - "The restored `/var/log/bko-holt` must be the text run's but its
    argv lines": read from the booted restored system; but also for the
    archiver's flag and the one status line the log keeps (What differs
    1 and 7), a private write by its size and SHA-256 (checked against
    the text log's text), the plan's notes, which only a text run logs
    (checked against the stage's plan document), and output that differs
    between any two runs, text against text too: dd's time and rate,
    settle's time, and umount-tree's lines naming the rescuer's own
    processes by pid and mount namespace.
  - "The judge's verdict must be the same": judge.py's DIFF lines and
    its count of differences (and judge.py fs's on Linux).  What it
    ignored, a boot's own fields, may differ: omnios58's text run ignored
    45 fields, its `--json` run 43, with 0 differences each.
  - No Test2 cell was a json one (two are since 2026-12-23: rescue-tui.md,
    "The +json cells"): the drivers' json lines are `# t2-only: json`
    blocks, the json files `kinds.linux/bsd.variants.json`'s harness in
    holt/spec.json (then not in `variants_run`) and in
    policy.unmapped_ignore, so no cell was re-keyed or made due.
- **Found, not fixed (for RT10o and RT12):** on OpenBSD the plan's hash
  changes after the partition stage.  The target's "kernel serial" there
  is its disklabel's DUID (`other/labelled.rs`: `RawDisk.serial` from
  `hw.disknames`), and the partition stage writes the disklabel, the
  source's DUID with it: openbsd8-crypt's whole-run plan before partition
  (a47ed4b4...) isn't the restore stage's plan of the same arguments
  after it (4af3f45e...), sd1's serial null then `52fcb0b7cd1d05e5`.
  RT12's flow (one plan, then one `--through close --commit
  --expect-plan` run) isn't touched: the run checks the hash before its
  first command.  A Resume that passed the first plan's hash to a later
  run would meet `plan_changed`, so it must re-plan there (or the hash
  leave a DUID out off Linux: "as the partition record reads them from
  sysfs" has no answer there; the user's call).  NetBSD reads its disks
  through the same code (untested); Linux, FreeBSD (geom's ident),
  illumos and Haiku kept one hash from partition to close.
- **The scenarios:** `demo` is debian13-stack's recorded dry run (108
  events, 92 commands; delay 0.05 as before, so demo-test sees the
  stages run), the demo's argv kept; demo-test's count and its broken-copy
  cases follow it, and its three `7-done` screens are re-blessed.  Each
  guest's whole run is `rec-GUEST` (18 calls: version, the refusal, the
  plan, the dry run, seven stages and their status documents; 1 MB in
  all), for RT12's tests; the checker reads them all.  `demo-fail` and
  `demo-slow` stay hand-written (the demo refuses `commit: true`).

**RT10j's review (2026-11-24).**  Re-run on the five (run rt10jr2,
openbsd8-crypt rt10jr3) with bko-holt built from main after RustAudit1's
commits, and slackware15 for a private write:

- **The `rec-*` scenarios replay now.**  As first recorded, the fake (first
  match wins) answered every `status --json` with the first stage's, and
  each stage's `--expect-plan` was a plan the recording left out, so a
  staged replay met exit 98 from the partition stage on.  `ht1-json.py
  record` keeps each stage's `plan --json` before it; the fake's
  `FAKE_BKO_HOLT_STATE` answers one argv in turn by each recording of it;
  `ht1-json.py replay` walks a scenario as a staging client would, each
  `--expect-plan` the hash of the plan just before, and record and
  ht1-json-test.py replay every one (26 calls each).  RT12's own flow (one
  plan, one `--through close --commit` run) and a real `failed` or
  `stopping` stream are still unrecorded: RT12's.
- **The decoy under `--json`:** the json pass maps it, without `--erase`,
  in the first target's place (`load ... --through close --json` under
  `BKO_HOLT_NO_COMMIT=1`): start, `problems` with its `not_blank`, `end` 4,
  no command, the images unchanged.  Each `rec-*` has it (`refuse-decoy`).
- **No PASS without the `--json` checks:** `HT_KEEP=1`, or a verify alone
  after a json pass that didn't pass, was a PASS with none of them run; a
  json run now FAILs unless `logs/json/rebuilt` (a rebuild phase) and
  `logs/json/verified` (a verify phase) are there.
- **logcmp** holds the json log to the archiver's last status line (no
  more status lines than archiver runs) and, given the writing runs'
  events, to a size-and-SHA-256 line for each write they mark `private`.
- **A holt bug, fixed** (`target::identity_on`): RustAudit1 HD2-04
  (a4e9714) named an off-Linux target in its partition record by the
  scan's serial, which on OpenBSD and NetBSD is the disklabel's DUID, the
  one the partition stage writes, so openbsd8-crypt's text run stopped at
  partition ("no record that load wrote it").  The record leaves the DUID
  out there, as before; the plan hash keeps it (the question above).

### What RT10k and RT10p found

Built 2026-11-25: `bko-holt stick --json` (`src/stick.rs`, a read-only FAT
reader `src/fatfs.rs`, `other::load::raw_disks` taken out of `scan` for
it) and `bko-holt recovery-words OUT --json` (`src/recoverycmd.rs`);
`stick` and `recovery` in the api document's `documents`, `stick` and
`recovery_words` in its `features`, the error code `out_unsafe`.  Tested
by unit tests (FAT16 images with long names, chains that loop or leave
the volume, every config and machine state, FreeBSD's root by its GEOM
label, illumos' marker scan and two sticks, the device names off Linux;
the recovery verdicts on BIP39's vector, OUT's checks), goldens in
`holt/tests/fixtures/stick-json` and `recovery-json`, `tests/json_cli.rs`
(both as programs, under `BKO_HOLT_NO_COMMIT` too), the gate's cargo test
and golden plans (110 plans, 0 differ) on cinqcent, and holt_schema.py
(the two documents added) over the corpus, the fixtures and every
scenario.  The fake answers `recovery-words` by the words on its stdin and
writes OUT as bko-holt does (its `stdin` and `out` files); the `stick-*`
scenarios are recorded by `testvm/rescue/record-stick.py` from a real
bko-holt on config partitions `stick/marker.py` made (256 MiB FAT16, as the
Linux image's) with machines put on by mtools, for RT11.

- **The Check settled:** `probe/fat.rs` reads boot sectors only; the
  directories and files are fatfs.rs's (FAT12, 16 and 32, long names by
  their checksum, every cluster and size checked, each read limited).
- **Decided here** (each in one place, for the user to change): exit 1
  when the config isn't `ok`; a fifth `config.state`, `unreadable` (not
  root, a disk that won't open); `config.dev` and `image` added;
  `password_hint`, `keyboard` and `time` read from system.json's top level
  (`stick.rs`'s `HINT_KEY`; the sections null until the backup tool
  writes them); at most 64 machines, 64 MiB a system.json, 4 KiB a field,
  16 KiB a section (`stick.rs`'s consts); a damaged copy that parses still
  names itself; recovery's `problem`, `expected`, `short` and `error`; at
  most 3 suggestions (`recoverycmd.rs`'s `SUGGEST_MAX`); without `--json`
  both commands refuse (no text form).
- **Found, not fixed (for RT11, RT12 and the backup tool's spec):**
  - *The layout's copy* (answered 2026-11-26: open question 8, "What
    stick --copy found").  "bko-rescue copies system.json to
    /run/bko-rescue/layout.json", but D11 put the FAT reading in bko-holt
    so bko-rescue needn't: it can mount `config.dev` read-only (it mounts
    it read-write for restore logs anyway) and copy the file, which then
    isn't the bytes bko-holt checksummed; or `stick` grows a `--copy
    INSTALL_ID OUT` that writes the checked bytes to a new private file.
    And `backotter-system` isn't a layout load takes (`format` `bko-holt`):
    how system.json carries the dump is the backup tool's to say.  RT12
    needs both answered.
  - *The recovery key screen's completion.*  The screen fills in a word
    after four letters and names a word that can't be on the list as it is
    typed: that needs BIP39's list in bko-rescue, which J21 kept in holt.
    The list isn't secret: `recovery-words --list` (the 2048 words on
    stdout), or `bip39-english.txt` taken by `include_str!` (D2 amended for
    a data file).  The check itself stays here.
  - *This computer off Linux.*  `here.dmi_uuid` is Linux's only, as the
    plan's: FreeBSD's and DragonFly's `kenv smbios.system.uuid`, NetBSD's
    `machdep.dmi.system-uuid`, OpenBSD's `hw.uuid` and illumos' `smbios
    -t 1` would give it; until then no row is "backed up from this
    computer" off Linux.
  - *The image boot-test* the Steps table names isn't run: no image has
    this bko-holt yet (the next image round's boot-test can run `bko-holt
    stick --json` in `stick/*/config-checks.sh` beside its checks).
    marker.py's partition with mtools' long names stood in.

### What the RT10k and RT10p review found

Reviewed 2026-11-25 (8003d22, 05e1a65); fixed in "review fixes for
RT10k+p":

- **Fixed:** `recovery-words --json` sets RLIMIT_CORE to 0 itself (it
  relied on bko-rescue's unit's LimitCORE), reads standard input through
  a copy of descriptor 0 into a buffer sized once (Stdin's own buffer and
  a growing Vec left copies of the words), and `near`'s copies of a typed
  word are wiped; a single word given as OUT is refused without being
  echoed.  `stick`: a machine directory not named by a UUID is left out
  (note `machines_not_install_ids`; a crafted `../../etc` reached
  `path`), a system.json without `machine.install_id` is `unreadable`,
  and a mismatched one is named only when it's a UUID (a 200 KB one made
  a 202 KB document); "this computer" ignores firmware placeholder UUIDs
  and is none when several rows match (`this_computer_ambiguous`);
  illumos' marker scan reads the serial and label at FAT32's offsets too
  (`fatfs::boot_ids`) and compares the label case aside, as
  `check_identity` does.  Tests: FAT12 and FAT32 images (a root chain,
  clusters past 65535), the directory and install-ID cases (golden
  `not-install-ids`), placeholders and two matches; holt_schema.py checks
  a machine's install_id is a UUID, its path under it, and at most one
  `this_computer`; the fake takes a word's first 4 letters or more as
  bko-holt does; a recorded `stick-two-here`.
- **Left:** the plan's `here.same_machine` has the same placeholder
  weakness (text mode's plan isn't touched by it; for RT12); the test
  image builders and samples stay compiled into the library, as
  json_cli.rs needs them (`#[doc(hidden)]`); open questions 8 and 9 (the
  layout's copy, the word list) block RT12 and RT11's Recovery key
  screen (8 answered 2026-11-26: "What stick --copy found").

### What stick --copy found

Built 2026-11-26 (open question 8, approved that day by the user): `bko-holt
stick --copy INSTALL_ID OUT --json` (`src/stick.rs`'s `copy_layout`; the
scan keeps the asked machine's system.json bytes as it judges them),
`stick_copy` in the api document's `documents` and `features`, six new
error codes, and load's refusal of a `backotter-system` document naming
`stick --copy`.  bko-rescue's layout comes from it (rescue-tui.md, "What
stick --copy changed").  Tested by unit tests (the machine asked for of
two, case aside; no such machine; two directories of one ID; a checksum
that doesn't match; no .sha256; not JSON; no layout; a layout that isn't a
document; one load refuses; the config missing, reformatted, not root; OUT
there already and in no directory; `--json` alone keeps no bytes), goldens
in `holt/tests/fixtures/stick-copy-json`, `tests/json_cli.rs` (as a program,
under `BKO_HOLT_NO_COMMIT` too; OUT's checks; load's plan of OUT the same as
of the dump itself, `--json` and text), holt_schema.py, and the gate on
cinqcent (cargo test 954 passed, 0 failed, 4 ignored; 110 golden plans, 0
differ; redact-corpus passed).  `testvm/rescue/record-stick.py` records `stick-layouts` (its
lovelace carries holt/tests/corpus/debian13-stack's dump; babbage none;
hopper a wrong checksum; and a machine not there) and stick-three's
`08-copy` (no layout).  OUT came out byte for byte the corpus dump.  Then
`real-dry-run.py` ran in debian13-stack's HoltTest rescuer on chopin with a
real stick image (marker.py's config partition on a loop device, its
medium at /cdrom): `stick --json` found it, `stick --copy` wrote the
share's layout byte for byte, the dry run would have run 92 commands, and
every disk and the stick image kept its md5.

- **Decided here** (defaults where the specs were open, each in one place):
  - system.json carries the dump whole, as its top-level `layout`
    (stick-config.md's system.json, where the backup tool's spec was
    open); OUT is that dump, printed as dump prints it.  Nothing in load,
    its text mode or report-bug changes: it is a dump.
  - The copy's own check is load's `Layout::from_json`; a layout it
    refuses is `layout_refused`, exit 1, and OUT isn't written.
  - Refusals after the arguments are exit 1 with the codes
    `config_not_ok`, `no_such_machine`, `two_machines`, `machine_not_ok`,
    `no_layout` and `copy_failed` (`jsonout.rs`'s `ErrorCode`).
  - The install ID is matched case aside (FAT keeps the case it was
    given); two directories that match are refused, not chosen between.
  - The document's fields: `install_id`, `path`, `out`, `bytes`,
    `sha256`, `system_sha256`.  No text form.
  - `load` given a system.json refuses it as before (`layout_refused`),
    its words now naming `stick --copy`.
- **Spec problems found (for the backup tool's spec):**
  - stick-config.md left `storage` and `boot` as the system description
    "with its own design doc", never written.  The dump has both, inside
    `layout`; the envelope's two stay placeholders.
  - A dump made with `--keep-luks-header` (Ubuntu Core's encrypted
    partitions always) needs its header files beside it ("load looks for
    them there"; `load --luks-header-dir`).  The stick carries none, so such
    a layout can't be restored from the stick's copy alone.  (Open
    question 12, built 2026-11-26: they are fetched from the backup.)
  - A system.json is read up to 64 MiB (`stick.rs`'s `SYSTEM_MAX`), a
    dump up to 1 GiB (`LAYOUT_MAX`), and the BSD images' config partition
    is 32 MiB: a large dump (ESP images) or several machines may not fit.
    (Open question 13, built 2026-11-26: 256 MiB on every image, and the
    backup tool's `room_check`.)
  - "Which copy wins" (the backup's own system.json when the repository is
    reached) isn't built: the stick's copy is the only layout bko-rescue
    has.
- **Review fixes** (2026-11-26, two reviews):
  - `stick --copy` reads only the asked machine's system.json; the other
    directories are counted, for `no_such_machine`'s words.  `stick
    --json` still reads them all (open question 13 on their size).
  - A layout that kept LUKS2 headers is `layout_refused`, said at the
    copy (open question 12).
  - `--copy`'s two values are never taken for the help.
  - `copy_failed` says "left as it is" when a file appeared at OUT
    after the check (O_EXCL), not "nothing left there".
  - The words on OUT: the same JSON as the checked bytes, printed again,
    not always the same bytes.
  - Open: where system.json carries the dump (question 10), the dump's
    schema in the marker (11), LUKS headers (12), room on the partition
    (13).
  - Not fixed, with why: the copy isn't tied to the scan the Machine
    screen showed (only the install ID is compared).  Both read the boot
    stick, and a stick swapped for another set up for the same machine
    in the middle of a session is unlikely.  A check would need
    `sequence` or `written` in the copy document.  A write that fails after OUT is made (zeroed and
    removed) has no test: it needs a full disk or an I/O error, and the
    code is recoverycmd's shared `write_new`.

### What the marker's dump_schemas built

Built 2026-11-26 (open question 11, approved that day by the user):

- bko-holt: `layout.rs`'s `DUMP_SCHEMAS` (`[1]`), which load's schema
  check now reads, and the api document's `dump_schemas`.  `stick --json`'s
  `image` gives the marker's `dump_schemas` (null when it has none).
- The write-time check: `stick.rs`'s `schema_warnings(marker, system)`,
  in the bko_holt library.  It gives `system_schema_unread` when
  system.json's schema isn't in the marker's `system_schemas`, and
  `dump_schema_unread` when `layout.schema` isn't in the marker's
  `dump_schemas`; each with words for the user.  The backup tool isn't
  built: this is the check it must call before each write, and it still
  writes after a warning (stick-config.md, "Is this stick good enough?").
  It has no command of its own; one comes with the backup tool if that
  isn't Rust.  Only a `layout` that is an object is a dump here (as for
  `stick --copy`, whose `no_layout` covers the rest), and only its
  `schema` is checked, not its `format`: load's `FORMATS` check refuses
  a foreign format at the restore (`layout_refused`).
- `marker.py --holt-api FILE` (required): the image's own `bko-holt
  --version --json`.  It refuses one with no `dump_schemas` (a bko-holt
  from before them), since that image would fail the boot check
  `dump-schemas`: refresh holt-bin first.  `--holt-api-unnamed-ok` takes
  it as reading dump schema 1; only `record-stick.py` passes it, for
  recordings of an older bko-holt.
- `build-backotter-layer.sh` runs the layer's bko-holt in its chroot
  (on a host of the layer's architecture) and writes
  `ubuntu-server-minimal.backotter.holt-api.json` beside the layer; it
  stops if that names no `dump_schemas`.  `make-img.sh` reads that file
  and runs nothing of the layer, so an arm64 image can still be made on
  an amd64 host (Chopin, as A4 did: Bigfoot has no mtools).  It checks
  the file's `platform.arch` is the image's.  A layer from before the file:
  make-img.sh runs its bko-holt, which needs a host of its architecture,
  and otherwise says to rebuild the layer.  `make-img-bsd.sh` runs
  `in/bko-holt` in the build VM, before the long assemble step.
  `record-stick.py` passes the bko-holt it records.
- Each platform's `checks.sh` has `dump-schemas`: the marker's list
  equals the running bko-holt's.  None on both sides passes only when the
  marker has no `dump_schemas` key: an image from before ae051fb, whose
  marker and bko-holt name none.  So the images in use today still pass
  ImgTest2All.  Linux, NetBSD and OpenBSD type it as one line;
  FreeBSD (`/tmp/bko-ds.sh`), DragonFly, illumos and Haiku (an arm of
  `/tmp/bko-checks.sh`) run it from a helper, so no typed line grows.
- **Defaults chosen** (each in one place): a marker or a bko-holt that
  names no dump schemas reads dump schema 1 only
  (`DUMP_SCHEMAS_UNNAMED` in `stick.rs` and `marker.py`; every bko-holt
  before this read only schema 1).  An image build refuses such a
  bko-holt (above).  `dump_schemas` in the api document and the marker is a
  list, like `system_schemas`.  The warning codes and words are
  `schema_warnings`'s.  The boot check passes none on both sides (an
  old image), and nothing else that differs.
- **Tested:** `stick.rs`'s unit tests (the marker's field, old markers,
  every warning and its words), the `stick-json` goldens re-blessed for
  the one new member, `jsonout.rs`'s and `tests/json_cli.rs`'s api
  checks, `testvm/test2/tests/test_marker.py` (marker.py's field, its
  fallback and refusals; every platform's boot check as `sh -c` runs it),
  `test_arm64_image.py` (make-img.sh with a bko-holt that prints its api
  document), holt_schema.py over the scenarios and goldens, and the holt
  gate on cinqcent (cargo test 956 passed, 0 failed, 4 ignored; 110
  golden plans, 0 differ; redact-corpus passed).
- **Not done:** no image was rebuilt.  The next image round must use a
  holt-bin with this bko-holt (img-refresh-holt.sh) so the marker's
  `dump_schemas` comes from bko-holt itself, and its boot tests then run
  `dump-schemas` on every platform.  Images built before it have no
  `dump_schemas`: `schema_warnings` reads them as `[1]`, and the boot
  check passes them as "marker none, bko-holt none".  The Linux layers
  must be rebuilt with this build-backotter-layer.sh (it writes the
  holt-api.json that make-img.sh reads); an arm64 layer's holt-api.json
  goes to the image host with its other inputs.
- **Review fixes** (2026-11-26, "holt, stick: review fixes for oq11"):
  make-img.sh no longer runs the layer's bko-holt (the layer's
  holt-api.json instead, above), so the arm64 image builds where A4
  built it; the boot check passes the images in use today; marker.py
  refuses a bko-holt with no `dump_schemas` at once, not at the boot
  test; the long check lines moved into helpers; a non-object `layout`
  gets no dump warning; load's refusal lists `DUMP_SCHEMAS`; a test ties
  dump's `SCHEMA` to `DUMP_SCHEMAS`; and a unit test pins
  `image.dump_schemas` as null for an old marker.
- **Spec problem:** `marker.py`'s `system_schemas` is still its own
  constant, not bko-holt's `stick.rs` `SYSTEM_SCHEMAS`.  The api document
  could carry both; left as it is.

### What the LUKS headers' fetch built

Built 2026-11-26 in 3100b25 (open question 12, approved that day by the user, the
recommendation):

- **Where they live:** in the backup, in the same snapshot as the system's
  files, at `/.bko-holt/luks-headers/FILE` (`luksfetch::REPO_DIR`), FILE
  the name dump gave each.  The snapshot doesn't hold them today: dump
  writes them to RAM (`/run/bko-holt/luks-headers`, or
  `--luks-header-dir`), never into a backup's tree, and HoltTest's
  uc24-fde and aeon runs copy them beside the layout in the share by hand.
  The backup tool must put them there (stick-config.md, "LUKS2 headers in
  the backup", steps 1 to 4); it isn't built.
- **bko-holt:** `bko-holt luks-headers LAYOUT DIR --repo REPO
  --password-file FILE [--snapshot ID] [--archiver PROGRAM] [--json]`
  (`src/luksfetch.rs`; "bko-holt-luks-headers").  bko-holt does the
  repository reads: it runs the archiver's `dump` of each file
  (`rawvol::dump_argv`, as load's raw volumes), checks it
  (`luksfetch::check_bytes`: size, then SHA-256; `luksfetch::entries`
  checks the list itself), and writes it to a new 0700 DIR, 0600 each.
  The same command is the backup tool's read-back of a new snapshot.
  `luks_headers` in the api's `documents` and `features`; two new error
  codes, `header_fetch_failed` and `header_mismatch`.
- **load:** the restore leaves `!/.bko-holt/luks-headers/**` out whenever
  the layout kept a header (its glob file, with its own `why`), so the
  backup's copies never land in the restored tree.  Since the review
  fixes, also `!/.bko-holt/luks-headers` and, with no raw volume under it,
  `!/.bko-holt` (below).  A missing header's
  problem now names `bko-holt luks-headers`.  `--luks-header-dir` is as it
  was.
- **stick --copy:** the interim refusal of a non-empty
  `storage.luks_headers` is gone.  The document has `luks_headers`, the
  count; a list that couldn't be fetched is still `layout_refused`.
- **bko-rescue:** rescue-tui.md, "What the LUKS headers' fetch changed".
- **Defaults chosen** (each in one place):
  - The path in the snapshot: `/.bko-holt/luks-headers/FILE`
    (`luksfetch::REPO_DIR`), the snapshot of the system itself, not a
    snapshot of its own.
  - The read: the archiver's `dump`, one file at a time, at most the
    dump's `bytes` plus one (`HEADER_MAX`, 256 MiB, without `bytes`).
  - DIR must be new (`recoverycmd::out_unsafe`), and any failure removes
    all of it; a layout that kept none gives an empty DIR, exit 0.
  - The document's fields: `layout`, `dir`, `snapshot`, `repo_dir`,
    `headers[]` (`device`, `label`, `file`, `path`, `from`, `bytes`,
    `sha256`).  `from` is what the archiver's dump was given.
  - bko-rescue's DIR: `h` in the session's directory (`layout::HEADERS_DIR`),
    its gauge's limit 600 s (`HEADERS_MS`).
  - The restore's exclusion only when the layout kept a header, so no
    other golden plan changes.
- **Tested:** `luksfetch.rs`'s unit tests (the list's checks, the size and
  SHA-256 check, the archiver's argv for rustic, a snapshot's subpath and
  restic, a fetch with a script archiver: 0700 and 0600, byte for byte;
  any failure leaving nothing; more than the dump kept; no archiver; none
  kept; rustic's and restic's error words), `stick.rs`'s (the count, a
  list that can't be fetched), `tests/json_cli.rs` (as a program, under
  `BKO_HOLT_NO_COMMIT`; uc24-fde's dump fetched, load's plan with DIR
  without a header problem and with the exclusion; every refusal), the
  stick-copy golden re-blessed for `luks_headers`, holt_schema.py, and the
  holt gate on cinqcent (cargo test 970 passed, 0 failed, 4 ignored; 110
  golden plans, 0 differ after the re-bless; redact-corpus passed).  One golden plan differs, uc24-fde,
  and is re-blessed on purpose: its restore stage now writes the glob file
  (`!/.bko-holt/luks-headers/**`) and passes `--glob-file` (7 lines of
  plan.txt, plan.json's restore commands).
- **Real proof:** `testvm/rescue/record-luks.py` on cinqcent, with this
  bko-holt and the farm's rustic-bko (0.12.0+backotter.4) and cryptsetup
  2.7.5: two LUKS2 test containers with uc24-fde's UUIDs, two backups of a
  tree holding their header backups at `/.bko-holt/luks-headers/`.  The
  newest snapshot's fetch wrote both headers (294912 bytes each) byte for
  byte, `cryptsetup luksDump` read each one's UUID; the older snapshot
  was `header_mismatch` and a wrong password `header_fetch_failed` (in
  rustic's words), nothing left; a restore with load's glob file brought
  back the tree without the headers.  That is the `luks-headers` scenario.
  No real uc24-fde round trip ran: HoltTest's json path doesn't run
  bko-rescue or a backup that holds the headers (its share holds them
  beside the layout), so a uc24-fde run would test nothing new here.
- **Not done:** the backup tool's part (stick-config.md's steps 1 to 4).
  No image was rebuilt: the next image round needs this bko-holt and this
  bko-rescue (holt-bin and rescue-bin), and nothing in the image build
  scripts changes.
- **Spec problems:**
  - "Which copy wins" isn't built, so the layout is always the stick's,
    the newest backup's.  Choosing an older snapshot whose headers
    differ is refused (`header_mismatch`), not restored with that
    snapshot's own layout and headers (open question 15).
  - HoltTest's kept-header runs (uc24-fde, aeon) still copy the headers
    beside the layout; they could be put in the backup at REPO_DIR and
    fetched, once a HoltTest json run goes through bko-rescue.
- **Review fixes** (2026-11-26, "holt, rescue, stick: review fixes for
  oq12"):
  - load's restore also leaves out `/.bko-holt/luks-headers` itself and,
    with no raw volume under it, `/.bko-holt`.  A rustic-bko glob leaves
    out only the path it names (`/**` only what is under it), so before
    this the restore made an empty `/.bko-holt/luks-headers` (0700) and
    `/.bko-holt` on the restored root.  Checked with rustic-bko
    0.12.0+backotter.4 on cinqcent, and by record-luks.py, which now lists
    directories too.  uc24-fde's golden plan is re-blessed for the two
    new lines.  judge.py tolerates a bare `.bko-holt/luks-headers`.
  - `luks-headers` in text mode with no `--password-file` leaves the
    archiver's standard error on the terminal, so restic-bko's password
    prompt shows (rustic-bko's goes to /dev/tty).
  - The read starts at most 1 MiB and grows by copying, each old copy
    zeroed; an allocation that fails is an error.  The error code comes
    from the kind of failure, not from words in the archiver's message.
    An archiver whose output couldn't be read is killed before the wait.
  - Images: marker.py refuses a bko-holt whose api `features` lack
    `luks_headers` (all platforms; build-backotter-layer.sh refuses it
    sooner on Linux).  No boot check: every image from before this would
    fail it, and marker.py already stops a new image without it.
  - The backup tool's staging of the headers (step 2) and older snapshots
    whose headers changed are open questions 14 and 15.
  - Tested: luksfetch's new unit tests (an old dump's big header read by
    growing, the cap, the code from the failure's kind, text mode's
    terminal standard error), json_cli (the three glob lines, restic's
    prompt shown), judge-test.py, test_marker.py and test_arm64_image.py,
    record-luks.py re-run on cinqcent (the `luks-headers` scenario
    re-recorded: a restore with load's glob file brought back `etc` and
    `etc/hostname` only), and the holt gate on cinqcent (cargo test 973
    passed, 0 failed, 4 ignored; 110 golden plans, 0 differ after
    uc24-fde's re-bless; redact-corpus passed).

### What room on the partition built

Built 2026-11-26 (open question 13, approved that day by the user, the
recommendation):

- **Images:** every image's config partition is 256 MiB, as the Linux
  image's was.  marker.py's `CONFIG_MIB` is 256 (it was 32, the BSDs',
  illumos' and Haiku's); make-img.sh passed 256 already.  Each `build.sh`
  that sizes the partition itself has the new size: DragonFly, Haiku,
  illumos and NetBSD `CONFIG_SECTORS=524288`, OpenBSD `CFG_SIZE=524288`
  (its root now starts at `CFG_START + CFG_SIZE`, 559104, 1 MiB aligned).
  FreeBSD's mkimg takes config.img's own size.  DragonFly and illumos now
  check config.img's size too, as the others did, and illumos' read-back
  compares all of it (`count` was 32 MiB).  Still FAT16 (it reaches
  2 GiB).  The boot checks read the size from the marker, so they need no
  change.
- **bko-holt:** `stick.rs`'s `room_check(marker, len, room)`, in the
  bko_holt library beside `schema_warnings`: the check the backup tool
  calls before it writes a machine's system.json (stick-config.md, "Room on
  the partition").  `Room` is what the mounted partition says (free bytes,
  cluster, the machine's system.json and system.prev.json sizes, each
  restore log's size).  It refuses `system_too_big` (over `SYSTEM_MAX`)
  and `stick_full` (the file and its `.sha256` can't be written), and
  warns `stick_room_short` (the machine's logs wouldn't fit after it).
  Each code has words for the user.  No command: the backup tool calls the
  function, as for `schema_warnings`; one comes with it if it isn't Rust.
- **Defaults chosen** (each in one place, `stick.rs`):
  - The logs' room is 11 logs of 2 MiB (`LOGS_KEPT` + 1 of `LOG_MAX`),
    22 MiB, less what the logs take now: bko-rescue copies the new log
    before it removes the oldest (`report.rs`), so 20 MiB isn't enough at
    that moment.  It is never less than one more log (and the folder's
    cluster when there is none): under a wrong clock more than 10 may be
    there, none goes, and the next log still needs its own 2 MiB (open
    question 26).  `LOG_MAX` and `LOGS_KEPT` copy bko-rescue's
    `LOG_GZ_MAX` and `LOGS_KEPT` (no shared crate); test_marker.py checks
    they agree.
  - The write as "How it writes" does it: the new file goes down while the
    old two stand (so the old prev's room doesn't count for it), then the
    old prev and its `.sha256` go.  Files count in whole clusters, each
    `.sha256` as one.  A `cluster` of 0 counts bytes.
  - A refusal leaves the stick as it was and the backup still succeeds
    (its own system.json is written first); a warning is written through,
    as the schema warnings are.  (Open question 16 changed what the stick
    holds after a refusal: "What the stick holds after a refused write
    built".)
  - A system.json the partition can't take is refused (`stick_full`),
    where the approved text said "warns": that write would fail anyway,
    and refusing first keeps the old copy whole.  This changes the
    approved behaviour; what the stick then holds is open question 16.
  - `SYSTEM_MAX` is this bko-holt's.  The marker doesn't say what an
    image's bko-holt reads; they are the same today.
  - `CONFIG_BYTES` (256 MiB) only decides whether the words say to write a
    newer image.
- **Tested:** `stick.rs`'s unit test `write_time_room_check` (each
  refusal and warning and its words, `SYSTEM_MAX` and a byte over, the
  write's order, the old prev freed only with a current file, cluster
  rounding of files and logs, ten logs present, a 0 cluster),
  `testvm/test2/tests/test_marker.py` (marker.py's 256 MiB marker and
  config.img; every build script's size equal to marker.py's; OpenBSD's
  alignment; bko-holt's and bko-rescue's log constants; 11 tests, OK on
  the Mac and on cinqcent), a real marker.py run on cinqcent (config.img
  268435456 bytes, FAT16, 4096-byte clusters, 65467 of them; fsck.fat
  clean), and the holt gate on cinqcent (cargo test 974 passed, 0 failed,
  4 ignored; 110 golden plans, 0 differ; redact-corpus passed).
- **Not done:** no image was rebuilt.  The next image round makes every
  image's partition 256 MiB: each image grows by 224 MiB (mostly zeros;
  the BSDs, illumos and Haiku), and its boot tests should show the marker's
  `sectors` 524288 and pass config-partition and config-rw.  Images in
  use keep 32 MiB, and `room_check` names that in its words.  The backup
  tool's call of `room_check` isn't built.  The image round should also
  check that OpenBSD boots from its moved root, that each build VM has
  room for the bigger config.img and image.img (FreeBSD's running builder
  most), that a RAM-root image reads a system.json near 64 MiB, and how
  long `stick --json` takes on one BSD image with a full 256 MiB
  partition (bko-rescue gives it `HOLT_MS`, 60 s).
- **Review fixes** ("holt, stick: review fixes for oq13"):
  - `Room` gained `folder`, `prev_sum`, `others`, and `logs` is None when
    `restore-logs/` isn't there.  A new machine's folder and its first
    `restore-logs/` each count a cluster; the old prev's `.sha256` is
    freed only when it is there.  A check that passed could otherwise
    leave a system.json with no `.sha256` (`checksum_missing`).
  - `stick_full`'s words give the room the failing step has: the free
    room while the old two stand, or the room once the oldest goes.
  - Sizes print to 0.1 MiB, room rounded down and need up, so "64.0 MiB,
    over the 64.0 MiB" can't happen.
  - The words say to write a newer image by its size (256 MiB), not by
    a date, and to remove other machines' folders only when there are
    some.
  - fatfs reads a run of adjacent clusters at once (up to 1 MiB), not a
    cluster at a time: on a BSD's or illumos' raw device a 64 MiB
    system.json was 16384 reads.  `stick --json` reads every machine's
    file, so this matters most there.  Not timed on an image yet.
  - Tested: `write_time_room_check` (folders, `prev_sum`, a first
    `restore-logs/`, each refusal's words, the rounding, `others`),
    fatfs's `adjacent_clusters_are_read_at_once`; the holt gate on
    cinqcent (cargo test 975 passed, 0 failed, 4 ignored; 110 golden
    plans, 0 differ; redact-corpus passed); test_marker.py 11 OK.
- **Spec problems:**
  - "warns when the partition can't hold it and its machine's 20 MiB of
    logs" is short by one log at the moment bko-rescue writes the
    eleventh; built as 22 MiB (above).
  - `SYSTEM_MAX` isn't in the marker, so a later bko-holt that reads less
    (or more) than an image's can't be told from the marker alone.
  - `stick --json` still reads every machine's system.json, one at a
    time: up to 256 MiB in all now, bounded by the partition, against
    bko-rescue's 60 s `HOLT_MS` (fatfs now reads them in 1 MiB runs).
  - bko-rescue keeps a log as `.log` where there is no gzip, uncapped by
    `LOG_GZ_MAX` (up to 32 MiB): the 22 MiB don't cover it.  Every image
    has gzip.

### What the stick holds after a refused write built

Built 2026-11-26 as far as it can be before the backup tool (open question
16, approved that day by the user, the recommendation):

- **bko-holt:** `stick.rs`'s `stick_write(marker, system, len, room)`, in
  the bko_holt library beside `room_check`: the backup tool's whole
  decision for one machine, as data.  `Whole { warnings }` when
  `room_check` takes the file.  Else `WithoutLayout { body, refused,
  warnings, text }`: `body` is the bytes to write in its place, system.json
  without `layout` and with `layout_left_out` (`without_layout`), when
  `room_check` takes those.  Else `RemoveOld { refused, bare, text }`:
  write nothing and remove the machine's older copies.  `text` is the
  words to say.  stick-config.md's "Room on the partition" says what the
  tool does with each.
- `room_check`'s `StickRefusal` now has the reason (`text`) and the
  remedy (`remedy`) apart, and no outcome: "nothing is written, and the
  stick keeps the copy it had" is no longer true.  `stick_room_short`'s
  words are as they were.
- `stick --copy`'s `no_layout` reads `layout_left_out` (only its two
  codes, and `bytes` when it is a number) and says why the layout isn't
  there, that the backup holds it, and that this stick can't restore the
  machine's disks until it comes from the backup.  Without
  `layout_left_out` the words are as they were.  The error code is the
  same, so no schema changed.
- **bko-rescue:** `layout_file` says whether bko-holt's refusal was
  `no_layout` (`layout::NoLayout`).  Then the Disks screen's problem says
  why (each backup records the layout; this stick holds no copy, and this
  bko-rescue can't take it from the backup yet) and what to do: restore
  with another stick that holds the layout; and, if bko-holt's words say
  the stick had no room, make room on this stick or write a newer image
  while the machine still runs, then back up again.  Every other reason (a typed address, a bad checksum) keeps the
  general words.  The title is as it was, so no golden screen changed.
- **Defaults chosen** (each in one place):
  - The member is `layout_left_out`, `{"code", "bytes"}` (`stick.rs`'s
    `LAYOUT_LEFT_OUT_KEY`), in the stick's copy only.
  - `body` is printed by `Value::pretty`, so its size is known before the
    check; the tool writes those bytes as they are (`stick_write`).
  - `RemoveOld` removes `system.json`, `system.prev.json`, their
    `.sha256` files and a `system.json.new`, then the folder only when
    nothing else is in it: `restore-logs/` stay (`StickWrite`'s doc).
  - After `WithoutLayout`, `system.prev.json` may keep an older layout.
    Nothing reads it at restore time, so it can't be planned onto disks.
  - The error code stays `no_layout`; the words carry the reason.
  - The words say "bko-rescue can't do yet" for the fetch from the backup
    (open question 15).  They change when that is built.  (Built in
    134286f: bko-holt's `no_layout` words stay; bko-rescue's say a newer
    backup holds the layout when the snapshot was asked and holds none.
    `stick_write`'s words changed in the review fixes for open questions
    18 and 19: the backup keeps the whole file, and bko-rescue reads the
    layout from it at restore time.)
- **Tested:** `stick.rs`'s `write_time_stick_write` (each answer and its
  words, `body` without `layout` and with `layout_left_out`, the backup's
  location kept, the edge where `body` just fits or doesn't, a new machine
  with nothing to remove, a second `without_layout` replacing the member)
  and `copy_refuses_what_it_cant_take` (the two codes' words, an unknown
  code and a size that isn't a number not repeated; golden
  `stick-copy-json/layout-left-out.json`, new); `write_time_room_check`
  with the reasons and remedies apart.  bko-rescue's
  `a_layout_bko_holt_wont_copy_is_said_in_its_words` (stick-three's
  recorded `no_layout` gets the new words) and
  `a_layout_the_backup_tool_left_out_is_said_plainly` (the left-out words;
  `machine_not_ok` keeps the general words).  The holt gate on cinqcent:
  cargo test 976 passed, 0 failed, 4 ignored; 110 golden plans, 0 differ;
  redact-corpus passed.  bko-rescue on czerny (Rust 1.85.1): cargo build
  without warnings, cargo test 287 + 15 passed, abi/check.sh ok (49
  facts, 9 symbols), pty-test.py 0 failed, demo-test.py 383 ok, app-test.py
  0 failed, holt_schema.py 411 checked, 0 problems.  demo-test.py's first
  run had 1 failure, not captured; three runs after it had none.
- **Review fixes** ("holt, rescue: review fixes for oq16"):
  - `stick_write` checked `body` only beside the older copies, then
    removed them anyway.  Now, when `body` doesn't fit beside them, it
    checks again with them gone (their files and the old prev's
    `.sha256` freed, in clusters; the old system.json's `.sha256` isn't
    in `Room`, so it isn't counted).  If `body` fits then, the answer is
    `WithoutLayout` with `remove_old`: remove them first, then write
    `body`.  `RemoveOld` is only left when even that fails.  Whether the
    whole file should be tried there first is open question 19 (built
    since, 547cec4: it is).
  - The words name only the copies that are there (system.json,
    system.prev.json, or both).
  - `stick --copy` doesn't say a size for a `system_too_big` at or under
    `SYSTEM_MAX` (only a hand-made file has one).
  - bko-rescue's what-to-do offers room only "if bko-holt's words say
    the stick had no room": `no_layout` also covers `system_too_big` and
    a system.json with no `layout` at all, and bko-rescue sees only the
    code.  Giving the reason as data is open question 18.
  - stick-config.md: "Room on the partition" opens with `stick_write`;
    the schema check takes `body` after `WithoutLayout` and nothing after
    `RemoveOld`; the removals end "fsync the directory as step 2 does,
    then unmount"; getting back to the whole file can take two backups.
  - Tested: `write_time_stick_write` (the removal first, its words and
    warnings, the edge where only the removal makes room, a lone
    system.prev.json named alone, `RemoveOld` naming a lone system.json,
    `schema_warnings` of `body` with no dump warning),
    `copy_refuses_what_it_cant_take` (a `system_too_big` under the
    limit), and bko-rescue's two no-layout tests (the conditional room
    words, a 70 MiB file left out).  The holt gate on cinqcent: cargo test
    976 passed, 0 failed, 4 ignored; 110 golden plans, 0 differ;
    redact-corpus passed.  bko-rescue on czerny (Rust 1.85.1): cargo build
    without warnings, cargo test 287 + 15 passed, abi/check.sh ok (49
    facts, 9 symbols), pty-test.py and app-test.py 0 failed, demo-test.py
    three runs of 383 ok, 0 failed (logs kept; the first build's one
    failure isn't reproduced), holt_schema.py 411 checked, 0 problems.
- **Waits on the backup tool:** calling `stick_write`, writing `body` and
  its `.sha256`, the removals of `RemoveOld` and of `remove_old`, and the
  schema check of what it writes.  bko-rescue's fetch of the layout from
  the backup is open question 15's (built since, 134286f).
- **Spec problems:**
  - `stick --json` doesn't say a machine has no layout, so bko-rescue says
    it only on Disks, after the password and the snapshot.  A `layout`
    field in each row would let the first screen say it.  Built since:
    open question 18, 547cec4.
  - After `RemoveOld` with `restore-logs/` left, `stick --json` lists the
    folder as `unreadable` ("system.json is missing").  The words are
    true, but they read as damage.

### Bug reports on the stick built

Built 2026-11-26 as far as it can be before the backup tool (open question
17, approved that day by the user, the recommendation):

- **bko-rescue:** `report.rs` keeps the 5 newest reports
  (`REPORTS_KEPT`) in `backotter/reports`, each `bko-report-STAMP.txt`
  with its `bko-report-STAMP-UNREDACTED.txt` as one pair.  With the
  partition mounted, a save reads the room by statvfs on the mount point,
  lists the folder, names the pairs beyond the newest five
  (`reports_to_remove`), and checks the room (`report_room`).  It refuses
  a file over `REPORT_MAX` (64 MiB), one that doesn't fit beside the old
  pairs, and one whose save would leave the partition under
  `REPORT_ROOM_MIN`: `LOG_GZ_MAX` x (`LOGS_KEPT` + 1), 22 MiB, holt's
  `LOG_MAX` x (`LOGS_KEPT` + 1).  Then it copies, removes the older pairs
  and syncs the folder.  A refused report stays in RAM; "Report saved"
  says why and to copy the older reports off the stick on another
  computer.  When older pairs went, it says how many.  When both reports
  were made and one wasn't saved, it now says why too.  Restore logs are
  saved as before.
- **The FFI:** `ffi.rs`'s `free_room` calls statvfs into an 8 KiB buffer
  and reads only `f_frsize` and `f_bavail`, at each family's offsets
  (8 and 32; FreeBSD 64 and 0; NetBSD 16 and 48).  NetBSD links
  `__statvfs90`.  `abi.c` and `check.sh` check the two offsets, their
  sizes and that the struct fits the buffer (`room statvfs`, passed to the
  C side as `BKO_STATVFS_BUF`), and the symbol.
- **bko-holt:** `stick.rs` has bko-rescue's `REPORTS_KEPT` and `REPORT_MAX`
  (test_marker.py checks they match report.rs, and that `REPORT_ROOM_MIN`
  is made of the log constants).  `Room` gained `reports`, each report's
  size.  `room_check`'s words name copying the reports off, with the room
  they take, only when there are some; "old bug reports can go" is gone
  from the plain words.  `room_check` keeps no room for reports to come:
  bko-rescue's floor keeps them out of the logs' room.
- **Defaults chosen** (each in one place):
  - The room a save leaves counts the pairs it removes after the copy as
    freed; the file must fit beside them first (`report_room`'s doc).
  - The pair just written always stays, even when the clock made its
    stamp older than the others' (`reports_to_remove`'s doc).  Since
    open question 20 (17df585b) nothing else goes then either.
  - Only names of the two forms count and go; other files in
    `backotter/reports` stay (`report_stamp`).
  - When statvfs fails, the copy goes ahead, as before the check: refusing
    would keep every report off the stick there (`save_report`'s doc).
  - A file over 64 MiB isn't copied (it was cut off before;
    `REPORT_MAX`'s doc).
  - `room_check` reserves nothing for reports (stick.rs's
    `REPORTS_KEPT` doc); its words give their room rounded up.
- **Commits:** dda939d (bko-rescue, test_marker.py).  The bko-holt half
  (stick.rs) rode along in ebf88e9, another session's lint commit, whose
  message says "No code change": it was staged with that session's
  files.  Its stick.rs diff is this change alone.
- **Tested:** stick.rs's `write_time_room_check` (the remedy with
  reports alone, with other folders and an older image, their room in
  clusters rounded up) and `write_time_stick_write` (the plain words).
  bko-rescue's `report_names`, `the_five_newest_pairs_stay` (a twin joins
  its pair, a clock that makes the new one oldest, many pairs),
  `the_room_a_save_leaves` (a first folder, the removal counted, the fit
  beside them, the cap, a 0 cluster), `a_report_is_saved_then_the_oldest_go`
  (on real files: refused leaves all, then one pair goes), and the app's
  `a_report_keeps_the_five_newest_pairs` (golden `app-report-saved-pruned`,
  new) and `a_report_that_would_leave_under_22_mib_stays_in_ram` (the
  edge a byte apart, a full stick, statvfs failing); ffi.rs's
  `statvfs_reads_the_room`.  The holt gate on cinqcent: cargo test 976
  passed, 0 failed, 4 ignored; 110 golden plans, 0 differ; redact-corpus
  passed.  bko-rescue on czerny (Rust 1.85.1): cargo build without
  warnings, cargo test 294 + 15 passed, abi/check.sh ok (54 facts, 10
  symbols), pty-test.py 117 ok, 0 failed, demo-test.py 383 ok, 0 failed,
  app-test.py 311 ok, 0 failed, holt_schema.py 411 checked, 0 problems.
  test_marker.py 11 OK on the Mac.  The header test in each build guest
  (build-holt.sh `HOLT_CRATE=rescue`): FreeBSD 14.5 54 facts, OpenBSD 8.0
  57, NetBSD 11.1 54, DragonFly 6.4 54, illumos (OmniOS) 51, Haiku beta6
  56, each with 10 symbols, all ok.  A first demo-test.py run had 2
  failures, not captured, while macOS `._` files were in the copied tree;
  with them removed, two runs had none.  A first NetBSD build on cinqcent had no `cc` (no build
  image there); on copland's it passed.
- **Waits on the backup tool:** filling `Room.reports` (the sizes of
  `backotter/reports/bko-report-*.txt`) and saying `room_check`'s words.
- **Spec problems:**
  - "5 pairs, each up to its cap" is 640 MiB at 64 MiB a file, more than
    the 256 MiB partition.  No reserve can hold that; the 22 MiB floor is
    what keeps the logs' room, and reports may fill the rest.
  - The floor is 22 MiB in bytes.  `room_check`'s need is in clusters,
    with one more for a first `restore-logs/`: a cluster apart on a new
    machine.
  - The floor doesn't count what the machine's logs hold already, as the
    approved text says.  A stick with ten logs needs only one more log's
    room.
  - A stick with more than five pairs from before this build loses all but
    the newest five at its next save, without asking.
  - The folder's own clusters aren't counted: each name in
    `backotter/reports` takes folder room.  The review measured it on a
    real FAT32 loop mount (256 MiB, 512 B clusters): 200 long names took
    45 clusters, about 22 KiB.  That is a cluster or two a save, far
    below the floor.
- **Review fixes** (0c7180d, "rescue: review fixes for oq17"):
  - The refusal words name the older reports to copy off only when there
    are some (a report other than the new one's own pair).  Else they say
    to copy files not needed off the partition.
  - The words say "the restore logs need 22.0 MiB there", not "a restore
    needs it for its log": 22 MiB is 11 logs' room.
  - A folder that can't be listed doesn't stop a save: the copy goes ahead
    unchecked and nothing is removed, as when statvfs fails.  An entry
    that can't be read is left out of the count and not removed.
  - When both reports fail for different reasons, both reasons show.
  - `copy_in`'s too-big words give the file's size, not the 64 MiB read.
  - `free_room`: a 0 `f_frsize` is the room unread (the copy goes ahead);
    an `f_bavail` over i64::MAX (a negative count cast, OpenBSD's FFS
    past its reserve) is 0 free; a 32-bit build reads no room.
  - stick-config.md: `Room.reports` counts exactly the two name forms
    bko-rescue keeps, and the backup tool never removes reports.
    rescue-screens.md's open question 9 is marked settled.
  - Declined: a clock-proof order of reports (none exists on FAT: file
    times come from the same clock; open question 20 asks); room_check's
    remedy keeping "free room on the stick's config partition" beside
    the named ways (open question 13's approved words: "else");
    counting the folder's clusters (above).
  - Tested on czerny (Rust 1.85.1): cargo build without warnings, cargo
    test 298 + 15 passed (new: `the_room_words_name_old_reports_only_when_there_are_some`,
    `a_folder_that_cant_be_listed_doesnt_stop_the_save`,
    `a_file_over_the_cap_is_refused_with_its_size`,
    `both_reasons_show_when_both_saves_fail`, and `room_of`'s cases in
    `statvfs_reads_the_room`), abi/check.sh ok (54 facts, 10 symbols),
    pty-test.py 117 ok, demo-test.py 383 ok, app-test.py 311 ok, 0
    failed each, holt_schema.py 411 checked, 0 problems.  test_marker.py
    11 OK on the Mac.  No holt code changed, so no holt gate; the header
    test in the BSD, illumos and Haiku guests wasn't rerun (no C fact
    changed).

### What a wrong clock and the newest reports built

Built 2026-12-07 (open question 20, approved 2026-11-26 by the user, the
recommendation), 17df585b, "rescue: a report under a wrong clock removes
nothing (open question 20)".  Nothing of it waits on the backup tool.

- **bko-rescue:** `reports_to_remove` in `report.rs` compares the new
  stamp with every other pair's (its own twin left out).  When one is
  later, it removes nothing and gives back the latest stamp.  Stamps are
  fixed-width digits, so by name is by time.  `save_report` then returns
  `Pruned { removed: 0, clock: Some((new, latest)) }`.  The floor check
  counts nothing as freed, so the 22 MiB floor still holds.
- **"Report saved":** after where the report is, `reports_clock` says
  the latest stamp, this one's, that a clock looks wrong (this
  computer's, or the one that saved that report), "So the older reports
  stayed", and to copy reports off the stick on another computer before
  it fills.  Said once when the twin is saved too.
- **The floor's refusal:** it now says to copy "the other reports" off,
  not "the older reports": under a wrong clock the others may be stamped
  later.  When there are none, it still says files not needed.
- **A pair from the future** stops the removal for every later save,
  until it is copied off.  Each save then says the clock words, with the
  future stamp, so the user can find it.  Once it is gone, the next save
  removes the oldest pairs down to five again.
- **bko-holt:** `stick.rs`'s `REPORTS_KEPT` and `Room.reports` docs say
  there may be more than 5 pairs under a wrong clock.  No code changed.
  `room_check` already counts every report it finds; its words don't
  speak of pruning.
- **Defaults chosen** (each in one place):
  - The clock words show whenever another pair is later, even with fewer
    than 5 pairs, when nothing would have gone anyway
    (`reports_to_remove`'s doc).
  - A refused save (room short) says only the room words, not the clock
    words: copying reports off fixes both (`save_report`'s comment).
  - The stamps are shown as `YYYY-MM-DD HH:MM:SS`, UTC (`stamp_words`).
  - "Other reports", not "older", in the refusal (`report_room_way`'s
    doc in `strings.rs`).
- **Tested** on czerny (Rust 1.85.1), from a private tree: cargo build
  without warnings; cargo test 309 + 2 + 5 + 2 + 6 passed, 0 failed (new:
  `a_wrong_clock_removes_nothing`, `a_wrong_clock_keeps_every_report_and_the_floor`,
  the clock words in `both_reasons_show_when_both_saves_fail`, and the
  app's `a_report_under_a_wrong_clock_removes_nothing`, golden
  `app-report-saved-clock`, new; no other golden changed); abi/check.sh
  ok (54 facts, 10 symbols); pty-test.py 117 ok, demo-test.py 383 ok,
  app-test.py 348 ok, 0 failed each; holt_schema.py 443 checked over
  testvm/rescue/scenarios and 22 over holt/tests/fixtures, 0 problems.
  test_marker.py 12 OK on the Mac.
- **Not run:** the holt gate (only doc comments changed in stick.rs);
  the header test in the BSD, illumos and Haiku guests (no C fact
  changed).
- **Spec problems:**
  - A report saved under a dead clock (2000) is the oldest by stamp, so
    the next save under a right clock removes it first, though it was
    made later.  The approved text allows it; no order on FAT avoids it.
  - Under a future pair, reports only pile up until the 22 MiB floor
    refuses the next save.  That is the approved design: the words say
    to copy reports off.
  - A clock set ahead (2099) saving onto 5 real pairs is later than all
    of them, so the oldest real pair goes at once, with no clock words.
    The next save under a right clock says them, with the 2099 stamp.
    Only network time could tell a clock that is ahead; the approved
    text allows this (found in review).
- **Waits on a release round:** no image or rescue-bin set carries this
  bko-rescue.  A later round must build rescue-bin and the images with
  it.
- **Review fixes** (2026-12-07, "rescue, holt, docs: review fixes for
  oq20"):
  - The clock words mark this report's stamp as UTC too.  Golden
    `app-report-saved-clock` re-blessed for that one change.
  - `REPORTS_KEPT`'s doc in `stick.rs`: the clock sentence moved after
    "So reports never take the room a machine's logs need".
  - rescue-tui.md's open question 17 bullet and stick-config.md's "5
    newest" lines now match: "the other reports", and more than 5 pairs
    under a wrong clock.
  - Declined: changing "So the older reports stayed" when fewer than 5
    pairs were there.  The words are the approved text, and they are
    true in real time: a report saved under a dead clock was made after
    the ones on the stick.
  - Listed, not fixed (pre-existing, low): a pair stamped the same second
    as the new one counts as its twin, and `copy_in`'s `create_new`
    then fails with a raw "File exists" (two dead-clock machines saving
    in the same second after boot); the report stays in RAM.  And
    restore logs under a wrong clock: open question 26.

### What a wrong clock and the restore logs built

Built 2026-12-07 (open question 26, approved 2026-12-07 by the user, the
recommendation), 9fb733ea, "rescue: a restore log under a wrong clock
removes none (open question 26)".  Nothing of it waits on the backup tool
but the room check's warning, which only the backup tool's write shows.

- **bko-rescue:** `restore::logs_to_remove` takes the names in the
  machine's `restore-logs/` and the new log's.  When another log's stamp
  isn't earlier than the new one's, none go, and the latest stamp comes
  back.  Else the others beyond the newest `LOGS_KEPT` - 1 go, by stamp.
  The new log is never among them.  `prune` removes them and returns a
  `Pruned` (report.rs's, now shared): how many went, or the two stamps.
  `save_to_stick_dir` returns it, and `LogAt::Stick` keeps the stamps as
  `clock`.
- **Done and Failure:** with `clock`, the log words are "The log is on the
  stick, in lovelace's folder.  A clock looks wrong: another log there is
  stamped 2026-12-10 09:00:00 UTC, later than this one (2026-11-23
  14:26:30 UTC), so none was removed.  If that time is still to come,
  copy that log off."  On Failure they take the path's place.  The new
  log's stamp names its file.  When the screen's text would pass the
  box's 17 rows, `fit_log` takes "The log is on the stick, in lovelace's
  folder.  A clock looks wrong, so no old log was removed." instead, and
  else the first sentence alone: the screen's last line (Done's "Remove
  the stick") is never cut for the clock's words (review fixes).
- **A log from the future** stops the removal for every later restore,
  until it is copied off.  Each end screen then says the clock words, with
  the future stamp.  Once it is gone, the next log removes the oldest down
  to 10 again.
- **bko-holt:** `stick.rs`'s `room_check` warned of nothing once a
  machine's logs took more than 11 x 2 MiB, though the next log still
  needs its own 2 MiB.  It now keeps room for at least that one (and the
  folder's cluster when there is none).  Nothing changes with 10 or fewer.
  `LOGS_KEPT`'s doc says there may be more under a wrong clock.
- **Defaults chosen** (each in one place):
  - The clock words show whenever another log is as late or later, even
    with fewer than 10 logs, when nothing would have gone anyway
    (`logs_to_remove`'s doc).
  - A log of the same second (a `.log` beside a `.log.gz`, or two dead
    clocks) counts as not earlier: none go, and the words say "the same
    second as this one" (`logs_to_remove`'s doc, `logs_clock`).
  - The clock words replace the path on Failure (Done never shows it),
    and are shorter than the reports' (`logs_clock`'s doc in
    `strings.rs`).  The long words, the short ones, the first sentence:
    the first that fits (`fit_log`'s doc in `restore.rs`).
  - The stamps are shown as `YYYY-MM-DD HH:MM:SS`, UTC (report.rs's
    `stamp_words`, now shared).
- **Tested** on czerny (Rust 1.85.1), from a private tree: cargo build
  without warnings; cargo test 328 + 2 + 5 + 2 + 6 passed, 0 failed (new:
  `a_wrong_clock_removes_no_log`, `a_wrong_clock_keeps_the_log_just_written`,
  `only_the_newest_logs_are_kept` now checks what `prune` returns; the
  app's `a_failed_restore_under_a_wrong_clock_keeps_its_log`, golden
  `app-failure-log-clock`, new, and
  `a_restore_under_a_right_clock_removes_the_oldest_log`; no other golden
  changed); abi/check.sh ok (54 facts, 10 symbols); pty-test.py 117 ok,
  demo-test.py 383 ok, app-test.py 364 ok, 0 failed each;
  holt_schema.py 554 checked over testvm/rescue/scenarios and 35 over
  holt/tests/fixtures, 0 problems.  The holt gate on cinqcent, from a
  private tree under cmp-run.sh --reserve 2 4 (WEAR_TAG oq26:holt):
  cargo-test 1417 passed, 0 failed (`write_time_room_check` gained the 12
  logs case); golden-plans 122 planned, 0 differ; redact-corpus ok;
  redact-raw skipped (no raw dumps).
- **Not run:** the header test in the BSD, illumos and Haiku guests (no C
  fact changed).
- **Spec problems:**
  - A message's text past its 17 rows is cut, not scrolled.  The path and
    the clock words together fit Failure's box only with a short error
    and no attached note.  So the clock words take the path's place.  The
    path to the machine's folder is then not on the screen; the folder is
    named by install id, not hostname.
  - A clock set ahead (2099) writing onto 10 real logs is later than all of
    them, so the oldest real log goes at once, with no clock words.  The
    next restore under a right clock says them.  As for reports.
  - A log under a dead clock (2000) is the oldest by stamp, so the next
    log under a right clock removes it first once there are 10 others.  As
    for reports.  Whether to keep it: open question 45.
  - Two restores ending in the same second give the same name:
    `copy_in`'s `create_new` fails with "File exists", and the log stays
    in RAM with that reason.  Two dead clocks do it, and so does a "Try
    again" that fails again within the second, under any clock.  Nothing
    on the stick is lost.  Pre-existing, not fixed (the reports' same case
    was listed in open question 20's review).
- **Review fixes** (2026-12-07, 67bf0283, "rescue: review fixes for
  oq26"):
  - Done showed the long clock words after its one log sentence.  With
    the passphrase line and a TPM2 or FIDO2 token's note, its text was 18
    rows and the box's 17th, "Remove the stick, then press Enter to
    restart into lovelace.", was cut.  A long hostname did the same on
    Failure with a 3-line error and the attached note.  Now `log_words`
    gives the words longest first and `fit_log` takes the first that
    fits (above).  On a line Ui, which cuts nothing, the long words
    always show.
  - "copy old ones off" was wrong for a log from the future: copying off
    the oldest real logs never lets removal go on.  The words now say to
    copy off the later log if its time is still to come.
  - `prune` counts only files (a folder with a log's name is no log) and
    only the removals that worked.
  - stick-config.md's "Room on the partition" now gives `room_check`'s
    floor of one more log.
  - Tested on czerny (Rust 1.85.1), from a private tree: cargo build
    without warnings; cargo test 331 + 2 + 5 + 2 + 6 passed, 0 failed
    (new: `a_full_done_under_a_wrong_clock_still_says_to_remove_the_stick`
    with golden `app-done-log-clock`,
    `the_end_screen_takes_the_longest_log_words_that_fit`,
    `a_folder_named_as_a_log_is_no_log`; golden `app-failure-log-clock`
    re-blessed for the new words; no other golden changed); abi/check.sh
    ok (54 facts, 10 symbols); pty-test.py 117 ok, demo-test.py 383 ok
    (holt_schema 554 scenarios and 142 golden documents, 0 problems),
    app-test.py 364 ok, 0 failed each.  bko-holt's change is a rewrapped
    doc comment only: its gate wasn't run again.
- **Waits on a release round:** no image or rescue-bin set carries this
  bko-rescue, nor holt-bin this bko-holt.  A later round must build both
  and the images with them.
- **Waits on the backup tool:** `room_check`'s warning reaches a user only
  through the backup tool's `stick_write`, which isn't built.  The new
  layout (backup-store.md) keeps each machine's `restore-logs/` beside its
  `repo`: nothing here changes with it.

### What the snapshot's own layout built

Built 2026-11-26 as far as it can be before the backup tool (open question
15, approved that day by the user, the recommendation; 134286f):

- **Where it is:** every snapshot the backup tool makes holds the
  machine's system.json at `/.bko-holt/system.json`
  (`snaplayout::SYSTEM_PATH`), beside `/.bko-holt/luks-headers`, staged
  with the headers in open question 14's staging root.  stick-config.md
  says what the backup tool must do ("Which copy wins").
- **bko-holt:** `bko-holt snapshot-layout OUT --repo REPO --password-file
  FILE [--snapshot ID] [--install-id ID] [--archiver PROGRAM] --json`
  (`src/snaplayout.rs`, "bko-holt-snapshot-layout").  Chosen over
  extending `luks-headers` (`--layout-from-snapshot`): one command, one
  file, one document, as `stick --copy` writes one; the headers' fetch
  stays its own call, against the layout it writes.  It reuses
  `luksfetch`'s `Fetch` (new `argv_path`) and `run_dump` (now
  `pub(crate)`; `DumpFailed::Fetch` keeps the archiver's own line apart,
  for `says_missing`).  The api document lists `snapshot_layout` in
  `documents` and `features`; three new error codes: `no_system_json`,
  `system_fetch_failed`, `system_refused`.
- **load:** the restore leaves `/.bko-holt/system.json` out of every
  tree, and `/.bko-holt` when no raw volume is under it (a glob leaves
  out the one path it names, so the file needs its own).  With nothing
  else left out they are two `--glob` arguments, so no glob file is
  written and no command is added; else they are lines of the glob file,
  after the rest (uc24-fde's now four lines).  The glob file's comment
  names "the backup tool's own files".  A snapshot without them matches
  nothing.  record-snaplayout.py checked both forms with rustic-bko
  0.12.0+backotter.4: only `etc` and `etc/hostname` came back.
- **bko-rescue:** `layout.rs`'s `layout_file` asks the chosen snapshot
  first, every snapshot, newest included, under a gauge ("Reading this
  backup's layout", `SNAP_MS` 300 s), with the chosen machine's install
  ID (none for a typed address).  It takes the document only from exit
  0, of the api's version, the snapshot asked, that machine, and `bytes`
  the file's size.  Then `header_dir` fetches the headers from the same
  snapshot against that layout.  `no_system_json` alone falls back to
  the stick's copy, as before; every other failure is a problem screen
  ("this backup's layout couldn't be read": Try again, Back, Report), never
  the fallback.  The layout is per snapshot now: `forget_disks` (another
  snapshot or machine) wipes it with the headers.  A `header_mismatch`
  on the stick's copy says so and to choose the newest backup; on the
  snapshot's own it says to try again or report.  A stick with no layout
  for a backup that holds none says a newer backup holds it.
- **Defaults chosen** (each in one place):
  - Every snapshot is asked, the newest too (`layout.rs`'s module doc).
    The approved text asked only for an older one; but the stick's copy is
    the newest backup the stick was plugged in for, which is often older
    than the newest backup, so only the snapshot's own is surely its
    layout (restore fidelity first).
  - A bko-holt whose api `documents` lacks `snapshot_layout` isn't asked
    (`mod.rs`'s `api`): the stick's copy, as before.  So every recorded
    scenario from an older bko-holt is unchanged.  marker.py refuses such
    a bko-holt in an image, so a stick never ships one.
  - `--install-id` is optional (`snaplayout.rs`'s `Ask`): a typed address
    has no machine on the stick, and its snapshot's own layout is still
    the backup's.
  - No `.sha256` in the snapshot: the repository authenticates its files.
  - The cap is `LAYOUT_MAX` plus `SYSTEM_MAX` (`SNAPSHOT_SYSTEM_MAX`,
    1088 MiB): the backup's copy has no stick to fit.
  - "No such file" is told only by the archivers' recorded words
    (`says_missing`); words it doesn't know are `system_fetch_failed`, so
    a changed archiver stops on a problem screen, never on the wrong
    layout.
- **Recorded:** `record-snaplayout.py` on cinqcent, a bko-holt built
  from this tree and rustic-bko 0.12.0+backotter.4, four backups of
  lovelace staged with `--as-path /`: the `snapshot-layout` scenario
  (the older and the newest snapshot's own layouts, the older one's
  headers fetched against it, a backup from before, another machine, a
  wrong password; recorded.txt).  The newest layout against the older
  snapshot is still `header_mismatch`, as before.
- **Tested:** holt's gate on cinqcent (holt-test.sh: cargo-test 0,
  golden-plans 0 with 110 plans of 98 dumps, 0 differ, 0 break an
  invariant after the re-bless, redact-corpus 0).  New tests:
  `snaplayout.rs`'s five (the archivers' words, the layout written, a
  snapshot without one told apart, the checks as the stick's, a SUBPATH),
  the goldens `snapshot-layout-json/ok` and `no-system-json`, and
  `json_cli`'s `snapshot_layout_writes_the_snapshots_own_layout`.
  bko-rescue on czerny (Rust 1.85.1): cargo build without warnings, cargo
  test 301 + 15 passed (new: `an_older_backup_plans_from_its_own_layout_and_headers`,
  `a_backup_without_its_own_layout_uses_the_sticks`,
  `a_snapshot_layout_that_cant_be_had_stops_on_disks`), abi/check.sh ok
  (54 facts, 10 symbols), pty-test.py, demo-test.py and app-test.py 0
  failed (new: `test_disks_older_backup`), holt_schema.py over the
  scenarios, holt's fixtures and corpus 535 checked, 0 problems.
- **Goldens re-blessed on purpose:** every plan's restore gains the two
  `--glob` arguments, or its glob file `!/.bko-holt/system.json` (and
  `!/.bko-holt` where it wasn't yet) and the comment's words; with them
  each plan's hash.  Nothing else changed in them (checked line by line).
- **Waits on the backup tool:** staging `/.bko-holt/system.json` in every
  snapshot (open question 14's staging root, for every machine), and its
  read-back: `snapshot-layout` on the snapshot it just made, with its
  install ID, as `luks-headers` is its headers' read-back.
- **Spec problems:**
  - stick-config.md's order said system.json goes into the backup "first"
    and, in "LUKS2 headers in the backup", only after the read-back
    (step 4).  It goes in the snapshot with the rest; only the stick's
    copy waits for the read-backs.  stick-config.md now says so.
  - An image built before 134286f restores system.json onto the target
    (open question 21).
  - Pre-existing, found here: restic-bko takes neither `--repository` nor
    `--no-progress` (it has `--repo` and `--quiet`), so every restic-bko
    argv holt builds (load's restore, `luks-headers`, `snapshot-layout`)
    fails at once.  Not fixed: rustic-bko is the default and what
    bko-rescue runs.  The review adds: restic-bko has no `--glob` either
    (it has `--exclude` and `--exclude-file`), so a fix of its flags must
    also translate load's globs.
- **Review fixes** (2026-11-26, "holt, rescue: review fixes for oq15"):
  - load's restore leaves the kept headers' copies out of every tree,
    whatever the layout given kept (`!/.bko-holt/luks-headers/**` and
    `!/.bko-holt/luks-headers` beside `!/.bko-holt/system.json` and
    `!/.bko-holt`).  Before, a layout without `luks_headers` (the stick's
    copy on the `no_system_json` fallback, or one given by hand) let a
    snapshot's header copies, key material, land on the restored root.
    With nothing else left out they are four `--glob` arguments (uc24-fde's
    too: no glob file now); else lines of the glob file.  The 110 golden
    plans and every `plan.json` re-blessed for that alone (checked: the
    only changed lines are the two globs, the comment's words, and
    uc24-fde's glob file becoming arguments).
  - Without `--repo`, load's note says to leave out `/.bko-holt` (the
    backup tool's own files, the headers' copies key material) when
    restoring by hand.
  - `snapshot-layout` takes the dumped path from the argv it built
    (`dumped_path`), not by splitting `from`, so a SUBPATH with a space or
    a colon is still told apart.  In text mode with no `--password-file`
    the archiver's words go to the terminal unread; the line now says to
    read them, and its USAGE says only they tell a missing file there.
  - The archivers' words: record-snaplayout.py now records rustic-bko's
    second one (`08-headers-only`: a backup that kept headers but no
    system.json, "Node `system.json` not found in tree.") and, given a
    restic-bko, restic's for both (its dump run by hand: `Fatal: cannot
    dump file: path "/.bko-holt" not found in snapshot`, and the same for
    `/.bko-holt/system.json`).  `says_missing`'s comment names where each
    came from.  Recorded on chopin.
  - Load's globs change nothing else in a restore: the recording restores
    a richer tree (modes, setuid, sticky, a hard link, a symbolic link, a
    FIFO, an empty directory, set times, `.bko-holtx`, `etc/.bko-holt`)
    with the four `--glob` arguments and without any: the same 14 paths.
    It found, pre-existing and with or without globs: rustic-bko sets
    neither the mode nor the time of the restore's target root from the
    snapshot's root (0750 backed up, 0755 and the restore's time
    restored).  Not fixed here.
  - bko-rescue: Disks says where the layout came from.  The backup's own,
    when the stick's copy differs (`stick --copy` into `stick-layout.json`,
    compared as JSON, wiped): "This backup's disk layout differs from the
    stick's copy; the backup's is used." (rescue-screens.md's line, not
    built before).  The stick's copy for a backup that holds none: "This
    backup holds no disk layout of its own (it was made before backups
    kept one): the stick's copy is used, written ..." (stick-config.md's
    step 3).  A mismatch's words say the backup holds none only when it
    was asked (`layout_none_in_backup`); with a bko-holt that can't ask,
    they say so instead.  An install ID bko-rescue can't pass no longer
    reads as bko-holt's answer: the stick's copy's own words say it.
    `SNAP_MS` is 30 minutes (was 300 s): the archiver loads the whole
    index first, and the gauge's Back stops it sooner.
  - Declined: a way on with the stick's copy when `snapshot-layout`
    fails (restore fidelity first: the stick's copy may be another
    layout); empty `/.bko-holt` and `/.bko-holt/raw` coming back with raw
    volumes (pre-existing, Qubes only, no file in them).
  - New: open question 22 (a snapshot whose read-back failed).
  - Tested: holt's gate on chopin (cargo-test 0, golden-plans 0 with 110
    plans of 98 dumps, 0 differ, 0 break an invariant after the re-bless,
    redact-corpus 0); new unit tests `the_path_dumped_is_the_archivers`
    and `unread_words_say_so`.  bko-rescue on czerny (Rust 1.85.1): cargo
    build without warnings, cargo test 302 + 15 passed, abi/check.sh ok
    (54 facts, 10 symbols), pty-test.py, demo-test.py and app-test.py 0
    failed, holt_schema.py 536 checked, 0 problems.  No screen golden
    changed.  Not run: a HoltTest or real-guest round trip of a guest
    whose restore had no glob before (debian13 ext4, a FreeBSD ZFS guest),
    which the review asks for before the next CarpetBeater.

### What the staging root built

Built 2026-11-26 as far as it can be before the backup tool (open question
14, approved that day by the user, the recommendation; 289e231, and
"rescue, holt-json, stick-config: review fixes for oq14", below).  It is
the backup tool's part, and the backup tool isn't built.  So what is
built is a reference script and its proof; stick-config.md's "LUKS2
headers in the backup", step 2, says exactly what the tool must do, with
its defaults (the staging path, the tmpfs's size and modes), for both
archivers.  Nothing in bko-holt or bko-rescue changed: they read what the
staging makes, as built for open questions 12 and 15.

- **stage-backup.sh** (`testvm/rescue/`): `stage-backup.sh [--fs PATH]...
  [--bind SRC DEST]... [--headers DIR] [--system-json FILE] [--stage DIR]
  [--as-path P] -- ARCHIVER ARGS... backup [OPTIONS]`, as root, on Linux.
  It enters a mount namespace of its own (and checks it is in one),
  mounts the tmpfs, binds each file system read-only at its path, the
  root's top entries one by one, the headers and system.json under
  `/.bko-holt`, then runs the archiver.  (It ran it with `exec`; since
  the review fixes, below, as its child, then stops what is left in the
  namespace, and takes `--exclude`.)  It tells the archiver by what it
  says it is (rustic-bko's `--version`, restic-bko's `version`) and
  refuses `-x`, `--one-file-system` and the archiver's own `--as-path`.
- **restic-bko:** no `--as-path` in restic or our fork, so it backs up
  `.` from inside S: restic puts S's entries at the tree's top.  The
  snapshot's `paths` is S's (`/run/bko-holt/stage/root`), fixed, so the
  parent is found.  A chroot into S was rejected: the archiver and all it
  needs to reach the repository would be in the snapshot.
- **stage-test.py** (`testvm/rescue/`, root, in RAM, its own namespace):
  a small system (a root whose top holds directories, a file hard-linked
  into usr/bin, a relative and a dangling symbolic link, a FIFO, a sparse
  file, a hidden file; set modes, owners, times and a user xattr; /home
  and /boot/efi mounted on it and backed up, /scratch mounted and not; a
  read-only view of the root) and two test headers (random bytes of
  uc24-fde's names) with a system.json whose layout has their sizes and
  SHA-256.  Run 2026-11-26 on cinqcent (kernel 7.2.12, util-linux 2.41.5,
  rustic 0.12.0+backotter.4, restic 0.20.0+backotter.1, bko-holt 0.2.6
  from 11cedac's tree), PASS, `stage-recorded.txt`.  For each archiver:
  - four backups (writable root, again, read-only root, `--as-path
    /sub`): each time the source's 29 paths kept type, mode, owner, size,
    mtime, ctime, inode and contents, the root's own included; no
    `/.bko-holt` was made in it; no mount was left in the caller's
    namespace.  The second found the first as its parent.
  - restored whole (rustic-bko's by rustic-bko, restic-bko's by
    restic-bko): the system's 27 paths (type, mode, owner, size, mtime,
    contents, link targets, user xattrs, the hard link) and `/.bko-holt`'s
    5, the two headers and system.json byte for byte.  /scratch came back
    empty, and the file under the /home mount point didn't come back.
  - restored by rustic-bko with load's four `--glob` arguments: the 27
    paths alone.
  - `bko-holt snapshot-layout` and `luks-headers` of the writable, the
    read-only and the `ID:/sub` snapshots: exit 0, the layout's JSON and
    both headers byte for byte (0600).  For restic-bko's repository they
    ran rustic-bko, as bko-rescue does, and restic-bko's own `dump` of
    the three files matched, by hand.
  - refused: `-x` (exit 2); a stage whose parent is on disk (exit 1,
    nothing made); a bind under the read-only root with no mount point
    there (exit 1).
- **Spec problems:**
  - The approved text binds every file system "at its own path".  The
    root's own path is S itself, and a bind there hides S's tmpfs, so
    `/.bko-holt` has nowhere to go.  The root is bound inside the tmpfs
    instead, and its top entries one by one.  A top-level symbolic link
    can't be bound, so it is copied: its ctime and inode number aren't
    the system's (no archiver restores a ctime; a hard-linked symbolic
    link at the top would lose its link, which no system known has).
  - restic-bko's snapshot `paths` isn't `/` but S's path.  Both
    archivers' absolute excludes see S's path, not the system's (the
    review found rustic-bko's `--glob` does too, below).  The backup tool
    must write its excludes so.
  - Neither archiver may get `--one-file-system`: the binds are what
    choose the file systems.
  - The read-backs can't run restic-bko: bko-holt's restic-bko argv is
    wrong (pre-existing, "What the snapshot's own layout built").  They
    run rustic-bko on a restic-bko backup too (stick-config.md, step 3).
  - Mount namespaces are Linux only, and open question 15 puts
    system.json in every machine's snapshot: open question 23.
- **Waits on the backup tool:** its staging (the script's steps, in the
  tool), its choice of the file systems to bind (from the dump), its
  excludes under restic-bko, its read-backs, and everything after them.
- **Not run:** a real system's root (a small tree in RAM only); a real
  root file system of ext4, XFS, btrfs (subvolumes) or ZFS (datasets)
  behind the binds; ACLs, SELinux labels and file flags through a bind
  (a bind shows the same inode, so they should be the source's; not
  checked) or on a copied symbolic link; Ubuntu Core's read-only base
  snap; a second host.  holt's gate and bko-rescue's tests: no code of
  theirs changed.  (The default `/run/bko-holt/stage` ran in the review
  fixes' run, below.)

**The review's fixes** ("rescue, holt-json, stick-config: review fixes
for oq14"; stick-config.md's step 2 now says each):

- **The default stage path failed on a normal boot** (both reviews).  The
  script checked the stage's parent, `/run/bko-holt`, before anything
  made it, so every run without `--stage` on a machine with no dump in
  that boot refused.  Now the nearest of the stage and its parents that
  is there must be in RAM, and the missing ones are made 0700.
- **rustic-bko's `--glob` sees S's path too** (both reviews; the spec
  said it of restic-bko alone).  rustic_core matches its overrides while
  it walks S, before `--as-path`.  So `--glob '!/swapfile'` left out
  nothing.  The script now takes `--exclude /PATTERN` (a system path) and
  gives each archiver `TOP/PATTERN` (`--glob '!TOP/...'`, `--exclude
  TOP/...`), and refuses an absolute `--glob` or `--exclude` after `--`.
- **A stray namespace marker** (both reviews).  A
  `BKO_STAGE_PARENT_NS` of any other value skipped `unshare`, and then
  the script made `/` private in the system's own namespace.  The marker
  is now the script's PID (`BKO_STAGE_UNSHARED`; `unshare` execs it in
  the same process), so a stray one is another number and it unshares
  anyway.  Then it checks it is in neither init's namespace nor its
  caller's.
- **A copied symbolic link could lose its SELinux label** (both
  reviews).  `cp -a` says nothing when it can't keep an xattr or a
  label.  Now `cp -P --preserve=mode,ownership,timestamps,xattr`, plus
  `context` where SELinux is on (named, so a failure is an error), then
  both links' `getfattr -h -d -m -` must match.
- **What the archiver leaves outlived it** (review 1).  An ssh
  ControlMaster kept the namespace and its read-only binds alive, so a
  `cryptsetup close` after the backup was busy.  The archiver now runs as
  the script's child (parent-death signal SIGTERM; the script's TERM and
  HUP passed on).  After it, every process left in the namespace gets
  TERM, then KILL, and the stage is unmounted.  The exit status is still
  the archiver's.  Only a SIGKILL of the script itself can leave some.
- **An automount that expired** (review 1, plausible).  Each SRC is now
  walked into before `unshare`, and a bind that still finds autofs is
  refused.
- **restic-bko's SUBPATH snapshots shared the whole system's `paths`**
  (both reviews).  So a SUBPATH backup took the whole system's snapshot
  as its parent, and `forget` grouped them together.  restic-bko now
  backs up P's relative path from S (`backup sub`): the tree is the same,
  and `paths` is S/P's, one of its own.  No tag or `--group-by` needed.
  A machine's first staged restic-bko backup after unstaged ones reads
  every file once; stick-config.md says so.
- **The argument checks** (both reviews): `-x` in a bundle (`-vx`) and
  `--one-file-system=...` are refused, and so is a command with no
  `backup`.  Under restic-bko, a relative ARCHIVER is made absolute and a
  relative path option (`--password-file`, a local `--repo`, the
  `RESTIC_*_FILE` variables) is refused.  A rustic profile's
  `one-file-system` isn't seen; the read-back catches it (the binds under
  `/.bko-holt` are left out).
- **`--help`** printed the whole script; it prints the usage.  The header
  says it needs GNU coreutils and util-linux (it is a farm host's
  reference, not a guest's).
- **S's mode** is said once: 0755 until the root's is given it.
- **Declined:** a check that the caller gave no source of its own after
  `--`: which words are option values depends on each archiver's
  options, and a stray source fails loudly (the read-backs).  Patterns
  in an exclude file or a rustic profile aren't checked; the spec says
  they see S's path.
- **Open question 23** now says what a restic-bko machine off Linux does.
- **Run** 2026-11-26 on cinqcent (as before, bko-holt from a4b9ac5's
  tree), PASS, `stage-recorded.txt`.  New checks, each archiver:
  - a second `--as-path /sub` backup finds the first `sub` as its parent.
    restic-bko's `paths` is `S/root/sub`, rustic-bko's `["/sub"]`.
    Restored whole, only `sub` is at the top, holding the system's tree
    without the two excludes.
  - the default stage, on a fresh tmpfs at `/run` (in the test's
    namespace) with no `/run/bko-holt`: `/run/bko-holt` is made 0700.
    ARCHIVER was given relative. `--exclude /swapfile --exclude /srv` left
    out the file, the directory and what is in it, restored whole and as
    load restores it (25 of the 28 paths).
  - a wrapper archiver that leaves a `setsid sleep` behind: it is gone
    when the script exits.  A stray `BKO_STAGE_UNSHARED=1` still
    unshared.
  - the `bin` link's `trusted.bko` xattr came through the copy (checked)
    and both archivers' restores.
  - refused: `-vx`, `--one-file-system=true`, an absolute `--glob` and
    `--exclude=` after `--`, no `backup`, a relative `--password-file`
    for restic-bko (exit 2 each); a stage whose missing parents' nearest
    is on disk (exit 1, nothing made); the marker set to the script's own
    PID with no namespace (exit 1, no mount).  `--help` gives the 5
    usage lines.
  - SIGTERM to the script while the archiver runs: passed on, exit 143,
    nothing left.
  - shellcheck: clean.
- **Still not run:** SELinux (`--preserve=context` and a label on a
  copied link: cinqcent has no SELinux); an automount; a SIGKILL of the
  script; the rest of the earlier "Not run" list.

### What why a stick holds no layout built

Built 2026-11-26 (open question 18, approved that day by the user, the
recommendation; 547cec4):

- **bko-holt:** each machine row of `stick --json` has `layout`
  (`stick.rs`'s `layout_row`), as "bko-holt-stick" says: `present`,
  `left_out` with the checked `code` and `bytes`, or `none`; null when
  the file couldn't be judged.  `left_out_checked` is the one check of
  `layout_left_out`, used by the row and by `stick --copy`'s `no_layout`
  words, so the two never disagree.  The schema stays 1: a new member,
  which readers skip.
- **bko-rescue:** `stick.rs` reads the member into `OnStick` (`Present`,
  `LeftOut { code, bytes }`, `None`, `Unknown` for a missing or unknown
  one).  When a machine is chosen whose row is `left_out` or `none`, the
  Machine screen shows "No disk layout on this stick" before the
  password: why (the row's code, and its size), what the backup gives
  (with a bko-holt that reads a snapshot's own layout, the chosen backup's
  is read; else this stick can't restore the machine's disks), and the
  advice for that code alone.  Go on goes to the password; Back stays on
  Machine.  The Disks screen's `no_layout` problem gives the same advice
  in place of "if bko-holt's words say the stick had no room".  A row
  without the member (an older bko-holt) says nothing, and Disks keeps
  the old words.
- **Defaults chosen** (each in one place):
  - The member is an object, `{"state", "code", "bytes"}`, not a bare
    string beside a second member (`stick.rs`'s `layout_row`).
  - `present` means only that `layout` is an object.  The layout isn't
    passed to load's `Layout::from_json` for every machine: `stick --copy`
    does that for the one chosen (`stick.rs`'s module doc).
  - An unknown code is passed on as null, and its bytes as null too
    (`stick.rs`'s `left_out_checked`).
  - A `layout` that isn't an object, with or without `layout_left_out`,
    is `none`, as `stick --copy` names it (`layout_row`).
  - A machine without a layout can still be chosen: the backup may hold
    its own (open question 15).  The notice informs; it blocks nothing
    (`mod.rs`'s `no_layout_notice`).
  - The advice: `stick_full`, make room or write a newer image, then back
    up again; `system_too_big`, no stick can hold it; `none`, back up
    again with this stick plugged in; an unknown code, none
    (`stick.rs`'s `Machine::no_layout`, the words in `strings.rs`).
- **Recorded:** `stick-left-out` by `record-stick.py` (new
  `stick-left-out` stick, and SCENARIO names to record only some) from a
  bko-holt built from this tree, on chopin: lovelace present, babbage
  `stick_full` (20 MiB), hopper `system_too_big` (70 MiB), turing none,
  and `stick --copy` of the three.  `stick-invalid/05-stick-layout-code`
  is wrong on purpose (a `present` row with a code).
- **Tested:** `stick.rs`'s `each_machine_says_whether_it_carries_a_layout`
  (each state, each code, a size at the limit, an unknown code, a
  `layout` that isn't a document, a file that isn't JSON; golden
  `stick-json/layouts.json`, new; the copy's words agree with the row);
  the stick-json goldens three, failing and not-install-ids re-blessed on
  purpose for the new member alone (checked: no other line changed).
  bko-rescue's `a_machine_whose_stick_holds_no_layout_is_said_before_the_password`
  and `disks_gives_the_advice_for_the_reason_the_stick_said`, and
  app-test.py's `test_machine_no_layout` (golden
  `app-machine-no-layout.utf8-colour`, new).  holt_schema.py checks the
  member (`Opt`: recordings from before don't carry it).  The holt gate
  on chopin: cargo test 985 passed, 0 failed, 4 ignored; 110 golden plans
  of 98 dumps, 0 differ; redact-corpus passed.  bko-rescue on czerny
  (Rust 1.85.1): cargo build without warnings, cargo test 304 + 15
  passed, abi/check.sh ok (54 facts, 10 symbols), pty-test.py 117 ok,
  demo-test.py 383 ok, app-test.py 347 ok, each 0 failed;
  holt_schema.py over the scenarios, holt's fixtures and corpus 543
  checked, 0 problems.
- **Waits on the backup tool:** nothing new.  It must write
  `layout_left_out` as `without_layout` does (one of the two codes, the
  whole file's size as an integer), or the row says less.
- **Waits on a release round:** images and their bko-holt and bko-rescue
  get the member and the notice at their next build.  Until then a stick
  says it only on Disks, as before.
- **Spec problems:** none found.  Not run: a real stick.

### What the whole file first built

Built 2026-11-26 as far as it can be before the backup tool (open question
19, approved that day by the user, the recommendation; 547cec4):

- **bko-holt:** `stick_write`, where the machine's older copies would go
  (not even `body` fits beside them), now tries the whole file with them
  gone first: `Whole { warnings, remove_old: true, text }`.  Then `body`
  (`WithoutLayout` with `remove_old`), then `RemoveOld`.  `Whole` gained
  `remove_old` and `text` (empty without the removal).  A file over
  `SYSTEM_MAX` is never written whole.
- **Defaults chosen:** the words for `Whole` with `remove_old` say why the
  whole file and `body` didn't fit beside the copies, which copies are
  removed, and that the stick keeps the layout (`stick.rs`'s
  `stick_write`).
- **Tested:** `write_time_stick_write`: the exact edge with both copies
  (10 MiB fits once 10 MiB + 4096 are freed, 10 MiB + 1 is `body`), the
  same edge in free room with one copy (4096 free is the whole file, 4095
  `body`), `body` beside the copies still before the whole file without
  them, and a `system_too_big` never whole.  The gate as above.
- **Waits on the backup tool:** calling `stick_write`, and for `Whole`
  with `remove_old`, removing the older copies (the folder stays), fsync,
  then writing the whole file as "How it writes" says.
- **Spec problems:** the approved order keeps `body` beside the older
  copies before the whole file without them.  Then the stick gets no
  layout though the whole file would fit, only to keep a
  system.prev.json nothing reads.  New: open question 24.

### What open question 47 built

Built 2026-12-08 (open question 47, approved 2026-12-08 by the user, the
recommendation; db8ebd35 and "holt-json, rescue-tui, rescue-screens:
open question 47 built").  bko-rescue only: the dump's `prompts` (open
question 34) already lists a container twice when GRUB opens it and the
initramfs asks again, each entry with its layout.  Nothing waits on the
backup tool.

- **The warning:** a new passphrase whose key is asked at start-up
  prompts of different layouts (`At::Differ`) is checked when it is
  typed, once the two fields match and its length is right.  If it has a
  character on other keys in two of those layouts, a screen "Keys that
  differ at start-up" names those characters and offers < Type another >
  (the focus) or < Keep this one >.  Type another clears the fields and
  says so.  Keep this one takes it.  It is never refused.  The
  passphrase line stays as built.
- **The pairs:** plain US against de, at or ch
  (`keyboard::moved_chars`; the layouts `strings::layout_moves` names,
  and a test keeps the two together).  Variants that move no key a US
  character is on count as their base: de and at plain, `nodeadkeys`,
  `deadacute`, `deadgraveacute`, `sundeadkeys`; ch plain,
  `de_nodeadkeys`, `de_sundeadkeys`, `fr`, `fr_nodeadkeys`,
  `fr_sundeadkeys`.  Any other pair (US against fr, de's `neo`, two
  layouts neither of them US) gets no warning: the line alone.  With
  three or more prompts, each known pair with US counts.
- **What moves:** a character whose keys (the 49 main keys, plain or
  Shift) differ between the two layouts, or that one of them can't type
  with a key and Shift (AltGr's characters, dead keys, anything US
  lacks, such as ä).  Against German that is Y, Z and every symbol but
  `! $ % , .` and space.  Against Swiss German `!` and `$` move too.
- **Privacy:** the passphrase is never shown, logged or kept.  Only the
  characters that move are named, on the screen only, each once, in
  Unicode's order (not the passphrase's), at most 12, then "and N more".
  Bytes that aren't UTF-8 show as U+FFFD.  Any character but printable
  ASCII is named by its code too (review fixes, below).  That screen text is an ordinary string, not
  wiped as a `Secret` is.
- **Defaults chosen** (each in one place): only a new passphrase is
  checked, not an old one (a kept header, a resume: it was typed at
  those prompts before) (`passphrase`, rescue/src/app/review.rs); the
  focus on Type another, and Esc does nothing there (no Back on that
  screen) (`keys_differ`, the same file); the characters' order and the
  cap of 12 (`moved_list`, `MOVED_MAX`, rescue/src/app/strings.rs); the
  variants taken as their base layout (`keys_of`,
  rescue/src/app/keyboard.rs).
- **Tests** (czerny, Rust 1.85.1): cargo build, no warnings; cargo test
  --locked --offline 344 + 15 passed (`the_characters_that_move`,
  `the_moved_characters_named`, `a_passphrase_whose_keys_differ_is_warned_of`
  and `a_passphrase_whose_keys_differ_may_be_kept` new; golden
  `app-passphrase-keys-differ` new, no other golden changed);
  abi/check.sh ok (54 facts, 10 symbols); pty-test.py, demo-test.py and
  app-test.py 0 failed; holt_schema.py 610 checked, 0 problems.
  bko-holt is unchanged, so its gate wasn't run.
- **Not run:** no guest, and not the A100, has GRUB's cryptodisk prompt
  in US and a German initramfs, so nothing was typed at real prompts.
- **Spec problems:** the warning is only as good as `prompts`.  Where
  the initramfs has a key the dump can't see, the second entry is a
  guess (the question's own text), and so is the warning.  Guix's GRUB
  prompt isn't in `prompts` (open question 34), so Guix gets none.
- **Waits for:** an image round (rescue-bin on the sticks) and backups
  whose dump has `prompts` (a holt-bin release, as for open question
  34).  Not the backup tool.
- **Review fixes** (2026-12-08, 3e0819eb): a character US has no key for
  (ä, ß, €, bytes that aren't text) is named apart: "These characters in
  it have no key in English (US)".  The screen then says it can't be
  typed at the US prompt, so it never unlocks there: type another
  without them.  Still a warning, never refused.  Any character but
  printable ASCII is named by its code as well, `ä (U+00E4)`, so a DEC
  or ASCII screen's `?` still says which; one a screen can't draw (€, a
  zero-width character, the soft hyphen) by its code alone.  With three
  or more layouts the words say "another", not "the other".  A layout
  whose keys this stick doesn't know adds "there may be more".  New
  tests `the_keys_differ_words`, `a_passphrase_us_cant_type_is_told_apart`,
  `quit_on_the_keys_warning_keeps_no_key` and
  `a_kept_headers_passphrase_is_not_warned_of`; cargo test 348 + 15
  passed, no golden changed; abi/check.sh, pty-test.py, demo-test.py,
  app-test.py and holt_schema.py as before.

### What open question 44 built

Built 2026-12-08 as far as it can be before the backup tool, in 10bee771
(open question 44, approved 2026-12-08 by the user, the recommendation):

- **bko-holt:** `stick_write` now tries, in order: the whole file beside
  the machine's older copies; the whole file once only its
  `system.prev.json` is gone (`Whole` with `remove_prev`, new); the
  whole file once both are gone (`remove_old`); `body` beside them;
  `body` once they are gone; then nothing (`RemoveOld`).  The new try
  needs both copies: with one, removing it is `remove_old`.  It is not
  tried for `body`, a few KiB.
- **bko-holt:** `write_steps` for `remove_prev`: remove
  `system.prev.json` and its `.sha256` (`WriteStep::RemovePrev`, new),
  fsync the folder, then the usual steps: write `system.json.new` and
  fsync it, rename `system.json` and its `.sha256` to prev, rename
  `.new` into place, write the `.sha256`, fsync the folder.
- **bko-holt:** `without_prev` is the room once the prev and its
  `.sha256` are gone (their clusters free, `system.json` kept);
  `room_check` takes it as it is.
- **Defaults chosen** (each in `stick.rs`):
  - The words for `remove_prev` (`whole_without_prev`): why the whole
    file didn't fit beside both copies, then "So this machine's oldest
    copy (system.prev.json) is removed from the stick first. Then the
    whole system.json is written, and the old one becomes
    system.prev.json: the stick keeps this machine's disk layout."
  - The folder is fsynced after `RemovePrev`, before the new file is
    written, as after `RemoveOld` (`write_steps`).
  - `Whole` keeps two flags, `remove_old` and `remove_prev`, never both
    true (`StickWrite`'s doc).
- **What the crash test shows:** with `remove_prev`, the stick chooses
  the old `system.json` from the start through the write of the new
  file.  Only the two renames and the small `.sha256` come between, as
  without it.  At the end the old `system.json` is `system.prev.json`,
  with its `.sha256`.
- **Tested:**
  - `write_time_order`: the question's own case (1 MiB free, an old
    system.json and a system.prev.json of 10 MiB each, a new one of 10
    MiB) is `Whole` with `remove_prev`, with its words, its
    `stick_room_short` and its seven steps.  The edge: with none free, a
    10 MiB prev and its `.sha256` make exactly the room; a prev one
    cluster smaller, or one without its `.sha256`, gives `remove_old`.
    `body` that fits once only the prev is gone still removes both.
    Over the same grid of 1000 rooms, every answer is the first of the
    six that `room_check` takes; all six are met; every `remove_prev`
    case would also have fit with both gone.
  - `write_time_crash_safety`: a seventh answer, `remove_prev`, from the
    question's room.  The stick still chooses the old file after
    `RemovePrev`, half-way through `system.json.new` and after it; the
    prev and its `.sha256` are gone; the old file and its `.sha256`
    become the prev.
  - `write_time_stick_write`: only the new field.
  - With `remove_prev` turned off, `write_time_order` and
    `write_time_crash_safety` fail.
  - `cargo test --lib stick::` on the Mac: 35 passed.
  - holt's gate on chopin (holt-test.sh from a private tree of HEAD
    plus stick.rs, under `cmp-run.sh --reserve 2 4`, WEAR_TAG oq44:holt,
    Rust 1.85.1): cargo test 1420 passed, 0 failed, 6 ignored (lib 1344
    passed, 3 ignored); 123 golden plans of 108 dumps, 0 differ, 0
    break an invariant; redact-corpus passed; redact-raw skipped (no raw
    dumps).  The four `unused_qualifications` warnings are older ones,
    none in this change.
- **Waits on the backup tool:** calling `stick_write` and doing
  `write_steps` on the mounted partition, `RemovePrev` included.
- **Waits on a release round:** nothing on the images: bko-holt on a
  stick only reads.  The holt-bin set gets it at its next build.
- **backup-store.md** (approved 2026-12-07) doesn't touch this: the
  config partition's `backotter/machines/<install-id>/` keeps its two
  copies.
- **Spec problems:** none found.  Not run: a real stick, clippy beyond
  the pedantic lints on `stick.rs` (none new).

### What open question 34 built

Built 2026-12-08 (open question 34, approved 2026-12-07 by the user, the
recommendation; 3f96935f, 6072e989 and "holt-json, rescue-tui,
rescue-screens, holt: open question 34 built"; review fixes 08fe790f and
"holt-json, rescue-tui, rescue-screens, stick-config, holt: review fixes for oq34").  Nothing in it waits on
the backup tool: it writes the dump as it is.

- **The dump (`src/keyboard.rs`):** `keyboard.prompts`, beside
  `boot_prompt`: one entry for each container at each prompt that asks
  its passphrase, `{kind, name, uuid, device, where, xkb}`.  `kind` is
  the plan key's (`luks`, `zfs`, `geli`, `softraid`).  `name`: the
  dm-crypt or crypttab name, the ZFS encryption root, Ubuntu's keystore
  as `keystore-POOL`, the GELI provider's device, the softraid volume.
  `uuid`: LUKS's (`dm.luks_uuid`, else the device's content, else
  crypttab's `UUID=`), the softraid volume's DUID.  `device`: what it
  sits on.  `where` and `xkb` as in `boot_prompt`.  In order: GRUB's,
  the initramfs's, the running system's.  A container GRUB opens and the
  initramfs asks again (no key file in crypttab) is there twice.  Schema
  still 1.
- **Every platform:** Linux from `linux_asks`, whose asks now carry their
  container.  FreeBSD: each GELI provider a passphrase unlocks (loader,
  US).  OpenBSD: each softraid CRYPTO or RAID1C volume not on a key disk
  (boot, US).  NetBSD, DragonFly, illumos and Haiku: an empty list.  Null
  only when the dump names no / (the old rule places nothing).
- **Limits:** at most 32 entries (`PROMPTS_MAX`); more, or a list
  that would push the section past 16 KiB, give null with a note (since
  the review fixes; first it was cut to 32).
  A name, UUID or device that isn't one printable word of at most 64
  bytes is null.  An entry names nothing `storage` doesn't, so open
  question 33's rule (no user names) holds; the redactor treats its
  `uuid` as every other.
- **`boot_prompt`** is unchanged, for older sticks: two prompts in
  different layouts still give it no layout.  Its note now says
  `prompts` tells which takes which.
- **bko-rescue:** the start-up keyboard is offered before each
  passphrase, once for each key, from that key's entries (by its kind,
  and a `name` in its `names` or a `device` in its `devices`).  One
  layout: offered as before.  Different layouts for one passphrase
  (GRUB's US, then the initramfs's German; or a group whose containers
  are asked at different prompts): no offer, and the passphrase line
  names them in order.  rescue-tui.md, "What open question 34 built".
- **Defaults chosen** (each in one place): a dump without `prompts`,
  or with null, takes `boot_prompt`'s one answer; a key a list names
  nowhere isn't asked at start-up (since the review fixes; first it took
  `boot_prompt`'s too) (`keyboard::key_prompt`,
  rescue/src/app/keyboard.rs); a US that an older dump took from
  Debian's initramfs.conf alone isn't known (`guessed_us`, the same
  file; QA 29); one passphrase at
  prompts of different layouts gets the line, not an offer
  (`kb_start_differs`, rescue/src/app/strings.rs; open question 47); with
  more than one passphrase the offer names what it opens, by its mount
  points, else its containers (`passphrase_for`, the same file).
- **Tests:** bko-holt: `prompts_say_which_takes_which` and
  `bsd_prompts_list_and_cap` (new); the dump-sections goldens re-blessed
  (each gains `prompts`; FreeBSD's and OpenBSD's fixtures now name their
  provider and volume, the LUKS ones a UUID), `linux-two-prompts` new;
  the two arm64 corpus dumps re-blessed (`"prompts": []` added, nothing
  else), and so their plan documents' layout `sha256`.  The largest
  section (32 entries of 64-byte names beside the most desktop lists)
  stays under 16 KiB.  The gate on Chopin (testvm/test2/gate/holt-test.sh,
  from HEAD with these files): cargo test 1419 passed, 0 failed (3
  ignored); golden plans: 123 plans of 108 dumps, 0 differ, 0 break an
  invariant; redact-corpus 2 passed.  holt_schema.py checks
  `prompts` (588 checked, 0 problems over the fixtures and scenarios;
  a bad `where` fails).  judge.py needs nothing new: every field is the
  same in the restored machine's dump (UUIDs and device names are kept).
- **HoltTest1:** not run.  No guest has two prompts in different
  layouts: in the corpus each container is asked at one prompt the dump
  sees (guix15-luks's GRUB prompt it doesn't see; below).
- **Spec problems:** FreeBSD's loader asks only for providers with
  GELIBOOT; others are attached later by the kernel or rc.d/geli.  Since
  the review fixes `prompts` says `system` for those (US still: before
  rc.d/syscons loads the keymap); `boot_prompt` still says the loader.
  *Check* their layout at a later FreeBSD round.  Guix opens / from GRUB with no
  /etc/default/grub, so `prompts` misses GRUB's prompt there (as
  `boot_prompt` did).
- **Review fixes** (08fe790f, 2026-12-08):
  - A key that a `prompts` list names nowhere isn't asked at start-up
    (crypttab's `noauto`, a ZFS key read from a file later, a volume
    attached by hand).  bko-rescue offers no layout for it, and its line
    says it is typed later, in the layout set then (`At::NotAtStart`,
    `kb_not_asked_at_start`).  Before, it took `boot_prompt`'s answer:
    the US of /'s prompt for a passphrase typed later in German.
  - The initramfs's key: a container under / that crypttab doesn't
    name asks nothing in the initramfs when the boot entries' command
    line has `cryptkey=` or `rd.luks.key=`, or mkinitcpio's `FILES`
    has /crypto_keyfile.bin (Arch's encrypt hook takes it by itself).
    So Arch with GRUB's cryptodisk and the Arch wiki's key file lists
    GRUB's prompt only, and gets the US offer again
    (`initramfs_keyed`).
  - FreeBSD: `where` `loader` only for a provider with GELIBOOT; one
    whose `flags` lack it is `system`.  A dump with no `flags`: the
    loader's, as before.
  - OpenBSD: boot asks only for the volume holding /; the others are
    attached later (bioctl), so they aren't listed.  With no / in the
    dump: each, as before.
  - Null, not cut: more than 32 entries (a cut list would drop a
    container's second prompt), or a list that would push the section
    past 16 KiB (names JSON escapes; the stick would drop the whole
    section).
  - bko-rescue offers once per key as bko-holt groups them, by kind and
    group: a LUKS `tank` and a ZFS `tank` get one offer each.
  - BackShot2: `renumber` renames the partition in `keyboard` too, so
    the expected dump's `prompts` follows it (testvm/backshot2/bs2lib/
    edits.py).
  - Tests: bko-holt `prompts_review_fixes` (new),
    `bsd_prompts_list_and_cap` (null over 32; the worst escaped names);
    bko-rescue `a_key_no_prompt_asks_gets_no_offer`,
    `same_group_other_kind_is_offered_again` (new),
    `each_key_from_the_prompts` (changed); BackShot2
    `test_renumber_renames_keyboard_prompts` (new).  No golden changed.
- **Waits for:** a holt-bin release round (backups whose dump has
  `prompts`) and an image round (rescue-bin and holt-bin on the sticks).

### What open question 32 built

Built 2026-12-08 (open question 32, approved 2026-12-07 by the user, the
recommendation; 385dda00, b90af307 and ebd2ce7b, with review fixes
78522663 and "holt-json, stick-config, rescue-tui, rescue-screens:
review fixes for oq32"), as far as it can be before RT9 puts bko-rescue
on the images and before the backup tool.

- **The api feature (bko-holt):** `features` lists `layouts_since`
  (`jsonout.rs`'s `FEATURES`, last): this bko-holt's `stick --json`
  passes each machine's `layouts_since` on.  A bko-holt from 26a79e4a
  passes it on but doesn't list it.
- **The marker:** marker.py copies `features` into `holt_features` as
  before, so a marker made with this bko-holt lists it.  When the image's
  bko-holt lacks it, marker.py says so on standard error
  (`WANTED_FEATURES`), and still writes the marker.
- **The write-time check:** `schema_warnings` gives
  `layouts_since_missing` when the marker's `holt_features` lacks
  `layouts_since` or names none (`stick.rs`'s `SINCE_FEATURE`), on any
  document, after `snapshot_layout_missing`.  Its words: "this stick's
  bko-holt doesn't list layouts_since among its features, so it may not
  tell a backup whose check failed (bko-unchecked, or made since this
  machine's backups began to hold their own layout) from an older one:
  if such a backup holds no layout of its own, the stick may restore it
  from the stick's copy, another backup's layout, and not say so; write
  a newer image to the stick".  ("May": an image whose bko-rescue is
  newer than its bko-holt does say so on Disks, below.)  A marker with
  no list begins "this
  stick's image is from before images named their bko-holt's features,
  so it may not tell".
- **bko-rescue:** `App::holt_since`, from the api's `features`
  (`SINCE_FEATURE`).  When it is false and the chosen machine's row has
  no `layouts_since` member at all (not even null), a backup that holds
  no layout of its own is still planned from the stick's copy, but
  Disks' line says: "This backup holds no disk layout of its own: the
  stick's copy is used, written ....  This stick's bko-holt can't say
  when this machine's backups began to keep one, so this backup may
  have been made since then and lost its own, and the stick's copy may
  be another backup's layout.  A newer image on the stick can tell."
  (`strings.rs`'s `layout_from_stick_unsure`).  A tagged backup never
  gets there: it stops on the problem screen first.  A row with the
  member is from a bko-holt that passes the time on (from 26a79e4a,
  which sends null when there is none), so it is trusted: a time is
  judged as before, and a null gets the usual words
  (`stick.rs`'s `Machine::layouts_since_sent`).  The tag check is
  bko-rescue's own and needs nothing from bko-holt.
- **The boot check:** unchanged.  `holt-features` already compares the
  marker's list with bko-holt's, so a new image's `layouts_since` is
  checked with the rest.
- **The image round's check of the two sets:** not built.  No image
  carries bko-rescue yet (RT9), and there is no rescue-bin set.  The
  check is specified in rescue-tui.md, "The set and the images": for
  each platform the image carries, the round refuses unless that
  platform's holt-bin `COMMIT` is its rescue-bin's or an ancestor of
  it.
- **Defaults chosen** (each in one place):
  - marker.py warns, and doesn't refuse, a bko-holt without
    `layouts_since` (`WANTED_FEATURES`).  A holt-bin from 26a79e4a
    passes the time on without listing it, and an image build shouldn't
    stop for a name.  The backup tool's warning covers such a stick.
  - A marker with no `holt_features` gets both `snapshot_layout_missing`
    and `layouts_since_missing` (`schema_warnings`): each feature is
    checked on its own.
  - bko-rescue with a bko-holt without the feature uses the stick's copy,
    with its words, and doesn't refuse (`layout.rs`'s `layout_file`):
    refusing would block every backup from before the backup tool on
    such a stick.
  - One name stands for both halves, bko-holt's `layouts_since` and
    bko-rescue's tag check (`stick.rs`'s `SINCE_FEATURE` comment): the
    marker doesn't name bko-rescue's version, so the paired build (the
    check above) makes the name true for both.
- **Fixtures:** `make-disk-fixtures.py`'s `app-lovelace-nosince` (app-lovelace-unchecked's bko-holt as recorded, no
  `layouts_since`; with `rustic/lovelace`), and `since_feature`, which
  adds `layouts_since` to the api of the other app-lovelace scenarios
  that list `snapshot_layout` (`app-lovelace-unchecked`,
  `app-lovelace-luks-older`).  Regenerated in a scratch copy: nothing
  else changed.  The Rust tests' `version_with_snapshot_layouts` lists
  it; `version_without_since` doesn't.
- **Tested:**
  - holt's gate on chopin (holt-test.sh from a private tree of b1354878
    plus these files, under `cmp-run.sh --reserve 2 4`, WEAR_TAG
    `oq32:holt`): cargo-test 0 (1417 passed, 0 failed, 6 ignored),
    golden-plans 0 (122 plans of 107 dumps, 0 differ, 0 break an
    invariant), redact-corpus 0; redact-raw skipped (no raw dumps).  The
    seven `stick-json` goldens re-blessed on purpose: `layouts_since` in
    `image.holt_features`, nothing else.  `write_time_feature_check`
    covers the new warning: no list, a list without either, a list with
    `snapshot_layout` alone (round-20261206's), on `body` too.
  - bko-rescue on czerny (Rust 1.85.1): cargo build with no warnings,
    cargo test 335 + 15 passed (new:
    `a_bko_holt_without_layouts_since_says_it_cant_tell`), abi/check.sh
    ok (54 facts, 10 symbols), pty-test.py, demo-test.py and app-test.py
    0 failed (new `test_disks_nosince`: the stick's copy after the
    backup's own, a plan, and the words), holt_schema.py over the
    scenarios 575 checked, 0 problems.  No screen golden changed.
  - On the Mac: `test_marker.py` 16 tests OK (new
    `test_a_bko_holt_that_names_no_layouts_since`;
    `test_holt_features_detail_is_kept_whole` with 13 features still
    fits the 400-character cut); `test_img.py` and
    `test_boot_console.py` 181 tests OK (18 skipped); holt_schema.py over
    the scenarios, holt's fixtures and corpus 717 checked, 0 problems.
- **Waits on an image round:** no image or holt-bin set was rebuilt.
  The next round's holt-bin must be from 385dda00 or later, and its
  rescue-bin from b90af307 or later, for markers that list
  `layouts_since` and for the Disks words.  round-20261206 and the
  mybig512 rescue disk keep the hole until a newer image is written to
  them; once the backup tool exists, each write to them warns.
- **Waits on the backup tool:** calling `schema_warnings` before each
  write and saying its warnings, as before.
- **Waits on RT9:** the round's check that holt-bin and rescue-bin go
  together.
- **For the next image round** (review of open question 32): marker.py
  only warns of a bko-holt without `layouts_since`, and the boot check
  passes when neither side lists it.  So the round must look at
  `make-img.sh`'s log, or the marker, and stop if `holt_features` lacks
  it.  Once every platform's holt-bin is from 385dda00 or later, move
  `layouts_since` from marker.py's `WANTED_FEATURES` to
  `REQUIRED_FEATURES`, so an older holt-bin can't make an image again.
- **Review fixes** (78522663):
  - bko-rescue tells a row with a null `layouts_since` (a bko-holt from
    26a79e4a, which knows there is none) from a row without the member
    (an older bko-holt): only the second gets the unsure words.  New
    test: the null case in
    `a_bko_holt_without_layouts_since_says_it_cant_tell`, and
    `layouts_since_as_a_time` checks `layouts_since_sent`.
  - The unsure words say "may have been made since then and lost its
    own", not "may be one whose check failed": a tagged backup never
    reaches them.
  - `layouts_since_missing` says the stick "may restore it ... and not
    say so", not "with no warning": rescue-tui.md lets rescue-bin be
    newer than holt-bin, and such a bko-rescue does say so.
  - Declined: boot-test.py's 400-character cut (13 features use 360).
    `test_holt_features_detail_is_kept_whole` fails before it overflows,
    and a change to the check function typed into guests needs a real
    boot to test.  Declined: marker.py's warning for record-stick.py's
    recordings (standard error only; the image scripts read stdout).
- **backup-store.md:** nothing changes.  `layouts_since` comes from the
  stick's config partition, as before.  A location found by the disk
  scan, or typed, has no machine row, so only the tag tells there.
- **Not run:** a real image boot (none built).
- **Spec problems:**
  - The question has "its checks say so" for rescue-bin, but no image
    round builds rescue-bin yet.  The check is specified, not built.
    "Its checks" is read as the round's check, per platform, when it
    builds the images: the boot test can't see bko-rescue's commit.
  - Every image built before this has no `layouts_since`, so every write
    warns until the next round, as with `snapshot_layout_missing` before.

### What open question 28 built

Built 2026-12-07 in 4c472ad1 and 1273d33a (open question 28, the user's
own design), with review fixes 8703ff63 and "holt-json, stick-config,
backup-store: review fixes for oq28".  Only bko-rescue changed;
bko-holt and the backup tool didn't.

- **Snapshot:** when the newest backup is tagged `bko-unchecked`, the
  list's first row is "(none: choose a backup)" and the focus starts on
  it.  OK there chooses nothing and says "This row chooses no backup.
  Pick one of the backups under it."  Every backup stays listed and can
  be chosen.  When the newest is checked there is no row, as before.
- **Defaults chosen** (each in `rescue/src/app/strings.rs`): the row's
  words, what OK there says (`NONE_ROW_WHY`), and "The newest is marked
  unchecked, so none is chosen for you." under the list in place of
  "The newest is usually the one you want."  Plain mode lists the row
  too, as 1).
- **Tests:** a newest unchecked (row present, focused, OK picks nothing
  and says so), a newest checked (no row), and a lone backup that is
  unchecked; Rust tests and goldens, pty tests in app-test.py over the
  new fixtures `rustic/unchecked-newest` and `rustic/unchecked-only`.
  rescue-tui.md, "What open question 28 built", has the results.
- **backup-store.md** (approved 2026-12-07, not built): its one layout
  keeps "checked" as no `bko-unchecked` tag, so the row needs no change
  there.  An old stick is different (the review, 2026-12-08): there a
  failed read-back leaves its snapshot untagged, and only README.txt's
  "Checked snapshot:" says which passed.  bko-rescue's old-layout reader
  (backup-store.md, open question 2) treats newer snapshots as
  `bko-unchecked` (stick-config.md).  What the move to the new layout
  does with them is open question 46.
- **Waits for:** the backup tool, which tags a backup `bko-unchecked`
  (until then no real backup has the tag); and the next image round's
  rescue-bin, which brings the row to a stick.

### What open question 24 built

Built 2026-12-07 as far as it can be before the backup tool, in
a14c8f7d (open question 24, approved that day by the user, the
recommendation), with its review fixes ("stick, holt-json,
stick-config: review fixes for oq24"):

- **bko-holt:** `stick_write` now tries, in order: the whole file beside
  the machine's older copies, the whole file once they are gone
  (`Whole` with `remove_old`), `body` beside them, `body` once they are
  gone, then nothing (`RemoveOld`).  When the whole file fits once the
  copies go, the stick keeps the layout, even where `body` would fit
  beside them.
- **bko-holt:** `write_steps` gives each answer's steps in order
  (`WriteStep`).  Without `remove_old`: write `system.json.new` and
  fsync it, rename `system.json` and its `.sha256` to
  `system.prev.json`, rename `.new` into place, write the `.sha256`,
  fsync the folder.  With it: remove the older copies and fsync the
  folder first, then the same without the rename to prev.  `RemoveOld`:
  remove them, remove the folder when nothing else is in it, fsync.
- **Defaults chosen** (each in `stick.rs`):
  - The words for `Whole` with `remove_old` no longer say why `body`
    didn't fit beside the copies (it may now): they say why the whole
    file didn't, which copies are removed, and that the stick keeps the
    layout (`stick_write`).
  - The words for `body` beside the copies, when there are copies and
    the whole file was `stick_full`, add "It doesn't fit even once
    COPIES gone, so nothing is removed first.", COPIES the copies the
    stick holds (`stick_write`).
  - The steps are a list the backup tool follows, `WriteStep` by
    `WriteStep` (`write_steps`).  `PrevAside` removes an old
    `system.prev.json.sha256` when `system.json` has no `.sha256`, so no
    stale checksum stays beside the new prev.
- **What the crash test shows:** without `remove_old`, a write cut off
  before the new file is written and fsynced leaves the old
  `system.json`, and the stick still chooses it.  Between the rename to
  prev and the new `.sha256` it can choose none: two renames and one
  small write.  With `remove_old`, it can choose none from the removal
  until the `.sha256` is written, the whole write of the new file
  included.  `RemoveOld` leaves none, and the empty folder goes.
- **Tested:**
  - `write_time_order`: the question's own case (1 MiB free, an old
    system.json of 10 MiB, a new one of 10 MiB) is `Whole` with
    `remove_old`, though `body` fits beside the old copy; the same with
    a 10 MiB system.prev.json too.  Over a grid of 1000 rooms (five
    sizes, eight free rooms, five sizes each for the two copies), every
    answer is the first of the five that `room_check` takes; all five
    answers are met, and some cases are ones where `body` beside the
    copies lost to the whole file.
  - `write_time_crash_safety`: each answer's `write_steps`, done one by
    one on the machine's folder, the stick read as bko-holt reads it
    (`stick --json` on a FAT image) after each step and half-way
    through `system.json.new`.  The results are as "What the crash test
    shows" says.
  - `write_time_stick_write` changed where the order changed: room for
    `body` beside the copies now gives the whole file once they go; the
    words of two cases.
  - With the old order put back, `write_time_order`,
    `write_time_crash_safety` and `write_time_stick_write` fail.
  - holt's gate on cinqcent (holt-test.sh from a private tree of HEAD
    plus stick.rs, under `cmp-run.sh --reserve 2 4`, WEAR_TAG oq24:holt,
    Rust 1.85.1): cargo test 1417 passed, 0 failed, 6 ignored (lib 1341
    passed, 3 ignored); 122 golden plans of 107 dumps, 0 differ, 0
    break an invariant; redact-corpus passed; redact-raw skipped (no raw
    dumps).  The three `unused_qualifications` warnings are the older
    ones.  clippy's pedantic lints: none new in this change but
    `too_many_lines` on the two tests.

- **Waits on the backup tool:** calling `stick_write`, then doing
  `write_steps` on the mounted partition, and step 3 of "How it writes"
  (read back the sha256).
- **backup-store.md** (approved 2026-12-07) doesn't touch this: its
  layout is for backup locations.  The config partition's
  `backotter/machines/<install-id>/system.json` stays as it is.
- **Spec problems:**
  - "How it writes" didn't say that even the order that keeps the
    copies has a short gap, between the rename to prev and the new
    `.sha256`.  stick-config.md says so now.  Left as it is.
  - `stick_write` removes both older copies when removing only
    `system.prev.json` first would make room for the whole file while
    `system.json` stands.  New: open question 44.
  - `room_check`'s words said "while the stick still holds its two older
    copies" even when it holds one or none (a new machine).  Older than
    this build, but the question's own case now says it beside "this
    machine's older copy (system.json) is removed": fixed in the review.
- **Review fixes** ("stick, holt-json, stick-config: review fixes for
  oq24"):
  - `room_check`'s words name the copies the stick holds: "its two
    older copies", "its older copy", or none for a new machine.  Its
    second refusal said "once its oldest copy goes"; it is reached only
    when nothing is freed (freed room comes in whole clusters, and the
    `.sha256` needs one), so it now says "free".
  - The sentence for `body` beside the copies names them as
    `old_copies` does and says "so nothing is removed first": with
    both copies, `PrevAside` still replaces the old prev.
  - `WriteStep::SyncDir` says which folder: the machine's, or
    `machines/` only when `RemoveFolder` removed the machine's.
    stick-config.md's `RemoveOld` says the same.
  - `StickWrite`'s doc gives the five-step order.
  - `write_time_crash_safety` starts each answer from its own room's
    folder, and has a `RemoveOld` with `restore-logs/` (the folder
    stays) and one without (it goes).
  - stick-config.md: the next write gets the whole file back at once
    when it fits with both copies gone (it said two backups); the
    built list gives the order and `write_steps`; the not-built list
    names the backup tool's doing of `write_steps`.
  - Tests: `cargo test --lib stick::` on the Mac (rustc 1.100): 35
    passed.  holt's gate on czerny (private tree of HEAD plus stick.rs,
    `cmp-run.sh --reserve 2 4`, WEAR_TAG oq24fix:holt, Rust 1.85.1):
    cargo test 1417 passed, 0 failed, 6 ignored (lib 1341 passed, 3
    ignored); 122 golden plans of 107 dumps, 0 differ, 0 break an
    invariant; redact-corpus passed; redact-raw skipped.  The same
    three `unused_qualifications` warnings.  clippy pedantic: only
    `too_many_lines` counts moved.

### What open question 23 built

Built 2026-12-07 (open question 23, approved 2026-11-26 by the user, the
recommendation): the backup off Linux, with no staging and no mount.

- **The forks** (branch `backotter`, committed, unpushed, unreleased;
  no version bumped):
  - rustic_core fabc1069: `BackupOptions::add_files` (`AddFile`,
    `PATH=FILE`), `ReadSource::added_file` (`LocalSource`'s), and
    `archiver/add_files.rs`, which merges the added files into the walk
    by path before the parent and the tree archiver see it.
  - rustic 74f17fb: `backup --add-file PATH=FILE` (repeatable;
    config `add-files`).  Its Cargo.lock still pins the released
    rustic_core (0.14.0+backotter.4): it was tested with a path override
    (`stick/prep-rustic-src.sh`), which isn't committed.  So rustic's
    branch builds only with that override until rustic_core is pushed
    and the lock moves.
  - restic 297d0581b: `backup --add-file PATH=FILE` (repeatable),
    `internal/archiver/add_files.go`, merged in `saveDir` and `saveTree`.
  - Each fork's BACKOTTER.md lists it.
- **bko:** `testvm/rescue/addfile-backup.sh` (POSIX sh), the backup off
  Linux for reference, which `stage-backup.sh` now runs off Linux;
  `addfile-test.py` proves it on Linux (`BKO_ADDFILE_ON_LINUX=1`, a
  chroot in a private mount namespace), `addfile-recorded.txt` its run.
  stick-config.md, step 2, sub-step 10 specs it.
- **Defaults chosen** (each in one place: rustic_core's BACKOTTER.md for
  the archivers, sub-step 10 for the backup):
  - an added file keeps FILE's own mode, owner, times, extended
    attributes and flags, as the Linux bind keeps them;
  - a made directory is mode 0700 (Go's directory bit, as restic stores
    one), with the uid, gid, user and group of the first FILE below it by
    PATH, and that FILE's mtime as its mtime, atime and ctime;
  - a directory the backup has keeps its own node;
  - an added file is never taken from the parent snapshot: read every
    backup, counted as new;
  - an entry an exclude or a read error left out is no conflict, so a
    root file system's own `/.bko-holt` is excluded and replaced;
  - PATH is split from FILE at the first `=`, so PATH has no `=`;
  - refused: a PATH the backup has, a non-directory on its way, a PATH
    not strictly below the snapshot's path (after rustic's `--as-path`;
    restic's targets), given twice or below another, a FILE that isn't a
    regular file (no symlink followed); with stdin or a command's output;
    on Windows; rustic-bko's `--ls`.  No snapshot is saved.
- **Tested** (cinqcent and copland, 2026-12-07):
  - rustic_core `cargo test -p rustic_core`: 598 passed, 0 failed, 12 of them new (8 unit, 4 integration).  Clippy: nothing in the new code (1 older warning, `repository.rs`); rustfmt: only 2 older diffs.
  - rustic `cargo test`: 85 passed, 6 ignored, 0 failed, once 6 config snapshots took the new `add-files` field (the one change in each).  `build-backotter.sh` built the musl binary.
  - restic `go test ./...`: 54 packages ok, 0 failed, gofmt and vet clean (go1.26.10); `internal/archiver` with `-race` passes.  `-race -run AddFile -count=30` found a data race in upstream's `file_saver.go` (`fnr.node` written without the lock after a blob save failed), in stock restic 0.20.0 too, seen only when a refusal cancels the backup: not fixed here.
  - The round trip, `addfile-test.py`: PASS on cinqcent (`addfile-recorded.txt`).  Each fork backs up through addfile-backup.sh in a chroot (`/` and `/home` given; `/scratch`, `/run`, `/usr`, `/dev`, `/proc`, `/work` not), and both forks, stock rustic 0.12.0 and stock restic 0.20.0 and 0.18.0 restore the same tree (188 paths): the added files byte for byte at their PATHs, with the chosen metadata, an older `/.bko-holt` left out, the mounts not given kept empty.  A second backup finds the first as its parent (`paths` `["/"]`); rustic-bko's `--as-path /sub` puts the tree, `/.bko-holt` too, under `/sub`; 5 refusals exit 2.  stage-backup.sh's dispatch was run on macOS (it ran addfile-backup.sh).
- **Waits on a release round:** no rustic-bko or restic-bko release has
  `--add-file`, so no image or holt-bin set does.  The round must: push
  rustic_core's `backotter`, bump it to 0.14.0+backotter.5, and in
  rustic run `cargo update -p rustic_core --precise SHA` (its Cargo.lock
  pins the commit) and bump to 0.12.0+backotter.5; bump restic to
  0.20.0+backotter.2 (go1.26.10 or later: NetBSD's AVX bug); build relN
  of both for every platform, with their proofs; then the images and
  their bins as the round does.
- **Waits on the backup tool:** calling stage-backup.sh's or
  addfile-backup.sh's equivalent (sub-step 10), keeping the system.json
  and headers in a RAM file system the backup doesn't include, and the
  read-back (step 3) off Linux.
- **Spec problems:**
  - A SUBPATH backup off Linux under restic-bko: restic-bko has no
    `--as-path`.  Refused for now; new: open question 27.
  - Off Linux a mount point that isn't backed up keeps the mounted file
    system's root's node (mode, owner, times), not the directory under
    it, which Linux's binds keep.  Only a bind could reach it.
  - Off Linux a process the archiver leaves (an sftp backend's ssh)
    isn't stopped: there is no namespace to sweep.
  - Haiku's mount table (`df`) and the BSDs' and illumos' readers were
    not run on those systems.
- **Not run:** a guest off Linux (FreeBSD, NetBSD, OpenBSD, DragonFly,
  illumos, Haiku); bko-holt's `snapshot-layout` and `luks-headers`
  read-back of an `--add-file` snapshot (stage-test.py's reads are of the
  same tree shape).

### What the review of open question 23 changed

Fixed 2026-12-07, after two reviews of the build (rustic_core fabc1069,
rustic 74f17fb, restic 297d0581b, bko 4393aa4a): rustic_core 787c0125
and restic f4ff16773 on the forks' `backotter` branches (unpushed,
unreleased; rustic unchanged), and "rescue, holt-json, stick-config,
rescue-tui: review fixes for oq23".

- **An added file that can't be read fails the backup** (both forks).
  Before, a read error on FILE while it was saved was handled as any
  file's: warned about, left out, and the snapshot saved without it
  (restic-bko exit 3).  The backup tool would then have had a snapshot
  with no `/.bko-holt/system.json`.  Now no snapshot is saved (exit 1).
  rustic_core marks the added files through the file archiver, and an
  error of one ends the backup.  restic's tree saver gets its own
  handler (`treeSaverError`), which knows the FILEs; a file of the
  backup's own is still only warned about.  restic's errors from
  opening FILE at save time (gone since the checks) go through the same
  first-error record, so they aren't reported as "context canceled".
- **"The first FILE below" is the same in both forks.**  restic sorted
  PATHs as strings, rustic by parts.  restic now compares parts too
  (`addPathLess`): for `/x/a-b/f` and `/x/a/g`, both give the made `/x`
  the owner and times of `g`.  bko's own names never differed.
- **The Haiku mount table reader** never worked: Haiku's df prints each
  mount point alone on a line, in bold, its type on the next.  It reads
  that now.  But a Haiku backup is refused: `/boot/system` and
  `/boot/home/config` are packagefs, and the system's packages and
  settings lie under them (new: open question 29).
- **A mount on a file** (illumos' `/etc/mnttab`, `/etc/dfs/sharetab`, a
  lofs file mount): `M/*` left out nothing, so the archiver kept the
  mounted file in place of the one under it.  mntfs and sharefs are now
  kept as the file they show, with a note (the system mounts over them
  at every boot); any other file mount not given is refused (new: open
  question 30, with what lies under a mount point off Linux).
- **FILE and D on a file system the backup walks** are refused (exit 2):
  they would be in the snapshot twice, the second time at their own path,
  and back on the restored disk.  Where they live in RAM is the backup
  tool's (new: open question 31).
- **The archiver gets the script's stdin.**  sh gives a command it starts
  in the background `/dev/null`, so a password piped in or restic-bko's
  prompt failed off Linux.  As stage-backup.sh does, it is passed on.
  The comment on ^C now says why it works: both archivers set their own
  SIGINT handler.
- **Each mount table reader runs on its system's format:**
  `addfile-backup.sh --parse-mounts OS` reads a table on stdin, and
  `addfile-mounts-test.py` (no root) feeds it FreeBSD's, DragonFly's,
  NetBSD's, OpenBSD's, illumos', Haiku's and Linux's.
- **stage-backup.sh needs bash**, which FreeBSD, NetBSD, OpenBSD and
  DragonFly don't have in base: its hand-over helps only where bash is
  installed.  Its header, sub-step 10 and the scenarios README say so;
  run addfile-backup.sh itself there.
- **Docs:** open question 23 now says it is built as far as it can be
  before the backup tool and a release round; rescue-tui.md says the
  read-back of an `--add-file` snapshot is expected, not yet run.
- **Tests added:** restic `TestAddFileReadErrorFails` (a read error, and
  FILE gone before the save), `TestAddFileMadeDirOrder`,
  `TestBackupCheckAddFile` (the command's checks); rustic_core
  `test_add_file_unreadable_fails_the_backup` (not as root: it skips
  where a file of mode 0 can be read).  addfile-test.py now also runs
  each tool's `check --read-data` on both repositories, a backup with
  the password on the script's stdin, the archivers' own refusals as
  the backup tool runs them (a PATH in the backup, a non-directory on
  its way, a FILE that is a directory, stdin: exit 1 each, no snapshot
  saved), and the script's new refusals.
- **Tested:**
  - restic (copland, go1.26.10): `go test ./...` 54 packages ok, 0
    failed (python on PATH for the stdin-from-command tests); gofmt
    lists only upstream's `internal/backend/s3/s3_test.go`; vet clean;
    `internal/archiver` with `-race` ok.  `-race -run AddFile -count=30`
    once hit upstream's `file_saver.go` race (below), a second time none.
  - rustic_core (chopin, Rust 1.94.1): `cargo test -p rustic_core` 599
    passed, 0 failed (13 of them `--add-file`'s; the new one ran, not
    skipped); clippy only the older `repository.rs` warning; rustfmt
    clean on the changed files.  rustic `cargo test` (with the path
    override): 85 passed, 6 ignored, 0 failed; `build-backotter.sh`
    built the musl binary.
  - `addfile-test.py` (cinqcent, root, in RAM, `cmp-run.sh --reserve 3
    4`, WEAR_TAG `oq23rf:addfile`): PASS (`addfile-recorded.txt`).  Both
    forks' backups restored by both forks, stock restic 0.20.0 and stock
    rustic 0.12.0 (188 paths each); `check --read-data` of both
    repositories by all four; the password on stdin; 4 refusals of each
    archiver exit 1 with no snapshot saved; 6 of the script's exit 2 and
    the mount on a file exit 1.
  - `addfile-mounts-test.py`: PASS on the Mac (sh, dash) and cinqcent
    (sh, dash, busybox sh): 7 formats each.  shellcheck clean on
    addfile-backup.sh and stage-backup.sh, `dash -n` passes.
- **Declined:** the late refusals (restic finds a file on PATH's way
  only once the whole tree is saved; both leave the packs written before
  a refusal unindexed until a prune): like any aborted backup, and a
  refusal is a setup error the backup tool's first run shows.  Listed,
  not fixed (pre-existing, upstream): restic's data race in `internal/archiver/file_saver.go`
  (`fnr.node = node` written without the lock while a failed blob save
  writes it under the lock), in stock restic 0.20.0 too, seen only when
  a backup is cancelled: one `-race -count=30` run of the `AddFile`
  tests hit it once, a second none.  Not fixed either (as the review
  said, like any aborted backup): restic finds a file on PATH's way only
  once the whole tree is saved, and both leave the packs written before
  a refusal unindexed until a prune.
- **Waits on a release round:** as "What open question 23 built" says,
  with rustic_core's `backotter` at 787c0125 and restic's at f4ff16773.
- **Not run:** a guest off Linux (each reader ran on its format only);
  bko-holt's `snapshot-layout` and `luks-headers` on an `--add-file`
  snapshot; stock restic 0.18.0 this time (its modules aren't in any
  farm host's Go cache, and nothing was downloaded).

### What open questions 21 and 22 built

Built 2026-12-07 (open questions 21 and 22, approved 2026-11-26 by the
user, each recommendation; 26a79e4a).  Open question 22's backup-tool
half waits for the backup tool: stick-config.md, "A snapshot whose
read-back failed", says exactly what it must do.

- **The marker's `holt_features` (21):** `marker.py` writes the image's
  bko-holt api `features` (from the `--holt-api` document it already
  reads), in bko-holt's order, after `dump_schemas`.  It refuses a list
  that isn't feature names (`[a-z0-9_]`, 1 to 64 bytes); with
  `--holt-api-unnamed-ok` (recordings) such a document gives a marker
  without the key.  No build script changed: each passes `--holt-api`
  already.
- **`stick --json` (21):** `image.holt_features`, the marker's list, null
  for a marker that names none (`Marker::holt_features`).
- **The write-time check (21):** `schema_warnings` gives
  `snapshot_layout_missing` when the marker's `holt_features` lacks
  `snapshot_layout` (`stick.rs`'s `STICK_FEATURE`), and when the marker
  names none: such an image predates the list, and the words say it
  "may" restore every backup from the stick's copy and bring the
  backup's `/.bko-holt/system.json` back; a list without it "would".  It
  doesn't depend on the document (`body` warns too).  So `stick_write`'s
  callers get it where they get the schema warnings.
- **The boot check (21), every platform:** `holt-features`, the marker's
  `holt_features` equal to `bko-holt --version --json`'s `features`
  (sed over the text, as `dump-schemas`).  A marker with no key passes
  ("marker none"), whatever bko-holt says, so every image in use today
  passes; a key with no list it can read fails.  Linux, NetBSD and
  OpenBSD type it as one line; FreeBSD runs `/tmp/bko-hf.sh`, DragonFly,
  illumos and Haiku an arm of `/tmp/bko-checks.sh`, so no typed line
  grows past the old limits.
- **`layouts_since` (22):** each `stick --json` machine row has it
  (`stick.rs`'s `LAYOUTS_SINCE_KEY`): system.json's `layouts_since` when it
  is `YYYY-MM-DDTHH:MM:SSZ` (`is_utc_stamp`: a real UTC day from 1970,
  whole seconds), null when there is none (since the review, a null in
  system.json too).  Any other value makes the row
  `unreadable` ("its layouts_since isn't a time in UTC
  (YYYY-MM-DDTHH:MM:SSZ)") and the member null: a value bko-rescue
  couldn't compare would turn a failed backup into one "from before".
  The backup tool writes it (stick-config.md, "system.json").
- **bko-rescue (22):** `Snap::unchecked` (`repo.rs`'s `UNCHECKED_TAG`,
  `bko-unchecked`).  Snapshot shows "unchecked" in such a row's tag
  column, before "newest" and its other tags, and under the list:
  "unchecked": the check after that backup failed.  Its files may
  still be good, but it may hold no disk layout of its own."
  `stick::Machine::layouts_since` (a string bko-holt checked, or a value it
  didn't send).  On Disks, `layout_missing`: for a snapshot that's
  tagged, or at or after the chosen machine's `layouts_since`, bko-holt's
  `no_system_json` is the problem screen "this backup's layout is
  missing" (`layout_missing`: Back, Report; no Try again, which would get
  the same answer), with words for the tag or for the time (in the
  machine's zone).  Never the stick's copy.  A backup before it, or of a
  machine with none, falls back as before.
- **Defaults chosen** (each in one place):
  - An image whose marker names no `holt_features` is warned
    (`schema_warnings`' words say it can't tell), as the approved text
    says; since every image built before 2026-12-07 has no key, each
    write to such a stick warns until the next image round.
  - A backup at `layouts_since` itself counts as after it (`s.time <
    since` alone falls back, `layout.rs`'s `layout_missing`): the first
    snapshot that held its own system.json is that time.
  - A `layouts_since` bko-rescue can't read is the earliest time
    (`Machine::layouts_since_secs`, `i64::MIN`): every backup must then
    hold its own (fail closed), and the words say "since a time this
    stick can't read".
  - The tag column shows "unchecked" alone (its other tags, `weekly`,
    aren't shown beside it); the column is 12 wide.
  - The backup tool's side (stick-config.md): the tag and the forget
    flags (rustic-bko `--keep-tags bko-unchecked`, restic-bko
    `--keep-tag bko-unchecked`), no stick write for that backup, and
    `layouts_since` kept in `/var/lib/backotter/layouts-since` beside the
    install ID, reset with a new `repository_id`.
- **bko-stick-backup:** not changed, and needn't be (stick-config.md says
  why): its snapshots hold no system.json, bko-rescue never reads its
  repository, it forgets nothing, and bko-stick-restore already restores
  the last checked snapshot by default, marking newer ones "not
  checked".
- **Fixtures:** `make-disk-fixtures.py`'s `app-lovelace-unchecked`
  (app-lovelace, snapshot-layout's api document and its recorded
  `05-before`, `no_system_json`, as `05-snapshot-layout`) and
  `rustic/unchecked` (lovelace's backups, the second newest tagged
  `weekly` and `bko-unchecked`).  The Rust tests' fake takes a
  `snapshots` answer of its own (`Fake::snapshots`).  holt_schema.py
  checks `image.holt_features` (optional, null or names) and each row's
  `layouts_since` (optional, null or a UTC time).
- **Tested:**
  - holt's gate on chopin (holt-test.sh from a private tree of 4393aa4a
    plus these files, under `cmp-run.sh --reserve 2 4`, WEAR_TAG
    `oq2122:holt`): cargo-test 0 (1314 passed, 0 failed, 6 ignored),
    golden-plans 0 (122 plans of 107 dumps, 0 differ, 0 break an
    invariant), redact-corpus 0.  New tests: `write_time_feature_check`,
    `layouts_since_is_passed_on_as_a_time`, `utc_stamps`, and
    `an_old_marker_names_no_dump_schemas` now pins a null
    `holt_features`.  The six `stick-json` goldens re-blessed on purpose:
    `image.holt_features` and each row's `layouts_since` (null), nothing
    else.  0 golden plans differ.
  - bko-rescue on czerny (Rust 1.85.1): cargo build without warnings,
    cargo test 312 + 15 passed (new:
    `an_unchecked_backup_is_marked_and_never_planned_from_the_sticks`,
    `a_backup_since_layouts_since_must_hold_its_own`,
    `layouts_since_as_a_time`), abi/check.sh ok (54 facts, 10 symbols),
    pty-test.py, demo-test.py and app-test.py 0 failed (new
    `test_disks_unchecked`: Snapshot marks it, the problem screen, one
    `snapshot-layout`, never `stick --copy` or a plan).  No screen golden
    changed.
  - `test_marker.py` (marker.py's `holt_features`, its refusals and a
    recording's; every platform's `holt-features` check as `sh -c` runs
    it, old markers passing; typed line lengths): 14 tests OK.
    holt_schema.py over the scenarios, holt's fixtures and corpus: 587
    checked, 0 problems.
- **Waits on the backup tool:** the tag after a failed read-back, the
  forget rule, no stick write for that backup, writing `layouts_since`,
  and calling `schema_warnings` before each write.  Until then no
  snapshot is tagged and no system.json has `layouts_since`, so
  bko-rescue behaves as before but for the parsing.
- **Waits on an image round:** no image was rebuilt.  The next round's
  markers carry `holt_features` (marker.py, with any holt-bin from
  134286f on) and its boot tests run `holt-features` on every platform;
  its bko-rescue (rescue-bin) and bko-holt (holt-bin) must be built from
  26a79e4a or later for the Snapshot mark, the problem screen and
  `layouts_since`.
- **Not run:** a boot test of a real image (none built); the boot check
  on the real BSDs', illumos' and Haiku's `sed` and `tr` (only on the
  Mac's and Linux's `sh`, as `dump-schemas` was tested).
- **Spec problems:**
  - bko-holt's `no_system_json` words say the snapshot is "a backup made
    before the backup tool kept the machine's system.json": wrong for
    an unchecked one.  bko-holt can't tell (it sees no tags), and
    bko-rescue shows its own words there, so they reach only logs and
    reports.  Left as they are.
  - Open question 28 (new): Snapshot's focus on an unchecked newest
    backup.

### What the review of open questions 21 and 22 changed

Fixed 2026-12-07, after two reviews of 26a79e4a and 1544ad8e (4edd89f8,
"holt, stick, rescue: review fixes for oq21-22"):

- **A null `layouts_since`:** bko-holt reads it as absent, so the row is
  `ok` and its member null.  It made the whole machine `unreadable`
  before, and a backup tool writing null for "not yet" would have hidden
  every machine on the stick.  It says no more than no key would.
  stick-config.md says the tool leaves the key out.
- **A lost `layouts-since` state file** (stick-config.md, "A snapshot
  whose read-back failed", step 4): the file is part of the backed-up
  system, so a restore or a reinstall can take it back or remove it.
  The spec now has the tool take the earliest time it can find for the
  same `repository_id` (its state, the stick's copy, else the newest
  snapshot's own system.json) before it sets a new one.  So it never
  moves later.  Spec only: it waits for the backup tool.
- **The boot check's detail:** boot-test.py keeps 400 characters of
  each check's detail, not 200.  With today's 10 features the
  `holt-features` detail is 272, and a FAIL now shows both lists whole.
  `test_holt_features_detail_is_kept_whole` checks bko-holt's
  `FEATURES` against the cut.
- **Two defaults now tested:** a snapshot exactly at `layouts_since`
  counts as since, and one second later falls back
  (`a_backup_at_layouts_since_itself_must_hold_its_own`).  An empty
  marker list against an empty bko-holt list passes, and against a
  bko-holt that names some fails (`test_holt_features_every_platform`).
- **holt/README.md** names `image.holt_features`, the rows'
  `layouts_since` and `snapshot_layout_missing`.
- **Declined:**
  - The `holt-features` check passes when the marker can't be read
    ("marker none").  The `marker` check in the same boot test fails
    then, so the run fails anyway.  Changing the typed line on all 7
    platforms would need a real-image run.
  - Every stick with no `holt_features` key gets `snapshot_layout_missing`,
    though images built from 134286f on do have `snapshot_layout`.  This
    is the approved text, the words say "may", and the next image round
    ends it.
  - In a `schema_unknown` row, a bad `layouts_since` makes it
    `unreadable`, and the "write a newer image" advice is lost.  The
    oversized fields and sections do the same.  Schema 2 can relax it.
- **New:** open question 32, a stick that knows nothing of
  `bko-unchecked` or `layouts_since`.  (Open questions 29 to 31 are
  named by another session's work not yet committed.)
- **Tested:**
  - holt's gate on cinqcent (holt-test.sh from a private tree of
    bbe7d882 plus these files, under `cmp-run.sh --reserve 2 4`, WEAR_TAG
    `oq2122rev:holt`): cargo-test 0 (1314 passed, 0 failed, 6 ignored),
    golden-plans 0 (122 plans of 107 dumps, 0 differ, 0 break an
    invariant), redact-corpus 0.  redact-raw skipped (no raw dumps).
  - bko-rescue on czerny (Rust 1.85.1): cargo build without warnings,
    cargo test 313 + 15 passed, abi/check.sh ok (54 facts, 10 symbols),
    pty-test.py, demo-test.py and app-test.py 0 failed, holt_schema.py
    over the scenarios 459 checked, 0 problems.
  - On the Mac: test_marker.py, test_img.py and test_boot_console.py,
    196 tests OK (18 skipped).
- **Not run:** a real image boot (none rebuilt).  The next image round
  takes boot-test.py's new cut with it.

### What the review of open questions 18 and 19 changed

Fixed 2026-11-26, after two reviews of 547cec4 and 06f154f ("holt, rescue: review fixes for oq18-19"):

- **bko-rescue, `system_too_big`:** the words no longer offer "another
  stick that holds this machine's layout" and then say no stick can
  hold it.  For that code, the Machine notice (from a bko-holt that
  can't read a backup's own layout) and Disks' `no_layout` say: restore
  with a stick that has a newer image, whose bko-holt reads the layout
  from the backup.  With the backup asked and holding none: go back and
  choose a newer backup.  (`strings.rs`'s `NOT_FROM_BACKUP_TOO_BIG`,
  `NO_LAYOUT_ON_STICK_FIRST_TOO_BIG`, `NO_LAYOUT_IN_BACKUP_FIRST_TOO_BIG`;
  `stick.rs`'s `Machine::layout_too_big`.)
- **bko-rescue, Back from the notice** keeps the pick: Machine is drawn
  again with the focus on the machine picked (`mod.rs`'s
  `machine_focus`), not on the first row.  Shell does the same.
- **bko-rescue, words:** a row `none` says "the file this stick keeps for
  it (its system.json) carries none", not "its settings" (settings.json
  is).  `FROM_BACKUP` says a backup *can* hold its own copy of the
  layout, not that each one does.
- **bko-holt, `stick_write`'s words** for `WithoutLayout` no longer say
  "which bko-rescue can't do yet": the backup keeps the whole file, and
  bko-rescue reads the layout from it at restore time (true since open
  question 15).  Only the words changed.
- **holt_schema.py:** a `system_too_big` row's `bytes` must be over 64
  MiB (`SYSTEM_MAX`), as bko-holt filters it; new bad case
  `stick-invalid/06-stick-too-big-bytes`.  It also checks that holt's
  `LAYOUT_LEFT_OUT_CODES` and rescue's `LEFT_OUT_CODES` are its own
  list, when it runs from a whole tree.
- **record-stick.py and scenarios/README.md** warn that `three()`'s
  machines carry no layout: re-recorded with a current bko-holt, every
  row becomes `none`, and the tests that pick from them meet the notice.
- **Docs:** rescue-screens.md's "1. Machine" shows the notice and its
  buttons.  stick-config.md names `layout_left_out` where "the member"
  was unclear, and no longer says the stick can't restore the disks
  until the layout comes from the backup.  Open question 24 now says
  what keeping the older copies buys.
- **Declined:** making the row's `layout` required in holt_schema.py.
  Recordings from older bko-holt rightly lack it, and bko-rescue must
  keep reading them; holt's own goldens catch a bko-holt that drops it.
- **Tested:** bko-rescue's two open question 18 tests extended
  (`system_too_big` never offers another stick, on Machine and on Disks;
  Back keeps the focus on the machine picked), app-test.py's
  `test_machine_no_layout` checks the focus after Esc, and the golden
  `app-machine-no-layout.utf8-colour` re-blessed for `FROM_BACKUP`'s
  sentence alone.  holt's `write_time_stick_write` checks the new words.
  The holt gate on cinqcent: cargo test 985 passed, 0 failed, 4 ignored;
  110 golden plans of 98 dumps, 0 differ; redact-corpus passed.
  bko-rescue on czerny (Rust 1.85.1, a clean target): cargo build
  without warnings, cargo test 304 + 15 passed, abi/check.sh ok (54
  facts, 10 symbols), pty-test.py 117 ok, demo-test.py 383 ok,
  app-test.py 348 ok, each 0 failed; holt_schema.py over the scenarios,
  holt's fixtures and corpus 545 checked, 0 problems.  Not run: a real
  stick.

### What RT10l built

Built 2026-12-07 (aa54ac78).  The dump has two new top-level sections,
`keyboard` and `time`, after `boot`, on every platform `dump` runs on:
Linux (`report.rs`), and FreeBSD, NetBSD, OpenBSD, DragonFly, illumos
and Haiku (`other/mod.rs`'s `frame`).  The offline dumps (Redox, Sculpt,
Tiny Hat) get neither.  The schema stays 1.

- **`keyboard` (`src/keyboard.rs`):** `console` (the file the console
  map comes from, its native name, and a `vconsole.keymap` on the
  kernel command line), `boot_prompt`, `xkb` (X's or the console's XKB
  setting), `desktop`, `at_setup` (always null from `dump`), `canonical`
  (`xkb` first, else the console map mapped) and `notes`.  Linux reads,
  first found: vconsole.conf, conf.d/keymaps, rc.conf, sysconfig/keyboard,
  conf.d/loadkmap, rc.d/rc.keymap, then `/etc/default/keyboard` (no
  native name).  FreeBSD and DragonFly read rc.conf(.local) `keymap`,
  NetBSD wscons.conf `encoding`, OpenBSD `/etc/kbdtype`, illumos
  `svcprop -p keymap/layout svc:/system/keymap:default`.  Native names
  map to XKB through systemd's kbd-model-map table (Linux) and word and
  variant rules (the BSDs and illumos).
- **`boot_prompt`:** where a start-up passphrase is typed and with which
  map.  Linux: none unless crypttab, a LUKS container or a ZFS
  `keylocation=prompt` says one is asked; then GRUB (cryptodisk; US
  unless grub.cfg loads a keymap) or the initramfs, by builder:
  initramfs-tools `KEYMAP=y` from the last file mkinitramfs reads (a
  package's `conf-hooks.d` comes after initramfs.conf) with
  console-setup installed (`/etc/default/keyboard`'s layout, not X11's
  own; not known where its `KMAP` names a map instead), dracut's i18n
  module, mkinitcpio's
  keymap or sd-vconsole hook before encrypt, booster `vconsole: true`,
  mkinitfs's keymap feature.  FreeBSD with GELI: the loader, US.
  OpenBSD with softraid CRYPTO: boot, US.  `boot_prompt.xkb` is new to
  the spec: the prompt's layout in XKB's names.
- **`desktop`:** only with `dump --keyboard-desktop` (open question 3).
  It reads the homes of /etc/passwd's users with uid 1000 to 59999 (at
  most 64): KDE's kxkbrc, Xfce's keyboard-layout.xml, sway, Hyprland,
  COSMIC, and GNOME's dconf `user` database (GVDB read by bko-holt).
  Each layout once, with its source, never a user name or a path.
- **`time` (`src/tz.rs`):** `zone` and `zone_from` (the
  `/etc/localtime` link, a hint file, a content match against the
  zoneinfo tree, or none), `zone_file`, `posix_rule` (the TZif footer,
  read by bko-holt), `utc_offset_seconds` and `abbreviation` worked out
  from the rule at `measured_at` (the dump's `generated`), and `rtc` with
  `rtc_from`.  The BSDs read their own files: `/etc/wall_cmos_clock`,
  NetBSD's `rtclocaltime`, OpenBSD's `kern.utc_offset`.  illumos reads
  `/etc/default/init` `TZ=` and `/etc/rtc_config`.  Haiku reads the zone
  from "Time settings"; no rule.
- **`stick --json`:** a machine's `keyboard` and `time` are its
  system.json's own when not null, else the layout's dump's
  (`SECTIONS_FROM_LAYOUT`).  So the screens use them now, before the
  backup tool copies them.
- **bko-rescue:** the start-up keyboard prompt reads
  `boot_prompt.xkb` first, then the old guess.  The Machine, Repository
  and Snapshot screens already read `keyboard` and `time` from `stick
  --json`; they now get real values instead of US English and UTC.
- **judge.py:** `IGNORED` takes `time.measured_at`,
  `time.utc_offset_seconds` and `time.abbreviation`.
- **holt_schema.py:** the two sections' shapes, in the stick's rows and
  in a dump (`bko-holt` documents).
- **Fixtures:** `holt/tests/fixtures/dump-sections-json/`, one golden per
  platform (six Linux ones: Debian, Arch, Fedora, Alpine, GRUB
  cryptodisk, an empty root).  The arm64 corpus dumps carry the sections
  now; their plans changed only in `layout.sha256`.

**Defaults chosen** (each said once here):

- `stick --json` falls back to the layout's sections
  (`SECTIONS_FROM_LAYOUT`, `stick.rs`).
- `rtc_from` is `default` where no file says, and the system's default
  is UTC.
- A Linux system counts as asking at start-up only for crypttab, LUKS or
  a ZFS prompt key.  Plymouth isn't told apart from the plain prompt.
  (The review of RT10l places each container instead: below.)
- An initramfs builder bko-holt doesn't know gives `us_fallback` null.
- NetBSD, DragonFly, illumos and Haiku get `boot_prompt.where` none:
  bko-holt restores no encrypted start-up there.
- Haiku's zone is read from a binary settings file by looking for an
  Olson name after `timezone`: low confidence, null when not found.
- `desktop`'s sources are the six named above.  GNOME reads only the
  user's dconf file, not system defaults.

**Spec problems:**

- `at_setup` has no reader yet: bko-rescue's offer uses `canonical`
  (rescue-screens' open question 12).
- J15's *Check* on illumos is settled: on omnios60, `svcprop` gave
  `US-English`, which maps to `us`.
- Haiku's "Time settings" format is unverified: haiku6 has no such file,
  so its zone is null.
- On the guests, three facts stay null or unknown, as the files say:
  freebsd15 and dragonfly6 have no `/etc/localtime` (libc then uses UTC,
  and bko-rescue shows UTC); omnios60 has no `/etc/rtc_config`, so `rtc`
  is unknown; haiku6 has neither zone nor RTC setting.

**What waits:**

- The backup tool: copying the dump's sections to system.json's top
  level and filling `at_setup` (stick-config.md says how), and whether
  it passes `--keyboard-desktop` (open question 33).
- An image and release round: holt-bin and rescue-bin aren't rebuilt or
  promoted, so images still carry a bko-holt without the sections.  Until
  then a stick's layouts have none and the screens say US English and
  UTC, as before.

**Tested:**

- The holt gate on cinqcent (holt-test.sh, Rust 1.85.1): cargo test
  1323 passed, 0 failed, 6 ignored (lib 1252 passed, 3 ignored); 122
  golden plans of 107 dumps, 0 differ, 0 break an invariant;
  redact-corpus passed; redact-raw skipped (no raw dumps).  The three
  `unused_qualifications` warnings in stick.rs's tests are older.
- bko-rescue on czerny (Rust 1.85.1): cargo build without warnings,
  cargo test 314 + 2 + 5 + 2 + 6 passed, abi/check.sh ok (54 facts, 10
  symbols), pty-test.py, demo-test.py and app-test.py each 0 failed;
  holt_schema.py over the scenarios and holt's fixtures 492 checked, 0
  problems, and over the corpus dumps 108 checked, 0 problems.
- HoltTest2 run t2h-20261207T0706-684a, one guest per platform, with
  this tree's bko-holt (code 1b53ffc): gate:holt PASS; debian13,
  freebsd15, netbsd11, openbsd8, dragonfly6 and haiku6 PASS; omnios60
  FLAKY-FAIL: the first run's restored kernel panicked at boot
  (`hment_remove() missing in hash table`, a guest kernel flake, not
  the dump), the rerun PASS.  Each judge compared the two dumps with 0
  differences.  holt_schema.py over the 13 dumps those runs kept: 0
  problems.
- Not run: HoltTest1 by hand (HoltTest2's cells run it); a real stick;
  a desktop machine with `--keyboard-desktop` (fixtures only).

### What the review of RT10l changed

Built 2026-12-07 (d7bffdb1), from two reviews of aa54ac78 and 52cfda14.

- **Who asks at start-up (Linux, `keyboard.rs`'s `linux_asks`):** each
  container is placed.  The initramfs asks for the containers under / and
  /usr (found through the dump's `slaves` from the mount's device, a
  btrfs or bcachefs file system's other members, a ZFS pool's), for
  crypttab's entries with `initramfs`, and for a ZFS root's key (a
  `prompt`, or Ubuntu's keystore, `file:///run/keystore/...`).  The
  running system asks after switch-root, with the console's map, for
  crypttab's other entries and for other ZFS keys read at a prompt:
  `boot_prompt.where` `system` (new), its `xkb` the console's keymap,
  else Debian's setupcon map (as in the initramfs), else US.  Nothing is
  asked for a crypttab
  entry with `noauto` or with a key (a key file, random keys for swap),
  or for a LUKS container no one opens at start-up.  Both prompts in one
  layout: the initramfs's answer, its `why` naming both.  In different
  layouts, or one not known: `xkb` and `us_fallback` null, a note, and
  bko-rescue offers neither (open question 34).  A dump with nothing
  mounted at /: the old rule.
- **GRUB:** its own prompt only with `GRUB_ENABLE_CRYPTODISK=y` and a
  LUKS container under /boot (under / when /boot isn't its own).  A
  grub.cfg `keymap` counts only with `terminal_input at_keyboard`, and
  `.gkb` comes off the keymap's name.
- **`console.cmdline`:** from the boot entries (/etc/kernel/cmdline,
  /etc/default/grub's `GRUB_CMDLINE_LINUX` and `_DEFAULT`, the BLS
  entries' `options`), not /proc/cmdline, which is the running kernel's
  (in a stick's chroot, the stick's).  None when they disagree.
- **`why`:** each value taken from a file is at most 64 printable bytes,
  else `?`; `builder` too.
- **The BSDs:** FreeBSD counts only GELI providers a passphrase unlocks
  (`keyed_by` not `keyfile`).  OpenBSD counts softraid CRYPTO and RAID1C,
  not one with a key disk.
- **`desktop`:** at most 16 lists of 8 layouts, with a note when cut;
  null when no user's home is there; illumos's users from uid 100.  The
  users' files are opened with `O_NOFOLLOW | O_NONBLOCK` and their type
  checked on the open file (`Sys::read_user_file`), so a link or a FIFO
  put there is refused, not followed or waited on.
- **`dump --keyboard-desktop --disk`:** refused, exit 2.
- **`time`:** a hint file (/etc/timezone, /var/db/zoneinfo,
  sysconfig/clock) that disagrees with a copied /etc/localtime yields to
  the content match; one whose zone file isn't there is kept.
- **`stick --json`:** a layout's section over `SECTION_MAX` is passed as
  null, and the row stays choosable.  One of system.json's own over it
  still makes the row unreadable.
- **bko-rescue and holt_schema.py:** `system` is a known `where`; the
  tests cover it and the two-prompt case.  time.rs's comment says what a
  machine has before the backup tool.
- **Docs:** this file's flags list and code table, rescue-screens.md's
  item 6, rescue-tui.md, stick-config.md, holt/README.md.  lib.rs's
  module order.

**Defaults chosen** (each said once here):

- A crypttab entry with a key file asks nothing, for / too: its key is
  in the initramfs, as on the test guests (chimera-uefi,
  gentoo-systemd).
- The initramfs's containers are those under / and /usr, crypttab's
  `initramfs` ones and a ZFS root's key.  A resume device the initramfs
  also opens isn't counted.
- A LUKS container under / that crypttab doesn't name is asked for by
  the initramfs (Arch's `cryptdevice=`, `rd.luks.uuid=`).
- When GRUB asks, its prompt is the answer, as before; an initramfs
  prompt after it isn't compared.
- Ubuntu Core's FDE and the ostree systems (no / in their dumps' mounts)
  keep the old rule.

**Declined:**

- An explicit `keyboard: null` in system.json stopping the layout's
  fallback (the second review's finding 1): with an oversized layout
  section passed as null nothing needs it, and a null stays absent, as
  `layouts_since`'s does.
- Refusing links in a home's middle parts (a `.config` that is a link):
  only XKB names after known keys come out, so little can leak; the
  final-link and FIFO checks close the hang.
- More HoltTest2 cells for the Linux prompt rules (the second review's
  finding 6): the guests' restored dumps carry the same files, so a
  judge can't tell a wrong rule from a right one.  A test over the
  corpus dumps' real storage (`corpus_storage_placed`) covers the
  placing; the builders' file rules stay fixture-tested.

**Pre-existing, low, not fixed:** the three `unused_qualifications`
warnings in stick.rs's tests (26a79e4a).

**What waits:**

- The fingerprints: judge.py's `IGNORED` change (RT10l) moves
  fingerprint.py's `rules` hash, so the next t2 plan says "fingerprint
  rules changed: run t2 guest-fingerprints --reproject".  `keyboard.*`
  and `time.*` enter the layout digest (`LAYOUT_DROP`), so every guest's
  `holt.digest` moves once, when the next image round's dumps carry the
  sections.
- Ubuntu 24.04 (initramfs-tools), whether its initramfs loads a keymap
  with `KEYMAP=n`: answered 2026-12-23 from the packages' sources (QA 29;
  no guest was booted to see it).  It does, and so does Debian's,
  wherever the initramfs asks for a passphrase:
  - mkinitramfs reads the packages' `conf-hooks.d` last, and
    cryptsetup-initramfs's says `KEYMAP=y` and `FRAMEBUFFER=y`, whatever
    initramfs.conf says (sources.debian.org, cryptsetup 2:2.6.1 and
    2:2.7.5; noble's 2:2.7.0 has the file).  OpenZFS's `zfs` says the
    same (contrib/initramfs).
  - Debian: initramfs-tools' `hooks/keymap` then has setupcon
    (console-setup) compile the map from `/etc/default/keyboard`.
  - Ubuntu: its initramfs-tools has no such hook, but
    keyboard-configuration has: `hooks/console_setup` and an `init-top`
    script load the map setupcon saved wherever `FRAMEBUFFER` is set
    (packages.ubuntu.com's noble file list; patches.ubuntu.com,
    console-setup).
- An image and release round, as for RT10l.

**Tested:**

- The holt gate on chopin (holt-test.sh, from a private tree of HEAD
  and these changes, Rust 1.94.1): cargo test 1332 passed, 0 failed, 6
  ignored (lib 1261 passed, 3 ignored); 122 golden plans of 107 dumps, 0
  differ, 0 break an invariant; redact-corpus passed; redact-raw skipped
  (no raw dumps).  `cargo +1.85.1 test` (every target but the golden
  plans): the same counts.  The three `unused_qualifications` warnings
  are the older ones.
- The goldens re-blessed on purpose: linux-debian, linux-arch,
  linux-alpine and linux-grub-crypto (`why` names the container; the
  fixtures now carry real mounts and dm devices), openbsd (`why` names
  RAID1C).
- bko-rescue on czerny (Rust 1.85.1): cargo build without warnings,
  cargo test 314 + 2 + 5 + 2 + 6 passed, abi/check.sh ok (54 facts, 10
  symbols), pty-test.py, demo-test.py and app-test.py each 0 failed.
  holt_schema.py over the scenarios and holt's fixtures: 492 checked, 0
  problems; over the corpus dumps: 108 checked, 0 problems.
- Not run: HoltTest2 or HoltTest1 (see "Declined"), a real stick, a real
  desktop machine with `--keyboard-desktop`, an Ubuntu 24.04 guest.

### What RT10m built

Built 2026-12-07 (e1e32776).  The dump has each mount's size and space
used on every platform, and each imported pool's figures.  The schema
stays 1: new keys only.

- **Mounts off Linux:** `size_bytes`, `used_bytes` and `available_bytes`
  on each mount of FreeBSD (and HardenedBSD, GhostBSD), NetBSD, OpenBSD,
  DragonFly and illumos from `df -Pk MOUNT` (`Sys::df_usage`, run through
  the runner with its time limit, so a hung NFS mount can't hang the
  dump), and on Haiku from `df MOUNT`'s exact block counts
  (`other/haiku.rs`'s `usage`).  Every platform shares
  `other::add_usage`.  Left without figures: the file systems in
  `other::NO_USAGE` (kernel ones, tmpfs and mfs, nullfs, null and lofs,
  autofs, mqueuefs, Haiku's packagefs), a mount another mount at the
  same point hides, and one df gives no answer for (a warning when df
  ran out of time).
- **Pools:** each `storage.zfs.tools.imported_pools[]` has `size`,
  `allocated` and `free` in bytes (null where `zpool get` didn't say), on
  Linux too.  `properties` still leaves `allocated` and `free` out.
- **The verdicts:** `sizes[].used_bytes` and the plan's
  `disks[].source.largest.used_bytes` use the new figures where no
  mount on the partition had them (`fit::used_beyond_mounts`): a pool on
  one partition gives its `allocated`; a partition holding a disklabel
  gives its label partitions' mounts added up.  The verdict stays fit's:
  `cant_resize` for a smaller disk (`other_family` on the other systems,
  a pool there included; `member` for a pool on Linux) and `bigger` for
  a bigger one.  These figures reach `plan --json` only: no screen of
  bko-rescue shows them yet (open question 36).
- **judge.py:** `IGNORED` takes `imported_pools.N.allocated` and `free`.
  The mounts' three figures were in it already, by name; a pool's
  `size` is compared.
- **holt_schema.py:** a dump's mounts' and pools' figures, where given,
  are numbers.

**Defaults chosen** (each said once here):

- The BSDs and illumos use `df -Pk`, not a statfs/statvfs call: one
  parser, the runner's time limit, and no per-platform struct layout.
  The figures are whole KiB.
- Haiku uses `df MOUNT`'s detailed form, and only when its `Mounted at`
  is that mount.  Available is free (BFS keeps no root reserve).
- `NO_USAGE` lists the mounts left out (`other/mod.rs`).
- The pool figures come from the `zpool get -p` the dump already runs,
  not a second `zpool list -Hp`: the same numbers.
- A pool of more than one device gives no partition a space used: its
  share on each isn't known.

**Spec problems:**

- The spec said the waiting verdicts use the figures.  They do, for
  `used_bytes`, but fit still refuses a smaller disk on those systems and
  for a pool, so the verdict doesn't change.  Open question 35 asks
  whether fit should learn their tables.
- The spec named `statfs` and `statvfs`; `df -Pk` gives the same
  figures (checked on omnios60: `/usr/bin/df -Pk` is POSIX's form).

**What waits:**

- The backup tool: nothing of its own.  It runs `dump`; a bko-holt with
  RT10m puts the figures in each new `layout`.
- An image and release round: holt-bin isn't rebuilt or promoted, so
  images still dump without the figures, and the stick's plans off Linux
  carry no space used until then.  In that round, each ZFS guest's
  holt.digest moves once (a pool's `size` is a new, compared key), so
  those holt cells run again; and `t2 guest-fingerprints --reproject`
  runs, as judge.py's rules changed (t2h-20261207T0854-2cd5's report
  says so).
- DragonFly: `testvm/holttest1d/holt-ref.py run dragonfly --repin`, then
  HoltTest2 on dragonfly6.  No DragonFly restore was judged at RT10m.
- The corpus: its dumps of the other systems predate RT10m, so no golden
  plan carries the figures until a round refreshes them;
  `plan_json`'s tests put figures in by hand meanwhile.
- Open question 35 (fit for the other systems and for ZFS) and open
  question 36 (the space used on the screens).

**Tested:**

- The holt gate on cinqcent (GateTest2 gate:holt, run
  t2g-20261207T0855-06fd, Rust 1.85.1, from a private tree of HEAD
  b8d0cdb8 and these changes): PASS.  cargo test 1335 passed, 0 failed,
  6 ignored (lib 1263 passed, 3 ignored); 122 golden plans of 107 dumps,
  0 differ, 0 break an invariant; redact-corpus passed; redact-raw
  skipped (no raw dumps).  The three `unused_qualifications` warnings in
  stick.rs's tests are older.
- New tests: `other::tests::mount_usage`, `haiku::tests::df_volume`,
  the DragonFly and Haiku report tests (a mount's figures, devfs not
  asked), `scenarios::zfs_root` (the pool's figures),
  `plan_json::other_systems_verdicts_use_their_figures` (nine corpus
  dumps of the other systems, figures put in: `cant_resize` and
  `bigger` with the space used), judge-test.py's `PoolFigures` (2 OK).
- HoltTest2 run t2h-20261207T0854-2cd5 with this tree's bko-holt (code
  b3042db): gate:holt PASS; freebsd15, hardenedbsd15, netbsd11,
  openbsd8, omnios60, haiku6 and debian13-zfs PASS.  Each judge compared
  the two dumps with 0 differences, the pools' `allocated` and `free`
  ignored.  Every mount with storage had its three figures in both
  dumps; devfs, kernfs, ptyfs, procfs and tmpfs had none; each pool had
  `size`, `allocated` and `free`.  holt_schema.py over the 14 dumps: 0
  problems.  debian13-zfs's row doesn't count for the ledger (its key
  differs from the plan's), as is usual for an uncommitted tree.
- dragonfly6 was skipped there: the cross build's toolchain kind no
  longer matches testvm/test2/holt/builds.json (`holt-ref.py run
  dragonfly --repin` is due; not run here).  Instead bko-holt was built
  natively in dragonfly6 (build-holt.sh, its packaged Rust 1.98.1) and
  `dump` run on a snapshot of the guest: `/` (HAMMER2) 517931008 bytes
  used and `/boot` (UFS) 171096064, matching `df -Pk`; devfs, procfs
  and tmpfs none; no warnings.  No restore was judged on DragonFly.
- holt_schema.py over the scenarios and holt's fixtures: 492 checked, 0
  problems.  bko-rescue wasn't rebuilt: nothing in rescue/ changed.

**Review fixes** (2d497576, 2026-12-07):

- `NO_USAGE` takes autofs (OpenIndiana's `/net` and `/home` had got
  zeros, and a df on a direct map's point could mount a share), NetBSD's
  and DragonFly's `null` and FreeBSD's mqueuefs.  `add_usage` doesn't
  ask about them at all.
- A df that runs out of time warns, as Linux's statvfs does: "MOUNT: no
  answer from df in 30 s (a hung NFS or FUSE mount?); its usage is left
  out".
- `fit::used_beyond_mounts` finds a partition's pool by its GUID (the
  content's `pool_guid`, `pools_from_labels[].pool_guid`, the imported
  pool's `properties.guid`), so a stale exported pool of the same name
  neither lends nor takes a figure; with no GUID, by name only when one
  pool has it.  A label partition is a slice's when its name is the
  slice's and one letter (vbd0s10a isn't vbd0s1's), and the start-sector
  test can't overflow.
- judge.py's `NEW_FIELDS` takes `imported_pools.N.size`: a source dumped
  by an older bko-holt lacks it.  `properties.size` is still compared.
- Tests: `other::tests::mount_usage` (autofs, null, mqueuefs never
  asked), `sys::tests::df_usage_says_a_hung_mount`,
  `fit::tests::used_beyond_mounts_matches_pools_by_guid` and
  `used_beyond_mounts_sums_only_the_slices_label`,
  `plan_json::other_systems_plan_largest_uses_their_figures` (the plan
  document's `largest.used_bytes`: freebsd15, omnios60, openbsd8,
  dragonfly6 with figures, omnios60-mirror none), judge-test.py
  `PoolFigures.test_source_from_before_rt10m`.

### What RT10n built

Built 2026-12-07 (ef6b1f6d).  J16 as recommended: a new `--fit
SRC=PCT|fill`, `--fit-largest` unchanged, so text-mode plans don't change
(0 golden plans differ).

- **The flag** (load/mod.rs): `--fit SRC=PCT`, PCT 1 to 99 with an
  optional `%` (`FIT_PCT_MAX`), or `--fit SRC=fill`, once per source disk.
  `Opts::fit_by` gives a disk its own `--fit`, else `--fit-largest`'s.
  Defaults chosen here: the two flags may be given together, a disk's own
  `--fit` winning; an SRC that isn't a disk of the layout is refused
  (`fit_refused`, reason `other`); `--fit` with `--reformat` is refused as
  `--fit-largest` is; SteamOS refuses `--fit` as it refuses
  `--fit-largest`; KDE Linux's problem names the flag given.
- **fit.rs:** a `By` (`Largest(pct)`, `Pct(pct)`, `Fill`) goes with each
  pair (`fit_each`).  `Fill` has no cap: a bigger disk's room all goes to
  the largest partition (an MBR's reach still limits it), and a smaller
  disk shrinks as far as the data test lets it.  An LV that gives up
  extents has no cap either.  Problems and notes name the disk's flag
  (`By::relabel`); `--fit-largest`'s texts are as they were.
- **`wrote`** tries `Pct` 1 to 99, then `Fill`, and says which (`By`);
  sizes that come out the same are tried once.  The partition record
  gains a `fit FLAG` line per fitted disk; `load_wrote` compares the
  record without it, and `fitted_already` names it (`flag`).  A table
  written at 51 to 99 %, with `fill` or with one disk's own percentage is
  recognised (status.rs's `a_fitted_table_needs_the_same_flag_again`).
- **The verdicts:** a smaller disk's `fit_pct` is searched 1 to 99, so a
  shrink of 51 to 99 % is `smaller`; `beyond_limit` is only past 99 %.
  A bigger disk gets `grow` (above) from a `Fill` trial.
- **bko-rescue:** `holt_args::Load.fit` is per disk (`--fit sda=5`,
  `--fit sda=fill`), and a fix fits only that disk, so the "grows
  elsewhere" line is gone.  The much bigger screen offers "Grow / to N, to
  fill the disk" where `grow.possible`; the second plan with `--fit
  SRC=fill` runs only when that row is chosen, and if it's refused the row
  goes and the screen says why.  Review: "/ grows from X to Y, to fill the
  disk, as you chose."  `BEYOND_LIMIT` now says 99 %.
- **Tests:** fit's `fill_and_a_disks_own_percentage`,
  `a_table_fitted_by_fit_is_recognised` (70 %, fill, 99 %, 60 %),
  `the_verdict_says_how_far_fill_grows`; status.rs's fitted-table test at
  8, 51, 99 % and fill, and the record's flag; plan_json's past-half
  verdict.  bko-rescue's `the_crucial_grown_to_fill_then_review_says_so`
  and the sizes test's past-half decide screen (goldens
  `app-decide-past-half`, `app-review-grow`; `app-beyond-limit` dropped).
  The fixtures (make-disk-fixtures.py) and holt_schema.py's `grow`.
  HoltTest1 gains `HT_FIT=fill` with `HT_VARIANT=bigger`: load gets
  `--fit SRC=fill` per disk and judge.py no `--fit-pct`.
- **Waits for a release round:** bko-rescue now passes `--fit`, which the
  shipped bko-holt lacks, so holt-bin and rescue-bin go out together.
- **Run 2026-12-07:** holt's gate on Chopin (1308 unit tests pass, 122
  golden plans of 107 dumps, 0 differ); bko-rescue on Czerny (build with
  no warnings, cargo test, abi/check.sh, pty-, demo- and app-test.py, the
  schema check over 500 scenario files); HoltTest1 `HT_VARIANT=bigger
  HT_FIT=fill` on Chopin, `debian13` and `rocky10-lvm`, PASS.  Not run:
  the BSD and offline drivers (fit is Linux only), HoltTest2.

### What RT10o built

Built 2026-12-07 (2ed75ba4 holt, 4cca9845 bko-rescue, c69a7240
HoltTest1).  J14 as recommended.  Open's commands are a list of their
own, so open adds nothing to the text plans, the plan document or
`plan_sha256`.  The main restore's `--target-metadata` (below) is in
every plan, so every golden plan was blessed again for that one flag.

- **The stage** (load/mod.rs): `Stage::Open` between assemble and format,
  not in `Stage::WRITING`: `--only open` runs it, `--through open` is
  refused.  Its commands are `Built::open`, pushed by each assemble
  builder beside what it makes (load/open.rs), in assemble's order.
- **The openers**, each after its members' read-backs and each skipped
  when it is open already, so open runs again safely:
  - md: `mdadm --assemble NODE --run --uuid=U MEMBERS`, after stopping an
    array the rescue system assembled from those members under another
    name; of an array that can do without a member (RAID 1, 4, 5, 6, 10)
    the MEMBERS with U alone, and a `warning` names each that it runs
    without, blank or behind the others (QA 3, `without_some`);
  - LUKS: `cryptsetup open [--key-file=K] DEV NAME` (a kept header's too);
  - LVM: `vgchange --devicesfile "" --devices PVS --activate y
    --ignoreactivationskip VG`, and `lvchange -p rw` first for an LV the
    layout keeps read-only (assemble's closers made it so);
  - ZFS: `zpool import -f -N -o cachefile=none -R TARGET -d DEV... ID`
    (`-t ID HERE` for a pool imported under another name; illumos `-d
    /dev/dsk`), each encryption root's `zfs load-key -L file://KEY`
    (`--key-file`'s, else load's temporary key), assemble's mountpoint,
    the zvols' wait on Linux.  On Linux, with the source pool's hostid
    in the dump (`storage.zfs.pools_from_labels[].hostid`, its label's,
    1 to 2^32-1), the import runs, as assemble's `zpool create` does,
    with `/sys/module/spl/parameters/spl_hostid` set to it and put back
    after, so the restored labels carry the source's hostid, not the
    rescue system's (stick-stacks F6, the user 2026-12-16); when the
    parameter can't be set it warns and goes on.  The `sh -c` around it
    (`under_hostid`) loads spl first (`modprobe zfs`), holds
    `flock /run/bko-holt-spl-hostid.lock` from the save to the put-back
    (two loads in one kernel take turns; the zpool doesn't hold it), and
    puts the value back once however it ends: the zpool's end, or a
    SIGHUP, SIGINT or SIGTERM to the shell (taken when the zpool has
    ended; it then exits 128 + the signal's number); a put-back that
    fails is a warning;
  - GELI: `geli attach` with the key arguments assemble used (none,
    attended: geli asks);
  - softraid: `bioctl -c C -l CHUNK [-p PASS] softraid0`, the passphrase
    through assemble's mode-600 copy, only when the chunk holds softraid
    metadata (`marcCRAM` at block 16: bko-holt's probe has no softraid,
    and bioctl would make a new volume on a chunk without).
- **The read-back** (readback.rs `identity`): a member still holds the
  layout's container type and identifier (a pool's GUID, or its name
  where the GUID isn't kept); nothing a run changes (md's events, a
  pool's txg).  A difference stops the stage, "left alone, nothing
  opened on it"; of a member that its array can do without it's a
  `warning`.
- **The open gate** (target.rs): `resumable` (the layout's table,
  `is_ours`, not `same_identity`) and, under `--json`, `open_gate` in
  place of `erase_gate`: a target with no record that isn't resumable is
  `open_refused` (`why` `table`, `not_ours`, `same_identity`).  Both
  modes: `key_lost` (status.rs `lost_key_problems`) for a container whose
  only key was load's temporary one, gone after a reboot, or (LUKS, GELI)
  replaced by boot's restored key file.
- **Adoption** (exec.rs): after open's commands and its read-back
  (assemble's row done), each target with no record that `resumable`
  takes gets its partition record, as partition writes it, and
  `RUN_DIR/opened` is written (`status::opened_marker`; partition removes
  it).  Text mode and `--json` alike, so the stages after it pass J19's
  gate.
- **status** (status.rs): `Reading::openable` (what assemble made is there,
  closed, on the layout's tables); Go on opens when that holds or an
  unrecorded target is resumable, and `resume.stages` lists what Go on
  runs ("The documents", `resume`).  The temporary keys' check is
  `key_lost`'s then.  `remake_after_restore` isn't asked when Go on
  opens (it runs neither assemble nor format), and its text lost "the
  open stage isn't in this bko-holt".  With the `opened` mark and no
  boot mark, `next` is the first of mount, restore and boot not done,
  else close: after a reboot close's row reads done (nothing is open),
  which said `all_done`.
- **The restore's root** (commands.rs): the main restore always passes
  the archiver's `restore --target-metadata` (rustic-bko and restic-bko,
  both since November 2026), so the target's root gets the snapshot's
  root's owner, mode, times, extended attributes, ACLs and flags, set
  last, whatever is in it.  A fresh root got them without the flag.  A
  restore run again over a root it already filled (Go on after a reboot,
  or Try again after a failed restore) didn't: HT_RESUME's first runs
  found `/`'s mtime and atime as the second session left them (fsmeta
  `DIFF mtime (dirs): .`), and a run without the reboot didn't.  Before,
  only a btrfs layout with an alias left out passed it.
- **The rest:** `wrong_passphrase` for open's `cryptsetup open` (exit 2),
  open's events on assemble's row in `state_of`, `features` gains
  `open_stage` (stick-config.md's `holt_features`), holt_schema.py's
  `resume.stages`.
- **Defaults chosen here:** open's commands aren't in the text plan, the
  plan document or `plan_sha256` (open question 38; since its build,
  2026-12-09, the plan document lists them as `open`); a target is
  taken only by `resumable`, never the source's own disk, so the
  commonest bare-metal case (the machine's own disk, rebooted) gets Start
  again alone (open question 39); Go on after a reboot never runs
  format, and with nothing to open the file systems must all be there;
  adoption writes records in text mode too; the softraid magic check;
  `found_earlier` in bko-rescue needs partition's row done.
- **bko-rescue:** rescue-tui.md's "What RT10o's open stage changed".
- **Tests:** load/mod.rs's stage order and `--through open`; open_stage.rs
  over every corpus dump (open makes nothing, opens every container
  assemble makes, each read-back before its opening; luks, md, lvm, zfs
  and geli all met); status.rs's `a_reboot_goes_on_by_opening`,
  `the_open_gate`, `a_reboot_with_a_luks_container`; readback.rs's
  `a_containers_identity`; geli.rs's
  `open_attaches_with_the_key_it_was_made_with`; softraid.rs's
  `open_attaches_the_volume_only`; the status goldens' `resume.stages`.
  HoltTest1 gains `HT_RESUME=1` (ht1.sh, ht1-bsd.sh): after the restore
  stage the rescuer reboots, `status --json` must say Go on with `open`
  first, then open, mount, restore (again, over the copy), boot and close
  run, and verify judges the result.  ht1-bsd.sh's reboot is a power
  cycle (QEMU stopped and started again on the same disks) through
  console-boot.py: the rescuer's FreeBSD boot blocks ask for the restored
  GELI provider's passphrase.  Where no target carries the layout's
  identifiers (OpenBSD's MBR: open question 42) a reboot would get Start
  again, so the rescuer stays up, close runs, and open runs next in the
  same session.
- **Waits for a release round:** bko-rescue reads `resume.stages`, which
  only this bko-holt writes, so holt-bin and rescue-bin go out together;
  the images' markers list `open_stage` from the next image round.
- **Run 2026-12-07:** `HT_RESUME=1` on five guests.
  `debian13-stack` (md, LUKS, LVM) and `debian13-zfs` on Chopin: every
  stage PASS and verify PASS, once the restore passed `--target-metadata`
  (the first runs found `/`'s times off; a `debian13-zfs` run without the
  reboot didn't).  `freebsd15-geli` (a power cycle, the passphrase typed),
  `omnios60` (ZFS) and `openbsd8-crypt` (softraid: close, then open in
  the same session) on Cinqcent: every stage PASS; verify PASS for mtree,
  the restored boot, boot state and health, and FAIL only on the dump's
  `keyboard` and `time` sections, which the source dump lacks (the debug
  run's setup dumps with holt-bin's older bko-holt).  A `debian13-stack`
  run without the reboot on Cage failed on two `same_as` fields of the
  second ESP's files, which a run with it didn't show: not RT10o's.
  holt's gate on Copland: cargo test 1337 passed, 0 failed, 3 ignored;
  122 golden plans, 0 differ after blessing; redact-corpus passed.
  bko-rescue on Czerny: no warnings, cargo test 338 passed, abi/check.sh,
  pty-test, demo-test and app-test 0 failed, holt_schema.py 681 checked,
  0 problems.

#### RT10o's review fixes

Built 2026-12-07 (86f58c59 holt, c163b53d bko-rescue, 06763951 HoltTest1), after two reviews of
2ed75ba4, 4cca9845, c69a7240 and fd3acff5.

- **Open never takes a disk it can't tell from the source's own**
  (target.rs `other_disk`, `NotResumable::UnknownIdentity`).  Before,
  `resumable` refused only `same_identity`, which is false whenever either
  side lacks a WWID and a serial.  So a VM's virtio disk with no serial,
  a disk behind a bridge that hides it, or a dump without them was taken
  after a reboot.  On the machine's own disk, Go on then opened the old
  system and restored into its file systems without `--erase` (J19).
  Now a target is resumable only when it is known to be another disk:
  both have a WWID and they differ, or both a serial and they differ.
  Else open refuses it (`open_refused`, `why` `unknown_identity`) and
  status's `resume.go_on` is false.  status's `targets` gain `resumable`;
  bko-rescue's `earlier` needs it true (a bko-holt without it gives
  none).  Open question 39 covers this case too.  So Go on after a
  reboot needs disks with a serial or WWID that bko-holt reads.
  Bare-metal SATA, SAS and NVMe disks have them; QEMU's virtio disks
  didn't, since bko-holt read no virtio serial (open question 43; since
  its build, 2026-12-09, it reads `/sys/block/NAME/serial`).
- **An md or LUKS node there already must be on the members** (open.rs
  `on_members`).  Open skipped an opening when the layout's node was
  there, without asking what it was.  An old disk's array that udev
  assembled at the same node (load keeps the md UUID), or a container the
  user opened by hand under the crypttab name, then passed assemble's
  row, and the restore went into it.  Now, after the opening or its
  skip, each member must hold the node (sysfs `holders`), else the stage
  stops, naming both.  An array that can do without a member may be there
  without one, as long as nobody else is in it: it's stopped, for mdadm to
  choose the current ones, and in use it stops the stage.
- **Review passes over `remake_after_restore` when Go on opens**
  (bko-rescue review.rs).  In the same session, after close with the copy
  begun, status offered Go on by opening, but Review's plan, over every
  stage, had assemble run again, and Review blocked.  Go on's runs never
  run assemble or format.  So it passes over `only_copy`, too: after a
  reboot nothing says that load itself wrote the targets, and the plan
  asks about them where something was left out.
- **Go on reads this session's marks** (status.rs
  `resume_stages_opening`).  With the tree closed, the restore and boot
  rows are unknown.  Now a complete copy (its mark) isn't run again, nor a
  boot that ran.  With both marks only close is left: Go on is `close`
  alone (or nothing when all is closed), and opens nothing, so it needs
  no key.  Before, it copied everything again, or refused (`key_lost`)
  where boot had replaced a temporary key.
- **`Stage::runs`** is test-only, its doc as it is used (the tests' check
  of `resume.stages`).
- **layload.md's `open` row** said it writes nothing on disk but a pool's
  import.  It also starts md arrays (their superblocks' events), makes
  LVs that close made read-only writable again, sets a renamed pool's
  mountpoint, and stops arrays the rescue system assembled from the
  members.
- **HoltTest1 `HT_RESUME=1`** (ht1.sh, ht1-bsd.sh, ht1-lib.sh's
  `resume_refused`): close after restore, then status must go on by
  opening in the same session, and the stages it lists run (tagged
  `-2`).  Then the rescuer reboots (ht1-bsd.sh: the power cycle), status
  must refuse Go on (every target `resumable` false), and `--only open
  --json --commit` must exit 4 with an `open_refused` per target.  On
  OpenBSD (no target carries the layout's identifiers) open, mount,
  restore, boot and close run after close, as before.
- **Declined, with why:**
  - Practice mode (`BKO_HOLT_NO_COMMIT`): `--only open` adopts nothing,
    so Go on after a reboot fails at mount's dry run (`erase_required`,
    exit 4).  It fails closed, and a run that writes nothing can't carry
    the adoption.
  - The archiver's `--target-metadata` is checked only as far as
    `archiver_problem`'s "backotter": an archiver older than the flag
    fails the restore with its own unknown-option error.  The archiver
    ships with bko-holt (holt-bin, the images; rel16 has the flag), so a
    `restore --help` step in every plan isn't worth it.  (Since 2026-12-24
    the plan itself asks, before anything is erased, `archiver_lacks`: the
    failure came with the targets erased.)  The flag stays in
    text mode too: a fresh root got the same metadata before.
  - GELI's and softraid's wrong key in open: geli and bioctl give no exit
    of their own for it, so the failure stays `cmd_failed`.
  - illumos' import by name: with the old disk attached, holding a pool
    of the same name, `zpool import -d /dev/dsk NAME` finds two and
    fails.  That fails safe.  A directory of links to the leaves would
    avoid it, which needs an illumos run to prove.
  - HoltTest1 doesn't reboot mid-copy, after boot, or before format, and
    runs open in text mode; the unit tests cover `--json`.
- **Tests:** status.rs `a_reboot_goes_on_by_opening` (with serials; and
  without either side's, `unknown_identity`, nothing adopted),
  `a_reboot_with_a_luks_container`,
  `go_on_in_the_same_session_reads_the_marks`; open.rs
  `a_node_there_already_must_be_on_the_members` (the check run by sh
  over a stand-in sysfs); bko-rescue's plan.rs
  `go_on_after_a_reboot_opens` (no `resumable`, or false: no `earlier`)
  and the app test `go_on_after_a_close_opens_first` on the new scenario
  `app-rec-closed`; the status goldens gain `resumable`.
- **Run 2026-12-07:** holt's gate on Chopin: cargo test 1339 passed, 0
  failed, 3 ignored; 122 golden plans, 0 differ; redact-corpus passed.
  bko-rescue on Czerny: no warnings, cargo test 324+2+5+2+6 passed,
  abi/check.sh 54 facts and 10 symbols agree, pty-test 117, demo-test
  383 and app-test 364 ok, 0 failed; holt_schema.py over the scenarios
  and holt/tests 695 checked, 0 problems.  `HT_RESUME=1` debug runs:
  `debian13-stack`, `freebsd15-geli` and `openbsd8-crypt` on Chopin,
  `omnios60` on Cage, every rebuild check PASS (Go on by opening after
  close: open, mount, boot, close; OpenBSD's open to close; after the
  reboot Go on and open refused).  verify: fsmeta or mtree, the restored
  boot, boot state and health PASS; the dumps differ only in
  `debian13-stack`'s second ESP's two `same_as` fields (seen in runs
  without HT_RESUME too) and, on the BSD and illumos guests, in the
  `keyboard` and `time` sections the debug setup's older dump lacks.
  Not run: HoltTest2, Haiku and +img, the other guests.

#### RT10n's review fixes

Built 2026-12-07 (RT10N_FIX).

- **What grows is named** (the review's important finding): fit records
  why what is mounted keeps its size where only the partition grows
  (`DiskFit.stays`: an LVM physical volume, whose new extents stay free; a
  thin pool; a filesystem that didn't fill its partition), and the verdict
  gives it as `grow.mount_stays`.  bko-rescue then names the partition,
  not `/`, in the list row, the much bigger screen ("Or the largest
  partition (sda3) can grow ...", then "The system partition (/) keeps
  its size: bko-holt says ..."), the little bigger offer and Review
  ("sda3 grows from X to Y, to fill the disk, as you chose.  / keeps its
  size: the new room is left inside sda3.").  Whether a later step should
  grow the root LV or filesystem too is open question 37.
- **A shrink past 99 %:** the verdict tries `--fit SRC=fill` once no
  percentage reaches it; where the data fits it is `smaller` with `fill`
  true and `fit_pct` null, so bko-rescue's decision screen offers the
  shrink and passes `--fit SRC=fill`.  `beyond_limit` is no longer
  written; bko-rescue still reads an older bko-holt's (another disk only,
  "This stick's bko-holt can't shrink a partition this far").
- **`fit_per_disk`** is in the api document's `features`, and bko-rescue
  reads it (`Api.fit_per_disk`).  Without it no size changes and no
  `--fit` is ever passed: a smaller disk's row is refused with why, a
  bigger one offers Keep alone, saying the stick's bko-holt has no
  `--fit`.  The image marker's `holt_features` follows FEATURES.
- **An MBR's reach:** `grow.unused_bytes` is what fill leaves unused; the
  screens then say "as far as an MBR partition reaches, leaving N unused"
  and "Grow / to N, as far as it reaches", never "to fill the disk".
- **`fitted_other_pct.flag`** is always one flag (`--fit vda=8`); the text
  adds ", or --fit-largest 8 on this disk".
- **Smaller:** `--fit SRC=...` for a disk with no target here gets a
  `fit_change` note (nothing is fitted for it); the read-back and KDE
  Linux texts name the flag given (`Options::fit_flags`).
- **Tests:** fit's `a_shrink_past_every_percentage_is_fills`,
  `the_grow_says_what_an_mbr_leaves_unused`, `mount_stays` in the LVM
  and slack-filesystem growth tests; mod.rs's `fit_per_disk_arguments`
  (1, 99 %, fill; 0, 100, `fill%`, no `=`, empty, twice); target.rs's
  `fit_for_a_disk_not_restored`; commands' `reformat_refuses_either_fit`;
  status.rs's single `flag`.  bko-rescue's
  `a_grow_that_leaves_the_mount_its_size_names_the_partition`,
  `the_size_branches_past_the_usual` (a Grow refused by its second plan,
  `grow.possible` false, a fill shrink, an older `beyond_limit`),
  `a_bko_holt_without_fit_keeps_the_sizes`, the strings'
  `a_grow_says_how_far_and_what_stays`.  Fixtures: app-lovelace-stays,
  app-lovelace-edge, `fit_per_disk` in the app-lovelace* api documents;
  holt_schema.py checks `fill`, `grow`'s new fields and `fit[]`'s `pct`
  and `flag`.  The corpus plan.json goldens gain `"fill": false` (blessed
  on Chopin); the stick goldens gain `fit_per_disk`.  No SteamOS layout is
  in the tests, so its `--fit` refusal (one table row beside
  `--fit-largest`'s) has no test of its own.
- **Waits for a release round,** as before: holt-bin and rescue-bin go
  out together, then the images.  A later round may add `fit_per_disk` to
  stick/marker.py's `REQUIRED_FEATURES`; it isn't added now, as it would
  stop every image build until holt-bin is refreshed.

## Decisions

- **J1. How bko-rescue finds bko-holt's protocol.**  `bko-holt --version
  --json` (*recommended*: `-V` exists, an old bko-holt answers it with
  plain text, which reads as "too old").  Or a new `bko-holt api --json`,
  which an old one answers with exit 2.
- **J2. Choosing a schema.**  One schema per format in version 1, listed
  by the api document; `--json=N` only once a schema 2 exists
  (*recommended*).  Or `--schema N` from the start.
- **J3. How secrets travel.**  Files, as today, 0600 in a fresh 0700 RAM
  directory, and under `--json` bko-holt refuses loose ones
  (`key_file_unsafe`) (*recommended*: no new mechanism, the commands
  shown are an administrator's, it works detached and across resumes).
  Or `--key-fd NAME=FD` (no file of bko-rescue's, but `systemd-run`
  passes no descriptors and bko-holt would write the same file itself).
  Or one secrets document on stdin.
- **J4. Coding the problems.**  A `Problem` type whose unconverted sites
  are `other`, the table's codes done in RT10b and the rest as they're
  touched (*recommended*: text unchanged, small commits).  Or every site
  coded at once (~250 sites, ~2 d more).
- **J5. Who owns the size rules.**  bko-holt gives the figures and whether
  the data fits by fit's margin; the 10 % offer line is bko-rescue's; the
  margin stays fit's (max(1 GiB, 5 %)) until after OtterGrind1, then
  rescue-screens' open question 15 settles one rule, in fit.rs
  (*recommended*: changing the margin now changes text-mode plans).  Or
  adopt 10 % + 2 GiB in fit now.  Or put the 10 % line in bko-holt too.
- **J6. `--erase` in a dry run.**  Allowed under `BKO_HOLT_NO_COMMIT`, and
  D14's lock 1 amended so `holt_args.rs` may add `--erase` but never
  `--commit` in dry-run mode; the dry run's load runs as a direct child in
  a new session, never detached (*recommended*: without `--commit` it
  writes nothing, and the dry run then walks every command on a used disk,
  which J19 makes need `--erase` even on the machine's own disk).  Or D14
  as written: a dry run's writing run onto a used disk stops at
  `not_blank` or `erase_required` and ticks through nothing (the plan
  still lists the commands).  Or bko-holt refuses `--erase` too under the
  variable.
- **J7. Stopping.**  A SIGTERM handler under `--json` only; each child in
  its own process group under `--json`, so SIGINT reaches the archiver's
  group inside an `sh -c`; exit 5 with `end.stopped`; the unit started
  with `KillMode=mixed` and stopped only by SIGTERM to the lock's pid
  (*recommended*).  Or the handler and the groups in text mode too (a
  text-mode change: Ctrl-C would then reach only load).  Or exit 1 with
  `stopped`.
- **J8. One load at a time.**  `RUN_DIR/load.lock` taken by writing runs
  under `--json`, and a text-mode `--commit` refusing while a live one is
  held (*recommended*: the Shell is one key away from a detached load, and
  no rig makes a lock).  Or the lock under `--json` alone, text mode
  ignoring it.  Or text mode taking it too.  Or none (bko-rescue's own
  record only).
- **J9. Text printed as it goes** (ui.md's "worth doing on its own").  Not
  in RT10 (*recommended*: it moves stdout against stderr in every
  text-mode test); a separate change after OtterGrind1.  Or in RT10f.
- **J10. The copy marks.**  `restore.started` and `restore.done` in
  RUN_DIR only, `restore.done` written after the stage's last command and
  read-back; under `--json` status's restore row and `--through`'s skip
  need it, so a stopped or failed copy always runs again; text mode
  unchanged until after OtterGrind1, then the same (*recommended*).  Or
  the mark reported only, with bko-rescue chaining `--only` runs after a
  copy has begun (it can't change `--through`'s skip).  Or a mark on the
  target (in the restored tree: against restore fidelity).  Or change
  text mode now.
- **J11. The dry run's `boot` and `close`.**  Under `--json` without
  `--commit`, the restored-tree check (a `--commit` check in all but
  place) is skipped and both stages print their commands as `would`, as
  the plan does, and the run ends 0 (*recommended*: their commands are
  built from the layout, not the tree, so the dry run shows all of it).
  Or both are `skip` with a `would_need_restore` state, hiding commands
  the plan shows.  Or fix text mode too (a dry `--through close` exits 0
  instead of 1: a text-mode change).
- **J12. `BKO_HOLT_NO_COMMIT`'s values.**  Any non-empty value but `0`
  locks (*recommended*: a typo can't unlock).  Or exactly `1`, as the
  fake checks today.
- **J13. Candidates' contents.**  bko-holt reports each disk's signatures,
  structured, with the space used only where a superblock says, never
  mounting (*recommended*: one place reads disks).  Or bko-rescue runs
  `lsblk`, `blkid` and a read-only mount itself.
- **J14. Resume after a reboot.**  (Built at RT10o, 2ed75ba4: "What
  RT10o built".)  A non-creating `open` stage (RT10o,
  ~2.5 d: new opening builders for every family), with status's `resume`
  deciding when Go on is offered (no lost temporary key, not the old
  system's own disk unrecorded); until it lands, Go on only within the
  session that made the disks and Start again after a reboot, J19's gate
  making either safe (*recommended*).  Or version 1 never gets `open`:
  Start again after every reboot.  Or `open` moved into the core, ahead
  of RT12 (+2.5 d before the screens).
- **J15. The dump's keyboard and time.**  New top-level sections, dump
  schema still 1, judge.py's `IGNORED` updated, after OtterGrind1
  (*recommended*).  Or a schema bump (every older stick then refuses new
  dumps).  And: read users' desktop layouts only with a flag (as
  specified), always, or never.
- **J16. Per disk and grow to fill.**  A new `--fit SRC=PCT|fill`, 1 to 99,
  data deciding, `--fit-largest` kept as it is (*recommended*: no
  text-mode change).  Or raise `FIT_MAX` to 99 and add `--grow-largest
  DISK`.
- **J17. The file count during the copy.**  None in version 1: rustic-bko's
  JSON has none, and the screens drop "N files" (*recommended*).  Or
  bko-holt parses rustic-bko's `Files: N to restore` line.  Or a fork
  patch adding files to its JSON status.
- **J18. The text plan inside the plan document.**  Yes, as `text`, byte
  for byte text mode's plan for the same arguments (its `--no-progress`,
  without the `--json`-only problems), but a `private` write's text
  (*recommended*: Commands needs no second run and can't show another
  plan, and the golden check is exact).  Or `text` rendered from the
  `--json` run (its archiver flag and extra problems), compared with
  `plan.txt` after normalising.  Or bko-rescue runs the text plan again
  for `c`.
- **J19. Never over the old system without `--erase`.**  Under `--json`
  (plan and writing runs alike), every target that isn't blank needs `--erase` unless
  this session's partition record shows load wrote it (`erase_required`),
  and nothing is made anew under a begun restore unless the same run wipes
  first (`remake_after_restore`); the plan shows `will_erase` and `writes`;
  text mode unchanged (but for a kept LUKS2 header's container, since
  2026-12-14) until after OtterGrind1, then the user decides
  whether it gets the same gate (*recommended*: today `--commit` alone can
  luksFormat the machine's own disk or restore into its old filesystems,
  and the screens' Resume path passes no `--erase`).  Or the gate in text
  mode now too (changes what admins' and rigs' runs onto the source's own
  disk accept).  Or no gate: bko-rescue always passes `--erase` for an
  `ours` disk itself (the safety then rests on the UI alone).
- **J20. Binding the run to what was reviewed.**  `plan_sha256` over the
  commands and the targets' identities, passed back as `--expect-plan`;
  a change is `plan_changed` (*recommended*: covers a layout file, a
  snapshot or a disk that changed between Review and Restore, and a
  kernel name that moved off Linux, which settles open question 2).  Or
  `--erase DEV=SERIAL` with holt rechecking each erased disk's serial and
  size (`target_changed`; disks only).  Or nothing beyond the typed
  serial in bko-rescue.
- **J21. The recovery key's check.**  A new `bko-holt recovery-words OUT
  --json`, the words on stdin, the password written to a new 0600 file,
  a verdict document with positions and suggestions (*recommended*: the
  BIP39 check and the password's form are a compatibility contract that
  stays in one place, holt's `recovery.rs`).  Or amend D2 so bko-rescue
  builds `recovery.rs` and `bip39-english.txt` by `#[path]` as it does
  json.rs.  Or ship `bko-recovery-words` on the images and run it.

## Risks

- **RT10 is about four times what rescue-tui.md counted** (3-4 d, +1 for
  D11).  The core is ~8 d; the rest can follow RT12, with the screens'
  "until then" forms.
- **The erase gate is a new refusal** on the path every restore takes: a
  wrong reading of "blank" or of the record would refuse a restore that
  should run.  It refuses (exit 4, nothing written), never wipes, and its
  tests cover the recorded, unrecorded and blank cases on every family's
  fake system.
- **Process groups under `--json`** change who a signal reaches; a child
  that forks its own helpers (mkfs.btrfs, the archiver's ssh) is in its
  group too, which is what the stop wants.  Text mode is untouched.
- **holt is busy.**  OtterGrind1, its fixers and other sessions edit
  `commands.rs`, `target.rs` and `fit.rs` daily; RT10b's sweep touches
  many of their lines.  Small commits, none during a freeze run, and the
  golden plans as the guard.
- **Streaming children** means reading a child's stdout and stderr at
  once (a thread each) where `wait_with_output` did it for us: a deadlock
  or lost output there fails a stage.  Tests with a child that fills both
  pipes.
- **rustic-bko's progress** isn't versioned: a fork rebase may change its
  JSON.  bko-holt parses it defensively (a line it can't read goes to the
  log, never fails the stage) and a fork test pins the fields
  (`fork-audit.md`'s round).  `--json-progress` with the strict-exit
  variable and `--glob-file`: *Check* at RT10f on a real restore.
- **A changed command line under `--json`** (the archiver's flag) is a
  second code path; HT_VARIANT=json is what keeps it honest.
- **Key groups are new behaviour** in what is asked: a wrong grouping
  asks once for two containers that should differ.  Grouped only where
  crypttab says so, and each name still takes its own `--key-file`.
- **The dump change** (keyboard, time, mount sizes) touches every
  platform's dump and judge.py, which running HoltTest rounds read.

## Open questions

1. **Secrets on Haiku** (answered: approved 2026-12-09 by the user: a RAM file system
   bko-rescue mounts for the secrets, Haiku's `ramfs`; built 2026-12-09:
   "Secrets" step 1, rescue-tui.md's open question 3 (`mount -t ramfs
   /var/run/bko-rescue` before the session, its own mount marked and
   reused, fail closed); *Check* that it works on the Haiku image, left
   for the next Haiku image round): `/var/run` isn't in RAM there (ui.md's open
   question 4).  A RAM file system bko-rescue mounts (*Check* Haiku has
   one: `ramfs`), or the repository password passed another way?  Haiku
   has no LUKS or ZFS keys, only that password.
2. **Stable disk names off Linux** (answered: approved 2026-12-09 by the user:
   nothing more, J20's plan hash covers it) for `--map`/`--erase`: `by_id` is null
   there and `path` is used.  J20's plan hash covers it (a kernel name
   that moved changes the hash's serials and sizes, and the run is
   `plan_changed`); open only if J20 isn't taken.
3. **Desktop layouts** in the dump: read `kxkbrc` and dconf under
   `/home` (rescue-screens' open question 12)?  Specified behind a flag.
   (Answered with J15, approved with the RT10 steps: behind a flag.
   Built at RT10l: `dump --keyboard-desktop`; whether the backup tool
   passes it is open question 33.)
4. **`stick --json` and `settings.toml`** (answered: approved 2026-12-09 by the user:
   the settings move to JSON, `settings.json`, with no TOML-subset reader;
   stick-config.md says so; built 2026-12-09: "bko-holt-stick" above, the
   image's `stick/config-partition/settings.json`, marker.py's check,
   key-access's copy and each platform's `config-settings` boot check, at
   the next image round): a TOML-subset reader in
   bko-holt (rescue-tui's open question 4), or settings in JSON?  Until
   then (RT10k, as specified): ignored, with the note `settings_ignored`;
   the stick's name is null and no `repository_url` override applies.
5. **A dry run's archiver** (answered: approved 2026-12-09 by the user: yes,
   the dry run's `restore` stage runs `rustic-bko restore --dry-run`
   (read-only), so its Restore screen shows real figures; holt side built
   2026-12-09, 808c7215: "The dry run, end to end" step 6, `stage_done`'s
   `would_restore`; bko-rescue side built 2026-12-09: the Restore screen
   shows the dry archiver's progress and "would restore N files, X GB" on
   the restore's row, Done the same, nothing from an older bko-holt;
   rescue-screens.md "9. Restore" and "10a. Done"):
   run `rustic-bko restore --dry-run` in the dry
   run's `restore` stage, so the dry run shows the real file count and
   size (it reads the repository only)?  Not specified; it would make the
   dry run's Restore screen show figures.
   Its open point (review 1, finding 4: the machine's own rustic
   profiles, whose hooks a dry run would run) answered: approved
   2026-12-10 by the user: bko-holt gives the archiver an empty profile
   on every run, dry and real, so `/etc/rustic`, root's own rustic
   config and their `[global.hooks]` and `[restore]` options never
   apply; an empty file in RUN_DIR passed with `-P` (a missing one
   prints a `[WARN]` load would pass on).  Built 2026-12-10: "The
   archiver's empty profile".

   **The archiver's empty profile** (built 2026-12-10,
   holt/src/load/archprofile.rs).  rustic-bko 0.12.0+backotter.7
   (`RusticConfig::merge_profile`, `get_config_paths`) takes a `-P`
   value ending in `.toml` as the file's name as given and pushes it
   onto each directory it looks in (root's config directory,
   `/etc/rustic`, `.`); an absolute name replaces each, so `-P
   /ABS/X.toml` reads that file and nothing else.  An empty one sets
   nothing and is logged only as `[INFO] using config FILE`; a missing
   one would be `[WARN] using no config file, none of these exist: ...`
   (still no other profile read, but a warning load passes on).  So:
   - Every rustic-bko command bko-holt runs has `-P
     RUN_DIR/archiver-profile.toml` right after the program (`-P
     /run/bko-holt/archiver-profile.toml` on Linux, `/var/run/...`
     elsewhere): load's `restore` stage (the restore, the msdosfs
     wrapper's, the shared btrfs snapshots' script, the raw volumes' and
     raw partitions' dumps), the plan's raw image listing (rawlist.rs),
     `snapshot-layout` and `luks-headers`.  It is in the plan (text,
     document, `plan_sha256`, goldens), as the user would run it.
   - The `restore` stage writes the file, empty, 0600 in RUN_DIR (0700),
     as its first steps (`mkdir -p -m 700 RUN_DIR`, `cat >
     RUN_DIR/archiver-profile.toml` with nothing), before any archiver
     command; one emptied in place if it is there, never through a
     link.  A dry run, which runs no step's write, has exec make it
     with the dry destination; `restore_at` takes `-P PROFILE` as a
     global option before `restore`.
   - The runs bko-holt makes in its own process (`luksfetch::run_dump`:
     `luks-headers`, `snapshot-layout`, the plan's listing) make it
     before the archiver starts: as root, RUN_DIR's; as any other user
     (both commands run as any user, who can't make RUN_DIR), the `-P`
     names an empty `archiver-profile.toml` in a new 0700 directory of
     the run's own in the temporary directory, removed after it.
   - Not given: `--version` (the plan's archiver check, `bugreport`) and
     `restore --help` (the btrfs flag check), which clap answers before
     any profile is read; and restic-bko, which reads no profile.  The
     archiver's environment variables (`RUSTIC_*`, `OPENDAL_*`) still
     apply, as before.
   - The rescue stick's own scripts do the same: bko-stick-backup and
     bko-stick-restore give each rustic-bko run `-P
     $WORK/archiver-profile.toml`, an empty file made (umask 077) when
     the run's WORK directory is.  bko-rescue's own reads of the
     repository (`cat config`, `snapshots`, rescue/src/app/repo.rs)
     don't yet (open: the user's call).
   - Restore output unchanged (2026-12-10, cinqcent, HoltTest1
     `debian13`, ht1.sh by hand): run `bkoep-before` with holt-bin's
     bko-holt 744132fcfab6 and run `bkoep-after` with this change's
     build (b4f3ed5822f1, `HT_HOLT`), the same rustic-bko (bko-bin
     mx25holes1): both PASS, fsmeta "0 differences, 346 from the boot
     stage" each, and their fsmeta-compare.txt, fsjudge.txt and
     judge.txt identical; the after run's restore ran `rustic-bko -P
     /run/bko-holt/archiver-profile.toml ...`, logged `[INFO] using
     config /run/bko-holt/archiver-profile.toml`, no `[WARN]`.  Records
     in cinqcent:/bkoscratch/holttest1d/bkoep-{before,after}/debian13.
   - Unit tests: fake archivers that record their argv (luksfetch.rs,
     snaplayout.rs, json_cli.rs: `-P` first, the file there and empty
     while it runs, gone after; exec.rs: the dry run's archiver, the
     commit run's planned and run argv, the profile written before the
     first archiver command, none for restic-bko).
6. **Signals other than SIGTERM** under `--json` (answered: approved 2026-12-09 by the user:
   SIGHUP and SIGINT are handled as SIGTERM is; built 2026-12-09,
   808c7215: "Stop (J7)"): SIGHUP (a detached load
   has no terminal to lose) and SIGINT left at their defaults?
7. **The events file's size** (answered: approved 2026-12-09 by the user:
   progress slows to one event every 5 s after the first hour; one file,
   no rotation; built 2026-12-09, 808c7215: the `progress` row, ~3.3 MiB
   for 20 hours) on a 20-hour copy (~14 MiB): rotate, or
   keep progress to one event every 5 s past an hour?
8. **The layout's copy for load** (answered: approved 2026-11-26 by the
   user: stick --copy; built, "What stick --copy found"; was: blocks RT12,
   "What RT10k and RT10p found"): `bko-holt stick --copy INSTALL_ID OUT --json`, the system.json
   `stick` just checked written to a new 0600 file in bko-rescue's `k/`-like
   private directory, the bytes whose checksum it checked (*recommended*:
   no check-then-use gap, and bko-rescue still reads no FAT).  Or
   bko-rescue mounts `config.dev` read-only, copies the file and checks its
   `.sha256` itself (a SHA-256 in bko-rescue, D2).  Either way load can't
   take a `backotter-system` document until the backup tool's spec says
   how system.json carries the dump.  How it carries it was then chosen
   by the builder and approved by the user 2026-11-26: open question 10.
9. **The Recovery key screen's word list** (blocks RT11's completion: a
   word filled in after 4 letters, an unknown one named as it is typed):
   `bip39-english.txt` taken by `include_str!` from `holt/src` (D2 amended
   for a data file: one file, fixed by the compatibility contract, no
   call to fail) (*recommended*).  Or `bko-holt recovery-words --list`,
   the 2048 words on stdout, read once at start.  The check itself stays
   in holt either way.
10. **Where system.json carries the dump** (answered: approved
    2026-11-26 by the user, the recommendation: `layout` as built, the
    envelope's `storage` and `boot` dropped from schema 1; from the stick
    --copy review).  The
    builder put the whole `bko-holt dump` in a top-level `layout` member,
    and `stick --copy` writes that member.  stick-config.md's envelope
    also has `storage` and `boot`, meant for a system description that
    was never designed; the dump has its own of both.  *Recommended:*
    keep `layout` as built, and drop the envelope's `storage` and `boot`
    from schema 1, so the dump is the one record of the disks and the
    boot (the pools' features included).  Or keep `storage` and `boot` as
    the record and have `stick --copy` build a dump from them (a second
    format to keep in step with dump).  Until it is answered,
    stick-config.md says `layout` is the record and the two are unused.
11. **The dump's schema and the stick's age** (answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26, ae051fb, e9ef07b and "holt, stick: review fixes for oq11": "What the marker's dump_schemas built").
    The marker's `system_schemas` covers system.json's envelope only.  A
    backup machine whose bko-holt writes dump schema 2 passes the
    write-time check, and an old stick's `stick --copy` then refuses the
    layout (`layout_refused`).  *Recommended:* the marker gets
    `dump_schemas` (the dump schemas the image's bko-holt load reads),
    and the backup tool's write-time check warns when `layout.schema`
    isn't in it, as it does for `system_schemas`.  Or nothing: the
    restore says it, late.
12. **LUKS headers a dump kept** (answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26, 3100b25 and "holt-json, stick-config, rescue-tui: open question 12 built": "What the LUKS headers' fetch built").  A dump made
    with `--keep-luks-header` (an Ubuntu Core's encryption always) needs
    its header files beside it, and nothing puts them on the stick.
    Until it was built, `stick --copy` refused such a layout
    (`layout_refused`, in words that said so), so the restore stopped on
    Disks, not at the first plan.  *Recommended:* the backup keeps the
    header files in the repository (encrypted, no size limit; a header
    backup is 16 MiB or more), and bko-rescue fetches them into the
    session's directory once the password is in, before the first plan.
    Or the stick carries them beside system.json, each with its
    `.sha256`, and `stick --copy` copies them too (they fill a 32 MiB
    partition fast).
13. **Room on the config partition** (answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26, "stick, holt: open question 13 built" and "holt, stick: review fixes for oq13": "What room on the partition built").  A
    system.json is read up to 64 MiB (`stick.rs`'s `SYSTEM_MAX`), a dump
    may be up to 1 GiB (`LAYOUT_MAX`), the BSD images' config partition
    is 32 MiB, and each machine's restore logs may take 20 MiB.  A large
    dump (ESP images) or several machines won't fit.  *Recommended:* the
    backup tool refuses to write a system.json over `SYSTEM_MAX` and warns
    when the partition can't hold it and its machine's 20 MiB of logs;
    and every image's config partition is 256 MiB, as the Linux image's
    is.  Or a smaller cap for `layout`, with ESP images left out of the
    stick's copy.
14. **How the backup tool puts the headers in the snapshot** (from open
    question 12's review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26 as far as it can be before the backup tool, 289e231, "holt-json, stick-config, rescue-tui: open question 14 built" and "rescue, holt-json, stick-config: review fixes for oq14": "What the staging root built").  stick-config.md's step 2 needs
    `/.bko-holt/luks-headers` in the tree the backup reads.  A mount point
    made on the system's root stays on the live system (and in every
    later backup) unless it is removed again, and can't be made on a
    read-only root (Ubuntu Core's is the base snap).  With a
    `SNAPSHOT:SUBPATH` backup, the headers must be under SUBPATH, since
    `luks-headers` reads `SUBPATH/.bko-holt/luks-headers/FILE`.
    *Recommended:* a staging root in RAM, in a private mount namespace
    (`unshare -m`): a tmpfs S, the backed-up file systems bind-mounted
    read-only under it at their own paths, and the dump's header
    directory bind-mounted at `S/.bko-holt/luks-headers`; S is backed up
    with rustic-bko's `--as-path /` (as record-luks.py backs up its tree),
    so the snapshot's paths are the system's and nothing is written to
    its disks.  How restic-bko (no `--as-path`) does the same is part of
    this answer.  Or a mount point on the live root, made and removed by
    each backup (not on a read-only root).  Either way load leaves
    `/.bko-holt/luks-headers` and a `/.bko-holt` with no raw volume under
    it out of the restore (built), so a bare mount point that rode along
    never comes back.  Open question 15 puts the machine's system.json in
    the same staging, at `S/.bko-holt/system.json`, for every machine, so
    the staging root is every backup's, not only one that kept headers;
    load leaves that file out of every restore (built, 134286f).
15. **An older snapshot of a machine that kept headers** (from open
    question 12's review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26 as far as it can be before the backup tool, 134286f, "holt-json, stick-config, rescue-tui: open question 15 built" and "holt, rescue: review fixes for oq15": "What the snapshot's own layout built").  The stick's layout is the
    newest backup's ("Which copy wins" isn't built), and each fetched
    header is checked against it.  Once a header changes (a keyslot
    added, a passphrase changed, an Ubuntu Core reseal), every older
    snapshot is `header_mismatch`: only the newest can be restored, even
    when the newest backup is of a broken system.  *Recommended:* build
    "Which copy wins" step 2 for it with the backup tool: each snapshot
    holds its own system.json (stick-config.md already has the backup
    tool write it into the backup first), and when the chosen snapshot
    isn't the newest, bko-rescue fetches that snapshot's layout from it
    (checked as `stick --copy` checks the stick's) and its headers from
    the same snapshot.  Or keep the refusal (today's): its help says to
    choose the newest backup.
16. **What the stick holds after a refused write** (from open question
    13's review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26 as far as it can be before the backup tool, b121dbb, "holt-json, stick-config, rescue-tui: open question 16 built" and "holt, rescue: review fixes for oq16": "What the stick holds after a refused write built").  `room_check` refuses a system.json over
    `SYSTEM_MAX` (`system_too_big`) or one the partition can't take
    (`stick_full`; the approved text said "warns", see "What room on the
    partition built"), and the tool then writes nothing to the stick.  A
    new machine so gets no folder: its stick has no repository location
    and no layout, so the user must type the location, and even then
    there is no layout to restore.  A machine with an older copy keeps
    its older layout: a later restore of the newest snapshot plans it
    onto the old disks ("Which copy wins" step 2 isn't built), and only
    `written` says so.  That runs against restore fidelity first.
    *Recommended:* keep the refusal, and on it write the machine's
    system.json without `layout` (a few KiB; stick-config.md already
    allows one), so the stick still finds the backup and never plans
    onto an old layout; the backup's words say plainly that this stick
    can't restore the machine's disks until the layout comes from the
    backup (open question 15's step 2).  If even that doesn't fit, remove
    the machine's old system.json and system.prev.json from the stick and
    say so.  Or keep today's build: the old copy stays, and the words say
    plainly that the stick's copy is from `written` and older than the
    backup.
17. **Bug reports on the stick** (from open question 13's review;
    answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26 as far as it can be before the backup tool, dda939d, "rescue: keep the 5 newest bug reports, and the logs' room (open question 17)", its bko-holt half in ebf88e9, and 0c7180d, "rescue: review fixes for oq17": "Bug reports on the stick built").  bko-rescue saves `backotter/reports/bko-report-*.txt`
    (and an `-UNREDACTED` copy, read up to 64 MiB) on the config
    partition, and nothing removes them.  `room_check` keeps 22 MiB for
    each machine's restore logs, but reports saved later eat that same
    room with no warning, and a restore's log then stays in RAM.
    *Recommended:* bko-rescue keeps the 5 newest reports (each with its
    `-UNREDACTED` twin) and removes older ones after it writes a new one,
    as it does the logs; and before it saves one, it refuses when the
    save would leave the partition less than 22 MiB free, saying to copy
    old reports off.  Or leave them, and say in the Report screen's words
    that reports take the stick's room until removed.
18. **Why a stick holds no layout, as data** (from open question 16's
    review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26, 547cec4 and "holt-json, stick-config, rescue-tui: open questions 18 and 19 built", then "holt, rescue: review fixes for oq18-19": "What why a stick holds no layout built" and "What the review of open questions 18 and 19 changed").  bko-rescue sees only bko-holt's `no_layout` code, after
    the password and the snapshot are chosen.  It can't tell
    `stick_full`, where room helps, from `system_too_big`, which no stick
    takes, or from a system.json with no `layout` at all.  So its
    what-to-do offers room only "if bko-holt's words say the stick had no
    room".  *Recommended:* each machine row of `stick --json` gets a
    `layout` member: `"present"`, `"left_out"` (with
    `layout_left_out`'s `code` and `bytes`, the codes checked as `stick
    --copy` does), or `"none"`.  bko-rescue then says it on the Machine
    screen, before the password, with advice for that code alone.  Or
    keep today's conditional words.
19. **The whole file once the older copies go** (from open question 16's
    review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-11-26 as far as it can be before the backup tool, 547cec4 and "holt-json, stick-config, rescue-tui: open questions 18 and 19 built", then "holt, rescue: review fixes for oq18-19": "What the whole file first built" and "What the review of open questions 18 and 19 changed").  When even `body` doesn't fit beside the machine's older
    copies, `stick_write` removes them and writes `body`.  If the whole
    file would fit once they are gone, writing it keeps the layout on the
    stick, and nothing more is lost: the copies go either way.
    *Recommended:* try the whole file first there, then `body`, then
    `RemoveOld` (restore fidelity first).  Or keep `body` there, as the
    approved text says.
20. **A wrong clock and the newest reports** (from open question 17's
    review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-12-07, 17df585b, "rescue: a report under a wrong clock removes nothing (open question 20)": "What a wrong clock and the newest reports built").  bko-rescue keeps the 5 newest report pairs by their stamp:
    the clock of the computer that saved each one.  On a computer whose
    clock is wrong, "newest" is wrong too.  A dead clock (2000-01-01)
    saves report A, which stays; ten minutes later report B removes A,
    not an older pair, and the screen says "the oldest was removed".  A
    clock set ahead (2099) makes its report outlast every later one,
    pushing out real ones.  FAT's file times come from the same clock,
    so no other order is safe.  *Recommended:* a save whose stamp isn't
    newer than every pair on the stick removes nothing, and "Report
    saved" says the clock looks wrong, so the older reports stayed; the
    22 MiB floor still keeps the logs' room, and its refusal says to copy
    reports off.  A pair from the future then stops the removal until it
    is copied off.  Or keep today's build: the new pair always stays, the
    others go by stamp.
21. **A stick whose bko-holt restores system.json** (from open question
    15's build; answered: approved 2026-11-26 by the user, the recommendation; built 2026-12-07, 26a79e4a, review fixes 4edd89f8: "What open questions 21 and 22 built", "What the review of open questions 21 and 22 changed").  load leaves `/.bko-holt/system.json` out of every
    restore since 134286f, but an image built before it doesn't: restoring
    a backup the backup tool made (every snapshot holds the file) onto
    such a stick brings back `/.bko-holt/system.json` and `/.bko-holt` on
    the restored root.  marker.py now refuses a bko-holt without
    `snapshot_layout`, so new images are safe; the backup tool can't tell
    an old stick, as the marker names no features.  *Recommended:* the
    marker gets `holt_features` (the image's api `features`), and the
    backup tool's write-time check warns when a stick's lacks
    `snapshot_layout`, as it does for `dump_schemas`.  Or nothing: the
    files are small and hold no secret, and judge-like checks see them.
22. **A snapshot whose read-back failed** (from open question 15's
    review; answered: approved 2026-11-26 by the user, the recommendation; built 2026-12-07 as far as it can be before the backup tool, 26a79e4a, review fixes 4edd89f8: "What open questions 21 and 22 built", "What the review of open questions 21 and 22 changed").  The backup tool's read-backs (`snapshot-layout`, then
    `luks-headers`) make a failure "a failed backup of that machine", but
    the snapshot stays in the repository, and bko-rescue's Snapshot screen
    lists it like any other.  If the staging failed, it holds no
    `/.bko-holt/system.json`, and bko-rescue takes it for a backup from
    before the backup tool kept one (`no_system_json`): it plans it from
    the stick's copy, which may be a newer backup's layout.  On a machine
    that kept no header, nothing catches that (Disks now says the stick's
    copy is used, and when it was written).  *Recommended:* the backup
    tool tags such a snapshot `bko-unchecked` (the archiver's `tag
    --add`), never forgets it (its files may still be good), and says so;
    and the stick's system.json records `layouts_since`, the time of the
    first snapshot that held its own system.json.  bko-rescue then marks a
    tagged snapshot on Snapshot ("its check after the backup failed"),
    and for it, or for any snapshot newer than `layouts_since`,
    `no_system_json` is a problem screen, never the stick's copy.  Or
    forget the snapshot (its files are lost too).  Or nothing: the
    failure is said at backup time, and Disks says which copy it used.
23. **The staging root off Linux** (from open question 14's build; answered: approved 2026-11-26 by the user, the recommendation; built 2026-12-07 as far as it can be before the backup tool and a release round of both forks, rustic_core fabc1069, rustic 74f17fb, restic 297d0581b on the forks' `backotter` branches (unpushed, unreleased) and "rescue, stick-config, holt-json: open question 23 built" (its stick-config.md and rescue-tui.md text, and this file's first draft, went in early with 5b86486a): "What open question 23 built"; review fixes rustic_core 787c0125, restic f4ff16773 and "rescue, holt-json, stick-config, rescue-tui: review fixes for oq23": "What the review of open question 23 changed").  The
    staging root needs a private mount namespace (`unshare -m`), and only
    Linux has one.  Open question 15 puts system.json in every machine's
    snapshot, so the BSDs, illumos and Haiku need a way too (their disks
    keep no LUKS2 headers).  FreeBSD, NetBSD and DragonFly have nullfs and
    illumos lofs, but a mount there is seen by the whole system and must
    be undone by the tool, even after a crash; OpenBSD (*Check*: its
    nullfs was removed) and Haiku have no bind mount at all.  *Recommended:* our rustic-bko gets an option that
    adds a file from outside the tree at a path in the snapshot
    (`--add-file PATH=FILE`, read-only, no mount), used everywhere off
    Linux, and our restic-bko gets the same option (a patch of our fork,
    rebased with the others), so a FreeBSD or NetBSD machine whose engine
    is restic-bko keeps its engine and its system.json (bko never moves a
    machine to the other archiver for this).  Or nullfs and lofs
    mounts in a 0700 directory in RAM where they exist, undone at the end
    and at the next start, and no system.json in the snapshot on OpenBSD
    and Haiku (their restores use the stick's copy).
24. **The whole file before `body` beside the older copies** (from open
    question 19's build; answered: approved 2026-12-07 by the user, the
    recommendation; built 2026-12-07 as far as it can be before the
    backup tool, a14c8f7d and "stick, holt-json, stick-config: review
    fixes for oq24": "What open question 24 built").  Before the build,
    `stick_write` tried, in order:
    the whole file beside the older copies, `body` beside them, the whole
    file once they are gone, `body` once they are gone, then nothing.
    Take free 1 MiB, an old system.json of 10 MiB and a new one of 10
    MiB: `body` fits beside the old copy, so the stick gets no layout,
    though the whole file fits once the old copy goes.  The old copy
    becomes `system.prev.json`, which nothing reads at restore time.  The
    next backup then has `body` and that prev to free, and it can take
    two backups to get the whole file back.  What keeping the copies
    buys: `body` beside them is the only branch that leaves the old
    system.json in place until the new file is written.  Removing them
    first leaves a moment with no system.json for the machine on the
    stick.  If the power goes or the stick is pulled then, the stick
    can't find that machine's backup until the next backup writes one.
    Open question 19's removal branches already take that risk; this
    would take it in one more case.
    *Recommended:* once the whole file is refused beside the older
    copies, try it with them gone before `body` beside them (restore
    fidelity first); `body` beside them only when even that fails.  Or
    keep today's order (open question 19's, as approved): the older
    copies stay whenever `body` fits beside them.
25. **Isolating the boot stage** (from the external audit of
    2026-12-01; a first step answered: approved 2026-12-09 by the user: every key
    and password file, bko-rescue's and bko-holt's `RUN_DIR/keys`, is wiped
    before the boot stage starts; its timing approved 2026-12-10 by the
    user: right after the boot stage's key steps (they need the keys), before
    anything runs from the restored system; built 2026-12-10, "What open
    question 25's wipe built" below; the review of 2026-12-10's answers
    approved 2026-12-10 by the user, "What the review of the wipe kept"
    below; full isolation from a hostile restored system out of scope,
    approved 2026-12-10 by the user).  Principle 8: the boot stage's
    chroot, with the host's `/dev` and `/run` in it, gives a hostile
    backup root on the rescue host.  To decide: whether the restored
    system's programs could run in something narrower (a mount namespace
    with only the target disks' device nodes and no host `/run`, a
    container, a VM), on which platforms, and what that costs the families
    that need the host's devices today.  Not started, and out of scope
    (approved 2026-12-10 by the user): the wipe below is what bko does
    against a hostile restored system.
    **What open question 25's wipe built** (2026-12-10):
    - The boot stage's commands are split: its first note, the *key
      steps* (`Cmd::key_step`: the restored key files' LUKS keyslots and
      the temporary key's removal, GELI's `setkey`/`delkey` and its
      passphrase file's removal, ZFS's key-file checks), then the wipe
      (`rm -rf RUN_DIR/keys` in the plan; bko-holt does it itself, each
      file zeroed, then removed, so no `rm` is needed on the host), then
      the rest (the first chroot comes after it).  The stage list is
      unchanged; every plan's boot stage has one command more, so every
      golden plan and every `plan_sha256` changed (blessed 2026-12-10).
    - After the wipe bko-holt sends, under `--json`, the `keys_done`
      event, then writes `RUN_DIR/keys.done` with the copy marks' text
      (the layout and each source disk's target: `keys_done_here`), so a
      marker another restore in this session left counts for nothing.
      The marker is cleared where the copy marks are (partition,
      assemble, restore).
    - `--wipe-secret FILE` (review of 2026-12-10): the caller's own key
      and password files, zeroed and removed by the same wipe, so they
      are gone before the first chroot whatever the caller is doing (a
      front end that reads its events late, or not at all); a symbolic
      link is removed, not followed, and a directory or device fails the
      step.  bko-rescue passes its session's secret files,
      bko-stick-restore its key files and repository password.  Not in
      the plan's commands or `plan_sha256`.
    - A boot stage run again with the marker there (Try again, Install
      without an entry) skips its key steps: `luksAddKey` isn't idempotent
      (each call adds a keyslot) and the temporary key is gone.  The wipe
      and `keys_done` run again.  Runs of only `boot`/`close` (and
      `status`) drop `key_needed`, `kept_header_key_needed`,
      `key_file_unrestorable` and `key_name_unusable` then, and so does a
      plan (`--through plan`) whose run would skip every stage before boot
      (restore.done this restore's, the partition stage not running
      again); a plan of a restore begun again (`--erase`, no complete
      copy) asks for the keys.  Status's lost-key problems count the
      marker as booted (a ZFS temporary key "was wiped after the boot
      stage's key steps").
    - The key steps are safe to run twice before the wipe (a failure in
      the middle of them): a LUKS key file's keyslot is added only when
      `cryptsetup open --test-passphrase` with the file says 2 ("No key
      available"), and the temporary key removed only while it is there
      and that test says 0; any other status (argon2 out of memory, a
      lock) fails the step with it (`luks_key_test`, review of
      2026-12-10), so no keyslot is added twice, none is left behind
      without a word, and no key is lost; GELI's `setkey`/`delkey` set
      fixed slots; ZFS's checks only read.
    - bko-rescue passes each of its session's secret files (`password`,
      `recovery-password`, `ssh-key`, `repo-url` (BB12: a REST address
      with its login), each `kN`, and an attached earlier
      session's) as `--wipe-secret` on every run that may reach the
      boot stage, and on `keys_done` wipes whatever of them is left and
      forgets them.  The runs after it pass no
      `--repo`, `--password-file`, `--snapshot` or `--key-file`; only boot
      and close may run (Try again refuses a status that names an earlier
      stage); a passphrase screen asks again only for a key a new plan
      still names in `key_needed`/`kept_header_key_needed` (bko-holt's
      marker gone), typed once; Review's fixes go back to the password.
      The LUKS2 headers fetched (`h/`) are kept: no secret.
    **What the review of the wipe kept** (approved 2026-12-10 by the
    user; all of it built 2026-12-10, nothing left to build):
    - `--wipe-secret FILE` as above is accepted.
    - bko-rescue wipes the repository password (`password`) and the sftp
      key (`ssh-key`) at the wipe too, beside the passphrases (built:
      `sys::secret_files`, 2c996dca); a restart through Review after it
      asks for them again.
    - The refusal after a failed close stays as built: after the wipe,
      Try again refuses a status that names a stage before boot
      (restore.rs, `wiped_no_next`).
    - The fill/fill-lv resume guard stays as built (target.rs's record
      guard, "Telling fill from fill-lv on a resume").
    - Full isolation from a hostile restored system (the first paragraph
      above) is out of scope.
26. **A wrong clock and the restore logs** (from open question 20's
    review, 2026-12-07; answered: approved 2026-12-07 by the user, the recommendation; built 2026-12-07, 9fb733ea, "rescue: a restore log under a wrong clock removes none (open question 26)", review fixes 67bf0283: "What a wrong clock and the restore logs built").  bko-rescue names each restore log by the
    clock (`time::stamp_z`) and, after it copies one into the machine's
    `restore-logs/`, `prune` keeps the 10 newest by name.  Under a dead
    clock (2000-01-01) the new log sorts first.  With 10 logs already
    there, `prune` removes the log it just wrote, and the end screen
    still points at it: the log of a failed restore is lost.
    *Recommended:* the same rule as reports: a log whose stamp isn't
    later than every other log there removes none, and the end screen
    says a clock looks wrong, with the latest stamp; the just-written
    log is never removed.  Logs may then pass 10 until the far-off one is
    copied off; each is at most 2 MiB, and `room_check` already takes the
    size of each log in the folder (`Room.logs`).  Or keep today's build.
27. **A SUBPATH backup off Linux with restic-bko** (from open question
    23's build, 2026-12-07; answered 2026-12-07 by the user: refuse it, as built; bko backs up whole machines only for now, so no SUBPATH backup is offered on any platform until the user widens bko).  On Linux the staging root gives a
    `SNAPSHOT:SUBPATH` backup P its own `paths` under both archivers
    (stick-config.md, step 2, sub-step 9: restic-bko backs up S/P's
    relative path from S).  Off Linux nothing is staged: rustic-bko gets
    `--as-path P /`, but restic-bko has no `--as-path` (stock restic
    hasn't either), and backing up `/` gives `paths` `["/"]` with the
    tree at `/`, not P.  So `addfile-backup.sh` refuses a SUBPATH backup
    under restic-bko off Linux.  Whether bko offers SUBPATH backups off
    Linux at all is the backup tool's (not designed yet).
    *Recommended:* refuse it for now, as built: a FreeBSD, NetBSD or
    DragonFly machine whose archiver is restic-bko backs up whole, and a
    SUBPATH backup there needs rustic-bko.  If the backup tool ever needs
    it, give restic-bko `--as-path` as a fork patch (the tree built under
    P and `paths` `["P"]`, as rustic's).  Or a patch that only renames
    `paths`, which would leave the tree at `/`.
28. **Snapshot's focus on an unchecked newest backup** (from open
    question 22's build, 2026-12-07; answered 2026-12-07 by the user, neither listed choice: when the newest backup is tagged `bko-unchecked`, the list gets a first row "(none: choose a backup)" and the focus starts on it; Enter there chooses nothing and says to pick a backup; every backup stays listed and can be chosen; when the newest is checked, no such row and the focus starts on the newest as today; built 2026-12-07, 4c472ad1 and 1273d33a, review fixes 8703ff63 and "holt-json, stick-config, backup-store: review fixes for oq28": "What open question 28 built"; an old stick's checked snapshots: open question 46).  Snapshot's focus starts on
    the newest backup (rescue-screens.md).  Since open question 22 the
    newest may be tagged `bko-unchecked`: its read-back after the backup
    failed.  If it still holds its own system.json (only the headers'
    read-back failed, or the layout's failed for a passing reason), Disks
    plans from it with no word but the Snapshot row's "unchecked", and a
    user who presses Enter restores a backup whose check failed.  The
    built screen keeps the focus on the newest and says what "unchecked"
    means under the list.  *Recommended:* focus starts on the newest
    backup not tagged `bko-unchecked` (the newest when every one is); the
    unchecked ones stay listed and can be chosen.  Or keep today's build:
    the newest, marked.
29. **Haiku's packagefs off Linux** (from open question 23's review,
    2026-12-07; answered 2026-12-07 by the user: the recommendation for now, Haiku being low priority; if the guest check fails (a shine-through directory doesn't come through packagefs as it is on BFS, or the restore doesn't boot), take the other choice: back a Haiku up only from a booted stick and refuse a running Haiku's own backup; not built yet).  On a running Haiku, `/boot/system` and
    `/boot/home/config` are packagefs: a read-only view of the installed
    packages' contents, with the BFS directories under the mount point
    (packagefs' shine-through directories: `packages`, the .hpkg files
    that are the OS; `settings`; `var`; `cache`; `non-packaged`) shown
    through it.  Off Linux nothing under a mount point can be read but
    through the mount.  So sub-step 10's rule (a mount not given keeps
    its directory, its contents left out) gives a backup with no
    packages, no settings and nothing non-packaged: the restored Haiku
    doesn't boot.  Giving `--fs /boot/system` would store the packages'
    unpacked contents as plain files beside the real ones.
    `addfile-backup.sh` refuses packagefs, so no Haiku backup is made
    off Linux today.  *Recommended:* back up each packagefs mount point
    by its shine-through directories only: walk `/boot/system` and
    `/boot/home/config` through packagefs, keep `packages`, `settings`,
    `var`, `cache` and `non-packaged`, and leave every other entry out
    (the packages' contents); the mount point's own node is packagefs's
    root's, as sub-step 10.5 says of any mount.  Restore writes them to
    the BFS directories, and packagefs mounts the packages again at boot.
    Before building: check on a Haiku guest that each of the five comes
    through packagefs as it is on BFS (owner, mode, attributes), and
    that a restore boots.  Or back a Haiku up only from a booted stick
    (its disk's BFS volume mounted with no packagefs on it), and refuse
    a running Haiku's own backup.
30. **What lies under a mount point off Linux** (from open question 23's
    review, 2026-12-07; answered: approved 2026-12-07 by the user, the recommendation).  Linux's staging binds each file system
    alone, so a mount point not backed up comes back as the directory
    under it, its own node and anything in it.  Off Linux the archiver
    walks the live tree, and under a mount point it sees only the
    mounted file system.  So (a) the mount point's node is the mounted
    root's (mode, owner, times); (b) files hidden under a mount point
    are lost; (c) a mount on a file can only be read as the mounted
    file: illumos' mntfs on `/etc/mnttab`, sharefs on
    `/etc/dfs/sharetab`, and a lofs mount of a file (a hardware-
    capability libc over `/lib/libc.so.1`, where a system has one; not
    checked on omnios60).  Built: (a) and (b) as they were, written
    down; for (c), mntfs and sharefs are kept as the file they show
    (the restored file holds the table at backup time, under the mount
    the system makes over it at every boot), and any other file mount
    not given is refused.  *Recommended:* keep that.  A root file
    system's directories under mount points are almost always empty,
    and (b) can't be seen without a mount, which open question 23 ruled
    out.  If a supported system turns out to mount a file by default
    (check omnios60 and OpenIndiana: `grep lofs /etc/mnttab`), give it
    its own rule then.  Or, where nullfs or lofs exist (FreeBSD, NetBSD,
    DragonFly, illumos), mount the root file system read-only in a 0700
    directory in RAM only to read what lies under the mount points,
    undone at the end (open question 23's other choice).
31. **Where the backup tool keeps its files off Linux** (from open
    question 23's review, 2026-12-07; answered: approved 2026-12-07 by the user, the recommendation; not built yet).  Sub-step 10.1 says
    system.json and the headers' directory must be in RAM, on a mount
    that isn't backed up; `addfile-backup.sh` now refuses them on a
    file system the backup walks (else they come back twice, the second
    time at their own path).  Not every system has such a mount:
    illumos' `/var/run` and `/tmp` are tmpfs, but FreeBSD, NetBSD and
    DragonFly mount no tmpfs by default (`/tmp` is on disk unless the
    installer chose otherwise), OpenBSD has only mfs, and Haiku's
    `/boot/system/var` is on disk.  Sub-step 10 says nothing is mounted,
    and the backup tool writes nothing to the system's disks.
    *Recommended:* use a RAM mount the system has and the backup doesn't
    walk (illumos `/var/run`; `/tmp` where it is tmpfs); else mount one
    of the tool's own (tmpfs; OpenBSD mfs; Haiku ramfs) at
    `/var/run/bko-holt`, mode 0700, unmounted at the end and at the next
    start.  The mount point is the one thing written to disk, once, and
    it is kept empty in the backup as any other mount point.  It holds
    no system file, so unlike a bind it exposes nothing.  Or allow a
    directory on a walked file system that the tool excludes, for
    system.json alone (it holds no secret), and keep refusing headers
    there.
32. **A stick that knows nothing of `bko-unchecked` or `layouts_since`**
    (from the review of open questions 21 and 22, 2026-12-07; answered: approved 2026-12-07 by the user, the recommendation; built 2026-12-08 as far as it can be before RT9 and the backup tool, 385dda00, b90af307 and ebd2ce7b; review fixes 78522663 and "holt-json, stick-config, rescue-tui, rescue-screens: review fixes for oq32": "What open question 32 built").
    Open question 21's write-time check asks only whether the stick's
    bko-holt has `snapshot_layout`.  Every image built from 134286f up
    to 26a79e4a has it, but not open question 22: round-20261206 and the
    mybig512 rescue disk among them.  On such a stick, bko-rescue doesn't
    know the tag, and bko-holt drops `layouts_since`.  So a failed backup
    that holds no system.json is planned from the stick's copy (another
    backup's layout), with no warning at write time or at restore time.
    That is the hole open question 22 closes, open again on those
    sticks.  *Recommended:* bko-holt's api gets a feature
    `layouts_since` (bko-holt passes the time on), the marker carries it
    in `holt_features` as it does today, and `schema_warnings` warns
    `layouts_since_missing` when a stick's list lacks it ("write a newer
    image to this stick").  bko-rescue's tag check isn't in the marker,
    so each image round builds rescue-bin and holt-bin from the same
    commit (or rescue-bin from a later one), and its checks say so.  Or
    nothing: the backup tool says the read-back failed at backup time,
    and Disks says when the stick's copy was written.
33. **Desktop layouts at each backup** (from RT10l's build, 2026-12-07;
    answered 2026-12-07 by the user, the other choice: the backup tool always passes `--keyboard-desktop`, so every backup's system.json (plain text, beside the system's own `canonical`, `at_setup` and `boot_prompt`) carries the users' desktop layouts, with no user name; "it costs very little, and it might be beneficial later"; not built yet).  `dump --keyboard-desktop` reads the users' own layouts (KDE's
    kxkbrc, GNOME's dconf, Xfce, sway, Hyprland, COSMIC) under their
    homes, as open question 3 asked: no user name is written, but the
    backup tool would read files under `/home` as root at every backup,
    and system.json is readable without the password.  The keyboard
    offer names them after the backup's own ("Its desktop also had
    ...").  *Recommended:* the backup tool doesn't pass the flag until a
    `settings.json` key turns it on (open question 4, built), so the
    offer rests on `canonical` alone, as today.  Or always pass it: the
    offer's second line works for every machine, and a German desktop
    over a US console is caught.
34. **Two start-up prompts in different layouts** (from the review of
    RT10l, 2026-12-07; answered: approved 2026-12-07 by the user, the recommendation; built 2026-12-08, 3f96935f and 6072e989; review fixes 08fe790f and "holt-json, rescue-tui, rescue-screens, stick-config, holt: review fixes for oq34": "What open question 34 built").  One `boot_prompt` per machine can't say
    which passphrase takes which layout.  Arch with LUKS / and no `keymap`
    hook (the initramfs asks, in US) and LUKS /home in crypttab
    (systemd-cryptsetup asks, in German) is one such machine.  Today the
    dump gives no layout there and bko-rescue offers neither.
    *Recommended:* a `prompts` list beside `boot_prompt`, one entry per
    container (its UUID or name, `where`, `xkb`), schema still 1, and
    bko-rescue offers the layout before each passphrase from it.  Or keep
    one answer: the Passphrases line says the layout isn't known.
35. **Fit for the other systems and for ZFS** (from RT10m's build,
    2026-12-07; answered: approved 2026-12-09 by the user, the recommendation: not
    in version 1; a smaller disk stays refused off Linux and for pools, and
    the screens say why).  The dumps now say how much is used on the BSDs,
    illumos and Haiku, and in each pool.  But fit still refuses a smaller
    disk there: it rewrites sfdisk's script, and load writes those tables
    itself (`other_family`, a pool there included); and on Linux it never
    shrinks a pool (`member`).  So the plan says how much is used, and
    the screens say "can't be made smaller here", without that figure
    (open question 36).  load
    makes every file system and pool anew and copies the files back, so
    nothing shrinks in place; the work is fit's sums for each system's
    tables (GPT through gpart, MBR with a disklabel inside, VTOC, Haiku's
    MBR) and load writing the changed table instead of the source's,
    with the data test on the mounts' and pools' new figures: about 3 d,
    and a HoltTest `bigger`/smaller cell per family.
    *Recommended:* not in version 1.  A smaller disk stays refused there,
    a bigger one keeps the old sizes, and the screens say why (with the
    space used beside it if open question 36 is approved).  Or build it
    for FreeBSD UFS on GPT first (the most common case), the rest later.
36. **The space used on a disk that can't be resized** (from the review of
    RT10m, 2026-12-07; answered: approved 2026-12-09 by the user, the
    recommendation: `cant_resize`'s row and text show "N GB in use at the
    backup"; built 2026-12-09: rescue/src/app/disks.rs and strings.rs,
    rescue-screens.md's "Too small for the data").  Since RT10m, `sizes[].used_bytes` and the
    plan's `largest.used_bytes` have a figure on the other systems and
    for a pool on one partition.  But bko-rescue shows `used_bytes` only
    for `data_wont_fit` and the shrink text; `cant_resize`'s row ("too
    small: P can't be made smaller here") and text, and the much-bigger
    row, never read it.  So off Linux, and for any pool, the figure is in
    the plan and on no screen.
    *Recommended:* show it.  The `cant_resize` row and text add "N GB in
    use at the backup" where `used_bytes` is given, and say nothing more
    where it isn't; the much-bigger row stays as it is.  A small step in
    rescue/src/app/disks.rs and strings.rs, with rescue-screens.md's text
    and app-test.py's screens: about 0.25 d.  Or leave the screens as
    they are: the figure stays for the plan's readers only.
37. **Growing what is inside the largest partition** (from the review of
    RT10n, 2026-12-07; answered: approved 2026-12-09 by the user, the other
    choice: the later step, fill also grows one LV (the root's, or the
    largest) and its filesystem into the new extents, a choice on the much
    bigger screen, about 1 d with HoltTest1 `bigger`+fill on an LVM guest;
    the concrete text, `--fit SRC=fill-lv`, is "Fill that grows one LV
    too" under "Disks of another size", written 2026-12-09; it and its
    open points 37a to 37g approved 2026-12-10 by the user, as
    recommended; built 2026-12-10, holt, bko-rescue and HoltTest1's
    `HT_FIT=fill-lv` ("What fill-lv built"); the farm proof is the
    user's).  `--fit SRC=fill` grows the largest
    partition.  A filesystem that filled it grows with it.  But where the
    partition holds LVM, the new extents stay free in the volume group
    (no LV grows); a thin pool takes them, its thin volumes keeping their
    sizes; and a filesystem that didn't fill its partition keeps its size.
    So on most LVM machines (Fedora, Mint, Pop, Kali, Rocky) "grow to
    fill" leaves / as it was.  Since the review fixes the screens say so
    (`grow.mount_stays`), so nothing is claimed that doesn't happen.
    *Recommended:* keep it so in version 1: restore fidelity first, the
    LVs as the backup had them, the free extents there for `lvextend`
    later.  Or a later step: fill also grows one LV (the root's, or the
    largest) into the new extents and its filesystem with it, a choice on
    the much bigger screen: fit's sums for the LV and its filesystem, the
    plan and status checks, HoltTest1 `bigger`+fill on an LVM guest; about
    1 d.

38. **Open's commands in the plan** (from RT10o's build, 2026-12-07;
    answered: approved 2026-12-09 by the user, the recommendation: open's commands
    listed in the plan document, an `open` stage list, and on the Commands
    screen for Go on, not in `plan_sha256`; holt side built 2026-12-09: the
    plan document's `open`, outside the hash; bko-rescue side built
    2026-12-09: Commands on a Go on that opens lists open's commands first
    under their own heading, or says this stick's bko-holt doesn't list
    them; rescue-screens.md's "Commands").  `--only open`'s commands are in no plan: not the text plan,
    the plan document or `plan_sha256`.  So the Commands screen doesn't
    show what Go on's open runs, and `--expect-plan` doesn't cover them
    (they come from the same layout and arguments as assemble's, which it
    covers).
    *Recommended:* keep them out of the hash; add them to the plan
    document as `open` (a stage's list of commands) when bko-rescue shows
    them, Commands listing them on Go on: about 0.25 d each side.  Or hash
    them too: every golden plan and recorded hash changes once.

39. **Go on on the machine's own disk after a reboot** (from RT10o's
    build, 2026-12-07; answered: approved 2026-12-09 by the user, the
    recommendation: keep Start again on the machine's own disk).  J14 never takes a disk whose serial or WWID
    is the dump's: after a reboot its old system and load's work can't be
    told apart.  So the commonest bare-metal restore, onto the machine's
    own disk, that reboots part way gets Start again alone, and copies
    everything again.
    Since RT10o's review the same holds for a disk that can't be told
    from it: no WWID or serial on either side to compare
    (`unknown_identity`; a VM's virtio disk, a USB bridge that hides the
    serial).
    *Recommended:* keep it so.  Principle 3 keeps load's marks off the
    target, and a wrong Go on there would treat the old system as load's
    work.  Or let a typed confirmation on Resume ("this is the restore I
    started") stand for the record: a new load flag and bko-rescue's
    screen, about 0.5 d, the risk the user's.

40. **What Cancel? and Power off say of a restart** (from RT10o's
    build, 2026-12-07; answered: approved 2026-12-09 by the user, the
    recommendation: "after a restart, the restore may have to start again
    from the beginning", the goldens made again; built 2026-12-09:
    strings.rs's `stop_text` and `POWER_OFF_TEXT`, app-stop's goldens).  Both said a restart means starting again from
    the beginning (strings.rs).  Since RT10o that holds only on the
    machine's own disk or with a lost temporary key; elsewhere Go on
    opens and copies again.
    *Recommended:* "after a restart, the restore may have to start again
    from the beginning", the screens' goldens made again: about 0.1 d.
    Or leave them: they promise less than there is.

41. **`all_done` after a reboot** (from RT10o's build, 2026-12-07;
    answered: approved 2026-12-09 by the user, the recommendation: under `--json`,
    `all_done` false while an unrecorded target is resumable and there is no
    boot mark, text mode unchanged; built 2026-12-09: status.rs, the
    `bko-holt-status` document's `next`).  After any reboot, status's close row reads done (nothing is
    open), so `next` is null and `all_done` true, though the marks are
    gone and the copy may not have finished.  `resume.stages` don't use
    it, and bko-rescue's Try again doesn't take it as Done while a target
    is `earlier`; a reader that trusts `all_done` alone is misled.
    *Recommended:* under `--json`, `all_done` false while an unrecorded
    target is resumable and there is no boot mark (text mode unchanged),
    with a status test: about 0.25 d.  Or say in the spec that it means
    "done as far as status can see".  (In the same session, since RT10o's
    review, `all_done` after close is right: Go on reads the marks, so
    with the copy complete and boot run it lists nothing, and before that
    it opens.)

42. **Go on after a reboot on OpenBSD** (from RT10o's build, 2026-12-07;
    answered: approved 2026-12-09 by the user, the recommendation: keep Start again
    on OpenBSD).  An OpenBSD target never carries the layout's identifiers as
    J19 reads them: its MBR's signature is 0 and there is no GPT, so
    `ours` is false and Go on isn't offered after a reboot (Start again).
    The disk's disklabel DUID could be the one identifier left, but the
    machine's own disk has it too, and an OpenBSD dump records no serial
    or WWID, so a DUID match can't tell load's work from the old system
    (J14's reason for refusing `same_identity`).  Nor can status see a
    closed softraid volume (bko-holt's probe has no softraid), so it
    can't offer to open one.  HoltTest1's openbsd8-crypt runs the softraid
    opener after close in the same session instead.
    *Recommended:* keep it so: OpenBSD restores are small, and Start
    again is safe.  Or take a DUID equal to the dump's disk's as `ours`,
    the risk the user's on Resume: about 0.5 d with tests.

43. **No virtio disk's serial** (from RT10o's review, 2026-12-07; answered:
    approved 2026-12-09 by the user, the recommendation: read
    `/sys/block/NAME/serial` for a whole disk when the others give none,
    and `HT_RESUME`'s guests get serials; built 2026-12-09: blockdev.rs,
    "A virtio disk's `serial`"; ht1.sh's `HT_RESUME` gives the source's
    and the rescuer's disks distinct serials and expects Go on after the
    reboot; its HoltTest1 round, and aeon's and truenas25-mirror's
    references, wait for the next HoltTest1 run).
    bko-holt's disks get their serial from `device/serial` and udev's
    `ID_SERIAL_SHORT`.  A virtio-blk disk has its serial in
    `/sys/block/NAME/serial` (udev's `ID_SERIAL`), which only disksel.rs
    reads.  So a VM's disk has no identity even when it was given a
    serial (Proxmox's `serial=`, QEMU's), and since the review's fix Go
    on after a reboot is never offered on one (open question 39).
    HoltTest1 therefore can't show Go on after a reboot in a guest.
    *Recommended:* read `/sys/block/NAME/serial` for a whole disk when
    the others give none.  Dumps of guests that have serials gain them
    (aeon, truenas25-mirror: their references change once), and
    `HT_RESUME` gives its guests serials again to show Go on after a
    reboot: about 0.5 d with a HoltTest1 round.  Or leave VMs without Go
    on after a reboot: they Start again.

44. **Only `system.prev.json` first** (from open question 24's build,
    2026-12-07; approved by the user 2026-12-08 as recommended; built
    2026-12-08 as far as it can be before the backup tool, 10bee771: "What
    open question 44 built").  When the whole file doesn't fit beside the
    machine's older copies, `stick_write` removes both before writing
    it.  Often removing only `system.prev.json` (and its `.sha256`)
    would do: the new file is then written while the old `system.json`
    stands, and becomes `system.prev.json` as usual.  Take free 1 MiB,
    an old system.json and a system.prev.json of 10 MiB each, a new one
    of 10 MiB: removing the prev alone makes room.  The stick then keeps
    the layout and never has a moment without a copy it can choose
    while the new file is written (open question 24's risk).
    *Recommended:* try the whole file once only `system.prev.json` is
    gone, before once both are gone (restore fidelity first, and no
    crash gap); not for `body`, a few KiB.  `stick_write` gains a
    `Whole` with a `remove_prev`, `write_steps` its steps, and the
    tests one more case each: about 0.25 d.  Or keep removing both.
45. **A dead clock's log of a failed restore** (from open question 26's
    review, 2026-12-07; approved by the user 2026-12-08 as recommended: keep as built).  A restore that fails under a dead clock
    (2000-01-01) saves its log, and open question 26 keeps it then.  But
    its stamp is the oldest, so the next restore of that machine under a
    right clock removes it first once 10 other logs are there.  Take a
    failed restore on one computer with a flat CMOS battery, then a good
    restore of the same machine on another: the failed one's log goes,
    though it may be the one that says what went wrong.  Reports do the
    same (open question 20).
    *Recommended:* keep it as built.  It goes only at a later restore of
    the same machine, once 10 other logs are there, and its end screen
    said where it was, so it could be copied off first.  Or keep a log
    stamped before 2001 until it is copied off, and say so on the end
    screens as for a log from the future (about 0.25 d; the logs may
    then pass 10, as under open question 26).
46. **An old stick's checked snapshots** (from open question 28's
    review, 2026-12-08; approved by the user 2026-12-08 as recommended;
    built 2026-12-09 with backup-store.md's steps 2-4: `bko-store q46`
    picks the IDs, bko-stick-backup tags them before the move; the QEMU
    case is Q34, a README.txt naming no ID, not run yet.  bko-rescue's
    old-layout reader, approved 2026-12-09 by the user (backup-store.md's
    open question 2), built 2026-12-10: the same snapshots shown
    unchecked, in memory, nothing written; app/scan.rs `old_unchecked`).  On a stick of today's layout
    (bko-stick-backup's BKOBACKUP, e.g. the Gigastone) no snapshot is
    tagged `bko-unchecked`.  A run whose read-back failed leaves its
    snapshot untagged; only the machine's README.txt "Checked snapshot:
    ID" (and restorable.json, for the last run) says which passed.
    backup-store.md's open question 2 has bko-stick-backup move a
    machine's folder to the new layout at its next run, "same
    repository, rename only", and there "checked" is the tag alone.
    Take the Gigastone with lovelace's newest run failed in its
    read-back: after a rename-only move that snapshot counts as checked.
    Snapshot then shows no "(none: choose a backup)" row, the focus is
    on it, and Enter restores the backup whose check failed.  The
    old-layout reader in bko-rescue (not built) treats it as unchecked
    (stick-config.md); the move has no such rule.  A folder that names
    no checked snapshot (backed up before the ID was recorded, or the
    line names a snapshot the repository no longer has) has no rule
    either; with no README.txt at all no check ever passed.
    *Recommended:* before it renames, the move tags `bko-unchecked`
    every snapshot newer than the checked one; with no README.txt,
    every snapshot; with a README.txt but no usable ID, the newest only
    (it gets the row; bko-stick-restore today just says its check can't
    be confirmed).  bko-rescue's old-layout reader treats the same ones
    as unchecked, writing nothing.  It is one `tag --add` on a
    repository the run writes to anyway.  stick-backup-qemu.py's
    migration case gains a failed newest and a folder with no ID.
    Or rename only, as approved, and let a failed run's snapshot count
    as checked after the move.
47. **One passphrase typed in two layouts** (from open question 34's
    build, 2026-12-08; approved by the user 2026-12-08 as recommended;
    built 2026-12-08, db8ebd35 and "holt-json, rescue-tui,
    rescue-screens: open question 47 built", review fixes 3e0819eb: "What
    open question 47 built").  A container GRUB opens
    (`GRUB_ENABLE_CRYPTODISK=y`) is asked again by the initramfs unless
    the initramfs has a key for it: crypttab's key file, or since the
    review of open question 34 `cryptkey=` or `rd.luks.key=` on the
    command line, or mkinitcpio's /crypto_keyfile.bin.  One it can't see
    (a key added to the initramfs another way) is still listed twice:
    the second entry is then a guess.  GRUB's prompt
    is US unless grub.cfg loads a keymap for `at_keyboard`; the initramfs
    may load German.  A group of containers that shares one passphrase
    (keyctl) can be asked at prompts in different layouts too.  Take a
    German Arch with LUKS / inside /boot's container and the `keymap`
    hook: `prompts` gives GRUB us, then the initramfs de.  bko-rescue now
    offers no layout there; the passphrase line says it is asked in
    English (US), then in German (de).  A passphrase with a Y, a Z or most
    symbols then opens the disk at one prompt and not the other.
    *Recommended:* keep the line, and when the passphrase is typed, warn
    (not refuse) if it has a character whose key differs between the two
    layouts, for the pairs the stick knows (US against de, at, ch: the
    `layout_moves` table), naming the characters; about 0.5 d.  Or keep
    it as built: the line alone.
48. **bko-rescue's disk guard** (approved 2026-12-09 by the user; built
    2026-12-10, "bko-rescue: --only-disk for each disk confirmed on
    Review").  Since 2026-12-05 load takes `--only-disk` and
    `--exclude-disk` (Commands and flags), but bko-rescue passed neither,
    so a disk attached and not chosen (a backup drive, an old disk, the
    stick) was kept safe only by the `--map`s and `--erase`s it gives.
    *Answer:* Review's plan and every load run after it pass
    `--only-disk` for each disk confirmed on Review (each `--map`
    target), so every other attached disk is untouchable, as
    bko-stick-restore already does per target; and a `bystander_touched`
    refusal (and `target_bystander`, `erase_bystander`) blocks the
    restore and shows bko-holt's why on screen, the user able to go back
    (disconnect the disk and try again).  *Built:* holt_args.rs's
    `Load::only_disk` (after the `--erase`s); `App::review_load` gives it
    to Review's plan (whose runs inherit it through `run_of`), Try
    again's status and plan and Install without an entry's plan; Disks'
    plans and the status before Review name none, since every disk there
    is a candidate.  plan.rs's `BYSTANDER_CODES`: Review's help "a disk
    left alone is in the way" names the disk (the plan's candidate for
    the problem's `target`), quotes bko-holt's text, and offers Go back
    and change it (Disks), Try again (plans again) and Back.  A refusal
    at run time (the run's `problems`) is Failure's "checks stopped the
    run", as any.  bko-holt needed no change.  The fixtures' argv carry
    it (make-disk-fixtures.py, whose hand-written plans for those calls
    list the bystanders as bko-holt does), and app-lovelace-bystander is
    the refusal; goldens app-review-bystander and app-help-bystander.
    *The capability list:* bko-holt's `features` (the api document,
    jsonout.rs `FEATURES`) does not list `--only-disk` (approved
    2026-12-10 by the user, "for now": the user is reluctant to hide
    options, and took this one because an older bko-holt without the
    flag fails safe: it refuses the run, "unknown argument").
    As built: `FEATURES` names none; look at it again when the list is
    next changed.
49. **bko-holt's own sftp runs** (from the sftp host-key screen's build,
    rescue-tui.md, 2026-12-10; answered: approved 2026-12-10 by the user;
    built 2026-12-14).  bko-rescue gives rustic-bko an sftp repository as
    `--repository opendal:sftp` with `OPENDAL_*` variables (rescue's
    app/repo.rs, `sftp_env`), since rustic-bko has no `sftp:` backend.
    bko-holt's own rustic-bko runs (`luks-headers`, `snapshot-layout`,
    load's restore and every other run with `--repo`) still pass
    `--repository sftp://...`, which rustic-bko refuses, so no restore
    from an sftp server gets past them.
    *Answer:* a batch of its own for bko-holt:
    - `--ssh-key FILE` beside `--repo` (the key stays in its file), and
      the same translation bko-rescue's `sftp_env`
      makes: `--repository opendal:sftp`, `OPENDAL_ENDPOINT=ssh://HOST:PORT`
      (the port always), `OPENDAL_ROOT=/PATH`, `OPENDAL_USER`,
      `OPENDAL_KEY=FILE` and `OPENDAL_KNOWN_HOSTS_STRATEGY=strict`; the
      login name and host checked as repo.rs checks them.
    - Keys only in v1: no password login.
    - The server's key is in root's known_hosts in RAM, put there before
      bko-holt runs (bko-rescue's host-key screen, app/hostkey.rs);
      bko-holt adds none and asks nothing (strict: an unknown key fails).
    - An `sftp://` address's path is always from `/` (opendal's root is
      absolute), not from the login's home as restic's `sftp:` takes it
      (backup-store.md, stick-config.md).
    - The login name is the address's (`sftp://USER@HOST/...`), else
      root.
    - opendal's folder creation is left as it is, no fork patch: its sftp
      service makes each folder of `OPENDAL_ROOT` that isn't there when it
      connects (opendal-service-sftp 0.59.5, core.rs), so a path typed
      wrong leaves empty folders on the server and then finds no
      repository there.
    *Built:* holt/src/sftp.rs (`parse`, `env`, `archiver_repo`, `check`):
    `load`, `luks-headers` and `snapshot-layout` take `--ssh-key FILE`
    (an absolute path; with an `sftp://` `--repo` and rustic-bko only,
    else bad arguments; under --json checked as a key file is, load's
    `key_file_unsafe` problem with `--ssh-key FILE` in its text).  An
    `sftp://` address rustic-bko can't be given (no path, a password, a
    login name or host as repo.rs refuses them, a bad port) is refused as
    bad arguments.  The variables are set on every archiver step of
    load's restore stage (`Cmd::archiver`: the restore, the msdosfs
    wrapper, the `restore --help` check, the shared snapshots' and raw
    images' scripts; the plan shows them before the command and in each
    step's `env`), on the raw-image listing (rawlist.rs, through
    `Runner::run_archiver`'s new ENV) and on luks-headers' and
    snapshot-layout's dumps (`luksfetch::run_dump`).  `OPENDAL_USER` is
    always set, root when the address names none.  restic-bko keeps its
    own `sftp:` backend: an address goes to it as it is, and `--ssh-key`
    is refused.  `report-bug` takes `--ssh-key`'s and `OPENDAL_KEY`'s
    paths as key files and a repository's host and login name (root
    kept; one that says what an account is for goes only where it stands
    as the login) as a hostname and a user name, an IP address as an
    address, its folder as a secret when 8
    characters or more (a shorter one, or a word of the report's own, only
    where it is named as `OPENDAL_ROOT`: `OPENDAL_ROOT=R` and the env
    pair, e8943e2a, or follows its host), from any address (`rest:` and
    restic's `sftp:`
    too, percent-encoded or not) and from the `OPENDAL_*` variables
    alone: in the documents, the logs and the run's own arguments,
    `--flag VALUE` or `--flag=VALUE`, whether load takes them or not
    (QA 30).  The ssh masters
    opendal's ssh leaves (`ssh -M -f -o ControlPersist=yes`, a daemon out
    of the archiver's group) are ended after each run however it ended:
    each sftp run gets its own `XDG_STATE_HOME` and its sockets get `ssh
    -O exit` (sftp.rs `Masters`, 1ee41906; bko-rescue's jobs the same,
    sys.rs `SshState`, 43079aa4).  A text-mode writing load given SIGTERM
    or SIGHUP alone (not its group) while a command runs passes it on to
    that command, waits for it (SIGKILL after 10 s), ends its masters and
    then dies of the signal, as before; with no command running it dies at
    once (sys.rs `catch_term_signals`; --json's stop is unchanged).  When
    an sftp login fails, luks-headers', snapshot-layout's and load's
    failure text adds ssh's reason (a refused key, an unknown host key, a
    closed port) from opendal's `Source:` block (or restic-bko's
    `subprocess ssh:` lines), which rustic's `Message:` and its last lines
    leave out (sftp.rs `archiver_cause`; load's `tail` stays the last 5
    lines).  bko-rescue's `repo::place` refuses an
    sftp address as `parse` does, and gives `OPENDAL_USER=root` when the
    address names none (c0374903).  bko-rescue passes the session's key copy (`ssh-key`, one of
    its secret files, so also a `--wipe-secret`) as `--ssh-key` on
    luks-headers, snapshot-layout and every load with `--repo`, for an
    sftp address only, and none after `keys_done` (holt_args.rs,
    `App::ssh_key_for`).  No new crates.  Tested with fakes only (unit
    tests and json_cli's fake archivers); not yet tried against a real
    sftp server.
50. **A newer bko-rescue with an older bko-holt** (2026-12-14; answered:
    "Yes, fix it", the user, 2026-12-14; built 2026-12-14).  bko-rescue
    passes `--ssh-key` to bko-holt for an sftp repository since open
    question 49, but bko-holt only took it from b45ce8d2, and its api
    `features` didn't say so; bko-rescue checked only `fit_per_disk`,
    `fit_fill_lv` and `layouts_since`.  The image round's commit check
    (img_round.py `rescue_check`) passes a holt-bin older than rescue-bin,
    so such a pair would pass it and fail every sftp restore at its first
    plan with `unknown argument "--ssh-key"` (bad arguments).
    *Every flag bko-rescue passes, against bko-holt's history since the
    api's `features` existed (ea86b9ce, 2026-11-24):*
    - `--version --json`: the first call, before any feature is known;
      a bko-holt without it answers in text, `HOLT_TOO_OLD`.  Every other
      call comes after it, on a bko-holt that passed `api`, so
      `documents` (`NEEDS`: stick, recovery, stick_copy, plan, status)
      cover `stick --json`, `stick --copy`, `recovery-words`, `load`'s
      `--expect-plan`, `report-bug --attach` and `--strip-file` (all
      before stick_copy, b9bc4ebb), and `--luks-header-dir`, `--reformat`,
      `--key-file`, `--map`, `--erase`, `--snapshot`, `--removable`,
      `--no-nvram`, `--through`, `--only` (older still).  A report made
      on Start's problem screen passes `--output` alone (no strip lines,
      nothing attached yet).
    - `luks-headers`: called only for a layout whose copy counts headers,
      which only a bko-holt with it counts (3100b259); `snapshot-layout`
      and its `--install-id`: only when `documents` lists
      `snapshot_layout` (134286f3).
    - `--fit`: `fit_per_disk`; `--fit SRC=fill-lv`: `fit_fill_lv` (as
      before).
    - `--only open`: only when status's `resume.stages` says so, which
      only a bko-holt with it writes (`open_stage`, 2ed75ba4).
    - `--accept-empty VG/LV`: only for bko-holt's own `lv_unread` problem,
      from the same commit (22704182), and for a `raw_image_missing` that has
      an `lv`; `--accept-empty DEV` likewise only
      for its `fs_unrecognised`, `only_copy`, `zfs_stale_pool`,
      `zfs_not_imported` and `boot_area_missing` problems, which only a
      bko-holt that takes it writes;
      `--accept-luks-defaults` only for its `luks_unread` problem.
    - `--leave-out-disk`: only for bko-holt's own `disk_not_in_backup`
      problem, and an `only_copy` with `disks`, not for `unsupported` with `disk` (coded 2026-12-18; the flag is older, 2026-12-03).
    - `--leave-out-vg`: only for what an `unsupported` problem has in its
      `leave_out_vg`, which only a bko-holt that takes the flag writes
      (2027-01-01).
    - Not covered before: load's `--only-disk` (3997e3e5, 2026-12-05,
      after `snapshot_layout` and before `open_stage`), passed on every
      plan from Review on, dry runs too; `--wipe-secret` (e6ad44ee,
      2026-12-10, after `fit_fill_lv` and before `stick_boot_default`),
      on every committing run; `--ssh-key` (b45ce8d2), on every run that
      reaches an sftp repository, which a bko-holt without it can't reach
      at all (its rustic-bko is given `sftp://...`).
    *Built:* bko-holt's `FEATURES` lists `only_disk`, `wipe_secret` and
    `ssh_key` (jsonout.rs).  bko-rescue (app/mod.rs `api`) counts
    `only_disk`, or `open_stage` or `fit_per_disk`, as the first;
    `wipe_secret`, or `stick_boot_default`, as the second; `ssh_key`
    alone as the third.  Without the first, and in a run that may write
    without the second, Start's problem screen says what this bko-holt
    can't do (`holt_lacks`: "older than this bko-rescue ... nothing has
    been written"), before a machine is chosen: nothing but `--version
    --json` has run.  Without the third, Repository stops at an sftp
    address before its host key, a password or a plan (`holt_no_sftp`:
    Type a location, Another machine, Shell, Report, Back; no Try again);
    a local or REST repository goes on.  `holt_args::needs` names the
    features a command line needs; each caller that can pass one asks
    `App::holt_lack` first and, should it ever answer (the two checks
    above come first), shows one problem screen naming the flag
    (`Problem::holt_lacks`; a restore's run fails in the same words) and
    runs nothing; `App::holt_cmd` builds none whose feature this
    bko-holt lacks (the app tests fail on one built without asking).  The fake bko-holt (testvm/rescue/fake-bko-holt) refuses
    `--ssh-key`, `--wipe-secret`, `--only-disk` and `--fit` as an older
    bko-holt does (exit 2, `bad_args`, logged `refused`) when its
    scenario's api document doesn't list them, and so does the Rust
    tests' fake (a panic); every scenario's api document bko-rescue
    accepts lists the three (make-disk-fixtures.py `flag_features`).
    Tests: holt_args' `a_load_needs_a_feature_for_each_later_flag`,
    the app tests
    `a_bko_holt_without_a_flag_every_restore_passes_stops_at_the_start`
    and `a_bko_holt_without_ssh_key_stops_an_sftp_address_at_repository`
    (goldens `app-holt-lacks-only-disk`, `app-holt-no-sftp`), app-test.py's
    `test_older_holt`, jsonout's `the_flag_features_are_listed_and_taken`.
    The image round (review of 2026-12-14): `img_round.py`'s
    `rescue_check` also refuses a holt-bin commit that lacks one of
    `RESCUE_HOLT_FLOORS` (dd49f613, b45ce8d2, e6ad44ee, 3997e3e5: the
    features, `--ssh-key`, `--wipe-secret`, `--only-disk`) that
    rescue-bin's commit has, so no image pairs a bko-rescue with a
    bko-holt it refuses or that refuses it; marker.py's `WANTED_FEATURES`
    warns of a bko-holt without `ssh_key`.  The last guard's fallback
    (`a_command_line_this_bko_holt_would_refuse_gets_one_problem_screen`)
    and a REST restore to Done with a bko-holt without `ssh_key`
    (`a_bko_holt_without_ssh_key_restores_from_a_rest_server_to_done`)
    have tests; app-test.py's `test_older_holt` also drives Start's
    `wipe_secret`-only refusal and its dry-run exemption.  The illumos
    image keeps `ssh-keyscan` (keep.backotter, checks.sh `tools`), which
    bko-rescue's host-key screen needs: without it a fresh stick's
    strict host-key check refused every sftp server.
