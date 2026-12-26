"""The "no SELinux denial" check of the EL and Ultramarine rehearsals (testvm/realworld/
{rhel,alma,centos,ultramarine}-bootstrap-qemu.sh; script audit, issue 28): each script's own ausearch
line and check, run in bash against a stub ausearch.  No VM, no root, no host."""

import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REALWORLD = Path(__file__).resolve().parents[2] / "realworld"
INIT, UDEV = "system_u:system_r:init_t:s0", "system_u:system_r:udev_t:s0-s0:c0.c1023"


def avc(perm="read", comm="chronyd", rest='name="chrony.conf" dev="dm-0" ino=1234', s="system_u:system_r:chronyd_t:s0",
        t="system_u:object_r:user_home_t:s0", tclass="file"):
    return (f'type=AVC msg=audit(1797277208.084:77): avc:  denied  {{ {perm} }} for  pid=2097 comm="{comm}" {rest} '
            f"scontext={s} tcontext={t} tclass={tclass} permissive=0")


# Ultramarine 45's own three, as its audit.log has them at every boot.
CONNECT = 'path="/run/udev/io.systemd.Udev"'
OWN = [avc("nnp_transition", "(udevadm)", "", INIT, UDEV, "process2").replace("  scontext", " scontext"),
       f"type=SELINUX_ERR msg=audit(1797277208.084:78): op=security_bounded_transition seresult=denied oldcontext={INIT} newcontext={UDEV}",
       avc("connectto", "udevadm", CONNECT, INIT, UDEV, "unix_stream_socket")]


class Checks(unittest.TestCase):
    def verdict(self, name, records=(), log=True, ausearch=True, answers=True):
        """NAME's check over a boot with RECORDS in its audit.log (LOG: there is one): "ok" or "FAIL"."""
        text = (REALWORLD / f"{name}-bootstrap-qemu.sh").read_text()
        ask = re.search(r"^ +on root 'ausearch .*$", text, re.M).group(0)
        check = re.search(rf'^ +(check "no (AVC|SELinux denial).*|no_denial .*)$', text[text.index(ask):], re.M).group(0)
        t = Path(tempfile.mkdtemp(prefix="rehearsal-avc-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        if log:
            (t / "audit").write_text("".join(f"----\ntime->Mon Dec 14 20:40:08 2026\n{r}\n" for r in records))
        if ausearch:
            # ausearch reads its stdin where that is a pipe, unless it is told not to; ssh's is one, with nothing in it.
            p = t / "bin/ausearch"
            p.write_text(f"""#!/bin/sh
case " $* " in *" --input-logs "*) f={t}/audit ;; *) f=/dev/stdin ;; esac
[ -e "$f" ] || {{ echo "Error opening $f (No such file or directory)" >&2; exit 1; }}
grep . "$f" || {{ echo "<no matches>" >&2; exit 1; }}
""")
            p.chmod(0o755)
        fns = "".join(m.group(0) for m in re.finditer(r"^check\(\) {[^\n]*}\n|^no_denial\(\) {\n.*?^}\n", text, re.M | re.S))
        on = 'on() { shift; : | sh -c "$*"; }' if answers else "on() { return 255; }"
        p = subprocess.run([shutil.which("bash"), "-c", f"set -euo pipefail; W={t}; fails=()\n{on}\n{fns}\n{ask}\n{check}"], capture_output=True,
                           text=True, timeout=30, env={"PATH": f"{t}/bin:/usr/bin:/bin", "LC_ALL": "C"})
        self.assertEqual((p.returncode, p.stderr), (0, ""), name)
        m = re.fullmatch(r"  (ok  |FAIL)  no .*\n", p.stdout)
        self.assertTrue(m, p.stdout)
        return m.group(1).strip()

    def test_a_denial_fails(self):
        for name in ("rhel", "alma", "centos", "ultramarine"):
            with self.subTest(name):
                self.assertEqual(self.verdict(name), "ok")
                self.assertEqual(self.verdict(name, [avc()]), "FAIL")
                self.assertEqual(self.verdict(name, log=False), "FAIL")
                self.assertEqual(self.verdict(name, ausearch=False), "FAIL")
                self.assertEqual(self.verdict(name, answers=False), "FAIL")

    def test_ultramarines_own_denials(self):
        """Those of udevadm in ultramarine-dgpu-detect.service are excused there alone, and no other."""
        self.assertEqual(self.verdict("ultramarine", OWN), "ok")
        for name in ("rhel", "alma", "centos"):
            self.assertEqual(self.verdict(name, OWN), "FAIL", name)
        for other in (avc(), avc("nnp_transition", "(sshd)", 'name="x"', INIT, UDEV, "process2"),
                      avc("connectto", "udevadm", 'path="/run/other"', INIT, UDEV, "unix_stream_socket"),
                      avc("connectto", "udevadm", CONNECT, INIT, "system_u:system_r:unconfined_t:s0", "unix_stream_socket"),
                      OWN[1].replace(UDEV, "system_u:system_r:sshd_t:s0")):
            self.assertEqual(self.verdict("ultramarine", [*OWN, other]), "FAIL", other)


if __name__ == "__main__":
    unittest.main()
