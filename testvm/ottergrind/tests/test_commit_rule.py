"""The commit rule of the three grind scripts, its shell line run as written: it commits under the lock,
and with another session's merge, cherry-pick or revert open it commits nothing and gives the lock back.
In a scratch repository and in a worktree of it."""
import os
import re
import subprocess
import tempfile
import unittest

TESTVM = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = ("ottergrind/ottergrind1.js", "ottergrind/ottergrind2.js", "rescuegrind/rescuegrind1.js")
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
ENV.update({f"GIT_{who}_{what}": "t@t" for who in ("AUTHOR", "COMMITTER") for what in ("NAME", "EMAIL")}, GIT_EDITOR="true")


def rule(script):
    with open(os.path.join(TESTVM, script), encoding="utf-8") as f:
        found = re.findall(r"until mkdir /tmp/bko-commit\.lock .*?; rmdir /tmp/bko-commit\.lock(?= )", f.read())
    assert len(found) == 1, (script, found)
    return found[0]


class CommitRule(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.lock, self.repo, self.wt = (os.path.join(tmp.name, n) for n in ("lock", "repo", "wt"))
        self.git(tmp.name, "init", "-q", "repo")
        self.git(self.repo, "checkout", "-q", "-b", "one")
        for text, branch in (("0", None), ("1", None), ("2", "two")):
            if branch:
                self.git(self.repo, "checkout", "-q", "-b", branch, "HEAD~1")
            self.put(self.repo, text)
            self.git(self.repo, "add", "f")
            self.git(self.repo, "commit", "-q", "-m", text)
        self.git(self.repo, "worktree", "add", "-q", "-b", "three", self.wt, "one")

    def put(self, top, text):
        with open(os.path.join(top, "f"), "w") as f:
            f.write(text + "\n")

    def git(self, top, *args, rc=0):
        p = subprocess.run(["git", "-C", top, *args], env=ENV, capture_output=True, text=True)
        self.assertEqual(p.returncode, rc, p.stdout + p.stderr)
        return p.stdout.strip()

    def follow(self, script, top):
        """The rule's line with something staged, from another directory: its output and whether it committed."""
        line = rule(script).replace("/tmp/bko-commit.lock", self.lock).replace("${REPO}", top)
        line = line.replace("git commit ...", f"git -C {top} commit -q -m mine")
        before = self.git(top, "rev-parse", "HEAD")
        p = subprocess.run(["bash", "-c", line], env=ENV, capture_output=True, text=True, timeout=30, cwd="/")
        self.assertFalse(os.path.exists(self.lock), "the lock is still held")
        return p.stdout, self.git(top, "rev-parse", "HEAD") != before

    def test_commits_when_nothing_is_open(self):
        for script in SCRIPTS:
            for i, top in enumerate((self.repo, self.wt)):
                with self.subTest(script=script, top=os.path.basename(top)):
                    self.put(top, script + str(i))
                    self.git(top, "add", "f")
                    self.assertEqual(self.follow(script, top), ("", True))

    def test_stops_in_an_open_merge(self):
        for top, word, other in ((self.repo, "merge", "one"), (self.wt, "merge", "two"), (self.wt, "cherry-pick", "two"),
                                 (self.repo, "revert", "one~1")):
            for script in SCRIPTS:
                with self.subTest(script=script, top=os.path.basename(top), word=word):
                    self.git(top, word, *(["--no-edit"] if word == "revert" else []), other, rc=1)
                    self.put(top, "resolved")
                    self.git(top, "add", "f")
                    out, committed = self.follow(script, top)
                    self.assertFalse(committed)
                    self.assertIn("NOT COMMITTED", out)
                    self.git(top, word, "--abort")


if __name__ == "__main__":
    unittest.main()
