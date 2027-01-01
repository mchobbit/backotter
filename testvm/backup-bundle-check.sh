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
# backup-bundle-check.sh RUN GUEST PACKAGE NEWER: the .deb or the .rpm
# (docs/design/distribution.md, "Built (DI2)"), and one of the same kind with
# a later version and other programs, both of stick/backup-tarball.sh --kinds:
#
#   WEAR_TAG=bko-backup:RUN:package ~/backotter-work/cmp-run.sh --reserve 10 4 \
#       testvm/backup-bundle-check.sh RUN debian13 backotter_0.2.0_amd64.deb backotter_0.2.1_amd64.deb
#
# GUEST: debian13 or ubuntu26-uefi (.deb), fedora44 or leap16 (.rpm); on
# Bigfoot debian13-arm64 (.deb) or fedora44-arm64 (.rpm), with arm64 packages
# and --reserve 9 4 (its RAM disk's most). The guest's own package manager
# does everything, on a file: install, remove, install; setup; an upgrade
# during a backup (rustic-bko stopped by a signal meanwhile); check, status,
# layout and restore as above, of that backup (of the next one where the root is
# read live: that one must end inconsistent); reinstall, downgrade, upgrade;
# a removal during a backup, refused; a removal; an install and setup after
# it; a purge; the tarball's copy, set up (made of NEWER's programs), with
# the package installed and removed beside it; a removal in a chroot (not
# ubuntu26-uefi, leap16). After each: the files, their sums (the packages'
# own, which backup-tarball.sh compared with its set), the timer, and what
# the package said. The guest's clock is set to 04:00 first, so that the
# timer's own backup, due after midnight, doesn't come between.
#
# Prints a line per check and at the end "RESULT: PASS SHA256" (the tarball's,
# or both packages') or "RESULT: FAIL"; logs in BKO_WORK/bundle-check/RUN
# (default).  Exit 0, 1 on a FAIL, 2 on bad usage.
set -uo pipefail
die() { echo "backup-bundle-check: $*" >&2; exit 2; }
[[ $# -ge 3 && $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ && $2 =~ ^[a-z0-9-]+$ ]] || die "usage: backup-bundle-check.sh RUN GUEST TARBALL | RUN GUEST PACKAGE NEWER"
RUN=$1 GUEST=$2 TAR=$3 NEWER=${4:-} KIND=tar
case $TAR in *.deb) KIND=deb ;; *.rpm) KIND=rpm ;; esac
if [[ $KIND == tar ]]; then [[ $# -eq 3 ]] || die "a tarball is checked alone"
else [[ $# -eq 4 && -f $NEWER && $NEWER == *."$KIND" ]] || die "a .$KIND needs a newer .$KIND after it"; fi
WORK=${BKO_WORK:-$HOME/backotter-work}
HERE=$(cd "$(dirname "$0")" && pwd)
[[ -f $TAR ]] || die "no $TAR"
name=$(basename "$TAR" .tar)
case $(uname -m) in x86_64) arch=amd64 ;; aarch64) arch=arm64 ;; *) die "this host is $(uname -m)" ;; esac
# Where the programs are, the command a person types, and the bko-backup that setup is run from.
B=/usr/local/lib/backotter C=/usr/local/sbin/bko-backup FROM=/root/$name/linux-$arch/bko-backup
if [[ $KIND == tar ]]; then
    [[ $name == backotter-backup-*-linux-$arch ]] || die "$TAR isn't backotter-backup-VERSION-linux-$arch.tar, this host's architecture"
else
    # The two arm64 guests on Bigfoot: its rules allow them here for DI2's proof only (user, 2026-12-28).
    B=/usr/libexec/backotter C=/usr/sbin/bko-backup FROM=$C
    # ENDS: what a backup is with package work meanwhile: "inconsistent" where the root is read live.
    # DOMAIN: the service's SELinux label, where SELinux is enforcing.
    ENDS=checked DOMAIN=""
    case $arch:$KIND:$GUEST in
        amd64:deb:debian13) ;;
        # (debian13-arm64's root is ext4, debian13's btrfs.)
        amd64:deb:ubuntu26-uefi | arm64:deb:debian13-arm64) ENDS=inconsistent ;;
        amd64:rpm:fedora44 | amd64:rpm:leap16 | arm64:rpm:fedora44-arm64) DOMAIN=system_u:system_r:unconfined_service_t:s0 ;;
        *) die "no $KIND proof on $GUEST on $arch: debian13, ubuntu26-uefi, on arm64 debian13-arm64 (.deb); fedora44, leap16, on arm64 fedora44-arm64 (.rpm)" ;;
    esac
    PARCH=$arch   # the architecture as the package names it
    [[ $KIND == deb ]] || PARCH=$(uname -m)
    [[ $KIND == deb ]] && re='^backotter(-staging)?_([0-9]+\.[0-9]+\.[0-9]+)_'$PARCH'\.deb$' || re='^backotter(-staging)?-([0-9]+\.[0-9]+\.[0-9]+)-1\.'$PARCH'\.rpm$'
    [[ $(basename "$TAR") =~ $re ]] && V1=${BASH_REMATCH[2]} && [[ $(basename "$NEWER") =~ $re ]] && V2=${BASH_REMATCH[2]} || die "$TAR, $NEWER: not backup-tarball.sh's names for $arch"
    [[ $V1 != "$V2" && $(printf '%s\n' "$V1" "$V2" | sort -V | tail -n 1) == "$V2" ]] || die "$NEWER isn't newer than $TAR"
fi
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
[[ $KIND == tar ]] || sha+=" $(sha256sum "$NEWER" | cut -d' ' -f1)"
SNAP="" fails=0
say() { echo "$*" | tee -a "$LOGS/report.txt"; }
ok() { say "ok    $*"; }
bad() { say "FAIL  $*"; fails=$((fails + 1)); }
end() { if [[ $fails == 0 ]]; then say "RESULT: PASS $sha"; exit 0; else say "RESULT: FAIL ($fails; logs in $LOGS)"; exit 1; fi; }
# step NAME WHAT [SECONDS] <SCRIPT: SCRIPT in the guest's sh; its output in LOGS/NAME.log; ends the run when it fails.
step() {
    local rc=0
    # (From a file there, not on sh's stdin: a program that reads its stdin would eat the rest.)
    T=${3:-1800} vm_ssh "cat >/root/bundle-step.sh && B=$B C=$C S=$SNAP ${STEP_ENV:-} sh /root/bundle-step.sh </dev/null" >"$LOGS/$1.log" 2>&1 || rc=$?
    if [[ $rc == 0 ]]; then ok "$2$(sed -n 's/^SAY / /p' "$LOGS/$1.log" | tr '\n' ' ')"
    else bad "$2: exit $rc: $(tail -n 3 "$LOGS/$1.log" | tr '\n' ' ' | cut -c1-600)"; end; fi
}
say "bundle check $RUN: $(basename "$TAR")${NEWER:+, $(basename "$NEWER")} ($sha) on $GUEST, $(uname -n), $(date -u +%FT%TZ)"
qemu-img create -q -f qcow2 "$T_/target.qcow2" 12G || die "no target disk"
vm_boot "$GUEST" "$PORT" "$LOGS" --snapshot --disk "$T_/target.qcow2" 2>"$LOGS/boot.err" || { bad "$GUEST boots: $(tail -n 2 "$LOGS/boot.err" | tr '\n' ' ')"; end; }
ok "$GUEST boots with a blank 12 GiB disk"
if [[ $KIND == tar ]]; then
    vm_put "$TAR" "/root/$name.tar" 644 || { bad "the tarball into the guest"; end; }
    step unpack "unpacked, its SHA256SUMS checks" <<EOS
set -e
cd /root; echo "$sha  $name.tar" | sha256sum -c --quiet -
tar -xf $name.tar; cd $name; sha256sum -c --quiet --strict SHA256SUMS
echo "SAY bko-backup \$(cat linux-$arch/VERSION), commit \$(cut -c1-12 linux-$arch/COMMIT), bko-holt's \$(cut -c1-12 linux-$arch/HOLT_COMMIT), rustic-bko \$(head -n 1 linux-$arch/rustic-commit | cut -c1-12)"
EOS
fi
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
setup_step() {  # NAME WHAT: with the same answers each time
    step "$1" "bko-backup setup --answers, $2" <<EOS
set -e
if [ ! -s /root/answers.json ]; then
    umask 077; head -c 24 /dev/urandom | base64 >/root/pw
    printf '{"format": "bko-backup-answers", "schema": 1, "target": {"kind": "local", "uuid": "%s"}, "password_file": "/root/pw", "keyboard": {"layout": "us"}, "recovery_key": false}\n' "\$(cat /root/target-uuid)" >/root/answers.json
fi
$FROM setup --answers /root/answers.json
EOS
}
run_step() {
    step run "bko-backup run: checked" 3600 <<'EOS'
set -e
$C run --json >/root/run.json
tr -d ' \n' </root/run.json | grep -q '"code":"checked"' || { cat /root/run.json; exit 1; }
EOS
}
# The repository and what is in it, by the installed programs; SNAP: the backup it must be (empty: the only one).
backup_steps() {
    step check "bko-backup check --full" 3600 <<'EOS'
$C check --full
EOS
    step status "bko-backup status --json: the repository readable" <<'EOS'
set -e
$C status --json >/root/status.json
tr -d ' \n' </root/status.json | grep -q '"readable":true' || { cat /root/status.json; exit 1; }
EOS
    step layout "bko-holt snapshot-layout reads the snapshot's own layout" <<'EOS'
set -e
mkdir -p /mnt/target; mount -o ro,noload "/dev/disk/by-uuid/$(cat /root/target-uuid)" /mnt/target
R=/mnt/target/backotter/machines/$(cat /var/lib/backotter/install-id)/repo
: >/root/empty.toml; mkdir -m 700 /root/layout
RUSTIC_PASSWORD_FILE=/root/pw $B/rustic-bko -P /root/empty.toml -r "$R" --no-progress --no-cache snapshots --json >/root/snaps.json
s=$(tr -d ' \n' </root/snaps.json | grep -oE '"id":"[0-9a-f]{64}"' | cut -d'"' -f4 | sort -u)
[ -z "$S" ] || s=$(tr -d ' \n' </root/status.json | grep -oE '"newest_checked":\{"id":"[0-9a-f]{64}"' | cut -d'"' -f6)
[ "$(echo "$s" | wc -l)" = 1 ] && [ -n "$s" ] && [ "$s" = "${S:-$s}" ] || { echo "snapshots: $s; want ${S:-one}"; exit 1; }
echo "$s" >/root/snap-id; echo "$R" >/root/repo
$B/bko-holt snapshot-layout /root/layout/layout.json --repo "$R" --password-file /root/pw --archiver $B/rustic-bko --snapshot "$s" --install-id "$(cat /var/lib/backotter/install-id)"
[ -s /root/layout/layout.json ]
echo "SAY snapshot $(cut -c1-8 /root/snap-id)"
EOS
    step restore "rustic-bko restore of the planted folder and /usr/lib/systemd: 0 differences" 3600 <<'EOS'
set -e
for w in "/root/bundle-planted planted" "/usr/lib/systemd systemd"; do
    set -- $w
    RUSTIC_PASSWORD_FILE=/root/pw $B/rustic-bko -P /root/empty.toml -r "$(cat /root/repo)" --no-progress --no-cache restore "$(cat /root/snap-id):$1" "/root/back-$2"
    sh /root/listing.sh "/root/back-$2" >"/root/back-$2.txt"
    diff "/root/$2.txt" "/root/back-$2.txt" || { echo "$1 came back changed"; exit 1; }
    echo "SAY $(wc -l <"/root/$2.txt") lines"
done
EOS
}

if [[ $KIND == tar ]]; then
    setup_step setup "from the unpacked folder"
    step installed "installed: the tarball's four, the links, the timer" <<EOS
set -e
cd /usr/local/lib/backotter; sha256sum -c --quiet --strict SHA256SUMS
for f in backotter-get bko-backup bko-holt rustic-bko; do cmp \$f /root/$name/linux-$arch/\$f; done
[ "\$(readlink -f /usr/local/sbin/bko-backup)" = /usr/local/lib/backotter/bko-backup ]
[ "\$(readlink -f /usr/local/bin/backotter-get)" = /usr/local/lib/backotter/backotter-get ]
[ "\$(systemctl is-enabled bko-backup.timer)" = enabled ]
EOS
    run_step
    backup_steps
    end
fi

# --- a package ------------------------------------------------------------
# What every step below starts with, in the guest's sh (B, C, S, KIND, ARCH, PARCH, V1, V2 and DOMAIN are set).
cat >"$T_/lib.sh" <<'EOL'
set -e
P=/var/tmp/bundle-package U=/etc/systemd/system SVC=bko-backup.service TMR=bko-backup.timer
UNITS="$U/$SVC $U/$TMR $U/timers.target.wants/$TMR /var/lib/systemd/timers/stamp-$TMR"
SETUP="BackOtter is installed. To set up backups of this computer, run: sudo bko-backup setup"
OFF="this computer's settings are here, but its daily backups are OFF."
STOPPED="BackOtter: this package's daily backups are stopped."
if [ "$KIND" = deb ]; then PM=apt OURS="$B $C /usr/bin/backotter-get /usr/share/doc/backotter/copyright /etc/needrestart/conf.d/backotter.conf"
else PM=zypper OURS="$B $C /usr/bin/backotter-get /usr/share/licenses/backotter/LICENSE"; command -v zypper >/dev/null || PM=dnf; fi
fail() { echo "$*"; exit 1; }
prop() { systemctl show "$SVC" -p "$1" --value; }
version() { if [ "$1" = 1 ]; then echo "$V1"; else echo "$V2"; fi; }

# pm WHAT [N]: the guest's own package manager, on package N; what it said to $P/said; its exit status.
pm() {
    rc=0 f=$P/${2:-}.$KIND
    case $PM-$1 in
        apt-install) set -- install "$f" ;;
        apt-reinstall) set -- install --reinstall "$f" ;;
        apt-downgrade) set -- install --allow-downgrades "$f" ;;
        zypper-install) set -- install --allow-unsigned-rpm "$f" ;;
        zypper-reinstall) set -- install -f --allow-unsigned-rpm "$f" ;;
        zypper-downgrade) set -- install --oldpackage --allow-unsigned-rpm "$f" ;;
        dnf-*install | dnf-downgrade) set -- "$1" "$f" ;;
        apt-remove | apt-purge) set -- "$1" backotter ;;
        *-remove | *-purge) set -- remove backotter ;;
        *) fail "pm $*" ;;
    esac
    case $PM in
        apt) DEBIAN_FRONTEND=noninteractive apt-get -y -o DPkg::Lock::Timeout=600 "$@" ;;
        dnf) dnf -y --disablerepo='*' "$@" ;;
        # (--no-remote: without it zypper fetches a repository that has no cache, --no-refresh or not.)
        zypper) zypper --non-interactive --no-refresh --no-remote "$@" ;;
    esac >"$P/said" 2>&1 || rc=$?
    cat "$P/said"; echo "$PM $*: exit $rc"
    return $rc
}
said() { grep -qF -- "$1" "$P/said" || fail "it didn't say: $1"; }
unsaid() { [ -s "$P/said" ] || fail "nothing is known of what it said"; ! grep -F -- "$1" "$P/said" || fail "it said that"; }

# there N: package N is installed whole, and the manager's own check has nothing to say.
there() {
    v=$(version "$1")
    for f in $OURS; do [ -e "$f" ] || fail "no $f"; done
    (cd "$B" && sha256sum backotter-get bko-backup bko-holt rustic-bko) | cmp - "$P/sums-$1" || fail "the programs in $B aren't package $1's"
    cmp "$B/SHA256SUMS" "$P/sums-$1" || fail "SHA256SUMS in $B isn't package $1's"
    [ "$(readlink -f "$C")" = "$B/bko-backup" ] && [ "$("$C" --version)" = "bko-backup $v" ] || fail "$C isn't bko-backup $v"
    [ "$(readlink -f /usr/bin/backotter-get)" = "$B/backotter-get" ] || fail "/usr/bin/backotter-get isn't the package's"
    if [ "$KIND" = deb ]; then
        [ "$(grep -c '  usr/libexec/backotter/' /var/lib/dpkg/info/backotter.md5sums)" = 5 ] || fail "dpkg has no sums to check by"
        o=$(dpkg -V backotter 2>&1) && [ -z "$o" ] || fail "dpkg -V: $o"
        o=$(dpkg-query -W -f '${Version} ${Status}' backotter) || fail "dpkg doesn't know backotter"
        case $o in "$v "*" ok installed") ;; *) fail "dpkg has backotter as: $o" ;; esac
    else
        o=$(rpm -V backotter 2>&1) && [ -z "$o" ] || fail "rpm -V: $o"
        o=$(rpm -q --qf '%{VERSION}' backotter) && [ "$o" = "$v" ] || fail "rpm has backotter $o"
    fi
    [ "$PM" != dnf ] || [ -L /usr/bin/bko-backup ] || fail "the link isn't in /usr/bin"
    [ -z "$DOMAIN" ] || { o=$(restorecon -nRv "$B" "$C" 2>&1) && [ -z "$o" ]; } || fail "restorecon: $o"
}
# gone: nothing of the package is there, and the manager doesn't know it.
gone() {
    for f in $OURS /usr/bin/bko-backup /usr/share/doc/backotter /usr/share/licenses/backotter; do absent "$f"; done
    if [ "$KIND" = deb ]; then o=$(LC_ALL=C dpkg -s backotter 2>&1) && fail "dpkg knows it: $o"; w="is not installed and no information"
    else o=$(LC_ALL=C rpm -q backotter 2>&1) && fail "rpm knows it: $o"; w="is not installed"; fi
    case $o in *"$w"*) ;; *) fail "the package manager can't tell: $o" ;; esac
}
absent() { [ ! -e "$1" ] && [ ! -L "$1" ] || fail "$1 is there"; }

units() { sha256sum "$U/$SVC" "$U/$TMR"; }
# timer_on FOLDER: the unit files are as setup left them ($P/units), start FOLDER's program, and the timer is on.
timer_on() {
    units | cmp - "$P/units" || fail "the unit files changed"
    [ "$(systemctl cat "$SVC" | sed -n 's/^ExecStart=//p')" = "/usr/bin/env $1/bko-backup run" ] || fail "the service doesn't start $1/bko-backup"
    [ "$(systemctl is-enabled "$TMR") $(systemctl is-active "$TMR")" = "enabled active" ] || fail "the timer isn't on"
}
ids() { cat /var/lib/backotter/install-id && tr -d ' \n' </var/lib/backotter/config.json | grep -oE '"repository_id":"[0-9a-f]{64}"'; }

drive() { mkdir -p /mnt/target; mount -o ro,noload "/dev/disk/by-uuid/$(cat /root/target-uuid)" /mnt/target; }
# repo ARGUMENT...: rustic-bko on the drive's repository, with a copy that stays when the package goes.
repo() {
    : >/root/empty.toml
    RUSTIC_PASSWORD_FILE=/root/pw "$P/tarball/linux-$ARCH/rustic-bko" -P /root/empty.toml \
        -r "/mnt/target/backotter/machines/$(cat /var/lib/backotter/install-id)/repo" --no-progress --no-cache "$@"
}
# state: the settings and the drive, every file with its mode, owner, time and sum.
state() { drive; sh /root/listing.sh /var/lib/backotter; sh /root/listing.sh /mnt/target; umount /mnt/target; }

# --- a backup by the timer's service
main() { echo "$(prop ExecMainPID) $(prop ExecMainStartTimestampMonotonic)"; }
procs() { g=$(prop ControlGroup); [ -z "$g" ] || cat "/sys/fs/cgroup$g/cgroup.procs" 2>/dev/null || :; }
over() { case $(prop ActiveState) in inactive | failed) return 0 ;; esac; return 1; }
begin() {
    over || fail "the service runs already"
    ls /var/log/backotter 2>/dev/null | LC_ALL=C sort >"$P/logs"
    rm -f "$P/held" "$P/result.json" "$P/snaps.json" "$P/ended"; : >"$P/looks"
    m=$(main) i=0
    systemctl start --no-block "$SVC"
    while [ "$(main)" = "$m" ]; do i=$((i + 1)); [ $i -lt 600 ] || fail "the service didn't start"; sleep 0.1; done
    main >"$P/main"
}
# looks WHEN: each of our programs that the service runs, once: PID, program, SHA-256, label, WHEN.
looks() {
    for q in $(procs); do
        e=$(readlink "/proc/$q/exe" 2>/dev/null) || continue
        n=${e% (deleted)}; n=${n##*/}
        case $n in bko-backup | bko-holt | rustic-bko) ;; *) continue ;; esac
        ! grep -q "^$q	$n	" "$P/looks" || continue
        s=$(sha256sum "/proc/$q/exe" 2>/dev/null | cut -d' ' -f1); l=$(cat "/proc/$q/attr/current" 2>/dev/null | tr -d '\0\n')
        # (One that ended or started another program meanwhile has no such file, or no memory.)
        [ "$(readlink "/proc/$q/exe" 2>/dev/null)" = "$e" ] && grep -q '^VmSize:' "/proc/$q/status" 2>/dev/null || continue
        printf '%s\t%s\t%s\t%s\t%s\n' "$q" "$n" "${s:--}" "${l:--}" "$1" >>"$P/looks"
    done
}
# hold: a backup begun, and stopped by a signal while rustic-bko copies.
hold() {
    head -c 536870912 /dev/urandom >/root/ballast; sync
    begin
    i=0
    while :; do
        for q in $(procs); do
            case $(readlink "/proc/$q/exe" 2>/dev/null) in */rustic-bko | */rustic-bko\ *) ;; *) continue ;; esac
            case " $(tr '\0' ' ' 2>/dev/null <"/proc/$q/cmdline") " in
                *" --help "*) ;;
                *" backup "*) kill -STOP "$q"; echo "$q" >"$P/held"; sleep 0.2; held; looks held; return 0 ;;
            esac
        done
        ! over || fail "the service ended before a backup was seen: $(journalctl -u "$SVC" -b --no-pager -o cat | tail -n 5)"
        i=$((i + 1)); [ $i -lt 20000 ] || fail "no backup seen"
        sleep 0.03
    done
}
held() { grep -q '^State:[[:space:]]*T' "/proc/$(cat "$P/held")/status" || fail "the backup isn't held any more"; }
# finish: the held backup let go; the service watched to its end, and what it left for the judge.
finish() {
    if [ -e "$P/held" ]; then held; kill -CONT "$(cat "$P/held")"; fi
    until over; do looks after; sleep 0.1; done
    [ "$(main)" = "$(cat "$P/main")" ] || fail "the service's main process was $(cat "$P/main"), and is $(main)"
    echo "$(prop Result) $(prop ExecMainStatus)" >"$P/ended"
    n=$(ls /var/log/backotter | LC_ALL=C sort | LC_ALL=C comm -13 "$P/logs" -)
    [ "$(echo "$n" | grep -c .)" = 1 ] || fail "not one new run: $n"
    cp "/var/log/backotter/$n/result.json" "$P/result.json"
    echo "SAY $(cat "$P/ended"), main process $(cut -d' ' -f1 "$P/main") to the end"
}

snaps() { drive; repo snapshots --json >"$P/snaps.json"; umount /mnt/target; }

# removed WHAT: a removal (WHAT: remove or purge) with backups set up.
removed() {
    for f in $UNITS; do [ -e "$f" ] || fail "no $f before the removal"; done
    state >"$P/state"
    grep -q '^password f ' "$P/state" && grep -q '/snapshots/' "$P/state" || fail "no password or no backup before the removal"
    pm "$1" || fail "the removal failed"
    said "$STOPPED"; said "BackOtter: your backups are untouched, and these stay on this computer:"
    gone; for f in $UNITS; do absent "$f"; done
    LC_ALL=C systemctl list-timers --all --no-pager >"$P/list" && grep -q 'timers listed' "$P/list" || fail "systemd's timers can't be listed"
    LC_ALL=C systemctl --failed --no-pager >"$P/list2" && grep -q 'units listed' "$P/list2" || fail "systemd's failed units can't be listed"
    ! grep -h bko-backup "$P/list" "$P/list2" || fail "systemd still names it"
    state | cmp - "$P/state" || fail "the settings or the drive changed"
    [ -s /var/lib/backotter/password ] || fail "no password file"
}
EOL
# judge LOGS/NAME WANT SUMS LABEL HELD: whether a backup ended as WANT, with
# only the programs of SUMS (and LABEL, if one is given), some of them started after it was
# HELD.  Prints its snapshot's ID and what was seen, or each reason why not (exit 1).
JUDGE=$(cat <<'EOP'
import json, sys
at, want, sums, label, held = sys.argv[1:]
no = []
def read(what):
    with open(f"{at}-{what}") as f:
        return f.read()
snaps = {}
def found(v):
    if "tree" in v and "id" in v:
        snaps[v["id"]] = v.get("tags") or []
    return v
json.loads(read("snaps.json"), object_hook=found)
r = json.loads(read("result.json"))
with open(sums) as f:
    sums = {n: h for h, n in (line.split() for line in f)}
said = (r.get("exit"), r.get("code"), read("ended").strip())
snap = r.get("snapshot")
tags = snaps.get(snap)
if tags is None:
    no.append(f"its snapshot {snap} isn't in the repository")
    tags = []
bad = [t for t in tags if t in ("bko-unchecked", "bko-damaged") or t.startswith(("partial:", "inconsistent:"))]
if want == "checked":
    if said != (0, "checked", "success 0") or r.get("checked") is not True:
        no.append(f"it ended {said}: {r.get('text')}")
    if bad or "bko-backup" not in tags:
        no.append(f"its tags: {tags}")
else:
    text = r.get("text") or ""
    if said != (1, "inconsistent", "exit-code 1") or not text.startswith("a package database moved while the root was read live (") or "couldn't" in text:
        no.append(f"it ended {said}, or for another reason: {text}")
    if sorted(bad) != ["bko-unchecked", "inconsistent:packages"]:
        no.append(f"its tags: {tags}")
looks = [line.split("\t") for line in read("looks").splitlines()]
for pid, name, got, lab, _ in looks:
    if got != sums.get(name):
        no.append(f"{name} (pid {pid}) ran SHA-256 {got}, not the one installed as the backup began")
    if label and lab != label:
        no.append(f"{name} (pid {pid}) had the label {lab}")
late = sum(w[4] == "after" for w in looks)
if not {"bko-backup", "rustic-bko"} <= {w[1] for w in looks}:
    no.append("no bko-backup or no rustic-bko was seen at work")
if held and want == "checked" and not late:
    no.append("no program was seen started after the backup was let go")
if no:
    sys.exit("\n".join(no))
print(snap, f"{r['code']}, {len(looks)} programs seen, {late} of them started later, each with the sums installed as it began"
      + (f", in {label}" if label else "") + f"; {len(snaps)} backups in the repository")
EOP
)
# judged NAME WANT N [held]: the backup that the last step ended, of package N's programs; sets SNAP.
judged() {
    local f why
    for f in result.json snaps.json ended looks; do
        vm_ssh "cat /var/tmp/bundle-package/$f" >"$LOGS/$1-$f" 2>"$LOGS/$1-fetch.err" || { bad "$1: no $f: $(tail -n 1 "$LOGS/$1-fetch.err")"; end; }
    done
    if why=$(python3 -I -c "$JUDGE" "$LOGS/$1" "$2" "$LOGS/sums-$3" "$DOMAIN" "${4:-}" 2>&1); then SNAP=${why%% *}; ok "$1: ended as it must: $why"
    else bad "$1: must end $2: $(tail -n 5 <<<"$why" | tr '\n' ' ' | cut -c1-900)"; end; fi
}

vm_ssh 'mkdir -m 755 /var/tmp/bundle-package' && vm_put "$T_/lib.sh" /root/package-lib.sh 644 && vm_put "$TAR" "/var/tmp/bundle-package/1.$KIND" 644 &&
    vm_put "$NEWER" "/var/tmp/bundle-package/2.$KIND" 644 || { bad "the packages into the guest"; end; }
STEP_ENV="GUEST=$GUEST KIND=$KIND ARCH=$arch PARCH=$PARCH V1=$V1 V2=$V2 DOMAIN=$DOMAIN"
step packages "the two packages: $V1 and $V2, no program the same" <<'EOS'
. /root/package-lib.sh
for n in 1 2; do
    f=$P/$n.$KIND
    if [ "$KIND" = deb ]; then
        o="$(dpkg-deb -f "$f" Package) $(dpkg-deb -f "$f" Version) $(dpkg-deb -f "$f" Architecture)" w="backotter $(version $n) $PARCH"
        for p in backotter-get bko-backup bko-holt rustic-bko; do echo "$(dpkg-deb --fsys-tarfile "$f" | tar -xO "./usr/libexec/backotter/$p" | sha256sum | cut -d' ' -f1)  $p"; done >$P/sums-$n
    else
        o=$(rpm -qp --qf '%{NAME} %{VERSION}-%{RELEASE} %{ARCH}' "$f") w="backotter $(version $n)-1 $PARCH"
        for p in backotter-get bko-backup bko-holt rustic-bko; do echo "$(rpm -qp --dump "$f" | awk -v p="/usr/libexec/backotter/$p" '$1 == p { print $4 }')  $p"; done >$P/sums-$n
    fi
    [ "$o" = "$w" ] || fail "package $n is $o, want $w"
    # (No bytes at all have a sum too.)
    [ "$(grep -v ^e3b0c44298fc1c14 $P/sums-$n | grep -cE '^[0-9a-f]{64}  (backotter-get|bko-backup|bko-holt|rustic-bko)$')" = 4 ] || fail "package $n's sums: $(cat $P/sums-$n)"
done
# (The script backotter-get may be the same in both.)
[ "$(cat $P/sums-1 $P/sums-2 | grep -v backotter-get | cut -d' ' -f1 | sort -u | wc -l)" = 6 ] || fail "the packages share a program: $(cat $P/sums-1 $P/sums-2)"
[ -z "$DOMAIN" ] || [ "$(getenforce)" = Enforcing ] || fail "SELinux isn't enforcing"
# The guest's own daily package work, out of the way.
for t in apt-daily apt-daily-upgrade dnf-makecache; do systemctl stop $t.timer 2>/dev/null || :; done
for s in apt-daily apt-daily-upgrade dnf-makecache; do
    i=0; while [ "$(systemctl is-active $s.service)" = activating ]; do i=$((i + 1)); [ $i -lt 900 ] || fail "$s still runs"; sleep 1; done
done
# Far from midnight, when the timer's own backup would come between (no clock change skips 04:00).
for s in systemd-timesyncd chronyd chrony ntpd ntpsec; do systemctl stop $s.service 2>/dev/null || :; done
date -s 04:00 >/dev/null; [ "$(date +%H)" = 04 ] || fail "the clock isn't set: $(date)"
! systemctl is-active systemd-timesyncd chronyd chrony ntpd ntpsec || fail "a time service still runs"
EOS
for n in 1 2; do vm_ssh "cat /var/tmp/bundle-package/sums-$n" >"$LOGS/sums-$n" || { bad "the packages' sums"; end; }; done
step install "1. installed: only its files, and the word on setup" <<'EOS'
. /root/package-lib.sh
absent /var/lib/backotter
pm install 1 || fail "the install failed"
said "$SETUP"; unsaid "$OFF"; there 1
[ "$(readlink -f "$(command -v bko-backup)")" = "$B/bko-backup" ] || fail "bko-backup isn't on the PATH"
for f in $UNITS /etc/cron.d/bko-backup /var/lib/backotter; do absent "$f"; done
EOS
step unused "2. removed before any setup, and installed again" <<'EOS'
. /root/package-lib.sh
pm remove || fail "the removal failed"
gone; unsaid "BackOtter:"
pm install 1 || fail "the install failed"
said "$SETUP"; unsaid "$OFF"; there 1
EOS
setup_step setup "3. from $C"
step timer "3. the timer starts the package's program; nothing in /usr/local" <<'EOS'
. /root/package-lib.sh
units >$P/units; ids >$P/ids; timer_on "$B"
absent /usr/local/lib/backotter; absent /usr/local/sbin/bko-backup
EOS
step upgrade "4. a backup by the timer's service, held while it copies; upgraded to $V2 without a word; let go" 3600 <<'EOS'
. /root/package-lib.sh
hold; pm install 2 || fail "the upgrade failed"
held; unsaid BackOtter; there 2; timer_on "$B"
if [ "$GUEST" = ubuntu26-uefi ]; then
    command -v needrestart >/dev/null || fail "no needrestart here: the question isn't answered"
    sed -n '/[Dd]eferred/,/^[[:space:]]*$/p' $P/said | grep -F bko-backup.service || fail "needrestart doesn't name bko-backup.service among those it puts off"
    echo "SAY needrestart put off the service's restart;"
fi
finish; there 2
# The tarball's folder, for step 11, and rustic-bko for these checks: these programs.
mkdir -p $P/tarball/linux-$ARCH; cp -p $B/* $P/tarball/linux-$ARCH/; rm $P/tarball/linux-$ARCH/SHA256SUMS
sed "s#  #  linux-$ARCH/#" $P/sums-2 >$P/tarball/SHA256SUMS; cd $P/tarball; sha256sum -c --quiet --strict SHA256SUMS
snaps
EOS
judged upgrade "$ENDS" 1 held
if [[ $ENDS != checked ]]; then
    run_step
    SNAP=$(vm_ssh 'cat /root/run.json' | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["snapshot"])')
    [[ $SNAP =~ ^[0-9a-f]{64}$ ]] || { bad "4. the next backup's snapshot isn't known: $SNAP"; end; }
fi
# 5.
backup_steps
S5=$SNAP
step again "6. reinstalled, downgraded, upgraded: no word, the timer as it was; and a word where the timer is missing" <<'EOS'
. /root/package-lib.sh
umount /mnt/target
for w in "reinstall 2" "downgrade 1" "install 2"; do
    pm $w || fail "$w failed"
    unsaid BackOtter; there "${w#* }"; timer_on "$B"
done
mv $U/$TMR $P/timer-away
pm reinstall 2 || fail "the reinstall failed"
said "$OFF"; unsaid "$SETUP"; there 2
mv $P/timer-away $U/$TMR; systemctl daemon-reload; timer_on "$B"
EOS
step refused "7. a removal during a backup: refused, nothing changed; the backup let go" 3600 <<'EOS'
. /root/package-lib.sh
hold
! pm remove || fail "it was removed"
said "BackOtter isn't removed: a backup, a check or setup is running now."; said "systemctl stop bko-backup.service"
unsaid "$STOPPED"; held; there 2; timer_on "$B"
finish; snaps; there 2; timer_on "$B"
EOS
judged refused "$ENDS" 2 held
step remove "8. removed: files, timer and stamp gone; settings, password and drive as they were" 3600 <<'EOS'
. /root/package-lib.sh
removed remove
EOS
step install-after "9. installed again: it says that the backups are off" <<'EOS'
. /root/package-lib.sh
pm install 2 || fail "the install failed"
said "$OFF"; unsaid "$SETUP"; there 2
EOS
setup_step setup-after "9. the same answers"
SNAP=$S5
step after "9. the same IDs; a backup by the service; step 5's is there beside it, and readable" 3600 <<'EOS'
. /root/package-lib.sh
ids | cmp - $P/ids || fail "another install ID or repository"
timer_on "$B"; begin; finish; snaps
n=$(tr -d ' \n' <$P/snaps.json | grep -oE '"id":"[0-9a-f]{64}"' | sort -u)
[ "$(echo "$n" | wc -l)" -ge 2 ] && echo "$n" | grep -q "\"$S\"" || fail "want $S and another: $n"
drive; repo restore "$S:/root/bundle-planted" /root/back-again; umount /mnt/target
sh /root/listing.sh /root/back-again | diff /root/planted.txt - || fail "the planted folder came back changed"
EOS
judged after checked 2
SNAP=""
step purge "10. purged (rpm: removed): as 8" 3600 <<'EOS'
. /root/package-lib.sh
removed purge
EOS
FROM=/var/tmp/bundle-package/tarball/linux-$arch/bko-backup
setup_step setup-tarball "11. from the tarball's folder"
step beside "11. the package installed beside the tarball's copy, and removed: that copy's timer goes on" <<'EOS'
. /root/package-lib.sh
L=/usr/local/lib/backotter
units >$P/units; timer_on $L
pm install 2 || fail "the install failed"
said "$SETUP"; unsaid "$OFF"; there 2; timer_on $L
pm remove || fail "the removal failed"
said "BackOtter: $U/$SVC is left as it is. It names the copy in $L."; unsaid "$STOPPED"
gone; timer_on $L
(cd $L && sha256sum backotter-get bko-backup bko-holt rustic-bko) | cmp - $P/sums-2 || fail "the tarball's copy changed"
begin; finish; snaps
EOS
judged beside checked 2
[[ $GUEST == ubuntu26-uefi || $GUEST == leap16 ]] || step chroot "12. installed and removed in a chroot: this system's own timer untouched" <<'EOS'
. /root/package-lib.sh
D=/run/bundle-chroot; mkdir $D; mount -t tmpfs -o size=1G,mode=755 bundle $D; mkdir $D/up $D/work $D/root
mount -t overlay bundle -o "lowerdir=/,upperdir=$D/up,workdir=$D/work" $D/root
[ ! -e $D/root/run/systemd ] || fail "the chroot has a /run/systemd"
mount -t proc proc $D/root/proc
for n in "null 3" "zero 5" "random 8" "urandom 9"; do set -- $n; [ -e "$D/root/dev/$1" ] || mknod -m 666 "$D/root/dev/$1" c 1 "$2"; done
cat >$D/root/root/in-chroot.sh <<'EOC'
. /root/package-lib.sh
pm install 2 || fail "the install failed"
there 2
sed -i "s#^ExecStart=.*#ExecStart=/usr/bin/env $B/bko-backup run#" $U/$SVC
for f in $UNITS; do [ -e "$f" ] || fail "no $f before the removal"; done
pm remove || fail "the removal failed"
said "$STOPPED"; gone; for f in $UNITS; do absent "$f"; done
EOC
DOMAIN="" chroot $D/root /bin/sh /root/in-chroot.sh
timer_on /usr/local/lib/backotter
umount $D/root/proc $D/root $D
EOS
[[ -z $DOMAIN ]] || step selinux "SELinux: enforcing to the end, no denial names BackOtter" <<'EOS'
. /root/package-lib.sh
[ "$(getenforce)" = Enforcing ] || fail "SELinux isn't enforcing"
{ cat /var/log/audit/audit.log 2>/dev/null || :; journalctl -b --no-pager -o cat; } >$P/audit
[ "$(grep -ac . $P/audit)" -gt 10 ] || fail "no audit log to read"
! grep -aE 'avc: +denied' $P/audit | grep -aE 'bko|backotter|program-[0-9]' || fail "denied"
EOS
end
