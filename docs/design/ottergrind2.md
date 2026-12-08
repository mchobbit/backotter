# Spec: OtterGrind2, a find-and-fix loop that grinds for obscure bugs

Status: **DRAFT 2026-12-08, rev 2** (after an adversarial review), for the
user's decisions (§13) and open items (§14). Nothing built, no host touched
(OtterGrind1 holds the farm); facts come from the tree, `~/git`'s forks and
the controller's host facts; *unverified* ones get a check in OG2-1.

## 0. Goal

OtterGrind2 is OtterGrind1's successor: it hammers the codebase for obscure
bugs and edge conditions, for days, unattended, and fixes what it finds. It
keeps OtterGrind1's loop (docs/ottergrind1.md): a High fixer per bug, Test2
as the net each cycle, review of restore-path fixes, freeze and report, the
farm claim, the preflight, workflow or by-hand mode (§8.8), the Mac as
controller (Bigfoot once Open 5 is settled).

It adds six bug sources:

| # | Source | Finds |
|---|---|---|
| S1 | Coverage-guided fuzzing of every parser of untrusted bytes in bko-holt, rescue and our fork patches | panics, hangs, OOM, Mem/File divergence |
| S2 | Property-based value grinding | round-trip breaks, restic-bko/rustic-bko parity breaks, boundary values |
| S3 | Hostile trees on real filesystems in guests | metadata lost or changed on BSD, illumos, Linux file systems |
| S4 | Fault injection: kills, ENOSPC and torn repo files on the hosts; EIO, flaky disks and power cuts in throwaway guests | inconsistent repos, silently wrong backups and restores |
| S5 | Randomized disk layouts for bko-holt round trips | plans that violate invariants, wrong restored layouts |
| S6 | Sanitizers, Miri, `go test -race`, cargo-mutants | UB, races, weak tests |

Every finding is deduplicated, minimized, turned into a failing regression
test with a runner that executes it each cycle (§5.4), then fixed. Restore
fidelity comes first (CLAUDE.md:24-28). No hardware, no promote, no image
rebuild. Fully non-interactive.

## 1. Non-goals

- Not a new Test2 family: a sidecar CLI, as BackShot2 (§6, decision 4).
- Not a replacement for D9 or rescue's fuzz-style tests (decision 5).
- No new dependency in holt or rescue (holt/Cargo.toml:12-14,
  rescue/Cargo.toml:10-12); nothing of og2 in committed holt, rescue or
  fork sources; no restic commit, ever (§12; docs/ottergrind1.md:73-76).
- No dm table, md array, LVM VG or mount over a failing device on a shared
  host's kernel (§4.4).
- No guest images, bin rounds or rescue images by the loop; the freeze
  builds an unpromoted round as OtterGrind1 does (docs/ottergrind1.md:238-240).
- No physical testbeds, no Thinkpad, no BackShot1; no restore-output change
  for hardening (CLAUDE.md:24-28); no widening of SweepTest2 or BackShot2
  (CLAUDE.md:145-147): bs2lib is used as a library under og2's name, always
  with `BS2_NO_LEDGER=1`.

## 2. Facts this spec rests on

| # | Fact | Cite |
|---|---|---|
| 2.1 | holt and rescue have no crate dependencies on purpose (offline builds with Debian's cargo); rust-version 1.85 | holt/Cargo.toml:5,12-14; rescue/Cargo.toml:5,10-12 |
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
| 2.15 | restic 0.20.0+backotter.1 (go 1.26.10); rustic_core 0.14.0+backotter.4 (edition 2024) and rustic 0.12.0+backotter.4 need rustc 1.91.0+; rustic_core has `proptest` in dev-deps; restic's only Go fuzz target is upstream's, run by nothing | ~/git/rustic_core/Cargo.toml:20, crates/core/Cargo.toml:7, :127; ~/git/rustic/Cargo.toml:15; ~/git/restic/internal/repository/fuzz_test.go:13 |
| 2.16 | ForkAudit1 F2 ran Miri (Chopin) and ASan/LSan/TSan (Cinqcent) once, by hand, on nightly-2026-10-31; "miri (Chopin) and rust-src (Cinqcent) were there from the first run". rust-audit.md:144 said earlier Chopin had no miri. *Today: unverified* | testvm/audit/rust/forkaudit-f2.txt:21-27 |
| 2.17 | Build hosts chopin, cinqcent (big), copland, cage, czerny, clementi (small); clementi and bigfoot `default: false`; choubox `cache` only, `stic_slots 1, holt_jobs 1, bs2_slots 1`, holds the user's projects; bigfoot arm64, never a test host. Small class: `stic_slots 2, holt_jobs 2, bs2_slots 2`; big: `holt_jobs 4, bs2_slots 5`. Clementi: 16 threads, 23 GiB | testvm/hosts.json:33-34, :130, :144, notes; CLAUDE.md:59-61, 72-77 |
| 2.18 | Build hosts have rustup 1.94.1 and 1.85.1 with rustfmt and clippy; every host but chopin defaults to 1.85.1; holt-warm pins 1.94.1. Nightly beyond chopin and cinqcent: *unverified* | testvm/HOSTS.md:585-588; testvm/holt-warm:41; facts versions.rustc |
| 2.19 | Heavy work in `/mnt/bko-ram` under `cmp-run.sh --reserve D M`, as m, `WEAR_TAG=FAMILY:RUN[:CELL]`; wear budget 2 GB/host/run, 50 GB/host/day | CLAUDE.md:62-64; cmp-run.sh:58; test2/README.md:466-467 |
| 2.20 | Root jobs use `sudo -n` and refuse without it; janitor rules are `glob kind keep action dest [hosts] [note]`, first match wins | testvm/test2/gate/fork-root.sh:70; testvm/janitor-rules.tsv:1-12 |
| 2.21 | Fault primitives in use: loop images, tmpfs, restic's TestFillHolesENOSPC, `werror=report,rerror=report`, zram targets, QMP unplug and quit (bs2-qmp.py). dm-error/dm-flakey designed as "a QEMU disk", not built | testvm/vm-run:415-422; docs/design/clonezilla-lessons.md:525, :622 |
| 2.22 | OtterGrind1: farm-claim, preflight, t2-detached.py, t2-wait.sh, run-after.sh, merge-controller-state, ottergrind1.js (fixer and review :169-180); standing permissions; cutoff math; freeze builds an unpromoted round on main when forks changed | testvm/ottergrind/; docs/ottergrind1.md:20-29, :66-103, :238-240 |
| 2.24 | `cmp-run.sh --reserve` holds its room for CMD's whole run; the line is first come, first served with backfill (a waiter may be passed for `BACKFILL_MAX`, 1800 s, then is held back for); nothing is pre-empted. `CMP_RESERVE_STOP=PATH` only cancels a job still waiting (exit 75); `cmp-logs/TAG/stop` only stops a queue's workers taking more | cmp-run.sh:14-19, :79-80, :225-246, :652-655 |
| 2.25 | Ceilings (`cmp-run.sh --ceiling`, D / M GiB): chopin 29.0/23.2, cinqcent 29.0/23.1, copland, czerny, clementi 9.0/13.1, cage 9.0/12.1, choubox 3.0/7.0. Every host runs kernel 7.2.12+deb13 | ~/backotter-work/test2/facts/*.json (preflight.ram.ceiling, versions.kernel), 2026-12-08 |
| 2.26 | Guest ports: each host's `slot_range` (2700-3499) with `stic_ports` inside it; bs2's 2943-2949 claimed by flock per port (`BS2_PORTS`, `BS2_PORT_DIR` override); guest-slot.sh caps guests per host range | hosts.json; bs2lib/ports.py:1-20; compare/guest-slot.sh:1-26 |
| 2.27 | run-guest-rt.sh runs the fixed `OS/roundtrip.sh` tree, takes no plant script, logs to shared `~/backotter-work/rt/GUEST` | compare/run-guest-rt.sh:1-25, :52 |
| 2.28 | libfuzzer-sys installs a panic hook that aborts the process, and libFuzzer stops at the first crash *(from the crate's source; checked on the vendored version in OG2-4)* | libfuzzer-sys lib.rs `initialize` |
| 2.29 | fork-tests.sh ships `git archive` trees to `/bkoscratch/bko-audit/src`, caches in `/bkoscratch/bko-audit/cache` (CARGO_HOME, GOCACHE, GOMODCACHE), fetched online on the host | testvm/audit/fork-tests.sh:1-45; audit-host.sh:49-50, :107, :158-172 |
| 2.30 | Gate layers: holt (keys `holt/**`, tests included), fork:restic, fork:rustic_core, fork:rustic (fork-tests.sh, Linux), fork-root:restic, bin:*, loop:*, selftest. None runs rescue's tests, sanitizers or og2 cases | testvm/test2/gate/layers.json |

## 3. Shape

```
controller (the Mac; Bigfoot once Open 5 is settled)
  ottergrind2.js  (workflow; phases in §8)
    |-- t2 words, detached, FIRST (regression net, as OtterGrind1)
    |-- og2 dispatch CYCLE --after-net 20m  (lanes §7.1; og2-wt + overlay)
          v
        host: cmp-run.sh --reserve D M  WEAR_TAG=og2:RUN:JOB  nice -n 19
          og2-host JOB.json (wall <= 60 min) -> /mnt/bko-ram/og2-RUN-JOB/,
            /bkoscratch/og2/runs/RUN/JOB/, guests on ports 3600-3619
    |-- og2 collect / dedup (controller); minimize, replay: host jobs
    |-- Classify -> Triage (High fixer per signature) -> Review
    '-- Freeze (BkoTest2All + og2 replay --all) -> Report
```

The dispatcher and host side are Python 3 stdlib, like t2 and bs2. New
files:

| Path | What | Keyed by |
|---|---|---|
| `testvm/og2/og2`, `og2-host`, `og2-guest-rt.sh`, `og2-loadkill`, `og2lib/*.py` | CLI, dispatcher, host runner, guest runners, findings store, shrinkers, oracles | nothing (outside every digest) |
| `testvm/og2/targets/` | `og2-targets`: every target's body, oracle and mutator as `fn(&[u8])`, and a `replay` bin; no dependency; stable 1.94.1; path deps `../../../holt`, `../../../rescue` | nothing |
| `testvm/og2/fuzz/ours/` | cargo-fuzz workspace: crates `holt`, `rescue` of 3-line `fuzz_target!` wrappers over og2-targets (`../../../targets`); Cargo.lock: libfuzzer-sys and its deps only | nothing |
| `testvm/og2/fuzz/rustic_core/` | its own workspace; path dep `fork/crates/core`, `fork` a link the job makes to its fork copy; Cargo.lock starts as a copy of the fork's, so shared crates keep rustic-bko's versions | nothing |
| `testvm/og2/fuzz/restic/` | Go `FuzzOg2*` and `regress/` `_test.go` files, overlaid into a copy of the fork's packages | nothing |
| `testvm/og2/overlay/{holt,rescue,rustic_core}/` | `fuzz_api` shims for private parsers, added to copies only (§4.1) | nothing |
| `testvm/og2/plants/`, `cases/`, `{known,inventory,fault-accept,mutants-skip}.tsv` | planted bugs as patches (§10); minimized tree, fault and layout cases (BackShot2 style); known SIGs, parser inventory, accepted fault messages, equivalent mutants | nothing |
| `testvm/og2/tests/` | og2's unit tests | nothing, until decision 4 |
| `holt/tests/og2_regress.rs`, `holt/tests/fixtures/og2/` | regression tests from findings | gate:holt (`holt/**`), not the holt code digest (§2.5) |
| `rescue/tests/og2_regress.rs` | rescue regression tests | nothing in Test2 (§2.30; Open 6) |
| `testvm/ottergrind/ottergrind2.js`, `docs/ottergrind2.md` | workflow and procedure | nothing |

## 4. The six sources

A slot is one core of a grind lane (§7.1); a guest (2 vCPUs) takes 2. A
10 h window holds about 150 slot-hours (§8.5).

### 4.1 S1: coverage-guided fuzzing

**Engine.** cargo-fuzz (libFuzzer) on nightly *(unverified on this
nightly)*; `go test -fuzz` for restic. A target's body is a plain function
in og2-targets: it unit-tests on stable and replays fixtures without
nightly (§5.4). Fuzz builds keep debug assertions. json and layout run with
`-max_len=1048576` (libFuzzer otherwise guesses from the seeds).

**Known panics.** libFuzzer ends a job at the first crash (§2.28), and D9's
five KNOWN overflows are one bit flip away in common superblocks, so probe
and layout jobs would mostly restart. Each target's init installs a hook
over libfuzzer-sys's: a panic matching a `known.tsv` row (file:line,
message) unwinds, is caught by `catch_unwind` around the call and counted
in `JOB/known-hits.tsv` (first input kept); any other panic goes to the
saved hook (abort). If the hooks cannot be stacked on the vendored crate
(OG2-4), the fallback is `-fork=N -ignore_crashes=1`, crashes deduplicated
by SIG. Known panics stay tracked: D9 still asserts KNOWN in `cargo test`,
the report counts hits per known SIG, a changed message or frame is a new
SIG, and §10's KNOWN row proves a hit does not end a job.

**Private parsers: an overlay, never a commit.** `testvm/og2/overlay/holt/
fuzz_api.rs` wraps the `pub(crate)` parsers (§2.10); og2-host copies it
into its own copies of holt (og2-wt, plant copies, the controller's build
copy) and appends `#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY` to the
copy's lib.rs. Nothing committed changes, no holt cell re-keys (§2.5), no
shipped build sees it, and §10's rule holds for it too: preflight `--og2`
and `og2 dispatch` refuse when `OG2-OVERLAY` or `OG2-PLANT` is in holt/,
rescue/ or a fork's `backotter` head. The same overlay reaches rescue's
`scan_tail` and rustic_core's private decoders; an overlay broken by a fix
is HARNESS, fixed in the overlay.

**Inventory.** `testvm/og2/inventory.tsv`: one row per parser of untrusted
bytes or text in holt/src, rescue/src and the forks' patched files, with
its target, `d9`, or a `waiver` and reason. og2's self-test greps
`fn (parse|decode|unpack|read_|from_json|scan_|scrub_)` over holt/src and
rescue/src and fails on a function the table lacks. Waivers: FFI-bound
readers (sys.rs, term/ffi.rs), `mdsb::main`, rustic_core's
`illumos::parse_view` (built only on illumos, osattrs.rs:102-104), restic's
`nvlistValues` (Open 2).

**Targets, holt** (`testvm/og2/fuzz/ours/holt`; `*` = through the overlay):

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
| `text` | one target dispatching on the first byte: `mounts::parse_*`, `osrel::parse`, `other::{bsdlabel,dfly,geli,freebsd,labelled,softraid,illumos,haiku}` parsers, `blockdev::parse_udev`*, `rolog`, `xfslog`, report's zfs/btrfs parsers, `load::target::parse_zpool_status`, `efidedupe::parse_verbose`, `load::fatset::parse_*`, boot.rs parsers*, boot/packages.rs* (dpkg, apk, xbps, debconf), slackware*, abroot*, ostree*, transactional*, sysupdate*, steamos*, store*, qubes*, tinyhat, snapcore, zfs_be*, zfsbootmenu*, truenas* | real command output and config files from corpus dumps |
| `layout` | `load::run` on a `Sys` over a fake tree with `FakeRunner` (load/mod.rs:894-897), plan and `--json` plan | the 108 corpus src.json |

`layout` is structure-aware: the input drives a JSON mutator over a corpus
dump (boundary numbers, keys dropped or doubled, partitions swapped, types
changed, deeper nesting). Oracle: exit 101 is a finding; exit 3 or 4 must
carry a code (an uncoded `other`, codes.rs:7-12, is a low-priority
`weak-refusal`); an exit-0 plan keeps the five golden-plan invariants and
the quoting invariant (golden_plans.rs:1-48, tests/common/invariants.rs),
included with `#[path]` as rescue includes json.rs (rescue/src/lib.rs:14-15).

**Targets, rescue and forks:**

| Crate | Targets | Placement |
|---|---|---|
| rescue | `app::plan::read_plan`, `read_status`, `app::stick::read`, `app::repo::config_id`/`snapshots`, `app::restore::scan_tail`* /`read_lock`, `app::time::parse_rfc3339`/`Rule::parse`, keyboard JSON, `bip39`, `Secret::from_bytes`, `plain::read_line` over a byte script, `term::keys::Decoder::feed`, `term::out::Lines::parse`, `term::profile::parse_colour`, `text::Clean::text` (oracle adds: no ESC, no control byte but `\n`, text.rs:1-8) | `testvm/og2/fuzz/ours/rescue` |
| rustic_core | `generic_attributes::decoded` per attribute name (28), `illumos_sysattr::parse`, `illumos_xattrmeta`, `illumos_acl::split_sid`, `freebsd_acl` entries, `haiku_attrs::from_xattrs`, `bsd_extattr::list_names`, the hole reader over scripted SEEK_DATA/HOLE answers; `path_below`, `stays_below`, `clone_dir_outside` (repository.rs:2005-2045; oracle: no path outside DEST accepted); `unescape_filename` (node.rs:400; round trip with `escape_filename`); packs: the harness zstd-compresses and encrypts with a fixed test key, the input mutates the compressed stream before encryption, so the MAC passes and the patched `zstd_ctx` path (decrypt.rs) gets hostile frames; oracle: Err or the same bytes as a fresh context; the chunker: differential against the stock chunker files from the fork's base commit (bf1de63), copied into the fuzz crate: the same cut points for the same polynomial | `testvm/og2/fuzz/rustic_core`, its own workspace; private functions via the overlay. ForkAudit1 F2 swept these decoders once on Linux (forkaudit-f2.txt:186-235) |
| restic | `FuzzOg2*` in `_test.go` files overlaid into the job's copy of the fork's packages, never committed: `data.Node.UnmarshalJSON`, `data/node_attrs.go` accessors, `node_flags.go`, ACL JSON entries, `splitSID`, `parseBcachefsProject`. Not `nvlistValues` (illumos-only file; Open 2) | `testvm/og2/fuzz/restic` |
| rustic | none: CLI glue, covered by S2's parity runs | |

Fork oracles: no panic, under 1 s, RSS under 2 GiB, and for attribute
decoders a round trip, which catches a wrong `Ok` such as G5's
`split("S-1") = ("S", 1)` (forkaudit-f2.txt:186-235).

**Where and budget.** Nightly hosts in their lanes (§7.1), `nice -n 19`,
60-min jobs that resume from the merged corpus, `--reserve 0.5 2.5`.
At job end `cargo fuzz cmin` adds new inputs to
`/bkoscratch/og2/corpus/TARGET/`; crashes go to the job's runs dir. 56
slot-hours a cycle: holt 34, forks 14, rescue 8; at least 2 per target,
more where libFuzzer's `cov:` still rises.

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
| P7 mkfs grinder | random mkfs options (ext2/3/4, xfs, btrfs, vfat, exfat, f2fs, swap, LUKS1/2 headers) on sparse files, as m, no loop device, no root (as realtools.rs:2-4); our `probe_all` UUID, label, block size, features equal `blkid -p`, `dumpe2fs -h`, `xfs_db`, `btrfs inspect-internal dump-super`, `cryptsetup luksDump`. md and LVM run in the fault guest (§4.4): on a host, udev would assemble and activate them | host, `/mnt/bko-ram`; md/LVM in the fault guest |
| P8 tree parity | a seeded tree generator (below), backed up and restored in 4 directions (restic-bko→restic-bko, rustic-bko→rustic-bko, both crosses); `fsmeta.py compare` source vs restore is empty; `rt_nodes` of the two tools' snapshots agree | host, as root, source and target on loop images of the same fs in `/mnt/bko-ram` (fs_roundtrip.py's mkfs table); loops found by backing file (`losetup -j`) |
| P9 boundary values | P8 with the generator pinned to boundaries: sizes 0, 1, chunker and pack edges ±1, holes at 4 KiB and 1 MiB edges, mtimes 0, −1 s, −1 ns, 2^31−1, 2^31, 2^32, each fs's max, nsec 999,999,999; uids 0, 65534, 2^31−1, 2^32−2, unnamed; xattr names of 1 and 255 bytes, values of 0 and 64 KiB | host |

**The tree generator** (`og2lib/trees.py`) generalizes BackShot2's content
drift (bs2lib/content.py: fixed RECIPES, ~165 inodes): `content.plant()`
plus a per-entry random draw of every P9 value the fs can hold (`FS_CAN`).
A tree is `{seed, generator, fs, entries[]}`; replay uses `entries`, as a
BackShot2 case uses `edits` (backshot2.md:105-128). bs2lib is imported with
`BS2_NO_LEDGER=1`, never edited (§2.6). Parity is a courtesy
(CLAUDE.md:33-34): node-value differences are findings, byte-level or dedup
ones are not; any fsmeta difference between source and restore is one.

**Budget.** 20 slot-hours: P8/P9 11, P7 5, the rest 4.

### 4.3 S3: hostile trees on real filesystems in guests

**Runner.** `testvm/og2/og2-guest-rt.sh GUEST PORT JOBDIR`, new, on
vm-lib.sh: per direction a fresh `--ram` copy; plant, back up, restore,
compare `rt_nodes` field by field, and source against restore with
`fsmeta.py` where the guest has Python 3 *(unverified per guest)*, else the
OS's own listings (`ls -lo`, `getfacl`, `ls -V`, `lsextattr`) as SticTest's
`check.sh` does. Not run-guest-rt.sh: fixed tree, shared logs (§2.27).
**Ports** 3600-3619 on every host, outside every `slot_range` and bs2's,
claimed by bs2lib's `ports.claim` with `BS2_PORTS=3600-3619
BS2_PORT_DIR=/mnt/bko-ram/.og2-ports` (§2.26, no bs2lib edit); the
host-wide guest count by guest-slot.sh's `slot_take`. **Planter**:
`og2-plant`, a small Go program (stdlib, `golang.org/x/sys` from the restic
module cache) cross-built per OS with CGO off, sets nanosecond and negative
times, xattrs or extattrs, flags and ACLs, which POSIX `sh` cannot; a
value an OS cannot take is recorded `not-covered`.

Guests: freebsd15(-ufs), netbsd11, openbsd8, dragonfly6 (UFS, HAMMER2),
omnios60, alpinebsd, Linux on bcachefs, f2fs, jfs, nilfs2, ZFS; not haiku6\*
(decision 11), no encrypted guest. Bins: the round's; after a fork fix, a
native build of the fork head (`stick/build-rustic-native.sh`, `SRC=DIR`).
**Budget:** 18 slot-hours (9 guest-hours), rotated over the guests, mostly
in net-idle hours (§7.1); pick-host places each (`--guest G`).

### 4.4 S4: fault injection

**Where.** Faults that can hang or oops a kernel run in the *fault guest*:
a `vm-run --ram` copy of a Debian 13 guest with dmsetup, dm_flakey, lvm2
and mdadm (*candidate debian13-stack, unverified*; Open 1). The host
supplies only the image, the binaries and raw disk files in the job dir
(`--disk`, `werror=report,rerror=report`, vm-run:415-422); every dm table,
failing mount and shutdown is the guest kernel's. A guest past its wall
+ 5 min or deaf to ssh gets QMP `quit`: HARNESS, serial log kept. Hosts
keep only kills, ENOSPC on a size-capped loop image and torn repo files.

**The rule.** After any fault, the repository is consistent and a restore
either succeeds byte-identical or fails with a coded error. Never silently
wrong. As checks:

1. `restic check --read-data` and `rustic check --read-data` pass on each
   repo, each tool also on the other's (stictest1/ubuntu24-uefi/
   inner.sh:206-207 cross-checks, without `--read-data`).
   `fault-accept.tsv` holds only exact upstream messages for an interrupted
   run, each with its upstream doc link; a new line is a user item.
2. Every snapshot restores with `fsmeta compare` empty against the source
   recorded before the fault. A check alone passes wrong bytes (§2.14).
3. A restore that exits 0 and differs is `silent-wrong`, always S1.
4. A non-zero exit names its cause (ENOSPC, EIO, killed, lock); restic's
   codes *(unverified: 0, 1, 2, 3, 10, 11, 12, 130)*, rustic-bko's by
   message class.
5. With the fault gone, a second restore over the first one's leftovers is
   byte-identical (restorers that trust a partial file whose size or mtime
   matches: `fileio/preallocate_linux.go`, `fsalloc`).
6. **Source faults.** Before arming: `fsmeta record` of the source, a fault
   list (files whose extents, by FIEMAP, meet the ranges about to fail),
   caches dropped. A backup that exits 0 with a fault-list file in its set
   is `silent-wrong`; restic must exit 3, rustic-bko non-zero by class
   *(OG2-8)*. The snapshot's restore equals the pre-fault record for every
   file off the list; a listed file is absent or named in the tool's error
   output, else `silent-wrong`.

**Faults** (`og2lib/faults.py`; root by `sudo -n`; dm devices named
`og2-RUN-JOB-*` inside the guest; host loop devices found by backing file
under the job dir and detached by an exit trap; a job never touches a
device it did not create):

| Fault | How | Where | Against | Expected |
|---|---|---|---|---|
| kill | `SIGKILL` at a uniform random time in a calibrated wall, to the tool's own pid: `sudo -n sh -c 'echo $$ >JOB/tool.pid; exec TOOL ...'` (never sudo's pid, never pgrep) | host | backup, restore, forget+prune, check | rules 1-5 |
| ENOSPC | repo or restore target on a size-capped loop image of the source's own fs (ext4, xfs, btrfs); never tmpfs, which drops flags, project ids and some xattr namespaces | host | backup, prune, restore | coded non-zero exit; rules 1, 2 for finished snapshots |
| torn | copy the repo at the kill instant, then truncate the newest pack, index or snapshot file at a random offset, or delete it | host | the next backup, check, restore | a torn file the tool was writing: check passes or fault-accept lines only; a referenced file damaged: check fails loudly, affected restores fail coded |
| EIO | a dm linear table with an `error` segment over a random range | fault guest | source during backup (rule 6); repo during restore; target during restore | coded non-zero exit; never exit 0 and differ |
| flaky errors | dm-flakey `error_writes`, random up/down intervals | fault guest | repo during backup and prune | coded failure; rule 1 afterwards |
| flaky drops | dm-flakey `drop_writes`: the disk acks writes it drops, so no tool can keep the repo whole | fault guest | repo during backup | detection only: `check --read-data` fails, or every snapshot it passes restores byte-identical; never exit 0 and differ |
| power cut | backup or prune in the fault guest onto its own virtual repo disk; QMP `quit` at a random time; a fresh `--ram` boot on the same disk files runs the checks | fault guest | backup, prune, forget | rules 1-5 |

Honest scope: a kill keeps every write the tool made; torn files only
imitate a cut. The power cut loses the guest's page cache, not a disk's
reordered or dropped flushed writes (dm-log-writes replay: a later run).

**bko-holt load kills.** `og2-loadkill` (OG2-8b): the rescuer VM of
ht1-bs2.sh (`BS2_NO_LEDGER=1`), bs2-qmp.py `quit` at a random time after a
chosen stage starts, then a fresh rescuer boot on the same disks reruns
it: it refuses with a code (`plan_changed`, `not_blank`, a `FailureCode`)
or finishes, and `judge.py` and `fsmeta.py` pass. 6 Alpine cases a cycle,
from the second run (decision 12).

Fixes that change what a failed restore leaves (partial files, temp names)
are restore-output changes: user items (§9). **Budget:** 20 slot-hours:
host faults 8, fault guest 12 (6 guest-hours).

### 4.5 S5: randomized disk layouts

BackShot2 draws seeded edits of a source dump within three rules (data fits,
the source's tools could make it, nothing restored needs editing) and runs
them at tier 0 (plan only) and tiers 1-2 (VM restores). OG2 uses it as is:

1. **Tier 0 over bs2's built sources** (bs2lib/sources.py `built()`); those
   with no family (BSD, illumos, Haiku, Redox, ZFS, md, multi-disk, LUKS1;
   sources.py:12-23) stay out: a family is a bs2lib edit and widens
   BackShot2. Dry runs chroot into a copy of the source's root
   (tier0.py:158-231); ~3,000 cases per host-hour (backshot2.md:198, an
   estimate). Oracle: tier 0's verdicts (tier0.py:12-22), the invariants.
2. **Every other corpus dump** plan-only: the `layout` target and og2's
   seeded JSON edits through `holt/tests/bs2_plan.rs` jobs, no dry run.
   Oracle: a coded exit 3 or 4, or an exit-0 plan with the invariants.
3. **Outside the rules**: one rule broken on purpose (data does not fit, a
   sector size the tools cannot make, names with `"`, `'`, `$(`, newline or
   0xFF, a duplicate UUID, an LV larger than its VG): a coded exit 3 or 4;
   exit 0 or 101 is a finding.
4. **Tier 1 on the Alpine sources** (~60 cases per host-hour, 3 guests).

Cases are BackShot2 cases (`"generator": "og2-N"`) in `testvm/og2/cases/`,
replayed and shrunk with bs2lib (backshot2.md:222-235), `BS2_NO_LEDGER=1`.
**Budget:** 14 slot-hours: tier 0 and plan-only 6 (1.5 host-hours at 4
slots, ≈4,500 tier-0 cases), tier 1 8 (4 guest-hours, ≈80 cases).

### 4.6 S6: sanitizers, Miri, race detector, mutation testing

| Tool | Runs on | Host | Finding |
|---|---|---|---|
| ASan (+LSan) | every Rust fuzz target (cargo-fuzz default); rustic_core's restore, osattrs and sparse tests with `-Zsanitizer=address -Zbuild-std` | nightly hosts; the `-Zbuild-std` builds on chopin and cinqcent only (§8.5) | any report |
| TSan | rustic_core's restore tests (parallel files writer) | chopin, cinqcent | any report |
| Miri | rustic_core's malformed-input and sparse-map tests, pure Rust (as ForkAudit1 F2); holt's recovery.rs tests only (its `write_volatile` wipe, recovery.rs:65, is holt's one `unsafe` that is not a syscall: its parsers have none, and atimesback.rs:277, unflag.rs:270, settle.rs:70, zfsmount.rs:134 are FFI Miri cannot run). Not zstd's C code | chopin (and cinqcent if it has miri) | any UB |
| `go test -race` | restic fork: `internal/restorer`, `internal/fs`, `internal/archiver` | any host with gcc *(unverified)*: `-race` needs cgo | any report |
| cargo-mutants | slices below | build hosts, `cargo +1.94.1` | a missed mutant = `weak-test` |

**Mutation slices.** cargo-mutants runs the tests once per mutant, so a
slice is one file with its own module's test filter (*syntax checked in
OG2-10*), `--timeout-multiplier 2`, `--jobs 2` and `--shard k/n` sized
to one 60-min job (2 slot-hours; 3 shards a cycle). holt: the 28 restriction-lint parser files, `luksfetch.rs`,
`load/sizes.rs`, `load/readback.rs`, `load/fit.rs` (5,492 lines, shards).
rustic_core: `osattrs/linux.rs`, `xattr.rs`, `sparse/*`, `restore/*`,
`local_destination/bko.rs`; files built only off Linux are excluded (all
their mutants show as missed). At a minute's build and seconds of tests, a
slot-hour takes 40-60 mutants *(estimate)*, 250-350 a cycle; OG2-10
counts them per slice (`cargo mutants --list`). A slice reruns only when
its files change. `--reserve 3 3` (copies and target dir in RAM).

**Weak tests.** The fixer writes a test that kills the mutant, never a code
change. `og2 check-weak COMMIT` enforces it: only `tests/` files, lines in
`#[cfg(test)]` modules, `_test.go` files and `mutants-skip.tsv`; anything
else goes back to the fixer. An equivalent mutant goes to
`mutants-skip.tsv` with a one-line proof, and any new line there sends the
commit to the High review (§8.3). holt/src module tests re-key every holt
cell (§2.5): weak-test commits are batched, one a cycle. No Go mutation
tool in the first run (decision 10).

Budget: 10 slot-hours: mutants 6, sanitizers, Miri and race 4.

## 5. Findings: store, dedup, minimization, regression tests

### 5.1 Where things live

| Thing | Where | Kept |
|---|---|---|
| Live fuzz corpus | host `/mnt/bko-ram/og2-RUN-JOB/corpus` | the job's life |
| Merged corpus per target | host `/bkoscratch/og2/corpus/TARGET/` (cmin'd, cap 200 MiB a target); master copy on the controller `~/backotter-work/og2/corpus/`, pushed back to a host before its job when newer | always (infra) |
| Raw findings of a job | host `/bkoscratch/og2/runs/RUN/JOB/` (crash files, case files, logs, fsmeta records, serial logs) | 7 days; 14 if a finding |
| Findings index | controller `~/backotter-work/og2/findings.jsonl` (append-only) and `findings/SIG/` (minimized input, replay command, first log excerpt) | always |
| Plant proofs | controller `~/backotter-work/og2/prove/`, `proofs.jsonl` (§10) | always |
| Regression inputs | in the repo: `holt/tests/fixtures/og2/TARGET/SIG.bin`, `testvm/og2/cases/SIG.case`, `testvm/og2/fuzz/restic/regress/`, rustic_core test data | committed |
| Notes | `~/backotter-work/og2-LABEL/{NOTES.md,out/,REPORT.md}` | as OtterGrind1 |

janitor rows (OG2-2, Phase 2), above the general rules:

```
/bkoscratch/og2/corpus	infra	-	keep	-	*	og2's merged fuzz corpora
/bkoscratch/og2/runs/*/*	record	days=7,fails	archive-then-delete	results	*	an og2 job's kept dir
/bkoscratch/og2/plant-*	leftover	hours=12	delete	-	*	og2 prove's throwaway copies
/bkoscratch/og2/src/*	cache	days=14	delete	-	*	og2's fork trees (git archive)
/bkoscratch/og2/warm/*	cache	days=14	delete	-	*	og2's warm cargo target dirs and GOCACHE
/bkoscratch/og2/vendor/*	cache	days=30	delete	-	*	og2's vendored crates, one dir per lockfile
/bkoscratch/og2/cache/*	cache	days=30	delete	-	*	og2's GOMODCACHE
{HOME}/backotter-work/og2-wt	infra	-	keep	-	*	OG2_WT, the cycle's frozen copy
```

`fails` means a BackShot2 case today (janitor-rules.tsv:7-9, :65); OG2-2
teaches janitor og2's open-finding marker.

### 5.2 Signatures and dedup

A finding's signature `SIG` is a 16-hex sha256 of:

| Kind | Signature inputs |
|---|---|
| crash (panic, abort, ASan, OOM, timeout) | class (panic/oom/timeout/asan-KIND), the panic message with numbers and addresses replaced by `N`, the top 3 frames inside our crates (`file::fn`, no line numbers). Not the source or target: S1 and S5 hitting one panic share a SIG; the sources are recorded on it |
| oracle (round trip, differential, invariant) | property or oracle id, the first differing field's path pattern (indices replaced), the value class (empty, max, negative, non-UTF-8, ...), the module the oracle names |
| fault | fault kind, tool, operation, outcome class (`silent-wrong`, `repo-broken`, `uncoded-failure`, `rerestore-differs`), the tool's error class, the first differing entry's kind and fsmeta kind |
| guest/tree | OS, fs, tool direction, fsmeta kind, entry kind (file, dir, link, fifo, dev), attribute name or namespace (`user.*`, `system.posix_acl_access`, an NFSv4 flag), value class |
| layout | tier, failing check id, edit ops in the shrunk case (sorted) |
| weak-test | file, function, mutation operator |
| UB/race | tool, report kind, top 3 own frames |

A known SIG is counted, not reported; an open SIG seen again adds a count
and an example. A fixed SIG seen again first replays its own minimized case
on the head: fails, `regressed` (S1); passes, a new SIG (`SIG.2`).

### 5.3 Minimization

Minimization is a host job class (§8.5) in the window after the finding;
Collect on the controller only indexes and dedups.

| Finding | Minimizer | Cap |
|---|---|---|
| Rust fuzz crash | `cargo fuzz tmin` | 20 min |
| Go fuzz crash | og2's byte-level delta pass over `go test -run` | 20 min |
| Property and host tree cases | bs2lib/shrink.py's shape: drop halves, then singles, while the same SIG fails; then numbers halfway back to a plain default | 30 min |
| Host fault cases | drop faults; move the kill time or bad range halfway toward "no fault" while the outcome class holds | 1 h |
| Guest tree, fault-guest and tier-1 cases | as above, one VM per candidate, in 60-min jobs that resume from the last smaller case | 2 guest-hours |
| Layout cases | `bs2 shrink`'s logic as a library, `BS2_NO_LEDGER=1` | as its tier |

Every minimized case is replayed 3 times; under 3/3 it is `flaky` and still
gets a fix. Over its cap or not reached in the next window: `unminimized`,
and the fixer starts from the raw case.

### 5.4 Into a failing regression test, and who runs it

`og2 regress SIG` writes the test, checks it fails on the head, and hands
it to the fixer. `og2 replay`, a host job class opening each window, runs
what no Test2 layer runs.

| Finding in | Test goes to | Runs each cycle by | Re-keys |
|---|---|---|---|
| holt pub parser | `holt/tests/og2_regress.rs`, one `#[test]` per SIG reading `holt/tests/fixtures/og2/TARGET/SIG.bin` | gate:holt when due; the fixer's `holt-warm test` | gate:holt only |
| holt `pub(crate)` parser | the module's `#[cfg(test)] mod tests`, in the fix commit | gate:holt; `holt-warm test` | every holt cell (with its fix) |
| holt `load` (layout target) | `holt/tests/og2_regress.rs` through `tests/common/mod.rs:92 plan()` | gate:holt | gate:holt only |
| any fuzz target | the minimized input as a fixture | `og2 replay`: og2-targets' `replay` bin over every fixture, on stable | nothing |
| rescue | `rescue/tests/og2_regress.rs` | `og2 replay`: `cargo test --locked --offline --test og2_regress` in rescue on one build host (no gate layer runs rescue, §2.30; Open 6) | nothing |
| rustic_core | a `#[cfg(test)]` test in the fork file, input as a byte literal (main machine, §12) | fork:rustic_core when due; `og2 replay` by name in a fork copy | fork test only; bin when a round is rebuilt |
| restic | never in the fork: an overlay `_test.go` and testdata in `testvm/og2/fuzz/restic/regress/`; the fix is a user item with the minimized input and that test as a patch | `og2 replay` in a copy of the fork tree | nothing |
| tree, fault, layout case | `testvm/og2/cases/SIG.case` | `og2 replay`: in-process and host kinds every cycle; VM kinds within the freeze's budget (§8.4) | nothing |
| UB or race | the test or fixture that showed it | `og2 replay` under its tool (ASan, TSan, Miri, `-race`) on a host that has it | nothing |
| weak-test | wherever the module's tests are; the mutant must die (`cargo mutants --file F --re FN`) | as the row of its crate | as the row of its crate |

D9 is not edited: a device parser's crash input is an `og2_regress.rs`
fixture, not a D9 sample (decision 5). After an OtterGrind2, rescue tests
and og2 cases run only by `og2 replay`, until Open 6.

## 6. Integration with Test2

A new t2 family (word OtterGrind2Test, as ImgTest2) would touch ~12 t2lib
modules (FAMILIES, words, keys spec, plan, run, a runner, rows, report,
bko, batch, classes.json, estimates; a survey), each re-keying
gate:selftest, and a fuzz job has no stable cell for t2's PASS/FAIL key. A
sidecar CLI, as BackShot2 (bs2lib/ledger.py), needs one FAMILIES line
(__init__.py:40, re-keys gate:selftest only, §2.6).

**Recommendation: the sidecar** (decision 4). og2 writes one `og2` row per
source and target per cycle (`og2:SOURCE/TARGET`; PASS: budget ran, nothing
new; FAIL: a new signature; HARNESS: the job broke) on the controller into
`MAC_ROOT/ledger/mac.jsonl` by t2's ledger writer, only from the workflow
or a named `og2 grind`. Key inputs: `harness` (og2lib, og2-host, targets,
overlay), `bin` (holt code digest, fork commits), `host` (toolchains).
`merge-controller-state` carries them. Test2 stays the net, started first
each cycle; in-tree tests reach it by `gate:holt` and `fork:*` (§2.30),
the rest by `og2 replay` (§5.4).

**Re-keying** (CLAUDE.md:37-38): a commit under `holt/src` or
`holt/Cargo.toml` makes every holt cell due, so `src` tests ride with their
fix and weak-test commits are batched; the overlay is never committed. The
FAMILIES line and og2's self-test re-key gate:selftest only. og2 never
edits `cmp-run.sh`, `fsmeta.py`, `judge.py`, `hosts.json`,
`stic/limits.json`, bs2lib or `testvm/compare/*`; an oracle that needs a
change there gets its own commit naming the cells it makes due, or a user
item. Fork fixes change `bin` only when a round is built (freeze, main).

## 7. Hosts, toolchains, installs

### 7.1 Grind lanes

`cmp-run.sh` holds a reservation for its whole job and never pre-empts
(§2.24); `nice` only touches CPU. So the grind gets **lanes**: `og2
dispatch` counts its own live jobs per host and never starts one past the
host's lane. A lane is narrow while the net is live (any `.lock-*.json`
family lock of this controller held, or a batch beacon on the host) and
wide while it is idle:

| Host | Ceiling D / M, sum (GiB, §2.25) | Net live: slots, GiB (D) | Net idle: slots, GiB (D) | Does |
|---|---|---|---|---|
| chopin | 29.0 / 23.2, 52.2 | 2, 7 (≤ 2) | 8, 24 (≤ 8) | S1, S6 Miri, ASan, TSan, mutants, S2 host properties; no guests at peak (weakest cooler, batch.md:30-31) |
| cinqcent | 29.0 / 23.1, 52.1 | 2, 7 (≤ 2) | 8, 24 (≤ 8) | S1, S6 ASan/TSan, S2 P8/P9, S4, S5, guests |
| copland, czerny, clementi | 9.0 / 13.1, 22.1 | 0 | 4, 10 (≤ 3) | S1, S2, S3, S4, S5, mutants; clementi named with `--hosts` everywhere (CLAUDE.md:94-96) |
| cage | 9.0 / 12.1, 21.1 | 0 | 4, 10 (≤ 3) | as copland |
| choubox | 3.0 / 7.0 | 0 | 0 | Test2 only (no build role, CLAUDE.md:59-61) |
| bigfoot | none | 0 | 0 | controller only, after Open 5 (CLAUDE.md:72-76) |

Farm-wide: 4 slots with the net live, 32 idle; slots and GiB bind
whichever first. Test2 wins with the tools as they are:

- **Small hosts: no grind while the net is live.** t2's small class
  budgets their whole 9 GiB disk and 12.1 GiB pool (hosts.json notes).
- **The net starts first.** Start launches the due t2 words, then
  `og2 dispatch --after-net 20m` waits until each t2 run has its first
  host job (or 20 min): t2's reservations are first in line.
- **Short jobs.** Grind walls are at most 60 min. When the net goes live
  mid-window (a Classify rerun), dispatch refills only the narrow lane, so
  by the line's rule (§2.24) a t2 reservation waits at most
  `BACKFILL_MAX` (30 min) plus one grind wall.
- **Waiting grind jobs leave.** Each og2 `--reserve` has
  `CMP_RESERVE_STOP=JOB/stop`; when the net goes live, dispatch touches it
  for waiting jobs above the narrow lane (exit 75, re-queued).
- The big hosts' narrow lane is 7 of 52 GiB (a guest job or two fuzz
  jobs); if the smoke sees a t2 cell wait on it (criterion 4), it drops to 0.

### 7.2 Toolchains

Every og2 Rust build sets `RUSTUP_TOOLCHAIN`, never a host's default
(1.85.1 on all but chopin, §2.18): 1.94.1 for og2-targets, the forks and
cargo-mutants (≥ 1.91.0, §2.15), holt via holt-warm's pin;
`nightly-2026-10-31` (§2.16) for cargo-fuzz, sanitizers and Miri, recorded
on each finding. Go 1.26.10; `-race` needs cgo and gcc.

### 7.3 Install steps (user-approved, after OtterGrind1 releases the claim)

The user approves the list; then one host at a time, no t2 run live on it:

1. `rustup toolchain install nightly-2026-10-31 --profile minimal -c rust-src,miri,llvm-tools`
   on copland, cage, czerny, clementi; `rustup component add miri rust-src
   --toolchain nightly-2026-10-31` on chopin and cinqcent where missing.
2. `cargo +1.94.1 install --locked cargo-fuzz@VER cargo-mutants@VER` into
   `~m/.cargo/bin` on the build hosts (fetches from crates.io).
3. `sudo apt-get install -y gcc` where `go test -race` cannot link.
4. One fetch on Chopin: `cargo vendor` per og2 workspace into
   `/bkoscratch/og2/vendor/WS-LOCKSHA`, `go mod download` (restic fork,
   og2-plant) into `/bkoscratch/og2/cache/gomod`, rsynced to the grind
   hosts. Builds then run `--offline` (a job writes the source replacement
   into its build dir's `.cargo/config.toml`), Go with `GOFLAGS=-mod=mod
   -modcacherw GOPROXY=off`. A lockfile change (a fork rebase) needs a new
   fetch: a user item. Fork trees reach hosts as `git archive` into
   `/bkoscratch/og2/src/NAME-COMMIT`, as fork-tests.sh ships its own
   (§2.29), never in its dirs.
5. The fault guest, booted once `--ram`: `modprobe dm_flakey`, `dmsetup
   targets` (error, flakey), `lvm version`, `mdadm --version`, `python3`.
6. Ports 3600-3619 unused on every grind host (`ss -ltn`); a HOSTS.md line.

`testvm/og2/host-check` (read-only) prints all of the above per host, plus
`sudo -n true` and `/mnt/bko-ram` size; a host gets only the sources its
check passed.

### 7.4 Dependencies without breaking the policy

- holt and rescue keep `[dependencies]` and `[dev-dependencies]` empty (a
  dev-dependency breaks `cargo test --offline`); og2-targets has none.
- The fuzz workspaces are their own, never in holt's or rescue's build,
  `stick/` or `make-img.sh`, never shipped. `ours` adds only libfuzzer-sys;
  `rustic_core`'s Cargo.lock starts as the fork's and cargo adds only
  libfuzzer-sys, so shared crates keep rustic-bko's versions (self-test
  diffs them). The overlay goes to copies only (§4.1).

## 8. The loop

### 8.1 Reused

Unchanged: `farm-claim` (purpose `OtterGrind2 LABEL until HARD_STOP`),
`t2-detached.py`, `t2-wait.sh` (any `PID FAMILY LOG` pidfile: og2 dispatch
goes in with family `og2`), `run-after.sh`, `merge-controller-state`,
`wfwatch.sh`, the usage guard, review and refix, the Close, Freeze and
Report shape, the notes dir, stop, pause and resume (docs/ottergrind1.md:282-296).
Adapted: the stop and cutoff TERM match family `og2` to
`~/backotter-work/og2/.lock-dispatch.json`; the fixer RULES block gets an
OG2 variant naming OtterGrind2, allowing og2's bs2lib use
(`BS2_NO_LEDGER=1`, no bs2 word) and carrying §12.

### 8.2 New or changed

| Piece | Change |
|---|---|
| `testvm/ottergrind/ottergrind2.js` | a copy of ottergrind1.js's skeleton with the phases below and OG2's args; shared helpers stay duplicated (no edit to ottergrind1.js while OG1 may run) |
| `testvm/ottergrind/preflight` | `--og2` (Phase 2): og2's controller dirs, `host-check` results not older than 7 days, no `OG2-PLANT` or `OG2-OVERLAY` in holt/, rescue/ or the forks' `backotter` heads |
| `testvm/og2/og2` | `dispatch`, `status`, `stop`, `collect`, `dedup`, `regress`, `replay`, `check-weak`, `prove`, `grind`, `merge-findings`, `self-test`; host job classes `fuzz`, `prop`, `guest`, `fault`, `layout`, `san`, `mutants`, `minimize`, `replay`, `build` |
| `docs/ottergrind2.md` | the procedure, as docs/ottergrind1.md, with OG2's inputs table, §12 and §8.8 |
| CLS schema | adds kinds `weak-test`, `output-change`, `known`, `regressed`, `unminimized`, `user-fork` (restic); adds `sig` and `source` |
| FIX schema | adds `regress_test` (path of the failing test written first) and `sig` |

### 8.3 Phases

1. **Guard.** `farm-claim take`; refused: stop, nothing started.
2. **Prove** (first cycle of a launch). `og2 prove --canary`: two plants
   (§10), rotated per launch, each found within budget; a miss stops the
   run before any grind (the harness rotted).
3. **Cycles**, `c` from `start`:
   - **Start** (light): OtterGrind1's Start (claim, locks, beacons, merge on
     a branch, `loop-wt`, sync and reproject, the due t2 words detached),
     then `og2 dispatch c --wall W --hosts GRIND_HOSTS --after-net 20m`,
     detached, pid in `cN.pids` with family `og2`. The window opens with
     `replay` and `minimize` jobs (§5.3, §5.4).
   - **Wait**: scripted waiters on `cN.pids`, as OtterGrind1.
   - **Collect** (script, controller): `og2 collect && og2 dedup` writes
     `out/cN-findings.tsv`, a line per new or regressed SIG.
   - **Classify** (light): t2's non-PASS rows as OtterGrind1; og2 findings
     as bug, weak-test, flake, harness, upstream, infra, output-change,
     user-fork, unminimized or known.
   - **Triage** (background): a High fixer per SIG group: `og2 regress SIG`
     first, root cause, smallest fix, local checks only (`holt-warm test
     CLAIM-og2-SIG8`, a tag per fixer, CLAUDE.md:133, holt-warm:26;
     `og2 replay SIG`; fork unit tests on one host); commit; no farm rerun.
     weak-test: the test only, then `og2 check-weak`. output-change and
     user-fork (restic): no code change, a user item (§9, §12).
   - **Review** (High, read-only) when a commit touches non-test holt/src,
     fork code or restore output, or adds a `mutants-skip.tsv` line; S1/S2
     go to a refixer.
4. **Close**: as OtterGrind1, plus the corpus merge and a per-source table.
5. **Freeze**: one frozen head; BkoTest2All as OtterGrind1, and
   `og2 replay --all` in the narrow lanes beside it (§8.4). No grind.
6. **Report**: OtterGrind1's, plus per source slot-hours, targets, coverage
   end points, SIGs found, fixed and open, known-site counts, user items,
   weak tests, proofs. `smoke: true` skips the freeze.

### 8.4 Cycle length, cutoff, freeze math

- **Cycle** 12 h (`cycle_hours`, decision 6): grind window `W` = 10 h,
  1 h collect, then classify. A job's wall is `min(60 min, its source's
  share left, cutoff - now - 30 min)`: no grind past the cutoff.
- **Cutoff** = report_by - 13 h: freeze 8-9 h (BkoTest2All,
  docs/ottergrind1.md:20-29; og2 replay inside it), report 2 h, the last
  collect and classify 1 h. **Hard stop** = report_by + 30 min.
- **Freeze replay.** In-process and host kinds all. VM kinds in the big
  hosts' narrow lanes, 4 slots for at most 6 h, done by report_by - 2 h:
  12 guest-hours, ≈36 cases at 20 min; SIGs open or fixed this run first,
  then the longest unreplayed; the report lists those left out.
- **Example**: "until Sunday 16:00" (+0100) said Tue 2026-12-15: report_by
  `2026-12-20T15:00:00Z`, cutoff `2026-12-20T02:00:00Z`, hard stop
  `2026-12-20T15:30:00Z`; a launch Tue 14:00Z gives 108 h, 9 cycles,
  ≈1,350 grind slot-hours.

### 8.5 Budgets per source per cycle (10 h window, ≈150 slot-hours)

Planning figure: the net live 6 of the 10 hours, 6 × 4 + 4 × 32 = 152
slot-hours; Collect records what the lanes really gave.

| Source | Slot-hours | Share | Notes |
|---|---|---|---|
| S1 fuzz | 56 | 37 % | holt 34, forks 14, rescue 8 |
| S2 properties | 20 | 13 % | P8/P9 11, P7 5, others 4 |
| S3 guest trees | 18 | 12 % | 9 guest-hours |
| S4 faults | 20 | 13 % | host 8, fault guest 12; load kills 6 cases from the second run |
| S5 layouts | 14 | 9 % | tier 0 and plan-only 6, tier 1 8 |
| S6 sanitizers, Miri, race, mutants | 10 | 7 % | one mutant shard |
| replay and minimize | 12 | 8 % | §5.3, §5.4 |

Rebalance (default on): a source with nothing new for 3 cycles gives half
its share to the one with the most new SIGs, never below 25 % of its own.

**Reservations.** fuzz `0.5 2.5`; Go fuzz `2 2.5` (GOCACHE copied to RAM,
so its fuzz cache stays off the SSD); property and host fault `3 2`;
mutants `3 3`; a guest job `2 4.5` (2 slots).

**Wear.** Live work is in RAM. Builds go to warm dirs on the SSD
(`/bkoscratch/og2/warm/WS-TOOLCHAIN`), rebuilt only when inputs move;
rustic_core's `-Zbuild-std` ASan builds (several GB) only on chopin and
cinqcent. og2's budget: 12 GB of SSD writes per host per day by `og2:`
tags (t2's 50 GB is shared, §2.19); past it no `build` or fault job on the
host that day, past 15 GB no og2 job. OG2-1 sizes the warm dirs; the smoke
builds every kind once (criterion 4).

### 8.6 Workflow args (beyond OtterGrind1's)

`cycle_hours` 12, `grind_hours` 10, `grind_hosts` (the six build hosts),
`lanes`, `budgets` (§7.1, §8.5 as JSON), `sources`, `nightly`, `og2_root`
(`WORK/og2`), `canary_plants` 2, `load_kill_cases` (0 in the first run),
`smoke` (false); `branch` stays `main` until Open 5.

### 8.7 Two controllers

As OtterGrind1 (CLAUDE.md:108-139). The Mac commits on main and may make
§12's rustic_core and rustic commits. Bigfoot runs OtterGrind2 only after
Open 5; then it pushes only its branch, makes no fork commits (fork findings
go to the report as patches in `NOTES_DIR/out/`), and runs nothing itself.
`og2 merge-findings DIR` unions the per-controller `findings.jsonl` by
signature, with the user's OK.

### 8.8 By hand

Without the Workflow tool a session runs the same steps: `farm-claim take`;
`og2 prove --canary`; the due t2 words detached (docs/ottergrind1.md:183-194);
`og2 grind CYCLE --wall W --hosts H` (dispatch, wait, collect, dedup;
detached, pid in `cN.pids`); `t2-wait.sh`; classify from
`out/cN-findings.tsv` and t2's rows; a High subagent per SIG group with the
OG2 RULES text; review as §8.3; `farm-claim refresh` throughout; then Close,
Freeze and Report by hand.

## 9. Restore fidelity

| Finding | What the loop may do |
|---|---|
| A parser panics or hangs on hostile input | fix: Err instead of panic. Dump output for that input changes from a crash to a refusal; no restore output changes |
| A debug-only overflow in size arithmetic | known (H2-03, filtered and counted in the targets, §4.1) or a new user item: making it checked changes release output |
| `silent-wrong` restore, parity or round-trip loss (the restore drops or changes metadata the source had) | a fix that makes the restore keep what the source had is the purpose of the code, but it still changes restore output: the user approves it with an fsmeta/judge comparison (CLAUDE.md:27-28), unless its id is in `approved_output_changes`. Until then: the failing test is committed `#[ignore]`d with the SIG, the fix goes to the report as a patch |
| What a failed restore leaves behind (partial files, temp names) | user item, always |
| Hardening of bko-holt's own files (state, logs, keys) | allowed: it is not restore output (CLAUDE.md:26-27) |
| A fault finding whose fix would change what a successful restore writes | user item |
| Anything in restic | user item, always: no restic commit (§12) |
| A weak test | a test only (`og2 check-weak`) |

The reviewer checks each fix against this table and the P8 replay set's
fsmeta before and after (no new difference).

## 10. Planted bugs: every harness must find one before it counts

A plant is a patch `testvm/og2/plants/NAME.diff` plus `NAME.json`
(`repo, harness, target, budget_slot_min, expect`); each patch adds the
marker `OG2-PLANT`. `og2 prove NAME` makes a throwaway copy in
`/bkoscratch/og2/plant-NAME` (holt: rsync of og2-wt; a fork: `git archive`
of its `backotter` head, never a clone, branch or commit), applies the
overlay and the patch, builds with version suffix `+og2plant`, runs the
harness with the plant's budget, passes when a finding matches `expect`,
records it in `~/backotter-work/og2/proofs.jsonl` (never the t2 ledger),
and deletes the copy.

Plants stay out of the loop's books: prove keeps its own store
(`~/backotter-work/og2/prove/RUN/`); a `+og2plant` SIG never reaches
`findings.jsonl`, `known.tsv`, Classify, a fixer or a ledger row; `og2
regress` on a plant writes only into the plant copy. Plants stay out of
committed code: no `cfg` or env switch in holt or the forks (dead code in
shipped sources, holt re-keyed), as for the overlay; the guards of §4.1
refuse a leaked `OG2-PLANT`. Each plant is dry-run against its tool in its
build step before OG2-13.

| Harness | Plant | Found by |
|---|---|---|
| S1 holt `parttable` | `read_gpt` accepts a GPT entry size of 127 and slices `entries[i*sz..i*sz+128]` (off by one) | panic, out of range |
| S1 holt `json` | the depth check removed (json.rs:541; `MAX_DEPTH` is :483); `-max_len` 1 MiB | stack overflow (crash) |
| S1 holt `probe` (differential) | FileSource `read_at` returns a short read at end of file without zero fill | Mem vs File result differs |
| S1 KNOWN survival | the probe plant above, run with seeds that hit two KNOWN sites | the job runs its whole wall, `known-hits.tsv` counts both, the FileSource plant is still found |
| S1 holt `layout` | `shell_quote` leaves a `'` unescaped when the name ends with it | quoting invariant |
| S1 holt `text` | `parse_mountinfo` reads the byte after a `\\` octal escape without a length check | panic |
| S1 overlay | `blockdev::parse_udev` (`pub(crate)`) reads the first byte of an `S:` value without checking it is there | panic (proves the overlay reaches `pub(crate)`) |
| S1 rescue | `Clean::text` passes ESC through when followed by `]` | rescue oracle (no ESC) |
| S1 rustic_core | `illumos_acl::split_sid` reverts to the G5 bug (`"S-1"` → `("S", 1)`) | round-trip oracle |
| S1 restic (Go) | `data/node_attrs.go` accessor indexes `b[0]` before the length check | Go fuzz panic |
| S2 P1 | the JSON printer writes U+007F unescaped and the parser rejects it | round trip |
| S2 P2 | `unbase64` drops the last byte when padding is `=` | round trip |
| S2 P3 | `shell_quote` (as S1 `layout`'s plant) | `sh` prints a different string |
| S2 P4 | `udev_encode` leaves a space unescaped | round trip |
| S2 P5 | `tz` rule: the last-week (`M.m.5.d`) transition one week early | differs from glibc |
| S2 P6 | `writetable` computes the GPT entry-array CRC over 127 entries | `sgdisk -p` reports a CRC error |
| S2 P7 | ext probe reads the label one byte short | differential vs blkid |
| S2 P8 | rustic_core `set_xattrs_with` (local_destination/bko.rs:121) skips an xattr whose value is empty | fsmeta xattr diff + parity |
| S2 P9 | restic fork restores a negative mtime's nanoseconds with the wrong sign | fsmeta mtime diff |
| S3 FreeBSD | rustic_core `freebsd_acl` drops the NFSv4 `inherit_only` flag on restore (native build in a throwaway build guest) | rt_nodes / getfacl diff |
| S4 ENOSPC | restic restorer ignores a short write's error and exits 0 | `silent-wrong` |
| S4 kill | rustic_core writes the index file before it writes the pack it names | `rustic check` fails after a kill between the two |
| S4 power cut | the kill plant above, under a power cut in the fault guest | check fails after the reboot |
| S4 EIO | restic `file_saver` treats a read error as EOF, stores a short file, exits 0 | rule 6: exit 0 with a fault-list file in the set |
| S4 load kill | `load` marks the restore stage done before the archiver exits | rerun skips restore; judge/fsmeta diff |
| S5 tier 0 | `load`'s plan rounds an unaligned partition start down to 1 MiB | tier-0 dry-run read-back mismatch |
| S5 tier 1 | the format stage leaves out the planned ext4 `-b` block size (Alpine sources' ext4 geometry edits) | `readback_failed` or `judge.py --expect` diff |
| S6 ASan, Miri | in a rustic_core copy, the hole reader reads one element past a boxed slice with `get_unchecked` (pure Rust, past the allocation) | ASan heap-buffer-overflow; Miri out-of-bounds |
| S6 TSan | in a rustic_core copy, the restore budget counter in a `static` `UnsafeCell<u64>` wrapper with `unsafe impl Sync`, bumped by the writer threads without sync (edition 2024 rejects `static mut` references) | TSan data race |
| S6 race | restic restorer's files-writer map access without its mutex | `go test -race` |
| S6 mutants | in a holt copy, luksfetch.rs's tests that pass a wrong size or hash deleted; slice filter `luksfetch::` | mutant "replace `check_bytes` -> `Option<String>` with `None`" missed |
| S6 weak-commit | a fixer commit that also changes a non-test line | `og2 check-weak` refuses it |
| og2 dedup | two plant crash inputs reaching the same panic by different paths | one signature, count 2 |

A harness counts only after its plant is found on the farm (OG2-13); one
not found within 4 times its budget is a harness bug, fixed first.

## 11. Non-interactive

- restic-bko and rustic-bko get `--password-file` (a test key in the job
  dir); LUKS layouts use key files, as ht1.sh does. A job that needs a
  console uses `console-boot.py` and goes first (CLAUDE.md:105-106).
- Root by `sudo -n` only, else HARNESS (§2.20). ssh with `BatchMode=yes`,
  `timeout` around ssh to slirp guests (CLAUDE.md:79-80).
- No install or fetch in the loop; builds are `--offline` (§7.3). No agent
  asks the user anything; user items go to NOTES.md and REPORT.md.
- **Stop.** TERM to `og2 dispatch`'s controller pid, proven by
  `~/backotter-work/og2/.lock-dispatch.json`, as for t2. Dispatch touches
  `/bkoscratch/og2/runs/RUN/stop` on every host and exits once its jobs
  end (at most 10 min). Each `og2-host` polls its job's and the run's stop
  files every 30 s and ends only the pids it recorded in `JOB/pids`:
  fuzzers SIGINT, then SIGKILL after 30 s; guests QMP `quit`; root children
  by `sudo -n kill` of their recorded pid. A waiting `--reserve` leaves the
  line by `CMP_RESERVE_STOP` (§2.24); every job ends itself at its wall
  + 10 min. Not `cmp-logs/TAG/stop`: it stops only queue workers.

## 12. Standing permissions and Never

Mirrors docs/ottergrind1.md:66-103. **Allowed without asking:**
- commits on the run's branch (main on the main machine), og2 files, cases
  and holt fixtures;
- on the main machine only, rustic_core and rustic commits on `backotter`
  (regression tests, and fixes when the bug is in rustic-bko): "backotter:
  ...", under `/tmp/bko-fork-commit.lock`, unit-tested on a host, never
  pushed, each a user item; after a rustic_core commit, `cargo update -p
  rustic_core` in rustic as its own commit (CLAUDE.md:31-32);
- `sudo -n` on grind hosts for loop images, their mounts and kills of its
  own tools' pids; `vm-run --ram` guests on ports 3600-3619; writing
  `/bkoscratch/og2/` and `/mnt/bko-ram/og2-*` under cmp-run.sh; plant
  builds in throwaway copies.

**Only when the user says so:** `git push` of main or the forks; promoting
holt-bin or bko-bin; rescue images; `vm-store push`; any bs2 word or
BackShot run; §7.3's installs and any new fetch; a guest's vm-update
(Open 1); restore-output changes (§9); edits to hosts.json, layers.json or
other digest inputs (§6); a branch flow on Bigfoot (Open 5).

**Never:** a commit to the restic fork, on any machine (restic findings go
to the report as user items, with the minimized input and the overlay
test); og2 harness code, shims or plant switches in committed holt, rescue
or fork sources; a dm table, md array, LVM VG or mount over a failing
device on a host's kernel; a signal to a pid og2 did not start and record;
a ledger row, finding or known SIG from a `+og2plant` build; anything in
docs/ottergrind1.md:83-103.

## 13. Decisions (each with a recommendation)

| # | Question | Recommend | Alternative |
|---|---|---|---|
| 1 | Dependencies | dependency-free og2-targets; separate fuzz workspaces (`ours`: `libfuzzer-sys` only; `rustic_core`: the fork's lockfile plus libfuzzer-sys), vendored, never in holt's, rescue's or a release build; private parsers through an overlay on copies, never a commit. This amends D9's "no dependencies" to "none in shipped crates" (§7.4) | in-house generators only (rescue's testkit style): no nightly, no coverage feedback, weaker |
| 2 | Nightly hosts | the same `nightly-2026-10-31` on all six build hosts (§7.3); Miri on Chopin and Cinqcent only | Chopin and Cinqcent only: S1 gets their 4-16 lane slots, not 4-32 |
| 3 | Fork fuzzing on BSD, illumos, Haiku guests | Linux only for coverage-guided fuzzing; guests get S3's trees; once per multi-day run the forks' malformed-input and unit tests run natively in each build guest (closes GP-06's "no automated per-OS layer", testvm/audit/rust/findings.tsv:820) | cargo-fuzz in the build guests (nightly + `-Zbuild-std` there, unproven) |
| 4 | t2 integration | sidecar CLI with `og2` rows (§6); `"og2"` in FAMILIES and og2's tests in the self-test with `tree:testvm/og2/tests/*.py` in gate:selftest's harness (re-keys gate:selftest once, then with each og2 test edit, as bs2's do) | a full t2 family (~12 modules) |
| 5 | D9 | keep as is; regressions in `holt/tests/og2_regress.rs` (unkeyed) | a `crash` sample kind in D9 (edits holt/src, re-keys holt) |
| 6 | Cycle length | 12 h (10 h grind) | 24 h: fewer fix rounds, deeper fuzzing |
| 7 | rescue in scope | yes, S1 only, 8 slot-hours a cycle; no Miri (FFI in term/ffi.rs) | out |
| 8 | Controller | the Mac for the first multi-day run, so rustic_core and rustic fixes land in the loop (CLAUDE.md:12-13) | Bigfoot, after Open 5, fork fixes as user items |
| 9 | Cycle 1 | no fresh BkoTest2All when an OtterGrind1 freeze passed on the same head within 3 days | always fresh (8-9 h) |
| 10 | Go mutation testing | not in the first run; cargo-mutants only | a Go tool (gremlins or go-mutesting, *unverified*) |
| 11 | haiku6\* guests | out (CLAUDE.md:70-71) | in, as `--ram` copies, if the user says so |
| 12 | `load` kills in VMs | 6 Alpine cases a cycle, from the second run (OG2-8b) | from the first run |
| 13 | bs2lib under og2's name | launching OtterGrind2 covers og2's own layout runs (family `og2`, `BS2_NO_LEDGER=1`, never a `bs2` row or word); OtterGrind1 needs the user for bs2 runs (docs/ottergrind1.md:78-81) | ask per run |
| 14 | Budgets | §8.5 with rebalancing on; lanes as §7.1 | fixed shares |

## 14. Open

Each with a recommendation; 1, 2, 5 and 6 need the user.

1. **The fault guest.** Which Debian 13 guest has dmsetup, dm_flakey,
   lvm2, mdadm and python3 (OG2-1 step 5)? If none, a vm-update adding them
   (Chopin publishes) is the user's call. Recommend: debian13-stack if it
   passes, else that vm-update; until then S4 runs without EIO, flaky and
   power cuts, and P7 without md and LVM.
2. **restic's `nvlistValues` and BSD ACL decoders** build only for their
   OS; fuzzing them on Linux needs a restic code move, and the loop makes no
   restic commits. Recommend: out of the first run; a user item.
3. Checked in the build, no user needed: the tools' exit codes for a clean
   failure and an unreadable source (OG2-8); Chopin's miri today (§2.16);
   how noisy `weak-refusal` is (a report count if it floods).
4. The lanes under real load: the smoke's cmp-run.sh waits and
   wear-report.py `--mem` say whether the big hosts' narrow lane costs t2
   anything (then 0) and how long the net is live (the 150 figure).
5. **Bigfoot's branch.** CLAUDE.md names only `og1/<YYYYMMDD>` branches for
   a second controller (CLAUDE.md:14-16, :50-52, :112-113, :127-132).
   Recommend: the user amends it to `og1/` or `og2/<YYYYMMDD>`; until then
   OtterGrind2 runs only on the Mac.
6. **Gate layers for og2's tests.** A `rescue` layer (`cargo test --locked
   --offline`, about 2 min) and an `og2:replay` layer (in-process kinds)
   would keep these tests running after OtterGrind2, but widen GateTest2
   and so SweepTest2 (CLAUDE.md:146-147). Recommend: both, by the user's
   word after the first run.

## 15. Tests for og2 itself

- `testvm/og2/tests/test_*.py`, stdlib unittest, no host: signatures,
  dedup, `regressed` vs new, budgets and rebalance floors, lanes (states,
  refill, stop files), cutoff and wall math (golden values shared with
  ottergrind2.js), janitor rows cover every og2 path, shrinkers, rows pass
  `ledger.validate`, plant and overlay guards, the plant store kept apart,
  `check-weak`, the inventory grep, placement over a fake host table
  (choubox and bigfoot none; small hosts none while the net is live;
  clementi only when named), the rustic_core fuzz lockfile vs the fork's.
- `node --check` of ottergrind2.js; a dry workflow run against
  `og2 dispatch --dry` and a fake t2.
- og2-targets: `cargo +1.94.1 test --offline` on the controller in a
  scratch copy with the overlay: every target body over its seeds.

## 16. Build steps

Each step: deliverable, proof, estimate (agent-days, High subagents for
code, CLAUDE.md:21-23). "Plant": §10's plant found within budget.

| Step | Deliverable | Proof | Est. |
|---|---|---|---|
| **OG2-1** | §7.3 installs, the one fetch, fork trees and caches on hosts, the fault-guest check, ports (user-approved, after OG1); `testvm/og2/host-check`; HOSTS.md lines | host-check green per grind host; `cargo +nightly-2026-10-31 fuzz --version`, `cargo miri --version` on Chopin; an offline build of each workspace on one host | 1 d |
| **OG2-2** | og2 skeleton: CLI, og2lib (jobs, lanes, dispatcher over pick-host and cmp-run.sh with stop files, og2-wt rsync and overlay, host runner, collect, findings store, signatures, dedup, ledger rows), self-tests; FAMILIES line and janitor rows written, committed in Phase 2 | §15 unit tests; `og2 dispatch --dry` plans a cycle under both lane states; dedup plant (two inputs, one SIG) | 3 d |
| **OG2-3** | plant framework: `og2 prove` on archive copies, its own store, plant and overlay guards in og2 and preflight `--og2`, proofs.jsonl | a test plant in a fake repo found and cleaned up; a leaked `OG2-PLANT` or `OG2-OVERLAY` is refused; a plant SIG never reaches findings.jsonl | 1 d |
| **OG2-4** | og2-targets and the `ours` workspace: ~22 holt and rescue targets, the holt and rescue overlays, inventory.tsv and its check, seeds from d9/corpus/fixtures, Mem/File differential, layout target with invariants, the known-panic hook (or `-fork` fallback), crash signature parsing, `cmin`/`tmin` wrappers, known.tsv | plants: GPT entry size, JSON depth, FileSource short read, KNOWN survival, shell_quote, mountinfo, overlay, rescue ESC | 3.5 d |
| **OG2-5** | fork fuzz: the `rustic_core` workspace and overlay, zstd-behind-encrypt and chunker differential, restic overlay `FuzzOg2*` files, round-trip oracles; no fork commit | plants: split_sid G5, node_attrs index | 2.5 d |
| **OG2-6** | S2: property targets P1-P5, host properties P6-P7 (files only, no root), tree generator and P8/P9 parity runner on loop images | plants: unbase64, ext label, empty xattr, negative mtime nsec | 3 d |
| **OG2-7** | S3: `og2-guest-rt.sh`, port claims, `og2-plant` per OS, per-OS capability tables and listing oracles | plant: FreeBSD inherit_only | 3 d |
| **OG2-8** | S4: faults.py; host kill, ENOSPC and torn; the fault guest runner (EIO, flaky, power cut; P7's md and LVM); rule 6 and the expected-outcome table; fault-accept.tsv; exit-code tables; cleanup | plants: ENOSPC swallow, index-first (kill and power cut), EIO-as-EOF; no loop device, mount or og2 QEMU left after 100 jobs | 4 d |
| **OG2-8b** | `og2-loadkill`: QMP kills of `load --commit` in a rescuer VM, rerun, judge and fsmeta | plant: restore marked done early | 1.5 d |
| **OG2-9** | S5: tier 0 over bs2's built sources, plan-only runs of the other dumps, rule-breaking edit set, tier 1 on Alpine sources, og2 cases and shrink through bs2lib | plants: unaligned start, ext4 `-b` dropped | 1.5 d |
| **OG2-10** | S6: ASan/TSan/Miri/race runners, report parsers into findings, cargo-mutants slices and shards (mutants counted per slice), `check-weak`, mutants-skip.tsv | plants: boxed-slice read, racy counter, race, luksfetch weak test, weak-commit | 2.5 d |
| **OG2-11** | `og2 regress` per finding kind (§5.4), `og2 replay` per kind and its freeze budget, minimize and replay host jobs, the fixer hand-off files | on two plant findings in plant copies: the written test fails with the plant and passes without; `og2 replay` runs every §5.4 kind once | 2 d |
| **OG2-12** | `ottergrind2.js` (lanes, smoke mode, OG2 RULES), `docs/ottergrind2.md` (with §12 and §8.8), preflight `--og2`, CLS/FIX schema changes | dry workflow run on a fake world; `node --check`; preflight self-test | 2.5 d |
| **OG2-13** | every plant proven on the farm, results in proofs.jsonl and NOTES | every row of §10 found within budget | 1 d (+≈14 farm h) |
| **OG2-14** | smoke run (§17) | §17's exit criteria | 0.5 d (+6 farm h) |
| **OG2-15** | first multi-day OtterGrind2 and its REPORT.md | the report's verdict | 1 d (+3 farm days) |

**Totals.** Build OG2-1..12 with 8b: 31 agent-days; proof, smoke and first
run 2.5. All: **≈33.5 agent-days**, plus ≈4 days of farm time.

## 17. Smoke run (OG2-14)

A 4-6 h workflow run (`smoke: true`, `max_cycles 1`, `cycle_hours 5`: no
freeze) holding the claim, before any multi-day run. Grind on cinqcent,
copland, clementi (named). Test2: `GateTest2 stale` and three named
HoltTest2 cells on those hosts, so the lanes switch. S1: 6 holt (one via
the overlay) and 2 rustic_core targets, 30 min each. S2: P8 on ext4 and
xfs, 1 h. S3: freebsd15, 10 trees. S4: 30 kill and ENOSPC cases on ext4,
10 EIO cases in the fault guest (if Open 1 has one). S5: 2,000 tier-0
cases on 10 sources, 5 tier-1 Alpine. S6: Miri on rustic_core's malformed
tests, `-race` on internal/restorer, a mutants shard of parttable.rs.
Every build kind once. Two canaries in Prove.

Exit criteria, all of them:

1. Both canaries found; every job ended within its wall + 10 min; at most 2
   HARNESS jobs, each explained.
2. Every finding has a SIG, a minimized input (or `unminimized`) and a 3/3
   replay, or is flagged flaky.
3. One finding (real, or a plant's in a scratch copy) went regress →
   failing test → fixer → passing test, end to end.
4. Under 6 GB of SSD writes per host by `og2:` tags, builds included; no
   swap rule tripped; no t2 cell waited more than 30 min on an og2
   reservation (cmp-run.sh's wait lines) or ran past 1.5 × its estimate.
5. No loop device, mount, og2 QEMU or `/mnt/bko-ram/og2-*` left; `janitor
   plan` shows no unclassified og2 path. A TERM to `og2 dispatch` mid-run
   ended every host job within 3 min.
6. The claim refreshed throughout and released; REPORT.md written.

## 18. Phases

1. **Build, no farm** (now, while OtterGrind1 holds it): OG2-3, 11, 12's
   new files and the code of OG2-2, 4..10; og2-targets tested on stable on
   the controller; fuzz wrappers written, not compiled. No ssh, t2,
   install or fetch. Files OtterGrind1 syncs and uses (t2lib FAMILIES,
   preflight, janitor-rules.tsv) wait for Phase 2.
2. **Prepare** (after OtterGrind1 releases the claim, user's OK): OG2-1
   and the one fetch; the FAMILIES, preflight and janitor commits; first
   wrapper builds on a nightly host.
3. **Prove**: OG2-13, milestone 1 harnesses first, then milestone 2.
4. **Smoke**: OG2-14; a failed criterion is fixed and the smoke rerun.
5. **Grind**: OG2-15, a 3-day OtterGrind2 on the Mac, then the report.

Milestone 1 (OG2-1, 2, 3, 4, 6, 8, 11, 12, then 13 and 14 on them; ≈21.5
agent-days) stands alone: holt and rescue fuzzing, properties, tree parity,
faults. Milestone 2 (OG2-5, 7, 8b, 9, 10, its proofs and a second smoke;
≈12) adds fork fuzzing, guests, load kills, layouts and S6.
