#!/usr/bin/env python3
"""S4b `[bb]`: restic-bko and rustic-bko under faults (ottergrind2.md §4.4 "S4b", rules 1-6, §10's S4b
plants; OG2-8).  The host job class `fault` (targets bb.kill, bb.enospc, bb.torn) and the case runner
the fault guest's bb.* targets share (bbguest.py: bb.eio, bb.flaky-errors, bb.flaky-drops,
bb.power-cut).  Every finding is a fork item (§4.4: "Every S4b finding is a fork item"); og2 fixes only
its own harness.

A case (gen_case, from a seed): the fault, the tool (restic or rustic), the operation it meets, the
source's fs (ext4, xfs, btrfs; the repo and restore targets on the same fs: never tmpfs), a load tree
(bbtool.load_tree) and the fault's draws.  run_case() on an Env:
  1. the source fs planted with the tree's entries and recorded (fsmeta); the repo fs, `init`, backup
     og2-s0; the late entries planted and the source recorded again (og2-s1's record);
  2. the fault: kill (SIGKILL to the tool's own process group at a uniform time in a calibrated wall:
     the same operation timed on a throwaway copy first; `sudo -n setsid sh -c 'echo $$ >KEEP/tool.pid;
     exec ABS ...'`, ABS from the job JSON, never sudo's pid, never pgrep), ENOSPC (the repo's or the
     target's fs filled to a drawn room by a filler file, removed after: the fault gone), torn (the
     repo copied at a kill, then its newest pack, index or snapshot file truncated at a drawn offset or
     deleted; the next backup, check and restores on the copy), and in the fault guest EIO, dm-flakey
     error_writes and drop_writes and the power cut (bbguest.py);
  3. the checks, the fault gone: both tools' `check --read-data` on the repo (restic-bko's `unlock`
     first when a lock left by the kill stops it), every og2-sN snapshot restored by the case's tool
     onto a fresh fs and compared with its source record (fsmeta.differences), the restore over the
     leftovers (rule 5) for a faulted restore, the next backup after a tear;
  4. bbtool.judge(): rules 1-6, raw findings of kind "fault" with the fork's tool and version.

Envs: HostEnv (a grind host: loop images under the job's RAM dir, `sudo -n`, parity.RealLayer's loop
bookkeeping in KEEP/loops), DmEnv (root shell commands on dm linear maps over scratch disks: the fault
guest over ssh, or a fork item's --dm-loop replay over loop devices in a throwaway VM), FakeEnv
(og2's unit tests: plain directories, the faults as marker files a stand-in tool honors).

host_job(): a `fault` job's body: cases until the wall less a margin; KEEP/artifacts/cases/N.case,
KEEP/findings.jsonl, KEEP/artifacts/bbfault.json (cases, verdicts, what cleanup left).  Cleanup
accounting: no loop device or mount of the job's left after it (HostEnv.left()), else HARNESS.  Exit 0
ran (findings or not), 2 HARNESS, 3 no `sudo -n`.

Commands (python3 bbfault.py ...; also from a fork item's files/):
  replay CASE --restic ABS --rustic ABS [--work DIR] [--dm-loop]
                    the case again (host faults as root by sudo -n; guest faults only with --dm-loop,
                    in a throwaway Linux VM as root: dm maps over loop devices); exit 1 when it finds
  cleanup KEEP WORK unmount and detach what KEEP/loops names
  exit-probe --restic ABS --rustic ABS --work DIR
                    the tools' exit codes in known failures vs bbtool.EXIT (rule 4's tables, OG2-8)
  soak N --restic ABS --rustic ABS --work DIR
                    N small host jobs, then `losetup -a` and /proc/mounts: nothing of WORK's left
"""

import json
import os
import posixpath
import random
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

try:
    from . import bbtool as B
    from . import faults as F
    from . import parity as P
    from . import trees as T
except ImportError:                              # a script: og2lib/ or a fork item's files/
    import bbtool as B
    import faults as F
    import parity as P
    import trees as T

HERE = os.path.dirname(os.path.abspath(__file__))
TARGETS = tuple(f"bb.{f}" for f in B.HOST_FAULTS)
GUEST_TARGETS = tuple(f"bb.{f}" for f in B.GUEST_FAULTS)
FSES = ("ext4", "xfs", "btrfs")
ROLES = ("repo", "src", "tgt", "dst")             # the fault guest's scratch disks 0-3
TOOL_TIMEOUT_S = 1800
MARGIN_S = 600
CASE_FILES = ("bbfault.py", "bbtool.py", "faults.py", "parity.py", "trees.py")
REPLAY_ROWS_MAX = 6                               # host S4b cases a replay job reruns


class Harness(P.Harness):
    """og2's own failure: HARNESS, never a finding."""


NoSudo = P.NoSudo


class SetupFailed(Exception):
    """A step before the fault failed (init, the first backups): the case is skipped, no finding (the
    fault-free round trip is P8's)."""


# --- cases -----------------------------------------------------------------------------------------

def _range(rng, r, default):
    lo, hi = (r or default)
    return round(rng.uniform(float(lo), float(hi)), 4)


def gen_case(target, seed, params=None, fs_ok=FSES):
    """A case of TARGET (bb.FAULT) from SEED.  PARAMS narrow it (a plant's or a replay's): tool, ops
    [..], fs, bulk_mib, frac [lo, hi] (kill, torn, power-cut: the fraction of the calibrated wall),
    room_frac [lo, hi] (enospc), torn {kind, mode, offset_frac}, flakey {up, down}."""
    p = dict(params or {})
    fault = str(target or "")[3:]
    if not str(target or "").startswith("bb.") or fault not in B.FAULTS:
        raise Harness(f"target {target!r}: bb.FAULT, FAULT one of {', '.join(B.FAULTS)}")
    rng = random.Random(f"og2-s4b:{fault}:{seed}")
    tool = p.get("tool") or rng.choice(B.TOOLS)
    ops = [o for o in (p.get("ops") or B.OPS[fault]) if o in B.OPS[fault]]
    if not ops:
        raise Harness(f"ops {p.get('ops')}: none of {B.OPS[fault]}")
    op = rng.choice(ops)
    fs = p.get("fs") or rng.choice([f for f in FSES if f in fs_ok] or list(FSES))
    case = {"v": 1, "s4b": True, "target": f"bb.{fault}", "fault": fault, "tool": tool, "op": op, "fs": fs,
            "seed": int(seed), "tree": B.load_tree(seed, fs, int(p.get("bulk_mib") or rng.choice([24, 48, 64])))}
    if fault in ("kill", "torn", "power-cut"):
        case["frac"] = _range(rng, p.get("frac"), (0.05, 0.95))
    if fault == "enospc":
        case["room_frac"] = _range(rng, p.get("room_frac"), (0.02, 0.8))
    if fault == "torn":
        t = dict(p.get("torn") or {})
        case["torn"] = {"kind": t.get("kind") or rng.choice(["pack", "pack", "index", "snapshot"]),
                        "mode": t.get("mode") or rng.choice(["truncate", "truncate", "delete"]),
                        "offset_frac": float(t.get("offset_frac", rng.random()))}
    if fault in ("flaky-errors", "flaky-drops"):
        fl = dict(p.get("flakey") or {})
        case["flakey"] = {"up": int(fl.get("up", rng.randrange(0, 4))), "down": int(fl.get("down", rng.randrange(1, 4)))}
    if fault == "eio":
        case["range_seed"] = rng.randrange(1 << 30)
    return case


# --- envs ------------------------------------------------------------------------------------------

def _tail_text(b, n=20000):
    s = b.decode("utf-8", "replace") if isinstance(b, bytes) else (b or "")
    return s[-n:]


class HostEnv(P.RealLayer):
    """A grind host: loop images in WORK, everything root by `sudo -n`, the tools by absolute path."""

    faults = B.HOST_FAULTS

    def __init__(self, work, keep, tools, python=None):
        super().__init__(work, keep, python)
        os.makedirs(self.work, exist_ok=True)
        os.makedirs(self.keep, exist_ok=True)
        self.tools = dict(tools)
        self.key = os.path.join(self.work, "key")
        P.write_key(self.key)

    def join(self, *a):
        return os.path.join(*a)

    def mkfs(self, role, fs, size):
        return self.make_fs(role, fs, size)

    def drop(self, role):
        self.drop_fs(role)

    def reset(self):
        for role in list(self.mps):
            self.drop_fs(role)

    def plant_entries(self, mp, tree, which):
        return P.RealLayer.plant(self, {"entries": tree[which]}, mp)

    def rec(self, path):
        return B.clean_record(self.record(path))

    def run(self, tool, args, timeout=TOOL_TIMEOUT_S, kill_at=None):
        """{rc, out, secs, fired}: TOOL (the job's absolute path) as root in a process group of its own;
        KILL_AT: SIGKILL to that group at KILL_AT s (fired: it was still running)."""
        path = self.tools[tool]
        if not os.path.isabs(path):
            raise Harness(f"tool {path!r}: not an absolute path (§4)")
        pidf = os.path.join(self.keep, "tool.pid")
        try:
            os.unlink(pidf)
        except OSError:
            pass
        argv = ["sudo", "-n", "setsid", "sh", "-c", 'echo $$ >"$1"; shift; exec "$@"', "sh", pidf, path] + list(args)
        t0 = time.time()
        p = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        P._add_pid(self.keep, p.pid)

        def kill_group():
            pid = self._pid(pidf)
            return bool(pid) and subprocess.run(["sudo", "-n", "kill", "-KILL", "--", f"-{pid}"],
                                                capture_output=True).returncode == 0
        fired = False
        try:
            if kill_at is not None:
                while p.poll() is None and time.time() - t0 < kill_at:
                    time.sleep(0.02)
                if p.poll() is None:
                    fired = kill_group()
            try:
                out, _ = p.communicate(timeout=max(60, int(timeout)))
            except subprocess.TimeoutExpired:
                kill_group()
                p.communicate(timeout=60)
                raise Harness(f"{os.path.basename(path)} {' '.join(args[-3:])}: still running after {timeout} s")
        except BaseException:
            if p.poll() is None:                     # a stop (SIGINT/SIGTERM) mid-run: its group goes first
                kill_group()
                try:
                    p.communicate(timeout=60)
                except (subprocess.TimeoutExpired, OSError):
                    pass
            raise
        return {"rc": p.returncode, "out": _tail_text(out), "secs": round(time.time() - t0, 2), "fired": fired}

    def _pid(self, pidf, wait=3.0):
        end = time.time() + wait
        while time.time() < end:
            try:
                with open(pidf) as f:
                    s = f.read().strip()
                if s.isdigit():
                    return int(s)
            except OSError:
                pass
            time.sleep(0.02)
        return None

    def copy(self, src, dst):
        self.root(["cp", "-a", "--reflink=auto", self._inside(src), self._inside(dst)], what="cp -a")

    def rm(self, path):
        self.remove(path)

    def files(self, d):
        rc, out, _ = self.root(["find", self._inside(d), "-type", "f", "-printf", "%P\\t%s\\t%T@\\n"], check=False,
                               what="find")
        rows = []
        for ln in out.splitlines():
            parts = ln.split("\t")
            if len(parts) == 3:
                rows.append([parts[0], int(parts[1]), int(float(parts[2]) * 1e9)])
        return sorted(rows)

    def tear(self, path, mode, offset):
        p = self._inside(path)
        if mode == "delete":
            self.root(["rm", "-f", "--", p], what="rm")
        else:
            self.root(["truncate", "-s", str(int(offset)), "--", p], what="truncate")

    def fill(self, mp, room):
        """Leave ROOM bytes free for root on MP's fs (a filler file, .og2-filler); the bytes filled."""
        st = os.statvfs(mp)
        free = st.f_bfree * st.f_frsize
        n = max(0, free - int(room)) // (1 << 20) * (1 << 20)
        if n:
            self.root([self.python, "-c", FILLER_PY, self._inside(mp), str(n)], check=False, what="filler")
        self.root(["sync"], check=False)
        return n

    def unfill(self, mp):
        self.root([self.python, "-c", FILLER_PY, self._inside(mp), "0"], check=False, what="filler")
        self.root(["sync"], check=False)

    def sync(self):
        self.root(["sync"], check=False)

    def left(self):
        """Cleanup accounting: [what of this job is still attached or mounted] (loop devices backed by a
        file under WORK, mounts under WORK)."""
        out = []
        rc, text, _ = self.root(["losetup", "-a"], check=False, what="losetup -a")
        for ln in text.splitlines():
            if self.work + os.sep in ln:
                out.append(["loop", ln.split(":", 1)[0]])
        out += [["mount", m] for m in mounts_under(self.work)]
        return out


# The filler (ENOSPC): MP/.og2-filler of N bytes (0: removed), MP's own times kept, so the fault leaves
# no trace in a restore target's root.
FILLER_PY = r"""
import os, sys
mp, n = sys.argv[1], int(sys.argv[2])
st = os.stat(mp)
p = os.path.join(mp, ".og2-filler")
if n:
    fd = os.open(p, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        try:
            os.posix_fallocate(fd, 0, n)
        except OSError:
            b = bytes(1 << 20)
            for _ in range(n >> 20):
                try:
                    os.write(fd, b)
                except OSError:
                    break
    finally:
        os.close(fd)
elif os.path.exists(p):
    os.unlink(p)
os.utime(mp, ns=(st.st_atime_ns, st.st_mtime_ns))
"""


def mounts_under(work, path="/proc/mounts"):
    out = []
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            for ln in f:
                parts = ln.split()
                if len(parts) >= 2:
                    mp = re.sub(r"\\([0-7]{3})", lambda m: chr(int(m.group(1), 8)), parts[1])
                    if mp == work or mp.startswith(work.rstrip("/") + "/"):
                        out.append(mp)
    except OSError:
        pass
    return out


class FakeEnv:
    """og2's unit tests: plain directories for filesystems, the tools called directly (tests/bbfault/
    faketool.py), the faults as marker files it honors (.og2-fake-room, .og2-fake-fault)."""

    faults = B.FAULTS
    fake = True

    def __init__(self, work, keep, tools, slow=0.0):
        self.work, self.keep = os.path.abspath(work), keep
        self.tools = dict(tools)
        self.slow = slow
        os.makedirs(self.work, exist_ok=True)
        self.key = os.path.join(self.work, "key")
        P.write_key(self.key)
        self.roles = set()
        self.calls = []
        self.leak = []

    def check(self):
        pass

    def join(self, *a):
        return os.path.join(*a)

    def mp(self, role):
        return os.path.join(self.work, "mnt", role)

    def mkfs(self, role, fs, size):
        self.drop(role)
        os.makedirs(self.mp(role))
        self.roles.add(role)
        self.calls.append(("mkfs", role, fs))
        return self.mp(role)

    def drop(self, role):
        shutil.rmtree(self.mp(role), ignore_errors=True)
        self.roles.discard(role)

    def reset(self):
        for r in list(self.roles):
            self.drop(r)

    def plant_entries(self, mp, tree, which):
        return T.plant(mp, {"entries": tree[which]})

    def rec(self, path):
        return B.clean_record(P.fake_record(path))

    def run(self, tool, args, timeout=TOOL_TIMEOUT_S, kill_at=None):
        self.calls.append(("tool", tool, tuple(args)))
        env = dict(os.environ, FAKE_S_PER_MIB=str(self.slow))
        t0 = time.time()
        p = subprocess.Popen([self.tools[tool]] + list(args), stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             stdin=subprocess.DEVNULL, env=env, start_new_session=True)
        fired = False
        if kill_at is not None:
            while p.poll() is None and time.time() - t0 < kill_at:
                time.sleep(0.01)
            if p.poll() is None:
                try:
                    os.killpg(p.pid, signal.SIGKILL)
                    fired = True
                except (ProcessLookupError, PermissionError):   # it has just ended (EPERM on a Mac)
                    pass
        out, _ = p.communicate(timeout=timeout)
        return {"rc": p.returncode, "out": _tail_text(out), "secs": round(time.time() - t0, 2), "fired": fired}

    def copy(self, src, dst):
        shutil.copytree(src, dst, symlinks=True)

    def rm(self, path):
        if os.path.isdir(path) and not os.path.islink(path):
            shutil.rmtree(path, ignore_errors=True)
        elif os.path.lexists(path):
            os.unlink(path)

    def files(self, d):
        rows = []
        for dp, _, fns in os.walk(d):
            for n in fns:
                st = os.lstat(os.path.join(dp, n))
                rows.append([os.path.relpath(os.path.join(dp, n), d), st.st_size, st.st_mtime_ns])
        return sorted(rows)

    def tear(self, path, mode, offset):
        if mode == "delete":
            os.unlink(path)
        else:
            os.truncate(path, int(offset))

    def _used(self, mp):
        return sum(os.lstat(os.path.join(dp, n)).st_size for dp, _, fns in os.walk(mp) for n in fns
                   if not n.startswith(".og2-"))

    def fill(self, mp, room):
        self._marker(mp, "room", {"room": int(room), "base": self._used(mp)})
        return 1

    def unfill(self, mp):
        self._marker(mp, "room", None)

    def sectors(self, role):
        return 1 << 22

    def fiemap(self, mp):
        """One pseudo extent a file, shared by its hard links (as FIEMAP reports them)."""
        out, at, seen = {}, 1 << 20, {}
        for rel, size, _ in self.files(mp):
            if size and not os.path.basename(rel).startswith(".og2-"):
                st = os.lstat(os.path.join(mp, rel))
                if (st.st_dev, st.st_ino) not in seen:
                    seen[(st.st_dev, st.st_ino)] = [(at, size)]
                    at += (size // (1 << 20) + 2) << 20
                out[rel] = seen[(st.st_dev, st.st_ino)]
        return out

    def _marker(self, mp, name, doc):
        """Write (DOC) or remove (None) MP/.og2-fake-NAME, keeping MP's times (a real fault leaves no file)."""
        st = os.stat(mp)
        p = os.path.join(mp, f".og2-fake-{name}")
        if doc is None:
            if os.path.exists(p):
                os.unlink(p)
        else:
            with open(p, "w") as f:
                json.dump(doc, f)
        os.utime(mp, ns=(st.st_atime_ns, st.st_mtime_ns))

    def arm(self, role, spec):
        mp = self.mp(role)
        doc = dict(spec, t=time.time())
        if spec["kind"] == "error":
            doc["files"] = B.files_meeting(self.fiemap(mp), spec["start"], spec["len"])
            doc["writes"] = role == "tgt"
            doc["all"] = role == "tgt"
        self._marker(mp, "fault", doc)
        self.calls.append(("arm", role, spec["kind"]))

    def disarm(self, role):
        self._marker(self.mp(role), "fault", None)

    def remount(self, role):
        self.calls.append(("remount", role))

    def sync(self):
        pass

    def power_cut(self, tool, args, at):
        r = self.run(tool, args, kill_at=at)
        self.calls.append(("power-cut", tool))
        return dict(r, out="", rc=None)

    def cleanup(self):
        self.reset()

    def left(self):
        return list(self.leak) + [["mount", self.mp(r)] for r in sorted(self.roles)]


class DmEnv:
    """Root shell commands on dm linear maps over scratch devices (one a role, ROLES order): the fault
    guest over ssh (bbguest.py) or a fork item's --dm-loop replay.  SH(cmd, stdin, timeout) -> (rc, out,
    err) runs as root; BASE holds bbtool.py, trees.py, fsmeta.py, the key and tools/; dm devices are
    faults.dm_name(RUN, JOB, ROLE) (og2-RUN-JOB-*), mounts BASE/mnt/ROLE (faults.cleanup_script's)."""

    faults = B.FAULTS
    fake = False

    def __init__(self, sh, devs, run, job, tools, base="/root/og2", reboot=None):
        self.sh_, self.devs, self.run_id, self.job_id = sh, dict(devs), run, job
        self.tools, self.base, self.reboot = dict(tools), base, reboot
        self.key = posixpath.join(base, "key")
        self.live = {}                               # role -> fs, mounted
        self.n = 0

    def join(self, *a):
        return posixpath.join(*a)

    def check(self):
        pass

    def sh(self, cmd, stdin=None, timeout=600, what=None, check=True):
        rc, out, err = self.sh_(cmd, stdin, timeout)
        if check and rc:
            raise Harness(f"{what or cmd[:60]}: exit {rc}: {(err or out).strip()[-300:]}")
        return rc, out, err

    def js(self, cmd, timeout=600, stdin=None, what=None):
        rc, out, err = self.sh(cmd, stdin, timeout, what, check=False)
        line = (out.strip().splitlines() or [""])[-1]
        try:
            return json.loads(line)
        except ValueError:
            raise Harness(f"{what or cmd[:60]}: exit {rc}, no JSON: {(err or out).strip()[-300:]}")

    def name(self, role):
        return F.dm_name(self.run_id, self.job_id, role)

    def mp(self, role):
        return posixpath.join(self.base, "mnt", role)

    def dev(self, role):
        return self.devs[role]

    def _linear(self, role):
        nm, d = self.name(role), shlex.quote(self.dev(role))
        return (f"S=$(blockdev --getsz {d}); dmsetup create {nm} --table \"0 $S linear $(readlink -f {d}) 0\" "
                f"&& udevadm settle")

    def mkfs(self, role, fs, size=None):
        self.drop(role)
        mk = " ".join(shlex.quote(x) for x in P.MKFS[fs])
        self.sh(f"set -e; {self._linear(role)}; {mk} /dev/mapper/{self.name(role)}; mkdir -p {self.mp(role)}; "
                f"mount -o noatime /dev/mapper/{self.name(role)} {self.mp(role)}", timeout=300, what=f"mkfs {role}")
        self.live[role] = fs
        return self.mp(role)

    def drop(self, role):
        self.sh(f"umount {self.mp(role)} 2>/dev/null || umount -l {self.mp(role)} 2>/dev/null; "
                f"dmsetup remove --retry {self.name(role)} 2>/dev/null; true", check=False, timeout=120)
        self.live.pop(role, None)

    def reset(self):
        for role in list(self.live):
            self.drop(role)

    def reattach(self):
        """After a power cut: the maps again over the same disks and the filesystems mounted (no mkfs)."""
        for role, fs in sorted(self.live.items()):
            self.sh(f"set -e; {self._linear(role)}; mkdir -p {self.mp(role)}; "
                    f"mount -o noatime /dev/mapper/{self.name(role)} {self.mp(role)}", timeout=300,
                    what=f"remount {role} after the cut")

    def plant_entries(self, mp, tree, which):
        self.sh(f"cat >{self.base}/tree.json", stdin=json.dumps(tree), what="tree.json")
        return [tuple(x) for x in self.js(f"python3 {self.base}/bbtool.py g-plant {self.base}/tree.json {which} "
                                          f"{shlex.quote(mp)}", what="g-plant")["fails"]]

    def rec(self, path):
        return self.js(f"python3 {self.base}/bbtool.py g-record {shlex.quote(path)}", what="g-record")["record"]

    def _toolcmd(self, tool, args, timeout, tag):
        self.n += 1
        o, pf = f"{self.base}/run{tag}.out", f"{self.base}/run{tag}.pid"
        return (f"python3 {self.base}/bbtool.py g-tool {int(timeout)} {o} {pf} "
                + " ".join(shlex.quote(x) for x in [self.tools[tool]] + list(args))), pf

    def run(self, tool, args, timeout=TOOL_TIMEOUT_S, kill_at=None):
        if kill_at is None:
            cmd, _ = self._toolcmd(tool, args, timeout, "")
            r = self.js(cmd, timeout=timeout + 60, what=f"g-tool {tool}")
            return dict(r, fired=False)
        pf = self._bg(tool, args, timeout)
        time.sleep(max(0.0, kill_at))
        rc, _, _ = self.sh(f"test -s {self.base}/bg.json || kill -KILL -- -$(cat {pf})", check=False)
        for _ in range(int(timeout) + 60):
            _, out, _ = self.sh(f"cat {self.base}/bg.json", check=False)
            if out.strip():
                break
            time.sleep(1)
        try:
            r = json.loads(out.strip().splitlines()[-1])
        except (ValueError, IndexError):
            raise Harness("the background tool left no result")
        return dict(r, fired=r.get("rc") in B.KILLED)

    def _bg(self, tool, args, timeout):
        cmd, pf = self._toolcmd(tool, args, timeout, "bg")
        self.sh(f"rm -f {self.base}/bg.json {pf}; nohup {cmd} >{self.base}/bg.json 2>/dev/null </dev/null &",
                what="g-tool in the background")
        return pf

    def power_cut(self, tool, args, at):
        """TOOL in the background, then the power cut at AT s (REBOOT: QMP quit and a fresh --snapshot
        boot on the same scratch disks), the maps and mounts again.  {rc: None, out: "", fired}."""
        if not self.reboot:
            raise Harness("a power cut needs the fault guest (DmEnv without reboot)")
        self._bg(tool, args, TOOL_TIMEOUT_S)
        time.sleep(max(0.0, at))
        rc, _, _ = self.sh(f"test -s {self.base}/bg.json", check=False)
        fired = rc != 0
        self.reboot()
        self.reattach()
        return {"rc": None, "out": "", "secs": at, "fired": fired}

    def copy(self, src, dst):
        self.sh(f"cp -a {shlex.quote(src)} {shlex.quote(dst)}", timeout=900, what="cp -a")

    def rm(self, path):
        if not path.startswith(self.base + "/"):
            raise Harness(f"{path}: not under {self.base}")
        self.sh(f"rm -rf --one-file-system -- {shlex.quote(path)}", check=False, timeout=300)

    def files(self, d):
        return self.js(f"python3 {self.base}/bbtool.py g-files {shlex.quote(d)}", what="g-files")["files"]

    def tear(self, path, mode, offset):
        self.js(f"python3 {self.base}/bbtool.py g-tear {shlex.quote(path)} {mode} {int(offset)}", what="g-tear")

    def fill(self, mp, room):
        rc, out, _ = self.sh(f"df -B1 --output=avail {mp} | tail -1", check=False)
        try:
            n = max(0, int(out.strip()) - int(room)) >> 20 << 20
        except ValueError:
            n = 0
        if n:
            self.sh(f"python3 - {shlex.quote(mp)} {n}; sync", stdin=FILLER_PY, check=False)
        return n

    def unfill(self, mp):
        self.sh(f"python3 - {shlex.quote(mp)} 0; sync", stdin=FILLER_PY, check=False)

    def sectors(self, role):
        return int(self.sh(f"blockdev --getsz /dev/mapper/{self.name(role)}")[1].strip())

    def fiemap(self, mp):
        return {k: [tuple(x) for x in v] for k, v in
                self.js(f"python3 {self.base}/bbtool.py g-fiemap {shlex.quote(mp)}", what="g-fiemap")["extents"].items()}

    def arm(self, role, spec):
        nm, d = self.name(role), shlex.quote(self.dev(role))
        lines, msgs = F.fault_table(spec, "$D", self.sectors(role))
        tbl = "\\n".join(lines)
        self.sh(f"set -e; D=$(readlink -f {d}); sync; dmsetup suspend {nm}; printf \"{tbl}\\n\" | dmsetup load {nm}; "
                f"dmsetup resume {nm}; " + "".join(f"dmsetup message {nm} 0 {m}; " for m in msgs) +
                "echo 3 >/proc/sys/vm/drop_caches", what=f"arm {role}")

    def disarm(self, role):
        nm, d = self.name(role), shlex.quote(self.dev(role))
        self.sh(f"set -e; D=$(readlink -f {d}); S=$(blockdev --getsz $D); dmsetup suspend --nolockfs {nm}; "
                f"printf \"0 $S linear $D 0\\n\" | dmsetup load {nm}; dmsetup resume {nm}", what=f"disarm {role}")

    def remount(self, role):
        self.sh(f"umount {self.mp(role)} && mount -o noatime /dev/mapper/{self.name(role)} {self.mp(role)}",
                check=False, what=f"remount {role}")

    def sync(self):
        self.sh("sync", check=False, timeout=300)

    def cleanup(self):
        self.reset()

    def left(self):
        """The job's dm maps and mounts under BASE/mnt still there (the accounting only: the fault
        guest's own end runs faults.cleanup_script, which also wipes the scratch disks)."""
        p, q = F.prefix(self.run_id, self.job_id), f"og2-{F.short(self.run_id, self.job_id)}-"   # dm_name's two forms
        rc, out, _ = self.sh(f"dmsetup ls 2>/dev/null | awk '{{print \"dm\", $1}}' | grep -e '^dm {p}' -e '^dm {q}'; "
                             f"awk '$2 ~ \"^{self.base}/mnt/\" {{print \"mount\", $2}}' /proc/mounts; echo OG2-LEFT-DONE",
                             check=False, timeout=120)
        if "OG2-LEFT-DONE" not in (out or ""):
            return [["cleanup", "no answer"]]
        return [ln.split(None, 1) for ln in out.splitlines() if ln.startswith(("dm ", "mount "))]


# --- the case runner ------------------------------------------------------------------------------------

def tag(i):
    return B.TAG.format(i)


def calibrate(env, case, a_of, repo, rmp):
    """The faulted operation's wall: OP timed on a throwaway copy of the repo (backup, prune, forget),
    onto a throwaway target (restore), or as is (check, read-only)."""
    op = case["op"]
    if op in ("restore", "restore-repo", "restore-target"):
        dst = env.mkfs("dst", case["fs"], B.image_bytes(case["tree"]))
        r = env.run(case["tool"], a_of(repo, dst))
        env.drop("dst")
        return max(0.05, r["secs"])
    if op == "check":
        return max(0.05, env.run(case["tool"], a_of(repo, None))["secs"])
    cal = env.join(rmp, "repo.cal")
    env.copy(repo, cal)
    try:
        r = env.run(case["tool"], a_of(cal, None))
    finally:
        env.rm(cal)
    return max(0.05, r["secs"])


def _differences():
    return P.fsmeta().differences


def checks(env, repo, obs):
    out = {}
    for t in B.TOOLS:
        r = env.run(t, B.args_of(t, "check", repo, env.key))
        if t == "restic" and r["rc"] and "lock" in B.causes_of(r["out"]):
            u = env.run(t, B.args_of(t, "unlock", repo, env.key))
            r = dict(env.run(t, B.args_of(t, "check", repo, env.key)), unlocked=True, unlock_rc=u["rc"])
        out[t] = {k: r.get(k) for k in ("rc", "out", "secs", "unlocked")}
    obs["checks"] = out


def restores(env, case, repo, src, recs, obs):
    r = env.run("restic", B.args_of("restic", "snapshots", repo, env.key))
    snaps = B.snapshots_of(r["rc"], r["out"])
    obs["snapshots"] = snaps
    obs["restores"] = []
    if snaps is None:
        obs["snapshots_out"] = B.tail(r["out"])
        return
    size = B.image_bytes(case["tree"])
    for s in sorted(snaps, key=lambda s: (B.tag_index(s["tags"]) or 0, s["time"] or "")):
        i = B.tag_index(s["tags"])
        if i is None or i not in recs:
            continue
        dst = env.mkfs("dst", case["fs"], size)
        rr = env.run(case["tool"], B.args_of(case["tool"], "restore", repo, env.key, src=src, dst=dst, snap=s["id"]))
        info = B.diff_info(_differences(), recs[i], env.rec(dst))
        obs["restores"].append(dict(info, tag=tag(i), id=s["id"], rc=rr["rc"], out=rr["out"]))
        env.drop("dst")


def run_case(case, env, versions, rows, log=None):
    """CASE on ENV: (observations, raw findings).  SetupFailed when a step before the fault fails."""
    log = log or (lambda m: None)
    fault, tool, op, fs, tree = case["fault"], case["tool"], case["op"], case["fs"], case["tree"]
    if fault not in env.faults:
        raise Harness(f"{type(env).__name__} has no {fault} fault")
    probs = B.valid(tree)
    if probs:
        raise Harness(f"tree: {'; '.join(probs[:3])}")
    size, key = B.image_bytes(tree), env.key
    obs = {"case": {k: case.get(k) for k in ("fault", "op", "tool", "fs", "seed")}}

    def A(o, repo_, **kw):
        return B.args_of(tool, o, repo_, key, **kw)

    def must(r, what):
        if r["rc"]:
            raise SetupFailed(f"{what}: exit {r['rc']}: {' | '.join(B.tail(r['out'], 4))}")
        return r

    src = env.mkfs("src", fs, size)
    fails = env.plant_entries(src, tree, "entries")
    if fails:
        raise Harness(f"planting failed: {fails[:3]}")
    recs = {0: env.rec(src)}
    rmp = env.mkfs("repo", fs, size)
    repo = env.join(rmp, "repo")
    must(env.run(tool, A("init", repo)), "init")
    must(env.run(tool, A("backup", repo, src=src, tag=tag(0))), "backup og2-s0")
    if env.plant_entries(src, tree, "late"):
        raise Harness("planting the late entries failed")
    recs[1] = env.rec(src)
    tgt = None
    rng = random.Random(f"og2-s4b-run:{case.get('range_seed') or case['seed']}")

    def setup_s1():
        must(env.run(tool, A("backup", repo, src=src, tag=tag(1))), "backup og2-s1")

    def restore_to(repo_, dst):
        return A("restore", repo_, src=src, dst=dst, snap="latest")

    if op == "backup":
        a_of = lambda rp, _d: A("backup", rp, src=src, tag=tag(1))
    elif op in ("restore", "restore-repo", "restore-target"):
        setup_s1()
        a_of = lambda rp, d: restore_to(rp, d)
    elif op == "prune" and fault in ("enospc", "flaky-errors"):
        setup_s1()
        must(env.run(tool, A("forget", repo)), "forget og2-s0")
        a_of = lambda rp, _d: A("prune", rp)
    elif op in ("prune", "forget"):
        setup_s1()
        a_of = lambda rp, _d: A("forget-prune" if op == "prune" else "forget", rp)
    elif op == "check":
        setup_s1()
        a_of = lambda rp, _d: A("check", rp)
    else:
        raise Harness(f"op {op!r}")
    is_restore = op.startswith("restore")
    if is_restore:
        tgt = env.mkfs("tgt", fs, size)

    if fault in ("kill", "torn"):
        before = {r[0] for r in env.files(repo)} if fault == "torn" else set()
        at = case["frac"] * calibrate(env, case, a_of, repo, rmp)
        r = env.run(tool, a_of(repo, tgt), kill_at=at)
        obs["op"] = dict(r, kill_at=round(at, 3))
        if fault == "torn":
            tr = env.join(rmp, "repo.torn")
            env.copy(repo, tr)
            repo = tr
            sn = B.snapshots_of(*(lambda x: (x["rc"], x["out"]))(env.run("restic", B.args_of("restic", "snapshots", tr, key))))
            new = any(B.tag_index(s["tags"]) == 1 for s in sn or ())
            obs["torn"] = tear(env, case, tr, before, new)
            recs[2] = recs[1]
            obs["next_backup"] = {k: v for k, v in env.run(tool, A("backup", tr, src=src, tag=tag(2))).items()
                                  if k in ("rc", "out", "secs")}
    elif fault == "enospc":
        mp = tgt if is_restore else rmp
        need = B.tree_bytes(tree) if is_restore else (
            sum(e["size"] for e in tree["late"]) if op == "backup" else max(1 << 20, B.tree_bytes(tree) // 4))
        room = int(case["room_frac"] * need)
        filled = env.fill(mp, room)
        r = env.run(tool, a_of(repo, tgt))
        env.unfill(mp)
        obs["op"] = dict(r, room=room, filled=filled)
    elif fault == "eio":
        if op == "backup":
            ext = env.fiemap(src)
            start, ln = B.pick_bad_range(rng, ext, env.sectors("src"))
            obs["src"] = {"fault_list": B.files_meeting(ext, start, ln), "range": [start, ln]}
            role = "src"
        elif op == "restore-repo":
            ext = {k: v for k, v in env.fiemap(rmp).items() if k.startswith("repo/data/")}
            start, ln = B.pick_bad_range(rng, ext, env.sectors("repo"), in_file=0.9)
            obs["repo_fault"] = {"files": B.files_meeting(ext, start, ln), "range": [start, ln]}
            role = "repo"
        else:
            sec = env.sectors("tgt")
            start, ln = B.pick_bad_range(rng, {}, sec, in_file=0)
            role = "tgt"
        env.arm(role, {"kind": "error", "start": start, "len": ln})
        try:
            r = env.run(tool, a_of(repo, tgt))
            env.sync()
        finally:
            env.disarm(role)
        if role == "tgt":
            env.remount("tgt")
        obs["op"] = dict(r, fired=bool(obs.get("src", {}).get("fault_list")) if role == "src" else True)
    elif fault in ("flaky-errors", "flaky-drops"):
        fl = case["flakey"]
        mode = "error_writes" if fault == "flaky-errors" else "drop_writes"
        t0 = time.time()
        env.arm("repo", {"kind": "flakey", "up": fl["up"], "down": fl["down"], "mode": mode})
        try:
            r = env.run(tool, a_of(repo, tgt))
            env.sync()
        finally:
            t1 = time.time()
            env.disarm("repo")
        env.remount("repo")
        obs["op"] = dict(r, fired=(t1 - t0) > fl["up"], window=round(t1 - t0, 2))
    elif fault == "power-cut":
        at = case["frac"] * calibrate(env, case, a_of, repo, rmp)
        obs["op"] = dict(env.power_cut(tool, a_of(repo, tgt), at), cut_at=round(at, 3))
    else:
        raise Harness(f"fault {fault!r}")

    # The fault is gone: what it left.
    rc = obs["op"].get("rc")
    if is_restore:
        if rc == 0:
            obs["op_restore"] = B.diff_info(_differences(), recs[1], env.rec(tgt))
        if fault in ("kill", "enospc", "eio"):
            rr = env.run(tool, a_of(repo, tgt))
            obs["rerestore"] = dict(B.diff_info(_differences(), recs[1], env.rec(tgt)), rc=rr["rc"], out=rr["out"])
    checks(env, repo, obs)
    restores(env, case, repo, src, recs, obs)
    if op == "backup":
        obs["new_snapshot"] = any(B.tag_index(s["tags"]) == 1 for s in obs.get("snapshots") or ())
    found = B.judge(case, obs, versions, rows)
    log(f"case {case['fault']}/{case['op']}/{case['tool']}/{case['fs']} seed {case['seed']}: "
        f"op exit {rc}{' (fired)' if obs['op'].get('fired') else ''}, {len(found)} finding(s)")
    return obs, found


KIND_DIR = {"pack": "data/", "index": "index/", "snapshot": "snapshots/"}


def pick_torn(files, kind, before, new_snapshot):
    """The newest file of KIND in FILES ([rel, size, mtime_ns]) (another kind's when there is none),
    and its state: committed when it was there before the killed operation or that operation's
    snapshot exists, else writing."""
    order = [kind] + [k for k in KIND_DIR if k != kind]
    for k in order:
        c = [f for f in files if f[0].startswith(KIND_DIR[k])]
        if c:
            f = max(c, key=lambda x: (x[2], x[0]))
            return k, f, "committed" if (new_snapshot or f[0] in before) else "writing"
    return None, None, None


def tear(env, case, repo, before, new_snapshot):
    t = case["torn"]
    kind, f, state = pick_torn(env.files(repo), t["kind"], before, new_snapshot)
    if not f:
        raise Harness("torn: the repo copy holds no pack, index or snapshot file")
    mode = t["mode"] if f[1] > 0 else "delete"
    off = int(t["offset_frac"] * f[1])
    env.tear(env.join(repo, f[0]), mode, off)
    return {"file": f[0], "kind": kind, "size": f[1], "mode": mode, "offset": off if mode == "truncate" else None,
            "state": state}


# --- the host job -------------------------------------------------------------------------------------

def versions_of(env):
    out = {}
    for t in B.TOOLS:
        r = env.run(t, B.args_of(t, "version", "", ""), timeout=120)
        line = (r["out"].strip().splitlines() or [""])[0].strip()
        if r["rc"] or not line:
            raise Harness(f"{B.TOOL[t]}: no version (exit {r['rc']}: {r['out'].strip()[:200]})")
        out[t] = line[:200]
    return out


def make_env(env, work, keep, tools):
    if env is None:
        return HostEnv(work, keep, tools)
    if isinstance(env, type):
        return env(work, keep, tools)
    return env


def replay_command(case_rel):
    return (f"python3 files/bbfault.py replay input/{os.path.basename(case_rel)} "
            '--restic "${RESTIC_BKO:?the restic-bko to test, by absolute path}" '
            '--rustic "${RUSTIC_BKO:?the rustic-bko to test, by absolute path}"')


def replay_files():
    """A fork item's files/: what replay.sh runs (bbfault.py and its modules, fsmeta.py, fault-accept.tsv)."""
    return [os.path.join(HERE, f) for f in CASE_FILES] + [P.fsmeta_path(), B.accept_path()]


def write_findings(keep, rel, found, target, extra=None):
    rows = []
    for raw in found:
        raw = dict(raw, input=rel, replay=replay_command(rel), target=target, **(extra or {}))
        rows.append(json.dumps(raw, sort_keys=True, ensure_ascii=True) + "\n")
    if rows:
        with open(os.path.join(keep, "findings.jsonl"), "a", encoding="utf-8") as f:
            f.write("".join(rows))
    return len(rows)


def case_loop(job, keep, env, cases, stop_at, clock, log, summary, rows, versions, tools_rel=None):
    """Run CASES (an iterator) on ENV until STOP_AT; each its case file, findings, summary row."""
    d = os.path.join(keep, "artifacts", "cases")
    os.makedirs(d, exist_ok=True)
    n = len([x for x in os.listdir(d) if x.endswith(".case")])
    for k, case in enumerate(cases):
        if k and clock() > stop_at:
            break
        n += 1
        rel = f"artifacts/cases/{n}.case"
        doc = dict(case, tools_versions=versions, run=job.get("run"), job=job.get("job"))
        with open(os.path.join(keep, rel), "w", encoding="utf-8") as f:
            json.dump(doc, f, sort_keys=True)
        row = {"case": rel, "fault": case["fault"], "op": case["op"], "tool": case["tool"], "fs": case["fs"],
               "seed": case["seed"]}
        t0 = clock()
        try:
            obs, found = run_case(case, env, versions, rows, log)
            row.update(verdict="findings" if found else "ok", findings=len(found), exit=obs["op"].get("rc"),
                       fired=obs["op"].get("fired"))
            write_findings(keep, rel, found, job.get("target"), {"seed": case["seed"]})
            with open(os.path.join(keep, "artifacts", "cases", f"{n}.obs.json"), "w", encoding="utf-8") as f:
                json.dump(slim_obs(obs), f, sort_keys=True)
        except SetupFailed as x:
            row.update(verdict="setup-failed", why=str(x)[:300])
            log(f"case {rel}: setup failed: {x}")
        finally:
            env.reset()
            row["secs"] = round(clock() - t0, 1)
            summary["cases"].append(row)


def slim_obs(obs):
    """OBS without the records' bulk (what a fork item's evidence keeps)."""
    def cut(x):
        if isinstance(x, dict):
            return {k: cut(v) for k, v in x.items() if k not in ("before", "after")}
        if isinstance(x, list):
            return [cut(v) for v in x[:50]]
        if isinstance(x, str) and len(x) > 4000:
            return x[-4000:]
        return x
    return cut(obs)


def host_job(job, keep, ram, env=None, clock=time.time, log=None):
    """A `fault` job's body: exit 0 ran, 2 HARNESS, 3 no sudo -n.  ENV: None (HostEnv), a class
    (made with (RAM/bbfault, KEEP, tools)) or an env."""
    log = log or (lambda m: print(m, flush=True))
    summary = {"job": job.get("job"), "target": job.get("target"), "cases": [], "left": [], "harness": None}
    os.makedirs(os.path.join(keep, "artifacts"), exist_ok=True)
    rc = 0
    e = None
    try:
        target = job.get("target")
        if target not in TARGETS:
            raise Harness(f"target {target!r}: one of {', '.join(TARGETS)} (the fault guest's: {', '.join(GUEST_TARGETS)})")
        tools = P.check_tools(job.get("tools"))
        p = dict(job.get("params") or {})
        work = os.path.join(os.path.abspath(ram), "bbfault")
        os.makedirs(work, exist_ok=True)
        e = make_env(env, work, keep, tools)
        e.check()
        wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
        start = clock()
        stop_at = start + wall - float(p.get("margin_s", min(MARGIN_S, wall / 4)))
        rows = B.load_accept()
        versions = versions_of(e)
        summary["versions"] = versions
        seed = int(p.get("seed", job.get("seed") or 0))
        ncases = p.get("cases_n")
        if p.get("replay_cases"):
            replay_rows(job, keep, e, p["replay_cases"], versions, rows, log)

        def cases():
            for k in range(10 ** 6):
                if ncases is not None and k >= int(ncases):
                    return
                yield gen_case(target, seed + k, p)
        case_loop(job, keep, e, cases(), stop_at, clock, log, summary, rows, versions)
        if summary["cases"] and all(c["verdict"] == "setup-failed" for c in summary["cases"]):
            raise Harness(f"every case failed before its fault ({summary['cases'][0].get('why')})")
    except NoSudo as x:
        summary["harness"], rc = str(x), 3
    except P.Harness as x:                          # parity's (check_tools, the layer) and ours
        summary["harness"], rc = str(x), 2
    finally:
        if e is not None:
            try:
                e.cleanup()
            finally:
                summary["left"] = e.left()
        if summary["left"] and not summary["harness"]:
            summary["harness"], rc = f"cleanup left {summary['left'][:4]}", 2
        with open(os.path.join(keep, "artifacts", "bbfault.json"), "w", encoding="utf-8") as f:
            json.dump(summary, f, sort_keys=True, indent=1)
    if summary["harness"]:
        print(f"HARNESS: {summary['harness']}", file=sys.stderr, flush=True)
    return rc


def _stop(signum, frame):
    raise KeyboardInterrupt(f"signal {signum}")


def handler_main():
    """og2-host's handler for the `fault` class (hostrun's environment: OG2_JOB, OG2_KEEP, OG2_RAM).
    A stop (SIGINT, SIGTERM) ends the running tool's group and runs the cleanup before the exit."""
    signal.signal(signal.SIGTERM, _stop)
    with open(os.environ["OG2_JOB"], encoding="utf-8") as f:
        job = json.load(f)
    return host_job(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"])


# --- replay (og2 replay, a fork item's replay.sh) -----------------------------------------------------

def replay_case(doc, env, versions=None, rows=None):
    """CASE DOC once more on ENV: {"result": pass|fail|error, "sigs", "tail"}."""
    lines = []
    try:
        case = {k: v for k, v in doc.items() if k not in ("tools_versions", "sig", "expect")}
        versions = versions or versions_of(env)
        rows = rows if rows is not None else B.load_accept()
        try:
            obs, found = run_case(case, env, versions, rows, lines.append)
        finally:
            env.reset()
        from_sig = []
        try:
            try:
                from . import sig as SIG
            except ImportError:
                SIG = None
            if SIG:
                from_sig = sorted({SIG.raw_sig(r) for r in found})
        except Exception:                          # noqa: BLE001 - a fork item has no og2lib
            pass
        for r in found:
            lines.append(f"{r['fields']['outcome']}: {r['summary']}")
        return {"result": "fail" if found else "pass", "sigs": from_sig, "findings": found,
                "tail": "\n".join(lines[-40:])}
    except SetupFailed as x:
        return {"result": "error", "sigs": [], "findings": [], "tail": f"setup failed: {x}"}
    except P.Harness as x:
        return {"result": "error", "sigs": [], "findings": [], "tail": "\n".join(lines[-20:] + [f"HARNESS: {x}"])}


def replay_rows(job, keep, env, docs, versions, rows, log):
    """Committed S4b cases (og2 replay's host half) in this job: a KEEP/replay.jsonl row a SIG."""
    out = []
    for doc in docs[:REPLAY_ROWS_MAX]:
        r = replay_case(doc, env, versions, rows)
        res = "fail" if doc.get("sig") in r["sigs"] else r["result"] if r["result"] == "error" else "pass"
        out.append({"sig": doc.get("sig"), "kind": "bb-fault", "name": doc.get("target"), "result": res,
                    "tail": r["tail"][-2000:]})
        log(f"replay {doc.get('sig')}: {res}")
    if out:
        with open(os.path.join(keep, "replay.jsonl"), "a", encoding="utf-8") as f:
            f.write("".join(json.dumps(x, sort_keys=True) + "\n" for x in out))
    return out


# --- og2's hooks: regress, replay, work (rm.py, regress.py) --------------------------------------------

def kind_of(rec):
    """"host" or "guest" for an S4b fork SIG, else None."""
    ts = [str(t or "") for t in rec.get("targets") or ()] + [str(rec.get("target") or "")]
    if rec.get("kind") != "fault" or not rec.get("fork"):
        return None
    if any(t in TARGETS for t in ts):
        return "host"
    if any(t in GUEST_TARGETS for t in ts):
        return "guest"
    return None


def cases_dir(tree):
    return os.path.join(tree, "testvm", "og2", "cases")


def regress_one(sig, rec, tree, root=None):
    """og2 regress for an S4b fork SIG: its case committed as testvm/og2/cases/SIG.case in TREE,
    expecting the failure (og2 replay reruns it; the fork item carries it).  None: not one."""
    k = kind_of(rec)
    if not k:
        return None
    from . import Og2Error, read_json, write_json
    from .regress import input_of
    inp = input_of(sig, root)
    doc = read_json(inp) if inp else None
    if not isinstance(doc, dict) or not doc.get("s4b"):
        raise Og2Error(f"{sig}: no S4b case in findings/{sig}/input")
    dest = os.path.join(cases_dir(tree), f"{sig}.case")
    write_json(dest, dict(doc, sig=sig, expect="fail"))
    return {"sig": sig, "crate": None, "target": doc.get("target"), "arm": None,
            "fixture": os.path.relpath(dest, tree), "input": inp, "test": None, "tree": tree, "checked": False,
            "case": f"s4b-{k}", "note": "a fork finding: its case goes with the fork item (og2 fork-item), never "
                                        "to a fixer"}


def committed_cases(tree, kind):
    """[case docs] of the S4b SIGs committed in TREE's testvm/og2/cases of KIND (host or guest)."""
    d = cases_dir(tree)
    out = []
    for f in sorted(os.listdir(d)) if os.path.isdir(d) else ():
        if f.endswith(".case"):
            try:
                with open(os.path.join(d, f), encoding="utf-8") as fh:
                    doc = json.load(fh)
            except (OSError, ValueError):
                continue
            if isinstance(doc, dict) and doc.get("s4b") and doc.get("sig") and \
                    (doc.get("target") in TARGETS) == (kind == "host"):
                out.append(doc)
    return out


def replay_one(rec, tree, runner=None, root=None, env=None):
    """{result, ...} of an S4b fork SIG in og2 replay (rm.replay), or None (not one).  A host case runs
    where the tools are (OG2_TOOLS) and `sudo -n` works; a guest case only in a bb.* fault-guest job:
    "skip" here."""
    k = kind_of(rec)
    if not k:
        return None
    p = os.path.join(cases_dir(tree), f"{rec['sig']}.case")
    if not os.path.isfile(p):
        from .regress import input_of
        p = input_of(rec["sig"], root)
    if not (p and os.path.isfile(p)):
        return {"result": "error", "why": f"no case for {rec['sig']} (og2 regress writes testvm/og2/cases/SIG.case)"}
    with open(p, encoding="utf-8") as f:
        doc = json.load(f)
    if k == "guest":
        return {"result": "skip", "why": "a fault-guest [bb] case: replayed in a bb.* fault-guest job"}
    tools = json.loads(os.environ.get("OG2_TOOLS") or "{}")
    if env is None and not (tools.get("restic") and tools.get("rustic")):
        return {"result": "skip", "why": "an S4b host case needs restic-bko and rustic-bko by absolute path "
                                         "(OG2_TOOLS) and sudo -n: a grind host's replay"}
    import tempfile
    work = tempfile.mkdtemp(prefix="og2-bb-replay-")
    try:
        e = env or HostEnv(work, work, tools)
        r = replay_case(doc, e)
        if env is None:
            e.cleanup()
    finally:
        shutil.rmtree(work, ignore_errors=True)
    res = "fail" if rec["sig"] in r["sigs"] else ("error" if r["result"] == "error" else "pass")
    return {"result": res, "tail": r["tail"]}


def work_params(u, wt):
    """rm.WorkHook's S4b part: a bb.* unit's params ({} as the catalog has it); the window's first
    unit of each kind also replays the committed cases of its kind (REPLAY_ROWS_MAX of them)."""
    t = str(u.get("target") or "")
    kind = "host" if t in TARGETS else "guest" if t in GUEST_TARGETS else None
    if not kind:
        return {}
    docs = [d for d in committed_cases(wt, kind) if kind == "host" or d.get("target") == t]
    return {"replay_cases": docs[:REPLAY_ROWS_MAX]} if docs else {}


class WorkHook:
    """dispatch's `work` for S4b units: the replays go to the first unit of each target a window."""

    def __init__(self, wt):
        self.wt = wt
        self.given = set()

    def __call__(self, item, u, wall_s):
        t = str(u.get("target") or "")
        if t not in TARGETS + GUEST_TARGETS:
            return {}
        key = "host" if t in TARGETS else t
        if key in self.given:
            return {}
        self.given.add(key)
        return work_params(u, self.wt)


# --- the farm proofs (exit codes, soak) ----------------------------------------------------------------

def exit_probe(tools, work, env=None):
    """The tools' exits in known failures, against bbtool.EXIT: [{tool, situation, rc, class, cause,
    expect, ok}].  Situations: a missing repo, a wrong password, a locked repo (restic), an unreadable
    source file (root reads anything: a FIFO-free stand-in is a file removed mid-run, so only where
    the tool reports it), a missing snapshot."""
    os.makedirs(work, exist_ok=True)
    e = env or HostEnv(work, work, tools)
    out = []
    try:
        e.check()
        src = e.mkfs("src", "ext4", 320 << 20)
        e.plant_entries(src, {"entries": [{"i": 0, "kind": "file", "path": b"f".hex(), "size": 10, "fill": 1}]}, "entries")
        rmp = e.mkfs("repo", "ext4", 320 << 20)
        bad = e.join(work, "wrong-key")
        with open(bad, "w") as f:
            f.write("not-the-key\n")
        for t in B.TOOLS:
            repo = e.join(rmp, f"repo-{t}")
            situations = [
                ("missing-repo", B.args_of(t, "snapshots" if t == "restic" else "check", e.join(rmp, "nope"), e.key),
                 {"restic": 10, "rustic": 1}),
                ("init", B.args_of(t, "init", repo, e.key), {"restic": 0, "rustic": 0}),
                ("wrong-password", B.args_of(t, "check", repo, bad), {"restic": 12, "rustic": 1}),
                ("missing-snapshot", B.args_of(t, "restore", repo, e.key, src=src, dst=e.join(work, "nowhere"),
                                               snap="deadbeef"), {"restic": 1, "rustic": 1}),
            ]
            for name, args, want in situations:
                r = e.run(t, args, timeout=300)
                out.append({"tool": t, "situation": name, "rc": r["rc"], "class": B.code_class(t, r["rc"]),
                            "cause": B.cause_of(r["rc"], r["out"]), "expect": want[t], "ok": r["rc"] == want[t],
                            "tail": B.tail(r["out"], 3)})
    finally:
        e.cleanup()
    return out


def soak(n, tools, work, env=None, log=print):
    """N small host jobs (one case each, the targets in turn) in WORK, then what is left: {jobs, left,
    loops, mounts}.  Nothing of WORK's may be left (the OG2-8 proof)."""
    res = []
    for k in range(n):
        keep = os.path.join(work, f"keep{k}")
        ram = os.path.join(work, f"ram{k}")
        os.makedirs(keep, exist_ok=True)
        job = {"run": "og2-soak", "job": f"soak-{k:03d}", "target": TARGETS[k % len(TARGETS)], "tools": tools,
               "params": {"cases_n": 1, "seed": k, "bulk_mib": 8}, "wall_s": 3600}
        rc = host_job(job, keep, ram, env=env, log=lambda m: None)
        res.append(rc)
        log(f"soak {k + 1}/{n}: {job['target']} exit {rc}")
    loops = []
    try:
        r = subprocess.run(["sudo", "-n", "losetup", "-a"], capture_output=True, text=True)
        loops = [ln for ln in r.stdout.splitlines() if os.path.abspath(work) + os.sep in ln]
    except OSError:
        pass
    mounts = mounts_under(os.path.abspath(work))
    return {"jobs": len(res), "exits": res, "loops": loops, "mounts": mounts, "left": bool(loops or mounts)}


# --- the --dm-loop replay env (a fork item's guest case, in a throwaway VM as root) --------------------

def dm_loop_env(case, tools, work):
    if not (hasattr(os, "geteuid") and os.geteuid() == 0):
        raise Harness("--dm-loop: run as root, in a throwaway Linux VM (dm maps and loop devices)")
    devs, files = {}, []
    for role in ROLES:
        f = os.path.join(work, f"{role}.raw")
        with open(f, "wb") as fh:
            fh.truncate(F.SCRATCH_BYTES)
        files.append(f)
        devs[role] = subprocess.run(["losetup", "-f", "--show", f], capture_output=True, text=True,
                                    check=True).stdout.strip()

    def sh(cmd, stdin=None, timeout=600):
        r = subprocess.run(["sh", "-c", cmd], input=stdin, capture_output=True, text=True, timeout=timeout)
        return r.returncode, r.stdout, r.stderr
    base = os.path.join(work, "og2")
    os.makedirs(os.path.join(base, "mnt"), exist_ok=True)
    for p in (os.path.join(HERE, "bbtool.py"), os.path.join(HERE, "trees.py"), P.fsmeta_path()):
        shutil.copy2(p, base)
    env = DmEnv(sh, devs, "og2-replay", "case", tools, base=base)
    P.write_key(env.key)

    def detach():
        env.reset()
        for d in devs.values():
            subprocess.run(["losetup", "-d", d], capture_output=True)
        for f in files:
            os.unlink(f)
    env.cleanup = detach
    return env


def main(argv):
    import argparse
    ap = argparse.ArgumentParser(prog="bbfault.py", description="OtterGrind2 S4b [bb]: the tools under faults")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("replay", help="run one case file again")
    r.add_argument("case")
    r.add_argument("--dm-loop", action="store_true", help="a fault-guest case on this kernel (a throwaway VM, root)")
    x = sub.add_parser("exit-probe", help="the tools' exit codes vs bbtool.EXIT")
    s_ = sub.add_parser("soak", help="N small host jobs, then nothing of WORK's left")
    s_.add_argument("n", type=int)
    for y in (r, x, s_):
        y.add_argument("--restic", required=True)
        y.add_argument("--rustic", required=True)
        y.add_argument("--work")
    c = sub.add_parser("cleanup", help="unmount and detach what KEEP/loops names")
    c.add_argument("keep")
    c.add_argument("work")
    a = ap.parse_args(argv)
    if a.cmd == "cleanup":
        P.cleanup(a.keep, os.path.abspath(a.work))
        return 0
    tools = {"restic": os.path.abspath(a.restic), "rustic": os.path.abspath(a.rustic)}
    work = os.path.abspath(a.work or f"bbfault-{a.cmd}")
    os.makedirs(work, exist_ok=True)
    if a.cmd == "exit-probe":
        rows = exit_probe(tools, work)
        for x in rows:
            print(json.dumps(x, sort_keys=True))
        return 0 if all(x["ok"] for x in rows) else 1
    if a.cmd == "soak":
        res = soak(a.n, tools, work)
        print(json.dumps(res, sort_keys=True))
        return 1 if res["left"] else 0
    with open(a.case, encoding="utf-8") as f:
        doc = json.load(f)
    if doc.get("target") in GUEST_TARGETS and not a.dm_loop:
        print(f"{doc.get('target')} is a fault-guest case: --dm-loop, as root in a throwaway Linux VM", file=sys.stderr)
        return 2
    env = dm_loop_env(doc, tools, work) if a.dm_loop else HostEnv(work, work, tools)
    try:
        res = replay_case(doc, env)
    finally:
        env.cleanup()
    print(res["tail"])
    print(json.dumps({"result": res["result"], "findings": [x["fields"] for x in res["findings"]]}, indent=1))
    return {"pass": 0, "fail": 1}.get(res["result"], 2)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
