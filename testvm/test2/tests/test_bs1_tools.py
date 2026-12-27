"""BackShot1's FreeBSD tool root (docs/design/freebsd-bs1.md, D5; bs1-tools
and bs1-tools-check): the ELF reading, the trim rule on a made-up pkg root,
the manifest and the stick's check of it, what the bs1 scripts import, and
the driver's `tools` and its checks before the stick's bash and to-stick.
No FreeBSD: the binaries are ELF files made here."""

import importlib.machinery
import importlib.util
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


T = load("bs1_tools", BS1 / "bs1-tools")


def elf(needed=(), runpath=None, cls=2, data=1):
    """A minimal ELF file: a .dynstr and a .dynamic with NEEDED (and a
    RUNPATH), found by the section headers, as a linker leaves them."""
    e = "<" if data == 1 else ">"
    strtab, ents = b"\0", []
    for n in needed:
        ents.append((1, len(strtab)))
        strtab += n.encode() + b"\0"
    if runpath:
        ents.append((29, len(strtab)))
        strtab += runpath.encode() + b"\0"
    ents.append((0, 0))
    if cls == 2:
        dynfmt, hdr, shfmt = e + "qQ", 64, e + "IIQQQQIIQQ"
    else:
        dynfmt, hdr, shfmt = e + "iI", 52, e + "IIIIIIIIII"
    dyn = b"".join(struct.pack(dynfmt, t, v) for t, v in ents)
    str_off, dyn_off = hdr, hdr + len(strtab)
    sh_off = dyn_off + len(dyn)
    shs = (struct.pack(shfmt, *[0] * 10)
           + struct.pack(shfmt, 0, 3, 0, 0, str_off, len(strtab), 0, 0, 1, 0)
           + struct.pack(shfmt, 0, 6, 0, 0, dyn_off, len(dyn), 1, 0, 8, struct.calcsize(dynfmt)))
    ident = b"\x7fELF" + bytes([cls, data, 1]) + b"\0" * 9
    shent = struct.calcsize(shfmt)
    if cls == 2:
        h = ident + struct.pack(e + "HHIQQQIHHHHHH", 3, 62, 1, 0, 0, sh_off, 0, 64, 56, 0, shent, 3, 0)
    else:
        h = ident + struct.pack(e + "HHIIIIIHHHHHH", 3, 3, 1, 0, 0, sh_off, 0, 52, 32, 0, shent, 3, 0)
    assert len(h) == hdr
    return h + strtab + dyn + shs


def put(root, rel, content=b"x\n", mode=0o644):
    p = Path(root) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(content if isinstance(content, bytes) else content.encode())
    p.chmod(mode)
    return p


def link(root, rel, target):
    p = Path(root) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    os.symlink(target, p)


PY = "usr/local/lib/python3.12"


def pkg_root(root):
    """A pkg --rootdir of bash and python3, as F7 saw one: gcc12 and
    binutils along, which nothing of the two loads."""
    put(root, "usr/local/bin/bash", elf(["libintl.so.8", "libncursesw.so.9", "libc.so.7"]), 0o755)
    put(root, "usr/local/bin/python3.12", elf(["libpython3.12.so.1.0", "libc.so.7"]), 0o755)
    link(root, "usr/local/bin/python3", "python3.12")
    put(root, "usr/local/bin/python3.12-config", "#!/bin/sh\n", 0o755)
    put(root, "usr/local/bin/ld.bfd", elf(["libbfd-2.40.so", "libc.so.7"]), 0o755)
    put(root, "usr/local/bin/gcc12", elf(["libc.so.7"]), 0o755)
    put(root, "usr/local/lib/libpython3.12.so.1.0", elf(["libintl.so.8", "libm.so.5", "libc.so.7"]))
    put(root, "usr/local/lib/libpython3.12.a", b"!<arch>\n")
    put(root, "usr/local/lib/libintl.so.8.4.2", elf(["libc.so.7"]))
    link(root, "usr/local/lib/libintl.so.8", "/usr/local/lib/libintl.so.8.4.2")     # absolute
    link(root, "usr/local/lib/libintl.so", "libintl.so.8")
    put(root, "usr/local/lib/libsqlite3.so.0.8.6", elf(["libm.so.5", "libc.so.7"]))
    link(root, "usr/local/lib/libsqlite3.so.0", "libsqlite3.so.0.8.6")
    put(root, "usr/local/lib/libffi.so.8", elf(["libc.so.7"]))
    put(root, "usr/local/lib/libbfd-2.40.so", elf(["libc.so.7"]))
    put(root, "usr/local/lib/gcc12/libstdc++.so.6", elf(["libc.so.7"]))
    put(root, "usr/local/include/python3.12/Python.h", "/* */\n")
    put(root, "usr/local/share/doc/bash/FAQ", "?\n")
    put(root, "usr/local/share/man/man1/bash.1.gz", b"\x1f\x8b")
    put(root, "var/db/pkg/local.sqlite", b"SQLite")
    put(root, "var/cache/pkg/bash.pkg", b"pkg")
    put(root, "usr/share/keys/pkg/trusted/k", "k\n")
    put(root, f"{PY}/os.py", "# os\n")
    put(root, f"{PY}/__pycache__/os.cpython-312.pyc", b"pyc")
    put(root, f"{PY}/__pycache__/os.cpython-312.opt-1.pyc", b"pyc1")
    put(root, f"{PY}/__pycache__/os.cpython-312.opt-2.pyc", b"pyc2")
    put(root, f"{PY}/json/__init__.py", "# json\n")
    put(root, f"{PY}/encodings/utf_8.py", "# utf_8\n")
    put(root, f"{PY}/test/test_os.py", "# test\n")
    put(root, f"{PY}/idlelib/idle.py", "# idle\n")
    put(root, f"{PY}/tkinter/__init__.py", "# tk\n")
    put(root, f"{PY}/ensurepip/_bundled/pip.whl", b"PK")
    put(root, f"{PY}/site-packages/pip/__init__.py", "# pip\n")
    put(root, f"{PY}/config-3.12/libpython3.12.a", b"!<arch>\n")
    put(root, f"{PY}/config-3.12/Makefile", "all:\n")
    d = f"{PY}/lib-dynload"
    # py312-sqlite3 (FreeBSD 15.1): the module in site-packages, a link to it
    # in lib-dynload.
    put(root, f"{PY}/site-packages/_sqlite3.cpython-312.so", elf(["libsqlite3.so.0", "libc.so.7"]))
    link(root, f"{d}/_sqlite3.cpython-312.so", "../site-packages/_sqlite3.cpython-312.so")
    put(root, f"{PY}/site-packages/_gdbm.cpython-312.so", elf(["libgdbm.so.6", "libc.so.7"]))
    link(root, f"{d}/_gdbm.cpython-312.so", "../site-packages/_gdbm.cpython-312.so")
    put(root, f"{d}/_ctypes.cpython-312.so", elf(["libffi.so.8", "libc.so.7"]))
    put(root, f"{d}/_ssl.cpython-312.so", elf(["libssl.so.35", "libcrypto.so.35", "libc.so.7"]))
    put(root, f"{d}/_tkinter.cpython-312.so", elf(["libtk86.so", "libc.so.7"]))
    put(root, f"{d}/_testcapi.cpython-312.so", elf(["libc.so.7"]))
    put(root, f"{d}/xxlimited.cpython-312.so", elf(["libc.so.7"]))
    put(root, f"{d}/_ctypes_test.cpython-312.so", elf(["libc.so.7"]))


def base(sysroot):
    for lib in ("lib/libc.so.7", "lib/libm.so.5", "lib/libncursesw.so.9", "usr/lib/libssl.so.35", "lib/libcrypto.so.35"):
        put(sysroot, lib, elf())


class Elf(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-tools-elf-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_needed_and_runpath(self):
        for cls in (1, 2):
            for data in (1, 2):
                with self.subTest(cls=cls, data=data):
                    p = put(self.t, f"e{cls}{data}", elf(["libintl.so.8", "libc.so.7"], "$ORIGIN/../lib:/usr/local/lib", cls, data))
                    self.assertEqual(T.elf_dynamic(p), (["libintl.so.8", "libc.so.7"], ["$ORIGIN/../lib", "/usr/local/lib"]))

    def test_not_elf(self):
        self.assertIsNone(T.elf_dynamic(put(self.t, "s", "#!/bin/sh\necho hello, this is a script\n")))
        self.assertIsNone(T.elf_dynamic(put(self.t, "z", b"")))

    def test_static(self):
        self.assertEqual(T.elf_dynamic(put(self.t, "st", elf())), ([], []))

    @unittest.skipUnless(os.path.exists("/bin/sh") and open("/bin/sh", "rb").read(4) == b"\x7fELF", "no ELF /bin/sh here")
    def test_a_real_one(self):
        needed, _ = T.elf_dynamic(os.path.realpath("/bin/sh"))
        self.assertTrue(any(n.startswith("libc.so") for n in needed), needed)


class Rule(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-tools-rule-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root, self.sys = self.t / "root", self.t / "sys"
        pkg_root(self.root)
        base(self.sys)

    def plan(self):
        return T.Planner(self.root, sysroot=str(self.sys)).plan()

    def test_keeps_what_bash_and_python_load(self):
        p = self.plan()
        self.assertEqual(sorted(r for r in p.keep if not r.startswith(PY)), [
            "usr/local/bin/bash", "usr/local/bin/python3", "usr/local/bin/python3.12",
            "usr/local/lib/libffi.so.8", "usr/local/lib/libintl.so.8", "usr/local/lib/libintl.so.8.4.2",
            "usr/local/lib/libpython3.12.so.1.0", "usr/local/lib/libsqlite3.so.0", "usr/local/lib/libsqlite3.so.0.8.6"])
        self.assertEqual(sorted(p.base), ["/lib/libc.so.7", "/lib/libcrypto.so.35", "/lib/libm.so.5",
                                          "/lib/libncursesw.so.9", "/usr/lib/libssl.so.35"])

    def test_links_kept_as_links_and_made_relative(self):
        p = self.plan()
        self.assertEqual(p.keep["usr/local/bin/python3"], ("l", "python3.12"))
        self.assertEqual(p.keep["usr/local/lib/libintl.so.8"], ("l", "libintl.so.8.4.2"))
        self.assertEqual(p.keep["usr/local/bin/bash"], ("f", None))

    def test_drops_compilers_binutils_headers_docs_static_caches(self):
        p = self.plan()
        for r in ("usr/local/bin/ld.bfd", "usr/local/bin/gcc12", "usr/local/bin/python3.12-config",
                  "usr/local/lib/libbfd-2.40.so", "usr/local/lib/gcc12/libstdc++.so.6", "usr/local/lib/libpython3.12.a",
                  "usr/local/lib/libintl.so", "usr/local/include/python3.12/Python.h", "usr/local/share/doc/bash/FAQ",
                  "usr/local/share/man/man1/bash.1.gz", "var/db/pkg/local.sqlite", "var/cache/pkg/bash.pkg",
                  "usr/share/keys/pkg/trusted/k"):
            self.assertNotIn(r, p.keep)

    def test_pythons_library(self):
        p = self.plan()
        py = sorted(r[len(PY) + 1:] for r in p.keep if r.startswith(PY))
        self.assertEqual(py, ["__pycache__/os.cpython-312.pyc", "encodings/utf_8.py", "json/__init__.py",
                              "lib-dynload/_ctypes.cpython-312.so", "lib-dynload/_sqlite3.cpython-312.so",
                              "lib-dynload/_ssl.cpython-312.so", "os.py", "site-packages/_sqlite3.cpython-312.so"])
        self.assertEqual(p.keep[f"{PY}/lib-dynload/_sqlite3.cpython-312.so"], ("l", "../site-packages/_sqlite3.cpython-312.so"))
        dropped = dict(p.dropped)
        self.assertEqual(dropped[f"{PY}/lib-dynload/_gdbm.cpython-312.so"], "needs libgdbm.so.6")
        self.assertEqual(dropped[f"{PY}/lib-dynload/_tkinter.cpython-312.so"], "needs libtk86.so")
        for r in ("_testcapi", "xxlimited", "_ctypes_test"):
            self.assertEqual(dropped[f"{PY}/lib-dynload/{r}.cpython-312.so"], "a test module")
        for d in ("test", "idlelib", "tkinter", "ensurepip", "site-packages", "config-3.12"):
            self.assertIn(f"{PY}/{d}", dropped)

    def test_the_root_first_then_base(self):
        # LD_LIBRARY_PATH (the root's lib) goes before base, as on the stick.
        put(self.root, "usr/local/lib/libm.so.5", elf(["libc.so.7"]))
        p = self.plan()
        self.assertIn("usr/local/lib/libm.so.5", p.keep)
        self.assertNotIn("/lib/libm.so.5", p.base)

    def test_origin_runpath_but_not_an_absolute_one(self):
        put(self.root, "usr/local/lib/private/libz9.so.1", elf(["libc.so.7"]))
        put(self.root, "usr/local/bin/bash", elf(["libz9.so.1", "libc.so.7"], "$ORIGIN/../lib/private"), 0o755)
        self.assertIn("usr/local/lib/private/libz9.so.1", self.plan().keep)
        put(self.root, "usr/local/bin/bash", elf(["libz9.so.1", "libc.so.7"], "/usr/local/lib/private"), 0o755)
        with self.assertRaisesRegex(T.Trouble, r"usr/local/bin/bash needs libz9\.so\.1"):
            self.plan()

    def test_a_library_bash_needs_and_nothing_has(self):
        (self.sys / "lib/libncursesw.so.9").unlink()
        with self.assertRaisesRegex(T.Trouble, "libncursesw.so.9"):
            self.plan()

    def test_a_library_libpython_needs_through_a_link(self):
        (self.root / "usr/local/lib/libintl.so.8.4.2").unlink()
        with self.assertRaises((T.Trouble, FileNotFoundError)):
            self.plan()

    def test_no_bash(self):
        (self.root / "usr/local/bin/bash").unlink()
        with self.assertRaisesRegex(T.Trouble, "no usr/local/bin/bash"):
            self.plan()

    def test_a_link_out_of_the_root(self):
        (self.root / "usr/local/bin/python3").unlink()
        link(self.root, "usr/local/bin/python3", "../../../../python3.12")
        with self.assertRaisesRegex(T.Trouble, "out of the root"):
            self.plan()

    def test_a_blank_in_a_name(self):
        put(self.root, f"{PY}/json/a b.py", "#\n")
        with self.assertRaisesRegex(T.Trouble, "blank"):
            self.plan()

    def test_plan_command(self):
        # A root that needs nothing of base (the command's base is this
        # system's).
        r0 = self.t / "small"
        put(r0, "usr/local/bin/bash", elf(), 0o755)
        put(r0, "usr/local/bin/python3.12", elf(), 0o755)
        link(r0, "usr/local/bin/python3", "python3.12")
        put(r0, f"{PY}/os.py", "#\n")
        put(r0, f"{PY}/test/t.py", "#\n")
        r = subprocess.run([sys.executable, str(BS1 / "bs1-tools"), "plan", str(r0)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["keep usr/local/bin/bash", "keep usr/local/bin/python3", "keep usr/local/bin/python3.12",
                                                 f"keep {PY}/os.py", f"drop {PY}/test: not needed on the stick", "KEPT_MB=1"])


@unittest.skipUnless(shutil.which("sh"), "needs sh")
class Manifest(unittest.TestCase):
    """bs1-tools's manifest, and bs1-tools-check's word on it."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-tools-mf-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root, self.sys, self.out = self.t / "root", self.t / "sys", self.t / "tools"
        pkg_root(self.root)
        base(self.sys)
        p = T.Planner(self.root, sysroot=str(self.sys)).plan()
        T.write_tree(str(self.root), p.keep, str(self.out))
        T.write_manifest(str(self.out), p.keep, p.base, ["abi FreeBSD:15:amd64", "built now", "from pkg", "pkgs bash-5.3"])
        self.m = self.out / "BS1-TOOLS"

    def check(self, d=None):
        return subprocess.run(["sh", str(BS1 / "bs1-tools-check"), str(d or self.out)], capture_output=True, text=True,
                              env={"PATH": os.environ["PATH"], "BS1_TOOLS_SYSROOT": str(self.sys)})

    def assertRefused(self, why):
        r = self.check()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertIn("`backshot1 tools`", r.stderr)

    def test_the_format_is_one(self):
        m = re.search(r"^FORMAT=([0-9]+)$", (BS1 / "bs1-tools-check").read_text(), re.M)
        self.assertEqual(int(m.group(1)), T.FORMAT)

    def test_text(self):
        lines = self.m.read_text().splitlines()
        self.assertEqual(lines[0], f"bs1-tools {T.FORMAT}")
        self.assertIn("base /usr/lib/libssl.so.35", lines)
        self.assertIn(f"f {len(elf(['libc.so.7']))} usr/local/lib/libffi.so.8", lines)
        self.assertIn("l python3.12 usr/local/bin/python3", lines)
        n = sum(1 for ln in lines if ln[:2] in ("f ", "l "))
        self.assertEqual(lines[-1], f"end {n}")
        self.assertFalse((self.out / "BS1-TOOLS.tmp").exists())
        self.assertEqual(T.read_manifest(str(self.out))["abi"], "FreeBSD:15:amd64")

    def test_copied_as_listed(self):
        self.assertTrue(os.path.islink(self.out / "usr/local/lib/libintl.so.8"))
        self.assertEqual(os.readlink(self.out / "usr/local/lib/libintl.so.8"), "libintl.so.8.4.2")
        self.assertTrue(os.access(self.out / "usr/local/bin/bash", os.X_OK))
        self.assertFalse((self.out / "usr/local/lib/gcc12").exists())

    def test_whole(self):
        r = self.check()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, "")

    def test_a_file_beyond_the_manifest_is_let_be(self):
        put(self.out, f"{PY}/__pycache__/json.cpython-312.pyc", b"new")
        self.assertEqual(self.check().returncode, 0)

    def test_missing(self):
        r = self.check(self.t / "nothing")
        self.assertEqual(r.returncode, 1)
        self.assertIn("is missing", r.stderr)

    def test_no_manifest(self):
        self.m.unlink()
        self.assertRefused("has no manifest")

    def test_manifest_cut_short(self):
        lines = self.m.read_text().splitlines()
        self.m.write_text("\n".join(lines[:-1]) + "\n")
        self.assertRefused("cut short")
        self.m.write_text("\n".join(lines[:len(lines) // 2]) + "\n")
        self.assertRefused("cut short")

    def test_another_format(self):
        self.m.write_text(self.m.read_text().replace(f"bs1-tools {T.FORMAT}\n", f"bs1-tools {T.FORMAT + 1}\n", 1))
        self.assertRefused(f"is of format {T.FORMAT + 1}")

    def test_a_file_missing(self):
        (self.out / f"{PY}/json/__init__.py").unlink()
        self.assertRefused(f"is incomplete: 1 file(s) missing or of another size, first {PY}/json/__init__.py")

    def test_a_file_cut_short(self):
        p = self.out / "usr/local/lib/libpython3.12.so.1.0"
        p.write_bytes(p.read_bytes()[:10])
        self.assertRefused("first usr/local/lib/libpython3.12.so.1.0")

    def test_many_files_missing(self):
        for i in range(3000):
            put(self.out, f"{PY}/many/m{i}.py", f"# {i}\n")
        p = T.Planner(self.out, sysroot=str(self.sys)).plan()
        T.write_manifest(str(self.out), p.keep, p.base, ["abi x"])
        self.assertEqual(self.check().returncode, 0)
        for i in range(0, 3000, 7):
            (self.out / f"{PY}/many/m{i}.py").unlink()
        self.assertRefused("is incomplete: 429 file(s)")

    def test_a_link_changed(self):
        os.unlink(self.out / "usr/local/bin/python3")
        os.symlink("python3.11", self.out / "usr/local/bin/python3")
        self.assertRefused("link(s) usr/local/bin/python3")

    def test_base_without_a_library(self):
        (self.sys / "usr/lib/libssl.so.35").unlink()
        self.assertRefused("needs base libraries this system hasn't: /usr/lib/libssl.so.35")

    def test_bash_not_runnable(self):
        os.chmod(self.out / "usr/local/bin/bash", 0o644)
        self.assertRefused("no runnable usr/local/bin/bash")


class Imports(unittest.TestCase):
    """verify imports, in its chroot, every standard module the scripts
    that stage puts on the drive import."""

    def test_covers_the_staged_scripts(self):
        drv = (BS1 / "backshot1").read_text()
        m = re.search(r'cp "\$here"/bs1-\{([a-z,-]+)\} "\$here/bs1-(deepin)" "\$here/\.\./\.\./ostree_paths\.py" "\$t/"', drv)
        self.assertIsNotNone(m, "stage_tree's list of scripts")
        files = [BS1 / f"bs1-{n}" for n in [*m.group(1).split(","), m.group(2)]] + [BS1.parent.parent / "ostree_paths.py"]
        self.assertIn(BS1 / "bs1-tools-check", files)
        found = set()
        std = set(getattr(sys, "stdlib_module_names", ()))
        for f in files:
            for line in f.read_text(errors="replace").splitlines():
                for g in re.findall(r"(?:^|[;\"'\s(])import\s+([A-Za-z_][\w.]*(?:\s*,\s*[A-Za-z_][\w.]*)*)", line):
                    found |= {x.strip().split(".")[0] for x in g.split(",")}
                found |= {x.split(".")[0] for x in re.findall(r"(?:^|[;\"'\s])from\s+([A-Za-z_][\w.]*)\s+import\b", line)}
        if std:
            found &= std
        found -= {"__future__"}
        have = {x.split(".")[0] for x in T.VERIFY_IMPORTS}
        self.assertTrue({"json", "hashlib", "ctypes", "sqlite3"} <= found, found)
        self.assertEqual(sorted(found - have), [], "imported by a staged script, not by bs1-tools verify")


@unittest.skipUnless(BASH, "needs bash")
class Driver(unittest.TestCase):
    """backshot1 tools, and the tool root's check before the stick's bash
    and before to-stick."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-tools-drv-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "state"):
            (self.t / d).mkdir()
        for f in ("id_ed25519", "known_hosts"):
            (self.t / "keys" / f).write_text("x\n")
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        # ssh: the last word is the command; each logged as "WHERE: COMMAND".
        put(self.t, "bin/ssh", """#!/bin/sh
for a; do l=$a; done
w=; for a; do case $a in root@*) w=host ;; backotter@*) w=rescue ;; esac; done
case $l in
*'|| exit 96') [ ! -e "$T/$w-down" ] || exit 255; [ ! -e "$T/$w-wrong" ] || exit 96 ;;     # has_disk
true) [ ! -e "$T/$w-down" ] || exit 255 ;;
*guard*) cat >/dev/null; echo "$w: guard" >>"$T/log" ;;
*'sh -s -- drive-check') cat >/dev/null; echo "DRIVE-CHECK OK 1" ;;     # backshot1's drive check: the drive matches
*bs1-tools-check*bs1-to-stick*|*bs1-tools-check*bin/bash*) echo "$w: $l" >>"$T/log" ;;
*bs1-tools-check*) echo "$w: $l" >>"$T/log"; [ ! -e "$T/tools-bad" ] || { echo "bs1-tools-check: incomplete" >&2; exit 1; } ;;
*bs1-tools*) n=$(wc -c | tr -d ' '); echo "$w: $l <$n" >>"$T/log" ;;
*) cat >/dev/null; echo "$w: $l" >>"$T/log" ;;
esac
""", 0o755)
        put(self.t, "bin/sleep", "#!/bin/sh\nexit 0\n", 0o755)
        put(self.t, "bin/bsdtar", "#!/bin/sh\necho 'bsdtar 3'; [ \"$1\" = --version ] && exit 0; printf 'TARSTREAM'\n", 0o755)

    def run_it(self, *args, conf=None):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), *args], capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(conf or self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t)})
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    def test_tools_is_the_freebsd_lanes(self):
        c = self.t / "linux.conf"
        c.write_text("SOURCE_HOST=a100\nINTERNAL_SERIAL=S\nBACKUP_LABEL=B\n")
        r, log = self.run_it("tools", conf=c)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("FreeBSD lane's", r.stderr)
        self.assertEqual(log, [])

    def test_tools_guard_then_ensure(self):
        for args, how in ((["tools"], "ensure"), (["tools", "--rebuild"], "ensure --rebuild")):
            with self.subTest(args=args):
                (self.t / "log").unlink(missing_ok=True)
                r, log = self.run_it(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(log[0], "host: guard")
                self.assertRegex(log[1], r"^host: .*fsck.*tar -xpf - -C \$d/backshot1$")
                self.assertRegex(log[2], r'^host: .*fsck.*exec /usr/local/bin/python3 -B "\$d/backshot1/bs1-tools" '
                                 + re.escape(how) + r' "\$d/backshot1/freebsd/tools" <0$')

    def test_tools_from_a_root(self):
        root = self.t / "built"
        put(root, "usr/local/bin/bash", elf(), 0o755)
        put(root, "usr/local/bin/python3.12", elf(), 0o755)
        link(root, "usr/local/bin/python3", "python3.12")
        r, log = self.run_it("tools", "--from", str(root))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(log[2], r'bs1-tools" ensure --from-tar "\$d/backshot1/freebsd/tools" <[1-9][0-9]*$')

    def test_tools_refusals(self):
        for args, why in ((["tools", "--from", str(self.t / "none")], "isn't a tool root"),
                          (["tools", "--bogus"], "usage: backshot1 tools")):
            with self.subTest(args=args):
                r, log = self.run_it(*args)
                self.assertNotEqual(r.returncode, 0)
                self.assertIn(why, r.stderr)
                self.assertEqual(log, [])

    def test_on_the_stick_the_check_before_bash(self):
        (self.t / "host-down").touch()
        r, log = self.run_it("list")
        cmd = log[-1]
        self.assertTrue(cmd.startswith("rescue: mdo sh -c"), cmd)
        i, j = cmd.find("bs1-tools-check"), cmd.find("bin/bash")
        self.assertTrue(0 < i < j, cmd)
        self.assertIn('"$d/backshot1/freebsd/tools" || exit 3;', cmd)

    def test_to_stick_stops_without_a_whole_root(self):
        (self.t / "tools-bad").touch()
        r, log = self.run_it("to-stick")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not booting the stick: its tool root isn't ready", r.stderr)
        self.assertFalse(any("bs1-to-stick" in ln for ln in log), log)


class Staged(unittest.TestCase):
    def test_stage_skips_a_tools_dir_and_sends_the_two(self):
        drv = (BS1 / "backshot1").read_text()
        self.assertIn("tools,tools-check}", drv)
        self.assertRegex(drv, r'if \[\[ \$\{x##\*/\} == tools \]\]; then\n\s+echo "backshot1: not staging')
        for f in ("bs1-tools", "bs1-tools-check"):
            self.assertTrue(os.stat(BS1 / f).st_mode & stat.S_IXUSR, f)


if __name__ == "__main__":
    unittest.main()
