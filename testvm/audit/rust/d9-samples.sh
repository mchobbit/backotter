#!/usr/bin/env bash
# D9's device samples (RustAudit1 decision D9, holt/src/d9.rs): makes small
# real images on a farm host, takes windows of the farm's guest disks, and
# keeps only the bytes holt's parsers read of each (holt's ignored test
# d9::record), as holt/tests/fixtures/d9/NAME.d9.
#
# Usage, on the Mac, from a checkout (no Rust needed here):
#   testvm/audit/rust/d9-samples.sh [--host USER@HOST] [--keep]
#
#   --host   the host (default: testvm/pick-host --reserve 4 8 with the
#            guests below); it needs sudo (losetup, mdadm, LVM, zpool), the
#            mkfs tools, cryptsetup, sgdisk, sfdisk, mtools, xorriso,
#            grub-mkimage (x86_64-efi), qemu-img and rustup's 1.95.0
#   --keep   leave the host's work directory (it is removed otherwise)
#
# On the host it works in /mnt/bko-ram/d9-samples-STAMP under
# `cmp-run.sh --reserve 4 8`.  Root is used only for loop devices, md, LVM
# (--devices, no backup or archive files) and a file-backed zpool, each
# undone before it ends.  Guest disks are read with `qemu-img convert -U`
# from the cache's qcow2s into windows in the RAM disk; nothing there is
# written.  Writes holt/tests/fixtures/d9/*.d9 here, and the byte strings
# debian13-core.img and grub-gpt2.efi beside them; samples.txt names them.
#
# Then: commit the fixtures with the samples.txt lines (the dev lines are
# printed at the end).  Re-running it makes new UUIDs and times, so new
# bytes: the D9 test then still passes or shows a parser's new failure.
set -euo pipefail

GUESTS=(debian13 freebsd15 dragonfly6 haiku6 redox)

if [[ ${1:-} == --on-host ]]; then
    W=$2
    export PATH=$HOME/.cargo/bin:$PATH:/usr/sbin:/sbin RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-1.95.0} RUSTUP_AUTO_INSTALL=0
    cd "$W"
    mkdir -p img out
    I=$W/img
    LOOPS=() MDS=() VG= POOL=
    cleanup() {
        set +e
        [[ -n $POOL ]] && sudo -n zpool export "$POOL" 2>/dev/null
        [[ -n $VG ]] && sudo -n vgchange --devices "${LOOPS[*]:-/dev/null}" -an "$VG" >/dev/null 2>&1
        for m in "${MDS[@]}"; do sudo -n mdadm --stop "$m" >/dev/null 2>&1; done
        for l in "${LOOPS[@]}"; do sudo -n losetup -d "$l" 2>/dev/null; done
    }
    trap cleanup EXIT
    # loop [-b N] FILE: a loop device on FILE, in $L (not in a subshell, so
    # cleanup knows it).
    loop() { L=$(sudo -n losetup -f --show "$@"); LOOPS+=("$L"); }
    unloop() { sudo -n losetup -d "$1"; }
    SPEC=$W/spec.txt
    : >"$SPEC"
    add() { echo "$1 $2" >>"$SPEC"; }
    mk() { rm -f "$I/$1"; truncate -s "$2" "$I/$1"; }

    # Filesystems.
    mk ext4.img 16M && mkfs.ext4 -q -F -L d9-ext4 "$I/ext4.img" && add ext4 "$I/ext4.img"
    mk ext2.img 8M && mkfs.ext2 -q -F -L d9-ext2 "$I/ext2.img" && add ext2 "$I/ext2.img"
    # Under 300 MB only with xfsprogs' test-suite override.
    mk xlog.img 32M
    mk xfs.img 64M && TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=1 mkfs.xfs -q -f -L d9-xfs \
        -l logdev="$I/xlog.img",size=16m "$I/xfs.img" && add xfs "$I/xfs.img" && add xfs-log "$I/xlog.img"
    mk btrfs.img 128M && mkfs.btrfs -q -f -L d9-btrfs "$I/btrfs.img" && add btrfs "$I/btrfs.img"
    mk f2fs.img 64M && mkfs.f2fs -q -f -l d9-f2fs "$I/f2fs.img" && add f2fs "$I/f2fs.img"
    mk nilfs2.img 160M && mkfs.nilfs2 -q -f -L d9-nilfs "$I/nilfs2.img" && add nilfs2 "$I/nilfs2.img"
    mk jfs.img 32M && mkfs.jfs -q -L d9-jfs "$I/jfs.img" >/dev/null && add jfs "$I/jfs.img"
    # bcachefs opens its device O_DIRECT, which the RAM disk refuses: a loop device.
    mk bcachefs.img 128M
    loop "$I/bcachefs.img" && l=$L
    sudo -n bcachefs format -q --label=d9-bcachefs "$l" >/dev/null && add bcachefs "$I/bcachefs.img"
    unloop "$l"
    mk swap.img 8M && mkswap -L d9-swap "$I/swap.img" >/dev/null && add swap "$I/swap.img"
    head -c 5000 /usr/bin/true >"$W/bootx64.efi"
    for f in 12:2M 16:32M 32:64M; do
        n=fat${f%%:*}
        mk $n.img "${f#*:}"
        if [[ $n == fat32 ]]; then
            mkfs.fat -F 32 -S 512 -s 1 -n D9-FAT32 "$I/$n.img" >/dev/null
        else
            mkfs.fat -F "${f%%:*}" -n "D9-${n^^}" "$I/$n.img" >/dev/null
        fi
        mmd -i "$I/$n.img" ::/EFI ::/EFI/BOOT ::/EFI/debian
        mcopy -i "$I/$n.img" "$W/bootx64.efi" ::/EFI/BOOT/BOOTX64.EFI
        echo 'search.fs_uuid x root' | mcopy -i "$I/$n.img" - "::/EFI/debian/a long file name.cfg"
        add "$n" "$I/$n.img"
    done
    mkdir -p "$W/iso/boot" && echo d9 >"$W/iso/boot/readme.txt"
    xorriso -as mkisofs -quiet -V D9-ISO -o "$I/iso.img" "$W/iso" 2>/dev/null && add iso9660 "$I/iso.img"

    # LUKS, cheap key derivation.
    head -c 32 /dev/urandom >"$W/key"
    mk luks1.img 16M && cryptsetup luksFormat -q --type luks1 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 \
        --key-file "$W/key" "$I/luks1.img" && add luks1 "$I/luks1.img"
    mk luks2.img 32M && cryptsetup luksFormat -q --type luks2 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 \
        --label d9-luks2 --key-file "$W/key" "$I/luks2.img" && add luks2 "$I/luks2.img"

    # md: two-member mirrors, each metadata version; member a is the sample.
    for v in 1.2 1.0 0.90; do
        n=md${v//./}
        mk $n-a.img 16M && mk $n-b.img 16M
        loop "$I/$n-a.img" && a=$L
        loop "$I/$n-b.img" && b=$L
        sudo -n mdadm --create "/dev/md/d9og4$n" --run --quiet --assume-clean --homehost=d9 \
            --level=1 --raid-devices=2 --metadata=$v "$a" "$b"
        MDS+=("/dev/md/d9og4$n")
        sudo -n mdadm --stop "/dev/md/d9og4$n" >/dev/null 2>&1
        unloop "$a"
        unloop "$b"
        add "md$v" "$I/$n-a.img"
    done

    # LVM: one PV, a VG of two LVs; nothing written outside the image.
    mk lvm.img 32M
    loop "$I/lvm.img" && l=$L
    VG=d9og4vg
    C='backup { backup = 0 archive = 0 }'
    sudo -n pvcreate -q --devices "$l" --config "$C" "$l" >/dev/null
    sudo -n vgcreate -q --devices "$l" --config "$C" "$VG" "$l" >/dev/null
    sudo -n lvcreate -q --devices "$l" --config "$C" -an -Zn -n root -L 8M "$VG" >/dev/null
    sudo -n lvcreate -q --devices "$l" --config "$C" -an -Zn -n home -L 4M "$VG" >/dev/null
    sudo -n vgchange -q --devices "$l" --config "$C" -an "$VG" >/dev/null
    VG=
    unloop "$l"
    add lvm "$I/lvm.img"

    # ZFS: a file vdev's labels.
    mk zfs.img 64M
    POOL=d9og4pool
    sudo -n zpool create -o cachefile=none -m none "$POOL" "$I/zfs.img"
    sudo -n zpool export "$POOL"
    POOL=
    add zfs "$I/zfs.img"

    # Partition tables: GPT and MBR at 512 bytes a sector, and at 4096.
    mk gpt512.img 64M
    sgdisk -n1:2048:+1M -t1:ef02 -c1:bios -n2:0:+16M -t2:ef00 -c2:EFI -n3:0:+8M -t3:8200 \
        -n4:0:0 -t4:8300 -c4:root -A4:set:2 -A4:set:60 "$I/gpt512.img" >/dev/null && add gpt512 "$I/gpt512.img"
    cp --sparse=always "$I/gpt512.img" "$I/gpt-hybrid.img"
    sgdisk -h 2:EE "$I/gpt-hybrid.img" >/dev/null && add gpt-hybrid "$I/gpt-hybrid.img"
    mk gpt4096.img 64M
    loop -b 4096 "$I/gpt4096.img" && l=$L
    sudo -n sgdisk -n1:256:+4M -t1:ef00 -c1:EFI -n2:0:0 -t2:8300 -c2:root "$l" >/dev/null
    unloop "$l"
    add gpt4096 "$I/gpt4096.img"
    mk mbr512.img 64M
    printf 'label: dos\nlabel-id: 0xd90d90d9\n,8M,83,*\n,8M,82\n,,5\n,8M,83\n,,83\n' |
        sfdisk -q "$I/mbr512.img" && add mbr512 "$I/mbr512.img"
    mk mbr4096.img 64M
    loop -b 4096 "$I/mbr4096.img" && l=$L
    printf 'label: dos\n,4M,ef\n,,5\n,4M,83\n,,83\n' | sudo -n sfdisk -q "$l"
    unloop "$l"
    add mbr4096 "$I/mbr4096.img"

    # Guests, read only: windows of their disks.  window GUEST FROM LEN FILE AT
    window() {
        local q
        q=$(readlink -e ~/backotter-work/vms/$1/$1.qcow2)
        qemu-img convert -U -O raw \
            "json:{\"driver\":\"raw\",\"offset\":$2,\"size\":$3,\"file\":{\"driver\":\"qcow2\",\"file\":{\"driver\":\"file\",\"filename\":\"$q\"}}}" \
            "$W/win.raw"
        dd if="$W/win.raw" of="$4" bs=1M conv=notrunc oflag=seek_bytes seek="$5" status=none
        rm -f "$W/win.raw"
    }
    vsize() { qemu-img info -U --output=json "$(readlink -e ~/backotter-work/vms/$1/$1.qcow2)" |
        python3 -c 'import json,sys; print(json.load(sys.stdin)["virtual-size"])'; }
    M=$((1 << 20))
    # Disk heads (boot code, MBR/GPT, GRUB's core in the gap), in 64 MiB.
    for g in "${GUESTS[@]}"; do
        mk "$g-disk.img" 64M
        window "$g" 0 $((2 * M)) "$I/$g-disk.img" 0
        add "$g-disk" "$I/$g-disk.img"
    done
    # freebsd15's ZFS (vtbd0p3, sector 4196352): both ends, labels 2-3 at the end of 64 MiB.
    p=$((4196352 * 512)) n=$((29356032 * 512))
    mk freebsd15-zfs.img 64M
    window freebsd15 $p $((512 << 10)) "$I/freebsd15-zfs.img" 0
    window freebsd15 $((p + n - (512 << 10))) $((512 << 10)) "$I/freebsd15-zfs.img" $((64 * M - (512 << 10)))
    add freebsd15-zfs "$I/freebsd15-zfs.img"
    # dragonfly6: UFS (s1a) and HAMMER2 (s1d), at the corpus's offsets.
    mk dragonfly6-ufs.img 16M && window dragonfly6 1048576 $((4 * M)) "$I/dragonfly6-ufs.img" 0 &&
        add dragonfly6-ufs "$I/dragonfly6-ufs.img"
    mk dragonfly6-hammer2.img 16M && window dragonfly6 3222274048 $((4 * M)) "$I/dragonfly6-hammer2.img" 0 &&
        add dragonfly6-hammer2 "$I/dragonfly6-hammer2.img"
    # haiku6: BFS at 1 MiB.  Its first sector is Haiku's boot code with a
    # boot signature, so the table reader reads it too, up to a MiB: 32 KiB of it.
    mk haiku6-bfs.img 16M && window haiku6 1048576 $((32 << 10)) "$I/haiku6-bfs.img" 0 &&
        add haiku6-bfs "$I/haiku6-bfs.img"
    # redox: RedoxFS (p3, sector 4096) and its 1 MiB ESP (p2, sector 2048) whole.
    mk redox-redoxfs.img 16M && window redox $((4096 * 512)) $((4 * M)) "$I/redox-redoxfs.img" 0 &&
        add redox-redoxfs "$I/redox-redoxfs.img"
    mk redox-esp.img 1M && window redox $((2048 * 512)) "$M" "$I/redox-esp.img" 0 &&
        add redox-esp "$I/redox-esp.img"

    # Byte strings: debian13's core.img out of its MBR gap (diskboot.img's
    # blocklist says how many sectors follow), and a GRUB EFI image.
    python3 - "$I/debian13-disk.img" "$W/out/debian13-core.img" <<'PY'
import struct, sys
d = open(sys.argv[1], 'rb').read(2 << 20)
lba = struct.unpack_from('<Q', d, 0x5c)[0]
s = d[lba * 512:lba * 512 + 512]
n = struct.unpack_from('<H', s, 0x1f4 + 8)[0]
open(sys.argv[2], 'wb').write(d[lba * 512:(lba + 1 + n) * 512])
print(f"debian13 core.img: LBA {lba}, {1 + n} sectors")
PY
    # Only its PE headers and its mods section are read (load/grubprefix.rs
    # efi_prefix): the other sections are zeroed, so the sample keeps little.
    grub-mkimage -O x86_64-efi -p '(,gpt2)/boot/grub' -o "$W/grub.efi" part_gpt fat
    python3 - "$W/grub.efi" "$W/out/grub-gpt2.efi" <<'PY'
import struct, sys
b = bytearray(open(sys.argv[1], 'rb').read())
pe = struct.unpack_from('<I', b, 0x3c)[0]
nsec, optsz = struct.unpack_from('<H', b, pe + 6)[0], struct.unpack_from('<H', b, pe + 20)[0]
table = pe + 24 + optsz
for k in range(nsec):
    at = table + 40 * k
    name = bytes(b[at:at + 8]).rstrip(b'\0')
    size, raw = struct.unpack_from('<II', b, at + 16)
    if name != b'mods':
        b[raw:raw + size] = bytes(size)
open(sys.argv[2], 'wb').write(b)
print(f"grub-gpt2.efi: {len(b)} bytes, {sum(1 for x in b if x)} not zero")
PY
    ls -l "$W/out"

    cd "$W/holt"
    BKO_D9_RECORD=$SPEC BKO_D9_OUT=$W/out CARGO_TARGET_DIR=$W/target TMPDIR=$W \
        cargo test -q --lib d9::record -- --ignored --nocapture 2>&1 | tee "$W/record.log"
    exit "${PIPESTATUS[0]}"
fi

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../../.." && pwd)
HOST= KEEP=
while (($#)); do
    case $1 in
    --host) HOST=$2 && shift ;;
    --keep) KEEP=1 ;;
    *) echo "usage: $0 [--host USER@HOST] [--keep]" >&2 && exit 2 ;;
    esac
    shift
done
if [[ -z $HOST ]]; then
    g=()
    for x in "${GUESTS[@]}"; do g+=(--guest "$x"); done
    HOST=$("$ROOT/testvm/pick-host" --reserve 4 8 "${g[@]}")
fi
W=/mnt/bko-ram/d9-samples-$(date -u +%Y%m%dT%H%M%S)
echo "d9-samples: $HOST:$W"
ssh "$HOST" "mkdir -p $W/holt"
rsync -a --exclude target "$ROOT/holt/" "$HOST:$W/holt/"
rsync -a "$HERE/d9-samples.sh" "$HOST:$W/"
rc=0
ssh "$HOST" "cd ~/backotter-work && ./cmp-run.sh --reserve 4 8 nice -n 10 bash $W/d9-samples.sh --on-host $W" || rc=$?
F=$ROOT/holt/tests/fixtures/d9
mkdir -p "$F"
rsync -a "$HOST:$W/out/" "$F/"
if [[ -z $KEEP ]]; then
    ssh "$HOST" "rm -rf $W"
fi
echo "samples.txt's dev lines:"
for f in "$F"/*.d9; do
    n=$(basename "$f" .d9)
    echo "$n dev d9/$n.d9"
done
exit $rc
