"""ht1.sh's sb_check under tier 2: tier 2 boots every guest with --no-secure-boot
(ht1-bs2.sh's bs2_setup), so a --mok guest's restored boot cannot report "SecureBoot
enabled"; its Secure Boot state must match the source's instead
(bs2all-20261128-101037 H2-mokutil: anduinos2, solus49)."""

import os
import re
import subprocess
import tempfile
import unittest

TESTVM = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

NOSB = "This system doesn't support Secure Boot\n"
ENROLLED = "/var/lib/shim-signed/mok/MOK.der is already enrolled\n"
NOTENR = "/var/lib/shim-signed/mok/MOK.der is not enrolled\n"


def sb_block():
    with open(os.path.join(TESTVM, "holttest1d", "ht1.sh")) as f:
        s = f.read()
    return re.search(r"^mok=0;.*?^sb_check\(\) \{.*?^\}\n", s, re.M | re.S).group(0)


def run(fw, guest, source, restored):
    """sb_check on a stub guest: FW the guest's firmware options; SOURCE and RESTORED the
    two --sb-state records (None: no source record).  Returns the ok/bad lines."""
    with tempfile.TemporaryDirectory() as R:
        os.makedirs(f"{R}/logs")
        if source is not None:
            with open(f"{R}/logs/source-sbstate.txt", "w") as f:
                f.write(source)
        with open(f"{R}/restored", "w") as f:
            f.write(restored)
        fwq = " ".join(f"'{a}'" for a in fw)
        sh = (f"R={R} W=/w G={guest} uefi=1 fw=({fwq})\n"
              f"sshk() {{ cat {R}/restored; }}\n"
              "ok() { echo \"OK $*\"; }\nbad() { echo \"BAD $*\"; }\n"
              f"{sb_block()}sb_check key\n")
        p = subprocess.run(["bash", "-c", sh], capture_output=True, text=True)
        assert p.returncode == 0, p.stderr
        return p.stdout.strip()


class TestSbCheckTier2(unittest.TestCase):
    MOK = ["--uefi", "--mok", "MIIcert"]
    T2 = MOK + ["--no-secure-boot"]

    def test_tier2_mok_guest_matches_the_source(self):
        # The triaged failure: both boots ran with Secure Boot off; the MOK's enrollment
        # differs only because the restored boot's carried vars.fd never got --add-mok.
        out = run(self.T2, "anduinos2", NOSB + ENROLLED, NOSB + NOTENR)
        self.assertTrue(out.startswith("OK "), out)
        self.assertIn("Secure Boot off", out)
        out = run(self.T2, "solus49", NOSB, NOSB)
        self.assertTrue(out.startswith("OK "), out)

    def test_tier2_mok_guest_state_differs_from_the_source(self):
        # No masking: a restored boot whose Secure Boot state is not the source's FAILs.
        out = run(self.T2, "anduinos2", NOSB + ENROLLED, "SecureBoot disabled\n" + ENROLLED)
        self.assertTrue(out.startswith("BAD "), out)
        out = run(self.T2, "anduinos2", None, NOSB)  # no source record to match
        self.assertTrue(out.startswith("BAD "), out)
        out = run(self.T2, "anduinos2", NOSB, "mokutil: command not found\n")
        self.assertTrue(out.startswith("BAD "), out)

    def test_secure_boot_on_still_demands_enabled(self):
        # Tiers 0/1 (no --no-secure-boot): unchanged, the restored boot must be under Secure Boot.
        out = run(self.MOK, "anduinos2", "SecureBoot enabled\n" + ENROLLED, NOSB + NOTENR)
        self.assertTrue(out.startswith("BAD "), out)
        out = run(self.MOK, "anduinos2", "SecureBoot enabled\n" + ENROLLED, "SecureBoot enabled\n" + ENROLLED)
        self.assertTrue(out.startswith("OK "), out)
        out = run(["--uefi"], "leap16", "SecureBoot enabled\n", NOSB)
        self.assertTrue(out.startswith("BAD "), out)
        self.assertEqual(run(["--uefi", "--no-secure-boot"], "leap16", NOSB, NOSB), "")  # not checked
        self.assertEqual(run(["--uefi"], "debian13", NOSB, NOSB), "")


if __name__ == "__main__":
    unittest.main()
