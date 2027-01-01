#!/usr/bin/env bash
# The binaries of bko-backup's QEMU proofs (README.md), on an amd64 build
# host, from the copy of the tree this lies in (WT/src): into WT/proof-bin.
#
#   build.sh [--holt]
#
#   bko-backup, bko-backup-proof   built, release, static glibc
#   rustic-bko                     the shipped set's (~/backotter-work/bko-bin)
#   bko-holt                       holt-bin's; --holt: built from WT/src too
#   backup-commit, holt-commit     what they were made from (WT/src/.head,
#                                  which README.md's copy writes)
set -uo pipefail
die() { echo "build.sh: $*" >&2; exit 2; }
SRC=$(realpath "$(dirname "${BASH_SOURCE[0]}")/../..")
WT=$(dirname "$SRC")
[[ $SRC == */src ]] || die "$SRC isn't a copy WT/src of the tree (README.md)"
HOLT=
case ${1:-} in "") ;; --holt) HOLT=1 ;; *) die "usage: build.sh [--holt]" ;; esac
W=$HOME/backotter-work OUT=$WT/proof-bin TRIPLE=x86_64-unknown-linux-gnu
. "$SRC/testvm/hosts.sh" && hosts_rust_env "$(hostname -s)" 2>/dev/null
export RUSTUP_AUTO_INSTALL=0 PATH=$HOME/.cargo/bin:$PATH RUSTUP_TOOLCHAIN=${RUSTUP_TOOLCHAIN:-1.95.0}
# Rust issue 164297: Rust before 1.100.0 can silently make wrong code.  This flag stops it.
# Every build of ours gets it, whatever its Rust; when it may go: docs/rust-fault-164297.md.
UNROLL_FIX='-C llvm-args=-unroll-runtime=false'
unset CARGO_ENCODED_RUSTFLAGS   # (cargo would take it instead of RUSTFLAGS)
mkdir -p "$OUT" || exit 1
build() {  # CRATE BIN [CARGO_ARG...]
    local crate=$1 bin=$2; shift 2
    (cd "$SRC/$crate" && CARGO_TARGET_DIR=$WT/target-static RUSTFLAGS="-C target-feature=+crt-static $UNROLL_FIX" \
        cargo build --offline --release --bin "$bin" --target $TRIPLE "$@" 2>&1 | tail -3) || exit 1
    cp "$WT/target-static/$TRIPLE/release/$bin" "$OUT/" || exit 1
}
build backup bko-backup
build backup bko-backup-proof --features proof
head=$(cat "$SRC/.head" 2>/dev/null || echo unknown)
echo "$head" > "$OUT/backup-commit"
if [[ -n $HOLT ]]; then
    build holt bko-holt
    echo "$head" > "$OUT/holt-commit"
else
    cp "$W/holt-bin/linux/bko-holt" "$OUT/" && cat "$W/holt-bin/linux/COMMIT" > "$OUT/holt-commit" || exit 1
fi
cp "$W/bko-bin/linux/rustic-bko" "$OUT/" || exit 1
"$OUT/bko-backup" --version; "$OUT/rustic-bko" --version
sha256sum "$OUT"/*
