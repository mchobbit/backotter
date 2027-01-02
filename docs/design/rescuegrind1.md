# Spec: RescueGrind1, a find-and-fix loop for the rescue images

Status: approved by the user 2026-12-10 with every recommendation (D1-D5,
§13), as written. RG1-1 is done: code built and farm proof PASS on
cinqcent 2026-12-10 (§15.2). RG1-2 (L6) is done: `rg l6` and
`size-budget.tsv`, all seven farm images PASS, the planted swap caught
(§15.3, §15.4). RG1-3 (L1) is built and run on all seven images: `rg l1`,
`l1.py`, `profiles.tsv`, `ram-floors.tsv`; Linux's proof PASS, the other
six's findings in §15.6. RG1-4 (L2) is done: `rg l2`, `l2.py`,
`img-wide.tsv` (Open 2 and 4 answered); a non-panel `+img` cell PASSes on
linux, freebsd and illumos grind images, NetBSD's only non-panel source
FAILs on a restore finding, and openbsd, dragonfly and haiku have none
(§15.7, §15.8). D5's branch: the user approved `rg1/<YYYYMMDD>` on
2026-12-20, and CLAUDE.md names it; a second controller's run uses it.
RG1-5 (L3: `rg l3`, `l3.py`), RG1-6 (L5: `rg l5`, `l5.py`; Open 5
answered), RG1-7 (`testvm/rescuegrind/rescuegrind1.js`,
docs/rescuegrind1.md) and RG1-8's short run (the script's `short` preset)
are built and unit-tested, with dry runs, on the Mac 2026-12-17 (§15.10 to
§15.13); every farm proof of them **waits for Bigfoot**
(docs/rescuegrind1.md "Farm proofs that wait for Bigfoot"). RG1-10 (L4) is
not built: RT13 and RT14 are not in the repo (§15.13).

Written on Bigfoot (`linux-og`, branch `og1/20261208`) from the tree only.
No host was touched. Facts marked *unverified* get a check in a build step.

## 0. Goal

RescueGrind1 is OtterGrind1's loop (docs/ottergrind1.md) aimed at
BackOtter's seven bootable rescue images: linux, freebsd, netbsd, openbsd,
dragonfly, illumos and haiku. It runs for days, mostly unattended. It
boots the images in many more ways than ImgTest2 does, restores with them,
drives their stick flows and failure paths, fixes every bug it finds, and
retests. It ends with a freeze on one frozen head and a report.

The main difference from OtterGrind1: an image bug is fixed only once a new
image carries the fix. So each cycle builds unpromoted test images, in a
grind directory of its own, for the platforms the cycle's fixes touched.
The farm's images (`images/P`) are never rebuilt, moved or published.

Restore fidelity comes first (CLAUDE.md:26-30). Every restore the grind
makes is judged by `judge.py` and `fsmeta.py`.

## 1. Non-goals

- No publishing (`stick/img-publish.sh`), no image round on the farm's
  images (`stick/img-round.sh run`), no promote of holt-bin, rescue-bin or
  bko-bin. Those stay the user's, after the report.
- No per-distro images; one image per platform (CLAUDE.md:37-38).
- No fork commits and no `vm-store publish` or new guests from the second
  controller (CLAUDE.md:131-135). A fork bug is a user item.
- No physical testbeds unattended; no BackShot1 or BackShot2 runs unless
  the user says so (docs/ottergrind1.md:80-83). See D4.
- No Linux arm64 image: it is not one of the seven, and Bigfoot is never a
  test host.
- No widening of SweepTest2 or BkoTest2All (CLAUDE.md:148-151).
- No restore-output change for hardening (CLAUDE.md:26-30).

## 2. Facts this spec rests on

| # | Fact | Cite |
|---|---|---|
| 2.1 | `img-one.sh [--refresh-from PARENT] PLATFORM` builds the release image into `images/P/` and its test copy into `images/P/test/`, moving the old set to `prev-STAMP`. Since 2026-12-23 the copy is made from the release image, or on Linux packed from the same layer with `--test`, and the two are held to be one build (img-speed.md C2) | stick/img-one.sh:2-12 |
| 2.2 | Its paths come from the environment: `BKO_WORK`, `BKO_IMG_DIR` (default `BKO_WORK/images`), `S` (the stick/ to build with), `BKO_HOLT_BIN`, `BKO_RESCUE_BIN`. It refuses a test `T2_HOST_ROOT` with the real images dir | stick/img-one.sh:27-33, :105-111 |
| 2.3 | A build holds `images/.lock-PLATFORM`; the FreeBSD builder's `.vm-update.lock` is held while it runs | stick/img-one.sh:35-36, :78-82 |
| 2.4 | `--test` makes the serial-console entry the default, 3 s timeout | stick/make-img.sh:72 |
| 2.5 | Measured on Chopin: release builds 1.1-7.3 min, test builds 0.1-7.7 min (since 2026-12-23 only Linux's, 0.1), boot tests 0.8-3.0 min a platform; compression 37 of 93 image-minutes. illumos full build 18-22 min elsewhere. Refresh units with boot tests 2.8-6.8 min | docs/design/img-speed.md:130-145, :719-722, :830-832 |
| 2.6 | Every platform's build.sh has a refresh. A refresh swaps only binaries, the marker and id sites, against a parent of the same base within the OS cadence; anything else needs a full build | stick/img-one.sh:10-26; stick/*/build.sh `refresh)` |
| 2.7 | Builds are not byte-reproducible. `img-digest.sh` gives input digests (base, bins, tests), not output bytes | img-speed.md:828-829, :2290; stick/img-digest.sh:2-5 |
| 2.8 | ImgTest2 modes: linux bios, uefi, uefi-secureboot, cdrom, uefi-toram, uefi-toram-repo; the other six bios and uefi. img-one's own boot tests run 8 Linux modes (adds uefi-2stick, bios-2stick) | testvm/test2/img/spec.json:29-38; img-one.sh:96-97 |
| 2.9 | boot-modes.sh knows 18 Linux modes: bios, uefi, uefi-secureboot, cdrom, cdrom-uefi, three 2stick, uefi-2stick-oldmenu, and three each of toram, toram-lowmem, toram-repo | stick/boot-modes.sh:7-22, :94; rescue-ram.md:3 |
| 2.10 | Each mode is 2 vCPUs and 4 GiB; the reservation holds 4.5 GiB a mode. Every mode boots with the ro-boot-zoo disks; `--no-zoo` is by hand only | boot-modes.sh:26-28, :46-60 |
| 2.11 | boot-test.py fixes the hardware: `-smp 2 -m 4096`; q35 with xHCI, but `pc` for dragonfly and illumos, EHCI for dragonfly and freebsd; media usb or cdrom; lowmem shrinks `-m` | stick/boot-test.py:147-156, :709, :797-799, :1026 |
| 2.12 | ImgTest2's runner: pin, boot tests per mode under `cmp-run.sh --reserve`, a second attempt on FAIL (flakes.json), the manifest and `manifest:bins`, then the `+img` panel | testvm/test2/t2lib/img.py:4-25 |
| 2.13 | The panel: linux 11 guests, freebsd 2, illumos 2, netbsd, openbsd, dragonfly, haiku 1 each (19 cells) | testvm/test2/classes.json:101-109; test2/README.md:25 |
| 2.14 | `+img` applies only to panel guests: t2 builds the variant's list from `holt.img_panel` and refuses others | t2lib/plan.py:2915; t2lib/words.py:222-225 |
| 2.15 | HoltTest2 has 98 sources. By plat: linux 79, freebsd 10, illumos 4, netbsd 2, openbsd, dragonfly, haiku 1 each | test2/README.md:24; classes.json `holt.families` with holt/spec.json `plat` |
| 2.16 | A `+img` cell boots the pinned `--test` image (`T2_HOST_ROOT/img-pin/PLAT`) as the rescuer, with the image's own bko-holt and rustic-bko | testvm/holttest1d/ht1.sh:326-339 |
| 2.17 | t2's roots and images dir are environment: `T2_MAC_ROOT`, `T2_HOST_ROOT`, `T2_IMAGES`; img.py passes the last to hosts | t2lib/__init__.py:17-18, :190-194; img.py:460-466; tool_img.py:141-142 |
| 2.18 | Estimates: img cells 1.0-3.0 guest-minutes (gm); `+img` cells 2.65-15.38 gm (dragonfly6 the longest) | testvm/test2/estimates.tsv:297-320 |
| 2.19 | Ledger families `gate stic holt guest img bs2`; `validate` refuses others | t2lib/__init__.py:40; t2lib/ledger.py:246 |
| 2.20 | img-publish refuses a platform without ImgTest2 and panel rows in the controller's ledger, or past the 14-day OS cadence; only the user or CarpetBeater starts it | stick/img-publish.sh:2-19 |
| 2.21 | OtterGrind1 rebuilds no rescue image without the user; its verdict: fit to promote holt-bin and rebuild the images from | docs/ottergrind1.md:80-83, :277-283 |
| 2.22 | CarpetBeater's step 1 (refresh, then rebuild the images) is manual; then ImgTest2All release | testvm/test2/batches/carpetbeater.batch:12-14; batch.md:210-224 |
| 2.23 | `stick-backup-qemu.py` rehearses bko-stick-backup and bko-stick-restore in QEMU, cases Q1-Q42, stacks and round-trip guests included. stick-stacks' QEMU cases: written, farm runs pending. The stick tools ship on the Linux image only | testvm/realworld/stick-backup-qemu.py:2-15, :152-161; stick-stacks.md:955-993; stick/layer/usr/local/bin/ |
| 2.24 | rescue-ram L9 (no QEMU whole-machine restore without the stick) is open, "BackShot1 covers it" | docs/design/rescue-ram.md:3, :393-396 |
| 2.25 | bko-rescue: RT13 (launchers, test hooks) and RT14 (HoltTest1 `HT_VARIANT=rescue`) not built. 103 golden screens; `screen.py` and `drive.py` drive a pty | rescue-tui.md:3, :926, :2669-2670; rescue/tests/screens/ |
| 2.26 | OtterGrind2 S4 has rescuer-VM cases (power cut, archiver kill, damaged repo, failing target by blkdebug or zram) on ht1-bs2.sh's rescuer, not on the images. `og2-loadkill` is OG2-7, not built | ottergrind2.md:294-372, :1081; testvm/og2/ |
| 2.27 | `load` exits 0 OK, 1 FAILED, 2 BAD_ARGS, 3 UNSUPPORTED, 4 PLAN_PROBLEMS, 5 STOPPED; uncoded failures are `other` | holt/src/load/mod.rs:88-95; load/codes.rs:7-10 |
| 2.28 | Image checks today: `backotter` in restic-bko's and rustic-bko's versions, the marker, dump schemas, features; the manifest records binaries and tools. Self-update is off only by the build's features; no image check runs it | stick/linux/checks.sh:22-31; stick/linux/manifest.sh; stick/build-rustic-native.sh:182 |
| 2.29 | The release and `--test` Linux images must carry the same squashfs files | t2lib/tool_img.py:183-184 |
| 2.30 | HoltTest2 builds bko-holt per code into `T2_HOST_ROOT/holt-bin/CODE`; `img-refresh-holt.sh` copies one into `BKO_WORK/holt-bin` and refuses a test host root writing the real set | stick/img-refresh-holt.sh:2-5, :16-18 |
| 2.31 | Host ceilings (D / M GiB): chopin 29.0/23.2, cinqcent 29.0/23.1, copland, czerny, clementi 9.0/13.1, cage 9.0/12.1, choubox 3.0/7.0 | ottergrind2.md:102 (facts of 2026-12-08) |
| 2.32 | Rules this run inherits: farm claim and preflight; branch names `og1/` and `og2/` only (when written; `rg1/` approved 2026-12-20, D5); holt-warm tags start with the claim label; janitor rules for bulky dirs; typed-passphrase runs go first | CLAUDE.md:14-16, :85-86, :107-108, :117-140 |

## 3. Shape

```
controller (Bigfoot on rg1/<date>, or the Mac on main)   farm claim held
  rescuegrind1.js
    cycle 0: build the baseline grind set from the head (refresh where it may)
    cycle c: run due cells  ->  classify  ->  High fixers (commits)
             -> build: only the platforms the fixes touched, into the grind dir
             -> due cells: the fixers' named cells + each rebuilt platform's smoke
    freeze:  one frozen head -> one candidate set (all 7) -> the full matrix
    report:  fit to promote and publish from?  (nothing promoted or published)

hosts: ~/backotter-work/rg-LABEL/{holt-bin,rescue-bin,images}  (the grind set)
       /bkoscratch/rg-LABEL/t2      (an isolated t2 host root: pins, rows)
       /mnt/bko-ram/...             (live work, cmp-run.sh --reserve D M)
       images/P                     (the farm's: read only, never moved)
```

## 4. The layers

Each layer has cells: one platform, one case. A cell's key is the image
sha256 plus the digest of its harness files, as t2 does. A cell is due when
its platform got a new grind image or its harness moved.

### 4.1 L1: the wider boot matrix

What t2 runs today stays (2.8). Added:
- **Linux:** all 18 modes of boot-modes.sh (2.9).
- **Every platform: hardware profiles.** Factors: RAM (the image's floor,
  the floor + 256 MiB, 4 GiB, 16 GiB); vCPUs 1, 2, 4, 16; machine q35 and
  `pc`; the stick on usb-xhci, usb-ehci, SATA (AHCI), NVMe, virtio-blk;
  extra disks (none, a blank 2 TiB sparse disk, a failing disk by
  `blkdebug`); console serial or VGA only. A pairwise set, not the full
  product: about 12 profiles a platform, each under bios and uefi.
- **The release image once a platform**, booted by its default entry
  (VGA), checked by a QMP screendump that the menu and then the shell came
  up. The `--test` image differs only in its menu (2.4); this proves the
  shipped default.
- The zoo on every boot (2.10). A boot that writes to it FAILs.

Oracle: the platform's checks.sh (and the mode's own checks) pass; the zoo
is unchanged; no kernel oops, panic or hung-task line on the console. A
profile the platform's OS cannot run at all (DragonFly on q35's xHCI,
2.11) is recorded in `rg/profiles.tsv` as unsupported, with its cause,
once confirmed. It is a user item, not a fix.

Needs: boot-test.py options for RAM, vCPUs, machine, stick bus, extra
disks and VGA (2.11). boot-test.py is an img harness input; editing it
leaves img cells soft-stale, not due (img/spec.json:6). RAM floors per
platform are measured first (Linux has `low_memory_mib`; the others
*unverified*).

*As built (RG1-3, §15.5):* the options live in
`testvm/rescuegrind/l1.py`, a wrapper of boot-test.py's `qemu_command`, not
in boot-test.py (no img or `+img` cell re-keys). The set is 20 pairwise
rows with the firmware a factor (five buses times four RAM levels need 20),
not 12 times two; vCPUs 1, 2, 4, 16 (8 allowed); VGA `std` or `none`.
Unsupported rows: FreeBSD and DragonFly on xHCI.

### 4.2 L2: restore breadth

`+img` for every HoltTest2 source each platform's image can rescue, not
only the 19 panel cells: up to 98 (2.15), 79 of them new. A source the
image cannot rescue (a rescuer of its own, an offline kind) is listed as
out, by a dry plan in RG1-4. Judged as HoltTest2 judges: `judge.py`,
`fsmeta.py`, the first boot.

Needs: a way to name non-panel `+img` cells (2.14). Recommended: a new
`holt.img_wide` list in classes.json, read only by the grind's word, so
ImgTest2's panel and release gate stay as they are. Which cells a
classes.json edit re-keys: *unverified*, checked in RG1-4 before the edit.

*As built (RG1-4, §15.7):* no `holt.img_wide` and no edit to classes.json,
t2lib or holt/spec.json (Open 2: a key alone does nothing, and the t2lib
edit that would read it re-keys gate:selftest). The list is
`testvm/rescuegrind/img-wide.tsv` (Open 4): 77 wide sources, not 79 (98
sources less 19 panel and the 2 offline ones). `rg l2 run` runs them by
t2 itself in the isolated world, from a private clone whose uncommitted
classes.json widens `holt.img_panel`; no holt cell keys on classes.json.

### 4.3 L3: stick flows (Linux first)

The stick tools ship on the Linux image only (2.23).
- `stick-backup-qemu.py` Q1-Q50 on the grind image: backup at boot, restore
  at boot, the config partition, wrong password, stick pulled mid-backup,
  the stacks and degraded cases (Q35-Q42), raw volumes (Q43, Q44), ZFS
  volumes (Q45), a boot environment that isn't saved (Q46), and a btrfs subvolume, an LVM
  volume, a ZFS dataset and openSUSE's `@` that aren't (Q47-Q50).
- stick-stacks' round trips (stick-stacks.md "Tests"): LUKS+LVM, LVM, btrfs,
  md, debian13-stack, ZFS; degraded arrays and pools; a `blkdebug` member
  ending PARTIAL.
- toram: the stick pulled, then replugged (`replug-checks.sh`), and
  toram-repo restores from a second disk.
- Cross-restores: a rustic-bko backup restored by restic-bko and the other
  way, judged for node values only; byte or dedup differences are not
  bugs (CLAUDE.md:35-36).

Passphrase and console cases go first in each batch (CLAUDE.md:107-108).

### 4.4 L4: bko-rescue screens (gated on RT13)

Scripted keystrokes over the serial console through every screen: Disks,
Passphrases, Review, Restore, Done, Failure, Cancel, dry run, on each
platform's console. Captures at 80x24 compared with the approved goldens
(2.25), by `screen.py`'s format.

This layer is off until RT13 (launchers, test hooks) is built and an image
carries bko-rescue; its runner is RT14's `HT_VARIANT=rescue` or a thin
wrapper on it. The loop does not build RT13 or RT14; the user schedules
them.

### 4.5 L5: adverse cases

OtterGrind2's S4 rescuer cases (2.26), with the image as the rescuer:
- a wrong passphrase, three times;
- a damaged repository (one pack truncated, one byte flipped);
- a target too small for the plan;
- the stick pulled mid-restore (QMP `device_del` of the stick);
- a power cut during `load` (QMP `quit` at a random stage), then a fresh
  boot and a rerun;
- the archiver child killed (by pid from `/proc`, never by name);
- a failing target disk (`blkdebug` write errors).

Oracle: `load` exits non-zero with a coded `FailureCode` (2.27), its status
does not mark the stage done, and a rerun refuses with a code or finishes
with the judges passing. Exit 0 with a judge diff is `silent-wrong`, the
worst kind. An uncoded failure (`other`) is a bug.

Reuse: OG2-7's `og2-loadkill` when it exists; until then RG1 builds the
image-rescuer runner, shaped so OG2 can share it.

### 4.6 L6: image hygiene

Per platform, cheap, every build:
- the manifest and `manifest:bins` (2.12); release and test squashfs equal
  (2.29);
- `+backotter.N` in restic-bko's and rustic-bko's versions (2.28);
- self-update refused on the image: `rustic-bko self-update` and
  `restic-bko self-update` fail as unknown or disabled (new: today only the
  build's features guarantee it, 2.28);
- a repository made by the image's tools read by stock restic (`check`,
  `ls`, a restore of one file) (CLAUDE.md:31-35);
- inputs: `img-digest.sh` of the grind build equals the digest recorded in
  its provenance; a refresh passes `refresh-check` (2.6, 2.7). Not byte
  equality: builds are not reproducible;
- size: each image within its budget in `rg/size-budget.tsv` (new; seeded
  from today's sizes plus 10 %). Growth past it is a user item.

As built (RG1-2, §15.3): `rg l6 P`; the budget file is
`testvm/rescuegrind/size-budget.tsv`; the release image's binaries are
checked from its build's tree listing (`os-tree.txt`), the test image's
from a boot.

## 5. Builds: test images in a grind dir

### 5.1 The grind world

On each host that builds or tests, `~/backotter-work/rg-LABEL/`:
- `holt-bin/`, `rescue-bin/`: the cycle head's builds (HoltTest2's per-code
  builds, 2.30, or `build-holt.sh`), never promoted;
- `bko-bin/`: a link to the promoted round (no fork commits here);
- `images/P/`: the grind set (`BKO_IMG_DIR`);
- links to the read-only inputs img-one needs (`vms/`, `server/`, the
  source ISO and slim base). RG1-1 proves no build writes through them.

img-one.sh runs with `BKO_WORK`, `BKO_IMG_DIR`, `BKO_HOLT_BIN`,
`BKO_RESCUE_BIN` and `S` pointing there (2.2). Its `images/.lock-P` is the
grind's, so it never blocks the farm's pins. The FreeBSD builder's lock is
shared (2.3): a grind FreeBSD build waits for, and delays, any real one.
Since 2026-12-23 that builder is on two hosts only (testvm/HOSTS.md): `rg
build freebsd` on another is refused at once (exit 2), and
`testvm/pick-host --all --guest freebsd15-builder` names the two.

As built (RG1-1, from the code): the links are read only but for what
every real build writes there too. Through `vms/`, a FreeBSD build holds
`freebsd15-builder/.vm-update.lock`, boots the builder on its own disk
(`running` mode) and writes its `vm-run.log`, `serial.log` and, when it
differs, `fingerprint` (img-one.sh:289-303); a snapshot builder's lock is
held for the build (make-img-bsd.sh:206-216) and its qcow2 is booted
`--snapshot`. Through `img-media/`, a full build's `fetch` verifies the
media, downloads a missing one and rewrites `MEDIA` (make-img-bsd.sh:166-172).
Nothing writes through `bko-bin/` or `server/`. A real build or a vm-update
of a builder that a grind build holds fails (FreeBSD: `flock -n`, at once;
snapshot builders: after 60 s), as it would beside any build; `rg` itself
waits for the lock and the port to be free (from `/proc/locks` and
`/proc/net/tcp`: it never opens the lock), and gives snapshot builders
ports 2471-2475, never a real build's.

The t2 parts (L1's ImgTest2 modes, L2) run as real t2 words in an
isolated t2 world: `T2_MAC_ROOT=NOTES_DIR/t2`,
`T2_HOST_ROOT=/bkoscratch/rg-LABEL/t2`, `T2_IMAGES=.../rg-LABEL/images`
(2.17). Its locks, pins and ledger are its own. Nothing it writes can make
a farm image look tested, or block another session's ImgTest2. That t2
runs end to end on such roots is *unverified* (RG1-1).

### 5.2 Per cycle

- The fixers say which platforms their commits touch, and why.
- `holt/src` or `rescue/src` only: a refresh build (bins swapped) of each
  touched platform, minutes each (2.5, 2.6).
- `stick/` changes: a full build of each platform whose `img-digest.sh`
  base or tests digest moved, 2-22 min each.
- The new set fans out only to the hosts that will test it.
- Due: the fixers' named cells, plus each rebuilt platform's smoke (its
  ImgTest2 modes, panel cells and L6). The rest of a platform's matrix
  waits for the freeze unless a fixer names it.

### 5.3 The freeze

One frozen head. One candidate set: all seven platforms built from it,
full builds where the base moved since the baseline, else refresh. Then
the full matrix, every layer that is on. The candidate set stays in the
grind dir for the user to inspect. RG1 never moves it into `images/P`.

### 5.4 After the report (the user's)

Promote holt-bin and rescue-bin from the frozen head, run an image round
(`img-round.sh run`), ImgTest2All release, then `img-publish.sh`. The
report gives the exact commands; the loop runs none of them.

## 6. Integration with Test2 (D3)

Two ways:

| | A new t2 family (`rg`) | A sidecar plus an isolated t2 world |
|---|---|---|
| Reuse | t2's planner, keys, staleness, rows, reports | t2 itself for L1's ImgTest2 modes and L2; own runners for the rest |
| Cost | FAMILIES, keys, plan, words, report, rows: about a dozen modules (as OG2's survey found, ottergrind2.md:668-670), each re-keying gate:selftest | one `rg` CLI and its runners; no t2 edit but `holt.img_wide` (4.2) |
| Fit | t2's img family tests "the current image"; grind images are throwaway, many per day | grind images live in their own world, with their own ledger |
| After the run | cells stay due-tracked forever | results stay in NOTES_DIR; nothing guards them later |

**Recommendation: the sidecar and the isolated t2 world.** RG1 is a grind,
not a gate; its images are throwaway. What proves itself moves into
ImgTest2 later, as more modes, profiles or panel guests, at the user's
call (that re-keys img cells once). A FAMILIES line for `rg` rows can
follow, as bs2's did, if the user wants RG1 results in the ledger.

## 7. The loop

Same as OtterGrind1 (docs/ottergrind1.md:155-251) but where noted.

### 7.1 Inputs (beyond OtterGrind1's)

| Arg | Default | Meaning |
|---|---|---|
| `label`, `claim_owner`, `report_by`, `cutoff`, `hard_stop`, `hosts`, `branch` | as OtterGrind1 | |
| `head` | the OtterGrind1 frozen commit (D5) | the commit cycle 0 builds from |
| `platforms` | all seven | |
| `layers` | `L1,L2,L3,L5,L6` | `L4` only once RT13 is built |
| `notes_dir` | `~/backotter-work/rg-LABEL` | |
| `max_builds` | 6 a cycle | a runaway guard on grind builds |

### 7.2 Cycle steps

1. **Start** (light): refresh the claim; family locks of both t2 worlds;
   on a branch, merge `origin/main` (clean merges only), push; sync-hosts
   only as OtterGrind1 does (claim holder, clean tree, nothing live).
2. **Build** (light, a script): §5.2. A failed build is a bug entry for
   the fixers (kind `image`).
3. **Run** the due cells, detached (`t2-detached.py` for t2 words,
   the same pattern for `rg` runners), `--harness-stop 4` on t2 words,
   `WEAR_TAG=rg1:RUN[:CELL]`, `cmp-run.sh --reserve D M`, hosts by
   `pick-host`.
4. **Wait** (light): `t2-wait.sh` on the pidfile, refreshing the claim.
5. **Classify** (light): bug, flake, harness, infra, upstream, image,
   unsupported-profile, silent-wrong. Group by cause. Fix nothing.
6. **Triage**: one High Opus fixer per group (CLAUDE.md:21-25, :89-91).
7. **Review** (High, read-only) when a commit touches `holt/src`,
   `rescue/src`, fork code, restore output, or what an image does to
   internal disks at boot (the ro-boot guarantee). S1/S2 go back.

### 7.3 Fixer rules

As OtterGrind1's (docs/ottergrind1.md:223-229), plus:
- never build images, start farm runs or wait for them; name the
  platforms the fix touches and the cells it makes due;
- holt tests by `testvm/holt-warm test TAG`, TAG `<claim label>-rg1-N`
  (CLAUDE.md:136); rescue tests by
  `~/.cargo/bin/cargo +1.95.0 test --locked --offline` in a warm dir on a build
  host under `cmp-run.sh --reserve` (GateTest2's `rescue` layer, since
  2026-12-23, tests committed sources only);
- a fix that changes restore output: not made; a user item;
- a fork bug: a user item (no fork commits from the second controller).

### 7.4 Deadlines

As OtterGrind1: `report_by` from the user, `hard_stop` = report_by + 30
min. `cutoff` = report_by - 10 h: the candidate build about 1.5 h, the
full matrix 5-6 h, the report 2 h, slack 1 h. *Estimates*; RG1-8's first
run measures them.

## 8. Budgets (*estimates*)

Slots: about 19 guests of 4.5 GiB at once (M / 4.5 by host: chopin 5,
cinqcent 5, copland, czerny, clementi, cage 2 each, choubox 1; 2.31), less
while t2 runs beside it.

| Layer | Cells | Guest-hours |
|---|---|---|
| L1 | Linux 18 modes; 7 x 12 profiles x 2 firmware; 7 release-image boots | 6 |
| L2 | 98 `+img` cells at about 6 gm (2.18) | 10 |
| L3 | Q1-Q42, about 12 stack round trips, toram, cross-restores | 8 |
| L4 | (when on) 7 platforms x about 15 paths | 9 |
| L5 | about 30 cases at about 10 min (ottergrind2.md:369-371) | 5 |
| L6 | 7 platforms | 1 |
| **Full matrix** | L4 off / on | **30 / 39** |

Builds: a full set of seven about 55 image-minutes over lanes (2.5, less
compression), 40-60 min wall with the fan-out; a refresh 3-7 min a
platform. A cycle that rebuilds one platform and runs its smoke and named
cells: 1-3 h. Wear: each fan-out writes about the image's size on each
target host; RG1 stays under t2's 50 GB/host/day (classes.json:118) with
the rest of the farm.

## 9. Farm claim, preflight, two controllers

- One farm-wide run at a time: RG1 takes the claim before cycle 0,
  refreshes it while it lives, releases it after the report
  (CLAUDE.md:117-126). Never `--force`.
- Preflight before launch: `testvm/ottergrind/preflight --owner LABEL
  --hosts HOSTS [--branch B]` (CLAUDE.md:140); plus RG1-1's
  `preflight-rg1` (grind dirs, links, free room, no grind lock left).
- On the second controller the user first confirms the main machine has
  nothing farm-wide live or scheduled until the hard stop.
- Branch: see D5. Pushes only of its own branch, never `main`, never
  `--force`. No fork commits, no `vm-store publish`, no new guests.
- Controller state moves only by `merge-controller-state`, with the
  user's OK. The isolated t2 world's ledger never merges into the real
  one.

## 10. Notes dir and janitor

`~/backotter-work/rg-<label>/` on the controller: `NOTES.md` (append-only,
a section a cycle), `out/` (logs, pidfiles), `t2/` (the isolated t2 world's
MAC_ROOT), `builds.jsonl` (each grind build: platform, mode, commit, sha256,
host, minutes), `REPORT.md`.

New host dirs get janitor rules (CLAUDE.md:85-86), first match wins
(in testvm/janitor-rules.tsv since RG1-1; the two `t2/` cache rows keep the
isolated world's pins and per-code builds out of the attic):

```
{HOME}/backotter-work/rg-*/images  cache     days=3  delete               -
/bkoscratch/rg-*/t2/img-pin        cache     days=3  delete               -
/bkoscratch/rg-*/t2/holt-bin       cache     days=14 delete               -
/bkoscratch/rg-*                   record    days=14 archive-then-delete  attic
{HOME}/backotter-work/rg-*         leftover  days=7  archive-then-delete  attic
```

The `-wt` copy a proof or a run builds from (`~/backotter-work/rg1-wt`)
falls under the existing `*-wt` rule (21 days).

Failed live state moves from `/mnt/bko-ram` to `/bkoscratch/rg-LABEL/fail/`.

## 11. Standing permissions and Never

Allowed during a run, once the user approves this spec (D1):
- commits on the run's branch; pushes of that branch only;
- unpromoted grind builds into `rg-LABEL/` dirs, by refresh or full build;
- the isolated t2 world's runs and rows.

Only when the user says so: promote, image round, img-publish,
`vm-store` publish or push, fork commits, anything on hardware, BackShot
runs, a restore-output change.

Never: write, move or pin `images/P`; run img-one.sh without the grind
`BKO_IMG_DIR`; read a whole log or console into context; `pkill` by name;
signal another session's pids; route around host ceilings; use max,
xhigh or ultra effort.

## 12. Report (NOTES_DIR/REPORT.md)

As OtterGrind1's (docs/ottergrind1.md:260-283), plus: per platform, the
candidate image's sha256 and build mode, each layer's counts and every
non-PASS cell with its cause; unsupported profiles; silent-wrong cases
(first, if any); size against budget; layers that were off and why.

Verdict, per platform and overall: is the frozen head fit to promote
holt-bin and rescue-bin from, to build an image round from, and to
publish once ImgTest2All release passes on that round? If not, what must
be fixed first.

## 13. Decisions for the user

All five approved by the user 2026-12-10 as recommended.

| # | Question | Recommend | Alternative |
|---|---|---|---|
| D1 | Rebuild loop or test-only | a rebuild loop: grind builds in their own dir, refresh where it may, full builds only when the base moved; never `images/P`, never publish. Approving it grants §11's standing permission, which OtterGrind1 does not have (2.21) | test-only on the farm's current images: fixes land unproven until the user rebuilds; one cycle of real value |
| D2 | Platform weighting | Linux deepest (18 modes, every layer); the other six the full L1 profiles, L2 for their own sources, L5 and L6; L3 and L4 Linux first, others when their images carry the tools | equal depth: the BSDs' fewer sources make it cheap, but their hardware quirks would eat the run |
| D3 | t2 family or sidecar | the sidecar with an isolated t2 world (§6) | a `rg` t2 family: lasting due-tracking, about a dozen modules |
| D4 | Hardware phase | optional and attended only: after the report, with the user at the A100 or Thinkpad, the candidate Linux image booted, toram with the stick pulled, one stick backup and restore | none |
| D5 | Sequencing and branch | after an OtterGrind1 freeze, on its frozen head, under the claim OtterGrind1 releases (taken by RG1 at once). Second controller: a branch `rg1/<YYYYMMDD>` cut from that frozen commit; CLAUDE.md:14-16, :52-53, :114-116, :130-135 then name `rg1/` too, and allow cutting it from that commit rather than `origin/main` (the user's edit). **The `rg1/<YYYYMMDD>` name approved (user, 2026-12-20)**; CLAUDE.md names it | keep working on the OtterGrind1 run's `og1/<date>` branch: no CLAUDE.md change, but two procedures' commits in one merge |

## 14. Open questions

| # | Open | Recommend |
|---|---|---|
| 1 | Does t2 run ImgTest2 and HoltTest2 `+img` end to end on other `T2_MAC_ROOT`, `T2_HOST_ROOT`, `T2_IMAGES` (2.17)? Does a separate host root rebuild bko-holt per code on every host? | **Answered from the code (RG1-1, 2026-12-10); the farm proof (§15.1) confirms the run.** Yes, once the isolated world is seeded. t2 reads the roots from the environment (t2lib/__init__.py:189-195) and passes `T2_HOST_ROOT`, `T2_IMAGES`, `T2_WORK` on to every host step: the pin (img.py:460-466, tool_img.py:141-142, into `HOST_ROOT/img-pin/P`), the facts (facts.py:36-45), holt's runners and image sums (holt.py:817, :1409, :1447, :1584), ht1.sh's `+img` rescuer (`T2_HOST_ROOT/img-pin/PLAT`, ht1.sh:332). Locks, runs, pins, rows and the image-sum cache all live under the two roots; nothing in t2 refuses a non-default MAC_ROOT (only notifications go quiet, notify.py:115). Three things an empty world lacks: (a) the ledger: ImgTest2's refusal (plan.py:2206-2302) wants a PASS at each binary's digest (stic rows for restic-bko and rustic-bko, holt `code:` rows whose `meta.holt.sha256` is the image's bko-holt), so an empty MAC_ROOT refuses every grind image (exit 2); `rg t2 init` appends the real ledger's view to the isolated `mac.jsonl`, one way; (b) `holt-ref/` (holtbuild.py:102-130): without it a cross platform keeps its cross build with a "reference due" note; `rg t2 init` copies it; (c) `HOST_ROOT/cache/imgsum.json` (facts_host.py:582): without it the first run hashes the guests it needs (slow, not wrong); `rg world init` copies the real one. bko-holt per code: not on every host. `_ensure_holt` (holt.py:918) builds a platform its CODE lacks once, on one build host of `--hosts`, and ships it to the others by scp; but under its own `HOST_ROOT/holt-bin/CODE`, so a separate root builds again a CODE the real world has, and builds aren't reproducible (R14): the real rows don't vouch for that build. `+img` cells build nothing (they run the image's own binaries, holt.py step 0). So the grind's holt-bin is copied from the real `/bkoscratch/test2/holt-bin/CODE` when HoltTest2 built that code (`rg world init --holt-src auto`, the default: the seeded rows vouch for the same sha256), else from the isolated world's own HoltTest2 build (`--holt-src world`). Left to the proof: that the whole word ends PASS on such roots |
| 2 | What does a `holt.img_wide` key in classes.json re-key? | **Answered from the code (RG1-4, 2026-12-10): no edit is needed, and none was made.** Per candidate: (a) a `holt.img_wide` key in classes.json re-keys exactly one cell, gate:selftest (its harness globs `testvm/test2/*.json`, gate/layers.json `selftest`). No holt cell keys on classes.json (keys.py: a holt cell is holt/spec.json's entry merged over its kind and variant), no img cell (img/spec.json), no stic cell, and guest cells only key `entry:testvm/test2/classes.json#policy.guest.judge`, which this key leaves alone; classes.json is under `policy.unmapped_ignore` (`testvm/test2/**`), so no `changed:unmapped` either. But the key alone does nothing: t2 names `+img` cells only from `holt.img_panel` (plan.py:2915 `known_names`, words.py:222-225 refuses others, plan.py:3005 `check_classes`). (b) The t2lib edit that would read it (words.py, plan.py) re-keys gate:selftest too (`testvm/test2/t2lib/*.py`), and nothing else as long as hosts.py (stic plumbing: the four stic canaries), gate_judge.py (every gate layer's judge) and guest_judge.py (every guest cell) stay untouched; it would also change the live OtterGrind1 run's own t2 between cycles. (c) Widening `holt.img_panel` itself re-keys gate:selftest and puts 77 new `holt:G+img` cells in the real universe (never run: due) and in each platform's ImgTest2 panel (img.py `panel_decision`; `img:panel-owed`, and `ImgTest2 release` requires the whole panel, plan.py:1641-1656): the panels grow from 19 cells to 96, hours a platform. (d) holt/spec.json needs no edit: `variants.img` is on kinds `linux` and `bsd`, so every such entry has a `+img` key already; an edit there re-keys all 19 panel cells. **Built instead:** the list in `testvm/rescuegrind/img-wide.tsv` and an overlay clone for the isolated world (§15.7): t2 reads classes.json from its own checkout only (plan.Ctx.classes: `CHECKOUT/testvm/test2/classes.json`; no env var), so `rg l2 tree` clones the commit privately with an uncommitted classes.json whose `img_panel` is widened, and `rg l2 run` runs that clone's t2 in the isolated world. A wide cell keys there exactly as it would in the real world (classes.json is no holt input). `testvm/rescuegrind/**` is in no spec and no family's watch list: nothing re-keys |
| 3 | RAM floors of the six non-Linux images | **Answered (RG1-3, 2026-12-10): `testvm/rescuegrind/ram-floors.tsv`**, bisected in 32 MiB steps on default hardware, uefi then bios: linux 448, freebsd 224, netbsd 224, openbsd 192, dragonfly 160, illumos 1024, haiku 256 MiB (§15.6). A floor holds for the default 2 vCPUs: DragonFly at its floor fails with 1 or 16 |
| 4 | Which sources each image can rescue (rescuer pins, offline kinds) | **Answered (RG1-4, 2026-12-10): `testvm/rescuegrind/img-wide.tsv`**, from the specs, then a dry plan (`rg l2 plan all`) in the isolated world on the grind images. Of 103 sources (98 and the arm64 block's 5): 19 panel, 77 wide, 7 out. Wide: linux 66, freebsd 8 (all but the panel's freebsd14 and freebsd15-geli), netbsd 1 (alpinebsd), illumos 2 (oi2610-bios, omnios60-mirror); openbsd, dragonfly and haiku have no source beyond their panel one. Out: redox and sculpt2610 (kind `offline`, ht1-offline.sh: read off their disks by the Linux rescuer VM, no `+img` variant), and the 5 arm64 sources (no linux-arm64 image; img_panel's keys are words.PLATS). No source needs a rescuer pin of its own under `+img` (the drivers have no per-guest `+img` branch; the image replaces the rescuer). The dry plan: all 11 non-Linux wide cells due; of the 66 Linux ones 63 plan on a big host (cinqcent, chopin: RAM-disk ceiling 29 GiB), 28 of them only there (D 10-27 GiB, over the small hosts' 9), kubuntu2604 and tinyhat64 held (holds.json, for now), and **vanilla3+img on no host at all**: D 30 GiB (ram-sizes.tsv) over every host's RAM-disk ceiling, and `+img` runs only in the RAM disk (ht1.sh:441: its key would be on disk) |
| 5 | Can ht1.sh's `+img` rescuer take a `blkdebug` target and a QMP socket for L5? | **Answered from the code (RG1-6, 2026-12-17): not without an ht1.sh edit.** vm_up passes QEMU arguments through to vm-run (ht1.sh:863-872), but phase_rebuild fixes them (the share, the rescuer's kernel; ht1.sh:4045-4046) and has no hook; a hook would change ht1.sh, every holt cell's key input. So L5 boots the image itself as ht1.sh's `+img` does (img-boot.py over vm-run) with its own targets (raw files on `-blockdev`, blkdebug for the failing one, as l1.py's failing disk) and its own `-qmp` socket (§15.11). That blkdebug's write_aio fires on a raw target is the farm proof's *check* |
| 6 | Release images by VGA: is QMP screendump plus a text match enough, or OCR? | **Answered (RG1-3): neither a pixel hash nor OCR.** The menu shows the address, disks and key fingerprints, so its hash differs each boot (recorded, not judged). Instead: the menu on the serial port (Linux: an SSH login by key), a screendump with something drawn, the screen still, then `1` and `echo MARK >SERIAL_DEV` typed by QMP `send-key`; the mark must come out of a serial port, which proves a shell on the screen's console. Then an SSH login by key where the image has key access (Linux, FreeBSD). PASS on all seven, bios and uefi (§15.6) |
| 7 | The grind's wear and fan-out cost across seven hosts | fan out only to hosts that test; measure in RG1-8 |

## 15. Build steps

High Opus subagents for code (CLAUDE.md:21-25). Each step: deliverable,
proof, estimate (agent-days).

| Step | Deliverable | Proof | Est. |
|---|---|---|---|
| RG1-1 | The grind world: `rg` CLI skeleton, `rg world init` (dirs, links, holt-bin and rescue-bin from a commit), `rg build P [--refresh]` over img-one.sh with the grind env, the fan-out, `preflight-rg1`, janitor rows; Open 1 | a grind linux and haiku build on one host; `images/P` and its lock untouched (sha256 and mtime before and after); an isolated t2 ImgTest2 linux PASS | 3 d. **Code done 2026-12-10 (§15.1); farm proof deferred to the user** |
| RG1-2 | L6 checks and `size-budget.tsv`; self-update and stock-restic checks on each image | the checks run on all seven current images; a planted bin swap fails `manifest:bins` | 1 d. **Done 2026-12-10: code (§15.3), farm proof PASS (§15.4)** |
| RG1-3 | L1: boot-test.py hardware options, the profile set, the release-image VGA boot, RAM floors (Open 3), `profiles.tsv` | every profile boots on Linux; one deliberately bad profile FAILs with a clear line | 3 d. **Done 2026-12-10: code (§15.5), farm proof on Linux PASS and on the six others with findings (§15.6)** |
| RG1-4 | L2: `holt.img_wide` (Open 2, 4) and the grind word | one non-panel `+img` cell per platform PASSes in the isolated world | 1.5 d. **Done 2026-12-10: code (§15.7, no `holt.img_wide`: Open 2), proof (§15.8): PASS on linux, freebsd, illumos; netbsd's one source FAILs (a restore finding); openbsd, dragonfly, haiku have no non-panel source** |
| RG1-5 | L3: a runner over `stick-backup-qemu.py` and the stacks round trips, toram replug, cross-restores | Q1-Q42 run once on a grind image; the failures classified | 2 d. **Code built 2026-12-17 (§15.10); farm proof waits for Bigfoot** |
| RG1-6 | L5: the image-rescuer adverse runner (shared with OG2-7's `og2-loadkill` where built), Open 5 | a planted "any exit is success" bko-holt is caught as `silent-wrong` | 3 d. **Code built 2026-12-17 (§15.11; Open 5 answered); farm proof waits for Bigfoot** |
| RG1-7 | `testvm/rescuegrind/rescuegrind1.js` (beside rg, not in testvm/ottergrind/) and `docs/rescuegrind1.md` (the procedure) | a dry workflow run on a fake world, both branch settings; `node --check` | 2.5 d. **Done 2026-12-17 (§15.12): dry runs and `node --check` PASS; a real launch waits for Bigfoot** |
| RG1-8 | A first short run: Linux and haiku, L1, L2, L6, two cycles, a freeze and a report | REPORT.md with a verdict; build and matrix times measured (§7.4, §8) | 0.5 d (+1 farm day). **The `short` preset and its dry run built 2026-12-17 (§15.12); the run waits for Bigfoot** |
| RG1-9 | The first full RescueGrind1, after an OtterGrind1 freeze | the report's verdict | 0.5 d (+3 farm days) |
| RG1-10 | L4, once RT13 and RT14 are built: the screen runner per platform console | every golden path compared on Linux; one planted screen change FAILs | 2 d. **Not built: RT13 and RT14 are not in the repo (§15.13)** |

Totals: about 19 agent-days for RG1-1..10, plus about 4 farm days. L4's
step waits on RT13 and RT14 (about 3.5 agent-days of their own,
rescue-tui.md:2669-2670), which the user schedules.

### 15.1 RG1-1 as built (2026-12-10, Bigfoot, `og1/20261208`)

Code only: no host was written, no image built, no t2 run started (the
farm claim was OtterGrind1's). t2 is untouched.

- `testvm/rescuegrind/rg` (Python, stdlib; t2lib for `holt-code` and `t2
  init`). Subcommands, each with `--host H` (run on H from `--tree` there)
  where it acts on a host: `world init` (dirs, the four links, the real
  digest and image-sum caches copied, holt-bin by img-refresh-holt.sh from
  `--commit`'s CODE, and bko-mondo of `--commit` from `--mondo-build` (by
  default `/bkoscratch/mondo-build/bin`; refused without it), rescue-bin by
  img-refresh-rescue.sh from `--rescue-build`, else empty), `build P [--refresh [--parent SHA]]`
  (img-one.sh under `cmp-run.sh --reserve D M`, D as img-lanes.sh sizes it,
  WEAR_TAG `rg1:RUN:P`, the inputs scrubbed and set to the world, a
  `builds.jsonl` line), `seed P` (the farm's current set copied in, read
  only, as cycle 0's refresh parent), `status`, `real-state`, `xcopy` and
  the controller's `fanout` (stick/img-xcopy.sh with `BKO_DEST_*` naming
  DEST's grind dirs, after DEST's own guard), `preflight` (preflight-rg1),
  `holt-code`, `t2 init` and `t2 env` (the isolated world, §14 Open 1).
  `--dry-run` prints the guard's verdict, the env and the command.
- The guards: `guard_world` (no grind dir is, holds or lies in a real
  `images`, `holt-bin` or `rescue-bin`, by path, realpath or device and
  inode along the ancestors; no world dir a symlink), exit 2;
  `real_state`/`diff_state` around every build and seed (every top-level
  entry of the real `images/`, of each `images/P` and `images/P/test` by
  size, mtime and inode, the built platform's images and every SHA256SUMS,
  done.exit and provenance.json by sha256; the real `.lock-P` by stat only),
  exit 7 on any change; `builder_busy`/`wait_builder` (§5.1), exit 3.
- `testvm/rescuegrind/tests/test_rg.py`: 36 unit tests (guards, the proof
  catching a fake build that writes a real image, the builder lock held by
  another process and never taken, plan and dry run, world init, seed, the
  ledger seed, xcopy's DEST paths): `python3 -B -m unittest
  testvm/rescuegrind/tests/test_rg.py`.
- `testvm/janitor-rules.tsv`: the five rows of §10.

Not settled by the code, for the proof or later steps: the window between
rg's builder wait and img-one's own `flock -n` (a real build that takes the
builder in it fails the grind build, done.exit 1, and the grind's old set
is in prev-STAMP); `fanout` needs ssh from host to host, as img-xcopy.sh
always did; rescue-bin stays empty unless `--rescue-build` names a build,
and since 2026-12-14 (every image carries bko-rescue) img-one.sh then
builds nothing: a grind world needs `--rescue-build`, and since 2026-12-22
builds of `--commit` itself, a Linux one with its tests passed among them
(img-refresh-rescue.sh reads each `bko-rescue.built`).

**The deferred farm proof** (the user's; in a window with no farm-wide run,
the claim free or its holder's OK, and no real image build, round or
vm-update of haiku6 on the host). On the controller, from the primary
checkout at a commit that has `rg`:

```
cd ~/git/backotter && L=$FARM_CLAIM_OWNER && T='~/backotter-work/rg1-wt'
N=~/backotter-work/rg-$L/out && mkdir -p "$N"
H=$(testvm/pick-host --reserve 7 10 --guest haiku6 --hosts chopin,cinqcent,copland,cage,czerny,clementi)
# the tree, committed files only, as a -wt copy (CLAUDE.md: test other work from ~/backotter-work/<name>-wt)
ssh "m@$H.local" 'rm -rf ~/backotter-work/rg1-wt && mkdir -p ~/backotter-work/rg1-wt'
git archive HEAD | ssh "m@$H.local" 'tar -x -C ~/backotter-work/rg1-wt'
git rev-parse --short=7 HEAD | ssh "m@$H.local" 'tee ~/backotter-work/rg1-wt/testvm/.backotter-commit >~/backotter-work/rg1-wt/stick/.backotter-commit'
# the world (holt-bin from HEAD's HoltTest2 build on H: /bkoscratch/test2/holt-bin/CODE)
testvm/rescuegrind/rg --host "$H" world init --label "$L" --tree "$T" --dry-run
testvm/rescuegrind/rg --host "$H" world init --label "$L" --tree "$T" --commit HEAD
testvm/rescuegrind/rg preflight --label "$L" --hosts "$H" --tree "$T"
# the real images before
testvm/rescuegrind/rg --host "$H" real-state --label "$L" --hash linux,haiku --json --tree "$T" >"$N/real-before.json"
# two grind builds (each prints its builds.jsonl line: done_exit "0", real_unchanged true)
for P in linux haiku; do testvm/rescuegrind/rg --host "$H" build $P --label "$L" --tree "$T" --dry-run; done
testvm/rescuegrind/rg --host "$H" build linux --label "$L" --tree "$T"
testvm/rescuegrind/rg --host "$H" build haiku --label "$L" --tree "$T"
# the isolated t2 world: ImgTest2 linux on H alone
testvm/rescuegrind/rg t2 init --label "$L"
( eval "$(testvm/rescuegrind/rg t2 env --label "$L")"
  testvm/test2/t2 ImgTest2 linux plan --hosts "$H" &&
  testvm/test2/t2 ImgTest2 linux --hosts "$H" --harness-stop 4 )
# the real images after: no difference at all
testvm/rescuegrind/rg --host "$H" real-state --label "$L" --hash linux,haiku --json --tree "$T" >"$N/real-after.json"
diff "$N/real-before.json" "$N/real-after.json" && echo "real images/linux, images/haiku and their locks unchanged"
```

PASS: both builds exit 0; the ImgTest2 run ends PASS with its rows in
`rg-$L/t2` alone; the diff is empty. If `world init --commit HEAD` finds
no HoltTest2 build of HEAD's code on H, give a commit whose code is there
(`rg holt-code COMMIT`; on 2026-12-10 every host had aff9e5b5's,
0994495f88dd), or run that HoltTest2 first. If the plan refuses the image
(a binary with no PASS), Open 1's (a) names the row it wants. If the run
itself won't go on these roots, §14's fallback stands: the sidecar runs
boot-modes.sh and ht1.sh itself.

### 15.2 RG1-1 farm proof: PASS (2026-12-10, cinqcent, beside OtterGrind1)

Run with the user's OK while OtterGrind1 (`og-20261208`) held the claim.
`L=linux-og` was set by hand: `FARM_CLAIM_OWNER` was unset in the shell,
and `real-state` needs `--label` (now in the commands above). Host by
`pick-host --reserve 7 10 --guest haiku6`: cinqcent. Tree 4f55ce3 as
`~/backotter-work/rg1-wt`; holt-bin from the real build of code
0994495f88dd. `rg preflight`: PASS (one WARN: the ledger, before `rg t2
init`).

| Step | Result |
|---|---|
| `build linux` (full) | done_exit 0, 6.4 min; release f398879b..., test 3d22bdd3...; real unchanged (278 entries) |
| `build haiku` (full) | done_exit 0, 4.4 min; release 83deefbd..., test 2c8eade6...; real unchanged |
| `rg t2 init` | 210,630 real rows copied; holt-ref copied |
| `t2 ImgTest2 linux --hosts cinqcent --harness-stop 4` | run t2i-20261210T1756-9b17: img:linux boot PASS, 2.2 gm; panel not needed (storage pieces unchanged); rows only in `rg-linux-og/t2/ledger` and the world's runs dirs, none in the real ledger or `/bkoscratch/test2` |
| real-state before vs after | no difference |

Open 1 is settled: t2 runs ImgTest2 end to end on the isolated roots. One
leak, harmless: t2's code copy goes to the real
`~/backotter-work/t2/copy/COMMIT` on the host (`rg t2 env` sets no
T2_WORK); it is the commit's committed code that any run of that commit
would copy, shared by key. A later step may set T2_WORK in the world if
strict isolation is wanted. Not yet exercised: the `+img` panel on a grind
image (t2 skipped it: storage pieces unchanged), refresh builds, `seed`,
`fanout`.

### 15.3 RG1-2 as built (2026-12-10, Bigfoot, `og1/20261208`)

Commits fb1b70ba (code), 1a5f9b7d (the BSDs' od columns, found by the
proof), 287896e4 (the RAM dir after a Haiku boot, found by the proof). t2,
stick/, holt/src, rescue/src and the forks are untouched.

- `rg [--host H] l6 P [--real | --set DIR] [--mode uefi|bios]
  [--stock-restic PATH] [--run RUN] [--no-boot] [--dry-run]` checks one
  set: the grind's `images/P`, the farm's (`--real`, read only) or a copy
  inside the grind world (`--set`; refused outside it or in a real images
  dir). Off the files: `sums` (each image as its SHA256SUMS and the
  provenance say), `size` (`testvm/rescuegrind/size-budget.tsv`),
  `release-bins` (both images' binaries in their build's `os-tree.txt`
  against `bko-bin.sha256`, img-swap.tsv's bin rows: the release image is
  never booted), `release-same` (Linux, t2lib's `release_same`), `inputs`
  (`img_inputs.py digest` now against the provenance's base, bins and tests
  digests, with the world's inputs and the world's hash cache; a farm set
  whose inputs moved is STALE, which doesn't fail it; a grind set's FAIL)
  and `refresh-check` (a refresh's, against its parent among the set's
  `prev-*`, else the build's own `refresh-check.txt`; a full build SKIPs).
- Then one boot of the test image, copied into the RAM disk and checked
  against SHA256SUMS, under `cmp-run.sh --reserve D 4.5`
  (D = image + 1 GiB; WEAR_TAG `rg1:RUN:l6.P`), by the tree's boot-test.py
  run from a harness dir of links to the tree's `stick/` in which
  `P/checks.sh` is the platform's own with L6's lines after it (nothing of
  stick/ is written; ImgTest2's keys don't move). With `--manifest`:
  `boot`, `product-checks` (the platform's own checks, reported),
  `manifest`, `manifest:bins` (t2lib's `check_manifest_bins`), `versions`
  (`+backotter.N` in both; on Haiku restic-bko must be absent, from
  `testvm/test2/img/spec.json`), `self-update` (`restic-bko self-update
  --output` and `rustic-bko self-update`, both through a dead proxy, must
  exit non-zero as an unknown command or "built without the self-update
  feature") and `stock-restic` (the guest makes a repository each with
  restic-bko and rustic-bko of one file, tars and gzips them and types them
  back as `od` hex lines; the host checks the size, unpacks them, refusing
  any odd member, and runs its stock restic, which must not be a BackOtter
  build: `check --read-data`, `ls latest`, a restore of that file, its
  content compared).
- Records: `rg-L/out/l6/RUN/P/` (result.json, serial.log, manifest.json,
  the typed checks.sh, the dump), a line in `rg-L/out/l6.jsonl`. The real
  `images/` is compared around every run as for a build (exit 7). Exit 0
  PASS, 1 a FAIL or HARNESS.
- `size-budget.tsv`: the farm's current images (built 2026-12-09, release
  and test the same size) plus 10 %, rounded up to a MiB, as §4.6 says.
- Tests: `testvm/rescuegrind/tests/test_rg_l6.py`, 21 (the typed lines run
  by `sh` with stand-in tools; the dump, the BSD od columns, a cut dump;
  self-update present, a version without `+backotter`, a BackOtter "stock"
  restic; the offline checks; whole runs with a stand-in cmp-run.sh and
  boot-test.py, the planted swap among them). With test_rg.py's 36:
  `python3 -B -m unittest testvm/rescuegrind/tests/test_rg.py
  testvm/rescuegrind/tests/test_rg_l6.py`, 57 OK.

### 15.4 RG1-2 farm proof: PASS (2026-12-10, beside OtterGrind1)

With the user's OK, while OtterGrind1 held the claim (not taken or
touched); `L=linux-og`. Each host's tree a `git archive` of the commit as
`~/backotter-work/rg1-wt`; worlds by `rg world init` (no `--commit`). The
farm's current images are the same set on cinqcent, cage and clementi
(SHA256SUMS compared). The first try queued on cinqcent (OtterGrind1 had its
room) and was stopped by TERM to its own cmp-run.sh; `pick-host` then
showed cage and clementi idle. `real-state --hash all` before and after on
all three hosts: no difference.

The farm's seven images, `rg l6 P --real --run RG1-2b` at 1a5f9b7d (cage:
linux and the three BSDs; clementi: dragonfly, illumos, haiku), boot uefi:

| P | Verdict | size / budget (MiB) | manifest:bins | versions | self-update | stock restic 0.18.0 reads | inputs |
|---|---|---|---|---|---|---|---|
| linux | PASS (1.0 min) | 1220.0 / 1342 | PASS (3 bins) | restic 0.20.0+backotter.4, rustic 0.12.0+backotter.7 | refused, both | restic-bko's, rustic-bko's | STALE |
| freebsd | PASS (1.0) | 1153.1 / 1269 | PASS (3) | the same | refused, both | both | STALE |
| netbsd | PASS (0.8) | 811.0 / 893 | PASS (3) | the same | refused, both | both | STALE |
| openbsd | PASS (0.8) | 1013.0 / 1115 | PASS (3) | the same | refused, both | both | STALE |
| dragonfly | PASS (1.6) | 1539.6 / 1694 | PASS (3) | the same | refused, both | both | STALE |
| illumos | PASS (1.0) | 496.0 / 546 | PASS (3) | the same | refused, both | both | STALE |
| haiku | PASS (0.7) | 1131.0 / 1245 | PASS (2) | rustic 0.12.0+backotter.7; no restic-bko, as spec.json says | refused (rustic) | rustic-bko's | STALE |

Every image: `sums`, `release-bins`, `boot` and the platform's own checks
PASS (54 Linux, 26-30 the others); `release-same` PASS on Linux;
`refresh-check` SKIP (all seven are full builds). Haiku again at 287896e4
(RG1-2c): PASS, its RAM dir gone.

The planted swap, on cinqcent in the grind world: `rg-linux-og/l6-plant/haiku`
is the grind haiku set (4f55ce3, its `bko-bin.sha256` naming bko-holt
104f320e...) with its `test/` replaced by the farm's (whose image carries
bko-holt 64c15238...). `rg l6 haiku --set ...`: FAIL, `manifest:bins`
"bko-holt is 64c152382e15, bko-bin.sha256 says 104f320e46d8"; `release-bins`
and `sums` FAIL too; the rest PASS. The grind haiku set itself
(`rg l6 haiku`, RG1-2-grind): PASS, `inputs` PASS (its world's digests).

Findings:
- No product bug. On all seven images both archivers carry
  `+backotter.N`, both refuse `self-update`, and stock restic 0.18.0 checks
  (`--read-data`), lists and restores from repositories that the image's
  restic-bko and rustic-bko wrote.
- The farm's images are STALE against the head: stick/ inputs moved since
  their 2026-12-09 builds (`config-partition/*`, `marker.py`, the linux
  layer's console and key-access, `dragonfly/build.sh`, every platform's
  config-checks.sh and boot-test.py), and on openbsd and haiku the media
  (`img-media/P/MEDIA`) too. The bins have not moved. Images built today
  would differ from them; that is the next image round's (the user's), not
  a defect of these images.
- Two harness bugs, found by the run and fixed in it: the BSDs' `od` pads
  its columns with several spaces (1a5f9b7d), and stock restic's restore
  keeps Haiku's read-only `/boot/system`, so the RAM dir's plain `rm -rf`
  failed (287896e4; the three dirs it left were removed by hand).

Left: `refresh-check` on a real refresh (no refresh build on the farm yet;
unit-tested); the release image is checked from its tree listing, not
booted (its VGA boot is RG1-3's). Records: `rg-linux-og/out/l6/` on cage
(RG1-2, the first try's BSD HARNESS rows; RG1-2b), clementi (RG1-2b, RG1-2c)
and cinqcent (RG1-2, the stopped try; RG1-2-grind, RG1-2-plant).

### 15.5 RG1-3 as built (2026-12-10, Bigfoot, `og1/20261208`)

Commits 72dad733 (code); found by the proof: caead53e, ee903069, f04d94e3,
828bcaed, b982bd08, 8e6a3b50, dcbb2427, 103fd133, babf0737; the tables
7455b3fc (`ram-floors.tsv`) and 3488f427 (`profiles.tsv`'s unsupported
rows); this text. `stick/boot-test.py`, `stick/boot-modes.sh` and the rest of
stick/, t2, holt/src, rescue/src and the forks are untouched: no ImgTest2
or HoltTest2 `+img` cell re-keys.

- `testvm/rescuegrind/l1.py` holds the hardware options instead of
  boot-test.py. `l1.py boot` loads the tree's boot-test.py as a module from
  a harness dir of links to the tree's `stick/` (as `rg l6` does), in which
  `P/checks.sh` is the platform's own with L1's two lines after it, and
  wraps its `qemu_command()`: the command boot-test.py builds is changed
  only as the profile says (`-smp`, `-m`, the machine's first field, the
  USB controller's driver, or the stick's `usb-storage` device swapped for
  `ide-hd` on an added AHCI, `nvme` or `virtio-blk-pci`, same bootindex;
  extra disks and `-vga none` appended). A boot-test.py whose command no
  longer has one USB controller and one stick is refused (a unit test
  holds the wrapper to today's command). The menu, the checks, the zoo
  guard and the power-off stay boot-test.py's.
- Factors (§4.1): firmware bios|uefi; RAM `floor`, `floor+N` or MiB;
  vCPUs 1|2|4|8|16; machine q35|pc; the stick on xhci, ehci, sata (AHCI),
  nvme or virtio (virtio-blk); extra disks none, blank (a 2 TiB sparse
  qcow2 on its own AHCI, serial BKOBLANK; any write to it FAILs) or failing
  (1 GiB on virtio-blk whose every read and write fails with EIO, by
  QEMU's `blkdebug`, serial BKOFAIL); VGA std (today's: QEMU's default
  card, no display) or none (no graphics card). The USB controller stays
  whatever the stick's bus: the zoo's USB stick is on it. The zoo is
  attached on every boot (`vm-store ensure ro-boot-zoo@VID`, as
  boot-modes.sh).
- Under `vga none` a platform's checks of its screen (`console-screen`,
  and the root shells on its virtual terminals: FreeBSD's
  `ttyv1-root-shell`, NetBSD's `ttyE1-root-shell`, DragonFly's and
  illumos's `root-shells`; Linux's run without a card and count) are
  noted, not counted.
- `testvm/rescuegrind/profiles.tsv`: p01-p20, a pairwise set in which every
  two values of any two factors meet, firmware included (a unit test
  checks it). Not "about 12 profiles, each under bios and uefi": five buses
  times four RAM levels need 20 rows for any pairwise set; with the firmware
  a factor that is 20 boots a platform, not 24, and every value meets both
  firmwares. Plus `bad-ram` (Linux, bios, 96 MiB, expect fail: the oracle's
  own check), and `unsupported PLATFORM FACTOR=VALUE CAUSE` rows (skipped
  as UNSUPPORTED unless `--all-rows`).
- Oracle per boot: boot-test.py's verdict (the menu, `checks.sh`,
  `config-checks.sh`, the zoo unchanged); `l1-hw` (the guest's CPU count
  must be the profile's; its memory recorded); `l1-kernel-log` (no oops,
  panic, hung task, soft lockup, call trace or fatal trap in the kernel's
  log; Haiku's syslog); no such line on the serial console either; the
  blank disk unwritten. A FAIL prints one line with its first cause (the
  panic line, the zoo's FAIL line, the check that failed, the console's
  last line on a timeout).
- `testvm/rescuegrind/ram-floors.tsv` (Open 3): the floor is the lowest MiB,
  in 32 MiB steps, at which the test image boots and passes its checks on
  the platform's default hardware (2 vCPUs), bisected under uefi (2048
  tried first; 64 assumed too small), confirmed by a second boot (raised
  by a step while that fails), then booted under bios at that floor
  (bisected up if bios needs more). The profiles' `floor` rows read it.
- The release boot (Open 6): the release image's default entry, on the
  platform's default hardware, under uefi and bios. Up: the console's menu
  on the serial port (every image but Linux's runs it there too), or on
  Linux, whose default entry has no serial console, an SSH login by key
  (`stick/add-ssh-key.sh` on the RAM copy; Linux and FreeBSD only have key
  access). Then QMP screendumps (PPM and PNG, kept): something drawn
  (`menu-screen`); `1` and Enter typed by QMP `send-key` (the screen's
  console: Shell) and `echo MARK >SERIAL_DEV` with a fresh mark, which must
  come out of the serial port (`keyboard-shell`: only the screen's console
  takes the keyboard, so the mark proves a shell on it); the screen changed
  (`shell-screen`); on Linux and FreeBSD an SSH login by key (`key-login`)
  and, on Linux, no `console=ttyS0` on the kernel's command line
  (`default-entry`); `poweroff` typed; the zoo's verdict. Better than a
  pixel hash of the menu: the menu shows the guest's address, disks and,
  with keys, their fingerprints, so a hash differs from boot to boot; the
  hash of its top quarter is recorded, not judged. OCR is not needed.
  Nothing is typed until the screen is still (two dumps 3 s apart differ
  in under 0.2% of pixels, up to 90 s): Haiku's uefi desktop, still
  drawing, once took the keys into WebPositive, which searched the web
  for the typed line. Haiku's first serial port is its serial console's
  alone ("Device/File/Resource busy") and the release kernel's
  `/dev/dprintf` reaches no port, so Haiku's release boot gets a second
  port (COM2, `/dev/ports/pc_serial1`, `serial2.log`) for the mark.
  The still screen did not hold (RG1-4's pass, uefi and bios): Haiku's
  first boot opens an `ssh-keygen` window (openssh's first-boot key
  script), which leaves the BackOtter Terminal inactive (grey tab) and no
  window active, so the keys went to the desktop (Tracker), whose Enter
  opened the Be Book link in WebPositive; the next `1` and Enter went into
  its address bar. So on Haiku (`FOCUS_CLICK`) the release boot also gets
  a USB tablet (`usb-tablet` on boot-test.py's controller) and, before
  each round of typing, clicks the centre of the console's text area (the
  biggest all-white region of the screendump) until the screen shows an
  active tab (Haiku's yellow) just above that area (`focus_console`, up to
  3 clicks, `focus.png` kept); if it never does, nothing is typed and
  `keyboard-shell` FAILs with what the screen showed. A real user clicks
  the window too; the image's lost focus at first boot is an image
  finding, not fixed here.
- `rg [--host H] l1 P [--real | --set DIR] [--parts
  floor,profiles,release,modes] [--profiles all|NAME,...] [--all-rows]
  [--floor-mib N] [--width W] [--mem M] [--timeout S] [--run RUN]
  [--dry-run]`: the test image copied to the RAM dir, `l1.py run` under
  `cmp-run.sh --reserve D M` (D: the images, overlays, the modes' 2-stick
  copies; M: the biggest profile's guest and 0.5 GiB, or WIDTH guests of
  4.5 GiB), boots WIDTH at once within M; `modes` runs the tree's
  boot-modes.sh with Linux's 18 modes. WEAR_TAG `rg1:RUN:l1.P`. Records in
  `rg-L/out/l1/RUN/P/` (results.json, l1.log, a dir a boot: serial.log,
  boot.out, result.json, the screendumps), a line in `rg-L/out/l1.jsonl`;
  the real `images/P` compared around it (exit 7). Exit 0 PASS (XFAIL and
  UNSUPPORTED pass; XPASS, FAIL and HARNESS don't), 1 not.
- `l1.py rejudge RECORDS --tree T [--profiles-tsv F]` (by hand): a run's
  boots judged again by today's judge, a FAIL that `profiles.tsv` now
  calls unsupported UNSUPPORTED; `results.orig.json` kept. The proof's
  early records (judged before the screen-check and unsupported fixes)
  were rejudged so.
- Tests: `testvm/rescuegrind/tests/test_l1.py`, 28 tests (the table and its
  pairwise check; each option against boot-test.py's real command; the
  guest lines under `sh` with stand-in tools, an echoed line among them;
  the judging; the bisection; the screen helpers; whole `rg l1` runs with a
  stand-in cmp-run.sh, boot-test.py and vm-store, `bad-ram` an XFAIL). With
  the others: `python3 -B -m unittest testvm/rescuegrind/tests/test_rg.py
  testvm/rescuegrind/tests/test_rg_l6.py
  testvm/rescuegrind/tests/test_l1.py`, 85 OK.

### 15.6 RG1-3 farm proof (2026-12-10, beside OtterGrind1)

Linux's proof PASS: all 20 profiles PASS (p04, p06, p09, p15 and p17,
16 GiB, on chopin; the rest on czerny), `bad-ram` an XFAIL with the line
`boot FAILED: [    0.980266] Kernel panic - not syncing: VFS: Unable to
mount` (96 MiB, bios); the release image PASS under uefi and bios; the
18 boot-modes.sh modes PASS (chopin). The six others' profiles, floors and
release boots ran too, on cage (freebsd, illumos), clementi (netbsd, haiku
again), copland (openbsd), czerny (dragonfly, linux), chopin (the 16 GiB
rows, haiku, illumos's floor and linux's release and modes) and cinqcent
(the smoke run), each under `cmp-run.sh --reserve`, WEAR_TAG
`rg1:RG1-3*:l1.P`, from per-commit trees `~/backotter-work/rg1-SHA-wt`.
The records judged before 828bcaed, b982bd08 and 3488f427 were rejudged
(`l1.py rejudge`). Counts are over p01-p20.

| Platform | Profiles | RAM floor (MiB) | Release VGA (uefi, bios) |
|---|---|---|---|
| linux | 20 PASS; `bad-ram` XFAIL | 448 | PASS, PASS (key login, no `console=ttyS0`) |
| freebsd | 16 PASS, 4 UNSUPPORTED (xHCI: p01-p04) | 224 | PASS, PASS (key login) |
| netbsd | 20 PASS | 224 | PASS, PASS |
| openbsd | 10 PASS (every `vga std` row), 10 FAIL (every `vga none` row) | 192 | PASS, PASS |
| dragonfly | 11 PASS, 4 UNSUPPORTED (xHCI: p01-p04), 5 FAIL (p09, p13, p14, p18, p19) | 160 | PASS, PASS |
| illumos | 10 PASS (every `vga std` row), 10 FAIL (every `vga none` row) | 1024 | PASS, PASS |
| haiku | 13 PASS, 7 FAIL (p07, p08, p15, p17-p20) | 256 | PASS, PASS (after 103fd133, babf0737) |

Floors (`ram-floors.tsv`; one step below: what happens):
- linux 448: at 416 `Kernel panic - not syncing: No working init found`
  (the initramfs did not fit: a misleading line), at 288 GRUB's prompt.
- freebsd 224: at 192 OVMF drops to its UEFI shell.
- netbsd 224: at 192 the loader says it couldn't allocate kernel space.
- openbsd 192: at 160 the console's process is Killed (out of memory).
- dragonfly 160: at 128 a panic within 3 s.
- illumos 1024: below it nothing on serial after `Booting...`.
- haiku 256: at 224 the shell comes up but the checks stall.

Product findings (reported, not fixed; user items):
1. **OpenBSD without a graphics card has no console at all.** Every
   `vga none` row times out: under bios nothing on serial; under uefi the
   loader's `entry point at 0x1001000` and then nothing, no getty on
   tty00 within 300 s. By design the loader and kernel stay on the screen
   (stick/openbsd/build.sh:471-472); a headless machine gets no rescue
   console. With a card every row PASSes (xHCI too: p04).
2. **illumos without a graphics card floods its serial console.**
   `svc:/system/vtdaemon:default exited with status 1` several times a
   second (vtdaemon is enabled with hotkeys, stick/illumos/build.sh:426);
   the menu and a shell come up between the lines, but the checks never
   finish. Every `vga none` row FAILs; every `vga std` row PASSes.
3. **Haiku cannot boot from a virtio-blk disk.** p18-p20 (and p17,
   16 GiB): the loader starts the kernel, which panics
   `PANIC: did not find any boot partitions!` into kdebug.
4. **Haiku's remote access fails under uefi with no graphics card, often.**
   p07 and p08 (EHCI, the failing disk; twice each): `Privilege separation
   user sshd does not exist`; p15 (NVMe, the blank disk, 16 vCPUs):
   `Connection refused`. p02 and p03 (uefi, `vga none`, xHCI) PASS, as
   every bios `vga none` row does; the factor is not isolated.
5. **DragonFly under bios with 1 vCPU: no SSH.** p09, p14, p18 (bios,
   1 vCPU; SATA, NVMe, virtio; 16 GiB, 160, 416 MiB): `remote-access`
   gets `Connection refused` from sshd (p18's second try timed out
   instead). p07 (uefi, 1 vCPU) PASSes.
6. **DragonFly's floor holds only at 2 vCPUs.** p19 (160 MiB, 16 vCPUs):
   `binaries` Killed (out of memory). Its floor is the default hardware's.
7. **DragonFly p13 hangs** (bios, q35, NVMe stick, failing disk, 4 vCPUs,
   `vga none`; twice) after `dm_target_zero: Successfully initialized`.
   Cause not isolated.
8. Linux below its floor panics with `No working init found`, which
   reads like a broken image, not too little RAM.

Known QEMU and OS limits, now `unsupported` rows in `profiles.tsv`:
FreeBSD 15.1's umass on QEMU's xHCI (bad CSW signature; the root never
mounts) and DragonFly 6.4's xHCI (no USB device; `mountroot>`), both on
`pc` and q35. DragonFly on q35 itself boots (p08, p10-p12).

Harness bugs found by the proof and fixed in it: NetBSD and DragonFly echo
typed lines, so the oops scan matched L1's own command (caead53e); the
floor booted 2048 MiB twice (ee903069); the shell's lines are below the
menu's top quarter (f04d94e3); the screen's checks under `vga none`
(828bcaed, b982bd08); a panic then a timeout gave the timeout as the cause
(dcbb2427); typing before Haiku's uefi desktop was still (103fd133);
Haiku's first serial port is the console's alone and the release kernel's
dprintf reaches none (dcbb2427, babf0737).

Real images: `rg real-state --hash all` on each host before and after,
unchanged on all six hosts. Records: `rg-linux-og/out/l1/RG1-3-*/P/` on the
hosts named above, a line each in `rg-linux-og/out/l1.jsonl`. The first
smoke run on cinqcent queued too long and was stopped (TERM to its
cmp-run), as were three queued 16 GiB runs there (moved to chopin).

User items:
- **Upstreaming the options into `stick/boot-test.py`** (`--ram-mib`,
  `--cpus`, `--machine`, `--bus`, `--extra`, `--vga`, the release boot's
  screen steps): boot-test.py is a harness input of every ImgTest2 image
  cell (img/spec.json kinds.image.harness; a harness change leaves them
  soft-stale, not due, img/spec.json's note) and of every HoltTest2 `+img`
  cell (holt/spec.json variants.img.harness: re-keyed, due); classes.json
  watch.img lists it too. Do it in an image round, before an OtterGrind1
  freeze, not during one.
- Findings 1-7: fix in the image, or mark the factor `unsupported` in
  `profiles.tsv` (a user call: they are the rescue images' own gaps, not
  QEMU's).

### 15.7 RG1-4 as built (2026-12-10, Bigfoot, `og1/20261208`)

Commits 29ddae43 (code, list, tests), 00a78552 (found by the proof: one
`+img` run at a time holds a world's pins, `t2h-...: it holds the +img
pins`, so the platforms go in one run over their hosts, and `rg l2 run`
pins each platform where its grind image is, refusing only when no host
has it); this text. classes.json, t2lib,
holt/spec.json, img/spec.json, stick/, holt/src, rescue/src and the forks
are untouched: no real cell re-keys (Open 2).

- `testvm/rescuegrind/l2.py` holds the list and the overlay. `derive()`
  reads every HoltTest2 source (classes.json `holt.families`, `no_family`,
  the arm64 block's families) and its platform and kind (holt/spec.json):
  `panel` (in `holt.img_panel`), `wide` (its kind runs `+img`, its
  platform one of the seven images': L2's cells) or `out` (why: a kind
  with no `+img`, a platform with no image, no spec entry).
  `testvm/rescuegrind/img-wide.tsv` is its output, committed; `l2.py list
  --check` (and a unit test) holds it to the specs, `--write` renews it.
  `overlay()` widens each platform's `img_panel` guests by its wide
  sources and refuses to change anything else (`only_panel_changed`); a
  unit test runs t2's own `check_classes` on the real overlay (no errors).
- `rg l2 list [--check|--write] [--json]`.
- `rg l2 tree [--commit C]`: the overlay clone `NOTES/t2-tree` (NOTES:
  `~/backotter-work/rg-L`, beside the isolated MAC_ROOT): `git clone
  --shared --no-checkout` of this checkout once, then checked out detached
  at C by force and cleaned, classes.json overwritten by the overlay (the
  list derived from C's own specs), `git status` must show that one file
  and nothing else; `NOTES/t2-tree.json` records the commit and the
  overlay's sha256. Refused: a tree that is, holds or lies in the
  checkout, a link, or a directory that is not rg's clone (its alternates
  must name this checkout's objects): nobody else's work is checked out
  over.
- `rg [--host H] l2 pin P...` (on a host, from `--tree` there): the tree's
  `t2-host tool img pin P...` with `T2_WORK` the grind world,
  `T2_HOST_ROOT` the isolated one, `T2_IMAGES` the grind's images (the
  shell's T2_* dropped). Why: the pin takes bko-holt from `WORK/holt-bin`
  (tool_img.py `pin_bins`), and t2's own pin in the isolated world (its
  work dir the real `~/backotter-work`) compares the grind image's bko-holt
  with the real holt-bin's and goes `bins-stale` (seen on cinqcent: the
  RG1-1 grind linux image's 4272c2d1 against the real 744132fc). Pinned
  first with the grind's holt-bin (the image's own), t2's later pin keeps
  binaries that match the image's `bko-bin.sha256`. Refused when the
  world's guard fails or its t2 host root is the real one; exit 1 when a
  platform's pin is refused or stale.
- `rg l2 plan|run CELL... --hosts H,H` (controller): CELL a source,
  `SOURCE+img`, a platform (its wide sources) or `all`; wide or panel
  sources only, an `out` one refused with its why. Checks the clone
  (`rg l2 tree` first, its HEAD and classes.json as recorded, no other
  change), pins on every host (`run`; `plan --pin`), then the clone's `t2
  HoltTest2 SOURCE+img... [plan] --hosts H,H [--harness-stop 4]` with
  `rg t2 env`'s roots set by rg (`T2_MAC_ROOT`, `T2_HOST_ROOT`,
  `T2_IMAGES`; the shell's T2_* dropped, so a shell with the real roots
  can't send it to the real world). A TERM to rg goes to that t2 (its
  own). A line in `NOTES/out/l2.jsonl` (cells, hosts, commit, the
  overlay's sha256, the holt run id, the exit).
- In the isolated world the clone's copy is dirty (classes.json), so the
  hosts' code copy is `COMMIT.dHASH` in the real t2 copy root
  (`~/backotter-work/t2/copy`, as RG1-1's leak; a copy of its own id that
  no real run uses) and its rows say `committed: false`. ImgTest2 in the
  isolated world runs from the primary checkout (its panel the real one),
  never from the clone, whose panel is 96 cells.
- Tests: `testvm/rescuegrind/tests/test_l2.py`, 16 (the committed list
  against the specs; the real list's shape; a fixture's statuses and
  order; the TSV round trip and check; the overlay changing only
  `img_panel`, an unknown source refused, the real overlay through t2's
  `check_classes`; cell names and refusals; `rg l2 tree` on a fixture
  repository, idempotent, never the checkout or another's dir; `rg l2 run`
  and `plan` with a stand-in t2, the real roots in the shell dropped;
  dry runs naming the pins; a platform pinned where its image is, refused
  when no host has it; a tampered clone refused; `rg l2 pin` with a
  stand-in t2-host: the grind world as T2_WORK, stale exit 1, the real
  host root refused), 17. With the others: `python3 -B -m unittest
  testvm/rescuegrind/tests/test_rg.py testvm/rescuegrind/tests/test_rg_l6.py
  testvm/rescuegrind/tests/test_l1.py testvm/rescuegrind/tests/test_l2.py`,
  102 OK.

### 15.8 RG1-4 farm proof (2026-12-10, beside OtterGrind1)

With the user's OK, while OtterGrind1 held the claim (not taken or
touched); `L=linux-og`. Tree 29ddae43 as `~/backotter-work/rg1-29ddae4-wt`
on chopin, copland, clementi and czerny (cinqcent was full: OtterGrind1);
each world by `rg world init --commit 29ddae43` (holt-bin from HoltTest2's
real build of code 056e9535, already on every host). Four grind builds in
parallel, `rg build P --run RG1-4` (WEAR_TAG `rg1:RG1-4:P`), each done_exit
0 and `real_unchanged`: illumos on chopin (19.5 min; test 14c6e71c...),
freebsd on copland (7.1; e059d68a...), netbsd on clementi (3.9;
784825ec...), linux on czerny (5.0; a0a32a83...). Overlay clone at
29ddae43. `rg real-state --hash all` before and after on the four hosts:
no difference. The rows are only in the isolated world's ledgers
(`/bkoscratch/rg-linux-og/t2/ledger`, `committed: false`, the overlay's
dirty map); none in the real ones.

| Platform | Non-panel cell | Host | Run | Verdict |
|---|---|---|---|---|
| linux | alpine324+img | czerny | t2h-20261210T2216-c852 | PASS (22 checks, 1.2 gm) |
| freebsd | freebsd15+img | copland | t2h-20261210T2216-c852 | PASS (23, 3.7 gm) |
| illumos | oi2610-bios+img | chopin | t2h-20261210T2216-c852 | PASS (28, 17.0 gm) |
| netbsd | alpinebsd+img (its only one) | clementi | t2h-20261210T2108-7707 (and its rerun -r2) | **FAIL**, twice: a restore finding (below). The panel's netbsd11+img on the same grind image: PASS (23, t2h-20261210T2216-c852) |
| openbsd | none (openbsd8 is the panel's) | | | no non-panel source |
| dragonfly | none (dragonfly6 is the panel's) | | | no non-panel source |
| haiku | none (haiku6 is the panel's) | | | no non-panel source |

Each PASS is HoltTest2's whole judgement (judge.py, fsmeta.py, the
restored disk's first boot) with the image's own bko-holt and rustic-bko,
rebuilt in the grind image booted as the rescuer.

Findings:
1. **bko-holt on the NetBSD image cannot restore alpinebsd** (a restore
   bug, holt/src; reported, not fixed). In the rebuild, `load --only
   format` runs `newfs ... NAME=AlpineBSD`, which goes to the right wedge,
   `/dev/rdk5` on the target ld1 (the image's own stick ld0 holds dk0-dk2:
   EFI system, BackOtter root, BackOtter config), and then fails: `format
   ran, but the disks don't show it done: not done (not made yet:
   NAME=AlpineBSD (ufs))`; nothing is restored (mtree: 7350 differences,
   the restored disk doesn't boot). The plan's comment still says `# dk2:
   UFS as the source's`. In HoltTest2's plain alpinebsd run on the same
   host the same day (netbsd11 guest as the rescuer, t2h-20261210T1806-9417)
   the target's wedge is dk2 and format PASSes. So the post-format check
   (load/status.rs `kind_at` through `other::node_path`'s NAME= lookup)
   doesn't see the UFS that newfs just wrote when the target's wedges are
   not dk0 onward; whether by a stale read of the block device or a wrong
   node is not isolated. Records: clementi
   `/bkoscratch/holttest1d/t2h-20261210T2108-7707/alpinebsd-img/logs/`
   (rebuild-load.log, rebuild-format.err, rebuild-status-after-*.txt,
   rebuild-failed-state.txt) and the rerun's `-r2`. It matters beyond the
   test: on a real machine the rescue stick is always a wedge-holding disk.
2. vanilla3+img can run on no host (Open 4): D 30 GiB, `+img` RAM only.
3. Harness (fixed in 00a78552): one `+img` run at a time per world.
4. t2-host's pin says `a build is under way (no done.exit)` for a
   platform with no images dir at all: misleading, harmless (t2's, not
   touched).

User items:
- Finding 1: a holt fix (High fixer on holt/src, adversarial review),
  then `rg l2 run alpinebsd` on a NetBSD grind image again.
- Whether vanilla3+img should be possible (a bigger RAM disk on a host, or
  `+img` on the SSD with the run's key handled), or listed as out.
- Folding L2 into the real world later (§6): only then does `holt.img_wide`
  or a widened panel re-key anything (Open 2's (a)-(c)); until then
  `rg l2` needs no t2 change.

### 15.9 PASS1 (2026-12-10) fixes: remote-access's two races (b18aaaf9)

Image defects, not harness ones; both fixed in the image, nothing a restore
writes changes:
- **NEW 1, netbsd p02 `Connection refused`; also RG1-3 finding 5 (DragonFly,
  bios, 1 vCPU) and finding 4's Haiku p15.** `stick/bsd/remote-access` and
  Haiku's returned when sshd's start did, but sshd leaves the foreground
  before it binds port 22. The next check, a second later, reached it.
  Both now probe 127.0.0.1 with ssh until anything but `Connection refused`
  comes back (30 s BSD, 20 s Haiku), then write the note.
- **NEW 2, haiku p09 `Privilege separation user sshd does not exist`; also
  finding 4's p07, p08 (and PASS1's p03, p08).** openssh's `sshd` user is
  added by package_daemon's first-boot processing, which runs on its own
  after the boot. Every such failure had `0 host keys` at
  `sshd-off-at-boot` (first-boot processing not yet run); every row with 5
  passed. Not uefi's: all are `vga none`, bios too. Haiku's `remote-access`
  now waits for the user (60 s) before it makes keys and starts sshd.

The six VM platforms' images (stick/bsd/* is their base input; Haiku's
stick/haiku/** too) are stale until rebuilt. A farm rerun must confirm:
netbsd p02, haiku p03, p08, p09 (and RG1-3's p07) and dragonfly p09, p14,
p18 `remote-access` PASS on new images.

PASS2 (rebuilt images): p03, p07, p09, p15 PASS; two Haiku rows still FAIL,
both `vga none`, both fixed in the image (stick/haiku/), nothing a restore
writes changes:
- **p08 (uefi, EHCI, 2 vCPUs): no `sshd` user after 60 s**, 0 host keys,
  as in all three p08 runs. Not the failing disk or EHCI: every `vga std`
  row, those with either, had first-boot processing done (5 keys) within
  ~10 s of login; only `vga none` rows lag (p02: user there, no keys after
  70 s, every run). Its progress goes to `/var/log/syslog` only, which no
  record keeps, so where it stalls is unseen; it does not just need longer
  (p08 had no user 160 s into the boot). Fix: openssh's `sshd` user and
  group are in the image (build.sh `sshd_user`, as package_daemon would
  add them: gid from 100, uid from 1000, the recipe's home, shadow `!`);
  package_daemon finds them and keeps them. `sshd-off-at-boot` checks the
  user.
- **p13 (bios, 512 MiB, 4 vCPUs, NVMe): sshd ran but 127.0.0.1:22 refused**
  for 20 s and again at `root-ssh-refused` (its `sshd_up` passed); sshd
  printed nothing before leaving the foreground. The one call that can wait
  between that and its bind is syslog(): Haiku's is a blocking write_port
  to the syslog daemon's port, and sshd's first background log line
  (`setsockopt IPV6_V6ONLY: Operation not supported`, binding `::`) comes
  before it binds 0.0.0.0. Fix: sshd runs with `-E
  /boot/system/var/run/backotter/sshd.log` (no syslog; the boot job deletes
  it); `wait_for_sshd` fails at once if sshd is gone, and a failure's last
  two lines are sshd's own (tr's `Broken pipe` no longer takes one of the
  check's three). The probe was right here (the check's ssh got the same).
- **The keymaker race**: keys and sshd now wait (30 s at most, then go on)
  for package_daemon's first-boot transaction to end: its
  `system/packages/administrative/transaction-N` directory, there from its
  request until the last post-install script (sshd_keymaker.sh among them)
  has run (Volume.cpp, CommitTransactionHandler.cpp). The image has no
  `administrative` directory, so package_daemon makes it and requests the
  processing; one older than the boot job's stamp by over a minute is a
  failed one's leftover. remote-access's budget: 30 + 20 s, under
  boot-test.py's 120.

The Haiku image is stale again. A farm rerun must confirm haiku p08 and p13
`sshd-off-at-boot` (an sshd user), `remote-access` and `root-ssh-refused`
PASS, every other Haiku row still PASSes, and, on a failure, the sshd lines
in its detail.

### 15.10 RG1-5 as built (2026-12-17, the Mac, `main`)

`rg l3 linux` (plan `l3_plan`, run `do_layer`, shared with L5) and
`testvm/rescuegrind/l3.py`, tests `tests/test_l3.py`. Built from the tree
only; no host touched.

- **Platforms.** Linux only: the stick tools ship on the Linux image (2.23);
  `rg l3 P` refuses the other six (D2: when their images carry the tools).
- **Parts** (`--parts`, default all three):
  - `stick`: the tree's `stick-backup-qemu.py` on the grind test image,
    cases Q1-Q50 (its `ALL` and `STACK_CASES`, held to the script's own lists
    by a test; its order puts Q5, Q21-Q26 early, CLAUDE.md:107-108), guests
    `vms/ubuntu26-uefi` and `vms/ubuntu26-luks`. Q18's other image is the
    farm's current Linux test image, copied into the RAM dir (sha256
    checked; `--no-other-img` drops it); Q17 runs only with `--old-img`,
    else SKIP. The reservation's D adds the script's own `--room`, and its
    `--work-max` is that D. Per case PASS, FAIL (its first failed check),
    SKIP or NOT-RUN (the script died: its last lines are the why), read from
    the log's `== results` block.
  - `toram`: `boot-modes.sh` with the six toram modes (`bios-`, `uefi-`,
    `uefi-secureboot-toram` and their `-repo`); replug-checks.sh and
    toram-repo-checks.sh are those modes' own. L1's `modes` part runs them
    too: the loop runs L3's toram only where L1's modes did not run on that
    image.
  - `cross`: one boot (boot-test.py, uefi) with L3's three check lines after
    linux/checks.sh (a harness dir of links, as L6's: nothing of stick/ is
    written). A tree with a 0640 file, a hard link, a symlink, a dangling
    symlink, a fifo, a 0750 dir, a 1234:4321 file, nanosecond mtimes and a
    `user.bko` xattr where setfattr is; rustic-bko backup then restic-bko
    restore, restic-bko backup then rustic-bko restore; judged by a
    `find -printf "%y %m %U %G %s %T@ %l %p"` listing and the xattr: node
    values only (CLAUDE.md:35-36). Hard-link counts are printed, not judged.
- **Records**: out/l3/RUN/linux (results.json with `findings`:
  `case`, `harness`, `cross` (a fork item), `toram`), a line in
  out/l3.jsonl; `l3.py classify RECORDS`.
- **Checks**: 12 unit tests (the stand-ins: cmp-run.sh,
  stick-backup-qemu.py, boot-modes.sh, boot-test.py); `rg l3 --dry-run`
  through the CLI; the cross lines are one line each, have no single quote
  and pass `sh -n`.
- **Waits for Bigfoot**: Q1-Q42 once on a grind image, the failures
  classified (the RG1-5 proof); the cross lines on the real image.

### 15.11 RG1-6 as built (2026-12-17, the Mac, `main`)

`rg l5 linux` (plan `l5_plan`) and `testvm/rescuegrind/l5.py`, tests
`tests/test_l5.py`.

- **Runner (Open 5).** The grind test image booted as the rescuer as
  ht1.sh's `+img` boots it: a 16 GiB qcow2 overlay on a copy of the image,
  img-boot.py over the tree's vm-run, a per-run key, the image's own sshd,
  bko-holt and rustic-bko, `--uefi` when the source is UEFI (`--no-nvram`
  to load then). Its own QEMU arguments: two read-only 9p exports (the
  share: layout, repository password, passphrase; the repository), the
  targets as sparse raw files on `-blockdev` and virtio-blk with serials
  `bkotgtI` (found in the guest by /dev/disk/by-id), a `-qmp` socket.
  Shaped so OG2-7's `og2-loadkill` can share it (not built there yet).
- **Fixture.** A BackShot2 preparation (`bs2-host source`), read only:
  `dumps/src.json`, `backup/repo`, `backup/repo-password`,
  `src-meta.json.zst`, `prep.json` (snapshot path, firmware). Default
  `RG_BS2_ROOT/sources/alpine324/prep` (`--source`, `--fixture`). The
  passphrase: `vms/SOURCE/` as ht1.sh's gpass list finds it.
- **Cases**: wrong-passphrase (three wrong `--key-file`s, then the right
  one; LUKS sources only, else SKIP), repo-truncate, repo-flip (on a copy in
  the RAM dir), too-small (targets half size), stick-pulled (QMP device_del
  of the image's disk, drive_del as a fallback; a fresh boot and a rerun),
  power-cut (QMP quit; a fresh boot, the status, a rerun), archiver-kill
  (load runs detached under a shell whose pid is recorded; the archiver is
  the descendant whose /proc exe is rustic-bko's, never found by name;
  `kill -9`; a rerun in the same boot), failing-target (blkdebug write_aio
  EIO at a drawn sector of target 0; a fresh boot without it, a rerun).
  Times and sectors drawn from `--seed` and the case name.
- **Oracle** (§4.5) as `oracle()`: a failure must be coded (a `failed`
  event's FailureCode, or an exit 4's plan problem codes; `other`, a panic,
  no code: FAIL); the status (`--only status --json`) must not mark the
  restore done; the rerun refuses with a code or exits 0 with the judges
  passing (vm-mount `--ro` of the targets, fsmeta.py record, judge.py fs
  against the fixture's record, as ht1.sh's verify). Exit 0 with a judge
  diff: SILENT-WRONG. Exit 0 with the judges passing on a case whose fault
  should have stopped it: UNFIRED (passes, recorded).
- **The plant** (`--plant any-exit-zero`): the detached load's exit written
  as 0 whatever it was; a damaged-repo case must then be SILENT-WRONG. The
  unit tests prove the oracle on it and run the detached line itself.
- **Room** (*estimates*): D = 2 + 2.5 x the repository + its copy for a
  damaged-repo case + the image; M = 4. The farm proof measures.
- **Platforms**: Linux first; `rg l5 P` refuses the other six (their L5
  needs a fixture of their own and their own target naming).
- **Checks**: 17 unit tests; `rg l5 --dry-run` through the CLI.
- **Waits for Bigfoot**: every case on a grind Linux image from a real
  preparation; then the planted run, repo-flip and repo-truncate
  SILENT-WRONG (the RG1-6 proof); Open 5's *checks* (blkdebug write_aio on
  raw, device_del of the virtio boot disk on q35 and pc, `sudo -n vm-mount`
  as m, the archiver found by /proc).

### 15.12 RG1-7 and RG1-8 as built (2026-12-17, the Mac, `main`)

`testvm/rescuegrind/rescuegrind1.js` (beside rg; not in testvm/ottergrind/,
which other sessions work in) and docs/rescuegrind1.md, the procedure.
Modelled on ottergrind1.js: the claim and usage guards, a Start, Build,
Run, Wait, Classify and Triage cycle (§7.2), the freeze (§5.3) and the
report (§12). Cycle 0 builds every platform and runs the whole matrix of
the layers that are on; later cycles rebuild only the platforms the fixers
named (`platforms`, `build` refresh or full in the fixer's schema; at most
`max_builds`) and run their smoke (L1, L6) and the fixers' named cells.
Branches `main`, `rg1/<YYYYMMDD>` (the second controller's, approved 2026-12-20), `og1/<YYYYMMDD>` (the stopgap from before); L4 refused; effort
max, xhigh and ultra refused. `plan_only` returns the config with no agent.
**RG1-8**: `short: true` is linux and haiku, L1 L2 L6, two cycles, a
cutoff of report_by - 4 h. Checks: `tests/rg1-dryrun.mjs` runs the script
on a fake world (agent() answers by label: nothing runs), and
`tests/test_rescuegrind1_js.py` asserts it for main and a branch, the short
run, plan_only, a refused claim and the refused args; `node --check` of the
script as the runtime wraps it. **Waits for Bigfoot**: a real launch
(`plan_only` first), then the short run, its REPORT.md and the measured
times.

### 15.13 RG1-10 not built (2026-12-17)

L4 needs RT13 (bko-rescue's launchers and test hooks) and RT14 (HoltTest1
`HT_VARIANT=rescue`). Neither is in the repo: rescue-tui.md's status says
"RT13 on are not" built, no driver takes `HT_VARIANT=rescue`, and no
launcher exists. So `layers` refuses `L4` and docs/rescuegrind1.md says so;
RG1-10 starts when the user has RT13 and RT14 built.

