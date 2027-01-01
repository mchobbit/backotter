# Archiver comparisons and round trips

What restic, BackOtter's restic (restic-bko) and BackOtter's rustic
(rustic-bko) keep of a file's metadata, checked on the test guests that
`testvm/make-*.sh` make, on the KVM test hosts.

Both forks keep their upstream's defaults (atime stored as the mtime;
rustic-bko maps owners by name), so every script here, like BackOtter
itself, runs them with BackOtter's flags: `restic-bko backup --with-atime`,
`rustic-bko backup --set-atime yes`, `rustic-bko restore --numeric-id`
(`docs/design/archiver-flags.md`).  Stock restic and the older builds that
`fs_roundtrip.py`, `compare.py` and `sparse-rt.sh` run beside them get only
flags they accept.  A node's mode of 0 is the same whether written
(`"mode": 0`, rustic-bko) or left out (restic): `rt_nodes` and
`fs_roundtrip.py` compare them so.

## Scripts

Here, in `testvm/compare/`:

| Script | What it does |
|---|---|
| `compare.py` | Back up and restore a Linux guest's whole disk with each tool, and compare (see its header); beside other sessions' runs on one host, even of the same guest, give it `COMPARE_NAME` (the prefix of its mount points, pool, md and LUKS names, and work directory `compare/NAME/GUEST`), `COMPARE_PORT` (its boots' SSH port) and, if you like, `COMPARE_NBD` (the nbd devices it may take) |
| `fs_roundtrip.py` | Round trip of `torture.sh`'s files on one kind of Linux file system, made on the host with every feature they need (bcachefs only where there is a `mkfs.bcachefs`; `zfs-ds`: file systems in an existing pool): each tool backs them up once and restores both backups; `torture.sh`'s socket must be in neither tool's snapshot and absent after every restore, unmentioned, exit 0 (both tools skip sockets, SPEC3 1) |
| `zfs-guest-rt.sh GUEST [PORT] [FSTYPE...]` | `fs_roundtrip.py`'s ZFS round trips (`zfs`, `zfs-ds`) inside a throwaway copy of ubuntu24 or ubuntu26-zfsmirror (encrypted, mirrored root pool; it types the passphrase), or of proxmox9 or proxmox9-mirror (Proxmox VE 9's own ZFS 2.4 and `-pve` kernel, `rpool` plain or mirrored; not run yet, and not in run-all.sh's default round, whose `ZFS_GUESTS` adds one), with the guest's own ZFS: DOS flags, xattrs, ACLs, project IDs; and `sparse-rt.sh` in a directory of the root pool (`sparse`; with `OLD_RESTIC` and `OLD_RUSTIC`, the round before's binaries, SPEC3 2's snapshot identity too) |
| `torture.sh`, `fsmeta.py` | Hard-to-preserve files, and recording and comparing metadata, for the Linux checks |
| `sparse-rt.sh RESTIC RUSTIC [OLD_RESTIC OLD_RUSTIC]` | Sparse files of known layouts (holes at the start, middle and end, data at EOF, 4 KiB and 64 KiB holes, all hole, all data, written zeros, a `posix_fallocate`d file, unwritten and not marked, and a 20 GiB file with 200 MiB of data in 100 extents) backed up and restored in all four directions; per file: the contents, the unix.sparse mark against S3, st_blocks against SPEC3 3 as revised (a marked file: no more than the source's where its holes are B-aligned, never more than source + one block per blob, both plus the metadata the restored file has beyond the source's, e.g. XFS extent-tree blocks, reported; an unmarked one: dense, not sparse by S3's own rule), the SEEK_DATA/SEEK_HOLE maps; the bytes read (`/proc/PID/io` rchar and read_bytes) and wall time of each backup, the wall time of each restore and the sync after it; a socket in the tree, which must be in no snapshot, absent after every restore, unmentioned (SPEC3 1); with the OLD binaries, SPEC3 2's snapshot identity (every file's content blob IDs the same as the old build's, in one repository), and their restores of the new snapshots beside the new ones (st_blocks and times, not a check).  On Linux as root on a file system it makes (`SPARSE_FS`: ext4, xfs, btrfs, zfs with `SPARSE_ZFS_OPTS` for `zpool create`, tmpfs); in a guest in a directory (below) |
| `compare-freebsd.sh` | Whole-system backup and restore of a FreeBSD guest with restic-bko, and a boot of the result: `compare.py`'s FreeBSD counterpart (`freebsd/rescue.sh` records source and target mounted read-only, so that listing them moves no atimes, and gives a ZFS target a `zpool.cache` of its own pool). A guest outside `vms/`: `GUEST_DIR`; from a `-wt` copy: `BKO_WORK`, the work folder with the rescuer. Tests: `test2/tests/test_compare_freebsd.py` |
| `OS/roundtrip.sh` | A round trip inside a guest of that OS: `freebsd/` (also NFSv4 ACLs on a UFS md disk, and a restore onto a UFS without ACLs), `openbsd/` (also a socket, which neither tool keeps), `netbsd/` (also AlpineBSD's root extended attributes, FFSv1, restores onto FFSv1 and plain FFSv2, and a socket, which neither tool keeps), `dragonfly/` (also a socket, which neither tool keeps), `illumos/` (also av_quarantined, a restore with idmap unreachable, and a socket, which neither tool keeps); each also restores over a changed copy of what it restored, and, run with both tools, compares their snapshots node by node (`rt-common.sh`) |
| `run-guest-rt.sh GUEST [PORT] RESTIC RUSTIC [DIRECTION...]` | Runs `OS/roundtrip.sh` in throwaway copies of GUEST, in all four directions (restic->restic, rustic->rustic, and across), and prints PASS or FAIL with the failed checks |
| `nonroot-rt.sh linux` or `GUEST [PORT]` | Restores as an unprivileged user, on the host (ext4 and ZFS) or in freebsd15, freebsd15-ufs, netbsd11, alpinebsd, dragonfly6, openbsd8 or omnios60 (`nonroot-inner.sh` is the part that runs there) |
| `guest-run.sh GUEST [PORT] COMMAND [FILE...]` | A one-off command in a throwaway copy of a guest |
| `rt-common.sh` | What the guests' round trips, `nonroot-inner.sh` and `sparse-rt.sh` share: a snapshot's nodes decoded (each tree blob's bytes as restic's `cat blob` gives them, read by the rustic beside it with the master key from a view of the tree packs alone, else by restic; `RT_JOBS` lanes, default the CPUs online from 4 to 12, each with its own decoder; `rt-decoder-test.sh`, which `t2 self-test` runs, checks the decoder, and that a tree cut short fails its callers; `RT_CONTENT` keeps the content blob IDs; scratch files in `RT_TMP`), two snapshots compared, a restored tree changed for a restore over it, a socket made (`rt_mksock`: python3, perl, cc or `nc -lU`) |
| `run-all.sh [--host H] [--platforms LIST] [--only RE] [--dry-run] BIN_DIR LOG_DIR` | A whole test round on one host, unattended (below): checks the binaries, runs every platform's scripts at once within the host's guest and job limits, and writes the verdict table, `LOG_DIR/summary.txt` and `summary.json`; exit 0 only if every step passes |
| `verdict.py` | `run-all.sh`'s verdicts: each script's PASS/FAIL lines, `fs_roundtrip.py`'s `results.json` (against `expected-coverage.json`: what `torture.sh` covered and skipped per file system in round 9; `verdict.py expect` remakes it) and `nonroot-rt.sh`'s full log judged into table rows (the accepted differences are in its header); `verdict.py judge KIND LOG` judges one log by hand |
| `guest-slot.sh` | Host-wide guest slots, which `run-all.sh` (Cinqcent) and `stick/build-round.sh`'s guest builds both take, so that together they stay within the host's limit |
| `affected.sh [--explain] [--restic A..B] [--rustic-core A..B] [--rustic A..B] [--harness A..B]` | The platforms a fix round must test again, from what changed in the forks and the harness: OS-specific files (Go build constraints and file names, `osattrs/OS.rs`, `OS/` scripts) for their OS, anything else for all, tests and docs for none |
| `wfwatch.sh RUN_DIR [STALL_MIN=20]` | On the Mac, a watchdog for a Claude Code Workflow run (OtterGrind1, a fix round), started in the background by the main session: exit 0 `DONE` when the run's state file `SESSION/workflows/wf_X.json` exists and is no older than the newest write under RUN_DIR (a run resumed with resumeFromRunId keeps the earlier end's state file until it ends again), 2 `STALL` (with the agents still running) when nothing under RUN_DIR has been written for STALL_MIN minutes, 3 if RUN_DIR is missing; reads only |

In `stick/`, the builds of rustic-bko, which tests and images share:

| Script | What it does |
|---|---|
| `freebsd/build-rustic.sh`, `openbsd/build-rustic.sh`, `netbsd/build-rustic.sh`, `illumos/build-rustic.sh` | Native builds in a throwaway copy of freebsd14 (so that the binary runs on FreeBSD 14 and 15), openbsd8, netbsd11, omnios58 (the work is in `build-rustic-native.sh`); `--setup` keeps a build image with the tools installed |
| `dragonfly/build-rustic.sh` | Cross-build for DragonFly on the host (its packaged Rust is too old) |
| `haiku/build-rustic.sh` | Native build in a throwaway copy of haiku6, with HaikuPorts' current Rust (Haiku has rustic only, no restic) |
| `prep-rustic-src.sh` | In `SRC=` mode, every one of them points rustic at the local rustic_core (and its vendored walkdir) with it |

Each writes `$BKO_BIN/OS/rustic-bko` and `rustic-commit`.  `BKO_BIN`
defaults to `~/backotter-work/bko-bin`, the binaries the images ship: a test
round gives it its own directory.  AlpineBSD runs the NetBSD binary.
`testvm/vm-lib.sh` holds what these scripts share for driving a guest: boot,
`/bin/sh -c` around every command (DragonFly root's shell is csh), files over
`ssh cat` (no scp or sftp server needed), poweroff by full path (NetBSD root's PATH
has no /sbin), QEMU stopped by PID, `timeout` around ssh (QEMU's user network
accepts before the guest is up), and the legacy virtio-net OmniOS needs.

### compare.py's encrypted guests

`compare.py` unlocks a guest's disks with the first of these in
`vms/GUEST/` (holttest1d/ht1.sh's and vm-update's order), and its boots are
given the key as the guest asks for it:

| File | Guests | At boot |
|---|---|---|
| `console-passphrase` | debian13-stack, ubuntu26-luks, elementary8-luks | typed at the initramfs's prompt on the serial console |
| `zfs-passphrase` | ubuntu26-zfsmirror | typed on the serial console, for the LUKS keystore that holds the pool's key |
| `luks-passphrase` | omarchy | typed at Plymouth's prompt on the keyboard, through QEMU's monitor (`omarchy/type-luks-passphrase.py`) |
| `luks-keyfile` | alpine324-luks, chimera-uefi, gentoo-systemd (`make-bootstrap.sh`) | nothing typed: the restored initramfs unlocks / with its own copy of the key (`/crypto_keyfile.bin`, `/etc/cryptsetup-keys.d/cryptroot.key`) |

A restore's LUKS2 volume is made as `bko-holt load` makes one, from the
original's header: its UUID, label, cipher, key size, sector size, data
offset, metadata and keyslots area sizes, subsystem, and the first
keyslot's KDF and cost (with the digest's hash), in one keyslot holding the
same key.  Its volume key and salts are new, and other keyslots, tokens and
persistent flags (allow-discards) are not copied; load copies none of them
either.

omarchy's four directions, 2026-11-14 on Chopin and Cinqcent: every
restore boots, with "missing 7" (gpg-agent's sockets, which no archiver
keeps) and "inode flags" on about 34,100 files, every one 0 to 0x400
(`FS_NOCOMP_FL`): btrfs marks those itself, as the restore is written
under fstab's `compress=zstd:3` (as on kinoite44, docs/design/bazzite.md
B5; stictest1/omarchy/check.sh doesn't count it either).  Since
2026-11-18 fsmeta.py's `differences` leaves such an m out itself: gained,
alone, on a file or directory its record marks as on Btrfs (`"btrfs":
true`, by statfs); an m lost, any other flag, or an m elsewhere still
differs, and `compare --json` names the paths under "btrfs m gained".

### A round, scripted

On each host, with the round's binaries in place (`BIN_DIR/OS/`, with their
commit files), one command runs that host's share of the round and prints a
table; an agent reads only the rows that failed, and their logs:

    cd ~/backotter-work
    OLD_BIN=$PWD/round9/bin EXPECT_RESTIC_COMMIT=... EXPECT_RESTIC_DIGEST=... \
        EXPECT_RUSTIC_COMMIT=... EXPECT_RUSTIC_CORE_COMMIT=... \
        testvm/compare/run-all.sh round10/bin round10/logs

The `EXPECT_*` line is the last line `stick/build-round.sh` prints (the
Mac's HEADs); without it run-all.sh refuses, as it does for binaries that
aren't those commits or don't agree with each other, and without `OLD_BIN`
(`OLD_BIN=none`: SPEC3 2's identity isn't checked against old builds, a
note, and SKIP rows on linux and sparse; the new rustic is still compared
with the new restic there).  The platforms, their steps
and ports (`PORT_BASE` + 10-19): Chopin zfsguests, dragonfly; Cinqcent
freebsd, netbsd, openbsd_illumos (where their rustic-bko is built), at most
three guests there (`MAX_GUESTS`), in slots its builds take too, counting
every other QEMU of ours on 2900-2999.  linux and sparse are both big hosts',
each with its share of the file systems: Chopin fs_roundtrip.py on zfs,
zfs onto ext4, bcachefs (only Chopin has its tools), xfs, btrfs and
nonroot-rt.sh linux, sparse-rt.sh on xfs and btrfs; Cinqcent
fs_roundtrip.py on ext4, f2fs, tmpfs, jfs, sparse-rt.sh on zfs, zfs-nocomp
and ext4 (`LINUX_FS`, `SPARSE_FS` change them; `all`, or `ANY_HOST=1`,
runs every one).  The host is looked up in testvm/hosts.json (`--host`, else
`hostname -s`; an unknown host stops it): a big host has its own profile, as
above, and a small host (Copland, Cage, Czerny, Clementi) the
small profile.  The small hosts have host ZFS since 2026-11-14 (2.4.4,
testvm/BACKPORTS.md), but the small profile runs no ZFS step, and their
`vms/` is only the published guests a vm-store cache links, so they run no
guest platform: linux and sparse only, fs_roundtrip.py on ext4, xfs, btrfs,
f2fs, tmpfs and jfs, sparse-rt.sh on ext4, xfs and btrfs, ports from the
first of the host's `slot_range` (2800 Copland, 3000 Cage, 3100 Czerny,
3400 Clementi), at most three guests counted on that range like Cinqcent's.
That profile duplicates part of the big hosts' file systems.  With a 10 GiB
RAM disk (cmp-run.sh's ceiling, which `cmp-run.sh --ceiling` prints, is
9.0 10.1 on Copland and Cage), one fs_roundtrip.py and one sparse-rt.sh run
at a time there (`JOBS_CAP` 1): one fs_roundtrip.py peaks at about 4.1 GiB in
RAM (6.1 until 2026-12-23, with a repository per direction), two at twice that.

`SPLIT=all` (or `SPLIT=H,H`) deals one round over the hosts instead, each
step to one host, by capability and never by name or class
(docs/design/img-speed.md F6, 2026-11-26): ZFS's steps to hosts with OpenZFS,
bcachefs to one with its tools, a guest platform to one with its guests'
images (netbsd to one with `vms-bko-build/netbsd11-rust.qcow2` first), a
linux step only where one fs_roundtrip.py fits the ceiling (6.5 GiB).
The capabilities come from the hosts' facts, the same string on every host:

    SPLIT_CAPS="$(testvm/test2/split-caps.py --hosts all)"   # on the Mac
    ssh m@HOST.local "... SPLIT=all SPLIT_CAPS='$SPLIT_CAPS' run-all.sh ..."   # on each host

The profiles above stay each host's default (GateTest2's loop cells run them).
A file system or step that can't run is a FAIL unless `ALLOW_SKIP` names it.  A fix round runs only what its
fixes touch, on each round host (each skips the others' platforms); affected.sh
runs on the Mac, where the forks' histories are:

    P=$(testvm/compare/affected.sh --restic OLD..NEW --rustic-core OLD..NEW --rustic OLD..NEW)
    ssh m@chopin.local "cd backotter-work && OLD_BIN=\$PWD/round10/bin EXPECT_...=... \
        testvm/compare/run-all.sh --platforms '$P' round11/bin round11/logs"

`--dry-run` prints every step's command and runs none.

## Builds

`stick/build-round.sh ROUND`, run on the Mac, builds a whole round with no
agent: it checks that `~/git/restic`, `rustic_core` and `rustic` are clean,
takes their HEADs and source digests, syncs them to `roundROUND/src` on every
build host (testvm/hosts.json's build role: chopin, cinqcent, copland, cage)
and runs their parts at once.  A round is a fixed set of **build units** --
restic (one Go run for every OS), linux, dragonfly, haiku, freebsd, netbsd,
openbsd, illumos, and with `--arch arm64` restic-arm64, restic-arm64-check and
linux-arm64-check -- each with what it needs of a host and about how long it
takes.  `stick/deal-units.py` holds that table and deals the units: the Mac
asks each build host in one read-only ssh what it has (Go, the rustup
toolchain and its targets, DragonFly's nightly and sysroot, haiku6, a build
image per guest, zig), then deals them longest first, each to the host whose
estimated wall time ends up smallest, and never a check to the host that
builds what it checks.  A host's class says how many it runs at once: a big
host three, two of them native guest builds; a small host two and one.  The
deal is printed before the builds start.  Each host sizes its own build
guests (the native four and Haiku), so no CPU count is given: its threads
(`nproc`) over the units it runs at once (its guest lanes plus its cpu lanes,
as many as it has units of each), at least 2; memory 8192 MB, or 1024 MB a
CPU plus 2048 when more, within `cmp-run.sh --free`'s room, and no more CPUs
than that memory feeds.  `CPUS` and `MEMORY` given to `build-round.sh` win;
neither is a digest input, so the size never stops a reuse ("Guest size" in
its header; the log and `--dry-run` print it).  A host builds nothing from a copy
whose digests aren't the Mac's.  Every builder's files are then gathered to
one collector (since 2026-11-27 the host `testvm/pick-host` ranks first
among `--hosts`, else the first of them in the table's tie order;
`--collector H` names one, and `--split legacy` keeps Chopin, else the first
build host given; img-speed F20), which makes the
round's `SHA256SUMS`, and the distribution gives every build host the whole
`roundROUND/bin` (illumos' also as `omnios`) with that same `SHA256SUMS`; it
ends with a table, per
binary: built, reused or FAILED, seconds, SHA-256 (logs in
`roundROUND/logs/`).  It lives in `stick/` with the build scripts it drives;
`--only`, `--hosts`, `--dry-run` and the variables are in its header.
Whatever `--hosts` names is dealt over, one host or four: `--hosts chopin`
gives Chopin the whole round, `--hosts both` deals it over Chopin and
Cinqcent.  `--split legacy` is the fixed two-way split the rounds used before
2026-11-14 instead (Chopin: restic, linux, dragonfly, haiku; Cinqcent: the
four native builds), so an older round can be built again as it was, bit for
bit; it takes chopin and cinqcent alone, and without `--hosts` it builds on
both of them.  The collector also writes `build-hosts`, one builder a line,
and t2 calls a round complete only once every builder in it has finished
*and* the round holds every platform's binaries, so a round built with
`--only`, or over hosts that couldn't take every unit, is never taken for a
whole one (t2lib/facts_host.py's `round_complete`; it names the platforms
that are short).
`--dist-hosts H,H|all` also copies the built round, whole, to hosts that
build nothing (`all`: every enabled amd64 host `--hosts`
doesn't name; an arm64 host named gets only `bin/linux-arm64/`), checked there with `sha256sum -c` and against the source's
`SHA256SUMS`; `--dist-only` copies a round built before.  The default is
none (the other build hosts get the round either way).  The shared sets (bko-bin, cmp-bin, holt-bin) go to the hosts with
`testvm/promote-bins.sh` (testvm/HOSTS.md).
A ROUND names one build on every host.  One that a host of the round already
holds from other commits is refused before anything is built or copied, with
the host and the commits named; `--replace` deletes that build there first.
The same commits again are the same round, so it can be resumed, and a
platform, arm64 or a host added.  The round ends by naming every other
enabled host that still holds another build of its name.

    stick/build-round.sh 10                    # host builds release, guest builds FAST
    BKO_PROFILE=fast stick/build-round.sh 10b  # a fix round: no fat LTO on the host either

What makes a round quicker: a binary whose inputs (sources, toolchain,
profile, flags, build scripts, guest image) have the digest of an earlier
build is copied from `~/backotter-work/build-cache/store` instead of built,
and says so (table, log, a line in its commit file, `OS/NAME.digest`);
`BKO_REUSE=0` builds everything.  Linux rustic builds in a fixed tree per
target, `build-cache/cargo/TARGET`, whose `target/` stays warm, and
prep-rustic-src.sh's lock is kept per manifest digest.  `BKO_PROFILE=fast`
is for fix rounds: the last round of a batch is built release.

The host-side Rust (prep-rustic-src.sh's cargo on every builder, and the
Linux rustic-bko where that unit lands) is rustup's 1.95.0, named in `RUSTUP_TOOLCHAIN`
(`BKO_RUST_TOOLCHAIN` changes it), never the host's rustup default, which a
reinstall can reset (Chopin's went to 1.85.1, too old for rustic's
dependencies).  The deal keeps the Linux unit off a host whose Rust has no
`x86_64-unknown-linux-musl` target, and a host without the toolchain at all
fails with the `rustup` command that adds it.  DragonFly's cross build takes its pinned nightly
(stick/dragonfly/build-rustic.sh); the native builds take the guests' Rust.

`--arch arm64` (or `all`, with amd64) adds Linux's ARM64 binaries
(docs/design/arm64.md, A2), in `bin/linux-arm64/` beside the unchanged
`bin/linux/`, with a `SHA256SUMS` of its own:

| binary | built | checked by |
|---|---|---|
| restic-bko `linux-arm64` | a build host with Go, Go's cross build (`linux/arm64`): the restic-arm64 unit | another build host, the same Go (1.25.10 in `~/sdk`): restic-arm64-check |
| rustic-bko `linux-arm64` | Bigfoot (the `build-arm64` role), natively, in `bko.slice`, `aarch64-unknown-linux-musl` | a build host with zig, a cross build: linux-arm64-check |

Both rustic builds go through cargo-zigbuild, zig the C compiler and
linker: Bigfoot has no musl C compiler, and installing one would change its
system.  `stick/zig-tools.sh --install` puts the pinned zig (sha256 pinned,
minisign-checked) and cargo-zigbuild in `~/backotter-work/tools` on Chopin
and Bigfoot, and `stick/zigbuild/cargo` turns build-backotter.sh's
`cargo build` into `cargo zigbuild`.  The tree's, `CARGO_HOME`'s and zig's
paths are remapped (`--remap-path-prefix`, `-ffile-prefix-map`; without that
the panic messages carry about 1,200 absolute paths), and C's `__DATE__` and
`__TIME__` are fixed (mimalloc prints them).  A check build lands in
`roundROUND/check/`, never in `bin/`, and its row says `check-built`; after
the table, "Cross-checks" compares it with the shipped build, and a
difference fails the round.  rustic-bko's two can't match, and that is said
and fails nothing: cargo hashes the host's `rustc -vV` into build scripts
and proc-macros, and so into the crate hash of every crate that uses one,
which reorders the binary (docs/design/arm64.md, "What A2 built": every C
object, and the other crates' object code, is the same bytes on both).
Bigfoot's builds reach the collector through the Mac (tar) and the other
build hosts with the distribution, and
`bin/linux-arm64/` goes back to Bigfoot alone, checked there.  An arm64
host in `--dist-hosts` gets only the arm64 directories.

    stick/build-round.sh --arch arm64 r12a     # restic-bko and rustic-bko linux-arm64, both checked

## On the hosts

The hosts run these scripts from `~/backotter-work` (`BKO_WORK`), with the
guests in `~/backotter-work/vms` (on the small hosts, links into the
vm-store cache: testvm/store/README.md).  The hosts, their ranges and
roles are testvm/hosts.json's (testvm/HOSTS.md).  `testvm/sync-hosts.sh`,
run from the checkout (main's, never a worktree's), copies `testvm/` and
`stick/` there on every enabled host of testvm/hosts.json, so that all run
the same scripts; the local restic, rustic and rustic_core trees go across
the same way, for `SRC=` (without .git, `rustic-commit` names the commits
"unknown" unless `RUSTIC_COMMIT` and `RUSTIC_CORE_COMMIT` give them):

    testvm/sync-hosts.sh                  # every enabled host: chopin, cinqcent, copland, cage, czerny, clementi, bigfoot
    for h in chopin.local cinqcent.local; do     # the build hosts
        rsync -rlp --checksum --exclude target --exclude .git \
            ~/git/restic ~/git/rustic ~/git/rustic_core m@$h:backotter-work/src/
    done

Then, on a host, for example:

    cd ~/backotter-work
    SRC=src BKO_BIN=$PWD/round4/bin FAST=1 stick/freebsd/build-rustic.sh 2901
    testvm/compare/run-guest-rt.sh freebsd15 2910 bko-bin/freebsd/restic-bko \
        round4/bin/freebsd/rustic-bko

restic-bko (all platforms) and rustic-bko for Linux are the forks' own
`build-backotter.sh`, into their `dist/`; for rustic, on a copy of the two
trees that `stick/prep-rustic-src.sh` has pointed at the local rustic_core
(on Chopin, Go is in `~/sdk/goVERSION/bin`, cargo in `~/.cargo/bin`):

    (cd src/restic && ./build-backotter.sh linux/amd64 freebsd/amd64 \
        openbsd/amd64 netbsd/amd64 dragonfly/amd64 illumos/amd64)
    mkdir -p round4/linux && cp -a src/rustic src/rustic_core round4/linux/
    stick/prep-rustic-src.sh round4/linux && (cd round4/linux/rustic && ./build-backotter.sh)

Copy restic's `dist/restic-commit` into each `$BKO_BIN/OS/` beside
`restic-bko`, as `rustic-commit` is (`RESTIC_COMMIT` names the commit for a
copy without .git).  Its source digest must match
`~/git/restic/build-backotter.sh --source-digest` on the Mac (no Go needed),
or the copy the build used was stale: round 7's Linux restic-bko was built
from a copy synced before the commit it was meant to test.

Build and test work is split between the two big hosts (each takes a share of
the slow steps, native guest builds and round trips; the small hosts take
linux and sparse only, above):

| Chopin | Cinqcent |
|---|---|
| restic-bko cross-builds (the restic fork's build) | native rustic-bko builds: freebsd14, openbsd8, omnios58, netbsd11 |
| rustic-bko for Linux, `dragonfly/build-rustic.sh` and `haiku/build-rustic.sh` | round trips and `nonroot-rt.sh` on freebsd15, freebsd15-ufs, netbsd11, alpinebsd, openbsd8, omnios60 |
| `fs_roundtrip.py` on zfs, zfs onto ext4, bcachefs, xfs, btrfs; `nonroot-rt.sh linux`; `sparse-rt.sh` on xfs, btrfs (as root) | `fs_roundtrip.py` on ext4, f2fs, tmpfs, jfs; `sparse-rt.sh` on zfs, zfs-nocomp, ext4 (as root) |
| round trips and `nonroot-rt.sh` on dragonfly6; `zfs-guest-rt.sh`; `compare.py` | `sparse-rt.sh` in freebsd15, freebsd15-ufs, netbsd11's build image, omnios60 |

`stick/build-round.sh` leaves the whole set of binaries on every build host
(and on `--dist-hosts`).
Bring the logs back to one place for the audit.  Every
host is shared with other work: give every guest a port of its own, and
keep off the ports others use (2400 is the long-lived freebsd15-builder's;
the image builds use 24xx).  The scripts' default ports are 2710-2713 for
the round trips (Chopin's share; 2713 is `zfs-guest-rt.sh`'s); a round's native
builds and Haiku's take theirs from the slot_range of whichever build host the
deal gives the unit to, one port each above its first (2901-2905 on Cinqcent,
2701-2705 on Chopin, and so on), and a guest slot on that same range;
`netbsd/build-rustic.sh` keeps 2412 and
`dragonfly/build-rustic.sh` 2421, the image builds' own.  Cinqcent takes at
most three guests of ours at a time.

`sparse-rt.sh` on a host (Chopin), as root, one file system per run (each
`SPARSE_RUN`, by default the file system's name, has its own image, mount
point, pool and work directory, `/var/tmp/bko-sparse/RUN`, so runs of
different file systems can go at the same time; `SPARSE_PREFIX`, e.g.
`bkor9-sparse`, replaces `bko-sparse` in all of those names, so that a
session's runs keep apart from another's); with the old binaries (the
round before) it also checks the snapshot identity and measures before and
after.  The report is on stdout and ends in a `sparse-rt: PASS` or `FAIL`
line:

    for fs in ext4 xfs zfs; do
        SPARSE_PREFIX=bkor9-sparse SPARSE_FS=$fs testvm/compare/sparse-rt.sh round8/bin/linux/restic-bko \
            round8/bin/linux/rustic-bko round7/bin/linux/restic-bko \
            round7/bin/linux/rustic-bko >logs/sparse-$fs.log 2>&1 &
    done

In a guest, through `guest-run.sh`, it works in a directory of the guest's
own file system (`SPARSE_DIR`, default `/root/bko-sparse`): FreeBSD and
illumos have SEEK_HOLE; elsewhere the marks, contents and allocation are
checked all the same.  Its helper needs cc (FreeBSD's base has one) or
python3 (omnios60):

    C=testvm/compare B=round8/bin/freebsd
    T=7200 $C/guest-run.sh freebsd15 2780 \
        'cd /root && BIG=2 sh sparse-rt.sh /root/restic-bko /root/rustic-bko' \
        $C/sparse-rt.sh $C/rt-common.sh $B/restic-bko $B/rustic-bko

Old binaries go in under other names that still say restic or rustic
(`restic-bko-old`, `rustic-bko-old`).  `BIG` is the big file's size in GiB
(default 20, 0 for none; a small guest takes long to read 20 GiB of holes
with the old binaries).  Outside Linux only the times are measured: there
is no `/proc/PID/io`.

Run the `fs_roundtrip.py` file systems at the same time, not one after
another: they were the longest step of a round (~48 min one by one in round
6).  Each run has its own mount points, images and pools
(`BKO_FSRT_PREFIX`, e.g. `bkor9-fsrt`, names them all, and the results
directory, for a session of its own), so e.g.

    printf '%s\n' zfs ext4 xfs btrfs f2fs tmpfs bcachefs 'zfs --onto ext4' |
        xargs -P 8 -I{} sh -c 'python3 testvm/compare/fs_roundtrip.py {} >logs/$(echo {} | tr " " _).log 2>&1'

### Memory limits, and what jobs really use

Every cmp-run.sh job, a queue's and a `--reserve`'s (not a `WEAR_LOG=off`
one, which has no scope), runs in a systemd scope with `MemoryAccounting=yes`,
`MemoryHigh` at its reservation, D + M GiB (at least 1), and `MemoryMax`
20 % above that, at least 1 GiB more (cmp-run.sh's header, `mem_limits`;
`CMP_MEM_LIMITS=off` sets neither).  Until 2026-11-30 only a queue's jobs
had a `MemoryHigh`, and a `--reserve` had no limit at all, so a job past
its reservation took the room admission had given others.

- **D counts.**  tmpfs pages are charged to the cgroup that wrote them, so a
  job's RAM disk is in its `memory.current`, as admission charges it (D + M).
  A `--reserve-ssd` holds no RAM disk: its `MemoryHigh` is M, and the page
  cache of its SSD scratch over that is reclaimed first.
- **Past `MemoryHigh` the job is slowed, not killed.**  The kernel reclaims
  it, page cache first, then swaps its anon and tmpfs pages (zram first, at
  priority 100), and throttles its allocations.  `MemoryMax` is the hard
  stop for one that outruns that.  With swap left, nothing at `memory.max`
  is OOM-killed; it is swapped out.
- **No `MemorySwapMax`.**  cgroup v2 can't tell zram from the disk swap
  behind it, so a cap on swap would cut off zram too, and make `MemoryMax`
  an OOM limit.  zram's priority 100 already keeps swapped pages off the
  disk until zram is full.  The wear logs (since 2026-11-07) record host disk
  swap during 3 jobs on chopin (2026-11-27 23:30Z, the same writes logged
  three times: 2.81 GB summed) and 181 on choubox, which has no zram (2.28 GB
  summed, 2026-11-17 to 11-27).  Chopin's nvme0n1p3 had written nothing to
  swap in 44 h of uptime on 2026-11-30.
- **No zswap, no MGLRU `min_ttl_ms`.**  zswap would compress again what goes
  to zram (choubox, without zram, is the one host where it would help: it
  needs zram or zswap set up, which is the user's call).  `min_ttl_ms`
  OOM-kills when the working set can't stay in memory that long, and the
  hosts don't thrash: memory PSI "full" since boot on 2026-11-30 was 56 s
  on chopin and 75 s on czerny in about 44 h, near 0 on the others, with
  `oom_kill` 0 on all five.

The history behind the figures (the wear log's mpeak counts page cache,
which reclaim just drops, so it bounds use from above): Test2's ledger
rows joined to jobs.log by wear tag.  HoltTest: 1,643 rows with a
reservation; in the RAM disk the peak was at most 1.10 x D (2 of 1,387 over
D), anon at most 3.95 GiB (p99 3.31), and ram-size.sh's M is 1.10 x the
anon + 0.25.  SticTest: 1,087 checks, mpeak over 1.2 x (D + M) in 55, all
of guix15, guix15-bios, guix15-luks, nixos2605, qubes43 and pikaos4.  The
first runs under the limits (2026-11-30, guix15's check under `--reserve 4
6`, on cage and cinqcent) showed that those are not all page cache: upeak
13.2 and 12.8 GiB, rdpeak 6.2 and 6.3 GiB against D 4; over `memory.high`
11,409 and 15,740 times, 3.2 and 2.9 GiB of swap held, `memory.max` never
reached, no OOM kill, 23 PASS and no FAIL each, 182 and 230 s (its earlier
checks: 171-211 s).  Those checks' reservations are too low; `wear-report.py
--mem` shows which others are.

iolog.sh logs each job's memory beside its writes (its header has the
fields): `res=D,M[,S]` (its reservation), `mhigh=` and `mmax=` (the
scope's limits), `mpeak=`, `upeak=` (the most anon + shmem + swap in one
5-s sample: what D + M must cover), `rdpeak=` (its tmpfs pages: the RAM disk
it used) and `mev=HIGH,MAX,OOMKILL` (memory.events).  On a host, or on the
Mac over copies of the hosts' wear logs:

    python3 testvm/compare/wear-report.py --mem [--since 2026-11-30] [--depth N] [--tag PREFIX] [--host H] [DIR ...]

prints per job type (the tag's first `--depth` parts, default 1, the family)
the jobs, the reservations, mpeak, upeak and rdpeak at p50, p95 and max,
and how many jobs had an upeak over D + M, went over `memory.high`, hit
`memory.max` or were OOM-killed.

### Reservations, measured 2026-11-30

Units GiB.  D is a job's RAM disk, M its memory; each job's scope has
`MemoryHigh` = D + M and `MemoryMax` 20 % (at least 1 GiB) above that
("Memory limits" above).  The measurements are the farm speedups' item 1
(~/backotter-work/speedups-20261130/item1-measurements.md on the Mac: Test2's
ledgers since 2026-11-14, bs2's peaks.tsv, the wear logs, telemetry and a
10-s sampler on all five hosts).  Peaks are p50 / p95 / max (n).  "Anon" is
anonymous memory, the part of a job's memory that reclaim can't just drop.

| job type | D | M | RAM disk peak | anon peak | what was done |
|---|---|---|---|---|---|
| HoltTest (ht1-queue.sh) | per cell, ram-size.sh | per cell, at least 3.5 | 4.08 / 16.50 / 26.72 (1462) | 2.71 / 3.07 / 5.28 (1462) | nothing: ram-size.sh already sizes both as 1.1 x max(last 3) + 0.25 |
| SticTest (check.sh) | 2-23 | 4 (23 checks), 5 (59), 6 (9), 7 (1) | 1.23 / 9.28 / 9.45 (9, sampled) | 3.74 / 3.92 / 3.92 (9, sampled) | nothing: too few anon figures, and a check.sh is its cell's harness |
| GuestTest | 1.1 x max(last 3) + 0.25 | 3 | 1.03 / 8.05 / 10.25 (1415) | 1.16 (1) | nothing: D already follows the rule |
| BackShot2 tier 1 | per source | 3-4 | 1.32 / 5.67 / 16.75 (4112) | 1.83 / 2.74 / 3.89 (4112) | nothing: room.py takes HoltTest's figures |
| BackShot2 corpus | 2-7 | 3 | 1.24 / 5.22 / 5.26 (56) | 1.83 / 3.05 / 3.05 (56) | nothing: 7 of 56 are over M by 0.05 at most, inside MemoryHigh |
| BackShot2 tier 0 | none | none | sparse files | mpeak at most 0.24 GB | sweeps now run 4 at once (bs2's sweeps_at_once()) |
| image round (img-one.sh) | 1.4-4.8 | 10 | 0.07-4.10 by platform | 1.95 (1, linux) | nothing: one anon figure |
| GateTest loop layers | 2.0-13.7 | 4 | 2.23 / 11.72 / 12.23 (10) | 0.53 / 1.71 / 1.79 (10) | nothing: ten runs, and few gate jobs a run |

Backtest of the margin on 1835 HoltTest and 6017 BackShot2 runs.  The
reservation is taken from the previous 3 runs' peaks, and the table counts
how often the next run went over it:

| rule | RAM disk | anon |
|---|---|---|
| 1.0 x max | 26.9 % | 23.8 % |
| 1.1 x max + 0.25 | 0.8 % (bs2 1.6 %) | 0.5 % (bs2 0.2 %) |

The 1.1 x max + 0.25 rule leaves a median 0.5-0.7 GiB of slack a job.
HoltTest's M floor is 3.5.  Taking it down to 3.2 would cut the mean M of
the cells with peaks by 0.14 GiB, from 3.57 to 3.43 on chopin (102 cells;
ram-size.sh run with each host's peaks.tsv, 0.13-0.19 on the others).  That
is not enough to be worth re-keying every holt cell.

`base_gib`, the GiB cmp-run.sh keeps for the system.  Two figures per host:
- idle use: MemTotal - MemAvailable with no jobs, p50 of 14 days of
  telemetry;
- hard floor: idle anon + the kernel's largest + vmalloc + memory no
  counter accounts for (drivers) + the min watermark + a page-cache floor.

| host | idle use | hard floor | `base_gib` |
|---|---|---|---|
| chopin | 7.90 | 6.5 | 6 |
| cinqcent | 7.76 | 6.7 | 6 |
| cage | 4.39 | 4.6 | 6, now 5 |
| czerny | 5.44 | 4.3 | 4 |
| choubox | 0.80 | 0.95 | 3, now 2 |

On chopin, cinqcent and czerny, `base_gib` sits under the idle use.  It
doesn't matter there: budget()'s live rule (MemAvailable less 2 GiB, the ARC's
room, swap in use, and what reservations haven't touched yet) is the one that
binds, so their figures stay as they are.  In a reading at 07:25Z on 2026-11-30,
the live rule bound on all five hosts, busy or idle.  So the lower `base_gib` on Cage and Choubox
raises their ceilings (`cmp-run.sh --ceiling`'s MEM: cage 19.6 -> 20.6,
choubox 6.0 -> 7.0) more than it raises the number of jobs running at once.
On Choubox, at base 3, a `--reserve 0.5 6.5` was refused ("can never fit
here").  At base 2 the same job ran, holding 5.5 GiB under a MemoryHigh of
7 GiB, with no memory events, no host disk swap and `oom_kill` 0.

Stale ledger rows.  A `--reserve`'s row is the PID of the cmp-run.sh that
exec'd its job, so nothing removes the row when the job ends.  `prune`
drops it on the next `--reserve` or queue worker's turn on that host.
Until then every reader skips it:
- budget() and `--free` (live_rows);
- ht1-queue.sh's host_runs;
- after_line, through the pruned file.

The rows of the dead 2026-11-28 BackShot2All corpus run lasted because their
hosts ran nothing.  On chopin, the row of fail-004 (PID 2765062) outlived
its job's end at 2026-11-29T03:00:42Z: jobs.log has no job ending between
then and 2026-11-30T05:23Z.  Telemetry still showed the row at 05:15:51Z and
no longer at 05:30:56Z, after the first job of the morning.  A dead row
could only count again if its PID were reused before that next run.  Chopin
went from PID 2765062 to 3752371 between 2026-11-29T03:00Z and
2026-11-30T07:10Z, about 1 M in 28 h, and pid_max is 4,194,304, so
that would take days of steady work with no cmp-run.sh call at all.
