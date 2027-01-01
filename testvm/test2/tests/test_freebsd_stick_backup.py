"""The FreeBSD rescue stick's backup to itself, around the program (docs/design/
freebsd-stick-backup.md, step 6): what the README on every stick says of the promises
(docs/design/stick-promises.md; the tests' names begin with the promise), the entry in FreeBSD's own
loader menu (run where this machine has a Lua) and what build.sh puts into the image and refuses.
The console's part is test_console_launcher.py's.  No host, no VM."""

import os
import re
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FBSD = os.path.join(WT, "stick", "freebsd")
sys.path.insert(0, HERE)
from test_freebsd_boot_screen import LUA_RUN  # noqa: E402  (a lua command, or one made of liblua5.4)


def rd(*p):
    with open(os.path.join(WT, *p), encoding="utf-8") as f:
        return f.read()


class Readme(unittest.TestCase):
    """The README on the stick's own partition, for its users."""

    def setUp(self):
        text = rd("stick", "config-partition", "README.txt")
        self.part = text[text.index("Backing this PC up to the stick itself"):text.index("Starting by itself")]
        self.flat = " ".join(self.part.split())

    def says(self, *words):
        for w in words:
            self.assertIn(w, self.flat)

    def test_n7_what_the_person_must_check(self):
        self.says("BackOtter can't know about a disk that isn't plugged in, or about data that it can't see.",
                  "Are all the PC's own disks there?")

    def test_n13_no_repair_and_a_second_copy(self):
        self.says("BackOtter can't recover a damaged backup, or repair a damaged partition 4", "Keep a second copy")

    def test_w6_n11_the_known_fault_is_said(self):
        self.says("A known fault: if the beginning of partition 4 is damaged, the stick can take it for empty",
                  "DON'T type YES: that would erase them",
                  'the words can also be "Partition 4 will be added"', 'they should be "This stick has older backups"',
                  'lists none of them, and can say "none has been backed up to it"')
        self.assertIn("none has been backed up to it", rd("rescue", "src", "app", "strings.rs"))
        slice4 = rd("holt", "src", "stick", "slice4.rs")
        self.assertIn("This stick has older backups", slice4)
        self.assertRegex(slice4, r"Partition 4 [^\n]*will be added")

    def test_the_size_of_stick_the_program_asks_for(self):
        self.says("A USB stick of 16 GB or larger")
        self.assertIn("16 GB", rd("holt", "src", "stick", "slice4.rs"))

    def test_the_loaders_question_before_the_menu(self):
        self.says("asks for that disk's passphrase before its first menu comes up. Just press Enter")

    def test_w3_the_results_and_linuxs_difference(self):
        self.says("PASS the backup was read back and checked.", "PARTIAL the backup was checked, but something is missing",
                  "On the Linux stick, for now, PASS can also come when something is missing")

    def test_w5_n5_what_is_never_saved_and_encrypted_disks(self):
        self.says("Never saved: ZFS snapshots, holds, bookmarks and clones, the contents of ZFS volumes, sockets, and swap.",
                  "The FreeBSD stick can't back up an encrypted PC yet")

    def test_w20_a_new_image(self):
        self.says("On the Linux stick a larger image can write over their beginning")

    def test_the_menus_have_the_items_it_names(self):
        for f in (("stick", "bsd", "console"), ("stick", "layer", "usr", "lib", "backotter", "console")):
            self.assertIn("5) Back up this PC to this stick", rd(*f))
        self.assertIn('entry "Back up this PC"', rd("stick", "make-img.sh"))
        self.assertIn('entry "Restore this PC"', rd("stick", "make-img.sh"))
        strings = rd("rescue", "src", "app", "strings.rs")
        for mark in ("unchecked", "incomplete"):
            self.says(f'"{mark}"')
            self.assertIn(f'&str = "{mark}";', strings)

    def test_its_lines_fit_a_screen(self):
        self.assertEqual([x for x in self.part.splitlines() if len(x) > 78], [])


# What the menu entry's file uses of FreeBSD's loader, and what it did.
FAKE = r"""
local env, booted = {}, {}
loader = { setenv = function(k, v) env[k] = v end, unsetenv = function(k) env[k] = nil end }
package.preload.core = function() return { MENU_ENTRY = "entry", setSingleUser = function(x) env.single = x end,
	boot = function() booted[#booted + 1] = env["bko.stick-backup"] or "rescue" end } end
package.preload.color = function() return { highlight = function(s) return s end } end
package.preload.menu = function() return MENU end
MENU = { welcome = { entries = function() return { { name = "one" }, { name = "two" } } end } }
if arg[2] == "broken" then MENU = {} end
local lib = table
table = nil
local M = dofile(arg[1])
local ok = pcall(M.install)
table = lib
if arg[2] == "broken" then print(ok and "no error" or "went on") os.exit(0) end
local e = MENU.welcome.entries()
print(#e, e[1].name, e[2].name, e[3].name, #MENU.welcome.entries(), env["bko.stick-backup"])
e[2].func()
print(booted[1], env["bko.stick-backup"], table.concat(e[2].alias), env.loader_menu_multi_user_prompt)
-- The boot screen's row is the same function.
print(M.boot == e[2].func, env.single)
"""


class Loader(unittest.TestCase):
    path = os.path.join(FBSD, "loader", "backotter-backup.lua")

    def test_the_console_reads_what_the_entry_sets(self):
        lua = rd("stick", "freebsd", "loader", "backotter-backup.lua")
        self.assertIn('loader.setenv("bko.stick-backup", "1")', lua)
        self.assertIn("kenv -q bko.stick-backup", rd("stick", "bsd", "console"))
        # A failure in the file leaves FreeBSD's own menu, so the image's checks ask whether it worked.
        self.assertIn('loader.setenv("bko.stick-hidden-entry", "1")', lua)
        checks = [x for x in rd("stick", "freebsd", "checks.sh").splitlines() if "bko.stick-hidden-entry" in x]
        self.assertEqual([len(x) < 300 for x in checks], [True])
        # Second, after the rescue: the first is what Enter and the countdown take.
        self.assertRegex(lua, r"if i == 1 then\s+all\[#all \+ 1\] = backup")

    def test_only_what_the_loaders_lua_has(self):
        # Its Lua has no table, os, debug or coroutine library: "table.insert" while the menu was
        # drawn ended it at the loader's prompt (found on the image, 2026-12-28).
        code = re.sub(r"--[^\n]*", "", rd("stick", "freebsd", "loader", "backotter-backup.lua"))
        self.assertNotRegex(code, r"\b(table|os|debug|coroutine|utf8|math|package)\.")
        self.assertRegex(code, r"\bpcall\(with_backup\)")

    def test_the_boot_screen_has_the_row_and_the_words_say_so(self):
        screen = rd("stick", "freebsd", "loader", "backotter.lua")
        # One function starts a backup, for both menus.
        self.assertIn("backup.boot()", screen)
        self.assertEqual(re.findall(r"\w+\(\"bko\.stick-backup\"[^)]*\)", screen), ['unsetenv("bko.stick-backup")'])
        hook = rd("stick", "freebsd", "loader", "local.lua")
        self.assertLess(hook.index('require("backotter")'), hook.index('require("backotter-backup").install()'))
        readme = " ".join(rd("stick", "config-partition", "README.txt").split())
        self.assertIn('Choose "Back up this PC" in the first menu.', readme)
        # (freebsd-menus-qemu.py item5.)  Only there: the Linux stick's "Restore this PC" is a text program without these keys.
        self.assertIn('If the FreeBSD stick has started BackOtter already: on its first screen press Tab and then s, for the '
                      'shell. Type menu there, and press Enter. Then choose item 5, "Back up this PC to this stick"', readme)
        self.assertRegex(rd("rescue", "src", "app", "strings.rs"), r"s: shell")
        self.assertIn("alias menu='$BKO_MENU'", rd("stick", "bsd", "console"))

    def test_the_entry_and_a_loader_without_that_menu(self):
        if not LUA_RUN:
            why = "NOT RUN: the backup's entry in FreeBSD's own menu: no lua5.4 command or library here"
            print(why, file=sys.stderr)
            self.skipTest(why)
        f = tempfile.NamedTemporaryFile("w", suffix=".lua")
        self.addCleanup(f.close)
        f.write(FAKE)
        f.flush()

        def run(*args):
            return subprocess.run([*LUA_RUN, f.name, self.path, *args], capture_output=True, text=True, timeout=30)
        r = run()
        self.assertEqual(r.stdout.splitlines(), ["3\tone\tBack up this PC to this stick\ttwo\t3\tnil",
                                                 "1\tnil\tuU\tBackOtter rescue", "true\tfalse"], r.stderr)
        self.assertIn("went on", run("broken").stdout)


class Image(unittest.TestCase):
    build = rd("stick", "freebsd", "build.sh")

    def test_only_freebsds_image_gets_it(self):
        for p in ("netbsd", "openbsd", "dragonfly", "illumos", "haiku"):
            conf = rd("stick", p, "platform.conf")
            self.assertNotIn("local.lua", conf)
            self.assertNotIn("bko-stick-backup", conf)
        self.assertRegex(rd("stick", "freebsd", "platform.conf"), r"(?m)^BUILD_FILES=\(.*\bbko-stick-backup\)$")
        # backotter-backup.lua is one of loader/*.lua, which test_freebsd_boot_screen.py follows into the image.
        self.assertIn("install -m 444 in/*.lua root/boot/lua/", self.build)
        self.assertIn("grep -q '^menu.welcome = {' root/boot/lua/menu.lua ||\n    die ", self.build)

    def test_w20_the_image_ends_before_the_backups_start(self):
        start = re.search(r"const START: u64 = (\d+) << (\d+);", rd("holt", "src", "stick", "slice4.rs"))
        self.assertEqual((int(start[1]) << int(start[2])) * 512, 4 * 1024 ** 3)
        size = re.search(r'\[ "\$size" -le \$\(\((4 \* 1024 \* 1024 \* 1024)\)\) \] \|\|\n    die', self.build)
        self.assertTrue(size, "build.sh doesn't check the image's size")

    def test_the_image_has_every_command_the_backup_runs(self):
        have = set(re.search(r"^for f in ((?:s?bin/|usr/).*?); do", self.build, re.M | re.S)[1].replace("\\\n", " ").split())
        names = {os.path.basename(x) for x in have}
        src = rd("holt", "src", "stick", "slice4", "scan.rs") + rd("holt", "src", "stick", "slice4", "tasks.rs") + \
            rd("holt", "src", "stick", "slice4.rs")
        ran = set(re.findall(r'(?:command|run_said|run_rc|run|write)\(\s*"([a-z_]+)"', src))
        self.assertTrue({"gnop", "mount", "kldload"} <= ran, ran)
        self.assertEqual(ran - names, set())


if __name__ == "__main__":
    unittest.main()
