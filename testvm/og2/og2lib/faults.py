"""S4's faults, the fault guest's part (ottergrind2.md §4.4, §2.21, §2.29-2.34; OG2-7).  OG2-8 adds the
host faults (kill, ENOSPC, torn) beside these.

Everything here is pure (text in, text out) so that og2's unit tests check it without a guest:
  dm tables      device-mapper tables over a scratch disk: a linear map with an `error` segment
                 over a range, dm-flakey up/down intervals (all I/O, error_writes, drop_writes),
                 dm-dust bad blocks (their `dmsetup message`s) and dm-delay.  Device names
                 og2-RUN-JOB-TAG (dm_name), so a job touches only devices it made.  A target the
                 guest's kernel lacks (`dmsetup targets`, OG2-1's check) drops its cases (no
                 vm-update, §12).
  cases          drawn from a seed (gen_case): S4a's dump over a failing disk (a layout on the
                 scratch disks, then a fault), dump of a damaged stack (an own md member failed,
                 fail-only; a scratch array resyncing or recovering; a PV missing; a torn LUKS
                 header copy) and P7's md/LVM half (prop.P7-mdlvm: md arrays and VGs with drawn
                 metadata, levels and extent sizes).
  guest scripts  bash for the guest (root over ssh): the layout, arming a fault, the stack
                 query, the cleanup that removes only this job's dm devices, arrays and VGs and
                 says what is left (cleanup accounting).
  the watch      og2-fault-guest's room rule (§4.4 "watch"): every WATCH_S the job dir's du plus
                 the allocated size of QEMU's open unlinked temp files, and the RAM disk's free
                 bytes; past D or under FREE_MIN free: QMP quit, HARNESS.

Never on a host's kernel: every dm table, md array, LVM VG and mount here is the guest's (§12).
The guest's own arrays only ever get `mdadm --fail` (never --re-add, --add, a resync or a
recovery: that would write ~10 GiB of snapshot into the RAM disk, §2.34); resyncs and recoveries
run on arrays over scratch disks only, inside the scratch cap.
"""

import hashlib
import json
import os
import random
import re
import shlex

SECTOR = 512
MiB = 1 << 20
GiB = 1 << 30

# Room (§4.4): scratch <= 3.5 GiB, plus an overlay allowance of 1.5 GiB; --reserve 5 3, 2 slots.
SCRATCH_N = 4
SCRATCH_BYTES = 768 * MiB          # 4 x 768 MiB = 3 GiB, under the cap even when every byte is written
SCRATCH_CAP = int(3.5 * GiB)
ALLOWANCE = int(1.5 * GiB)
ROOM_D = 5 * GiB
FREE_MIN = 1 * GiB
WATCH_S = 10
DUMP_TIMEOUT_S = 120               # §4.4: no hang past 120 s
PORTS = (3600, 3619)               # §3, §4.3: og2's guest ports, claimed by bs2lib's ports.claim
PORT_DIR = "/mnt/bko-ram/.og2-ports"
SERIAL_PREFIX = "og2s"             # scratch disk N is /dev/disk/by-id/virtio-og2sN in the guest

FAULT_KINDS = ("error", "flakey", "dust", "delay")
FLAKEY_MODES = (None, "error_writes", "drop_writes")
FS_KINDS = ("ext4", "xfs", "vfat")
MKFS = {"ext4": "mkfs.ext4 -F -q", "xfs": "mkfs.xfs -f -q", "vfat": "mkfs.vfat"}
LAYERS = ("plain", "luks", "lvm", "md")
STACK_SCENARIOS = ("own-md-fail", "resync", "recovery", "pv-missing", "luks-torn")
TARGETS = ("dump.failing-disk", "dump.damaged-stack", "prop.P7-mdlvm")
MD_METADATA = ("1.2", "1.1", "1.0", "0.90")
EXTENT_MIB = (1, 2, 4, 8, 16, 32, 64)
DM_NAME_MAX = 127


# --- names ---------------------------------------------------------------------------------------

def short(run, job):
    """8 hex of RUN/JOB: md and VG names (shorter limits than dm's)."""
    return hashlib.sha256(f"{run}/{job}".encode()).hexdigest()[:8]


def prefix(run, job):
    """Every dm device this job makes starts with this (§4.4: og2-RUN-JOB-*)."""
    return re.sub(r"[^A-Za-z0-9._-]", "_", f"og2-{run}-{job}-")


def dm_name(run, job, tag):
    n = prefix(run, job) + re.sub(r"[^A-Za-z0-9._-]", "_", tag)
    if len(n) > DM_NAME_MAX:                      # still unique, still ours: the prefix's hash
        n = f"og2-{short(run, job)}-{tag}"[:DM_NAME_MAX]
    return n


def md_name(run, job, i):
    return f"og2{short(run, job)}{i}"


def vg_name(run, job, i):
    return f"og2vg{short(run, job)}{i}"


def scratch_dev(i):
    """Scratch disk I in the guest, by the serial og2-fault-guest gives its drive."""
    return f"/dev/disk/by-id/virtio-{SERIAL_PREFIX}{i}"


# --- dm tables -----------------------------------------------------------------------------------

def linear(dev, start, length, offset=None):
    return f"{start} {length} linear {dev} {start if offset is None else offset}"


def table_linear(dev, sectors):
    return [linear(dev, 0, sectors)]


def table_error(dev, sectors, bad_start, bad_len):
    """A linear map of DEV with an `error` segment over [BAD_START, BAD_START+BAD_LEN) sectors."""
    bad_start = max(0, min(bad_start, sectors - 1))
    bad_len = max(1, min(bad_len, sectors - bad_start))
    out = []
    if bad_start:
        out.append(linear(dev, 0, bad_start))
    out.append(f"{bad_start} {bad_len} error")
    end = bad_start + bad_len
    if end < sectors:
        out.append(linear(dev, end, sectors - end))
    return out


def table_flakey(dev, sectors, up_s, down_s, mode=None):
    """dm-flakey: DEV up UP_S seconds, then DOWN_S seconds failing every I/O (mode None),
    failing writes (error_writes) or dropping them (drop_writes)."""
    feat = f" 1 {mode}" if mode else ""
    return [f"0 {sectors} flakey {dev} 0 {int(up_s)} {int(down_s)}{feat}"]


def table_dust(dev, sectors, blksz=512):
    return [f"0 {sectors} dust {dev} 0 {int(blksz)}"]


def dust_messages(blocks):
    """dm-dust: the bad blocks, then enable (dmsetup message NAME 0 ...)."""
    return [f"addbadblock {int(b)}" for b in sorted(set(blocks))] + ["enable"]


def table_delay(dev, sectors, ms):
    return [f"0 {sectors} delay {dev} 0 {int(ms)}"]


def fault_table(fault, dev, sectors):
    """(table lines, messages) of FAULT (a case's) over DEV of SECTORS sectors."""
    k = fault["kind"]
    if k == "error":
        return table_error(dev, sectors, fault["start"], fault["len"]), []
    if k == "flakey":
        return table_flakey(dev, sectors, fault["up"], fault["down"], fault.get("mode")), []
    if k == "dust":
        return table_dust(dev, sectors, fault.get("blksz", 512)), dust_messages(fault["blocks"])
    if k == "delay":
        return table_delay(dev, sectors, fault["ms"]), []
    raise ValueError(f"no fault kind {k!r}")


def check_table(lines, sectors):
    """What is wrong with a table over SECTORS (a list; empty: fine): segments in order, no gap or
    overlap, covering [0, SECTORS)."""
    err, at = [], 0
    for ln in lines:
        f = ln.split()
        if len(f) < 3 or not (f[0].isdigit() and f[1].isdigit()):
            err.append(f"bad line {ln!r}")
            continue
        s, n = int(f[0]), int(f[1])
        if s != at:
            err.append(f"segment at {s}, want {at}")
        if n <= 0:
            err.append(f"empty segment at {s}")
        at = s + n
    if at != sectors:
        err.append(f"covers {at} sectors, the device has {sectors}")
    return err


def available(targets_text):
    """The target names `dmsetup targets` lists."""
    return {ln.split()[0] for ln in (targets_text or "").splitlines() if ln.split()}


def usable_kinds(avail):
    """The fault kinds whose dm target the guest's kernel has (error and linear are built in;
    flakey, dust, delay are modules: OG2-1 checks them, §2.33)."""
    out = []
    for k in FAULT_KINDS:
        if k == "error" or k in avail:
            out.append(k)
    return out


# --- cases ---------------------------------------------------------------------------------------

def _layout(rng, fs_ok, layers_ok, disk_bytes):
    """A scratch layout: GPT on disk 0 (and 1 for md), 1-3 partitions, each a file system on a
    layer (plain, LUKS2 by key file, LVM, md RAID1 over the two disks' partitions)."""
    layer = rng.choice([x for x in LAYERS if x in layers_ok] or ["plain"])
    n = 1 if layer == "md" else rng.randint(1, 3)
    room = disk_bytes // MiB - 4
    parts = []
    for i in range(n):
        size = max(48, rng.randint(48, max(48, room // n)))
        fs = rng.choice(fs_ok)
        if fs == "xfs":
            size = max(size, 320)                 # mkfs.xfs's smallest file system
        parts.append({"fs": fs, "mib": size})
    while sum(p["mib"] for p in parts) > room and len(parts) > 1:
        parts.pop()
    if sum(p["mib"] for p in parts) > room:
        parts[0]["mib"] = room
    files = rng.randint(1, 20)
    return {"table": "gpt", "layer": layer, "disks": 2 if layer == "md" else 1, "parts": parts,
            "files": files, "file_kib": rng.choice((4, 64, 1024))}


def _fault(rng, kinds_ok, sectors):
    k = rng.choice(list(kinds_ok))
    head = rng.random() < 0.5                    # half the faults land where the metadata is
    lo = 0 if head else rng.randrange(sectors // 2)
    if k == "error":
        start = rng.randrange(0, 2048 * 4) if head else lo
        return {"kind": k, "start": start, "len": rng.choice((1, 8, 64, 2048, 2048 * 16))}
    if k == "flakey":
        return {"kind": k, "up": rng.choice((0, 1, 2)), "down": rng.choice((1, 5, 30)),
                "mode": rng.choice(FLAKEY_MODES)}
    if k == "dust":
        blks = [rng.randrange(0, 2048 * 4) if head else rng.randrange(sectors) for _ in range(rng.randint(1, 16))]
        return {"kind": k, "blksz": 512, "blocks": sorted(set(blks))}
    return {"kind": "delay", "ms": rng.choice((50, 500, 5000))}


def gen_case(target, seed, kinds_ok=FAULT_KINDS, fs_ok=FS_KINDS, layers_ok=LAYERS, scenarios_ok=STACK_SCENARIOS,
             disk_bytes=SCRATCH_BYTES):
    """The case SEED draws for TARGET: a JSON-able dict (also the finding's input)."""
    if target not in TARGETS:
        raise ValueError(f"no fault-guest target {target!r} ({', '.join(TARGETS)})")
    rng = random.Random(f"{target}:{seed}")
    sectors = disk_bytes // SECTOR
    case = {"v": 1, "target": target, "seed": seed, "disk_bytes": disk_bytes}
    if target == "dump.failing-disk":
        case["layout"] = _layout(rng, list(fs_ok) or ["ext4"], layers_ok, disk_bytes)
        case["fault"] = _fault(rng, kinds_ok or ["error"], sectors)
        case["fault_disk"] = rng.randrange(case["layout"]["disks"])
    elif target == "dump.damaged-stack":
        sc = rng.choice([s for s in STACK_SCENARIOS if s in scenarios_ok] or ["pv-missing"])
        case["scenario"] = sc
        if sc in ("resync", "recovery"):
            case["md"] = {"metadata": rng.choice(("1.2", "1.0")), "speed_kib": rng.choice((1000, 2000))}
        elif sc == "pv-missing":
            case["lvm"] = {"extent_mib": rng.choice(EXTENT_MIB), "lv_mib": rng.choice((64, 256, 600))}
        elif sc == "luks-torn":
            case["luks"] = {"bytes": rng.choice((1, 16, 512)), "at": rng.randrange(0, 4096)}
        else:
            case["own"] = {"array": rng.choice(("md0", "md1"))}
    else:
        level = rng.choice(("raid1", "raid0"))
        case["md"] = {"level": level, "metadata": rng.choice(MD_METADATA),
                      "chunk_kib": rng.choice((64, 128, 512)) if level == "raid0" else None,
                      "name": "".join(rng.choice("abcdefghij0123456789") for _ in range(rng.randint(1, 12)))}
        case["lvm"] = {"extent_mib": rng.choice(EXTENT_MIB), "lv_mib": rng.choice((32, 100, 300))}
    return case


def own_case(case):
    """True for the fail-only case of the guest's own array: it runs last in its boot."""
    return case.get("scenario") == "own-md-fail"


def needs(case):
    """What the case needs of the guest: (dm targets, mkfs tools)."""
    t, m = set(), set()
    if case.get("fault"):
        t.add(case["fault"]["kind"] if case["fault"]["kind"] != "error" else "error")
    for p in (case.get("layout") or {}).get("parts") or ():
        m.add(MKFS[p["fs"]].split()[0])
    return t, m


# --- guest scripts -------------------------------------------------------------------------------

HEAD = "set -u\nexport LC_ALL=C\nO=/root/og2\nmkdir -p $O\n"


def q(s):
    return shlex.quote(str(s))


def _dev_var(i):
    return f"D{i}"


def resolve_lines(n):
    return "".join(f"D{i}=$(readlink -f {scratch_dev(i)})\n" for i in range(n))


def layout_script(case, run, job, key="/root/og2/key"):
    """Bash: CASE's layout on the scratch disks, files written, everything closed again (the dm
    device and the dump read the disk raw).  Ends `echo OG2-LAYOUT-OK`."""
    lay = case["layout"]
    nd = lay["disks"]
    s = [HEAD, "set -e\n", resolve_lines(nd)]
    for i in range(nd):
        s.append(f"wipefs -a -q $D{i}\n")
    # GPT: one partition a file system (md: one each disk, the array over them)
    for i in range(nd):
        spec = "".join(f",{p['mib']}M,L\n" for p in lay["parts"])
        s.append(f"printf 'label: gpt\\n{spec.replace(chr(10), chr(92) + 'n')}' | sfdisk -q $D{i}\n")
    s.append("udevadm settle\n")
    s.append("P() { case $1 in *[0-9]) echo ${1}p$2 ;; *) echo $1$2 ;; esac; }\n")
    s.append(f"head -c 64 /dev/urandom >{key}; chmod 600 {key}\n")
    vols = []
    if lay["layer"] == "md":
        md = f"/dev/md/{md_name(run, job, 0)}"
        s.append(f"mdadm --create {md} --run --metadata=1.2 --level=1 --raid-devices=2 --assume-clean "
                 f"$(P $D0 1) $(P $D1 1)\nudevadm settle\n")
        vols.append((md, lay["parts"][0]["fs"]))
    else:
        for j, p in enumerate(lay["parts"], 1):
            part = f"$(P $D0 {j})"
            if lay["layer"] == "luks":
                nm = dm_name(run, job, f"c{j}")
                s.append(f"cryptsetup luksFormat -q --batch-mode --type luks2 --pbkdf pbkdf2 "
                         f"--pbkdf-force-iterations 1000 --key-file {key} {part}\n"
                         f"cryptsetup open --key-file {key} {part} {nm}\n")
                vols.append((f"/dev/mapper/{nm}", p["fs"]))
            elif lay["layer"] == "lvm":
                vg = vg_name(run, job, j)
                s.append(f"pvcreate -q -ff -y {part}\nvgcreate -q {vg} {part}\n"
                         f"lvcreate -q -y -l 100%FREE -n lv {vg}\n")
                vols.append((f"/dev/{vg}/lv", p["fs"]))
            else:
                vols.append((part, p["fs"]))
    for j, (dev, fs) in enumerate(vols):
        s.append(f"{MKFS[fs]} {dev} >/dev/null\n")
        s.append(f"mkdir -p $O/mnt{j} && mount {dev} $O/mnt{j}\n")
        s.append(f"for f in $(seq {lay['files']}); do head -c {lay['file_kib']}K /dev/urandom >$O/mnt{j}/f$f; done\n")
        s.append(f"umount $O/mnt{j}\n")
    if lay["layer"] == "luks":
        for j in range(1, len(lay["parts"]) + 1):
            s.append(f"cryptsetup close {dm_name(run, job, f'c{j}')}\n")
    elif lay["layer"] == "lvm":
        for j in range(1, len(lay["parts"]) + 1):
            s.append(f"vgchange -q -an {vg_name(run, job, j)}\n")
    elif lay["layer"] == "md":
        s.append(f"mdadm --stop /dev/md/{md_name(run, job, 0)}\n")
    s.append("sync\nudevadm settle\necho OG2-LAYOUT-OK\n")
    return "".join(s)


def arm_script(case, run, job, sectors):
    """Bash: the clean linear map over the fault disk; returns (create script, fault script).  The
    create script makes the dm device (linear, no fault); the fault script swaps its table for
    the fault's and drops the caches."""
    i = case.get("fault_disk", 0)
    nm = dm_name(run, job, "f")
    create = (HEAD + resolve_lines(i + 1) +
              f"dmsetup create {nm} --table \"{linear('$D' + str(i), 0, sectors)}\"\n"
              f"udevadm settle\necho OG2-ARMED /dev/mapper/{nm}\n")
    lines, msgs = fault_table(case["fault"], f"$D{i}", sectors)
    tbl = "\\n".join(lines)
    fault = (HEAD + resolve_lines(i + 1) +
             f"dmsetup suspend {nm}\n"
             f"printf \"{tbl}\\n\" | dmsetup load {nm}\n"
             f"dmsetup resume {nm}\n" +
             "".join(f"dmsetup message {nm} 0 {m}\n" for m in msgs) +
             "sync; echo 3 >/proc/sys/vm/drop_caches\n"
             f"dmsetup table {nm}\necho OG2-FAULT-ON\n")
    return nm, create, fault


def stack_script(case, run, job):
    """Bash: a damaged-stack scenario (§4.4's second row) or P7's md/LVM layout, left active for the
    dump.  Ends `echo OG2-STACK-OK`."""
    s = [HEAD, "set -e\n", resolve_lines(SCRATCH_N)]
    sc = case.get("scenario")
    if case["target"] == "prop.P7-mdlvm":
        md, lv = case["md"], case["lvm"]
        n = f"/dev/md/{md_name(run, job, 0)}"
        chunk = f" --chunk={md['chunk_kib']}" if md.get("chunk_kib") else ""
        s.append(f"wipefs -a -q $D0 $D1 $D2\n"
                 f"mdadm --create {n} --run --metadata={md['metadata']} --level={md['level']} --raid-devices=2"
                 f"{chunk} --name={q(md['name'])} --assume-clean $D0 $D1\n"
                 f"pvcreate -q -ff -y $D2\nvgcreate -q -s {lv['extent_mib']}M {vg_name(run, job, 0)} $D2\n"
                 f"lvcreate -q -y -L {lv['lv_mib']}M -n lv {vg_name(run, job, 0)}\n")
    elif sc == "own-md-fail":
        a = case["own"]["array"]
        # fail-only (§4.4): the member on the second disk; never --re-add, --add or a resync
        s.append(f"m=$(ls /sys/block/{a}/md/ | sed -n 's/^dev-//p' | grep '^vdb' | head -1)\n"
                 f"[ -n \"$m\" ] || {{ echo 'no member of {a} on vdb' >&2; exit 1; }}\n"
                 f"mdadm /dev/{a} --fail /dev/$m\n")
    elif sc in ("resync", "recovery"):
        md = case["md"]
        n = f"/dev/md/{md_name(run, job, 0)}"
        clean = " --assume-clean" if sc == "recovery" else ""
        s.append(f"wipefs -a -q $D2 $D3\n"
                 f"mdadm --create {n} --run --metadata={md['metadata']} --level=1 --raid-devices=2{clean} $D2 $D3\n"
                 f"k=$(basename $(readlink -f {n}))\necho {int(md['speed_kib'])} >/sys/block/$k/md/sync_speed_max\n")
        if sc == "recovery":
            s.append(f"mdadm {n} --fail $D3\nmdadm {n} --remove $D3\nwipefs -a -q $D3\nmdadm {n} --add $D3\n")
        s.append("sleep 2\ncat /proc/mdstat\n")
    elif sc == "pv-missing":
        lv = case["lvm"]
        a, b = dm_name(run, job, "pvA"), dm_name(run, job, "pvB")
        vg = vg_name(run, job, 0)
        s.append(f"wipefs -a -q $D2 $D3\n"
                 f"dmsetup create {a} --table \"0 $(blockdev --getsz $D2) linear $D2 0\"\n"
                 f"dmsetup create {b} --table \"0 $(blockdev --getsz $D3) linear $D3 0\"\n"
                 f"udevadm settle\npvcreate -q -ff -y /dev/mapper/{a} /dev/mapper/{b}\n"
                 f"vgcreate -q -s {lv['extent_mib']}M {vg} /dev/mapper/{a} /dev/mapper/{b}\n"
                 f"lvcreate -q -y -L {lv['lv_mib'] * 2}M -n lv {vg}\nvgchange -q -an {vg}\n"
                 f"dmsetup remove {b}\nudevadm settle\npvscan --cache >/dev/null 2>&1 || true\n")
    elif sc == "luks-torn":
        lk = case["luks"]
        # the secondary binary header and its JSON start at the metadata size (16 KiB here)
        s.append(f"wipefs -a -q $D2\nhead -c 64 /dev/urandom >$O/key\n"
                 f"cryptsetup luksFormat -q --batch-mode --type luks2 --luks2-metadata-size 16k --pbkdf pbkdf2 "
                 f"--pbkdf-force-iterations 1000 --key-file $O/key $D2\n"
                 f"head -c {int(lk['bytes'])} /dev/urandom | dd of=$D2 bs=1 seek={16384 + int(lk['at'])} "
                 f"conv=notrunc status=none\nsync\n")
    else:
        raise ValueError(f"no stack scenario {sc!r}")
    s.append("udevadm settle\necho OG2-STACK-OK\n")
    return "".join(s)


QUERY_PY = r'''
import json, os, re, subprocess
def run(a):
    r = subprocess.run(a, capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else ""
def export(t):
    return dict(l.split("=", 1) for l in t.splitlines() if "=" in l)
out = {"detail": {}, "examine": {}, "vgs": [], "pvs": [], "mdstat": open("/proc/mdstat").read()}
for n in sorted(os.listdir("/sys/block")):
    if n.startswith("md"):
        out["detail"]["/dev/" + n] = export(run(["mdadm", "--detail", "--export", "/dev/" + n]))
        d = "/sys/block/%s/md" % n
        for m in sorted(os.listdir(d)) if os.path.isdir(d) else ():
            if m.startswith("dev-"):
                p = "/dev/" + m[4:]
                out["examine"][p] = export(run(["mdadm", "--examine", "--export", p]))
for k, a in (("vgs", ["vgs", "--reportformat", "json", "--units", "b", "--nosuffix", "-o",
                      "vg_name,vg_uuid,vg_extent_size,pv_count,vg_missing_pv_count"]),
             ("pvs", ["pvs", "--reportformat", "json", "--units", "b", "--nosuffix", "-o",
                      "pv_name,vg_name,pv_uuid,pv_missing"])):
    try:
        out[k] = json.loads(run(a) or "{}").get("report", [{}])[0].get(k[:-1], [])
    except (ValueError, IndexError):
        out[k] = []
print(json.dumps(out, sort_keys=True))
'''


def cleanup_script(run, job, n=SCRATCH_N):
    """Bash: remove only what this job made in the guest, in order (unmount, LUKS, VGs, arrays, dm
    devices, signatures), then the accounting: `OG2-LEFT dm|md|vg NAME` for anything of ours
    still there, then `OG2-CLEAN-DONE`.  Never touches the guest's own arrays (fail-only)."""
    p, sh = prefix(run, job), short(run, job)
    return (HEAD + resolve_lines(n) +
            "for m in $(awk '$2 ~ \"^/root/og2/mnt\" {print $2}' /proc/mounts); do umount -l $m; done\n"
            f"for c in $(dmsetup ls --target crypt 2>/dev/null | awk '{{print $1}}' | grep '^{p}'); do "
            "cryptsetup close $c || true; done\n"
            f"for v in $(vgs --noheadings -o vg_name 2>/dev/null | awk '{{print $1}}' | grep '^og2vg{sh}'); do "
            "vgchange -q -an $v; vgremove -q -ff -y $v; done\n"
            f"for m in /dev/md/og2{sh}*; do [ -e \"$m\" ] && mdadm --stop $m; done 2>/dev/null\n"
            f"for d in $(dmsetup ls 2>/dev/null | awk '{{print $1}}' | grep '^{p}'); do "
            "dmsetup remove --retry $d || dmsetup remove -f $d; done\n"
            "udevadm settle\n" +
            "".join(f"[ -b \"$D{i}\" ] && {{ mdadm --zero-superblock $D{i} 2>/dev/null; wipefs -a -q $D{i}; }}\n"
                    for i in range(n)) +
            f"dmsetup ls 2>/dev/null | awk '{{print $1}}' | grep '^{p}' | sed 's/^/OG2-LEFT dm /'\n"
            f"ls /dev/md/ 2>/dev/null | grep '^og2{sh}' | sed 's/^/OG2-LEFT md /'\n"
            f"vgs --noheadings -o vg_name 2>/dev/null | awk '{{print $1}}' | grep '^og2vg{sh}' | sed 's/^/OG2-LEFT vg /'\n"
            "echo OG2-CLEAN-DONE\n")


def left_of(out):
    """[(kind, name)] of a cleanup's OG2-LEFT lines; None when it never finished (no OG2-CLEAN-DONE)."""
    if "OG2-CLEAN-DONE" not in (out or ""):
        return None
    return [tuple(ln.split()[1:3]) for ln in out.splitlines() if ln.startswith("OG2-LEFT ") and len(ln.split()) >= 3]


# --- the watch (§4.4 "watch") ---------------------------------------------------------------------

def watch_decision(du_bytes, fd_bytes, free_bytes, d_bytes=ROOM_D, free_min=FREE_MIN):
    """None (fine) or why the guest must go (QMP quit, HARNESS): the job dir's du plus QEMU's open
    temp files past D, or the RAM disk under FREE_MIN free."""
    used = int(du_bytes or 0) + int(fd_bytes or 0)
    if used > d_bytes:
        return f"the job's RAM use {used / GiB:.2f} GiB (du {du_bytes / GiB:.2f} + QEMU temp files " \
               f"{fd_bytes / GiB:.2f}) is past its D {d_bytes / GiB:g} GiB"
    if free_bytes is not None and free_bytes < free_min:
        return f"the RAM disk has {free_bytes / GiB:.2f} GiB free, under {free_min / GiB:g} GiB"
    return None


def fd_temp_bytes(pid, proc="/proc"):
    """The allocated bytes of PID's open files that are unlinked or O_TMPFILE (QEMU's -snapshot
    temp file: §2.31, `du` does not see it).  Files still linked are du's already."""
    total = 0
    d = os.path.join(proc, str(pid), "fd")
    try:
        names = os.listdir(d)
    except OSError:
        return 0
    for n in names:
        p = os.path.join(d, n)
        try:
            tgt = os.readlink(p)
        except OSError:
            continue
        if not tgt.startswith("/") or not (tgt.endswith(" (deleted)") or "/#" in tgt):
            continue
        try:
            st = os.stat(p)
        except OSError:
            continue
        if hasattr(st, "st_blocks"):
            total += st.st_blocks * 512
    return total


def du_bytes(path):
    """Allocated bytes under PATH (st_blocks; one count a hard-linked inode)."""
    total, seen = 0, set()
    for dp, dns, fns in os.walk(path):
        for fn in fns + dns:
            try:
                st = os.lstat(os.path.join(dp, fn))
            except OSError:
                continue
            if (st.st_dev, st.st_ino) in seen:
                continue
            seen.add((st.st_dev, st.st_ino))
            total += getattr(st, "st_blocks", 0) * 512
    return total


def df_free(path):
    try:
        st = os.statvfs(path)
    except OSError:
        return None
    return st.f_bavail * st.f_frsize


def qemu_pid_of(sock, proc="/proc"):
    """The pid of the QEMU whose command line holds SOCK (this job's own QMP socket path: never a
    name lookup), or None."""
    want = sock.encode()
    try:
        names = os.listdir(proc)
    except OSError:
        return None
    for n in names:
        if not n.isdigit():
            continue
        try:
            with open(os.path.join(proc, n, "cmdline"), "rb") as f:
                cl = f.read()
        except OSError:
            continue
        args = cl.split(b"\0")
        if args and b"qemu-system" in os.path.basename(args[0]) and any(want in a for a in args):
            return int(n)
    return None


# --- scratch disks (host side: files in the job's RAM dir) -----------------------------------------

def scratch_paths(ram, n=SCRATCH_N):
    return [os.path.join(ram, f"scratch{i}.raw") for i in range(n)]


def make_scratch(ram, n=SCRATCH_N, size=SCRATCH_BYTES):
    if n * size > SCRATCH_CAP:
        raise ValueError(f"{n} scratch disks of {size} bytes are past the cap {SCRATCH_CAP}")
    out = []
    for p in scratch_paths(ram, n):
        with open(p, "wb") as f:
            f.truncate(size)                      # sparse
        out.append(p)
    return out


def scratch_drives(paths):
    """QEMU args after `--`: each scratch disk as a virtio drive kept across a QMP quit
    (snapshot=off), errors reported to the guest, with a serial the guest finds it by."""
    out = []
    for i, p in enumerate(paths):
        out += ["-drive", f"file={p},format=raw,if=none,id=og2s{i},snapshot=off,werror=report,rerror=report,"
                          f"cache=unsafe",
                "-device", f"virtio-blk-pci,drive=og2s{i},serial={SERIAL_PREFIX}{i}"]
    return out


def remove_scratch(paths):
    """Deletes the scratch files; [the ones still there]."""
    left = []
    for p in paths:
        try:
            os.remove(p)
        except FileNotFoundError:
            pass
        except OSError:
            left.append(p)
    return [p for p in left if os.path.exists(p)]


def to_json(o):
    return json.dumps(o, sort_keys=True)
