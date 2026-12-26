"""BackShot1's FreeBSD family F (docs/design/freebsd-bs1.md D7, F11): the
boot-pool layout's GELI passphrase read by the loader's local.lua from the
lane drive.  bs1-luks's local.lua (run in a stock Lua with the loader's io
and loader.setenv faked), its adopt step's choice of family and the files it
writes, bs1-common-freebsd's key files from loader.conf, geli_key_test's
use of them and unlock_mode's drive; bs1-qemu-bsd.py's prompt count.  No
VM, no root: fake geli, df, zpool and kenv."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_bs1_luks import BASH, functions
from test_bs1_qemu_bsd import Q

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
LUA = shutil.which("lua5.4") or shutil.which("lua") or shutil.which("lua5.3")
MARK = "BS1-LOADER-MARK BS1BSD 0123456789abcdef"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class Tmp(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-famf-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def env(self, **kw):
        return {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", **kw}


def local_lua(mark=MARK):
    """bs1-luks's lk_bsd_lua MARK."""
    script = "LK_BSD_MARK=keys/loader-mark\n" + functions(BS1 / "bs1-luks", "lk_bsd_lua") + f'lk_bsd_lua "{mark}"\n'
    # (Any bash: lk_bsd_lua needs nothing of bash 4.)
    r = subprocess.run([BASH or "bash", "-c", script], capture_output=True, text=True, check=True)
    return r.stdout


@unittest.skipUnless(LUA, "needs lua")
class LocalLua(Tmp):
    """The loader's view: files by "diskNpM:/path", loader.setenv's
    variables and what it prints."""

    def run_lua(self, files, mark=MARK):
        code = self.t / "local.lua"
        code.write_text(local_lua(mark))
        rows = "".join(f"  [{lua_str(k)}] = {lua_str(v)},\n" for k, v in files.items())
        harness = f"""
local files = {{
{rows}}}
local opened = 0
io = {{
  open = function(p) opened = opened + 1; if files[p] == nil then return nil end; return {{ s = files[p] }} end,
  read = function(f) return f.s, #f.s end,
  close = function(f) return true end,
}}
local env = {{}}
loader = {{ setenv = function(k, v) env[k] = v end }}
dofile({lua_str(str(code))})
local keys = {{}}
for k in pairs(env) do keys[#keys + 1] = k end
table.sort(keys)
for _, k in ipairs(keys) do print("ENV " .. k .. "=" .. env[k]) end
print("OPENED " .. opened)
"""
        h = self.t / "h.lua"
        h.write_text(harness)
        r = subprocess.run([LUA, str(h)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        env = dict(m.groups() for m in re.finditer(r"^ENV ([^=]+)=(.*)$", r.stdout, re.M))
        return env, r.stdout

    def test_the_drive_found(self):
        env, out = self.run_lua({"disk2p1:/backshot1/keys/loader-mark": MARK + "\n",
                                 "disk2p1:/backshot1/keys/disk-passphrase": "abc123"})
        self.assertEqual(env, {"kern.geom.eli.passphrase": "abc123", "geom_eli_passphrase_prompt": "NO",
                               "bs1.unlock": "drive:disk2p1"})
        self.assertIn("BackShot1: the GELI passphrase from the lane drive (disk2p1)", out)
        self.assertNotIn("abc123\n", out.replace("ENV kern.geom.eli.passphrase=abc123\n", ""))

    def test_a_final_newline_is_not_the_passphrase(self):
        env, _ = self.run_lua({"disk1p1:/backshot1/keys/loader-mark": MARK,
                               "disk1p1:/backshot1/keys/disk-passphrase": "abc123\nmore\n"})
        self.assertEqual(env["kern.geom.eli.passphrase"], "abc123")

    def test_no_drive_leaves_the_prompt(self):
        env, out = self.run_lua({})
        self.assertEqual(env, {"bs1.unlock": "none"})
        self.assertIn("the GELI passphrase prompt follows", out)
        # disk0-15, p1-p4: one look each for the mark.
        self.assertIn("OPENED 64", out)

    def test_another_drives_mark_is_not_read(self):
        env, _ = self.run_lua({"disk1p1:/backshot1/keys/loader-mark": "BS1-LOADER-MARK BS1BSD ffffffffffffffff\n",
                               "disk1p1:/backshot1/keys/disk-passphrase": "abc123"})
        self.assertEqual(env, {"bs1.unlock": "none"})

    def test_a_mark_without_a_key_goes_on_looking(self):
        env, _ = self.run_lua({"disk1p1:/backshot1/keys/loader-mark": MARK,
                               "disk1p1:/backshot1/keys/disk-passphrase": "",
                               "disk3p2:/backshot1/keys/loader-mark": MARK,
                               "disk3p2:/backshot1/keys/disk-passphrase": "k"})
        self.assertEqual(env["bs1.unlock"], "drive:disk3p2")

    def test_header_and_no_secret(self):
        text = local_lua()
        self.assertTrue(text.startswith("-- BackShot1 (bs1-adopt, family F"))
        self.assertIn(f'local mark = "{MARK}"', text)


def fn(text, name):
    """NAME's definition in a bash file: its one line, or to the first `}`
    alone on a line."""
    m = re.search(rf"^{re.escape(name)}\(\) {{[^\n]*}}\n", text, re.M) or re.search(rf"^{re.escape(name)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
    assert m, name
    return m.group(0) + "\n"


def lua_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class KeyFiles(Tmp):
    """geli_keyfiles NAME from loader.conf and the files after it, and
    geli_key_test's geli attach -C with them."""

    def conf(self, text, local=""):
        (self.t / "loader.conf").write_text(text)
        (self.t / "loader.conf.local").write_text(local)
        return f"{self.t}/loader.conf {self.t}/loader.conf.d/*.conf {self.t}/loader.conf.local"

    def keyfiles(self, confs, name="nda0p4"):
        script = functions(BS1 / "bs1-common-freebsd", "geli_keyfiles") + f"geli_keyfiles {name}\n"
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env(BSD_LOADER_CONFS=confs))
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split("\n")[:-1]

    INSTALLER = ('geli_nda0p4_keyfile0_load="YES"\ngeli_nda0p4_keyfile0_type="nda0p4:geli_keyfile0"\n'
                 'geli_nda0p4_keyfile0_name="/boot/encryption.key"\ngeom_eli_passphrase_prompt="YES"\n')

    def test_the_installers_lines(self):
        self.assertEqual(self.keyfiles(self.conf(self.INSTALLER)), ["/boot/encryption.key"])

    def test_another_provider_and_a_longer_name(self):
        confs = self.conf(self.INSTALLER + 'geli_nda0p40_keyfile0_load="YES"\ngeli_nda0p40_keyfile0_name="/boot/x"\n')
        self.assertEqual(self.keyfiles(confs), ["/boot/encryption.key"])
        self.assertEqual(self.keyfiles(confs, "nda0p40"), ["/boot/x"])

    def test_not_loaded_order_and_later_file_wins(self):
        confs = self.conf('geli_nda0p4_keyfile1_load="YES"\ngeli_nda0p4_keyfile1_name="/boot/b"\n'
                          'geli_nda0p4_keyfile0_load="YES"  # first\ngeli_nda0p4_keyfile0_name="/boot/a"\n'
                          'geli_nda0p4_keyfile2_load="NO"\ngeli_nda0p4_keyfile2_name="/boot/c"\n',
                          'geli_nda0p4_keyfile1_name="/boot/b2"\n')
        self.assertEqual(self.keyfiles(confs), ["/boot/a", "/boot/b2"])

    def test_none(self):
        self.assertEqual(self.keyfiles(self.conf("zfs_load=\"YES\"\n")), [])

    def key_test(self, confs, keyfile_exists=True):
        kf = self.t / "encryption.key"
        if keyfile_exists:
            kf.write_bytes(b"\0" * 16)
        (self.t / "loader.conf").write_text(f'geli_nda0p4_keyfile0_load="YES"\ngeli_nda0p4_keyfile0_name="{kf}"\n')
        exe(self.bin / "geli", f'#!/bin/sh\necho "$*" >>{self.t}/geli.log\n')
        script = (functions(BS1 / "bs1-common-freebsd", "geli_keyfiles", "geli_key_test")
                  + 'geli_providers() { echo "nda0p4 0x2 300000"; echo "nda0p5 0x2 -1"; }\n'
                  + 'geli_key_test nda0 /K\n')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env(BSD_LOADER_CONFS=confs))
        log = (self.t / "geli.log").read_text() if (self.t / "geli.log").exists() else ""
        return r.returncode, r.stdout, log, kf

    def test_key_test_passes_the_key_file(self):
        rc, out, log, kf = self.key_test(f"{self.t}/loader.conf")
        self.assertEqual(rc, 0, out)
        self.assertEqual(log, f"attach -C -k {kf} -j /K /dev/nda0p4\n")

    def test_key_test_without_key_files(self):
        rc, out, log, _ = self.key_test(f"{self.t}/none.conf")
        self.assertEqual((rc, log), (0, "attach -C -j /K /dev/nda0p4\n"))

    def test_a_missing_key_file_fails(self):
        rc, out, log, kf = self.key_test(f"{self.t}/loader.conf", keyfile_exists=False)
        self.assertEqual(rc, 1)
        self.assertIn(f"key file {kf} (loader.conf) isn't here", out)
        self.assertEqual(log, "")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class UnlockMode(Tmp):
    """unlock_mode's drive: kenv bs1.unlock=drive*, the record, and a boot
    provider (geli -b)."""

    def mode(self, flags, kenv="drive:disk1p1", rec=True):
        r = self.t / "geli-unlock"
        if rec:
            r.write_text("label=BS1BSD\n")
        exe(self.bin / "kenv", f"#!/bin/sh\necho '{kenv}'\n")
        script = (f'GELI_REC="{r}"\nzfs_passphrase_roots() {{ :; }}\n'
                  f'geli_providers() {{ echo "nda0p4 {flags} 300000"; }}\n'
                  + functions(BS1 / "bs1-common-freebsd", "unlock_mode") + "unlock_mode nda0\n")
        p = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(p.returncode, 0, p.stderr)
        return p.stdout

    def test_drive(self):
        self.assertTrue(self.mode("0x202").startswith("drive: "))
        self.assertIn("  nda0p4 drive", self.mode("0x2"))

    def test_typed_without_the_drive(self):
        self.assertTrue(self.mode("0x2", kenv="none").startswith("attended: nda0p4 asks"))

    def test_no_record(self):
        self.assertTrue(self.mode("0x2", rec=False).startswith("attended: "))

    def test_not_a_boot_provider(self):
        self.assertTrue(self.mode("0x200").startswith("attended: "))

    def test_gelibboot(self):
        self.assertTrue(self.mode("0x82").startswith("attended: the loader asks"))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class Adopt(Tmp):
    """lk_bsd_adopt: family F where it applies, with its files; attended
    with why where it doesn't; a second run changes nothing."""

    def setUp(self):
        super().setUp()
        self.here = self.t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        (self.here / "keys/disk-passphrase").write_text("pw")
        self.etc = self.t / "etc/backshot1"
        self.lua = self.t / "boot/lua/local.lua"
        self.lua.parent.mkdir(parents=True)
        (self.t / "loader.conf").write_text('geli_nda0p4_keyfile0_load="YES"\ngeli_nda0p4_keyfile0_name="/boot/encryption.key"\n')

    def adopt(self, providers="nda0p4 0x2 300000", plain=True, zfs=""):
        names = ["lk_say", "lk_err", "lk_q", "lk_orig_name", "lk_save", "lk_pending", "lk_mark_pending",
                 "lk_put", "lk_record", "lk_bsd_lua", "lk_bsd_mark", "lk_bsd_adopt"]
        text = (BS1 / "bs1-luks").read_text()
        script = ("set -u\n"
                  f'here="{self.here}" LUKS_DIR="{self.etc}" LUKS_ORIG="{self.etc}/orig" LUKS_MADE="{self.etc}/made"\n'
                  f'LUKS_REC="{self.etc}/luks-unlock" GELI_REC="{self.etc}/geli-unlock" LK_BSD_LUA="{self.lua}"\n'
                  'LK_BSD_MARK=keys/loader-mark BACKUP_LABEL=BS1BSD LUKS_WAIT=30 LK_CHANGED=0 LK_PENDING_FOR=\n'
                  + "".join(fn(text, n) for n in names)
                  + f'zfs_passphrase_roots() {{ echo -n "{zfs}"; }}\n'
                  + f'geli_providers() {{ printf "%s\\n" {" ".join(repr(p) for p in providers.split(";"))}; }}\n'
                  + 'geli_key_test() { return 0; }\n'
                  + f'lk_bsd_plain_boot() {{ {"true" if plain else "false"}; }}\n'
                  + functions(BS1 / "bs1-common-freebsd", "geli_keyfiles")
                  + "lk_bsd_adopt nda0\n")
        for n in names:
            self.assertIn(f"{n}()", script, n)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True,
                           env=self.env(BSD_LOADER_CONFS=str(self.t / "loader.conf")))
        return r.returncode, r.stdout + r.stderr

    def rec(self):
        return (self.etc / "luks-unlock").read_text()

    def test_family_f(self):
        rc, out = self.adopt()
        self.assertEqual(rc, 0, out)
        self.assertIn("luks: F: the loader's local.lua reads the passphrase of nda0p4", out)
        self.assertIn("family=F\n", self.rec())
        mark = (self.here / "keys/loader-mark").read_text()
        self.assertRegex(mark, r"^BS1-LOADER-MARK BS1BSD [0-9a-f]{16}\n$")
        self.assertEqual(stat.S_IMODE((self.here / "keys/loader-mark").stat().st_mode), 0o600)
        self.assertIn(f'local mark = "{mark.strip()}"', self.lua.read_text())
        geli = (self.etc / "geli-unlock").read_text()
        self.assertIn("providers='nda0p4'\n", geli)
        self.assertIn("keyfiles='/boot/encryption.key'", geli)
        self.assertNotIn("pw", self.lua.read_text().replace("passphrase", ""))
        made = (self.etc / "made").read_text().split()
        self.assertEqual(sorted(made), sorted([str(self.lua), str(self.etc / "geli-unlock"), str(self.etc / "luks-unlock")]))
        self.assertIn("reboot once with the lane drive", out)
        # Again: the same mark, nothing written.
        rc, out = self.adopt()
        self.assertEqual(rc, 0, out)
        self.assertNotIn("wrote", out)
        self.assertEqual((self.here / "keys/loader-mark").read_text(), mark)

    def test_gelibboot_is_attended(self):
        rc, out = self.adopt("nda0p3 0x82 300000")
        self.assertEqual(rc, 0, out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn("GELIBOOT provider nda0p3", out)
        self.assertFalse(self.lua.exists())
        self.assertFalse((self.here / "keys/loader-mark").exists())

    def test_not_a_boot_provider(self):
        rc, out = self.adopt("nda0p4 0x0 300000")
        self.assertIn("family=A\n", self.rec())
        self.assertIn("isn't attached by the kernel at boot", out)
        self.assertFalse(self.lua.exists())

    def test_boot_on_geli(self):
        rc, out = self.adopt(plain=False)
        self.assertIn("family=A\n", self.rec())
        self.assertIn("/boot is on GELI too", out)

    def test_own_local_lua_is_kept(self):
        self.lua.write_text("-- mine\n")
        rc, out = self.adopt()
        self.assertIn("family=A\n", self.rec())
        self.assertIn("is this system's own", out)
        self.assertEqual(self.lua.read_text(), "-- mine\n")

    def test_zfs_encryption_is_attended(self):
        rc, out = self.adopt(zfs="zroot/secret")
        self.assertIn("family=A\n", self.rec())
        self.assertFalse(self.lua.exists())

    def test_key_files_only_is_own(self):
        rc, out = self.adopt("nda0p4 0x2 -1")
        self.assertIn("family=own\n", self.rec())

    def test_another_labels_mark_is_made_anew(self):
        (self.here / "keys/loader-mark").write_text("BS1-LOADER-MARK OTHER 0123456789abcdef\n")
        rc, out = self.adopt()
        self.assertEqual(rc, 0, out)
        self.assertRegex((self.here / "keys/loader-mark").read_text(), r"^BS1-LOADER-MARK BS1BSD ")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class EspCheck(Tmp):
    """bs1-adopt's bsd_esp_check: mount -p names the ESP by its real path,
    /bootpool/boot/efi when /boot is the link to bootpool/boot (F11), and
    then nothing is mounted again; with no fstab line (GhostBSD's stock
    install, F13), an unmounted ESP is let by (bko-holt keeps its image) and
    nothing is added or mounted, but one mounted by hand, by any of its
    names, is refused (the restore would bring it back empty).  The ESPs
    come from bs1-common-freebsd's bsd_esp_mounts (with bsd_umass and
    bsd_provider), as adopt sources it through bs1-common."""

    # glabel status -s: the ESP's labels, as FreeBSD lists them.
    LABELS = ("gpt/efiboot0  N/A  nda0p1\n"
              "gptid/aaaa0000-0000-4000-8000-000000000001  N/A  nda0p1\n"
              "msdosfs/EFISYS  N/A  nda0p1\n")

    def run_check(self, fstab_text, mounts, gpart=None):
        fstab = self.t / "fstab"
        fstab.write_text(fstab_text)
        calls = self.t / "calls"
        exe(self.bin / "sysctl", "#!/bin/sh\necho UEFI\n")
        exe(self.bin / "realpath", "#!/bin/sh\necho /bootpool/boot/efi\n")
        exe(self.bin / "mount", f'#!/bin/sh\nif [ "$1" = -p ]; then printf "{mounts}"; exit 0; fi\n'
                                f'echo "mount $*" >>"{calls}"; exit 1\n')
        exe(self.bin / "glabel", f'#!/bin/sh\n[ "$*" = "status -s" ] || exit 1\nprintf "{self.LABELS}"\n')
        # da0 is on umass-sim: a USB disk (the lane drive).
        exe(self.bin / "camcontrol", "#!/bin/sh\nprintf 'scbus0 on ahcich0 bus 0:\\n<Samsung SSD>  at scbus0 target 0 lun 0 (pass0,nda0)\\n"
                                     "scbus1 on umass-sim0 bus 0:\\n<SanDisk Ultra>  at scbus1 target 0 lun 0 (pass1,da0)\\n'\n")
        if gpart is not None:
            exe(self.bin / "gpart", f'#!/bin/sh\n[ "$*" = "show -p" ] || exit 1\nprintf "{gpart}"\n')
        lib = (BS1 / "bs1-common-freebsd").read_text()
        here = self.t / "here"
        here.mkdir(exist_ok=True)
        (here / "bs1-common").write_text("".join(fn(lib, n) for n in ("bsd_umass", "bsd_provider", "bsd_esp_mounts"))
                                         .replace("/etc/fstab", str(fstab)))
        body = fn((BS1 / "bs1-adopt").read_text(), "bsd_esp_check").replace("/etc/fstab", str(fstab))
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nhere={here}\n" + body + "bsd_esp_check"],
                           capture_output=True, text=True, env=self.env())
        return r, (calls.read_text() if calls.exists() else "")

    def check(self, mounted_at):
        return self.run_check("/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw,late\t2\t2\n",
                              f"/dev/gpt/efiboot0 {mounted_at} msdosfs rw 2 2\n", self.GPART)

    def test_through_the_boot_link(self):
        r, calls = self.check("/bootpool/boot/efi")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("the ESP: /dev/gpt/efiboot0 (msdosfs) at /boot/efi", r.stdout)
        self.assertEqual(calls, "")

    def test_plain_boot(self):
        r, calls = self.check("/boot/efi")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls, "")

    def stock(self, gpart, mounts):
        """No fstab line for the ESP (GhostBSD's stock install, F13): gpart
        show -p says GPART, mount -p MOUNTS."""
        r, calls = self.run_check("# Device\tMountpoint\tFStype\tOptions\tDump\tPass#\n#/dev/nda0p1\t/boot/efi\tmsdosfs\trw\t2\t2\n"
                                  "/dev/nda0p3\tnone\tswap\tsw\t0\t0\n", mounts, gpart)
        self.assertEqual(calls, "")
        return r

    GPART = ("=>        40  67108784  nda0  GPT  (32G)\n          40    532480  nda0p1  efi  (260M)\n"
             "      532520  50331648  nda0p2  freebsd-zfs  (24G)\n=>        40  67108784  da0  GPT  (32G)\n"
             "          40    532480  da0p1  efi  (260M)\n")

    def test_stock_esp_unmounted_is_kept_as_an_image(self):
        # The lane drive's ESP (da0, USB), mounted or not, isn't the system's.
        r = self.stock(self.GPART, "zroot/ROOT/default / zfs rw 0 0\n/dev/da0p1 /mnt/lane msdosfs rw 0 0\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "the ESP: /dev/nda0p1, not mounted (no fstab line, as the installer left it): "
                                   "not in the backup, kept as an image by bko-holt\n")

    def test_stock_esp_mounted_by_hand_is_refused(self):
        """Mounted with no fstab line, by any of its names: bko-holt keeps
        no image of a mounted ESP, and the restore mounts only what fstab
        lists, so it would come back empty."""
        for dev in ("/dev/nda0p1", "/dev/gpt/efiboot0", "/dev/gptid/aaaa0000-0000-4000-8000-000000000001",
                    "/dev/msdosfs/EFISYS"):
            r = self.stock(self.GPART, f"zroot/ROOT/default / zfs rw 0 0\n{dev} /mnt/esp msdosfs rw 0 0\n")
            self.assertEqual(r.returncode, 1, dev)
            self.assertEqual(r.stdout, "", dev)
            # (/etc/fstab is the test's.)
            self.assertIn("the ESP /dev/nda0p1 is mounted at /mnt/esp, but not from ", r.stderr)
            self.assertIn("unmount it (umount /mnt/esp), or add it to ", r.stderr)

    def test_a_second_esp_mounted_by_hand_is_refused(self):
        """bsdinstall's fstab mounts efiboot0 at /boot/efi; a mirror's
        efiboot1, mounted by hand by its label, is refused too."""
        gpart = self.GPART + "=>        40  67108784  nda1  GPT  (32G)\n          40    532480  nda1p1  efi  (260M)\n"
        self.LABELS = EspCheck.LABELS + "gpt/efiboot1  N/A  nda1p1\n"
        r, calls = self.run_check("/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2\t2\n",
                                  "/dev/gpt/efiboot0 /boot/efi msdosfs rw 2 2\n/dev/gpt/efiboot1 /mnt/e1 msdosfs rw 0 0\n", gpart)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("the ESP /dev/nda1p1 is mounted at /mnt/e1, but not from ", r.stderr)
        self.assertNotIn("nda0p1", r.stderr)
        self.assertEqual(calls, "")

    def test_no_esp_at_all_is_refused(self):
        r = self.stock("=>        40  67108784  nda0  GPT  (32G)\n          40  50331648  nda0p1  freebsd-zfs  (24G)\n",
                       "zroot/ROOT/default / zfs rw 0 0\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no disk has an efi partition", r.stderr)

    def test_only_a_usb_esp_is_refused(self):
        r = self.stock("=>        40  67108784  da0  GPT  (32G)\n          40    532480  da0p1  efi  (260M)\n",
                       "zroot/ROOT/default / zfs rw 0 0\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no disk has an efi partition", r.stderr)


class RehearsalPrompts(unittest.TestCase):
    """bs1-qemu-bsd.py counts the loader.lua and kernel prompts too, and
    `all` is still F7's three layouts."""

    def test_prompts(self):
        log = b"GELI Passphrase for disk0p3: x\nGELI Passphrase:\x1b[1m y\nEnter passphrase for nda0p4: z\n"
        self.assertEqual(Q.prompts(log, 0), 3)
        self.assertEqual(len(Q.KERNEL_PROMPT.findall(log)), 1)

    def test_layouts(self):
        self.assertEqual(Q.ALL, ("zfs", "ufs", "zfs-geli"))
        self.assertIn("zfs-bootpool-geli", Q.LAYOUTS)


if __name__ == "__main__":
    unittest.main()
