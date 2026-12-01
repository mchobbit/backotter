"""bs2-host's RAM-disk directory (/mnt/bko-ram/backshot2) stays m's.

bs2all-20261128-101037-lo died on its first step: cinqcent's reboot emptied its RAM
disk, a corpus case's tier 1 (sudo bs2-host tier1: ht1.sh's mkdir -p of HT_WORK)
made the directory again as root:root 755, and the leftovers set, run as m, then
failed in tier0_cases' makedirs (PermissionError).  bs2's host preparation made it as
m (c0a7fd6), but nothing after a reboot did.  Now every user of it goes through
ram_dir(): as root (under sudo) it makes it SUDO_UID's, and as m it repairs a
root-owned one (sudo -n chown).  No host is reached:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
BS2_DIR = os.path.dirname(HERE)
sys.path.insert(0, BS2_DIR)


def load(name, file):
    loader = importlib.machinery.SourceFileLoader(name, os.path.join(BS2_DIR, file))
    spec = importlib.util.spec_from_loader(name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


H = load("bs2_ram_host", "bs2-host")


class Stop(Exception):
    pass


class RamDir(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.ram = os.path.join(self.d, "bko-ram", "backshot2")
        self.addCleanup(lambda: (os.path.isdir(self.ram) and os.chmod(self.ram, 0o755), shutil.rmtree(self.d)))
        self.sudo = []

    def fake_run(self, cmd, **kw):
        """sudo -n chown UID:GID DIR, as root would do it (here: the mode back to m's)."""
        self.sudo.append(cmd)
        if cmd[:3] == ["sudo", "-n", "chown"]:
            os.chmod(cmd[4], 0o755)
            return subprocess.CompletedProcess(cmd, 0, "", "")
        return subprocess.CompletedProcess(cmd, 1, "", "no")

    def rootish(self):
        """RAM as root left it for m: there, not writable by m (here: its mode)."""
        os.makedirs(self.ram)
        os.chmod(self.ram, 0o555)

    @unittest.skipIf(os.geteuid() == 0, "as root, a 555 directory is writable anyway")
    def test_replay_leftovers_tier0_root_owned_ram(self):
        # The set's tier 0 as m in a root-owned RAM: it repairs it and goes on (Stop: past the makedirs).
        self.rootish()
        with mock.patch.object(H, "RAM", self.ram), mock.patch.object(H, "ROOT", self.d), \
                mock.patch.object(H.subprocess, "run", side_effect=self.fake_run), \
                mock.patch.object(H, "tools_wanted", side_effect=Stop):
            with self.assertRaises(Stop):
                H.tier0_cases("alpine324-uefi", 1, "/nonexistent", [], "bs2all-20261128-101037-lo-t0")
        self.assertEqual(self.sudo, [["sudo", "-n", "chown", f"{os.geteuid()}:{os.getegid()}", self.ram]])
        self.assertTrue(any(n.startswith("t0-bs2all-20261128-101037-lo-t0-alpine324-uefi-") for n in os.listdir(self.ram)))

    @unittest.skipIf(os.geteuid() == 0, "as root, a 555 directory is writable anyway")
    def test_unrepaired_dies_saying_why(self):
        self.rootish()
        with mock.patch.object(H, "RAM", self.ram), \
                mock.patch.object(H.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, "", "a password is required")):
            with self.assertRaises(SystemExit) as e, mock.patch("sys.stderr"):
                H.ram_dir()
        self.assertEqual(e.exception.code, 2)

    def test_m_makes_it_when_missing(self):
        with mock.patch.object(H, "RAM", self.ram), mock.patch.object(H.subprocess, "run", side_effect=self.fake_run):
            self.assertEqual(H.ram_dir(), self.ram)
        self.assertTrue(os.path.isdir(self.ram))
        self.assertEqual(self.sudo, [])   # (m's own: no sudo)

    def test_root_makes_it_sudo_users(self):
        # Under sudo (tier 1, the preparation), a RAM it makes, or finds root's, is SUDO_UID's.
        chowned = []
        st = os.stat(self.d)
        real = os.stat

        def owner(uid):   # (RAM's owner UID; every other path, and makedirs' own stats, as they are)
            def stat(p, *a, **k):
                r = real(p, *a, **k)
                return mock.Mock(st_uid=uid, st_mode=r.st_mode) if p == self.ram else r
            return stat
        with mock.patch.object(H, "RAM", self.ram), mock.patch.object(H.os, "geteuid", return_value=0), \
                mock.patch.object(H.os, "chown", side_effect=lambda p, u, g: chowned.append((p, u, g))), \
                mock.patch.object(H.os, "stat", side_effect=owner(0)), \
                mock.patch.dict(os.environ, {"SUDO_UID": "1000", "SUDO_GID": "1000"}):
            H.ram_dir()
        self.assertTrue(os.path.isdir(self.ram))
        self.assertEqual(chowned, [(self.ram, 1000, 1000)])
        # Already someone's (not root's), or root with no SUDO_UID: left as it is.
        chowned.clear()
        with mock.patch.object(H, "RAM", self.ram), mock.patch.object(H.os, "geteuid", return_value=0), \
                mock.patch.object(H.os, "chown", side_effect=lambda p, u, g: chowned.append((p, u, g))), \
                mock.patch.object(H.os, "stat", side_effect=owner(st.st_uid or 1000)), \
                mock.patch.dict(os.environ, {"SUDO_UID": "1000", "SUDO_GID": "1000"}):
            H.ram_dir()
        with mock.patch.object(H, "RAM", self.ram), mock.patch.object(H.os, "geteuid", return_value=0), \
                mock.patch.object(H.os, "chown", side_effect=lambda p, u, g: chowned.append((p, u, g))), \
                mock.patch.object(H.os, "stat", side_effect=owner(0)), \
                mock.patch.dict(os.environ, {"SUDO_UID": ""}):
            H.ram_dir()
        self.assertEqual(chowned, [])

    def test_tier1_makes_it_before_ht1(self):
        # cmd_tier1 (as root, a RAM case): RAM is made SUDO_UID's before ht1.sh's mkdir -p would make it root's.
        seen = []
        a = mock.Mock(case="/x.case", scratch="ram", tier=1, run="r")
        with mock.patch.object(H, "ram_dir", side_effect=lambda: seen.append("ram") or self.ram), \
                mock.patch.object(H.C, "read", return_value={"name": "c"}), \
                mock.patch.object(H.C, "source_name", return_value="s"), \
                mock.patch.object(H, "load_source", return_value=(1, "/d")), \
                mock.patch.object(H, "slim_own_boot", side_effect=Stop):
            with self.assertRaises(Stop):
                H.cmd_tier1(a)
        self.assertEqual(seen, ["ram"])


if __name__ == "__main__":
    unittest.main()
