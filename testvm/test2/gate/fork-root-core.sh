#!/usr/bin/env bash
# GateTest2's gate:fork-root:rustic_core layer (testvm/test2/gate/layers.json):
# the rustic_core fork's tests that need root, or a file system that m's
# TMPDIR (tmpfs) isn't, run as root, in RAM.  Rust tests can't skip: as m,
# in testvm/audit/fork-tests.sh, these print why and return, or just return,
# and cargo calls them ok.  Only the tests rustic_core-root-tests.txt lists
# ("run" lines, each reviewed) run as root; the rest of the suite stays m's.
#
# Usage (as m, from a private copy, under ~/backotter-work/cmp-run.sh
# --reserve 2 4; t2lib/gate.py starts it so):
#   fork-root-core.sh --commit HEX --out DIR [--ram DIR] [--list FILE] [--mrun DIR]
#
#   --commit HEX  the rustic_core commit (40 hex); its tree is fork-tests.sh's,
#                 /bkoscratch/bko-audit/src/rustic_core-SHORT (SHORT: 12 hex),
#                 which fork-tests.sh (or gate.py, with audit-lib.sh's
#                 ship_src) put there
#   --out DIR     the layer's results on this host: info.txt; build.tsv (BIN
#                 RC) and build.log; dirs.tsv (NAME, 0 or the exit status of
#                 what failed, and what it said: the file systems below);
#                 run.tsv (BIN TEST RC SECS) and run-BIN.log (each test's
#                 output below a line "=== TEST"); skips.tsv (SUITE TEST
#                 MESSAGE: the m run's skips of the same commit, when there,
#                 else skips.none says why not; neither when that run, or a
#                 test program of it, didn't get to its end, which FAILs
#                 root-list: job.log, this script's output, says why);
#                 quiet.tsv (rust-quiet-tests.py's: the tests that may return
#                 early and don't say so); cleanup.txt (what was left mounted
#                 or attached)
#   --ram DIR     the reserved RAM directory (default /mnt/bko-ram/t2g-forkroot-PID):
#                 the file systems' images, TMPDIR and HOME of the root run;
#                 made here and removed at the end, however the run ends
#   --list FILE   default rustic_core-root-tests.txt beside this script
#   --mrun DIR    the m run's results (default fork-tests.sh's on this host,
#                 ~/backotter-work/bko-audit/fork/rustic_core-SHORT)
#
# How: as m, `cargo test --no-run` with audit-host.sh's toolchain, options,
# caches and target directory (under its lock, .bko-audit.lock, and its rule
# for trees that take turns there: own_target), so that after an m run here
# nothing is built again and the binaries are the ones m ran; then, as root,
# file systems of its own in the RAM directory: ext4, btrfs and JFS images
# and a bcachefs one on loop devices, and a ZFS pool (compression on) on a
# file, named bkofr and this script's PID; then, in the crate's directory,
# each listed test in a process of its own, `sudo -n env ... BIN --exact TEST
# --show-output`, with TMPDIR in the RAM directory or on the file system its
# line names, and
#   BKO_TEST_ZFS_DIR  BKO_TEST_BTRFS_DIR  BKO_TEST_FIEMAP_DIR (ext4)
#   BKO_TEST_GENERIC_SEEK_HOLE_DIR (JFS)  BKO_BCACHEFS_TEST_DIR
# each a directory there; one whose file system couldn't be made stays unset,
# and the tests that name it aren't run and FAIL (some would say nothing).
# Afterwards, however the run ends, the pool is destroyed by its name, what is
# mounted under the RAM directory is unmounted and the loop devices whose
# backing file is there are detached, by path; cleanup.txt says what the tests
# left.  t2lib/gate_judge_fork.py judges the logs: one need per listed test
# (PASS, or FAIL: also for a test that printed that it was skipped) and
# root-list (every skip of the m run, and every test that returns early
# without a word, is in the list).
#
# Exit: 0 when it ran to its end (the logs say how the tests went), 2 when
# it refused (no tree, no Rust, no sudo -n, no list).
#
#   BKO_AUDIT_RUST  the Rust toolchain (as audit-host.sh; default 1.94.1)

set -u
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "fork-root-core: $*" >&2; exit 2; }
log() { echo "$(date -u '+%H:%M:%S') fork-root-core: $*"; }
commit="" out="" ram="" list=$here/rustic_core-root-tests.txt mrun=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --commit) commit=${2:-}; shift 2 ;;
        --out) out=${2:-}; shift 2 ;;
        --ram) ram=${2:-}; shift 2 ;;
        --list) list=${2:-}; shift 2 ;;
        --mrun) mrun=${2:-}; shift 2 ;;
        *) die "usage: fork-root-core.sh --commit HEX --out DIR [--ram DIR] [--list FILE] [--mrun DIR]" ;;
    esac
done
[[ $commit =~ ^[0-9a-f]{40}$ ]] || die "--commit: 40 hex digits"
[[ -n $out ]] || die "no --out DIR"
[[ -f $list ]] || die "no list $list"
CACHE=/bkoscratch/bko-audit/cache
src=/bkoscratch/bko-audit/src/rustic_core-${commit:0:12}
[[ $(cat "$src/.bko-src" 2>/dev/null) == "$commit" ]] || die "no source tree of rustic_core $commit at $src (fork-tests.sh ships it)"
sudo -n true 2>/dev/null || die "needs sudo -n"
mountpoint -q /mnt/bko-ram || die "no /mnt/bko-ram"
[[ -n $ram ]] || ram=/mnt/bko-ram/t2g-forkroot-$$
# One new directory right under /mnt/bko-ram (the EXIT trap removes it): no "..", no
# deeper path, no dot name such as .reserve.
[[ $ram =~ ^/mnt/bko-ram/[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "--ram must be one directory name under /mnt/bko-ram (RAM only): $ram"
[[ ! -e $ram ]] || die "$ram is there already: another run's"
[[ -n $mrun ]] || mrun=$HOME/backotter-work/bko-audit/fork/rustic_core-${commit:0:12}
export PATH=$HOME/.cargo/bin:$PATH:/usr/sbin:/sbin LC_ALL=C.UTF-8 PYTHONDONTWRITEBYTECODE=1
pool=bkofr$$
zpool list "$pool" >/dev/null 2>&1 && die "a pool $pool is there already"

# The toolchain and the environment of audit-host.sh's rust_env.
want=${BKO_AUDIT_RUST:-1.94.1}
unset RUSTUP_TOOLCHAIN RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUST_BACKTRACE RUST_LIB_BACKTRACE
if rustup toolchain list 2>/dev/null | grep -q "^$want-"; then export RUSTUP_TOOLCHAIN=$want
elif ! rustc -V 2>/dev/null | grep -q "^rustc $want "; then die "needs Rust $want"; fi
export CARGO_HOME=$CACHE/cargo-home CARGO_TARGET_DIR=$CACHE/target/rustic_core
export CARGO_BUILD_JOBS=${JOBS:-8} CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 INSTA_UPDATE=no
CARGO_CFG=(--config 'profile.dev.debug=false' --config 'profile.test.debug=false'
    --config 'profile.dev.package."*".debug=false' --config 'profile.test.package."*".debug=false')

# The list's "run" lines: BIN TEST TMPDIR's file system.
runs=$(awk '$1 == "run" { sub(/#.*/, ""); if (NF >= 3) print $2, $3, (NF > 3 ? $4 : "-") }' "$list")
[[ -n $runs ]] || die "no run lines in $list"

mkdir -p "$out" "$CARGO_HOME" "$CARGO_TARGET_DIR" || die "can't make $out"
# (not job.log: this script's output goes there)
rm -f "${out:?}"/*.tsv "${out:?}/build.log" "${out:?}"/run-*.log "${out:?}/info.txt" "${out:?}/cleanup.txt" "${out:?}/skips.none"
mkdir -p "$ram/img" "$ram/tmp" "$ram/home" || die "can't make $ram"

cleanup() {
    trap '' INT TERM HUP     # the stop's second signal must not cut this short
    local m l f left
    # What the tests left: mounts and loop devices under TMPDIR, by path.
    left=$(findmnt -rn -o TARGET 2>/dev/null | grep -F "$ram/tmp/"
        sudo -n losetup -l -n -O NAME,BACK-FILE 2>/dev/null | grep -F " $ram/tmp/")
    # Mounts under the RAM directory, deepest first, then the pool, then the loop
    # devices whose backing file is there.
    findmnt -rn -o TARGET 2>/dev/null | awk -v r="$ram/" 'index($0, r) == 1' | sort -r | while read -r m; do
        sudo -n umount "$m" 2>/dev/null || sudo -n umount -l "$m" 2>/dev/null
    done
    if zpool list "$pool" >/dev/null 2>&1; then
        sudo -n zpool destroy -f "$pool" || left+=${left:+$'\n'}"the pool $pool is still there"
    fi
    sudo -n losetup -l -n -O NAME,BACK-FILE 2>/dev/null | while read -r l f; do
        case $f in "$ram"/*) sudo -n losetup -d "$l" 2>/dev/null ;; esac
    done
    if [[ -n $left ]]; then sed 's/^/left by a test: /' <<<"$left" | tee "$out/cleanup.txt"; else : >"$out/cleanup.txt"; fi
    # A test that died with a flag set leaves an immutable file behind.
    sudo -n chattr -R -ia "${ram:?}" 2>/dev/null
    sudo -n rm -rf --one-file-system "${ram:?}"
}
trap cleanup EXIT
trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP

{
    echo "commit=$commit"
    echo "src=$src"
    echo "rustc=$(rustc -V 2>&1)"
    echo "host=$(hostname -s)"
    echo "kernel=$(uname -r)"
    echo "ram=$ram"
    echo "pool=$pool"
} >"$out/info.txt"

# The target's lock, until the binaries aren't needed any more: another job's
# build there would replace them.  Its last trees, and their files' times when
# they are others: audit-host.sh's own_target says why.
exec 8>"$CARGO_TARGET_DIR/.bko-audit.lock"
flock 8 || die "can't lock $CARGO_TARGET_DIR"
mark=$CARGO_TARGET_DIR/.bko-audit.trees
if [[ "$(cat "$mark" 2>/dev/null)" != "$src" ]]; then
    log "$CARGO_TARGET_DIR last built other trees: $src gets the time now"
    rm -f "${mark:?}"
    find "$src" -type f -exec touch -c {} + || die "can't touch $src"
    echo "$src" >"$mark"
fi
log "build"
cd "$src" || die "can't enter $src"
cargo "${CARGO_CFG[@]}" test --all-targets --all-features --workspace --examples --no-run \
    --message-format=json 2>"$out/build.log" >"$ram/build.json"
rc=$?
cargo "${CARGO_CFG[@]}" test --manifest-path vendor/walkdir/Cargo.toml --no-run \
    --message-format=json 2>>"$out/build.log" >>"$ram/build.json" || [[ $rc -ne 0 ]] || rc=$?
# BIN, its source file, the package's directory and its executable.
python3 -I - "$ram/build.json" >"$ram/bins.tsv" <<'EOF'
import json, os, sys
for line in open(sys.argv[1], errors="replace"):
    e = json.loads(line) if line.startswith("{") else {}
    if e.get("executable") and (e.get("profile") or {}).get("test") and set(e["target"]["kind"]) & {"lib", "test"}:
        print("\t".join((e["target"]["name"], e["target"]["src_path"], os.path.dirname(e["manifest_path"]), e["executable"])))
EOF
for b in $(awk '{ print $1 }' <<<"$runs" | sort -u); do
    have=$(awk -F'\t' -v b="$b" '$1 == b' "$ram/bins.tsv" | wc -l)
    [[ $have -eq 1 ]] && brc=$rc || brc=127
    printf '%s\t%s\n' "$b" "$brc" >>"$out/build.tsv"
done
[[ $rc -eq 0 ]] || log "build failed: exit $rc"

# mkfs_on NAME SIZE_MIB TYPE MKFS...: NAME's image, formatted and mounted at
# RAM/NAME with a directory d in it; its line in dirs.tsv.
mkfs_on() {
    local n=$1 mib=$2 type=$3 said rc; shift 3
    said=$({ truncate -s "${mib}M" "$ram/img/$n.img" && mkdir "$ram/$n" && sudo -n "$@" "$ram/img/$n.img" </dev/null &&
        sudo -n mount -t "$type" -o loop "$ram/img/$n.img" "$ram/$n" && sudo -n mkdir "$ram/$n/d"; } 2>&1)
    rc=$?
    printf '%s\t%s\t%s\n' "$n" "$rc" "$(tr '\n\t' '  ' <<<"$said" | tail -c 300)" >>"$out/dirs.tsv"
    [[ $rc -eq 0 ]]
}
env=()
mkfs_on ext4 128 ext4 mkfs.ext4 -q -F && env+=(BKO_TEST_FIEMAP_DIR="$ram/ext4/d")
mkfs_on btrfs 256 btrfs mkfs.btrfs -q -f && env+=(BKO_TEST_BTRFS_DIR="$ram/btrfs/d")
mkfs_on jfs 128 jfs mkfs.jfs -q && env+=(BKO_TEST_GENERIC_SEEK_HOLE_DIR="$ram/jfs/d")
mkfs_on bcachefs 256 bcachefs mkfs.bcachefs -q && env+=(BKO_BCACHEFS_TEST_DIR="$ram/bcachefs/d")
said=$({ truncate -s 256M "$ram/img/zfs.img" &&
    sudo -n zpool create -o cachefile=none -O compression=lz4 -m "$ram/zfs" "$pool" "$ram/img/zfs.img" &&
    sudo -n mkdir "$ram/zfs/d"; } 2>&1)
rc=$?
printf 'zfs\t%s\t%s\n' "$rc" "$(tr '\n\t' '  ' <<<"$said" | tail -c 300)" >>"$out/dirs.tsv"
[[ $rc -eq 0 ]] && env+=(BKO_TEST_ZFS_DIR="$ram/zfs/d")
log "file systems: $(awk -F'\t' '{ printf "%s%s ", $1, ($2 == 0 ? "" : " (failed)") }' "$out/dirs.tsv")"

while read -r b t fs; do
    IFS=$'\t' read -r _ _ dir exe < <(awk -F'\t' -v b="$b" '$1 == b' "$ram/bins.tsv")
    echo "=== $t" >>"$out/run-$b.log"
    tmp=$ram/tmp
    if [[ $fs != - ]]; then tmp=$ram/$fs/d; fi
    if [[ -z $exe ]]; then echo "not run: no test binary $b" >>"$out/run-$b.log"; continue; fi
    if [[ ! -d $tmp ]]; then echo "not run: no $fs here (dirs.tsv)" >>"$out/run-$b.log"; continue; fi
    t0=$(date +%s)
    (cd "$dir" && sudo -n env PATH=/usr/sbin:/usr/bin:/sbin:/bin TMPDIR="$tmp" HOME="$ram/home" LC_ALL=C.UTF-8 \
        INSTA_UPDATE=no "${env[@]}" timeout -k 10 1200 "$exe" --exact "$t" --show-output --test-threads=1) \
        >>"$out/run-$b.log" 2>&1 </dev/null
    printf '%s\t%s\t%s\t%s\n' "$b" "$t" "$?" "$(( $(date +%s) - t0 ))" >>"$out/run.tsv"
done <<<"$runs"
log "ran $(wc -l <"$out/run.tsv" 2>/dev/null) tests as root"

# For the root-list need: the tests that may return early and don't say so, from
# the source; and the m run's skips of the same commit (fork-tests.sh's), from
# what they printed.
while IFS=$'\t' read -r b root _ exe; do
    "$exe" --list --format terse 2>/dev/null </dev/null | sed -n 's/: test$//p' |
        awk -v b="$b" -v r="$root" '{ print b "\t" r "\t" $0 }'
done <"$ram/bins.tsv" >"$ram/tests.tsv"
python3 -I "$here/rust-quiet-tests.py" "$ram/tests.tsv" >"$ram/quiet.tsv" && cp "$ram/quiet.tsv" "$out/quiet.tsv" ||
    rm -f "${out:?}/quiet.tsv"     # (a failed copy leaves a cut one, which would pass)
# Another run may test this commit as m again meanwhile (fork-tests.sh --force):
# audit-host.sh holds .lock for its whole run, deletes exit first and writes it
# last.  So a run without its exit 0 is waited for, until 45 minutes into this
# job (the layer's timeout_s is 60), and one that began while its files were read
# is too.  It takes the target's lock after .lock: that one is let go first, or
# each would wait for the other.  .lock is let go at once: audit-host.sh doesn't
# wait for it, it fails.
flock -u 8
ended() { [[ $(cat "$mrun/exit" 2>/dev/null) == 0 && -s $mrun/results.tsv ]]; }     # audit-lib.sh's done_on
while :; do
    why=""
    if [[ -d $mrun ]] && ! ended; then
        log "the m run at $mrun hasn't ended well: waiting for it if it still runs"
        flock -s -w $((SECONDS < 2700 ? 2700 - SECONDS : 0)) "$mrun/.lock" true || { why="the run at $mrun still goes on"; break; }
    fi
    if ! grep -qx "commit=$commit" "$mrun/info.txt" 2>/dev/null; then
        echo "no m run of rustic_core $commit here ($mrun): root-list not checked" >"$out/skips.none"
        break
    elif ! ended; then
        if [[ -e $mrun/exit ]]; then why="the run at $mrun ended with exit $(cat "$mrun/exit")"; else why="the run at $mrun was stopped"; fi
        [[ -s $mrun/results.tsv ]] || why+=" and has no results.tsv"
        break
    fi
    # A test program shows what its tests printed as it ends: the skips of one that was killed, or wasn't built, are
    # lost.  results.py has a #bin or #build row for most (not when a test's child process printed a "test result" and
    # another test failed: then one is missing for a "running N tests"); cargo's exit is 101 when a test failed.
    cut=$(cat "$mrun"/{test,doctest,walkdir}.log 2>/dev/null | awk -F'\t' '
        NF == 3 && ($1 ~ /^#(bin|build)$/ && $3 == "fail" || $1 ~ /^cargo test/ && $2 !~ /^(0|101)$/) { print $1, $2; bad = 1; exit }
        /^running [0-9]+ tests?$/ { n++ }
        /^test result: / { n-- }
        END { if (n && !bad) print "one has no test result" }' "$mrun/results.tsv" "$mrun/steps.tsv" -)
    if [[ -n $cut ]]; then
        why="not all test programs of $mrun were built and got to their end: $cut"
    elif ! grep -qx "successes:" "$mrun/test.log" 2>/dev/null; then
        echo "the m run at $mrun didn't show what its tests printed: root-list not checked" >"$out/skips.none"
    else
        # (whole or not at all: an empty one says that m skipped nothing)
        python3 -I - "$mrun" >"$ram/skips.tsv" 2>"$ram/skips.err" <<'EOF' && cp "$ram/skips.tsv" "$out/skips.tsv" 2>>"$ram/skips.err"
import json, os, sys
said = json.load(open(os.path.join(sys.argv[1], "details.json")))
for line in open(os.path.join(sys.argv[1], "results.tsv"), errors="replace"):
    suite, test, st = line.rstrip("\n").split("\t")
    if st == "skip" and not suite.startswith("#"):
        print("%s\t%s\t%s" % (suite, test, " ".join(said.get(suite + "\t" + test, "").split())[:300]))
EOF
        [[ $? -eq 0 ]] || why="$(tail -n 1 "$ram/skips.err") ($mrun)"
    fi
    ended && break
    rm -f "${out:?}/skips.tsv" "${out:?}/skips.none"     # it began again while it was read
done
[[ -z $why ]] || { rm -f "${out:?}/skips.tsv"; log "the m run's skips can't be read: $why"; }
log "done; results in $out"
exit 0
