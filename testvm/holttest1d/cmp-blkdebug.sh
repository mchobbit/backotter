#!/usr/bin/env bash
# Case 07-R of the fsmeta/judge comparisons (the user's of 2026-12-23; fix
# 07, boot-area images, dump's side): what a real FreeBSD gives bko-holt when
# a sector of a boot area returns EIO, and what BASE and FIX store for it.
# The boot disk is never faulted: the fault is QEMU's blkdebug on a scratch
# disk of its own.  On a KVM test host, as m, under cmp-launch.sh (a port of
# its own) and so cmp-run.sh --reserve 2 4 (pick-host --guest freebsd15):
#
#   cmp-blkdebug.sh GUEST WORK ROOT
#
#   GUEST  a FreeBSD test guest (freebsd15): ~/backotter-work/vms/GUEST, its
#          image, id_ed25519 and vm-run-options (its --disk ones attached as
#          they are, on overlays of their own)
#   WORK   a directory in the RAM disk (/mnt/bko-ram/holttest1d/cmpt20-07r):
#          the overlays, the scratch disk, blkdebug's rules; made, and deleted
#          at the end
#   ROOT   the comparison's directory (/bkoscratch/holttest1d/cmp-top20): the
#          binaries are ROOT/base/freebsd/bko-holt and ROOT/fix/freebsd/bko-holt
#          (CMP_BASE_HOLT, CMP_FIX_HOLT others; each checked against a
#          SHA256SUMS beside it or in ROOT/SIDE, when there is one), the records
#          go to ROOT/07r (CMP_OUT another; an earlier one is renamed OUT.1, ...)
#
# Every boot is of fresh qcow2 overlays of the guest's disks in WORK, never
# vm-run --snapshot: QEMU's -snapshot is global, so gpart's writes to the
# scratch disk would land in its temporary file, the dumps' reads would be
# served from there, and the fault would never fire.  The scratch disk,
# WORK/bad.raw (64 MiB, sparse), is given as QEMU arguments after --
# (--qemu-options would replace a guest's own), in PCI slot 28 (0x1c), so
# that the guest's own disk stays the first one, the one the firmware boots:
#
#   -drive if=none,id=bad,snapshot=off,driver=raw,file.driver=blkdebug,
#          file.config=CONF,file.image.driver=file,file.image.filename=bad.raw
#   -device virtio-blk-pci,drive=bad,serial=BKOBAD,addr=0x1c
#
# (QEMU makes vm-run's if=virtio disks after every -device, wherever that
# stands on the command line.  Without a slot of its own the scratch disk,
# still empty in boot 1, came before the guest's, as 07-R's first run found:
# the firmware booted nothing, and the guest would have called it vtbd0.)
#
# The guest finds it by its ident, BKOBAD (diskinfo -s), else as the one disk
# of 64 MiB.  Boots, the guest's own sshd answering as root:
#   1  CONF empty, no fault: gpart create -s gpt; a freebsd-boot partition at
#      sector CMP_P1_START (default 4096: 2 MiB in, beyond the first MiB, whose
#      cached read is fix 10's area, not 07's), 512 KiB, gpart bootcode -p
#      /boot/gptzfsboot (else /boot/gptboot) -i 1; with CMP_ESP (default 1)
#      also an efi partition at 8 MiB, 16 MiB, newfs_msdos -F 16, a few files,
#      unmounted (one, EFI/BOOT/MARK.BIN, begins with a marker, so its first
#      data sector can be found on this host afterwards: cmp-rig.py marker).
#      Both dumps of it as it is: src-SIDE-clean.json.
#   2  CONF's one rule: [inject-error] event "read_aio", errno "5", sector
#      CMP_BAD_SECTOR (default p1 + 128 = 4224: byte 65536 of the boot
#      partition; raw's every read is a read_aio event, and a read that
#      covers the sector fails).  Both dumps (/tmp/base and /tmp/fix, copied
#      in): src-SIDE.json, SIDE.err, SIDE.rc.  (GEOM's tasters at boot may
#      read that sector too: their errors are in logs/boot-dmesg.txt.)
#   3  with CMP_ESP: the rule on MARK.BIN's first sector instead: both dumps
#      as src-esp-SIDE.json, esp-SIDE.err, esp-SIDE.rc (OUT/esp marks it ran).
# Nothing is restored.  The verdict is cmp-rig.py blkdebug's (its header):
# fix's freebsd-boot partition must have boot_code kind "unread", no image
# and the error "reading stopped at byte N of 524288" (N whatever FreeBSD
# gives), and a warning naming --accept-empty DISKp1; base's is recorded,
# whatever it is.  The partitions' objects go to OUT/shape-SIDE.json (07-B's
# shapes are copied from them).  Appended to OUT/report.txt, whose last line
# is RESULT: PASS, FAIL (N FAIL) or HARNESS: WHY.  Exit 0 PASS, 1 FAIL or
# HARNESS, 2 refused before any boot.
#
# QEMU writes its PID to WORK/qemu.pid, and only that PID is ever signalled,
# when its command line names WORK.  Every ssh is under timeout.  The port:
# HT_PORT (cmp-launch.sh's), else SSH_PORT; refused without one.  WORK is
# deleted however the run ends (CMP_KEEP=1 keeps it); OUT keeps every record
# (the dumps, their stderr, gpart's and diskinfo's view, the serial logs:
# a few MB).
set -uo pipefail

W=${BKO_WORK:-/home/m/backotter-work}
HERE=$(dirname "$(realpath "$0")")
T=$(dirname "$HERE")   # this copy's testvm/ (vm-run)
RIG=$HERE/cmp-rig.py
GPATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
die() { echo "cmp-blkdebug: $*" >&2; exit 2; }

[[ $# -eq 3 ]] || die "usage: cmp-blkdebug.sh GUEST WORK ROOT"
G=$1 WORK=$2 ROOT=$3
[[ $G =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "GUEST '$G': a plain name"
PORT=${HT_PORT:-${SSH_PORT:-}}
[[ $PORT =~ ^[1-9][0-9]{3,4}$ ]] || die "no port: HT_PORT or SSH_PORT (cmp-launch.sh exports both)"
export SSH_PORT=$PORT
[[ $WORK == /* && $ROOT == /* ]] || die "WORK and ROOT: absolute paths"
WORK=$(realpath -m -- "$WORK") ROOT=$(realpath -m -- "$ROOT")
[[ $(tr -cd / <<<"$WORK" | wc -c) -ge 3 ]] || die "WORK $WORK: a directory of its own, at least three levels down"
uint='^(0|[1-9][0-9]*)$'
P1=${CMP_P1_START:-4096}
[[ $P1 =~ $uint ]] && ((P1 >= 2048)) || die "CMP_P1_START=$P1: a sector, 2048 or more (beyond the first MiB)"
BAD=${CMP_BAD_SECTOR:-$((P1 + 128))}
[[ $BAD =~ $uint ]] && ((BAD >= P1 && BAD < P1 + 1024)) || die "CMP_BAD_SECTOR=$BAD: a sector of the boot partition ($P1-$((P1 + 1023)))"
ESP=${CMP_ESP:-1}
[[ $ESP == 0 || $ESP == 1 ]] || die "CMP_ESP: 0 or 1"
ESP_START=16384 ESP_SECTORS=32768   # 8 MiB in, 16 MiB long: within bad.raw's 64 MiB, after p1
((P1 + 1024 <= ESP_START)) || die "CMP_P1_START=$P1: the boot partition would run into the ESP at $ESP_START"

gdir=$W/vms/$G gkey=$W/vms/$G/id_ed25519
[[ -d $gdir && -f $gkey ]] || die "no guest $gdir, or no id_ed25519 in it"
fw=() gextra=()
if [[ -f $gdir/vm-run-options ]]; then
    read -ra o < "$gdir/vm-run-options"
    for ((i = 0; i < ${#o[@]}; i++)); do
        case ${o[i]} in
        --disk) d=${o[++i]}; [[ $d == /* ]] || d=$gdir/$d; gextra+=("$d") ;;
        --qemu-options) q=${o[++i]}; [[ $q == /* ]] || q=$gdir/$q; fw+=(--qemu-options "$q") ;;
        --snapshot|--ram|--keep) ;;   # (the boots are on overlays of their own)
        *) fw+=("${o[i]}") ;;
        esac
    done
fi
gimg=$gdir/$G.qcow2
if [[ ! -f $gimg ]]; then
    gimg=
    for f in "$gdir"/*.qcow2; do
        isx=0; for x in "${gextra[@]}"; do [[ $f -ef $x ]] && isx=1; done
        ((isx)) || { gimg=$f; break; }
    done
fi
[[ -n $gimg && -f $gimg ]] || die "no image of $G in $gdir"
imgs=("$gimg" "${gextra[@]}")
for f in "${imgs[@]}"; do [[ -f $f ]] || die "no $f"; done
for c in qemu-img python3 timeout ssh setsid truncate; do command -v "$c" >/dev/null || die "no $c on this host"; done
[[ -x $T/vm-run && -f $RIG ]] || die "no vm-run or cmp-rig.py in $T"
[[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || die "port $PORT is in use"
for k in /dev/kvm; do [[ -r $k && -w $k ]] || die "no access to $k (the kvm group)"; done

sums_want() {  # SUMS NAME: the hash SUMS gives NAME ("HASH  NAME", "HASH *NAME", "./NAME")
    awk -v f="$2" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' "$1" 2>/dev/null
}
declare -A HOLT=() CHECKED=()
HOLT[base]=${CMP_BASE_HOLT:-$ROOT/base/freebsd/bko-holt}
HOLT[fix]=${CMP_FIX_HOLT:-$ROOT/fix/freebsd/bko-holt}
for s in base fix; do
    f=${HOLT[$s]} want=""
    [[ -f $f ]] || die "no $f"
    got=$(sha256sum "$f" | cut -d' ' -f1)
    if [[ -f ${f%/*}/SHA256SUMS ]]; then want=$(sums_want "${f%/*}/SHA256SUMS" bko-holt)
    elif [[ -f $ROOT/$s/SHA256SUMS ]]; then want=$(sums_want "$ROOT/$s/SHA256SUMS" freebsd/bko-holt); fi
    [[ -z $want || $want == "$got" ]] || die "$f is ${got:0:12}; its SHA256SUMS says ${want:0:12}"
    CHECKED[$s]=$([[ -n $want ]] && echo checked || echo unchecked)
done

OUT=$(realpath -m -- "${CMP_OUT:-$ROOT/07r}")
# WORK: new, or empty, or an earlier run's of this script whose PID and QEMU are gone.
if [[ -e $WORK ]]; then
    if [[ -f $WORK/.cmp-rig ]]; then
        read -r opid _ <"$WORK/.cmp-rig"
        [[ $opid =~ ^[0-9]+$ ]] && kill -0 "$opid" 2>/dev/null && die "WORK $WORK is in use (pid $opid)"
        # (qpid set first: with no qemu.pid, read never runs, and set -u would end the script on the unset qpid.)
        qpid=""; read -r qpid 2>/dev/null <"$WORK/qemu.pid"
        [[ $qpid =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$qpid/cmdline" | grep -qF "$WORK/" &&
            die "an earlier run's QEMU (pid $qpid) still has WORK $WORK's disks: stop it first"
        rm -rf --one-file-system "$WORK" || die "can't clear $WORK"
    elif [[ -n $(ls -A "$WORK" 2>/dev/null) ]]; then
        die "WORK $WORK isn't empty, and isn't this script's"
    fi
fi
if [[ -e $OUT ]]; then i=1; while [[ -e $OUT.$i ]]; do i=$((i + 1)); done; mv "$OUT" "$OUT.$i" || die "can't move the earlier $OUT"; fi
mkdir -p "$OUT/logs" || die "can't make $OUT"
mkdir -p "$WORK/tmp" || die "can't make $WORK"
echo "$$ cmp-blkdebug $G" > "$WORK/.cmp-rig"
export TMPDIR=$WORK/tmp

say() { echo "$*" | tee -a "$OUT/report.txt"; }
harness() { echo "$*" >> "$OUT/harness.txt"; say "harness: $*"; }
say "cmp-blkdebug $G on $(hostname -s), port $PORT, work $WORK; boot partition at sector $P1 (512 KiB), the bad sector $BAD; ESP case $ESP"
for s in base fix; do
    echo "$s $(sha256sum "${HOLT[$s]}" | cut -d' ' -f1) ${HOLT[$s]} (${CHECKED[$s]})" | tee -a "$OUT/binaries.txt" | sed 's/^/binary: /' | tee -a "$OUT/report.txt"
done
for f in "${imgs[@]}"; do echo "image $f $(stat -L -c '%s %Y %i' "$f")" >> "$OUT/binaries.txt"; done
echo "tree $(head -n 1 "$T/.backotter-commit" 2>/dev/null || head -n 1 "$T/../COMMIT" 2>/dev/null)" >> "$OUT/binaries.txt"
echo "$P1" > "$OUT/p1-start"
echo 524288 > "$OUT/p1-bytes"   # (gpart add -s 512k, below)

# --- the guest -----------------------------------------------------------------------
# ssh in the background, waited for: a stop's TERM ends the wait at once (make-rescuer.sh's
# ssh_r); finish stops it (SSH_PID).  gsh: a script on stdin for the guest's /bin/sh.
SSH_PID=""
sshrun() {  # INPUT REMOTE_CMD
    local in=$1 rc=0; shift
    timeout "${TMO:-600}" ssh -q -i "$gkey" -p "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ConnectTimeout=30 -o ServerAliveInterval=15 root@127.0.0.1 "$@" < "$in" &
    SSH_PID=$!
    wait "$SSH_PID" || rc=$?
    SSH_PID=""; return $rc
}
gsh() {
    local f=$WORK/tmp/gsh.$$
    { printf 'PATH=%s; export PATH\n' "$GPATH"; cat; } > "$f"
    sshrun "$f" /bin/sh -s
}
put() {  # FILE DEST: FILE to the guest's DEST, mode 755
    sshrun "$1" "cat > '$2' && chmod 755 '$2'"
}
qemu_pid() {
    local p=""
    read -r p 2>/dev/null <"$WORK/qemu.pid"
    [[ $p =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$p/cmdline" | grep -qF "$WORK/" && echo "$p"
    return 0
}
g_up() {  # NAME CONF: fresh overlays of the guest's disks, the scratch disk behind blkdebug with CONF
    local name=$1 conf=$2 log=$OUT/logs/$1-serial.log i ov more=()
    [[ -z $(qemu_pid) ]] || { harness "$name: a QEMU of this run is still up"; return 1; }
    [[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || { harness "$name: port $PORT is taken"; return 1; }
    rm -f "$WORK"/disk-*.qcow2 "$WORK/qemu.pid"
    for i in "${!imgs[@]}"; do
        ov=$WORK/disk-$i.qcow2
        # (Named as the guest's folder names it, links unresolved: vm-run finds a relative
        # --guest-vars or --qemu-options beside it, as ht1-bsd.sh's overlays have them.)
        qemu-img create -q -f qcow2 -b "${imgs[i]}" -F qcow2 "$ov" || { harness "$name: no overlay of ${imgs[i]}"; return 1; }
        ((i == 0)) || more+=(--disk "$ov")
    done
    setsid -f "$T/vm-run" "${fw[@]}" --serial-log "$log" "${more[@]}" "$WORK/disk-0.qcow2" -- \
        -drive "if=none,id=bad,snapshot=off,driver=raw,file.driver=blkdebug,file.config=$conf,file.image.driver=file,file.image.filename=$WORK/bad.raw" \
        -device virtio-blk-pci,drive=bad,serial=BKOBAD,addr=0x1c \
        -pidfile "$WORK/qemu.pid" </dev/null >"$log.vm-run" 2>&1
    local t
    for ((t = 0; t < 120; t++)); do
        TMO=8 gsh <<<true 2>/dev/null && break
        # (QEMU gone after its first half minute: vm-run or QEMU refused, nothing to wait for.)
        [[ -n $(qemu_pid) ]] || ((t < 6)) || break
        sleep 5
    done
    TMO=8 gsh <<<true 2>/dev/null || { harness "$name: $G's SSH didn't answer (logs/$name-serial.log, logs/$name-serial.log.vm-run)"; g_down; return 1; }
    say "boot $name: up (rules ${conf##*/})"
}
g_down() {
    local p; p=$(qemu_pid); [[ -n $p ]] || return 0
    TMO=20 gsh <<<'sync; /sbin/poweroff || /sbin/shutdown -p now' >/dev/null 2>&1
    for _ in $(seq 36); do [[ -n $(qemu_pid) ]] || return 0; sleep 5; done
    kill "$p" 2>/dev/null; sleep 5
    [[ -z $(qemu_pid) ]] || kill -9 "$p" 2>/dev/null
    sleep 1
}
# The scratch disk's name in the guest: ident BKOBAD, else the one disk of 64 MiB.
FIND='for d in $(sysctl -n kern.disks); do [ "$(diskinfo -s $d 2>/dev/null)" = BKOBAD ] && { echo "$d ident"; exit 0; }; done
for d in $(sysctl -n kern.disks); do [ "$(diskinfo $d 2>/dev/null | cut -f3)" = 67108864 ] && { echo "$d size"; exit 0; }; done
exit 1'
DISK=""
find_disk() {  # NAME: DISK set (boot 1), or the same name checked (later boots)
    local got how
    read -r got how < <(gsh <<<"$FIND" 2>/dev/null)
    [[ $got =~ ^[a-z]+[0-9]+$ ]] || { harness "$1: the scratch disk isn't in $G (no ident BKOBAD, no disk of 64 MiB)"; return 1; }
    if [[ -z $DISK ]]; then
        DISK=$got; echo "$DISK" > "$OUT/disk"
        say "the scratch disk is $DISK (by its $how)"
    elif [[ $got != "$DISK" ]]; then
        harness "$1: the scratch disk is $got now, $DISK in boot 1"; return 1
    fi
}
# dumps PREFIX ERRPREFIX: both binaries' dumps in this boot, OUT/PREFIX-SIDE.json, OUT/ERRPREFIX-SIDE.err/.rc
dumps() {
    local pre=$1 epre=$2 s rc
    for s in base fix; do
        put "${HOLT[$s]}" "/tmp/$s" || { harness "copy $s's bko-holt into $G"; return 1; }
    done
    for s in base fix; do
        TMO=900 gsh <<<"/tmp/$s dump" > "$OUT/$pre-$s.json" 2> "$OUT/$epre$s.err"; rc=$?
        echo "$rc" > "$OUT/$epre$s.rc"
        ((rc != 255)) || { harness "$pre-$s: ssh got no answer"; return 1; }
        say "$pre-$s: dump exit $rc"
    done
}
SIG=""
finish() {
    local rc=$?
    trap '' TERM INT HUP
    [[ -z $SSH_PID ]] || { kill "$SSH_PID" 2>/dev/null; wait "$SSH_PID" 2>/dev/null; }
    [[ -z $SIG ]] || harness "stopped by a signal ($SIG)"
    [[ ${CMP_KEEP:-} != 1 ]] || say "note: WORK kept (CMP_KEEP=1): $WORK"
    g_down
    python3 -I "$RIG" blkdebug "$OUT" > "$OUT/verdict.txt" 2>&1; rc=$?
    tee -a "$OUT/report.txt" < "$OUT/verdict.txt"
    # (After the RESULT line nothing more goes into report.txt: the janitor reads its last line.)
    if [[ ${CMP_KEEP:-} != 1 && $(cut -d' ' -f1 "$WORK/.cmp-rig" 2>/dev/null) == "$$" ]]; then
        rm -rf --one-file-system "$WORK"
    fi
    exit "$rc"
}
trap finish EXIT
trap 'SIG=TERM; exit 143' TERM; trap 'SIG=INT; exit 130' INT; trap 'SIG=HUP; exit 129' HUP

truncate -s 64M "$WORK/bad.raw" || { harness "can't make $WORK/bad.raw"; exit 1; }
: > "$WORK/rules-none.ini"
rules() {  # FILE SECTOR: one inject-error rule, EIO on every read covering SECTOR
    printf '[inject-error]\nevent = "read_aio"\nerrno = "5"\nsector = "%s"\n' "$2" > "$1"
    cp "$1" "$OUT/logs/"
}

# --- boot 1: the scratch disk made, no fault ------------------------------------------
g_up make "$WORK/rules-none.ini" || exit 1
find_disk make || exit 1
gsh > "$OUT/logs/make.log" 2>&1 <<EOF
set -e
D=$DISK
gpart create -s gpt \$D
gpart add -b $P1 -s 512k -t freebsd-boot \$D
code=/boot/gptzfsboot; [ -f \$code ] || code=/boot/gptboot
gpart bootcode -p \$code -i 1 \$D
echo "bootcode \$code"
if [ $ESP = 1 ]; then
    gpart add -b $ESP_START -s $((ESP_SECTORS / 2))k -t efi \$D
    newfs_msdos -F 16 -c 4 /dev/\${D}p2 >/dev/null
    mkdir -p /tmp/cmpesp
    mount -t msdosfs /dev/\${D}p2 /tmp/cmpesp
    mkdir -p /tmp/cmpesp/EFI/BOOT
    printf BKO-CMP-ESP-MARK > /tmp/cmpesp/EFI/BOOT/MARK.BIN
    dd if=/dev/random bs=1k count=63 2>/dev/null >> /tmp/cmpesp/EFI/BOOT/MARK.BIN
    echo "cmp-blkdebug.sh's unmounted ESP" > /tmp/cmpesp/README.TXT
    umount /tmp/cmpesp
fi
sync
gpart show -p \$D
diskinfo -v \$D
echo MAKE-OK
EOF
grep -qx MAKE-OK "$OUT/logs/make.log" || { harness "the scratch disk's partitions weren't made (logs/make.log: $(tail -n 1 "$OUT/logs/make.log"))"; exit 1; }
say "made: $(grep -m1 '^bootcode' "$OUT/logs/make.log"), $DISK p1 at sector $P1; ESP case $ESP"
dumps src clean- || exit 1
for s in base fix; do mv "$OUT/src-$s.json" "$OUT/src-$s-clean.json"; done
g_down

ESEC=""
if ((ESP)); then
    ESEC=$(python3 -I "$RIG" marker "$WORK/bad.raw" BKO-CMP-ESP-MARK $((ESP_START * 512)) $(((ESP_START + ESP_SECTORS) * 512))) ||
        { harness "MARK.BIN's marker isn't in the ESP's sectors of bad.raw"; exit 1; }
    echo "$ESEC" > "$OUT/esp-sector"
    say "the ESP's MARK.BIN starts at sector $ESEC"
fi

# --- boot 2: the boot partition's sector fails -----------------------------------------
rules "$WORK/rules-boot.ini" "$BAD"
g_up boot "$WORK/rules-boot.ini" || exit 1
find_disk boot || exit 1
dumps src "" || exit 1
TMO=60 gsh <<<"dmesg | tail -n 60" > "$OUT/logs/boot-dmesg.txt" 2>&1
g_down

# --- boot 3: the ESP's used cluster fails -----------------------------------------------
if ((ESP)); then
    rules "$WORK/rules-esp.ini" "$ESEC"
    g_up esp "$WORK/rules-esp.ini" || exit 1
    find_disk esp || exit 1
    dumps src-esp esp- || exit 1
    touch "$OUT/esp"
    TMO=60 gsh <<<"dmesg | tail -n 60" > "$OUT/logs/esp-dmesg.txt" 2>&1
    g_down
fi
exit 0   # (finish judges and sets the exit status)
