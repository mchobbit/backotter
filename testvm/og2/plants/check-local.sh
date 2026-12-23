#!/bin/sh
# The S1 plants' local check (docs/design/ottergrind2.md §10, "each plant
# is dry-run in its build step"): each plant's fixed reproducer, an
# og2-targets test named by NAME.json's local_test, must pass on an
# overlaid copy without the plant and fail on one with it, saying
# local_expect.  It proves the target's oracle sees the plant; that a fuzz
# job finds it within budget_slot_min is og2 prove's, on the farm
# (OG2-13).
#
#   check-local.sh [NAME...]     (default: every s1-*.json here)
#
# The copy is $OG2_LOCAL/plant-check (default ~/backotter-work/og2-local),
# never a git work tree (apply.sh refuses one); cargo builds in
# $OG2_LOCAL/target-plant.  Offline, stable Rust.  Exit 0 when every plant
# behaved, 1 otherwise.
set -u
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
work=${OG2_LOCAL:-$HOME/backotter-work/og2-local}
dest=$work/plant-check
export CARGO_TARGET_DIR="$work/target-plant"
# Rust 1.94.1 where it is installed (§7.2; og2lib/local.py stable_env), else this machine's stable
stable=1.94.1
for tc in "${RUSTUP_HOME:-$HOME/.rustup}/toolchains/$stable"-*; do
    [ -d "$tc" ] && export RUSTUP_TOOLCHAIN=$stable
done
mkdir -p "$work"
log=$work/plant-check.log
: >"$log"

if [ $# -eq 0 ]; then
    for f in "$here"/s1-*.json; do
        set -- "$@" "$(basename "$f" .json)"
    done
fi

field() { python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$here/$1.json" "$2"; }

copy() { # copy [PLANT]
    rm -rf "$dest"
    if [ $# -eq 0 ]; then
        "$repo/testvm/og2/overlay/apply.sh" --from "$repo" "$dest" >>"$log" 2>&1
    else
        "$repo/testvm/og2/overlay/apply.sh" --from "$repo" "$dest" --plant "$1" >>"$log" 2>&1
    fi
}

ctest() { # ctest FILE TEST: the test's output in $out, its status returned
    out=$(cd "$dest/testvm/og2/targets" && cargo test --offline -q --features overlay --test "$1" -- --exact "$2" 2>&1)
    st=$?
    printf '%s\n' "== $1::$2" "$out" >>"$log"
    return $st
}

bad=0
copy || { echo "check-local: the clean copy failed (see $log)"; exit 1; }
for n in "$@"; do
    t=$(field "$n" local_test)
    if ctest "${t%%::*}" "${t#*::}"; then
        echo "clean  ok    $n ($t passes)"
    else
        echo "clean  FAIL  $n ($t fails without the plant; see $log)"
        bad=1
    fi
done
for n in "$@"; do
    t=$(field "$n" local_test)
    want=$(field "$n" local_expect)
    if ! copy "$n"; then
        echo "plant  FAIL  $n (does not apply; see $log)"
        bad=1
        continue
    fi
    if ctest "${t%%::*}" "${t#*::}"; then
        echo "plant  FAIL  $n ($t passes with the plant)"
        bad=1
    elif ! printf '%s' "$out" | grep -qF -- "$want"; then
        echo "plant  FAIL  $n ($t fails, but without \"$want\"; see $log)"
        bad=1
    else
        echo "plant  ok    $n ($t fails: $want)"
    fi
done
rm -rf "$dest"
if "$repo/testvm/og2/overlay/apply.sh" --guard "$repo" >/dev/null 2>&1; then :; else
    echo "check-local: the repo holds an overlay or a plant"
    bad=1
fi
exit $bad
