#!/usr/bin/env bash
# This folder's own test: no guest, no host, a few seconds.  From a checkout, as a plain user.
# All of it runs in a closed box (bwrap: / read-only, an own /tmp, no network, no capabilities).
# shellcheck disable=SC2015,SC2016,SC2034  # A && B || C: C is wanted when B fails too; the stand-ins' text; the hook's variables
set -uo pipefail

HERE=$(dirname "$(realpath "$0")")
if [[ ${1:-} != --inside ]]; then
    [[ $(id -u) != 0 ]] || { echo "fcm-test: not as root" >&2; exit 2; }
    exec bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run --tmpfs /var/tmp --tmpfs /dev/shm \
        --unshare-all --die-with-parent --new-session --cap-drop ALL --setenv FCM_BOXED 1 --setenv TMPDIR /tmp --chdir /tmp \
        "$HERE/fcm-test.sh" --inside
fi
[[ ${FCM_BOXED:-} == 1 && -z $(ls -A /tmp) ]] && ! touch "$HERE/.box-probe" 2>/dev/null || { echo "fcm-test: not in its box: nothing run" >&2; exit 2; }

BSD=$HERE/../holttest1d/ht1-bsd.sh
fails=0
t() { local what=$1; shift; if "$@"; then echo "ok   $what"; else echo "FAIL $what"; fails=$((fails + 1)); fi; }
has() { grep -qF -- "$2" <<<"$1"; }
hasnt() { ! has "$@"; }

# ---- the scripts themselves
for f in "$HERE"/*.sh "$BSD"; do t "bash -n ${f##*/}" bash -n "$f"; done
t "sh -n in-guest.sh" sh -n "$HERE/in-guest.sh"
t "shellcheck" shellcheck "$HERE"/*.sh
for f in "$HERE"/*.py; do t "${f##*/} parses" python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$f"; done

# ---- ht1-bsd.sh's new lines: refused without HT_NO_T2_ROW=1, and in no Test2 cell's key
out=$(HT_BSD_HOOK=$HERE/hook.sh bash "$BSD" freebsd15 fcm-test 2>&1); rc=$?
t "the hook without HT_NO_T2_ROW=1: exit 2" [ $rc = 2 ]
t "and it says why" has "$out" "HT_BSD_HOOK goes with HT_NO_T2_ROW=1"
out=$(HT_BSD_HOOK=/nowhere HT_NO_T2_ROW=1 bash "$BSD" freebsd15 fcm-test 2>&1); rc=$?
t "a hook that isn't there: exit 2" [ "$rc:${out%%:*}" = "2:HT_BSD_HOOK" ]
t "no Test2 cell keys the hook" python3 -B - "$HERE/../test2" "$BSD" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
from t2lib import keys
data = open(sys.argv[2], "rb").read()
assert b"HT_BSD_HOOK" in data
for v in (None, "bigger", "oneshot", "img", "json", "rescue", "bs2", "espfmt"):
    assert b"HT_BSD_HOOK" not in keys.only_text(data, v), v
PY

# ---- as-mounted.py and the mount script, by ht1-bsd.sh's own mount_script through the hook
dump() {  # MOUNTS FILE
    python3 -I - "$1" >"$2" <<'PY'
import json, sys
part = lambda i: {"name": f"vtbd1p{i}", "content": {"type": "ufs"}}
print(json.dumps({"storage": {
    "disks": [{"name": "vtbd0", "partitions": [{"name": "vtbd0p3"}]}, {"name": "vtbd1", "partitions": [part(1), part(2)]}],
    "fstab": [{"spec": "/dev/vtbd0p2", "file": "none", "type": "swap", "resolves_to": "vtbd0p2"},
              {"spec": "/dev/vtbd1p1", "file": "/link/data", "type": "ufs", "resolves_to": "vtbd1p1"}],
    "mounts": [{"target": "/data", "source": f"/dev/{x}", "device": x} for x in sys.argv[1].split()]}}))
PY
}
mkdir -p /tmp/R/logs /tmp/R/dumps
dump "vtbd1p1 vtbd1p2" /tmp/case.json
dump "vtbd1p1" /tmp/other.json
geli_provs() { :; }; sr_vols() { :; }; geli_keycopy() { :; }
say() { echo "$*" >>/tmp/said; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; }; harness() { say "HARNESS $*"; }
ask() { printf '%s\n' "$2" >/tmp/sent; printf '%s\n' "$FAKE_OUT" >"$3"; ASK_RC=$FAKE_RC; ASK_WHY=silent; return "$FAKE_ASK"; }
source_state() { say plain-source; }; phase_backup() { say plain-backup; }; restored_state() { say plain-restored; }
eval "$(sed -n '/^mount_script() {/,/^}/p' "$BSD")"
PLAT=freebsd n=2 R=/tmp/R gkey=key GELI_KEY=/k GELI_DIR=/g RN=(vtbd0 vtbd1 vtbd2) HT_BSD_HOOK=$HERE/hook.sh BACKUP_STATE=""
FAKE_OUT=END FAKE_RC=0 FAKE_ASK=0
before=$(mount_script /tmp/case.json 1 /mnt/src)
t "without the hook, A is mounted by fstab's line" has "$before" "/dev/vtbd2p1 /mnt/src/link/data"
# shellcheck source=hook.sh
t "the hook is read" . "$HERE/hook.sh"
after=$(mount_script /tmp/case.json 1 /mnt/src)
t "with it, B is mounted at /data" has "$after" "mount -r -t ufs /dev/vtbd2p2 /mnt/src/data"
t "and A isn't" hasnt "$after" vtbd2p1
t "a dump without the case: no mount script" eval '! mount_script /tmp/other.json 1 /mnt/src 2>/tmp/why'
t "and it says why" grep -q "not the case" /tmp/why

# ---- the hook's order, and a preparation that fails
: >/tmp/said; source_state; phase_backup; restored_state
t "prepared before the source's checks, looked at after the restored one's" [ "$(cut -c1-15 /tmp/said | tr '\n' ,)" = "PASS source pre,plain-source,plain-backup,plain-restored,PASS both file ," ]
t "the guest is sent the word and the script" [ "$(sed -n '1,2p' /tmp/sent | tr '\n' ,)" = "set -- look,#!/bin/sh," ]
: >/tmp/said; FAKE_RC=1 FAKE_OUT="in-guest: refused"; source_state; phase_backup; restored_state
t "a failed preparation is the harness's, and no backup is made" [ "$(grep -c '^HARNESS preparing.*refused' /tmp/said):$(grep -c plain-backup /tmp/said):$BACKUP_STATE" = "1:0:failed" ]
t "a failed look at the restored system is a FAIL" grep -q '^FAIL reading both' /tmp/said

# ---- in-guest.sh with stand-ins for FreeBSD's programs: / is /tmp/g, a mount only a line in a file
mkdir -p /tmp/bin
fake() { printf '#!/bin/bash\n%s\n' "$2" >"/tmp/bin/$1"; chmod +x "/tmp/bin/$1"; }
fake uname 'echo "${FAKE_OS:-FreeBSD}"'
fake diskinfo 'printf "vtbd1\t512\t%s\t2097152\n" "${FAKE_SIZE:-1073741824}"'
fake gpart 'echo "gpart $*" >>/tmp/calls; [[ $1 != show || -n ${FAKE_TABLE:-} ]]'
fake newfs 'echo "newfs $*" >>/tmp/calls'
# (What a mount covers is out of sight: moved away.)
fake mount 'case "$*" in
-p) cat /tmp/g.mounts 2>/dev/null ;;
"-a -t ufs") echo "mount $*" >>/tmp/calls; printf "/dev/vtbd1p1\t/tmp/g/data\tufs\trw\t2 2\n" >>/tmp/g.mounts ;;
*) echo "mount $*" >>/tmp/calls; rm -rf /tmp/g.under; mv "$4" /tmp/g.under; mkdir "$4"; printf "%s\t%s\tufs\trw\t0 0\n" "$3" "$4" >>/tmp/g.mounts ;;
esac'
fake sha256 'shift; sha256sum "$1" | cut -d" " -f1'
fake getextattr '[[ ${*: -1} == *same.txt && -e /tmp/xattr ]] && echo kept'
fake setextattr 'touch /tmp/xattr'
fake chown 'echo "chown $*" >>/tmp/calls'
fake stat '/usr/bin/stat -c "%A" "${@: -1}"'
guest() { PATH=/tmp/bin:$PATH FCM_ROOT=/tmp/g sh "$HERE/in-guest.sh" "$1"; }
fresh() { rm -rf /tmp/g /tmp/g.* /tmp/calls /tmp/xattr; mkdir -p /tmp/g/etc; printf '# Device\n/dev/vtbd0p2\tnone\tswap\tsw\t0\t0' >/tmp/g/etc/fstab; }
for why in "FAKE_OS=Linux" "FAKE_SIZE=17179869184" "FAKE_TABLE=1"; do
    fresh; : >/tmp/calls; out=$(export "${why?}"; guest prep 2>&1); rc=$?
    t "prep refuses with $why, and makes nothing" [ "$rc:$(grep -vc '^gpart show' /tmp/calls):$(ls /tmp/g)" = 1:0:etc ]
done
fresh; mkdir /tmp/g/data; guest prep >/dev/null 2>&1; t "prep refuses where /data is there already" [ $? = 1 ]
fresh; out=$(guest prep 2>&1); rc=$?
t "prep runs to its end" [ "$rc:$(tail -n 1 <<<"$out")" = 0:END ]
t "A, then B over it" [ "$(grep ^MOUNT <<<"$out" | cut -f2 | tr '\n' ,)" = "/dev/vtbd1p1,/dev/vtbd1p2," ]
t "fstab has A through the link, B nowhere" [ "$(tail -n 1 /tmp/g/etc/fstab)$(grep -c vtbd1p2 /tmp/g/etc/fstab)" = "$(printf '/dev/vtbd1p1\t/link/data\tufs\trw\t2\t2')0" ]
t "/link is a link to /" [ "$(readlink /tmp/g/link)" = / ]
t "A's files are under B's" [ "$(ls /tmp/g.under)" = "$(printf 'only-a.txt\nsame.txt')" ]
t "only the second disk is written to" eval '! grep -E "vtbd0|vtbd[2-9]" /tmp/calls'
mkdir -p /tmp/runs/fcm-{base,fix}/freebsd15/logs
src=$out

# ---- table.py, with records of a fault and of a mended restore made up from prep's own lines
rec() {  # SIDE A-AS B-AS RESULT-LINES... (A-AS, B-AS: A or B, as that one's files in the source, or none)
    local d=/tmp/runs/fcm-$1/freebsd15 x; echo "$src" >"$d/logs/fcm-src.txt"
    { printf 'MOUNT\t/dev/vtbd1p1\t/data\nA\t.\tx\nB\t.\tx\n'
      [[ $2 == none ]] || grep "^$2" <<<"$src" | grep -v "^.	\.	" | sed 's/^./A/'
      [[ $3 == none ]] || grep "^$3" <<<"$src" | grep -v "^.	\.	" | sed 's/^./B/'
      echo END; } >"$d/logs/fcm-dst.txt"
    shift 3; printf '%s\n' "$@" >"$d/report.txt"
}
notes="note: vtbd1p1: WARNING: its ufs is made anew, EMPTY: it was covered
note: another file system was mounted over fstab's /data (vtbd1p1) when the dump was made"
echo "$notes" >/tmp/runs/fcm-fix/freebsd15/logs/rebuild-load.log
faulty=("FAIL mtree: 6 differences: x" "FAIL attributes: 1 differences: x" "RESULT: FAIL (2)")
table() { python3 -I "$HERE/table.py" --runs /tmp/runs; }
rec base B none "${faulty[@]}"; rec fix none B "RESULT: PASS"
t "the fault on base, mended on fix: every line ok" eval 'table >/tmp/table'
t "ten lines" [ "$(grep -c '^ok ' /tmp/table)" = 10 ]
rec base none B "RESULT: PASS"
t "base without the fault: not ok" eval '! table >/tmp/table'
rec base B none "${faulty[@]}" ; rec fix B none "${faulty[@]}"
t "the fault on fix too: not ok" eval '! table >/tmp/table'
t "by A, B and the result" [ "$(grep '^NOT  fix' /tmp/table | awk '{ print $3 }' | tr '\n' ,)" = "A,B,result," ]
rec fix none B "FAIL mtree: 1 differences: x" "RESULT: FAIL (1)"
t "a FAIL on fix: not ok" eval '! table >/tmp/table'
rec fix none B "RESULT: PASS"; sed -i "s/^B\t.\/same.txt\t/&changed/" /tmp/runs/fcm-fix/freebsd15/logs/fcm-dst.txt
t "a changed file of B: not ok" eval '! table >/tmp/table && grep -q "not as they were" /tmp/table'
rm -r /tmp/runs/fcm-base
t "no run: not ok" eval '! table >/tmp/table && grep -q "no run" /tmp/table'

echo; ((fails == 0)) && echo "fcm-test: all ok" || { echo "fcm-test: $fails failed"; exit 1; }
