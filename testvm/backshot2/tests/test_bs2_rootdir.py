"""/bkoscratch/backshot2 (ROOT) stays m's.

2026-12-21: clementi had never had ROOT.  bs2 BackShot2All plan's space preflight
(bs2 rooms_of(): sudo -n bs2-host room, as root) made it with os.makedirs, root:root
755, and bs2 bin, as m, then died on clementi: "mkdir: cannot create directory
'/bkoscratch/backshot2/bin': Permission denied".  Now bs2-host root_dir() makes ROOT
SUDO_UID's whenever a command under sudo runs (main()) or room makes it, and bs2's
steps as m (bin, the host preparation, the logs, the manifest) and bs2all build first
repair a root-owned one (sudo -n chown, root_mine()).  No host is reached:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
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


H = load("bs2_rootdir_host", "bs2-host")
B = load("bs2_rootdir_cli", "bs2")


class Stop(Exception):
    pass


class HostRootDir(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.root = os.path.join(self.d, "bkoscratch", "backshot2")
        self.addCleanup(lambda: (os.path.isdir(self.root) and os.chmod(self.root, 0o755), shutil.rmtree(self.d)))
        self.chowned = []

    def as_root(self, owner=0, env=None):
        """geteuid() 0, ROOT's owner OWNER (every other path's stat as it is), chown recorded."""
        real = os.stat

        def fake_stat(p, *a, **k):
            r = real(p, *a, **k)
            return mock.Mock(st_uid=owner, st_mode=r.st_mode) if p == self.root else r
        return [mock.patch.object(H, "ROOT", self.root), mock.patch.object(H.os, "geteuid", return_value=0),
                mock.patch.object(H.os, "chown", side_effect=lambda p, u, g: self.chowned.append((p, u, g))),
                mock.patch.object(H.os, "stat", side_effect=fake_stat),
                mock.patch.dict(os.environ, env if env is not None else {"SUDO_UID": "1000", "SUDO_GID": "1000"})]

    def test_replay_clementi_room_as_root_makes_it_m_s(self):
        # bs2-host room under sudo -n, on a host with no ROOT: ROOT is made, and made SUDO_UID's.
        out = io.StringIO()
        with contextlib.ExitStack() as st:
            for p in self.as_root():
                st.enter_context(p)
            st.enter_context(mock.patch.object(H, "prep_refs", lambda: set()))
            st.enter_context(contextlib.redirect_stdout(out))
            H.cmd_room(mock.Mock(sources=["alpine324"]))
        self.assertTrue(os.path.isdir(self.root))
        self.assertEqual(self.chowned, [(self.root, 1000, 1000)])
        self.assertFalse(json.loads(out.getvalue())["sources"]["alpine324"]["prep_ok"])

    def test_root_leaves_an_owned_one_and_plain_root_alone(self):
        os.makedirs(self.root)
        with contextlib.ExitStack() as st:
            for p in self.as_root(owner=1000):
                st.enter_context(p)
            self.assertEqual(H.root_dir(), self.root)
        with contextlib.ExitStack() as st:
            for p in self.as_root(owner=0, env={"SUDO_UID": ""}):   # (root itself, not under sudo)
                st.enter_context(p)
            H.root_dir()
        self.assertEqual(self.chowned, [])

    def test_main_under_sudo_fixes_it_before_the_command(self):
        # Every command under sudo (source, tier1, room...): ROOT is SUDO_UID's before it runs.
        seen = []
        with contextlib.ExitStack() as st:
            for p in self.as_root():
                st.enter_context(p)
            st.enter_context(mock.patch.object(H, "cmd_gen", side_effect=lambda a: seen.append(
                ("gen", os.path.isdir(self.root), list(self.chowned)))))
            st.enter_context(mock.patch.object(sys, "argv", ["bs2-host", "gen", "alpine324", "1"]))
            H.main()
        self.assertEqual(seen, [("gen", True, [(self.root, 1000, 1000)])])

    def test_main_as_m_makes_nothing(self):
        # As m, main() leaves ROOT to the command (tests and m's own commands don't make it).
        with mock.patch.object(H, "ROOT", self.root), mock.patch.object(H.os, "geteuid", return_value=1000), \
                mock.patch.object(H, "cmd_gen", side_effect=lambda a: None), \
                mock.patch.object(sys, "argv", ["bs2-host", "gen", "alpine324", "1"]):
            H.main()
        self.assertFalse(os.path.exists(self.root))

    @unittest.skipIf(os.geteuid() == 0, "as root, a 555 directory is writable anyway")
    def test_m_repairs_a_root_owned_one(self):
        os.makedirs(self.root)
        os.chmod(self.root, 0o555)
        calls = []

        def run(cmd, **kw):
            calls.append(cmd)
            os.chmod(cmd[4], 0o755)
            return subprocess.CompletedProcess(cmd, 0, "", "")
        with mock.patch.object(H, "ROOT", self.root), mock.patch.object(H.subprocess, "run", side_effect=run):
            self.assertEqual(H.root_dir(), self.root)
        self.assertEqual(calls, [["sudo", "-n", "chown", f"{os.geteuid()}:{os.getegid()}", self.root]])


@unittest.skipIf(os.geteuid() == 0, "as root, a 555 directory is writable anyway")
class BinCopesWithRootOwned(unittest.TestCase):
    """bs2's steps as m run root_mine() first: a root-owned ROOT is chowned back (sudo -n),
    then m's mkdir under it works.  Run here with bash and a fake sudo on PATH."""

    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.root = os.path.join(self.d, "backshot2")
        self.addCleanup(lambda: (os.path.isdir(self.root) and os.chmod(self.root, 0o755), shutil.rmtree(self.d)))
        bindir = os.path.join(self.d, "fakebin")
        os.makedirs(bindir)
        self.log = os.path.join(self.d, "sudo.log")
        with open(os.path.join(bindir, "sudo"), "w") as f:
            # (root's chown, here: the mode back to m's)
            f.write(f'#!/bin/sh\necho "$*" >> {self.log}\n[ "$1 $2" = "-n chown" ] && chmod 755 "$4"\n')
        os.chmod(os.path.join(bindir, "sudo"), 0o755)
        self.env = dict(os.environ, PATH=bindir + ":" + os.environ["PATH"])

    def bin_cmd(self):
        """bs2 bin's command on the receiving host (bin_words(), its ssh words' last)."""
        got = []
        tbl = mock.Mock(short=lambda h: h, known=lambda: {"chopin", "clementi"})
        with mock.patch.object(B, "ROOT", self.root), mock.patch.object(B, "HOSTS_TABLE", tbl), \
                mock.patch.object(B, "RUN_HOSTS", {"chopin": "m@chopin", "clementi": "m@clementi"}), \
                mock.patch.object(B, "ssh_dest", lambda h: [f"m@{h}"]), \
                mock.patch.object(B.subprocess, "Popen", return_value=mock.Mock(wait=lambda: 0)), \
                mock.patch.object(B.subprocess, "run", side_effect=lambda c, **k: got.append(c) or mock.Mock(returncode=0)), \
                contextlib.redirect_stdout(io.StringIO()):
            B.bin_words("chopin")
        self.assertEqual(len(got), 1)
        return got[0][-1]

    def sh(self, cmd):
        # (bs2 bin's tar reads stdin: an empty archive's worth is enough for the mkdir)
        return subprocess.run(["bash", "-c", cmd.replace(" && tar ", " && : tar ")], env=self.env,
                              capture_output=True, text=True)

    def test_replay_clementi_bin_into_a_root_owned_root(self):
        os.makedirs(self.root)
        os.chmod(self.root, 0o555)   # (root:root 755 as m sees it)
        r = self.sh(self.bin_cmd())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(f"{self.root}/bin"))
        with open(self.log) as f:
            self.assertEqual(f.read().split(), ["-n", "chown", f"{os.geteuid()}:{os.getegid()}", self.root])

    def test_missing_or_m_s_root_no_sudo(self):
        r = self.sh(self.bin_cmd())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(f"{self.root}/bin"))
        r = self.sh(self.bin_cmd())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(self.log))

    def test_m_s_other_steps_repair_first(self):
        # The host preparation, the manifest, the leftovers set's and a resume's logs: root_mine() first.
        with mock.patch.object(B, "ROOT", self.root):
            mine = B.root_mine()
            self.assertTrue(B.prep_cmd("chopin", ["alpine324"], "r1").startswith(mine + " && mkdir -p "))
            got = []
            with mock.patch.object(B, "ssh", side_effect=lambda h, c, **k: got.append(c) or mock.Mock(returncode=0)), \
                    contextlib.redirect_stdout(io.StringIO()):
                B.leftovers_start("chopin", "leftovers", "r1-lo")
                B.queue_restart("chopin", "r1")
        self.assertEqual(len(got), 2)
        for c in got:
            self.assertTrue(c.startswith(mine + " && mkdir -p "), c)


if __name__ == "__main__":
    unittest.main()
