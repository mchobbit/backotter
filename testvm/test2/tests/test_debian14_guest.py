"""The debian14 farm guest's registration (docs/design/debian14.md "The farm
guest (debian14)"): rebuild-one.sh's recipe (make-debian14.sh with the pinned
weekly netinst in its own rebuild-inputs folder and the rescue test image in
debian14-rescue) and the names Test2 gives it: holt family D, UEFI, a source
the host mounts with ZFS (tank), GuestTest2's apt guest, held until its first
HoltTest2 run gives its corpus dump.  Nothing runs as root; rebuild-one.sh's
--inputs mode touches nothing."""

import json
import shutil
import subprocess
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
BASH = shutil.which("bash")


class Debian14Guest(unittest.TestCase):
    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "debian14"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own debian14", "uses debian14-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\ndebian14\) cmd=\(asm \$T/make-debian14\.sh debian14 "
                               r"\"\$SRC/debian-testing-amd64-netinst\.iso\" \$IN/debian14-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|debian14[|)]")

    def test_test2_names(self):
        t2 = TESTVM / "test2"
        holt = json.loads((t2 / "classes.json").read_text())["holt"]
        self.assertIn("debian14", holt["families"]["D"])
        self.assertIn("debian14", holt["uefi"])
        self.assertIn("debian14", holt["needs_host_zfs"])
        ignored = json.loads((t2 / "classes.json").read_text())["policy"]["unmapped_ignore"]
        self.assertNotIn("testvm/make-debian14.sh", json.dumps(ignored))
        h = json.loads((t2 / "holt" / "spec.json").read_text())["entries"]["debian14"]
        self.assertEqual((h["kind"], h["firmware"]), ("linux", "uefi"))
        self.assertIn("testvm/console-boot.py", h["harness"])
        g = json.loads((t2 / "guest" / "spec.json").read_text())["entries"]["debian14"]
        self.assertEqual((g["checks"]["pm"], g["checks"]["fw"], g["checks"]["established"]), ("apt", "uefi", False))
        self.assertEqual(g["checks"]["rules"]["mounts"], "M-lin")     # tank is a data pool; the root is XFS
        self.assertIn("testvm/make-debian14.sh", g["harness"])
        self.assertIn("testvm/test2/guest/new-guest.sh", g["harness"])
        self.assertIn("debian14", json.loads((t2 / "holds.json").read_text())["guests"])


if __name__ == "__main__":
    unittest.main()
