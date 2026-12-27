#!/usr/bin/env python3
"""ufs2_look.py IMG OFFSET: the folders and files of the UFS2 that starts at
byte OFFSET of the raw file IMG, as they are on the disk now: no fsck, no
journal, and nothing of the guest's memory.  So it shows what a power cut at
this moment would leave, also while the guest runs (freebsd-stick-backup.md,
section 2).  Little-endian UFS2 only; files up to 12 blocks and one indirect."""

from __future__ import annotations

import struct
import sys
from collections.abc import Iterator

MAGIC = 0x19540119
SOFTDEP, SUJ = 0x02, 0x08   # fs_flags' FS_DOSOFTDEP and FS_SUJ


class Ufs2:
    def __init__(self, path: str, off: int) -> None:
        self.f = open(path, "rb")
        self.off = off
        b = self.at(65536, 8192)
        if struct.unpack_from("<i", b, 1372)[0] != MAGIC:
            raise ValueError(f"{path}: no UFS2 at {off}")
        self.iblkno, = struct.unpack_from("<i", b, 16)
        self.ncg, self.bsize, self.fsize, self.frag = struct.unpack_from("<iiii", b, 44)
        self.ipg, self.fpg = struct.unpack_from("<Ii", b, 184)
        self.flags, = struct.unpack_from("<i", b, 1312)

    def at(self, o: int, n: int) -> bytes:
        self.f.seek(self.off + o)
        return self.f.read(n)

    def inode(self, i: int) -> dict:
        cg = i // self.ipg
        d = self.at((cg * self.fpg + self.iblkno) * self.fsize + (i % self.ipg) * 256, 256)
        mode, nlink = struct.unpack_from("<Hh", d, 0)
        size, = struct.unpack_from("<Q", d, 16)
        return {"mode": mode, "nlink": nlink, "size": size, "db": struct.unpack_from("<12q", d, 112),
                "ib": struct.unpack_from("<3q", d, 208)}

    def data(self, n: dict) -> bytes:
        blocks = list(n["db"])
        if n["size"] > 12 * self.bsize and n["ib"][0]:
            blocks += struct.unpack(f"<{self.bsize // 8}q", self.at(n["ib"][0] * self.fsize, self.bsize))
        out = b""
        for b in blocks:
            if len(out) >= n["size"]:
                break
            out += self.at(b * self.fsize, self.bsize) if b else b"\0" * self.bsize
        return out[:n["size"]]

    def names(self, i: int) -> list[tuple[str, int, int]]:
        d, o, r = self.data(self.inode(i)), 0, []
        while o + 8 <= len(d):
            ino, reclen, kind, n = struct.unpack_from("<IHBB", d, o)
            if reclen < 8:
                break
            if ino:
                r.append((d[o + 8:o + 8 + n].decode(errors="replace"), ino, kind))
            o += reclen
        return r

    def walk(self, i: int = 2, at: str = "") -> Iterator[tuple[str, dict]]:
        for name, ino, kind in self.names(i):
            if name in (".", ".."):
                continue
            n = self.inode(ino)
            yield f"{at}/{name}", n
            if kind == 4:
                yield from self.walk(ino, f"{at}/{name}")


if __name__ == "__main__":
    u = Ufs2(sys.argv[1], int(sys.argv[2]))
    print(f"soft updates {'on' if u.flags & SOFTDEP else 'off'}, journal {'on' if u.flags & SUJ else 'off'}")
    for path, node in u.walk():
        print(path, oct(node["mode"]), node["nlink"], node["size"])
