"""bs1-verify's "no unit fails that didn't before the backup" under systemd:
each new failed unit's last journal lines are printed, and elementary OS 8's
daily firmware check may fail in its own way (a system service that asks for a
user's bus; a100, 2027-01-02), in no other.  The block runs from the script's
own text, with stub systemctl, journalctl and failed_units."""

import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

BASH, Base, function, BS1 = M.BASH, M.Base, M.function, M.BS1
VERIFY = BS1 / "bs1-verify"
UNIT = "io.elementary.settings-daemon.check-for-firmware-updates.service"
# As the farm's elementary8 guest logs it (guest-baselines/elementary8.json).
BUS = ("Failed to set bus address: $DBUS_SESSION_BUS_ADDRESS and $XDG_RUNTIME_DIR not defined "
       "(consider using --machine=<user>@.host --user to connect to bus of other user)\n")
FAILED = (f"Starting {UNIT} - Check for firmware updates daily...\n{BUS}"
          f"{UNIT}: Main process exited, code=exited, status=1/FAILURE\n{UNIT}: Failed with result 'exit-code'.\n")


@unittest.skipUnless(BASH, "needs bash")
class FailedUnits(Base):
    CHECK = "no unit fails that didn't before the backup"

    def verify(self, now, journal, result="exit-code", before="", by="systemd"):
        """The block's last line (the check's) and all it printed."""
        base = self.t / "run/baseline"
        base.mkdir(parents=True, exist_ok=True)
        (base / "failed-units.txt").write_text(before)
        (base / "failed-units-by.txt").write_text(by + "\n")
        (self.t / "now").write_text(now)
        for u, text in journal.items():
            (self.t / f"journal-{u}").write_text(text)
        v = VERIFY.read_text()
        words = v[v.index("NO_USER_BUS_UNIT="):v.index("no_user_bus() {")]
        a = v.index('failed_units >"$ATTEMPT/failed-units-after.txt"')
        r = self.bash("set -uo pipefail\n" + words + function(VERIFY, "no_user_bus") + f"""
RUN="{self.t}/run" ATTEMPT="{self.t}/run" LOG="{self.t}/log"
failed_units() {{ cat "{self.t}/now"; }}
failed_units_by() {{ echo {by}; }}
systemctl() {{ [[ "$1 $2 $3" == "show -P Result" ]] && echo {result}; }}
journalctl() {{
    local u
    while (($#)); do case $1 in -u) u=$2; shift ;; esac; shift; done
    cat "{self.t}/journal-$u" 2>/dev/null
}}
say() {{ echo "$*"; }}
not_applicable() {{ echo "n/a $1"; }}
check() {{ local w=$1; shift; if "$@"; then echo "ok $w"; else echo "FAIL $w"; fi; }}
""" + v[a:v.index('check "the same swap is in use"', a)])
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual((self.t / "run/failed-units-after.txt").read_text(), now)
        return r.stdout.splitlines()[-1], r.stdout

    def test_none(self):
        self.assertEqual(self.verify("", {}), (f"ok {self.CHECK}", f"ok {self.CHECK}\n"))

    def test_elementarys_own_fault(self):
        last, out = self.verify(UNIT + "\n", {UNIT: FAILED})
        self.assertEqual(last, f"ok {self.CHECK}")
        self.assertIn(f"allowed: {UNIT}", out)
        # busctl's words as the journal's first line.
        self.assertEqual(self.verify(UNIT + "\n", {UNIT: BUS})[0], f"ok {self.CHECK}")

    def test_the_same_unit_for_another_reason(self):
        for text in ("", "Failed to connect to bus: No such file or directory\n",
                     f"{UNIT}: Failed to locate executable /usr/bin/busctl: No such file or directory\n",
                     "note: " + BUS):
            last, out = self.verify(UNIT + "\n", {UNIT: text})
            self.assertEqual(last, f"FAIL {self.CHECK}", text)
            self.assertNotIn("allowed", out)
            self.assertIn("the end of its journal in this boot:\n" + (f"        {text}" if text else ""), out)
        self.assertEqual(self.verify(UNIT + "\n", {UNIT: FAILED}, result="timeout")[0], f"FAIL {self.CHECK}")

    def test_another_unit(self):
        # With the very words, and beside the allowed one.
        other = "io.elementary.settings-daemon.system-update.service"
        last, out = self.verify(other + "\n", {other: FAILED})
        self.assertEqual(last, f"FAIL {self.CHECK}")
        self.assertNotIn("allowed", out)
        last, out = self.verify(f"{UNIT}\nsshd.service\n", {UNIT: FAILED, "sshd.service": "no hostkeys\n"})
        self.assertEqual(last, f"FAIL {self.CHECK}")
        self.assertIn("sshd.service, the end of its journal in this boot:\n        no hostkeys\n", out)
        self.assertNotIn(f"  {UNIT}, the end", out)

    def test_failed_before_the_backup_too(self):
        last, out = self.verify("a.service\n", {"a.service": "x\n"}, before="a.service\n")
        self.assertEqual((last, out), (f"ok {self.CHECK}", f"ok {self.CHECK}\n"))

    def test_another_init_is_asked_no_journal(self):
        last, out = self.verify("late\n", {"late": "x\n"}, by="dinit")
        self.assertEqual(last, f"FAIL {self.CHECK}")
        self.assertNotIn("journal", out)


if __name__ == "__main__":
    unittest.main()
