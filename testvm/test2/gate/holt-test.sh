#!/usr/bin/env bash
# GateTest2's gate:holt layer (testvm/test2/gate/layers.json): holt's MSRV
# check, its cargo test, the golden plans of the dump corpus and redact_dumps,
# all in RAM.
#
# Usage (on a KVM test host, as m, from a private copy, under
# ~/backotter-work/cmp-run.sh --reserve 7 4; t2lib/gate.py starts it so):
#   holt-test.sh --out DIR [--ram DIR] [--raw DIR] [--holt DIR] [--no-spec WHY]
#   holt-test.sh --check [--holt DIR]
#
#   --out DIR   the layer's results, on this host (HOST_ROOT/runs/RUN/gate/holt):
#               steps.tsv, info.txt, msrv.log, haiku.log, cargo-test.log, golden.log,
#               plans/ (diff.json and the differing GUEST.plan files),
#               redact-corpus.log, redact-raw.tsv; private/ (0700) keeps
#               what must stay here (redact_dumps' messages on the raw dumps)
#   --ram DIR   the reserved RAM directory (default /mnt/bko-ram/t2g-holt-PID):
#               CARGO_TARGET_DIR and TMPDIR.  Made here, removed at the end
#               however the run ends
#   --raw DIR   the raw dumps (HOST_ROOT/h1-raw, Chopin only): redact_dumps
#               runs over them too; only per-guest ok or FAIL leaves private/
#   --holt DIR  the holt tree (default: the copy's, ../../../holt from here), with
#               docs/design/holt-json.md, docs/audit-ledger.md and mondo/
#               beside it (HOLT/..: gate.py puts the copy's commit's there)
#   --no-spec WHY
#               leave out the test that compares holt's codes with
#               holt-json.md, the_spec_lists_every_code (gate.py: the codes have
#               uncommitted edits, and the file is a commit's); WHY goes into
#               info.txt
#   --check     resolve and check the toolchains as a run would (the refusals
#               below), print them, the build's settings and each step's command,
#               run nothing
#
# Toolchains: every cargo step runs on one pinned rustup toolchain, the same
# on every host whatever its rustup default (cargo +TOOLCHAIN, with
# RUSTUP_AUTO_INSTALL=0):
#   HOLT_RUST_TOOLCHAIN  the steps' toolchain (default 1.95.0, the same literal
#                        as testvm/holt-warm's and testvm/holttest1d/build-holt.sh's
#                        HOLT_RUST_TOOLCHAIN default: change them together)
#   HOLT_MSRV_TOOLCHAIN  the msrv step's toolchain (default 1.95.0); its rustc's
#                        major.minor must be holt/Cargo.toml's rust-version
#                        (and holt/clippy.toml's msrv): a bump of one without
#                        the other refuses
#   HOLT_HAIKU_TOOLCHAIN the haiku step's toolchain (default 1.94.1, the newest
#                        Rust that HaikuPorts has).  Remove the step, here and in
#                        rescue-test.sh, with build-holt.sh's no_floor
#   The first two are 1.95.0 now, so the msrv step proves nothing more than cargo-test
#   does.  It counts again once HOLT_RUST_TOOLCHAIN moves on alone.  A new
#   floor moves together: rust-version (holt, rescue, backup, mondo,
#   testvm/og2/targets), clippy's msrv (their clippy.toml files and
#   testvm/audit/rust/holt-lints.txt), HOLT_MSRV_TOOLCHAIN (here and in
#   rescue-test.sh) and FLOOR (testvm/audit/rust-lint-host.sh, audit-hosts.py).
#
# The build: the dev profile, at opt-level 1 and with line tables as its only debug
# information (CARGO_PROFILE_DEV_*, exported here for every cargo step: they share
# one target directory).  Nearly all of the layer's time was unoptimised test code
# running: 3,594 s on Cinqcent in the night to 2026-12-28, 1,185 s of it one test of
# tests/odd_numbers.rs.  Optimised, the layer took 809 s on a busy Czerny that day
# (the build 202 s, the library's tests 463 s, odd_numbers 93 s), and 843 s
# on Cage, against 1,711 s there an hour before.  Debug assertions and overflow checks
# stay on, as odd_numbers needs (it looks for the panic of a sum that wrapped): the
# dev profile has them at any opt-level.
#
# Steps, each with its exit and seconds in steps.tsv (STEP RC SECS NOTE):
#   msrv           cargo +MSRV check --locked --offline --lib --bins: the library
#                  and binaries (not the tests) still build on holt's declared
#                  rust-version
#   haiku          the same with cargo +HAIKU check --ignore-rust-version: they
#                  still build with Haiku's own Rust, which is older
#                  (code for Haiku alone isn't compiled here)
#   cargo-test     BKO_HOLT_NEED_SPEC=1 cargo test --locked --offline
#                  --no-fail-fast -- --skip golden_  (every target, also after
#                  one that failed; the golden plans' tests are the next
#                  step's; without docs/design/holt-json.md the test that reads
#                  it fails, unless --no-spec)
#   pinned         cargo test --no-fail-fast -- --ignored --exact NAME...: the
#                  ignored tests that pin an open bug, by cargo-test's own list
#                  ("ignored, ID: WHY", holt/tests/suite.rs's forms).  Each must
#                  still fail (the judge says so): the good exit is 101, and it
#                  ends at 600 s
#   golden-plans   BKO_HOLT_GOLDEN=report BKO_HOLT_PLANS_OUT=OUT/plans
#                  cargo test --test golden_plans -- --nocapture: differences
#                  go to plans/diff.json, only invariant violations fail
#   redact-raw     BKO_HOLT_DUMPS=RAW cargo test --test redact_dumps (--raw)
#   redact-corpus  BKO_HOLT_DUMPS=holt/tests/corpus cargo test --test redact_dumps
# A step whose test file, corpus or raw dumps aren't there is "skip" with
# the reason as its NOTE.  audit-ledger.md: docs/'s, whose open findings the
# judge knows the pinned bugs by.  info.txt: the copy's COMMIT, toolchain, rustc and
# cargo (the steps' toolchain), msrv_toolchain, msrv_rustc, msrv_cargo,
# rust_version, haiku_rustc, no_spec (--no-spec's WHY), step.NAME (the toolchain each step
# ran on, with its rustc), the RAM directory's peak (ram_peak_kib, sampled every
# 0.2 s).
#
# Exit: 0 when every step ran to its end (steps.tsv says how each went);
# 2 when it refused (no cargo, a cargo that isn't rustup's proxy, a toolchain
# not installed, an MSRV toolchain that isn't holt's rust-version, no --out,
# no holt tree).
#
#   CARGO   the cargo to use (default ~/.cargo/bin/cargo, then PATH's): rustup's
#           proxy, with rustup and rustc beside it

set -u
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "holt-test: $*" >&2; exit 2; }
log() { echo "$(date -u '+%H:%M:%S') holt-test: $*"; }

out="" ram="" raw="" holt=$here/../../../holt check="" no_spec=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --out) out=${2:-}; shift 2 ;;
        --ram) ram=${2:-}; shift 2 ;;
        --raw) raw=${2:-}; shift 2 ;;
        --holt) holt=${2:-}; shift 2 ;;
        --no-spec) no_spec=${2:-}; [[ -n $no_spec ]] || die "--no-spec says why"; shift 2 ;;
        --check) check=1; shift ;;
        *) die "usage: holt-test.sh --out DIR [--ram DIR] [--raw DIR] [--holt DIR] [--no-spec WHY] | --check [--holt DIR]" ;;
    esac
done
[[ -n $out || -n $check ]] || die "no --out DIR"
[[ -f $holt/Cargo.toml ]] || die "no holt tree at $holt"
holt=$(cd "$holt" && pwd)
[[ -z $raw || ! -d $raw ]] || raw=$(cd "$raw" && pwd)

# The toolchains: rustup's, pinned, never the host's default nor another cargo.
tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}
msrv_tc=${HOLT_MSRV_TOOLCHAIN:-1.95.0}
haiku_tc=${HOLT_HAIKU_TOOLCHAIN:-1.94.1}
cargo=${CARGO:-$HOME/.cargo/bin/cargo}
[[ -x $cargo ]] || cargo=$(command -v cargo) || die "no cargo (~/.cargo/bin/cargo, CARGO)"
rustup=$(dirname "$cargo")/rustup rustc=$(dirname "$cargo")/rustc
[[ -x $rustup && -x $rustc ]] ||
    die "$cargo isn't rustup's proxy (no rustup and rustc beside it): gate:holt pins its toolchains through rustup (https://rustup.rs; CARGO)"
# A rustup proxy takes +TOOLCHAIN over every default and override; none of these
# may slip another compiler under it.  RUSTUP_AUTO_INSTALL=0: a missing toolchain
# fails, it isn't fetched.
unset RUSTUP_TOOLCHAIN RUSTC RUSTDOC RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER \
    CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTDOC
export RUSTUP_AUTO_INSTALL=0
for t in "$tc" "$msrv_tc" "$haiku_tc"; do
    [[ $t =~ ^[A-Za-z0-9._-]+$ ]] || die "bad toolchain name $t (HOLT_RUST_TOOLCHAIN, HOLT_MSRV_TOOLCHAIN, HOLT_HAIKU_TOOLCHAIN)"
done
tc_rustc=$("$rustc" "+$tc" -V 2>/dev/null) && tc_cargo=$("$cargo" "+$tc" -V 2>/dev/null) &&
    [[ $tc_rustc == "rustc "* && $tc_cargo == "cargo "* ]] ||
    die "no Rust $tc (HOLT_RUST_TOOLCHAIN) through rustup's $cargo: rustup toolchain install $tc --profile minimal"
msrv_rustc=$("$rustc" "+$msrv_tc" -V 2>/dev/null) && msrv_cargo=$("$cargo" "+$msrv_tc" -V 2>/dev/null) &&
    [[ $msrv_rustc == "rustc "* && $msrv_cargo == "cargo "* ]] ||
    die "no Rust $msrv_tc (HOLT_MSRV_TOOLCHAIN) through rustup's $cargo: rustup toolchain install $msrv_tc --profile minimal"
haiku_rustc=$("$rustc" "+$haiku_tc" -V 2>/dev/null) && haiku_cargo=$("$cargo" "+$haiku_tc" -V 2>/dev/null) &&
    [[ $haiku_rustc == "rustc "* && $haiku_cargo == "cargo "* ]] ||
    die "no Rust $haiku_tc (HOLT_HAIKU_TOOLCHAIN) through rustup's $cargo: rustup toolchain install $haiku_tc --profile minimal"
# holt's promise ([package] rust-version) and the toolchain that checks it agree to the minor.
rv=$(awk '/^[ \t]*\[/ { p = ($0 ~ /^[ \t]*\[package\][ \t]*$/) }
          p && /^[ \t]*rust-version[ \t]*=/ { s = $0; sub(/^[^=]*=[ \t]*"/, "", s); sub(/".*/, "", s); print s; exit }' "$holt/Cargo.toml")
[[ $rv =~ ^([0-9]+)\.([0-9]+)(\.[0-9]+)?$ ]] || die "no rust-version in $holt/Cargo.toml's [package] (got '$rv')"
rv_mm=${BASH_REMATCH[1]}.${BASH_REMATCH[2]}
[[ $msrv_rustc =~ ^rustc\ ([0-9]+)\.([0-9]+)\. ]] || die "can't read Rust $msrv_tc's version: $msrv_rustc"
msrv_mm=${BASH_REMATCH[1]}.${BASH_REMATCH[2]}
[[ $msrv_mm == "$rv_mm" ]] ||
    die "the MSRV toolchain $msrv_tc is Rust $msrv_mm, holt/Cargo.toml's rust-version is $rv: move HOLT_MSRV_TOOLCHAIN's default here (and holt/clippy.toml's msrv) with the rust-version"

export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only     # (the header says why)
C=("$cargo" "+$tc" test --locked --offline)
left_out=(--skip golden_)     # of cargo-test
[[ -z $no_spec ]] || left_out+=(--skip the_spec_lists_every_code)
M=("$cargo" "+$msrv_tc" check --locked --offline --lib --bins)
H=("$cargo" "+$haiku_tc" check --ignore-rust-version --locked --offline --lib --bins)
if [[ -n $check ]]; then
    printf '%s\n' "holt=$holt" "toolchain=$tc" "rustc=$tc_rustc" "cargo=$tc_cargo" \
        "msrv_toolchain=$msrv_tc" "msrv_rustc=$msrv_rustc" "msrv_cargo=$msrv_cargo" "rust_version=$rv" \
        "CARGO_PROFILE_DEV_OPT_LEVEL=$CARGO_PROFILE_DEV_OPT_LEVEL" "CARGO_PROFILE_DEV_DEBUG=$CARGO_PROFILE_DEV_DEBUG" \
        "msrv: ${M[*]}" "cargo-test: ${C[*]} --no-fail-fast -- ${left_out[*]}" \
        "pinned: ${C[*]} --no-fail-fast -- --ignored --exact NAME..." \
        "haiku: ${H[*]}" \
        "golden-plans: ${C[*]} --test golden_plans -- --nocapture" \
        "redact-raw: ${C[*]} --test redact_dumps -- --nocapture" \
        "redact-corpus: ${C[*]} --test redact_dumps -- --nocapture"
    exit 0
fi
[[ -n $ram ]] || ram=/mnt/bko-ram/t2g-holt-$$
# One new directory right under /mnt/bko-ram (the EXIT trap removes it): no "..", no
# deeper path, no dot name such as .reserve.
[[ $ram =~ ^/mnt/bko-ram/[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "--ram must be one directory name under /mnt/bko-ram (RAM only): $ram"
mountpoint -q /mnt/bko-ram || die "no /mnt/bko-ram"
[[ ! -e $ram ]] || die "$ram is there already: another run's"

mkdir -p "$out" "$out/plans" "$out/private" || die "can't make $out"
chmod 700 "$out/private"
rm -f "$out/steps.tsv" "$out/info.txt" "$out/audit-ledger.md"
cp "$holt/../docs/audit-ledger.md" "$out/" 2>/dev/null     # (none: the judge says so)
mkdir -p "$ram/target" "$ram/tmp" "$ram/plans" || die "can't make $ram"
# What a RAM directory holds, in KiB, as du -sk counts it: allocated blocks, which is
# what tmpfs spends (sparse images count only their data), each inode once.  Not du:
# it reads the directories, a read sets a directory's atime on a relatime mount, and
# a test that had just set one then found "now" in it.  O_NOATIME leaves it as it is.
# TOP alone: print it.  TOP PEAK: put the highest so far into PEAK, every 0.2 s, for
# as long as this script lives.  What goes away or can't be opened isn't counted.
walk='
import os, sys, time
FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | getattr(os, "O_NOATIME", 0)   # (macOS has none: the unit tests)

def kib(top):
    blocks, seen, todo = os.lstat(top).st_blocks, set(), [top]
    while todo:
        path = todo.pop()
        try:
            fd = os.open(path, FLAGS)
        except OSError:
            continue
        try:
            with os.scandir(fd) as entries:
                for e in entries:
                    try:
                        st = e.stat(follow_symlinks=False)
                    except OSError:
                        continue
                    if e.is_dir(follow_symlinks=False):
                        todo.append(path + "/" + e.name)
                    elif st.st_nlink > 1:
                        if st.st_ino in seen:
                            continue
                        seen.add(st.st_ino)
                    blocks += st.st_blocks
        except OSError:
            pass
        finally:
            os.close(fd)
    return blocks // 2

if len(sys.argv) == 2:
    print(kib(sys.argv[1]))
    sys.exit()
top, out = sys.argv[1:]
peak, parent = 0, os.getppid()
while os.getppid() == parent:
    k = kib(top)
    if k > peak:
        try:
            with open(out + ".new", "w") as f:
                print(k, file=f)
            os.replace(out + ".new", out)
            peak = k
        except OSError:
            pass
    time.sleep(0.2)
'
sampler=""
cleanup() {
    trap '' INT TERM HUP     # the stop's second signal must not cut this short
    local k p
    [[ -z $sampler ]] || kill "$sampler" 2>/dev/null
    wait 2>/dev/null
    # One sample more at the end: a run shorter than the interval has had only its first.
    k=$(python3 -ISc "$walk" "$ram" 2>/dev/null) p=$(cat "$ram/.peak" 2>/dev/null)
    [[ ${k:-0} -gt ${p:-0} ]] && p=$k
    echo "ram_peak_kib=${p:-0}" >>"$out/info.txt"
    rm -rf "$ram"
}
trap cleanup EXIT
trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP
# The RAM directory's peak, every 0.2 s: the tests' temporary trees come and
# go within seconds, and a 10 s sampler read 3.3 and 8.7 GiB of a 19 GiB peak.
python3 -ISc "$walk" "$ram" "$ram/.peak" 2>/dev/null &
sampler=$!

export CARGO_TARGET_DIR=$ram/target TMPDIR=$ram/tmp CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0
export PYTHONDONTWRITEBYTECODE=1
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER BKO_HOLT_DUMPS BKO_HOLT_DUMPS_ALL BKO_HOLT_GOLDEN BKO_HOLT_PLANS_OUT \
    BKO_HOLT_NEED_SPEC BKO_HOLT_NEED_ROOT BS2_PLAN_JOBS
{
    echo "holt=$holt"
    echo "commit=$(head -n 1 "$holt/../COMMIT" 2>/dev/null)"
    echo "toolchain=$tc"
    echo "rustc=$tc_rustc"
    echo "cargo=$tc_cargo"
    echo "msrv_toolchain=$msrv_tc"
    echo "msrv_rustc=$msrv_rustc"
    echo "msrv_cargo=$msrv_cargo"
    echo "rust_version=$rv"
    echo "haiku_rustc=$haiku_rustc"
    [[ -z $no_spec ]] || echo "no_spec=$no_spec"
    echo "host=$(hostname -s)"
    echo "ram=$ram"
} >"$out/info.txt"

# step NAME LOG TC CMD...: CMD in the holt tree, its output in LOG; TC, the
# toolchain CMD names, goes into info.txt with its rustc and cargo.
step() {
    local name=$1 lf=$2 t=$3 t0 rc; shift 3
    if [[ $t == "$msrv_tc" ]]; then
        echo "step.$name=$t: $msrv_rustc; $msrv_cargo" >>"$out/info.txt"
    elif [[ $t == "$haiku_tc" ]]; then
        echo "step.$name=$t: $haiku_rustc; $haiku_cargo" >>"$out/info.txt"
    else
        echo "step.$name=$t: $tc_rustc; $tc_cargo" >>"$out/info.txt"
    fi
    log "start $name ($t)"
    t0=$(date +%s)
    (cd "$holt" && "$@") >"$lf" 2>&1 </dev/null
    rc=$?
    printf '%s\t%s\t%s\t%s\n' "$name" "$rc" "$(( $(date +%s) - t0 ))" "" >>"$out/steps.tsv"
    log "end $name: exit $rc, $(( $(date +%s) - t0 ))s"
    return 0
}
skip() {  # NAME WHY
    printf '%s\tskip\t0\t%s\n' "$1" "$2" >>"$out/steps.tsv"
    log "skip $1: $2"
}
has_dumps() { [[ -d $1 ]] && [[ -n $(find "$1" -name src.json -print -quit 2>/dev/null) ]]; }

step msrv "$out/msrv.log" "$msrv_tc" "${M[@]}"
step haiku "$out/haiku.log" "$haiku_tc" "${H[@]}"
step cargo-test "$out/cargo-test.log" "$tc" env BKO_HOLT_NEED_SPEC=1 "${C[@]}" --no-fail-fast -- "${left_out[@]}"
pins=()
while IFS= read -r t; do pins+=("$t"); done < <(
    sed -nE 's/^test ([^ ]+) \.\.\. ignored, (og2 [0-9a-f]{16}|[a-z][a-z0-9]*-[0-9]+): .*/\1/p' "$out/cargo-test.log" | sort -u)
if [[ ${#pins[@]} -gt 0 ]]; then
    step pinned "$out/pinned.log" "$tc" timeout -k 10 600 "${C[@]}" --no-fail-fast -- --ignored --exact "${pins[@]}"
else
    skip pinned "cargo-test.log names no test that pins a bug"
fi
if [[ -f $holt/tests/golden_plans.rs ]]; then
    step golden-plans "$out/golden.log" "$tc" env BKO_HOLT_GOLDEN=report BKO_HOLT_PLANS_OUT="$ram/plans" \
        "${C[@]}" --test golden_plans -- --nocapture
    cp -p "$ram/plans/"* "$out/plans/" 2>/dev/null
else
    skip golden-plans "no holt/tests/golden_plans.rs in this tree (H1's)"
fi
if [[ -z $raw ]]; then
    skip redact-raw "no raw dumps given (--raw)"
elif ! has_dumps "$raw"; then
    skip redact-raw "no src.json under $raw"
else
    # Its messages can name a raw dump's identifiers: they stay in private/.
    step redact-raw "$out/private/redact-raw.log" "$tc" env BKO_HOLT_DUMPS="$raw" \
        "${C[@]}" --test redact_dumps -- --nocapture
    chmod 600 "$out/private/redact-raw.log"
    awk -v raw="$raw/" '
        /^(ok|FAIL)  +/ { p = $2; sub(":$", "", p); sub("^" raw, "", p); sub("/src\\.json$", "", p)
                          print p "\t" $1 }' "$out/private/redact-raw.log" >"$out/redact-raw.tsv"
fi
if has_dumps "$holt/tests/corpus"; then
    step redact-corpus "$out/redact-corpus.log" "$tc" env BKO_HOLT_DUMPS="$holt/tests/corpus" \
        "${C[@]}" --test redact_dumps -- --nocapture
else
    skip redact-corpus "no holt/tests/corpus/*/src.json in this tree (H1's)"
fi
log "done; results in $out"
exit 0
