#!/usr/bin/env bash
# The whole-disk case of the fsmeta/judge comparisons (the user's of
# 2026-12-23; branch fix/whole-disk-content): what is on a disk itself, over
# or under what is left of a partition table, dumped, backed up and rebuilt by
# each side's bko-holt through HoltTest's BIOS rescuer.  Run as root on a test
# host, under cmp-launch.sh (a port of its own) and so cmp-run.sh --reserve 6 4:
#
#   cmp-wd.sh CASE WORK ROOT
#
#   CASE  wd-A  in use, over an older GPT whose copy at the disk's end is there
#               still: ext4, f2fs, swap, a PV, LUKS2, an ext4 that an automount
#               of type auto mounts
#         wd-B  in use, over the protective MBR of a lost GPT: an md 1.2 mirror
#               of two whole disks, ext4, btrfs
#         wd-M  md 1.1 and md 0.90 mirrors of whole disks over older GPTs
#         wd-F  FATs of the whole disk over an older GPT: mkfs.fat -I's, one
#               with no partition entry, one of an odd number of sectors, two
#               FAT32s (backup boot sector at 6 and at 12)
#         wd-C  in use by nothing: an MBR with nothing but its code, an ext4
#               over an older GPT
#         wd-W  at a waiting automount, over an older GPT: an ext4 that the
#               line names by its path, of type auto; the ext4 of a running md
#               0.90 mirror, whose halves show it at their start too
#         wd-V  dumps and plans alone, a shape at a time (what must stay as it
#               was, or be refused before anything is written)
#   WORK  a directory in the RAM disk for the disks and the boots
#         (/mnt/bko-ram/holttest1d/cmp-wd-A): made, and deleted at the end
#   ROOT  the comparison's directory (/bkoscratch/holttest1d/cmp-wd): the
#         sides' binaries are ROOT/SIDE/linux/bko-holt (each checked against
#         a SHA256SUMS beside it or in ROOT/SIDE, when there is one), and the
#         records go to ROOT/CASE (CMP_OUT another; an earlier one is renamed
#         OUT.1, OUT.2, ...)
#
# CMP_WD_SHAPES="ext4 swap": these shapes instead of the case's own (what one
# side alone refuses hides what it would do with the rest).  The shapes, how
# each is made and what it must be are cmp-wd-guest.sh's; what each side must
# show, cmp-wd.py's (SHAPES).  The sides are CMP_SIDES (default "fix base"; wd-F
# "fix fixnobb base", fixnobb being FIX without the FAT32 backup boot sector's
# commit).  EACH SIDE LOADS ITS OWN DUMP: the dump is what the branch changes.
# (cmp-loop.sh's cases load the first side's.)
#
# Boots, each on a throwaway qcow2 overlay of the rescuer in WORK, its disks
# sparse raw files there (cmp-loop.sh's header says why):
#   1  build: the root (cmp-loop.sh's: the rescuer's own tree) on vdb, the
#      shapes from vdc on, the repository's disk last
#   2  source, a real boot later: each shape checked (its bytes, and that the
#      kernel shows no partition), its own tools' word of it (cmp-wd.py probe),
#      then in use under the root, by the root's own fstab, crypttab and
#      mdadm.conf, read-only; a dump by each side, chrooted there (the
#      automount waiting again before each); one rustic-bko backup of the root
#      and all under it, and fsmeta.py's record
#   3  rebuild, a side at a time, onto disks used before (a GPT and an ext4 on
#      each but the root's): plan, as text and --json.  Refused: the partition
#      stage with --commit must refuse too, the targets' first and last MiB as
#      they were, and the side is done.  Else every stage, partition to close
#   4  verify: the restored disks alone: probed, put in use by the restored
#      root's own lines, dumped by the same side, fsmeta.py's record; judge.py,
#      fsmeta.py compare and judge.py fs on this host
# wd-F's first side again after the others, SIDE-grow, onto targets
# CMP_WD_GROW MiB (64; 0: not) bigger, but the odd FAT's.  wd-V has boots 1 and
# 2 (a dump of the root and that shape's disks alone, by each side) and 3 (its
# plans, and for a refused one the partition stage).
#
# QEMU writes its PID to WORK/qemu.pid, and only that PID is ever signalled,
# when its command line names WORK.  Every ssh is under timeout.  The verdict is
# cmp-wd.py judge's, appended to OUT/report.txt, whose last line is RESULT:
# PASS, FAIL (N FAIL) or HARNESS: WHY; it can be had again from OUT alone.  A
# rig failure (no SSH, a shape that isn't what it stands for) goes to
# OUT/harness.txt.  Exit: 0 PASS, 1 FAIL or HARNESS, 2 refused before any boot.
# WORK is deleted however the run ends (CMP_KEEP=1 keeps it); OUT holds every
# record.  The port: HT_PORT (cmp-launch.sh's), else SSH_PORT.  f2fs-tools
# comes from /bkoscratch/holttest1d/bin into the throwaway overlay, never into
# the shared rescuer.
set -uo pipefail

W=${BKO_WORK:-/home/m/backotter-work}
HERE=$(dirname "$(realpath "$0")")
T=$(dirname "$HERE")   # this copy's testvm/ (vm-run, compare/fsmeta.py)
GUEST=$HERE/cmp-wd-guest.sh PY=$HERE/cmp-wd.py
die() { echo "cmp-wd: $*" >&2; exit 2; }

[[ $# -eq 3 ]] || die "usage: cmp-wd.sh wd-A|wd-B|wd-M|wd-F|wd-C|wd-W|wd-V WORK ROOT"
CASE=$1 WORK=$2 ROOT=$3
SIDES_WANTED="fix base" GROW=0
case $CASE in
    wd-A) WANTED="ext4 f2fs swap pv luks auto" ;;
    wd-B) WANTED="md12 pext4 pbtrfs" ;;
    wd-M) WANTED="md11 md090" ;;
    wd-F) WANTED="fat16 fatnombr fatodd fat32 fat32b" SIDES_WANTED="fix fixnobb base" GROW=${CMP_WD_GROW:-64} ;;
    wd-C) WANTED="code idle" ;;
    wd-W) WANTED="autopath mdauto" ;;
    wd-V) WANTED="stage mid tail fatgrow p1 swap64 xfs copy fatidle md11s mdhalf" ;;
    *) die "CASE: wd-A, wd-B, wd-M, wd-F, wd-C, wd-W or wd-V, not '$CASE'" ;;
esac
read -ra SHAPES <<<"${CMP_WD_SHAPES:-$WANTED}"
[[ ${#SHAPES[@]} -ge 1 ]] || die "CMP_WD_SHAPES: no shape"
declare -A SIZES=()
for s in "${SHAPES[@]}"; do SIZES[$s]=$(bash "$GUEST" sizes "$s") || die "no shape '$s'"; done
[[ $GROW =~ ^[0-9]+$ ]] || die "CMP_WD_GROW=$GROW: whole MiB"
((EUID == 0)) || die "run as root (sudo -E, under cmp-launch.sh)"
PORT=${HT_PORT:-${SSH_PORT:-}}
[[ $PORT =~ ^[1-9][0-9]{3,4}$ ]] || die "no port: HT_PORT or SSH_PORT (cmp-launch.sh exports both)"
export SSH_PORT=$PORT
[[ $WORK == /* && $ROOT == /* ]] || die "WORK and ROOT: absolute paths"
WORK=$(realpath -m -- "$WORK") ROOT=$(realpath -m -- "$ROOT")
[[ $(tr -cd / <<<"$WORK" | wc -c) -ge 3 ]] || die "WORK $WORK: a directory of its own, at least three levels down"
read -ra SIDES <<<"${CMP_SIDES:-$SIDES_WANTED}"
[[ ${#SIDES[@]} -ge 1 ]] || die "CMP_SIDES: one side or more"
for s in "${SIDES[@]}"; do [[ $s =~ ^[a-z][a-z0-9]*$ ]] || die "CMP_SIDES: '$s' isn't a plain name"; done
declare -A HOLT=()
for s in "${SIDES[@]}"; do
    HOLT[$s]=$ROOT/$s/linux/bko-holt
    [[ -f ${HOLT[$s]} ]] || die "no ${HOLT[$s]}"
done
RESCUER=${CMP_RESCUER:-/bkoscratch/holttest1d/rescuer/rescuer.qcow2}
RKEY=${CMP_RESCUER_KEY:-$W/vms/debian13/id_ed25519}
BIN=${CMP_BIN:-/bkoscratch/holttest1d/bin}
[[ -f $RESCUER && -f $RKEY ]] || die "no rescuer $RESCUER or its key $RKEY"
for c in qemu-img python3 timeout ssh setsid truncate; do command -v "$c" >/dev/null || die "no $c on this host"; done
[[ -x $T/vm-run && -f $T/compare/fsmeta.py && -f $HERE/judge.py && -f $HERE/cmp-rig.py && -f $PY ]] || die "no vm-run, compare/fsmeta.py, judge.py, cmp-rig.py or cmp-wd.py in $T"
SRC_GIB=4
[[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || die "port $PORT is in use"

# The shipped rustic-bko, checked against its set's SHA256SUMS (cmp-loop.sh's), or CMP_RUSTIC's, unchecked.
sums_want() {  # SUMS NAME: the hash SUMS gives NAME ("HASH  NAME", "HASH *NAME", "./NAME")
    awk -v f="$2" '{ n = $2; sub(/^\*/, "", n); sub(/^\.\//, "", n) } n == f { print $1; exit }' "$1" 2>/dev/null
}
if [[ -n ${CMP_RUSTIC:-} ]]; then
    RUSTIC=$CMP_RUSTIC RUSTIC_ID="CMP_RUSTIC, unchecked"
    [[ -f $RUSTIC ]] || die "CMP_RUSTIC=$RUSTIC: no such file"
else
    RUSTIC=$W/bko-bin/linux/rustic-bko
    want=$(sums_want "$W/bko-bin/SHA256SUMS" linux/rustic-bko)
    [[ -n $want && -f $RUSTIC ]] || die "no $RUSTIC, or no line for it in $W/bko-bin/SHA256SUMS"
    [[ $(sha256sum "$RUSTIC" | cut -d' ' -f1) == "$want" ]] || die "$RUSTIC doesn't match $W/bko-bin/SHA256SUMS"
    RUSTIC_ID="bko-bin, $(head -n 1 "$W/bko-bin/BUILD-INFO" 2>/dev/null)"
fi
holt_check() {  # SIDE -> "checked" / "unchecked", or exit 2 on a mismatch
    local s=$1 f=${HOLT[$1]} want="" got
    got=$(sha256sum "$f" | cut -d' ' -f1)
    if [[ -f ${f%/*}/SHA256SUMS ]]; then want=$(sums_want "${f%/*}/SHA256SUMS" bko-holt)
    elif [[ -f $ROOT/$s/SHA256SUMS ]]; then want=$(sums_want "$ROOT/$s/SHA256SUMS" linux/bko-holt); fi
    [[ -z $want ]] && { echo "unchecked"; return 0; }
    [[ $want == "$got" ]] || die "$f is ${got:0:12}; its SHA256SUMS says ${want:0:12}"
    echo "checked"
}
declare -A CHECKED=()
for s in "${SIDES[@]}"; do CHECKED[$s]=$(holt_check "$s") || exit 2; done

OUT=${CMP_OUT:-$ROOT/$CASE}
OUT=$(realpath -m -- "$OUT")
# WORK: new, or empty, or an earlier run's of this script whose PID is gone (cmp-loop.sh's rule).
if [[ -e $WORK ]]; then
    if [[ -f $WORK/.cmp-rig ]]; then
        read -r opid _ <"$WORK/.cmp-rig"
        [[ $opid =~ ^[0-9]+$ ]] && kill -0 "$opid" 2>/dev/null && die "WORK $WORK is in use (pid $opid)"
        qpid=""; read -r qpid 2>/dev/null <"$WORK/qemu.pid"
        [[ $qpid =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$qpid/cmdline" | grep -qF "$WORK/" &&
            die "an earlier run's QEMU (pid $qpid) still has WORK $WORK's disks: stop it first"
        rm -rf --one-file-system "$WORK" || die "can't clear $WORK"
    elif [[ -n $(ls -A "$WORK" 2>/dev/null) ]]; then
        die "WORK $WORK isn't empty, and isn't this script's"
    fi
fi
if [[ -e $OUT ]]; then i=1; while [[ -e $OUT.$i ]]; do i=$((i + 1)); done; mv "$OUT" "$OUT.$i" || die "can't move the earlier $OUT"; fi
mkdir -p "$OUT/logs" "$OUT/src" || die "can't make $OUT"
mkdir -p "$WORK/tmp" "$WORK/share" || die "can't make $WORK"
echo "$$ cmp-wd $CASE" > "$WORK/.cmp-rig"
export TMPDIR=$WORK/tmp

say() { echo "$*" | tee -a "$OUT/report.txt"; }
harness() { echo "$*" >> "$OUT/harness.txt"; say "harness: $*"; }

# The disks: vdb the root's, vdc on the shapes', the last the repository's.
letters=(c d e f g h i j k l m n o p q r s t u v)
DISKS=() SIZE=() BYDISK=() k=0      # DISKS[i], SIZE[i]; BYDISK[i] its shape
for s in "${SHAPES[@]}"; do
    row=$s
    for b in ${SIZES[$s]}; do
        ((k < ${#letters[@]} - 1)) || die "too many disks"
        DISKS+=("vd${letters[k]}") SIZE+=("$b") BYDISK+=("$s"); row+=" vd${letters[k]}"; k=$((k + 1))
    done
    echo "$row" >> "$OUT/shapes"
done
REPODEV=vd${letters[k]}
of() { awk -v s="$1" '$1 == s { $1 = ""; print }' "$OUT/shapes"; }         # SHAPE -> its disks
devs() { local x; for x in $(of "$1"); do printf '/dev/%s ' "$x"; done; }   # SHAPE -> /dev/...
PROBES=""; for i in "${!DISKS[@]}"; do PROBES+=" ${BYDISK[i]}:/dev/${DISKS[i]}"; done
has() { [[ " ${SHAPES[*]} " == *" $1 "* ]]; }
WAITING=""; for s in auto autopath mdauto; do ! has "$s" || WAITING+=" $s"; done   # at an automount

RUNS=("${SIDES[@]}"); ((GROW)) && RUNS+=("${SIDES[0]}-grow")
echo "$CASE" > "$OUT/case"
printf '%s\n' "${RUNS[@]}" > "$OUT/sides"
say "cmp-wd $CASE on $(hostname -s), port $PORT, work $WORK, sides ${RUNS[*]}, shapes ${SHAPES[*]} (${DISKS[0]} to ${DISKS[-1]})"
for s in "${SIDES[@]}"; do
    echo "$s $(sha256sum "${HOLT[$s]}" | cut -d' ' -f1) ${HOLT[$s]} (${CHECKED[$s]})" | tee -a "$OUT/binaries.txt" | sed 's/^/binary: /' | tee -a "$OUT/report.txt"
done
echo "rustic-bko $(sha256sum "$RUSTIC" | cut -d' ' -f1) $RUSTIC ($RUSTIC_ID)" | tee -a "$OUT/binaries.txt" | sed 's/^/binary: /' | tee -a "$OUT/report.txt"
echo "rescuer $RESCUER $(stat -L -c '%s %Y %i' "$RESCUER")" >> "$OUT/binaries.txt"
echo "tree $(head -n 1 "$T/.backotter-commit" 2>/dev/null || head -n 1 "$T/../COMMIT" 2>/dev/null)" >> "$OUT/binaries.txt"

# --- the rescuer (cmp-loop.sh's; its comments say why each is as it is) ---------------
SSH_PID=""
sshk() {
    local rc=0
    timeout "${TMO:-600}" ssh -q -i "$RKEY" -p "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ConnectTimeout=30 -o ServerAliveInterval=15 root@127.0.0.1 "$@" <&0 &
    SSH_PID=$!
    wait "$SSH_PID" || rc=$?
    SSH_PID=""; return $rc
}
qemu_pid() {  # this run's QEMU, by its pid file, while that PID's command line names WORK
    local p=""
    read -r p 2>/dev/null <"$WORK/qemu.pid"
    [[ $p =~ ^[0-9]+$ ]] && tr '\0' ' ' 2>/dev/null <"/proc/$p/cmdline" | grep -qF "$WORK/" && echo "$p"
    return 0
}
r_up() {  # NAME DISK...: a fresh overlay of the rescuer, the DISKs vdb, vdc, ..., the share on 9p
    local name=$1 ov=$WORK/rescuer-$1.qcow2 log=$OUT/logs/$1-serial.log d disks=(); shift
    for d; do disks+=(--disk "$d"); done
    [[ -z $(qemu_pid) ]] || { harness "$name: a QEMU of this run is still up"; return 1; }
    [[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || { harness "$name: port $PORT is taken"; return 1; }
    rm -f "$ov" "$WORK/qemu.pid"
    qemu-img create -q -f qcow2 -b "$RESCUER" -F qcow2 "$ov" || { harness "$name: no overlay of the rescuer"; return 1; }
    chmod -R a+rX "$WORK/share"
    setsid -f "$T/vm-run" --serial-log "$log" --memory 3072 --cpus 2 --discard "${disks[@]}" "$ov" -- \
        -virtfs "local,path=$WORK/share,mount_tag=bkoshare,security_model=none,readonly=on" \
        -pidfile "$WORK/qemu.pid" </dev/null >"$log.vm-run" 2>&1
    for _ in $(seq 72); do TMO=8 sshk true 2>/dev/null && break; sleep 5; done
    TMO=8 sshk true 2>/dev/null || { harness "$name: the rescuer's SSH didn't answer (logs/$name-serial.log)"; r_down; return 1; }
    # /mnt a private mount of its own in the boots that mount the source (cmp-loop.sh's B6-X.1).
    local private=""
    if [[ $name == build || $name == source ]]; then private='mount --bind /mnt /mnt && mount --make-private /mnt && '; fi
    # (The passwords as private files in a private directory: --json takes no other.)
    sshk "${private}mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share &&
        umask 077 && mkdir /run/wd && cp /mnt/share/wd-pass /run/wd/pass && cp /mnt/share/repo-password /run/wd/repo-pass" ||
        { harness "$name: the share didn't mount"; r_down; return 1; }
    say "boot $name: up ($(basename "$ov"); ${*##*/})"
}
r_down() {
    local p; p=$(qemu_pid); [[ -n $p ]] || return 0
    TMO=20 sshk 'sync; poweroff' >/dev/null 2>&1
    for _ in $(seq 36); do [[ -n $(qemu_pid) ]] || return 0; sleep 5; done
    kill "$p" 2>/dev/null; sleep 5
    [[ -z $(qemu_pid) ]] || kill -9 "$p" 2>/dev/null
    sleep 1
}
# lrun FILE CMD: CMD in the rescuer, its stdout FILE, stderr FILE.err, exit FILE.rc (FILE
# without its extension); 1 when ssh itself failed (255: no answer), which is the rig's.
lrun() {
    local f=$1 base rc; shift
    base=${f%.*}
    sshk "$*" > "$f" 2> "$base.err"; rc=$?
    echo "$rc" > "$base.rc"
    ((rc != 255)) || { harness "${f#"$OUT"/}: ssh got no answer"; return 1; }
    return 0
}
# g LOG VERB ARG...: cmp-wd-guest.sh's in the rescuer, its output added to OUT/LOG.  (M, WD_PER_SHAPE: its settings.)
g() {
    local log=$OUT/$1; shift
    TMO=1800 sshk "M=$M WD_PER_SHAPE=$PER bash /mnt/share/cmp-wd-guest.sh $*" >> "$log" 2>&1
}
why() { grep -h '^BAD' "$OUT/$1" 2>/dev/null | tail -n 1 | grep . || tail -n 1 "$OUT/$1"; }
SIG=""
finish() {
    local rc=$?
    trap '' TERM INT HUP
    [[ -z $SSH_PID ]] || { kill "$SSH_PID" 2>/dev/null; wait "$SSH_PID" 2>/dev/null; }
    [[ -z $SIG ]] || harness "stopped by a signal ($SIG)"
    [[ ${CMP_KEEP:-} != 1 ]] || say "note: WORK kept (CMP_KEEP=1): $WORK"
    r_down
    if [[ -s $OUT/case ]]; then
        python3 -I "$PY" judge "$OUT" > "$OUT/verdict.txt" 2>&1; rc=$?
        tee -a "$OUT/report.txt" < "$OUT/verdict.txt"
        # (No verdict line: the judge itself failed.)
        grep -q '^RESULT: ' "$OUT/verdict.txt" || { echo "RESULT: HARNESS: cmp-wd.py judge: $(tail -n 1 "$OUT/verdict.txt")" | tee -a "$OUT/report.txt"; rc=1; }
    fi
    # (After the RESULT line nothing more goes into report.txt: the janitor reads its last line.)
    if [[ ${CMP_KEEP:-} != 1 && $(cut -d' ' -f1 "$WORK/.cmp-rig" 2>/dev/null) == "$$" ]]; then
        rm -rf --one-file-system "$WORK"
    fi
    exit "$rc"
}
trap finish EXIT
trap 'SIG=TERM; exit 143' TERM; trap 'SIG=INT; exit 130' INT; trap 'SIG=HUP; exit 129' HUP

# --- the share -----------------------------------------------------------------------
S=$WORK/share
for s in "${SIDES[@]}"; do install -m 755 "${HOLT[$s]}" "$S/bko-holt-$s" || exit 1; done
install -m 755 "$RUSTIC" "$S/rustic-bko" && install -m 644 "$T/compare/fsmeta.py" "$S/fsmeta.py" &&
    install -m 755 "$GUEST" "$S/cmp-wd-guest.sh" && install -m 644 "$PY" "$S/cmp-wd.py" || exit 1
head -c 24 /dev/urandom | base64 > "$S/repo-password"
head -c 18 /dev/urandom | base64 | tr -d '\n' > "$S/wd-pass"   # the LUKS2 shape's passphrase
F2FS=""
if has f2fs; then
    F2FS=$(ls "$BIN"/f2fs-tools_*.deb 2>/dev/null | head -n 1)
    [[ -n $F2FS ]] || { harness "no f2fs-tools_*.deb in $BIN"; exit 1; }
    install -m 644 "$F2FS" "$S/f2fs-tools.deb" || exit 1
fi
f2fs_in() { [[ -z $F2FS ]] || sshk 'command -v mkfs.f2fs >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get install -y -q /mnt/share/f2fs-tools.deb' >> "$OUT/logs/f2fs-tools.log" 2>&1; }
EPOCH=$(date +%s)   # the dumps' SOURCE_DATE_EPOCH: one for every dump
M=/mnt/src PER=""; [[ $CASE != wd-V ]] || PER=1
# The binds a chrooted dump needs (cmp-loop.sh's), and their undoing.
BINDS='for x in dev proc sys run; do mount --rbind /$x $M/$x && mount --make-rslave $M/$x || exit 1; done; mount --bind /mnt/share $M/mnt || exit 1'
UNBINDS='umount $M/mnt 2>/dev/null; for x in run sys proc dev; do umount -R $M/$x 2>/dev/null; done; true'
# dump FILE SIDE DISK...: FILE the dump of the system at $M, of vdb and the DISKs alone, by SIDE's bko-holt.
dump() {
    local f=$1 s=$2 d only="--only-disk vdb"; shift 2
    for d; do only+=" --only-disk $d"; done
    lrun "$f" "chroot $M env SOURCE_DATE_EPOCH=$EPOCH /mnt/bko-holt-$s dump $only"
}

# --- boot 1: the source built ---------------------------------------------------------
SRC=("$WORK/src-vdb.raw") REPO=$WORK/repo.raw
truncate -s "${SRC_GIB}G" "${SRC[0]}" && truncate -s 4G "$REPO" || { harness "can't make the disks in $WORK"; exit 1; }
for i in "${!DISKS[@]}"; do
    SRC+=("$WORK/src-${DISKS[i]}.raw"); truncate -s "${SIZE[i]}" "$WORK/src-${DISKS[i]}.raw" || { harness "can't make the disks in $WORK"; exit 1; }
done
r_up build "${SRC[@]}" "$REPO" || exit 1
sshk 'for c in sgdisk sfdisk mke2fs mkfs.xfs mkfs.btrfs mkfs.fat fsck.fat mkswap mdadm cryptsetup lvm xfs_db grub-install tar python3 blkid blockdev sha256sum chroot udevadm systemd-escape findmnt; do command -v $c >/dev/null || echo "missing $c"; done' > "$OUT/logs/tools.txt" 2>&1
[[ ! -s $OUT/logs/tools.txt ]] || { harness "the rescuer lacks $(awk '{ print $2 }' "$OUT/logs/tools.txt" | paste -sd ' ')"; exit 1; }
f2fs_in || { harness "f2fs-tools: not installed in the overlay (logs/f2fs-tools.log)"; exit 1; }
g logs/build.log root /dev/vdb || { harness "the source's root didn't build: $(why logs/build.log)"; exit 1; }
RUUID=$(awk '$1 == "root-uuid" { print $2 }' "$OUT/logs/build.log")
for s in "${SHAPES[@]}"; do
    g logs/build.log make "$s" $(devs "$s") || { harness "shape $s wasn't made: $(why logs/build.log)"; exit 1; }
done
g logs/build.log root-done /dev/vdb || { harness "the source's root: $(why logs/build.log)"; exit 1; }
sshk "mkfs.ext4 -q -F -L cmprepo /dev/$REPODEV && sync" >> "$OUT/logs/build.log" 2>&1 || { harness "the repository's disk"; exit 1; }
say "source built: root UUID $RUUID, $(grep -E '^/dev/vdb2' "$OUT/logs/build.log" | awk '{ print $3 " used of " $2 }')"
r_down

# --- boot 2: the source, dumped and backed up -------------------------------------------
r_up source "${SRC[@]}" "$REPO" || exit 1
sshk "mkdir -p $M && mount -o ro,noatime /dev/vdb2 $M" > "$OUT/logs/source-mount.log" 2>&1 || { harness "mount the source's root (logs/source-mount.log)"; exit 1; }
for s in "${SHAPES[@]}"; do
    g src/check.txt check "$s" $(devs "$s") || { harness "shape $s isn't what it stands for after a boot: $(why src/check.txt)"; exit 1; }
done
lrun "$OUT/src/probe.json" "python3 /mnt/share/cmp-wd.py probe$PROBES" || exit 1
[[ $(cat "$OUT/src/probe.rc") == 0 ]] || { harness "cmp-wd.py probe of the source (src/probe.err)"; exit 1; }
if [[ $CASE == wd-V ]]; then
    for s in "${SHAPES[@]}"; do
        g src/use.txt use "$s" $(devs "$s") || { harness "shape $s: not in use: $(why src/use.txt)"; exit 1; }
        sshk "M=$M; $BINDS" > "$OUT/logs/source-binds.log" 2>&1 || { harness "bind the source's root for its dumps (logs/source-binds.log)"; exit 1; }
        for x in "${SIDES[@]}"; do
            [[ $s != copy ]] || g src/use.txt rearm "$s" || { harness "shape $s: $(why src/use.txt)"; exit 1; }
            dump "$OUT/src/$s-$x.json" "$x" $(of "$s") || exit 1
        done
        say "$s: dumps: $(for x in "${SIDES[@]}"; do printf '%s exit %s; ' "$x" "$(cat "$OUT/src/$s-$x.rc")"; done)"
        sshk "M=$M; $UNBINDS"; g src/use.txt unuse "$s" $(devs "$s")
    done
else
    for s in "${SHAPES[@]}"; do
        g src/use.txt use "$s" $(devs "$s") || { harness "shape $s: not in use: $(why src/use.txt)"; exit 1; }
    done
    sshk "M=$M; $BINDS" > "$OUT/logs/source-binds.log" 2>&1 || { harness "bind the source's root for its dumps (logs/source-binds.log)"; exit 1; }
    for x in "${SIDES[@]}"; do
        for s in $WAITING; do g src/use.txt rearm "$s" || { harness "shape $s: $(why src/use.txt)"; exit 1; }; done
        dump "$OUT/src/dump-$x.json" "$x" "${DISKS[@]}" || exit 1
        say "dump of the source by $x: exit $(cat "$OUT/src/dump-$x.rc")"
    done
    sshk "M=$M; $UNBINDS"
    TMO=3600 sshk "mkdir -p /mnt/repo && mount /dev/$REPODEV /mnt/repo && ls $M/srv/wd-* >/dev/null 2>&1; set -e
        R='/mnt/share/rustic-bko -r /mnt/repo/repo --password-file /run/wd/repo-pass --no-progress --no-cache'
        \$R init; \$R backup --set-atime yes $M; python3 /mnt/share/fsmeta.py record $M /mnt/repo/src-meta.json.gz; du -sh /mnt/repo/repo; echo BACKUP-OK" > "$OUT/src/backup.log" 2>&1
    grep -qx BACKUP-OK "$OUT/src/backup.log" || { harness "the backup failed: $(tail -n 1 "$OUT/src/backup.log")"; exit 1; }
    sshk 'cat /mnt/repo/src-meta.json.gz' > "$OUT/src/meta.json.gz" || { harness "fetch the source's fsmeta record"; exit 1; }
    say "backup: $(tail -n 2 "$OUT/src/backup.log" | head -n 1 | cut -f1) repository"
    sshk 'umount /mnt/repo; sync' >/dev/null 2>&1
fi
r_down
[[ ${CMP_KEEP:-} == 1 ]] || rm -f "${SRC[@]}"

# --- each side: rebuild (boot 3), verify (boot 4) ------------------------------------
REPOA="--repo /mnt/repo/repo --password-file /run/wd/repo-pass --archiver /mnt/share/rustic-bko --snapshot latest:/mnt/src"
H=/mnt/share/bko-holt
KEYS=""; ! has luks || KEYS="--key-file wdcrypt=/run/wd/pass"
maps() { local d; for d in vdb "$@"; do printf -- '--map %s=%s --erase %s ' "$d" "$d" "$d"; done; }
targets() {  # MIB: blank ones, of the source's sizes, the FATs' that MIB is for that much bigger; -> TGT
    local i b plus=$1
    TGT=("$WORK/tgt-vdb.raw"); rm -f "$WORK"/tgt-*.raw
    truncate -s "${SRC_GIB}G" "${TGT[0]}" || return 1
    for i in "${!DISKS[@]}"; do
        b=${SIZE[i]}
        case ${BYDISK[i]} in
            fatodd) ;;
            fatgrow) b=$((512 * 1048576)) ;;   # an even number of sectors, and more
            *) b=$((b + plus * 1048576)) ;;
        esac
        TGT+=("$WORK/tgt-${DISKS[i]}.raw"); truncate -s "$b" "$WORK/tgt-${DISKS[i]}.raw" || return 1
    done
}
side() {  # SIDE NAME MIB
    local b=$1 n=$2 plus=$3 d=$OUT/$2 st rc s a load dev=""
    mkdir -p "$d"; for i in "${DISKS[@]}"; do dev+=" /dev/$i"; done
    [[ -s $OUT/src/dump-$b.json || $CASE == wd-V ]] || { say "$n: no dump to load"; return 1; }
    targets "$plus" || { harness "$n: can't make the targets"; return 1; }
    install -m 755 "${HOLT[$b]}" "$S/bko-holt" || return 1
    if [[ $CASE == wd-V ]]; then r_up "rebuild-$n" "${TGT[@]}" || return 1
    else
        cp "$OUT/src/dump-$b.json" "$S/layout.json"
        r_up "rebuild-$n" "${TGT[@]}" "$REPO" || return 1
        sshk "mkdir -p /mnt/repo && mount /dev/$REPODEV /mnt/repo" || { harness "$n: mount the repository's disk"; r_down; return 1; }
    fi
    f2fs_in || { harness "$n: f2fs-tools"; r_down; return 1; }
    g "$n/used.txt" used $dev || { harness "$n: the targets' earlier life: $(why "$n/used.txt")"; r_down; return 1; }
    if [[ $CASE == wd-V ]]; then
        for s in "${SHAPES[@]}"; do
            sshk 'cat > /run/layout.json' < "$OUT/src/$s-$b.json"
            a="load /run/layout.json $(maps $(of "$s"))"
            lrun "$d/$s-plan.json" "$H $a --json" || { r_down; return 1; }
            rc=$(cat "$d/$s-plan.rc")
            if [[ $rc != 0 ]]; then
                g "$n/$s-edges-0.txt" edges /dev/vdb $(devs "$s"); lrun "$d/$s-try.out" "$H $a --only partition --commit" || { r_down; return 1; }
                g "$n/$s-edges-1.txt" edges /dev/vdb $(devs "$s")
            fi
            say "$n: $s: plan exit $rc$([[ $rc == 0 ]] || echo ", --only partition --commit exit $(cat "$d/$s-try.rc")")"
        done
        r_down; return 0
    fi
    load="$H load /mnt/share/layout.json $(maps "${DISKS[@]}") $REPOA $KEYS"
    lrun "$d/plan.json" "$load --json" && lrun "$d/plan-text.txt" "$load" || { r_down; return 1; }
    rc=$(cat "$d/plan.rc")
    say "$n: plan: exit $rc"
    if [[ $rc != 0 ]]; then
        g "$n/edges-0.txt" edges /dev/vdb $dev
        lrun "$d/try.out" "$load --only partition --commit" || { r_down; return 1; }
        g "$n/edges-1.txt" edges /dev/vdb $dev
        say "$n: refused: --only partition --commit exit $(cat "$d/try.rc")"
        r_down; return 0
    fi
    for st in partition assemble format mount restore boot close; do
        TMO=3600 lrun "$d/load-$st.out" "$load --only $st --commit" || { r_down; return 1; }
        rc=$(cat "$d/load-$st.rc")
        [[ $rc == 0 ]] || { say "$n: load --only $st --commit: exit $rc"; break; }
    done
    sshk 'cat /run/bko-holt/log/load.log' > "$d/load.log" 2>/dev/null
    [[ $rc == 0 ]] && say "$n: every stage exit 0"
    sshk 'umount /mnt/repo; sync' >/dev/null 2>&1
    r_down
    [[ $rc == 0 ]] || return 0
    # boot 4: the restored disks alone
    r_up "verify-$n" "${TGT[@]}" || return 1
    M=/mnt/dst
    sshk "udevadm settle; mkdir -p $M && mount -o ro,noatime UUID=$RUUID $M" > "$d/verify.log" 2>&1 || { M=/mnt/src; harness "$n: the restored root doesn't mount (verify.log)"; r_down; return 1; }
    lrun "$d/probe.json" "python3 /mnt/share/cmp-wd.py probe$PROBES"
    for s in "${SHAPES[@]}"; do
        if g "$n/use.log" use "$s" $(devs "$s"); then echo "USE $s ok"; else echo "USE $s FAIL $(why "$n/use.log")"; fi >> "$d/use.txt"
    done
    cat "$d/use.log" >> "$d/use.txt"
    sshk "M=$M; $BINDS" >> "$d/verify.log" 2>&1 || { M=/mnt/src; harness "$n: bind the restored root for its dump"; r_down; return 1; }
    dump "$d/dst.json" "$b" "${DISKS[@]}"
    sshk "M=$M; $UNBINDS"
    sshk "ls $M/srv/wd-* >/dev/null 2>&1; python3 /mnt/share/fsmeta.py record $M /tmp/dst-meta.json.gz" >> "$d/verify.log" 2>&1 && sshk 'cat /tmp/dst-meta.json.gz' > "$d/meta.json.gz" || harness "$n: the restored tree's fsmeta record"
    M=/mnt/src
    r_down
    a=""; ((plus)) && a="--grow $((plus * 1048576))"
    python3 "$HERE/judge.py" $a "$OUT/src/dump-$b.json" "$d/dst.json" > "$d/judge.txt" 2>&1; echo $? > "$d/judge.rc"
    python3 "$T/compare/fsmeta.py" compare "$OUT/src/meta.json.gz" "$d/meta.json.gz" > "$d/fsmeta.txt" 2>&1; echo $? > "$d/fsmeta.rc"
    python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$OUT/src/meta.json.gz" "$d/meta.json.gz" > "$d/fsjudge.txt" 2>&1; echo $? > "$d/fsjudge.rc"
    say "$n: verify: dump exit $(cat "$d/dst.rc"), judge.py exit $(cat "$d/judge.rc"), judge.py fs exit $(cat "$d/fsjudge.rc")"
}
for s in "${SIDES[@]}"; do
    side "$s" "$s" 0
    r_down
    [[ ${CMP_KEEP:-} == 1 ]] || rm -f "$WORK"/tgt-*.raw
done
if ((GROW)); then
    { echo "$((GROW * 1048576))"; for i in "${!DISKS[@]}"; do [[ ${BYDISK[i]} == fatodd ]] || echo "${DISKS[i]}"; done; } > "$OUT/grow"
    side "${SIDES[0]}" "${SIDES[0]}-grow" "$GROW"
    r_down
fi
exit 0   # (finish judges and sets the exit status)
