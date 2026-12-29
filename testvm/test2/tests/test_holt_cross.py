"""img-speed.md I10, I11: holt-cross.sh's refusals (a check build never lands in CODE/PLAT/, §8.2a)
and holt_e2.py's E2 judges (§8.2), on fixture ELF files and documents.  No host needed; the
shell tests need bash 4 with realpath and timeout (the test hosts')."""

import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
H1D = os.path.join(WT, "testvm", "holttest1d")
sys.path.insert(0, H1D)

import holt_e2  # noqa: E402

sys.path.insert(0, HERE)
import shtools  # noqa: E402

# holt-cross.sh runs on the Linux hosts with GNU's realpath -m and rm --one-file-system
# (BSD's have neither).  On a Mac, Homebrew's grealpath and grm first.
shtools.gnu_first("realpath", "rm")


def modern_bash():   # (test_holt's)
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            if subprocess.run([b, "-c", "type timeout realpath"], capture_output=True).returncode == 0:
                return b
    return None


RUST = re.compile(r'( *)(?:#\[(test|path = "(.+)")\]|(?:pub(?:\([^)]+\))? )?(?:mod (\w+)(;| \{)|fn (\w+)))')


def rust_tests(path, mod=(), below=None):
    """The #[test] functions of the crate or module (MOD) in PATH, as its test binary names them, read
    from the sources: what is in an inline module, rustfmt's indentation says.  BELOW: the directory
    of its own modules' files."""
    below = below or os.path.dirname(path)
    names, inline, test, named = set(), [], False, None
    with open(path, encoding="utf-8") as f:
        for m in filter(None, map(RUST.match, f)):
            indent, attr, at, name, body, fn = m.groups()
            if attr:
                test, named = test or attr == "test", at or named
                continue
            if fn and not test:
                continue
            inline = [i for i in inline if i[0] < len(indent)]
            here = [*mod, *(n for _, n in inline)]
            if fn:
                names.add("::".join([*here, fn]))
                test = False
            elif body == ";":
                own = os.path.join(below, *(n for _, n in inline), name)
                files = [os.path.join(os.path.dirname(path), named)] if named else [own + ".rs", os.path.join(own, "mod.rs")]
                child = next(c for c in files if os.path.exists(c))
                names |= rust_tests(child, (*here, name), os.path.dirname(child) if named else own)
                named = None
            else:
                inline.append((len(indent), name))
    return names


def elf(path, interp="/libexec/ld-elf.so.1", needed=("libc.so.7",), rpath=None, flags_1=0x8000001,
        notes=(("FreeBSD", 1, struct.pack("<I", 1405000)),), wx=False, etype=3, osabi=None, code=b"",
        extra_ph=(), note_flags=2):
    """A small ELF64 file: PHDR-less, one LOAD over the whole file at vaddr 0, INTERP, DYNAMIC,
    GNU_RELRO, a note section, CODE in the file (the LOAD is R+E) and EXTRA_PH (types) as empty
    segments."""
    strtab = b"\0"
    offs = []
    for n in list(needed) + ([rpath] if rpath else []):
        offs.append(len(strtab))
        strtab += n.encode() + b"\0"
    notes_b = b""
    for owner, typ, desc in notes:
        o = owner.encode() + b"\0"
        notes_b += struct.pack("<III", len(o), len(desc), typ) + o.ljust((len(o) + 3) & ~3, b"\0") + \
            desc.ljust((len(desc) + 3) & ~3, b"\0")
    shstr = b"\0.shstrtab\0.note.tag\0"
    phnum = 4 + len(extra_ph)
    a_interp = 64 + 56 * phnum
    ib = interp.encode() + b"\0"
    a_str = a_interp + len(ib)
    a_dyn = (a_str + len(strtab) + 7) & ~7
    dyn = [(1, o) for o in offs[:len(needed)]] + ([(15, offs[-1])] if rpath else []) + \
        [(5, a_str), (0x6ffffffb, flags_1), (0, 0)]
    db = b"".join(struct.pack("<qQ", t, v) for t, v in dyn)
    a_note = a_dyn + len(db)
    a_shs = a_note + len(notes_b)
    a_code = a_shs + len(shstr)
    a_sh = (a_code + len(code) + 7) & ~7
    size = a_sh + 64 * 3
    lf = 7 if wx else 5
    ph = [(3, 4, a_interp, a_interp, a_interp, len(ib), len(ib), 1), (1, lf, 0, 0, 0, size, size, 0x1000),
          (2, 6, a_dyn, a_dyn, a_dyn, len(db), len(db), 8), (0x6474e552, 4, a_dyn, a_dyn, a_dyn, len(db), len(db), 1)]
    ph += [(t, 4, 0, 0, 0, 0, 0, 1) for t in extra_ph]
    if osabi is None:
        osabi = 9 if "ld-elf" in interp else 0
    hdr = b"\x7fELF" + bytes([2, 1, 1, osabi]) + b"\0" * 8 + \
        struct.pack("<HHIQQQIHHHHHH", etype, 62, 1, 0, 64, a_sh, 0, 64, 56, phnum, 64, 3, 1)
    b = bytearray(size)
    b[:64] = hdr
    for i, p in enumerate(ph):
        b[64 + 56 * i:64 + 56 * (i + 1)] = struct.pack("<IIQQQQQQ", *p)
    b[a_interp:a_interp + len(ib)] = ib
    b[a_str:a_str + len(strtab)] = strtab
    b[a_dyn:a_dyn + len(db)] = db
    b[a_note:a_note + len(notes_b)] = notes_b
    b[a_shs:a_shs + len(shstr)] = shstr
    b[a_code:a_code + len(code)] = code
    sh = [(0,) * 10, (1, 3, 0, 0, a_shs, len(shstr), 0, 0, 1, 0), (11, 7, note_flags, a_note, a_note, len(notes_b), 0, 0, 4, 0)]
    for i, s in enumerate(sh):
        b[a_sh + 64 * i:a_sh + 64 * (i + 1)] = struct.pack("<IIQQQQIIQQ", *s)
    with open(path, "wb") as f:
        f.write(bytes(b))
    return path


class E2Judges(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-e2-")
        self.addCleanup(shutil.rmtree, self.d, True)

    def p(self, name):
        return os.path.join(self.d, name)

    def run_cmd(self, argv):
        import contextlib
        import io
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = holt_e2.main(argv)
        return rc, out.getvalue()

    def test_shape_reads_what_step0_names(self):
        s = holt_e2.shape(elf(self.p("a"), needed=("libthr.so.3", "libc.so.7")))
        self.assertEqual((s["type"], s["interp"], s["needed"], s["relro"], s["bind_now"], s["wx"]),
                         ("PIE", "/libexec/ld-elf.so.1", ["libthr.so.3", "libc.so.7"], True, True, False))
        self.assertEqual(s["notes"], ["FreeBSD 1 " + struct.pack("<I", 1405000).hex()])
        self.assertEqual(s["segments"], ["DYNAMIC RW", "GNU_RELRO R", "INTERP R"])
        self.assertEqual(holt_e2.shape(elf(self.p("e"), etype=2, flags_1=1))["type"], "EXEC")

    def test_same_shape_passes(self):
        rc, out = self.run_cmd(["elf", "freebsd", elf(self.p("vm")), elf(self.p("x"))])
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("E2 step 0 freebsd: PASS\n"), out)

    def test_each_difference_fails(self):
        vm = elf(self.p("vm"))
        for name, kw in (("needed", {"needed": ("libc.so.7", "libm.so.5")}),
                         ("interp", {"interp": "/libexec/ld-elf32.so.1"}),
                         ("type", {"flags_1": 1}),
                         ("notes", {"notes": (("FreeBSD", 1, struct.pack("<I", 1500000)),)}),   # 15's ABI tag
                         ("wx", {"wx": True})):
            rc, out = self.run_cmd(["elf", "freebsd", vm, elf(self.p("x-" + name), **kw)])
            self.assertEqual(rc, 1, (name, out))
            self.assertIn(f"DIFF {name}", out)
            self.assertIn("E2 step 0 freebsd: FAIL", out)

    def test_explained_difference_passes_on_its_platform_only(self):
        vm = elf(self.p("vm"), interp="/usr/libexec/ld.elf_so", rpath="/usr/pkg/lib/libatomic",
                 notes=(("NetBSD", 1, struct.pack("<I", 1101000000)),))
        x = elf(self.p("x"), interp="/usr/libexec/ld.elf_so", notes=(("NetBSD", 1, struct.pack("<I", 1101000000)),))
        rc, out = self.run_cmd(["elf", "netbsd", vm, x])
        self.assertEqual(rc, 0, out)
        self.assertIn("explained rpath: VM ['/usr/pkg/lib/libatomic'] cross []", out)
        rc, out = self.run_cmd(["elf", "illumos", vm, x])
        self.assertEqual(rc, 1, out)

    # --- I11: OpenBSD's IBT handling (§8.2 step 0, D11) ----------------------------------------------
    OB = dict(interp="/usr/libexec/ld.so", needed=("libc.so.104.0",), osabi=12)
    IBT_NOTE = ("GNU", 5, struct.pack("<IIII", 0xc0000002, 4, 1, 0))
    PADS = holt_e2.ENDBR64 * 64 + b"\xc3" * 16

    def ob(self, name, pads=True, note=True, nobtcfi=False):
        return elf(self.p(name), notes=((("OpenBSD", 1, b"\0" * 4),) + ((self.IBT_NOTE,) if note else ())),
                   code=self.PADS if pads else b"\x90" * 300, extra_ph=(0x65a3dbe8,) if nobtcfi else (), **self.OB)

    def test_openbsd_ibt_is_read(self):
        self.assertEqual(holt_e2.shape(self.ob("a"))["ibt"], "landing pads, GNU property IBT")
        self.assertEqual(holt_e2.shape(self.ob("b", pads=False, note=False))["ibt"], "no landing pads, no GNU property IBT")
        self.assertEqual(holt_e2.shape(self.ob("c", nobtcfi=True))["ibt"], "NOBTCFI (opted out)")
        self.assertNotIn("ibt", holt_e2.shape(elf(self.p("f"))), "OpenBSD's alone (EI_OSABI 12)")

    def test_openbsd_ibt_difference_fails(self):
        vm = self.ob("vm")
        rc, out = self.run_cmd(["elf", "openbsd", vm, self.ob("same")])
        self.assertEqual(rc, 0, out)
        self.assertIn("same ibt: landing pads, GNU property IBT", out)
        for name, kw in (("nopads", {"pads": False}), ("nonote", {"note": False}), ("nobtcfi", {"nobtcfi": True})):
            rc, out = self.run_cmd(["elf", "openbsd", vm, self.ob(name, **kw)])
            self.assertEqual(rc, 1, (name, out))
            self.assertIn("DIFF ibt: VM landing pads, GNU property IBT cross ", out)

    def test_xonly_marks_a_code_segment_alone(self):
        x = elf(self.p("x"), note_flags=6, **self.OB)   # (its one LOAD holds an SHF_EXECINSTR section alone)
        rc, out = self.run_cmd(["xonly", x])
        self.assertEqual(rc, 0, out)
        self.assertEqual(holt_e2.shape(x)["load_flags"], ["E"])
        d = elf(self.p("d"), **self.OB)   # (a data section in it: the code might read it)
        with open(d, "rb") as f:
            before = f.read()
        rc, out = self.run_cmd(["xonly", d])
        self.assertEqual(rc, 1, out)
        self.assertIn("not code alone", out)
        with open(d, "rb") as f:
            self.assertEqual(f.read(), before)

    def test_unneeded(self):   # (illumos's builds: libgcc linked statically, 2026-12-21)
        ok = elf(self.p("ok"), needed=("libc.so.1", "libm.so.2"))
        rc, out = self.run_cmd(["unneeded", ok, "libgcc_s"])
        self.assertEqual((rc, out), (0, f"unneeded {ok}: no libgcc_s\n"))
        rc, out = self.run_cmd(["unneeded", elf(self.p("dyn"), needed=("libgcc_s.so.1", "libc.so.1")), "libgcc_s"])
        self.assertEqual((rc, out.split(": ", 1)[1]), (1, "DT_NEEDED names libgcc_s.so.1\n"))
        with open(ok, "rb") as f:
            head = f.read(80)   # (the ELF header and part of the program headers: cut short)
        for name, data in (("junk", b"not an ELF file"), ("empty", b""), ("cut", head)):
            with open(self.p(name), "wb") as f:
                f.write(data)
            rc, out = self.run_cmd(["unneeded", self.p(name), "libgcc_s"])
            self.assertEqual(rc, 1, (name, out))
            self.assertIn("can't read its DT_NEEDED", out, name)

    def test_linkface_reads_the_interface_not_the_layout(self):
        # (OpenBSD's reorder_libs: the same library relinked in another order, other bytes)
        a = elf(self.p("a"), needed=("libc.so.104.0",), code=b"\x90" * 64, **{k: v for k, v in self.OB.items() if k != "needed"})
        b = elf(self.p("b"), needed=("libc.so.104.0",), code=b"\xcc" * 64, **{k: v for k, v in self.OB.items() if k != "needed"})
        ra, oa = self.run_cmd(["linkface", a])
        rb, ob = self.run_cmd(["linkface", b])
        self.assertEqual((ra, rb), (0, 0))
        self.assertEqual(oa, ob)
        self.assertIn("needed libc.so.104.0", oa)
        c = elf(self.p("c"), needed=("libc.so.105.0",), **{k: v for k, v in self.OB.items() if k != "needed"})
        self.assertNotEqual(self.run_cmd(["linkface", c])[1], oa)

    def test_version_needs_met_by_the_sysroot(self):
        vm = elf(self.p("vm"))
        x = elf(self.p("x"))
        a, b = holt_e2.shape(vm), holt_e2.shape(x)
        self.assertEqual(a, b)
        # unmet_versions: a library the sysroot lacks, or one without the version, is unmet.
        self.assertEqual(holt_e2.unmet_versions(["libc.so.8 DF506.0"], self.d), ["libc.so.8 DF506.0"])

    def test_version_needs_explained_by_the_sysroot_alone(self):
        # (DragonFly's: the VM build needs DF508.0, the cross build DF506.0, which the sysroot's
        # libc.so.8 defines; one it doesn't define is a DIFF, and with no sysroot it is one too)
        from unittest import mock
        vm, x = elf(self.p("vm")), elf(self.p("x"))
        sr = os.path.join(self.d, "sr")
        os.makedirs(os.path.join(sr, "lib"))
        with open(os.path.join(sr, "lib", "libc.so.8"), "w"):
            pass
        base = holt_e2.shape(vm)
        need = {vm: ["libc.so.8 DF306.0", "libc.so.8 DF508.0"], x: ["libc.so.8 DF306.0", "libc.so.8 DF506.0"]}
        with mock.patch.object(holt_e2, "shape", lambda p: dict(base, version_needs=need[p])), \
                mock.patch.object(holt_e2, "version_defs", lambda p: {"DF306.0", "DF506.0", "DF508.0"}):
            rc, out = self.run_cmd(["elf", "dragonfly", vm, x, sr])
            self.assertEqual(rc, 0, out)
            self.assertIn("explained version_needs: VM", out)
            rc, out = self.run_cmd(["elf", "dragonfly", vm, x])
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF version_needs", out)
        with mock.patch.object(holt_e2, "shape", lambda p: dict(base, version_needs=need[p])), \
                mock.patch.object(holt_e2, "version_defs", lambda p: {"DF306.0", "DF508.0"}):
            rc, out = self.run_cmd(["elf", "dragonfly", vm, x, sr])
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF version_needs", out)

    def test_ibt_pads_count_the_file_bytes_of_code(self):
        # (a code LOAD whose memsz exceeds its filesz: the density is of the bytes in the file)
        p = self.ob("m")
        e = holt_e2.Elf(p)
        i = next(n for n, ph in enumerate(e.ph) if ph[0] == 1)
        with open(p, "r+b") as f:
            f.seek(64 + 56 * i + 40)   # p_memsz
            f.write(struct.pack("<Q", e.ph[i][5] * 1000))
        self.assertEqual(holt_e2.shape(p)["ibt"], "landing pads, GNU property IBT")

    def test_api_ignores_the_build_fields_only(self):
        a = {"api": 3, "documents": {"dump": 4}, "features": ["zfs"], "image": {"dump_schemas": [1]}, "platform": "freebsd"}
        b = dict(a, features=["zfs", "x"], image={"dump_schemas": [1, 2]})
        for n, d in (("a", a), ("b", b), ("c", dict(a, documents={"dump": 5}))):
            with open(self.p(n), "w") as f:
                json.dump(d, f)
        rc, out = self.run_cmd(["api", self.p("a"), self.p("b"), "netbsd"])
        self.assertEqual(rc, 0, out)
        self.assertIn("build field differs (allowed): features", out)
        rc, out = self.run_cmd(["api", self.p("a"), self.p("c"), "netbsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF documents/dump", out)
        with open(self.p("bad"), "w") as f:
            f.write("bko-holt 0.2.6\n")   # an old one's text line
        self.assertEqual(self.run_cmd(["api", self.p("a"), self.p("bad")])[0], 1)

    def results(self, name, logs, cut=()):
        """D/tests.tsv and D/NAME.log; each log that has tests ends in libtest's result line,
        but the binaries named in CUT (a run cut short)."""
        d = self.p(name)
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "tests.tsv"), "w") as f:
            for b, (rc, text) in logs.items():
                f.write(f"{b}\t{rc}\t3\n")
                with open(os.path.join(d, b + ".log"), "w") as g:
                    g.write(text + ("\ntest result: ok. 1 passed; 0 failed\n" if text and b not in cut else ""))
        return d

    def accept(self, text):
        """holt-e2-accepted.md is TEXT for this test."""
        from unittest import mock
        with open(self.p("accepted.md"), "w") as f:
            f.write(text)
        m = mock.patch.object(holt_e2, "ACCEPTED", self.p("accepted.md"))
        m.start()
        self.addCleanup(m.stop)

    def test_tests_cross_against_native(self):
        self.accept("# t\n\n## linux: freebsd openbsd\n\nIt assumes Linux.\n\n- lib-bko_holt b\n")
        n = self.results("n", {"lib-bko_holt": (101, "test a ... ok\ntest b ... FAILED\ntest c ... ignored\n"),
                               "test-cli": (0, "test d ... ok\n")})
        x = self.results("x", {"lib-bko_holt": (101, "test a ... ok\ntest b ... FAILED\ntest c ... ignored\n"),
                               "test-cli": (0, "test d ... ok\n")})
        rc, out = self.run_cmd(["tests", n, x, "freebsd"])
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.endswith("E2 step 2 freebsd: PASS, 4 tests; 1 accepted failures (accepted.md)\n"), out)
        self.assertNotIn("note", out)
        x2 = self.results("x2", {"lib-bko_holt": (101, "test a ... FAILED\ntest b ... FAILED\n"),
                                 "test-cli": (0, "test d ... ok\n")})
        rc, out = self.run_cmd(["tests", n, x2, "freebsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF lib-bko_holt a: ok natively, FAILED cross-built", out)
        x3 = self.results("x3", {"lib-bko_holt": (101, "test a ... ok\ntest b ... ok\n"),
                                 "test-cli": (139, "")})   # a crash before any test
        rc, out = self.run_cmd(["tests", n, x3, "freebsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("ok cross-built only: ['b']", out)
        self.assertIn("test-cli", out.splitlines()[-1])
        rc, out = self.run_cmd(["tests", self.p("none"), x, "freebsd"])
        self.assertEqual(rc, 1)
        self.assertEqual(out.splitlines()[-1], "E2 step 2 freebsd: FAIL (no test results: native)")
        # holt-e2.sh's native/failed says why (ref-20261218-bsd5: openbsd's guest stopped answering)
        nf = self.p("nf")
        os.makedirs(nf)
        with open(os.path.join(nf, "failed"), "w") as f:
            f.write("native build failed (exit 255, ssh lost the guest): /o/native-build.log\n")
        rc, out = self.run_cmd(["tests", nf, x, "openbsd"])
        self.assertEqual(rc, 1)
        self.assertEqual(out.splitlines()[-1], "E2 step 2 openbsd: FAIL (no test results: native; "
                         "native build failed (exit 255, ssh lost the guest): /o/native-build.log)")
        # A native run cut short (the e2fix rerun: lib-bko_holt exit 255 after 1157 of 1873
        # tests) is no PASS, though every test it got through matches.
        nc = self.results("nc", {"lib-bko_holt": (255, "test a ... ok\n"), "test-cli": (0, "test d ... ok\n")},
                          cut=("lib-bko_holt",))
        rc, out = self.run_cmd(["tests", nc, x, "openbsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF lib-bko_holt: the native (exit 255) run didn't finish; native 1 results, cross 3", out)
        self.assertTrue(out.splitlines()[-1].startswith("E2 step 2 openbsd: FAIL (1: lib-bko_holt)"), out)
        xc = self.results("xc", {"lib-bko_holt": (124, "test a ... ok\ntest b ... FAILED\n"),
                                 "test-cli": (0, "test d ... ok\n")}, cut=("lib-bko_holt",))
        rc, out = self.run_cmd(["tests", n, xc, "openbsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("the cross-built (exit 124) run didn't finish", out)

    def test_a_failure_the_list_does_not_name(self):
        # (script audit issue 29: whatever the native build shared was accepted unseen, some 150 a system)
        self.accept("# t\n\n## linux: freebsd netbsd\n\nIt assumes Linux.\n\n- lib-bko_holt b\n"
                    "\n## elsewhere: netbsd\n\nIt has no such tool.\n\n- lib-bko_holt c\n")
        said = ("\nfailures:\n\n---- b stdout ----\n\nthread 'b' (7) panicked at src/b.rs:1:2:\nno\n"
                "\n---- c stdout ----\n\nthread 'c' (8) panicked at src/c.rs:30:5:\nassertion failed: here\n")
        log = "test a ... ok\ntest b ... FAILED\ntest c ... FAILED\n" + said
        n = self.results("n", {"lib-bko_holt": (101, log)})
        x = self.results("x", {"lib-bko_holt": (101, log)})
        rc, out = self.run_cmd(["tests", n, x, "freebsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF lib-bko_holt c: FAILED natively and cross-built, not in accepted.md: "
                      "src/c.rs:30:5: assertion failed: here\n", out)
        self.assertEqual(out.splitlines()[-1],
                         "E2 step 2 freebsd: FAIL (1: lib-bko_holt c), 3 tests; 1 accepted failures (accepted.md)")
        rc, out = self.run_cmd(["tests", n, x, "netbsd"])
        self.assertEqual((rc, out.splitlines()[-1]),
                         (0, "E2 step 2 netbsd: PASS, 3 tests; 2 accepted failures (accepted.md)"))
        # On one side alone, and in a binary only the cross build has.
        ok = self.results("ok", {"lib-bko_holt": (101, "test a ... ok\ntest b ... FAILED\ntest c ... ok\n")})
        rc, out = self.run_cmd(["tests", n, ok, "freebsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF lib-bko_holt c: FAILED natively, not in accepted.md: src/c.rs:30:5: ", out)
        rc, out = self.run_cmd(["tests", ok, n, "netbsd"])
        self.assertEqual(rc, 1, "listed, but it passes natively")
        self.assertIn("DIFF lib-bko_holt c: ok natively, FAILED cross-built", out)
        more = self.results("more", {"lib-bko_holt": (101, log), "test-new": (101, "test z ... FAILED\n")})
        rc, out = self.run_cmd(["tests", n, more, "netbsd"])
        self.assertEqual(rc, 1, out)
        self.assertIn("note test-new: no native one", out)
        self.assertIn("DIFF test-new z: FAILED cross-built, not in accepted.md: no panic in its output", out)

    def test_a_listed_test_that_no_longer_fails_is_a_note(self):
        self.accept("# t\n\n## linux: illumos\n\nIt assumes Linux.\n\n- lib-bko_holt a\n- lib-bko_holt b\n"
                    "- lib-bko_holt c\n- lib-bko_holt gone\n- test-old x\n"
                    "\n## fault: illumos (suspected defect)\n\nIt does that wrong.\n\n- lib-bko_holt d\n")
        log = "test a ... ok\ntest b ... FAILED\ntest c ... ignored\ntest d ... FAILED\n"
        n, x = (self.results(d, {"lib-bko_holt": (101, log)}) for d in ("n", "x"))
        rc, out = self.run_cmd(["tests", n, x, "illumos"])
        self.assertEqual(rc, 0, out)
        self.assertEqual([ln for ln in out.splitlines() if ln.startswith("note ")],
                         ["note lib-bko_holt a: passes; accepted.md lists it (linux)",
                          "note lib-bko_holt c: is ignored; accepted.md lists it (linux)",
                          "note lib-bko_holt gone: isn't there; accepted.md lists it (linux)",
                          "note test-old: no such test binary; accepted.md lists tests of it"])
        self.assertEqual(out.splitlines()[-1], "E2 step 2 illumos: PASS, 4 tests; 2 accepted failures "
                         "(accepted.md), 1 of them suspected defects")

    def test_the_list_of_accepted_failures_has_its_form(self):
        n = self.results("n", {"lib-bko_holt": (0, "test a ... ok\n")})
        g = "# t\n\n## g: freebsd\n\nWhy.\n\n- lib-bko_holt b\n"
        self.accept(g)
        self.assertEqual(self.run_cmd(["tests", n, n, "freebsd"])[0], 0)
        for name, text, line in (
                ("no reason", "# t\n\n## g: freebsd\n\n- lib-bko_holt b\n", 5),
                ("no group", "# t\n\n- lib-bko_holt b\n", 3),
                ("no system", "# t\n\n## g\n\nWhy.\n\n- lib-bko_holt b\n", 3),
                ("an unknown system", g + "\n## h: freebsd plan9\n\nWhy.\n", 9),
                ("a group twice", g + "\n## g: netbsd\n\nWhy.\n", 9),
                ("a test twice", g + "\n## h: freebsd\n\nWhy.\n\n- lib-bko_holt b\n", 13),
                ("no binary", g + "- b\n", 8)):
            self.accept(text)
            rc, out = self.run_cmd(["tests", n, n, "freebsd"])
            self.assertEqual(rc, 1, (name, out))
            self.assertTrue(out.startswith(f"E2 step 2 freebsd: FAIL (accepted.md: line {line}: "), (name, out))
        self.accept(g)
        rc, out = self.run_cmd(["tests", n, n, "linux"])
        self.assertEqual((rc, out), (1, "E2 step 2 linux: FAIL (accepted.md: no system 'linux' in it)\n"))
        os.remove(self.p("accepted.md"))
        self.assertIn("E2 step 2 freebsd: FAIL (accepted.md: ", self.run_cmd(["tests", n, n, "freebsd"])[1])

    def test_the_repository_s_accepted_failures(self):
        for plat in sorted(holt_e2.TEST_PLATFORMS):
            acc, _ = holt_e2.accepted(plat)
            self.assertGreater(len(acc), 100, plat)
            for b, t in acc:
                self.assertRegex(b, r"^(lib|bin|test)-[a-z0-9_-]+$")
                self.assertRegex(t, r"^[a-z0-9_]+(::[a-z0-9_]+)*$")

    @unittest.skipUnless(os.path.isdir(os.path.join(WT, "holt", "src")), "no bko-holt sources beside this testvm")
    def test_each_accepted_failure_is_one_of_holt_s_tests(self):
        # One renamed or moved since is a new failure to the next reference run, which FAILs on it.
        listed = sorted({test for plat in holt_e2.TEST_PLATFORMS for test in holt_e2.accepted(plat)[0]})
        have, gone = {}, []
        for b, t in listed:
            if b not in have:
                kind, name = b.split("-", 1)
                root = {"lib-bko_holt": "src/lib.rs", "bin-bko-holt": "src/main.rs"}.get(b, f"src/bin/{name}.rs" if kind == "bin" else f"tests/{name}.rs")
                root = os.path.join(WT, "holt", root)
                have[b] = rust_tests(root) if os.path.exists(root) else set()
            if t not in have[b]:
                gone.append(f"{b} {t}")
        self.assertEqual(gone, [], "holt-e2-accepted.md lists tests that bko-holt no longer has: give each its new name, or take it out")

    def test_tests_read_across_a_child_s_stray_output(self):
        # e2b (illumos, 2026-12-19): a child cat's stderr between "test NAME ... " and "ok"
        stray = "cat: /tmp/bko-holt-softraid-pass-1129-591/k/none: cannot open [No such file or directory]"
        log = ("test a ... ok\n"
               f"test other::softraid::tests::what_load_cannot_make_is_refused ... {stray}\nok\n"
               f"test b ... {stray}\n{stray}\nFAILED\n"     # two stray lines, then the result
               f"test c ... {stray}ignored\n"              # a stray write with no newline
               f"test d ... ok{stray}\n"                   # one between "ok" and its newline
               f"test e ... {stray}\n"                     # its result lost: missing, not the next's
               "test f ... ok\n"
               "test result: FAILED. 4 passed; 1 failed\n")
        t, done = holt_e2.parse_libtest(log.splitlines(True))
        self.assertTrue(done)
        self.assertEqual(t, {"a": "ok", "other::softraid::tests::what_load_cannot_make_is_refused": "ok",
                             "b": "FAILED", "c": "ignored", "d": "ok", "f": "ok"})
        self.assertEqual(holt_e2.parse_libtest(["test g ... \n", "test result: ok. 0 passed\n", "ok\n"]),
                         ({}, True), "the run's end leaves a waiting test missing")
        n = self.results("n", {"lib-bko_holt": (0, "test other::softraid::tests::what_load_cannot_make_is_refused ... ok\n")})
        x = self.results("x", {"lib-bko_holt": (0, "test other::softraid::tests::what_load_cannot_make_is_refused"
                                                   f" ... {stray}\nok\n")})
        rc, out = self.run_cmd(["tests", n, x, "illumos"])
        self.assertEqual(rc, 0, out)
        self.assertTrue(out.splitlines()[-1].startswith("E2 step 2 illumos: PASS"), out)

    def test_e2_puts_test_stderr_apart(self):
        with open(os.path.join(H1D, "holt-e2.sh")) as f:
            sh = f.read()
        line = next(ln for ln in sh.splitlines() if "--test-threads=2" in ln and "vm_ssh" in ln)
        self.assertNotIn("2>&1", line)
        self.assertIn('>"$2/$name.log" 2>"$2/$name.err"', line)

    def test_artifacts(self):
        lines = [{"reason": "compiler-artifact", "target": {"kind": ["lib"], "name": "bko_holt"},
                  "profile": {"test": True}, "executable": "/t/deps/bko_holt-1"},
                 {"reason": "compiler-artifact", "target": {"kind": ["bin"], "name": "bko-holt"},
                  "profile": {"test": False}, "executable": "/t/bko-holt"},
                 {"reason": "compiler-artifact", "target": {"kind": ["lib"], "name": "bko_holt"},
                  "profile": {"test": False}, "executable": None},
                 {"reason": "build-finished", "success": True}]
        with open(self.p("c.json"), "w") as f:
            f.write("\n".join(json.dumps(x) for x in lines) + "\nnot json\n")
        rc, out = self.run_cmd(["artifacts", self.p("c.json")])
        self.assertEqual(out, "lib-bko_holt\t1\t/t/deps/bko_holt-1\nbin-bko-holt-program\t0\t/t/bko-holt\n")

    def test_dumps_by_judge(self):
        dump = {"v": 1, "disks": [{"name": "vtbd0", "size": 1 << 34}]}
        for run in ("vm", "x"):
            k = os.path.join(self.d, run, "freebsd14")
            os.makedirs(os.path.join(k, "dumps"))
            with open(os.path.join(k, "report.txt"), "w") as f:
                f.write("guest freebsd14\nRESULT PASS\n")
            for n in ("src", "restored"):
                with open(os.path.join(k, "dumps", n + ".json"), "w") as f:
                    json.dump(dump, f)
        rc, out = self.run_cmd(["dumps", "freebsd", self.p("vm"), self.p("x"), "freebsd14"])
        self.assertEqual(rc, 0, out)
        self.assertIn("same freebsd14", out)
        with open(os.path.join(self.d, "x", "freebsd14", "dumps", "src.json"), "w") as f:
            json.dump({"v": 1, "disks": [{"name": "vtbd0", "size": 1 << 35}]}, f)
        rc, out = self.run_cmd(["dumps", "freebsd", self.p("vm"), self.p("x"), "freebsd14"])
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF freebsd14 src", out)
        rc, out = self.run_cmd(["dumps", "freebsd", self.p("vm"), self.p("x"), "netbsd11"])
        self.assertEqual(rc, 1)
        self.assertIn("no records", out)


BASH = modern_bash()


@unittest.skipUnless(BASH, "needs bash 4 or newer with timeout and realpath (the test hosts')")
class HoltCrossRefuses(unittest.TestCase):
    TOOL = os.path.join(H1D, "holt-cross.sh")

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-i10-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.work = os.path.join(self.d, "work")
        os.makedirs(os.path.join(self.work, "holt-bin"))
        self.cmp = os.path.join(self.d, "cmp-run.sh")
        with open(self.cmp, "w") as f:
            f.write('#!/usr/bin/env bash\necho called >"$(dirname "$0")/cmp-called"\n')
        os.chmod(self.cmp, 0o755)

    def run_tool(self, *args, **env):
        e = dict(os.environ, BKO_WORK=self.work, HOLT_CROSS_CACHE=os.path.join(self.d, "cache"),
                 HOLT_CMP_RUN=self.cmp, HOLT_LOGS=os.path.join(self.d, "logs"), **env)
        return subprocess.run([BASH, self.TOOL] + list(args), capture_output=True, text=True, env=e, timeout=60)

    def test_code_plat_is_refused(self):
        code = os.path.join(self.d, "t2", "holt-bin", "c" * 64)
        for out in (os.path.join(code, "freebsd"), os.path.join(code, "cross", "netbsd"), code):
            for args in (("freebsd",), ("--reserved", "t2h-x", "freebsd")):
                r = self.run_tool(*args, HOLT_OUT=out)
                self.assertEqual(r.returncode, 2, (out, args, r.stderr))
                self.assertIn("must end in cross/freebsd", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.d, "cmp-called")), "refused before the reservation")
        self.assertFalse(os.path.exists(os.path.join(code, "freebsd")))

    def test_shipped_set_is_refused(self):
        r = self.run_tool("netbsd", HOLT_OUT=os.path.join(self.work, "holt-bin", "x", "cross", "netbsd"))
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("never lands in a shipped set", r.stderr)
        link = os.path.join(self.d, "alias")
        os.symlink(os.path.join(self.work, "holt-bin"), link)
        r = self.run_tool("netbsd", HOLT_OUT=os.path.join(link, "cross", "netbsd"))
        self.assertEqual(r.returncode, 2, r.stderr)

    def test_platforms_not_built_here(self):
        for p, why in (("haiku", "VM build"), ("linux", "freebsd, netbsd, illumos, openbsd or dragonfly")):
            r = self.run_tool(p)
            self.assertEqual(r.returncode, 2, (p, r.stderr))
            self.assertIn(why, r.stderr)

    def test_tier3_code_plat_is_refused(self):   # (I11: openbsd and dragonfly as the others)
        code = os.path.join(self.d, "t2", "holt-bin", "c" * 64)
        for p in ("openbsd", "dragonfly"):
            r = self.run_tool(p, HOLT_OUT=os.path.join(code, p))
            self.assertEqual(r.returncode, 2, (p, r.stderr))
            self.assertIn(f"must end in cross/{p}", r.stderr)


FLOCK = shutil.which("flock") and shutil.which("sha256sum") and BASH


@unittest.skipUnless(FLOCK, "needs flock, sha256sum and GNU stat (the test hosts')")
class HoltCrossSysrootLock(unittest.TestCase):
    """A build holds CACHE/.lock-VM shared to its end, so that no maker replaces the sysroot
    it links against (a fake world: rustup, cargo, clang and ld.lld stubs, a current sysroot)."""

    def test_build_holds_the_sysroot_lock_shared(self):
        d = tempfile.mkdtemp(prefix="t2-i10l-")
        self.addCleanup(shutil.rmtree, d, True)
        home, work, cache, bind = (os.path.join(d, x) for x in ("home", "work", "cache", "bin"))
        lockf, probe = os.path.join(cache, ".lock-freebsd14"), os.path.join(d, "probe")

        def put(path, text, mode=0o644):
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write(text)
            os.chmod(path, mode)
        put(os.path.join(home, ".cargo", "bin", "rustup"),
            '#!/bin/sh\ncase "$1 $4" in\n "run --print") echo /fake/sysroot ;;\n "run -vV") printf "rustc 1.95.0 (fake)\\ncommit-hash: %s\\n" ' + "ef" * 20 + ' ;;\n'
            ' run*) echo "rustc 1.95.0 (fake)" ;;\n target*) echo x86_64-unknown-freebsd ;;\nesac\n', 0o755)
        put(os.path.join(home, ".cargo", "bin", "cargo"),
            '#!/usr/bin/env bash\nif flock -n -x "$LOCKF" true; then echo free >"$PROBE"; else echo held >"$PROBE"; fi\n'
            'mkdir -p "$CARGO_TARGET_DIR/x86_64-unknown-freebsd/release"\n'
            'echo fake >"$CARGO_TARGET_DIR/x86_64-unknown-freebsd/release/bko-holt"\n', 0o755)
        put(os.path.join(bind, "clang"), '#!/bin/sh\necho "fake clang 1"\n', 0o755)
        put(os.path.join(bind, "ld.lld"), '#!/bin/sh\necho "fake lld 1"\n', 0o755)
        img = os.path.join(work, "vms", "freebsd14", "freebsd14.qcow2")
        put(img, "image")
        put(os.path.join(work, "vms", "freebsd14", "id_ed25519"), "key")
        st = os.stat(img)
        sr = os.path.join(cache, "sysroot", "freebsd14")
        put(os.path.join(sr, ".image"), f"vms/freebsd14/freebsd14.qcow2\nfreebsd14.qcow2 {st.st_size} {int(st.st_mtime)}\n")
        put(os.path.join(sr, ".digest"), "ab" * 32 + "\n")
        src = os.path.join(d, "src")
        for n in ("Cargo.toml", "Cargo.lock", "LICENSE", "src/main.rs", "tests/t.rs"):
            put(os.path.join(src, n), "")
        os.makedirs(os.path.join(d, "tmp"))
        out, info = os.path.join(d, "t2", "CODE", "cross", "freebsd"), os.path.join(d, "info.json")
        env = dict(os.environ, HOME=home, BKO_WORK=work, HOLT_CROSS_CACHE=cache, HOLT_SRC=src, HOLT_OUT=out,
                   HOLT_LOGS=os.path.join(d, "logs"), HOLT_INFO=info, TMPDIR=os.path.join(d, "tmp"),
                   PATH=bind + os.pathsep + os.environ["PATH"], LOCKF=lockf, PROBE=probe,
                   HOLT_CROSS_LLVM_ROOT=os.path.join(d, "nollvm"))
        r = subprocess.run([BASH, os.path.join(H1D, "holt-cross.sh"), "freebsd"], capture_output=True, text=True,
                           env=env, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(probe) as f:
            self.assertEqual(f.read().strip(), "held", "the lock is held while cargo builds")
        self.assertTrue(os.path.isfile(os.path.join(out, "bko-holt")))
        self.assertEqual(subprocess.run(["flock", "-n", "-x", lockf, "true"]).returncode, 0, "let go at the end")
        j = jload_file(info)
        self.assertEqual((j["build"], j["kind"]), ("cross:1.95.0:freebsd14@" + "ab" * 6, "cross"))
        self.assertTrue(j["clang"] and j["lld"], j)


class E2Exit(unittest.TestCase):
    """holt-e2.sh's exit status, which holt-ref.py takes for the verdict of steps 0 to 2: its last lines,
    from `verdict`'s definition and the three calls, over step files of the test's."""

    PASS = ("same type\nE2 step 0 openbsd: PASS\n", "E2 step 1 openbsd: PASS\n",
            "E2 step 2 openbsd: PASS, 1873 tests; 2 accepted failures (holt-e2-accepted.md)\n")

    def rc(self, *steps):
        with open(os.path.join(H1D, "holt-e2.sh")) as f:
            text = f.read()
        head = re.search(r"^verdict\(\) .*\n", text, re.M).group(0)
        calls = re.findall(r'^verdict "\$OUT/step\d\.txt"\n', text, re.M)
        last = text[text.rindex(calls[-1]) + len(calls[-1]):]
        self.assertEqual(len(calls), 3)
        with tempfile.TemporaryDirectory(prefix="t2-e2-") as d:
            for n, s in enumerate(steps):
                with open(os.path.join(d, f"step{n}.txt"), "w") as f:
                    f.write(s)
            r = subprocess.run(["bash", "-c", "set -uo pipefail\nOUT=$1 PLATFORM=openbsd\n: >\"$OUT/e2.txt\"\n" + head
                                + "".join(calls) + last, "e2", d], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stderr, "")
        return r.returncode

    def test_three_passes(self):
        self.assertEqual(self.rc(*self.PASS), 0)

    def test_anything_else(self):
        trace = 'Traceback (most recent call last):\n  File "x", line 1\nValueError: a: not a 64-bit little-endian ELF file\n'
        for n in range(3):
            for what, text in (("a crash", trace), ("no line", ""), ("a FAIL", f"E2 step {n} openbsd: FAIL (needed differ)\n"),
                               ("another platform's", self.PASS[n].replace("openbsd", "netbsd"))):
                with self.subTest(step=n, what=what):
                    self.assertEqual(self.rc(*self.PASS[:n], text, *self.PASS[n + 1:]), 1)


@unittest.skipUnless(FLOCK and shutil.which("ss") and os.path.ismount("/dev/shm"), "needs flock, ss and /dev/shm (the test hosts')")
class E2Room(unittest.TestCase):
    """holt-e2.sh's room (its header's "Room"; ref-20261228T2253) and a lost guest, in a fake world: vm-lib.sh,
    holt-cross.sh and cmp-run.sh are stubs, and the guest's commands go to a log."""

    # LOSE: the guest is gone from the first command that has it on.
    VM_LIB = """vm_boot() { echo "boot $*" >>"$LOG"; }
vm_halt() { :; }
vm_ssh() {
    [[ $1 == true ]] || echo "T=${T:-} $1" >>"$LOG"
    [[ -z ${LOSE:-} || $1 != *"$LOSE"* ]] || : >"$LOG.lost"
    [[ ! -e $LOG.lost ]] || return 255
    case $1 in
        *"cargo test"*) echo '{"reason": "compiler-artifact", "target": {"kind": ["lib"], "name": "a"}, "profile": {"test": true}, "executable": "/n/a"}' ;;
        *--test-threads*) printf 'test t ... ok\\n\\ntest result: ok. 1 passed\\n' ;;
        *"tar -xf"*|"cat >"*) cat >/dev/null ;;
    esac
}
vm_put() { vm_ssh "cat >$2" <"$1"; }
"""
    CROSS = """#!/usr/bin/env bash
echo "cross incremental=${CARGO_INCREMENTAL:-} debug=${CARGO_PROFILE_DEV_DEBUG:-} $1 $2" >>"$LOG"
mkdir -p "$3" "$TMPDIR/e2/holt" "$TMPDIR/e2-target"
echo "$TMPDIR/e2/holt" >"$3/tree"
for n in a b; do echo x >"$TMPDIR/e2-target/$n"; printf 'lib-%s\\t1\\t%s\\n' $n "$TMPDIR/e2-target/$n"; done >"$3/artifacts.tsv"
"""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-e2r-")
        self.addCleanup(shutil.rmtree, self.d, True)
        h = os.path.join(self.d, "testvm", "holttest1d")
        os.makedirs(h)
        for n in ("holt-e2.sh", "holt_e2.py", "holt-e2-accepted.md", "illumos-cc.sh"):
            shutil.copy(os.path.join(H1D, n), h)
        self.log, self.out, self.tool = (os.path.join(self.d, x) for x in ("log", "out", "testvm/holttest1d/holt-e2.sh"))
        cmp_run = '#!/usr/bin/env bash\necho "cmp-run $*" >>"$LOG"\n'
        for path, text in (("testvm/vm-lib.sh", self.VM_LIB), ("testvm/holttest1d/holt-cross.sh", self.CROSS),
                           ("cmp-run.sh", cmp_run), ("vm", "x"), ("x", "x")):
            with open(os.path.join(self.d, path), "w") as f:
                f.write(text)
            os.chmod(os.path.join(self.d, path), 0o755)
        os.makedirs(os.path.join(self.d, "tmp"))

    def e2(self, *args, **env):
        r = subprocess.run([BASH, self.tool, *args, os.path.join(self.d, "vm"), os.path.join(self.d, "x"), self.out],
                           capture_output=True, text=True, timeout=120,
                           env=dict(os.environ, LOG=self.log, BKO_WORK=self.d, TMPDIR=os.path.join(self.d, "tmp"),
                                    HOLT_CMP_RUN=os.path.join(self.d, "cmp-run.sh"), HOLT_RAM_ROOT="/dev/shm", **env))
        with open(self.log) as f:
            return r, f.read()

    def step2(self):
        with open(os.path.join(self.out, "step2.txt")) as f:
            return f.read().splitlines()[-1]

    def test_the_reservation_is_the_guest_s_memory_and_2(self):
        for plat in sorted(holt_e2.TEST_PLATFORMS):
            with self.subTest(plat):
                if os.path.exists(self.log):
                    os.remove(self.log)
                _, res = self.e2("--reserved", f"t2-{os.getpid()}", plat)
                _, log = self.e2(plat)
                mem = int(re.search(r"^boot .* --memory (\d+)$", log, re.M)[1])
                self.assertEqual(mem, 8192)
                self.assertRegex(res, rf"^cmp-run --reserve \d+ {mem // 1024 + 2} env TMPDIR=/dev/shm/t2e-")

    def test_both_builds_are_small_and_the_native_one_is_bounded(self):
        for plat in ("freebsd", "openbsd"):
            _, log = self.e2(plat)
            self.assertIn(f"cross incremental=0 debug=0 --tests {plat}\n", log)
            build = [ln for ln in log.splitlines() if "cargo test" in ln][-1]
            for w in ("CARGO_INCREMENTAL=0 ", "CARGO_PROFILE_DEV_DEBUG=0 ", "CARGO_BUILD_JOBS=2 "):
                self.assertIn(w, build)
            self.assertLessEqual(int(re.match(r"T=(\d+) ", build)[1]), 1800)
            # (OpenBSD's 4 GiB data limit a process, which the lib test's rustc passes)
            self.assertEqual("ulimit -d unlimited;" in build, plat == "openbsd")
            self.assertRegex(self.step2(), rf"^E2 step 2 {plat}: PASS, 1 tests")
            self.assertNotIn("bulkfree", log)

    def test_dragonfly_frees_blocks_between_the_halves(self):
        _, log = self.e2("dragonfly")
        what = [w for ln in log.splitlines() for w in ("--test-threads", "bulkfree", "cargo test") if w in ln]
        self.assertEqual(what, ["--test-threads"] * 2 + ["bulkfree", "cargo test", "--test-threads"])
        self.assertEqual(log.count("hammer2 bulkfree /"), 2, "HAMMER2 frees at the second pass")

    def test_dragonfly_s_lib_tests_get_longer(self):
        with open(os.path.join(self.d, "testvm/holttest1d/holt-cross.sh"), "a") as f:
            f.write("sed -i 's/^lib-a/lib-bko_holt/' \"$3/artifacts.tsv\"\n")
        for plat, t in (("dragonfly", "7200"), ("freebsd", "3600")):
            os.path.exists(self.log) and os.remove(self.log)
            _, log = self.e2(plat)
            ts = [ln.split()[0] for ln in log.splitlines() if "e2-target" in ln and "--test-threads" in ln]
            self.assertEqual(ts, ["T=" + t, "T=3600"], plat)   # (lib-bko_holt, then lib-b)

    def test_a_guest_lost_in_the_tests_ends_the_run(self):
        _, log = self.e2("netbsd", LOSE="--test-threads")
        self.assertEqual(log.count("--test-threads"), 1, "the other binaries are not tried")
        self.assertNotIn("cargo test", log)
        self.assertEqual(self.step2(), "E2 step 2 netbsd: FAIL (no test results: native; no native build: "
                                       "the guest is lost: it stopped answering ssh)")

    def test_a_guest_lost_in_the_copies_or_the_build(self):
        _, log = self.e2("netbsd", LOSE="cat >" + os.path.join(self.d, "tmp", "e2-target"))
        self.assertNotIn("--test-threads", log)
        self.assertIn("no native build: the guest is lost", self.step2())
        os.remove(self.log + ".lost")
        self.e2("netbsd", LOSE="cargo test")
        self.assertIn("native build failed (exit 255, the guest is lost: it stopped answering ssh)", self.step2())

    def test_a_full_ram_disk_is_named(self):
        df = os.path.join(self.d, "bin", "df")
        os.makedirs(os.path.dirname(df))
        with open(df, "w") as f:
            f.write("#!/bin/sh\necho Avail\necho ' 0M'\n")
        os.chmod(df, 0o755)
        self.e2("netbsd", LOSE="--test-threads", PATH=os.path.dirname(df) + os.pathsep + os.environ["PATH"])
        self.assertIn("is full, so QEMU paused it", self.step2())


@unittest.skipUnless(FLOCK, "needs flock, sha256sum and GNU stat (the test hosts')")
class HoltCrossTier3(unittest.TestCase):
    """I11: openbsd and dragonfly build with the pinned 1.95.0 and -Zbuild-std (rustup has no std
    for them; RUSTC_BOOTSTRAP=1 for -Z on a stable toolchain), OpenBSD's with -Zcf-protection=branch, and OpenBSD's lld takes -lNAME as OpenBSD's
    ld does (a fake world: rustup, cargo, clang and ld.lld stubs, a current sysroot).  The same world builds
    illumos (tier 2, test_illumos)."""

    def build(self, plat, vm, target, libs=(), dirs=(), boot="1", needed=("libc.so.7",), refused=None):
        d = tempfile.mkdtemp(prefix="t2-i11-")
        self.addCleanup(shutil.rmtree, d, True)
        home, work, cache, bind = (os.path.join(d, x) for x in ("home", "work", "cache", "bin"))

        def put(path, text, mode=0o644):
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write(text)
            os.chmod(path, mode)
        put(os.path.join(home, ".cargo", "bin", "rustup"),
            '#!/bin/sh\ncase "$1 $4" in\n "run --print") echo /fake/sysroot ;;\n "run -vV") printf "rustc 1.95.0 (fake)\\ncommit-hash: %s\\n" ' + "ef" * 20 + ' ;;\n'
            ' run*) echo "rustc 1.95.0 (fake)" ;;\n component*) echo rust-src ;;\n target*) ;;\nesac\n', 0o755)
        put(os.path.join(home, ".cargo", "bin", "cargo"),
            '#!/usr/bin/env bash\nprintf "%s\\n" "$RUSTUP_TOOLCHAIN" "$RUSTFLAGS" "$*" "${RUSTC_BOOTSTRAP:-}" >"$PROBE"\n'
            f'mkdir -p "$CARGO_TARGET_DIR/{target}/release"\ncp "$FAKE_ELF" "$CARGO_TARGET_DIR/{target}/release/bko-holt"\n', 0o755)
        put(os.path.join(bind, "clang"), '#!/bin/sh\necho "fake clang 1"\n', 0o755)
        put(os.path.join(bind, "ld.lld"), '#!/bin/sh\nprintf "%s\\n" "$@"\n', 0o755)
        img = os.path.join(work, "vms", vm, vm + ".qcow2")
        put(img, "image")
        put(os.path.join(work, "vms", vm, "id_ed25519"), "key")
        st = os.stat(img)
        sr = os.path.join(cache, "sysroot", vm)
        put(os.path.join(sr, ".image"), f"vms/{vm}/{vm}.qcow2\n{vm}.qcow2 {st.st_size} {int(st.st_mtime)}\n"
            + ("digest linkface\n" if plat == "openbsd" else ""))   # (I11's digest of reorder_libs' libraries)
        put(os.path.join(sr, ".digest"), "cd" * 32 + "\n")
        for lib in libs:
            put(os.path.join(sr, "usr", "lib", lib), "")
        for x in dirs:
            os.makedirs(os.path.join(sr, x), exist_ok=True)
        src = os.path.join(d, "src")
        for n in ("Cargo.toml", "Cargo.lock", "LICENSE", "src/main.rs", "tests/t.rs"):
            put(os.path.join(src, n), "")
        tmp = os.path.join(d, "tmp")
        os.makedirs(tmp)
        out, info, probe = os.path.join(d, "t2", "CODE", "cross", plat), os.path.join(d, "info.json"), os.path.join(d, "probe")
        env = dict(os.environ, HOME=home, BKO_WORK=work, HOLT_CROSS_CACHE=cache, HOLT_SRC=src, HOLT_OUT=out,
                   HOLT_LOGS=os.path.join(d, "logs"), HOLT_INFO=info, TMPDIR=tmp,
                   PATH=bind + os.pathsep + os.environ["PATH"], PROBE=probe,
                   # (the fake clang and ld.lld, not a /usr/lib/llvm-N's: Bigfoot has one)
                   HOLT_CROSS_LLVM_ROOT=os.path.join(d, "nollvm"),
                   FAKE_ELF=elf(os.path.join(d, "fake-elf"), needed=needed, note_flags=6, interp="/usr/libexec/ld.so",
                                osabi=12))
        r = subprocess.run([BASH, os.path.join(H1D, "holt-cross.sh"), plat], capture_output=True, text=True,
                           env=env, timeout=120)
        if refused:   # (nothing lands, no info)
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertIn(refused, r.stderr)
            self.assertEqual((os.listdir(out), os.path.exists(info)), ([], False))
            return None
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(probe) as f:
            tc, flags, args, got_boot = f.read().split("\n")[:4]
        self.assertEqual(got_boot, boot, "-Z on the stable toolchain (tier 3 alone)")
        fix = "-C llvm-args=-unroll-runtime=false"   # (Rust issue 164297: docs/rust-fault-164297.md)
        self.assertTrue(flags.endswith(" " + fix), flags)
        self.assertEqual(jload_file(info)["rustc"], "rustc 1.95.0 (fake) " + fix)
        return tc, flags, args, jload_file(info), tmp

    def test_openbsd(self):
        tc, flags, args, info, tmp = self.build("openbsd", "openbsd8", "x86_64-unknown-openbsd",
                                                libs=("libc.so.103.0", "libc.so.104.0", "libc.so.97.2", "libc.a",
                                                      "libc++abi.so.10.0", "libcompiler_rt.a", "libm.so"))
        self.assertEqual(tc, "1.95.0")
        self.assertIn("-Zbuild-std=std,panic_unwind", args.split())
        self.assertNotIn("--offline", args.split(), "std's crates may come from crates.io")
        self.assertIn("--locked", args.split())
        self.assertIn("-Zcf-protection=branch", flags.split(), "IBT landing pads, std's included (D11)")
        self.assertIn("--remap-path-prefix=/fake/sysroot/lib/rustlib/src/rust=/rustc/src", flags.split())
        self.assertNotIn("/rustc/" + "ef" * 20, flags, "tier 3 keeps its /rustc/src (its bytes unchanged)")
        self.assertEqual(holt_e2.shape(info["out"])["load_flags"], ["E"], "execute-only, as OpenBSD's lld links")
        self.assertEqual((info["build"], info["toolchain"], info["tier"]),
                         ("cross:1.95.0:openbsd8@" + "cd" * 6, "1.95.0", 3))
        # The linker: -lNAME is the newest libNAME.so.MAJOR.MINOR (not libc.a), by name in DT_NEEDED.
        r = subprocess.run([os.path.join(tmp, "holt-cross-ld"), "-o", "x", "-L/usr/lib", "-lc", "-lc++abi", "-lcompiler_rt", "-lm",
                            "-lnone", "-l:libc.so.97.2"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["-o", "x", "-L" + os.path.join(os.path.dirname(tmp), "cache", "sysroot", "openbsd8", "usr", "lib"), "-l:libc.so.104.0", "-l:libc++abi.so.10.0", "-lcompiler_rt",
                                            "-lm", "-lnone", "-l:libc.so.97.2"])

    def test_dragonfly(self):
        tc, flags, args, info, tmp = self.build("dragonfly", "dragonfly6", "x86_64-unknown-dragonfly")
        self.assertEqual(tc, "1.95.0")
        self.assertIn("-Zbuild-std=std,panic_unwind", args.split())
        self.assertNotIn("-Zcf-protection=branch", flags.split(), "DragonFly's VM build has no landing pads")
        self.assertEqual(info["build"], "cross:1.95.0:dragonfly6@" + "cd" * 6)
        self.assertFalse(os.path.exists(os.path.join(tmp, "holt-cross-ld")))
        self.assertEqual(holt_e2.shape(info["out"])["load_flags"], ["RE"], "xonly is OpenBSD's alone")
        with open(os.path.join(tmp, "holt-cross-cc")) as f:
            cc = f.read()
        for w in ("-Wl,-pie", "-Wl,--dynamic-linker=/libexec/ld-elf.so.2", "-Wl,-rpath,/usr/lib/gcc80"):
            self.assertIn(w, cc, "as DragonFly's gcc links")

    def test_illumos(self):
        """Tier 2 (rustup's std), the sysroot of omnios60, the VM build's guest, whose
        ooce/developer/rust links with gcc 15: its crt objects from /opt/gcc-15 and its
        runtime's runpath /usr/gcc/15/lib/amd64, as the VM build's (E2 step 0, 2026-12-19)."""
        gcc = "opt/gcc-15/lib/gcc/x86_64-pc-solaris2.11/15.2.0"
        tc, flags, args, info, tmp = self.build("illumos", "omnios60", "x86_64-unknown-illumos", dirs=(gcc,), boot="")
        self.assertEqual(tc, "1.95.0")
        self.assertIn("--offline", args.split(), "rustup's std: nothing fetched")
        self.assertIn("--remap-path-prefix=/fake/sysroot/lib/rustlib/src/rust=/rustc/" + "ef" * 20, flags.split(),
                      "std's sources /rustc/HASH, rust-src or not: the same bytes on every host (2026-12-19)")
        self.assertEqual((info["build"], info["sysroot_guest"], info["tier"]),
                         ("cross:1.95.0:omnios60@" + "cd" * 6, "omnios60", 2))
        sr = os.path.join(os.path.dirname(tmp), "cache", "sysroot", "omnios60")
        with open(os.path.join(tmp, "holt-cross-cc")) as f:
            cc = f.read()
        for w in ("--gcc-install-dir=" + os.path.join(sr, gcc), "-L" + os.path.join(sr, "usr/gcc/15/lib/amd64"),
                  "-Wl,-rpath,/usr/gcc/15/lib/amd64"):
            self.assertIn(w, cc, "as omnios60's gcc 15 links")
        self.assertNotIn("gcc/14", cc)
        self.assertTrue(os.path.exists(os.path.join(tmp, "holt-cross-ld")), "Solaris ld's arguments, for lld")
        # libgcc linked statically: -lgcc_s is gcc's libgcc_eh.a (holt:oi2610, 2026-12-21).
        r = subprocess.run([os.path.join(tmp, "holt-cross-ld"), "-C", "-z", "ignore", "-lgcc_s", "-z", "record", "-lc"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["--eh-frame-hdr", "--dynamic-linker=/usr/lib/amd64/ld.so.1", "--as-needed",
                                            "-l:libgcc_eh.a", "--no-as-needed", "-lc"])

    def test_illumos_build_that_needs_libgcc_s_is_refused(self):
        self.build("illumos", "omnios60", "x86_64-unknown-illumos", dirs=("opt/gcc-15/lib/gcc/x86_64-pc-solaris2.11/15.2.0",),
                   boot="", needed=("libgcc_s.so.1", "libc.so.1"), refused="DT_NEEDED names libgcc_s.so.1")


def jload_file(path):
    with open(path) as f:
        return json.load(f)


if __name__ == "__main__":
    unittest.main()
