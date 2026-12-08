# stacks-spike.py --script: the whole stack, read-only, as section 1 of
# docs/design/stick-stacks.md opens it: md RAID (mdadm --assemble --readonly
# --run, by superblock UUID, internal members only, never --force), LUKS
# (cryptsetup open --readonly), LVM (vgchange -ay with no devices file, only
# the opened PVs, every LV read-only, metadata read-only, no archive or
# backup, no monitoring), then the filesystems read-only (ext: ro,noload after
# the needs_recovery check; XFS: ro,norecovery after a clean-log check; vfat:
# ro).  Built for debian13-stack (two disks: md0 /boot, md1 -> LUKS2
# md1_crypt -> VG debian13-stack-vg: root ext4, srv XFS, swap_1), written for
# any md/LUKS/LVM mix.
#
# Two passes, as the plan's naming wants:
#   1. open under neutral names (md: /dev/md/bko-<uuid8>, LUKS: luks-<UUID>),
#      find the one installed system, read its /etc/crypttab and mdadm.conf;
#   2. if a name differs from what they say, close it all (reverse order)
#      and open again under the installed system's names (mdadm.conf's ARRAY
#      device, crypttab's mapping name), then mount by its fstab, check that
#      every filesystem through the stack is mounted, and run
#      `bko-holt dump --only-disk` in a chroot of the root.
# lib.sh's EXIT trap unmounts and then closes in reverse (vgchange -an,
# cryptsetup close, mdadm --stop).  With --drop-disk (SPIKE_DROPPED), each
# array is assembled degraded (D2) from the members there are, with a warning,
# and an fstab line whose device was on the missing disk is skipped with a
# warning (nofail or not).
# The dump's JSON is printed between "=== layout.json begin/end" lines.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

# lvm_cfg [VG]: no metadata writes, no lvmlockd or event activation, no
# dmeventd monitoring, no archive or backup; VG's LVs activated read-only.
lvm_cfg() {
    printf 'global { metadata_read_only = 1 use_lvmlockd = 0 event_activation = 0 } activation { monitoring = 0 read_only_volume_list = [ "%s" ] } backup { backup = 0 archive = 0 }' "${1:-none-at-all}"
}
declare -A MD_NAME_FOR LUKS_NAME_FOR   # by normalised UUID: the installed system's names (pass 2)
OPENED_MD=() OPENED_LUKS=() OPENED_VG=() DEGRADED=

norm_uuid() { tr -d ':-' <<<"$1" | tr 'A-F' 'a-f'; }

# Every block device on the internal disks and above them (md, dm), once:
# NAME TYPE FSTYPE, holders after what they sit on.
stack_devs() {
    local d args=()
    for d in "${INTERNAL[@]}"; do args+=("/dev/$d"); done
    lsblk -lnpo NAME,TYPE,FSTYPE "${args[@]}" | awk '!seen[$1]++ { print $1, $2, ($3 == "" ? "-" : $3) }'
}

# is_on_internal DEV: every disk under DEV is an internal one.
is_on_internal() {
    local name type ok=1 i found
    while read -r name type; do
        [[ $type == disk ]] || continue
        found=
        for i in "${INTERNAL[@]}"; do [[ /dev/$i == "$name" ]] && found=1; done
        [[ -n $found ]] || ok=0
    done < <(lsblk -snlpo NAME,TYPE "$1")
    [[ $ok == 1 ]]
}

# --- md ---------------------------------------------------------------------------
open_md() {
    local p type fs uuid name level devs want have a
    declare -A members=() mdname=() mdlevel=() mddevs=()
    while read -r p type fs; do
        [[ $type == part || $type == disk ]] && [[ $fs == linux_raid_member ]] || continue
        local MD_UUID= MD_NAME= MD_LEVEL= MD_DEVICES= MD_EVENTS=
        eval "$(mdadm --examine --export "$p" | grep -E '^MD_(UUID|NAME|LEVEL|DEVICES|EVENTS)=[A-Za-z0-9:._-]*$')"
        uuid=$(norm_uuid "$MD_UUID")
        members[$uuid]+=" $p" mdname[$uuid]=${MD_NAME:-?} mdlevel[$uuid]=${MD_LEVEL:-?} mddevs[$uuid]=${MD_DEVICES:-?}
        say "md member $p: array $MD_UUID name ${MD_NAME:-?} $MD_LEVEL, $MD_DEVICES devices, events ${MD_EVENTS:-?}"
    done < <(stack_devs)
    for uuid in "${!members[@]}"; do
        name=${MD_NAME_FOR[$uuid]:-/dev/md/bko-${uuid:0:8}}
        # shellcheck disable=SC2086
        set -- ${members[$uuid]}
        have=$# want=${mddevs[$uuid]}
        [[ $have -lt $want && " $DEGRADED " != *" ${mdname[$uuid]} "* ]] && DEGRADED+=" ${mdname[$uuid]}"
        [[ $have -lt $want ]] && say "WARNING: array ${mdname[$uuid]} (${mdlevel[$uuid]}) is degraded: $have of $want members here ($*); assembling it read-only from those (D2)"
        must mdadm --assemble --readonly --run --config=none "$name" --uuid="$uuid" "$@"
        SPIKE_CLOSE+=("mdadm --stop $name")
        OPENED_MD+=("$name")
        a=$(basename "$(readlink -f "$name")")
        say "$name is $a: array_state $(cat "/sys/block/$a/md/array_state"), sync_action $(cat "/sys/block/$a/md/sync_action" 2>/dev/null || echo -), degraded $(cat "/sys/block/$a/md/degraded" 2>/dev/null || echo -), ro $(cat "/sys/block/$a/ro")"
        [[ $(cat "/sys/block/$a/md/array_state") == readonly ]] || die "$name isn't readonly after assembly"
    done
    udevadm settle
}

# --- LUKS -------------------------------------------------------------------------
open_luks() {
    local p type fs uuid name key
    while read -r p type fs; do
        [[ $fs == crypto_LUKS ]] || continue
        uuid=$(cryptsetup luksUUID "$p")
        say "LUKS $p: version $(cryptsetup luksDump "$p" | awk '/^Version:/ { print $2 }'), UUID $uuid, keyslots: $(cryptsetup luksDump "$p" | awk '/^Keyslots:/ { k = 1; next } /^Tokens:/ { k = 0 } k && /^  [0-9]+: / { printf "%s ", $0 }'), tokens: $(cryptsetup luksDump "$p" | awk '/^Tokens:/ { t = 1; next } /^Digests:/ { t = 0 } t && /^  [0-9]+: / { printf "%s ", $0 }')"
        name=${LUKS_NAME_FOR[$(norm_uuid "$uuid")]:-luks-$uuid}
        key=$(spike_key console-passphrase luks-passphrase luks-keyfile) || die "no key file for $p"
        must cryptsetup open --readonly --key-file "$key" "$p" "$name"
        SPIKE_CLOSE+=("cryptsetup close $name")
        OPENED_LUKS+=("$name")
        say "/dev/mapper/$name: ro $(blockdev --getro "/dev/mapper/$name"), $(dmsetup info -c --noheadings -o name,attr "$name")"
    done < <(stack_devs)
    udevadm settle
}

# --- LVM --------------------------------------------------------------------------
open_lvm() {
    local p type fs devs=() vg vgs=() cfg
    while read -r p type fs; do
        [[ $fs == LVM2_member ]] && devs+=(--devices "$p")
    done < <(stack_devs)
    [[ ${#devs[@]} -gt 0 ]] || return 0
    mapfile -t vgs < <(pvs --devicesfile "" --config "$(lvm_cfg)" "${devs[@]}" --noheadings -o vg_name 2>>"$LOG" | awk 'NF { print $1 }' | sort -u)
    for vg in "${vgs[@]}"; do
        # read_only_volume_list takes a VG name for all of its LVs.
        cfg=$(lvm_cfg "$vg")
        must vgchange -ay --devicesfile "" --config "$cfg" "${devs[@]}" "$vg"
        SPIKE_CLOSE+=("vgchange -an --devicesfile '' --config '$cfg' ${devs[*]} $vg")
        OPENED_VG+=("$vg")
        run lvs --devicesfile "" --config "$cfg" "${devs[@]}" -o vg_name,lv_name,lv_attr,lv_size "$vg"
    done
    udevadm settle
}

open_all() {
    step "opening md arrays (pass $1)"
    open_md
    step "opening LUKS volumes (pass $1)"
    open_luks
    step "activating LVM (pass $1)"
    open_lvm
    run lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,MOUNTPOINTS
}

close_all() {
    local i
    unbind
    release_mnt "$SRC"
    findmnt -rn "$SRC" >/dev/null && { umount --recursive "$SRC" || die "can't unmount $SRC"; }
    for ((i = ${#SPIKE_CLOSE[@]} - 1; i >= 0; i--)); do
        say "close: ${SPIKE_CLOSE[i]}"
        eval "${SPIKE_CLOSE[i]}" 2>&1 | tee -a "$LOG"
        [[ ${PIPESTATUS[0]} == 0 ]] || die "close failed: ${SPIKE_CLOSE[i]}"
    done
    SPIKE_CLOSE=() OPENED_MD=() OPENED_LUKS=() OPENED_VG=() DEGRADED=
    udevadm settle
}

# --- the installed system ----------------------------------------------------------
fs_opts() { ro_opts "$1"; }

refuse_dirty_any() {    # refuse_dirty_any DEV FS
    refuse_dirty "$1" "$2"
    if [[ $2 == xfs ]]; then
        local s
        s=$(xfs_logprint -t "$1" 2>/dev/null | grep -m1 -o 'state: <[A-Z]*>')
        say "$1: XFS log ${s:-state unknown}"
        [[ $s != *DIRTY* ]] || die "$1's XFS log needs replaying; boot the installed system and shut it down properly first"
    fi
}

find_roots_stack() {
    local p type fs
    ROOTS=()
    while read -r p type fs; do
        case $fs in ext2 | ext3 | ext4 | xfs) ;; *) continue ;; esac
        mount -t "$fs" -o "$(fs_opts "$fs")" "$p" "$SRC" 2>>"$LOG" || continue
        [[ -f $SRC/etc/fstab && (-e $SRC/etc/os-release || -e $SRC/usr/lib/os-release) ]] && ROOTS+=("$p")
        umount "$SRC"
    done < <(stack_devs)
    say "installed systems: ${ROOTS[*]:-none}"
}

mount_root_only() {
    local fs
    fs=$(lsblk -no FSTYPE "$1")
    refuse_dirty_any "$1" "$fs"
    must mount -t "$fs" -o "$(fs_opts "$fs")" "$1" "$SRC"
}

mount_installed_stack() {
    local source target type opts real fs
    mount_root_only "$1"
    # SOURCE last: findmnt -e leaves it empty for a tag that resolves to
    # nothing (a nofail disk that isn't here), and read would shift the rest.
    while read -r target type opts source; do
        case $type in
            swap | tmpfs | proc | sysfs | devpts | none | auto | squashfs | nfs* | cifs | efivarfs | debugfs) say "fstab: not mounting $target ($type)"; continue ;;
        esac
        [[ $target != / && $target != none ]] || continue
        if [[ $source != /* ]] || ! real=$(readlink -f "$source") || [[ ! -b $real ]]; then
            [[ ,$opts, == *,nofail,* ]] && { say "fstab: $target ($source) isn't here; nofail, so not mounted"; continue; }
            # A degraded machine (D2) may have lost the disk a plain
            # partition was on too (the first disk's ESP): a warning, not a
            # stop, when an array here is degraded.  An open question for S4.
            [[ -n $DEGRADED ]] && { say "WARNING: fstab: $target ($source) isn't here, and the machine is degraded ($DEGRADED): not mounted, not backed up"; continue; }
            die "fstab: can't find the device for $target ($source)"
        fi
        is_on_internal "$real" || die "fstab: $target is on $real, which isn't on an internal disk"
        fs=$(lsblk -no FSTYPE "$real")
        refuse_dirty_any "$real" "$fs"
        [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
        run mount -t "$fs" -o "$(fs_opts "$fs")" "$real" "$SRC$target" || die "can't mount $real at $target"
    done < <(findmnt -F "$SRC/etc/fstab" -enro TARGET,FSTYPE,OPTIONS,SOURCE | sort -k1,1)
}

# Every filesystem through the stack is mounted (swap, and the layers' own
# member types, aside).
refuse_unmounted_stack() {
    local p type fs
    while read -r p type fs; do
        case $fs in - | swap | linux_raid_member | crypto_LUKS | LVM2_member) continue ;; esac
        findmnt -rn -S "$p" >/dev/null || die "$p ($fs) isn't mounted by the installed system, so it wouldn't be backed up"
    done < <(stack_devs)
}

# The installed system's names: mdadm.conf's ARRAY devices and crypttab's
# mappings, by UUID.  Sets MD_NAME_FOR and LUKS_NAME_FOR; says which differ.
read_names() {
    local conf line dev uuid name src p type fs u differ=0 n
    for conf in "$SRC/etc/mdadm/mdadm.conf" "$SRC/etc/mdadm.conf"; do
        [[ -f $conf ]] || continue
        say "mdadm.conf: ${conf#"$SRC"}"
        while read -r line; do
            dev=$(awk '{ print $2 }' <<<"$line")
            uuid=$(grep -o 'UUID=[0-9a-fA-F:.-]*' <<<"$line" | head -n 1 | cut -d= -f2)
            [[ -n $uuid && $dev == /dev/* ]] || continue
            MD_NAME_FOR[$(norm_uuid "$uuid")]=$dev
            say "  ARRAY $dev UUID $uuid"
        done < <(grep -E '^ARRAY ' "$conf")
        break
    done
    if [[ -f $SRC/etc/crypttab ]]; then
        while read -r name src _; do
            [[ -n $name && $name != \#* ]] || continue
            u=
            case $src in
                UUID=*) u=${src#UUID=} ;;
                /dev/disk/by-uuid/*) u=${src#/dev/disk/by-uuid/} ;;
                *)  # a device path or another tag: the LUKS device it names, if open here
                    p=$(blkid -l -o device -t "$src" 2>/dev/null || readlink -f "$src" 2>/dev/null)
                    [[ -b $p ]] && u=$(cryptsetup luksUUID "$p" 2>/dev/null) ;;
            esac
            [[ -n $u ]] || { say "crypttab: $name ($src): no LUKS volume here"; continue; }
            LUKS_NAME_FOR[$(norm_uuid "$u")]=$name
            say "crypttab: $name is LUKS UUID $u"
        done < <(grep -vE '^\s*(#|$)' "$SRC/etc/crypttab")
    fi
    # Which of what is open differs?
    for n in "${OPENED_MD[@]}"; do
        u=$(norm_uuid "$(mdadm --detail --export "$n" | sed -n 's/^MD_UUID=//p')")
        [[ ${MD_NAME_FOR[$u]:-} == "$n" ]] || { say "md $n: the installed system calls it ${MD_NAME_FOR[$u]:-(not in mdadm.conf)}"; differ=1; }
    done
    for n in "${OPENED_LUKS[@]}"; do
        u=$(norm_uuid "$(cryptsetup status "$n" | awk '$1 == "device:" { print $2 }' | xargs cryptsetup luksUUID)")
        [[ ${LUKS_NAME_FOR[$u]:-} == "$n" ]] || { say "LUKS $n: the installed system calls it ${LUKS_NAME_FOR[$u]:-(not in crypttab)}"; differ=1; }
    done
    return $differ
}

# === the run ========================================================================
step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
for d in "${INTERNAL[@]}"; do say "/dev/$d: serial $(cat "/sys/block/$d/device/serial" 2>/dev/null | xargs)"; done
[[ -z ${SPIKE_DROPPED:-} ]] || say "dropped from the VM: disk(s) $SPIKE_DROPPED"
for t in mdadm cryptsetup vgchange xfs_logprint dumpe2fs; do command -v "$t" >/dev/null || die "no $t on the stick"; done
say "tools: $(mdadm --version 2>&1 | head -n 1); $(cryptsetup --version); $(lvm version | awk '/LVM version/ { print "LVM", $3 }')"

open_all 1
step "finding the installed system (pass 1)"
find_roots_stack
[[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
mount_root_only "${ROOTS[0]}"
if read_names; then
    say "every open name is the installed system's own; no second pass"
else
    step "closing to reopen under the installed system's names"
    close_all
    open_all 2
    read_names || die "names still differ after the second pass"
fi

step "mounting the installed system"
findmnt -rn "$SRC" >/dev/null && umount "$SRC"
find_roots_stack
[[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
mount_installed_stack "${ROOTS[0]}"
run findmnt -R -o TARGET,SOURCE,FSTYPE,OPTIONS "$SRC"
refuse_unmounted_stack

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
echo "=== layout.json begin"
cat "$RUN/layout.json"
echo
echo "=== layout.json end"
step "done; closing (EXIT trap)"
