"""bs1-manifest's rows for odd file names and link targets: a tab, a newline,
a carriage return, a backslash, bytes that aren't UTF-8, a leading space or
dash, 255-byte names, emoji, 1000-byte link targets.  The BackShot1 run on
the A100 (sparky-8.4-20261220-050955) made them on purpose, and verify's
compare stopped at "tab<TAB>name" (int('name', 8)).  A free-text field that
needs it is written escaped (ESCAPED, field/unfield), the rest byte for byte
as before; a baseline written before that (raw) is still read, a row spread
over lines or with a path's tabs found by its mode and number fields
(_parse, _raw_rows).  No root, no VM."""

import contextlib
import io
import os
import shutil
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_manifest as T  # noqa: E402  (its root guard and loader)

M = T.M

# (name, as bytes) on the tree; each made where the filesystem takes it.
NAMES = [b"tab\tname", b"new\nline", b"cr\rname", b"crlf\r\nname", b"back\\slash", b"back\\tnot",
         b"\xff\xfebytes", b" lead", b"-dash", b"e" * 255, "emoji\U0001F600".encode(), b"\nstart",
         b"end\n", b"multi\t\n\t\nx", b"\t0o100644\t0", b"plain"]
# (name, target) of each symlink.
LINKS = [(b"long", b"t" * 1000), (b"lnk\ttab", b"a\tb\nc"), (b"lnk-nl", b"one\ntwo"), (b"lnk-dash", b"x\t-\ny"),
         (b"lnk-bs", b"p\\q\\t"), (b"lnk-crlf", b"a\r\nb"), (b"lnk\nname", b"/abs/target"), (b"lnk-ff", b"\xff/x")]


def xattrs_off():
    """The attributes column as on a system without them (a Mac's tmp dir)."""
    return contextlib.nullcontext() if hasattr(os, "listxattr") else mock.patch.object(M, "xattrs", lambda p: "-")


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        self.root.mkdir()
        self.made = []

    def make(self, names=NAMES, links=LINKS, odd_dir=True):
        r = os.fsencode(self.root)
        for n in names:
            try:
                with open(os.path.join(r, n), "wb") as f:
                    f.write(b"x" + n)
                self.made.append(n)
            except OSError:
                pass                         # a filesystem that won't have it
        d = os.path.join(r, b"dir\twith\nboth")
        try:
            if odd_dir:
                os.mkdir(d)
                with open(os.path.join(d, b"in\nside"), "wb") as f:
                    f.write(b"y")
                os.symlink(b"../plain", os.path.join(d, b"up"))
                self.made += [b"dir\twith\nboth", b"dir\twith\nboth/in\nside", b"dir\twith\nboth/up"]
        except OSError:
            pass
        for n, target in links:
            try:
                os.symlink(target, os.path.join(r, n))
                self.made.append(n)
            except OSError:
                pass
        if names is NAMES:
            self.assertIn(b"tab\tname", self.made)
            self.assertIn(b"new\nline", self.made)

    def manifest(self, name, old=False):
        """The tree's manifest; OLD: as written before the escapes (each
        field raw)."""
        out = self.t / name
        with xattrs_off(), (mock.patch.object(M, "field", lambda v: v) if old else contextlib.nullcontext()):
            M.write(str(self.root), str(out))
        return out

    def compare(self, a, b):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def expected(self):
        """{rel: (mode, link target or None)} of the tree, as str (os.fsdecode)."""
        got = {}
        r = os.fsencode(self.root)
        for n in self.made:
            p = os.path.join(r, n)
            st = os.lstat(p)
            got[os.fsdecode(n)] = (st.st_mode, os.fsdecode(os.readlink(p)) if stat.S_ISLNK(st.st_mode) else None)
        return got

    def check_rows(self, rows):
        for rel, (mode, target) in self.expected().items():
            self.assertIn(rel, rows, sorted(rows))
            self.assertEqual(int(rows[rel][0], 8), mode, rel)
            if target is not None:
                self.assertEqual(rows[rel][5], target, rel)
        self.assertEqual(len(rows), len(self.made), sorted(rows))


class Fields(unittest.TestCase):
    def test_ordinary_fields_as_they_are(self):
        for v in ("usr/bin/ls", "back\\slash", "a\\tb", "dev-disk-by\\x2dlabel.mount", " lead", "-dash", "\udcff\udcfe",
                  "emoji\U0001F600", "-", "security.selinux=c3lz", "alias:usr/lib", "/abs/target", "/x//bs1-esc/"):
            self.assertEqual(M.field(v), v)
            self.assertEqual(M.unfield(v), v)

    def test_odd_fields_round_trip(self):
        for v in ("tab\tname", "new\nline", "cr\rname", "\t\n\r\\", "a\\\tb", "x\\\n", "//bs1-esc/", "//bs1-esc/a\\tb",
                  "e" * 255 + "\n", "\udcff\t\udcfe"):
            f = M.field(v)
            self.assertTrue(f.startswith(M.ESCAPED), v)
            self.assertNotRegex(f, r"[\t\n\r]")
            self.assertEqual(M.unfield(f), v)

    def test_shown_in_a_report_on_one_line(self):
        self.assertEqual(M.shown("usr/bin/ls"), "usr/bin/ls")
        self.assertEqual(M.shown("back\\slash"), "back\\slash")
        self.assertEqual(M.shown("new\nline"), "'new\\nline'")


class RoundTrip(Base):
    def test_every_odd_name_and_target_read_back(self):
        self.make()
        out = self.manifest("new.tsv")
        text = out.read_bytes()
        # One line a row: no raw tab but the separators, no CR.
        self.assertNotIn(b"\r", text)
        lines = text.split(b"\n")[:-1]
        self.assertEqual(len(lines), len(self.made))
        for line in lines:
            self.assertIn(line.count(b"\t"), (7, 9), line)
        rows, _ = M.read(str(out))
        self.check_rows(rows)

    def test_ordinary_rows_byte_for_byte_as_before(self):
        self.make(names=[b"plain", b"back\\slash", b" lead", b"-dash", b"\xff\xfebytes", "emoji\U0001F600".encode()],
                  links=[(b"long", b"t" * 1000), (b"lnk-bs", b"p\\q\\t")], odd_dir=False)
        self.assertEqual(self.manifest("new.tsv").read_bytes(), self.manifest("old.tsv", old=True).read_bytes())

    def test_same_tree_compares_the_same(self):
        self.make()
        a, b = self.manifest("a.tsv"), self.manifest("b.tsv")
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"files compared: {len(self.made)}", out)

    def test_a_change_is_one_report_line(self):
        self.make()
        a = self.manifest("a.tsv")
        with open(os.path.join(os.fsencode(self.root), b"new\nline"), "ab") as f:
            f.write(b"more")
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: 'new\\nline'\n", out)
        self.assertEqual(out.count("\nchanged: '"), 1, out)


class OldBaseline(Base):
    """A baseline from before the escapes: its fields raw."""

    def test_old_baseline_reads_as_the_tree(self):
        self.make()
        rows, _ = M.read(str(self.manifest("old.tsv", old=True)))
        self.check_rows(rows)

    def test_old_against_new_the_same(self):
        """The A100's run: its baseline old, verify's manifest-after new."""
        self.make()
        old, new = self.manifest("old.tsv", old=True), self.manifest("new.tsv")
        for a, b in ((old, new), (new, old), (old, old)):
            rc, out = self.compare(a, b)
            self.assertEqual(rc, 0, out)
            self.assertIn(f"files compared: {len(self.made)}", out)
            self.assertNotIn("unreadable", out)

    def test_hand_written_old_rows(self):
        """As the A100's baseline has them: a tab name, a newline name, a
        literal backslash, a CR, and the rows around them."""
        reg = "\t0o100644\t0\t0\t1\t1797745662889596718\t2d71\tsecurity.selinux=c3lz\t-\t0x0"
        lnk = "\t0o120777\t0\t0\t3\t1797745662889596718\t"
        (self.t / "old.tsv").write_bytes("".join([
            "bin" + reg + "\n",
            "tab\tname" + reg + "\n",
            "new\nline" + reg + "\n",
            "back\\tslash" + reg + "\n",
            "cr\rname" + reg + "\n",
            "lnk" + lnk + "a\tb\nc\t-\n",
            "lnk2" + lnk + "x\t-\ny\t-\n",
            "\nstart" + reg + "\n",
            "zz\t0o40755\t0\t0\t4096\t1\t-\t-\n",
        ]).encode("utf-8", "surrogateescape"))
        rows, _ = M.read(str(self.t / "old.tsv"))
        self.assertEqual(sorted(rows), sorted(["bin", "tab\tname", "new\nline", "back\\tslash", "cr\rname", "lnk", "lnk2", "\nstart", "zz"]))
        self.assertEqual(rows["tab\tname"][5], "2d71")
        self.assertEqual(rows["lnk"][5:7], ["a\tb\nc", "-"])
        self.assertEqual(rows["lnk2"][5:7], ["x\t-\ny", "-"])
        self.assertEqual(rows["zz"][0], "0o40755")

    def test_tab_dash_newline_in_a_path_not_taken_into_the_row_before(self):
        """A path holding TAB - LF after a directory or a symlink: its first
        line would pass for the rest of that row's extra field ("-" as its
        attributes).  A directory's extra never holds a tab; a symlink's
        target is as long as its size."""
        reg = "\t0o100644\t0\t0\t1\t1\t2d71\t-\t-\t0x0"
        (self.t / "old.tsv").write_bytes("".join([
            "plain" + reg + "\n",
            "d\t0o40755\t0\t0\t4096\t1\t-\t-\n",
            "n\t-\nx" + reg + "\n",
            "l\t0o120777\t0\t0\t3\t1\tabc\t-\n",
            "r\t-\ny" + reg + "\n",
            "l2\t0o120777\t0\t0\t5\t1\tx\t-\n",
            "y\t-\n",
        ]).encode())
        rows, _ = M.read(str(self.t / "old.tsv"))
        self.assertEqual(sorted(rows), ["d", "l", "l2", "n\t-\nx", "plain", "r\t-\ny"])
        self.assertEqual(rows["d"][5:7], ["-", "-"])
        self.assertEqual(rows["l"][5:7], ["abc", "-"])
        # Its size says the target goes on: x TAB - LF y.
        self.assertEqual(rows["l2"][5:7], ["x\t-\ny", "-"])

    def test_format_by_regular_files(self):
        """Symlinks whose targets end in a newline have seven fields on
        their first line; the regular files say the attributes column is
        there."""
        lnk = "\t0o120777\t0\t0\t2\t1\t"
        (self.t / "old.tsv").write_bytes("".join(
            [f"l{i}{lnk}\n" + "a\t-\n" for i in range(5)] + ["f\t0o100644\t0\t0\t1\t1\t2d71\t-\t-\t0x0\n"]).encode())
        rows, _ = M.read(str(self.t / "old.tsv"))
        self.assertEqual(rows["l0"][5:7], ["\na", "-"])
        self.assertEqual(rows["f"][5:], ["2d71", "-", "-", "0x0"])
        self.assertEqual(len(rows), 6)

    def test_before_the_attributes_column(self):
        """Seven fields a row (2026-11-08)."""
        (self.t / "old.tsv").write_text("".join([
            "bin\t0o40755\t0\t0\t4096\t1\t-\n",
            "tab\tname\t0o100644\t0\t0\t1\t1\t2d71\n",
            "new\nline\t0o100644\t0\t0\t1\t1\t2d71\n",
            "lnk\t0o120777\t0\t0\t3\t1\tt\tx\n",
        ]))
        rows, _ = M.read(str(self.t / "old.tsv"))
        self.assertEqual(rows["tab\tname"], ["0o100644", "0", "0", "1", "1", "2d71"])
        self.assertEqual(rows["new\nline"][5], "2d71")
        self.assertEqual(rows["lnk"][5], "t\tx")
        self.assertEqual(len(rows), 4)

    def test_a_line_no_row_explains_is_said(self):
        (self.t / "bad.tsv").write_text("bin\t0o40755\t0\t0\t4096\t1\t-\t-\nno row here\n")
        with self.assertRaisesRegex(ValueError, "line 2 isn't a manifest row"):
            M.read(str(self.t / "bad.tsv"))
        bad = []
        rows, _ = M.read(str(self.t / "bad.tsv"), bad)
        self.assertEqual((list(rows), bad), (["bin"], [(2, "no row here")]))
        (self.t / "good.tsv").write_text("bin\t0o40755\t0\t0\t4096\t1\t-\t-\n")
        rc, out = self.compare(self.t / "bad.tsv", self.t / "good.tsv")
        self.assertEqual(rc, 1, out)
        self.assertIn("unreadable: ", out)
        self.assertIn("line 2: 'no row here'", out)

    def test_attributes_it_cant_read_as_before(self):
        """A row whose attributes column isn't NAME=VALUE pairs (a name with
        a comma) is taken as split, as before: not joined with the next."""
        text = ("odd\t0o40755\t0\t0\t4096\t1\t-\tuser.a,b\n"
                "bin\t0o40755\t0\t0\t4096\t1\t-\t-\n")
        (self.t / "m.tsv").write_text(text)
        rows, _ = M.read(str(self.t / "m.tsv"))
        self.assertEqual(rows, {"odd": ["0o40755", "0", "0", "4096", "1", "-", "user.a,b"], "bin": ["0o40755", "0", "0", "4096", "1", "-", "-"]})

    def test_first_rows_kept(self):
        (self.t / "m.tsv").write_text("/ostree-default\tabc.0\n" "tab\tname\t0o100644\t0\t0\t1\t1\t2d71\t-\t-\t0x0\n")
        rows, default = M.read(str(self.t / "m.tsv"))
        self.assertEqual((list(rows), default), (["tab\tname"], "abc.0"))


if __name__ == "__main__":
    unittest.main()
