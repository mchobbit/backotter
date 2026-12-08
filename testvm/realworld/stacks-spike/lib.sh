# shellcheck shell=bash
# Sourced by stacks-spike.py's scripts on the booted stick, as root:
#   . "$SPIKE_LIB"
# It sets bko-stick-lib's setting (this checkout's copy, in $SPIKE_DIR) as
# bko-stick-backup does, so a script finds the disks, mounts the installed
# system read-only at $SRC and dumps it (chroot_dump) exactly as the stick's
# backup does; and an EXIT trap that undoes it all, then runs SPIKE_CLOSE.
#
# A layer's script opens its layer itself, read-only, and pushes the command
# that closes it onto SPIKE_CLOSE (run last first, after $SRC is unmounted):
#   cryptsetup open --readonly --key-file "$SPIKE_KEYS/console-passphrase" /dev/X luks-test &&
#       SPIKE_CLOSE+=("cryptsetup close luks-test")
# The guest's passphrase files are in $SPIKE_KEYS (spike_key NAME prints the
# path of the first there is); never print them.

set -uo pipefail
SPIKE_DIR=${SPIKE_DIR:-/run/spike}
SPIKE_KEYS=${SPIKE_KEYS:-/run/spike-keys}
CFG=/mnt/bko-config SRC=/mnt/bko-src RUN=/run/bko-spike BIN=/run/bko-spike/bin
THIS=stacks-spike STEP=start REASON= LOG=/dev/null
mkdir -p -m 700 "$RUN" "$SRC"
LOG=$RUN/spike.log LOGDIR=$RUN
# shellcheck source=/dev/null
. "$SPIKE_DIR/bko-stick-lib"
SPIKE_CLOSE=()

spike_exit() {
    local rc=$? i
    trap - EXIT
    [[ -z $REASON ]] || echo "spike: STOPPED in '$STEP': $REASON"
    unbind
    release_mnt "$SRC"
    findmnt -rn "$SRC" >/dev/null && { umount --recursive "$SRC" || echo "spike: can't unmount $SRC"; }
    for ((i = ${#SPIKE_CLOSE[@]} - 1; i >= 0; i--)); do
        echo "spike: close: ${SPIKE_CLOSE[i]}"
        eval "${SPIKE_CLOSE[i]}" || echo "spike: close failed: ${SPIKE_CLOSE[i]}"
    done
    findmnt -rn "$BIN" >/dev/null && umount "$BIN"
    exit "$rc"
}
trap spike_exit EXIT

# spike_key NAME...: the path of the first of the guest's key files NAME there
# is (console-passphrase, zfs-passphrase, luks-passphrase, luks-keyfile).
spike_key() {
    local k
    for k in "$@"; do
        [[ -s $SPIKE_KEYS/$k ]] && { echo "$SPIKE_KEYS/$k"; return 0; }
    done
    return 1
}

# spike_tools: the image's bko-holt (or --holt's, in /usr/local/bin) in $BIN,
# a tmpfs of our own (the stick's /run is noexec), which chroot_dump's bind of
# /run brings into the chroot, as copy_tools does.
spike_tools() {
    mkdir -p "$BIN"
    findmnt -rn "$BIN" >/dev/null || mount -t tmpfs -o mode=700,size=128M tmpfs "$BIN" || die "can't make $BIN"
    cp "$(command -v bko-holt)" "$BIN/bko-holt" && chmod 755 "$BIN/bko-holt" || die "no bko-holt"
    must "$BIN/bko-holt" --version
}

# spike_state: what is open now (lsblk, md, dm, LVM, ZFS, mounts).
spike_state() {
    lsblk -o NAME,TYPE,FSTYPE,SIZE,RO,MOUNTPOINTS
    cat /proc/mdstat 2>/dev/null
    dmsetup ls 2>/dev/null
    command -v zpool >/dev/null && zpool list -v 2>&1
    findmnt -R "$SRC" 2>/dev/null
    true
}

# spike_dump_summary FILE: the dump's size and sha256, and what it names
# (top-level keys, block devices), not the whole file.
spike_dump_summary() {
    say "dump: $(wc -c <"$1") bytes, sha256 $(sha256sum <"$1" | cut -d' ' -f1)"
    if command -v python3 >/dev/null; then
        python3 - "$1" <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
print("dump keys:", " ".join(sorted(d)) if isinstance(d, dict) else type(d).__name__)
names = set()
def walk(x):
    if isinstance(x, dict):
        for k, v in x.items():
            if k in ("name", "dev", "device", "path", "kname") and isinstance(v, str) and v.startswith(("/dev/", "nvme", "md", "dm-")):
                names.add(v)
            walk(v)
    elif isinstance(x, list):
        for v in x:
            walk(v)
walk(d)
print("dump devices:", " ".join(sorted(names)[:40]))
EOF
    else
        grep -o '"/dev/[^"]*"' "$1" | sort -u | head -n 40 | tr '\n' ' '
        echo
    fi
}
