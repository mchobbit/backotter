#!/usr/bin/env bash
# Check where a restore put the files of the filesystems a guest of
# testvm/make-unlisted-mount.sh mounts by systemd units, where no line of
# the running system's fstab mounts them (/mnt/data, an ext4; /media/data, a
# FAT32): each file of the guest's data.json must be on its own filesystem
# (the UUID data.json names, mounted at its path), and the root's own
# directories under them must be empty.  bko-holt load before
# holt/src/load/unlisted.rs made both filesystems again empty and restored
# their files into the root's /mnt/data and /media/data.
#
# ht1.sh's file check sees that too, as missing files (fsmeta.py records
# the trees vm-mount mounts, and the guest's on-disk fstab names both for
# it: make-unlisted-mount.sh's "bko-unlisted" block), but it can't see the
# root's directories under the mounts, nor say why.  This says both.  And,
# given a run's directory, that the source's dump saw the two mounted and
# no fstab line for either, which the comparison rests on.
#
# Usage: check-unlisted-mount.sh [--guest G] [--data FILE] RUN_DIR|IMAGE
#
# RUN_DIR: a ht1.sh run's directory (R), kept whole: HT_RAM=0 HT_CLEAN=0 (on
# /bkoscratch, so R is /bkoscratch/holttest1d/RUN/G and nothing is deleted
# at the end), or a failed run's.  It needs dst-0.qcow2 (dst-1... are added
# as vm-mount --disk, in order) and reads dumps/src.json when there is one;
# the run's VMs must be down.  IMAGE: a disk image to check instead, such
# as the guest's own (vms/G/G.qcow2), which must pass.
# --guest G: the guest; default RUN_DIR's last part, or IMAGE's name less .qcow2
# --data FILE: the guest's data.json; default ~/backotter-work/vms/G/data.json
#   (VMS names another directory than ~/backotter-work/vms)
#
# It mounts the disk read-only with vm-mount (which takes the nbd lock) at a
# directory of its own under TMPDIR, and the root filesystem alone, a
# read-only bind, beside it; both go again at the end.  Nothing is written.
# Prints a PASS or FAIL line per check, then RESULT: PASS or RESULT: FAIL.
# Exit 0 when all passed, 1 when one failed, 2 when it refused to start.
# Runs as an ordinary user, with sudo -n for vm-mount, mount and reading the
# files.  Needs qemu-img, findmnt, blkid, python3.

set -uo pipefail
export PATH=$PATH:/usr/sbin:/sbin
here=$(dirname "$(realpath "$0")")
T=$(dirname "$here")
VMS=${VMS:-$HOME/backotter-work/vms}
die() { echo "check-unlisted-mount: $*" >&2; exit 2; }
usage() { die "usage: $0 [--guest G] [--data FILE] RUN_DIR|IMAGE"; }

guest="" data=""
while [[ ${1:-} == --* ]]; do
    [[ $# -ge 2 ]] || usage
    case $1 in
        --guest) guest=$2 ;;
        --data) data=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ $# -eq 1 ]] || usage
target=${1%/} run="" disks=()
if [[ -d $target ]]; then
    run=$target
    for ((i = 0; ; i++)); do
        [[ -f $run/dst-$i.qcow2 ]] || break
        disks+=("$run/dst-$i.qcow2")
    done
    ((${#disks[@]})) || die "no $run/dst-0.qcow2: the run's restored disk was deleted (HT_RAM=0 HT_CLEAN=0 keep it)"
    G=${guest:-$(basename "$run")}
elif [[ -f $target ]]; then
    disks=("$target")
    G=${guest:-$(basename "$target" .qcow2)}
else
    die "no such run directory or image: $target"
fi
[[ $G =~ ^[A-Za-z0-9._+-]+$ ]] || die "guest '$G': a plain name"
data=${data:-$VMS/$G/data.json}
[[ -f $data ]] || die "no $data (make-unlisted-mount.sh's; --data FILE)"
mapfile -t mounts < <(python3 -I -c '
import json, sys
for m in json.load(open(sys.argv[1]))["mounts"]:
    print(m["path"], m["fstype"], m["uuid"])' "$data" 2>/dev/null)
((${#mounts[@]})) || die "$data names no filesystem"
for t in qemu-img findmnt blkid python3; do command -v "$t" >/dev/null || die "needs $t"; done
sudo -n true || die "needs sudo -n (vm-mount)"
for d in "${disks[@]}"; do
    # (qemu-img takes the image's lock: a VM of the run that is still up holds it.)
    sudo -n qemu-img info "$d" >/dev/null 2>&1 || die "$d is in use or unreadable: is the run's rescuer or restored boot still up?"
done

tmp=$(mktemp -d "${TMPDIR:-/tmp}/check-unlisted.XXXXXX") || die "no directory made under ${TMPDIR:-/tmp}"
tree=$tmp/tree rootv=$tmp/root
cleanup() {
    local rc=$?
    if mountpoint -q "$rootv" 2>/dev/null; then sudo -n umount "$rootv" >/dev/null 2>&1 || :; fi
    if mountpoint -q "$tree" 2>/dev/null; then sudo -n "$T/vm-umount" "$tree" >/dev/null 2>&1 || :; fi
    # Never an rm -rf over a disk still mounted.
    if mountpoint -q "$rootv" 2>/dev/null || mountpoint -q "$tree" 2>/dev/null; then
        echo "check-unlisted-mount: $tmp is still mounted: sudo umount $rootv; sudo $T/vm-umount $tree; then remove $tmp" >&2
    else
        rm -rf --one-file-system "$tmp"
    fi
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

fails=0
say() { echo "$*"; }
pass() { say "PASS $*"; }
fail() { say "FAIL $*"; fails=$((fails + 1)); }

say "$G: $(realpath "${disks[0]}")${run:+ (run $run)}, $(date -u +%FT%TZ)"

# The source's dump: what load knew of the two.
if [[ -n $run && -f $run/dumps/src.json ]]; then
    while read -r verdict line; do
        if [[ $verdict == PASS ]]; then pass "$line"; else fail "$line"; fi
    done < <(python3 -I - "$run/dumps/src.json" "$data" <<'PY' 2>&1 || echo "FAIL the source's dump can't be read: dumps/src.json"
import json, sys
st = json.load(open(sys.argv[1]))["storage"]
for m in json.load(open(sys.argv[2]))["mounts"]:
    p = m["path"]
    lines = [e for e in st.get("fstab") or [] if (e.get("file") or "").rstrip("/") == p]
    srcs = [b for b in st.get("backup_sources") or [] if b.get("path") == p]
    if lines:
        print(f"FAIL the source's dump has an fstab line for {p} ({lines[0].get('spec')}): the guest's fstab block wasn't hidden, so this run doesn't test an unlisted mount")
    elif not srcs or srcs[0].get("from") != p or srcs[0].get("fstype") != m["fstype"]:
        print(f"FAIL the source's dump has no backup source {p} of {m['fstype']} mounted there: {srcs[0] if srcs else 'none'}")
    else:
        print(f"PASS the source's dump: {p} a {m['fstype']} mounted there ({srcs[0].get('source')}), in no fstab line")
PY
    )
elif [[ -n $run ]]; then
    say "note: no $run/dumps/src.json: the source's dump isn't checked"
fi

mkdir "$tree" "$rootv"
extra=()
for d in "${disks[@]:1}"; do extra+=(--disk "$d"); done
# shellcheck disable=SC2024   # (the log is ours)
if ! sudo -n "$T/vm-mount" --ro "${extra[@]}" "${disks[0]}" "$tree" >"$tmp/vm-mount.log" 2>&1; then
    fail "vm-mount --ro of $(basename "${disks[0]}"): $(tail -n 1 "$tmp/vm-mount.log")"
    say "RESULT: FAIL ($fails)"
    exit 1
fi

# Each filesystem mounted at its path (by the disk's fstab block), and the one data.json names.
for m in "${mounts[@]}"; do
    read -r path fstype uuid <<<"$m"
    src=$(findmnt -nro SOURCE --mountpoint "$tree$path" 2>/dev/null | tail -n 1)
    if [[ -z $src ]]; then
        fail "nothing mounted at $path: the disk's fstab has no bko-unlisted block, or its $fstype isn't there"
        continue
    fi
    facts=$(sudo -n blkid -p -o export "$src" 2>/dev/null)
    got_t=$(sed -n 's/^TYPE=//p' <<<"$facts") got_u=$(sed -n 's/^UUID=//p' <<<"$facts")
    if [[ $got_t == "$fstype" && ${got_u,,} == "${uuid,,}" ]]; then
        pass "$path: the $fstype of UUID $uuid is mounted there ($src)"
    else
        fail "$path: mounted from $src, a ${got_t:-?} of UUID ${got_u:-?}, not the $fstype of UUID $uuid"
    fi
done

# The root filesystem alone: what is in its own directories under the mounts.
if sudo -n mount --bind "$tree" "$rootv" && sudo -n mount -o remount,bind,ro "$rootv"; then
    while read -r verdict line; do
        if [[ $verdict == PASS ]]; then pass "$line"; else fail "$line"; fi
    done < <(sudo -n python3 -I - "$data" "$tree" "$rootv" <<'PY' 2>&1 || echo "FAIL reading the files failed"
import hashlib, json, os, stat, sys
data, tree, rootv = sys.argv[1:]

def entries(top, fresh=True):
    """Each path under TOP: (type, SHA-256 or link target).  FRESH: TOP is a
    filesystem's own root, whose lost+found its mkfs made."""
    out = {}
    for d, dirs, files in os.walk(top):
        rel = os.path.relpath(d, top)
        if rel == "." and fresh:
            dirs[:] = [x for x in dirs if x != "lost+found"]
        for n in dirs + files:
            p = os.path.join(d, n)
            r = os.path.normpath(os.path.join(rel, n))
            st = os.lstat(p)
            if stat.S_ISLNK(st.st_mode):
                out[r] = ("l", os.readlink(p))
            elif stat.S_ISDIR(st.st_mode):
                out[r] = ("d", "")
            elif stat.S_ISREG(st.st_mode):
                h = hashlib.sha256()
                with open(p, "rb") as f:
                    for b in iter(lambda: f.read(1 << 20), b""):
                        h.update(b)
                out[r] = ("f", h.hexdigest())
            else:
                out[r] = ("?", "")
    return out

def some(names):
    names = sorted(names)
    return ", ".join(names[:3]) + (f" and {len(names) - 3} more" if len(names) > 3 else "")

for m in json.load(open(data))["mounts"]:
    p, fs = m["path"], m["fstype"]
    want = {e[1]: (e[0], e[2]) for e in m["entries"]}
    on = tree + p
    got = entries(on) if os.path.isdir(on) else {}
    missing = [r for r in want if r not in got]
    differ = [r for r in want if r in got and got[r] != want[r]]
    extra = [r for r in got if r not in want]
    if not missing and not differ and not extra:
        print(f"PASS {p}: all {len(want)} of its files are on its {fs}, as the source had them")
    else:
        bits = []
        if missing:
            bits.append(f"{len(missing)} of {len(want)} missing ({some(missing)})")
        if differ:
            bits.append(f"{len(differ)} with other content or type ({some(differ)})")
        if extra:
            bits.append(f"{len(extra)} not the source's ({some(extra)})")
        print(f"FAIL {p}: on its {fs}, " + "; ".join(bits))
    below = rootv + p
    if not os.path.isdir(below) or os.path.islink(below):
        print(f"FAIL the root filesystem has no directory {p} to mount the {fs} on")
        continue
    under = entries(below, fresh=False)
    if under:
        print(f"FAIL the root filesystem's own {p} (under the mount) holds {len(under)} entries: {some(under)}: the {fs}'s files went there")
    else:
        print(f"PASS the root filesystem's own {p} (under the mount) is empty")
PY
    )
else
    fail "a read-only bind of the root filesystem at $rootv"
fi

if ((fails)); then say "RESULT: FAIL ($fails)"; exit 1; fi
say "RESULT: PASS"
