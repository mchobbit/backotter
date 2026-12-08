#!/usr/bin/env bash
# BackShot2's tier 1 (and the preparation) of a source bko-holt reads off its
# disks (os.read_offline: Sculpt OS), as ht1-bs2.sh's hooks are ht1.sh's: the
# round trip of testvm/holttest1d/ht1-offline.sh, whose steps these are, on a
# case.  bs2lib/tier1.py and bs2-host source run it (bs2lib/sources.py
# offline()).  As root, on a test host:
#
#   bs2-offline.sh GUEST RUN [PHASE...]    PHASEs: source backup rebuild verify
#
#   source   the prepared source (bs2-host source: these source and backup
#            phases, run once with BS2_PREPARE=1), else its own check boot and
#            dump: bko-holt dump --disk in the Linux rescuer; then the case's
#            edits applied to the dump (bs2-host apply)
#   backup   its own always: GENODE's ext2 mounted here from a raw throwaway
#            copy of the disk, the content drift planted in that copy, N
#            snapshots with changes between for a --snapshot case; fsmeta
#            records the one restored
#   rebuild  load of the drifted layout in the rescuer, stage by stage, on a
#            target of the case's size, beside a decoy disk
#   verify   the restored files against the record (fsmeta, judge.py fs, the
#            deep tree), two boots of the restored disk, under SeaBIOS and
#            OVMF (sculpt-check.sh, and its --uefi: the Leitzentrale on its
#            screen, GENODE* mounted and left sound), and its dump against
#            the drifted layout (judge.py --expect)
#
# The write path is ht1-lib.sh's.  Env: bs2-host tier1's, as ht1-bs2.sh's
# (HT_VARIANT=bs2, BS2_CASE, BS2_NAME, BS2_TIER=1, BS2_HOST; BS2_PREPARE;
# BS2_REUSE_SOURCE), BS2_VMS (the guests' directory, as bs2-host's), and
# ht1-lib.sh's HT_HOLT, HT_PORT, HT_RECORDS, HT_WORK, HT_RAM.
set -uo pipefail

G=${1:?usage: bs2-offline.sh GUEST RUN [PHASE...]} RUN=${2:?usage: bs2-offline.sh GUEST RUN [PHASE...]}; shift 2
PHASES=("$@")
[[ ${#PHASES[@]} -gt 0 ]] || PHASES=(source backup rebuild verify)
W=/home/m/backotter-work
BS2=$(dirname "$(realpath "$0")")
T=$(dirname "$BS2")           # this copy's testvm/
HERE=$T/holttest1d            # (ht1-lib.sh's: judge.py and ram-size.sh are there)
die() { echo "bs2-offline: $*" >&2; exit 2; }
[[ -r $HERE/ht1-lib.sh ]] || die "no $HERE/ht1-lib.sh"
[[ ${HT_VARIANT:-} == bs2 ]] || die "HT_VARIANT=bs2 only: HoltTest1 of $G is ht1.sh's"
# shellcheck source=../holttest1d/ht1-lib.sh
. "$HERE/ht1-lib.sh"
ht_holt_pick linux
BS2_TIER=${BS2_TIER:-1}
[[ $BS2_TIER == 1 ]] || die "tier $BS2_TIER: a BIOS source read off its disks has tier 1 only"
[[ -n ${BS2_NAME:-} && -n ${BS2_HOST:-} ]] || die "HT_VARIANT=bs2 needs BS2_NAME and BS2_HOST"
[[ -n ${BS2_PREPARE:-} || -n ${BS2_CASE:-} ]] || die "HT_VARIANT=bs2 needs BS2_CASE (or BS2_PREPARE)"
[[ -z ${BS2_CHAIN_IN:-}${BS2_CHAIN_OUT:-} ]] || die "the leftovers set has no source read off its disks"
VARIANT=""
GV=$BS2_NAME
PORT=${HT_PORT:-2690}
export SSH_PORT=$PORT
fails=0
say() { echo "$*" | tee -a "$R/report.txt"; }
ok() { say "PASS $*"; }
bad() { say "FAIL $*"; fails=$((fails + 1)); }
ht_paths   # R, where the run works, and K, where it ends up
S=$R/share

case $G in sculpt*) ;; *) die "$G: only Sculpt OS is built (Redox and Haiku are A6's)" ;; esac
gdir=${BS2_VMS:-$W/vms}/$G
gimg=$gdir/$G.qcow2
[[ -f $gimg && -f $gdir/vm-run-options ]] || die "no $gimg or no vm-run-options beside it"
imgs=("$gimg")   # (ht1-lib.sh's manifest)
RESCUER_IMG=${HT_RESCUER_IMG:-/bkoscratch/holttest1d/rescuer/rescuer.qcow2}
rkey=$W/vms/debian13/id_ed25519
SRC=$R/src-0.qcow2 DST=$R/dst-0.qcow2
SRC_MP=/mnt/ht1-src-$GV DST_MP=/mnt/ht1-dst-$GV
size_of() { qemu-img info --output=json "$1" | python3 -c 'import json,sys; print(json.load(sys.stdin)["virtual-size"])'; }
HT_BULK=(share src-0.qcow2 dst-0.qcow2 decoy.qcow2 'rescuer*.qcow2' 'tmp-*' 'check-*/sculpt-check.qcow2' rustic-bko tmp)
HT_ZIP=(src-meta.json dst-meta.json)
ht_require
case ${PHASES[0]} in   # what the first phase remakes is not copied back from K
    backup)  ht_seed share/repo/ dst-0.qcow2 decoy.qcow2 'rescuer*.qcow2' 'tmp-*' tmp/ ;;
    rebuild) ht_seed dst-0.qcow2 decoy.qcow2 'rescuer*.qcow2' 'tmp-*' tmp/ ;;
    verify)  ht_seed share/repo/ decoy.qcow2 'rescuer*.qcow2' 'tmp-*' tmp/ ;;
esac
ht_begin; mkdir -p "$S"
ht_rustic_take linux
BS2_SNAPS=1 BS2_RESTORE=0 BS2_CONTENT=0 BS2_EDITS=0 BS2_FLAGS=() BS2_JUDGE=(--expect) BS2_FSJUDGE=() BS2_TARGETS=() BS2_FSMETA=() BS2_REFORMAT=()
HT_MOUNTED=""
ht_release() {   # before anything is moved: no mount or loop device may hold R
    local raw l
    [[ -z $HT_MOUNTED ]] || umount "$HT_MOUNTED" 2>/dev/null || umount -l "$HT_MOUNTED" 2>/dev/null
    HT_MOUNTED=""
    for raw in "$R"/tmp-*.raw; do [[ -f $raw ]] || continue   # (throwaway copies of src-0 or dst-0)
        for l in $(losetup -j "$raw" | cut -d: -f1); do losetup -d "$l"; done; rm -f "$raw"; done
    rmdir "$SRC_MP" "$DST_MP" 2>/dev/null
}
sshk() { timeout "${TMO:-600}" ssh -q -i "$rkey" -p "$PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=$SSH_CTO -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
r_up() { # IMAGE LOG [vm-run options...]: the rescuer, the share on 9p
    local image=$1 log=$2; shift 2
    setsid -f "$T/vm-run" --serial-log "$log" --memory 3072 "$@" "$image" -- \
        -virtfs "local,path=$S,mount_tag=bkoshare,security_model=none,readonly=on" </dev/null >"$log.vm-run" 2>&1
    for _ in $(seq 72); do TMO=8 sshk true 2>/dev/null && break; sleep 5; done
    TMO=8 sshk true 2>/dev/null || return 1
    sshk 'mkdir -p /mnt/share && mount -t 9p -o trans=virtio,version=9p2000.L,ro bkoshare /mnt/share'
}
r_down() {   # this run's rescuer only (ht_qemus)
    [[ -n $(ht_qemus "$R") ]] || return 0
    TMO=20 sshk poweroff >/dev/null 2>&1
    for _ in $(seq 90); do [[ -n $(ht_qemus "$R") ]] || return 0; sleep 2; done
    # shellcheck disable=SC2046  # PIDs
    kill $(ht_qemus "$R") 2>/dev/null; sleep 5
    # shellcheck disable=SC2046
    kill -9 $(ht_qemus "$R") 2>/dev/null; sleep 1
}
share_tools() { cp "$HOLT" "$S/bko-holt"; cp "$RUSTIC" "$S/rustic-bko"; chmod -R a+rX "$S"; }

# bko-holt dump --disk of IMAGE, attached to a throwaway rescuer as vdb.
# Exit 1: the dump failed (DUMP_WHY); 2: no rescuer to run it in.
DUMP_WHY=""
offline_dump() { # IMAGE OUT NAME
    local o=$R/rescuer-$3.qcow2 ov=$R/tmp-dump-$3.qcow2 s
    rm -f "$o" "$ov"
    qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$o"
    qemu-img create -q -f qcow2 -b "$1" -F qcow2 "$ov"
    share_tools
    r_up "$o" "$R/logs/dump-$3-serial.log" --disk "$ov" || { r_down; rm -f "$o" "$ov"; return 2; }
    sshk '/mnt/share/bko-holt dump --disk /dev/vdb' > "$2" 2> "$R/logs/dump-$3.err"; s=$?
    r_down; rm -f "$o" "$ov"
    ((s == 0)) || { DUMP_WHY="exit $s: $(tail -n 1 "$R/logs/dump-$3.err")"; return 1; }
}

# The root filesystem (LAYOUT's fstab /) on the raw disk RAW, mounted at MP,
# ro or rw.  (Through the kernel's own ext2 rules: no journal to replay.)
raw_mount() { # RAW LAYOUT MP ro|rw
    local off len type loop
    read -r off len type < <(python3 - "$2" <<'PY'
import json, sys
st = json.load(open(sys.argv[1]))["storage"]
e = next(e for e in st["fstab"] if e["file"] == "/")
p = next(p for x in st["disks"] for p in x["partitions"] if p["name"] == e["resolves_to"])
print(p["start_bytes"], p["size_bytes"], e["type"])
PY
)
    [[ ${off:-} =~ ^[0-9]+$ && ${len:-} =~ ^[0-9]+$ && -n ${type:-} ]] || { echo "no / in $2" >&2; return 1; }
    loop=$(losetup -f --show -o "$off" --sizelimit "$len" "$1") || return 1
    mkdir -p "$3"
    HT_MOUNTED=$3   # (before the mount: ht_release undoes a half-made one)
    mount -t "$type" -o "$4" "$loop" "$3" && return 0
    HT_MOUNTED=""; losetup -d "$loop"; return 1
}
raw_umount() { # RAW MP
    local l s=0
    umount "$2" || s=1
    HT_MOUNTED=""
    for l in $(losetup -j "$1" | cut -d: -f1); do losetup -d "$l" || s=1; done
    return $s
}

# Whether IMAGE boots: its Leitzentrale on the screen, GENODE* mounted, and
# sound after the stop.  On an overlay (sculpt-check.sh's, in TMPDIR: R/tmp).
# Under SeaBIOS (vm-run-options): logs/NAME-check.log, check-NAME/
# check-screen.png; with --uefi under OVMF (S3 off, sculpt-check.sh --uefi):
# logs/NAME-check-uefi.log, check-NAME/check-screen-uefi.png.
boot_check() { # IMAGE NAME [--uefi]
    local d=$R/check-$2 log=$R/logs/$2-check.log uefi=()
    if [[ ${3:-} == --uefi ]]; then
        log=$R/logs/$2-check-uefi.log uefi=(--uefi --screen "$d/check-screen-uefi.png")
    else
        rm -rf "${d:?}"
    fi
    mkdir -p "$d"
    ln -sfn "$1" "$d/sculpt-check.qcow2"; cp "$gdir/vm-run-options" "$d/"
    "$T/sculpt-check.sh" ${uefi[@]+"${uefi[@]}"} "$d" > "$log" 2>&1
}

# The preparation's overlay, dump and check stand in for the case's own.
source_reuse() {
    [[ -z ${BS2_PREPARE:-} ]] || return 1
    [[ ${BS2_REUSE_SOURCE:-1} == 1 ]] || { say "note: source: a check boot and dump of its own (BS2_REUSE_SOURCE=${BS2_REUSE_SOURCE})"; return 1; }
    local out rc=0 l f
    BS2_PREP_DIR="" BS2_PREP_NAME="" BS2_PREP_WHY=""
    out=$(python3 "$BS2_HOST" prepared "$G" --holt "$S/bko-holt" --tier "$BS2_TIER" --rustic-sha "${HT_RUSTIC_SHA:-}" 2>&1) || rc=$?
    while IFS= read -r l; do [[ $l =~ ^BS2_PREP_[A-Z_]+= ]] && eval "$l"; done <<<"$out"
    if ((rc)) || [[ -z $BS2_PREP_DIR ]]; then
        say "note: source: a check boot and dump of its own, not the prepared one (${BS2_PREP_WHY:-$(tail -n 1 <<<"$out")})"
        return 1
    fi
    rm -f "$SRC"
    if ! { qemu-img create -q -f qcow2 -b "$BS2_PREP_DIR/src-0.qcow2" -F qcow2 "$SRC" && cp "$BS2_PREP_DIR/dumps/src.json" "$R/dumps/src.json"; }; then
        say "note: source: a check boot and dump of its own (the preparation in $BS2_PREP_DIR can't be taken)"; return 1
    fi
    for f in "$BS2_PREP_DIR"/logs/source-*; do [[ ! -f $f ]] || cp "$f" "$R/logs/"; done
    echo "prepared $BS2_PREP_DIR prep.json $(sha256sum <"$BS2_PREP_DIR/prep.json" | cut -c1-64)" >>"$R/logs/manifest.txt"
    ok "the prepared source $BS2_PREP_NAME: its check boot and dump, made once for its cases ($BS2_PREP_DIR)"
}

phase_source() {
    say "== source: $G (read off its disks)"
    share_tools
    if ! source_reuse; then
        rm -f "$SRC"; qemu-img create -q -f qcow2 -b "$gimg" -F qcow2 "$SRC"
        # BIOS only, as the guest boots: the restored disk's UEFI boot (verify)
        # is what a restore can break; the source's is the guest's own.
        if boot_check "$SRC" source; then ok "source boots under BIOS (sculpt-check: screen and partition)"
        else bad "source boots under BIOS: $(tail -n 1 "$R/logs/source-check.log") (logs/source-check.log, check-source/check-screen.png)"; return; fi
        offline_dump "$SRC" "$R/dumps/src.json" src
        case $? in
            0) ok "dump of the source's disks (bko-holt dump --disk, in the rescuer)" ;;
            2) bad "rescuer boots (for the source's dump: logs/dump-src-serial.log)"; return ;;
            *) bad "dump of the source's disks: $DUMP_WHY"; return ;;
        esac
    fi
    [[ -z ${BS2_PREPARE:-} ]] || return 0
    # The drifted layout, and what the case asks for.
    if ! python3 "$BS2_HOST" apply "$BS2_CASE" "$R/dumps/src.json" "$R/dumps/drifted.json" --tier 1 --uefi 0 \
        > "$R/bs2-info.sh" 2> "$R/logs/bs2-apply.err"; then
        bad "bs2-host apply: $(tail -n 1 "$R/logs/bs2-apply.err")"; return
    fi
    # shellcheck disable=SC1091
    . "$R/bs2-info.sh"
    [[ $BS2_SNAPS =~ ^[1-9][0-9]*$ && $BS2_RESTORE =~ ^[0-9]+$ && ${#BS2_TARGETS[@]} == 1 && ${BS2_TARGETS[0]} =~ ^[0-9]+$ ]] ||
        { bad "bs2-host apply: BS2_SNAPS '$BS2_SNAPS', BS2_RESTORE '$BS2_RESTORE', BS2_TARGETS '${BS2_TARGETS[*]}' (bs2-info.sh)"; return; }
    [[ ${#BS2_REFORMAT[@]} == 0 ]] || { bad "bs2-host apply: --reformat (${BS2_REFORMAT[*]}) on a source read off its disks"; return; }
    cp "$R/dumps/drifted.json" "$S/layout.json"
    ok "the case's ${BS2_EDITS:-0} edits applied to the fresh dump (target ${BS2_TARGETS[*]}, options ${BS2_FLAGS[*]:-none})"
}

phase_backup() {
    say "== backup ($BS2_NAME: $BS2_SNAPS snapshot(s), content $BS2_CONTENT)"
    local raw=$R/tmp-src.raw r rustic=("$RUSTIC" -r "$S/repo" --password-file "$S/repo-password" --no-progress --no-cache)
    rm -rf --one-file-system "$S/repo"; head -c 24 /dev/urandom | base64 > "$S/repo-password"
    "${rustic[@]}" init > "$R/logs/backup.log" 2>&1 || { bad "rustic-bko init (logs/backup.log)"; return; }
    qemu-img convert -O raw "$SRC" "$raw" || { bad "mount the source: no raw copy of it"; return; }
    for ((r = 0; r < BS2_SNAPS; r++)); do
        if [[ $BS2_CONTENT == 1 ]] || ((r > 0)); then
            raw_mount "$raw" "$R/dumps/src.json" "$SRC_MP" rw >> "$R/logs/backup-mount.log" 2>&1 ||
                { bad "mount the source read-write, to plant (logs/backup-mount.log)"; return; }
            if ((r == 0)); then
                if python3 "$BS2_HOST" plant "$BS2_CASE" "$SRC_MP" --layout "$R/dumps/drifted.json" > "$R/logs/bs2-plant.log" 2>&1; then
                    ok "content planted: $(tail -n 1 "$R/logs/bs2-plant.log")"
                else
                    bad "content planting (logs/bs2-plant.log): $(tail -n 1 "$R/logs/bs2-plant.log")"; raw_umount "$raw" "$SRC_MP"; return
                fi
            else
                python3 "$BS2_HOST" change "$BS2_CASE" "$SRC_MP" "$r" >> "$R/logs/bs2-plant.log" 2>&1 ||
                    { bad "content change $r (logs/bs2-plant.log)"; raw_umount "$raw" "$SRC_MP"; return; }
            fi
            raw_umount "$raw" "$SRC_MP" >> "$R/logs/backup-mount.log" 2>&1 || { bad "mount the source: it didn't unmount (logs/backup-mount.log)"; return; }
        fi
        raw_mount "$raw" "$R/dumps/src.json" "$SRC_MP" ro >> "$R/logs/backup-mount.log" 2>&1 ||
            { bad "mount the source read-only (logs/backup-mount.log)"; return; }
        if "${rustic[@]}" backup --set-atime yes "$SRC_MP" >> "$R/logs/backup.log" 2>&1; then
            ok "rustic-bko backup $((r + 1)) of $BS2_SNAPS ($(du -sh "$S/repo" | cut -f1))"
        else
            bad "rustic-bko backup $((r + 1)) (logs/backup.log)"; raw_umount "$raw" "$SRC_MP"; return
        fi
        if ((r == BS2_RESTORE)); then
            python3 "$T/compare/fsmeta.py" record "$SRC_MP" "$(ht_meta_new src)" "${BS2_FSMETA[@]}" > "$R/logs/fsmeta-src.log" 2>&1 ||
                bad "fsmeta record of the source (logs/fsmeta-src.log)"
            if [[ $BS2_CONTENT == 1 ]]; then
                python3 "$BS2_HOST" deep record "$SRC_MP" "$R/src-deep.json" > "$R/logs/bs2-deep-src.log" 2>&1 ||
                    bad "the deep tree's record of the source (logs/bs2-deep-src.log)"
            fi
        fi
        raw_umount "$raw" "$SRC_MP" >> "$R/logs/backup-mount.log" 2>&1 || { bad "mount the source: it didn't unmount (logs/backup-mount.log)"; return; }
    done
    rm -f "$raw"
    "${rustic[@]}" snapshots --json > "$R/bs2-snapshots.json" 2>> "$R/logs/backup.log" || bad "rustic-bko snapshots (logs/backup.log)"
}

# The snapshot load restores: the case's (by its index, oldest first), as ID:PATH, else latest:PATH.
snapshot() {
    ((BS2_SNAPS > 1)) || { echo "latest:$SRC_MP"; return 0; }
    python3 - "$R/bs2-snapshots.json" "$BS2_RESTORE" "$SRC_MP" "$BS2_SNAPS" <<'PY'
import json, sys
def walk(v, out):
    if isinstance(v, dict):
        if "id" in v and "time" in v:
            out.append((v["time"], v["id"]))
        for x in v.values():
            walk(x, out)
    elif isinstance(v, list):
        for x in v:
            walk(x, out)
out = []
walk(json.load(open(sys.argv[1])), out)
out = sorted(set(out))
assert len(out) == int(sys.argv[4]), f"{len(out)} snapshots, not {sys.argv[4]}"
print(out[int(sys.argv[2])][1] + ":" + sys.argv[3])
PY
}

load_step() { local want=$1 name=$2; shift 2
    ht_load_try "$R/logs/rebuild-$name.out" "$R/logs/rebuild-$name.err" sshk "echo $HT_STARTED; /mnt/share/bko-holt load /mnt/share/layout.json $*"
    local got=$?
    if [[ $got == "$want" ]]; then ok "load $name (exit $got)"; return 0; fi
    bad "load $name: exit $got, want $want: $(grep -v '^$' "$R/logs/rebuild-$name.err" | tail -n 3 | tr '\n' ' ')"
    return 1
}

phase_rebuild() {
    say "== rebuild"
    local snap s; snap=$(snapshot) || { bad "bs2-host apply: no snapshot $BS2_RESTORE of $BS2_SNAPS (bs2-snapshots.json)"; return; }
    share_tools
    rm -f "$R/rescuer.qcow2" "$DST" "$R/decoy.qcow2"
    qemu-img create -q -f qcow2 -b "$RESCUER_IMG" -F qcow2 "$R/rescuer.qcow2"
    qemu-img create -q -f qcow2 "$DST" "${BS2_TARGETS[0]}"
    qemu-img create -q -f qcow2 "$R/decoy.qcow2" "$(size_of "$gimg")"
    r_up "$R/rescuer.qcow2" "$R/logs/rescuer-serial.log" --disk "$DST" --disk "$R/decoy.qcow2" || { bad "rescuer boots"; r_down; return; }
    sshk 'mkfs.ext4 -q -F -L ht1decoy /dev/vdc' > "$R/logs/rescuer-setup.log" 2>&1 || { bad "rescuer setup"; r_down; return; }
    ok "rescuer up, share mounted"
    local map=(--map vdb=vdb --erase /dev/vdb ${BS2_FLAGS[@]+"${BS2_FLAGS[@]}"})
    local repo=(--repo /mnt/share/repo --password-file /mnt/share/repo-password --archiver /mnt/share/rustic-bko --snapshot "$snap")
    for s in partition assemble format mount restore boot close; do
        local extra=()
        [[ $s != restore ]] || extra=("${repo[@]}")
        TMO=3600 load_step 0 "$s" "${map[@]}" ${extra[@]+"${extra[@]}"} --only "$s" --commit || {
            sshk 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load.log"
            sshk 'set -x; findmnt -R /mnt/bko-target; lsblk -f; sfdisk -d /dev/vdb' > "$R/logs/rebuild-failed-state.txt" 2>&1
            r_down; return; }
    done
    ht_status_read "$R/logs/rebuild-status.txt" sshk "/mnt/share/bko-holt load /mnt/share/layout.json ${map[*]} --only status" ||
        say "note: the load status after close couldn't be read (logs/rebuild-status.txt)"
    [[ $(sshk 'blkid -o value -s LABEL /dev/vdc') == ht1decoy ]] || bad "the decoy lost its filesystem"
    sshk 'cat /run/bko-holt/log/load.log' > "$R/logs/rebuild-load.log"
    r_down
    rm -f "$R/rescuer.qcow2"
}

phase_verify() {
    say "== verify"
    local raw=$R/tmp-dst.raw rc=0
    if qemu-img convert -O raw "$DST" "$raw" && raw_mount "$raw" "$R/dumps/drifted.json" "$DST_MP" ro > "$R/logs/verify-mount.log" 2>&1; then
        python3 "$T/compare/fsmeta.py" record "$DST_MP" "$(ht_meta_new dst)" "${BS2_FSMETA[@]}" > "$R/logs/fsmeta-dst.log" 2>&1
        if [[ $BS2_CONTENT == 1 && -f $R/src-deep.json ]]; then
            python3 "$BS2_HOST" deep compare "$DST_MP" "$R/src-deep.json" --case "$BS2_CASE" > "$R/logs/bs2-deep.txt" 2>&1 || rc=$?
            case $rc in
                0) ok "the deep tree (past PATH_MAX) agrees: $(tail -n 1 "$R/logs/bs2-deep.txt")" ;;
                3) say "note: no deep tree compare: $(tail -n 1 "$R/logs/bs2-deep.txt")" ;;
                4) bad "the source's deep tree is missing: $(tail -n 1 "$R/logs/bs2-deep.txt"); $(head -n 2 "$R/logs/bs2-deep.txt" | tr '\n' ' ')" ;;
                *) bad "the deep tree differs: $(head -n 3 "$R/logs/bs2-deep.txt" | tr '\n' ' ')" ;;
            esac
        fi
        raw_umount "$raw" "$DST_MP" >> "$R/logs/verify-mount.log" 2>&1
        python3 "$T/compare/fsmeta.py" compare "$(ht_meta src)" "$(ht_meta dst)" > "$R/logs/fsmeta-compare.txt" 2>&1
        if python3 "$HERE/judge.py" fs "$T/compare/fsmeta.py" "$(ht_meta src)" "$(ht_meta dst)" ${BS2_FSJUDGE[@]+"${BS2_FSJUDGE[@]}"} > "$R/logs/fsjudge.txt" 2>&1; then
            ok "fsmeta: the files agree but for the boot stage's ($(tail -n 1 "$R/logs/fsjudge.txt"))"
        else
            bad "fsmeta: $(grep '^DIFF' "$R/logs/fsjudge.txt" | head -n 5 | tr '\n' ' ')"
        fi
    else
        bad "mount the restored root here (logs/verify-mount.log)"
    fi
    rm -f "$raw"
    # Both ways its image boots, as ht1-offline.sh's: SeaBIOS, then OVMF.
    # Each its own verdict: one failing doesn't skip the other.
    if boot_check "$DST" restored; then ok "the restored disk boots by itself under BIOS ($(tail -n 1 "$R/logs/restored-check.log" | cut -c1-120))"
    else bad "the restored disk boots by itself under BIOS: $(tail -n 1 "$R/logs/restored-check.log") (logs/restored-check.log, check-restored/check-screen.png)"; fi
    if boot_check "$DST" restored --uefi; then ok "the restored disk boots by itself under UEFI ($(tail -n 1 "$R/logs/restored-check-uefi.log" | cut -c1-120))"
    else bad "the restored disk boots by itself under UEFI: $(tail -n 1 "$R/logs/restored-check-uefi.log") (logs/restored-check-uefi.log, check-restored/check-screen-uefi.png)"; fi
    offline_dump "$DST" "$R/dumps/dst.json" dst
    case $? in
        0)  if python3 "$HERE/judge.py" "${BS2_JUDGE[@]}" "$R/dumps/drifted.json" "$R/dumps/dst.json" > "$R/logs/judge.txt" 2>&1; then
                ok "the dumps agree ($(tail -n 1 "$R/logs/judge.txt"))"
            else
                bad "the dumps differ: $(grep '^DIFF' "$R/logs/judge.txt" | head -n 5 | tr '\n' ' ') (logs/judge.txt)"
            fi ;;
        2)  bad "rescuer boots (for the restored disk's dump: logs/dump-dst-serial.log)" ;;
        *)  bad "dump of the restored disks: $DUMP_WHY" ;;
    esac
}

: > "$R/report.txt"
say "HoltTest1 $GV (read off its disks), run $RUN, $(date -u +%FT%TZ), phases: ${PHASES[*]}"
ht_manifest "$RESCUER_IMG" "$T/sculpt-check.sh" "$BS2_HOST" ${BS2_CASE:+"$BS2_CASE"}
# A run from a later phase: the case's settings, as its source phase left them.
if [[ ${PHASES[0]} != source && -z ${BS2_PREPARE:-} && -f $R/bs2-info.sh ]]; then
    # shellcheck disable=SC1091
    . "$R/bs2-info.sh"
fi
for p in "${PHASES[@]}"; do
    ht_phase_start "$p"; "phase_$p"; ht_phase_end "$p"
    [[ $fails == 0 ]] || { say "stopped after $p"; break; }
done
ht_summary
say "RESULT: $([[ $fails == 0 ]] && echo PASS || echo "FAIL ($fails)")"
[[ $fails == 0 ]]
