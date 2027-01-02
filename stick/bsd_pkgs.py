#!/usr/bin/env python3
"""The packages with the tools that a BSD's base system lacks, for its rescue image: bash,
bash-completion, ddrescue, nano, rsync and smartmontools' smartctl, and the libraries they need
(ifconfig, ping and less are in every base).  Each platform.conf's fetch runs this on the build
host; stick/bsd/tools.sh puts them into the image.

Usage: bsd_pkgs.py PLATFORM MEDIA_DIR      (freebsd, netbsd, openbsd or dragonfly)

It reads the system's own package index, afresh every time, so an image gets today's versions
with their security fixes; finds what the wanted packages depend on; and downloads each into
MEDIA_DIR/tools/, unless the file there is already the index's.  Every file is checked by the
index's checksum.  A server that can't be reached, or is in trouble, ends the run: no older
version is taken in its place.  Who vouches for the index:
  freebsd    FreeBSD's package key (its fingerprint is below)
  openbsd    OpenBSD's package key for the release (below)
  netbsd     nobody: NetBSD signs its sets, but not its packages.  HTTPS only.
  dragonfly  nobody: DragonFly signs nothing.  HTTPS only, as for its image.

MEDIA_DIR/tools/tools.list has a line for each package, its fields split by spaces:
  NAME VERSION FILE SHA256 URL ONLY
ONLY is "-", or what to take from the package, joined by commas (see `only` below).
On stdout: the names of tools.list and of the packages, relative to MEDIA_DIR, for MEDIA (so
they count in the image's base digest).  Files of older versions stay there, named nowhere.

Needs Python 3.11, openssl, and zstd for FreeBSD's index.
"""

import base64
import bz2
import gzip
import hashlib
import http.client
import io
import json
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request

# want       the tools; NAME--FLAVOUR asks for that flavour (OpenBSD).  ddrescue is GNU's
#            everywhere (Ubuntu's gddrescue), not dd_rescue.
# leave_out  dependencies the image doesn't need or has already, in its own version.
# only       packages of which just these paths are taken (a directory: all in it).
#            Of smartmontools: smartctl, which has its drive database built in.  Not smartd and
#            what starts it or runs daily, nor the database's update script, as / is read-only.
TABLE = {
    "freebsd": {
        "kind": "pkg",
        "url": "https://pkg.freebsd.org/FreeBSD:15:amd64/quarterly",
        # SHA-256 of the key file, as in FreeBSD's /usr/share/keys/pkg/trusted.
        "key": "b0170035af3acc5f3f3ae1859dc717101b4e6c1d0a794ad554928ca0cbb2f438",
        "want": ["bash", "bash-completion", "ddrescue", "nano", "rsync", "smartmontools"],
        "leave_out": ["indexinfo"],     # only makes the index of the info pages, which stay out
        "only": {"smartmontools": ["usr/local/sbin/smartctl", "usr/local/share/man/man8/smartctl.8.gz",
                                   "usr/local/share/licenses"]},
    },
    "dragonfly": {
        "kind": "pkg",
        "url": "https://mirror-master.dragonflybsd.org/dports/dragonfly:6.4:x86:64/LATEST",
        "key": None,
        "want": ["bash", "bash-completion", "ddrescue", "nano", "rsync", "smartmontools"],
        # The official image has older ones, which its own programs (git, curl, pkg) use.
        "leave_out": ["indexinfo", "gettext-runtime", "ncurses"],
        # It has an older OpenSSL too: only the library that rsync needs, under its own name.
        "only": {"openssl": ["usr/local/lib/libcrypto.so.17", "usr/local/share/licenses"],
                 "smartmontools": ["usr/local/sbin/smartctl", "usr/local/share/man/man8/smartctl.8.gz",
                                   "usr/local/share/licenses"]},
    },
    "netbsd": {
        "kind": "pkgsrc",
        "url": "https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/x86_64",
        "release": "11.0",              # 11.1 uses 11.0's packages
        "want": ["bash", "bash-completion", "ddrescue", "nano", "rsync", "smartmontools"],
        "leave_out": [],
        "only": {"smartmontools": ["usr/pkg/sbin/smartctl", "usr/pkg/man/man8/smartctl.8"]},
    },
    "openbsd": {
        "kind": "openbsd",
        # Newest first: -stable has the packages with fixes since the release.
        "urls": ["https://cdn.openbsd.org/pub/OpenBSD/8.0/packages-stable/amd64",
                 "https://cdn.openbsd.org/pub/OpenBSD/8.0/packages/amd64"],
        # From https://www.openbsd.org/80.html; base80.tgz's /etc/signify/openbsd-80-pkg.pub.
        "key": "RWRspL7ERnSFIscdEvBwVySymWNopP+CEZHbaB3IMJIt0bUXGBuIfUqC",
        # rsync's minimal flavour needs the base's libraries only.
        "want": ["bash", "bash-completion", "ddrescue", "nano", "rsync--minimal", "smartmontools"],
        "leave_out": [],
        "only": {"smartmontools": ["usr/local/sbin/smartctl", "usr/local/man/man8/smartctl.8"]},
    },
}


class Refused(Exception):
    pass


class Unreachable(Refused):
    """A download that failed, but not because the file isn't there: it says nothing about the
    packages, so nothing else is tried in its place."""


class HttpsOnly(urllib.request.HTTPRedirectHandler):
    """Follows a redirect to https alone: for NetBSD and DragonFly, HTTPS is all the protection there is."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if not newurl.startswith("https://"):
            raise Unreachable(f"{req.full_url} sends us to {newurl}, which isn't https")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def say(*words):
    print(*words, file=sys.stderr, flush=True)


def get(url):
    """URL's bytes.  Refused when it isn't there (404), Unreachable when it can't be had."""
    opener = urllib.request.build_opener(HttpsOnly)
    for left in (2, 1, 0):
        try:
            with opener.open(urllib.request.Request(url, headers={"User-Agent": "bsd_pkgs"}), timeout=120) as r:
                return r.read()
        except (OSError, http.client.HTTPException) as e:      # the second: one cut short, for one
            code, why = getattr(e, "code", 0), f"couldn't download {url}: {e}"
            if code == 404:
                raise Refused(why) from None
            if left == 0 or code == 403:
                raise Unreachable(why) from None
            time.sleep(3)


def safe(word, what):
    """WORD from a downloaded index, which is to be a file name or a field of tools.list."""
    if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9._+,~-]*", word):
        raise Refused(f"{what} has an odd name or version: {word!r}")
    return word


# --- Versions (pkgsrc's rules, which do for the others' plain ones) ---------------------

def version_key(v):
    """V as a list that compares as pkgsrc's versions do: 1.0rc1 < 1.0 < 1.0nb1 < 1.0a < 1.1."""
    v, _, nb = v.partition("nb")
    out = []
    for num, word, dot, letter in re.findall(r"(\d+)|(alpha|beta|pre|rc|pl)|([._])|([a-z])", v.lower()):
        if num:
            out.append(int(num))
        elif word:
            out.append({"alpha": -3, "beta": -2, "pre": -1, "rc": -1, "pl": 0}[word])
        elif dot:
            out.append(0)
        else:
            out += [0, ord(letter) - 96]
    return out, int(nb) if nb.isdigit() else 0


def version_cmp(a, b):
    (a, an), (b, bn) = version_key(a), version_key(b)
    n = max(len(a), len(b))
    a, b = (a + [0] * (n - len(a)), an), (b + [0] * (n - len(b)), bn)
    return (a > b) - (a < b)


def newest(versions):
    best = None
    for v in versions:
        if best is None or version_cmp(v, best) > 0:
            best = v
    return best


def read_pattern(p):
    """A dependency pattern, NAME-[0-9]*, NAME-* or NAME>=1<2: (NAME, [(operator, version)])."""
    m = re.fullmatch(r"([A-Za-z0-9_][A-Za-z0-9_.+-]*?)(?:-\[0-9\]\*|-\*|-?((?:(?:[<>]=?|=)[A-Za-z0-9._]+)+))", p)
    if not m:
        raise Refused(f"can't read the dependency {p!r}")
    return m.group(1), re.findall(r"([<>]=?|=)([A-Za-z0-9._]+)", m.group(2) or "")


def fits(version, bounds):
    ok = {"<": lambda c: c < 0, "<=": lambda c: c <= 0, "=": lambda c: c == 0, ">=": lambda c: c >= 0, ">": lambda c: c > 0}
    return all(ok[op](version_cmp(version, v)) for op, v in bounds)


# --- Signatures and checksums -------------------------------------------------------------

def openssl(args, **files):
    """Run openssl with ARGS, in which {NAME} is a file holding FILES[NAME]; whether it ended with 0."""
    with tempfile.TemporaryDirectory() as t:
        for n, data in files.items():
            with open(os.path.join(t, n), "wb") as f:
                f.write(data)
        cmd = ["openssl"] + [a.format(**{n: os.path.join(t, n) for n in files}) for a in args]
        try:
            return subprocess.run(cmd, stdin=subprocess.DEVNULL, capture_output=True).returncode == 0
        except FileNotFoundError:
            raise Refused("openssl is missing") from None


def signify_open(data, key):
    """The signed text in DATA (signify -V -e's input), checked with KEY, a public key's base64 line."""
    lines = data.split(b"\n", 2)
    try:
        pub, sig = base64.b64decode(key, validate=True), base64.b64decode(lines[1], validate=True)
    except (IndexError, ValueError):
        raise Refused("it isn't a signify file") from None
    if len(lines) != 3 or len(pub) != 42 or len(sig) != 74 or pub[:2] != b"Ed" or sig[:10] != pub[:10]:
        raise Refused("it is signed by another key")
    # An Ed25519 key as openssl reads it: a fixed header (RFC 8410) and the 32 bytes.
    der = bytes.fromhex("302a300506032b6570032100") + pub[10:]
    if not openssl(["pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", "{key}", "-rawin", "-in", "{msg}",
                    "-sigfile", "{sig}"], key=der, msg=lines[2], sig=sig[10:]):
        raise Refused("its signature is wrong")
    return lines[2].decode()


def pkg_base32(b):
    """pkg(8)'s own base 32: its own alphabet, the low bits first."""
    out, x, n = "", 0, 0
    for c in b:
        x |= c << n
        n += 8
        while n >= 5:
            out += "ybndrfg8ejkmcpqxot1uwisza345h769"[x & 31]
            x >>= 5
            n -= 5
    return out + ("ybndrfg8ejkmcpqxot1uwisza345h769"[x & 31] if n else "")


def sum_ok(data, want):
    """Whether DATA has the checksum WANT: (kind, text)."""
    kind, text = want
    if kind == "pkg":       # "2$2$X" or "2$X": BLAKE2b in base 32
        m = re.fullmatch(r"2\$(?:2\$)?([a-z0-9]+)", text)
        return bool(m) and pkg_base32(hashlib.blake2b(data).digest()) == m.group(1)
    if kind == "sha256-base64":
        return base64.b64encode(hashlib.sha256(data).digest()).decode() == text
    return kind == "sha512" and hashlib.sha512(data).hexdigest() == text


# --- The package files --------------------------------------------------------------------

def package(out, name, version, ext, url, want):
    """The package at URL, in OUT as NAME-VERSION.EXT: downloaded unless the file there has the checksum WANT."""
    safe(name, url), safe(version, url)
    if not re.fullmatch(r"https://[A-Za-z0-9._~:/%,+-]+", url) or ".." in url:
        raise Refused(f"{name}: an odd address: {url!r}")
    fn = f"{name}-{version}.{ext}"
    path = os.path.join(out, fn)
    data = None
    if os.path.isfile(path):
        with open(path, "rb") as f:
            data = f.read()
    if data is None or not sum_ok(data, want):
        say(f"Downloading {url}")
        data = get(url)
        if not sum_ok(data, want):
            raise Refused(f"{url} doesn't have the checksum its index gives")
        write(path, data)
    return {"name": name, "version": version, "file": fn, "url": url, "sha256": hashlib.sha256(data).hexdigest()}


def write(path, data):
    tmp = f"{path}.{os.getpid()}.part"
    with open(tmp, "wb") as f:
        f.write(data)
    os.replace(tmp, path)


# --- FreeBSD and DragonFly: pkg(8)'s repositories ---------------------------------------------

def pkg_index(t):
    """{name: [entry]} of T's repository, its signature checked where there is one."""
    url = t["url"] + "/packagesite.pkg"
    data = get(url)
    if data[:4] == b"\x28\xb5\x2f\xfd":
        try:
            data = subprocess.run(["zstd", "-dcq"], input=data, stdout=subprocess.PIPE, check=True).stdout
        except (FileNotFoundError, subprocess.CalledProcessError) as e:
            raise Refused(f"can't unpack {url}: {e}") from None
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        part = {m.name: tar.extractfile(m).read() for m in tar
                if m.isfile() and m.name in ("packagesite.yaml", "packagesite.yaml.pub", "packagesite.yaml.sig")}
    text = part.get("packagesite.yaml", b"")
    if t["key"]:
        pub, sig = part.get("packagesite.yaml.pub", b""), part.get("packagesite.yaml.sig", b"")
        if hashlib.sha256(pub).hexdigest() != t["key"]:
            raise Refused(f"{url} is signed by another key than {t['key']}")
        # What is signed is the SHA-256 of the list, as hex text.
        if not openssl(["dgst", "-sha256", "-verify", "{pub}", "-signature", "{sig}", "{msg}"],
                       pub=pub, sig=sig, msg=hashlib.sha256(text).hexdigest().encode()):
            raise Refused(f"{url}: its signature is wrong")
    index = {}
    for line in text.decode("utf-8").splitlines():
        if line.strip():
            j = json.loads(line)
            index.setdefault(j["name"], []).append(j)
    return index


def fetch_pkg(t, out):
    index = pkg_index(t)
    todo, seen, got = [(n, None) for n in t["want"]], set(), []
    while todo:
        name, version = todo.pop(0)
        if name in seen or name in t["leave_out"]:
            continue
        seen.add(name)
        # A dependency names its version: there can be two packages of one name.
        have = [j for j in index.get(name, []) if version in (None, j["version"])]
        if len(have) != 1:
            raise Refused(f"{t['url']} has {len(have) or 'no'} package{'s' if have else ''} {name} {version or ''}".rstrip())
        j = have[0]
        url = t["url"] + "/" + urllib.parse.quote(j["repopath"], safe="/~,+")
        got.append(package(out, name, j["version"], "pkg", url, ("pkg", j["sum"])))
        todo += [(n, d["version"]) for n, d in (j.get("deps") or {}).items()]
    return got


# --- NetBSD: pkgsrc's binary packages -----------------------------------------------------------

def fetch_pkgsrc(t, out):
    """From the newest quarter's set that has them all: a new quarter's fills up over some days,
    and a package rebuilt since the set's list of checksums was made has none there.  Not when the
    server fails: an older quarter lacks the newest fixes."""
    page = get(t["url"] + "/").decode("utf-8", "replace")
    quarters = sorted(set(re.findall(r'href="(%s_\d{4}Q[1-4])/"' % re.escape(t["release"]), page)), reverse=True)
    why = []
    for q in quarters:
        try:
            return fetch_quarter(t, f"{t['url']}/{q}", out)
        except Unreachable:
            raise
        except Refused as e:
            why.append(str(e))
            say(f"{q}: {e}")
    raise Refused(f"no set of packages for NetBSD {t['release']} at {t['url']} has them all: {'; '.join(why) or 'none found'}")


def fetch_quarter(t, base, out):
    index = {}
    for rec in gzip.decompress(get(base + "/All/pkg_summary.gz")).decode("utf-8", "replace").split("\n\n"):
        fields = [x.split("=", 1) for x in rec.splitlines() if "=" in x]
        name, _, version = dict(fields).get("PKGNAME", "").rpartition("-")
        if name:
            index.setdefault(name, {})[version] = [v for k, v in fields if k == "DEPENDS"]
    sums = dict(re.findall(r"^SHA512 \(All/([^)]+)\) = ([0-9a-f]{128})$",
                           bz2.decompress(get(base + "/SHA512.bz2")).decode("utf-8", "replace"), re.M))
    todo, seen, take = [(n, []) for n in t["want"]], {}, []
    while todo:
        name, bounds = todo.pop(0)
        if name in t["leave_out"]:
            continue
        if name not in seen:
            version = newest([v for v in index.get(name, {}) if fits(v, bounds)])
            if version is None:
                raise Refused(f"{base} has no package {name} {''.join(a + b for a, b in bounds)}".rstrip())
            if f"{name}-{version}.tgz" not in sums:
                raise Refused(f"{base}/SHA512.bz2 doesn't list {name}-{version}.tgz")
            seen[name] = version
            take.append((name, version))
            todo += [read_pattern(d) for d in index[name][version]]
        elif not fits(seen[name], bounds):
            raise Refused(f"{base}: {name} {seen[name]} isn't {''.join(a + b for a, b in bounds)}")
    return [package(out, n, v, "tgz", f"{base}/All/{n}-{v}.tgz", ("sha512", sums[f"{n}-{v}.tgz"])) for n, v in take]


# --- OpenBSD --------------------------------------------------------------------------------------

def openbsd_name(stem):
    """NAME-VERSION or NAME-VERSION-FLAVOUR: (name, version, flavour)."""
    m = re.fullmatch(r"(.+?)-(\d[^-]*)((?:-[^-]+)*)", stem)
    return (m.group(1), m.group(2), m.group(3)[1:]) if m else (stem, "", "")


def fetch_openbsd(t, out):
    lists = []
    for url in t["urls"]:
        try:
            text = signify_open(get(url + "/SHA256.sig"), t["key"])
        except Refused as e:
            raise Refused(f"{url}/SHA256.sig: {e}") from None
        index = {}
        for fn, s in re.findall(r"^SHA256 \(([^)]+)\.tgz\) = (\S+)$", text, re.M):
            name, version, flavour = openbsd_name(fn)
            index.setdefault((name, flavour), {})[version] = s
        lists.append((url, index))
    todo, seen, got = [(*n.partition("--")[::2], []) for n in t["want"]], {}, []
    while todo:
        name, flavour, bounds = todo.pop(0)
        if name in t["leave_out"]:
            continue
        if name in seen:
            if not fits(seen[name], bounds):
                raise Refused(f"{name} {seen[name]} isn't {''.join(a + b for a, b in bounds)}")
            continue
        for url, index in lists:
            have = index.get((name, flavour), {})
            version = newest([v for v in have if fits(v, bounds)])
            if version is not None:
                break
        else:
            raise Refused(f"no package {name}{'--' + flavour if flavour else ''} in {' or '.join(t['urls'])}")
        seen[name] = version
        stem = f"{name}-{version}" + (f"-{flavour}" if flavour else "")
        p = package(out, name, stem[len(name) + 1:], "tgz", f"{url}/{stem}.tgz", ("sha256-base64", have[version]))
        got.append(p)
        # What it needs is in the package (checked by now): @depend PKGPATH:PATTERN:DEFAULT.
        with tarfile.open(os.path.join(out, p["file"])) as tar:
            contents = tar.extractfile("+CONTENTS").read().decode("utf-8", "replace")
        for pattern, default in re.findall(r"^@depend [^:\n]*:([^:\n]*):([^:\n]*)$", contents, re.M):
            dname, _, dflavour = openbsd_name(default)
            todo.append((dname, dflavour, read_pattern(pattern)[1]))
    return got


# ------------------------------------------------------------------------------------------------------

KINDS = {"pkg": fetch_pkg, "pkgsrc": fetch_pkgsrc, "openbsd": fetch_openbsd}


def fetch(platform, media_dir):
    """The names for MEDIA."""
    t = TABLE[platform]
    out = os.path.join(media_dir, "tools")
    os.makedirs(out, exist_ok=True)
    got = sorted(KINDS[t["kind"]](t, out), key=lambda p: p["name"])
    gone = set(t["only"]) - {p["name"] for p in got}
    if gone:
        raise Refused(f"nothing needs {', '.join(sorted(gone))} any more: look at `only` for {platform} again")
    lines = [" ".join((p["name"], p["version"], p["file"], p["sha256"], p["url"], ",".join(t["only"].get(p["name"], ["-"]))))
             for p in got]
    write(os.path.join(out, "tools.list"), "".join(x + "\n" for x in lines).encode())
    say(f"{len(got)} packages for {platform}: " + ", ".join(f"{p['name']} {p['version']}" for p in got))
    return ["tools/tools.list"] + ["tools/" + p["file"] for p in got]


def main(argv):
    if len(argv) != 2 or argv[0] not in TABLE:
        print(f"usage: bsd_pkgs.py {'|'.join(TABLE)} MEDIA_DIR", file=sys.stderr)
        return 2
    try:
        names = fetch(*argv)
    except Refused as e:
        say(f"bsd_pkgs: {argv[0]}: {e}")
        return 1
    print("\n".join(names))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
