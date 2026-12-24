# BackShot2's tiers 1 and 2 for the BSD guests, inside ht1-bsd.sh
# (docs/design/bs2-all.md, "A4: the BSDs' tiers 1 and 2"; bs2lib/bsd.py has the
# rules).  ht1-bsd.sh sources it when HT_VARIANT=bs2 and PLAT is freebsd, netbsd,
# openbsd or dragonfly.  A case runs HoltTest1's four phases with these changes:
#
#   source   as ever, then the case's edits applied to the fresh dump (bs2-host
#            apply: the drifted layout load is given), and the content drift's
#            scripts made from the case (bs2-host bsd-scripts)
#   backup   a case with no content drift and one snapshot: HoltTest1's own.
#            Else, in the one rescuer boot: for each of the case's N backups,
#            the source mounted read-write (the mount script's mounts and GELI
#            attaches without -r) and the drift made by a sh script and its
#            payload (the content first, then change R before backup R), then
#            mounted read-only and backed up; the mtree listing (and a key-file
#            GELI provider's file list) at the backup the case restores.  Only
#            where /srv/bs2 is on UFS or FFS: elsewhere (ZFS, HAMMER2) a
#            --snapshot case backs up the same tree N times
#   rebuild  targets of the case's sizes (bs2_grow, bs2_targets), the case's
#            load options after the map and its snapshot (bs2_load_args);
#            HoltTest1's refusals, dry run and edges are HT_QUICK's (bs2-host
#            tier1 sets it); at tier 2, the restored disks' first boot (below),
#            its last step
#   verify   judge.py --expect against the drifted layout, with the flags the
#            case's options call for (bs2_judge_args); the mtree compare is
#            against the listing of the snapshot restored
#
# dumps/src.json, which every phase of ht1-bsd.sh reads, is the source's own
# dump (dumps/live.json, kept by the source phase) in the source and backup
# phases (the source is mounted by it) and the drifted layout (dumps/drifted.json)
# in the rebuild and the verify (load's layout, the restored disks' mounts and
# the judge's first dump), as Haiku's ht1-bsd-bs2-haiku.sh does.
#
# Tier 2 (a UEFI source: alpinebsd, freebsd15-geli, freebsd15-geli-ufs): the
# BSDs' rescuers are BIOS guests and load writes no NVRAM entry on a BSD (the
# loader goes on the ESP's removable path), so no NVRAM is shared with the
# rescuer as on Linux.  Instead the restored disks boot twice on one NVRAM kept
# in R/vars.fd (vm-run --uefi-vars), each behind a PCIe root port of its own
# (--disk-ports, Secure Boot off): first at the rebuild's end, on a throwaway
# overlay, from a fresh store, then in the verify as ever (its --snapshot
# boot), from the boot option that first boot left; judge.py takes
# --nvram-kept --disk-ports (bs2-host apply's).  A verify run alone boots on
# the R/vars.fd its rebuild left.
#
# Env (bs2-host tier1 sets them): BS2_CASE (the case file), BS2_NAME (its name:
# GV, set by ht1-bsd.sh), BS2_TIER (1 or 2), BS2_HOST (bs2-host's path), and
# HT_QUICK=1.  bko-holt is the platform's, which ht1-bsd.sh picks (HT_HOLT_BIN's
# or holt-bin's PLAT/bko-holt: bs2-host holt_for() gives no HT_HOLT), never
# bs2-host's Linux one.  Nothing is prepared (sources.no_prep(): the cases are
# drawn from the corpus dump); each case boots its own source.
#
# ht1-bsd.sh sources testvm/backshot2/ht1-bsd-bs2-PLAT.sh, which for the four
# BSDs sources this file, and calls its hooks (its "# t2-only: bs2" blocks, the
# same as Haiku's ht1-bsd-bs2-haiku.sh's, and bs2_targets):
#   bs2_wrap        before the phases: the phases wrapped (below)
#   bs2_grow        in phase_rebuild, before its targets are made: its grow
#                   (the caller's local); 1 (a FAIL said) stops the rebuild
#   bs2_targets     optional, once they are made: made again where the case's
#                   targets grow its disks by different amounts
#   bs2_load_args   in phase_rebuild, after its repo: the case's options on
#                   every load (map) and the snapshot restored (repo); 1 (a
#                   FAIL said) stops the rebuild
#   bs2_judge_args  in phase_verify, before its judge: judge.py's flags (grow)

[[ -n ${BS2_CASE:-} && -n ${BS2_HOST:-} ]] || { echo "ht1-bsd: HT_VARIANT=bs2 needs BS2_CASE, BS2_NAME and BS2_HOST" >&2; exit 2; }
[[ -f $BS2_CASE ]] || { echo "ht1-bsd: BS2_CASE: no such file: $BS2_CASE" >&2; exit 2; }
# (The refusals, the dry run and the edges' checks read the targets at the
# source's sizes, which a case's aren't.)
[[ ${HT_QUICK:-} == 1 ]] || { echo "ht1-bsd: HT_VARIANT=bs2 runs with HT_QUICK=1 (bs2-host tier1 sets it)" >&2; exit 2; }
[[ -z ${HT_RESUME:-} ]] || { echo "ht1-bsd: HT_VARIANT=bs2 takes no HT_RESUME" >&2; exit 2; }
BS2_TIER=${BS2_TIER:-1}
[[ $BS2_TIER == [12] ]] || { echo "ht1-bsd: BS2_TIER is 1 or 2, not '$BS2_TIER'" >&2; exit 2; }
# What bs2-host apply and bsd-scripts set (R/bs2-info.sh, R/bs2-bsd.sh), as a
# case with no edits would have them.
BS2_EDITS=0 BS2_SNAPS=1 BS2_RESTORE=0 BS2_CONTENT=0 BS2_FLAGS=() BS2_JUDGE=(--expect) BS2_TARGETS=() BS2_REFORMAT=()
BS2_BSD_FS="" BS2_BSD_WRITABLE=0 BS2_BSD_PLANTED=0
# The scripts and payloads (bs2-host bsd-scripts), made in the source phase; a
# payload goes once its script has run.
BS2_DIR=$R/bs2
BS2_UEFI=0 BS2_VFW=() BS2_WHY="" BS2_STOP=""

# dumps/src.json made dumps/WHICH.json (live: the source's own dump; drifted:
# the case's layout).  1, BS2_WHY saying why, when there is none.
bs2_dump_as() {  # live|drifted
    local f=$R/dumps/$1.json
    [[ -s $f ]] || { BS2_WHY="no dumps/$1.json (the source phase's)"; return 1; }
    cmp -s "$f" "$R/dumps/src.json" || cp "$f" "$R/dumps/src.json" || { BS2_WHY="couldn't copy dumps/$1.json to dumps/src.json"; return 1; }
}

# Before the phases (ht1-bsd.sh): tier 2's firmware options (fw and the disks
# are known here), and the phases take the case's hooks.  A run from rebuild
# or verify takes the settings the source phase left; without them it runs no
# phase (a harness FAIL says why).
bs2_wrap() {
    HT_BULK+=(bs2)
    [[ " ${fw[*]} " == *" --uefi "* ]] && BS2_UEFI=1
    if ((BS2_TIER == 2)); then
        ((BS2_UEFI)) || { echo "ht1-bsd: tier 2 is for UEFI sources ($G's vm-run-options: ${fw[*]:-none})" >&2; exit 2; }
        # Each target behind a root port of its own from pcie.0's slot 3 on, as ht1-bs2.sh's.
        local ports=() i
        for ((i = 0; i < n; i++)); do ports+=($((3 + i))); done
        BS2_VFW=(--uefi-vars "$R/vars.fd" --disk-ports "$(IFS=,; echo "${ports[*]}")")
        [[ " ${fw[*]} " == *" --no-secure-boot "* ]] || BS2_VFW+=(--no-secure-boot)
        HT_BULK+=(vars.fd 'dst-*.t2.qcow2')
    fi
    eval "phase_source_plain() $(declare -f phase_source | tail -n +2)"
    phase_source() { phase_source_plain; bs2_after_source; }
    eval "phase_backup_plain() $(declare -f phase_backup | tail -n +2)"
    phase_backup() {
        bs2_stopped backup && return
        if ! bs2_dump_as live; then say "== backup"; bad "bs2: the source's own dump for the backup: $BS2_WHY"; BACKUP_STATE=failed; return; fi
        bs2_phase_backup
    }
    eval "phase_rebuild_plain() $(declare -f phase_rebuild | tail -n +2)"
    phase_rebuild() {
        bs2_stopped rebuild && return
        if ! bs2_dump_as drifted; then say "== rebuild"; bad "bs2: the case's layout for load: $BS2_WHY"; return; fi
        local f0=$fails; phase_rebuild_plain; bs2_first_boot "$f0"
    }
    eval "phase_verify_plain() $(declare -f phase_verify | tail -n +2)"
    phase_verify() {
        bs2_stopped verify && return
        if ! bs2_dump_as drifted; then say "== verify"; bad "bs2: the case's layout for the verify: $BS2_WHY"; return; fi
        fw+=("${BS2_VFW[@]}"); phase_verify_plain
    }
    if [[ ${PHASES[0]} != source ]]; then
        local f
        for f in "$R/bs2-info.sh" "$R/bs2-bsd.sh"; do
            [[ -s $f ]] || { harness "bs2: a run from ${PHASES[0]} needs the source phase's ${f##*/}: no phase run"; PHASES=(); return 0; }
            # shellcheck disable=SC1090
            . "$f"
        done
    fi
    return 0
}

# bs2_stopped PHASE: 0 (a note said) when the source phase couldn't set the
# case up (bs2-host apply or bsd-scripts FAILed): no phase after it runs, so
# that FAIL, the harness's, stays the run's only one.
bs2_stopped() {
    [[ -n $BS2_STOP ]] || return 1
    say "== $1"; say "note: $1 not run: the case couldn't be set up (its FAIL line above)"
    BACKUP_STATE=failed
}

# End of phase_source: the drifted layout, what the case asks for, and its
# content drift's scripts.
bs2_after_source() {
    [[ -s $R/dumps/src.json ]] || return   # (no fresh dump: the source phase's FAIL says why)
    rm -f "$R/dumps/drifted.json"
    cp "$R/dumps/src.json" "$R/dumps/live.json" || { bad "bs2: the source's dump couldn't be kept as dumps/live.json"; return; }
    # (--uefi 0: ht1-bsd.sh gives load no --no-nvram of its own, so a case's own goes through.)
    if python3 "$BS2_HOST" apply "$BS2_CASE" "$R/dumps/live.json" "$R/dumps/drifted.json" --tier "$BS2_TIER" --uefi 0 \
        > "$R/bs2-info.sh" 2> "$R/logs/bs2-apply.err"; then
        # shellcheck disable=SC1091
        . "$R/bs2-info.sh"
        [[ $BS2_SNAPS =~ ^[1-9][0-9]*$ && $BS2_RESTORE =~ ^[0-9]+$ ]] && ((BS2_RESTORE < BS2_SNAPS)) ||
            { bad "bs2-host apply: BS2_SNAPS '$BS2_SNAPS', BS2_RESTORE '$BS2_RESTORE' (bs2-info.sh)"; BS2_STOP=1; return; }
        ((${#BS2_REFORMAT[@]} == 0)) || { bad "bs2-host apply: the case's --reformat ${BS2_REFORMAT[*]}: no BSD layout takes one"; BS2_STOP=1; return; }
        ok "the case's ${BS2_EDITS:-0} edits applied to the fresh dump (targets ${BS2_TARGETS[*]}, options ${BS2_FLAGS[*]:-none})"
    else
        bad "bs2-host apply: $(tail -1 "$R/logs/bs2-apply.err")"; BS2_STOP=1
        return
    fi
    rm -rf "$BS2_DIR"
    if python3 "$BS2_HOST" bsd-scripts "$BS2_CASE" "$R/dumps/live.json" "$BS2_DIR" --root /mnt/src --payload-dir "$RH" \
        > "$R/bs2-bsd.sh" 2> "$R/logs/bs2-bsd-scripts.err"; then
        # shellcheck disable=SC1091
        . "$R/bs2-bsd.sh"
        [[ $BS2_CONTENT != 1 ]] || ok "the content drift's plant script: $BS2_BSD_PLANTED entries on $BS2_BSD_FS ($(du -sh "$BS2_DIR/plant.bin" | cut -f1) of payload)"
    else
        bad "bs2-host bsd-scripts: $(tail -1 "$R/logs/bs2-bsd-scripts.err")"; BS2_STOP=1
    fi
}

# ---- the backup -------------------------------------------------------------

bs2_phase_backup() {
    if [[ $BS2_CONTENT != 1 ]] && ((BS2_SNAPS == 1)); then
        phase_backup_plain
        echo "latest:/mnt/src" > "$R/bs2-snapshot"
        return
    fi
    say "== backup"
    say "note: BackShot2: $BS2_SNAPS backup(s)$([[ $BS2_CONTENT == 1 ]] && echo ", the content drift planted first"); the case restores backup $((BS2_RESTORE + 1))"
    BACKUP_STATE=failed
    rm -f "$RESC" "$R/bs2-snapshot"; qemu-img create -q -f qcow2 -b "$rimg" -F qcow2 "$RESC"
    qemu-img resize -q "$RESC" +8G 2>/dev/null || true
    local geli sr ck=""
    geli=$(geli_provs "$R/dumps/src.json" 2>/dev/null) || geli=""
    sr=$(sr_vols "$R/dumps/src.json" 2>/dev/null) || sr=""
    [[ -n $geli$sr ]] && ck=$gpass
    CONSOLE_KEY=$ck resc_up "$rkey" "$RESC" "$R/logs/backup-serial.log" "${rfw[@]}" --memory 3072 "${s_resc[@]}" "${all_src[@]}" ||
        { bad "rescuer boots"; vm_down "$rkey"; return; }
    rescuer_ready $((1 + n)) || { harness "rescuer setup (the backup's rescuer's disks: $RR_WHY)"; vm_down "$rkey"; return; }
    if [[ -n $geli$sr ]]; then
        geli_key_put "$rkey" "$geli" || { bad "the GELI or softraid passphrase into the rescuer's tmpfs $GELI_DIR${GELI_WHY:+: $GELI_WHY}"; vm_down "$rkey"; return; }
    fi
    put "$rkey" "$RUSTIC" $RH/rustic-bko
    head -c 24 /dev/urandom | base64 > "$R/repo-password"
    put "$rkey" "$R/repo-password" $RH/repo-password
    mount_script "$R/dumps/src.json" 1 /mnt/src > "$R/logs/backup-mount.sh" 2>> "$R/logs/backup-mount.log" ||
        { bad "the mount script (logs/backup-mount.log)"; bs2_backup_end "$geli$sr"; return; }
    attrs_plant_resc   # (ht1-bsd.sh's)
    # Read-write, to plant: the same mounts and GELI attaches, without -r.
    sed -e 's/; mount -r -t /; mount -t /' -e 's/geli attach -r /geli attach /' "$R/logs/backup-mount.sh" > "$R/logs/backup-mount-rw.sh"
    local rus="$RH/rustic-bko -r $RH/repo --password-file $RH/repo-password --no-progress --no-cache" r
    TMO=600 sshk "$rkey" "rm -rf $RH/repo; $rus init" > "$R/logs/backup.log" 2>&1 ||
        { bad "rustic-bko init (logs/backup.log)"; bs2_backup_end "$geli$sr"; return; }
    for ((r = 0; r < BS2_SNAPS; r++)); do
        if [[ $BS2_CONTENT == 1 ]] || ((r > 0)); then
            bs2_drift "$r" || { bs2_backup_end "$geli$sr"; return; }
        fi
        if shk "$rkey" < "$R/logs/backup-mount.sh" >> "$R/logs/backup-mount.log" 2>&1; then
            if ((r == 0)); then
                ok "the source mounted read-only in the rescuer"
                grep '^HT1-POOL ' "$R/logs/backup-mount.log" | head -n 1 | while read -r _ pn rest; do ok "the source's pool $pn imported from all its disks ($rest)"; done
                grep '^HT1-SR ' "$R/logs/backup-mount.log" | head -n 1 | while read -r _ vn rest; do ok "the source's softraid volume $vn attached with the passphrase ($rest)"; done
            fi
        else
            bad "mount the source read-only (logs/backup-mount.log)"; bs2_backup_end "$geli$sr"; return
        fi
        ((r == BS2_RESTORE)) && bs2_geli_files "$geli"
        if TMO=7200 sshk "$rkey" "$rus backup --set-atime yes /mnt/src" >> "$R/logs/backup.log" 2>&1; then
            ok "rustic-bko backup $((r + 1)) of $BS2_SNAPS ($(sshk "$rkey" "du -sh $RH/repo" | cut -f1))"
        else
            bad "rustic-bko backup $((r + 1)) (logs/backup.log)"
            bs2_umount_script "$R/dumps/src.json" /mnt/src | shk "$rkey" >> "$R/logs/backup-mount.log" 2>&1
            bs2_backup_end "$geli$sr"; return
        fi
        ((r == BS2_RESTORE)) && bs2_listing
        bs2_umount_script "$R/dumps/src.json" /mnt/src | shk "$rkey" >> "$R/logs/backup-mount.log" 2>&1
    done
    # The snapshot the case restores, by its index, oldest first, as ID:PATH.
    if TMO=600 sshk "$rkey" "$rus snapshots --json" > "$R/bs2-snapshots.json" 2>> "$R/logs/backup.log" &&
        bs2_snapshot_of "$R/bs2-snapshots.json" > "$R/bs2-snapshot" 2>> "$R/logs/backup.log" && [[ -s $R/bs2-snapshot ]]; then
        BACKUP_STATE=ok
        ok "the case restores backup $((BS2_RESTORE + 1)) of $BS2_SNAPS: $(<"$R/bs2-snapshot")"
    else
        rm -f "$R/bs2-snapshot"
        bad "rustic-bko snapshots: not $BS2_SNAPS snapshots to pick backup $((BS2_RESTORE + 1)) from (bs2-snapshots.json, logs/backup.log)"
    fi
    bs2_backup_end "$geli$sr"
}
bs2_backup_end() { [[ -z $1 ]] || geli_key_rm "$rkey"; vm_down "$rkey"; }   # GELI|SOFTRAID

# umount_script's, each pool's export made sure of (tried again until the pool
# is gone, its last error said), before the next backup's import of it, and
# before the GELI detaches that follow it.  umount_script's own export ("-f
# 2>/dev/null || true") can fail unseen: on bs2a-20261221-1829 every ZFS
# --snapshot case (freebsd15, freebsd15-mirror) met backup 2's read-only import
# with "cannot import ID: a pool with that name already exists", nothing in the
# log after backup 1's unmounts.  Most likely a pool imported readonly=on
# doesn't sync, so its export (spa_export_common) doesn't wait for the objsets
# the unmounts left evicting and finds the pool busy just after; the loop's
# last error says if not.  (HoltTest1 exports once, before the rescuer goes
# down, which hides it; ht1-bsd.sh's umount_script is shared.)
bs2_umount_script() { # LAYOUT MP
    local line
    umount_script "$1" "$2" | while IFS= read -r line; do
        if [[ $line =~ ^zpool\ export\ -f\ ([^ ]+)\ 2\>/dev/null\ \|\|\ true$ ]]; then
            local pn=${BASH_REMATCH[1]}
            printf '%s\n' "i=0; while zpool list -H -o name $pn >/dev/null 2>&1; do i=\$((i + 1)); e=\$(zpool export -f $pn 2>&1) && break; [ \$i -lt 30 ] || { echo \"bs2: the pool $pn is still imported after \$i exports: \$e\"; break; }; sleep 2; done"
        else
            printf '%s\n' "$line"
        fi
    done
}

# bs2_drift R: round R's drift on the source, mounted read-write: the content
# planted (R 0), change R (R > 0).  Exit 1: a FAIL said, the backup stops.
bs2_drift() {
    local r=$1 what pay rc
    if [[ $BS2_BSD_WRITABLE != 1 ]]; then
        if [[ $BS2_CONTENT == 1 ]]; then bad "content planting: /srv/bs2 is on ${BS2_BSD_FS:-?}, which no BSD recipe plants on"; return 1; fi
        say "note: backup $((r + 1)): /srv/bs2 is on ${BS2_BSD_FS:-?}, which BackShot2 doesn't write on a BSD: backed up as it was"
        return 0
    fi
    if ((r == 0)); then what=plant pay=bs2-plant.bin; else what=change-$r pay=bs2-change.bin; fi
    [[ -s $BS2_DIR/$what.sh && -f $BS2_DIR/$what.bin ]] || { bad "content planting: no $what script (bs2-host bsd-scripts; logs/bs2-bsd-scripts.err)"; return 1; }
    shk "$rkey" < "$R/logs/backup-mount-rw.sh" >> "$R/logs/backup-mount-rw.log" 2>&1 ||
        { bad "mount the source read-write in the rescuer, to plant (logs/backup-mount-rw.log)"; return 1; }
    if put "$rkey" "$BS2_DIR/$what.bin" "$RH/$pay"; then
        TMO=1800 shk "$rkey" < "$BS2_DIR/$what.sh" > "$R/logs/bs2-$what.log" 2>&1; rc=$?
    else
        echo "the payload $what.bin into the rescuer's $RH/$pay: ssh failed" > "$R/logs/bs2-$what.log"; rc=1
    fi
    bs2_umount_script "$R/dumps/src.json" /mnt/src | shk "$rkey" >> "$R/logs/backup-mount-rw.log" 2>&1
    rm -f "$BS2_DIR/$what.bin"
    if ((rc != 0)); then
        bad "content planting (logs/bs2-$what.log): $(grep -c '^could not plant' "$R/logs/bs2-$what.log") not made: $(grep -v '^could not plant' "$R/logs/bs2-$what.log" | tail -1)"
        return 1
    fi
    if ((r == 0)); then ok "content planted: $(tail -1 "$R/logs/bs2-$what.log")"; else ok "content $(tail -1 "$R/logs/bs2-$what.log")"; fi
}

# The source's files, as phase_backup lists them, at the backup the case restores.
bs2_listing() {
    local lrc=0 li
    for li in 1 2 3; do
        [[ $li == 1 ]] || { echo "ht1-bsd: no answer listing the source's files (exit $lrc), try $li of 3" >&2; sleep 3; }
        TMO=3600 sshk "$rkey" "$(list_tree /mnt/src)" > "$R/src.listing" 2> "$R/logs/fsmeta-src.log"; lrc=$?
        [[ $lrc == 255 && ! -s $R/src.listing && ! -s $R/logs/fsmeta-src.log ]] || break
    done
    if [[ $lrc != 0 ]]; then
        bad "the listing of the source's files: exit $lrc$([[ -s $R/logs/fsmeta-src.log ]] && echo ": $(tail -1 "$R/logs/fsmeta-src.log")")"
    elif [[ ! -s $R/src.listing ]]; then
        bad "the listing of the source's files: empty (logs/fsmeta-src.log)"
    fi
}

# A GELI provider opened by a key file (freebsd15-geli-ufs's /data): its files,
# as phase_backup lists them, for the verify's own boot.  GELI: geli_provs' lines.
bs2_geli_files() {
    local geli=$1 gpart gprov gkeyed gmp
    [[ -n $geli ]] || return 0
    while read -r gpart gprov gkeyed _ _; do
        case $gkeyed in keyfile|both) ;; *) continue ;; esac
        geli_holds_pool "$R/dumps/src.json" "$gpart" && continue
        gmp=$(geli_fstab_mp "$R/dumps/src.json" "$gpart")
        [[ -n $gmp ]] || { bad "the source's fstab mounts nothing on $gpart's GELI provider, which a key file opens"; continue; }
        if TMO=1800 sshk "$rkey" "$(geli_files_list "/mnt/src$gmp")" > "$R/logs/source-geli-files-$gpart.txt" 2> "$R/logs/source-geli-files-$gpart.err"; then
            ok "the source's $gmp on $gprov.eli, attached with the key file on the source's root ($(grep -c . "$R/logs/source-geli-files-$gpart.txt") files listed)"
        else
            bad "the source's files on $gmp ($gprov.eli): $(tail -1 "$R/logs/source-geli-files-$gpart.err")"
        fi
    done <<<"$geli"
}

# The snapshot of rustic-bko snapshots --json (FILE) the case restores: its
# BS2_RESTORE'th, oldest first, as ID:/mnt/src; nothing (exit 1) unless there
# are BS2_SNAPS of them.
bs2_snapshot_of() {
    python3 - "$1" "$BS2_RESTORE" "$BS2_SNAPS" /mnt/src <<'PY'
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
walk(json.load(open(sys.argv[1])), out)
snaps = sorted(set(out))
if len(snaps) != int(sys.argv[3]):
    sys.exit(f"{len(snaps)} snapshots, the case made {sys.argv[3]}")
print(snaps[int(sys.argv[2])][1] + ":" + sys.argv[4])
PY
}

# ---- the rebuild ------------------------------------------------------------

# phase_rebuild, before its targets are made: grow (the caller's) by how much
# each target of the case (bs2-host apply's BS2_TARGETS, in the layout's disk
# order: the guest's disks' order) is bigger than its disk, when that is one
# amount; else 0, and bs2_targets makes each again at its own size
# (freebsd15-mirror's cases grow its two disks by different amounts).  1 (a
# FAIL said): the rebuild doesn't run.
bs2_grow() {
    ((${#BS2_TARGETS[@]} == n)) || { bad "bs2: the case has ${#BS2_TARGETS[@]} targets, the guest $n disks (bs2-info.sh)"; return 1; }
    local i s d d0=""
    for ((i = 0; i < n; i++)); do
        [[ ${BS2_TARGETS[i]} =~ ^[1-9][0-9]*$ ]] || { bad "bs2: target $i's size '${BS2_TARGETS[i]}' (bs2-info.sh)"; return 1; }
        s=$(size_of "${imgs[i]}")
        [[ $s =~ ^[0-9]+$ ]] || { bad "bs2: the size of ${imgs[i]}: '$s'"; return 1; }
        d=$((BS2_TARGETS[i] - s))
        ((d >= 0)) || { bad "bs2: target $i smaller than its disk (by $((-d)) bytes): load's --fit-largest isn't drawn for a BSD (grow_only)"; return 1; }
        [[ -n $d0 ]] || d0=$d
        ((d == d0)) || d0=-1
    done
    if ((d0 >= 0)); then grow=$d0; else grow=0; fi
    say "note: rebuild: targets of the case's sizes (${BS2_TARGETS[*]} bytes)"
}

# phase_rebuild, once its targets are made: each made again whose size isn't
# its case target's (only where bs2_grow's one amount couldn't say it).
bs2_targets() {
    local i
    for ((i = 0; i < n; i++)); do
        [[ $(size_of "${dst[i]}") == "${BS2_TARGETS[i]}" ]] && continue
        rm -f "${dst[i]}"
        qemu-img create -q -f qcow2 "${dst[i]}" "${BS2_TARGETS[i]}" || { bad "bs2: target $i, ${BS2_TARGETS[i]} bytes, not made"; return 1; }
    done
}

# The snapshot load restores, ID:PATH (the backup's pick); HoltTest1's
# latest:/mnt/src for a case of one backup.  1 (no pick of a case of more).
bs2_snapshot() {
    if [[ -s $R/bs2-snapshot ]]; then cat "$R/bs2-snapshot"
    elif ((BS2_SNAPS == 1)); then echo "latest:/mnt/src"
    else return 1; fi
}

# phase_rebuild, after its repo: the case's options on every load (map, the
# caller's), and its snapshot (repo's --snapshot).  1 (a FAIL said): not run.
bs2_load_args() {
    local snap i
    snap=$(bs2_snapshot) || { bad "bs2: no pick of the snapshot load restores, backup $((BS2_RESTORE + 1)) of $BS2_SNAPS (bs2-snapshot: the backup phase's)"; return 1; }
    for ((i = 0; i < ${#repo[@]}; i++)); do
        [[ ${repo[i]} == --snapshot ]] && repo[i + 1]=$snap
    done
    map+=("${BS2_FLAGS[@]}")
    say "note: load takes the drifted layout, the case's options (${BS2_FLAGS[*]:-none}) and the snapshot $snap"
}

# ---- tier 2 and the verify -------------------------------------------------

# bs2_first_boot FAILS0, at the rebuild's end: tier 2's first boot of the
# restored disks, on a fresh NVRAM kept in R/vars.fd, through throwaway
# overlays; the verify's own boot then boots on what it left (fw takes
# BS2_VFW there).  Not after a rebuild that FAILed (FAILS0: the count before it).
bs2_first_boot() {
    ((BS2_TIER == 2)) || return 0
    [[ $BACKUP_STATE != failed ]] && ((fails == $1)) || { say "note: tier 2's first boot not run: the backup or the rebuild failed"; return 0; }
    local i ov=() more=() wrc fw1=("${fw[@]}" "${BS2_VFW[@]}")
    rm -f "$R/vars.fd"
    for ((i = 0; i < n; i++)); do
        rm -f "$R/dst-$i.t2.qcow2"
        qemu-img create -q -f qcow2 -b "${dst[i]}" -F qcow2 "$R/dst-$i.t2.qcow2" || { bad "tier 2: no overlay on ${dst[i]} for the first boot"; return 0; }
        ov+=("$R/dst-$i.t2.qcow2"); ((i == 0)) || more+=(--disk "$R/dst-$i.t2.qcow2")
    done
    CONSOLE_KEY=$gpass vm_up "${ov[0]}" "$R/logs/restored-serial-t2first.log" "${fw1[@]}" "${s_guest[@]}" "${more[@]}"
    vm_wait "$gkey" "$R/logs/restored-serial-t2first.log"; wrc=$?
    if ((wrc == 0)); then
        ok "tier 2: the restored disk's first boot, on a fresh NVRAM kept for the next (vars.fd), each disk behind a PCIe root port of its own"
    else
        bad "tier 2: the restored disk's first boot ($(wait_why $wrc); logs/restored-serial-t2first.log)"
    fi
    vm_down "$gkey"
    rm -f "${ov[@]}"
    [[ -s $R/vars.fd ]] || bad "tier 2: the first boot left no NVRAM (vars.fd)"
}

# phase_verify, before its judge: judge.py's flags (grow, the caller's) are
# the case's (--expect and what its options call for), against dumps/src.json,
# the drifted layout here.
bs2_judge_args() {
    grow=("${BS2_JUDGE[@]}")
}
