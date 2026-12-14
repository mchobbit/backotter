#!/usr/bin/env python3
"""deepin 25 in QEMU: the rescue stick's own backup and restore of a switched-off deepin, a
restore without the kept LUKS2 header, and the restored disks compared with the original
before their first boot (docs/design/deepin.md, "The plan: full support", 5, 12 and 14).

Usage: deepin-stick-qemu.py TEST_IMG GUEST_DIR TOOLS_DIR WORK_DIR [--parts A,B] [--plain-guest DIR]
                            [--port N] [--memory MIB] [--work-max GIB]
       deepin-stick-qemu.py compare SRC_DIR DST_DIR OUT_DIR [--anew]

TEST_IMG is a rescue image of "make-img.sh --test" (copied, never written).  GUEST_DIR is
deepin-bootstrap-qemu.sh's GUEST_OUT: the disk of an encrypted deepin, shut down cleanly
after deepin's cleanup job had run (a pending merge or cleanup makes the dump refuse), its
NVRAM, its luks-passphrase, root's id_ed25519.  Nothing in it is written: every boot is
over a qcow2 overlay.  TOOLS_DIR holds bko-holt and rustic-bko; they go over the image's
older ones (on BACKOTTER, where the stick's scripts take them from, and in
/usr/local/bin), and this checkout's bko-stick-backup, -restore, -lib, -stacks and
bko-store over the image's at each boot.  The VMs, their checks and the stick's backup run
are stick-backup-qemu.py's (its VM, stack_run and closed_checks; Q5 and Q40 are the same
for other guests), on the firmware and the graphics card bs1-qemu.py gives a deepin
(OVMF's Secure Boot build, virtio-vga).

The parts, each with its own PASS or FAIL; a part that fails stops only what needs it:

  A    bko-stick-backup of the switched-off deepin (the disk and an empty stick), its
       passphrase typed at the script's prompt (its stdin); then bko-stick-restore
       (--passphrase-file) onto a blank disk of the same size, on a machine with a fresh
       NVRAM; then that disk boots by the NVRAM entry the restore made, the passphrase
       typed on the keyboard, and is checked.
  B    the same backup, restored by hand as the stick's README.txt says (bko-holt load),
       with a layout dumped without --keep-luks-header: load makes a new LUKS2 container
       with the old one's UUID and label, opened by the passphrase given.  It must boot by
       the typed passphrase.  (The deepin token is gone, and there is one key slot.)
  C-A, C-B
       each restored disk BEFORE its first boot, against the original: both read in a
       stick booted with that disk alone, as overlays that must hold no writes afterwards,
       the disk and every layer set or opened read-only, ext4 with noload.  The raw trees
       (/, /persistent, /boot, the ESP; no overlay of deepin's is mounted) by
       compare/fsmeta.py: mode, owner, size, SHA-256, mtime and atime, every xattr
       (trusted.*, security.*, system.posix_acl_*), inode flags, device numbers (overlay
       whiteouts), hard-link groups, symlink targets, holes.  The disk: GPT, LUKS2 header,
       LVM, each filesystem's UUID, label, features and geometry, from sfdisk, cryptsetup,
       lvm, blkid and dumpe2fs; and bko-holt's two dumps by holttest1d/judge.py.
  D, C-D
       A and C-A for --plain-guest DIR, a deepin installed without encryption (the same
       kind of directory, with no luks-passphrase).  Not run without it.
  logs no passphrase of a guest in any file this run leaves.

judge.py's "fs" form isn't used on the trees: its boot-stage rules excuse what load
rewrites elsewhere (/boot/grub, the initrds, the ESP), and on deepin load rewrites none of
it.  What a comparison doesn't call unexpected is in four classes, each counted in the
summary and listed in full:

  accepted  hard-linked symlinks that come back as separate symlinks (docs/design/
            bazzite.md), with their targets and metadata
  limit     hard-linked devices, FIFOs and sockets (overlayfs's whiteouts) that come back
            separate, and sockets, which no archiver restores: judge.py's rules for other
            systems, for the user to accept for deepin.  In C-B, the new key slot's KDF:
            the source's one slot is named by deepin's token, so load doesn't copy its
            pbkdf2 and takes cryptsetup's default, benchmarked (argon2id)
  design    load's own log, /persistent/var/log/bko-holt; and, in C-B, the parts of the
            LUKS2 header that a new container can't have (salts, digests, the
            token)
  noted     fields of a filesystem that aren't its identity, features or geometry

In WORK_DIR: results.txt (every check), summary.txt (the verdicts and the comparisons, for
a person), cmp-A/, cmp-B/ (fs-differences.tsv and disk-differences.tsv in full, judge.txt),
rec-*/ (each disk's fsmeta record, facts and dump), *.out and the consoles' logs.  A PASS
of everything deletes the disk images; a failure keeps them (but a restored disk whose own
parts passed goes as soon as it is done with).

"compare" makes one comparison again from two rec-* directories.

Run it on a KVM host, from a copy of this checkout, by its absolute path:

  W=/bkoscratch/deepin-rehearse/stick1
  WEAR_TAG=deepin:stick ~/backotter-work/cmp-run.sh --reserve-ssd 60 11 \\
      python3 ~/backotter-work/deepin-wt/testvm/realworld/deepin-stick-qemu.py \\
      IMG /bkoscratch/deepin-rehearse/guest/deepin25 ~/backotter-work/deepin-tools "$W" --work-max 58

The SSD's 60 GiB: the repository (6.4 GiB in bs1-qemu.py's runs), two restored disks (18
GiB each; the first is freed before the second when its parts pass, some 30 GiB then), the
stick's copy and overlays.  11 GiB of memory: the VM's 8 (fsmeta holds the whole record) and QEMU's own;
the comparison, some 4 GiB, runs while no VM does.  Estimated 75 to 100 minutes; --plain-
guest adds some 50.  WORK_DIR must be new (or empty).
"""

from __future__ import annotations

import argparse
import contextlib
import glob
import hashlib
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(HERE)
FSMETA = os.path.join(TESTVM, "compare", "fsmeta.py")
JUDGE = os.path.join(TESTVM, "holttest1d", "judge.py")
TYPE_LUKS = os.path.join(TESTVM, "omarchy", "type-luks-passphrase.py")
SECBOOT_CODE = "OVMF_CODE_4M.secboot.fd"
# When the passphrase is typed, in seconds after power-on (deepin-bootstrap-qemu.sh's);
# the typing stops once SSH answers.
TYPE_AT = (20, 30, 40, 55, 70, 90, 120, 160, 200)
# The one disk of every VM here: stick-backup-qemu.py's serial for a guest's first disk.
DISK = "/dev/nvme0n1"
KEY = "/run/sbk-keys/luks-passphrase"
STAGE = "/run/dsq"          # this script's directory on the stick (RAM)
ALT = "/mnt/bko-src"        # source open's altroot, where the stick's scripts have it
DEPLOYS = "ostree/deploy/deepin/deploy"
STATUS_LIST = "persistent/ostree/data/status.list"
PARTS = ("A", "B")


def load_module(name: str, path: str):
    import importlib.util
    spec = importlib.util.spec_from_file_location(name, path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


# ---- On the stick, as root: one disk, read-only ------------------------------------------
#
# "record" runs there from /run/dsq, beside fsmeta.py alone.

def out_of(*cmd: str, ok: tuple[int, ...] = (0,)) -> str:
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode not in ok:
        raise RuntimeError(f"{' '.join(cmd)}: exit {r.returncode}: {(r.stderr or r.stdout).strip()[-600:]}")
    return r.stdout


BLKID_KEYS = ("TYPE", "UUID", "UUID_SUB", "LABEL", "VERSION", "SEC_TYPE", "BLOCK_SIZE")


def parse_blkid(text: str) -> dict[str, str]:
    """blkid -p -o export's lines, what names the content (not PART_ENTRY_*, the GPT's,
    which sfdisk gives)."""
    kv = dict(ln.split("=", 1) for ln in text.splitlines() if "=" in ln)
    return {k: kv[k] for k in BLKID_KEYS if k in kv}


def parse_dumpe2fs(text: str) -> dict[str, str]:
    """dumpe2fs -h's "Key:   value" lines; the features sorted (their order is the bits')."""
    d = {}
    for ln in text.splitlines():
        m = re.match(r"^([A-Z][^:]*):\s*(.*?)\s*$", ln)
        if m:
            k, v = m.groups()
            d[k] = " ".join(sorted(v.split())) if k in ("Filesystem features", "Journal features") else v
    return d


def parse_fat(sector: bytes) -> dict:
    """The geometry in a FAT32 boot sector (its UUID and label are blkid's)."""
    le = lambda at, n: int.from_bytes(sector[at:at + n], "little")  # noqa: E731
    return {"bytes_per_sector": le(11, 2), "sectors_per_cluster": le(13, 1), "reserved_sectors": le(14, 2), "fats": le(16, 1),
            "total_sectors": le(32, 4) or le(19, 2), "sectors_per_fat": le(36, 4) or le(22, 2),
            "oem": sector[3:11].decode("latin-1").rstrip(), "hidden_sectors": le(28, 4)}


def gpt_facts(text: str) -> dict:
    """sfdisk -J's table, its partitions by number, less the device names."""
    t = json.loads(text)["partitiontable"]
    parts = {}
    for p in t.pop("partitions", []):
        n = re.search(r"(\d+)$", p["node"]).group(1)
        parts[n] = {k: v for k, v in p.items() if k != "node"}
    t.pop("device", None)
    return {**t, "partitions": parts}


def fstab_mounts(text: str) -> list[tuple[str, str]]:
    """(SPEC, TARGET) of the filesystems a deepin's raw fstab mounts below /, parents first
    (noauto ones too: the ESP is one); no binds, no swap."""
    out = []
    for ln in text.splitlines():
        f = ln.split()
        if len(f) < 4 or f[0].startswith("#"):
            continue
        spec, target, fstype, opts = f[:4]
        if target == "/" or not target.startswith("/") or fstype in ("swap", "none", "tmpfs", "proc", "sysfs") or "bind" in opts.split(","):
            continue
        out.append((spec, target))
    return sorted(out, key=lambda m: m[1])


def lvm_config(vgs: list[str]) -> str:
    """bko-holt source open's (holt/src/source/open.rs): nothing written, no LV writable."""
    ro = f" read_only_volume_list=[ {', '.join(json.dumps(v) for v in vgs)} ]" if vgs else ""
    return ('devices { use_devicesfile=0 scan_lvs=0 hints="none" } '
            "global { metadata_read_only=1 use_lvmlockd=0 use_lvmpolld=0 event_activation=0 } "
            f"backup {{ backup=0 archive=0 }} activation {{ monitoring=0{ro} }}")


LVM_REPORTS = {
    "vg": ("vgs", "vg_name,vg_uuid,vg_size,vg_extent_size,vg_extent_count,vg_free_count,vg_tags,vg_fmt"),
    "pv": ("pvs", "vg_name,pv_uuid,pv_size,dev_size,pe_start,pv_pe_count,pv_tags,pv_mda_count"),
    "lv": ("lvs", "vg_name,lv_name,lv_uuid,lv_size,lv_layout,lv_permissions,lv_tags,seg_start_pe,seg_size_pe,segtype,seg_pe_ranges"),
}


class Opened:
    """DISK's layers, opened read-only and noted to be closed again, last first."""

    def __init__(self, disk: str, key: str | None, mnt: str):
        self.disk, self.key, self.mnt = disk, key, mnt
        self.undo: list[list[str]] = []
        self.facts: dict = {"luks": {}, "lvm": {}, "fs": {}}
        self.devs: dict[str, str] = {}      # p1, lv:Roota, ...: its device

    def lvm(self, cmd: str, *args: str, vgs: list[str] | None = None) -> str:
        return out_of(cmd, "--devicesfile", "", "--config", lvm_config(vgs or []), *args)

    def ro(self, dev: str) -> None:
        if out_of("blockdev", "--getro", dev).strip() != "1":
            raise RuntimeError(f"{dev} isn't read-only")

    def open(self) -> None:
        out_of("blockdev", "--setro", self.disk)
        self.ro(self.disk)
        table = out_of("sfdisk", "-J", self.disk)
        self.facts["gpt"] = gpt_facts(table)
        with open(self.disk, "rb") as f:
            self.facts["mbr_code_sha256"] = hashlib.sha256(f.read(440)).hexdigest()
        for p in json.loads(table)["partitiontable"]["partitions"]:
            n = "p" + re.search(r"(\d+)$", p["node"]).group(1)
            out_of("blockdev", "--setro", p["node"])
            self.ro(p["node"])
            kind = parse_blkid(out_of("blkid", "-p", "-o", "export", p["node"], ok=(0, 2))).get("TYPE")
            self.devs[n] = p["node"]
            if kind == "crypto_LUKS":
                self.luks(n, p["node"])
        self.volume_groups()
        out_of("udevadm", "settle")
        for name, dev in self.devs.items():
            self.filesystem(name, dev)

    def luks(self, name: str, dev: str) -> None:
        if not self.key:
            raise RuntimeError(f"{dev} is LUKS, and no passphrase was given")
        meta = json.loads(out_of("cryptsetup", "luksDump", "--dump-json-metadata", dev))
        size = min(int(s["offset"]) for s in meta["segments"].values())
        with open(dev, "rb") as f:
            header = f.read(size)
        self.facts["luks"][name] = {"json": meta, "header_bytes": size, "header_sha256": hashlib.sha256(header).hexdigest()}
        out_of("cryptsetup", "open", "--readonly", "--key-file", self.key, dev, f"dsq{name}")
        self.undo.append(["cryptsetup", "close", f"dsq{name}"])
        self.ro(f"/dev/mapper/dsq{name}")

    def volume_groups(self) -> None:
        def rows(kind: str) -> list[dict]:
            cmd, fields = LVM_REPORTS[kind]
            rep = json.loads(self.lvm(cmd, "--reportformat", "json", "--units", "b", "--nosuffix", "-o", fields))
            return rep["report"][0][kind if kind != "lv" else next(k for k in ("lv", "seg") if k in rep["report"][0])]
        groups = rows("vg")
        names = [g["vg_name"] for g in groups]
        if not names:
            return
        # (seg_pe_ranges names the PV's device: ours for both disks, so it compares.)
        self.facts["lvm"] = {"vg": {g["vg_name"]: g for g in groups}, "pv": {p["pv_uuid"]: p for p in rows("pv")},
                             "lv": {f"{v['lv_name']}@{v['seg_start_pe']}": v for v in rows("lv")}}
        for vg in names:
            self.undo.append(["vgchange", "--devicesfile", "", "--config", lvm_config([]), "-an", vg])
            self.lvm("vgchange", "-ay", "--ignoremonitoring", "--poll", "n", vg, vgs=names)
        for ln in self.lvm("lvs", "--noheadings", "--separator", "\t", "-o", "lv_name,lv_dm_path").splitlines():
            lv, dev = ln.split("\t")
            self.ro(dev.strip())
            self.devs[f"lv:{lv.strip()}"] = dev.strip()

    def filesystem(self, name: str, dev: str) -> None:
        b = parse_blkid(out_of("blkid", "-p", "-o", "export", dev, ok=(0, 2)))
        f: dict = {"blkid": b, "size_bytes": int(out_of("blockdev", "--getsize64", dev))}
        if str(b.get("TYPE", "")).startswith("ext"):
            f["ext"] = parse_dumpe2fs(out_of("dumpe2fs", "-h", dev))
        elif b.get("TYPE") == "vfat":
            with open(dev, "rb") as d:
                f["fat"] = parse_fat(d.read(512))
        self.facts["fs"][name] = f

    def mount(self, dev: str, at: str, fstype: str) -> None:
        opts = "ro,noatime,noload" if fstype.startswith("ext") else "ro,noatime"
        out_of("mount", "-t", fstype, "-o", opts, dev, at)
        self.undo.append(["umount", at])

    def tree(self) -> None:
        """The installed system's raw tree at MNT: Roota (told by its deployments and its
        fstab), then what its fstab mounts, each from this disk."""
        fs = self.facts["fs"]
        os.makedirs(self.mnt, exist_ok=True)
        root = None
        for name, dev in self.devs.items():
            kind = fs[name]["blkid"].get("TYPE", "")
            if not kind.startswith("ext"):
                continue
            self.mount(dev, self.mnt, kind)
            if os.path.isdir(f"{self.mnt}/{DEPLOYS}") and os.path.isfile(f"{self.mnt}/etc/fstab"):
                root = name
                break
            out_of(*self.undo.pop())
        if root is None:
            raise RuntimeError("no filesystem of the disk is a deepin's root (its deployments and /etc/fstab)")
        mounts = {"/": root}
        with open(f"{self.mnt}/etc/fstab") as f:
            wanted = fstab_mounts(f.read())
        for spec, target in wanted:
            tag, _, val = spec.partition("=")
            have = [n for n in self.devs if tag in ("UUID", "LABEL") and fs[n]["blkid"].get(tag) == val.strip('"')]
            if len(have) != 1:
                raise RuntimeError(f"fstab: {target} ({spec}) is on {len(have)} filesystems of the disk")
            self.mount(self.devs[have[0]], self.mnt + target, fs[have[0]]["blkid"]["TYPE"])
            mounts[target] = have[0]
        for t in ("/persistent", "/boot", "/boot/efi"):
            if t not in mounts:
                raise RuntimeError(f"fstab mounts no {t}")
        self.facts["mounts"] = mounts
        with open(f"{self.mnt}/{STATUS_LIST}") as f:
            self.facts["status_list"] = f.read().split()

    def close(self) -> list[str]:
        bad = []
        while self.undo:
            c = self.undo.pop()
            r = subprocess.run(c, capture_output=True, text=True)
            if r.returncode != 0:
                bad.append(f"{' '.join(c)}: {r.stderr.strip()[-300:]}")
        return bad


def holt_dump(disk: str, key: str | None, out: str) -> None:
    """bko-holt's own view of DISK: source open, its dump chrooted there as the stick's
    scripts run it (bko-stick-lib's chroot_dump) but without --keep-luks-header, source
    close.  OUT/dump.json is the dump; OUT/layout.json the same with the root directory's
    own metadata (bko-store system-json), as a backup's layout has it."""
    keys = ["--key-file", f"luks-passphrase={key}"] if key else []
    with open(f"{out}/source-open.json", "w") as f:
        rc = subprocess.run(["bko-holt", "source", "open", "--disk", disk, *keys, "--altroot", ALT, "--json"], stdout=f).returncode
    if rc != 0:
        raise RuntimeError(f"bko-holt source open: exit {rc} (source-open.json)")
    bound: list[str] = []
    try:
        for b in ("dev", "proc", "sys", "run"):
            out_of("mount", "--rbind", "--make-rslave", f"/{b}", f"{ALT}/{b}")
            bound.append(f"{ALT}/{b}")
        with open(f"{out}/dump.json", "w") as f, open(f"{out}/dump.err", "w") as e:
            rc = subprocess.run(["env", "-i", "PATH=/usr/sbin:/usr/bin:/sbin:/bin", "chroot", ALT, f"{STAGE}/bin/bko-holt", "dump",
                                 "--only-disk", os.path.basename(disk)], stdout=f, stderr=e).returncode
        if rc != 0:
            raise RuntimeError(f"bko-holt dump: exit {rc} (dump.err)")
        while bound:
            out_of("umount", "--recursive", bound.pop())
        out_of("/usr/local/bin/bko-store", "system-json", "--dump", f"{out}/dump.json", "--install-id", "dsq",
               "--out", f"{out}/system.json", "--root", ALT)
        out_of("/usr/local/bin/bko-store", "layout-of", f"{out}/system.json", f"{out}/layout.json")
    finally:
        for b in reversed(bound):
            subprocess.run(["umount", "--recursive", b])
        out_of("bko-holt", "source", "close", "--json")


def record(disk: str, key: str | None, out: str) -> int:
    """DISK into OUT: facts.json, meta.json.zst (or .gz), dump.json, layout.json."""
    fsmeta = load_module("fsmeta", os.path.join(os.path.dirname(os.path.abspath(__file__)), "fsmeta.py"))
    os.makedirs(out, exist_ok=True)
    o, bad = Opened(disk, key, "/mnt/dsq"), []
    try:
        o.open()
        o.tree()
        t = time.monotonic()
        entries = fsmeta.record("/mnt/dsq")
        fsmeta.write_record(entries, f"{out}/meta.json.{'zst' if shutil.which('zstd') else 'gz'}")
        print(f"record: {len(entries)} paths in {time.monotonic() - t:.0f} s")
        with open(f"{out}/facts.json", "w") as f:
            json.dump(o.facts, f, indent=1, sort_keys=True)
    finally:
        bad = o.close()
        for b in bad:
            print(f"record: not closed: {b}")
    if bad:
        return 1
    print("recorded=0")
    holt_dump(disk, key, out)
    print("dumped=0")
    return 0


# ---- The comparison of two records --------------------------------------------------------

HARDLINKED_SYMLINK = "a hard-linked symlink that came back as a separate symlink (docs/design/bazzite.md)"
HARDLINKED_SPECIAL = "a hard-linked device, FIFO or socket (an overlay whiteout) that came back separate (judge.py's rule for other systems)"
SOCKET = "a socket, which no archiver restores: what listens on it makes it (judge.py's rule for other systems)"
LOAD_LOG = "load's own log of the restore, /persistent/var/log/bko-holt"
ANEW = "a new LUKS2 container's own: what only the kept header could bring back"
VOLATILE = "use and times of a filesystem, which every mount moves"


def fs_class(kind: str, path: str, before: dict, after: dict) -> tuple[str, str]:
    """(CLASS, why) of one fsmeta difference; ("UNEXPECTED", "") for all but the known."""
    b, a = before.get(path, {}), after.get(path, {})
    if kind == "hard links" and "links" in b and "links" not in a:
        if b["type"] == "symlink":
            return "accepted", HARDLINKED_SYMLINK
        if b["type"] in ("chardev", "blockdev", "fifo", "socket"):
            return "limit", HARDLINKED_SPECIAL
    if kind == "missing" and b.get("type") == "socket":
        return "limit", SOCKET
    log = STATUS_LIST.split("/")[0] + "/var/log"
    if log + "/bko-holt" not in before:
        if kind == "extra" and (path == log + "/bko-holt" or path.startswith(log + "/bko-holt/")):
            return "design", LOAD_LOG
        if path == log and kind in ("mtime (dirs)", "atime (dirs)"):
            return "design", LOAD_LOG + ": made in its directory"
    return "UNEXPECTED", ""


def kind_value(kind: str, e: dict | None) -> str:
    """What KIND compares, of the entry E, for the full list."""
    if e is None:
        return "-"
    if kind in ("missing", "extra", "type"):
        v: object = e["type"]
    elif kind == "mode":
        v = f"{e['mode']:04o}"
    elif kind == "owner":
        v = f"{e['uid']}:{e['gid']}"
    elif kind.startswith(("mtime", "atime")):
        v = e[kind[:5]]
    elif kind == "content":
        v = f"{e['size']} {e['sha256']}"
    elif kind == "hard links":
        v = f"{len(e['links'])} names" if "links" in e else "1 name"
    elif kind == "symlink target":
        v = e.get("target")
    elif kind == "device number":
        v = ":".join(map(str, e.get("rdev") or []))
    elif kind == "inode flags":
        v = hex(e.get("flags") or 0)
    elif kind == "project ID":
        v = e.get("projid")
    elif kind in ("selinux", "capability", "acl", "user-xattr", "trusted-xattr", "other-xattr"):
        v = json.dumps(e["xattrs"], sort_keys=True)
    else:       # holes, allocation
        v = f"holes={e.get('holes')} blocks={e.get('blocks')}"
    return str(v)


def flat(v, at: str = "") -> dict[str, object]:
    """A document's leaves by their path ("gpt.partitions.1.size"); an empty list or dict
    is a leaf."""
    if isinstance(v, (dict, list)) and v:
        out: dict[str, object] = {}
        for k, x in (v.items() if isinstance(v, dict) else enumerate(v)):
            out |= flat(x, f"{at}.{k}" if at else str(k))
        return out
    return {at: v}


# ext4's superblock fields (dumpe2fs's names) that are the filesystem's identity, features
# and geometry: these must be the source's.
EXT_HELD = ("Filesystem UUID", "Filesystem volume name", "Filesystem features", "Filesystem flags", "Default mount options",
            "Filesystem magic number", "Filesystem revision #", "Errors behavior", "Filesystem OS type", "Inode count", "Block count",
            "Reserved block count", "First block", "Block size", "Fragment size", "Group descriptor size", "Reserved GDT blocks",
            "Blocks per group", "Inodes per group", "Flex block group size", "Inode size", "Required extra isize",
            "Desired extra isize", "Default directory hash", "Directory Hash Seed", "Checksum type", "Reserved blocks uid",
            "Reserved blocks gid", "Total journal size")
EXT_VOLATILE = ("Last mounted on", "Filesystem state", "Overhead clusters", "Free blocks", "Free inodes", "Filesystem created",
                "Last mount time", "Last write time", "Mount count", "Last checked", "Lifetime writes", "Checksum",
                "Journal sequence", "Journal start", "Journal checksum", "First orphan inode", "Next check after")
# In a container made anew (C-B), what the kept header alone could keep.
ANEW_FACTS = re.compile(r"^luks\.p\d+\.(header_sha256$|json\.(tokens(\.|$)|digests\.\d+\.(salt|digest|iterations)$|"
                        r"keyslots\.\d+\.kdf\.salt$))")
ANEW_JUDGE = re.compile(r"^storage\.disks\.\d+\.partitions\.\d+\.content\.(tokens(\.|:|$)|sequence_id$)")
# The new key slot's KDF isn't the source's, though load copies a passphrase slot's: it
# takes a slot that a token names for a machine key's (load/commands.rs,
# luks_passphrase_keyslot), and deepin's usec-full-crypt token names its passphrase's.
KDF = ("the new key slot's KDF: cryptsetup's default, benchmarked, not the source's (its one slot is named by deepin's token, "
       "so load doesn't take its cost for a passphrase's)")
KDF_FACTS = re.compile(r"^luks\.p\d+\.json\.keyslots\.\d+\.kdf\.(type|hash|iterations|time|memory|cpus)$")
KDF_JUDGE = re.compile(r"^storage\.disks\.\d+\.partitions\.\d+\.content\.keyslots\.\d+\.kdf(_(hash|iterations|time|memory|cpus))?$")


def facts_class(key: str, anew: bool) -> tuple[str, str]:
    """(CLASS, why) of one field of facts.json that differs."""
    if anew and ANEW_FACTS.match(key):
        return "design", ANEW
    if anew and KDF_FACTS.match(key):
        return "limit", KDF
    m = re.match(r"^fs\.(.+?)\.ext\.(.+)$", key)
    if m:
        if m.group(2) in EXT_VOLATILE:
            return "volatile", VOLATILE
        return ("UNEXPECTED", "") if m.group(2) in EXT_HELD else ("noted", "not the filesystem's identity, features or geometry")
    if key == "mbr_code_sha256" or key.endswith((".fat.oem", ".fat.hidden_sectors")):
        return "noted", "not used by a UEFI boot"
    return "UNEXPECTED", ""


def judge_lines(text: str, anew: bool) -> dict[str, list[str]]:
    """judge.py's DIFF lines by class: UNEXPECTED, and a new container's limit and design."""
    out: dict[str, list[str]] = {"UNEXPECTED": [], "limit": [], "design": []}
    for ln in text.splitlines():
        m = re.match(r"^DIFF (.+?): ", ln)
        if m or ln.startswith("DIFF "):
            k = m.group(1) if m else ""
            out["design" if anew and ANEW_JUDGE.match(k) else "limit" if anew and KDF_JUDGE.match(k) else "UNEXPECTED"].append(ln[5:])
    return out


def mount_of(path: str) -> str:
    for m in ("persistent", "boot/efi", "boot"):
        if path == m or path.startswith(m + "/"):
            return "/" + m
    return "/"


def one_of(d: str, pattern: str) -> str:
    g = glob.glob(os.path.join(d, pattern))
    if len(g) != 1:
        raise RuntimeError(f"want one {pattern} in {d}, found {len(g)}")
    return g[0]


def compare(src: str, dst: str, out: str, anew: bool) -> int:
    """The two rec-* directories' differences into OUT; exit 0 when none is unexpected."""
    os.makedirs(out, exist_ok=True)
    fsmeta = load_module("fsmeta", FSMETA)
    before, after = (fsmeta.load_record(one_of(d, "meta.json.*")) for d in (src, dst))
    counts: dict[tuple[str, str, str], list[str]] = {}
    with open(f"{out}/fs-differences.tsv", "w", errors="surrogateescape") as f:
        f.write("class\tkind\tpath\tsource\trestored\n")
        for kind, paths in fsmeta.differences(before, after).items():
            for p in paths:
                cls, why = fs_class(kind, p, before, after)
                counts.setdefault((cls, kind, why), []).append(p)
                f.write("\t".join((cls, kind, json.dumps("/" + p if p != "." else "/"), kind_value(kind, before.get(p)),
                                   kind_value(kind, after.get(p)))) + "\n")
    with open(f"{src}/facts.json") as f, open(f"{dst}/facts.json") as g:
        fb, fa = flat(json.load(f)), flat(json.load(g))
    disk: dict[tuple[str, str], list[str]] = {}
    with open(f"{out}/disk-differences.tsv", "w") as f:
        f.write("class\tfield\tsource\trestored\n")
        for k in sorted(set(fb) | set(fa)):
            b, a = fb.get(k, "<absent>"), fa.get(k, "<absent>")
            if b != a:
                cls, why = facts_class(k, anew)
                disk.setdefault((cls, why), []).append(f"{k}: {b} -> {a}")
                f.write(f"{cls}\t{k}\t{b}\t{a}\n")
    r = subprocess.run([sys.executable, JUDGE, f"{src}/dump.json", f"{dst}/dump.json"], capture_output=True, text=True)
    with open(f"{out}/judge.txt", "w") as f:
        f.write(r.stdout + r.stderr)
    judged = re.search(r"^(\d+) differences, .* fields$", r.stdout, re.M)
    lines_of = judge_lines(r.stdout, anew)
    real = lines_of["UNEXPECTED"]

    cov = fsmeta.coverage(before)
    per: dict[str, int] = {}
    whiteouts = opaque = 0
    for p, e in before.items():
        per[mount_of(p)] = per.get(mount_of(p), 0) + 1
        whiteouts += e["type"] == "chardev" and e.get("rdev") == [0, 0]
        opaque += any(n.endswith("overlay.opaque") for n in e["xattrs"])
    lines = [f"Files: {len(before)} paths of the original, {len(after)} restored ("
             + ", ".join(f"{m} {n}" for m, n in sorted(per.items())) + ")",
             "  in the original: " + ", ".join(f"{n} {k}" for k, n in sorted(cov.items()))
             + f", {whiteouts} overlay whiteouts, {opaque} opaque directories"]
    if not counts:
        lines.append("  no difference")
    for (cls, kind, why), paths in sorted(counts.items(), key=lambda c: (c[0][0] != "UNEXPECTED", c[0])):
        lines.append(f"  {cls}: {kind}: {len(paths)}" + (f" ({why})" if why else "")
                     + (": " + ", ".join(json.dumps("/" + p) for p in paths[:5]) + (" ..." if len(paths) > 5 else "")))
    lines.append(f"Disk (GPT, LUKS2, LVM, filesystems): {len(set(fb) | set(fa))} fields")
    if not disk:
        lines.append("  no difference")
    for (cls, why), xs in sorted(disk.items(), key=lambda c: (c[0][0] != "UNEXPECTED", c[0])):
        lines.append(f"  {cls}: {len(xs)}" + (f" ({why})" if why else ""))
        if cls != "volatile":
            lines += [f"    {x[:230]}" for x in xs[:40]] + ([f"    ... {len(xs) - 40} more"] if len(xs) > 40 else [])
    lines.append(f"bko-holt's dumps by judge.py: {judged.group(0) if judged else f'NO VERDICT (exit {r.returncode})'}")
    lines += [f"  {cls}: {x[:230]}" for cls, xs in lines_of.items() for x in xs]
    bad = (sum(len(v) for k, v in counts.items() if k[0] == "UNEXPECTED"), sum(len(v) for k, v in disk.items() if k[0] == "UNEXPECTED"),
           len(real) if judged else -1)
    # A record of nothing, or of the wrong tree, mustn't pass.
    whole = STATUS_LIST in before and STATUS_LIST in after and {"/", "/persistent", "/boot", "/boot/efi"} <= set(per)
    if not whole:
        lines.append("  UNEXPECTED: a record without /persistent's deployments, /boot or the ESP")
    ok = whole and bad == (0, 0, 0)
    lines.append(f"Unexpected: {bad[0]} in the files, {bad[1]} of the disk, {bad[2] if judged else '?'} between the dumps: "
                 + ("none" if ok else "NOT THE SAME"))
    with open(f"{out}/summary.txt", "w") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 0 if ok else 1


# ---- The run ----------------------------------------------------------------------------

sbq = None          # stick-backup-qemu.py, loaded by main (not on the stick, nor by compare)


def machine_args(monitor: str | None) -> list[str]:
    """What a deepin's VM has beside stick-backup-qemu.py's: the Secure Boot build's SMM and
    secure flash (main sets its code), as deepin-bootstrap-qemu.sh installed it, its
    virtio-vga (another card and dde-daemon rewrites grub.cfg), a monitor for the typing."""
    return ["-machine", "smm=on", "-global", "driver=cfi.pflash01,property=secure,value=on", "-vga", "virtio",
            *(["-monitor", f"unix:{monitor},server,nowait"] if monitor else [])]


def setup_sbq(a: argparse.Namespace) -> None:
    """stick-backup-qemu.py as this run needs it: a deepin's firmware and card in every VM,
    TOOLS_DIR's rustic-bko on the stick too, boot A on the guest's own NVRAM."""
    global sbq
    sbq = load_module("stick_backup_qemu", os.path.join(HERE, "stick-backup-qemu.py"))
    base = sbq.VM

    class DeepinVM(base):
        def __init__(self, a, name, disks, *args, monitor=None, extra=None, memory=None, **kw):
            super().__init__(a, name, disks, *args, extra=machine_args(monitor) + (extra or []), memory=memory or a.memory, **kw)

        def inject(self, scripts=True):
            super().inject(scripts)
            subprocess.run(["timeout", "120", "scp", *sbq.SSH_OPTS, "-i", self.a.key, "-P", str(self.port), self.a.rustic,
                            "backotter@127.0.0.1:/tmp/rustic-bko"], check=True, capture_output=True)
            self.root("install -m 755 /tmp/rustic-bko /usr/local/bin/rustic-bko && rm /tmp/rustic-bko", check=True)

    sbq.VM = DeepinVM
    sbq.CODE = SECBOOT_CODE
    sbq.boot_a_vars = guest_vars


def guest_vars(gdir: str, tag: str) -> str:
    """A copy of the guest's own NVRAM (uefi-vars.fd, the Secure Boot build's), so that the
    stick's dump sees the machine's boot entries."""
    dest = f"{tag}-vars.fd"
    shutil.copy(os.path.join(gdir, "uefi-vars.fd"), dest)
    return dest


def fresh_vars(a: argparse.Namespace, name: str) -> str:
    dest = f"{a.work}/{name}-vars.fd"
    shutil.copy(f"{sbq.OVMF}/{sbq.VARS}", dest)
    return dest


def guest_problems(gdir: str, encrypted: bool) -> list[str]:
    """What of a GUEST_DIR isn't there, or shouldn't be."""
    name = os.path.basename(os.path.abspath(gdir))
    want = [f"{name}.qcow2", "uefi-vars.fd", "id_ed25519"] + (["luks-passphrase"] if encrypted else [])
    bad = [f"{gdir} has no {f}" for f in want if not os.path.isfile(os.path.join(gdir, f))]
    p = os.path.join(gdir, "luks-passphrase")
    if not encrypted and os.path.exists(p):
        bad.append(f"{gdir} has a luks-passphrase: --plain-guest is a deepin without encryption")
    if encrypted and not bad:
        with open(p) as f:
            if not re.fullmatch(r"[a-z0-9]+", f.read().rstrip("\n")):
                bad.append(f"{p}: not lower-case letters and digits, which the typing (QEMU's sendkey) needs")
    return bad


def put_tools(raw: str, tools: dict[str, str]) -> None:
    """TOOLS (name: file) over the ones in RAW's BACKOTTER (partition 3), as
    stick-backup-qemu.py's put_holt."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    start = next(p["start"] for p in j["partitiontable"]["partitions"] if p["node"].endswith("3"))
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    for name, path in tools.items():
        subprocess.run(["mcopy", "-o", "-i", f"{raw}@@{start * 512}", path, f"::/backotter/bin/{name}"],
                       check=True, capture_output=True, env=env)


def make_stick(a: argparse.Namespace) -> None:
    sbq.log("== making the stick")
    raw = f"{a.work}/stick.raw"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
    subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
    subprocess.run([sbq.ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
    put_tools(raw, {"bko-holt": a.holt, "rustic-bko": a.rustic})
    sbq.qimg("convert", "-O", "qcow2", raw, f"{a.work}/stick-base.qcow2")
    sbq.qimg("resize", "-q", f"{a.work}/stick-base.qcow2", "40G")
    os.remove(raw)


def step_rcs(text: str) -> dict[str, int]:
    """The "NAME=N" lines a script of ours printed."""
    return {m.group(1): int(m.group(2)) for m in re.finditer(r"^([a-z]+)=(\d+)\s*$", text, re.M)}


def record_disk(a: argparse.Namespace, res, case: str, who: str, disk: str, gdir: str) -> str | None:
    """DISK (a qcow2: an overlay of it) alone in a stick's VM, recorded to rec-WHO; the
    directory when all of it is there, else None."""
    out = f"{a.work}/rec-{who}"
    os.makedirs(out, exist_ok=True)
    run = sbq.overlay(f"{a.work}/rec-{who}-disk.qcow2", disk)
    stick = sbq.overlay(f"{a.work}/rec-{who}-stick.qcow2", f"{a.work}/stick-base.qcow2")
    ok = False
    vm = sbq.VM(a, f"rec-{who}", [sbq.usb("stick", stick), sbq.bkos(0, run)], vars_file=fresh_vars(a, f"rec-{who}"))
    try:
        if not res.check(case, vm.wait_ssh(), f"{who}: the stick boots beside the disk"):
            return None
        vm.inject()
        names = sbq.put_keys(vm, gdir)
        # /run is noexec; the dump runs chrooted, where only /run comes along.
        vm.root(f"mkdir -p -m 700 {STAGE}/bin && mount -t tmpfs -o mode=700,size=64M tmpfs {STAGE}/bin && "
                f"install -m 755 /usr/local/bin/bko-holt {STAGE}/bin/", check=True)
        for f in (os.path.abspath(__file__), FSMETA):
            with open(f, "rb") as h:
                sbq.put_secret(vm, h.read(), f"{STAGE}/{os.path.basename(f)}")
        r = vm.root(f"cd / && python3 {STAGE}/{os.path.basename(__file__)} record {DISK} {STAGE}/out"
                    + (f" --key-file {KEY}" if "luks-passphrase" in names else ""), 5400)
        sbq.save_out(a, case, f"{who}: the record", r.stdout + r.stderr)
        rcs = step_rcs(r.stdout)
        ok = res.check(case, r.returncode == 0 and rcs.get("recorded") == 0 and rcs.get("dumped") == 0,
                       f"{who}: the disk read, opened read-only: files, GPT, LUKS, LVM, filesystems, bko-holt's dump (exit {r.returncode}"
                       + ("" if r.returncode == 0 else ": " + (r.stderr.strip().splitlines() or ["?"])[-1][:300]) + ")")
        for f in vm.root(f"ls {STAGE}/out").stdout.split():
            # (an empty dump.err is no loss)
            got = sbq.fetch(vm, f"{STAGE}/out/{f}", f"{out}/{f}")
            ok = (res.check(case, got, f"{who}: {f} fetched") if not got and f != "dump.err" else True) and ok
        sbq.closed_checks(vm, res, case, who, [f"ro {os.path.basename(DISK)} 1"])
    finally:
        vm.stop()
    n = sbq.own_data(run)
    ok = res.check(case, n == 0, f"{who}: nothing was written to the disk while it was read ({n} bytes in its overlay)") and ok
    return out if ok else None


def typed_backup(a: argparse.Namespace, res, case: str, gdir: str) -> tuple[dict, str]:
    """bko-stick-backup as a person runs it on the switched-off PC; partition 4's facts and
    the stick's overlay, which holds the backup."""
    guest = os.path.basename(os.path.abspath(gdir))
    secret = sbq.typed_secret(gdir)
    feed = f"{{ cat /run/sbk-keys/{secret[0]}; echo; echo YES; }}" if secret else "printf 'YES\\n'"
    facts, out = sbq.stack_run(a, res, case, guest, gdir=gdir, keys="put" if secret else "none", feed=feed,
                               stick_base=f"{a.work}/stick-base.qcow2")
    res.check(case, "deepin 25's immutable system" in out or "deepin: its /usr, /etc and /opt are layers" in out,
              "the stick's backup knows it as a deepin")
    if secret:
        res.check(case, re.search(r"The encrypted volume /dev/\S+ \(LUKS\) is locked", out) is not None, "the disk's passphrase asked for")
        hs = facts.get("headers") or []
        res.check(case, len(hs) == 1 and hs[0].get("same") is True, "the LUKS2 header is in the backup, the disk's byte for byte")
    return facts, f"{a.work}/{case.lower()}-{sbq.stack_who(guest)}-stick.qcow2"


def no_secret(res, case: str, who: str, gdir: str, text: str) -> None:
    raw = text.encode(errors="replace")
    leaked = [k for k, s in sbq.guest_secrets(gdir) if len(s) >= 4 and s in raw]
    res.check(case, not leaked, f"{who}: no passphrase in what it printed" + (f" (FOUND: {leaked})" if leaked else ""))


def restore_vm(a: argparse.Namespace, case: str, stick: str, gdir: str):
    """A VM of the stick that holds the backup and a blank disk of the guest's size and
    serial, on a fresh NVRAM: the VM, the disk, the NVRAM."""
    disk = f"{a.work}/{case.lower()}-restored.qcow2"
    sbq.qimg("create", "-q", "-f", "qcow2", disk, str(sbq.virtual_size(sbq.spike().guest_disks(gdir, os.path.basename(gdir))[0])))
    nvram = fresh_vars(a, f"{case.lower()}-restored")
    st = sbq.overlay(f"{a.work}/{case.lower()}-restore-stick.qcow2", stick)
    return sbq.VM(a, f"{case}-restore", [sbq.usb("stick", st), sbq.bkos(0, disk)], vars_file=nvram), disk, nvram


def stick_restore(a: argparse.Namespace, res, case: str, stick: str, gdir: str) -> tuple[str, str] | None:
    """bko-stick-restore onto a blank disk: (DISK, NVRAM) when it passed."""
    vm, disk, nvram = restore_vm(a, case, stick, gdir)
    rc = -1
    try:
        if not res.check(case, vm.wait_ssh(), "the stick with the backup boots beside a blank disk"):
            return None
        vm.inject()
        sbq.put_keys(vm, gdir)
        args = "--password-file /run/sbk-pw" + sbq.restore_key_args(gdir)
        rc, dry = vm.restore_tool(case, args + " --dry-run")
        res.check(case, rc == 0 and "Dry run: nothing was written." in dry, f"bko-stick-restore --dry-run ends, exit {rc}")
        state = sbq.closed_state(vm)
        rc, out = vm.restore_tool(case, args, "ERASE\n", 14400)
        m = re.search(sbq.COMPARED, out)
        res.check(case, rc == 0 and "RESULT: PASS" in out and m is not None and m.group(2) == "0",
                  f"bko-stick-restore: PASS, its own compare {m.group(0) if m else '?'}, exit {rc}")
        if sbq.typed_secret(gdir):
            res.check(case, "its kept LUKS2 header opens with a --passphrase-file" in out, "the kept LUKS2 header is put back, opened by the passphrase")
        no_secret(res, case, "bko-stick-restore", gdir, dry + out)
        sbq.closed_checks(vm, res, case, "after the restore", state)
        sbq.save_out(a, case, "the NVRAM after the restore", vm.root("efibootmgr").stdout)
    finally:
        vm.stop()
    return (disk, nvram) if rc == 0 else None


# README.txt's restore by hand, with the passphrase as load's --key-file: the plan without
# it first (what load says then), the plan, the restore, the rest, the status.
BY_HAND = r"""set -u; umask 077
mkdir -p /mnt/dsqb && mount -o ro LABEL=BKOBACKUP /mnt/dsqb || exit 9
M=$(ls -d /mnt/dsqb/backotter/machines/*/ | head -n 1); M=${M%/}
L=(bko-holt load /run/dsqb/layout.json --map @NAME@=@DISK@ --erase @DISK@ --only-disk @NAME@ --repo "$M/repo"
   --password-file /run/sbk-pw --snapshot @SNAPSHOT@ --archiver rustic-bko)
"${L[@]}" >/run/dsqb/plan0.txt 2>&1; echo "noplan=$?"; sed -n '/^# Problems/,/^#$/p' /run/dsqb/plan0.txt | head -n 12
L+=(--key-file "@CRYPT@=@KEY@")
"${L[@]}" >/run/dsqb/plan.txt 2>&1; echo "plan=$?"; tail -n 30 /run/dsqb/plan.txt
echo "format=$(grep -v '^#' /run/dsqb/plan.txt | grep -c luksFormat)"
echo "headerrestore=$(grep -v '^#' /run/dsqb/plan.txt | grep -c luksHeaderRestore)"
"${L[@]}" --through restore --commit >/run/dsqb/restore.txt 2>&1; rc=$?; echo "restore=$rc"; tail -n 30 /run/dsqb/restore.txt
if [ $rc -eq 0 ]; then
    "${L[@]}" --through close --commit >/run/dsqb/close.txt 2>&1; echo "close=$?"; tail -n 30 /run/dsqb/close.txt
    "${L[@]}" --only status >/run/dsqb/status.txt 2>&1; echo "status=$?"; tail -n 5 /run/dsqb/status.txt
fi
umount /mnt/dsqb; efibootmgr
"""


def luks_of(layout: dict) -> list[dict]:
    """The LUKS containers on the layout's partitions (their "content")."""
    return [p["content"] for d in (layout.get("storage") or {}).get("disks") or [] for p in d.get("partitions") or []
            if (p.get("content") or {}).get("type") == "crypto_LUKS"]


def crypt_name(layout: dict, uuid: str) -> str:
    """The crypttab name of the container UUID: the only name load knows the --key-file of
    a container it makes by."""
    for e in layout["storage"].get("crypttab") or []:
        if uuid.lower() in str(e.get("device", "")).lower() and re.fullmatch(r"[A-Za-z0-9_.][A-Za-z0-9_.-]*", str(e.get("name"))):
            return e["name"]
    raise RuntimeError(f"the layout's crypttab names no container {uuid}")


def by_hand(snapshot: str, crypt: str) -> str:
    s = BY_HAND
    for k, v in (("NAME", os.path.basename(DISK)), ("DISK", DISK), ("SNAPSHOT", snapshot), ("CRYPT", crypt), ("KEY", KEY)):
        s = s.replace(f"@{k}@", v)
    return s


def anew_restore(a: argparse.Namespace, res, case: str, stick: str, gdir: str, snapshot: str, rec: str) -> tuple[str, str] | None:
    """The backup restored by bko-holt load with the layout of REC, dumped without
    --keep-luks-header: (DISK, NVRAM) when load passed."""
    with open(f"{rec}/layout.json") as f:
        layout = json.load(f)
    luks = luks_of(layout)
    if not res.check(case, len(luks) == 1 and not (layout["storage"].get("luks_headers")),
                     f"the layout has the LUKS2 container and no kept header ({len(luks)} container(s))"):
        return None
    vm, disk, nvram = restore_vm(a, case, stick, gdir)
    rcs: dict[str, int] = {}
    try:
        if not res.check(case, vm.wait_ssh(), "the stick with the backup boots beside a blank disk"):
            return None
        vm.inject()
        sbq.put_keys(vm, gdir)
        with open(f"{rec}/layout.json", "rb") as f:
            sbq.put_secret(vm, f.read(), "/run/dsqb/layout.json")
        state = sbq.closed_state(vm)
        r = vm.root(by_hand(snapshot, crypt_name(layout, luks[0]["uuid"])), 14400)
        out = r.stdout + r.stderr
        sbq.save_out(a, case, "bko-holt load by hand", out)
        rcs = step_rcs(r.stdout)
        res.check(case, rcs.get("plan") == 0 and rcs.get("format", 0) >= 1 and rcs.get("headerrestore") == 0,
                  f"load plans a new container (luksFormat), no header put back (exit {rcs.get('plan')})")
        for s in ("restore", "close", "status"):
            res.check(case, rcs.get(s) == 0, f"bko-holt load, {s}: exit {rcs.get(s)}")
        d = vm.root(f"for p in {DISK}p*; do [ \"$(blkid -p -s TYPE -o value $p)\" = crypto_LUKS ] || continue; "
                    "blkid -p -s UUID -s LABEL -s VERSION -o export $p; cryptsetup luksDump --dump-json-metadata $p; done").stdout
        sbq.save_out(a, case, "the new container", re.sub(r'"(salt|digest)":"[^"]*"', r'"\1":"..."', d))
        got = parse_blkid(d.split("{", 1)[0])
        meta = json.loads("{" + d.split("{", 1)[1]) if "{" in d else {}
        res.check(case, got.get("UUID") == luks[0]["uuid"] and got.get("LABEL") == luks[0].get("label") and got.get("VERSION") == "2",
                  f"the new container has the old one's UUID and label (LUKS{got.get('VERSION')} {got.get('UUID')} {got.get('LABEL')!r})")
        slots = meta.get("keyslots") or {}
        kdf = ", ".join(f"{k['kdf'].get('type')}" + (f" with {k['kdf']['memory'] // 1024} MiB" if k["kdf"].get("memory") else "") for k in slots.values())
        res.check(case, len(slots) == 1 and not meta.get("tokens"),
                  f"it has one key slot ({kdf}) and no token ({len(slots)}, {len(meta.get('tokens') or {})})")
        no_secret(res, case, "bko-holt load", gdir, out)
        sbq.closed_checks(vm, res, case, "after the restore", state)
    finally:
        vm.stop()
    return (disk, nvram) if rcs.get("restore") == 0 and rcs.get("close") == 0 else None


# The restored system about itself, "KEY<tab>VALUE" a line, then what is kept to read.
BOOTED = r"""k() { printf '%s\t%s\n' "$1" "$(printf %s "$2" | tr '\n\t' '  ')"; }
k state "$(timeout 400 systemctl is-system-running --wait 2>&1)"
k failed "$(systemctl --failed --plain --no-legend 2>&1 | awk '{ print $1 }')"
k id "$(sed -n 's/^ID=//p' /etc/os-release)"
k status_list "$(cat /persistent/ostree/data/status.list)"
k marker "$(test -e /run/ostree-booted && echo yes)"
for m in /usr /etc /opt; do k "fstype $m" "$(findmnt -nro FSTYPE -M $m | tail -n 1)"; done
k root "$(findmnt -nro UUID,FSROOT -M /)"
k persistent "$(findmnt -nro UUID,FSROOT -M /persistent)"
k cmdline_root "$(tr ' ' '\n' </proc/cmdline | sed -n 's/^root=UUID=//p')"
k crypttab "$(grep -vE '^[[:space:]]*(#|$)' /etc/crypttab 2>/dev/null)"
k mapping "$(test -e /dev/mapper/luks_crypt0 && echo luks_crypt0)"
k bootentry "$(c=$(efibootmgr | sed -n 's/^BootCurrent: //p'); efibootmgr -v | grep "^Boot$c" | cut -c1-300)"
k units "$(systemctl is-active dbus NetworkManager systemd-logind display-manager 2>&1)"
k log "$(ls /var/log/bko-holt 2>&1 | head -n 3)"
echo '== admin status'; deepin-immutable-ctl admin status 2>&1
echo '== mounts'; findmnt -R / -o TARGET,SOURCE,FSTYPE
echo '== errors'; journalctl -b -p err --no-pager -o short-precise 2>&1 | tail -n 60"""


def booted_checks(res, case: str, text: str, facts: dict) -> None:
    """BOOTED's answers against the original's facts (rec-*/facts.json)."""
    kv = dict(ln.split("\t", 1) for ln in text.splitlines() if "\t" in ln)
    fs, mounts = facts["fs"], facts["mounts"]
    uuid = lambda t: fs[mounts[t]]["blkid"]["UUID"]  # noqa: E731
    g = lambda k: kv.get(k, "").strip()  # noqa: E731
    res.check(case, g("state") == "running" and not g("failed"), f"the boot finished, no unit failed ({g('state')}; {g('failed') or 'none'})")
    res.check(case, g("id") == "deepin" and g("marker") == "yes", f"it is the immutable deepin (ID={g('id')}, /run/ostree-booted)")
    res.check(case, [g(f"fstype {m}") for m in ("/usr", "/etc", "/opt")] == ["overlay"] * 3, "/usr, /etc and /opt are deepin's overlays")
    res.check(case, g("root") == f"{uuid('/')} /" and g("cmdline_root") == uuid("/"), "/ is the original's Roota, by UUID, and the kernel's root=")
    res.check(case, g("persistent") == f"{uuid('/persistent')} /", "/persistent is the original's _dde_data, by UUID")
    res.check(case, g("status_list").split() == facts["status_list"], f"its deployments are the original's ({len(facts['status_list'])})")
    res.check(case, g("units").split() == ["active"] * 4, f"dbus, NetworkManager, logind and the display manager are active ({g('units')})")
    res.check(case, re.search(r"EFI.deepin.shimx64\.efi", g("bootentry"), re.I) is not None,
              f"the firmware booted the entry the restore made ({g('bootentry')[:60] or 'none'})")
    res.check(case, g("log") != "" and "No such file" not in g("log"), "the restore's log is in /var/log/bko-holt")
    if facts["luks"]:
        ct = g("crypttab").split()
        res.check(case, len(ct) >= 4 and ct[0] == "luks_crypt0" and ct[2] == "none" and g("mapping") == "luks_crypt0",
                  "crypttab names no key file for luks_crypt0: the typed passphrase opened it")


@contextlib.contextmanager
def typing(a: argparse.Namespace, sock: str, gdir: str, name: str):
    """The passphrase typed on the keyboard at each of TYPE_AT while the block runs."""
    p = None
    if sock:
        with open(f"{a.work}/typer-{name}.log", "wb") as f:
            p = subprocess.Popen([sys.executable, TYPE_LUKS, sock, os.path.join(gdir, "luks-passphrase"), *map(str, TYPE_AT)],
                                 stdin=subprocess.DEVNULL, stdout=f, stderr=subprocess.STDOUT)
    try:
        yield
    finally:
        if p is not None:
            if p.poll() is None:
                p.terminate()
            p.wait()


def screenshot(vm, path: str) -> None:
    with contextlib.suppress(OSError, ValueError):
        vm.qmp("screendump", filename=path, format="png")


def boot_restored(a: argparse.Namespace, res, case: str, disk: str, nvram: str, gdir: str, rec: str) -> None:
    """The restored DISK (an overlay of it, so that it stays as restored) booted by the
    NVRAM the restore left, the passphrase typed when it has one."""
    with open(f"{rec}/facts.json") as f:
        facts = json.load(f)
    name = f"{case}-booted"
    sock = f"{a.work}/mon-{name}.sock" if facts["luks"] else ""
    run = sbq.overlay(f"{a.work}/{case.lower()}-booted.qcow2", disk)
    boot_vars = f"{a.work}/{case.lower()}-booted-vars.fd"
    shutil.copy(nvram, boot_vars)
    key = os.path.join(gdir, "id_ed25519")
    vm = sbq.VM(a, name, [sbq.bkos(0, run)], vars_file=boot_vars, monitor=sock or None)
    try:
        with typing(a, sock, gdir, name):
            up = vm.wait_ssh(900, "root", key)
        if not up:
            screenshot(vm, f"{a.work}/screen-{name}.png")
        if not res.check(case, up, "the restored disk boots by the NVRAM entry" + (", its passphrase typed on the keyboard," if sock else "")
                         + " and answers over SSH" + ("" if up else f" (screen-{name}.png, console-{name}.log)")):
            return
        r = vm.ssh(BOOTED, 900, "root", key)
        sbq.save_out(a, case, "the restored system", r.stdout + r.stderr)
        booted_checks(res, case, r.stdout, facts)
        vm.ssh("systemctl poweroff", 30, "root", key)
        with contextlib.suppress(subprocess.TimeoutExpired):
            vm.proc.wait(timeout=180)
    finally:
        vm.kill()
        vm.console.close()


class Run:
    """The parts' order, what each needs, and what is freed when."""

    def __init__(self, a: argparse.Namespace, res, jan):
        self.a, self.res, self.jan = a, res, jan
        self.summaries: list[tuple[str, str]] = []

    def part(self, case: str, what: str, fn, *args):
        """FN(*ARGS) as a step of CASE: what it returns; a crash is the part's failure, and
        ends its VM only (a full WORK_DIR ends the run)."""
        self.jan.case = case
        sbq.log(f"== {case}: {what}")
        try:
            return fn(*args)
        except sbq.WorkFull:
            raise
        except Exception as e:  # noqa: BLE001
            self.res.check(case, False, f"{what}: {type(e).__name__}: {str(e)[-600:]}")
            return None
        finally:
            for v in list(sbq.VM.running):
                v.kill()

    def compared(self, case: str, rec: str | None, disk: str, gdir: str, anew: bool) -> None:
        a, w = self.a, self.a.work
        if rec is None:
            self.res.check(case, False, "the original wasn't recorded, so there is nothing to compare with")
            return
        got = record_disk(a, self.res, case, f"restored-{case[2:]}", disk, gdir)
        if got is None:
            return
        out = f"{w}/cmp-{case[2:]}"
        # A process of its own: its memory (two whole records) is gone when the next VM starts.
        r = subprocess.run([sys.executable, os.path.abspath(__file__), "compare", rec, got, out, *(["--anew"] if anew else [])],
                           capture_output=True, text=True)
        sbq.save_out(a, case, "the comparison", r.stdout + r.stderr)
        if r.stdout:
            self.summaries.append((case, r.stdout))
        last = (r.stdout.strip().splitlines() or r.stderr.strip().splitlines() or ["nothing printed"])[-1]
        self.res.check(case, r.returncode == 0, f"the restored disk against the original, before its first boot: {last}")

    def after_restore(self, case: str, cmp_case: str, got: tuple[str, str] | None, rec: str | None, gdir: str, anew: bool) -> None:
        if got is None:
            self.res.check(cmp_case, False, f"nothing to compare: {case}'s restore failed")
            return
        disk, nvram = got
        self.part(cmp_case, "the restored disk, before its first boot", self.compared, cmp_case, rec, disk, gdir, anew)
        if rec is None:
            self.res.check(case, False, "not booted: the original's facts, which the boot is checked against, weren't recorded")
            return
        self.part(case, "the restored disk boots", boot_restored, self.a, self.res, case, disk, nvram, gdir, rec)
        self.free((case, cmp_case), f"{case.lower()}-booted*", f"{case.lower()}-restored*", f"{case.lower()}-restore-stick.qcow2",
                  f"rec-restored-{cmp_case[2:]}-*.qcow2", f"rec-restored-{cmp_case[2:]}-vars.fd")

    def free(self, cases: tuple[str, ...], *patterns: str) -> None:
        """CASES' own disk images, when all of them passed."""
        if not any(self.res.fails.get(c) for c in cases):
            for p in sorted({p for pat in patterns for p in glob.glob(f"{self.a.work}/{pat}")}):
                os.remove(p)

    def guest(self, gdir: str, label: str, parts: tuple[str, ...]) -> None:
        """One deepin (LABEL: A or D): its record, one backup, then each of PARTS' restores."""
        a, res = self.a, self.res
        disk = sbq.spike().guest_disks(gdir, os.path.basename(gdir))[0]
        firsts = [p for p in parts if p != "B"]
        for c in [f"C-{p}" for p in parts]:
            res.fails.setdefault(c, [])
        own = (firsts or ["B"])[0]      # the part the backup's checks count for
        lead = f"C-{own}"
        rec = self.part(lead, "the original, read-only", record_disk, a, res, lead, f"source-{label}", disk, gdir)
        if rec is None:
            for p in parts:
                res.check(f"C-{p}", False, "the original couldn't be recorded")
        facts, stick = self.part(own, "bko-stick-backup of the switched-off deepin", typed_backup, a, res, own, gdir) or ({}, "")
        snap = facts.get("id")
        if not snap:
            for p in parts:
                for c in (p, f"C-{p}"):
                    res.check(c, False, "no backup to restore")
            return
        if firsts:
            got = self.part(label, "bko-stick-restore onto a blank disk", stick_restore, a, res, label, stick, gdir)
            self.after_restore(label, f"C-{label}", got, rec, gdir, anew=False)
        if "B" in parts:
            if rec is None:
                res.check("B", False, "no layout dumped without the header (the original couldn't be recorded)")
                return
            got = self.part("B", "bko-holt load, without the kept header", anew_restore, a, res, "B", stick, gdir, snap, rec)
            self.after_restore("B", "C-B", got, rec, gdir, anew=True)


def leaks(work: str, secrets: list[bytes]) -> list[str]:
    """The files of WORK that hold one of SECRETS, the disk images and NVRAMs aside."""
    found = []
    for d, _, files in os.walk(work):
        for n in files:
            p = os.path.join(d, n)
            if n.endswith((".qcow2", ".raw", ".fd")) or not os.path.isfile(p):
                continue
            with open(p, "rb") as f:
                data = f.read()
            if any(s in data for s in secrets if len(s) >= 4):
                found.append(os.path.relpath(p, work))
    return sorted(found)


def summary(cases: list[str], fails: dict[str, list[str]], not_run: dict[str, str], compared: list[tuple[str, str]]) -> str:
    """The run for a person: a verdict a part, what failed, then each comparison."""
    out = []
    for c in cases:
        bad = fails.get(c)
        out.append(f"{c}: {WHAT[c]}: " + ("not run" if bad is None else "PASS" if not bad else f"FAIL ({len(bad)})"))
        out += [f"    {b}" for b in bad or []]
    out += [f"{c}: {WHAT[c]}: not run ({why})" for c, why in not_run.items()]
    for c, text in compared:
        out += ["", f"== {c}: {WHAT[c]}", text.rstrip()]
    return "\n".join(out) + "\n"


WHAT = {
    "A": "the stick's backup of a switched-off, encrypted deepin, its restore, and its boot",
    "B": "a restore without the kept LUKS2 header, and its boot by the typed passphrase",
    "C-A": "A's restored disk against the original, before its first boot",
    "C-B": "B's restored disk against the original, before its first boot",
    "D": "the stick's backup of a switched-off, unencrypted deepin, its restore, and its boot",
    "C-D": "D's restored disk against the original, before its first boot",
    "logs": "no passphrase in the run's files",
}


def parse_args(argv: list[str]) -> argparse.Namespace:
    ap = argparse.ArgumentParser(prog="deepin-stick-qemu.py", description=__doc__.split("\n\n")[0])
    ap.add_argument("img")
    ap.add_argument("guest_dir")
    ap.add_argument("tools")
    ap.add_argument("work")
    ap.add_argument("--parts", default=",".join(PARTS), help="of the encrypted guest: A, B or both (each with its comparison; B alone still makes the backup)")
    ap.add_argument("--plain-guest", metavar="DIR", help="part D: a GUEST_DIR of a deepin installed without encryption")
    ap.add_argument("--port", type=int, default=3017)
    ap.add_argument("--memory", type=int, default=8192, metavar="MIB", help="each VM's RAM (default 8192)")
    ap.add_argument("--work-max", type=float, metavar="GIB", help="stop, with every disk image deleted, once WORK_DIR holds more")
    a = ap.parse_args(argv)
    parts = a.parts.split(",") if a.parts else []
    if not parts or len(set(parts)) != len(parts) or any(p not in PARTS for p in parts):
        ap.error("--parts: A, B or A,B")
    a.parts = tuple(p for p in PARTS if p in parts)
    for k in ("img", "guest_dir", "tools", "work", "plain_guest"):
        if getattr(a, k) is not None:
            setattr(a, k, os.path.abspath(getattr(a, k)))
    a.holt, a.rustic = (os.path.join(a.tools, t) for t in ("bko-holt", "rustic-bko"))
    bad = guest_problems(a.guest_dir, True) + (guest_problems(a.plain_guest, False) if a.plain_guest else [])
    bad += [f"no {f}" for f in (a.img, a.holt, a.rustic) if not os.path.isfile(f)]
    if os.path.isdir(a.work) and os.listdir(a.work):
        bad.append(f"{a.work} isn't empty: an earlier run's? (give a new WORK_DIR)")
    if len(f"{a.work}/qmp-rec-restored-A.sock") > 107:
        bad.append(f"{a.work}: too long a path for QEMU's sockets")
    if bad:
        ap.error("; ".join(bad))
    # What stick-backup-qemu.py's functions read of its own options.
    a.key, a.vars = f"{a.work}/stick_key", f"{a.work}/vars.fd"
    a.holt_only_disk, a.save_repos, a.keep_failed, a.keep_max = True, None, True, None
    a.vms = os.path.dirname(a.guest_dir)
    return a


def port_free(port: int) -> bool:
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True


def main(argv: list[str]) -> int:
    a = parse_args(argv)
    if not port_free(a.port):
        sys.exit(f"127.0.0.1:{a.port} is taken (another session's VM?): give another --port")
    setup_sbq(a)
    os.makedirs(a.work, mode=0o755, exist_ok=True)
    res = sbq.Results(a.work)
    sbq.JANITOR = jan = sbq.Janitor(a, res)
    cases = [c for p in a.parts for c in (p, f"C-{p}")] + (["D", "C-D"] if a.plain_guest else []) + ["logs"]
    not_run = {} if a.plain_guest else {"D": "no --plain-guest"}
    run = Run(a, res, jan)
    stopped = ""
    sbq.log(f"checkout {sbq.REPO}; tools {a.tools}; image {os.path.basename(a.img)}")
    try:
        for t in (a.holt, a.rustic):
            sbq.log(f"{os.path.basename(t)}: sha256 {sbq.spike().sha256(t)}")
        make_stick(a)
        run.guest(a.guest_dir, "A", a.parts)
        if a.plain_guest:
            run.free(tuple(c for c in cases if c in res.fails), "a-*.qcow2", "b-*.qcow2", "rec-*.qcow2")
            run.guest(a.plain_guest, "D", ("D",))
    except sbq.WorkFull as e:
        stopped = str(e)
        for c in cases[:-1]:
            res.check(c, False, f"the run was stopped: {e}")
    finally:
        for v in list(sbq.VM.running):
            v.kill()
        secrets = [s for g in (a.guest_dir, a.plain_guest) if g for _, s in sbq.guest_secrets(g)]
        found = leaks(a.work, secrets)
        res.check("logs", not found, "no passphrase in any file of WORK_DIR" + (f" (FOUND in {', '.join(found)})" if found else ""))
        text = summary(cases, res.fails, not_run, run.summaries)
        with open(f"{a.work}/summary.txt", "w") as f:
            f.write(text)
    ok = not any(res.fails.get(c, ["not run"]) for c in cases)
    jan.stop.set()
    if ok or stopped:
        for pat in ("*.qcow2", "*.raw", "*.fd", "*.sock", "stick_key*"):
            for p in glob.glob(f"{a.work}/{pat}"):
                os.remove(p)
    sbq.log(f"peak use of WORK_DIR: {jan.peak / 2**30:.1f} GiB (during {jan.peak_case}); {jan.used() / 2**30:.1f} GiB left"
            + ("" if ok or stopped else ": the disk images are kept for a look"))
    print(f"\n{text}\n{'PASS' if ok else 'FAIL'}", flush=True)
    return 0 if ok else 1


def command(argv: list[str]) -> int:
    if argv[:1] == ["record"]:
        ap = argparse.ArgumentParser(prog="deepin-stick-qemu.py record", description="on the stick, as root")
        ap.add_argument("disk")
        ap.add_argument("out")
        ap.add_argument("--key-file")
        r = ap.parse_args(argv[1:])
        return record(r.disk, r.key_file, r.out)
    if argv[:1] == ["compare"]:
        ap = argparse.ArgumentParser(prog="deepin-stick-qemu.py compare")
        ap.add_argument("src")
        ap.add_argument("dst")
        ap.add_argument("out")
        ap.add_argument("--anew", action="store_true", help="the restored LUKS2 container was made anew")
        c = ap.parse_args(argv[1:])
        return compare(c.src, c.dst, c.out, c.anew)
    # Ended by a signal: its VMs end too (the finally above).
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    return main(argv)


if __name__ == "__main__":
    sys.exit(command(sys.argv[1:]))
