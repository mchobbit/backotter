#!/usr/bin/env bash
# Make a MidnightBSD 4.1 test guest by upgrading a 4.0.x guest from source,
# as MidnightBSD's 4.1 release notes and UPDATING describe: no stock install
# of 4.1.0 installs 4.1.0 (every 4.1.0 ISO, the dvd1 included, and the
# mirror's network sets carry 4.0.5's sets; docs/design/midnightbsd.md, "The
# mirror's 4.1.0 folder"), so the only installed 4.1 is one upgraded from
# stable/4.1's source.
#
# Usage: testvm/midnightbsd/src-upgrade.sh FROM_DIR WORK_DIR
#   e.g. src-upgrade.sh vms/midnightbsd4     vms/midnightbsd41
#        src-upgrade.sh vms/midnightbsd4-zfs vms/midnightbsd41-zfs
#
# FROM_DIR is a guest made by make-midnightbsd.sh (ufs or zfs): its
# midnightbsdN.qcow2 is only read (its "fresh-install" snapshot is copied out
# into a new standalone image), never booted or changed.  The upgrade runs on
# the copy:
#   1. The source: MidnightBSD/src at SRC_COMMIT, fetched on this host (one
#      commit, --depth 1, kept in SRC_REPO), checked to be on SRC_BRANCH (by
#      the branch's history, commits only) and to say SRC_VERSION in
#      sys/conf/newvers.sh.  It goes into the guest's /usr/src by git archive,
#      with a .gituprevision (gitup's file, which newvers.sh reads when the
#      tree has no .git) naming SRC_BRANCH-nCOUNT-HASH, as git would, so that
#      the kernel's version string is the release's: "MidnightBSD 4.1.0
#      stable/4.1-n14581-7c2a7f74a8".
#   2. The build, with BUILD_CPUS and BUILD_MEMORY, on a second, throwaway
#      disk (in SCRATCH_DIR) that holds /usr/src and /usr/obj: buildworld,
#      buildkernel (GENERIC), installkernel, reboot, etcupdate -p,
#      installworld, etcupdate -B, delete-old, reboot, delete-old-libs, and
#      mport upgrade if any package is installed (midnightbsd/
#      src-upgrade-guest.sh, which says how etcupdate's conflicts are
#      resolved).  Then a clean power-off.
#   3. A boot as the guest will be booted (2 CPUs, 2 GB, no build disk) to
#      check that the kernel and the userland say SRC_VERSION, the host name
#      set to GUEST_NAME, zpool trim on ZFS, a clean power-off, the image
#      compacted (qemu-img convert), and its snapshot "fresh-install".
# Stock, but for: the installworld runs in multi-user over ssh, not in
# single-user mode (UPDATING's [3]); /usr/src and /usr/obj are mounted from
# the build disk, so the finished guest has them empty, as a fresh install
# from base.txz has; on ZFS the upgrade is in place, in the running boot
# environment (no bectl), and the pool is not upgraded (zpool upgrade), so
# the boot blocks stay 4.0's.  /boot/kernel.old keeps the 4.0 kernel, as
# installkernel leaves it.
#
# Results, in WORK_DIR (M the version's first two numbers, e.g. 41):
#   midnightbsdM.qcow2    the guest's disk (as FROM_DIR's, 16 GiB), with a
#                         qcow2 snapshot "fresh-install" of the upgraded,
#                         cleanly shut down system
#   root-password, id_ed25519, .pub
#                         FROM_DIR's (the upgrade keeps root's password and
#                         authorized key)
#   source                what was built: commit, branch, version string
#   logs/                 the host's and the guest's logs: serial consoles,
#                         each step's log, etcupdate's status and conflicts,
#                         check-old lists, phases.tsv (each phase's start, end
#                         and seconds)
# The guest boots with vm-run's defaults (no vm-run-options).
#
# Resuming: each phase done is recorded in WORK_DIR/.upgrade-state; with
# RESUME=1, a run whose WORK_DIR has the image and that file goes on from the
# first phase not done (a fresh boot stands in for a reboot that didn't
# happen).  The build disk is kept when a run fails, for that.  A guest step
# that already wrote its exit status on the build disk (it finished after the
# host stopped waiting) isn't run again: an exit 0 is taken as done (its logs
# collected), any other fails the run as it would have.  A step with no exit
# status there is started again, with the newest src-upgrade-guest.sh (each
# step copies it in).
#
# Each guest step runs detached; the host polls it over ssh every 30 s, and
# gives up when no ssh login has worked for 20 minutes while QEMU runs (the
# guest's sshd broken, or the guest hung), rather than at the step's deadline.
#
# From the environment: SRC_COMMIT (full hash; default the 4.1.0 release's,
# below), SRC_BRANCH (stable/4.1), SRC_VERSION (4.1.0), SRC_URL (GitHub's
# MidnightBSD/src), SRC_REPO (a git directory for the fetched commit,
# default WORK_DIR/src.git; reused when it has it), SCRATCH_DIR (where the
# build disk goes, default WORK_DIR; e.g. /mnt/bko-ram/...), SCRATCH_SIZE
# (40G), BUILD_CPUS (6; also make's -j), BUILD_MEMORY (MB, 8192), GUEST_NAME
# (host name, mbsdM), SSH_PORT (default: a free one), RESUME.
#
# Needs: qemu-system-x86_64 with KVM, qemu-img, git, ssh, ss, and the network
# (GitHub).  Runs as an ordinary user in the kvm group.

set -euo pipefail

# The 4.1.0 release: the dvd1 ISO's live kernel is "MidnightBSD 4.1.0
# stable/4.1-n14581-7c2a7f74a8" (docs/design/midnightbsd.md); its full hash,
# the head of stable/4.1 on 2026-12-13, committed 2026-12-10.
RELEASE_COMMIT=7c2a7f74a85deaa62fccd9b36de6d95e60e5d653
SRC_COMMIT=${SRC_COMMIT:-$RELEASE_COMMIT}
SRC_BRANCH=${SRC_BRANCH:-stable/4.1}
SRC_VERSION=${SRC_VERSION:-4.1.0}
SRC_URL=${SRC_URL:-https://github.com/MidnightBSD/src}
SCRATCH_SIZE=${SCRATCH_SIZE:-40G}
BUILD_CPUS=${BUILD_CPUS:-6}
BUILD_MEMORY=${BUILD_MEMORY:-8192}

here=$(dirname "$(realpath "$0")")
die() { echo "src-upgrade: $*" >&2; exit 1; }
say() { echo "src-upgrade: $(date '+%F %T') $*"; }

[[ $# -eq 2 ]] || die "usage: $0 FROM_DIR WORK_DIR"
[[ $SRC_COMMIT =~ ^[0-9a-f]{40}$ ]] || die "SRC_COMMIT must be a full commit hash, not '$SRC_COMMIT'"
[[ $SRC_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "SRC_VERSION looks like 4.1.0, not '$SRC_VERSION'"
[[ $BUILD_CPUS =~ ^[1-9][0-9]*$ && $BUILD_MEMORY =~ ^[1-9][0-9]*$ ]] || die "BUILD_CPUS and BUILD_MEMORY are numbers"
from=$(realpath "$1")
mm=${SRC_VERSION%.*} mm=${mm/./}
guest_name=${GUEST_NAME:-mbsd$mm}
[[ $guest_name =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "GUEST_NAME '$guest_name' isn't a host name"
DISK=midnightbsd$mm.qcow2

from_disk=$(find "$from" -maxdepth 1 -name 'midnightbsd*.qcow2' | sort | head -n 1)
[[ -n $from_disk ]] || die "$from has no midnightbsd*.qcow2"
for f in id_ed25519 id_ed25519.pub root-password; do
    [[ -f $from/$f ]] || die "$from has no $f"
done
qemu-img snapshot -l "$from_disk" | awk '{ print $2 }' | grep -x fresh-install >/dev/null ||
    die "$from_disk has no snapshot fresh-install"

mkdir -p "$2"
work=$(realpath "$2")
cd "$work"
scratch_dir=$(realpath -m "${SCRATCH_DIR:-$work}")
mkdir -p "$scratch_dir" logs
SCRATCH=$scratch_dir/build-disk.qcow2
SRC_REPO=${SRC_REPO:-$work/src.git}
STATE=$work/.upgrade-state
if [[ -e $DISK ]]; then
    [[ ${RESUME:-} == 1 && -f $STATE ]] ||
        die "$work/$DISK already exists; move it away to rebuild (or RESUME=1 to go on with it)"
    say "resuming after: $(tr '\n' ' ' <"$STATE")"
else
    rm -f "$STATE"
fi
done_() { [[ -f $STATE ]] && grep -qx "$1" "$STATE"; }
mark() { echo "$1" >>"$STATE"; }
# phases.tsv: PHASE START END SECONDS
t0=0
begin() { t0=$SECONDS; say "$1 ..."; }
end() {
    local s=$((SECONDS - t0))
    printf '%s\t%s\t%s\t%s\n' "$1" "$(date -d "-$s sec" '+%F %T')" "$(date '+%F %T')" "$s" >>logs/phases.tsv
    say "$1 done ($((s / 3600))h$((s % 3600 / 60))m)"
}

# --- The source -----------------------------------------------------------------------
begin source
if ! git -C "$SRC_REPO" cat-file -e "$SRC_COMMIT^{commit}" 2>/dev/null; then
    rm -rf "$SRC_REPO"
    git init -q --bare "$SRC_REPO"
    say "fetching $SRC_URL $SRC_COMMIT (one commit) into $SRC_REPO"
    git -C "$SRC_REPO" fetch -q --depth 1 "$SRC_URL" "$SRC_COMMIT" ||
        die "could not fetch $SRC_COMMIT from $SRC_URL"
fi
# Whether the commit is on the branch, and its first-parent count (git's
# "n" number): from the branch's history, commits only (a few MB).
hist=$(mktemp -d -p "$scratch_dir" history.XXXXXX)
trap 'rm -rf "$hist"' EXIT
git init -q --bare "$hist"
git -C "$hist" fetch -q --filter=tree:0 "$SRC_URL" "+refs/heads/$SRC_BRANCH:refs/heads/b" ||
    die "could not fetch $SRC_BRANCH's history from $SRC_URL"
git -C "$hist" merge-base --is-ancestor "$SRC_COMMIT" b || die "$SRC_COMMIT is not on $SRC_BRANCH"
count=$(git -C "$hist" rev-list --first-parent --count "$SRC_COMMIT")
branch_head=$(git -C "$hist" rev-parse b)
rm -rf "$hist"
trap - EXIT
revision=$(git -C "$SRC_REPO" show "$SRC_COMMIT:sys/conf/newvers.sh" | sed -n 's/^REVISION="\(.*\)"$/\1/p')
[[ $revision == "$SRC_VERSION" ]] || die "$SRC_COMMIT's newvers.sh says REVISION=\"$revision\", not $SRC_VERSION"
git -C "$SRC_REPO" show "$SRC_COMMIT:bin/midnightbsd-version/midnightbsd-version.sh.in" |
    grep -x 'USERLAND_VERSION="@@REVISION@@"' >/dev/null ||
    die "$SRC_COMMIT's midnightbsd-version doesn't take newvers.sh's REVISION"
vcs="$SRC_BRANCH-n$count-${SRC_COMMIT:0:10}"
cat >source <<EOF
commit $SRC_COMMIT
branch $SRC_BRANCH (head $branch_head when built; commit $count on its first-parent line)
version $SRC_VERSION (sys/conf/newvers.sh REVISION)
kernel MidnightBSD $SRC_VERSION $vcs
url $SRC_URL
from $from_disk (snapshot fresh-install)
EOF
end source

# --- The copy -------------------------------------------------------------------------
if ! done_ copy; then
    begin copy
    rm -f "$DISK" "$SCRATCH"
    qemu-img convert -O qcow2 -l snapshot.name=fresh-install "$from_disk" "$DISK"
    cp -p "$from"/id_ed25519 "$from"/id_ed25519.pub "$from"/root-password .
    chmod 600 id_ed25519 root-password
    qemu-img create -q -f qcow2 "$SCRATCH" "$SCRATCH_SIZE"
    mark copy
    end copy
fi
[[ -f $SCRATCH ]] || done_ built || die "$SCRATCH, the build disk, is gone; start again"

# --- The guest ------------------------------------------------------------------------
# shellcheck source=../vm-lib.sh
. "$here/../vm-lib.sh"
cleanup() { vm_halt; }
trap cleanup EXIT
pick_port() {
    local p
    if [[ -n ${SSH_PORT:-} ]]; then echo "$SSH_PORT"; return; fi
    for _ in $(seq 50); do
        p=$((20000 + RANDOM % 10000))
        [[ -z $(ss -Hltn "sport = :$p" 2>/dev/null) ]] && { echo "$p"; return; }
    done
    die "no free port"
}
bootdir=""
boot() {   # NAME VM-RUN-OPTION...
    local name=$1 port; shift
    bootdir=logs/qemu-$(date +%m%d-%H%M%S)-$name
    port=$(pick_port)
    say "booting ($name) with $*; serial console in $work/$bootdir/serial.log"
    WORK=$work VM_IMAGE=$work/$DISK VM_IMAGE_KEY=$work/id_ed25519 \
        vm_boot "$name" "$port" "$bootdir" --discard "$@" || die "the guest didn't come up"
}
gsh() { vm_sh "$1"; }
# Reboot, and wait for the new boot (its kern.boottime) to answer.
reboot_guest() {
    local before after deadline=$((SECONDS + 1200))
    before=$(T=60 vm_ssh 'sysctl -n kern.boottime')
    say "rebooting"
    T=60 vm_ssh 'shutdown -r now' >/dev/null 2>&1 || true
    sleep 20
    until after=$(VM_SSH_CONNECT_TIMEOUT=10 T=30 vm_ssh 'sysctl -n kern.boottime' 2>/dev/null) &&
          [[ -n $after && $after != "$before" ]] && vm_owns_port; do
        kill -0 "$VM_PID" 2>/dev/null || die "QEMU exited during the reboot"
        [[ $SECONDS -lt $deadline ]] || die "the guest didn't come back from its reboot"
        sleep 10
    done
}
# Power off with shutdown -p, and wait for QEMU to exit on its own.
poweroff_guest() {
    local pid=$VM_PID deadline=$((SECONDS + 900))
    vm_owns_port || die "the guest's port isn't its QEMU's"
    say "powering off"
    T=60 vm_ssh 'shutdown -p now' >/dev/null 2>&1 || true
    while kill -0 "$pid" 2>/dev/null; do
        [[ $SECONDS -lt $deadline ]] || die "the guest didn't power off"
        sleep 5
    done
    wait "$pid" 2>/dev/null || true
    VM_PID=""
}
# The build disk: GPT, /usr/src (6 GB) and /usr/obj (the rest), UFS with TRIM
# (so that what the build deletes is freed in the disk image, under
# --discard), by label.  fsck -p first: a run that failed may have left the
# guest powered off hard (a clean file system is skipped at once).
mount_build_disk() {
    gsh 'set -e
mkdir -p /usr/src /usr/obj
mount | grep -q " on /usr/src (ufs" || { fsck -t ufs -p /dev/gpt/bkosrc; mount /dev/gpt/bkosrc /usr/src; }
mount | grep -q " on /usr/obj (ufs" || { fsck -t ufs -p /dev/gpt/bkoobj; mount /dev/gpt/bkoobj /usr/obj; }
test -f /usr/obj/bko/guest.sh'
}
collect_logs() {
    mkdir -p logs/guest
    T=600 vm_ssh 'tar -cf - -C /usr/obj/bko --exclude guest.sh .' | tar -xf - -C logs/guest ||
        echo "src-upgrade: couldn't copy the guest's logs" >&2
}
# Run src-upgrade-guest.sh's STEP in the guest, detached, and wait for its
# exit status (HOURS at most; no working ssh for 20 minutes fails it sooner).
# With RESUME=1, a STEP.rc already on the build disk is the step's status.
step() {   # STEP HOURS
    local s=$1 deadline=$((SECONDS + $2 * 3600)) rc="" last=$SECONDS ok=$SECONDS
    if [[ ${RESUME:-} == 1 ]]; then
        rc=$(T=60 vm_ssh "cat /usr/obj/bko/$s.rc 2>/dev/null || true") || die "could not look for $s's exit status"
        if [[ -n $rc ]]; then
            say "$s already ran in the guest (exit $rc): not running it again"
            collect_logs
            [[ $rc == 0 ]] || die "$s failed (exit $rc); see $work/logs/guest/$s.log"
            return 0
        fi
        T=60 vm_ssh "test -e /usr/obj/bko/$s.log" &&
            say "$s was started before but left no exit status: running it again"
    fi
    begin "$s"
    vm_put "$here/src-upgrade-guest.sh" /usr/obj/bko/guest.sh 755
    # daemon(8) keeps its own stdout and stderr: on the ssh session's, ssh
    # would wait for the whole step.
    T=60 vm_ssh "rm -f /usr/obj/bko/$s.rc && cd /usr/src && J=$BUILD_CPUS daemon -o /usr/obj/bko/$s.log /bin/sh /usr/obj/bko/guest.sh $s </dev/null >/dev/null 2>&1" ||
        die "could not start $s"
    while :; do
        sleep 30
        if rc=$(VM_SSH_CONNECT_TIMEOUT=20 T=60 vm_ssh "cat /usr/obj/bko/$s.rc 2>/dev/null || true" 2>/dev/null); then
            ok=$SECONDS
            [[ -n $rc ]] && break
        fi
        kill -0 "$VM_PID" 2>/dev/null || die "QEMU exited during $s"
        [[ $SECONDS -lt $deadline ]] || { collect_logs; die "$s didn't finish in $2 hours"; }
        if [[ $((SECONDS - ok)) -ge 1200 ]]; then
            collect_logs
            tail -n 5 "$bootdir/serial.log" 2>/dev/null | sed 's/^/src-upgrade: console: /' >&2 || true
            die "no ssh login to the guest has worked for 20 minutes during $s, though QEMU runs: its sshd likely takes no logins (e.g. a world installed under a running sshd) or the guest hung; see $work/$bootdir/serial.log.  $s may have finished in the guest: RESUME=1 boots it afresh and takes its exit status from the build disk"
        fi
        if [[ $((SECONDS - last)) -ge 900 ]]; then
            last=$SECONDS
            VM_SSH_CONNECT_TIMEOUT=20 T=60 vm_ssh "tail -n 1 /usr/obj/bko/$s.log" 2>/dev/null |
                cut -c1-160 | sed "s/^/src-upgrade: $s: /" || true
        fi
    done
    collect_logs
    [[ $rc == 0 ]] || die "$s failed (exit $rc); see $work/logs/guest/$s.log"
    end "$s"
}

if ! done_ built; then
    boot build --cpus "$BUILD_CPUS" --memory "$BUILD_MEMORY" --disk "$SCRATCH"
    gsh 'uname -a; midnightbsd-version -ku; df -h /' | tee -a logs/before.txt || true
    if ! done_ prep; then
        begin prep
        # The second disk must be the empty build disk, or one this script
        # partitioned (a failed earlier prep).
        # shellcheck disable=SC2016
        gsh 'set -e
test "$(sysctl -n kern.disks | tr " " "\n" | grep -c "^vtbd")" = 2
if gpart show vtbd1 >/dev/null 2>&1; then
    gpart show -l vtbd1 | grep -q bkosrc
    umount /usr/obj 2>/dev/null || true
    umount /usr/src 2>/dev/null || true
    gpart destroy -F vtbd1
fi
gpart create -s gpt vtbd1
gpart add -t mnbsd-ufs -l bkosrc -s 6G vtbd1
gpart add -t mnbsd-ufs -l bkoobj vtbd1
newfs -U -t /dev/gpt/bkosrc >/dev/null
newfs -U -t /dev/gpt/bkoobj >/dev/null
mkdir -p /usr/src /usr/obj
mount /dev/gpt/bkosrc /usr/src
mount /dev/gpt/bkoobj /usr/obj
mkdir /usr/obj/bko'
        vm_put "$here/src-upgrade-guest.sh" /usr/obj/bko/guest.sh 755
        say "copying the source into /usr/src"
        git -C "$SRC_REPO" archive --format=tar "$SRC_COMMIT" | T=3600 vm_ssh 'tar -xf - -C /usr/src' ||
            die "could not copy the source in"
        printf '%s:%s\n' "$SRC_BRANCH" "$vcs" | T=60 vm_ssh 'cat >/usr/src/.gituprevision'
        gsh "set -e; cd /usr/src; sh sys/conf/newvers.sh -v | grep -E '^(REVISION|VERSION)='" | tee -a logs/before.txt || true
        mark prep
        end prep
    else
        mount_build_disk
    fi
    if ! done_ build; then step build 16; mark build; fi
    if ! done_ installkernel; then
        step installkernel 2; mark installkernel
        reboot_guest; mount_build_disk
    fi
    if ! done_ installworld; then
        step installworld 3; mark installworld
        reboot_guest; mount_build_disk
    fi
    if ! done_ finish; then step finish 2; mark finish; fi
    gsh 'uname -a; midnightbsd-version -ku' | tee -a logs/after-build.txt || true
    collect_logs
    gsh 'umount /usr/obj && umount /usr/src'
    poweroff_guest
    mark built
fi

# --- The check boot, as the guest will be booted ---------------------------------------
if ! done_ checked; then
    begin check
    boot check
    # (midnightbsd-version has -k and -u, no -r.)
    out=$(gsh 'uname -r; midnightbsd-version -k; midnightbsd-version -u; uname -v')
    printf '%s\n' "$out" | tee logs/check.txt
    mapfile -t v <<<"$out"
    [[ ${v[0]} == "$SRC_VERSION" && ${v[1]} == "$SRC_VERSION" && ${v[2]} == "$SRC_VERSION" ]] ||
        die "the upgraded guest doesn't say $SRC_VERSION everywhere (logs/check.txt)"
    [[ ${v[3]} == *" $vcs "* ]] || echo "src-upgrade: warning: uname -v doesn't name $vcs" >&2
    gsh "set -e
sysrc hostname=$guest_name
if [ \"\$(df -T / | awk 'NR == 2 { print \$2 }')\" = zfs ]; then zpool trim -w zroot; fi"
    poweroff_guest
    if grep -aq 'was not properly dismounted' "$bootdir/serial.log"; then
        die "the check boot found a file system not cleanly unmounted"
    fi
    mark checked
    end check
fi

# --- The image ------------------------------------------------------------------------
trap - EXIT
if ! done_ snapshot; then
    rm -f "$DISK.compact"
    qemu-img convert -O qcow2 "$DISK" "$DISK.compact"
    mv "$DISK.compact" "$DISK"
    qemu-img snapshot -c fresh-install "$DISK"
    mark snapshot
fi
rm -f "$SCRATCH"
echo "Done: $work/$DISK ($(du -h "$DISK" | cut -f1) on disk), snapshot \"fresh-install\": MidnightBSD $SRC_VERSION $vcs"
