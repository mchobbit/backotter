#!/usr/bin/env python3
"""Write latest.json, the manifest of a release (docs/design/distribution.md, "Built (DI3)").

    release_manifest.py --version X.Y.Z --date YYYY-MM-DDTHH:MM:SSZ (--first | --previous FILE [--previous FILE]...)
                        [--no-image ARCH]... --out FILE DIR

DIR holds the release's files, and SHA256SUMS ("HASH  NAME" lines), and nothing else:

    backotter-backup-V-linux-{amd64,arm64}.tar      backotter-live-linux-I-{amd64,arm64}.img
    backotter_V_{amd64,arm64}.deb                   backotter-live-{freebsd,netbsd,openbsd,dragonfly,
    backotter-V-1.{x86_64,aarch64}.rpm                  illumos,haiku}-I-amd64.img.xz

V is --version; an image's version I may be another.  SHA256SUMS may be backup-tarball.sh's lines
and img-publish-host.sh's put together: a line for a file that isn't in DIR is ignored.

The release's number is 1 with --first, for the very first signing only.  Else give --previous for
every manifest that the user signed, published or not: the number is the highest one's plus 1.  This
tool can't check their signatures: the caller does so first.  Once signed, a name keeps its bytes: a
file that is built again needs a new version.

Each architecture needs its .tar, .deb and .rpm, and a Linux image or --no-image ARCH.  Each
bko-backup must hold this tree's backup/release-keys, with its two public keys: nobody could
upgrade from a release without them.  And a .deb and an .rpm must hold the .tar's programs.

The same files and options give the same bytes.  Nothing is signed here: the user does that, on a
computer that is offline (docs/release-keys.md).  Exit 0 when FILE is written; 1 when a file can't be
read or written; 2 on bad usage or a refusal, with every reason, and nothing written.
"""

import argparse
import base64
import datetime
import hashlib
import io
import json
import lzma
import os
import re
import sys
import tarfile

KEYS = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "backup", "release-keys")
SITE = "https://kotter.dev/release"
# DECISION(release-image-address): the images are files of this repository's GitHub releases, one tag
# (vX.Y.Z) for each image version. Alternative: a repository of their own. Default, not asked.
IMAGES = "https://github.com/mchobbit/backotter/releases/download"

FORMAT, SCHEMA = "backotter-release", 1
KINDS = ("tar", "deb", "rpm", "image")
BUNDLE = KINDS[:3]
ARCHES = ("amd64", "arm64")
PROGRAMS = ("bko-backup", "bko-holt", "rustic-bko")
RPM_ARCH = {"x86_64": "amd64", "aarch64": "arm64"}
TOO_BIG = 2 << 30               # GitHub takes files under 2 GiB
XZ = b"\xfd7zXZ\0"
V = r"(?P<v>(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2})"
NAMES = tuple((kind, re.compile(rx + r"\Z")) for kind, rx in (
    ("tar", rf"backotter-backup-{V}-(?P<p>linux)-(?P<a>amd64|arm64)\.tar"),
    ("deb", rf"backotter_{V}_(?P<a>amd64|arm64)\.deb"),
    ("rpm", rf"backotter-{V}-1\.(?P<a>x86_64|aarch64)\.rpm"),
    ("image", rf"backotter-live-(?P<p>linux)-{V}-(?P<a>amd64|arm64)\.img"),
    ("image", rf"backotter-live-(?P<p>freebsd|netbsd|openbsd|dragonfly|illumos|haiku)-{V}-(?P<a>amd64)\.img\.xz")))


class Refused(Exception):
    """Its args are the reasons."""


def version(text):
    """X.Y.Z as three numbers, or None."""
    if not re.fullmatch(V, text, re.ASCII):
        return None
    parts = tuple(int(x) for x in text.split("."))
    return parts if max(parts) < 1 << 32 else None


def is_time(text):
    try:
        return datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").strftime("%Y-%m-%dT%H:%M:%SZ") == text
    except ValueError:
        return False


def is_key(text):
    """Whether TEXT is a minisign public key: its kind (Ed25519 or SLH-DSA), its number and the key."""
    try:
        raw = base64.b64decode(text, validate=True)
    except ValueError:
        return False
    return len(raw) == 42 and raw[:2] in (b"Ed", b"SL")


def public_keys(data):
    """backup/release-keys's two keys, as "main KEY" and "spare KEY".  bko-backup takes a file with a
    mistake in it as one without keys, so each must be one that it can read (release/keys.rs)."""
    lines = [x for x in data.decode("ascii", "replace").splitlines() if x and not x.startswith("#")]
    keys = {m[1]: m[2] for m in (re.fullmatch(r"(main|spare) ([A-Za-z0-9+/]+=*)", x) for x in lines) if m}
    if len(lines) != 2 or set(keys) != {"main", "spare"} or keys["main"] == keys["spare"] or not all(map(is_key, keys.values())):
        raise Refused(f"{KEYS} doesn't have the two public keys, main and spare: no release can be made without them (docs/release-keys.md)")
    return [f"{k} {keys[k]}" for k in ("main", "spare")]


def what(name):
    """A file's kind, platform, architecture and version, by its name; None for another file's."""
    for kind, rx in NAMES:
        m = rx.match(name)
        if m and version(m["v"]):
            g = m.groupdict()
            return kind, g.get("p", "linux"), RPM_ARCH.get(g["a"], g["a"]), g["v"]
    return None


def url(kind, ver, name):
    return f"{IMAGES}/v{ver}/{name}" if kind == "image" else f"{SITE}/{ver}/{name}"


def read(path, keep):
    """A file's size, its SHA-256, and its bytes if KEEP."""
    h, size, parts = hashlib.sha256(), 0, []
    with open(path, "rb") as f:
        while part := f.read(1 << 20):
            h.update(part)
            size += len(part)
            if keep:
                parts.append(part)
    return size, h.hexdigest(), b"".join(parts)


def sums(path):
    """SHA256SUMS: {name: [each sum it is given]}."""
    out = {}
    with open(path, encoding="ascii", errors="replace") as f:
        for line in f.read().splitlines():
            m = re.fullmatch(r"([0-9a-f]{64}) [ *](\S+)", line)
            if not m:
                raise Refused(f"{path} has a line that isn't \"HASH  NAME\": {line!r}")
            out.setdefault(m[2], []).append(m[1])
    return out


def programs(data, name, arch):
    """The three programs of a tarball, by name."""
    out = {}
    try:
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as t:
            members = t.getmembers()
            for p in PROGRAMS:
                found = [m for m in members if m.name == f"{name[:-len('.tar')]}/linux-{arch}/{p}"]
                if len(found) != 1 or not found[0].isreg() or not found[0].size:
                    raise Refused(f"{name} doesn't hold one linux-{arch}/{p}")
                out[p] = t.extractfile(found[0]).read()
    except tarfile.TarError as e:
        raise Refused(f"{name} isn't a whole tarball: {e}") from None
    return out


def lacks(data, want):
    """Which programs of WANT aren't, byte for byte, in one of the xz streams of a .deb or .rpm."""
    left, at = dict(want), data.find(XZ)
    while left and at >= 0:
        d = lzma.LZMADecompressor(lzma.FORMAT_XZ)
        try:
            inside = d.decompress(memoryview(data)[at:])
        except lzma.LZMAError:
            inside = b""        # (these six bytes only looked like a header)
        if d.eof:
            left = {p: b for p, b in left.items() if b not in inside}
        at = data.find(XZ, at + 1)
    return sorted(left)


def previous(path):
    """A signed manifest's number, version and {name: {(size, sha256)}}."""
    try:
        with open(path, "rb") as f:
            doc = json.loads(f.read())
        if doc["format"] != FORMAT or doc["schema"] != SCHEMA:
            raise ValueError
        number, ver = doc["number"], version(doc["version"])
        if type(number) is not int or number < 1 or ver is None:
            raise ValueError
        return number, ver, {x["name"]: {(x["size"], x["sha256"])} for x in doc["files"]}
    except (ValueError, KeyError, TypeError):
        raise Refused(f"{path} isn't a {FORMAT} manifest of schema {SCHEMA}") from None


def together(signed):
    """previous()'s answers as one: the highest number, its version, and all names."""
    number, ver, _ = max(signed, key=lambda s: s[0])
    return number, ver, {n: set().union(*(s[2].get(n, ()) for s in signed)) for s in signed for n in s[2]}


def manifest(ver, date, prev, no_image, folder):
    """The manifest of FOLDER's files, or Refused.  PREV is together()'s, or None."""
    why = []
    with open(KEYS, "rb") as f:
        shipped = f.read()
    keys = public_keys(shipped)
    if prev and prev[1] > version(ver):
        why.append(f"version {ver} is lower than the last signed one, {'.'.join(map(str, prev[1]))}")
    names = sorted(os.listdir(folder))
    if "SHA256SUMS" not in names:
        raise Refused(f"{folder} has no SHA256SUMS")
    listed, files, held = sums(os.path.join(folder, "SHA256SUMS")), {}, {}
    for name in names:
        path, w = os.path.join(folder, name), what(name)
        if os.path.islink(path) or not os.path.isfile(path):
            why.append(f"{name!r} is a link, a folder or a special file")
        elif name == "SHA256SUMS":
            pass
        elif w is None or (w[0] in BUNDLE and w[3] != ver):
            why.append(f"{name!r} isn't the name of a file of release {ver}")
        elif w[:3] in files:
            why.append(f"{name} and {files[w[:3]]['name']} are the same kind of file, for the same system")
        else:
            size, digest, data = read(path, w[0] in BUNDLE)
            files[w[:3]] = {"kind": w[0], "platform": w[1], "arch": w[2], "version": w[3], "name": name,
                            "size": size, "sha256": digest, "url": url(w[0], w[3], name)}
            held[w[0], w[2]] = data
            if listed.get(name) != [digest]:
                n = len(listed.get(name, ()))
                why.append(f"{name} isn't what SHA256SUMS says" if n == 1 else f"{name} has {n} lines in SHA256SUMS, not one")
            if not 0 < size < TOO_BIG:
                why.append(f"{name} is {size} bytes: it must be more than 0 and less than 2 GiB")
            if prev and prev[2].get(name, {(size, digest)}) != {(size, digest)}:
                why.append(f"{name} was signed before with other bytes: a file that is built again needs a new version")
    arches = sorted({"amd64"} | {a for _, _, a in files})
    for a in arches:
        missing = [k for k in BUNDLE if (k, "linux", a) not in files]
        if missing:
            why.append(f"no {a} file of kind {', '.join(missing)}")
        if (("image", "linux", a) in files) == (a in no_image):
            why.append(f"--no-image {a}, and there is a Linux image for it" if a in no_image else
                       f"no Linux image for {a}: add it, or say --no-image {a}")
        if "tar" in missing:
            continue
        try:
            want = programs(held["tar", a], files["tar", "linux", a]["name"], a)
        except Refused as e:
            why += e.args
            continue
        if shipped not in want["bko-backup"]:
            why.append(f"the {a} tarball's bko-backup wasn't built with this {KEYS}")
        for k in BUNDLE[1:]:
            other = lacks(held[k, a], want) if k not in missing else []
            if other:
                why.append(f"{files[k, 'linux', a]['name']} doesn't hold the tarball's {', '.join(other)}")
    why += [f"--no-image {a}, and there is nothing for {a}" for a in sorted(set(no_image) - set(arches))]
    if why:
        raise Refused(*why)
    order = sorted(files, key=lambda w: (KINDS.index(w[0]), w[1] != "linux", w[1], w[2]))
    return {"format": FORMAT, "schema": SCHEMA, "number": prev[0] + 1 if prev else 1, "version": ver, "date": date,
            "files": [files[w] for w in order], "no_image": sorted(set(no_image)), "keys": keys}


def render(doc):
    return (json.dumps(doc, indent=1) + "\n").encode("ascii")


def write(path, data):
    """PATH whole or not at all; the same bytes may be there already."""
    if os.path.lexists(path):
        with open(path, "rb") as f:
            if f.read() == data:
                return
        raise Refused(f"{path} is there already, with other bytes")
    part = path + ".part"
    try:
        with open(part, "wb") as f:
            f.write(data)
        os.rename(part, path)
    except OSError:
        if os.path.exists(part):
            os.unlink(part)
        raise


def main(argv=None):
    ap = argparse.ArgumentParser(description="Write the manifest of a release.", allow_abbrev=False)
    ap.add_argument("--version", required=True, metavar="X.Y.Z")
    ap.add_argument("--date", required=True, metavar="YYYY-MM-DDTHH:MM:SSZ")
    n = ap.add_mutually_exclusive_group(required=True)
    n.add_argument("--first", action="store_true", help="the very first signing: number 1")
    n.add_argument("--previous", action="append", metavar="FILE", help="a manifest that was signed: give each one")
    ap.add_argument("--no-image", action="append", default=[], choices=ARCHES)
    ap.add_argument("--out", required=True, metavar="FILE")
    ap.add_argument("dir", metavar="DIR")
    a = ap.parse_args(argv)
    if not version(a.version):
        ap.error(f"--version X.Y.Z, digits, not {a.version!r}")
    if not is_time(a.date):
        ap.error(f"--date YYYY-MM-DDTHH:MM:SSZ, not {a.date!r}")
    try:
        if os.path.realpath(os.path.dirname(a.out) or ".") == os.path.realpath(a.dir):
            raise Refused(f"--out {a.out} is in {a.dir}, which holds the release's files alone")
        prev = together([previous(p) for p in a.previous]) if a.previous else None
        doc = manifest(a.version, a.date, prev, a.no_image, a.dir)
        write(a.out, render(doc))
    except Refused as e:
        for x in e.args:
            print(f"release_manifest: {x}", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"release_manifest: {e}", file=sys.stderr)
        return 1
    print(f"{a.out}: release {doc['number']}, version {doc['version']}, {len(doc['files'])} files; public keys:")
    for k in doc["keys"]:
        print(f"  {k}")
    print("Now the user signs it (docs/release-keys.md, \"Sign a release\").")
    return 0


if __name__ == "__main__":
    sys.exit(main())
