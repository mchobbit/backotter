#!/usr/bin/env bash
# A real Mondo backup of a system that we have no guest of, or by Mondo 3.3, and what
# bko-mondo makes of it (docs/design/mondo-testing.md, "Older systems and Mondo 3.3").
#
#   WEAR_TAG=mondo:RUN:NAME cmp-run.sh --reserve D M old.sh NAME PORT
#
# NAME is one of clouds.tsv, whose image is in IMAGES (cloud-fetch.sh): a throwaway
# machine is made from it, with a key of its own, and never published.  Or it is
# debian13-sv, made before by `cell.sh debian13-sv made`, whose disk is IMAGE: that one
# is backed up by Mondo 3.3.  PORT is one for ssh, on this host alone.
#
# Runs on a test host, not as root, from a copy of the work tree; FILES has recipe.sh's
# fixed set, and BIN bko-mondo and bko-holt, static.  The whole system is backed up; then,
# in the rescue system of cell.sh, the media are checked, a layout is asked for, and the
# files are unpacked onto one empty ext4 and compared with the source's.
#
# All goes to OUT/NAME.  `result` is one line:
#   READ      bko-mondo read it all, and each difference in the files has a known reason
#   COMPARE   one or more have none: comparison.txt
#             After either: how many known gaps there are, which are files of the source that
#             Mondo never saw (`known gap` in comparison.txt), and a layout that FAILED
#   BACKUP, CHECK, UNPACK or HARNESS, and why: that is where it ended
# `layout-result` says what became of the layout: made, refused, which is no failure, for
# with an old system it is right, or FAILED: bko-mondo ended in no way that it should.
# The page is in restore/layout.{out,err}.
#
#   ROOM=D    GiB in the RAM disk that were reserved (8): with more it ends
#   ISO=N     the ISO files are kept too, in OUT/NAME/iso, if they have no more than N MiB (0)
#   KEEP=N    after a failure the disks are kept in OUT/NAME/state if they have no more
#             than N MiB (5000)
set -u
G=${1:?NAME} export_port=${2:?PORT}
W=$HOME/backotter-work HERE=$(cd "$(dirname "$0")" && pwd) T=$(cd "$(dirname "$0")/.." && pwd)
FILES=${FILES:-$W/mondo-files} BIN=${BIN:-$(dirname "$T")/bin} IMAGES=${IMAGES:-$W/mondo-clouds}
R=/mnt/bko-ram/mondo-old-$G O=${OUT:-/bkoscratch/mondo-old}/$G WORK=/mnt/work RESC=/bkoscratch/holttest1d/rescuer
export SSH_PORT=$export_port TMPDIR=$R LC_ALL=C.UTF-8
GIB=$((1 << 30)) WORK_BYTES=34359738368 t0=$SECONDS vm="" watch="" key="" stage=HARNESS result="" also=""

# How each is backed up: another kind of set and another compressor each time.
mondo=3.2.2 star=""
case $G in
debian11) opts=(-s 4480m) ;;                                # afio, bzip2
rocky9) opts=(-R -G -3 -s 4480m) star=star ;;               # star, gzip
leap15.6) opts=(-Y -3 -s 4480m) ;;                          # afio, lzma
debian13-sv) opts=(-Y -3 -s 4480m) mondo=3.3 ;;             # afio, and -Y is xz there
*) echo "old.sh doesn't know $G"; exit 2 ;;
esac

say() { echo "$((SECONDS - t0)) s: $*" | tee -a "$O/times.txt"; }
fail() { result="$1: $2$also"; exit 1; }
on() { timeout "${TMO:-120}" ssh -q -i "$key" -p "$SSH_PORT" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
    -o ConnectTimeout=5 -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
alive() { [[ -n $vm ]] && kill -0 "$vm" 2>/dev/null; }
# up KEY LOG VM-RUN-ARG...: a machine, until it answers.
up() {
    local log=$2 i; key=$1; shift 2
    ! ss -ltnH | grep -q "127.0.0.1:$SSH_PORT " || fail HARNESS "port $SSH_PORT is in use"
    "$T/vm-run" --discard --cpus 4 --memory 4096 --serial-log "$O/$log-console.log" "$@" < /dev/null > "$O/$log-vm-run.log" 2>&1 &
    vm=$!; echo "$vm $key" > "$R/vm"
    for ((i = 0; i < 200; i++)); do
        ! TMO=8 on true || { alive || break; say "$log is up"; return; }
        alive || break; sleep 2
    done
    fail "$stage" "$log doesn't answer on SSH: $(tail -n 1 "$O/$log-vm-run.log" | cut -c1-200)"
}
down() {
    local i
    if alive; then
        TMO=20 on 'sync; nohup sh -c "sleep 1; poweroff" > /dev/null 2>&1 &'
        for ((i = 0; i < 150; i++)); do alive || break; sleep 1; done
        ! alive || { say "it doesn't switch off, and is killed"; kill "$vm" 2>/dev/null; }
    fi
    [[ -z $vm ]] || wait "$vm" 2>/dev/null
    vm=""; rm -f "${R:?}/vm"
}
# shellcheck disable=SC2329  # the trap's
finish() {
    [[ ! -e $O/over ]] || result="$stage: the RAM disk held $(cat "$O/over") MiB, more than the ${ROOM:-8} GiB reserved"
    down
    [[ -z $watch ]] || kill "$watch" 2>/dev/null
    say "${result:=HARNESS: old.sh ended early}"; echo "$result" > "$O/result"
    if [[ $result != READ* && $result != COMPARE* || $result == *FAILED* ]] && (($(du -sm "$R" | cut -f1) <= ${KEEP:-5000})); then
        mkdir -p "$O/state" && mv "$R"/{source,work}.qcow2 "$R"/key* "$O/state/" 2>/dev/null
    fi
    # By name: if something is left, rmdir says so and it stays to be looked at.
    rm -f "${R:?}"/{source,work,target,resc}.qcow2 "${R:?}"/{key,key.pub,nonic,seed.iso,user-data,meta-data}
    rmdir "$R"
}

[[ ! -e $O ]] || { echo "$O is there already"; exit 1; }
mkdir -p "$O" && mkdir "$R" || exit 1
trap finish EXIT
# The most that the RAM disk held.  Mondo asks some questions without end where nobody
# answers, and its log then fills the disk: so it is stopped, first Mondo alone, so that
# there is time to fetch the ends of the logs (log/tails), and then the machine.
(m=0; while sleep 5; do
    n=$(du -sm "$R" 2>/dev/null | cut -f1); ((${n:-0} > m)) || continue
    m=$n; echo "$m" > "$O/ram-mib"
    ((m <= ${ROOM:-8} * 1024)) || {
        echo "$m" > "$O/over"; mkdir -p "$O/log"; read -r _ key < "$R/vm"
        TMO=20 on "killall -STOP mondoarchive; tail -c 1M $WORK/log/mondoarchive /var/log/mondoarchive.log /var/log/mindi.log" > "$O/log/tails" 2>&1
        read -r pid _ < "$R/vm" && kill "$pid"; break
    }
done) & watch=$!

# The machine.
if [[ $mondo == 3.3 ]]; then
    gkey=$W/vms/debian13/id_ed25519
    [[ -f ${IMAGE:-} ]] || fail HARNESS "IMAGE has to be the disk that cell.sh $G made leaves"
    qemu-img create -q -f qcow2 -F qcow2 -b "$(realpath "$IMAGE")" "$R/source.qcow2" || fail HARNESS "no overlay on $IMAGE"
else
    IFS=$'\t' read -r _ url _ _ pin < <(grep "^$G"$'\t' "$HERE/clouds.tsv") || fail HARNESS "$G isn't in clouds.tsv"
    image=$(realpath "$IMAGES")/${url##*/} gkey=$R/key
    [[ $pin =~ ^[0-9a-f]{64}$ ]] || fail HARNESS "clouds.tsv has no SHA-256 for $G: cloud-fetch.sh says it"
    echo "$pin  $image" | sha256sum -c --quiet || fail HARNESS "$image isn't there, or not the one of clouds.tsv"
    size=$(qemu-img info --output=json "$image" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["virtual-size"])')
    qemu-img create -q -f qcow2 -F qcow2 -b "$image" "$R/source.qcow2" $((size > 10 * GIB ? size : 10 * GIB)) || fail HARNESS "no overlay on $image"
    # cloud-init's seed: root gets a key made for this run, and nobody a password.
    ssh-keygen -q -t ed25519 -N '' -C "$G" -f "$gkey" || fail HARNESS "no key"
    printf 'instance-id: %s\nlocal-hostname: %s\n' "$G" "${G//./-}" > "$R/meta-data"
    cat > "$R/user-data" << EOF
#cloud-config
disable_root: false
ssh_pwauth: false
users:
  - name: root
    lock_passwd: true
    ssh_authorized_keys: ["$(cat "$gkey.pub")"]
EOF
    xorriso -as mkisofs -quiet -V cidata -J -r -o "$R/seed.iso" "$R/user-data" "$R/meta-data" 2> "$O/seed.log" || fail HARNESS "no seed: $(tail -n 1 "$O/seed.log")"
    up "$gkey" first "$R/source.qcow2" -- -drive "file=$R/seed.iso,format=raw,if=virtio,readonly=on"
    # From now on it is a machine like any other, without the seed's disk.
    # shellcheck disable=SC2016  # the guest's $u
    TMO=600 on 'cloud-init status --wait; cloud-init status --long; touch /etc/cloud/cloud-init.disabled
        for u in apt-daily.timer apt-daily-upgrade.timer dnf-makecache.timer; do systemctl disable --now $u; done; true' > "$O/first.log" 2>&1 || fail HARNESS "the first start: $(tail -n 1 "$O/first.log")"
    down
fi
# (The machine knows it by its size, which no source has.)
qemu-img create -q -f qcow2 "$R/work.qcow2" $WORK_BYTES
up "$gkey" source --disk "$R/work.qcow2" "$R/source.qcow2"
on "set -- \$(lsblk -bdnro PATH,SIZE | awk '\$2 == $WORK_BYTES {print \$1}'); [ \$# = 1 ] && mkfs.ext4 -q -m 0 -L mondo-work \$1 && mkdir -p $WORK && mount -o discard \$1 $WORK && mkdir $WORK/recipe" ||
    fail HARNESS "no work disk, or more than one disk of its size"
for f in "$FILES"/*.* "$FILES"/busybox* "$HERE"/{recipe,facts,guest}.sh "$BIN/bko-holt"; do
    on "cat > $WORK/recipe/${f##*/}" < "$f" || fail HARNESS "copying ${f##*/}"
done
TMO=900 on 'bash -s' > "$O/prepare.log" 2>&1 << 'EOF' || fail HARNESS "preparing the machine: $(tail -n 1 "$O/prepare.log")"
set -x
# Debian's old releases go from its usual servers to its archive, backports first.  The lists
# there are past their date, so of those alone the date isn't checked; the signatures are.
archive() { sed -i -E "s,^(deb|deb-src) https?://($1)\.debian\.org/,\1 [check-valid-until=no] http://archive.debian.org/," $lists; }
if command -v apt-get; then
    lists=$(ls /etc/apt/sources.list /etc/apt/sources.list.d/*.list 2>/dev/null)
    # Of bullseye's security updates the usual server has the lists still, but not the files.
    ! grep -qx VERSION_CODENAME=bullseye /etc/os-release || archive security
    apt-get -q update || {
        sed -i '/backports/s/^deb/#&/' $lists
        apt-get -q update || { archive 'deb|security'; apt-get -q update || exit 1; }
    }
fi
# openSUSE hasn't got them all; guest.sh gives files to them.
getent group adm || groupadd -r adm || exit 1
getent passwd daemon || useradd -r daemon || exit 1
# Mindi 3.3 writes down how to make btrfs's subvolumes only if fstab has subvol= as the
# first option, as openSUSE does.
sed -i -E '/\sbtrfs\s/s/(\sbtrfs\s+)([^ \t]+),(subvol=[^ \t,]+)/\1\3,\2/' /etc/fstab
cat /etc/fstab; findmnt --verify || true     # only to be read
EOF
stage=BACKUP
TMO=3600 on "chmod 755 $WORK/recipe/*; WORK=$WORK MONDO=$mondo $WORK/recipe/recipe.sh install $star" > "$O/install.log" 2>&1 ||
    { rc=$?; on "tar -cf - -C $WORK log" | tar -xf - -C "$O"; fail BACKUP "Mondo isn't installed ($rc): $(tail -n 1 "$O/install.log")"; }
say "Mondo is installed"
stage=HARNESS
TMO=600 on "[ -e /srv/awkward ] || $WORK/recipe/guest.sh awkward" > "$O/awkward.log" 2>&1 || fail HARNESS "awkward files: $(tail -n 1 "$O/awkward.log")"
# (bko-holt may not know a system as old as these.)
TMO=600 on "$WORK/recipe/bko-holt dump" > "$O/holt-dump.json" 2> "$O/holt-dump.err" || say "bko-holt dump: exit $?, $(tail -n 1 "$O/holt-dump.err" | cut -c1-200)"
TMO=600 on "WORK=$WORK bash $WORK/recipe/facts.sh $WORK/facts" > "$O/facts.log" 2>&1 || fail HARNESS "facts.sh: $(tail -n 1 "$O/facts.log")"
on 'findmnt --json --list -o TARGET,SOURCE,FSTYPE,MAJ:MIN' > "$O/mounts.json" || fail HARNESS "findmnt"
on 'date +%s' > "$O/backup-start" || fail HARNESS "the time"
stage=BACKUP
TMO=7200 on "WORK=$WORK MONDO=$mondo $WORK/recipe/recipe.sh backup $G $(printf '%q ' "${opts[@]}")" > "$O/backup.log" 2>&1; rc=$?
[[ ! -e $O/over ]] || exit 1
say "$(tail -n 1 "$O/backup.log")"
on "cp /var/log/mondoarchive.log /var/log/mindi.log $WORK/log/; ls -l $WORK/iso > $WORK/log/iso; tar -cf - -C $WORK log facts" | tar -xf - -C "$O"
((rc == 0)) || fail BACKUP "$(tr -d '\033' < "$O/log/mondoarchive" | grep -aiE 'fatal|error|sorry' | tail -n 1 | cut -c1-300)"
stage=HARNESS
mib=$(on "du -sm $WORK/iso" | cut -f1); say "the ISO files have ${mib:=0} MiB"
if ((mib > 0 && mib <= ${ISO:-0})); then
    (set -o pipefail; TMO=1200 on "tar -cf - -C $WORK iso" | tar -xf - -C "$O") || fail HARNESS "copying the ISO files"
fi
on "rm -r $WORK/{tmp,scratch}; sync; fstrim $WORK; umount $WORK" || fail HARNESS "the work disk is busy"
down

# What bko-mondo makes of it: in the rescue system, which has no network but this ssh.
qemu-img create -q -f qcow2 -F qcow2 -b $RESC/rescuer.qcow2 "$R/resc.qcow2" || fail HARNESS "no rescue system"
qemu-img create -q -f qcow2 "$R/target.qcow2" $((20 * GIB))
echo "-nic none" > "$R/nonic"
# (Ubuntu's rescue system would wait for a DNS server; this is the Debian one.)
up "$W/vms/debian13/id_ed25519" rescue --qemu-options "$R/nonic" --disk "$R/source.qcow2" --disk "$R/target.qcow2" "$R/resc.qcow2" -- \
    -nic "user,ipv6=off,restrict=on,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$SSH_PORT-:22" \
    -drive "file=$R/work.qcow2,format=qcow2,if=virtio,readonly=on"
tar -cf - -C "$BIN" bko-mondo -C "$HERE" rescuer.sh volumes.py -C "$T/compare" fsmeta.py |
    on 'mkdir -p /root/cell && tar -xf - -C /root/cell --no-same-owner' || fail HARNESS "copying the tools"
r() { on /root/cell/rescuer.sh "$@"; }
get() {
    on "cat /root/cell/$1" > "$O/$2" || fail HARNESS "$2 didn't come back"
    [[ $2 != *.gz ]] || gzip -t < "$O/$2" || fail HARNESS "$2 didn't come back whole"
}
fetch() { (set -o pipefail; on 'tar -cf - -C /root/cell out' | tar -xf - -C "$O" --transform 's,^out,restore,') || fail HARNESS "what the steps wrote didn't come back whole"; }
last() { echo "$(tail -n 1 "$O/restore/steps.tsv" | tr '\t' ' '): $(cat "$O/restore/$1".{out,err} | grep . | tail -n 1 | cut -c1-300)"; }

TMO=1800 on "SINCE=$(cat "$O/backup-start") /root/cell/rescuer.sh record /root/cell/src.json.gz /dev/vdb" > "$O/src-record.log" 2>&1 || fail HARNESS "fsmeta of the source: $(tail -n 1 "$O/src-record.log")"
get src.json.gz src-meta.json.gz; get volumes.json.gz src-volumes.json.gz; get changed src-changed
r media > "$O/media" 2>&1 || fail HARNESS "the media: $(tail -n 1 "$O/media")"
mkdir "$O/medium"
(set -o pipefail; TMO=900 r keep | tar -xf - -C "$O/medium") || fail HARNESS "the media's records"
stage=CHECK
TMO=3600 r check; rc=$?; fetch
((rc == 0 || rc == 4)) || fail CHECK "$(last check-media)"
TMO=900 r layout; rc=$?; fetch
st=$(awk -F'\t' '$1 == "layout" {print $2}' "$O/restore/steps.tsv")
c=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("code", ""))' "$O/restore/layout-json.out" 2>/dev/null)
said=$(cat "$O"/restore/layout.{err,out} | grep . | head -n 1 | cut -c1-300)
case $rc:$st:$c in
0:[04]:*) get layout.json layout-draft.json; said=made ;;       # 4: something waits for a yes
*:3:?*) said="refused $c: $said" ;;
*) said="FAILED (status ${st:-none}, and $rc of rescuer.sh): $said" also="; the layout FAILED: layout-result" ;;
esac
echo "$said" > "$O/layout-result"; say "layout: $said"
stage=UNPACK
TMO=5400 r unpack /dev/vdc; rc=$?; fetch
((rc == 0)) || fail UNPACK "$(last unpack)"
get dst.json.gz dst-meta.json.gz
stage=HARNESS
some=$(python3 -I -B "$HERE/unpacked.py" sets "$O" "$T" 2> "$O/sets.err") || fail HARNESS "unpacked.py sets: $(tail -n 1 "$O/sets.err")"
if [[ -n $some ]]; then
    read -ra some <<< "$some"
    (set -o pipefail; TMO=900 r sets "${some[@]}" | tar -xf - -C "$O/medium") || fail HARNESS "the sets ${some[*]}"
fi
down
python3 -I -B "$HERE/unpacked.py" compare "$O" "$T" > "$O/comparison.txt" 2>&1
rc=$?
gaps=$(grep -c '^known gap' "$O/comparison.txt"); ((gaps == 0)) || also="; known gaps: $gaps$also"
case $rc in 0) result=READ$also ;; 4) result="COMPARE: $(grep -c ^COMPARE "$O/comparison.txt") kinds of difference without a known reason$also" ;; *) fail HARNESS "$(tail -n 1 "$O/comparison.txt" | cut -c1-300)" ;; esac
