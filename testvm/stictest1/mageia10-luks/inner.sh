#!/bin/bash
# SticTest1 mageia10-luks, the part that runs in the throwaway guest as root,
# from /root/bk (restic-bko, rustic-bko, fsmeta.py, rt-common.sh, torture.sh,
# judge.py, and mageia10's fatattr.py, nracl.py and, as mageia10-judge.py, its
# judge.py beside it).
# mageia10's inner.sh (its header has the whole of it: the quieted cron, msec
# and timers, the scratch disk from the guest's own `sfdisk -d`, the fixture,
# four directions, the restore over a restore, the strictatime pair, the
# non-root run) with mageia10-luks's layout.  A copy, not a change to that
# file, which would make mageia10's own check due again.  What differs:
#
#   - / is an ext4 in LUKS2 (crypt_root).  The scratch disk's and each
#     target's root partition holds LUKS2 made with the guest's header
#     parameters (elementary8-luks's mkluks: cipher, sector and key size,
#     PBKDF and its costs, data offset), opened with a key file; the ext4
#     like / is in it.
#   - /boot is an ext4 of its own, made like the guest's and mounted with
#     fstab's options at tree/boot; the ESP is inside it, at tree/boot/EFI.
#   - /etc/crypttab is among the guest's own files.
#   - an ESP with no EFI/BOOT gets an empty one, as the ESP of DrakX's own
#     install has (mageia10's judge.py wants it in the fixture).
#   - judge.py runs mageia10's, then judges LUKS2, /boot and crypttab.  Their
#     records have names of their own (luks-*, feat-*-boot, mopts-*-boot,
#     *.parts, *.bootmount, *.rootmount), so mageia10's judge.py finds the
#     ones it reads as mageia10's inner.sh leaves them.
#
# Prints "PASS|FAIL|LIMIT need: detail" lines; the records in /mnt/bkw/logs,
# tarred to /root/bk/logs.tar for the host.
set -u
umask 022
B=/root/bk RS=/root/bk/restic-bko RU=/root/bk/rustic-bko W=/mnt/bkw L=/mnt/bkw/logs
export RESTIC_PASSWORD=backotter-compare RUSTIC_PASSWORD=backotter-compare LC_ALL=C
DISK=/dev/vdb WD=/dev/vdc
A=/mnt/src/anc1 D=/mnt/src/anc1/data
res() { echo "$1 $2: $3"; }
# Progress on stdout (check.out; check.sh keeps only PASS/FAIL/LIMIT lines) and in $L/stages
stage() { echo "stage $(date +%T) $*"; [[ -d ${L:-} ]] && echo "$(date +%T) $*" >>$L/stages; true; }
stage start
# What the fixture needs of the guest (e2fsprogs, dosfstools, util-linux,
# rpm and python3 of DrakX's install: an assumption the first run confirms).
for c in python3 mkfs.ext4 dumpe2fs chattr lsattr mkfs.vfat sfdisk losetup setpriv blkid lsblk findmnt udevadm mkswap blockdev rpm tar cryptsetup; do
    command -v $c >/dev/null || { res FAIL harness "the guest has no $c"; exit 2; }
done
rootdev=$(findmnt -n -o SOURCE /)
# The partition under LUKS under / (lsblk -s: the device, then its parents).
CRYPTPART=$(lsblk -rsn -o NAME,TYPE "$rootdev" | awk '$2 == "crypt" {c = 1; next} c && $2 == "part" {print "/dev/" $1; exit}')
[[ -n $CRYPTPART ]] && cryptsetup isLuks --type luks2 "$CRYPTPART" || { res FAIL harness "/ ($rootdev) isn't in LUKS2: ${CRYPTPART:-no partition under a crypt device}"; exit 2; }
GDISK=/dev/$(lsblk -dno PKNAME "$CRYPTPART")
[[ $(findmnt -n -o FSTYPE /boot) == ext4 ]] || { res FAIL harness "/boot isn't an ext4 of its own: $(findmnt -n /boot)"; exit 2; }
bootdev=$(findmnt -n -o SOURCE /boot)
[[ $(findmnt -n -o FSTYPE /boot/EFI) == vfat ]] || { res FAIL harness "the ESP isn't mounted at /boot/EFI: $(findmnt -n /boot/EFI)"; exit 2; }
espdev=$(findmnt -n -o SOURCE /boot/EFI)
[[ $(blockdev --getsize64 $DISK) == "$(blockdev --getsize64 "$GDISK")" && $(blockdev --getsize64 $WD) == $((80 << 30)) ]] ||
    { res FAIL harness "vdb/vdc aren't the spare disks: $(lsblk -dbno NAME,SIZE | paste -sd' ')"; exit 2; }
mkfs.ext4 -q -F $WD && mkdir -p $W && mount -o noatime $WD $W || { res FAIL harness "no work disk"; exit 2; }
mkdir -p $L $W/rt
export RT_TMP=$W/rt
# shellcheck source=/dev/null
. $B/rt-common.sh
st() { echo "$1 $2" >>$L/status; }
quiet() {  # FILE: crond's, anacron's, atd's and msec's state, then every active timer and what is left in crond's cgroup
    local u p
    { for u in crond anacron atd msec; do echo "$u $(systemctl is-active $u.service 2>/dev/null || true)"; done
      systemctl list-units --type=timer --state=active --plain --no-legend 2>/dev/null | awk '{print "timer", $1}'
      for p in $(cat /sys/fs/cgroup/system.slice/crond.service/cgroup.procs 2>/dev/null); do
          echo "crond-process $p $(tr '\0' ' ' <"/proc/$p/cmdline" 2>/dev/null)"
      done
      for p in $(cronsessions); do echo "crond-process session $p"; done; } >"$1"
}
cronsessions() {  # the logind sessions crond opened
    local s
    for s in $(loginctl list-sessions --no-legend 2>/dev/null | awk '{print $1}'); do
        [[ $(loginctl show-session "$s" -p Service --value 2>/dev/null) == crond ]] && echo "$s"
    done
}
stage quiet
# The timers first, then crond: its jobs may outlive it (KillMode=process),
# so its whole cgroup is killed, then the unit stopped (a Restart= ends); a
# job that pam_systemd gave a session of its own ends with that session.
# shellcheck disable=SC2046
systemctl stop $(systemctl list-units --type=timer --state=active --plain --no-legend | awk '{print $1}') >$L/quiet.log 2>&1
systemctl kill --kill-whom=all -s KILL crond.service >>$L/quiet.log 2>&1
systemctl stop crond.service anacron.service atd.service msec.service >>$L/quiet.log 2>&1
for s in $(cronsessions); do loginctl kill-session -s KILL "$s" >>$L/quiet.log 2>&1; done
for _ in $(seq 10); do quiet $L/quiet-0; grep -q '^crond-process' $L/quiet-0 || break; sleep 1; done

stage layout
# --- What the guest has ------------------------------------------------------
pn() { cat "/sys/class/block/$(basename "$1")/partition"; }
swapdev=$(awk 'NR > 1 && $2 == "partition" {print $1; exit}' /proc/swaps)
RN=$(pn "$CRYPTPART") BN=$(pn "$bootdev") EN=$(pn "$espdev") SN=$(pn "${swapdev:-/dev/null}" 2>/dev/null)
ROOTOPTS=$(awk '$1 !~ /^#/ && $2 == "/" {print $4}' /etc/fstab)
BOOTOPTS=$(awk '$1 !~ /^#/ && $2 == "/boot" {print $4}' /etc/fstab)
ESPOPTS=$(awk '$1 !~ /^#/ && $2 == "/boot/EFI" {print $4}' /etc/fstab)
awk '$1 !~ /^#/ && ($2 == "/" || $2 ~ /^\/boot/ || $3 == "swap")' /etc/fstab >$L/fstab-guest
[[ -n $RN && -n $BN && -n $EN && -n $SN && -n $ROOTOPTS && -n $BOOTOPTS && -n $ESPOPTS ]] ||
    { res FAIL harness "can't read the guest's layout: root $CRYPTPART/$RN boot $bootdev/$BN esp $espdev/$EN swap ${swapdev:-?}/$SN fstab / $ROOTOPTS /boot $BOOTOPTS /boot/EFI $ESPOPTS"; exit 2; }
KCUR=$(readlink /boot/vmlinuz) KVER=${KCUR#vmlinuz-}
[[ -n $KCUR && $KVER != "$KCUR" && -f /boot/$KCUR && -f /boot/initrd-$KVER.img ]] ||
    { res FAIL harness "no current kernel: /boot/vmlinuz -> ${KCUR:-?}, initrd-${KVER:-?}.img"; exit 2; }
echo "$KVER" >$L/kver
find /boot -xdev -maxdepth 1 -type l -printf '%f %l\n' | sort >$L/boot-links
{ uname -r; . /etc/os-release; echo "$PRETTY_NAME ($ID $VERSION_ID)"
  echo "root $rootdev on LUKS2 $CRYPTPART ($RN) boot $bootdev ($BN) esp $espdev ($EN) swap $swapdev ($SN) disk $GDISK; fstab / $ROOTOPTS, /boot $BOOTOPTS, /boot/EFI $ESPOPTS"
  echo "fstab: $(paste -sd';' $L/fstab-guest)"
  echo "current kernel $KVER (running $(uname -r)); /boot's symlinks: $(paste -sd';' $L/boot-links)"
  echo "quiet: $(paste -sd';' $L/quiet-0)"
  rpm -q e2fsprogs util-linux python3 attr acl dosfstools libcap-utils msec shorewall urpmi rpm systemd grub2-efi grub2-common dracut cryptsetup kernel-desktop-latest 2>&1 | paste -sd' '
  echo "versions: $($RS version) | $($RU --version 2>&1 | head -1)"; } >$L/env.txt
cat /sys/kernel/security/lsm >$L/lsm; echo >>$L/lsm
extfeat() { dumpe2fs -h "$1" 2>/dev/null | sed -n 's/^Filesystem features: *//p' | tr ' ' '\n' | grep -v -e '^needs_recovery$' -e '^orphan_present$' -e '^$' | sort | paste -sd' '; }
extgeo() { dumpe2fs -h "$1" 2>/dev/null | grep -E '^(Inode size|Block size|Default mount options|Flex block group size|Default directory hash|Filesystem flags|Total journal size|Reserved block count):' | tr -s ' ' | paste -sd';'; }
fatgeom() {  # DEV: "FAT32 bps=512 spc=8 nfats=2 reserved=32 hidden=2048 rootents=0"
    python3 - "$1" <<'PY'
import struct, sys
b = open(sys.argv[1], "rb").read(512)
bps, spc, res, nf = struct.unpack_from("<HBHB", b, 11)
fsz16 = struct.unpack_from("<H", b, 22)[0]
hid = struct.unpack_from("<I", b, 28)[0]
rent = struct.unpack_from("<H", b, 17)[0]
t = "FAT32" if fsz16 == 0 else (b[54:62].decode("ascii", "replace").strip() or "FAT16")
print(f"{t} bps={bps} spc={spc} nfats={nf} reserved={res} hidden={hid} rootents={rent}")
PY
}
gpt() {  # DISK: label, first-lba, last-lba, then each partition: start, size, type, name
    sfdisk -d "$1" | python3 -c '
import re, sys
ls = sys.stdin.read().splitlines()
hd = dict(l.split(": ", 1) for l in ls if ": " in l and not l.startswith("/"))
print(hd.get("label", "?"), hd.get("first-lba", "?"), hd.get("last-lba", "?"), hd.get("sector-size", "?"))
for l in ls:
    if l.startswith("/") and " : " in l:
        f = dict((k, v.strip().strip(chr(34))) for k, v in re.findall(r"(\w+)=\s*(\"[^\"]*\"|[^,]+)", l.split(" : ", 1)[1]))
        print(f.get("start"), f.get("size"), f.get("type"), f.get("name", "-"), f.get("attrs", "-"))'
}
mkparts() {  # DISK-or-IMAGE: the guest's GPT (its first/last LBA, partitions; fresh ids)
    sfdisk -d "$GDISK" | python3 -c '
import re, sys
ls = sys.stdin.read().splitlines()
ps = [l for l in ls if l.startswith("/") and " : " in l]
print("label: gpt")
for l in ls:  # first and last usable LBA as on vda (sfdisk would start a new table at 2048)
    if l.startswith(("first-lba:", "last-lba:", "sector-size:")): print(l)
for l in ps:
    f = dict(re.findall(r"(\w+)=\s*(\"[^\"]*\"|[^,]+)", l.split(" : ", 1)[1]))
    s = ["start=" + f["start"].strip(), "size=" + f["size"].strip(), "type=" + f["type"].strip()]
    s += ["name=" + f["name"]] if "name" in f else []
    s += ["attrs=" + f["attrs"]] if "attrs" in f else []
    print(", ".join(s))' | sfdisk -q --wipe always "$1" >>$L/sfdisk.log 2>&1
}
mopts() { findmnt -n -o OPTIONS "$1"; }
swapinfo() {  # PARTITION: "SIZE FSTYPE": its size and what blkid finds on it
    echo "$(blockdev --getsize64 "$1") $(blkid -p -o value -s TYPE "$1" 2>/dev/null)"
}
luksinfo() {  # PART: LUKS2's header, as luksFormat's options make it (pikaos4-luks's)
    cryptsetup luksDump "$1" | awk '
        /^Version:/ {print "version " $2}
        /^Data segments:/ {s = "data"} /^Keyslots:/ {s = "key"} /^Tokens:/ {s = ""}
        s == "data" && /^\toffset:/ {print "data-offset " $2}
        s == "data" && /^\tcipher:/ {print "data-cipher " $2}
        s == "data" && /^\tsector:/ {print "sector " $2}
        s == "key" && /^\tKey:/ {print "key-bits " $2}
        s == "key" && /^\tPBKDF:/ {print "pbkdf " $2}
        s == "key" && /^\tTime cost:/ {print "time " $3}
        s == "key" && /^\tMemory:/ {print "memory " $2}
        s == "key" && /^\tThreads:/ {print "threads " $2}' | sort -u | paste -sd' '
}
FEATS=$(extfeat "$rootdev" | tr ' ' ',')
BFEATS=$(extfeat "$bootdev" | tr ' ' ',')
BISZ=$(dumpe2fs -h "$bootdev" 2>/dev/null | sed -n 's/^Inode size: *//p')
BBSZ=$(dumpe2fs -h "$bootdev" 2>/dev/null | sed -n 's/^Block size: *//p')
BJMB=$(dumpe2fs -h "$bootdev" 2>/dev/null | sed -n 's/^Total journal size: *\([0-9]*\)M$/\1/p')
ISZ=$(dumpe2fs -h "$rootdev" 2>/dev/null | sed -n 's/^Inode size: *//p')
BSZ=$(dumpe2fs -h "$rootdev" 2>/dev/null | sed -n 's/^Block size: *//p')
RSV=$(dumpe2fs -h "$rootdev" 2>/dev/null | sed -n 's/^Reserved block count: *//p')
JMB=$(dumpe2fs -h "$rootdev" 2>/dev/null | sed -n 's/^Total journal size: *\([0-9]*\)M$/\1/p')
read -r EBPS ESPC ERES ENF EHID EBITS ERENT < <(python3 - "$espdev" <<'PY'
import struct, sys
b = open(sys.argv[1], "rb").read(512)
bps, spc, res, nf = struct.unpack_from("<HBHB", b, 11)
rent, fsz16 = struct.unpack_from("<H", b, 17)[0], struct.unpack_from("<H", b, 22)[0]
bits = 32 if fsz16 == 0 else (12 if b[54:59] == b"FAT12" else 16)
print(bps, spc, res, nf, struct.unpack_from("<I", b, 28)[0], bits, rent)
PY
)
[[ ${ERENT:-} =~ ^[0-9]+$ && $EBPS -gt 0 && $ESPC -gt 0 ]] || { res FAIL harness "can't read the guest's ESP geometry from $espdev"; exit 2; }
gpt "$GDISK" >$L/gpt-guest
extfeat "$rootdev" >$L/feat-guest; extgeo "$rootdev" >>$L/feat-guest
extfeat "$bootdev" >$L/feat-guest-boot; extgeo "$bootdev" >>$L/feat-guest-boot
luksinfo "$CRYPTPART" >$L/luks-guest
mopts /boot >$L/mopts-guest-boot
fatgeom "$espdev" >$L/fat-guest
{ echo "/ $(mopts /)"; echo "/boot/EFI $(mopts /boot/EFI)"; } >$L/mopts-guest
swapinfo "$swapdev" >$L/swap-guest
echo "mkfs.ext4 -b $BSZ -I $ISZ -J size=$JMB -O none,$FEATS; reserved $RSV; /boot mkfs.ext4 -b $BBSZ -I $BISZ -J size=$BJMB -O none,$BFEATS; mkfs.vfat -F $EBITS -S $EBPS -s $ESPC -R $ERES -f $ENF -h $EHID (root entries $ERENT); / $ROOTOPTS; /boot $BOOTOPTS; ESP $ESPOPTS; LUKS2 $(cat $L/luks-guest)" >>$L/env.txt
mkfs.vfat --help 2>&1 | head -1 >>$L/env.txt

stage scratch stack
# --- The scratch stack ---------------------------------------------------------
# (lazy_journal_init: zeros written through dm-crypt are ciphertext, which the RAM
# disk holds in full: each stack's journal would take its whole size there.)
mkroot() {  # DEV-or-IMAGE: an ext4 made like the guest's /
    mkfs.ext4 -q -F -E lazy_journal_init=1 -b "$BSZ" -I "$ISZ" ${JMB:+-J size=$JMB} -O "none,$FEATS" "$1" || return 1
    # the reserved blocks, if DrakX's mkfs kept another count (not on the smaller non-root image)
    [[ $1 == *nonroot* || -z $RSV || $(dumpe2fs -h "$1" 2>/dev/null | sed -n 's/^Reserved block count: *//p') == "$RSV" ]] || tune2fs -r "$RSV" "$1" >/dev/null
}
mkboot() {  # DEV: an ext4 made like the guest's /boot
    mkfs.ext4 -q -F -b "$BBSZ" -I "$BISZ" ${BJMB:+-J size=$BJMB} -O "none,$BFEATS" "$1"
}
mkluks() {  # PART NAME: LUKS2 made with the guest's header parameters, opened with a key file (elementary8-luks's)
    local la
    read -r -a la <<<"$(cryptsetup luksDump "$CRYPTPART" | awk '
        /^Data segments:/ {s = "data"} /^Keyslots:/ {s = "key"} /^Tokens:/ {s = ""}
        s == "data" && /^\toffset:/ && !o {o = $2} s == "data" && /^\tcipher:/ && !c {c = $2} s == "data" && /^\tsector:/ && !z {z = $2}
        s == "key" && /^\tKey:/ && !k {k = $2} s == "key" && /^\tPBKDF:/ && !p {p = $2}
        s == "key" && /^\tTime cost:/ && !t {t = $3} s == "key" && /^\tMemory:/ && !m {m = $2} s == "key" && /^\tThreads:/ && !h {h = $2}
        END {print c, z, k, p, t, m, h, o / 512}')"
    [[ -f $W/luks-key ]] || head -c 64 /dev/urandom >$W/luks-key
    cryptsetup luksFormat -q --type luks2 --cipher "${la[0]}" --sector-size "${la[1]}" --key-size "${la[2]}" --pbkdf "${la[3]}" \
        --pbkdf-force-iterations "${la[4]}" --pbkdf-memory "${la[5]}" --pbkdf-parallel "${la[6]}" --offset "${la[7]}" \
        --key-file $W/luks-key "$1" >>$L/luks.log 2>&1 &&
        cryptsetup open --allow-discards --key-file $W/luks-key "$1" "$2" >>$L/luks.log 2>&1
}
mkesp() {  # DEV: a FAT with the guest's ESP's type and geometry (a fresh volume id; no label)
    mkfs.vfat -F "$EBITS" -S "$EBPS" -s "$ESPC" -R "$ERES" -f "$ENF" -h "$EHID" $([[ $ERENT -eq 0 ]] || echo "-r $ERENT") "$1"
}
mkfeat() {  # IMAGE MOUNTPOINT: ubuntu26-uefi's ext4 with ext4's optional features
    truncate -s 256M "$1" && mkfs.ext4 -q -F -O project,casefold "$1" && mkdir -p "$2" && mount -o loop "$1" "$2"
}
mkstack() {  # PARTPREFIX ROOTMOUNT FEATIMAGE SET: the ESP, swap, /boot's ext4 and LUKS2 (bkst_SET) holding the ext4 on PARTPREFIX{EN,SN,BN,RN}; the ext4 at ROOTMOUNT, /boot, the ESP and feat inside the tree
    local p=$1 r=$2 t=$2$D m=/dev/mapper/bkst_$4
    [[ $r == /mnt/src ]] && t=$D
    mkesp "${p}$EN" >>$L/mkfs.log 2>&1 && mkswap "${p}$SN" >>$L/mkfs.log 2>&1 && mkboot "${p}$BN" >>$L/mkfs.log 2>&1 &&
        mkluks "${p}$RN" "bkst_$4" && mkroot "$m" >>$L/mkfs.log 2>&1 || return 1
    mkdir -p "$r" && mount -o "$ROOTOPTS" "$m" "$r" && mkdir -p "$t/boot" || return 1
    mount -t ext4 -o "$BOOTOPTS" "${p}$BN" "$t/boot" && mkdir -p "$t/boot/EFI" || return 1
    mount -t vfat -o "$ESPOPTS" "${p}$EN" "$t/boot/EFI" && mkfeat "$3" "$t/feat"
}
mkparts $DISK && udevadm settle && mkstack $DISK /mnt/src $W/srcfeat.img src ||
    { res FAIL harness "no scratch stack on $DISK: $(tail -3 $L/sfdisk.log $L/luks.log $L/mkfs.log 2>/dev/null | paste -sd' ')"; exit 2; }
gpt $DISK >$L/gpt-src
extfeat /dev/mapper/bkst_src >$L/feat-src; extgeo /dev/mapper/bkst_src >>$L/feat-src
extfeat $DISK$BN >$L/feat-src-boot; extgeo $DISK$BN >>$L/feat-src-boot
luksinfo $DISK$RN >$L/luks-src
mopts $D/boot >$L/mopts-src-boot
fatgeom $DISK$EN >$L/fat-src
{ echo "/ $(mopts /mnt/src)"; echo "/boot/EFI $(mopts $D/boot/EFI)"; } >$L/mopts-src
swapinfo $DISK$SN >$L/swap-src
ALL_MOUNTS="/mnt/src $D/boot $D/boot/EFI $D/feat"
for m in $ALL_MOUNTS; do mount -o remount,strictatime "$m"; done

stage fixture: torture
# --- the fixture ------------------------------------------------------------
# torture.sh, but with 8 MiB of random bytes instead of 1 GiB.  What
# torture.sh sets with setfattr/setfacl/setcap is set again from Python
# below, so the fixture is the same whatever the guest has installed.
export TORTURE_BIG_MB=8; cp $B/torture.sh $W/torture.sh   # big-random: 8 MiB, not 1 GiB
bash $W/torture.sh $D 2>$L/torture.err
T=$D/root/bko-torture
python3 - $T <<'PY' 2>>$L/fixture.err
import os, struct, sys
T = sys.argv[1]
def acl(entries):
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", t, p, i) for t, p, i in entries)
X = 0xffffffff
os.setxattr(f"{T}/acl-file", "system.posix_acl_access",
            acl([(1, 6, X), (2, 7, 1234), (4, 4, X), (8, 4, 5678), (0x10, 7, X), (0x20, 4, X)]))
os.setxattr(f"{T}/acl-dir", "system.posix_acl_access",
            acl([(1, 7, X), (2, 5, 1234), (4, 5, X), (0x10, 5, X), (0x20, 5, X)]))
os.setxattr(f"{T}/acl-dir", "system.posix_acl_default",
            acl([(1, 7, X), (2, 7, 1234), (4, 5, X), (8, 5, 5678), (0x10, 7, X), (0x20, 5, X)]))
f = f"{T}/xattr-file"
for n, v in [("user.backotter", b"hello"), ("user.binary", bytes.fromhex("00ff10fe7f")),
             ("user.large", b"x" * 3000), ("user.empty", b""), ("user.zz-first", b"z"),
             ("trusted.backotter", b"root-only"), ("security.bko", b"sec")]:
    os.setxattr(f, n, v)
# cap_net_admin,cap_net_raw+ep (VFS_CAP_REVISION_2, effective)
os.setxattr(f"{T}/cap-binary", "security.capability", struct.pack("<5I", 0x02000001, (1 << 12) | (1 << 13), 0, 0, 0))
for p, n in [("symlink", "trusted.on-symlink"), ("symlink", "security.on-symlink"),
             ("fifo", "trusted.on-fifo"), ("chardev", "trusted.on-dev"), ("sticky-dir", "user.on-dir")]:
    os.setxattr(f"{T}/{p}", n, n.encode(), follow_symlinks=False)
PY
# The guest's own files at their own paths in the tree (the tree is like /):
# its set-id programs and files with capabilities, shadow, passwd, group,
# fstab, os-release, /boot (the current kernel's files, the older ones' but
# their initrd and System.map, the symlinks, dracut/, grub2 with install.sh
# and grubenv), dracut's drop-ins, GRUB's defaults, msec's and shorewall's
# and urpmi's /etc, rpm's sqlite database, /var/lib/urpmi, tester's home
# (with /home's metadata), the journal with its ACLs if the guest keeps one;
# hard-linked files and files with holes (ubuntu26-uefi's guest/ copies).
stage fixture: real files
n=0
cpreal() {  # PATH...: cp -a each to the tree at its own path (parents with the guest's metadata)
    local f d
    for f in "$@"; do
        [[ -e $f || -L $f ]] || { echo "real: missing $f" >>$L/fixture.err; continue; }
        d=$(dirname "$f"); mkdir -p "$D$d"
        cp -a --preserve=all "$f" "$D$d/" 2>>$L/fixture.err && n=$((n + 1)) && echo "real: $f" >>$L/real.txt
    done
}
cpopt() {  # PATH...: as cpreal, for files an install may not have: noted, not missed
    local f
    for f in "$@"; do
        if [[ -e $f || -L $f ]]; then cpreal "$f"; else echo "real (optional): none: $f" >>$L/env.txt; fi
    done
}
SETID=$(find / -xdev -type f -perm /6000 2>/dev/null | sort)
CAPS=$(python3 - <<'PY'
import os
out = []
for top in ["/usr", "/etc", "/opt"]:
    for d, ds, fs in os.walk(top):
        for f in fs:
            p = os.path.join(d, f)
            try:
                if not os.path.islink(p) and "security.capability" in os.listxattr(p): out.append(p)
            except OSError: pass
print(" ".join(out))
PY
)
echo "set-id programs: $(echo "$SETID" | wc -w): $(echo $SETID)" >>$L/env.txt
echo "files with capabilities: ${CAPS:-none}" >>$L/env.txt
# shellcheck disable=SC2086
cpreal $SETID $CAPS /etc/shadow /etc/passwd /etc/group /etc/fstab /etc/crypttab /usr/lib/os-release /etc/hostname \
       /etc/default/grub /etc/dracut.conf.d /etc/security/msec /etc/shorewall /etc/urpmi /etc/ssh/sshd_config
cpopt /etc/gshadow /etc/os-release /etc/mageia-release /etc/sudoers /etc/locale.conf /etc/vconsole.conf /etc/shorewall6 \
      /etc/cron.hourly/msec /etc/sysconfig/msec
for f in /boot/* /boot/.[!.]*; do
    [[ -e $f || -L $f ]] || continue
    [[ $f == /boot/EFI ]] && continue   # the ESP: below
    if [[ ! -L $f ]]; then
        case ${f##*/} in
            initrd-*|System.map-*)
                [[ ${f##*/} == *"-$KVER" || ${f##*/} == "initrd-$KVER.img" ]] || { echo "boot: left out $f (an older kernel's initrd or System.map)" >>$L/env.txt; continue; } ;;
        esac
    fi
    cpreal "$f"
done
# The package databases: nothing in the guest writes them now (no rpm or
# urpmi runs, the timers are stopped).  The sums are what the source's copy
# is judged by; the rpm -qa count what each restored copy must still give.
cpreal /var/lib/rpm /var/lib/urpmi
(cd / && find var/lib/rpm -type f ! -name '*-shm' -exec sha256sum {} + | sort -k2) >$L/rpm-guest.sha256
rpm -qa 2>/dev/null | sort >$L/rpm-qa-guest
rpmqa() {  # ROOT OUT: rpm -qa of a throwaway copy of ROOT/var/lib/rpm (sqlite may write its -wal and -shm)
    rm -rf $W/rpmchk; cp -a "$1/var/lib/rpm" $W/rpmchk && rpm -qa --dbpath $W/rpmchk 2>$2.err | sort >$2; rm -rf $W/rpmchk
}
echo "rpm database: $(du -sh /var/lib/rpm | cut -f1) ($(ls -A /var/lib/rpm | paste -sd' ')), $(wc -l <$L/rpm-qa-guest) packages; /var/lib/urpmi $(du -sh /var/lib/urpmi | cut -f1)" >>$L/env.txt
ref() { chmod --reference="$2" "$1"; chown --reference="$2" "$1"; touch -h --reference="$2" "$1"; }
mkdir -p $D/home && ref $D/home /home
cpreal /home/tester
if [[ -d /var/log/journal ]]; then cpreal /var/log/journal; echo "journal: kept (/var/log/journal)" >>$L/env.txt
else echo "journal: none (no /var/log/journal: the guest's journal is volatile)" >>$L/env.txt; fi
for p in /boot /etc /etc/default /etc/security /etc/ssh /etc/sysconfig /etc/cron.hourly /usr /usr/bin /usr/sbin /usr/lib /usr/lib64 /usr/libexec /var /var/lib /var/log; do
    [[ -d $D$p && ! -L $D$p ]] && ref $D$p $p
done
# The journal's ACLs and xattrs, as the guest has them (cp copies them;
# this makes sure).
[[ -d /var/log/journal ]] && python3 - /var/log/journal $D/var/log/journal <<'PY' 2>>$L/fixture.err
import os, sys
a, b = sys.argv[1], sys.argv[2]
for dp, dns, fns in os.walk(a):
    for n in [""] + dns + fns:
        p = os.path.join(dp, n) if n else dp
        q = os.path.join(b, os.path.relpath(p, a))
        if not os.path.lexists(q):
            print(f"fixture: skipped: journal copy lacks {q}", file=sys.stderr); continue
        for x in os.listxattr(p, follow_symlinks=False):
            v = os.getxattr(p, x, follow_symlinks=False)
            try: cur = os.getxattr(q, x, follow_symlinks=False)
            except OSError: cur = None
            if cur != v: os.setxattr(q, x, v, follow_symlinks=False)
PY
G=$D/guest; mkdir -p $G
for f in $(find /usr /etc -xdev -type f -links +1 2>/dev/null | head -2) \
         $(find / -xdev -path /mnt -prune -o -type f -size +0 -printf '%b %s %p\n' 2>/dev/null | awk '$1*512 < $2 {print $3}' | grep -v -e '^/root/' -e '^/var/log/journal/' -e '^/proc/' | head -5); do
    [ -e "$f" ] || continue
    mkdir -p "$G$(dirname "$f")"
    cp -a --sparse=always "$f" "$G$f" 2>>$L/fixture.err && n=$((n+1)) && echo "guest file: $f" >>$L/real.txt
done
echo "real files copied: $n" >>$L/env.txt
stage fixture: ext4 items
# Owners with no name, big ids, rdev 0, more inode flags (ubuntu26-uefi's)
mkdir -p $D/noname-dir; chown 4321:8765 $D/noname-dir; touch $D/noname-dir/f; chown 54321:65432 $D/noname-dir/f
touch $D/bigid; chown 3000000000:3000000001 $D/bigid
mknod $D/rdev0-char c 0 0; mknod $D/rdev0-block b 0 0
for fl in S A j s u c t T x; do
    echo $fl >$D/flag-$fl; chattr +$fl $D/flag-$fl 2>>$L/torture.err
    [[ $(lsattr -d $D/flag-$fl 2>/dev/null | cut -d' ' -f1) == *"$fl"* ]] && echo "flag $fl kept" >>$L/env.txt || { echo "flag $fl not kept on ext4" >>$L/env.txt; rm -f $D/flag-$fl; }
done
mkdir $D/dirsync-dir; chattr +D $D/dirsync-dir
mkdir $D/topdir; chattr +T $D/topdir 2>>$L/torture.err
echo ai >$D/append-nodump; chattr +a +d $D/append-nodump
mkdir $D/immutable-dir; echo in >$D/immutable-dir/inside; chattr +i $D/immutable-dir
echo ap >$D/append-only2; chattr +a $D/append-only2
mkdir -p $D/empty-deep/a/b/c/d/e/f/g
# Project IDs and casefolding on the feature ext4
F=$D/feat
echo p >$F/projid-file; chattr -p 42 $F/projid-file
mkdir $F/projid-dir; chattr +P -p 43 $F/projid-dir; echo inh >$F/projid-dir/inherits; mkdir $F/projid-dir/sub
mkdir $F/casefold-dir; chattr +F $F/casefold-dir; echo m >$F/casefold-dir/MixedCase; mkdir $F/casefold-dir/SubDir
mkdir $F/casefold-dir/SubDir/nested
mkdir $F/casefold-projid; chattr +F +P -p 44 $F/casefold-projid; echo x >$F/casefold-projid/Both
echo i >$F/immutable-projid; chattr -p 45 $F/immutable-projid; chattr +i $F/immutable-projid
truncate -s 1M $F/sparse-projid; echo e >>$F/sparse-projid; chattr -p 46 $F/sparse-projid
[[ $(lsattr -d $F/casefold-dir | cut -d' ' -f1) == *F* ]] || echo "fixture: skipped: casefolding on $F" >>$L/fixture.err
[[ $(lsattr -p $F/projid-file | awk '{print $1}') == 42 ]] || echo "fixture: skipped: project IDs on $F" >>$L/fixture.err
lsattr -p -R $F >>$L/env.txt 2>&1
# The ESP: the guest's own (EFI/mageia/grubx64.efi, the empty EFI/BOOT) at its
# own paths with its times and FAT attributes, the sha256 of each as the guest
# has it; then FAT's own: hidden, system, archive set and cleared, read-only by
# chmod and by attribute, on files and dirs; long, case-mixed and UTF-8 names;
# deep, empty and big dirs; FAT's time limits.
E=$D/boot/EFI
fat() {  # PATH ATTRS: FAT_IOCTL_SET_ATTRIBUTES
    python3 -c 'import fcntl,os,struct,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.ioctl(fd,0x40047211,struct.pack("I",int(sys.argv[2],0))); os.close(fd)' "$1" "$2" ||
        echo "fixture: skipped: FAT attributes $2 on $1" >>$L/fixture.err
}
stage fixture: the ESP
python3 - /boot/EFI $E $L/esp-guest.sha256 <<'PY' >>$L/env.txt 2>>$L/fixture.err || echo "fixture: skipped: the copy of the guest's ESP" >>$L/fixture.err
import fcntl, hashlib, os, shutil, sys
a, b, sums = sys.argv[1:4]
copied, dirs = [], []
for dp, dns, fns in os.walk(a):
    rel = os.path.relpath(dp, a)
    q = b if rel == "." else os.path.join(b, rel)
    for n in sorted(dns):
        os.mkdir(os.path.join(q, n))
    for n in sorted(fns):
        p = os.path.join(dp, n)
        shutil.copyfile(p, os.path.join(q, n))
        st = os.stat(p)
        os.utime(os.path.join(q, n), ns=(st.st_atime_ns, st.st_mtime_ns))
        copied.append((p, os.path.join(q, n)))
    if rel != ".":
        dirs.append((dp, q))
for p, q in reversed(dirs):  # dirs' times once their contents are in (FAT's root has none)
    st = os.stat(p)
    os.utime(q, ns=(st.st_atime_ns, st.st_mtime_ns))
for p, q in copied + dirs:  # then the FAT attributes, as the guest's
    fd = os.open(p, os.O_RDONLY); v = fcntl.ioctl(fd, 0x80047210, b"\0" * 4); os.close(fd)
    fd = os.open(q, os.O_RDONLY); fcntl.ioctl(fd, 0x40047211, v); os.close(fd)
def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for c in iter(lambda: f.read(1 << 20), b""):
            h.update(c)
    return h.hexdigest()
with open(sums, "w") as f:  # what the guest's ESP holds, to judge the copy by
    for p, q in copied:
        f.write(f"{sha256(p)}  boot/EFI/{os.path.relpath(p, a)}\n")
print(f"esp: {len(copied)} files and {len(dirs)} dirs copied from the guest's ESP")
PY
[[ -d $E/EFI/BOOT ]] || { mkdir $E/EFI/BOOT && echo "esp: the guest's has no EFI/BOOT; an empty one made" >>$L/env.txt; }
(
cd $E || exit 1
echo h >hidden; fat hidden 0x22
echo s >system; fat system 0x24
echo hs >hidden-system-noarchive; fat hidden-system-noarchive 0x06
echo n >archive-cleared; fat archive-cleared 0
echo a >archive-set; fat archive-set 0x20
echo r >readonly-chmod; chmod a-w readonly-chmod
echo r >readonly-attr; fat readonly-attr 0x21
mkdir hidden-dir system-dir readonly-dir; echo in >hidden-dir/f; echo in >readonly-dir/f
fat hidden-dir 0x12; fat system-dir 0x14; fat readonly-dir 0x11
: >"name with spaces"; : >MixedCase.Txt; : >UPPER.TXT; : >"a+b,c;d=e[f]"; : >.dotfile
# A UTF-8 name needs the mount's utf8 or iocharset=utf8 (DrakX's fstab
# has the latter); without either this is a note.
if [[ ,$ESPOPTS, == *,utf8,* || ,$ESPOPTS, == *,iocharset=utf8,* ]]; then
    : >"café-ünïcode" || echo "fixture: skipped: a UTF-8 name" >>$L/fixture.err
else
    : >"café-ünïcode" 2>/dev/null && echo "esp: a UTF-8 name made without utf8 ($ESPOPTS)" >>$L/env.txt ||
        echo "esp: no UTF-8 name: the ESP is mounted without utf8 ($ESPOPTS)" >>$L/env.txt
fi
: >"$(head -c 200 /dev/zero | tr '\0' n)"
mkdir -p EFI/BKO; head -c 307200 /dev/urandom >EFI/BKO/bkox64.efi; head -c 20971520 /dev/urandom >big
d=deep; for i in $(seq 30); do d=$d/level$i; done; mkdir -p $d; echo bottom >$d/bottom
: >empty; mkdir empty-dir
mkdir big-dir; for i in $(seq 300); do : >"big-dir/entry-$i-padding-padding"; done
touch -d 1980-01-01T00:00:00 fat-min; touch -d 2107-12-31T23:59:58 fat-max
touch -d 2001-02-03T04:05:08 even-second
echo atime >atime; touch -m -d 2002-03-04T05:06:08 atime; touch -a -d 2003-04-05T00:00:00 atime
touch -m -d 2002-03-04T05:06:08 readonly-dir hidden-dir; touch -a -d 2003-04-05T00:00:00 readonly-dir hidden-dir
)
# The directory above the backed-up path, with metadata of its own
chown 4321:8765 $A; chmod 2751 $A
python3 - $A <<'PY'
import os, struct, sys
X = 0xffffffff
os.setxattr(sys.argv[1], "user.ancestor", b"anc"); os.setxattr(sys.argv[1], "trusted.ancestor", b"t")
os.setxattr(sys.argv[1], "system.posix_acl_access", struct.pack("<I", 2) + b"".join(
    struct.pack("<HHI", t, p, i) for t, p, i in [(1, 7, X), (2, 5, 1234), (4, 5, X), (0x10, 5, X), (0x20, 1, X)]))
PY
# $E is the FAT's root, which has no times: left as it is.
touch -h -m -d '2004-05-06 07:08:09.123456789' $A $D $F
touch -h -a -d '2005-06-07 08:09:10.987654321' $A $D $F
sync
noatime() { for m in $ALL_MOUNTS; do mount -o remount,noatime "$m"; done; }
strictatime() { for m in $ALL_MOUNTS; do mount -o remount,strictatime "$m"; done; }
rec() { python3 $B/fsmeta.py record "$1" "$2" --skip root/bko-torture/socket; }
cmp() { python3 $B/fsmeta.py compare "$1" "$2" --json "$3" >"$3.txt" 2>&1; }
stage record source
noatime
rec $D $L/src0.json
python3 $B/fatattr.py $E $L/src.fat.json
python3 - $L/src0.json <<'PY' >>$L/env.txt
import json, sys
sys.path.insert(0, "/root/bk"); import fsmeta
d = json.load(open(sys.argv[1]))
print("fixture:", len(d), "entries; coverage", json.dumps(fsmeta.coverage(d), sort_keys=True))
PY
anc_stat() { python3 - "$1" <<'PY'
import os, sys
p = sys.argv[1]; st = os.lstat(p)
x = sorted((n, os.getxattr(p, n, follow_symlinks=False).hex()) for n in os.listxattr(p, follow_symlinks=False))
print(oct(st.st_mode & 0o7777), f"{st.st_uid}:{st.st_gid}", st.st_mtime_ns, x)
PY
}
anc_stat $A >$L/anc-src

# --- backups ----------------------------------------------------------------
# The two snapshots compared below are taken with the source mounted
# noatime (so that neither backup changes what the other sees); then one
# more backup with each tool, mounted strictatime, for the atimes.
bk() {  # TOOL REPO
    if [[ $1 == *rustic* ]]; then
        { $1 --no-progress --no-cache -r $2 init && $1 --no-progress --no-cache -r $2 backup --set-atime yes $D; } >$L/$(basename $2).backup 2>&1
    else
        { $1 -r $2 init -q && $1 -r $2 backup -q --with-atime $D; } >$L/$(basename $2).backup 2>&1
    fi
    echo $?
}
for t in restic rustic; do
    bin=$RS; [ $t = rustic ] && bin=$RU
    stage backup $t; s=$(bk $bin $W/repo-$t); st backup-$t $s
done
for t in restic rustic; do
    bin=$RS; [ $t = rustic ] && bin=$RU
    rec $D $L/src-before-atime-$t.json
    stage backup strictatime $t; strictatime; s=$(bk $bin $W/repo-atime-$t); noatime
    st backup-atime-$t $s
    rec $D $L/src-after-atime-$t.json
done

stage nodes and checks
# --- same repository format ---------------------------------------------------
rt_nodes $RS $W/repo-restic $D >$L/nodes.restic 2>$L/nodes.err
rt_nodes $RS $W/repo-rustic $D >$L/nodes.rustic 2>>$L/nodes.err
rt_node_diff $L/nodes.restic $L/nodes.rustic >$L/nodes.diff 2>&1; st nodes $?
$RS -r $W/repo-rustic check --read-data >$L/check-restic-on-rustic.log 2>&1; st check-restic-on-rustic $?
$RU --no-progress --no-cache -r $W/repo-restic check --read-data >$L/check-rustic-on-restic.log 2>&1; st check-rustic-on-restic $?
# The ancestor (anc1): both tools store its lstat; compared node by node.
rt_nodes $RS $W/repo-restic $A >$L/anc.restic 2>/dev/null; rt_nodes $RS $W/repo-rustic $A >$L/anc.rustic 2>/dev/null
grep -P '^\.\t' $L/anc.restic >$L/anc1.restic; grep -P '^\.\t' $L/anc.rustic >$L/anc1.rustic

# --- restores in four directions --------------------------------------------
# Each target: a disk image laid out as the guest's disk, its file systems
# made and mounted as the source's (as BackOtter mounts a machine's file
# systems before it restores).
restore() {  # TOOL REPO TARGET
    if [[ $1 == *rustic* ]]; then $1 --no-progress --no-cache -r $2 restore --numeric-id latest $3
    else $1 -r $2 restore -q latest --target $3; fi
}
DIRS="restic-restic rustic-rustic restic-rustic rustic-restic"
for d in $DIRS; do
    b=${d%-*} r=${d#*-}; bin=$RS; [ $r = rustic ] && bin=$RU
    t=/mnt/t-$d
    truncate -s "$(blockdev --getsize64 "$GDISK")" $W/$d.img && mkparts $W/$d.img && lo=$(losetup -P --show -f $W/$d.img) && udevadm settle &&
        mkstack ${lo}p $t $W/$d-feat.img "$d" || { res FAIL harness "no target stack for $d: $(tail -3 $L/luks.log $L/mkfs.log 2>/dev/null | paste -sd' ')"; continue; }
    echo "$d $lo" >>$L/loops
    gpt $W/$d.img >$L/gpt-$d
    swapinfo ${lo}p$SN >$L/swap-$d
    luksinfo ${lo}p$RN >$L/luks-$d
    echo "${lo}p$BN ${lo}p$RN" >$L/$d.parts
    stage restore $d; restore $bin $W/repo-$b $t >$L/$d.restore 2>&1; st restore-$d $?
    sync; for m in $t $t$D/boot $t$D/boot/EFI $t$D/feat; do mount -o remount,noatime $m; done
    rec $t$D $L/$d.json
    python3 $B/fatattr.py $t$E $L/$d.fat.json
    cmp $L/src0.json $L/$d.json $L/$d.cmp.json
    anc_stat $t$A >$L/$d.anc
    rpmqa $t$D $L/rpm-qa-$d
    findmnt -n -o SOURCE,FSTYPE --target $t$E/. >$L/$d.espmount
    findmnt -n -o SOURCE,FSTYPE --target $t$D/boot/. >$L/$d.bootmount
    # / as restored: its device and type, then the LUKS2 partition under it
    { findmnt -n -o SOURCE,FSTYPE --target $t$D/.; cryptsetup status "bkst_$d" | awk '$1 == "type:" || $1 == "device:" {print $2}'; } | paste -sd' ' >$L/$d.rootmount
    [ -e $t$T/socket ] && echo "socket restored" >>$L/$d.sock
done

# --- restore again over the restored tree, its immutable/append-only files and FAT attributes changed
for d in restic-restic rustic-rustic; do
    b=${d%-*} r=${d#*-}; bin=$RS; [ $r = rustic ] && bin=$RU
    t=/mnt/t-$d$D
    mountpoint -q $t/feat || continue
    chattr -i $t/root/bko-torture/immutable; echo changed >$t/root/bko-torture/immutable; chattr +i $t/root/bko-torture/immutable
    chattr -a $t/root/bko-torture/append-only; echo more >>$t/root/bko-torture/append-only; chattr +a $t/root/bko-torture/append-only
    chattr -i $t/feat/immutable-projid; chmod 0600 $t/feat/immutable-projid; chattr +i $t/feat/immutable-projid
    chattr -i $t/immutable-dir; echo new >$t/immutable-dir/inside; chmod 0700 $t/immutable-dir; chattr +i $t/immutable-dir
    echo changed >$t/root/bko-torture/empty
    # GRUB's own files, as an update's grub2-mkconfig or a saved default leaves them
    chmod 0644 $t/boot/grub2/grub.cfg; echo "# changed" >>$t/boot/grub2/grub.cfg
    echo "grub2-install /dev/vda" >$t/boot/grub2/install.sh; sed -i 's/^boot_success=0/boot_success=1/' $t/boot/grub2/grubenv
    python3 - $t/boot/EFI <<'PY' >>$L/$d.over.before 2>&1
import fcntl, os, struct, sys
E = sys.argv[1]
def setfat(p, v):
    fd = os.open(os.path.join(E, p), os.O_RDONLY); fcntl.ioctl(fd, 0x40047211, struct.pack("I", v)); os.close(fd)
setfat("readonly-attr", 0x20)
open(os.path.join(E, "readonly-attr"), "w").write("changed-contents\n")
setfat("readonly-attr", 0x21)
for p, v in (("hidden", 0x20), ("archive-cleared", 0x20), ("system-dir", 0x10), ("readonly-dir", 0x10)):
    setfat(p, v)
open(os.path.join(E, "EFI/mageia/grubx64.efi"), "r+b").write(b"changed")
print("FAT attributes changed before the restore over: readonly-attr (contents), hidden, archive-cleared, system-dir, readonly-dir; "
      "GRUB (EFI/mageia/grubx64.efi) overwritten; grub.cfg, install.sh and grubenv changed")
PY
    stage restore over $d; restore $bin $W/repo-$b /mnt/t-$d >$L/$d.over 2>&1; st restore-over-$d $?
    sync
    rec $t $L/$d.over.json
    python3 $B/fatattr.py $t/boot/EFI $L/$d.over.fat.json
    cmp $L/src0.json $L/$d.over.json $L/$d.over.cmp.json
done

stage non-root
# --- one non-root run (uid 4321 backs up its own tree and restores it) -------
truncate -s 1G $W/nonroot.img && mkroot $W/nonroot.img >>$L/mkfs.log 2>&1 && mkdir -p /mnt/nonroot && mount -o loop,$ROOTOPTS $W/nonroot.img /mnt/nonroot ||
    res FAIL harness "no ext4 for the non-root run"
N=/mnt/nonroot; mkdir -p $N/src $N/out; chown 4321:4321 $N $N/src $N/out
# /root is 0700: the user runs copies of the binaries and nracl.py
mkdir -p $W/nrbin; install -m 755 $RS $RU $B/nracl.py $W/nrbin/; chmod 755 $W
NRS=$W/nrbin/restic-bko NRU=$W/nrbin/rustic-bko
su_() { setpriv --reuid=4321 --regid=4321 --clear-groups env HOME=/tmp RESTIC_PASSWORD=x RUSTIC_PASSWORD=x "$@"; }
su_ sh -c "cd $N/src && mkdir -p d/e empty && echo a >d/f && chmod 0640 d/f && ln -s f d/l && ln d/f d/hl && mkfifo p && head -c 100000 /dev/urandom >big && truncate -s 10M sparse && echo z >>sparse && chattr +d big && chmod 2750 d/e && touch -d '2003-03-03 03:03:03.3' d/f && python3 $W/nrbin/nracl.py"
echo "nonroot fixture exit $?" >>$L/env.txt
mount -o remount,noatime $N
rec $N/src $L/nr-src.json
for d in $DIRS; do
    b=${d%-*} r=${d#*-}; bb=$NRS; [ $b = rustic ] && bb=$NRU; rb=$NRS; [ $r = rustic ] && rb=$NRU
    if [ ! -d $N/repo-$b ]; then
        if [ $b = rustic ]; then su_ sh -c "$bb --no-progress --no-cache -r $N/repo-$b init && $bb --no-progress --no-cache -r $N/repo-$b backup --set-atime yes $N/src" >$L/nr-$b.backup 2>&1
        else su_ sh -c "$bb -r $N/repo-$b --no-cache init -q && $bb -r $N/repo-$b --no-cache backup -q --with-atime $N/src" >$L/nr-$b.backup 2>&1; fi
        echo "exit $?" >$L/nr-$b.backup.exit
    fi
    mkdir -p $N/out/$d; chown 4321:4321 $N/out/$d
    if [ $r = rustic ]; then su_ $rb --no-progress --no-cache -r $N/repo-$b restore --numeric-id latest:$N/src $N/out/$d >$L/nr-$d.restore 2>&1
    else su_ $rb -r $N/repo-$b --no-cache restore -q latest:$N/src --target $N/out/$d >$L/nr-$d.restore 2>&1; fi
    echo "exit $?" >$L/nr-$d.exit
    rec $N/out/$d $L/nr-$d.json; cmp $L/nr-src.json $L/nr-$d.json $L/nr-$d.cmp.json
done

# --- judge ----------------------------------------------------------------------
df -m /mnt/src $D/boot $E $D/feat /mnt/t-* $N $W >$L/df.txt 2>&1
stage judge
quiet $L/quiet-1
python3 $B/judge.py $L

# --- the logs for the host ------------------------------------------------------
tar -C $L -cf /root/bk/logs.tar .
exit 0
