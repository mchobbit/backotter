#!/usr/bin/env bash
# Case 01-L of the fsmeta/judge comparisons (the user's of 2026-12-23; fix
# 01, raw LVM volumes, load's side): a source built from scratch on sparse
# raw files, backed up and rebuilt through HoltTest's BIOS rescuer, by each
# side's bko-holt from the one backup.  Run as root on a test host, under
# cmp-launch.sh (a port of its own) and so cmp-run.sh --reserve 6 4:
#
#   cmp-loop.sh CASE WORK ROOT
#
#   CASE  rawvol-A  every raw volume's image in the backup: each side must
#                   restore it exactly (judge.py and judge.py fs 0, every LV
#                   the source's SHA-256, the sides' plans the same)
#         rawvol-B  an active thin snapshot (rawvg/snap, which the dump reads
#                   as raw) whose image the backup leaves out, as a stick
#                   backup made with --leave-out stores it: BASE refuses
#                   whatever it is given; FIX refuses without
#                   --accept-empty rawvg/snap and with --accept-empty
#                   rawvg/thin (whose image is there), and with
#                   --accept-empty rawvg/snap restores the rest exactly and
#                   leaves snap an empty thin volume
#   WORK  a directory in the RAM disk for the disks and the boots
#         (/mnt/bko-ram/holttest1d/cmpt20-01-A): made, and deleted at the end
#   ROOT  the comparison's directory (/bkoscratch/holttest1d/cmp-top20): the
#         sides' binaries are ROOT/SIDE/linux/bko-holt (each checked against
#         a SHA256SUMS beside it or in ROOT/SIDE, when there is one), and the
#         records go to ROOT/01-CASE (CMP_OUT another; an earlier one is
#         renamed OUT.1, OUT.2, ...)
#
# The sides are CMP_SIDES (default "fix base"); the first one's dump is the
# layout every side loads, and the backup is staged from it.
#
# Boots, each on a throwaway qcow2 overlay of the rescuer
# (/bkoscratch/holttest1d/rescuer/rescuer.qcow2, CMP_RESCUER; its key the
# debian13 guest's, as ht1-offline.sh's) in WORK, never vm-run --snapshot
# (QEMU's -snapshot is global: the source's, the repository's and the
# targets' writes would go at each boot's end).  The disks are sparse raw
# files in WORK, attached only to the rescuer (the host's LVM never sees
# rawvg), with --discard so that what the guest trims or zeroes stays a hole:
#   1  source: src0.raw (CMP_SRC_GIB, default 4: GPT, a 1 MiB BIOS boot
#      partition, an ext4 root holding a copy of the rescuer's own tree less
#      its documentation, caches and logs, GRUB, fstab by UUID) as vdb;
#      src1.raw (512 MiB: volume group rawvg, stick-backup-qemu.py's Q43/Q44
#      recipes, RAW_LVS's rand and table, RAW_SNAP's pool, thin and, for B,
#      snap) as vdc; repo.raw (4 GiB ext4) as vdd.  Each side's bko-holt
#      dumps it chrooted into the source's root (mounted read-only, noatime;
#      /dev, /proc, /sys and /run bound in, the share at /mnt, as
#      ht1-offline.sh's QUBES_DUMP: /mnt/share isn't in the chroot), with
#      rawvg active (B: snap too, lvchange -ay -K) and --only-disk vdb
#      --only-disk vdc.  The first side's dump lists the raw volumes; each is
#      copied sparse onto the repository's disk as VG/LV.img with its
#      .sha256 (B: not snap), bound read-only at the source's
#      .bko-holt/raw (its mode, owner, xattrs and times the mount point's,
#      as ht1.sh's rawvol_stage), and rustic-bko (the shipped set's,
#      CMP_RUSTIC another) backs up the root in one snapshot; then fsmeta.py
#      records the root without them, and each LV's size, SHA-256 and
#      whether it is all zeros go to src/lv.txt.  The source's disks are
#      deleted after (CMP_KEEP=1: kept).
#   2  rebuild, a side at a time: blank tgt0.raw and tgt1.raw of the
#      source's sizes and the repository.  plan; for B the three tries
#      (plan --json for the problems, then --only partition --commit; the
#      targets' first and last MiB before and after each); then each stage
#      of partition assemble format mount restore boot close with --commit
#      (for B, from the try that went on), the repository named in every
#      call.  The side's binary is the share's bko-holt in this boot, so
#      both sides' plans name the same program.
#   3  verify, when the side restored: the targets alone; fsmeta.py's
#      record of the restored root (read-only, noatime), the LV table, and
#      the first side's dump chrooted there; then judge.py, fsmeta.py
#      compare and judge.py fs on this host.  The targets are deleted after.
# In the source boot /mnt is made a private mount of its own before the share
# goes on it (r_up), so that the build's mounts below it don't reach the mount
# namespaces the rescuer's services already have (B6-X.1: "Can't mount, would
# change RO state"); the rebuild and verify boots keep the rescuer's own
# propagation, so that load's mounts, and close's cleanup of their copies in
# those namespaces, are as on a real rescuer.
# QEMU writes its PID to WORK/qemu.pid, and only that PID is ever signalled,
# when its command line names WORK.  Every ssh is under timeout.  The verdict
# is cmp-rig.py loop's (its header: what each side must show), appended to
# OUT/report.txt, whose last line is RESULT: PASS, FAIL (N FAIL) or HARNESS:
# WHY; it can be had again from OUT alone (cmp-rig.py loop OUT).  A rig
# failure (no SSH, a source that wouldn't build) goes to OUT/harness.txt.
# Exit: 0 PASS, 1 FAIL or HARNESS, 2 refused before any boot.  WORK is
# deleted however the run ends (CMP_KEEP=1 keeps it); OUT holds every record
# (dumps, plans, the stages' output, the serial logs, fsmeta's records:
# about 10 to 50 MB).
#
# The port: HT_PORT (cmp-launch.sh's), else SSH_PORT; refused without one (a
# bare vm-run's default, 2222, is the by-hand one).  If the rescuer has no
# thin_check (thin-provisioning-tools; make-rescuer.sh doesn't list it), B
# can't be built and is refused as HARNESS, and A leaves out RAW_SNAP's pool
# and thin, and says so; nothing is installed in the shared rescuer.
set -uo pipefail

W=${BKO_WORK:-/home/m/backotter-work}
HERE=$(dirname "$(realpath "$0")")
T=$(dirname "$HERE")   # this copy's testvm/ (vm-run, compare/fsmeta.py)
RIG=$HERE/cmp-rig.py
die() { echo "cmp-loop: $*" >&2; exit 2; }

[[ $# -eq 3 ]] || die "usage: cmp-loop.sh rawvol-A|rawvol-B WORK ROOT"
CASE=$1 WORK=$2 ROOT=$3
case $CASE in rawvol-A) B=0 ;; rawvol-B) B=1 ;; *) die "CASE: rawvol-A or rawvol-B, not '$CASE'" ;; esac
((EUID == 0)) || die "run as root (sudo -E, under cmp-launch.sh)"
PORT=${HT_PORT:-${SSH_PORT:-}}
[[ $PORT =~ ^[1-9][0-9]{3,4}$ ]] || die "no port: HT_PORT or SSH_PORT (cmp-launch.sh exports both)"
export SSH_PORT=$PORT
[[ $WORK == /* && $ROOT == /* ]] || die "WORK and ROOT: absolute paths"
WORK=$(realpath -m -- "$WORK") ROOT=$(realpath -m -- "$ROOT")
[[ $(tr -cd / <<<"$WORK" | wc -c) -ge 3 ]] || die "WORK $WORK: a directory of its own, at least three levels down"
read -ra SIDES <<<"${CMP_SIDES:-fix base}"
[[ ${#SIDES[@]} -ge 1 ]] || die "CMP_SIDES: one side or more"
for s in "${SIDES[@]}"; do [[ $s =~ ^[a-z][a-z0-9-]*$ ]] || die "CMP_SIDES: '$s' isn't a plain name"; done
DUMPER=${SIDES[0]}
declare -A HOLT=()
for s in "${SIDES[@]}"; do
    HOLT[$s]=$ROOT/$s/linux/bko-holt
    [[ -f ${HOLT[$s]} ]] || die "no ${HOLT[$s]}"
done
RESCUER=${CMP_RESCUER:-/bkoscratch/holttest1d/rescuer/rescuer.qcow2}
RKEY=${CMP_RESCUER_KEY:-$W/vms/debian13/id_ed25519}
[[ -f $RESCUER && -f $RKEY ]] || die "no rescuer $RESCUER or its key $RKEY"
for c in qemu-img python3 timeout ssh setsid truncate; do command -v "$c" >/dev/null || die "no $c on this host"; done
[[ -x $T/vm-run && -f $T/compare/fsmeta.py && -f $HERE/judge.py && -f $RIG ]] || die "no vm-run, compare/fsmeta.py, judge.py or cmp-rig.py in $T"
SRC_GIB=${CMP_SRC_GIB:-4}
[[ $SRC_GIB =~ ^[1-9][0-9]?$ ]] || die "CMP_SRC_GIB=$SRC_GIB: whole GiB, 1-99"
[[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || die "port $PORT is in use"

# The shipped rustic-bko, checked against its set's SHA256SUMS (ht1-lib.sh's
# ht_rustic_take), or CMP_RUSTIC's, unchecked.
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
# A side's bko-holt against a SHA256SUMS beside it (bko-holt) or in ROOT/SIDE (linux/bko-holt).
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

OUT=${CMP_OUT:-$ROOT/01-$CASE}
OUT=$(realpath -m -- "$OUT")
# WORK: new, or empty, or an earlier run's of this script whose PID is gone.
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
mkdir -p "$OUT/logs" "$OUT/src" || die "can't make $OUT"
mkdir -p "$WORK/tmp" "$WORK/share" || die "can't make $WORK"
echo "$$ cmp-loop $CASE" > "$WORK/.cmp-rig"
export TMPDIR=$WORK/tmp

say() { echo "$*" | tee -a "$OUT/report.txt"; }
harness() { echo "$*" >> "$OUT/harness.txt"; say "harness: $*"; }
echo "$CASE" > "$OUT/case"
printf '%s\n' "${SIDES[@]}" > "$OUT/sides"
say "cmp-loop $CASE on $(hostname -s), port $PORT, work $WORK, sides ${SIDES[*]} (the dump and the backup: $DUMPER's)"
for s in "${SIDES[@]}"; do
    echo "$s $(sha256sum "${HOLT[$s]}" | cut -d' ' -f1) ${HOLT[$s]} (${CHECKED[$s]})" | tee -a "$OUT/binaries.txt" | sed 's/^/binary: /' | tee -a "$OUT/report.txt"
done
echo "rustic-bko $(sha256sum "$RUSTIC" | cut -d' ' -f1) $RUSTIC ($RUSTIC_ID)" | tee -a "$OUT/binaries.txt" | sed 's/^/binary: /' | tee -a "$OUT/report.txt"
echo "rescuer $RESCUER $(stat -L -c '%s %Y %i' "$RESCUER")" >> "$OUT/binaries.txt"
echo "tree $(head -n 1 "$T/.backotter-commit" 2>/dev/null || head -n 1 "$T/../COMMIT" 2>/dev/null)" >> "$OUT/binaries.txt"

# --- the rescuer ---------------------------------------------------------------------
# In the background, waited for: a stop's TERM (relayed by sudo) ends the wait at
# once, where a foreground ssh (a restore's, up to an hour) would hold the trap
# until it ended (make-rescuer.sh's ssh_r).  finish stops that ssh (SSH_PID).
SSH_PID=""
sshk() {
    local rc=0
    timeout "${TMO:-600}" ssh -q -i "$RKEY" -p "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o ConnectTimeout=30 -o ServerAliveInterval=15 root@127.0.0.1 "$@" <&0 &
    SSH_PID=$!
    wait "$SSH_PID" || rc=$?
    SSH_PID=""; return $rc
}
# rscript VAR=VALUE... < SCRIPT: SCRIPT run by the rescuer's bash, the VARs set first.
rscript() {
    local pre="" kv
    for kv in "$@"; do pre+=$(printf '%s=%q' "${kv%%=*}" "${kv#*=}")$'\n'; done
    sshk 'bash -s' <<<"$pre$(cat)"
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
    # In the source boot, /mnt a private mount of its own first (as cmp-b6x.sh's rig, after
    # B6-X.1's "vdb2: Can't mount, would change RO state"): the build's mounts below it (vdb2,
    # its chroot's binds) don't propagate into the mount namespaces the rescuer's services
    # already have, where a copy with the binds below it outlived its umount and kept the
    # filesystem mounted read-write, so the same boot's read-only mount of vdb2 for the dumps
    # failed.  (A namespace made while they are mounted still copies them, private or not.)
    # The rebuild and verify boots keep the rescuer's own propagation: load's mounts under
    # /mnt/bko-target reach those namespaces as on a real rescuer, and close's cleanup of
    # them (nsenter ... umount) has there what it has on one.
    local private=""
    if [[ $name == source ]]; then private='mount --bind /mnt /mnt && mount --make-private /mnt && '; fi
    sshk "${private}mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share" ||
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
SIG=""
finish() {
    local rc=$?
    trap '' TERM INT HUP
    [[ -z $SSH_PID ]] || { kill "$SSH_PID" 2>/dev/null; wait "$SSH_PID" 2>/dev/null; }
    [[ -z $SIG ]] || harness "stopped by a signal ($SIG)"
    [[ ${CMP_KEEP:-} != 1 ]] || say "note: WORK kept (CMP_KEEP=1): $WORK"
    r_down
    if [[ -s $OUT/case ]]; then
        python3 -I "$RIG" loop "$OUT" > "$OUT/verdict.txt" 2>&1; rc=$?
        tee -a "$OUT/report.txt" < "$OUT/verdict.txt"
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
install -m 755 "$RUSTIC" "$S/rustic-bko" || exit 1
install -m 644 "$T/compare/fsmeta.py" "$S/fsmeta.py" || exit 1
head -c 24 /dev/urandom | base64 > "$S/repo-password"
EPOCH=$(date +%s)   # the dumps' SOURCE_DATE_EPOCH: one for every dump, so that two sides' dumps can be the same

# The stage root's mode, owner, xattrs and times: the mount point's (ht1.sh's RAWVOL_META_PY).
META_PY='import os, sys
src, dst = sys.argv[1], sys.argv[2]
st = os.lstat(src)
os.chown(dst, st.st_uid, st.st_gid)
os.chmod(dst, st.st_mode & 0o7777)
for n in os.listxattr(src, follow_symlinks=False):
    os.setxattr(dst, n, os.getxattr(src, n, follow_symlinks=False), follow_symlinks=False)
os.utime(dst, ns=(st.st_atime_ns, st.st_mtime_ns), follow_symlinks=False)'
# rawvg's LVs (not the pool), "VG/LV SIZE SHA256 ZERO" each, every one activated (-K).
LVTABLE='l() { "$@" --devicesfile "" >/dev/null; }
l vgchange -ay -K rawvg || { echo "vgchange -ay -K rawvg failed" >&2; exit 1; }
udevadm settle
lvs --devicesfile "" --noheadings --nosuffix --units b -o lv_name,lv_size,segtype rawvg | while read -r n sz seg; do
    [ "$seg" = thin-pool ] && continue
    d=/dev/rawvg/$n
    [ -b "$d" ] || { echo "rawvg/$n $sz - inactive"; continue; }
    h=$(sha256sum < "$d" | cut -c1-64)
    if cmp -s -n "$sz" "$d" /dev/zero; then z=yes; else z=no; fi
    echo "rawvg/$n $sz $h $z"
done'
# The binds a chrooted dump needs (QUBES_DUMP's), and their undoing.
BINDS='for x in dev proc sys run; do mount --rbind /$x $M/$x && mount --make-rslave $M/$x || exit 1; done
mount --bind /mnt/share $M/mnt || exit 1'
UNBINDS='umount $M/mnt 2>/dev/null; for x in run sys proc dev; do umount -R $M/$x 2>/dev/null; done; true'
# Each target's size and the SHA-256s of its first and last MiB, a line each.
EDGES='for d in vdb vdc; do s=$(blockdev --getsize64 /dev/$d) || exit 1
a=$(dd if=/dev/$d bs=1M count=1 2>/dev/null | sha256sum | cut -c1-64)
b=$(dd if=/dev/$d bs=1M skip=$((s / 1048576 - 1)) count=1 2>/dev/null | sha256sum | cut -c1-64)
echo "$d $s $a $b"; done'

# --- boot 1: the source --------------------------------------------------------------
SRC0=$WORK/src0.raw SRC1=$WORK/src1.raw REPO=$WORK/repo.raw
truncate -s "${SRC_GIB}G" "$SRC0" && truncate -s 512M "$SRC1" && truncate -s 4G "$REPO" || { harness "can't make the disks in $WORK"; exit 1; }
r_up source "$SRC0" "$SRC1" "$REPO" || exit 1
sshk 'for c in sgdisk mkfs.ext4 lvm grub-install tar python3 blkid blockdev sha256sum cmp chroot findfs udevadm; do command -v $c >/dev/null || echo "missing $c"; done
command -v thin_check >/dev/null && echo "thin yes" || echo "thin no"' > "$OUT/logs/source-tools.txt" 2>&1
if grep -q '^missing' "$OUT/logs/source-tools.txt"; then harness "the rescuer lacks $(grep '^missing' "$OUT/logs/source-tools.txt" | cut -d' ' -f2 | paste -sd ' ')"; exit 1; fi
THIN=1
if ! grep -qx 'thin yes' "$OUT/logs/source-tools.txt"; then
    ((B)) && { harness "the rescuer has no thin_check (thin-provisioning-tools): rawvol-B's thin snapshot can't be made (nothing is installed in the shared rescuer)"; exit 1; }
    THIN=0; say "note: the rescuer has no thin_check: rawvol-A without RAW_SNAP's pool and thin"
fi
echo "$THIN" > "$OUT/src/thin"
TMO=1800 rscript THIN="$THIN" B="$B" > "$OUT/logs/source-build.log" 2>&1 <<'EOF'
set -u
fail() { echo "BUILD-FAIL: $*"; exit 1; }
l() { "$@" --devicesfile "" >/dev/null; }
sgdisk -n 1:2048:+1M -t 1:ef02 -c 1:bios -n 2:0:0 -t 2:8300 -c 2:root /dev/vdb >/dev/null || fail "sgdisk vdb"
udevadm settle; partprobe /dev/vdb 2>/dev/null; udevadm settle
[ -b /dev/vdb2 ] || fail "no /dev/vdb2 after sgdisk"
mkfs.ext4 -q -F -L cmproot /dev/vdb2 || fail "mkfs.ext4 vdb2"
mkdir -p /mnt/src && mount /dev/vdb2 /mnt/src || fail "mount vdb2"
# The rescuer's own tree, less what no boot needs (and /mnt's mount points).
tar -C / --one-file-system --numeric-owner --xattrs --xattrs-include='*' --acls \
    --exclude='./mnt/*' --exclude='./tmp/*' --exclude='./var/tmp/*' --exclude=./swapfile --exclude=./swap.img \
    --exclude='./usr/share/doc/*' --exclude='./usr/share/man/*' --exclude='./usr/share/locale/*' --exclude='./usr/src/*' \
    --exclude='./var/cache/apt/*' --exclude='./var/lib/apt/lists/*' --exclude='./var/log/journal/*' --exclude='./root/.cache' \
    -cf - . 2>/tmp/cmp-tar-c.err | tar -C /mnt/src --numeric-owner --xattrs --xattrs-include='*' --acls -xpf - 2>/tmp/cmp-tar-x.err
rc=("${PIPESTATUS[@]}")
# (tar -c's 1 is "file changed as we read it", on a live tree.)
[ "${rc[0]}" -le 1 ] && [ "${rc[1]}" -eq 0 ] || fail "copy of the rescuer's tree: tar ${rc[*]}: $(tail -n 2 /tmp/cmp-tar-c.err /tmp/cmp-tar-x.err | tr '\n' ' ')"
# (A /boot of its own, which --one-file-system left out: the kernels are there.)
if mountpoint -q /boot; then
    tar -C /boot --one-file-system --numeric-owner --xattrs --xattrs-include='*' --acls -cf - . |
        tar -C /mnt/src/boot --numeric-owner --xattrs --xattrs-include='*' --acls -xpf - || fail "copy of the rescuer's /boot"
fi
u=$(blkid -s UUID -o value /dev/vdb2)
printf '# cmp-loop.sh: the 01-L source'"'"'s root\nUUID=%s / ext4 errors=remount-ro 0 1\n' "$u" > /mnt/src/etc/fstab
rm -f /mnt/src/etc/crypttab /mnt/src/etc/initramfs-tools/conf.d/resume
mkdir -p /mnt/src/.bko-holt/raw
M=/mnt/src
for x in dev proc sys run; do mount --rbind /$x $M/$x && mount --make-rslave $M/$x || fail "bind /$x"; done
chroot $M grub-install --target=i386-pc /dev/vdb > /tmp/cmp-grub.log 2>&1 || fail "grub-install: $(tail -n 3 /tmp/cmp-grub.log | tr '\n' ' ')"
chroot $M update-grub >> /tmp/cmp-grub.log 2>&1 || fail "update-grub: $(tail -n 3 /tmp/cmp-grub.log | tr '\n' ' ')"
for x in run sys proc dev; do umount -R $M/$x; done
echo "root-uuid $u"
df -h $M | tail -n 1
umount $M || fail "umount the source's root"
# rawvg: stick-backup-qemu.py's RAW_LVS, then RAW_SNAP's pool and thin (and for B its snapshot).
l pvcreate /dev/vdc && l vgcreate rawvg /dev/vdc || fail "vgcreate rawvg"
l lvcreate -y -L 200M -n rand rawvg && l lvcreate -y -L 64M -n table rawvg || fail "lvcreate rand, table"
dd if=/dev/urandom of=/dev/rawvg/rand bs=1M count=200 conv=fsync status=none || fail "dd rand"
sgdisk -n 1:2048:0 /dev/rawvg/table >/dev/null || fail "sgdisk table"
if [ "$THIN" = 1 ]; then
    l lvcreate -y -L 200M -T rawvg/pool && l lvcreate -y -V 100M -T rawvg/pool -n thin || fail "lvcreate pool, thin"
    dd if=/dev/urandom of=/dev/rawvg/thin bs=1M count=20 conv=fsync status=none || fail "dd thin"
    if [ "$B" = 1 ]; then l lvcreate -y -s rawvg/thin -n snap || fail "lvcreate snap"; fi
fi
sync; l vgchange -an rawvg || fail "vgchange -an rawvg"
# The chrooted dump's LVM reads the same config: it must see rawvg without --devicesfile "".
vgs rawvg >/dev/null 2>&1 || fail "the rescuer's LVM doesn't list rawvg without --devicesfile \"\" (a devices file?): the chrooted dump wouldn't see it"
mkfs.ext4 -q -F -L cmprepo /dev/vdd || fail "mkfs.ext4 vdd"
echo BUILD-OK
EOF
grep -qx BUILD-OK "$OUT/logs/source-build.log" ||
    { harness "the source didn't build: $(grep -m1 BUILD-FAIL "$OUT/logs/source-build.log" || tail -n 1 "$OUT/logs/source-build.log")"; exit 1; }
RUUID=$(awk '$1 == "root-uuid" { print $2 }' "$OUT/logs/source-build.log")
echo "$RUUID" > "$OUT/src/root-uuid"
say "source built: root UUID $RUUID, $(grep -E '^/dev/vdb2' "$OUT/logs/source-build.log" | awk '{ print $3 " used of " $2 }'); thin $THIN"

# The dumps, each side's, chrooted into the root mounted read-only.
rscript B="$B" M=/mnt/src BINDS="$BINDS" > "$OUT/logs/source-mount.log" 2>&1 <<'EOF'
l() { "$@" --devicesfile "" >/dev/null; }
mkdir -p $M && mount -o ro,noatime /dev/vdb2 $M || exit 1
l vgchange -ay rawvg || exit 1
if [ "$B" = 1 ]; then l lvchange -ay -K rawvg/snap || exit 1; fi
udevadm settle
eval "$BINDS"
EOF
(($? == 0)) || { harness "mount the source for its dumps (logs/source-mount.log)"; exit 1; }
for s in "${SIDES[@]}"; do
    lrun "$OUT/src/dump-$s.json" "chroot /mnt/src env SOURCE_DATE_EPOCH=$EPOCH /mnt/bko-holt-$s dump --only-disk vdb --only-disk vdc" || exit 1
    say "dump of the source by $s: exit $(cat "$OUT/src/dump-$s.rc")"
done
rscript M=/mnt/src UNBINDS="$UNBINDS" < <(echo 'eval "$UNBINDS"') >/dev/null 2>&1
if [[ $(cat "$OUT/src/dump-$DUMPER.rc") != 0 ]] || ! python3 -I -c 'import json, sys; json.load(open(sys.argv[1]))' "$OUT/src/dump-$DUMPER.json" 2>/dev/null; then
    harness "$DUMPER's dump of the source failed: no layout to back up or load (src/dump-$DUMPER.err)"; exit 1
fi
cp "$OUT/src/dump-$DUMPER.json" "$OUT/src/layout.json"
cp "$OUT/src/layout.json" "$S/layout.json"

# The raw volumes' images staged from the dump's list (B: not snap's), the backup, the record.
leave=(); ((B)) && leave=(--leave-out rawvg/snap)
RAWS=$(python3 -I "$RIG" raws "$OUT/src/layout.json" "${leave[@]}") || { harness "the dump's raw volumes couldn't be listed"; exit 1; }
printf '%s\n' "$RAWS" > "$OUT/src/raws.txt"
if grep -q '^?' <<<"$RAWS"; then harness "a raw volume the dump lists isn't /dev/VG/LV at /.bko-holt/raw/VG/LV.img: $(grep '^?' <<<"$RAWS" | head -n 2 | tr '\n' ' ')"; exit 1; fi
[[ -n $RAWS ]] || { harness "the dump lists no raw volumes (storage.backup_sources fstype raw)"; exit 1; }
TMO=3600 rscript RAWS="$RAWS" META_PY="$META_PY" > "$OUT/src/backup.log" 2>&1 <<'EOF'
set -u
fail() { echo "BACKUP-FAIL: $*"; exit 1; }
mkdir -p /mnt/repo && mount /dev/vdd /mnt/repo || fail "mount the repository's disk"
S=/mnt/repo/stage; rm -rf $S; mkdir -p $S
while read -r vg lv bytes path; do
    dev=/dev/$vg/$lv
    [ -b "$dev" ] || fail "$vg/$lv: no $dev"
    have=$(blockdev --getsize64 "$dev")
    [ "$have" = "$bytes" ] || fail "$vg/$lv: $have bytes, the dump's $bytes"
    img=$S/${path#/.bko-holt/raw/}
    mkdir -p "${img%/*}"
    cp --sparse=always "$dev" "$img" || fail "$vg/$lv: copy"
    sum=$(sha256sum < "$img" | cut -c1-64)
    echo "$sum  ${img##*/}" > "$img.sha256"
    echo "staged $vg/$lv $bytes $sum"
done <<< "$RAWS"
python3 -c "$META_PY" /mnt/src/.bko-holt/raw $S || fail "the stage's root given the mount point's metadata"
mount --bind $S /mnt/src/.bko-holt/raw && mount -o remount,bind,ro,noatime /mnt/src/.bko-holt/raw || fail "bind the stage at .bko-holt/raw"
R="/mnt/share/rustic-bko -r /mnt/repo/repo --password-file /mnt/share/repo-password --no-progress --no-cache"
$R init && $R backup --set-atime yes /mnt/src || fail "rustic-bko backup"
umount /mnt/src/.bko-holt/raw && rm -rf $S || fail "unstage"
python3 /mnt/share/fsmeta.py record /mnt/src /mnt/repo/src-meta.json.gz || fail "fsmeta.py record of the source"
du -sh /mnt/repo/repo
echo BACKUP-OK
EOF
grep -qx BACKUP-OK "$OUT/src/backup.log" ||
    { harness "the backup failed: $(grep -m1 BACKUP-FAIL "$OUT/src/backup.log" || tail -n 1 "$OUT/src/backup.log")"; exit 1; }
sshk 'cat /mnt/repo/src-meta.json.gz' > "$OUT/src/meta.json.gz" || { harness "fetch the source's fsmeta record"; exit 1; }
rscript < <(printf '%s\n' "$LVTABLE") > "$OUT/src/lv.txt" 2> "$OUT/src/lv.err" || { harness "the source's LV table (src/lv.err)"; exit 1; }
say "backup: $(grep -c '^staged' "$OUT/src/backup.log") raw images staged ($(awk '$1 == "staged" { print $2 }' "$OUT/src/backup.log" | paste -sd ' ')), $(tail -n 2 "$OUT/src/backup.log" | head -n 1 | cut -f1) repository; $(grep -c . "$OUT/src/lv.txt") LVs hashed"
sshk 'umount /mnt/repo; vgchange -an rawvg --devicesfile "" >/dev/null; umount /mnt/src; sync' >/dev/null 2>&1
r_down
[[ ${CMP_KEEP:-} == 1 ]] || rm -f "$SRC0" "$SRC1"

# --- each side: rebuild (boot 2), verify (boot 3) ------------------------------------
MAP="--map vdb=vdb --map vdc=vdc --erase vdb --erase vdc"
REPOA="--repo /mnt/repo/repo --password-file /mnt/share/repo-password --archiver /mnt/share/rustic-bko --snapshot latest:/mnt/src"
H=/mnt/share/bko-holt
side() {  # SIDE
    local s=$1 d=$OUT/$1 acc="" went="" k st rc
    local tries=("" "--accept-empty rawvg/thin" "--accept-empty rawvg/snap")
    mkdir -p "$d"
    rm -f "$WORK"/tgt*.raw
    truncate -s "${SRC_GIB}G" "$WORK/tgt0.raw" && truncate -s 512M "$WORK/tgt1.raw" || { harness "$s: can't make the targets"; return 1; }
    install -m 755 "${HOLT[$s]}" "$S/bko-holt" || return 1
    r_up "rebuild-$s" "$WORK/tgt0.raw" "$WORK/tgt1.raw" "$REPO" || return 1
    sshk 'mkdir -p /mnt/repo && mount /dev/vdd /mnt/repo' || { harness "$s: mount the repository's disk"; r_down; return 1; }
    ((B)) && acc="--accept-empty rawvg/snap"
    lrun "$d/plan.txt" "$H load /mnt/share/layout.json $MAP $REPOA $acc" || { r_down; return 1; }
    say "$s: plan${acc:+ ($acc)}: exit $(cat "$d/plan.rc")"
    acc=""
    if ((B)); then
        sshk "$EDGES" > "$d/edges-0.txt" 2>&1 || { harness "$s: the targets' edges before the tries"; r_down; return 1; }
        for k in 1 2 3; do
            echo "${tries[k - 1]:-none}" > "$d/try-$k.args"
            lrun "$d/try-$k-plan.json" "$H load /mnt/share/layout.json $MAP $REPOA ${tries[k - 1]} --json" || { r_down; return 1; }
            lrun "$d/try-$k.out" "$H load /mnt/share/layout.json $MAP $REPOA ${tries[k - 1]} --only partition --commit" || { r_down; return 1; }
            rc=$(cat "$d/try-$k.rc")
            say "$s: try $k (${tries[k - 1]:-no --accept-empty}): plan --json exit $(cat "$d/try-$k-plan.rc"), --only partition --commit exit $rc"
            if [[ $rc == 0 ]]; then
                went=$k acc=${tries[k - 1]}
                for x in out err rc; do cp "$d/try-$k.$x" "$d/load-partition.$x"; done
                break
            fi
            sshk "$EDGES" > "$d/edges-$k.txt" 2>&1 || harness "$s: the targets' edges after try $k"
        done
        echo "$went" > "$d/proceeded"
        [[ -n $went ]] || { sshk 'cat /run/bko-holt/log/load.log' > "$d/load.log" 2>/dev/null; r_down; return 0; }
    fi
    for st in partition assemble format mount restore boot close; do
        [[ -z $went || $st != partition ]] || continue
        TMO=3600 lrun "$d/load-$st.out" "$H load /mnt/share/layout.json $MAP $REPOA $acc --only $st --commit" || { r_down; return 1; }
        rc=$(cat "$d/load-$st.rc")
        [[ $rc == 0 ]] || { say "$s: load --only $st --commit: exit $rc"; break; }
    done
    sshk 'cat /run/bko-holt/log/load.log' > "$d/load.log" 2>/dev/null
    [[ $rc == 0 ]] && say "$s: every stage exit 0"
    sshk 'umount /mnt/repo; sync' >/dev/null 2>&1
    r_down
    [[ $rc == 0 ]] || return 0
    # boot 3: the restored disks alone
    r_up "verify-$s" "$WORK/tgt0.raw" "$WORK/tgt1.raw" || return 1
    rscript U="$RUUID" > "$d/verify.log" 2>&1 <<'EOF'
dev=$(findfs "UUID=$U") || { echo "VERIFY-FAIL: no filesystem UUID=$U on the targets"; exit 1; }
mkdir -p /mnt/dst && mount -o ro,noatime "$dev" /mnt/dst || { echo "VERIFY-FAIL: mount $dev"; exit 1; }
python3 /mnt/share/fsmeta.py record /mnt/dst /tmp/dst-meta.json.gz || { echo "VERIFY-FAIL: fsmeta.py record"; exit 1; }
echo VERIFY-OK
EOF
    grep -qx VERIFY-OK "$d/verify.log" || { harness "$s: verify: $(grep -m1 VERIFY-FAIL "$d/verify.log" || tail -n 1 "$d/verify.log")"; r_down; return 1; }
    sshk 'cat /tmp/dst-meta.json.gz' > "$d/meta.json.gz" || harness "$s: fetch the restored root's fsmeta record"
    rscript < <(printf '%s\n' "$LVTABLE") > "$d/lv.txt" 2> "$d/lv.err" || harness "$s: the restored LV table ($s/lv.err)"
    rscript M=/mnt/dst BINDS="$BINDS" < <(echo 'eval "$BINDS"') > "$d/verify-binds.log" 2>&1 || { harness "$s: bind the restored root for its dump"; r_down; return 1; }
    lrun "$d/dst.json" "chroot /mnt/dst env SOURCE_DATE_EPOCH=$EPOCH /mnt/bko-holt-$DUMPER dump --only-disk vdb --only-disk vdc" || { r_down; return 1; }
    rscript M=/mnt/dst UNBINDS="$UNBINDS" < <(echo 'eval "$UNBINDS"; umount /mnt/dst') >/dev/null 2>&1
    r_down
    say "$s: verify: dump exit $(cat "$d/dst.rc"), $(grep -c . "$d/lv.txt") LVs hashed"
    python3 "$HERE/judge.py" "$OUT/src/layout.json" "$d/dst.json" > "$d/judge.txt" 2>&1; echo $? > "$d/judge.rc"
    python3 "$T/compare/fsmeta.py" compare "$OUT/src/meta.json.gz" "$d/meta.json.gz" > "$d/fsmeta.txt" 2>&1; echo $? > "$d/fsmeta.rc"
    python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$OUT/src/meta.json.gz" "$d/meta.json.gz" > "$d/fsjudge.txt" 2>&1; echo $? > "$d/fsjudge.rc"
    say "$s: judge.py exit $(cat "$d/judge.rc"), judge.py fs exit $(cat "$d/fsjudge.rc")"
}
for s in "${SIDES[@]}"; do
    side "$s"
    r_down
    [[ ${CMP_KEEP:-} == 1 ]] || rm -f "$WORK"/tgt*.raw
done
exit 0   # (finish judges and sets the exit status)
