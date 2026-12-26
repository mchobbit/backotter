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
  linux    make-img.sh packs one layer into two images: img_pair_linux.py, a file of its own because this
           one, which writes the VM platforms' test copies, is a base input of theirs (img-inputs.tsv).

A VM platform's two images are compared whole: the partition table, the boot code, the EFI and the
config partition are in it.
"""

from __future__ import annotations

import argparse
import hashlib
import mmap
import os
import shutil
import sys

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


def check(platform, d):
    rel, tst, lr, lt = image(d), image(d, "test"), listing(d), listing(d, "test")
    if platform == "linux":
        from img_pair_linux import linux_pair
        differs = linux_pair(rel, tst, lr, lt)
    else:
        differs = vm_pair(platform, rel, tst, lr, lt)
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
