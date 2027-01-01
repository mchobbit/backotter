# Backing up a running Linux system (`bko-backup`)

Status: approved by the user 2026-12-14, all open questions as
recommended.  Nothing is built.  Branch `bko-backup`.

## Goal

A user backs up the Linux system they are running, on a schedule, without
booting the rescue stick, and restores it later with the stick (bko-rescue)
exactly as a stick backup restores.  One run:

1. dumps the disk layout (`bko-holt dump`'s pipeline) and puts it in the
   snapshot as `/.bko-holt/system.json`, with the kept LUKS2 headers;
2. snapshots each file system that can be snapshotted safely (btrfs, ZFS,
   an LV with room for an LVM snapshot) and reads the rest live through a
   read-only bind tree;
3. backs up with rustic-bko, the snapshot tagged `bko-unchecked`;
4. reads the snapshot back as a restore would, and removes the tag only
   when that passes;
5. says, per file system, whether it was captured at one moment or read
   live;
6. writes system.json to the rescue stick's config partition when one is
   plugged in.

Later, BackShot1's phase 1 calls `bko-backup run`, so every distro BackShot1
tests (and v1 supports) exercises the product's backup, not a test-only
script.

Restore fidelity comes first (CLAUDE.md): what the restore writes must keep
what the source had.  Where this tool can't capture something so that load
gives it back exactly, or so that a restore can proceed at all, it refuses,
by name, rather than make a backup that would restore wrong.

## Non-goals (v1)

- Off Linux (BSDs, illumos, Haiku).  The off-Linux recipe (`--add-file`, no
  mounts; stick-config.md sub-step 10) stays reference.
- sftp targets, cloud targets, several targets per machine.
- A GUI or desktop notifications.
- File-level restore (single files): `rustic-bko restore` by hand does that.
- Backing up part of a machine (holt-json.md open question 27: whole
  machines only).  Folders can still be left out (`exclude`, below), a
  data disk the system doesn't need can be left out by name, and so can
  what is on a recorded disk that no backup would have, such as Windows on
  the system disk (Setup step 3).
- The special systems listed under "Refused in v1": each gets its own step
  later.
- Driving restic-bko.  The repository stays readable by stock restic
  (archiver-flags.md, CLAUDE.md), but this tool runs rustic-bko only.

## Facts this spec rests on (checked 2026-12-14)

- holt/Cargo.toml: `bko-holt` 0.2.6, edition 2024, `rust-version = "1.85"`,
  no dependencies on purpose; lib `bko_holt`; a second `[[bin]]`
  (`bko-recovery-words`) is built but not shipped.  Release builds are
  `lto` and `strip`.
- rustic and rustic_core (the forks) are `rust-version = "1.91.0"` with
  hundreds of crates in rustic's lock file.  Linking rustic_core would break
  both the zero-dependency rule and MSRV 1.85, so rustic-bko runs beside
  bko-backup as a child process, as it does for bko-holt load and bko-rescue.
- Library entry points: `bko_holt::dump_with(&Sys, &DiskChoice,
  &luksheader::Options)` (lib.rs; the supported-OS gate and the per-distro
  refusals are inside it), `choose_disks`, `Sys::host()`.  `dump_with` is
  not the whole dump: holt/src/main.rs sets the keyboard flag on `Sys`
  (`.with_keyboard_desktop()`, not a `dump_with` argument), and after
  `dump_with` runs `redact::scrub_recovery_keys` ("Never a recovery key,
  whatever a file the dump read held") and refuses a layout over
  `LAYOUT_MAX`.  Dump's flags: `--only-disk`, `--exclude-disk`,
  `--keep-luks-header DEV|all`, `--luks-header-dir DIR`,
  `--keyboard-desktop` (all built).
- Dump refuses to leave out a disk only when the system *needs* it
  (`report::needed_by_system`): a file system mounted at one of
  `SYSTEM_MOUNTS` (`/`, `/boot*`, `/efi`, `/usr`, `/var`, `/home`, `/root`,
  `/opt`, `/etc`, `/nix`, `/gnu`, `/sysroot`), a PV of a VG with an active
  LV, active swap.  A disk holding `/srv`, `/data` or `/var/lib/postgresql`
  is not "needed".
- `storage.backup_sources` (report/sources.rs): per file system its `path`
  in the tree, `from` (where the running system has it, null when it
  doesn't), `device`, `fstype`, `subvol` (as the kernel writes it, with `\040`
  for a space), and a `mount` hint for one the
  system doesn't mount; the hint's `command` may be `bko-holt ro-mount`,
  `zfs-mount` or `xfs-mount`.  A btrfs mounted without `subvol=` or
  `subvolid=` is its default subvolume, "the top level unless set".
  `bko-holt ro-mount` (rolog.rs) mounts XFS, ext3/4 or btrfs read-only
  without writing to the device (a dirty log is replayed into a throwaway
  device-mapper snapshot), XFS with `nouuid`.
- Restore side, built: `bko-holt snapshot-layout` (snaplayout.rs,
  `SYSTEM_PATH` = `/.bko-holt/system.json`), `bko-holt luks-headers`
  (luksfetch.rs, `REPO_DIR` = `/.bko-holt/luks-headers`), load's
  `snapshot_root` (rootmeta.rs), `rawpart-stage` (rawpart.rs), load's empty
  `-P` profile (load/archprofile.rs).  `snapshot-layout` and `luks-headers`
  run `rustic-bko` from PATH unless `--archiver` names one, always put
  `--repository REPO` on its argv (luksfetch.rs `argv_path`), and refuse a
  `--repo` whose URL holds a password (`load::plan::repo_has_password`):
  a REST repository that needs a login is reached by `--repo-file` (BB12).
- A kept LUKS2 header is opened at restore only with a key one of its own
  keyslots takes: load restores it (`luksHeaderRestore`) and asks for the
  *old* passphrase (KeyAsk kind `luks_kept_header`, unlock
  `old_passphrase`; load/commands.rs).  A TPM2 seal doesn't unseal on the
  stick or on new hardware, and a FIDO2 key may be gone.
  `source_open_keyslots` counts LUKS2 keyslots no token holds (a
  `systemd-recovery` token's keyslot counts as held there, though its key
  is typed like a passphrase).
- Stick planning, built and waiting for a caller (stick.rs): `parse_marker`,
  `schema_warnings`, `Room`, `room_check`, `stick_write` (answers `Whole`,
  `WithoutLayout`, `RemoveOld`), `without_layout`, `write_steps`,
  `checksum_ok`, `SYSTEM_MAX` (64 MiB), `SECTION_MAX` (16 KiB), `HINT_KEY`
  (`password_hint`).  stick.rs finds only the stick the system booted from
  (`locate_linux`); nothing finds a stick plugged into a running system.
- Recovery key (recovery.rs): `generate()` (12 BIP39 words from 128 bits of
  the system's random source) and `password(&Words)`, the words joined by
  single spaces: a compatibility contract, the password of the repository
  key the words stand for.  bko-rescue's `recovery-words` turns typed words
  into that password.  No setup side exists.
- Keyboard: the dump's `keyboard.canonical` is in XKB names, from XKB or
  from the console map through kbd-model-map's rows (keyboard.rs).
  bko-rescue's keyboard offer read only `keyboard.canonical`
  (rescue/src/app/keyboard.rs); nothing read `at_setup` (rescue-tui.md,
  holt-json.md), though rescue-screens.md says the offer takes it first.
  BB7b made it so (below).
- rustic_core: `check --read-data-subset n/m` keeps only packs whose id
  mod m is n (check.rs `id_matches_n_m`), applied after the snapshot's own
  packs are chosen.  `forget`'s keep-daily/weekly/monthly slots are taken
  by the newest snapshot of each day/week/month in the group, whether or
  not `--keep-tags` keeps it too (forget.rs `matches`).  `repair
  snapshots` rewrites damaged files as `NAME.repaired` and tags the result
  `repaired`.  rustic's snapshot filters can't exclude a tag except by
  `--filter-fn` or `--filter-jq`.
- t2 keys HoltTest2's cells on every path under `holt/` but `target/`,
  `tests/` and `*.md` (testvm/test2/t2lib/carry.py `holt_code_paths`); a
  change there that is neither version-only nor plan-visible makes all 106
  cells due (plan.py `holt_code_rule`).
- holt-bin holds `PLATFORM/bko-holt` and a SHA256SUMS of those alone
  (stick/img-refresh-holt.sh); rustic-bko is in bko-bin, a separate set;
  testvm/promote-bins.sh checks each set's layout.
- The backup logic exists only as shell and Python:
  - `stick/layer/usr/local/bin/bko-stick-backup` (bash): the snapshot format
    restore expects (`--as-path /`, `--add-file
    /.bko-holt/system.json=FILE`, `--set-atime yes`, `--group-by
    host,label`, saved `--tag bko-unchecked`, `check --read-data`, then
    `tag --remove bko-unchecked`), the B6 rule for an installed system's own
    `/.bko-holt`, read-backs with `--archiver "$BIN/rustic-bko"`.  A
    machine with no `/var/lib/backotter/install-id` is named
    `root-<root fs UUID>` (a ZFS root: its dataset GUID).
  - `stick/layer/usr/local/bin/bko-store` (python3): system.json
    (`system-json`), `snapshot_root` (`root_meta`), `layouts_since`,
    store.json, backups.txt.  Its system.json has no `machine.dmi`, no
    `os.secure_boot`, `requirements.zfs_features` always `[]`,
    `repository.kind` always `local`, no `backup.capture`, and `written`
    is the current time.
  - `testvm/realworld/backshot1/bs1-backup` and `bs1-common` (bash): the
    live bind tree from `backup_sources`, hint mounts, the coverage checks,
    the per-distro holds and "moved during the backup" checks.  It takes no
    file system snapshot (its header says so).  Its `check_coverage` walks
    `lsblk FSTYPE` against `REAL_FS`, so a ZFS vdev (`zfs_member`) never
    matches: ZFS datasets aren't coverage-checked.  Its REST probe is a
    HEAD of `config` through Python's urllib.
  - `testvm/realworld/backshot1/bs1-rustic`: a REST login's password goes
    to rustic-bko in `RUSTIC_REPOSITORY`, never in argv, and its stderr is
    filtered.  bko-holt reaches such a repository only because BackShot1
    gives it bs1-rustic as `--archiver`, which takes `-r`/`--repository`
    out of argv.
  None of it can go into a static binary as it is: it is ported to Rust.
- bko-rescue (rescue/src/app/repo.rs `place`) takes `rest:http[s]://` URLs
  with a user name but never a password, and has no screen for a REST
  login's password.
- QEMU guests: the only thin-LVM guest is `vanilla3` (ABRoot, refused in
  v1); Solus's is `solus49`.

## Decisions

1. **Name.**  The binary is `bko-backup`.  The stick's GRUB entry IDs
   `bko-backup`, `bko-backup-serial`, `bko-backup-ram` (boot-menu.md,
   holt/src/stick/boot.rs, stick/make-img.sh) are menu IDs, not commands,
   and the stick ships no file of that name; both keep their names.
   boot-menu.md gets a line saying so.
2. **Its own crate on bko-holt's library.**  A crate `bko-backup` at the
   repository's top (`backup/`), depending on bko-holt by path
   (`../holt`) and, since DI3, on one library of another's,
   `minisign-verify`, a copy of which is in `backup/vendor/`
   (distribution.md, D8); on nothing else.  Same edition, MSRV (1.95 since
   2026-12-28) and lint policy, `lto` and `strip`.  It uses bko-holt's dump pipeline, stick
   planning, recovery and JSON code (made `pub` where they aren't).
   Outside `holt/` so a bko-backup-only commit doesn't make HoltTest2's
   106 cells due (t2's `holt_code_paths`); the few bko-holt changes it
   needs (BB0, BB12) do, once each, and are budgeted (BB13).  Built static
   as bko-holt is (glibc `+crt-static`, amd64 and arm64).  Open question
   21 has the alternative.
3. **rustic-bko beside it, never linked.**  Every call gets the empty `-P`
   profile (as load/archprofile.rs), `--no-progress`, and the cache
   below.  Version gate: `backup --help` must list `--add-file` (as
   bko-stick-backup checks).
4. **The bundle.**  `bko-backup`, `bko-holt` and `rustic-bko` of one image
   round, as their own bin set `backup-bin` (`linux-<arch>/{bko-backup,
   bko-holt, rustic-bko}` and one SHA256SUMS), built from that round's
   holt-bin and bko-bin files, never inside holt-bin (BB13).  Installed
   together under `/usr/local/lib/backotter/` (open question 2) by setup,
   or in `/usr/libexec/backotter/` by a package (distribution.md, "Built
   (DI1)"); a command uses the bundle its own program is in.
   bko-backup runs the bundle's bko-holt for the read-backs
   (`snapshot-layout`, `luks-headers`), the commands a restore runs, and
   for hint commands; the read-backs with `--archiver` naming the
   bundle's rustic-bko, never a rustic-bko from PATH.  Both programs are
   started from copies in RAM of the bytes it checked, so a bundle
   replaced meanwhile never mixes versions (DI1).
5. **The snapshot format is bko-stick-backup's.**  `--as-path /` over a
   tree, the tool's own files with `--add-file` (system.json, LUKS2
   headers), `--set-atime yes`, `--group-by host,label`, `--host` the
   system's host name.  On Linux this replaces stick-config.md's staging
   root (sub-steps 4-6: root's top entries bound one by one,
   `S/.bko-holt` bound from RAM) for this tool: the root file system (or
   its snapshot) is bound whole at the tree's top, and `--add-file` merges
   into an existing `/.bko-holt` keeping its metadata.  backup-store.md
   already says `--add-file`.
6. **One private namespace, entered first.**  Before preflight the tool
   enters its own mount namespace (`unshare(CLONE_NEWNS)`, `/` made
   rprivate, checked) and mounts its tmpfs at `/run/bko-backup` (0700; its
   parent checked to be in RAM first, stick-config.md sub-step 2).  The
   target mount, the header directory D, the snapshot mounts and the tree
   T are all made under it, so nothing the tool mounts is seen by the
   system and a tmpfs never hides an earlier mount.  Hooks and rustic-bko
   run in it as children (parent-death signal set).  stick-config.md
   sub-steps 1, 3, 7 and 8 hold as written.
7. **Saved tagged, untagged on a pass.**  Each snapshot is saved with
   `bko-unchecked` and the tag is removed only when the read-back passes
   (backup-store.md, bko-stick-backup).  This replaces stick-config.md's
   "tag after a failure": a crash or power cut during the check leaves the
   snapshot unchecked.  The rest of "A snapshot whose read-back failed"
   holds: never forgotten, never untagged by the tool, counted by
   `status`, no stick write; but a `bko-damaged` one still missing blobs
   goes at a due prune once a checked one is made after it (open
   question 19, changed 2026-12-22), and an
   `inconsistent:WHAT` one after 7 days (open question 14).  Failures
   that are not read-back failures:
   open question 14.
8. **Snapshots where they are safe, live reads elsewhere, said either
   way.**  See "Consistency model".  Snapshots are written to the
   system's own disks for the run and removed after, which
   stick-config.md's "writes nothing to the system's disks" forbids as
   written: open question 15.
9. **Defer or fail, never hold.**  The tool doesn't stop, mask or pause
   the system's services (BackShot1's `mask --runtime` holds stay
   BackShot1's).  A busy system defers the run; a change the backup can't
   stand fails it.  The one thing it holds is sleep, idle and the lid
   switch, for the run.
10. **One repository per machine, checked.**  backup-store.md's layout on a
    local drive; on a REST server, one repository URL per machine and no
    store files (REST serves only repository files).  A repository whose
    newest snapshot's system.json names another install ID is refused
    (Setup step 5, Run step 1).  See "Targets".
11. **Keep every LUKS2 header, and only restorable ones.**  `dump
    --keep-luks-header all`, as bko-stick-backup: load writes each back,
    so the TPM2, FIDO2 and recovery tokens and the volume key come back.
    Because load then opens the kept header with a key one of its own
    keyslots takes, stick-stacks.md D5 applies here, at setup and every
    run: a LUKS volume none of whose keyslots is a passphrase's or a
    recovery key's (every keyslot held by a `systemd-tpm2`,
    `systemd-fido2`, `systemd-pkcs11` or clevis token; a
    `systemd-recovery` keyslot counts as usable) is refused, exit 3,
    naming it, with "add a passphrase or recovery keyslot
    (`systemd-cryptenroll --recovery-key`) and keep it" (planted fault
    F14).  So is a LUKS2 volume whose header the dump couldn't read (load's
    `luks_unread`): none of its keyslots is known.
    The layout holds each header's keyslots and tokens, so
    bko-rescue can later say which key a kept header needs before the
    wipe.
12. **State in one place.**  `/var/lib/backotter/` (mode 0700), backed up
    with the system, so a restore brings back the tool's setup:
    `install-id`, `layouts-since`, `sequence`, `config.json`, `password`
    (0600), `rest-url` (0600, only with a REST login: the whole URL, password
    included; `config.json` has the URL with the user's name only),
    `sticks.json`;
    and while a read is owed, `read-all` or `read-packs` (Run step 14;
    they hold only while a snapshot in the repository carries
    `bko-read-owed`, so a restored older state can't lose an owed read;
    the tag approved by the user 2026-12-16); and `read-share`, the share
    of the old packs the next run reads (Run step 11); and
    `release-seen`, the highest release number that `verify-release` has
    seen, which may be there before setup (distribution.md, "Built (DI3)").

## CLI

```
bko-backup setup [--answers FILE] [--new-id]   interactive, once (again to change it)
bko-backup install [--switch]
bko-backup run [--dry-run] [--json] [--no-stick]
bko-backup status [--json]
bko-backup stick [--stick ID] [--allow-fixed-disk /dev/X]
bko-backup stick repair [--stick ID]
bko-backup stick write [--manifest FILE] [--device /dev/X] IMAGE
bko-backup check [--full] [--repair]
bko-backup prune [--dry-run]
bko-backup verify-release [--older] [--list] MANIFEST [FILE...]
bko-backup --version [--json]
```

- `setup`: see "Setup".  Needs a terminal, unless `--answers FILE` (a JSON
  file of the answers, for tests and BackShot1; the password from a file
  it names).  `--new-id`: a new install ID, for a real second machine
  restored from another's backup (open question 11).
- `install`: only setup's step 2, for backotter-get: puts a tarball's bundle
  in place, or over an older one, and asks nothing (distribution.md,
  "Built (DI4)", with `--switch` and its exit statuses).
- `run`: one backup, never prompts.  What the timer runs.  `--dry-run`
  does every check (supported system, coverage, LUKS keyslots, target
  reachable, room, what would be snapshotted and what read live) and
  writes nothing.  `--no-stick` skips the stick.
- `status`: the last runs' results, what is running now, the newest
  checked backup (when it
  is `partial:N`: N files missing, and the newest complete one), how many
  `bko-unchecked` snapshots are kept and why, how many are tagged
  `bko-damaged` (each can't be restored whole while its blobs are
  missing, its other files can; the first due prune after a checked run
  forgets this tool's of this host still missing blobs, unless the
  repository has a pack that the index doesn't name, open question
  19), whether the
  repository is marked damaged, the stick last written (when, which
  `sequence`) against
  the newest checked backup, the next timer.
- `stick`: writes the own system.json of this tool's last checked snapshot
  (by its `sequence`; read from the repository) to a plugged-in stick now; refused (exit 3) when the
  stick holds a later one of the same repository.  `stick repair`: fsck of the
  config partition; `stick.json` written again when it alone is bad;
  else, or when that fails, a reformat, only after the user types `YES`
  (stick-config.md, "Repairing the config partition").
- `stick write`: ERASES a USB stick and writes a signed rescue image to it, after the
  user types `ERASE` at a terminal; compares it, and puts a BackOtter stick's own
  settings and records back.  Then `stick`, when setup was done.  It needs no setup.
  Its 5 means: the image is good, but the settings or this computer's record aren't on
  the stick (distribution.md, "Writing the USB stick" and "Built (DI5)").
- `check`: `check --read-data` of the newest snapshot (`--full`: of the
  whole repository).  Never untags anything.  `--repair`: the damaged
  repository path (Run step 13, open question 19).
- `prune`: the way out of a full target: step 14 drops old backups only
  after a run that passed, and on a full target none does.  It drops
  what step 14's keep policy leaves out now (the same selection, with
  no run's own snapshot), each said: never the newest checked one, the
  newest complete one, a read-back's failure or a `bko-damaged` one; a
  smaller `keep` in config.json drops more.  The second copy of a backup
  that a cut tag change left (step 12) goes too, whatever its tags.  It
  holds off as a run does
  (exit 3, 4 or 6), also for a restic at work (a lock file under 30
  minutes old: exit 4), and does a read owed first (Run step 11).  That
  read, and the list of the snapshots it then chooses from, are the
  drive's or server's own files, as a run's read-back is: the newest
  backup's snapshot file gone bad there never costs an older one.  The
  room is freed in the same command by the prune that needs the least,
  `prune --max-repack=0`: a new index written, then what no kept
  snapshot uses deleted.  It writes no pack, so there is none to read
  back.  On a local drive with `--instant-delete` (rustic: only where
  nobody else uses the repository; a drive's is this machine's alone),
  the packs and half-written files of failed backups too.  On a REST
  server, where another machine given the same URL can't be seen, only
  marked: a `prune` 23 hours later deletes.  Done once before anything
  is dropped, so that a prune that can't pass (lost blobs, no room for
  the index) costs no backup (exit 1), and again after, the drive
  synced in between.  `--dry-run` says what would go.
- `verify-release`: is this download a real BackOtter release, and not an
  older one?  It needs no setup and no repository, and has exit statuses of
  its own (distribution.md, "Built (DI3)").

Exit status: 0 checked; 1 failed (the snapshot, if saved, stays
`bko-unchecked`; or, once checked, its step 14 was stopped by a signal
or its prune's read failed: result `checked: true`, the read owed to
the next run's step 11; or the local drive couldn't be synced: step
12; or the command would have ended with 0, but its answer couldn't be
written whole on standard output, said on standard error as
`bko-backup: standard output: ERROR`; for `run --json` that line also
says that the backup was made and checked, or a dry run's checks
passed, and the run's own records have its 0); 2 bad arguments or
config; 3 refused (not root, not
Linux, unsupported system or layout, an uncovered file system, a token-only LUKS volume,
another machine's repository: said why); 4 deferred (target absent,
system busy: the timer tries again); 5 checked but partial (files that
couldn't be read, tagged `partial:N` and listed, as bko-stick-backup); 6
repository damaged (a pack failed its read; runs stop until `check
--repair`).  `--json` prints one result document; its schema goes in
jsonout's DOCUMENTS.

Run from a systemd timer (`bko-backup.timer`, daily, `Persistent=true`,
`RandomizedDelaySec=1h`; the service `Type=oneshot`, `Nice=10`,
`IOSchedulingClass=idle`, `KillMode=mixed` and a `TimeoutStopSec` with
room for the hooks' `post`s: see "Hooks"), or from cron where there is no systemd (writes
`/etc/cron.d/bko-backup` where a running cron reads that directory, else
refuses: see setup step 11).

## Setup

1. Refuse early: not root, not Linux, a container
   (`systemd-detect-virt --container` or `/run/.containerenv`), a system
   dump refuses, a system in "Refused in v1".  It runs the dry run's checks
   and shows what a backup would capture and how (the capture table,
   below).
2. Install the bundle (open question 2); a package's stays where it is.
   `bko-backup install` does this step alone.
3. **What is backed up.**  Every file system the system mounts or names
   in fstab (and every ZFS dataset of its pools), listed by disk with
   model, size and serial.  The internal disks the system needs (dump's
   `needed_by_system`, asked about every whole disk: one just added to
   the volume group too) are recorded and can't be left out.  For every
   other internal disk (not removable, or named in fstab without
   `nofail`) the user either records it or leaves out each of its file
   systems by name; a left-out one is recorded by UUID in `config.json`
   (`left_out`), with "a restore doesn't bring it back", and, when its
   fstab line lacks `nofail`, "the restored system will stop at boot
   waiting for it: add `nofail`".  Recorded disks by serial; each run
   passes one `--only-disk` per recorded disk (as bko-stick-backup).
   A file system on several of those disks (btrfs, bcachefs, a ZFS pool,
   an md array) is listed with each, and they are all recorded or none
   (QA 8): load can't make it from some of them.
   Then what the coverage check (Run step 4) finds on the recorded disks
   and in no backup is asked about, one at a time, No the default: a file
   system nothing mounts (Windows, a second Linux) or one mounted at a path
   that isn't UTF-8, a container nothing
   opened, a ZFS pool nothing imported, a dataset nothing mounts, a
   partition bko-holt recognises nothing on (Windows under BitLocker).  Left
   out, it is in `left_out` too, and a restore brings its partition back
   empty; else setup stops, as a run would (exit 3).  Never what the system
   needs (below).
   Setup again offers what config.json leaves out, on either kind of disk,
   as left out still, kept with Enter (an answers file's list is the whole
   of it), and names each entry that is no longer left out.  What changed
   since, so that its entry doesn't cover it (below), is asked about as new.
   Setup stops too (exit 3, `load_refuses`) on a layout `bko-holt load`
   would refuse: no backup of the machine could be restored.
4. The target (see "Targets"): a local drive (its file system UUID), or a
   REST URL (with an optional login, its password typed unseen: BB12).  Reached and
   tested before going on.  Of a drive in a LUKS container it says that a
   restore needs its passphrase or recovery key, as a key file or this
   machine's TPM can't open it on the rescue stick; or, when no passphrase
   opens it (every slot has a TPM's, clevis's or security key's token),
   that the stick couldn't; and names crypttab's key file for it.
5. The repository password, typed twice; or, when the repository exists,
   typed once and tried (Enter alone at any password's prompt is asked
   again).  An existing repository is adopted only when its
   newest snapshot's system.json names this install ID, or the user
   confirms it is this machine's own (a restored machine's state is then
   already back); one with another machine's install ID is refused.  Kept
   in `/var/lib/backotter/password` (0600) for unattended runs.
6. The keyboard the password was typed on: setup asks, offering the dump's
   `keyboard` layouts and "over SSH", and records the answer as
   `keyboard.at_setup` in XKB names only (`{"layout": L, "variant": V}` or
   `"ssh"`, stick-config.md); a console map is turned into XKB names by
   the dump's own kbd-model-map rows.  This answers rescue-screens.md open
   question 12 by asking, not guessing; BB7b makes bko-rescue read it.
7. A password hint, optional, with the warning rescue-screens.md asks for
   (anyone with the stick or a backup can read it; it must not give the
   password away).  Goes in system.json's top-level `password_hint`.
8. **Keys.**  The repository's recovery key, offered (default yes):
   `recovery::generate()`, the 12 words shown once in numbered rows of
   three, then the user types two of them, chosen at random, back.  The
   tool adds a second repository key (`rustic-bko key add
   --new-password-file F`, F holding `recovery::password(words)` in a 0600
   file under `/run/bko-backup`, zeroed and removed after).  The words are
   stored nowhere.  Then the LUKS check of decision 11: each LUKS
   volume's usable keyslots are listed, and a token-only one is refused
   here as in every run.  Setup also says that a restore asks for the
   LUKS passphrase the volume had *when that snapshot was made*.
9. Excludes, optional: folders whose contents are left out (the folder
   kept with its metadata), as bko-stick-backup's `--exclude`; each
   snapshot tagged `excluded:PATH`, so a path with a comma (rustic-bko
   splits tags there) or a control character in it is refused when given.
   A config.json with one, from before that, stops a run, and a dry run,
   before the hooks (exit 2); `check`, `prune` and `status` take it.  Setup
   says a restore brings them back empty.  Setup again offers config.json's
   earlier ones, kept with Enter (an answers file's list is the whole of
   it), and names each that is no longer kept, as it does the hooks.
10. Database hooks, optional (see "Hooks").
11. Writes `/var/lib/backotter/`, the install ID if there is none (open
    question 18: a new UUID, or the `root-<uuid>` a stick backup already
    uses; never `/etc/machine-id` or the DMI UUID: stick-config.md), the
    timer or cron file, then checks it is live (`systemctl list-timers
    bko-backup.timer`, or a cron daemon running that reads
    `/etc/cron.d`) before saying it is set up; and offers a first run now.

*Built (BB7, backup/src/setup/ (mod.rs the sequence over a `SetupHost`,
ask.rs the terminal and the answers file, answers.rs, disks.rs, offers.rs,
install.rs, schedule.rs, live.rs the machine's), backup/src/status.rs;
`bko-backup setup [--answers FILE] [--new-id]`, `status [--json]`;
whole-setup test tests/setup_whole.rs with rustic-bko .10 and bko-holt, no
root).*  Where this section left it open:
- Order: refusals, the bundle found and checked (and `/usr/local/lib`,
  `/usr/local/sbin`, `/usr/local/bin` and the folders above them closed to
  other users, and no plain file where the link goes; a
  package's bundle only checked where it is, and two bundles refused
  first of all: DI1),
  then the target (step 4) before the disks (step 3), so the target's
  file system is never offered to be left out and a disk holding it
  can't be recorded (a target on a disk the system needs is refused,
  exit 3).  Each offer shows where the file system is mounted; one whose
  own files runs would otherwise back up (mounted from an internal disk,
  or named in fstab without `nofail`) is said to be then in no backup
  and taken only when confirmed (an answers file's
  `target.holds_data_ok`).  The dry run's checks (`tree::plan`, the other
  disks) run on the layout as runs will dump it (`--only-disk` per
  recorded disk), and its capture table is shown; only then is the
  target touched.  An existing repository is opened and judged right
  after its password; every other question (keyboard, hint, recovery key
  yes or no, excludes) is answered, and the recovery words shown and
  typed back (or their file written), before a new repository is made;
  the machine's folder on a store is made with it.  The bundle is
  written and checked beside the installed one once the dry run's checks
  pass (setup runs that copy's rustic-bko), put in place only after the
  repository is judged and made (a setup that stops before removes it,
  the earlier bundle untouched), and the state
  written last, as one change (every file staged, then renamed in turn,
  config.json last; one that fails puts the earlier files back, and says
  so; one that can't be put back stays as `NAME.old`, is named with what to
  do, and the next setup puts it back before it changes anything; an
  earlier password or REST URL zeroed once replaced).  A setup that stops
  before a new repository is made leaves none, nor a words file (one it
  wrote is zeroed and removed); one that stops after says so and leaves
  `setup-made` (`{"install_id", "repository_id", "recovery_key",
  "made"}`) in `/var/lib/backotter`, so setup again takes that repository,
  empty, as this machine's without asking, under its install ID.  A setup
  that added a recovery key to a repository that was there already leaves it
  too, with `made` false: setup again then knows of the key, and nothing
  more.  A write of it that fails after the key was added is said.  Setup
  says that only the password opens a repository only of one it just made:
  of another, an earlier setup may have added a key that it doesn't know of.
- Signals: SIGINT, SIGTERM or SIGHUP at a prompt ends setup at once
  (the terminal's echo put back; nothing is written while a prompt
  waits).  Between prompts it stops setup before the next step that
  writes (exit 1, `interrupted`), stops rustic-bko as in a run, and no
  first run starts after it.
- Refusals before anything is written: not root; a container and the
  rest of "Refused in v1" (`special::check`); what the dump refuses; a
  token-only LUKS volume on a recorded disk (exit 3, decision 11, judged
  on the layout runs will dump: one on a disk left out isn't backed up);
  no systemd and no cron
  daemon that reads `/etc/cron.d` running (exit 3: busybox's crond reads
  only its crontabs).
- Disks: recorded by serial, the first that no other disk has too, as
  `--only-disk` reads them (the device's own, then udev's, by which udev
  257 tells an NVMe drive's namespaces apart); one with none of its own
  (two cheap disks alike; an answers file whose `record` gives the serial
  of two disks is refused, exit 2) by its kernel name, said
  (names can change between boots).  Removable and USB disks are said,
  never offered.  A ZFS pool is left out by its GUID (`left_out`'s
  `dataset` form, its name, with a `guid`: another pool may have its name
  later); a file system without a UUID can't be left out (record
  its disk), nor one that is also on a disk the system needs (a pool, LV
  or md array across both).  The devices of a mounted btrfs or bcachefs
  are sysfs's (its mount names one).  An answers file must answer every
  such disk, and each of its entries must name something setup asks about
  (exit 2 otherwise).
- What is on a recorded disk and in no backup (`tree::uncovered`: the
  coverage check's refusals that have a way out) is left out by a name
  that lasts: a file system's or container's UUID; its partition's
  PARTUUID (`left_out`'s `partuuid` form, with the type and UUID it holds
  in `holds`) when it has none, or when a
  device that stays has the same one (a copy; an md member its array no
  longer uses, whose UUID is the array's); a dataset's name; a pool's GUID
  and name.  An
  answers file's `disks.leave_out` takes the same names.  An entry covers
  only what setup saw, so a run is refused, naming setup, when a partition
  left out by PARTUUID holds something else (it was formatted since; an
  MBR's PARTUUIDs are numbers, which move when a partition is deleted) or
  is in fstab at another place, and when the system has come to have
  something left out at one of its own mount points.  What is open on
  a left-out container is left out with it (LVM volumes, a pool), so a LUKS
  volume left out closed doesn't stop a run made while it is open; not once
  something that stays reaches over it too.  Not offered, the refusal
  saying why: what fstab or the mount table has at one of the system's own
  mount points (dump's `system_mount`: a `noauto` /boot), the partition
  the machine started from (`LoaderDevicePartUUID`, the current boot
  entry), an ESP when the backup has no other, the extended boot partition
  of a systemd-boot when the backup has no /boot, a dataset with one under
  it in the backup, a file system at a path that isn't UTF-8 when the backup
  has it at another path too, and what has no UUID or PARTUUID of its own.
  A run says each left-out one it sees: "a restore
  brings it back empty".  load's plan says so too, and asks before it
  erases anything on a target that isn't blank, whatever is on it: a yes is
  `--accept-empty /dev/TARGET` (load/left_out.rs, holt-json.md's
  `only_copy`).  A
  pool that wasn't imported and wasn't left out, only forgotten, needs
  `--accept-empty` on any disk (`zfs_not_imported`); bko-rescue asks.
  Neither setup nor load takes such a pool as left out while a device of it
  has something else on it, in use or not (load's `commands::label_taken`:
  mkswap and `mkfs.xfs -K` leave an old pool's labels): that would go with
  it.  The refusal says what is there, and not to import the pool.  Labels
  of a pool with an imported one's name, of an imported pool on a device it
  no longer has, and of a spare or cache device are refused there too.
- A partition with nothing bko-holt recognises on it (`content` null in the
  dump: BitLocker, ReiserFS, APFS, HFS+; QA 10) is one of those, by its
  PARTUUID, as the backup would say nothing of it and a restore would make
  it empty.  Not one that something is open on, nor one of a type with
  nothing to back up (`parttable::NOTHING_TO_BACK_UP`: BIOS boot, PReP,
  Microsoft reserved, the small one ZFS puts last on a whole disk, swap, an
  MBR's extended ones).  load's plan notes that it comes back empty.  A
  volume with nothing recognised on it (an
  LV, an md array, what is in an open LUKS container, a ZFS volume: a
  virtual machine's disk, as a rule, whose partitions nothing shows) and a
  disk with no partition table, or with an MBR and no partition in it
  (BitLocker's boot sector ends as an MBR does; load refuses such a table,
  `never`), have no name to be left out by: every result says them, and
  none is refused.  The layout kept lists them with what setup left out.
  Nor is a partition whose first 4 MiB are all zeros (`tree/blank.rs`): it
  holds nothing, setup doesn't ask about it, and both say so.  Every format keeps
  its header, superblock or label there, but for some md arrays, GELI and
  two of a pool's four labels, which bko-holt looks for at the end.
- What load would refuse (`tree/restorable.rs`, QA 9): load's own plan of
  the layout, each disk its own target, so setup knows of everything load
  can't make (firmware RAID, bcache, an XFS realtime section, a file system
  bigger than its device, an inactive RAID or cached LV, half an array).
  Not counted: a key the restore asks for, and a pool that isn't imported
  (the coverage check's).  An LV the
  dump couldn't activate (`lv_unread`) is only said, as a restore takes it
  with `--accept-empty` and setup can't leave it out.  What the system
  doesn't need of that can be left out, mounted or not, and the plan is
  then of a layout without it (QA 22): a device with something load can't
  make on it (GELI, bcache, that XFS) or that bko-holt doesn't recognise,
  by the names above; a closed volume group with such an LV or a disk
  missing, by its physical volumes; firmware RAID with its disks, once all
  there is on it is left out.  A recorded disk in a multipath or dmraid
  mapping, with nothing on it in the backup, stops setup too: load would
  stop at its table, which has no partitions in the dump.  The way on is not
  to record it.
  Only said when a mounted file system is on a removable or USB
  disk as well as on a recorded one: such a disk can't be recorded.
  Setup's dump keeps no LUKS2 headers, so a volume whose kept header load
  refuses (dm-integrity, OPAL) is said by the runs only.
- The install ID: the earlier setup's; `--new-id` a new one; that of
  `setup-made`'s repository; a first setup a new UUID, or `root-<uuid>`
  (the root file system's UUID, as bko-stick-backup names it) when the
  chosen local store already has that folder.  Root file system UUIDs
  repeat on machines cloned from one image, so a `root-<uuid>` folder
  whose newest snapshot's system.json names another DMI system UUID than
  this machine's is refused (exit 3, `another_machine`, "`setup
  --new-id`"); one with no snapshot is adopted only when confirmed, as
  every empty repository.  A plugged-in stick's `root-<uuid>` isn't looked
  for (open question 18; not built in BB10 either, said).
- Adoption (step 5): the repository there is probed with a password no
  one types (wrong password: there; no config: none).  An existing one
  is opened with the password typed (three tries; an answers file's
  one), then its newest snapshot's system.json is read as Run step 1
  reads it: this install ID adopts; no snapshot adopts only when the
  person (`adopt_empty`) says it is this machine's, or `setup-made` names
  it (else exit 3, `not_adopted`); another install ID, or a newest
  snapshot with no readable system.json (one whose tree is no longer in
  the index counts as such when nothing newer is readable, never as "no
  snapshot"), is exit 3 (`another_machine`), as every run.
- The keyboard (step 6): offered from the dump's `canonical`, its xkb,
  boot prompt and desktop layouts (XKB names, deduplicated), or "over
  SSH", or typed (`de`, `de(nodeadkeys)`).  A console map reaches setup
  only as the dump's `canonical` (bko-holt's `keyboard::to_xkb` is
  crate-private; nothing more was needed).
- The hint (step 7) is one line of at most `HINT_MAX` bytes, refused
  when it holds the password or is most of it.
- Keys (step 8): `config.json` gains `recovery_key` (true once a key was
  added and opened the repository), which README.txt says.  Setup again
  on the same repository keeps it true when no new key is made; at a
  terminal another one is then offered with the default no (setup can't
  take an earlier key away: `key remove` isn't driven).  With an answers
  file, `recovery_words_file` (a new 0600 file, in a folder that is
  there, neither under `/run/bko-backup` nor on the target's file
  system, on a btrfs in any of its subvolumes) gets the words and the
  type-back is skipped; at a terminal, the words go off the screen
  (scroll-back too) before two are typed back, three tries, and the words
  typed back go off it after.
- Hooks (step 10): built in BB9 (see "Hooks", Built (BB9)).
- Step 11: the service runs
  `/usr/bin/env /usr/local/lib/backotter/bko-backup run`
  (a package's: `/usr/bin/env /usr/libexec/backotter/bko-backup run`),
  the file `bundle::verify` checks, never the `/usr/local/sbin` link
  (that is for people to type) (`Type=oneshot`, `Nice=10`, idle I/O,
  exit 4 counted a success: the timer tries again; `KillMode=mixed`,
  `TimeoutStopSec` from the hooks, since BB9's review: see "Hooks"), the
  timer daily,
  `Persistent=true`, spread over an hour; it must be active and listed
  after `enable --now`.  Env is there because SELinux would otherwise keep
  a run from `/usr/local/lib` in systemd's own domain and refuse it the
  disks (distribution.md, "Built (DI1)"); `SyslogIdentifier=bko-backup`
  keeps that name on the journal's lines.  Without systemd,
  `/etc/cron.d/bko-backup` at a
  random minute and hour, the job's output to `logger -t bko-backup`
  where there is one; dcron (told by its program: "dillon's cron daemon",
  `cron.update`) reads that folder's lines without a user field and
  without variable lines, so its line has neither (on Void, dcron
  started a backup from it, 2026-12-29; after a restart, see
  distribution.md, "Built (DI4)").  "Live" for cron is only that the daemon still
  runs; a job isn't run to prove it.  An earlier setup's cron file goes
  when the timer takes over.  The first run, when asked for, starts
  after setup's lock is released.
- The bundle (step 2, open question 2): from the running bko-backup's
  folder (or the answers' `bundle`), its SHA256SUMS there or one folder
  up (`linux-<arch>/NAME` lines; other architectures' passed over).
  Every file is checked against the sums, and the running program must
  be the bundle's bko-backup, before anything is copied; then
  `/usr/local/lib/backotter/` (the new bundle written whole into
  `.backotter.new` beside it, synced and checked as a run checks it,
  then exchanged with the old one in one step, `renameat2
  RENAME_EXCHANGE`, or moved in where the file system can't; SHA256SUMS
  flat) and the link `/usr/local/sbin/bko-backup`.  A file there that
  isn't a link is refused.  An identical bundle is left as it is.  Run
  from `/usr/libexec/backotter/`, setup copies and links nothing (DI1).
- `status`: no lock, nothing written (the repository opened as a dry
  run opens it); the last 5 runs' result.json, what holds the run lock
  now, the newest checked
  snapshot (its system.json's `sequence`, and the files it lacks:
  `partial`, its `partial:N` tag's N, else 0) and the newest one with no
  such tag (`newest_complete`; the text has it only when the newest
  lacks files), the `bko-unchecked` ones,
  `bko-damaged` tags, the damage mark, each stick against that sequence
  (`sticks.json`, written since BB10), the timer's next elapse or the cron file's time.  A
  repository it can't open is said with its code; exit 0 whenever it
  could tell, 2 when not set up.  `status --json` is `bko-backup-status`.
  The lock's holder is read from `/proc/locks`; the lock is never tried,
  so a run that starts just then doesn't find it taken.  The run whose
  `run.log` the holder has open is "running now" (code `running`); any
  other without a result.json was stopped before its end or couldn't write
  its result (`no_result`).  A result.json that is there and can't be read
  is `result_unread`; where the runs' folders can't be, `runs` is empty and
  `runs_error` says why (else null).  A `check`,
  `prune`, `setup`, `stick` or dry run that holds it is named (`running`
  in the JSON: its `command`, and its `run`, null when it makes none).
  A local target's repository is shown as `backotter/machines/ID/repo
  on the backup drive (file system UUID U)`, never by the path of the
  run's own mount (`/run/bko-backup/...`, gone once status ends).
- BB6's review point: the read-back compares each LUKS2 header with the
  copy read right after the dump, held in memory (zeroed after), never
  the file read again.
- QEMU proof (2026-12-21, chopin; debian12 and ubuntu26-luks, throwaway
  overlays, a blank second disk formatted as the target; the release
  static bko-backup, holt-bin's bko-holt in the bundle, rustic-bko .10):
  `setup --answers FILE`, the timer enabled, active and listed, `status`,
  `run`, setup again (every state, bundle and unit file the same, the
  bundle's inodes too, the repository's keys), a run by `systemctl start
  bko-backup.service`, `status`; the recovery words open the repository
  through `bko-holt recovery-words`; F11 over both setups and runs (the
  passwords, the passphrase, the words, the password they give: none in
  any process's cmdline or environ, the logs or the journal); the service
  run's snapshot restored by `bko-holt load` and judged (0 unexpected;
  ubuntu26-luks with a bko-holt built from this branch: holt-bin's of
  2026-12-17 restores the VG one seqno above the source's, which
  judge.py compares since 2026-12-19).  Faults: another install ID (the
  machine's folder, and a first setup's `root-<uuid>`) and a token-only
  LUKS2 volume make setup exit 3, writing nothing; a kept header swapped
  between the dump and rustic-bko's read fails the run
  (`header_mismatch`, the snapshot left `bko-unchecked`).  Not run on
  QEMU: cron, a REST target, the terminal's questions, excludes.

*Built (BB7b, rescue/src/app/keyboard.rs `password`).*  The keyboard
offer before the first password, the line under it and the Keyboard
screen's "the machine's own" rows take `keyboard.at_setup` first (its
XKB names), then `canonical`; `"ssh"` or null names none, so
`canonical` is used.  The start-up prompt's offers keep `canonical`.

## Run sequence

All of it under `flock /run/backotter/bko-backup.lock`; a second run exits
4.  Logs go to `/var/log/backotter/<UTC stamp>/` (the newest 30 kept) and,
on a local store, to `logs/<UTC stamp>/` beside the repository.

0. **Namespace** (decision 6): the private mount namespace and the tmpfs
   at `/run/bko-backup`.  Signal handlers set (SIGTERM, SIGINT, SIGHUP run
   the exit path: hooks' `post`, unmount, snapshots removed).
1. **Preflight.**  Config and state readable; the bundle's SHA256SUMS
   match; `post` hooks left pending by a killed run (`/run/backotter/
   hooks-pending`) run first; leftovers of a killed run (snapshots named
   `bko-backup-*`, ZFS `@bko-backup-*`, LVs tagged `bko-backup`) removed
   and logged; the target present and mounted under `/run/bko-backup/
   target` when it isn't mounted (else exit 4, quietly: a drive not
   plugged in is normal); the repository opens with the password and its
   `config` id is the recorded `repository_id`; it isn't marked damaged
   (else exit 6, before any of its data is read); its newest snapshot's
   system.json names this install ID (else exit 3, "another machine's
   repository"; open question 11 for a restored copy).
   Busy checks (exit 4): a package
   manager holds its lock (dpkg, rpm, pacman, apk, xbps, zypper, emerge),
   an updater from bs1-common's `UPDATERS` list is active.  They come
   after the repository is opened; but when the bundle's check fails, they
   are asked at once: a package manager at work may be upgrading the bundle
   itself, so the run is put off (exit 4), not failed (DI1).
2. **Hold awake** for the whole run (logind inhibitor: sleep, idle, lid),
   as bs1-common's `hold_awake`.
3. **Dump** in-process through `bko_holt::dump_layout` (BB0: the whole of
   `bko-holt dump`'s pipeline, the keyboard flag on `Sys`, `dump_with`,
   the recovery-key scrub and the `LAYOUT_MAX` check) with `--only-disk`
   per recorded disk, `--keep-luks-header all`, `--luks-header-dir D` (D
   new, 0700, under `/run/bko-backup`), `--keyboard-desktop`.  What sits on
   the other disks alone (an md array and its partitions, an opened LUKS
   container, a pool)
   isn't in the dump either: load would refuse the layout, as nothing in it
   makes what such a thing sits on.  An exported pool on a recorded disk is
   in it, though one of its name is imported on another (told by the GUID).
   Refused
   (exit 3): a recorded disk missing; the target's disk in the layout; a
   token-only LUKS volume (decision 11).
4. **Coverage** (ported from bs1-common, widened), each failure exit 3
   naming it:
   - every real file system on the recorded disks, through any stack, is
     in the tree (`check_coverage`) or left out by setup, and every
     partition with nothing recognised on it left out (above); a source
     with no `from` and no hint is refused (`unhinted_check`); expired automounts
     (`/boot`, `/efi`, `/boot/efi`) are walked into first; Solus's ESP is
     mounted by `clr-boot-manager mount-boot` first.  A ZFS dataset
     mounted twice goes in once;
   - every ZFS filesystem dataset of the layout's pools with `canmount`
     not `off` and a mountpoint is in the tree, is a hint source, or is
     read from its snapshot (its key loaded, or unencrypted, but not
     mounted: `canmount=noauto`, a `pam_zfs_key` home while its user is
     out); one whose key isn't loaded is refused unless setup left it
     out.  Said, not refused: one nothing mounts that is `mountpoint=legacy`,
     or that has files but no mount point (none, or `canmount=off`), and a
     volume with no device (`volmode=none`, its key not loaded).  One that is
     mounted but not in the tree (another mount hides it) is refused, unless
     setup left it out, or it has neither files nor a mount point of its own;
   - every ZFS pool with labels on a recorded disk is imported (told by its
     GUID), or left out by setup: one that isn't has no datasets in the
     dump, a destroyed one too.  Said (by the dump): an old one with the
     name of a pool that is imported, which load asks about.  An imported
     one stays in when an old md superblock on its devices is left out;
   - every file system mounted or in fstab (not `nofail`) on an internal
     disk that is neither recorded nor its file system `left_out` is
     refused (a disk added after setup: setup again).  Left-out ones are
     said in every result.  One of whose internal disks some are recorded
     and some aren't (a pool, btrfs or md array grown onto a new disk) is
     refused, left out or not; a removable or USB disk of one whose others
     are recorded is said: a restore can't make it without that disk.  A
     file system on a ZFS volume is on the disks of the volume's pool, and
     left out with a pool that setup left out; one on no disk of the machine
     (a network block device, nbd) is said to be in no backup (QA 43); one in
     a file (a loop device) or in memory isn't said.
   Setup asked about all of that when config.json has `asked_all`.  One
   without it is an earlier bko-backup's, whose setup didn't: a run stops at
   it in step 1, before anything is backed up or changed (exit 3,
   `old_setup`, "run `bko-backup setup` again").  `status` and setup take
   it.  A bko-backup from before `asked_all` refuses a config.json that has
   it (exit 2): after going back to one, run its setup again.
   Said in every result, and in setup, but refusing no run, as the files
   are worth saving all the same: the dump's `warnings`, and what load
   would refuse in the layout (above; setup stops on it), as "a restore
   would be refused: ...".
5. **Hooks' `pre`**, in order, each recorded in `hooks-pending` before it
   starts.  A failure fails the run (exit 1, nothing saved) unless that
   hook says `on_fail: warn`; the `post` of every `pre` that ran still
   runs.
6. **Snapshots** (see "Consistency model").  Right before: the boot file
   systems' "before" listings, then the package-manager locks checked
   again (held: exit 4, after the `post` hooks).  The snapshots, each
   named `bko-backup-<stamp>`, every group's before any view is mounted.
   Right after: the locks checked again (held: the snapshots are removed,
   exit 4); then the snapshots' views.  Then a second dump,
   compared with the first on what load builds from (tables, md, LUKS,
   LVs, subvolumes, datasets, file systems, boot entries; not sizes in
   use or times), the tool's own snapshots left out: a difference means
   the layout changed between the dump and the snapshots, and the run
   fails before backing up (exit 1).
7. **Hooks' `post`**, in reverse order: here when every file system was
   captured `snapshot` or `quiescent`; otherwise after step 9, so a lock
   is held while live file systems are read.  A failure is reported; the
   run goes on.  Each removed from `hooks-pending` once it ran.
8. **The tree**: each source bound read-only, non-recursively, parents
   first, at `T/PATH` (T = `/run/bko-backup/tree`), from its snapshot's
   mount or its live mount point; sources with a hint mounted read-only
   by it.  No symbolic link on any `T/PATH`'s way.  system.json built in
   RAM (see "system.json"), `snapshot_root` taken from the live `/`
   before step 6 (see btrfs, below).
9. **Backup**: `rustic-bko -P EMPTY --password-file PW --no-progress
   backup --set-atime yes --group-by host,label --host H --as-path /
   --tag bko-unchecked --tag bko-backup [--tag excluded:P]... [--glob ...] --add-file
   /.bko-holt/system.json=FILE [--add-file
   /.bko-holt/luks-headers/F=D/F]... T`, with `RUSTIC_STRICT_EXIT=true`
   and the repository in `RUSTIC_REPOSITORY` (never `-r` on argv, so a
   REST login stays off it).  Excludes are written with T before them
   (stick-config.md sub-step 7), and `/.bko-backup-snap` always excluded
   (btrfs, below).  Never `--one-file-system`.  The B6 rule for an
   existing `/.bko-holt` (kept less the tool's paths when the layout has
   raw volumes, else excluded whole) as bko-stick-backup.  rustic-bko
   exiting 3 means saved, less unreadable files: listed, the run partial.
   No room left on the target (rustic-bko says ENOSPC, EDQUOT or a
   server's 507; or the drive has under 256 MiB free): the run fails
   (exit 1) saying so in one line, with `bko-backup prune` as the way out
   (every later run would fail the same way).
10. **Release**: unmount the tree, remove every snapshot; check LVM
    snapshots didn't overflow before removing them (overflowed: the run
    fails).  The boot file systems' "after" listings: any change since
    step 6's "before" fails the run (the window: from the root's snapshot
    to the end of the boot file system's read).  For live-read btrfs, ZFS
    or LVM, a third dump compared as in step 6 (a subvolume or LV made
    during the read means files read into the wrong place; a dump that
    fails counts as a change).  A live-read
    root whose package database moved fails the run.  All that was found
    is said and tagged (open question 14); a signal stops the run only
    after that, within 60 s.
11. **Read-back**, every step against the new snapshot ID, every bko-holt
    call with `--archiver` naming the checked rustic-bko: `rustic-bko
    check ID --read-data --read-data-new --read-data-parent C
    --read-data-subset N/7`, C the group's newest checked snapshot and N
    the share of the old packs whose turn it is: the state's
    `read-share`, moved on by each run whose read-back passed, so seven
    good runs read every pack whichever days they fall on; none recorded
    for this repository, or one that can't be read (said): the ISO
    weekday (no checked snapshot: `check ID --read-data`; open
    question 4).  On a local repository what is read back is the drive's,
    never the memory it was just written through: before it lists the
    snapshots, and before every check that reads packs (step 14's too,
    `check`'s and `check --repair`'s), the drive is synced (`syncfs`) and
    each file under `repo/` dropped from memory
    (`posix_fadvise(DONTNEED)`).  A drive that can't be synced fails the
    check.  The first list of the snapshots since the save is this step's:
    if it fails, or a signal stops it (`interrupted`), step 10 has tagged
    and said what it found, and the message names the saved snapshot.
    A read step 14 left owed comes first.  It is owed while
    a snapshot carries `bko-read-owed` (step 14), whatever state says;
    with none carrying it, state's `read-all` and `read-packs` are stale
    and removed.  Owed, and state's `read-packs` parses and names only
    packs `list packs` has: the driver's `check_packs` of that file and
    the tagged snapshot (its trees; exactly the packs the prune wrote
    read in full), then the snapshot's own check.  Owed otherwise
    (`read-all`, no `read-packs`, one that doesn't parse or names a pack
    the list no longer has, or a `check_packs` that found a named pack
    the index hasn't, `PackTrouble::NotIndexed`): the whole read, in
    this run, instead of the snapshot's own check (it reads the
    snapshot's packs too): `check --read-data` naming every snapshot not
    tagged `bko-damaged` (open question 19), never none, which would
    check a damaged one's trees too and fail on its missing blobs for as
    long as it is kept (step 14 forgets this tool's own still missing
    blobs at a due prune once a checked one is made after it; one whole
    again, and another tool's, stays).  The owed read's pass
    removes `bko-read-owed`,
    then `read-all` and `read-packs`.  The tag goes only when every read
    of the run passed.  `dump
    ID:/.bko-holt/system.json` compared byte for byte with FILE, the same
    for each header; `bko-holt snapshot-layout OUT --repo REPO
    --password-file PW --snapshot ID --install-id ID --json`; `bko-holt
    luks-headers OUT DIR ... --snapshot ID`.  With a REST login the
    repository goes to bko-holt by `--repo-file` (BB12), a 0600 copy of
    `rest-url` in the run's work directory, never in its argv.  D, DIR and FILE are then zeroed and removed.
12. **Result.**  Pass: `tag --add partial:N` if partial, then `tag --remove
    bko-unchecked` (each tag change gives a new ID; the tool finds it again,
    the snapshot that wasn't there before with the same first ID, and
    logs both IDs); `layouts-since` set
    if it had none (and none that an earlier backup may say was left
    unread: "system.json").  A local drive is synced (`syncfs`) before the tags
    and after them, after step 14, and before the result is written: one
    that can't be has dropped out, and the run fails (exit 1), its result
    `checked: true` only when the sync after the tags had passed.
    Fail: the snapshot stays `bko-unchecked`, both IDs
    said, exit 1.
    A tag change saves the snapshot anew, then deletes the old one, so
    one that a power cut stops leaves both: one first ID, one tree, and
    tags that differ only by those this tool changes.  They are one
    backup.  The copy with the later tags stands (the `bko-damaged` one,
    else the checked one, else the one tagged `bko-read-owed`, else the
    one with more tags); the other takes no slot, is read and counted
    nowhere, and the next run's step 14, or `bko-backup prune`, forgets
    it, whatever its tags.
13. **Damaged repository.**  When the check names a pack that fails its
    read (not only a mismatch in the tool's own files), the repository is
    marked damaged in state, the run exits 6 ("repository damaged", said
    apart from "run failed" in `status` and the motd line), and later runs
    refuse until `bko-backup check --repair` (open question 19): every
    later backup would otherwise reuse the bad pack's blobs through the
    index, and every read-back after it fail.
    On a local repository every check that reads packs is judged first
    (`Rustic::check`, rustic/local.rs).  Nothing counts as damaged unless
    the drive answers, before and after: a small file written beside
    `repo/`, synced and read back from the drive, then `repo/config` read
    from it.  So a drive that was unplugged, went read-only or stopped
    answering fails the run (exit 1), marks nothing and has no pack moved.
    A pack the check couldn't read or didn't find is read once more, by
    this tool, and its SHA-256 compared with its ID: whole, it is no
    finding; failing with the drive's or file system's own error (a bad
    sector), wrong or gone, it is damaged; refused for this system's
    reasons (no right to it, no memory), the check fails and marks
    nothing.  When the snapshot's trees can't be walked, rustic-bko names
    no pack, so the index's tree packs (all packs, for a whole read) are
    first read by name.  A REST server's packs aren't judged: `error
    reading pack` alone is a failed check there.  Tests:
    tests/check_whole.rs over a drive that fails as told, and as root
    tests/drive_root.rs over a device-mapper one that really does.
14. **Forget** (open question 5): the keep policy applied by the tool to
    the checked snapshots alone, never to unchecked ones, and never
    forgetting one tagged `bko-read-owed`; where a `partial:N` snapshot
    has a daily, weekly or monthly slot, the newest complete one of that
    day, week or month is kept beside it (open question 5, decided
    2026-12-22); then `prune` per the policy
    (just before it, a `bko-damaged` snapshot of this tool's, of the
    run's group, forgotten when a checked snapshot made after it exists,
    the run's own, and a check without `--read-data` still finds blobs or
    trees of it missing, so that they don't make the prune refuse: open
    question 19, changed 2026-12-22), but never while a read is owed (a
    snapshot tagged `bko-read-owed`, or
    state's `read-all` or `read-packs` set), nor with no checked
    snapshot: a read still owed comes first, so that run skips the prune
    (said in the log) and a later run, its step 11 passed, prunes.  A
    prune can write packs (rustic repacks partly used and small packs,
    each daily backup's last pack among them) holding blobs that C and
    the next snapshot share, of which step 11's `--read-data-new` would
    read only N/7.  So the packs it wrote are read in full before
    anything relies on them, in this order, C the run's own snapshot (in
    `check --repair`, the group's newest checked one), each state change written as every state file is (a new
    file synced, renamed over the old, the directory synced):
    1. `list packs`: the before-list, kept in the run's private directory
       only (`list packs` fails on a line that isn't a pack ID, never
       giving a shorter list);
    2. `read-all` set in state; then `tag --add bko-read-owed` on C (its
       new ID found as step 12 finds it): the repository's own record
       that a read is owed, which an older state can't lose (below; the
       tag approved by the user 2026-12-16);
    3. `prune`;
    4. `list packs` again: the packs it has that the before-list hasn't
       (`parse::added_packs`) are the packs the prune wrote (another
       writer's too, if there were one: more read, never fewer);
    5. none: `bko-read-owed` removed from C, then `read-all` removed,
       nothing to read.  Else their whole IDs, one a line, written to
       state's `read-packs`, and only once that file is on disk is
       `read-all` removed;
    6. the driver's `check_packs` of `read-packs` and C (`rustic-bko check
       --read-data --read-data-packs-from=FILE C`, open question 4:
       exactly those packs read in full, C's trees checked; never every
       snapshot's trees, since a kept `bko-damaged` snapshot's missing
       blobs would fail every such read); its pass removes `bko-read-owed`
       from C, then `read-packs`.  A failing pack (`Findings::damaged`):
       step 13.  A named pack the index hasn't (`Findings::not_indexed`:
       another writer's, not yet indexed): not damage, but its read
       didn't happen, so step 11's whole read, in this run.  A check that
       couldn't run, or failed otherwise: the run fails, and the tag and
       `read-packs` stay for the next run's step 11.

    Interrupted or failed anywhere: before 2 nothing has changed; a
    `read-all` or tag left by 2 alone costs one whole read.  From 3
    until `read-packs` is on disk, `read-all` and the tag are set, so the
    next run's step 11 reads the whole repository: the before-list went
    with the run (and a state file holding one would do no better), and
    without it no later list can tell the prune's packs from the others;
    nor is it rebuilt from the index, since a stopped prune can leave
    packs written but never indexed, which a read of named packs can't
    read.  From 5 on, `read-packs` holds them until a read of them
    passes, the next run's step 11 first.

    A restore brings `/var/lib/backotter` back as its snapshot saved it,
    at step 9, before that run's step 14: so it can lack a read that
    run's prune or a later one still owes, or name one done since.  The
    tag, in the repository, settles both: a prune runs only under it and
    it goes only once the prune's read passed.  Tagged, and the state
    has no usable `read-packs`: the whole read (step 11).  Untagged: the
    state's `read-all` and `read-packs` are stale and removed.  A
    `read-packs` that doesn't parse, or names a pack `list packs` no
    longer has or the index no longer holds (`NotIndexed`: one a later
    prune marked for deletion), counts as `read-all`, never as that pack
    missing: the whole read still finds any blob the index places in a
    pack that is gone.

    `check --repair` (open question 19) reads the whole repository
    first.  Once that read is done (every pack left read, the failing
    ones then taken out of the index), it stands for any read owed:
    `bko-read-owed` is removed from every snapshot carrying it, then
    `read-all` and `read-packs`, all before item 1.  Its `repair index`
    writes index files only, no pack, so nothing more is read after it;
    it is wrapped in 1-6 all the same (`list packs` before and after
    it), and what 1-6 record is left as they leave it, so a pack a
    repair ever wrote would be read as a prune's is, and never the whole
    repository again.
15. **Store files** on a local store: backups.txt rewritten from the
    repository, README.txt.
16. **Stick**, only after a pass (see "Stick update").

*Built (BB6, backup/src/run/ (mod.rs the sequence over a `Host`,
live.rs the machine's, decide.rs the decisions, owed.rs steps 11, 13
and 14's state, check.rs `check` and `check --repair`, busy.rs,
bundle.rs, report.rs the result); `bko-backup run [--dry-run] [--json]
[--no-stick]`, `check [--full] [--repair]`; whole-run test
tests/run_whole.rs with rustic-bko .10 and bko-holt, no root).*  Where
this spec left it open, and what later steps fill in:
- Not built, said or refused, never silent: hooks (5, 7: built since,
  see "Hooks", BB9); snapshots and the
  layout comparisons (6, 10: BB8): every file system is read live, said
  in every result and in system.json's capture table (`live`, a hint's
  or an unmounted dataset `quiescent`; built since for btrfs, see
  "Consistency model", BB8 part 1); forget and prune (14): built in
  BB11 (below); the stick (16): built in BB10 ("Stick
  update"); a REST login: built in BB12 ("Secrets");
  open question 14's inconsistent tag: BB8.  Setup (BB7) records
  whether recovery words exist: README.txt says none until then.
- After `check --repair` takes a pack out, the next backup's parent
  has files whose blobs the index lacks: rustic_core warns ("missing
  blobs in index for unchanged file ...; re-reading file", "ignoring
  error when loading parent tree ...") and counts them as incomplete,
  so `RUSTIC_STRICT_EXIT` gives exit 3 though nothing is missing.  The
  driver counts those warnings apart (`parse::is_parent_warning`): a
  run is partial only when another warning, an `error_count`, or an
  exit 3 with no parent warning says so.  No fork change.
- A REST server that answers "no config" may mean no repository, a
  refused login or a server error (rustic-bko can't tell them: a 401
  comes back as "No repository config file found"): exit
  1, the message naming all three; setup with a login says so beside
  its question whether to make a new repository.  An unreachable target exits 4.
- `check --repair` on a REST target with a failing pack refuses
  (exit 1): taking a pack out needs a rustic-bko command that drops
  named packs from the index and the server (a fork change, the
  user's call).  On a local store the pack's file moves to the
  machine's `damaged-packs/ID` (kept), then `repair index`, inside
  step 14's items 1-6.  A whole read whose only errors are blobs the
  index lacks (a repair stopped after its move) continues to item 5.
  When the index lacks a tree, rustic-bko's check stops there and reads
  no pack: that snapshot is tagged first, and the read made again
  without it; once every backup is tagged `bko-damaged`, every pack
  the index names is read by its name instead, and missing trees are
  then no bar either, so such a repair can still be finished.  When no
  pack is damaged, the index lacks blobs or trees and the repository
  also has packs the index doesn't name (index files lost; those a prune
  marked for deletion are named), what is missing may be in them:
  `repair index` runs before any snapshot is tagged, and the whole
  repository is read again.  Packs it can't take in stop the repair
  before it tags a snapshot (exit 1, `packs_not_indexed`), the mark as it
  is.  Two things keep such a pack, as a backup cut short leaves one, from
  stopping the repair of a damaged pack for good: a repair that takes a
  damaged pack out goes on, and so does one whose mark names a pack that
  is gone from the repository (a repair stopped after its move).  A
  snapshot tagged `bko-damaged` before, with packs in no index, is reason
  enough for the `repair index`, and the whole repository is read again if
  it took any in.  The stop's text says the way out for packs that can't
  be mended: move their files out of the data folder, keep them, and
  repair again.
  With damaged packs and others that couldn't be read (Run step 13:
  neither whole nor damaged), nothing is taken out: the mark is written
  and stays, exit 1 with the unread packs' names.
- The damage mark is a state file `damaged` (its repository ID, packs,
  when, by what); one for another repository is ignored, by `status`
  too; one that can't be read stops the runs, and `status` counts it.
  `check` marks too, never untags.
- The target drive: found by `/dev/disk/by-uuid`, used where the
  system mounted it (read-write, at its root, with no other mount over
  that place or a folder above it), else mounted
  `nosuid,nodev,noexec` at `/run/bko-backup/target` in the run's
  namespace (a dry run: read-only, and no store file is written).
  The folder opened must have the drive's device number, but on btrfs,
  which has numbers of its own: nothing goes to another file system.
  Absent: exit 4.
  Two commands that each mount it in their own namespace: Linux refuses
  (EBUSY) a read-only mount beside a read-write one, and the other way
  round; btrfs allows both.  A dry run or `status` that is refused tries
  read-only once more, then mounts it as the run has it and makes that
  mount alone read-only, checked before anything is opened on it.  A run
  (or `check`, `prune`, `setup`) that is refused tries again for 30 s, as
  `status` is short, then is put off: exit 4, `target_busy`.  Root test
  tests/target_root.rs (loop devices of its own; skipped without root, so
  the kernel's real EBUSY is tested only by a run as root).
- Busy (exit 4): dpkg, rpm, xbps and apk locks held (fcntl or flock,
  through /proc/locks), pacman's lock file, zypper's pid, an `emerge`
  process, an active updater unit (bs1-common's list).
- Sleep: `systemd-inhibit` or `elogind-inhibit` blocks sleep, idle and
  the lid switch while the run lives; neither there, it is said.
- The read-back (11): the owed read first, then the run's own check
  (`--read-data-new` against the newest checked snapshot of this host,
  the next seventh of the rest; the whole data with no such
  snapshot), system.json and every kept header byte for byte, then
  `bko-holt snapshot-layout` and `luks-headers` as a restore runs them.
  Every LUKS2 volume of the layout saved must have its header kept (exit 1
  otherwise).
- Open question 11 reads older snapshots' system.json only when the
  newest one's DMI UUID differs from this machine's.
- The install-ID check (step 1) passes over, said, a `bko-unchecked`
  snapshot whose system.json isn't there or doesn't parse, for the next
  older one (BB6's QEMU proof: after F3, whose snapshot holds a system.json
  that isn't the one built, every later run was refused as another
  machine's).  A checked snapshot's is never passed over; when every
  snapshot read is such, the newest is judged (refused) as before.
- A system.json that can't be read at all (its pack lost or corrupt, as
  the newest one's when a drive is pulled) stops a run (exit 1, naming
  `check --repair`), but not `check` and `check --repair`, which go past
  it, said, to an older snapshot's, judged as ever.  With none readable
  a local repository is taken as this machine's by the folder it is in,
  which this install ID names, and its recorded ID; a REST one isn't
  (exit 1).
- The bundle's SHA256SUMS (`/usr/local/lib/backotter`, or a package's
  `/usr/libexec/backotter`) is checked by each command that starts its
  programs; a mismatch stops it (exit 1; a run is put off, exit 4, when a
  package manager is at work), except `status`, which says it, prints the
  rest and exits 0.  Its folder, that folder's parents
  and each file must be closed to other users' writes (a sticky folder
  root owns is allowed); no link is followed.
- Review of BB6: system.json (step 1, the hardware check) is read from
  the newest snapshot not tagged `bko-damaged` whose tree the index
  still has; when none of up to 64 can be read, the install-ID check
  passes (the `repository_id` check still holds).  `check --repair`
  tags a snapshot whose tree was lost `bko-unchecked` and
  `bko-damaged`; any other failed check keeps the damage mark (exit 1),
  as does a drive that can't be synced once the repair is done.
  The first run whose read-back passes and whose prune is due forgets
  this tool's damaged snapshots of its group still missing blobs, in
  step 14 before the prune (open question 19, changed 2026-12-22; BB11
  below); `check --repair`'s tagging is unchanged.
  A drive mounted under a folder others can write, or at a path that
  isn't UTF-8, is not used: the run mounts it itself.

*Built (BB11: backup/src/run/forget.rs the keep policy, the prune's
schedule and step 14; run/owed.rs items 1-6 with their stop points;
wired into run/mod.rs after step 12; tests/forget_whole.rs with
rustic-bko .10 and bko-holt, no root.)*  Where this spec left it open:
- Step 14 runs only after a pass (step 12; exit 0 or 5), never in a dry
  run; `bko-backup prune` (run/prune.rs, tests/prune_whole.rs) goes by
  the same selection.  The policy is computed as rustic_core's
  `KeepOptions::matches`
  computes `--keep-daily D --keep-weekly W --keep-monthly M`
  (`keep.daily`, `weekly`, `monthly`), its quirks included: newest
  first, a snapshot takes a slot of a kind when it lies in another
  period than the next newer one, or is the oldest of the list; days,
  ISO weeks (with the calendar year, as rustic compares them) and months
  in the offset the snapshot's time was written with.  Over the run's
  group (its host, no label) alone, this tool's snapshots (tagged
  `bko-backup`) alone; other groups, and another tool's snapshots, are
  neither kept nor forgotten.  Checked: neither `bko-unchecked` nor
  `bko-damaged`.  Never forgotten: an unchecked one (but open question
  14's inconsistent ones and 19's `bko-damaged` ones, below, and the copy
  a cut tag change left over, step 12), one tagged
  `bko-read-owed`, the group's newest checked one, the run's own, the
  newest checked one without `partial:N` (review, below), and the newest
  such one of each period a `partial:N` one has the slot of ("One complete
  per period", below).  `forget
  ID...`, 50 IDs a call, each said with its time.
- Open question 14 is built here: a `bko-unchecked` snapshot tagged
  `inconsistent:WHAT`, not `bko-damaged` nor `bko-read-owed`, older
  than the group's newest checked one, is forgotten once 7 days old,
  the newest 3 such kept (fixed numbers, not in config.json).  A
  read-back failure's snapshot (no `inconsistent:` tag) never is.
- "Weekly" is `keep.prune_days` (7) since the last prune, a new state
  file `pruned` (`{"repository_id", "at", "time"}`; another
  repository's counts as none), written once a prune was tried to its
  own end, passed or not (not one a signal stopped or kept from
  starting; `bko-backup prune`'s only when it passed), so one that
  keeps failing is tried once a week.  None
  recorded (a new machine, a new repository): the days are counted from
  that run, so the first prune is a week after setup.  A last prune in
  the future (a clock set back) makes one due.  A restored older
  `pruned` only makes the next prune come sooner.
- No prune, said: a snapshot carries `bko-read-owed`, state's `read-all`
  or `read-packs` is there (step 11 removed stale ones), or the group
  has no checked snapshot.
- Items 1-6 ask the run's `Host` at each point after a change
  (`owed::Point`: before-list made, `read-all` written, C tagged, the
  prune done, after-list made, `read-packs` written, `read-all` removed,
  the tag removed before the state's file): the machine's stops there
  when a signal came; the test's stops there as a power cut would.  A
  run stopped so exits 1 (`interrupted`), its snapshot checked; the next
  run's step 11 reads as step 14's text says (tests/forget_whole.rs,
  each point: nothing; stale `read-all` dropped; the whole read; the
  named packs read; stale `read-packs` dropped).  The run's ID in the
  result is found again after step 14's tag changes.
- A prune (or `check --repair`'s action) that fails may have written
  packs: items 4-6 run all the same, then its error.  In the run a
  failed forget or prune is said in the result (`said`) and the exit
  stays 0 or 5: the snapshot is checked, the repository as it was (what
  the prune wrote read), only room not won back.  A failed forget skips
  that run's prune.  Item 6's failures fail the run (exit 1, or 6 for a
  damaged pack) as the spec says.
- Found: rustic-bko's `prune` refuses any repository with a snapshot
  whose trees name a blob the index hasn't ("Blob ID ... is missing in
  index files", rustic_core prune.rs `check`, before anything is
  written).  A kept `bko-damaged` snapshot needs such blobs until a
  later backup writes the same ones again; one that held its run's own
  system.json (every run's own data pack does), or a lost root tree,
  never gets them back, so while it is kept no prune passes and the
  repository can't shrink (said in every week's result).  The proof's
  prune with a kept `bko-damaged` snapshot passes when its lost blobs
  came back (the same file backed up again).  The way out was the
  user's call: a rustic-bko option that prunes keeping what such
  snapshots still have (a fork change), or forgetting a `bko-damaged`
  snapshot once a newer one is checked (a change to open question 19).
  The user took the second (2026-12-22), built as below.
- Open question 19's forget (2026-12-22): step 14 forgets a
  `bko-damaged` snapshot of the run's group, this tool's (tagged
  `bko-backup`), not tagged `bko-read-owed`, when the run's own
  snapshot is among the group's checked ones, only on a run whose prune
  is due and not blocked, just before the prune (after the keep
  policy's forget and the prune's checks), and only when a check
  without `--read-data` of it still finds blobs or trees missing, so
  the prune then passes; never while the repository has packs that the
  index doesn't name (index files lost), as its blobs may be there: it is
  kept, said with why, and `check --repair` takes in those it can read
  (2026-12-31).  A pack that can't be read keeps it until the user moves
  that pack's file out of the data folder or forgets the snapshot; the
  prune refuses till then.  On any other run
  it is kept ("N bko-damaged
  snapshot(s) kept until the next due prune (WHY): ID (TIME); ..."):
  forgetting it there would win nothing, and the days until the prune
  leave the user time to read the repair's result and salvage from
  `damaged-packs/`.  One whose blobs and trees are all there again (a
  later backup wrote the same files' blobs) is whole: kept ("its blobs
  back"), the prune doesn't refuse for it.  It keeps its tags, so it
  stays out of the keep policy and the whole read: whether to clear
  them is the user's call.  "Newer" is "made after", not "stamped
  later": the run's own snapshot is made after every snapshot `check
  --repair` tagged (the tag was on it before the run began, and both
  hold the lock), whatever either's clock stamped; another checked
  snapshot's later time proves nothing (a clock set back or running fast
  at either run), so it doesn't count.  That rests on one repository
  per machine and the group being the host name with no label: the
  lock, `/run/backotter/bko-backup.lock`, is the machine's, not the
  repository's, and the store's layout gives each machine its own
  repository (a folder per install ID, "Targets and repository
  layout"); two machines writing one repository under one host name
  are outside this tool's layout.  The run's own snapshot and the newest
  checked one are never damaged (checked), and never forgotten.  When
  the run's own snapshot is `partial:N`, a damaged one stamped at or
  after the group's newest checked one without `partial:N` (or every
  one, with none such) is kept ("this run partial"): like `complete`,
  it may hold the newest full copy of files this run couldn't read; one
  stamped before that complete one may go (a clock wrong at either run
  only keeps more or fewer of these, never one with its blobs back).
  Each one forgotten is said before the forget ("forget: snapshot ID
  (TIME, bko-damaged, still missing N blob(s): ...)") and once gone
  ("forgot bko-damaged snapshot ID (TIME): still missing ...; this line
  and its forget line are its record"), both in run.log, and the result
  counts them apart.  A forget that fails or is stopped part-way lists
  the snapshots again (a read the stop flag doesn't stop) and writes
  the "forgot" line of each one gone; when even that list fails, the
  "forget:" line written before it is the record.  A damaged snapshot
  this tool doesn't forget (another tool's, bko-stick-backup's; one of
  another group, as after a host name change; one tagged
  `bko-read-owed`; one whole again; one kept beside a partial run; one
  whose check failed otherwise) is kept: said before each prune
  ("prune: N bko-damaged snapshot(s) kept: ID (TIME, why)"), the prune
  tried all the same (it refuses before writing anything), and when it
  fails for missing blobs the result names the kept ones still missing
  them, forgetting those the user's call.  A dry run lists each one a
  real run may forget ("would forget snapshot ID (TIME, bko-damaged) at
  the next due prune after a checked run, if a check then still finds
  its blobs missing and the index names every pack in the repository:
  ...") and each kept with why; it doesn't check
  them.  The whole read (step 11) and `check --full` still name every
  snapshot not `bko-damaged`; `check --repair`'s tagging is unchanged.
- Review of open question 19's forget (2026-12-22): its first build
  forgot every damaged candidate on the first checked run, whatever its
  blobs: one whose blobs a later backup wrote again (whole, restorable,
  and no bar to the prune) went too, with older versions and deleted
  files only it held, and on runs with no prune due, where forgetting
  gains nothing.  Now as above: only those still missing blobs, only
  just before a due prune, a partial run's guard, and the record kept
  after a forget stopped part-way.
- QEMU proof of open question 19's forget (2026-12-22, cinqcent; debian12,
  a throwaway overlay; static bko-backup 09265346 and a bko-holt built
  from this branch in the bundle, rustic-bko .10; a blank second disk as
  target; run dmg2 PASS, 59 checks).  Keep daily 3, weekly 2, monthly 2,
  `prune_days` 7, the guest's clock set forward before each run.  r1-r3
  on three days (a 128 MiB file of random bytes from r2 on).  Two data
  packs damaged on the target: r3's own (27 blobs, r3's system.json among
  them, so its blobs never come back) and one holding only the static
  file's blobs (r2's and r3's, written again by the next backup).  `check
  --full` exit 6, both packs in the mark; `check --repair` exit 0, both
  in `damaged-packs/`, exactly r2 and r3 tagged `bko-damaged`.  A dry run
  (no run's own, so no checked snapshot made after them) keeps both and
  names each ("would forget snapshot ID (TIME, bko-damaged) at the next
  due prune after a checked run, ..."), prune not due.  r4 (checked, no
  prune due) keeps both ("2 bko-damaged snapshot(s) kept until the next
  due prune (the prune isn't due)").  r5, the prune due: r3 forgotten
  just before it, still missing 20 blobs, one "forgot bko-damaged
  snapshot ID (TIME): ..." line in run.log with the "forget:" line
  before it; r2 kept, its blobs back ("none of them makes the prune
  refuse"); the prune passed, its pack read; `check --full` exit 0.  Then
  `prune_days` 1: a snapshot rustic-bko itself saved as another tool
  would (tag `bko-stick-backup`, no `bko-backup`, the same host, the
  machine's system.json at `/.bko-holt`), its one file's pack damaged,
  tagged by `check --repair`: r6 (checked, exit 0) keeps it ("another
  tool's (no bko-backup tag): never forgotten by this tool"), the prune
  refused ("Blob ID ... is missing in index files"), said ("no prune can
  pass while these bko-damaged snapshot(s) are kept ...; forgetting them
  is the user's call"); forgotten by hand, r7's prune passes.  A
  `bko-read-owed` tag planted on the oldest checked snapshot: r8's whole
  read names every snapshot but r2 (`bko-damaged`), its own included;
  `check --full` exit 0.  After every run its forget is held to the
  policy computed apart (the damaged one forgotten only at r5), and
  nothing is left mounted, locked or running.  r8's snapshot, the
  newest, restored by `bko-holt load` from its own layout: fsmeta 0
  differences but the boot stage's, boots, the dumps agree.  So a
  damaged snapshot whose blobs come back is kept (whole again), not
  forgotten; one with no checked snapshot made after it (the dry run) is
  kept.  The partial-run guard is unit-tested only (forget.rs).
- REST: the same commands; step 14's prune on a REST target is untested
  here (`bko-backup prune`'s isn't).
  `check --repair` on REST still refuses (a fork command).
- Review of BB11 (2026-12-22):
  - The run's own snapshot is never forgotten (`this run`), by its
    first ID: a clock set back (or a dead RTC) can stamp it before
    others, so that no slot and not "newest" would fall to it.  It is
    C, the snapshot tagged `bko-read-owed` around the prune (in a run;
    `check --repair`'s C stays the group's newest checked), and its ID
    is followed through each tag change (`owed::Tracked`); the result
    names it so after a stop too (a tag change that failed part-way:
    listed again with `snapshots_after_stop`, a read the stop flag
    doesn't stop, 60 s at most).
  - Every snapshot this tool saves is tagged `bko-backup` (Run step 9);
    the keep policy counts and forgets those alone.  Another tool's in
    the same group (bko-stick-backup's, which writes the same layout,
    BB4) is neither kept nor forgotten nor takes a slot; a dry run
    counts them.  Whether stick backups should fall under this policy
    is the user's call: open question 22.
  - The newest checked snapshot without `partial:N` is never forgotten
    (`complete`): partial ones take the slots, but the last full copy
    of what later runs couldn't read stays.
  - One complete per period.  *Decided (user, 2026-12-22):* that one
    alone lost the older periods' full copies (a day whose last run was
    partial kept only the partial one).  Now, for each daily, weekly or
    monthly slot a `partial:N` snapshot has, the newest checked one
    without `partial:N` of the same day, week or month (compared as the
    slots are, a week by its ISO year too: 30 December 2025 is in week 1,
    as 3 January 2025 is, and rustic's test of neighbours by calendar
    year and week would take one for the other over the whole list) is
    kept too, said as `complete daily`, `complete weekly`,
    `complete monthly`.  It takes no slot, so no other period loses its
    place; a period with partial ones only keeps its partial one, and a
    slot whose own snapshot is complete keeps nothing more.  So at most
    one more snapshot per slot, 24 with the default policy.  There is no
    yearly slot (config.json has `daily`, `weekly` and `monthly`); one
    added later would follow the same rule.
  - A dry run says what step 14 would forget now (each ID, its time and
    why; the run's own snapshot not yet among them) and the prune's
    state (blocked, none recorded, due, or the next due time).
  - A signal during step 14 is the exit path, as at any step: a forget,
    a prune or any call of items 1-6 that it stopped (or kept from
    starting) ends the run exit 1 `interrupted`, never 0, and steps 15
    and 16 aren't done.  A prune so stopped isn't recorded in `pruned`:
    it is due again once its owed read passed.  A prune that failed,
    with items 4-6 failing after it, says its read is still owed (not
    "read all the same").
  - A `pruned` that can't be used (doesn't parse, not the tool's own)
    counts as none recorded: said, rewritten with now, no prune that run.
    A listing of the snapshots before item 1 that fails, a state file
    that can't be read or written: said in the result, the exit stays 0
    or 5.  Stops stay for items 1-6, a damaged pack and a signal.
  - The result counts forgotten checked snapshots and open question
    14's forgotten inconsistent ones apart.
- QEMU proof (2026-12-22, cinqcent; debian12, throwaway overlays; static
  bko-backup 96901696 and a bko-holt built from this branch in the
  bundle, rustic-bko .10; a blank second disk as target; run bb11c PASS,
  127 checks).  config.json's keep daily 3, weekly 2, monthly 2; the
  guest's clock set forward before each run (NTP off), so 30 runs fall on
  days from 2026-12-23 to 2027-01-27, across the year's end (ISO week 53
  of 2026 compared with the calendar year, as rustic does).  After every
  run its forget is held to the policy computed apart from forget.rs
  (the harness's own reading of the notes above: same snapshots
  forgotten, the same named in "forget: snapshot ...", none unchecked or
  `bko-damaged`), and nothing is left mounted, locked or running.  A run
  SIGKILLed just before its own check leaves its snapshot
  `bko-unchecked`, kept by every forget after (29 runs).  The first prune
  comes a week after the first run ("no prune recorded ... due in 7
  day(s)", then "the next is due at ...").  A dry run under a smaller
  policy names three snapshots it would forget; the oldest tagged
  `bko-read-owed` by hand, the next dry run leaves it out (the other two
  still named) and says the prune is blocked; the next real run's step
  11 reads the whole repository, untags it, and its step 14 then forgets
  it and prunes (one pack written, read in full).  (In a run, a tagged
  snapshot never meets the forget: step 11 pays the read first, and C is
  tagged after the forget.)  A data pack holding only a static 128 MiB
  file's blobs damaged on the target: `check --full` exit 6, marked;
  `check --repair` exit 0, the pack in `damaged-packs/`, the two
  snapshots holding the file tagged `bko-damaged`; the next run writes
  the blobs again, and the prune after it passes with both kept, its
  packs read (open question 19's change keeps them so: their blobs are
  back, tests/forget_whole.rs).  With `prune_days` 1, a run
  stopped at each point of items
  1-6 (SIGKILL by strace's injection in the first call of the next change,
  or the run held there by strace's `delay` and SIGKILLed, or before the
  prune's spawn), and one SIGTERMed in its prune (exit 1 `interrupted`),
  each with its snapshot checked and the state the point leaves (read-all,
  read-packs, the tag, `pruned` recorded or not); the run two hours later
  reads as step 14 says: Listed nothing (prunes again); ReadAll stale
  read-all dropped (prunes again); Tagged, Acted, ListedAgain, the
  SIGTERM, ReadPacks the whole read, naming every snapshot but the two
  `bko-damaged` ones; ReadAllRemoved the named packs (2); Untagged stale
  read-packs dropped; a prune again only where none was recorded.  Then
  the restores (`bko-holt load` from each snapshot's own layout, judged
  against the source recorded offline: 0 differences but the boot
  stage's, boots): snapshot P (the ReadPacks stop's, its state saved at
  step 9 with no read in it), booted with the target as that stop left
  it (a copy): its step 11 finds the tag and reads the whole repository;
  snapshot Q (the run after P: its state saved with P's read-all and
  read-packs, the read paid since), booted with the target: its state's
  files stale (no tag), dropped.
- QEMU proof of "One complete per period" (2026-12-22, chopin; debian12,
  throwaway overlays; static bko-backup d1414907 and a bko-holt built
  from this branch in the bundle, rustic-bko .10; a blank second disk as
  target; run dec4 PASS, 138 checks, the stick's cases of "Stick update"
  among them).  config.json's keep daily 3, weekly 2, monthly 2, the
  guest's clock set forward before each run: 18 runs on days from
  2026-12-23 to 2027-01-06, 11 of them partial (strace fails rustic-bko's
  open of one changed file with EIO: exit 5, tagged `partial:1`).  After
  each run its forget is the one a script apart from forget.rs works out
  from the notes above.  Twelve of the runs kept a complete snapshot that
  only this rule keeps (the rule before forgets it); the last of them,
  29 December's, gives back whole the file the partial one of that day
  lacks.  Then keep daily 2, weekly 3, monthly 1 and runs on 3 January
  (complete, then partial), 20 and 31 December 2029: the partial one's
  weekly slot keeps the complete one of its own week 1, not 31 December's.
  `check --full` after them (4 of the runs pruned): exit 0.  The last
  run's snapshot restored by `bko-holt load` from its own layout and
  judged against the source recorded offline: 0 differences but the boot
  stage's, boots, the dumps agree.
- Not built: `status` showing the last prune.

## Consistency model

Per file system the run records one of:

| Capture | When | Meaning |
|---|---|---|
| `snapshot` | btrfs, ZFS, LVM (below) | every file as it was at one moment (crash-consistent) |
| `quiescent` | mounted read-only by the system (still so at steps 6 and 10; a boot or small one listed and unchanged too), or not mounted (a hint mount) | nothing wrote it during the run |
| `live-unchanged` | read live, a boot file system or one under 2 GiB, a listing (names, sizes, mtimes, ctimes) the same before the snapshots (step 6) and after the backup (step 10) | read live, nothing changed |
| `live` | anything else | files read at different moments |

No claim spans file systems, except a ZFS pool (one `zfs snapshot` naming
several datasets is atomic across them).  The table goes in the run's
output, the log, `status` and system.json (`backup.capture`, below), and
the run's last line says e.g. "3 of 4 file systems captured at one moment
(each its own moment; a btrfs's subvolumes one after another); /boot/efi
was read live and did not change".

- **btrfs.**  The subvolumes to snapshot are listed first, before anything
  is made.  The file system's top level (subvolid 5) is mounted in the
  namespace; every subvolume reachable in the tree, read-only ones
  included (snapper's: a cleanup could delete one mid-read), gets `btrfs
  subvolume snapshot -r` into `/.bko-backup-snap/<stamp>/<subvolid>` at
  the top level, one after another (atomic per subvolume, not across
  them).  Each nested subvolume's snapshot is bound at its path, since a
  snapshot shows nested subvolumes as empty directories.  The dump runs
  before, so the layout never lists them; a run that finds one sweeps it
  first.  When the top level is itself a source (root installed at
  subvolid 5, a btrfs `/home` or `/srv` mounted without `subvol=`), the
  folder would be a directory in that source and in its own snapshot, and
  its mkdir and rmdir would change the source's root directory times: so
  `/.bko-backup-snap` is always excluded (relative to each btrfs source's
  top, never restored), and the stat of a top-level source's root
  directory (`snapshot_root` for `/`) is taken before the mkdir and used
  for that directory's node (a QEMU case with root at subvolid 5 checks
  the restored tree has no `/.bko-backup-snap` and the source's times).
  Over 1000 subvolumes (Docker's btrfs driver): that file system is read
  live, said so.  A subvolume holding an active swap file (`/proc/swaps`:
  btrfs refuses to snapshot it) is read live, said so; load remakes the
  swap file (rewrite.rs `remake_swapfile`).  Not on a btrfs on an LVM
  snapshot or a device copy (duplicate fsid).  Room: snapshotted only
  when unallocated plus free data space is at least 10% of the file
  system (open question 17), else read live, said so.
- **ZFS.**  One `zfs snapshot DS@bko-backup-<stamp> ...` naming every
  dataset in the tree of a pool (atomic across them); each snapshot
  mounted read-only (`mount -t zfs DS@SNAP`) and bound.  Destroyed after.
  Room: a pool under 10% free, or a dataset whose `quota` (its own or an
  ancestor's: snapshots count against `quota`, not `refquota`) has less
  than 10% left, is read live, said so (open question 17).  Encrypted
  datasets: snapshotted when their key is loaded.
- **LVM.**  An LV holding a file system directly (not LUKS on the LV, not
  btrfs).  Classic: a snapshot when the VG has free extents of at least
  10% of the LV (its size then); its overflow invalidates only the
  snapshot (the run fails, F6).  Thin: only when the pool's data and
  metadata are both under 70% full (open question 17), and watched every
  10 s during the run: at 90% of either, the backup is stopped (rustic-bko
  killed, nothing saved), the snapshot removed, the run fails (exit 1)
  and that LV is read live in later runs until setup is run again; a
  full thin pool would error the running system's writes, not just the
  backup's (F13).  Else read live.  lvcreate freezes the file system for
  the snapshot.  Mounted with `bko-holt ro-mount` (no write to the
  snapshot; XFS `nouuid`).  Made with a `bko-backup` tag and activation
  skip; removed after.
- **Everything else** (ext4 or XFS on a plain partition or LUKS, vfat,
  F2FS, bcachefs in v1): live.
- **Fidelity of snapshot reads.**  Every snapshot kind must give the same
  nodes as a live read of the same quiet file system: mode, owner, times
  (not ctime), xattrs and SELinux labels, ACLs, flags, hard links,
  sparse files, and each subvolume's or dataset's root directory.  BB8
  proves it per kind with fsmeta/judge; a kind that doesn't pass is read
  live until it does (a btrfs snapshot's root directory times are the
  likeliest difference).  `snapshot_root` is always the live `/`'s, taken
  before any snapshot.

Busy and changed, in place of BackShot1's holds:

- A package manager or updater running at the start defers the run (exit
  4); its locks are checked again right before and right after the
  snapshots (Run step 6), so a root snapshot is never taken mid-upgrade.
  One that ran during a run whose root was read live fails it (its
  database's mtime moved).
- The layout comparisons (steps 6 and 10) catch subvolumes, LVs and
  datasets made or removed in the window that matters.
- Boot file systems (the ESPs, a separate `/boot`) read live must come out
  `live-unchanged`, their window starting before the root's snapshot: a
  kernel installed between the root's snapshot and the `/boot` read
  (`/boot` new, root's modules old) fails the run (exit 1, unchecked), as
  BackShot1 fails a run whose boot files moved.
- Databases: a running PostgreSQL, MySQL/MariaDB or SQLite-heavy service
  (named by its unit) whose data directory, or another file its server
  holds open (a WAL, a tablespace, a binlog elsewhere), is on a `live` file
  system is warned about at setup and in every run's result, unless a
  hook names that unit in its `covers`; one in a container (another mount
  namespace, with another root folder or PID namespace: its paths aren't
  this system's) is warned about whenever anything is read live.  A
  service's sandbox (systemd's `ProtectSystem=`) is no container.  On a
  `snapshot` file system its files are crash-consistent, which those
  engines recover from.

*Built (BB8, part 1: backup/src/snap/ (mod.rs the plan and the capture
table, btrfs.rs the btrfs planner, btrfs_live.rs its maker, shape.rs the
layout comparisons, listing.rs the listings and package databases),
run/mod.rs steps 6 and 10, run/live.rs the machine's facts; root test
tests/snap_root.rs on a loop-device btrfs; tests/run_whole.rs the step's
checks).*  How it came out, where this section left it open:
- One plan before anything is made (`snap::plan`, pure over the dump and
  the machine's facts): per tree entry `snapshot` (its kind's group),
  `quiescent` (a hint's, an unmounted dataset, a file system whose
  superblock is mounted `ro`) or `live` with why; and whether it is
  listed: a boot file system (`/boot`, `/efi`, `/boot/efi`, or where the
  dump found an ESP mounted) or one whose mount is under 2 GiB, read
  live.  Each kind is a `snap::Group` with a planner and a maker; btrfs
  is the only one now.  system.json's table is written before step 10:
  a listed boot file system is `live-unchanged` there (the run fails
  otherwise), any other listed one `live`; the result, the log, `status`
  (each run's capture line, from result.json) and the last line get the
  table as step 10 found it.
- Step 6 in order: the "before" listings (a boot file system that can't
  be listed fails the run, nothing saved), the busy check, the snapshots
  (stamp: the run's log folder name), the busy check again (held: exit
  4, the snapshots removed on the way out), the second dump (no header
  kept) compared with the first: any difference exits 1,
  `layout_changed`, nothing saved; then the package databases' marks
  (after the run's own second dump: bko-holt's package list runs `rpm
  -qa`, which rewrites `rpmdb.sqlite-shm` and `-wal`, so marks taken
  before it failed every live-read root on Fedora; the BB8 QEMU proof,
  fedora44).  The comparison
  (shape.rs) keys partition tables and partitions, each device's
  signature (type, UUID, label, version), md arrays and members, VGs and
  LVs, each btrfs's devices, default subvolume and subvolumes (path,
  read-only, UUIDs), ZFS datasets (not snapshots, not unmounted legacy
  ones), the sources on the recorded disks and the EFI boot entries and
  order; never sizes in use, generations, txgs or times; never the run's
  own (`/.bko-backup-snap/...`, `bko-backup-*` LVs and ZFS snapshots,
  device-mapper `-real`/`-cow`, `/run/bko-backup`).  Each item carries a
  scope (its btrfs, pool or VG) for the third dump.
- Step 10: the tree, then the snapshots released (also on every exit
  path, whatever step the run stopped at); the "after" listings; for any
  btrfs, pool or VG read live, a third dump compared within their scopes
  only; for a package database (dpkg, rpm in both places, pacman, apk,
  xbps, Portage's counter, eopkg, pkgtools) whose deepest entry is read
  live, its marks again, taken before the third dump.  A boot file
  system changed, a third dump that differs or fails, or a moved
  database tags the
  saved snapshot
  `inconsistent:boot`, `:layout` or `:packages` (open question 14; it
  stays `bko-unchecked`, the read-back skipped) and exits 1,
  `inconsistent`.  A small file system that changed is `live`, said.
- btrfs: grouped by UUID (an entry's device, else its mount's); the
  subvolumes are each entry's own and every subvolume reachable under it
  that no deeper entry covers, the run's and the top level's left out,
  parents first.  Read live, said: more than 1000 subvolumes; its UUID
  on any device but its own (the dump's devices and a `blkid -c
  /dev/null -t UUID=` probe: an LVM snapshot or a copy; no probe: live);
  free space unknown or under `room.btrfs_free_pct` (sysfs: the devices'
  sizes less every chunk allocated, plus the data chunks' free bytes,
  raw); an entry whose mount shows a directory of a subvolume, or a
  subvolume the dump doesn't list; its top level mounted at a path with a
  control character (no exclude could name the run's folder there).  An
  active swap file: its subvolume
  (and what is under it) read live, through a read-only view of the live
  subvolume when nested; on an entry, that entry live.  The top level is
  mounted at `/run/bko-backup/btrfs/N` (`subvolid=5`, nodev, nosuid,
  noexec, noatime), checked by UUID (`FS_INFO`) and subvolume ID; a
  top-level source's root stat taken first; `/.bko-backup-snap` (made, or
  an earlier one only if root's and closed to others) and its `<stamp>`
  (new) are 0700, root's; each subvolume reached from the top level one
  component at a time without following a link, checked by inode 256 and
  ID, snapshotted read-only (`SNAP_CREATE_V2`), the top level's writable
  first, its root's atime and mtime put back, then made read-only; each
  view bound read-only, private, at `/run/bko-backup/snap/N` and checked
  in mountinfo (btrfs, the snapshot's path as its root).  The tree binds
  each entry from its view (`Origin::View`) and each nested subvolume's
  view at its path (`Origin::Nested`), checking each bind's root.
  `/.bko-backup-snap` is excluded under `/` and under every top-level
  source's path.  A failure while making exits 1, `snapshot_failed`,
  nothing saved.  Release: views unmounted, each snapshot deleted by name
  in its held folder (`SNAP_DESTROY`, retried while busy), the folders
  removed, the top level unmounted; what is left is the next sweep's.
  The sweep's own mount folders are 0700 and checked root's (the BB5
  review).
- ZFS and LVM (BB8's second part) are read live and said in every result
  ("ZFS (/, /home): read live (ZFS snapshots are build step BB8's second
  part)", the same for an LV), their pools and VGs in the third dump's
  scope (ZFS since built: part 2, LVM: part 3, below).  Left for that part: ZFS's one `zfs snapshot` per pool naming
  its datasets, the pool and `quota` room rules, read-only snapshot
  mounts and binds, unmounted `canmount=on` datasets read from their
  snapshot; LVM's classic snapshot (VG free extents, the overflow check
  before removal, F6), thin (the 70% start rule and the 10 s watch at
  90%, F13), `bko-holt ro-mount` of each and its `bko-backup` tag and
  activation skip; each as a `snap::Group` with its planner and maker,
  and the dump-shape filter for any device names they add.
- The BB8 review (2026-12-21) changed, for every kind: step 6 makes every
  group's snapshots first (`Host::take_snapshots`), checks the locks, then
  makes their views (`Host::take_views`), so the root's snapshot and the
  check aren't a log replay apart.  A system's read-only mount
  (`quiescent`) is listed when it is a boot or small one, as a live read
  is, and its superblock is read again at steps 6 and 10: found
  read-write, it is `live` (`live-unchanged` when listed and unchanged; a
  boot one that changed fails the run, `inconsistent:boot`); its package
  databases are watched as a live root's.  A listing leaves out the mount
  points under it (this namespace's mount table) and goes into what is on
  another device but isn't one: a btrfs's nested subvolumes.  A nested
  subvolume read live (a swap file) puts its btrfs in the third dump's
  scope, and a package database is watched when the deepest place it is
  under, an entry or a nested subvolume, is read from the system.  The
  last line says each moment is its own.  btrfs: the top level a tree
  entry read live (a swap file there) while another subvolume would be
  snapshotted, or an entry whose subvolume the dump doesn't say (it could
  be the top level) on a file system that is snapshotted: the whole file
  system read live, said (the run's folder would be made in a live-read
  source); a swap file's subvolume reached at two places is read live at
  both.  The sweep reads a btrfs live, said, instead of failing the run,
  when its top level's root is open to other users (not root's, or
  writable by group or others: a user could make or move
  `.bko-backup-snap`) or holds a `.bko-backup-snap` that isn't a run's
  (`Swept::btrfs_live`, put in `btrfs::Facts::held`); a folder under a
  run's `.bko-backup-snap` that isn't a run's is said and left.
- QEMU proof (2026-12-21, chopin; throwaway overlays; static bko-backup
  63ed770b and a bko-holt built from this branch in the bundle,
  rustic-bko .10).  fedora44 (btrfs root at subvolume `root`, `home`, a
  nested one, ext4 /boot): a run by snapshot (/, /home `snapshot`,
  /boot `live-unchanged`), then a run of the same quiet guest read live
  (`room.btrfs_free_pct` 99): each restored by `bko-holt load` and judged
  against the source recorded offline after both (0 differences, the
  boot stage's 468; boots, SELinux 0 AVC, dumps agree), and the two
  restores against each other: 0 differences once the snapshot run's
  takes the live run's state for what the window since its start
  explains (42 paths changed, 2 removed, 59 atimes read).  It found the
  rpm marks taken before the run's own second dump (step 6 above).  A
  third disk: a btrfs at /srv mounted at its top level (subvolid 5) with
  `sub`, `sub/inner`, a read-only `sub-ro` and `swap` holding an active
  swap file, and an ext4 /data: /srv `snapshot`, /srv/swap read live and
  said; the restores of a run by live read (first) and one by snapshot
  identical (fsmeta, 13 paths), no `.bko-backup-snap` in either, both
  roots with the mode, owner and mtime from before the snapshot run
  (whose mkdir and rmdir of `.bko-backup-snap` move the live root's mtime
  and ctime).  F1 (a writer of checksummed records): / by snapshot and
  /data (ext4) read live and said, every restored record valid, no torn
  tail.  F12 on leap16 (btrfs, snapper, SELinux, Secure Boot): a snapper
  timeline snapshot made while rustic-bko read the tree; the run checked,
  its layout's subvolumes the dump's (21, the new one not among them),
  the restore 0 differences (the boot stage's 17), boots under Secure
  Boot, 0 AVC, snapper's read-only snapshots kept read-only, dumps agree.
  Nothing left mounted, no snapshot, dm or loop device after any run.
- The root test compares every node of a snapshot-built tree with the
  live file system's (type, mode, owner, size, mtime, inode, links,
  contents; the top level's root times), not xattrs, ACLs or labels.

*Built (BB8, part 2: ZFS: backup/src/snap/zfs.rs the planner,
snap/zfs_live.rs its maker and the facts; root test tests/zfs_root.rs on a
pool of its own on a loop device).*  How it came out:
- The candidates are the tree's zfs entries the system mounts read-write
  (one whose superblock is `ro`, `readonly=on`, stays `quiescent`; a
  hint's, an inactive boot environment, too) and the `canmount=on`
  datasets nothing mounts (`Origin::Unmounted`).  Per pool, in the tree's
  order, one group: one `zfs snapshot DS@bko-backup-<stamp> ...` naming
  each dataset once.  A `mountpoint=legacy` dataset the system mounts
  (fstab) is a candidate as any other (a snapshot mounts as legacy ones
  do); one nothing mounts isn't in the tree (BB5, said there).
- Read live, said ("ZFS pool P (PATHS): read live: WHY", "ZFS dataset DS
  (PATH): read live: WHY"): the whole pool when more than 1000 of its
  datasets are in the tree (Docker's layers; btrfs's cap), when its room
  can't be read, or when `zpool list -Hp`'s free is under
  `room.zfs_free_pct` of its size (raw, as `zpool list` says capacity); a
  dataset when the maker would refuse its name (`snap/zfs.rs`'s `refused`
  tells both: too long for its snapshot's, which ZFS keeps to 255 bytes;
  spaces are fine), its or an ancestor's facts can't be read, its key isn't
  loaded (`keystatus` `unavailable`), or its own or an ancestor's `quota`
  has less than `room.quota_left_pct` left (`used`, which counts
  descendants and snapshots, against it; `refquota` not, as snapshots
  don't count there).  The facts come from the machine at step 6 (`zpool
  list -Hp -o name,size,free POOLS`, `zfs get -Hp used,quota,keystatus`
  of each tree dataset and every dataset above one): `Host::snap_facts`
  takes the tree's plan now.  A host that tells none reads every dataset
  live, said.
- A `canmount=on` dataset nothing mounts goes in its pool's snapshot and
  is bound from its view (`snap::apply` turns `Unmounted` into `View` too,
  the view marked `unmounted` so the tree still refuses to hide what the
  file system above has at its path: `tree_hidden`); the system can mount
  it during the run (no EBUSY: the snapshot is another superblock).  Read
  live (room, key, the cap), it is mounted read-only as BB5 did, captured
  `quiescent`, and said with the EBUSY warning ("which nothing mounts, is
  mounted read-only for the backup instead of its snapshot: until the run
  ends, the system can't mount it itself").  Coverage's line for it is
  now "backed up at its mount point M".
- The maker, per group: none of the names there yet (`zfs list -H -t
  snapshot -d 1 DS...`, each line a name as it is, spaces at its ends too;
  one there already, not made by this run, is
  refused and left alone); the one `zfs snapshot`; what is there after it
  (also after a failure or a timeout) is the run's to destroy; each
  snapshot mounted by the system's helper, `mount -n -t zfs -o
  ro,nodev,nosuid,noexec -- DS@SNAP /run/bko-backup/zfs/N` (no `zfsutil`:
  libzfs treats a snapshot as legacy; the helper adds a dataset's SELinux
  `context` properties as it does for the live mount), made private,
  checked in mountinfo (zfs, source `DS@SNAP`, root `/`, `ro`).  Release:
  each view unmounted (plainly first, lazily only if that fails, so the
  destroy doesn't find it busy), then each snapshot made `zfs destroy
  DS@SNAP` (never `-r`; only a name `DS@bko-backup-<stamp>`; retried while
  busy, 10 x 0.5 s); what is left is the next sweep's (unchanged: BB5's
  `zfs list -t snapshot` and `zfs destroy` by name).  A failure while
  making exits 1, `snapshot_failed`, nothing saved, as btrfs's.
- The tree says a ZFS entry "bound from its snapshot (DS@SNAP)".
- A snapshot's mount reports its root directory's inode as its
  `.zfs/snapshot` entry's (2^48 less a small number), not the dataset
  root's (34); every other node keeps its inode.  Inode numbers aren't
  restored (hard links are, by their link groups) and aren't among the
  fields this section lists, so a rustic-bko node's `inode` differs for
  each dataset root, nothing else; the root test compares those roots
  without it.  A snapshot mount has no `.zfs` directory, where a live read
  of a `snapdir=visible` dataset shows one.
- Root test (tests/zfs_root.rs, as root, a pool `bkobb8t<pid>` with no
  cache file on a loop device in the namespace's tmpfs, destroyed after):
  a root dataset with `home` mounted in it, a legacy `leg` mounted by
  `mount -t zfs`, an encrypted `enc` (key loaded), a `canmount=on` `data`
  nothing mounts, a `q` near its `quota`, and `My Data` and ` odd ` (spaces
  in the name, and at its ends); the facts read from the
  machine; one group of seven, `q` read live and said (F13's quota half,
  on a real quota); one `zfs snapshot` of seven; the system mounts `data`
  itself while the run holds its snapshot; every node of the tree the
  same as the live file systems' when the snapshot was made (type, mode,
  owner, size, mtime, inode but the roots', links, contents), the xattrs
  and POSIX ACL of a file too (getfattr); the writes after it not in the
  tree; the release leaves no snapshot and no view; files in the root
  dataset's own `/data` refused under `data`'s snapshot (`tree_hidden`),
  its snapshots released; a key unloaded is read live; a snapshot of the
  run's name made by someone else is refused and left alone.
- The BB8 review (2026-12-21): a dataset with a `refreservation` is
  snapshotted only when the pool keeps `room.zfs_free_pct` free after
  each such snapshot takes min(`referenced`, `refreservation`) bytes, in
  the tree's order, else read live, said (`zfs get` reads both).  A
  `mountpoint=legacy` dataset whose mount has an SELinux context option
  (fstab's: the snapshot's mount gets only the dataset's properties), and
  any idmapped mount, is read live, said.  A `zfs snapshot` that failed
  cleanly (an exit status) made nothing (one ioctl for every name): what
  has the run's name then isn't the run's.  A snapshot that stays busy at
  its destroy (a user's process in its `.zfs/snapshot` automount, outside
  the run's namespace, which `zfs destroy` already tries to unmount) is
  said and left; the next run's sweep says it again and reads that pool
  live (`Swept::zfs_live`, `zfs::Facts::held`) instead of failing every
  run until it is gone.
- QEMU proof (2026-12-21, chopin, as btrfs's above): `ubuntu26-zfs`
  (rpool's 16 mounted datasets and bpool's /boot `snapshot`, the ESP
  `live-unchanged`), then the same quiet guest read live
  (`room.zfs_free_pct` 99): each restore judged against the source (0
  differences, the boot stage's 337; boots, zpool healthy, dumps agree),
  the two restores against each other 0 differences after the window
  patch (37 changed, 2 removed, 5 atimes).  F1 on /root by snapshot:
  every record valid.  F13's quota case: a dataset at 90% of a 64 MiB
  quota read live and said, a writer in it during the backup took no
  error.  Not run: `void-zbm-enc`.  LVM: part 3, below.

*Built (BB8, part 3: LVM: backup/src/snap/lvm.rs the planner,
snap/lvm_live.rs its maker, the watch and the facts; state's `lvm-live`;
root test tests/lvm_root.rs on a VG of its own on a loop device).*  How it
came out:
- The candidates are the tree's live entries (not `ro`, not btrfs or ZFS)
  whose device the dump has as an LV.  Per VG, in the tree's order, one
  group.  Read live, said ("LVM VG/LV (PATH): read live: WHY"): a type
  other than ext3, ext4 or XFS (what `bko-holt ro-mount` mounts); an LV
  that is a snapshot itself; one already in the tree; more than 1000; its
  room unreadable (`lvs` failed: a host that tells none reads every LV
  live); a segment type other than linear, striped, mirror, raid* or thin;
  an LV held live (below).  The facts are one `lvs --units b` of the
  tree's VGs (size, segment type, pool, attributes, data and metadata
  percent, extent size, free extents).
- Classic: a COW store of 10% of the LV's extents (rounded up, at least
  one), taken from the VG's free extents in the tree's order: an LV the
  rest can't cover is read live, said ("its volume group VG has N free
  extents left, less than the M (10% of the LV) its snapshot needs").
  Thin: a thin snapshot in the origin's pool, only when its data and
  metadata are both under `room.thin_start_pct` (70).
- The maker, per LV: its name `bko-backup-<stamp>.<n>` (`n` counts the
  run's LVs; the sweep knows both forms) not in the VG yet, else refused
  and left alone (exit 1, `snapshot_failed`, nothing saved); `lvcreate
  --snapshot [--extents N] --name NAME --addtag bko-backup
  --setactivationskip y --ignoreactivationskip --permission r VG/LV` (the
  origin's file system frozen by lvcreate); an LV of that name and tag
  there after it (also after a failure) is the run's to remove; its
  device `/dev/mapper/VG-NAME` waited for and checked by its
  device-mapper name; mounted at `/run/bko-backup/lvm/N` (0700) by
  `bko-holt ro-mount -t TYPE` (a clean log: `noload`/`norecovery`, XFS
  `nouuid`; a dirty one, as XFS after the freeze and an ext4 with an open
  unlinked file were on the test host, replayed into a throwaway device-mapper
  snapshot `bko-holt-<pid>-mount` that goes with the unmount), made
  private, checked in mountinfo (type, root `/`, `ro`, source the device
  or the throwaway).  The tree says it "bound from its snapshot
  (/dev/mapper/...)".
- The watch: a thread from the snapshots to step 10, every 10 s, one
  `lvs` of their VGs: a thin pool at `room.thin_stop_pct` (90) of its
  data or metadata, a classic snapshot overflowed (`lv_attr` invalid, or
  its data at 100%), or the room unreadable 3 times in a row with a thin
  snapshot held sets a halt flag that ends rustic-bko as a stop does
  (`End::Halted`).  A classic snapshot overflowed stops the backup too:
  its reads fail from then on.  Step 10, the tree released: the watch
  ended, each classic snapshot read once more, then the snapshots
  removed (views unmounted plainly, then lazily; `lvremove -y VG/NAME`,
  only a name of the run's, retried while in use, 20 x 0.5 s).
- F13: a pool at its ceiling and the backup stopped: exit 1,
  `thin_ceiling`, nothing saved, the snapshot removed, and each of its LVs
  written to state's `lvm-live` (`bko-backup-lvm-live`: the LV, its path,
  pool, the run's stamp, why); later runs read them live, said, until
  setup is run again (setup says what it held and removes the file;
  `status` lists them).  The ceiling reached after the backup was saved:
  the snapshot read back and checked as any other, the LVs held all the
  same.
  F6: a classic snapshot overflowed and the backup stopped: exit 1,
  `snapshot_overflow`, naming it, nothing saved; found only after the
  backup was saved: tagged `inconsistent:overflow` (open question 14),
  exit 1, `inconsistent`.
- F5: the second dump is compared as before; the comparison leaves out
  the run's LVs and their hidden `snapshotN` (a segment `snapshot` whose
  COW store is the run's), `-real`/`-cow`, the throwaway replay devices,
  and the thin pool's `transaction_id` (each thin snapshot raises it); a
  thin LV's `device_id` still counts.  An LV made between the dumps is a
  difference.
- An ext4 mounted `errors=panic` would panic on a read error of an
  overflowed snapshot: `bko-holt ro-mount` passes no `errors=continue`.
  The watch stops the backup at the overflow; a holt option to pass it is
  left to the user.
- Root test (tests/lvm_root.rs, as root, a VG `bkobb8l<pid>` on a loop
  device in the namespace's tmpfs, removed after): ext4 `/`, XFS `/home`,
  a small ext4 `/small` and a thin ext4 `/srv` in a thin pool, xattrs and
  ACLs on three files, a sparse file, an open unlinked file on `/`; the
  real dump and the machine's facts; one group of four; the second dump
  the same; an LV made since the dump a difference (F5); every node of the
  tree the same as the live file systems' when the snapshots were made
  (type, mode, owner, size, blocks, mtime, inode, links, contents), xattrs
  and ACLs too; the writes after them not in the tree; the small LV's
  snapshot overflowed by writes and named (F6); the pool written past 90%,
  the live writes all taken, the halt flag set, a call it watches stopped,
  the ceiling named (F13); the release leaves no snapshot, view or
  throwaway device; the pool then over 70% read live; a name of the run's
  there already refused and left alone.  tests/run_whole.rs: the ceiling
  (nothing saved, held live, the next run passes, a ceiling after the save
  saved), the overflow before and after the save.
- The BB8 review (2026-12-21): read live, said, an LV whose system mount
  a snapshot's mount (a new superblock, `bko-holt ro-mount`'s fixed
  options) would read differently: an SELinux `context=`, `fscontext=`,
  `defcontext=` or `rootcontext=` option, `noacl` or `nouser_xattr`, an
  idmapped mount, or ext4's `encrypt` feature (fscrypt keys belong to the
  live superblock).  Passing the live mount's context to `ro-mount` would
  need a holt change, left to the user.  A classic snapshot in a VG
  whose thin pool may autoextend into the free extents (`lvmconfig`'s
  `thin_pool_autoextend_threshold` under 100 or unreadable, or a profile
  on the pool, `lv_profile`) is read live, said.  lvcreate and lvremove
  are never SIGKILLed (`tool::system_term_only`: a timeout sends SIGTERM
  and waits), and after an lvcreate that didn't succeed any of its
  devices left suspended (the origin, `-real`, the snapshot, `-cow`; a
  thin pool's `-tpool`) is resumed (`dmsetup resume`), said.  An LV of
  the run's name is the run's when `lvs` says it has the tag, or when
  `lvs` can't tell (asked 3 times) and lvcreate didn't fail cleanly.  The
  watch starts with the first snapshot made and watches each as it is
  made; its `lvs` has 20 s (a hung one is a failed read); a panic in it
  sets the halt flag, said.  Release removes a killed `bko-holt
  ro-mount`'s throwaway first (it would hold an LV snapshot open), checks
  each LV's tag again before `lvremove`, and the ceiling note says what
  it couldn't remove; the sweep removes the throwaways before the LVs.
- QEMU proof (2026-12-21, cinqcent, as btrfs's above): `ubuntu26-luks`
  (ext4 on a classic LV over LUKS2; 892 free extents): / `snapshot`, then
  the same quiet guest with / held in `lvm-live`: each restore judged
  against the source (0 differences, the boot stage's 332; boots, LUKS
  open, the kept header fetched); the live run's dump differs from the
  source's first one only in the VG's seqno (2, then 6: the snapshot
  run's lvcreate and lvremove), which its restore keeps as its own
  layout says; the two restores 0 differences after the window patch
  (40 changed, 2 removed, 1 made, 7 atimes).  A third disk (VG `bb8t`, a
  1 GiB thin pool, a 3 GiB thin LV at /srv): F1 on / (classic) and /srv
  (thin) by snapshot, every record valid; F5 (an LV made at the facts'
  `lvs`) exit 1 `layout_changed` naming it, nothing saved; F6 (1.6 GiB
  written to / against a 1 GiB copy-on-write store, LVM's autoextend at
  100) exit 1 `snapshot_overflow` naming ubuntu-lv, nothing saved; F13
  (a writer taking the pool to 95%) exit 1 `thin_ceiling`, nothing
  saved, the writer took no error, bb8t/srv held in `lvm-live`, the next
  run reads it live and says so, setup again says what it held and ends
  it.  `rocky10-lvm` can't take a classic snapshot (its VG has no free
  extent); a thin-root guest is BB8a's, which needs the user.  Nothing
  left mounted, no snapshot, dm or loop device after any run.

## Hooks

`config.json`'s `hooks`: a list of `{"name", "pre": [ARGV], "post":
[ARGV], "covers": [UNIT], "timeout_s", "on_fail": "fail"|"warn"}`.  Run as
root, no shell (write `sh -c` to have one), a clean environment with
`BKO_BACKUP_STAGE` and `BKO_BACKUP_STAMP`, stdout and stderr to the run's
log, in the tool's mount namespace (a mount a hook makes isn't seen by the
system).  `pre` runs before the snapshots (a dump to a file, or a lock
taken); `post` right after them when every file system was snapshotted or
quiescent, else after the backup (Run step 7), so a lock-style hook holds
while live file systems are read.  The `post` of every `pre` that ran
always runs: on every exit path, SIGTERM, SIGINT and SIGHUP included;
after a SIGKILL, crash or power cut, the next run's preflight runs the
pending ones first (a reboot clears `/run`, and the services with it).
Setup offers examples for PostgreSQL (`pg_dumpall` into a folder that is
backed up) and MySQL; it writes none by itself.

*Built (BB9: backup/src/hook/ (mod.rs the session, the rules, the
warning and setup's examples; exec.rs the runner; pending.rs
`hooks-pending`; db.rs the databases found), wired into run/mod.rs steps
1, 5 and 7 and every way out, setup/ step 10; tests/hooks_whole.rs.)*
What was decided where the text above left it open:
- `config.json`: `pre`/`post` argv[0] an absolute path or a bare name
  (looked for in the hooks' PATH, never the caller's); `covers` entries
  are unit names (`[A-Za-z0-9:_.@-]`, at most 256 bytes, no leading `.`
  or `-`), each once; a hook needs a `pre` or a `post`; names unique.
  A `cover` without a suffix means `.service`; `postgresql@.service` and
  `postgresql.service` both cover `postgresql@16-main.service`.
- The call: no shell; the environment cleared, then `PATH=/usr/local/sbin:
  /usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin`, `HOME=/root`,
  `BKO_BACKUP_STAGE` (`pre`/`post`), `BKO_BACKUP_STAMP` (the run's log
  folder's name; a killed run's for its pending posts); folder `/`;
  stdin `/dev/null`; umask 022; no other descriptor; a session of its
  own (its own process group, no controlling terminal), and on Linux
  SIGTERM when bko-backup dies (`PR_SET_PDEATHSIG`).  It runs in
  the run's namespace, so a mount it makes isn't the system's.
- The command: `run.log` names the hook and its program only (`hook NAME
  STAGE: $ mysqldump`), never an argument, which may hold a password the
  filter can't know (`-pSECRET`, `PGPASSWORD=...`): the run's logs are copied
  to the drive outside the encrypted repository.  The whole command is in
  `config.json`.  What a hook itself writes still goes to the log (next), so
  a hook must not write a password (`sh -x`).  Logs from before this
  (2027-01-01) hold the whole commands: if one has a password, change it, or
  delete those logs (in `/var/log/backotter` and the drive's
  `machines/ID/logs`).
- Output: each line to `run.log` only (`hook NAME STAGE: LINE`), filtered
  by the repository password (raw and URL-encoded) and bko-holt's scrubs
  (a line whole, up to 64 KiB), a longer line split at 4 KiB (at a
  character's edge), 10 000 lines a call; the last 3 lines go
  in a failed call's line in the result (filtered too).  result.json's
  `hooks` lists every call: name, stage, pending, ok, end, seconds.  A process the
  hook leaves holding its output (a lock's holder) doesn't hold the call:
  2 s after the hook exits its output is let go.
- Timeout (`timeout_s`, default 3600 as before): SIGTERM to the hook's
  process group, SIGKILL 10 s later; a stopped hook's group is killed
  whole once it exits (a timed-out lock holder isn't left behind).
- Step 5: the databases are looked for (below), then each hook in order:
  its `post` is recorded in `hooks-pending` (written as every state
  file: `.new`, synced, renamed, the folder synced, 0600, in the root-only
  `/run/backotter`) before its `pre` starts, so the `post` of a `pre`
  that ran, or was killed while running, is never lost; a record that
  can't be written stops the run (exit 1 `hooks_pending`) with that `pre`
  not started.  A `pre` that fails (an exit status, a signal, its
  timeout, not started): exit 1 `hook_failed`, nothing saved, the later
  hooks not run, the `post`s owed (its own included: a half-taken lock is
  released) run on the way out; with `on_fail: warn` it is said and the
  run goes on.  The run's SIGTERM/SIGINT/SIGHUP stops a `pre` (SIGTERM to
  its group, as its timeout does) and the run (exit 1 `interrupted`)
  whatever `on_fail` says.  A hook with no `pre` covers its units and
  has its `post` run as any other.  A dry run runs no hook (said).
- Step 7: the `post`s run in reverse order right after the snapshots
  when every file system is snapshotted or quiescent, a boot file system
  read live allowed (a small one that must come out unchanged, so a lock
  doesn't guard it) and nothing remounted for the run; else after the
  backup, before step 10.  On every way out (a failure, exit 4 busy, the
  signal, a panic) the `post`s still owed run in `run`'s end, before the
  tree and the snapshots are released; the signal never stops a `post`
  (only its timeout does).  A `post` that fails is said in the result;
  the run's status is unchanged.  Each is struck from `hooks-pending`
  when it ended; the file is removed when none is owed.
- Step 1: when `hooks-pending` is there, a run opens its log folder and
  runs its `post`s first of all (once the lock and the namespace are
  taken; reverse order, before the sweep and the state; said with the
  killed run's stamp);
  each struck once it ended, failed or not (said: run it by hand).  A file
  that isn't root's own and 0600 in a root-only folder, or doesn't parse,
  is never run: exit 1 `hooks_pending`, run them by hand and remove it.
  A dry run runs none, said.  `status` doesn't show it (left).
- The databases (Consistency model, Databases): found from `/proc`:
  `postgres`/`postmaster` (its children skipped), `mysqld` and `mariadbd`,
  their data folder their working folder; a system service's process
  holding a SQLite `-wal` file open (the RPM database skipped); the unit
  from the process's cgroup (systemd's `.service`, OpenRC's
  `openrc.NAME`; a user's session ignored), else the program's name.
  When a `covers` entry for that program's name would count for another
  server found too (two PostgreSQL clusters under sysvinit, one in a
  container beside one here), a server without a unit is named by its data
  folder as well: `postgres:var-lib-postgresql-15-main`, in a container
  `postgres:container:...` (`/` is `-`, any other byte but a letter or digit
  `_` and two hex digits; over 200 characters, the folder's first 135, `:`
  and the SHA-256 of them all).  A `covers` entry with that name counts for
  that server alone, also while the other one is stopped; `postgres` then
  counts for neither.  Two containers without a unit whose data folder has the same
  path are still one entry.
  Warned of (result.json `said`, setup's result) when its data folder's
  capture row is `live`, it is backed up (not excluded or left out) and
  no hook whose `pre` passed (a dry run, setup: would run) names its unit;
  a hook naming it whose `pre` failed is said.
- Setup step 10: the databases found are said; for each PostgreSQL,
  MySQL or MariaDB server no hook covers, an example hook (at a terminal
  shown and asked, default no; with an answers file, whose `hooks` key
  decides, absent keeping `config.json`'s earlier ones, said in the
  result for each server the hooks still don't cover): `sh -c 'umask 077 && mkdir -p
  /var/backups/bko-backup && DUMP > FILE.new && mv -f FILE.new FILE'`,
  DUMP `runuser -u postgres -- pg_dumpall --clean --if-exists [-p PORT
  -h DIR]` (`su -s /bin/sh postgres -c '...'` where there is no
  `runuser`: Alpine), `mysqldump --all-databases --single-transaction
  ...` or `mariadb-dump ...` (else `mysqldump`), `on_fail: fail`; FILE
  named after the unit (`postgresql@16-main.sql`); said when that folder
  is left out or excluded.  A PostgreSQL's DUMP is aimed at its own port
  and socket folder, as its data folder's `postmaster.pid` says; with
  more than one PostgreSQL running and that file unread, or more than one
  MySQL or MariaDB (whose clients reach the default server), or the dump
  tool not in the hooks' `PATH`, no example is offered, said (each needs
  a hook of its own).  None, said, for a unit that runs more than one
  database (a SQLite one in WAL mode counted): a hook that names it counts
  for all of them.  None for a server in a container.  None for SQLite
  (said with the warning).  The hooks kept
  are shown at a terminal, each kept by default; the warnings a run would
  give are said.
- Left out: `status` showing `hooks-pending`; nothing in holt/ or the
  forks was needed.
- QEMU proof (2026-12-21, cinqcent and chopin; throwaway overlays;
  static bko-backup 1ec0e116 and a bko-holt built from this branch in
  the bundle, rustic-bko .10; hook scripts root's own in the guest).
  debian12 (ext4, all read live), PostgreSQL 15 installed by
  `apt-get -y` in the overlay only, a database of 60 000 rows: setup
  by answers file without hooks said `postgresql@15-main.service`, the
  run's warning and its example (`pg_dumpall --clean --if-exists -p
  5432 -h /var/run/postgresql`), and added none; a run then said the
  warning; setup again with the example as the answers file's hooks
  (`TimeoutStopSec=100`): the run checked, no warning, the dump (0600
  root) in `/var/backups/bko-backup` in the snapshot as on disk; that
  snapshot restored by `bko-holt load` from its own layout and judged
  against the source recorded offline (0 differences but the boot
  stage's, boots, dumps agree); the restored disk's dump loaded into a
  fresh cluster gave the source's rows, owner, comment and role (2
  expected errors: `postgres` can't be dropped or made again).  Then
  under `--snapshot`: F9 (pres a, b exiting 1, c: exit 1
  `hook_failed`, calls a pre, b pre, b post, a post, nothing saved, no
  snapshot step; also on fedora44, btrfs); a pre ignoring SIGTERM past
  `timeout_s` 5 (SIGKILL at 15 s, its post ran); `on_fail: warn` (a pre
  exiting 2, one timing out, both said, the run checked, the database
  warning naming the hook whose pre failed; a failing post said, status
  unchanged); SIGTERM during a pre (`interrupted`, the pre's group
  stopped, both posts ran; fedora44 too); F17 (SIGTERM while a
  lock-style pre's holder held the lock during the backup: `interrupted`,
  its post released it; SIGKILL there: `hooks-pending` root 0600, the
  holder alive; the next run ran the killed run's post first with that
  run's stamp, then its own pre and post, `pending: true` in result.json);
  SIGKILL during a pre ignoring SIGTERM (the next run killed the
  recorded group, then ran the post; fedora44 too).  fedora44: a lock
  hook's post ran right after the snapshots, the lock free when the
  backup began.  Both guests: the call has no terminal, umask 022, the
  hooks' `PATH`, `BKO_BACKUP_STAMP` the log folder's name, descriptors
  0-2 only (bko-backup started with fd 7 open); its output in `run.log`.
  After every run that ended: nothing mounted, no snapshot, no
  `hooks-pending`, no hook process.

*BB9's review (2026-12-21) changed:*
- The call: a session of its own (`setsid`, not only a process group):
  no controlling terminal, so a command asking at `/dev/tty` (ssh, `psql`,
  `mysql -p`) fails at once at a terminal as under the timer, never sits
  stopped (SIGTTIN) until its timeout; umask 022 (systemd's for services;
  the examples set their own 077); every descriptor above 2 closed at the
  exec, those bko-backup was started with too (a caller's `flock` fd, a
  wrapper's pipe), by `close_range(CLOSE_RANGE_CLOEXEC)`, on kernels
  before 5.11 marked one by one up to the soft limit (at most 131072).
- A hook's commands (`pre` and `post`, resolved, each folder on the way,
  as named and link by link) must be root's (or the run's user's)
  and writable by no one else (a sticky folder allowed, but a link in one
  that others may write to must itself be root's or the run's user's): else
  the run stops before any `pre` (exit 1 `hook_failed`, nothing saved), a dry run
  and setup say so.  Each is looked at again right before it starts, a
  killed run's `post` too: one others could change by then, or that isn't
  there, isn't started, and counts as any that couldn't be.  An answers
  file others than its owner could write,
  or not root's (or setup's user's), is refused (exit 2): its hooks run as
  root, its target gets the whole system.
- Output: a line is filtered whole up to 64 KiB, then cut into 4 KiB
  pieces at a character's edge (a secret across the old cut, or a
  character cut into U+FFFD, is caught); each line one write.
- Step 5: while a `pre` runs, its process group (its leader's PID and
  start time) is in `hooks-pending`, in its `post`'s entry or one of its
  own (`post` absent) for a hook with none; struck once the `pre` ended
  (what it left then is its `post`'s to end).  A `pre` that ends badly
  (an exit status, a signal) while the stop flag is set was stopped with
  the run (systemd's stop may signal it with bko-backup): `interrupted`,
  not `hook_failed`, no `on_fail: warn` note, not in the warning's
  "its pre failed"; its group killed as a stopped one's.  A record that
  failed is put back as it was (a rename done before the folder's sync
  failed leaves no `post` whose `pre` never started).  A thread for the
  output that can't be had: the hook's group killed and waited for, the
  call not started.
- Step 1: before the `post`s a killed run left, each recorded group's
  processes still running (its leader had the parent-death SIGTERM; the
  dump under `sh -c`, a holder, a script trapping TERM may be left) are
  killed (SIGKILL, again until none, at most 10 s), said; a group whose
  leader's number now belongs to a process started at another time is
  left alone (another group); a group of that number whose new leader
  already left isn't told apart.  Then the `post`s; entries with none
  are struck.
- Step 7 and the way out: a `post` is struck only once its call
  returned; a panic among the way out's `post`s stops them there, those
  owed left in `hooks-pending` for the next run, said.
- The databases: a process in another mount namespace than init's, and
  with another root folder (`/proc/PID/root`) or PID namespace, or one
  that can't be read (a container: docker, podman, systemd-nspawn, LXC;
  a unit's `RootDirectory=`), gives its own paths: marked so, named by
  the outermost host `.service` it runs under (else its program), never
  offered an example, warned of when anything backed up is read live
  (unless covered).  A service's sandbox (`ProtectSystem=`,
  `PrivateTmp=`: init's root folder and PID namespace) gives this
  system's; a server whose data folder isn't the one this system has at
  that path (`BindPaths=`) is marked too.  A server's other files (those
  its processes, backends included, hold open outside its data folder, and
  PostgreSQL's `pg_wal` and `pg_tblspc/*` links) are checked too: one on a
  live file system is warned of.  Snapshot groups taken at different
  moments aren't compared (left: a server spread over two groups).
- The service unit: `KillMode=mixed` (a stop's SIGTERM to bko-backup
  only: its stop flag stops the running `pre`'s group and rustic-bko; a
  lock holder lives until the `post` that releases it; SIGKILL to what is
  left once bko-backup ends) and `TimeoutStopSec` = 90 + 10 when there is
  a `pre` + each `post`'s `timeout_s` + 10, from config.json's hooks as
  setup writes them (hooks edited by hand: setup again).  A stop or a
  shutdown may so wait for every `post` owed, each to its timeout.
- The layout check after the snapshots names the hooks when a `pre`
  ran: a `pre` must not change the layout (a snapshot, subvolume or LV of
  its own, as `snapper create` or `lvcreate -s` make), or every run fails
  `layout_changed`.
- Left as it is, for the user: a hook runs in the run's mount namespace,
  at its nice 10 and idle I/O class, its output on the run's pipes, and
  under systemd in the run's unit.  A service a `post` starts itself
  (`rc-service`, `/etc/init.d/X start`, `pg_ctl start`, unlike
  `systemctl start`, `sv`, `dinitctl`, which hand it to the init) keeps
  all of that: the run's stale namespace (later host mounts unseen, host
  file systems it held pinned: an export, a LUKS close or an `lvremove`
  busy), nice 10 and idle I/O, EPIPE on its output once the run ended,
  and under systemd it is killed with the unit.  Until decided, a `post`
  restarts a service through the init's client; on OpenRC, Devuan's
  sysvinit or Slackware's rc.d a stop/start pair isn't safe.

## system.json

Built as bko-store's `system-json` builds it (ported), stick-config.md's
envelope.  BB3's proof compares the fields both write with bko-store's
output on the same inputs and a fixed time; the intended differences are
listed in the test (`machine.dmi`, `os.secure_boot`,
`requirements.zfs_features`, `repository.kind` `rest`, `backup.capture`,
`keyboard.at_setup`).  bko-store catching up is not this spec's.

- `format`, `schema` 1, `written`, `written_by` (`bko-backup VERSION`).
- `sequence`: one more than the largest of the state file's `sequence`
  and every `sequence` in the own system.json files the run reads (at
  least the newest checked snapshot's and the newest snapshot's).  The
  largest, not the newest snapshot's: "newest" is by the clock, and a
  clock set back after running ahead leaves a later backup with an earlier
  time (review of BB3).  Not the snapshot
  count + 1 (bko-stick-backup's rule): this tool forgets snapshots, and the
  count would then go down.
- `machine`: `install_id` (the UUID; for `root-<uuid>`, that UUID, as
  bko-store's `system_id`), `folder`, `hostname`, `dmi`.
- `os` from os-release and the running kernel.
- `backup`: `engine` `rustic`, `repository` (`kind` `local` or `rest`,
  `url` without any password; a local drive by its file system instead,
  `url` null and `drive`: "Targets and repository layout"),
  `repository_id` (`cat config`'s id),
  `credential` `{"kind": "prompt"}`, and new: `capture`, a list of
  `{"path", "fstype", "how"}` from the table above (open question 9).
- `requirements.zfs_features`: every feature enabled or active on the
  layout's pools; `kernel_modules` `[]`, as bko-store writes it.
- `layout`: the dump, with `snapshot_root`, and with what setup left out as
  if nothing had it mounted or open (`tree/stored.rs`), whatever a file
  manager did during the run: it is in no backup source.  It is what
  coverage judged (Run step 4).  A LUKS2 volume left out, or only there
  while something left out is open, has no header in it, so the snapshot
  hasn't its header either: the read-back asks for the layout's.
  `storage.left_out`, empty where there is nothing (absent then in layouts
  from before 2026-12-29), lists in words what
  isn't in the backup: what setup left out, also on a disk it doesn't record,
  and what every run only says, as setup has no question for it (a volume or
  a disk with nothing recognised on it, datasets and ZFS volumes; Run step
  4).  Where that list has something, load asks (load/left_out.rs).  Each device of it
  that the layout has is marked too, `"left_out": true`, so that load has no
  other note or question about it.
  What load would look into or refuse (LUKS, md, LVM or ZFS members, GELI,
  an XFS with a realtime section, the disks of firmware RAID) is in the mark
  alone, in place of `true`, its `content` null; a file system load can make
  is made anew, empty, for the line fstab may have for it.  A left-out pool
  or volume group isn't in the layout, and a device left out has no
  `partition_table` without partitions, where load would stop.  `warnings`
  has none that load refuses the layout for something that isn't in it any
  more.  An older
  stick's load knows neither: it makes nothing of what is left out, and
  asks only about a file system it finds as dumped.  `keyboard` and
  `time` copied from it to the top level (each left out when over
  `SECTION_MAX`), `keyboard.at_setup` from setup.
- `layouts_since`: the earliest of the state file's (for this
  `repository_id`), the stick's copy's, and the newest own system.json
  among the snapshots; absent until the first read-back passes
  (stick-config.md, "A snapshot whose read-back failed", step 4).  A
  checked snapshot whose system.json can't be read is noted in the run's
  result.  When the state has none, the checked ones before the newest are
  then read too, however many, until one says it (`decide::carried`).
  With none that does, and one unread, this backup says none and the state
  is left without one, so that a later run looks again: never the run's own
  time.  This backup then has `layouts_since_unread: true`, so that bko-stick-backup,
  which reads only the newest checked one, doesn't take it for the first
  (stick-config.md, step 4).
- `password_hint` when set.

The snapshot's copy always has `layout`; only the stick's may have
`layout_left_out`, as `without_layout` makes it.

*Built (BB3, backup/src/system.rs, rootmeta.rs; the proof
backup/tests/bko_store.rs runs bko-store itself, its clock fixed, on five
corpus dumps and one made up, and compares key for key, in order).*  Where
this spec left it open:
- `machine.hostname`, `os` (`id`, `version_id`, `pretty_name`, `kernel`
  from `kernel_release`, `boot_mode` from `firmware.mode`,
  `secure_boot` from `firmware.secure_boot`) and `machine.dmi`
  (`system_uuid`, `vendor`, `product` from `host.dmi`'s `product_uuid`,
  `sys_vendor`, `product_name`) are the dump's own, not read again;
  `requirements.zfs_features` from `storage.zfs.tools.imported_pools`,
  sorted, each once; `backup.capture` always present (empty until BB8);
  `password_hint` only when not empty; a REST URL with a password is
  refused; a system.json bigger than `snapshot-layout` reads
  (`SNAPSHOT_SYSTEM_MAX`) is refused; `snapshot_root` treats a file
  system without extended attributes (EOPNOTSUPP) as having none, and
  refuses a root time an i64 of nanoseconds can't hold (before 1677 or
  after 2262), where bko-store writes Python's exact integer.
- `layouts_since`: `snapshot_since` is bko-store's rule for one snapshot's
  own system.json; `earliest` takes the earliest of the candidates above;
  `since_after_pass` gives the state's value after Run step 12.
- Differences from bko-store besides the six above, each in the test:
  `password_hint` (bko-store writes none); os-release values with shell
  escapes (the dump's parser undoes them, bko-store keeps the
  backslashes); `keyboard` and `time` measured against `SECTION_MAX` as
  bko-holt's stick reader measures them (UTF-8), not as Python's
  ASCII-escaped text (a non-ASCII section between the two sizes is kept
  here, left out there); times without a zone or with `+HHMM`, which
  bko-store takes and this refuses; a root time outside 1677-2262, which
  this refuses; the file's bytes (bko-holt's
  `pretty()`, not Python's `indent=2`).

## Secrets

- The repository password is a file in `/var/lib/backotter` (0600), read
  by rustic-bko through `--password-file`.  A REST login's URL (password
  included, percent-encoded, as bs1-rustic does) is a 0600 file
  `rest-url`, given to rustic-bko in `RUSTIC_REPOSITORY` and to bko-holt
  by `--repo-file` (BB12).  Never in argv, a log, system.json or a stick:
  those, `config.json`, `status` and `report` have the URL with the
  user's name and no password.  rustic-bko's stderr goes through the same
  redaction filter bs1-rustic uses (ported).
- As built (BB12, 2026-12-22): setup takes a URL with a user's name in it
  (`rest:https://NAME@HOST/PATH`; one with a password in it is refused,
  typed or in the answers) and asks for that user's password, unseen;
  `--answers` has `target.login_password_file`, a file whose first line it
  is.  That file and `password_file` must be root's or the caller's and
  closed to group and others (0600), or setup refuses them (exit 2).  The
  hint is refused when it holds either password.
- rustic-bko says "no config" of a refused login as of an empty server, so
  at a terminal setup asks at once whether to type the login's password
  again or to make a new repository there, before the repository's password
  and everything after it; with `--answers` it notes that it may be the
  login, and the making of the repository fails with an error that says to
  check the user's name and password.
- No core file: bko-backup sets its core size limit to 0 for itself and
  what it starts (rustic-bko and bko-holt have the passwords in memory, a
  login in their environment; hooks have the limit too), and the service
  has `LimitCORE=0`.
- `bko-holt --repo-file FILE` (load, luks-headers, snapshot-layout) reads
  the address from a 0600 file of its own user as each archiver step
  starts, sets `RUSTIC_REPOSITORY` and `RESTIC_REPOSITORY` in that step's
  environment only, and takes the password (each byte as itself or as
  `%XX`) out of the archiver's stderr and of its stdout as logged.  An
  address whose login could be read as anything else is refused (a raw
  '/', '?', '#', '\' or '@' in the password, a port that isn't a number:
  rustic-bko would quote it whole in its error); bko-backup checks
  `target.url` and `rest-url` by the same function (`rest_address`), and
  bko-rescue takes no address with a login that it would refuse.
  Plans, logs, the bug report and
  `--expect-plan`'s hash name the file, never the address
  (holt/src/repofile.rs).  What a restore writes is the same with it.
- BB12's QEMU proof (2026-12-22, Chopin, `bb12b`): HoltTest1's debian13,
  `HT_VARIANT=rescue HT_RESCUE_REST=1`, this branch's bko-rescue and
  bko-holt put on the 2026-12-17 image, plain and full screen, both PASS.
  A rest-server on the host that wants a login; a wrong password typed at
  "Log in to 10.0.2.2" is refused (401) and typed again; the restore reads
  the repository from the server; fsmeta 0 differences, the disk boots,
  the dumps agree.  The password is in no command line sampled on the
  image during the restore, nor on the config partition (raw), in the
  journal, load.log, the transcript or anywhere else on the image at Done:
  the search found no `repo-url` either, so it was wiped at `keys_done`
  (ht1.sh allowed for one left there until the review of 2026-12-22; one
  is a FAIL since: `bb12c`, plain, PASS).  The backup there was made with
  rustic-bko and the stick's system.json by the harness: bko-backup's own
  half (setup, run, check, status with a login) is
  `backup/tests/setup_whole.rs`, against a small rest-server: the stick a
  run and `bko-backup stick` write is searched there for the password.
- BB12's proof end to end (2026-12-22, Chopin, `bb12e2`, dfe1ebd8, 33
  checks, PASS): debian13 backed up by bko-backup itself to a rest-server
  on the host that wants a login, with a rescue stick (the 2026-12-17
  image) plugged in; the rescuer then boots that same stick as the last run
  left it, with this branch's bko-rescue and bko-holt put on it over SSH.
  Setup: a wrong login password exits 1, no repository, no `rest-url`,
  the last line saying to check the login (it was rustic-bko's "Backoff
  failed" alone until this proof: dfe1ebd8); a login file of mode 644
  exits 2; the right one makes the repository, `rest-url` 0600.  Then a
  run by hand, one with the server's password changed (exit 1
  `no_repository`, "a login it refused" among the causes), `check --full`,
  a run by the timer's service, `status` and `status --json`.  At
  bko-rescue a wrong password is refused (401), the right one typed, and
  the last backup restored: fsmeta 0 differences, the disk boots, the
  dumps agree.
  The login's password: in none of 300 command lines sampled in the guest
  and 46 on the image; in no process's environment in the guest but
  rustic-bko's; in one file of the guest's 29339, `rest-url`; not in the
  journal, the stick's partition (raw, before and after the restore), its
  system.json (the last run's own, byte for byte), `status`, the runs'
  documents, the server's logs or repository, nor this run's logs.  The
  image is from before `--repo-file`, and the runs say so
  (`rest_login_unsupported`).  Full screen the same: `bb12f1` (46c9b0e5,
  its bko-holt and bko-rescue the same bytes).  Without a login, as
  before: `bb12l2` (debian12, a local drive, BB7's proof again: 40 checks,
  PASS) and `bb12p1` (bko-rescue from a repository by its path, PASS).
- Root on the machine can read the password: an unattended backup needs
  it, and root can read the files anyway.  The repository holds a copy of
  the password file, encrypted by itself; a restore gives it back, so the
  restored machine's timer keeps working.
- Recovery words: shown once, stored nowhere; their password exists only
  in a 0600 file under `/run/bko-backup` during `key add`, zeroed after.
- LUKS2 headers: in RAM (D) and in the repository, never on the stick.  A
  kept header opens only with a key it had when the snapshot was made: a
  LUKS passphrase changed later means a restore of an older snapshot asks
  for the old one.  Setup says so; so does README.txt.
- `password_hint`: in system.json, so on the stick and in each snapshot
  (rescue-screens.md open question 2; open question 8 here).

## Targets and repository layout

- **Local drive**: a file system the kernel mounts read-write (ext4, XFS,
  btrfs; FAT and exFAT allowed), recorded by UUID.  The run mounts it in
  its namespace at `/run/bko-backup/target` when it isn't mounted (or
  another mount covers it there), and
  uses it as is when it is.  backup-store.md's layout at its top:
  `backotter/{README.txt, store.json, machines/<install-id>/{repo/,
  backups.txt, README.txt, logs/<stamp>/}}`, so bko-rescue's scan finds
  it.  system.json names it by its file system, never by a path it is
  mounted at (that is the run's own namespace's, or a desktop's of one
  boot): `repository` `{"kind": "local", "url": null, "drive": {"uuid",
  "label", "serial", "fstype", "path"}}`, the UUID config.json records,
  the label, the disk's serial and the type as hints, and `path` the
  repository from the file system's top (`backotter/machines/<install-id>/repo`).
  A drive in a LUKS container, whatever is between (LVM, md), has
  `luks_uuid` too, the container's UUID: locked, it shows nothing else.
  bko-rescue finds the drive by them, mounts it read-only (no journal or
  log replayed) and opens the repository there.  Refused: a file system on a recorded disk (it would be in its own
  backup).  A drive on an internal disk not recorded is allowed (setup
  step 3 leaves its file systems out); setup warns when its fstab line
  lacks `nofail` (the restored system would wait for it).
- **REST server** (restic's rest-server): `rest:http[s]://[USER@]HOST[:PORT]/PATH`,
  PATH the machine's repository; setup suggests `/<install-id>`, not the
  hostname (default hostnames repeat).  No store files: the server keeps
  repository files only.  bko-rescue finds it by the stick's system.json
  or a typed address, and asks for a login's password when the address
  names a user (BB12, open question 16).  Setup refuses an address
  bko-rescue wouldn't open (`rescue_opens`: over 256 bytes, a server's
  name with more than ASCII letters, digits, `.`, `-` and `_`, a port
  not from 1 to 65535; holt/tests/rest-addresses.txt holds it to
  bko-rescue's own rule); runs go on with one in an earlier config.json.
  Probed at setup and
  each run through the bundle's rustic-bko (`cat config` against the URL;
  its errors sorted into present, absent and refused), since bko-backup
  has no HTTP or TLS of its own and the machine may have no Python.
- Cache: `/var/cache/backotter/rustic` (rustic's `--cache-dir`), its
  contents excluded from the backup (the folder kept), so a daily run
  doesn't read every pack's index again.  Said at setup.  So are the
  contents of `/var/cache/backotter/images`, the rescue images that
  backotter-get keeps (distribution.md, D4).  The checks
  never use it: every rustic-bko `check`, a run's whole read-back (step
  11; bko-holt's calls by `RUSTIC_NO_CACHE=true`), `check` and `check
  --repair`, and what `prune` reads before it drops anything, read the
  drive's or server's own files.  With it a check
  compared this machine's copy of an index or snapshot file with itself,
  and one gone bad after it was cached was first met by the rescue
  stick, which has no cache.  Such a file now fails the run or the check
  (exit 1, named).  It is no pack, so nothing is marked damaged, and
  `check --repair` can't mend it.
  What this costs on a REST server: each call of the read-back (the
  check, a `dump` of system.json and of each LUKS2 header, bko-holt's
  reads of the same) fetches every index file again, tens of megabytes
  for some hundred gigabytes backed up; and the check asks for the trees
  of the new snapshot and of C one by one, a small request a folder,
  which a slow line's delay makes long.  With the cache it fetched every
  tree pack this machine had cached instead, to compare them.  The
  backup itself, tags, forget and prune fetch what they did.

*Built (BB4, backup/src/store.rs; nothing calls it until BB6's step 15).*
Where this spec left it open:
- `Store::open` makes `backotter/` (0755), its `store.json`
  (`{"format": "backotter-store", "schema": 1, "created"}`, bko-store's
  keys) and README.txt where missing, and `machines/` (0755); existing
  ones are kept as they are, so a store bko-stick-backup made is shared.
  A `store.json` that isn't a schema 1 `backotter-store` document
  (another program's `backotter/`, or a later schema) is refused and
  nothing is written.  The machine's folder is made 0700.
- The drive may be writable by other users (a desktop's automounted
  drive) and the tool runs as root: no link is followed and no device
  node or FIFO opened.  Each name is first held `O_PATH | O_NOFOLLOW`
  and its type checked; only a folder or plain file is then opened,
  through that descriptor.  Every name in a folder is reached through
  the open folder (`/proc/self/fd/N/NAME`), and a file is written as the
  state files are (new, synced, renamed over the old, the folder
  synced), so a link at its name is replaced, never written through.
  Nothing is `chmod`ed (FAT and exFAT refuse it): modes are given at
  creation.
- rustic-bko is handed the repository by path, so that path must not
  go through anything another user can change during the run.
  `Machine::pin` bind-mounts the machine's folder, the one held open, at
  a folder in the run's namespace (under `/run/bko-backup`), remounted
  nosuid, nodev, noexec, and rustic-bko gets `<there>/repo`: renaming
  the drive's top, `backotter/` or `machines/` and putting a link in
  their place moves nothing.  BB6's step 15 uses it, never
  `Machine::repo`'s path on the drive (that one is for messages, the
  README and bko-store).  A machine folder this tool's user doesn't own,
  or that group or others can write, is refused with what to do (chown,
  chmod go-w), except on FAT and exFAT (`vfat`, `msdos`, `exfat` in
  mountinfo), which have no links and whose owner and modes are the
  mount's options.
- The store's README.txt is the tool's own text, true of both tools
  (bko-store's says the password is stored nowhere; a machine that backs
  itself up keeps it in `/var/lib/backotter`).  Whichever tool makes the
  store writes it, once.
- backups.txt is bko-store's `backups-txt`, byte for byte, from the same
  `snapshots --json`, each line with its snapshot's own hostname and the
  tags bko-store shows (`excluded:`, `left-empty:`, `partial:`,
  `degraded:`; bko-store counts a checked one with `partial:` apart, in
  `checked_partial`).  The machine's README.txt is written only once a
  checked snapshot exists (bko-store's scan takes a README.txt to mean
  one, `finished`): its `Machine: HOST, OS` line (what the scan shows), the
  checked and the newest snapshot, the disks (the dump's names, sizes,
  models, serials), what was excluded or left out, and the restore by
  hand as bko-stick-backup's, adapted: the store mounted by its file
  system's UUID, `luks-headers` and `--luks-header-dir` when headers were
  kept, `--key-file` with "the passphrase each volume had when that
  backup was made" (see "Secrets"), the recovery words when setup made
  them, and that the rescue may name the disks otherwise.
- Logs: a run's folder is `YYYYMMDD-HHMMSS` (UTC, bko-stick-backup's
  stamp; `-2`, `-3`, ... on a clash), 0700, in `/var/log/backotter` and
  in the store's `logs/`, where step 15 copies the run's folder (plain
  files 0600, folders 0700, links, devices and FIFOs left out).  Each
  run's folder holds a mark, `bko-backup.run`.  The newest 30 marked
  ones are kept in both (this spec said so of `/var/log/backotter` only;
  a daily timer would otherwise grow the store's without end), never the
  run's own folder pruned, whatever the clock says.  Folders without the
  mark are never pruned: a machine folder bko-stick-backup also writes
  keeps its runs, whose `layout.json` and `RESULT` are how
  bko-stick-restore finds the machine's disks.
  result.json is written to a new file, then renamed: whole, or not
  there.  One that can't be written, and old logs that can't be deleted,
  are noted with the reason; how the run ended doesn't change.
- The machine's README.txt carries bko-stick-backup's `Last backup:
  YYYYMMDD-HHMMSS (UTC)` line (the checked snapshot's time, and its
  backups.txt name), which bko-stick-restore shows as the newest backup.
- Proof: backup/tests/store_files.rs (backups.txt line for line against
  `bko-store backups-txt`; bko-store's own scanner, `store_machines`,
  and `machine-info` reading a store this wrote; a store `bko-store
  store-init` made taken as it is) and store_scan.rs, run by
  store-scan.sh: ext4 on a partitioned loop device, mounted in a mount
  namespace of its own, a store around a real rustic-bko repository (two
  backups with system.json, one checked), found by `bko-store scan
  --no-mount --json` and by the real bko-rescue on a pty
  (rescue_found.py): its found list's row, the password opening the
  repository, Which backup? listing the machine's backups.  `--no-mount`
  (a wrapper adds it for bko-rescue) so a shared host's other disks are
  never mounted.  Then, as root in that namespace, `Machine::pin`: the
  test user's machine folder refused, and a write through the pinned
  path landing in the machine's folder after `backotter/` was moved
  aside and replaced by a link.

*Built (the drive by its file system, 2026-12-22, the user's fix for
BB10's proof's finding 1: backup/src/system.rs `Drive`,
`Repository::Drive`; backup/src/drive.rs; run/mod.rs's step 1 and 9;
setup's step 4; bko-holt's stick.rs passes it on; rescue/src/app/drive.rs,
stick.rs, scan.rs, `Step::Drive` in app/mod.rs).*  Where this spec left
it open:
- The hints: the label is udev's `ID_FS_LABEL_ENC` with its escapes
  undone (the label as lsblk's `LABEL` shows it), else `ID_FS_LABEL`; the
  serial as lsblk's `SERIAL` picks it, the whole disk's `ID_SCSI_SERIAL`,
  else `ID_SERIAL_SHORT`, else `ID_SERIAL` (review, 2026-12-22: on a USB
  bridge the first two differ), else the partition's the same way, else
  sysfs's `device/serial`; the type udev's `ID_FS_TYPE`, else the mount's
  by lsblk's name for it (`ntfs3` is `ntfs`, `msdos` `vfat`).  Each is null when it can't be told (a file system on
  device mapper or md names no disk's serial).  A run says once, before
  the backup, how system.json names the drive; setup says it after the
  drive is mounted, and names the repository by its path on the drive.
- bko-holt passes `repository.drive` on in the stick document's row
  (holt-json.md), each member a string or null, one over `FIELD_MAX`
  making the row `unreadable`; a settings.json `repository_url` override
  replaces the whole `repository`, the drive with it.  bko-rescue could
  not do without it: it reads the stick only through bko-holt (D11), and
  `stick --json` passed `kind` and `url` alone.
- bko-rescue: a machine whose row has a drive can be chosen without a URL
  (one whose drive isn't usable, a UUID of other than letters, digits and
  `-`, or a path that isn't plain names from the top, is taken as having
  none).  Chosen, it goes to a step of its own before the password:
  `bko-store scan` (once a session, as Type a location runs it: every file
  system read-only, no replay, under `/run/bko-store/<tty>`), then the
  stores whose file system has the UUID, as the scan names each store's
  (lsblk's `UUID`, so any member of a multi-device btrfs; a scan from
  before 2026-12-22 named none, and then the store whose device
  `/dev/disk/by-uuid/UUID` names, both sides' links resolved), else, with
  no store, skipped file system or link with the UUID, the one store
  whose label and disk serial are the drive's (each hint it has, and the
  type when both name one; compared as bko-store cleans them, white
  space squeezed and at most 64 characters, a type's other names taken
  as one).  The store must list the machine's repository at `path`.
  Two file systems with the UUID (a dd copy or offsite clone plugged in
  beside it, the same repository ID) are never chosen between: when
  more than one holds the repository, or one does and another with the
  UUID couldn't be read (the scan's `skipped`, now with each one's UUID:
  an XFS copy the kernel refuses, a btrfs copy, which the scan tells from
  another member by its device UUID, `UUID_SUB`, and skips as a copy),
  "The backup drive" lists them and asks for all but one to be unplugged
  (review, 2026-12-22).  Found:
  on to the password, which says the disk, the repository's ID checked
  against the stick's as for any other.  It says the drive is "read
  without being changed" only when its mount is read-only: the scan's
  own, or one it reused that mountinfo says is (the store's new
  `read_only`); a drive mounted read-write before (from the shell) is
  said to be, as bko-rescue only reads it but can't promise more.  A
  drive found by its hints says so: its UUID isn't the one the stick
  names, so it may be a copy or a drive formatted since; Back from it is Machine, and
  `bko-store release --keep` keeps that mount for the restore (a release
that keeps another, a target chosen since, forgets where the drive was,
so it is looked for again).  Not
  found: "The backup drive" says it isn't plugged in or can't be read
  (plug it in, Look again: the scan's mounts released and looked for
  anew), or that it is plugged in but locked (its `luks_uuid` in
  `/dev/disk/by-uuid`, its file system not here) and how to unlock it for
  reading from the shell, or that it is plugged in but the backups aren't on it, or that
  it is plugged in but couldn't be mounted read-only (the scan's reason),
  or that it and copies of it are plugged in, or that several drives fit
  the hints, or that the stick has no bko-store; with Type a location,
  the shell and Back.  A UUID that is here (a store, a skipped file
  system or the link, the LUKS container's too) is taken as the drive: the
  hints are never tried past it.
- Older system.json files, with bko-backup's own
  `/run/bko-backup/target/...` path, still load: no drive, read as an
  absolute path as before, the password then finding "no backups at that
  address", whose help offers Type a location.  A stick whose image's
  bko-holt is from before this passes no drive on, so its bko-rescue
  shows the machine as one whose backups' address isn't usable; Type a
  location finds the drive there.  The stick write doesn't warn of such
  an image (the marker's `holt_features` name no such feature).
- Restore output: unchanged (only how the repository is found).
- Tests: system.rs (the document, its refusals, bko-store's form kept for
  the proof tool), drive.rs (sysfs and udev trees), tests/bko_store.rs
  (the two intended differences from bko-store), tests/run_whole.rs (the
  snapshot's system.json and bko-holt's row for bko-rescue);
  holt/src/stick.rs (`a_local_repositorys_drive_is_passed_on`);
  rescue/src/app/drive.rs (by UUID, a mapper name, by the hints, several,
  none; the scan's UUID, copies, unreadable, the hints cleaned),
  scan.rs (a store's UUID and read-only, the skipped list), stick.rs (the
  row read, refusals, the old path), app/tests/found.rs (found by UUID and
  opened read-only, asked for then found by its label after Look again,
  here without the backups, Back, no bko-store, the old private path as
  before, a copy beside it, unreadable, found by its hints or mounted
  read-write; locked, then unlocked in the shell and found; goldens
  `app-drive-missing`, `app-drive-maybe-locked`, `app-drive-locked`,
  `app-drive-unlocked`, `app-password-drive`);
  testvm/test2/tests/test_stick_backup_store.py (the scan's UUID and
  read-only, a btrfs copy skipped, mountinfo's read-only);
  testvm/rescue/holt_schema.py checks `repository.drive`'s shape.
- QEMU proof (2026-12-22, cinqcent; debian12, throwaway overlays; run
  fix1c PASS; BB10's live phase with an 8 GiB ext4 target; static
  bko-backup, bko-holt and bko-rescue of 6818fedb, rustic-bko .10).  The
  test IMG `dev.20261217.2dd7d12` predates the fix, so each stick boot
  bound this branch's bko-rescue, bko-holt and bko-store over the image's
  in the live system (sha256 checked; the image itself unchanged).  Each
  drive a qcow2 overlay over the run's target (`snapshot=off`, virtio
  serial), so a guest write lands on the host; each drive's sha256 read
  through the page cache and with `O_DIRECT` before bko-rescue starts
  and again after it is hung up, its kept mount removed, `sync` and the
  caches dropped; then the overlay's own bytes on the host.  Run 2's
  system.json (snapshot and stick, byte for byte) names the repository
  as `{"kind":"local","url":null,"drive":{uuid,label "bkotarget",serial
  null,fstype "ext4",path}}` and the stick's bko-holt passes it on.
  Found: the machine chosen, bko-rescue goes to the password with "on
  8.59 GB disk, read without being changed", the repository under
  `/run/bko-store/vda`; the password opens it; Which backup? lists both
  backups with the newest chosen.  No drive: "The backup drive" (not
  plugged in, Look again, Type a location, Shell, Back); Back is Which
  machine is this? again.  Two drives, the same label and each with a
  copy of the repository at the same path, other UUIDs: the UUID's chosen,
  not a guess by the hints.  The target and a block copy (one UUID):
  "The backup drive" lists both and asks for all but one to be unplugged.
  The stick's copy rewritten on the host (mtools) to the format from
  before, the private path, its `.sha256` matching: bko-holt's row is
  `ok` with that `url`, and bko-rescue goes straight to the password and
  then "no backups at that address", as before.  An ext4 target cut off
  while mounted read-write after a write (`needs_recovery`): found and
  listed as above (`ro,noload`), and the journal is still unreplayed
  afterwards, the overlay file's sha256 and its own bytes the same
  before and after the boot.  While the kept mount was there, the
  superblock's first MiB read differently through the page cache (the
  mounted file system's own copy in memory); `O_DIRECT` and, after the
  unmount, the page cache read the bytes from before.  For every case the
  drives' sums were the same before and after and the overlays held 0
  bytes the guest wrote.  Nothing ran on once bko-rescue was hung up.  It
  keeps the chosen drive's read-only mount (`bko-store release --keep`,
  for a restore it started) and releases the rest.  Not run: Look again after
  plugging the drive in (no hotplug here; app/tests/found.rs covers it),
  a REST target (unchanged), a stick image with the fix built in.

## Stick update

After a pass, if a stick is plugged in (`--no-stick` skips it):

1. Find it by stick-config.md's five conditions: the marker
   `/.disk/backotter.json` on partition 1's ISO9660 (mounted read-only,
   `nosuid,nodev,noexec`, in the namespace); the config partition's number,
   size, FAT label and serial, and `stick.json`'s `image_id`; nothing on
   the disk in use; removable or USB, else `--allow-fixed-disk /dev/X`;
   exactly one, else list them and need `--stick`.  A marker with no
   config partition: "written with a file-copying tool, write the image
   raw".  None found: nothing said beyond one line.
2. Mount the config partition `flush,nosuid,nodev,noexec`; remove a
   leftover `system.json.new`; fill `Room` (reports included, never
   removed); call `stick_write`; follow `write_steps`; remount read-only
   and check the sha256 (stick-config.md, "How it writes", "Room").
3. Say `schema_warnings`, the ZFS features against the marker, a newer
   kernel series than the stick's, bcachefs with Secure Boot on: warnings,
   it still writes.
4. `stick.json`'s `stick_id` set to a new UUID on its first write;
   `/var/lib/backotter/sticks.json` records each stick written (id, time,
   `sequence`) for `status`.  `settings.json` is never written.

A failed stick write doesn't change the backup's result; `status` says the
stick is behind.  `bko-backup stick` writes it later.

*Built (BB10: backup/src/stick/ (find.rs the five conditions, write.rs
`Room`, `stick_write` and `write_steps` carried out, good.rs the
warnings past `schema_warnings`, cmd.rs `bko-backup stick`, `stick
repair` and the run's steps, live.rs the machine's mounts and tools,
fixture.rs a test machine's sticks), wired into run/mod.rs steps 6, 8
and 16; tests/stick_whole.rs, and tests/run_whole.rs's second run with
a stick plugged in.)*  Where this spec left it open:
- Finding: every whole disk in `/sys/block` with a `device` (loop, zram
  and the like only when `--allow-fixed-disk` names them); partition 1
  an ISO 9660 by udev's `ID_FS_TYPE` or its `CD001` at byte 32769, then
  mounted read-only at `/run/bko-backup/stick-iso` for the marker (only
  a plain file of at most 64 KiB in a real folder is read: a link, a FIFO
  or an error there makes the disk `unreadable`); a marker whose
  `platform` isn't `linux` refused (`not_linux`).  The
  config partition is read by bko-holt's FAT reader off its device,
  nothing mounted: serial (case aside), the boot sector's or the root
  directory's label, `stick.json` a `backotter-stick` of the marker's
  `image_id`; `stick_id` read only when it is a UUID.  In use: a
  partition or the disk in mountinfo (by device number or source)
  except under `/run/bko-backup` (the run's own target on a stick
  stays fine), a holder, swap, udev's `zfs_member`.  Mountinfo is the
  tool's namespace's and, when that isn't init's, the system's too
  (`/proc/1/mountinfo`, no exception there): the namespace is private
  from step 0, so a desktop's automount of a stick plugged in later
  shows only there.  USB: the sysfs
  path through `/usb`, or udev's `ID_BUS=usb`; removable: sysfs's
  `removable`.  `--stick ID` matches a `stick_id`, the disk's name,
  `/dev/NAME` or its serial (udev's `ID_SERIAL_SHORT`, else sysfs's);
  a refused stick named is said with its refusal.  Refusal codes:
  `not_linux`, `file_copied`, `repartitioned`, `reformatted`,
  `unreadable` (a stick refused so, or no stick passing and a disk's
  partition 1 or marker unreadable), `in_use`, `fixed_disk`,
  `stick_changed` (exit 3); none plugged in `no_stick` (4, `--stick`
  given or not); several `several_sticks`, a name that matches none of
  those plugged in `no_such_stick` (2).
- Looked for again (`find::again`) right before the config partition
  is mounted to write, before `stick repair`'s fsck and again right
  before its mkfs (a person may take minutes at the `YES` prompt, the
  repository minutes before `bko-backup stick` writes): the same disk
  (device number, serial, removable, USB), the same partition (device
  number, size), the same marker, every condition passed again with the
  same `stick_id` (at a write), and the partition opened `O_EXCL` and
  closed, its device node still that device number (no mount or holder
  in any namespace).  Else `stick_changed` or `in_use` (3), nothing
  written or formatted.  Once mounted, `stick.json` must be a
  `backotter-stick` of the marker's `image_id` with the stick's
  `stick_id` before anything is written (`stick_changed`).
- Writing: refused, nothing written, when the machine's folder holds a
  system.json naming another `machine.install_id`
  (`stick_other_machine`), or one of the same `repository_id` with a
  later `sequence` (`stick_newer`: another copy of the machine wrote
  it, or it is a backup no longer checked), its `.sha256` matching or
  not.  Nothing is written either when a system.json is there and can't be
  read (a disk error), as it may be one of these: `stick_write_failed`
  (exit 1), saying to remove it if it stays so.  One that isn't text or
  JSON is replaced.
  *Decided (user, 2026-12-22):* `bko-backup stick` refuses such a
  later copy too (exit 3, why said, the stick, `stick.json` and
  sticks.json as they were); its first build replaced it with the newest
  checked backup.  The tool can't tell a backup damaged, unchecked or
  forgotten since from another copy of the machine's newer one, and the
  latter must not be lost.  With step 8 this leaves a way out, which the
  refusal says: a run with the stick plugged in takes the `sequence` of a
  copy whose `.sha256` matches into its own, so its backup is later than
  the stick's and is written over it (the old one kept as
  `system.prev.json` until the next write, when there is room; nothing
  reads it).  So the refusal protects such a copy from `bko-backup stick`
  only: any run, a timer's too, replaces it, and the refusal says that
  (unplug the stick to keep it).  A run that does notes it in its result:
  a copy of this repository on the stick numbered above the state's
  `sequence` and those of the system.json files it read from the
  repository is a backup this machine doesn't know, and its number is
  said.  Whether a run should leave it alone: open question 23.  A copy whose `.sha256` is missing or wrong gives
  step 8 no number, so a run is refused as well until its own `sequence`
  passes the copy's; that copy is removed by hand
  (`backotter/machines/<install-id>/system.json`).  A run refused so
  says that, not "`bko-backup stick` writes it later".  Up to date, nothing
  written, is decided before the answer's removals: the stick holds
  these very bytes with a matching `.sha256`, or, when the whole file
  doesn't fit now, this backup's own copy without its layout (its
  `layout_left_out` as written); a good copy is never removed to write
  it again.  `Room`'s
  cluster is the boot sector's (bytes per sector times sectors per
  cluster), its free bytes statvfs's; `others` any other folder in
  `machines/` (case aside), `reports` the files named as bko-rescue
  names them (`bko-report-YYYYMMDD-HHMMSS[-UNREDACTED].txt`).
  `stick.json`'s `stick_id` is written (`.new`, fsynced, renamed, the
  renamed file fsynced, the folder fsynced) after every check and
  before the first step; a leftover `stick.json.new` is removed with
  `system.json.new`.  Each rename of the steps fsyncs the renamed file
  too: on Linux's vfat the new directory entry gets its start cluster
  and size only when the moved inode is written back, which a folder
  fsync doesn't do. a stop
  (the signal flag) is heeded only until then: once the steps begin
  they run to their end (`write_steps`' order is what makes a cut-off
  write safe).  `WriteSum` is written in place and fsynced (a cut-off
  one fails its check on the stick, as bko-rescue says).  Then
  unmounted, mounted again read-only, the bytes, the `.sha256` and
  `stick_id` checked, unmounted.  Mount options are bko-holt's
  (`flush,nosuid,nodev,noexec`; read-only `ro,nosuid,nodev,noexec`),
  at `/run/bko-backup/stick`.
- Warnings, said and the stick still written: `schema_warnings` (of
  the file written; since BB12 `rest_login_unsupported` too, when the
  repository's address names a user and the marker's `holt_features`
  lacks `repo_file`, or has no list: the stick can't log in to the
  server), `stick_room_short`, `zfs_features_unknown` (an
  entry of `requirements.zfs_features` not in the marker's
  `zfs.features`, every one when `zfs` is null), `kernel_newer` (a
  newer major.minor than the marker's `kernel`), `bcachefs_secure_boot`
  (a `type`/`fstype` of `bcachefs` anywhere in `layout`, and
  `os.secure_boot` true; a copy without its layout can't tell).
- The run: step 8 reads each passing stick's copy of this machine's
  system.json (sum-checked, its `machine.install_id` this machine's)
  for `layouts_since` (`stick_since`) and for `sequence` (an own
  system.json the run reads); a dry run says which stick it would
  write, or why none; step 16 writes after a pass (a partial one too:
  the snapshot is checked), to the one stick that passes, and never
  changes the result; its line is a note, and result.json's `stick` is
  the write's `{stick, stick_id, answer, sequence, warnings}` (null
  when none).  `--no-stick` skips all three.  Several sticks: none
  written, listed, `bko-backup stick --stick ID` named.
- `sticks.json`: one entry per `stick_id`, replaced at each write that
  leaves this machine's copy on it (`whole`, `without_layout`,
  `up_to_date`); `removed_old` leaves it as it was, so `status` keeps
  saying the stick is behind.
- `bko-backup stick`: the lock and the namespace as `check`; the stick
  found first (no stick: exit 4 before the repository is reached), then
  the repository opened as a dry run opens it.  Of the snapshots with no
  label and neither `bko-unchecked` nor `bko-damaged` (any host name: one
  repository per machine) it writes the system.json of this tool's own
  (tagged `bko-backup`) with the largest `sequence`, not the latest time
  (review, 2026-12-22: a clock that ran ahead at one run stamps it later
  than the backups after it, and a stick holding the last one was then
  refused as `stick_newer`, or given the older one).  Newest first, the
  search ends at the state's `sequence`, so as a rule one is read; it
  reads on when the stick's copy is later still, or when that number's
  backup isn't among them.  A bko-stick-backup snapshot is never written
  over this tool's, whenever made: it numbers its backups by the count of
  snapshots, which goes down as step 14 forgets some (25 beside 300).  Two
  exceptions: with none of this tool's the newest of another tool's is
  written, as before; and when the stick's copy is, byte for byte or
  without its layout, a checked snapshot's of another tool numbered above
  this tool's last, the stick is up to date.  A system.json that isn't
  there or can't be parsed is passed over, said.  The one chosen must
  name this machine's `machine.install_id` (exit 3
  `install_id_mismatch`).
- `stick repair`: the lock and the namespace; the stick's checks are
  the marker, partition N's size, not in use and removable or USB (a
  fixed disk is never repaired); `fsck.vfat -a`, then `fsck.vfat -n`
  (`fsck.fat`, `dosfsck` when that is missing); clean and the
  partition's identity right: done, and this machine's copy said (when
  it is set up): usable with its sequence, none, or not usable (missing,
  cut off, failing its `.sha256`: `bko-backup stick` writes it again).
  *Decided (user, 2026-12-22):* when `fsck.vfat -n` exits 0, the serial
  and label are the marker's and only `stick.json` is bad (missing, cut
  off, not a `backotter-stick`, or another image's), that file alone is
  written again, no `YES` asked: nothing is lost by it.  The stick is
  looked for again, the partition mounted, `stick.json.new` written and
  fsynced, renamed, the renamed file and the folder fsynced (as a write
  sets the `stick_id`: a power cut leaves the bad file or the new one),
  unmounted, and the partition's identity read again.  Its `stick_id` is
  kept when the bad file's could still be read, else null (the next write
  gives a new one).  The machines' system.json copies, their `.sha256`
  files, settings.json, reports and bin/ aren't touched.  When that write
  fails once mounted (no room, a bad sector) or doesn't read back, why is
  said (for no room, what may be deleted to keep the rest) and the `YES`
  prompt below follows, as for anything worse.  Not so when the new file
  is there but its folder's sync failed, nor when the unmount failed: exit
  1 `repair_failed`, and a second repair looks again.  With
  `backotter/` itself gone, or a folder in `stick.json`'s place, more
  than that file is damaged: as below.
  Else, at a terminal only, after `YES` (Ctrl-C there ends the program,
  as at setup's prompts; the stop flag is checked after it), the stick
  looked for again: `mkfs.vfat -F 16 -n LABEL -i SERIAL` (the marker's), then
  `backotter/machines/`, `stick.json` (its `stick_id` kept when the old
  `stick.json` could still be read, whatever else was wrong, else
  null), and the shipped `settings.json` and `README.txt`
  (stick/config-partition/, built in), then checked as a write checks
  it.  Every other file on the partition goes, said (bin/ too:
  bko-stick-backup's).  No terminal or no `YES`: exit 3
  `not_confirmed`, nothing formatted.
- Left out: setup's adoption of a stick's `root-<uuid>` (open question
  18).  The unit tests are a test machine's sysfs, udev and mount table
  over real FAT16 images, read back by bko-holt's `stick` document and
  `copy_layout` as bko-rescue reads them; the QEMU proof below adds the
  stick cases of "Testing".
- QEMU proof (2026-12-22, cinqcent; debian12, throwaway overlays; static
  bko-backup 972f43ef and a bko-holt built from this branch in the
  bundle, rustic-bko .10; the sticks qcow2 overlays over the test IMG
  `dev.20261217.2dd7d12`, on QEMU's xHCI as removable `usb-storage`
  disks; run bb10g PASS, 124 checks).  Setup records no stick and writes
  nothing to it; a dry run names the stick it would write; run 1 writes
  it whole (stick.json's `stick_id` set, sticks.json's entry), run 2
  again (system.prev.json run 1's, both `.sha256` matching, no `.new`);
  `bko-backup stick` says up to date, `status` not behind.  The guest
  off, the stick's image read on the host (mtools): its system.json byte
  for byte snapshot 2's `/.bko-holt/system.json`, its `layout` equal to
  `snapshot-layout`'s; the stick boots (this branch's
  `stick/boot-test.py uefi`, all 61 checks, config-partition and
  config-rw among them); booted again with the target disk, its own
  `bko-holt stick --json` reads the machine (state ok, sequence 2) and
  its bko-rescue offers it at "Which machine is this?"; then snapshot 2
  restored by `bko-holt load` from its own layout and judged against the
  source recorded offline (0 differences but the boot stage's, boots,
  dumps agree).  Under `--snapshot`, sticks B, C and D: no stick (a run
  passes, one line; a dry run says so; `stick` exits 4 before the
  repository); two sticks (none written, listed; `stick` exits 2;
  `--stick SERIAL` writes that one only); SIGKILL (strace's injection)
  in each of the eleven syscalls of the write steps, from `system.json.new`'s
  open to the folder's fsync: nothing left mounted, locked or running,
  `stick repair` exit 0 with the copy's state, `bko-backup stick` then
  writes the newest checked backup, and each cut-off state read by a
  booted stick's bko-holt takes the old copy up to the first rename, no
  copy from it until the new `.sha256` is written (missing, then
  `checksum_missing`), the new one after; another machine's folder kept
  byte for byte; this machine's folder holding another machine's
  system.json (`stick_other_machine`: the run writes nothing, `stick`
  exits 3); a later copy without its `.sha256` (`stick_newer` in a run,
  replaced by `stick`, said: refused by both since 2026-12-22, below);
  room for the body only (`without_layout`, `layout_left_out`
  `stick_full`, `stick_room_short`); room for nothing, the old copy's
  `.sha256` emptied (`removed_old`, sticks.json as it was, `status`
  behind); repair of a lost cluster (`fsck.vfat -a`), of a wrong label
  (no terminal or `no`: exit 3, nothing formatted; `YES`: made again,
  `stick_id` kept, the next run writes it), of a zeroed boot sector
  (`YES`: `stick_id` null, the next run gives a new one). After every
  call: nothing mounted, no lock held, no bko or strace process.
  Found, not changed here (each needs the user): the stick's system.json
  names a local repository by `/run/bko-backup/target/...`, the path in
  bko-backup's own namespace, so bko-rescue on the stick takes the
  password and then finds "no backups at that address" (with the target
  mounted read-only at that path by hand it lists the backups; fixed
  2026-12-22 as the user approved: the drive by its file system,
  "Targets and repository layout"); a
  readable later copy with a matching `.sha256` is taken into the run's
  `sequence` at step 8 (999 on the stick: the run writes 1000), so
  `stick_newer` comes, in a run, only from a copy step 8 skips (kept so,
  2026-12-22: "Writing", above); and between the
  first rename and the new `.sha256` the stick has no copy bko-holt
  reads, system.prev.json being written but never read.
- QEMU proof of the repair of `stick.json` alone and of `stick`'s
  `stick_newer` (2026-12-22, chopin; as the proof above: debian12, static
  bko-backup d1414907, rustic-bko .10, a stick over the same test IMG;
  run dec4 PASS, BB11's "One complete per period" proof the same run).
  `stick.json` garbage, empty, missing, cut off at 40 bytes, or another
  image's, everything else whole, no terminal: `stick repair` exits 0,
  every other file byte for byte with its time, no `mkfs.vfat` run, the
  data clusters that changed `backotter/`'s own and the new file's only;
  the `stick_id` kept where it could be read, else null, and
  `bko-backup stick` then gives a new one and says the stick is up to
  date.  With a lost cluster too the same, `fsck.vfat -a` having saved
  the cluster as `FSCK0000.REC`.  On a full partition: why is said, exit
  3 `not_confirmed`, nothing changed.  SIGKILL (strace's injection) in
  each of the nine calls from the unlink of `stick.json.new` to the
  read-back after the unmount: nothing left mounted, locked or running;
  `stick.json` the bad one up to the rename, the new one after it, never
  part of one or none; every other file as it was; a second repair exits
  0 with `stick.json` right.  A booted stick's own bko-holt reads each
  such state: up to the rename `damaged`, as before the repair, after it
  ok with this machine's copy.  (A SIGKILL isn't a power cut: what the
  kernel had yet to write is written.  That order is unit-tested over the
  simulated stick.)
  A later copy of the same repository on the stick: `bko-backup stick`
  exits 3 `stick_newer`, the partition's clusters, FATs and root folder
  and sticks.json unchanged, for a real one (the last run's, its snapshot
  tagged `bko-unchecked` since; the tag off again: up to date), for a
  hand-made `sequence` 9999 with a matching `.sha256` and without.  A run
  with the one without passes and doesn't write the stick; a run with a
  matching 999 there writes 1000 over it and notes it (open question 23).
  The first proof's fault cases (no stick, several, SIGKILL in each write
  step, others' folders, room, repairs) run again with this bko-backup:
  bb10h PASS, 84 checks.

## Restore path

Nothing new to restore: bko-rescue restores these snapshots as it restores
bko-stick-backup's (snapshot of `/`, own system.json, headers,
`snapshot_root`, `bko-unchecked`), from the stick's system.json (a local
drive found by its file system, "Targets and repository layout"), a local
store its scan finds, or a typed REST address (with a login, its
password typed at bko-rescue: BB12).  README.txt on a local store has the commands by hand, as
bko-stick-backup writes them.  A restored machine has `/var/lib/backotter`
back and goes on backing up into the same repository; `sequence` and
`layouts_since` take the larger and the earliest (above), so the older
state file does no harm.

## Distro special cases

Supported in v1: every system `bko-holt dump` supports (dump's own gate and
refusals apply), less the table below, on partitions, md RAID, LUKS1/2,
LVM (thin too), btrfs, ZFS, ext2/3/4, XFS, F2FS, JFS, NILFS2, bcachefs
(live), vfat ESPs; hint mounts for file systems the system doesn't mount
(inactive ZFS boot environments, an unmounted ESP); Solus's ESP;
automounted ESPs.  Snapper and booster need no hold: their btrfs is
snapshotted.  A boot loader helper that rewrites the ESP or `/boot` during
the run (CachyOS's limine-snapper-sync does on every snapper snapshot) is
caught by the boot file system rule, which fails that run (open question
20).

Refused in v1, by name, each a later step (the BackShot1 logic to port is
in bs1-backup and bs1-common, and in each OS's design doc):

| System | Told by | Why refused until ported |
|---|---|---|
| ostree (Fedora Atomic, Bazzite, ...) | `/run/ostree-booted`, not deepin | tree from `backup_sources`; staged deployments; `/boot/loader` checks |
| ABRoot (Vanilla OS) | the dump's ABRoot section | other root and init LV, pending upgrade checks |
| SteamOS 3 | `ID=steamos`, root on `rootfs-[AB]` | other slot, atomupd and rauc state |
| systemd-sysupdate (GNOME OS) | `IMAGE_VERSION` and `*.transfer` | raw /usr slots and verity partitions (`rawpart-stage`) |
| deepin 25 immutable | the dump's deepin section | its layers and cleanup job; ostree fsck |
| Puppy, EasyOS | PUPSTATE, DISTRO_SPECS | save layer, `/run` on disk |
| Proxmox with proxmox-boot-tool | `/etc/kernel/proxmox-boot-uuids` | ESPs checked not backed up; pmxcfs `config.db` |
| TrueNAS | the dump's `boot.truenas` | middleware database; ESPs checked |
| raw volumes (Qubes, Nobara's reserve) | layout's `raw_volume` | stream and merge, not ported |
| Ubuntu Core | the dump's snapcore section | no classic install path for the bundle |
| NixOS | `ID=nixos` | `/etc/systemd/system` comes from the store, `/usr/local/sbin` isn't on PATH: needs a NixOS module |
| Guix System | `ID=guix` | Shepherd and mcron, no systemd units or `/etc/cron.d`: needs a Guix service |
| a container | `systemd-detect-virt --container` | not a machine |

Also refused: a file system on an internal disk the tree doesn't cover, or
whose mount point isn't UTF-8 (the dump can't name it, so a restore would
put its files elsewhere), and setup didn't leave out; one on several
internal disks that aren't all recorded; a ZFS dataset whose key isn't
loaded; a token-only LUKS volume; a target on a recorded disk; a root not
on a recorded disk.

*Built (BB5, backup/src/tree/ (plan, coverage, others, facts, build,
prepare), special.rs, sweep.rs, tool.rs; nothing calls them until BB6;
the test-only `bko-backup-proof`, Cargo feature `proof`, never shipped,
runs them through a real backup for the QEMU proof; root test
tests/tree_root.rs).*  Where this spec left it open:
- A `canmount=noauto` dataset nothing mounts (F16's second case) is
  refused, not read from its snapshot: bko-holt load mounts only the
  `noauto` datasets the dump saw mounted, so its files would come back
  into its parent's directory, under a dataset left empty.  Reading it
  needs a dump and load change (holt, the user's call).  The dump's own
  hints (an inactive ZFS boot environment's) are read as before; a
  `canmount=on` dataset nothing mounts, its key loaded, is mounted
  read-only for the run and said.  While that mount lasts the system
  can't mount the dataset read-write (one superblock per dataset: EBUSY),
  so BB8 reads it from its snapshot (`DS@bko-backup-<stamp>`) instead, as
  this spec says.
- A `mountpoint=legacy` dataset nothing mounts (fstab's `noauto` or
  `nofail`, a stopped unit, Docker's zfs driver's layers) is said, not in
  the backup (grouped, five named), not refused: refusing it would refuse
  every machine with Docker on ZFS (the user's call).  So is one with more
  than 1 MiB in it and no mount point (a backup received from elsewhere).
- Coverage counts every device the dump probed as a file system (not
  bs1-common's list of types), through every stack; a file system another
  device of which is covered is covered only for a multi-device btrfs or
  bcachefs, each device its own (a copy with the same UUID, a mirrored
  ESP or a cloned ext4, isn't); a btrfs's seed device, which has a UUID of
  its own, is one of the btrfs built on it (`storage.btrfs`'s `seeds`), so
  it is covered with that one, and what a setup from before said of it
  takes nothing out; one with nothing covered built on it is asked about
  like any other (QA 66).  Load asks before it leaves such a seed empty,
  which setup and each run say, and refuses one that fstab or the boot
  configuration names, at which setup stops; a
  mounted file system every mount of which
  is under another file system's at the same path is refused; a LUKS
  container, md member or LVM physical volume nothing is open on is
  refused (its file systems were never probed), but not a PV of an open VG
  that no LV is on (`vgextend` just added it, or it has only a thin pool's
  spare): nothing is in it, and leaving it out would leave out an LV made
  on it later; a btrfs subvolume no mount
  reaches is refused (`uncovered_subvol`), except one holding subvolumes
  that are reached (openSUSE's `@`), Timeshift's snapshots (load doesn't
  make them) and `/.bko-backup-snap`.  Setup's left-out list is honoured
  on the recorded disks too (by UUID or PARTUUID, with what is open on
  it, a dataset and those under it, or a pool by GUID): a mounted one is
  taken out of the tree, every one said in the result.
- Other disks: USB and SD disks count as removable; a disk fstab names
  without `nofail` (or `noauto`) is internal whatever sysfs says; a mounted
  file system on a removable disk is said, not in the backup.  fstab and
  the mount table are read as bko-holt reads them (a byte that isn't UTF-8
  is U+FFFD); an fstab that is there and can't be read fails the run.
- Automounts are walked into before the namespace is entered (a private
  namespace never sees a mount an automount makes later): `/boot`, `/efi`,
  `/boot/efi` and fstab's `x-systemd.automount` entries of local disk
  types (never network ones or `_netdev`), each by a child stopped after
  120 s.  Solus's ESP is mounted by `clr-boot-manager mount-boot` inside
  the namespace, then remounted read-only (a FAT mounted read-write is
  marked dirty on disk while it is).
- A mount point that is there and isn't empty: for a hint's source or a
  dataset nothing mounts (whose directory the running system shows) it is
  refused (`tree_hidden`); for a live source (whose mount hides them on the
  running system too) the entries are said.
- A source whose mount point the tree hasn't (`/run/bko-be/NAME` under
  the root file system's `/run`) gets the deepest existing directory
  staged: it may hold only directories on its source (Void's root file
  system tarball leaves an empty `run/lock` there; at most 256; a file,
  link or device in it is refused), a read-only tmpfs over it in the
  tree, those directories made again in it, and the source directory's
  own metadata and each copied one's put on them with load's
  `rootmeta::apply`.  The directories of a file system are staged as soon
  as it is in the tree, the highest first, before anything is mounted
  under it: a stage made later would hide what is mounted there, and take
  its files for the directory's.  Each copied directory is held from then
  on, so its metadata goes on it and not on what is mounted on it.  (BB5's QEMU proof: void-zbm-enc's inactive boot
  environment was refused while an empty directory was.)
- Any user can mount a FUSE file system on a directory of any name.  So
  where the tree's lines and refusals name a path, a mount's source or
  type, or a label, its control characters are written out (`\n`,
  `\u{1b}`; `tree::printable`), and the run says any other control
  character as a space (`Report::say`).
- A live source must be its file system's root (a btrfs subvolume's own),
  else refused: a bind of one directory would be backed up as the whole.
  Each bind is checked in the mount table (device, root, read-only).
- Hint commands run `bko-holt ro-mount`/`xfs-mount` from the bundle
  without `--archiver`: those subcommands run no archiver and take none.
- A system whose tree has no `/` (Tiny Hat, Ubuntu Core) is refused
  (`no_root`).
- The sweep's names: ZFS `@bko-backup-<stamp>`, LVs `bko-backup-<stamp>`
  tagged `bko-backup` with an origin, btrfs
  `/.bko-backup-snap/<stamp>/<subvolid>` subvolumes; `<stamp>` a run's
  log stamp (`YYYYMMDD-HHMMSS[-N]`); BB8 makes them with `sweep::snap_name`,
  and makes `/.bko-backup-snap` and each `<stamp>` root's, not writable by
  group or others: the sweep leaves any other alone, walks them by held
  descriptors and deletes each subvolume by its name in its held folder
  (`BTRFS_IOC_SNAP_DESTROY`).  It also removes what a killed `bko-holt
  ro-mount` left (a hint's timeout, the run killed): a device-mapper
  snapshot `bko-holt-<pid>-<tag>` whose bko-holt is gone and that nothing
  has open, a loop device on its `/run/bko-holt/...cow`, the file.

## Testing

- **Unit** (`testvm/holt-warm test TAG` for the bko-holt side; the
  bko-backup crate's own `cargo test`): argv builders (never a password,
  never `-r`, never `-x`, excludes with T, `--archiver` on every bko-holt
  call), system.json's shared fields against bko-store's output on the
  same inputs, `dump_layout`'s bytes equal to `bko-holt dump`'s on one
  sysroot, `sequence` and `layouts_since` rules, the capture table, the
  layout comparison (volatile fields ignored), the LUKS keyslot test
  (tokens of each kind, `systemd-recovery`), the forget selection over a
  series of mixed checked and unchecked days, config and state parsing,
  stick finding against fixture sysfs trees.
- **QEMU** (`testvm/realworld/bko-backup-qemu.py`, through `pick-host` and
  `cmp-run.sh --reserve`): the bundle copied into each guest, `setup
  --answers FILE`, a run, then a restore by `bko-holt load` from the
  snapshot's own layout, compared by fsmeta/judge (0 unexpected), booted.
  Guests: a plain ext4 one, `ubuntu26-luks`, `rocky10-lvm` (classic LVM
  snapshot), a new thin-LVM guest (BB8a), `fedora44` (btrfs), a btrfs
  guest with root at subvolid 5 and a swap file in a subvolume,
  `leap16` (snapper), `ubuntu26-zfs`, `debian13-stack`, `void-zbm-enc`
  (inactive BE by hint), `solus49`.  Targets: a second virtual disk, and
  a rest-server on the host, with and without a login.
  *Built so far:* the proofs of BB5 to BB7, by HoltTest1's round trip:
  testvm/bko-backup-proof/ (its README.md says what each proves and how to
  run one).
- **Planted faults** (the proof that the checks bite; each must end as
  stated, nothing left mounted or snapshotted, no hook left pending):

  | # | Fault | Must end |
  |---|---|---|
  | F1 | a writer appending checksummed records to a file during the backup, on btrfs, ZFS, LVM and plain ext4 | restored file's records all valid on the three snapshot kinds; ext4 reported `live` |
  | F2 | a pack corrupted after the backup, before the read-back (test hook) | exit 6, snapshot `bko-unchecked`, stick not written; the next run exits 6; `check --repair` then a run: checked |
  | F3 | the added system.json swapped after the backup (hook) | byte compare fails, exit 1, unchecked |
  | F4 | SIGKILL during the read-back, then a run | first snapshot stays unchecked; leftovers swept; second run checked |
  | F5 | `lvcreate` of a new LV between dump and snapshots | exit 1 at step 6, nothing saved |
  | F6 | a classic LVM snapshot too small for the writes | exit 1, overflow named |
  | F7 | an ext4 on a recorded disk nothing mounts | exit 3 naming it; after setup leaves it out, said |
  | F8 | dpkg holding its lock | exit 4; the next run passes |
  | F9 | a `pre` hook exiting 1 | exit 1 before any snapshot; earlier hooks' `post` ran |
  | F10 | a target drive unplugged | exit 4, said in one line |
  | F11 | `/proc/*/cmdline` and every log grepped for both passwords (and the REST login) during and after a run | none found |
  | F12 | a snapper timeline snapshot made during the backup (leap16: no ESP helper) | run passes; the restored subvolume list is the dump's |
  | F13 | a writer filling a thin pool during the backup; a ZFS dataset near its `quota` | the live system takes no write error; the run stops at the ceiling (thin) or reads live (quota), as stated |
  | F14 | a LUKS2 volume whose only keyslot a `systemd-tpm2` token holds (swtpm) | setup and run exit 3 naming it |
  | F15 | a second disk mounted at `/srv` after setup | exit 3 naming it; after setup leaves it out, checked and said |
  | F16 | an encrypted ZFS dataset with its key unloaded; a `canmount=noauto` one | the first exit 3 naming it; the second read from its snapshot, restored whole |
  | F17 | SIGTERM while a lock-style `pre` hook holds; SIGKILL then a run | `post` ran on SIGTERM; after SIGKILL the next run runs it first |
  | F18 | a repository whose newest snapshot names another install ID | setup and run exit 3 |

- **Fidelity proof** (BB8): per snapshot kind, a backup by snapshot and a
  backup by live read of the same quiet guest restore to trees fsmeta
  judges identical.
- **Stick**: the stick tests of stick-config.md (marker, room answers,
  write steps, repair) with a QEMU stick image attached as USB.
- **BackShot1 switch** (BB15, after BB12: BackShot1's REST server has a
  login): phase 1 keeps its preflight, holds, baseline and drive keys,
  and replaces its tree, backup, raw partition and raw volume steps with
  `bko-backup setup --answers FILE` (before the baseline, so the state it
  writes is in it) and `bko-backup run --json` into `BACKUP_REPO/RUN`, a
  fresh repository per run as now (backup-store.md's BackShot1 decision
  stands).  `runs/RUN/layout.json` then comes from `snapshot-layout`, and
  bs1-restore restores `--as-path /` snapshots.  BackShot1's header
  "changes nothing on the internal disk" becomes "changes only
  `/var/lib/backotter` and makes snapshots it removes".  Systems refused
  in v1 (NixOS and Guix included) keep the old phase 1 until their step
  lands.  First on one testbed with the user's say-so, then BackShot1All.

## Build steps

Estimates are a High-effort agent's working days, review included.

| Step | Deliverable | Proof | Est. |
|---|---|---|---|
| BB0 | bko-holt: `dump_layout` (the dump pipeline of main.rs as one library function, used by `bko-holt dump` too); `pub` what bko-backup needs | `bko-holt dump` output unchanged; unit tests | 0.5 |
| BB1 | crate `backup/`, `[[bin]] bko-backup`, config and state files, install ID, lock, namespace, `--version --json`, exit codes | unit tests; clippy clean | 0.5 |
| BB2 | rustic-bko driver: init, `cat config`, snapshots, backup (add-file, as-path, tags, globs, strict exit), check, tag, forget by ID, prune, key add, dump; empty `-P`; repository by env; REST probe; stderr redaction | unit tests on argv and parsing; a local round trip against the bundled rustic-bko | 1 |
| BB2b | rustic-bko fork (open question 4): read in full the packs a snapshot adds over its parent, a subset of the rest; `+backotter.N`, `cargo update -p rustic_core` | fork tests; a round trip | 1.5 |
| BB2c | rustic-bko fork (open question 4, approved 2026-12-16): `check --read-data-pack` / `--read-data-packs-from`, exactly the named packs read, an absent one an error; driver `check_packs` (the snapshots whose trees are checked named, never none), `added_packs`, `PackTrouble::NotIndexed` (not damage), `list_packs` failing on a line it can't read | fork tests; a round trip with a real prune that repacks, a damaged written pack planted, a pack the prune only marked for deletion named (`NotIndexed`) | 0.5 |
| BB3 | system.json, `snapshot_root`, `sequence`, `layouts_since` (port of bko-store `system-json`, `root_meta`, `layouts_since`) | shared fields equal to bko-store's on fixtures, differences listed | 1 |
| BB4 | local store files (store.json, README.txt, backups.txt, logs) | bko-store `scan --json` and bko-rescue's scan find the store | 0.5 |
| BB5 | the live tree: binds from `backup_sources`, hint mounts, coverage (file systems, ZFS datasets, left-out list), unhinted checks, automounts, Solus, sweep | QEMU plain, LUKS, LVM, btrfs, ZFS guests restored, judge 0 unexpected (all `live`); F7, F15, F16 | 2.5 |
| BB6 | the run sequence: dump, headers, LUKS keyslot rule, install-ID check, backup, read-backs, tag rules, result, partial, busy and defer, damaged repository and `check --repair` | F2, F3, F4, F8, F10, F11, F14, F18 | 1.5 |
| BB7 | `setup` (answers file, disks and left-out list, adoption, keyboard as XKB, LUKS listing), `status`, recovery key, hint, timer or cron checked live, bundle install | QEMU setup by answers file; the recovery words open the repository through `bko-holt recovery-words` | 1.5 |
| BB7b | bko-rescue: the keyboard offer takes `at_setup` first, then `canonical` | rescue unit tests | 0.5 |
| BB8 | snapshots: btrfs (subvolid-5 root, swap files), ZFS (quota), LVM (thin watch); room checks; capture table; the layout comparisons | fidelity proof per kind; F1, F5, F6, F12, F13 | 3.5 |
| BB8a | a thin-LVM QEMU guest built and published (Chopin publishes) | GuestTest2 PASS | 1 |
| BB9 | hooks (`covers`, post on every exit path, pending posts), database warning | F9, F17; a PostgreSQL guest with a `pg_dumpall` hook | 1 |
| BB10 | stick: find, `stick_write`, `write_steps`, checks, `bko-backup stick`, `stick repair` | QEMU stick cases; bko-rescue reads the written system.json | 2 |
| BB11 | forget and prune: the keep policy computed over checked snapshots, forget by ID; `read-all`, `read-packs` and the `bko-read-owed` tag around a prune, no prune while a read is owed, the whole read naming every snapshot not `bko-damaged` (Run steps 11 and 14) | unit series of mixed days; unchecked and `bko-read-owed` snapshots survive every forget (QEMU); a run stopped at each point of step 14, the next run's read as step 14 says; a `bko-damaged` snapshot whose blobs came back kept by every run and the prune passing; one whose run's own pack was lost kept until the due prune, then forgotten before it and the prune passing; another tool's damaged snapshot kept and the prune refused, said; a restore of the state from before and from after the prune's read, the owed read kept and a done one dropped | 1.25 |
| BB12 | REST login end to end: bko-holt `--repo-file FILE` (the URL, login included, to the archiver by env, never argv) for load, snapshot-layout and luks-headers; bko-rescue's REST password screen | unit tests; a QEMU restore from a rest-server with a login through bko-rescue | 2.5 |
| BB13 | build and ship: the crate built static on both arches; the `backup-bin` set from one round's holt-bin and bko-bin; img-refresh, promote-bins.sh and the image round's checks taught the set; the release tarball; HoltTest2's one rerun for BB0 and BB12 (holt:code) | built on both arches; HoltTest2 PASS; refresh and promotion on Bigfoot under its claim, with the user's say-so | 2 |
| BB14 | the full QEMU suite and planted-fault table, then one hardware run on a testbed the user names | all cases PASS; the testbed restored by bko-rescue | 1.5 |
| BB15 | BackShot1 phase 1 on bko-backup (after BB12) | one testbed PASS, then BackShot1All | 1.5 |
| BB16+ | one step per refused system (table above) | its guest's QEMU case and BackShot1 | 1 each |

BB13 is in two parts: the scripts, checks and scratch builds (built
2026-12-22, below), and the farm's part, which only Bigfoot may run ("BB13,
part 2").

v1 is BB0-BB14 (about 25.75 days; BB2b drops out if open question 4 goes
the other way); BB15 follows on the user's go.

### BB13, part 1: as built (2026-12-22)

- **The build.**  `HOLT_CRATE=backup testvm/holttest1d/build-holt.sh linux`
  and `linux-arm64` (no other platform): bko-holt's own build (rustup's Rust
  1.94.1, `+crt-static`, offline, arm64 natively on Bigfoot in its
  `job_slice`), from a repo-shaped tree with `backup/`, `holt/` and
  `stick/config-partition/` (stick/cmd.rs includes its two files).  A binary
  with a program interpreter or a shared library doesn't land.  It lands
  in `/bkoscratch/backup-build/bin/PLATFORM/`, never in a pinned set, with
  `bko-backup.build` beside it: its SHA-256, version, and the commit its
  source tree names (a `COMMIT` file `git archive --add-virtual-file` writes
  with the files).  linux-arm64's bko-holt gets a `bko-holt.build` too: both
  are carried between hosts by hand, and no refresh script takes one without
  its note, with another sum or of another commit.  `HOLT_RESERVE=1` is enough (peak 0.12 GiB).
  stick/build-round.sh is unchanged: it builds the archivers, and bko-holt
  has never been its either.
- **The set.**  `stick/img-refresh-backup.sh COMMIT [linux] [linux-arm64]`
  writes `~/backotter-work/backup-bin`: `linux-amd64/` and `linux-arm64/`,
  each the three programs with `COMMIT` (bko-backup's), `HOLT_COMMIT`,
  `rustic-commit` and `VERSION`, and one `SHA256SUMS` of the three each, in
  the form `setup` reads; `linux-arm64/` has its own as well, names plain,
  since an arm64 host is promoted that folder alone.  bko-holt and rustic-bko
  are holt-bin's and bko-bin's, checked against those sets' sums.  It refuses
  a bko-holt without `repo_file`, a rustic-bko without `check
  --read-data-packs-from` (0.12.0+backotter.10), and, for both platforms,
  sources of two rounds.  An architecture that isn't refreshed is checked
  against its old lines, which it keeps; a platform that fails leaves the set
  with no SHA256SUMS.
- **What a whole set is** is one rule, `stick/backup-set.sh`: the three lines
  for each architecture, the four files above, the same commits, rustic-bko
  revision and version in both, and bko-holt and rustic-bko the very ones in
  holt-bin and bko-bin now (one of them gone from there refuses as well: the
  set it came from was replaced).  promote-bins.sh and backup-tarball.sh ask
  it, and img_round.py's `backup_check` is the same for the round's plan.
  One architecture alone passes, and is said.
- **holt-bin's linux-arm64.**  `img-refresh-holt.sh COMMIT CODE linux-arm64`
  (only when named; HoltTest2 doesn't build it), with its `bko-holt.build`;
  since 2026-12-27 with an arm64 `bko-mondo` of the same commit too.
- **bko-bin.**  `stick/bko-bin-install.sh ROUND` puts a round's archivers in
  bko-bin, under the round's lock and every image build's, the set before
  kept as `bko-bin.prev-YYYYMMDD` (it was done by hand until now).  It refuses
  a round with a rustic-bko of the fast profile (build-round.sh's default is
  release).
- **promote-bins.sh** carries backup-bin as a fifth set.  One that isn't whole
  (above) goes nowhere; a source with none is said, and fails only when
  `--sets` names it.
- **The image round.**  img_round.py's `backup_check`: a backup-bin on the
  reference must be whole (above), hold the round's own bko-holt and
  rustic-bko, and have a bko-holt commit that is bko-backup's or an ancestor of it with
  `BACKUP_HOLT_FLOORS` (ea96aaaa, `repo_file`), or the plan is refused.  None
  there is a warning, since no image carries it.  So once there is a
  backup-bin, each holt-bin or bko-bin refresh needs one of it too.
  `RESCUE_HOLT_FLOORS` has ea96aaaa as well, and marker.py's
  `WANTED_FEATURES` has `repo_file` (a warning at an image build).  marker.py
  is a base input of every image, so the next round is a full build of all
  seven platforms.
- **The release tarball.**  `stick/backup-tarball.sh` makes
  `backotter-backup-VERSION-linux-ARCH.tar` from backup-bin (default into
  `~/backotter-work/backup-release`, with a SHA256SUMS): one folder of that
  name with `SHA256SUMS` and `linux-ARCH/`, the three programs with `COMMIT`,
  `HOLT_COMMIT`, `rustic-commit` and `VERSION`.  Only a whole set (above) is
  released; another `--set` gives tarballs named `-staging-`, never in
  backup-release.  The same set gives the same bytes, and a name already
  there keeps its bytes: a new build needs a new version in
  backup/Cargo.toml.  A tarball there that was changed, or has no line in its
  SHA256SUMS, stops the script: it never gets a new sum.  The machine's user runs
  `sudo ./backotter-backup-VERSION-linux-ARCH/linux-ARCH/bko-backup setup`.
  With `--kinds` it can also make a `.deb` and an `.rpm` (distribution.md, "Built (DI2)").
- **The bundle's proof.**  `testvm/backup-bundle-check.sh RUN GUEST TARBALL`
  installs a tarball in a guest and uses it: unpack, `setup --answers`,
  `run`, `check --full`, `status`, bko-holt's `snapshot-layout` of the
  snapshot, and rustic-bko's restore of two folders with 0 differences.
  Chopin, debian13, 2026-12-22, a staged amd64 set (bko-backup and bko-holt
  of this branch, rustic-bko .10): PASS in under two minutes; a tarball with
  one byte added to bko-holt FAILs.  arm64's has not been run: part 2, step 9.
  With two packages it proves those instead (distribution.md, "Built (DI2)").
- **HoltTest2.**  t2's `holt_code_paths` is `holt/` alone and no family
  watches `backup/`, so a bko-backup commit makes no cell due (tested).
- **Not built: the bundle on the image** (open question 2's partition 1,
  `backotter/bin/linux-ARCH/`).  It changes what the Linux image carries: its
  bins digest, provenance, boot checks and the 256 MiB partition's room
  (about 48 MB an architecture).  A step of its own; until then only the tarball
  and the packages (not released yet) install it.

Scratch builds of f4255a43 (promoted nowhere; Chopin and Bigfoot,
`~/backotter-work/bko-backup-bb13/bin`):

| Platform | Built on | sha256 |
|---|---|---|
| linux | chopin | `de860bbab293ccdca6f262bed8e9afaa77e301055f8f08089dd6f8127329fb55` |
| linux-arm64 | bigfoot | `893ada791cc72a299c13569e1670be35db221ca5f8dc938ed91c968055a1dc9d` |

Built again on Bigfoot from 6a151fdb with their `.build` notes, arm64's
bko-holt and bko-backup are static too, and in a scratch world
img-refresh-holt.sh took that bko-holt for its own commit and refused it for
another.  No arm64 bundle has been assembled: Bigfoot's rustic-bko is from
before .10, and img-refresh-backup.sh refused it.  bko-bin-install.sh was run
in a scratch world too: from roundrel18 it gives Chopin's bko-bin to the byte
but for BUILD-INFO.

`testvm/test2/tests/test_backup_bin.py` has this part's tests.  More than half
of them need Linux (flock, GNU tar and coreutils) and are skipped on a Mac, so
a green self-test there says nothing of the refresh, tarball and install
scripts.  On Chopin (2026-12-22, from a clone of this branch) all 69 pass, none
skipped.  Step 1 below runs them on Bigfoot, where none may be skipped.

### BB13, part 2: on Bigfoot, under its farm claim

Each step needs the user's say-so (CLAUDE.md, "Two controllers"), and none
starts while another owner holds the claim.  What the farm's sets lack today
(2026-12-22): Chopin's bko-bin is rel18's, rustic-bko 0.12.0+backotter.8, and
bko-backup needs .10; its holt-bin's linux bko-holt is 2dd7d12, without
`repo_file`; neither has a `linux-arm64/`.  So both are refreshed first.

Before it, on the main machine: `bko-backup` merged into `main` with `--no-ff`
(never squashed or rebased: the floors name ea96aaaa) and pushed.

Paste one step at a time, all in one shell, and stop at the first command
that fails: "GATE" marks the ones that decide whether the next step may run
at all.  Steps 4, 10 and 12 are the ones that change what the farm uses.

    # 1. The claim, the head, the checks.  B: Bigfoot's branch, origin/main merged in (clean) and pushed.
    cd ~/git/backotter
    export FARM_CLAIM_OWNER=linux-og
    testvm/ottergrind/farm-claim take --owner linux-og --purpose "bko-backup BB13" --hours 72
    B=$(git branch --show-current); git fetch origin && git merge origin/main && git push origin "$B"
    testvm/ottergrind/preflight --owner linux-og --branch "$B"
    testvm/sync-hosts.sh $(. testvm/hosts.sh && hosts_names --role build --arch amd64) bigfoot
    git -C ~/backotter-work/loop-wt checkout --detach "$B" && cd ~/backotter-work/loop-wt
    #    GATE: this part's scripts pass here, on Linux, with nothing skipped ("OK", no "skipped=").
    python3 -m unittest testvm/test2/tests/test_backup_bin.py 2>&1 | tail -n 1 | grep -x OK
    #    gate WORD...: t2 has nothing left due or failed for WORD (its ledger, read only).
    gate() { testvm/test2/t2 "$@" plan | tee /dev/stderr | grep -q ": nothing due (" ||
                 { echo "STOP: $* has cells that didn't PASS" >&2; return 1; }; }

    # 2. The archivers' round, both architectures (the forks' heads: rustic .10 or later).
    #    Refresh the claim while it and the runs below live: farm-claim refresh --owner linux-og --hours 72
    stick/build-round.sh --arch all rel19
    #    Each host SticTest2 will use that built none of it:
    stick/build-round.sh --dist-only --dist-hosts HOST,HOST rel19

    # 3. SticTest2 of the round, amd64.
    testvm/test2/t2 SticTest2All rel19 plan
    testvm/test2/t2 SticTest2All rel19

    # 4. GATE, then bko-bin from the round, on Chopin (the old set kept), then everywhere.  Stop here otherwise.
    gate SticTest2 rel19 &&
        ssh -n m@chopin.local backotter-work/stick/bko-bin-install.sh rel19 &&
        testvm/promote-bins.sh --from chopin --sets bko-bin all &&
        testvm/promote-bins.sh --from chopin --sets bko-bin bigfoot      # its linux-arm64/ alone

    # 5. HoltTest2's one rerun for BB0 and BB12 (holt:code), on the new bko-bin.
    testvm/test2/t2 HoltTest2All plan
    testvm/test2/t2 HoltTest2All

    # 6. GATE, then the commit and holt CODE; N, a build host with HoltTest2's build of CODE.  Stop here otherwise.
    gate HoltTest2 && read -r C CODE < <(testvm/rescuegrind/rg holt-code HEAD) && echo "$C $CODE"
    N=chopin; H=$(. testvm/hosts.sh && hosts_get "$N" ssh)
    ssh -n "$H" "ls /bkoscratch/test2/holt-bin/$CODE/SHA256SUMS"
    A=/bkoscratch/backup-build/bb13

    # 7. The arm64 bko-holt and bko-backup, here on Bigfoot, then to N, each with its .build note.
    src() { git archive --add-virtual-file="COMMIT:$C" "$C" backup holt stick/config-partition; }
    rm -rf "$A" && mkdir -p "$A/src" && src | tar -x -C "$A/src"
    HOLT_SRC=$A/src/holt HOLT_OUT=$A/holt HOLT_LOGS=$A/log-holt HOLT_RESERVE=1 \
        testvm/holttest1d/build-holt.sh --reserved "bb13h-${C:0:8}" linux-arm64
    HOLT_CRATE=backup HOLT_SRC=$A/src HOLT_OUT=$A/backup HOLT_LOGS=$A/log-backup HOLT_RESERVE=1 \
        testvm/holttest1d/build-holt.sh --reserved "bb13b-${C:0:8}" linux-arm64
    ssh -n "$H" "mkdir -p /bkoscratch/backup-build/bin/linux-arm64 /bkoscratch/test2/holt-bin/$CODE/linux-arm64"
    rsync -p "$A"/backup/bko-backup "$A"/backup/bko-backup.build "$H:/bkoscratch/backup-build/bin/linux-arm64/"
    rsync -p "$A"/holt/bko-holt "$A"/holt/bko-holt.build "$H:/bkoscratch/test2/holt-bin/$CODE/linux-arm64/"

    #    And bko-mondo, which holt-bin has beside bko-holt since 2026-12-27 (mondo-unpack.md, "In the
    #    rescue image"); the amd64 one is built in rescue-tui.md's step 3.
    msrc() { git archive --add-virtual-file="COMMIT:$C" "$C" LICENSE mondo holt/src; }
    mkdir -p "$A/msrc" && msrc | tar -x -C "$A/msrc"
    HOLT_CRATE=mondo HOLT_SRC=$A/msrc HOLT_OUT=$A/mondo HOLT_LOGS=$A/log-mondo HOLT_RESERVE=1 \
        testvm/holttest1d/build-holt.sh --reserved "bb13m-${C:0:8}" linux-arm64
    ssh -n "$H" "mkdir -p /bkoscratch/mondo-build/bin/linux-arm64"
    rsync -p "$A"/mondo/bko-mondo "$A"/mondo/bko-mondo.build "$H:/bkoscratch/mondo-build/bin/linux-arm64/"

    # 8. The amd64 bko-backup on N.
    src | ssh "$H" 'd=backotter-work/backup-src && rm -rf "$d" && mkdir -p "$d" && tar -x -C "$d"'
    ssh -n "$H" "HOLT_CRATE=backup HOLT_RESERVE=1 ~/backotter-work/testvm/holttest1d/build-holt.sh --reserved bb13b-${C:0:8} linux"

    # 9. GATE: these very arm64 archivers and bko-holt, on the arm64 guests here (SticTest1, then 1ARM's
    #    whole-machine round trips; 2 to 3 h).  t2's runs above have no arm64 cell, and no run of its
    #    builds an arm64 bko-holt, so nothing else proves these bytes.
    rm -rf "$A/bins" && mkdir "$A/bins" && cp -a ~/backotter-work/bko-bin/linux-arm64 "$A/bins/" &&
        rm "$A/bins/linux-arm64/SHA256SUMS" && cp -p "$A/holt/bko-holt" "$A/bins/linux-arm64/" && echo "$C" >"$A/bins/linux-arm64/COMMIT"
    testvm/arm64/a6-run.sh --only stic,1ARM --bins "$A/bins" --stamp "bb13-${C:0:8}"
    testvm/arm64/a6-run.sh --status "bb13-${C:0:8}"                 # until it says "done" and "exit 0"
    #    Not 0: no arm64 bundle this time.  Then PLATS=linux, or, all PASS:
    PLATS="linux linux-arm64"

    # 10. The sets on N: holt-bin, then rescue-bin (rescue-tui.md, "The first image round after
    #     this", step 3's bko-mondo at C first, then step 4, its seven builds at C), then backup-bin.
    ssh -n "$H" "backotter-work/stick/img-refresh-holt.sh $C $CODE"
    ssh -n "$H" "backotter-work/stick/img-refresh-holt.sh $C $CODE linux-arm64"      # only with linux-arm64 in PLATS
    #     ... rescue-tui.md's step 4 here ...
    ssh -n "$H" "backotter-work/stick/img-refresh-backup.sh $C $PLATS"

    # 11. GATE: the assembled bundle itself, installed and used, on each architecture.  TRY's tarballs are
    #     the release's to the byte (the same set), and nothing is released yet.
    TRY=backotter-work/bb13-try-${C:0:8}
    ssh -n "$H" "backotter-work/stick/backup-tarball.sh --out $TRY && cat $TRY/SHA256SUMS"
    ssh -n "$H" "cd $TRY && WEAR_TAG=bko-backup:bb13:bundle ~/backotter-work/cmp-run.sh --reserve 6 4 \
        ~/backotter-work/testvm/backup-bundle-check.sh bb13-${C:0:8} debian13 \$(ls \$PWD/backotter-backup-*-linux-amd64.tar)"
    #     and with linux-arm64 in PLATS, here:
    mkdir -p "$A/try" && rsync "$H:$TRY/backotter-backup-*-linux-arm64.tar" "$A/try/" &&
        WEAR_TAG=bko-backup:bb13:bundle ~/backotter-work/cmp-run.sh --reserve 6 4 \
            testvm/backup-bundle-check.sh "bb13-${C:0:8}" debian13-arm64 "$A"/try/backotter-backup-*-linux-arm64.tar
    #     Each must end "RESULT: PASS SHA256", its tarball's in TRY's SHA256SUMS.  Stop here otherwise.

    # 12. The three everywhere, then Bigfoot's arm64 share (only with linux-arm64 in PLATS).
    testvm/promote-bins.sh --dry-run --from "$N" --sets holt-bin,rescue-bin,backup-bin all
    testvm/promote-bins.sh --from "$N" --sets holt-bin,rescue-bin,backup-bin all
    testvm/promote-bins.sh --from "$N" --sets holt-bin,backup-bin bigfoot

    # 13. GATE: what the round's plan says of the sets (it alone checks the commits' ancestry and the
    #     floors).  Refused, or a backup-bin warning but "has no linux-arm64" with PLATS=linux: stop here.
    stick/img-round.sh plan --ref "$N" bb13-plan

    # 14. The tarballs: step 11's to the byte, or something moved since.
    ssh -n "$H" "backotter-work/stick/backup-tarball.sh && diff $TRY/SHA256SUMS backotter-work/backup-release/SHA256SUMS && rm -rf $TRY"

    # 15. When no image round follows:
    testvm/ottergrind/farm-claim release --owner linux-og

BB13 is done when: SticTest2All rel19 and HoltTest2All at C PASS (steps 4 and
6); step 9 ends exit 0 and both architectures' step 11 PASS on the bytes step
14 releases; step 12 ends "done"; and step 13's plan isn't refused and has no
backup-bin warning.  With arm64 left out (step 9 or 11 not a PASS), only the
amd64 half is done: no arm64 bko-holt or bko-backup is promoted, no arm64
tarball is made, and arm64 stays open here.  The image round itself,
ImgTest2All and img-publish.sh stay the user's separate go; the tarballs of
the same sets go out with that round's images.

- Steps 3 and 5's t2 run from `loop-wt`, clean and detached at the head; a
  FAIL goes to a fixer as in any loop, and a fix in `holt/` moves CODE, so
  step 5 comes again for the cells it makes due.
- `gate` counts what t2 calls due; the numbers it prints for not-runnable,
  awaiting-canaries and to-class cells are to be read, and explained, before
  going on.
- Step 4 moves the arm64 archivers too, before step 9 has proved them.
  Nothing ships from there: no image or tarball takes bko-bin's
  `linux-arm64/` but through step 10's backup-bin.
- Step 5's PASS rows key on bko-bin, so bko-bin moves before HoltTest2 runs.
- Step 9: alpine324-arm64's guest kernel has panicked under SticTest1
  (arm64.md, "Left for later").  If that alone fails, the run still isn't a
  PASS: whether arm64 goes out anyway is the user's call.
- If step 11 fails after step 10 changed N's own sets, N differs from the
  others until step 12 or a promotion back from another host
  (`promote-bins.sh --from OTHER --sets holt-bin,rescue-bin N`).
- An older build can't pass for C's: img-refresh-backup.sh and
  img-refresh-holt.sh (linux-arm64) refuse a `.build` of another commit.
- backup-release/SHA256SUMS in step 14 holds earlier releases' lines too once
  there are any; then compare the two new lines alone.
- After step 10 the bundle's `HOLT_COMMIT` is `COMMIT`.

## Open questions (1-21 approved as recommended, 2026-12-14; 22 open)

1. **The name.**  Keep `bko-backup` beside the GRUB IDs of the same name?
   *Recommendation:* keep it (decision 1); the GRUB IDs are never typed.
2. **How the bundle reaches the machine.**  (Built, BB13: the tarball,
   stick/backup-tarball.sh; not the files on the image.)  *Recommendation:* a tarball
   `backotter-backup-<version>-linux-<arch>.tar` of the `backup-bin` set,
   published with each image round, and the same files on the image
   (partition 1, `backotter/bin/linux-<arch>/`) so a plugged-in stick can
   install it.  `bko-backup setup` copies the bundle to
   `/usr/local/lib/backotter/` (bko-backup linked from `/usr/local/sbin`).
   A `.deb` or `.rpm` is the other way (distribution.md).
   Immutable systems, NixOS and Guix, where that doesn't work, are
   refused in v1.
3. **REST and the store layout.**  backup-store.md says every location uses
   one layout; a REST server can't hold store.json or backups.txt.
   *Recommendation:* REST holds the repository alone; amend backup-store.md
   to say so.  The repository is self-describing (each snapshot's
   system.json).
4. **How much to read back each run.**  bko-stick-backup reads all data
   (`check ID --read-data`); daily against a REST server that is the whole
   machine every day.  rustic's `--read-data-subset N/7` would read only
   about 1 in 7 of the packs this run just wrote before the tag goes, so
   the tag would no longer mean the new data was read.
   *Recommendation:* every run reads in full the packs the new snapshot
   adds over its parent, plus `N/7` of the rest (N the next share), through a
   rustic-bko fork option (BB2b); until that lands, a full `check ID
   --read-data` every run.  `bko-backup check` reads everything on
   demand.  A bad pack found by any check takes the damaged-repository
   path (Run step 13), which tags the snapshots using it again.
   *Built (BB2b, rustic_core 0.14.0+backotter.9, rustic-bko
   0.12.0+backotter.9):* `rustic-bko check ID... --read-data
   --read-data-new [--read-data-parent SNAPSHOT]...
   [--read-data-subset N/M]`.
   - `--read-data-new` (needs `--read-data`, else exit 2): for each
     checked snapshot, the packs it uses (its trees, its own root tree's
     pack included, and its files' data) that none of its parents uses
     are read in full, whatever `--read-data-subset` says;
     `--read-data-subset` chooses among the snapshot's other packs only
     (`all`, its default, reads them all).
   - Its parents: those its backup recorded (`parents`, else `parent`),
     or, given `--read-data-parent SNAPSHOT` (repeatable; needs
     `--read-data-new`, else exit 2), those snapshots for every checked
     snapshot.
   - Every fallback reads more, never less: a recorded parent that
     can't be read (forgotten, or renamed by a tag change) is left out;
     no parent means every pack of the snapshot is read; a parent whose
     trees can't be walked counts as none; a snapshot whose own trees
     can't be walked has every pack read (and fails the check anyway).
   - A pack the snapshot shares with its parent counts as read by an
     earlier run: by the parent's own read-back, or by the `N/7`
     rotation.  That holds for the packs a backup writes, which hold only
     blobs the index lacked, so none of them holds a blob the parent
     uses; it fails for packs a prune or a repair writes, which can mix
     the parent's blobs with the new snapshot's, so after those the tool
     reads in full the packs they wrote (state's `read-packs`, Run step
     14; the whole repository, state's `read-all`, when it can't tell
     which they are).  And
     the parent must be a checked snapshot.  The backup
     (step 9) takes the group's latest snapshot as parent, which may be
     `bko-unchecked`; so step 11 names C itself with
     `--read-data-parent`, whichever parent the backup took, and with no
     checked snapshot reads all (`check ID --read-data`).
   - `N/7`: rustic's `n/m` keeps a pack whose ID's first four bytes
     (little endian) are N mod 7, so seven runs, each with the next N
     (Run step 11), cover every pack.  By the weekday, a machine that
     backs up on Mondays alone would never read six of the seven.
   - The selection is logged at info ("reading the K packs the snapshots
     add in full, and J of the other R").  A failing pack is named in an
     `[ERROR]` line by its ID's first 8 hex digits (`error checking pack
     15c67743 : ...`, `error reading pack ...`, upstream's other pack
     findings), and the exit is 1; Run step 13 must turn that short ID
     into the pack's full one (the pack list) before it marks the
     repository damaged.
   - Without `--read-data-new` `check` reads what it read before; the
     repository format, nodes and restore output are unchanged.

   *Built (BB2c, approved by the user 2026-12-16; rustic_core
   0.14.0+backotter.10, rustic-bko 0.12.0+backotter.10):* after a prune
   only the packs it wrote are read, not the whole repository (Run step
   14).  `rustic-bko check [ID]... --read-data (--read-data-pack PACK)...
   [--read-data-packs-from FILE]`:
   - `--read-data-pack PACK` (repeatable) names a pack by its whole ID
     (64 hex digits; a short one is refused, exit 2);
     `--read-data-packs-from FILE` names the packs FILE lists, whole IDs
     separated by white space, `-` for standard input, so thousands fit;
     both may be given, a pack named twice is read once.  Both need
     `--read-data` and conflict with `--read-data-new` and an explicit
     `--read-data-subset` (exit 2).
   - Exactly the named packs are read in full, and no other, whether a
     checked snapshot uses them or not ("reading the K named packs in
     full, and no other", at info).  Everything else `check` does (the
     index, the pack list, the trees of the snapshots named, every
     snapshot when none is) is as without it.
   - A named pack the index hasn't (`[ERROR] pack ID: named to be read,
     but the index has no such pack`), or that the index has and the
     repository hasn't (`... but it is not in the repository, only in
     the index`, beside upstream's `... is referenced by the index ...
     but not present!`) fails the check, exit 1, by its whole ID; never
     passed over.  A file that can't be read, names no pack, or holds a
     word that isn't a whole ID is refused before anything is read
     (exit 1, not "check found errors!").
   - The driver: `Rustic::check_packs(IDS, FILE)` gives `check
     --read-data --read-data-packs-from=FILE ID...` (the trees of IDS,
     at least one: none would check every snapshot's, a kept
     `bko-damaged` one's missing blobs included; the file is state's
     `read-packs`, one ID a line); its findings are `check`'s, a named
     pack only in the index `PackTrouble::Missing` (damage), one the
     index hasn't `PackTrouble::NotIndexed` (`Findings::not_indexed`: a
     stale list, not damage; Run step 14 reads the whole repository
     instead); `parse::added_packs(before, after)` is step 14's
     difference of two `list packs`, and `list_packs` fails on a line
     it can't read rather than give a shorter list.
   - Nothing else changes: without the options `check` is as in .9, and
     the repository format, nodes and restore output are unchanged.
5. **Forget policy.**  stick-config.md leaves it undesigned except for the
   unchecked rule.  rustic's `--keep-tags bko-unchecked` beside
   `--keep-daily` lets an unchecked snapshot take a day's slot and its
   checked one be forgotten.  *Recommendation:* the tool computes
   `--keep-daily 7 --keep-weekly 5 --keep-monthly 12` over the group's
   checked snapshots only, never forgetting the newest checked one, and
   runs `forget ID...` on the checked ones that fall out; unchecked ones
   are never in that list (stick-config.md's rule; open question 14 for
   their number).  `prune` weekly, then a read in full of the packs it
   wrote (Run step 14; the whole repository only when they can't be
   told), C tagged `bko-read-owed` until that read passes, and never
   forgotten while tagged.  Settable in `config.json`.
   *Decided (user, 2026-12-22):* partial snapshots: one complete per
   period, the newest complete one of a kept day, week or month beside its
   partial one (BB11's Built notes).
6. **Install-ID tag.**  rescue-screens.md filters snapshots "by hostname
   (and its install ID tag)"; no tag is written.  *Recommendation:* no tag:
   one repository per machine, checked at setup and every run (decision
   10), makes it redundant and each snapshot's system.json names the
   install ID.  Amend rescue-screens.md.
7. **`at_setup`** (rescue-screens.md open question 12).
   *Recommendation:* setup asks (Setup, step 6), XKB names only, and
   bko-rescue reads it first (BB7b).
8. **Where the hint lives** (rescue-screens.md open question 2).
   *Recommendation:* system.json only (the stick's copy and each
   snapshot's), not a file beside the repository, which a shared REST
   server or drive would show to anyone.
9. **The capture record.**  *Recommendation:* `backup.capture` in
   system.json (stick.rs reads system.json by named paths, so a stick
   ignores it); bko-rescue may show it on Snapshot later.  A new file
   under `/.bko-holt` is ruled out: load restores that folder on systems
   with raw volumes.
10. **Telling the user a run failed.**  *Recommendation:* `status`, the
    journal, and a line in `/run/motd.d/bko-backup` (in RAM, gone at
    reboot) while the newest run failed, the repository is damaged, or the
    newest checked backup is over 7 days old.  No desktop notification in
    v1.
11. **A restored copy on a second machine.**  Two machines restored from one
    backup share an install ID and would back up into one repository;
    the install-ID check can't see it, since a replaced machine (new DMI
    UUID and serials, same ID) is BackOtter's main case.
    *Recommendation:* new hardware with the same ID: said once and the
    run continues; hardware that alternates (the newest snapshot's DMI
    UUID differs from this machine's while an earlier snapshot of the
    last 30 days has this machine's) is refused, exit 3, "two machines
    share this repository: `setup --new-id` on one".  A snapshot whose
    system.json can't be read is skipped, and that is noted.
12. **bcachefs snapshots.**  *Recommendation:* live in v1; its snapshot
    support joins BB8's kinds once a fidelity proof passes.
13. **sftp targets.**  *Recommendation:* after v1; bko-holt and bko-rescue
    already read sftp (backup-store.md open question 3), so it is a
    target kind, setup's host-key step and tests.
14. **Snapshots that failed a consistency check, not a read-back.**  A boot
    file system that changed, a package manager during a live root read,
    an LVM snapshot overflow or a third dump that differs or fails
    fail a run after
    its snapshot is saved; stick-config.md's rule keeps every such
    snapshot forever.  On a daily timer these are routine (an updater's
    window, CachyOS's ESP helper), so the repository would grow without
    bound.  *Recommendation:* amend stick-config.md's rule 2 for these
    alone: such a snapshot keeps `bko-unchecked` and gets
    `inconsistent:WHAT`; once a newer snapshot is checked, the tool may
    forget it by ID after 7 days, keeping the newest 3.  A read-back
    failure keeps the rule as is.
15. **Writing to the system's disks.**  stick-config.md's "LUKS2 headers
    in the backup" step 2 says "the backup tool writes nothing to the
    system's disks".  This tool makes btrfs subvolumes, ZFS snapshots and
    LVs on them for the run and writes `/var/lib/backotter` and
    `/var/log/backotter`.  *Recommendation:* amend that sentence: for a
    live backup, only those, each removed after the run except the state
    and logs; the stick's backup keeps the rule.
16. **REST logins in v1.**  *Built: BB12, 2026-12-22 ("Secrets"); the
    user approved bko-holt's `--repo-file` that day.*  Before it, bko-holt's
    read-backs and bko-rescue couldn't use a REST login, and setup refused
    one.  *Recommendation (taken):* keep logins in v1 through BB12
    (bko-holt `--repo-file`, bko-rescue's screen), since BackShot1's
    REST server has one.  The
    other way: REST without a login only in v1.
17. **Room margins for snapshots.**  A full thin pool errors every thin
    LV's writes; a near-full btrfs or a ZFS `quota` gives the live system
    ENOSPC or EDQUOT while a snapshot pins space.  *Recommendation:* the
    numbers above (thin under 70% to start, stopped at 90%; btrfs and ZFS
    10% free; quota 10% left), settable in `config.json`; or refuse thin
    snapshots unless `thin_pool_autoextend_threshold` is set with room in
    the VG.
18. **A machine a stick backup already names `root-<uuid>`.**  A new UUID
    makes bko-stick-backup start a new folder and a full repository on the
    stick and orphan the old one.  *Recommendation:* setup adopts
    `root-<uuid>` as the install ID when a plugged-in stick or the chosen
    local store has that folder for this root; else a new UUID.
19. **Getting out of a damaged pack.**  *Recommendation:* `check --repair`
    reads the whole repository, takes the damaged packs out of the index
    (BB2 finds the rustic-bko way; if none drops a named pack, a fork
    change), then `check` without `--read-data` of every snapshot: those
    whose blobs are now missing get `bko-unchecked` again and
    `bko-damaged`.  The next backup uploads the missing blobs again.
    Never `repair snapshots`, which rewrites files as `NAME.repaired`.
    *Changed (user, 2026-12-22, "take the second option"):* such a
    snapshot was kept, as evidence of what the damage took; BB11 found
    that rustic-bko's prune refuses any repository with a snapshot whose
    trees name a blob the index lacks, so a kept one whose blobs never
    come back (its run's own data pack, holding its system.json, lost)
    blocks every prune for as long as it is kept.  Now a `bko-damaged`
    snapshot of this tool's is forgotten in Run step 14, on a run whose
    prune is due and not blocked, just before the prune, once a checked
    snapshot of its group is made after it (the run's own: "BB11" in Run
    sequence's Built notes), and only while a check without
    `--read-data` still finds blobs or trees of it missing (and, since
    2026-12-31, while the index names every pack there is).  One whose
    blobs a later backup wrote again is whole again: restorable, no bar
    to the prune, and kept.  The trade-off: a forgotten one can't be
    restored whole (its missing blobs are gone, and its own system.json
    may be among them), but its other files could be, older versions and
    files deleted since among them, and those go with it once the prune
    deletes what no other snapshot holds; the newest checked backup, made
    after it, holds the machine as it is now.  Kept, it would cost every
    prune.  So "kept for evidence" no longer holds for these: what they
    held whole is in the newer backup or gone from the machine, and the
    evidence of the damage is in the logs.  Its record stays there: one
    run.log line before the forget and one after, its ID and time
    ("forget: snapshot ID (TIME, bko-damaged, still missing ...)",
    "forgot bko-damaged snapshot ID (TIME): ..."), with the run's logs
    (the last 30 runs', in `/var/log/backotter` and on a local store),
    and the damaged packs themselves stay in `damaged-packs/` (a local
    store), their good blobs with them.  Another tool's damaged
    snapshots (bko-stick-backup's) and another group's are never
    forgotten by this tool; while one missing blobs is kept a prune
    refuses, said in the result.  Open: whether a damaged snapshot whose
    blobs are back should lose its `bko-damaged` and `bko-unchecked`
    tags, so the keep policy and the whole read cover it again (a
    tagging change, the user's call); until then it is kept, outside
    the policy, and checked before each due prune.
20. **CachyOS's ESP helper.**  limine-snapper-sync rewrites the ESP on
    every snapper snapshot, so a run that a timeline snapshot lands in
    fails.  *Recommendation:* such a failure schedules one retry 15
    minutes later (`systemd-run --on-active=15m`); a second failure
    stands.  The other way, a hold of snapper's timer for the run, breaks
    decision 9.
21. **The crate.**  *Recommendation:* its own crate (decision 2).  The
    other ways: a `[[bin]]` in the holt crate, every commit then making
    HoltTest2's 106 cells due; or a carry.py change leaving the backup
    paths out of CODE (a t2 keying change, the user's call).
22. **Stick backups and the keep policy.**  *Open, not built.*  Asked on
    2026-12-22 and answered "keep only the newest N" (N = 3 by default, a
    config key), but the question described a stick backup as the small
    backup of the stick's own system.json copy, tagged
    `bko-stick-backup`.  Building it showed otherwise:
    - a bko-stick-backup snapshot is a backup of the whole machine, made
      offline from the rescue stick, checked and restorable as this
      tool's are.  Forgetting all but 3 deletes whole-machine backups the
      user made by hand;
    - no tool writes a `bko-stick-backup` tag (the one in the QEMU proof
      of open question 19's forget was planted by the harness), and
      `bko-backup stick` saves no snapshot: it writes a file to the
      stick.  A rule keyed on that tag would never match;
    - by its tags alone such a snapshot can't be told from one a person
      saved with rustic-bko: both only lack `bko-backup`.  What names it
      is `written_by` in its own system.json ("bko-stick-backup
      (IMAGE_ID)").

    So they stay as they were, neither counted nor forgotten, until the
    question is asked again.  The ways:
    - leave them (they are made by hand, so few; `forget` by hand);
    - keep the newest N.  Then: known by `written_by` in the snapshot's
      own system.json, never by the mere lack of the `bko-backup` tag;
      this run's host and no label; only at a due prune; never the newest,
      one tagged `bko-read-owed` or an unchecked one (a damaged one as
      open question 19 has it); N a config key, 3 by default, at least 1;
      no slot of the keep policy taken.
23. **A later backup on the stick that this repository doesn't have.**
    *Open.*  `bko-backup stick` refuses to replace it (decided
    2026-12-22: another copy of this machine may have written it), but the
    next run with the stick plugged in, a timer's too, takes its number at
    step 8 and writes over it: noted in the run's result, no more.  The
    ways: leave that (the stick is this machine's to keep up to date, and
    a machine restored from an older backup goes on by itself); or step 8
    takes no number that no snapshot in the repository has, so the run is
    refused too (`stick_newer`) and the stick stays behind until its file
    is removed by hand.
