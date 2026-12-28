#!/usr/bin/env bash
# GateTest2's gate:rescue layer (testvm/test2/gate/layers.json): bko-rescue's
# MSRV check, its cargo test and the terminal tests that need no person, all
# in RAM.
#
# Usage (on a KVM test host, as m, from a private copy with rescue/ beside its
# holt/ and testvm/, under ~/backotter-work/cmp-run.sh --reserve 1 4;
# t2lib/gate.py puts the commit's rescue/ there and starts it so):
#   rescue-test.sh --out DIR [--ram DIR] [--rescue DIR]
#   rescue-test.sh --check [--rescue DIR]
#
#   --out DIR     the layer's results, on this host (HOST_ROOT/runs/RUN/gate/
#                 rescue): steps.tsv, info.txt and STEP.log of each step
#   --ram DIR     the reserved RAM directory (default /mnt/bko-ram/t2g-rescue-PID):
#                 CARGO_TARGET_DIR and the tests' own files.  Made here,
#                 removed at the end however the run ends
#   --rescue DIR  the rescue tree (default: the copy's, ../../../rescue from
#                 here); holt/ and testvm/rescue are the ones beside it
#   --check       resolve and check the toolchains as a run would (the refusals
#                 below), print them and each step's command, run nothing
#
# Toolchains: as holt-test.sh's, every cargo step runs on one pinned rustup
# toolchain, whatever the host's default (cargo +TOOLCHAIN, with
# RUSTUP_AUTO_INSTALL=0):
#   HOLT_RUST_TOOLCHAIN  the steps' toolchain (default 1.95.0, the literal of
#                        holt-test.sh and of testvm/holttest1d/build-holt.sh,
#                        which builds the shipped bko-rescue with it: change
#                        them together)
#   HOLT_MSRV_TOOLCHAIN  the msrv step's toolchain (default 1.95.0, as
#                        holt-test.sh's: see there); its rustc's
#                        major.minor must be rescue/Cargo.toml's rust-version
#   HOLT_HAIKU_TOOLCHAIN the haiku step's toolchain (default 1.94.1, as
#                        holt-test.sh's: see there)
#
# Steps, each with its exit and seconds in steps.tsv (STEP RC SECS NOTE), and
# each run whatever the ones before it did:
#   msrv        cargo +MSRV check --locked --offline --lib --bins: bko-rescue
#               still builds on its declared rust-version
#   haiku       the same with cargo +HAIKU check --ignore-rust-version: it still
#               builds with Haiku's own Rust, which is older
#   cargo-test  cargo test --locked --offline --no-fail-fast: every target,
#               those after a failed one too
#   build       cargo build --locked --offline: the bko-rescue the terminal
#               tests drive
#   pty-test, demo-test, app-test
#               testvm/rescue/STEP.py on that bko-rescue, on ptys of its own
#               (rescue/README.md, "Building and testing"), each at most
#               RESCUE_STEP_S seconds
# A step that couldn't run (no bko-rescue built, no such test in the tree) is
# "skip" with the reason as its NOTE; the judge (t2lib/gate_judge_rescue.py)
# fails it.  The goldens are checked (BKO_RESCUE_GOLDEN's default) and the
# fuzz-style tests run their default cases, whatever the caller's environment
# says.  info.txt: rescue/'s commit, toolchain, rustc and cargo (the steps'
# toolchain), msrv_toolchain, msrv_rustc, msrv_cargo, rust_version, haiku_rustc, python,
# step.NAME (the toolchain each cargo step ran on, with its rustc), the RAM
# directory's peak (ram_peak_kib, sampled every 0.2 s).
#
# TMPDIR is in the RAM directory too, by a short second name, /tmp/rXXX (a
# link, removed at the end): a screen the app's tests check shows a path under
# it and cuts one that is long.  With a 7-digit PID and 3 digits of its count in
# that path, TMPDIR may have 18 characters (rescue/src/app/tests.rs, scratch());
# keep it to 10, for margin.
#
# Exit: 0 when every step ran to its end or is a "skip" (steps.tsv says how
# each went); 2 when it refused (no cargo, a cargo that isn't rustup's proxy, a
# toolchain not installed, an MSRV toolchain that isn't rescue's rust-version,
# no --out, no rescue tree, no python3).
#
#   CARGO          the cargo to use (default ~/.cargo/bin/cargo, then PATH's):
#                  rustup's proxy, with rustup and rustc beside it
#   RESCUE_STEP_S  the most seconds one terminal test may take (default 600; the
#                  longest took 136 s on an idle small host, 2026-12-23):
#                  past it the test is ended (exit 124), and the next one runs
set -u
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "rescue-test: $*" >&2; exit 2; }
log() { echo "$(date -u '+%H:%M:%S') rescue-test: $*"; }

out="" ram="" rescue=$here/../../../rescue check=""
while [[ $# -gt 0 ]]; do
    case $1 in
        --out) out=${2:-}; shift 2 ;;
        --ram) ram=${2:-}; shift 2 ;;
        --rescue) rescue=${2:-}; shift 2 ;;
        --check) check=1; shift ;;
        *) die "usage: rescue-test.sh --out DIR [--ram DIR] [--rescue DIR] | --check [--rescue DIR]" ;;
    esac
done
[[ -n $out || -n $check ]] || die "no --out DIR"
[[ -f $rescue/Cargo.toml ]] || die "no rescue tree at $rescue"
rescue=$(cd "$rescue" && pwd)
ttys=$rescue/../testvm/rescue
step_s=${RESCUE_STEP_S:-600}
[[ $step_s =~ ^[1-9][0-9]*$ ]] || die "RESCUE_STEP_S is no number of seconds: $step_s"
python=$(python3 -V 2>&1) || die "no python3"

# The toolchains: rustup's, pinned, never the host's default nor another cargo.
tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}
msrv_tc=${HOLT_MSRV_TOOLCHAIN:-1.95.0}
haiku_tc=${HOLT_HAIKU_TOOLCHAIN:-1.94.1}
cargo=${CARGO:-$HOME/.cargo/bin/cargo}
[[ -x $cargo ]] || cargo=$(command -v cargo) || die "no cargo (~/.cargo/bin/cargo, CARGO)"
rustup=$(dirname "$cargo")/rustup rustc=$(dirname "$cargo")/rustc
[[ -x $rustup && -x $rustc ]] ||
    die "$cargo isn't rustup's proxy (no rustup and rustc beside it): gate:rescue pins its toolchains through rustup (https://rustup.rs; CARGO)"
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
# bko-rescue's promise ([package] rust-version) and the toolchain that checks it agree to the minor.
rv=$(awk '/^[ \t]*\[/ { p = ($0 ~ /^[ \t]*\[package\][ \t]*$/) }
          p && /^[ \t]*rust-version[ \t]*=/ { s = $0; sub(/^[^=]*=[ \t]*"/, "", s); sub(/".*/, "", s); print s; exit }' "$rescue/Cargo.toml")
[[ $rv =~ ^([0-9]+)\.([0-9]+)(\.[0-9]+)?$ ]] || die "no rust-version in $rescue/Cargo.toml's [package] (got '$rv')"
rv_mm=${BASH_REMATCH[1]}.${BASH_REMATCH[2]}
[[ $msrv_rustc =~ ^rustc\ ([0-9]+)\.([0-9]+)\. ]] || die "can't read Rust $msrv_tc's version: $msrv_rustc"
msrv_mm=${BASH_REMATCH[1]}.${BASH_REMATCH[2]}
[[ $msrv_mm == "$rv_mm" ]] ||
    die "the MSRV toolchain $msrv_tc is Rust $msrv_mm, rescue/Cargo.toml's rust-version is $rv: move HOLT_MSRV_TOOLCHAIN's default here with the rust-version"

M=("$cargo" "+$msrv_tc" check --locked --offline --lib --bins)
H=("$cargo" "+$haiku_tc" check --ignore-rust-version --locked --offline --lib --bins)
C=("$cargo" "+$tc" test --locked --offline --no-fail-fast)
B=("$cargo" "+$tc" build --locked --offline)
T=(pty-test demo-test app-test)
if [[ -n $check ]]; then
    printf '%s\n' "rescue=$rescue" "toolchain=$tc" "rustc=$tc_rustc" "cargo=$tc_cargo" \
        "msrv_toolchain=$msrv_tc" "msrv_rustc=$msrv_rustc" "msrv_cargo=$msrv_cargo" "rust_version=$rv" \
        "python=$python" "msrv: ${M[*]}" "haiku: ${H[*]}" "cargo-test: ${C[*]}" "build: ${B[*]}"
    for t in "${T[@]}"; do echo "$t: python3 testvm/rescue/$t.py bko-rescue"; done
    exit 0
fi
[[ -n $ram ]] || ram=/mnt/bko-ram/t2g-rescue-$$
# One new directory right under /mnt/bko-ram (the EXIT trap removes it): no "..", no
# deeper path, no dot name such as .reserve.
[[ $ram =~ ^/mnt/bko-ram/[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "--ram must be one directory name under /mnt/bko-ram (RAM only): $ram"
mountpoint -q /mnt/bko-ram || die "no /mnt/bko-ram"
[[ ! -e $ram ]] || die "$ram is there already: another run's"

mkdir -p "$out" || die "can't make $out"
out=$(cd "$out" && pwd)
rm -f "$out/steps.tsv" "$out/info.txt"
mkdir -p "$ram/target" "$ram/tmp" || die "can't make $ram"
sampler="" tmp=""
cleanup() {
    trap '' INT TERM HUP     # the stop's second signal must not cut this short
    local k p
    [[ -z $sampler ]] || kill "$sampler" 2>/dev/null
    wait 2>/dev/null
    # One sample more at the end: a run shorter than the interval has had only its first.
    k=$(du -sk "$ram" 2>/dev/null | cut -f1) p=$(cat "$ram/.peak" 2>/dev/null)
    [[ ${k:-0} -gt ${p:-0} ]] && p=$k
    echo "ram_peak_kib=${p:-0}" >>"$out/info.txt"
    [[ -z $tmp || ! -L $tmp ]] || rm -f "$tmp"
    rm -rf "$ram"
}
trap cleanup EXIT
trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP
# The RAM directory's peak, every 0.2 s, as holt-test.sh's.
( peak=0; while :; do
      k=$(du -sk "$ram" 2>/dev/null | cut -f1)
      [[ ${k:-0} -gt $peak ]] && { peak=$k; echo "$peak" >"$ram/.peak.new" && mv -f "$ram/.peak.new" "$ram/.peak"; }
      sleep 0.2
  done ) &
sampler=$!

tmp=$(mktemp -u /tmp/rXXX) && ln -s "$ram/tmp" "$tmp" && [[ -L $tmp ]] || die "can't give $ram/tmp a short name in /tmp"
export CARGO_TARGET_DIR=$ram/target TMPDIR=$tmp CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0
export PYTHONDONTWRITEBYTECODE=1
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER BKO_RESCUE_GOLDEN BKO_RESCUE_FUZZ BKO_RESCUE_RUN_DIR
bin=$ram/target/debug/bko-rescue
{
    echo "rescue=$rescue"
    echo "commit=$(head -n 1 "$rescue/T2-COMMIT" 2>/dev/null)"
    echo "toolchain=$tc"
    echo "rustc=$tc_rustc"
    echo "cargo=$tc_cargo"
    echo "msrv_toolchain=$msrv_tc"
    echo "msrv_rustc=$msrv_rustc"
    echo "msrv_cargo=$msrv_cargo"
    echo "rust_version=$rv"
    echo "haiku_rustc=$haiku_rustc"
    echo "python=$python"
    echo "host=$(hostname -s)"
    echo "ram=$ram"
} >"$out/info.txt"

# step NAME CMD...: CMD in the rescue tree, its output in NAME.log.
step() {
    local name=$1 t0 rc; shift
    case $name in
        msrv) echo "step.$name=$msrv_tc: $msrv_rustc; $msrv_cargo" >>"$out/info.txt" ;;
        haiku) echo "step.$name=$haiku_tc: $haiku_rustc; $haiku_cargo" >>"$out/info.txt" ;;
        cargo-test|build) echo "step.$name=$tc: $tc_rustc; $tc_cargo" >>"$out/info.txt" ;;
    esac
    log "start $name"
    t0=$(date +%s)
    (cd "$rescue" && "$@") >"$out/$name.log" 2>&1 </dev/null
    rc=$?
    printf '%s\t%s\t%s\t%s\n' "$name" "$rc" "$(( $(date +%s) - t0 ))" "" >>"$out/steps.tsv"
    log "end $name: exit $rc, $(( $(date +%s) - t0 ))s"
    return 0
}
skip() {  # NAME WHY
    printf '%s\tskip\t0\t%s\n' "$1" "$2" >>"$out/steps.tsv"
    log "skip $1: $2"
}

step msrv "${M[@]}"
step haiku "${H[@]}"
step cargo-test "${C[@]}"
step build "${B[@]}"
for t in "${T[@]}"; do
    if [[ ! -x $bin ]]; then
        skip "$t" "no bko-rescue was built"
    elif [[ ! -f $ttys/$t.py ]]; then
        skip "$t" "no testvm/rescue/$t.py in this tree"
    else
        step "$t" timeout -k 10 "$step_s" python3 "$ttys/$t.py" "$bin"
    fi
done
log "done; results in $out"
exit 0
