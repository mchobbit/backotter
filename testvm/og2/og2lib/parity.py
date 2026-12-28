#!/usr/bin/env python3
"""S2's `[bb]` P8 and P9 (ottergrind2.md §4.2): tree parity of restic-bko and rustic-bko on real
filesystems, a `prop` job's body for targets bb.P8.FS and bb.P9.FS (FS ext4, xfs or btrfs).

Per tree (trees.generate(seed + k, FS, boundary=P9)), on loop images in the job's RAM dir:
  1. a sparse image, a loop device (`sudo -n losetup -f --show`; the image and its mount point
     noted in KEEP/loops first, so cleanup finds the loop again by its backing file, `losetup
     -j`), mkfs (fs_roundtrip.py's table, MKFS), mounted noatime; the tree planted as root
     (`sudo -n python3 trees.py plant`); the source recorded (`fsmeta.py`'s record, as root);
  2. backed up by both tools (`--password-file` a test key in the job dir, repos in RAM, the
     flags compare.py gives them), and read back as rt_nodes reads them (restic-bko `snapshots
     --json latest` and `cat blob`, for both repos): the two snapshots' nodes compared field by
     field (direction "restic-bko|rustic-bko"; content and subtree IDs and device_id not: byte
     and dedup differences are no findings, CLAUDE.md);
  3. restored in 4 directions (restic-bko->restic-bko, rustic-bko->rustic-bko, and the crosses:
     one tool restoring the other's repo, as compare.py's CROSS does) onto a fresh filesystem of
     the same type each time, each recorded and `fsmeta.differences()` to the source: must be
     empty.
Tools only by the job's `tools` paths ({"restic": ABS, "rustic": ABS}), inside `sudo -n sh -c`;
every root child noted in KEEP/pids as "PID root" (hostrun's convention).  Without `sudo -n`:
HARNESS (exit 3).  A failure of og2's own (generator, planter, runner, oracle): HARNESS (exit 2),
never a finding.  What the filesystem's documented limits took from a tree is neither, but said: the
draws the generator cut ("cut") and the entries the filesystem refused ("refused"), in each tree's
line of the log and summed in artifacts/parity.json's "limits".

Every difference is a raw finding of kind "guest" (sig.FIELDS["guest"]: os "linux-host", fs,
direction, fsmeta_kind, entry_kind, attr, value_class) with "fork" {"tool", "version"}: the tool to
blame is the restoring one (a restore direction); for a snapshot node difference, the tool whose
node disagrees with the source's record, else rustic-bko (restic-bko's snapshot format is stock
restic's, the reference); for a failed backup, the backing-up one.  One raw finding per distinct
fields a tree and direction (count and example paths in it), "input" the case file relative to
KEEP (artifacts/cases/N.case: {v, prop, fs, direction, tree, tools_versions, seed, target}),
"evidence" (and "excerpt", findings.write_sig_dir's) excerpts, "replay" a command that runs from a
fork item's dir (files/ holds parity.py, trees.py and fsmeta.py: REPLAY_FILES).

host_job(job, keep, ram, layer=None, clock=time.time) -> exit code.  Params: seed (default the
job's seed, else 0), trees (how many; default until the wall), directions (default all five),
margin_s (stop starting trees past OG2_WALL_S less it; default a quarter of the wall, at most 10
min).  replay_case(case, tools, work_dir, layer=None) -> {"result": pass|fail|error, "findings":
[raw], "tail": str} for `og2 replay`: the case's tree, fs and direction once.  cleanup(keep,
work) unmounts and detaches whatever KEEP/loops names (a janitor after a killed job).

A layer does the root and device work: RealLayer (sudo -n, loop images) on a grind host;
FakeLayer (plain directories, no sudo, the tools called directly, xattrs in trees.FakeXattrs'
table, the tree cut down by trees.restrict to what the Mac holds) in og2's unit tests only.
"""

import base64
import importlib.util
import itertools
import json
import os
import re
import stat
import subprocess
import sys
import time

try:
    from . import trees as T
except ImportError:                          # a script: og2lib/ or a fork item's files/
    import trees as T

HERE = os.path.dirname(os.path.abspath(__file__))
OS_NAME = "linux-host"
TOOL = {"restic": "restic-bko", "rustic": "rustic-bko"}
DIRECTIONS = {"restic-bko->restic-bko": ("restic", "restic"), "rustic-bko->rustic-bko": ("rustic", "rustic"),
              "restic-bko->rustic-bko": ("restic", "rustic"), "rustic-bko->restic-bko": ("rustic", "restic")}
PARITY = "restic-bko|rustic-bko"
ALL = (PARITY,) + tuple(DIRECTIONS)
PROPS = ("P8", "P9")
# fs_roundtrip.py's MKFS rows (tests check they agree), and ext4's block size: fs_roundtrip.py's 4 GiB
# images get 4 KiB blocks from mke2fs.conf, these smaller ones would get 1 KiB (trees.py's FS_CAN).
MKFS = {
    "ext4": ["mkfs.ext4", "-q", "-F", "-I", "256", "-O", "project,quota,casefold", "-E", "encoding=utf8",
             "-b", str(T.EXT4_BLOCK)],
    "xfs": ["mkfs.xfs", "-q", "-f"],
    "btrfs": ["mkfs.btrfs", "-q", "-f"],
}
KEY_TEXT = "og2-parity-test-key\n"
NODE_IGNORE = {"content", "subtree", "device_id"}
FLAG_NAMES = {0x10: "immutable", 0x20: "append", 0x40: "nodump", 0x80: "noatime", 0x400: "nocomp",
              0x00800000: "nocow", 0x40000000: "casefold"}
TOOL_TIMEOUT_S = 1800


class Harness(Exception):
    """og2's own failure (generator, planter, runner, oracle, environment): HARNESS, never a finding."""


class NoSudo(Harness):
    pass


# --- fsmeta, the oracle ---------------------------------------------------------------------------

def fsmeta_path():
    """fsmeta.py beside this file (a fork item's files/), else testvm/compare/fsmeta.py."""
    for p in (os.path.join(HERE, "fsmeta.py"), os.path.join(os.path.dirname(os.path.dirname(HERE)), "compare", "fsmeta.py")):
        if os.path.isfile(p):
            return p
    raise Harness("no fsmeta.py (testvm/compare/fsmeta.py)")


_FSMETA = []


def fsmeta():
    if not _FSMETA:
        spec = importlib.util.spec_from_file_location("og2_fsmeta", fsmeta_path())
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        _FSMETA.append(m)
    return _FSMETA[0]


RECORD_CUT = 3000                          # bytes: a name of 255 more is still well inside PATH_MAX


def record_tree(root):
    """fsmeta.record(ROOT), also of a tree with paths past PATH_MAX (trees.py's "deep"), which it can't
    lstat by their whole path: the directories whose path passes RECORD_CUT bytes are left out of its
    walk and recorded from inside, their entries put back under their paths.  (fsmeta.py itself is a
    digest input of other loops' cells.)  Hard links are grouped within each part."""
    root = os.path.abspath(root)
    cuts = []
    for dp, dns, _ in os.walk(root):
        far = [n for n in dns if len(os.fsencode(os.path.join(dp, n))) > RECORD_CUT]
        cuts += [os.path.relpath(os.path.join(dp, n), root) for n in far if not os.path.islink(os.path.join(dp, n))]
        dns[:] = [n for n in dns if n not in far]
    out = fsmeta().record(root, skip=cuts)
    here = os.open(".", os.O_RDONLY | os.O_DIRECTORY)
    try:
        for cut in cuts:
            os.chdir(os.path.join(root, cut))
            for rel, e in fsmeta().record(".").items():
                if "links" in e:
                    e["links"] = [os.path.join(cut, p) for p in e["links"]]
                out[cut if rel == "." else os.path.join(cut, rel)] = e
            os.fchdir(here)
    finally:
        os.fchdir(here)
        os.close(here)
    return out


REPLAY_FILES = (os.path.abspath(__file__), os.path.join(HERE, "trees.py"))


def replay_files():
    """What a fork item's files/ needs for its replay.sh: parity.py, trees.py, fsmeta.py."""
    return list(REPLAY_FILES) + [fsmeta_path()]


# --- tool command lines (compare.py's flags) ---------------------------------------------------

def base_args(tool, repo, key):
    a = ["-r", repo, "--password-file", key]
    return a + (["--no-progress", "--no-cache"] if tool == "rustic" else ["--no-cache"])


def init_args(tool, repo, key):
    return base_args(tool, repo, key) + (["init"] if tool == "rustic" else ["init", "-q"])


def backup_args(tool, repo, key, src):
    if tool == "rustic":
        return base_args(tool, repo, key) + ["backup", "--set-atime", "yes", src]
    return base_args(tool, repo, key) + ["backup", "-q", "--with-atime", src]


def restore_args(tool, repo, key, src, dst):
    if tool == "rustic":
        return base_args(tool, repo, key) + ["restore", "--numeric-id", f"latest:{src}", dst]
    return base_args(tool, repo, key) + ["restore", "-q", f"latest:{src}", "--target", dst]


def read_args(repo, key, *what):
    """restic-bko reading either tool's repo, as rt_nodes does."""
    return ["-r", repo, "--password-file", key, "--no-cache", "--no-lock"] + list(what)


def tool_version(layer, path, tool):
    """The first line of TOOL's `version` (rustic-bko: `--version`)."""
    for args in ((["--version"], ["version"]) if tool == "rustic" else (["version"], ["--version"])):
        rc, out, err = layer.tool(path, args, 120)
        line = (out.strip() or err.strip()).splitlines()[:1]
        if rc == 0 and line:
            return line[0].strip()[:200]
    raise Harness(f"{TOOL[tool]} {path}: no version (exit {rc}: {(err or out).strip()[:200]})")


# --- the layers -------------------------------------------------------------------------------------

def _add_pid(keep, pid, kind="root"):
    if keep:
        with open(os.path.join(keep, "pids"), "a", encoding="utf-8") as f:
            f.write(f"{pid} {kind}\n")


class RealLayer:
    """Root, loop images, mkfs, mounts and the tools on a grind host: everything by `sudo -n`."""

    fake = False

    def __init__(self, work, keep, python=None):
        self.work, self.keep = os.path.abspath(work), keep
        self.python = python or sys.executable
        self.mps = {}
        self.refused = []                   # the last plant()'s [(index, what, why)] (trees.plant)

    def _inside(self, path):
        p = os.path.abspath(path)
        if not p.startswith(self.work + os.sep):
            raise Harness(f"{p}: not under the job's work dir {self.work}")
        return p

    def root(self, argv, timeout=600, check=True, what=None):
        """ARGV as root: (rc, out, err); noted "PID root" in KEEP/pids."""
        p = subprocess.Popen(["sudo", "-n"] + list(argv), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             stdin=subprocess.DEVNULL)
        _add_pid(self.keep, p.pid)
        try:
            out, err = p.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            for sig in ("TERM", "KILL"):
                subprocess.run(["sudo", "-n", "kill", f"-{sig}", str(p.pid)], capture_output=True)
                try:
                    out, err = p.communicate(timeout=30)
                    break
                except subprocess.TimeoutExpired:
                    continue
            raise Harness(f"{what or argv[0]}: still running after {timeout} s")
        out, err = out.decode("utf-8", "replace"), err.decode("utf-8", "replace")
        if check and p.returncode:
            raise Harness(f"{what or ' '.join(argv[:3])}: exit {p.returncode}: {err.strip()[-300:]}")
        return p.returncode, out, err

    def check(self):
        r = subprocess.run(["sudo", "-n", "true"], capture_output=True, text=True)
        if r.returncode:
            raise NoSudo(f"sudo -n true: exit {r.returncode} ({r.stderr.strip()[:200]}): P8/P9 need root (§11)")

    def _note(self, img, mp):
        with open(os.path.join(self.keep, "loops"), "a", encoding="utf-8") as f:
            f.write(f"{img}\t{mp}\n")

    def make_fs(self, name, fs, size):
        if fs not in MKFS:
            raise Harness(f"fs {fs!r}: one of {', '.join(MKFS)}")
        img = self._inside(os.path.join(self.work, "img", f"{name}.img"))
        mp = self._inside(os.path.join(self.work, "mnt", name))
        self.drop_fs(name, img, mp)
        os.makedirs(os.path.dirname(img), exist_ok=True)
        os.makedirs(mp, exist_ok=True)
        with open(img, "wb") as f:
            f.truncate(size)
        self._note(img, mp)
        _, out, _ = self.root(["losetup", "-f", "--show", img], what="losetup -f")
        loop = out.strip()
        if not re.fullmatch(r"/dev/loop\d+", loop):
            raise Harness(f"losetup -f --show {img}: {loop!r}")
        self.root(MKFS[fs] + [loop], what=MKFS[fs][0])
        self.root(["mount", "-o", "noatime", loop, mp], what="mount")
        self.mps[name] = (img, mp)
        return mp

    def loops_of(self, img):
        """The loop devices whose backing file is IMG (`losetup -j`)."""
        rc, out, _ = self.root(["losetup", "-j", img], check=False, what="losetup -j")
        return [ln.split(":", 1)[0] for ln in out.splitlines() if re.match(r"/dev/loop\d+:", ln)]

    def drop_fs(self, name, img=None, mp=None):
        img, mp = (img, mp) if img else self.mps.get(name, (None, None))
        if not img:
            return
        self._release(img, mp)
        self.mps.pop(name, None)

    def _release(self, img, mp):
        if mp and os.path.ismount(mp):
            rc, _, _ = self.root(["umount", mp], check=False, what="umount")
            if rc:
                self.root(["umount", "-l", mp], check=False, what="umount -l")
        if os.path.exists(img):
            for loop in self.loops_of(img):
                self.root(["losetup", "-d", loop], check=False, what="losetup -d")
            try:
                os.unlink(img)
            except OSError:
                pass

    def plant(self, tree, mp):
        tf = os.path.join(self.work, "tree.json")
        with open(tf, "w", encoding="utf-8") as f:
            json.dump(tree, f)
        rc, out, err = self.root([self.python, os.path.join(HERE, "trees.py"), "plant", tf, mp], check=False,
                                 what="trees.py plant")
        try:
            res = json.loads(out)
            self.refused = [tuple(x) for x in res.get("refused") or []]
            return [tuple(x) for x in res["fails"]]
        except (ValueError, KeyError, TypeError):
            raise Harness(f"trees.py plant: exit {rc}: {(err or out).strip()[-300:]}")

    def record(self, mp):
        code = ("import json, sys; sys.path.insert(0, sys.argv[1]); import parity; "
                "json.dump(parity.record_tree(sys.argv[2]), sys.stdout)")
        _, out, _ = self.root([self.python, "-B", "-c", code, HERE, mp], what="fsmeta record")
        try:
            return json.loads(out)
        except ValueError:
            raise Harness(f"fsmeta record {mp}: no JSON")

    def tool(self, path, args, timeout=TOOL_TIMEOUT_S):
        """The tool at PATH (absolute; no PATH lookup, also under sudo's secure_path) as root."""
        if not os.path.isabs(path):
            raise Harness(f"tool {path!r}: not an absolute path (§4)")
        return self.root(["sh", "-c", 'exec "$0" "$@"', path] + list(args), timeout=max(60, int(timeout)),
                         check=False, what=os.path.basename(path))

    def remove(self, path):
        p = self._inside(path)
        if os.path.lexists(p):
            self.root(["rm", "-rf", "--one-file-system", "--", p], check=False, what="rm")

    def cleanup(self):
        cleanup(self.keep, self.work, self)


class FakeLayer:
    """og2's unit tests: plain directories for filesystems, no sudo, no loop device, the tools called
    directly, xattrs in trees.FakeXattrs' table, the tree cut by trees.restrict to what an
    unprivileged planter on the Mac makes (no owners, devices, flags; times in int64 ns; paths
    under 1,024 bytes; UTF-8, case-folded names)."""

    fake = True

    def __init__(self, work, keep=None):
        self.work, self.keep = os.path.abspath(work), keep
        self.calls = []
        self.refused = []

    def check(self):
        pass

    def make_fs(self, name, fs, size):
        mp = os.path.join(self.work, "mnt", name)
        self.drop_fs(name)
        os.makedirs(mp)
        self.calls.append(("make_fs", name, fs))
        return mp

    def drop_fs(self, name):
        import shutil
        mp = os.path.join(self.work, "mnt", name)
        shutil.rmtree(mp, ignore_errors=True)
        try:
            os.unlink(T.FakeXattrs(mp).path)
        except OSError:
            pass

    def restricted(self, tree, mp):
        return T.restrict(tree, root=False, mtime_max_ns=(1 << 63) - 1, path_max=1000 - len(mp),
                          utf8_names=True, casefold=True, symlink_max=1000)

    def plant(self, tree, mp):
        self.refused = []
        return T.plant(mp, self.restricted(tree, mp), fake_xattrs=True, refused=self.refused)

    def record(self, mp):
        return fake_record(mp)

    def tool(self, path, args, timeout=TOOL_TIMEOUT_S):
        self.calls.append(("tool", os.path.basename(path), tuple(args)))
        r = subprocess.run([path] + list(args), capture_output=True, text=True, timeout=timeout)
        return r.returncode, r.stdout, r.stderr

    def remove(self, path):
        import shutil
        shutil.rmtree(path, ignore_errors=True)

    def cleanup(self):
        import shutil
        shutil.rmtree(os.path.join(self.work, "mnt"), ignore_errors=True)


def fake_record(root):
    """fsmeta.record()'s shape for the stand-in filesystem: no atimes, blocks or flags; xattrs from
    the FakeXattrs table."""
    import hashlib
    table = T.FakeXattrs(root).load()
    types = {stat.S_IFREG: "file", stat.S_IFDIR: "dir", stat.S_IFLNK: "symlink", stat.S_IFIFO: "fifo",
             stat.S_IFCHR: "chardev", stat.S_IFBLK: "blockdev"}
    out, inodes = {}, {}
    walk = itertools.chain([(root, [], ["."])], os.walk(root))
    for dp, dns, fns in walk:
        for n in dns + fns:
            p = os.path.normpath(os.path.join(dp, n))
            rel = os.path.relpath(p, root)
            st = os.lstat(p)
            kind = types.get(stat.S_IFMT(st.st_mode), "unknown")
            e = {"type": kind, "mode": stat.S_IMODE(st.st_mode), "uid": st.st_uid, "gid": st.st_gid,
                 "mtime": st.st_mtime_ns, "xattrs": dict(table.get(rel) or {}), "flags": None}
            if kind == "file":
                h = hashlib.sha256()
                with open(p, "rb") as f:
                    for c in iter(lambda: f.read(1 << 20), b""):
                        h.update(c)
                e.update(size=st.st_size, sha256=h.hexdigest(), holes=False, hole_blocks=0)
            elif kind == "symlink":
                e["target"] = os.readlink(p)
            if kind != "dir" and st.st_nlink > 1:
                inodes.setdefault((st.st_dev, st.st_ino), []).append(rel)
            out[rel] = e
    for g in inodes.values():
        for rel in g:
            out[rel]["links"] = sorted(g)
    return out


def cleanup(keep, work, layer=None):
    """Unmount and detach everything KEEP/loops names (found again by backing file), delete the
    images, remove the root-owned repos under WORK.  Only this job's: KEEP/loops lists what it made."""
    layer = layer or RealLayer(work, keep)
    seen = set()
    try:
        with open(os.path.join(keep, "loops"), encoding="utf-8") as f:
            rows = [ln.rstrip("\n").split("\t") for ln in f if "\t" in ln]
    except OSError:
        rows = []
    for img, mp in reversed(rows):
        if (img, mp) in seen:
            continue
        seen.add((img, mp))
        try:
            layer._release(img, mp)
        except Harness:
            pass
    if not layer.fake:
        layer.remove(os.path.join(work, "repos"))


# --- reading snapshots (rt_nodes' way) -------------------------------------------------------------

class Unreadable(Exception):
    pass


def read_nodes(layer, restic, repo, key, src, timeout=TOOL_TIMEOUT_S):
    """{path relative to SRC ("." SRC itself): node} of REPO's latest snapshot, read with restic-bko
    whichever tool wrote it; content and subtree IDs left out."""
    def cat(tid):
        rc, out, err = layer.tool(restic, read_args(repo, key, "cat", "blob", tid), timeout)
        if rc:
            raise Unreadable(f"cat blob {tid}: exit {rc}: {err.strip()[-200:]}")
        try:
            return json.loads(out).get("nodes") or []
        except ValueError:
            raise Unreadable(f"cat blob {tid}: not a tree")

    rc, out, err = layer.tool(restic, read_args(repo, key, "snapshots", "--json", "latest"), timeout)
    try:
        tid = json.loads(out)[0]["tree"]
    except (ValueError, IndexError, KeyError, TypeError):
        raise Unreadable(f"snapshots --json latest: exit {rc}: {err.strip()[-200:]}")
    me = None
    for comp in [c for c in src.split("/") if c]:
        me = next((n for n in cat(tid) if n.get("name") == comp), None)
        if not me or not me.get("subtree"):
            raise Unreadable(f"no {comp} in the snapshot's tree")
        tid = me["subtree"]
    nodes = {".": {k: v for k, v in me.items() if k not in ("subtree", "content")}}
    todo = [(tid, "")]
    while todo:
        t, pre = todo.pop(0)
        for n in cat(t):
            rel = f"{pre}/{n.get('name')}" if pre else str(n.get("name"))
            sub = n.get("subtree")
            nodes[rel] = {k: v for k, v in n.items() if k not in ("subtree", "content")}
            if sub:
                todo.append((sub, rel))
    return nodes


def norm_time(v):
    """fs_roundtrip.py's: an RFC 3339 time as (seconds, nanoseconds) UTC."""
    m = re.fullmatch(r"(-?\d{4,})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)(?:\.(\d+))?(Z|[+-]\d\d:\d\d)", str(v))
    if not m:
        return v
    import calendar
    secs = calendar.timegm(tuple(int(x) for x in m.groups()[:6]) + (0, 0, 0))
    tz = m[8]
    if tz != "Z":
        sign = 1 if tz[0] == "+" else -1
        secs -= sign * (int(tz[1:3]) * 3600 + int(tz[4:6]) * 60)
    return (secs, int((m[7] or "0").ljust(9, "0")[:9]))


def go_perm(mode):
    """The stat permission bits of a Go os.FileMode (restic's node mode)."""
    if not isinstance(mode, int):
        return None
    return (mode & 0o777) | (0o4000 if mode & (1 << 23) else 0) | (0o2000 if mode & (1 << 22) else 0) \
        | (0o1000 if mode & (1 << 20) else 0)


def node_xattrs(n):
    out = {}
    for x in n.get("extended_attributes") or []:
        try:
            out[x.get("name")] = base64.b64decode(x.get("value") or "").hex()
        except (ValueError, TypeError):
            out[x.get("name")] = repr(x.get("value"))
    return out


def node_kind(t):
    return {"symlink": "link", "chardev": "dev", "dev": "dev", "blockdev": "dev"}.get(t, t or "")


# --- findings -------------------------------------------------------------------------------------------

def disp(p):
    """A path for evidence: its bytes, not UTF-8 ones escaped."""
    if isinstance(p, bytes):
        p = p.decode("utf-8", "surrogateescape")
    return p.encode("utf-8", "surrogateescape").decode("utf-8", "backslashreplace")[:200]


def raw_finding(fs, direction, fsmeta_kind, entry_kind, attr, value_class, tool, versions, summary, evidence,
                examples):
    ev = [disp(x) for x in evidence][:20]
    return {"kind": "guest",
            "fields": {"os": OS_NAME, "fs": fs, "direction": direction, "fsmeta_kind": fsmeta_kind,
                       "entry_kind": entry_kind, "attr": attr, "value_class": value_class},
            "fork": {"tool": TOOL[tool], "version": versions.get(tool) or "?"},
            "summary": summary[:300], "evidence": ev, "excerpt": "\n".join(ev),
            "examples": [disp(x) for x in examples][:10], "count": len(examples)}


def _short(v):
    s = json.dumps(v) if not isinstance(v, str) else v
    return s if len(s) <= 80 else s[:77] + "..."


def explain(kind, path, before, after, fs):
    """[(attr, value_class, entry_kind, detail)] of fsmeta difference KIND at PATH."""
    fm = fsmeta()
    b, a = before.get(path), after.get(path)
    e0 = b or a
    ek = node_kind(e0.get("type"))
    if kind in ("missing", "extra"):
        vc = T.size_class(e0.get("size"), e0.get("holes")) if e0.get("type") == "file" else ek
        return [("entry", vc, ek, f"{kind}: {disp(path)}")]
    if kind == "type":
        return [("type", f"{b['type']}-to-{a['type']}", ek, f"type: {disp(path)}: {b['type']} -> {a['type']}")]
    if kind == "content":
        return [("content", T.size_class(b.get("size"), b.get("holes")), ek,
                 f"content: {disp(path)}: size {b.get('size')} -> {a.get('size')}")]
    if kind == "mode":
        return [("mode", T.mode_class(b["mode"]), ek, f"mode: {disp(path)}: {b['mode']:o} -> {a['mode']:o}")]
    if kind == "owner":
        f = "uid" if b["uid"] != a["uid"] else "gid"
        return [(f, T.id_class(b[f]), ek, f"owner: {disp(path)}: {f} {b[f]} -> {a[f]}")]
    if kind.startswith("mtime") or kind.startswith("atime"):
        f = kind[:5]
        return [(f, T.mtime_class(b.get(f), fs), ek, f"{kind}: {disp(path)}: {b.get(f)} -> {a.get(f)} ns")]
    if kind == "symlink target":
        return [("target", T.target_class(b.get("target"), fs), ek, f"target: {disp(path)}")]
    if kind == "device number":
        return [("rdev", "dev", ek, f"rdev: {disp(path)}: {b.get('rdev')} -> {a.get('rdev')}")]
    if kind == "hard links":
        return [("links", "hardlink", ek, f"hard links: {disp(path)}: {b.get('links')} -> {a.get('links')}")]
    if kind == "inode flags":
        x = (b.get("flags") or 0) ^ (a.get("flags") or 0)
        names = ",".join(n for bit, n in sorted(FLAG_NAMES.items()) if x & bit) or hex(x)
        return [(names, "flags", ek, f"inode flags: {disp(path)}: {b.get('flags')} -> {a.get('flags')}")]
    if kind.startswith("holes") or kind == "allocation lost":
        return [("holes", T.size_class(b.get("size"), True), ek, f"{kind}: {disp(path)}")]
    bx, ax = b.get("xattrs") or {}, a.get("xattrs") or {}
    out = []

    def said(v):
        """(length, words) of a value; an unreadable one's length is unknown (None)."""
        if v is None:
            return None, "absent"
        if v.startswith(fm.UNREADABLE):
            return None, f"unreadable ({disp(bytes.fromhex(v[len(fm.UNREADABLE):]))})"
        return len(v) // 2, f"{len(v) // 2} bytes"

    for name in sorted(bx.keys() | ax.keys()):
        v = fm.xattr_value(bx, name)
        # As fsmeta.differences: unreadable on both sides differs too.
        if fm.xattr_kind(name) != kind or v == fm.xattr_value(ax, name) and not (v or "").startswith(fm.UNREADABLE):
            continue
        (n, sv), (_, rv) = said(bx.get(name)), said(ax.get(name))
        vc = T.xattr_class(name, n) if name in bx else "extra"
        out.append((T.xattr_attr(name), vc, ek, f"{kind}: {disp(path)}: {disp(name)[:60]}: source {sv}, restored {rv}"))
    return out or [(kind, "plain", ek, f"{kind}: {disp(path)}")]


def restore_findings(fs, direction, restorer, rc, said, before, after, versions):
    out = []
    if rc:
        out.append(raw_finding(fs, direction, "exit", "", "exit", f"exit-{rc}", restorer, versions,
                               f"{TOOL[restorer]} restore ({direction}) on {fs} exits {rc}",
                               [f"exit {rc}"] + said.strip().splitlines()[-10:], []))
    groups = {}
    for kind, paths in sorted(fsmeta().differences(before, after).items()):
        for p in paths:
            for attr, vc, ek, detail in explain(kind, p, before, after, fs):
                g = groups.setdefault((kind, ek, attr, vc), ([], []))
                g[0].append(p)
                g[1].append(detail)
    for (kind, ek, attr, vc), (paths, details) in sorted(groups.items()):
        out.append(raw_finding(fs, direction, kind, ek, attr, vc, restorer, versions,
                               f"{TOOL[restorer]} restore ({direction}) on {fs}: {kind} {attr} differs "
                               f"({vc}, {ek or 'entry'}; {len(paths)} path(s))", details, paths))
    return out


def _src_value(field, b, name=None):
    if b is None:
        return None
    if field == "mode":
        return b.get("mode")
    if field in ("uid", "gid"):
        return b.get(field)
    if field in ("mtime", "atime"):
        return divmod(b[field], T.NS) if isinstance(b.get(field), int) else None
    if field == "size":
        return b.get("size")
    if field == "linktarget":
        return b.get("target")
    if field == "extended_attributes":
        return (b.get("xattrs") or {}).get(name)
    return None


def _node_value(field, n, name=None):
    if field == "mode":
        return go_perm(n.get("mode") or 0)
    if field in ("mtime", "atime"):
        return norm_time(n.get(field))
    if field == "extended_attributes":
        return node_xattrs(n).get(name)
    if field in ("uid", "gid"):
        return n.get(field, 0)
    return n.get(field)


def _vclass(field, b, n, fs, name=None):
    v = b if b is not None else {}
    if field in ("mtime", "atime", "ctime"):
        return T.mtime_class(v.get(field) if field != "ctime" else None, fs) if field in v else "plain"
    if field in ("uid", "gid"):
        return T.id_class(v.get(field, n.get(field)))
    if field == "mode":
        return T.mode_class(v.get("mode"))
    if field == "size":
        return T.size_class(v.get("size", n.get("size")), v.get("holes"))
    if field == "linktarget":
        return T.target_class(v.get("target", n.get("linktarget")), fs)
    if field == "extended_attributes":
        hx = (v.get("xattrs") or {}).get(name)
        return T.xattr_class(name, len(hx) // 2 if hx is not None else None)
    return "plain"


def parity_findings(fs, nodes, before, versions):
    """The two snapshots' nodes, field by field (fs_roundtrip.py's node_differences): [raw]."""
    na, nb = nodes["restic"], nodes["rustic"]
    groups = {}

    def note(field, attr, vc, ek, tools, path, detail):
        for t in tools:
            g = groups.setdefault((field, ek, attr, vc, t), ([], []))
            g[0].append(path)
            g[1].append(detail)

    for p in sorted(na.keys() ^ nb.keys()):
        has = "restic" if p in na else "rustic"
        lacks = "rustic" if has == "restic" else "restic"
        n = na.get(p) or nb.get(p)
        note("only-in", "entry", node_kind(n.get("type")), node_kind(n.get("type")),
             [lacks if p in before else has], p, f"only in {TOOL[has]}'s snapshot: {disp(p)}")
    for p in sorted(na.keys() & nb.keys()):
        a, b = na[p], nb[p]
        src = before.get(p)
        ek = node_kind(a.get("type"))
        for k in sorted((a.keys() | b.keys()) - NODE_IGNORE):
            if k == "extended_attributes":
                xa, xb = node_xattrs(a), node_xattrs(b)
                for name in sorted(xa.keys() | xb.keys()):
                    if xa.get(name) != xb.get(name):
                        sv = _src_value(k, src, name)
                        wrong = [t for t, n in (("restic", a), ("rustic", b)) if _node_value(k, n, name) != sv] \
                            if src is not None else []
                        note("node extended_attributes", T.xattr_attr(name), _vclass(k, src, a, fs, name), ek,
                             wrong if 0 < len(wrong) else ["rustic"], p,
                             f"xattr {disp(name)[:60]}: {disp(p)}: restic-bko {len(xa.get(name) or '') // 2 if name in xa else 'absent'}"
                             f", rustic-bko {len(xb.get(name) or '') // 2 if name in xb else 'absent'}")
                continue
            if k == "generic_attributes":
                ga, gb = a.get(k) or {}, b.get(k) or {}
                for name in sorted(set(ga) | set(gb)):
                    if ga.get(name) != gb.get(name):
                        note("node generic_attributes", name, "plain", ek, ["rustic"], p,
                             f"generic {name}: {disp(p)}: {_short(ga.get(name))} != {_short(gb.get(name))}")
                continue
            va, vb = a.get(k), b.get(k)
            if k in ("atime", "mtime", "ctime"):
                va, vb = norm_time(va), norm_time(vb)
            elif k == "mode":
                va, vb = va or 0, vb or 0
            if va == vb:
                continue
            sv = _src_value(k, src)
            wrong = [t for t, n in (("restic", a), ("rustic", b)) if sv is not None and _node_value(k, n) != sv]
            note(f"node {k}", k, _vclass(k, src, a, fs), ek, wrong or ["rustic"], p,
                 f"{k}: {disp(p)}: restic-bko {_short(a.get(k))} != rustic-bko {_short(b.get(k))}")
    out = []
    for (field, ek, attr, vc, t), (paths, details) in sorted(groups.items()):
        out.append(raw_finding(fs, PARITY, field, ek, attr, vc, t, versions,
                               f"snapshot nodes differ on {fs}: {field} {attr} ({vc}, {ek or 'entry'}; "
                               f"{len(paths)} path(s)); {TOOL[t]}'s disagrees with the source", details, paths))
    return out


# --- one tree ----------------------------------------------------------------------------------------

def add_limits(limits, tree, refused=()):
    """TREE's generator cuts and the entries the filesystem REFUSED, added to LIMITS ({"cut": {what: n},
    "refused": {what: n}})."""
    for k, what, n in ([("cut", w, n) for w, n in (tree.get("cut") or {}).items()]
                       + [("refused", r[1], 1) for r in refused]):
        d = limits.setdefault(k, {})
        d[what] = d.get(what, 0) + n
    return limits


def limits_text(limits):
    """", N xattr-value cut, N symlink refused" (a line's end), or ""."""
    return "".join(f", {n} {w} {k}" for k in ("cut", "refused") for w, n in sorted((limits.get(k) or {}).items()))


def run_tree(tree, directions, tools, versions, layer, work, deadline=None, clock=time.time, log=print, limits=None):
    """TREE through DIRECTIONS: {direction: [raw findings]} (PARITY and "backup:TOOL" included).
    LIMITS: a dict what the filesystem's limits took from the tree is added to (add_limits)."""
    probs = T.valid(tree)
    if probs:
        raise Harness(f"tree: {'; '.join(probs[:3])}")
    fs = tree["fs"]
    key = os.path.join(work, "key")
    if not os.path.isfile(key):
        write_key(key)
    size = T.image_bytes(tree)

    def left():
        return TOOL_TIMEOUT_S if deadline is None else max(60, deadline - clock())

    out = {}
    src = layer.make_fs("src", fs, size)
    repos = {}
    try:
        fails = layer.plant(tree, src)
        if fails:
            raise Harness(f"planting {len(fails)} entr{'y' if len(fails) == 1 else 'ies'} failed: "
                          + "; ".join(f"#{i} {w}" for i, w in fails[:3]))
        for i, _, why in layer.refused:
            log(f"  {fs} refused #{i} {why}")
        if limits is not None:
            add_limits(limits, tree, layer.refused)
        before = layer.record(src)
        need = {t for d in directions if d in DIRECTIONS for t in DIRECTIONS[d][:1]}
        if PARITY in directions:
            need |= {"restic", "rustic"}
        for t in sorted(need):
            repo = os.path.join(work, "repos", t)
            layer.remove(repo)
            os.makedirs(os.path.dirname(repo), exist_ok=True)
            rc, o, e = layer.tool(tools[t], init_args(t, repo, key), left())
            if rc:
                raise Harness(f"{TOOL[t]} init: exit {rc}: {(e or o).strip()[-300:]}")
            rc, o, e = layer.tool(tools[t], backup_args(t, repo, key, src), left())
            if rc:
                out.setdefault(f"backup:{TOOL[t]}", []).append(raw_finding(
                    fs, f"backup:{TOOL[t]}", "exit", "", "exit", f"exit-{rc}", t, versions,
                    f"{TOOL[t]} backup on {fs} exits {rc}", [f"exit {rc}"] + (e or o).strip().splitlines()[-10:], []))
            repos[t] = repo
        if PARITY in directions:
            nodes = {}
            for t in ("restic", "rustic"):
                try:
                    nodes[t] = read_nodes(layer, tools["restic"], repos[t], key, src, left())
                except Unreadable as x:
                    out.setdefault(PARITY, []).append(raw_finding(
                        fs, PARITY, "read", "", "snapshot", "unreadable", t, versions,
                        f"restic-bko can't read {TOOL[t]}'s snapshot on {fs}: {x}", [str(x)], []))
            if len(nodes) == 2:
                out.setdefault(PARITY, []).extend(parity_findings(fs, nodes, before, versions))
        for d in directions:
            if d not in DIRECTIONS:
                continue
            b, r = DIRECTIONS[d]
            dst = layer.make_fs("dst", fs, size)
            try:
                rc, o, e = layer.tool(tools[r], restore_args(r, repos[b], key, src, dst), left())
                after = layer.record(dst)
                out[d] = restore_findings(fs, d, r, rc, (e or "") + (o or ""), before, after, versions)
            finally:
                layer.drop_fs("dst")
            log(f"  {d}: {len(out[d])} finding(s)")
    finally:
        layer.drop_fs("src")
        for repo in repos.values():
            layer.remove(repo)
    return {d: v for d, v in out.items() if v}


def write_key(path):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(KEY_TEXT)


def parse_target(target):
    """bb.P8.ext4 -> ("P8", "ext4")."""
    m = re.fullmatch(r"bb\.(P8|P9)\.(ext4|xfs|btrfs)", str(target or ""))
    if not m:
        raise Harness(f"target {target!r}: bb.P8.FS or bb.P9.FS, FS ext4, xfs or btrfs")
    return m[1], m[2]


def check_tools(tools):
    tools = dict(tools or {})
    for t in ("restic", "rustic"):
        if not (isinstance(tools.get(t), str) and os.path.isabs(tools[t])):
            raise Harness(f"tools: {t} by absolute path needed (§4), got {tools.get(t)!r}")
        if not os.access(tools[t], os.X_OK):
            raise Harness(f"tools: {tools[t]} is not executable")
    return tools


def replay_command(case_rel):
    """The replay command, as it runs from a fork item's dir (input/N.case, files/)."""
    return (f"python3 files/parity.py replay input/{os.path.basename(case_rel)} "
            '--restic "${RESTIC_BKO:?the restic-bko to test, by absolute path}" '
            '--rustic "${RUSTIC_BKO:?the rustic-bko to test, by absolute path}"')


def _directions(ds):
    ds = list(ds or ALL)
    bad = [d for d in ds if d not in ALL]
    if bad:
        raise Harness(f"directions {bad}: of {', '.join(ALL)}")
    return ds


def make_layer(layer, work, keep):
    """LAYER as given (an instance), made (a class: LAYER(work, keep)), or the RealLayer."""
    if layer is None:
        return RealLayer(work, keep)
    if isinstance(layer, type):
        return layer(work, keep)
    return layer


def handler_main():
    """og2-host's handler for a P8/P9 prop job (hostrun's environment: OG2_JOB, OG2_KEEP, OG2_RAM)."""
    with open(os.environ["OG2_JOB"], encoding="utf-8") as f:
        job = json.load(f)
    return host_job(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"])


def host_job(job, keep, ram, layer=None, clock=time.time):
    """The P8/P9 job's body: its exit (0 ran, findings or not; 2 HARNESS; 3 no sudo -n).  LAYER: None
    (the RealLayer), a layer class (made with (RAM/parity, KEEP)) or a layer."""
    try:
        return _host_job(job, keep, ram, layer, clock)
    except NoSudo as x:
        print(f"HARNESS: {x}", file=sys.stderr, flush=True)
        return 3
    except Harness as x:
        print(f"HARNESS: {x}", file=sys.stderr, flush=True)
        return 2


def _host_job(job, keep, ram, layer, clock):
    prop, fs = parse_target(job.get("target"))
    p = dict(job.get("params") or {})
    seed = int(p.get("seed", job.get("seed") or 0))
    ntrees = p.get("trees")
    directions = _directions(p.get("directions"))
    tools = check_tools(job.get("tools"))
    wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
    start = clock()
    margin = float(p.get("margin_s", min(600.0, wall / 4)))
    stop_at, hard = start + wall - margin, start + wall
    work = os.path.join(os.path.abspath(ram), "parity")
    os.makedirs(work, exist_ok=True)
    os.makedirs(keep, exist_ok=True)
    write_key(os.path.join(work, "key"))
    layer = make_layer(layer, work, keep)
    layer.check()
    cases =os.path.join(keep, "artifacts", "cases")
    os.makedirs(cases, exist_ok=True)
    n = len([x for x in os.listdir(cases) if x.endswith(".case")])
    done = found = 0
    limits = {"cut": {}, "refused": {}}
    try:
        versions = {t: tool_version(layer, tools[t], t) for t in ("restic", "rustic")}
        print(f"parity {prop} {fs}: seed {seed}, {TOOL['restic']} {versions['restic']}, "
              f"{TOOL['rustic']} {versions['rustic']}", flush=True)
        for k in itertools.count():
            if ntrees is not None and k >= int(ntrees):
                break
            if k and clock() > stop_at:
                break
            tree = T.generate(seed + k, fs, prop == "P9")
            here = {}
            res = run_tree(tree, directions, tools, versions, layer, work, hard, clock, limits=here)
            done += 1
            for how, d in here.items():
                for what, c in d.items():
                    limits[how][what] = limits[how].get(what, 0) + c
            for d, raws in sorted(res.items()):
                n += 1
                rel = f"artifacts/cases/{n}.case"
                case = {"v": 1, "prop": prop, "fs": fs, "direction": d, "tree": tree, "seed": seed + k,
                        "target": job.get("target"), "tools_versions": versions}
                with open(os.path.join(keep, rel), "w", encoding="utf-8") as f:
                    json.dump(case, f, sort_keys=True)
                rows = []
                for raw in raws:
                    raw.update(input=rel, replay=replay_command(rel), tree=k, seed=seed + k, target=job.get("target"))
                    rows.append(json.dumps(raw, sort_keys=True, ensure_ascii=True))
                with open(os.path.join(keep, "findings.jsonl"), "a", encoding="utf-8") as f:
                    f.write("".join(r + "\n" for r in rows))
                found += len(raws)
            print(f"tree {k} (seed {seed + k}): {sum(len(v) for v in res.values())} finding(s)"
                  f"{limits_text(here)}", flush=True)
    finally:
        layer.cleanup()
        with open(os.path.join(keep, "artifacts", "parity.json"), "w", encoding="utf-8") as f:
            json.dump({"prop": prop, "fs": fs, "seed": seed, "trees": done, "cases": n, "findings": found,
                       "directions": directions, "limits": limits}, f, sort_keys=True)
    return 0


def replay_case(case, tools, work_dir, layer=None):
    """One case again (its tree, fs and direction): {"result", "findings", "tail"} (and "sigs")."""
    lines = []

    def log(s):
        lines.append(str(s))

    work = os.path.join(os.path.abspath(work_dir), "parity")
    try:
        if not isinstance(case, dict) or not isinstance(case.get("tree"), dict):
            raise Harness("not a P8/P9 case (no tree)")
        d = case.get("direction")
        if isinstance(d, str) and d.startswith("backup:"):
            t = {v: k for k, v in TOOL.items()}.get(d.split(":", 1)[1])
            directions = [f"{TOOL[t]}->{TOOL[t]}"] if t else []
        else:
            directions = _directions([d])
        tools = check_tools(tools)
        os.makedirs(work, exist_ok=True)
        write_key(os.path.join(work, "key"))
        layer = make_layer(layer, work, work)
        layer.check()
        try:
            versions = {t: tool_version(layer, tools[t], t) for t in ("restic", "rustic")}
            res = run_tree(dict(case["tree"], fs=case.get("fs") or case["tree"]["fs"]), directions, tools, versions,
                           layer, work, log=log)
        finally:
            layer.cleanup()
        raws = [r for v in res.values() for r in v]
        if isinstance(d, str) and d.startswith("backup:"):
            raws = [r for r in raws if r["fields"]["direction"] == d]
        for r in raws:
            log(f"{r['fields']['direction']}: {r['summary']}")
        out = {"result": "fail" if raws else "pass", "findings": raws, "tail": "\n".join(lines[-40:])}
        try:
            from . import sig as SIG
            out["sigs"] = sorted({SIG.raw_sig(r) for r in raws})
        except ImportError:
            pass
        return out
    except Harness as x:
        log(f"HARNESS: {x}")
        return {"result": "error", "findings": [], "tail": "\n".join(lines[-40:])}


def minimize_case(case, sig, tools, work_dir, layer=None, budget=40, log=None):
    """CASE's tree shrunk (trees.Shrinker: entries, then numbers) while its replay still fails with
    SIG: (the smaller case, tries).  For a minimize job; each try is one replay_case."""
    n = [0]

    def still_fails(tree):
        n[0] += 1
        r = replay_case(dict(case, tree=tree), tools, os.path.join(work_dir, f"try{n[0]}"), layer)
        return r["result"] == "fail" and sig in (r.get("sigs") or ())
    sh = T.Shrinker(still_fails, budget=budget, log=log)
    tree = sh.shrink(case["tree"])
    return dict(case, tree=tree, minimized={"from": len(case["tree"]["entries"]), "to": len(tree["entries"]),
                                            "tries": sh.runs, "sig": sig}), sh.runs


def main(argv):
    import argparse
    ap = argparse.ArgumentParser(prog="parity.py", description="OtterGrind2 P8/P9 tree parity (§4.2)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("replay", help="run one case file again (as root through sudo -n)")
    r.add_argument("case")
    r.add_argument("--restic", required=True)
    r.add_argument("--rustic", required=True)
    r.add_argument("--work", help="a work dir (default ./parity-work)")
    c = sub.add_parser("cleanup", help="unmount and detach what KEEP/loops names")
    c.add_argument("keep")
    c.add_argument("work")
    a = ap.parse_args(argv)
    if a.cmd == "cleanup":
        cleanup(a.keep, os.path.abspath(a.work))
        return 0
    with open(a.case, encoding="utf-8") as f:
        case = json.load(f)
    work = os.path.abspath(a.work or "parity-work")
    os.makedirs(work, exist_ok=True)
    res = replay_case(case, {"restic": os.path.abspath(a.restic), "rustic": os.path.abspath(a.rustic)}, work)
    print(res["tail"])
    print(json.dumps({"result": res["result"], "findings": [r["fields"] for r in res["findings"]]}, indent=1))
    return {"pass": 0, "fail": 1}.get(res["result"], 2)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
