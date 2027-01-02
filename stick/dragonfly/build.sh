#!/bin/sh
# BackOtter rescue image, DragonFly BSD: make-img-bsd.sh runs this as root in
# a DragonFly VM (see make-img-bsd.sh's header for the contract).
#
#   build.sh info      unpacks and checks the official USB image, prints KERNEL=
#   build.sh assemble  writes out/image.img
#   build.sh list      out/image.img's root, read-only, as a tar on stdout
#   build.sh room      out/image.img's root: its free space (BKO-ROOM)
#   build.sh refresh   out/image.img, the parent, with the binaries, the marker
#                      and the label swapped in place (docs/design/img-speed.md
#                      §4.2): exit 3 when the binaries don't fit
#
# The image is laid out like DragonFly's own USB image (nrelease's mkimg
# target): an MBR with
#   slice 1  type 0xEF, the official image's FAT32 EFI system partition, copied
#            as is (EFI/BOOT/BOOTX64.EFI is DragonFly's boot1.efi)
#   slice 2  type 0x6C, active, a disklabel64 with boot1_64/boot2_64 and one
#            UFS partition "a": the official image's system, read-only
#   slice 3  type 0x0E, BackOtter's config partition (marker.py's config.img,
#            byte for byte)
# Slice 2 is cut to its contents plus some room; the official one is 1.7 GB.
#
# Root is mounted read-only from part-by-label/BKO_<image id without its
# dashes>.a, a disklabel64 label of the image's own, so another DragonFly disk in the machine (the
# official media are all labelled DragonFly_v6.4.2) can't be taken for it.
# /etc, /var, /root and /tmp are tmpfs, the first three filled from the image
# at boot (mount_tmpfs -C).

set -eu
PATH=/sbin:/bin:/usr/sbin:/usr/bin
die() { echo "build.sh: $*" >&2; exit 1; }

ESP_START=63                    # as on the official image
HEADS=256 SECTORS=63            # nrelease's geometry: 16128-sector cylinders
CONFIG_SECTORS=524288           # marker.py's config.img, 256 MiB
ROOM_MB=256                     # free space in the root file system
console_dir=usr/local/lib/backotter
BINS="restic-bko rustic-bko bko-holt bko-rescue"   # in /usr/local/bin; every image has bko-rescue (make-img-bsd.sh)

vns=
mounts=
cleanup() {
    for m in $mounts; do umount "$m" 2>/dev/null || umount -f "$m" 2>/dev/null || true; done
    for v in $vns; do vnconfig -u "$v" 2>/dev/null || true; done
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

# attach FILE VAR: the first free vn device, now backed by FILE, into VAR.
# Not echoed: in a $(...) subshell, vns wouldn't reach the cleanup trap.
attach() {
    for u in 0 1 2 3 4 5 6 7; do
        if vnconfig "vn$u" "$1" 2>/dev/null; then
            vns="vn$u $vns"
            eval "$2=vn\$u"
            return
        fi
    done
    die "no free vn device for $1"
}
mnt() { mount "$@"; eval "mounts=\"\${$#} \$mounts\""; }

# The official image, uncompressed and checked against md5.txt; then mounted
# read-only on src/ (its system, slice 2 "a") with vn device $src_vn.
official() {
    set -- in/*.img.bz2
    [ $# -eq 1 ] && [ -f "$1" ] || die "expected one *.img.bz2 in in/"
    img=${1%.bz2}
    if [ ! -f "$img" ]; then
        bunzip2 -c "$1" >"$img.part"
        mv "$img.part" "$img"
    fi
    want=$(sed -n "s/^MD5 ($(basename "$img")) = //p" in/md5.txt)
    [ -n "$want" ] || die "md5.txt has no $(basename "$img")"
    [ "$(md5 -q "$img")" = "$want" ] || die "$img doesn't match md5.txt"
    attach "$img" src_vn
    mkdir -p src
    mnt -o ro "/dev/${src_vn}s2a" src
}

info() {
    official
    kernel=$(strings src/boot/kernel/kernel | sed -n 's/^DragonFly v\([^ ]*\) .*/\1/p' | head -n 1)
    [ -n "$kernel" ] || die "no version string in the official image's kernel"
    echo "KERNEL=$kernel"
}

# json_field NAME FILE: a top-level string from marker.py's backotter.json.
json_field() { sed -n "s/^  \"$1\": \"\([^\"]*\)\",*\$/\1/p" "$2"; }

assemble() {
    image_id=$(json_field image_id in/backotter.json)
    [ -n "$image_id" ] || die "no image_id in in/backotter.json"
    label=BKO_$(echo "$image_id" | tr -d -)
    official

    # --- The layout ------------------------------------------------------------------
    # Slices 1 and 2 as on the official image: the same ESP, and slice 2 on
    # cylinder boundaries of nrelease's geometry (fdisk rounds to them), sized
    # for the system, our files and ROOM_MB, plus 2 MiB for the disklabel64
    # (its boot area, label and backup label).
    set -- $(fdisk -s "$src_vn" | awk '$1 == "1:" { print $2, $3 } $1 == "2:" { print $2 }')
    [ $# -eq 3 ] && [ "$1" -eq $ESP_START ] || die "the official image's slices aren't as expected"
    esp_sectors=$2 root_start=$3
    cyl=$((HEADS * SECTORS))
    [ $((ESP_START + esp_sectors)) -eq "$root_start" ] && [ $((root_start % cyl)) -eq 0 ] ||
        die "the official image's slice 2 isn't where expected"
    in=$PWD/in
    . in/tools.sh               # bash, ddrescue, nano, rsync and smartctl
    tools_stage
    used_kb=$(du -skx src | cut -f1)
    ours_kb=$(du -skL in/restic-bko in/rustic-bko in/bko-holt in/bko-rescue | awk '{ n += $1 } END { print n }')
    root_sectors=$(( ((used_kb + ours_kb + $(tools_kib)) * 11 / 10 + (ROOM_MB + 2) * 1024) * 2 ))
    root_sectors=$(( (root_sectors + cyl - 1) / cyl * cyl ))
    config_start=$((root_start + root_sectors))
    total=$((config_start + CONFIG_SECTORS))
    truncate -s $((total * 512)) out/image.img
    attach out/image.img dst_vn

    # The MBR's boot code, then the slices.  Slice 3 can't end on a cylinder
    # boundary (524288 isn't a multiple of 63), so fdisk sets it alone with a
    # geometry of one-sector cylinders, which it then doesn't round to; its
    # CHS fields become all ones (LBA only), as for any slice past cylinder
    # 1023.  fdisk -f changes only the slices it's given.
    # Quietly: fdisk warns about the blank disk's table and the geometries.
    fdisk -b src/boot/mbr -IB "$dst_vn" >fdisk.log 2>&1 </dev/null || { cat fdisk.log >&2; die "fdisk -IB failed"; }
    cat >fdisk.conf <<EOF
g c$((total / cyl)) h$HEADS s$SECTORS
p 1 239 $ESP_START $esp_sectors
p 2 108 $root_start $root_sectors
p 3 0 0 0
p 4 0 0 0
a 2
EOF
    fdisk -f fdisk.conf "$dst_vn" >fdisk.log 2>&1 </dev/null || { cat fdisk.log >&2; die "fdisk -f failed"; }
    printf 'g c%s h1 s1\np 3 14 %s %s\n' $total $config_start $CONFIG_SECTORS >fdisk3.conf
    fdisk -f fdisk3.conf "$dst_vn" >fdisk.log 2>&1 </dev/null || { cat fdisk.log >&2; die "fdisk -f failed"; }
    got=$(fdisk -s "$dst_vn" | awk '$1 ~ /^[1-4]:$/ { print $1, $2, $3, $4, $5 }' | tr '\n' ' ')
    want="1: $ESP_START $esp_sectors 0xef 0x00 2: $root_start $root_sectors 0x6c 0x80 3: $config_start $CONFIG_SECTORS 0x0e 0x00 "
    [ "$got" = "$want" ] || die "fdisk made slices '$got', not '$want'"

    # --- Slice 1: the official ESP; slice 3: the config partition -----------------
    dd if="/dev/${src_vn}s1" of="/dev/${dst_vn}s1" bs=1m 2>/dev/null
    [ $(wc -c <in/config.img) -eq $((CONFIG_SECTORS * 512)) ] || die "config.img isn't $CONFIG_SECTORS sectors"
    dd if=in/config.img of="/dev/${dst_vn}s3" bs=1m 2>/dev/null

    # --- Slice 2: disklabel64, boot code, UFS ---------------------------------------
    disklabel64 -w -r "${dst_vn}s2" auto
    disklabel64 -r "${dst_vn}s2" | sed "s/^label:.*/label: $label/" >label.txt
    echo 'a: * * 4.2BSD' >>label.txt
    disklabel64 -R -r "${dst_vn}s2" label.txt
    disklabel64 -B -b src/boot/boot1_64 -s src/boot/boot2_64 "${dst_vn}s2"
    newfs -m 0 "/dev/${dst_vn}s2a" >/dev/null
    mkdir -p dst
    mnt "/dev/${dst_vn}s2a" dst
    cpdup -i0 src dst
    (cd dst; configure)
    mounts="dst/dev $mounts"    # the check's, if a signal stops it
    tools_install "$PWD/dst"
    df -h dst | tail -n 1 | awk '{ print "Root file system: " $3 " used, " $4 " free" }'
}

# Make the system in the current directory (dst/) BackOtter's.
configure() {
    # Gone: the installer (a passwordless uid-0 account, and the prompt that
    # points at it); /firstboot, which rc removes (read-only here); and
    # rc.d/pfi, which at every boot looks for a pfi.conf on CDs and then on
    # slice 1 of da0, da1 and da8 (da0s1 is often the machine's own ESP),
    # and from one runs scripts and installs root's authorized_keys.
    sed -i '' -e '/^installer:/d' etc/master.passwd
    # Root needs no password at the console (getty starts BackOtter's console
    # as root); remote-access sets one for su.
    sed -i '' -e 's/^root::/root:*:/' etc/master.passwd
    pwd_mkdb -p -d etc etc/master.passwd
    printf '\nBackOtter rescue stick\n\n' >etc/issue
    rm -f firstboot etc/rc.d/pfi

    cat >etc/fstab <<EOF
/dev/part-by-label/$label.a	/	ufs	ro,noatime	0	0
tmpfs	/etc	tmpfs	rw,-C	0	0
tmpfs	/var	tmpfs	rw,-C	0	0
tmpfs	/root	tmpfs	rw,-C	0	0
tmpfs	/tmp	tmpfs	rw	0	0
proc	/proc	procfs	rw	0	0
EOF
    cat >>etc/rc.conf <<'EOF'

# BackOtter rescue stick: root stays read-only (/etc, /var, /root and /tmp
# are in memory), DHCP on every interface, sshd only once someone turns on
# remote access from the console.
hostname="backotter"
root_rw_mount="NO"
dhcpcd_enable="YES"
sshd_enable="NO"
dumpdev="NO"
EOF

    # The loader and the kernel's console on the screen, as DragonFly's
    # defaults have them: its kernel has one console, and boot_serial would
    # move it to COM1, leaving a PC's screen blank until BackOtter's console
    # (and a panic or mountroot prompt unseen).  Nothing before getty reaches
    # COM1 (boot2 uses it only if a /boot.config asks); getty runs BackOtter's
    # console there.
    {
        echo 'dm_load="YES"'
        echo "vfs.root.mountfrom=\"ufs:part-by-label/$label.a\""
        if [ "${TEST:-0}" = 1 ]; then echo 'autoboot_delay="2"'; fi
    } >boot/loader.conf

    # BackOtter's console instead of login, on the screen and COM1 (if the
    # machine has one), as root: getty's al= logs in by itself and runs lo=.
    # COM1 at 115200 baud, as DragonFly's own ttys has its ttyd0 (std.115200)
    # and the other images' serial consoles run: nothing before getty uses
    # the port, so no loader or kernel speed has to match (rescue-tui.md's
    # open question 2; images before it ran 9600).
    # ttyv1-ttyv7 log root straight into a shell (DragonFly's own al.Pc), as
    # tty2-tty6 do on the Linux image; the official image has no ttyv1.
    cat >>etc/gettytab <<EOF

#
# BackOtter rescue stick: its console instead of login(1), as root.
#
bko.Pc:\\
	:al=root:lo=/$console_dir/console:tc=Pc:
bko.115200:\\
	:al=root:lo=/$console_dir/console:nc:tc=std.115200:
EOF
    awk -v OFS='\t' '
        /^ttyv0[ \t]/ {
            print "ttyv0", "\"/usr/libexec/getty bko.Pc\"", "cons25", "on  secure ifexists"
            for (i = 1; i <= 7; i++)
                print "ttyv" i, "\"/usr/libexec/getty al.Pc\"", "cons25", "on  secure ifexists"
            next
        }
        /^ttyv[1-7][ \t]/ { next }
        /^ttyd0[ \t]/ { print "ttyd0", "\"/usr/libexec/getty bko.115200\"", "dialup", "on  secure ifexists"; next }
        { print }' etc/ttys >etc/ttys.new
    mv etc/ttys.new etc/ttys
    [ "$(grep -c '^ttyv0.*getty bko.Pc"' etc/ttys)" = 1 ] && [ "$(grep -c '^ttyd0.*getty bko.115200"' etc/ttys)" = 1 ] &&
        [ "$(grep -c '^ttyv[1-7].*getty al.Pc"' etc/ttys)" = 7 ] || die "couldn't change etc/ttys"

    # sshd: BackOtter's settings first (sshd keeps the first value it reads),
    # and no host keys: remote-access makes them on the stick.
    { cat ../in/sshd_config.backotter; echo; cat etc/ssh/sshd_config; } >etc/ssh/sshd_config.new
    mv etc/ssh/sshd_config.new etc/ssh/sshd_config
    rm -f etc/ssh/ssh_host_*

    # /mnt/bko-target: where bko-holt load mounts what it restores (its
    # default --target), which the read-only root can't make at run time.
    mkdir -p "$console_dir" .disk mnt/bko-target
    install -m 755 ../in/console ../in/remote-access "$console_dir/"
    install -m 755 ../in/restic-bko usr/local/bin/
    install -m 755 ../in/rustic-bko usr/local/bin/
    install -m 755 ../in/bko-holt usr/local/bin/
    install -m 755 ../in/bko-rescue usr/local/bin/
    install -m 444 ../in/backotter.json .disk/
}

# list: out/image.img's root (slice 2, partition a), read-only, as a tar.
list() {
    attach out/image.img lst_vn
    mkdir -p lst/root
    mnt -o ro "/dev/${lst_vn}s2a" lst/root
    tar -C lst -cf - root
}

# room: out/image.img's root, read-only: its free space (its size less what is
# used) and the binaries' blocks, as refresh-lib.sh's BKO-ROOM line.  ROOM_MB
# keeps it well over the headroom rule's max(64 MiB, half the binaries' size)
# (img-speed.md §4.2), which make-img-bsd.sh checks.
room() {
    in=$PWD/in
    . in/refresh-lib.sh
    attach out/image.img rm_vn
    mkdir -p rm/root
    mnt -o ro "/dev/${rm_vn}s2a" rm/root
    # shellcheck disable=SC2046
    set -- $(df -k rm/root | awk 'NR == 2 { print $2 - $3, $2 }')
    # shellcheck disable=SC2086
    bko_room rm/root /usr/local/bin "$1" "$2" $BINS
}

# fsck_clean VN WHEN: fsck -n of the root, which must check all five phases
# and find nothing (its exit status is 0 even for a device that isn't there).
fsck_clean() {
    fsck -n "/dev/${1}s2a" >fsck.out 2>&1 || { cat fsck.out >&2; die "fsck $2 the swap failed"; }
    # (Its summary, "N files, N used, N free", may come before the phases: stdout.)
    if ! grep -q '^\*\* Phase 5' fsck.out || ! grep -q '[0-9] files, [0-9]* used, [0-9]* free' fsck.out ||
        grep -q '? no$' fsck.out; then
        cat fsck.out >&2
        die "fsck $2 the swap: the root is not clean"
    fi
    echo "fsck $2: $(grep -o '[0-9]* files, [0-9]* used, [0-9]* free' fsck.out | head -n 1)"
}

# label_of VN: slice 2's disklabel64 label.
label_of() { disklabel64 -r "${1}s2" | sed -n 's/^label: *//p'; }

# relabel VN LABEL: slice 2's disklabel64 given LABEL and a new disk id and
# storage UUID for partition a, as a full build's `disklabel64 -w` draws them
# (img-speed.md D2): only the label's sectors change, not the boot code.
relabel() {
    disklabel64 -r "${1}s2" >label-old.txt
    sed -e "s/^label:.*/label: $2/" -e "s/^diskid: .*/diskid: $(uuidgen)/" \
        -e "s/^\(  a-stor_uuid:\) .*/\1 $(uuidgen)/" label-old.txt >label.txt
    [ "$(grep -c -e '^label: ' -e '^diskid: ' -e '^  a-stor_uuid: ' label.txt)" = 3 ] ||
        die "slice 2's disklabel64 has no label, diskid or a-stor_uuid line to rewrite"
    disklabel64 -R -r "${1}s2" label.txt
    disklabel64 -r "${1}s2" >label-new.txt
    [ "$(label_of "$1")" = "$2" ] || die "slice 2's label is not $2 after disklabel64 -R"
    for k in '^diskid: ' '^  a-stor_uuid: '; do
        [ "$(grep "$k" label-old.txt)" != "$(grep "$k" label-new.txt)" ] &&
            [ "$(grep "$k" label.txt)" = "$(grep "$k" label-new.txt)" ] || die "disklabel64 -R didn't take the new '$k'"
        echo "id: $(grep "$k" label-new.txt | sed 's/^ *//')"
    done
}

# id_site FILE OLD NEW: OLD, the parent's label, rewritten to NEW in FILE, in
# place (its inode, owner and mode kept); it must name OLD once and NEW after.
id_site() {
    [ "$(grep -c "$2" "$1")" = 1 ] || die "${1#mnt/} doesn't name the parent's label $2 once"
    sed "s/$2/$3/" "$1" >id-site.tmp
    cat id-site.tmp >"$1"
    [ "$(grep -c "$3" "$1")" = 1 ] && ! grep -q "$2" "$1" || die "couldn't rewrite ${1#mnt/}"
    echo "id: ${1#mnt/} names $3"
}

# refresh: out/image.img, the parent (make-img-bsd.sh puts it there), with the
# binaries and the marker swapped in place in its root, and its id sites (the
# disklabel64 label, and etc/fstab and boot/loader.conf, which mount root by
# it) given the new image id (img-speed.md §4.2, D2).  The MBR, the ESP and
# slice 2's boot code stay as they are; the host writes config.img into slice
# 3.  Only the release image is refreshed (the test copy is a copy of it), so
# TEST plays no part.
refresh() {
    in=$PWD/in
    for f in backotter.json bko-holt refresh-lib.sh; do
        [ -e "in/$f" ] || die "no in/$f"
    done
    [ -f out/image.img ] || die "no out/image.img, the parent"
    . in/refresh-lib.sh
    image_id=$(json_field image_id in/backotter.json)
    [ -n "$image_id" ] || die "no image_id in in/backotter.json"
    label=BKO_$(echo "$image_id" | tr -d -)
    attach out/image.img img_vn
    old=$(label_of "$img_vn")
    case $old in BKO_????????????????????????????????) ;; *) die "the parent's slice 2 is labelled '$old', not BKO_<32 hex>" ;; esac
    [ "$old" != "$label" ] || die "the new image id is the parent's"
    fsck_clean "$img_vn" before
    mkdir -p mnt
    mount -o noatime "/dev/${img_vn}s2a" mnt
    mounts="mnt $mounts"
    # The marker's kernel is the parent's (marker.py was given it): it must
    # still be the parent's /boot/kernel/kernel.
    k=$(strings mnt/boot/kernel/kernel | sed -n 's/^DragonFly v\([^ ]*\) .*/\1/p' | head -n 1)
    m=$(json_field kernel in/backotter.json)
    [ -n "$k" ] && [ "$k" = "$m" ] || die "the parent's kernel is DragonFly '$k', its marker says '$m'"
    echo "kernel: $k, as the parent's marker says"
    # shellcheck disable=SC2046
    set -- $(df -k mnt | awk 'NR == 2 { print $2 - $3 }')
    rc=0
    # shellcheck disable=SC2086
    bko_fit mnt /usr/local/bin "$1" $BINS || rc=$?
    [ $rc -eq 0 ] || exit $rc
    # shellcheck disable=SC2086
    BKO_BIN_MODE=755 bko_swap mnt /usr/local/bin $BINS || die "the swap failed"
    id_site mnt/etc/fstab "$old" "$label"
    id_site mnt/boot/loader.conf "$old" "$label"
    sync
    umount mnt
    mounts=$(echo " $mounts " | sed 's/ mnt / /')
    relabel "$img_vn" "$label"
    fsck_clean "$img_vn" after
    [ -e "/dev/part-by-label/$label.a" ] || die "no /dev/part-by-label/$label.a after the relabel"
}

case ${1:-} in
info) info ;;
assemble) assemble ;;
list) list ;;
room) room ;;
refresh) refresh ;;
*) die "usage: build.sh info|assemble|list|room|refresh" ;;
esac
