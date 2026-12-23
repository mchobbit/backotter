#!/bin/bash
# The guest side of testvm/rolog/make-dirty (docs/design/rolog.md,
# "Round-trip plan", R1): run as root in a running vanilla3, steamos3 or
# uc24(-fde) guest, it writes a marker file to each TARGET filesystem,
# fsyncs it (never a sync after: btrfs keeps it in the log tree, ext4 in the
# journal), and resets the machine without an unmount (sysrq b).
#
#   bash dirty-guest.sh GUEST MARKER TARGET=TOKEN...
#
# GUEST and its TARGETs:
#   vanilla3           future (the root not booted), init (the init LV)
#   steamos3           rootfs-other, var-other (the slot not booted)
#   uc24, uc24-fde     ubuntu-data (mounted already, at /run/mnt/data)
# The marker is /bko-rolog-MARKER in the target filesystem's top, holding
# TOKEN.  For each target it prints
#   BKO target TARGET DEVICE FSTYPE UUID
# and, once every marker is written and fsynced, "BKO reset".  Everything but
# uc24's ubuntu-data must be unmounted when it starts: a filesystem the
# running system holds isn't one dump mounts itself.  Exit 1 on any failure,
# without the reset.
#
# A read-only btrfs top level (steamos3's rootfs): the ro property is cleared,
# the marker created and held open, the property set back (which commits the
# transaction, the marker in it still empty), and only then is the token
# written through the open descriptor and fsynced: the content is in the log
# tree alone, and the property is as it was.
set -euo pipefail

die() { echo "dirty-guest: $*" >&2; exit 1; }
[[ $# -ge 3 ]] || die "usage: $0 GUEST MARKER TARGET=TOKEN..."
guest=$1 marker=$2; shift 2
file=bko-rolog-$marker
base=/run/bko-rolog
mkdir -p "$base"

names=() tokens=() devs=() types=() dirs=() ro_back=()

# The other of steamos3's two slots than the one booted.
other_slot() {
    local c this
    for c in holo-bootconf steamos-bootconf; do
        command -v "$c" >/dev/null && { this=$("$c" this-image); break; }
    done
    case ${this:-} in
        A) echo B ;;
        B) echo A ;;
        *) die "no answer to which slot is booted (holo-bootconf this-image: '${this:-}')" ;;
    esac
}

# DEVICE of TARGET.
device_of() {
    local label s
    case $guest:$1 in
        vanilla3:future)
            label=$(lsblk -dno LABEL "$(findmnt -vno SOURCE /)")
            case $label in
                vos-a) blkid -L vos-b ;;
                vos-b) blkid -L vos-a ;;
                *) die "/ is labelled '$label', neither vos-a nor vos-b" ;;
            esac ;;
        vanilla3:init) blkid -L vos-init ;;
        steamos3:rootfs-other) s=$(other_slot); readlink -f "/dev/disk/by-partlabel/rootfs-$s" ;;
        steamos3:var-other) s=$(other_slot); readlink -f "/dev/disk/by-partlabel/var-$s" ;;
        uc24:ubuntu-data|uc24-fde:ubuntu-data) findmnt -vno SOURCE /run/mnt/data ;;
        *) die "no target $1 on $guest" ;;
    esac
}

for arg in "$@"; do
    [[ $arg == *=* ]] || die "'$arg' is not TARGET=TOKEN"
    name=${arg%%=*} token=${arg#*=}
    dev=$(device_of "$name") && [[ -b $dev ]] || die "$name: no device"
    type=$(blkid -p -s TYPE -o value "$dev") || die "$name: blkid finds nothing on $dev"
    case $type in ext4|btrfs|xfs) ;; *) die "$name: $dev holds $type, which has no log this makes dirty" ;; esac
    names+=("$name") tokens+=("$token") devs+=("$dev") types+=("$type")
done

# Mount every target first: the one sync below must come before any marker.
for i in "${!names[@]}"; do
    if [[ ${names[i]} == ubuntu-data ]]; then
        dirs+=(/run/mnt/data) ro_back+=("")
        continue
    fi
    at=$(findmnt -rno TARGET -S "${devs[i]}" | head -n 1) || true
    [[ -z $at ]] || die "${names[i]}: ${devs[i]} is mounted already, at $at"
    d=$base/${names[i]}
    mkdir -p "$d"
    # commit=300: no periodic commit between the fsync and the reset.
    opts=rw,commit=300
    [[ ${types[i]} != xfs ]] || opts=rw
    [[ $guest:${types[i]} != steamos3:btrfs ]] || opts+=,subvolid=5
    mount -o "$opts" "${devs[i]}" "$d"
    dirs+=("$d")
    back=""
    if [[ ${types[i]} == btrfs ]] && [[ $(btrfs property get -ts "$d" ro) == ro=true ]]; then
        btrfs property set -ts "$d" ro false
        back=yes
        echo "BKO ro_cleared ${names[i]}"
    fi
    ro_back+=("$back")
done

# What the mounts themselves changed is committed now, before the markers.
sync

for i in "${!names[@]}"; do
    f=${dirs[i]}/$file
    [[ ! -e $f ]] || die "${names[i]}: /$file is there already"
    exec 3>"$f"
    if [[ -n ${ro_back[i]} ]]; then
        btrfs property set -ts "${dirs[i]}" ro true
        [[ $(btrfs property get -ts "${dirs[i]}" ro) == ro=true ]] || die "${names[i]}: the ro property did not go back"
        echo "BKO ro_set_back ${names[i]}"
    fi
    echo "${tokens[i]}" >&3
    # fsync of this one file.
    sync "$f"
    exec 3>&-
    [[ $(cat "$f") == "${tokens[i]}" ]] || die "${names[i]}: /$file does not read back"
done

for i in "${!names[@]}"; do
    echo "BKO target ${names[i]} ${devs[i]} ${types[i]} $(blkid -p -s UUID -o value "${devs[i]}")"
done
echo "BKO reset"
# A moment for the lines above to reach the caller.
sleep 1
echo b >/proc/sysrq-trigger
sleep 30
die "still running after sysrq b"
