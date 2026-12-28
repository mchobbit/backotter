# Spec: OtterGrind2, a find-and-fix loop that grinds for obscure bugs

Status: **rev 7, approved by the user 2026-12-09** (build order: the S1
loop first, milestone 0, OG2-15a, §17.1, decision 19) over **rev 6,
approved by the user 2026-12-09** (fixer token cost: §5.6, decision 18)
over **rev 5, approved rev 4 + build corrections** (rev 5: fixers
pinned to Opus High, user 2026-12-08). Rev 4 was
APPROVED by the user 2026-12-08: after three adversarial
reviews and the user's decisions of 2026-12-08 (no fork work; the fault
guest is debian13-stack; `og2/<YYYYMMDD>` branches on Bigfoot; the `[bb]`
checks kept; fork items handed off by a prompt the user pastes). The
approval covers the decisions in §13 as recommended and what §12 lists
under "Covered by the approval"; §14's open items are checks made during
the build, none needing the user. Rev 5 (2026-12-08) brings the text in
line with what OG2-2, OG2-3 and OG2-4 built (the SIG text, the overlay's
shims, the plant copies, the held Phase 2 files, ledger and rebalance
rules); no other policy change. No host touched (OtterGrind1 holds the farm);
facts come from the tree and the controller's host facts; *unverified*
ones get a check in OG2-1.

**Build status (2026-12-17, on `main`, unpushed).** Phase 1 (no farm) is
built for every step that needs no farm: OG2-2/3/4 (earlier), OG2-11a
(a12478ee, 00a9f931, 13273432, 8f505d04), OG2-12 (9c972d85, 6eb54695,
e0780f4e, 001bec35), S1's `fuzz` job class (d217ab11), OG2-5 (6a987251,
808cbe68, 1d148d0b, 4771fd6d), OG2-10 (1ac9f4d2, bbc63e41), OG2-7 with
OG2-11b's fault-guest and rescuer kinds (43bbbf5e), OG2-9 (c33872fe),
OG2-6 (e8368642), OG2-8 (c514b61a), and follow-ups (893d4ffd rebalance
wired, a36247b9 freeze VM replays, 1c636545, da5d2763). Each is
unit-tested on fakes (og2 suite: 414 tests then; 4 failures on the Mac:
`/proc`, a timing test, `phase2_preflight_diff`, the `sudo` wrapper
plant), og2-targets' `cargo test --offline` passes, `og2 dispatch --dry`
plans every source, and ottergrind2.js passes its fake-world tests.
Built but never run for real: the fuzz workspace (no nightly compile),
the Go planter `og2-plant` (no Go on the Mac; go.sum from §7.3's fetch),
every guest, loop-image, `sudo -n` and dm path. Not built: Phase 2's held commits.
**OG2-1 done (2026-12-21, Bigfoot as `linux-og`, under its claim).**
Installs on all six grind hosts: llvm-tools on `nightly-2026-10-31`
(already there), Miri on Cinqcent (Chopin had it), cargo-fuzz 0.13.2 and
cargo-mutants 27.1.0. The fetch (2a44a5c4): the fuzz workspace's
Cargo.lock (libfuzzer-sys 0.4.13) vendored into
`/bkoscratch/og2/vendor/fuzz-15651f239053188c` (since 2026-12-22 named
`fuzz-47995c5856743177`, same contents: LOCKSHA in §7.3), og2-plant's go.sum
(golang.org/x/sys v0.30.0), both copied to every grind host; `og2-fuzz
build` of both crates passes offline on Chopin, and og2-plant cross-builds
for all six OSes. Checks: cargo-fuzz passes no `-C panic=abort`
(libfuzzer-sys aborts from its panic hook), so the known-panic hook needs
no `OG2_FORK`; `fuzz_mutator!` is `|data: &mut [u8], size: usize,
max_size: usize, seed: u32|`. `testvm/og2/host-check` (2a74dda4)
`fault-guest cinqcent` green: dm error, linear, flakey, delay (also crypt,
striped); **dm-dust is not in the guest's kernel, so its rows are dropped
(§4.4)**; lvm 2.03.31, mdadm 4.4, python 3.13.5; a `snapshot=off` scratch
disk read back after a QMP quit; QEMU's temp files are unlinked (the
overlay: 56 MB after a boot and one `dump.failing-disk` case); the pinned
object unchanged. `host-check` green on all six: Chopin S1, S2, S6, RM;
Cinqcent and the four small hosts every source. Fixed on the way:
`og2 fork-item` printed its problem lines on stdout (177f3d6d; the
"sudo wrapper plant" failure was this, on any OS); the og2 suite passes
on Linux (456 tests).
**Design finished (2026-12-22).** Every decision in §13 is made; nothing in
the design waits for the user. What §14 still lists is measured by a named
later step, not designed.
**Milestone 0 so far (2026-12-22, Bigfoot, steps of docs/ottergrind2.md
"Farm proofs", 4):** Phase 2 is in. All ten S1 plants and the wrapper plant
`s2-p8-xattr-empty` were found through `og2 prove`, and both plants of a
canary; a 60 min hand grind on cinqcent, copland and clementi (7 jobs, all
collected, 1 new SIG), its replay job and a minimize job ran for real. Built
on the way: fuzz jobs restart after a finding and use up their slot (user,
2026-12-22); GPT-, MBR- and LUKS2-aware mutators; a SIG only the fuzz build
shows is minimized, replayed and closed in that build alone (e578168a;
decision 21 for the gate). Not run yet: the dispatch in both lane states,
smoke 0, OG2-15a, OG2-16.
**Waits for Bigfoot** (`linux-og`, under its farm claim, in the order
docs/ottergrind2.md "Farm proofs that wait for Bigfoot" lists):
Phase 2; OG2-13 (every plant via `og2 prove`, S1's first); OG2-11a's host
jobs and the Linux-only holt lib-test proof; smoke 0; OG2-15a; OG2-16;
milestone 1's and 2's proofs (S2, S4a, S3, S4b, S5, S6, the 100-job
leftover checks); smokes 1 and 2; OG2-15. S5's outside-rules classes are
decided (user, 2026-12-20; decision 20): a wrong sector size and an LV
bigger than its PVs stay findings on exit 0; duplicate UUIDs and odd
labels are accepted and held to the dump (§4.5 item 3). The first S5 run
should file about 2 outside-rules SIGs (`accepted:sector`,
`accepted:lvbig`), down from 10-12: 400 accepted-class draws (155
dupuuid, 245 name) planned by the head's bs2_plan on the Mac 2026-12-20
gave no finding (no canary run, no label changed, no plan-uuid).

## 0. Goal

OtterGrind2 is OtterGrind1's successor: it hammers bko-holt and rescue for
obscure bugs and edge conditions, for days, unattended, and fixes what it
finds. It keeps OtterGrind1's loop (docs/ottergrind1.md): a High fixer per
bug, Test2 as the net each cycle, review of restore-path fixes, freeze and
report, the farm claim, the preflight, workflow or by-hand mode (§8.8). It
runs on either controller: the Mac on `main`, or Bigfoot (`linux-og`) on
`og2/<YYYYMMDD>` (CLAUDE.md:112-114, :128-133; decision 8).

The forks (restic, rustic, rustic_core) are another team's (user,
2026-12-08): no work is aimed into them. The round's restic-bko and
rustic-bko run as black-box tools where bko-holt's round trips and the
harness need them; every fork finding is a fork item for that team (§5.4),
handed off by a prompt the user pastes (§5.5); the loop never fixes one.

It adds six bug sources. `[bb]` marks the black-box fork checks (kept:
decision 16):

| # | Source | Finds |
|---|---|---|
| S1 | Coverage-guided fuzzing of every parser of untrusted bytes in bko-holt and rescue | panics, hangs, OOM, Mem/File divergence |
| S2 | Property-based value grinding of our code; `[bb]` restic-bko/rustic-bko parity on generated trees | round-trip breaks, boundary values; parity breaks as fork items |
| S3 | `[bb]` Hostile trees on real filesystems in guests | metadata the tools lose on BSD, illumos, Linux file systems, as fork items |
| S4 | Fault injection: bko-holt's `dump` over failing disks and stacks, `load` under power cuts, killed archivers, damaged repos and a failing target disk; `[bb]` the tools' backups and restores under kills, ENOSPC, torn files, EIO, flaky disks, power cuts | holt: uncoded or silent failures; tools: fork items |
| S5 | Randomized disk layouts for bko-holt round trips | plans that violate invariants, wrong restored layouts |
| S6 | Sanitizers, Miri and cargo-mutants on holt and rescue | UB, races, weak tests |

Every finding in our code is deduplicated, minimized, turned into a failing
regression test with a runner that executes it each cycle (§5.4), then
fixed. Restore fidelity comes first (CLAUDE.md:24-28). No hardware, no
promote, no image rebuild. Fully non-interactive.

## 1. Non-goals

- Not a new Test2 family (§6, decision 4); not a replacement for D9 or
  rescue's fuzz-style tests (decision 5).
- No work aimed into the forks (decision 3): no fork fuzz targets or
  workspaces, overlays, property targets, sanitizers, Miri, `go test
  -race`, cargo-mutants, regression tests, plants or commits (§12).
- No new dependency in holt or rescue (holt/Cargo.toml:13-15,
  rescue/Cargo.toml:10-12); nothing of og2 in their committed `src/`
  (only regression tests, §5.4).
- No dm table, md array, LVM VG or mount over a failing device on a shared
  host's kernel (§4.4).
- No guest images, bin rounds or rescue images; with no fork commit the
  freeze builds no round (docs/ottergrind1.md:238-240). The fault guest
  runs only under `--snapshot` (decision 10).
- No physical testbeds, no BackShot1; no restore-output change for
  hardening (CLAUDE.md:24-28); no widening of SweepTest2 or BackShot2 but
  the `rescue` layer (in since 2026-12-23) and, after the first run, the
  `og2:replay` layer (CLAUDE.md:147-149; OG2-16). bs2lib only as a
  library, `BS2_NO_LEDGER=1`.

## 2. Facts this spec rests on

| # | Fact | Cite |
|---|---|---|
| 2.1 | holt and rescue have no crate dependencies on purpose (offline builds with cargo alone); rust-version 1.95 (1.85 until 2026-12-28) | holt/Cargo.toml:5-6,13-15; rescue/Cargo.toml:5,10-12 |
| 2.2 | RustAudit1's D9 chose a dependency-free test in holt's `cargo test` over cargo-fuzz "in a separate crate outside holt, on Chopin's nightly (stronger, needs nightly and a dependency, never shipped)" | docs/design/rust-audit.md:404-408 |
| 2.3 | D9: bit flips, 0x00/0xFF stamps, truncation; via MemSource, FileSource, a 2 TiB FileSource; oracle no panic, under 1 s, allocations under 256 MiB, Mem = File. Debug-only overflows listed exactly in `KNOWN`: five `size_bytes = a*b` in probe/{bfs,ext,f2fs,misc,xfs}.rs (H2-03, "changes-output open"). No coverage feedback, no RNG | holt/src/d9.rs:20-56, :92, :253-275 |
| 2.4 | rescue runs xorshift fuzz-style tests, 100,000 cases each, `BKO_RESCUE_FUZZ=N` | rescue/src/testkit.rs:1-5 |
| 2.5 | holt's code digest is sha256 over `holt/**` less `target/`, `tests/`, `*.md`: an edit under `holt/src` or `holt/Cargo.toml` re-keys every holt cell; `holt/tests/` does not | testvm/test2/t2lib/holt.py:7-8; keys.py:577-580 |
| 2.6 | gate:selftest keys `t2lib/*.py`, `tree:testvm/backshot2/**`, `hosts.json`, `fsmeta.py` among others; `cmp-run.sh`, `stic/limits.json` re-key PASS cells | testvm/test2/gate/layers.json:478-500; CLAUDE.md:37-38 |
| 2.7 | Ledger families `gate stic holt guest img bs2`; `validate` refuses others. Hard key groups bin, harness, judge, guest, xguest, rescuer, host | t2lib/__init__.py:38-40; t2lib/ledger.py:246 |
| 2.8 | BackShot2 writes `bs2` rows only for named words, never for hand runs (`BS2_NO_LEDGER=1`: never) | testvm/backshot2/bs2lib/ledger.py:60-62, :126 |
| 2.9 | ~70 parsers of untrusted bytes or text in holt/src (tables, 22 probes, nvlist, LVM text, LZMA, GRUB, EFI, FAT, configs, command output, the dump JSON `load` reads). D9 reaches 24 device units and 8 byte kinds | a survey of holt/src (approximate); holt/src/load/mod.rs:922 |
| 2.10 | `pub(crate)`: abroot, arch, blockdev, boot, bootcode, efi, keyboard, ostree, qubes, steamos, store, sysupdate, transactional, truenas, tz, zfs_be, zfsbootmenu; so is `report::udev_encode`; rescue's `scan_tail` is private | holt/src/lib.rs:10-60; report.rs:127; rescue/src/app/restore.rs:417 |
| 2.11 | Every command-output parser is reachable in-process through `Sys` + `FakeRunner` | holt/src/sys.rs:14, :329, :342 |
| 2.12 | `load` exits 0 OK, 1 FAILED, 2 BAD_ARGS, 3 UNSUPPORTED, 4 PLAN_PROBLEMS, 5 STOPPED; 101 = panic; problems and failures carry codes, an uncoded site is `other` | holt/src/load/mod.rs:84-90; load/codes.rs:7-12 |
| 2.13 | Judges: `fsmeta.py` (record :293, differences :386), `judge.py` (IGNORED :134, EXPECT_IGNORED :179), `rt_nodes` (compare/rt-common.sh); probes vs blkid, dumpe2fs, xfs_db, cryptsetup on plain files, no root: holt/tests/realtools.rs:2-4, Debian 13 only (:155) | as cited |
| 2.14 | `restic check --read-data` passed a repo whose blobs were hashed over corrupted bytes: a repo check is not a fidelity oracle | testvm/go-netbsd-fix.sh:5-11 |
| 2.15 | The forks are another team's (user, 2026-12-08). Fork commits happen only on the main machine, on `backotter` (CLAUDE.md:12-13), never from a second controller (:132-133); OtterGrind1 allowed rustic_core/rustic fixes on the main machine (docs/ottergrind1.md:73-76). bko-holt runs rustic-bko by default as its archiver | holt/src/snaplayout.rs:42; luksfetch.rs:39 |
| 2.16 | ForkAudit1 F2 ran Miri (Chopin) and ASan/LSan/TSan (Cinqcent) once, by hand, on nightly-2026-10-31; "miri (Chopin) and rust-src (Cinqcent) were there from the first run". rust-audit.md:144 said earlier Chopin had no miri. *Today: unverified* | testvm/audit/rust/forkaudit-f2.txt:21-27 |
| 2.17 | Build hosts chopin, cinqcent (big), copland, cage, czerny, clementi (small); clementi and bigfoot `default: false`; choubox `cache` only, `stic_slots 1, holt_jobs 1, bs2_slots 1`, holds the user's projects; bigfoot arm64, never a test host. Small class: `stic_slots 2, holt_jobs 2, bs2_slots 2`; big: `holt_jobs 4, bs2_slots 5`. Clementi: 16 threads, 23 GiB | testvm/hosts.json:33-34, :130, :144, notes; CLAUDE.md:59-61, 72-76 |
| 2.18 | Build hosts have rustup 1.94.1 and 1.85.1 with rustfmt and clippy; every host but chopin defaults to 1.85.1; holt-warm pins 1.94.1. Since 2026-12-28 the pin is 1.95.0, everywhere. Nightly beyond chopin and cinqcent: *unverified*. Bigfoot: rustup with stable only (aarch64). Go: go1.26.10 on all seven x86_64 hosts | testvm/HOSTS.md:585-588; testvm/holt-warm:41; facts versions.rustc, versions.go, machine (2026-12-08); `rustup toolchain list` on Bigfoot, 2026-12-08 |
| 2.19 | Heavy work in `/mnt/bko-ram` under `cmp-run.sh --reserve D M`, as m, `WEAR_TAG=FAMILY:RUN[:CELL]`; wear budget 2 GB/host/run, 50 GB/host/day | CLAUDE.md:62-64; cmp-run.sh:58; test2/README.md:466-467 |
| 2.20 | Root jobs use `sudo -n` and refuse without it; janitor rules are `glob kind keep action dest [hosts] [note]`, first match wins | testvm/test2/gate/fork-root.sh:70; testvm/janitor-rules.tsv:1-12 |
| 2.21 | Fault primitives in use: loop images, `werror=report,rerror=report`, zram targets, QMP quit (bs2-qmp.py); dm-error/dm-flakey only designed | testvm/vm-run:411-423; docs/design/clonezilla-lessons.md:525, :622 |
| 2.22 | OtterGrind1: farm-claim, preflight, t2-detached.py, t2-wait.sh, run-after.sh, merge-controller-state, ottergrind1.js (fixer and review :169-180); standing permissions; cutoff math. On main, ottergrind1.js turns fork fixes on by default (`FORK_FIXES`, :71) and its RULES allow them, a local `vm-store publish` and new guests (:100-103) | testvm/ottergrind/; docs/ottergrind1.md:20-29, :66-103 |
| 2.23 | A second controller pushes only its own `og1/` or `og2/<YYYYMMDD>` branch, cut from `origin/main`, merged from it at each cycle start (clean merges only), pushed after each commit; the main machine merges it back; it makes no fork commit, no `vm-store publish`, adds no guests | CLAUDE.md:14-16, :112-114, :128-133 |
| 2.24 | `cmp-run.sh --reserve` holds its room for CMD's whole run; the line is first come, first served with backfill (a waiter may be passed for `BACKFILL_MAX`, 1800 s, then is held back for); nothing is pre-empted. `CMP_RESERVE_STOP=PATH` only cancels a job still waiting (exit 75); `cmp-logs/TAG/stop` only stops a queue's workers taking more | cmp-run.sh:14-19, :79-80, :225-246, :652-655 |
| 2.25 | Ceilings (`cmp-run.sh --ceiling`, D / M GiB): chopin 29.0/23.2, cinqcent 29.0/23.1, copland, czerny, clementi 9.0/13.1, cage 9.0/12.1, choubox 3.0/7.0. Every host runs kernel 7.2.12+deb13 | ~/backotter-work/test2/facts/*.json (preflight.ram.ceiling, versions.kernel), 2026-12-08 |
| 2.26 | Guest ports: each host's `slot_range` (2700-3499) with `stic_ports` inside it; bs2's 2943-2949 claimed by flock per port (`BS2_PORTS`, `BS2_PORT_DIR` override); guest-slot.sh caps guests per host range | hosts.json; bs2lib/ports.py:1-20; compare/guest-slot.sh:1-26 |
| 2.27 | run-guest-rt.sh runs the fixed `OS/roundtrip.sh` tree, takes no plant script, logs to shared `~/backotter-work/rt/GUEST` | compare/run-guest-rt.sh:1-25, :52 |
| 2.28 | libfuzzer-sys installs a panic hook that aborts the process, and libFuzzer stops at the first crash *(from the crate's source; checked on the vendored version in OG2-4)* | libfuzzer-sys lib.rs `initialize` |
| 2.29 | debian13-stack: UEFI with Secure Boot, two 12 GiB disks, `/boot` on md0 RAID1, LUKS2 (argon2id, 256 MiB) on md1 RAID1 holding LVM (`/` ext4, `/srv` XFS, swap); installs linux-image-amd64, mdadm, cryptsetup, cryptsetup-initramfs, lvm2, xfsprogs, openssh-server, python3; the initramfs asks for the passphrase on the serial console, typed from `console-passphrase` by console-boot.py; `vm-run-options` `--uefi --disk NAME-b.qcow2`; 2 GB | testvm/make-debian-stack.sh:1-6, :31-56, :69, :241-243; testvm/console-boot.py:1-21; compare/compare.py:67 |
| 2.30 | Gate layers: holt (keys `holt/**`, tests included), fork:restic, fork:rustic_core, fork:rustic, fork-root:restic, fork-root:rustic_core and fork-race:restic (both since 2026-12-23), bin:\*, loop:\*, selftest; since 2026-12-23 `rescue` too (bko-rescue's own tests, its `tests/og2_regress.rs` among them), which the user brought forward from OG2-16, and `holt-root` (holt's root-only tests, as root in a throwaway guest). None runs og2 cases, and only fork-race:restic a sanitizer (Go's race detector): after OtterGrind2's first run its `og2:replay` layer joins GateTest2 and SweepTest2 | testvm/test2/gate/layers.json; CLAUDE.md:147-149 |
| 2.31 | vm-run `--snapshot` throws every disk write away at QEMU's exit, `--disk` images included; the writes go to a QEMU temp file in `$TMPDIR` (an explicit `TMPDIR` wins over /mnt/bko-ram and /bkoscratch/tmp); extra QEMU options follow `--`. The temp file is unlinked or `O_TMPFILE` (by QEMU version; *OG2-1 checks*), so `du` of its dir does not see it grow | testvm/vm-run:4, :71-75, :105-106, :259-263 |
| 2.32 | debian13-stack is an established GuestTest2 cell (kind ssh) and a HoltTest2 source (uefi, console-boot.py); HoltTest1's room for it is D 5, M 4 GiB (source plus rescuer) | testvm/test2/guest/spec.json:690-715; testvm/test2/holt/spec.json:94; testvm/holttest1d/ram-sizes.tsv:34 |
| 2.33 | dmsetup comes with lvm2 and cryptsetup on Debian. Whether trixie's linux-image-amd64 ships dm-flakey, dm-dust and dm-delay as modules is *unverified* (Debian builds DM targets as modules: likely); OG2-1 checks it in a booted `--snapshot` run | not in the repo |
| 2.34 | debian13-stack's arrays are made `--assume-clean` on 12 GiB disks (md1 ≈ 10.4 GiB a member), below mdadm's 100 GB threshold for an automatic write-intent bitmap (mdadm(8)): a resync or recovery rewrites a whole member. A bin round has a `SHA256SUMS` checked on each host; vm-store objects lie under `ROOT/objects/`; ht1-bs2.sh can put a restore target on a size-capped zram device (`BS2_DST_ZRAM=1`, `BS2_DST_ZRAM_LIMIT`) and reports it full | make-debian-stack.sh:30-45; stick/build-round.sh:551; vm-run:266-277; ht1-bs2.sh:543-559, :612 |

## 3. Shape

```
controller (the Mac on main, or Bigfoot on og2/<YYYYMMDD>; decision 8)
  ottergrind2.js: t2 words, detached, FIRST (the net, as OtterGrind1)
    |-- og2 dispatch CYCLE --after-net 20m  (lanes §7.1; og2-wt + overlay)
        host: cmp-run.sh --reserve D M  WEAR_TAG=og2:RUN:JOB  nice -n 19
          og2-host JOB.json (wall <= 60 min) -> /mnt/bko-ram/og2-RUN-JOB/,
            /bkoscratch/og2/runs/RUN/JOB/, guests on ports 3600-3619
    |-- og2 collect / dedup (controller); minimize, replay: host jobs
    |-- og2 bundle (§5.6) -> Classify -> Triage (High fixer per bundle;
    |     fork: a fork item) -> sweep replay -> Review (batched, §5.6)
    '-- Freeze (BkoTest2All + og2 replay --all) -> Report
```

New files (dispatcher and host side in Python 3 stdlib, like t2 and bs2):

| Path | What | Keyed by |
|---|---|---|
| `testvm/og2/og2`, `og2-host`, `og2-guest-rt.sh`, `og2-fault-guest`, `og2-loadkill`, `og2lib/*.py`, `og2-plant/` | CLI, dispatcher, host runner, guest runners, findings store, fork-item writer and hand-off prompt (§5.5), shrinkers, oracles; S3's Go planter | nothing (outside every digest) |
| `testvm/og2/targets/` | `og2-targets`: every target's body, oracle and mutator as `fn(&[u8])`, and a `replay` bin; no dependency; stable 1.95.0; path deps `../../../holt`, `../../../rescue` | nothing |
| `testvm/og2/fuzz/` | cargo-fuzz workspace: crates `holt`, `rescue` of 3-line `fuzz_target!` wrappers over og2-targets (`../targets`); Cargo.lock: libfuzzer-sys and its deps only | nothing |
| `testvm/og2/overlay/{holt,rescue}/` | `fuzz_api` shims for private parsers, added to copies only (§4.1) | nothing |
| `testvm/og2/plants/`, `cases/`, `tests/`, `{known,inventory,fault-accept,mutants-skip}.tsv` | planted bugs as patches or tool wrappers (§10); minimized tree, fault and layout cases (BackShot2 style); known SIGs, parser inventory, accepted fault messages, equivalent mutants; og2's unit tests | nothing (tests: decision 4) |
| `holt/tests/og2_regress.rs`, `holt/tests/fixtures/og2/` | regression tests from findings | gate:holt (`holt/**`), not the holt code digest (§2.5) |
| `rescue/tests/og2_regress.rs` | rescue regression tests | gate:rescue (since 2026-12-23), which every file of `rescue/tests/` keys |
| `testvm/ottergrind/ottergrind2.js`, `docs/ottergrind2.md` | workflow and procedure | nothing |

## 4. The six sources

A slot is one core of a grind lane (§7.1); a guest (2 vCPUs) takes 2; a
10 h window holds about 144 (§8.5). In a `[bb]` check og2 fixes only its
own harness; every tool finding is a fork item (§5.4, decision 16).

**Tools by absolute path.** Every job JSON names the tools it may run,
`tools: {restic: ABS, rustic: ABS}`, the round's binaries; harnesses call
them only by those paths, inside `sudo -n sh -c '...'` too (sudo's
`secure_path` replaces PATH), and copy them into guests from those paths.
og2-host checks each one's sha256 against the round's `SHA256SUMS` (§2.34)
before the first call (§10's guard).

### 4.1 S1: coverage-guided fuzzing

**Engine.** cargo-fuzz (libFuzzer) on nightly *(unverified on this
nightly)*. A target's body is a plain function in og2-targets: it
unit-tests on stable and replays fixtures without nightly (§5.4). Fuzz
builds keep debug assertions. json and layout run with `-max_len=1048576`
(libFuzzer otherwise guesses from the seeds); their seeds over 1 MiB are
dropped (libFuzzer would cut them). og2-targets is edition 2024.

**Known panics.** libFuzzer ends at its first crash (§2.28), and D9's
five KNOWN overflows are one bit flip away in common superblocks. Each
target's init stacks a hook over libfuzzer-sys's: a panic matching a
`known.tsv` row (file:line, message) unwinds, is caught by `catch_unwind`
and counted in `JOB/known-hits.tsv` (first input kept); any other panic
aborts. If the hooks cannot stack, or cargo-fuzz builds with
`panic=abort` (nothing to catch; OG2-1 checks it): `OG2_FORK=N`
(og2-fuzz's `-fork=N -ignore_crashes=1`), crashes deduplicated by SIG.
D9 still asserts KNOWN, a changed message or frame is a new SIG, and §10's
KNOWN row proves a hit does not end a job; without
`OG2_FORK` a job that a known panic did end is HARNESS, also when it had
findings before (they are kept): the hook is broken. `probe` runs each input three
times (MemSource, FileSource, FileSource claiming 2 TiB), so a KNOWN site
an input reaches counts 3 hits.

**After a finding** (user, 2026-12-22). A new finding does not end the job:
fuzz.py records it and starts the fuzzer again on the corpus it has grown,
for what is left of the wall (less the end margin; no restart under 30 s),
and keeps one finding per distinct bug: its first input, and a count.

- A panic, and an oracle's finding: the hook writes the site it aborts at
  (`site.tsv`), fuzz.py lists it (`sites.tsv`), and from the next run on the
  hook survives and counts it, as it does a KNOWN one. The same bug is the
  same file, line and column, message (numbers out) and top 3 own frames,
  never the place alone: another message, or another caller of a shared
  helper, still ends a run and is recorded. Only once one place and stack
  has given 3 messages (they quote the input) is it survived whatever it
  says. A survived panic ends its input there.
- What no hook survives (a stack overflow, an OOM, ASan, a timeout, a panic
  on another thread) is one finding per SIG. A repeat only counts: its
  input is dropped and not run again alone. A corpus or seed file that
  crashes while the corpus is read, and the unit a repeat was mutated from,
  leave the job's copies (the host's corpus keeps them).
- A target that crashes at once on every start ends early: 5 runs in a row
  with nothing new that fuzzed for less time than they took to start (5 s at
  least; a run that got a crashing file out counts a quarter; a timeout's
  own seconds are no fuzzing) end the job, `ended_by` `repeat` with the SIG. At most 200
  restarts (`restarts`). No waiting between runs: it would only spend the
  slot.
- A stop, a TERM or the wall ends it in a run or between two. Findings and
  numbers are written after each run.
- `artifacts/fuzz.json`: `fuzz_s` (really fuzzed, after the corpus is read),
  `start_s`, `rerun_s`, `unused_s`, `restarts`, `runs`, and `ended_by`:
  `wall`, `stop`, `proved` (§10), `repeat`, `restarts`, `known`, `unknown`.
  `og2 fuzz-table` shows the hours fuzzed, the restarts and the jobs that
  ended early; dispatch gives the unused share back (§8.5 "Charge").
- Under `-fork` libFuzzer itself goes on past its crashes: one run, no
  restart, as before.

**Private parsers: an overlay, never a commit.** `testvm/og2/overlay/holt/
fuzz_api.rs` wraps the `pub(crate)` parsers (§2.10), `overlay/rescue/`
reaches `scan_tail`; `overlay/apply.sh` copies them into og2's own
copies (og2-wt, the controller's build copy; a plant copy keeps og2-wt's,
§10) and appends the marked lines of `overlay/APPEND`: `#[doc(hidden)] pub
mod fuzz_api; // OG2-OVERLAY` to each lib.rs, and a one-line `og2_*` shim
in each module whose private fns fuzz_api needs (restore's `scan_tail`,
keyboard's `dconf` and `cosmic`, qubes' `parse_all_status`, sys's
`parse_df_pk`, rawlist's `Listing::parse`, rewrite's `Raw`, ...: APPEND). Nothing committed
changes, no holt cell re-keys (§2.5); preflight `--og2` and `og2 dispatch`
refuse when `OG2-OVERLAY` or `OG2-PLANT` is in holt/ or rescue/. An overlay
broken by a fix is HARNESS, fixed in the overlay.

**Inventory.** `testvm/og2/inventory.tsv`: one row per parser of untrusted
bytes or text in holt/src and rescue/src: its target, `d9`, or a `waiver`
(FFI-bound readers in sys.rs, term/ffi.rs; `mdsb::main`). The check lives
in og2-targets (`og2-replay inventory`; `--draft` prints missing rows) and
`og2 self-test` runs it after the unit tests: it greps `fn
(parse|decode|unpack|read_|from_json|scan_|scrub_)` over both, less test
code, and fails on a function the table lacks, a row the grep does not
find, a map that is no target, a waiver without a note.

**Targets, holt** (`testvm/og2/fuzz/holt`; `*` = through the overlay):

| Target | Entry | Seeds |
|---|---|---|
| `json` | `json::parse` | holt/tests/corpus/*/src.json, fixtures |
| `parttable` | `parse_mbr`; `read_table` over MemSource at ss 512 and 4096 | d9 samples |
| `probe` | `probe::probe_all` over MemSource and FileSource, results compared | d9 samples (decoded `.d9`) |
| `nvlist`, `lvmtext` | `probe::zfs::unpack`, `probe::lvm::parse_config` | d9 nvlist/lvmtext kinds |
| `lzma` | `lzma::decode` with lc/lp/pb from the first byte | holt/tests/fixtures/lzma |
| `fatfs` | `Volume::open`, recursive `read_dir`, `read_file` | d9 FAT samples |
| `grubprefix` | `efi_prefix`, `core_prefix`, `plan` | d9 core/efi kinds |
| `efi` | `efi::parse_device_paths`*, `parse_load_option`* | d9 loadopt |
| `geli`, `luks`, `luksfetch` | `probe::geli::decode`/`from_json`, `luksheader`, `luksfetch::entries`/`check_bytes` | d9, fixtures |
| `jsonin` | `stick::parse_marker`, `luksheader::kept`/`check_file`, the snaplayout reader | fixtures stick*, snapshot-layout |
| `secrets` | recovery key and word parsing (recovery.rs, bko-recovery-words); `redact::scrub_passwords`/`scrub_recovery_keys`: a secret planted in random text never survives | fixtures/recovery |
| `squashfs`, `grubenv`, `softraid`, `atimes` | `tinyhat::parse_squashfs_super`, `snapcore::parse_grubenv`, `other::softraid::kdf_hint`, `load::atimesback::parse_record` | none (empty start) |
| `text` | one target dispatching on the first byte: `mounts::parse_*`, `osrel::parse`, `other::{bsdlabel,dfly,geli,freebsd,labelled,softraid,illumos,haiku}` parsers, `blockdev::parse_udev`*, `rolog`, `xfslog`, report's zfs/btrfs parsers, `load::target::parse_zpool_status`, `efidedupe::parse_verbose`, `load::fatset::parse_*`, boot.rs parsers*, boot/packages.rs* (dpkg, apk, xbps, debconf), slackware*, abroot*, ostree*, transactional*, sysupdate*, steamos*, store*, qubes*, tinyhat, snapcore, zfs_be*, zfsbootmenu*, truenas*, tz*, arch*, keyboard* | real command output and config files from corpus dumps |
| `layout` | `load::run` on a `Sys` over a fake tree with `FakeRunner` (load/mod.rs:894-897), plan and `--json` plan | the 108 corpus src.json, and two of them given a hidden mount (`covered_by`) |

`layout` drives a JSON mutator over a corpus dump (boundary numbers, keys
dropped or doubled, partitions swapped, types changed, deeper nesting).
Oracle: exit 101 is a finding; exit 3 or 4 carries a code (an uncoded
`other`, codes.rs:7-12, is a low-priority `weak-refusal`); an exit-0 plan
keeps the five golden-plan invariants and the quoting invariant
(golden_plans.rs:1-48, tests/common/invariants.rs, included by `#[path]`).

Two more have a mutator (`fuzz_mutator!`; `devmut.rs`), which takes a
share of the inputs and leaves the rest to libFuzzer's own. `parttable`'s
edits one field at a time of the GPT headers (primary, backup, both alike;
sector sizes 512 and 4096), entries, MBR and EBRs, and the disk's size: to
values at and next to what the parser checks the field against, its old
value, the disk's LBAs and its width's ends, then makes the header's and
the entries' CRCs right (1 in 16 left wrong). `luks`'s edits a LUKS2
header's JSON as `layout`'s does. `probe`, `fatfs` and `nvlist` have none:
edge values in their aligned words reached no more than libFuzzer's own
edits in the same time (2026-12-22).

**Targets, rescue** (`testvm/og2/fuzz/rescue`; its ≈17 entries grouped
into 5 targets that dispatch on the first byte, like `text`: `plan_stick`,
`repo_restore`* (the overlay's), `time`, `keys_term`, `text_secrets`):
`app::plan::read_plan`,
`read_status`, `app::stick::read`, `app::repo::config_id`/`snapshots`,
`app::restore::scan_tail`* /`read_lock`, `app::time::parse_rfc3339`/
`Rule::parse`, keyboard JSON, `bip39`, `Secret::from_bytes`,
`plain::read_line` over a byte script, `term::keys::Decoder::feed`,
`term::out::Lines::parse`, `term::profile::parse_colour`, `text::Clean::
text` (oracle adds: no ESC, no control byte but `\n`, text.rs:1-8).

**Not fuzzed:** the forks (decision 3; ForkAudit1 F2 swept their decoders
once, forkaudit-f2.txt:186-235). **Where and budget.** Nightly hosts in
their lanes (§7.1), `nice -n 19`, 60-min jobs resuming from the merged
corpus, `--reserve 0.5 2.5`; `cargo fuzz cmin` adds new inputs to the
master on Chopin (§5.1). 52 slot-hours a cycle: holt 42 (20 targets),
rescue 10 (5 targets); at least 2 per target, more where libFuzzer's
`cov:` still rises.

### 4.2 S2: property-based value grinding

Rust properties run as fuzz targets (the input seeds a generator; coverage
and minimizer for free); those that need real file systems run from
`og2-host` in Python.

| Property | Oracle | Where |
|---|---|---|
| P1 `json` round trip | `parse(print(v)) == v`; `print(parse(s))` is a fixed point | fuzz target |
| P2 `bytes` | `unbase64(base64(b)) == b`; utf16le; crc32 and sha256 against Python's zlib and hashlib on the same bytes | fuzz target + host check |
| P3 shell quoting | `sh -c "printf %s QUOTED"` prints the original, for dash and bash, for every byte but NUL (load/mod.rs:1054 `shell_quote`) | host, in-process plus `sh` |
| P4 names | `udev_decode(udev_encode(s)) == s` (report.rs:99,127; `udev_encode` via the overlay); `safe_name` never passes `/`, `..`, NUL | fuzz target |
| P5 time | `tz::parse_utc` and `Rule::parse` (overlay) against glibc: Python sets `TZ=RULE` and calls `time.tzset()` (zoneinfo cannot read a bare POSIX TZ string), for random instants | fuzz target writes cases, host compares |
| P6 tables | `writetable` then `parttable::read_table` gives back the geometry; the same image read by `sfdisk --json` and `sgdisk -p` agrees | host, sparse files in RAM, as m |
| P7 mkfs grinder | random mkfs options (ext2/3/4, xfs, btrfs, vfat, exfat, f2fs, swap, LUKS1/2 headers) on sparse files, as m, no loop device, no root (as realtools.rs:2-4); our `probe_all` UUID, label, block size, features equal `blkid -p`, `dumpe2fs -h`, `xfs_db`, `btrfs inspect-internal dump-super`, `cryptsetup luksDump`. md and LVM (random `mdadm --create` and `vgcreate`/`lvcreate` options) run on the fault guest's scratch disks (§4.4; a resync fills its members, inside the scratch cap), compared with `mdadm --examine` and `pvs`/`vgs`: on a host, udev would assemble and activate them | host, `/mnt/bko-ram`; md/LVM in the fault guest |
| P8 `[bb]` tree parity | a seeded tree generator (below), backed up and restored in 4 directions (restic-bko→restic-bko, rustic-bko→rustic-bko, both crosses); `fsmeta.py compare` source vs restore is empty; `rt_nodes` of the two tools' snapshots agree | host, as root, source and target on loop images of the same fs in `/mnt/bko-ram` (fs_roundtrip.py's mkfs table, ext4's block size said, 4 KiB: mke2fs gives images this small 1 KiB); loops found by backing file (`losetup -j`) |
| P9 `[bb]` boundary values | P8 with the generator pinned to boundaries: sizes 0, 1, chunker and pack edges ±1, holes at 4 KiB and 1 MiB edges, mtimes 0, −1 s, −1 ns, 2^31−1, 2^31, 2^32, each fs's max, nsec 999,999,999; uids 0, 65534, 2^31−1, 2^32−2, unnamed; xattr names of 1 and 255 bytes, values of 0 and 64 KiB (ext4 and btrfs: the most they hold, 4,040 and 16,222 bytes) | host |

**The tree generator** (`og2lib/trees.py`) generalizes BackShot2's content
drift (bs2lib/content.py, ~165 inodes): `content.plant()` plus a per-entry
draw of every P9 value the fs can hold (`FS_CAN`); a tree is `{seed,
generator, fs, entries[]}`, replayed from `entries` (backshot2.md:105-128).
What an fs's limits take from a tree (values cut to fit ext4's xattr block,
entries past a documented limit refused) is counted in parity.json's
`limits`; any other planting failure is HARNESS.
Parity is a courtesy (CLAUDE.md:33-34): node-value and fsmeta differences
are findings, byte-level or dedup ones are not. Every P8/P9 finding is a
fork item; one in og2's generator, runner or oracle is og2's, fixed.

**Budget.** 18 slot-hours: P1-P6 6, P7 6 (md/LVM 2 of it in the fault
guest), P8/P9 6.

### 4.3 S3 `[bb]`: hostile trees on real filesystems in guests

**Runner.** `testvm/og2/og2-guest-rt.sh GUEST PORT JOBDIR`, on vm-lib.sh:
per direction a fresh `--ram` copy; plant, back up, restore, compare
`rt_nodes` field by field, and source against restore with `fsmeta.py`
where the guest has Python 3 *(unverified per guest)*, else the OS's own
listings (`ls -lo`, `getfacl`, `ls -V`, `lsextattr`) as SticTest's
`check.sh`. Not run-guest-rt.sh: fixed tree, shared logs (§2.27). **Ports**
3600-3619 on every host, outside every `slot_range` and bs2's, claimed by
bs2lib's `ports.claim` with `BS2_PORTS=3600-3619
BS2_PORT_DIR=/mnt/bko-ram/.og2-ports` (§2.26), the host-wide guest count by
guest-slot.sh. **Planter** `og2-plant`: Go, stdlib plus `golang.org/x/sys`
from og2's own fetch (§7.3), cross-built per OS with CGO off; sets
nanosecond and negative times, xattrs or extattrs, flags and ACLs; a value
an OS cannot take is recorded `not-covered`.

Guests: freebsd15(-ufs), netbsd11, openbsd8, dragonfly6 (UFS, HAMMER2),
omnios60, alpinebsd, Linux on bcachefs, f2fs, jfs, nilfs2, ZFS; not haiku6\*
(decision 11), no encrypted guest; the round's bins. SticTest2 keeps its
fixed per-OS checks. **Budget:** 10 slot-hours (5 guest-hours), rotated,
mostly in net-idle hours; pick-host places each (`--guest G`).

### 4.4 S4: fault injection

**The fault guest** is debian13-stack (decision 10; §2.29-2.33), always
booted `vm-run --snapshot` with its `vm-run-options` and `TMPDIR` in the
job's RAM dir (vm-run:259-263): its image never changes. `console-boot.py`
types its LUKS passphrase (§11). Faults go onto throwaway scratch disks,
sparse raw files in the job dir given after `--` as `-drive
file=JOB/scratchN.raw,format=raw,if=virtio,snapshot=off,werror=report,
rerror=report`, so they outlive a QMP `quit` *(checked in OG2-1)*. Every
dm table, failing mount and shutdown is the guest kernel's; a guest past
its wall + 5 min or deaf to ssh gets QMP `quit` (HARNESS, serial log kept).
A dm target missing in OG2-1 drops its rows (no vm-update, §12).

**The snapshot's writes are RAM**: the QEMU temp file in the job's
/mnt/bko-ram dir (§2.31), a tmpfs shared with t2's jobs; a resync of the
guest's own md1 would write ≈10 GiB there (§2.34). So:

| Rule | Detail |
|---|---|
| own arrays: fail only | `mdadm --fail` (degraded); never `--re-add`, `--add`, a resync or a recovery |
| resyncs on scratch only | resync and recovery cases on md arrays over scratch disks, inside the scratch cap (a `mdadm --create` without `--assume-clean` fills its members too) |
| room | scratch ≤ 3.5 GiB plus an overlay allowance of 1.5 GiB (boot, journald, the copied binaries, a case's writes; *measured in OG2-1*, raised if more): `--reserve 5 3`, 2 slots (ram-sizes.tsv:34 holds D 5, M 4 for the guest and a rescuer) |
| watch | `og2-fault-guest` samples every 10 s the job's `du` plus the allocated size of QEMU's open temp files (`stat -L -c %b` on `/proc/QEMUPID/fd/*`) and `df` of /mnt/bko-ram; past D, or under 1 GiB free: QMP `quit`, HARNESS (no routing around ceilings, CLAUDE.md:59-64) |

**Image and binaries.** At the run's start og2 pins the vm-store object
debian13-stack's cache image resolves to (§2.34) and records it on every
fault case; another object mid-run stops the fault jobs (HARNESS, a user
item). After boot, og2-fault-guest copies by scp from the job dir the
case's bko-holt, the tools (by their job JSON paths) and fsmeta.py into
`/root/og2/` (the snapshot), checks their sha256 there and records the
paths in the case JSON.

**Faults** (`og2lib/faults.py`, built in OG2-7 for the guest's dm tables,
in OG2-8 for the host faults; root by `sudo -n`; dm devices named
`og2-RUN-JOB-*` in the guest; host loop devices found by backing file and
detached by an exit trap; a job touches only devices it created). Hosts
keep only kills, ENOSPC on a size-capped loop image and torn repo files.

**S4a: bko-holt under faults** (the loop fixes these). bko-holt is built
from a no-overlay copy of the cycle head (`git archive` into
`/bkoscratch/og2/warm/plain-HEAD7/`), its sha256 recorded on each case;
the tools are the round's.

| Case | How | Where | Oracle |
|---|---|---|---|
| dump over a failing disk | scratch disks laid out from a seed (GPT; ext4, XFS, FAT; LUKS2 by key file; LVM; md RAID1 over two scratch disks), then a dm `error` segment over a random range, dm-flakey down intervals, dm-dust bad blocks or dm-delay; `bko-holt dump` of them | fault guest | no exit 101, no hang past 120 s; exit 0: the dump equals the disk's fault-free dump, or names the read failure *(how: checked in OG2-7)*; else a coded failure |
| dump of a damaged stack | in the snapshot: an md member failed (`mdadm --fail`, never re-added), the array degraded; on scratch disks: an array resyncing or recovering, a PV missing from a VG, a torn LUKS header copy | fault guest | as above, and the dump's arrays and VGs agree with `mdadm --detail`/`--examine` and `vgs`/`pvs` |
| load power cut | `og2-loadkill`: the rescuer VM of ht1-bs2.sh (`BS2_NO_LEDGER=1`), bs2-qmp.py `quit` at a random time after a chosen stage starts; a fresh rescuer boot on the same disks reruns it | rescuer VM | the rerun refuses with a code (`plan_changed`, `not_blank`, a `FailureCode`) or finishes, and `judge.py` and `fsmeta.py` pass |
| archiver killed | the same rescuer; `load --commit`'s archiver child, found by `/proc/LOADPID/task/*/children` (never by name), killed at a random time | rescuer VM | load exits 1 with a FailureCode, its status does not mark the restore done; the rerun finishes, the judges pass |
| damaged repo | the case's repository copied (`BS2_REPO_BIND=0`), one pack truncated or one byte flipped before load | rescuer VM | load exits non-zero with a code naming the archiver's failure; exit 0 with a judge diff is `silent-wrong` |
| load onto a failing target | the target disk fails under load inside QEMU: `-drive driver=blkdebug,config=JOB/blkdebug.conf,image.filename=TARGET` with `[inject-error] event=write_aio errno=5` (or 28) at sectors the case draws, so it hits partitioning, mkfs, the archiver's writes or the boot-loader install; where ht1-bs2.sh cannot take that drive line (*OG2-7 checks*), its zram target capped to fill mid-restore (§2.34; a zram device as BackShot2 uses it, nothing mounted on the host; og2 judges load's exit and status, not ht1-bs2.sh's "full" verdict) | rescuer VM | load exits 1 with a FailureCode naming the write failure, its status does not mark the stage done; exit 0 with a judge diff is `silent-wrong`; exit 0 is fine only if the fault never fired (recorded) |

Rescuer cases: Alpine sources (as tier 1), ≈10 min a case *(estimate from
two boots and the judges; OG2-7 measures)*, so S4a's 5 guest-hours run
≈30 a cycle, spread over the four rescuer kinds (decision 12). Who owns a
finding: the archiver exits 0 and the judges differ, or the archiver fails
on a sound repo: a fork item; the archiver fails and load exits 0, or
load's failure is uncoded: a holt finding, fixed by the loop.

**S4b `[bb]`: the tools under faults.** After any fault the repository is
consistent and a restore succeeds byte-identical or fails coded; never
silently wrong. Checks:

1. `restic check --read-data` and `rustic check --read-data` pass on each
   repo, each tool also on the other's (as stictest1/ubuntu24-uefi/
   inner.sh:206-207, there without `--read-data`). `fault-accept.tsv` holds
   only exact upstream messages for an interrupted run, with doc links.
2. Every snapshot restores with `fsmeta compare` empty against the source
   recorded before the fault (a check alone passes wrong bytes, §2.14).
3. A restore that exits 0 and differs is `silent-wrong`.
4. A non-zero exit names its cause (ENOSPC, EIO, killed, lock); restic's
   codes *(unverified: 0, 1, 2, 3, 10, 11, 12, 130)*, rustic-bko's by class.
5. With the fault gone, a restore over the leftovers is byte-identical.
6. **Source faults.** Before arming: `fsmeta record`, a fault list (files
   whose extents, by FIEMAP, meet the ranges about to fail), caches
   dropped. A backup exiting 0 with a listed file in its set is
   `silent-wrong` (restic must exit 3, rustic-bko non-zero, *OG2-8*); files
   off the list restore as recorded; a listed file is absent or named in
   the error output.

| Fault | How | Where | Against | Expected |
|---|---|---|---|---|
| kill | `SIGKILL` at a uniform random time in a calibrated wall, to the tool's own pid: `sudo -n sh -c 'echo $$ >JOB/tool.pid; exec ABS ...'`, ABS from the job JSON (never sudo's pid, never pgrep) | host | backup, restore, forget+prune, check | rules 1-5 |
| ENOSPC | repo or restore target on a size-capped loop image of the source's own fs (ext4, xfs, btrfs); never tmpfs, which drops flags, project ids and some xattr namespaces | host | backup, prune, restore | coded non-zero exit; rules 1, 2 for finished snapshots |
| torn | copy the repo at the kill instant, then truncate the newest pack, index or snapshot file at a random offset, or delete it | host | the next backup, check, restore | a torn file the tool was writing: check passes or fault-accept lines only; a referenced file damaged: check fails loudly, affected restores fail coded |
| EIO | a dm linear table with an `error` segment over a random range of a scratch disk | fault guest | source during backup (rule 6); repo during restore; target during restore | coded non-zero exit; never exit 0 and differ |
| flaky errors | dm-flakey `error_writes`, random up/down intervals | fault guest | repo during backup and prune | coded failure; rule 1 afterwards |
| flaky drops | dm-flakey `drop_writes`: the disk acks writes it drops, so no tool can keep the repo whole | fault guest | repo during backup | detection only: `check --read-data` fails, or every snapshot it passes restores byte-identical; never exit 0 and differ |
| power cut | backup or prune onto a scratch repo disk; QMP `quit` at a random time; a fresh `--snapshot` boot with the same scratch disks runs the checks | fault guest | backup, prune, forget | rules 1-5 |

Every S4b finding is a fork item. Honest scope: a kill keeps every write;
torn files only imitate a cut; the power cut loses the page cache, not a
disk's reordered flushed writes (dm-log-writes replay: a later run). Fixes
that change what a failed restore leaves are user items (§9).

**Budget:** 26 slot-hours: S4a 16 (fault-guest dumps 6, rescuer cases 10
= 5 guest-hours, ≈30 cases), S4b 10 (host 4, fault guest 6).

### 4.5 S5: randomized disk layouts

BackShot2 draws seeded edits of a source dump within three rules (data fits,
the source's tools could make it, nothing restored needs editing) and runs
them at tier 0 (plan only) and tiers 1-2 (VM restores). OG2 uses it as is:

1. **Tier 0 over bs2's built sources** (bs2lib/sources.py `built()`); those
   with no family (BSD, illumos, Haiku, Redox, ZFS, md, multi-disk, LUKS1;
   sources.py:12-23) stay out (a family widens BackShot2). Dry runs chroot
   into a copy of the source's root (tier0.py:158-231); ~3,000 cases per
   host-hour (backshot2.md:198, an estimate). Oracle: tier 0's verdicts
   (tier0.py:12-22), the invariants.
2. **Every other corpus dump** plan-only through `holt/tests/bs2_plan.rs`
   jobs: a coded exit 3 or 4, or an exit-0 plan with the invariants.
3. **Outside the rules**: one rule broken on purpose (data does not fit, a
   sector size the tools cannot make, names with `"`, `'`, `$(`, a
   backquote, newline or 0xFF, a duplicate UUID, an LV larger than its
   VG). A panic (101) is a crash, a refusal passes. Exit 0 by class
   (user, 2026-12-20; decision 20):
   - data over its target, a wrong sector size, an LV larger than its
     PVs/VG: a finding (`accepted:OP[:VARIANT]`; a `nofit` one confirmed
     by the plan's own mkfs size).
   - a duplicate UUID: accepted. The case is a valid case's restore-fidelity
     check: the invariants, og2's plan-text checks, and both filesystems'
     mke2fs/mkfs.xfs giving the dump's (duplicated) UUID (`plan-uuid`). Only
     a plan that differs from the dump is a finding.
   - an odd label (a filesystem label on ext, xfs, btrfs or vfat, or a GPT
     name): accepted only if the label is restored byte for byte and no
     label text is ever run as a command. The quote, `$(`, backquote and
     newline variants carry a canary command (`og2c`: `";og2c;"`,
     `';og2c;'`, `$(og2c)`, `` `og2c` ``, a newline before and after it).
     The plan's text is run as sh reads it, with nothing real run
     (og2lib/plansh.py: each command eval'd in a restricted bash >= 4,
     PATH only a recorder and the canary, `sh -c` scripts run the same way
     in the next round): the canary's marker file is `label-exec:VARIANT`;
     the device's label commands present but none giving the value byte for
     byte (a raw 0xFF is U+DCFF both sides) is `label-changed:VARIANT`; then
     the valid case's checks. No bash 4 on the machine: HARNESS. A device
     no command of the plan names is unseen, no finding: so far the BSD
     and illumos targets (gpart, newfs) and md arrays, about a fifth of
     the name draws (2026-12-20); the lone-surrogate `xff-raw` dump is
     refused before the plan (bko-holt's JSON reader).
4. **Tier 1 on the Alpine sources** (~20 cases per guest-hour).

Cases are BackShot2 cases (`"generator": "og2-N"`) in `testvm/og2/cases/`,
replayed and shrunk with bs2lib (backshot2.md:222-235), `BS2_NO_LEDGER=1`.
These runs use bs2lib under og2's name; the user's approval of this spec
and each launch covers them (§12, decision 13). **Budget:** 14
slot-hours: tier 0 and plan-only 6 (≈4,500 tier-0 cases), tier 1 8 (4
guest-hours, ≈80 cases).

### 4.6 S6: sanitizers, Miri, mutation testing

| Tool | Runs on | Host | Finding |
|---|---|---|---|
| ASan (+LSan) | every fuzz target (cargo-fuzz's default; part of S1's jobs) | nightly hosts | any report |
| TSan | holt's tests of its pipe-reader threads (load/exec.rs, luksfetch.rs, sys.rs) with `-Zsanitizer=thread -Zbuild-std` | chopin, cinqcent | any report |
| Miri | holt's recovery.rs tests (its `write_volatile` wipe, recovery.rs:65, is holt's one `unsafe` that is not a syscall: atimesback.rs:277, unflag.rs:270, settle.rs:70, zfsmount.rs:134 are FFI Miri cannot run) and the pure parser modules' tests (json, lzma, parttable, fatfs, bytes); not rescue (decision 7) | chopin, cinqcent (decision 2) | any UB |
| cargo-mutants | slices below | build hosts, `cargo +1.95.0` | a missed mutant = `weak-test` |

**Mutation slices.** A slice is one file with its module's test filter
(*syntax checked in OG2-10*), `--timeout-multiplier 2`, `--jobs 2`,
`--shard k/n` sized to one 60-min job (2 slot-hours; 4 shards a cycle).
holt: the 28 restriction-lint parser files, `luksfetch.rs`,
`load/{sizes,readback,fit}.rs` (5,492 lines); rescue: `app/time.rs`,
`text.rs`, `term/keys.rs`. A slot-hour takes 40-60 mutants *(estimate)*,
320-480 a cycle; OG2-10 counts them (`cargo mutants --list`). A slice
reruns only when its files change. `--reserve 3 3`.

**Weak tests.** The fixer writes a test that kills the mutant, never a code
change; `og2 check-weak COMMIT` allows only `tests/` files, `#[cfg(test)]`
lines and `mutants-skip.tsv`. An equivalent mutant goes to
`mutants-skip.tsv` with a one-line proof; a new line there gets a
lines-review (§8.3; Opus High, user, 2026-12-22). Weak-test commits are
batched, one a cycle (§2.5).

**Budget:** 10 slot-hours: mutants 8, Miri and TSan 2 (run when their
files changed; else the 2 go to mutants).

## 5. Findings: store, dedup, minimization, regression tests

### 5.1 Where things live

| Thing | Where | Kept |
|---|---|---|
| Live fuzz corpus | host `/mnt/bko-ram/og2-RUN-JOB/corpus` | the job's life |
| Merged corpus per target | master on Chopin `/bkoscratch/og2/corpus/TARGET/` (cmin'd, cap 200 MiB a target, ≈5 GiB in all); a host's copy in the same path, refreshed from Chopin before its job when older and merged back after it, streamed through the controller (`ssh chopin tar c \| ssh HOST tar x`), nothing stored there; the controller keeps only per-target indexes (count, sha256 list, last `cov:`). Not on the controller: Bigfoot may be it and must hold no farm cache (CLAUDE.md:72-76); not in the repo: too big | always (infra) |
| Raw findings of a job | host `/bkoscratch/og2/runs/RUN/JOB/` (crash files, case files, logs, fsmeta records, serial logs) | 7 days; 14 if a finding |
| Findings index; plant proofs | controller `~/backotter-work/og2/findings.jsonl` (append-only) and `findings/SIG/` (minimized input, replay command, first log excerpt); `prove/`, `proofs.jsonl` (§10) | always |
| Fork items | controller `~/backotter-work/og2/fork-items/SIG/` (small: minimized inputs, evidence excerpts), copied to `NOTES_DIR/out/fork-items/` with `PROMPT.md` (§5.4, §5.5) | always |
| Regression inputs | in the repo: `holt/tests/fixtures/og2/TARGET/SIG.bin`, `testvm/og2/cases/SIG.case` | committed |
| Notes | `~/backotter-work/og2-LABEL/{NOTES.md,out/,REPORT.md}` | as OtterGrind1 |

janitor rows (OG2-2, Phase 2), above the general rules:

```
/bkoscratch/og2/corpus	infra	-	keep	-	*	og2's merged fuzz corpora
/bkoscratch/og2/runs/*/*	record	days=7,fails	archive-then-delete	results	*	an og2 job's kept dir
/bkoscratch/og2/host-check/*	record	days=14	archive-then-delete	results	*	one host-check fault-guest run's result and log
/bkoscratch/og2/plant-*	cache	hours=12	delete	-	*	og2 prove's throwaway copies
/bkoscratch/og2/warm/*	cache	days=14	delete	-	*	og2's warm cargo dirs, S4a's plain copies
/bkoscratch/og2/vendor/*	cache	days=30	delete	-	*	og2's vendored crates, one dir per lockfile
/bkoscratch/og2/cache/*	cache	days=30	delete	-	*	og2-plant's GOMODCACHE and builds
{HOME}/backotter-work/og2-wt	infra	-	keep	-	*	OG2_WT, the cycle's frozen copy
{HOME}/backotter-work/og2-local/*	cache	days=2	delete	-	*	OG2_LOCAL: og2's overlaid copies and cargo dirs of by-hand builds
```

`plant-*` is kind `cache`: the janitor refuses `delete` on any other kind.
`host-check/*` (added after Phase 2): one `fault-guest-STAMP/` dir per
`host-check fault-guest` run, kept 14 days (host-check trusts
fault-guest.json, which names its log, for 7, preflight the HOST.json that
follows for 7 more), then archived. `og2-local/*` (added after the first farm
proofs): the copies and cargo dirs of builds by hand and of the `OG2_CARGO=1`
tests, one unit each.
`fails` is BackShot2's today (janitor-rules.tsv:7-9, :65); og2's (an og2
job dir's `verdict.json`: FAIL kept 14 days) is held as
`testvm/og2/phase2/janitor-fails.diff`, applied with these rows in Phase 2
(§18; `testvm/og2/phase2/README.md`).

### 5.2 Signatures and dedup

A finding's signature `SIG` is the first 16 hex of the sha256 of a
canonical text: the kind (`crash`, `oracle`, `fault`, `guest`, `layout`,
`weak-test`, `ub`), then its inputs below in that order, one a line (UTF-8,
`\n` between, none at the end; a missing input an empty line; a list one
line an item: frames top first, layout's ops sorted); a fork SIG adds
`fork`, the tool and its version. Crash: `crash\nCLASS\nMSG\nF1\nF2\nF3`;
oracle: `oracle\nID\nPATH\nCLASS\nMODULE`. MSG: `0x` numbers and digit
runs not inside a word become `N` (`u64`, `sha256`, `x86_64` stay), blanks
collapsed, at most 300 bytes. PATH: every digit run `N`. A frame is
`FILE::FN`, FILE from the repo root (`holt/src/...`; a crate-relative
`src/...` gets its crate's dir, so S1's and S5's runs of one panic agree),
FN the function's last name (no generics, hash or closure); with no stack,
the panic's file (`FILE::?`). A frame is ours when its function names our
crate or, since a nightly fuzz build's names have none (`read_gpt`,
`{closure#0}`; seen 2026-12-22, when every fuzz SIG was `FILE::?`), when
its FILE is in holt/src or rescue/src. fuzz.py names ASan a symbolizer
(`ASAN_SYMBOLIZER_PATH`: the hosts have only `llvm-symbolizer-22`), or
all stack overflows would be one SIG. One definition: og2lib/sig.py computes every
kind, og2-targets' sig.rs the crash and oracle kinds it parses from fuzz
logs; `testvm/og2/sig-golden.tsv`'s vectors (normalizing, frames, logs,
SIGs) are checked by both sides' tests, and a SIG og2-replay prints must
equal og2lib's.

| Kind | Signature inputs |
|---|---|
| crash (panic, abort, ASan, OOM, timeout) | class (panic/abort/stack-overflow/oom/timeout/leak/asan-KIND), the panic message with numbers and addresses replaced by `N`, the top 3 frames inside our crates (`file::fn`, no line numbers). Not the source or target: S1 and S5 hitting one panic share a SIG; the sources are recorded on it |
| oracle (round trip, differential, invariant) | property or oracle id, the first differing field's path pattern (indices replaced), the value class (empty, max, negative, non-UTF-8, ...), the module the oracle names |
| fault | fault kind, program (bko-holt `dump`/`load`, or a tool), operation, outcome class (`silent-wrong`, `repo-broken`, `uncoded-failure`, `rerestore-differs`), the error class or code, the first differing entry's kind and fsmeta kind |
| guest/tree | OS, fs, tool direction, fsmeta kind, entry kind (file, dir, link, fifo, dev), attribute name or namespace (`user.*`, `system.posix_acl_access`, an NFSv4 flag), value class |
| layout | tier, failing check id, edit ops in the shrunk case (sorted) |
| weak-test | file, function, mutation operator |
| UB/race | tool, report kind, top 3 own frames |

A fork SIG, once written up, is
`fork-reported` in `known.tsv` (counted, replayed, not re-filed). A known
SIG is counted, not reported; an open SIG seen again adds a count and an
example. A fixed SIG seen again replays its minimized case on the head:
fails, `regressed` (S1); passes, a new SIG (`SIG.2`).

### 5.3 Minimization

A host job class. Collect only indexes; a fuzz finding is minimized in a
window of its own right after the grind's dedup and before `og2 bundle`
(`og2 minimize`, runs `RUNm1`, `RUNm2`: one SIG a job, on the grind's og2-wt
and warm builds; it ends with its last job), so a fixer never starts from an
unminimized input for want of time, in a one-cycle smoke either (smoke 0,
2026-12-22: none of its 5 finds had a minimized input, a mark or a replay).

| Finding | Minimizer | Cap |
|---|---|---|
| Rust fuzz crash | `cargo fuzz tmin` | 20 min |
| Property and host tree cases | bs2lib/shrink.py's shape: drop halves, then singles, while the same SIG fails; then numbers halfway back to a plain default | 30 min |
| Host fault cases | drop faults; move the kill time or bad range halfway toward "no fault" while the outcome class holds | 1 h |
| Guest tree, fault-guest, rescuer and tier-1 cases | as above, one VM per candidate, in 60-min jobs that resume from the last smaller case | 2 guest-hours |
| Layout cases | `bs2 shrink`'s logic as a library, `BS2_NO_LEDGER=1` | as its tier |

Every minimized case is replayed 3 times; under 3/3 it is `flaky` and still
gets a fix (or a fork item). The raw case is replayed 3 times first: 0/3 is
`flaky` without a tmin, or `fixed` when the replay ran a later commit than
the finding's run. Over its cap or not reached in the windows given to it:
`unminimized`, and the fixer starts from the raw case.

**In the build that found it** (2026-12-22). A fuzz finding is minimized and
replayed in its fuzz build (`og2-fuzz rerun`), and only there is its SIG
compared. The stable build shows no ASan error, leak, OOM or timeout, calls a
stack overflow by another class, and its older standard library words some
panics differently (Rust 1.94.1: `byte index 8 is out of bounds of`, 1.96 and
the nightly: `end byte index 8 is out of bounds for string of length`), so
there the SIG was another or none and real bugs were `flaky`. Timeouts and
OOMs are compared by class: their stack is wherever the limit struck.
`min.json`'s `stable` notes what stable makes of the case. A raw input that
fails 3/3 is never `flaky`, whatever tmin made of it. A fuzz build that does
not run gives no verdict: HARNESS, and the SIG is queued again.

A SIG that stable doesn't show (ASan's but a stack overflow, a leak, an OOM, a
timeout, or `stable` `pass`) is never closed by a stable pass: `og2 replay`
and the sweep run it in the fuzz build where the nightly is; elsewhere (the
controller) the sweep leaves it open, and the next window's replay job, on a
grind host, runs it in the fuzz build and closes it. That job runs the fixed
ones there too, in the freeze as well: one that fails is `regressed`. Two
builds' crashes (S5's cases, a newer Rust) are one bug by class and own
frames, never by message.

### 5.4 Into a failing regression test, and who runs it

`og2 regress SIG` writes the test, checks it fails on the head, hands it to
the fixer. `og2 replay` (a job class opening each window) runs the rest.

| Finding in | Test goes to | Runs each cycle by | Re-keys |
|---|---|---|---|
| holt pub parser | `holt/tests/og2_regress.rs`, one `#[test]` per SIG reading `holt/tests/fixtures/og2/TARGET/SIG.bin` | gate:holt when due; the fixer's `holt-warm test` | gate:holt only |
| holt `pub(crate)` parser | the module's `#[cfg(test)] mod tests`, in the fix commit | gate:holt; `holt-warm test` | every holt cell (with its fix) |
| holt `load` (layout target) | `holt/tests/og2_regress.rs` through `tests/common/mod.rs:92 plan()` | gate:holt | gate:holt only |
| any fuzz target | the minimized input as a fixture (alone, with no cargo test, for a crash only a fuzz build shows, §5.3: the test could not fail) | `og2 replay`: og2-targets' `replay` bin over every fixture, on stable, and the fuzz build for what only it shows; the `og2:replay` gate layer after the first run (OG2-16) | nothing; that layer after OG2-16 |
| rescue | `rescue/tests/og2_regress.rs` | `og2 replay`: `cargo test --locked --offline --test og2_regress` in rescue on one build host; the `rescue` gate layer | gate:rescue, once it is committed |
| rescue private parser (overlay) | the module's `#[cfg(test)] mod tests`, in the fix commit | `og2 replay`: `cargo test --locked --offline --lib MODULE` in rescue; the `rescue` layer | as the row above |
| S4a, tree, layout case | `testvm/og2/cases/SIG.case`; an S4a dump finding also, where it can, as an in-process `og2_regress.rs` test (a FileSource fixture with an injected read error), so gate:holt runs it | `og2 replay`: in-process and host kinds all; VM kinds (fault guest, rescuer, tier 1) in each window's VM sub-budget, 4 of the 14 replay and minimize slot-hours (2 guest-hours, ≈12 cases), SIGs open or fixed this run, newest fixes first; the rest in the freeze (§8.4) | nothing (gate:holt for the in-process test) |
| UB or race | the test or fixture that showed it | `og2 replay` under its tool (ASan, TSan, Miri) on a host that has it | nothing |
| weak-test | wherever the module's tests are; the mutant must die (`cargo mutants --file F --re FN`) | as the row of its crate | as the row of its crate |
| restic-bko or rustic-bko (`[bb]`, met by S4a, or a t2 row: §8.3) | never a fork test or patch. `testvm/og2/cases/SIG.case` expecting the failure, and a fork item: the minimized input (a t2 row: the cell, run and `t2 explain` excerpt), the replay command, the evidence (fsmeta or `rt_nodes` diff, check output, exit codes, a log or serial excerpt), tool versions, round, host, OS and fs | `og2 replay` (a t2 row: its family's next due run); the report says when one starts passing (fixed upstream, or a new round) | nothing |

D9 is not edited: a device parser's crash input is an `og2_regress.rs`
fixture, not a D9 sample (decision 5). Until OG2-16, og2 cases run only
by `og2 replay`; the VM kinds stay og2's after it.

### 5.5 Fork-item hand-off (decision 17)

A fork item dir is self-contained (the forks' repos have no og2 code):
`README.md` (SIG, severity, one-line summary, round, tool versions, host,
OS, fs), `input/`, `evidence/`, `replay.sh` and the og2 files it runs.
Severity: high `silent-wrong`, `repo-broken`; medium a metadata, parity or
re-restore difference; low an uncoded or misnamed failure. At Report, `og2
fork-prompt` writes `NOTES_DIR/out/fork-items/PROMPT.md`, REPORT.md points
to it, and the user pastes it to the forks' team's Claude; the loop sends
nothing. DEST: `m@bigfoot.local` on Bigfoot; on the Mac the launch input
`handoff_ssh`. It lists every item dir once and only paths it has just
checked exist (§15). Template:

```
For the restic/rustic forks' team: OtterGrind2 run LABEL (round ROUND,
restic-bko VER, rustic-bko VER) found N fork items, read-only evidence on
DEST (ssh) in ABS_DIR. Copy them; never modify, delete or run anything there.
Build and test scripts are deliberately not in any repo: each item carries
its own (replay.sh and the files it needs; README.md says how).
  rsync -a DEST:ABS_DIR/SIG/ ./og2-fork-items/SIG/      (one line per item)
  SIG  high  rustic-bko restore exits 0, xattr user.x lost on xfs  (one per item)
Report results to the user, not by editing DEST.
```

### 5.6 Fixer bundles and token cost (rev 6)

Fixers, refixers and adversarial reviewers stay Opus at High effort (§8.2,
CLAUDE.md). The cost lies in how many of them start, how much each one
reads before it can act, and how often the same parser is opened again. So
og2's scripts, not agents, form the groups, do the work that needs no
judgment before and after each fixer, and give every fixer one small file.
A fuzzer reports one weak parser as many SIGs: the same missing bound,
reached from different callers, has different frames 2-3. Per-SIG fixers
would open that parser once per SIG and get a review for each.

**Cause key.** Beside its SIG, every finding gets a cause key `CK`,
computed in og2lib/sig.py only (not in sig.rs) with vectors in
sig-golden.tsv:

| Kind | CK |
|---|---|
| crash, UB/race | the class and the top own frame `FILE::FN` (F1) |
| oracle | the oracle id and the module it names |
| fault (ours) | program, operation, outcome class |
| layout | the failing check id |
| weak-test | file and function |
| guest/tree, any fork SIG | none: these become fork items and get no fixer |

SIGs with the same CK count as one cause unless a fixer shows otherwise.

**Bundles.** `og2 bundle CYCLE` runs after `og2 dedup` and before
Classify. It takes the cycle's SIGs that need a fixer: new, open and seen
again, regressed, and flaky. It leaves out known and fork SIGs. It also
leaves out a SIG still `unminimized` whose minimizer is queued for the next
window, as long as the cutoff is more than one cycle away. It groups the
rest by the FILE of their CK:
- One bundle per file, with at most 8 SIGs. A CK is never split; the
  overflow becomes a second bundle for the same file, which starts after
  the first one commits.
- Two live bundles never name the same file.
- Not offered again: a SIG marked `user-item` (its fix changes restore
  output, §9: `og2 user-item`; still open, in every report), and one whose
  regress test already passes on the head (marked fixed; where only the fuzz
  build shows it, held back for the next replay job, twice at most). A
  launch's first `og2 bundle` (`--fresh`) lets go the bundles an earlier
  launch left live. A fixture git already holds is never rewritten.
- For every SIG it runs `og2 regress` first (§5.4), so the fixer starts
  with failing tests already written.
- It writes `findings/bundles/cN-B/HANDOFF.md`, at most 6 KB. For each
  SIG: the summary, the top 3 own frames, the minimized input's path and
  `xxd | head -16`, the regress test's name, the last 20 lines of its
  failing output, and the replay command. Also the file's last 5 og2 fixes
  (`git log --oneline -5 -- FILE`).

Classify (Opus High, user, 2026-12-22) reads the bundle list instead of going SIG by SIG. It may
merge bundles (two files with one cause) or move a SIG out of a bundle as
flake, harness, upstream, infra, output-change, known or user-fork. It
never splits a bundle and never writes a fork item itself.

**Fixer.** One Opus High fixer per bundle. Its prompt gives the RULES, the
HANDOFF.md path and three tasks:
1. Make every listed test pass with the smallest fix.
2. Look in the same file for the same pattern (the same unchecked read,
   the same arithmetic, the same missing bound), and fix and test each
   instance.
3. Change nothing outside that file and its tests, and nothing that
   changes restore output (§9: that is an output-change user item).

It reads the HANDOFF, the file and the file's tests. It does not read job
logs or the findings store; the HANDOFF holds what it needs.

**Sweep replay.** After each bundle commits, `og2 replay --open --file
FILE` replays every other open SIG whose CK file is FILE or whose stack
passes through FILE. This is scripted and takes minutes in the controller's
holt-warm. A SIG that now passes is marked `fixed` (`fixed_by: sweep`,
with the commit) without a fixer. The workflow runs it before starting a
later bundle, so no bundle opens on SIGs an earlier fix already closed.

**Review.** Each cycle, one Opus High reviewer takes all of that cycle's
small bundles. A bundle is small when its commits:
- touch one parser file and its tests;
- only add checks, return errors or clamp values;
- come to 60 diff lines or fewer.

Each reviewer takes at most 4 small bundles or 240 diff lines in all, and
reads only the diffs, the HANDOFFs and the tests. Any other bundle gets a
reviewer of its own, as in OtterGrind1: more than one file, `load`,
restore output, or `unsafe`. Each bundle gets one refix at most; an S1 or
S2 found again after the refix becomes a user item.

**Scripted, no agent:** `og2 fork-item` (Classify's `user-fork` row is
enough), `og2 regress`, the sweep replay and `og2 check-weak`. Judgment is
needed only for Classify and the lines review: Opus High too (user, 2026-12-22).

**Runaway guard** (decision 18, user 2026-12-09): after `max_bundles` bundles in one cycle
(default 12), the rest wait for the next cycle. They are ordered regressed
first, then by class (asan, oom, panic, timeout), then by count. NOTES.md
lists them. In the last cycle before the cutoff, all of them start.

## 6. Integration with Test2

A new t2 family would touch ~12 t2lib modules (a survey), each re-keying
gate:selftest, and a fuzz job has no stable cell for t2's key. A sidecar
CLI, as BackShot2, needs one FAMILIES line (__init__.py:40, §2.7).

**Recommendation: the sidecar** (decision 4). og2 writes one `og2` row per
source and target per cycle (`og2:SOURCE/TARGET`; FAIL: a SIG new to the
store this cycle, a fork SIG included, also when a job broke too; else
HARNESS: a job ended HARNESS, or FAIL with no new SIG; else PASS: the
budget ran, nothing new; no row when every job was STOPPED, nor for a
plant job) into the controller's `MAC_ROOT/ledger/mac.jsonl`
(t2lib/__init__.py:256) by t2's ledger writer, only from the workflow or a
named `og2 grind`. Until Phase 2 puts `og2` in FAMILIES t2 refuses the
family: og2 validates the rows as if it were there, holds them in
`OG2_ROOT/runs/RUN/ledger-held.jsonl`, and `og2 ledger-flush RUN` writes
them after (a second flush adds nothing). Key
inputs: `harness` (og2lib, og2-host, targets, overlay), `bin` (holt code
digest, the round's tool versions), `host` (toolchains). Test2 stays the
net, started first; in-tree tests reach it by `gate:holt` and `gate:rescue`
(§2.30), the rest by `og2 replay` (§5.4), after the first run also by
OG2-16's layer.

**Re-keying** (CLAUDE.md:37-38): a commit under `holt/src` or
`holt/Cargo.toml` makes every holt cell due, so `src` tests ride with their
fix and weak-test commits are batched. The FAMILIES line and og2's
self-test re-key gate:selftest only. og2 never edits `cmp-run.sh`,
`fsmeta.py`, `judge.py`, `hosts.json`, `stic/limits.json`, bs2lib or
`testvm/compare/*`, and adds gate layers to `layers.json` only in OG2-16
(gate:selftest's harness lines for og2's tests and og2lib go in with Phase
2's FAMILIES commit, both held in `testvm/og2/phase2/`); an oracle that needs
a change there gets its own commit naming the cells it makes due, or a user
item. With no fork change, `bin` moves only with holt or a new round.

## 7. Hosts, toolchains, installs

### 7.1 Grind lanes

`cmp-run.sh` holds a reservation for its whole job and never pre-empts
(§2.24); `nice` only touches CPU. A host's first job in a window builds
og2-wt (class `build`, 0.5 / 5: one rustc of holt under ASan peaks at 4.9
GiB); the others start after it, so no build runs in zram under a fuzz job's
2.5 (smoke 0: 2.4 GB of it a job). So the grind gets **lanes**: `og2
dispatch` counts its own live jobs per host and never starts one past the
host's lane. A lane is narrow while the net is live (any `.lock-*.json`
family lock of this controller held, or a batch beacon on the host) and
wide while it is idle. A lane is `slots, D / M`: its cores and the sums of
its jobs' `--reserve` D and M (GiB); a job fits when all three hold.

| Host | Ceiling D / M (GiB, §2.25) | Net live | Net idle | Does |
|---|---|---|---|---|
| chopin | 29.0 / 23.2 | 2, 3.5 / 5: host jobs only | 8, 16 / 20 | S1, S6 Miri, TSan, mutants, S2 host properties; no guests at peak (for its cooler, faulty until 2026-11-20; cinqcent has been the hotter since 2026-11-24) |
| cinqcent | 29.0 / 23.1 | 2, 5 / 5: one VM job, or host jobs | 8, 16 / 20 | S1, S6 Miri, TSan, S2 P8/P9, S4, S5, guests |
| copland, czerny, clementi | 9.0 / 13.1 | 0 | 4, 8 / 12 | S1, S2, S3, S4, S5, mutants; clementi named with `--hosts` everywhere (CLAUDE.md:94-96) |
| cage | 9.0 / 12.1 | 0 | 4, 8 / 11 | as copland |
| choubox | 3.0 / 7.0 | 0 | 0 | Test2 only (no build role, CLAUDE.md:59-61) |
| bigfoot | none | 0 | 0 | controller only, when it is the controller (`linux-og`, CLAUDE.md:72-76) |

Fit (§8.5's reservations; §15 tests it): every lane holds its slots in
fuzz jobs (0.5 / 2.5 each); each idle lane holds one VM job (fault guest
5 / 3, S3 guest 2 / 4.5, rescuer 2 / 4) or a mutants job (3 / 3) plus fuzz
in its other slots; cinqcent's narrow lane holds one VM job. Several 3-GiB
host jobs (property, host fault: 3 / 2) bind on D first, so packing loses
about 2 of the 32 idle slots *(the smoke measures it)*. Fault guests run
in idle lanes and cinqcent's narrow lane, never chopin's at peak.

Farm-wide: 4 slots with the net live, 32 idle (≈30 after packing). Test2
wins with the tools as they are. Small hosts get no grind while the net is
live (t2's small class budgets their whole 9 GiB disk and 12.1 GiB pool,
hosts.json notes). The net starts first: `og2 dispatch --after-net 20m`
waits until each t2 run has its first host job (or 20 min): a run has one
when its run dir holds a `cells-HOST.json` (t2 writes them as the hosts'
jobs start; a composite's are its children's), the nearest signal the tree
gives; the smoke checks it against the hosts' cmp-run.sh lines. What it saw
goes in the log and in dispatch.json's `net`: `started`, `part`, `ended`
(every run went without a host job, e.g. refused in t2's preflight), `none`
(no t2 run live) or `waited-out`, with the runs; so a report can't claim a
net that never ran (smoke 0, 2026-12-22). Walls are at
most 60 min; when the net goes live mid-window, dispatch refills only the
narrow lane and tells the running jobs over it to end (but one within 5 min
of its end; its unused share is given back, and it ends within about a minute
and a half), so a t2 reservation waits minutes for them, not `BACKFILL_MAX`
(30 min) plus one wall (§2.24): in smoke 0 a t2 job on copland waited 29 min
46 s for four 60-min jobs. Waiting grind jobs leave by their
`CMP_RESERVE_STOP=JOB/stop` (exit 75, re-queued). If the smoke sees a t2
cell wait on the big hosts' narrow lane (at most 10 of 52 GiB, criterion
4), it drops to 0, and VM replay moves to idle lanes and the freeze's gap
(§8.4).

### 7.2 Toolchains and dependencies

Every og2 Rust build sets `RUSTUP_TOOLCHAIN` (§2.18): 1.95.0 for
og2-targets (`og2-replay`: seeds, replay, properties), cargo-mutants and
og2's own holt and rescue builds and tests (og2lib/local.py `stable_env`),
holt's other builds via holt-warm's pin; a controller without 1.95.0 uses
its own stable, a host job without it is HARNESS, as is a fuzz job whose
seeds do not build or run (it never fuzzes without them);
`nightly-2026-10-31` (§2.16) for cargo-fuzz, sanitizers and Miri, recorded
on each finding. Go (go1.26.10 on every build host, §2.18) only
cross-builds og2-plant on one build host; no cgo, no `-race`. No fork is
built. holt and rescue keep `[dependencies]` and `[dev-dependencies]` empty
(a dev-dependency breaks `cargo test --offline`); og2-targets has none
(edition 2024, rust-version 1.95). The
fuzz workspace (libfuzzer-sys only) is never in holt's or rescue's build,
`stick/` or `make-img.sh`, never shipped; the overlay goes to copies only.

### 7.3 Install steps (user-approved, after OtterGrind1 releases the claim)

The user approves the list; then one host at a time, no t2 run live on it:

1. `rustup toolchain install nightly-2026-10-31 --profile minimal -c llvm-tools`
   on copland, cage, czerny, clementi (fuzzing only); `rustup component add
   miri rust-src llvm-tools --toolchain nightly-2026-10-31` on chopin and
   cinqcent where missing (Miri and TSan there only, decision 2).
2. `cargo +1.95.0 install --locked cargo-fuzz@VER cargo-mutants@VER` into
   `~m/.cargo/bin` on the build hosts (fetches from crates.io).
3. One fetch on Chopin: `cargo vendor` for og2's `fuzz` workspace into
   `/bkoscratch/og2/vendor/fuzz-LOCKSHA`, `go mod download` for og2-plant
   into `/bkoscratch/og2/cache/gomod` (only if S3 runs), rsynced to the
   grind hosts; builds then run `--offline`. LOCKSHA is the first 16 hex of
   the sha256 of the lock's packages that have a `source`, one line `NAME
   VERSION SOURCE CHECKSUM` each (`-` for no checksum), sorted by byte
   (`og2-fuzz vendor-dir`; og2lib/fuzz.py `lock_sha`): it names what is
   vendored, so a holt or rescue version (a bump, a plant copy's `+og2plant`)
   keeps the dir. A change of those packages needs a new fetch: a user item.
   No fork tree, fork cache, gcc or race tooling.
4. The fault guest, booted once `vm-run --snapshot` with console-boot.py:
   `modprobe dm_flakey dm_dust dm_delay`, `dmsetup targets` (error,
   linear, flakey, dust, delay), `lvm version`, `mdadm --version`,
   `python3`; a `snapshot=off` scratch disk written, a QMP `quit`, a second
   boot reads it back; whether QEMU's temp file is unlinked or `O_TMPFILE`,
   and its size after a boot and one dump case (sets the overlay
   allowance, §4.4); the pinned vm-store object unchanged, the cache image
   not written (size, mtime).
5. Ports 3600-3619 unused on every grind host (`ss -ltn`); a HOSTS.md line.

`testvm/og2/host-check` (read-only on the hosts) prints these, `sudo -n
true` and `/mnt/bko-ram` size per host, and writes each host's result to
`~/backotter-work/og2/host-check/HOST.json` as `{t, ok, fails}`, which
preflight `--og2` reads (not older than 7 days); a host gets only the
sources it passed. OG2-1 also checks whether cargo-fuzz builds with
`panic=abort` (then known panics need `OG2_FORK=N`, §4.1) and
`fuzz_mutator!`'s signature in the vendored libfuzzer-sys (the layout
wrapper's).

## 8. The loop

### 8.1 Reused

Unchanged: `farm-claim` (purpose `OtterGrind2 LABEL until HARD_STOP`),
`t2-wait.sh` (og2 dispatch goes in with family `og2`),
`run-after.sh`, `merge-controller-state`, `wfwatch.sh`, the usage guard,
review and refix, Close, Freeze and Report, the notes dir, stop, pause and
resume (docs/ottergrind1.md:282-296). Adapted: TERM for family `og2`
matches `~/backotter-work/og2/.lock-dispatch.json`; the RULES (§8.2);
`t2-detached.py --run PIDFILE FAMILY LOG CMD`, which writes the run's own
pid to the pidfile (OtterGrind1's `... & echo $!` form still works).

### 8.2 New or changed

| Piece | Change |
|---|---|
| `testvm/ottergrind/ottergrind2.js` | a copy of ottergrind1.js's skeleton with the phases below and OG2's args; shared helpers stay duplicated (no edit to ottergrind1.js while OG1 may run). `FORK_FIXES = false` hard-wired, with no arg; the `ON_MAIN` grants of `vm-store publish` and new guests dropped. It keeps OtterGrind1's `M_FIX`: fixers, re-fixers and adversarial reviewers run as Opus at High effort (`model_fix` `opus`, `effort_fix` `high`), never max, xhigh or ultra; so do all its other agents (Start, Classify, lines review, stop, Close, waiters, scripted commands; `model_light` and `model_wait` `opus`, `effort_light` `high`; user, 2026-12-22). Its RULES say, on either branch: "No fork commits on either controller. A t2 row or og2 finding whose cause is in restic-bko or rustic-bko is Classify kind `user-fork` → `og2 fork-item`. No new guests, no vm-store publish." (§15 tests it) |
| `testvm/ottergrind/preflight` | `--og2` (Phase 2) runs OG2-3's `testvm/og2/preflight-og2` (also `og2 preflight`): og2's controller dirs, `host-check` results not older than 7 days, no `OG2-PLANT` or `OG2-OVERLAY` in holt/ or rescue/ (nor og2-wt), the plants' and overlay's markers, no stray `*.wrap`. The preflight edit is held as `testvm/og2/phase2/preflight-og2.diff`, applied with Phase 2; OG2-12 only calls it |
| `testvm/og2/og2` | `dispatch`, `status`, `stop`, `stop-test`, `minimize`, `findings`, `user-item`, `bundle-done`, `collect`, `dedup`, `bundle`, `regress`, `replay`, `fork-item`, `fork-prompt`, `check-weak`, `prove`, `grind`, `merge-findings`, `self-test`; host job classes `fuzz`, `prop`, `guest`, `fault`, `faultguest`, `rescuer`, `layout`, `san`, `mutants`, `minimize`, `replay`, `build` |
| CLS, FIX schemas | CLS adds kinds `weak-test`, `output-change`, `known`, `regressed`, `unminimized`, `user-fork` (any restic-bko or rustic-bko finding, og2's or a t2 row's), and `sig`, `source`, `bundle`, `merged_from`; FIX adds `regress_test` (the failing test written first), `bundle`, `sigs` and `swept` (instances fixed by step 2 of §5.6) |

### 8.3 Phases

| Phase | What |
|---|---|
| 1 Guard | `farm-claim take`; refused: stop, nothing started |
| 2 Prove | first cycle of a launch: `og2 prove --canary`, two plants (§10) rotated per launch; a miss stops the run before any grind |
| 3 Cycles, `c` from `start`: Start (Opus High; user, 2026-12-22) | OtterGrind1's Start (claim, locks, beacons, on Bigfoot the merge of `origin/main` into `og2/<YYYYMMDD>`, `loop-wt`, sync and reproject, the due t2 words detached), then `og2 dispatch c --wall W --hosts GRIND_HOSTS --after-net 20m`, detached, pid in `cN.pids` with family `og2`. The window opens with `replay` and `minimize` jobs; console jobs first among the VM jobs (§11) |
| Wait, Collect | scripted waiters on `cN.pids`; `og2 collect && og2 dedup` writes `out/cN-findings.tsv`; in a smoke `og2 stop-test` (§17, criterion 5: a short dispatch TERMed in mid-run, its jobs' end timed, every host looked over); the minimize window (`og2 minimize c`, §5.3); `og2 bundle c` writes the cycle's bundles and their HANDOFF.md, with the regress tests already written (§5.6) |
| Classify (Opus High; user, 2026-12-22) | t2's non-PASS rows as OtterGrind1, but a FAIL in a fork:\* or fork-root:\* gate layer (§2.30), or a stic or other cell, whose cause is in restic-bko or rustic-bko (not the harness) is `user-fork`, never a fixer's; og2 findings by bundle (§5.6): it may merge bundles or move a SIG out as flake, harness, upstream, infra, output-change, known or user-fork; it never splits a bundle |
| Triage (background) | an Opus High fixer per bundle (`model_fix`, `effort_fix`; §5.6), at most `max_bundles` a cycle; it starts from HANDOFF.md with the regress tests written: root cause, smallest fix, the same pattern swept in the same file, local checks only (`holt-warm test CLAIM-og2-B`, a tag per fixer, CLAUDE.md:134; `og2 replay` of its SIGs); commit; then the sweep replay (scripted, §5.6) before the next bundle on that file; no farm rerun. weak-test: the test only, then `og2 check-weak`. output-change: a user item (§9). user-fork: `og2 fork-item SIG` (scripted, no agent), no code change, no fork touched (§12) |
| Review | Opus High, read-only, when a commit touches non-test holt/src or restore output (CLAUDE.md:92-93); small bundles batched, at most 4 or 240 diff lines per reviewer, others one each (§5.6); S1/S2 go to one refixer, a second S1/S2 is a user item. A new `mutants-skip.tsv` line: a lines-review (Opus High; user, 2026-12-22) |
| 4 Close | as OtterGrind1, plus the corpus merge and the fork items |
| 5 Freeze | BkoTest2All as OtterGrind1 (no round to build), `og2 replay --all` beside it (§8.4) |
| 6 Report | OtterGrind1's, plus per source slot-hours, targets, coverage end points, SIGs found, fixed and open, known-site counts, user items, weak tests, proofs, and "For the forks' team" listing every fork item and pointing to `out/fork-items/PROMPT.md` (`og2 fork-prompt`, §5.5); after it the claim's release, whose result a scripted step adds to REPORT.md. An agent that dies on an API error is started once more after a pause (5 min) and told to look first at what the dead one left; the report lists them. `smoke: true` skips the freeze |

### 8.4 Cycle length, cutoff, freeze math

| Item | Value |
|---|---|
| Cycle | 12 h (`cycle_hours`, decision 6): grind window `W` = 10 h, 1 h collect, then classify. A job's wall is `min(60 min, its source's share left, cutoff - now - 30 min)`: no grind past the cutoff |
| Cutoff | report_by - 13 h: freeze 8-9 h (BkoTest2All, docs/ottergrind1.md:20-29; og2 replay inside it), report 2 h, the last collect and classify 1 h. Hard stop: report_by + 30 min |
| Freeze replay | in-process and host kinds all, in the narrow lanes; VM kinds one at a time in cinqcent's narrow lane for at most 6 h (6 guest-hours, ≈36 cases at ≈10 min), then in every idle lane in the gap between BkoTest2All's end and report_by - 2 h; SIGs open or fixed this run first; the report lists those left out |
| Example | "until Sunday 16:00" (+0100) said Tue 2026-12-15: report_by `2026-12-20T15:00:00Z`, cutoff `2026-12-20T02:00:00Z`, hard stop `2026-12-20T15:30:00Z`; a launch Tue 14:00Z gives 108 h, 9 cycles, ≈1,300 grind slot-hours (9 × 144) |

### 8.5 Budgets per source per cycle (10 h window, ≈144 slot-hours)

Planning figure: the net live 6 of 10 hours, 6 × 4 + 4 × 30 = 144 (§7.1:
32 idle slots less ≈2 lost to packing).

| Source | Slot-hours | Share | Notes |
|---|---|---|---|
| S1 fuzz | 52 | 36 % | holt 42 (20 targets), rescue 10 (5 targets) |
| S2 properties | 18 | 12 % | P1-P6 6, P7 6, P8/P9 `[bb]` 6 |
| S3 guest trees `[bb]` | 10 | 7 % | 5 guest-hours |
| S4 faults | 26 | 18 % | S4a 16 (fault-guest dumps 6, ≈30 rescuer cases 10); S4b `[bb]` 10 (host 4, fault guest 6) |
| S5 layouts | 14 | 10 % | tier 0 and plan-only 6, tier 1 8 |
| S6 Miri, TSan, mutants | 10 | 7 % | 4 mutant shards |
| replay and minimize | 14 | 10 % | §5.3, §5.4; VM replay 4 of it (2 guest-hours) |
| **Total** | **144** | 100 % | `[bb]` 26 (18 %) |

Rebalance (on), per budget item (og2lib/budgets.py): the rows above
split where their rules differ: S1 52, S2 12 and S2bb 6, S3bb 10, S4a 16
and S4bbb 10, S5 14, S6 10, replay and minimize RM 10 and its VM
sub-budget RMvm 4. An item with no new SIG (dedup's `new`) in each of its
last 3 cycles gives half its share, never going below 25 % of its base,
to the item with the most new SIGs in the last cycle (a tie: the earlier
row); `[bb]` items only give; RM and RMvm never receive; RMvm never gives.

**Charge** (2026-12-22). A job is charged its wall when it starts, and what
it ran once it is done (`og2 dispatch`, from the host's probe): the rest goes
back to its item, once, and is ground in the same window under the same rules
(no job under 5 min, none past the window's end or the cutoff). At least
5 min stays charged, so jobs that end in seconds can't fill a window with
starts; a HARNESS job keeps its whole charge, or a broken harness would be
started again all window; a job that left the line gives back all of it. So
`used`, and the report's slot-hours, are real use. A dispatcher killed
within its window and started again on the same run goes on from the run's
`dispatch.json`.

**Reservations.** fuzz `0.5 2.5`; replay `3 2.5` (it runs the fuzz build
too, §5.3); property and host fault `3 2`; mutants
`3 3` (2 slots); an S3 guest `2 4.5` and a fault guest `5 3` (2 slots
each); a rescuer case its source's room (as tier 1; alpine324 2 / 4,
ram-sizes.tsv:25).

**Wear.** Live work is in RAM; builds go to warm dirs on the SSD
(`/bkoscratch/og2/warm/WS-TOOLCHAIN`), rebuilt only when inputs move;
`-Zbuild-std` TSan builds only on chopin and cinqcent. og2's budget: 12 GB
of SSD writes per host per day by `og2:` tags (t2's 50 GB is shared,
§2.19); past it no `build` or fault job that day, past 15 GB no og2 job.

### 8.6 Workflow args (beyond OtterGrind1's)

`cycle_hours` 12, `grind_hours` 10, `grind_hosts` (the six build hosts),
`lanes`, `budgets` (§7.1, §8.5 as JSON), `sources`, `nightly`, `og2_root`
(`WORK/og2`), `canary_plants` 2, `max_bundles` 12 (§5.6), `handoff_ssh` (§5.5; required on the
Mac), `smoke` (false); `branch`: `main` on the Mac, `og2/<YYYYMMDD>` on
Bigfoot (§8.7). No `fork_fixes` arg: fork fixes are off (§8.2).
OtterGrind1's `model_fix` (`opus`) and `effort_fix` (`high`) stay as they
are; `model_light` and `model_wait` default to `opus`, and the new
`effort_light` (`high`; max, xhigh and ultra refused) sets those agents'
effort (user, 2026-12-22; §8.2).

### 8.7 Two controllers

As OtterGrind1 (CLAUDE.md:108-140) and §2.23; neither controller makes a
fork commit (§12), so both run the same loop. Before Bigfoot's run the user
makes sure the Mac has no farm-wide run or scheduled farm task in the
window (CLAUDE.md:124-127). `og2 merge-findings DIR` unions the
controllers' `findings.jsonl` and fork items by SIG, with the user's OK.

### 8.8 By hand

The same steps without the Workflow tool: claim, `og2 prove --canary`, the
due t2 words (docs/ottergrind1.md:183-194), `og2 grind CYCLE --wall W
--hosts H` detached, `t2-wait.sh`, classify, High subagents with the OG2
RULES, `og2 fork-item`, review, refresh; Close, Freeze, Report.

## 9. Restore fidelity

| Finding | What the loop may do |
|---|---|
| A parser panics or hangs on hostile input | fix: Err instead of panic. Dump output for that input changes from a crash to a refusal; no restore output changes |
| A debug-only overflow in size arithmetic | known (H2-03, filtered and counted in the targets, §4.1) or a new user item: making it checked changes release output |
| `dump` or `load` silent or uncoded under a fault (S4a) | fix in holt: a coded refusal or failure. If the fix changes what a successful restore writes, the row below applies |
| `silent-wrong` restore or round-trip loss caused by bko-holt (the restore drops or changes metadata the source had) | a fix that makes the restore keep what the source had is the purpose of the code, but it still changes restore output: the user approves it with an fsmeta/judge comparison (CLAUDE.md:27-28), unless its id is in `approved_output_changes`. Until then: the failing test is committed `#[ignore]`d with the SIG, the fix goes to the report as a patch |
| What a failed restore leaves behind (partial files, temp names) | user item, always |
| Hardening of bko-holt's own files (state, logs, keys) | allowed: it is not restore output (CLAUDE.md:26-27) |
| Anything in restic-bko or rustic-bko | a fork item for the forks' team, always (§5.4); never a fix, test, patch or commit in a fork (§12) |
| A weak test | a test only (`og2 check-weak`) |

The reviewer checks each fix against this table and the P8 replay set's
fsmeta before and after (no new difference).

## 10. Planted bugs: every harness must find one before it counts

A plant is a patch `testvm/og2/plants/NAME.diff` on a holt or rescue copy,
marked `OG2-PLANT`, or a tool wrapper `NAME.wrap`: a shell script copied
to `JOB/plant/NAME.wrap`, named by the plant job's `tools` map (§4), that
runs the real tool by its absolute path and then does the planted wrong
thing (no PATH lookup, so it works under `sudo -n` and in guests). A
wrapper never changes a fork, its tree or its binary (decision 3); it is
how a `[bb]` harness proves itself. `NAME.json` holds `kind,
harness, target, budget_slot_min, expect` (harness: a budget item, `S1`,
`S2bb`, ..., or a job class, `fuzz`, `prop`, ...). `og2 prove NAME` makes
a throwaway copy in `/bkoscratch/og2/plant-NAME` of og2-wt, which is
always overlaid: the copy keeps that overlay and gets the patch only, by
`overlay/apply.sh --plant-only NAME COPY` (it refuses a copy without the
overlay or with a plant, and a patch without the marker or outside holt/
and rescue/); holt's and rescue's versions get the suffix `+og2plant` in
the copy's Cargo.toml and every Cargo.lock, so a `--locked` build agrees
and says it is a plant build (a wrapper: no copy, no build, the job's
`plant` field set). Until Phase 2's janitor rows land, `og2 prove` runs
only with `--host`, not `--local` on the controller. It runs the harness with the plant's
budget, passes when a finding matches `expect`, records it in
`~/backotter-work/og2/proofs.jsonl` (never the t2 ledger), deletes the copy.
A fuzz plant's job ends as soon as it has what `expect` asks for; another
finding does not end it (user, 2026-12-22, §4.1): it goes on looking, and
the proof names the others too (`others`).

Plants stay out of the loop's books: a plant job's SIG never reaches
`findings.jsonl`, `known.tsv`, Classify, a fixer, a fork item or a ledger
row; `og2 regress` and `og2 fork-item` on a plant write only into the
prove store (`~/backotter-work/og2/prove/RUN/`). No `cfg` or env switch in
holt or rescue; the guards of §4.1 refuse a leaked `OG2-PLANT`. Wrapper
guard (dispatch and og2-host): a non-plant job's tool paths must be the
round's binaries, equal by sha256 to its `SHA256SUMS` (§2.34), and its job
dir may hold no `*.wrap` and no file named restic-bko or rustic-bko that is
not the round's. Each plant is dry-run in its build step before OG2-13.

| Harness | Plant | Found by |
|---|---|---|
| S1 holt `parttable` | `read_gpt` accepts a GPT entry size of 127 and slices `entries[i*sz..i*sz+128]` (off by one) | panic, out of range |
| S1 holt `json` | the depth check removed (json.rs:541; `MAX_DEPTH` is :483); `-max_len` 1 MiB | stack overflow (crash) |
| S1 holt `probe` (differential) | FileSource `read_at` returns a short read at end of file without zero fill | Mem vs File result differs |
| S1 KNOWN survival | the probe plant above, run with seeds that hit two KNOWN sites | the hook catches both and `known-hits.tsv` counts them, the FileSource plant is still found, and that finding ended the job, never a known panic (`known_survived`; a proof ends at the finding it is for; user, 2026-12-22) |
| S1 holt `layout`, S2 P3 | `shell_quote` leaves a `'` unescaped when the name ends with it | quoting invariant; `sh` prints a different string |
| S1 holt `text` | `mounts::unescape` (mounts.rs:7-28, reached by `parse_mountinfo`, :44) reads the byte after a `\\` octal escape without a length check | panic |
| S1 holt overlay | `blockdev::parse_udev` (`pub(crate)`) reads the first byte of an `S:` value without checking it is there | panic (proves the overlay reaches `pub(crate)`) |
| S1 holt `secrets` | `scrub_passwords`' bare-word branch (redact/scrub.rs:130-137) skips a password that ends the text with no newline | a planted secret survives |
| S1 rescue | `Clean::text` passes ESC through when followed by `]` | rescue oracle (no ESC) |
| S1 rescue overlay | `restore::scan_tail` (private) indexes one past the buffer when the tail has no newline | panic |
| S2 P1 | the JSON printer writes U+007F unescaped and the parser rejects it | round trip |
| S2 P2 | `unbase64` drops the last byte when padding is `=` | round trip |
| S2 P4 | `udev_encode` leaves a space unescaped | round trip |
| S2 P5 | `tz` rule: the last-week (`M.m.5.d`) transition one week early | differs from glibc |
| S2 P6 | `writetable` computes the GPT entry-array CRC over 127 entries | `sgdisk -p` reports a CRC error |
| S2 P7 | ext probe reads the label one byte short | differential vs blkid |
| S2 P7 md/LVM | `probe::lvm` sets `extent_size_bytes` from the sectors without `* 512` (lvm.rs:413) | differs from `vgs -o vg_extent_size` in the fault guest |
| S2 P8 `[bb]` | wrap: rustic-bko's restore, then every empty-valued `user.*` xattr in the target removed | fsmeta xattr diff + parity; a fork item in the prove store |
| S2 P9 `[bb]` | wrap: restic-bko's restore, then a negative mtime's nanoseconds sign-flipped (`os.utime(ns=)`) | fsmeta mtime diff |
| S3 FreeBSD `[bb]` | wrap in the guest: rustic-bko's restore, then the first `user` extattr removed (`rmextattr`) | listing / rt_nodes diff |
| S3 omnios `[bb]` | wrap in the guest: restic-bko's restore, then ACL entry 0 of the first file removed (`chmod A0-`) | `ls -V` listing diff |
| S3 Linux `[bb]` | wrap in a Linux guest: rustic-bko's restore, then the first named-user ACL entry removed (`setfacl -x`) | `getfacl` listing diff (fsmeta where the guest has Python) |
| S4a dump, failing disk | the device reader zero-fills a read that fails with EIO and returns Ok | dump exits 0, differs from the fault-free dump, names no failure: `silent-wrong` |
| S4a dump, damaged stack | `probe/md.rs` reports `raid_disks` one less than the superblock says | differs from `mdadm --examine` on a degraded array |
| S4a load power cut | `load` marks the restore stage done before the archiver exits | rerun skips restore; judge/fsmeta diff |
| S4a archiver killed, damaged repo | `load` treats any archiver exit status as success | load exits 0, judge/fsmeta diff (`silent-wrong`); proven once per case |
| S4a load, failing target | `load` ignores a failed `mkfs` exit (the plant's case fails the target during mkfs) | load exits 0, readback or judge diff: `silent-wrong` |
| S4b kill, torn, power cut `[bb]` | wrap: rustic-bko's backup, then its newest pack file truncated by one byte (the power cut: in the fault guest, then the cut) | rule 1: `check --read-data` fails (`repo-broken`), also after the reboot |
| S4b ENOSPC `[bb]` | wrap: restic-bko's restore exits 0 whatever the real one did | `silent-wrong` |
| S4b EIO `[bb]` | wrap: restic-bko's backup maps exit 3 to 0 | rule 6: exit 0 with a fault-list file in the set |
| S4b flaky errors `[bb]` | wrap: restic-bko's backup exits 0 whatever the real one did, under `error_writes` | exit 0 with no new snapshot, or rule 1 fails: `silent-wrong` |
| S4b flaky drops `[bb]` | wrap: rustic-bko's backup, then its newest pack replaced by one of the same length with one blob's bytes changed, index kept | `check --read-data` fails, or the restore diff |
| S4b rule 5 `[bb]` | wrap: rustic-bko's restore over leftovers, then the first leftover partial file put back over its restored copy | rule 5: fsmeta diff |
| S5 tier 0 | `load`'s plan rounds an unaligned partition start down to 1 MiB | tier-0 dry-run read-back mismatch |
| S5 outside the rules | `load/fit.rs` passes data that exceeds its target by under 1 MiB (the rule-breaking set has such cases) | exit 0 on a case outside the rules |
| S5 label run (`s5-label-exec`) | `load` sets an ext label again by an `sh -c 'e2label DEV "LABEL"'` line: the label in double quotes, not `shell_quote` | the canary runs: `label-exec:VARIANT` |
| S5 label changed (`s5-label-changed`) | mke2fs's `-L` label has `"` `'` `$` backquote and newline made `_` | `label-changed:VARIANT` |
| S5 tier 1 | the format stage leaves out the planned ext4 `-b` block size (Alpine sources' ext4 geometry edits) | `readback_failed` or `judge.py --expect` diff |
| S6 ASan, Miri | `lzma::decode` reads one element past its boxed dictionary with `get_unchecked` when a match ends at the buffer's end (reached by its tests and fixtures) | ASan heap-buffer-overflow (lzma target); Miri out-of-bounds (lzma tests) |
| S6 TSan | a `static` counter in an `UnsafeCell` wrapper with `unsafe impl Sync`, bumped by load/exec.rs's pipe-reader threads without sync | TSan data race |
| S6 mutants | luksfetch.rs's tests that pass a wrong size or hash deleted; slice filter `luksfetch::` | mutant "replace `check_bytes` -> `Option<String>` with `None`" missed |
| S6 weak-commit | a fixer commit that also changes a non-test line | `og2 check-weak` refuses it |
| og2 dedup | two plant crash inputs reaching the same panic by different paths | one signature, count 2 |

A harness counts only after its plant is found on the farm (OG2-13); one
not found within 4 times its budget is a harness bug, fixed first.

## 11. Non-interactive

| Item | Rule |
|---|---|
| Secrets | restic-bko and rustic-bko get `--password-file` (a test key in the job dir); LUKS layouts use key files, as ht1.sh does. The fault guest's passphrase is typed by `console-boot.py` from its `console-passphrase` (make-debian-stack.sh:45-53; compare.py:67). Console jobs (fault guest, rescuer cases) go first among a window's VM jobs (CLAUDE.md:105-106) |
| Root, ssh | `sudo -n` only, else HARNESS (§2.20); ssh with `BatchMode=yes`, `timeout` around ssh to slirp guests (CLAUDE.md:79-80) |
| The user | no install or fetch in the loop (§7.3); no agent asks the user anything; user and fork items go to NOTES.md and REPORT.md, fork items also to `PROMPT.md` for the user to paste (§5.5); og2's bs2lib runs need no word mid-run: the approval covers them (§12) |
| Stop | TERM to `og2 dispatch`'s controller pid, proven by `~/backotter-work/og2/.lock-dispatch.json`. Dispatch touches `/bkoscratch/og2/runs/RUN/stop` on every host and exits once its jobs end (≤ 10 min). Each `og2-host` polls the stop files every 30 s and ends only the pids in `JOB/pids`: fuzzers SIGINT, then SIGKILL after 30 s; guests QMP `quit`; root children `sudo -n kill`. A waiting `--reserve` leaves by `CMP_RESERVE_STOP` (§2.24), not `cmp-logs/TAG/stop`; every job ends itself at its wall + 10 min |

## 12. Standing permissions and Never

Mirrors docs/ottergrind1.md:66-103, narrower for the forks.

| Kind | What |
|---|---|
| Allowed without asking | commits on the run's branch: `main` on the Mac; `og2/<YYYYMMDD>` on Bigfoot, pushed, never `--force` (CLAUDE.md:14-16 allows that push once the user has agreed to the branch flow: decision 8; :128-133); `sudo -n` on grind hosts for loop images, their mounts and kills of its own tools' pids; `--ram` guests and `--snapshot` fault guests on ports 3600-3619; `/bkoscratch/og2/`, `/mnt/bko-ram/og2-*` under cmp-run.sh; plants in throwaway copies; fork items and `PROMPT.md` in the notes dir |
| Covered by the approval | the user's approval of this spec and their go for each launch (the launch confirmation says so, as docs/ottergrind1.md:17-19 confirms deadlines) cover og2's own bs2lib runs: S5's tier 0, plan-only and tier 1, S4a's rescuer cases through ht1-bs2.sh and `og2-loadkill`, as family `og2` with `BS2_NO_LEDGER=1`, never a `bs2` row or word. Without it those sources are off (`sources`), never asked mid-run |
| Only when the user says so | `git push` of main; promoting holt-bin or bko-bin; rescue images; `vm-store push`; any other bs2 word or BackShot run; §7.3's installs and any new fetch; restore-output changes (§9); edits to hosts.json or other digest inputs (§6). `layers.json` in OG2-16 needs no further word (CLAUDE.md:147-149). Fork items reach the forks' team only by the user pasting `PROMPT.md` (§5.5) |
| Never | any commit to restic, rustic or rustic_core, on either controller (narrower than docs/ottergrind1.md:73-76); a `vm-store publish` or a new guest on either controller (§8.2); fork fuzzing, overlays, plants, sanitizer, Miri or mutant runs, or a fork build; a change to a fork tree, binary or round; og2 code, shims or plant switches in committed holt or rescue sources; a vm-update, publish or in-place boot of debian13-stack; a resync or re-add of its own arrays (§4.4); a dm table, md array, LVM VG or mount over a failing device on a host's kernel; a signal to a pid og2 did not start and record (but S4a's archiver child, in og2's own rescuer VM, found from load's pid); a ledger row, finding, fork item or known SIG from a plant job; anything in docs/ottergrind1.md:83-103 |

## 13. Decisions (each with a recommendation)

| # | Question | Recommend | Alternative |
|---|---|---|---|
| 1 | Dependencies | dependency-free og2-targets; one fuzz workspace (`libfuzzer-sys` only), vendored, never in holt's, rescue's or a release build; private parsers through an overlay on copies, never a commit. This amends D9's "no dependencies" to "none in shipped crates" (§7.2) | in-house generators only (rescue's testkit style): no nightly, no coverage feedback, weaker |
| 2 | Nightly hosts | the same `nightly-2026-10-31` on all six build hosts (§7.3); Miri on Chopin and Cinqcent only | Chopin and Cinqcent only: S1 gets their 4-16 lane slots, not 4-32 |
| 3 | The forks | **decided (user, 2026-12-08):** not fuzzed; no fork property targets, sanitizers, Miri, race runs, mutants, regression tests, plants or commits; restic-bko and rustic-bko run as built; every fork finding is a fork item for their team | — |
| 4 | t2 integration | sidecar CLI with `og2` rows (§6); `"og2"` in FAMILIES and og2's tests in the self-test with `tree:testvm/og2/tests/*.py` in gate:selftest's harness (re-keys gate:selftest once, then with each og2 test edit, as bs2's do) | a full t2 family (~12 modules) |
| 5 | D9 | keep as is; regressions in `holt/tests/og2_regress.rs` (unkeyed) | a `crash` sample kind in D9 (edits holt/src, re-keys holt) |
| 6 | Cycle length | 12 h (10 h grind) | 24 h: fewer fix rounds, deeper fuzzing |
| 7 | rescue in scope | yes: S1 10 slot-hours a cycle and mutant slices; no Miri (FFI in term/ffi.rs) | out |
| 8 | Controller and branch | **decided (user, 2026-12-08):** the Mac on `main`, or Bigfoot (`linux-og`) on `og2/<YYYYMMDD>` (§8.7). Recommend Bigfoot for the first multi-day run: with no fork commits the Mac's one advantage is gone, and the Mac stays free | the Mac on main |
| 9 | Cycle 1 | no fresh BkoTest2All when an OtterGrind1 freeze passed on the same head within 3 days | always fresh (8-9 h) |
| 10 | The fault guest | **decided (user, 2026-12-08):** debian13-stack, always `--snapshot` (no image change, no vm-update, no publish), faults on throwaway scratch disks but for S4a's fail-only stack cases inside the snapshot (§4.4); its dm modules checked in OG2-1 (§2.33) | — |
| 11 | haiku6\* guests | out (CLAUDE.md:70-71) | in, as `--ram` copies, if the user says so |
| 12 | S4a rescuer cases | 10 slot-hours a cycle (≈30 cases at OG2-7's measured time) over power cuts, archiver kills, damaged repos and failing targets, from the first run: S4's main holt work | from the second run |
| 13 | bs2lib under og2's name | **part of the approval** (§12): approving this spec and each launch covers og2's own bs2lib runs (family `og2`, `BS2_NO_LEDGER=1`, never a `bs2` row or word), so the loop never asks; OtterGrind1 needs the user for bs2 runs (docs/ottergrind1.md:78-81) | those sources off |
| 14 | Budgets | §8.5 with rebalancing on; lanes as §7.1 | fixed shares |
| 15 | Gate layers | **decided (CLAUDE.md:147-149):** after OtterGrind2's first run its `rescue` and `og2:replay` layers join GateTest2 and SweepTest2 (OG2-16); the `rescue` layer brought forward and built 2026-12-23 (user) | — |
| 16 | The `[bb]` checks | **decided (user, 2026-12-08):** kept (P8/P9, S3, S4b), strictly black-box; findings are fork items for the forks' team, never fixed by the loop | — |
| 17 | Fork-item hand-off | **decided (user, 2026-12-08):** `PROMPT.md` written at Report for the user to paste to the forks' team's Claude (§5.5); the loop sends nothing | — |
| 18 | Fixing "at once" (CLAUDE.md, Testing) under bundles | **decided (user, 2026-12-09):** every bundle starts in the cycle its SIGs were found, up to a runaway guard of `max_bundles` (12) a cycle; the rest wait one cycle, ordered, listed in NOTES.md, and all start before the cutoff (§5.6) | a hold: a bundle for a file whose target is still producing new SIGs (in each of the last 2 windows) waits up to 2 cycles, with the known-panic hook surviving its SIGs, so one fixer sees all of them. Fewer fixers still, but it breaks "at once" |
| 19 | Which run is "OtterGrind2's first run" for the `rescue` and `og2:replay` gate layers (CLAUDE.md:147-149, OG2-16) | **decided (user, 2026-12-09):** OG2-15a, the S1-only run, so the layers guard S1's fixtures and the first fixes from then on (`rescue` no longer waits for it: 2026-12-23) | OG2-15, the first run with every source |
| 20 | S5's outside-rules classes: which exit 0s count (§4.5 item 3) | **decided (user, 2026-12-20):** a wrong sector size and an LV larger than its PVs/VG stay findings; duplicate UUIDs are accepted (only a plan that differs from the dump is a finding); odd labels are accepted only if restored byte for byte with no label text ever run (a canary proves it: a marker or a changed label is a finding). Built: layouts.py `ACCEPTED`, `Name.check`, `DupUuid.check`, og2lib/plansh.py; plants `s5-label-exec`, `s5-label-changed` | every class a finding (10-12 SIGs on the first run) |
| 21 | What guards a fix for a crash only a fuzz build shows (ASan, leak, OOM, timeout; §5.3) | **decided (user, 2026-12-22):** OG2-16's `og2:replay` layer also replays those fixtures in the fuzz build, on a host that has the nightly (about 5 min to build, then seconds per fixture, up to 30 s for a timeout) | stable only, with the replay job of the next OtterGrind2 run as the only guard |

## 14. Open

Resolved 2026-12-08: the fault guest (decision 10), Bigfoot's branch (8),
gate layers (15), the `[bb]` checks (16; Open 1 closed), the fork-item
hand-off (17; Open 2 closed). Decisions 20 and 21 closed the last two
(2026-12-20, 2026-12-22). None of the rest needs the user:

| # | Open | Recommend |
|---|---|---|
| 1 | **Settled by OG2-1 (2026-12-21):** the dm targets (dm-dust is missing, its rows dropped), `snapshot=off`, QEMU's temp file, cargo-fuzz's panic mode, `fuzz_mutator!`'s signature, Chopin's miri. **Left, each with its step:** `net_started`'s `cells-*.json` signal (smoke 0); how `dump` reports a read failure, the rescuer case time, whether ht1-bs2.sh takes a blkdebug target (OG2-7's cases) and how noisy `weak-refusal` is (S5): milestones 1 and 2; the tools' exit codes (OG2-8) and TSan's value on holt's few threads (OG2-10): their first farm runs | as written; a failed check drops its rows (no blkdebug: the zram target) and the report says so |
| 2 | The lanes under real load: the smoke's cmp-run.sh waits and wear-report.py `--mem` say whether the big hosts' narrow lanes cost t2 anything, the packing loss and how long the net is live (the 144 figure) | narrow lanes to 0 if a t2 cell waits; S1's lanes and budget set from smoke 0 and OG2-15a's data (§17.1); `lanes` and `budgets` for all sources from smoke 2, before OG2-15 |

## 15. Tests for og2 itself

`testvm/og2/tests/test_*.py` (stdlib unittest, no host): signatures,
dedup, `regressed`, `fork-reported`, budgets and rebalance, lanes and their
fit (§7.1), cutoff and wall math (golden values shared with
ottergrind2.js), janitor rows, shrinkers, `ledger.validate`, plant and
overlay guards, bundles (§5.6: CK vectors in sig-golden.tsv; one
file a bundle, at most 8 SIGs, no CK split; no two live bundles on one
file; HANDOFF.md at most 6 KB with every listed path existing; the
sweep marks only SIGs whose replay passes; `max_bundles` order), the wrapper guard (a `.wrap` path or a tool whose sha256
is not the round's, in a non-plant job, is refused; a `sudo -n` plant job
runs its wrapper), fork items, `check-weak`, the inventory grep, placement
(choubox, bigfoot none). `og2 fork-prompt` on a fake store: every item
dir listed exactly once, every rsync path exists, nothing listed that is
not there, DEST as §5.5 for both controllers. ottergrind2.js: RULES built
for `main` and for `og2/<date>` contain "No fork commits" and none of
OtterGrind1's grants ("A fork fix (", "Local vm-store publish", "may add
guests"); `node --check`; a dry run against `og2 dispatch --dry` and a
fake t2 in which a fork:rustic FAIL goes to `og2 fork-item`, not a
fixer. og2-targets: `cargo test --offline` with the overlay over the
seeds, on the controller's stable (§2.18) or 1.95.0 on a build host.

## 16. Build steps

Each step: deliverable, proof, estimate (agent-days, High subagents for
code, CLAUDE.md:21-23). "Plant": §10's plant found within budget.

| Step | Deliverable | Proof | Est. |
|---|---|---|---|
| **OG2-1** | §7.3 installs, the one fetch, the fault-guest check (debian13-stack booted `--snapshot` via console-boot.py: dm modules, `dmsetup targets`, mdadm, lvm, python3, a `snapshot=off` scratch disk across a QMP quit, QEMU's temp file and the measured overlay allowance), ports (user-approved, after OG1); `testvm/og2/host-check`; HOSTS.md lines | host-check green per grind host; `cargo +nightly-2026-10-31 fuzz --version`, `cargo miri --version` on Chopin and Cinqcent; an offline build of the fuzz workspace on one host; the pinned vm-store object unchanged; host-check's `HOST.json` per host; cargo-fuzz's `panic=abort` and `fuzz_mutator!` checked (§7.3) | 1 d |
| **OG2-2** | og2 skeleton: CLI, og2lib (jobs, lanes, dispatcher over pick-host and cmp-run.sh with stop files, og2-wt rsync and overlay, host runner, collect, findings store, signatures, dedup, fork-item writer, ledger rows), self-tests; the FAMILIES line with gate:selftest's og2 lines, the janitor rows and its `fails` diff written and held in `testvm/og2/phase2/`, committed in Phase 2 | §15 unit tests; `og2 dispatch --dry` plans a cycle under both lane states; dedup plant (two inputs, one SIG) | 3 d |
| **OG2-3** | plant framework: `og2 prove` on copies, patch and wrapper plants, its own store, the job JSON's absolute tool paths and their sha256 check (§4), plant, wrapper and overlay guards in og2 and preflight `--og2` (`testvm/og2/preflight-og2`, and the preflight edit held as `phase2/preflight-og2.diff`), proofs.jsonl | a test plant of each kind found and cleaned up, a wrapper one run under `sudo -n`; a leaked `OG2-PLANT` or `OG2-OVERLAY`, a `.wrap` path or a non-round sha256 in a non-plant job, is refused; a plant SIG never reaches findings.jsonl or a fork item | 2 d |
| **OG2-4** | S1: og2-targets and the fuzz workspace: 20 holt and 5 rescue targets, the holt and rescue overlays (`overlay/apply.sh`, `--plant-only`, `--guard`), inventory.tsv and its check (`og2-replay inventory`), seeds from d9/corpus/fixtures, Mem/File differential, layout target with invariants, the known-panic hook (or `-fork` fallback), crash signature parsing, `cmin`/`tmin` wrappers, known.tsv | plants: GPT entry size, JSON depth, FileSource short read, KNOWN survival, shell_quote, mountinfo, holt overlay, secrets, rescue ESC, rescue overlay | 3.5 d |
| **OG2-5** | S2: property targets P1-P5, host properties P6-P7 (files only, no root), tree generator and the `[bb]` P8/P9 parity runner on loop images | plants: §10's S2 rows but P7 md/LVM (OG2-7) | 3 d |
| **OG2-6** | S3 `[bb]`: `og2-guest-rt.sh`, port claims, `og2-plant` per OS, per-OS capability tables and listing oracles | plants: FreeBSD extattr, omnios ACL, Linux ACL wrappers (one per listing oracle) | 3 d |
| **OG2-7** | S4a: faults.py's dm and guest parts; `og2-fault-guest` (debian13-stack `--snapshot`, pinned object, console-boot.py, binaries copied in, scratch disks, dm tables, fail-only stack cases, resyncs on scratch arrays, the `du`+fd+`df` watch, cleanup), the dump oracle, P7's md/LVM, S4a's plain bko-holt build; `og2-loadkill` (power cut, archiver kill, damaged repo, failing target by blkdebug or zram) with judge and fsmeta; the rescuer case time measured | plants: EIO zero-fill, md `raid_disks`, LVM extent size, restore marked done early, any-exit-is-success, failed mkfs ignored; a forced overlay past D ends the guest by QMP `quit`; no dm device, og2 QEMU or scratch disk left after 100 jobs | 5 d |
| **OG2-8** | S4b `[bb]`: faults.py's host parts (kill, ENOSPC, torn); the tools in the fault guest (EIO, flaky, power cut) on OG2-7's runner; rules 1-6, fault-accept.tsv, exit-code tables; fork items for the cases | plants: pack-truncating, exit-swallowing and exit-3 wrappers (kill, ENOSPC, EIO, power cut), flaky errors, flaky drops (pack substitution), rule 5 (leftover put back); no loop device or mount left after 100 jobs | 2.5 d |
| **OG2-9** | S5: tier 0 over bs2's built sources, plan-only runs of the other dumps, rule-breaking edit set, tier 1 on Alpine sources, og2 cases and shrink through bs2lib | plants: unaligned start, ext4 `-b` dropped, fit by under 1 MiB, label run, label changed | 1.5 d |
| **OG2-10** | S6: TSan and Miri runners for holt, report parsers into findings, cargo-mutants slices and shards (mutants counted per slice), `check-weak`, mutants-skip.tsv | plants: lzma `get_unchecked`, racy counter, luksfetch weak test, weak-commit | 2 d |
| **OG2-11a** | for S1's kinds (fuzz fixture, holt pub and `pub(crate)` tests, rescue tests): `og2 regress`, `og2 replay`, minimize and replay host jobs; `og2 bundle`, HANDOFF.md and the sweep replay (§5.6); `og2 fork-item` (self-contained dirs, t2-row items) and `og2 fork-prompt` (§5.5: t2 fork rows need them from the first run) | on two plant findings in plant copies: the written test fails with the plant and passes without; two plants in one file, found as 3 or more SIGs, make one bundle, and the sweep closes the rest after one fix; a fake t2 fork row's item is complete and its PROMPT.md passes §15's check; `og2 replay` runs each S1 kind once | 2 d |
| **OG2-11b** | `og2 regress` and `og2 replay` for milestone 1's other kinds (property cases, fault-guest and rescuer cases, S4a's in-process test, fork cases), with the per-window VM sub-budget and the freeze's | a wrapper plant's fork item is complete and its PROMPT.md passes §15's check; `og2 replay` runs each of these kinds once; OG2-6, 9 and 10 prove their own kinds' replay | 1 d |
| **OG2-12** | `ottergrind2.js` (lanes, smoke mode, OG2 RULES with fork fixes, publish and guests off, bundles, `max_bundles` and batched review (§5.6), t2 fork rows to `user-fork`, the `og2/` branch flow, `sources` limiting a run to S1 with §17's S1-only budget), `docs/ottergrind2.md` (with §12 and §8.8), calls to OG2-3's preflight `--og2`, CLS/FIX schema changes | dry workflow run on a fake world, on both branch settings and an S1-only setting, with 3 small bundles going to one reviewer and a large one to its own; `node --check`; preflight self-test | 3 d |
| **OG2-13** | every plant proven on the farm, results in proofs.jsonl and NOTES: S1's (OG2-4) before smoke 0, the others with their milestone | every row of §10 found within budget | 1 d (+≈16 farm h) |
| **OG2-14** | smoke runs (§17): smoke 0 (S1 only) after milestone 0, smoke 1 after milestone 1, smoke 2 after milestone 2 | §17's exit criteria | 1.5 d (+3 × 6 farm h) |
| **OG2-15a** | the first OtterGrind2 run, S1 only (§17.1), with its freeze and REPORT.md, while milestone 1 is built | the report's verdict and its data table (§17.1) | 1 d (+≈1.5 farm days) |
| **OG2-15** | the first multi-day OtterGrind2 with every source, and its REPORT.md | the report's verdict | 1 d (+3 farm days) |
| **OG2-16** | the `rescue` layer: **built 2026-12-23** (user), before OG2-15a (testvm/test2/gate/rescue-test.sh: the MSRV check, `cargo test --locked --offline --no-fail-fast` and the terminal tests in testvm/rescue, 5.5 min on an idle small host). Left, after OG2-15a's report (decision 19): the `og2:replay` layer (og2-targets' `replay` bin and the in-process cases, and in the fuzz build the fixtures only it shows: decision 21; without the nightly on the host the layer is HARNESS, never PASS) in layers.json, on the run's branch, joining GateTest2 and SweepTest2 (CLAUDE.md:147-149); t2 self-test green | each layer's command FAILs in a plant copy (rescue ESC plant's regress test, which gate:rescue takes from a commit; the GPT plant's fixture); a GateTest2 run of the two layers PASSes on the head | 0.5 d (+1 farm h) |

**Totals.** Build OG2-1..12: 32.5 agent-days (1 + 3 + 2 + 3.5 + 3 + 3 +
5 + 2.5 + 1.5 + 2 + 2 + 1 + 3); proofs, smokes and runs (OG2-13, 14,
15a, 15) 4.5; gate layers (OG2-16) 1. All: **≈38 agent-days**, plus ≈6
days of farm time (16 h + 18 h + 1.5 days + 3 days + 1 h). Rev 7 adds
smoke 0 and OG2-15a (1.5 agent-days, ≈2 farm days), and the first fixes
land about 8 agent-days from now instead of about 18.

## 17. Smoke runs (OG2-14) and the S1-only run (OG2-15a)

A 4-6 h workflow run (`smoke: true`, `max_cycles 1`, `cycle_hours 5`: no
freeze) holding the claim, before any multi-day run, grinding on cinqcent,
copland, clementi (named) beside `GateTest2 stale` and three HoltTest2
cells there, so the lanes switch. S1: 6 holt (one via the overlay) and 2
rescue targets, 30 min each. S2: P1-P6 30 min; P8 on ext4 and xfs, 1 h.
S3: freebsd15, 10 trees. S4a: 10 dump cases (EIO, flakey, a degraded md
in the snapshot, a resync on scratch arrays), 4 rescuer cases (one of each
kind). S4b: 30 kill and ENOSPC cases on ext4, 10 EIO cases in the fault
guest. S5: 2,000 tier-0 cases on 10 sources, 5 tier-1 Alpine. S6: Miri on
holt's lzma and recovery tests, a mutants shard of parttable.rs. Every
build kind once; two canaries. Smoke 0 runs S1 alone: the 8 targets
above, then each other holt and rescue target 15 min, so every target
builds and runs once on the farm; no VM job, and criterion 3 applies only
to t2 fork rows. Smoke 1 runs milestone 1 (no S3, S4b, S5, S6), smoke 2
all of it.

Exit criteria, all of them:

| # | Criterion |
|---|---|
| 1 | Both canaries found; every job ended within its wall + 10 min; at most 2 HARNESS jobs, each explained. Every finding has a SIG, a minimized input (or `unminimized`) and a 3/3 replay, or is flagged flaky |
| 2 | One finding (real, or a plant's in a scratch copy) went regress → failing test → fixer → passing test, end to end |
| 3 | Every fork finding (or the P8 wrapper plant's, in the prove store) has a complete fork item and PROMPT.md lists it; no fork tree, binary or commit touched; debian13-stack's pinned vm-store object unchanged and its cache image not written (size, mtime); no fault job passed D |
| 4 | Under 6 GB of SSD writes per host by `og2:` tags, builds included; no swap rule tripped; no t2 cell waited more than 30 min on an og2 reservation (cmp-run.sh's wait lines) or ran past 1.5 × its estimate |
| 5 | No loop device, mount, og2 QEMU, scratch disk or `/mnt/bko-ram/og2-*` left; `janitor plan` shows no unclassified og2 path; a TERM to `og2 dispatch` mid-run ended every host job within 3 min; the claim refreshed throughout and released; REPORT.md written |

### 17.1 The S1-only run (OG2-15a)

The first OtterGrind2 run grinds S1 alone, as soon as milestone 0 is
done and smoke 0 has passed. Its purpose is to prove the whole loop on
real findings and to measure the numbers the rest of the build and §8.5
still guess, while milestone 1's code is built beside it (that build needs
no farm).

- `sources: ["S1"]`, `max_cycles 2`, with the claim, the net, Classify,
  bundles, fixers, review, freeze and report as §8.3; decision 9 applies
  to cycle 1. On the controller of decision 8, on its own dated branch
  (§18).
- Budget: S1 takes the window less RM: ≈130 of 144 slot-hours, holt 105
  and rescue 25 (S1's 42:10). RM 14, RMvm 0 (no VM kinds). Rebalancing
  moves slots between targets only.
- Its REPORT.md adds a data table:
  - per target: new SIGs per window, the coverage end point, the slot-hours;
  - per cycle: SIGs, CKs, bundles against `max_bundles`, SIGs per bundle,
    sweep closes;
  - per bundle: the agents started (fixer, reviewer, refixer), their
    tokens where the Workflow tool reports them, fixed or not;
  - per host: the packing loss and every t2 wait line on an og2
    reservation.
- What the table sets, in a rev of this spec before smoke 1:
  `max_bundles` and §5.6's small-bundle limits; S1's share and targets in
  §8.5; S1's lanes (§14 Open 2).
- A failed verdict stops milestone 1's farm work (its code goes on): the
  loop is fixed and OG2-15a rerun first.

## 18. Phases

| Phase | What |
|---|---|
| 1 Build, no farm | now, while OtterGrind1 holds it: the code of milestone 0 first (OG2-11a, OG2-12), then milestone 1's (OG2-5, OG2-11b, then OG2-7), then milestone 2's; og2-targets tested on stable; fuzz wrappers written, not compiled. No ssh, t2, install or fetch. Files OtterGrind1 syncs and uses (t2lib FAMILIES, preflight, janitor-rules.tsv) wait for Phase 2. Commits (CLAUDE.md:8-16): on the Mac, `main`; on Bigfoot, one `og2/<YYYYMMDD>` branch for the whole build, cut from `origin/main`, merged from it at each work session (clean merges only), pushed after each commit (decision 8), merged back by the Mac; each run (smoke 0, OG2-15a, the later smokes, OG2-15) cuts a new dated branch once the Mac has merged the build branch; the build then goes on, on a build branch cut after that merge |
| 2 Prepare | after OtterGrind1 releases the claim, user's OK: OG2-1 with the fault-guest check; the FAMILIES (with gate:selftest's og2 lines), preflight and janitor commits, as held in `testvm/og2/phase2/` (its README.md), then `og2 ledger-flush` for held rows. They are on `main` (merged by the Mac) before any sync of main reaches hosts holding og2 dirs, else `janitor` finds those /bkoscratch dirs unclassified |
| 3 Milestone 0 on the farm | S1's plants (OG2-13), smoke 0, then OG2-15a (§17.1) on the controller of decision 8; then OG2-16 (decision 19). Milestone 1's code goes on in Phase 1 meanwhile |
| 4 Prove, smoke | the other plants (OG2-13) and smoke 1 and smoke 2, each after its milestone; a failed criterion is fixed and the smoke rerun |
| 5 Grind | OG2-15 on the controller of decision 8 |

Milestone 0 (OG2-1, 2, 3, 4, 11a, 12, S1's plants, smoke 0, OG2-15a,
OG2-16; ≈8 agent-days from rev 7, OG2-2..4 being built): the S1 loop end
to end, from fuzzing to fixes on a branch.
Milestone 1 (OG2-5, 11b, 7, their proofs, smoke 1; ≈10): properties,
parity, bko-holt under faults. OG2-5 before OG2-7: it reuses og2-targets
and S1's job class, and OG2-7 needs OG2-1's fault-guest checks.
Milestone 2 (OG2-6, 8, 9, 10, their proofs, smoke 2; ≈10): guest
trees, the tools under faults, layouts, S6. Then OG2-15 (1).
