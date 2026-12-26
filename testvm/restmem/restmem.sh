#!/usr/bin/env bash
# restmem.sh: how much memory a whole-machine restore takes
# (docs/design/rescue-ram.md, "Restore memory (measured 2026-12-14/15)").
#
# bko-holt load's restore stage runs the archiver once over the whole
# snapshot; that run is the restore's memory peak (bko-holt itself only waits
# for it and reads its progress lines).  This makes a repository of real
# guests' trees and restores it with each archiver, as load does, in a
# transient systemd scope of its own, so its cgroup's figures are the
# restore's alone.  Run on a KVM test host as m (it uses sudo), inside a
# reservation:
#
#   cd ~/backotter-work/restmem-wt
#   WEAR_TAG=RESTMEM:RUN ~/backotter-work/cmp-run.sh --reserve D M \
#       testvm/restmem/restmem.sh repo /mnt/bko-ram/restmem/RUN GUEST [GUEST...]
#   ... restmem.sh restore WORK TOOL [--cap MIB] [--target DIR] [--dry-run] [--label L]
#                          [--leave-out DIR]... [--zram-probe]
#   ... restmem.sh bisect WORK TOOL LOW_MIB HIGH_MIB [--target-base DIR] [--step MIB]
#                          [--leave-out DIR]...
#   ... restmem.sh clean WORK
#   ... restmem.sh fetch WORK URL REST_PW_FILE REPO_PW_FILE DISK_GIB [--path P]
#
# repo WORK GUEST...  mounts each guest's image read-only (testvm/vm-mount
#     --ro, ~/backotter-work/vms/GUEST/GUEST.qcow2) and backs it up with
#     rustic-bko into WORK/repo (password WORK/pw, made here), as one
#     snapshot: one guest as / (--as-path /), several under their mount
#     points.  WORK/repo.json: the snapshot's files, directories and bytes,
#     and the repository's size and its index's.  A guest whose disks need
#     a key or more than one image is refused.
# restore WORK TOOL   restores WORK/repo's latest snapshot with TOOL
#     (rustic-bko or restic-bko, from ~/backotter-work/bko-bin/linux) into
#     TARGET (default WORK/target, emptied first), as root, in a scope
#     restmem-*.scope with MemorySwapMax=0 (the host's swap is a disk, which
#     the rescue system hasn't got), and with --cap MIB MemoryMax too.
#     rustic-bko gets load's argv (an empty profile, --no-progress, restore
#     --numeric-id --target-metadata, the /.bko-holt globs) and
#     RUSTIC_STRICT_EXIT; restic-bko the nearest it takes (restore latest
#     --target T --target-metadata --exclude /.bko-holt), since its restore
#     has no rustic-style argv (see the design doc).  Each tool's cache goes
#     to WORK/cache-TOOL, as it would go to the live system's RAM overlay;
#     its size is recorded.  --leave-out DIR (a path in the snapshot)
#     leaves what is under DIR out, as load leaves out the contents of
#     btrfs snapshots it restores after the main restore (snapper's
#     /.snapshots/*/snapshot, --btrfs-snapshots shared): rustic-bko's
#     --glob '!DIR/**', restic-bko's --exclude 'DIR/*'.  --zram-probe
#     also estimates how well zram would compress the archiver's anonymous
#     memory at its largest (sampler.py; it pauses the sampling while it
#     reads, so take the other figures from a run without it).  It records: memory.peak (anon, page cache and
#     tmpfs written by the scope together), the largest anon, file and
#     shmem of memory.stat sampled every 0.2 s, the archiver's peak RSS
#     (GNU time's maximum resident set size), memory.events' oom_kill, the
#     exit status and the wall time; one line to WORK/results.tsv and to
#     the record directory's results.tsv (RESTMEM_RECORDS, default
#     ~/backotter-work/restmem/<WORK's name>), with the run's logs beside it.
#     A target in the RAM disk is tmpfs: what the restore writes there is
#     shmem charged to the scope, so memory.peak means little there (anon
#     and RSS are unaffected); --cap needs a target on a disk (--target
#     under /bkoscratch, in a --reserve-ssd), whose page cache the kernel
#     can write back and drop, as a rescue system's target disk's.
# bisect WORK TOOL LOW HIGH  the smallest --cap (MiB, to --step, default
#     32) under which the restore still ends with exit 0 and no OOM kill,
#     between LOW (expected to fail) and HIGH (expected to pass), each try
#     into a fresh target --target-base (default /bkoscratch/restmem/
#     <WORK's name>-target, on the SSD: hold a --reserve-ssd for it).  Every try is a results line (label bisect).
# WORK/stop, while there, makes restore and bisect exit 75 doing nothing,
#     so that a chain of them queued in one reservation stops.
# fetch WORK URL REST_PW REPO_PW GIB  a real machine's repository instead
#     of repo's: a BackShot1 run's on its REST server (URL rest:http://USER@
#     HOST:PORT/PATH, testvm/realworld/backshot1/README.md, "Network
#     repository"), read only (rest-mirror.py: GETs alone, never a lock), into
#     WORK/disk/repo, WORK/repo a link to it.  WORK/disk is a GIB GiB sparse
#     ext4 file system (WORK/disk.img, label BKOREPO) mounted from a loop
#     device, so that inimage.sh can give the same bytes to the rescue image
#     as a disk.  REPO_PW is copied to WORK/pw and WORK/disk/pw (0600); the
#     REST password is read by rest-mirror.py alone.  WORK/repo.json as
#     repo's, its files, dirs and bytes from the latest snapshot's summary
#     (a merged snapshot without one: rustic-bko ls's count, and no bytes),
#     and snapshot_path: --path P, else the snapshot's first path, which
#     restore and bisect restore (latest:P), as bko-holt load's --snapshot
#     latest:P does.
# clean WORK          deletes WORK's bulk (repo, targets, caches, mounts
#     left over), keeping results.tsv and repo.json in the record directory.
#
# RESTMEM_BIN (default ~/backotter-work/bko-bin/linux), RESTMEM_TESTVM
# (default ~/backotter-work/testvm) and RESTMEM_VMS (default
# ~/backotter-work/vms) move the inputs.

set -euo pipefail
HERE=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
LC_ALL=C
export LC_ALL

BIN=${RESTMEM_BIN:-$HOME/backotter-work/bko-bin/linux}
TESTVM=${RESTMEM_TESTVM:-$HOME/backotter-work/testvm}
VMS=${RESTMEM_VMS:-$HOME/backotter-work/vms}

die() { echo "restmem: $*" >&2; exit 2; }
say() { echo "restmem: $*" >&2; }

# WORK must be a directory of ours under the RAM disk's or the SSD's
# restmem/, never anything else (clean deletes it).
check_work() {
    case $1 in
        /mnt/bko-ram/restmem/?* | /bkoscratch/restmem/?*) ;;
        *) die "WORK must be under /mnt/bko-ram/restmem/ or /bkoscratch/restmem/: $1" ;;
    esac
    [[ $1 != *..* ]] || die "WORK has ..: $1"
}

# The snapshot restore and bisect restore: latest, or latest:P where
# WORK/repo.json has a snapshot_path P (fetch's).
snap_of() {
    python3 -I -c 'import json, sys
p = json.load(open(sys.argv[1])).get("snapshot_path")
print("latest:" + p if p else "latest")' "$1/repo.json"
}

# wipe_target DIR: delete a restore's target.  A restored tree keeps the
# source's file flags (restore fidelity), and ostree's deployment roots are
# immutable (chattr +i): rm can't remove them or what they hold until the
# flag is off, so it is cleared on every directory first.
wipe_target() {
    [[ -e $1 ]] || return 0
    sudo find "$1" -xdev -type d -exec chattr -f -i -a {} + 2>/dev/null || true
    sudo rm -rf --one-file-system "$1"
}

records_of() { printf '%s\n' "${RESTMEM_RECORDS:-$HOME/backotter-work/restmem/$(basename "$1")}"; }

# WORK/stop: restore and bisect do nothing and exit 75, so a chain of them
# queued in one reservation ends there (touch it while the chain runs).
stopped() { if [[ -e $1/stop ]]; then say "$1/stop is there: nothing done"; exit 75; fi; }

prepare_work() {
    local w=$1
    sudo mkdir -p "$w"
    sudo chown "$(id -u):$(id -g)" "$w"
    chmod 755 "$w"
    if [[ ! -s $w/pw ]]; then
        (umask 077; head -c 24 /dev/urandom | base64 >"$w/pw")
    fi
    : >"$w/empty.toml"
    local rec
    rec=$(records_of "$w")
    mkdir -p "$rec"
}

cmd_repo() {
    local w=$1; shift
    (($# >= 1)) || die "repo WORK GUEST..."
    check_work "$w"
    prepare_work "$w"
    [[ ! -e $w/repo ]] || die "$w/repo is there already"
    local g img mps=() mounted=()
    # shellcheck disable=SC2317  # run by the trap
    unmount_all() {
        local m
        for m in "${mounted[@]}"; do sudo "$TESTVM/vm-umount" "$m" >&2 || say "vm-umount $m failed: see to it by hand"; done
        mounted=()
    }
    trap unmount_all EXIT
    for g in "$@"; do
        img=$VMS/$g/$g.qcow2
        [[ -f $img ]] || die "no image $img"
        local mp=$w/mnt/$g
        mkdir -p "$mp"
        say "mounting $g read-only at $mp"
        sudo "$TESTVM/vm-mount" --ro "$img" "$mp" >&2
        mounted+=("$mp")
        mps+=("$mp")
    done
    local r=("$BIN/rustic-bko" -P "$w/empty.toml" --repository "$w/repo" --password-file "$w/pw" --no-progress --no-cache)
    sudo "${r[@]}" init >&2
    local as=()
    (($# == 1)) && as=(--as-path /)
    say "backing up ${mps[*]}"
    local t0 t1
    t0=$(date +%s)
    sudo "${r[@]}" backup --no-scan "${as[@]}" "${mps[@]}" >"$w/backup.log" 2>&1 || { tail -20 "$w/backup.log" >&2; die "backup failed"; }
    t1=$(date +%s)
    unmount_all
    trap - EXIT
    sudo "${r[@]}" snapshots --json >"$w/snapshots.json"
    local repo_b index_b packs
    repo_b=$(sudo du -sb "$w/repo" | cut -f1)
    index_b=$(sudo du -sb "$w/repo/index" | cut -f1)
    packs=$(sudo find "$w/repo/data" -type f | wc -l)
    python3 -I - "$w/snapshots.json" "$repo_b" "$index_b" "$packs" "$((t1 - t0))" "$*" >"$w/repo.json" <<'PY'
import json, sys
snaps = json.load(open(sys.argv[1]))
# rustic's --json: [[group, [snapshot...]], ...] or a flat list
flat = []
def walk(x):
    if isinstance(x, dict) and "summary" in x:
        flat.append(x)
    elif isinstance(x, (list, tuple)):
        for y in x:
            walk(y)
    elif isinstance(x, dict):
        for y in x.values():
            walk(y)
walk(snaps)
s = flat[-1]["summary"]
print(json.dumps({
    "guests": sys.argv[6].split(),
    "files": s.get("total_files_processed"),
    "dirs": s.get("total_dirs_processed"),
    "bytes": s.get("total_bytes_processed"),
    "repo_bytes": int(sys.argv[2]),
    "index_bytes": int(sys.argv[3]),
    "packs": int(sys.argv[4]),
    "backup_s": int(sys.argv[5]),
}, indent=1))
PY
    cp "$w/repo.json" "$(records_of "$w")/repo.json"
    cat "$w/repo.json"
}

# run_restore WORK TOOL CAP TARGET DRY LABEL: one measured restore; its
# results line on standard output; exit status the archiver's.
run_restore() {
    local w=$1 tool=$2 cap=$3 target=$4 dry=$5 label=$6 probe=$7
    shift 7
    local excl=("$@")
    local rec out stamp
    rec=$(records_of "$w")
    stamp=$(date -u +%Y%m%dT%H%M%SZ)
    out=$rec/$stamp-$tool${cap:+-cap$cap}${dry:+-dry}
    mkdir -p "$out"
    case $target in /mnt/bko-ram/restmem/?* | /bkoscratch/restmem/?*) ;; *) die "the target must be under a restmem/ directory: $target" ;; esac
    wipe_target "$target"
    sudo mkdir -p "$target"
    local cache=$w/cache-$tool
    sudo rm -rf --one-file-system "$cache"
    local argv=() envs=()
    case $tool in
        rustic-bko)
            argv=("$BIN/rustic-bko" -P "$w/empty.toml" --repository "$w/repo" --password-file "$w/pw" --no-progress
                restore --numeric-id --target-metadata --glob '!/.bko-holt/**' --glob '!/.bko-holt')
            for g in "${excl[@]}"; do argv+=(--glob "!$g/**"); done
            [[ -z $dry ]] || argv+=(--dry-run)
            argv+=("$(snap_of "$w")" "$target")
            envs=(RUSTIC_STRICT_EXIT=true RUSTIC_CACHE_DIR="$cache")
            ;;
        restic-bko)
            argv=("$BIN/restic-bko" --repo "$w/repo" --password-file "$w/pw" --quiet
                restore "$(snap_of "$w")" --target "$target" --target-metadata --exclude /.bko-holt)
            for g in "${excl[@]}"; do argv+=(--exclude "$g/*"); done
            [[ -z $dry ]] || argv+=(--dry-run)
            envs=(RESTIC_CACHE_DIR="$cache")
            ;;
        *) die "TOOL is rustic-bko or restic-bko" ;;
    esac
    local g unit=restmem-$$-$RANDOM
    # OOMPolicy=continue: an OOM kill leaves the wrapper alive to record it
    # (systemd's default stops the whole scope).
    local props=(-p MemoryAccounting=yes -p MemorySwapMax=0 -p OOMPolicy=continue)
    [[ -z $cap ]] || props+=(-p "MemoryMax=${cap}M")
    # The sampler runs as root: --zram-probe reads the archiver's memory.
    sudo python3 -I "$HERE/sampler.py" "/sys/fs/cgroup/system.slice/$unit.scope" ${probe:+--zram-probe} >"$out/samples.json" &
    local sampler=$!
    say "$label: $tool${cap:+ capped at $cap MiB}${dry:+ (dry run)} into $target"
    local rc=0
    # The wrapper stays in the scope after the archiver ends, so the scope's
    # own memory.peak and memory.events are read before it goes.
    # shellcheck disable=SC2016  # the wrapper's own variables
    sudo systemd-run --scope --quiet --unit="$unit" "${props[@]}" -- \
        sh -c 'out=$1; shift; cg=/sys/fs/cgroup$(sed -n "s/^0:://p" /proc/self/cgroup)
               /usr/bin/time -v -o "$out/time.txt" "$@" >"$out/tool.log" 2>&1; rc=$?
               cat "$cg/memory.peak" >"$out/memory.peak"; cat "$cg/memory.events" >"$out/memory.events"
               cat "$cg/memory.stat" >"$out/memory.stat.end"; echo "$rc" >"$out/rc"; exit "$rc"' \
        sh "$out" env "${envs[@]}" "${argv[@]}" || rc=$?
    wait "$sampler" || true
    local cache_b=0
    [[ ! -d $cache ]] || cache_b=$(sudo du -sb "$cache" | cut -f1)
    local restored_b=0
    [[ -n $dry ]] || restored_b=$(sudo du -sb "$target" 2>/dev/null | cut -f1 || echo 0)
    sudo chown -R "$(id -u):$(id -g)" "$out"
    python3 -I - "$out" "$w/repo.json" "$tool" "${cap:-}" "${dry:+dry}" "$label" "$rc" "$cache_b" "$restored_b" "$(hostname -s)" <<'PY' | tee -a "$w/results.tsv" "$(records_of "$w")/results.tsv"
import json, os, re, sys
out, repo_json, tool, cap, dry, label, rc, cache_b, restored_b, host = sys.argv[1:11]
repo = json.load(open(repo_json))
t = open(os.path.join(out, "time.txt")).read() if os.path.exists(os.path.join(out, "time.txt")) else ""
def tv(key):
    m = re.search(re.escape(key) + r":\s*(\S+)", t)
    return m.group(1) if m else ""
wall = tv("Elapsed (wall clock) time (h:mm:ss or m:ss)")
secs = 0.0
if wall:
    for part in wall.split(":"):
        secs = secs * 60 + float(part)
rss_kib = int(tv("Maximum resident set size (kbytes)") or 0)
def rd(name):
    p = os.path.join(out, name)
    return open(p).read() if os.path.exists(p) else ""
peak = int(rd("memory.peak").strip() or 0)
ev = dict(l.split() for l in rd("memory.events").splitlines() if l.strip())
smp = json.loads(rd("samples.json") or "{}")
MiB = 1 << 20
cols = [
    host, os.path.basename(out), tool, label, cap or "-", dry or "real",
    "+".join(repo.get("guests", [])), repo.get("files"), repo.get("dirs"),
    round((repo.get("bytes") or 0) / MiB), round(repo["repo_bytes"] / MiB), round(repo["index_bytes"] / MiB),
    rc, ev.get("oom_kill", "0"), round(secs, 1),
    round(rss_kib / 1024), round(peak / MiB),
    round(smp.get("anon", 0) / MiB), round(smp.get("file", 0) / MiB), round(smp.get("shmem", 0) / MiB),
    round(int(cache_b) / MiB), round(int(restored_b) / MiB),
    (smp.get("zram") or {}).get("ratio") or "-",
]
print("\t".join(str(c) for c in cols))
PY
    return "$rc"
}

HEADER=$'host\trun\ttool\tlabel\tcap_mib\tmode\tguests\tfiles\tdirs\tsnap_mib\trepo_mib\tindex_mib\trc\toom_kill\twall_s\tmaxrss_mib\tpeak_mib\tanon_max_mib\tfile_max_mib\tshmem_max_mib\tcache_mib\trestored_mib\tzram_ratio'

ensure_header() {
    local f
    mkdir -p "$(records_of "$1")"
    for f in "$1/results.tsv" "$(records_of "$1")/results.tsv"; do
        [[ -s $f ]] || printf '%s\n' "$HEADER" >"$f"
    done
}

cmd_restore() {
    local w=$1 tool=$2; shift 2
    local cap='' target='' dry='' label=restore excl=() probe=''
    while (($#)); do
        case $1 in
            --zram-probe) probe=1; shift ;;
            --cap) cap=$2; shift 2 ;;
            --leave-out) excl+=("$2"); shift 2 ;;
            --target) target=$2; shift 2 ;;
            --dry-run) dry=1; shift ;;
            --label) label=$2; shift 2 ;;
            *) die "restore: unknown $1" ;;
        esac
    done
    check_work "$w"
    stopped "$w"
    [[ -f $w/repo.json ]] || die "no $w/repo.json: run repo first"
    [[ -z $cap || $cap =~ ^[0-9]+$ ]] || die "--cap is MiB"
    target=${target:-$w/target}
    if [[ -n $cap && $target == /mnt/bko-ram/* && -z $dry ]]; then
        die "--cap with a target in the RAM disk measures the RAM disk too (tmpfs is charged to the scope): give --target under /bkoscratch/restmem/"
    fi
    ensure_header "$w"
    local rc=0
    run_restore "$w" "$tool" "$cap" "$target" "$dry" "$label" "$probe" "${excl[@]}" || rc=$?
    wipe_target "$target"
    return "$rc"
}

cmd_bisect() {
    local w=$1 tool=$2 lo=$3 hi=$4; shift 4
    local base step=32 excl=()
    base="/bkoscratch/restmem/$(basename "$w")-target"
    while (($#)); do
        case $1 in
            --target-base) base=$2; shift 2 ;;
            --leave-out) excl+=("$2"); shift 2 ;;
            --step) step=$2; shift 2 ;;
            *) die "bisect: unknown $1" ;;
        esac
    done
    check_work "$w"
    stopped "$w"
    ensure_header "$w"
    local mid rc ok
    while ((hi - lo > step)); do
        mid=$(((lo + hi) / 2))
        rc=0
        run_restore "$w" "$tool" "$mid" "$base" "" bisect "" "${excl[@]}" >/dev/null || rc=$?
        ok=$(tail -1 "$w/results.tsv" | awk -F'\t' '{print ($13 == 0 && $14 == 0) ? "pass" : "fail"}')
        say "cap $mid MiB: $ok (exit $rc)"
        if [[ $ok == pass ]]; then hi=$mid; else lo=$mid; fi
    done
    wipe_target "$base"
    say "$tool: smallest passing cap found: $hi MiB (largest failing $lo MiB)"
    printf '%s\t%s\t%s\n' "$tool" "$hi" "$lo" | tee -a "$(records_of "$w")/bisect.tsv"
}

cmd_fetch() {
    local w=$1 url=$2 restpw=$3 repopw=$4 gib=$5; shift 5
    local path=''
    while (($#)); do
        case $1 in
            --path) path=$2; shift 2 ;;
            *) die "fetch: unknown $1" ;;
        esac
    done
    check_work "$w"
    [[ $gib =~ ^[0-9]+$ ]] || die "fetch: GIB is a whole number"
    [[ -r $restpw && -r $repopw ]] || die "fetch: no $restpw or $repopw"
    [[ ! -e $w/repo && ! -e $w/disk.img ]] || die "$w/repo or $w/disk.img is there already"
    prepare_work "$w"
    rm -f "$w/empty.toml"; : >"$w/empty.toml"
    (umask 077; cp "$repopw" "$w/pw")
    truncate -s "${gib}G" "$w/disk.img"
    sudo mkfs.ext4 -q -L BKOREPO -m 0 "$w/disk.img"
    mkdir -p "$w/disk"
    sudo mount -o loop "$w/disk.img" "$w/disk"
    sudo chown "$(id -u):$(id -g)" "$w/disk"
    (umask 077; cp "$repopw" "$w/disk/pw")
    say "copying $url (read only) into $w/disk/repo"
    local t0 t1
    t0=$(date +%s)
    python3 -I "$HERE/rest-mirror.py" "$url" "$restpw" "$w/disk/repo" >"$w/fetch.json"
    t1=$(date +%s)
    ln -sfn disk/repo "$w/repo"
    local r=("$BIN/rustic-bko" -P "$w/empty.toml" --repository "$w/repo" --password-file "$w/pw" --no-progress --no-cache)
    "${r[@]}" snapshots --json >"$w/snapshots.json"
    local repo_b index_b packs
    repo_b=$(du -sbL "$w/repo" | cut -f1)
    index_b=$(du -sb "$w/disk/repo/index" | cut -f1)
    packs=$(find "$w/disk/repo/data" -type f | wc -l)
    python3 -I - "$w/snapshots.json" "$repo_b" "$index_b" "$packs" "$((t1 - t0))" "$url" "$path" >"$w/repo.json.new" <<'PY'
import json, sys
snaps = json.load(open(sys.argv[1]))
flat = []
def walk(x):
    if isinstance(x, dict) and "paths" in x and "tree" in x:
        flat.append(x)
    elif isinstance(x, (list, tuple)):
        for y in x:
            walk(y)
    elif isinstance(x, dict):
        for y in x.values():
            walk(y)
walk(snaps)
flat.sort(key=lambda s: s.get("time", ""))
s = flat[-1]
summ = s.get("summary") or {}
path = sys.argv[7] or (s.get("paths") or [None])[0]
print(json.dumps({
    "guests": [sys.argv[6].rstrip("/").rsplit("/", 1)[-1]],
    "url": sys.argv[6],
    "snapshot": s.get("id"),
    "snapshot_paths": s.get("paths"),
    "snapshot_path": path,
    "files": summ.get("total_files_processed"),
    "dirs": summ.get("total_dirs_processed"),
    "bytes": summ.get("total_bytes_processed"),
    "repo_bytes": int(sys.argv[2]),
    "index_bytes": int(sys.argv[3]),
    "packs": int(sys.argv[4]),
    "fetch_s": int(sys.argv[5]),
}, indent=1))
PY
    mv "$w/repo.json.new" "$w/repo.json"
    if [[ $(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["files"])' "$w/repo.json") == None ]]; then
        # A merged snapshot has no summary: count what ls lists (files and dirs).
        say "no summary in the snapshot: counting its entries with ls"
        local counts
        counts=$("${r[@]}" ls --long "$(snap_of "$w")" | awk '$1 ~ /^d/ {d++; next} {f++; b += $4} END {print f + 0, d + 0, b + 0}')
        python3 -I - "$w/repo.json" $counts <<'PY'
import json, sys
p = sys.argv[1]
j = json.load(open(p))
j["files"], j["dirs"], j["bytes"] = (int(x) for x in sys.argv[2:5])
j["counted_by"] = "ls --long"
open(p, "w").write(json.dumps(j, indent=1) + "\n")
PY
    fi
    cp "$w/repo.json" "$(records_of "$w")/repo.json"
    cat "$w/repo.json"
}

cmd_clean() {
    local w=$1
    check_work "$w"
    [[ -d $w ]] || return 0
    local m
    for m in "$w"/disk "$w"/mnt/*; do
        [[ -d $m ]] || continue
        if [[ $m == "$w/disk" ]]; then
            if mountpoint -q "$m"; then sudo umount "$m" || die "umount $m failed: nothing deleted"; fi
            continue
        fi
        if mountpoint -q "$m"; then sudo "$TESTVM/vm-umount" "$m" >&2 || die "vm-umount $m failed: nothing deleted"; fi
    done
    if findmnt -rno TARGET | grep -q "^$w/"; then die "something is still mounted under $w: nothing deleted"; fi
    wipe_target "$w"
    say "deleted $w (records in $(records_of "$w"))"
}

(($# >= 2)) || die "usage: restmem.sh {repo|fetch|restore|bisect|clean} WORK ..."
sub=$1; shift
case $sub in
    repo) cmd_repo "$@" ;;
    fetch) (($# >= 5)) || die "fetch WORK URL REST_PW_FILE REPO_PW_FILE DISK_GIB [--path P]"; cmd_fetch "$@" ;;
    restore) (($# >= 2)) || die "restore WORK TOOL ..."; cmd_restore "$@" ;;
    bisect) (($# >= 4)) || die "bisect WORK TOOL LOW HIGH"; cmd_bisect "$@" ;;
    clean) cmd_clean "$@" ;;
    *) die "unknown $sub" ;;
esac
