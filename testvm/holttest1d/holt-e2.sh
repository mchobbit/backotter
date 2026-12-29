#!/usr/bin/env bash
# E2 steps 0-2 for one platform (docs/design/img-speed.md §8.2; I10): a cross-built
# bko-holt (holt-cross.sh) against the VM build of the same code (build-holt.sh), on
# a KVM test host, as m (freebsd, netbsd and illumos: I10; openbsd and dragonfly: I11):
#
#   holt-e2.sh PLATFORM VM_BIN CROSS_BIN OUT          (TMPDIR: a directory in the RAM disk)
#   holt-e2.sh --reserved NAME PLATFORM VM_BIN CROSS_BIN OUT
#             the same under cmp-run.sh --reserve HOLT_RESERVE M (HOLT_RESERVE default 8,
#             dragonfly 8.5; M the guest's MEM in GiB and 2; why those: "Room" below), TMPDIR
#             /mnt/bko-ram/t2e-NAME-PLATFORM, made before and removed after
#
#   step 0  holt_e2.py elf: the two ELF files' shapes (and the sysroot's symbol versions)  OUT/step0.txt
#   step 1  both binaries' `--version --json` in the guest, holt_e2.py api  OUT/step1.txt
#   step 2  holt's tests twice in the same guest boot, from one copy of the tree at the
#           path both builds name (TMPDIR/e2/, their CARGO_MANIFEST_DIR): cross-built here
#           (holt-cross.sh --tests, its executables put at the paths they were built at),
#           and built natively there by the guest's own Rust (cargo test --no-run), each
#           test binary run as root with --test-threads=2; holt_e2.py tests compares
#           them (OUT/cross/ and OUT/native/: tests.tsv NAME RC SECS, NAME.log, NAME.err)
#           and accepts no failure that holt-e2-accepted.md doesn't name  OUT/step2.txt
# The guest: a throwaway (-snapshot) copy of the image the VM build builds in,
# WORK/vms-bko-build/VM-rust.qcow2 (the test guest freebsd14, netbsd11 or openbsd8 with Rust
# and a C compiler), else of the test guest (dragonfly6 and omnios60, which have no build
# image), given Rust as build-holt.sh gives it (network).  Step 0 reads the sysroot of
# holt-cross.sh's guest, the same VM (illumos's omnios60 since 2026-12-19, gcc 15 as the VM
# build's; before, omnios58's gcc 14).  OUT/e2.txt: the three verdict lines.  Exit 0 when
# all three PASS, 1 when one fails, 2 refused.  HOLT_SRC (the holt
# tree, beside a docs/design/holt-json.md), HOLT_CROSS_CACHE and HOLT_RUST_TOOLCHAIN go to
# holt-cross.sh.  The guest takes a port of 2600-2689 under ht1-queue.sh's
# /tmp/bko-ht1-ports locks.  Step 3 (HoltTest2 side by side) runs from the Mac: holt_e2.py
# fetch and dumps (the module's docstring).
#
# Room (measured on czerny, 2026-12-29, holt at 11989e42c, 3752 lib tests).  Two things run out:
#   The RAM disk, 10 GiB on a small host.  QEMU pauses a guest whose -snapshot file finds it full:
#   ssh then loses the guest, and its console says nothing.  With debug information and
#   incremental's caches, the cross-built tests' target/ was 6.7 GiB (illumos's 7.2), and it stays
#   until the guest has its copies of the executables, 3.7 GiB (4.3); illumos's Rust install
#   writes 2.9 more.  ref-20261228T2253's netbsd, openbsd and illumos guests were lost so.
#   Without the two: 0.8 GiB and 0.6 (1.2 and 1.0).
#   The guest's memory.  rustc of the lib test alone takes 4.8 to 5.4 GiB with no debug
#   information (OpenBSD's data limit for root's ssh is 4 GiB: raised for the build), and that of
#   the lib, which cargo compiles beside it, 2.3.  A 4 GiB freebsd guest swapped for 36 minutes and
#   then killed it.  8 GiB with cargo's 4 jobs still lost 2 of 3 freebsd builds; with 2 jobs it
#   lost none, on any of the five systems, and no BSD swapped.
# Runs then wrote 2.0 to 4.8 GiB to the RAM disk (illumos the most; but for freebsd's, 2.2, with the
# lib's tests cut to 5 minutes a side), so D is 8.  dragonfly's is 8.5:
# 8.0 GiB with a quarter of the native lib tests to go, so about 8.7 in all, and cmp-run.sh keeps
# 1 GiB of the disk free beside D.  HAMMER2 writes each short-lived tree of the tests to new blocks.
# Tried there, and no help: hammer2 bulkfree between the tests (as much written), a tmpfs on /tmp
# (reading a directory gives another error, so a test fails that passes on HAMMER2), and higher
# limits of dirty data (the guest hung).  The scope's memory limit is D + M and counts the RAM
# disk's pages, so D has to cover them: at 3 + 6, ref-20261218-bsd5's guests were throttled until
# they stopped answering ssh.
set -uo pipefail

WORK=${BKO_WORK:-/home/m/backotter-work}
HERE=$(dirname "$(realpath "$0")")
die() { echo "holt-e2: $*" >&2; exit "${2:-2}"; }
# The guest's memory in MiB, --reserved's M with it, and the native build's cargo jobs ("Room").
MEM=8192 JOBS=2
NATIVE_T=1500   # seconds for the native build, which takes 131 to 240 there

if [[ ${1:-} == --reserved ]]; then
    [[ $# -eq 6 ]] || die "--reserved NAME PLATFORM VM_BIN CROSS_BIN OUT"
    name=$2; shift 2
    [[ $name =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "NAME '$name': a plain name"
    r=${HOLT_RAM_ROOT:-/mnt/bko-ram}
    mountpoint -q "$r" || die "no RAM disk at $r"
    # (Absolute paths: the reservation's command doesn't run in this directory.)
    set -- "$1" "$(realpath -m -- "$2")" "$(realpath -m -- "$3")" "$(realpath -m -- "$4")"
    tmp=$r/t2e-$name-$1 rc=0 disk=8
    [[ $1 != dragonfly ]] || disk=8.5
    finish() { rm -rf --one-file-system "$tmp"; exit "$1"; }
    trap 'finish 143' TERM; trap 'finish 130' INT; trap 'finish 129' HUP
    rm -rf --one-file-system "$tmp"; mkdir -p "$tmp" || finish 2
    WEAR_TAG=e2:$name:$1 "${HOLT_CMP_RUN:-$WORK/cmp-run.sh}" --reserve "${HOLT_RESERVE:-$disk}" $((MEM / 1024 + 2)) \
        env TMPDIR="$tmp" "$HERE/holt-e2.sh" "$@" || rc=$?
    finish "$rc"
fi

[[ $# -eq 4 ]] || die "usage: holt-e2.sh [--reserved NAME] PLATFORM VM_BIN CROSS_BIN OUT"
PLATFORM=$1 VMB=$(realpath -- "$2") XB=$(realpath -- "$3") OUT=$4
LIMITS=""   # sh for the native build's shell, ending in ;
LIB_T=3600   # seconds for the lib's tests; any other test binary gets 3600
GUEST_PATH=/sbin:/usr/sbin:/bin:/usr/bin:/usr/local/sbin:/usr/local/bin:/usr/pkg/sbin:/usr/pkg/bin:/opt/ooce/bin:/usr/gnu/bin
case $PLATFORM in   # (build-holt.sh's guests and Rust installs)
    freebsd) VM=freebsd14 RUST='env ASSUME_ALWAYS_YES=yes pkg install -y rust' ;;
    netbsd) VM=netbsd11 RUST='pkg_info -e rust >/dev/null || pkgin -y install rust' ;;
    illumos) VM=omnios60 RUST='pkg install -q ooce/developer/rust developer/gcc15; s=$?; [ $s -eq 0 ] || [ $s -eq 4 ]' ;;
    # (OpenBSD's login class gives root's ssh a data limit of 4 GiB a process: "Room".)
    openbsd) VM=openbsd8 RUST='pkg_add -I rust' LIMITS='ulimit -d unlimited;' ;;
    # (3278 of its 3752 lib tests in 3600 s, 2026-12-29)
    dragonfly) VM=dragonfly6 LIB_T=7200 RUST='export ASSUME_ALWAYS_YES=yes; pkg upgrade -y && pkg install -y rust && cargo --version' ;;
    *) die "PLATFORM: freebsd, netbsd, illumos, openbsd or dragonfly" ;;
esac
[[ -f $VMB && -f $XB ]] || die "no $VMB or $XB"
[[ -n ${TMPDIR:-} && -d $TMPDIR ]] || die "TMPDIR must name a directory (in the RAM disk)"
mkdir -p "$OUT/cross" "$OUT/native" || die "can't make $OUT"
OUT=$(realpath -- "$OUT")
E2PY=$HERE/holt_e2.py
: >"$OUT/e2.txt"
lost() {  # why the guest doesn't answer, if it doesn't (else nothing, and status 1)
    ! vm_ssh true </dev/null >/dev/null 2>&1 || return 1
    local mib
    mib=$(df --output=avail -BM "$TMPDIR" | tail -n 1 | tr -dc 0-9)
    if [[ ${mib:-64} -lt 64 ]]; then
        echo "the guest is lost: the RAM disk ($TMPDIR) is full, so QEMU paused it"
    else
        echo "the guest is lost: it stopped answering ssh"
    fi
}
verdict() { tail -n 1 "$1" | tee -a "$OUT/e2.txt"; }
fail_rest() {  # WHY: steps 1 and 2 fail with it
    echo "E2 step 1 $PLATFORM: FAIL ($1)" | tee "$OUT/step1.txt" >>"$OUT/e2.txt"
    echo "E2 step 2 $PLATFORM: FAIL ($1)" | tee "$OUT/step2.txt" >>"$OUT/e2.txt"
    exit 1
}

# --- step 0 ----------------------------------------------------------------------------
# (the cross build's sysroot, holt-cross.sh's cache: the symbol versions its libraries define)
sr=${HOLT_CROSS_CACHE:-$WORK/holt-cross}/sysroot/$VM
[[ -f $sr/.digest ]] || sr=""
python3 -I "$E2PY" elf "$PLATFORM" "$VMB" "$XB" ${sr:+"$sr"} >"$OUT/step0.txt" 2>&1
verdict "$OUT/step0.txt"

# --- step 2's cross-built tests first (no guest needed) ------------------------------------
# (Small: "Room".  The same two settings as the native build's below.)
trc=0
CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 "$HERE/holt-cross.sh" --tests "$PLATFORM" "$OUT/testbins" >"$OUT/tests-build.log" 2>&1 || trc=$?

# --- the guest ---------------------------------------------------------------------------
VM_LIB=$(dirname "$HERE")/vm-lib.sh; [[ -f $VM_LIB ]] || VM_LIB=$WORK/testvm/vm-lib.sh
# shellcheck source=../vm-lib.sh
. "$VM_LIB"
# shellcheck source=illumos-cc.sh
. "$HERE/illumos-cc.sh"
port="" plk=""
mkdir -p /tmp/bko-ht1-ports
for p in $(seq 2600 2689); do
    [[ -z $(ss -Hltn "sport = :$p" 2>/dev/null) ]] || continue
    exec {plk}>>"/tmp/bko-ht1-ports/$p.lock" || continue
    if flock -n "$plk"; then port=$p; break; fi
    exec {plk}>&-; plk=""
done
[[ -n $port ]] || die "no free port in 2600-2689" 1
trap vm_halt EXIT
image=$WORK/vms-bko-build/$VM-rust.qcow2 key=$WORK/vms-bko-build/$VM.id_ed25519
if [[ -f $image && -f $key ]]; then
    VM_IMAGE=$image VM_IMAGE_KEY=$key vm_boot "$VM" "$port" "$OUT" --snapshot --cpus 4 --memory "$MEM" ||
        fail_rest "the $VM build guest didn't come up"
else
    vm_boot "$VM" "$port" "$OUT" --snapshot --cpus 4 --memory "$MEM" || fail_rest "the $VM guest didn't come up"
fi
env="PATH=$GUEST_PATH; export PATH"
# illumos: step 2's native tests link libgcc statically, as the VM build does (build-holt.sh).
vm_illumos_cc "$PLATFORM" || fail_rest "couldn't write the $VM guest's /tmp/bko-cc"
if ! vm_ssh "$env; command -v cargo" >/dev/null 2>&1; then
    # One more try, as build-holt.sh does: a package fetch fails now and then.
    if ! vm_ssh "$env; $RUST" >"$OUT/rust-install.log" 2>&1; then
        mv -f "$OUT/rust-install.log" "$OUT/rust-install-try1.log"
        sleep 30
        vm_ssh "$env; $RUST" >"$OUT/rust-install.log" 2>&1 ||
            fail_rest "no Rust in the guest ($OUT/rust-install.log)$(why=$(lost) && echo "; $why")"
    fi
fi
vm_ssh "$env; rustc --version" >"$OUT/native-rustc.txt" 2>&1
G=/tmp/bko-e2
# The native build's target/ (NT): on illumos not in /tmp, a tmpfs backed by swap, where its
# pages (debug test executables and their deps, GBs) took the anon reservation that fork and
# exec need: ref-20261218-oi6's omnios60 guest (8 GiB, 2 GiB swap) failed rustc's exec of
# gcc for the lib test link with ENOMEM ("Not enough space").  /var/tmp is the root pool's.
NT=$G/native-target
[[ $PLATFORM != illumos ]] || NT=/var/tmp/bko-e2-native
vm_ssh "rm -rf $G $NT && mkdir -p $G"
vm_put "$VMB" "$G/vm-bko-holt"
vm_put "$XB" "$G/cross-bko-holt"

# --- step 1 -----------------------------------------------------------------------------
vm_ssh "$G/vm-bko-holt --version --json" </dev/null >"$OUT/api-vm.json" 2>"$OUT/api-vm.err"
vm_ssh "$G/cross-bko-holt --version --json" </dev/null >"$OUT/api-cross.json" 2>"$OUT/api-cross.err"
python3 -I "$E2PY" api "$OUT/api-vm.json" "$OUT/api-cross.json" "$PLATFORM" >"$OUT/step1.txt" 2>&1
verdict "$OUT/step1.txt"

# --- step 2 -----------------------------------------------------------------------------
run_tests() {  # ARTIFACTS.tsv DIR: each test binary (NAME 1 PATH) run in the tree, DIR/NAME.log
    # Status 1, why in GONE, as soon as the guest is lost: each binary left would wait out ssh's
    # ConnectTimeout, and the build after them too (24 binaries, 12 minutes: ref-20261228T2253).
    local name test path s rc t
    : >"$2/tests.tsv"
    # (fd 3: vm_ssh's ssh reads stdin, and would eat the list)
    # stdout (libtest's results) in NAME.log, stderr (a test's children's, which libtest's
    # capture doesn't take, and ssh's own) apart in NAME.err: a child's message on stderr
    # landed between "test NAME ... " and its "ok" (e2b, illumos, 2026-12-19), and the
    # result was counted missing.  (vm_ssh has no tty: ssh keeps the two streams apart.)
    while IFS=$'\t' read -r -u 3 name test path; do
        [[ $test == 1 ]] || continue
        s=$SECONDS rc=0 t=3600
        [[ $name != lib-bko_holt ]] || t=$LIB_T
        T=$t vm_ssh "cd $tree && $path --test-threads=2" </dev/null >"$2/$name.log" 2>"$2/$name.err" || rc=$?
        printf '%s\t%s\t%s\n' "$name" "$rc" "$((SECONDS - s))" >>"$2/tests.tsv"
        # (255 is ssh's own failure, or a test binary's exit)
        [[ $rc -ne 255 ]] || ! GONE=$(lost) || return 1
    done 3<"$1"
}
if [[ $trc -ne 0 || ! -s $OUT/testbins/artifacts.tsv ]]; then
    { tail -n 20 "$OUT/tests-build.log"; echo "E2 step 2 $PLATFORM: FAIL (holt-cross.sh --tests exit $trc)"; } >"$OUT/step2.txt"
else
    tree=$(cat "$OUT/testbins/tree")
    top=$(dirname "$tree")   # TMPDIR/e2: holt/ and docs/design/holt-json.md
    vm_ssh "mkdir -p $top"
    # (its entries, not "./": DragonFly's tar won't extract over the existing directory)
    (cd "$top" && tar -cf - -- *) | T=1200 vm_ssh "cd $top && tar -xf -"
    # The cross-built executables where they were built (the tests run bko-holt by that path).
    GONE=""
    while IFS=$'\t' read -r -u 3 _ _ path; do
        vm_ssh "mkdir -p $(dirname "$path")" </dev/null
        vm_put "$path" "$path" || ! GONE=$(lost) || break
    done 3<"$OUT/testbins/artifacts.tsv"
    # The guest has them now: holt-cross.sh's target/ goes before the guest's own build fills
    # QEMU's -snapshot file there (TMPDIR) too.
    rm -rf --one-file-system "$TMPDIR/e2-target"
    [[ -n $GONE ]] || run_tests "$OUT/testbins/artifacts.tsv" "$OUT/cross"
    if [[ -n $GONE ]]; then
        echo "no native build: $GONE" >"$OUT/native/failed"
    else
        # The same tests built natively in this guest, from the same tree.
        nrc=0
        # (CARGO_INCREMENTAL=0: a throwaway build has no use for incremental's caches, nor, with
        # debug assertions and overflow checks kept, for debug information: "Room".)
        T=$NATIVE_T vm_ssh "$env; $LIMITS cd $tree && CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=$JOBS CARGO_TARGET_DIR=$NT cargo test --no-run --offline --message-format=json-render-diagnostics" \
            </dev/null >"$OUT/native.json" 2>"$OUT/native-build.log" || nrc=$?
        # Room in the guest after it (target/'s size, and illumos's swap reservation): why a
        # build that failed for want of memory or disk did.
        T=300 vm_ssh "du -sh $NT; df -h /tmp $NT; if command -v swap >/dev/null; then swap -sh; fi" \
            </dev/null >"$OUT/native-room.txt" 2>&1
        if [[ $nrc -eq 0 ]]; then
            python3 -I "$E2PY" artifacts "$OUT/native.json" >"$OUT/native/artifacts.tsv"
            run_tests "$OUT/native/artifacts.tsv" "$OUT/native"
        else
            # (255: ssh's own failure; 124: T ran out, as a guest short of memory's build does)
            why="exit $nrc"
            [[ $nrc -ne 255 ]] || why+=", $(lost || echo "ssh lost the guest")"
            [[ $nrc -ne 124 ]] || why+=", timed out after $NATIVE_T s"
            echo "native build failed ($why): $OUT/native-build.log" >"$OUT/native/failed"
        fi
    fi
    python3 -I "$E2PY" tests "$OUT/native" "$OUT/cross" "$PLATFORM" >"$OUT/step2.txt" 2>&1
fi
verdict "$OUT/step2.txt"
# (Each step's own PASS line: a holt_e2.py that crashed ends in a traceback, with no ": FAIL".)
[[ $(sed -n "s/^E2 step \([012]\) $PLATFORM: PASS.*/\1/p" "$OUT/e2.txt" | tr -d '\n') == 012 ]]
