#!/usr/bin/env bash
# stick-write-check.sh RUN GUEST RELEASES [CASE...]: `bko-backup stick write`
# proved on virtual USB sticks (docs/design/distribution.md, "Built (DI5)").
# RELEASES: testvm/make-test-release.sh's folder, made with --image: the last
# version's image is a real one, the first one's random bytes.
#
#   WEAR_TAG=bko-backup:RUN ~/backotter-work/cmp-run.sh --reserve 8 3 \
#       testvm/stick-write-check.sh RUN debian13 RELEASES 1 2 3 4
#
# (cmp-run.sh starts it in ~/backotter-work: a copy elsewhere, and its RELEASES, need their
# full paths.)  (8 5 for kubuntu2604, which has 4 GiB of memory, and for case 5 on debian13,
# whose stick is then booted on this host.)  CASEs: numbers, or the names that
# `cases` below lists (12-back); none: all of GUEST's.  Several runs with other
# CASEs may go on at once, each in a guest of its own.  The report has one line
# for each case; a case that fails doesn't end the run.
#
# A stick is a sparse file in TMPDIR, given to the guest as a USB stick by
# testvm/stick-write-tool.py, which takes nothing but a plain file.  No USB
# device of this host is ever named or touched.  What a stick holds is read
# here, from its file, and not in the guest.
#
# GUEST, in BKO_WORK/vms, runs on an overlay in TMPDIR.  In that copy, tools
# that a case needs and the guest lacks are installed by its own package
# manager, and the report says so.
#
# Exit 0 all passed; 1 not, or a case that proves nothing; 2 bad usage, or
# something is missing.  Logs, and what each command said: BKO_WORK/stick-check/RUN.
# shellcheck disable=SC2015,SC2016,SC2034,SC2086,SC2317,SC2329 # cases are called by name; "$" for the guest; plain words
set -uo pipefail
die() { echo "stick-write-check: $*" >&2; exit 2; }
[[ $# -ge 3 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $2 =~ ^[a-z0-9-]+$ ]] || die "usage: stick-write-check.sh RUN GUEST RELEASES [CASE...]"
RUN=$1 GUEST=$2 RELEASES=$(realpath -m -- "$3"); shift 3
REL=$RELEASES/site/release       # (the last site has every version)
WORK=${BKO_WORK:-$HOME/backotter-work}
HERE=$(cd "$(dirname "$0")" && pwd)
TOOL=$HERE/stick-write-tool.py
PATH=$PATH:/usr/sbin:/sbin
[[ $(uname -m) == x86_64 ]] || die "this host is $(uname -m), not x86_64"

# --- the cases: NAME, then what must hold ------------------------------------
declare -A WHAT=(
    [1]="a blank stick, not set up: written, equal to the image"
    [2]="a FAT stick that the desktop mounted: closed, written; five times where udisks mounts it"
    [3]="the same, and a program's folder is on it: refused, still mounted"
    [4]="a BackOtter stick with its own files: all back, the same stick_id, a new image_id"
    [5]="set up, with a backup: this computer's record is on the stick"
    [6]="backups on the stick: a partition 4, with the label and without; the label alone; another computer's drive, FAT and mounted ext4"
    [7]="the system's disk; the backup drive, plain, mounted, open and locked"
    [8]="in use or unfit: /srv, swap, LVM, LUKS, md, too small, read-only, in fstab, 4096-byte sectors"
    [9]="two sticks: which one?  Then --device: the other one stays as it was"
    [10]="no terminal; erase; Enter; Ctrl-C at the question"
    [11]="the image altered, not signed, no image for this computer, .xz"
    [12-5]="pulled out at 5%, plugged in again" [12-50]="pulled out at 50%, plugged in again"
    [12-compare]="pulled out while comparing, plugged in again" [12-back]="pulled out while its files go back, plugged in again"
    [13-int-5]="Ctrl-C at 5%, then again" [13-int-50]="Ctrl-C at 50%, then again" [13-int-compare]="Ctrl-C while comparing, then again"
    [13-int-back]="Ctrl-C while its files go back: they all do" [13-int-save]="Ctrl-C while its files are saved, then again"
    [13-kill-5]="kill -9 at 5%, then again" [13-kill-50]="kill -9 at 50%, then again" [13-kill-compare]="kill -9 while comparing, then again"
    [13-kill-back]="kill -9 while its files go back, then again" [13-kill-save]="kill -9 while its files are saved, then again"
    [14]="the computer's power cut at 50%, started again"
    [15]="a backup runs; a second stick write: busy"
    [16]="backotter-get image, answered yes"
    [17]="cut at 50%, then another stick of that model with computers of its own: refused; then the first one"
    [18]="another stick of that size and model put in at the question: refused"
    [19]="what the refusals of a damaged BackOtter stick say to type, then again"
    [20]="a signed image that is no BackOtter stick: exit 5"
    [21]="a USB disk that doesn't call itself removable: refused until --device names it, then written"
    [auto]="an automounter mounts nothing during the write"
    [long]="a write of more than five minutes, with that automounter"
)
MOMENTS="12-5 12-50 12-compare 12-back 13-int-5 13-int-50 13-int-compare 13-int-back 13-int-save 13-kill-5 13-kill-50 13-kill-compare 13-kill-back 13-kill-save"
case $GUEST in
    debian13) ALL="1 2 3 4 6 7 8 9 10 11 $MOMENTS 14 17 18 19 20 21 5 15 16" ;;
    kubuntu2604) ALL="1 2 3 4 auto long $MOMENTS" ;;
    alpine325 | devuan6 | slackware15) ALL="1 2 4 9 $MOMENTS 17" ;;
    rocky10) ALL="1 4 5" ;;
    *) die "no proof on $GUEST (the guests are in this script)" ;;
esac
CASES=()
for c in "${@:-all}"; do
    found=
    for a in $ALL; do [[ $c != all && $a != "$c" && $a != "$c"-* ]] || { CASES+=("$a"); found=yes; }; done
    [[ -n $found ]] || die "no case $c on $GUEST: $ALL"
done

for p in mcopy sfdisk mkfs.vfat mkfs.ext4 mkswap qemu-img qemu-system-x86_64; do command -v $p >/dev/null || die "no $p on this host ($(uname -n))"; done
GDIR=$WORK/vms/$GUEST
[[ -f $GDIR/$GUEST.qcow2 && -f $GDIR/id_ed25519 ]] || die "$GUEST isn't cached on this host: no $GDIR/$GUEST.qcow2"
[[ -f $REL/latest.json && -f $RELEASES/stranger/latest.json.minisig ]] || die "$RELEASES isn't make-test-release.sh's folder"
mapfile -t VS < <(cd "$REL" && printf '%s\n' [0-9]*/sh | sed 's|/sh$||' | sort -V)
[[ ${#VS[@]} -ge 2 ]] || die "$RELEASES has one version: this needs two"
V1=${VS[0]} V2=${VS[-1]}
IMAGE=$REL/$V2/backotter-live-linux-$V2-amd64.img
IB=$(stat -Lc %s "$IMAGE") || die "no $IMAGE"
[[ $IB -gt 500000000 ]] || die "$IMAGE isn't a real image: make-test-release.sh --image"
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /bkoscratch/tmp)
LOGS=$WORK/stick-check/$RUN
[[ ! -e $LOGS ]] || die "$LOGS is there: another RUN"
mkdir -p "$LOGS" || die "can't make $LOGS"
T_=$(mktemp -d "$TMPDIR/stick-check.$RUN.XXXXXX") || die "no scratch in $TMPDIR"
export TMPDIR=$T_ MTOOLS_SKIP_CHECK=1
vm_halt() { :; }   # (vm-lib.sh's comes below)
end_server() { [[ ! -e $T_/server.pid ]] || { kill "$(cat "$T_/server.pid")" 2>/dev/null; rm "$T_/server.pid"; }; }
# (A case may have started the guest again: its process is in vm.pid.)
trap 'read -r VM_PID <"$T_/vm.pid" 2>/dev/null; vm_halt >/dev/null 2>&1; end_server; rm -rf "${T_:?}"' EXIT
trap 'exit 130' INT TERM HUP
fails=0
say() { echo "$*" | tee -a "$LOGS/report.txt"; }
ok() { say "ok    $*"; }
bad() { say "FAIL  $*"; fails=$((fails + 1)); }
end() { if [[ $fails == 0 ]]; then say "RESULT: PASS"; exit 0; else say "RESULT: FAIL ($fails; logs in $LOGS)"; exit 1; fi; }

# --- in a case (each is a subshell with errexit) ------------------------------
fail() { echo "$*" >"$T_/why"; echo "FAIL: $*"; exit 1; }
note() { echo "$*" >>"$T_/notes"; echo "NOTE: $*"; }
# guest SCRIPT: in the guest, by sh, after sw-lib.sh; ends the case when it fails.
guest() {
    local rc=0
    echo "+ guest: ${1%%$'\n'*}" >&2
    vm_ssh 'cat >/root/sw-step.sh; sh -c ". /root/sw-lib.sh; . /root/sw-step.sh" </dev/null' <<<"$1" >"$T_/guest.out" || rc=$?
    cat "$T_/guest.out"
    [[ $rc == 0 ]] || { echo "in the guest: $(tail -n 1 "$T_/guest.out") (${1%%$'\n'*})" >"$T_/why"; return 1; }
}
tool() { python3 -I "$TOOL" "$@"; }

# stick NAME MIB: a new, empty one.
stick() { rm -f "$T_/$1.img"; truncate -s "$2M" "$T_/$1.img"; }
# plug NAME [OPTION...]: into the guest; its kernel name in DEV.
plug() {
    local name=$1 was now i; shift
    was=$(guest usb_disks)
    : >"$T_/plugged/$name"
    tool plug "$SOCK" "$name" "$T_/$name.img" "$@"
    for i in {1..60}; do
        now=$(guest usb_disks)
        DEV=$(comm -13 <(echo "$was") <(echo "$now") | head -n 1)
        [[ -z $DEV ]] || break
        sleep 0.5
    done
    [[ -n $DEV ]] || fail "the guest doesn't see stick $name"
    guest settle
}
unplug() {
    # (No use of `guest` here: this also cleans up after a case.)
    [[ ! -e $T_/plugged/$1 ]] || { tool unplug "$SOCK" "$1" && rm "$T_/plugged/$1"; sleep 1; }
}
sum() { sha256sum <"$T_/$1.img"; }
# mark NAME...: what they hold now.  unchanged NAME...: that, still.
mark() { local n; for n; do sum "$n" >"$T_/$n.sum"; done; }
unchanged() { local n; for n; do [[ $(sum "$n") == "$(cat "$T_/$n.sum")" ]] || fail "stick $n was changed"; done; }

ERASE=("say:Type ERASE" 'type:ERASE\n')
STEPS=0
# sw EXIT [STEP...] -- [WORD...]: `stick write WORD...` at a terminal, with the tool's STEPs.  EXIT: a
# pattern.  What it said is in OUT.
sw() {
    local want=$1 steps=() rc=0; shift
    while [[ $1 != -- ]]; do steps+=("$1"); shift; done; shift
    STEPS=$((STEPS + 1)); OUT=$LOGS/$CASE.$STEPS.txt
    echo "+ stick write $* (want $want; $OUT)"
    tool typed "$SOCK" "$OUT" "${LIMIT:-900}" "${steps[@]}" -- "${SSH[@]}" -tt root@127.0.0.1 "${RUNS:-sh /root/sw-run.sh} $*" || rc=$?
    [[ $rc =~ ^($want)$ ]] || fail "exit $rc, want $want: $(tail -n 5 "$OUT" | tr '\n' ' ' | cut -c1-600)"
}
said() { local w; for w; do grep -qF -- "$w" "$OUT" || fail "it didn't say: $w ($OUT)"; done; }
unsaid() { local w; for w; do ! grep -qF -- "$w" "$OUT" || fail "it said: $w ($OUT)"; done; }
# refused EXIT WORDS NAME... -- [WORD...]: ends with EXIT before any question, says WORDS, and changes none of the sticks.
refused() {
    local want=$1 words=$2 names=(); shift 2
    while [[ $1 != -- ]]; do names+=("$1"); shift; done; shift
    guest sync
    mark "${names[@]}"
    LIMIT=300 sw "$want" -- "$@"
    said "$words"; unsaid "Type ERASE"
    unchanged "${names[@]}"
}
written() { said "The rescue image $V2 is on the stick, and compared: "; }
# is_image NAME: the stick, pulled out, holds the image.
is_image() {
    local s
    unplug "$1"
    s=$(tool state "$T_/$1.img" "$IMAGE")
    [[ $s == image ]] || fail "stick $1 isn't the image: $s"
    tool tail "$T_/$1.img" "$IMAGE" || fail "old bytes at the end of stick $1"
}

# --- what is on a stick (made here, without root) -----------------------------
# table NAME TYPE [START_MIB [MIB]]...: an MBR with those partitions.
table() { local n=$1 t=$2; shift 2; { echo "label: dos"; for p; do echo "start=${p%:*}MiB, size=${p#*:}MiB, type=$t"; done; } | sfdisk -q "$T_/$n.img"; }
# photos NAME [LABEL]: a user's stick: one FAT with a file.
photos() {
    table "$1" c 1:200
    mkfs.vfat -F 16 -s 8 -n "${2:-PHOTOS}" --offset 2048 "$T_/$1.img" $((200 * 1024)) >/dev/null
    echo "a photo" >"$T_/photo.jpg"
    mcopy -i "$T_/$1.img@@1M" "$T_/photo.jpg" ::/photo.jpg
}
# (Partition 3 of the image: its first byte, and the files that it brings.)
P3=''
part3() {
    [[ -n $P3 ]] || P3=$(python3 -I - "$HERE/../stick/img_gpt.py" "$IMAGE" <<'EOP'
import importlib.util, sys
s = importlib.util.spec_from_file_location("g", sys.argv[1]); g = importlib.util.module_from_spec(s); s.loader.exec_module(g)
print(g.part(sys.argv[2], 3)[0] * 512)
EOP
    )
    [[ -d $T_/shipped ]] || { mkdir "$T_/shipped"; mcopy -s -i "$IMAGE@@$P3" ::/backotter "$T_/shipped/"; }
}
# ours NAME MIB ID BALLAST: an older image's stick, with files of its own: settings, two computers, a
# hidden file, a key, and BALLAST MiB of a report, so that saving and putting back take a while.
ours() {
    local n=$1 id=$3 o=$T_/own-$1/backotter m
    part3
    rm -rf "$T_/own-$1"; mkdir -p "$o/machines" "$o/reports"
    for m in 1 2; do
        m=$(python3 -c "import uuid; print(uuid.uuid5(uuid.NAMESPACE_DNS, '$n$m'))")
        mkdir -p "$o/machines/$m/restore-logs"
        echo "{\"of\": \"$m\"}" >"$o/machines/$m/system.json"
        (cd "$o/machines/$m" && sha256sum system.json >system.json.sha256)
        echo "a log of $m" >"$o/machines/$m/restore-logs/2026-12-01.log"
    done
    printf '{"format": "backotter-settings", "schema": 1, "name": "drawer %s", "machines": {}}\n' "$n" >"$o/settings.json"
    echo "hidden $n" >"$o/.hidden"
    echo "ssh-ed25519 AAAA-not-a-key $n" >"$o/authorized_keys"
    head -c "$4M" /dev/urandom >"$o/reports/a long report.txt"
    cp --sparse=always "$IMAGE" "$T_/$n.img"; truncate -s "$2M" "$T_/$n.img"
    tool oldid "$T_/$n.img" "$IMAGE"
    mcopy -i "$T_/$n.img@@$P3" ::/backotter/stick.json "$T_/stick.json"
    sed -i "s/\"stick_id\": null/\"stick_id\": \"$id\"/" "$T_/stick.json"
    grep -q "$id" "$T_/stick.json" || fail "the image's stick.json has no \"stick_id\": null"
    mcopy -o -i "$T_/$n.img@@$P3" "$T_/stick.json" ::/backotter/stick.json
    (shopt -s dotglob; mcopy -s -o -i "$T_/$n.img@@$P3" "$o"/* ::/backotter/)
}
# all_back NAME ID [MACHINE]: the stick, pulled out, is the new image with all of NAME's own files and
# that stick_id (and this computer's folder MACHINE).
all_back() {
    local n=$1 g=$T_/got w=$T_/want
    is_image "$n"
    part3
    rm -rf "$g" "$w"; mkdir "$g" "$w"
    mcopy -s -i "$T_/$n.img@@$P3" ::/backotter "$g/"
    cp -r "$T_/shipped/backotter" "$w/"; cp -r "$T_/own-$n/backotter" "$w/"
    if [[ -n ${3:-} ]]; then rm -r "$g/backotter/machines/$3" || fail "no machines/$3 on it"; fi
    python3 -I - "$g/backotter/stick.json" "$w/backotter/stick.json" "$2" <<'EOP' || fail "stick.json is wrong on stick $n"
import json, sys
got, shipped = (json.load(open(p)) for p in sys.argv[1:3])
print("stick.json:", got)
sys.exit(not (got["stick_id"] == sys.argv[3] and got["image_id"] == shipped["image_id"]))
EOP
    rm "$g/backotter/stick.json" "$w/backotter/stick.json"
    diff -r "$g" "$w" || fail "stick $n doesn't have all its files back"
}
no_copy_left() { guest 'absent $SAVED $SAVED.part'; }

# --- the cases ----------------------------------------------------------------
GB2=2000        # MiB: more than the image and its last MiB
SLOW=25000000   # a write of about a minute
ID1=11111111-2222-4333-8444-555555555555 ID2=66666666-7777-4888-9999-aaaaaaaaaaaa

case_1() {
    stick a $GB2
    # (Old labels at the disk's end must go.)
    head -c 1M /dev/urandom | dd of="$T_/a.img" bs=1M seek=$((GB2 - 1)) conv=notrunc status=none
    plug a --serial BLANK1
    sw 0 "${ERASE[@]}" --  "$IMG"
    said "This stick will be erased: /dev/$DEV (" "serial BLANK1)" "It gets: BackOtter's rescue image $V2 for amd64" "BackOtter isn't set up here yet" \
        "You can take the stick out."
    written; is_image a
    cmp "$T_/a.img" "$IMAGE" -n "$IB" >/dev/null && note "partition 3 is the image's too" || note "partition 3 isn't the image's any more"
}
case_2() {
    # (udisks takes its folder away while the stick is closed, so each try is a race.)
    tries=1; [[ -z $(guest 'command -v udisksctl || :') ]] || tries=5
    for ((n = 1; n <= tries; n++)); do
        stick a $GB2; photos a
        plug a
        at=$(guest "desktop ${DEV}1")
        sw 0 "${ERASE[@]}" -- "$IMG"
        said "/dev/${DEV}1: vfat, named PHOTOS" "open at $at (it is closed first)"
        written
        guest "! grep -q ' $at ' /proc/mounts || fail 'still mounted at $at'"
        is_image a
    done
    note "it was at $at; tries: $tries"
}
case_3() {
    stick a $GB2; photos a
    plug a
    at=$(guest "desktop ${DEV}1")
    guest "cd '$at' && { sleep 900 >/dev/null 2>&1 </dev/null & echo \$! >/root/sw-holder; }"
    sw 3 "${ERASE[@]}" -- "$IMG"
    said "$at couldn't be closed: " "Close the windows and programs that use it, then run this again. Nothing was erased"
    unsaid ".. Close"
    guest "grep -q ' $at ' /proc/mounts && [ \"\$(cat '$at/photo.jpg')\" = 'a photo' ] || fail 'not mounted at $at any more'
        kill \$(cat /root/sw-holder); sleep 1; umount '$at'"
    unplug a
    [[ $(tool state "$T_/a.img" "$IMAGE") == other && $(mcopy -i "$T_/a.img@@1M" ::/photo.jpg -) == "a photo" ]] || fail "the stick was changed"
}
case_4() {
    ours a $GB2 $ID1 8
    plug a
    sw 0 "${ERASE[@]}" -- "$IMG"
    said "It is a BackOtter stick. Its settings and the records of 2 computers are saved first and put back." \
        "The stick's settings and the records of 2 computers are back on it."
    unsaid "Lost from its settings partition"
    written; all_back a $ID1; no_copy_left
}
case_5() {
    set_up
    stick a $GB2
    plug a
    sw 0 "${ERASE[@]}" -- "$IMG"
    written; unsaid "isn't set up here yet"
    guest '"$F/bko-backup" status' >"$T_/status"
    is_image a; part3
    id=$(guest 'cat /var/lib/backotter/install-id')
    rm -rf "$T_/got"; mkdir "$T_/got"; mcopy -s -i "$T_/a.img@@$P3" ::/backotter "$T_/got/"
    (cd "$T_/got/backotter/machines/$id" && sha256sum -c system.json.sha256) || fail "no whole record of this computer on the stick"
    sid=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["stick_id"])' "$T_/got/backotter/stick.json")
    grep "^stick $sid: written " "$T_/status" || fail "bko-backup status doesn't know the stick: $(grep stick "$T_/status")"
    # (Booted on this host, at the end.)
    [[ $GUEST != debian13 ]] || { mv "$T_/a.img" "$T_/boots.img"; echo "$id" >"$T_/boots.id"; }
}
case_6() {
    # A stick with a computer's backups on it, as bko-stick-backup leaves it: a partition 4 after the image's three.
    for label in BKOBACKUP OTHER; do
        name=; [[ $label == OTHER ]] || name=", name=$label"
        cp --sparse=always "$IMAGE" "$T_/a.img"; truncate -s 3000M "$T_/a.img"
        echo "size=400MiB, type=L$name" | sfdisk -q --append "$T_/a.img" || fail "no partition 4 can be made"
        at=$(sfdisk -d "$T_/a.img" | sed -n 's/.*img4 : start= *\([0-9]*\).*/\1/p')
        mkfs.ext4 -q -F -L $label -E offset=$((at * 512)) "$T_/a.img" 300M
        plug a
        refused 3 "holds backups (/dev/${DEV}4)" a -- "$IMG"
        unplug a
    done
    # The label alone: no image, so no partition of its own.
    stick a $GB2; table a 83 1:400
    mkfs.ext4 -q -F -L BKOBACKUP -E offset=1048576 "$T_/a.img" 300M
    plug a
    refused 3 "holds backups (/dev/${DEV}1)" a -- "$IMG"
    unplug a
    # Another computer's backup drive; this one isn't set up.
    guest 'absent /var/lib/backotter/config.json'
    mkdir -p "$T_/drive/backotter"; echo '{}' >"$T_/drive/backotter/store.json"
    stick a $GB2; photos a DRIVE; mcopy -s -i "$T_/a.img@@1M" "$T_/drive/backotter" ::/
    plug a
    refused 3 "holds backups (/dev/${DEV}1)" a -- "$IMG"
    unplug a
    stick a $GB2; mkfs.ext4 -q -F -L DRIVE -d "$T_/drive" "$T_/a.img"
    plug a
    guest "mkdir -p /media/anna/DRIVE && mount -o ro,noload /dev/$DEV /media/anna/DRIVE"
    refused 3 "holds backups (/" a -- "$IMG"
    guest "grep -q ' /media/anna/DRIVE ' /proc/mounts || fail 'the drive was unmounted'; umount /media/anna/DRIVE"
}
case_7() {
    root=$(guest root_disk)
    LIMIT=300 sw 3 -- --device "/dev/$root" "$IMG"
    said "/dev/$root (" "isn't on USB: this command never erases such a disk"
    guest 'tool cryptsetup'
    set_up
    u=$(cat /proc/sys/kernel/random/uuid)
    guest "drive_is $u"
    stick a $GB2; mkfs.ext4 -q -F -U "$u" "$T_/a.img"
    plug a
    refused 3 "is the backup drive of this computer: it is never erased here" a -- "$IMG"
    guest "mkdir -p /media/anna/B && mount -o ro,noload /dev/$DEV /media/anna/B"
    refused 3 "is the backup drive of this computer: it is never erased here" a -- "$IMG"
    guest "umount /media/anna/B"
    unplug a
    stick a $GB2
    plug a
    guest "echo pass >/root/k; cryptsetup luksFormat -q --pbkdf pbkdf2 --pbkdf-force-iterations 1000 /dev/$DEV /root/k && cryptsetup open -d /root/k /dev/$DEV swdrive &&
        mkfs.ext4 -q -U $u /dev/mapper/swdrive; settle"
    refused 3 "it is in use (/dev/$DEV is held by " a -- "$IMG"
    guest "cryptsetup close swdrive; settle"
    refused 3 "holds something that BackOtter can't look into (crypto_LUKS), and the backup drive isn't found: this may be it" a -- "$IMG"
}
case_8() {
    guest 'tool lvm lvm2; tool mdadm; tool cryptsetup'
    no() { guest "$2; settle; sync"; refused 3 "$3" a -- "$IMG"; guest "$4; settle"; unplug a; echo "== $1: refused"; }
    stick a $GB2; photos a; plug a
    no srv "mkdir -p /srv/x; mount -o ro /dev/${DEV}1 /srv/x" "it is in use (/dev/${DEV}1 is mounted at /srv/x)" "umount /srv/x"
    stick a $GB2; mkswap "$T_/a.img" >/dev/null 2>&1; plug a
    no swap "swapon /dev/$DEV" "it is in use (/dev/$DEV is swap in use)" "swapoff /dev/$DEV"
    stick a $GB2; plug a
    no lvm "pvcreate -qq -y /dev/$DEV && vgcreate -qq swvg /dev/$DEV && lvcreate -qq -y -L 64M -n x swvg" "it is in use (/dev/$DEV is held by " "vgchange -qq -an swvg"
    stick a $GB2; plug a
    no luks "echo pass >/root/k; cryptsetup luksFormat -q --pbkdf pbkdf2 --pbkdf-force-iterations 1000 /dev/$DEV /root/k; cryptsetup open -d /root/k /dev/$DEV swx" \
        "it is in use (/dev/$DEV is held by " "cryptsetup close swx"
    stick a $GB2; plug a
    # (Assembled again read-only: a running array writes to its disks by itself.)
    no md "mdadm -q --create /dev/md77 --run --force --level=1 --raid-devices=1 --metadata=1.2 /dev/$DEV && mdadm -q --stop /dev/md77 && sleep 1 &&
        mdadm -q --assemble --readonly /dev/md77 /dev/$DEV" "it is in use (/dev/$DEV is held by " "mdadm -q --stop /dev/md77"
    stick a 1000; plug a
    no small : "it is too small: the image needs 1." :
    stick a $GB2; plug a --read-only
    no read-only : "it is read-only: a stick may have a switch for that" :
    stick a $GB2; plug a --block 4096
    no sectors : "it has sectors of 4096 bytes, and the image needs 512" :
    stick a $GB2; photos a BOOTKEY; plug a
    no fstab "cp /etc/fstab /root/fstab; echo 'LABEL=BOOTKEY /mnt vfat noauto 0 0' >>/etc/fstab" "/etc/fstab names it, so this system may need it. If not, take that line out first" \
        "cat /root/fstab >/etc/fstab"
}
case_9() {
    stick a $GB2; stick b $GB2; photos b
    plug a --serial FIRST; a=$DEV
    plug b --serial SECOND; b=$DEV
    refused 2 "2 USB sticks are plugged in: " a b -- "$IMG"
    said "/dev/$a (" "/dev/$b (" "Take the others out, or name one: --device /dev/X"
    refused 2 "/dev/${b}1 is a partition: name its disk, /dev/$b" a b -- --device "/dev/${b}1" "$IMG"
    mark b
    sw 0 "${ERASE[@]}" -- --device "/dev/$a" "$IMG"
    said "This stick will be erased: /dev/$a ("; written
    unchanged b; is_image a
}
case_10() {
    stick a $GB2; photos a; plug a
    guest sync; mark a
    rc=0; "${SSH[@]}" -T root@127.0.0.1 "sh /root/sw-run.sh $IMG" </dev/null >"$LOGS/10.none.txt" 2>&1 || rc=$?
    [[ $rc == 2 ]] && grep -qF "it asks at a terminal, and there is none. No option skips the question" "$LOGS/10.none.txt" || fail "without a terminal: exit $rc"
    for answer in 'erase\n' '\n' ' ERASE\n'; do
        sw 3 "say:Type ERASE" "type:$answer" -- "$IMG"
        said "ERASE wasn't typed. Nothing was erased"
    done
    # (130 is its own end by the signal; the tool's exits and ssh's prove nothing.)
    sw 130 "say:Type ERASE" 'type:\3' -- "$IMG"
    said "SW-EXIT 130"
    unchanged a
}
case_11() {
    stick a $GB2; photos a; plug a
    guest 'mkdir -p /root/r && chmod 700 /root/r'
    i1=backotter-live-linux-$V1-amd64.img t1=backotter-backup-$V1-linux-amd64.tar
    for f in "$V1/latest.json" "$V1/latest.json.minisig" "$V1/$i1" "$V1/$t1"; do vm_put "$REL/$f" "/root/r/${f#*/}" 644; done
    guest "cd /root/r; cp $i1 packed.img.xz; printf x | dd of=$i1 bs=1 seek=40000000 conv=notrunc 2>/dev/null
        mkdir -p s; chmod 700 s"
    for f in latest.json latest.json.minisig; do vm_put "$RELEASES/stranger/$f" "/root/r/s/$f" 644; done
    refused 1 "$i1 isn't the released file (SHA-256 " a -- "/root/r/$i1"
    refused '1|3' "isn't signed with BackOtter's release keys" a -- --manifest /root/r/s/latest.json "$IMG"
    refused 3 "not a rescue image for this computer (linux, amd64)" a -- "/root/r/$t1"
    refused 3 "is packed: unpack it with xz -d" a -- /root/r/packed.img.xz
    arm=backotter-live-linux-$V1-arm64.img
    if [[ -f $REL/$V1/$arm ]]; then
        vm_put "$REL/$V1/$arm" "/root/r/$arm" 644
        refused 3 "not a rescue image for this computer (linux, amd64)" a -- "/root/r/$arm"
    else note "no arm64 image in these releases: only a .tar was refused by its kind"; fi
}
said_line() { grep '^bko-backup: ' "$OUT" | tail -n 1 | cut -c1-160; }

# cut_at NAME HOW MOMENT: `stick write` on NAME, cut by HOW (pull, int, kill or power) at MOMENT.
BALLAST=60      # MiB of the stick's own files: seconds to save and to put back
cut_at() {
    local n=$1 how=$2 when=$3 want steps=("${ERASE[@]}") s
    case $when in
        5) steps+=("wrote:$n:$((IB / 20))") ;;
        50) steps+=("wrote:$n:$((IB / 2))") ;;
        compare) steps+=("say:comparing: 30%") ;;
        # (All of the image, the zeros over its place and the disk's last MiB, and then 16 MiB of its files.)
        back) steps+=("wrote:$n:$((IB + (2 + 16) * 1048576))") ;;
        save) steps+=("read:$n:$((20 * 1048576))") ;;
    esac
    case $how in
        pull) steps+=("run:python3 -I '$TOOL' unplug '$SOCK' $n"); want=1 ;;
        int) steps+=('type:\3'); want=1 ;;
        kill) steps+=("run:sh $T_/kill9"); want=137 ;;
        power) steps+=("run:kill -KILL $(vm_qemu_below "$VM_PID")" end:); want=0 ;;
    esac
    case $how-$when in pull-back) want=5 ;; int-back) want=0 ;; esac
    sw "$want" "${steps[@]}" -- "$IMG"
    [[ $how != pull ]] || rm -f "$T_/plugged/$n"
    if [[ $how == power ]]; then
        rm -f "$T_"/plugged/*
        for _ in {1..30}; do kill -0 "$VM_PID" 2>/dev/null || break; sleep 1; done
        boot || fail "the guest doesn't start again"
    fi
    unplug "$n"
    s=$(tool state "$T_/$n.img" "$IMAGE")
    if [[ $s == other ]]; then
        unchanged "$n"
        guest 'absent $SAVED/erased'
        s=unchanged
    elif [[ $how-$when != int-back ]]; then guest '[ -e $SAVED/erased ] || fail "no saved copy"'
    fi
    case $when:$s in 5:zeros | 50:zeros | compare:zeros | back:image | save:unchanged) ;; *) fail "after the cut the stick is: $s" ;; esac
    note "after the cut: $s"
}
# moment HOW WHEN: cut, the right words, and once more.
moment() {
    local how=$1 when=$2
    ours a $GB2 $ID1 $BALLAST; mark a
    plug a --speed $SLOW
    cut_at a "$how" "$when"
    case $how-$when in
        pull-back) said "The image is on the stick, but its earlier settings aren't back: " "Run the same command again." ;;
        pull-compare) said "The stick is erased and doesn't start a computer. Run the same command again." "Its own files are saved in /var/lib/backotter/stick-saved" ;;
        pull-*) said "the stick couldn't be written near byte " "If you pulled it out, plug it in again." "The stick is erased and doesn't start a computer." \
            "Its own files are saved in /var/lib/backotter/stick-saved, and that run puts them back." ;;
        int-save) said "stopped. Nothing was erased" ;;
        int-back) written; all_back a $ID1; no_copy_left; return ;;
        int-*) said "stopped. The stick is erased and doesn't start a computer. Run the same command again." "Its own files are saved in " ;;
    esac
    again a $ID1
}
# again NAME ID: plugged in again, the same command makes it good.
again() {
    plug "$1"
    sw 0 "${ERASE[@]}" -- "$IMG"
    if grep -qF "The files saved on " "$OUT"; then note "the second run took the saved files"; else note "the second run saved the stick's own files again"; fi
    written; said "The stick's settings and the records of 2 computers are back on it."
    all_back "$1" "$2"; no_copy_left
}
case_14() {
    ours a $GB2 $ID1 $BALLAST; mark a
    plug a --speed $SLOW
    cut_at a power 50
    again a $ID1
}
case_15() {
    set_up
    stick a $GB2; photos a; plug a
    guest 'hold_backup'
    mark a
    refused 4 "" a -- "$IMG"; note "during a backup: $(said_line)"
    guest 'let_go'
    guest sync; mark a
    sw 3 "say:Type ERASE" "run:sh $T_/second" 'type:no\n' -- "$IMG"
    note "a second one: $(grep '^bko-backup: ' "$T_/second.out" | tail -n 1 | cut -c1-160)"
    grep -q '^SW-EXIT 4$' "$T_/second.out" || fail "the second stick write: $(tail -n 2 "$T_/second.out")"
    unchanged a
}
case_16() {
    guest 'tool curl'
    : >"$T_/port"
    python3 -I "$HERE/release-server.py" "$RELEASES/site" --log "$LOGS/server.log" >"$T_/port" 2>"$LOGS/server.err" &
    echo $! >"$T_/server.pid"
    for _ in {1..100}; do port=$(grep -oE '[0-9]+' "$T_/port" | head -n 1) || true; [[ -z $port ]] || break; sleep 0.1; done
    [[ -n $port ]] || fail "the server doesn't start"
    stick a $GB2; plug a
    RUNS="BACKOTTER_BASE=http://10.0.2.2:$port/release \$(cat /root/sw-folder)/backotter-get" \
        sw 0 "say:Write it to a USB stick now?" 'type:y\n' "${ERASE[@]}" -- image
    written; is_image a
}
case_17() {
    ours a $GB2 $ID1 8; mark a
    ours b $GB2 $ID2 8
    plug a --speed $SLOW
    cut_at a int 50
    plug b
    refused 3 "are still saved in /var/lib/backotter/stick-saved, and /dev/$DEV (" b -- "$IMG"
    said "the files of a stick (" " has other files of its own. To put the saved ones on a stick, use an empty one, or clear this one, which loses what is on it: wipefs -a /dev/${DEV}3 /dev/$DEV." \
        "If you don't need them, move that folder away"
    unplug b
    again a $ID1
}
case_18() {
    stick a $GB2; photos a; stick b $GB2; photos b
    plug a; a=$DEV
    guest sync; mark a b
    : >"$T_/plugged/b"
    sw 3 "say:Type ERASE" "run:python3 -I '$TOOL' unplug '$SOCK' a && python3 -I '$TOOL' plug '$SOCK' b '$T_/b.img'" sleep:8 'type:ERASE\n' -- "$IMG"
    rm "$T_/plugged/a"
    said "another disk, or changed, since the question. Nothing was erased"
    b=$(guest usb_disks)
    [[ $b == "$a" ]] || fail "the new stick is /dev/$b, the old one was /dev/$a: this proves nothing"
    unchanged a b
}
case_19() {
    # typed_it: the command that it says to type, typed.
    typed_it() { cmd=$(grep -oE 'wipefs -a [^.]*' "$OUT" | tail -n 1 | sed 's/ *$//') || true; [[ -n $cmd ]] || fail "no command in $OUT"; guest "$cmd; settle"; echo "== typed: $cmd"; }
    ours a $GB2 $ID1 1; part3
    dd if=/dev/zero of="$T_/a.img" bs=512 seek=$((P3 / 512)) count=1 conv=notrunc status=none
    plug a
    refused 3 "is a BackOtter stick, but its settings (/dev/${DEV}3) can't be read: " a -- "$IMG"
    said "Try bko-backup stick repair"; typed_it
    sw 0 "${ERASE[@]}" -- "$IMG"
    written; is_image a
    stick a $GB2; photos a BACKOTTER; mcopy -s -i "$T_/a.img@@1M" "$T_/shipped/backotter" ::/
    plug a
    refused 3 "has BackOtter settings (/dev/${DEV}1), but isn't a Linux rescue stick that can be read here" a -- "$IMG"
    typed_it
    sw 0 "${ERASE[@]}" -- "$IMG"
    written; is_image a
}
case_20() {
    guest 'mkdir -p /root/v1 && chmod 700 /root/v1'
    i1=backotter-live-linux-$V1-amd64.img
    for f in latest.json latest.json.minisig "$i1"; do vm_put "$REL/$V1/$f" "/root/v1/$f" 644; done
    stick a $GB2; plug a
    sw 5 "${ERASE[@]}" -- "/root/v1/$i1"
    said "The image is on the stick, and compared, but this computer doesn't see it as a BackOtter stick: "
    unplug a
    cmp -n "$(stat -Lc %s "$REL/$V1/$i1")" "$T_/a.img" "$REL/$V1/$i1" || fail "the stick isn't that image"
}
case_21() {
    stick a $GB2; photos a
    plug a --fixed --serial HARD1
    guest "[ \"\$(cat /sys/block/$DEV/removable)\" = 0 ] || fail '$DEV calls itself removable: this proves nothing'"
    refused 2 "no USB stick was found, but these USB disks: /dev/$DEV (" a -- "$IMG"
    said "serial HARD1). To erase one, name it: --device /dev/X"
    sw 0 "${ERASE[@]}" -- --device "/dev/$DEV" "$IMG"
    said "This stick will be erased: /dev/$DEV ("
    written; is_image a
}
# automounted BYTES_A_SECOND: a stick written while the automounter runs.  Before it, a control run: the
# image by dd, with no lock, must be mounted by it; else this proves nothing.
automounted() {
    guest automounter
    stick c $GB2; plug c
    guest "dd if='$IMG' of=/dev/$DEV bs=4M conv=fsync 2>/dev/null; blockdev --rereadpt /dev/$DEV
        i=0; until grep -q ' /dev/$DEV' /root/sw-mounted || [ \$i -ge 60 ]; do sleep 1; i=\$((i + 1)); done; sleep 5; settle
        echo '--- control'; cat /root/sw-mounted"
    guest "grep -q ' /dev/$DEV' /root/sw-mounted || { head -n 60 /root/sw-monitor; fail 'the automounter mounted nothing after dd: this proves nothing'; }
        close \"/dev/$DEV\""
    unplug c; rm "$T_/c.img"
    note "the control was mounted"
    stick a $GB2; photos a; plug a --speed "$1"
    guest 'sleep 5; cat /root/sw-mounted'
    guest "grep -q ' /dev/${DEV}1 ' /root/sw-mounted || fail 'the automounter did not take the FAT stick'"
    LIMIT=3600 sw 0 "say:Type ERASE" "run:sh $T_/automark" 'type:ERASE\n' -- "$IMG"
    written
    guest "sleep 5; cat /root/sw-mounted; end=\$(cat /root/sw-end)
        sed '1,/^mark/d' /root/sw-mounted | while read -r t rest; do [ \"\$t\" -ge \"\$end\" ] || echo \"\$t \$rest\"; done >/root/sw-early
        [ ! -s /root/sw-early ] || fail \"mounted during the write: \$(cat /root/sw-early)\""
    guest 'echo "$(($(cat /root/sw-end) - $(sed -n "s/^mark //p" /root/sw-mounted)))"' >"$T_/took"
    note "from ERASE to its end: $(cat "$T_/took") s"
    guest 'kill $(cat /root/sw-auto) || fail "the automounter had ended: this proves nothing"; close "/dev/$(usb_disks)"'
    is_image a
}
case_auto() { automounted $SLOW; }
case_long() { automounted 4000000; [[ $(cat "$T_/took") -gt 600 ]] || fail "it took only $(cat "$T_/took") s"; }

# set_up: this computer is set up, with a checked backup.  Later cases put it away again.
set_up() {
    guest 'if [ -e /root/sw-config.json ]; then mv /root/sw-config.json /var/lib/backotter/config.json; exit 0; fi
[ ! -e /var/lib/backotter/config.json ] || exit 0
if [ -d /run/systemd/system ] && command -v apt-get >/dev/null; then    # (a backup waits for these)
    systemctl stop apt-daily.timer apt-daily-upgrade.timer; i=0
    while systemctl show -p ActiveState --value apt-daily.service apt-daily-upgrade.service | grep -q -e "^activ" -e "^deactiv"; do
        i=$((i + 1)); [ $i -lt 900 ] || fail "apt daily doesn'"'"'t end"; sleep 1
    done
fi
d=
for n in /sys/block/*; do
    n=${n##*/}; [ "$(cat "/sys/block/$n/size")" = 25165824 ] && [ -z "$(blkid "/dev/$n" 2>/dev/null)" ] && d=/dev/$n
done
[ -n "$d" ] || fail "no blank 12 GiB disk"
u=$(cat /proc/sys/kernel/random/uuid)
mkfs.ext4 -q -F -L bkotarget -U "$u" "$d" || fail "no ext4 on it"; settle; sleep 2
umask 077; head -c 24 /dev/urandom | base64 >/root/pw
printf "{\"format\": \"bko-backup-answers\", \"schema\": 1, \"target\": {\"kind\": \"local\", \"uuid\": \"%s\"}, \"password_file\": \"/root/pw\", \"keyboard\": {\"layout\": \"us\"}, \"recovery_key\": false}\n" "$u" >/root/answers.json
"$F/bko-backup" setup --answers /root/answers.json || fail "setup failed"
systemctl stop bko-backup.timer 2>/dev/null
"$F/bko-backup" run --no-stick || fail "the backup failed"'
}

# --- the guest ----------------------------------------------------------------
mkdir "$T_/plugged" "$T_/bin"
SOCK=$T_/qmp
# (addr: near the end of the bus, whose last places vm-run may use, so that the guest's own devices keep their places.)
echo "-qmp unix:$SOCK,server=on,wait=off -device qemu-xhci,id=usb,addr=0x1c" >"$T_/usb.opt"
# The guest's folder, with an overlay for its disk: after a power cut the same disk starts again.
GWORK=$T_/work G=$T_/work/vms/$GUEST
mkdir -p "$G"
for f in id_ed25519 vm-run-options console-passphrase uefi-vars.fd; do [[ ! -e $GDIR/$f ]] || cp -p "$GDIR/$f" "$G/"; done
qemu-img create -q -f qcow2 -b "$(realpath "$GDIR/$GUEST.qcow2")" -F qcow2 "$G/$GUEST.qcow2" || die "no overlay"
qemu-img create -q -f qcow2 "$T_/target.qcow2" 12G || die "no target disk"
# shellcheck source=vm-lib.sh
. "$HERE/vm-lib.sh"
for VPORT in 2720 2721 2722 2723 2724 2725 2726 2727 2728 2729 ""; do
    [[ -n $VPORT ]] || die "no free port of 2720-2729"
    # (The lock, held to the end: a run beside this one may not listen on its port yet.)
    exec 9>>"/run/lock/stick-check.$VPORT" || die "no lock in /run/lock"
    ! flock -n 9 || [[ -n $(ss -Hltn "sport = :$VPORT" 2>/dev/null) ]] || break
done
BOOTS=0
boot() {
    local rc=0
    BOOTS=$((BOOTS + 1))
    # (vm-lib.sh finds the guest by WORK; the lock's file stays this script's.)
    WORK=$GWORK vm_boot "$GUEST" "$VPORT" "$LOGS/boot$BOOTS" --disk "$T_/target.qcow2" --qemu-options "$T_/usb.opt" 2>"$LOGS/boot$BOOTS.err" 9>&- || rc=1
    echo "$VM_PID" >"$T_/vm.pid"
    return $rc
}
say "stick-write-check $RUN: $V2 on $GUEST, $(uname -n), $(date -u +%FT%TZ): ${CASES[*]}"
boot || { bad "$GUEST boots: $(tail -n 2 "$LOGS/boot1.err" | tr '\n' ' ')"; end; }
SSH=(ssh -o LogLevel=ERROR -i "$VM_KEY" -p "$VPORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ServerAliveInterval=30)

cat >"$T_/sw-lib.sh" <<'EOL'
PATH=$PATH:/usr/sbin:/sbin
F=$(cat /root/sw-folder 2>/dev/null) SAVED=/var/lib/backotter/stick-saved
fail() { echo "$*"; exit 1; }
absent() { for f; do [ ! -e "$f" ] || fail "$f is there"; done; }
usb_disks() { for b in /sys/block/sd*; do case $(readlink -f "$b") in */usb*) [ "$(cat "$b/size")" = 0 ] || echo "${b##*/}" ;; esac; done; }
settle() { if command -v udevadm >/dev/null; then udevadm settle; fi; sleep 1; }
# root_disk: the disk under /, also through a mapping.
root_disk() {
    d=$(readlink -f "$(sed -n 's|^\(/dev/[^ ]*\) / .*|\1|p' /proc/mounts | head -n 1)"); d=${d##*/}
    while [ -n "$(ls "/sys/class/block/$d/slaves" 2>/dev/null)" ]; do d=$(ls "/sys/class/block/$d/slaves" | head -n 1); done
    [ ! -e "/sys/class/block/$d/partition" ] || { d=$(readlink -f "/sys/class/block/$d/.."); d=${d##*/}; }
    echo "$d"
}
# close PATTERN: unmounts what /proc/mounts names so (by its device: a place may have a space in it).
close() { for m in $(grep "^$1" /proc/mounts | sed 's/ .*//'); do umount "$m" || umount -l "$m"; done; }
# desktop PART: a FAT, mounted as a desktop does it; says where.
desktop() {
    for i in 1 2 3 4 5 6 7 8 9 10; do [ ! -b "/dev/$1" ] || break; sleep 1; done
    if command -v udisksctl >/dev/null; then udisksctl mount -b "/dev/$1" >/dev/null || fail "udisksctl doesn't mount $1"
    else mkdir -p /media/anna/PHOTOS; mount -t vfat "/dev/$1" /media/anna/PHOTOS || fail "$1 can't be mounted"; fi
    sed -n "s|^/dev/$1 \([^ ]*\) .*|\1|p" /proc/mounts | head -n 1
}
# tool PROGRAM [PACKAGE]: put into this throwaway copy where it is missing.
tool() {
    ! command -v "$1" >/dev/null || return 0
    if command -v apt-get >/dev/null; then
        grep -rqs -e '^deb ' -e '^URIs:' /etc/apt/sources.list /etc/apt/sources.list.d ||
            echo "deb http://deb.debian.org/debian $(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release) main" >/etc/apt/sources.list.d/sw.list
        { apt-get -q update && DEBIAN_FRONTEND=noninteractive apt-get -qy install "${2:-$1}"; } >/root/sw-apt.log 2>&1 || tail -n 3 /root/sw-apt.log
    fi
    command -v "$1" >/dev/null || fail "no $1 here, and it can't be installed"
    echo "${2:-$1}" >>/root/sw-installed
}
pid_of() { for q in /proc/[0-9]*; do case "$(tr '\0' ' ' 2>/dev/null <"$q/cmdline")" in *"$1"*"${2-}"*) echo "${q#/proc/}"; return 0 ;; esac; done; return 1; }
# stick_write: the process id of `stick write` itself, not of a shell or sudo around it.
stick_write() { pid_of "$F/bko-backup stick write "; }
# drive_is UUID: the settings name that drive.
drive_is() {
    [ -e /root/sw-real.json ] || cp -p /var/lib/backotter/config.json /root/sw-real.json
    u=$(sed -n 's/.*"uuid": "\([^"]*\)".*/\1/p' /root/answers.json)
    sed "s/$u/$1/g" /root/sw-real.json >/root/sw-new.json; ! cmp -s /root/sw-real.json /root/sw-new.json || fail "config.json doesn't name $u"
    cat /root/sw-new.json >/var/lib/backotter/config.json
}
hold_backup() {
    head -c 402653184 /dev/urandom >/root/ballast; sync
    "$F/bko-backup" run --no-stick >/root/sw-backup 2>&1 </dev/null &
    i=0
    until q=$(pid_of " --password-file /var/lib/backotter/password") && tr '\0' ' ' <"/proc/$q/cmdline" | grep -q ' backup '; do
        i=$((i + 1)); [ $i -lt 3000 ] || fail "no backup seen"; sleep 0.1
    done
    kill -STOP "$q"; echo "$q" >/root/sw-held
}
let_go() {
    kill -CONT "$(cat /root/sw-held)"
    i=0; while pid_of "$F/bko-backup run" >/dev/null; do i=$((i + 1)); [ $i -lt 3000 ] || fail "the backup doesn't end"; sleep 0.2; done
    rm -f /root/ballast /root/sw-held
}
# automounter: mounts each new file system as soon as udisks tells of it, as a desktop does.  Its notes: SECONDS DEVICE PLACE.
automounter() {
    udisksctl status >/dev/null || fail "no udisks here"
    : >/root/sw-mounted
    cat >/root/sw-auto.sh <<'EOA'
echo $$ >/root/sw-auto
mkfifo /root/sw-pipe 2>/dev/null
udisksctl monitor >/root/sw-pipe &
trap 'kill $!; exit' TERM
while read -r line; do
    echo "$line" >>/root/sw-monitor
    case $line in
        *block_devices/*) d=${line##*block_devices/}; d=${d%%[!a-z0-9]*}; case $line in *Added*) ;; *) continue ;; esac ;;
        # (Not at any change: an unmount is one too, and no desktop mounts again after it.)
        *IdUsage:*filesystem*) ;;
        *) continue ;;
    esac
    case $d in sd*) ;; *) continue ;; esac
    ! grep -q "^/dev/$d " /proc/mounts || continue
    r=$(udisksctl mount --no-user-interaction -b "/dev/$d" 2>&1) && echo "$(date +%s) /dev/$d $r" >>/root/sw-mounted
done </root/sw-pipe
EOA
    setsid sh /root/sw-auto.sh >/dev/null 2>&1 </dev/null &
    sleep 2
}
# clean: after a case, whatever became of it.
clean() {
    [ ! -e /root/sw-held ] || kill -CONT "$(cat /root/sw-held)"
    for f in /root/sw-auto /root/sw-holder; do [ ! -e $f ] || kill "$(cat $f)" 2>/dev/null; rm -f $f; done
    ! p=$(stick_write) || kill -KILL "$p"
    close '/dev/[^ ]* /media/'; close '/dev/[^ ]* /run/media/'
    rm -rf $SAVED $SAVED.part /root/r /root/v1
    [ ! -e /root/sw-real.json ] || mv /root/sw-real.json /var/lib/backotter/config.json
    [ ! -e /var/lib/backotter/config.json ] || mv /var/lib/backotter/config.json /root/sw-config.json
    [ ! -s /root/sw-installed ] || { sort -u /root/sw-installed; rm /root/sw-installed; }
}
EOL
cat >"$T_/sw-run.sh" <<'EOL'
. /root/sw-lib.sh
trap : INT      # (the program gets it; this shell goes on)
"$F/bko-backup" stick write "$@"
s=$?; date +%s >/root/sw-end; echo "SW-EXIT $s"; exit $s
EOL
{
    printf '#!/bin/sh\nexec '; printf '%q ' "${SSH[@]}" root@127.0.0.1
    printf '%q\n' '. /root/sw-lib.sh; kill -KILL $(stick_write)'
} >"$T_/kill9"
{
    printf '#!/bin/sh\n'; printf '%q ' "${SSH[@]}" -tt root@127.0.0.1 "echo mark \$(date +%s) >>/root/sw-mounted"; echo "</dev/null"
} >"$T_/automark"

# (Subshells: an `exit` in them ends only them.)
(
    v=$T_/bundle; mkdir "$v" && tar -C "$v" --strip-components=1 -xf "$REL/$V2/backotter-backup-$V2-linux-amd64.tar" &&
    vm_put "$T_/sw-lib.sh" /root/sw-lib.sh 644 && vm_put "$T_/sw-run.sh" /root/sw-run.sh 644 && guest 'mkdir -p /root/sw-new/linux-amd64' &&
    vm_put "$v/SHA256SUMS" /root/sw-new/SHA256SUMS 644 &&
    for f in "$v"/linux-amd64/*; do vm_put "$f" "/root/sw-new/linux-amd64/${f##*/}" || exit 1; done
    guest '/root/sw-new/linux-amd64/bko-backup install && rm -r /root/sw-new && echo /usr/local/lib/backotter >/root/sw-folder'
) >"$LOGS/install.log" 2>&1 || { bad "BackOtter $V2 is installed on $GUEST: $(tail -n 3 "$LOGS/install.log" | tr '\n' ' ')"; end; }
IMG=/var/cache/backotter/images/$V2/${IMAGE##*/}
(
    guest "umask 077; mkdir -p '${IMG%/*}'" &&
    for f in "$IMAGE" "$REL/$V2/latest.json" "$REL/$V2/latest.json.minisig"; do vm_put "$f" "${IMG%/*}/${f##*/}" 644 || exit 1; done
) >>"$LOGS/install.log" 2>&1 || { bad "the image is in the guest: $(tail -n 3 "$LOGS/install.log" | tr '\n' ' ')"; end; }
ok "$GUEST starts, with BackOtter $V2 and its image ($(guest 'uname -r' 2>/dev/null))"
{
    printf '#!/bin/sh\n'; printf '%q ' "${SSH[@]}" -tt root@127.0.0.1 "sh /root/sw-run.sh $IMG"; printf '%s\n' "</dev/null 2>&1 | tr -d '\\r' >$T_/second.out; exit 0"
} >"$T_/second"

for CASE in "${CASES[@]}"; do
    rm -f "$T_/why" "$T_/notes"; began=$SECONDS
    case $CASE in
        12-*) work="moment pull ${CASE#12-}" ;;
        13-int-*) work="moment int ${CASE#13-int-}" ;;
        13-kill-*) work="moment kill ${CASE#13-kill-}" ;;
        *) work=case_$CASE ;;
    esac
    # (Not in an `if` or before `||`: bash would drop the errexit in it.)
    ( set -e; $work ) >"$LOGS/$CASE.log" 2>&1 9>&-
    rc=$?
    read -r VM_PID <"$T_/vm.pid"
    end_server
    {
        for f in "$T_"/plugged/*; do [[ ! -e $f ]] || unplug "${f##*/}"; done; rm -f "$T_"/plugged/*
        [[ $rc == 0 ]] || guest 'dmesg | tail -n 60' >"$LOGS/$CASE.dmesg"
        guest clean | sed 's/^/INSTALLED /'
    } >>"$LOGS/$CASE.log" 2>&1
    tools=$(sed -n 's/^INSTALLED //p' "$LOGS/$CASE.log" | tr '\n' ' ')
    [[ -z $tools ]] || echo "installed for this test: $tools" >>"$T_/notes"
    extra=$(sed 's/.*/(&)/' "$T_/notes" 2>/dev/null | tr '\n' ' ')
    if [[ $rc == 0 ]]; then ok "$CASE. ${WHAT[$CASE]} ${extra}[$((SECONDS - began)) s]"
    else bad "$CASE. ${WHAT[$CASE]}: $(cat "$T_/why" 2>/dev/null || grep -v -e "^+ guest" -e "^INSTALLED" "$LOGS/$CASE.log" | tail -n 3 | tr '\n' ' ' | cut -c1-600) $extra"; fi
    rm -rf "$T_"/{a,b,c}.img "$T_"/own-* "$T_"/{got,want,drive}
    if ! T=30 vm_ssh true 2>/dev/null; then
        say "note  $GUEST doesn't answer after case $CASE: started again"
        vm_halt; rm -f "$T_"/plugged/*
        boot || { bad "$GUEST starts again"; end; }
    fi
done
vm_halt; echo >"$T_/vm.pid"

# --- a written stick starts a computer ----------------------------------------
if [[ -e $T_/boots.img ]]; then
    rm -rf "$GWORK" "$T_/target.qcow2"
    # boot-test.py with one check more, for this stick only (an image as built has no computers):
    # bko-holt accepts the stick, and this computer's record on it.
    cat >"$T_/boots.py" <<'EOP'
import importlib.util, sys
path, install_id = sys.argv[1:3]
spec = importlib.util.spec_from_file_location("boot_test", path)
b = sys.modules["boot_test"] = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)
usual = b.check_script
b.check_script = lambda *a, **k: usual(*a, **k) + r"""check written-stick 'bko-holt stick --json >/run/bko-written.json; r=$?; o=$(python3 -c "import json; d = json.load(open(\"/run/bko-written.json\")); print(d[\"config\"][\"state\"], d.get(\"config_from\"), \" \".join(\"%s,%s\" % (x[\"state\"], x[\"install_id\"]) for x in d[\"machines\"]))"); echo "exit $r: $o"; test $r = 0 && test "$o" = "ok stick ok,@ID@"'
""".replace("@ID@", install_id)
sys.argv = [path] + sys.argv[3:]
sys.exit(b.main())
EOP
    for m in uefi bios; do
        rc=0; python3 -B "$T_/boots.py" "$HERE/../stick/boot-test.py" "$(cat "$T_/boots.id")" "$T_/boots.img" $m --log "$LOGS/boots-$m.serial.log" >"$LOGS/boots-$m.log" 2>&1 9>&- || rc=$?
        [[ $rc != 0 ]] || grep -aq '^ *ok  *written-stick ' "$LOGS/boots-$m.log" || rc="0, but bko-holt stick wasn't asked"
        if [[ $rc == 0 ]]; then ok "5. the stick starts a computer by $m, passes the image's own checks, and bko-holt accepts it with this computer's record"
        else bad "5. the stick starts a computer by $m: exit $rc: $(grep -a FAIL "$LOGS/boots-$m.log" | head -n 4 | tr '\n' ' ' | cut -c1-600)"; fi
    done
fi
end
