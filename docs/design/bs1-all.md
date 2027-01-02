# BackShot1All: every library backup and every bootstrap, on three testbeds at once (build spec)

**2026-12-14: rewritten as the build spec for three testbeds, by the user's
decisions of that day (all binding):**

1. **Rows are both kinds.** Every old library backup (the L runs of the old
   per-distro table, from mybig512) gets A (restore it with today's tools)
   and B (a fresh preflight and phase 1 of the system A left, then a restore
   of that). Every OS that has only a `testvm/realworld/*-bootstrap.sh` gets
   installed by it on a testbed, adopted, then a round trip (phase 1 and a
   restore), and B as well where it is cheap. An OS with both gets its
   library row, no reinstall.
2. **All three testbeds at once.** One lane per testbed (x13, a100, g3), in
   parallel, each its own queue. A library run goes back to the testbed it
   was taken on, by the disk serial in its `layout.json` (X13
   `214532A60C34`, A100 `S7XMNF0Y787118`; a `thinkpad` run by its serial).
   Bootstrap rows are dealt over the lanes. A row may name a lane.
3. **The old backups are copied to Bigfoot's REST store** (dataset
   `DantePool/backotter-backshots`, `BACKUP_REPO=rest:http://bs1@192.168.68.197:8432/bs1`),
   from the read-only copy of mybig512, so every lane restores them over the
   network. Each imported run gets its record on the controller, with
   `repo-url` pointing at the store, and a note on how it unlocks: those
   systems were adopted to `LABEL=mybig512`.
4. **On a FAIL: park and keep going.** The lane parks the row (state and a
   `PARKED` journal line with the step and the log), then moves on to its
   next row. The watching session dispatches a High-effort fixer per parked
   row, and after the fix is committed runs `bs1-all requeue ROW`. Other
   lanes are unaffected.
5. **The controller is Bigfoot** (`linux-og`, user m; the user's word,
   later that day: "Use Bigfoot to run BackShot1All in due course"). See
   "The controller: Bigfoot", below. The Mac can still run it.

Decisions 1-5 (2026-11-17) and Q6-Q10's answers (2026-12-03, as
recommended) still hold where these don't replace them (Decisions, below).
Q6's worry about restoring X13 backups onto the A100 is gone: they go back
to the X13.

What was dropped from the draft: mybig512 as the backup drive (each testbed's
drive is now partition 4 of its own rescue stick, the repositories on the
REST server), one laptop, the single-queue driver that stopped at the first
FAIL, and the per-distro table (rows.json replaces it; the table as it stood
is `git show 56597826:docs/design/bs1-all.md`, with every row's holds and
notes). History before today, in one line each: 2026-11-13 first draft;
2026-11-17 cut to seven rows after the mybig512 wipe; 2026-11-24 widened to
37 rows; 2026-12-02 row 38 (Mageia); 2026-12-03 Q6-Q10 answered;
2026-12-10..13 rows 39-53 (bootstraps, REST runs).

est. marks an estimate. A row's halves: **A** restores a library run, **B**
backs up the system there now and restores that, **I** installs by a
bootstrap and adopts, **R** is the bootstrap row's first round trip.

## The controller: Bigfoot

Decided 2026-12-14 (decision 5). What it means:

- **Where things live.** bs1-all, backshot1 and bs1-import-library run on
  Bigfoot as m, from its checkout. Their state is Bigfoot's own: the runs
  (`~/backotter-work/bs1all/`), backshot1's locks
  (`~/backotter-work/backshot1-locks`, one per testbed disk, per controller;
  the claims that keep the other controller off are on Chopin, below)
  and per-testbed state, the run records (`~/backotter-work/backshot1-runs`)
  and the keys (`~/.ssh/backshot1`, with `rest-password`). Nothing of it is
  shared with the Mac.
- **When.** After this work is on origin: the user pushes main, Bigfoot
  merges `origin/main` into its `og1/`/`og2/` branch (clean merges only,
  CLAUDE.md "Two controllers") and runs from that head. First
  `bs1-import-library` (dry run, then the copy), then `bs1-all check`,
  `dry-run` and `start`.
- **The import from Bigfoot:** `--source
  m@bigfoot.local:/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1`,
  the default since mybig512 left Chopin (2026-12-14): its copy on Bigfoot
  (`rsync -aHXS` of the whole drive, checksums compared). Bigfoot is that
  host itself, so the import runs `rest-upload` there with `sh -c`, no ssh
  (Bigfoot has none to itself), and it sends the copy to Bigfoot's REST
  server over HTTP (192.168.68.197:8432); records and
  `mybig512-disk-passphrase` land on Bigfoot. The copy keeps the drive's
  owners: `keys/` (0700) and every `runs/RUN/repo-password` (0600) are
  root's, so the import reads them through `sudo -n` on Bigfoot (`--sudo
  auto`). Until then the default was the drive itself, mounted read-only on
  Chopin (`m@chopin.local:/mnt/mybig512/backshot1`), Bigfoot sshing to
  Chopin.
- **No farm claim.** BackShot1All uses no farm host (only Chopin's mount of
  mybig512 for the import, read-only, and a bootstrap input's read), so it
  takes no farm claim. But it leans on Bigfoot's link and REST server: while
  it runs, Bigfoot's other controller work (OtterGrind1/2 on `og1/`/`og2/`)
  starts no `sync-hosts`, no image round and no vm work that would starve
  that link or the server, and the session watching BackShot1All says so
  before anything else starts on Bigfoot.
- **One controller per testbed.** backshot1's locks are per controller; the
  testbed's claim on Chopin (d, "The lane loop") refuses the Mac's changing
  steps while a lane lives. The Mac runs none that only looks either (not
  even `backshot1 --on LANE where`: its ssh tries can make a stick refuse
  others for a while), and a checkout from before the claim must be kept off
  by hand.
- **Only Chopin talks to Bigfoot** still holds for every other machine.
  Bigfoot itself asks the REST store's free space locally (`df` of
  `/media/DantePool/backotter-backshots`); from the Mac the probe still goes
  through Chopin.
- **Keeping awake.** bs1-all runs its driver under `systemd-inhibit
  --what=sleep:idle --mode=block` on Linux (caffeinate on macOS); without it,
  or when logind refuses (from an ssh login it wants polkit's leave:
  README, "On Bigfoot"), it says so and runs on. Bigfoot doesn't suspend by
  itself.
- **The controller's check.** `bs1-all check` (also printed by `dry-run`,
  and refusing `start`) lists in one list what the controller lacks: its
  tools (bash, ssh, scp, python3 3.9+, ping, libarchive's tar, arp or ip,
  sha256sum or shasum, df) and keys (`id_ed25519`, `known_hosts`,
  `ssh_host_ed25519_key` and their `.pub`, `rest-password` when a lane's
  conf has `BACKUP_REPO`, `mybig512-disk-passphrase` when a row needs it)
  and names (`chopin.local`, and for a bootstrap row at least one of
  hosts.json's enabled hosts, must resolve: ssh -G's HostName, then a
  lookup, no connection), with notes (each lane's own passphrase file for
  typing, keep-awake, the names looked up, where the store's df runs). It
  asks no testbed.

## Goal

Show that today's `bko-holt` and `rustic-bko` (one build of each, staged on
all three drives) do a full bare-metal round trip on real machines for every
row of `testvm/realworld/backshot1/bs1-all/rows.json`: 55 library rows and 12
bootstrap rows, 18 more set aside (rows.json `waiting`, below; seven of them
on 2026-12-31, "g3 is hands-free only"). The
FreeBSD lane's four rows are outside rows.json ("The FreeBSD block").

## Testbeds and lanes

| Lane | conf | Disk | Limits that steer rows | Rows (est. min) |
|---|---|---|---|---|
| a100 | `a100.conf` | Samsung 512 GB `S7XMNF0Y787118` | Secure Boot off (since 2026-12-01); its own runs from mybig512 (KDE Linux's from the REST server) | 36 library, 4 bootstrap (1228) |
| x13 | `x13.conf` | Micron 256 GB `214532A60C34` | 256 GB disk; stick in a laptop port, never a hub; USB Ethernet only | 14 library, 3 bootstrap (716) |
| g3 | `g3.conf` | TWSC 512 GB SATA `TTSMA259LX00914` | the stick's switch (README, "g3's switch"); full runs so far: TUXEDO, ZimaOS, CentOS, Debian 14, Obarun, PCLinuxOS, Linux Lite, Nobara (btrfs; LVM, the default), VitruvianOS; hands-free rows only (below) | 5 library, 5 bootstrap (619) |

The minutes are rows.json's `est_min` summed. A library row's figure is the
old table's A+B est. (its round on mybig512, A about R+1, B about 2R+3); a
bootstrap row's is install + 10 (first boot, stage, adopt) + R's two rounds
+ B, with 20 min for an install no run has measured; each row's `notes` says
which. The a100 lane is the longest: all but four of its rows are library
runs, which go back to the A100 by Decision 2. g3's is the shortest, almost half
of it Nobara's LVM run (`lib-nobara-lvm-g3`, its 100 GiB raw volume sent
both ways). Typing waits aren't
counted. Three lanes share Bigfoot's link: the 110 MB/s restores measured
from one testbed (README, "The server on Bigfoot") will be slower with three.

## Approach

### The halves

- **Library row, A:** `backshot1 cycle L 1 --erase-serial SERIAL --hold`
  from the installed system (cycle mode), or the same steps one by one
  (steps mode: attended rows, ostree and ABRoot, a run whose baseline says
  attended though nobody types, which cycle refuses, and a lane starting
  from its stick after a park). That is `to-stick`, `plan`, `phase2 L`, `reboot`,
  `wait-host`, `hold on`, `verify L`. L's snapshot is
  `latest:/mnt/bs1-src`; its repository is the imported one on the REST
  server (`repo-url`). bs1-restore always passes `--erase`, so A also tests
  load's zeroing of the disk's ends; and for most rows A is today's bko-holt
  loading an older build's dump.
- **Library row, B,** in the boot A left: `drive-info` (space), `preflight`,
  `phase1 --detach` (the driver takes B's name from its `RUN=` line), then
  `cycle B 1 --erase-serial SERIAL --hold --load-wipes` (Decision 2: load's
  own wipe, on a disk holding the same layout, the b3af94d case). B needs A:
  a row whose A parks has no B until it is requeued.
- **Bootstrap row, I:** from the stick: the bootstrap and its inputs go on
  the drive and it runs detached (`backshot1 bootstrap`); then `reboot`,
  the first boot (typed for every LUKS install: nothing unlocks it before
  adopt), `stage`, `adopt`, `restart` (a boot the drive's key opens, where
  the family allows), `unlock` (it must say the row's `unlock`). Where the
  script boots its installer by kexec (`kexec_result`), `bootstrap --kexec`
  and `wait-install` stand in for `bootstrap`, `reboot` and `wait-host`.
- **Bootstrap row, R:** `hold on`, `preflight`, `phase1 --detach`, `cycle R
  1 --erase-serial SERIAL --hold` (the script's own wipe, as every BackShot1
  run so far).
- **Bootstrap row, B,** where rows.json lists it: as the library row's B,
  with `--load-wipes`. It is "cheap" when it costs machine time only: every
  bootstrap row whose restored boot needs nobody has B; the family A rows
  (pearOS, Peppermint, SparkyLinux and Parrot), typed at every boot,
  don't.
- **After each A, R and B:** `entries` (the firmware's boot entries,
  counted) and `xcheck RUN ID...` (the row's `extra_checks`, below).
- **Runs are named in full,** never by distro, as before; B's and R's names
  come from phase 1's `RUN=` line and stay in the lane's state.

### Old runs and their unlock: the drive relabelled `mybig512`

The old LUKS runs unlock from a drive labelled `mybig512` (crypttab's
`/backshot1/keys/disk-passphrase:LABEL=mybig512`, and the same in every
family's own form). A restore must keep that exactly, so A's restored boot
looks for that label. Every family's initramfs carries ext4 whatever the
drive's file system was (bs1-luks `LUKS_MODULES`), and the testbed's drive is
ext4. So for a row whose `unlock` is `mybig512-label`, the lane **relabels its
own drive `mybig512` for the row** (`backshot1 drive-label mybig512`): the
ext4 label, the drive's `bs1.conf` `BACKUP_LABEL`, and its
`keys/disk-passphrase` swapped for mybig512's own (the old one kept beside
it), and runs the row's steps with a derived conf whose `BACKUP_LABEL` is
`mybig512`. The restored system unlocks itself as it did on mybig512, so A is
hands-free, and B's phase 1 in that boot backs up a system still adopted to
`mybig512`, whose restore unlocks the same way. The next row that wants the
drive's own label gets it back (`drive-label own`), and each lane ends on its
own label. Nothing about the restored system changes: no re-adopt (the draft's
rule), no edit of what load writes.

A backup that kept its LUKS2 header (deepin, GNOME OS: `luks_headers` in its
layout) opens only with the passphrase it was installed with, and the drive's
may have changed since (x13's did, with its stick, 2026-12-26). Such a row's
`drive_key` names that passphrase's file in `~/.ssh/backshot1`; the lane lends
it to the drive for the row (`drive-label own KEYFILE`), and the next row's
`drive-label own` takes it back. bs1-restore tries each kept header with the
drive's key while it plans, before anything is erased.

Per row, rows.json's `unlock` says which way:

- `mybig512-xfs`: an old run that needs the stick's key partition (below):
  hands-free, the drive's label its own. On a stick without one, the lane runs the
  row as `mybig512-label`, its Pi types when the boot asks, and the journal's
  `label` line says so. With no Pi either, the row parks before anything is erased.
- `mybig512-label`: an old run whose `unlock.txt` says `drive` and that reads the
  key from ext4 too (families G and S): relabel, hands-free. If A's first boot
  asks all the same, the lane's Pi types mybig512's key, which the drive has then
  (below). With no Pi, the row parks (wait-host gives up); the fixer then decides between a fix and
  "typed once" (the row's `unlock` becomes `attended`, by the session's edit of
  rows.json and a requeue).
- `attended`: typed at the restored boot (family A, the ZFS keystore). The label
  doesn't matter; it stays the testbed's own. Ubuntu 26.10's row adopts after A
  (Q8), so its B is hands-free on the testbed's own label.
- `drive`: a run or install adopted to this testbed's own drive (KaOS and
  Nitrux have none, TUXEDO and Obarun on g3, deepin on the x13 and KDE Linux on the A100
  do, every bootstrap after its
  adopt).
- `own`: LUKS that opens by itself, with no drive and no one typing: GNOME
  OS's root by its TPM2 token (`lib-gnomeos-x13`; bs1-common's `unlock_mode`
  says `own`). The label stays the testbed's own. That row is steps mode:
  its run was backed up before `unlock_mode` said `own` with no luks-unlock
  record (2026-12-23), so its `baseline/unlock.txt` says attended, which
  cycle refuses.
- `none`: no LUKS.

### The key partition

A drive of ext4 isn't enough for every family (Void, 2027-01-01). mybig512 was
XFS, and every old run's record says `fstype=xfs`. The old runs' own unlock
script (`bs1-unlock-key`: families D, E, P and Z) mounts the drive with that
type, `mount -t xfs`. On the lane's relabelled ext4 drive that fails, and the
boot asks. Families S and G found the key there (Aeon, Gentoo and Guix, same
run).

So the stick gets a **key partition**: partition 5, named `bs1-key`, 512 MiB of
XFS labelled `mybig512`, which holds `backshot1/keys/disk-passphrase`
(mybig512's) and nothing else. bs1-d7's lent key was the same thing (2026-12-17:
it unlocked Debian 13, Fedora and Void on g3), but made and zeroed for each
boot. This one stays. The drive, partition 4, keeps its own label; only its
`keys/disk-passphrase` is swapped for mybig512's while such a row runs, as
phase 2 gives the restored volumes that key.

| Rows | Family | Why they need it |
|---|---|---|
| Devuan, Kali, elementary, Pop, Mint, MX, Debian 13 | D | the script mounts it as XFS |
| Artix dinit, Artix OpenRC | E | the same |
| PikaOS LUKS | P | the same |
| Void ZBM | Z | the same, in ZFSBootMenu's hook |
| NixOS LUKS | N | its initrd comes back from the backup as it was, built for XFS (`boot.initrd.supportedFilesystems`; its root is XFS too), so it can't be expected to mount ext4 |
| AerynOS | B | as the run had it; but it opened from the relabelled ext4 drive too (a100, 2027-01-01) |

Void has no B: its backup, from before phase 1 refused that, has no files of its
second boot environment, which comes back empty.

`backshot1 key-part plan|make --stick-serial SERIAL` makes it, from the stick
(`bs1-key-part`). It goes in free space only: the end of the last gap after
partition 3 that holds it. No partition is moved, shrunk, formatted or erased.
On the sticks' tables of 2026-12-31 that is:

| Stick | Serial | Start sector | Where |
|---|---|---|---|
| a100 | 5403235678805189 | 32505856 | just before partition 4, in the 14.8 GiB that the image leaves free |
| x13 | FC012A3B5455B | 244709376 | after partition 4, in the last 512 MiB (where bs1-d7's lent key was) |

g3 has no row that needs one. A stick has one `LABEL=mybig512`: with a key
partition, `drive-label mybig512` is refused, and the driver runs a
`mybig512-label` row as `mybig512-xfs`. `bko-stick-backup` and bs1-d7 refuse a
stick with a partition after 4. Writing a new image to the stick drops the
partition; `key-part make` then makes it again.

**To set it up**, for a100 and then x13 (RUN is the run's directory; nobody needs
to touch the machines, and nothing is plugged in):

1. Let no lane run from the checkout: `bs1-all stop`, and wait until
   `bs1-all status` says that none is alive. Merge this work only then: a lane
   runs the checkout's scripts.
2. `backshot1 --on a100 drive-label own`
3. `backshot1 --on a100 stage RUN/tools` (`stage --rescue RUN/tools` if `where`
   says rescue): the drive's scripts have changed.
4. `backshot1 --on a100 to-stick` (not if it is there already). It restarts the
   machine.
5. `backshot1 --on a100 key-part plan --stick-serial 5403235678805189`: writes
   nothing. Stop unless it says `KEY_START=32505856` (x13: `FC012A3B5455B`,
   `244709376`) and `KEY_SECTORS=1048576`.
6. `backshot1 --on a100 key-part make --stick-serial 5403235678805189`.
   **It overwrites those 512 MiB of free space on the stick** and adds one line
   to its partition table. The table from before is kept in the testbed's state
   directory (`stick-table-*.sfdisk`; the command says where).
7. `backshot1 --on a100 key-part status`: must say `KEY=ok`.
8. `bs1-all requeue ROW` for each parked row, the last one first (each goes to
   the front of the queue), then `bs1-all resume`. Each row then **erases the
   testbed's internal disk**, as every row does.

Not tried on a machine yet: run one row first (Devuan on a100, Debian 13 on x13)
and look at its unlock before the others.

Family G (Guix) is the one row that reads the key at GRUB as well; if GRUB
can't read ext4 the prompt shows and the row parks (rows.json's note).

### Holds, tools, hosts

- **The holds last for the boot** (the draft's): `bs1-hold on` right after
  wait-host, before verify, so B's phase 1 in that boot is held too. A sleep
  inhibitor, the sleep targets runtime-masked, and the distros' update
  timers and services stopped and runtime-masked; all in `/run`, undone by a
  reboot. It never touches bs1-common's `UPDATERS`, `SNAPSHOTTERS`,
  `UPDATER_DAEMONS` or `SYSUPDATE_MASK`, which bs1-backup and bs1-verify
  stop and judge themselves. Nothing on non-systemd systems.
- **One build of each tool for every lane:** bko-holt as HoltTest2 builds
  main's head (static-pie, `T2_HOST_ROOT/holt-bin/CODE/bko-holt`) and the
  promoted rustic-bko (`~/backotter-work/bko-bin/linux/rustic-bko`,
  0.12.0+backotter.8 on 2026-12-14), copied into the run's `tools/` with
  their sha256 and staged on all three drives at each lane's start. Nothing
  is promoted. The holt-bin build promoted on 2026-12-12 predates TUXEDO's,
  KaOS's and Peppermint's support in main, so it won't do.
- **No OS updates and no re-adopt** of a library run (Q8's adopt aside); a
  bootstrap row is adopted once, as its own procedure says.
- **Host names.** Every old run comes up as `thinkpad`, on the X13 and the
  A100 at the same time, so mDNS can't tell them apart (avahi makes one
  `thinkpad-2.local`), and EasyOS and Puppy have no mDNS at all. So
  backshot1's `find_host` falls back to the testbed's MACs (as `find-rescue`
  does) whenever no name has the testbed's disk. The disk serial still
  decides which machine it is.
- **The REST store** gets one repository per B and R run on top of the
  imported ones; nothing deletes any (README, "The server on Bigfoot").

## rows.json

`testvm/realworld/backshot1/bs1-all/rows.json`, the queue; the driver reads
it at `start` and keeps a copy in the run's directory. Top level:
`{"schema": 1, "updated": DATE, "about": TEXT, "lanes": {LANE: {"conf":
NAME, "serial": SERIAL}}, "rows": [ROW...]}`. A row:

| Field | Type | Meaning |
|---|---|---|
| `id` | string, unique | `lib-*` or `bs-*`; the name `requeue`, `park` and the journal use |
| `os`, `stack` | string | what it is |
| `kind` | `library` \| `bootstrap` | |
| `run` | string (library) | the full run name |
| `bootstrap` | object (bootstrap) | `script` (in `testvm/realworld/`), `args` (list; placeholders `{SERIAL}`, `{KEYS}`, `{HOST}`, `{DIR}`, `{INPUT:NAME}`), `inputs` (list of `{"name", "dirs": [absolute dirs on farm hosts]}`), `with` (repo paths copied beside the script), `ok` (the last line a good run prints), `kexec_result` (only, and always, for a script that boots its installer by kexec: the line that installer writes in `RESULT` when it passed; `ok` is then the script's last line before the kexec), `limit_min` |
| `origin_serial` | string or null | the disk the run was taken on (library) |
| `lane` | `x13` \| `a100` \| `g3` | default: the lane whose serial is `origin_serial`; bootstraps dealt |
| `attended` | bool | a person types a passphrase at some boot of the row |
| `unlock` | `none` \| `drive` \| `own` \| `attended` \| `mybig512-label` \| `mybig512-xfs` | above |
| `drive_key` | string (optional) | the file of `~/.ssh/backshot1` lent to the drive as its key for this row (above) |
| `prompts` | int | passphrase prompts per typed boot (attended rows) |
| `first_boot_typed` | bool (bootstrap) | the install's first boot asks before adopt |
| `mode` | `cycle` \| `steps` | steps: attended, ostree, ABRoot, a baseline that says attended (cycle refuses it) |
| `halves` | list | library `["A","B"]`; bootstrap `["I","R"]` or `["I","R","B"]` |
| `import` | `copy` \| `none` (library) | copy: bs1-import-library brings it to the store; none: on the store already, record by `save-run` from the testbed's drive |
| `extra_checks` | list of ids | `xcheck` ids, below |
| `known_diffs` | `{HALF: [paths]}` | verify differences accepted before (Ubuntu 26.10's stale cache): a verify FAIL there is WAIT-USER, not PARKED |
| `adopt_before_b` | bool | Q8: adopt and restart between A and B |
| `table_row` | int | the old table's row |
| `est_min` | int | est.; basis in `notes` |
| `waiting` | string | set aside, and why: the driver skips the row |
| `notes` | string | |

**Classifying the 45 bootstraps.** A bootstrap row runs when the driver can do
it end to end from the stick, a person typing a passphrase at a boot being the
one exception (NEED-PASSPHRASE). Anything else a person must do, an input the
farm doesn't have, support that isn't on main, or hardware only another
testbed has sets it aside with `waiting`:

- 16 are covered by a library row (no reinstall): debian14, deepin, gentoo
  (two runs), guix, kaos, kdelinux, linuxlite, mageia, neon, nitrux, obarun, pika,
  slackware, steamos, tuxedo, void-zbm.
- 18 are bootstrap rows (six of them, g3's typed ones, wait for a laptop since
  2026-12-31: "g3 is hands-free only", below): alma, anduinos, centos, easyos, kubuntu, lmde7, lubuntu, mint27, mx, nobara,
  parrot, pclinuxos, pearos, peppermint, puppy, sparky, ultramarine, vitruvian. Six of them have a passing library
  run (Kubuntu, EasyOS, Puppy, pearOS, AlmaLinux, Peppermint), but on
  mybig512 alone: they are newer than the 2026-12-06 copy. If that later
  part of mybig512 is copied too, each can become a library row (Open
  points). Nobara has two library rows as well, both on the REST server:
  `lib-nobara-g3` (2026-12-20, the installer's btrfs layout) and
  `lib-nobara-lvm-g3` (2026-12-21, the default layout: LVM with the raw
  volume); `bs-nobara` stays, as the default layout's install.
- 11 wait: mocaccino, openmandriva, openmamba, q4os and antix came
  with their OS branches' early merge (2026-12-25), before their gates
  (docs/os-branches.md), and no testbed has run them; openkylin's two layouts
  (merged that day too, the gate met with the custom one) ran on the A100 by
  hand and have no estimate; xubuntu has its support on an OS branch not
  merged into main; zimaos's is merged (2026-12-16), but BackShot1 backs
  ZimaOS up offline only (`cycle-offline`), which bs1-all doesn't drive, and
  its row isn't filled in yet; rhel needs bko-holt support, a rehearsal and
  the user's DVD; FreeBSD (`bs-freebsd`) stays `waiting` in rows.json, as
  bs1-all doesn't drive the a100-bsd lane (its own stick, UFS drive and
  driver path): its four rows run by hand in a sitting of their own ("The
  FreeBSD block", below; since 2026-12-17).

Each waiting row names a lane for when it joins.

**g3 is hands-free only** (user, 2026-12-31). It is a desktop whose external
screen can't be relied on, so nobody can count on seeing a passphrase prompt
there. A laptop will replace it for the typed rows; g3 stays a testbed for rows
that need nobody: no encryption, or drive unlock with nothing typed at the
first boot.

- Seven rows that ran on g3 now wait for that laptop: `bs-alma`, `bs-centos`,
  `bs-ultramarine`, `bs-nobara` (typed at the first boot only),
  `bs-peppermint`, `bs-sparky` and `lib-linuxlite-g3` (typed at every boot).
  Linux Lite's backup came from g3's disk, so on the laptop it may need a fresh
  install first.
- Mocaccino, OpenMandriva and openmamba were waiting already, and need typing
  too: they also go to the laptop.
- When it has its conf, give the ten rows its `lane`, and clear the `waiting`
  of those that nothing else holds up. Until then they keep `lane` g3.
- g3 has a Pi that types since 2027-01-01, so its prompts no longer need to be
  seen, but for the two installers' (`bs-alma`, `bs-centos`). The rows wait all
  the same until the user says otherwise.
- Don't give g3 a new row that needs typing, nor a system's first restore: if
  the restored system doesn't start, nobody sees why.

**Extra-check ids** (`backshot1 xcheck`, run on the restored system after
verify; verify's own checks, the unlock check among them, aren't repeated):

| id | Passes when |
|---|---|
| `luks-uuid` | every LUKS device of `layout.json` has its UUID and LUKS version |
| `zpool` | `zpool status -x` healthy; pool names as `layout.json`'s (not `rpool_bko`) |
| `zfs-keystore` | the keystore zvol and the encryption root as the baseline's |
| `selinux` | Enforcing where the baseline was, and no AVC denial this boot but the OS's own at every boot (`OWN_DENIALS` in bs1-xcheck: Ultramarine's two, Bazzite's tuned `chcon`) |
| `plan-fresh` | (B) the attempt's `plan.txt`: the partition stage runs, nothing to release |
| `plan-rlm` | (B, Rocky) as `plan-fresh`, but releasing VG `rlm` is allowed |
| `check-boot` | `bs1-verify --boot RUN` passes (ostree's or deepin's default deployment, ABRoot's root, SteamOS's default slot) |
| `deployments` | `rpm-ostree status` lists the baseline's deployments |
| `pve` | `proxmox-boot-tool status` lists the ESP; pve-cluster and pveproxy active; `/etc/pve` mounted; root's `authorized_keys` link resolves |
| `zbm-bes` | both boot environments there; `/etc/hostid` the baseline's |
| `snapper` | `snapper list` the baseline's |
| `subvols` | the btrfs subvolumes of `layout.json` all present |
| `default-subvol` | btrfs's default subvolume the baseline's |
| `boot-entries-initrd` | every loader entry's initrd is on the ESP |
| `ukis` | each UKI on the ESP has its loader entry |
| `nixos-gen` | every `nixos-generation-N.conf` entry finds its kernel and initrd (Decision 4) |
| `efibootmgr` | `efibootmgr` is installed |
| `nvram-entry=LABEL` | an NVRAM entry LABEL exists |
| `recovery` | Pop's `/recovery` mounted and its loader entry there |
| `ro-root` | `/` is read-only (Aeon) |
| `raw-volume` | each raw volume of `layout.json` restored (its SHA-256 file matches) |

## Order

Within a lane, the rows that need a person come first, and rows.json's order
otherwise (the driver's `plan_lanes`, since 2026-12-19; before, only rows.json's
hand order did it, and a waiting row that joins sat after the unattended
ones). A row needs a person when its `attended` is true, its `unlock` is
`attended` (typed at each restored boot, B's after `adopt_before_b` aside), or
its `first_boot_typed` is (a bootstrap's install's first boot). The sort is
stable, so the order among those rows, and among the rest (Guix LUKS, then
the Aeon canary), is rows.json's. So the typing happens at the start, on three
machines at once; then the biggest layouts, then the rest; and each lane ends
on a row that needs nobody. `start` writes the order to the run's state:
`resume` keeps it, `requeue` puts its row first. Two cases it can't move: a
`mybig512-label` row turned "typed once" after it parked, which is requeued
when the fixer is done; and Guix LUKS (GRUB may ask), a `mybig512-label` row,
which rows.json keeps right after the attended block. `dry-run` prints how
many rows of each lane have a typed boot, that the lane's Pi types there, and
the rows where a person must all the same (the kexec installers). The order is
the same with a Pi: if it can't type, a person is asked, early.

- **a100:** Ubuntu 26.10's ZFS keystore (typed once at A; Q8 makes B
  hands-free), Manjaro's GRUB cryptodisk (two prompts at A's and at B's boot),
  Alpine LUKS (one each), Lubuntu, MX 25.4 and LMDE 7 (their installs,
  typed at the first boot only), Parrot (every boot; here, not on g3, where
  its login screen hangs from the second boot on, restored or not:
  docs/design/parrot.md); then Aeon, the canary (the newest L, the first
  `cycle --hold` and the first relabel); Bazzite, Proxmox, Void ZBM, Gentoo
  systemd LUKS, PikaOS LUKS (run pika-4-20261127-070909, the newest whose
  restore passed; 064355 isn't on mybig512); the other LUKS rows (Devuan to
  Artix OpenRC); KDE Linux (its own run, drive unlock); the plain ones;
  Gentoo OpenRC btrfs last. Guix LUKS goes right after Alpine, before Aeon
  (user, 2026-12-14: front-load whatever may need a person), as its GRUB may
  ask for the passphrase (rows.json).
- **x13:** Vanilla OS (typed once per restored boot, steps mode), KaOS (the
  same), Kubuntu (typed at its first boot only), pearOS (typed at every
  boot), Nitrux (its own run, typed once at GRUB at every restored boot,
  steps mode), Mint 27 (typed at its first boot only); then deepin (its own run, drive unlock; its rollback entry, typed
  and then a question to leave alone, isn't booted), SteamOS (its own run,
  no LUKS; its other slot isn't booted: `reboot-other` is no driver step),
  GNOME OS (its own run, its TPM2 token unlocks: unlock `own`; steps mode, as
  its baseline says attended; the older slot isn't booted),
  NixOS LUKS, Debian 13,
  CachyOS ZFS, Fedora 44, Ubuntu 24.04, Zorin, BigLinux; Alpine ext4 last.
- **g3:** nobody needed ("g3 is hands-free only", above): TUXEDO, Obarun,
  Debian 14 and Nobara's btrfs and LVM layouts (their own runs, drive
  unlock), AnduinOS, PCLinuxOS, EasyOS, Puppy, VitruvianOS.

The person's part of each lane is over once its last attended row has passed
its last typed boot: x13's takes longer, since a bootstrap's first
boot comes after an install of about 20 min (est.). By est_min (typed waits
not counted): a100's five typed boots fall in the first 80 min, about 15 min
apart, then the first boots of Lubuntu, MX and LMDE near 95, 150 and 200,
then Parrot's three (first boot, the restart after adopt, R's boot) from
about 245 to 265 (Guix's GRUB, if it asks, near 290); x13's eleven over
about 270 min: eight in the first 215, 15 to 25 min apart but about 75
between Kubuntu's first boot and pearOS's, then Nitrux's two near 230 and 250
and Mint 27's first boot near 270.

## The FreeBSD block

2026-12-17, F12 of docs/design/freebsd-bs1.md (D10). FreeBSD 15.1's four
layouts joined once each fresh install passed on the A100 (F8-F11,
2026-12-17; D10: a row joins once its fresh install passes). They are
**not in rows.json** (`bs-freebsd` stays `waiting`, its digest unchanged)
and **bs1-all doesn't drive them**: they run by hand with `backshot1 --on
a100-bsd` (README, "FreeBSD: the a100-bsd lane").

2027-01-02: the lane has no FreeBSD stick, so none of this can run until a new
one is named (README, "Testbeds").

A sitting of their own, on the A100 after its lane's last row (or before its
first). At the start the user unplugs the Linux stick, plugs in the FreeBSD
stick (`STICK_SERIAL` 20240418000000) and the lane drive `BS1BSD`
(`LANE_SERIAL` 0719940DA82A3D44, a root USB port, no hub) and boots the
FreeBSD stick by F12; the first row's bootstrap erases what the a100 lane
left. At the end: `release-drive` (the drive takes no SYNCHRONIZE CACHE),
the FreeBSD stick and the drive out, the Linux stick in and booted by F12.
Attended rows first (README, "Attended runs go first"), step by step; the
block ends on a row that needs nobody. The driver's sort ("Order") doesn't
reach these rows (not in rows.json): the table's order does it, rows 1 and 2
(the typed ones) first.

| # | row | layout | unlock | typed | mode | est. min | basis |
|---|---|---|---|---|---|---|---|
| 1 | `bsd-zfs-geli` | `zfs-geli` (GELIBOOT, onetime swap) | attended | 3: the install's first boot, the stick's loader, the restored system's | steps: to-stick, plan, phase2, reboot, wait-host, verify | 35 | F10: bootstrap to PHASE 1 OK 18 min; the round's steps about 10 min without the waits; `find-rescue` and `wait-host` again after each typed boot |
| 2 | `bsd-zfs-bootpool-geli` | `zfs-bootpool-geli` | drive (family F) | 1: the install's first boot (before adopt), F11's record; maybe a 2nd at the stick's loader, which may probe row 1's GELIBOOT disk (inferred from F10; F11's to-stick from F10's disk found the stick in about 2 min, no prompt recorded): stay for row 2's to-stick | `restart` after adopt (the typed boot isn't `drive`), then `cycle 1` | 25 | F11: bootstrap to adopt 5 min, the restart about 2 (up in 81 s), phase 1 5 min, the cycle 6 min; the three-boot check (drive present, absent: typed once, present) about 15 more, if repeated |
| 3 | `bsd-zfs` | `zfs` | none | 0 | `cycle 1` | 25 | F8: bootstrap to PHASE 1 OK 20 min with the tool root's first build (181 s), the cycle 6 min |
| 4 | `bsd-ufs` | `ufs` | none | 0 | `cycle 1` | 25 | F9: to-stick to RESULT PASS 26 min (install about 2, adopt 3, phase 1 5, the cycle 6) |

**MidnightBSD 4.1**, the same lane on the X13 (`--on x13-bsd`; its own lane
drive, serial in `x13-bsd.conf`), also outside rows.json and never driven by
bs1-all. Steps: docs/design/midnightbsd.md, "The run, step by step".

| row | layout | unlock | typed | round | min | record |
|---|---|---|---|---|---|---|
| `midnightbsd-ufs` | `ufs` | none | 0 | `cycle 1` | 25 | PASS on the X13 2026-12-28: 48,455 files, 0 unexpected; the cycle 6 min |
| `midnightbsd-zfs` | `zfs` | none | 0 | `cycle 1` | 25 | PASS on the X13 2026-12-28: 48,458 files, 0 unexpected; needs rustic-bko 0.12.0+backotter.14 |

About 110 min, plus the two swaps and typing waits (est.). Row ids are this
table's, not rows.json's. Each row is: to-stick from the last row's system
(the first row: F12 and `find-rescue`), `list` (mounts the drive), the
bootstrap on the stick, reboot, wait-host, adopt, (row 2: `restart`, then
`kenv bs1.unlock` shows `drive:disk1p1`), stage, preflight, phase1, then
the round. Row 1 needs `keys/disk-passphrase` on the drive (there since
F10; rows 1 and 2 read it): before row 1, `mdo test -s
/mnt/bs1-backup/backshot1/keys/disk-passphrase` on the stick after `list`;
if it is missing, run row 3 or 4 first and write it from that installed
system (README, "FreeBSD: the a100-bsd lane", GELI). PASS as F8-F11's:
RESULT PASS, 0 unexpected, the restored system booted by its own NVRAM
entry, BootOrder as before to-stick, no BootNext left; row 1 `UNLOCK=attended`, row 2 `kenv
bs1.unlock=drive:diskNpM` on the restored system.

## Tooling to build

Five pieces, each by a High-effort engineer, in parallel; then one High
review of all five (restore-output paths first: `--load-wipes`). The file sets
are disjoint. README edits belong to none of them: a docs step after the
review writes them (the new steps, the hold, the relabel, the driver).

| Piece | Owns (and nothing else) |
|---|---|
| a. bs1-hold | `testvm/realworld/backshot1/bs1-hold` (new), `testvm/test2/tests/test_bs1_hold.py` (new) |
| b. backshot1 steps | `testvm/realworld/backshot1/backshot1`, `testvm/realworld/backshot1/bs1-xcheck` (new), `testvm/test2/tests/test_bs1_steps.py` (new) |
| c. bs1-restore | `testvm/realworld/backshot1/bs1-restore`, `testvm/realworld/backshot1/bs1-qemu.py` (a `--load-wipes` pass-through to bs1-restore, for the rehearsals), `testvm/test2/tests/test_bs1_load_wipes.py` (new) |
| d. bs1-all | `testvm/realworld/backshot1/bs1-all/bs1-all` (new), `testvm/test2/tests/test_bs1_all.py` (new) |
| e. bs1-import-library | `testvm/realworld/backshot1/bs1-all/bs1-import-library` (new), `testvm/realworld/backshot1/bs1-all/rest-upload` (new), `testvm/test2/tests/test_bs1_import_library.py` (new) |

rows.json is this spec's; d validates it but doesn't edit it. Pieces a and b
meet at one point: b's `stage` lists `bs1-hold` and `bs1-xcheck`, and b's
`hold` step runs `bs1-hold` (a's contract). Pieces b and c meet at
`--load-wipes` (b passes it through; c gives it meaning). d calls only b's CLI;
e is alone. Scripts the controller runs work on Linux (Bigfoot) and under
macOS bash 3.2 and BSD userland (`backshot1` stays bash and keeps its 3.2
care, 05d788fd); Python is python3 stdlib only. Scripts on the testbeds are POSIX sh or bash as the file already
is.

Then, in order:

0. **Read-only checks and the tools** (the session, no wipe):
   - each lane: `backshot1 --on LANE where`, `drive-info`, `entries` (the
     baseline count), `list` (KaOS's, deepin's, SteamOS's and Nitrux's runs on the x13's drive,
     TUXEDO's on g3's, KDE Linux's on the A100's);
   - the tools: HoltTest2's static build of main's head and the promoted
     rustic-bko, into `~/backotter-work/bs1all/tools-STAMP/` with
     `SHA256SUMS` (`bs1-all start --tools DIR` takes it);
   - `~/.ssh/backshot1/rest-password` on the controller (Bigfoot);
   - `bs1-import-library --dry-run`, then the import itself (piece e);
   - `bs1-all check`, then `bs1-all dry-run`.
1. **The `--erase` path review** (the draft's item 1): b3af94d and d965dc5
   at today's bko-holt, one High review, the holt suite once in a warm dir.
2. **Rehearsals** (pick-host, in parallel): `bs1-qemu.py --load-wipes`
   (piece c) on `alpine324`,
   `nixos2605`, `ubuntu26-luks`, `cachyos-zfs`; the bs2 leftovers set
   strict (`bs2-host leftovers --run lo-load-wipes`); `bs1-all` against
   the fake backshot1 of its tests.
3. **The run:** `bs1-all start`, the session's Monitor on the journal.

## Interface contracts

Exit codes: 0 success; 1 failure (the step's `die`); 2 usage; others as named.
Every step prints the testbed and serial first, as today, and takes the
testbed's lock unless named read-only.

### a. `bs1-hold on|off|status` (piece a)

- On the drive as `backshot1/bs1-hold`, `#!/bin/sh`, POSIX (dash, busybox
  ash), as root on the installed system. No argument but the word; nothing
  read from the drive.
- **No systemd** (PID 1 isn't systemd, by its name, or its executable's when
  started as init; never `/run/systemd/system`, which KaOS's dinit makes;
  2026-12-14): every word prints `HOLD=none` and exits 0.
- **`on`:** in order, each step only if not done already (idempotent):
  1. a transient unit `bs1-hold-inhibit.service` running `systemd-inhibit
     --what=sleep:idle:handle-lid-switch --who=BackShot1 --why=BackShot1All
     --mode=block sleep infinity` (`systemd-run --unit=bs1-hold-inhibit
     --collect`);
  2. `systemctl mask --runtime` of `sleep.target suspend.target
     hibernate.target hybrid-sleep.target suspend-then-hibernate.target`;
  3. for each unit of `HOLD_UNITS` that is loaded (LoadState not
     `not-found`) and not masked already: stop it if running (ActiveState
     `active`, `reloading` or `refreshing`, or `activating` in SubState
     `auto-restart`), then `mask --runtime`. One `activating` or
     `deactivating` (a oneshot updater at work: `systemctl is-active` calls
     it not active) is waited for, never stopped, since a TERM in mid-dpkg or
     mid-rpm leaves the system half upgraded: up to `BS1_HOLD_WAIT` seconds
     (1800) each, then masked all the same and a failure (exit 1). A timer's
     own job that the list doesn't name (its `Triggers`, e.g.
     `dnf-automatic.service`) is waited for the same way once the timer is
     masked. `HOLD_UNITS`: `apt-daily.timer apt-daily.service
     apt-daily-upgrade.timer apt-daily-upgrade.service
     unattended-upgrades.service dnf-makecache.timer dnf-makecache.service
     dnf-automatic.timer dnf-automatic-install.timer
     dnf-automatic-download.timer dnf-automatic-notifyonly.timer
     dnf5-automatic.timer packagekit.service
     packagekit-offline-update.service fwupd-refresh.timer
     pamac-mirrorlist.timer pamac-cleancache.timer tuxedo-tomte.timer
     tuxedo-tomte.service transactional-update.timer rebootmgr.service
     pve-daily-update.timer pop-system-updater.service
     mintupdate-automation-upgrade.timer
     mintupdate-automation-autoremove.timer snapd.service snapd.socket
     cachyos-rate-mirrors.timer`.
     None of bs1-common's `UPDATERS`, `SNAPSHOTTERS`, `UPDATER_DAEMONS`,
     `SYSUPDATE_MASK` may be in it (a test parses bs1-common and checks);
  4. each user unit of `USER_UNITS` (`gnome-software.service`) that the
     system has and nobody masked: `systemctl --global mask --runtime`, then
     each running user systemd reloads and stops it. GNOME Software updates a
     user's Flatpaks by itself about a minute after the login: Vanilla OS,
     which logs its user in at the boot, failed its verify on x13 so on
     2026-12-31. The user's systemctl runs by `runuser`, or by `setpriv`
     where there is none (GNOME OS, x13, 2027-01-01).
  5. each unit of `FINISH_UNITS` (`pear-firmware-realign.service`) that is
     loaded and not masked: waited for (up to `BS1_HOLD_WAIT` seconds, a
     failure after that), its start too if that is still a job of the boot's,
     then masked. Never stopped: it is `Type=simple`, so active while its
     pacman works. See docs/design/pearos.md, "BackShot1All on x13".
  It records each change, as it makes it, in `/run/bs1-hold/state` (lines
  `inhibit`, `masked UNIT`, `stopped UNIT`, `usermasked UNIT`; written by temp
  and rename), one
  line per action on stdout, then `HOLD=on`. Exit 0; 1 if any action failed
  (what was done stays recorded, so `off` undoes it); 3 not root.
- **`off`:** from the state file alone: unmask what it masked, start again
  what it stopped if that is a `.timer`, a `.socket`, `snapd.service` or
  `packagekit.service`, stop `bs1-hold-inhibit`, delete the state. Prints
  `HOLD=off`. Exit 0, 1 if any of it failed. No state file: `HOLD=off`,
  exit 0.
- **`status`:** `HOLD=on|off|none` and the state's lines; exit 0 for `on`
  or `none`, 1 for `off`.
- Writes only under `/run` (and systemd's runtime units there).

### b. backshot1's new steps and options (piece b)

All with `--on LANE` (or a conf's path, such as the driver's derived
mybig512 conf). New and changed:

- **`stage TOOLS_DIR`** and its `stage_tree`: the file list gains `bs1-hold`
  and `bs1-xcheck`. **`stage --rescue TOOLS_DIR`** now also on a Linux lane:
  the same tree as `stage`, through the stick (sudo), the drive mounted by
  label; machine_check rescue first. Exit as `stage`.
- **`hold on|off|status`:** runs the drive's `bs1-hold WORD` on the installed
  system (machine_check host). The drive without `bs1-hold`: "stage first",
  exit 1. Otherwise bs1-hold's exit status. `status` is read-only (no lock).
- **`cycle NAME|--phase1 COUNT --erase-serial SERIAL [--hold]
  [--load-wipes] [--reformat MOUNT=TYPE]...`:** `--hold` runs `hold on`
  after `wait-host` and before `verify` each round; its failure fails the
  round at `hold`. `--load-wipes` goes to `plan` and `phase2`.
- **`plan NAME [--load-wipes] [--reformat ...]`, `phase2 NAME
  [--load-wipes] [--reformat ...]`:** `--load-wipes` passed to bs1-restore.
- **`wait-host`:** gives up after `BS1_WAIT_HOST` seconds (default 600).
- **`find_host` falls back to the MACs:** when no name in HOSTS reaches a
  system with this testbed's disk, it sweeps the network as `find-rescue`
  does (the testbed's `ONBOARD_MACS` and the shared adapters), tries root
  with the pinned key on each address, and takes the first whose disk is the
  conf's serial (not the stick: no `/cdrom/.disk/backotter.json`). The
  stick's address (`$STATE/rescue-ip`) is left out while the stick may be
  there (its sshd refuses root, then drops the controller for a while);
  once `reboot` has restarted the stick (`$STATE/rescue-gone`, removed when
  find-rescue finds a stick) it is asked too, last: the stick and the
  installed system share the onboard MAC and mostly get one DHCP lease, so
  the restored system answers there. The
  address is cached in `$STATE/host-ip` and tried first next time, always
  rechecked; at most one sweep a minute. **`find-host`** (read-only) does it
  and prints `HOST=ADDRESS` and `NAME=HOSTNAME`; exit 0, or 1 if none.
- **`where`** (read-only): `WHERE=host` and `HOST=...` if the installed
  system with this disk answers, else `WHERE=rescue` and `RESCUE=...` if
  find-rescue finds this testbed's stick, else `WHERE=none`. Exit 0.
- **`entries`** (read-only): on the installed system, `ENTRIES=N`, the
  `Boot####` variables counted as `cycle` counts them. Exit 0, 1 if it
  can't.
- **`drive-info`** (read-only): wherever the testbed is (installed or
  stick), key=value lines: `WHERE=host|rescue`, `LABEL=` (the drive's label
  now), `MODE=own|mybig512` (the drive's `keys/label-mode`, `own` if
  absent), `FREE_MIB=`, `KEY=present|absent` (`keys/disk-passphrase`),
  `BKO_HOLT_SHA256=`, `RUSTIC_SHA256=` (the drive's `bin/`), `STAGED=yes|no`
  (`bs1-hold` and `bs1-xcheck` there). Exit 0, 1 if the drive isn't found.
- **`drive-label mybig512|mybig512-xfs|own|status`**, run with the testbed's own conf
  (never a derived one): finds the drive's partition by `LABEL=` the conf's
  `BACKUP_LABEL` or `mybig512`, on the testbed's own stick (the disk holding
  its BACKOTTER partitions), ext4 only.
  - `mybig512`: refuses (exit 4) if `KEYS/mybig512-disk-passphrase` (on the
    controller) is missing or empty, or if another device already has
    `LABEL=mybig512`. Then `e2label` it `mybig512`; on the drive,
    `keys/disk-passphrase` to `keys/disk-passphrase.own` (once), mybig512's
    passphrase written in its place (umask 077, through SSH's stdin, never an
    argument), `bs1.conf` to `bs1.conf.own` (once) and `BACKUP_LABEL=mybig512`
    in `bs1.conf`, `keys/label-mode` = `mybig512`. Each piece is skipped if
    done, so it resumes after an interruption.
  - `mybig512-xfs`: for a stick with a key partition ("The key partition"):
    refuses (exit 4) without one, or if the key on it isn't mybig512's. The
    drive's key is swapped as above; its label and `bs1.conf` are its own.
  - `own`: the reverse, from the `.own` files; `keys/label-mode` removed.
  - `own KEYFILE`: `own`, then `KEYS/KEYFILE` (`*-disk-passphrase` or
    `*-recovery-key`) in place of `keys/disk-passphrase`, whose own goes to
    `.own`; `keys/label-mode` = `own+KEYFILE`. Exit 4 if KEYFILE is missing.
  - `status`: `LABEL=`, `MODE=`, and `KEYPART=` if the stick has a key
    partition (`drive-info` says so too). Read-only.
  - Exit 0 done or already so; 1 failed; 4 refused; 2 usage.
- **`key-part plan|make --stick-serial SERIAL`**, **`key-part status`**: "The key
  partition". `plan` and `make` from the stick only. Exit 0 done; 1 failed (run
  `make` again: it goes on from there); 2 usage; 4 refused, nothing changed.
  `status`: 0 only when the partition is there with mybig512's key (`KEY=ok`).
- **`put-run --if-missing NAME`:** as `put-run`, but exit 0 with "on the
  drive already" when the drive has it.
- **`restart`:** on the installed system: release the drive's mounts, then
  `systemctl reboot` (or `reboot`), then `wait-host` (its `BS1_WAIT_HOST`).
  Exit: wait-host's.
- **`bootstrap ROWID SCRIPT --erase-serial SERIAL [--with PATH]...
  [--input SRC]... [--ok MARKER] [--limit MIN] -- ARGS...`:** on the stick
  only (machine_check rescue; exit 3 if the testbed isn't on its stick).
  `--erase-serial` must be the conf's (the bootstrap erases it).
  - Copies `testvm/realworld/SCRIPT` and each `--with` file (repo paths, put
    beside the script) into the drive's `backshot1/bootstrap/ROWID/`.
  - Each `--input SRC` is `HOST:/abs/path` (an ssh target of
    `testvm/hosts.json`) or a local path; its sha256 is read where it is,
    and it is copied in only if the drive lacks a file of that name and
    sha256, streamed through the controller (`ssh HOST cat | ssh stick
    "sudo sh -c 'cat >...'"`), then checked again there. Any input missing,
    short or with the wrong sha256: exit 4, nothing erased.
  - ARGS placeholders: `{SERIAL}` the conf's serial, `{KEYS}` the drive's
    `backshot1/keys`, `{HOST}` the conf's `SOURCE_HOST`, `{DIR}` the row's
    directory on the drive, `{INPUT:NAME}` that input's path there.
  - Runs `bash SCRIPT ARGS` as root, apart from the session (setsid), its
    output to `/run/bs1-bootstrap/ROWID.log` and its status to
    `/run/bs1-bootstrap/ROWID.exit`; polls every 20 s; gives up after
    `--limit` minutes (default 120): exit 5, the bootstrap may still run.
  - Success: status 0 and the log's last non-empty line equal to `--ok`.
    Then the log goes to the drive's row directory and to
    `$STATE/bootstrap-ROWID.log` on the controller, and the last 30 lines
    are printed. Exit 0; any other end, exit 1 (the disk may be wiped).
  - **`--kexec`** (needs `--ok`): SCRIPT's last act is to boot an installer
    by kexec, 3 s after its last line, so the stick's system and its `/run`
    go, and the installer restarts the machine by itself. Before SCRIPT
    starts (a failure: exit 1, nothing erased): the stick's switch to
    "internal" where the conf has `STICK_SWITCH`; a BootNext still pending
    deleted, and said; the stick's boot id and the row's `install-*`
    directories so far in `$STATE/kexec-ROWID`. Then, not a 20 s poll: a
    remote command that waits for the exit file (a minute a call, again and
    again up to `--limit`) and answers with the status and the log at once.
    Status 0 and `--ok`: `KEXEC=seen`, exit 0, the log on the controller
    alone (the drive is the installer's now), `$STATE/rescue-gone` as
    `reboot` sets it. The stick gone with no status read (9 tries, 1.5 to 3
    min, or a new boot id): `KEXEC=unseen`, exit 0, for `wait-install` to
    judge. A failure is as without `--kexec`.
- **`wait-install ROWID --result MARKER [--limit MIN]`** (default 180): after
  `bootstrap --kexec`, in place of `reboot` and `wait-host`. Changes nothing,
  so it can be run again. Every 20 s it asks the stick (by its login; never
  root there while it answers), then the installed system (`host_up`), then,
  every 2 min, looks for the stick at another address.
  - The stick in the recorded boot: SCRIPT still running, it waits; ended
    with 0 for 120 s, the kexec never happened; ended otherwise, it failed.
    Exit 1.
  - The stick in a new boot: exit 1 with the installer's RESULT; if that is
    MARKER, only the boot order is wrong, and `reboot` starts the system.
  - The installed system: exit 0 when the one `install-*` directory that
    wasn't there before has MARKER in `RESULT`, printed as `RESULT=`. A
    different or missing RESULT, no new directory (an old system may be what
    answers) or two: exit 1, saying which.
- **`xcheck RUN [--half A|B|R] ID...`** (read-only on the system, no lock
  needed): runs the drive's `bs1-xcheck` on the installed system, which
  reads `runs/RUN/layout.json`, `baseline/` and, for the `plan-*` ids, the
  newest attempt's `plan.txt`; prints `XCHECK ID PASS|FAIL|NA DETAIL` per id
  (NA: the check doesn't apply, said why). Exit 0 none FAIL; 1 some FAIL;
  2 an unknown id. The ids are the table above.

### c. bs1-restore (piece c)

- **`--load-wipes`** (with `--plan-only` too; Linux only, exit 2 on FreeBSD).
  The script's own release and wipe are skipped: the per-disk `vgchange
  -an`, `mdadm --stop`, `zpool export`, the "still active" check, both
  `wipefs` loops and the `blockdev --rereadpt` that follows. `bko-holt load
  --erase` releases any holders, zeroes the ends and writes the table
  itself. The serial check right before the commit, the nothing-mounted
  check, the plan's bystander and other-disk guards and `--only-disk` all
  stay.
- With `--load-wipes` it refuses, before anything is erased, unless
  `plan.txt` shows the partition stage will run, and fails after the commit
  if the partition, format or restore stage reports "done already" (the
  `# ---- STAGE: done already` lines the boot stage's check reads; the
  engineer confirms the exact markers from load's output).
- Over a restore from earlier in the same boot of the stick whose LUKS2
  headers the backup kept (deepin, GNOME OS, Ubuntu Core), load's plan
  refuses, and bs1-restore runs `--only partition --commit` by itself first
  (holt-json.md, `remake_after_restore`). With `--load-wipes` that run is
  the wipe: its dry run (`plan-erase.txt`, not a `plan.json`) has to show
  the partition stage, load's log has to show the disk zeroed after it, and
  "partition: done already" is then right for the run that follows.
  Without kept headers the text plan passes over that restore, and with
  `--load-wipes` load's `--json` plan refuses it instead
  (`remake_after_restore`: the restore began on the disk this session,
  its table recorded, so no partition stage), or `other_snapshot` where that
  restore was of another backup (the text plan refuses that too, and stops
  bs1-restore without `--load-wipes`). Refused for that alone (every
  problem one of those codes, on the internal disk; bs1-restore's
  `remake_refusal`), bs1-restore takes the same way, `plan-erase.txt`
  and `--only partition --commit` first; any other problem in the `--json`
  plan still stops it before anything is erased.
- The attempt directory gets a file `load-wipes`, and the log says "the
  script's release and wipe skipped: bko-holt load --erase does them".
- **In every mode**, `--plan-only` included, after the `bko-holt --version`
  line: `rustic-bko --version`, and both binaries' sha256 (`sha256sum`;
  FreeBSD `sha256 -r`), by `run` as bs1-backup does.
- Exit codes unchanged (0 PASS, otherwise FAIL; 2 usage).

### d. bs1-all, the driver (piece d)

`testvm/realworld/backshot1/bs1-all/bs1-all`, python3 stdlib, on the
controller (Bigfoot; the Mac can). It calls only `testvm/realworld/backshot1/backshot1`
(env `BS1ALL_BACKSHOT1` overrides the path, for tests), never ssh itself,
except the REST free-space probe below and a bootstrap's inputs' lookup.

**CLI**

    bs1-all start [--lanes x13,a100,g3] [--only ROW...] [--rows FILE] [--tools DIR]
    bs1-all resume [RUNID]
    bs1-all status [RUNID] [--json]
    bs1-all requeue ROW [--from A|B|I|R] [--restage] [RUNID]
    bs1-all park ROW [--reason TEXT] [RUNID]
    bs1-all continue LANE go|park|retry [RUNID]
    bs1-all stop [LANE] [RUNID]
    bs1-all dry-run [--lanes ...] [--only ROW...] [--rows FILE]
    bs1-all check [--lanes ...] [--only ROW...] [--rows FILE]

A lane whose conf says `TESTBED_READY=no` (as g3's did on 2027-01-01) is left out of
`start`, `dry-run` and `check`, with a line that says so; naming it (`--lanes`)
or a row of it (`--only`) is refused. `resume` leaves it out too, with a line
there and in the journal, and keeps its queue: a resume once the conf says yes
goes on with it. `ALL-DONE`'s `left=N` counts its rows.

RUNID defaults to `latest`. Exit 0; 1 a refusal (said why), or `check`
found something missing; 2 usage.

- `start`: refuses while another driver of any run is alive (its `pid`
  file). Validates rows.json (fields and types above; ids unique; lanes known;
  library rows have `run` and `origin_serial`, bootstrap rows `bootstrap`).
  `--tools DIR` (required) holds `bko-holt`, `rustic-bko` and
  `SHA256SUMS` matching them. Makes `RUNID` (UTC `YYYYMMDD-HHMMSS`) and the
  `latest` symlink, starts one lane process per lane, writes
  `ALL-DONE` when all end. It refuses while `check` lists anything. It
  keeps the controller awake: on macOS under `caffeinate -dims`, on Linux
  under `systemd-inhibit --what=sleep:idle --mode=block` (probed first; if
  absent or refused, a warning and on); once: `BS1ALL_CAFFEINATED=1`.
- `resume`: as start, from the run's state. A row that was in a step that
  changes something (bootstrap, phase1, to-stick, phase2, reboot, restart,
  adopt, stage, drive-label, put-run) is parked "interrupted at STEP"; one in
  a read-only step (where, drive-info, entries, plan, preflight, unlock,
  wait-host, wait-install, verify, check-boot, xcheck, hold) runs that step
  again. Between `bootstrap --kexec` and the installed system no system
  answers, so there `resume` goes straight on, with no `where` and no
  question that would send someone to boot the stick under the installer.
- `requeue`: the parked row goes to the front of its lane's queue, from its
  first half or `--from`; `--restage`: the lane runs `stage` (or `stage
  --rescue`) with the run's `tools/` before it, for a fix that changed a
  tool (the session puts the new build in `tools/` first; its sha256 goes in
  the journal). `park`: a queued row, never the running one (refused).
  `continue`: writes the lane's `continue` file. `stop`: the lane (or all)
  stops at its next step boundary; a running step is never killed.
- `dry-run`: no ssh, no state; prints for each lane its rows in order and
  each row's backshot1 command lines (B's and R's run as `<RUN of phase1>`),
  the rows skipped and why (`waiting`, no controller record, input dirs), and
  the lane's est. minutes; first, `check`'s list.
- `check`: no ssh, no state, no testbed: the controller's missing tools and
  keys in one list, and notes ("The controller: Bigfoot"). Exit 1 if
  anything is missing.

**State:** `~/backotter-work/bs1all/RUNID/` (`BS1ALL_HOME` overrides the root):

- `run.json`: rows file and its sha256, lanes, git HEAD, tools' sha256, start
  time; `rows.json`, the copy used; `pid`; `journal`, every lane's lines;
  `state.lock` (flock, held by whoever changes a lane's state).
- `LANE/state.json` (temp and rename): `queue` (ids), `current` (`row`,
  `half`, `step`, `since`), `done` (id to halves passed and run names),
  `parked` (id to `step`, `log`, `at`, `reason`), `label_mode`,
  `entries_baseline`, `where`, `claim_doubt`; `LANE/journal`, the lane's own lines;
  `LANE/bs1-state/` (`BS1_STATE`); `LANE/logs/ROW/NN-STEP.log`, each
  step's whole output; `LANE/WAIT-USER` (the question, while waiting);
  `LANE/continue`; `LANE/pid`.
- `confs/LANE-mybig512.conf`: the lane's conf with `BACKUP_LABEL=mybig512`.
- `tools/`: the build staged.

**Journal line:** `ISO-TIME LANE ROW STEP STATUS DETAIL`, UTC
`2026-12-14T10:00:00Z`, one `write()` of under 4 KiB, `-` for an empty
field. STEP is `HALF.step` (`A.cycle`, `B.phase1`, `I.bootstrap`, `R.xcheck`)
or `lane.start|lane.claim|lane.end|label|stage|inputs`. STATUS is one of `START`, `OK`,
`FAIL`, `PARKED` (DETAIL: the failed step and its log path), `WAIT-USER`,
`NEED-PASSPHRASE`, `TYPED` (DETAIL `by PI, try N`, as `by x13keyboard, try 1`), `CONTINUE`,
`ALL-DONE` (LANE and ROW `-`; DETAIL `passed=N parked=N waiting=N`). The
session's Monitor turns `NEED-PASSPHRASE`, `WAIT-USER`, `PARKED` and
`ALL-DONE` into push notifications.

**The lane loop** (one process per lane; it holds the testbed's lock on fd 9,
the file `~/backotter-work/backshot1-locks/SERIAL.lock`, for its whole life
and passes fd 9 to every backshot1 it starts, so another session's driver is
refused; env `BS1_STATE`, `BS1_RESTORE_LIMIT=90`). Another controller's is
refused by the testbed's **claim** on Chopin (`bs1-claim`; README.md,
"Testbeds"), which the lane takes next:

- Refused at the start, it asks WAIT-USER, as for the lock (`retry` once it is
  settled, `park` ends the lane).
- Refreshed every 30 min as long as the lane lives, also while it waits in
  WAIT-USER for days. A refresh that fails, whatever the reason, is said
  (`lane.claim FAIL`), stops nothing and is tried again within 10 min.
- Asked for again before each step that takes backshot1's own lock: more than
  the steps a resume parks (`verify`, `hold` and `wait-install` too), and
  lane.end's. Lost (the user forced it elsewhere), or Chopin unreachable with
  less left of the claim than the step needs (README.md, "Testbeds"):
  WAIT-USER before that step, `park` parking the row.
- Released at the lane's end (done, stopped or ended by the user), unless a
  backup or restore is seen running on the testbed, or it answers but can't
  say. After a failed or interrupted `phase1`, `phase2`, `cycle`, `bootstrap`
  or `wait-install`, or once a kexec installer was started, only if the
  testbed answers that nothing runs. That doubt is `claim_doubt` in the lane's
  state.json, so it outlasts stops and resumes; only that answer clears it.
  Killed or crashed, the lane leaves the claim to run out (12 h).
- What `bs1-claim` said is in `LANE/claim.log`.

The loop:

1. **lane.start:** `where` (none: WAIT-USER "boot LANE's stick or its
   system"); `stage TOOLS` (or `stage --rescue TOOLS` from the stick);
   `drive-label own` unless already; `drive-info` (KEY must be present,
   else WAIT-USER); `entries` when on an installed system (the baseline).
   Rows whose record isn't on the controller (library) are taken out at
   start with `PARKED` "no record: run bs1-import-library" (import `copy`)
   or tried by `save-run RUN` from the drive (import `none`).
2. **Each row**, its halves in order; every step a `backshot1 --on CONF`
   call, CONF the derived mybig512 conf while the row's `unlock` is
   `mybig512-label`, else the lane's. First the label: `drive-label mybig512`,
   `mybig512-xfs`
   or `own` as the row wants (with the lane's own conf). Library rows:
   `put-run --if-missing RUN`.
   - Cycle mode, as in Approach. Steps mode: `to-stick` (skipped when
     `where` says rescue), `plan`, `phase2`, `reboot`, `wait-host`, `hold
     on`, `verify` (ostree's and ABRoot's boot check is the `check-boot`
     extra check).
   - A cycle half whose run's record on the controller (A's library run;
     B's phase 1 run, which phase 1 saves there) has a `baseline/unlock.txt`
     that says attended parks at `A.cycle` or `B.cycle` before cycle runs:
     cycle refuses that run ("restore it by hand"), and the row's mode
     should be steps (its unlock attended too if someone types). That was
     lib-gnomeos-x13's case (2026-12-23). On a lane with a Pi the half runs by
     its steps instead, and the journal says so: after an A that the Pi typed at,
     B's backup says attended.
   - After every `reboot`/`restart` into a system whose boot is typed (an
     attended row's restored boot, a bootstrap's first boot), the driver runs
     `wait-host` with `BS1_WAIT_HOST=2700` and, if the system hasn't
     answered 90 s after the reboot, writes `NEED-PASSPHRASE` ("type
     keys/disk-passphrase at LANE: N prompts"). `wait-install` gets the
     row's `limit_min` plus those 45 min (plus 10 when nobody types), and
     its line comes after 360 s (`BS1ALL_KEXEC_GRACE`; the installers took
     about 6 min in QEMU). It says that the installer runs first and that
     the screen will ask: the driver can't see which of the two it is.
   - On a lane whose conf has `TYPIST` (x13, a100 and g3: a Raspberry Pi that
     is a USB keyboard; README.md, "The Pi that types"), `wait-host` and
     `restart` of a typed boot also get `BS1_TYPE_KEY=drive`: backshot1 finds
     the file in `~/.ssh/backshot1` that matches the drive's
     `keys/disk-passphrase`; if none does, it types the conf's backups
     (`TYPIST_BACKUP`) alone, and gives up at once if there are none. That holds for
     a library row with import `copy` too: a restored volume gets the key that
     is on the drive, which is mybig512's for a `mybig512-label` or `mybig512-xfs` row and the
     drive's own for any other. The driver
     reads the step's log for backshot1's `TYPIST=` lines: `typed N` becomes
     `TYPED` (with the file's name for a backup), and `gave-up WHY` becomes `NEED-PASSPHRASE` at once; the 90 s
     don't count there. `wait-install` stays a person's: nothing shows when the
     installer ends, and the keys might go into it.
   - **A boot that should open by itself** (`wait-host`, `restart` or `cycle` of
     any other row) gets `BS1_TYPE_KEY=no` if the row's `unlock` is `none`. On an
     encrypted one, a lane with a Pi adds `BS1_TYPE_KEY=drive BS1_TYPE_LATE=yes`:
     should it ask, the Pi types from 4 min after the restart (2027-01-01: Void,
     PikaOS and Devuan stood at their prompt until wait-host gave up). Where the
     half runs by its steps because its run's `unlock.txt` says attended, it gets
     `BS1_TYPE_LATE=no`, so the Pi types as early as at a typed boot (PikaOS's B
     waited 4 min at its prompt, 2027-01-02). The
     journal's `TYPED` then ends in "at a boot that should have needed no one",
     and the row's last line names those steps. `NEED-PASSPHRASE` comes only if
     all the Pi's tries failed. `verify` judges the unlock as strictly as before,
     but for the old runs that look for an XFS drive (README.md, "The Pi that
     types").
   - Before each `phase1` and `bootstrap`: `drive-info` FREE_MIB at least
     4096 (plus the inputs' size for a bootstrap), else WAIT-USER; the REST
     store's free space at least 200 GiB, else WAIT-USER: on Bigfoot
     (the store's directory there) `df -Pk
     /media/DantePool/backotter-backshots`, elsewhere `ssh m@chopin.local
     ssh -o BatchMode=yes m@bigfoot.local df -Pk ...` (only Chopin talks to
     Bigfoot); if the probe itself fails, an `OK` line "rest-free unknown"
     and on.
   - After each A, R and B: `entries`; more than 8 above the baseline:
     WAIT-USER (delete the copies). Then `xcheck`.
   - `adopt_before_b`: `adopt`, `restart`, `unlock` (must say `drive`)
     between A and B.
   - Bootstrap rows: `bootstrap` with the row's fields (inputs found by
     asking the enabled hosts of `testvm/hosts.json`, in order, for each
     `dirs/NAME`; none has it: PARKED at `I.inputs`, nothing erased), then
     as in Approach.
3. **A failure** (any step's nonzero exit, or `unlock` not the row's): the
   row is PARKED, then `where` decides the next row's start: installed
   system: as usual; rescue: the next row's A runs in steps mode without
   `to-stick`, and a bootstrap row starts there anyway; none: WAIT-USER
   ("LANE shows no system: boot its stick: F12, on g3 Esc at 'leaving the
   stick'"). A verify FAIL on a row with `known_diffs` for that half is
   WAIT-USER instead, the system left as it is: `continue LANE go` accepts
   it and the row goes on, `park` parks it, `retry` runs verify again.
4. **WAIT-USER:** the lane writes `LANE/WAIT-USER` and the journal line, then
   waits for `LANE/continue` (read and deleted; `go` by default).
5. **lane.end:** `drive-label own`, `hold off` if on an installed system, the
   claim released (above), `lane.end OK done=N parked=N`.

### e. bs1-import-library (piece e)

`testvm/realworld/backshot1/bs1-all/bs1-import-library`, python3 stdlib, on
the controller (Bigfoot; the Mac can); it drives the source host over ssh and sends `rest-upload` (python3
stdlib) there for the copy. The REST server's `rest/` tree belongs to
`restic-rest-server` (mode 2750, group m), so a file copy as m couldn't
write it; the copy goes through the REST protocol instead, as every BackShot1
client reaches the store, from the source host (Chopin, the one host that
talks to Bigfoot). The repository arrives byte for byte (same config, keys,
packs, so the same password and snapshot IDs), owned by the server.

    bs1-import-library [--rows FILE] [--only ROW|RUN...] [--source [HOST:]DIR]
                       [--rest URL] [--rest-password FILE] [--sudo auto|yes|no]
                       [--check none|structure|read-data] [--rustic PATH] [--dry-run]

- Defaults: `--rows` this directory's rows.json; `--source
  m@bigfoot.local:/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1`
  (mybig512's copy on Bigfoot; DIR holds `runs/` and `keys/`; until
  2026-12-14 `m@chopin.local:/mnt/mybig512/backshot1`, the drive itself); a
  source on this machine (HOST its own name or `localhost`, no user or this
  user, or a bare `/DIR`) is run here with `sh -c`, any other over ssh;
  `--rest` the `BACKUP_REPO` of `a100.conf`; `--rest-password
  ~/.ssh/backshot1/rest-password`; `--check structure`; `--rustic
  ~/backotter-work/bko-bin/linux/rustic-bko` on the source host, or
  `linux-arm64/` when `inspect` says it is arm64 (Bigfoot) (`~` the ssh
  user's, also under sudo); `--sudo auto`.
- **sudo on the source host.** mybig512's `keys/` (0700) and every
  `runs/RUN/repo-password` (0600) are root's, which m can't read (the first
  dry run said "the source has no keys/disk-passphrase" for that reason,
  2026-12-14). The first `inspect` runs as the ssh user and counts, per
  run, the files the copy, check and record would read that it can't, and
  says whether `keys/disk-passphrase` is unreadable. `--sudo auto`: if any,
  and `sudo -n true` works there, every later `rest-upload` and the
  passphrase's `cat` run under `sudo -n` (it only reads; rustic-bko with
  `--no-cache`), and `inspect` runs again so; if sudo is refused, those runs
  fail at the source's checks (nothing sent) and the passphrase is
  `unreadable`. `--sudo yes`: always; `no`: never.
- **Which runs:** rows with `kind` library and `import` copy (and `--only`).
- **Per run**, each step refusing for that run (the others go on):
  1. source: `runs/RUN/repo/config`, `layout.json`, `PHASE1_OK` (equal to
     `layout.json`'s sha256), `repo-password`; `origin_serial` appears in
     `layout.json`. RUN must match `^[A-Za-z0-9][A-Za-z0-9._+-]*$`.
  2. REST state, by HEAD and GET of `BASE/RUN/config`: absent: create
     (`POST BASE/RUN/?create=true`); present and the same bytes as the
     source's: resume (list each type with the v2 API, upload what's missing);
     present and different: refuse ("a different repository is there").
  3. upload by `rest-upload` on the source host: `data`, `index`,
     `snapshots`, `keys`, then `config` last, so a partial copy is never a
     repository; a file there of the right size is skipped, of another size:
     refuse. Never `DELETE`; never a path outside `BASE/RUN/`. The REST
     password reaches `rest-upload` on its stdin, never an argument or a file.
  4. check, on the source host: rustic-bko `check` (or `check
     --read-data`, or none) against the REST copy, and `snapshots --json`
     of the source and of the copy compared (same IDs), the password given
     as `bs1-rustic` gives it (in `RUSTIC_REPOSITORY`), the repository's own
     by `--password-file` from the source's `repo-password`. Read-only.
  5. record on the controller, in `~/backotter-work/backshot1-runs/ORIGIN_SERIAL/RUN`
     (`BS1_RUNS_DIR` as backshot1 reads it): the source's `runs/RUN` without
     `repo/`, `restores/`, `rawpart-stage/`, `rawvol-stage/` (tar over
     ssh into a temp dir beside it), plus `repo-url` (`BASE/RUN`) and
     `bs1all-import.json` (`source`, `imported`, `repo_url`, `files`,
     `bytes`, `config_sha256`, `check`, `drive_label: "mybig512"`), by
     `save_run`'s rules: directories 0700, files 0600, over 512 MiB without
     baseline files of 1 MiB or more (`backshot1-left-out`), the same checks
     as `saved_check`. A record already there that is the same: kept; that
     differs: the new one goes beside it as `RUN.differs-STAMP` and the run
     fails.
- **Once:** the source's `keys/disk-passphrase` to
  `~/.ssh/backshot1/mybig512-disk-passphrase` (0600, by ssh's stdout, never
  printed); one there that differs: refuse.
- **`--dry-run`:** reads the source and the REST state (HEAD, GET of
  `config` and lists only) and prints per run: its size, what is on the
  store, what would be uploaded, whether the record exists; writes nothing,
  anywhere.
- Leaves nothing on the source host (its temp dir removed on any exit).
- Exit 0 all runs done or already so; 1 some failed (a summary line each); 2
  usage; 3 the source or the store unreachable, or the source dir missing.

## PASS criteria

- **A row passes when each of its halves passes:**
  - A, R, B: phase2's `RESULT: PASS` (0 differences, no stage skipped, every
    stage done); `verify`'s `RESULT: PASS`, with "the firmware booted the
    restored ESP's entry"; the row's extra checks for that half; for a
    `known_diffs` half, a verify whose only differences are those, accepted
    by the session.
  - B and R also: `PREFLIGHT OK`, `PHASE1_OK` (`check --read-data`); B's
    `plan-fresh` (or `plan-rlm`) where listed.
  - I: the bootstrap's `ok` line, the first boot, `stage`, `adopt`, and
    `unlock` saying the row's `unlock`.
- **BackShot1All passes when** every row not `waiting` has passed, possibly
  after requeues; every restore and phase 1 log records the binaries' sha256
  (the run's `tools/`, or the requeued row's newer ones, as the journal
  says); every lane has ended on its own label with `hold off` applied.

## Fix policy: park and keep going

The user's rule holds: keep running, testing and running again until it
succeeds. Now per row, not per run:

- **A failed step parks its row;** the lane goes on with its next row (Order;
  the lane loop's step 3 for where it starts). The session dispatches a
  High-effort fixer per parked row at once, grouped when several park on one
  cause, with the row's journal line and step log. It sorts the failure:
  - interference (an update, sleep, mDNS, power): `requeue`, no fix; the
    second time for the same row, ask the user;
  - an expectation in the harness (a manifest rule): a small fix, no review;
  - a tool bug: a fix with a file map; a change to what gets erased,
    mounted or restored gets its own High review (and, for restore output,
    the user's approval and an fsmeta/judge comparison, CLAUDE.md);
  - the backup itself (something a fresh dump would have recorded): fix
    load, or record a limit and leave the row parked; never a reinstall of a
    library row.
- **Each fix:** tests once in the warm dir; commit on main; a rebuilt tool
  goes into the run's `tools/`; then `bs1-all requeue ROW` (`--restage` for
  a tool). Earlier rows rerun (their B, or R) when the reviewer says the fix
  touches a path they used.
- **The session asks the user when:** the same row parks three times after
  fixes; a fix would touch anything but a testbed's internal disk; WAIT-USER
  needs hands (a system that won't boot, a full NVRAM, low space); an A
  fails only on something an older backup can't have; an OS update would be
  needed.

## Your part

- **Before the start:** each testbed on its PSU directly, lid open, its USB
  Ethernet in, its rescue stick in one of its own ports (never a hub), no
  other USB stick; nobody else's session on the three machines. The REST
  login's password on Bigfoot (`~/.ssh/backshot1/rest-password`), Bigfoot
  on its UPS, and the Mac driving none of the three testbeds.
- **At the start:** the Pis type the disk passphrases. Type one only when a push
  asks; the push says which. Without the Pis, about 13 prompts on a100 and 11 on
  x13, none on g3, at 11 and 11 typed boots (rows.json's `prompts` per
  typed boot, 1 where a row has none, counted over the typed boots `dry-run`
  prints; 2026-12-27).
- **Any time:** a push that a testbed shows no system: boot its stick (F12;
  on g3 press Esc while the stick says it is leaving).
- **At the end:** nothing; each lane ends on a system that needs nobody.

## Risks

- **mDNS and three lanes:** the fallback to MACs is new (piece b); the disk
  serial still guards every step.
- **The relabel:** a lane parked in the middle of a mybig512 row keeps the
  label until its next row or `lane.end` puts its own back; bootstrap rows'
  systems, adopted to the lane's own label, would ask at boot meanwhile.
  `drive-label` resumes after any interruption.
- **The REST store:** about 124 GB of imported repositories (the old table's
  sizes, est.) plus one repository per B and R; the free-space probe is
  local on Bigfoot (through Chopin from any other controller). Bigfoot is
  the store, the controller and an OtterGrind controller at once: its link
  carries every lane's backups and restores, so no sync-hosts or image work
  there meanwhile ("The controller: Bigfoot").
- **g3 and the bootstraps:** they were written for the A100's NVMe; g3's disk
  is SATA. TUXEDO, ZimaOS, CentOS, Obarun, PCLinuxOS and Nobara (both
  layouts) have run there; the others haven't.
- **Firmware boot entries:** counted after every half (the lane loop).
- **NVMe wear:** about 120 restores of a few to about 20 GiB each, spread over
  three disks: under 1 TB in all (est.).

## Decisions

**2026-12-14 (the user):** the four at the top of this document.

**2026-11-17, still holding:** 1 NixOS full A+B; 2 `--load-wipes` in B only,
after the `--erase` review; 3 `cycle` reused, with `--hold` and
`--load-wipes`; 4 no booting older NixOS generations, Bazzite's rollback,
Void's older BE or ABRoot's other root (seconds-long ESP checks only); 5 what
stays on a testbed doesn't matter (each lane's last row decides it).

**2026-12-03 (Q6-Q10, as recommended):** Q6 (a): X13 backups kept; now they
go back to the X13, and BigLinux and Vanilla OS rejoin (`lib-biglinux`,
`lib-vanilla-x13`). Q7: Bazzite's rollback not booted. Q8: Ubuntu 26.10's B
hands-free after an adopt (`adopt_before_b`). Q9: one row per stack. Q10: one
unattended stretch, now per lane.

## Open points

- **The mybig512 copy isn't where Decision 3 said** (`/bkoscratch/mybig512-20261206`
  is not on Chopin). Settled 2026-12-14: mybig512 itself was mounted
  read-only (`ro,norecovery`) at `chopin:/mnt/mybig512` and made the default
  `--source`; the import read it through `sudo -n` there and never wrote
  it. The dry run from the Mac that day found all 44 copy rows' runs (142.8
  GiB) and the passphrase. Later that day the drive left Chopin for good;
  the default is now its copy on Bigfoot,
  `/media/DantePool/backotter-backshots/mybig512-20261213/tree/backshot1`,
  read there without ssh. A dry run on Bigfoot at 16:13Z found all 44 runs
  already in the store (`store=same`) with their records.
- **The rest of mybig512.** The drive itself holds 77 runs (2026-12-13),
  among them the later passes of Kubuntu, EasyOS, Puppy, pearOS, AlmaLinux
  and Peppermint; copied too, each can become a library row in place of its
  bootstrap row, and TrueNAS (`debian-12-20261125-170305`), Omarchy and the
  A100's Vanilla run (`vanilla-3.0-20261201-162746`) could join. Only at the
  user's word.
- **Controller state.** The Mac has no `~/.ssh/backshot1/rest-password` and
  no `~/backotter-work/backshot1-runs/`: the REST runs so far were driven
  from Bigfoot, the controller now (decision 5); what it needs by hand is
  in the README ("BackShot1All", "On Bigfoot"). KaOS's, TUXEDO's, deepin's,
  SteamOS's, KDE Linux's and Nitrux's records come from their testbeds' drives by
  `save-run`; if a stick was written anew since, they wait.
- **OS branches** that still edit the old table (those not merged yet)
  will conflict with this file at their merge: their row is rows.json's (drop
  the table hunk, clear the row's `waiting`).
