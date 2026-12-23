# stacks-spike.py --script: the btrfs layer (docs/design/stick-stacks.md section 1),
# read-only, then `bko-holt dump --only-disk` in a chroot of the opened root.
#
# Open:
#   1. btrfs device scan --forget (drops what udev registered, the stick's own
#      included), then `btrfs device scan DEV` of the internal disks' btrfs
#      devices only.
#   2. D3: each member's superblock, read-only (btrfs inspect-internal
#      dump-super): log_root != 0 is a log tree that needs replaying: stop.
#   3. Each filesystem's top level (subvolid=5) mounted ro,rescue=nologreplay at
#      $RUN/top-<UUID>, privately; the installed system is the default
#      subvolume when it has /etc/fstab and an os-release, else the one
#      subvolume that has them and isn't a snapshot (no parent UUID).
#   4. Mounts by the installed system's fstab, a btrfs line with its own
#      options (subvol=, subvolid=, compress=...) less those that write or
#      don't apply read-only, plus ro,rescue=nologreplay; other filesystems as v1
#      (ro_opts).  "/" is checked to be the subvolume step 3 found.
#   5. Coverage: every internal filesystem mounted; D8: subvolumes that are
#      neither mounted nor inside a mounted one are named, not backed up.
# Close (lib.sh's EXIT trap, after $SRC is unmounted): the top-level mounts
# unmounted, then btrfs device scan --forget.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

TOPS=()

# btrfs_opts OPTIONS: fstab's options for a btrfs line, less those that write,
# repair, or only matter read-write, plus ro,rescue=nologreplay (the stick's kernel 7.3 has dropped the bare
# nologreplay: "btrfs: Unknown parameter 'nologreplay'").
btrfs_opts() {
    local o out=() IFS=,
    for o in $1; do
        case $o in
            rw | ro | defaults | auto | noauto | nofail | user | users | nouser | owner | group | _netdev | x-* | comment=*) ;;
            clear_cache | rescan_uuid_tree | space_cache | space_cache=* | nospace_cache | autodefrag | noautodefrag | commit=* | flushoncommit | noflushoncommit | skip_balance | discard | discard=* | nodiscard | usebackuproot | recovery | rescue=* | nologreplay | degraded | enospc_debug | fatal_errors=* | check_int* | ssd_spread) ;;
            *) out+=("$o") ;;
        esac
    done
    out+=(ro rescue=nologreplay)
    echo "${out[*]}"
}

# The member devices of the internal disks' btrfs filesystems: "DEV UUID".
btrfs_members() {
    local d p fs
    for d in "${INTERNAL[@]}"; do
        fs=$(lsblk -dno FSTYPE "/dev/$d")
        [[ $fs == btrfs ]] && echo "/dev/$d $(lsblk -dno UUID "/dev/$d")"
        while read -r p fs; do
            [[ $fs == btrfs ]] && echo "$p $(lsblk -dno UUID "$p")"
        done < <(parts_of "$d")
    done
}

# A whole-disk filesystem has no PKNAME; its disk is itself.
is_internal() {
    local name parent i
    name=$(lsblk -dno NAME "$1" 2>/dev/null)
    parent=$(lsblk -no PKNAME "$1" 2>/dev/null | head -n 1)
    for i in "${INTERNAL[@]}"; do [[ $i == "$parent" || $i == "$name" ]] && return 0; done
    return 1
}

step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
for d in "${INTERNAL[@]}"; do
    whole=$(lsblk -dno FSTYPE "/dev/$d")
    [[ -z $whole || $whole == btrfs ]] || die "/dev/$d holds $whole on the whole disk"
    while read -r p fs; do
        case $fs in ext2 | ext3 | ext4 | xfs | vfat | swap | btrfs | "") ;; *) die "$p holds $fs, which this script doesn't handle" ;; esac
    done < <(parts_of "$d")
done
mapfile -t MEMBERS < <(btrfs_members)
[[ ${#MEMBERS[@]} -ge 1 ]] || die "no btrfs on the internal disks"
say "btrfs members: ${MEMBERS[*]}"

step "btrfs: registering the internal devices only"
run btrfs filesystem show
must btrfs device scan --forget
SPIKE_CLOSE+=("btrfs device scan --forget")
for m in "${MEMBERS[@]}"; do must btrfs device scan "${m%% *}"; done
run btrfs filesystem show

step "btrfs: superblocks (D3: a log tree stops the run)"
for m in "${MEMBERS[@]}"; do
    dev=${m%% *}
    sb=$(btrfs inspect-internal dump-super "$dev") || die "can't read $dev's superblock"
    lr=$(awk '$1 == "log_root" { print $2 }' <<<"$sb")
    say "$dev: $(awk '$1 ~ /^(fsid|label|generation|log_root|log_root_level|num_devices|flags|compat_ro_flags|incompat_flags)$/ { printf "%s=%s ", $1, $2 }' <<<"$sb")"
    [[ -n $lr ]] || die "$dev: dump-super shows no log_root"
    [[ $lr == 0 ]] || die "$dev's btrfs has a log tree to replay (log_root $lr): it wasn't shut down cleanly; boot the installed system and shut it down properly first"
done

step "btrfs: subvolumes and the installed system"
ROOT_DEV= ROOT_UUID= ROOT_PATH= ROOT_ID= ROOTS=()
declare -A SUBVOLS=()   # UUID -> "ID PATH" lines
for u in $(printf '%s\n' "${MEMBERS[@]}" | awk '{ print $2 }' | sort -u); do
    dev=$(printf '%s\n' "${MEMBERS[@]}" | awk -v u="$u" '$2 == u { print $1; exit }')
    top=$RUN/top-$u
    mkdir -p "$top"
    run mount -t btrfs -o ro,rescue=nologreplay,subvolid=5 "$dev" "$top" || die "can't mount $dev's top level read-only"
    TOPS+=("$top")
    SPIKE_CLOSE+=("! findmnt -rn $top >/dev/null || umount $top")
    def=$(btrfs subvolume get-default "$top" | awk '{ print $2 }')
    run btrfs subvolume get-default "$top"
    run btrfs subvolume list -p -q -u "$top"
    SUBVOLS[$u]=$(btrfs subvolume list "$top" | awk '{ id = $2; sub(/^.* path /, ""); print id, $0 }')
    # The default subvolume first, then every subvolume that isn't a snapshot.
    cands=()
    if [[ $def == 5 ]]; then cands+=("5 ."); else cands+=("$def $(btrfs subvolume list "$top" | awk -v d="$def" '$2 == d { sub(/^.* path /, ""); print }')"); fi
    def_is_root=
    for c in "${cands[@]}"; do
        p=${c#* }
        [[ -f $top/$p/etc/fstab && (-e $top/$p/etc/os-release || -e $top/$p/usr/lib/os-release) ]] && def_is_root=$c
    done
    if [[ -n $def_is_root ]]; then
        say "$dev ($u): the default subvolume ${def_is_root#* } (id $def) is an installed system"
        ROOTS+=("$dev $u $def_is_root")
    else
        while read -r id puuid p; do
            [[ $puuid == - ]] || continue
            [[ -f $top/$p/etc/fstab && (-e $top/$p/etc/os-release || -e $top/$p/usr/lib/os-release) ]] || continue
            say "$dev ($u): subvolume $p (id $id) is an installed system"
            ROOTS+=("$dev $u $id $p")
        done < <(btrfs subvolume list -q "$top" | awk '{ id = $2; pu = $(NF - 2); sub(/^.* path /, ""); print id, pu, $0 }')
    fi
done
[[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
read -r ROOT_DEV ROOT_UUID ROOT_ID ROOT_PATH <<<"${ROOTS[0]}"
say "installed system: $ROOT_DEV ($ROOT_UUID) subvolume $ROOT_PATH, id $ROOT_ID"
FSTAB=$RUN/top-$ROOT_UUID/$ROOT_PATH/etc/fstab
run grep -v '^[[:space:]]*#' "$FSTAB"

step "mounting the installed system by its fstab"
root_line=$(findmnt -F "$FSTAB" -enro SOURCE,TARGET,FSTYPE,OPTIONS | awk '$2 == "/"')
[[ -n $root_line ]] || die "fstab has no / line"
read -r rsrc _ rtype ropts <<<"$root_line"
[[ $rtype == btrfs ]] || die "fstab's / is $rtype, not the btrfs it was found on"
opts=$(btrfs_opts "$ropts")
run mount -t btrfs -o "$opts" "$ROOT_DEV" "$SRC" || die "can't mount / ($opts)"
got=$(btrfs inspect-internal rootid "$SRC")
if [[ $got != "$ROOT_ID" ]]; then
    say "fstab's / options ($ropts) mount subvolume id $got, not $ROOT_ID; mounting by subvolid=$ROOT_ID"
    umount "$SRC"
    run mount -t btrfs -o "$opts,subvolid=$ROOT_ID" "$ROOT_DEV" "$SRC" || die "can't mount / by subvolid"
fi
while read -r source target type options; do
    case $type in
        swap | tmpfs | proc | sysfs | devpts | none | auto | squashfs | nfs* | cifs | efivarfs | debugfs) say "fstab: not mounting $target ($type)"; continue ;;
    esac
    [[ $target != / && $target != none ]] || continue
    [[ $source == /* ]] || die "fstab: can't find the device for $target ($source)"
    real=$(readlink -f "$source")
    [[ -b $real ]] || { say "fstab: not mounting $target ($source isn't a device)"; continue; }
    is_internal "$real" || die "fstab: $target is on $real, which isn't an internal disk"
    fs=$(lsblk -dno FSTYPE "$real")
    [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
    if [[ $fs == btrfs ]]; then
        o=$(btrfs_opts "$options")
    else
        refuse_dirty "$real" "$fs"
        o=$(ro_opts "$fs")
    fi
    run mount -t "$fs" -o "$o" "$real" "$SRC$target" || die "can't mount $real at $target ($o)"
done < <(findmnt -F "$FSTAB" -enro SOURCE,TARGET,FSTYPE,OPTIONS | sort -k2,2)
run findmnt -R -o TARGET,SOURCE,FSTYPE,FSROOT,OPTIONS "$SRC"

step "coverage and D8"
for d in "${INTERNAL[@]}"; do
    while read -r p fs; do
        case $fs in swap | "") continue ;; esac
        findmnt -rn -S "$p" >/dev/null || die "$p ($fs) isn't mounted by the installed system"
    done < <(parts_of "$d"; [[ $(lsblk -dno FSTYPE "/dev/$d") == btrfs ]] && echo "/dev/$d btrfs")
done
for u in "${!SUBVOLS[@]}"; do
    dev=$(printf '%s\n' "${MEMBERS[@]}" | awk -v u="$u" '$2 == u { print $1; exit }')
    # The subvolumes mounted from this filesystem (FSROOT, without the leading /).
    mapfile -t mounted < <(findmnt -R -rn -t btrfs -o FSROOT,SOURCE "$SRC" | while read -r r s; do
        [[ $(lsblk -dno UUID "${s%%[*}" 2>/dev/null) == "$u" ]] && echo "${r#/}"; done)
    say "$u: mounted subvolumes: ${mounted[*]/#/\/}"
    while read -r id p; do
        how=unmounted
        for m in "${mounted[@]}"; do
            if [[ $p == "$m" ]]; then how=mounted; break; fi
            if [[ -z $m || $p == "$m"/* ]]; then how="inside ${m:-<top>}"; fi
        done
        case $how in
            mounted) ;;
            unmounted)
                # What it holds of its own: find -xdev stops at a nested subvolume (its own st_dev).
                own=$(find "$RUN/top-$u/$p" -xdev -mindepth 1 \( -type d -printf d -o -printf f \) 2>/dev/null)
                nd=${own//f/} nf=${own//d/}
                say "D8: subvolume $p (id $id) is neither mounted nor inside one that is: not backed up (it holds ${#nf} files and ${#nd} directories of its own, nested subvolumes' tops counted as directories)" ;;
            *) say "nested: subvolume $p (id $id) is $how (a separate subvolume in the tree)" ;;
        esac
    done <<<"${SUBVOLS[$u]}"
done
# The top levels were for finding the root; the dump needs only $SRC.
for t in "${TOPS[@]}"; do release_mnt "$t"; must umount "$t"; done

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
echo "---- layout.json ----"
python3 - "$RUN/layout.json" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
print(json.dumps(d, indent=1, sort_keys=True))
EOF
echo "---- end layout.json ----"
dmesg | grep -i btrfs | tail -n 40
step "done"
