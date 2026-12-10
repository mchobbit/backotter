"""The boot checks of a stick's settings file across the settings.json change (8903893c) and
DragonFly's serial speed (a1c5a0ea), run in sh here with the mounts, ps and blkid stubbed.

Both commits changed the checks ahead of the image round that ships the change: ImgTest2's
cycle-10 run (t2i-20261210T0735-a743) failed every platform's config-settings, img:linux's
ram-copy-at-boot and img:dragonfly's console-serial on the published images, which still ship
settings.toml and run ttyd0 at 9600.  An image before the change passes with a warning, checked
by what it shipped; an image with the change is checked as before, and settings.json, when
there, is the one checked (a bad one fails, whatever settings.toml says).  The build itself
refuses an image without settings.json (marker.py check_settings) or with ttyd0 at another
speed (dragonfly/build.sh's guard).

No host, no VM.  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
WT = os.path.dirname(os.path.dirname(T2))
STICK = os.path.join(WT, "stick")
SEVEN = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")

# config-partition/settings.toml as images before 8903893c ship it.
OLD_TOML = """# BackOtter rescue stick: settings you may edit.
#
# Lines starting with # are comments.  Save as plain text.

format = "backotter-settings"
schema = 1

# A name for this stick, to tell it apart from others.  Remove the # to use it.
# name = "drawer stick"

# [machines."0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90"]
# repository_url = "sftp://nas.local/backotter/lovelace"
"""

# flua /tmp/bko-json.lua FILE KEY... (freebsd/checks.sh), for a host without flua.
FLUA = """import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8-sig"))
print(" ".join(str(d[k]) for k in sys.argv[2:]))
"""


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def wr(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    if mode is not None:
        os.chmod(path, mode)


def settings_branch(plat):
    """The settings) branch of PLAT's /tmp/bko-config.sh, without its label and its ;;."""
    text = rd(os.path.join(STICK, plat, "config-checks.sh"))
    body = re.search(r"(?ms)^cat >/(?:tmp|run)/bko-config.sh <<'EOF'\n(.*?)^EOF$", text).group(1)
    m = re.search(r"(?ms)^settings\)\n(.*?);;\s*$", body)
    return m.group(1)


def check_body(path, name):
    """The body of `check NAME '...'` in PATH (one line, single-quoted)."""
    for line in rd(path).splitlines():
        m = re.match(r"check %s '(.*)'$" % re.escape(name), line)
        if m:
            return m.group(1)
    raise AssertionError(f"no check {name} in {path}")


class Settings(unittest.TestCase):
    """config-settings on the seven platforms: settings.json, else an older image's settings.toml."""

    def run_settings(self, plat, json_text=None, toml_text=None):
        t = tempfile.mkdtemp(prefix="t2-settings-")
        self.addCleanup(shutil.rmtree, t, True)
        mnt = os.path.join(t, "mnt")
        if json_text is not None:
            wr(os.path.join(mnt, "backotter", "settings.json"), json_text)
        if toml_text is not None:
            wr(os.path.join(mnt, "backotter", "settings.toml"), toml_text)
        wr(os.path.join(mnt, "README.txt"), rd(os.path.join(STICK, "config-partition", "README.txt")))
        wr(os.path.join(t, "flua.py"), FLUA)
        branch = settings_branch(plat).replace("mnt=/run/bko-cfg;", "")
        branch = branch.replace("/usr/libexec/flua /tmp/bko-json.lua", "python3 " + os.path.join(t, "flua.py"))
        script = (f"mnt={mnt}; part=/dev/bko-test\n"
                  "mount() { :; }; mount_msdos() { :; }; umount() { :; }; unmount() { :; }\n" + branch + "\n")
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def shipped_json(self):
        return rd(os.path.join(STICK, "config-partition", "settings.json"))

    def test_the_shipped_settings_json_passes_without_a_warning(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                rc, out = self.run_settings(p, json_text=self.shipped_json())
                self.assertEqual(rc, 0, out)
                self.assertNotIn("warning", out)
                self.assertNotIn("settings.toml", out)

    def test_an_image_before_settings_json_passes_with_a_warning(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                rc, out = self.run_settings(p, toml_text=OLD_TOML)
                self.assertEqual(rc, 0, out)
                self.assertIn("warning: settings.toml, no settings.json (an image before 8903893c)", out)

    def test_an_older_images_bad_settings_toml_fails(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                rc, out = self.run_settings(p, toml_text=OLD_TOML.replace("schema = 1", "schema = 2"))
                self.assertNotEqual(rc, 0, out)

    def test_no_settings_file_fails(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                rc, out = self.run_settings(p)
                self.assertNotEqual(rc, 0, out)

    def test_settings_json_is_the_one_checked_when_there(self):
        bad = json.loads(self.shipped_json())
        bad["schema"] = 2
        for p in SEVEN:
            with self.subTest(platform=p):
                rc, out = self.run_settings(p, json_text=json.dumps(bad, indent=2), toml_text=OLD_TOML)
                self.assertNotEqual(rc, 0, out)


class DragonflySerial(unittest.TestCase):
    """dragonfly console-serial: ttyd0 at 115200 (a1c5a0ea), or 9600 on an image before it."""

    def run_serial(self, ttyd0, console=True):
        t = tempfile.mkdtemp(prefix="t2-dfserial-")
        self.addCleanup(shutil.rmtree, t, True)
        ttys = os.path.join(t, "ttys")
        wr(ttys, 'ttyv0\t"/usr/libexec/getty bko.Pc"\tcons25\ton  secure\n' + ttyd0 + "\n")
        ps = "d0  /bin/sh /usr/local/lib/backotter/console -fp root" if console else "d0  -sh (sh)"
        wr(os.path.join(t, "bin", "ps"), f"#!/bin/sh\necho 'TT  COMMAND'\necho '{ps}'\n", 0o755)
        body = check_body(os.path.join(STICK, "dragonfly", "checks.sh"), "console-serial").replace("/etc/ttys", ttys)
        r = subprocess.run(["sh", "-c", body], capture_output=True, text=True,
                           env=dict(os.environ, PATH=os.path.join(t, "bin") + ":/usr/bin:/bin"))
        return r.returncode, r.stdout + r.stderr

    def test_115200_passes_without_a_warning(self):
        rc, out = self.run_serial('ttyd0\t"/usr/libexec/getty bko.115200"\tdialup\ton  secure ifexists')
        self.assertEqual(rc, 0, out)
        self.assertNotIn("warning", out)

    def test_an_image_before_115200_passes_with_a_warning(self):
        rc, out = self.run_serial('ttyd0\t"/usr/libexec/getty bko.9600"\tdialup\ton  secure ifexists')
        self.assertEqual(rc, 0, out)
        self.assertIn("warning: ttyd0 at 9600 (an image before a1c5a0ea)", out)

    def test_another_getty_or_no_console_fails(self):
        rc, out = self.run_serial('ttyd0\t"/usr/libexec/getty std.9600"\tdialup\ton  secure ifexists')
        self.assertNotEqual(rc, 0, out)
        rc, out = self.run_serial('ttyd0\t"/usr/libexec/getty bko.115200"\tdialup\ton  secure ifexists', console=False)
        self.assertNotEqual(rc, 0, out)


class LinuxRamCopy(unittest.TestCase):
    """linux ram-copy-at-boot: key-access's copy holds settings.json, or an older image's settings.toml."""

    IMAGE = "087e6db5-8219-4a0e-8653-53b7548bed90"
    PARTUUID = "087e6db5-8219-4a0e-8650-53b7548bed90"

    def run_copy(self, names):
        t = tempfile.mkdtemp(prefix="t2-ramcopy-")
        self.addCleanup(shutil.rmtree, t, True)
        c = os.path.join(t, "config")
        wr(os.path.join(c, "source.json"), json.dumps(
            {"image_id": self.IMAGE, "fat_serial": "2D8E-52CC", "label": "BACKOTTER",
             "partuuid": self.PARTUUID, "complete": True}))
        os.makedirs(os.path.join(c, "backotter", "machines"))
        for n in names:
            wr(os.path.join(c, "backotter", n), "{}\n")
        marker = os.path.join(t, "backotter.json")
        wr(marker, json.dumps({"image_id": self.IMAGE}))
        wr(os.path.join(t, "bin", "blkid"),
           '#!/bin/sh\ncase "$*" in *"-s UUID"*) echo 2D8E-52CC ;; *PART_ENTRY_UUID*) echo %s ;; *) echo /dev/sdb3 ;; esac\n'
           % self.PARTUUID, 0o755)
        wr(os.path.join(t, "bin", "stat"), '#!/bin/sh\necho "700 root"\n', 0o755)
        body = check_body(os.path.join(STICK, "linux", "ramcopy-checks.sh"), "ram-copy-at-boot")
        body = body.replace("/run/backotter/config", c).replace("/cdrom/.disk/backotter.json", marker)
        r = subprocess.run(["sh", "-c", body], capture_output=True, text=True,
                           env=dict(os.environ, PATH=os.path.join(t, "bin") + ":/usr/bin:/bin"))
        return r.returncode, r.stdout + r.stderr

    def test_settings_json_passes_without_a_warning(self):
        rc, out = self.run_copy(["settings.json", "stick.json"])
        self.assertEqual(rc, 0, out)
        self.assertNotIn("warning", out)

    def test_an_image_before_settings_json_passes_with_a_warning(self):
        rc, out = self.run_copy(["settings.toml", "stick.json"])
        self.assertEqual(rc, 0, out)
        self.assertIn("warning: settings.toml, no settings.json (an image before 8903893c)", out)

    def test_neither_or_an_extra_file_fails(self):
        for names in (["stick.json"], ["settings.json", "settings.toml", "stick.json"], ["settings.json"]):
            with self.subTest(names=names):
                rc, out = self.run_copy(names)
                self.assertNotEqual(rc, 0, out)


if __name__ == "__main__":
    unittest.main()
