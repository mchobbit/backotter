# stacks-spike.py --script: ZFS (docs/design/stick-stacks.md section 1, "ZFS"),
# opened read-only, dumped, closed.  Plain pools, mirrors (degraded too, D2),
# native encryption (a passphrase: void-zbm-enc) and Ubuntu's LUKS keystore
# (POOL/keystore, ubuntu26-zfsmirror).
#
# Open, in order:
#   - md arrays on the internal disks (ubuntu26-zfsmirror's /boot is a RAID1),
#     each `mdadm --assemble --readonly --run /dev/md/NAME MEMBER...` from the
#     members it has (degraded too, D2; never --force);
#   - the pools on the internal disks' zfs_member devices, each
#     `zpool import -N -o readonly=on -R $SRC [-f] -d DEV... POOL` (-f only when
#     the plain import refuses a pool another host had imported: the guests are
#     never exported, so their labels name their own hostid);
#   - Ubuntu's keystore: the zvol POOL/keystore opened by
#     `cryptsetup open --readonly` as keystore-POOL and its ext4 mounted
#     ro,noload at /run/keystore/POOL, where the installed system has it (its
#     encryption roots' keylocation names a file there);
#   - each encryption root with no key loaded: `zfs load-key ROOT` when its
#     keylocation is a file that is there now (the keystore's), else
#     `zfs load-key -L file://KEY ROOT` with the guest's passphrase file
#     (keylocation=prompt, or a file inside the encrypted root, as ZBM's);
#   - the root: the pool's bootfs, else the one dataset whose mountpoint is /
#     (canmount on or noauto, org.zfsbootmenu:active not off), with
#     /etc/fstab and an os-release; `zfs mount` it first;
#   - every canmount=on dataset with a mountpoint (not none, legacy or /), by
#     its mountpoint, parents first; then the fstab's own lines (legacy ZFS
#     ones, partitions: /boot/efi) as mount_installed does.
# Close (lib.sh's EXIT trap, after $SRC is unmounted): the keystore
# (umount, cryptsetup close), `zpool export` of each pool, `mdadm --stop`,
# then the label areas hashed again.
#
# Besides the runner's whole-disk sha256, every zfs_member device's label
# areas (L0+L1: the first 512 KiB; L2+L3: the last 512 KiB of the 256 KiB-
# aligned size, uberblock rings included) are hashed before the import and
# after the export, read with O_DIRECT, and `zdb -l` (which only reads) shows
# each label's hostid, hostname, state and txg before and after: the
# [check] that a read-only (-f) import writes nothing.
# shellcheck source=/dev/null
. "$SPIKE_LIB"

POOLS=() MEMBERS=()

# zfs_members: the internal disks' zfs_member devices (partitions or whole disks).
zfs_members() {
    local d
    MEMBERS=()
    for d in "${INTERNAL[@]}"; do
        while read -r p fs; do
            [[ $fs == zfs_member && " ${MEMBERS[*]} " != *" $p "* ]] && MEMBERS+=("$p")
        done < <(lsblk -lnpo NAME,FSTYPE "/dev/$d")
    done
    say "zfs members: ${MEMBERS[*]:-none}"
}

# label_hashes TAG: the label areas of every member, one line each.
label_hashes() {
    local m size end a b
    for m in "${MEMBERS[@]}"; do
        size=$(blockdev --getsize64 "$m")
        end=$((size / 262144 * 262144 - 524288))
        a=$(dd if="$m" iflag=direct bs=256K count=2 status=none | sha256sum | cut -c1-16)
        b=$(dd if="$m" iflag=direct bs=256K skip=$((end / 262144)) count=2 status=none | sha256sum | cut -c1-16)
        echo "labels $1: $m L0L1=$a L2L3=$b"
    done
}

# label_facts TAG: what each member's labels say (zdb -l only reads).
label_facts() {
    local m
    for m in "${MEMBERS[@]}"; do
        echo "zdb $1: $m $(zdb -l "$m" 2>&1 | grep -E "^ +(name|state|txg|hostid|hostname|pool_guid):" | sort | uniq -c | sed 's/  */ /g' | tr '\n' ';')"
    done
}

# open_md: every md array on the internal disks' linux_raid_member partitions,
# assembled read-only from the members it has (D2: --run starts a degraded
# one; never --force, nothing resyncs on a read-only array), under its own
# name (MD_NAME's part after the colon).  ubuntu26-zfsmirror's /boot is one.
open_md() {
    local d p fs uuid name members=() uuids=() u dev
    declare -A by
    for d in "${INTERNAL[@]}"; do
        while read -r p fs; do
            [[ $fs == linux_raid_member ]] || continue
            uuid=$(mdadm --examine --export "$p" 2>/dev/null | sed -n 's/^MD_UUID=//p')
            [[ -n $uuid ]] || continue
            [[ -n ${by[$uuid]:-} ]] || uuids+=("$uuid")
            by[$uuid]+=" $p"
        done < <(parts_of "$d")
    done
    for u in "${uuids[@]}"; do
        read -ra members <<<"${by[$u]}"
        name=$(mdadm --examine --export "${members[0]}" | sed -n 's/^MD_NAME=//p')
        name=${name##*:}
        [[ -n $name ]] || name=bko-${u:0:8}
        dev=/dev/md/$name
        run mdadm --assemble --readonly --run "$dev" "${members[@]}" || die "md $u won't start read-only from ${members[*]}"
        SPIKE_CLOSE+=("mdadm --stop $dev")
        run mdadm --detail "$dev" | grep -E 'State :|Devices :|UUID|Name|/dev/' | tee -a "$LOG"
    done
    [[ ${#uuids[@]} -eq 0 ]] || { udevadm settle; cat /proc/mdstat; }
}

# md_by_uuid U: the md device whose array UUID is U (fstab's md-uuid-U link,
# when udev made none).
md_by_uuid() {
    local m
    for m in /dev/md[0-9]*; do
        [[ -b $m ]] || continue
        [[ $(mdadm --detail --export "$m" 2>/dev/null | sed -n 's/^MD_UUID=//p') == "$1" ]] && { echo "$m"; return 0; }
    done
    return 1
}

# internal_stack DEV: every disk under DEV (through md, dm) is internal.
internal_stack() {
    local w i ok
    while read -r w; do
        ok=no
        for i in "${INTERNAL[@]}"; do [[ $i == "$w" ]] && ok=yes; done
        [[ $ok == yes ]] || return 1
    done < <(lsblk -snlo NAME,TYPE "$1" | awk '$2 == "disk" { print $1 }')
}

# covered DEV: mounted, swap, a zfs_member (the pools are imported), or every
# holder (an md array on it) covered.
covered() {
    local fs h
    fs=$(lsblk -dno FSTYPE "$1")
    case $fs in swap | zfs_member | "") return 0 ;; esac
    findmnt -rn -S "$1" >/dev/null && return 0
    [[ $fs == linux_raid_member ]] || return 1
    for h in /sys/class/block/"${1##*/}"/holders/*; do
        [[ -e $h ]] || return 1
        covered "/dev/${h##*/}" || return 1
    done
}

spike_after() {
    label_hashes after
    label_facts after
    if [[ -n ${LABELS_BEFORE:-} ]]; then
        if [[ $(label_hashes after) == "${LABELS_BEFORE//labels before/labels after}" ]]; then
            echo "labels: SAME before and after"
        else
            echo "labels: CHANGED"
        fi
    fi
}

step "finding the disks"
find_stick
find_disks
[[ ${#INTERNAL[@]} -ge 1 ]] || die "found no internal disk"
say "stick hostid: $(hostid); /etc/hostid: $([[ -e /etc/hostid ]] && od -An -tx4 /etc/hostid || echo none); zfs: $(zfs version 2>&1 | tr '\n' ' ')"
# Runs last of all (lib.sh closes last pushed first): after the exports and
# the md stops.
SPIKE_CLOSE+=("spike_after")
step "assembling md arrays read-only"
open_md
zfs_members
[[ ${#MEMBERS[@]} -ge 1 ]] || die "no zfs_member device on the internal disks"
LABELS_BEFORE=$(label_hashes before)
echo "$LABELS_BEFORE"
label_facts before

step "importing the pools read-only"
devargs=()
for m in "${MEMBERS[@]}"; do devargs+=(-d "$m"); done
scan=$(zpool import "${devargs[@]}" 2>&1)
echo "$scan" | grep -E '^ +(pool|id|state|status|action):|^ +(mirror|nvme|raidz)|UNAVAIL|DEGRADED|ONLINE' | head -n 40
mapfile -t names < <(sed -n 's/^ *pool: //p' <<<"$scan")
[[ ${#names[@]} -ge 1 ]] || die "zpool import found no pool on ${MEMBERS[*]}"
for pool in "${names[@]}"; do
    say "\$ zpool import -N -o readonly=on -R $SRC ${devargs[*]} $pool"
    if out=$(zpool import -N -o readonly=on -R "$SRC" "${devargs[@]}" "$pool" 2>&1); then
        FORCED=no
    elif grep -qiE 'in use from another system|last accessed by another system|-f' <<<"$out"; then
        say "  refused without -f: $(tr '\n' ' ' <<<"$out" | cut -c1-300)"
        say "\$ zpool import -f -N -o readonly=on -R $SRC ${devargs[*]} $pool"
        out=$(zpool import -f -N -o readonly=on -R "$SRC" "${devargs[@]}" "$pool" 2>&1) ||
            die "can't import $pool read-only even with -f: $out"
        FORCED=yes
    else
        die "can't import $pool read-only: $out"
    fi
    [[ -z $out ]] || say "  $out"
    POOLS+=("$pool")
    SPIKE_CLOSE+=("zpool export $pool")
    say "imported $pool (forced: $FORCED)"
done
run zpool status -P
run zpool get -H -o name,property,value readonly,altroot,cachefile,bootfs,multihost,health "${POOLS[@]}"

step "loading the keys"
for pool in "${POOLS[@]}"; do
    ks=/dev/zvol/$pool/keystore
    zfs list -H -o name "$pool/keystore" >/dev/null 2>&1 || continue
    for _ in $(seq 30); do [[ -b $ks ]] && break; udevadm settle; sleep 1; done
    [[ -b $ks ]] || die "$pool/keystore has no device $ks"
    key=$(spike_key zfs-passphrase console-passphrase) || die "$pool has a keystore and the guest has no passphrase file"
    run cryptsetup open --readonly --key-file "$key" "$ks" "keystore-$pool" || die "can't open $pool's keystore"
    SPIKE_CLOSE+=("cryptsetup close keystore-$pool")
    mkdir -p "/run/keystore/$pool"
    run mount -t ext4 -o ro,noload "/dev/mapper/keystore-$pool" "/run/keystore/$pool" || die "can't mount $pool's keystore"
    SPIKE_CLOSE+=("release_mnt /run/keystore/$pool; umount /run/keystore/$pool")
done
while read -r ds root ks kf kl; do
    [[ $ds == "$root" && $ks == unavailable ]] || continue
    if [[ $kl == file://* && -s ${kl#file://} && ${kl#file://} == /run/keystore/* ]]; then
        run zfs load-key "$ds" || die "can't load $ds's key from $kl"
    elif [[ $kf == passphrase ]]; then
        key=$(spike_key zfs-passphrase console-passphrase) || die "$ds needs a passphrase and the guest has no passphrase file"
        say "\$ zfs load-key -L file://(the guest's passphrase) $ds   (keylocation $kl)"
        zfs load-key -L "file://$key" "$ds" 2>&1 | tee -a "$LOG"
        [[ ${PIPESTATUS[0]} -eq 0 ]] || die "can't load $ds's key"
    else
        die "$ds's key is $kf at $kl, which this doesn't open"
    fi
done < <(zfs get -r -H -o name,value -p encryptionroot,keystatus,keyformat,keylocation -t filesystem,volume "${POOLS[@]}" |
    awk -F'\t' '{ v[$1] = v[$1] "\t" $2; if (!($1 in seen)) { seen[$1] = 1; order[++n] = $1 } }
        END { for (i = 1; i <= n; i++) print order[i] v[order[i]] }' | tr '\t' ' ')
say "encrypted datasets (encryptionroot, keystatus):"
zfs get -r -H -o name,property,value encryptionroot,keystatus -t filesystem,volume "${POOLS[@]}" | awk -F'\t' '$3 != "-"' | tee -a "$LOG"

step "finding the installed system"
cands=()
for pool in "${POOLS[@]}"; do
    b=$(zpool get -H -o value bootfs "$pool")
    [[ $b == - || -z $b ]] || cands+=("$b")
done
if [[ ${#cands[@]} -eq 0 ]]; then
    while read -r ds mp cm act; do
        [[ $mp == "$SRC" || $mp == / ]] && [[ $cm != off && $act != off ]] && cands+=("$ds")
    done < <(zfs list -r -H -o name,mountpoint,canmount,org.zfsbootmenu:active -t filesystem "${POOLS[@]}")
    say "no bootfs; datasets mounted at /: ${cands[*]:-none}"
else
    say "bootfs: ${cands[*]}"
fi
[[ ${#cands[@]} -eq 1 ]] || die "want one root dataset, found ${#cands[@]} (${cands[*]})"
ROOTDS=${cands[0]}
run zfs mount "$ROOTDS" || die "can't mount $ROOTDS"
[[ -f $SRC/etc/fstab && (-e $SRC/etc/os-release || -e $SRC/usr/lib/os-release) ]] || die "$ROOTDS has no /etc/fstab and os-release"

step "mounting the datasets"
# Every canmount=on dataset with a mountpoint, parents first (mountpoints are
# shown under the altroot, $SRC).
while read -r mp ds; do
    [[ $ds == "$ROOTDS" ]] && continue
    findmnt -rn "$mp" >/dev/null && { say "$mp: already mounted, not mounting $ds"; continue; }
    run zfs mount "$ds" || die "can't mount $ds at $mp"
done < <(zfs list -r -H -o name,canmount,mountpoint,keystatus -t filesystem "${POOLS[@]}" |
    awk -F'\t' -v src="$SRC" '$2 == "on" && $3 != "none" && $3 != "legacy" && $3 != src && $3 != "/" && $4 != "unavailable" { print $3 "\t" $1 }' |
    sort -t$'\t' -k1,1)
# The fstab's own lines: legacy ZFS datasets, partitions (mount_installed's way).
while read -r source target type; do
    case $type in
        swap | tmpfs | proc | sysfs | devpts | none | auto | squashfs | nfs* | cifs | efivarfs | debugfs) say "fstab: not mounting $target ($type)"; continue ;;
    esac
    [[ $target != / && $target != none ]] || continue
    findmnt -rn "$SRC$target" >/dev/null && { say "fstab: $target already mounted"; continue; }
    [[ -d $SRC$target ]] || die "fstab: $target has no mount point in the installed system"
    if [[ $type == zfs ]]; then
        run mount -t zfs -o ro "$source" "$SRC$target" || die "can't mount $source at $target"
        continue
    fi
    [[ $source == /* ]] || die "fstab: can't find the device for $target ($source)"
    real=$(readlink -f "$source")
    if [[ ! -b $real && $source == /dev/disk/by-id/md-uuid-* ]]; then
        real=$(md_by_uuid "${source#/dev/disk/by-id/md-uuid-}") && say "fstab: $source is $real"
    fi
    [[ -b $real ]] || { say "fstab: not mounting $target ($source isn't a device)"; continue; }
    internal_stack "$real" || die "fstab: $target is on $real, which isn't an internal disk"
    fs=$(lsblk -no FSTYPE "$real")
    refuse_dirty "$real" "$fs"
    run mount -t "$fs" -o "$(ro_opts "$fs")" "$real" "$SRC$target" || die "can't mount $real at $target"
done < <(findmnt -F "$SRC/etc/fstab" -enro SOURCE,TARGET,FSTYPE | sort -k2,2)
run findmnt -R -o TARGET,SOURCE,FSTYPE,OPTIONS "$SRC"
# Coverage, as refuse_unmounted, for what isn't ZFS: every filesystem on the
# internal disks is mounted (through md).
for d in "${INTERNAL[@]}"; do
    while read -r p fs; do
        covered "$p" || die "$p ($fs) isn't mounted by the installed system"
    done < <(parts_of "$d")
done
# Datasets with canmount=on and a mountpoint that didn't mount (a key not loaded).
left=$(zfs list -r -H -o name,canmount,mountpoint,mounted -t filesystem "${POOLS[@]}" |
    awk -F'\t' '$2 == "on" && $3 != "none" && $3 != "legacy" && $4 == "no" { print $1 }')
[[ -z $left ]] || say "WARNING: canmount=on datasets not mounted: $left"

step "reading the layout"
spike_tools
run zpool list -v
chroot_dump "$RUN/layout.json" || die "$DUMP_WHY"
spike_dump_summary "$RUN/layout.json"
# The dump's ZFS and mount parts, for S3 (the pool's names, hostid, cachefile,
# altroot; the mountpoints it saw).
python3 - "$RUN/layout.json" <<'EOF' || true
import json, sys
d = json.load(open(sys.argv[1]))
def find(x, path=""):
    if isinstance(x, dict):
        for k, v in x.items():
            p = f"{path}.{k}" if path else k
            if any(w in k.lower() for w in ("zfs", "zpool", "pool", "hostid", "cachefile", "altroot", "keystore", "luks", "crypt", "mapper")):
                s = json.dumps(v)
                print(f"dump {p}: {s[:1500]}{' ...' if len(s) > 1500 else ''}")
            else:
                find(v, p)
    elif isinstance(x, list):
        for i, v in enumerate(x):
            find(v, f"{path}[{i}]")
find(d)
s = json.dumps(d)
print("dump mentions /mnt/bko-src:", s.count("/mnt/bko-src"), "times; /run/keystore:", s.count("/run/keystore"))
# Where the stick shows through: the altroot, the stick's own devices.
hits = {}
def strs(x, path=""):
    if isinstance(x, dict):
        for k, v in x.items():
            strs(v, f"{path}.{k}" if path else k)
    elif isinstance(x, list):
        for i, v in enumerate(x):
            strs(v, f"{path}[{i}]")
    elif isinstance(x, str):
        for w in ("/mnt/bko-src", "loop", "zram", "sr0", "sda", "keystore", "/run/bko-spike"):
            if w in x:
                hits.setdefault(w, []).append(f"{path}={x[:120]}")
strs(d)
for w, l in hits.items():
    print(f"dump has {w!r} {len(l)}x:", " | ".join(l[:6]))
EOF
# The whole layout, for the record (the runner keeps script.out).
echo "==== layout.json begin"
cat "$RUN/layout.json"
echo
echo "==== layout.json end"
step "done"
