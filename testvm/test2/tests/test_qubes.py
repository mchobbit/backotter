"""qubes43 in GuestTest2 (docs/design/qubes.md F3, F9): its reservation against the farm's ceilings,
make-qubes.sh --check on index pages of its own (qubes/release-check.py), and probe-qubes.sh with a
stand-in make-qubes.sh.  No host, no guest, no network."""

import importlib.util
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TEST2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(TEST2)
REPO = os.path.dirname(TESTVM)
sys.path.insert(0, TEST2)

from t2lib import facts, guest, guest_judge as J, rows_guest  # noqa: E402

_spec = importlib.util.spec_from_file_location("release_check", os.path.join(TESTVM, "qubes", "release-check.py"))
RC = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(RC)

ISO = "Qubes-R4.3.2-x86_64.iso"


def index(*releases):
    """An index page as the mirror's (2026-12-02): a folder per release, then each ISO and its files."""
    out = ["<html>\n<head><title>Index of /qubes/iso/</title></head>\n<body>\n<h1>Index of /qubes/iso/</h1><hr><pre>"
           '<a href="../">../</a>']
    out += [f'<a href="Qubes-R{r}-x86_64/">Qubes-R{r}-x86_64/</a>   17-Dec-2025 15:22       -' for r in releases]
    for r in releases:
        for end in (".iso", ".iso.DIGESTS", ".iso.asc", ".torrent"):
            out.append(f'<a href="Qubes-R{r}-x86_64{end}">Qubes-R{r}-x86_64{end}</a>   28-Mar-2018 15:06      4G')
    return "\n".join(out) + "\n</pre><hr></body>\n</html>\n"


OLD = ("4.0", "4.0.4", "4.1.2", "4.2.4", "4.3.0-rc4", "4.3.0", "4.3.1-rc1", "4.3.1", "4.3.2-rc1")


class Reservation(unittest.TestCase):
    def test_need_and_where_it_fits(self):
        e = rows_guest.load_spec(REPO).entry("qubes43")
        need = guest.reserve_for([], "guest:qubes43", e, guest.run_policy({}))
        self.assertEqual(need, (4.0, 11))       # the guest's 10 GiB, and 1 for QEMU
        # the ceilings of 2026-12-02 (cmp-run.sh --ceiling): no nested_virt flag is needed while this
        # keeps it off choubox (an Intel i3: no amd-iommu), and czerny
        fits = {"chopin": (29.0, 23.2), "cinqcent": (29.0, 23.2), "cage": (29.0, 20.6)}
        off = {"czerny": (9.0, 10.1), "choubox": (3.0, 7.0)}
        for h, c in fits.items():
            self.assertFalse(facts.over_ceiling(need, c), h)
        for h, c in off.items():
            self.assertTrue(facts.over_ceiling(need, c), h)

    def test_the_memory_is_the_builders(self):
        e = rows_guest.load_spec(REPO).entry("qubes43")
        with open(os.path.join(TESTVM, "make-qubes.sh")) as f:
            t = f.read()
        self.assertIn(f"\nMEMORY={e['memory']}\n", t)
        self.assertIn(f"\nISO={ISO}\n", t)
        self.assertGreater(e["timeout_s"], 5400)
        self.assertIn("\nCHECK_TIMEOUT=5400\n", t)


class ReleaseCheck(unittest.TestCase):
    def test_names(self):
        self.assertEqual(RC.release(ISO), (3, 2))
        self.assertEqual(RC.release("Qubes-R4.0-x86_64.iso"), (0, 0))
        for n in ("Qubes-R4.3.2-rc1-x86_64.iso", "Qubes-R4.1.0-beta1-x86_64.iso", "Qubes-R4.3.2-x86_64.iso.asc", "Qubes-R4.3.2-x86_64",
                  "Qubes-R3.2.1-x86_64.iso", "Qubes-R4.3.2-arm64.iso", "Qubes-R4.3.2-x86_64-bko-3472d477b6a7.iso"):
            self.assertIsNone(RC.release(n), n)

    def test_only_links_count(self):
        self.assertEqual(RC.releases(index("4.3.2", "4.4.0-rc1")), [(3, 2)])
        self.assertEqual(RC.releases("Qubes-R4.9.9-x86_64.iso is coming"), [])
        self.assertEqual(RC.releases("<A HREF='https://x.example/qubes/iso/Qubes-R4.3.2-x86_64.iso'>x</A>"), [(3, 2)])

    def check(self, *releases):
        return RC.check(ISO, index(*releases))

    def test_current(self):
        self.assertEqual(self.check(*OLD, "4.3.2"), (0, "CURRENT: R4.3.2 is the newest stable 4.x"))
        self.assertEqual(self.check(*OLD, "4.3.2", "4.3.3-rc1", "4.4.0-rc1")[0], 0)      # candidates aren't releases

    def test_newer(self):
        code, line = self.check(*OLD, "4.3.2", "4.3.3")
        self.assertEqual((code, line), (10, "NEWER: R4.3.3 is out (R4.3.2 is pinned)"))
        self.assertEqual(self.check(*OLD, "4.3.2", "4.3.10", "4.3.9")[1], "NEWER: R4.3.10 is out (R4.3.2 is pinned)")   # numbers
        self.assertEqual(self.check(*OLD, "4.3.3")[0], 10)        # the pinned one's gone from the mirror
        code, line = self.check(*OLD, "4.3.2", "4.4.0")
        self.assertEqual(code, 11)
        self.assertIn("release R4.4.0 is out", line)
        code, line = self.check(*OLD, "4.3.2", "4.3.3", "4.4.1", "4.10")
        self.assertEqual(code, 10)
        self.assertIn("R4.3.3", line)
        self.assertIn("R4.10.0", line)

    def test_cannot_tell(self):
        for page in ("", "<html>502 Bad Gateway</html>", index(), index("4.4.0-rc1"), index(*OLD)):
            code, line = RC.check(ISO, page)
            self.assertEqual(code, 1, page[:60])
            self.assertTrue(line.startswith("CANNOT TELL: "), line)
        self.assertEqual(RC.check("Qubes-R4.3.2-rc1-x86_64.iso", index("4.3.2"))[0], 1)


class MakeQubesCheck(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-qubes-")
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def go(self, page, *more):
        p = os.path.join(self.tmp, "index.html")
        with open(p, "w") as f:
            f.write(page)
        return subprocess.run(["bash", os.path.join(TESTVM, "make-qubes.sh"), "--check", *more], capture_output=True, text=True,
                              cwd=self.tmp, env=dict(os.environ, QUBES_ISO_INDEX="file://" + p), timeout=60)

    def test_exit_codes(self):
        for rel, want, word in ((("4.3.2",), 0, "CURRENT"), (("4.3.2", "4.3.3"), 10, "NEWER"), (("4.3.2", "4.4.0"), 11, "NEWER"),
                                ((), 1, "CANNOT TELL")):
            r = self.go(index(*OLD, *rel))
            self.assertEqual(r.returncode, want, r.stdout + r.stderr)
            self.assertTrue(r.stdout.startswith("make-qubes: " + word), r.stdout)
        self.assertEqual(os.listdir(self.tmp), ["index.html"])          # it writes nothing

    def test_no_work_dir_and_no_index(self):
        self.assertEqual(self.go(index("4.3.2"), "qubes43", self.tmp).returncode, 1)
        self.assertEqual(self.go(index("4.3.2"), "--check-only").returncode, 1)


FAKE_MAKE = r"""#!/usr/bin/env bash
if [[ $1 == --check ]]; then echo "make-qubes: NEWER: R4.3.3 is out (R4.3.2 is pinned)"; exit 10; fi
[[ $1 == --check-only && $2 == qubes43 ]] || exit 99
cd "$3" || exit 98
echo "$TMPDIR" >"$FAKE_SAW.tmpdir"
for f in qubes43.qcow2 uefi-vars.fd console-passphrase root-password; do [[ -f $f ]] || exit 97; done
echo written >>uefi-vars.fd || exit 96
pp=$(cat console-passphrase)
echo "qubes-drive: typed $pp"
echo "check boot of $pp with $(cat root-password)" >check-boot-serial.log
case $FAKE in
pass) printf 'BKO-QUBES-CHECK work PASS started\nBKO-QUBES-CHECK DONE PASS\n' >check.txt ;;
fail) printf 'BKO-QUBES-CHECK work FAIL not started\nBKO-QUBES-CHECK DONE FAIL\n' >check.txt
      echo "make-qubes: the check boot didn't end in BKO-QUBES-CHECK DONE PASS (driver exit 1)" >&2; exit 1 ;;
silent) ;;
lies) : >check.txt ;;
slow) echo started >"$FAKE_SAW.started"; exec sleep 60 ;;
esac
"""


class Probe(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-qubes-probe-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.ram, self.out = os.path.join(self.tmp, "ram"), os.path.join(self.tmp, "out")
        self.g = os.path.join(self.tmp, "work", "vms", "qubes43")
        tv = os.path.join(self.tmp, "testvm")
        for d in (self.ram, self.out, self.g, os.path.join(tv, "test2", "guest")):
            os.makedirs(d)
        self.probe = os.path.join(tv, "test2", "guest", "probe-qubes.sh")
        shutil.copy(os.path.join(TEST2, "guest", "probe-qubes.sh"), self.probe)
        self.put(os.path.join(tv, "make-qubes.sh"), FAKE_MAKE, 0o755)
        for n, t in (("qubes43.qcow2", "disk"), ("uefi-vars.fd", "vars"), ("console-passphrase", "SecretPass12345\n"),
                     ("root-password", "SecretRoot1234\n")):
            self.put(os.path.join(self.g, n), t, 0o444)
        self.nested = self.put(os.path.join(self.tmp, "nested"), "1\n")

    def put(self, p, text, mode=0o644):
        with open(p, "w") as f:
            f.write(text)
        os.chmod(p, mode)
        return p

    def env(self, fake):
        return dict(os.environ, BKO_WORK=os.path.join(self.tmp, "work"), PROBE_RAM=self.ram, PROBE_NESTED=self.nested, FAKE=fake,
                    FAKE_SAW=os.path.join(self.tmp, "saw"))

    def snap(self):
        out = {}
        for n in sorted(os.listdir(self.g)):
            with open(os.path.join(self.g, n)) as f:
                out[n] = (f.read(), stat.S_IMODE(os.stat(os.path.join(self.g, n)).st_mode))
        return out

    def go(self, fake):
        before = self.snap()
        r = subprocess.run(["bash", self.probe, "qubes43", self.out], capture_output=True, text=True, env=self.env(fake), timeout=60)
        self.assertEqual(self.snap(), before)                           # the guest's folder is only read
        self.assertEqual(os.listdir(self.ram), [])                      # the scratch is gone
        return r

    def hook(self):
        with open(os.path.join(self.out, "hook-probe.out")) as f:
            t = f.read()
        self.assertEqual(J.check_hook(t, ("probe", "update-check")), (True, None))
        return J.parse_sections(t)

    def test_pass(self):
        self.assertEqual(self.go("pass").returncode, 0)
        s = self.hook()
        self.assertEqual(J.probe_need(s).v, "PASS")
        n = J.release_check_need(s)
        self.assertEqual(n.v, "PASS")
        self.assertIn("R4.3.3 is out", n.why)
        with open(os.path.join(self.out, "result.json")) as f:
            doc = json.load(f)
        self.assertEqual((doc["guest"], doc["mode"], doc["rc"], doc["phase"]), ("qubes43", "console", 0, "done"))
        with open(os.path.join(self.tmp, "saw.tmpdir")) as f:
            self.assertTrue(f.read().startswith(os.path.join(self.ram, "t2-guest-probe.")))   # QEMU's -snapshot: reserved RAM
        for n in os.listdir(self.out):
            with open(os.path.join(self.out, n)) as f:
                t = f.read()
            self.assertNotIn("SecretPass", t, n)
            self.assertNotIn("SecretRoot", t, n)
        with open(os.path.join(self.out, "check-boot-serial.log")) as f:
            self.assertIn("<console-passphrase>", f.read())
        self.assertFalse(os.path.exists(os.path.join(self.out, "serial.log")))     # the log sweep has nothing to read

    def test_fail_says_which_item(self):
        self.go("fail")
        n = J.probe_need(self.hook())
        self.assertEqual(n.v, "FAIL")
        self.assertEqual(n.lines[0], "make-qubes.sh --check-only exit 1, BKO-QUBES-CHECK DONE FAIL")
        self.assertEqual(n.lines[1], "BKO-QUBES-CHECK work FAIL not started")
        self.assertIn("driver exit 1", n.lines[2])

    def test_no_done_pass_is_a_fail_whatever_the_exit(self):
        for fake in ("silent", "lies"):
            self.go(fake)
            n = J.probe_need(self.hook())
            self.assertEqual((n.v, n.lines[0]), ("FAIL", "make-qubes.sh --check-only exit 0, no BKO-QUBES-CHECK DONE"), fake)

    def test_a_missing_guest_file_is_a_fail(self):
        os.remove(os.path.join(self.g, "root-password"))
        self.go("pass")
        self.assertEqual(J.probe_need(self.hook()).v, "FAIL")

    def test_no_nested_kvm_is_a_harness_fault(self):
        for nested in ("0\n", None):
            if nested is None:
                os.remove(self.nested)
            else:
                self.put(self.nested, nested)
            r = self.go("pass")
            self.assertEqual(r.returncode, 2)
            self.assertIn("kvm_amd nested=1", r.stderr)
            self.assertEqual(os.listdir(self.out), [])

    def test_a_term_cleans_up(self):
        """job.sh's forward: a TERM to the probe's whole session."""
        p = subprocess.Popen(["bash", self.probe, "qubes43", self.out], env=self.env("slow"), start_new_session=True,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: (p.poll() is None and p.kill(), p.wait()))
        end = time.time() + 30
        while not os.path.exists(os.path.join(self.tmp, "saw.started")) and time.time() < end:
            time.sleep(0.05)
        with open(os.path.join(self.ram, os.listdir(self.ram)[0], "owner.json")) as f:
            self.assertEqual(json.load(f)["pid"], p.pid)
        os.killpg(p.pid, 15)
        self.assertEqual(p.wait(timeout=30), 143)
        self.assertEqual(os.listdir(self.ram), [])
        self.assertFalse(os.path.exists(os.path.join(self.out, "hook-probe.out")))


if __name__ == "__main__":
    unittest.main()
