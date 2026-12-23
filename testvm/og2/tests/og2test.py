"""Shared bits of og2's unit tests: the import path, roots in a temp dir (never the defaults), a
fake Remote (no host is ever asked), the CLI loaded as a module.

    python3 -m unittest discover -s testvm/og2/tests      (or: testvm/og2/og2 self-test)
"""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
OG2_DIR = os.path.dirname(HERE)
TESTVM = os.path.dirname(OG2_DIR)
REPO = os.path.dirname(TESTVM)
FARM_HOSTS = os.path.join(TESTVM, "test2", "tests", "farm", "hosts.json")
GOLDEN = os.path.join(HERE, "golden")
if OG2_DIR not in sys.path:
    sys.path.insert(0, OG2_DIR)
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)


SETSID = """#!{py}
# The tests' stand-in for util-linux setsid(1), which a Mac lacks: PROG exec'd in a session of its
# own (a group leader first forks, as setsid does).  Only for a host's line run here.
import os, sys
if os.getpgrp() == os.getpid() and os.fork():
    os._exit(0)
os.setsid()
os.execvp(sys.argv[1], sys.argv[1:])
"""


def setsid_on_path(case):
    """A host's shell line run on this machine (a LocalRemote) calls setsid: where there is none on PATH
    (macOS), a stand-in first on PATH for CASE's run; the real one where it is there (Linux)."""
    if shutil.which("setsid"):
        return
    b = os.path.join(case.tmp, "setsid-bin")
    os.makedirs(b, exist_ok=True)
    p = os.path.join(b, "setsid")
    with open(p, "w") as f:
        f.write(SETSID.format(py=sys.executable))
    os.chmod(p, 0o755)
    m = mock.patch.dict(os.environ, {"PATH": b + os.pathsep + os.environ.get("PATH", "")})
    m.start()
    case.addCleanup(m.stop)


def load_cli():
    loader = importlib.machinery.SourceFileLoader("og2_cli", os.path.join(OG2_DIR, "og2"))
    spec = importlib.util.spec_from_loader("og2_cli", loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


def run_cli(argv):
    """(exit, stdout, stderr) of og2 ARGV in-process."""
    cli = load_cli()
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            rc = cli.main(argv)
        except SystemExit as e:
            rc = e.code
    return rc, out.getvalue(), err.getvalue()


class Og2Case(unittest.TestCase):
    """Each test gets its own OG2_ROOT, OG2_HOST_ROOT, OG2_RAM, OG2_WT, T2_MAC_ROOT and T2_HOST_ROOT."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="og2-test-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.root = os.path.join(self.tmp, "og2")
        self.host_root = os.path.join(self.tmp, "host-og2")
        self.ram = os.path.join(self.tmp, "ram")
        self.mac = os.path.join(self.tmp, "t2mac")
        for d in (self.root, self.host_root, self.ram, self.mac):
            os.makedirs(d)
        env = {"OG2_ROOT": self.root, "OG2_HOST_ROOT": self.host_root, "OG2_RAM": self.ram,
               "OG2_WT": os.path.join(self.tmp, "og2-wt"), "T2_MAC_ROOT": self.mac,
               "T2_HOST_ROOT": os.path.join(self.tmp, "t2host"), "BKO_HOSTS_JSON": FARM_HOSTS}
        p = mock.patch.dict(os.environ, env)
        p.start()
        self.addCleanup(p.stop)
        # no unit test ever asks a host: a word that reaches for one without a FakeRemote fails
        r = mock.patch("og2lib.remote.Remote", NoRemote)
        r.start()
        self.addCleanup(r.stop)
        for k in ("OG2_WORD",):
            os.environ.pop(k, None)

    def write(self, rel, text, base=None):
        p = os.path.join(base or self.tmp, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text if isinstance(text, str) else json.dumps(text))
        return p


class NoRemote:
    """og2lib.remote.Remote in every Og2Case: a test that would ssh to a farm host fails instead."""

    def __init__(self, *a, **k):
        raise AssertionError("a unit test reached for a real host (og2lib.remote.Remote); give it a FakeRemote")


class FakeRemote:
    """Stands in for og2lib.remote.Remote: every call recorded; probes from PROBES, pulls from local
    host dirs (HOST_DIRS[host] holds that host's /bkoscratch/og2/runs)."""

    def __init__(self, probes=None, host_dirs=None, start_rc=0, rank=None):
        self.calls = []
        self.probes = probes if probes is not None else {}
        self.host_dirs = host_dirs or {}
        self.start_rc = start_rc
        self.rank = rank

    def run(self, host, cmd, input=None):
        self.calls.append(("run", host, cmd))
        return 0, "", ""

    def start(self, host, cmd, log):
        self.calls.append(("start", host, cmd, log))
        return self.start_rc, "started", "" if not self.start_rc else "refused"

    def push(self, host, src, dst, excludes=()):
        self.calls.append(("push", host, src, dst))
        return 0, "", ""

    def pull(self, host, src, dst, filters=(), max_size=None):
        self.calls.append(("pull", host, src, dst))
        base = self.host_dirs.get(host)
        run = os.path.basename(src.rstrip("/"))
        s = os.path.join(base, run) if base else None
        if s and os.path.isdir(s):
            shutil.copytree(s, dst, dirs_exist_ok=True)
        return 0, "", ""

    def probe(self, host, run):
        self.calls.append(("probe", host, run))
        p = self.probes.get(host)
        return p(run) if callable(p) else (p or {"host": host, "run": run, "jobs": [], "beacon": False})

    def pick_host(self, hosts, reserve, guest=None, needs=None):
        self.calls.append(("pick", tuple(hosts), tuple(reserve), guest, needs))
        return list(self.rank(hosts) if self.rank else hosts)
