# shellcheck shell=bash
# BackShot2's tiers 1 and 2 for illumos inside ht1-bsd.sh (docs/design/bs2-all.md,
# "illumos at tiers 1 and 2"; A5): sourced by ht1-bsd.sh when HT_VARIANT=bs2 and
# the guest is illumos' (its `# t2-only: bs2` blocks), it defines the hooks
# ht1-bsd.sh calls (bs2_grow, bs2_load_args, bs2_judge_args, bs2_wrap), as
# ht1-bsd-bs2-haiku.sh does for Haiku.  A case runs HoltTest1's four phases of
# ht1-bsd.sh with these changes:
#
#   source   as ever, then the case's edits applied to the fresh dump (bs2-host
#            apply): dumps/live.json is the source's own dump, dumps/drifted.json
#            the layout the case asks for, R/bs2-info.sh what the case asks of
#            the rest (targets, load's options, snapshots, the judge's flags)
#   backup   as ever (the rescuer imports the source's pool, backs it up and
#            lists its files); a --snapshot case then boots that rescuer again
#            for the other snapshots: the pool imported as the backup's mount
#            script does (read-write: the boot environment's root is writable),
#            a seeded change (bs2-host change, under /srv/bs2/rounds) written
#            into it before each, the listing taken again at the snapshot load
#            restores
#   rebuild  each target the case's size (bs2_grow: the disks may grow by
#            different amounts, as a mirror's case draws them), load given the
#            drifted layout, the case's options and its snapshot (bs2_load_args);
#            tier 2 (UEFI: oi2610) boots the rebuild's rescuer under OVMF with
#            Secure Boot off and the case's own NVRAM file (R/vars.fd), its disk
#            in slot 16 (first to boot), each target in the PCI slot its source
#            disk has (bs2lib/illumos_t1.py slots: the dump's vdev phys_path,
#            which is the disk's name on illumos), the decoy in the first free
#            slot from 4, after one BIOS boot of that rescuer for a boot script
#            that brings its network up on q35's NIC (bs2_net_any)
#   verify   the restored files against the listing of that snapshot (every
#            listing a device node's size left out: bs2_list_tree), and
#            judge.py --expect against the drifted layout, with the flags
#            bs2-host apply works out (bs2_judge_args); tier 2's restored boot
#            keeps the rescuer's NVRAM (--uefi-vars R/vars.fd) at the source's
#            own slots, as every restored boot of ht1-bsd.sh, with OVMF's EFI
#            Internal Shell off (bs2_noshell)
#
# illumos' load writes no NVRAM entry (bootadm update-archive, installboot for
# BIOS, the ESP's image back byte for byte), so the case's --no-nvram and
# --removable change nothing load does; they go to load as drawn, and the judge
# takes what bs2-host apply says (--no-nvram, --nvram-kept, --disk-ports).
#
# dumps/src.json, which every phase of ht1-bsd.sh reads, is made the source's
# own dump at the backup's start and the drifted layout at the rebuild's and
# the verify's (load's layout, the restored disks' mounts, the boot environment
# checks and the judge's SRC); so after a whole case it is the drifted one.
#
# What isn't built for illumos, each a refusal or a FAIL, never a PASS for a
# step that didn't run:
#   - content drift (BS2_CONTENT=1): no ZFS content recipe planted on illumos (the
#     family draws none: families/_other.py no_content)
#   - --reformat: load makes illumos' pool anew, it reformats nothing (none drawn)
#   - tier 2 of a BIOS source (omnios60, omnios60-mirror, oi2610-bios): refused
#     (exit 2 at bs2_wrap); bs2 draws none
#   - a source preparation (BS2_PREPARE=1, refused: exit 2): each case boots and
#     backs up its own source (sources.no_prep(): bs2-host source takes the
#     corpus dump to draw from)
#   - a target smaller than its disk: a FAIL (the family is grow_only)
#
# Env (bs2-host tier1 sets them): BS2_CASE (the case file), BS2_NAME (its name:
# ht1-bsd.sh's GV), BS2_TIER (1 or 2), BS2_HOST (bs2-host's path).

BS2_FILE=${BASH_SOURCE[0]}
[[ -z ${BS2_PREPARE:-} ]] || { echo "ht1-bsd: BS2_PREPARE: an illumos source has no preparation (bs2-host source takes its corpus dump; each case boots and backs up its own source)" >&2; exit 2; }
[[ -n ${BS2_CASE:-} && -n ${BS2_NAME:-} && -n ${BS2_HOST:-} ]] || { echo "ht1-bsd: HT_VARIANT=bs2 needs BS2_CASE, BS2_NAME and BS2_HOST (bs2-host tier1 sets them)" >&2; exit 2; }
[[ -f $BS2_CASE ]] || { echo "ht1-bsd: BS2_CASE=$BS2_CASE: no such file" >&2; exit 2; }
BS2_TIER=${BS2_TIER:-1}
[[ $BS2_TIER == [12] ]] || { echo "ht1-bsd: BS2_TIER=$BS2_TIER: 1 or 2" >&2; exit 2; }
[[ ${HT_RESUME:-} != 1 ]] || { echo "ht1-bsd: HT_RESUME=1 goes with a plain run, not a BackShot2 case" >&2; exit 2; }

# What bs2-host apply says the case asks for (R/bs2-info.sh, read by bs2_info_load).
BS2_SNAPS=1 BS2_RESTORE=0 BS2_CONTENT=0 BS2_EDITS=0 BS2_FLAGS=() BS2_JUDGE=(--expect) BS2_FSJUDGE=() BS2_TARGETS=()
BS2_REFORMAT=() BS2_FSMETA=() BS2_SHARE_BACKUP=0 BS2_SEED=() BS2_EXPECT=()
BS2_INFO=""   # "ok" once read and checked
BS2_WHY=""    # why the last bs2_info_load or bs2_dump_as couldn't
# Tier 2's rebuild rescuer: ht1-bsd.sh's rfw and s_decoy as they were, while bs2_grow's stand.
BS2_SAVED="" BS2_RFW0=() BS2_DECOY0=() BS2_SIZED=""
BS2_PY=$(dirname "$BS2_FILE")   # (python3 -m bs2lib.illumos_t1)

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

# What the case asks that isn't built for illumos (the header's list), in words; nothing when all is.
bs2_unbuilt() {
    if [[ $BS2_CONTENT == 1 ]]; then
        echo "content drift isn't built for illumos: no ZFS content recipe planted through its rescuer (the family draws none); the case can't run as drawn"
    elif ((${#BS2_REFORMAT[@]})); then
        echo "load's --reformat ${BS2_REFORMAT[*]}: illumos' load makes its pool anew and reformats nothing; the case can't run as drawn"
    fi
}

# dumps/src.json made dumps/WHICH.json (live: the source's own dump; drifted: the
# case's layout).  1, BS2_WHY saying why, when there is none.
bs2_dump_as() {  # live|drifted
    local f=$R/dumps/$1.json
    [[ -s $f ]] || { BS2_WHY="no dumps/$1.json (the source phase writes it)"; return 1; }
    cmp -s "$f" "$R/dumps/src.json" || cp "$f" "$R/dumps/src.json" || { BS2_WHY="couldn't copy dumps/$1.json to dumps/src.json"; return 1; }
}

bs2_uefi() { [[ " ${fw[*]} " == *" --uefi "* ]]; }

# End of phase_source: the drifted layout, and what the case asks for.
bs2_after_source() {
    [[ -s $R/dumps/src.json ]] || return   # (no fresh dump: the source phase's FAIL says why)
    cp "$R/dumps/src.json" "$R/dumps/live.json" || { bad "bs2: the source's dump couldn't be kept as dumps/live.json"; return; }
    local uefi=0; bs2_uefi && uefi=1
    BS2_INFO=""
    # (HT_NVRAM=1: the case's own --no-nvram stays in its options; ht1-bsd.sh gives load none of its own.)
    if ! HT_NVRAM=1 python3 "$BS2_HOST" apply "$BS2_CASE" "$R/dumps/live.json" "$R/dumps/drifted.json" --tier "$BS2_TIER" \
        --uefi "$uefi" > "$R/bs2-info.sh" 2> "$R/logs/bs2-apply.err"; then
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
# backup's (R/rescuer.qcow2, which holds the repository): the source's pool
# imported and mounted by the backup's own mount script (illumos' imports it
# read-write; the boot environment's root, where srv/bs2 is, mounts writable);
# before each backup, the round's seeded changes (bs2-host change into a mirror
# on the host, under srv/bs2/rounds) put into it (the round's files only, the
# ones the mirror no longer has removed); at the snapshot load restores, the
# source's files listed again (R/src.listing, what verify compares with).
# Last, the repository's snapshots (R/bs2-snapshots.json: bs2_snapshot's).
bs2_rounds() {
    BACKUP_STATE=failed
    say "note: backup: $((BS2_SNAPS - 1)) more snapshot(s), a seeded change under /srv/bs2/rounds before each (bs2-host change), in a rescuer of its own; load restores number $BS2_RESTORE (0 the first)"
    resc_up "$rkey" "$RESC" "$R/logs/backup-rounds-serial.log" "${rfw[@]}" --memory 3072 "${s_resc[@]}" "${all_src[@]}" ||
        { bad "rescuer boots (the snapshot rounds' rescuer)"; vm_down "$rkey"; return; }
    rescuer_ready $((1 + n)) || { harness "rescuer setup (the snapshot rounds' rescuer's disks: $RR_WHY)"; vm_down "$rkey"; return; }
    be_holt_put "$rkey" || { harness "rescuer setup (bko-holt into the snapshot rounds' rescuer, for its zfs-mount)"; vm_down "$rkey"; return; }
    local mnt=$R/logs/bs2-rounds-mount.sh log=$R/logs/bs2-rounds.log
    mount_script "$R/dumps/src.json" 1 /mnt/src > "$mnt" 2>> "$log" ||
        { bad "the mount script for the snapshot rounds (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
    shk "$rkey" < "$mnt" >> "$log" 2>&1 ||
        { bad "mount the source in the rescuer, for the snapshot rounds (logs/bs2-rounds.log)"; vm_down "$rkey"; return; }
    local um; um=$(umount_script "$R/dumps/src.json" /mnt/src)
    local mirror=$R/tmp/bs2-rounds rounds=/mnt/src/srv/bs2/rounds r f names lrc
    local rustic="$RH/rustic-bko -r $RH/repo --password-file $RH/repo-password --no-progress --no-cache"
    rm -rf "$mirror"; mkdir -p "$mirror"
    for ((r = 1; r < BS2_SNAPS; r++)); do
        python3 "$BS2_HOST" change "$BS2_CASE" "$mirror" "$r" >> "$log" 2>&1 ||
            { bad "content change $r (logs/bs2-rounds.log)"; printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return; }
        names=$(cd "$mirror/srv/bs2/rounds" && ls -A | tr '\n' ' ')
        sshk "$rkey" "mkdir -p $rounds" >> "$log" 2>&1 ||
            { bad "content change $r: $rounds in the source (logs/bs2-rounds.log)"; printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return; }
        for f in $names; do
            put "$rkey" "$mirror/srv/bs2/rounds/$f" "$rounds/$f" >> "$log" 2>&1 ||
                { bad "content change $r: $f into the source (logs/bs2-rounds.log)"; printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return; }
        done
        sshk "$rkey" "cd $rounds && for f in *; do case ' $names ' in *\" \$f \"*) ;; *) rm -f \"\$f\" ;; esac; done; sync; ls -A $rounds" >> "$log" 2>&1 ||
            { bad "content change $r: the round's old files out of the source (logs/bs2-rounds.log)"; printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return; }
        if TMO=7200 sshk "$rkey" "$rustic backup --set-atime yes /mnt/src" >> "$R/logs/backup.log" 2>&1; then
            ok "rustic-bko backup $((r + 1)) of $BS2_SNAPS, after change $r ($(sshk "$rkey" "du -sh $RH/repo" | cut -f1))"
        else
            bad "rustic-bko backup $((r + 1)) of $BS2_SNAPS (logs/backup.log)"; printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return
        fi
        if ((r == BS2_RESTORE)); then
            # (Under ht1-bsd.sh's watchdog, as the backup's own listing.)
            list_tree_watched "$rkey" /mnt/src "$R/src.listing" "$R/logs/fsmeta-src.log" "$R/logs/backup-list-stall.txt"; lrc=$?
            if [[ $lrc != 0 || ! -s $R/src.listing ]]; then
                bad "the listing of the source's files at snapshot $r: exit $lrc${LIST_WHY:+, $LIST_WHY} (logs/fsmeta-src.log)"
                printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1; vm_down "$rkey"; return
            fi
            ok "the source's files listed at snapshot $r, the one load restores ($(grep -c . "$R/src.listing") lines)"
        fi
    done
    printf '%s\n' "$um" | shk "$rkey" >> "$log" 2>&1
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

# ht1-bsd.sh's size_of, rfw and s_decoy as they were before bs2_grow (its
# rebuild's targets and tier 2's rescuer), once load has its arguments, or
# before the verify (a rebuild that stopped before them).
bs2_restore() {
    if [[ -n $BS2_SIZED ]]; then
        eval "size_of() $(declare -f bs2_size_of_plain | tail -n +2)"
        BS2_SIZED=""
    fi
    if [[ -n $BS2_SAVED ]]; then
        rfw=(${BS2_RFW0[@]+"${BS2_RFW0[@]}"}) s_decoy=(${BS2_DECOY0[@]+"${BS2_DECOY0[@]}"})
        BS2_SAVED=""
    fi
}

# Tier 2's rebuild rescuer has no network as it is.  The rescuer guest (omnios60)
# was installed on QEMU's PC machine, its NIC in slot 3: vioif0 in its
# path_to_inst, the instance its network config names.  Under OVMF the machine is
# q35, whose NIC takes slot 2: illumos makes it a new instance with no IP
# interface, vioif0's config fails ("vioif0: DL_ATTACH_REQ failed: DL_SYSERR
# (errno 22)" on the console) and SSH never answers (bs2a-20261221-0705, oi2610's
# tier 2 case on cinqcent: "FAIL rescuer boots" after vm_wait's 26 minutes, then a
# blank target).  Slot 3 can't be the NIC's there: it is oi2610's disk's, which
# its target takes.  So the rebuild's throwaway rescuer (rescuer-try.qcow2, over
# R/rescuer.qcow2) boots once first as the backup's did (BIOS, its disk alone,
# the NIC where its config has it) and gets bs2_net_script's boot script, which
# gives each NIC that has no IP interface a temporary DHCP address.
# R/rescuer.qcow2 itself (the backup's, the rounds' and the verify's rescuers)
# stays as it was.  1 (bad or harness said): the rebuild doesn't run.
bs2_net_any() {
    local try=$R/rescuer-try.qcow2 log=$R/logs/bs2-net.log
    [[ -f $try ]] || { harness "rescuer setup (tier 2: no rescuer-try.qcow2 for the rescuer's network)"; return 1; }
    resc_up "$rkey" "$try" "$R/logs/bs2-net-serial.log" ${rfw[@]+"${rfw[@]}"} --memory 3072 --disk-serials bkoresc ||
        { bad "rescuer boots (tier 2: its BIOS boot first, for its network under OVMF: logs/bs2-net-serial.log)"; vm_down "$rkey"; return 1; }
    bs2_net_script | shk "$rkey" > "$log" 2>&1
    grep -qx BS2-NET-OK "$log" ||
        { harness "rescuer setup (tier 2: the boot script for the rescuer's network under OVMF: logs/bs2-net.log)"; vm_down "$rkey"; return 1; }
    vm_down "$rkey"
    say "note: rebuild (tier 2): the rescuer booted once under BIOS first for a boot script that gives a NIC with no IP interface a DHCP address (q35's NIC, in slot 2, is a new vioif instance to it)"
}

# What bs2_net_any runs in the rescuer: /etc/rc2.d/S99bkonet, run at each boot
# (milestone/multi-user's /sbin/rc2), and BS2-NET-OK once it is in place.
bs2_net_script() {
    cat <<'SH'
mkdir -p /etc/rc2.d && cat > /etc/rc2.d/S99bkonet <<'RC' && chmod 744 /etc/rc2.d/S99bkonet && sync && echo BS2-NET-OK
#!/sbin/sh
# BackShot2's tier 2 rebuild rescuer (testvm/backshot2/ht1-bsd-bs2-illumos.sh,
# bs2_net_any): each NIC with no IP interface gets a temporary DHCP address.
case "$1" in start) ;; *) exit 0 ;; esac
ifs=" `/usr/sbin/ipadm show-if -p -o ifname | /usr/bin/tr '\n' ' '`"
for l in `/usr/sbin/dladm show-phys -p -o link`; do
    case "$ifs" in *" $l "*) continue ;; esac
    /usr/sbin/ipadm create-if -t "$l" && /usr/sbin/ipadm create-addr -t -T dhcp "$l/bkonet"
done
exit 0
RC
SH
}

# phase_rebuild, after its grow: each target the case's size (size_of of a
# source disk, which the targets, the decoy and the size check after the
# rescuer's boot read, says that disk's target; grow, the caller's, 0), and on
# tier 2 the rebuild's rescuer under OVMF with the case's NVRAM and the targets
# in their source disks' slots.  1 (bad said): the rebuild doesn't run.
bs2_grow() {
    bs2_info_load || { bad "bs2: the case's settings: $BS2_WHY"; return 1; }
    local i s
    for ((i = 0; i < n; i++)); do
        s=$(size_of "${imgs[i]}")
        [[ $s =~ ^[0-9]+$ ]] || { bad "bs2: the size of ${imgs[i]}: '$s'"; return 1; }
        ((BS2_TARGETS[i] >= s)) || { bad "bs2: a target smaller than its disk (${imgs[i]}: ${BS2_TARGETS[i]} < $s bytes): load's --fit-largest isn't drawn for illumos (grow_only)"; return 1; }
    done
    if ((BS2_TIER == 2)); then
        bs2_uefi || { bad "bs2: tier 2 is a UEFI source's"; return 1; }
        local sl d=4 o=()
        sl=$(PYTHONPATH=$BS2_PY python3 -m bs2lib.illumos_t1 slots "$R/dumps/live.json" 2> "$R/logs/bs2-slots.err") ||
            { harness "rescuer setup (tier 2: the source's disks' PCI slots: $(tail -n 1 "$R/logs/bs2-slots.err"))"; return 1; }
        [[ ${s_decoy[0]:-} == --disk-serials && -n ${s_decoy[1]:-} ]] ||
            { harness "rescuer setup (tier 2: no --disk-serials in the rebuild's rescuer's options)"; return 1; }
        while [[ ,$sl,16, == *",$d,"* ]]; do d=$((d + 1)); done
        for ((i = 0; i < ${#rfw[@]}; i++)); do
            case ${rfw[i]} in
                --uefi|--no-secure-boot|--q35) ;;
                --uefi-vars|--guest-vars|--mok) i=$((i + 1)) ;;
                *) o+=("${rfw[i]}") ;;
            esac
        done
        bs2_net_any || return 1
        BS2_RFW0=(${rfw[@]+"${rfw[@]}"}) BS2_DECOY0=("${s_decoy[@]}") BS2_SAVED=1
        rfw=(${o[@]+"${o[@]}"} --uefi --no-secure-boot --uefi-vars "$R/vars.fd")
        s_decoy=(--disk-serials "${s_decoy[1]}" --disk-slots "16,$sl,$d")
        rm -f "$R/vars.fd"
        say "note: rebuild (tier 2): the rescuer under OVMF with the case's own NVRAM (vars.fd), the targets in their source disks' PCI slots ($sl), the decoy in $d"
    fi
    eval "bs2_size_of_plain() $(declare -f size_of | tail -n +2)"
    size_of() {
        local i
        for ((i = 0; i < n; i++)); do [[ $1 != "${imgs[i]}" ]] || { echo "${BS2_TARGETS[i]}"; return 0; }; done
        bs2_size_of_plain "$1"
    }
    BS2_SIZED=1
    grow=0
    say "note: rebuild: targets of the case's sizes (${BS2_TARGETS[*]} bytes)"
}

# Tier 2's restored boot: OVMF with no "EFI Internal Shell" (fw_cfg
# opt/org.tianocore/EFIShellSupport=no, by vm-run --qemu-options R/bs2-noshell.qopts,
# which deletes the shell's boot option).  The rescuer's disk has vm-run's
# bootindex (--disk-slots), so in its boot OVMF connects that disk alone
# (QEMU's bootorder), makes no option for the targets and prunes every other
# PCI one: the NVRAM it leaves has the rescuer's option, then the shell's.  In
# the restored boot that option is gone, OVMF makes the target's anew and puts
# it at the end of BootOrder, after the shell, which never returns
# (bs2a-20261221-0946, oi2610's tier 2 case on clementi: "the restored disk
# boots by itself" FAILed at the Shell> prompt, the restored ESP in its
# mapping).  A real machine's firmware has no such shell: with it off, the
# restored disk boots through the option OVMF makes for it (its ESP's
# removable path: illumos' load writes no NVRAM entry), or doesn't boot.
# (Linux's tier 2, ht1-bs2.sh, gives its rescuer no bootindex instead: its
# disks behind root ports, --disk-ports, a layout illumos' restored boot at
# the source's own slots doesn't have.)  1 (bad said): couldn't write the file.
bs2_noshell() {
    local f=$R/bs2-noshell.qopts
    echo "-fw_cfg name=opt/org.tianocore/EFIShellSupport,string=no" > "$f" ||
        { bad "bs2: tier 2's restored boot: couldn't write $f"; return 1; }
    [[ " ${fw[*]} " == *" --qemu-options "* ]] || fw+=(--qemu-options "$f")
}

# phase_rebuild, after its repo: the case's options on every load (map, the
# caller's), and its snapshot (repo's --snapshot); ht1-bsd.sh's size_of, rfw and
# s_decoy again; on tier 2 the restored boot given the rescuer's NVRAM (fw) and
# OVMF's "EFI Internal Shell" off (bs2_noshell).  1 (bad said): not run.
bs2_load_args() {
    bs2_restore
    bs2_info_load || { bad "bs2: the case's settings: $BS2_WHY"; return 1; }
    local snap i
    snap=$(bs2_snapshot 2>> "$R/logs/bs2-rounds.log") ||
        { bad "bs2: the snapshot load restores, number $BS2_RESTORE of $BS2_SNAPS: $(tail -1 "$R/logs/bs2-rounds.log")"; return 1; }
    for ((i = 0; i < ${#repo[@]}; i++)); do
        [[ ${repo[i]} == --snapshot ]] && repo[i + 1]=$snap
    done
    map+=(${BS2_FLAGS[@]+"${BS2_FLAGS[@]}"})
    if ((BS2_TIER == 2)); then
        [[ " ${fw[*]} " == *" --uefi-vars "* ]] || fw+=(--uefi-vars "$R/vars.fd")
        bs2_noshell || return 1
    fi
    say "note: load takes the drifted layout, the case's options (${BS2_FLAGS[*]:-none}) and the snapshot $snap"
}

# list_tree's illumos listing (the source's, at the backup and each snapshot, and the
# restored tree's), a block or character device's size "-" (bs2_wrap puts it in
# list_tree's place).  The size stat gives a device node is the size of the device its
# dev_t names in the rescuer's running kernel (specfs), not anything the node holds or a
# restore writes: the source root's /devices keeps devfs's shadow nodes, and a --grow
# case's bigger target, in the same slot, made every whole-disk node of that disk
# "differ" (bs2a-20261221-1036, omnios60-mirror: blkdev@0,0:h,raw and :wd,raw, 17179869184
# -> 17193500672, their mode, owner and mtime the same).  Every other field and every
# other type's line stay list_tree's.  (HoltTest2's illumos cells restore onto disks of
# the source's sizes, so ht1-bsd.sh's own list_tree, which keys them, is left as it is.)
# A find that fails says so in the listing (HT1-LIST-ERR), the devices' too.
BS2_LIST_ANY="find . ! -type d ! -type s -printf '%y %m %U %G %s %T@ %l %p\\n' || e=1;"
BS2_LIST_DEV="find . ! -type d ! -type s ! -type b ! -type c -printf '%y %m %U %G %s %T@ %l %p\\n' || e=1; find . \\( -type b -o -type c \\) -printf '%y %m %U %G - %T@ %l %p\\n' || e=1;"
bs2_list_tree() { # DIR
    local c; c=$(bs2_plain_list_tree "$1")
    printf '%s\n' "${c/"$BS2_LIST_ANY"/"$BS2_LIST_DEV"}"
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

# Before the phase loop: the phases wrapped, tier 2's firmware, and this file and the case in the manifest.
bs2_wrap() {
    [[ $PLAT == illumos ]] || ht_die "bs2: ht1-bsd-bs2-illumos.sh is illumos' case mode, not $PLAT's"
    if ((BS2_TIER == 2)); then
        bs2_uefi || { echo "ht1-bsd: BS2_TIER=2 is a UEFI source's ($G boots BIOS)" >&2; exit 2; }
        # (Tier 2 boots the source and the restored disk with Secure Boot off, as ht1-bs2.sh's.)
        [[ " ${fw[*]} " == *" --no-secure-boot "* ]] || fw+=(--no-secure-boot)
        HT_BULK+=(vars.fd)
    fi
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
        bs2_restore
    }
    phase_verify() {
        bs2_restore
        if ! bs2_dump_as drifted; then say "== verify"; bad "bs2: the case's layout for the verify: $BS2_WHY"; return; fi
        bs2_plain_verify
    }
    # The listing, a device node's size left out (bs2_list_tree); ht1-bsd.sh's must be the
    # one it knows, or a listing would compare sizes after all.
    declare -F list_tree >/dev/null || ht_die "bs2: no list_tree to wrap"
    eval "bs2_plain_list_tree() $(declare -f list_tree | tail -n +2)"
    [[ $(bs2_list_tree /mnt/src) == *"$BS2_LIST_DEV"* ]] ||
        ht_die "bs2: ht1-bsd.sh's list_tree for illumos isn't the one bs2_list_tree knows (no \"$BS2_LIST_ANY\")"
    list_tree() { bs2_list_tree "$@"; }
    {
        echo "sha256 $(sha256sum < "$BS2_FILE" | cut -c1-64) $BS2_FILE"
        echo "sha256 $(sha256sum < "$BS2_PY/bs2lib/illumos_t1.py" | cut -c1-64) $BS2_PY/bs2lib/illumos_t1.py"
        echo "bs2-case $(sha256sum < "$BS2_CASE" | cut -c1-64) $BS2_CASE"
    } >> "$R/logs/manifest.txt"
    say "note: BackShot2 case $BS2_NAME, tier $BS2_TIER, through ht1-bsd.sh's case mode for illumos ($(basename "$BS2_FILE")): it boots its own source and backs it up (no preparation), and has no content drift"
}
