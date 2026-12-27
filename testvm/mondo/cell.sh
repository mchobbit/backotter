#!/usr/bin/env bash
# One cell of docs/design/mondo-testing.md, "Tier 3: a real restore": a test
# guest is backed up by real Mondo, restored onto blank disks by bko-mondo and
# bko-holt, started from them alone, and compared.
#
#   WEAR_TAG=mondo:RUN:GUEST cmp-run.sh --reserve D M cell.sh GUEST [restore|backup|made|kept OLD MADE]
#
# Runs on a test host, not as root, from a copy of the work tree.  GUEST is a guest of
# the host, or one that made.sh makes.  FILES has recipe.sh's fixed set.  CODE has
# mondo/ as it is tested, and CODE/../bin bko-mondo and bko-holt (static) and
# mondo-judge, the program of bko-mondo's unit tests (cargo test --lib --no-run),
# whose test judge_these holds a layout against the dump.  CODE/TREE is the id of
# that work tree, for result.json.
#
# It works in R, in the RAM disk.  The records go to OUT/GUEST, with result.json:
# one of the document's results, the stage, the first error line, the times.  After
# a pass the disks and ISO files are deleted.  After a failure they are kept in
# OUT/GUEST/state if they have less than KEEP MiB (5000), and `restore` goes on from
# the backup that is there.  `made` only makes such a source, starts it, adds the
# awkward files, reads it, and leaves its disk there.
#
# `backup` ends once the backup is made and the source is read, and restores nothing: the ISO
# files are in OUT/GUEST/iso, beside what stick.sh takes of the source: src-meta.json.gz,
# src-volumes.json.gz, src-changed and facts/truth.txt.
#
# `kept` restores a backup that old.sh made and kept (its ISO=N), by Mondo 3.3 say: OLD is
# what old.sh left of it, and MADE what `made` left of the source that old.sh was given.
# old.sh reads all of the source but what guest.sh calls its state: that is MADE's, from
# before Mondo was installed there.  Both are only read; the source's disk isn't needed.
#
# If the files don't fit onto a disk of the source's size, that is a result: UNPACK,
# or ROOM if the page's own count said so, or that it isn't certain, before a disk was
# written.  It is kept in OUT/GUEST/try-TIME; the cell then goes on with a larger disk
# (`again`), and with the options for `load` that the report names.
#
#   ROOM=D      what was reserved, in GiB (8).  If the backup and the restored disk
#               won't fit into that, the cell ends after the backup.
#               That count comes after the backup, and nothing stops the cell during it,
#               though it is largest at the backup's end, when the sets lie there twice, as
#               files and in the ISO file: with little or no packing, or on btrfs.  So take
#               D from what was measured (2026-12-24, MiB: the peak of R, and that count
#               once the source's disks are gone; D has to hold both), and M=5:
#                 debian13       4840   5270: 6     debian13-sv   4511   5132: 6
#                 fedora44      10359   8100: 11 (with 8 it took 2.1 GiB too much)
#                 fedora44-uefi 14330  13069: 15, its sets aren't packed
#                 mint22        18384  22096: 22    zorin18      16947  21941: 22
#                 mint22-ext4   21903  20702: 22    zorin18-ext4 19797  18551: 21
#   PACK=OPTS   Mondo's options for the sets and the media, as in PACK="-L -3 -s 4480m",
#               instead of the table's below.
#   SSD=1       then the ISO files are read from the SSD instead.  Off: heavy work
#               belongs in the RAM disk (CLAUDE.md).
#   MORE=N FIT=...  target disks N GiB larger than the source's, and the options
#               of `load` that make use of it, as in FIT="--fit vda=fill-lv".
#   HOLD=MIN    after a failure, wait so long before the disks go, to look at them:
#               the file OUT/GUEST/again lets the cell start its restore once more,
#               OUT/GUEST/done ends the wait.
set -u
G=${1:?GUEST} FROM=${2:-} OLD=${3:-} MADE=${4:-}
W=$HOME/backotter-work HERE=$(cd "$(dirname "$0")" && pwd) T=$(cd "$(dirname "$0")/.." && pwd)
FILES=${FILES:-$W/mondo-files} CODE=${CODE:-$(dirname "$T")/code}; BIN=$(dirname "$CODE")/bin
R=/mnt/bko-ram/mondo-s3-$G O=${OUT:-/bkoscratch/mondo-s3}/$G; S=$O/state
SRC=$W/vms/$G WORK=/mnt/work RESC=/bkoscratch/holttest1d/rescuer t0=$SECONDS
export SSH_PORT=${SSH_PORT:-3890} TMPDIR=$R LC_ALL=C.UTF-8
WORK_BYTES=34359738368     # by its size the guest knows the disk for the backup

# How the backup is made.  Each kind of set and of media is there in stage 2, but for
# lzma, which is debian13's.
# bzip2, which is Mondo's default, takes 9 s a set where gzip takes 2: a small one.
# Each medium has the kernel, its modules and all firmware (up to 1.4 GB), so that
# small media make a big backup.  The big guests take two or three of these.
case $G in
mx25 | mint22-ext4) opts=(-L -3 -s 4480m) ;;
devuan6) opts=(-s 4480m) ;;
kali | fedora44-uefi) opts=(-0 -s 4480m) ;;                # not compressed
debian13-old | debian13-sv) opts=(-R -s 4480m) ;;          # star, bzip2
rocky10-old) opts=(-R -G -3 -s 4480m) ;;
debian13) opts=(-Y -3 -s 4480m) ;;                         # lzma
fedora44) opts=(-3 -s 4480m) ;;                            # bzip2
zorin18) opts=(-L -3 -s 4480m) ;;
# Four media of the usual size and the restored system, 14.8 and 12.9 GiB, are too much
# for the RAM disk; two hold 2.7 GiB less.
elementary8) opts=(-G -3 -s 8960m) ;;
*) opts=(-G -3 -s 4480m) ;;
esac
[[ -z ${PACK:-} ]] || read -ra opts <<< "$PACK"
star=""; [[ " ${opts[*]} " != *" -R "* ]] || star=star
more=$((${MORE:-0} << 30)); read -ra fit <<< "${FIT:-}"
[[ ${#fit[@]} == 0 || $more -gt 0 ]] || { echo "FIT is for a larger disk: MORE=N"; exit 2; }

stage=HARNESS vm="" watch="" key="" result="" error="" large="" only=""
[[ $FROM != backup ]] || only=yes FROM=""
say() { echo "$((SECONDS - t0)) s: $*" | tee -a "$O/times.txt"; }
took() { printf '%s\t%s\n' "$1" "$2" >> "$O/took.tsv"; }    # NAME SECONDS
note() { [[ -n $result ]] || { result=$1 error=$2; say "$1: $2"; }; }
fail() { note "$1" "$2"; exit 1; }
on() { local k=$1; shift; timeout "${TMO:-120}" ssh -q -i "$k" -p "$SSH_PORT" -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
alive() { [[ -n $vm ]] && kill -0 "$vm" 2>/dev/null; }

# up KEY LOG VM-RUN-ARG...: a machine, until it answers.
up() {
    local log=$2 s=$SECONDS i; key=$1; shift 2
    ! ss -ltnH | grep -q "127.0.0.1:$SSH_PORT " || fail HARNESS "port $SSH_PORT is in use"
    "$T/vm-run" --discard --cpus 4 --memory 4096 --serial-log "$O/$log-console.log" "$@" < /dev/null > "$O/$log-vm-run.log" 2>&1 &
    vm=$!
    for ((i = 0; i < 200; i++)); do
        if TMO=8 on "$key" true; then alive || break; took "start: $log" $((SECONDS - s)); return; fi
        alive || break; sleep 2
    done
    fail "$stage" "$log doesn't answer on SSH: $(tail -n 1 "$O/$log-vm-run.log" | cut -c1-200)"
}
# The ssh ends when the guest is off, so what it says doesn't count.
down() {
    local i
    alive || { vm=""; return; }
    TMO=20 on "$key" 'sync; nohup sh -c "sleep 1; poweroff" > /dev/null 2>&1 &'
    for ((i = 0; i < 150; i++)); do alive || break; sleep 1; done
    ! alive || { say "it doesn't switch off, and is killed"; kill "$vm" 2>/dev/null; }
    wait "$vm" 2>/dev/null; vm=""
}
write_result() {
    took all $((SECONDS - t0))
    python3 -I "$HERE/judge.py" result "$O" "$G" "$result" "$stage" "$error" "$(hostname -s)" "${opts[*]}" "$CODE"
}
# The restore once more, from the backup in the RAM disk.
again() {
    ! alive || down
    kill "$watch" 2>/dev/null; trap - EXIT
    exec "$HERE/cell.sh" "$G" again
}
# shellcheck disable=SC2329  # the trap's
finish() {
    local i
    ! alive || down
    [[ -z $watch ]] || kill "$watch" 2>/dev/null
    [[ -n $result ]] || { result=HARNESS; error="cell.sh ended early in stage $stage"; }
    write_result
    if [[ $result != PASS && $FROM != made && -z $large && -f $R/work.qcow2 && -s $O/src-meta.json.gz ]]; then
        for ((i = 0; i < ${HOLD:-0} * 6; i++)); do
            [[ ! -e $O/again ]] || { rm "$O/again"; again; }
            [[ ! -e $O/done ]] || { rm "$O/done"; break; }
            sleep 10
        done
    fi
    [[ $result == PASS || $FROM == made ]] || (($(du -sm "$R" | cut -f1) < ${KEEP:-5000})) || large=yes
    if [[ $result == PASS || -n $large ]]; then
        rm -f "${R:?}"/{src,dst}?.qcow2 "${R:?}/made.qcow2" "${R:?}/work.qcow2" "${O:?}/work.qcow2" "${S:?}/work.qcow2"
        [[ ! -d $S ]] || rmdir "$S"
    else
        [[ ! -L $R/work.qcow2 ]] || rm "$R/work.qcow2"
        mkdir -p "$S" && mv "$O/work.qcow2" "$R"/{src,dst}?.qcow2 "$R/made.qcow2" "$R/work.qcow2" "$R/vars.fd" "$S/" 2>/dev/null
    fi
    # By name: if something is left, rmdir says so and it stays to be looked at.
    rm -f "${R:?}/resc.qcow2" "${R:?}/resc-ids.qcow2" "${R:?}/vars.fd" "${R:?}/nonic" "${R:?}/work.raw"
    rmdir "$R"
}

# The records of a backup that old.sh kept, by the names that they have here, and a disk
# with its ISO files, as `media` of rescuer.sh looks for it.
kept() {
    local f ids PATH=$PATH:/usr/sbin:/sbin
    for f in "$OLD"/iso/*.iso "$OLD"/{holt-dump.json,src-meta.json.gz,src-volumes.json.gz,src-changed,backup-start,log/mondoarchive.log,log/iso} "$MADE"/{src-dump.json,src-state.txt}; do
        [[ -s $f ]] || fail HARNESS "kept: no $f"
    done
    # MADE has to be the source of OLD: the same file systems on the same partitions.
    ids=$(python3 -I - "$OLD/holt-dump.json" "$MADE/src-dump.json" "$O/by-hand" << 'P'
import json, sys
old, made = (json.load(open(p))["storage"] for p in sys.argv[1:3])
of = lambda st: [(p["name"], p["content"]["type"], p["content"]["uuid"]) for d in st["disks"] for p in d.get("partitions") or [] if (p.get("content") or {}).get("uuid")]
print("same" if of(old) and of(old) == of(made) else "other")
# What was mounted by hand while Mondo ran, which guest.sh by-hand tells of a cell.
open(sys.argv[3], "w").write("/srv/byhand\n" if any(m["target"] == "/srv/byhand" for m in old["mounts"]) else "nothing\n")
P
    ) || fail HARNESS "kept: the dumps can't be read"
    [[ $ids == same ]] || fail HARNESS "kept: $MADE isn't the source of $OLD"
    { cp -rp "$OLD"/{src-meta.json.gz,src-volumes.json.gz,src-changed,backup-start,log,facts} "$MADE/src-state.txt" "$O/" && cp -p "$OLD/holt-dump.json" "$O/src-dump.json"; } ||
        fail HARNESS "kept: copying the records"
    # The options that mondoarchive says it was given, but for those that recipe.sh always gives.
    sed -nE 's/^.*handle_incoming_parameters#[0-9]+: (-[^OiNzdpSTEKk:]( .*)?)$/\1/p' "$OLD/log/mondoarchive.log" | xargs > "$O/options"
    [[ -s $O/options ]] || fail HARNESS "kept: Mondo's log has no options"
    grep -aom 1 'Mondo Archive v[^ ]*' "$OLD/log/mondoarchive.log" > "$O/kept-by"
    (cd "$OLD/iso" && sha256sum -- *.iso) > "$O/iso.sha256"
    truncate -s $WORK_BYTES "$R/work.raw"
    { mkfs.ext4 -q -m 0 -L mondo-work "$R/work.raw" && debugfs -w -R "mkdir iso" "$R/work.raw"; } > "$O/kept.log" 2>&1 || fail HARNESS "kept: no work disk: $(tail -n 1 "$O/kept.log")"
    for f in "$OLD"/iso/*.iso; do
        # (debugfs ends with 0 whatever happens: so the file is read back.)
        debugfs -w -R "write \"$f\" iso/${f##*/}" "$R/work.raw" >> "$O/kept.log" 2>&1
        debugfs -R "cat iso/${f##*/}" "$R/work.raw" 2>> "$O/kept.log" | cmp - "$f" >> "$O/kept.log" 2>&1 || fail HARNESS "kept: ${f##*/} isn't whole on the work disk"
    done
    { qemu-img convert -f raw -O qcow2 "$R/work.raw" "$R/work.qcow2" && rm "${R:?}/work.raw"; } || fail HARNESS "kept: no work disk"
}

if [[ $FROM == restore || $FROM == again ]]; then
    d=$S; [[ $FROM == restore ]] || d=$R
    [[ -f $d/work.qcow2 && -f $O/src-dump.json ]] || { echo "no backup to go on from in $d"; exit 1; }
    # What the last try came to is kept beside the new one.
    old=$O/try-$(date +%Y%m%dT%H%M%S); mkdir "$old" || exit 1
    mv "$O"/{medium,restore,judge,comparison.txt,guesses.txt,result.json,layout*.json,dst-*} "$old/" 2>/dev/null
    rm -f "${d:?}"/dst?.qcow2 "${d:?}/vars.fd"
    if [[ $FROM == restore ]]; then
        mkdir "$R" || exit 1
        mv "$S"/src?.qcow2 "$R/" 2>/dev/null || [[ -s $O/src-meta.json.gz ]] || exit 1
        if [[ -n ${SSD:-} ]]; then ln -s "$S/work.qcow2" "$R/work.qcow2"; else mv "$S/work.qcow2" "$R/" || exit 1; fi
    fi
    FROM=restore
else
    [[ ! -e $O ]] || { echo "$O is there already"; exit 1; }
    mkdir -p "$O" && mkdir "$R" || exit 1
fi
trap finish EXIT
# The most that the RAM disk held.
(m=$(cat "$O/ram-mib" 2>/dev/null || echo 0); while sleep 5; do n=$(du -sm "$R" 2>/dev/null | cut -f1); [[ ${n:-0} -le $m ]] || { m=$n; echo "$m" > "$O/ram-mib"; }; done) &
watch=$!
[[ $FROM != kept ]] || { kept; FROM=restore; }
# How a kept backup was made is in its own log, and not in the table above.
[[ ! -s $O/options ]] || read -ra opts < "$O/options"

# The guest's disks, each below an overlay; its firmware and block sizes.
base=$G
[[ -d $SRC ]] || { base=${G%-old}; base=${base%-ext4}; base=${base%-sv}; SRC=$W/vms/$base; }
imgs=("$SRC/$base.qcow2") fw=() blocks=() o=()
[[ ! -f $SRC/vm-run-options ]] || read -ra o < "$SRC/vm-run-options"
for ((i = 0; i < ${#o[@]}; i++)); do
    case ${o[i]} in
    --disk) d=${o[++i]}; [[ $d == /* ]] || d=$SRC/$d; imgs+=("$d") ;;
    --disk-block-sizes) blocks=("${o[++i]}") ;;
    *) fw+=("${o[i]}") ;;
    esac
done
gkey=$SRC/id_ed25519 resc=$RESC/rescuer.qcow2 rkey=$W/vms/debian13/id_ed25519 vars=()
if [[ " ${fw[*]} " == *" --uefi "* ]]; then
    # The firmware keeps its variables from the restore to the start after it.
    resc=$RESC/rescuer-uefi.qcow2 rkey=$W/vms/ubuntu26-uefi/id_ed25519 vars=(--uefi-vars "$R/vars.fd")
fi
srcs=() dsts=() devs=() serials=mondo-resc abc=abcdefgh
for i in "${!imgs[@]}"; do
    [[ $FROM == restore ]] || qemu-img create -q -f qcow2 -F qcow2 -b "${imgs[i]}" "$R/src$i.qcow2" || fail HARNESS "no overlay on ${imgs[i]}"
    size=$(qemu-img info --output=json "${imgs[i]}" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["virtual-size"])')
    qemu-img create -q -f qcow2 "$R/dst$i.qcow2" $((size + more)) || fail HARNESS "no blank disk"
    srcs+=(--disk "$R/src$i.qcow2") dsts+=(--disk "$R/dst$i.qcow2")
    serials+=,mondo-vd${abc:i:1} devs+=("/dev/vd${abc:i+1:1}")
done
# In the machine itself its first disk has no --disk before it, and the block
# sizes begin with its own; in the rescue system with that one's.
sizes=() rsizes=()
[[ ${#blocks[@]} == 0 ]] || sizes=(--disk-block-sizes "${blocks[0]}") rsizes=(--disk-block-sizes "512,${blocks[0]}")

# Ubuntu waits two minutes for a DNS server that it can't have.
nowait=$(printf '[Service]\nExecStart=\nExecStart=/bin/true\n' | base64 -w 0)
# rescuer LOG VM-RUN-ARG... [-- QEMU-ARG...]: the rescue system on a fresh overlay,
# with no network but the ssh that is forwarded to it.
rescuer() {
    local log=$1 d a=(); shift
    while [[ $# -gt 0 && $1 != -- ]]; do a+=("$1"); shift; done
    [[ $# == 0 ]] || shift
    rm -f "${R:?}/resc.qcow2"; qemu-img create -q -f qcow2 -F qcow2 -b "$resc" "$R/resc.qcow2" || fail HARNESS "no overlay on $resc"
    echo "-nic none" > "$R/nonic"
    up "$rkey" "$log" "${fw[@]}" "${vars[@]}" "${rsizes[@]}" --qemu-options "$R/nonic" "${a[@]}" "$R/resc.qcow2" -- \
        -nic "user,ipv6=off,restrict=on,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22" \
        -smbios "type=11,value=io.systemd.credential.binary:systemd.unit-dropin.systemd-networkd-wait-online.service=$nowait" "$@"
    tar -cf - -C "$BIN" bko-mondo bko-holt -C "$HERE" rescuer.sh volumes.py -C "$T/compare" fsmeta.py |
        on "$rkey" 'mkdir -p /root/cell && tar -xf - -C /root/cell --no-same-owner' || fail HARNESS "copying the tools"
    # The one for UEFI hasn't got them all.
    case " ${opts[*]} " in *" -0 "*) d=true ;; *" -G "*) d=gzip ;; *" -L "*) d=true ;; *" -Y "*) d=xz ;; *) d=bzip2 ;; esac
    [[ $log == ids || $log == make ]] || on "$rkey" "command -v $d" > /dev/null || fail HARNESS "the rescue system has no $d for the sets"
    if [[ -d $O/lzop ]]; then     # bko-mondo looks in /usr/bin
        tar -cf - -C "$O/lzop" lzop liblzo2.so.2 | on "$rkey" 'tar -xf - -C /root/cell --no-same-owner; cd /root/cell
            [ -e /usr/lib/x86_64-linux-gnu/liblzo2.so.2 ] || mv liblzo2.so.2 /usr/lib/x86_64-linux-gnu/
            [ -e /usr/bin/lzop ] || mv lzop /usr/bin/; ldconfig; /usr/bin/lzop -V' > "$O/lzop/version" 2>&1 || fail HARNESS "lzop in the rescue system"
    fi
    for d in 1.1.1.1/53 10.0.2.2/22; do
        ! on "$rkey" "timeout 3 bash -c '< /dev/tcp/$d'" 2>/dev/null || fail HARNESS "the rescue system reaches $d"
    done
}
r() { on "$rkey" /root/cell/rescuer.sh "$@"; }
# What the steps wrote, whatever came of them.
fetch() { (set -o pipefail; on "$rkey" 'cp /run/bko-holt/log/load.log /root/cell/out/ 2>/dev/null; tar -cf - -C /root/cell out' | tar -xf - -C "$O" --transform 's,^out,restore,') ||
    fail HARNESS "what the steps wrote didn't come back whole"; }
# The last step, its exit status and its last words.
step_error() {
    local n c; read -r n c _ < <(tail -n 1 "$O/restore/steps.tsv")
    echo "$n ended with $c: $(cat "$O/restore/$n".{out,err} | grep . | tail -n 1 | cut -c1-300)"
}

# The rescue system for UEFI has the ids of ubuntu26-uefi's disk, and the one for BIOS
# those of debian13's: for that guest it gets new ones first.  The one for UEFI does so
# itself, alone in its machine; the other's / is btrfs, whose id can't be changed while
# it is mounted, and so the one for UEFI does it.
case $G in
ubuntu26-uefi)
    rescuer ids
    on "$rkey" 'bash -s' < "$HERE/new-ids.sh" > "$O/new-ids.log" 2>&1 || fail HARNESS "new-ids.sh: $(tail -n 1 "$O/new-ids.log")"
    down; rm -f "${R:?}/vars.fd"; mv "$R/resc.qcow2" "$R/resc-ids.qcow2"; resc=$R/resc-ids.qcow2 ;;
debian13)
    qemu-img create -q -f qcow2 -F qcow2 -b "$resc" "$R/resc-ids.qcow2" || fail HARNESS "no overlay on $resc"
    keep=("$rkey"); resc=$RESC/rescuer-uefi.qcow2 rkey=$W/vms/ubuntu26-uefi/id_ed25519 fw=(--uefi)
    rescuer ids --disk "$R/resc-ids.qcow2"
    on "$rkey" 'bash -s /dev/vdb' < "$HERE/new-ids.sh" > "$O/new-ids.log" 2>&1 || fail HARNESS "new-ids.sh: $(tail -n 1 "$O/new-ids.log")"
    down; resc=$R/resc-ids.qcow2 rkey=${keep[0]} fw=() ;;
esac

# A made source: the guest's system on a new disk, which takes its overlay's place.
if [[ $base != "$G" && $FROM != restore ]]; then
    qemu-img create -q -f qcow2 "$R/made.qcow2" "$size"
    # The rescue system for BIOS is a Debian 13 with the ids of debian13's disks, and
    # would start from those.  What is made has new ones.
    keep=("$resc" "$rkey")
    [[ $base != debian13 ]] || { resc=$RESC/rescuer-uefi.qcow2 rkey=$W/vms/ubuntu26-uefi/id_ed25519 fw=(--uefi); }
    rescuer make "${srcs[@]}" --disk "$R/made.qcow2"
    s=$SECONDS
    on "$rkey" 'cat > /root/cell/made.sh' < "$HERE/made.sh"
    TMO=3600 on "$rkey" "bash /root/cell/made.sh $G /dev/vdb /dev/vdc" > "$O/made.log" 2>&1 || fail HARNESS "made.sh: $(tail -n 1 "$O/made.log")"
    took "making the source" $((SECONDS - s)); down
    mv "$R/made.qcow2" "$R/src0.qcow2"; resc=${keep[0]} rkey=${keep[1]}
    [[ $base != debian13 ]] || fw=()
fi
if [[ $FROM == made ]]; then
    up "$gkey" made "${fw[@]}" "${sizes[@]}" "${srcs[1]}"
    # (Else recipe.sh sees to these two.)
    TMO=600 on "$gkey" 'command -v setfattr && command -v setfacl || { apt-get -q update; apt-get -y -q install attr acl; } || dnf -y install attr acl' > "$O/install.log" 2>&1 || fail HARNESS "no setfattr or setfacl"
    TMO=600 on "$gkey" 'bash -s awkward' < "$HERE/guest.sh" > "$O/awkward.log" 2>&1 || fail HARNESS "awkward files: $(tail -n 1 "$O/awkward.log")"
    TMO=1500 on "$gkey" 'bash -s state' < "$HERE/guest.sh" > "$O/src-state.txt" 2>&1 || fail HARNESS "state of the source: $(tail -n 1 "$O/src-state.txt")"
    on "$gkey" 'bash -s by-hand' < "$HERE/guest.sh" > "$O/by-hand" || fail HARNESS "what is mounted by hand"
    TMO=600 on "$gkey" 'cat > /root/bko-holt; chmod 755 /root/bko-holt; /root/bko-holt dump' < "$BIN/bko-holt" > "$O/src-dump.json" 2> "$O/src-dump.err" || fail HARNESS "bko-holt dump: $(tail -n 1 "$O/src-dump.err")"
    down
fi

# 1 and 2: the machine, its files, Mondo, the truth and the backup.
if [[ -z $FROM ]]; then
    qemu-img create -q -f qcow2 "$R/work.qcow2" $WORK_BYTES
    source=("${fw[@]}" "${sizes[@]}" "${srcs[@]:2}" --disk "$R/work.qcow2" "${srcs[1]}")
    up "$gkey" source "${source[@]}"
    on "$gkey" "d=\$(lsblk -bdnro PATH,SIZE | awk '\$2 == $WORK_BYTES {print \$1}'); mkfs.ext4 -q -m 0 -L mondo-work \$d && mkdir -p $WORK && mount -o discard \$d $WORK && mkdir $WORK/recipe" || fail HARNESS "no work disk"
    # (One by one: Rocky's minimal install has no tar.)
    for f in "$FILES"/*.* "$FILES"/busybox* "$HERE"/{recipe,facts,guest}.sh "$BIN/bko-holt"; do
        on "$gkey" "cat > $WORK/recipe/${f##*/}" < "$f" || fail HARNESS "copying ${f##*/}"
    done
    s=$SECONDS
    TMO=3600 on "$gkey" "chmod 755 $WORK/recipe/*; WORK=$WORK $WORK/recipe/recipe.sh install $star" > "$O/install.log" 2>&1 || fail BACKUP "Mondo isn't installed: $(tail -n 1 "$O/install.log")"
    if [[ " ${opts[*]} " == *" -L "* ]]; then 
        on "$gkey" 'apt-get -y -q install lzop' > "$O/lzop.log" 2>&1 || fail BACKUP "no lzop"
        # What comes after needs it too: the guest's own, for its library's sake.
        mkdir "$O/lzop"
        for f in /usr/bin/lzop /usr/lib/x86_64-linux-gnu/liblzo2.so.2; do on "$gkey" "cat $f" > "$O/lzop/${f##*/}"; done
        chmod 755 "$O/lzop/lzop"
    fi
    took "packages, building Mondo" $((SECONDS - s))
    # A new kernel can come with the packages (Kali).  The restored system would start
    # that one, so the source has to run it too.
    # shellcheck disable=SC2016  # the guest's
    if on "$gkey" '(($(stat -c %Y /lib/modules/) > $(awk "/^btime/ {print \$2}" /proc/stat)))'; then
        down; up "$gkey" source-again "${source[@]}"
        on "$gkey" "mount -o discard -L mondo-work $WORK" || fail HARNESS "no work disk"
    fi
    s=$SECONDS
    TMO=600 on "$gkey" "$WORK/recipe/guest.sh awkward" > "$O/awkward.log" 2>&1 || fail HARNESS "awkward files: $(tail -n 1 "$O/awkward.log")"
    TMO=1500 on "$gkey" "$WORK/recipe/guest.sh state" > "$O/src-state.txt" 2>&1 || fail HARNESS "state of the source: $(tail -n 1 "$O/src-state.txt")"
    on "$gkey" "$WORK/recipe/guest.sh by-hand" > "$O/by-hand" || fail HARNESS "what is mounted by hand"
    took "files, state" $((SECONDS - s)); s=$SECONDS
    on "$gkey" 'df -B1 --output=target,size,used,avail,itotal,iused -x tmpfs -x devtmpfs -x efivarfs -x squashfs' > "$O/src-df" || fail HARNESS "df of the source"
    # From here on nothing changes in the guest but by itself and by Mondo.  ext4
    # writes the free blocks that the dump reads into the superblock once an hour
    # or when it is frozen.
    # shellcheck disable=SC2016  # the guest's $m
    on "$gkey" 'sync; for m in $(findmnt -rn --real -t ext2,ext3,ext4 -o TARGET); do fsfreeze -f "$m" && fsfreeze -u "$m"; done' || fail HARNESS "fsfreeze"
    TMO=600 on "$gkey" "$WORK/recipe/bko-holt dump" > "$O/src-dump.json" 2> "$O/src-dump.err" || fail HARNESS "bko-holt dump: $(tail -n 1 "$O/src-dump.err")"
    took dump $((SECONDS - s))
    TMO=600 on "$gkey" "WORK=$WORK bash $WORK/recipe/facts.sh $WORK/facts" > "$O/facts.log" 2>&1 || fail HARNESS "facts.sh: $(tail -n 1 "$O/facts.log")"
    on "$gkey" 'date +%s' > "$O/backup-start" || fail HARNESS "the time of the backup's start"
    s=$SECONDS stage=BACKUP
    TMO=14400 on "$gkey" "WORK=$WORK $WORK/recipe/recipe.sh backup $G $(printf '%q ' "${opts[@]}")" > "$O/backup.log" 2>&1; rc=$?
    took backup $((SECONDS - s)); say "$(tail -n 1 "$O/backup.log")"
    (set -o pipefail; on "$gkey" "cp /var/log/mondoarchive.log /var/log/mindi.log $WORK/log/ 2>/dev/null; ls -l $WORK/iso > $WORK/log/iso; tar -cf - -C $WORK log facts" | tar -xf - -C "$O"); logs=$?
    ((rc == 0)) || fail BACKUP "$(tr -d '\033' < "$O/log/mondoarchive" | grep -aiE 'fatal|error|sorry' | tail -n 1 | cut -c1-300)"
    # (ext4 gives back what was removed only once that is in its journal.)
    stage=HARNESS; ((logs == 0)) || fail HARNESS "Mondo's logs and the facts didn't come back whole"
    [[ -z $only ]] || (set -o pipefail; TMO=1200 on "$gkey" "tar -cf - -C $WORK iso" | tar -xf - -C "$O") || fail HARNESS "copying the ISO files"
    on "$gkey" "rm -r $WORK/{tmp,scratch}; sync; fstrim $WORK; umount $WORK" || fail HARNESS "the work disk is busy"
    used=$(on "$gkey" "df -m --output=source,used -x tmpfs -x devtmpfs -x efivarfs -x squashfs | sort -u -k 1,1 | awk '\$2 ~ /^[0-9]+\$/ {n += \$2} END {print n}'")
    [[ $used == [1-9]* ]] || fail HARNESS "df of the source once more"
    [[ $G != *-sv ]] || used=$((used * 2))     # its snapshot comes back as files of its own
    down
fi

# 3: the source's files, read from its disk while it is off.
if [[ ! -s $O/src-meta.json.gz ]]; then
    rescuer record "${srcs[@]}"
    s=$SECONDS
    TMO=1800 on "$rkey" "SINCE=$(cat "$O/backup-start" 2>/dev/null) /root/cell/rescuer.sh record /root/cell/meta.json.gz ${devs[*]}" > "$O/src-record.log" 2>&1 || fail HARNESS "fsmeta of the source: $(tail -n 1 "$O/src-record.log")"
    # (It gets its name only if it is whole: `restore` goes by its being there.)
    if ! on "$rkey" 'cat /root/cell/meta.json.gz' > "$O/src-meta.part" || ! gzip -t < "$O/src-meta.part"; then
        fail HARNESS "the source's fsmeta didn't come back whole"
    fi
    on "$rkey" 'cat /root/cell/volumes.json.gz' > "$O/src-volumes.json.gz" && gzip -t < "$O/src-volumes.json.gz" || fail HARNESS "the source's subvolumes didn't come back whole"
    mv "$O/src-meta.part" "$O/src-meta.json.gz"
    [[ ! -s $O/backup-start ]] || on "$rkey" 'cat /root/cell/changed' > "$O/src-changed" || fail HARNESS "the list of what changed on the source"
    took "fsmeta of the source" $((SECONDS - s)); down
fi
[[ $FROM != made ]] || { note HARNESS "no cell: only made, started and read"; exit; }
[[ -z $only ]] || { large=yes; note HARNESS "no cell: only backed up and read"; exit; }     # (no disk is needed any more)
if [[ -z $FROM ]]; then
    # Is there room for the restored disk?  It gets a third more than what is used, for
    # the hard links that come back as files of their own.  The source's disks have
    # been read, and go if they are in the way.
    room=$((${ROOM:-8} * 1024)) need=$(($(du -sm "$R" | cut -f1) + ${used:-0} * 4 / 3))
    if ((need > room)); then
        say "$need MiB are needed: the source's disks go"
        rm -f "${R:?}"/src?.qcow2; need=$(($(du -sm "$R" | cut -f1) + ${used:-0} * 4 / 3))
    fi
    printf 'used\t%s\nwork disk\t%s\nneeded\t%s\n' "$used" "$(du -sm "$R/work.qcow2" | cut -f1)" "$need" > "$O/mib"
    if ((need > room)); then
        [[ -n ${SSD:-} ]] || { large=yes; fail HARNESS "too large for the RAM disk: $need MiB are needed and $room reserved; not restored"; }
        s=$SECONDS
        mv "$R/work.qcow2" "$O/" || fail HARNESS "moving the work disk"
        ln -s "$O/work.qcow2" "$R/work.qcow2"
        took "ISO files to the SSD" $((SECONDS - s))
    fi
fi

# 4: the restore, in the steps that the page prints.
rescuer rescue --disk-serials "$serials" "${dsts[@]}" -- -drive "file=$R/work.qcow2,format=qcow2,if=virtio,readonly=on"
r media > "$O/media" 2>&1 || fail HARNESS "the media: $(tail -n 1 "$O/media")"
mkdir -p "$O/medium" "$O/judge"
(set -o pipefail; TMO=900 r keep | tar -xf - -C "$O/medium") || fail HARNESS "the media's records"
stage=LAYOUT
TMO=900 r layout; rc=$?; fetch
if ((rc != 0)); then
    c=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("code", "?"))' "$O/restore/layout-json.out" 2>/dev/null)
    fail REFUSED "$c: $(cat "$O"/restore/layout.{err,out} | grep . | head -n 1 | cut -c1-300)"
fi
on "$rkey" 'cat /root/cell/layout.json' > "$O/layout-draft.json" || fail HARNESS "copying the layout"
# Held against the dump, by the program that the unit tests use.
stage=HARNESS
LD_LIBRARY_PATH=$O/lzop PATH=$O/lzop:$PATH python3 -I -B "$CODE/mondo/tests/fixtures/layout/cut.py" "$O/medium" "$O/judge/$G" > "$O/cut.log" 2>&1 || fail HARNESS "cut.py: $(tail -n 1 "$O/cut.log")"
cp "$O/src-dump.json" "$O/judge/$G/dump.json"
BKO_MONDO_JUDGE=$O/judge "$BIN/mondo-judge" judge_these --ignored --nocapture > "$O/guesses.txt" 2>&1; rc=$?
((rc == 0 || rc == 101)) || fail HARNESS "judge_these ended with $rc"     # 101: the test failed, which judge.py tells
stage=LAYOUT
TMO=900 r accept || { fetch; fail LAYOUT "$(step_error)"; }
on "$rkey" 'cat /root/cell/layout.json' > "$O/layout.json" || fail HARNESS "copying the layout"
stage=LOAD
echo "${fit[*]}" > "$O/fit"
TMO=10800 r steps "${fit[@]}"; rc=$?; fetch
if ((rc != 0)); then
    why=$(step_error)
    case $(tail -n 1 "$O/restore/steps.tsv") in
    unpack*) stage=UNPACK ;;
    room$'\t'[47]$'\t'*) stage=ROOM why=$(grep " the files take about " "$O/restore/room.out" | grep -v ": they fit$" | head -n 1) ;;
    esac
    note "$stage" "$why"
    if [[ $more == 0 ]] && { [[ $stage == ROOM ]] || grep -qE "No space left|the files don't fit on" "$O"/restore/unpack.{err,out} 2>/dev/null; }; then
        write_result
        [[ $stage != ROOM ]] || say "the blank disks take $(du -ck "$R"/dst?.qcow2 | tail -n 1 | cut -f1) KiB"
        # With too few inodes, or no volume that --fit makes larger, it is of no use.
        ! grep -q "a larger disk alone doesn't help" "$O"/restore/{room.out,unpack.err} 2>/dev/null || exit 1
        # The words of the report, and as much larger as it says, 4 GiB at least.
        FIT=$(grep -ohE -- '--fit vd[a-z]=fill(-lv)?' "$O"/restore/{room.out,unpack.err} 2>/dev/null | head -n 1)
        MORE=$(grep -ohE 'at least [0-9]+ GiB larger' "$O"/restore/{room.out,unpack.err} 2>/dev/null | grep -oE '[0-9]+' | sort -n | tail -n 1)
        [[ -n $FIT || $stage != ROOM ]] || exit 1
        export MORE=$((${MORE:-0} > 4 ? MORE : 4)) FIT=${FIT:---fit vda=fill}; again
    fi
    exit 1
fi
# 5: the whole backup once more, and the files as they came out.
stage=UNPACK
TMO=5400 r check; rc=$?; fetch
((rc == 0 || rc == 4)) || fail HARNESS "$(step_error)"
s=$SECONDS
TMO=1800 r record /root/cell/meta.json.gz "${devs[@]}" > "$O/dst-record.log" 2>&1 || fail UNPACK "fsmeta of the target: $(tail -n 1 "$O/dst-record.log")"
if ! on "$rkey" 'cat /root/cell/meta.json.gz' > "$O/dst-meta.json.gz" || ! gzip -t < "$O/dst-meta.json.gz"; then
    fail HARNESS "the target's fsmeta didn't come back whole"
fi
on "$rkey" 'cat /root/cell/volumes.json.gz' > "$O/dst-volumes.json.gz" && gzip -t < "$O/dst-volumes.json.gz" || fail HARNESS "the target's subvolumes didn't come back whole"
took "fsmeta of the target" $((SECONDS - s))
# Where a file's mode or owner differs that was changed while Mondo ran, judge.py looks
# at what the archive has.
stage=HARNESS
some=$(python3 -I -B "$HERE/judge.py" sets "$O" "$T" 2> "$O/sets.err") || fail HARNESS "judge.py sets: $(tail -n 1 "$O/sets.err")"
if [[ -n $some ]]; then
    read -ra some <<< "$some"
    (set -o pipefail; TMO=900 r sets "${some[@]}" | tar -xf - -C "$O/medium") || fail HARNESS "the sets ${some[*]}"
fi
down

# 6 and 7: it alone, without the backup and without the rescue system.
stage=BOOT
up "$gkey" restored --snapshot "${fw[@]}" "${vars[@]}" "${sizes[@]}" "${dsts[@]:2}" "${dsts[1]}"
s=$SECONDS
for f in "$HERE/guest.sh" "$BIN/bko-holt"; do on "$gkey" "cat > /root/${f##*/} && chmod 755 /root/${f##*/}" < "$f" || fail HARNESS "copying ${f##*/}"; done
TMO=1500 on "$gkey" "/root/guest.sh state" > "$O/dst-state.txt" 2>&1 || fail BOOT "state of the restored system: $(tail -n 1 "$O/dst-state.txt")"
TMO=600 on "$gkey" "/root/bko-holt dump" > "$O/dst-dump.json" 2> "$O/dst-dump.err" || fail BOOT "dump of the restored system: $(tail -n 1 "$O/dst-dump.err")"
took "state and dump, restored" $((SECONDS - s)); down

# All differences, sorted into the document's classes.
stage=COMPARE
python3 -I -B "$HERE/judge.py" cell "$O" "$T" "$G" > "$O/comparison.txt" 2>&1; rc=$?
case $rc in 0) ;; 3) why=SILENT ;; 4) why=COMPARE ;; *) why=HARNESS ;; esac
((rc == 0)) || fail "$why" "$( (grep -E "^$why" "$O/comparison.txt" || tail -n 1 "$O/comparison.txt") | head -n 1 | cut -c1-300)"
stage=all result=PASS; say PASS
