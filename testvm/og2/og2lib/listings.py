"""S3's oracles on the host (ottergrind2.md §4.3): the OS's own listings, fsmeta.py records and
rt_nodes, each parsed and diffed source against restore.

inner.sh (testvm/og2/s3/inner.sh) lists a tree in the guest with the OS's own tools, one block a
name, in one format for every OS:

  P ./PATH                 a name (never ".", never a socket); PATH's bytes as they are
  S TYPE|UID|GID|MODE|LINKS|SIZE|RDEV|ATIME|MTIME
                           Linux: GNU stat -c '%F|%u|%g|%a|%h|%s|%t,%T|%.9X|%.9Y';
                           the BSDs: stat -f '%HT|%u|%g|%Mp%Lp|%l|%z|%Hr,%Lr|%Fa|%Fm'
  L TARGET                 a symlink's (readlink)
  H SHA256                 a file's content (sha256sum, sha256 -q, digest -a sha256)
  F FLAGS                  Linux lsattr -d's letters; BSD stat -f %Xf (hex); illumos ls -d/v's {...}
  A ENTRY                  an ACL entry, in order: getfacl -c -E -n -p (Linux, "default:" for a
                           dir's default ACL), getfacl -q -n (FreeBSD, NetBSD), ls -dV (illumos)
  D ENTRY                  a default ACL entry (getfacl -q -n -d: the BSDs' POSIX.1e dirs)
  X NS.NAME=HEX            an extended attribute: getfattr -h -d -m - -e hex (Linux; but the
                           system.posix_acl_* ones, which A compares), lsextattr/getextattr -x
                           (BSD user and system namespaces; but the ACLs' own storage), runat
                           (illumos attribute files, "attr.NAME"; but SUNWattr_r[ow])

parse_listing(bytes) -> {path: entry}; listing_diffs(src, dst, atime_ok) -> [Diff]; the same Diff
from fsmeta_diffs(before, after) (fsmeta.py's records; Linux guests with python3) and node_diffs(a,
b) (rt_nodes' listings: rt-common.sh).  A Diff is (path, kind, attr, entry_kind, detail): KIND
fsmeta.py's names (missing, extra, type, mode, owner, mtime, mtime (dirs), atime, content,
symlink target, device number, hard links, acl, user-xattr, other-xattr, inode flags) so one bug
seen by two oracles makes one SIG; ATTR its attribute (uid or gid, an xattr's namespace "user.*",
an ACL entry's class "named-user", "default:mask", "owner@", ..., the flags that differ).

Stdlib only, no og2lib import: a fork item's files/ carries it.
"""

import json
import re

TYPES = {"regular file": "file", "regular empty file": "file", "directory": "dir", "symbolic link": "symlink",
         "fifo": "fifo", "character special file": "chardev", "block special file": "blockdev", "socket": "socket",
         "fifo file": "fifo", "character device": "chardev", "block device": "blockdev"}
EK = {"file": "file", "dir": "dir", "symlink": "link", "fifo": "fifo", "chardev": "dev", "blockdev": "dev"}
LINUX_FLAG_INTERNAL = set("eIENhm")         # extents, hashed dir, encrypted, inline data, huge file, btrfs nocomp
ILLUMOS_ATTR_SKIP = {"av_modified", "noav_modified", "sparse", "nosparse"}
BSD_ACL_STORAGE = ("system.posix1e.acl_access", "system.posix1e.acl_default", "system.nfs4.acl")
LINUX_ACL_XATTRS = ("system.posix_acl_access", "system.posix_acl_default")


def dec(b):
    return b.decode("utf-8", "surrogateescape") if isinstance(b, bytes) else b


def disp(p):
    return dec(p).encode("utf-8", "surrogateescape").decode("utf-8", "backslashreplace")[:200]


# --- the listing ----------------------------------------------------------------------------------------

def _int(s, base=10):
    try:
        return int(s, base)
    except (TypeError, ValueError):
        return s


def _rdev(s):
    """'MAJ,MIN' (decimal, the BSDs) or 'hex,hex' (GNU %t,%T: no 0x): [maj, min] as text pairs."""
    return s.strip()


def parse_stat(text):
    f = text.split("|")
    if len(f) < 9:
        return {"stat_raw": text}
    t = TYPES.get(f[0].strip().lower(), f[0].strip().lower())
    e = {"type": t, "uid": _int(f[1]), "gid": _int(f[2]), "mode": _int(f[3].strip() or "0", 8),
         "links": _int(f[4]), "size": _int(f[5]), "rdev": _rdev(f[6]), "atime": f[7].strip(), "mtime": f[8].strip()}
    return e


def norm_flags(text):
    """F's value: a set of names (Linux letters, illumos attributes) or an int (BSD hex)."""
    s = text.strip()
    if s.startswith("{"):
        return sorted(x for x in s.strip("{}").split(",") if x and x not in ILLUMOS_ATTR_SKIP)
    if re.fullmatch(r"0x[0-9a-fA-F]+", s):                    # inner.sh's BSD 'F 0x%Xf'
        return int(s, 16)
    if re.fullmatch(r"[-A-Za-z]+", s):                        # lsattr's column
        return sorted(set(s.replace("-", "")) - LINUX_FLAG_INTERNAL)
    return s


def norm_xattr(text):
    """(name, hex) of an X line: Linux 'user.n=0x6869' or 'user.n=""' or 'user.n', BSD and illumos
    'ns.n=6869' (spaces already gone)."""
    name, eq, val = text.partition("=")
    v = val.strip()
    if v in ('""', ""):
        v = ""
    elif v.startswith("0x"):
        v = v[2:]
    elif v.startswith('"') and v.endswith('"'):
        v = v[1:-1].encode("utf-8", "surrogateescape").hex()
    elif v.startswith("0s"):
        import base64
        v = base64.b64decode(v[2:]).hex()
    return name.strip(), re.sub(r"\s+", "", v).lower()


def parse_listing(data):
    """{path (str, surrogateescape; no "./"): entry} of inner.sh's listing (bytes or str)."""
    if isinstance(data, str):
        data = data.encode("utf-8", "surrogateescape")
    out, cur = {}, None
    for raw in data.split(b"\n"):
        if len(raw) < 2 or raw[1:2] != b" ":
            continue
        tag, rest = raw[:1], dec(raw[2:])
        if tag == b"P":
            p = rest[2:] if rest.startswith("./") else rest
            cur = out.setdefault(p, {"acl": [], "dacl": [], "xattrs": {}})
        elif cur is None:
            continue
        elif tag == b"S":
            cur.update(parse_stat(rest))
        elif tag == b"L":
            cur["target"] = rest
        elif tag == b"H":
            cur["sha256"] = rest.strip().split()[0].lower() if rest.strip() else ""
        elif tag == b"F":
            cur["flags"] = norm_flags(rest)
        elif tag == b"A":
            a = rest.strip()
            if a.startswith("default:"):
                cur["dacl"].append(a[len("default:"):])
            elif a and not a.startswith("#"):
                cur["acl"].append(a)
        elif tag == b"D":
            if rest.strip() and not rest.strip().startswith("#"):
                cur["dacl"].append(rest.strip())
        elif tag == b"X":
            n, v = norm_xattr(rest)
            if n in LINUX_ACL_XATTRS or n in BSD_ACL_STORAGE or n.startswith("attr.SUNWattr_r"):
                continue
            cur["xattrs"][n] = v
    return {p: e for p, e in out.items() if e.get("type") != "socket"}


# --- ACL entries ----------------------------------------------------------------------------------------

def acl_class(entry):
    """An ACL entry's class (the SIG's attr): user-obj, named-user, group-obj, named-group, mask,
    other (POSIX.1e), owner@, group@, everyone@ (NFSv4), named-user and named-group for NFSv4's too,
    each with ":deny" for a deny entry."""
    e = entry.strip()
    parts = e.split(":")
    tag = parts[0]
    q = parts[1] if len(parts) > 1 else ""
    deny = ":deny" if e.endswith(":deny") else ""
    if tag in ("owner@", "group@", "everyone@"):
        return tag + deny
    if tag in ("user", "u"):
        return ("named-user" if q else "user-obj") + deny
    if tag in ("group", "g"):
        return ("named-group" if q else "group-obj") + deny
    if tag in ("mask", "m"):
        return "mask"
    if tag in ("other", "o"):
        return "other"
    if tag in ("usersid", "groupsid"):
        return tag + deny
    return tag or "?"


def acl_attr(before, after, default=False):
    """The class of the first entry that differs between two ACL entry lists (order counts)."""
    pre = "default:" if default else ""
    for i in range(max(len(before), len(after))):
        b = before[i] if i < len(before) else None
        a = after[i] if i < len(after) else None
        if b != a:
            return pre + acl_class(b if b is not None else a)
    return pre + "order"


POSIX_TAGS = {0x01: "user", 0x02: "user", 0x04: "group", 0x08: "group", 0x10: "mask", 0x20: "other"}


def posix_acl_text(hexv):
    """Linux's system.posix_acl_* value (hex) as getfacl -n's entries."""
    try:
        b = bytes.fromhex(hexv or "")
    except ValueError:
        return [f"?{hexv}"]
    out = []
    for i in range(4, len(b) - 7, 8):
        tag = int.from_bytes(b[i:i + 2], "little")
        perm = int.from_bytes(b[i + 2:i + 4], "little")
        ident = int.from_bytes(b[i + 4:i + 8], "little")
        q = str(ident) if tag in (0x02, 0x08) else ""
        p = ("r" if perm & 4 else "-") + ("w" if perm & 2 else "-") + ("x" if perm & 1 else "-")
        out.append(f"{POSIX_TAGS.get(tag, hex(tag))}:{q}:{p}")
    return out


# --- diffs ----------------------------------------------------------------------------------------------

def xattr_attr(name):
    ns, dot, rest = name.partition(".")
    if dot and ns in ("user", "trusted", "system", "attr") and not name.startswith("system.posix_acl_"):
        return ns + ".*"
    return name


def xattr_kind(name):
    if name.startswith(("user.", "attr.")):
        return "user-xattr"
    if name.startswith("system.posix_acl_"):
        return "acl"
    return "other-xattr"


def xattr_value(xattrs, name):
    """fsmeta.py's xattr_value() (a copy, as UNREADABLE is), for a listing's values too: a
    bcachefs.project (set on the entry) or bcachefs_effective.project (the ID it has) of 0, which
    bcachefs lists once a file was given ID 0, is none."""
    v = xattrs.get(name)
    if name in ("bcachefs.project", "bcachefs_effective.project") and re.fullmatch("(00|20|0a)*30(00|20|0a)*", v or ""):
        return None
    return v


def _tkind(base, t):
    return {"dir": f"{base} (dirs)", "symlink": f"{base} (symlinks)"}.get(t, base)


def _short(v):
    s = v if isinstance(v, str) else json.dumps(v)
    return s if len(s) <= 80 else s[:77] + "..."


def entry_diffs(path, b, a, atime_ok=True):
    """[(path, kind, attr, entry_kind, detail)] between one source entry B and its restore A."""
    t = b.get("type")
    ek = EK.get(t, t or "")
    out = []

    def d(kind, attr, before, after):
        out.append((path, kind, attr, ek, f"{kind}: {disp(path)}: {attr}: {_short(before)} -> {_short(after)}"))

    if a.get("type") != t:
        d("type", "type", t, a.get("type"))
        return out
    if b.get("mode") != a.get("mode") and isinstance(b.get("mode"), int):
        d("mode", "mode", oct(b["mode"]), oct(a["mode"]) if isinstance(a.get("mode"), int) else a.get("mode"))
    for f in ("uid", "gid"):
        if b.get(f) != a.get(f):
            d("owner", f, b.get(f), a.get(f))
    if b.get("mtime") != a.get("mtime"):
        d(_tkind("mtime", t), "mtime", b.get("mtime"), a.get("mtime"))
    if atime_ok and b.get("atime") != a.get("atime"):
        d(_tkind("atime", t), "atime", b.get("atime"), a.get("atime"))
    if t == "file" and (b.get("size"), b.get("sha256")) != (a.get("size"), a.get("sha256")):
        d("content", "content", f"{b.get('size')} {str(b.get('sha256'))[:12]}", f"{a.get('size')} {str(a.get('sha256'))[:12]}")
    if t == "file" and b.get("links") != a.get("links"):
        d("hard links", "links", b.get("links"), a.get("links"))
    if t == "symlink" and b.get("target") != a.get("target"):
        d("symlink target", "target", disp(b.get("target") or ""), disp(a.get("target") or ""))
    if t in ("chardev", "blockdev") and b.get("rdev") != a.get("rdev"):
        d("device number", "rdev", b.get("rdev"), a.get("rdev"))
    bf, af = b.get("flags"), a.get("flags")
    if bf is not None and af is not None and bf != af:
        if isinstance(bf, int) and isinstance(af, int):
            attr = hex(bf ^ af)
        elif isinstance(bf, list) and isinstance(af, list):
            attr = ",".join(sorted(set(bf) ^ set(af))) or "order"
        else:
            attr = "flags"
        d("inode flags", attr, bf, af)
    if t != "symlink":
        if (b.get("acl") or []) != (a.get("acl") or []):
            d("acl", acl_attr(b.get("acl") or [], a.get("acl") or []), b.get("acl"), a.get("acl"))
        if (b.get("dacl") or []) != (a.get("dacl") or []):
            d("acl", acl_attr(b.get("dacl") or [], a.get("dacl") or [], True), b.get("dacl"), a.get("dacl"))
    bx, ax = b.get("xattrs") or {}, a.get("xattrs") or {}
    for n in sorted(bx.keys() | ax.keys()):
        if xattr_value(bx, n) != xattr_value(ax, n):
            sv = f"{len(bx[n]) // 2} bytes" if n in bx else "absent"
            rv = f"{len(ax[n]) // 2} bytes" if n in ax else "absent"
            d(xattr_kind(n), xattr_attr(n), f"{disp(n)[:60]} {sv}", rv)
    return out


def listing_diffs(src, dst, atime_ok=True):
    """[Diff] of two parsed listings (source, restore)."""
    out = []
    for p in sorted(src.keys() - dst.keys()):
        out.append((p, "missing", "entry", EK.get(src[p].get("type"), ""), f"missing: {disp(p)}"))
    for p in sorted(dst.keys() - src.keys()):
        out.append((p, "extra", "entry", EK.get(dst[p].get("type"), ""), f"extra: {disp(p)}"))
    for p in sorted(src.keys() & dst.keys()):
        out += entry_diffs(p, src[p], dst[p], atime_ok)
    return out


FSMETA_TYPES = {"file": "file", "dir": "dir", "symlink": "symlink", "fifo": "fifo", "chardev": "chardev",
                "blockdev": "blockdev"}
UNREADABLE = b"\0fsmeta: unreadable: ".hex()        # fsmeta.py's (a copy: stdlib only; test_og2_s3.py holds them equal)


def fsmeta_entry(e, skip=()):
    """An fsmeta.py record entry in the listing's shape (ACL xattrs as getfacl's entries), without the
    xattrs in SKIP."""
    xs = {n: v for n, v in (e.get("xattrs") or {}).items() if n not in skip}
    acl = posix_acl_text(xs.pop("system.posix_acl_access")) if "system.posix_acl_access" in xs else []
    dacl = posix_acl_text(xs.pop("system.posix_acl_default")) if "system.posix_acl_default" in xs else []
    out = {"type": FSMETA_TYPES.get(e.get("type"), e.get("type")), "mode": e.get("mode"), "uid": e.get("uid"),
           "gid": e.get("gid"), "mtime": e.get("mtime"), "atime": e.get("atime"), "size": e.get("size"),
           "sha256": e.get("sha256"), "target": e.get("target"), "rdev": e.get("rdev"),
           "links": len(e["links"]) if e.get("links") else 1, "acl": acl, "dacl": dacl, "xattrs": xs}
    fl = e.get("flags")
    out["flags"] = fl & ~0x1000 if isinstance(fl, int) else None        # fsmeta's FLAGS_FS_INTERNAL
    return out


def _xattr_said(v):
    if v is None:
        return "absent"
    if v.startswith(UNREADABLE):
        return f"unreadable ({disp(bytes.fromhex(v[len(UNREADABLE):]))})"
    return f"{len(v) // 2} bytes"


def fsmeta_diffs(before, after, atime_ok=True):
    """[Diff] of two fsmeta.py records (paths relative, "." left out), in the listing's terms; plus
    what only fsmeta sees, by fsmeta.differences' rules: holes, project IDs, and xattrs that can't be
    read (the same error on both sides too: nothing shows that the values agree)."""
    b = {p: fsmeta_entry(e) for p, e in before.items() if p != "."}
    a = {p: fsmeta_entry(e) for p, e in after.items() if p != "."}
    only = []
    for p in sorted(b.keys() & a.keys()):
        x, y = before[p], after[p]
        t = x.get("type")
        if y.get("type") != t:
            continue
        ek = EK.get(t, t or "")
        bx, ax = x.get("xattrs") or {}, y.get("xattrs") or {}
        bad = [n for n in sorted(bx.keys() | ax.keys()) if any(v.get(n, "").startswith(UNREADABLE) for v in (bx, ax))]
        if bad:                                 # said here, once, and not as an ACL's entries
            b[p], a[p] = fsmeta_entry(x, bad), fsmeta_entry(y, bad)
        for n in bad:
            only.append((p, xattr_kind(n), xattr_attr(n), ek, f"{xattr_kind(n)}: {disp(p)}: {disp(n)[:60]} "
                                                              f"{_xattr_said(bx.get(n))} -> {_xattr_said(ax.get(n))}"))
        if t == "file" and x.get("holes") and not y.get("holes"):
            only.append((p, "holes lost", "holes", ek, f"holes lost: {disp(p)}"))
        bp, ap = x.get("projid"), y.get("projid")       # None: unknown at the source; 0 and none are the same
        if bp is not None and bp != (ap or 0):
            only.append((p, "project ID", "projid", ek, f"project ID: {disp(p)}: {bp} -> {ap}"))
    return listing_diffs(b, a, atime_ok) + only


# --- rt_nodes -------------------------------------------------------------------------------------------

NODE_IGNORE = {"inode", "ctime", "device_id", "content", "subtree", "name", "path"}
NODE_KIND = {"mode": ("mode", "mode"), "uid": ("owner", "uid"), "gid": ("owner", "gid"), "user": ("owner", "user"),
             "group": ("owner", "group"), "size": ("content", "size"), "links": ("hard links", "links"),
             "linktarget": ("symlink target", "target"), "linktarget_raw": ("symlink target", "target"),
             "device": ("device number", "rdev"), "type": ("type", "type")}


def parse_nodes(data):
    """{name: {key: value}} of rt_nodes' lines (NAME<TAB>key=value<TAB>...); "." and ~keys left out."""
    if isinstance(data, bytes):
        data = dec(data)
    out = {}
    for line in data.split("\n"):
        if not line.strip():
            continue
        f = line.split("\t")
        name = f[0]
        if name == ".":
            continue
        kv = {}
        for x in f[1:]:
            k, _, v = x.partition("=")
            if k and not k.startswith("~"):
                kv[k] = v
        out[name[2:] if name.startswith("./") else name] = kv
    return out


def _node_xattrs(v):
    """{name: value} of a node's extended_attributes value (rt_nodes' canonical JSON)."""
    try:
        xs = json.loads(v)
    except (ValueError, TypeError):
        return {"?": v}
    if isinstance(xs, dict):
        return {str(k): json.dumps(x, sort_keys=True) for k, x in xs.items()}
    out = {}
    for x in xs if isinstance(xs, list) else ():
        if isinstance(x, dict):
            out[str(x.get("name"))] = json.dumps(x.get("value"))
    return out


def node_diffs(a, b, atime_ok=True):
    """[Diff] of two rt_nodes listings: A the source's snapshot, B the restore's (or the other tool's)."""
    out = []
    for p in sorted(a.keys() - b.keys()):
        out.append((p, "missing", "entry", _nek(a[p]), f"missing: {disp(p)} (snapshot nodes)"))
    for p in sorted(b.keys() - a.keys()):
        out.append((p, "extra", "entry", _nek(b[p]), f"extra: {disp(p)} (snapshot nodes)"))
    for p in sorted(a.keys() & b.keys()):
        x, y = a[p], b[p]
        t = x.get("type", "").strip('"')
        ek = _nek(x)
        for k in sorted(x.keys() | y.keys()):
            if k in NODE_IGNORE or x.get(k) == y.get(k):
                continue
            if k == "atime" and not atime_ok:
                continue
            if k in ("mtime", "atime"):
                kind, attr = _tkind(k, {"dir": "dir", "symlink": "symlink"}.get(t, t)), k
            elif k == "extended_attributes":
                xa, xb = _node_xattrs(x.get(k, "[]")), _node_xattrs(y.get(k, "[]"))
                for n in sorted(xa.keys() | xb.keys()):
                    if xa.get(n) != xb.get(n):
                        out.append((p, xattr_kind(n), xattr_attr(n), ek,
                                    f"{xattr_kind(n)}: {disp(p)}: {disp(n)[:60]}: snapshot node "
                                    f"{'present' if n in xa else 'absent'} -> {'present' if n in xb else 'absent'}"))
                continue
            elif k in ("xattr_names",):
                continue                                    # the order: the values' own diff says what moved
            elif k in NODE_KIND:
                kind, attr = NODE_KIND[k]
            else:
                kind, attr = f"node:{k}", k
            out.append((p, kind, attr, ek, f"{kind}: {disp(p)}: node {k} {_short(x.get(k, '(none)'))} -> "
                                           f"{_short(y.get(k, '(none)'))}"))
    return out


def _nek(n):
    t = (n.get("type") or "").strip('"')
    return {"file": "file", "dir": "dir", "symlink": "link", "fifo": "fifo", "dev": "dev", "chardev": "dev"}.get(t, t)
