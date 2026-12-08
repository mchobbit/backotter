# stacks-spike.py --script: LVM (linear and thin), opened read-only on the stick, the
# installed system mounted read-only through it, `bko-holt dump --only-disk` in a chroot
# of it, and everything closed again (stick-stacks.md section 1, "LVM").
#
# Open, in order:
#   1. Nothing of the guest's may be active yet: the stick's udev rules mask LVM's
#      autoactivation (69-lvm.rules); a dm device or an LV that is already there stops it.
#   2. The internal disks' PVs (lsblk FSTYPE LVM2_member, partitions or whole disks) are
#      the only devices LVM sees: --devicesfile "" and a global_filter accepting each one
#      by name, nothing else.  Every LVM command here gets the same --config (lvm_cfg):
#      global/metadata_read_only=1 (no command writes, nor "repairs", on-disk metadata),
#      backup/backup=0 and archive=0, activation/monitoring=0 (no dmeventd: no thin
#      autoextend), global/event_activation=0, devices/hints="none",
#      global/thin_check_options=["-q"] (no --clear-needs-check-flag).
#   3. vgchange -ay per VG, with activation/read_only_volume_list naming every LV but
#      thin pools and thin LVs: the kernel won't put a thin-pool target in a read-only
#      table ("thin-pool: target type may not be included in a read-only table"), and
#      LVM loads the pool's table read-only too when a thin LV is in that list.  Thin
#      LVs: THIN=dm (the default) activates each pool's _tmeta and _tdata as
#      components (`lvchange -ay -y`: LVM makes those read-only itself), loads a
#      thin-pool table with the `read_only` feature over them (the kernel then opens the
#      metadata read-only and can commit nothing; `lvs` shows the pool's health "M") and
#      a read-only `thin` table per thin LV, by dmsetup, with LVM's own dm names and
#      UUIDs.  THIN=lvm lets LVM activate the pool and its thin LVs read-write, then
#      `blockdev --setro` each thin LV at once: it held too (dm-thin commits nothing
#      until a write puts the pool in service), but nothing enforces it.  THIN=ro puts
#      every LV in read_only_volume_list: the kernel refuses the pool (EINVAL) and the
#      thin LVs stay inactive.  (S1, vanilla3, 2026-12-08: all three left the disk's
#      sha256 unchanged.)  Run a variant by putting `THIN=lvm` as the script's first line.
#   4. Every LV's dm device must be read-only (blockdev --getro), else the run stops.
#   5. The root: the one filesystem (ext2/3/4, XFS, btrfs; partitions and LVs) with
#      /etc/fstab and an os-release.  ABRoot (Vanilla OS: two roots, labels vos-a and
#      vos-b) takes the present one from vos-boot's grub.cfg `set default=`, its /var
#      by label and its fstab from /var/lib/abroot/etc/<label>/fstab.  Every mount is
#      read-only and replays no log (ext noload, XFS norecovery, btrfs
#      rescue=nologreplay), btrfs with fstab's subvol=.
# Close (lib.sh's EXIT trap, after $SRC is unmounted everywhere): vgchange -an per VG
# (THIN=dm: the dm devices removed first, then the components).

# shellcheck source=/dev/null
. "$SPIKE_LIB"
THIN=${THIN:-dm}
say "THIN=$THIN"

step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
run lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,SERIAL,MOUNTPOINTS

step "what the stick activated by itself"
say "stick LVM: $(lvm version 2>/dev/null | sed -n 's/^ *LVM version: *//p'), kernel $(uname -r)"
run lvmconfig --typeconfig full global/event_activation devices/use_devicesfile activation/auto_activation_volume_list 2>&1
run ls -la /etc/lvm/devices /run/lvm 2>&1
run systemctl list-units --all --no-pager 'lvm*' 'dm-event*' 'blk-availability*' 2>&1
run ls /etc/udev/rules.d /usr/lib/udev/rules.d 2>&1 | grep -iE 'lvm|dm|md-raid'
OPEN=$(dmsetup ls --target linear; dmsetup ls --target thin-pool; dmsetup ls --target thin; dmsetup ls --target striped)
OPEN=$(grep -v '^No devices found' <<<"$OPEN")
[[ -z $OPEN ]] || die "dm devices already active before we opened anything: $OPEN"
say "nothing active (no dm device)"

step "the internal PVs"
PVDEVS=()
for d in "${INTERNAL[@]}"; do
    while read -r p t fs; do
        [[ $fs == LVM2_member && ($t == part || $t == disk) ]] && PVDEVS+=("$p")
    done < <(lsblk -lnpo NAME,TYPE,FSTYPE "/dev/$d")
done
[[ ${#PVDEVS[@]} -ge 1 ]] || die "no LVM PV on the internal disks"
say "PVs: ${PVDEVS[*]}"
ACCEPT=
for p in "${PVDEVS[@]}"; do ACCEPT+="\"a|^${p}\$|\", "; done

# lvm_cfg [ACTIVATION...]: the --config of every LVM command here.
lvm_cfg() {
    printf 'devices { use_devicesfile=0 global_filter=[ %s"r|.*|" ] scan_lvs=0 hints="none" } global { metadata_read_only=1 event_activation=0 thin_check_options=[ "-q" ] } backup { backup=0 archive=0 } activation { monitoring=0 %s }' "$ACCEPT" "$*"
}
lvm_do() {      # lvm_do CMD ARGS...: an LVM command with our config
    local c=$1
    shift
    "$c" --devicesfile "" --config "$(lvm_cfg)" "$@"
}
lvm_do_ro() {   # lvm_do_ro "LIST" CMD ARGS...: with read_only_volume_list=[LIST]
    local l=$1 c=$2
    shift 2
    "$c" --devicesfile "" --config "$(lvm_cfg "read_only_volume_list=[ $l ]")" "$@"
}
run lvm_do pvs -o pv_name,vg_name,pv_size,pv_uuid,pv_attr
run lvm_do vgs -o vg_name,vg_uuid,vg_attr,vg_seqno,lv_count,pv_count
run lvm_do lvs -a -o vg_name,lv_name,segtype,lv_attr,lv_size,pool_lv,thin_id,chunk_size,transaction_id,lv_uuid
mapfile -t VGS < <(lvm_do vgs --noheadings -o vg_name | awk 'NF { print $1 }')
[[ ${#VGS[@]} -ge 1 ]] || die "no VG on the internal PVs"
for vg in "${VGS[@]}"; do
    a=$(lvm_do vgs --noheadings -o vg_attr "$vg" | tr -d ' ')
    [[ ${a:3:1} == p ]] && say "WARNING: VG $vg is partial (a PV is missing)"
done

# Each LV: VG LV SEGTYPE (visible ones; thin pools' hidden parts come with them).
mapfile -t LVROWS < <(lvm_do lvs --noheadings -o vg_name,lv_name,segtype | awk 'NF == 3')
RO_LIST='' THINS=() POOLS=()
for row in "${LVROWS[@]}"; do
    read -r vg lv seg <<<"$row"
    case $seg in
        thin-pool) POOLS+=("$vg/$lv") ;;
        thin) THINS+=("$vg/$lv") ;;
        *) RO_LIST+="\"$vg/$lv\", " ;;
    esac
done
RO_LIST=${RO_LIST%, }
say "read-only list: ${RO_LIST:-none}; thin pools: ${POOLS[*]:-none}; thin LVs: ${THINS[*]:-none}"

step "activating, read-only"
for vg in "${VGS[@]}"; do
    SPIKE_CLOSE+=("lvm_do vgchange -an $vg")
done
if [[ $THIN == ro ]]; then
    all=
    for row in "${LVROWS[@]}"; do read -r vg lv seg <<<"$row"; all+="\"$vg/$lv\", "; done
    for vg in "${VGS[@]}"; do run lvm_do_ro "${all%, }" vgchange -ay --ignoremonitoring "$vg" || say "vgchange -ay $vg failed (THIN=ro)"; done
elif [[ $THIN == lvm || ${#POOLS[@]} -eq 0 ]]; then
    for vg in "${VGS[@]}"; do
        if [[ -n $RO_LIST ]]; then
            run lvm_do_ro "$RO_LIST" vgchange -ay --ignoremonitoring "$vg" || die "vgchange -ay $vg failed"
        else
            run lvm_do vgchange -ay --ignoremonitoring "$vg" || die "vgchange -ay $vg failed"
        fi
    done
    for t in "${THINS[@]}"; do
        n=$(lvm_do lvs --noheadings -o lv_dm_path "$t" | tr -d ' ')
        [[ -b $n ]] && run blockdev --setro "$n"
    done
else    # THIN=dm
    # The VGs' linear LVs first (read-only), skipping the pools and thin LVs.
    for row in "${LVROWS[@]}"; do
        read -r vg lv seg <<<"$row"
        case $seg in thin-pool | thin) continue ;; esac
        run lvm_do_ro "$RO_LIST" lvchange -ay --ignoremonitoring "$vg/$lv" || die "lvchange -ay $vg/$lv failed"
    done
    for pool in "${POOLS[@]}"; do
        vg=${pool%/*} lv=${pool#*/}
        # Component activation: LVM activates a pool's _tmeta and _tdata read-only.
        run lvm_do lvchange -ay -y --ignoremonitoring "$vg/${lv}_tmeta" || die "can't activate ${pool}_tmeta"
        run lvm_do lvchange -ay -y --ignoremonitoring "$vg/${lv}_tdata" || die "can't activate ${pool}_tdata"
        meta=$(lvm_do lvs -a --noheadings -o lv_dm_path "$vg/${lv}_tmeta" | tr -d ' ')
        data=$(lvm_do lvs -a --noheadings -o lv_dm_path "$vg/${lv}_tdata" | tr -d ' ')
        chunk=$(lvm_do lvs --noheadings --units s --nosuffix -o chunk_size "$pool" | tr -d ' ')
        dsz=$(blockdev --getsz "$data")
        vguuid=$(lvm_do vgs --noheadings -o vg_uuid "$vg" | tr -d ' -')
        puuid=$(lvm_do lvs --noheadings -o lv_uuid "$pool" | tr -d ' -')
        # LVM's own names: VG-POOL-tpool (the pool target), uuid LVM-<vg><lv>-tpool.
        pname="${vg//-/--}-${lv//-/--}-tpool"
        run dmsetup create "$pname" --uuid "LVM-${vguuid}${puuid}-tpool" \
            --table "0 $dsz thin-pool $meta $data $chunk 0 1 read_only" || die "can't load $pool read_only"
        SPIKE_CLOSE+=("dmsetup remove $pname")
        for t in "${THINS[@]}"; do
            [[ ${t%/*} == "$vg" ]] || continue
            tl=${t#*/}
            [[ $(lvm_do lvs --noheadings -o pool_lv "$t" | tr -d ' ') == "$lv" ]] || continue
            tid=$(lvm_do lvs --noheadings -o thin_id "$t" | tr -d ' ')
            tsz=$(lvm_do lvs --noheadings --units s --nosuffix -o lv_size "$t" | tr -d ' ')
            tuuid=$(lvm_do lvs --noheadings -o lv_uuid "$t" | tr -d ' -')
            tname="${vg//-/--}-${tl//-/--}"
            run dmsetup create --readonly "$tname" --uuid "LVM-${vguuid}${tuuid}" \
                --table "0 $tsz thin /dev/mapper/$pname $tid" || die "can't load thin $t"
            SPIKE_CLOSE+=("dmsetup remove $tname")
        done
    done
    run dmsetup mknodes
fi
run dmsetup table
run dmsetup info -c -o name,uuid,attr,open
run lvm_do lvs -a -o vg_name,lv_name,lv_attr,lv_dm_path

step "every LV read-only"
while read -r name; do
    [[ -n $name && $name != "No devices found" ]] || continue
    ro=$(blockdev --getro "/dev/mapper/$name")
    say "/dev/mapper/$name ro=$ro"
    [[ $ro == 1 ]] && continue
    # A thin pool's own devices (VG-POOL, -tpool, _tmeta, _tdata) can't all be
    # read-only (a thin-pool table never is); nothing mounts them, only the thin LVs.
    for pool in "${POOLS[@]}"; do
        pfx="${pool%/*}" pl="${pool#*/}"
        pfx="${pfx//-/--}-${pl//-/--}"
        case $name in "$pfx" | "$pfx-tpool" | "${pfx}_tmeta" | "${pfx}_tdata") say "  (part of thin pool $pool: left read-write)"; continue 2 ;; esac
    done
    die "/dev/mapper/$name isn't read-only"
done < <(dmsetup ls | awk '{ print $1 }')

# ---- the root and its mounts ------------------------------------------------------------
clean_opts() {
    case $1 in
        ext3 | ext4) echo ro,noload ;;
        xfs) echo ro,norecovery ;;
        btrfs) echo ro,rescue=nologreplay ;;
        *) echo ro ;;
    esac
}
# All filesystem devices on the internal disks, through the stack: partitions and LVs.
fs_devs() {
    local d
    for d in "${INTERNAL[@]}"; do
        lsblk -lnpo NAME,TYPE,FSTYPE "/dev/$d" | awk '$3 != "" && $3 != "LVM2_member" && $3 != "swap" { print $1, $3 }'
    done | sort -u
}
# Whether DEV is on an internal disk, through any stack (lsblk -s: its ancestors).
on_internal() {
    local a i
    while read -r a; do
        for i in "${INTERNAL[@]}"; do [[ $a == "$i" ]] && return 0; done
    done < <(lsblk -snlo KNAME,TYPE "$1" | awk '$2 == "disk" { print $1 }')
    return 1
}
PROBE=$RUN/probe
mkdir -p "$PROBE"

step "finding the installed system"
run fs_devs
ROOTS=() RLABEL=()
while read -r p fs; do
    case $fs in ext2 | ext3 | ext4 | xfs | btrfs) ;; *) continue ;; esac
    mount -t "$fs" -o "$(clean_opts "$fs")" "$p" "$PROBE" 2>>"$LOG" || { say "can't mount $p ($fs) to look"; continue; }
    if [[ -f $PROBE/etc/fstab && (-e $PROBE/etc/os-release || -e $PROBE/usr/lib/os-release) ]]; then
        ROOTS+=("$p") RLABEL+=("$(lsblk -no LABEL "$p")")
    fi
    umount "$PROBE"
done < <(fs_devs)
say "roots: ${ROOTS[*]:-none} (labels ${RLABEL[*]:-})"
ROOT='' LABEL='' FSTAB=''
if [[ ${#ROOTS[@]} -eq 1 ]]; then
    ROOT=${ROOTS[0]}
elif [[ ${#ROOTS[@]} -eq 2 && " ${RLABEL[*]} " == *" vos-a "* && " ${RLABEL[*]} " == *" vos-b "* ]]; then
    boot=$(blkid -l -o device -t LABEL=vos-boot) || die "ABRoot: no vos-boot"
    bfs=$(lsblk -no FSTYPE "$boot")
    mount -t "$bfs" -o "$(clean_opts "$bfs")" "$boot" "$PROBE" || die "can't mount $boot"
    cfg=
    for c in "$PROBE/grub/grub.cfg" "$PROBE/boot/grub/grub.cfg"; do [[ -f $c ]] && { cfg=$c; break; }; done
    [[ -n $cfg ]] || { run ls -la "$PROBE" "$PROBE/grub"; umount "$PROBE"; die "ABRoot: no grub.cfg on $boot"; }
    def=$(sed -n 's/^ *set default="\{0,1\}\([0-9]*\).*/\1/p' "$cfg" | head -n 1)
    LABEL=$(awk -v n="${def:-0}" '/^[ \t]*menuentry[ \t]/ { i++ } i == n + 1 && /configfile/ { if (match($0, /vos-[ab]/)) { print substr($0, RSTART, RLENGTH); exit } }' "$cfg")
    [[ -n $LABEL ]] || run grep -nE 'set default|menuentry|configfile' "$cfg"
    umount "$PROBE"
    [[ -n $LABEL ]] || die "ABRoot: can't tell the present root from $boot's grub.cfg"
    for i in "${!ROOTS[@]}"; do [[ ${RLABEL[i]} == "$LABEL" ]] && ROOT=${ROOTS[i]}; done
    say "ABRoot: default=$def, present root $LABEL ($ROOT)"
else
    die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
fi

step "mounting it read-only"
fs=$(lsblk -no FSTYPE "$ROOT")
refuse_dirty "$ROOT" "$fs"
run mount -t "$fs" -o "$(clean_opts "$fs")" "$ROOT" "$SRC" || die "can't mount $ROOT"
FSTAB=$SRC/etc/fstab
if [[ -n $LABEL ]]; then
    var=$(blkid -l -o device -t LABEL=vos-var) || die "ABRoot: no vos-var"
    vfs=$(lsblk -no FSTYPE "$var")
    run mount -t "$vfs" -o "$(clean_opts "$vfs")" "$var" "$SRC/var" || die "can't mount $var at /var"
    [[ -f $SRC/var/lib/abroot/etc/$LABEL/fstab ]] && FSTAB=$SRC/var/lib/abroot/etc/$LABEL/fstab
fi
say "fstab: $FSTAB"
run cat "$FSTAB"
while read -r source target type opts; do
    case $type in
        swap | tmpfs | proc | sysfs | devpts | none | auto | squashfs | nfs* | cifs | efivarfs | debugfs) say "fstab: not mounting $target ($type)"; continue ;;
    esac
    [[ $target != / && $target != none ]] || continue
    [[ -n $LABEL && $target == /var ]] && continue     # ABRoot's /var: mounted above
    [[ $source == /* ]] || die "fstab: can't find the device for $target ($source)"
    real=$(readlink -f "$source")
    [[ -b $real ]] || { say "fstab: not mounting $target ($source isn't a device)"; continue; }
    [[ " ${ROOTS[*]} " != *" $real "* ]] || { say "fstab: not mounting $target (a root: $real)"; continue; }
    on_internal "$real" || die "fstab: $target is on $real, which isn't on an internal disk"
    fs=$(lsblk -no FSTYPE "$real")
    refuse_dirty "$real" "$fs"
    o=$(clean_opts "$fs")
    if [[ $fs == btrfs ]]; then
        sv=$(tr , '\n' <<<"$opts" | grep -E '^subvol(id)?=' | paste -sd,)
        [[ -n $sv ]] && o+=",$sv"
    fi
    [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
    run mount -t "$fs" -o "$o" "$real" "$SRC$target" || die "can't mount $real at $target"
done < <(findmnt -F "$FSTAB" -enro SOURCE,TARGET,FSTYPE,OPTIONS | sort -k2,2)
run findmnt -R -o TARGET,SOURCE,FSTYPE,OPTIONS "$SRC"

step "what isn't mounted (coverage, for S4)"
while read -r p fs; do
    findmnt -rn -S "$p" >/dev/null || say "not mounted by the installed system: $p ($fs)"
done < <(fs_devs)

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
echo "=== layout.json begin"
cat "$RUN/layout.json"
echo
echo "=== layout.json end"
step "done"
