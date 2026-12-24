#!/usr/bin/env python3
"""The whole-disk comparison's (cmp-wd.sh; the user's of 2026-12-23): what is
on a disk itself, over or under what is left of a partition table, by the
bko-holt of each side.

  cmp-wd.py corpus DIR [--fat]
      a few files in DIR for fsmeta.py to compare (in the rescuer, as root):
      every mode, owner, xattr, ACL, link, FIFO, device, sparse file and time
      a filesystem keeps; --fat, what a FAT does
  cmp-wd.py probe SHAPE:DEV...
      each DEV's bytes and what its own tools say of it (blkid, dumpe2fs,
      xfs_db, btrfs, mdadm, cryptsetup, LVM, fsck.fat -n, the FAT's own
      fields and its backup boot sector), as JSON: an oracle that isn't
      bko-holt's dump.  It only reads
  cmp-wd.py judge OUT
      cmp-wd.sh's records judged, a PASS, FAIL, NOTE or HARNESS line each,
      then "RESULT: ..."; exit 0 PASS, 1 anything else

What each side must show (the design's section 5, WD-R, with the review's
shapes; SHAPES below):

  a side "fix", or "fix..." : each disk's dump has what is on it, and no table
    (a FAT its own first sector's, marked whole_disk; an MBR with nothing but
    code, that code); the plan is ok and makes no table on it; every stage
    exits 0; the restored system's own lines start every shape; judge.py and
    judge.py fs 0; each disk's own tools say what they said of the source's,
    no copy of a GPT is left on it, and a FAT's or a code-only first sector is
    the source's, a FAT32's backup boot sector's bytes 440 to 509 too.
    "fixnobb" (FIX without 5a05cd20a) is held to all but that last: where its
    backup boot sector is, what is in it and what fsck.fat -n says are NOTEs.
  "base": as it was before.  A plan that refuses must have written nothing (the
    first and last MiB of each target); what it refuses, and whatever it
    restores where it doesn't, are NOTE lines.
  wd-V, plans alone: SHAPES' third column.  "same": the dump has of the disk
    what BASE's has; "refused": plan and partition stage, nothing written;
    "made": the dump has no table and what is on the disk, with no warning,
    and the plan makes that with the source's UUID and label, and no table.
"""

from __future__ import annotations

import importlib.util
import json
import os
import re
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.realpath(__file__))
FATS = ("fat16", "fatnombr", "fatodd", "fat32", "fat32b", "fatgrow", "fatidle")

# SHAPE: (what its disks hold, by the dump's and blkid's name; what BASE's plan is expected
# to say, a regex over "CODE TEXT", None where the design doesn't know; what FIX must show
# in a plan-only case: words, see judge_plan_only)
SHAPES = {
    "ext4": ("ext4", r"fs_unrecognised .*/srv/wd-ext4", ""),
    "f2fs": ("f2fs", r"fs_unrecognised .*/srv/wd-f2fs", ""),
    "swap": ("swap", None, ""),
    "pv": ("LVM2_member", r"unsupported .*wdvg", ""),
    "luks": ("crypto_LUKS", r"LUKS header", ""),
    "auto": ("ext4", r"fs_unrecognised .*/srv/wd-auto", ""),
    "md12": ("linux_raid_member", r"unsupported .*MBR with no partition", ""),
    "pext4": ("ext4", r"unsupported .*MBR with no partition", ""),
    "pbtrfs": ("btrfs", r"unsupported .*MBR with no partition", ""),
    "md11": ("linux_raid_member", None, ""),
    "md090": ("linux_raid_member", None, ""),
    "fat16": ("vfat", r"unsupported ", ""),
    "fatnombr": ("vfat", r"unsupported ", ""),
    "fatodd": ("vfat", r"unsupported ", ""),
    "fat32": ("vfat", r"unsupported ", ""),
    "fat32b": ("vfat", r"unsupported ", ""),
    "code": ("code", r"unsupported .*MBR with no partition", ""),
    "idle": ("ext4", None, ""),
    "stage": ("code", r"unsupported ", "same refused"),
    "mid": ("code", r"unsupported ", "same refused"),
    "tail": ("code", r"unsupported ", "same refused"),
    "fatgrow": ("vfat", r"unsupported ", "refused:mkfs.fat 4.2 sizes a FAT in KiB"),
    "p1": ("btrfs", None, "same warns:btrfs is on {d} itself too"),
    "swap64": ("swap", None, "same"),
    "xfs": ("xfs", r"fs_unrecognised .*/srv/wd-xfs", "ok made"),
    "copy": ("btrfs", None, "same warns:btrfs is on {d} itself too"),
    "fatidle": ("vfat", r"unsupported ", "ok warns:older GPT lists 1 partition"),
    # (Its old GPT is whole but for the protective MBR, and stays in the dump, as before.)
    "md11s": ("linux_raid_member", None, "same ok"),
    "autopath": ("ext4", r"fs_unrecognised .*/srv/wd-autopath", ""),
    "mdauto": ("linux_raid_member", None, ""),
    "mdhalf": ("linux_raid_member", None, "ok warns:nor the array, which isn't running"),
}
# judge.py's DIFF lines on a remade shape that are no difference of bko-holt's making: a 1.x
# member's own Device UUID, which mdadm --create can't be given (judge.py leaves out that of a
# member on a partition), and the minor in a 0.90 superblock, the kernel's choice for load's /dev/md/NAME.
DEVICE_UUID = r"DIFF storage\.disks\.\d+\.content\.device_uuid: "
KNOWN = {"md11": DEVICE_UUID, "md12": DEVICE_UUID, "md090": r"DIFF storage\.disks\.\d+\.content\.md_minor: 9 -> \d+$",
         "mdauto": r"DIFF storage\.disks\.\d+\.content\.md_minor: 8 -> \d+$"}
# In use by nothing: FIX's dump says two things of it.
IDLE_WARNS = (r"older GPT lists 1 partition.*repair the table", r"makes it anew, empty")


# --- corpus -----------------------------------------------------------------------------

def noise(n, seed):
    """N bytes, the same each time, that don't compress."""
    import hashlib
    out, h = bytearray(), seed.encode()
    while len(out) < n:
        h = hashlib.sha512(h).digest()
        out += h
    return bytes(out[:n])


def acl(entries):
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *e) for e in entries)


def corpus(top, fat):
    t0 = 1_790_000_000
    p = lambda rel: os.path.join(top, rel)
    dirs, files = [], []

    def put(rel, data, mode=0o644, uid=0, gid=0):
        with open(p(rel), "wb") as f:
            f.write(data)
        # (A FAT has a file's w bits alone, all or none.)
        if not fat:
            os.chown(p(rel), uid, gid)
        if not fat or mode == 0o555:
            os.chmod(p(rel), mode)
        files.append(rel)

    for i, (d, mode) in enumerate((("dir", 0o755), ("dir/sub", 0o2775), ("dir/Lots of files", 0o700), ("tmp", 0o1777))):
        os.mkdir(p(d))
        if not fat:
            os.chown(p(d), i, i * 10)
            os.chmod(p(d), mode)
        dirs.append(d)
    put("plain.txt", b"on the disk itself\n")
    put("noise.bin", noise(3 << 20, "wd"))
    put("empty", b"")
    put("dir/read only", b"read only\n", 0o444 if not fat else 0o555)
    put("dir/A long name, with \u00e9 and \u4e16.dat", noise(70_000, "long"))
    for i in range(40):
        put(f"dir/Lots of files/file-{i:03d}.txt", noise(100 + 977 * i, str(i)))
    if not fat:
        put("dir/setuid", b"#!/bin/true\n", 0o4755)
        put("dir/setgid", b"#!/bin/true\n", 0o2750, 1234, 2345)
        put("dir/cap", b"#!/bin/true\n", 0o755)
        # cap_net_raw=ep, a VFS_CAP_REVISION_2 value.
        os.setxattr(p("dir/cap"), "security.capability", struct.pack("<IIIII", 0x02000001, 1 << 13, 0, 0, 0))
        put("dir/xattr", b"x\n", 0o600, 65534, 65534)
        os.setxattr(p("dir/xattr"), "user.wd", b"a value\twith a tab")
        os.setxattr(p("dir/xattr"), "trusted.wd", b"\x00\x01\x02")
        put("dir/acl", b"a\n", 0o640)
        none = 0xFFFFFFFF
        a = acl([(1, 6, none), (2, 4, 1234), (4, 4, none), (16, 4, none), (32, 0, none)])
        os.setxattr(p("dir/acl"), "system.posix_acl_access", a)
        os.setxattr(p("dir/sub"), "system.posix_acl_default", a)
        os.link(p("plain.txt"), p("dir/sub/hard link"))
        os.symlink("../plain.txt", p("dir/rel"))
        os.symlink("/nowhere/at/all", p("dir/dangling"))
        os.mkfifo(p("dir/fifo"), 0o622)
        os.mknod(p("dir/null"), 0o600 | 0o020000, os.makedev(1, 3))
        with open(p("sparse"), "wb") as f:
            f.seek(5 << 20)
            f.write(noise(8192, "mid"))
            f.truncate(16 << 20)
        files.append("sparse")
        for i, x in enumerate(("dir/rel", "dir/dangling", "dir/fifo", "dir/null")):
            os.utime(p(x), ns=((t0 + i) * 10**9 + 7, (t0 - i * 86400) * 10**9 + 123456789), follow_symlinks=False)
    # (A FAT keeps an mtime to 2 s.)
    ns = (lambda s: s // 2 * 2 * 10**9) if fat else (lambda s: s * 10**9 + (s * 7919) % 10**9)
    for i, x in enumerate(files):
        os.utime(p(x), ns=(ns(t0 + i), ns(t0 - 3601 * i)))
    for i, x in enumerate(reversed(dirs)):
        os.utime(p(x), ns=(ns(t0 + i), ns(t0 - 86399 * (i + 1))))


# --- probe ------------------------------------------------------------------------------

def run(*argv):
    try:
        r = subprocess.run(argv, capture_output=True, stdin=subprocess.DEVNULL, timeout=300,
                           env={"LC_ALL": "C", "PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "MTOOLS_SKIP_CHECK": "1"})
        return r.returncode, r.stdout.decode(errors="replace"), r.stderr.decode(errors="replace")
    except (OSError, subprocess.TimeoutExpired) as e:
        return -1, "", str(e)


def colon(text, keys):
    """The "KEY: value" lines of TEXT whose KEY is one of KEYS."""
    out = {}
    for line in text.splitlines():
        k, sep, x = line.partition(" : " if " : " in line else ":")
        if sep and k.strip() in keys:
            out.setdefault(k.strip(), " ".join(x.split()))
    return out


def fat_facts(dev):
    """A FAT's own fields, its first sector's and its backup boot sector's bytes 440 to 509,
    and what fsck.fat -n says but for its counts."""
    with open(dev, "rb") as f:
        b = f.read(512)
        bps, spc, res, nfat, root, n16, media, spf16, spt, heads, hidden, n32 = struct.unpack("<HBHBHHBHHHII", b[11:36])
        spf32, _, _, _, info, back = struct.unpack("<IHHIHH", b[36:52])
        is32 = spf16 == 0
        o = {"bytes_per_sector": bps, "sectors_per_cluster": spc, "reserved": res, "fats": nfat, "root_entries": root,
             "total_sectors": n16 or n32, "media": media, "sectors_per_fat": spf32 if is32 else spf16,
             "sectors_per_track": spt, "heads": heads, "hidden": hidden, "fat32": is32,
             "volume_id": b[67:71].hex() if is32 else b[39:43].hex(), "bytes_440_509": b[440:510].hex()}
        if is32:
            o["backup_sector"] = back
            if 0 < back < 0xFFFF:
                f.seek(back * bps)
                c = f.read(512)
                o["backup_440_509"] = c[440:510].hex()
                o["backup_differs_at"] = [i for i in range(512) if b[i] != c[i]]
    rc, out, err = run("fsck.fat", "-n", dev)
    o["fsck_rc"] = rc
    o["fsck_says"] = [x for x in (out + err).splitlines()
                      if x.strip() and not x.startswith("fsck.fat ") and not re.search(r"\d+ files, \d+/\d+ clusters", x)]
    return o


def luks_facts(dev):
    _, out, _ = run("cryptsetup", "luksDump", "--dump-json-metadata", dev)
    _, text, _ = run("cryptsetup", "luksDump", dev)
    o = colon(text, ("Version", "UUID", "Label", "Subsystem", "Flags"))
    try:
        d = json.loads(out)
        o["segments"] = {k: {x: s.get(x) for x in ("type", "offset", "size", "encryption", "sector_size")} for k, s in d.get("segments", {}).items()}
        o["keyslots"] = [{"kdf": s.get("kdf", {}).get("type"), "key_size": s.get("key_size"), "af": s.get("af", {}).get("type")} for _, s in sorted(d.get("keyslots", {}).items())]
    except ValueError:
        o["segments"] = "unread"
    return o


def tool_facts(kind, dev):
    if kind in ("ext4",):
        return colon(run("dumpe2fs", "-h", dev)[1], ("Filesystem volume name", "Filesystem UUID", "Filesystem features", "Filesystem state",
                     "Inode count", "Block count", "Reserved block count", "First block", "Block size", "Blocks per group", "Inodes per group",
                     "Inode size", "Default mount options", "Errors behavior", "Total journal size"))
    if kind == "xfs":
        fields = "blocksize dblocks agblocks agcount uuid fname sectsize inodesize logblocks features_compat features_ro_compat features_incompat"
        return {k.strip(): x.strip() for k, _, x in (line.partition("=") for line in run("xfs_db", "-r", "-c", "sb 0", "-c", f"p {fields}", dev)[1].splitlines())}
    if kind == "btrfs":
        return {w[0]: " ".join(w[1:]) for w in (line.split() for line in run("btrfs", "inspect-internal", "dump-super", dev)[1].splitlines())
                if w and w[0] in ("csum_type", "fsid", "label", "total_bytes", "sectorsize", "nodesize", "num_devices", "incompat_flags", "compat_ro_flags")}
    if kind == "f2fs":
        with open(dev, "rb") as f:
            f.seek(1024)
            b = f.read(1024)
        return {"magic": b[:4].hex(), "block_count": struct.unpack("<Q", b[36:44])[0], "segment_count": struct.unpack("<I", b[48:52])[0], "uuid": b[108:124].hex()}
    if kind == "swap":
        with open(dev, "rb") as f:
            b = f.read(4096)
        return {"version_last_page_bad": struct.unpack("<III", b[1024:1036]), "uuid": b[1036:1052].hex(), "label": b[1052:1068].hex(), "magic": b[4086:4096].decode(errors="replace")}
    if kind == "LVM2_member":
        a = run("pvs", "--devicesfile", "", "--noheadings", "--units", "b", "-o", "pv_uuid,pv_size,dev_size,pe_start,pv_pe_count,vg_name,vg_uuid,vg_extent_size", dev)[1].split()
        lv = run("lvs", "--devicesfile", "", "--noheadings", "--units", "b", "-o", "lv_name,lv_uuid,lv_size,seg_start_pe", a[5] if len(a) > 5 else "?")[1].split()
        return {"pv": a, "lvs": lv}
    if kind == "crypto_LUKS":
        return luks_facts(dev)
    if kind == "linux_raid_member":
        return colon(run("mdadm", "--examine", dev)[1], ("Magic", "Version", "Array UUID", "UUID", "Name", "Raid Level", "Raid Devices", "Total Devices",
                     "Avail Dev Size", "Array Size", "Used Dev Size", "Data Offset", "Super Offset", "Device Role", "Bad Block Log"))
    if kind == "vfat":
        return fat_facts(dev)
    return {}


def probe(shape, dev):
    kind = SHAPES[shape][0]
    size = int(run("blockdev", "--getsize64", dev)[1] or 0)
    with open(dev, "rb") as f:
        head = f.read(4 << 20)
        f.seek(size - (1 << 20))
        tail = f.read(1 << 20)
    b = head[:512]
    raw = {"size": size, "sector0": b.hex(), "gpt_head": head[512:520] == b"EFI PART", "gpt_tail": tail[-512:-504] == b"EFI PART",
           "mbr_types": [b[446 + 16 * i + 4] for i in range(4)] if b[510:] == b"\x55\xaa" else None,
           "head_zero": not any(head[512:]), "tail_zero": not any(tail)}
    rc, out, _ = run("blkid", "-p", "-o", "export", dev)
    raw["blkid_rc"] = rc
    raw["blkid"] = {k: x for k, _, x in (line.partition("=") for line in out.splitlines()) if k in ("TYPE", "UUID", "LABEL", "PTTYPE", "VERSION")}
    return {"shape": shape, "kind": kind, "raw": raw, "facts": tool_facts(kind, dev)}


# --- judge ------------------------------------------------------------------------------

def rig():
    """cmp-rig.py, for its Verdict and its readers."""
    spec = importlib.util.spec_from_file_location("cmp_rig", os.path.join(HERE, "cmp-rig.py"))
    m = importlib.util.module_from_spec(spec)
    sys.modules["cmp_rig"] = m
    spec.loader.exec_module(m)
    return m


def disk_of(dump, name):
    for x in ((dump or {}).get("storage") or {}).get("disks") or []:
        if x.get("name") == name:
            return x
    return {}


def warnings_of(dump, name):
    """The dump's warnings that name the disk NAME (vdc, not vdcrypt)."""
    w = [x if isinstance(x, str) else json.dumps(x, sort_keys=True) for x in (dump or {}).get("warnings") or []]
    return [x for x in w if re.search(rf"(?<![\w-]){re.escape(name)}(?![\w])", x)]


def what_is_on(d):
    """A dump's disk in a few words: its table, its partitions, its content."""
    t, c = d.get("partition_table"), d.get("content")
    parts = d.get("partitions") or []
    listed = (t or {}).get("label_partitions") or d.get("label_partitions")
    tt = "no table" if not t else t.get("type", "?") + (" marked whole_disk" if t.get("whole_disk") else "")
    if t and "primary_ok" in t and not t["primary_ok"]:
        tt += " (first copy damaged)"
    code = " with its boot code" if (d.get("boot_code") or {}).get("code_b64") else ""
    return (f"{tt}{code}, {len(parts)} partitions" + (f" ({len(listed)} listed)" if listed else "")
            + f", content {(c or {}).get('type') if isinstance(c, dict) else c}")


def words(t, n=230):
    t = " ".join(str(t).split())
    return t if len(t) <= n else t[:n] + "..."


def plan_steps(plan, dev):
    """The plan's commands that write DEV itself, before the mount stage, in a few words each."""
    out = []
    for st in (plan or {}).get("stages") or []:
        if st.get("name") not in ("partition", "assemble", "format"):
            continue
        for c in st.get("commands") or []:
            a = [str(x) for x in c.get("argv") or []]
            if any(x == dev or re.search(rf"{re.escape(dev)}(?![\w])", x) for x in a):
                out.append(a)
    return out


class Side:
    """The lines of one side: held to what is expected (STRICT), or NOTEs."""

    def __init__(self, v, name, strict):
        self.v, self.name, self.strict = v, name, strict

    def check(self, cond, t):
        if self.strict:
            return self.v.check(cond, f"{self.name}: {t}")
        self.v.note(f"{self.name}: {'yes' if cond else 'NO'}: {t}")
        return cond

    def note(self, t):
        self.v.note(f"{self.name}: {t}")


def shapes_of(R, out):
    """[(SHAPE, [disk...])], as the run attached them."""
    return [(w[0], w[1:]) for w in (x.split() for x in (R.read(os.path.join(out, "shapes")) or "").splitlines()) if w]


def judge_dump(R, s, dump, shapes):
    for shape, disks in shapes:
        kind = SHAPES[shape][0]
        for n in disks:
            d, w = disk_of(dump, n), warnings_of(dump, n)
            have = what_is_on(d)
            t, c = d.get("partition_table"), (d.get("content") or {}).get("type") if isinstance(d.get("content"), dict) else None
            if kind == "vfat":
                ok = bool(t) and t.get("whole_disk") is True and c == "vfat"
            elif kind == "code":
                ok = bool((d.get("boot_code") or {}).get("code_b64")) and c is None and not d.get("partitions")
            else:
                ok = d.get("partition_table", 0) is None and c == kind and not d.get("partitions")
            s.check(ok, f"{shape} {n}: the dump has {have}")
            if not s.strict:
                for x in w:
                    s.note(f"{shape} {n}: warns: {words(x)}")
            elif shape == "idle":
                s.check(len(w) == 2 and all(any(re.search(r, x) for x in w) for r in IDLE_WARNS),
                        f"{shape} {n}: {len(w)} warnings, that the older GPT lists a partition and that a restore makes it anew, empty"
                        + "".join(f"\n       {words(x)}" for x in w))
            else:
                s.check(not w, f"{shape} {n}: no warning names it" + "".join(f"\n       {words(x)}" for x in w))


def judge_refusal(R, s, d, plan, shapes):
    """A side whose plan refused: what it says, and that nothing was written."""
    probs = [f"{p.get('code')} {p.get('text')}" for p in (plan or {}).get("problems") or []]
    said = set()
    for shape, disks in shapes:
        want = SHAPES[shape][1]
        hit = [p for p in probs if want and re.search(want, p) and (("unsupported" not in want) or shape == "pv" or any(re.search(rf"\b{n}\b", p) for n in disks))]
        for p in hit:
            said.add(p)
            s.note(f"{shape} ({' '.join(disks)}): refused, as the design has it: {words(p)}")
        if want and not hit:
            s.note(f"{shape} ({' '.join(disks)}): NOT refused as the design has it ({want})")
        if not want:
            near = [p for p in probs if any(re.search(rf"\b{n}\b", p) for n in disks) or f"wd-{shape}" in p]
            said.update(near)
            s.note(f"{shape} ({' '.join(disks)}): " + (f"refused: {words(near[0])}" if near else "no problem names it"))
    for p in probs:
        if p not in said:
            s.note(f"another problem: {words(p)}")
    for n in (plan or {}).get("notes") or []:
        if re.search(r"no swap|swap on the disk", str(n.get("text"))):
            s.note(f"plan's note: {words(n.get('text'))}")
    rc = R.rc_of(os.path.join(d, "try.rc"))
    s.v.check(rc not in (None, 0), f"{s.name}: load --only partition --commit refused too: exit {rc}")
    same = R.edges_same(d, 1)
    s.v.check(same is True, f"{s.name}: the targets' first and last MiB as they were" + ("" if same is not None else " (no edges record)"))


def judge_plan(R, s, src, plan, shapes):
    for shape, disks in shapes:
        kind = SHAPES[shape][0]
        for n in disks:
            steps = plan_steps(plan, f"/dev/{n}")
            table = [a for a in steps if a[0] in ("sfdisk", "sgdisk", "parted")]
            made = [" ".join(a) for a in steps if a[0] not in ("wipefs", "dd", "sfdisk", "blockdev", "partprobe", "udevadm", "partx")
                    and not (a[0] == "sh" and "dd if=/dev/zero" in a[-1])]
            s.check(not table, f"{shape} {n}: the plan makes no table on it; it runs: " + ("; ".join(words(x, 200) for x in made[:4]) or "nothing but the wipe"))
            if kind == "vfat":
                facts = ((src or {}).get(n) or {}).get("facts") or {}
                mk = next((a for a in steps if a[0] == "mkfs.fat"), [])
                kib = mk[-1] if mk and mk[-1].isdigit() else None
                s.check("-I" in mk, f"{shape} {n}: mkfs.fat -I, of {kib or 'no'} KiB, for the source's {facts.get('total_sectors')} sectors"
                        + (f", -b {mk[mk.index('-b') + 1]}" if "-b" in mk else ", no -b"))


def ranges(a, b):
    """Where two hex strings of a sector differ, as "440-443, 510"."""
    x, y = bytes.fromhex(a), bytes.fromhex(b)
    at, out = [i for i in range(max(len(x), len(y))) if x[i:i + 1] != y[i:i + 1]], []
    for i in at:
        if out and out[-1][1] == i - 1:
            out[-1][1] = i
        else:
            out.append([i, i])
    return ", ".join(f"{p}-{q}" if p != q else str(p) for p, q in out)


def judge_probe(R, s, src, dst, shapes, grown, plus):
    for shape, disks in shapes:
        kind = SHAPES[shape][0]
        for n in disks:
            a, b = (src or {}).get(n), (dst or {}).get(n)
            if not a or not b:
                s.check(False, f"{shape} {n}: no probe of the {'source' if not a else 'restored disk'}")
                continue
            x, y, fa, fb = a["raw"], b["raw"], dict(a["facts"]), dict(b["facts"])
            want = x["size"] + (plus if n in grown else 0)
            s.check(y["size"] == want, f"{shape} {n}: {y['size']} bytes" + (f", {plus} more than the source" if n in grown else ""))
            s.check(not y["gpt_head"] and not y["gpt_tail"], f"{shape} {n}: no copy of a GPT on it (the source: first {'there' if x['gpt_head'] else 'gone'}, last {'there' if x['gpt_tail'] else 'gone'})")
            # (FIX without 5a05cd20a has no mkfs.fat -b, so a backup boot sector elsewhere than
            # at 6, which the first sector's bytes 50 and 51 say, is that commit's too.)
            nobb = s.name.startswith("fixnobb") and fa.get("fat32")
            if kind in ("vfat", "code"):
                where = ranges(x["sector0"], y["sector0"])
                line = f"{shape} {n}: its first sector is the source's" + (f"; differs at bytes {where}" if where else "")
                if nobb and where in ("50", "50-51"):
                    s.note(f"without 5a05cd20a: {line}")
                else:
                    s.check(not where, line)
            if kind == "code":
                s.check(y["head_zero"] and y["tail_zero"], f"{shape} {n}: the rest of its first 4 MiB and its last 1 MiB zero")
            for k in ("TYPE", "UUID", "LABEL"):
                if x["blkid"].get(k) != y["blkid"].get(k):
                    s.check(False, f"{shape} {n}: blkid's {k} {y['blkid'].get(k)}, the source's {x['blkid'].get(k)}")
            if fa.get("fat32"):
                back = ("backup_440_509", "backup_differs_at", "fsck_rc", "fsck_says", "backup_sector")
                what = (f"{shape} {n}: the backup boot sector is at {fb.get('backup_sector')} (the source: {fa.get('backup_sector')}); its bytes 440 to 509 "
                        f"{'the source' + chr(39) + 's' if fa.get(back[0]) == fb.get(back[0]) else 'NOT the source' + chr(39) + 's'}: {str(fb.get(back[0]))[:12]}..., the source {str(fa.get(back[0]))[:12]}...; "
                        f"differs from the first sector at {fb.get(back[1])} (the source at {fa.get(back[1])}); fsck.fat -n: exit {fb.get('fsck_rc')}, "
                        f"{words(' / '.join(fb.get('fsck_says') or []) or 'nothing to say', 160)} (the source: exit {fa.get('fsck_rc')}, {words(' / '.join(fa.get('fsck_says') or []) or 'nothing to say', 160)})")
                same = all(fa.get(k) == fb.get(k) for k in back)
                if nobb:
                    s.note(("the same: " if same else "without 5a05cd20a: ") + what)
                else:
                    s.check(same, what)
                for k in back:
                    fa.pop(k, None), fb.pop(k, None)
            diff = sorted(k for k in set(fa) | set(fb) if fa.get(k) != fb.get(k))
            s.check(not diff, f"{shape} {n}: its own tools say of it what they said of the source's ({len(fa)} fields)"
                    + "".join(f"\n       {k}: {words(fa.get(k), 120)} -> {words(fb.get(k), 120)}" for k in diff))


def judge_warnings(s, text, diffs, shapes):
    """judge.py's DIFF lines but for the warnings', where "idle" is among SHAPES: the older GPT
    its source's dump warns of is gone from the restored disk, as it should be, so one warning
    of the two is left.  Every other list of warnings must be the source's."""
    ours = [x for x in diffs if re.match(r"DIFF warnings\.\d+: ", x)]
    if not ours or not any(shape == "idle" for shape, _ in shapes):
        return diffs
    m = re.search(r"^restored dump's warnings: (.*)$", text, re.M)
    left = m.group(1) if m else ""
    s.check(re.search(IDLE_WARNS[1], left) and not re.search(IDLE_WARNS[0], left) and len(ours) == 2,
            f"idle: the restored dump warns of it once, that a restore makes it anew, empty, and of no older GPT: {words(left)}")
    return [x for x in diffs if x not in ours]


def judge_restore(R, s, out, d, shapes, grow):
    for st in R.STAGES:
        rc = R.rc_of(os.path.join(d, f"load-{st}.rc"))
        if not s.check(rc == 0, f"load --only {st} --commit exit {rc}"):
            for x in (R.read(os.path.join(d, f"load-{st}.err")) or "").splitlines()[-3:]:
                s.note(f"  {words(x)}")
            return
    use = R.read(os.path.join(d, "use.txt")) or ""
    for shape, disks in shapes:
        m = re.search(rf"^USE {shape} (.*)$", use, re.M)
        s.check(bool(m) and m.group(1) == "ok" and f"{shape}: the passphrase does NOT open it" not in use,
                f"{shape}: the restored system's own lines start it: {m.group(1) if m else 'not tried'}"
                + (" (its key file and the passphrase open it)" if shape == "luks" and m and m.group(1) == "ok" else ""))
    grown, plus = grow
    judge_probe(R, s, R.load_json(os.path.join(out, "src", "probe.json")), R.load_json(os.path.join(d, "probe.json")), shapes, grown, plus)
    rc, text = R.rc_of(os.path.join(d, "judge.rc")), R.read(os.path.join(d, "judge.txt")) or ""
    every = [x for x in text.splitlines() if x.startswith("DIFF ")]
    known = [x for x in every if any(shape in KNOWN and re.match(KNOWN[shape], x) for shape, _ in shapes)]
    for x in known:
        s.note(f"judge.py, as mdadm has it: {words(x, 200)}")
    if s.name.startswith("fixnobb"):
        back = [x for x in every if re.match(r"DIFF storage\.disks\.\d+\.(partitions\.0\.)?content\.backup_boot_sector: ", x)]
        for x in back:
            s.note(f"judge.py, without 5a05cd20a: {words(x, 200)}")
        known += back
    diffs = judge_warnings(s, text, [x for x in every if x not in known], shapes)
    s.check(rc == 0 or rc == 1 and every and not diffs, f"judge.py src dst{' --grow' if plus else ''} exit {rc}, {len(diffs)} DIFF lines"
            + (f" but {len(every) - len(diffs)} that are as they should be" if len(diffs) < len(every) else "") + "".join(f"\n       {words(x, 200)}" for x in diffs[:12]))
    for what, name in (("fsmeta.py compare", "fsmeta"), ("judge.py fs", "fsjudge")):
        rc = R.rc_of(os.path.join(d, f"{name}.rc"))
        txt = [x for x in (R.read(os.path.join(d, f"{name}.txt")) or "").splitlines() if x.strip()]
        # (compare has what the boot stage writes by design; judge.py fs leaves that out.)
        line = f"{what} exit {rc}: {words(txt[-1] if txt else 'nothing', 160)}"
        if name == "fsjudge":
            s.check(rc == 0, line + "".join(f"\n       {words(x, 200)}" for x in txt if x.startswith("DIFF"))[:2000])
        else:
            s.note(line)
    wd = [x for x in (R.read(os.path.join(d, "fsmeta.txt")) or "").splitlines() if "srv/wd-" in x]
    s.check(not wd, f"fsmeta.py compare: nothing under /srv/wd-* differs" + "".join(f"\n       {words(x, 200)}" for x in wd[:8]))


def judge_plan_only(R, v, out, sides, shape, disks):
    text = SHAPES[shape][2]
    same, ok = "same" in text.split(), "ok" in text.split()
    refused = re.search(r"refused(?::(.*))?$", text)
    warns = re.search(r"warns:(.*)$", text)
    dumps = {x: R.load_json(os.path.join(out, "src", f"{shape}-{x}.json")) for x in sides}
    for x in sides:
        s = Side(v, f"{shape}: {x}", x != "base")
        rc = R.rc_of(os.path.join(out, "src", f"{shape}-{x}.rc"))
        if not v.check(rc == 0 and isinstance(dumps[x], dict), f"{shape}: {x}: dump exit {rc}"):
            continue
        d = os.path.join(out, x)
        plan, prc = R.load_json(os.path.join(d, f"{shape}-plan.json")), R.rc_of(os.path.join(d, f"{shape}-plan.rc"))
        probs = [f"{p.get('code')} {p.get('text')}" for p in (plan or {}).get("problems") or []]
        for n in disks:
            s.note(f"{n}: the dump has {what_is_on(disk_of(dumps[x], n))}")
            for w in warnings_of(dumps[x], n):
                s.note(f"{n}: warns: {words(w, 700)}")
        s.note(f"plan exit {prc}: " + ("; ".join(words(p, 400) for p in probs) or "no problem"))
        if prc not in (0, None):
            t, e = R.rc_of(os.path.join(d, f"{shape}-try.rc")), [R.read(os.path.join(d, f"{shape}-edges-{k}.txt")) for k in (0, 1)]
            v.check(t not in (None, 0) and e[0] and e[0] == e[1], f"{shape}: {x}: the partition stage refused too (exit {t}), the targets' first and last MiB as they were")
        if x == "base":
            continue
        if same and isinstance(dumps.get("base"), dict):
            n = disks[0]
            a, b = R.flat(disk_of(dumps["base"], n)), R.flat(disk_of(dumps[x], n))
            diff = sorted(k for k in set(a) | set(b) if a.get(k, "<absent>") != b.get(k, "<absent>"))
            s.check(not diff, f"{n}: the dump has of it what BASE's has ({len(a)} fields)" + "".join(f"\n       {k}: {words(a.get(k))} -> {words(b.get(k))}" for k in diff[:8]))
            base = R.load_json(os.path.join(out, "base", f"{shape}-plan.json"))
            pb = [f"{p.get('code')} {p.get('text')}" for p in (base or {}).get("problems") or []]
            s.check(pb == probs, "the plan's problems are BASE's")
        if refused:
            s.check(prc == 4 and (not refused.group(1) or any(refused.group(1) in p for p in probs)), f"the plan refuses: exit {prc}" + (f", \"{refused.group(1)}\"" if refused.group(1) else ""))
        elif ok:
            s.check(prc == 0, f"the plan is ok: exit {prc}")
        if "made" in text.split():
            judge_dump(R, s, dumps[x], [(shape, disks)])
            judge_plan(R, s, None, plan, [(shape, disks)])
            for n in disks:
                c = disk_of(dumps[x], n).get("content") or {}
                mk = [" ".join(a) for a in plan_steps(plan, f"/dev/{n}") if any(y == f"mkfs.{SHAPES[shape][0]}" for y in a)]
                ids = [str(c.get(k)) for k in ("uuid", "label")]
                s.check(len(mk) == 1 and all(c.get(k) for k in ("uuid", "label")) and all(y in mk[0] for y in ids),
                        f"{n}: one mkfs.{SHAPES[shape][0]}, with the dump's UUID and label ({', '.join(ids)})")
        if warns:
            w = warns.group(1).format(d=disks[0])
            hits = [t for t in warnings_of(dumps[x], disks[0]) if w in t]
            s.check(len(hits) == 1, f"one warning of {disks[0]} says \"{w}\"")
        # Each half stays a member, and gets nothing: the array isn't in the dump.
        if shape == "mdhalf":
            for n in disks:
                h = disk_of(dumps[x], n)
                s.check(h.get("partition_table", 0) is None and (h.get("content") or {}).get("type") == SHAPES[shape][0], f"{n}, a half: {what_is_on(h)}")
                made = [a for a in plan_steps(plan, f"/dev/{n}") if a[0].startswith("mk") or a[0] in ("mdadm", "sfdisk")]
                s.check(not made, f"{n}: the plan makes nothing on it" + "".join(f"\n       {words(' '.join(a))}" for a in made))
    if shape == "copy":
        for x in sides:
            if x != "base":
                live = disk_of(dumps[x], disks[1])
                Side(v, f"{shape}: {x}", True).check((live.get("content") or {}).get("type") == "btrfs", f"{disks[1]}, the one in use: {what_is_on(live)}")


def judge(out):
    R = rig()
    v = R.Verdict()
    case = (R.read(os.path.join(out, "case")) or "").strip()
    sides = (R.read(os.path.join(out, "sides")) or "").split()
    shapes = shapes_of(R, out)
    for h in (R.read(os.path.join(out, "harness.txt")) or "").splitlines():
        if h.strip():
            v.rig(h.strip())
    unknown = [x for x, _ in shapes if x not in SHAPES]
    if not case.startswith("wd-") or not sides or not shapes or unknown:
        v.rig(f"no case, sides or known shapes in {out} (case '{case}', sides {sides}, shapes {[x for x, _ in shapes]})")
        return v.result()
    if case == "wd-V":
        for shape, disks in shapes:
            judge_plan_only(R, v, out, sides, shape, disks)
        return v.result()
    g = (R.read(os.path.join(out, "grow")) or "").split()
    for x in sides:
        strict = x.startswith("fix")
        s, d, binary = Side(v, x, strict), os.path.join(out, x), x.removesuffix("-grow")
        dump = R.load_json(os.path.join(out, "src", f"dump-{binary}.json"))
        rc = R.rc_of(os.path.join(out, "src", f"dump-{binary}.rc"))
        if not v.check(rc == 0 and isinstance(dump, dict), f"{x}: dump of the source exit {rc}"):
            continue
        if not x.endswith("-grow"):
            judge_dump(R, s, dump, shapes)
        if not os.path.isdir(d):
            v.bad(f"{x}: no records ({d}: the run stopped before its rebuild)")
            continue
        plan, prc = R.load_json(os.path.join(d, "plan.json")), R.rc_of(os.path.join(d, "plan.rc"))
        if strict:
            probs = "; ".join(words(f"{p.get('code')} {p.get('text')}", 300) for p in (plan or {}).get("problems") or [])
            v.check(prc == 0, f"{x}: plan exit {prc}" + (f": {probs}" if probs else ""))
        else:
            v.note(f"{x}: plan exit {prc}")
        if prc != 0:
            judge_refusal(R, s, d, plan, shapes)
            continue
        judge_plan(R, s, R.load_json(os.path.join(out, "src", "probe.json")), plan, shapes)
        judge_restore(R, s, out, d, shapes, (g[1:], int(g[0])) if x.endswith("-grow") and g else ([], 0))
    return v.result()


def main(argv):
    if argv[:1] == ["corpus"] and len(argv) in (2, 3):
        corpus(argv[1], argv[2:] == ["--fat"])
        return 0
    if argv[:1] == ["probe"] and len(argv) > 1:
        print(json.dumps({x.split(":")[1].removeprefix("/dev/"): probe(*x.split(":", 1)) for x in argv[1:]}, indent=1))
        return 0
    if argv[:1] == ["judge"] and len(argv) == 2:
        lines, rc = judge(argv[1])
        print("\n".join(lines))
        return rc
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
