#!/usr/bin/env bash
# BB4's scan proof (docs/design/bko-backup.md, build steps) on a Linux test
# host: store_scan.rs, with a real file system for the store and the real
# programs (rustic-bko, bko-store, bko-rescue).  As a user with sudo, under
# cmp-run.sh --reserve, WORK in /mnt/bko-ram:
#
#   backup/tests/store-scan.sh WORK RUSTIC_BKO BKO_RESCUE
#
# It builds the test as this user, then makes a 256 MiB image in WORK with
# one GPT partition (bko-store scans partitions, not bare loop devices),
# attaches it (losetup -P) and, in a mount namespace of its own (so no one
# else sees the mount), puts ext4 on the partition, mounts it at WORK/mnt
# for this user, and runs the test as this user there, then its root-only
# part (Machine::pin's bind mount) as root.  The loop device is
# detached and the image removed on every way out.  Nothing else on the
# host is touched: the scan runs with --no-mount.
set -euo pipefail
work=$1 rustic=$2 rescue=$3
here=$(cd "$(dirname "$0")" && pwd)
# The hosts' default Rust may be older than backup/'s rust-version: the pinned one.
export RUSTUP_TOOLCHAIN=${HOLT_RUST_TOOLCHAIN:-1.95.0} RUSTUP_AUTO_INSTALL=0
exe=$(cd "$here/.." && cargo test --offline --no-run --test store_scan --message-format=json 2>/dev/null |
    python3 -c 'import sys, json
for l in sys.stdin:
    try:
        m = json.loads(l)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("target", {}).get("name") == "store_scan" and m.get("executable"):
        print(m["executable"])' | tail -n 1)
[[ -x $exe ]] || { echo "store-scan.sh: the test didn't build" >&2; exit 1; }
mkdir -p "$work"
img=$work/store.img mnt=$work/mnt
mkdir -p "$mnt" "$work/tmp"
rm -f "$img"
truncate -s 256M "$img"
printf 'label: gpt\n,,L\n' | /sbin/sfdisk -q "$img"
trap 'rm -f "$img"' EXIT
sudo unshare -m --propagation private -- bash -euo pipefail -c '
img=$1 mnt=$2 uid=$3 gid=$4 exe=$5 rustic=$6 rescue=$7 tmp=$8 home=$9 path=${10}
loop=$(losetup -f -P --show "$img")
trap "umount \"$mnt\" 2>/dev/null || true; losetup -d \"$loop\"" EXIT
for _ in $(seq 50); do [[ -b ${loop}p1 ]] && break; sleep 0.1; done
mkfs.ext4 -q -L BKOSTORE "${loop}p1"
mount -o nodev,nosuid "${loop}p1" "$mnt"
chown "$uid:$gid" "$mnt"
echo "store-scan.sh: ${loop}p1 (ext4) at $mnt"
setpriv --reuid="$uid" --regid="$gid" --init-groups -- env -i HOME="$home" PATH="$path" TMPDIR="$tmp" \
    BKO_HOLT_TEST_TMP="$tmp" LANG=C.UTF-8 \
    BKO_BACKUP_TEST_SCAN_TOP="$mnt" BKO_BACKUP_TEST_RUSTIC="$rustic" BKO_BACKUP_TEST_RESCUE="$rescue" \
    "$exe" --nocapture --test-threads=1
echo "store-scan.sh: Machine::pin, as root"
env -i HOME=/root PATH="$path" TMPDIR="$tmp" BKO_HOLT_TEST_TMP="$tmp" LANG=C.UTF-8 \
    BKO_BACKUP_TEST_SCAN_TOP="$mnt" \
    "$exe" --ignored --exact pinned_repository_as_root --nocapture --test-threads=1
' store-scan "$img" "$mnt" "$(id -u)" "$(id -g)" "$exe" "$rustic" "$rescue" "$work/tmp" "$HOME" "$PATH"
