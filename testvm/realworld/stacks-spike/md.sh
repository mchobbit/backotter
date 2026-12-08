# stacks-spike.py --script: md RAID, opened read-only (stick-stacks.md section
# 1, "md", with D2 as amended), with the LVM the md guests keep on it
# (ubuntu26-raid: RAID10 -> ubuntu-vg; rocky10-raid5: RAID1 /boot, RAID5 ->
# rl_rocky10-raid5), then the root mounted read-only by its fstab and
# `bko-holt dump --only-disk` in a chroot of it, as bko-stick-backup does.
#
# md: each array by its superblock UUID, from the internal disks' members
# only, `mdadm --assemble --readonly` with --config=none (the stick's own
# mdadm.conf and homehost play no part); with fewer members than the array's
# raid-devices (a disk left out: --drop-disk) it is assembled degraded with
# --run as well, never --force, and nothing starts a resync or recovery (the
# array is readonly, not read-auto).  A member whose event count is behind the
# others' (stale, kicked) is left out and named.  Before any assembly nothing
# may be assembled already (the stick's udev rules mask incremental assembly).
# Each member's `mdadm --examine` is taken before and after, and must match.
#
# LVM on the arrays: only PVs on our md devices (global_filter, no devices
# file), every LV read-only (activation/read_only_volume_list), no metadata
# backup or archive, no dmeventd monitoring.
#
# Names (MD_RENAME=1, the default): the first pass assembles under the
# superblock's own name; once the root is mounted its mdadm.conf is read, and
# if it names an array otherwise, everything is closed and opened again under
# the installed system's names (as the plan does for LUKS), so the dump sees
# them.  MD_RENAME=0 keeps the first pass's names.
#
# The layout goes to stdout between "=== layout.json begin" and "=== layout.json
# end" (the runner keeps it in script.out).
# shellcheck source=/dev/null
. "$SPIKE_LIB"

MD_RENAME=${MD_RENAME:-1}
LVMC_BASE='devices { use_devicesfile = 0 global_filter = [ "a|^/dev/md|", "r|.*|" ] } backup { backup = 0 archive = 0 } global { use_lvmpolld = 0 event_activation = 0 }'
OPEN_MDS=() OPEN_VGS=() RO_VGS=()

lvmc() {
    local l= v
    for v in "${RO_VGS[@]}"; do l+="${l:+, }\"$v\""; done
    echo "$LVMC_BASE activation { monitoring = 0 read_only_volume_list = [ $l ] }"
}

md_close_all() {
    local i
    for ((i = ${#OPEN_VGS[@]} - 1; i >= 0; i--)); do
        run vgchange -an --devicesfile "" --config "$(lvmc)" "${OPEN_VGS[i]}" || say "can't deactivate ${OPEN_VGS[i]}"
    done
    OPEN_VGS=()
    for ((i = ${#OPEN_MDS[@]} - 1; i >= 0; i--)); do
        run mdadm --stop "${OPEN_MDS[i]}" || say "can't stop ${OPEN_MDS[i]}"
    done
    OPEN_MDS=()
}
SPIKE_CLOSE+=("md_close_all")

# Everything off $SRC, as the EXIT trap does it, so arrays and VGs can close.
unmount_src() {
    unbind
    release_mnt "$SRC"
    findmnt -rn "$SRC" >/dev/null && { umount --recursive "$SRC" || die "can't unmount $SRC"; }
}

# The disks (KNAMEs) a device stands on, through every layer.
disks_under() { lsblk -nslo KNAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }' | sort -u; }
is_internal_stack() {
    local d i ok n=0
    while read -r d; do
        n=$((n + 1)) ok=
        for i in "${INTERNAL[@]}"; do [[ $i == "$d" ]] && ok=1; done
        [[ -n $ok ]] || return 1
    done < <(disks_under "$1")
    [[ $n -gt 0 ]]
}

# Every device on the internal disks, through the stack: NAME FSTYPE.
all_devs() {
    local d
    for d in "${INTERNAL[@]}"; do lsblk -lnpo NAME,FSTYPE "/dev/$d"; done | awk '!seen[$1]++'
}

# --- md ---------------------------------------------------------------------
declare -A M_MEMBERS M_NDEV M_LEVEL M_NAME M_EVENTS
md_scan() {
    local d p fs k v uuid ndev level name events
    M_MEMBERS=() M_NDEV=() M_LEVEL=() M_NAME=() M_EVENTS=()
    for d in "${INTERNAL[@]}"; do
        while read -r p fs; do
            [[ $fs == linux_raid_member ]] || continue
            uuid= ndev= level= name= events=
            while IFS== read -r k v; do
                case $k in
                    MD_UUID) uuid=$v ;; MD_DEVICES) ndev=$v ;; MD_LEVEL) level=$v ;;
                    MD_NAME) name=$v ;; MD_EVENTS) events=$v ;;
                esac
            done < <(mdadm --examine --export "$p" 2>>"$LOG")
            [[ -n $events ]] || events=$(mdadm --examine "$p" 2>/dev/null | awk -F' : ' '/^ +Events/ { print $2 }')
            [[ -n $uuid ]] || { say "md: $p says linux_raid_member but --examine finds no superblock"; continue; }
            M_MEMBERS[$uuid]+="$p=$events "
            M_NDEV[$uuid]=$ndev M_LEVEL[$uuid]=$level M_NAME[$uuid]=$name
        done < <(lsblk -lnpo NAME,FSTYPE "/dev/$d")
    done
    for uuid in "${!M_MEMBERS[@]}"; do
        say "md: array $uuid name ${M_NAME[$uuid]} ${M_LEVEL[$uuid]} raid-devices ${M_NDEV[$uuid]}; members here: ${M_MEMBERS[$uuid]}"
    done
}

examine_all() {     # examine_all FILE: every member's superblock, as mdadm reads it
    local uuid m
    : >"$1"
    for uuid in "${!M_MEMBERS[@]}"; do
        for m in ${M_MEMBERS[$uuid]}; do
            { echo "## ${m%%=*}"; mdadm --examine "${m%%=*}" 2>&1; } >>"$1"
        done
    done
}

# md_open UUID DEVNAME: assemble one array read-only under DEVNAME (/dev/md/X or /dev/mdN).
md_open() {
    local uuid=$1 dev=$2 m p e max=0 members=() stale=() args st
    for m in ${M_MEMBERS[$uuid]}; do
        e=${m#*=}
        ((e > max)) && max=$e
    done
    for m in ${M_MEMBERS[$uuid]}; do
        p=${m%%=*} e=${m#*=}
        if ((e < max)); then stale+=("$p(events $e < $max)"); else members+=("$p"); fi
    done
    [[ ${#stale[@]} -eq 0 ]] || say "md: WARNING $dev: leaving out stale members ${stale[*]}"
    args=(--assemble --readonly --config=none)
    if ((${#members[@]} < ${M_NDEV[$uuid]})); then
        say "md: WARNING $dev (${M_NAME[$uuid]}) is degraded: ${#members[@]} of ${M_NDEV[$uuid]} members (${members[*]}); assembling it read-only with --run (D2)"
        args+=(--run)
    fi
    run mdadm "${args[@]}" "$dev" --uuid="$uuid" "${members[@]}" ||
        die "md: ${M_NAME[$uuid]} ($uuid) won't start read-only from ${members[*]} without --force"
    OPEN_MDS+=("$dev")
    p=$(basename "$(readlink -f "$dev")")
    st=$(cat "/sys/block/$p/md/array_state")
    say "md: $dev is $p: array_state $st, sync_action $(cat "/sys/block/$p/md/sync_action" 2>/dev/null), degraded $(cat "/sys/block/$p/md/degraded" 2>/dev/null), ro $(cat "/sys/block/$p/ro")"
    [[ $st == readonly ]] || die "md: $dev came up $st, not readonly"
}

md_check_idle() {
    local dev p a s
    for dev in "${OPEN_MDS[@]}"; do
        p=$(basename "$(readlink -f "$dev")")
        a=$(cat "/sys/block/$p/md/array_state") s=$(cat "/sys/block/$p/md/sync_action" 2>/dev/null)
        say "md: $dev ($p) now: array_state $a, sync_action ${s:-none}"
        [[ $a == readonly && (${s:-idle} == idle || $s == frozen) ]] || die "md: $dev is $a/$s: something started on it"
    done
    grep -E 'resync|recovery|reshape|check' /proc/mdstat && die "md: /proc/mdstat shows a resync or recovery"
    true
}

# --- LVM --------------------------------------------------------------------
lvm_open() {
    local vg
    RO_VGS=()
    while read -r vg; do
        [[ -n $vg ]] && RO_VGS+=("$vg")
    done < <(pvs --noheadings -o vg_name --devicesfile "" --config "$LVMC_BASE" 2>>"$LOG" | awk 'NF { print $1 }' | sort -u)
    say "lvm: VGs on the arrays: ${RO_VGS[*]:-none}"
    for vg in "${RO_VGS[@]}"; do
        run vgchange -ay --ignoremonitoring --devicesfile "" --config "$(lvmc)" "$vg" || die "lvm: can't activate $vg read-only"
        OPEN_VGS+=("$vg")
    done
    run lvs --devicesfile "" --config "$(lvmc)" -o vg_name,lv_name,lv_attr,devices
    lvs --noheadings --devicesfile "" --config "$(lvmc)" -o lv_attr,vg_name,lv_name | awk '$1 ~ /^-w/ || substr($1, 2, 1) == "w" { bad = 1; print "lvm: NOT read-only:", $2 "/" $3 } END { exit bad }' ||
        die "lvm: an LV came up writable"
}

# --- the installed system ---------------------------------------------------
find_stack_roots() {
    local p fs
    ROOTS=()
    while read -r p fs; do
        case $fs in ext2 | ext3 | ext4 | xfs) ;; *) continue ;; esac
        mount -t "$fs" -o "$(ro_opts "$fs")" "$p" "$SRC" 2>>"$LOG" || continue
        if [[ -f $SRC/etc/fstab && (-e $SRC/etc/os-release || -e $SRC/usr/lib/os-release) ]]; then
            ROOTS+=("$p")
        fi
        umount "$SRC"
    done < <(all_devs)
}

# mount_installed with the stack: a device is internal when every disk under it is.
mount_stack() {
    local root=$1 fs source target type real
    fs=$(lsblk -no FSTYPE "$root")
    refuse_dirty "$root" "$fs"
    run mount -t "$fs" -o "$(ro_opts "$fs")" "$root" "$SRC" || die "can't mount $root"
    while read -r source target type; do
        case $type in
            swap | tmpfs | proc | sysfs | devpts | none | auto | squashfs | nfs* | cifs | efivarfs | debugfs) say "fstab: not mounting $target ($type)"; continue ;;
        esac
        [[ $target != / && $target != none ]] || continue
        [[ $source == /* ]] || die "fstab: can't find the device for $target ($source)"
        real=$(readlink -f "$source")
        [[ -b $real ]] || { say "fstab: not mounting $target ($source isn't a device)"; continue; }
        is_internal_stack "$real" || die "fstab: $target is on $real, which isn't on the internal disks"
        fs=$(lsblk -no FSTYPE "$real")
        refuse_dirty "$real" "$fs"
        [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
        run mount -t "$fs" -o "$(ro_opts "$fs")" "$real" "$SRC$target" || die "can't mount $real at $target"
    done < <(findmnt -F "$SRC/etc/fstab" -enro SOURCE,TARGET,FSTYPE | sort -k2,2)
}

# What the installed system doesn't mount (the plan's coverage rule would stop
# here; the spike only names them).
report_unmounted() {
    local p fs n=0
    while read -r p fs; do
        case $fs in swap | "" | linux_raid_member | LVM2_member) continue ;; esac
        findmnt -rn -S "$p" >/dev/null && continue
        say "coverage: $p ($fs) isn't mounted by the installed system"
        n=$((n + 1))
    done < <(all_devs)
    say "coverage: $n filesystem(s) on the internal disks not mounted"
}

# The installed system's own md names: "UUID /dev/NAME" for each ARRAY line.
conf_names() {
    local f
    for f in "$SRC/etc/mdadm/mdadm.conf" "$SRC/etc/mdadm.conf"; do
        [[ -f $f ]] || continue
        say "md: the installed system's $(basename "$f"):" >&2
        grep -E '^(ARRAY|HOMEHOST|DEVICE|AUTO|MAILADDR)' "$f" | sed 's/^/  /' >&2
        awk '$1 == "ARRAY" { dev = $2; for (i = 3; i <= NF; i++) if ($i ~ /^UUID=/) { u = substr($i, 6); print u, dev } }' "$f"
        return 0
    done
    say "md: the installed system has no mdadm.conf" >&2
}

# mdadm --examine's UUID is aa:bb:cc:dd form, --export's the same; conf the same.
declare -A DEVNAME
open_all() {
    local uuid
    for uuid in "${!M_MEMBERS[@]}"; do
        md_open "$uuid" "${DEVNAME[$uuid]:-/dev/md/bko-${M_NAME[$uuid]##*:}}"
    done
    run cat /proc/mdstat
    lvm_open
}

mount_all() {
    find_stack_roots
    [[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
    say "root: ${ROOTS[0]}"
    mount_stack "${ROOTS[0]}"
    run findmnt -R "$SRC"
}

# --- the run ----------------------------------------------------------------
step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
for d in "${INTERNAL[@]}"; do say "disk $d serial $(cat "/sys/block/$d/device/serial" 2>/dev/null | tr -d ' ')"; done
say "dropped: ${SPIKE_DROPPED:-none}"

step "checking the stick assembled nothing"
run cat /proc/mdstat
grep -q '^md' /proc/mdstat && die "the stick assembled an array by itself: $(grep '^md' /proc/mdstat | tr '\n' ' ')"
[[ -z $(dmsetup ls --target linear 2>/dev/null | grep -v 'No devices') ]] || die "the stick activated LVs by itself: $(dmsetup ls)"

step "md: the members"
md_scan
[[ ${#M_MEMBERS[@]} -ge 1 ]] || die "no md members on the internal disks"
examine_all "$RUN/examine-before.txt"

step "opening, read-only"
open_all
sleep 5
md_check_idle

step "finding the installed system"
mount_all

if [[ $MD_RENAME == 1 ]]; then
    step "md: the installed system's names"
    rename=
    while read -r u n; do
        [[ -n $u ]] || continue
        if [[ -z ${M_MEMBERS[$u]+x} ]]; then say "md: mdadm.conf names $n ($u), which isn't on these disks"; continue; fi
        DEVNAME[$u]=$n
        cur=
        for m in "${OPEN_MDS[@]}"; do
            [[ $(mdadm --detail --export "$m" 2>/dev/null | sed -n 's/^MD_UUID=//p') == "$u" ]] && cur=$m
        done
        say "md: $u: opened as $cur, the installed system calls it $n"
        [[ $cur == "$n" ]] || rename=1
    done < <(conf_names)
    if [[ -n $rename ]]; then
        say "md: closing and opening again under the installed system's names"
        unmount_src
        md_close_all
        open_all
        sleep 2
        md_check_idle
        mount_all
    fi
fi

step "the stick's own md services"
say "stick mdadm.conf: $(grep -hvE '^\s*(#|$)' /etc/mdadm/mdadm.conf /etc/mdadm.conf 2>/dev/null | tr '\n' ';')"
say "mdmonitor: $(systemctl is-active mdmonitor.service 2>&1); md timers: $(systemctl list-timers --all --no-legend 2>/dev/null | grep -oE 'md(check|monitor)[^ ]*' | tr '\n' ' ')"
say "kernel command line: $(cat /proc/cmdline)"

step "coverage"
report_unmounted
say "installed system: hostname $(cat "$SRC/etc/hostname" 2>/dev/null), machine-id $(cat "$SRC/etc/machine-id" 2>/dev/null)"

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || { tail -n 20 "$LOG"; die "$DUMP_WHY"; }
spike_dump_summary "$RUN/layout.json"
echo "=== layout.json begin"
cat "$RUN/layout.json"
echo
echo "=== layout.json end"
md_check_idle

step "closing"
unmount_src
md_close_all
run cat /proc/mdstat
examine_all "$RUN/examine-after.txt"
if cmp -s "$RUN/examine-before.txt" "$RUN/examine-after.txt"; then
    say "md: every member's superblock reads the same as before (events, state, bitmap)"
else
    diff "$RUN/examine-before.txt" "$RUN/examine-after.txt"
    die "md: a superblock changed"
fi
grep -E '^##|Events|Array State|Internal Bitmap|Update Time' "$RUN/examine-after.txt"
step "done"
