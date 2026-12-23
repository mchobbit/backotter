#!/usr/bin/env python3
"""A rescue image's release image and its test copy are one build (docs/design/img-speed.md, C2).

Usage: img_pair.py copy --platform P --dir DIR    DIR/test/'s image, made from DIR's release image (the
                                                  six VM platforms; img-one.sh's test/build.log)
       img_pair.py check --platform P --dir DIR   DIR's two images: a JSON line (img-one.sh's pair.json,
                                                  the provenance's `pair`), or exit 3 and why not.  It
                                                  only reads

Only the test copy is booted (img-one.sh's modes, ImgTest2), and the release image is what is
published.  So the two may differ only in what this file names, and img-one.sh runs `check` on every
build, full or refresh, before anything boots:

  openbsd, dragonfly, illumos, haiku
           nothing.  The test copy is the release image, byte for byte.
  freebsd, netbsd
           the end of the boot loader's file (BOOT_FILE), which makes the test copy talk on the serial
           port, where boot-test.py listens.  stick/P/boot-tail.release is that end in the release
           image (build.sh writes it) and stick/P/boot-tail.test the test copy's, of the same length.
           `copy` finds the file in the raw image by the size and SHA-256 the release's listing gives
           (in one place, or it refuses) and writes the test's end over the release's.
  linux    make-img.sh packs one layer into two images, and linux_pair names what its --test run may
           make anew: the ids and dates of the image, and the GRUB menu's default, timeout and top two
           entries, which are the serial console's there and the screen's in the release image.

A VM platform's two images are compared whole: the partition table, the boot code, the EFI and the
config partition are in it.  Linux's are compared by their listings and layout (img_inputs.py) and by
what is in the files and partitions that differ; not by where things lie, the partitions' GUIDs, or the
ISO 9660's own volume UUID and file dates.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import mmap
import os
import re
import shutil
import subprocess
import sys
import tempfile

sys.dont_write_bytecode = True      # (stick/ is an input: no __pycache__ in it)
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import img_gpt as G  # noqa: E402
import img_inputs as I  # noqa: E402

Refused = I.Refused
# The boot loader's file, as the tree listing names it, where the test copy's differs.
BOOT_FILE = {"freebsd": "root\t/boot/loader.conf", "netbsd": "root\t/boot.cfg"}


def key(line):
    return "\t".join(line.split("\t")[:2])


def named(keys):
    """Listing keys for a message, at most 8 of them."""
    keys = sorted(keys)
    return ", ".join(k.replace("\t", ":") for k in keys[:8]) + (", ..." if len(keys) > 8 else "")


def image(d, sub=""):
    imgs = sorted(x for x in os.listdir(os.path.join(d, sub)) if x.endswith(".img"))
    if len(imgs) != 1:
        raise Refused(f"not one image in {os.path.join(d, sub)}: {', '.join(imgs) or 'none'}")
    return os.path.join(d, sub, imgs[0])


def listing(d, sub=""):
    p = os.path.join(sub, "os-tree.txt")
    lines = I.read_listing(os.path.join(d, p))
    if not lines:
        raise Refused(f"{p} is {'missing' if lines is None else 'empty'}: that image's tree listing failed")
    return lines


# --- The VM platforms: the test copy is the release image ------------------------------

def tails(platform):
    """The end of the boot loader's file in the release image, and in the test copy."""
    out = []
    for which in ("release", "test"):
        with open(os.path.join(I.stick_dir(), platform, "boot-tail." + which), "rb") as f:
            out.append(f.read())
    if len(out[0]) != len(out[1]) or out[0] == out[1]:
        raise Refused(f"stick/{platform}/boot-tail.release and boot-tail.test have {len(out[0])} and {len(out[1])} "
                      "bytes: they must be as long as each other, and differ")
    return out


def derived(platform, img, lines):
    """The test copy of the release image IMG, whose listing is LINES: its listing, and what is written
    into it, (offset, bytes) or None."""
    if platform not in BOOT_FILE:
        return lines, None
    old, new = tails(platform)
    k = BOOT_FILE[platform]
    i = next((n for n, x in enumerate(lines) if key(x) == k), None)
    if i is None:
        raise Refused(f"the release image's listing has no {named([k])}")
    e = lines[i].split("\t")
    size, found = int(e[5]), []
    with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
        at = m.find(old)
        while at >= 0:
            lo = at + len(old) - size
            if lo >= 0 and hashlib.sha256(m[lo:lo + size]).hexdigest() == e[6]:
                found.append((at, m[lo:at]))
            at = m.find(old, at + 1)
    if len(found) != 1:
        raise Refused(f"the release image has {named([k])}, as its listing has it and ending in "
                      f"stick/{platform}/boot-tail.release, in {len(found)} places, not in one")
    at, head = found[0]
    e[6] = hashlib.sha256(head + new).hexdigest()
    return lines[:i] + ["\t".join(e)] + lines[i + 1:], (at, new)


def copy(platform, d):
    rel, lines = image(d), listing(d)
    want, patch = derived(platform, rel, lines)
    name = os.path.join("test", os.path.basename(rel))
    out = os.path.join(d, name)
    shutil.copyfile(rel, out + ".part")
    if patch:
        with open(out + ".part", "r+b") as f:
            f.seek(patch[0])
            f.write(patch[1])
    os.rename(out + ".part", out)
    with open(os.path.join(d, "test", "os-tree.txt"), "w", encoding="utf-8") as f:
        f.write("".join(x + "\n" for x in want))
    if os.path.exists(os.path.join(d, "room.json")):
        shutil.copyfile(os.path.join(d, "room.json"), os.path.join(d, "test", "room.json"))
    print("The release image" + (f", but for the last {len(patch[1])} bytes of {named([BOOT_FILE[platform]])} "
                                 f"(at byte {patch[0]})" if patch else ", byte for byte"))
    iid = I.image_entry(None, os.path.join(d, "build.log"))["image_id"]
    print(f"Wrote {name} ({os.path.getsize(out) >> 20} MiB)" + (f", image {iid}" if iid else ""))


def difference(a, b, patch):
    """The first byte where file B isn't file A with PATCH in it, or None."""
    at, new = patch or (0, b"")
    off = 0
    with open(a, "rb") as f, open(b, "rb") as g:
        while True:
            x, y = bytearray(f.read(1 << 20)), g.read(1 << 20)
            for i in range(max(at, off), min(at + len(new), off + len(x))):
                x[i - off] = new[i - at]
            if x != y:
                return off + next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y)))
            if not x:
                return None
            off += len(x)


def vm_pair(platform, rel, tst, lr, lt):
    k = BOOT_FILE.get(platform)
    bad = {key(x) for x in set(lr) ^ set(lt)} - {k}
    if bad:
        raise Refused(f"their file systems differ in {len(bad)} entr{'y' if len(bad) == 1 else 'ies'}: {named(bad)}")
    want, patch = derived(platform, rel, lr)
    if lt != want:
        raise Refused("the test copy's listing is not the release's"
                      + (f" with stick/{platform}/boot-tail.test in {named([k])}" if k else ""))
    at = difference(rel, tst, patch)
    if at is not None:
        raise Refused(f"they differ at byte {at}" + (f", not in the end of {named([k])}" if k else ""))
    return {k} if k else set()


# --- Linux: two images of one layer ----------------------------------------------------

# The files of the ISO that make-img.sh makes anew for each image, and what may differ in them.
LINUX_FILES = {
    "/.disk/backotter.json": "the image's id and date and its config partition's serial",
    "/.disk/casper-uuid-generic": "the image's id",
    "/boot.catalog": "the boot images' positions",      # (the EFI one lies after the files: a longer menu moves it)
    "/boot/grub/grub.cfg": "--test's timeout, default and its top two entries' console",
    "/casper/initrd": "the image's id and cpio's inode numbers",
    "/md5sum.txt": "these files' sums",
}
MARKER, CASPER, CATALOG, MENU, INITRD, SUMS = LINUX_FILES
# The top two entries, whose console is the screen in the release image and the serial line in --test's (make-img.sh's
# entry(), "screen" and "text"): each image's own words on their kernel lines, and their video mode.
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


def same_menu(a, b):
    """Whether grub.cfg B, --test's, is A but for `set timeout=`, `set default=` and the top two entries' console.
    (A line of theirs is 4 spaces deep, one in Other Options... 8.)"""
    a, b = a.splitlines(), b.splitlines()
    return len(a) == len(b) and all(
        x == y or (x, y) == (KEEP, TEXT)
        or x.startswith(b"    linux ") and SERIAL in y and x.replace(SCREEN, b"", 1) == y.replace(SERIAL, b"", 1)
        or any(x.startswith(s) and y.startswith(s) for s in (b"set timeout=", b"set default="))
        for x, y in zip(a, b))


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
        MENU: same_menu(files[0][MENU], files[1][MENU]),
        INITRD: initrds[0] == initrds[1],
        # (Its line of the boot catalog, if any, is the stock ISO's.)
        SUMS: same_sums(files, {k[4:] for k in moved} - {CATALOG}),
    }
    why = [f"{p} differs in more than {what}" for p, what in LINUX_FILES.items() if "iso\t" + p in moved and not same[p]]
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


def check(platform, d):
    rel, tst, lr, lt = image(d), image(d, "test"), listing(d), listing(d, "test")
    differs = linux_pair(rel, tst, lr, lt) if platform == "linux" else vm_pair(platform, rel, tst, lr, lt)
    return {"platform": platform, "release_sha256": I.sha256_file(rel), "test_sha256": I.sha256_file(tst),
            "entries": len(lr), "differs": sorted(k.replace("\t", ":") for k in differs)}


def main(argv=None):
    ap = argparse.ArgumentParser(prog="img_pair.py")
    ap.add_argument("cmd", choices=("copy", "check"))
    ap.add_argument("--platform", required=True, choices=I.PLATFORMS)
    ap.add_argument("--dir", required=True)
    a = ap.parse_args(argv)
    try:
        if a.cmd == "check":
            print(I.canon(check(a.platform, a.dir)))
        elif a.platform == "linux":
            ap.error("copy: Linux's test copy is make-img.sh --test's")
        else:
            copy(a.platform, a.dir)
    except (Refused, G.Refused, OSError, ValueError, KeyError) as e:
        print(f"img_pair: {e if not isinstance(e, KeyError) else f'no {e}'}", file=sys.stderr)
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
