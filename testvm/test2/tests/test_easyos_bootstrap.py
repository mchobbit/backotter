"""easyos-bootstrap.sh (testvm/realworld: EasyOS 7.5.3 on a UEFI laptop, from
the rescue stick: the author's dd of the drive image, then the first boot's
answers and BackShot1's SSH written offline) and its QEMU rehearsal: the
arguments, the pins, and the script's own functions run from its text: the
partition table it expects, init's keyboard hardware profile, 03's CONFIG,
05's shadow, the sshd_config, hostname-set's /etc/hosts, /etc/hosts.allow
(TCP wrappers), the start script rc.services runs (sh syntax); the guards
that tie the replay to the initrd's own code.  The rehearsal: what it
stages (`backshot1 stage`'s scripts), each parsed by what its first line
names, the menu choices a boot must not have left, the boot-time bound
that shows no prompt waited, and its four boots.
No root, no disk: the script stops at its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("easyos-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "easyos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "easyos-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
WKG_UUID = "0be90b8b-f199-4087-a35e-8c30e52b6bf4"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, a function
    that is one heredoc (to its EOF and `}`), or from `NAME() {` to the
    first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{\n    cat <<'EOF'\n.*?^EOF\n}}\n", text, re.M | re.S)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in easyos-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("P1_START", "P1_SIZE", "P2_START", "P2_SIZE", "SHADOW_DAY"))
FUNCTIONS = ["die", "initrd_unpacker", "newc_reader_py", "mbr_parts", "image_parts", "kb_hw_profile", "config_text", "shadow_text", "sshd_config_text",
             "hosts_text", "hosts_allow_text", "start_script_text"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        img = "/mnt/bs1-backup/backshot1/easyos/easy-7.5.3-amd64.img"
        self.accepted("S7XMNF0Y787118", img, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOEASYTEST", img, "/mnt/bs1-backup/backshot1/keys", "easytest")

    def test_bad_command_lines(self):
        img, keys = "/x/e.img", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", img, keys)
        self.refused("usage:", "S7XMNF0Y787118", img, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", img, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", img, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "think.pad")
        # rc.sysinit swaps EASYPC (any case on the command line) for a random name.
        self.refused("random name", "S7XMNF0Y787118", img, keys, "easypc")
        self.refused("absolute paths", "S7XMNF0Y787118", "e.img", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", img, "keys", "a100")


class Pins(unittest.TestCase):
    def test_image_pins(self):
        self.assertEqual(pinned("IMG_NAME"), "easy-7.5.3-amd64.img")
        self.assertEqual(pinned("IMG_BYTES"), "1234173952")
        self.assertEqual(pinned("IMG_SHA256"), "08b06fc3b289923a82bdf3e0bdbe9cef0ef611b520ddecc62d9b85440bc373b4")
        self.assertIn('sha256sum "$IMG"', TEXT)
        self.assertIn('[[ $size == "$IMG_BYTES" ]]', TEXT)
        self.assertEqual(pinned("DISTRO_VER"), "7.5.3")
        self.assertEqual(pinned("WKG_UUID"), WKG_UUID)
        self.assertEqual(pinned("WKG_DIR"), "easyos")

    def test_layout_pins(self):
        self.assertEqual([pinned(n) for n in ("P1_START", "P1_SIZE", "P2_START", "P2_SIZE")],
                         ["2048", "96256", "98304", "2310144"])
        # init's skeleton size, which 01resize-wkg compares: 1128 MiB.
        self.assertEqual(int(pinned("P2_SIZE")) // 2048, 1128)
        self.assertIn('grep -qx "P2M=\'$((P2_SIZE / 2048))\'" "$I/init"', TEXT)

    def test_answers(self):
        self.assertEqual((pinned("KB_ENTER"), pinned("KEYMAP"), pinned("QLANG"), pinned("ZRAMTL")), ("45", "us", "en", "0"))
        self.assertEqual(pinned("OVL_OPTS"),
                         "xino=on,nfs_export=off,index=off,uuid=null,verity=off,redirect_dir=off,metacopy=off")
        self.assertEqual(pinned("SHADOW_DAY"), "17693")
        # Written without a newline, as ask-language and ask-save-zram1 do.
        self.assertIn('printf \'%s\' "$QLANG" >"$E/.qlang"', TEXT)
        self.assertIn('printf \'%s\' "$ZRAMTL" >"$E/.zramtl.flg"', TEXT)
        self.assertIn('printf \'%s\' "$KEYMAP" >"$E/sfs/settings/initrd/keymap.$PROFILE"', TEXT)

    def test_never_the_hosts_dev(self):
        self.assertNotIn("--rbind /dev", TEXT)
        self.assertNotIn("--bind /dev", TEXT)
        self.assertIn('mount -t tmpfs -o mode=0755,size=1M bko-dev "$R/dev"', TEXT)

    def test_nothing_of_the_image_changed(self):
        # No mkfs, no tune2fs, no new table, no NVRAM entry, no download.
        for bad in ("mkfs", "tune2fs", "e2label", "sfdisk --", "sfdisk -q", "efibootmgr", "resize2fs", "apt-get", "curl", "wget"):
            self.assertNotIn(bad, TEXT.split("set -euo pipefail", 1)[1], bad)
        self.assertIn('dd if="$IMG" of="$DISK" bs=4M conv=fsync status=none', TEXT)
        self.assertIn('cmp -n "$IMG_BYTES" "$IMG" "$DISK"', TEXT)


class Layout(Base):
    DUMP = """label: dos
label-id: 0x122b88eb
device: /dev/nvme0n1
unit: sectors
sector-size: 512

/dev/nvme0n1p1 : start=        2048, size=       96256, type=ef, bootable
/dev/nvme0n1p2 : start=       98304, size=     2310144, type=83
"""

    def test_image_parts(self):
        self.assertEqual(self.out("image_parts").splitlines(),
                         ["label: dos", "1 2048 96256 ef *", "2 98304 2310144 83 -"])

    def test_the_images_dump_matches(self):
        self.assertEqual(self.out('mbr_parts "$(cat)"', stdin=self.DUMP), self.out("image_parts"))

    def test_other_tables_dont(self):
        for dump in (self.DUMP.replace(", bootable", ""), self.DUMP.replace("size=     2310144", "size=    62914560"),
                     self.DUMP.replace("label: dos", "label: gpt"),
                     self.DUMP + "/dev/nvme0n1p3 : start=     2408448, size=        2048, type=83\n"):
            self.assertNotEqual(self.out('mbr_parts "$(cat)"', stdin=dump), self.out("image_parts"))

    def test_sda_names(self):
        dump = self.DUMP.replace("/dev/nvme0n1p", "/dev/sda")
        self.assertEqual(self.out('mbr_parts "$(cat)"', stdin=dump), self.out("image_parts"))


class Keyboard(Base):
    """init's NEW_KB_HW_PROFILE, from a fake /sys."""

    def tree(self, devices):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        for name, (label, leds) in devices.items():
            p = Path(d, "sys/class/input", name)
            p.mkdir(parents=True)
            (p / "name").write_text(label + "\n")
            for led in leds:
                (p / f"{name}::{led}").mkdir()
        return d

    def test_the_initrds_pipeline(self):
        # The guard: the script refuses an initrd whose init computes it otherwise.
        self.assertIn("ls -1 -d /sys/class/input/*/*::capslock 2>/dev/null | cut -f 1-5 -d '/' | xargs -I XXX cat XXX/name",
                      TEXT)

    def gnu_out(self, body):
        """out() with GNU cut first on PATH: kb_hw_profile's output ends in a
        newline as GNU cut ends its last line (BSD's leaves it off)."""
        b = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, b)
        if not shtools.gnu_bin(b, "cut"):
            self.skipTest("kb_hw_profile's last newline is GNU cut's: needs it (on a Mac, Homebrew's coreutils)")
        return self.out(f'PATH="{b}:$PATH"\n{body}')

    def test_one_keyboard(self):
        d = self.tree({"input3": ("AT Translated Set 2 keyboard", ["capslock", "numlock"]),
                       "input5": ("ThinkPad Extra Buttons", []), "input1": ("Power Button", [])})
        self.assertEqual(self.gnu_out(f'kb_hw_profile "{d}"'), "ATTranslatedSet2keyboard\n")

    def test_order_is_ls_order(self):
        d = self.tree({"input3": ("AT Translated Set 2 keyboard", ["capslock"]),
                       "input12": ("Logitech USB Keyboard", ["capslock"])})
        # C order: input12 before input3.
        self.assertEqual(self.gnu_out(f'kb_hw_profile "{d}"'), "LogitechUSBKeyboardATTranslatedSet2keyboard\n")

    def test_sixty_characters(self):
        d = self.tree({"input3": ("A" * 50 + " keyboard-x", ["capslock"]), "input4": ("Second keyboard", ["capslock"])})
        out = self.out(f'kb_hw_profile "{d}"').strip()
        self.assertEqual(len(out), 60)
        self.assertEqual(out, ("A" * 50 + "keyboardx" + "Second")[:60])

    def test_none(self):
        d = self.tree({"input1": ("Power Button", [])})
        # Empty, as init's $(...) has it (keymap. then names the file).
        self.assertEqual(self.out(f'kb_hw_profile "{d}"').strip(), "")
        self.assertEqual(self.out('kb_hw_profile "/nonexistent"').strip(), "")


def newc(entries, trailer=True, tail=b""):
    """A newc archive of ENTRIES: (name, mode, body[, nlink, ino]); name and
    body bytes or str."""
    out = bytearray()

    def one(name, mode, body, nlink=1, ino=0):
        name = name.encode() if isinstance(name, str) else name
        body = body.encode() if isinstance(body, str) else body
        hdr = b"070701" + b"".join(b"%08X" % v for v in (ino, mode, 0, 0, nlink, 1700000000, len(body), 0, 0, 0, 0,
                                                           len(name) + 1, 0))
        out.extend(hdr + name + b"\0")
        out.extend(b"\0" * (-len(out) % 4))
        out.extend(body)
        out.extend(b"\0" * (-len(out) % 4))

    for e in entries:
        one(*e)
    if trailer:
        one("TRAILER!!!", 0, b"")
    return bytes(out) + tail


class Newc(Base):
    """newc_reader_py, the rescue's stand-in for cpio -idm: run as the script
    runs it (python3 -I -c), on crafted archives."""

    def setUp(self):
        self.src = self.out("newc_reader_py")

    def read(self, archive, *pats):
        # Each run in a fresh DEST (self.dest), beside which nothing may appear.
        self.dest = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dest)
        return subprocess.run([shutil.which("python3"), "-I", "-c", self.src, self.dest, *pats], input=archive,
                              capture_output=True, timeout=60)

    def test_the_script_runs_it_so(self):
        self.assertIn('python3 -I -c "$(newc_reader_py)" "$W/ird" init', TEXT)
        self.assertNotRegex(TEXT, r"(?m)^[^#\n]*\bcpio -i")
        self.assertNotRegex(TEXT, r"(?m)^for t in [^\n]*\bcpio\b")

    def test_unpacks_what_matches(self):
        arc = newc([(".", 0o40755, b""), ("skeleton", 0o40755, b""), ("skeleton/files", 0o42770, b""),
                    ("skeleton/files/a", 0o100640, "hello\n"), ("skeleton/l", 0o120777, "/etc/shadow"),
                    ("init", 0o100755, "#!/bin/sh\n"), ("inc/03first", 0o100644, "x" * 5),
                    ("dev/console", 0o20600, b""), ("lib/keymaps/us.gz", 0o100644, b"\x1f\x8b"),
                    ("h1", 0o100644, b"", 2, 77), ("h2", 0o100644, "linked", 2, 77),
                    ("other", 0o100644, "not wanted")])
        r = self.read(arc, "skeleton*", "init", "inc/*", "lib/keymaps/*", "h*", "dev/*")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.decode().strip(), "9 made, 1 skipped")
        d = Path(self.dest)
        self.assertEqual((d / "skeleton/files/a").read_text(), "hello\n")
        self.assertEqual((d / "skeleton/files/a").stat().st_mode & 0o7777, 0o640)
        self.assertEqual((d / "skeleton/files/a").stat().st_mtime, 1700000000)
        self.assertEqual((d / "skeleton/files").stat().st_mtime, 1700000000)
        self.assertEqual(os.readlink(d / "skeleton/l"), "/etc/shadow")
        self.assertEqual((d / "init").stat().st_mode & 0o7777, 0o755)
        # inc wasn't in the archive: made as cpio -d makes it.
        self.assertTrue((d / "inc").is_dir())
        self.assertEqual((d / "inc/03first").read_text(), "xxxxx")
        self.assertEqual((d / "h1").read_text(), "linked")
        self.assertEqual((d / "h1").stat().st_ino, (d / "h2").stat().st_ino)
        self.assertFalse((d / "other").exists())
        self.assertFalse((d / "dev/console").exists())

    def test_one_hard_link_wanted(self):
        arc = newc([("a", 0o100644, b"", 2, 5), ("b", 0o100644, "data", 2, 5)])
        r = self.read(arc, "a")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((Path(self.dest) / "a").read_text(), "data")
        self.assertFalse((Path(self.dest) / "b").exists())

    def refused(self, arc, want, *pats):
        r = self.read(arc, *(pats or ("*",)))
        outside = Path(self.dest).parent / "bko-newc-escape"
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(want, r.stderr.decode())
        self.assertNotIn("Traceback", r.stderr.decode())
        self.assertFalse(outside.exists())
        self.assertFalse(Path("/tmp/bko-newc-escape").exists())

    def test_hostile_archives(self):
        self.refused(newc([("../bko-newc-escape", 0o100644, "x")]), "unsafe name")
        self.refused(newc([("a/../../bko-newc-escape", 0o100644, "x")]), "unsafe name")
        self.refused(newc([("/tmp/bko-newc-escape", 0o100644, "x")]), "absolute name")
        self.refused(newc([("a//b", 0o100644, "x")]), "unsafe name")
        # An unwanted hostile name is refused too: nothing is half-trusted.
        self.refused(newc([("../bko-newc-escape", 0o100644, "x")]), "unsafe name", "init")
        # A symlink, then a file through it.
        self.refused(newc([("s", 0o120777, tempfile.gettempdir()), ("s/bko-newc-escape", 0o100644, "x")]),
                     "isn't a directory")
        # A symlink, then a file of its name (written through it).
        self.refused(newc([("s", 0o120777, "/tmp/bko-newc-escape"), ("s", 0o100644, "x")]), "exists already")
        self.refused(newc([("a", 0o100644, "x"), ("a", 0o100644, "y")]), "exists already")
        self.refused(newc([("d", 0o40755, b""), ("d", 0o100644, "y")]), "exists already")

    def test_broken_archives(self):
        good = newc([("a", 0o100644, "hello")])
        self.refused(good[:-60], "truncated")
        self.refused(newc([("a", 0o100644, "hello")], trailer=False), "truncated header")
        self.refused(b"070707" + good[6:], "not a newc header")
        self.refused(good + newc([("b", 0o100644, "second")]), "data after the trailer")
        # Zero padding after the trailer is fine (block padding).
        r = self.read(good + b"\0" * 512, "*")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_unpacker(self):
        for magic, want in (("303730373031", "cat"), ("303730373032", "cat"), ("1f8b08000000", "gzip -dc"),
                            ("fd377a585a00", "xz -dc"), ("28b52ffd0458", "zstd -dc")):
            self.assertEqual(self.out(f"initrd_unpacker {magic}"), want + "\n")
        for magic in ("303730373037", "425a68393141", ""):
            rc, out, _ = self.sh(f"initrd_unpacker '{magic}'")
            self.assertEqual((rc, out), (1, ""))


class Files(Base):
    def test_config(self):
        self.assertEqual(self.out("config_text us '' ATTranslatedSet2keyboard"),
                         "KEYMAP='us'\nALLOW_ASK_PW=''\nKB_HW_PROFILE='ATTranslatedSet2keyboard'\n")

    # The initrd's /etc/shadow, in part (7.5.3).
    SHADOW = ("root:*:20404:0:99999:7:::\ndaemon:*:20404:0:99999:7:::\nrover:HX0HQo2YlqLIk:17000:0:99999:7:::\n"
              "zeus:!:20404:0:99999:7:::\n_dhcpcd:!*:20404::::::\n")

    def test_shadow_as_05_writes_it(self):
        self.assertEqual(self.out("shadow_text", stdin=self.SHADOW),
                         "daemon:*:20404:0:99999:7:::\nrover:HX0HQo2YlqLIk:17000:0:99999:7:::\n_dhcpcd:!*:20404::::::\n"
                         "zeus:!:17693:0:99999:7:::\nroot:*:17693:0:99999:7:::\n")

    def test_shadow_root_isnt_locked_for_sshd(self):
        # sshd (UsePAM off) refuses keys too for a hash starting "!".
        out = self.out("shadow_text", stdin="")
        self.assertRegex(out, r"(?m)^root:\*:")
        self.assertNotRegex(out, r"(?m)^root:!")
        # 05 asks a root password unless a line starts with root.
        self.assertEqual(len([ln for ln in out.splitlines() if ln.startswith("root")]), 1)

    def test_shadow_mode_is_05s(self):
        # touch then >, under init's umask 022: 644, as 05 leaves it.
        self.assertIn('touch "$E/.session/session1/etc/shadow"\nshadow_text <"$I/etc/shadow" >"$E/.session/session1/etc/shadow"', TEXT)
        self.assertIn("umask 022", TEXT)

    # The image's sshd_config, in part (7.5.3).
    SSHD = ("Protocol 2\nAuthorizedKeysFile .ssh/authorized_keys\nChallengeResponseAuthentication no\n"
            "#PermitRootLogin no\nUsePrivilegeSeparation sandbox # Default for new installations.\nPort 22\n"
            "PermitRootLogin yes\nSubsystem sftp internal-sftp\n")

    def test_sshd_config(self):
        out = self.out("sshd_config_text", stdin=self.SSHD)
        lines = out.splitlines()
        self.assertEqual(lines[1:5], ["PermitRootLogin prohibit-password", "PasswordAuthentication no",
                                      "KbdInteractiveAuthentication no", "HostKey /etc/ssh/ssh_host_ed25519_key"])
        self.assertIn("#BackShot1# PermitRootLogin yes", lines)
        self.assertIn("#BackShot1# ChallengeResponseAuthentication no", lines)
        # Comments and the other lines as they were.
        for keep in ("#PermitRootLogin no", "Protocol 2", "Port 22", "Subsystem sftp internal-sftp",
                     "UsePrivilegeSeparation sandbox # Default for new installations."):
            self.assertIn(keep, lines)
        active = [ln.split()[0].lower() for ln in lines if ln.strip() and not ln.lstrip().startswith("#")]
        self.assertEqual(active.count("permitrootlogin"), 1)

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text easytest", stdin="127.0.0.1 localhost EASYPC\n"), "127.0.0.1 localhost easytest\n")
        self.assertEqual(self.out("hosts_text easytest", stdin="127.0.0.1 localhost EASYPC\n10.0.0.2 nas\n"),
                         "127.0.0.1 localhost easytest\n10.0.0.2 nas\n")

    EASY_ALLOW = "ALL: LOCAL\n"

    def test_hosts_allow(self):
        self.assertEqual(self.out("hosts_allow_text", stdin=self.EASY_ALLOW), "ALL: LOCAL\nsshd: ALL\n")
        self.assertEqual(self.out("hosts_allow_text", stdin="ALL: LOCAL"), "ALL: LOCAL\nsshd: ALL\n")
        done = "ALL: LOCAL\nsshd: ALL\n"
        self.assertEqual(self.out("hosts_allow_text", stdin=done), done)
        self.assertNotRegex(TEXT, r">>?\s*\S*hosts\.deny")

    def test_start_script(self):
        out = self.out("start_script_text")
        self.assertTrue(out.startswith("#!/bin/sh\n"))
        for want in ("start)", "stop)", "mkdir -p -m 755 /run/sshd",
                     "start-stop-daemon --start --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd",
                     "start-stop-daemon --stop --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd"):
            self.assertIn(want, out)
        # The image's missing helper is named in a comment, never run.
        self.assertFalse([ln for ln in out.splitlines() if "sshd_check_keys" in ln and not ln.startswith("#")])
        with tempfile.NamedTemporaryFile("w", suffix=".sh", delete=False) as f:
            f.write(out)
        self.addCleanup(os.unlink, f.name)
        for sh in ("sh", "dash", "busybox"):
            exe = shutil.which(sh)
            if not exe:
                continue
            cmd = [exe, "sh", "-n", f.name] if sh == "busybox" else [exe, "-n", f.name]
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, f"{sh}: {r.stderr}")

    def test_writes_are_copy_ups(self):
        # Files of the image are rewritten in place (the overlay copies them
        # up with their owner and mode), never replaced.
        for f in ("etc/ssh/sshd_config", "etc/ssh/ssh_host_ed25519_key", "etc/ssh/ssh_host_ed25519_key.pub",
                  "etc/hosts.allow", "etc/hosts"):
            self.assertRegex(TEXT, rf'(?m)^cat "[^"]+" >"\$R/{re.escape(f)}"$', f)
        self.assertNotRegex(TEXT, r'install [^\n]*"\$R/etc/ssh/ssh_host')
        self.assertIn('printf \'%s\' "$HOST" >"$R/etc/hostname"', TEXT)
        self.assertIn('START_SCRIPT=sshd-backshot1', TEXT)
        self.assertIn("[[ ! -x $R/etc/init.d/sshd ]]", TEXT)


class Replay(unittest.TestCase):
    """The first boot's writes, in 03's order, and the guards on the initrd."""

    def test_order_as_03(self):
        keys = ['printf \'%s\' "$QLANG" >"$E/.qlang"', 'mkdir "$E/containers"', 'mkdir "$E/releases" "$E/files"',
                'mkdir "$E/.session" "$E/.tempwork" "$E/data"', 'cp -a -f "$I/skeleton/containers" "$E/"',
                '.sessionSKEL"/* "$E/containers/$c/.session/"', 'cp -a -f "$I/skeleton/releases" "$E/"',
                'cp -a -f "$I/skeleton/files" "$E/"', 'cp -a -f "$I/skeleton/sfs" "$E/"',
                'config_text "$KEYMAP" "" "$PROFILE" >"$E/sfs/settings/initrd/CONFIG"',
                'chmod 700 "$E/.session/session1/root"', 'mkdir -p "$E/.session/tempwork"',
                'shadow_text <"$I/etc/shadow"', 'printf \'%s\' "$ZRAMTL" >"$E/.zramtl.flg"']
        at = [TEXT.index(k) for k in keys]
        self.assertEqual(at, sorted(at))

    def test_guards(self):
        for want in ("die \"init's keyboard profile isn't computed as this script computes it\"",
                     "inc/02read-wkg doesn't read .zramtl.flg and .qlang",
                     "inc/03first-boot-kb-pw doesn't write CONFIG and keymap.<profile> as replayed here",
                     "inc/05first-boot-extra doesn't skip its root password on a root line",
                     "inc/layer0's overlay isn't mounted with $OVL_OPTS",
                     "ENTER at the keyboard prompt picks $km, not $KEYMAP.gz",
                     "07new-version would take it for an upgrade",
                     "is encrypted (lsattr $a)"):
            self.assertIn(want, TEXT)
        self.assertIn('upperdir=$E/.session/session1,workdir=$E/.session/tempwork', TEXT)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: easyos-bootstrap-qemu.sh TEST_IMG IMG WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("backshot1/easyos", QTEXT)
        self.assertIn("backshot1/keys", QTEXT)
        self.assertIn("easyos-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-EASYOS-INSTALL-OK", QTEXT)
        self.assertIn("echo BKO-EASYOS-INSTALL-OK", TEXT)
        self.assertIn("SERIAL=BKOEASYTEST HOST=easytest", QTEXT)
        self.assertIn(f"WKG_UUID={WKG_UUID}", QTEXT)
        self.assertIn('HERE=$(cd "$(dirname "$0")" && pwd)', QTEXT)


class Rehearsal(unittest.TestCase):
    """The rehearsal as text: the fake mybig512, the scripts `backshot1
    stage` puts on the drive, the menu flags, the boot-time bound, the four
    boots."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_each_staged_script_parses_in_what_its_first_line_names(self):
        m = re.search(r"^PARSE_BS1=\$\(cat <<'SH'\n(.*?)^SH\n\)$", QTEXT, re.M | re.S)
        self.assertTrue(m, "no PARSE_BS1 heredoc")
        snippet = m.group(1)
        names = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M).group(1).split()

        def run(d):
            return subprocess.run([BASH, "-c", snippet], cwd=d, capture_output=True, text=True, timeout=120)

        with tempfile.TemporaryDirectory() as d:
            for x in names:
                shutil.copy(BS1 / f"bs1-{x}", d)
            shutil.copy(TESTVM / "ostree_paths.py", d)
            r = run(d)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual([], [p.name for p in Path(d).rglob("*") if p.suffix == ".pyc" or p.name == "__pycache__"])
            for name, body, how in (("bs1-perl", "#!/usr/bin/perl\n1;\n", "nothing parses it: #!/usr/bin/perl"),
                                    ("bs1-badsh", "#!/bin/sh\nif then\n", "sh"),
                                    ("bs1-badbash", "#!/bin/bash\n[[ \n", "bash"),
                                    ("bad.py", "def(:\n", "python3")):
                Path(d, name).write_text(body)
                r = run(d)
                self.assertEqual(r.returncode, 1, name)
                self.assertIn(f"does not parse: {name} ({how})", r.stdout)
                os.unlink(Path(d, name))

    def menu_left(self, files):
        """MENU_LEFT run on a fake working folder holding FILES {path: text}."""
        m = re.search(r"^MENU_LEFT=\$\(cat <<'SH'\n(.*?)^SH\n\)$", QTEXT, re.M | re.S)
        self.assertTrue(m, "no MENU_LEFT heredoc")
        with tempfile.TemporaryDirectory() as e:
            for path, text in files.items():
                Path(e, path).parent.mkdir(parents=True, exist_ok=True)
                Path(e, path).write_text(text)
            r = subprocess.run(["sh", "-s", e, "nvme0n1p2"], input=m.group(1), capture_output=True, text=True,
                               timeout=30)
        return r.returncode, r.stdout

    def test_menu_left(self):
        normal = {".fsckme.flg": "nvme0n1p2,ext4,", ".easyos-bootcnt": "1", ".session/session1/root/bko-persist": "1"}
        self.assertEqual(self.menu_left(normal), (0, ""))
        self.assertEqual(self.menu_left({}), (0, ""))
        for path, text in ((".fsckme.flg", "nvme0n1p2,ext4,REQUEST"), (".fsckme.flg", "nvme0n1p2,ext4,MAXIMAL"),
                           (".rollback.flg", ",last"), (".rollback.flg", ""),
                           (".session/session1/root/bootcnt.txt", "")):
            rc, out = self.menu_left({**normal, path: text})
            self.assertEqual(rc, 1, (path, text))
            self.assertIn(path, out)
        self.assertIn('on root "sh -s $E ${TDEV}p2" <<<"$MENU_LEFT"', QTEXT)

    def test_boot_time_bound(self):
        self.assertIn('PROMPT_LIMIT:-240', QTEXT)
        self.assertIn('test "$up" -lt "$LIMIT"', QTEXT)
        self.assertNotIn("PROMPT_GAP", QTEXT)
        # Each EasyOS boot that runs booted() hands it its time to SSH.
        self.assertEqual(QTEXT.count('up=$((SECONDS - t0))'), 2)
        self.assertIn('booted easyos "$up"', QTEXT)
        self.assertIn('booted easyos-drive "$up"', QTEXT)
        # The initrd's timed prompts all wait 240 s or more.
        self.assertEqual(sorted(set(re.findall(r"read -t (\d+)", QTEXT))), ["15", "300"])

    def mount_big(self, label_found=True, mount_ok=True):
        """MOUNT_BIG as the guest runs it, with modprobe, blkid, mount,
        mountpoint and sleep faked; returns (rc, stderr, calls)."""
        m = re.search(r'^(MOUNT_BIG=".*?false; \}")$', QTEXT, re.M | re.S)
        self.assertTrue(m, "no MOUNT_BIG")
        cmd = subprocess.run([BASH, "-c", 'B=/mnt/bs1-backup BIG=mybig512\n' + m.group(1) + '\nprintf %s "$MOUNT_BIG"'],
                             capture_output=True, text=True, timeout=30).stdout
        with tempfile.TemporaryDirectory() as d:
            log, done = Path(d, "calls"), Path(d, "mounted")
            fakes = {
                "modprobe": f'echo "modprobe $*" >>{log}',
                "blkid": f'echo "blkid $*" >>{log}; ' + ('case "$*" in *"-t LABEL=mybig512"*) echo /dev/sdb1;; esac'
                                                        if label_found else "exit 2"),
                "mount": f'echo "mount $*" >>{log}; ' + (f"touch {done}" if mount_ok else "exit 32"),
                "mountpoint": f"test -e {done}",
                "sleep": "true",
                "mkdir": "true",
            }
            for name, body in fakes.items():
                Path(d, name).write_text(f"#!/bin/sh\n{body}\n")
                os.chmod(Path(d, name), 0o755)
            env = {**os.environ, "PATH": f"{d}:{os.environ['PATH']}"}
            r = subprocess.run(["sh", "-c", cmd], capture_output=True, text=True, timeout=30, env=env)
            calls = log.read_text().splitlines() if log.exists() else []
        return r.returncode, r.stderr, calls

    def test_mount_big(self):
        rc, err, calls = self.mount_big()
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls, ["modprobe xfs", "blkid -c /dev/null -o device -t LABEL=mybig512",
                                 "mount -t xfs /dev/sdb1 /mnt/bs1-backup"])
        rc, err, calls = self.mount_big(label_found=False)
        self.assertEqual(rc, 1)
        self.assertIn("MOUNT_BIG: LABEL=mybig512 is ''", err)
        self.assertFalse([c for c in calls if c.startswith("mount ")])
        rc, err, calls = self.mount_big(mount_ok=False)
        self.assertEqual(rc, 1)
        self.assertEqual(sum(c.startswith("mount -t xfs /dev/sdb1 ") for c in calls), 15)
        self.assertIn("MOUNT_BIG: LABEL=mybig512 is '/dev/sdb1'", err)
        self.assertNotIn("2>/dev/null", re.search(r'^MOUNT_BIG=".*?"$', QTEXT, re.M | re.S).group(0))

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm easyos\n", "vm easyos-drive drive", 'vm easyos-fallback "" "$W/vars-fallback.fd"',
                     "test -s /root/bko-persist", "vm_off root 'poweroff'", 'test "$off_by_itself" = yes',
                     "fscryptctl get_policy", "EOS_TOP_LEVEL_ZRAM='0'", "upperdir=[^,]*/easyos/\\\\.session/session1,",
                     "no NVRAM entry made"):
            self.assertIn(want, QTEXT)
        # Nothing is typed: no passphrase, no keyboard.
        self.assertNotIn("typer", QTEXT)
        self.assertNotIn("sendkey", QTEXT)


@unittest.skipUnless(BASH, "needs bash")
class DriveTyped(unittest.TestCase):
    """The drive is mounted as XFS by name wherever EasyOS (BusyBox's mount,
    which guessed iso9660 for the A100's hybrid-ISO drive, 2026-12-12) or
    the rescue mounts it: the driver's DRIVE line the rehearsal runs, and
    the rehearsal's own mount on the rescue."""

    def test_the_drive_line_the_rehearsal_runs(self):
        q = QEMU.read_text()
        m = re.search(r"^ *(drive_line=\$\(BACKUP_LABEL=\$BIG BACKUP_FSTYPE=xfs; .*)$", q, re.M)
        self.assertTrue(m, "no drive_line in the rehearsal")
        out = subprocess.run([BASH, "-c", f'BIG=mybig512; HERE={QEMU.parent}\n{m.group(1)}\nprintf %s "$drive_line"'],
                             capture_output=True, text=True, timeout=10)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("modprobe -q xfs 2>/dev/null; n=0; until mount -t xfs LABEL=mybig512 $d 2>/dev/null;", out.stdout)
        self.assertIn("then mount -t xfs LABEL=mybig512 $d && break;", out.stdout)
        self.assertNotIn("mount LABEL=", out.stdout)

    def test_no_untyped_label_mount(self):
        self.assertNotRegex(QEMU.read_text(), r"mount LABEL=\$BIG")
        self.assertIn("mount -t xfs LABEL=$BIG $B", QEMU.read_text())


if __name__ == "__main__":
    unittest.main()
