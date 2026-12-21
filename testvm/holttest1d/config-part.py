#!/usr/bin/env python3
"""Put a machine's system.json on a rescue image's config partition, in a
throwaway overlay (HoltTest1's HT_VARIANT=rescue: docs/design/rescue-tui.md,
RT14).

Usage: config-part.py OVERLAY --layout FILE --hostname NAME --repo-url URL
                      [--repo-id ID] [--install-id UUID] [--out FILE]

OVERLAY is a qcow2 overlay made just now over a raw rescue image (its backing
file, which is only read): the partition holding the BACKOTTER FAT (the one
with backotter/stick.json; partition 3 of the Linux image's GPT, slice 3 of
the FreeBSD image's MBR) is read from the backing file, the machine's
directory backotter/machines/INSTALL_ID/ written into a copy of it with
mtools, system.json and its .sha256 there as the backup tool writes them
(stick-config.md, "system.json"), and only the 64 KiB pieces that changed are
written into OVERLAY (qemu-io).  The image itself never changes, and the FAT's
volume serial and label stay the image's, so bko-holt's `stick --json` takes
the partition as the stick's own (stick.rs's check_identity).  An overlay
whose partition already differs from the image's is refused: the writer's
reads come from the image.

system.json: format backotter-system, schema 1, the machine's INSTALL_ID
(--install-id, else a new random one), NAME as its hostname (the backup's
snapshots' own, which bko-rescue's Snapshot screen lists the machine's by),
the os from the layout's, backup.repository {kind local, url URL} (an
absolute path; rest: and sftp: are taken as they are, with their kind),
--repo-id as its repository_id (rustic's `cat config` id; none: null, which
bko-rescue doesn't compare), credential prompt, and FILE, the source's dump
(bko-holt dump's layout.json), as its layout.  --out writes the system.json
there too, for the run's logs.  Prints the install ID.

Needs: python3, qemu-img, qemu-io, mtools (mmd, mcopy, mdir).  Exit 0 when
the overlay holds the new files; 1 with the reason on standard error.
"""

import argparse
import datetime
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import uuid

CHUNK = 64 * 1024
MACHINES = "backotter/machines"
# The GPT partition types and MBR ids a FAT config partition can have.
GPT_BASIC_DATA = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"
GPT_ESP = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"
MBR_FAT = {0x01, 0x04, 0x06, 0x0B, 0x0C, 0x0E, 0xEF}


def die(msg):
    sys.stderr.write("config-part: %s\n" % msg)
    sys.exit(1)


def run(argv, **kw):
    r = subprocess.run(argv, capture_output=True, text=True, **kw)
    if r.returncode != 0:
        die("%s: exit %d: %s" % (" ".join(argv[:3]), r.returncode, (r.stderr or r.stdout).strip()[-400:]))
    return r.stdout


def guid(b):
    """A GPT GUID's text from its 16 bytes (mixed endian)."""
    a, b2, c = struct.unpack("<IHH", b[:8])
    return "%08X-%04X-%04X-%s-%s" % (a, b2, c, b[8:10].hex().upper(), b[10:16].hex().upper())


def partitions(f):
    """(number, first byte, length in bytes) of each GPT or MBR partition
    that could hold a FAT, in table order."""
    f.seek(0)
    mbr = f.read(512)
    if len(mbr) < 512 or mbr[510:512] != b"\x55\xaa":
        die("the image has no partition table (no MBR signature)")
    ents = [struct.unpack("<B3sB3sII", mbr[446 + 16 * i:462 + 16 * i]) for i in range(4)]
    if any(e[2] == 0xEE for e in ents):
        f.seek(512)
        hdr = f.read(92)
        if hdr[:8] != b"EFI PART":
            die("the protective MBR has no GPT header after it")
        lba, count, size = struct.unpack("<QII", hdr[72:88])
        f.seek(lba * 512)
        table = f.read(count * size)
        out = []
        for i in range(count):
            e = table[i * size:(i + 1) * size]
            t = guid(e[:16])
            first, last = struct.unpack("<QQ", e[32:48])
            if t in (GPT_BASIC_DATA, GPT_ESP) and last >= first:
                out.append((i + 1, first * 512, (last - first + 1) * 512))
        return out
    return [(i + 1, e[4] * 512, e[5] * 512) for i, e in enumerate(ents) if e[2] in MBR_FAT and e[5]]


def is_config(img_part):
    r = subprocess.run(["mdir", "-i", img_part, "::/backotter/stick.json"], capture_output=True,
                       env=dict(os.environ, MTOOLS_SKIP_CHECK="1"))
    return r.returncode == 0


def backing(overlay):
    info = json.loads(run(["qemu-img", "info", "--output=json", overlay]))
    if info.get("format") != "qcow2":
        die("%s is %s, not a qcow2 overlay" % (overlay, info.get("format")))
    b = info.get("full-backing-filename") or info.get("backing-filename")
    if not b:
        die("%s has no backing file" % overlay)
    if not os.path.isabs(b):
        b = os.path.join(os.path.dirname(os.path.abspath(overlay)), b)
    fmt = info.get("backing-filename-format")
    if fmt not in (None, "raw"):
        die("%s's backing file is %s, not raw" % (overlay, fmt))
    return b


def system_doc(a, install_id):
    with open(a.layout, "rb") as f:
        layout = json.loads(f.read())
    os_ = layout.get("os") or {}
    url = a.repo_url
    kind = "local" if url.startswith("/") else "rest" if url.startswith("rest:") else "sftp" if url.startswith("sftp://") else None
    if kind is None:
        die("--repo-url: an absolute path, rest:... or sftp://..., not %s" % url)
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    return {
        "format": "backotter-system", "schema": 1, "sequence": 1, "written": now,
        "written_by": "testvm/holttest1d/config-part.py",
        "machine": {"install_id": install_id, "hostname": a.hostname, "dmi": {"system_uuid": None}},
        "os": {"id": os_.get("id"), "version_id": os_.get("version_id")},
        "backup": {"engine": "rustic", "repository": {"kind": kind, "url": url},
                   "repository_id": a.repo_id or None, "credential": {"kind": "prompt"}},
        "requirements": {"zfs_features": [], "kernel_modules": []},
        "layout": layout,
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("overlay")
    ap.add_argument("--layout", required=True)
    ap.add_argument("--hostname", required=True)
    ap.add_argument("--repo-url", required=True)
    ap.add_argument("--repo-id")
    ap.add_argument("--install-id")
    ap.add_argument("--out")
    a = ap.parse_args()
    for c in ("qemu-img", "qemu-io", "mmd", "mcopy", "mdir"):
        if not shutil.which(c):
            die("missing %s" % c)
    install_id = a.install_id or str(uuid.uuid4())
    try:
        if str(uuid.UUID(install_id)) != install_id.lower():
            raise ValueError
    except ValueError:
        die("--install-id: a UUID, not %s" % install_id)
    base = backing(a.overlay)
    body = (json.dumps(system_doc(a, install_id), indent=2) + "\n").encode()
    with open(base, "rb") as f:
        parts = partitions(f)
        work = tempfile.mkdtemp(prefix="config-part-")
        try:
            found = None
            for num, start, length in parts:
                if length > 2 << 30:
                    continue
                p = os.path.join(work, "part-%d.img" % num)
                f.seek(start)
                with open(p, "wb") as o:
                    left = length
                    while left:
                        b = f.read(min(left, 16 << 20))
                        if not b:
                            die("the image ends inside partition %d" % num)
                        o.write(b)
                        left -= len(b)
                if is_config(p):
                    found = (num, start, length, p)
                    break
                os.remove(p)
            if not found:
                die("no partition of %s holds a BACKOTTER config partition (backotter/stick.json)" % base)
            num, start, length, p = found
            # The overlay's copy must still be the image's (it is read from the image).
            # (qemu-img map: depth 0 is a range the overlay itself holds.)
            for e in json.loads(run(["qemu-img", "map", "--output=json", a.overlay])):
                if e.get("depth") == 0 and e["start"] < start + length and start < e["start"] + e["length"] and (e.get("data") or e.get("zero")):
                    die("%s already holds writes of its own in partition %d: make a new overlay" % (a.overlay, num))
            orig = p + ".orig"
            shutil.copyfile(p, orig)
            env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
            d = "::/%s/%s" % (MACHINES, install_id)
            mk = subprocess.run(["mmd", "-i", p, "::/" + MACHINES], capture_output=True, env=env)
            if mk.returncode != 0 and subprocess.run(["mdir", "-i", p, "::/" + MACHINES], capture_output=True, env=env).returncode != 0:
                die("the config partition has no %s/ and it can't be made: %s" % (MACHINES, mk.stderr.decode(errors="replace").strip()))
            run(["mmd", "-i", p, d], env=env)
            sj = os.path.join(work, "system.json")
            with open(sj, "wb") as o:
                o.write(body)
            with open(sj + ".sha256", "w") as o:
                o.write("%s  system.json\n" % hashlib.sha256(body).hexdigest())
            run(["mcopy", "-i", p, sj, sj + ".sha256", d + "/"], env=env)
            # The pieces that changed, each into the overlay at its offset.
            cmds = []
            with open(orig, "rb") as x, open(p, "rb") as y:
                off = 0
                while True:
                    bx, by = x.read(CHUNK), y.read(CHUNK)
                    if not by:
                        break
                    if bx != by:
                        c = os.path.join(work, "chunk-%d" % off)
                        with open(c, "wb") as o:
                            o.write(by)
                        cmds += ["-c", "write -q -s %s %d %d" % (c, start + off, len(by))]
                    off += len(by)
            if not cmds:
                die("mtools changed nothing on the config partition")
            run(["qemu-io", "-f", "qcow2"] + cmds + [a.overlay])
            # Read back through QEMU: the file is there, its bytes ours.
            back = os.path.join(work, "back.img")
            run(["qemu-img", "convert", "-O", "raw", "--image-opts",
                 "driver=raw,offset=%d,size=%d,file.driver=qcow2,file.file.driver=file,file.file.filename=%s"
                 % (start, length, os.path.abspath(a.overlay).replace(",", ",,")), back])
            with open(back, "rb") as bk, open(p, "rb") as want:
                while True:
                    w = want.read(16 << 20)
                    if not w:
                        break
                    if bk.read(len(w)) != w:
                        die("the overlay's partition %d isn't what was written" % num)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    if a.out:
        with open(a.out, "wb") as o:
            o.write(body)
    print(install_id)
    return 0


if __name__ == "__main__":
    sys.exit(main())
