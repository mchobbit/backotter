#!/usr/bin/env python3
"""Make the package repositories of a release, for apt and for dnf and zypper (docs/design/distribution.md, "Built (DI6)").

    release_repo.py --when SECONDS --out DIR FILE...

FILE... are the .deb and .rpm files of every version on offer, under their names of release_manifest.py,
each .rpm signed.  DIR must not be there.  It gets:

    DIR/deb/pool/NAME.deb
    DIR/deb/dists/stable/Release                           the user signs it; only InRelease goes on the site
    DIR/deb/dists/stable/main/binary-{amd64,arm64}/        Packages, and by-hash/SHA256/SUM
    DIR/rpm/{x86_64,aarch64}/NAME.rpm
    DIR/rpm/{x86_64,aarch64}/repodata/                     repomd.xml, which the user signs, and
                                                           SUM-{primary,filelists,other}.xml

The packages are hard links where that is possible.  An architecture without a package has a list with
nothing in it, so the same files are signed for every release.  Nothing is compressed: the lists are a few
KB, and zlib's bytes differ from host to host.  SECONDS (since 1970) is the time in the lists; the same
files and SECONDS give the same bytes.

This tool checks no signature: the caller does.  Exit 0 when DIR is made; 1 when a file can't be read or
written; 2 on bad usage or a refusal, with every reason, and nothing written.
"""

import argparse
import hashlib
import io
import lzma
import os
import re
import shutil
import struct
import sys
import tarfile
from email.utils import formatdate
from xml.sax.saxutils import escape, quoteattr

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import release_gpg as RG  # noqa: E402
import release_manifest as RM  # noqa: E402

# DECISION(repo-own-metadata): this tool writes the lists. Alternative: createrepo_c, which no host
# has, and apt-ftparchive. Default, not asked.
# DECISION(repo-names): deb/ has suite and codename "stable" and component "main"; rpm/ has a folder for
# each $basearch. Hard to change once published, as installed source files name them. Default, not asked.
SUITE, COMPONENT = "stable", "main"
FLAGS = {2: "LT", 4: "GT", 8: "EQ", 10: "LE", 12: "GE"}
DUKE = "http://linux.duke.edu/metadata"
XML = '<?xml version="1.0" encoding="UTF-8"?>\n'


def sha(b):
    return hashlib.sha256(b).hexdigest()


# ---- .deb
def control(data):
    """The control file's text of a .deb, all of which is there."""
    at, members = 8, []
    while at < len(data):
        head = data[at:at + 60]
        size = int(head[48:58])
        if size < 0:
            break
        members.append((head[:16].decode().strip().rstrip("/"), data[at + 60:at + 60 + size]))
        at += 60 + size + size % 2
    if data[:8] != b"!<arch>\n" or at != len(data) or [n for n, _ in members] != ["debian-binary", "control.tar.xz", "data.tar.xz"]:
        raise RM.Refused("it isn't a whole .deb")
    with tarfile.open(fileobj=io.BytesIO(members[1][1]), mode="r:xz") as t:
        return t.extractfile("./control").read().decode().rstrip("\n")


def deb(name, data):
    """What a .deb says it is, and its paragraph of Packages."""
    text = control(data)
    f = dict(re.findall(r"^(\S+): (.*)$", text, re.MULTILINE))
    # (Description stays last, as apt-ftparchive has it.)
    head, desc = text.split("\nDescription: ", 1)
    return " ".join((f["Package"], f["Version"], f["Architecture"])), \
        f"{head}\nFilename: pool/{name}\nSize: {len(data)}\nSHA256: {sha(data)}\nDescription: {desc}\n"


def deb_lists(packages, when):
    """{path below deb/: bytes}; PACKAGES is {architecture: [paragraph]}."""
    out, lines = {}, ""
    for arch in RM.ARCHES:
        b, where = "\n".join(packages[arch]).encode(), f"{COMPONENT}/binary-{arch}"
        for n in ("Packages", f"by-hash/SHA256/{sha(b)}"):
            out[f"dists/{SUITE}/{where}/{n}"] = b
        lines += f" {sha(b)} {len(b)} {where}/Packages\n"
    out[f"dists/{SUITE}/Release"] = f"""Origin: BackOtter
Label: BackOtter
Suite: {SUITE}
Codename: {SUITE}
Date: {formatdate(when, usegmt=True)}
Architectures: {' '.join(RM.ARCHES)}
Components: {COMPONENT}
Description: BackOtter's packages
Acquire-By-Hash: yes
SHA256:
{lines}""".encode()
    return out


# ---- .rpm
def values(es):
    """An rpm header's entries as {tag: a text, a list of texts or numbers, or bytes}."""
    out = {}
    for tag, kind, count, b in es:
        if kind in RG.TEXT:
            v = b.decode().split("\0")[:-1]
            out[tag] = v if kind == 8 else v[0]     # (of a translated text, the first is the untranslated one)
        elif kind == 7:
            out[tag] = b
        else:
            out[tag] = list(struct.unpack(f">{count}{' BBHIQ'[kind]}", b))
    return out


def relations(h, names, flags, versions):
    s = ""
    for n, f, v in zip(h.get(names, []), h.get(flags, []), h.get(versions, [])):
        if n.startswith("rpmlib("):     # (what rpm itself must be able to do: dnf doesn't look for it)
            continue
        s += f"      <rpm:entry name={quoteattr(n)}"
        if f & 14:
            epoch, _, rest = v.rpartition(":")
            ver, _, rel = rest.partition("-")
            s += f' flags="{FLAGS[f & 14]}" epoch="{epoch or 0}" ver={quoteattr(ver)}' + (f" rel={quoteattr(rel)}" if rel else "")
        s += "/>\n"
    return s


def rpm(name, data, when):
    """What an .rpm says it is, and its entries in primary, filelists and other."""
    sig, start, main, stop = RG.parts(data)
    sig, h = values(sig), values(main)
    if sha(data[stop:]) != h[5092][0]:
        raise RM.Refused("its files aren't what its header says: it is cut or damaged")
    if RG.RSAHEADER not in sig:
        raise RM.Refused("it isn't signed")
    epoch, what = h.get(1003, [0])[0], f"{h[1000]} {h[1001]} {h[1002]} {h[1022]}"
    files = []
    for i, base, mode, flags in zip(h[1116], h[1117], h[1030], h[1037]):
        path = h[1118][i] + base
        kind = ' type="dir"' if mode & 0o170000 == 0o040000 else ' type="ghost"' if flags & 64 else ""
        files.append((path, f"<file{kind}>{escape(path)}</file>\n"))
    ver = f'<version epoch="{epoch}" ver={quoteattr(h[1001])} rel={quoteattr(h[1002])}/>'
    head = f'<package pkgid="{sha(data)}" name={quoteattr(h[1000])} arch={quoteattr(h[1022])}>\n  {ver}\n'
    primary = f"""<package type="rpm">
  <name>{escape(h[1000])}</name>
  <arch>{escape(h[1022])}</arch>
  {ver}
  <checksum type="sha256" pkgid="YES">{sha(data)}</checksum>
  <summary>{escape(h[1004])}</summary>
  <description>{escape(h[1005])}</description>
  <packager>{escape(h.get(1015, ''))}</packager>
  <url>{escape(h.get(1020, ''))}</url>
  <time file="{when}" build="{h[1006][0]}"/>
  <size package="{len(data)}" installed="{h[1009][0]}" archive="{sig[1007][0]}"/>
  <location href={quoteattr(name)}/>
  <format>
    <rpm:license>{escape(h[1014])}</rpm:license>
    <rpm:vendor>{escape(h.get(1011, ''))}</rpm:vendor>
    <rpm:group>{escape(h.get(1016, 'Unspecified'))}</rpm:group>
    <rpm:buildhost>{escape(h.get(1007, ''))}</rpm:buildhost>
    <rpm:sourcerpm>{escape(h.get(1044, ''))}</rpm:sourcerpm>
    <rpm:header-range start="{start}" end="{stop}"/>
    <rpm:provides>
{relations(h, 1047, 1112, 1113)}    </rpm:provides>
    <rpm:requires>
{relations(h, 1049, 1048, 1050)}    </rpm:requires>
{''.join('    ' + x for p, x in files if p.startswith('/etc/') or 'bin/' in p)}  </format>
</package>
"""
    filelist = "".join("  " + x for _, x in files)
    return f"{epoch}:{what}" if epoch else what, (primary, f"{head}{filelist}</package>\n", f"{head}</package>\n")


def rpm_lists(packages, when):
    """{path below the architecture's folder: bytes}; PACKAGES is [rpm()'s three entries]."""
    out = {}
    md = f'{XML}<repomd xmlns="{DUKE}/repo" xmlns:rpm="{DUKE}/rpm">\n  <revision>{when}</revision>\n'
    for i, (kind, top, space) in enumerate((("primary", "metadata", f'common" xmlns:rpm="{DUKE}/rpm'),
                                            ("filelists", "filelists", "filelists"), ("other", "otherdata", "other"))):
        b = f'{XML}<{top} xmlns="{DUKE}/{space}" packages="{len(packages)}">\n{"".join(p[i] for p in packages)}</{top}>\n'.encode()
        path = f"repodata/{sha(b)}-{kind}.xml"
        out[path] = b
        md += f"""  <data type="{kind}">
    <checksum type="sha256">{sha(b)}</checksum>
    <location href="{path}"/>
    <timestamp>{when}</timestamp>
    <size>{len(b)}</size>
  </data>
"""
    out["repodata/repomd.xml"] = (md + "</repomd>\n").encode()
    return out


# ---- both
def repositories(paths, when):
    """{path below DIR: the bytes, or the path of a package to link there}, or Refused."""
    why, out, seen = [], {}, set()
    debs, rpms = {a: [] for a in RM.ARCHES}, {m: [] for m in RM.RPM_ARCH}
    machine = {a: m for m, a in RM.RPM_ARCH.items()}
    for path in paths:
        name = os.path.basename(path)
        kind, _, arch, ver = RM.what(name) or (None,) * 4
        if kind not in ("deb", "rpm"):
            why.append(f"{path} isn't the name of a release's .deb or .rpm")
            continue
        if name in seen:
            why.append(f"{path}: {name} is given twice")
            continue
        seen.add(name)
        with open(path, "rb") as f:
            data = f.read()
        try:
            if kind == "deb":
                where, want = f"deb/pool/{name}", f"backotter {ver} {arch}"
                what, entry = deb(name, data)
                debs[arch].append((RM.version(ver), entry))
            else:
                where, want = f"rpm/{machine[arch]}/{name}", f"backotter {ver} 1 {machine[arch]}"
                what, entry = rpm(name, data, when)
                rpms[machine[arch]].append((RM.version(ver), entry))
        except RM.Refused as e:
            why += [f"{path}: {x}" for x in e.args]
            continue
        except (ValueError, KeyError, IndexError, AttributeError, struct.error, lzma.LZMAError, EOFError, tarfile.TarError) as e:
            why.append(f"{path} can't be read as a .{kind}: {e!r}")
            continue
        if what != want:
            why.append(f"{path} says inside that it is \"{what}\", not \"{want}\"")
        out[where] = os.path.realpath(path)
    if why:
        raise RM.Refused(*why)
    # (By version, so the order in which they were given doesn't matter.)
    out.update({f"deb/{p}": b for p, b in deb_lists({a: [e for _, e in sorted(x)] for a, x in debs.items()}, when).items()})
    for m, x in rpms.items():
        out.update({f"rpm/{m}/{p}": b for p, b in rpm_lists([e for _, e in sorted(x)], when).items()})
    return out


def make(top, files):
    """TOP whole or not at all."""
    part = top + ".part"
    if os.path.lexists(part):
        shutil.rmtree(part)
    for p, b in files.items():
        p = os.path.join(part, p)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        if isinstance(b, bytes):
            with open(p, "wb") as f:
                f.write(b)
            continue
        try:
            os.link(b, p)
        except OSError:         # (another file system)
            shutil.copy2(b, p)
    os.rename(part, top)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Make the package repositories of a release, unsigned.", allow_abbrev=False)
    ap.add_argument("--when", required=True, type=int, metavar="SECONDS")
    ap.add_argument("--out", required=True, metavar="DIR")
    ap.add_argument("files", nargs="+", metavar="FILE")
    a = ap.parse_args(argv)
    top = a.out.rstrip("/")
    try:
        if os.path.lexists(top):
            raise RM.Refused(f"{top} is there already")
        make(top, repositories(a.files, a.when))
    except RM.Refused as e:
        for x in e.args:
            print(f"release_repo: {x}", file=sys.stderr)
        return 2
    except OSError as e:
        print(f"release_repo: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
