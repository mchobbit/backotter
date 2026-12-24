#!/usr/bin/env bash
# cmp-launch.sh's self-test: a fake cmp-run.sh, its own lock directory and
# port range, no VM and no reservation.  Anywhere with bash 4.4+, flock and
# setsid (util-linux; on the Mac Homebrew's, added to PATH here); nothing
# outside its own temporary directory is touched:
#
#   testvm/holttest1d/cmp-launch-test.sh
#
# One ok or FAIL line per case; exit 1 if any case FAILs.
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
L=$HERE/cmp-launch.sh
for d in /opt/homebrew/opt/util-linux/bin /usr/local/opt/util-linux/bin; do [[ -d $d ]] && PATH=$d:$PATH; done
command -v flock >/dev/null || { echo "cmp-launch-test: no flock (util-linux)" >&2; exit 2; }
X=$(mktemp -d "${TMPDIR:-/tmp}/cmp-launch-test.XXXXXX") || exit 2
HOLDERS=()
cleanup() { local p; for p in "${HOLDERS[@]}"; do kill "$p" 2>/dev/null; done; wait 2>/dev/null; rm -rf "$X"; }
trap cleanup EXIT
fails=0 n=0
ok() { n=$((n + 1)); echo "ok $n $*"; }
bad() { n=$((n + 1)); echo "FAIL $n $*"; fails=$((fails + 1)); }

# The fake cmp-run.sh: its arguments, the two ports, and whether the port's
# lock is held as it starts (a fresh open of the file can't take it), into
# $X/seen; FAKE_CLOSE=1 closes every fd above 2 first (as sudo's closefrom
# does for CMD), FAKE_SLEEP holds it up that long, after touching $X/started.
cat > "$X/cmp-run.sh" <<'EOF'
#!/usr/bin/env bash
if [[ ${FAKE_CLOSE:-} == 1 ]]; then
    for f in /dev/fd/*; do n=${f##*/}; [[ $n =~ ^[0-9]+$ ]] && ((n > 2)) && eval "exec $n>&-" 2>/dev/null; done
fi
held=no
flock -n "$CMP_LAUNCH_LOCKS/$HT_PORT.lock" true || held=yes
echo "$*|$HT_PORT|$SSH_PORT|$held" > "$FAKE_OUT/seen"
touch "$FAKE_OUT/started"
sleep "${FAKE_SLEEP:-0}"
exit "${FAKE_RC:-0}"
EOF
chmod 755 "$X/cmp-run.sh"
export CMP_LAUNCH_CMP_RUN=$X/cmp-run.sh CMP_LAUNCH_LOCKS=$X/locks FAKE_OUT=$X
P0=46601 P1=46602
export CMP_LAUNCH_PORTS="$P0 $P1"
mkdir -p "$X/locks"

# A holder of PORT's lock, in the background, until the test ends.
# (The holder is the subshell that becomes sleep: the one PID to kill, no child of its own with the fd.)
hold() { (exec 9>>"$X/locks/$1.lock" && flock 9 && exec sleep 60) & HOLDERS+=($!); sleep 0.5; }
free_soon() {  # LOCKFILE: 0 once a fresh open can take it (within ~5 s)
    local i; for i in $(seq 25); do flock -n "$1" true && return 0; sleep 0.2; done; return 1
}

# 1-3: refusals, CMD never run
rm -f "$X/seen"
bash "$L" >/dev/null 2>&1; rc=$?
[[ $rc == 2 && ! -e $X/seen ]] && ok "no arguments: exit 2" || bad "no arguments: exit $rc"
bash "$L" 6x 4 true >/dev/null 2>&1; rc=$?
[[ $rc == 2 && ! -e $X/seen ]] && ok "DISK_GIB 6x: exit 2" || bad "DISK_GIB 6x: exit $rc"
CMP_LAUNCH_CMP_RUN=$X/none bash "$L" 6 4 true >/dev/null 2>&1; rc=$?
[[ $rc == 2 && ! -e $X/seen ]] && ok "no cmp-run.sh: exit 2" || bad "no cmp-run.sh: exit $rc"

# 4: the first free port, exported both ways, the lock held as cmp-run.sh starts
rm -f "$X/seen"
bash "$L" 6 4.5 sudo -E echo "a b" 2>/dev/null; rc=$?
seen=$(cat "$X/seen" 2>/dev/null)
[[ $rc == 0 && $seen == "--reserve 6 4.5 sudo -E echo a b|$P0|$P0|yes" ]] &&
    ok "first free port $P0: HT_PORT and SSH_PORT, cmp-run.sh --reserve D M CMD, the lock held" ||
    bad "first free port: exit $rc, saw '$seen'"
free_soon "$X/locks/$P0.lock" && ok "the lock is free once the job ended" || bad "the lock is still held after the job ended"

# 5: CMD's exit status comes back
FAKE_RC=7 bash "$L" 1 1 true 2>/dev/null; rc=$?
[[ $rc == 7 ]] && ok "the job's exit status (7)" || bad "the job's exit status: $rc, want 7"

# 6: a locked port is skipped
hold "$P0"
rm -f "$X/seen"
bash "$L" 1 1 true 2>/dev/null; rc=$?
seen=$(cat "$X/seen" 2>/dev/null)
[[ $rc == 0 && $seen == *"|$P1|$P1|yes" ]] && ok "$P0 locked: $P1 taken" || bad "$P0 locked: exit $rc, saw '$seen'"

# 7: every port locked: exit 2, CMD not run
hold "$P1"
rm -f "$X/seen"
bash "$L" 1 1 true 2>/dev/null; rc=$?
[[ $rc == 2 && ! -e $X/seen ]] && ok "every port locked: exit 2, nothing run" || bad "every port locked: exit $rc"
for p in "${HOLDERS[@]}"; do kill "$p" 2>/dev/null; done; wait 2>/dev/null; HOLDERS=()
free_soon "$X/locks/$P0.lock" && free_soon "$X/locks/$P1.lock" || bad "the test's own holders didn't let go"

# 8: CMD's fds closed (sudo's closefrom): the watcher still holds the lock
# while the job runs, and lets go after
rm -f "$X/seen" "$X/started"
FAKE_CLOSE=1 FAKE_SLEEP=3 bash "$L" 1 1 true 2>/dev/null & lp=$!
for _ in $(seq 25); do [[ -e $X/started ]] && break; sleep 0.2; done
lport=$(cut -d'|' -f2 "$X/seen" 2>/dev/null)
if [[ ! -e $X/started || -z $lport ]]; then
    bad "closefrom: the fake job never started"
elif flock -n "$X/locks/$lport.lock" true; then
    bad "closefrom: the lock was free while the job ran"
else
    ok "closefrom: the watcher holds the lock while the job runs"
fi
wait "$lp"
free_soon "$X/locks/${lport:-$P0}.lock" && ok "closefrom: the lock is free once the job ended" || bad "closefrom: the lock is still held after the job ended"

# 9: a bad port range
CMP_LAUNCH_PORTS="2689 2600" bash "$L" 1 1 true >/dev/null 2>&1; rc=$?
[[ $rc == 2 ]] && ok "range 2689-2600: exit 2" || bad "range 2689-2600: exit $rc"

echo "cmp-launch-test: $n cases, $fails FAIL"
((fails == 0))
