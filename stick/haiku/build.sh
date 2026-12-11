#!/bin/bash
# BackOtter rescue image, Haiku: make-img-bsd.sh runs this in a Haiku VM as
# "user", Haiku's uid 0 (see make-img-bsd.sh's header for the contract).
#
#   build.sh info      checks the official anyboot image, prints KERNEL=
#   build.sh assemble  writes out/image.img
#   build.sh list      out/image.img's BFS, read-only, as a tar on stdout
#   build.sh room      out/image.img's BFS: its free space (BKO-ROOM)
#   build.sh refresh   out/image.img, the parent, with the binaries and the
#                      marker swapped in place (docs/design/img-speed.md
#                      §4.2): exit 3 when they don't fit
#
# The system is the anyboot image's, updated: each of its packages is
# replaced by this VM's version where that differs.  The VM is a throwaway
# copy of the haiku6 test guest, which testvm's vm-update keeps up to date
# from Haiku's r1beta6 repository (pkgman full-sync), so the image gets the
# packages of the guest's last update.
#
# The image is an MBR disk:
#   1  type 0xEB, active: BFS "BackOtter", the anyboot image's system and home
#      directories (as Haiku's Installer copies them, without the install
#      media's _packages_ and _sources_), BackOtter's files, and
#      makebootable's boot block for BIOS boots
#   2  type 0xEF: the anyboot image's EFI system partition, as is
#      (EFI/BOOT/BOOTX64.EFI is Haiku's haiku_loader.efi)
#   3  type 0x0E: BackOtter's config partition (marker.py's config.img, byte
#      for byte)
# with writembr's boot code, which boots the active partition.  The anyboot
# image's ISO9660 part (for CDs) isn't kept: the image is for USB sticks.
#
# Haiku mounts the BFS read-write: its kernel puts a write overlay over the
# boot volume only on read-only media (vfs_boot.cpp), and a USB stick isn't.
# The system itself is read-only all the same (packagefs); what Haiku writes
# is settings, logs and caches.  BackOtter's boot job (haiku/boot) forgets the
# last boot's remote access at every boot.
#
# mount_server mounts nothing by itself (docs/design/ro-boot-other.md): the
# image ships its settings with every automatic mount off (configure).

set -euo pipefail
PATH=/bin:/boot/system/bin
die() { echo "build.sh: $*" >&2; exit 1; }

BFS_START=2048                  # 1 MiB, as Haiku's DriveSetup aligns
ALIGN=2048
CONFIG_SECTORS=524288           # marker.py's config.img, 256 MiB
ROOM_MB=256                     # free space in the BFS
lib=system/non-packaged/lib/backotter
BINDIR=/system/non-packaged/bin
BINS="rustic-bko bko-holt bko-rescue"   # in BINDIR (Haiku has no restic-bko); bko-rescue optional until RT13

disks=() mounts=()
cleanup() {
    local m d
    for m in "${mounts[@]}"; do unmount "$m" 2>/dev/null || true; done
    for d in "${disks[@]}"; do diskimage unregister "$d" >/dev/null 2>&1 || true; done
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

# register FILE VAR: FILE as a disk device, its directory (with raw and the
# partitions 0, 1, ...) into VAR, once its partitions NPARTS are there.
register() {
    local out dev i
    out=$(diskimage register "$1") || die "diskimage register $1 failed"
    dev=$(echo "$out" | sed -n 's|.*"\(/dev/disk/virtual/files/[0-9]*\)/raw".*|\1|p')
    [ -n "$dev" ] || die "diskimage said '$out'"
    disks=("$1" "${disks[@]}")
    for i in $(seq 50); do [ -e "$dev/$(($3 - 1))" ] && break; sleep 0.2; done
    [ -e "$dev/$(($3 - 1))" ] || die "$1 has no partition $3 as $dev"
    printf -v "$2" %s "$dev"
}
mnt() { mount "$@"; mounts=("${@: -1}" "${mounts[@]}"); }

# mount_server's settings (docs/design/ro-boot-other.md).  Without the file,
# mount_server (r1beta6's src/servers/mount/AutoMounter.cpp) starts with
# initialMountRestore and autoMountAll: at boot it mounts read-write every
# volume its record names (mounted at the last clean shutdown), and any volume
# that appears later (a disk plugged in, or one that enumerates late), and BFS
# then replays a dirty journal: a write to a disk that is not the stick.  With
# these five false, _UpdateSettingsFromMessage gives both of its modes
# kNoVolumes, and _MountVolumes mounts nothing, whatever the record names.
MOUNT_SWITCHES="initialMountRestore initialMountAll initialMountAllBFS autoMountAll autoMountAllBFS"

# mount_server_settings FILE: the settings file, a flattened BMessage 'stng'
# (as _ReadSettings unflattens it) holding the five switches, false, and
# nothing else (no "info" records).  Made by Haiku's own BMessage, in libbe,
# through Python's ctypes: the VM has no compiler, and what mount_server
# writes itself (sent its kSetAutomounterParams, 'pmst') carries an "info"
# record of each volume mounted in the VM.
mount_server_settings() {
    # shellcheck disable=SC2086
    python3 - "$1" $MOUNT_SWITCHES <<'EOF' || die "couldn't make $1"
import ctypes, sys
be = ctypes.CDLL("libbe.so")
def fn(sym, res, *args):
    f = getattr(be, sym)
    f.restype, f.argtypes = res, [ctypes.c_void_p, *args]
    return f
construct = fn("_ZN8BMessageC1Ej", None, ctypes.c_uint32)              # BMessage(uint32 what)
add_bool = fn("_ZN8BMessage7AddBoolEPKcb", ctypes.c_int32, ctypes.c_char_p, ctypes.c_bool)
flattened_size = fn("_ZNK8BMessage13FlattenedSizeEv", ctypes.c_ssize_t)
flatten = fn("_ZNK8BMessage7FlattenEPcl", ctypes.c_int32, ctypes.c_char_p, ctypes.c_ssize_t)
destruct = fn("_ZN8BMessageD1Ev", None)
msg = ctypes.create_string_buffer(4096)     # the object itself is far smaller
construct(msg, int.from_bytes(b"stng", "big"))
for name in sys.argv[2:]:
    if add_bool(msg, name.encode(), False) != 0:
        sys.exit(f"AddBool({name}) failed")
n = flattened_size(msg)
buf = ctypes.create_string_buffer(max(n, 1))
if n <= 0 or flatten(msg, buf, n) != 0:
    sys.exit("Flatten failed")
destruct(msg)
with open(sys.argv[1], "wb") as f:
    f.write(buf.raw[:n])
EOF
}

# mount_server_check FILE WHAT: dies unless FILE, read back by Haiku's message
# tool, is a 'stng' with exactly the five switches, each false.
mount_server_check() {
    local got want s
    [ -f "$1" ] || die "$2 has no $1"
    got=$(message "$1" 2>&1 | sed 's/^[[:space:]]*//; s/[[:space:]]*$//') || die "message $1 failed: $got"
    want="BMessage('stng') {"
    for s in $MOUNT_SWITCHES; do want+=$'\n'"$s = bool(false)"; done
    want+=$'\n}'
    [ "$got" = "$want" ] || { printf '%s\n' "$got" >&2; die "$2's $1 is not mount_server's settings with $MOUNT_SWITCHES all false"; }
}

# entry N OFFSET: a 32-bit field of MBR entry N of the official image.
entry() { od -An -t u4 -j $((446 + 16 * ($1 - 1) + $2)) -N 4 "$iso" | tr -d ' '; }

# The official image, registered as $src_dev, its BFS mounted read-only on src/.
official() {
    set -- in/*.iso
    [ $# -eq 1 ] && [ -f "$1" ] || die "expected one *.iso in in/"
    iso=$1
    [ "$(od -An -t x1 -j $((446 + 4)) -N 1 "$iso" | tr -d ' ')" = eb ] &&
        [ "$(od -An -t x1 -j $((446 + 16 + 4)) -N 1 "$iso" | tr -d ' ')" = ef ] ||
        die "$iso's partitions 1 and 2 aren't BFS and EFI"
    register "$iso" src_dev 2
    mkdir -p src
    mnt -ro -t bfs "$src_dev/0" src
    [ -d src/system/packages ] && [ -d src/home ] || die "$iso's BFS has no system and home"
}

# updated NAME.hpkg: this VM's package of the same name, if it has one
# other than NAME.hpkg; nothing otherwise.  (Package names have no "-".)
updated() {
    local b=${1##*/} f
    for f in /boot/system/packages/"${b%%-*}"-*.hpkg; do
        [ -f "$f" ] && [ "${f##*/}" != "$b" ] && echo "$f"
    done
    return 0
}

# hrev PACKAGE: the kernel's release a haiku package's name gives.
# haiku-r1~beta6_hrev59866_79-1-x86_64.hpkg: hrev59866+79, the first word
# of the kernel's uname -v.
hrev() {
    basename "$1" | sed -n 's/^haiku-[^_]*_\(hrev[0-9]*\)\(_[0-9]*\)\{0,1\}-[0-9]*-x86_64\.hpkg$/\1\2/p' | tr _ +
}

info() {
    official
    set -- src/system/packages/haiku-r1*.hpkg
    [ $# -eq 1 ] && [ -f "$1" ] || die "expected one haiku package in the official image"
    u=$(updated "$1")
    [ -z "$u" ] || set -- "$u"
    kernel=$(hrev "$1")
    [ -n "$kernel" ] || die "can't read the hrev from $(basename "$1")"
    echo "KERNEL=$kernel"
}

# json_field NAME FILE: a top-level string from marker.py's backotter.json.
json_field() { sed -n "s/^  \"$1\": \"\([^\"]*\)\",*\$/\1/p" "$2"; }

assemble() {
    [ -n "$(json_field image_id in/backotter.json)" ] || die "no image_id in in/backotter.json"
    official

    # --- The layout ------------------------------------------------------------------
    esp_start=$(entry 2 8) esp_sectors=$(entry 2 12)
    used_kb=$(du -sk src/system src/home | awk '{ n += $1 } END { print n }')
    ours_kb=$(du -skL in/rustic-bko in/bko-holt | awk '{ n += $1 } END { print n }')
    [ ! -f in/bko-rescue ] || ours_kb=$((ours_kb + $(du -skL in/bko-rescue | cut -f1)))
    # BFS keeps small attributes in the inodes, which du doesn't count: 10%
    # for those, the journal and the indices.
    bfs_sectors=$(( ((used_kb + ours_kb) * 11 / 10 + ROOM_MB * 1024) * 2 ))
    bfs_sectors=$(( (bfs_sectors + ALIGN - 1) / ALIGN * ALIGN ))
    new_esp=$((BFS_START + bfs_sectors))
    config_start=$(( new_esp + (esp_sectors + ALIGN - 1) / ALIGN * ALIGN ))
    total=$((config_start + CONFIG_SECTORS))
    rm -f out/image.img
    truncate -s $((total * 512)) out/image.img
    python3 in/mbr.py out/image.img "eb:$BFS_START:$bfs_sectors:active" \
        "ef:$new_esp:$esp_sectors" "0e:$config_start:$CONFIG_SECTORS"

    # --- Partition 2: the official ESP; partition 3: the config partition -----------
    [ "$(stat -c %s in/config.img)" -eq $((CONFIG_SECTORS * 512)) ] || die "config.img isn't $CONFIG_SECTORS sectors"
    dd if="$iso" of=out/image.img bs=512 skip="$esp_start" seek="$new_esp" count="$esp_sectors" \
        conv=notrunc 2>/dev/null
    dd if=in/config.img of=out/image.img bs=512 seek="$config_start" conv=notrunc 2>/dev/null

    # --- Partition 1: BFS ---------------------------------------------------------
    register out/image.img dst_dev 3
    mkfs -t bfs -q "$dst_dev/0" BackOtter
    mkdir -p dst
    mnt -t bfs "$dst_dev/0" dst
    copyattr -d -r src/home src/system dst/
    loader=no
    for f in dst/system/packages/*.hpkg; do
        u=$(updated "$f")
        [ -n "$u" ] || continue
        echo "  ${f##*/} -> ${u##*/}"
        rm "$f"
        copyattr -d "$u" dst/system/packages/
        case ${f##*/} in haiku_loader-*) loader=yes ;; esac
    done
    (cd dst; configure)
    makebootable dst
    df dst | grep -E '(Used|Free) Blocks' || true
    sync
    unmount dst
    mounts=("${mounts[@]:1}")   # dst was mounted last: first in the list
    echo yes | writembr "$dst_dev/raw" >writembr.log 2>&1 || { cat writembr.log >&2; die "writembr failed"; }
    # An updated haiku_loader package: the ESP's loader to match (BIOS boots
    # take theirs from the package itself).  This VM's is that package's.
    if [ $loader = yes ]; then
        efi=/boot/system/data/platform_loaders/haiku_loader.efi
        [ -f $efi ] || die "this VM has no $efi"
        mkdir -p esp
        mnt -t fat "$dst_dev/1" esp
        [ -f esp/EFI/BOOT/BOOTX64.EFI ] || die "the ESP has no EFI/BOOT/BOOTX64.EFI"
        cp $efi esp/EFI/BOOT/BOOTX64.EFI
        sync
        unmount esp
        mounts=("${mounts[@]:1}")
    fi
    diskimage unregister out/image.img >/dev/null
    disks=("${disks[@]:1}")
}

# sshd_user ETC PACKAGES: openssh's "sshd" user and group (sshd's privilege
# separation) in ETC's group, passwd and shadow, as package_daemon's
# first-boot processing adds them (src/servers/package/
# CommitTransactionHandler.cpp: groupadd, then useradd with the package's
# real name, home, shell and group; Haiku's groupadd takes the first free gid
# from 100, useradd the first free uid from 1000 and the shadow password "!").
# That processing runs on its own after the boot, on the stick's first boot
# only, and without a graphics card it had not added the user 160 s into
# the boot (RescueGrind1 L1 p08, in all three runs; sshd then exits:
# "Privilege separation user sshd does not exist").  With the user in the
# image, package_daemon finds it and leaves it as it is.  The home is what
# openssh's recipe declares: /packages/NAME-VERSION-REVISION/.self/data/
# openssh/empty, the package's file name without "-ARCH.hpkg".  The shadow's
# "last changed" is 0, not the build's time.  Already there: kept.
sshd_user() {
    local etc=$1 pkgs=$2 v gid uid
    set -- "$pkgs"/openssh-*.hpkg
    [ $# -eq 1 ] && [ -f "$1" ] || die "expected one openssh package in $pkgs"
    v=${1##*/}
    v=${v%-*.hpkg}
    [ -f "$etc/passwd" ] && [ -f "$etc/group" ] || die "no $etc/passwd or $etc/group"
    if ! grep -q '^sshd:' "$etc/group"; then
        gid=$(awk -F: '{ u[$3] = 1 } END { g = 100; while (g in u) g++; print g }' "$etc/group")
        printf 'sshd:x:%s:\n' "$gid" >>"$etc/group"
    fi
    gid=$(awk -F: '$1 == "sshd" { print $3; exit }' "$etc/group")
    if ! grep -q '^sshd:' "$etc/passwd"; then
        uid=$(awk -F: '{ u[$3] = 1 } END { i = 1000; while (i in u) i++; print i }' "$etc/passwd")
        printf 'sshd:x:%s:%s:sshd user:/packages/%s/.self/data/openssh/empty:/bin/true\n' \
            "$uid" "$gid" "$v" >>"$etc/passwd"
    fi
    if ! grep -q '^sshd:' "$etc/shadow" 2>/dev/null; then
        [ -f "$etc/shadow" ] || (umask 077; : >"$etc/shadow")
        printf 'sshd:!:0::::::0\n' >>"$etc/shadow"
    fi
    echo "sshd user: $(grep '^sshd:' "$etc/passwd")"
}

# Make the system in the current directory (dst/) BackOtter's.
configure() {
    printf 'backotter\n' >system/settings/network/hostname

    # sshd: off until remote-access starts it (net_server starts what
    # network/services lists, and the official image lists sshd); BackOtter's
    # settings first (sshd keeps the first value it reads); no host keys
    # (remote-access makes them, and the boot job deletes them).
    grep -q '^service ssh' system/settings/network/services || die "no sshd in network/services"
    printf '# BackOtter rescue stick: nothing here; remote-access starts sshd.\n' \
        >system/settings/network/services
    { cat ../in/sshd_config.backotter; echo; cat system/settings/ssh/sshd_config; } >sshd_config.new
    mv sshd_config.new system/settings/ssh/sshd_config
    rm -f system/settings/ssh/ssh_host_*
    # sshd's privilege separation user, there from the first boot on.
    sshd_user system/settings/etc system/packages

    # The kernel's log stays off the serial port, as Haiku has it by default:
    # pc_serial leaves out the port the kernel uses, and with it off COM1 is
    # /dev/ports/pc_serial0, where the boot job runs BackOtter's console.
    grep -q '^serial_debug_output false' home/config/settings/kernel/drivers/kernel ||
        die "the official image's kernel settings don't turn serial debug output off"

    # At every boot, before anything else of ours: the boot job (forgets the
    # last boot's remote access, then runs the console on COM1).
    mkdir -p system/settings/launch
    cat >system/settings/launch/backotter <<EOF
# BackOtter rescue stick: see /boot/$lib/boot.
job x-vnd.BackOtter-boot {
	launch /bin/bash /boot/$lib/boot
	requires x-vnd.Haiku-registrar
}
EOF
    # Straight to the desktop: without "Locale settings", a writable boot
    # volume gets the welcome window (language, keymap, "Install Haiku"),
    # as a read-only one always does.  This VM's, from "Try Haiku" with its
    # defaults (English, US-International), as testvm/haiku/install.sh copies
    # them into the test guest.
    for f in "Locale settings" Key_map; do
        [ -f "/boot/home/config/settings/$f" ] || die "this VM has no ~/config/settings/$f"
        copyattr -d "/boot/home/config/settings/$f" home/config/settings/
    done
    # mount_server mounts nothing by itself (docs/design/ro-boot-other.md;
    # MOUNT_SWITCHES above): booting the stick, or plugging a disk into it,
    # never mounts, and so never writes, a volume on another disk.  Tracker's
    # Mount menu still mounts on request; a user who turns automount on in
    # its Mount settings gets that, kept on the stick.
    mount_server_settings home/config/settings/mount_server
    mount_server_check home/config/settings/mount_server "the image"
    echo "mount_server: $MOUNT_SWITCHES all false"
    # On the desktop: the console in a Terminal window.
    cat >>home/config/settings/boot/UserBootscript <<EOF

# BackOtter rescue stick: its console, in a Terminal window.
/boot/system/apps/Terminal -t BackOtter /bin/bash /boot/$lib/console &
EOF
    # Every shell here is uid 0's: a root prompt, as on the other images
    # (Haiku's own ends in "> ").
    mkdir -p system/non-packaged/data/profile.d
    cat >system/non-packaged/data/profile.d/backotter.sh <<'EOF'
# BackOtter rescue stick: every shell is uid 0's, so a root prompt.
PS1='\h:\w# '
EOF

    mkdir -p "$lib" system/non-packaged/bin .disk
    install -m 755 ../in/console ../in/remote-access ../in/boot ../in/on-serial.py "$lib/"
    install -m 755 ../in/rustic-bko ../in/bko-holt system/non-packaged/bin/
    [ ! -f ../in/bko-rescue ] || install -m 755 ../in/bko-rescue system/non-packaged/bin/
    install -m 444 ../in/backotter.json .disk/
}

# list: out/image.img's BFS (partition 1), read-only, as a tar of bfs/.
list() {
    register out/image.img lst_dev 3
    mkdir -p lst/bfs
    mnt -ro -t bfs "$lst_dev/0" lst/bfs
    tar -C lst -cf - bfs
}

# kib_of DIR FIELD: DIR's file system's blocks of stat -f's FIELD (%a free, %b
# all), in KiB.
kib_of() {
    local n
    n=$(stat -f -c "%S $2" "$1") || die "stat -f $1 failed"
    set -- $n
    echo $(( $1 * $2 / 1024 ))
}

# room: out/image.img's BFS, read-only: its free space and the binaries'
# blocks, as refresh-lib.sh's BKO-ROOM line.
room() {
    in=$PWD/in
    . in/refresh-lib.sh
    register out/image.img rm_dev 3
    mkdir -p rm
    mnt -ro -t bfs "$rm_dev/0" rm
    # shellcheck disable=SC2086
    bko_room "$PWD/rm" "$BINDIR" "$(kib_of rm %a)" "$(kib_of rm %b)" $BINS
}

# fsck_clean DEVICE WHEN: checkfs -c of the BFS on DEVICE, mounted read-only
# (Haiku's checkfs checks only a mounted volume), which must find nothing.
fsck_clean() {
    mkdir -p ck
    mnt -ro -t bfs "$1" ck
    if ! checkfs -c ck >fsck.out 2>&1 ||
        ! grep -Eq '^[[:space:]]*[0-9]+ nodes checked' fsck.out ||
        grep -Eq '^[[:space:]]*[1-9][0-9]* blocks (not allocated|already set|could be freed)' fsck.out; then
        cat fsck.out >&2
        die "checkfs $2 the swap: the BFS is not clean"
    fi
    echo "fsck $2: $(grep -E 'nodes checked|blocks (not allocated|already set|could be freed)' fsck.out | tr -s ' \t\n' ' ')"
    unmount ck
    mounts=("${mounts[@]:1}")
}

# refresh: out/image.img, the parent (make-img-bsd.sh puts it there), with the
# binaries and the marker swapped in place in its BFS (img-speed.md §4.2).  The
# MBR, the boot code and the ESP stay as they are; the host writes config.img
# into partition 3.  Haiku's image has no random ids of its own (no GPT, the
# BFS's name is BackOtter's), so the marker and config.img are its id sites.
# The release and the test copy are each refreshed from their own parent, so
# TEST plays no part.
refresh() {
    local f k m rc
    for f in backotter.json bko-holt rustic-bko refresh-lib.sh; do
        [ -e "in/$f" ] || die "no in/$f"
    done
    [ -f out/image.img ] || die "no out/image.img, the parent"
    in=$PWD/in
    . in/refresh-lib.sh
    register out/image.img rf_dev 3
    fsck_clean "$rf_dev/0" before
    mkdir -p rf
    mnt -t bfs "$rf_dev/0" rf
    # A parent from before docs/design/ro-boot-other.md has no mount_server
    # settings, and a refresh changes nothing but the binaries and the marker:
    # refused, so that it is built in full.  (img-one.sh's parent check
    # refuses such a parent first: build.sh is a base input.)
    [ -f rf/home/config/settings/mount_server ] ||
        die "the parent has no home/config/settings/mount_server (built before docs/design/ro-boot-other.md): build it in full"
    mount_server_check rf/home/config/settings/mount_server "the parent"
    # The marker's kernel is the parent's (marker.py was given it): it must
    # still be the hrev of the parent's haiku package.
    set -- rf/system/packages/haiku-r1*.hpkg
    [ $# -eq 1 ] && [ -f "$1" ] || die "expected one haiku package in the parent"
    k=$(hrev "$1")
    m=$(sed -n 's/.*"kernel": "\([^"]*\)".*/\1/p' in/backotter.json)
    [ -n "$k" ] && [ "$k" = "$m" ] || die "the parent's haiku package is $k, its marker says '$m'"
    echo "kernel: $k, as the parent's marker says"
    rc=0
    # shellcheck disable=SC2086
    bko_fit "$PWD/rf" "$BINDIR" "$(kib_of rf %a)" $BINS || rc=$?
    [ $rc -eq 0 ] || exit $rc
    # (A binary new to the parent, bko-rescue, gets the full build's mode, 755.)
    # shellcheck disable=SC2086
    BKO_BIN_MODE=755 bko_swap "$PWD/rf" "$BINDIR" $BINS || die "the swap failed"
    unmount rf
    mounts=("${mounts[@]:1}")
    fsck_clean "$rf_dev/0" after
    diskimage unregister out/image.img >/dev/null
    disks=("${disks[@]:1}")
}

case ${1:-} in
info) info ;;
assemble) assemble ;;
list) list ;;
room) room ;;
refresh) refresh ;;
*) die "usage: build.sh info|assemble|list|room|refresh" ;;
esac
