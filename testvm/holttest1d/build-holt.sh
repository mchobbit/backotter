#!/usr/bin/env bash
# Build bko-holt natively for a system other than Linux, in a throwaway copy
# of a test guest of that system: holt/ has no dependencies, so cargo needs
# nothing but the guest's Rust (1.95 or later; Haiku's 1.94.1: no_floor,
# below).  Run as m on a test host:
#
#   build-holt.sh [--keep] PLATFORM [PORT]
#   build-holt.sh --reserved RUN PLATFORM     (HoltTest2's: under a reservation of its own)
#   build-holt.sh --where RUN PLATFORM        (where --reserved would put its scratch now)
#
# PLATFORM: freebsd (built on freebsd14, so that it runs on 14 and 15, and on
# HardenedBSD and GhostBSD), netbsd, openbsd, dragonfly, illumos or haiku;
# or linux, built here on the host (ht1-debug.sh's build too: static glibc,
# +crt-static, so that one binary dumps glibc and musl systems alike), with
# cargo's target/ in TMPDIR, which must name a directory: one in the RAM
# disk, under a reservation.  linux-arm64 is linux's twin for ARM64
# (docs/design/arm64.md, A2): aarch64-unknown-linux-gnu, +crt-static, built
# the same way, natively, on an arm64 host (testvm/hosts.json's arch:
# bigfoot), in its job_slice (bko.slice) when it has one, with RUSTUP_HOME
# and CARGO_HOME from its row when unset (rustup_home, cargo_home); on an
# x86_64 host it is refused.  It lands in /bkoscratch/holttest1d/bin/
# linux-arm64/bko-holt, beside the BSDs' PLATFORM directories (linux's
# bin/bko-holt is unchanged).  Every Linux build, bko-rescue's too, is checked
# static before it lands (readelf: no program interpreter, no shared library);
# one that isn't doesn't land, exit 1, and without readelf (binutils) nothing
# is built, exit 1.  Linux builds with rustup's HOLT_RUST_TOOLCHAIN
# (default 1.95.0, the oldest Rust that holt/ takes: its rust-version), named in
# RUSTUP_TOOLCHAIN, never the host's rustup default, which a reinstall can
# change unseen (Chopin's went from 1.94.1 to 1.85.1), so that every build
# uses the same Rust.  It needs that toolchain and its
# x86_64-unknown-linux-gnu std (linux-arm64: aarch64-unknown-linux-gnu);
# missing, it says which rustup command adds it and installs nothing.
# CARGO names another cargo (1.95 or later), used as it is.  The guests
# build with their own packaged Rust.  The holt/ tree comes from
# ~/backotter-work/holt-src (rsynced there by the caller).  The binary lands
# in /bkoscratch/holttest1d/bin/PLATFORM/bko-holt (linux: bin/bko-holt),
# which HoltTest1 tests only when HT_HOLT names it (its default is
# ~/backotter-work/holt-bin's); the build's log in
# /bkoscratch/holttest1d/build-holt-PLATFORM/.  HOLT_SRC,
# HOLT_OUT and HOLT_LOGS override where the tree comes from, the binary goes
# (DIR/bko-holt) and the log goes; HOLT_INFO=FILE gets a JSON object about
# the build (platform, sha256, rustc and its flag UNROLL_FIX, host, time).  The guest's vm-run is
# this copy's (the vm-lib.sh beside this script's testvm/).  With a test's
# T2_HOST_ROOT (set, and not /bkoscratch/test2) it needs HOLT_OUT and
# HOLT_LOGS, and refuses (exit 2) any of HOLT_OUT, HOLT_LOGS and HOLT_INFO's
# directory in ~/backotter-work/holt-bin or bko-bin or in
# /bkoscratch/holttest1d, by whatever path (a link, /bkoscratch/work).
#
# A stick/build-rustic.sh build image (~/backotter-work/vms-bko-build/
# VM-rust.qcow2) is used when there is one: it has Rust already.  Otherwise
# the guest gets Rust from its packages first (network needed).
#
# --keep (for a debugging loop, ht1-debug.sh): the build guest stays up
# after the build, and a later --keep build on the same PORT uses it again,
# its target/ kept, so cargo builds only what changed (seconds, not a fresh
# guest's 6-12 minutes).  Stop the guest with
# `build-holt.sh --stop PLATFORM [PORT]`.
#
# --reserved RUN PLATFORM (testvm/test2/t2lib/holt.py starts it, detached, as
# m): the build under a reservation of its own,
#   WEAR_TAG=ht1:RUN:build-PLATFORM cmp-run.sh --reserve HOLT_RESERVE 4 env TMPDIR=DIR build-holt.sh PLATFORM PORT
# HOLT_RESERVE GiB of RAM disk (default 3), DIR /mnt/bko-ram/t2b-RUN-PLATFORM:
# cargo's target/, and the build guest's -snapshot file (vm-run's TMPDIR).
# TMPDIR is set inside the reservation, since its sudo -E drops a TMPDIR
# given to cmp-run.sh.  It makes DIR before and removes it after; PORT is the
# first free one of 2600-2689 under ht1-queue.sh's /tmp/bko-ht1-ports locks,
# held for the build's life (linux needs none).  Its exit status goes in
# HOLT_LOGS/exit.  HOLT_SRC, HOLT_OUT, HOLT_LOGS and HOLT_INFO go through.
# RAM first, the SSD for overflow (docs/design/img-speed.md F8: a build may run
# on any build host, the small ones too), by this host's scratch_mode in the
# host table (SCRATCH_MODE in the environment instead), as ht1-queue.sh places
# a line: ram, in the RAM disk, waiting in cmp-run.sh's line for its room
# there (every build before F8); overflow, in the RAM disk when HOLT_RESERVE
# fits it right now (cmp-run.sh --free's "after" figures, the memory's 4 GiB
# with it), else on /bkoscratch when cmp-run.sh --ssd-free has room for
# HOLT_RESERVE there now, else the RAM disk's line as in mode ram; ssd, on
# /bkoscratch when it has the room, else the RAM disk.  On /bkoscratch DIR is
# /bkoscratch/t2b-RUN-PLATFORM, under cmp-run.sh --reserve-ssd HOLT_RESERVE 4
# (the wear log's scratch=ssd, which the write stop rule doesn't count).  A
# cmp-run.sh with no --reserve-ssd (a host not synced yet) is mode ram.
# `build-holt.sh --where RUN PLATFORM` prints where --reserved would put it
# now, "ram DIR" or "ssd DIR", and starts nothing.  HOLT_CMP_RUN, HOLT_RAM_ROOT
# and HOLT_SSD_ROOT (defaults WORK/cmp-run.sh, /mnt/bko-ram, /bkoscratch) are
# for a test.
#
# HOLT_CRATE=rescue (docs/design/rescue-tui.md, "Builds"; default holt, whose
# build nothing here changes) builds bko-rescue instead, the same way, in the
# same guests: HOLT_SRC is then a repo-shaped tree holding rescue/ and
# holt/src/json.rs (default ~/backotter-work/rescue-src; from a checkout,
# `rsync -aR --delete rescue holt/src/json.rs HOST:backotter-work/rescue-src/`),
# tarred from its root with those two paths (rescue/target left out), built
# in rescue/ (a guest's /tmp/rescue, so a --keep guest keeps holt's and
# rescue's target/ apart; an archived COMMIT's build starts without one).
# In the same guest boot (on the host for linux)
# the header test, `sh rescue/abi/check.sh BINARY [HOLT_ABI_CC]`, runs on the
# built binary; its output goes to HOLT_LOGS/abi.log and beside the binary
# as bko-rescue.abi.txt.  The binary lands in HOLT_OUT/bko-rescue (default
# /bkoscratch/rescue-build/bin/PLATFORM, linux's too), the logs in HOLT_LOGS
# (default /bkoscratch/rescue-build/build-PLATFORM).  None of HOLT_OUT,
# HOLT_LOGS or HOLT_INFO's directory may be in holt-bin, bko-bin,
# /bkoscratch/holttest1d or ~/backotter-work/rescue-bin (the pinned set a
# refresh script writes), by any path, test or not (exit 2).  Exit 3: built
# and landed, but the header test or bko-rescue's own tests failed.
# HOLT_INFO's JSON adds "crate" and "abi" (ok or FAIL).  --reserved's WEAR_TAG is rescue:RUN:build-PLATFORM.
# Beside the binary go its two records, which stick/img-refresh-rescue.sh
# holds a refresh to.  bko-rescue.built: commit= (the built tree's
# rescue/COMMIT, which `git archive COMMIT` fills in; "unknown" for a checkout
# or its rsync copy), sha256=, tests= and rust= (rustc and UNROLL_FIX).  bko-rescue.code, one line, "CODE
# SHA256": the digest of the sources it was built from (t2lib/keys.py's
# rescue_code, taken of the tree itself, so no commit handed in is trusted and
# an edit shows) and the binary's own; production's set takes a build only when
# CODE is its COMMIT's.  A build that went on from an earlier one's target/
# (--keep, or a TMPDIR used before, of a tree that names no commit) gets no
# .code: cargo goes by the files' times there, and a commit's can be older than
# the last build.  The last build's binary, header test and records go just
# before the build, so a build that fails leaves none.
# tests= is "ok N" (N passed) or "FAIL" for linux and linux-arm64 when
# HOLT_SRC holds what `cargo test` reads beside the crate, testvm/rescue and
# holt/src/bip39-english.txt (its output: HOLT_LOGS/test.log), else "none".
# A tree for the images:
#   git archive COMMIT rescue holt/src/json.rs holt/src/bip39-english.txt testvm/rescue
#
# HOLT_CRATE=backup (docs/design/bko-backup.md, BB13) builds bko-backup, for
# linux and linux-arm64 only (it backs up Linux systems; exit 2 for another
# PLATFORM), as linux's bko-holt is built: static glibc, +crt-static, the
# same Rust, natively.  HOLT_SRC is then a repo-shaped tree holding backup/,
# holt/ (its library is linked in) and stick/config-partition/ (default
# ~/backotter-work/backup-src; from a checkout, `git archive
# --add-virtual-file="COMMIT:$C" "$C" backup holt stick/config-partition |
# ssh HOST tar -C backotter-work/backup-src -xf -` into an empty one, $C the
# commit's 40 hex).  The binary lands in HOLT_OUT/bko-backup
# (default /bkoscratch/backup-build/bin/PLATFORM, linux's too), the logs in
# HOLT_LOGS (default /bkoscratch/backup-build/build-PLATFORM), under the
# same refusals as bko-rescue's, ~/backotter-work/backup-bin among them (the
# set stick/img-refresh-backup.sh writes).  HOLT_INFO's JSON adds "crate".
# --reserved's WEAR_TAG is backup:RUN:build-PLATFORM.
#
# What it was built from goes beside it, HOLT_OUT/bko-backup.build, and
# beside linux-arm64's bko-holt, HOLT_OUT/bko-holt.build: four lines,
# "sha256 HEX" (the binary's), "commit HEX" (40 hex, or none), "version
# V" and "rust" (rustc's version and the flag UNROLL_FIX).  img-refresh-backup.sh and img-refresh-holt.sh (linux-arm64, which
# HoltTest2 doesn't build) take no binary without it, with another sum or of
# another commit: such a binary is copied between hosts by hand, and its
# name says nothing of its source.  The commit is the tree's own word, a
# file COMMIT at the top of the repo-shaped tree (HOLT_SRC, or the folder
# above it when HOLT_SRC is that tree's holt/), which git archive writes with
# the files: `git archive --add-virtual-file="COMMIT:$C" "$C" backup holt
# stick/config-partition`.  A tree without it builds as well, "commit none".
#
# HOLT_CRATE=mondo (docs/design/mondo-unpack.md, "In the rescue image") builds
# bko-mondo, for linux and linux-arm64 only, as bko-backup is built: static,
# checked so before it lands, with OUT/bko-mondo.build beside it.  HOLT_SRC is
# a repo-shaped tree holding LICENSE, mondo/ and holt/src/ (a few files of it
# are bko-mondo's too), and COMMIT: `git archive --add-virtual-file="COMMIT:$C"
# "$C" LICENSE mondo holt/src` into an empty one (default
# ~/backotter-work/mondo-src).  Defaults: /bkoscratch/mondo-build/bin/PLATFORM
# and /bkoscratch/mondo-build/build-PLATFORM; WEAR_TAG mondo:RUN:build-PLATFORM.
# stick/img-refresh-holt.sh puts it in holt-bin beside the bko-holt of the same
# commit, and takes none whose .build names another.
#
# Its stdin is never read: /dev/null from the start.  vm_ssh is an ssh
# without -n, so a guest command would otherwise take whatever the caller's
# stdin holds; under `ssh HOST bash -s <<EOS` that is the rest of the
# caller's script (2026-12-15, the first bko-rescue round: the seven builds
# ran and the img-refresh-rescue.sh after them never did, the ssh exit 0).
# What a guest is meant to read goes to it by a pipe or a file, as below.
set -euo pipefail
exec </dev/null

# Rust issue 164297: Rust before 1.100.0 can silently make wrong code.  This flag stops it.
# Every build of ours gets it, whatever its Rust; when it may go: docs/rust-fault-164297.md.
UNROLL_FIX='-C llvm-args=-unroll-runtime=false'
unset CARGO_ENCODED_RUSTFLAGS   # (cargo would take it instead of RUSTFLAGS)

WORK=/home/m/backotter-work
HERE=$(dirname "$(realpath "$0")")
PLATFORMS="linux, linux-arm64, freebsd, netbsd, openbsd, dragonfly, illumos or haiku"
CRATE=${HOLT_CRATE:-holt} BIN=bko-holt
case $CRATE in
    holt) ;;
    rescue) BIN=bko-rescue ;;
    backup) BIN=bko-backup PLATFORMS="linux or linux-arm64 (HOLT_CRATE=backup)" ;;
    mondo) BIN=bko-mondo PLATFORMS="linux or linux-arm64 (HOLT_CRATE=mondo)" ;;
    *) echo "build-holt: HOLT_CRATE=$CRATE: holt, rescue, backup or mondo" >&2; exit 2 ;;
esac
# Linux's alone: a repo-shaped tree, a static binary, its .build beside it.
linux_only() { [[ $CRATE == backup || $CRATE == mondo ]]; }

# A test's build (T2_HOST_ROOT set, and not HoltTest2's own /bkoscratch/test2)
# never lands in the shipped sets, WORK/holt-bin and WORK/bko-bin (the images
# are built from them), nor in HoltTest1's shared /bkoscratch/holttest1d
# (bin/PLATFORM/bko-holt is every by-hand BSD run's), by any path to them: a
# link, or /bkoscratch/work, of which WORK is a bind mount, so the same
# directories under another realpath.  So each path is compared by device
# and inode (-ef), it and every ancestor of it that exists.  HOLT_OUT and
# HOLT_LOGS must be set: their defaults are HoltTest1's.  A test world's
# holt-bin is a directory of its own.
SHARED=("$WORK/holt-bin" "$WORK/bko-bin" /bkoscratch/holttest1d)
# PATH: the shared directory it is or is in, printed; else false.
in_shared() {
    local p d; p=$(realpath -m -- "$1")
    while :; do
        if [[ -e $p ]]; then
            for d in "${SHARED[@]}"; do
                [[ -e $d && $p -ef $d ]] && { echo "$d"; return 0; }
            done
        fi
        [[ $p == / ]] && return 1
        p=$(dirname -- "$p")
    done
}
refuse_shipped() {
    [[ -n ${T2_HOST_ROOT:-} ]] || return 0
    [[ $(realpath -m -- "$T2_HOST_ROOT") != "$(realpath -m /bkoscratch/test2)" ]] || return 0
    local v p d
    for v in HOLT_OUT HOLT_LOGS; do
        [[ -n ${!v:-} ]] && continue
        echo "build-holt: $v is unset, and T2_HOST_ROOT=$T2_HOST_ROOT is a test's: its default is HoltTest1's shared one; a test names its own" >&2
        exit 2
    done
    for v in HOLT_OUT HOLT_LOGS HOLT_INFO; do
        [[ -n ${!v:-} ]] || continue
        p=${!v}; [[ $v == HOLT_INFO ]] && p=$(dirname -- "$p")
        if d=$(in_shared "$p"); then
            echo "build-holt: $v=${!v} is in $d (the same device and inode), and T2_HOST_ROOT=$T2_HOST_ROOT is a test's: a test builds into its own world's holt-bin, a real directory" >&2
            exit 2
        fi
    done
}
# HOLT_CRATE=rescue, backup or mondo: bko-rescue, bko-backup and bko-mondo never
# land among bko-holt's sets or in rescue-bin or backup-bin (pinned sets, each
# written only by a refresh script), test or not.
refuse_pinned() {
    [[ $CRATE != holt ]] || return 0
    local SHARED=("${SHARED[@]}" "$WORK/rescue-bin" "$WORK/backup-bin") v p d
    for v in OUT LOGS HOLT_INFO; do
        [[ -n ${!v:-} ]] || continue
        p=${!v}; [[ $v == HOLT_INFO ]] && p=$(dirname -- "$p")
        if d=$(in_shared "$p"); then
            echo "build-holt: HOLT_CRATE=$CRATE: $v=${!v} is in $d (the same device and inode): $BIN builds go to a scratch directory (default /bkoscratch/$CRATE-build)" >&2
            exit 2
        fi
    done
}

# HOLT_CRATE=backup and mondo are Linux's alone.
check_crate_platform() {
    ! linux_only || [[ $1 == linux || $1 == linux-arm64 ]] || { echo "build-holt: PLATFORM: $PLATFORMS" >&2; exit 2; }
}

# --reserved's scratch (the header): WHERE (ram or ssd) and DIR for RUN
# PLATFORM, by this host's scratch_mode and the room cmp-run.sh says it has now.
CMP_RUN=${HOLT_CMP_RUN:-$WORK/cmp-run.sh}
place_scratch() {
    local run=$1 plat=$2 d=${HOLT_RESERVE:-3} m=4 mode hpy fr ad am sr num='^[0-9]+([.][0-9]+)?$'
    WHERE=ram DIR=${HOLT_RAM_ROOT:-/mnt/bko-ram}/t2b-$run-$plat MODE=ram
    hpy=$(dirname "$HERE")/test2/t2lib/hosts.py; [[ -f $hpy ]] || hpy=$WORK/testvm/test2/t2lib/hosts.py
    mode=${SCRATCH_MODE:-$(python3 -I -B "$hpy" limit "$(hostname -s)" scratch_mode 2>/dev/null)}
    case $mode in overflow|ssd) MODE=$mode ;; *) return 0 ;; esac
    grep -q -- '--reserve-ssd' "$CMP_RUN" 2>/dev/null || return 0
    sr=$("$CMP_RUN" --ssd-free 2>/dev/null) && [[ $sr =~ $num ]] || sr=0
    awk -v s="$sr" -v d="$d" 'BEGIN { exit !(s + 0 >= d + 0) }' || return 0
    if [[ $mode == overflow ]]; then
        fr=$("$CMP_RUN" --free 2>/dev/null) && read -r _ ad am < <(sed -n '3p' <<<"$fr") &&
            [[ ${ad:-} =~ $num && ${am:-} =~ $num ]] &&
            awk -v ad="$ad" -v am="$am" -v d="$d" -v m="$m" 'BEGIN { exit !(d + 0 <= ad + 0 && d + m <= am + 0) }' &&
            return 0
    fi
    WHERE=ssd DIR=${HOLT_SSD_ROOT:-/bkoscratch}/t2b-$run-$plat
}

if [[ ${1:-} == --reserved || ${1:-} == --where ]]; then
    [[ $# -eq 3 ]] || { echo "build-holt: $1 RUN PLATFORM" >&2; exit 2; }
    verb=$1
    [[ $verb == --where ]] || refuse_shipped
    RUN=$2 PLATFORM=$3
    [[ $RUN =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { echo "build-holt: RUN '$RUN': a plain name" >&2; exit 2; }
    case $PLATFORM in linux|linux-arm64|freebsd|netbsd|openbsd|dragonfly|illumos|haiku) ;;
        *) echo "build-holt: PLATFORM: $PLATFORMS" >&2; exit 2 ;; esac
    check_crate_platform "$PLATFORM"
    place_scratch "$RUN" "$PLATFORM"
    [[ $verb == --reserved ]] || { echo "$WHERE $DIR"; exit 0; }
    LOGS=${HOLT_LOGS:-/bkoscratch/holttest1d/build-holt-$PLATFORM}
    [[ $CRATE == holt ]] || { LOGS=${HOLT_LOGS:-/bkoscratch/$CRATE-build/build-$PLATFORM}; OUT=; refuse_pinned; }
    mkdir -p "$LOGS"; rm -f "$LOGS/exit" "$LOGS/peak-kib"
    tmp=$DIR rc=0 port=() lk=""
    finish() { rm -rf --one-file-system "$tmp"; echo "$1" >"$LOGS/exit"; exit "$1"; }
    trap 'finish 143' TERM; trap 'finish 130' INT; trap 'finish 129' HUP
    res=(--reserve "${HOLT_RESERVE:-3}" 4)
    if [[ $WHERE == ssd ]]; then
        res=(--reserve-ssd "${HOLT_RESERVE:-3}" 4)
        why="the RAM disk has no room for ${HOLT_RESERVE:-3} GiB now"; [[ $MODE == overflow ]] || why="scratch_mode $MODE"
        echo "build-holt: scratch on the SSD, $tmp ($why)"
    else
        r=${HOLT_RAM_ROOT:-/mnt/bko-ram}
        mountpoint -q "$r" || { echo "build-holt: no RAM disk at $r" >&2; finish 2; }
    fi
    if [[ $PLATFORM != linux && $PLATFORM != linux-arm64 ]]; then
        mkdir -p /tmp/bko-ht1-ports
        for p in $(seq 2600 2689); do
            [[ -z $(ss -Hltn "sport = :$p" 2>/dev/null) ]] || continue
            exec {lk}>>"/tmp/bko-ht1-ports/$p.lock" || continue
            if flock -n "$lk"; then port=("$p"); break; fi
            exec {lk}>&-; lk=""
        done
        ((${#port[@]})) || { echo "build-holt: no free port in 2600-2689" >&2; finish 1; }
        echo "build-holt: port ${port[0]} (its lock held for the build)"
    fi
    rm -rf --one-file-system "$tmp"; mkdir -p "$tmp" || finish 1
    # DIR's peak (with what a QEMU holds open there unlinked: its -snapshot
    # file, as ht1-lib.sh's ht_measure counts it) in HOLT_LOGS/peak-kib, every
    # 5 s: holt.py reserves 1.1 times the last builds' peak, plus 0.25 GiB.
    ( set +e; m=0
      while kill -0 $$ 2>/dev/null; do
          k=$(du -sxk "$tmp" 2>/dev/null | cut -f1); k=${k:-0}
          for f in /proc/[0-9]*/fd/*; do
              [[ $(readlink "$f" 2>/dev/null) == "$tmp/"*" (deleted)" ]] && k=$((k + $(stat -L -c %b "$f" 2>/dev/null || echo 0) / 2))
          done
          ((k > m)) && { m=$k; echo "$m" >"$LOGS/peak-kib"; }
          sleep 5
      done ) </dev/null >/dev/null 2>&1 &
    tag=ht1; [[ $CRATE == holt ]] || tag=$CRATE
    WEAR_TAG=$tag:$RUN:build-$PLATFORM "$CMP_RUN" "${res[@]}" \
        env TMPDIR="$tmp" ${HOLT_CRATE:+HOLT_CRATE="$HOLT_CRATE"} "$HERE/build-holt.sh" "$PLATFORM" ${port[@]+"${port[@]}"} || rc=$?
    finish "$rc"
fi

keep=no stop=no
[[ ${1:-} == --keep ]] && { keep=yes; shift; }
[[ ${1:-} == --stop ]] && { stop=yes; shift; }
PLATFORM=${1:-} PORT=${2:-2950}
SRC=${HOLT_SRC:-$WORK/holt-src}
OUT=${HOLT_OUT:-/bkoscratch/holttest1d/bin/$PLATFORM}
[[ $PLATFORM != linux ]] || OUT=${HOLT_OUT:-/bkoscratch/holttest1d/bin}
LOGS=${HOLT_LOGS:-/bkoscratch/holttest1d/build-holt-$PLATFORM}
if [[ $CRATE != holt ]]; then
    SRC=${HOLT_SRC:-$WORK/$CRATE-src}
    OUT=${HOLT_OUT:-/bkoscratch/$CRATE-build/bin/$PLATFORM}
    LOGS=${HOLT_LOGS:-/bkoscratch/$CRATE-build/build-$PLATFORM}
fi
check_crate_platform "$PLATFORM"
refuse_shipped
refuse_pinned
GUEST_PATH=/sbin:/usr/sbin:/bin:/usr/bin:/usr/local/sbin:/usr/local/bin:/usr/pkg/sbin:/usr/pkg/bin:/opt/ooce/bin:/usr/gnu/bin
case $PLATFORM in
    linux|linux-arm64) ;;
    freebsd) VM=freebsd14 RUST='env ASSUME_ALWAYS_YES=yes pkg install -y rust' ;;
    netbsd) VM=netbsd11 RUST='pkg_info -e rust >/dev/null || pkgin -y install rust' ;;
    openbsd) VM=openbsd8 RUST='pkg_add -I rust' ;;
    # DragonFly: upgrade first.  Avalon carries two packages named openssl
    # (3.0, libssl.so.12, and 3.5, .so.17); rust and curl need 3.5's, but
    # pkg install takes the guest's 3.0 as meeting "openssl" ("duplicate
    # dependency listing") and leaves it, so cargo can't load.  cargo
    # --version checks that it loads.
    dragonfly) VM=dragonfly6 RUST='export ASSUME_ALWAYS_YES=yes; pkg upgrade -y && pkg install -y rust && cargo --version' ;;
    illumos) VM=omnios60 RUST='pkg install -q ooce/developer/rust developer/gcc15; s=$?; [ $s -eq 0 ] || [ $s -eq 4 ]' ;;
    haiku) VM=haiku6 RUST='pkgman install -y rust_bin gcc binutils haiku_devel' GUEST_PATH=/bin:/boot/system/bin:/boot/system/non-packaged/bin
        export VM_USER=user ;;   # Haiku's uid 0
    *) echo "build-holt: PLATFORM: $PLATFORMS" >&2; exit 2 ;;
esac
if [[ $CRATE == rescue ]]; then
    [[ -f $SRC/rescue/Cargo.toml && -f $SRC/holt/src/json.rs ]] ||
        { echo "build-holt: HOLT_CRATE=rescue: no $SRC/rescue/Cargo.toml or $SRC/holt/src/json.rs (HOLT_SRC: a repo-shaped tree)" >&2; exit 1; }
elif [[ $CRATE == backup ]]; then
    for f in backup/Cargo.toml holt/Cargo.toml stick/config-partition/settings.json; do
        [[ -f $SRC/$f ]] || { echo "build-holt: HOLT_CRATE=backup: no $SRC/$f (HOLT_SRC: a repo-shaped tree)" >&2; exit 1; }
    done
elif [[ $CRATE == mondo ]]; then
    for f in LICENSE mondo/Cargo.toml holt/src/json.rs; do
        [[ -f $SRC/$f ]] || { echo "build-holt: HOLT_CRATE=mondo: no $SRC/$f (HOLT_SRC: a repo-shaped tree)" >&2; exit 1; }
    done
else
[[ -f $SRC/Cargo.toml ]] || { echo "build-holt: no $SRC/Cargo.toml" >&2; exit 1; }
fi
refuse_shipped   # (again, just before the first write)
refuse_pinned
mkdir -p "$OUT" "$LOGS"
# Just before bko-rescue's build: an older one must not pass for this build's.
drop_last() { rm -f "$OUT/$BIN" "$OUT/$BIN.abi.txt" "$OUT/$BIN.built" "$OUT/$BIN.code"; }

# HOLT_INFO's JSON: PLATFORM SHA256 RUSTC [ABI] (ABI, ok or FAIL: HOLT_CRATE=rescue's);
# the crate is named when it isn't holt.
info() {
    [[ -n ${HOLT_INFO:-} ]] || return 0
    python3 -c 'import json, socket, sys, time
p, sha, rustc, src, out, crate = sys.argv[1:7]
d = {"platform": p, "sha256": sha, "rustc": rustc, "host": socket.gethostname().split(".")[0],
     "time": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "src": src, "out": out}
if crate != "holt":
    d["crate"] = crate
if len(sys.argv) > 7:
    d["abi"] = sys.argv[7]
print(json.dumps(d))' \
        "$1" "$2" "$3" "$SRC" "$OUT/$BIN" "$CRATE" ${4:+"$4"} >"$HOLT_INFO.part" && mv -f "$HOLT_INFO.part" "$HOLT_INFO"
}
# bko-rescue's record, after the binary has landed: COMMIT (the built tree's
# rescue/COMMIT), TESTS ("ok N", FAIL or none), the SHA256 of the binary
# this build made, not of what another build may have put in OUT since, and rv.
built() {
    local c=$1
    [[ $c =~ ^[0-9a-f]{40}$ ]] || c=unknown
    printf '%s\n' "commit=$c" "sha256=$3" "tests=$2" "rust=$rv" >"$OUT/$BIN.built.part"
    mv -f "$OUT/$BIN.built.part" "$OUT/$BIN.built"
    echo "build-holt: $OUT/$BIN: commit $c, tests $2"
}
# The header test's verdict, after the binary has landed: its output is in
# LOGS/abi.log and OUT/bko-rescue.abi.txt; exit 3 when it failed.
abi_verdict() {
    cp "$LOGS/abi.log" "$OUT/$BIN.abi.txt"
    cat "$LOGS/abi.log"
    if [[ $1 != 0 ]]; then
        echo "build-holt: $OUT/$BIN built, but its header test failed (exit $1; $LOGS/abi.log)" >&2
        exit 3
    fi
}

# FILE.build, beside FILE (the header): its sum, its tree's commit, its
# VERSION, rv.  Gone before FILE changes (drop_build) and back after, so it never
# speaks for another binary.
drop_build() { rm -f "$OUT/$BIN.build"; }
write_build() {  # VERSION
    local top=$SRC c=""
    [[ $CRATE != holt || $(basename -- "$SRC") != holt ]] || top=$(dirname -- "$SRC")
    [[ ! -f $top/COMMIT ]] || c=$(head -n 1 "$top/COMMIT")
    if [[ ! $c =~ ^[0-9a-f]{40}$ ]]; then
        echo "build-holt: no commit in $top/COMMIT: $OUT/$BIN.build says none, and no refresh script takes this binary" >&2
        c=none
    fi
    printf 'sha256 %s\ncommit %s\nversion %s\nrust %s\n' "$(sha256sum "$OUT/$BIN" | cut -d' ' -f1)" "$c" "$1" "$rv" >"$OUT/$BIN.build.part" &&
        mv -f "$OUT/$BIN.build.part" "$OUT/$BIN.build"
}

# FILE is a static binary: no program interpreter, no shared library (as
# gate/bincheck.sh static checks bko-rescue's).
is_static() {
    local l d
    l=$(LC_ALL=C readelf -lW "$1" 2>&1) && d=$(LC_ALL=C readelf -dW "$1" 2>&1) || { echo "build-holt: readelf can't read $1" >&2; return 1; }
    ! grep -q INTERP <<<"$l" || { echo "build-holt: $1 asks for a program interpreter: not static" >&2; return 1; }
    ! grep -q '(NEEDED)' <<<"$d" || { echo "build-holt: $1 needs shared libraries: not static" >&2; return 1; }
}

# HOLT_CRATE=rescue's record, OUT/bko-rescue.code (the header).  rescue_code DIR: the digest of
# bko-rescue's sources in DIR, a repo-shaped tree.  record_code CODE: the binary that has just
# landed is built from CODE; none ("") leaves no record, said.
rescue_code() {
    local t2; t2=$(dirname "$HERE")/test2; [[ -f $t2/t2lib/keys.py ]] || t2=$WORK/testvm/test2
    python3 -I -B -c 'import sys
sys.path.insert(0, sys.argv[1])
from t2lib import keys
print(keys.rescue_code(keys.TreeSource(sys.argv[2], scope=keys.RESCUE_SCOPE)))' "$t2" "$1"
}
record_code() {
    local r=$OUT/$BIN.code
    rm -f "$r"
    if [[ -z $1 ]]; then
        echo "build-holt: no $r: this build can't say which sources it is from (an earlier build's target/, or no digest of them), so img-refresh-rescue.sh won't take it into production's set" >&2
        return 0
    fi
    echo "$1 $(sha256sum "$OUT/$BIN" | cut -d' ' -f1)" >"$r.part" && mv -f "$r.part" "$r"
}

if [[ $PLATFORM == linux || $PLATFORM == linux-arm64 ]]; then
    [[ -n ${TMPDIR:-} && -d $TMPDIR ]] ||
        { echo "build-holt: $PLATFORM: TMPDIR must name a directory for cargo's target/ (one in the RAM disk, under cmp-run.sh --reserve)" >&2; exit 2; }
    t=x86_64-unknown-linux-gnu job=()
    if [[ $PLATFORM == linux-arm64 ]]; then
        # Natively, on an arm64 host: its toolchain homes, its job_slice.
        t=aarch64-unknown-linux-gnu
        [[ $(uname -m) == aarch64 ]] ||
            { echo "build-holt: linux-arm64 builds natively on an arm64 host (testvm/hosts.json's arch: bigfoot), not on this $(uname -m) one" >&2; exit 2; }
        HOSTS_SH=$(dirname "$HERE")/hosts.sh; [[ -f $HOSTS_SH ]] || HOSTS_SH=$WORK/testvm/hosts.sh
        # shellcheck source=../hosts.sh
        . "$HOSTS_SH"
        hosts_rust_env || { echo "build-holt: no toolchain homes from testvm/hosts.json" >&2; exit 1; }
        # Its job_slice, unless this runs in it already (cmp-run.sh --reserve's scope is there).
        slice=$(hosts_get "$(uname -n)" job_slice 2>/dev/null || true)
        if [[ -n $slice ]] && ! grep -q "/$slice/" /proc/self/cgroup 2>/dev/null; then
            mapfile -t job < <(hosts_job_prefix "$(uname -n)")
        fi
    fi
    command -v readelf >/dev/null ||
        { echo "build-holt: $PLATFORM: no readelf (binutils), for $BIN's static check" >&2; exit 1; }
    if [[ -n ${CARGO:-} ]]; then
        cargo=$CARGO
        [[ -x $cargo ]] || { echo "build-holt: no $cargo" >&2; exit 1; }
    else
        tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}
        cargo=$HOME/.cargo/bin/cargo rustup=$HOME/.cargo/bin/rustup
        [[ -x $cargo && -x $rustup ]] || { echo "build-holt: no rustup in ~/.cargo/bin (https://rustup.rs) for Rust $tc" >&2; exit 1; }
        # rustup's proxies (cargo, and the rustc it runs) take this over the
        # default, and with RUSTUP_AUTO_INSTALL=0 fail rather than install it.
        export RUSTUP_TOOLCHAIN=$tc RUSTUP_AUTO_INSTALL=0
        "$rustup" run "$tc" rustc -V >/dev/null 2>&1 ||
            { echo "build-holt: no Rust $tc (HOLT_RUST_TOOLCHAIN): rustup toolchain install $tc --profile minimal" >&2; exit 1; }
        "$rustup" target list --installed --toolchain "$tc" 2>/dev/null | grep -qxF $t ||
            { echo "build-holt: Rust $tc has no $t target: rustup target add --toolchain $tc $t" >&2; exit 1; }
    fi
    # From a copy of the tree, as the guests build: cargo may rewrite Cargo.lock.
    if [[ $CRATE != holt ]]; then
        tree=$TMPDIR/$CRATE-src
        rm -rf "$tree"; mkdir -p "$tree"
        more=()   # what bko-rescue's tests read beside the crate
        if [[ $CRATE == rescue ]]; then
            what=(rescue holt/src/json.rs)
            [[ -d $SRC/testvm/rescue && -f $SRC/holt/src/bip39-english.txt ]] && more=(holt/src/bip39-english.txt testvm/rescue)
        elif [[ $CRATE == mondo ]]; then what=(LICENSE mondo holt/src)
        else what=(backup holt/Cargo.toml holt/Cargo.lock holt/LICENSE holt/src holt/tests stick/config-partition); fi
        tar -C "$SRC" --exclude="$CRATE/target" -cf - "${what[@]}" ${more[@]+"${more[@]}"} | tar -C "$tree" -xf -
        # A recorded commit is built with no older target/: git archive gives a file its commit's
        # time, so cargo would take an older commit's sources for built and leave the last binary.
        [[ ! $(cat "$tree/rescue/COMMIT" 2>/dev/null) =~ ^[0-9a-f]{40}$ ]] || rm -rf "$TMPDIR/rescue-target"
        [[ $CRATE != mondo ]] || rm -rf "$TMPDIR/mondo-target"
        code=
        [[ $CRATE != rescue || -e $TMPDIR/rescue-target ]] || code=$(rescue_code "$tree") || code=
        rv=$("$(dirname "$cargo")/rustc" --version 2>/dev/null || echo unknown)" $UNROLL_FIX"
        echo "$rv"
        drop_last
        ((${#job[@]} == 0)) || job+=(env HOME="$HOME" PATH="$PATH"
            ${RUSTUP_HOME:+RUSTUP_HOME="$RUSTUP_HOME"} ${CARGO_HOME:+CARGO_HOME="$CARGO_HOME"}
            ${RUSTUP_TOOLCHAIN:+RUSTUP_TOOLCHAIN="$RUSTUP_TOOLCHAIN"} ${RUSTUP_AUTO_INSTALL:+RUSTUP_AUTO_INSTALL="$RUSTUP_AUTO_INSTALL"})
        if ! (cd "$tree/$CRATE" && ${job[@]+"${job[@]}"} env RUSTFLAGS="-C target-feature=+crt-static $UNROLL_FIX" CARGO_TARGET_DIR="$TMPDIR/$CRATE-target" \
                "$cargo" build --release --offline --target $t) >"$LOGS/build.log" 2>&1; then
            grep -E "^(error|warning)" -A 6 "$LOGS/build.log" | head -80 >&2
            exit 1
        fi
        b=$TMPDIR/$CRATE-target/$t/release/$BIN
        "$b" --version
        is_static "$b" || exit 1
        cp "$b" "$OUT/$BIN.part"
        chmod 755 "$OUT/$BIN.part"
        ! linux_only || drop_build
        mv "$OUT/$BIN.part" "$OUT/$BIN"
        if linux_only; then
            write_build "$("$b" --version | awk 'NR == 1 { print $NF }')"
            info "$PLATFORM" "$(sha256sum "$OUT/$BIN" | cut -d' ' -f1)" "$rv"
            ls -l "$OUT/$BIN"
            exit 0
        fi
        record_code "$code"
        arc=0; (cd "$tree/rescue" && sh abi/check.sh "$OUT/$BIN" ${HOLT_ABI_CC:+"$HOLT_ABI_CC"}) >"$LOGS/abi.log" 2>&1 || arc=$?
        av=ok; [[ $arc == 0 ]] || av=FAIL
        tests=none
        if ((${#more[@]})); then
            tests=FAIL
            # (TMPDIR=/tmp: some tests read a path under it off an 80-column screen, where the
            # reservation's, /mnt/bko-ram/t2b-rescue-RUN-linux, would wrap.  They write little.)
            if (cd "$tree/rescue" && ${job[@]+"${job[@]}"} env TMPDIR=/tmp CARGO_TARGET_DIR="$TMPDIR/rescue-target" CARGO_INCREMENTAL=0 \
                    CARGO_PROFILE_DEV_DEBUG=0 "$cargo" test --locked --offline) >"$LOGS/test.log" 2>&1; then
                n=$(awk '/^test result: ok\. / { n += $4 } END { print n + 0 }' "$LOGS/test.log")
                ((n == 0)) || tests="ok $n"
            fi
        fi
        built "$(cat "$tree/rescue/COMMIT" 2>/dev/null)" "$tests" "$(sha256sum "$b" | cut -d' ' -f1)"
        info "$PLATFORM" "$(sha256sum "$OUT/$BIN" | cut -d' ' -f1)" "$rv" "$av"
        ls -l "$OUT/$BIN"
        abi_verdict "$arc"
        if [[ $tests == FAIL ]]; then
            grep -E '^test .* FAILED$|^error|^test result: FAILED' "$LOGS/test.log" | head -20 >&2 || true
            echo "build-holt: $OUT/$BIN built, but bko-rescue's own tests failed ($LOGS/test.log)" >&2
            exit 3
        fi
        exit 0
    fi
    tree=$TMPDIR/holt-src
    rm -rf "$tree"; mkdir -p "$tree"
    tar -C "$SRC" -cf - Cargo.toml Cargo.lock LICENSE src tests | tar -C "$tree" -xf -
    rv=$("$(dirname "$cargo")/rustc" --version 2>/dev/null || echo unknown)" $UNROLL_FIX"
    echo "$rv"
    # In the host's job_slice (none: as it is), with the environment the
    # build needs (the prefix's setpriv --reset-env clears it).
    ((${#job[@]} == 0)) || job+=(env HOME="$HOME" PATH="$PATH"
        ${RUSTUP_HOME:+RUSTUP_HOME="$RUSTUP_HOME"} ${CARGO_HOME:+CARGO_HOME="$CARGO_HOME"}
        ${RUSTUP_TOOLCHAIN:+RUSTUP_TOOLCHAIN="$RUSTUP_TOOLCHAIN"} ${RUSTUP_AUTO_INSTALL:+RUSTUP_AUTO_INSTALL="$RUSTUP_AUTO_INSTALL"})
    if ! (cd "$tree" && ${job[@]+"${job[@]}"} env RUSTFLAGS="-C target-feature=+crt-static $UNROLL_FIX" CARGO_TARGET_DIR="$TMPDIR/holt-target" \
            "$cargo" build --release --offline --target $t) >"$LOGS/build.log" 2>&1; then
        grep -E "^(error|warning)" -A 6 "$LOGS/build.log" | head -80 >&2
        exit 1
    fi
    b=$TMPDIR/holt-target/$t/release/bko-holt
    "$b" --version
    is_static "$b" || exit 1
    cp "$b" "$OUT/bko-holt.part"
    chmod 755 "$OUT/bko-holt.part"
    [[ $PLATFORM != linux-arm64 ]] || drop_build
    mv "$OUT/bko-holt.part" "$OUT/bko-holt"
    [[ $PLATFORM != linux-arm64 ]] || write_build "$("$b" --version | awk 'NR == 1 { print $NF }')"
    info "$PLATFORM" "$(sha256sum "$OUT/bko-holt" | cut -d' ' -f1)" "$rv"
    ls -l "$OUT/bko-holt"
    exit 0
fi

# The vm-lib.sh of this script's testvm/ (a private copy's own), else the synced one.
VM_LIB=$(dirname "$HERE")/vm-lib.sh; [[ -f $VM_LIB ]] || VM_LIB=$WORK/testvm/vm-lib.sh
VM_LIB_DIR=$(dirname "$VM_LIB")
# shellcheck source=../vm-lib.sh
. "$VM_LIB"
# shellcheck source=illumos-cc.sh
. "$HERE/illumos-cc.sh"
key=$WORK/vms/$VM/id_ed25519
[[ -f $WORK/vms-bko-build/$VM-rust.qcow2 ]] && key=$WORK/vms-bko-build/$VM.id_ed25519
# Boot the build guest (its -rust image when there is one), on a throwaway
# overlay.  A boot whose sshd never answered is booted once more, a new
# machine: haiku6 hung in driver init on Czerny 2026-12-08 (its serial log
# stopped a minute in) and the build failed after vm_boot's 600 s, where the
# three builds before it had booted.  The first try's serial.log and
# vm-run.log stay as serial-try1.log and vm-run-try1.log.  vm_boot's other
# failures (no guest, the port taken, QEMU gone) are no hang: not retried.
boot_build_guest() {
    local try rc err hang
    for try in 1 2; do
        rc=0 err=$LOGS/vm-boot-try$try.err
        mkdir -p "$LOGS"
        if [[ -f $WORK/vms-bko-build/$VM-rust.qcow2 ]]; then
            VM_IMAGE=$WORK/vms-bko-build/$VM-rust.qcow2 VM_IMAGE_KEY=$key \
                vm_boot "$VM" "$PORT" "$LOGS" --snapshot --cpus 4 --memory 4096 2>"$err" || rc=$?
        else
            vm_boot "$VM" "$PORT" "$LOGS" --snapshot --cpus 4 --memory 4096 2>"$err" || rc=$?
        fi
        cat "$err" >&2
        hang=no; grep -q "sshd didn't come up" "$err" && hang=yes
        rm -f "$err"
        ((rc != 0)) || return 0
        [[ $try == 1 && $hang == yes ]] || return "$rc"
        echo "build-holt: booting $VM once more (the first try's console: $LOGS/serial-try1.log)" >&2
        mv -f "$LOGS/serial.log" "$LOGS/serial-try1.log" 2>/dev/null || true
        mv -f "$LOGS/vm-run.log" "$LOGS/vm-run-try1.log" 2>/dev/null || true
    done
}
# A kept build guest already on PORT.
up=no
if [[ -n $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]]; then
    VM_GUEST=$VM VM_PORT=$PORT VM_KEY=$key
    T=15 vm_ssh true 2>/dev/null && up=yes
fi
if [[ $stop == yes ]]; then
    [[ $up == yes ]] && { T=30 vm_ssh '/sbin/poweroff || /sbin/shutdown -p now || /usr/sbin/shutdown -y -i5 -g0 || shutdown' >/dev/null 2>&1; echo "stopped the $VM build guest on $PORT"; }
    for _ in $(seq 30); do [[ -z $(ss -Hltn "sport = :$PORT" 2>/dev/null) ]] && exit 0; sleep 2; done
    pkill -f "^qemu-system.*:$PORT-:22"; exit 0
fi
if [[ $up == yes && $keep == yes ]]; then
    echo "Using the $VM build guest already on port $PORT"
else
    [[ $up == yes ]] && { echo "build-holt: port $PORT is in use (a kept build guest? --keep uses it, --stop stops it)" >&2; exit 1; }
    [[ $keep == yes ]] || trap vm_halt EXIT
    boot_build_guest
fi
env="PATH=$GUEST_PATH; export PATH"
# Haiku: HaikuPorts' newest Rust (rust_bin) is 1.94.1, and Haiku has no rustup, so cargo is told
# not to refuse our rust-version, 1.95.  That works only while holt/ and rescue/ use nothing newer
# than 1.94.1, which gate:holt and gate:rescue check (their haiku step).  Drop this and those
# steps once haiku6's rust_bin is 1.95 or later.
no_floor=
[[ $PLATFORM != haiku ]] || no_floor=" --ignore-rust-version"
# illumos: libgcc linked statically, so that the binaries need no gcc runtime.  std's unwind
# crate names -lgcc_s, and omnios60's gcc 15 links it from /usr/gcc/15/lib/amd64 (its runpath),
# which OpenIndiana 2026.10 lacks, as it lacks /usr/lib/amd64/libgcc_s.so.1 (holt:oi2610:
# "libgcc_s.so.1: open failed", t2h-20261221T1524-1430).  A wrapper links gcc's libgcc_eh.a
# for it (-lgcc_eh: there is no libgcc_eh.so), as holt-cross.sh's link does (E2 step 0
# compares the two); -static-libgcc would do nothing, rustc links with -nodefaultlibs.
# bko-rescue (HOLT_CRATE=rescue) is linked so too.  gcc, as OmniOS's rustc links (omnios60
# has no cc).  The wrapper is illumos-cc.sh's vm_illumos_cc, holt-e2.sh's native tests' too.
vm_illumos_cc "$PLATFORM"
# illumos: a binary (FILE, a .part) whose DT_NEEDED still names libgcc_s is removed, exit 1, as
# holt-cross.sh refuses its own (holt_e2.py unneeded): nothing else checks bko-rescue's.
no_libgcc_s() {  # FILE
    [[ $PLATFORM == illumos ]] || return 0
    python3 -I "$HERE/holt_e2.py" unneeded "$1" libgcc_s >>"$LOGS/build.log" 2>&1 && return 0
    rm -f "$1"
    echo "build-holt: the illumos $BIN must need no libgcc_s (/tmp/bko-cc's -lgcc_eh): $(tail -n 1 "$LOGS/build.log")" >&2
    exit 1
}
if ! vm_ssh "$env; command -v cargo && command -v cc" >/dev/null 2>&1; then
    echo "Installing Rust"
    # One more try after a failed install: a package fetch fails now and then
    # (DragonFly's mirror, holt-ref ref-20261218-bsd4: "An error occurred while
    # fetching package").  The first try's output: rust-install-try1.log.
    if ! vm_ssh "$env; $RUST" >"$LOGS/rust-install.log" 2>&1; then
        echo "build-holt: installing Rust failed; once more in 30 s ($LOGS/rust-install-try1.log)" >&2
        mv -f "$LOGS/rust-install.log" "$LOGS/rust-install-try1.log"
        sleep 30
        vm_ssh "$env; $RUST" >"$LOGS/rust-install.log" 2>&1 || { tail -20 "$LOGS/rust-install.log" >&2; exit 1; }
    fi
    # Haiku: haiku_devel must match the haiku package, so pkgman upgrades
    # that too when the guest is behind its repository, and none of it takes
    # effect until the next boot.  The guest reboots in the same QEMU, so on
    # the same throwaway overlay; /tmp is emptied at boot.
    if grep -q 'A reboot is necessary' "$LOGS/rust-install.log"; then
        echo "Rebooting into the upgraded system"
        T=30 vm_ssh 'touch /tmp/bko-before-reboot && shutdown -r -q' >/dev/null 2>&1 || true
        deadline=$((SECONDS + 600))
        until T=15 vm_ssh '[ ! -e /tmp/bko-before-reboot ]' 2>/dev/null; do
            [[ $SECONDS -lt $deadline ]] || { echo "build-holt: $VM's sshd didn't come back after the reboot (serial console: $LOGS/serial.log)" >&2; exit 1; }
            [[ -z $VM_PID ]] || kill -0 "$VM_PID" 2>/dev/null || { echo "build-holt: QEMU exited during the reboot; $LOGS/vm-run.log says:" >&2; tail -n 5 "$LOGS/vm-run.log" >&2; exit 1; }
            sleep 5
        done
    fi
fi
rv=$(vm_ssh "$env; rustc --version")" $UNROLL_FIX"
echo "$rv"
if [[ $CRATE == rescue ]]; then
    # In /tmp/rescue, the repo-shaped tree; --keep keeps its rescue/target, but not under a
    # recorded commit, which gets no older one (see the Linux branch).
    clean='rm -rf /tmp/rescue && mkdir /tmp/rescue'
    kept=no
    [[ $keep == yes && ! $(cat "$SRC/rescue/COMMIT" 2>/dev/null) =~ ^[0-9a-f]{40}$ ]] && kept=yes &&
        clean='mkdir -p /tmp/rescue && rm -rf /tmp/rescue/holt /tmp/rescue/rescue/src /tmp/rescue/rescue/tests /tmp/rescue/rescue/abi /tmp/rescue/rescue/COMMIT'
    drop_last
    code=
    [[ $kept == yes ]] || code=$(rescue_code "$SRC") || code=
    tar -C "$SRC" --exclude=rescue/target -czf - rescue holt/src/json.rs | T=600 vm_ssh "$clean && cd /tmp/rescue && gzip -dc | tar -xf -"
    [[ -z $code || $(rescue_code "$SRC") == "$code" ]] ||
        { echo "build-holt: $SRC changed while it was copied into the guest: build again" >&2; exit 1; }
    if ! T=3600 vm_ssh "$env; cd /tmp/rescue/rescue && env RUSTFLAGS='$UNROLL_FIX' cargo build --release --offline$no_floor 2>&1" >"$LOGS/build.log"; then
        grep -E "^(error|warning)" -A 6 "$LOGS/build.log" | head -80 >&2
        exit 1
    fi
    vm_ssh "/tmp/rescue/rescue/target/release/bko-rescue --version"
    vm_ssh 'cat /tmp/rescue/rescue/target/release/bko-rescue' >"$OUT/$BIN.part"
    no_libgcc_s "$OUT/$BIN.part"
    chmod 755 "$OUT/$BIN.part"
    sum=$(sha256sum "$OUT/$BIN.part" | cut -d' ' -f1)
    mv "$OUT/$BIN.part" "$OUT/$BIN"
    record_code "$code"
    # The header test, in this boot, with the guest's own cc and headers.
    arc=0; T=600 vm_ssh "$env; cd /tmp/rescue/rescue && sh abi/check.sh target/release/bko-rescue ${HOLT_ABI_CC:-} 2>&1" >"$LOGS/abi.log" || arc=$?
    av=ok; [[ $arc == 0 ]] || av=FAIL
    commit=$(vm_ssh 'cat /tmp/rescue/rescue/COMMIT 2>/dev/null || :')
    built "$commit" none "$sum"
    info "$PLATFORM" "$(sha256sum "$OUT/$BIN" | cut -d' ' -f1)" "$rv" "$av"
    ls -l "$OUT/$BIN"
    abi_verdict "$arc"
    exit 0
fi
# --keep: the tree replaced, target/ kept (tar keeps the files' mtimes, so
# cargo rebuilds what changed).
clean='rm -rf /tmp/holt && mkdir /tmp/holt'
[[ $keep == yes ]] && clean='mkdir -p /tmp/holt && rm -rf /tmp/holt/src /tmp/holt/tests'
tar -C "$SRC" -czf - Cargo.toml Cargo.lock LICENSE src tests | T=600 vm_ssh "$clean && cd /tmp/holt && gzip -dc | tar -xf -"
if ! T=3600 vm_ssh "$env; cd /tmp/holt && env RUSTFLAGS='$UNROLL_FIX' cargo build --release --offline$no_floor 2>&1" >"$LOGS/build.log"; then
    grep -E "^(error|warning)" -A 6 "$LOGS/build.log" | head -80 >&2
    exit 1
fi
vm_ssh "/tmp/holt/target/release/bko-holt --version"
vm_ssh 'cat /tmp/holt/target/release/bko-holt' >"$OUT/bko-holt.part"
no_libgcc_s "$OUT/bko-holt.part"
chmod 755 "$OUT/bko-holt.part"
mv "$OUT/bko-holt.part" "$OUT/bko-holt"
info "$PLATFORM" "$(sha256sum "$OUT/bko-holt" | cut -d' ' -f1)" "$rv"
ls -l "$OUT/bko-holt"
