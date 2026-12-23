#!/usr/bin/env bash
# GateTest2's gate:fork-race:restic layer (testvm/test2/gate/layers.json): the
# restic fork's tests under Go's race detector, as upstream's CI runs its own
# ("Linux (race)", .github/workflows/tests.yml).  Only the packages
# restic-race.txt lists, where what the fork added is shared between
# goroutines; a layer of its own, so that the fork's ordinary run
# (testvm/audit/fork-tests.sh, gate:fork:restic) stays quick.
#
# Usage (as m, from a private copy, under ~/backotter-work/cmp-run.sh
# --reserve 2 6; t2lib/gate.py starts it so):
#   fork-race.sh --commit HEX --out DIR [--ram DIR] [--list FILE]
#
#   --commit HEX  the restic commit (40 hex); its tree is fork-tests.sh's,
#                 /bkoscratch/bko-audit/src/restic-SHORT (SHORT: 12 hex),
#                 which fork-tests.sh (or gate.py, with audit-lib.sh's
#                 ship_src) put there
#   --out DIR     the layer's results on this host: info.txt; test.json and
#                 test.stderr (go test's); races.json (go-races.py's: each
#                 package's result, the failed tests, the data races)
#   --ram DIR     the reserved RAM directory (default /mnt/bko-ram/t2g-forkrace-PID):
#                 TMPDIR and HOME, the test binaries too; made here and
#                 removed at the end, however the run ends
#   --list FILE   default restic-race.txt beside this script
#
# How: as m, with fork-tests.sh's toolchain and caches (go.mod's toolchain
# line, ~/sdk/goVERSION, GOCACHE and GOMODCACHE in /bkoscratch/bko-audit/cache)
# and CGO_ENABLED=1, which the race detector needs, with a C compiler: `go
# test -race -count=1 -json` on the list's packages.  A race fails the tests
# that ran at the time; t2lib/gate_judge_fork.py judges them: one need per
# package, which FAILs for a race the list doesn't name and for a test that
# failed without one, or by itself beside a known one.
#
# Exit: 0 when go test ran to its end (races.json says how the tests went), 2
# when it refused (no tree, no go, no C compiler, no list).
#
#   BKO_AUDIT_GO  the go binary (as audit-host.sh)

set -u
here=$(cd "$(dirname "$0")" && pwd)
die() { echo "fork-race: $*" >&2; exit 2; }
log() { echo "$(date -u '+%H:%M:%S') fork-race: $*"; }
commit="" out="" ram="" list=$here/restic-race.txt
while [[ $# -gt 0 ]]; do
    case $1 in
        --commit) commit=${2:-}; shift 2 ;;
        --out) out=${2:-}; shift 2 ;;
        --ram) ram=${2:-}; shift 2 ;;
        --list) list=${2:-}; shift 2 ;;
        *) die "usage: fork-race.sh --commit HEX --out DIR [--ram DIR] [--list FILE]" ;;
    esac
done
[[ $commit =~ ^[0-9a-f]{40}$ ]] || die "--commit: 40 hex digits"
[[ -n $out ]] || die "no --out DIR"
[[ -f $list ]] || die "no list $list"
CACHE=/bkoscratch/bko-audit/cache
src=/bkoscratch/bko-audit/src/restic-${commit:0:12}
[[ $(cat "$src/.bko-src" 2>/dev/null) == "$commit" ]] || die "no source tree of restic $commit at $src (fork-tests.sh ships it)"
command -v gcc >/dev/null || die "no gcc (the race detector needs cgo)"
mountpoint -q /mnt/bko-ram || die "no /mnt/bko-ram"
[[ -n $ram ]] || ram=/mnt/bko-ram/t2g-forkrace-$$
# One new directory right under /mnt/bko-ram (the EXIT trap removes it): no "..", no
# deeper path, no dot name such as .reserve.
[[ $ram =~ ^/mnt/bko-ram/[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "--ram must be one directory name under /mnt/bko-ram (RAM only): $ram"
[[ ! -e $ram ]] || die "$ram is there already: another run's"

tc=$(sed -n 's/^toolchain go//p' "$src/go.mod" | head -n 1)
[[ -n $tc ]] || tc=$(sed -n 's/^go \([0-9.]*\)$/\1/p' "$src/go.mod" | head -n 1)
go=${BKO_AUDIT_GO:-}
if [[ -z $go ]]; then
    if [[ -x $HOME/sdk/go$tc/bin/go ]]; then go=$HOME/sdk/go$tc/bin/go; else go=$(command -v go) || die "no go (~/sdk/go$tc)"; fi
fi
# The list's "package" lines: a directory of the tree each.
pkgs=$(awk '$1 == "package" { print "./" $2 }' "$list")
[[ -n $pkgs ]] || die "no package lines in $list"

mkdir -p "$out" || die "can't make $out"
rm -f "${out:?}/info.txt" "${out:?}/test.json" "${out:?}/test.stderr" "${out:?}/races.json"
mkdir -p "$ram/tmp" "$ram/home" "$ram/path" || die "can't make $ram"
cleanup() {
    trap '' INT TERM HUP     # the stop's second signal must not cut this short
    chmod -R u+rwX "${ram:?}" 2>/dev/null     # a test that died can leave a directory without its w bit
    rm -rf --one-file-system "${ram:?}"
}
trap cleanup EXIT
trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP

export GOTOOLCHAIN=local GOFLAGS=-modcacherw GOCACHE=$CACHE/gocache GOMODCACHE=$CACHE/gomod CGO_ENABLED=1
export PATH=$(dirname "$go"):$PATH TMPDIR=$ram/tmp HOME=$ram/home LC_ALL=C.UTF-8 PYTHONDONTWRITEBYTECODE=1
# restic's TestStdinFromCommand* run "python" (audit-host.sh's go_env).
command -v python >/dev/null || { ln -s "$(command -v python3)" "$ram/path/python" && export PATH=$PATH:$ram/path; }
{
    echo "commit=$commit"
    echo "src=$src"
    echo "go=$("$go" version 2>&1)"
    echo "gcc=$(gcc -dumpfullversion 2>&1)"
    echo "packages=$(echo $pkgs)"
    echo "host=$(hostname -s)"
    echo "ram=$ram"
} >"$out/info.txt"

cd "$src" || die "can't enter $src"
log "go test -race $(echo $pkgs)"
t0=$(date +%s)
"$go" test -race -count=1 -json -p "${JOBS:-4}" -timeout 20m $pkgs >"$out/test.json" 2>"$out/test.stderr" </dev/null
rc=$?
echo "go_test=$rc $(($(date +%s) - t0))" >>"$out/info.txt"
log "go test: exit $rc, $(($(date +%s) - t0)) s"
python3 -I "$here/go-races.py" "$src" "$out/test.json" >"$out/races.json" || die "go-races.py failed"
log "done; results in $out"
exit 0
