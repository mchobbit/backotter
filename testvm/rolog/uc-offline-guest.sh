#!/bin/bash
# The rescuer's side of testvm/rolog/uc-offline (docs/design/rolog.md, R7).
# Run as root in the rescuer, the Ubuntu Core disk as /dev/vdb, bko-holt at
# /root/bko-holt and (encrypted) the recovery key's key file at /run/uc.key.
#
#   uc-offline-guest.sh HINTS.tsv DATA_UUID MARKER_FILE TOKEN DATA_SHA256
#
# HINTS.tsv: the live dump's storage.backup_sources (path, fstype, device,
# options, command or -).  Prints "R7 ..." lines; exit 1 if any check failed.
set -uo pipefail

hints=$1 uuid=$2 file=$3 token=$4 sha=$5
disk=/dev/vdb holt=/root/bko-holt rc=0
say() { echo "R7 $*"; }
fail() { echo "R7 FAIL $*"; rc=1; }
# The disk's bytes, not what is cached of them (nothing of it is mounted).
hash_of() { blockdev --flushbufs "$1"; echo 3 >/proc/sys/vm/drop_caches; sha256sum "$1" | cut -d' ' -f1; }
# What device-mapper, loop and the run directory hold, on one line each.
left() {
    say "$1: dmsetup ls: $(dmsetup ls 2>&1 | tr '\t\n' '  ')"
    say "$1: losetup -a: $(losetup -a | tr '\n' ' ')"
    say "$1: /run/bko-holt files: $(find /run/bko-holt -mindepth 1 -type f 2>/dev/null | tr '\n' ' ')"
}

say "rescuer: $(uname -r); $($holt --version 2>&1 | head -n 1)"
for t in dmsetup losetup blockdev dumpe2fs cryptsetup; do
    command -v "$t" >/dev/null || fail "no $t in the rescuer"
done
udevadm settle
lsblk -o NAME,SIZE,FSTYPE,PARTLABEL,UUID "$disk" | sed 's/^/R7 lsblk: /'

declare -A part_was
for p in "$disk"?*; do
    part_was[$p]=$(hash_of "$p")
    say "before: $p $(blkid -p -s PART_ENTRY_NAME -o value "$p") sha256 ${part_was[$p]}"
done

# dump --disk, as the plan names it.
$holt dump --disk "$disk" >/root/dump-disk.json 2>/root/dump-disk.err
say "dump --disk $disk: exit $?, $(stat -c %s /root/dump-disk.json) bytes on stdout"
head -n 3 /root/dump-disk.err | sed 's/^/R7 dump --disk stderr: /'

opened=()
for p in "$disk"?*; do
    [[ $(blkid -p -s TYPE -o value "$p") == crypto_LUKS ]] || continue
    name=$(blkid -p -s PART_ENTRY_NAME -o value "$p")
    if cryptsetup open --key-file /run/uc.key "$p" "$name"; then
        opened+=("$name")
        say "opened $p as /dev/mapper/$name"
    else
        fail "cryptsetup open $p"
    fi
done
udevadm settle

declare -A fs_was was_dirty
while IFS=$'\t' read -r path fstype dev opts cmd; do
    real=$(readlink -f "$dev")
    [[ -b $real ]] || { fail "$path: the hint's $dev is no block device here"; continue; }
    fs_was[$path]=$(hash_of "$real")
    say "before: $path $dev -> $real$([[ $real == /dev/dm-* ]] && echo " ($(cat "/sys/class/block/${real#/dev/}/dm/name"))") sha256 ${fs_was[$path]}"
    if [[ $fstype == ext4 ]]; then
        if dumpe2fs -h "$real" 2>/dev/null | grep -qw needs_recovery; then
            was_dirty[$path]=yes
            say "before: $path needs_recovery"
        else
            say "before: $path no needs_recovery"
        fi
    fi
    [[ $dev != */$uuid ]] || [[ ${fs_was[$path]} == "$sha" ]] || fail "$path: sha256 differs from make-dirty's record $sha"
    # What the hint's options alone (no replay) read.
    if [[ $dev == */$uuid ]]; then
        mkdir -p /mnt/noreplay
        if mount -t "$fstype" -o "$opts" "$real" /mnt/noreplay; then
            if [[ -e /mnt/noreplay/$file && $(cat "/mnt/noreplay/$file") == "$token" ]]; then
                fail "$path: -o $opts reads the token: the log was not dirty"
            else
                say "$path: mount -o $opts alone: /$file $([[ -e /mnt/noreplay/$file ]] && echo "there without the token" || echo absent)"
            fi
            umount /mnt/noreplay
        else
            fail "$path: mount -o $opts"
        fi
    fi
done <"$hints"
left before

mounted=()
seen=""
while IFS=$'\t' read -r path fstype dev opts cmd; do
    at=/mnt/uc$path
    mkdir -p "$at"
    if [[ $cmd != - ]]; then
        read -ra w <<<"$cmd"
        [[ ${w[0]} == bko-holt && ${w[1]} == ro-mount ]] || { fail "$path: not a bko-holt ro-mount hint: $cmd"; continue; }
        # The command's last word is the mount point: this tree's own.
        w[0]=$holt
        w[${#w[@]}-1]=$at
        out=$("${w[@]}" 2>&1); st=$?
        say "$path: ${w[*]}: exit $st: $out"
        [[ $st == 0 ]] || { fail "$path: ro-mount exit $st"; continue; }
        [[ -z ${was_dirty[$path]:-} || $out == *"replayed into a throwaway snapshot"* ]] ||
            fail "$path: it needed recovery, and ro-mount didn't replay into a throwaway snapshot"
    else
        mount -t "$fstype" -o "$opts" "$dev" "$at" || { fail "$path: mount -t $fstype -o $opts"; continue; }
        say "$path: no command; mount -t $fstype -o $opts: exit 0"
    fi
    mounted+=("$at")
    say "$path: findmnt: $(findmnt -rno SOURCE,FSTYPE,OPTIONS "$at")"
    if [[ $dev == */$uuid ]]; then
        seen=yes
        got=$(cat "$at/$file" 2>&1)
        if [[ $got == "$token" ]]; then
            say "$path: /$file holds the token"
        else
            fail "$path: /$file does not hold the token ($got)"
        fi
        say "$path: system-data/var/lib/snapd/modeenv: $(head -n 1 "$at/system-data/var/lib/snapd/modeenv" 2>&1)"
    fi
done <"$hints"
[[ -n $seen ]] || fail "ubuntu-data was never mounted"
left mounted
dmsetup info -c --noheadings -o name,attr,open 2>&1 | sed 's/^/R7 mounted: dm name:attr:open: /'
dmsetup status 2>&1 | sed 's/^/R7 mounted: dm status: /'

for ((i = ${#mounted[@]} - 1; i >= 0; i--)); do
    umount "${mounted[i]}" || fail "umount ${mounted[i]}"
done
udevadm settle
sleep 2
left umounted
want=$(printf '%s\n' ${opened[@]+"${opened[@]}"} | sed '/^$/d' | sort | tr '\n' ' ')
have=$(dmsetup ls 2>/dev/null | grep -v '^No devices found' | awk '{ print $1 }' | sort | tr '\n' ' ')
[[ $have == "$want" ]] || fail "dm left after the umounts: '$have', expected '$want'"
[[ -z $(losetup -a) ]] || fail "a loop device is left"
[[ -z $(find /run/bko-holt -mindepth 1 -type f -name '*cow*' 2>/dev/null) ]] || fail "a COW file is left"

while IFS=$'\t' read -r path fstype dev opts cmd; do
    now=$(hash_of "$(readlink -f "$dev")")
    if [[ $now == "${fs_was[$path]:-}" ]]; then
        say "after: $path sha256 unchanged"
    else
        fail "after: $path sha256 CHANGED to $now"
    fi
done <"$hints"

for name in ${opened[@]+"${opened[@]}"}; do
    cryptsetup close "$name" || fail "cryptsetup close $name"
done
rm -f /run/uc.key
udevadm settle
for p in "$disk"?*; do
    now=$(hash_of "$p")
    if [[ $now == "${part_was[$p]}" ]]; then
        say "after: $p sha256 unchanged"
    else
        fail "after: $p sha256 CHANGED to $now"
    fi
done
say "closed: dmsetup ls: $(dmsetup ls 2>&1)"
exit $rc
