#!/bin/sh
# BackOtter's rescue image for OpenBSD: run by make-img-bsd.sh as root in a VM
# of OpenBSD with the comp set (cc), in a directory of its own holding in/
# and out/ (see make-img-bsd.sh's header, and README.md here).
#
#   build.sh info       KERNEL=, from the kernel the image gets
#   build.sh assemble   out/image.img
#   build.sh list       out/image.img's root, read-only, as a tar on stdout
#   build.sh room       out/image.img's root: its free space (BKO-ROOM)
#   build.sh refresh    out/image.img, the parent, with the binaries and the
#                       marker swapped in place, a new DUID in its disklabel
#                       and /etc/fstab (docs/design/img-speed.md §4.2): exit 3
#                       when they don't fit
#
# OpenBSD has no live system, so this makes one the way the installer makes
# a system: the base set, bsd.mp as /bsd, the etc set (inside base) for /etc,
# MAKEDEV for /dev.  Then the release's errata, as syspatch would install
# them: each in/syspatchNN-*.tgz in turn, its files over the root's (only
# those the root has: no X11, no comp set), its kernel objects into the
# base's relink kit, from which GENERIC.MP is linked anew (as syspatch's
# reorder_kernel does) whenever a patch changed the kernel.  The kernel's
# boot-time softraid assembly is patched out (no_boot_assembly below, and
# docs/design/ro-boot-other.md).  The root stays read-only: /etc/rc is patched not to
# remount it read-write nor relink the kernel, and /etc, /var, /dev, /tmp,
# /root and /home become memory file systems at boot.
#
# The image, in 512-byte sectors, an MBR (OpenBSD's) with:
#   slot 0  ESP, FAT, with efi/boot/BOOTX64.EFI and BOOTIA32.EFI  (UEFI)
#   slot 1  the config partition, FAT16, config.img as is
#   slot 3  OpenBSD's, active, with biosboot (BIOS) and the disklabel:
#           a = the root FFS, i = the ESP, j = the config partition

set -eu
umask 022
PATH=/sbin:/bin:/usr/sbin:/usr/bin
die() { echo "openbsd/build.sh: $*" >&2; exit 1; }

ESP_START=2048 ESP_SIZE=32768           # 1 MiB in, 16 MiB
CFG_START=34816 CFG_SIZE=524288         # marker.py's 256 MiB
ROOT_START=$((CFG_START + CFG_SIZE))    # 559104, 1 MiB aligned; to the end of the image
LIB=/usr/local/lib/backotter
BINS="restic-bko rustic-bko bko-holt bko-rescue"   # in /usr/local/bin; every image has bko-rescue (make-img-bsd.sh)
HEADROOM_MIN_KIB=65536                  # the root's free space: at least this (img-speed.md §4.2)
in=$PWD/in                              # (stick/bsd/refresh-lib.sh's)

# kernel_version KERNEL: as uname -rv prints it, "8.0 GENERIC.MP#84".
kernel_version() {
    grep -a -o 'OpenBSD [0-9.]* ([A-Z.]*) #[0-9]*' "$1" | head -n 1 |
        sed 's/^OpenBSD \([0-9.]*\) (\([A-Z.]*\)) /\1 \2/'
}

# No softraid assembly at boot (docs/design/ro-boot-other.md, "OpenBSD: the
# plan").  sr_attach (sys/dev/softraid.c) calls sr_boot_assembly once, and
# nothing else calls it: it assembles every softraid volume on the machine's
# disks and rewrites each chunk's metadata (its ondisk counter, device names,
# shutdown state), which the zoo measured.  GENERIC has no knob for it, and
# disabling softraid0 would take bioctl away, which bko-holt load needs for
# CRYPTO volumes (bioctl -c C).  So the image's /bsd has that one call made a
# 5-byte NOP; bioctl -c (sr_bio_ioctl) assembles and creates volumes without
# it, and sr_disk_attach, for disks that appear later, never assembles.  The
# patched kernel is the one that boots every time: the image can't relink it.
# Every step is checked and the build dies on any surprise (the call inlined,
# a function renamed, more than one call).  The ELF is read with od, awk and dd.
SR_ATTACH=sr_attach
SR_BOOT=sr_boot_assembly

# un N FILE OFFSET COUNT: COUNT little-endian N-byte words of FILE from
# OFFSET, in decimal (od pads with zeros), one a line.
un() {
    od -An -v -t "u$1" -j "$3" -N $(($4 * $1)) "$2" | awk '{ for (i = 1; i <= NF; i++) print $i + 0 }'
}
u4() { un 4 "$@"; }

# sr_funcs KERNEL: SR_ATTACH and SR_BOOT in KERNEL, an uncompressed amd64
# ELF64 file, a line each: "NAME OFFSET SIZE ADDR_LO ADDR_HI", the function's
# file offset, its size and the two 32-bit halves of its address.  Dies
# unless the symbol table names each exactly once, a function inside .text.
sr_funcs() {
    k=$1 t=$PWD/elf
    rm -rf "$t"; mkdir -p "$t"
    # \177ELF, ELFCLASS64, ELFDATA2LSB; gzip's 31 139 is a compressed kernel.
    # shellcheck disable=SC2046
    set -- $(un 1 "$k" 0 6)
    [ "$*" = "127 69 76 70 2 1" ] || die "$k is not an uncompressed little-endian ELF64 file (it begins $*)"
    # shellcheck disable=SC2046
    set -- $(un 2 "$k" 18 1) $(u4 "$k" 40 2) $(un 2 "$k" 58 3)
    [ "$1" = 62 ] || die "$k is not an amd64 ELF (e_machine $1)"
    [ "$3" = 0 ] && [ "$4" = 64 ] && [ "$5" -gt 0 ] && [ "$6" -lt "$5" ] ||
        die "$k: section headers at $2+$3<<32, $5 of $4 bytes, names in $6: not as expected"
    shoff=$2 shnum=$5 shstrndx=$6
    # One line a section: INDEX NAME TYPE FLAGS ADDR_LO ADDR_HI OFF_LO OFF_HI SIZE_LO SIZE_HI LINK.
    u4 "$k" "$shoff" $((shnum * 16)) | awk '{ w[n++] = $1 }
        END { for (s = 0; s * 16 < n; s++) { b = s * 16
            print s, w[b], w[b+1], w[b+2], w[b+4], w[b+5], w[b+6], w[b+7], w[b+8], w[b+9], w[b+10] } }' >"$t/sh"
    [ "$(wc -l <"$t/sh")" -eq "$shnum" ] || die "$k: short section header table"
    # The names: NAME's string in the section-name table, appended to each line.
    # shellcheck disable=SC2046
    set -- $(awk -v i="$shstrndx" '$1 == i { print $7, $8, $9, $10 }' "$t/sh")
    [ "$2" = 0 ] && [ "$4" = 0 ] || die "$k: section names past 4 GiB"
    un 1 "$k" "$1" "$3" | awk -v F="$t/sh" '
        { b[n++] = $1 }
        END { while ((getline l < F) > 0) { split(l, f, " "); s = ""
                for (p = f[2]; p < n && b[p] != 0; p++) s = s sprintf("%c", b[p])
                print l, (s == "" ? "-" : s) } }' >"$t/shn"
    [ "$(awk '$3 == 2' "$t/shn" | wc -l)" -eq 1 ] || die "$k: not one symbol table (stripped?)"
    # shellcheck disable=SC2046
    set -- $(awk '$3 == 2 { print $7, $8, $9, $10, $11 }' "$t/shn")
    [ "$2" = 0 ] && [ "$4" = 0 ] && [ $(($3 % 24)) = 0 ] || die "$k: an odd symbol table"
    symoff=$1 symsize=$3
    # shellcheck disable=SC2046
    set -- $(awk -v i="$5" '$1 == i && $3 == 3 { print $7, $8, $9, $10 }' "$t/shn")
    [ $# = 4 ] && [ "$2" = 0 ] && [ "$4" = 0 ] || die "$k: the symbol table's strings aren't a string table"
    # Every offset in the string table where "NAME\0" starts, for both names
    # (the linker may share a tail, so a longer name ending in one counts
    # too): "OFFSET NAME".  dd reads whole 64 KiB blocks from the one
    # holding the table's start; awk counts from there.
    bs=65536
    dd if="$k" bs=$bs skip=$(($1 / bs)) count=$(( ($1 % bs + $3 + bs - 1) / bs )) status=none |
        tr '\000' '\n' | LC_ALL=C awk -v base=$(($1 % bs)) -v size="$3" -v names="$SR_ATTACH $SR_BOOT" '
        BEGIN { nn = split(names, nm, " ") }
        { for (i = 1; i <= nn; i++) { l = length(nm[i])
              if (length($0) >= l && substr($0, length($0) - l + 1) == nm[i]) {
                  o = off + length($0) - l - base
                  if (o >= 0 && o + l < size) print o, nm[i] } }
          off += length($0) + 1 }' >"$t/names"
    for n in $SR_ATTACH $SR_BOOT; do
        awk -v n=$n '$2 == n' "$t/names" | grep -q . || die "$k: no symbol $n (a release that renamed it?)"
    done
    # The symbols with those names: NAME INFO SHNDX VALUE_LO VALUE_HI SIZE_LO SIZE_HI.
    u4 "$k" "$symoff" $((symsize / 4)) | awk -v F="$t/names" '
        BEGIN { while ((getline l < F) > 0) { split(l, f, " "); want[f[1]] = f[2] } }
        { w[n++ % 6] = $1; if (n % 6 == 0 && (w[0] in want))
            print want[w[0]], w[1] % 256, int(w[1] / 65536), w[2], w[3], w[4], w[5] }' >"$t/syms"
    for n in $SR_ATTACH $SR_BOOT; do
        c=$(awk -v n=$n '$1 == n' "$t/syms" | wc -l | tr -d ' ')
        [ "$c" = 1 ] || die "$k: $c symbols named $n, not one"
        # shellcheck disable=SC2046
        set -- $(awk -v n=$n '$1 == n' "$t/syms")
        [ $(($2 % 16)) = 2 ] && [ "$6" -gt 0 ] && [ "$7" = 0 ] ||
            die "$k: $n is not a function with a size (st_info $2, size $6+$7<<32)"
        vlo=$4 vhi=$5 size=$6
        # shellcheck disable=SC2046
        set -- $(awk -v i="$3" '$1 == i { print $3, $4, $5, $6, $7, $8, $9, $10, $12 }' "$t/shn")
        [ "${9:-}" = .text ] && [ "$1" = 1 ] && [ $(($2 & 4)) = 4 ] ||
            die "$k: $n is in section '${9:-?}' (type ${1:-?}, flags ${2:-?}), not an executable .text"
        [ "$vhi" = "$4" ] && [ "$6" = 0 ] && [ "$8" = 0 ] && [ "$vlo" -ge "$3" ] &&
            [ $((vlo + size)) -le $(($3 + $7)) ] ||
            die "$k: $n at $vhi:$vlo, $size bytes, is not inside .text ($4:$3, $7 bytes)"
        echo "$n $(($5 + vlo - $3)) $size $vlo $vhi"
    done
    rm -rf "$t"
}

# boot_calls KERNEL OUT: into OUT, the file offset of every 5-byte call rel32
# (e8) in SR_ATTACH's bytes whose target is SR_BOOT, one a line.
boot_calls() {
    sr_funcs "$1" >"$2.funcs"
    # shellcheck disable=SC2046
    set -- "$1" "$2" $(awk -v n=$SR_ATTACH '$1 == n { print $2, $3, $4, $5 }' "$2.funcs") \
        $(awk -v n=$SR_BOOT '$1 == n { print $4, $5 }' "$2.funcs")
    [ $# = 8 ] || die "$1: can't read $SR_ATTACH and $SR_BOOT"
    # (A call reaches 2 GiB either way: both in .text, so the same high half.)
    [ "$6" = "$8" ] || die "$1: $SR_ATTACH and $SR_BOOT have different high halves ($6, $8)"
    un 1 "$1" "$3" "$4" | awk -v o="$3" -v a="$5" -v b="$7" '
        { c[n++] = $1 }
        END { for (i = 0; i + 5 <= n; i++) if (c[i] == 232) {
                r = c[i+1] + c[i+2] * 256 + c[i+3] * 65536 + c[i+4] * 16777216
                if (r >= 2147483648) r -= 4294967296
                if (a + i + 5 + r == b) print o + i } }' >"$2"
    rm -f "$2.funcs"
}

# no_boot_assembly KERNEL: SR_ATTACH's one call to SR_BOOT in KERNEL becomes
# the 5-byte NOP (nopl 0(%rax,%rax,1), 0f 1f 44 00 00), read back.
no_boot_assembly() {
    k=$1
    cp -p "$k" "$k.stock"
    boot_calls "$k" calls.before
    c=$(wc -l <calls.before | tr -d ' ')
    [ "$c" = 1 ] || die "$k: $c calls to $SR_BOOT in $SR_ATTACH, not one (inlined? a new softraid.c?)"
    off=$(cat calls.before)
    was=$(od -An -v -t x1 -j "$off" -N 5 "$k" | tr -s ' \n' ' ' | sed 's/^ //; s/ $//')
    printf '\017\037\104\000\000' | dd of="$k" bs=1 seek="$off" count=5 conv=notrunc status=none ||
        die "can't write $k"
    boot_calls "$k" calls.after
    [ ! -s calls.after ] || die "$k: still calls $SR_BOOT at $(tr '\n' ' ' <calls.after)after the write"
    now=$(od -An -v -t x1 -j "$off" -N 5 "$k" | tr -s ' \n' ' ' | sed 's/^ //; s/ $//')
    [ "$now" = "0f 1f 44 00 00" ] || die "$k: offset $off reads '$now' after the write"
    # cmp -l: every byte that differs from the stock kernel's (1-based), and
    # exactly those of the five that the NOP changed.
    cmp -l "$k.stock" "$k" >cmp.out || :
    nd=$(echo "$was" | awk '{ split("0f 1f 44 00 00", n, " "); for (i = 1; i <= 5; i++) if ($i != n[i]) c++; print c + 0 }')
    awk -v o="$off" -v w="$nd" '$1 >= o + 1 && $1 <= o + 5 { in5++ } END { exit !(NR == w && in5 == w && w > 0) }' cmp.out ||
        { head -n 20 cmp.out >&2; die "$k: cmp with the stock kernel shows $(wc -l <cmp.out | tr -d ' ') bytes, not the NOP's $nd at $off"; }
    rm -f "$k.stock" calls.before calls.after cmp.out
    # (info runs this, and its output is make-img-bsd.sh's to parse: assemble
    # prints the line again from kernel-patch.txt, for the build log.)
    echo "Kernel: $SR_ATTACH's call to $SR_BOOT at offset $off, $was -> $now (cmp: $nd bytes, all in it)" |
        tee kernel-patch.txt
}

# headroom: the root's free space the headroom rule asks, in KiB: max(64 MiB,
# half the binaries' size).
headroom() {
    b=0
    for n in $BINS; do
        [ ! -f "in/$n" ] || b=$((b + ($(wc -c <"in/$n") + 1023) / 1024))
    done
    if [ $((b / 2)) -gt $HEADROOM_MIN_KIB ]; then echo $((b / 2)); else echo $HEADROOM_MIN_KIB; fi
}

# list: out/image.img's root (disklabel partition a), read-only, as a tar.
list() {
    mkdir -p lst/root
    vnd=$(vnconfig out/image.img)
    trap 'umount lst/root 2>/dev/null; vnconfig -u "$vnd" 2>/dev/null' EXIT
    mount -r "/dev/${vnd}a" lst/root
    tar -C lst -cf - root
    umount lst/root
    vnconfig -u "$vnd"
    trap - EXIT
}

# room: out/image.img's root, read-only: its free space (size less what is
# used) and the binaries' blocks, as refresh-lib.sh's BKO-ROOM line.
room() {
    . in/refresh-lib.sh
    mkdir -p rmt/root
    vnd=$(vnconfig out/image.img)
    trap 'umount rmt/root 2>/dev/null; vnconfig -u "$vnd" 2>/dev/null' EXIT
    mount -r "/dev/${vnd}a" rmt/root
    # shellcheck disable=SC2046
    set -- $(df -k rmt/root | awk 'NR == 2 { print $2 - $3, $2 }')
    # shellcheck disable=SC2086
    bko_room "$PWD/rmt/root" /usr/local/bin "$1" "$2" $BINS
    umount rmt/root
    vnconfig -u "$vnd"
    trap - EXIT
}

# fsck_clean WHEN: fsck_ffs -n -f of the root ($vnd's a), which must find
# nothing: no error, and no question it answered no to.
fsck_clean() {
    fsck_ffs -n -f "/dev/r${vnd}a" >fsck.out 2>&1 && ! grep -q '? no$' fsck.out ||
        { cat fsck.out >&2; die "fsck_ffs $1 the swap: the root is not clean"; }
    echo "fsck $1: $(tail -n 1 fsck.out)"
}

# refresh: out/image.img, the parent (make-img-bsd.sh puts it there), with the
# binaries and the marker swapped in place in its root (img-speed.md §4.2),
# and a new DUID (D2): in the disklabel (the label editor's i, its other
# lines checked to be the parent's) and in /etc/fstab, which mounts the root by
# it, rewritten in place.  The MBR, the ESP and the boot code stay as they
# are; the host writes config.img into its partition.  Only the release image
# is refreshed (the test copy is a copy of it), so TEST plays no part.
refresh() {
    for f in backotter.json bko-holt refresh-lib.sh; do
        [ -e "in/$f" ] || die "no in/$f"
    done
    [ -f out/image.img ] || die "no out/image.img, the parent"
    . in/refresh-lib.sh
    mkdir -p mnt
    vnd=$(vnconfig out/image.img)
    trap 'umount mnt 2>/dev/null; vnconfig -u "$vnd" 2>/dev/null' EXIT
    disklabel "$vnd" >label.before
    old=$(sed -n 's/^duid: //p' label.before)
    [ -n "$old" ] && [ "$old" != 0000000000000000 ] || die "the parent's disklabel has no DUID"
    new=
    while [ -z "$new" ] || [ "$new" = "$old" ] || [ "$new" = 0000000000000000 ]; do
        new=$(od -An -tx1 -N8 /dev/urandom | tr -d ' \n')
    done
    fsck_clean before
    mount "/dev/${vnd}a" mnt
    # The marker's kernel is the parent's (marker.py was given it): it must
    # still be the parent's /bsd.
    k=$(kernel_version mnt/bsd)
    m=$(sed -n 's/.*"kernel": "\([^"]*\)".*/\1/p' in/backotter.json)
    [ -n "$k" ] && [ "$k" = "$m" ] || die "the parent's /bsd is OpenBSD '$k', its marker says '$m'"
    echo "kernel: $k, as the parent's marker says"
    # A parent whose /bsd still assembles softraid volumes at boot predates
    # ro-boot-other.md's OpenBSD plan: a refresh swaps binaries, not the
    # kernel (img_inputs.py parent refuses it first, as this file is in its
    # base digest).
    boot_calls mnt/bsd calls.parent
    [ ! -s calls.parent ] ||
        die "the parent's /bsd still calls $SR_BOOT from $SR_ATTACH: build it in full (ro-boot-other.md)"
    rm -f calls.parent
    echo "kernel: $SR_ATTACH makes no call to $SR_BOOT"
    [ "$(cat mnt/etc/fstab)" = "$old.a / ffs ro 0 0" ] ||
        die "the parent's /etc/fstab doesn't mount the root by its DUID $old: $(cat mnt/etc/fstab)"
    # shellcheck disable=SC2046
    set -- $(df -k mnt | awk 'NR == 2 { print $2 - $3 }')
    rc=0
    # shellcheck disable=SC2086
    bko_fit "$PWD/mnt" /usr/local/bin "$1" $BINS || rc=$?
    if [ $rc -ne 0 ]; then
        umount mnt; vnconfig -u "$vnd"; trap - EXIT
        exit $rc
    fi
    BKO_BIN_MODE=755            # a binary the parent lacks, as assemble installs it
    # shellcheck disable=SC2086
    bko_swap "$PWD/mnt" /usr/local/bin $BINS || die "the swap failed"
    echo "$new.a / ffs ro 0 0" >mnt/etc/fstab       # (the same inode)
    echo "refresh: /etc/fstab mounts the root by $new"
    sync
    umount mnt
    # The label editor's i (disklabel -R would draw a DUID of its own, whatever
    # its file says).
    printf 'i\n%s\nw\nq\n' "$new" | disklabel -E "$vnd" >label.edit 2>&1 ||
        { cat label.edit >&2; die "disklabel -E couldn't set the DUID"; }
    disklabel "$vnd" >label.after
    [ "$(sed -n 's/^duid: //p' label.after)" = "$new" ] || { cat label.edit >&2; die "the disklabel's DUID isn't $new"; }
    sed '/^duid: /d' label.before >label.b
    sed '/^duid: /d' label.after >label.a
    cmp -s label.b label.a || { diff label.b label.a >&2 || :; die "the label editor changed more than the DUID"; }
    echo "disklabel: DUID $old -> $new, the rest as it was"
    fsck_clean after
    vnconfig -u "$vnd"
    trap - EXIT
}

# The parent's subcommands, which read no media.
cmd=${1:-}
case $cmd in
list) list; exit 0 ;;
room) room; exit 0 ;;
refresh) refresh; exit 0 ;;
esac

# The release's sets, checked again here against SHA256.sig with this
# system's copy of the release's key.
set -- in/base[0-9][0-9].tgz
[ $# -eq 1 ] && [ -f "$1" ] || die "need exactly one in/baseNN.tgz"
base=${1#in/}
r=${base#base}; r=${r%.tgz}
key=/etc/signify/openbsd-$r-base.pub
[ -f $key ] || die "no $key: this VM's OpenBSD doesn't know release $r"
(cd in && signify -C -q -p $key -x SHA256.sig "$base" bsd.mp) ||
    die "$base or bsd.mp doesn't match SHA256.sig"
patches=$(cd in && ls syspatch$r-*.tgz 2>/dev/null | sort) || true
if [ -n "$patches" ]; then
    skey=/etc/signify/openbsd-$r-syspatch.pub
    [ -f $skey ] || die "no $skey"
    # shellcheck disable=SC2086  # one file name per word
    (cd in && signify -C -q -p $skey -x syspatch-SHA256.sig $patches) ||
        die "a syspatch doesn't match its signed list"
fi

# --- The errata, and the kernel ---------------------------------------------------
# Once, by info; assemble runs in the same directory.  errata/ ends up with
# every patched file, later patches over earlier ones; bsd is the kernel.
if [ ! -f bsd ]; then
    rm -rf errata kit
    mkdir errata kit
    for p in $patches; do
        echo "Syspatch $p"
        tar -xzpf "in/$p" -C errata
    done
    kobj=errata/usr/share/relink/kernel/GENERIC.MP
    if [ -d $kobj ]; then
        echo "Relinking GENERIC.MP with the errata's objects"
        tar -xzpf "in/$base" -C kit ./usr/share/relink/kernel.tgz
        tar -xzf kit/usr/share/relink/kernel.tgz -C kit GENERIC.MP
        cp -p $kobj/* kit/GENERIC.MP/
        (cd kit/GENERIC.MP && make newbsd) >relink.log 2>&1 ||
            { tail -n 20 relink.log >&2; die "relinking the kernel failed"; }
        mv kit/GENERIC.MP/bsd bsd.new
    else
        cp in/bsd.mp bsd.new
    fi
    rm -rf kit errata/usr/share/relink
    # The kernel is final: no softraid assembly at boot (above, and
    # ro-boot-other.md).  bsd exists only once that is done.
    no_boot_assembly bsd.new
    mv bsd.new bsd
fi

case $cmd in
info)
    # As uname -rv prints it: "8.0 GENERIC.MP#84".
    k=$(kernel_version bsd)
    [ -n "$k" ] || die "no version string in the kernel"
    echo "KERNEL=$k"
    exit 0 ;;
assemble) ;;
*) die "usage: build.sh info|assemble|list|room|refresh" ;;
esac
command -v cc >/dev/null || die "no cc: the build VM needs OpenBSD's comp set"
for f in console remote-access sshd_config.backotter restic-bko bko-holt backotter.json config.img tools.sh tools.list bashrc; do
    [ -f in/$f ] || die "no in/$f"
done
[ "$(wc -c <in/config.img)" -eq $((CFG_SIZE * 512)) ] || die "config.img isn't $CFG_SIZE sectors"

# replace FILE LINE NEW: replace the one line that is LINE (leading blanks
# aside) with NEW, indented the same; an empty NEW deletes it.
replace() {
    awk -v old="$2" -v new="$3" '
        { s = $0; sub(/^[ \t]+/, "", s) }
        s == old { n++; if (new != "") print substr($0, 1, length($0) - length(s)) new; next }
        { print }
        END { exit (n != 1) }' "$1" >"$1.new" || die "$1: no single line \"$2\""
    cat "$1.new" >"$1"
    rm "$1.new"
}

# --- The root -------------------------------------------------------------------
root=$PWD/root
rm -rf "$root"
mkdir "$root"
echo "Extracting $base"
tar -xzpf "in/$base" -C "$root"
tar -xzpf "$root/var/sysmerge/etc.tgz" -C "$root"
# The objects for relinking the kernel and libraries at boot, which a
# read-only root can't do; sysmerge's copies of the etc set.
rm -rf "$root/usr/share/relink" "$root/var/sysmerge"/*
boot_calls bsd calls.bsd
[ ! -s calls.bsd ] && [ -s kernel-patch.txt ] ||
    die "bsd still calls $SR_BOOT from $SR_ATTACH (at $(tr '\n' ' ' <calls.bsd)), or no kernel-patch.txt: no_boot_assembly didn't run"
rm -f calls.bsd
cat kernel-patch.txt
echo "Kernel: $SR_ATTACH makes no call to $SR_BOOT, read back"
install -o root -g wheel -m 600 bsd "$root/bsd"
# The errata's files, where the root has them (syspatch's install_file), and
# their records in /var/syspatch, so that syspatch -l lists them.
(cd errata && find . ! -type d ! -path './var/syspatch/*') | while read -r f; do
    [ -e "$root/$f" ] || [ -h "$root/$f" ] || continue
    rm -f "$root/$f"
    (cd errata && tar -cf - "$f") | tar -xpf - -C "$root"
done
[ ! -d errata/var/syspatch ] || (cd errata && tar -cf - ./var/syspatch) | tar -xpf - -C "$root"
(cd "$root/dev" && sh ./MAKEDEV all)
# rc feeds this to /dev/random at boot and writes a new one.  It's the same
# on every stick, so it adds no entropy (that comes from the boot loader and
# CPU); it's here so rc's first read doesn't fail.
dd if=/dev/random of="$root/var/db/host.random" bs=65536 count=1 status=none
chmod 600 "$root/var/db/host.random"

echo backotter >"$root/etc/myname"
cat >"$root/etc/rc.conf.local" <<'EOF'
# BackOtter rescue stick.  The root file system is read-only: no relinking.
library_aslr=NO
# Off until remote access is turned on from the console.
sshd_flags=NO
smtpd_flags=NO
sndiod_flags=NO
check_quotas=NO
EOF

# /etc/rc: keep the root read-only, set up the memory file systems instead;
# no host keys until remote access is turned on; no kernel relinking.
rc=$root/etc/rc
replace "$rc" 'mount -uw /' "sh $LIB/boot-setup	# BackOtter: the root stays read-only"
replace "$rc" 'chmod og-rwx /bsd' ''
replace "$rc" 'ln -fh /bsd /bsd.booted' ''
replace "$rc" '[[ -f $_ssh_pub ]] || _show_ssh_fp=true' ''
replace "$rc" 'ssh-keygen -A' ': # BackOtter: host keys are made when remote access is turned on'
replace "$rc" '/usr/libexec/reorder_kernel &' ''

# The console on the screen and the first serial port, without logging in;
# the other virtual terminals keep getty.  "local": no carrier needed.
awk -v lib=$LIB '
    $1 == "ttyC0" { printf "ttyC0\t\"%s/autologin\"\tvt220\ton  secure\n", lib; n++; next }
    $1 == "tty00" { printf "tty00\t\"%s/autologin 115200\"\tvt220\ton  secure local\n", lib; n++; next }
    { print }
    END { exit (n != 2) }' "$root/etc/ttys" >"$root/etc/ttys.new" || die "no ttyC0 or tty00 in /etc/ttys"
mv "$root/etc/ttys.new" "$root/etc/ttys"

{ cat in/sshd_config.backotter; echo; cat "$root/etc/ssh/sshd_config"; } >"$root/etc/ssh/sshd_config.new"
mv "$root/etc/ssh/sshd_config.new" "$root/etc/ssh/sshd_config"

# The boot loader and kernel stay on the screen, even for boot-test.py: with
# them on com0, QEMU's BIOS VGA gets no wsdisplay, so no screen console.
if [ "${TEST:-0}" = 1 ]; then
    echo 'set timeout 1' >"$root/etc/boot.conf"
fi

# /mnt/bko-target: where bko-holt load mounts what it restores (its default
# --target), which the read-only root can't make at run time.
mkdir -p "$root$LIB" "$root/.disk" "$root/mnt/bko-target"
install -m 755 in/console in/remote-access "$root$LIB/"
install -m 755 in/restic-bko "$root/usr/local/bin/"
[ ! -f in/rustic-bko ] || install -m 755 in/rustic-bko "$root/usr/local/bin/"
install -m 755 in/bko-holt "$root/usr/local/bin/"
install -m 755 in/bko-rescue "$root/usr/local/bin/"
install -m 644 in/backotter.json "$root/.disk/"

cat >"$root$LIB/boot-setup" <<'EOF'
#!/bin/sh
# BackOtter rescue stick, OpenBSD: run by /etc/rc where it would remount the
# root read-write.  The root stays read-only; what must be writable becomes a
# memory file system (mfs: GENERIC has no tmpfs), filled from the root's copy,
# so each boot starts the same and nothing is kept.  The sizes are limits: an
# mfs takes memory as files fill it, and there's no swap, so /tmp gets a
# quarter of the memory.  A mount that fails says so and the others go on.
set -u
PATH=/sbin:/bin:/usr/sbin:/usr/bin
# mfs DIR OPTION...: an mfs on DIR.
mfs() {
    dir=$1
    shift
    mount_mfs "$@" swap "$dir" || echo "BackOtter: no memory file system on $dir: it stays read-only" >&2
}
# mount_mfs -P copies through a directory in /tmp: /tmp comes first.
mfs /tmp -s $(($(sysctl -n hw.physmem) / 4 / 512)) -o nodev,nosuid
chmod 1777 /tmp
mfs /etc -s 64m -o nodev,nosuid -P /etc
mfs /var -s 256m -o nodev,nosuid -P /var
mfs /dev -s 16m -o nosuid -P /dev           # ptys need a writable /dev
mfs /root -s 1g -o nodev,nosuid -P /root    # restic's and rustic's caches (a restore's), as FreeBSD's
mfs /home -s 256m -o nodev,nosuid           # for remote access's user

# DHCP and SLAAC on every network card; netstart, later in rc, starts them.
for i in $(ifconfig -a | sed -n 's/^\([a-z][a-z0-9]*\): flags=.*/\1/p'); do
    ifconfig "$i" | grep -q '^[[:space:]]*media:' || continue
    [ -e "/etc/hostname.$i" ] || printf 'inet autoconf\ninet6 autoconf\n' >"/etc/hostname.$i"
    chmod 640 "/etc/hostname.$i"
done
EOF
chmod 755 "$root$LIB/boot-setup"

cat >autologin.c <<'EOF'
/*
 * BackOtter rescue stick, OpenBSD: the console on a terminal without logging
 * in, as agetty --autologin does on Linux.  OpenBSD's getty(8) can't log in
 * by itself, so /etc/ttys runs this instead:
 *
 *	ttyC0	"/usr/local/lib/backotter/autologin"		vt220 on secure
 *	tty00	"/usr/local/lib/backotter/autologin 115200"	vt220 on secure local
 *
 * init(8) adds the terminal's name.  Like getty, this opens the terminal,
 * makes it the controlling terminal and stdin, stdout and stderr, and sets
 * sane modes (and the speed, if given); then it runs the console, which
 * init starts again whenever it exits.
 */
#define TTYDEFCHARS		/* ttydefchars[], from termios.h's ttydefaults.h */
#include <sys/types.h>

#include <err.h>
#include <fcntl.h>
#include <limits.h>
#include <paths.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>
#include <util.h>

#define CONSOLE	"/usr/local/lib/backotter/console"

int
main(int argc, char *argv[])
{
	struct termios t;
	char path[PATH_MAX];
	const char *errstr;
	long long speed = 0;
	int fd;

	if (argc != 2 && argc != 3)
		errx(1, "usage: autologin [speed] tty");
	if (argc == 3) {
		speed = strtonum(argv[1], 50, 4000000, &errstr);
		if (errstr != NULL)
			errx(1, "speed %s is %s", argv[1], errstr);
	}
	if (snprintf(path, sizeof(path), "%s%s", _PATH_DEV, argv[argc - 1]) >=
	    (int)sizeof(path))
		errx(1, "%s: name too long", argv[argc - 1]);
	if ((fd = open(path, O_RDWR)) == -1) {
		/* No such port here: don't have init retry every few seconds. */
		sleep(3600);
		err(1, "%s", path);
	}
	if (login_tty(fd) == -1)
		err(1, "%s", path);
	if (tcgetattr(0, &t) == -1)
		err(1, "%s", path);
	t.c_iflag = TTYDEF_IFLAG;
	t.c_oflag = TTYDEF_OFLAG;
	t.c_lflag = TTYDEF_LFLAG;
	t.c_cflag = TTYDEF_CFLAG | (t.c_cflag & (CLOCAL | CRTSCTS | MDMBUF));
	memcpy(t.c_cc, ttydefchars, sizeof(ttydefchars));
	if (speed != 0)
		cfsetspeed(&t, speed);
	if (tcsetattr(0, TCSAFLUSH, &t) == -1)
		err(1, "%s", path);
	setenv("TERM", "vt220", 1);
	execl(CONSOLE, "console", (char *)NULL);
	err(1, "%s", CONSOLE);
}
EOF
cc -O2 -Wall -Werror -o "$root$LIB/autologin" autologin.c -lutil

# bash, ddrescue, nano, rsync and smartctl; before the root is measured.
in=$PWD/in
. in/tools.sh
tools_install "$root"

# --- The image ------------------------------------------------------------------
# The root's size, plus an eighth for FFS's own and 32 MiB, in whole MiB; and
# more if that leaves the root less free space than the headroom rule asks
# (img-speed.md §4.2, D1: a refresh swaps the binaries in place).
kb=$(du -sk "$root" | cut -f1)
root_size=$(( (kb + kb / 8 + 32768) / 1024 * 2048 ))
img=$PWD/out/image.img
mnt=$PWD/mnt
mkdir -p "$mnt"

# make_image: $img with a root of $root_size sectors; $free, its free KiB.
make_image() {
total=$((ROOT_START + root_size))
rm -f "$img"
dd if=/dev/zero of="$img" bs=512 count=0 seek=$total status=none
vnd=$(vnconfig "$img")
cleanup() { umount "$mnt" 2>/dev/null || true; vnconfig -u "$vnd" 2>/dev/null || true; }
trap cleanup EXIT
fdisk -iy -b $ESP_SIZE@$ESP_START -f "$root/usr/mdec/mbr" "$vnd" >/dev/null
# fdisk -e asks: id, edit in CHS mode, offset, size.
printf '%s\n' "edit 3" A6 n $ROOT_START $root_size \
    "edit 1" 0E n $CFG_START $CFG_SIZE "flag 3" write quit | fdisk -e "$vnd" >/dev/null
got=$(fdisk "$vnd" | sed -n 's/^[ *]*\([0-3]\): \([0-9A-F][0-9A-F]\) .*\[ *\([0-9]*\): *\([0-9]*\) ].*/\1 \2 \3 \4/p' |
      tr '\n' ' ')
[ "$got" = "0 EF $ESP_START $ESP_SIZE 1 0E $CFG_START $CFG_SIZE 2 00 0 0 3 A6 $ROOT_START $root_size " ] ||
    die "the MBR came out as: $got"
fdisk "$vnd" | grep -q '^\*3: A6' || die "slot 3 isn't the active one"

# The disklabel: "a" over all of OpenBSD's slot; disklabel adds the other
# slots' FAT as i and j.
echo '/ 1M-* 100%' >disklabel.template
disklabel -w -A -T disklabel.template "$vnd"
got=$(disklabel "$vnd" | awk '$1 ~ /^[a-p]:$/ && $1 != "c:" { printf "%s %s %s %s ", $1, $2, $3, $4 }')
[ "$got" = "a: $root_size $ROOT_START 4.2BSD i: $ESP_SIZE $ESP_START MSDOS j: $CFG_SIZE $CFG_START MSDOS " ] ||
    die "the disklabel came out as: $got"
duid=$(disklabel "$vnd" | sed -n 's/^duid: //p')
[ -n "$duid" ] || die "the disklabel has no DUID"
# Mounted read-only by the kernel and never remounted; never checked.
echo "$duid.a / ffs ro 0 0" >"$root/etc/fstab"

newfs -t msdos "/dev/r${vnd}i" >/dev/null
mount -t msdos "/dev/${vnd}i" "$mnt"
mkdir -p "$mnt/efi/boot"
cp "$root/usr/mdec/BOOTX64.EFI" "$root/usr/mdec/BOOTIA32.EFI" "$mnt/efi/boot/"
umount "$mnt"

dd if=in/config.img of="/dev/r${vnd}j" bs=1m status=none

newfs -m 0 -o space "/dev/r${vnd}a" >/dev/null
mount "/dev/${vnd}a" "$mnt"
echo "Copying $((kb / 1024)) MiB into the root file system"
(cd "$root" && pax -rw -pe . "$mnt")
installboot -r "$mnt" "$vnd" "$root/usr/mdec/biosboot" "$root/usr/mdec/boot"
df -h "$mnt" | tail -n 1
free=$(df -k "$mnt" | awk 'NR == 2 { print $2 - $3 }')
umount "$mnt"
vnconfig -u "$vnd"
trap - EXIT
}

want=$(headroom)
make_image
if [ "$free" -lt "$want" ]; then
    # The shortfall, in whole MiB and one more.
    root_size=$((root_size + ((want - free) / 1024 + 2) * 2048))
    echo "Headroom: $free KiB free in the root, under the rule's $want: made again with $((root_size / 2048)) MiB"
    make_image
    [ "$free" -ge "$want" ] || die "the root has $free KiB free, under the headroom rule's $want"
fi
echo "Headroom: $free KiB free in the root (the rule: $want)"
rm -rf "$root"
