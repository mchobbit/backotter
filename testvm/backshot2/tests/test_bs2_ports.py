"""Unit tests for BackShot2's port claims (bs2lib/ports.py, bs2-host's port_claim()):
runs at once on one host never take the same guest SSH port; --port is a wish, taken when
free; a claim dies with its process; only --force-port takes a busy port.  Linux (flock,
/proc); each test has its own lock directory and a port range of its own, far from the
farm's (BS2_PORTS), so nothing here touches a real run's ports:

    python3 -m unittest discover -s testvm/backshot2/tests -p 'test_bs2_ports.py'
"""

import os
import socket
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from unittest import mock

BS2_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, BS2_DIR)
from bs2lib import ports as P  # noqa: E402


def free_range(n=3):
    """N consecutive ports nothing listens on now (the claims' bind test would see one)."""
    for lo in range(47100, 48000, 10):
        if not any(P.listening(p) or P.qemu_on(p) for p in range(lo, lo + n)):
            return lo, lo + n - 1
    raise unittest.SkipTest("no free port range")


class Claims(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.lo, self.hi = free_range()
        self.env = mock.patch.dict(os.environ, {"BS2_PORT_DIR": os.path.join(self.tmp.name, "ports"),
                                                "BS2_PORTS": f"{self.lo}-{self.hi}", "BS2_PORT_WAIT_S": "0"})
        self.env.start()
        self.said = []

    def tearDown(self):
        self.env.stop()
        self.tmp.cleanup()

    def claim(self, *a, **kw):
        return P.claim(*a, say=self.said.append, **kw)

    def test_runs_at_once_get_distinct_ports(self):
        a, b, c = self.claim(), self.claim(), self.claim()
        self.assertEqual(sorted([a.port, b.port, c.port]), list(range(self.lo, self.hi + 1)))
        with self.assertRaises(RuntimeError):   # (all three held: none left, and no wait here)
            self.claim()
        b.close()
        self.assertEqual(self.claim().port, b.port, "a port given back is free again")

    def test_lock_dir_made_for_everyone(self):
        self.claim()
        self.assertEqual(os.stat(os.environ["BS2_PORT_DIR"]).st_mode & 0o7777, 0o1777)

    def test_a_wanted_port_is_taken_when_free(self):
        self.assertEqual(self.claim(self.hi).port, self.hi)
        self.assertEqual(self.said, [])

    def test_a_wanted_port_claimed_by_another_run_gives_a_free_one(self):
        held = self.claim(self.lo)
        got = self.claim(self.lo)
        self.assertNotEqual(got.port, self.lo)
        self.assertTrue(self.lo <= got.port <= self.hi)
        self.assertIn(f"port {self.lo} is busy (claimed by another BackShot2 run): took {got.port}", self.said)
        held.close()

    def test_a_wanted_port_outside_the_range_falls_back_into_it(self):
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("127.0.0.1", 0))
        s.listen()
        want = s.getsockname()[1]
        try:
            got = self.claim(want)
        finally:
            s.close()
        self.assertEqual(got.port, self.lo)
        self.assertIn(f"port {want} is busy (a listener on it): took {self.lo}", self.said)

    def test_a_listener_in_the_range_is_passed_by(self):
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("0.0.0.0", self.lo))
        s.listen()
        try:
            self.assertEqual(self.claim().port, self.lo + 1)
        finally:
            s.close()

    def test_a_qemu_on_the_port_is_passed_by(self):
        with mock.patch.object(P, "qemu_on", lambda p, proc="/proc": [4242] if p == self.lo else []):
            self.assertEqual(P.busy(self.lo), "QEMU pid 4242 on it")
            self.assertEqual(self.claim().port, self.lo + 1)

    def test_qemu_on_reads_the_command_lines(self):
        with tempfile.TemporaryDirectory() as proc:
            for pid, cmd in ((11, ["qemu-system-x86_64", "-netdev", f"user,id=n,hostfwd=tcp::{self.lo}-:22"]),
                             (12, ["bash", "-c", f"echo :{self.lo}-:22"]),   # (not a QEMU)
                             (13, ["qemu-system-x86_64", "-netdev", f"user,hostfwd=tcp::{self.lo}0-:22"])):
                os.makedirs(f"{proc}/{pid}")
                with open(f"{proc}/{pid}/cmdline", "wb") as f:
                    f.write(b"\0".join(c.encode() for c in cmd) + b"\0")
            os.makedirs(f"{proc}/self")
            self.assertEqual(P.qemu_on(self.lo, proc), [11])

    def test_forced_takes_the_port_busy_or_not(self):
        held = self.claim(self.lo)
        got = self.claim(self.lo, forced=True)
        self.assertEqual(got.port, self.lo)
        self.assertIn(f"port {self.lo} forced, though another BackShot2 run holds it", self.said)
        held.close()
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("0.0.0.0", self.hi))
        s.listen()
        try:
            self.assertEqual(self.claim(self.hi, forced=True).port, self.hi)
        finally:
            s.close()

    def test_a_claim_dies_with_its_process(self):
        code = textwrap.dedent(f"""
            import sys, time
            sys.path.insert(0, {BS2_DIR!r})
            from bs2lib import ports as P
            c = P.claim({self.lo})
            print(c.port, flush=True)
            time.sleep(600)
        """)
        p = subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(p.stdout.readline().strip(), str(self.lo))
            self.assertNotEqual(self.claim(self.lo).port, self.lo, "held by the other process")
            p.kill()
            p.wait()
            self.assertEqual(self.claim(self.lo).port, self.lo, "free once it died (SIGKILL: no clean-up ran)")
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()

    def test_a_full_range_waits_for_a_port(self):
        held = [self.claim() for _ in range(3)]
        P_POLL = P.POLL_S
        try:
            P.POLL_S = 0.05
            t = time.monotonic()
            import threading
            threading.Timer(0.3, held[1].close).start()
            got = self.claim(wait_s=10)
            self.assertEqual(got.port, held[1].port)
            self.assertLess(time.monotonic() - t, 5)
            self.assertTrue(any("waiting for one" in m for m in self.said), self.said)
        finally:
            P.POLL_S = P_POLL


class Host(unittest.TestCase):
    """bs2-host's side: --force-port needs --port; tier1 and source take no fixed port."""

    def run_host(self, *a):
        return subprocess.run([sys.executable, os.path.join(BS2_DIR, "bs2-host"), *a],
                              env=dict(os.environ, BS2_ROOT=tempfile.gettempdir()), capture_output=True, text=True)

    def test_defaults_are_no_port(self):
        sys.path.insert(0, BS2_DIR)
        import importlib.machinery
        import importlib.util
        ld = importlib.machinery.SourceFileLoader("bs2_host_ports", os.path.join(BS2_DIR, "bs2-host"))
        H = importlib.util.module_from_spec(importlib.util.spec_from_loader(ld.name, ld))
        ld.exec_module(H)
        a = type("A", (), {"port": None, "force_port": False})()
        self.assertEqual(H.port_words(a), [])
        a.port, a.force_port = 2949, True
        self.assertEqual(H.port_words(a), ["--port", "2949", "--force-port"])
        a.port = None
        with self.assertRaises(SystemExit):
            H.port_claim(a)
        for cmd in ("tier1", "source", "leftovers", "shrink"):
            out = self.run_host(cmd, "--help").stdout
            self.assertIn("--force-port", out, cmd)
            self.assertIn("default: a free one", " ".join(out.split()), cmd)


if __name__ == "__main__":
    unittest.main()
