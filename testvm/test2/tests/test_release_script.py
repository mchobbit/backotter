"""stick/release_script.py: a release's list in a copy of the script backotter-get
(docs/design/distribution.md, "Built (DI4)").  No host is needed.

The tool runs from a tree of its own, beside a stand-in script of a few lines; the last test reads
this tree's own script, and the lines' form in backup/src/release/mod.rs, which writes them too.
"""

import json
import os
import re
import subprocess
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_release_manifest as RM  # noqa: E402
from test_release_manifest import DATE, REPO, rd, sha, wr  # noqa: E402

TOOL = os.path.join(REPO, "stick", "release_script.py")
OWN = os.path.join(REPO, "stick", "backotter-get.sh")
BEGIN = "# RELEASE LINES: begin (stick/release_script.py fills this in; the copy in the bundle and the packages has none)\n"
OPEN, END = "release_lines() {\n    cat <<'END_RELEASE'\n", "END_RELEASE\n}\n# RELEASE LINES: end\n"
STAND_IN = f"#!/bin/sh\n# A stand-in.\n{BEGIN}{OPEN}{END}release_lines\n"


class Script(RM.ToolCase):
    def setUp(self):
        super().setUp()
        self.script_tool = os.path.join(self.t, "tree", "stick", "release_script.py")
        self.sh = os.path.join(self.t, "tree", "stick", "backotter-get.sh")
        wr(self.script_tool, rd(TOOL))
        wr(self.sh, STAND_IN)
        self.fill()
        self.doc = self.made()
        self.site = os.path.join(self.t, "sh")

    def fills(self, doc=None, out=None):
        if doc is not None:
            wr(self.out, doc if isinstance(doc, (str, bytes)) else json.dumps(doc))
        return subprocess.run([sys.executable, self.script_tool, "--manifest", self.out, "--out", out or self.site],
                              capture_output=True, text=True, timeout=60)

    def refused(self, *texts, doc=None):
        r = self.fills(doc)
        self.assertEqual((r.returncode, r.stdout), (2, ""), r.stderr)
        for x in texts:
            self.assertIn(x, r.stderr)
        self.assertFalse(os.path.lexists(self.site))

    def want(self, doc):
        """As for_scripts writes them (the test at the end holds that to this)."""
        rows = [f"release {doc['number']} {doc['version']} {doc['date']}"]
        for f in doc["files"]:
            rows.append(" ".join(["file"] + [str(f[k]) for k in ("kind", "platform", "arch", "version", "size", "sha256", "name", "url")]))
        return "".join(x + "\n" for x in rows + [f"no-image {a}" for a in doc["no_image"]])

    def test_the_list(self):
        r = self.fills()
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        data = rd(self.site)
        self.assertEqual(r.stdout, f"{self.site}: {sha(data)}\n")
        self.assertEqual(data.decode(), STAND_IN.replace(OPEN + END, OPEN + self.want(self.doc) + END))
        # The script prints them: they are text to sh, not commands.
        said = subprocess.run(["sh", self.site], capture_output=True, text=True, check=True).stdout
        self.assertEqual(said, self.want(self.doc))
        self.assertEqual(said.splitlines()[0], f"release 1 0.3.0 {DATE}")
        self.assertEqual(len([x for x in said.splitlines() if x.startswith("file ")]), 5)
        # The same bytes again; other bytes are never put over it.
        other = self.site + "2"
        self.assertEqual((self.fills(out=other).returncode, rd(other)), (0, data))
        self.assertEqual(self.fills().returncode, 0)
        self.doc["number"] = 2
        r = self.fills(self.doc)
        self.assertEqual((r.returncode, "is there already, with other bytes" in r.stderr, rd(self.site)), (2, True, data))

    def test_no_image(self):
        self.doc["no_image"] = ["arm64"]
        self.assertEqual(self.fills(self.doc).returncode, 0)
        self.assertIn("\nno-image arm64\nEND_RELEASE\n", rd(self.site).decode())

    def test_not_a_manifest(self):
        for doc in ("", "{", "[]", "{}", b"\xff", {**self.doc, "format": "x"}, {**self.doc, "schema": 2}, {**self.doc, "files": [1]},
                    {k: v for k, v in self.doc.items() if k != "no_image"}):
            with self.subTest(doc=str(doc)[:40]):
                self.refused("this isn't a backotter-release manifest of schema 1", doc=doc)

    def test_each_field_is_held_to_its_form(self):
        """Every reason in one go, and nothing that sh could read as its own gets through."""
        def changed(n, **kw):
            files = [dict(f) for f in self.doc["files"]]
            files[n].update(kw)
            return {**self.doc, "files": files}
        name = self.doc["files"][0]["name"]
        for doc, say in ((changed(0, name="x; rm -rf /"), "isn't the name of its"), (changed(0, name="../" + name), "isn't the name of its"),
                         (changed(0, name=name + "\nEND_RELEASE"), "isn't the name of its"), (changed(0, name=1), "isn't the name of its"),
                         (changed(0, version="0.2.0"), "isn't the name of its"), (changed(0, arch="arm64"), "isn't the name of its"),
                         (changed(0, url="https://example.org/" + name), "'s address is"), (changed(0, size="5"), "'s size is"),
                         (changed(0, size=0), "'s size is"), (changed(0, size=True), "'s size is"), (changed(0, size=2 << 30), "'s size is"),
                         (changed(0, sha256="a" * 63), "not a SHA-256"), (changed(0, sha256="a" * 64 + "\n"), "not a SHA-256"),
                         ({**self.doc, "files": self.doc["files"] * 2}, "is listed twice"), ({**self.doc, "files": []}, "it lists no file"),
                         ({**self.doc, "number": 0}, "its number is"), ({**self.doc, "version": "0.3"}, "its version is"),
                         ({**self.doc, "date": "today\nx"}, "its date is"), ({**self.doc, "no_image": ["$(id)"]}, "its no_image is")):
            with self.subTest(say=say):
                self.refused(say, doc=doc)
        self.refused("its number is", "its date is", "its no_image is", doc={**self.doc, "number": None, "date": None, "no_image": 1})

    def test_the_block(self):
        for script in ("#!/bin/sh\n", STAND_IN * 2, STAND_IN.replace(OPEN, OPEN + "release 1 0.2.0\n"), STAND_IN.replace(END, ""),
                       STAND_IN.replace(END, "END_RELEASE\n}\n")):
            with self.subTest(script=script):
                wr(self.sh, script)
                self.refused("must have one block of release lines, with nothing in it")

    def test_a_file_that_isnt_there(self):
        os.remove(self.out)
        self.assertEqual(self.fills().returncode, 1)

    def test_the_same_form_as_bko_backup(self):
        rs = rd(os.path.join(REPO, "backup", "src", "release", "mod.rs")).decode().split("fn for_scripts", 1)[1].split("\n}\n", 1)[0]
        self.assertIn('"release {} {} {}\\n"', rs)
        self.assertIn('"file {} {} {} {} {} {} {} {}"', rs)
        self.assertIn('"no-image {arch}"', rs)
        fields = re.findall(r"\bf\.([a-z0-9_]+)", rs)
        self.assertEqual(fields, ["kind", "platform", "arch", "version", "size", "sha256", "name", "url"])

    def test_the_real_script(self):
        wr(self.sh, rd(OWN))
        self.assertEqual(self.fills().returncode, 0)
        self.assertEqual(subprocess.run(["sh", "-n", self.site]).returncode, 0)
        self.assertEqual(rd(self.site).replace(self.want(self.doc).encode(), b""), rd(OWN))


if __name__ == "__main__":
    unittest.main()
