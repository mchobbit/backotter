# BackShot2's tiers 1 and 2 inside ht1.sh (docs/design/backshot2.md, "Tiers"):
# sourced by ht1.sh when HT_VARIANT=bs2, it defines the hooks ht1.sh calls.
# A case runs HoltTest1's four phases with these changes:
#
#   source   as ever, then the case's edits are applied to the fresh dump
#            (bs2-host apply): the drifted layout is what load is given
#   backup   the content drift planted into the source's overlay first
#            (read-write, on the host), and for a --snapshot case N backups
#            with seeded changes between; fsmeta records the one restored
#   rebuild  targets of the case's sizes, its load options, and on tier 2
#            one NVRAM (vm-run --uefi-vars) for the rescuer and the restored
#            boot, with no --no-nvram unless the case has it, and each
#            target behind the same PCIe root port in both (bs2_setup)
#   verify   judge.py --expect against the drifted layout, with the flags
#            the case's options call for (bs2-host apply works them out);
#            a --reformat in them becomes HT_REFORMAT (BS2_REFORMAT), so
#            load, both judges and ht1.sh's checks take it as HoltTest1's
#
# Env (bs2-host tier1 sets them): BS2_CASE (the case file), BS2_NAME (its
# name: ht1's GV), BS2_TIER (1 or 2), BS2_HOST (bs2-host's path).
#
# What a case reuses (README "What a case reuses"; bs2lib/reuse.py has the
# rules), each on unless set to 0, falling back to the case's own when it
# can't, with a note: line saying why:
#
#   BS2_REUSE_SOURCE   the source phase takes the source's preparation
#                      (bs2-host source: these phases, run once with
#                      BS2_PREPARE=1): an overlay on its shut-down overlays,
#                      its dump, boot state, lvmid, health and serial log
#   BS2_REUSE_BACKUP   a case whose backup is that tree (no content drift,
#                      one snapshot: bs2-host apply's BS2_SHARE_BACKUP) takes
#                      the preparation's backup, where it is on /bkoscratch:
#                      bound read-only into its share in the RAM disk
#                      (BS2_REPO_BIND, below), else copied there
#   BS2_REPO_BIND      (with BS2_REUSE_BACKUP) the preparation's repository
#                      as a read-only bind mount at share/repo, not a copy;
#                      0, or a case on /bkoscratch (HT_RAM=0), or a bind that
#                      fails: copied as before, with a note: line; but a case
#                      whose reservation left the repository out copies only
#                      what provably fits, else refuses (HARNESS: bs2_repo_copy)
#   BS2_RESCUER_STATE  the rescuer resumes from a state saved once per
#                      rescuer, firmware, QEMU and host (ROOT/rescuer-state/),
#                      the case's targets and decoy hot-plugged after, as
#                      vdb.. as a cold boot names them; its clock set and RNG
#                      reseeded; the tools ht1.sh's setup would install
#                      (f2fs-tools, jfsutils) installed in it once, at the
#                      save.  Not for the leftovers set (the rescuer must
#                      meet its disk at boot)
#   BS2_FAST_DOWN      once load closed and nothing holds the targets, the
#                      guest syncs and QEMU is told to quit (it flushes and
#                      closes its images), not a guest poweroff waited for;
#                      the restored boot (-snapshot) is quit the same way
#
# BS2_PREPARE=1 (bs2-host source): no case; the source and backup phases as a
# case with no edits, no content and one snapshot runs them.

if [[ -n ${BS2_PREPARE:-} ]]; then
    [[ -n ${BS2_NAME:-} && -n ${BS2_HOST:-} ]] || { echo "ht1: BS2_PREPARE needs BS2_NAME and BS2_HOST" >&2; exit 2; }
    BS2_CASE=""
else
    [[ -n ${BS2_CASE:-} && -n ${BS2_NAME:-} && -n ${BS2_HOST:-} ]] || { echo "ht1: HT_VARIANT=bs2 needs BS2_CASE, BS2_NAME and BS2_HOST" >&2; exit 2; }
fi
BS2_TIER=${BS2_TIER:-1}
# (Every number here is checked before (( )) or $(( )) sees it: bash abandons
# ht1.sh's whole phase loop, not just the hook, on a malformed expression.)
[[ $BS2_TIER == [12] ]] || { echo "ht1: BS2_TIER is 1 or 2, not '$BS2_TIER'" >&2; exit 2; }
GV=$BS2_NAME
# fsmeta.py walks by path, and the content drift's deep tree is past PATH_MAX:
# it leaves that tree to bs2-host deep, which walks by directory fds.  bs2-host
# apply sets BS2_FSMETA to the --skip of each deep tree where the source really
# has it (content.fsmeta_skips: srv/bs2/deep0, vanilla3's var/srv/bs2/deep0);
# with no content (and the preparation) nothing is skipped.
BS2_FSMETA=()
BS2_SNAPS=1 BS2_RESTORE=0 BS2_CONTENT=0 BS2_FLAGS=() BS2_JUDGE=(--expect) BS2_FSJUDGE=() BS2_TARGETS=() BS2_VFW=()
BS2_REFORMAT=()
BS2_SHARE_BACKUP=0
# The preparation this case's source phase took (bs2_source_reuse), its backup's
# snapshot path when that serves too, and why not.
BS2_PREP_DIR="" BS2_PREP_NAME="" BS2_PREP_SNAP="" BS2_PREP_WHY="" BS2_PREP_BACKUP_WHY=""
BS2_QMP_PY=$(dirname "$BS2_HOST")/bs2-qmp.py
# The share's 9p export (ht1.sh's cold boot and bs2_rs_extra's resume alike): a
# bound repository (bs2_repo_bind) is another filesystem in it, so QEMU remaps
# its inode numbers (multidevs=remap) and the guest never meets two files of
# one qid; with no bind it changes nothing the guest reads.
BS2_VIRTFS_MORE=,multidevs=remap

# Tier 2's machine: one NVRAM, and each disk where the rescuer had it.  OVMF
# makes a boot option of its own for every disk it sees (EDK II's
# EfiBootManagerRefreshAllBootOption): the disk's device path and "UEFI Misc
# Device", " N" after it for the Nth (in the order it finds them), deleted
# when no disk matches both, and a new one goes at the end of BootOrder, after
# "EFI Internal Shell", which never returns.  A source that boots from its
# ESP's removable path (load writes no entry: --no-nvram's rule) boots, as a
# real machine's disk does, through the option the rescuer's boot made for
# it, only if the disk has the same path and rank in both boots: so each
# target sits behind a PCIe root port of its own from pcie.0's slot
# BS2_SLOT0 on (vm-run --disk-ports), the decoy behind the next, in the
# rescuer's boot and (the targets alone) the restored boot; the rescuer's own
# disk on pcie.0 after the ports, which the firmware finds after the targets
# (it walks each port's bus at the port) and Linux before them (pcie.0's
# devices first): still vda, the targets vdb.. as ever.  A resumed rescuer's
# ports are the same slots, and its saved state's NVRAM was made with a blank
# stand-in behind each (bs2_rs_build).
BS2_SLOT0=3
bs2_slots() {  # COUNT: COUNT pcie.0 slots from BS2_SLOT0 on, comma-separated
    local i a=()
    for ((i = 0; i < $1; i++)); do a+=($((BS2_SLOT0 + i))); done
    local IFS=,; echo "${a[*]}"
}
# After ht1.sh has its firmware options (fw, rfw): tier 2's machine.
bs2_setup() {
    if ((BS2_TIER == 2)); then
        ((uefi)) || { echo "ht1: tier 2 is for UEFI sources" >&2; exit 2; }
        # The rescuer's disk (-), the targets and the decoy; the restored boot's targets.
        rfw=(--uefi --no-secure-boot --uefi-vars "$R/vars.fd" --disk-ports "-,$(bs2_slots $((${#imgs[@]} + 1)))")
        BS2_VFW=(--uefi-vars "$R/vars.fd" --disk-ports "$(bs2_slots ${#imgs[@]})")
        [[ " ${fw[*]} " == *" --no-secure-boot "* ]] || fw+=(--no-secure-boot)
    fi
}

# Start of phase_source: the source's preparation stands in for its boot,
# when it can (bs2-host prepared says).  Exit 1: boot it as ever.
bs2_source_reuse() {
    [[ -z ${BS2_PREPARE:-} ]] || return 1
    [[ ${BS2_REUSE_SOURCE:-1} == 1 ]] || { say "note: source: a boot of its own (BS2_REUSE_SOURCE=${BS2_REUSE_SOURCE})"; return 1; }
    [[ -z ${HT_SOURCE_PREP:-} ]] || { say "note: source: a boot of its own (HT_SOURCE_PREP)"; return 1; }
    local out rc=0 l i f
    out=$(python3 "$BS2_HOST" prepared "$G" --holt "$S/bko-holt" --tier "$BS2_TIER" --rustic-sha "${HT_RUSTIC_SHA:-}" 2>&1) || rc=$?
    # (Only its own assignments, shell-quoted: never a traceback's text.)
    while IFS= read -r l; do [[ $l =~ ^BS2_PREP_[A-Z_]+= ]] && eval "$l"; done <<<"$out"
    if ((rc)) || [[ -z $BS2_PREP_DIR ]]; then
        say "note: source: a boot of its own, not the prepared one (${BS2_PREP_WHY:-$(tail -n 1 <<<"$out")})"
        BS2_PREP_DIR="" BS2_PREP_SNAP=""; return 1
    fi
    for ((i = 0; i < n; i++)); do
        rm -f "${src[i]}"
        qemu-img create -q -f qcow2 -b "$BS2_PREP_DIR/src-$i.qcow2" -F qcow2 "${src[i]}" ||
            { say "note: source: a boot of its own (no overlay on $BS2_PREP_DIR/src-$i.qcow2)"; BS2_PREP_DIR="" BS2_PREP_SNAP=""; return 1; }
    done
    cp "$BS2_PREP_DIR/dumps/src.json" "$R/dumps/src.json" ||
        { say "note: source: a boot of its own (no dump in $BS2_PREP_DIR)"; BS2_PREP_DIR="" BS2_PREP_SNAP=""; return 1; }
    # The LUKS2 headers its dump kept (deepin's; ht1.sh's phase_source copies a booted
    # source's), kept with the preparation: beside the layout, where load looks for them.
    rm -f "$S"/luks2-header-*.img
    if compgen -G "$BS2_PREP_DIR/luks-headers/luks2-header-*.img" >/dev/null; then
        cp "$BS2_PREP_DIR"/luks-headers/luks2-header-*.img "$S/" ||
            { say "note: source: a boot of its own (its kept LUKS2 headers not copied from $BS2_PREP_DIR)"; BS2_PREP_DIR="" BS2_PREP_SNAP=""; return 1; }
        ok "the source's kept LUKS2 headers copied beside the layout, from its preparation: $(cd "$S" && echo luks2-header-*.img)"
    fi
    # Its records, as its own boot would have left them (ostree's too, when it has them).
    rm -f "$R/logs/source-ostree"*.txt "$R/logs/source-rollback-bootstate.txt"
    for f in "$BS2_PREP_DIR"/logs/source-*; do [[ ! -f $f ]] || cp "$f" "$R/logs/"; done
    echo "prepared $BS2_PREP_DIR prep.json $(sha256sum <"$BS2_PREP_DIR/prep.json" | cut -c1-64)" >>"$R/logs/manifest.txt"
    ok "the prepared source $BS2_PREP_NAME: its boot, dump, boot state, lvmid and health, made once for its cases ($BS2_PREP_DIR)"
}

# End of phase_source: the drifted layout, and what the case asks for.
bs2_after_source() {
    if [[ -n ${BS2_PREPARE:-} ]]; then
        ok "prepared: the source's boot state, dump and health for its cases (no case of its own)"
        return
    fi
    if python3 "$BS2_HOST" apply "$BS2_CASE" "$R/dumps/src.json" "$R/dumps/drifted.json" --tier "$BS2_TIER" --uefi "$uefi" \
        > "$R/bs2-info.sh" 2> "$R/logs/bs2-apply.err"; then
        # shellcheck disable=SC1091
        . "$R/bs2-info.sh"
        [[ $BS2_SNAPS =~ ^[1-9][0-9]*$ && $BS2_RESTORE =~ ^[0-9]+$ ]] || { bad "bs2-host apply: BS2_SNAPS '$BS2_SNAPS', BS2_RESTORE '$BS2_RESTORE' (logs/bs2-info.sh)"; return; }
        bs2_reformat || return
        cp "$R/dumps/drifted.json" "$S/layout.json"
        ok "the case's ${BS2_EDITS:-0} edits applied to the fresh dump (targets ${BS2_TARGETS[*]}, options ${BS2_FLAGS[*]:-none}${BS2_REFORMAT[*]:+, --reformat ${BS2_REFORMAT[*]}})"
    else
        bad "bs2-host apply: $(tail -1 "$R/logs/bs2-apply.err")"
    fi
}

# The case's --reformat (BS2_REFORMAT, out of BS2_FLAGS) as HT_REFORMAT and
# ht1.sh's REFORMAT, as if run with HT_REFORMAT: load and both judges take
# REFORMAT, snaps_check and slack_root_check HT_REFORMAT.  An HT_REFORMAT of
# the run's own must be the case's.  Exit 1 (bad said): not taken.
bs2_reformat() {
    ((${#BS2_REFORMAT[@]})) || return 0
    local f
    [[ -z ${HT_REFORMAT:-} || $HT_REFORMAT == "${BS2_REFORMAT[*]}" ]] ||
        { bad "bs2: the case's --reformat ${BS2_REFORMAT[*]} isn't HT_REFORMAT=$HT_REFORMAT"; return 1; }
    for f in "${BS2_REFORMAT[@]}"; do
        [[ $f == /*=* && $f != *[[:space:]]* ]] || { bad "bs2: the case's --reformat: MOUNT=TYPE, not '$f' (logs/bs2-info.sh)"; return 1; }
    done
    HT_REFORMAT="${BS2_REFORMAT[*]}" REFORMAT=()
    for f in "${BS2_REFORMAT[@]}"; do REFORMAT+=(--reformat "$f"); done
}

bs2_mount() {  # rw|ro
    local ro=(); [[ $1 == ro ]] && ro=(--ro)
    local key=(); [[ -n $gpass ]] && key=(--key "$gpass")
    # (A transactional source with an update pending: / is its booted slot, as the
    # live system's and ht1.sh's phase_backup: what's planted, backed up and recorded.)
    local -x VM_MOUNT_BTRFS_ROOT; VM_MOUNT_BTRFS_ROOT=$(tu_mount_root)
    (trap '' TERM INT HUP; exec "$T/vm-mount" "${ro[@]}" "${extra_src[@]}" "${key[@]}" "${src[0]}" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1 || return 1
    HT_MOUNTED=$SRC_MP
}
bs2_umount() { (trap '' TERM INT HUP; exec "$T/vm-umount" "$SRC_MP") >> "$R/logs/backup-mount.log" 2>&1; HT_MOUNTED=; }

phase_backup_bs2() {
    say "== backup ($BS2_NAME: $BS2_SNAPS snapshot(s), content $BS2_CONTENT)"
    local rc=0
    bs2_backup_reuse || rc=$?
    # (2: the copy fallback refused, a HARNESS FAIL: no backup of its own either.)
    case $rc in 0) ;; 2) return 1 ;; *) bs2_backup_own || return ;; esac
    cp "$RUSTIC" "$S/rustic-bko"; cp "$BIN"/*.deb "$S/"
    [[ ! -f $BIN/bcachefs ]] || cp "$BIN/bcachefs" "$S/"
    [[ -n $gpass ]] && printf '%s' "$(cat "$gpass")" > "$S/passphrase"
    bs2_share_readable
}

# The preparation's backup, for a case that would back up that very tree:
# its source is the prepared one (bs2_source_reuse took it), it plants no
# content and takes one snapshot (BS2_SHARE_BACKUP), and its rustic-bko made
# that backup.  Its repository where it is, bound read-only at share/repo
# (bs2_repo_bind: none of it in the RAM disk), else a copy there, as before
# (with a note: line saying why; bs2_repo_copy, which refuses a copy that
# can't be shown to fit a reservation that left the repository out: exit 2);
# its password, fsmeta record and snapshot list copied.  The rescuer mounts
# the share read-only either way; load restores latest:PATH of the
# preparation's mount point (bs2-snap-path).
bs2_backup_reuse() {
    rm -f "$R/bs2-snap-path" "$R/bs2-repo-from"
    [[ -z ${BS2_PREPARE:-} && ${BS2_REUSE_BACKUP:-1} == 1 && $BS2_SHARE_BACKUP == 1 ]] || return 1
    [[ -n $BS2_PREP_DIR ]] || { say "note: backup: one of its own (its source isn't the prepared one)"; return 1; }
    [[ -n $BS2_PREP_SNAP ]] || { say "note: backup: one of its own (${BS2_PREP_BACKUP_WHY:-the preparation's backup doesn't serve})"; return 1; }
    bs2_repo_clear || { say "note: backup: one of its own (share/repo is a mount it can't release: logs/bs2-repo.log)"; return 1; }
    local from=$BS2_PREP_DIR/backup/repo how meta=src-meta.json.zst
    # (A preparation from before 2026-11-30 holds its record plain: ht_meta reads either.)
    [[ -f $BS2_PREP_DIR/$meta || ! -f $BS2_PREP_DIR/src-meta.json ]] || meta=src-meta.json
    rm -f "$R/src-meta.json" "$R/src-meta.json.zst"
    if ! { cp "$BS2_PREP_DIR/backup/repo-password" "$S/repo-password" &&
           cp "$BS2_PREP_DIR/$meta" "$R/$meta" && cp "$BS2_PREP_DIR/bs2-snapshots.json" "$R/bs2-snapshots.json"; }; then
        rm -f "$R/src-meta.json" "$R/src-meta.json.zst"
        say "note: backup: one of its own (copying the preparation's records failed)"; return 1
    fi
    if bs2_repo_bind "$from"; then
        how="bound read-only where it is, $(du -sh "$from" 2>/dev/null | cut -f1), none of it in the RAM disk: $from"
    else
        local rc=0
        bs2_repo_copy "$from" "not bound" || rc=$?
        if ((rc == 2)); then
            rm -f "$R/src-meta.json" "$R/src-meta.json.zst" "$R/bs2-snapshots.json" "$S/repo-password"; return 2
        elif ((rc != 0)); then
            rm -f "$R/src-meta.json" "$R/src-meta.json.zst"
            say "note: backup: one of its own (copying the preparation's failed)"; return 1
        fi
        how="copied, $(du -sh "$S/repo" | cut -f1)"
    fi
    [[ ! -f $BS2_PREP_DIR/logs/backup.log ]] || cp "$BS2_PREP_DIR/logs/backup.log" "$R/logs/backup.log"
    echo "$BS2_PREP_SNAP" > "$R/bs2-snap-path"
    ok "the prepared backup, this case's tree as it stands ($how; load restores latest:$BS2_PREP_SNAP)"
}

# ---- the preparation's repository, bound read-only into the share ----
# share/repo is a read-only bind mount of preps/NAME/backup/repo on /bkoscratch
# (in the RAM disk only: HT_MODE ram; a case on /bkoscratch copies it as
# before).  The 9p export takes it as it takes the rest of the share (QEMU
# crosses the mount; BS2_VIRTFS_MORE remaps its inode numbers), so the rescuer
# sees the same files at /mnt/share/repo, read-only three times over (the
# bind, the export's readonly=on, the guest's ro mount): rustic-bko's restore
# has never been able to write there, the copy's PASSes say it needs not.
# What keeps it safe:
#   - the preparation is in use while bound: bs2-host prep_refs() counts a
#     mount of a path in it (mountinfo), so prune_preps() keeps it and the
#     space preflight counts it (prep_referenced), as it does the overlays;
#   - the bind is undone by ht_release (ht_end's, on PASS, FAIL and every
#     signal), lazily when the rescuer still holds a file; ht_free unmounts
#     whatever is left under R in the RAM disk (a dead run's, by the sweep)
#     before anything in R is deleted, and every rm of R or the share is
#     --one-file-system; share/repo itself is removed only by bs2_repo_clear,
#     which releases first and refuses while anything is mounted there;
#   - a read-only bind: an rm that reached it anyway could unlink nothing;
#   - the share's chmod skips it (bs2_share_readable): never a write there.
# R/bs2-repo-from names the bound repository, so a run from rebuild on (its
# state from K, which keeps share/repo empty) binds it again (bs2_repo_again).
BS2_REPO_MNT="" BS2_REPO_WHY="" BS2_REPO_FIT=""
bs2_repo_log() { echo "$(date -u +%FT%TZ) $*" >> "$R/logs/bs2-repo.log"; }

# FROM bound read-only at share/repo; exit 1, BS2_REPO_WHY saying why and
# nothing left mounted, when it can't be (the caller copies instead).
bs2_repo_bind() {  # FROM
    local d=$S/repo from out
    BS2_REPO_WHY=""
    [[ ${BS2_REPO_BIND:-1} == 1 ]] || { BS2_REPO_WHY="BS2_REPO_BIND=${BS2_REPO_BIND}"; return 1; }
    [[ ${HT_MODE:-} == ram ]] || { BS2_REPO_WHY="the case works on /bkoscratch (HT_RAM=0): only the RAM disk's share binds it"; return 1; }
    from=$(realpath "$1" 2>/dev/null) && [[ -d $from && -f $from/config ]] || { BS2_REPO_WHY="no repository at $1"; return 1; }
    [[ $from == */preps/p-*/backup/repo ]] || { BS2_REPO_WHY="$from isn't a preparation's repository"; return 1; }
    bs2_repo_clear || { BS2_REPO_WHY="share/repo is a mount it can't release"; return 1; }
    mkdir "$d" || { BS2_REPO_WHY="can't make $d"; return 1; }
    BS2_REPO_MNT=$d   # (before the mount: bs2_repo_release undoes a half-made one)
    if ! out=$(mount --bind -o ro,nosuid,nodev,noexec "$from" "$d" 2>&1); then
        bs2_repo_log "mount --bind -o ro $from $d: $out"
        bs2_repo_release; BS2_REPO_WHY="mount --bind: ${out:-it failed}"; return 1
    fi
    # Read-only, and the preparation's own files (its config, the same inode).
    if ! { findmnt -n -o OPTIONS -M "$d" 2>/dev/null | tr , '\n' | grep -qx ro && [[ $d/config -ef $from/config ]]; }; then
        bs2_repo_log "bound $from at $d, but $(findmnt -n -o OPTIONS -M "$d" 2>&1 | head -n 1): not read-only, or not its files"
        bs2_repo_release; BS2_REPO_WHY="the bind at $d wasn't read-only, or wasn't $from's files"; return 1
    fi
    bs2_repo_log "bound $from read-only at $d"
    echo "$from" > "$R/bs2-repo-from"
    echo "repo-bind $from config $(sha256sum <"$from/config" | cut -c1-64)" >> "$R/logs/manifest.txt"
}

# The bind undone (umount; after 3 tries a lazy one: the rescuer may still
# hold a file, and nothing is written there) and its mount point removed.
# Exit 1 when it is still mounted.
bs2_repo_release() {
    local d=$BS2_REPO_MNT i
    [[ -n $d ]] || return 0
    for i in 1 2 3 4; do
        mountpoint -q "$d" 2>/dev/null || break
        if ((i < 4)); then umount "$d" 2>/dev/null || sleep 1; else umount -l "$d" 2>/dev/null; fi
    done
    if mountpoint -q "$d" 2>/dev/null; then
        bs2_repo_log "$d is still mounted: left as it is (read-only); ht_free unmounts what is left under R"
        echo "ht1-bs2: $d is still mounted (the preparation's repository, read-only)" >&2
        return 1
    fi
    bs2_repo_log "released $d"
    BS2_REPO_MNT=""
    rmdir "$d" 2>/dev/null
    return 0
}

# share/repo gone, never through a mount: a bound repository released first,
# and refused (exit 1) while anything is still mounted there.
bs2_repo_clear() {
    bs2_repo_release || return 1
    [[ -e $S/repo || -L $S/repo ]] || return 0
    if mountpoint -q "$S/repo" 2>/dev/null; then
        bs2_repo_log "$S/repo is a mount this run didn't make: not removed"
        return 1
    fi
    rm -rf --one-file-system "$S/repo"
}

# Start of phase_rebuild: the bound repository again, for a run from rebuild
# on (its state from K: share/repo empty), or one whose bind went; a copy
# when it can't be bound.  Nothing to do when it's bound now, or the case's
# repository is its own or a copy.
bs2_repo_again() {
    [[ -s $R/bs2-repo-from && -z $BS2_REPO_MNT && ! -f $S/repo/config ]] || return 0
    local from; from=$(<"$R/bs2-repo-from")
    if bs2_repo_bind "$from"; then
        ok "the prepared backup bound again, read-only ($from)"
        return 0
    fi
    local rc=0
    bs2_repo_copy "$from" "not bound again" || rc=$?
    ((rc != 2)) || return 1
    ((rc == 0)) || { bad "the preparation's repository: neither bound nor copied ($from)"; return 1; }
    rm -f "$R/bs2-repo-from"
}

# ---- the copy fallback ----
# FROM copied into share/repo (a bind that failed, or none: BS2_REPO_WHY), with
# a note: line ("copied into the share, WHAT (BS2_REPO_WHY)").  A case whose
# reservation left the repository out (BS2_REPO_ROOM=0: bs2-host case_disk
# reserved d_shared, or d less the repository) copies it into the RAM disk only
# when bs2_repo_fits shows the copy fits; else it refuses before copying: exit 2,
# a harness FAIL line ("backup refused": tier1.py's HARNESS, never bko-holt's
# FAIL) naming the bind's failure, the sizes and the remedy, nothing copied.
# A case that reserved the full room (BS2_REPO_ROOM 1 or unset), or works on
# /bkoscratch (HT_MODE disk: none of it in the RAM disk), copies as before.
# Exit 1: the copy failed (ENOSPC, say), and nothing of it is left.
bs2_repo_copy() {  # FROM WHAT
    local from=$1 what=$2
    if [[ ${BS2_REPO_ROOM:-} == 0 && ${HT_MODE:-} == ram ]]; then
        if ! bs2_repo_fits "$from"; then
            bs2_repo_log "copy of $from refused: $BS2_REPO_FIT"
            harness "backup refused: the preparation's repository wasn't bound ($BS2_REPO_WHY: logs/bs2-repo.log), and a copy" \
                "into the RAM disk can't be shown to fit this case's reservation, which left the repository out (bs2-host" \
                "case_disk: d_shared, or d less the repository): $BS2_REPO_FIT; nothing copied.  Remedy: make the bind work" \
                "(root, mount --bind -o ro), or run the case with BS2_REPO_BIND=0, which reserves its source's full room"
            return 2
        fi
        say "note: backup: the preparation's repository copied into the share, $what ($BS2_REPO_WHY); this case's reservation left the repository out (bs2-host case_disk), and the copy fits it: $BS2_REPO_FIT"
    else
        say "note: backup: the preparation's repository copied into the share, $what ($BS2_REPO_WHY)"
    fi
    bs2_repo_clear || return 1
    cp -a --reflink=auto "$from" "$S/repo" && return 0
    bs2_repo_clear
    return 1
}

# Whether FROM's copy fits this case's reservation (RESERVED GiB) in the RAM
# disk: the reservation, less what R holds now (ht_measure), leaves room for
# the copy (FROM's files as the RAM disk would take them, each to whole 4 KiB
# pages, a page each directory) and the rest of the case's measured peak
# without its repository (BS2_REPO_PEAK_KIB, from bs2-host: room.py
# shared_peak(), less what R holds now).  BS2_REPO_FIT says the sizes either
# way; anything unknown (no peak, no reservation, a size unread): it doesn't.
bs2_repo_fits() {  # FROM
    local from=$1 peak=${BS2_REPO_PEAK_KIB:-} res held repo rest room need
    BS2_REPO_FIT=""
    [[ $peak =~ ^[0-9]+$ ]] || { BS2_REPO_FIT="its measured peak without the repository is unknown (no BS2_REPO_PEAK_KIB)"; return 1; }
    res=$(awk -v r="${RESERVED:-0}" 'BEGIN { if (r + 0 > 0) printf "%d", r * 1048576 }')
    [[ $res =~ ^[0-9]+$ ]] || { BS2_REPO_FIT="its reservation is unknown (RESERVED=${RESERVED:-})"; return 1; }
    read -r held _ < <(ht_measure)
    [[ $held =~ ^[0-9]+$ ]] || { BS2_REPO_FIT="what the RAM disk holds of it couldn't be measured"; return 1; }
    repo=$(python3 -c '
import os, sys
k = 0
for d, dirs, files in os.walk(sys.argv[1], onerror=lambda e: sys.exit(1)):
    k += 4
    for f in files:
        k += -(-os.lstat(os.path.join(d, f)).st_size // 4096) * 4
print(k)' "$from" 2>/dev/null)
    [[ $repo =~ ^[0-9]+$ ]] && ((repo > 0)) || { BS2_REPO_FIT="the repository's size at $from couldn't be read"; return 1; }
    rest=$((peak > held ? peak - held : 0))
    room=$((res - held))
    need=$((repo + rest))
    BS2_REPO_FIT="$(bs2_gib "$res") GiB reserved, $(bs2_gib "$held") GiB held, $(bs2_gib "$room") GiB left; the copy $(bs2_gib "$repo") GiB and $(bs2_gib "$rest") GiB more to its measured peak ($(bs2_gib "$peak") GiB without the repository) need $(bs2_gib "$need") GiB"
    ((room >= need))
}
bs2_gib() { awk -v k="$1" 'BEGIN { printf "%.2f", k / 1048576 }'; }   # KiB -> GiB, 2 places

# The share readable by all (ht1.sh's chmod -R a+rX), but never into the bound
# repository: read-only (each chmod there an EROFS) and the preparation's.
bs2_share_readable() {
    if [[ -n $BS2_REPO_MNT ]]; then
        find "$S" -xdev \( -path "$S/repo" -prune \) -o -exec chmod a+rX {} +
    else
        chmod -R a+rX "$S"
    fi
}

# The case's own: content planted, N snapshots with changes between.  Exit 1: failed.
bs2_backup_own() {
    bs2_repo_clear || { bad "share/repo is a mount it can't release (logs/bs2-repo.log)"; return 1; }
    head -c 24 /dev/urandom | base64 > "$S/repo-password"
    mkdir -p "$SRC_MP"
    local rustic=("$RUSTIC" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache) r
    "${rustic[@]}" init > "$R/logs/backup.log" 2>&1 || { bad "rustic-bko init (logs/backup.log)"; return 1; }
    for ((r = 0; r < BS2_SNAPS; r++)); do
        if [[ $BS2_CONTENT == 1 ]] || ((r > 0)); then
            bs2_mount rw || { bad "mount the source read-write, to plant (logs/backup-mount.log)"; return 1; }
            if ((r == 0)); then
                if python3 "$BS2_HOST" plant "$BS2_CASE" "$SRC_MP" --layout "$R/dumps/drifted.json" > "$R/logs/bs2-plant.log" 2>&1; then
                    ok "content planted: $(tail -1 "$R/logs/bs2-plant.log")"
                else
                    bad "content planting (logs/bs2-plant.log): $(tail -1 "$R/logs/bs2-plant.log")"; bs2_umount; return 1
                fi
            else
                python3 "$BS2_HOST" change "$BS2_CASE" "$SRC_MP" "$r" >> "$R/logs/bs2-plant.log" 2>&1 || { bad "content change $r"; bs2_umount; return 1; }
            fi
            bs2_umount
        fi
        bs2_mount ro || { bad "mount the source read-only"; return 1; }
        if "${rustic[@]}" backup --set-atime yes "$SRC_MP" >> "$R/logs/backup.log" 2>&1; then
            ok "rustic-bko backup $((r + 1)) of $BS2_SNAPS ($(du -sh "$S/repo" | cut -f1))"
        else
            bad "rustic-bko backup $((r + 1)) (logs/backup.log)"; bs2_umount; return 1
        fi
        if ((r == BS2_RESTORE)); then
            python3 "$T/compare/fsmeta.py" record "$SRC_MP" "$(ht_meta_new src)" "${BS2_FSMETA[@]}" > "$R/logs/fsmeta-src.log" 2>&1 || bad "fsmeta record of the source"
            if [[ $BS2_CONTENT == 1 ]]; then
                python3 "$BS2_HOST" deep record "$SRC_MP" "$R/src-deep.json" > "$R/logs/bs2-deep-src.log" 2>&1 || bad "the deep tree's record of the source (logs/bs2-deep-src.log)"
            fi
        fi
        bs2_umount
    done
    "${rustic[@]}" snapshots --json > "$R/bs2-snapshots.json" 2>> "$R/logs/backup.log"
    return 0
}

# The snapshot load restores: the case's (by its index, oldest first), else ht1's;
# ID:PATH, as ht1's latest:PATH, so the tree lands at the target's root.
bs2_snapshot() {
    if ((BS2_SNAPS > 1)); then
        python3 - "$R/bs2-snapshots.json" "$BS2_RESTORE" "$SRC_MP" <<'PY'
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
print(sorted(set(out))[int(sys.argv[2])][1] + ":" + sys.argv[3])
PY
    else
        # (The preparation's backup: its mount point's path, bs2_backup_reuse.)
        local p=$SRC_MP; [[ ! -s $R/bs2-snap-path ]] || p=$(<"$R/bs2-snap-path")
        echo "latest:$p"
    fi
}

# In phase_verify, with the restored disk mounted: the deep tree compared.
# Whether the case has one is its content's plan (an "only" may keep none),
# not the source's record being empty; a tree planned but not recorded is a
# check of its own, so the shrinker can't trade one failure for the other.
bs2_after_dst_record() {
    [[ $BS2_CONTENT == 1 && -f $R/src-deep.json ]] || return 0
    local rc=0
    python3 "$BS2_HOST" deep compare "$DST_MP" "$R/src-deep.json" --case "$BS2_CASE" > "$R/logs/bs2-deep.txt" 2>&1 || rc=$?
    case $rc in
        0) ok "the deep tree (past PATH_MAX) agrees: $(tail -1 "$R/logs/bs2-deep.txt")" ;;
        3) say "note: no deep tree compare: $(tail -1 "$R/logs/bs2-deep.txt")" ;;
        4) bad "the source's deep tree is missing: $(tail -1 "$R/logs/bs2-deep.txt"); $(head -2 "$R/logs/bs2-deep.txt" | tr '\n' ' ')" ;;
        *) bad "the deep tree differs: $(head -3 "$R/logs/bs2-deep.txt" | tr '\n' ' ')" ;;
    esac
}

bs2_target_size() {  # I: target disk I's bytes
    echo "${BS2_TARGETS[$1]}"
}

# ---- the leftovers set (bs2lib/leftovers.py; backshot2.md, "Leftovers") ----
# Only when bs2-host leftovers runs the step: BS2_CHAIN_OUT names where this
# step's restored disk goes, for the next step; BS2_CHAIN_IN the disk the
# step before left (none: the set's first step, a blank disk).  Nothing here
# wipes anything: what's on the disk when load starts is what the step
# before (and this step's seed) left.
BS2_SEED=() BS2_EXPECT=()
BS2_PROBE=$(dirname "$BS2_HOST")/leftovers-probe.sh

# (PATH is R/dst-I.qcow2, dst[I] as ht1.sh names it, which this sets again: an
# attempt before may have made dst[I] a zram device's link, bs2_zram_target.)
bs2_target_make() {  # I PATH: target disk I, new or the step before's
    local p=$R/dst-$1.qcow2 rc=0
    dst[$1]=$p; bs2_dst_extra
    if (($1 == 0)) && [[ -n ${BS2_CHAIN_IN:-} ]]; then
        [[ -f $BS2_CHAIN_IN ]] || { bad "leftovers: no disk $BS2_CHAIN_IN from the step before"; return 1; }
        cp --sparse=always "$BS2_CHAIN_IN" "$p" || { bad "leftovers: copy $BS2_CHAIN_IN"; return 1; }
        local have; have=$(size_of "$p")
        [[ $have == "$(bs2_target_size 0)" ]] || { bad "leftovers: the step before's disk is $have bytes, this step's target $(bs2_target_size 0)"; return 1; }
        say "note: leftovers: the target is the disk the step before left, as it left it"
        return 0
    fi
    bs2_zram_target "$1" || rc=$?
    case $rc in
        0) ;;
        1) qemu-img create -q -f qcow2 "$p" "$(bs2_target_size "$1")" ;;
        *) return 1 ;;
    esac
}
# ht1.sh's extra_dst (the restored boot's other disks) from dst[1..].
bs2_dst_extra() { local j; extra_dst=(); for ((j = 1; j < n; j++)); do extra_dst+=(--disk "${dst[j]}"); done; }

# ---- Trial C: the restore target in zram (README "The restore target in zram") ----
# BS2_DST_ZRAM=1 (default 0, off): each target a raw zram device of its own,
# hot-added for the case (bs2lib/zram.py), not dst-I.qcow2 in the RAM disk.  A
# fresh device reads as zeros and has no backing file: as blank a disk as the
# qcow2.  zstd; its mem_limit BS2_DST_ZRAM_LIMIT (a size) when set, else from
# the source's measured RAM-disk peaks (zram.py limit).  dst[I] becomes
# R/dst-I.zram, a link to /dev/zramN: vm-run and vm-mount take a block device
# raw, with discard passed on, as the hot-plug does (bs2-qmp.py).  A target that refused writes (its mem_limit
# hit) is a FAIL "zram target: ... full" after the phase, which tier1.py takes
# as HARNESS.  At the run's end (ht_release, bs2_dst_release) a run that keeps
# everything gets each device copied to R/dst-I.qcow2 first (qemu-img
# convert), as the qcow2 path would leave it; then every device is reset and
# hot-removed, PASS, FAIL or signal; one a SIGKILL'd driver left is reclaimed
# by the next add (zram.py reclaim).  Never zram0 (the swap device) or any
# device without zram.py's record.  logs/bs2-zram.txt: each device's life and
# its mm_stat after each phase.
BS2_ZRAM_PY=$(dirname "$BS2_HOST")/bs2lib/zram.py
BS2_ZDEV=()       # target I's device (zramN) while this run has it
BS2_ZRAM_FULL=0   # the full target's FAIL said
bs2_zram_log() { echo "$(date -u +%FT%TZ) $*" >> "$R/logs/bs2-zram.txt"; }
bs2_zram_stat() { bs2_zram_log "stat $2 $(python3 "$BS2_ZRAM_PY" stat "$1" 2>&1)"; }   # DEV WHEN
# Exit 0: target I is a new zram device, dst[I] its link; 1: not (a qcow2 as
# ever, with a note: saying why when BS2_DST_ZRAM=1); 2: failed (bad said).
bs2_zram_target() {  # I
    [[ ${BS2_DST_ZRAM:-0} == 1 ]] || return 1
    local size why="" dev lim lwhy out vd=vd${letters[$1 + 1]}
    size=$(bs2_target_size "$1")
    if [[ -n ${BS2_CHAIN_IN:-}${BS2_CHAIN_OUT:-} ]]; then why="the leftovers set keeps its disk from step to step"
    elif [[ ${HT_KEEP:-} == 1 || ${HT_CLEAN:-1} == 0 ]]; then why="HT_KEEP=1 or HT_CLEAN=0: the run's disks outlive it"
    elif ((EUID != 0)); then why="not root"
    elif [[ ! -w /sys/class/zram-control/hot_add ]]; then why="no /sys/class/zram-control"
    elif ! [[ $size =~ ^[1-9][0-9]*$ ]] || ((size % 4096)); then why="its size $size isn't whole 4 KiB pages, as a zram disksize is"
    fi
    [[ -z $why ]] || { say "note: zram target: $vd a qcow2 as ever, not a zram device ($why)"; return 1; }
    # (An attempt before's device for it goes first: a run from rebuild again, a resume's fallback.)
    bs2_zram_free "$1" || { say "note: zram target: $vd a qcow2 (the attempt before's device couldn't be freed: logs/bs2-zram.txt)"; return 1; }
    read -r lim lwhy < <(python3 "$BS2_ZRAM_PY" limit --source "$G" --size "$size" --peaks "${HT_RECORDS:-/bkoscratch/backshot2}/peaks.tsv" \
        --explicit "${BS2_DST_ZRAM_LIMIT:-}" 2>>"$R/logs/bs2-zram.txt")
    [[ $lim =~ ^[0-9]+$ ]] || { say "note: zram target: $vd a qcow2 (no mem_limit: logs/bs2-zram.txt)"; return 1; }
    if ! out=$(python3 "$BS2_ZRAM_PY" add --size "$size" --limit "$lim" --owner $$ --dir "$R" --algo zstd 2>&1) || ! [[ $out =~ ^zram[1-9][0-9]*$ ]]; then
        bs2_zram_log "add: $out"; say "note: zram target: $vd a qcow2 (no device: $(tail -n 1 <<<"$out"))"; return 1
    fi
    dev=$out BS2_ZDEV[$1]=$out
    rm -f "$R/dst-$1.qcow2" "$R/dst-$1.zram"
    ln -s "/dev/$dev" "$R/dst-$1.zram" || { bad "zram target: link $R/dst-$1.zram to /dev/$dev"; return 2; }
    dst[$1]=$R/dst-$1.zram; bs2_dst_extra
    bs2_zram_log "add $dev disk $1 size $size mem_limit $lim ($lwhy) owner $$"
    say "note: zram target: $vd is /dev/$dev, raw ($size bytes, zstd, mem_limit $lim: $lwhy; BS2_DST_ZRAM=1)"
}
bs2_zram_free() {  # I: target I's device, if it has one, reset and hot-removed; exit 1 when it couldn't be
    local dev=${BS2_ZDEV[$1]:-} out
    [[ -n $dev ]] || return 0
    bs2_zram_stat "$dev" free
    rm -f "$R/dst-$1.zram"
    if out=$(python3 "$BS2_ZRAM_PY" free "$dev" --owner $$ 2>&1); then
        bs2_zram_log "free $dev"; unset "BS2_ZDEV[$1]"; return 0
    fi
    bs2_zram_log "free $dev failed: $out"
    return 1
}
# After each phase (ht1.sh's loop): each device's figures, and a full one's FAIL.
bs2_phase_after() {  # P
    ((${#BS2_ZDEV[@]})) || return 0
    local j dev line
    for j in "${!BS2_ZDEV[@]}"; do
        dev=${BS2_ZDEV[j]}
        bs2_zram_stat "$dev" "after-$1"
        ((BS2_ZRAM_FULL == 0)) && line=$(python3 "$BS2_ZRAM_PY" full "$dev" 2>/dev/null) || continue
        BS2_ZRAM_FULL=1
        bad "zram target: vd${letters[j + 1]} (/dev/$dev) was full: $line: the restore target ran out of room, not bko-holt (a larger BS2_DST_ZRAM_LIMIT, or BS2_DST_ZRAM=0)"
    done
}
# At the run's end (ht1.sh's ht_release, inside ht_end): ht_end's own rule
# (its locals code and over) says what is kept: a pass of its last phase, or
# an overrun, its records only; anything else everything, so each device is
# copied to R/dst-I.qcow2 first.  Nothing of the run's may hold a device: its
# QEMU and qemu-nbd go now (ht_free, as ht_end does next).  Then each is freed.
bs2_dst_release() {
    ((${#BS2_ZDEV[@]})) || { bs2_keep_room; return 0; }
    local j dev keep=1 out
    if [[ -n ${over:-} ]] || { [[ ${code:-1} == 0 ]] && [[ " ${PHASES[*]} " == *" ${HT_DONE_PHASE:-verify} "* ]]; }; then keep=0; fi
    ht_free "$R" "$GV" "$HT_MODE" || bs2_zram_log "release: ht_free: R is still held"
    for j in "${!BS2_ZDEV[@]}"; do
        dev=${BS2_ZDEV[j]}
        if ((keep)); then
            rm -f "$R/dst-$j.qcow2.part"
            if out=$(qemu-img convert -f raw -O qcow2 -T none "/dev/$dev" "$R/dst-$j.qcow2.part" 2>&1) && mv -f "$R/dst-$j.qcow2.part" "$R/dst-$j.qcow2"; then
                bs2_zram_log "kept /dev/$dev as dst-$j.qcow2 ($(du -k "$R/dst-$j.qcow2" | cut -f1) KiB): the run keeps everything"
            else
                rm -f "$R/dst-$j.qcow2.part"
                bs2_zram_log "keep /dev/$dev as dst-$j.qcow2 FAILED: $out"
                echo "ht1-bs2: the restored disk vd${letters[j + 1]} (/dev/$dev) couldn't be kept as dst-$j.qcow2: $(tail -n 1 <<<"$out")" >&2
            fi
        fi
        bs2_zram_free "$j" || echo "ht1-bs2: /dev/$dev couldn't be freed (logs/bs2-zram.txt): zram.py reclaim frees it once this driver is gone" >&2
    done
    bs2_keep_room
}

# Last of ht_release (bs2_dst_release's, inside ht_end): a run that keeps
# everything (ht_end's rule, its locals code and over) is moved from R to K on
# /bkoscratch next.  When R's bytes would leave under BS2_KEEP_FREE_GIB (10) free
# on K's file system, its bulk goes first (HT_BULK, as a pass's: the disks'
# images, the share, the rescuer's disk), so the move takes its records and
# logs; said on stderr and in logs/kept-room.txt (ht_end's kept.txt, written
# after, still says "everything kept").  bs2a-20261216-0758's deepin25 tier 2
# case on cinqcent: its 22.7 GiB move filled /bkoscratch to 100% before its
# rsync failed and ht_end kept its records only, every other job there short
# of room meanwhile.  Nothing done when R is K (a case on /bkoscratch), or when
# either size can't be read.
bs2_keep_room() {
    [[ -n ${R:-} && -n ${K:-} && $R != "$K" && -d $R ]] || return 0
    if [[ -n ${over:-} ]] || { [[ ${code:-1} == 0 ]] && [[ " ${PHASES[*]:-} " == *" ${HT_DONE_PHASE:-verify} "* ]]; }; then return 0; fi
    local need free d=${K%/*} floor pat f gone=() why
    floor=$(( ${BS2_KEEP_FREE_GIB:-10} * 1048576 ))
    while [[ ! -d $d && $d == /?*/* ]]; do d=${d%/*}; done
    need=$(du -sxk "$R" 2>/dev/null | cut -f1)
    free=$(df -Pk "$d" 2>/dev/null | awk 'NR == 2 {print $4}')
    [[ $need =~ ^[0-9]+$ && $free =~ ^[0-9]+$ ]] || return 0
    ((free - need < floor)) || return 0
    shopt -s nullglob
    for pat in "${HT_BULK[@]}"; do
        [[ -n $pat && $pat != /* && $pat != *..* ]] || continue
        # shellcheck disable=SC2206  # a glob in R
        for f in "$R"/$pat; do
            [[ -e $f || -L $f ]] && rm -rf --one-file-system -- "$f" && gone+=("${f#"$R"/}")
        done
    done
    shopt -u nullglob
    why="room: R's $((need >> 20)) GiB would leave $(((free - need) >> 20)) GiB of $d's $((free >> 20)) GiB free, under BS2_KEEP_FREE_GIB ${BS2_KEEP_FREE_GIB:-10}"
    why+=": its bulk deleted before the move (${gone[*]:-nothing}), $(du -sxk "$R" 2>/dev/null | cut -f1) KiB left to keep"
    mkdir -p "$R/logs" && echo "$why" >>"$R/logs/kept-room.txt"
    echo "ht1-bs2: $why" >&2
}

# In the rescuer, before the refusals and load: this step's seed (a stale
# layer, then a reboot, so the rescuer meets it as a booting machine), and
# what the rescuer made of the disk at boot.
bs2_before_load() {
    [[ -n ${BS2_CHAIN_OUT:-} ]] || return 0
    if ((${#BS2_SEED[@]})); then
        if sshk "$rkey" "sh -s -- seed /dev/vdb ${BS2_SEED[*]}" < "$BS2_PROBE" > "$R/logs/bs2-seed.log" 2>&1; then
            ok "leftovers: seeded ${BS2_SEED[0]} on /dev/vdb at sector ${BS2_SEED[1]} (${BS2_SEED[2]} sectors)"
        else
            bad "leftovers: seeding ${BS2_SEED[0]} (logs/bs2-seed.log): $(tail -1 "$R/logs/bs2-seed.log")"; return 1
        fi
        vm_reboot "$rkey" || { bad "rescuer boots again after the seed (logs/rescuer-serial.log)"; return 1; }
        sshk "$rkey" 'mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share' >> "$R/logs/rescuer-setup.log" 2>&1 \
            || { bad "rescuer setup (the share, after the seed's reboot)"; return 1; }
    fi
    sshk "$rkey" "sh -s -- probe /dev/vdb" < "$BS2_PROBE" > "$R/logs/bs2-leftovers-rescuer.txt" 2>&1
    say "note: leftovers: the rescuer at boot:$(sed -n 's/^SUMMARY//p' "$R/logs/bs2-leftovers-rescuer.txt" | tail -1)"
    # --release: what the rescuer started on the target, stopped (nothing
    # written to it), as a user would after load refuses a busy target.
    if [[ ${BS2_RELEASE:-0} == 1 ]]; then
        sshk "$rkey" "sh -s -- release /dev/vdb" < "$BS2_PROBE" > "$R/logs/bs2-leftovers-release.txt" 2>&1
        say "note: leftovers: --release: $(grep '^RELEASED' "$R/logs/bs2-leftovers-release.txt" | cut -d' ' -f2- | tr '\n' ';' | sed 's/;$//; s/;/; /g')$(sed -n 's/^SUMMARY / (/p' "$R/logs/bs2-leftovers-release.txt" | tail -1))"
    fi
}

# In the rescuer, after load's close: every signature on each new partition
# (wipefs -n), and what blkid -p settles on.  A type other than the layout's,
# or blkid unable to choose, is a problem (a FAIL, given in the verify phase
# so that the restored disk's boot is still tried); any other old signature
# is a note.
bs2_after_load() {
    [[ -n ${BS2_CHAIN_OUT:-} ]] || return 0
    sshk "$rkey" "sh -s -- after /dev/vdb ${BS2_EXPECT[*]}" < "$BS2_PROBE" > "$R/logs/bs2-leftovers-after.txt" 2>&1
    grep -E '^(WRONG|AMBIVALENT) ' "$R/logs/bs2-leftovers-after.txt" > "$R/bs2-leftover-problems.txt" || true
    local stale; stale=$(sed -n 's/^STALE //p' "$R/logs/bs2-leftovers-after.txt" | tr '\n' ';' | sed 's/;$//; s/;/; /g')
    say "note: leftovers: after load's close: ${stale:-no old signature on the new partitions}$( [[ -s $R/bs2-leftover-problems.txt ]] && echo "; problems: $(tr '\n' ';' < "$R/bs2-leftover-problems.txt")")"
}

# After the rescuer is down: the restored disk, as load left it, for the next step.
bs2_chain_save() {
    [[ -n ${BS2_CHAIN_OUT:-} ]] || return 0
    cp --sparse=always "${dst[0]}" "$BS2_CHAIN_OUT.part" && mv -f "$BS2_CHAIN_OUT.part" "$BS2_CHAIN_OUT" \
        || bad "leftovers: keep the restored disk for the next step ($BS2_CHAIN_OUT)"
}

bs2_verify_begin() {
    [[ -s $R/bs2-leftover-problems.txt ]] || return 0
    local l; while IFS= read -r l; do bad "leftovers: after load: $l"; done < "$R/bs2-leftover-problems.txt"
}

# The restored system, booted: what it made of the disk.
bs2_restored_probe() {
    [[ -n ${BS2_CHAIN_OUT:-} ]] || return 0
    sshk "$1" "sh -s -- restored /dev/vda" < "$BS2_PROBE" > "$R/logs/bs2-leftovers-restored.txt" 2>&1
    say "note: leftovers: the restored system at boot:$(sed -n 's/^SUMMARY//p' "$R/logs/bs2-leftovers-restored.txt" | tail -1)"
}

# ---- the rescuer, resumed from a saved state (BS2_RESCUER_STATE) ----
# Once per host per key (bs2-host rescuer-key: the rescuer image, its vm-run
# firmware options, memory, QEMU, OVMF, host kernel and CPU, and the scripts
# that make and resume it), the first case that finds none boots the rescuer
# with no disk of a case's, quietens it (timers stopped: a resume jumps its
# clock, which would fire them mid-load) and saves its RAM and devices with
# QMP's migrate to ROOT/rescuer-state/HASH/state, its disk as an overlay
# beside it and its NVRAM (vars.fd); then every case: an overlay on that
# disk, a copy of that NVRAM, the same QEMU args (the share at the case's
# path: 9p isn't mounted when saved, so migrating it is allowed), -incoming
# the state, cont; each target then the decoy hot-plugged one at a time (a PC
# machine's ACPI slot, or q35's PCIe root ports made at the save), each
# waited for, so the kernel names them vdb.. in order as a cold boot does,
# and the names and sizes checked against a cold boot's; the clock set from
# the host's, and the RNG fed the host's bytes and reseeded (vmgenid also
# tells the kernel it is a copy).  Anything short of that: the resumed QEMU
# goes, the targets and decoy are made anew, and the rescuer boots cold.
# Each case's disk is a thin overlay (in R) on the state's disk, itself an
# overlay on RESCUER_IMG: the chain is image (SSD, shared) <- state's disk
# (SSD, one per key, read-only once ready) <- the case's (RAM).
BS2_RS_ROOT=${BS2_RS_ROOT:-${BS2_ROOT:-/bkoscratch/backshot2}/rescuer-state}   # (BS2_RS_ROOT: a trial's own, apart from the host's cases)
BS2_RS_PORTS=6     # q35: PCIe root ports for hot-plugged disks (targets and the decoy)
BS2_RS_MEM=3072    # (phase_rebuild's --memory)
BS2_QMP="" BS2_RS_WHY=""
BS2_RS_QUIET='timeout 120 systemctl is-system-running --wait >/dev/null 2>&1
t=$(systemctl list-units --type=timer --state=active --plain --no-legend 2>/dev/null | awk "{print \$1}")
if [ -n "$t" ]; then
    systemctl stop $t
    u=$(for x in $t; do systemctl show -p Unit --value "$x"; done)
    [ -z "$u" ] || systemctl stop $u 2>/dev/null
fi
udevadm settle -t 60; sync
echo "quiet: timers stopped: $(echo $t)"'
# (Run as "T=SECONDS; $BS2_RS_FRESH" with 64 of the host's random bytes on stdin.
# RNDRESEEDCRNG is _IO('R', 0x07).)
BS2_RS_FRESH='cat >/dev/urandom && perl -e '"'"'open(my $f, ">", "/dev/urandom") or die "urandom: $!\n"; ioctl($f, 0x5207, 0) or die "RNDRESEEDCRNG: $!\n"'"'"' && date -u -s "@$T" >/dev/null && echo "clock $(date -u +%FT%TZ), RNG reseeded"'

# The tools ht1.sh's rescuer setup installs from the share when the rescuer
# lacks them (COMMAND:PACKAGE, its deb $BIN/PACKAGE_*.deb), installed into the
# saved state instead: each case's setup then finds them, and its disk in RAM
# never holds the install.  (The rescuers of 2026-11-05 lacked jfsutils: on
# the Ubuntu 26 UEFI one its install rewrote apt's two caches, man-db's index
# and the initramfs, ~0.6 GB of each case's overlay and 17 s,
# cutb-explore3-20261130 on cinqcent.  make-rescuer.sh's rebuild of
# 2026-11-30 has both tools, so this installs nothing there.)  The
# same debs a cold boot's setup installs; their SHA-256s are in the key.
BS2_RS_TOOLS=(mkfs.f2fs:f2fs-tools mkfs.jfs:jfsutils)
bs2_rs_debs() {  # the debs of BS2_RS_TOOLS in $BIN, a line each
    local t d
    for t in "${BS2_RS_TOOLS[@]}"; do
        for d in "$BIN/${t#*:}"_*.deb; do [[ ! -f $d ]] || echo "$d"; done
    done
}
# In the rescuer being saved: each tool it lacks, from its deb (copied in by
# scp, as ht1.sh's setup installs it from the share, with needrestart held off).
BS2_RS_INSTALL='export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1 NEEDRESTART_MODE=l
for t in $TOOLS; do
    c=${t%%:*} p=${t#*:}
    if command -v "$c" >/dev/null; then echo "tools: $c: the rescuer has it"; continue; fi
    set -- "$D/${p}"_*.deb
    [ -f "$1" ] || { echo "tools: $c: no $p deb here (each case installs it, as ever)"; continue; }
    apt-get install -y -q -o DPkg::Lock::Timeout=600 "$@" >/dev/null && command -v "$c" >/dev/null ||
        { echo "tools: $c: installing $p failed"; exit 1; }
    echo "tools: $c: installed:$(for f; do printf " %s" "${f##*/}"; done)"
done
rm -rf "$D"; sync'
bs2_rs_tools() {
    local d=/var/tmp/bs2-tools debs=()
    mapfile -t debs < <(bs2_rs_debs)
    TMO=60 sshk "$rkey" "rm -rf $d && mkdir -p $d" || { echo "tools: no $d in the rescuer"; return 1; }
    ((${#debs[@]} == 0)) || scpk "$rkey" "${debs[@]}" "root@127.0.0.1:$d/" || { echo "tools: copying ${debs[*]##*/} in failed"; return 1; }
    TMO=600 sshk "$rkey" "TOOLS='${BS2_RS_TOOLS[*]}' D=$d; $BS2_RS_INSTALL"
}

bs2_rs_uefi() { [[ " ${rfw[*]} " == *" --uefi "* ]]; }
# An image's virtual size in 512-byte sectors (-U: never a lock, and so never
# a running QEMU's refusal); exit 1, nothing printed, when it has none.
bs2_rs_sectors() {  # IMAGE
    local b; b=$(qemu-img info -U --output=json "$1" 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["virtual-size"])' 2>/dev/null)
    [[ $b =~ ^[0-9]+$ ]] && ((b % 512 == 0)) || return 1
    echo $((b / 512))
}
# QEMU's args besides vm-run's, the same at the save and every resume but for
# the share's and the QMP socket's paths (SHARE and QMP in the key).
# (q35: the ports first, at tier 2's slots (bs2_setup), so that they have them
# before the share's device and the rescuer's disk take the next free ones.)
bs2_rs_extra() {  # SHARE QMP
    local a=() i
    if bs2_rs_uefi; then
        for ((i = 0; i < BS2_RS_PORTS; i++)); do
            a+=(-device "pcie-root-port,id=bs2rp$i,bus=pcie.0,chassis=$((40 + i)),addr=$(printf '0x%x' $((BS2_SLOT0 + i))),io-reserve=0")
        done
    fi
    a+=(-virtfs "local,path=$1,mount_tag=bkoshare,security_model=none,readonly=on$BS2_VIRTFS_MORE" -device vmgenid,guid=auto)
    a+=(-qmp "unix:$2,server=on,wait=off")
    printf '%s\n' "${a[@]}"
}
# rfw with VARS as its NVRAM (a UEFI rescuer's: the state's, or the case's
# copy), and no --disk-ports: a cold boot's (its disks are on bs2_rs_extra's ports).
bs2_rs_rfw() {  # VARS
    local a=() i
    for ((i = 0; i < ${#rfw[@]}; i++)); do
        [[ ${rfw[i]} == --uefi-vars || ${rfw[i]} == --disk-ports ]] && { i=$((i + 1)); continue; }
        a+=("${rfw[i]}")
    done
    bs2_rs_uefi && a+=(--uefi-vars "$1")
    ((${#a[@]} == 0)) || printf '%s\n' "${a[@]}"
}
# The case's rescuer NVRAM: tier 2's (rfw's --uefi-vars, which the restored boot keeps), else its own.
bs2_rs_vars() {
    local i v=$R/rescuer-vars.fd
    for ((i = 0; i < ${#rfw[@]}; i++)); do [[ ${rfw[i]} != --uefi-vars ]] || v=${rfw[i + 1]}; done
    echo "$v"
}
# SSH answers within SECS (exit 0), or not, or the run's QEMU went (after its
# first 5 s, which vm-run takes to start it): exit 1 at once, not at the deadline.
bs2_rs_wait() {  # SECS
    local end=$((SECONDS + $1)) t0=$SECONDS
    while ((SECONDS < end)); do
        TMO=8 sshk "$rkey" true 2>/dev/null && return 0
        ((SECONDS - t0 < 5)) || [[ -n $(ht_qemus "$R") ]] || return 1
        sleep 0.5
    done
    return 1
}
# The run's QEMU (ht_qemus) gone: TERM, then KILL.  (Only where nothing on its disks matters.)
bs2_rs_kill() {
    local q; q=$(ht_qemus "$R"); [[ -n $q ]] || return 0
    # shellcheck disable=SC2086  # PIDs
    kill $q 2>/dev/null
    for _ in $(seq 50); do [[ -n $(ht_qemus "$R") ]] || return 0; sleep 0.2; done
    # shellcheck disable=SC2046
    kill -9 $(ht_qemus "$R") 2>/dev/null; sleep 1
}

# Boot the rescuer with no disk of a case's and save its state in DIR (under a
# lock; another run saving it now: exit 1 at once, this case boots cold).
bs2_rs_build() {  # DIR KEYTEXT KIND
    local sd=$1 key=$2 kind=$3 part=$1.part lk o i fwb=() ex=() st=() sdev=()
    mkdir -p "$BS2_RS_ROOT" && exec {lk}>>"$sd.lock" || { BS2_RS_WHY="can't make $BS2_RS_ROOT"; return 1; }
    if ! flock -n "$lk"; then exec {lk}>&-; BS2_RS_WHY="another run is saving it now"; return 1; fi
    if [[ -f $sd/ready ]] && cmp -s <(printf '%s\n' "$key") "$sd/key.txt"; then exec {lk}>&-; return 0; fi
    rm -rf "$sd" "$part"
    if ! { mkdir -p "$part/share" && qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$part/rescuer.qcow2"; }; then
        exec {lk}>&-; BS2_RS_WHY="can't make $part"; return 1
    fi
    mapfile -t fwb < <(bs2_rs_rfw "$part/vars.fd")
    mapfile -t ex < <(bs2_rs_extra "$part/share" "$BS2_QMP")
    # q35: a blank stand-in behind each port at the boot, so that the firmware
    # makes the boot options a cold boot makes for the targets there (bs2_setup),
    # unplugged before the save: each case hot-plugs its own disks there.
    if bs2_rs_uefi; then
        for ((i = 0; i < BS2_RS_PORTS; i++)); do
            qemu-img create -q -f qcow2 "$part/standin-$i.qcow2" 1G || { rm -rf "$part"; exec {lk}>&-; BS2_RS_WHY="can't make $part/standin-$i.qcow2"; return 1; }
            st+=(-drive "file=$part/standin-$i.qcow2,format=qcow2,if=none,id=bs2s$i" -device "virtio-blk-pci,drive=bs2s$i,bus=bs2rp$i,id=bs2sd$i")
            sdev+=("bs2sd$i")
        done
    fi
    rm -f "$BS2_QMP"
    vm_up "$part/rescuer.qcow2" "$R/logs/rescuer-state-serial.log" "${fwb[@]}" --memory "$BS2_RS_MEM" -- "${ex[@]}" "${st[@]}"
    : >"$R/logs/rescuer-state-save.log"
    if ! bs2_rs_wait 600; then
        BS2_RS_WHY="the rescuer didn't boot to be saved (logs/rescuer-state-serial.log, its .vm-run)"
    elif ((${#sdev[@]})) && ! { python3 "$BS2_QMP_PY" "$BS2_QMP" unplug 120 "${sdev[@]}" >>"$R/logs/rescuer-state-save.log" 2>&1 &&
        TMO=60 sshk "$rkey" 'v() { ls /sys/block | grep "^vd" | tr "\n" " "; }; i=0; while [ "$(v)" != "vda " ] && [ $i -lt 300 ]; do sleep 0.1; i=$((i + 1)); done; echo "the rescuer sees: $(v)"; [ "$(v)" = "vda " ]' >>"$R/logs/rescuer-state-save.log" 2>&1; }; then
        BS2_RS_WHY="unplugging the stand-ins (logs/rescuer-state-save.log): $(tail -n 1 "$R/logs/rescuer-state-save.log")"
    elif ! bs2_rs_tools >>"$R/logs/rescuer-state-save.log" 2>&1; then
        BS2_RS_WHY="installing its tools (logs/rescuer-state-save.log): $(tail -n 1 "$R/logs/rescuer-state-save.log")"
    elif ! TMO=300 sshk "$rkey" "$BS2_RS_QUIET" >>"$R/logs/rescuer-state-save.log" 2>&1; then
        BS2_RS_WHY="quietening it (logs/rescuer-state-save.log)"
    elif ! python3 "$BS2_QMP_PY" "$BS2_QMP" save "$part/state" 300 >>"$R/logs/rescuer-state-save.log" 2>&1; then
        BS2_RS_WHY="saving it: $(tail -n 1 "$R/logs/rescuer-state-save.log")"
    else
        BS2_RS_WHY=""
    fi
    # (Once migrated, QEMU has flushed and let go of its disk: a kill can't hurt it.)
    [[ -n $BS2_RS_WHY ]] || python3 "$BS2_QMP_PY" "$BS2_QMP" quit >>"$R/logs/rescuer-state-save.log" 2>&1
    bs2_rs_kill
    rm -f "$part"/standin-*.qcow2
    if [[ -n $BS2_RS_WHY ]]; then rm -rf "$part"; exec {lk}>&-; return 1; fi
    printf '%s\n' "$key" >"$part/key.txt"; echo "$kind" >"$part/kind"
    cp "$R/logs/rescuer-state-serial.log" "$part/boot-serial.log"
    # (Never written again: each case's disk is an overlay on it, and QEMU opens
    # a backing file read-only.)
    chmod -R a+rX "$part"; chmod a-w "$part/rescuer.qcow2" "$part/state"; : >"$part/ready"
    if ! mv -T "$part" "$sd"; then rm -rf "$part"; exec {lk}>&-; BS2_RS_WHY="can't rename $part"; return 1; fi
    # An older state of the same rescuer and firmware is superseded (a case
    # resuming it now has its files open still).
    for o in "$BS2_RS_ROOT"/*/; do
        o=${o%/}
        [[ $o != "$sd" && $o != *.part && -f $o/kind && $(<"$o/kind") == "$kind" ]] && rm -rf "$o" "$o.lock"
    done
    exec {lk}>&-
    say "note: rescuer: its state saved for this host's cases (${sd##*/}: logs/rescuer-state-serial.log, rescuer-state-save.log)"
}

# The saved state gone wrong after its QEMU started: that QEMU goes, the
# rescuer's disk, NVRAM, targets and decoy are made anew, for a cold boot.
bs2_rs_fallback() {  # WHY
    say "note: rescuer: a cold boot (resuming its saved state: $1)"
    bs2_rs_kill
    rm -f "$R/rescuer.qcow2" "$R/rescuer-vars.fd" "$BS2_QMP"
    ((BS2_TIER == 2)) && rm -f "$R/vars.fd"
    qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$R/rescuer.qcow2"
    local i b
    for ((i = 0; i < n; i++)); do rm -f "${dst[i]}"; bs2_target_make "$i" "${dst[i]}" || return 1; done
    rm -f "$R/decoy.qcow2"
    b=$(bs2_rs_sectors "${imgs[0]}") && qemu-img create -q -f qcow2 "$R/decoy.qcow2" "$((b * 512))" ||
        say "note: rescuer: no decoy made anew (no size for ${imgs[0]##*/}): the cold boot can't start"
    return 1
}

# In phase_rebuild, the targets and decoy made: exit 0 when the rescuer is up
# from its saved state with them attached as a cold boot would have them;
# exit 1 to boot it cold (as ever).
bs2_rescuer_resume() {
    # (Tier 2's NVRAM starts as the rescuer's boot leaves it, never an earlier attempt's.)
    ((BS2_TIER == 2)) && rm -f "$R/vars.fd"
    [[ ${BS2_RESCUER_STATE:-1} == 1 ]] || { say "note: rescuer: a cold boot (BS2_RESCUER_STATE=$BS2_RESCUER_STATE)"; return 1; }
    [[ -z ${BS2_CHAIN_OUT:-} ]] || { say "note: rescuer: a cold boot (the leftovers set: the rescuer meets its disk at boot)"; return 1; }
    ! bs2_rs_uefi || ((n + 1 <= BS2_RS_PORTS)) || { say "note: rescuer: a cold boot ($((n + 1)) disks to hot-plug, $BS2_RS_PORTS root ports)"; return 1; }
    mkdir -p /run/bs2 && BS2_QMP=/run/bs2/qmp-$PORT.sock || return 1
    local out hash kind key sd vars i dev bus devs want got secs=() fwr=() ex=() L=$R/logs/rescuer-resume.log
    # The targets', then the decoy's sizes, as a cold boot would see them,
    # taken while nothing has them open (a hot-plugged disk is QEMU's, write-locked).
    devs=("${dst[@]}" "$R/decoy.qcow2")
    for ((i = 0; i < ${#devs[@]}; i++)); do
        secs[i]=$(bs2_rs_sectors "${devs[i]}") || { say "note: rescuer: a cold boot (no size for ${devs[i]##*/})"; return 1; }
    done
    out=$(python3 "$BS2_HOST" rescuer-key --image "$RESCUER_IMG" --memory "$BS2_RS_MEM" --rfw="${rfw[*]}" \
        --extra="$(bs2_rs_extra SHARE QMP | tr '\n' ' ')" --debs="$(bs2_rs_debs | tr '\n' ' ')" 2>&1) ||
        { say "note: rescuer: a cold boot (rescuer-key: $(tail -n 1 <<<"$out"))"; return 1; }
    read -r hash kind <<<"$(head -n 1 <<<"$out")"; key=$(tail -n +2 <<<"$out")
    [[ $hash =~ ^[0-9a-f]{16}$ ]] || { say "note: rescuer: a cold boot (rescuer-key: $(head -n 1 <<<"$out"))"; return 1; }
    sd=$BS2_RS_ROOT/$hash BS2_RS_WHY=""
    if ! { [[ -f $sd/ready ]] && cmp -s <(printf '%s\n' "$key") "$sd/key.txt"; }; then
        bs2_rs_build "$sd" "$key" "$kind" || { say "note: rescuer: a cold boot (no saved state: $BS2_RS_WHY)"; return 1; }
    fi
    rm -f "$R/rescuer.qcow2"
    qemu-img create -q -f qcow2 -b "$sd/rescuer.qcow2" -F qcow2 "$R/rescuer.qcow2" || { bs2_rs_fallback "no overlay on $sd/rescuer.qcow2"; return 1; }
    vars=$(bs2_rs_vars)
    if bs2_rs_uefi; then cp "$sd/vars.fd" "$vars" || { bs2_rs_fallback "no NVRAM in $sd"; return 1; }; fi
    mapfile -t fwr < <(bs2_rs_rfw "$vars")
    mapfile -t ex < <(bs2_rs_extra "$S" "$BS2_QMP")
    rm -f "$BS2_QMP"
    vm_up "$R/rescuer.qcow2" "$R/logs/rescuer-serial.log" "${fwr[@]}" --memory "$BS2_RS_MEM" -- "${ex[@]}" -incoming "file:$sd/state"
    python3 "$BS2_QMP_PY" "$BS2_QMP" resume 120 >"$L" 2>&1 || { bs2_rs_fallback "$(tail -n 1 "$L")"; return 1; }
    # (Its sshd was up when saved: SSH answers at once, or the resume went wrong.)
    bs2_rs_wait 60 || { bs2_rs_fallback "no SSH in 60 s after the resume (logs/rescuer-serial.log)"; return 1; }
    # Its clock (frozen at the save) and its RNG (every case's copy starts alike), before anything else happens in it.
    head -c 64 /dev/urandom | TMO=30 sshk "$rkey" "T=$(date -u +%s); $BS2_RS_FRESH" >>"$L" 2>&1 ||
        { bs2_rs_fallback "setting its clock and RNG: $(tail -n 1 "$L")"; return 1; }
    # The targets, then the decoy, each seen by the kernel before the next.
    want="vda"
    for ((i = 0; i < ${#devs[@]}; i++)); do
        dev=vd${letters[i + 1]} bus=()
        bs2_rs_uefi && bus=("bs2rp$i")
        python3 "$BS2_QMP_PY" "$BS2_QMP" hotplug "bs2n$i" "${devs[i]}" "bs2d$i" "${bus[@]}" >>"$L" 2>&1 ||
            { bs2_rs_fallback "hot-plugging ${devs[i]##*/}: $(tail -n 1 "$L")"; return 1; }
        TMO=30 sshk "$rkey" "i=0; while [ ! -e /sys/block/$dev ] && [ \$i -lt 200 ]; do sleep 0.05; i=\$((i + 1)); done; [ -e /sys/block/$dev ]" ||
            { bs2_rs_fallback "${devs[i]##*/} didn't appear as /dev/$dev in 10 s"; return 1; }
        want+=" $dev:${secs[i]}"
    done
    got=$(TMO=60 sshk "$rkey" 'udevadm settle -t 30; for b in /sys/block/vd*; do d=${b##*/}; if [ "$d" = vda ]; then printf "vda"; else printf " %s:%s" "$d" "$(cat "$b/size")"; fi; done' 2>>"$L")
    [[ $got == "$want" ]] || { bs2_rs_fallback "the rescuer sees ${got:-nothing}, a cold boot would $want"; return 1; }
    echo "rescuer-state $sd $hash" >>"$R/logs/manifest.txt"
    say "note: rescuer: resumed from its saved state ${sd##*/} (saved $(date -u -r "$sd/ready" +%FT%TZ)); $(grep '^clock ' "$L" | tail -n 1); ${want#vda } hot-plugged"
}

# At the run's end (ht1.sh's ht_release), a rescuer disk still in R (a
# rebuild that stopped in a stage keeps everything) that backs onto a saved
# state: rebased onto RESCUER_IMG, the state's own backing, the state's
# clusters copied in, so that K's copy still opens once a newer state of
# the same kind has superseded (deleted) that one.  (cage's
# corpus-20261114-1654-t1/fail-003-removable-force-extra backed onto a state
# deleted since: qemu-img couldn't open it.)  Not while a QEMU has it open;
# any failure leaves it as it was, logged in logs/rescuer-keep.log.
bs2_rescuer_keep() {
    local f=$R/rescuer.qcow2 b
    [[ -f $f && -z ${BS2_PREPARE:-} ]] || return 0
    # Not for a run that keeps its records only (ht_end's own test, its code and
    # over: a pass that ran verify, or an overrun), whose HT_BULK deletes
    # rescuer.qcow2 right after this: a safe rebase copies every cluster of the
    # state's disk into it, in RAM (all of the state's tools install, ~0.6 GiB on
    # the UEFI rescuer), only for it to go.
    if [[ -n ${over:-} ]] || { [[ ${code:-1} == 0 ]] && [[ " ${PHASES[*]:-} " == *" ${HT_DONE_PHASE:-verify} "* ]]; }; then
        return 0
    fi
    [[ -z $(ht_qemus "$R") ]] || { echo "rescuer.qcow2 left as it is: a QEMU of this run has it open" >>"$R/logs/rescuer-keep.log"; return 0; }
    b=$(qemu-img info -U --output=json "$f" 2>/dev/null | python3 -c 'import json, sys; print(json.load(sys.stdin).get("backing-filename", ""))' 2>/dev/null)
    [[ $b == "$BS2_RS_ROOT/"* ]] || return 0
    if qemu-img rebase -f qcow2 -F qcow2 -b "$RESCUER_IMG" "$f" >>"$R/logs/rescuer-keep.log" 2>&1; then
        echo "rescuer.qcow2 rebased from $b onto $RESCUER_IMG (the state's clusters copied in): $(du -k "$f" | cut -f1) KiB" >>"$R/logs/rescuer-keep.log"
    else
        echo "rescuer.qcow2 left on $b: the rebase onto $RESCUER_IMG failed" >>"$R/logs/rescuer-keep.log"
    fi
    return 0
}

# At rebuild's end: once nothing holds a target or the decoy (no holder, mount,
# swap or pool) the guest syncs and QEMU is told to quit, which drains and
# flushes its disks (qcow2's metadata too) as it exits: what a poweroff adds
# beyond that is the rescuer's own.  Anything holding one: a poweroff as ever.
BS2_IDLE='for d in $DEVS; do
    for x in /sys/block/$d /sys/block/$d/$d*; do
        [ -d "$x" ] || continue
        p=${x##*/}
        [ -z "$(ls "$x/holders" 2>/dev/null)" ] || { echo "$p is held by $(ls "$x/holders" | tr "\n" " ")"; exit 1; }
        ! grep -q "^/dev/$p " /proc/mounts || { echo "$p is mounted"; exit 1; }
        ! grep -q "^/dev/$p " /proc/swaps || { echo "$p is swap"; exit 1; }
    done
done
if command -v zpool >/dev/null 2>&1; then p=$(zpool list -H -o name 2>/dev/null); [ -z "$p" ] || { echo "pools imported: $p"; exit 1; }; fi
sync && echo "idle:$DEVS; synced"'
bs2_rescuer_down() {
    if [[ ${BS2_FAST_DOWN:-1} != 1 ]] || [[ -z $(ht_qemus "$R") ]]; then vm_down "$rkey"; return; fi
    local devs="" i
    for ((i = 1; i <= n + 1; i++)); do devs+=" vd${letters[i]}"; done
    if TMO=120 sshk "$rkey" "DEVS='$devs'; $BS2_IDLE" >"$R/logs/rescuer-down.txt" 2>&1; then
        bs2_vm_quit || bad "the rescuer's QEMU didn't quit in 30 s when told to (killed): the targets may lack its last writes"
    else
        say "note: rescuer: a poweroff, not a quit ($(tail -n 1 "$R/logs/rescuer-down.txt"))"
        vm_down "$rkey"
    fi
}
# The run's QEMU told to quit (TERM: QEMU's own clean exit, its disks flushed
# and closed); exit 1 when it had to be killed after 30 s.
bs2_vm_quit() {
    local q; q=$(ht_qemus "$R"); [[ -n $q ]] || return 0
    # shellcheck disable=SC2086  # PIDs
    kill -TERM $q 2>/dev/null
    for _ in $(seq 300); do [[ -n $(ht_qemus "$R") ]] || return 0; sleep 0.1; done
    # shellcheck disable=SC2046
    kill -9 $(ht_qemus "$R") 2>/dev/null; sleep 1
    return 1
}
# At verify's end: the restored boot (-snapshot: its writes are thrown away) quit, not powered off.
bs2_restored_down() {
    if [[ ${BS2_FAST_DOWN:-1} == 1 ]]; then bs2_vm_quit || true; else vm_down "$gkey"; fi
}
