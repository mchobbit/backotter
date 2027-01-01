"""stick/img_pair.py and img_pair_linux.py (docs/design/img-speed.md, C2): a rescue image and its test copy, the only one
of the two that is booted, are one build.

`copy` makes the six VM platforms' test copy from the release image, `check` holds every build to it, Linux's two images
of one layer too.  Here both run over small images with the real stick/P/boot-tail.*, and what they refuse; the boot
loader's file as the real build.sh writes it, and the GRUB menu as the real make-img.sh does, with and without --test, so
that a change there which they don't know fails here, not in the next image round; and make-img-bsd.sh, with this
machine as its build VM, when the image's listing fails.  img-one.sh's use of them is in test_img_inputs.py,
test_img_refresh*.py.

No host, no VM.  LinuxMakeImg needs Linux's image tools, as test_arm64_image.py's MakeImgMenu does (it runs on the farm
hosts).  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import contextlib
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
import warnings

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_arm64_image as A  # noqa: E402  (a small fake ISO, slim and layer for make-img.sh)
import test_img_inputs as T  # noqa: E402
import test_img_refresh as R  # noqa: E402  (Linux's images)
import test_img_refresh_bsd as B  # noqa: E402

rd, wr, STICK = T.rd, T.wr, T.STICK
P = B._load("img_pair_t", os.path.join(STICK, "img_pair.py"))
import img_pair_linux as L  # noqa: E402  (from stick/, which img_pair.py puts on the path, as it does to import it)
IID = "0123abcd-0000-4000-8000-000000000000"
VM = [p for p in T.II.PLATFORMS if p != "linux"]
SAME = [p for p in VM if p not in P.BOOT_FILE]


def sha(b):
    return hashlib.sha256(b).hexdigest()


def rb(path):
    with open(path, "rb") as f:
        return f.read()


def wb(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def tail(platform, which):
    return rb(os.path.join(STICK, platform, "boot-tail." + which))


class Case(unittest.TestCase):
    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-pair-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for k, v in {"S": STICK, "BKO_XORRISO": os.path.join(self.t, "xorriso")}.items():
            old = os.environ.get(k)
            os.environ[k] = v
            self.addCleanup(lambda k=k, old=old: os.environ.pop(k) if old is None else os.environ.update({k: old}))
        self.d = os.path.join(self.t, "d")

    def run_it(self, cmd, platform):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), warnings.catch_warnings():
            warnings.simplefilter("ignore")     # (unittest shows ResourceWarnings, on stderr)
            rc = P.main([cmd, "--platform", platform, "--dir", self.d])
        return rc, out.getvalue(), err.getvalue()

    def refused(self, cmd, platform, why):
        rc, out, err = self.run_it(cmd, platform)
        self.assertEqual((rc, out), (3, ""), err)
        self.assertRegex(err, r"\Aimg_pair: " + why)

    def ok(self, platform):
        rc, out, err = self.run_it("check", platform)
        self.assertEqual((rc, err), (0, ""))
        return json.loads(out)

    def edit(self, name, fn):
        """The listing NAME, its lines through FN."""
        f = os.path.join(self.d, name)
        wr(f, "".join(x + "\n" for x in sorted(fn(rd(f).splitlines()))))


class VmPair(Case):
    """The six VM platforms: the test copy is the release image, but for the end of the boot loader's file."""

    def release(self, platform, extra=b""):
        """DIR with a release image as make-img-bsd.sh leaves it, and an empty test/."""
        shutil.rmtree(self.d, True)
        key = P.BOOT_FILE.get(platform)
        self.boot = b"# The boot loader's file\n" + tail(platform, "release") if key else b""
        self.img = b"\xebboot code" + os.urandom(5000) + self.boot + os.urandom(3000) + extra + b"end"
        lines = ["root\t/\td\t0755\t0:0\t0\t-\t-", "root\t/bin/sh\tf\t0555\t0:0\t9\t" + "5" * 64 + "\t-",
                 "root\t/bin/csh\tl\t0777\t0:0\t0\tsh\t-"]
        if key:
            lines.append(f"{key}\tf\t0644\t0:0\t{len(self.boot)}\t{sha(self.boot)}\t-")
        wb(os.path.join(self.d, "x.img"), self.img)
        wr(os.path.join(self.d, "os-tree.txt"), "".join(x + "\n" for x in sorted(lines)))
        wr(os.path.join(self.d, "build.log"), f"Assembling\nWrote ./x.img (1 MiB), image {IID}\n")
        wr(os.path.join(self.d, "room.json"), '{"free_kib": 1}\n')
        os.mkdir(os.path.join(self.d, "test"))

    def pair(self, platform):
        self.release(platform)
        rc, out, err = self.run_it("copy", platform)
        self.assertEqual((rc, err), (0, ""))
        return out

    def test_byte_for_byte_on_four_platforms(self):
        self.assertEqual(SAME, ["openbsd", "dragonfly", "illumos", "haiku"])
        for p in SAME:
            with self.subTest(platform=p):
                out = self.pair(p)
                self.assertEqual(out, f"The release image, byte for byte\nWrote test/x.img (0 MiB), image {IID}\n")
                for n in ("x.img", "os-tree.txt", "room.json"):
                    self.assertEqual(rb(os.path.join(self.d, "test", n)), rb(os.path.join(self.d, n)), n)
                self.assertEqual(self.ok(p), {"platform": p, "release_sha256": sha(self.img), "test_sha256": sha(self.img),
                                              "entries": 3, "differs": []})

    def test_but_for_the_boot_files_end_on_freebsd_and_netbsd(self):
        self.assertEqual(sorted(P.BOOT_FILE), ["freebsd", "netbsd"])
        for p, key in P.BOOT_FILE.items():
            with self.subTest(platform=p):
                self.pair(p)
                new = self.boot[:-len(tail(p, "release"))] + tail(p, "test")
                got = rb(os.path.join(self.d, "test", "x.img"))
                self.assertEqual(got, self.img.replace(self.boot, new))
                self.assertEqual(rd(os.path.join(self.d, "test", "os-tree.txt")),
                                 rd(os.path.join(self.d, "os-tree.txt")).replace(sha(self.boot), sha(new)))
                c = self.ok(p)
                self.assertEqual((c["release_sha256"], c["test_sha256"], c["differs"]),
                                 (sha(self.img), sha(got), [key.replace("\t", ":")]))

    def test_the_two_ends_are_as_long_as_each_other_and_only_the_tests_talks_on_the_serial_port(self):
        for p in P.BOOT_FILE:
            a, b = tail(p, "release"), tail(p, "test")
            self.assertEqual(len(a), len(b), p)
            for x in (a, b):
                self.assertTrue(x.endswith(b"\n") and b"\0" not in x)
            live = [x for x in a.splitlines() if not x.startswith(b"#")]
            self.assertEqual(live, {"freebsd": [b'autoboot_delay="10"', b'bko_menu_delay="NO"'], "netbsd": [b"timeout=5"]}[p])
            self.assertRegex(b, {"freebsd": rb'(?m)^console="comconsole,', "netbsd": rb"(?m)^consdev=com0,"}[p])

    def test_the_real_build_sh_ends_its_file_so_with_and_without_test(self):
        """build.sh's own block, run here: the file of a --test build (by hand) is the test copy's."""
        for p, end, pre in (("freebsd", "} >root/boot/loader.conf", "GRAID_OFF=kern.geom.raid.enable=0; mkdir -p root/boot"),
                            ("netbsd", '} >"$r/boot.cfg"', "in=in r=root; mkdir root; kernel_release() { echo 11.1; }")):
            with self.subTest(platform=p):
                src = rd(os.path.join(STICK, p, "build.sh")).splitlines()
                j = next(i for i, x in enumerate(src) if x.strip() == end)
                i = max(n for n in range(j) if src[n].strip() == "{")
                out = {}
                for t in "01":
                    w = os.path.join(self.t, p + t)
                    for which in ("release", "test"):
                        wb(os.path.join(w, "in", "boot-tail." + which), tail(p, which))
                    r = subprocess.run(["sh", "-euc", pre + "\n" + "\n".join(src[i:j + 1])], cwd=w,
                                       env={**os.environ, "TEST": t}, capture_output=True, text=True)
                    self.assertEqual((r.returncode, r.stderr), (0, ""))
                    out[t] = rb(os.path.join(w, "root", P.BOOT_FILE[p].split("\t/")[1]))
                self.assertTrue(out["0"].endswith(b"\n" + tail(p, "release")))
                self.assertEqual(out["1"], out["0"][:-len(tail(p, "release"))] + tail(p, "test"))
                # make-img-bsd.sh takes them into the VM.
                conf = subprocess.run([T.BASH, "-c", f'. "{STICK}/{p}/platform.conf"; echo "${{BUILD_FILES[*]}}"'],
                                      capture_output=True, text=True)
                self.assertEqual(conf.stdout.split()[:2], ["boot-tail.release", "boot-tail.test"], conf.stderr)

    def test_a_copy_needs_the_boot_file_as_the_listing_has_it_in_one_place(self):
        for p in P.BOOT_FILE:
            name = P.BOOT_FILE[p].split("\t")[1]
            with self.subTest(platform=p):
                self.release(p)
                self.edit("os-tree.txt", lambda ls: [x for x in ls if name not in x])
                self.refused("copy", p, f"the release image's listing has no root:{name}")
                self.release(p)
                self.edit("os-tree.txt", lambda ls: [x.replace(sha(self.boot), "7" * 64) for x in ls])
                self.refused("copy", p, f"the release image has root:{name}, as its listing has it .* in 0 places, not in")
                self.release(p, extra=b"# The boot loader's file\n" + tail(p, "release"))
                self.refused("copy", p, f"the release image has root:{name}, as its listing has it .* in 2 places, not in one")
                # (Another file that ends so is not it: its hash isn't the listing's.)
                self.release(p, extra=b"# Another file, or an older block\n" + tail(p, "release"))
                self.assertEqual(self.run_it("copy", p)[0], 0)
                self.assertEqual(self.ok(p)["differs"], [f"root:{name}"])

    def test_ends_of_two_lengths_are_refused(self):
        s = os.path.join(self.t, "stick")
        shutil.copytree(os.path.join(STICK, "netbsd"), os.path.join(s, "netbsd"))
        os.environ["S"] = s
        for text in ("timeout=1\n", rd(os.path.join(STICK, "netbsd", "boot-tail.release"))):
            wr(os.path.join(s, "netbsd", "boot-tail.test"), text)
            self.release("netbsd")
            self.refused("copy", "netbsd", r"stick/netbsd/boot-tail.release and boot-tail.test have 30 and \d+ bytes")
            self.assertEqual(os.listdir(os.path.join(self.d, "test")), [])

    def test_no_listing_or_an_empty_one_is_refused(self):
        for cmd, n in (("copy", "os-tree.txt"), ("check", "os-tree.txt"), ("check", "test/os-tree.txt")):
            for how in ("empty", "missing"):
                with self.subTest(cmd=cmd, listing=n, how=how):
                    self.pair("openbsd")
                    f = os.path.join(self.d, n)
                    wr(f, "") if how == "empty" else os.remove(f)
                    self.refused(cmd, "openbsd", f"{n} is {how}: that image's tree listing failed")

    def test_any_other_byte_is_refused(self):
        def flip(at):
            def f(b):
                b = bytearray(b)
                b[at] ^= 1
                return bytes(b)
            return f
        for p in ("illumos", "netbsd"):
            for what, sub, fn in (("the boot code", "test", flip(3)), ("the last byte", "test", flip(-1)),
                                  ("the release image", "", flip(-2)), ("cut short", "test", lambda b: b[:-1]),
                                  ("longer", "test", lambda b: b + b"\0")):
                with self.subTest(platform=p, what=what):
                    self.pair(p)
                    f = os.path.join(self.d, sub, "x.img")
                    wb(f, fn(rb(f)))
                    self.refused("check", p, r"they differ at byte \d+")
        # In the boot file itself: another end than boot-tail.test's, and the release's own.
        self.pair("netbsd")
        f = os.path.join(self.d, "test", "x.img")
        wb(f, rb(f).replace(b"timeout=1\n", b"timeout=9\n"))
        self.refused("check", "netbsd", r"they differ at byte \d+, not in the end of root:/boot.cfg")
        wb(f, self.img)
        self.refused("check", "netbsd", r"they differ at byte \d+")

    def test_a_listing_that_isnt_the_releases_is_refused_by_name(self):
        def with_(line):
            return lambda ls: ls + [line]
        for what, fn, why in (
                ("a file more", with_("root\t/etc/extra\tf\t0644\t0:0\t1\taa\t-"), "1 entry: root:/etc/extra"),
                ("a lost link", lambda ls: [x for x in ls if "/bin/csh" not in x], "1 entry: root:/bin/csh"),
                ("a link's target", lambda ls: [x.replace("\tsh\t", "\tash\t") for x in ls], "1 entry: root:/bin/csh"),
                ("a mode", lambda ls: [x.replace("\t0555\t", "\t4555\t") for x in ls], "1 entry: root:/bin/sh"),
                ("an owner", lambda ls: [x.replace("\t0555\t0:0", "\t0555\t0:5") for x in ls], "1 entry: root:/bin/sh")):
            for p in ("haiku", "freebsd"):
                with self.subTest(what=what, platform=p):
                    self.pair(p)
                    self.edit("test/os-tree.txt", fn)
                    self.refused("check", p, "their file systems differ in " + why + r"\n\Z")
        self.pair("freebsd")
        self.edit("test/os-tree.txt", lambda ls: [re.sub(r"(/boot/loader.conf\tf\t)0644", r"\g<1>0600", x) for x in ls])
        self.refused("check", "freebsd", "the test copy's listing is not the release's with stick/freebsd/boot-tail.test in "
                                         "root:/boot/loader.conf")

    def test_two_builds_are_refused_with_what_differs(self):
        """What rounds up to round-20261217 published: a build that never booted beside one that did."""
        self.pair("openbsd")
        two = ["/.disk/backotter.json", "/bsd", "/etc/fstab", "/var/db/host.random"]
        for n, h in (("os-tree.txt", "a"), ("test/os-tree.txt", "b")):
            self.edit(n, lambda ls: ls + [f"root\t{x}\tf\t0600\t0:0\t1\t{h * 64}\t-" for x in two])
        self.refused("check", "openbsd", "their file systems differ in 4 entries: " + ", ".join("root:" + x for x in two))
        # illumos: links that one build kept and the other lost, however many.
        self.pair("illumos")
        self.edit("os-tree.txt", lambda ls: ls + [f"archive\t/usr/lib/{i:03}.so\tl\t0777\t0:0\t0\tx\t-" for i in range(433)])
        self.refused("check", "illumos", r"their file systems differ in 433 entries: archive:/usr/lib/000.so, .*, \.\.\.")

    def test_one_image_each(self):
        self.pair("haiku")
        wr(os.path.join(self.d, "y.img"), "another\n")
        self.refused("check", "haiku", "not one image in .*: x.img, y.img")
        self.refused("copy", "haiku", "not one image in .*: x.img, y.img")
        os.remove(os.path.join(self.d, "y.img"))
        os.remove(os.path.join(self.d, "test", "x.img"))
        self.refused("check", "haiku", "not one image in .*test: none")

    def test_linux_has_no_copy(self):
        with self.assertRaises(SystemExit) as c, contextlib.redirect_stderr(io.StringIO()):
            P.main(["copy", "--platform", "linux", "--dir", self.d])
        self.assertEqual(c.exception.code, 2)


class LinuxPair(Case):
    """Linux: two images of one layer, and what each run of make-img.sh makes its own."""

    ALL = ["iso:/.disk/backotter.json", "iso:/.disk/casper-uuid-generic", "iso:/boot.catalog", "iso:/boot/grub/grub.cfg",
           "iso:/casper/initrd", "iso:/md5sum.txt", "layout:/gpt/part/2", "layout:/gpt/part/3"]

    def setUp(self):
        super().setUp()
        wr(os.path.join(self.t, "xorriso"), R.XORRISO, 0o755)
        self.pair()

    def image(self, sub, tree=None, esp=None, cfg=None, sums=True, **kw):
        """DIR/SUB's image and listing, anew: TREE changes the ISO's files (md5sum.txt then made to fit, but with
        SUMS False), ESP and CFG the partitions."""
        files, e, c, _ = R.linux_files(b"kernel\n", b"initrd\n", b"the layer\n", b"9\n", sub == "test")
        if tree:
            tree(files)
            if sums:
                files["/md5sum.txt"] = R.md5sums(files)
        os.makedirs(os.path.join(self.d, sub), exist_ok=True)
        R.linux_image(os.path.join(self.d, sub, "x.img"), files, esp(e) if esp else e, cfg(c) if cfg else c, **kw)
        lines = [f"iso\t{p}\tf\t0444\t-\t{len(b)}\t{sha(b)}\t-" for p, b in files.items()]
        lines += ["iso\t/\td\t0555\t-\t0\t-\t-", "layer\t/\td\t0755\t0:0\t0\t-\t-",
                  "layer\t/etc/passwd\tf\t0644\t0:0\t1\tpw\t-"]
        wr(os.path.join(self.d, sub, "os-tree.txt"), "".join(x + "\n" for x in sorted(lines)))

    def pair(self):
        self.image("")
        self.image("test")

    def test_what_each_run_makes_its_own_is_named(self):
        c = self.ok("linux")
        self.assertEqual(c["differs"], self.ALL)
        self.assertEqual((c["release_sha256"], c["test_sha256"]),
                         tuple(sha(rb(os.path.join(self.d, x, "x.img"))) for x in ("", "test")))

    def test_a_file_outside_the_list_is_refused(self):
        self.image("test", tree=lambda t: t.update({"/casper/vmlinuz": b"another\n"}))
        self.refused("check", "linux", r"their file systems differ in 1 entry: iso:/casper/vmlinuz\n")
        self.image("test", tree=lambda t: t.update({"/extra": b"x"}))
        self.refused("check", "linux", r"their file systems differ in 1 entry: iso:/extra\n")
        self.pair()
        for name, a, b in (("layer:/etc/passwd", "\tpw\t", "\tpx\t"),
                           ("iso:/boot/grub/grub.cfg", "cfg\tf\t0444", "cfg\tf\t0666")):
            with self.subTest(name=name):
                self.pair()
                self.edit("test/os-tree.txt", lambda ls: [x.replace(a, b) for x in ls])
                self.refused("check", "linux", f"their file systems differ in 1 entry: {name}\n")

    def test_a_listed_file_that_differs_in_more_than_its_ids_is_refused(self):
        def sets(path, fn):
            return lambda t: t.update({path: fn(t[path])})
        for path, fn, sums in (
                ("/.disk/backotter.json", lambda b: b.replace(b'"linux"', b'"other"'), True),
                ("/.disk/casper-uuid-generic", lambda b: b"0" * 36 + b"\n", True),
                ("/boot.catalog", lambda b: R.catalog((186, 9), platform=0), True),
                ("/boot/grub/grub.cfg", lambda b: b.replace(b"toram bko.restore", b"bko.restore"), True),
                ("/boot/grub/grub.cfg", lambda b: b.replace(L.SERIAL, b""), True),
                ("/boot/grub/grub.cfg", lambda b: b.replace(L.TEXT, b"    set gfxpayload=text"), True),
                ("/boot/grub/grub.cfg", lambda b: b.replace(b"vmlinuz  ---", b"vmlinuz quiet ---"), True),
                ("/boot/grub/grub.cfg", lambda b: b + b"set x=1\n", True),
                ("/casper/initrd", lambda b: b.replace(b"initrd", b"INITRD"), True),
                ("/md5sum.txt", lambda b: re.sub(rb"\S+(  ./casper/vmlinuz)", rb"0\1", b), False),
                ("/md5sum.txt", lambda b: re.sub(rb"\S+(  ./boot/grub/grub.cfg)", rb"0\1", b), False),
                ("/md5sum.txt", lambda b: re.sub(rb"\S+  ./casper/initrd\n", b"", b), False)):
            with self.subTest(path=path):
                self.image("test", tree=sets(path, fn), sums=sums)
                self.refused("check", "linux", re.escape(path) + (r" isn't what make-img.sh writes: .*\n" if path == L.MENU
                                                                  else r" differs in more than [^;]*\n"))

    def test_the_release_images_menu_is_held_to_its_own_words(self):
        """The test copy's menu is the one that boots, and right here.  The release image's own timeout, default and top
        entries' console no boot sees: each must be a release's, not only another than the copy's."""
        self.ok("linux")
        good = R.linux_menu(False)
        for what, menu, why in (
                ("no wait", good.replace(b"timeout=-1", b"timeout=0"), "line 1 is 'set timeout=0' in the release image and "
                                                                       "'set timeout=3' in the test copy"),
                ("a default", good.replace(L.CHOICE[0], b'set default="bko-restore-ram"'.ljust(64)),
                 "line 2 is 'set default=\"bko-restore-ram\"' in the release image and"),
                ("a default field too short to patch", good.replace(L.CHOICE[0], b'set default=""'),
                 "line 2 is 'set default=\"\"' in the release image and"),
                ("no splash", good.replace(L.SCREEN, b""), "line 5 is 'linux  /casper/vmlinuz toram bko.restore ---' in"),
                ("the serial line's too", good.replace(b"vmlinuz toram", b"vmlinuz" + L.SERIAL + b" toram"), "line 5 is "),
                ("VGA text", good.replace(L.KEEP, L.TEXT, 1), "line 4 is 'if .*' in the release image and 'if "),
                ("--test's, whole", R.linux_menu(True), "line 1 is 'set timeout=3' in the release image and"),
                ("a line less", good[:-2], "11 lines in the release image and 12 in the test copy")):
            with self.subTest(what=what):
                self.assertNotEqual(menu, good)
                self.image("", tree=lambda t: t.update({L.MENU: menu}))
                self.refused("check", "linux", f"{L.MENU} isn't what make-img.sh writes: {why}")

    def test_the_serial_console_is_the_tests_only(self):
        """The two images swapped: a release image made with --test."""
        self.image("", tree=lambda t: t.update({L.MENU: R.linux_menu(True)}))
        self.image("test", tree=lambda t: t.update({L.MENU: R.linux_menu(False)}))
        self.refused("check", "linux", f"{L.MENU} isn't what make-img.sh writes: line 1 is 'set timeout=3' in the release "
                                       "image and 'set timeout=-1' in the test copy")

    @unittest.skipUnless(T.BASH, "no bash")
    def test_the_menu_as_the_real_make_img_sh_writes_it(self):
        """make-img.sh's own lines, from its options to grub.cfg, run here with and without --test.  When this fails,
        --test changes something img_pair_linux.py doesn't name, and it would refuse the next Linux build."""
        src = rd(os.path.join(STICK, "make-img.sh"))
        parts = [re.search(x, src, re.M | re.S).group(0) for x in (
            r"^TIMEOUT=.*?^DEFAULT_FIELD=[^\n]*\n", r"^if \[\[ \$\{1:-\} == --test \]\]; then\n.*?^fi\n",
            r"^SCREEN=\n.*?'\n", r"^printf -v default_line .*?\nprintf -v default_line [^\n]*\n",
            r"^entry\(\) \{\n.*?^\} >\"\$work/grub\.cfg\"\n")]
        pre = ("work=$PWD arch=amd64 serial=ttyS0 LAYER=x grub_cmdline= SERIAL_CFG= PIN_CFG= BOOT_ENV_CFG= GFX_CFG= "
               'stock_firmware=\ndie() { echo "$*" >&2; exit 1; }\n')
        cfg = []
        for opt in ([], ["--test"]):
            r = subprocess.run([T.BASH, "-euo", "pipefail", "-c", pre + "".join(parts), "make-img.sh", *opt], cwd=self.t,
                               capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            cfg.append(rb(os.path.join(self.t, "grub.cfg")))
        lines = [(x, y) for x, y in zip(*(c.splitlines() for c in cfg)) if x != y]
        self.assertIsNone(L.menu_fault(*cfg))
        for z in (cfg[::-1], cfg[:1] * 2, cfg[1:] * 2):
            self.assertRegex(L.menu_fault(*z), "^line 1 is 'set timeout=")
        # The timeout, the default, and two entries' video mode and kernel line, in img_pair_linux.py's very words.
        self.assertEqual(len(lines), 6)
        self.assertEqual(lines[:2], [L.WAIT, L.CHOICE])
        self.assertEqual([(x, y) for x, y in lines if b"gfxpayload" in x], [(L.KEEP, L.TEXT)] * 2)
        self.assertEqual([L.SCREEN in x and L.SERIAL in y for x, y in lines if x.startswith(b"    linux ")], [True] * 2)

    def test_the_efi_partition_may_differ_in_its_files_dates_only(self):
        self.image("test", esp=lambda b: b.replace(b"shim", b"SHIM"))
        self.refused("check", "linux", "the EFI partitions differ in more than their files' dates")
        self.image("test", esp=lambda b: b.replace(b"BOOTX64 EFI", b"BOOTX64 EFJ"))
        self.refused("check", "linux", "the EFI partitions differ in more than their files' dates")

    def test_the_config_partition_may_differ_in_its_ids_and_dates_only(self):
        for cfg in (lambda b: b.replace(b"image_id", b"image_iD"), lambda b: b[:39] + b"\1\2\3\4" + b[43:]):
            self.image("test", cfg=cfg)
            self.refused("check", "linux", "the config partitions differ in more than the image's id, their serial and their "
                                           "files' dates")

    def test_the_boot_code_is_compared(self):
        self.image("test", code=b"BOOX")
        self.refused("check", "linux", "their layouts differ: layout:/system-area")

    def test_no_listing_a_partial_one_or_no_file_is_refused(self):
        self.edit("test/os-tree.txt", lambda ls: [x for x in ls if x.startswith("iso\t")])
        self.refused("check", "linux", "the test copy's listing isn't its ISO's and its layer's")
        wr(os.path.join(self.d, "test", "os-tree.txt"), "")
        self.refused("check", "linux", "test/os-tree.txt is empty")
        self.pair()
        wr(os.path.join(self.t, "xorriso"), "#!/bin/sh\necho no such ISO >&2\nexit 1\n", 0o755)
        self.refused("check", "linux", r"xorriso couldn't read /.disk/backotter.json from .*: no such ISO")

    def test_fat_dates_only_in_directory_entries(self):
        a = R.fat(b"ESP0", b"BOOTX64 EFI", b"shim", 1)
        self.assertTrue(L.same_fat(a, R.fat(b"ESP0", b"BOOTX64 EFI", b"shim", 2**40)))
        for at in (0, 38, 511, 512 + 11, 512 + 12, 512 + 20, 512 + 26, 512 + 31, 1024, len(a) - 1):
            b = bytearray(a)
            b[at] ^= 0x40
            self.assertFalse(L.same_fat(a, bytes(b)), at)
        self.assertFalse(L.same_fat(a, a + bytes(512)))


@unittest.skipIf(getattr(A.MakeImgMenu, "__unittest_skip__", False) or not shutil.which("unsquashfs"),
                 getattr(A.MakeImgMenu, "__unittest_skip_why__", "") or "no unsquashfs")
class LinuxMakeImg(Case):
    """The real make-img.sh, without and with --test, over one small fake ISO, slim and layer (its config partition 32
    MiB, not 256); listed as img-one.sh lists them; read by the real xorriso."""

    def test_its_two_images_are_one_build(self):
        os.environ["BKO_XORRISO"] = "xorriso"
        iso, slim, layer, _ = A.fake_inputs(self.t, "amd64")
        path, make = os.path.join(self.t, "path"), os.path.join(self.t, "stick", "make-img.sh")
        T.copy_repo(self.t)
        src = rd(make)
        self.assertEqual(src.count("\nCONFIG_MIB=256 "), 1)
        wr(make, src.replace("\nCONFIG_MIB=256 ", "\nCONFIG_MIB=32 "), 0o755)
        wr(os.path.join(path, "sudo"), '#!/bin/sh\n[ "$1" = -n ] && shift\nexec "$@"\n', 0o755)
        env = dict(os.environ, PATH=path + ":" + A.TOOL_PATH)
        tree_linux = re.search(r"^tree_linux\(\) \{\n.*?^\}\n", rd(os.path.join(STICK, "img-one.sh")), re.M | re.S).group(0)
        for sub, opt in (("", []), ("test", ["--test"])):
            d = os.path.join(self.d, sub)
            os.makedirs(d)
            r = subprocess.run(["bash", make, *opt, iso, slim, layer, d], env=env, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            r = subprocess.run(["bash", "-c", f'D={self.t}; dig() {{ python3 -B {STICK}/img_inputs.py "$@"; }}\n{tree_linux}'
                                              f'tree_linux {d}/*.img {d}/os-tree.txt'], env=env, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            time.sleep(2.1)     # (FAT's dates are to 2 s: the EFI partitions differ, as in a build of the real size)
        # (The boot catalog moves only when the menu's few bytes more cross a block.)
        self.assertEqual([x for x in self.ok("linux")["differs"] if x != "iso:/boot.catalog"],
                         [x for x in LinuxPair.ALL if x != "iso:/boot.catalog"])


@unittest.skipUnless(T.BASH, "no bash")
class MakeImg(Case):
    """The real make-img-bsd.sh for a made-up platform whose build VM is this machine: ssh runs its command here."""

    def setUp(self):
        super().setUp()
        self.w, self.path = os.path.join(self.t, "work"), os.path.join(self.t, "path")
        s = os.path.join(self.w, "stick")
        for f in ("make-img-bsd.sh", "img_inputs.py", "img_gpt.py"):
            os.makedirs(s, exist_ok=True)
            shutil.copy2(os.path.join(STICK, f), os.path.join(s, f))
        shutil.copytree(os.path.join(STICK, "bsd"), os.path.join(s, "bsd"))
        wr(os.path.join(s, "marker.py"), "import os, sys\nd = sys.argv[-1]\nos.mkdir(d)\n"
           "for n in ('backotter.json', 'config.img'): open(os.path.join(d, n), 'w').write('x')\n"
           f"print('{IID}')\n")
        wr(os.path.join(s, "fakebsd", "platform.conf"),
           "BASE_OS=fake BASE_RELEASE=1 CONFIG_PART=3 BUILD_VM=fakevm BUILD_VM_IMAGE=fakevm.qcow2\n"
           "BUILD_VM_PORT=2999 BUILD_VM_MODE=running BUILD_FILES=(boot-tail.release)\n"
           "fetch() { : >\"$1/m.img\"; MEDIA=(m.img); }\n")
        wr(os.path.join(s, "fakebsd", "boot-tail.release"), "the end\n")
        wr(os.path.join(s, "fakebsd", "build.sh"), "case $1 in\ninfo) echo KERNEL=1 ;;\n"
           "assemble) mkdir -p out root; cat in/boot-tail.release >root/boot.cfg; cp root/boot.cfg out/image.img ;;\n"
           "list) $LIST ;;\nesac\n")
        for n in ("bko-bin/fakebsd/restic-bko", "holt-bin/fakebsd/bko-holt", "rescue-bin/fakebsd/bko-rescue"):
            wr(os.path.join(self.w, n), "#!/bin/sh\necho '{}'\n", 0o755)
        for n in ("fakevm.qcow2", "id_ed25519"):
            wr(os.path.join(self.w, "vms", "fakevm", n), "x\n")
        wr(os.path.join(self.path, "ssh"), '#!/bin/sh\nfor a; do last=$a; done\nexec sh -c "$last"\n', 0o755)
        wr(os.path.join(self.path, "timeout"), '#!/bin/sh\nshift\nexec "$@"\n', 0o755)
        wr(os.path.join(self.path, "stat"), "#!/bin/sh\necho 9\n", 0o755)      # (its -c, for the last line, is GNU's)
        self.out, self.tree = os.path.join(self.t, "out", "x.img"), os.path.join(self.t, "out", "os-tree.txt")
        os.mkdir(os.path.dirname(self.out))

    def build(self, lst):
        e = dict(os.environ, BKO_WORK=self.w, PATH=self.path + ":" + os.environ["PATH"], BKO_TREE_OUT=self.tree, LIST=lst,
                 COPYFILE_DISABLE="1")
        return subprocess.run([T.BASH, os.path.join(self.w, "stick", "make-img-bsd.sh"), "fakebsd", self.out], env=e,
                              capture_output=True, text=True, timeout=300)

    def test_the_image_and_its_listing(self):
        r = self.build("tar -cf - root")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(rd(self.out), "the end\n")
        self.assertEqual([x.split("\t")[:2] for x in rd(self.tree).splitlines()], [["root", "/"], ["root", "/boot.cfg"]])

    def test_no_listing_no_image(self):
        """It said "the image stands", and img-one.sh booted and published one that nobody could compare."""
        for lst in ("false", "tar -cf - -T /dev/null"):
            with self.subTest(list=lst):
                r = self.build(lst)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn("make-img-bsd: the image's tree listing failed (build.sh list)", r.stderr)
                self.assertEqual(os.listdir(os.path.dirname(self.out)), [])


if __name__ == "__main__":
    unittest.main()
