#!/usr/bin/env bash
# Make MidnightBSD 4.1.0's distribution sets (base.txz, kernel.txz, ... and
# their MANIFEST) from its source, as its release build makes them: no
# medium has them (every 4.1.0 ISO, and the mirror, carries 4.0.5's sets;
# docs/design/midnightbsd.md, "The mirror's 4.1.0 folder").
# midnightbsd-bootstrap.sh (testvm/realworld/) installs real hardware from
# them, as MidnightBSD's installer would from the ISO's.
#
# Usage: testvm/midnightbsd/make-dist.sh FROM_DIR OUT_DIR
#   e.g. make-dist.sh vms/midnightbsd41 ~/backotter-work/midnightbsd-dist
#        testvm/midnightbsd/make-dist.sh --check OUT_DIR
#   checks the sets a build left in OUT_DIR, and writes source and
#   SHA256SUMS, as a build does at its end.
#
# FROM_DIR is a 4.1 guest made by src-upgrade.sh: 4.1.0 builds itself in it.
# Its image is only read (vm-run --snapshot).  On a second, throwaway disk
# (in SCRATCH_DIR) go the source, MidnightBSD/src at SRC_COMMIT (checked and
# named as src-upgrade.sh does), and the build: buildworld, buildkernel
# (GENERIC), then release/Makefile's "ftp" target.  Nothing is taken from the
# guest's own system: the sets are installed from /usr/obj into an empty
# directory (distributeworld, distributekernel), so no host key, password,
# host name or log of the guest is in them; and the sets are searched for
# such files before they are handed over.
#
# Results, in OUT_DIR:
#   *.txz, MANIFEST       the sets, and the installer's list of them (SHA-256,
#                         number of files, description, on by default or not)
#   source                what was built: commit, branch, version string
#   SHA256SUMS            of all of these but itself
#   logs/                 the guest's step logs, its serial console
# A second run makes sets with the same files, not the same bytes: the
# archives hold the build's times.
#
# From the environment: SRC_REPO (a git directory for the fetched commit,
# default OUT_DIR/src.git; reused when it has it), SCRATCH_DIR (the build
# disk's directory, default OUT_DIR; e.g. /mnt/bko-ram/midnightbsd41-wt),
# SCRATCH_SIZE (40G), BUILD_CPUS (6; also make's -j), BUILD_MEMORY (MB,
# 8192), SSH_PORT (default: a free one).  vm-run --snapshot keeps the build
# disk's data in a deleted file in TMPDIR, not in SCRATCH_DIR: with 8 CPUs and
# 9 GiB of memory it took about 20 GiB there and 2 hours (2026-12-27: 101 min
# for the world and the kernel, 8 for the sets).  Needs what src-upgrade.sh
# needs.

set -euo pipefail

# As src-upgrade.sh's: the 4.1.0 release's commit.
SRC_COMMIT=7c2a7f74a85deaa62fccd9b36de6d95e60e5d653
SRC_BRANCH=stable/4.1
SRC_VERSION=4.1.0
SRC_URL=${SRC_URL:-https://github.com/MidnightBSD/src}
SCRATCH_SIZE=${SCRATCH_SIZE:-40G}
BUILD_CPUS=${BUILD_CPUS:-6}
BUILD_MEMORY=${BUILD_MEMORY:-8192}

here=$(dirname "$(realpath "$0")")
die() { echo "make-dist: $*" >&2; exit 1; }
say() { echo "make-dist: $(date '+%F %T') $*"; }

[[ $# -eq 2 ]] || die "usage: $0 FROM_DIR OUT_DIR | --check OUT_DIR"
check=
[[ $1 != --check ]] || check=1
[[ $BUILD_CPUS =~ ^[1-9][0-9]*$ && $BUILD_MEMORY =~ ^[1-9][0-9]*$ ]] || die "BUILD_CPUS and BUILD_MEMORY are numbers"
if [[ -n $check ]]; then
    [[ -s $2/MANIFEST ]] || die "$2 has no MANIFEST: no build's sets"
else
    from=$(realpath "$1")
    from_disk=$from/midnightbsd41.qcow2
    [[ -f $from_disk && -f $from/id_ed25519 ]] || die "$from has no midnightbsd41.qcow2 and id_ed25519"
    mkdir -p "$2"
fi
out=$(realpath "$2")
[[ -n $check || ! -e $out/MANIFEST ]] || die "$out has sets already; move them away to rebuild"
scratch_dir=$(realpath -m "${SCRATCH_DIR:-$out}")
mkdir -p "$scratch_dir" "$out/logs"
SCRATCH=$scratch_dir/dist-build-disk.qcow2
[[ ! -e $SCRATCH ]] || die "$SCRATCH is there: another run's, or one that failed; delete it if it is yours"
SRC_REPO=${SRC_REPO:-$out/src.git}

# --- The source, as src-upgrade.sh has it -----------------------------------------------
if ! git -C "$SRC_REPO" cat-file -e "$SRC_COMMIT^{commit}" 2>/dev/null; then
    [[ ! -e $SRC_REPO ]] || die "$SRC_REPO is there without $SRC_COMMIT"
    git init -q --bare "$SRC_REPO"
    say "fetching $SRC_URL $SRC_COMMIT (one commit) into $SRC_REPO"
    git -C "$SRC_REPO" fetch -q --depth 1 "$SRC_URL" "$SRC_COMMIT" || die "could not fetch $SRC_COMMIT from $SRC_URL"
fi
hist=$(mktemp -d -p "$scratch_dir" history.XXXXXX)
trap 'rm -rf "$hist"' EXIT
git init -q --bare "$hist"
git -C "$hist" fetch -q --filter=tree:0 "$SRC_URL" "+refs/heads/$SRC_BRANCH:refs/heads/b" ||
    die "could not fetch $SRC_BRANCH's history from $SRC_URL"
git -C "$hist" merge-base --is-ancestor "$SRC_COMMIT" b || die "$SRC_COMMIT is not on $SRC_BRANCH"
count=$(git -C "$hist" rev-list --first-parent --count "$SRC_COMMIT")
rm -rf "$hist"
trap - EXIT
revision=$(git -C "$SRC_REPO" show "$SRC_COMMIT:sys/conf/newvers.sh" | sed -n 's/^REVISION="\(.*\)"$/\1/p')
[[ $revision == "$SRC_VERSION" ]] || die "$SRC_COMMIT's newvers.sh says REVISION=\"$revision\", not $SRC_VERSION"
vcs="$SRC_BRANCH-n$count-${SRC_COMMIT:0:10}"

# --- The sets, checked --------------------------------------------------------------------
check_sets() {
    cd "$out"
    awk -F'\t' '{ print $2 "  " $1 }' MANIFEST | sha256sum -c --quiet - || die "the sets don't match their MANIFEST"
    for s in base kernel; do grep -q "^$s.txz	" MANIFEST || die "MANIFEST has no $s.txz"; done
    u=$(tar -xOf base.txz ./bin/midnightbsd-version | sed -n 's/^USERLAND_VERSION="\(.*\)"$/\1/p')
    [[ $u == "$SRC_VERSION" ]] || die "base.txz's userland is \"$u\", not $SRC_VERSION"
    tar -xOf kernel.txz ./boot/kernel/kernel | LC_ALL=C grep -a -o "MidnightBSD $SRC_VERSION $vcs" >/dev/null ||
        die "kernel.txz's kernel isn't MidnightBSD $SRC_VERSION $vcs"
    # Nothing of the build guest: no host key, host id, authorized key or log.
    bad=$(for t in *.txz; do tar -tf "$t"; done | grep -E '/(ssh_host_[^/]*|hostid|machine-id|authorized_keys|bsdinstall_log|fbreceipt)$' |
        grep -v '/rc\.d/hostid$' || true)
    [[ -z $bad ]] || die "the sets hold what no release does: $bad"
    tar -xOf base.txz ./etc/master.passwd | awk -F: '$1 == "root" && $2 != "" { exit 1 }' || die "base.txz's root has a password"
    cat >source <<END
commit $SRC_COMMIT
branch $SRC_BRANCH (commit $count on its first-parent line)
version $SRC_VERSION
kernel MidnightBSD $SRC_VERSION $vcs
url $SRC_URL
made by testvm/midnightbsd/make-dist.sh ($(date -u +%FT%TZ)): buildworld, buildkernel, release/Makefile's "ftp"
END
    sha256sum ./*.txz MANIFEST source | sed 's|\./||' >SHA256SUMS
    say "Done: $out ($(du -ch ./*.txz | tail -n 1 | cut -f1)): MidnightBSD $SRC_VERSION $vcs"
}
if [[ -n $check ]]; then check_sets; exit 0; fi

# --- The guest --------------------------------------------------------------------------
# shellcheck source=../vm-lib.sh
. "$here/../vm-lib.sh"
cleanup() { vm_halt; }
trap cleanup EXIT
port=${SSH_PORT:-}
if [[ -z $port ]]; then
    for _ in $(seq 50); do
        port=$((20000 + RANDOM % 10000))
        [[ -n $(ss -Hltn "sport = :$port" 2>/dev/null) ]] || break
    done
fi
qemu-img create -q -f qcow2 "$SCRATCH" "$SCRATCH_SIZE"
say "booting a throwaway copy of $from_disk"
WORK=$out VM_IMAGE=$from_disk VM_IMAGE_KEY=$from/id_ed25519 \
    vm_boot dist "$port" "$out/logs" --snapshot --discard --cpus "$BUILD_CPUS" --memory "$BUILD_MEMORY" --disk "$SCRATCH" ||
    die "the guest didn't come up"
ver=$(vm_ssh 'midnightbsd-version -u')
[[ $ver == "$SRC_VERSION" ]] || die "the guest is $ver, not $SRC_VERSION"
# shellcheck disable=SC2016
vm_sh 'set -e
test "$(sysctl -n kern.disks | tr " " "\n" | grep -c "^vtbd")" = 2
if gpart show vtbd1 >/dev/null 2>&1; then echo "vtbd1 is not the empty build disk" >&2; exit 1; fi
gpart create -s gpt vtbd1
gpart add -t mnbsd-ufs -l bkosrc -s 6G vtbd1
gpart add -t mnbsd-ufs -l bkoobj vtbd1
newfs -U -t /dev/gpt/bkosrc >/dev/null
newfs -U -t /dev/gpt/bkoobj >/dev/null
mkdir -p /usr/src /usr/obj
mount /dev/gpt/bkosrc /usr/src
mount /dev/gpt/bkoobj /usr/obj
mkdir /usr/obj/bko'
vm_put "$here/make-dist-guest.sh" /usr/obj/bko/guest.sh 755
say "copying the source into /usr/src"
git -C "$SRC_REPO" archive --format=tar "$SRC_COMMIT" | T=3600 vm_ssh 'tar -xf - -C /usr/src' || die "could not copy the source in"
printf '%s:%s\n' "$SRC_BRANCH" "$vcs" | T=60 vm_ssh 'cat >/usr/src/.gituprevision'

# step STEP HOURS: make-dist-guest.sh's STEP, detached, and its exit status.
step() {
    local s=$1 deadline=$((SECONDS + $2 * 3600)) rc="" ok=$SECONDS t0=$SECONDS
    say "$s ..."
    T=60 vm_ssh "cd /usr/src && J=$BUILD_CPUS daemon -o /usr/obj/bko/$s.log /bin/sh /usr/obj/bko/guest.sh $s </dev/null >/dev/null 2>&1" ||
        die "could not start $s"
    while [[ -z $rc ]]; do
        sleep 30
        if rc=$(VM_SSH_CONNECT_TIMEOUT=20 T=60 vm_ssh "cat /usr/obj/bko/$s.rc 2>/dev/null || true" 2>/dev/null); then ok=$SECONDS; fi
        kill -0 "$VM_PID" 2>/dev/null || die "QEMU exited during $s"
        [[ $SECONDS -lt $deadline ]] || die "$s didn't finish in $2 hours"
        [[ $((SECONDS - ok)) -lt 1200 ]] || die "no ssh login to the guest has worked for 20 minutes during $s"
    done
    T=600 vm_ssh "cat /usr/obj/bko/$s.log" >"$out/logs/$s.log" || true
    [[ $rc == 0 ]] || die "$s failed (exit $rc); see $out/logs/$s.log"
    say "$s done ($(((SECONDS - t0) / 60)) min; on the build disk: $(vm_ssh "df -h /usr/src /usr/obj | awk 'NR > 1 { print \$6, \$3 }' | xargs" || true))"
}
step build 16
step dist 4

# --- The sets, out of the guest ----------------------------------------------------------
vm_ssh 'tar -cf - -C /usr/obj/bko/ftp .' | tar -xf - -C "$out"
vm_halt
trap - EXIT
rm -f "$SCRATCH"
check_sets
