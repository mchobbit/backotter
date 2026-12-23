# stacks-spike.py --script: stick-stacks S2's check, S1's guests through the
# real command (run with --holt BKO_HOLT, a build of this head): only
#   bko-holt source open --disk SERIAL... --key-file NAME=FILE... --json
#   bko-holt dump --only-disk DISK...   in a chroot of the opened root
#   bko-holt source close --json
# and nothing of the S1 scripts' own opening.  The runner hashes the disks.
#
# Disks: the internal ones bko-stick-lib's find_disks finds, given by serial
# (BKOS1D<N>; a --drop-disk one is absent).  Keys: every file in SPIKE_KEYS,
# as --key-file FILENAME=FILE (the opener tries them all, by path; never
# printed).  Coverage: strict first; if the only refusal is `uncovered`, it
# is printed and the open is run again with --allow-uncovered (so the dump
# and close still run; the refused open must have left nothing open).
#
# Each document goes to stdout between "=== NAME.json begin"/"end" (the runner
# keeps it in script.out), with a one-line summary.  After close: the state
# file must be gone, no md, dm or pool left, every disk read-write again.
# Exit 0 when open, dump and close all did; 1 otherwise (an open refused as
# meant, rocky10-raid5 drop 0+1, exits 1 too: read its refusal).
# shellcheck source=/dev/null
. "$SPIKE_LIB"

# lib.sh's EXIT trap unmounts $SRC itself and runs SPIKE_CLOSE: here the
# command's close does all of it, so the trap only unbinds and closes.
trap - EXIT
OPENED=0 CLOSE_RC=
src_exit() {
    local rc=$?
    trap - EXIT
    [[ -z $REASON ]] || echo "source: STOPPED in '$STEP': $REASON"
    unbind
    if [[ $OPENED == 1 ]]; then
        close_it || rc=1
    fi
    findmnt -rn "$BIN" >/dev/null && umount "$BIN"
    exit "$rc"
}
trap src_exit EXIT

show() {    # show NAME FILE: the document, then a summary line
    echo "=== $1.json begin"
    cat "$2"
    echo "=== $1.json end"
    python3 - "$2" <<'EOF'
import json, sys
try:
    d = json.load(open(sys.argv[1]))
except Exception as e:
    print("summary: not JSON:", e); sys.exit(0)
s = [f"format={d.get('format')}", f"action={d.get('action')}", f"ok={d.get('ok')}"]
r = d.get("root") or {}
if r:
    s.append("root=" + ",".join(f"{k}:{r[k]}" for k in ("kind", "dev", "fstype", "subvol", "dataset") if r.get(k)))
if d.get("opened"):
    s.append("opened=" + ",".join(o.get("kind", "?") for o in d["opened"]))
if d.get("mounts"):
    s.append("mounts=" + ",".join(m.get("target", "?") for m in d["mounts"]))
for k in ("degraded", "unmounted", "refused", "close_problems", "left"):
    if d.get(k):
        s.append(f"{k}=" + json.dumps(d[k], separators=(",", ":")))
if d.get("notes"):
    s.append("notes=" + json.dumps(d["notes"]))
if "nothing_open" in d:
    s.append(f"nothing_open={d['nothing_open']}")
print("summary:", " ".join(s))
EOF
}

# Nothing of ours open: no state file, no md, dm or pool, nothing under $SRC,
# every internal disk read-write.
check_clear() {
    local bad= d
    [[ -e /run/bko-holt/source.json ]] && bad+=" state-file"
    grep -q '^md' /proc/mdstat 2>/dev/null && bad+=" md"
    [[ -n $(dmsetup ls 2>/dev/null | grep -v '^No devices found') ]] && bad+=" dm"
    command -v zpool >/dev/null && [[ -n $(zpool list -H 2>/dev/null) ]] && bad+=" zpool"
    findmnt -rn "$SRC" >/dev/null && bad+=" $SRC"
    for d in "${INTERNAL[@]}"; do
        [[ $(blockdev --getro "/dev/$d") == 0 ]] || bad+=" $d-ro"
    done
    if [[ -n $bad ]]; then
        echo "source: $1: still open:$bad"
        return 1
    fi
    say "$1: nothing left open, disks read-write"
}

close_it() {
    local out=$RUN/close.json
    step "closing"
    OPENED=0
    bko-holt source close --json >"$out"
    CLOSE_RC=$?
    say "source close: exit $CLOSE_RC"
    show close "$out"
    check_clear "after close" || return 1
    [[ $CLOSE_RC == 0 ]]
}

step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
[[ -z ${SPIKE_DROPPED:-} ]] || say "dropped from the VM: disk(s) $SPIKE_DROPPED"
say "bko-holt: $(command -v bko-holt), $(bko-holt --version), sha256 $(sha256sum <"$(command -v bko-holt)" | cut -d' ' -f1)"
ARGS=()
for d in "${INTERNAL[@]}"; do
    s=$(lsblk -dno SERIAL "/dev/$d")
    [[ -n $s ]] || die "$d has no serial"
    ARGS+=(--disk "$s")
done
for k in "$SPIKE_KEYS"/*; do
    [[ -s $k ]] && ARGS+=(--key-file "${k##*/}=$k")
done
say "\$ bko-holt source open ${ARGS[*]} --json"
check_clear "before open" || die "something is open before the open"

step "opening"
OPENED=1
bko-holt source open "${ARGS[@]}" --json >"$RUN/open.json"
rc=$?
say "source open: exit $rc"
show open "$RUN/open.json"
if [[ $rc != 0 ]]; then
    OPENED=0
    if ! check_clear "after the refused open"; then
        close_it
        die "a refused open left something open"
    fi
    codes=$(python3 -c 'import json, sys; print(" ".join(sorted({r.get("code", "?") for r in json.load(open(sys.argv[1])).get("refused", [])})))' "$RUN/open.json")
    [[ $codes == uncovered ]] || die "source open refused ($codes)"
    say "strict open refused: uncovered only; again with --allow-uncovered"
    OPENED=1
    bko-holt source open "${ARGS[@]}" --allow-uncovered --json >"$RUN/open2.json"
    rc=$?
    say "source open --allow-uncovered: exit $rc"
    show open2 "$RUN/open2.json"
    if [[ $rc != 0 ]]; then
        OPENED=0
        check_clear "after the refused open" || close_it
        die "source open --allow-uncovered refused"
    fi
fi
run findmnt -R "$SRC"

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"

close_it || die "source close left something open (exit $CLOSE_RC)"
step "done"
