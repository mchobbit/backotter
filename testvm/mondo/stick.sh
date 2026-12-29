#!/usr/bin/env bash
# One whole restore of a saved Mondo backup in the real Linux rescue image, booted in
# QEMU: what cell.sh does in the test rescuer (docs/design/mondo-testing.md, "Tier 3").
#
#   WEAR_TAG=mondo:RUN:NAME cmp-run.sh --reserve D M stick.sh NAME --image FILE --iso DIR --src FILE --out DIR [OPTION...]
#
# Runs on a test host, not as root, from a copy of the work tree.  It works in
# /mnt/bko-ram/mondo-stick-NAME and leaves its records in OUT/NAME: report.txt first, then
# result.json, comparison.txt and what each step said.  Its last line is the result.
#
#   --image FILE    a --test image (backotter-live-linux-dev.*-amd64.img).  It is only
#                   read: the machine runs on an overlay
#   --iso DIR       the backup: DIR/*.iso
#   --bin DIR       bko-mondo and bko-holt, both static.  Not with IMAGE_ONLY=1
#   --image-holt    the image's own bko-holt, and only bko-mondo from --bin
#   --pack FILE     bzip2 or lzop: the program by that name, or its .deb.  May be repeated.
#                   Only for an image that lacks it: bko-mondo takes the image's own first,
#                   and that another one was handed in then ends the run as TOOLS
#   --uefi          UEFI with Secure Boot, for a backup of such a machine.  Else BIOS
#   --toram         the menu's entry that runs from RAM
#   --guided        the restore is bko-stick-mondo's: guided.py sits at the machine's console
#                   and types the answers.  Only with IMAGE_ONLY=1, since that command runs the
#                   image's own programs.  All before and after it is the same.  Besides: nothing
#                   is written to any disk before the word ERASE, and the calls that write
#                   are those of the page that rescuer.sh follows
#   --new-room TEXT with --guided: a larger disk's new room goes to the entry with TEXT, else it
#                   stays unused
#   --size GIB      the blank disk's size (16).  One disk, the layout's vda
#   --memory MIB    of the machine with the image (4096)
#   --port N        for SSH (3895)
#   --src FILE      fsmeta.py's record of the source's files, .json or .json.gz
#   --volumes FILE  volumes.py's record of the source, .json.gz: needed for a btrfs.  A layout
#                   with one is HARNESS without it, before a disk is written.  With it the
#                   machine has one more blank disk, which is written to only after the restore:
#                   what btrfs had packed on the source and has not on the restored disk is
#                   written there anew, on the same kernel (repack.py)
#   --changed FILE  the paths that changed on the source since the backup began, NUL after
#                   each (cell.sh's src-changed).  Without it the files are judged more strictly
#   --truth FILE    what blkid, sfdisk and the like said on the source
#   --key FILE      the key that logs in on the source.  Without one the restored system
#                   is judged by its console alone, up to its login prompt, and FILE of
#                   --truth isn't looked at
#   --rescuer DIR   the test rescuers (/bkoscratch/holttest1d/rescuer), of which one is
#                   started first, to be asked for its programs; "none" leaves that out
#   IMAGE_ONLY=1    hands in no program at all, only the test's own scripts.  The image's
#                   bko-mondo and bko-holt have to be those of its record, from one commit
#                   (/usr/lib/backotter/holt-mondo), or the run ends as TOOLS
#   KEEP=MIB        after a failure the restored disk is kept in OUT/NAME/state if it
#                   has less (5000)
#
# Two disks beside the blank one must be the same afterwards, by their SHA-256: the one
# with the backup, and one that has nothing to do with any of this.  Both can be written
# to, and their ext4 says that its journal needs a replay: a mount that does so changes them.
#
# The results: PASS, and what could not be checked, if anything; COMPARE, it runs and
# something differs; or where it stopped: HARNESS, IMAGE (didn't start), TOOLS (a program
# is missing, or another ran), MEDIA, REFUSED or LAYOUT, ROOM, LOAD, UNPACK, BOOT, DISKS
# (another disk was changed).  A TERM or Ctrl-C to it ends a step over ssh at once, and a
# step on the host once that is done; then it cleans up, as after any HARNESS.
# shellcheck disable=SC2015  # A && B || fail: fail ends it
set -u
usage() { sed -n '2,/^# shellcheck/s/^# \{0,1\}//p' "$0" | grep -v '^shellcheck' >&2; exit 2; }
N=${1:-}; [[ $N =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || usage; shift
HERE=$(cd "$(dirname "$0")" && pwd) T=$(cd "$(dirname "$0")/.." && pwd) W=$HOME/backotter-work
img="" iso="" bin="" guided="" room="" out="" src="" volumes="" changed="" truth="" gkey="" fw=() boot=stick size=16 mem=4096 packs=() ownholt="" resc=/bkoscratch/holttest1d/rescuer
export SSH_PORT=3895 LC_ALL=C.UTF-8
while (($#)); do
    case $1 in
    --image-holt) ownholt=yes; shift; continue ;;
    --uefi) fw=(--uefi); shift; continue ;;
    --toram) boot=toram; shift; continue ;;
    --guided) guided=yes; shift; continue ;;
    esac
    [[ $# -ge 2 ]] || usage
    case $1 in
    --image) img=$2 ;; --iso) iso=$2 ;; --bin) bin=$2 ;; --out) out=$2 ;; --pack) packs+=("$2") ;;
    --new-room) room=$2 ;;
    --size) size=$2 ;; --memory) mem=$2 ;; --port) SSH_PORT=$2 ;;
    --src) src=$2 ;; --volumes) volumes=$2 ;; --changed) changed=$2 ;; --truth) truth=$2 ;; --key) gkey=$2 ;; --rescuer) resc=$2 ;;
    *) usage ;;
    esac
    shift 2
done
R=/mnt/bko-ram/mondo-stick-$N O=$out/$N t0=$SECONDS
export TMPDIR=$R
bad() { echo "stick.sh: $*" >&2; exit 2; }
[[ -n $out && -f $img && -d $iso && -n $src ]] || bad "--image, --iso, --src and --out are needed"
compgen -G "$iso/*.iso" > /dev/null || bad "no ISO file in $iso"
[[ $size =~ ^[0-9]+$ && $mem =~ ^[0-9]+$ && $SSH_PORT =~ ^[0-9]+$ ]] || bad "--size, --memory and --port are numbers"
for f in "$src" "$volumes" "$changed" "$truth" "$gkey" "${packs[@]}"; do [[ -z $f || -f $f ]] || bad "no file $f"; done
[[ -z $volumes ]] || gzip -t < "$volumes" || bad "$volumes isn't volumes.py's .json.gz"
if [[ ${IMAGE_ONLY:-} == 1 ]]; then
    [[ -z $bin && ${#packs[@]} == 0 && -z $ownholt ]] || bad "IMAGE_ONLY=1 goes with no --bin, --pack or --image-holt"
else
    [[ -x $bin/bko-mondo && ( -n $ownholt || -x $bin/bko-holt ) ]] || bad "--bin DIR has to have bko-mondo and bko-holt"
fi
[[ -z $guided || ${IMAGE_ONLY:-} == 1 ]] || bad "--guided needs IMAGE_ONLY=1"
[[ -z $room || -n $guided ]] || bad "--new-room goes with --guided"
[[ ! -e $O ]] || bad "$O is there already"
mkdir "$R" || exit 1
mkdir -p "$O" || { rmdir "$R"; exit 1; }

stage=HARNESS vm="" key="" result="" error="" sums="" child="" unchecked=""
exec < /dev/null        # ssh reads it
say() { echo "$((SECONDS - t0)) s: $*" | tee -a "$O/times.txt"; }
took() { printf '%s\t%s\n' "$1" "$2" >> "$O/took.tsv"; }    # NAME SECONDS
fail() { [[ -n $result ]] || { result=$1 error=$2; say "$1: $2"; }; exit 1; }
# CMD, waited for so that a signal ends the wait: bash runs a trap only between commands.
back() { local rc; "$@" <&0 & child=$!; wait "$child"; rc=$?; child=""; return $rc; }
on() { back timeout "${TMO:-120}" ssh -q -i "$key" -p "$SSH_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
alive() { [[ -n $vm ]] && kill -0 "$vm" 2>/dev/null; }

# start NAME CMD...: a machine; its own words go to NAME-vm-run.log.
start() {
    local log=$1; shift
    ! ss -ltnH | grep -q "127.0.0.1:$SSH_PORT " || fail HARNESS "port $SSH_PORT is in use"
    "$@" < /dev/null > "$O/$log-vm-run.log" 2>&1 &
    vm=$!
}
# answers NAME STAGE: until it lets KEY log in.
answers() {
    local s=$SECONDS i
    for ((i = 0; i < 300; i++)); do
        if TMO=8 on true; then alive || break; took "start: $1" $((SECONDS - s)); return; fi
        alive || break
        ! grep -q '^img-boot: .*FAIL' "$O/$1-vm-run.log" || break
        sleep 2
    done
    fail "$2" "$1 doesn't answer on SSH: $(grep -a . "$O/$1-vm-run.log" | tail -n 1 | cut -c1-200)"
}
down() {
    local i
    alive || { vm=""; return; }
    [[ -z $key ]] || TMO=20 on 'sync; nohup sh -c "sleep 1; poweroff" > /dev/null 2>&1 &'
    for ((i = 0; i < 150; i++)); do alive && [[ -n $key ]] || break; sleep 1; done
    # (TERM goes to vm-run, or by img-boot.py to it, and from there to its QEMU.)
    ! alive || { [[ -z $key ]] || say "it doesn't switch off, and is killed"; kill "$vm" 2>/dev/null; }
    wait "$vm" 2>/dev/null; vm=""
}
sum() { sha256sum < "$1" | cut -d' ' -f1; }
# Once the image's machine is off: is every other disk as it was?
others() {
    local n was now bad=""
    [[ -n $sums ]] || return 0
    sums=""
    while read -r was n; do
        case $n in image) now=$(sum "$img") ;; *) now=$(sum "$R/$n.img") ;; esac
        printf '%s\t%s\t%s\t%s\n' "$n" "$([[ $was == "$now" ]] && echo unchanged || echo CHANGED)" "$was" "$now" | tee -a "$O/other-disks.tsv" | grep -q unchanged || bad+=" $n"
    done < "$O/disks.sha256"
    [[ -z $bad ]]
}
# shellcheck disable=SC2329  # the trap's
finish() {
    local s="" n
    trap : INT TERM         # once is enough: a second one doesn't leave the rest behind
    ! alive || down
    others || s="another disk was changed: see other-disks.tsv"
    # That is the worst that can be, so it comes before any other result.
    [[ -z $s ]] || { [[ -z $error ]] || s+="; and $result: $error"; result=DISKS error=$s; }
    [[ -n $result ]] || { result=HARNESS; error="stick.sh ended early in stage $stage"; }
    took all $((SECONDS - t0))
    python3 -I -B "$HERE/stick-judge.py" report "$O" "$N" "$result" "$stage" "$error" "$(hostname -s)" > "$O/report.txt" 2> "$O/report.err" || cat "$O/report.err"
    n=$(du -sm "$R/dst.qcow2" 2>/dev/null | cut -f1)        # a blank one has 1
    if [[ $result != PASS ]] && ((${n:-0} > 1 && n < ${KEEP:-5000})); then
        mkdir -p "$O/state" && mv "$R/dst.qcow2" "$R/vars.fd" "$O/state/" 2>/dev/null
    fi
    # By name: if something is left, rmdir says so and it stays to be looked at.
    rm -rf "${R:?}/hand"
    rm -f "${R:?}"/{dst,stick,resc,scratch}.qcow2 "${R:?}"/{backup,bystander}.img "${R:?}"/{vars.fd,key,key.pub,nonic,grub.cfg,sectors.bin,wanted.json,console}
    rmdir "$R"
    echo "$N $result${error:+: $error}${unchecked:+, but not checked: $unchecked}"
    echo "records: $O/report.txt"
}
trap finish EXIT
trap '[[ -z $child ]] || kill "$child" 2>/dev/null; fail HARNESS "stopped by a signal in stage $stage"' INT TERM

# What the test rescuer has, to hold the image against it.
if [[ ${#fw[@]} == 0 ]]; then base=$resc/rescuer.qcow2 rkey=$W/vms/debian13/id_ed25519
else base=$resc/rescuer-uefi.qcow2 rkey=$W/vms/ubuntu26-uefi/id_ed25519; fi
if [[ $resc != none ]]; then
    [[ -f $base && -f $rkey ]] || fail HARNESS "no $base or no $rkey: --rescuer none goes without"
    qemu-img create -q -f qcow2 -F qcow2 -b "$base" "$R/resc.qcow2" || fail HARNESS "no overlay on $base"
    key=$rkey
    start rescuer "$T/vm-run" "${fw[@]}" --cpus 4 --memory 2048 --serial-log "$O/rescuer-console.log" "$R/resc.qcow2"
    answers rescuer HARNESS
    on 'mkdir -p /root/cell && cat > /root/cell/stick-inner.sh && bash /root/cell/stick-inner.sh facts' < "$HERE/stick-inner.sh" > "$O/rescuer-facts.tsv" || fail HARNESS "the test rescuer's programs"
    down; key=""; rm "$R/resc.qcow2"
fi

# The disks: the image's overlay, a blank one, the backup's, and a bystander.
s=$SECONDS
PATH=$PATH:/usr/sbin:/sbin
mkdir -p "$R/hand/pack"
ls -l "$iso"/*.iso > "$O/iso"
# disk NAME MIB FILE...: an ext4 with the FILEs in its directory iso, whose journal seems
# to need a replay.  (debugfs writes them there without a second copy in the RAM disk.)
disk() {
    local i=$R/$1.img n=$1 mib=$2 f; shift 2
    truncate -s "${mib}M" "$i" && mke2fs -q -F -t ext4 -m 0 -N 1024 -L "mondo-$n" "$i" || return 1
    { echo "mkdir iso"; echo "cd iso"; for f; do echo "write \"$(realpath "$f")\" \"${f##*/}\""; done; echo "feature needs_recovery"; } | debugfs -w -f - "$i" || return 1
    for f; do debugfs -R "cat \"iso/${f##*/}\"" "$i" 2>/dev/null | cmp - "$f" || return 1; done
    dumpe2fs -h "$i" | grep '^Filesystem features:.* needs_recovery'
}
mib=$(du -cm --apparent-size "$iso"/*.iso | tail -n 1 | cut -f1)
{ disk backup $((mib * 102 / 100 + 200)) "$iso"/*.iso && disk bystander 64 "$HERE/stick.sh"; } > "$O/disks.log" 2>&1 ||
    fail HARNESS "making the backup's disk: $(tail -n 1 "$O/disks.log")"
qemu-img create -q -f qcow2 "$R/dst.qcow2" "${size}G" || fail HARNESS "no blank disk"
scratch=() serials=bkostick,mondo-vda,mondo-work,mondo-other
if [[ -n $volumes ]]; then
    qemu-img create -q -f qcow2 "$R/scratch.qcow2" 4G || fail HARNESS "no scratch disk"
    scratch=(--disk "$R/scratch.qcow2") serials+=,mondo-scratch
fi
qemu-img create -q -f qcow2 -F raw -b "$(readlink -f "$img")" "$R/stick.qcow2" 16G || fail HARNESS "no overlay on $img"
printf '%s %s\n' "$(sum "$img")" image "$(sum "$R/backup.img")" backup "$(sum "$R/bystander.img")" bystander > "$O/disks.sha256"
# The entry of its menu, by stick/boot-test.py: a --test image's default is the serial console's.
python3 -I - "$(dirname "$T")/stick" "$img" "$R/stick.qcow2" "$R" "$boot" > "$O/menu" 2>&1 <<'PY' || fail HARNESS "the image's menu: $(tail -n 1 "$O/menu")"
import os, sys
stick, img, qcow, tmp, boot = sys.argv[1:]
sys.path.insert(0, stick)
import importlib
bt = importlib.import_module("boot-test")
text = bt.menu_cfg(img, tmp)
now = bt.DEFAULT_FIELD.search(text) or bt.NUMBERED_DEFAULT.search(text)
if not now or not now[1] or bt.menu_timeout(text.decode(errors="replace")) == "-1":
    sys.exit("it starts nothing by itself: not a --test image")
for off, data in bt.toram_patches(img, tmp) if boot == "toram" else ():
    bt.write_overlay(qcow, img, off, data, tmp)
print(bt.TORAM_PATH if boot == "toram" else now[1].decode())
PY
took "the disks" $((SECONDS - s))

# What is handed in.
if [[ ${IMAGE_ONLY:-} != 1 ]]; then
    cp "$bin/bko-mondo" "$R/hand/" || fail HARNESS "copying bko-mondo"
    [[ -n $ownholt ]] || cp "$bin/bko-holt" "$R/hand/" || fail HARNESS "copying bko-holt"
    for p in "${packs[@]}"; do
        case $p in
        *.deb)
            mkdir "$R/hand/deb" && dpkg-deb -x "$p" "$R/hand/deb" || fail HARNESS "unpacking $p"
            f=$(find "$R/hand/deb" -type f \( -path '*bin/bzip2' -o -path '*bin/lzop' \) | head -n 1)
            [[ -n $f ]] && mv "$f" "$R/hand/pack/" && rm -r "$R/hand/deb" || fail HARNESS "no bzip2 or lzop in $p" ;;
        */bzip2 | */lzop | bzip2 | lzop) cp "$p" "$R/hand/pack/" || fail HARNESS "copying $p" ;;
        *) fail HARNESS "$p is no .deb, and isn't named bzip2 or lzop" ;;
        esac
    done
    (cd "$R/hand" && for f in bko-* pack/*; do [[ ! -f $f ]] || echo "$(sum "$f")  ${f##*/}"; done) > "$R/hand/given"
    cp "$R/hand/given" "$O/given"
fi
cp "$HERE"/{stick-inner,rescuer}.sh "$HERE"/{volumes,repack,guided}.py "$T/compare/fsmeta.py" "$R/hand/" || fail HARNESS "copying the scripts"

# The image, started and answered at its console by img-boot.py.  It has no network but
# the ssh that is forwarded to it.
echo "-nic none" > "$R/nonic"
stage=IMAGE key=$R/key
ssh-keygen -q -t ed25519 -N '' -C mondo-stick -f "$key" || fail HARNESS "ssh-keygen"
[[ -z $guided ]] || export IMG_BOOT_RELAY=$R/console      # where guided.py gets the console
vars=(); [[ ${#fw[@]} == 0 ]] || vars=(--uefi-vars "$R/vars.fd")
start image python3 -B "$T/holttest1d/img-boot.py" "$O/image-console.log" linux "$key.pub" -- \
    "$T/vm-run" "${fw[@]}" "${vars[@]}" --discard --cpus 4 --memory "$mem" --qemu-options "$R/nonic" \
    --disk-serials "$serials" --disk "$R/dst.qcow2" --disk "$R/backup.img" --disk "$R/bystander.img" "${scratch[@]}" "$R/stick.qcow2" -- \
    -nic "user,ipv6=off,restrict=on,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22"
sums=yes
unset IMG_BOOT_RELAY
answers image IMAGE
say "the image is up"
stage=HARNESS
inner() { on bash /root/cell/stick-inner.sh "$@"; }
own=(); [[ ${IMAGE_ONLY:-} != 1 ]] || own=(image)
r() { on "LOAD='--only-disk /dev/disk/by-id/virtio-mondo-vda'" bash /root/cell/rescuer.sh "$@"; }
fetch_it() { set -o pipefail; on 'cp /run/bko-holt/log/load.log /root/cell/out/ 2>/dev/null; dmesg > /root/cell/out/dmesg; tar -cf - -C /root/cell out' | tar -xf - -C "$O" --transform 's,^out,restore,'; }
fetch() { back fetch_it || fail HARNESS "what the steps wrote didn't come back whole"; }
# The last step, its exit status and its last words.
step_error() { python3 -I -B "$HERE/stick-judge.py" step "$O"; }
tar -cf - -C "$R/hand" . | on 'mkdir -p /root/cell && tar -xf - -C /root/cell --no-same-owner' || fail HARNESS "copying the tools"
inner disks started > "$O/writes.tsv" || fail HARNESS "the disks' counters"
inner facts > "$O/image-facts.tsv" || fail HARNESS "the image's programs"
stage=TOOLS; inner given > "$O/given.log" 2>&1 || fail TOOLS "$(tail -n 1 "$O/given.log")"
stage=MEDIA; inner media > "$O/media" 2>&1 || fail MEDIA "$(tail -n 1 "$O/media")"
stage=TOOLS; inner tools "${own[@]}" > "$O/tools.tsv" 2> "$O/tools.err" || fail TOOLS "$(paste -sd';' "$O/tools.err")"
# (Not `cd ... && nohup ... &`: that shell would keep the ssh open.)
on 'cd /root/cell || exit; nohup setsid bash stick-inner.sh watch > /dev/null 2>&1 < /dev/null &' || fail HARNESS "starting the watcher"

# The restore, by rescuer.sh, in the steps that the page prints.
mkdir -p "$O/medium"; stage=HARNESS
keep() { set -o pipefail; TMO=1800 r keep | tar -xf - -C "$O/medium"; }
back keep || fail HARNESS "the media's records"
stage=LAYOUT
TMO=900 r layout; rc=$?; fetch
((rc == 0)) || fail REFUSED "$(cat "$O"/restore/layout.{err,out} | grep -a . | head -n 1 | cut -c1-300)"
TMO=900 r accept || { fetch; fail LAYOUT "$(step_error)"; }
on 'cat /root/cell/layout.json' > "$O/layout.json" || fail HARNESS "copying the layout"
trees=$(python3 -I -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["storage"].get("btrfs") or []))' "$O/layout.json") || fail HARNESS "reading the layout"
[[ $trees == 0 || -n $volumes ]] || fail HARNESS "the layout has a btrfs: without --volumes nothing would tell what became of its subvolumes"
[[ -n $guided ]] || { stage=ROOM; TMO=5400 r room; } || { fetch; fail ROOM "$(step_error)"; }
inner disks before-load >> "$O/writes.tsv"
stage=LOAD
if [[ -n $guided ]]; then
    # The same layout is made once more by the command itself, on its own mounts of the backup.
    # Its last words are guided.py's; a disk's writes are counted at the question about the erase.
    says() { tail -n 1 "$O/guided.log" | sed 's/^guided: //' | cut -c1-300; }
    inner guided before > "$O/guided-before" 2>&1 || fail HARNESS "$(tail -n 1 "$O/guided-before")"
    back python3 -I -B "$HERE/guided.py" drive "$R/console" --serial mondo-vda ${room:+--new-room "$room"} > "$O/guided.log" 2>&1; rc=$?
    if ((rc == 0)); then
        inner disks before-erase >> "$O/writes.tsv" || fail HARNESS "the disks' counters"
        # (But for the stick, which the running system may use.)
        so_far() { awk -F'\t' -v w="$1" '$1 == w && $3 != "bkostick" {print $2, $3, $4, $5}' "$O/writes.tsv"; }
        [[ $(so_far before-load) == "$(so_far before-erase)" ]] ||
            fail DISKS "something was written to a disk before the word ERASE: see writes.tsv"
        back python3 -I -B "$HERE/guided.py" erase "$R/console" >> "$O/guided.log" 2>&1; rc=$?
    fi
    inner guided after > "$O/guided-after" 2>&1; after=$?; fetch
    # Without its steps nothing below can be judged.  (A restore that failed says so itself.)
    ((rc != 0 || after == 0)) || fail HARNESS "$(tail -n 1 "$O/guided-after")"
    ((rc != 0)) || cp "$O/restore/guided-run/layout.json" "$O/layout.json" || fail HARNESS "the command's run folder didn't come back"
    ((rc != 0)) || python3 -I -B "$HERE/guided.py" calls "$O/restore/guided-run/run.log" "$O/restore/accept.out" >> "$O/guided.log" 2>&1 || fail COMPARE "$(says)"
    step_error() { says; }
else
    TMO=10800 r steps; rc=$?; fetch
fi
if ((rc != 0)); then
    case $(tail -n 1 "$O/restore/steps.tsv") in unpack*) stage=UNPACK ;; room*) stage=ROOM ;; esac
    fail "$stage" "$(step_error)"
fi
inner disks after-close >> "$O/writes.tsv"
s=$SECONDS stage=UNPACK
dev=$(on readlink -f /dev/disk/by-id/virtio-mondo-vda)
TMO=1800 r record /root/cell/meta.json.gz "$dev" > "$O/dst-record.log" 2>&1 || fail UNPACK "fsmeta of the target: $(tail -n 1 "$O/dst-record.log")"
stage=HARNESS
for f in meta volumes; do
    on "cat /root/cell/$f.json.gz" > "$O/dst-$f.json.gz" && gzip -t < "$O/dst-$f.json.gz" || fail HARNESS "the target's $f didn't come back whole"
done
took "fsmeta of the target" $((SECONDS - s))
[[ -z $volumes ]] || cp "$volumes" "$O/src-volumes.json.gz"
if [[ $src == *.gz ]]; then cp "$src" "$O/src-meta.json.gz"; else gzip -1c "$src" > "$O/src-meta.json.gz"; fi
# (Both records of the target are made: whatever is done now is in neither.)
if [[ -n $volumes && $trees != 0 ]]; then
    s=$SECONDS
    back python3 -I -B "$HERE/repack.py" wanted "$O" "$R/wanted.json"; rc=$?
    case $rc in
    0)
        inner disks before-proof >> "$O/writes.tsv"
        on 'cat > /root/cell/wanted.json' < "$R/wanted.json" &&
            TMO=1800 r prove /root/cell/wanted.json /dev/disk/by-id/virtio-mondo-scratch "$dev" > "$O/repack.log" 2>&1 || fail HARNESS "the proof of what btrfs leaves unpacked: $(tail -n 1 "$O/repack.log")"
        on 'cat /root/cell/repack.json.gz' > "$O/repack.json.gz" && gzip -t < "$O/repack.json.gz" || fail HARNESS "that proof didn't come back whole"
        inner disks after-proof >> "$O/writes.tsv" ;;
    3) ;;
    *) fail HARNESS "what became of the packed files" ;;
    esac
    took "written anew" $((SECONDS - s))
fi
on 'touch /root/cell/out/stop; sleep 3'; fetch
# Were the programs that ran those that are written down?
stage=HARNESS
awk -F'\t' '$1 == "bko-mondo" {print $2}' "$O/tools.tsv" | grep -qxFf - "$O/restore/ran" || fail HARNESS "the watcher didn't see bko-mondo run, so it says nothing of the others"
stage=TOOLS; inner tools "${own[@]}" 2>&1 | cmp -s - "$O/tools.tsv" || fail TOOLS "the programs aren't those of the start any more"
ran=$(awk -F'\t' 'NR == FNR { if ($1 != "python3") p[$1] = $2; next }
    { n = $0; sub(/.*\//, "", n) } n in p && $0 != p[n] && !/^\/mnt\/bko-target\//' "$O/tools.tsv" "$O/restore/ran") && [[ -z $ran ]] || fail TOOLS "another program ran: ${ran//$'\n'/ }"
# The same bko-holt then reads the restored system.
stage=HARNESS; on "cat $(awk -F'\t' '$1 == "bko-holt" {print $2}' "$O/tools.tsv")" > "$R/hand/holt" && [[ -s $R/hand/holt ]] || fail HARNESS "copying bko-holt out"
down
stage=DISKS; others || fail DISKS "another disk was changed: see other-disks.tsv"

# It alone, without the backup and without the image.
stage=BOOT key=$gkey s=$SECONDS
start restored "$T/vm-run" --snapshot --cpus 4 --memory 4096 --serial-log "$O/restored-console.log" "${fw[@]}" "${vars[@]}" "$R/dst.qcow2"
if [[ -n $gkey ]]; then
    answers restored BOOT
    s=$SECONDS
    for f in "$HERE/guest.sh" "$R/hand/holt"; do on "cat > /root/${f##*/} && chmod 755 /root/${f##*/}" < "$f" || fail HARNESS "copying ${f##*/}"; done
    TMO=1500 on /root/guest.sh state > "$O/dst-state.txt" 2>&1 || fail BOOT "state of the restored system: $(tail -n 1 "$O/dst-state.txt")"
    TMO=600 on /root/holt dump > "$O/dst-dump.json" 2> "$O/dst-dump.err" || fail BOOT "dump of the restored system: $(tail -n 1 "$O/dst-dump.err")"
    # The tools that wrote truth.txt.  (One that fails here leaves facts missing, which is COMPARE.)
    # shellcheck disable=SC2016  # $x is the guest's
    on 'blkid; sfdisk -d /dev/vda; efibootmgr -v; pvs -v; lvs -v
        blkid -o device -t TYPE=ext4 | while read -r x; do tune2fs -l "$x"; done
        findmnt -rno TARGET -t xfs | while read -r x; do xfs_info "$x" < /dev/null; done' > "$O/dst-truth.txt" 2>/dev/null
    took "state and dump, restored" $((SECONDS - s))
else
    for ((i = 0; i < 150; i++)); do ! grep -qa 'login: ' "$O/restored-console.log" && alive || break; sleep 2; done
    grep -qa 'login: ' "$O/restored-console.log" || fail BOOT "no login prompt on the console: $(tr -d '\033\r' < "$O/restored-console.log" | grep -a . | tail -n 1 | cut -c1-200)"
    took "start: restored" $((SECONDS - s))
fi
down

# All differences, each with the reason that is allowed for it, or none.
stage=COMPARE
[[ -z $truth ]] || cp "$truth" "$O/src-truth.txt"
[[ -z $changed ]] || cp "$changed" "$O/src-changed"
python3 -I -B "$HERE/stick-judge.py" judge "$O" "$T" "${#fw[@]}" > "$O/comparison.txt" 2>&1; rc=$?
case $rc in 0) ;; 4) why=COMPARE ;; *) why=HARNESS ;; esac
((rc == 0)) || fail "$why" "$( (grep -E "^$why" "$O/comparison.txt" || tail -n 1 "$O/comparison.txt") | head -n 1 | cut -c1-300)"
unchecked=$(awk -F'\t' '$1 == "not checked" {printf "%s%s (%s)", s, $2, $4; s = "; "}' "$O/comparison.txt")
stage=all result=PASS; say PASS
