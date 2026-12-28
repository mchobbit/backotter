"""testvm/list-decisions: every design decision marked in the source has a name of its own
and says who decided it."""

import os
import shutil
import subprocess
import tempfile
import unittest

ROOT = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../.."))
SCRIPT = os.path.join(ROOT, "testvm/list-decisions")
# In two parts, so that the script doesn't list this file.
D = "DECISION" + "(%s): "


def git(top, *args):
    return subprocess.run(["git", "-C", top] + list(args), capture_output=True, text=True)


class ListDecisions(unittest.TestCase):
    def listed(self, files, *args):
        """The script's answer in a repository of its own that holds FILES."""
        top = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, top)
        os.mkdir(os.path.join(top, "testvm"))
        shutil.copy(SCRIPT, os.path.join(top, "testvm"))
        for name, text in files.items():
            with open(os.path.join(top, name), "w") as f:
                f.write(text)
        git(top, "init", "-q")
        git(top, "add", "-A")
        return subprocess.run([os.path.join(top, "testvm/list-decisions")] + list(args), capture_output=True, text=True)

    @unittest.skipUnless(git(ROOT, "rev-parse", "HEAD").returncode == 0, "not a git checkout")
    def test_this_tree(self):
        r = subprocess.run([SCRIPT], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("  bs1-strict-layout: ", r.stdout)

    def test_lines_are_joined_and_cut_at_the_end(self):
        r = self.listed({
            "a.rs": "fn f() {\n    // " + D % "one" + "this\n    // way. Alternative: that. User,\n    // 2026-12-25.\n    // More.\n}\n",
            "b.json": '{"why": "' + D % "two" + 'yes. Alternative: no. Default, not asked. More."}\n',
        })
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(r.stdout, "a.rs:2  one: this way. Alternative: that. User, 2026-12-25.\n"
                                   "b.json:1  two: yes. Alternative: no. Default, not asked.\n")

    def test_a_name_filters(self):
        r = self.listed({"a.sh": "# " + D % "one" + "a. Default, not asked.\n# " + D % "two" + "b. Default, not asked.\n"}, "tw")
        self.assertEqual((r.returncode, r.stdout), (0, "a.sh:2  two: b. Default, not asked.\n"))

    def test_one_name_with_two_texts(self):
        same = "# " + D % "one" + "a. Default, not asked.\n"
        self.assertEqual(self.listed({"a.sh": same, "b.sh": same}).returncode, 0)
        r = self.listed({"a.sh": same, "b.sh": same.replace("a.", "b.")})
        self.assertEqual(r.returncode, 1)
        self.assertIn("b.sh:1: one: another text than at a.sh:1", r.stderr)

    def test_no_word_of_who_decided(self):
        r = self.listed({"a.sh": "# " + D % "one" + "a. Alternative: b.\nx=1\n"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("a.sh:1: one: no ", r.stderr)


if __name__ == "__main__":
    unittest.main()
