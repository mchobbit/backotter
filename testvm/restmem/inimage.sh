#!/usr/bin/env bash
# inimage.sh: a whole-machine restore by bko-holt load inside the Linux rescue
# image, booted in QEMU on a farm host, measured (docs/design/rescue-ram.md,
# "Restore memory").  As m, in a reservation of the SSD (the target disk and
# the guest's memory):
#
#   cd ~/backotter-work/restmem-wt
#   WEAR_TAG=RESTMEM:RUN ~/backotter-work/cmp-run.sh --reserve-ssd D M \
#       testvm/restmem/inimage.sh WORK SRC_DISK MEM_MIB [--cpus N] [--no-toram | --lowmem | --default] [--through STAGE] [--run-size SIZE] [--holt FILE] [--port P]
#
# WORK is restmem.sh fetch's (WORK/disk.img, its repo/ and pw, WORK/repo.json's
# snapshot_path) with the machine's layout.json at WORK/layout.json.  The image
# is the host's pinned Linux --test image (T2_HOST_ROOT, default /bkoscratch/
# test2, img-pin/linux/rescuer.img), behind a 16 GiB qcow2 overlay; with toram
# (the default) the overlay's menu default is the run from RAM serial entry
# (stick/boot-test.py's toram_patches), so casper copies the image to RAM, or
# falls back to the stick when the copy doesn't fit, as on a machine that
# small.  The guest: UEFI with Secure Boot (vm-run --uefi), MEM_MIB of memory,
# N CPUs (default 2: the archiver's memory grows with its threads, one per
# CPU), the overlay (serial bkostick), a blank qcow2 target of SRC_DISK's
# size in the layout (bkotgt0), and WORK/disk.img (bkorepo), all virtio.
# img-boot.py picks Shell at the console and starts sshd with a key made for
# this run; inimage-inner.sh (copied onto the repository disk) then runs load
# and samples memory inside the guest.  Its records are copied to
# RECORDS/inimage-MEM-cN-{toram|stick|lowmem|default}-STAMP (RECORDS: restmem.sh's records_of WORK),
# one line goes to RECORDS/inimage.tsv, and the guest is powered off.  WORK/disk
# is unmounted for the run (the guest has the disk) and mounted again after.
# --run-size SIZE remounts the guest's /run that size (tmpfs size=, 1024M)
# before load: see inimage-inner.sh.  --holt FILE (a static Linux bko-holt,
# build-holt.sh linux's) runs that bko-holt instead of the image's: it is
# copied onto the repository disk as bko-holt, and inimage-inner.sh runs it
# from there (read-only, outside the tree load restores); without --holt an
# earlier run's copy is removed, so the image's own runs.
# --lowmem (docs/design/boot-menu.md, LR2 and "Automatic low-RAM mode";
# implies --no-toram): the image's low-RAM mode, from the stick with
# bko.lowmem on the kernel's command line (no menu entry has it since
# 579325bc; the older images' "Restore this PC (low RAM)" did).  The top
# entries' bko.restore starts the console's restore, so the overlay's menu
# default is the --test image's serial BackOtter menu entry (boot-test.py's
# TEST_DEFAULT) and that entry's "console=tty0 " becomes "bko.lowmem   " (the
# same length, so every copy of the menu is patched in place; the kernel's
# console is then the serial port alone).  TEST_DEFAULT and TORAM_PATH are
# the menu's paths since 579325bc; an image with an older menu gets the same
# entry by its own path (boot-test.py's BOOT_ENV_ALIASES).  The image then
# sizes zram0 for low RAM itself (lowmem-zram), and inimage-inner.sh runs
# load under the image's own lowmem_cap (bko-stick-lib), as
# bko-stick-restore does on that boot.
# --default (boot-menu.md, "Automatic low-RAM mode"; implies --no-toram): the
# top "Restore this PC" entry (bko-restore-ram) itself, made the overlay's
# menu default, with its command line as built (a --test image's: the serial
# console, toram bko.lowmem=auto), but for bko.restore, blanked in place (11
# spaces, every copy of the menu), so that the console shows its menu for
# img-boot.py rather than starting its own restore.  The initrd then decides
# as on a real PC of MEM_MIB: under 3.0 GiB of MemTotal no RAM copy and the
# mark /run/backotter-lowmem (low-RAM mode), else the copy; inimage-inner.sh
# runs load under lowmem_cap whenever the image is in low-RAM mode
# (bko.lowmem or the mark).
# inimage.tsv's last column is the archiver's largest thread count sampled.
# Exit: load's exit status inside the guest; 3 the guest never answered SSH.
set -euo pipefail
HERE=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
TESTVM=$(dirname "$HERE")
STICK=$(dirname "$TESTVM")/stick
LC_ALL=C
export LC_ALL
die() { echo "inimage: $*" >&2; exit 2; }
say() { echo "inimage: $(date -u +%H:%M:%S) $*" >&2; }

(($# >= 3)) || die "usage: inimage.sh WORK SRC_DISK MEM_MIB [--cpus N] [--no-toram | --lowmem | --default] [--through STAGE] [--run-size SIZE] [--holt FILE] [--port P]"
W=$1 SRC=$2 MEM=$3; shift 3
TORAM=1 LOWMEM='' DEFAULT='' THROUGH=close PORT=2796 CPUS=2 RUNSIZE='' HOLT=''
while (($#)); do
    case $1 in
        --no-toram) TORAM=''; shift ;;
        --lowmem) TORAM='' LOWMEM=1 DEFAULT=''; shift ;;
        --default) TORAM='' DEFAULT=1 LOWMEM=''; shift ;;
        --cpus) CPUS=$2; shift 2 ;;
        --run-size) RUNSIZE=$2; shift 2 ;;
        --holt) HOLT=$2; shift 2 ;;
        --through) THROUGH=$2; shift 2 ;;
        --port) PORT=$2; shift 2 ;;
        *) die "unknown $1" ;;
    esac
done
case $W in /bkoscratch/restmem/?*) ;; *) die "WORK must be under /bkoscratch/restmem/: $W" ;; esac
[[ $MEM =~ ^[0-9]+$ ]] || die "MEM_MIB is a number"
[[ -f $W/disk.img && -f $W/layout.json && -f $W/repo.json ]] || die "WORK needs disk.img, layout.json and repo.json (restmem.sh fetch)"
[[ -z $HOLT || ( -f $HOLT && -x $HOLT ) ]] || die "--holt: no executable $HOLT"
[[ ! -e $W/stop ]] || { say "$W/stop is there: nothing done"; exit 75; }
PIN=${T2_HOST_ROOT:-/bkoscratch/test2}/img-pin/linux
[[ -f $PIN/rescuer.img ]] || die "no pinned image $PIN/rescuer.img"
if ss -ltn "sport = :$PORT" | grep -q LISTEN; then die "port $PORT is taken: give --port"; fi
REC=${RESTMEM_RECORDS:-$HOME/backotter-work/restmem/$(basename "$W")}
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
BOOT=stick; [[ -z $TORAM ]] || BOOT=toram; [[ -z $LOWMEM ]] || BOOT=lowmem; [[ -z $DEFAULT ]] || BOOT=default
NAME=inimage-$MEM-c$CPUS-$BOOT${RUNSIZE:+-run$RUNSIZE}${HOLT:+-holt}-$STAMP
V=$W/$NAME          # the run's disks and key (deleted at the end)
OUT=$REC/$NAME      # its records
mkdir -p "$V" "$OUT"
[[ -s $REC/inimage.tsv ]] || printf '%s\n' $'host\trun\tmachine\tfiles\tsnap_mib\trepo_mib\tmem_mib\tcpus\tboot\tcdrom_fs\tcdrom_mib\tmemtotal_mib\tavail_before_mib\tswap_total_mib\tthrough\trc\toom_kill_scope\toom_kernel\twall_s\tpeak_mib\tanon_max_mib\tfile_max_mib\tcurrent_max_mib\tholt_rss_max_mib\tholt_hwm_mib\tarch_rss_max_mib\ttree_rss_max_mib\tavail_min_mib\tswap_used_max_mib\tzram_orig_max_mib\tzram_used_max_mib\tcomms_at_anon_peak\trun_used_max_mib\tarch_threads_max' >"$REC/inimage.tsv"

SNAP=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["snapshot_path"])' "$W/repo.json")
SIZE=$(python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1]))
print(next(x["size_bytes"] for x in d["storage"]["disks"] if x["name"] == sys.argv[2]))' "$W/layout.json" "$SRC")

# The repository disk carries the layout and the inner script; then it goes
# to the guest, unmounted here.
remount=''
if mountpoint -q "$W/disk"; then
    cp "$W/layout.json" "$W/disk/layout.json"
    cp "$HERE/inimage-inner.sh" "$W/disk/inimage-inner.sh"
    if [[ -n $HOLT ]]; then
        cp "$HOLT" "$W/disk/bko-holt.part" && chmod 755 "$W/disk/bko-holt.part" && mv -f "$W/disk/bko-holt.part" "$W/disk/bko-holt"
    else
        rm -f "$W/disk/bko-holt"
    fi
    sync
    sudo umount "$W/disk"
    remount=1
else
    die "$W/disk isn't mounted: restmem.sh fetch mounts it"
fi
QPID=''
# shellcheck disable=SC2317  # run by the trap
finish() {
    if [[ -n $QPID ]] && kill -0 "$QPID" 2>/dev/null; then
        timeout 20 ssh "${SSHO[@]}" poweroff >/dev/null 2>&1 || true
        local i
        for i in $(seq 90); do kill -0 "$QPID" 2>/dev/null || break; sleep 1; done
        if kill -0 "$QPID" 2>/dev/null; then say "QEMU (img-boot.py $QPID) still up: TERM to it"; kill "$QPID" 2>/dev/null || true; fi
        wait "$QPID" 2>/dev/null || true
    fi
    rm -f "$V/stick.qcow2" "$V/target.qcow2" "$V/key" "$V/key.pub"
    cp "$V"/serial.log* "$OUT/" 2>/dev/null || true
    rm -rf --one-file-system "$V"
    if [[ -n $remount ]]; then sudo mount -o loop "$W/disk.img" "$W/disk" && sudo chown "$(id -u):$(id -g)" "$W/disk"; fi
}
trap finish EXIT

qemu-img create -q -f qcow2 -F raw -b "$(readlink -f "$PIN/rescuer.img")" "$V/stick.qcow2" 16G
if [[ -n $TORAM ]]; then
    python3 -I - "$STICK" "$PIN/rescuer.img" "$V/stick.qcow2" "$V" <<'PY'
import importlib.util, os, sys
stick, img, qcow, tmp = sys.argv[1:5]
spec = importlib.util.spec_from_file_location("boot_test", os.path.join(stick, "boot-test.py"))
bt = importlib.util.module_from_spec(spec)
sys.path.insert(0, stick)
spec.loader.exec_module(bt)
# The image's own path for PATH: PATH, else its older menu's (BOOT_ENV_ALIASES).
paths = {i["path"] for i in bt.menu_items(bt.menu_cfg(img, tmp).decode(errors="replace"))}
def own(path):
    return path if path in paths else next(
        (a for a, p in bt.BOOT_ENV_ALIASES.items() if p == path and a in paths), path)
toram = own(bt.TORAM_PATH)
for off, data in bt.default_patches(img, tmp, toram):
    bt.write_overlay(qcow, img, off, data, tmp)
print("toram default:", toram)
PY
elif [[ -n $LOWMEM || -n $DEFAULT ]]; then
    python3 -I - "$STICK" "$PIN/rescuer.img" "$V/stick.qcow2" "$V" "${DEFAULT:+default}" <<'PY'
import importlib.util, mmap, os, sys
stick, img, qcow, tmp, mode = sys.argv[1:6]
spec = importlib.util.spec_from_file_location("boot_test", os.path.join(stick, "boot-test.py"))
bt = importlib.util.module_from_spec(spec)
sys.path.insert(0, stick)
spec.loader.exec_module(bt)
# The image's own path for PATH: PATH, else its older menu's (BOOT_ENV_ALIASES).
paths = {i["path"] for i in bt.menu_items(bt.menu_cfg(img, tmp).decode(errors="replace"))}
def own(path):
    return path if path in paths else next(
        (a for a, p in bt.BOOT_ENV_ALIASES.items() if p == path and a in paths), path)
default = "bko-restore-ram" if mode else own(bt.TEST_DEFAULT)
text = bt.menu_cfg(img, tmp)
# --lowmem: the serial entry the --test image boots by default, made the default whatever
# the image's says, with bko.lowmem in place of console=tty0 (the same length).
# --default: the top "Restore this PC", made the default, bko.restore blanked.
m = bt.DEFAULT_FIELD.search(text)
if not m:
    sys.exit(f"{img}: its menu has no default field (an image from before boot-menu.md B2)")
new = bytearray(text)
field = f'set default="{default}"'.encode().ljust(m.end() - m.start())
if len(field) != m.end() - m.start():
    sys.exit(f"{img}: its default field is too short for {default}")
new[m.start():m.end()] = field
leaf = default.rsplit(">", 1)[-1].encode()
head = new.find(b" --id " + leaf + b" ")       # then "{", or "--class NAME {" since the GRUB designs
if head < 0:
    sys.exit(f"{img}: its menu has no entry {default}")
end = new.find(b"\n}", head)
if mode:
    at = new.find(b" bko.lowmem=auto bko.restore", head, end)
    if at < 0 or new.find(b" console=ttyS0", head, end) < 0:
        sys.exit(f"{img}: {default}'s linux line has no bko.lowmem=auto bko.restore or no serial console"
                 " (an image from before 579325bc, or not --test)")
    at += len(b" bko.lowmem=auto")
    if new[at + 12:at + 13] not in (b" ", b"\n"):
        sys.exit(f"{img}: {default}'s bko.restore is not a word of its own")
    new[at + 1:at + 12] = b" " * 11
else:
    at = new.find(b" console=tty0 ", head, end)
    if at < 0:
        sys.exit(f"{img}: {default}'s linux line has no console=tty0")
    new[at + 1:at + 14] = b"bko.lowmem   "
assert len(new) == len(text)
# Every copy of the whole menu in the image gets the new bytes; GRUB reads one of them.
found = []
with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as mm:
    i = mm.find(text)
    while i >= 0:
        found.append(i)
        i = mm.find(text, i + 1)
heads = len(bt.default_patches(img, tmp, default, text))
if not found or len(found) != heads:
    sys.exit(f"{img}: {len(found)} whole copies of its menu, {heads} of its head: not patched")
for off in found:
    bt.write_overlay(qcow, img, off, bytes(new), tmp)
line = new[new.rfind(b"\n", 0, at) + 1:new.find(b"\n", at)].decode().strip()
print(f"{mode or 'lowmem'}: default {default}, {len(found)} copies: {line}")
PY
fi
qemu-img create -q -f qcow2 "$V/target.qcow2" "$SIZE"
ssh-keygen -q -t ed25519 -N '' -C restmem -f "$V/key"
SSHO=(-i "$V/key" -p "$PORT" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5 root@127.0.0.1)

say "booting $(basename "$(readlink -f "$PIN/rescuer.img")") with ${MEM} MiB, $CPUS CPUs${TORAM:+, run from RAM}${LOWMEM:+, low-RAM mode (bko.lowmem)}${DEFAULT:+, the top Restore entry (toram bko.lowmem=auto)}; target $SRC ($SIZE bytes)${HOLT:+; bko-holt $HOLT}"
SSH_PORT=$PORT python3 -B "$TESTVM/holttest1d/img-boot.py" "$V/serial.log" linux "$V/key.pub" -- \
    "$TESTVM/vm-run" --uefi --memory "$MEM" --cpus "$CPUS" --disk-serials bkostick,bkotgt0,bkorepo \
    --disk "$V/target.qcow2" --disk "$W/disk.img" "$V/stick.qcow2" </dev/null >/dev/null 2>"$V/serial.log.vm-run" &
QPID=$!
up=''
for _ in $(seq 600); do
    kill -0 "$QPID" 2>/dev/null || break
    if timeout 10 ssh "${SSHO[@]}" true 2>/dev/null; then up=1; break; fi
    sleep 1
done
if [[ -z $up ]]; then say "the guest never answered SSH (serial log in $OUT)"; exit 3; fi
say "up; restoring (load through $THROUGH${RUNSIZE:+, /run remounted size=$RUNSIZE})"
t0=$(date +%s)
rc=0
timeout 21600 ssh "${SSHO[@]}" "mkdir -p /mnt/repo && mount -o ro LABEL=BKOREPO /mnt/repo && sh /mnt/repo/inimage-inner.sh '$SRC' '$SNAP' '$THROUGH' '$RUNSIZE'" \
    >"$OUT/inner.out" 2>"$OUT/inner.err" || rc=$?
t1=$(date +%s)
timeout 120 ssh "${SSHO[@]}" 'tar -C /dev/shm/restmem -cf - .' | tar -C "$OUT" -xf - || say "copying the records out failed"
lrc=$(cat "$OUT/rc" 2>/dev/null || echo "?")
say "load exit $lrc (ssh $rc), $((t1 - t0)) s"
python3 -I - "$OUT" "$W/repo.json" "$MEM" "$BOOT" "$lrc" "$((t1 - t0))" "$(hostname -s)" "$THROUGH" "$CPUS" <<'PY' | tee -a "$REC/inimage.tsv"
import json, os, sys
out, repo_json, mem, boot, rc, wall, host, through, cpus = sys.argv[1:10]
repo = json.load(open(repo_json))
def rd(n):
    p = os.path.join(out, n)
    return open(p).read() if os.path.exists(p) else ""
rows = [l.split("\t") for l in rd("samples.tsv").splitlines()[1:] if l.count("\t") >= 16]
def mx(i, f=1):
    return round(max((int(r[i]) for r in rows), default=0) / f)
def mn(i, f=1):
    return round(min((int(r[i]) for r in rows), default=0) / f)
MiB, KiB = 1 << 20, 1024
mi = {l.split(":")[0]: int(l.split()[1]) for l in rd("meminfo.before").splitlines() if l.strip()}
cdrom = rd("cdrom.txt").split()
peak = int(rd("memory.peak").strip() or 0)
ev = dict(l.split() for l in rd("memory.events").splitlines() if l.strip())
# the row where the tree's anon was largest, and its commands
top = max(rows, key=lambda r: int(r[1]), default=None)
cols = [host, os.path.basename(out), "+".join(repo.get("guests", [])), repo.get("files"),
        round((repo.get("bytes") or 0) / MiB), round(repo["repo_bytes"] / MiB), mem, cpus,
        boot, (cdrom[1] if len(cdrom) > 1 else "?"), rd("cdrom-du.txt").split("\t")[0].strip() or "?",
        round(mi.get("MemTotal", 0) / KiB), round(mi.get("MemAvailable", 0) / KiB), round(mi.get("SwapTotal", 0) / KiB),
        through, rc, ev.get("oom_kill", "?"), "yes" if rd("oom.txt").strip() else "no", wall,
        round(peak / MiB), mx(1, MiB), mx(2, MiB), mx(4, MiB),
        mx(5, KiB), mx(6, KiB), mx(7, KiB), mx(8, KiB),
        mn(9, KiB), mx(12, KiB), mx(13, MiB), mx(15, MiB),
        top[16] if top else "-", (max((int(r[17]) for r in rows if len(r) > 17 and r[17].isdigit()), default=0) // 1024) if rows else 0,
        max((int(r[18]) for r in rows if len(r) > 18 and r[18].isdigit()), default=0)]
print("\t".join(str(c) for c in cols))
PY
exit "$( [[ $lrc =~ ^[0-9]+$ ]] && echo "$lrc" || echo 1 )"
