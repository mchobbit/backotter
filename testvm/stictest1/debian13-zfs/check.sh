#!/usr/bin/env bash
# SticTest1: the targeted metadata test of debian13-zfs (Debian 13.7, glibc
# 2.41, OpenZFS 2.3.9, nsswitch "files"; root rpool/ROOT/debian and datasets
# for /home, /root, /srv, /usr/local, /var/{cache,log,mail,spool} with
# acltype=posix xattr=on (directory xattrs, not sa) dnodesize=auto lz4
# relatime, no encryption; /boot ext4; AppArmor, no SELinux; Cinqcent only).
# Based on ubuntu24's check.  Never a whole-disk run.
#   INVENTORY=1: also run inv.sh (each mount's fs and features) in the same
#   boot, into logs/TIME/inventory.txt; INVENTORY=only: the inventory alone.
#
# Usage: check.sh BIN_DIR PORT PREFIX [NEED_FILTER]
#   BIN_DIR  holds restic-bko and rustic-bko for Linux (roundN/bin/linux)
#   PORT     the throwaway guest's SSH port; PREFIX names scratch and datasets
#   NEED_FILTER  a regex: print only the needs it matches
# In a throwaway overlay of ~/backotter-work/vms/debian13-zfs (vm-run --snapshot,
# its overlay in /mnt/bko-ram/PREFIX), taken through guest-slot.sh and
# cmp-run.sh --reserve 5.5 5 (13 5 until 2026-12-22, when the overlay grew to
# about 12 GiB; with the 128 MiB big-random below its peak, the wear log's
# rdpeak, was 4.16 GiB on Chopin that day; on a host whose RAM disk can't hold
# it, --reserve-ssd 5.5 5 and the overlay in /bkoscratch/PREFIX: scratch.sh):
#   0. attr and acl from apt if missing (the image has neither);
#   1. fs_roundtrip.py zfs-ds (datasets in the guest's own root pool, xattr=sa), zfs
#      (pools on files) and ext4 (the guest's /boot type): torture.sh's tree
#      (xattrs, ACLs, inode flags, project IDs, DOS flags, sparse files,
#      devices, FIFOs, the socket, owners with no name, odd names...) in all
#      four directions, a restore over a changed copy, node identity; judged
#      by verdict.py judge fsrt;
#   2. real.sh, on a dataset with the guest's own xattr=on: the guest's own
#      examples (ping, given cap_net_raw where Debian ships it without; the
#      journal dir's setgid and ACLs; the random seed's user.* xattr; a file
#      with holes; set-id programs passwd, chage, crontab, su, mount), owners
#      with no name under the
#      guest's own NSS, ancestors of the backed-up path, immutable and
#      append-only files restored over, all four directions, node identity;
#   3. nonroot-inner.sh on a ZFS dataset (xattr=on): restores as uid 4321.
# Prints "PASS need: detail", "FAIL need: detail" or "LIMIT need: reason",
# writes results.json and logs in ~/backotter-work/stictest1/debian13-zfs/logs/,
# exit 0 if nothing FAILs.
set -uo pipefail
[[ $# -ge 3 ]] || { sed -n '2,36p' "$0" >&2; exit 2; }
BIN=$(cd "$1" && pwd) PORT=$2 PREFIX=$3 FILTER=${4:-}
WORK=$HOME/backotter-work GUEST=debian13-zfs
SELF=$(readlink -f "$0")
HERE=$(dirname "$SELF") STC_LOGS=${STC_LOGS:-$WORK/stictest1/$GUEST/logs}
[[ -x $BIN/restic-bko && -x $BIN/rustic-bko ]] || { echo "no restic-bko/rustic-bko in $BIN" >&2; exit 2; }

[[ $PREFIX =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { echo "check.sh: PREFIX must be a plain name" >&2; exit 2; }
if [[ -z ${CHECK_RESERVED:-} ]]; then
    . ${BKO_TESTVM:-$WORK/testvm}/compare/guest-slot.sh
    . "$HERE/../scratch.sh"   # RAM first, the SSD for overflow (img-speed F9)
    slot_take 3 "$(slot_range_here)"
    stic_scratch 5.5 5
    CHECK_RESERVED=1 STIC_SCRATCH=$STIC_SCRATCH HOT_C=90 $WORK/cmp-run.sh "${STIC_RES[@]}" "$SELF" "$BIN" "$PORT" "$PREFIX" "$FILTER"
    rc=$?
    slot_give
    exit $rc
fi

RAM=${STIC_SCRATCH:-/mnt/bko-ram}/$PREFIX/$GUEST   # the RAM disk, or the SSD (scratch.sh)
LOGS=$STC_LOGS/$(date +%Y%m%d-%H%M%S)
mkdir -p "$RAM" "$LOGS"
: >"$LOGS/verdicts.txt"
. ${BKO_TESTVM:-$WORK/testvm}/vm-lib.sh
cleanup() { vm_halt; rm -rf "$RAM"; rmdir "${STIC_SCRATCH:-/mnt/bko-ram}/$PREFIX" 2>/dev/null; }
trap cleanup EXIT
v() {  # VERDICT NEED DETAIL
    echo "$1 $2: $3" >>"$LOGS/verdicts.txt"
}
START=$SECONDS
export TMPDIR=$RAM
vm_boot $GUEST "$PORT" "$LOGS/vm" --snapshot --memory 4096 || { echo "FAIL boot: throwaway $GUEST did not boot"; exit 1; }
unset TMPDIR
C=/root/bko/testvm/compare
vm_ssh "mkdir -p $C /root/bko/bin" || exit 1
for f in fs_roundtrip.py compare.py fsmeta.py torture.sh rt-common.sh nonroot-inner.sh; do vm_put ${BKO_TESTVM:-$WORK/testvm}/compare/$f $C/$f || exit 1; done
vm_put "$HERE/real.sh" $C/real.sh || exit 1
if [[ -n ${INVENTORY:-} ]]; then
    vm_put "$HERE/inv.sh" /root/bko/inv.sh && T=900 vm_ssh "sh /root/bko/inv.sh" >"$LOGS/inventory.txt" 2>&1
    if [[ $INVENTORY == only ]]; then echo "inventory: $LOGS/inventory.txt"; exit 0; fi
fi
vm_put "$BIN/restic-bko" /root/bko/bin/restic-bko && vm_put "$BIN/rustic-bko" /root/bko/bin/rustic-bko || exit 1
RB=/root/bko/bin/restic-bko UB=/root/bko/bin/rustic-bko
# attr and acl are installed here when the image lacks them.  From the image's
# own apt lists first, and only if that fails after an apt-get update: the
# update fetches all of trixie's lists, which on a slow line can take longer
# than this step's old 300 s (ubuntu24 5ee69f0, ubuntu26-zfs in SweepTest2
# t2s-20261119T0726-e436).  apt's daily timers fire at a random moment in the
# first hour after a boot (their stamps are the image's): stopped for this
# boot, so that no unattended-upgrade holds dpkg's lock or upgrades the guest
# under the test; DPkg::Lock::Timeout waits out one under way.
T=1200 vm_sh 'uname -r; ldd --version | head -1; grep -E "^(passwd|group)" /etc/nsswitch.conf; zfs version | head -1; zfs get -H -o name,property,value utf8only,normalization,casesensitivity,xattr,acltype,dnodesize rpool | tr "\t" " "
  /root/bko/bin/restic-bko version | head -1; /root/bko/bin/rustic-bko --version
  systemctl stop apt-daily.timer apt-daily-upgrade.timer apt-daily.service apt-daily-upgrade.service >/dev/null 2>&1
  if ! command -v setfattr >/dev/null || ! command -v setfacl >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
    i="apt-get install -y -q -o DPkg::Lock::Timeout=600 attr acl"
    { $i || { echo "apt-get update, then again:"; apt-get update -q && $i; }; } >/root/bko/apt.log 2>&1 || echo "could not install attr acl"
  fi; tail -n 25 /root/bko/apt.log 2>/dev/null; for c in setfattr setfacl getcap; do command -v $c; done' >"$LOGS/guest.txt" 2>&1
[[ $? == 124 ]] && echo "the guest's setup above didn't end in 1200 s: stopped" >>"$LOGS/guest.txt"
grep -q "/setfacl$" "$LOGS/guest.txt" || v FAIL harness "no setfacl in the guest (see guest.txt)"

# 1. fs_roundtrip.py
# Each file system's run is stopped by a timeout in the guest, not by
# vm_ssh's, which only cuts the ssh: fs_roundtrip.py's SIGTERM handler then
# destroys its pools and datasets.  Its work directory (four repositories)
# goes whether it finished or not, and whatever a killed run left (pools,
# datasets, loop images) is cleared, so that the next file system's run
# neither shares the guest with it nor misses rpool's room; rpool's use
# after each is logged (as ubuntu26-zfs's, OG4).  900 s: debian13-zfs on a
# loaded Chopin (t2s-20261208T0552-6a22, 3.17 GiB swapped out in 10 min)
# took 332 s for zfs-ds and ran zfs past the old 420 s (passes take
# 250-280 s); zfs went on in the guest and ext4, run beside it, timed out too.
# torture.sh's big-random is 128 MiB here, not 1 GiB (TORTURE_BIG_MB, default
# 128 since 2026-12-22, the user's choice): fs_roundtrip.py stores it about
# seven times in the guest (source, restic's and rustic's repositories, a
# repository copy, the restores), and that filled the overlay.  Measured on
# ubuntu24 (2026-12-22, Chopin): the RAM disk's peak (rdpeak) went from 10.40
# to 4.62 GiB, all 49 checks still PASS.
for fs in zfs-ds zfs ext4; do
    s=$SECONDS
    T=1000 vm_ssh "cd /root/bko && TORTURE_BIG_MB=${TORTURE_BIG_MB:-128} BKO_FSRT_PREFIX=$PREFIX RESTIC_BKO=$RB RUSTIC_BKO=$UB timeout -k 60 900 python3 -I $C/fs_roundtrip.py $fs" >"$LOGS/fsrt-$fs.log" 2>&1
    rc=$?
    rm -rf "${LOGS:?}/fsrt-$fs" && mkdir -p "$LOGS/fsrt-$fs"
    T=300 vm_ssh "d=/root/bko/fs-roundtrip/$PREFIX/$fs; [ -d \$d ] || exit 0; (cd \$d && tar -cf - --exclude=./restic-bko --exclude=./rustic-bko --exclude=./restic-to-rustic --exclude=./rustic-to-restic --exclude=./identity .); rm -rf \$d" |
        tar -C "$LOGS/fsrt-$fs" -xf - 2>/dev/null
    T=300 vm_sh "P=\$(zfs list -H -o name / | cut -d/ -f1)
      for n in src dst; do
        zpool list -H $PREFIX-$fs-\$n >/dev/null 2>&1 && echo \"left: pool $PREFIX-$fs-\$n\" && zpool destroy -f $PREFIX-$fs-\$n
        zfs list -H \$P/$PREFIX-$fs-\$n >/dev/null 2>&1 && echo \"left: dataset \$P/$PREFIX-$fs-\$n\" && zfs destroy -r -f \$P/$PREFIX-$fs-\$n
        mountpoint -q /mnt/$PREFIX/$fs/\$n && echo \"left: mount /mnt/$PREFIX/$fs/\$n\" && umount /mnt/$PREFIX/$fs/\$n
        [ -e /var/tmp/$PREFIX-$fs-\$n.img ] && echo \"left: /var/tmp/$PREFIX-$fs-\$n.img\" && rm -f /var/tmp/$PREFIX-$fs-\$n.img
      done
      echo \"\$P after fsrt $fs: \$(zfs list -H -p -o used,avail \$P | awk '{printf \"used %.1f GiB, avail %.1f GiB\", \$1/2^30, \$2/2^30}')\"" >>"$LOGS/fsrt-$fs.log" 2>&1
    python3 ${BKO_TESTVM:-$WORK/testvm}/compare/verdict.py judge fsrt "$LOGS/fsrt-$fs.log" --results "$LOGS/fsrt-$fs" --platform linux \
        --step $GUEST --target "$fs" --rc $rc --wall $((SECONDS - s)) >"$LOGS/fsrt-$fs.rows" 2>&1
    python3 - "$LOGS/fsrt-$fs.rows" "$fs" >>"$LOGS/verdicts.txt" <<'EOF'
import json, sys
rows, fs = [], sys.argv[2]
for l in open(sys.argv[1]):
    try: rows.append(json.loads(l))
    except ValueError: pass
if not rows: print(f"FAIL fs_roundtrip {fs}: no verdict rows"); sys.exit()
for r in rows:
    d = r.get("direction") or "shared"
    c = "; ".join(r.get("checks") or [])[:600] or "all checks"
    print(f"{'PASS' if r['verdict'] == 'PASS' else 'FAIL'} fs_roundtrip {fs} {d}: {c}")
EOF
done

# 2. the guest's own examples
T=600 vm_ssh "bash $C/real.sh $PREFIX $RB $UB /root/bko/real" >"$LOGS/real.log" 2>&1
mkdir -p "$LOGS/real"
T=120 vm_ssh "cd /root/bko/real && tar -cf - . && rm -rf /root/bko/real" | tar -C "$LOGS/real" -xf - 2>/dev/null
python3 - "$LOGS/real.log" "$LOGS/real" >>"$LOGS/verdicts.txt" <<'EOF'
import json, sys, re, os
res = {}
for l in open(sys.argv[1], errors="replace"):
    if l.startswith("NEED-RESULT "):
        p = l.split(None, 2); res.setdefault(p[1], []).append(p[2].strip() if len(p) > 2 else "")
d = sys.argv[2]
def diffpaths(name):
    try: j = json.load(open(os.path.join(d, name)))
    except Exception: return None
    df = {k: [e for e in v.get("examples", []) if not (k == "missing" and e.endswith("/sock"))] for k, v in (j.get("differences") or {}).items()}
    # S1 (BACKOTTER.md): reading a symlink moves its atime; fsmeta reads restored trees
    df.pop("atime (symlinks)", None)
    return json.dumps({k: v for k, v in df.items() if v})
def txt(name):
    try: return open(os.path.join(d, name), errors="replace").read().strip().replace("\n", " | ")[:500]
    except OSError: return "(none)"
def first(k): return (res.get(k) or ["(missing)"])[0]
dirs = ["restic-restic", "rustic-rustic", "restic-rustic", "rustic-restic"]
needs = {  # need: paths under the fixture whose differences fail it
 "xattrs user/trusted/security, order": ["xattrs", "random-seed", "journal"],
 "security.capability (ping)": ["/ping"],
 "POSIX ACLs access+default (journal, acl, dacl)": ["journal", "/acl", "dacl"],
 "inode flags (immutable, append, nodump, noatime) and project IDs on ZFS": ["immutable", "append", "nodump", "noatime", "proj"],
 "ownership incl. uids/gids with no name": ["nouid", "nogid", "noboth", "nodir", "tester", "/link"],
 "set-id and sticky modes": ["passwd", "chage", "crontab", "/su", "/mount", "sticky", "sgid"],
 "hard links": ["nouid.hl"],
 "sparse files (made, and a guest file with holes)": ["sparse", "holey-"],
 "device nodes (incl. rdev 0) and FIFOs": ["null", "rdev0", "blk", "fifo"],
 "symlinks with their own times and owner": ["/link"],
 "non-UTF-8 names, empty and deep dirs": ["bad-", "empty", "deep"],
 "ancestors of the backed-up path": ["anc1", "anc2", "\"\"", "\".\""],
}
for k in ["backup-restic", "backup-rustic"]:
    rc = first(k)
    print(f"{'PASS' if rc == '0' else 'FAIL'} {k} (guest NSS files, owners with no name): exit {rc}")
for dd in dirs:
    for pre in ["restore", "over"]:
        rc = first(f"{pre}-{dd}")
        print(f"{'PASS' if rc == '0' else 'FAIL'} {'restore over existing immutable/append-only' if pre == 'over' else 'restore'} {dd}: exit {rc}" + ("" if rc == "0" else " " + txt(f"{pre}-{dd}.log")[:300]))
# rpool's utf8only=on (inherited by every dataset of it) refuses names that
# aren't UTF-8: real.sh says so, and the need is a LIMIT here, not a PASS on
# nothing (fs_roundtrip's zfs, pools on files, and ext4 have such names).
nu = "nonutf8" in res
if nu:
    needs["empty and deep dirs"] = needs.pop("non-UTF-8 names, empty and deep dirs")
    print("LIMIT real-examples non-UTF-8 names on the root pool: rpool has utf8only=on, which refuses them; covered by fs_roundtrip zfs (pools on files) and ext4")
for need, keys in needs.items():
    bad = []
    for dd in dirs:
        for pre in ["diff-", "diff-over-"]:
            s = diffpaths(f"{pre}{dd}.json")
            if s is None: bad.append(f"{pre}{dd}: no diff"); continue
            for k in keys:
                if k in s: bad.append(f"{pre}{dd} names {k.strip(chr(34)) or 'root'}"); break
    print(f"{'FAIL' if bad else 'PASS'} real-examples {need}: " + ("; ".join(bad)[:500] if bad else "same in all four directions and over-restores"))
for dd in dirs:
    rc = "0" if diffpaths(f"diff-{dd}.json") == "{}" else first(f"compare-{dd}")
    print(f"{'PASS' if rc == '0' else 'FAIL'} real-examples fsmeta {dd}: " + txt(f"diff-{dd}.txt")[:400])
    rc = "0" if diffpaths(f"diff-over-{dd}.json") == "{}" else first(f"compare-over-{dd}")
    print(f"{'PASS' if rc == '0' else 'FAIL'} real-examples fsmeta over {dd}: " + txt(f"diff-over-{dd}.txt")[:400])
n = first("nodes")
print(f"{'PASS' if n.split()[0] == '0' else 'FAIL'} same repository format: restic-bko and rustic-bko snapshot nodes from /mnt down (ancestors incl.): {n.split()[-1] if n.split() else ''} nodes; " + txt("nodes-diff.txt")[:400])
sk = [x.split()[-1] for x in res.get("socketnodes", [])] + [first(f"socket-restored-{dd}") for dd in dirs] + [first("backup-restic-socketmsgs"), first("backup-rustic-socketmsgs")]
print(f"{'PASS' if all(x == '0' for x in sk) else 'FAIL'} sockets skipped (nodes, restored, messages): {' '.join(sk)}")
sa = diffpaths("diff-src-after.json")
print(f"{'PASS' if sa == '{}' else 'FAIL'} backups leave the source alone (atimes; symlinks' moved by readlink, S1): " + txt("diff-src-after.txt")[:300])
EOF

# 3. one non-root run
# uid 4321 can't reach /root: the binaries go to /opt for this run
T=600 vm_sh "mkdir -p /opt/$PREFIX && cp $RB $UB /opt/$PREFIX/ && chmod 755 /opt/$PREFIX /opt/$PREFIX/* &&
  zfs create -o mountpoint=/mnt/$PREFIX-nr -o acltype=posix \$(zfs list -H -o name / | cut -d/ -f1)/$PREFIX-nr &&
  FSMETA_DIR=$C sh $C/nonroot-inner.sh /mnt/$PREFIX-nr /opt/$PREFIX/restic-bko /opt/$PREFIX/rustic-bko; rc=\$?; rm -rf /opt/$PREFIX; chattr -R -i -a /mnt/$PREFIX-nr 2>/dev/null
  zfs destroy -r \$(zfs list -H -o name / | cut -d/ -f1)/$PREFIX-nr; rmdir /mnt/$PREFIX-nr; exit \$rc" >"$LOGS/nonroot.log" 2>&1
nrc=$?
python3 - "$LOGS/nonroot.log" $nrc >>"$LOGS/verdicts.txt" <<'EOF'
import re, sys
t = open(sys.argv[1], errors="replace").read()
s = t[t.rfind("== summary"):] if "== summary" in t else ""
if not s: print(f"FAIL non-root restore: no summary (exit {sys.argv[2]})"); sys.exit()
bad = []
for l in s.splitlines():
    m = re.match(r"\s+(\S+): exit (\d+).*D1, user.b back on xattr-order: ([^;\s]+).*sockets restored: (\d+), messages naming one: (\d+)", l)
    if m:
        if m.group(2) not in ("0", "1"): bad.append(f"{m.group(1)} exit {m.group(2)}")
        if m.group(3) not in ("yes", "n/a"): bad.append(f"{m.group(1)} user.b lost")
        if m.group(4) != "0" or m.group(5) != "0": bad.append(f"{m.group(1)} socket")
# the restores against each other, but atimes only of hard links and symlinks (fsmeta reads them)
sec = None
for l in t.splitlines():
    m = re.match(r"== (\S+ vs \S+) ", l)
    if m: sec = m.group(1); continue
    if l.startswith("=="): sec = None; continue
    m = re.match(r"\s+(\S+): (.*)", l)
    if sec and m and not (re.match(r"(hardlink-|symlink)", m.group(1)) and re.fullmatch(r"atime=\d+ -> \d+", m.group(2))):
        bad.append(f"{sec}: {l.strip()[:120]}")
print(f"{'FAIL' if bad else 'PASS'} non-root restore (uid 4321, ZFS xattr=on): " + ("; ".join(bad) if bad else " ".join(x.strip() for x in s.splitlines()[1:])[:500]))
EOF

v LIMIT "birth times" "ZFS crtime and ext4 btime can't be set on Linux (BACKOTTER.md)"
v LIMIT "SELinux labels, NFSv4 ACLs, BSD file flags, system.* other than ACLs" "not on Debian 13 with ZFS acltype=posix (AppArmor, 3 profiles enforcing, keeps no labels on disk)"
v LIMIT "whole-disk needs (boot, zpool.cache, bootloader)" "out of scope: whole-disk"
echo "wall: $((SECONDS - START)) s" >>"$LOGS/guest.txt"

python3 - "$LOGS/verdicts.txt" "$LOGS/results.json" "$FILTER" <<'EOF'
import json, re, sys
lines = [l.rstrip("\n") for l in open(sys.argv[1]) if l.strip()]
f = sys.argv[3]
out = []
for l in lines:
    verdict, rest = l.split(" ", 1)
    need, _, detail = rest.partition(": ")
    if f and not re.search(f, need): continue
    out.append({"verdict": verdict, "need": need, "detail": detail}); print(l)
json.dump(out, open(sys.argv[2], "w"), indent=1)
sys.exit(1 if any(o["verdict"] == "FAIL" for o in out) else 0)
EOF
rc=$?
cp "$LOGS/results.json" "$STC_LOGS/results.json"
echo "logs: $LOGS"
exit $rc
