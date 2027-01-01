"""BackOtter's boot screen in FreeBSD's loader (docs/design/freebsd-boot-screen.md; stick/freebsd/loader/): the
committed pictures are the ones the art script drew; the Lua files name only pictures there are, and the
rows and letters that the pictures show; build.sh and make-img-bsd.sh put the files into the image;
boot-test.py's loader-menu check.  stick/freebsd/loader-test.lua runs the menu in a made-up loader, on many sizes
of screen and through its failures, with a lua command or Debian's liblua5.4 (a dependency of many programs);
without either that test is skipped, and says so on stderr.  boot-test.py runs it in the image as well, there
with FreeBSD's own core.lua."""

import ast
import base64
import ctypes.util
import gzip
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
from unittest import mock

TESTS = Path(__file__).resolve().parent
STICK = TESTS.parent.parent.parent / "stick"
LOADER = STICK / "freebsd" / "loader"
LOADER_TEST = STICK / "freebsd" / "loader-test.lua"
ART = STICK / "art" / "make-freebsd-art.py"
LUA = next((p for p in ("/usr/libexec/flua", *map(shutil.which, ("lua5.4", "lua54", "lua5.3", "lua"))) if p and os.path.exists(p)), None)
LUA_LIB = next((n for n in map(ctypes.util.find_library, ("lua5.4", "lua5.3", "lua")) if n), None)
# A Lua command made of the library: python3 -c LUA_COMMAND LIB SCRIPT ARG...
LUA_COMMAND = """
import ctypes, sys
lib = ctypes.CDLL(sys.argv[1])
lib.luaL_newstate.restype = lib.lua_tolstring.restype = ctypes.c_void_p
state = ctypes.c_void_p(lib.luaL_newstate())
lib.luaL_openlibs(state)
quoted = ["[==[" + a + "]==]" for a in sys.argv[2:]]
code = "arg = {" + ", ".join(quoted[1:]) + "}; dofile(" + quoted[0] + ")"
if lib.luaL_loadstring(state, code.encode()) or lib.lua_pcallk(state, 0, 0, 0, ctypes.c_ssize_t(0), None):
    sys.exit(ctypes.string_at(lib.lua_tolstring(state, -1, None)).decode())
"""
LUA_RUN = [LUA] if LUA else [sys.executable, "-c", LUA_COMMAND, LUA_LIB] if LUA_LIB else None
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
    found = re.findall(r'\{ key = "(.)", title = "([^"]+)"(?:, text = "[^"]+")? \}', block)
    assert len(found) == block.count("{"), block
    return found


def texts():
    """The first screen's rows as the text versions show them."""
    words = dict(re.findall(r'\{ key = "(.)", title = "[^"]+", text = "([^"]+)" \}', MENU))
    return [f"[{k.upper()}] {words.get(k, t)}" for k, t in rows("first")]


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
        self.assertEqual(sorted(letters), sorted("ruovmscpteq"))
        # Cursor keys end in these, so a damaged one could count as such a letter.
        self.assertEqual(set(letters) & set("abdfh"), set())
        actions = re.findall(r"^\t(.) = function\(\)", MENU[MENU.index("local ACTIONS = {"):], re.M)
        self.assertEqual(sorted(letters), sorted(actions))

    def test_the_pictures_show_the_same_rows(self):
        # The first screen's pictures have the titles of the Linux stick's menu: the next test.
        self.assertEqual(rows("options"), [(k, t) for k, _, t, _ in MAKE.OPTIONS])
        self.assertEqual(sorted(re.findall(r'^\t\{ "[^"]+", "([^"]+)", "([^"]+)" \}', MENU, re.M)), sorted(MAKE.CONSOLES))

    def test_the_first_screen_has_the_linux_stick_s_rows(self):
        titles = [t for _, t in rows("first")]
        self.assertEqual(titles, ["Restore this PC", "Back up this PC", "Other Options..."])
        # The same as text in what makes the Linux menu, in what tests it, and in Hello's pictures (once they are here).
        linux = re.findall(r"""^ {4}(?:entry "|echo ['"]submenu \\?")([^"\\]+)""", (STICK / "make-img.sh").read_text(), re.M)
        self.assertEqual(titles, linux[:3])
        self.assertEqual(titles, [t for _, t in BT.TOP_ITEMS])
        hello = STICK / "art" / "grub_menus.py"
        if hello.exists():
            first = re.search(r"^FIRST_ROWS = (\(.*?\)\))$", hello.read_text(), re.M | re.S)[1]
            self.assertEqual(titles, [t for _, t in ast.literal_eval(first)])

    def test_the_second_card_ends_no_lower_than_the_first(self):
        # So a screen that has room for the first menu has it for Other Options.
        places = (LOADER / "backotter-places.lua").read_text()
        size = {p.stem: struct.unpack(">II", p.read_bytes()[16:24])[1] for p in (LOADER / "images").glob("*card*.png")}
        for s, first, second in re.findall(r"scale = (\d+),.*? card = (\d+),.*? options = (\d+),", places):
            self.assertLessEqual(int(second) + size[f"options-card{s}"], int(first) + size[f"card{s}"])
        # Text: the last row stands above the ledge.
        self.assertLess(10 + len(rows("options")), int(re.search(r"WIDTH, LEDGE, COUNT, KEYS = \d+, (\d+)", MENU)[1]) - 1)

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

    def test_in_a_made_up_loader(self):
        if not LUA_RUN:
            why = "NOT RUN: BackOtter's FreeBSD boot screen in a made-up loader: no lua5.4 command or library here"
            print(why, file=sys.stderr)
            self.skipTest(why)
        r = subprocess.run([*LUA_RUN, str(LOADER_TEST), str(LOADER), str(LOADER / "images")], capture_output=True, text=True)
        lines = r.stdout.splitlines()
        self.assertEqual([ln for ln in lines[:-1] if not ln.startswith("ok ")], [])
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(lines[-1], f"{len(lines) - 1} cases, 0 failed, with a stand-in for core.lua")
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
    ROWS = (b"\x1b[12;2H\x1b[0;30;43m > [R] Restore this PC  \x1b[14;2H\x1b[0;37m   [U] Back up this PC to this stick"
            b"\x1b[16;2H   [O] Other Options...")

    def verdict(self, log, test_copy=False):
        name, ok, detail = BT.loader_menu_check(log, test_copy)
        self.assertEqual(name, "loader-menu")
        return ok, detail

    def test_loader_menu(self):
        self.assertTrue(self.verdict(self.TOP + self.ROWS)[0])
        ok, detail = self.verdict(self.TOP + self.ROWS.replace(b"[U] Back up this PC to this stick", b""))
        self.assertEqual((ok, detail), (False, "not on the serial line: [U] Back up this PC to this stick"))
        self.assertFalse(self.verdict(self.TOP + b"  Welcome to FreeBSD  ")[0])
        self.assertFalse(self.verdict(self.TOP + self.ROWS + b"BackOtter's boot screen stopped: x")[0])
        ok, detail = self.verdict(b"---<<BOOT>>---\r\nCopyright (c)")
        self.assertTrue(ok and "isn't looked at" in detail)
        # The test copy's loader does write there.
        for log in (b"---<<BOOT>>---\r\nCopyright (c)", b""):
            ok, detail = self.verdict(log, True)
            self.assertFalse(ok)
            self.assertIn("nothing on the serial line", detail)
        self.assertTrue(self.verdict(self.TOP + self.ROWS, True)[0])

    def test_the_test_copy_is_known_by_its_loader_conf(self):
        with tempfile.TemporaryDirectory() as t:
            img = Path(t, "x.img")
            for which in ("release", "test"):
                img.write_bytes(b"\0" * 5000 + (STICK / "freebsd" / f"boot-tail.{which}").read_bytes() + b"\0" * 5000)
                self.assertEqual(BT.is_test_copy(str(img), "freebsd"), which == "test")

    def test_the_menu_waits_in_the_release_image_and_counts_in_the_test_copy(self):
        """FreeBSD's menu and the loader's own C code, for when ours can't come, count in both."""
        def tail(which):
            return dict(re.findall(r'(?m)^(\w+)="(.*)"$', (STICK / "freebsd" / f"boot-tail.{which}").read_text()))
        self.assertEqual(tail("release"), {"autoboot_delay": "10", "bko_menu_delay": "NO"})
        self.assertEqual({k: v for k, v in tail("test").items() if "console" not in k}, {"autoboot_delay": "3", "bko_menu_delay": "3"})
        # What the stick's own README says of the two menus.
        readme = " ".join((STICK / "config-partition" / "README.txt").read_text().split())
        self.assertIn("BackOtter's boot menu waits for a key on both sticks", readme)
        self.assertIn(f"that one starts \"Restore this PC\" after {tail('release')['autoboot_delay']} seconds", readme)
        # What loader-test.lua runs the menu with.
        self.assertIn('pairs({ autoboot_delay = "10", bko_menu_delay = "NO",', LOADER_TEST.read_text())

    def test_boot_test_waits_at_the_release_image_s_menu(self):
        for got, ok in ((TimeoutError(), True), (0, False)):
            con = mock.Mock(**{"expect.side_effect": [got]})
            with mock.patch.object(BT, "qmp") as q:
                name, good, detail = BT.loader_waits(con, "/sock")
            self.assertEqual((name, good), ("loader-waits", ok), detail)
            self.assertEqual(q.called, ok)   # Enter only where it waited.
            self.assertGreater(con.expect.call_args.kwargs["timeout"], 30)
            # A system that started by itself is seen by its kernel's first lines: the console's menu comes too late.
            for line in (b"---<<BOOT>>---\r\n", b"Copyright (c) 1992-2025 The FreeBSD Project.\r\n"):
                self.assertTrue(any(p.search(line) for p in con.expect.call_args.args), line)
            for line in (b"Loading /boot/loader.conf.local\r\n", b"[R] Restore this PC", b"FreeBSD/amd64 EFI loader, Revision 3.0"):
                self.assertFalse(any(p.search(line) for p in con.expect.call_args.args), line)

    def test_the_made_up_loader_is_typed_into_the_guest(self):
        script = BT.check_script("freebsd", "usb")
        self.assertNotIn("@LOADER_TEST@", script)
        m = re.search(r"^base64 -d <<'EOF' \| gunzip >(\S+)\n(.*?)^EOF$", script, re.M | re.S)
        self.assertEqual(gzip.decompress(base64.b64decode(m[2])), LOADER_TEST.read_bytes())
        self.assertRegex(script, rf"(?m)^check boot-screen .*flua {re.escape(m[1])} /boot/lua /boot/images/backotter")
        # README.md, "Typing into the serial console".
        self.assertLess(max(map(len, script.splitlines())), 300)

    def test_its_words_are_the_menu_s(self):
        self.assertEqual(list(BT.LOADER_ROWS), texts())


if __name__ == "__main__":
    unittest.main()
