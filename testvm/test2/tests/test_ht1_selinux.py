"""ht1.sh's SELinux check of the restored boot (script audit, issue 28): Enforcing, no relabel
pending, and no kind of AVC denial that the source's own boot had not.  SELINUX_STATE, the
text ht1.sh runs in the guest, runs here in sh with stub getenforce, ausearch and journalctl;
selinux_check, the driver's, in bash over its output: no VM, no root, no host."""

import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
from t2lib import rows_holt  # noqa: E402
from test_ht1_cmp import HT1, bash, function  # noqa: E402

TEXT = HT1.read_text()
STATE = re.search(r"^SELINUX_STATE='(.*?)'$", TEXT, re.M | re.S).group(1)
CASE = re.search(r"^selinux=none\b.*?\besac\n", TEXT, re.M | re.S).group(0)


def avc(perm="read", comm="chronyd", name='"chrony.conf"', scontext="system_u:system_r:chronyd_t:s0",
        tcontext="system_u:object_r:user_home_t:s0", tclass="file", pid=812, ino=1234):
    return (f'type=AVC msg=audit(1798063201.123:{pid}): avc:  denied  {{ {perm} }} for  pid={pid} comm="{comm}" name={name} '
            f'dev="vda4" ino={ino} scontext={scontext} tcontext={tcontext} tclass={tclass} permissive=0')


class Checks(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-selinux-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        (self.t / "logs").mkdir()
        (self.t / "bin").mkdir()

    def state(self, *denials, early=(), mode="Enforcing", relabel=False, auditd=True, cut=False):
        """SELINUX_STATE's output in a guest with these audit records, EARLY ones from before
        auditd, in the journal alone (CUT: ssh lost its end)."""
        (self.t / "audit").write_text("".join(d + "\n" for d in denials))
        (self.t / "journal").write_text("".join(d.replace("type=AVC msg=", "audit: type=1400 ") + "\n"
                                                for d in (*early, *(() if auditd else denials))))
        flag = self.t / ".autorelabel"
        flag.write_text("") if relabel else flag.unlink(missing_ok=True)
        # ausearch reads its stdin where that is no terminal, unless it is told not to.
        read = 'case " $* " in *" --input-logs "*) cat "$T/audit" ;; *) echo "<no matches>" >&2; exit 1 ;; esac'
        for name, body in (("getenforce", f"echo {mode}"), ("systemctl", "exit 0" if auditd else "exit 3"),
                           ("ausearch", read if auditd else "exit 1"), ("journalctl", 'cat "$T/journal"')):
            p = self.t / "bin" / name
            p.write_text(f"#!/bin/sh\n{body}\n")
            p.chmod(0o755)
        p = subprocess.run(["sh", "-c", STATE.replace(" /.autorelabel", f" {self.t}/.autorelabel")], capture_output=True, text=True,
                           env={"PATH": f"{self.t}/bin:/usr/bin:/bin", "T": str(self.t)})
        self.assertEqual(p.stderr, "")
        return p.stdout[:-4] if cut else p.stdout

    def check(self, source, restored, guest="fedora44", known=""):
        """selinux_check's lines, the RESULT line's and the row's (verdict, class)."""
        (self.t / "restored").write_text(restored)
        (self.t / "logs/source-selinux.txt").write_text(source)
        head = "".join(re.findall(r"^(?:say|ok|bad|harness|selinux_kinds)\(\) {.*}\n", TEXT, re.M))
        p = bash(f"set -uo pipefail\nR={self.t} G={guest} fails=0 hfails=0 HARNESS_WHY= IMG_HARNESS=\n: > $R/report.txt\n" + head + CASE
                 + f"SELINUX_KNOWN=({known}) SELINUX_STATE=x\n" + f"sshk() {{ cat {self.t}/restored; }}\n"
                 + function(HT1, "selinux_record") + function(HT1, "selinux_check") + "selinux_check key\n"
                 + TEXT[TEXT.index("[[ -n $IMG_HARNESS ]] || ((hfails < fails))"):])
        self.assertEqual(p.stderr, "")
        report = (self.t / "report.txt").read_text()
        kept = "pass: records only" if p.returncode == 0 else "fail: everything kept (exit 1)"
        return report.splitlines(), rows_holt.classify(rows_holt.parse_report(report), kept, p.returncode, p.returncode)[:2]

    def passes(self, *a, **kw):
        lines, row = self.check(*a, **kw)
        self.assertEqual((lines[0][:47], row), ("PASS SELinux on the restored guest: Enforcing, ", ("PASS", "pass")), lines)
        return lines[0]

    def fails(self, *a, **kw):
        lines, row = self.check(*a, **kw)
        self.assertEqual((lines[0][:36], row), ("FAIL SELinux on the restored guest: ", ("FAIL", "fail")), lines)
        self.assertEqual(rows_holt.need_of(lines[0][5:]), "other:selinux-on-the-restored-guest")
        return lines[0]

    def test_the_state(self):
        twice = (avc(), avc(pid=9, ino=8), avc(perm="open", name="x"))
        for auditd, log in ((True, "auditd+journal"), (False, "journal")):
            self.assertEqual(self.state(*twice, relabel=True, auditd=auditd).splitlines(), [
                "selinux Enforcing", f"relabel pending {self.t}/.autorelabel", f"avc-log {log}",
                'avc 1 { open } comm="chronyd" name=x scontext=system_u:system_r:chronyd_t:s0 tcontext=system_u:object_r:user_home_t:s0 tclass=file permissive=0',
                'avc 2 { read } comm="chronyd" name="chrony.conf" scontext=system_u:system_r:chronyd_t:s0 '
                'tcontext=system_u:object_r:user_home_t:s0 tclass=file permissive=0', "end"])

    def test_a_denial_in_both_logs_is_counted_once(self):
        self.assertEqual(self.state(avc(), avc(), avc(comm="x"), early=[avc()]).count("avc 2 { read }"), 1)
        self.assertIn('avc 1 { read } comm="early"', self.state(early=[avc(comm="early")]))

    def test_a_good_boot(self):
        self.assertIn("0 AVC denial(s) since boot (in auditd+journal), 0 kind(s) the source's boot had not, no relabel pending; "
                      "the source's: Enforcing, 0 denial(s)", self.passes(self.state(), self.state()))

    def test_a_denial_of_the_restored_boot_alone_is_a_fail(self):
        line = self.fails(self.state(), self.state(avc()))
        self.assertIn('1 kind(s) the source\'s boot had not', line)
        self.assertIn('{ read } comm="chronyd" scontext=system_u:system_r:chronyd_t:s0 tcontext=system_u:object_r:user_home_t:s0', line)
        # the source's own beside it changes nothing
        self.fails(self.state(avc(comm="own")), self.state(avc(comm="own"), avc()))
        # one from before auditd started counts too
        self.fails(self.state(), self.state(early=[avc()]))
        # (nor another label on the same file: the kind is another)
        self.fails(self.state(avc()), self.state(avc(tcontext="system_u:object_r:unlabeled_t:s0")))

    def test_what_the_source_was_denied_too_is_not_the_restore_s(self):
        self.passes(self.state(avc()), self.state(avc(pid=5, ino=6), avc(pid=7)))
        # a temporary file's name and a sandbox's categories are others each boot
        box = "system_u:system_r:svirt_t:s0:c%s"
        self.passes(self.state(avc(name='"tmp.a1"', scontext=box % "12,c34")), self.state(avc(name='"tmp.b2"', scontext=box % "7,c900")))
        self.passes(self.state(avc(), avc(comm="x")), self.state())

    def test_mode_and_relabel(self):
        self.assertIn("Permissive", self.fails(self.state(), self.state(mode="Permissive")))
        self.assertIn("relabel pending", self.fails(self.state(), self.state(relabel=True)))

    def test_known(self):
        self.assertIn("(known: a reason)", self.passes(self.state(), self.state(avc()), known="$'comm=\"chronyd\"\\ta reason'"))

    def test_an_answer_cut_short_is_the_harness_s(self):
        for source, restored in ((self.state(), self.state(cut=True)), (self.state(cut=True), self.state()), (self.state(), "")):
            lines, row = self.check(source, restored)
            self.assertEqual(row, ("HARNESS", "harness"), lines)
            self.assertEqual(self.check(source, restored, guest="fedora44-arm64")[1], ("PASS", "pass"))

    def test_a_source_that_is_not_enforcing_is_the_harness_s(self):
        lines, row = self.check(self.state(mode="Permissive"), self.state(mode="Permissive"))
        self.assertEqual(row, ("HARNESS", "harness"), lines)
        self.passes(self.state(mode="Permissive"), self.state())

    def test_which_guests(self):
        for guest in GUESTS:
            self.fails(self.state(), self.state(avc()), guest=guest)
        for guest in ("fedora44-arm64", "nobara44"):
            lines, row = self.check(self.state(), self.state(avc()), guest=guest)
            self.assertEqual((lines[0][:36], row), ("note: SELinux on the restored guest:", ("PASS", "pass")))
        for guest in ("debian13", "microos", "ubuntu26-luks"):
            self.assertEqual(self.check(self.state(), self.state(avc()), guest=guest), (["RESULT: PASS"], ("PASS", "pass")))


GUESTS = ("leap16", "tumbleweed", "fedora44", "fedora44-raid", "fedora44-uefi", "rocky10", "rocky10-lvm", "rocky10-raid5",
          "rocky10-thinlvm", "alma", "centos", "ultramarine45", "kinoite44", "kinoite45")

if __name__ == "__main__":
    unittest.main()
