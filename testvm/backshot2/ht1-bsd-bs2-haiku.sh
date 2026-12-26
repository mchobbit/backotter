# shellcheck shell=bash
# BackShot2's tier 1 for Haiku inside ht1-bsd.sh (docs/design/bs2-all.md,
# A6): sourced by ht1-bsd.sh when HT_VARIANT=bs2 and the guest is Haiku's
# (its `# t2-only: bs2` blocks), it defines the hooks ht1-bsd.sh calls.  A
# case runs HoltTest1's four phases of ht1-bsd.sh with these changes:
#
#   source   as ever, then the case's edits applied to the fresh dump (bs2-host
#            apply): dumps/live.json is the source's own dump, dumps/drifted.json
#            the layout the case asks for, R/bs2-info.sh what the case asks of
#            the rest (targets, load's options, snapshots, the judge's flags)
#   backup   as ever (the rescuer backs the source up and lists its files); a
#            --snapshot case then boots that rescuer again for the other
#            snapshots, a seeded change (bs2-host change, under /srv/bs2/rounds)
#            written into the source's BFS, mounted read-write, before each, the
#            listing taken again at the snapshot load restores
#   rebuild  targets of the case's sizes (bs2_grow), load given the drifted
#            layout, the case's options and its snapshot (bs2_load_args)
#   verify   the restored files against the listing of that snapshot, and
#            judge.py --expect against the drifted layout, with the flags
#            bs2-host apply works out (bs2_judge_args)
#
# dumps/src.json, which every phase of ht1-bsd.sh reads, is made the source's
# own dump at the backup's start (the source is mounted by it) and the drifted
# layout at the rebuild's and the verify's (load's layout, the restored disks'
# mounts and the judge's SRC); so after a whole case it is the drifted one.
#
# What isn't built for Haiku, each a refusal or a FAIL, never a PASS for a step
# that didn't run:
#   - content drift (BS2_CONTENT=1): no BFS content recipe, and Linux can't write
#     BFS (the family draws none: families/_other.py no_content); a case with it
#     FAILs at the source phase and its backup, rebuild and verify don't run
#   - --reformat: likewise a FAIL (load's --reformat has no BFS)
#   - tier 2 (one NVRAM over the rescuer's and the restored boot's UEFI machine):
#     haiku6 is BIOS, so bs2 draws none; BS2_TIER=2 is refused (exit 2)
#   - a source preparation (BS2_PREPARE=1, refused: exit 2): no case reuses a
#     boot, a backup, a rescuer state or a zram target; each boots its own source
#     and backs it up (bs2-host source takes Haiku's corpus dump to draw from)
#   - targets that grow the disks by different amounts, or a smaller target:
#     a FAIL (ht1-bsd.sh makes each target its disk plus one amount; Haiku's
#     family is grow_only, so neither is drawn)
#
# Env (bs2-host tier1 sets them): BS2_CASE (the case file), BS2_NAME (its name:
# ht1-bsd.sh's GV), BS2_TIER (1), BS2_HOST (bs2-host's path).

BS2_FILE=${BASH_SOURCE[0]}
[[ -z ${BS2_PREPARE:-} ]] || { echo "ht1-bsd: BS2_PREPARE: a Haiku source has no preparation (bs2-host source takes its corpus dump; each case boots and backs up its own source)" >&2; exit 2; }
[[ -n ${BS2_CASE:-} && -n ${BS2_NAME:-} && -n ${BS2_HOST:-} ]] || { echo "ht1-bsd: HT_VARIANT=bs2 needs BS2_CASE, BS2_NAME and BS2_HOST (bs2-host tier1 sets them)" >&2; exit 2; }
[[ -f $BS2_CASE ]] || { echo "ht1-bsd: BS2_CASE=$BS2_CASE: no such file" >&2; exit 2; }
BS2_TIER=${BS2_TIER:-1}
[[ $BS2_TIER == 1 ]] || { echo "ht1-bsd: BS2_TIER=$BS2_TIER: Haiku's BackShot2 runs tier 1 only (tier 2 keeps one UEFI NVRAM over the rescuer's and the restored boot, which ht1-bsd.sh hasn't; haiku6 is BIOS)" >&2; exit 2; }
[[ ${HT_RESUME:-} != 1 ]] || { echo "ht1-bsd: HT_RESUME=1 goes with a plain run, not a BackShot2 case" >&2; exit 2; }

# What bs2-host apply says the case asks for (R/bs2-info.sh, read by bs2_info_load).
BS2_SNAPS=1 BS2_RESTORE=0 BS2_CONTENT=0 BS2_EDITS=0 BS2_FLAGS=() BS2_JUDGE=(--expect) BS2_FSJUDGE=() BS2_TARGETS=()
BS2_REFORMAT=() BS2_FSMETA=() BS2_SHARE_BACKUP=0 BS2_SEED=() BS2_EXPECT=()
BS2_INFO=""   # "ok" once read and checked
BS2_WHY=""    # why the last bs2_info_load or bs2_dump_as couldn't

# R/bs2-info.sh read, once, its numbers checked before (( )) or $(( )) sees one
# (bash abandons the whole phase loop on a malformed expression).  1, BS2_WHY
# saying why, when it can't be.
bs2_info_load() {
    [[ $BS2_INFO == ok ]] && return 0
    [[ -s $R/bs2-info.sh ]] || { BS2_WHY="no bs2-info.sh (bs2-host apply's, at the source phase's end)"; return 1; }
    # shellcheck disable=SC1091
    . "$R/bs2-info.sh" || { BS2_WHY="bs2-info.sh doesn't read"; return 1; }
    [[ $BS2_SNAPS =~ ^[1-9][0-9]{0,3}$ && $BS2_RESTORE =~ ^[0-9]{1,4}$ ]] && ((BS2_RESTORE < BS2_SNAPS)) ||
        { BS2_WHY="bs2-info.sh: BS2_SNAPS '$BS2_SNAPS', BS2_RESTORE '$BS2_RESTORE'"; return 1; }
    [[ $BS2_CONTENT == [01] ]] || { BS2_WHY="bs2-info.sh: BS2_CONTENT '$BS2_CONTENT'"; return 1; }
    ((${#BS2_TARGETS[@]} == n)) || { BS2_WHY="bs2-info.sh: ${#BS2_TARGETS[@]} targets for $n disks"; return 1; }
    local t
    for t in "${BS2_TARGETS[@]}"; do
        [[ $t =~ ^[1-9][0-9]{0,17}$ ]] || { BS2_WHY="bs2-info.sh: a target of '$t' bytes"; return 1; }
    done
    BS2_INFO=ok
}

# What the case asks that isn't built for Haiku (the header's list), in words; nothing when all is.
bs2_unbuilt() {
    if [[ $BS2_CONTENT == 1 ]]; then
        echo "content drift isn't built for Haiku: no BFS content recipe, and Linux can't write BFS (the family draws none); the case can't run as drawn"
    elif ((${#BS2_REFORMAT[@]})); then
        echo "load's --reformat ${BS2_REFORMAT[*]} isn't built for Haiku's BFS; the case can't run as drawn"
    fi
}

# dumps/src.json made dumps/WHICH.json (live: the source's own dump; drifted: the
# case's layout).  1, BS2_WHY saying why, when there is none.
bs2_dump_as() {  # live|drifted
    local f=$R/dumps/$1.json
    [[ -s $f ]] || { BS2_WHY="no dumps/$1.json (the source phase writes it)"; return 1; }
    cmp -s "$f" "$R/dumps/src.json" || cp "$f" "$R/dumps/src.json" || { BS2_WHY="couldn't copy dumps/$1.json to dumps/src.json"; return 1; }
}

# End of phase_source: the drifted layout, and what the case asks for.
bs2_after_source() {
    [[ -s $R/dumps/src.json ]] || return   # (no fresh dump: the source phase's FAIL says why)
    cp "$R/dumps/src.json" "$R/dumps/live.json" || { bad "bs2: the source's dump couldn't be kept as dumps/live.json"; return; }
    local uefi=0; [[ " ${fw[*]} " == *" --uefi "* ]] && uefi=1
    BS2_INFO=""
    if ! python3 "$BS2_HOST" apply "$BS2_CASE" "$R/dumps/live.json" "$R/dumps/drifted.json" --tier "$BS2_TIER" --uefi "$uefi" \
        > "$R/bs2-info.sh" 2> "$R/logs/bs2-apply.err"; then
        rm -f "$R/bs2-info.sh"
        bad "bs2-host apply: $(tail -1 "$R/logs/bs2-apply.err")"
        return
    fi
    bs2_info_load || { bad "bs2-host apply: $BS2_WHY"; return; }
    local why; why=$(bs2_unbuilt)
    [[ -z $why ]] || { bad "bs2: $why"; return; }
    ok "the case's ${BS2_EDITS:-0} edits applied to the fresh dump (targets ${BS2_TARGETS[*]}, options ${BS2_FLAGS[*]:-none}, $BS2_SNAPS snapshot(s), restoring number $BS2_RESTORE): dumps/drifted.json, load's layout and the judge's; dumps/live.json the source's own"
}

# phase_backup: ht1-bsd.sh's, by the source's own dump; then, for a --snapshot
# case, the other snapshots (bs2_rounds).
bs2_phase_backup() {
    local why=""
    if ! bs2_info_load; then why="the case's settings: $BS2_WHY (run the source phase)"
    elif ! bs2_dump_as live; then why="the source's own dump: $BS2_WHY"
    else why=$(bs2_unbuilt); fi
    if [[ -n $why ]]; then
        say "== backup"
        BACKUP_STATE=failed
        # (bs2_after_source said it already when this run had the source phase.)
        if [[ " ${PHASES[*]} " == *" source "* && -s $R/bs2-info.sh ]]; then say "note: backup not run: bs2: $why"
        else bad "bs2: $why"; fi
        return
    fi
    bs2_plain_backup
    ((BS2_SNAPS > 1)) || return 0
    [[ $BACKUP_STATE == ok ]] || { say "note: the case's other $((BS2_SNAPS - 1)) snapshot(s) not taken: the backup failed"; return 0; }
    bs2_rounds
}

# The other snapshots of a --snapshot case, in a rescuer of their own on the
# backup's (R/rescuer.qcow2, which holds the repository): before each, the
# round's seeded changes (bs2-host change into a mirror on the host, under
# srv/bs2/rounds) written into the source's BFS mounted read-write (put: mode
# 755, the round's files only, the ones the mirror no longer has removed), then
# mounted read-only again and backed up; at the snapshot load restores, the
# source's files listed again (R/src.listing, what verify compares with).  Last,
# the repository's snapshots (R/bs2-snapshots.json: bs2_snapshot's).
bs2_rounds() {
    BACKUP_STATE=failed
    say "note: backup: $((BS2_SNAPS - 1)) more snapshot(s), a seeded change under /srv/bs2/rounds before each (bs2-host change), in a rescuer of its own; load restores number $BS2_RESTORE (0 the first)"
    resc_up "$rkey" "$RESC" "$R/logs/backup-rounds-serial.log" "${rfw[@]}" --memory 3072 "${s_resc[@]}" "${all_src[@]}" ||
        { bad "rescuer boots (the snapshot rounds' rescuer)"; vm_down "$rkey"; return; }
    rescuer_ready $((1 + n)) || { harness "rescuer setup (the snapshot rounds' rescuer's disks: $RR_WHY)"; vm_down "$rkey"; return; }
    local ro=$R/logs/bs2-rounds-mount.sh rw=$R/logs/bs2-rounds-mount-rw.sh log=$R/logs/bs2-rounds.log
    mount_script "$R/dumps/src.json" 1 /mnt/src > "$ro" 2>> "$log" ||
        { bad "the mount script for the snapshot rounds (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
    sed 's/mount -ro -t bfs /mount -t bfs /' "$ro" > "$rw"
    grep -q 'mount -t bfs ' "$rw" ||
        { harness "bs2: the snapshot rounds' read-write mount: no BFS mount in logs/bs2-rounds-mount.sh"; vm_down "$rkey"; return; }
    local um; um=$(umount_script "$R/dumps/src.json" /mnt/src)
    local mirror=$R/tmp/bs2-rounds rounds=/mnt/src/srv/bs2/rounds r f names lrc li
    local rustic="$RH/rustic-bko -r $RH/repo --password-file $RH/repo-password --no-progress --no-cache"
    rm -rf "$mirror"; mkdir -p "$mirror"
    for ((r = 1; r < BS2_SNAPS; r++)); do
        python3 "$BS2_HOST" change "$BS2_CASE" "$mirror" "$r" >> "$log" 2>&1 ||
            { bad "content change $r (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
        names=$(cd "$mirror/srv/bs2/rounds" && ls -A | tr '\n' ' ')
        { shk "$rkey" < "$rw" && sshk "$rkey" "mkdir -p $rounds"; } >> "$log" 2>&1 ||
            { bad "mount the source read-write in the rescuer, for change $r (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
        for f in $names; do
            put "$rkey" "$mirror/srv/bs2/rounds/$f" "$rounds/$f" >> "$log" 2>&1 ||
                { bad "content change $r: $f into the source (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
        done
        sshk "$rkey" "cd $rounds && for f in *; do case ' $names ' in *\" \$f \"*) ;; *) rm -f \"\$f\" ;; esac; done; sync; ls -A $rounds" >> "$log" 2>&1 ||
            { bad "content change $r: the round's old files out of the source (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
        printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1
        shk "$rkey" < "$ro" >> "$log" 2>&1 ||
            { bad "mount the source read-only in the rescuer, for backup $((r + 1)) (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
        if TMO=7200 sshk "$rkey" "$rustic backup --set-atime yes /mnt/src" >> "$R/logs/backup.log" 2>&1; then
            ok "rustic-bko backup $((r + 1)) of $BS2_SNAPS, after change $r ($(sshk "$rkey" "du -sh $RH/repo" | cut -f1))"
        else
            bad "rustic-bko backup $((r + 1)) of $BS2_SNAPS (logs/backup.log)"; vm_down "$rkey"; return
        fi
        if ((r == BS2_RESTORE)); then
            for li in 1 2 3; do
                [[ $li == 1 ]] || { echo "ht1-bsd: no answer listing the source's files at snapshot $r (exit $lrc), try $li of 3" >&2; sleep 3; }
                TMO=3600 sshk "$rkey" "$(list_tree /mnt/src)" > "$R/src.listing" 2> "$R/logs/fsmeta-src.log"; lrc=$?
                [[ $lrc == 255 && ! -s $R/src.listing && ! -s $R/logs/fsmeta-src.log ]] || break
            done
            if [[ $lrc != 0 || ! -s $R/src.listing ]]; then
                bad "the listing of the source's files at snapshot $r: exit $lrc (logs/fsmeta-src.log)"
                printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return
            fi
            ok "the source's files listed at snapshot $r, the one load restores ($(grep -c . "$R/src.listing") lines)"
        fi
        printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1
    done
    if ! TMO=600 sshk "$rkey" "$rustic snapshots --json" > "$R/bs2-snapshots.json" 2>> "$R/logs/backup.log"; then
        bad "rustic-bko snapshots --json (logs/backup.log)"; vm_down "$rkey"; return
    fi
    vm_down "$rkey"
    local snap
    snap=$(bs2_snapshot 2>> "$log") || { bad "the case's snapshots: $(tail -1 "$log") (bs2-snapshots.json)"; return; }
    ok "$BS2_SNAPS snapshots in the repository; load restores $snap"
    BACKUP_STATE=ok
}

# The snapshot load restores: the case's (by its index, oldest first), else
# ht1-bsd.sh's; ID:PATH, as latest:PATH, so the tree lands at the target's root.
# Exit 1 (why on stderr) when bs2-snapshots.json hasn't BS2_SNAPS of them.
bs2_snapshot() {
    ((BS2_SNAPS > 1)) || { echo "latest:/mnt/src"; return 0; }
    python3 - "$R/bs2-snapshots.json" "$BS2_RESTORE" /mnt/src "$BS2_SNAPS" <<'PY'
import json, sys
def walk(v, out):
    if isinstance(v, dict):
        if "id" in v and "time" in v:
            out.append((v["time"], v["id"]))
        for x in v.values():
            walk(x, out)
    elif isinstance(v, list):
        for x in v:
            walk(x, out)
out = []
try:
    walk(json.load(open(sys.argv[1])), out)
except (OSError, ValueError) as e:
    sys.exit(f"bs2-snapshots.json: {e}")
out = sorted(set(out))
if len(out) != int(sys.argv[4]):
    sys.exit(f"bs2-snapshots.json lists {len(out)} snapshots, the case took {sys.argv[4]}")
print(out[int(sys.argv[2])][1] + ":" + sys.argv[3])
PY
}

# phase_rebuild, after its grow: the targets of the case's sizes (grow, the
# caller's, by how much each is bigger than its disk).  1 (bad said): the
# rebuild doesn't run.
bs2_grow() {
    bs2_info_load || { bad "bs2: the case's settings: $BS2_WHY"; return 1; }
    local i s d d0=""
    for ((i = 0; i < n; i++)); do
        s=$(size_of "${imgs[i]}")
        [[ $s =~ ^[0-9]+$ ]] || { bad "bs2: the size of ${imgs[i]}: '$s'"; return 1; }
        d=$((BS2_TARGETS[i] - s))
        [[ -n $d0 ]] || d0=$d
        ((d == d0)) || { bad "bs2: the case's targets (${BS2_TARGETS[*]} bytes) grow its disks by different amounts: ht1-bsd.sh makes every target its disk plus one amount"; return 1; }
    done
    ((d0 >= 0)) || { bad "bs2: a target smaller than its disk (by $((-d0)) bytes): load's --fit-largest isn't drawn for Haiku (grow_only)"; return 1; }
    grow=$d0
    say "note: rebuild: targets of the case's sizes (${BS2_TARGETS[*]} bytes: each disk + $d0)"
}

# phase_rebuild, after its repo: the case's options on every load (map, the
# caller's), and its snapshot (repo's --snapshot).  1 (bad said): not run.
bs2_load_args() {
    bs2_info_load || { bad "bs2: the case's settings: $BS2_WHY"; return 1; }
    local snap i
    snap=$(bs2_snapshot 2>> "$R/logs/bs2-rounds.log") ||
        { bad "bs2: the snapshot load restores, number $BS2_RESTORE of $BS2_SNAPS: $(tail -1 "$R/logs/bs2-rounds.log")"; return 1; }
    for ((i = 0; i < ${#repo[@]}; i++)); do
        [[ ${repo[i]} == --snapshot ]] && repo[i + 1]=$snap
    done
    map+=("${BS2_FLAGS[@]}")
    say "note: load takes the drifted layout, the case's options (${BS2_FLAGS[*]:-none}) and the snapshot $snap"
}

# phase_verify, before its judge: judge.py's flags (grow, the caller's) are
# the case's: --expect, against dumps/src.json, the drifted layout here.
bs2_judge_args() {
    if bs2_info_load; then
        grow=("${BS2_JUDGE[@]}")
    else
        bad "bs2: the case's settings for the judge: $BS2_WHY"
        grow=(--expect)
    fi
}

# Before the phase loop: the phases wrapped, and this file and the case in the manifest.
bs2_wrap() {
    local f
    for f in phase_source phase_backup phase_rebuild phase_verify; do
        declare -F "$f" >/dev/null || ht_die "bs2: no $f to wrap"
        eval "bs2_plain_${f#phase_}() $(declare -f "$f" | tail -n +2)"
    done
    phase_source() { bs2_plain_source; bs2_after_source; }
    phase_backup() { bs2_phase_backup; }
    phase_rebuild() {
        if ! bs2_dump_as drifted; then say "== rebuild"; bad "bs2: the case's layout for load: $BS2_WHY"; return; fi
        bs2_plain_rebuild
    }
    phase_verify() {
        if ! bs2_dump_as drifted; then say "== verify"; bad "bs2: the case's layout for the verify: $BS2_WHY"; return; fi
        bs2_plain_verify
    }
    {
        echo "sha256 $(sha256sum < "$BS2_FILE" | cut -c1-64) $BS2_FILE"
        echo "bs2-case $(sha256sum < "$BS2_CASE" | cut -c1-64) $BS2_CASE"
    } >> "$R/logs/manifest.txt"
    say "note: BackShot2 case $BS2_NAME, tier $BS2_TIER, through ht1-bsd.sh's case mode for Haiku ($(basename "$BS2_FILE")): it boots its own source and backs it up (no preparation), and has no content drift or tier 2"
}
