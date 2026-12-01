"""Unit tests for how bs2 and bs2all reach a farm host by ssh through a LAN blip
(bs2all-20261128-101037 O3-ssh): every harness ssh carries keepalives, and a host whose
name doesn't resolve (chopin.local in an avahi name conflict) is reached by the host
table's ip, the name kept as the HostKeyAlias.  Nothing here reaches a host:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
BS2_DIR = os.path.dirname(HERE)
FARM_HOSTS = os.path.normpath(os.path.join(HERE, "..", "..", "test2", "tests", "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)
sys.path.insert(0, BS2_DIR)

from bs2lib import reach as R  # noqa: E402
from test_bs2_hosts import B  # noqa: E402

KEEP = ["-o", "ServerAliveInterval=30", "-o", "ServerAliveCountMax=6"]


def has(argv, opts):
    """OPTS appear in ARGV in order, side by side."""
    return any(argv[i:i + len(opts)] == opts for i in range(len(argv)))


class Done:
    returncode, stdout, stderr = 0, "", ""


class Resolves(unittest.TestCase):
    def test_a_name_that_resolves(self):
        self.assertTrue(R.resolves("chopin.local", lookup=lambda *a, **k: [("x",)]))

    def test_a_name_that_doesnt(self):
        def nx(*a, **k):
            raise OSError(8, "nodename nor servname provided, or not known")
        self.assertFalse(R.resolves("chopin.local", lookup=nx))

    def test_a_lookup_that_hangs_is_bounded(self):
        t0 = time.monotonic()
        self.assertFalse(R.resolves("chopin.local", timeout=0.2, lookup=lambda *a, **k: time.sleep(5)))
        self.assertLess(time.monotonic() - t0, 2)

    def test_dest(self):
        fb = ["-o", "HostKeyAlias=chopin.local", "m@192.168.68.184"]
        with mock.patch.object(R, "resolves", return_value=True):
            self.assertEqual(R.dest("m@chopin.local", fb), ["m@chopin.local"])
        with mock.patch.object(R, "resolves", return_value=False):
            self.assertEqual(R.dest("m@chopin.local", fb), fb)
            # (no ip in the row: the name, ssh says why it can't reach it)
            self.assertEqual(R.dest("m@cinqcent.local", None), ["m@cinqcent.local"])


class Bs2Ssh(unittest.TestCase):
    """bs2's ssh(), par() and the copies between hosts: keepalives, and the ip fallback."""

    def run_ssh(self, resolves, fn):
        calls = []

        def run(argv, *a, **k):
            calls.append(list(argv))
            return Done()
        with mock.patch.object(B.subprocess, "run", side_effect=run), \
                mock.patch.object(R, "resolves", return_value=resolves):
            fn()
        return calls

    def test_ssh_and_par_keepalive(self):
        for fn in (lambda: B.ssh("chopin", "true"), lambda: B.par({"chopin": "true", "cinqcent": "true"})):
            for argv in self.run_ssh(True, fn):
                self.assertEqual(argv[0], "ssh")
                self.assertTrue(has(argv, KEEP), argv)
                self.assertTrue(has(argv, ["-o", "ConnectTimeout=10"]), argv)

    def test_ssh_by_ip_when_the_name_doesnt_resolve(self):
        argv, = self.run_ssh(False, lambda: B.ssh("chopin", "true"))
        self.assertEqual(argv[-4:], ["-o", "HostKeyAlias=chopin.local", "m@192.168.68.184", "true"])
        self.assertNotIn("m@chopin.local", argv)
        calls = self.run_ssh(False, lambda: B.par({"chopin": "true", "cinqcent": "true"}))
        by = {a[-2]: a for a in calls}
        self.assertIn("m@192.168.68.184", by)
        self.assertIn("m@cinqcent.local", by)   # (no ip in its row: by name)

    def test_ssh_by_name_when_it_resolves(self):
        argv, = self.run_ssh(True, lambda: B.ssh("chopin", "true"))
        self.assertEqual(argv[-2:], ["m@chopin.local", "true"])
        self.assertFalse(any(a.startswith("HostKeyAlias") for a in argv))

    def test_sync_rsync_by_ip(self):
        argv, = self.run_ssh(False, lambda: B.sync(["chopin"]))
        self.assertEqual(argv[0], "rsync")
        e = argv[argv.index("-e") + 1]
        self.assertIn("ServerAliveInterval=30", e)
        self.assertIn("HostKeyAlias=chopin.local", e)
        self.assertTrue(argv[-1].startswith("m@192.168.68.184:backotter-work/"), argv[-1])


class Bs2allSsh(unittest.TestCase):
    """bs2all's own ssh (the run's name from chopin, started()): keepalives and the ip
    fallback, by a stand-in ssh on PATH that records its arguments."""

    def test_bs2all_name_and_started(self):
        with tempfile.TemporaryDirectory() as d:
            t = json.load(open(FARM_HOSTS))
            for h in t["hosts"]:
                if h["name"] == "chopin":
                    # (a name that never resolves: chopin.local in its avahi conflict)
                    # (its host_key_alias, chopin.local, the name known_hosts pins the ip under)
                    h["ssh"], h["ip"] = "m@chopin.bko-reach-test.invalid", "192.0.2.7"
            table = os.path.join(d, "hosts.json")
            json.dump(t, open(table, "w"))
            os.makedirs(os.path.join(d, "bin"))
            log = os.path.join(d, "ssh.log")
            fake = os.path.join(d, "bin", "ssh")
            with open(fake, "w") as f:
                f.write(f'#!/bin/sh\nprintf "%s\\n" "$*" >> {log}\nexit 1\n')
            os.chmod(fake, 0o755)
            env = dict(os.environ, BKO_HOSTS_JSON=table, HOME=d, PATH=os.path.join(d, "bin") + ":" + os.environ["PATH"])
            subprocess.run([os.path.join(BS2_DIR, "bs2all"), "name"], env=env, capture_output=True, text=True, timeout=60)
            subprocess.run([os.path.join(BS2_DIR, "bs2all"), "finish", "bs2all-20261128-101037"], env=env,
                           capture_output=True, text=True, timeout=60)
            lines = open(log).read().splitlines() if os.path.exists(log) else []
            self.assertTrue(lines, "bs2all ran no ssh")
            for ln in lines:
                self.assertIn("-o ServerAliveInterval=30 -o ServerAliveCountMax=6", ln)
            by_ip = [ln for ln in lines if "-o HostKeyAlias=chopin.local m@192.0.2.7 " in ln]
            self.assertTrue(by_ip, lines)
            self.assertFalse([ln for ln in lines if "bko-reach-test.invalid " in ln and "m@192.0.2.7" not in ln], lines)
            self.assertTrue([ln for ln in lines if "m@cinqcent.local " in ln], lines)   # (started(): every host)


if __name__ == "__main__":
    unittest.main()
