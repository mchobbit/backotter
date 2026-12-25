#!/usr/bin/env bash
# backup-bundle-check.sh RUN GUEST TARBALL: bko-backup's release tarball
# proved on a guest (docs/design/bko-backup.md, BB13 part 2): the three
# assembled programs themselves, installed and used as a person would.  Run
# it once per architecture, on a KVM host of the tarball's, before a tarball
# is released:
#
#   WEAR_TAG=bko-backup:RUN:bundle ~/backotter-work/cmp-run.sh --reserve 6 4 \
#       testvm/backup-bundle-check.sh RUN debian13 backotter-backup-V-linux-amd64.tar
#
# (debian13-arm64 on bigfoot for linux-arm64.)  GUEST: a systemd Linux guest
# with ext4 and tar, in BKO_WORK/vms; nothing is written to its disk
# (vm-run --snapshot, in TMPDIR, which the reservation's RAM disk holds).
# PORT: the guest's ssh port here (default: a free one of 2692-2699).
#
# In the guest: the tarball unpacked and checked by its own SHA256SUMS; a
# blank second disk formatted ext4; `bko-backup setup --answers` from the
# unpacked folder; the installed three compared with the tarball's; `run
# --json` (must be exit 0, code checked); `check --full`; `status --json`;
# then from the repository, with the installed programs: bko-holt
# snapshot-layout of that snapshot, and rustic-bko restore of a planted
# folder (modes, owner, xattr, symlink, hard link, sparse and large file,
# times) and of /usr/lib/systemd, what is in each compared with the original:
# 0 differences.  A whole machine's restore is HoltTest2's (bko-holt and
# rustic-bko, the same bytes) and BB14's.
#
# Prints a line per check and at the end "RESULT: PASS TARBALL-SHA256" or
# "RESULT: FAIL"; logs in BKO_WORK/bundle-check/RUN (default).  Exit 0, 1 on
# a FAIL, 2 on bad usage.
set -uo pipefail
die() { echo "backup-bundle-check: $*" >&2; exit 2; }
[[ $# -eq 3 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $2 =~ ^[a-z0-9-]+$ ]] || die "usage: backup-bundle-check.sh RUN GUEST TARBALL"
RUN=$1 GUEST=$2 TAR=$3
WORK=${BKO_WORK:-$HOME/backotter-work}
HERE=$(cd "$(dirname "$0")" && pwd)
[[ -f $TAR ]] || die "no $TAR"
name=$(basename "$TAR" .tar)
case $(uname -m) in x86_64) arch=amd64 ;; aarch64) arch=arm64 ;; *) die "this host is $(uname -m)" ;; esac
[[ $name == backotter-backup-*-linux-$arch ]] || die "$TAR isn't backotter-backup-VERSION-linux-$arch.tar, this host's architecture"
[[ -d $WORK/vms/$GUEST ]] || die "no guest $GUEST in $WORK/vms"
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || TMPDIR=$([[ -d /mnt/bko-ram ]] && echo /mnt/bko-ram || echo /bkoscratch/tmp)
LOGS=$WORK/bundle-check/$RUN
[[ ! -e $LOGS ]] || die "$LOGS is there: another RUN"
mkdir -p "$LOGS" || die "can't make $LOGS"
T_=$(mktemp -d "$TMPDIR/bundle-check.$RUN.XXXXXX") || die "no scratch in $TMPDIR"
export TMPDIR=$T_
# shellcheck source=vm-lib.sh
. "$HERE/vm-lib.sh"
trap 'vm_halt >/dev/null 2>&1; rm -rf "$T_"' EXIT
trap 'exit 130' INT TERM HUP
if [[ -z ${PORT:-} ]]; then
    for PORT in 2692 2693 2694 2695 2696 2697 2698 2699 ""; do
        [[ -n $PORT ]] || die "no free port of 2692-2699 (PORT=N)"
        [[ -n $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] || break
    done
fi
sha=$(sha256sum "$TAR" | cut -d' ' -f1)
fails=0
say() { echo "$*" | tee -a "$LOGS/report.txt"; }
ok() { say "ok    $*"; }
bad() { say "FAIL  $*"; fails=$((fails + 1)); }
end() { if [[ $fails == 0 ]]; then say "RESULT: PASS $sha"; exit 0; else say "RESULT: FAIL ($fails; logs in $LOGS)"; exit 1; fi; }
# step NAME WHAT [SECONDS] <SCRIPT: SCRIPT in the guest's sh; its output in LOGS/NAME.log; ends the run when it fails.
step() {
    local rc=0
    # (From a file there, not on sh's stdin: a program that reads its stdin would eat the rest.)
    T=${3:-1800} vm_ssh 'cat >/root/bundle-step.sh && sh /root/bundle-step.sh </dev/null' >"$LOGS/$1.log" 2>&1 || rc=$?
    if [[ $rc == 0 ]]; then ok "$2$(sed -n 's/^SAY / /p' "$LOGS/$1.log" | tr '\n' ' ')"
    else bad "$2: exit $rc: $(tail -n 3 "$LOGS/$1.log" | tr '\n' ' ' | cut -c1-600)"; end; fi
}
say "bundle check $RUN: $name.tar ($sha) on $GUEST, $(uname -n), $(date -u +%FT%TZ)"
qemu-img create -q -f qcow2 "$T_/target.qcow2" 12G || die "no target disk"
vm_boot "$GUEST" "$PORT" "$LOGS" --snapshot --disk "$T_/target.qcow2" 2>"$LOGS/boot.err" || { bad "$GUEST boots: $(tail -n 2 "$LOGS/boot.err" | tr '\n' ' ')"; end; }
ok "$GUEST boots with a blank 12 GiB disk"
vm_put "$TAR" "/root/$name.tar" 644 || { bad "the tarball into the guest"; end; }
step unpack "unpacked, its SHA256SUMS checks" <<EOS
set -e
cd /root; echo "$sha  $name.tar" | sha256sum -c --quiet -
tar -xf $name.tar; cd $name; sha256sum -c --quiet --strict SHA256SUMS
echo "SAY bko-backup \$(cat linux-$arch/VERSION), commit \$(cut -c1-12 linux-$arch/COMMIT), bko-holt's \$(cut -c1-12 linux-$arch/HOLT_COMMIT), rustic-bko \$(head -n 1 linux-$arch/rustic-commit | cut -c1-12)"
EOS
step target "the blank disk formatted" <<'EOS'
set -e
d=
for n in /sys/block/*; do
    n=${n##*/}
    [ "$(cat /sys/block/$n/size)" = 25165824 ] || continue
    [ -z "$(ls -d /sys/block/$n/$n* 2>/dev/null)" ] && ! blkid "/dev/$n" >/dev/null 2>&1 || continue
    [ -z "$d" ] || { echo "two blank disks"; exit 1; }
    d=/dev/$n
done
[ -n "$d" ] || { echo "no blank 12 GiB disk"; exit 1; }
mkfs.ext4 -q -F -L bkotarget "$d"; udevadm settle 2>/dev/null || sleep 2
blkid -s UUID -o value "$d" >/root/target-uuid
echo "SAY $d $(cat /root/target-uuid)"
EOS
step plant "the folder to compare planted" <<'EOS'
set -e
p=/root/bundle-planted; mkdir -m 711 $p; cd $p
printf 'one\n' >plain; ln plain hard; ln -s ../nowhere link; chmod 4750 plain; chown 1234:4321 plain
dd if=/dev/urandom of=large bs=1M count=24 2>/dev/null
truncate -s 64M sparse; printf x | dd of=sparse bs=1 seek=33554432 conv=notrunc 2>/dev/null
mkdir -m 2775 "dir with a space"; : >"dir with a space/empty"; mkfifo fifo
python3 -c 'import os; os.setxattr("large", "user.bundle", b"check")' 2>/dev/null || setfattr -n user.bundle -v check large 2>/dev/null || echo "SAY (no tool to set an xattr)"
touch -d '2001-02-03 04:05:06.123456789' plain large; touch -h -d '2002-02-03 04:05:06' link; touch -d '2003-02-03 04:05:06' "dir with a space" .
cat >/root/listing.sh <<'EOL'
cd "$1" || exit 1
find . ! -type d -printf '%P %y %m %U:%G %n %s %T@ %l\n' | LC_ALL=C sort
find . -mindepth 1 -type d -printf '%P/ %y %m %U:%G %T@\n' | LC_ALL=C sort
find . -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum
if command -v getfattr >/dev/null; then find . -type f -print0 | LC_ALL=C sort -z | xargs -0 -r getfattr -h -d -m - 2>/dev/null
elif command -v python3 >/dev/null; then find . -type f -print0 | LC_ALL=C sort -z | xargs -0 -r python3 -c 'import os, sys
for f in sys.argv[1:]:
    for x in sorted(os.listxattr(f)): print("xattr", f, x, os.getxattr(f, x))'
else echo "xattrs not compared (no getfattr or python3)"; fi
EOL
sh /root/listing.sh $p >/root/planted.txt
echo "SAY $(grep -c -e bundle= -e user.bundle /root/planted.txt || :) xattr"
sh /root/listing.sh /usr/lib/systemd >/root/systemd.txt
EOS
step setup "bko-backup setup --answers, from the unpacked folder" <<EOS
set -e
umask 077; head -c 24 /dev/urandom | base64 >/root/pw
printf '{"format": "bko-backup-answers", "schema": 1, "target": {"kind": "local", "uuid": "%s"}, "password_file": "/root/pw", "keyboard": {"layout": "us"}, "recovery_key": false}\n' "\$(cat /root/target-uuid)" >/root/answers.json
/root/$name/linux-$arch/bko-backup setup --answers /root/answers.json
EOS
step installed "installed: the tarball's three, the link, the timer" <<EOS
set -e
cd /usr/local/lib/backotter; sha256sum -c --quiet --strict SHA256SUMS
for f in bko-backup bko-holt rustic-bko; do cmp \$f /root/$name/linux-$arch/\$f; done
[ "\$(readlink -f /usr/local/sbin/bko-backup)" = /usr/local/lib/backotter/bko-backup ]
[ "\$(systemctl is-enabled bko-backup.timer)" = enabled ]
EOS
step run "bko-backup run: checked" 3600 <<'EOS'
set -e
/usr/local/sbin/bko-backup run --json >/root/run.json
tr -d ' \n' </root/run.json | grep -q '"code":"checked"' || { cat /root/run.json; exit 1; }
EOS
step check "bko-backup check --full" 3600 <<'EOS'
/usr/local/sbin/bko-backup check --full
EOS
step status "bko-backup status --json: the repository readable" <<'EOS'
set -e
/usr/local/sbin/bko-backup status --json >/root/status.json
tr -d ' \n' </root/status.json | grep -q '"readable":true' || { cat /root/status.json; exit 1; }
EOS
step layout "bko-holt snapshot-layout reads the snapshot's own layout" <<'EOS'
set -e
mkdir -p /mnt/target; mount -o ro,noload "/dev/disk/by-uuid/$(cat /root/target-uuid)" /mnt/target
R=/mnt/target/backotter/machines/$(cat /var/lib/backotter/install-id)/repo B=/usr/local/lib/backotter
: >/root/empty.toml; mkdir -m 700 /root/layout
RUSTIC_PASSWORD_FILE=/root/pw $B/rustic-bko -P /root/empty.toml -r "$R" --no-progress --no-cache snapshots --json >/root/snaps.json
s=$(tr -d ' \n' </root/snaps.json | grep -oE '"id":"[0-9a-f]{64}"' | cut -d'"' -f4 | sort -u)
[ "$(echo "$s" | wc -l)" = 1 ] && [ -n "$s" ] || { echo "snapshots: $s"; exit 1; }
echo "$s" >/root/snap; echo "$R" >/root/repo
$B/bko-holt snapshot-layout /root/layout/layout.json --repo "$R" --password-file /root/pw --archiver $B/rustic-bko --snapshot "$s" --install-id "$(cat /var/lib/backotter/install-id)"
[ -s /root/layout/layout.json ]
echo "SAY snapshot $(cut -c1-8 /root/snap)"
EOS
step restore "rustic-bko restore of the planted folder and /usr/lib/systemd: 0 differences" 3600 <<'EOS'
set -e
B=/usr/local/lib/backotter
for w in "/root/bundle-planted planted" "/usr/lib/systemd systemd"; do
    set -- $w
    RUSTIC_PASSWORD_FILE=/root/pw $B/rustic-bko -P /root/empty.toml -r "$(cat /root/repo)" --no-progress --no-cache restore "$(cat /root/snap):$1" "/root/back-$2"
    sh /root/listing.sh "/root/back-$2" >"/root/back-$2.txt"
    diff "/root/$2.txt" "/root/back-$2.txt" || { echo "$1 came back changed"; exit 1; }
    echo "SAY $(wc -l <"/root/$2.txt") lines"
done
EOS
end
