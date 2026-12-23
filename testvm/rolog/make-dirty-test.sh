#!/usr/bin/env bash
# make-dirty's argument checks and log-state reading, with no VM, root or
# host: on the Mac or a test host.  Exit 0 when every case passed.
#
#   testvm/rolog/make-dirty-test.sh
set -u

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
M=$HERE/make-dirty
T=$(mktemp -d "${TMPDIR:-/tmp}/make-dirty-test.XXXXXX") || exit 1
trap 'rm -rf "$T"' EXIT
# No guest here, so that arguments that pass stop at "no guest image".
export BKO_WORK=$T/work
pass=0 fail=0

# t WANT-EXIT WANT-TEXT ARG...
t() {
    local want=$1 text=$2 out rc; shift 2
    out=$("$M" "$@" 2>&1); rc=$?
    if [[ $rc == "$want" && $out == *"$text"* ]]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        echo "FAIL make-dirty $*: exit $rc (want $want), said: $out (want: $text)"
    fi
}

t 0 "make-dirty --check DIR" --help
t 2 "usage:"
t 2 "unknown option --nope" --nope vanilla3 future
t 2 "--out needs a value" --out
t 2 "unknown guest 'debian13'" debian13 future
t 2 "no TARGET: vanilla3 has future init" vanilla3
t 2 "vanilla3 has no target 'var-other'" vanilla3 var-other
t 2 "vanilla3 has no target 'future init'" vanilla3 "future init"
t 2 "steamos3 has no target 'rootfs'" steamos3 rootfs
t 2 "uc24 has no target 'ubuntu-save'" uc24 ubuntu-save
t 2 "target init given twice" vanilla3 init future init
t 2 "--key is for uc24-fde only" --key /k vanilla3 future
t 2 "--out needs an absolute directory" --out rel vanilla3 future
t 2 "--base needs an absolute path" --base rel.qcow2 vanilla3 future
t 2 "--port: a port" --port 80 vanilla3 future
t 2 "--port: a port" --port 70000 vanilla3 future
t 2 "--port: a port" --port 2x95 vanilla3 future
t 2 "--marker:" --marker "a b" vanilla3 future
t 2 "--marker:" --marker ../x vanilla3 future
t 2 "--marker:" --marker 123456789012345678901234567890123 vanilla3 future
t 2 "--image goes with --check only" --image /i.qcow2 vanilla3 future
t 2 "--check takes no GUEST" --check /d vanilla3 future
t 2 "--check goes with --image and --key only" --check /d --port 2695
t 2 "--check needs an absolute directory" --check rel
t 2 "--image needs an absolute path" --check /d --image rel.qcow2
t 2 "has no targets.tsv" --check "$T"
# Good arguments, each guest: past the checks, to the missing guest.
t 2 "no guest image $BKO_WORK/vms/vanilla3/vanilla3.qcow2" vanilla3 future init
t 2 "no guest image $BKO_WORK/vms/steamos3/steamos3.qcow2" --port 2696 --marker m-1.a steamos3 rootfs-other var-other
t 2 "no guest image $BKO_WORK/vms/uc24/uc24.qcow2" --out "$T/o" uc24 ubuntu-data
t 2 "no guest image $BKO_WORK/vms/uc24-fde/uc24-fde.qcow2" --key "$T/k" uc24-fde ubuntu-data
[[ ! -e $T/o ]] || { fail=$((fail + 1)); echo "FAIL a refused run made $T/o"; }

# The guest side refuses too few arguments before it does anything.
out=$(bash "$HERE/dirty-guest.sh" vanilla3 m 2>&1); rc=$?
if [[ $rc == 1 && $out == *usage:* ]]; then pass=$((pass + 1)); else fail=$((fail + 1)); echo "FAIL dirty-guest.sh with two arguments: exit $rc: $out"; fi

# log_state: each tool's output, as make-dirty reads it.
# shellcheck source=make-dirty
. "$M"
set +e
s() { # WANT TYPE TEXT
    local got
    got=$(printf '%s\n' "$3" | log_state "$2")
    if [[ $got == "$1" ]]; then pass=$((pass + 1)); else fail=$((fail + 1)); echo "FAIL log_state $2 '$3': '$got', want '$1'"; fi
}
s "dirty log_root=30408704" btrfs $'log_root\t\t30408704\nlog_root_transid (deprecated)\t0\nlog_root_level\t\t0'
s "clean log_root=0" btrfs $'log_root\t\t0\nlog_root_level\t\t0'
s "unknown no log_root" btrfs "ERROR: bad magic on superblock"
s "dirty needs_recovery" ext4 "Filesystem features:      has_journal ext_attr needs_recovery extent"
s "clean no needs_recovery" ext4 "Filesystem features:      has_journal ext_attr extent"
s "unknown no features" ext4 "dumpe2fs: Bad magic number in super-block"
s "dirty <DIRTY>" xfs "    log tail: 2 head: 10 state: <DIRTY>"
s "clean <CLEAN>" xfs "    log tail: 10 head: 10 state: <CLEAN>"
s "unknown no log state" xfs "xfs_logprint: cannot read"
s "unknown type f2fs" f2fs ""

echo "make-dirty-test: $pass passed, $fail failed"
((fail == 0))
