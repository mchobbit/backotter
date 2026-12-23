# stacks-spike.py --script: the LUKS layer (docs/design/stick-stacks.md
# section 1), for ubuntu26-luks and alpine324-luks (LUKS2, LVM in it) and
# debian13-hostile (LUKS1, ext4 / in it):
#   1. every LUKS volume on the internal disks (whole disk or partition): the
#      sha256 of its header region (the first HDR_MIB MiB, read O_DIRECT)
#      before anything, then its version, keyslots and tokens (what opens it:
#      a volume only a TPM2, FIDO2, PKCS#11 or clevis token opens is named,
#      D5), the header hashed again;
#   2. `cryptsetup open --readonly` with the guest's key files (the last one
#      that worked tried first), as luks-<UUID>; the LVM in it activated with
#      every LV read-only, no metadata writes, no archive or backup;
#   3. the one installed system found and its root mounted alone, read-only;
#      the name the installed system gives each volume read: /etc/crypttab,
#      else its kernel command line (rd.luks.name=, luks.name=, cryptdm= with
#      cryptroot=, cryptdevice=), else luks-<UUID> stays (dracut's own name);
#   4. root unmounted, VGs deactivated, each volume closed and opened again
#      under that name, VGs activated again, the installed system mounted by
#      its own fstab (ro; ext3/4 noload, XFS norecovery; on any internal
#      device through the stack);
#   5. every filesystem on the stack mounted, else stop (as v1);
#   6. `bko-holt dump --only-disk` in a chroot of it (chroot_dump), printed
#      between "=== layout.json begin" and "=== layout.json end";
#   7. at exit (lib.sh's trap): unmount, VGs off, volumes closed, and the
#      headers hashed a last time: "header ... CHANGED" says which step
#      wrote, the runner's whole-disk hashes say whether anything did.
# Before anything, the internal disks are made read-only (blockdev --setro):
# see "The kernel refuses" below.  Headers are hashed after each step: before, after luksDump, after the first
# open, after the reopen and the dump, after the close.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

HDR_MIB=32
KEYS=(console-passphrase luks-passphrase luks-keyfile zfs-passphrase)
LVMCFG='global { metadata_read_only = 1 use_lvmlockd = 0 event_activation = 0 } backup { backup = 0 archive = 0 }'
LUKS_DEVS=()            # /dev/... of each LUKS volume
declare -A L_UUID=() L_NAME=() L_HDR=() L_VER=()
declare -A VG_DEVS=()   # VG -> its PVs (on our mappings)
LAST_KEY=

# hdr_hash DEV: sha256 of DEV's first HDR_MIB MiB, past the page cache.
hdr_hash() { dd if="$1" iflag=direct bs=1M count="$HDR_MIB" status=none | sha256sum | cut -d' ' -f1; }

# hdr_check WHEN: each volume's header hash against the first.
hdr_check() {
    local d h
    for d in "${LUKS_DEVS[@]}"; do
        h=$(hdr_hash "$d")
        if [[ $h == "${L_HDR[$d]}" ]]; then
            say "header $d: same $1"
        else
            say "header $d: CHANGED $1 (${L_HDR[$d]:0:16} -> ${h:0:16})"
        fi
    done
}

# luks_kinds DEV: what opens it.  LUKS2: each keyslot and the tokens bound to
# it; a keyslot bound to a systemd-tpm2, systemd-fido2, systemd-pkcs11 or
# clevis token is the machine's, any other (a passphrase, a key file,
# systemd-recovery's key) can be typed or given.  None of the second kind:
# MACHINE-ONLY (D5 stops there).  LUKS1: no tokens; clevis keeps its pins in
# luksmeta's area between the keyslots and the data ("LUKSMETA" magic).
luks_kinds() {
    local dev=$1 dump ver
    dump=$(cryptsetup luksDump "$dev") || { say "luksDump $dev failed"; return 1; }
    ver=$(awk '/^Version:/ { print $2 }' <<<"$dump")
    if [[ $ver == 1 ]]; then
        local slots meta=no off
        slots=$(awk '/^Key Slot [0-9]+: ENABLED/ { sub(":", "", $3); printf "%s ", $3 }' <<<"$dump")
        off=$(awk '/^Payload offset:/ { print $3 }' <<<"$dump")
        dd if="$dev" iflag=direct bs=512 count="${off:-4096}" status=none | grep -aq LUKSMETA && meta=yes
        say "kinds $dev: LUKS1, keyslots ${slots:-none}; luksmeta (clevis on LUKS1): $meta$([[ $meta == yes ]] && echo " -> clevis pins may hold some slots (luksmeta show)")"
        return 0
    fi
    # The JSON, not luksDump's text: a token plugin (systemd's) prints its own
    # lines in the text, and the keyslot lines under a token can't be told apart.
    cryptsetup luksDump --dump-json-metadata "$dev" >"$RUN/luks-meta.json" || { say "kinds $dev: no JSON metadata"; return 1; }
    python3 - "$RUN/luks-meta.json" "$dev" <<'EOF2' | tee -a "$LOG"
import json, sys
m = json.load(open(sys.argv[1]))
machine_types = ("systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis")
bound = {}
for t in m.get("tokens", {}).values():
    for k in t.get("keyslots", []):
        bound.setdefault(k, []).append(t.get("type"))
slots = sorted(m.get("keyslots", {}), key=int)
typable = [k for k in slots if not any(t in machine_types for t in bound.get(k, []))]
machine = [k for k in slots if k not in typable]
toks = [f"{i}:{t.get('type')}{t.get('keyslots')}" for i, t in sorted(m.get("tokens", {}).items())]
print(f"kinds {sys.argv[2]}: LUKS2, keyslots {' '.join(slots) or 'none'}; tokens {' '.join(toks) or 'none'}; "
      f"typable {' '.join(f'{k}{bound.get(k, [])}' for k in typable) or 'none'}; machine {' '.join(f'{k}{bound[k]}' for k in machine) or 'none'} -> "
      + ("a passphrase or key file can open it" if typable else "MACHINE-ONLY (D5: stop, naming it)"))
EOF2
    rm -f "$RUN/luks-meta.json"
}

# luks_open DEV NAME: open read-only with the guest's key files, the last one
# that worked first.
luks_open() {
    local dev=$1 name=$2 k f
    for k in "$LAST_KEY" "${KEYS[@]}"; do
        [[ -n $k ]] && f=$(spike_key "$k") || continue
        if run cryptsetup open --readonly --key-file "$f" "$dev" "$name"; then
            say "opened $dev as $name (read-only) with key file $k"
            LAST_KEY=$k
            return 0
        fi
    done
    die "no key file opens $dev"
}

# vg_on_mappings: VG_DEVS from the LVM PVs on our mappings.
vg_scan() {
    local d m pv vg
    VG_DEVS=()
    for d in "${LUKS_DEVS[@]}"; do
        m=/dev/mapper/${L_NAME[$d]}
        [[ $(lsblk -dno FSTYPE "$m") == LVM2_member ]] || continue
        pv=$(readlink -f "$m")
        vg=$(pvs --devicesfile "" --devices "$pv" --config "$LVMCFG" --noheadings -o vg_name "$pv" 2>>"$LOG" | tr -d ' ')
        [[ -n $vg ]] || die "PV $m has no VG"
        VG_DEVS[$vg]+=" --devices $pv"
    done
}

vg_cfg() { echo "$LVMCFG activation { monitoring = 0 read_only_volume_list = [ \"$1\" ] }"; }

vgs_on() {
    local vg
    vg_scan
    for vg in "${!VG_DEVS[@]}"; do
        # shellcheck disable=SC2086  # VG_DEVS holds the --devices words
        must vgchange -ay --ignoremonitoring --poll n --devicesfile "" ${VG_DEVS[$vg]} --config "$(vg_cfg "$vg")" "$vg"
        # shellcheck disable=SC2086
        run lvs --devicesfile "" ${VG_DEVS[$vg]} --config "$(vg_cfg "$vg")" -o vg_name,lv_name,lv_attr,lv_size,lv_dm_path "$vg"
    done
}

vgs_off() {
    local vg
    for vg in "${!VG_DEVS[@]}"; do
        # shellcheck disable=SC2086
        run vgchange -an --devicesfile "" ${VG_DEVS[$vg]} --config "$(vg_cfg "$vg")" "$vg"
    done
    VG_DEVS=()
}

luks_close_all() {
    local d
    vgs_off
    for d in "${LUKS_DEVS[@]}"; do
        [[ -e /dev/mapper/${L_NAME[$d]} ]] && run cryptsetup close "${L_NAME[$d]}"
    done
    return 0
}

# below_internal DEV: DEV is (on) an internal disk, through any stack.
below_internal() {
    local disks d i ok
    disks=$(lsblk -nsro NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }' | sort -u)
    [[ -n $disks ]] || return 1
    for d in $disks; do
        ok=
        for i in "${INTERNAL[@]}"; do [[ $i == "$d" ]] && ok=1; done
        [[ -n $ok ]] || return 1
    done
}

# stack_devs: every device on the internal disks, through the stack: "DEV FSTYPE".
stack_devs() {
    local d
    for d in "${INTERNAL[@]}"; do lsblk -lnpo NAME,FSTYPE "/dev/$d"; done | awk '!seen[$1]++ { print $1, $2 }'
}

find_roots_stack() {
    local p fs
    ROOTS=()
    while read -r p fs; do
        case $fs in ext2 | ext3 | ext4 | xfs) ;; *) continue ;; esac
        mount -t "$fs" -o "$(ro_opts "$fs")" "$p" "$SRC" 2>>"$LOG" || continue
        if [[ -f $SRC/etc/fstab && (-e $SRC/etc/os-release || -e $SRC/usr/lib/os-release) ]]; then
            ROOTS+=("$p")
        fi
        umount "$SRC"
    done < <(stack_devs)
}

# mount_stack ROOT: mount_installed's steps, with below_internal in place of
# is_internal_dev (whose parent check stops at dm).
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
        below_internal "$real" || die "fstab: $target is on $real, which isn't on an internal disk"
        fs=$(lsblk -no FSTYPE "$real")
        refuse_dirty "$real" "$fs"
        [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
        run mount -t "$fs" -o "$(ro_opts "$fs")" "$real" "$SRC$target" || die "can't mount $real at $target"
    done < <(findmnt -F "$SRC/etc/fstab" -enro SOURCE,TARGET,FSTYPE | sort -k2,2)
}

# refuse_unmounted_stack: as refuse_unmounted, through the stack (containers
# and swap aside); by major:minor, whatever path mounted it.
refuse_unmounted_stack() {
    local p fs mm mounted
    mounted=" $(findmnt -rn -o MAJ:MIN | tr '\n' ' ') "
    while read -r p fs; do
        case $fs in swap | "" | crypto_LUKS | LVM2_member | linux_raid_member) continue ;; esac
        mm=$(lsblk -dno MAJ:MIN "$p" | tr -d ' ')
        [[ $mounted == *" $mm "* ]] || die "$p ($fs) isn't mounted by the installed system, so it wouldn't be backed up"
    done < <(stack_devs)
}

# crypt_name DEV: the name the installed system (at $SRC) opens DEV under,
# and where it got it, "NAME WHERE"; empty when it names none.
crypt_name() {
    local dev=$1 uuid=${L_UUID[$1]} name src rest real f line
    if [[ -f $SRC/etc/crypttab ]]; then
        while read -r name src rest; do
            [[ -z $name || $name == \#* ]] && continue
            case $src in
                UUID=*) [[ ${src#UUID=} == "$uuid" ]] && { echo "$name crypttab"; return; } ;;
                /dev/disk/by-uuid/*) [[ ${src##*/} == "$uuid" ]] && { echo "$name crypttab"; return; } ;;
                PARTUUID=* | PARTLABEL=* | LABEL=* | /dev/*)
                    real=$(readlink -f "$(blkid -o device -t "$src" 2>/dev/null | head -n 1 || true)")
                    [[ $src == /dev/* ]] && real=$(readlink -f "$src")
                    [[ $real == "$(readlink -f "$dev")" ]] && { echo "$name crypttab"; return; } ;;
            esac
        done <"$SRC/etc/crypttab"
    fi
    for f in "$SRC/etc/default/grub" "$SRC/etc/kernel/cmdline" "$SRC"/boot/loader/entries/*.conf "$SRC/boot/grub/grub.cfg"; do
        [[ -f $f ]] || continue
        line=$(tr -s ' \t"' '\n\n\n' <"$f")
        name=$(sed -n "s/^rd\.luks\.name=$uuid=//p; s/^luks\.name=$uuid=//p; s/^cryptdevice=UUID=$uuid:\([^:]*\).*/\1/p" <<<"$line" | head -n 1)
        [[ -n $name ]] && { echo "$name ${f#"$SRC"}"; return; }
        if grep -qx "cryptroot=UUID=$uuid" <<<"$line"; then
            name=$(sed -n 's/^cryptdm=//p' <<<"$line" | head -n 1)
            [[ -n $name ]] && { echo "$name ${f#"$SRC"}(cryptroot=,cryptdm=)"; return; }
        fi
    done
}

# ---------------------------------------------------------------------------
step "finding the disks"
for t in cryptsetup vgchange dumpe2fs; do command -v "$t" >/dev/null || die "no $t on the stick"; done
say "tools: $(cryptsetup --version); $(lvm version 2>/dev/null | awk '/LVM version/ { print "LVM", $3 }')"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
# The kernel refuses every write to the internal disks and their partitions
# from here on: libcryptsetup writes a repaired LUKS2 header back even for
# luksDump and open --readonly when one of the two header copies is damaged
# (luks-lab.sh case 3); on a read-only device it opens all the same.  Undone
# at the very end (SPIKE_CLOSE's first entry runs last).
for d in "${INTERNAL[@]}"; do must blockdev --setro "/dev/$d"; done
SPIKE_CLOSE+=('for d in "${INTERNAL[@]}"; do blockdev --setrw "/dev/$d"; done')
say "read-only: $(for d in "${INTERNAL[@]}"; do lsblk -nro NAME,RO "/dev/$d"; done | tr '\n' ' ')"
while read -r p fs; do
    [[ $fs == crypto_LUKS ]] && LUKS_DEVS+=("$p")
done < <(stack_devs)
[[ ${#LUKS_DEVS[@]} -ge 1 ]] || die "no LUKS volume on ${INTERNAL[*]}"
for d in "${LUKS_DEVS[@]}"; do L_HDR[$d]=$(hdr_hash "$d"); done
SPIKE_CLOSE+=("hdr_check 'after the close (the end)'" "luks_close_all")

step "reading the LUKS headers"
for d in "${LUKS_DEVS[@]}"; do
    L_UUID[$d]=$(cryptsetup luksUUID "$d") || die "luksUUID $d failed"
    L_VER[$d]=$(cryptsetup luksDump "$d" | awk '/^Version:/ { print $2 }')
    say "LUKS$(printf %s "${L_VER[$d]}") $d UUID ${L_UUID[$d]}, header hash ${L_HDR[$d]:0:16} (first $HDR_MIB MiB)"
    cryptsetup luksDump "$d" | grep -E '^(Version|Epoch|Metadata area|Keyslots area|Payload offset|Flags|Requirements):|offset: ' | tee -a "$LOG"
    luks_kinds "$d"
done
hdr_check "after luksDump"

step "opening each volume as luks-<UUID>"
for d in "${LUKS_DEVS[@]}"; do
    L_NAME[$d]=luks-${L_UUID[$d]}
    luks_open "$d" "${L_NAME[$d]}"
    run cryptsetup status "${L_NAME[$d]}"
done
vgs_on
hdr_check "after the first open"

step "finding the installed system"
find_roots_stack
[[ ${#ROOTS[@]} -eq 1 ]] || die "want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
root_fs=$(lsblk -no FSTYPE "${ROOTS[0]}")
run mount -t "$root_fs" -o "$(ro_opts "$root_fs")" "${ROOTS[0]}" "$SRC" || die "can't mount ${ROOTS[0]}"
[[ -f $SRC/etc/crypttab ]] && { say "crypttab:"; sed 's/^/  /' "$SRC/etc/crypttab" | tee -a "$LOG"; }
declare -A WANT=()
for d in "${LUKS_DEVS[@]}"; do
    read -r n where < <(crypt_name "$d"; echo)
    if [[ -n $n ]]; then
        WANT[$d]=$n
        say "name for $d: $n (from $where)"
    else
        WANT[$d]=${L_NAME[$d]}
        say "name for $d: none in crypttab or the command line; luks-<UUID> stays"
    fi
done
release_mnt "$SRC"
must umount "$SRC"

step "reopening under the installed system's names"
root_dev=$(lsblk -no MAJ:MIN "${ROOTS[0]}" | tr -d ' ')
vgs_off
for d in "${LUKS_DEVS[@]}"; do
    [[ ${WANT[$d]} == "${L_NAME[$d]}" ]] && continue
    must cryptsetup close "${L_NAME[$d]}"
    L_NAME[$d]=${WANT[$d]}
    luks_open "$d" "${L_NAME[$d]}"
done
vgs_on
run dmsetup ls
run lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,MOUNTPOINTS
find_roots_stack
[[ ${#ROOTS[@]} -eq 1 ]] || die "after the reopen: want one installed system, found ${#ROOTS[@]} (${ROOTS[*]})"
say "root: ${ROOTS[0]} (was $root_dev, now $(lsblk -no MAJ:MIN "${ROOTS[0]}" | tr -d ' '))"

step "mounting the installed system"
mount_stack "${ROOTS[0]}"
run findmnt -R -o TARGET,SOURCE,FSTYPE,OPTIONS "$SRC"
refuse_unmounted_stack
hdr_check "after the reopen and the mounts"

step "reading the layout"
spike_tools
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
echo "=== layout.json begin"
cat "$RUN/layout.json"
echo
echo "=== layout.json end"
hdr_check "after the dump"
step "done"
