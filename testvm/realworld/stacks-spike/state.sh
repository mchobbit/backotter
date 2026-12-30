# stacks-spike.py --script: a dump and a close when source open's state file or
# lock can't be used (docs/design/holt-source-state-test.md), on a ZFS guest
# with a second boot environment.  It opens the disks, cuts the state file in
# half, puts it back, then puts a folder in the lock's place, and closes.  One
# line per check, "ok" or "NOT"; exit 0 when all are ok.  Every check is made
# whatever the one before said: a bko-holt from before the fix gets NOTs.
# shellcheck source=/dev/null
. "$SPIKE_LIB"
trap - EXIT
STATE=/run/bko-holt/source.json WORK=$RUN BAD=0

finish() {
    local rc=$?
    trap - EXIT
    [[ -z $REASON ]] || echo "state: STOPPED in '$STEP': $REASON"
    unbind
    put_back
    [[ ! -e $STATE ]] || bko-holt source close --json
    findmnt -rn "$BIN" >/dev/null && umount "$BIN"
    exit "$rc"
}
trap finish EXIT

put_back() {
    [[ ! -d $STATE.lock ]] || rmdir "$STATE.lock"
    [[ ! -f $RUN/source.json ]] || cp "$RUN/source.json" "$STATE"
    rm -f "$RUN/source.json"
}

check() {   # check WHAT WANTED GOT
    if [[ $2 == "$3" ]]; then echo "ok   $1: $3"; else echo "NOT  $1: $3 (wanted: $2)"; BAD=1; fi
}

disks() {   # ro or rw, for each internal disk; "open" if the tree is mounted
    local d
    for d in "${INTERNAL[@]}"; do
        [[ $(blockdev --getro "/dev/$d") == 1 ]] && printf 'ro ' || printf 'rw '
    done
    findmnt -rn "$SRC" >/dev/null && echo open || echo closed
}

dump() {    # dump NAME: "refused", or the boot environments a backup would hold
    if chroot_dump "$RUN/$1.json"; then
        SAID=$(python3 -c '
import json, sys
l = json.load(open(sys.argv[1]))["storage"]["backup_sources"]
print(*sorted(s["path"] for s in l if s["path"].startswith("/run/bko-be/")) or ["no boot environment"])' "$RUN/$1.json")
    else
        echo "$1: $DUMP_WHY"
        SAID=refused
        [[ $DUMP_WHY == *"what source open opened can't be told"*"bko-holt source close"* ]] || SAID="refused without the reason"
    fi
}

close() {   # close NAME: closed, or the code of the refusal, and if the screen says why
    local out
    OPEN_STARTED=yes
    out=$(close_source 2>&1)
    SAID="closed"
    echo "$out" | sed "s/^/$1: /"
    IFS=$'\t' read -r code _ text < <(source_doc "$WORK/source-close.json" refused)
    [[ -z ${code:-} ]] || { SAID=$code; [[ $out == *"close everything: $text"* ]] && SAID+=", said"; }
}

step "opening"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
spike_tools
say "$("$BIN/bko-holt" --version)"
ARGS=()
for d in "${INTERNAL[@]}"; do ARGS+=(--disk "/dev/$d"); done
for k in "$SPIKE_KEYS"/*; do [[ -s $k ]] && ARGS+=(--key-file "${k##*/}=$k"); done
bko-holt source open "${ARGS[@]}" --json >"$RUN/open.json" ||
    die "source open: $(source_doc "$RUN/open.json" refused)"
OPEN=$(disks)
[[ $OPEN == ro*open ]] || die "after the open the disks are: $OPEN"
dump good
BES=$SAID
[[ $BES == /run/bko-be/* ]] || die "with a good state the dump has: $BES"
say "with a good state the dump has: $BES"

step "half a state file"
cp "$STATE" "$RUN/source.json" || die "can't keep the state file"
truncate -s $(($(stat -c %s "$STATE") / 2)) "$STATE" || die "can't cut the state file"
dump half
check "the dump, half a state" refused "$SAID"
close half
check "the close, half a state" "state_unreadable, said" "$SAID"
check "the disks" "$OPEN" "$(disks)"
put_back
dump back
check "the dump, the state put back" "$BES" "$SAID"

step "a folder in the lock's place"
rm -f "$STATE.lock"
mkdir "$STATE.lock" || die "can't make the folder"
close folder
check "the close, no lock" "state_unwritable, said" "$SAID"
check "the disks" "$OPEN" "$(disks)"
rmdir "$STATE.lock"
close last
check "the close" closed "$SAID"
OPEN=${OPEN//ro/rw}
check "the disks" "${OPEN/open/closed}" "$(disks)"
check "the pools" "" "$(zpool list -H -o name 2>/dev/null)"
exit "$BAD"
