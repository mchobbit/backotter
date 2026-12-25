#!/usr/bin/env bash
# One small real Mondo backup (-I /etc) of a test guest, for its records.
#
#   WEAR_TAG=mondo:RUN:GUEST cmp-run.sh --reserve 13 5 records.sh GUEST [mondoarchive OPTION...]
#
# Runs as m on a test host, from a copy of the work tree, with the fixed set
# of files (recipe.sh) in FILES and a static bko-holt in HOLT.  The guest
# starts from a fresh overlay in the RAM disk; its image is only read.  In
# one boot: Mondo is installed, bko-holt dumps the machine, facts.sh writes
# down what the backup leaves out, mondoarchive runs.  The results go to
# OUT/GUEST: `result` is MADE or BACKUP (Mondo made none) or HARNESS, and why.
#
# -G -3 (gzip) is added unless the options have -R, with which star is built, or another
# compressor: -Y, -L or -0.
# PREP, a shell command, runs in the guest first, for a change that Mondo or
# Mindi itself asks its user for; WITHOUT names wrappers of recipe.sh to leave
# out, for a control run; AS names the results then.  IMAGE is the disk of a made source
# of GUEST (cell.sh NAME made), and AS its name.
set -u
G=$1; shift
W=$HOME/backotter-work HERE=$(cd "$(dirname "$0")" && pwd) T=$(cd "$(dirname "$0")/.." && pwd)
FILES=${FILES:-$W/mondo-files} HOLT=${HOLT:-$W/mondo-files/bko-holt}
R=/mnt/bko-ram/mondo-s1-$G O=${OUT:-/bkoscratch/mondo-s1}/${AS:-$G}
KEY=$W/vms/$G/id_ed25519 WORK=/mnt/work t0=$SECONDS
export SSH_PORT=${SSH_PORT:-2790} TMPDIR=$R
opts=("$@"); star=""
case " $* " in *" -R "*) star=star ;; *" -Y "* | *" -L "* | *" -0 "*) ;; *) opts+=(-G -3) ;; esac

mkdir -p "$O" && mkdir "$R" || exit 1
say() { echo "$((SECONDS - t0)) s: $*" | tee -a "$O/times.txt"; }
guest() { timeout "${TMO:-120}" ssh -q -i "$KEY" -p "$SSH_PORT" -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 -o ServerAliveInterval=15 root@127.0.0.1 "$@"; }
vm=""
alive() { [[ -n $vm ]] && kill -0 "$vm" 2>/dev/null; }
# shellcheck disable=SC2329  # the trap's
finish() {
    local i
    # Only while it is there: once it is gone, the port can be another's VM.
    if alive; then
        TMO=20 guest poweroff
        for ((i = 0; i < 90; i++)); do alive || break; sleep 1; done
        ! alive || kill "$vm" 2>/dev/null
    fi
    [[ -z $vm ]] || wait "$vm" 2>/dev/null
    du -sm "$R" | sed 's/\t.*/ MiB in the RAM disk at the end/' >> "$O/times.txt"
    # By name: if vm-run left something, rmdir says so and it stays to be looked at.
    rm -f "$R"/disk?.qcow2 "$R/work.qcow2"; rmdir "$R"
}
trap finish EXIT
fail() { echo "$1: $2" | tee "$O/result"; exit 1; }

# The guest's disks, each below an overlay, and its firmware options.
imgs=("${IMAGE:-$W/vms/$G/$G.qcow2}") fw=() o=()
[[ ! -f $W/vms/$G/vm-run-options ]] || read -ra o < "$W/vms/$G/vm-run-options"
for ((i = 0; i < ${#o[@]}; i++)); do
    case ${o[i]} in
    --disk) d=${o[++i]}; [[ $d == /* ]] || d=$W/vms/$G/$d; imgs+=("$d") ;;
    *) fw+=("${o[i]}") ;;
    esac
done
disks=()
for i in "${!imgs[@]}"; do
    qemu-img create -q -f qcow2 -F qcow2 -b "${imgs[i]}" "$R/disk$i.qcow2" || fail HARNESS "no overlay on ${imgs[i]}"
    ((i == 0)) || disks+=(--disk "$R/disk$i.qcow2")
done
# The disk for the backup, the last one.  It has no serial number: vm-run would
# then give it a slot before the guest's own.  The guest knows it by its size.
qemu-img create -q -f qcow2 "$R/work.qcow2" 24696061952
run=("$T/vm-run" "${fw[@]}" --discard --cpus 4 --memory 4096 "${disks[@]}" --disk "$R/work.qcow2")
ss -ltnH | grep -q ":$SSH_PORT " && fail HARNESS "port $SSH_PORT is in use"
if [[ -f $W/vms/$G/console-passphrase ]]; then
    python3 "$T/console-boot.py" "$O/console.log" "$W/vms/$G/console-passphrase" -- "${run[@]}" "$R/disk0.qcow2" </dev/null >/dev/null 2>"$O/vm-run.log" &
else
    "${run[@]}" --serial-log "$O/console.log" "$R/disk0.qcow2" </dev/null >"$O/vm-run.log" 2>&1 &
fi
vm=$!
up=""; for ((i = 0; i < 150; i++)); do TMO=8 guest true && { up=1; break; }; alive || break; sleep 2; done
[[ -n $up ]] || fail HARNESS "$G doesn't answer on SSH"
alive || fail HARNESS "$G isn't there any more, and another answers at port $SSH_PORT"
say "$G is up on $(hostname -s)"

guest "d=\$(lsblk -bdnro PATH,SIZE | awk '\$2 == 24696061952 {print \$1}'); mkfs.ext4 -q \$d && mkdir -p $WORK && mount \$d $WORK && mkdir $WORK/recipe" || fail HARNESS "no work disk"
# (One by one: Rocky's minimal install has no tar.)
for f in "$FILES"/*.* "$FILES"/busybox* "$HERE"/recipe.sh "$HERE"/facts.sh "$HOLT"; do
    guest "cat > $WORK/recipe/${f##*/}" < "$f" || fail HARNESS "copying ${f##*/}"
done
guest "chmod 755 $WORK/recipe/*" 
if [[ -n ${PREP:-} ]]; then echo "$PREP" > "$O/prep"; guest "$PREP" > "$O/prep.out" 2>&1 || fail HARNESS "PREP failed"; fi
TMO=2400 guest "WORK=$WORK $WORK/recipe/recipe.sh install $star" > "$O/install.log" 2>&1
rc=$?; cat "$O/install.log" >> "$O/times.txt"
((rc == 0)) || { guest "tar -czf - -C $WORK log" > "$O/log.tgz"; fail BACKUP "Mondo isn't installed: $(grep recipe: "$O/install.log" | tail -n 1)"; }
say "Mondo is installed"

# From here on nothing changes in the guest but by Mondo itself.
TMO=600 guest "$WORK/recipe/bko-holt dump" > "$O/dump.json" 2> "$O/dump.err" || say "bko-holt dump: exit $?"
TMO=600 guest "WORK=$WORK bash $WORK/recipe/facts.sh $WORK/facts"
say "dump and facts"
TMO=2400 guest "WORK=$WORK WITHOUT='${WITHOUT:-}' $WORK/recipe/recipe.sh backup $G $(printf '%q ' "${opts[@]}") -I /etc -s 4480m" > "$O/backup.log" 2>&1
rc=$?; cat "$O/backup.log" >> "$O/times.txt"; say "mondoarchive, exit $rc"

# Mondo's own logs, whatever came of it; then the media.
guest "cp /var/log/mondoarchive.log /var/log/mindi.log /var/log/mindi.run $WORK/log/ 2>/dev/null; cp /etc/raidtab $WORK/log/raidtab-of-mondo 2>/dev/null; du -sm $WORK/* > $WORK/log/du; tar -cf - -C $WORK log facts" | tar -xf - -C "$O"
TMO=900 guest "tar -cf - -C $WORK iso" | tar -xf - -C "$O"
say "copied"
[[ $rc == 0 && -n $(ls "$O/iso") ]] || fail BACKUP "$(tr -d '\033' < "$O/log/mondoarchive" | grep -aiE 'fatal|error|sorry' | tail -n 1 | cut -c1-300)"
echo MADE | tee "$O/result"
