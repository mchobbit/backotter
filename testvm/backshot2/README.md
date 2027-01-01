# BackShot2 and BackShot2Alpine

Restores onto layouts that drifted: `docs/design/backshot2.md` (approved
2026-11-10) is the design; this directory builds its milestone 1,
BackShot2Alpine (pieces B1-B9; B10, the Thinkpad's tier 3, isn't built).

## Running it

From the Mac, in a checkout of this branch:

    testvm/backshot2/bs2 BackShot2Alpine [N] [plan]   # N cases per source (200), tiers 0-2, then the corpus
    testvm/backshot2/bs2 BackShot2 SOURCE... [N] [plan] [--sweep N] [--tier2 N]   # any built source (bs2lib/sources.py)
    testvm/backshot2/bs2 BackShot2All [plan]           # every built source, fresh ("BackShot2All" below)
    testvm/backshot2/bs2 BackShot2All corpus|leftovers|report RUN [--json]
    testvm/backshot2/bs2 BackShot2 corpus [--tier 1]
    testvm/backshot2/bs2 replay|shrink CASE [--tier N]
    testvm/backshot2/bs2 soak CASE N
    testvm/backshot2/bs2 status RUN
    testvm/backshot2/bs2 bin FROM                     # FROM's /bkoscratch/backshot2/bin to the other hosts

`bs2` rsyncs `testvm/` and `holt/` to `~/backotter-work/bs2-wt` on the hosts
it uses (their ssh from testvm/hosts.json; never the shared `testvm/`) and
runs `bs2-host` there.  A BackShot2 run uses every enabled host that holds
the sources (`--hosts` narrows it): on 2026-11-27 chopin, cinqcent,
copland, cage and czerny held all 54, choubox 36 (Alpine's `alpine324`
alone of its four).

How a run spreads.  Each source has a lead, any host of the run that holds
it, and each host leads its share (`leads()`, `assign()`'s deal: the
sources over the hosts that hold any, rounded up): its `HOME` host (chopin
for `alpine324` and `alpine324-uefi`, cinqcent for `alpine324-lvm` and
`alpine324-luks`; `HOME_HOSTS`, the big default hosts) while that one has
room in its share, else the one that leads the fewest so far (`tie_key` on
a tie), the sources on the fewest hosts first.  Since img-speed F18
(2026-11-27) a small host leads too: BackShot2All's 54 leads went from 27
each on chopin and cinqcent to 9 on each of the six hosts, and each big
host's tier 0 sweeps from ~135 to ~45 min est.  Before it the lead was
`HOME`'s host whenever it held the source, so only the big pair led.
The lead draws the source's tier 1 and 2 cases (`bs2-host enqueue --to`),
exactly as one host alone would, and runs its tier 0 sweep.  bs2 then
spreads the cases (`split()`), not the sources: each goes to the host
holding its source that would finish it soonest for its slots, so the
hosts finish about together, and its case file is copied there from the
lead.  Each host runs its own `queue.txt` on `bs2_slots` slots
(testvm/hosts.json: big hosts 5, unmeasured; small hosts 2).  `bs2 status
RUN` adds each host's rows up.  `plan` prints each host's share and hours.

Before the cases are drawn, bs2 checks each host (the rescuers and their
keys, ht1.sh's debs, rustic-bko, and `/bkoscratch/backshot2/bin/` alike on
every host; it stops, naming what is missing).  Then each host goes on by
itself (`start_hosts()`): it prepares the sources it holds (`bs2-host
source`, as root under `cmp-run.sh --reserve 2 3`, on a free port; nothing to do
when ready); a lead draws its sources' cases; and the host starts its queue
as soon as the cases it will run are drawn and copied to it, not once every
lead has drawn every source's.  Its share is the split of the planned cases
(what `plan` prints), each filled with the drawn case of its place in its
list: the same split as when the run split the drawn cases after the last
draw.  The leads draw, and run their tier 0 sweeps, as root outside the
reservations (`light()`, still in a scope with its wear-log line): tier 0
is planning, no VM, and uses one CPU, 50-150 MB and a few sparse scratch
files in RAM (the wear log, 2026-11-17/18); under a `--reserve 2 2` on
2026-11-18, chopin's draws waited ~1h45m behind other jobs for room they
never used, and every queue with them.  A host whose generation of a source
differs from the lead's, or that anything else fails for (its preparing, a
lead's preparing or drawing, the copy), isn't started; the others run, and
bs2 exits 1 naming it and why.

Ports 2943-2949 on each host, BackShot2's (keep them free of anything
else).  Every run that boots a VM (`bs2-host tier1`: a queue's case, a
corpus, replay, soak, shrink or leftovers step, or one by hand; `bs2-host
source` when it prepares) claims a free one for as long as it runs
(`bs2lib/ports.py`): an exclusive flock on its file in
`/mnt/bko-ram/.bs2-ports`, which the kernel drops when the run exits,
however it ends, so no claim outlives its run; a port that a QEMU
forwards to a guest's 22, or that something listens on, is passed by
too.  `--port P` is taken when it is free, else the first free port (it
says so on stderr); with none given, the first free.  When all seven are
busy the run waits for one (`BS2_PORT_WAIT_S`, 1800 s), then gives up.
Runs at once on one host, the queue's (at most 6 workers, so one port
stays for a run by hand) and any by hand, so never meet on a port.  Only
`--force-port` (with `--port P`) takes P busy or not: then ht1.sh refuses
a genuine clash ("port P in use (QEMU pid ..., not this run's)",
HARNESS), as every by-hand run on a fixed port did until 2026-11-30.

Each host needs, once:

- `/bkoscratch/backshot2/bin/`: `bko-holt` (the build under test: a static
  build of this tree's holt, `build-holt.sh linux`), `bs2_plan` (the binary of
  `RUSTFLAGS='-C llvm-args=-unroll-runtime=false' cargo test --release --no-run
  --test bs2_plan`; the flag: `docs/rust-fault-164297.md`) and `caps.json` (`bs2-host caps`);
  the same on every host (`bs2 bin FROM` copies one host's to the others).
  bin/ is copied by hand, so it falls behind: a preparation and a tier 0
  sweep say so when bin/'s bko-holt (no `BS2_HOLT`) is another build, more
  than a day older than the host's promoted
  `~/backotter-work/holt-bin/linux/bko-holt`, or bin/'s `bs2_plan` (no
  `BS2_PLANNER`) is that old (`old_holt()`: a warning, never a refusal;
  bin/'s of 2026-12-01 refused Deepin 25, bko-holt at its dump and
  bs2_plan in every tier 0 plan, 2026-12-16);
- ht1.sh's (`/bkoscratch/holttest1d/bin/`'s debs, the rescuers).

Times (`SECS` in bs2): tier 1 measured ~155 s a case (2026-11-11, cinqcent,
400 cases on 3 slots: 6.1 h; source 21 s, backup 4-14, rebuild ~95, verify
~26), ~50 s of it the rescuer's apt of the bcachefs debs and 5 s polls;
ht1.sh now installs bcachefs only for a layout that has one, and polls every
second, so ~110 s est.; with what a case reuses (below) ~65 s est., tier 2
~95 s est.  Neither is measured yet.

## What a case reuses

Work that is the same for every case of a source is done once
(`bs2lib/reuse.py` has the rules, `ht1-bs2.sh` the hooks).  Each is on
unless its variable is 0 (set on the Mac, `bs2` passes it on to the hosts),
and a case that can't take it does its own, with a `note:` line saying why:

| Variable | What | Saves (est.) |
|---|---|---|
| `BS2_REUSE_SOURCE` | the source phase takes the preparation: an overlay on its shut-down overlays, its dump, boot state, lvmid, health and serial log | ~19 s |
| `BS2_REUSE_BACKUP` | a case with no content drift and one snapshot takes the preparation's backup (and fsmeta record, `src-meta.json.zst`, or a plain `src-meta.json` from before 2026-11-30): its repository bound read-only into its share where it is on /bkoscratch | ~3.5 s and 1.6-3.4 GiB of RAM disk on ~27% of cases |
| `BS2_REPO_BIND` | (with `BS2_REUSE_BACKUP`) that repository bound, not copied; 0: copied into the RAM disk, as before | the copy |
| `BS2_RESCUER_STATE` | the rescuer resumes from a saved state; targets and decoy hot-plugged | ~13 s |
| `BS2_FAST_DOWN` | QEMU quits once synced, not a guest poweroff waited for (the rescuer, and the restored boot) | ~8 s + ~2.5 s |

- **The preparation** (`bs2-host source`, which bs2 runs on every host
  before a run): ht1.sh's own source and backup phases on the source, with
  `BS2_PREPARE=1` (no case: no edits, no content, one snapshot), on
  /bkoscratch in `sources/SOURCE/preps/NAME` (`prep` points at the current
  one; an older one stays only while live work uses it: "Sources and tools
  on /bkoscratch" below).  Its `prep.json` keys it: the generation, the
  bko-holt (the dump is bko-holt's), ht1.sh, ht1-lib.sh, ht1-bs2.sh, vm-run,
  vm-mount and fsmeta.py, vm-run-options, the image files' size, mtime and
  inode, and the backup's rustic-bko.  `bs2-host source` makes a new one
  when any of them changed (and so redoes every older preparation); a case
  that finds it stale boots the source itself.  Its dump is the generator's
  `src.json` too, so cases are drawn from the dump tier 1 uses.  A tier 2
  case takes it only when its source boots with `--no-secure-boot` already
  (all of the Alpine sources do).
- **The backup** is the same for every case that changes nothing backed
  up: from the code, only `content` (planted read-write into the source
  before the backup, `bs2-host plant`, from the case's seed and drifted
  layout) and `snapshots` (N backups with `bs2-host change` between) do;
  the edits, targets, load options, tier and leftovers chain reach load,
  not the backup (`bs2-host apply` prints `BS2_SHARE_BACKUP`).  Load
  restores `latest:` the preparation's mount point (`bs2-snap-path`).
- **Its repository, where it is** (since 2026-11-25; before, `cp -a` into
  the share, 1.6-3.4 GiB of each such case's RAM disk): `share/repo` is a
  read-only bind mount (`mount --bind -o ro,nosuid,nodev,noexec`) of
  `preps/NAME/backup/repo` on /bkoscratch, checked read-only and the
  preparation's own files (its `config`'s inode) before the case goes on
  (`ht1-bs2.sh` bs2_repo_bind; `logs/bs2-repo.log`, a `repo-bind` line in
  `logs/manifest.txt`).  The 9p export crosses into it like any directory
  of the share, `multidevs=remap` keeping its inode numbers apart from the
  RAM disk's, so the rescuer sees the same files at `/mnt/share/repo`,
  read-only three times over (the bind, the export's `readonly=on`, the
  guest's `ro` mount): rustic-bko's restore never could write there, and
  every PASS of the copy says it needs not (it takes no lock to restore).
  The bind is undone at the run's end, PASS, FAIL or signal (`ht_release`,
  lazily when the rescuer still holds a file), before anything in R is
  deleted or moved to K; `ht_free` unmounts whatever is left under R in
  the RAM disk, the sweep a dead run's; every `rm` of R or the share is
  `--one-file-system`, and `share/repo` itself is removed only after its
  bind is released, never while anything is mounted there; the share's
  `chmod` skips it.  A FAIL's K so keeps no repository: `R/bs2-repo-from`
  names it, and a run from rebuild on binds it again.  While bound, the
  preparation counts as in use (`bs2-host prep_refs()` reads the mount
  table): `prune_preps()` keeps it and the space preflight counts it.  A
  case on /bkoscratch (`HT_RAM=0`), `BS2_REPO_BIND=0`, or a bind that fails
  (not root, not read-only) copies it as before, with a `note:` line saying
  why.  Such a case reserves its source's room less the repository
  (`bs2-host case_disk()`: room.py `shared_of()`, "Slimming" below) when
  `repo_shared()` finds it will take it (shareable, the preparation serving
  at its tier with bko-bin's rustic-bko, no switch at 0); its own-backup
  cases, and placement, keep the source's room.  So a bind that fails in
  such a case (in the RAM disk, `BS2_REPO_ROOM=0` from `bs2-host tier1`)
  copies only what provably fits (since 2026-11-25; before, the copy went
  ahead with a note that it "may outgrow" the reservation, and on a small
  host would have hit ENOSPC partway): its reservation less what R holds
  now must leave room for the copy (the repository's files in whole 4 KiB
  pages) and the rest of the case's measured peak without it
  (`BS2_REPO_PEAK_KIB`: room.py `shared_peak()`, the largest peak
  `d_shared`'s rule allows, else the room less the repository, plus
  `case_disk()`'s inode-table GiB).  Else, or with any of those unknown,
  the case refuses before copying: `FAIL backup refused: ...` naming the
  bind's failure, the sizes and the remedy (make the bind work, or run the
  case with `BS2_REPO_BIND=0`, which reserves the full room), a `harness`
  FAIL that tier1.py classes HARNESS (never bko-holt's FAIL; rerun once),
  with no backup of its own, nothing copied and the preparation's records
  taken back out of R (`ht1-bs2.sh` bs2_repo_copy, bs2_repo_fits; a run
  from rebuild on, bs2_repo_again, the same).  A case that reserved the
  full room copies as before, with its note.
- **The rescuer's state**: the first case on a host that finds none for its
  key (`bs2-host rescuer-key`: rescuer image and its .sha256, firmware
  options, memory, QEMU, OVMF, host kernel and CPU microcode, the debs it
  installs, vm-run, ht1-bs2.sh, bs2-qmp.py) boots the rescuer with no disk of a case's and a
  vmgenid device (and on q35 six PCIe root ports, in tier 2's slots 3-8,
  a blank stand-in behind each at the boot, so that the firmware makes the
  options a cold boot makes for the targets there, unplugged once it is
  up), installs the tools ht1.sh's setup would install from the share when
  the rescuer lacks them (`BS2_RS_TOOLS`: f2fs-tools and jfsutils, from
  `/bkoscratch/holttest1d/bin/`'s debs, by the same apt-get call), waits
  for its boot to settle, stops its timers (a resume jumps its clock: they would fire
  mid-load), and saves RAM and devices with QMP `migrate` to
  `/bkoscratch/backshot2/rescuer-state/HASH/` (its disk as an overlay, its
  NVRAM beside it); a newer state of the same rescuer and firmware replaces
  the older.  Each case then resumes it (`-incoming`, an overlay on its
  disk, a copy of its NVRAM: tier 2's `vars.fd`, which the restored boot
  keeps), sets its clock, feeds its RNG the host's bytes and reseeds it,
  hot-plugs each target then the decoy, waiting for each, and checks the
  kernel named them vdb.. with the sizes a cold boot would show.  The share
  isn't mounted when saved (9p blocks migration while mounted) and is
  mounted by the setup as ever.  The leftovers set always boots cold.
  A case's rescuer disk is a thin overlay in RAM on the state's disk
  (read-only once saved), itself an overlay on the rescuer image on
  /bkoscratch; neither is ever a copy.  What a case's overlay held was its
  own writes, mostly the setup's install of jfsutils, which both rescuers
  lack: apt's two caches, man-db's index and, on the Ubuntu 26 UEFI
  rescuer, a new initramfs.  With the install in the state (2026-11-30,
  RAM cut B), a case's overlay peaked at 22-82 MiB instead of 243-296 MiB
  (BIOS rescuer, 5 cases) and 543-798 MiB (UEFI rescuer, 7 cases), and its
  rebuild took up to 28 s less; the state's own disk on /bkoscratch grew
  to 0.20-0.25 GiB (BIOS) and 0.70-0.75 GiB (UEFI), once per host and key.  A rescuer disk
  kept with a failed run (a rebuild stopped in a stage) is rebased onto
  the image as the run ends (`bs2_rescuer_keep`: the state's clusters
  copied in), so it still opens once a newer state has replaced its own.
- **Quitting**: after load's close, if no target or the decoy has a holder,
  mount, swap or imported pool, the guest syncs and QEMU gets TERM, its own
  clean exit, which drains and flushes its disks (qcow2's metadata too)
  before it exits; anything still holding a target: a poweroff as ever.

A first run should compare: the same cases with all four at 0 and at 1
(identical verdicts expected), the `note: rescuer:` and `note: source:`
lines (how often each falls back), and phases.tsv's seconds.

## The restore target in zram (Trial C, opt-in, off by default)

    BS2_DST_ZRAM=1 [BS2_DST_ZRAM_LIMIT=SIZE] bs2-host tier1 CASE --tier N ...

Ordered 2026-11-28 as a trial: each target a raw zram device of its own
instead of `dst-I.qcow2` in the RAM disk.  Without `BS2_DST_ZRAM=1` (every
queue, word and corpus run) nothing changes.  A fresh zram device reads as
zeros and has no backing file, so the target is as blank as the qcow2.

- **Its life** (`bs2lib/zram.py`, as root; `ht1-bs2.sh` bs2_zram_target):
  in the rebuild, for each target, `hot_add` a device, zstd, its
  `mem_limit`, then `disksize` the target's bytes; its record (the driver's
  pid and start time, R) in `/run/bs2/zram/zramN.json`.  `dst[I]` becomes
  `R/dst-I.zram`, a link to `/dev/zramN`.  At the run's end (ht1.sh's
  ht_release: PASS, FAIL or signal) the run's QEMU and qemu-nbd go first
  (ht_free), a run that keeps everything gets each device copied to
  `R/dst-I.qcow2` (`qemu-img convert`), as the qcow2 path would leave it,
  and every device is reset and hot-removed.  A rebuild again (a resume's
  fallback) frees the device before it adds the next.  A device a SIGKILL'd
  driver left is freed by the next `add` (`zram.py reclaim`: a record
  whose owner is dead).  Never `zram0` (the hosts' swap) nor any device
  without a record.  `logs/bs2-zram.txt`: each device's life and its
  `mm_stat`/`io_stat` after each phase.
- **Its limit**: `BS2_DST_ZRAM_LIMIT` (a size) when set, else 1.1 x the
  largest RAM-disk peak of the source's last 20 passing cases in
  `ROOT/peaks.tsv` + 256 MiB (the whole case's peak, so it bounds the
  restored data), never more than the target could hold; none measured:
  the target's size.  zram's memory isn't charged to the job's cgroup, so
  this limit is what bounds it.
- **Full**: a write past the limit fails (EIO to the guest: the drive has
  `werror=report`, never a paused VM), load fails, and after the phase
  `FAIL zram target: vdX (/dev/zramN) was full: ...` says so; tier1.py
  takes that line, wherever it is, as HARNESS.
- **QEMU**: vm-run and the hot-plug (bs2-qmp.py) take a block device raw,
  never probed, with `discard=unmap,detect-zeroes=unmap` (a discard frees
  zram pages).  Not `cache=none`: through O_DIRECT, OVMF's GRUB read the
  restored zram disk wrong ("alloc magic is broken"; QEMU 11.1.2, OVMF
  2025.02), where the same bytes as a qcow2, or the device with the
  default cache, boot.  vm-mount attaches a block device raw.
- **Not for**: the leftovers set (its disk goes from step to step),
  `HT_KEEP=1` or `HT_CLEAN=0` (the disks outlive the run), a target size
  that isn't whole 4 KiB pages (zram rounds up), non-root: each a qcow2 as
  ever, with a `note: zram target:` line.
- `BS2_RS_ROOT`: the saved rescuer's directory (default
  `ROOT/rescuer-state`), so a trial with changed drivers keeps its states
  apart from the host's cases (a new state supersedes the older of its kind).

Results (cage, 2026-11-30, alpine324-uefi, each case run both ways in
turn; records `/bkoscratch/speedups/trialC/results*.jsonl`):

- Verdicts: 13 pairs, 11 of them on zram (7 tier 1, 4 tier 2): verdict,
  check, every PASS/FAIL line and judge.txt, fsjudge.txt,
  fsmeta-compare.txt, bs2-deep.txt and the restored boot's records the
  same; dumps/dst.json differs only where two qcow2 runs of one case
  differ too (the live root's used bytes, mkfs times, initramfs size).
  The old-holt FAIL (corpus fail-005, bin-dbdb5ae) FAILs alike both ways,
  but its target (16715033600 bytes) isn't whole pages: a qcow2 both
  times.  70 of the 249 targets of bs2all-20261128-101037 aren't whole
  pages either.
- Memory: the restored disk took 1.28-1.80x less as zram (mem_used_max
  193-213 MiB) than as dst-0.qcow2 (271-415 MiB allocated); the content
  drift's random files don't compress (huge_pages ~40000).  The RAM disk's
  peak fell ~270-390 MiB a case (1172-1361 to 888-985 MiB).
- Time and CPU (qcow2 vs zram): wall 637 s vs 678 s and job CPU 693 s vs
  749 s for the 9 pairs of the first set, but two zram-side runs built
  the trial's new rescuer states (tier 1 and 2: +16 s, +13 s); without
  them 499 s vs 511 s.  The second set, warm: 283 s vs 289 s wall, 308 s
  vs 316 s CPU for 4 pairs.  About 2-3 % more with zram (zstd in QEMU's
  writes); host CPU over the runs within noise (other jobs on cage).
- A full device (`BS2_DST_ZRAM_LIMIT=64M`): `FAIL zram target: ... full`,
  HARNESS, both attempts in ~32 s of rebuild, no hang; each kept as
  dst-0.qcow2 and freed.  A SIGTERM in the restored boot: the QEMU
  killed, the device kept as dst-0.qcow2 in K and freed.  No device left
  after any run (zramctl).

## The leftovers set

    testvm/backshot2/bs2 leftovers [SET] [plan]
    bs2-host leftovers [SET] --run RUN [--port P [--force-port]] [--from N] [--keep] [--plan]   # on a host, as m

Restores in a fixed order onto ONE disk (spec: "Leftovers"): the user's
trio first (alpine324-uefi, alpine324-lvm, alpine324-uefi), then LUKS,
md 1.2, md 1.0, ZFS and btrfs, each followed by the plain layout.  It
runs on one host that has all three UEFI sources (the first in `tie_key`
order, a big host before a small one, of the run's hosts that hold them;
with `--hosts`, the first of those in hosts.json's order that does, not
the flag's order; img-speed F18: any class), one
step at a time, each a tier 1 (`bs2-host tier1`) under its own
`cmp-run.sh --reserve 6 3`.  Each step's restored disk is copied, as load
left it, to `/mnt/bko-ram/backshot2/leftovers-RUN/STEP.qcow2` and is the
next step's target (`BS2_CHAIN_IN`, `BS2_CHAIN_OUT`, read by ht1-bs2.sh's
`bs2_target_make` and `bs2_chain_save`); only the disk the next step needs
is kept (`--keep`: all of them).  The set stops at the first step that
doesn't pass and keeps that step's input, so `--run RUN --from N` reruns it.
`BS2_HOLT` picks the bko-holt (as for every tier).

- `bs2lib/leftovers.py`: the steps, the edits that line the PV and LUKS
  partitions up with the plain root (sector 5244928), and `aligned()`, the
  explicit check that each step's partition begins where the disk's old
  layer begins; generation refuses a set that doesn't line up.
- `leftovers-probe.sh`: the seeds (md12, md10, zfs, btrfs), and the probes
  of the rescuer at boot, of the new partitions after load (wipefs, blkid
  -p), and of the restored system.
- ht1.sh's hooks for it (bs2 only): `bs2_target_make`, `bs2_before_load`,
  `bs2_after_load`, `bs2_chain_save`, `bs2_verify_begin`,
  `bs2_restored_probe`.  They do nothing unless `BS2_CHAIN_OUT` is set.
- Results: `/bkoscratch/backshot2/runs/RUN/leftovers.jsonl`, a row per step
  (verdict, the alignment, the seed, every `note: leftovers:` line); not in
  Test2's ledger (`BS2_NO_LEDGER`), since these aren't the generator's draws.

Runs so far (spec "Leftovers", Results): `lo-before-220c013` (strict:
FAIL at L3, a VG the rescuer autoactivated holds the target) and
`lo-before-220c013-rel` (`--release`: 9 of 9 PASS, no old signature after
load), both on chopin, records in `/bkoscratch/backshot2/lo-before-*-t1/`;
after the zeroing change (8b7e177), `lo-after-8b7e177` and
`lo-after-8b7e177-rel`: the same results, step for step.  With load
releasing holders under `--erase` (e452150), the strict `lo-strict-e452150`
(on cinqcent): 9 of 9 PASS, the VG at L3 and md127 at L6/L7 let go of by
load itself.

## The pieces

| Piece | Where |
|---|---|
| B1 case format, pure edits, replay | `bs2lib/case.py`, `bs2lib/edits.py` (`apply`) |
| B2 generator and the three rules | `bs2lib/generate.py`, `bs2lib/rules.py`, `bs2lib/tables.py`, `bs2lib/geometry.py` |
| B3 tier 0 | `bs2lib/tier0.py`, `holt/tests/bs2_plan.rs` (golden_plans.rs's invariants, now `holt/tests/common/invariants.rs`) |
| B4 `judge.py --expect` | `testvm/holttest1d/judge.py` |
| B5 tiers 1 and 2 | `bs2lib/tier1.py`, `ht1-bs2.sh` (ht1.sh's `HT_VARIANT=bs2` hooks), `vm-run --uefi-vars`; what a case reuses: `bs2lib/reuse.py`, `bs2-qmp.py` |
| B6 shrinker, corpus | `bs2lib/shrink.py`, `cases/` |
| B7 the Alpine sources | `testvm/make-bootstrap.sh alpine-uefi|alpine-lvm|alpine-luks` |
| B8 content drift | `bs2lib/content.py` |
| B9 option sweep | `bs2lib/sweep.py` (`--reformat MOUNT=TYPE` drawn since GENERATOR 9: `reformat_choices()`); judge.py `--new-uuids`, `--removable`, `--nvram-kept`, `--disk-ports`, `--reformat`; bs1-restore and bs1-verify (below) |
| ledger | `bs2lib/ledger.py`: Test2's ledger, family `bs2` |
| A1 the family interface (BackShot2All) | `bs2lib/families/` (registry `__init__.py`, `base.py`, one module per family or trait); `tests/test_families.py` (registry, goldens `tests/golden/FAMILY.json`), `tests/test_family_smoke.py` (every Linux corpus dump), `tests/test_family_*.py` |
| A2 every built Linux source at tiers 1 and 2 | `bs2lib/sources.py` (the source table), `bs2lib/room.py` (`scratch()`: RAM or SSD), bs2-host's queue (the SSD lane), `tests/test_bs2_sources.py`, `tests/test_bs2_placement.py` |
| A3 ZFS, md, more than one disk (Linux) | `bs2lib/sources.py` (built since 2026-12-17: ht1.sh and `ht1-bs2.sh` take every dumped disk), `bs2lib/case.py` `touches_esp` (an ESP on md), `bs2lib/slim.py` `A3_WHOLE` |
| A4-A6 the BSDs, illumos, Haiku, Redox (tier 0) | `bs2lib/families/` `freebsd.py`, `netbsd.py`, `openbsd.py`, `dragonfly.py`, `illumos.py`, `haiku.py`, `redox.py` and `_other.py` (what they share); tier 0 from the corpus dump (bs2-host `source_from_corpus()`); `tests/test_family_other.py`, `tests/test_bs2_tier0only.py` |
| A4 the BSDs' tiers 1 and 2 | `bs2lib/bsd.py` (sources, bins, content on UFS/FFS: the plant and change scripts), `bs2-bsd.sh` (the case mode ht1-bsd.sh sources for `HT_VARIANT=bs2` through `ht1-bsd-bs2-{freebsd,netbsd,openbsd,dragonfly}.sh`: Haiku's hooks), bs2-host `bsd-scripts`; `tests/test_family_bsd_tier1.py` |
| A5 illumos at tiers 1 and 2 (HoltTest2's four guests; tier 2 oi2610) | `ht1-bsd-bs2-illumos.sh` (ht1-bsd.sh's case mode for illumos, its `# t2-only: bs2` hooks), `bs2lib/illumos_t1.py` (tier 2's PCI slots), `tests/test_bs2_illumos.py`; docs/design/bs2-all.md "illumos at tiers 1 and 2" |
| A6 Haiku at tier 1 | `ht1-bsd-bs2-haiku.sh` (ht1-bsd.sh's `HT_VARIANT=bs2` hooks for Haiku, called from its `# t2-only: bs2` blocks), family `tier1` "ht1-bsd" (`bs2lib/sources.py` `no_prep()`, `platform()`: no preparation, the corpus dump to draw from, Haiku's own bko-holt and rustic-bko), `tests/test_bs2_haiku.py`; docs/design/bs2-all.md "Haiku's tier 1, built" |
| A6 Sculpt OS | `bs2lib/families/sculpt.py`, `bs2-offline.sh` (its preparation and tier 1), `tests/test_family_sculpt.py` |
| A6 Redox's tier 1 (2026-12-20) | `bs2lib/families/redox.py` (`tier1` "offline"), `bs2-offline.sh`'s Redox path, `tests/test_family_redox.py` |
| A7 content recipes per filesystem | `bs2lib/content.py`, `bs2lib/families/linux.py` `choose()`, `tests/test_family_content.py` |
| A9 the BackShot2All word | `bs2` (`BackShot2All`), `bs2lib/allrun.py` (counts, SKIPPED, report, verdict), `tests/test_bs2_all.py` |
| Slimming the big sources | `bs2lib/slim.py` (which, the step's script, slim.json), `slim-sizes.tsv` (their room), bs2-host's `prepare_with_ht1()` and `slim_own_boot()`, `tests/test_bs2_slim.py` |

**Ledger rows** (`bs2lib/ledger.py`, 2026-11-25): a case writes Test2
ledger rows only while a BackShot2 word runs, that is when `BS2_WORD` is
`BackShot2Alpine`, `BackShot2` or `BackShot2All`.  `bs2` sets it for its
word and passes it to the hosts, and a t2 batch's resume restarts a queue
with it.  A case run by hand (replay, soak, a fixer's `bs2-host tier1` or
`tier0`) writes none and says so once on stderr, unless `BS2_LEDGER=1` is
set; then its rows say word `BackShot2Alpine` (the default) when `BS2_WORD`
isn't set.  An unknown `BS2_WORD` writes none (with a note), even with
`BS2_LEDGER=1`.  `BS2_NO_LEDGER` always wins: no rows, no note (the
leftovers set and shrink set it).  The ledger is append-only, so stray rows
can't be removed later.  The PASS skip (`done()`) reads the ledger as before.
A row's `copy` is the copy of the repo that ran the case (`bs2-wt`, or `BS2_WT`'s),
its `attempt` 2 when a HARNESS result was run again, and a tier 0 PASS with no
dry runs (the plan and its invariants alone) says `extra.dry_runs` false.  Rows
from before 2026-12-27 all say `bs2-wt` and attempt 1, and never `dry_runs`.
Test2's planners never read these rows: `ledger.view()` gives them only when
asked (`bs2=True`).

Unit tests: `python3 -m unittest discover -s testvm/backshot2/tests`
(~80 s: the smoke test draws 300 cases from each Linux corpus dump).

## Families

What is a source's own, not generic, comes from its family and traits in
`bs2lib/families/` (`docs/design/bs2-all.md`, "The family interface (A1)",
is the contract every lane builds to).  A **family** is the OS and distro,
one per source, the most specific match winning (`alpine`, `nixos`, `guix`, and
`linux` for the rest of Linux); a **trait** is something the dump records
that sources share (`dracut`, `mkinitcpio`, `booster`, `initramfs-tools`,
`systemd-boot` with BLS entries, `limine`, `refind`, `ostree`, `snapper`,
`grub_upstream`, `proxmox-boot`).  Each module's docstring says what it
refuses and why.  `families.hooks(source, dump)` merges them, once per
case: rule 2's tables and versions, the quirks run after the three rules,
rule 3's texts and patterns, the content recipe (per filesystem since A7;
Alpine and Guix have their own) and where `/srv` really is (`srv(dump)`:
ABRoot's content lands in `/var/srv`),
the sweep, the steer around known findings (`fail-003`'s for Alpine and
every upstream UEFI GRUB, which runs only while `generate.KNOWN` names it:
fixed since GENERATOR 5), tier 0's mode (`chroot`; NixOS, Sculpt OS and the
systems other than Linux `plan`) and tier 1's driver (`tier1`: `ht1` ht1.sh,
`offline` bs2-offline.sh, `ht1-bsd` ht1-bsd.sh's case mode (since 2026-12-20: the BSDs,
`bs2lib/bsd.py`; illumos; Haiku), or None: none yet, so the source runs tier 0
only).  Every OS bko-holt supports has a family since 2026-12-17 (the BSDs,
illumos, Haiku and Redox, `_other.py`: grow_only, tier 0 `plan`, no tier 1
driver, no content drift; since 2026-12-20 the BSDs, illumos and Haiku
take tier 1 `ht1-bsd`, Redox `offline`, and the BSDs content on UFS and
FFS); a dump of an OS with none is
`families.skipped()` "unplanned" (`PLANNED` is empty).  Through
`GENERATOR` 2, Alpine's cases were byte-identical to those drawn before the
interface (`tests/golden/alpine.json`); each family's golden is rewritten
only with a new `GENERATOR` (3, 2026-11-17: fail-004 and fail-005 back in
the draws; 4, 2026-11-18: geometry edits and resizes keep the free inodes
and blocks, and rule 1 checks a fitted ext's inodes as load does; 5,
2026-11-21: fail-001, fail-002 and fail-003 fixed and back in the draws;
6, 2026-11-24 (A7): content drift on every Linux source, the recipe
following the filesystem holding `/srv/bs2` (`content.RECIPES`: `ext-1`,
`xfs-1`, `btrfs-1`, `f2fs-1`, `jfs-1`, `nilfs2-1`, `bcachefs-1`, and
`ext-1-32bit`/`xfs-1-32bit` for an ext without extra_isize or an XFS
without bigtime; `families/linux.py` `choose()`), None for ZFS (A3),
ostree (kinoite44), Ubuntu Core and a `/srv` too small; Alpine's and
Guix's draws unchanged apart from the generator field.  `plant()` and
`change()` walk to `/srv/bs2` by fd, following only relative links that
stay inside the source, so nothing is ever planted on the host).


Guix System (`guix15`, `guix15-bios`) has a family of its own since
2026-11-24 (`guix.py`; it was generic Linux before): its swap and its older
generations' file systems aren't in the dump, so neither is renumbered;
rule 3 reads every generation's boot parameters; content recipe
`guix-small-1` (on Btrfs too); tier 0's dry runs use the system profile's
tools (`tier0.PATH`).  It runs from the Mac as

    BS2_WT=bs2guix-wt testvm/backshot2/bs2 --hosts chopin,cinqcent BackShot2 guix15 guix15-bios 10 --sweep 200 --tier2 3

(`BS2_WT` names the hosts' copy, so two sessions' runs never share one;
`--sweep` and `--tier2` set a source's tier 0 and tier 2 counts; tier 2 is
for the UEFI sources, bs2's `UEFI`; each case reserves its source's room,
`bs2lib/room.py`: HoltTest1's D 7 and 6, MEM 4, so only a host whose
`cmp-run.sh --ceiling` holds that takes them: on 2026-11-24 chopin and
cinqcent (29.0 23.2), copland, cage and czerny (9.0 10.1), not choubox
(3.0 6.0), which bs2's `held()` leaves out for these sources, saying so,
though its cache has both guests; `BS2_HOLT=PATH` runs another bko-holt on
the hosts, and `BS2_PLANNER=PATH` another bs2_plan for tier 0, both passed
on to every host command, `bs2`'s `PASS_VARS`).  A queued case whose `cmp-run.sh` fails before the case writes
its row (a reservation refused) gets a HARNESS row in `tierN-queue.jsonl`
from the queue, so `bs2 status` counts it rather than losing it.  Its first run,
bs2a-20261124-1028, found fail-006 (load kept grubx64.efi's "(,gpt3)"
prefix after / was renumbered: bko-holt), fail-007 and fail-008 (the
harness's model of a moved BIOS boot partition, and of btrfs's symlink
limit and big_metadata at a 4 KiB node), all fixed; the second,
bs2a-20261124-1111 (`BS2_HOLT` the fix's build, 20 tier 1 a source, 5 tier
2): tier 0 229 + 220 PASS, tier 1 guix15 20/20 (three renumbering /),
guix15-bios 20/20, tier 2 guix15 5/5.  Measured, on contended big hosts: a
guix15 case ~235 s at tier 1 and ~230 s at tier 2, a guix15-bios case
~153 s; peaks 5.3-5.8 GiB of RAM disk (guix15) and 4.6-4.8 (guix15-bios),
within room.py's 7 and 6.

`guix15-luks` (Guix's own encrypted layout: LUKS1 `cryptroot` holding the
Btrfs, GRUB opening it; docs/design/guix.md "guix15-luks") is not one of
bs2's sources yet, on purpose (2026-11-24).  Taking it is real new work,
not a list entry: bs2's LUKS model is LUKS2's only (`edits.LuksGeometry`
and `geometry.luks2` refuse LUKS1, so its header could never drift, and
nothing models a LUKS1 payload offset or what load's new `luks1-digest`
step keeps); the Guix family's fixtures and golden (`tests/corpus_cases.py`
AS_RUN, `tests/golden/guix.json`) would need its third shape; HOME's
assignment would change (Test2's `test_split_hosts` holds it); and its
tier 0 to 2 runs (each boot typing the passphrase at GRUB and the initrd)
would need their first round.  About half a day, for a later lane.
HoltTest1 and HoltTest2 cover its restore meanwhile.  So do they
`guix15-lvm`'s and `guix15-zfs`'s (2026-12-02, docs/design/guix.md "guix15-lvm
and guix15-zfs"): both are the Guix family's (tests/golden/guix.json draws
them), but `classify()` skips `guix15-lvm` (LVM on the same LUKS1, "later")
and `guix15-zfs` (a ZFS pool for /home and /data, A3's) with no edit to
`EXCLUDE`.

Two more traits came with Vanilla OS (`vanilla3`): `abroot` (the master
grub.cfg's entries and each root's abroot.cfg as rule 3 texts; load
restores both roots, the init LV and /boot as they were) and `lvm-thin`
(any thin pool: no `lv_split` or `lv_resize` of the data, metadata and
spare LVs, which load's lvcreate sizes and places itself).  A guest new to
the corpus joins its family's golden as one more entry under `guests` and
`dumps`, drawn by the same `GENERATOR`, the others' left as they were.

**Sculpt OS** (`sculpt2610`, `families/sculpt.py`, 2026-12-03) is the one
family that isn't Linux.  bko-holt reads it off its disks, so its
preparation and its tier 1 cases run through `bs2-offline.sh`, not `ht1.sh`
(`tier1.driver()`, by `sources.offline()`: the dump's `os.read_offline`): the
same write path (ht1-lib.sh), the same phases, env and verdict, but no SSH
into the source or the restored system.  The source is dumped by `bko-holt
dump --disk` in the rescuer and checked by `sculpt-check.sh`; the case
always backs up its own tree (37 MB; `prep_shared()` is None), from a raw
copy of the disk that the content drift is planted in; the restored disk's
files, its boot (`sculpt-check.sh` under BIOS, then `--uefi` under OVMF; the
source's check boot is BIOS only) and its dump are judged.  There is no
saved rescuer state and no zram target.  What it draws, what it pins and why
are the module's docstring; `docs/design/bs2-all.md` "Sculpt OS, built" has
the boots behind the pins.

**Redox** (`redox`, `families/redox.py`; tier 1 2026-12-20, **not run on
the farm yet**) runs through `bs2-offline.sh` too, its Redox path being
ht1-offline.sh's: the check boot is root's login on the serial console and
`uname -s` (`redox/console.py`, by `vm-run-options`: SeaBIOS), the case's
backup mounts RedoxFS from the raw copy with redoxfs (FUSE, from
`~/backotter-work/tools/redox/bin`, or `BS2_REDOX_TOOLS`; foreground job,
waited for after the unmount), load runs with redoxfs and redoxfs-mkfs
installed in the rescuer, and fsmeta judges without atimes
(`--no-atime`).  One boot of the restored disk (BIOS), no tier 2 (BIOS) and
no content drift (redoxfs's FUSE side lets no chmod through: the module's
docstring); a `--snapshot` case's changes are made under umask 022.  A
case reserves 2 GiB of RAM disk and 4 of memory (holttest1d/ram-sizes.tsv)
and takes ~120 s (est.).  The farm proof and its commands are in
`docs/design/bs2-all.md`, "Redox's tier 1, built".

## BackShot2All

`docs/design/bs2-all.md` is the plan; A2, A7 and A9 (the Linux lane),
A6's Sculpt OS, A3 for Linux and the families and tier 0 of A4-A6 (the
BSDs, illumos, Haiku, Redox) are built (2026-12-17), and on 2026-12-20
their tiers 1 and 2 through ht1-bsd.sh's `HT_VARIANT=bs2` (the BSDs,
`bs2-bsd.sh`; illumos' four HoltTest2 guests; Haiku, tier 1 only) and
Redox's tier 1 (bs2-offline.sh), none with a farm proof yet; omnios58's
tiers 1 and 2 and A8 not.

**Sources** (`bs2lib/sources.py`, read at run time): every guest of
`holt/tests/corpus/index.tsv` with a `src.json`, amd64 only.  `classify()`
says "built" (bs2 runs it: today 95, every Linux source with a family, ZFS,
md and more than one disk too since 2026-12-17, Sculpt OS, and since
2026-12-20 the BSD sources, 15 today, illumos' four HoltTest2 guests, Haiku and
Redox), "tier0"
(its family has a tier 1 driver the source can't take: omnios58 and
omnios58-mirror, not HoltTest2 sources, 2
today; bs2-host prepares it from its corpus dump, no boot, generation
`corpus:HASH`; its lead runs its tier 0 sweep, it draws no tier 1 or 2
case, and the word lists its tiers 1 and 2 as SKIPPED) or SKIPPED with the
piece that builds it: A8 (BackShot1's real machines),
"later" (`EXCLUDE`: guix15-luks, LUKS1; pclinuxos and pclinuxos-bios, nothing
of BackShot2 written for PCLinuxOS yet; mageia10 and mageia10-luks, nor for Mageia; kinoite45, nothing run on it yet; kdelinux, nor for KDE Linux; steamos3, nor for SteamOS; qubes43, nor for Qubes OS; uc24-fde, not a HoltTest2 source).
`uefi()` comes from the dump (tier 2 for those only, on the cases that
touch an ESP or the NVRAM, `case.touches_esp`); `secs(source, tier)` is a
case's seconds: measured for Alpine's four and Guix's two, else 0.7 of
HoltTest1's `wall_s` (`testvm/test2/estimates.tsv`), at least 120 s, est.
Alpine's and Guix's HOME stay as they were; the rest are dealt over
`HOME_HOSTS` after them.  HOME is a preference, not a pin (`leads()`,
`assign()`: a host keeps its HOME sources while it has room in its share).

**RAM or SSD** (`room.scratch()`): a source's cases work in the RAM disk on
the hosts whose `cmp-run.sh --ceiling` holds its room (HoltTest1's D and
MEM, `holttest1d/ram-sizes.tsv`; a slimmed source's own measured room,
`slim-sizes.tsv`: "Slimming" below), as ever.  A source over a host's RAM
ceiling goes to that host's `/bkoscratch` wherever `hosts.py disk_scratch()`
lets it (`scratch_mode` overflow: every amd64 host, since img-speed F3,
2026-11-27; before it only the `holt_disk_mode` pair, chopin and cinqcent, so
the large desktop sources, D 10-20 over the small hosts' 9.0, ran on those
two alone) and its memory ceiling holds the source's (a small host's 10.1:
qubes-sized rooms stay big-only): `cmp-run.sh --reserve-ssd D M`,
`HT_RAM=0`, its rows `"scratch": "ssd"`, its wear-log line `scratch=ssd`
(`/bkoscratch/wear/jobs.log`, tagged `bs2:RUN:CASE`), and one such case at a
time per host (the SSD lane, a flock on `/bkoscratch/backshot2/ssd.lock`: the
queue takes the earliest SSD case whenever the lane is free and RAM cases
on its other slots; replay, soak and the corpus take the lane before their
reservation, `bs2-host lane`).  `split()` weighs each host's lane, one case
after another, against the RAM slots of the hosts that hold the source in
RAM, so a small host takes such cases only where it finishes them sooner;
`bs2 plan` says which cases go to which SSD and about what they write.  A full vanilla3 case wrote up to ~29 GB.

**The word**: `bs2 BackShot2All [plan]` runs, fresh (the ledger excuses no
case), as `bs2all-YYYYMMDD-HHMMSS`, every built source a host holds: 1,000
tier 0, 20 tier 1 and 5 tier 2 (UEFI) a source, Alpine's four as
BackShot2Alpine (200 tier 1, 30 tier 2 shared); `RUN/bs2all.json` on each
host records what it planned and SKIPPED.  Unbuilt sources and tier 3 are
SKIPPED by piece; a built source no host of the run holds is SKIPPED "not
on any host in this run".  The corpus and the leftovers set aren't chained:
once the queues are done, run `bs2 BackShot2All
corpus RUN` (RUN-corpus), then `bs2 BackShot2All leftovers RUN` (RUN-lo).
`bs2 BackShot2All report RUN [--json]` gathers every host's rows and says
FAIL (any FAIL, the corpus's and leftovers' too), INCOMPLETE (rows short of
the plan, a host that didn't answer, HARNESS, INVALID or UNSUPPORTED rows,
the corpus or leftovers not run), PARTIAL PASS (all passed, something
SKIPPED: every run until omnios58's tiers 1 and 2 and A8 are in) or PASS.  Its rows in Test2's
ledger say word `BackShot2All` (`BS2_WORD`, passed on like `BS2_HOLT`);
BackShot2's say `BackShot2`.

`bs2all` wraps the words above so you never type the run's name: `bs2all
start` runs `bs2 BackShot2All` and saves the name in
`~/backotter-work/bs2all-last`; `bs2all finish [RUN]` waits until every host's
queue is through (`bs2 BackShot2All wait RUN`, `bs2lib/allwait.py`, polling
every `POLL` s, 300), runs the corpus, starts the leftovers set and waits for
it, then prints the report; `bs2all all` does both.  Through means nothing of
RUN runs there and every queue.txt line has a row.  A host that doesn't answer
(by name, then hosts.json's ip), or a host of the run without RUN's directory
(its disk not mounted after a reboot), counts as busy for an hour
(`BS2_UNANSWERED_S`), then finish stops (exit 3) before the corpus; a host
with nothing running but lines never taken (its queue killed, as by a reboot)
has its queue restarted with the run's word, twice at most, then finish stops;
lines taken but rowless (killed while running) or held by RUN/stop end the
wait "not done" (exit 4), named, and finish goes on (the report says INCOMPLETE);
any other exit of the wait (bs2's 1 or 2 for a usage or setup error) stops finish
too.
bs2all-20261128-101037 said "the queues: done" with cinqcent's 619 cases unrun
after its reboot.  RUN defaults to the saved name, else chopin's newest `bs2all-*` run.

First runs (2026-11-24, `BS2_WT=bs2all-wt`): bs2a-20261124-1738, nine
sources on five hosts (debian13, fedora44-uefi, arch, rocky10, mint22,
cachyos, nixos2605, zorin18, aerynos; 2 tier 1, 1 tier 2 a UEFI source):
tier 0 653/653, tier 1 18/18 PASS (content on ext-1, xfs-1, btrfs-1,
f2fs-1, jfs-1, bcachefs-1), tier 2 2 FAIL on by-path links alone, fixed in
judge.py `--disk-ports` (d1c0974), PASS on replay; bs2a-20261124-1754,
vanilla3 on chopin's SSD: tier 1 PASS, 810 s.  Measured tier 1 ran 1.06
times `secs()`'s estimates.

## Sources and tools on /bkoscratch

Each host keeps, for every source it holds in a run,
`/bkoscratch/backshot2/sources/SOURCE/` on its SSD (the host's root
filesystem): `gen`, `src.json`, the preparation (`preps/NAME`, ~0.4-5 GiB:
overlays, backup, dumps, logs) and, only where the source's tier 0 runs,
its tools.  On 2026-11-25 a BackShot2All start filled cinqcent's: every host
had copied the tools of every source it held (~300 GB for the 54, vanilla3
alone 19.5 GiB), older preparations lingered, and nothing sized it.  Since
then:

- **Tools only where tier 0 runs.**  Their users are tier 0's dry runs
  alone (`bs2lib/tier0.py`, through `bs2-host tier0_cases()`): a lead's
  draws (`enqueue`) and sweep, and a replay, shrink or corpus at tier 0
  (on `assign()`'s host: the lead, or another with `--hosts`).  Tier 1 and
  2, the queue, `caps` and the leftovers set don't use them (the leftovers
  set's own tier 0 runs as m: the plan and invariants only, and it says so
  on stderr).  bs2 passes `bs2-host source SOURCE --tools` to a source's
  lead and `--drop-tools` to every other host that holds it; a family
  whose tier 0 is `plan` (NixOS) gets none.  A tier 0 as root on a host
  without current tools copies them there first, from the source's
  preparation, under its `.prep.lock` (`ensure_tools()`), and dies rather
  than run without them; a tier 0 holds `.tools.lock` shared while it runs
  in them, and a drop waits for none (it keeps them, saying so).
- **Leaner tools** (`TOOLS_VERSION` 2, `tools.json`: generation, version,
  bytes; a copy of another version is copied anew): `rsync -aH`, leaving out
  what no mkfs or partitioner reads (`bs2-host TOOLS_EXCLUDE`: the kernel's
  modules and firmware, /boot, /usr/src, /opt, /tmp, logs, caches, package
  and container stores such as /var/lib/flatpak, snapd and abroot, swap
  files, `/.snapshots`, ABRoot's other root `/part-future`, and /usr/share
  but for `TOOLS_SHARE_KEEP`); /gnu and /nix stores stay.  An ostree source
  (kinoite44) is copied from its default deployment (vm-mount names it):
  its physical root has no /usr, so every dry run of it was refused
  before.  Tier 0 gave identical verdicts, case for case, with the old and
  the lean copy (2026-11-25: 300 cases each of 16 sources on chopin, 200
  each of 9 on copland and cage, 6,600 in all, every dry run agreeing
  bar elementary8's 4 planning FAILs, the same with both); the 25 copies
  went from 141 to 34 GiB (vanilla3 19.0 to 2.8, leap16 23.6 to 0.9,
  anduinos2 13.5 to 2.5).  kinoite44: 300 of 300 INVALID with the old
  copy (chroot: no /usr/bin/env), 300 PASS with dry runs agreeing with the
  new, 20.9 GiB to 3.6.  An Ubuntu Core source (uc24) has no root
  filesystem either (its / is the base snap's squashfs; vm-mount gives the
  four partitions on a tmpfs): its tools come from the base snap modeenv's
  `base=` names (`snapcore_base()`: ubuntu-data's snaps, else the seed's),
  loop-mounted read-only (2.0 GiB to 0.2).  A copy without `/usr/bin/env`,
  which every dry run runs, is never fresh, so the partitions' copy made
  before that is copied anew.
  deepin 25 (deepin25) is the same: its Roota's /usr and /etc are empty,
  overlays of layers on Roota and `_dde_data` at boot, so a raw copy had no
  /usr/bin/env and took the layers whole (13.9 GiB, never fresh: tier 0
  died "its tools here aren't its generation", bs2a-20261216-0354).  Its
  tools are `/usr` and `/etc` as its default deployment boots them
  (`deepin_view()`: ostree_paths.py's `deepin_layers()`, each a read-only
  overlay of its layers, as vm-chroot mounts them on a read-only image),
  without `/persistent`, `/ostree` and `/sysroot`.
- **Older preparations pruned**: each `bs2-host source` removes every
  preparation but the current that no live work refers to
  (`prune_preps()`: no process has a file or cwd in it, no mount shows a
  path in it, a case's read-only bind of its repository, and no qcow2 in
  the RAM disk or on /bkoscratch, a case's overlay, is backed by it), so a
  case that began on an older one keeps it until it ends.
- **The space preflight** (`bs2lib/space.py`): `plan` prints, and a run
  checks after syncing and before writing anything, each host's peak on
  /bkoscratch: its preparing source by source (a new preparation before
  the old ones go, tools copied or dropped), then its SSD lane's largest
  case (room.py's D: none since slimming; vanilla3's 30 GiB before) and
  ~5 MB of records a case.  What
  is there now comes from `bs2-host room` (free bytes; each source's
  preparation current or not, tools current or not, and their bytes); what
  will be made from `space-sizes.tsv` (measured on the hosts 2026-11-25),
  else the corpus dump's used bytes times the 90th percentile of the
  measured ratios (tools/used, prep/used).  The
  run refuses to start, naming each host, its need and its free space,
  unless `BS2_SPACE_MARGIN_GIB` (30) is left at the peak; a host with
  SSD-lane cases needs its `ssd_floor_gib` (hosts.json, 80) instead, or
  `SSD_FLOOR_GIB` from the environment when set (bs2 `ssd_floor()`), which
  bs2 also passes to the hosts (`PASS_VARS`) so the cmp-run.sh that admits
  a case's `--reserve-ssd` keeps the same floor.  `SSD_FLOOR_GIB` is for a
  run live with the user only (2026-12-16: 15 for one deepin25 run on
  chopin), never an unattended or scheduled one.

## Slimming

BackShot2All's big desktop sources didn't fit the farm: their room (HoltTest1's
D) kept 23 of them off the small hosts, vanilla3 needed the SSD lane (~724 GB
written a run), and their preparations and cases filled the big hosts'
/bkoscratch.  So since 2026-11-25 (`bs2lib/slim.py`) a source whose full room
is over the small hosts' `cmp-run.sh --ceiling` (copland, cage and czerny: 9.0
GiB of RAM disk, 10.1 of memory), i.e. every source room.py's ceiling rule
kept off them, is **slimmed** in its preparation: 21 today (anduinos2,
biglinux, elementary8, elementary8-luks, endeavouros, endeavouros-grub,
manjaro, mint22, mx25, neon24, omarchy, pikaos4, pikaos4-luks, pop24,
slackware15, slackware15-uefi, solus49, ubuntu26-uefi, ultramarine45 (since
2026-12-26, not prepared yet), vanilla3, zorin18).
Sources that already fit everywhere are left alone.

**Full fat**: `ubuntu26-luks`, `kinoite44` and `garuda` stay exactly as they
are (`slim.FULL_FAT`), by the user's choice: three full desktop guests (LUKS,
ostree, snapper) still go through every tier, and HoltTest1 and BackShot1
still cover every guest whole.

**Left whole**: `deepin25` (D 26) is over the ceiling too, but the step can't
bring it under (`slim.WHOLE`), so it isn't slimmed and runs on the big hosts
only, room.py's ceiling rule as for any unslimmed source.  deepin 25's `/usr`
is an overlay its initramfs mounts read-only, over ostree checkouts on Roota
and `_dde_data` (docs/design/deepin.md): made writable, a deletion there frees
nothing (the lower layers keep every byte) and only writes whiteouts into the
upper layer on `/persistent`, which the backup holds.  What the step could
take, its package cache and logs, came to 94 MiB of 14.6 GiB used (bs2a-20261216-0323,
whose preparation on chopin and cinqcent failed on every `/usr` path).

**The step** runs as ht1.sh's `HT_SOURCE_PREP` (`slim.script()`, written to
`preps/NAME/slim.sh`): as root in the booted source, in the preparation's own
overlay (the shared guests in `~/backotter-work/vms/` are never written),
before its dump.  Its last line is `REBOOT`, so ht1.sh boots the slimmed
source again from cold, and everything after it is the slimmed source's: boot
state, health, ostree's and ABRoot's boots of the other root, the dump
(`src.json`, which cases are drawn from and judged against, as ever), the
backup, the tools (copied from the overlay), every case.  It prefers the
distro's own tools, and deletes paths only where none fits:

| Step | What goes |
|---|---|
| pkgcache | `apt-get clean` and `/var/lib/apt/lists`, `pacman -Scc`, `eopkg delete-cache`, `dnf`/`zypper`/`xbps` clean (each only where its package database is), PackageKit's, snapd's and Slackware's download caches |
| logs | `journalctl --rotate --vacuum-time=1s`, rotated logs, logs over 1 MiB truncated, coredumps, crash reports |
| flatpak | `flatpak uninstall --system --all`, then `--unused` |
| snap | `snap remove --purge` of every snap, snapd last |
| abroot | vanilla3's cached OCI image, `/var/lib/abroot/storage` (7.6 GiB; only the next upgrade reads it; no ABRoot tool prunes it) |
| locale | `/usr/share/locale`, `locale-langpack`, Qt's `.qm` and `/usr/lib/locale/NAME/` but C, en and the configured `LANG`'s |
| docs | `/usr/share/{doc,man,info,help,help-langpack,gtk-doc}` (Slackware's `/usr/{doc,man,info}`) |
| themes | icon, wallpaper, background and sound themes but the ones the system's settings name (gsettings overrides, dconf, GTK, KDE, SDDM, LightDM, Xfce, the default cursor) and what they inherit, plus hicolor, Adwaita, breeze |
| fonts | CJK and Noto's script and display families; the basic Latin set and `fc-match`'s picks stay; `fc-cache -f` |
| firmware | `/usr/lib/firmware` (or `/lib/firmware`) but CPU microcode and `regulatory.db`: QEMU's virtual hardware loads none |

The per-root steps (locale to firmware) run on every root the source boots:
ABRoot's two (vanilla3: the other root is mounted beside for the step, and
the source phase boots both after it, as ever).  A read-only filesystem is never made writable for
the step (`slim.READ_ONLY`; ABRoot's root aside, put back at the reboot): a
per-root step whose paths are all on read-only filesystems is skipped (`SLIM
note NAME ROOT skipped: read-only MOUNT`, and its step line says so, 0 freed),
and a path `rm` can't remove because its filesystem is read-only is kept, a
note for its mount, not an error; any other `rm` failure is still one.  A btrfs snapshot is never
slimmed (`slim.SNAPSHOTS`), so anduinos2's read-only deployment of its root
keeps what the live root lost: slimming it (made writable, the steps, made
read-only again) left it last written after the snapshot made after it, and
load then restored it after that one, with another subvolume id (a DIFF on
`storage.btrfs.0.subvolumes.6.id`, 262 -> 264, where the unslimmed source's
same case passes; a bko-holt finding of its own, for a snapshot written
after it was taken).

**Never touched** (`slim.NEVER`; the script's guard refuses any path under
them, by its real path): the partition layout, filesystem types, mount
options, labels and UUIDs; the boot chain (`/boot`, `/efi`, the ESP,
`/usr/lib/grub`, `/usr/share/grub` and plymouth's themes, systemd-boot's
files); every kernel, its modules and its initramfs, and
`/var/lib/initramfs-tools`; `/etc`; `/home`, `/root`, `/srv` (where the A7
content recipes plant), ABRoot's `/var/srv`, `/var/home` and
`/var/lib/abroot/etc`; bko-holt's logs.  **Old kernels are not removed**:
each is in grub.cfg's menu, which the dump records, and load's `update-initramfs
-u -k all` and `update-grub` run over every installed kernel, so taking one
away means rewriting the boot chain or leaving a menu and initramfs state
for a kernel that isn't there.  Two `/etc` changes are a distro tool's:
`snap remove` deletes the removed snaps' mount and service units in
`/etc/systemd/system`, and (recipe 2) `systemctl mask` masks the timers of
`slim.MASKED` that are enabled, pikaos4's overdue `xfs_scrub_all.timer`,
which fired within a minute of every restored boot and failed on a content
case's newline name (bs2all-20261128-101037 H3-pikaos-scrub); `slim.json`'s
`masked` lists them.  No Nix or Guix source is over the ceiling, so no
generation is collected.

**Its record**: `preps/NAME/slim.json` (each step's root, bytes freed and how,
used bytes before and after: df's used of each real filesystem, but on
nilfs2 the du of its mount, `used_du` and a note saying so, since nilfs2's df
counts what its checkpoints hold until nilfs_cleanerd reclaims it and so grew
on zorin18 as the step deleted; the boot state before it and after the cold
boot; a source that ran clean and boots degraded after it fails its
preparation, as does any step's error) and `slim.sh`.  `slim.RECIPE` is the
step's version and part of a slimmed source's generation (`gen:HEX+slim2`),
so a change to it prepares the source anew, and its cases' ledger rows name
the slimmed source.  A case of a slimmed source that boots the source itself
(its preparation can't stand in, or `BS2_REUSE_SOURCE=0`) runs the same step
in its own source phase (bs2-host `slim_own_boot()`).

**Room and space follow**: `slim-sizes.tsv` holds each slimmed source's own
room, measured on the hosts (a real tier 1 case's RAM-disk peak, D =
ceil(1.10 x peak + 0.25), MEM ceil(1.10 x its anon peak), floor 4), its case's
seconds (`sources.secs()`) and its used, preparation and tools MiB; room.py
takes a row of a recipe in `slim.ROOM_RECIPES` (the current one and those
it frees no more than), else the full guest's ram-sizes.tsv row.
That D is a case's with its repository in its RAM disk (its own backup, or the
copy before 2026-11-25), so it stays the source's room and placement's; its
`d_shared` (the same rule, measured on a case that reads the preparation's
repository where it is: "What a case reuses") is what such a case reserves
(`bs2-host case_disk()`; unmeasured, D less the repository's whole GiB).
`space-sizes.tsv`'s rows of slimmed sources are their slimmed preparations
and tools (`space.ratios()` leaves them out).

**Measured** (2026-11-25, recipe 1; one tier 1 case a source, seed 1 unless
`slim-sizes.tsv` says, on its preparation's host; D before is HoltTest1's,
the bs2 peak where one was run on the same case):

| Source | used GiB | prep GiB | D (peak GiB) | small hosts |
|---|---|---|---|---|
| vanilla3 | 13.8 -> 3.9 | 3.5 -> 2.3 | 30 (25.2) -> 12 (10.6) | no; RAM, not SSD |
| biglinux | 9.3 -> 8.5 | 4.8 -> 3.9 | 17 (12.9) -> 12 (10.4) | no |
| anduinos2 | 4.0 -> 3.9 | 3.0 -> 3.0 | 10 (8.5) -> 10 (8.1) | no (its snapshot keeps the bulk) |
| elementary8, -luks | 7.7 -> 3.1 | 3.3 -> 1.3 | 14, 16 -> 7 | yes |
| manjaro | 3.5 -> 2.3 | est. -> 1.5 | 10 -> 6 | yes |
| pikaos4, -luks | 8.7, 8.1 -> 5.4, 4.8 | est. -> 2.0 | 17, 16 -> 9 | yes |
| ubuntu26-uefi | 5.5 -> 4.5 | est. -> 1.3 | 11 -> 9 | yes |
| mint22, zorin18, mx25, neon24, slackware15(-uefi) | | | 14-17 -> 10-11 | no |
| endeavouros(-grub), solus49, pop24, omarchy | | | 16-20 -> 12-16 | no |

So 6 of the 20 now also run on copland, cage and czerny; vanilla3 leaves the
SSD lane (~724 GB written a BackShot2All before, records only now); `bs2
BackShot2All plan`'s space preflight went from chopin +87 GiB and cinqcent
+106 (refused: 86 free) to +38 and +30, both OK.  Tools barely change (the
lean copy already leaves out what the step removes).

**A shared backup read where it is** (2026-11-25, 7007cfe, run repo-ssd-20261125:
one tier 1 case a source whose backup is the preparation's, its repository bound
read-only into the share; `d_shared` in `slim-sizes.tsv`; the same case as `d`'s
where that one shared its backup, else `d`'s case less its content drift and
snapshots):

| Source | d (peak) | d_shared (peak) | on |
|---|---|---|---|
| anduinos2 | 10 (8.1, the same case) | 7 (5.5) | copland |
| zorin18, biglinux | 10 (8.4), 12 (10.4) | 8 (6.2), 8 (6.9) | copland |
| mint22, mx25, neon24 | 11 (9.6, 9.7, 9.7) | 9 (7.4, 7.3, 7.4); mx25's and neon24's the same cases | cage |
| endeavouros, -grub, solus49 | 12, 12, 13 (9.8, 10.0, 10.7) | 9 (7.2, 7.4, 7.9); solus49's the same case | czerny |
| slackware15, -uefi | 10 (8.0, 8.5) | 8 (6.3, 6.6), PASS (98b0759) | cinqcent (the small hosts' cache has an older image) |
| pop24 | 14 (11.8) | 11 (9.1); the same case copying it: 11.9, the same 16 checks | chopin |

Every PASS passed the checks the copy path's did.  Such a case of the eleven
above now fits the small hosts' 9.0 GiB RAM disk (pop24's doesn't), but a
source's other cases, about three in four, back up their own tree into the RAM
disk (content drift, snapshots), and `d` is theirs.

**Per-case placement** (2026-11-25).  A case may go to any host whose
`cmp-run.sh --ceiling` holds its own reservation: `d` for a case that backs up
its own tree, `d_shared` for one whose backup is the preparation's (room.py
`shared_need()`: the measured `d_shared` only; unmeasured, `d`, since the
host-side rule needs the repository's bytes there).  bs2's `held()` keeps, per
host, the sources whose own cases it can't hold but whose shared-backup cases
it can (`SHARED_ONLY`: copland, cage and czerny for the nine above with
`d_shared` 9 or less, not pop24, slackware15 or -uefi, which they lack).  The
own-backup cases, the source's lead (its draws, tier 0 sweep and tools) and
every tier 2 case stay on the hosts that hold `d` (a tier 2 case's backup is
shared only where the preparation's boot serves tier 2, Secure Boot off, which
the Mac can't tell).

- **Slots.**  Which drawn case is which isn't known until its lead draws it, so
  the plan sets aside K of a source's tier 1 cases as shared-backup slots
  (`wide_of()`), K a low estimate (room.py `shared_slots()`: the mean less a
  standard deviation) of how many back up the preparation's tree, from the
  generator on 200 seeds of the corpus dump (`shared_share()`: 0.21-0.31 for
  these sources, so K is 2-4 of 20).  Each source's slots may go to one small
  host (dealt in turns, so it prepares the source once) besides its own hosts;
  `split()` charges that host the source's preparing (`prep_secs()`, a tier 1
  case's seconds, more than the 100-340 s these took on chopin) before its
  queue, and `wall()` counts it.
- **Only when it pays.**  `placement()` splits both ways and keeps the per-case
  split only when its slowest host ends sooner by the estimate (`PER_CASE`;
  `plan` says which, and both hours).
- **Dealing the drawn cases** (`deal_source()`, at start).  The lead says which
  of its drawn tier 1 cases back up the preparation's tree (`bs2-host shared
  --list`: `case_shared()`), and the small host, once it has prepared the
  source, whether its preparation serves such a case (`bs2-host shared
  --source`: `prep_shared()`); these are the two halves of `repo_shared()`,
  which the case's reservation there takes.  Such cases fill that host's slots
  first; the rest fill the other slots as before (the i-th case to slot i); a
  case left over (fewer drawn than planned) goes to the source's lead, and a
  slot left over stays empty.  A small host that didn't prepare the source, at
  another generation than its lead's, or whose preparation doesn't serve, gets
  none of that source's cases, and runs the rest of its share.  If a case's
  reservation there still found it not shared (the state changed after), its
  `d` is over the ceiling and `cmp-run.sh` refuses it: a HARNESS row, never a
  case run in too small a RAM disk.
- **Preparations.**  A small host prepares such a source (`bs2-host source
  --drop-tools`: never its tools, tier 0 runs on the lead) only when it is given
  some of its cases (`with_wide()`), and the space preflight counts that
  preparation there.  No own-backup case's repository moves onto the SSD.

BackShot2All's plan on 2026-11-25: per-case placement would put 25 cases on the
small hosts (copland 8, cage 9, czerny 8) and 2,154 s of preparing first, and the
farm, already even, would end at ~7.24 h est. instead of ~7.16 h: placed per
source (`plan`: "per-case placement: not used").  A run whose small hosts would
otherwise finish early (`bs2 BackShot2 mint22 mx25 neon24 ...`) takes them.


## A case's life

1. **Drawn** on a host, from the source's real dump (it holds identifiers, so
   it stays there; a case holds only numbers, names and edits).  Each edit's
   derived numbers are worked out once, by `geometry.py`'s models, and
   stored in its `sets`: replay never runs a model.
2. **Tier 0**: `load plan` of the drifted layout onto the case's targets with
   its options, golden_plans.rs's five invariants, then the plan's sfdisk,
   mke2fs and mkfs.xfs run in the source's own tools (a chroot of a copy of
   its root, on the host that runs its tier 0: "Sources and tools on
   /bkoscratch") on sparse files in RAM, read back, and compared with the layout.
   A mismatch is classified by running the generator's own command for the
   same values: if that matches, load's command is wrong (FAIL); if not, the
   model is (INVALID).  Each sfdisk script is held to the table of the disk
   the plan maps to its target, on a file of that target's size (until
   2026-12-23 to the first disk's, whatever its own: wrong on every source
   with several disks); one for no mapped disk, or a table sfdisk doesn't
   read back as JSON, is HARNESS.
3. **Tier 1** (tier 0 passes only): HoltTest1's four phases through ht1.sh,
   with the edits applied to the source's dump (the preparation's: "What a
   case reuses"), content planted read-write in an overlay of the source
   before the backup, targets of the case's sizes, its load options, and
   `judge.py --expect` against the drifted layout.
   `HT_QUICK=1`: HoltTest1's refusal checks are its own, not rerun here.
   ht1.sh's `RESULT: PASS` is a PASS only when every phase its header
   names began (`== P`) and ended (its row in `logs/phases.tsv`); short of
   that the case is HARNESS, "phase P never ran (log ends: ...)": bash
   abandons ht1.sh's whole phase loop on an expansion error in a hook, and
   ht1.sh then said PASS for phases it never ran (bs2a-20261114-0655;
   since 2026-12-23 ht1-lib.sh says a FAIL for them, `the run ended after 2
   of its 4 phases …`, which is the same HARNESS here).  A
   preparation's run (`bs2-host source`) is held to the same.
4. **Tier 2** (UEFI sources, cases that touch an ESP or the NVRAM): tier 1
   with one OVMF variable store for the rescuer and the restored boot, and
   no `--no-nvram` unless the case has it.  It is one machine: each target
   sits behind a PCIe root port of its own from pcie.0's slot 3 on (`vm-run
   --disk-ports`), the decoy behind the next, in the rescuer's boot and
   (the targets alone) the restored boot, and the rescuer's own disk on
   pcie.0 after the ports (still vda).  OVMF's option for a disk is its
   device path and "UEFI Misc Device", " N" after it for the Nth disk it
   finds; an option no disk matches is deleted, and a new one goes after
   "EFI Internal Shell", which never returns.  So a source that boots from
   its ESP's removable path (no entry of its own: load writes none) boots
   through the option the rescuer's boot made for its disk, as a real
   machine's internal disk keeps its own, only with the same path and rank
   in both boots: the firmware walks a port's bus at the port, before the
   rescuer's disk, which Linux probes first (bs2a-20261114-0655: with the
   target on pcie.0 after the rescuer's disk, the restored boot ended in
   the shell).  The source was dumped with its disks on pcie.0, so the
   restored dump's `/dev/disk/by-path/` links name other PCI addresses:
   tier 2 judges with `--nvram-kept --disk-ports`, and `--disk-ports`
   lets a by-path link differ in its leading `pci-`/`virtio-pci-` address
   alone (the rest of the link the source's, one new address for each old
   one); any other link change is a DIFF (bs2a-20261124-1738).
   Every tier 1 judge of a UEFI source, and a tier 2 one of a `--no-nvram`
   case, gets `--no-nvram` (bs2-host apply): the restored boot's NVRAM
   holds no entry of the machine's, so on a source whose ESP has no shim
   fallback at `EFI/BOOT` (deepin25: `fbx64.efi` in `EFI/deepin` alone) the
   source's entries on its disks are expected missing, the boot order is
   compared by entry, and BootCurrent and the evidence's "firmware booted"
   line when it booted through one (judge.py `blank_nvram()`;
   bs2a-20261216-0758).  ht1.sh gives load `--no-nvram` itself at tier 1,
   so apply leaves the case's own out of `BS2_FLAGS` there.
5. A FAIL is shrunk (`bs2-host shrink`) and copied into `cases/` as
   `fail-NNN-NAME.case`, with its check and excerpt; "finding" says whose.
   Run the shrink itself without `cmp-run.sh --reserve`: each of its
   tier-1 runs takes its own reservation, so an outer one can deadlock
   it. The shrinker keeps a candidate that fails the same check, so a
   check must name one cause: a case that plants no deep tree gets a
   note, not "the deep tree differs".

**Findings not in `cases/`** (a FAIL the harness can't make again, so no
`bs2-host shrink` and no corpus case: one would pass and say nothing):

- **anduinos2-b6082ebacc9aac0c, a btrfs snapshot written after a later
  one** (bko-holt's finding; 2026-11-25, the slim builder's run on chopin).
  The case is two edits and no content: `renumber` vda 3 -> 97, then
  `align` vda partition 1 by 1534 sectors (seed 1, generator 6).  On the
  first slimmed anduinos2, whose slim step wrote into the read-only
  deployment snapshot of its root (made writable, slimmed, made read-only
  again), so that snapshot was last written after the snapshot taken
  after it, load restored it after that one, with another subvolume id:
  DIFF `storage.btrfs.0.subvolumes.6.id` 262 -> 264.  The unslimmed
  source's same case passes (chopin's /bkoscratch/backshot2/runs/slim-before:
  PASS at 09:10Z, the case file in its `cases/`).  Not made again: since
  4780572 the slim step leaves every btrfs snapshot alone
  (`slim.SNAPSHOTS`), so no step of the harness writes into a snapshot,
  and the slimmed run's own records weren't kept.  **Fixed in 798d7a3**
  (bko-holt): load made shared snapshots in last-written order across all
  families, so the Home snapshot (263) was made before the System
  deployment snapshot (262) and took its ID; families now interleave by
  source ID, each keeping its own order (holt/src/load/shared.rs
  `interleave()`, tests `two_families_keep_their_ids` and two more).
  Proved 2026-11-25 on chopin: HoltTest1 anduinos2 with
  `testvm/holttest1d/prep/anduinos-older-snapshot.sh` (the deployment
  snapshot written after the Home one, gen 150 against 30) PASS, both IDs
  kept (run andsnap-1); BackShot2 tier 1 anduinos2-fa03e0d2e290fbd9 (btrfs-1
  content, two snapshots, renumber and align) and -bd7ce5a7e5d9e8b0
  (renumber, align, resizes) PASS.  The btrfs-1 content cases' chattr +i
  failure was 01da129's, and is fixed.

## Decisions made inside the spec

- **Known findings are steered around** (`generate.KNOWN`), so the draws can
  find new ones; each stays in `cases/`, and comes back into the draws once
  fixed.
- **The deep tree** of the content drift goes past PATH_MAX (recipe
  `alpine-small-1`, `bs2lib/families/alpine.py`) since GENERATOR 5:
  rustic-bko keeps such paths since rustic_core 6b1e432 (0.13.0+backotter.17,
  fail-001), so a run needs bko-bin's rustic-bko at least that new.
  Through GENERATOR 4 it was planted just under PATH_MAX (`alpine-small-2`).
  fsmeta.py walks by path, so
  it skips the deep tree where the source really has it (`bs2-host apply`'s
  `BS2_FSMETA`, `content.fsmeta_skips()`: `srv/bs2/deep0`, vanilla3's
  `var/srv/bs2/deep0` through the abroot family's `srv` hook) and nothing
  else, and `bs2-host deep` compares that subtree by directory fds.
- **`--new-uuids`** is drawn only when the build plans it (`caps.json`):
  today's load refuses it ("isn't built yet").  judge.py's `--new-uuids` mode
  is built and tested for when it is.
- **`--reformat MOUNT=TYPE`** is drawn since GENERATOR 9 (approved
  2026-11-26) in about one case in seven (`sweep.REFORMAT_P`) that has no
  `--fit-largest` or `--new-uuids`, from the case's own stream, so the
  other cases are GENERATOR 8's.  Only what load is meant to take
  (`sweep.reformat_choices()`, after `docs/design/reformat.md` and
  `reformat.rs`: ext4, XFS, btrfs; the source's fsck for the new type; an
  initramfs generator and loader load rewrites for /; ext4 only where GRUB
  or LILO reads the kernels; 1 GiB and up, with room to spare; no geometry
  edit on it); ostree, ABRoot, Ubuntu Core, NixOS and Guix drop it (their
  `sweep` hooks).  Tier 0 has the source's tools make the new filesystem
  from load's command; the planter caps the long symlink for the new type
  (`sweep.reformatted()`).
- **`fat_geometry`** isn't drawn: the spec puts it at tier 3.  An ESP that
  moves keeps its FAT; its hidden sectors follow its start where they
  recorded it (0 stays 0), as load moves them.
- **A fitted ext filesystem** is expected as resize2fs would leave it
  (the same blocks and inodes per group, fewer or more groups), at tier 0 too.
- **Moving partitions a UEFI boot entry names** (by start and number) is
  refused in phase 1; the QEMU sources have none such.
- **MBR renumbering** changes the partition's PARTUUID (signature and
  number), so rule 3 refuses it wherever the source names that PARTUUID.
- **Logical and extended partitions** aren't moved, renumbered or resized.
- **Alpine's own rule** holds by construction: no edit changes a
  filesystem's type or adds a stack layer, so mkinitfs's features still fit
  (the `mkinitfs-layers` quirk checks it, as each initramfs trait does).
- **Tier 1's "second backup and restore, sometimes"** isn't built yet.
- **The Thinkpad's run** (`run:alpine-3.24.4-20261110-184526`) needs its
  layout.json and repository copied from mybig512 to a host; not done in
  this build (tier 0 and 1 cover the four QEMU sources).
