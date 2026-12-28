"""BackOtter's boot screen in FreeBSD's loader (docs/design/freebsd-boot-screen.md; stick/freebsd/loader/): the
committed pictures are the ones the art script drew; the Lua files name only pictures there are, and the
rows and letters that the pictures show; build.sh and make-img-bsd.sh put the files into the image;
boot-test.py's loader-menu check.  With a Lua (FreeBSD's flua, or lua5.4), fixtures/freebsd-loader.lua runs the
menu in a made-up loader, on 36 sizes of screen and through its failures; without one that test is skipped."""

import hashlib
import importlib.util
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
STICK = TESTS.parent.parent.parent / "stick"
LOADER = STICK / "freebsd" / "loader"
ART = STICK / "art" / "make-freebsd-art.py"
LUA = next((p for p in ("/usr/libexec/flua", *map(shutil.which, ("lua5.4", "lua54", "lua5.3", "lua"))) if p and os.path.exists(p)), None)
BASH = shutil.which("bash")


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


BT = load("freebsd_loader_boot_test", STICK / "boot-test.py")
MAKE = load("make_freebsd_art", ART)
MENU = (LOADER / "backotter.lua").read_text()
PICTURE = (LOADER / "backotter-picture.lua").read_text()


def rows(which):
    """[(letter, title)] of backotter.lua's M.WHICH."""
    block = re.search(rf"^M\.{which} = {{\n(.*?)^}}", MENU, re.M | re.S)[1]
    return re.findall(r'\{ key = "(.)", title = "([^"]+)" \}', block)


class Art(unittest.TestCase):
    def check(self, script):
        return subprocess.run([sys.executable, str(script), "--check"], capture_output=True, text=True)

    def test_the_committed_files_are_the_ones_the_script_wrote(self):
        r = self.check(ART)
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_check_names_what_differs(self):
        with tempfile.TemporaryDirectory() as t:
            art, images = Path(t, "stick", "art"), Path(t, "stick", "freebsd", "loader", "images")
            art.mkdir(parents=True)
            images.mkdir(parents=True)
            shutil.copy(ART, art)
            names = ("backotter-places.lua", "images/a.png", "images/b.png")
            (art / "freebsd-boot.sha256").write_text("".join(f"{hashlib.sha256(b'x').hexdigest()}  {n}\n" for n in names))
            (images.parent / names[0]).write_text("x")
            (images / "b.png").write_text("y")
            (images / "c.png").write_text("x")
            r = self.check(art / ART.name)
            self.assertEqual(r.returncode, 1)
            for words in ("images/a.png is missing", "images/b.png has changed", "images/c.png is not in freebsd-boot.sha256"):
                self.assertIn(words, r.stderr)

    def test_without_hello_it_says_what_it_needs(self):
        with tempfile.TemporaryDirectory() as t:
            r = subprocess.run([sys.executable, str(ART), "--hello", t], capture_output=True, text=True)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("--hello DIR", r.stderr)
            self.assertNotIn("Traceback", r.stderr)
        self.assertEqual(MAKE.check(), [])

    def test_pictures_are_what_the_loader_can_draw(self):
        total = 0
        for p in sorted((LOADER / "images").iterdir()):
            with self.subTest(p.name):
                data = p.read_bytes()
                total += len(data)
                w, h, depth, colour, _, _, lace = struct.unpack(">IIBBBBB", data[16:29])
                self.assertEqual((data[:8], depth, colour, lace), (b"\x89PNG\r\n\x1a\n", 8, 6, 0))
                self.assertTrue(w >= 2 and h >= 2)
        self.assertLess(total, 5 << 20)


class Menu(unittest.TestCase):
    def test_every_row_has_its_own_letter_and_an_action(self):
        letters = [k for k, _ in rows("first") + rows("options")]
        self.assertEqual(len(letters), len(set(letters)))
        self.assertEqual(sorted(letters), sorted("borvmscptq"))
        actions = re.findall(r"^\t(.) = function\(\)", MENU[MENU.index("local ACTIONS = {"):], re.M)
        self.assertEqual(sorted(letters), sorted(actions))

    def test_the_pictures_show_the_same_rows(self):
        self.assertEqual([t for _, t in rows("first")], [t for _, t, _ in MAKE.FIRST])
        self.assertEqual(rows("options"), [(k, t) for k, _, t, _ in MAKE.OPTIONS])
        self.assertEqual(sorted(re.findall(r'^\t\{ "[^"]+", "([^"]+)", "([^"]+)" \}', MENU, re.M)), sorted(MAKE.CONSOLES))

    def test_every_picture_that_a_screen_needs_is_there(self):
        have = {p.stem for p in (LOADER / "images").iterdir()}
        places = (LOADER / "backotter-places.lua").read_text()
        lines = [dict(re.findall(r"(\w+) = ([\w-]+)", ln)) for ln in places.splitlines() if "lines_to" in ln]
        self.assertGreater(len(lines), 5)
        need = {"wall-low", "ledge"} | {f"wall-{i}" for i in range(1, 7)} | {f"night-{i}" for i in range(1, 5)}
        need |= {f"{o}-{i}" for o in ("otter", "small") for i in range(1, 6)}
        for ln in lines:
            s, k, c = ln["scale"], ln["keys"], ln["count"]
            need |= {f"{n}{s}" for n in ("hello", "title", "card", "options-card", "night-words")} | {f"keys{k}", f"options-keys{k}"}
            need |= {f"count-{c}", f"count2-{c}"} | {f"digit-{d}-{c}" for d in range(10)}
            for how in "ns":
                need |= {f"first-{i}{how}-{s}" for i in (1, 2, 3)} | {f"{key}-{how}-{s}" for key, _ in rows("options")}
                need |= {f"state-{n}-{how}-{s}" for n in ("on", "off", *(n for n, _ in MAKE.CONSOLES))}
        self.assertEqual(sorted(need - have), [])
        self.assertEqual(sorted(have - need), [], "pictures that nothing shows")

    def test_serial_text_is_ascii(self):
        # The blocks of the screen versions are written as \ddd.
        for f in LOADER.glob("*.lua"):
            f.read_bytes().decode("ascii")
        self.assertLessEqual(max(len(ln) for ln in MENU[MENU.index("local ASCII = [["):].split("]]")[0].splitlines()), 34)

    @unittest.skipUnless(LUA, "no Lua here (flua, lua5.4)")
    def test_in_a_made_up_loader(self):
        r = subprocess.run([LUA, str(TESTS / "fixtures" / "freebsd-loader.lua"), str(LOADER)], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        lines = r.stdout.splitlines()
        self.assertEqual([ln for ln in lines if not ln.startswith("ok ")], [])
        self.assertGreater(len(lines), 100)


class Image(unittest.TestCase):
    def test_the_build_takes_every_file(self):
        r = subprocess.run([BASH, "-euc", f'. "{STICK}/freebsd/platform.conf"; printf "%s\\n" "${{BUILD_FILES[@]}}"; echo "${{_f-}}${{_loader-}}"'],
                           capture_output=True, text=True, cwd="/")
        files = [f for f in r.stdout.split("\n") if f.startswith("loader/")]
        want = sorted(str(p.relative_to(STICK / "freebsd")) for p in LOADER.rglob("*") if p.is_file())
        self.assertEqual(sorted(files), want, r.stderr)
        # in/ is flat.
        names = [f.rsplit("/", 1)[1] for f in files]
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(r.stdout.splitlines()[-1], "")

    def test_build_sh_installs_them_and_changes_no_file_of_freebsd(self):
        src = (STICK / "freebsd" / "build.sh").read_text()
        i = src.index("# BackOtter's boot screen in the place")
        block = src[i:src.index("\n\n", i)]
        with tempfile.TemporaryDirectory() as t:
            os.makedirs(t + "/in")
            os.makedirs(t + "/root/boot/lua")
            for p in LOADER.rglob("*"):
                if p.is_file():
                    shutil.copy(p, t + "/in")
            pre = 'die() { echo "$*" >&2; exit 1; }\n'

            def build():
                return subprocess.run(["sh", "-euc", pre + block], cwd=t, capture_output=True, text=True)
            Path(t, "root/boot/lua/loader.lua").write_text("-- no more\n")
            self.assertIn("doesn't read local.lua", build().stderr)
            Path(t, "root/boot/lua/loader.lua").write_text('try_include("local")\n')
            self.assertEqual(build().returncode, 0)
            self.assertEqual({p.name for p in Path(t, "root/boot/lua").iterdir()},
                             {"loader.lua", *(p.name for p in LOADER.glob("*.lua"))})
            self.assertEqual({p.name for p in Path(t, "root/boot/images/backotter").iterdir()},
                             {p.name for p in (LOADER / "images").iterdir()})
            self.assertIn("local.lua of its own", build().stderr)
        self.assertIn('kern.vt.color.0.rgb="#1F2937"', src)


class BootTest(unittest.TestCase):
    TOP = b"Consoles: serial port\r\nLoading /boot/loader.conf\r\n\x1b[H\x1b[J"
    ROWS = b"\x1b[12;2H\x1b[0;30;43m > [B] Start BackOtter  \x1b[14;2H\x1b[0;37m   [O] Other Options...\x1b[16;2H   [R] Restart"

    def verdict(self, log):
        name, ok, detail = BT.loader_menu_check(log)
        self.assertEqual(name, "loader-menu")
        return ok, detail

    def test_loader_menu(self):
        self.assertTrue(self.verdict(self.TOP + self.ROWS)[0])
        ok, detail = self.verdict(self.TOP + self.ROWS.replace(b"[R] Restart", b""))
        self.assertEqual((ok, detail), (False, "not on the serial line: [R] Restart"))
        self.assertFalse(self.verdict(self.TOP + b"  Welcome to FreeBSD  ")[0])
        self.assertFalse(self.verdict(self.TOP + self.ROWS + b"BackOtter's boot screen stopped: x")[0])
        ok, detail = self.verdict(b"---<<BOOT>>---\r\nCopyright (c)")
        self.assertTrue(ok and "isn't looked at" in detail)

    def test_its_words_are_the_menu_s(self):
        self.assertEqual(list(BT.LOADER_ROWS), [f"[{k.upper()}] {t}" for k, t in rows("first")])


if __name__ == "__main__":
    unittest.main()
