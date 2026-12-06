"""ro-boot-zoo's regression guard: the seeded disks every boot test attaches, and what a boot wrote.

docs/design/ro-boot-other.md, "Regression guard".  The zoo is a disk set in the image store
(`vm-store ensure ro-boot-zoo@VID`, the VID in stick/ro-boot-zoo.pin): zoo.qcow2, a 4 GiB GPT
disk of six OSes' volumes, several of them dirty, and usbzoo.qcow2, a 256 MiB GPT disk with
one BFS.  stick/boot-test.py --zoo DIR attaches them through overlays() as
testvm/realworld/ro-boot-zoo.py does (NVMe serial BKOZOO; usb-storage serial BKOUSBZOO,
removable), so the measurements in the note hold for the guard.  Each overlay is qcow2 with
4 KiB clusters and cache=writethrough: QEMU writes its tables at once, and every write the
guest gave QEMU is a depth-0 extent of `qemu-img map`, bytes rewritten unchanged included.
After QEMU exits, verdict() names each partition (or the GPT and the gaps) such an extent
falls in.  A write the guest kept in its own cache when QEMU was killed is not seen.
"""

from __future__ import annotations

import json
import os
import struct
import subprocess
import tempfile

DISKS = (("zoo", "zoo.qcow2"), ("usbzoo", "usbzoo.qcow2"))
BLOCK = 4096
CLUSTER = BLOCK                 # an overlay's cluster: a written extent is whole 4 KiB blocks
LABEL = {"zoo": "", "usbzoo": "usb "}


def check_dir(d: str) -> None:
    """Raises ValueError unless D holds the zoo's two disks."""
    for _, name in DISKS:
        if not os.path.isfile(os.path.join(d, name)):
            raise ValueError(f"{d}: no {name} (vm-store ensure ro-boot-zoo@VID gives the folder)")


def virtual_size(disk: str) -> int:
    r = subprocess.run(["qemu-img", "info", "-U", "--output=json", disk], check=True, capture_output=True, text=True)
    return int(json.loads(r.stdout)["virtual-size"])


def read_head(disk: str, n: int) -> bytes:
    """DISK's first N bytes as the guest sees them, whatever its format (qemu-img dd)."""
    with tempfile.TemporaryDirectory() as t:
        out = os.path.join(t, "head")
        subprocess.run(["qemu-img", "dd", "-U", "-O", "raw", f"bs={n}", "count=1", f"if={disk}", f"of={out}"],
                       check=True, capture_output=True)
        with open(out, "rb") as f:
            return f.read()


def layout(disk: str) -> list[tuple[str, int, int]]:
    """[(range, offset, length)] of DISK, from its primary GPT: each partition as "pN (GPT
    name)", then every byte outside them (the GPTs and the gaps) as "GPT/gaps"."""
    size = virtual_size(disk)
    head = read_head(disk, 34 * 512)
    h = head[512:1024]
    if h[:8] != b"EFI PART":
        raise ValueError(f"{disk}: no GPT header at LBA 1")
    start, count, esize = struct.unpack_from("<QII", h, 72)
    if start != 2 or esize < 128 or count * esize > len(head) - 1024:
        raise ValueError(f"{disk}: a GPT this guard doesn't read (entries at LBA {start}, {count} x {esize})")
    parts = []
    for i in range(count):
        e = head[1024 + i * esize:1024 + (i + 1) * esize]
        if e[:16] == bytes(16):
            continue
        first, last = struct.unpack_from("<QQ", e, 32)
        name = e[56:128].decode("utf-16-le", "replace").split("\0")[0]
        parts.append((f"p{i + 1} ({name})" if name else f"p{i + 1}", first * 512, (last - first + 1) * 512))
    out, pos = list(parts), 0
    for _, off, length in sorted(parts, key=lambda p: p[1]):
        if off > pos:
            out.append(("GPT/gaps", pos, off - pos))
        pos = max(pos, off + length)
    if size > pos:
        out.append(("GPT/gaps", pos, size - pos))
    return out


def overlays(zoo_dir: str, tmp: str) -> tuple[list[str], dict[str, tuple[str, list]]]:
    """An overlay in TMP over each of ZOO_DIR's disks, and QEMU's arguments attaching them:
    ({label: (overlay, layout)}).  The usbzoo stick goes on bus usb.0: the caller's QEMU has
    a USB controller with id usb."""
    check_dir(zoo_dir)
    args, ovl = [], {}
    for label, name in DISKS:
        base = os.path.abspath(os.path.join(zoo_dir, name))
        lay = layout(base)
        o = os.path.join(tmp, f"{label}.qcow2")
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", base,
                        "-o", f"cluster_size={CLUSTER}", o], check=True, capture_output=True)
        drive = f"if=none,id={label},format=qcow2,file={o},cache=writethrough"
        if label == "zoo":
            args += ["-drive", drive, "-device", "nvme,drive=zoo,serial=BKOZOO"]
        else:
            # A real USB stick says it is removable; it boots nothing (no bootindex).
            args += ["-drive", drive, "-device", "usb-storage,bus=usb.0,drive=usbzoo,serial=BKOUSBZOO,removable=on"]
        ovl[label] = (o, lay)
    return args, ovl


def written(ovl: str, lay: list[tuple[str, int, int]]) -> dict[str, list[tuple[int, int]]]:
    """{range: [(offset in it, length)]} of the overlay's own extents (depth 0: guest writes)."""
    r = subprocess.run(["qemu-img", "map", "-U", "--output=json", ovl], check=True, capture_output=True, text=True)
    out: dict[str, list[tuple[int, int]]] = {}
    for e in json.loads(r.stdout):
        if e.get("depth") != 0:
            continue
        s, n = e["start"], e["length"]
        for name, off, length in lay:
            a, b = max(s, off), min(s + n, off + length)
            if b > a:
                out.setdefault(name, []).append((a - off, b - a))
    return out


def fmt(n: int) -> str:
    return f"{n} B" if n < 1024 else f"{n / 1024:g} KiB" if n < 1 << 20 else f"{n / (1 << 20):.1f} MiB"


def allocated(p: str) -> int:
    return os.stat(p).st_blocks * 512


def verdict(ovl: dict[str, tuple[str, list]]) -> tuple[bool, list[str]]:
    """(no write anywhere, the lines to print): "ro-boot-zoo: ok", or a "ro-boot-zoo: FAIL" line
    per written range, naming it, its 4 KiB blocks and where they are (offsets in the range)."""
    lines, bad = [], False
    for label, (o, lay) in ovl.items():
        try:
            w = written(o, lay)
        except (subprocess.CalledProcessError, ValueError, OSError) as e:
            lines.append(f"ro-boot-zoo: FAIL {LABEL[label]}{label}: can't map its overlay: {e}")
            bad = True
            continue
        for name, _, _ in lay:
            if name not in w:
                continue
            ex = w[name]
            blocks = sum((x + n + BLOCK - 1) // BLOCK - x // BLOCK for x, n in ex)
            where = ", ".join(f"{fmt(n)} at +{x:#x}" for x, n in ex[:4]) + (f", +{len(ex) - 4} more" if len(ex) > 4 else "")
            lines.append(f"ro-boot-zoo: FAIL {LABEL[label]}{name} {blocks} block{'s' if blocks != 1 else ''} ({where})")
            bad = True
    if not bad:
        lines.append("ro-boot-zoo: ok")
    sizes = ", ".join(f"{label} {fmt(allocated(o))}" for label, (o, _) in ovl.items() if os.path.exists(o))
    lines.append(f"  note: ro-boot-zoo overlays on disk: {sizes}")
    return not bad, lines
