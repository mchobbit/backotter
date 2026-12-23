"""known-lines.json's apk-tools 3 and dinit patterns (GuestTest2 t2v-20261201T2057-a328: chimera,
chimera-uefi, chimera-zfs had these lines accepted by hand): apk's preupgrade transaction, its
'* '-prefixed grub-mkconfig and update-initramfs lines, dinit's [STOPPD] shutdown lines (apk and
pacman, for artix-dinit).  Each with lines that must stay judged."""

import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import guest_judge as J  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))


class ApkDinitLines(unittest.TestCase):

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            cls.known = json.load(f)

    def left(self, pm, raw, src="update"):
        """The lines of RAW the sweep still reports for a guest of PM, no baseline."""
        text = "\n".join(raw) + "\n"
        return [x["line"] for x in J.sweep_lines({src: text}, J.known_filter(self.known, pm), [])]

    # chimera's update.log (apk-tools 3, its kernel's triggers) as the run had them, raw
    APK = ["Preupgrading:", "Continuing with the main upgrade transaction:",
           "* Generating grub configuration file ...", "* Found linux image: /boot/vmlinuz-6.18.5-0-generic",
           "* Found initrd image: /boot/initrd.img-6.18.5-0-generic",
           "* Warning: os-prober will not be executed to detect other bootable partitions.",
           "* Systems on them will not be added to the GRUB boot configuration.",
           "* Check GRUB_DISABLE_OS_PROBER documentation entry.",
           "* Adding boot menu entry for UEFI Firmware Settings ...", "* done",
           "* update-initramfs: Generating /boot/initrd.img-6.18.5-0-generic",
           # alpine324's grub trigger
           "* Found linux image: /boot/vmlinuz-lts", "* Found initrd image: /boot/initramfs-lts"]
    # chimera's serial console at a reboot: dinit stopping each service, once after the getty prompt
    STOPPD = ["[STOPPD] ssh-keygen\r", "[STOPPD] sshd\r", "[STOPPD] time-sync.target\r", "[STOPPD] tmpfiles-clean\r",
              "[STOPPD] getty@tty1\r", "chimera-zfs login: [STOPPD] login.target\r"]

    def test_apk_chatter_goes(self):
        self.assertEqual(self.left("apk", self.APK), [])

    def test_stoppd_goes_on_dinit_guests(self):
        self.assertEqual(self.left("apk", self.STOPPD, "serial"), [])        # chimera, chimera-uefi, chimera-zfs
        self.assertEqual(self.left("pacman", self.STOPPD, "serial"), [])     # artix-dinit
        # dinit's colours, if a build has them, are escapes normalize takes out
        self.assertEqual(self.left("apk", ["\x1b[1;33m[STOPPD]\x1b[0m sshd\r"], "serial"), [])

    def test_only_those_entries(self):
        # the other package managers' guests don't take them
        self.assertEqual(self.left("apt", ["[STOPPD] sshd"], "serial"), ["[STOPPD] sshd"])
        self.assertEqual(self.left("xbps", ["Preupgrading:"]), ["Preupgrading:"])
        self.assertEqual(self.left("pacman", ["Preupgrading:"]), ["Preupgrading:"])

    def test_failures_stay(self):
        stay = ["[FAILED] sshd", "[FAILED] time-sync.target", "chimera login: [FAILED] sshd",
                "[STOPPD] sshd: exited with status 1", "[STOPPD]", "[STOPPD] ",
                "ERROR: unable to select packages:", "ERROR: linux-lts-6.12.5-r0: trying to overwrite etc/x owned by y",
                "WARNING: opening https://repo.chimera-linux.org/current/main: network error",
                "Preupgrading: ERROR: apk-tools-3.0.3-r0: BAD signature", "Continuing with the main upgrade transaction: aborted",
                "* update-initramfs: failed for /boot/initrd.img-6.18.5-0-generic with 1.",
                "* grub-mkconfig: error: cannot find a device for / (is /dev mounted?).",
                "* Generating grub configuration file ... failed", "* done with errors",
                "* Found linux image: /boot/vmlinuz-lts but it is not readable",
                "* I: The initramfs will attempt to resume from /dev/vda2", "* Running kernel.d scripts..."]
        expect = sorted({J.normalize(x) for x in stay} - {""})
        self.assertEqual(self.left("apk", stay), expect)
        self.assertEqual(self.left("pacman", [x for x in stay if "STOPPD" in x or "FAILED" in x], "serial"),
                         sorted({J.normalize(x) for x in stay if "STOPPD" in x or "FAILED" in x} - {""}))

    def test_the_runs_accepted_lines(self):
        """The lines accepted by hand in t2v-20261201T2057-a328, normalized as the run had them: what the
        patterns now drop, and what stays per guest (initramfs-tools' resume lines, Chimera's own kernel
        hooks, vm-update's host mount check, systemd-boot's menu)."""
        accepted = {
            "chimera": ["* Adding boot menu entry for UEFI Firmware Settings ...", "* Check GRUB_DISABLE_OS_PROBER documentation entry.",
                        "* Found initrd image: /boot/initrd.img-N.N.N-N-generic", "* Found linux image: /boot/vmlinuz-N.N.N-N-generic",
                        "* Generating grub configuration file ...", "* I: (UUID=UUID)", "* I: Set the RESUME variable to override this.",
                        "* I: The initramfs will attempt to resume from /dev/vdaN", "* Regenerating /etc/shells...",
                        "* Regenerating man db...", "* Running kernel.d scripts...", "* Setting up kernel: N.N.N-N-generic...",
                        "* Systems on them will not be added to the GRUB boot configuration.",
                        "* Warning: os-prober will not be executed to detect other bootable partitions.",
                        "* depmod: N.N.N-N-generic", "* done", "* update-initramfs: Generating /boot/initrd.img-N.N.N-N-generic",
                        "Continuing with the main upgrade transaction:", "Preupgrading:",
                        "[STOPPD] time-sync.target", "[STOPPD] tmpfiles-clean"],
            "chimera-uefi": ["* Found kernel: /boot/vmlinuz-N.N.N-N-generic", "* Generating boot entries for chimera...",
                             "* update-initramfs: Generating /boot/initrd.img-N.N.N-N-generic",
                             "Continuing with the main upgrade transaction:", "Preupgrading:",
                             "[STOPPD] time-sync.target", "[STOPPD] tmpfiles-clean"],
        }
        dropped = {"* Adding boot menu entry for UEFI Firmware Settings ...", "* Check GRUB_DISABLE_OS_PROBER documentation entry.",
                   "* Found initrd image: /boot/initrd.img-N.N.N-N-generic", "* Found linux image: /boot/vmlinuz-N.N.N-N-generic",
                   "* Generating grub configuration file ...", "* Systems on them will not be added to the GRUB boot configuration.",
                   "* Warning: os-prober will not be executed to detect other bootable partitions.", "* done",
                   "* update-initramfs: Generating /boot/initrd.img-N.N.N-N-generic",
                   "Continuing with the main upgrade transaction:", "Preupgrading:",
                   "[STOPPD] time-sync.target", "[STOPPD] tmpfiles-clean"}
        for guest, lines in accepted.items():
            with self.subTest(guest=guest):
                self.assertEqual(self.left("apk", lines), sorted(set(lines) - dropped))


if __name__ == "__main__":
    unittest.main()
