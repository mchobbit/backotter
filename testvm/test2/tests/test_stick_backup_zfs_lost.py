"""bko-stick-backup when the installed system's zfs failed or hung in the dump
(storage.zfs.tools.error, which bko-holt load refuses): the script's own lines,
run alone.  A machine without ZFS, or with one that answers, sees no change."""

import json
import re
import subprocess
import unittest

from test_stick_backup_stacks import BASH, SCRIPT, LibBase, function

ERROR = "ZFS pools are imported, but `zfs list` failed, so the dump records none of their datasets"
HEALTHY = [
    {"storage": {"zfs": {"tools": None}}},
    {"storage": {"zfs": {"tools": {"imported_pools": [{"name": "rpool"}], "datasets": []}}}},
    {"storage": {}},
    {},
]
# (RAW_DIRTY to RESTORE: what finish reads besides in the tree where dump marks
# what a restore refuses by itself, so that these run there too.)
FINISH = """RAW_DIRTY=no LEFT=() GAPS=() LEFT_EMPTY=() PARTIAL_UNNAMED=no RESTORE=
OWN_MNT=no S0_PENDING=no HDR_DIR= STICK= PW= PW_OURS=no POWEROFF=yes EXCL=() DEGRADED=() STACKED=no
SNAP_ID=abc SNAP_CHECKED=yes PARTIAL=0 LEFT_OUT=0 NO_IGNORE=0 NAME=BKOBACKUP STAMP=s MDIR= WROTE=yes
sync() { :; }
systemctl() { echo "systemctl $*"; }
"""


@unittest.skipUnless(BASH, "needs bash")
class ZfsLost(LibBase):
    def lines(self, start, end):
        t = SCRIPT.read_text()
        m = re.search(rf"^{start}.*?{end}\n", t, re.M | re.S)
        self.assertTrue(m, f"no {start} in bko-stick-backup")
        return m.group(0)

    def lost(self, layout):
        """What the script takes from LAYOUT as the reason."""
        (self.t / "work" / "layout.json").write_text(json.dumps(layout))
        r = self.run_bash('die() { echo "DIED: $*"; exit 1; }\n' +
                          self.lines(r"ZFS_LOST=\$\(python3", "the layout's ZFS section\"") + 'echo "[$ZFS_LOST]"')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout.split("REASON=")[0].strip()

    def test_read_off_the_layout(self):
        self.assertEqual(self.lost({"storage": {"zfs": {"tools": {"error": ERROR}}}}), f"[{ERROR}]")
        for layout in HEALTHY:
            self.assertEqual(self.lost(layout), "[]", layout)
        # A layout that marks what a restore refuses is told by its marks.
        self.assertEqual(self.lost({"storage": {"zfs": {"tools": {"error": ERROR}}},
                                    "restore_refused": [{"text": ERROR}]}), "[]")

    def ends(self, lost, **over):
        """finish, as after a run made and checked: exit code, output, RESULT file."""
        v = {"RESULT": "PASS", "ON_STICK": "yes", **over}
        t = SCRIPT.read_text()
        fns = "".join(function(t, n) for n in ("partial_words", "partial_list", "partial_rest", "excl_text", "finish")
                      if f"\n{n}() {{" in t)
        r = self.run_bash(FINISH + f"ZFS_LOST='{lost}' " + " ".join(f"{k}={x}" for k, x in v.items()) + "; finish",
                          extra=fns)
        result = self.t / "work" / "RESULT"
        return r.returncode, r.stdout.split("REASON=")[0], result.read_text() if result.exists() else ""

    def test_never_a_plain_pass(self):
        rc, out, result = self.ends(ERROR)
        self.assertEqual(rc, 3, out)
        self.assertEqual(re.findall(r"RESULT: (\w+)", out), ["PARTIAL"], out)
        self.assertIn(f"WARNING: a restore will REFUSE this backup as it is: {ERROR}", out)
        self.assertIn("snapshot abc, tagged restore-refused", out)
        self.assertTrue(out.strip().splitlines()[-1].startswith("Done, but a restore will refuse this backup"), out)
        for no in ("REFUSED", "Done: the backup is checked", "systemctl poweroff", "couldn't be read whole"):
            self.assertNotIn(no, out)
        self.assertEqual(result.splitlines()[0], "PARTIAL")
        self.assertIn(f"\nrestore-refused\nit will refuse: {ERROR}\n", result)

    def test_with_unreadable_files_too(self):
        (self.t / "work" / "unreadable.txt").write_text("/x\tleft out: I/O error\n")
        rc, out, result = self.ends(ERROR, RESULT="PARTIAL", PARTIAL="1", LEFT_OUT="1")
        self.assertEqual((rc, re.findall(r"RESULT: (\w+)", out)), (3, ["PARTIAL"]), out)
        self.assertIn("/x: ", out)
        self.assertIn(f"WARNING: a restore will REFUSE this backup as it is: {ERROR}", out)
        self.assertEqual(result.splitlines()[0], "PARTIAL")

    def test_a_failed_run_stays_failed(self):
        rc, out, _ = self.ends(ERROR, RESULT="FAIL")
        self.assertEqual(rc, 1, out)
        self.assertIn("RESULT: FAIL", out)

    def test_no_change_without_it(self):
        rc, out, result = self.ends("")
        self.assertEqual(rc, 0, out)
        self.assertIn("RESULT: PASS", out)
        self.assertIn("Done: the backup is checked.  You can shut down and remove the stick.\nsystemctl poweroff", out)
        self.assertNotIn("restore will", out + result)
        self.assertEqual(result.splitlines()[0], "PASS")
        self.assertNotIn("refuse", result)

    def test_said_before_it_asks_and_tagged(self):
        t = SCRIPT.read_text()
        ways = {}
        for name, start, end, show in (
                ("confirm", r"    \[\[ -z \$ZFS_LOST \]\] \|\| printf", '"\\$ZFS_LOST"', ""),
                ("tags", r"\[\[ -z \$ZFS_LOST \]\] \|\| \{ opts", "\\}", '; echo "${opts[*]-} ${SNAPOPTS[*]-}"'),
                ("readme", r'    \[\[ -z \$ZFS_LOST \]\] \|\| echo "That backup', '"', "")):
            line = self.lines(start, end)
            ways[name] = t.index(line)
            for lost in (ERROR, ""):
                r = self.run_bash(f"opts=() SNAPOPTS=() ZFS_LOST='{lost}'\n{line.rstrip()}{show}")
                out = r.stdout.split("REASON=")[0].strip()
                self.assertEqual(r.stderr, "")
                if not lost:
                    self.assertEqual(out, "", name)
                elif name == "tags":
                    self.assertEqual(out, "--tag restore-refused --tag restore-refused")
                else:
                    self.assertIn(ERROR, out)
        self.assertLess(t.index("ZFS_LOST=$(python3"), ways["confirm"])
        self.assertLess(ways["confirm"], t.index("STEP=done RESULT=DRY"))
        self.assertLess(ways["tags"], t.index('\nbk=("${RUSTIC[@]}"'))

    def test_bash_reads_the_script(self):
        r = subprocess.run([BASH, "-n", str(SCRIPT)], capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stderr), (0, ""))


if __name__ == "__main__":
    unittest.main()
