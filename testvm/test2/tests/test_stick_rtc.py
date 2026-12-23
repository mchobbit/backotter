"""The Linux rescue image never sets the machine's hardware clock (docs/design/ro-boot.md,
"The RTC"; the 2026-12-23 rescue/stick audit, F20): build-backotter-layer.sh's
no_rtc_sync on a fake root, and systemd-timesyncd in its MASK_UNITS.

chrony's rtcsync makes the kernel write the system time to the RTC every 11 minutes once
the clock syncs, which shifts a machine whose RTC keeps local time; timesyncd has the same
effect and no setting against it."""

import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
BUILD = REPO / "stick" / "build-backotter-layer.sh"
RO_BOOT = REPO / "docs" / "design" / "ro-boot.md"
BASH = shtools.bash()

# Ubuntu 26.04's /etc/chrony/chrony.conf, as the package ships it (comments cut).
UBUNTU_CONF = """\
confdir /etc/chrony/conf.d
sourcedir /run/chrony-dhcp
sourcedir /etc/chrony/sources.d
keyfile /etc/chrony/chrony.keys
driftfile /var/lib/chrony/chrony.drift
ntsdumpdir /var/lib/chrony
logdir /var/log/chrony
maxupdateskew 100.0
# This directive enables kernel synchronisation (every 11 minutes) of the
# real-time clock. Note that it can't be used along with the 'rtcfile' directive.
rtcsync
makestep 1 3
leapseclist /usr/share/zoneinfo/leap-seconds.list
"""
NOTE = "# BackOtter: the stick never sets the machine's RTC (docs/design/ro-boot.md)"


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def assignment(text, name):
    m = re.search(rf"^{name}=.*\n", text, re.M)
    assert m, f"no {name}="
    return m.group(0)


def mask_units(text):
    m = re.search(r"^MASK_UNITS=\((.*?)^\)", text, re.M | re.S)
    assert m, "no MASK_UNITS"
    return [w for line in m.group(1).splitlines() for w in line.split("#")[0].split()]


@unittest.skipUnless(BASH, "no bash 4.4 or later")
class NoRtcSync(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-f20-rtc-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root = self.t / "root"
        self.chrony = self.root / "etc" / "chrony"
        text = BUILD.read_text()
        self.script = ('set -euo pipefail\n'
                       'die() { echo "build-backotter-layer: $*" >&2; exit 1; }\n'
                       'log() { echo "$*"; }\n'
                       + assignment(text, "RTC_DIRECTIVES") + function(text, "rtc_lines")
                       + function(text, "no_rtc_sync") + f'no_rtc_sync "{self.root}"\necho done\n')

    def run_it(self):
        return subprocess.run([BASH, "-c", self.script], capture_output=True, text=True)

    def write(self, rel, text, mode=0o644):
        p = self.chrony / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        os.chmod(p, mode)
        return p

    def test_ubuntus_rtcsync_is_commented_out_and_nothing_else_changes(self):
        conf = self.write("chrony.conf", UBUNTU_CONF)
        keys = self.write("chrony.keys", "1 SHA256 HEX:00\n", 0o640)
        ino = conf.stat().st_ino
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("done\n"))
        self.assertIn("== RTC: chrony keeps NTP, with no rtcsync, rtcfile, rtcautotrim (1 file(s) changed); "
                      "systemd-timesyncd masked", r.stdout)
        self.assertEqual(conf.read_text(), UBUNTU_CONF.replace("\nrtcsync\n", f"\n{NOTE}\n#rtcsync\n"))
        # Rewritten in place: the same file, its mode kept; the others untouched.
        self.assertEqual((conf.stat().st_ino, stat.S_IMODE(conf.stat().st_mode)), (ino, 0o644))
        self.assertEqual((keys.read_text(), stat.S_IMODE(keys.stat().st_mode)), ("1 SHA256 HEX:00\n", 0o640))
        self.assertEqual(sorted(p.name for p in self.chrony.iterdir()), ["chrony.conf", "chrony.keys"])

    def test_every_file_and_spelling_and_the_rtc_writing_directives(self):
        self.write("chrony.conf", UBUNTU_CONF)
        d = self.write("conf.d/local.conf", "  RTCSync\nrtcfile /var/lib/chrony/rtc\n"
                                            "RtcAutoTrim 30\nrtcdevice /dev/rtc0\nrtconutc\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("(2 file(s) changed)", r.stdout)
        self.assertEqual(d.read_text(), f"{NOTE}\n#  RTCSync\n{NOTE}\n#rtcfile /var/lib/chrony/rtc\n"
                                        f"{NOTE}\n#RtcAutoTrim 30\nrtcdevice /dev/rtc0\nrtconutc\n")

    def test_a_second_run_changes_nothing(self):
        conf = self.write("chrony.conf", UBUNTU_CONF)
        self.assertEqual(self.run_it().returncode, 0)
        once = conf.read_text()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("(0 file(s) changed)", r.stdout)
        self.assertEqual(conf.read_text(), once)

    def test_lookalikes_and_comments_stay(self):
        text = "# rtcsync\n! rtcsync\nrtcsyncs\nmakestep 1 3\n"
        conf = self.write("chrony.conf", text)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(conf.read_text(), text)

    def test_settings_from_outside_etc_chrony_are_refused(self):
        for line in ("include /usr/lib/chrony/*.conf", "confdir /etc/chrony/conf.d /usr/share/chrony",
                     "CONFDIR /run/chrony.d"):
            with self.subTest(line=line):
                self.write("chrony.conf", line + "\nrtcsync\n")
                r = self.run_it()
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn("chrony.conf reads settings from outside /etc/chrony", r.stderr)
                self.assertNotIn("done", r.stdout)

    def test_a_symbolic_link_in_etc_chrony_is_refused(self):
        self.write("chrony.conf", UBUNTU_CONF)
        (self.chrony / "conf.d").mkdir()
        os.symlink("/etc/elsewhere.conf", self.chrony / "conf.d" / "x.conf")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("/etc/chrony holds symbolic links", r.stderr)

    def test_a_base_without_chrony(self):
        (self.root / "etc").mkdir(parents=True)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("== RTC: no chrony.conf; systemd-timesyncd masked", r.stdout)

    def test_rtc_lines_names_what_is_left(self):
        self.write("chrony.conf", UBUNTU_CONF)
        text = BUILD.read_text()
        src = (assignment(text, "RTC_DIRECTIVES") + function(text, "rtc_lines")
               + f'rtc_lines "{self.root}"; rtc_lines "{self.t}/none"\n')
        r = subprocess.run([BASH, "-c", src], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, "/etc/chrony/chrony.conf:11:rtcsync\n"), r.stderr)


class Wiring(unittest.TestCase):

    def test_timesyncd_is_masked_and_checked(self):
        text = BUILD.read_text()
        self.assertIn("systemd-timesyncd.service", mask_units(text))
        self.assertIn('for u in "${MASK_UNITS[@]}"; do\n'
                      '    [[ $(in_root systemctl is-enabled "$u" 2>/dev/null || true) == masked ]] ||', text)

    def test_the_full_build_runs_no_rtc_sync_before_its_checks(self):
        text = BUILD.read_text()
        self.assertEqual(text.count('\nno_rtc_sync "$root"\n'), 1)
        i = text.index('\nno_rtc_sync "$root"\n')
        self.assertLess(text.index('in_root systemctl mask "${MASK_UNITS[@]}"'), i)
        self.assertLess(i, text.index("# --- Checks ---"))
        # After the packages are in (chrony's conffile is the base's or theirs) and after
        # stick/layer's files are copied (none of them may bring an rtcsync back).
        self.assertLess(text.index('install -D -o root -g root -m "$mode" "$f" "$root/$rel"'), i)

    def test_a_refresh_reports_a_parent_that_still_syncs(self):
        text = BUILD.read_text()
        r = text[text.index("if [[ -n $REFRESH_FROM ]]; then\n    pdir="):]
        r = r[:r.index("\nfi\n")]
        self.assertIn('rtc=$(rtc_lines "$root")', r)
        self.assertIn("a full layer build stops it (no_rtc_sync)", r)

    def test_ro_boot_records_the_choice(self):
        doc = RO_BOOT.read_text()
        self.assertIn("## The RTC (2026-12-23)", doc)
        self.assertNotIn("It needs a choice: no `rtcsync`, or no NTP.", doc)
        follow = doc[doc.index("## Follow-ups, not in this change"):]
        self.assertNotIn("rtcsync", follow[:follow.index("###")])


if __name__ == "__main__":
    unittest.main()
