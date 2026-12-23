"""Whether Linux's release image and its test copy are one build: img_pair.py's check (docs/design/img-speed.md, C2).

make-img.sh packs one layer into two images, and linux_pair names what its --test run may make anew: the
ids and dates of the image, and the GRUB menu's default, timeout and top two entries, which are the serial
console's there and the screen's in the release image.  The two are compared by their listings and layout
(img_inputs.py) and by what is in the files and partitions that differ; not by where things lie, the
partitions' GUIDs, or the ISO 9660's own volume UUID and file dates.

It only reads the two images, so it is no image's input (img-inputs.tsv): a change to it makes no platform due.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import tempfile

import img_gpt as G
import img_inputs as I
from img_pair import key, named

Refused = I.Refused

# The files of the ISO that make-img.sh makes anew for each image, and what may differ in them.
LINUX_FILES = {
    "/.disk/backotter.json": "the image's id and date and its config partition's serial",
    "/.disk/casper-uuid-generic": "the image's id",
    "/boot.catalog": "the boot images' positions",      # (the EFI one lies after the files: a longer menu moves it)
    "/boot/grub/grub.cfg": "the timeout, the default and the top two entries' console",
    "/casper/initrd": "the image's id and cpio's inode numbers",
    "/md5sum.txt": "these files' sums",
}
MARKER, CASPER, CATALOG, MENU, INITRD, SUMS = LINUX_FILES
# Each image's own menu lines, the release image's and the test copy's.  Only the copy's boot, so they are held to these
# very words: its wait and default (GRUB waits for a key in the release image, with nothing chosen), and the top two
# entries, whose console is the screen there and the serial line in the copy (make-img.sh's entry(), "screen" and "text"):
# the words on their kernel lines, and their video mode.
WAIT = b"set timeout=-1", b"set timeout=3"
CHOICE = b'set default=""'.ljust(64), b'set default="other>bko-rescue-serial"'.ljust(64)
SCREEN = b" quiet splash loglevel=3 systemd.show_status=true plymouth.splash=bko plymouth.use-simpledrm=2"
SERIAL = b" console=tty0 console=ttyS0,115200n8"
KEEP = b"    set gfxpayload=keep"
TEXT = b'    if [ "$grub_platform" = "pc" ]; then set gfxpayload=text; else set gfxpayload=keep; fi'
# A FAT directory entry (11 bytes of name; a label's, directory's or file's attribute; no high cluster word: FAT12
# and FAT16), and where its dates are.
DIRENT = re.compile(rb"[ -~]{11}[\x08\x10\x20][\x00\x08\x10\x18].{7}\0\0", re.S)
DATES = (slice(13, 20), slice(22, 26))


def iso_files(img):
    """LINUX_FILES' contents in IMG."""
    with tempfile.TemporaryDirectory(prefix="bko-pair.") as t:
        cmd = [I.env("BKO_XORRISO", "xorriso"), "-osirrox", "on", "-indev", img]
        for n, p in enumerate(LINUX_FILES):
            cmd += ["-extract", p, os.path.join(t, str(n))]
        r = subprocess.run(cmd, capture_output=True, text=True)
        out = {}
        for n, p in enumerate(LINUX_FILES):
            try:
                with open(os.path.join(t, str(n)), "rb") as f:
                    out[p] = f.read()
            except OSError:
                raise Refused(f"xorriso couldn't read {p} from {img}: {r.stderr.strip()[-300:]}")
        return out


def partition(img, n):
    first, size = G.part(img, n)
    with open(img, "rb") as f:
        f.seek(first * G.SECTOR)
        return f.read(size * G.SECTOR)


def undated(slot):
    b = bytearray(slot)
    for s in DATES:
        b[s] = bytes(s.stop - s.start)
    return b


def same_fat(a, b):
    """Whether two FAT file systems are equal but for their directory entries' dates (the build's time)."""
    if len(a) != len(b):
        return False
    for o in range(0, len(a), 4096):
        if a[o:o + 4096] == b[o:o + 4096]:
            continue
        for i in range(o, min(o + 4096, len(a)), 32):
            x, y = a[i:i + 32], b[i:i + 32]
            if x != y and not (DIRENT.match(x) and undated(x) == undated(y)):
                return False
    return True


def same_line(x, y):
    """Whether grub.cfg's line X in the release image and Y in the test copy are what make-img.sh writes: one line, or
    each image's own.  (A line of the top two entries is 4 spaces deep, one in Other Options... 8.)"""
    if x.startswith(b"    linux "):
        return SCREEN in x and SERIAL in y and x.replace(SCREEN, b"", 1) == y.replace(SERIAL, b"", 1)
    if x.startswith((b"set timeout=", b"set default=")) or TEXT in (x, y):
        return (x, y) in (WAIT, CHOICE, (KEEP, TEXT))
    return x == y


def menu_fault(a, b):
    """Where grub.cfg A isn't a release image's with B its --test twin's, or None."""
    a, b = a.splitlines(), b.splitlines()
    for n, (x, y) in enumerate(zip(a, b), 1):
        if not same_line(x, y):
            return (f"line {n} is {x.decode(errors='replace').strip()!r} in the release image and "
                    f"{y.decode(errors='replace').strip()!r} in the test copy")
    return None if len(a) == len(b) else f"{len(a)} lines in the release image and {len(b)} in the test copy"


def same_sums(files, moved):
    """Whether two md5sum.txt name the same files, with the same sums but for MOVED's, which are each image's own."""
    a, b = (dict(reversed(x.split(None, 1)) for x in f[SUMS].decode().splitlines()) for f in files)
    return a.keys() == b.keys() and all(
        [a[p], b[p]] == [hashlib.md5(f[p[1:]]).hexdigest() for f in files] if p[1:] in moved else a[p] == b[p]
        for p in a)


def linux_pair(rel, tst, lr, lt):
    a, b = ({key(x): x.split("\t") for x in z} for z in (lr, lt))
    for z, which in ((a, "release image"), (b, "test copy")):
        if {k.split("\t")[0] for k in z} != {"iso", "layer"}:
            raise Refused(f"the {which}'s listing isn't its ISO's and its layer's")
    moved = {k for k in set(a) | set(b) if a.get(k) != b.get(k)}
    # (Of LINUX_FILES, what is in them; never their type, mode, owner or xattrs.)
    bad = {k for k in moved if k[4:] not in LINUX_FILES or k not in a or k not in b
           or a[k][2:5] + a[k][7:] != b[k][2:5] + b[k][7:]}
    if bad:
        raise Refused(f"their file systems differ in {len(bad)} entr{'y' if len(bad) == 1 else 'ies'}: {named(bad)}")
    files = iso_files(rel), iso_files(tst)
    marks = [json.loads(f[MARKER]) for f in files]
    ids = [m["image_id"].encode() for m in marks]
    serials = [bytes.fromhex(m["config_partition"]["fat_serial"].replace("-", ""))[::-1] for m in marks]
    for m in marks:
        m["image_id"] = m["built"] = m["config_partition"]["fat_serial"] = None
    # The initrd's appended archive has the image's id in conf/uuid.conf, and the build's inode numbers in cpio's headers.
    initrds = [re.sub(rb"070701[0-9A-F]{8}", b"070701--------", f[INITRD]).replace(i, b"-" * 36)
               for f, i in zip(files, ids)]
    same = {
        MARKER: marks[0] == marks[1],
        CASPER: all(f[CASPER] == i + b"\n" for f, i in zip(files, ids)),
        CATALOG: I.catalog_view(files[0][CATALOG]) == I.catalog_view(files[1][CATALOG]),
        INITRD: initrds[0] == initrds[1],
        # (Its line of the boot catalog, if any, is the stock ISO's.)
        SUMS: same_sums(files, {k[4:] for k in moved} - {CATALOG}),
    }
    why = [f"{p} differs in more than {LINUX_FILES[p]}" for p, ok in same.items() if "iso\t" + p in moved and not ok]
    # (Where the two menus are one, too: then the release image's is --test's.)
    fault = menu_fault(files[0][MENU], files[1][MENU])
    if fault:
        why.append(f"{MENU} isn't what make-img.sh writes: {fault}")
    esps, cfgs = ([partition(x, n) for x in (rel, tst)] for n in (2, 3))
    if not same_fat(*esps):
        why.append("the EFI partitions differ in more than their files' dates")
    # (The config partition is FAT16: its volume id is at 39.)
    if cfgs[0] != cfgs[1] and not ([c[39:43] for c in cfgs] == serials and same_fat(
            *(c[:39] + bytes(4) + c[43:].replace(i, b"-" * 36) for c, i in zip(cfgs, ids)))):
        why.append("the config partitions differ in more than the image's id, their serial and their files' dates")
    # The layout: the partition tables, the boot code and the El Torito images; the EFI partition, one of those, as
    # just compared.
    lays = [[x.replace("sha256=" + hashlib.sha256(e).hexdigest(), "the EFI partition")
             for x in I.layout(img, I.layout_rewritten("linux"))] for img, e in zip((rel, tst), esps)]
    odd = {key(x) for x in set(lays[0]) ^ set(lays[1])}
    if odd:
        why.append(f"their layouts differ: {named(odd)}")
    if why:
        raise Refused("; ".join(why))
    return moved | {f"layout\t/gpt/part/{n}" for n, p in ((2, esps), (3, cfgs)) if p[0] != p[1]}
