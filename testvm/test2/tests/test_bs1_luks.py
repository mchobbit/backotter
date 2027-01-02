"""BackShot1's unattended LUKS unlock (docs/design/bs1-luks-unattended.md):
bs1-luks's crypttab edits, bs1-unlock-key's fallbacks and bs1-common's
evidence of how a boot opened each volume and its layout_keys, on fake
inputs and the corpus's dumps.  No VM, no root, no initramfs: fake mount,
askpass, cryptsetup, journalctl and lsblk."""

import hashlib
import json
import os
import re
import shlex
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
KEYSPEC = "/backshot1/keys/disk-passphrase:LABEL=mybig512"

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# The scripts resolve device names with GNU's readlink -f and realpath -e,
# which the fakes' /dev nodes (not there) need: Homebrew's on a Mac.  And
# lk_uki_files's find -xtype is GNU's (BSD's has none).
shtools.gnu_first("readlink", "realpath", "find")
GNU_FIND = shtools.gnu("find")
NO_GNU_FIND = "lk_uki_files's find -xtype is GNU's: needs it (on a Mac, Homebrew's findutils)"
# readlink, faked where a name under a directory this machine lacks (/dev/mapper on a Mac) must resolve as
# it does on the host: its -f is GNU's -m.  (Not Python's realpath: an adopt asks some 20 times, 23 ms of
# CPU each, a third of AdoptGptAuto's time; 2026-12-23.)
READLINK = f'''#!/bin/sh
[ "$1" != -f ] || {{ shift; set -- -m "$@"; }}
exec "{shutil.which("readlink")}" "$@"
'''


def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            return b
    return None


BASH = modern_bash()


def functions(path, *names):
    """The named functions' text from a bash file (each from `NAME() {` to
    the first `}` alone on a line)."""
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class Tmp(unittest.TestCase):
    def setUp(self):
        # Resolved: the scripts' readlink -f names a Mac's /var/folders/..
        # by /private/var/folders/.. (on Linux the same path).
        self.t = Path(tempfile.mkdtemp(prefix="bs1-luks-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    # The drive bs1-adopt runs from, where a class's adopt() takes it.
    label = "mybig512"

    def other_drive(self, label="bs1-a100"):
        """bs1-adopt from another drive from now on; its key spec."""
        self.label = label
        exe(self.bin / "blkid", f"#!/bin/sh\necho {label}\n")
        return KEYSPEC.replace("mybig512", label)

    def env(self, **kw):
        return {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", **kw}


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class TabEdit(Tmp):
    """lk_tab_edit: crypttab's key field and options, as adopt writes them."""

    def edit(self, text, *edits):
        tab = self.t / "crypttab"
        tab.write_text(text)
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$1" "${{@:2}}"'
        r = subprocess.run([BASH, "-c", script, "x", str(tab), *edits], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_s_puts_the_drive_key_and_timeout(self):
        out = self.edit("# <target> <source> <key> <options>\ndm_crypt-0 UUID=abc none luks,discard\nswap /dev/sdb2 /dev/urandom swap\n",
                        "dm_crypt-0|S|abc|1|0")
        self.assertEqual(out.splitlines(), ["# <target> <source> <key> <options>",
                                            f"dm_crypt-0\tUUID=abc\t{KEYSPEC}\tluks,discard,keyfile-timeout=30s",
                                            "swap /dev/sdb2 /dev/urandom swap"])

    def test_s_twice_is_the_same(self):
        once = self.edit("cryptroot\tUUID=abc\tnone\tluks,discard,keyfile-timeout=10s\n", "cryptroot|S|abc|1|1")
        self.assertIn("luks,discard,keyfile-timeout=30s", once)
        self.assertEqual(once.count("keyfile-timeout"), 1)
        self.assertEqual(self.edit(once, "cryptroot|S|abc|1|1"), once)

    def test_s_names_the_device_by_uuid_for_the_command_line(self):
        out = self.edit("root /dev/nvme0n1p3 none\n", "root|S|abc|1|1")
        self.assertEqual(out, f"root\tUUID=abc\t{KEYSPEC}\tkeyfile-timeout=30s\n")
        out = self.edit("root /dev/nvme0n1p3 none\n", "root|S|abc|1|0")
        self.assertTrue(out.startswith("root\t/dev/nvme0n1p3\t"))

    def test_s_adds_a_line_where_there_is_none(self):
        self.assertEqual(self.edit("", "root|S|abc|1|0"), f"root\tUUID=abc\t{KEYSPEC}\tkeyfile-timeout=30s\n")

    def test_d_adds_the_keyscript_and_leaves_the_key_field(self):
        out = self.edit("nvme0n1p3_crypt UUID=abc none luks,discard\n", "nvme0n1p3_crypt|D|abc|0|0")
        self.assertEqual(out, "nvme0n1p3_crypt\tUUID=abc\tnone\tluks,discard,keyscript=/usr/local/lib/backshot1/unlock-key\n")
        self.assertEqual(self.edit(out, "nvme0n1p3_crypt|D|abc|0|0"), out)

    def test_d_replaces_decrypt_keyctl_and_keeps_the_rest(self):
        line = "luks-197e UUID=197e none luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard\n"
        out = self.edit(line, "luks-197e|D|197e|0|0")
        self.assertEqual(out, "luks-197e\tUUID=197e\tnone\tluks,no-read-workqueue,no-write-workqueue,discard,"
                              "keyscript=/usr/local/lib/backshot1/unlock-key\n")
        self.assertEqual(self.edit(out, "luks-197e|D|197e|0|0"), out)

    def test_d_adds_no_line(self):
        self.assertEqual(self.edit("other UUID=x none luks\n", "root|D|abc|0|0"), "other UUID=x none luks\n")

    def test_s_renamed_for_gpt_auto(self):
        # EL10's /home line, renamed to gpt-auto's "home" (lk_ga_volume):
        # whether crypttab's luks-<UUID> or gpt-auto's home won the race at
        # this boot (the edit's NAME is the open one), one line, renamed; a
        # second run over the result, either way, reproduces it.
        tab = "luks-abc UUID=abc none discard\nluks-r UUID=r none discard\n"
        want = f"home\tUUID=abc\t{KEYSPEC}\tdiscard,keyfile-timeout=30s\nluks-r UUID=r none discard\n"
        for opened in ("luks-abc", "home"):
            with self.subTest(opened):
                out = self.edit(tab, f"{opened}|S|abc|1|0||home|luks-abc")
                self.assertEqual(out, want)
                for again in ("luks-abc", "home"):
                    self.assertEqual(self.edit(out, f"{again}|S|abc|1|0||home|luks-abc"), want)

    def test_s_renamed_adds_one_line_under_the_new_name(self):
        self.assertEqual(self.edit("", "home|S|abc|1|0||home|-"), f"home\tUUID=abc\t{KEYSPEC}\tkeyfile-timeout=30s\n")

    def test_s_without_a_rename_still_matches_by_name_only(self):
        # As before: no NEW, so a line by another name is another volume's.
        out = self.edit("luks-abc UUID=abc none discard\n", "home|S|abc|1|0")
        self.assertEqual(out, f"luks-abc UUID=abc none discard\nhome\tUUID=abc\t{KEYSPEC}\tkeyfile-timeout=30s\n")


@unittest.skipUnless(shutil.which("sh"), "no sh")
class UnlockKey(Tmp):
    """bs1-unlock-key: the drive's key when it's there, else the prompt; a
    mark for each in run/backshot1-unlock."""

    def setUp(self):
        super().setUp()
        self.root = self.t / "root"
        for d in ("etc/backshot1", "run", "dev/disk/by-label", "lib/cryptsetup", "drive/backshot1/keys"):
            (self.root / d).mkdir(parents=True)
        (self.root / "drive/backshot1/keys/disk-passphrase").write_text("s3cret")
        exe(self.root / "lib/cryptsetup/askpass", '#!/bin/sh\necho "ASKED: $1" >&2\nprintf typed-pass\n')
        # mount -t T -o O DEV DIR: the drive's files into DIR.
        exe(self.bin / "mount", f'#!/bin/sh\necho "$@" >>"{self.t}/mounts"\nfor d; do :; done\ncp -R "{self.root}/drive/." "$d/"\n')
        exe(self.bin / "umount", '#!/bin/sh\nrm -rf "$1"/*\n')
        exe(self.bin / "modprobe", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "cryptsetup", f'#!/bin/sh\nexit "$(cat "{self.t}/cryptsetup-rc" 2>/dev/null || echo 0)"\n')
        self.record()

    def record(self, wait=2, volumes="root:abc:E"):
        (self.root / "etc/backshot1/luks-unlock").write_text(textwrap.dedent(f"""\
            family=D
            label=mybig512
            path=/backshot1/keys/disk-passphrase
            fstype=ext4
            wait={wait}
            volumes='{volumes}'
            """))

    def plug(self):
        (self.root / "dev/disk/by-label/mybig512").write_text("")

    def run_key(self, *args, **env):
        return subprocess.run(["sh", str(BS1 / "bs1-unlock-key"), *args], capture_output=True, text=True,
                              env=self.env(BS1_UNLOCK_ROOT=str(self.root), **env))

    def marks(self):
        p = self.root / "run/backshot1-unlock"
        return p.read_text().splitlines() if p.exists() else []

    def test_keyscript_reads_the_drive(self):
        self.plug()
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertEqual((r.returncode, r.stdout), (0, "s3cret"), r.stderr)
        self.assertEqual(self.marks(), ["root drive"])
        self.assertIn("-o ro,noload", (self.t / "mounts").read_text())
        self.assertFalse((self.root / "run/backshot1-keydev").exists())

    def test_keyscript_asks_without_the_drive(self):
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertEqual((r.returncode, r.stdout), (0, "typed-pass"), r.stderr)
        self.assertIn("waiting up to 2 s", r.stderr)
        self.assertIn("ASKED: Please unlock disk root: ", r.stderr)
        self.assertEqual(self.marks(), ["root typed"])

    def test_keyscript_asks_on_a_second_try(self):
        self.plug()
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="1")
        self.assertEqual(r.stdout, "typed-pass")
        self.assertFalse((self.t / "mounts").exists(), "the second try mustn't read the drive again")
        self.assertEqual(self.marks(), ["root typed"])

    def test_keyscript_asks_when_the_drive_has_no_key(self):
        self.plug()
        (self.root / "drive/backshot1/keys/disk-passphrase").unlink()
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertEqual(r.stdout, "typed-pass")
        self.assertEqual(self.marks(), ["root typed"])

    def test_keyscript_waits_once_a_boot(self):
        # No drive for root (the initramfs): the mark in run/ makes /home
        # (cryptdisks-early) ask at once, and a fresh boot looks again.
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertIn("waiting up to 2 s", r.stderr)
        self.assertTrue((self.root / "run/backshot1-nodrive").exists())
        self.plug()
        r = self.run_key("none", CRYPTTAB_NAME="home", CRYPTTAB_TRIED="0")
        self.assertEqual((r.returncode, r.stdout), (0, "typed-pass"), r.stderr)
        self.assertNotIn("waiting", r.stderr)
        self.assertIn("ASKED: Please unlock disk home: ", r.stderr)
        self.assertFalse((self.t / "mounts").exists(), "no second look for the drive this boot")
        self.assertEqual(self.marks(), ["root typed", "home typed"])
        (self.root / "run/backshot1-nodrive").unlink()
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertEqual(r.stdout, "s3cret", r.stderr)

    def test_keyscript_with_the_drive_leaves_no_nodrive_mark(self):
        self.plug()
        for n in ("root", "home"):
            r = self.run_key("none", CRYPTTAB_NAME=n, CRYPTTAB_TRIED="0")
            self.assertEqual(r.stdout, "s3cret", r.stderr)
        self.assertFalse((self.root / "run/backshot1-nodrive").exists())
        self.assertEqual(self.marks(), ["root drive", "home drive"])

    def test_keyscript_without_a_record_asks(self):
        (self.root / "etc/backshot1/luks-unlock").unlink()
        r = self.run_key("none", CRYPTTAB_NAME="root", CRYPTTAB_TRIED="0")
        self.assertEqual(r.stdout, "typed-pass")

    def test_hook_writes_a_key_that_opens(self):
        self.plug()
        out = self.root / "crypto_keyfile.bin"
        r = self.run_key("--to", str(out))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(out.read_text(), "s3cret")
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o600)
        self.assertEqual(self.marks(), ["root drive"])

    def test_hook_leaves_no_file_for_a_wrong_key(self):
        self.plug()
        (self.t / "cryptsetup-rc").write_text("2")
        out = self.root / "crypto_keyfile.bin"
        r = self.run_key("--to", str(out))
        self.assertEqual(r.returncode, 0)
        self.assertFalse(out.exists())
        self.assertEqual(self.marks(), ["root typed"])

    def test_hook_without_the_drive(self):
        out = self.root / "crypto_keyfile.bin"
        r = self.run_key("--to", str(out))
        self.assertEqual(r.returncode, 0)
        self.assertFalse(out.exists())
        self.assertEqual(self.marks(), ["root typed"])


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class Evidence(Tmp):
    """unlock_how and unlock_mode: how this boot opened each volume."""

    def setUp(self):
        super().setUp()
        self.rec = self.t / "luks-unlock"
        self.mark = self.t / "backshot1-unlock"
        self.journal = self.t / "journal"
        self.journal.write_text("")
        exe(self.bin / "journalctl", f'#!/bin/sh\ncat "{self.journal}"\n')
        self.names = "root"

    def call(self, expr):
        lib = functions(BS1 / "bs1-common", "luks_rec", "unlock_how", "grub_luks_boot", "grub_luks_reason", "unlock_mode")
        # luks_names: the open LUKS mappings on the disk.  No grub.cfg (EvidenceGrub has one).
        script = (f'LUKS_REC="{self.rec}" UNLOCK_MARK="{self.mark}" GRUB_DIRS="{self.t}/no-grub"\n{lib}\n'
                  f'luks_names() {{ printf "%s" "{self.names}"; }}\n{expr}')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def record(self, family, volumes="", own="", reason=""):
        self.rec.write_text(f"family={family}\ngenerator=dracut\nvolumes='{volumes}'\nown='{own}'\nreason='{reason}'\n")

    def test_s_mounted_key_device_is_the_drive(self):
        for line in (r"Mounted run-systemd-cryptsetup-keydev\x2droot.mount - /run/systemd/cryptsetup/keydev-root.",
                     "Mounted /run/systemd/cryptsetup/keydev-root."):
            self.journal.write_text(f"Starting something\n{line}\nFinished systemd-cryptsetup@root.service\n")
            self.assertEqual(self.call("unlock_how root S"), "drive\n", line)

    def test_s_key_that_failed_was_typed(self):
        self.journal.write_text("Mounted /run/systemd/cryptsetup/keydev-root.\n"
                                "Failed to activate with key file '/run/systemd/cryptsetup/keydev-root/backshot1/keys/disk-passphrase'. (Key data incorrect?)\n")
        self.assertEqual(self.call("unlock_how root S"), "typed\n")

    def test_s_no_key_device_was_typed(self):
        self.journal.write_text("Mounted /run/systemd/cryptsetup/keydev-rootx.\nTimed out waiting for device /dev/disk/by-label/mybig512.\n")
        self.assertEqual(self.call("unlock_how root S"), "typed\n")

    def test_d_and_e_read_the_last_mark(self):
        self.assertEqual(self.call("unlock_how root D"), "typed\n")
        self.mark.write_text("root drive\nswap drive\n")
        self.assertEqual(self.call("unlock_how root D"), "drive\n")
        self.mark.write_text("root drive\nroot typed\n")
        self.assertEqual(self.call("unlock_how root E"), "typed\n")

    def test_r_reads_the_last_mark(self):
        self.assertEqual(self.call("unlock_how cryptroot R"), "typed\n")
        self.mark.write_text("cryptroot drive\n")
        self.assertEqual(self.call("unlock_how cryptroot R"), "drive\n")
        self.mark.write_text("cryptroot fetched\n")
        self.assertEqual(self.call("unlock_how cryptroot R"), "fetched\n")

    def test_r_mode_drive_with_a_dmcrypt_volume_own(self):
        self.names = "cryptroot\ncryptdata"
        self.record("R", volumes="cryptroot:abc:R", own="cryptdata:def")
        self.mark.write_text("cryptroot drive\n")
        self.assertEqual(self.call("unlock_mode nvme0n1"),
                         "drive: the backup drive's key opened every typed volume at this boot (family R)\n  cryptroot drive\n  cryptdata own\n")

    def test_mode_drive(self):
        self.record("D", volumes="root:abc:D")
        self.mark.write_text("root drive\n")
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("drive: "), out)
        self.assertIn("\n  root drive\n", out)

    def test_mode_attended_when_typed_this_boot(self):
        self.record("D", volumes="root:abc:D")
        self.mark.write_text("root typed\n")
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("attended: root was typed at this boot"), out)

    def test_mode_without_a_record(self):
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("attended: not set up"), out)

    def test_mode_family_a_says_why(self):
        self.record("A", reason="the initramfs is mkinitfs")
        self.assertTrue(self.call("unlock_mode nvme0n1").startswith("attended: the initramfs is mkinitfs"))

    def test_mode_own(self):
        self.record("own", own="root:abc")
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("own: "), out)
        self.assertIn("  root own", out)

    def test_mode_none(self):
        self.names = ""
        self.assertTrue(self.call("unlock_mode nvme0n1").startswith("none: "))

    def test_mode_volume_missing_from_record(self):
        self.record("S", volumes="other:abc:S")
        self.assertIn("root isn't in", self.call("unlock_mode nvme0n1"))


    def test_b_is_the_key_device_mount_as_s(self):
        # AerynOS: blsforme's rd.luks.uuid names the mapping luks-UUID.
        self.names = f"luks-{UUID}"
        esc = UUID.replace("-", "\\x2d")
        self.journal.write_text(f"Mounted run-systemd-cryptsetup-keydev\\x2dluks\\x2d{esc}.mount - /run/systemd/cryptsetup/keydev-luks-{UUID}.\n"
                                f"Finished systemd-cryptsetup@luks\\x2d{esc}.service - Cryptography Setup for luks-{UUID}.\n")
        self.assertEqual(self.call(f"unlock_how luks-{UUID} B"), "drive\n")
        self.record("B", volumes=f"luks-{UUID}:{UUID}:B")
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("drive: ") and "(family B)" in out, out)
        self.assertIn(f"  luks-{UUID} drive\n", out)
        self.journal.write_text(f"Finished systemd-cryptsetup@luks\\x2d{esc}.service - Cryptography Setup for luks-{UUID}.\n")
        self.assertTrue(self.call("unlock_mode nvme0n1").startswith(f"attended: luks-{UUID} was typed"))

    def test_k_is_the_keystore_hooks_mark(self):
        # Ubuntu's ZFS keystore (family S, volume HOW K): the dracut hooks' mark.
        self.names = "keystore-rpool"
        self.record("S", volumes=f"keystore-rpool:{UUID}:K")
        self.assertTrue(self.call("unlock_mode nvme0n1").startswith("attended: keystore-rpool was typed"))
        self.mark.write_text("keystore-rpool drive\n")
        out = self.call("unlock_mode nvme0n1")
        self.assertTrue(out.startswith("drive: ") and "(family S)" in out, out)
        self.assertIn("  keystore-rpool drive\n", out)
        self.mark.write_text("keystore-rpool fetched\n")
        self.assertTrue(self.call("unlock_mode nvme0n1").startswith("attended: keystore-rpool was fetched"))


UUID = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0"
OTHER = "11111111-2222-3333-4444-555555555555"


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class VerifyOtherDrive(Tmp):
    """bs1-verify's "opened by the backup drive's key" checks and its RESULT,
    as written: a restored record that names another drive's label makes them
    not applicable, said and counted; else they are as strict as ever."""

    def verify(self, label, now="typed", freebsd="", kenv="", rec_more="", stick=" ext4\nbs1-x13 ext4\n"):
        t = self.t
        (t / "baseline").mkdir(exist_ok=True)
        (t / "baseline/unlock.txt").write_text("drive: the backup drive's key opened every typed volume at this boot (family D)\n"
                                               "  root drive\n  home drive\n  data own\n")
        rec = t / "luks-unlock"
        rec.unlink(missing_ok=True)
        if label is not None:
            rec.write_text((f"family=D\nlabel='{label}'\n" if label else "family=D\n") + rec_more)
        exe(self.bin / "kenv", f"#!/bin/sh\necho '{kenv}'\n")
        v = (BS1 / "bs1-verify").read_text()
        a = v.index("# key_part_here LABEL")
        exe(self.bin / "lsblk", "#!/bin/sh\ncase $* in '-nrpo LABEL,FSTYPE'|'-nrpo LABEL,FSTYPE /dev/sda') ;; *) exit 1 ;; esac\ncat <<'EOF'\n" + stick + "EOF\n")
        block = v[a:v.index("# Own by a TPM2 token", a)]
        end = v[v.rindex("if [[ $fails -eq 0 ]]; then r=PASS"):]
        counters = v[v.index("fails=0\ncheck() {"):v.index("trap 'drop_tree || exit 1' EXIT")]
        script = (f'set -uo pipefail\nRUN="{t}" ATTEMPT="{t}" LOG="{t}/verify.log" LUKS_REC="{rec}" BACKUP_LABEL=bs1-x13 FREEBSD={freebsd} disk=d\n'
                  'say() { echo "$*" | tee -a "$LOG"; }\nbackup_disk() { echo sda; }\n'
                  f'unlock_mode() {{ printf "x: y\\n  root {now}\\n  home {now}\\n  data own\\n"; }}\n'
                  + functions(BS1 / "bs1-common", "luks_rec") + counters + block + end)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.stderr, "")
        self.assertTrue((t / "RESULT").exists(), r)
        return r.returncode, r.stdout, (t / "RESULT").read_text().strip()

    def test_the_sticks_key_partition(self):
        """An XFS with the record's label on the drive's own disk (backshot1
        key-part): the system must have unlocked from it."""
        key = " ext4\nbs1-x13 ext4\nmybig512 xfs\n"
        rc, out, result = self.verify("mybig512", "drive", stick=key)
        self.assertEqual((rc, result), (0, "PASS"), out)
        self.assertIn("LUKS root was opened by the backup drive's key, not typed", out)
        for more in ("", "fstype=xfs\n"):
            self.assertEqual(self.verify("mybig512", "typed", stick=key, rec_more=more)[2], "FAIL: 2 checks")
        # The label on another file system is no key partition.
        for other in ("mybig512 ext4\n", "xmybig512 xfs\n"):
            self.assertIn("2 not applicable", self.verify("mybig512", "typed", stick=other)[1] + self.verify("mybig512", "typed", stick=other)[2])

    def test_another_drives_label(self):
        for freebsd, n in (("", 2), ("1", 3)):
            for now in ("typed", "drive"):
                with self.subTest(freebsd=freebsd, now=now):
                    rc, out, result = self.verify("mybig512", now, freebsd)
                    self.assertEqual((rc, result), (0, f"PASS ({n} not applicable, NOT checked: see n/a in verify.log)"), out)
                    self.assertEqual(out.count("  n/a   "), n)
                    self.assertIn("root was opened by the backup drive's key: the restored system looks for it on LABEL=mybig512", out)
                    self.assertIn(f"RESULT: {result}", out)
                    self.assertNotIn("  ok ", out)

    def test_another_drives_type(self):
        """An old run that mounts mybig512 as XFS, on an ext4 drive so labelled: typed is no fault, but not
        checked.  Opened by the key all the same: a pass.  As strict as ever with such an XFS here (the
        stick's key partition), on FreeBSD, and for a family that tries other types (S)."""
        xfs, ext4 = "fstype=xfs\n", "bs1-x13 ext4\n"
        rc, out, result = self.verify("bs1-x13", rec_more=xfs, stick=ext4)
        self.assertEqual((rc, result), (0, "PASS (2 not applicable, NOT checked: see n/a in verify.log)"), out)
        self.assertIn("mounts LABEL=bs1-x13 as xfs, and no such drive is here, so its passphrase was typed", out)
        self.assertEqual(self.verify("bs1-x13", "drive", rec_more=xfs, stick=ext4)[2], "PASS")
        for kw in ({"rec_more": xfs, "stick": ext4 + "bs1-x13 xfs\n"}, {"rec_more": xfs + "family=S\n", "stick": ext4},
                   {"rec_more": "fstype=ext4\n", "stick": ext4}):
            with self.subTest(kw=kw):
                self.assertEqual(self.verify("bs1-x13", **kw)[2], "FAIL: 2 checks")
        self.assertEqual(self.verify("bs1-x13", "typed", "1", "drive x", rec_more=xfs, stick=ext4)[2], "FAIL: 2 checks")

    def test_strict_otherwise(self):
        """This drive's label, a record without one, and no record."""
        for label in ("bs1-x13", "", None):
            with self.subTest(label=label):
                rc, out, result = self.verify(label)
                self.assertEqual((rc, result), (1, "FAIL: 2 checks"), out)
                rc, out, result = self.verify(label, "drive")
                self.assertEqual((rc, result), (0, "PASS"), out)
                self.assertNotIn("n/a", out)
                self.assertEqual(self.verify(label, "drive", "1")[2], "FAIL: 1 checks")
                self.assertEqual(self.verify(label, "drive", "1", "drive x")[2], "PASS")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class ZvolDevices(Tmp):
    """disk_devices and luks_devices: a pool's ZFS volumes count as its
    disk's (Ubuntu's keystore, LUKS on rpool/keystore, holding rpool's key:
    the Thinkpad on 26.10's ZFS + encryption), though lsblk shows no zvol
    under the disk."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.zvol = t / "zvol"
        (self.zvol / "rpool").mkdir(parents=True)
        (t / "dev").mkdir()
        self.zd0 = t / "dev/zd0"
        self.zd0.write_text("")
        (self.zvol / "rpool/keystore").symlink_to(self.zd0)
        (self.zvol / "rpool/keystore-part1").symlink_to(self.zd0)
        self.vdev_disk = "nvme0n1"
        exe(self.bin / "zpool", textwrap.dedent(f"""\
            #!/bin/sh
            case "$*" in
            "list -Ho name") echo rpool ;;
            "list -vHPL rpool") printf 'rpool\t476G\n\t/dev/nvme0n1p4\t470G\n' ;;
            *) exit 1 ;;
            esac
            """))
        exe(self.bin / "lsblk", textwrap.dedent(f"""\
            #!/bin/sh
            case "$*" in
            "-lnpo NAME /dev/nvme0n1") printf '/dev/nvme0n1\n/dev/nvme0n1p1\n/dev/nvme0n1p3\n/dev/mapper/dm_crypt-0\n/dev/nvme0n1p4\n' ;;
            "-snlo NAME /dev/nvme0n1p4") echo nvme0n1p4; cat "{t}/vdev-disk"; echo ;;
            "-lnpo NAME {self.zd0}") printf '{self.zd0}\n/dev/mapper/keystore-rpool\n' ;;
            *) exit 1 ;;
            esac
            """))
        (t / "vdev-disk").write_text("nvme0n1")
        exe(self.bin / "blkid", f'#!/bin/sh\nfor d; do :; done\n[ "$d" = "{self.zd0}" ] && echo crypto_LUKS\nexit 0\n')

    def call(self, expr):
        lib = functions(BS1 / "bs1-common", "zvols_on", "disk_devices", "luks_devices")
        r = subprocess.run([BASH, "-c", f'ZVOL_DIR="{self.zvol}"\n{lib}\n{expr}'], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_the_keystore_is_on_the_disk(self):
        self.assertEqual(self.call("zvols_on nvme0n1"), [str(self.zd0)])
        devs = self.call("disk_devices nvme0n1")
        self.assertEqual(devs[:5], ["/dev/nvme0n1", "/dev/nvme0n1p1", "/dev/nvme0n1p3", "/dev/mapper/dm_crypt-0", "/dev/nvme0n1p4"])
        self.assertEqual(devs[5:], [str(self.zd0), "/dev/mapper/keystore-rpool"])
        self.assertEqual(self.call("luks_devices nvme0n1"), [str(self.zd0)])

    def test_another_disks_pool_is_not(self):
        (self.t / "vdev-disk").write_text("sda")
        self.assertEqual(self.call("zvols_on nvme0n1"), [])
        self.assertEqual(self.call("luks_devices nvme0n1"), [])

    def test_no_pool_imported(self):
        exe(self.bin / "zpool", "#!/bin/sh\nexit 1\n")
        self.assertEqual(self.call("zvols_on nvme0n1"), [])
        self.assertEqual(self.call("disk_devices nvme0n1")[-1], "/dev/nvme0n1p4")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptZfsKeystore(Tmp):
    """luks_adopt and luks_off on a fake Ubuntu 26.10 with ZFS + encryption
    (the Thinkpad, 2026-11-19): the keystore, LUKS on rpool/keystore, is
    opened by Ubuntu's dracut zfs module with `systemd-cryptsetup attach` and
    no key file, so it is family S's volume HOW K: BackShot1's dracut module
    puts the drive's key in /run/cryptsetup-keys.d before that hook runs.
    Anything else about it stays attended (family A), nothing changed."""

    ZFS_HOOK = textwrap.dedent("""\
        #!/bin/sh
        _open_and_mount_luks_keystore() {
            pool="$1"
            ks="/dev/zvol/$pool/keystore"
            systemd-cryptsetup attach "keystore-${pool}" "${ks}"
        }
        case "$KEYLOCATION" in
            "file:///run/keystore/${ENCRYPTIONROOT}/"*)
                _open_and_mount_luks_keystore "${ENCRYPTIONROOT}" "${KEYLOCATION#file://}"
                ;;
        esac
        """)
    SWAP = "dm_crypt-0 PARTUUID=7d881a58 /dev/urandom cipher=aes-cbc-essiv:sha256,initramfs,plain,size=256,swap\n"

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        (t / "proc-cmdline").write_text("BOOT_IMAGE=/vmlinuz-7.3.0-10-generic root=ZFS=rpool/ROOT/ubuntu_x ro quiet splash\n")
        (t / "crypttab").write_text(self.SWAP)
        self.mods = t / "usr/lib/dracut/modules.d"
        (self.mods / "90zfs").mkdir(parents=True)
        (self.mods / "90zfs/zfs-load-key.sh").write_text(self.ZFS_HOOK)
        (t / "zvol/rpool").mkdir(parents=True)
        (t / "zvol/rpool/keystore").symlink_to("/dev/zd0")
        (t / "boot").mkdir()
        self.conf = t / "etc/dracut.conf.d/90-backshot1.conf"
        self.ours = self.mods / "99backshot1"
        self.mapping = "keystore-rpool"
        self.gen = "dracut"
        self.zfs = {"encryptionroot rpool": "rpool", "keylocation rpool": "file:///run/keystore/rpool/system.key",
                    "encryptionroot rpool/ROOT/ubuntu_x": "rpool"}
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1 $2" in
            "-nro SOURCE") echo rpool/ROOT/ubuntu_x ;;
            "-no TARGET") echo "{t}/drive" ;;
            "-no SOURCE") echo /dev/sdb1 ;;
            "-no FSTYPE") echo xfs ;;
            esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", f'#!/bin/sh\necho "$@" >>"{t}/cryptsetup-calls"\nexit 0\n')
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        # bs1-luks sleeps after the stamp its new images must be newer than: the fake one lets the
        # file clock's tick (up to 10 ms) pass, or a fake remake is as old as the stamp.
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        # The zvol's link to /dev/zd0 resolves whether that is there or not.
        exe(self.bin / "readlink", READLINK)
        # The remade image's listing: BackShot1's hooks only when its module
        # is there and the drop-in asks for it, as dracut would take them.
        rel = str(t).lstrip("/")
        # GNU cpio, with which lsinitrd reads images (with bsdcpio, macOS's
        # and OpenMandriva's, bs1-luks reads them with bsdtar instead).
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            [ "$1" = -m ] && {{ printf 'systemd\\nzfs\\n'; exit 0; }}
            echo "-rwxr-xr-x 1 root root 1 Nov 20 00:00 usr/bin/systemd-cryptsetup"
            echo "-rwxr-xr-x 1 root root 1 Nov 20 00:00 var/lib/dracut/hooks/pre-mount/90-zfs-load-key.sh"
            [ -e "{t}/no-hooks" ] && exit 0
            if [ -f "{self.ours}/module-setup.sh" ] && grep -q 'add_dracutmodules+=" backshot1 "' "{self.conf}"; then
                echo "-rwxr-xr-x 1 root root 1 Nov 20 00:00 var/lib/dracut/hooks/pre-mount/85-backshot1-keystore.sh"
                echo "-rwxr-xr-x 1 root root 1 Nov 20 00:00 var/lib/dracut/hooks/pre-mount/95-backshot1-keystore-done.sh"
                echo "-rwxr-xr-x 1 root root 1 Nov 20 00:00 {rel}/usr/local/lib/backshot1/unlock-key"
                echo "-rw-r--r-- 1 root root 1 Nov 20 00:00 {rel}/etc/backshot1/luks-unlock"
            fi
            """))

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        (self.bin / "zfs").unlink(missing_ok=True)
        cases = "".join(f'"{k}") echo "{v}" ;;\n' for k, v in self.zfs.items())
        exe(self.bin / "zfs", f'#!/bin/sh\n[ "$1 $2 $3 $4" = "get -H -o value" ] || exit 1\ncase "$5 $6" in\n{cases}*) echo - ;;\nesac\n')
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_DRACUT_CONF="{self.conf}" LK_DRACUT_MODS="{self.mods}" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            LK_SELINUX_FS="{t}/sys/fs/selinux" LK_SELINUX_CONF="{t}/etc/selinux/config"
            ZVOL_DIR="{t}/zvol"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo {self.gen}; }}
            lk_dracut_systemd() {{ true; }}
            lk_luks_volumes() {{ echo "/dev/zd0 {UUID} {self.mapping}"; }}
            lk_early() {{ false; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-7.3.0-10-generic"; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def remakes(self):
        p = self.t / "remakes"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def test_adopt_rerun_and_off(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): keystore-rpool:{UUID}:K", out)
        self.assertIn("--test-passphrase", (t / "cryptsetup-calls").read_text())
        rec = self.rec()
        self.assertIn("family=S\n", rec)
        self.assertIn(f"volumes='keystore-rpool:{UUID}:K'\n", rec)
        self.assertIn("path=/backshot1/keys/disk-passphrase\n", rec)
        self.assertIn("fstype=xfs\n", rec)
        conf = self.conf.read_text()
        self.assertIn('add_dracutmodules+=" backshot1 "', conf)
        self.assertIn('filesystems+=" xfs "', conf)
        setup = (self.ours / "module-setup.sh").read_text()
        self.assertIn("check() { return 255; }", setup)
        self.assertIn('inst_hook pre-mount 85 "$moddir/backshot1-keystore.sh"', setup)
        self.assertIn('inst_hook pre-mount 95 "$moddir/backshot1-keystore-done.sh"', setup)
        self.assertIn(f"inst_simple {t}/etc/backshot1/luks-unlock", setup)
        self.assertTrue((self.ours / "backshot1-keystore.sh").read_text().endswith(f"{t}/usr/local/lib/backshot1/unlock-key --keystore\n"))
        self.assertTrue((self.ours / "backshot1-keystore-done.sh").read_text().endswith("unlock-key --keystore-done\n"))
        self.assertEqual((t / "usr/local/lib/backshot1/unlock-key").read_text(), (BS1 / "bs1-unlock-key").read_text())
        self.assertEqual((t / "crypttab").read_text(), self.SWAP, "crypttab can't reach the keystore: left alone")
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)

        self.adopt("luks_off")
        self.assertFalse(self.ours.exists(), "--luks-off removes BackShot1's dracut module")
        self.assertFalse(self.conf.exists())
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertTrue((self.mods / "90zfs/zfs-load-key.sh").exists())
        self.assertEqual((t / "crypttab").read_text(), self.SWAP)
        self.assertEqual(self.remakes(), 2)

    def test_an_image_without_the_hooks_puts_everything_back(self):
        (self.t / "no-hooks").write_text("")
        out = self.adopt(rc=1)
        self.assertIn("has no pre-mount hook 85-backshot1-keystore.sh", out)
        self.assertIn("putting everything back", out)
        self.assertFalse(self.ours.exists())
        self.assertFalse((self.t / "etc/backshot1").exists())

    def attended(self, why):
        out = self.adopt()
        self.assertIn("luks: A: ", out)
        rec = self.rec()
        self.assertIn("family=A\n", rec)
        self.assertIn(why, rec.replace("'\\''", "'"))
        self.assertFalse(self.ours.exists())
        self.assertFalse(self.conf.exists())
        self.assertEqual(self.remakes(), 0)
        self.assertEqual((self.t / "crypttab").read_text(), self.SWAP)

    def test_zfs_module_without_ubuntus_patch(self):
        (self.mods / "90zfs/zfs-load-key.sh").write_text("#!/bin/sh\nzfs load-key \"$ENCRYPTIONROOT\"\n")
        self.attended("doesn't open it with systemd-cryptsetup attach")

    def test_no_zfs_module(self):
        shutil.rmtree(self.mods / "90zfs")
        self.attended("there's no zfs dracut module")

    def test_initramfs_tools(self):
        self.gen = "initramfs-tools"
        self.attended("only on dracut with systemd, not on initramfs-tools's initramfs)")

    def test_pool_keyed_otherwise(self):
        self.zfs["keylocation rpool"] = "prompt"
        self.attended("isn't an encryption root keyed from /run/keystore/rpool/ (keylocation prompt)")

    def test_root_not_under_the_pool(self):
        self.zfs["encryptionroot rpool/ROOT/ubuntu_x"] = "-"
        self.attended("but / (rpool/ROOT/ubuntu_x) isn't encrypted under rpool")

    def test_open_under_another_name(self):
        self.mapping = "ks"
        self.attended("ks is on a ZFS volume (/dev/zd0), but isn't open as Ubuntu's keystore-POOL")

    def test_another_zvol(self):
        (self.t / "zvol/rpool/keystore").unlink()
        (self.t / "zvol/rpool/keystore").symlink_to("/dev/zd16")
        self.attended("not on the ZFS volume rpool/keystore")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class UnlockKeyKeystore(Tmp):
    """bs1-unlock-key --keystore and --keystore-done: BackShot1's dracut
    hooks either side of Ubuntu's zfs-load-key.sh."""

    def setUp(self):
        super().setUp()
        self.root = self.t / "root"
        for d in ("etc/backshot1", "run", "dev/disk/by-label", "dev/mapper", "dev/zvol/rpool", "drive/backshot1/keys"):
            (self.root / d).mkdir(parents=True)
        (self.root / "drive/backshot1/keys/disk-passphrase").write_text("s3cret")
        (self.root / "dev/zvol/rpool/keystore").write_text("")
        exe(self.bin / "mount", f'#!/bin/sh\nfor d; do :; done\ncp -R "{self.root}/drive/." "$d/"\n')
        exe(self.bin / "umount", '#!/bin/sh\nrm -rf "$1"/*\n')
        exe(self.bin / "modprobe", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "cryptsetup", f'#!/bin/sh\necho "$@" >>"{self.t}/cryptsetup-calls"\nexit "$(cat "{self.t}/cryptsetup-rc" 2>/dev/null || echo 0)"\n')
        self.record()
        self.key = self.root / "run/cryptsetup-keys.d/keystore-rpool.key"

    def record(self, volumes=f"keystore-rpool:{UUID}:K"):
        (self.root / "etc/backshot1/luks-unlock").write_text(
            f"family=S\nlabel=mybig512\npath=/backshot1/keys/disk-passphrase\nfstype=ext4\nwait=2\nvolumes='{volumes}'\n")

    def plug(self):
        (self.root / "dev/disk/by-label/mybig512").write_text("")

    def opened(self):
        """systemd-cryptsetup opened the keystore, as 90-zfs-load-key.sh does."""
        (self.root / "dev/mapper/keystore-rpool").write_text("")

    def run_key(self, *args):
        return subprocess.run(["sh", str(BS1 / "bs1-unlock-key"), *args], capture_output=True, text=True,
                              env=self.env(BS1_UNLOCK_ROOT=str(self.root)))

    def marks(self):
        p = self.root / "run/backshot1-unlock"
        return p.read_text().splitlines() if p.exists() else []

    def test_the_drive_opens_it(self):
        self.plug()
        r = self.run_key("--keystore")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.key.read_text(), "s3cret")
        self.assertEqual(stat.S_IMODE(self.key.stat().st_mode), 0o600)
        self.assertEqual(self.marks(), [])
        self.opened()
        r = self.run_key("--keystore-done")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.marks(), ["keystore-rpool drive"])
        self.assertIn(f"--test-passphrase --key-file {self.key} {self.root}/dev/zvol/rpool/keystore", (self.t / "cryptsetup-calls").read_text())
        self.assertFalse(self.key.exists(), "the key is taken away again")
        self.assertFalse(self.key.parent.exists())

    def test_a_key_that_doesnt_fit_was_typed(self):
        self.plug()
        self.run_key("--keystore")
        self.opened()
        (self.t / "cryptsetup-rc").write_text("2")
        self.run_key("--keystore-done")
        self.assertEqual(self.marks(), ["keystore-rpool typed"])
        self.assertFalse(self.key.exists())

    def test_not_opened_was_typed(self):
        self.plug()
        self.run_key("--keystore")
        self.run_key("--keystore-done")
        self.assertEqual(self.marks(), ["keystore-rpool typed"])
        self.assertFalse(self.key.exists())

    def test_cryptsetup_that_cant_tell_is_fetched(self):
        self.plug()
        self.run_key("--keystore")
        self.opened()
        (self.t / "cryptsetup-rc").write_text("127")
        self.run_key("--keystore-done")
        self.assertEqual(self.marks(), ["keystore-rpool fetched"])

    def test_without_the_drive(self):
        r = self.run_key("--keystore")
        self.assertEqual(r.returncode, 0)
        self.assertIn("waiting up to 2 s", r.stderr)
        self.assertFalse(self.key.exists())
        self.assertEqual(self.marks(), ["keystore-rpool typed"])
        self.opened()
        self.run_key("--keystore-done")
        self.assertEqual(self.marks(), ["keystore-rpool typed"])
        self.assertFalse((self.t / "cryptsetup-calls").exists())

    def test_no_keystore_in_the_record(self):
        self.record(volumes="root:abc:S")
        self.plug()
        self.assertEqual(self.run_key("--keystore").returncode, 0)
        self.assertFalse(self.key.exists())
        self.assertEqual(self.marks(), [])


class UnlockKeyDracutDone(Tmp):
    """bs1-unlock-key --dracut-done (family R): BackShot1's pre-mount hook
    after dracut's crypt module, which read rd.luks.key itself."""

    def setUp(self):
        super().setUp()
        self.root = self.t / "root"
        for d in ("etc/backshot1", "run", "tmp", "dev/disk/by-label", "dev/disk/by-uuid", "dev/mapper", "drive/backshot1/keys"):
            (self.root / d).mkdir(parents=True)
        (self.root / "drive/backshot1/keys/disk-passphrase").write_text("s3cret")
        (self.root / f"dev/disk/by-uuid/{UUID}").write_text("")
        exe(self.bin / "mount", f'#!/bin/sh\nfor d; do :; done\ncp -R "{self.root}/drive/." "$d/"\n')
        exe(self.bin / "umount", '#!/bin/sh\nrm -rf "$1"/*\n')
        exe(self.bin / "modprobe", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", f'#!/bin/sh\necho slept >>"{self.t}/slept"\n')
        exe(self.bin / "cryptsetup", f'#!/bin/sh\necho "$@" >>"{self.t}/cryptsetup-calls"\nexit "$(cat "{self.t}/cryptsetup-rc" 2>/dev/null || echo 0)"\n')
        (self.root / "etc/backshot1/luks-unlock").write_text(
            f"family=R\nlabel=mybig512\npath=/backshot1/keys/disk-passphrase\nfstype=ext4\nwait=30\nvolumes='cryptroot:{UUID}:R'\nown='cryptdata:{OTHER}'\n")

    def found(self):
        """The drive came, and dracut's probe-keydev found the key on it."""
        (self.root / "dev/disk/by-label/mybig512").write_text("")
        (self.root / "tmp/luks.keys").write_text("*:/dev/sdb1:/backshot1/keys/disk-passphrase\n")

    def opened(self):
        (self.root / "dev/mapper/cryptroot").write_text("")

    def run_done(self):
        r = subprocess.run(["sh", str(BS1 / "bs1-unlock-key"), "--dracut-done"], capture_output=True, text=True,
                           env=self.env(BS1_UNLOCK_ROOT=str(self.root)))
        self.assertEqual(r.returncode, 0, r.stderr)
        p = self.root / "run/backshot1-unlock"
        return p.read_text().splitlines() if p.exists() else []

    def test_the_drive_opened_it(self):
        self.found()
        self.opened()
        self.assertEqual(self.run_done(), ["cryptroot drive"])
        self.assertIn(f"--test-passphrase --key-file {self.root}/run/backshot1-key.", (self.t / "cryptsetup-calls").read_text())
        self.assertIn(f" {self.root}/dev/disk/by-uuid/{UUID}\n", (self.t / "cryptsetup-calls").read_text())
        self.assertEqual([p.name for p in (self.root / "run").iterdir()], ["backshot1-unlock"], "no key left in /run")
        self.assertFalse((self.t / "slept").exists(), "the hook never waits for the drive")

    def test_no_key_found_was_typed(self):
        (self.root / "dev/disk/by-label/mybig512").write_text("")
        self.opened()
        self.assertEqual(self.run_done(), ["cryptroot typed"])
        self.assertFalse((self.t / "cryptsetup-calls").exists())

    def test_a_key_that_doesnt_fit_was_typed(self):
        self.found()
        self.opened()
        (self.t / "cryptsetup-rc").write_text("2")
        self.assertEqual(self.run_done(), ["cryptroot typed"])

    def test_cryptsetup_that_cant_tell_is_fetched(self):
        self.found()
        self.opened()
        (self.t / "cryptsetup-rc").write_text("127")
        self.assertEqual(self.run_done(), ["cryptroot fetched"])

    def test_not_open_was_typed(self):
        self.found()
        self.assertEqual(self.run_done(), ["cryptroot typed"])

    def test_own_volumes_are_not_marked(self):
        self.found()
        self.opened()
        (self.root / "dev/mapper/cryptdata").write_text("")
        self.assertEqual(self.run_done(), ["cryptroot drive"])


GENTOO_GRUB = 'GRUB_DISTRIBUTOR="Gentoo"\nGRUB_CMDLINE_LINUX="console=ttyS0,115200 rd.luks.uuid=' + UUID + '"\nGRUB_TIMEOUT=2\n'
GENTOO_DMCRYPT = ("# /etc/conf.d/dmcrypt\n\n# target=crypt-home\n# source='/dev/sda5'\n\n"
                  "target=cryptdata\nsource='UUID=" + OTHER + "'\nkey='{key}'\n")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptR(Tmp):
    """luks_adopt and luks_off on a fake gentoo-luks (gentoo-finish.md GF6a,
    GF6b): OpenRC, dracut without systemd opening / (cryptroot, its
    crypttab key field none once its own key file is out), GRUB's menu from
    /etc/default/grub, and /srv/data's LUKS2 opened by OpenRC's dmcrypt with
    a key file on /.  Family R: rd.luks.key through GRUB_CMDLINE_LINUX and
    grub-mkconfig, BackShot1's dracut module with its pre-mount hook; the
    dmcrypt volume own."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("boot/grub", "etc/default", "etc/conf.d", "etc/cryptsetup-keys.d"):
            (t / d).mkdir(parents=True)
        self.grub = t / "etc/default/grub"
        self.grub.write_text(GENTOO_GRUB)
        self.cfg = t / "boot/grub/grub.cfg"
        self.cfg.write_text("old menu\n")
        self.datakey = t / "etc/cryptsetup-keys.d/cryptdata.key"
        self.datakey.write_text("r4nd0m")
        self.dmcrypt = t / "etc/conf.d/dmcrypt"
        self.dmcrypt.write_text(GENTOO_DMCRYPT.format(key=self.datakey))
        self.tab = f"cryptroot\tUUID={UUID}\tnone\tluks,discard\n"
        (t / "crypttab").write_text(self.tab)
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz-6.18.65-gentoo-dist root=UUID=r ro console=ttyS0,115200 rd.luks.uuid={UUID}\n")
        self.mods = t / "usr/lib/dracut/modules.d"
        self.mods.mkdir(parents=True)
        self.conf = t / "etc/dracut.conf.d/90-backshot1.conf"
        self.ours = self.mods / "99backshot1"
        self.init = "openrc"
        self.vols = f"/dev/vda4 {UUID} cryptroot\n/dev/vda3 {OTHER} cryptdata"
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1 $2" in
            "-no TARGET") echo "{t}/drive" ;;
            "-no SOURCE") echo /dev/sdb1 ;;
            "-no FSTYPE") echo ext4 ;;
            esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", f'#!/bin/sh\necho "$@" >>"{t}/cryptsetup-calls"\nexit 0\n')
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        # bs1-luks sleeps after the stamp its new images must be newer than: the fake one lets the
        # file clock's tick (up to 10 ms) pass, or a fake remake is as old as the stamp.
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        # grub-mkconfig: a linux line per kernel, with /etc/default/grub's
        # GRUB_CMDLINE_LINUX (sourced, as grub-mkconfig does).
        exe(self.bin / "grub-mkconfig", textwrap.dedent(f"""\
            #!/bin/bash
            [ "$1" = -o ] || exit 2
            echo "$2" >>"{t}/mkconfigs"
            . "{self.grub}"
            [ -e "{t}/mkconfig-drops" ] && GRUB_CMDLINE_LINUX=
            {{ printf 'menuentry Gentoo {{\n\tlinux\t/vmlinuz-6.18.65-gentoo-dist root=UUID=r ro %s\n\tinitrd\t/initramfs-6.18.65-gentoo-dist.img\n}}\n' "$GRUB_CMDLINE_LINUX"
              printf 'menuentry recovery {{\n\tlinux\t/vmlinuz-6.18.65-gentoo-dist root=UUID=r ro single %s\n}}\n' "$GRUB_CMDLINE_LINUX"; }} >"$2"
            """))
        rel = str(t).lstrip("/")
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")
        # The remade image: dracut's crypt and lvm, no systemd; BackShot1's
        # hook, script and record when its module is there and asked for.
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            [ "$1" = -m ] && {{ printf 'base\ncrypt\nlvm\n'; [ -e "{t}/with-systemd" ] && echo systemd; exit 0; }}
            echo "-rwxr-xr-x 1 root root 1 Dec 13 00:00 sbin/cryptroot-ask"
            [ -e "{t}/no-hooks" ] && exit 0
            if [ -f "{self.ours}/module-setup.sh" ] && grep -q 'add_dracutmodules+=" backshot1 "' "{self.conf}"; then
                echo "-rwxr-xr-x 1 root root 1 Dec 13 00:00 var/lib/dracut/hooks/pre-mount/95-backshot1-unlock-done.sh"
                echo "-rwxr-xr-x 1 root root 1 Dec 13 00:00 {rel}/usr/local/lib/backshot1/unlock-key"
                echo "-rw-r--r-- 1 root root 1 Dec 13 00:00 {rel}/etc/backshot1/luks-unlock"
            fi
            """))

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_DRACUT_CONF="{self.conf}" LK_DRACUT_MODS="{self.mods}" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            LK_GRUB_DEFAULT="{self.grub}" LK_GRUB_CFGS="{t}/boot/grub/grub.cfg {t}/boot/grub2/grub.cfg" LK_DMCRYPT="{self.dmcrypt}"
            here="{self.here}" init={self.init} BACKUP_LABEL={self.label} INTERNAL_SERIAL=S1
            internal_disk() {{ echo vda; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo dracut; }}
            lk_dracut_systemd() {{ [ -e "{t}/with-systemd" ]; }}
            lk_luks_volumes() {{ printf '%s\\n' "{self.vols}"; }}
            lk_early() {{ [[ $1 == cryptroot ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initramfs-6.18.65-gentoo-dist.img"; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def count(self, name):
        p = self.t / name
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text().replace("'\\''", "'")

    def test_cut_off_before_the_remake(self):
        """The next adopt remakes the initramfs, though it has nothing left
        to write; so does the next --luks-off."""
        cut = "lk_remake() { exit 9; }; "
        pending = self.t / "etc/backshot1/remake-pending"
        self.adopt()
        with (self.here / "bs1-unlock-key").open("a") as f:
            f.write("# newer\n")
        self.adopt(cut + "luks_adopt", rc=9)
        n = self.count("remakes")
        out = self.adopt()
        self.assertIn("an earlier run stopped before the initramfs was remade", out)
        self.assertGreater(self.count("remakes"), n)
        self.assertFalse(pending.exists())
        n = self.count("remakes")
        self.assertIn("unchanged; the initramfs isn't remade", self.adopt())
        self.assertEqual(self.count("remakes"), n)
        self.adopt(cut + "luks_off", rc=9)
        self.assertEqual(self.count("remakes"), n)
        self.assertIn("remaking the initramfs", self.adopt("luks_off"))
        self.assertGreater(self.count("remakes"), n)
        self.assertNotIn("rd.luks.key", self.cfg.read_text())
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_adopt_rerun_and_off(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family R (initramfs: dracut): cryptroot:{UUID}:R; own: cryptdata:{OTHER}", out)
        rec = self.rec()
        self.assertIn("family=R\n", rec)
        self.assertIn(f"volumes='cryptroot:{UUID}:R'\n", rec)
        self.assertIn(f"own='cryptdata:{OTHER}'\n", rec)
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB + textwrap.dedent(f"""\
            # BackShot1 (bs1-adopt): dracut's crypt module reads the LUKS key from the
            # backup drive (rd.luks.key), trying for 30 s before it asks.
            # TESTBED ONLY; bs1-adopt --luks-off takes it out.
            GRUB_CMDLINE_LINUX="${{GRUB_CMDLINE_LINUX:+$GRUB_CMDLINE_LINUX }}rd.luks.key={KEYSPEC} rd.luks.key.tout=30"
            """))
        cfg = self.cfg.read_text()
        self.assertEqual(cfg.count(f"rd.luks.uuid={UUID} rd.luks.key={KEYSPEC} rd.luks.key.tout=30\n"), 2, cfg)
        conf = self.conf.read_text()
        self.assertIn('add_dracutmodules+=" backshot1 "', conf)
        self.assertIn('filesystems+=" ext4 "', conf)
        setup = (self.ours / "module-setup.sh").read_text()
        self.assertIn("depends() { echo crypt; return 0; }", setup)
        self.assertIn('inst_hook pre-mount 95 "$moddir/backshot1-unlock-done.sh"', setup)
        self.assertNotIn("zfs", setup)
        self.assertTrue((self.ours / "backshot1-unlock-done.sh").read_text().endswith(f"{t}/usr/local/lib/backshot1/unlock-key --dracut-done\n"))
        self.assertEqual((t / "usr/local/lib/backshot1/unlock-key").read_text(), (BS1 / "bs1-unlock-key").read_text())
        self.assertEqual((t / "crypttab").read_text(), self.tab, "dracut without systemd reads no crypttab key spec")
        self.assertEqual(self.dmcrypt.read_text(), GENTOO_DMCRYPT.format(key=self.datakey))
        self.assertEqual((self.count("remakes"), self.count("mkconfigs")), (1, 1))
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual((self.count("remakes"), self.count("mkconfigs")), (1, 1))
        # Rebooted: this boot's command line has BackShot1's key, which is no
        # key of the system's own.
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz root=UUID=r ro rd.luks.uuid={UUID} rd.luks.key={KEYSPEC} rd.luks.key.tout=30\n")
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)

        self.adopt("luks_off")
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB)
        self.assertNotIn("rd.luks.key", self.cfg.read_text(), "--luks-off writes GRUB's menu again")
        self.assertFalse(self.ours.exists())
        self.assertFalse(self.conf.exists())
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual((self.count("remakes"), self.count("mkconfigs")), (2, 2))

    def test_again_from_another_drive(self):
        # The key on this boot's command line is the former drive's, and
        # BackShot1's all the same: not "a key of its own" (family A).
        self.adopt()
        new = self.other_drive()
        (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz root=UUID=r ro rd.luks.uuid={UUID} rd.luks.key={KEYSPEC} rd.luks.key.tout=30\n")
        out = self.adopt()
        self.assertIn(f"family R (initramfs: dracut): cryptroot:{UUID}:R; own: cryptdata:{OTHER}", out)
        self.assertIn("label=bs1-a100\n", self.rec())
        for f in (self.grub, self.cfg):
            self.assertIn(f"rd.luks.key={new} ", f.read_text())
            self.assertNotIn("mybig512", f.read_text())
        self.assertEqual((self.count("remakes"), self.count("mkconfigs")), (2, 2))
        self.adopt("luks_off")
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB)

    def test_a_menu_that_lost_the_key_is_written_again(self):
        self.adopt()
        self.cfg.write_text("menuentry x {\n\tlinux\t/vmlinuz ro\n}\n")
        out = self.adopt()
        self.assertIn("writing GRUB's menu", out)
        self.assertIn(f"rd.luks.key={KEYSPEC}", self.cfg.read_text())

    def test_a_menu_without_the_key_puts_everything_back(self):
        (self.t / "mkconfig-drops").write_text("")
        out = self.adopt(rc=1)
        self.assertIn("has a linux line without rd.luks.key", out)
        self.assertIn("putting everything back", out)
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB)
        self.assertFalse(self.ours.exists())
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_an_image_without_the_hook_puts_everything_back(self):
        (self.t / "no-hooks").write_text("")
        out = self.adopt(rc=1)
        self.assertIn("has no pre-mount hook 95-backshot1-unlock-done.sh", out)
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB)
        self.assertEqual(self.count("mkconfigs"), 1, "only --luks-off's: the menu never had the key")

    def attended(self, why):
        before = self.grub.read_text() if self.grub.exists() else None
        out = self.adopt()
        self.assertIn("luks: A: ", out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn(why, self.rec())
        self.assertEqual(self.grub.read_text() if self.grub.exists() else None, before)
        self.assertFalse(self.ours.exists())
        self.assertFalse(self.conf.exists())
        self.assertEqual((self.count("remakes"), self.count("mkconfigs")), (0, 0))

    def test_under_systemd_as_before(self):
        self.init = "systemd"
        self.attended("reason='dracut without its systemd module (rd.luks.key needs the command line)'")

    def test_no_grub_defaults(self):
        self.grub.unlink()
        self.attended("dracut without its systemd module, and no ")

    def test_grub_bls(self):
        self.grub.write_text(GENTOO_GRUB + "GRUB_ENABLE_BLSCFG=true\n")
        self.attended("GRUB's BLS entries (GRUB_ENABLE_BLSCFG=true)")

    def test_no_grub_menu(self):
        self.cfg.unlink()
        self.attended("no GRUB menu")

    def test_an_rd_luks_key_of_its_own(self):
        self.grub.write_text(GENTOO_GRUB.replace("console=", "rd.luks.key=/k:/dev/sdc1 console="))
        self.attended("rd.luks.key=/k:/dev/sdc1 of its own")

    def test_dmcrypt_without_a_key_file_is_attended(self):
        self.dmcrypt.write_text(GENTOO_DMCRYPT.format(key=self.datakey).replace(f"key='{self.datakey}'\n", ""))
        self.attended("cryptdata is opened after the initramfs by OpenRC's dmcrypt, without a key file of its own on /")

    def test_dmcrypt_gpg_key_is_attended(self):
        self.dmcrypt.write_text(GENTOO_DMCRYPT.format(key=f"{self.datakey}:gpg"))
        self.attended("cryptdata is opened after the initramfs by OpenRC's dmcrypt, without a key file")

    def test_root_alone(self):
        self.vols = f"/dev/vda4 {UUID} cryptroot"
        out = self.adopt()
        self.assertIn(f"family R (initramfs: dracut): cryptroot:{UUID}:R\n", out)

    def test_runit_void(self):
        # Void: runit, no dmcrypt; the same family.
        self.init = "runit"
        self.vols = f"/dev/vda4 {UUID} cryptroot"
        out = self.adopt()
        self.assertIn(f"family R (initramfs: dracut): cryptroot:{UUID}:R", out)
        self.assertIn(f"rd.luks.key={KEYSPEC}", self.cfg.read_text())

    def test_root_with_its_own_key_file_is_own(self):
        (self.t / "crypttab").write_text(f"cryptroot\tUUID={UUID}\t/etc/cryptsetup-keys.d/cryptroot.key\tluks,discard\n")
        out = self.adopt()
        self.assertIn("luks: own: every LUKS volume unlocks with no one typing", out)
        self.assertEqual(self.grub.read_text(), GENTOO_GRUB)


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class BlsCmdline(Tmp):
    """Family B (AerynOS): the cmdline.d line, the options in force merged
    into it, and the boot entries' check."""

    def sh(self, expr, stdin=None, rc=0):
        script = (f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; LK_BLS_DIRS="{self.t}/usr {self.t}/etc"; '
                  f'LK_BLS_FILE="{self.t}/etc/90-backshot1-luks.cmdline"\n{expr}')
        r = subprocess.run([BASH, "-c", script], input=stdin, capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def eff(self, *args, uuid=UUID):
        return self.sh(f"lk_bls_eff {uuid}", "\n".join(args) + "\n").strip()

    def test_eff_none(self):
        self.assertEqual(self.eff("root=UUID=x", f"rd.luks.uuid={UUID}", "quiet"), "- -")

    def test_eff_the_last_of_each_wins(self):
        self.assertEqual(self.eff(f"rd.luks.options={UUID}=discard", f"rd.luks.options={UUID}=discard,no-read-workqueue",
                                  f"luks.key={UUID}=/k:LABEL=x"), "/k:LABEL=x discard,no-read-workqueue")

    def test_eff_a_volume_own_over_every_volume(self):
        self.assertEqual(self.eff("rd.luks.options=discard", f"rd.luks.options={OTHER}=tpm2-device=auto"), "- discard")
        self.assertEqual(self.eff(f"rd.luks.options={UUID}=x-own", "rd.luks.options=discard"), "- x-own")
        self.assertEqual(self.eff("rd.luks.key=/etc/all.key", f"rd.luks.key={OTHER}=/o.key"), "/etc/all.key -")

    def test_opts_merge(self):
        self.assertEqual(self.sh("lk_bls_opts -").strip(), "keyfile-timeout=30s")
        self.assertEqual(self.sh("lk_bls_opts discard,keyfile-timeout=10s,discard,tries=2").strip(),
                         "discard,tries=2,keyfile-timeout=30s")
        self.assertEqual(self.sh("LUKS_WAIT=5; lk_bls_opts keyfile-timeout=30s").strip(), "keyfile-timeout=5s")

    def test_text_is_the_thinkpad_trial(self):
        # The hand-written 20-luks.cmdline that unlocked the Thinkpad.
        self.assertEqual(self.sh(f"lk_bls_text '{UUID}|discard'"),
                         f"rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s")

    def test_text_two_volumes(self):
        out = self.sh(f"lk_bls_text '{UUID}|-' '{OTHER}|discard,keyfile-timeout=9s'")
        self.assertEqual(out.split(" "), [f"rd.luks.uuid={UUID}", f"rd.luks.key={UUID}={KEYSPEC}", f"rd.luks.options={UUID}=keyfile-timeout=30s",
                                          f"rd.luks.uuid={OTHER}", f"rd.luks.key={OTHER}={KEYSPEC}", f"rd.luks.options={OTHER}=discard,keyfile-timeout=30s"])

    def test_args_in_blsforme_order_without_ours(self):
        (self.t / "usr").mkdir()
        (self.t / "etc").mkdir()
        (self.t / "usr/10-aerynos.cmdline").write_text("quiet splash\n")
        (self.t / "etc/20-luks.cmdline").write_text("# a note\nrd.luks.options=discard\trw\n")
        (self.t / "etc/90-backshot1-luks.cmdline").write_text(f"rd.luks.key={UUID}=old\n")
        (self.t / "etc/notes.txt").write_text("nothing\n")
        self.assertEqual(self.sh("lk_bls_args").split(), ["quiet", "splash", "rd.luks.options=discard", "rw"])

    def entry(self, name, options):
        d = self.t / "efi/loader/entries"
        d.mkdir(parents=True, exist_ok=True)
        (d / name).write_text(f"title AerynOS\nlinux /EFI/aerynos/kernel\noptions {options}\n")

    def check(self, rc, vols=(f"{UUID}|discard",)):
        return self.sh(f'lk_bls_entries_ok "{self.t}/efi/loader/entries" ' + " ".join(f"'{v}'" for v in vols), rc=rc)

    def test_entries_ok(self):
        self.entry("a.conf", f"root=UUID=r rd.luks.uuid={UUID} rw rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s")
        self.assertIn("a.conf: ok", self.check(0))

    def test_entries_overridden_later(self):
        self.entry("a.conf", f"rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s")
        self.entry("b.conf", f"rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s rd.luks.options={UUID}=discard")
        out = self.check(1)
        self.assertIn("a.conf: ok", out)
        self.assertIn(f'b.conf gives {UUID} key and options "{KEYSPEC} discard", not', out)

    def test_entries_must_name_the_volume(self):
        self.entry("a.conf", f"rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s")
        self.assertIn(f"has no rd.luks.uuid={UUID}", self.check(1))

    def test_no_entries(self):
        self.assertIn("no boot entry", self.check(1))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptB(Tmp):
    """luks_adopt and luks_off on a fake AerynOS: moss boot sync writes an
    entry from the cmdline.d files as blsforme does, root's rd.luks.uuid
    first."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.drive = t / "drive"
        here = self.drive / "backshot1"
        (here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", here / "bs1-unlock-key")
        self.key = here / "keys/disk-passphrase"
        self.key.write_text("s3cret")
        self.key.chmod(0o644)
        for d in ("usr/lib/kernel/cmdline.d", "etc/kernel/cmdline.d", "efi/loader/entries"):
            (t / d).mkdir(parents=True)
        self.cmdline_d = t / "etc/kernel/cmdline.d"
        self.ours = self.cmdline_d / "90-backshot1-luks.cmdline"
        (t / "usr/lib/kernel/cmdline.d/10-default.cmdline").write_text("quiet\n")
        (t / "proc-cmdline").write_text(f"initrd=/x root=UUID=r rd.luks.uuid={UUID} quiet\n")
        exe(self.bin / "findmnt", f'#!/bin/sh\ncase "$2" in TARGET) echo "{self.drive}" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac\n')
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        self.moss_extra = t / "moss-extra"
        exe(self.bin / "moss", textwrap.dedent(f"""\
            #!/bin/sh
            [ "$1 $2" = "boot sync" ] || exit 2
            echo sync >>"{t}/moss-calls"
            o="root=UUID=r rd.luks.uuid={UUID} rw $(cat "{t}"/usr/lib/kernel/cmdline.d/*.cmdline "{t}"/etc/kernel/cmdline.d/*.cmdline 2>/dev/null | grep -v '^#' | tr '\\n' ' ') $(cat "{self.moss_extra}" 2>/dev/null)"
            printf 'title AerynOS\\nlinux /EFI/aerynos/kernel\\noptions %s\\n' "$o" >"{t}/efi/loader/entries/aerynos-6.17.conf"
            """))

    def adopt(self, what="luks_adopt", moss=True, rc=0):
        t = self.t
        if not moss:
            (self.bin / "moss").unlink()
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_BLS_DIRS="{t}/usr/lib/kernel/cmdline.d {t}/etc/kernel/cmdline.d" LK_BLS_FILE="{self.ours}" LK_BLS_ESP="{t}/efi" LK_CMDLINE="{t}/proc-cmdline"
            here="{self.drive}/backshot1" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo prebuilt; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p2 {UUID} luks-{UUID}"; }}
            lk_early() {{ [[ $1 == luks-{UUID} ]]; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def syncs(self):
        p = self.t / "moss-calls"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def test_adopt_rerun_and_off(self):
        installer = self.cmdline_d / "20-luks.cmdline"
        installer.write_text(f"rd.luks.options={UUID}=discard\n")
        out = self.adopt()
        self.assertIn("family B (initramfs: prebuilt)", out)
        self.assertEqual(self.ours.read_text(),
                         f"rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s\n")
        self.assertIn("aerynos-6.17.conf: ok", out)
        self.assertEqual(self.syncs(), 1)
        self.assertIn("family=B\n", self.rec())
        self.assertIn(f"volumes='luks-{UUID}:{UUID}:B'", self.rec())
        self.assertEqual(stat.S_IMODE(self.key.stat().st_mode), 0o600)
        self.assertNotIn("of its own", out)

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.syncs(), 1)

        out = self.adopt("luks_off")
        self.assertIn(f"removed {self.ours}", out)
        self.assertFalse(self.ours.exists())
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(installer.read_text(), f"rd.luks.options={UUID}=discard\n")
        self.assertEqual(self.syncs(), 2)
        self.assertNotIn("rd.luks.key", (self.t / "efi/loader/entries/aerynos-6.17.conf").read_text())

    def test_unsynced_entries_are_synced_again(self):
        self.adopt()
        (self.t / "efi/loader/entries/aerynos-6.17.conf").write_text(f"options root=UUID=r rd.luks.uuid={UUID}\n")
        out = self.adopt()
        self.assertIn("moss boot sync again", out)
        self.assertEqual(self.syncs(), 2)

    def test_hand_written_key_is_merged_and_warned_of(self):
        hand = self.cmdline_d / "20-luks.cmdline"
        hand.write_text(f"rd.luks.uuid={UUID} rd.luks.key={UUID}={KEYSPEC} rd.luks.options={UUID}=discard,keyfile-timeout=30s\n")
        out = self.adopt()
        self.assertIn(f"{hand} has an rd.luks.key= of its own", out)
        self.assertIn(f"rd.luks.options={UUID}=discard,keyfile-timeout=30s\n", self.ours.read_text())

    def test_a_key_of_its_own_is_own(self):
        (self.cmdline_d / "20-luks.cmdline").write_text(f"rd.luks.key={UUID}=/etc/keys/root.key\n")
        out = self.adopt()
        self.assertIn("own: every LUKS volume unlocks with no one typing", out)
        self.assertFalse(self.ours.exists())
        self.assertEqual(self.syncs(), 0)

    def test_an_entry_that_overrides_puts_everything_back(self):
        self.moss_extra.write_text(f"rd.luks.options={UUID}=discard\n")
        out = self.adopt(rc=1)
        self.assertIn("lacks what unlocking from the drive needs", out)
        self.assertFalse(self.ours.exists())
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(self.syncs(), 2)

    def test_without_moss_attended(self):
        out = self.adopt(moss=False)
        self.assertIn("A: the initramfs is prebuilt's; nothing else changes", out)
        self.assertFalse(self.ours.exists())


def pe(sections):
    """A minimal PE image, as systemd-stub's unified images are laid out:
    the DOS header's e_lfanew, PE\\0\\0, the COFF header, a zeroed optional
    header and the section table, each section's data 512-aligned (raw size
    padded, virtual size the data's own)."""
    opt = 240
    table = 0x40 + 24 + opt
    data_at = (table + 40 * len(sections) + 511) // 512 * 512
    head = bytearray(data_at)
    head[0:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 0x40)
    head[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", head, 0x44, 0x8664, len(sections), 0, 0, 0, opt, 0x22)
    body = bytearray()
    for i, (name, data) in enumerate(sections):
        raw = (len(data) + 511) // 512 * 512
        struct.pack_into("<8sIIII", head, table + 40 * i, name.encode(), len(data), 0x1000 * (i + 1), raw, data_at + len(body))
        body += data + b"\0" * (raw - len(data))
    return bytes(head + body)


# mkinitcpio -P on a fake root: each unified image's .cmdline from the files
# build_uki reads (the first of etc/kernel/cmdline and usr/lib/kernel/cmdline,
# then etc/cmdline.d/*.conf, # lines left out, newlines made spaces), or from
# ROOT/stale when it's there (an image that ignores the rewrite); its initrd's
# etc/crypttab, for the fake lsinitcpio, from etc/crypttab.initramfs.
MKINITCPIO = r'''#!/usr/bin/env python3
import os, re, shutil, struct, sys
ROOT = %(root)r
%(pe)s
assert sys.argv[1:] == ["-P"], sys.argv
open(os.path.join(ROOT, "mkinitcpio-calls"), "a").write("P\n")
files = [f for f in (ROOT + "/etc/kernel/cmdline", ROOT + "/usr/lib/kernel/cmdline") if os.path.isfile(f)][:1]
d = ROOT + "/etc/cmdline.d"
if os.path.isdir(d):
    files += sorted(os.path.join(d, n) for n in os.listdir(d) if n.endswith(".conf"))
if os.path.exists(ROOT + "/stale"):
    files = [ROOT + "/stale"]
lines = [l for f in files for l in open(f, encoding="utf-8").read().split("\n") if l and not l.startswith("#")]
cmdline = re.sub(r"\n+", " ", "\n".join(lines) + "\n")
for name in ("arch-linux.efi", "arch-linux-fallback.efi"):
    out = os.path.join(ROOT, "efi/EFI/Linux", name)
    with open(out, "wb") as f:
        f.write(pe([(".osrel", b"ID=arch\n"), (".cmdline", (cmdline + "\n").encode() + b"\0"), (".initrd", b"070701"), (".linux", b"MZkernel")]))
    ird = os.path.join(ROOT, "initrd", name)
    shutil.rmtree(ird, ignore_errors=True)
    os.makedirs(ird + "/etc")
    if os.path.exists(ROOT + "/etc/crypttab.initramfs"):
        shutil.copy(ROOT + "/etc/crypttab.initramfs", ird + "/etc/crypttab")
'''


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class UkiCmdline(Tmp):
    """Family S on mkinitcpio's unified images: the files the command line
    is baked from, taking the rd.luks arguments out of them, their crypttab
    lines, the boot loader's own, and reading an image's .cmdline."""

    def sh(self, expr, stdin=None, rc=0):
        t = self.t
        script = (f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; LUKS_ORIG="{t}/orig"; LK_CMDLINE="{t}/proc-cmdline"; '
                  f'LK_UKI_PRESETS="{t}/etc/mkinitcpio.d"; LK_UKI_FILES="{t}/etc/kernel/cmdline {t}/usr/lib/kernel/cmdline"; '
                  f'LK_UKI_DROPIN="{t}/etc/cmdline.d"\n{expr}')
        r = subprocess.run([BASH, "-c", script], input=stdin, capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout

    def file(self, rel, text):
        p = self.t / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        return p

    def drop(self, text):
        f = self.file("in", text)
        self.sh(f'lk_uki_newfile "{f}" "{self.t}/out"')
        return (self.t / "out").read_text()

    def test_drop_the_thinkpad_line(self):
        self.assertEqual(self.drop(f"rd.luks.name={UUID}=root rd.luks.options={UUID}=discard root=/dev/mapper/root "
                                   "rootflags=subvol=/@,compress=zstd:3 rw quiet\n"),
                         "root=/dev/mapper/root rootflags=subvol=/@,compress=zstd:3 rw quiet\n")

    def test_drop_keeps_the_rest_byte_for_byte(self):
        self.assertEqual(self.drop(f"# rd.luks.options={UUID}=discard, a note\n  quiet\t rd.luks.uuid={UUID}  rw  \n"
                                   f"rd.luks.options=discard\nsplash rd.luks.key=/k luks.options=x\n"),
                         f"# rd.luks.options={UUID}=discard, a note\n  quiet  rw  \n\nsplash\n")
        self.assertEqual(self.drop(f"root=/dev/mapper/root rd.luks.options={UUID}=discard"), "root=/dev/mapper/root")
        self.assertEqual(self.drop("rd.luksfoo=1 xrd.luks.uuid=2 rw\n"), "rd.luksfoo=1 xrd.luks.uuid=2 rw\n")

    @unittest.skipUnless(GNU_FIND, NO_GNU_FIND)
    def test_files_in_mkinitcpio_order(self):
        self.assertEqual(self.sh("lk_uki_files"), "")
        self.file("usr/lib/kernel/cmdline", "quiet\n")
        self.assertEqual(self.sh("lk_uki_files"), f"{self.t}/usr/lib/kernel/cmdline\n")
        self.file("etc/kernel/cmdline", "root=x\n")
        self.file("etc/cmdline.d/10-b.conf", "b\n")
        self.file("etc/cmdline.d/9-a.conf", "# note\na\n")
        self.file("etc/cmdline.d/notes.txt", "c\n")
        files = self.sh("lk_uki_files").split()
        self.assertEqual(files, [f"{self.t}/etc/kernel/cmdline", f"{self.t}/etc/cmdline.d/9-a.conf", f"{self.t}/etc/cmdline.d/10-b.conf"])
        self.assertEqual(self.sh("lk_uki_text " + " ".join(files)).split(), ["root=x", "a", "b"])

    def test_presets(self):
        self.assertEqual(self.sh("lk_uki_presets").strip(), "no no")
        p = self.file("etc/mkinitcpio.d/linux.preset", "ALL_kver=/boot/vmlinuz-linux\nPRESETS=('default' 'fallback')\n"
                      "default_image=/boot/initramfs-linux.img\nfallback_image=/boot/initramfs-linux-fallback.img\nfallback_options=\"-S autodetect\"\n")
        self.assertEqual(self.sh("lk_uki_presets").strip(), "no no")
        p.write_text("PRESETS=('default' 'fallback')\ndefault_uki=/efi/EFI/Linux/arch-linux.efi\n"
                     "fallback_uki=/efi/EFI/Linux/arch-linux-fallback.efi\nfallback_options=\"-S autodetect\"\n")
        self.assertEqual(self.sh("lk_uki_presets").strip(), "yes no")
        for own in ('ALL_cmdline=/etc/kernel/other\n', 'fallback_cmdline=/etc/kernel/other\n',
                    'fallback_options=(-S autodetect --cmdline /etc/kernel/other)\n', 'default_options="--no-cmdline"\n'):
            with self.subTest(own):
                p.write_text("PRESETS=('default' 'fallback')\ndefault_uki=/efi/a.efi\nfallback_uki=/efi/b.efi\n" + own)
                self.assertEqual(self.sh("lk_uki_presets").strip(), "yes yes")

    def map(self, args, vols=(f"root:{UUID}",), ini_text=None):
        ini = self.t / "crypttab.initramfs"
        if ini_text is not None:
            ini.write_text(ini_text)
        out = self.sh(f'lk_uki_map "{ini}" ' + " ".join(vols), "\n".join(args) + "\n")
        return sorted(out.splitlines())

    def test_map_the_thinkpad_line(self):
        self.assertEqual(self.map([f"rd.luks.name={UUID}=root", f"rd.luks.options={UUID}=discard"]), [f"vol root {UUID} discard"])

    def test_map_uuid_and_luks_prefix(self):
        self.assertEqual(self.map([f"rd.luks.uuid=luks-{UUID}"], vols=(f"luks-{UUID}:{UUID}",)), [f"vol luks-{UUID} {UUID} -"])
        self.assertEqual(self.map([f"luks.uuid={UUID}", f"luks.options={UUID}=discard,keyfile-timeout=5s"]),
                         [f"vol root {UUID} discard,keyfile-timeout=5s"])

    def test_map_options_for_every_volume(self):
        # Only to a volume crypttab doesn't list (systemd-cryptsetup-generator).
        self.assertEqual(self.map([f"rd.luks.uuid={UUID}", "rd.luks.options=discard"]), [f"vol root {UUID} discard"])
        self.assertEqual(self.map([f"rd.luks.uuid={UUID}", "rd.luks.options=discard"], ini_text=f"root UUID={UUID} none luks\n"),
                         [f"vol root {UUID} -"])
        self.assertEqual(self.map([f"rd.luks.uuid={UUID}", "rd.luks.options=discard", f"rd.luks.options={UUID}="]), [f"vol root {UUID} ,"])

    def test_map_two_volumes(self):
        self.assertEqual(self.map([f"rd.luks.name={UUID}=root", f"rd.luks.name={OTHER}=swap", f"rd.luks.options={OTHER}=discard"],
                                  vols=(f"root:{UUID}", f"swap:{OTHER}")),
                         [f"vol root {UUID} -", f"vol swap {OTHER} discard"])

    def test_map_refusals(self):
        for args, why in [
            ([f"rd.luks.name={UUID}=root", f"rd.luks.options={UUID}=tpm2-device=auto"], "a token opens it"),
            ([f"rd.luks.name={UUID}=root", f"rd.luks.options={UUID}=discard,fido2-device=auto"], "a token opens it"),
            ([f"rd.luks.name={UUID}=root", f"rd.luks.options={UUID}=pkcs11-uri=auto"], "a token opens it"),
            ([f"rd.luks.name={UUID}=root", f"rd.luks.key={UUID}=/etc/keys/root.key"], "a key of its own"),
            ([f"rd.luks.name={UUID}=root", "rd.luks.key=/etc/all.key"], "a key of its own"),
            ([f"rd.luks.name={OTHER}=root"], f"{OTHER} isn't a LUKS volume here"),
            ([f"rd.luks.name={UUID}=cryptroot"], "open as root, not cryptroot"),
            ([f"rd.luks.options={OTHER}=discard"], f"{OTHER} isn't a LUKS volume here"),
            ([f"rd.luks.name={UUID}=root", "rd.luks.crypttab=no"], "only rd.luks.name"),
            ([f"rd.luks.name={UUID}=root", f"rd.luks.data={UUID}=/dev/sdb1"], "only rd.luks.name"),
            (["luks=no"], "only rd.luks.name"),
        ]:
            with self.subTest(args):
                out = self.map(args)
                self.assertTrue(any(l.startswith("bad ") and why in l for l in out), out)

    def test_map_a_line_the_command_line_leaves_out(self):
        out = self.map([f"rd.luks.name={UUID}=root"], ini_text=f"root UUID={UUID} none\nhome UUID={OTHER} none\n")
        self.assertTrue(any("home isn't named on the command line" in l for l in out), out)
        out = self.map([f"rd.luks.name={UUID}=root"], ini_text=f"cryptroot UUID={UUID} none\n")
        self.assertTrue(any(f"has {UUID} as cryptroot, but it's open as root" in l for l in out), out)

    def test_stray_is_the_boot_loader(self):
        k = self.file("etc/kernel/cmdline", "root=/dev/mapper/root rw\n")
        self.file("proc-cmdline", f"rd.luks.name={UUID}=root rd.luks.options={UUID}=discard root=/dev/mapper/root rw\n")
        self.assertEqual(self.sh(f'lk_uki_stray "{k}"').strip(), f"rd.luks.name={UUID}=root rd.luks.options={UUID}=discard")
        # adopt's copy of the file as it was: the arguments are only waiting for the next boot.
        self.file(f"orig/{str(k).replace('/', '%')}", f"rd.luks.name={UUID}=root\nrd.luks.options={UUID}=discard root=/dev/mapper/root rw\n")
        self.assertEqual(self.sh(f'lk_uki_stray "{k}"').strip(), "")

    def test_pe_section(self):
        img = self.t / "arch-linux.efi"
        img.write_bytes(pe([(".osrel", b"ID=arch\n"), (".cmdline", b"root=/dev/mapper/root rw quiet\n\0"), (".linux", b"MZ" + b"k" * 3000)]))
        self.assertEqual(self.sh(f'lk_pe_section "{img}" .cmdline'), "root=/dev/mapper/root rw quiet\n")
        self.assertEqual(self.sh(f'lk_pe_section "{img}" .osrel'), "ID=arch\n")
        self.sh(f'lk_pe_section "{img}" .initrd', rc=1)
        (self.t / "not-pe").write_bytes(b"\x7fELF" + b"\0" * 200)
        self.sh(f'lk_pe_section "{self.t}/not-pe" .cmdline', rc=1)

    @unittest.skipUnless(shutil.which("objcopy"), "no objcopy")
    def test_pe_section_as_objcopy_reads_it(self):
        """systemd-boot's stub, where the host has one, read both ways."""
        stubs = [p for p in Path("/usr/lib/systemd/boot/efi").glob("linux*.efi.stub")] if Path("/usr/lib/systemd/boot/efi").is_dir() else []
        if not stubs:
            self.skipTest("no systemd-boot stub here")
        out = self.t / "sdmagic"
        subprocess.run(["objcopy", "-O", "binary", "--only-section=.sdmagic", str(stubs[0]), str(out)], check=True)
        self.assertEqual(self.sh(f'lk_pe_section "{stubs[0]}" .sdmagic'), out.read_bytes().replace(b"\0", b"").decode())


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptUki(Tmp):
    """luks_adopt and luks_off on a fake Arch: sd-encrypt, mkinitcpio presets
    building unified images, systemd-boot, the command line in
    /etc/kernel/cmdline: the Thinkpad's, 2026-11-18."""

    LINE = (f"rd.luks.name={UUID}=root rd.luks.options={UUID}=discard root=/dev/mapper/root "
            "rootflags=subvol=/@,compress=zstd:3 rw quiet\n")

    def setUp(self):
        super().setUp()
        t = self.t
        self.drive = t / "drive"
        here = self.drive / "backshot1"
        (here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", here / "bs1-unlock-key")
        (here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("etc/kernel", "etc/mkinitcpio.d", "etc/mkinitcpio.conf.d", "efi/EFI/Linux", "efivars"):
            (t / d).mkdir(parents=True)
        self.cmdline = t / "etc/kernel/cmdline"
        self.cmdline.write_text(self.LINE)
        self.ini = t / "etc/crypttab.initramfs"
        self.preset = t / "etc/mkinitcpio.d/linux.preset"
        self.preset.write_text(textwrap.dedent(f"""\
            # mkinitcpio preset file for the 'linux' package
            ALL_kver="/boot/vmlinuz-linux"
            PRESETS=('default' 'fallback')
            default_uki="{t}/efi/EFI/Linux/arch-linux.efi"
            fallback_uki="{t}/efi/EFI/Linux/arch-linux-fallback.efi"
            fallback_options="-S autodetect"
            """))
        # systemd-stub's cmdline is the image's .cmdline, as it booted.
        self.boot()
        self.stub = t / "efivars/StubInfo-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"
        self.stub.write_bytes(b"\x06\0\0\0s\0d\0")
        src = Path(__file__).read_text()
        pe_src = re.search(r"^def pe\(sections\):\n.*?\n    return bytes\(head \+ body\)\n", src, re.M | re.S).group(0)
        exe(self.bin / "mkinitcpio", MKINITCPIO % {"root": str(t), "pe": pe_src})
        exe(self.bin / "lsinitcpio", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$1" = -x ]; then cp -R "{t}/initrd/$(basename "$2")/." .; exit 0; fi
            [ -d "{t}/initrd/$(basename "$1")" ] || exit 1
            echo etc/crypttab
            echo usr/lib/modules/6.17.8-arch1-1/kernel/drivers/usb/storage/usb-storage.ko.zst
            """))
        exe(self.bin / "findmnt", f'#!/bin/sh\ncase "$2" in TARGET) echo "{self.drive}" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac\n')
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        self.vols = f"/dev/nvme0n1p2 {UUID} root"
        self.early = "root"

    def boot(self):
        """A reboot: the running command line is the default image's (the
        file's before the first remake)."""
        img = self.t / "efi/EFI/Linux/arch-linux.efi"
        if img.exists():
            line = self.cmdline_of(img)
        else:
            line = " ".join(self.cmdline.read_text().split()) if self.cmdline.exists() else self.LINE.strip()
        (self.t / "proc-cmdline").write_text(line + "\n")

    def cmdline_of(self, img):
        data = img.read_bytes()
        i = data.index(b".cmdline")
        size, _, _, ptr = struct.unpack_from("<IIII", data, i + 8)
        return data[ptr:ptr + size].rstrip(b"\0").decode().strip()

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        # As bs1-adopt runs it: bs1-common's set -uo pipefail.
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/etc/crypttab" LK_CRYPTTAB_INI="{self.ini}" LK_MKI_CONF_D="{t}/etc/mkinitcpio.conf.d"
            LK_IMG_DIRS="{t}/efi" LK_UKI_PRESETS="{t}/etc/mkinitcpio.d" LK_UKI_FILES="{self.cmdline} {t}/usr/lib/kernel/cmdline"
            LK_UKI_DROPIN="{t}/etc/cmdline.d" LK_STUB_INFO="{self.stub}"
            here="{self.drive}/backshot1" init=systemd BACKUP_LABEL={self.label} INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo mkinitcpio; }}
            lk_mkinitcpio_conf() {{ echo "HOOKS base systemd autodetect microcode modconf kms keyboard sd-vconsole block sd-encrypt filesystems fsck"; echo "FILES "; }}
            lk_luks_volumes() {{ printf '%s\\n' "{self.vols}"; }}
            lk_early() {{ [[ " {self.early} " == *" $1 "* ]]; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def remakes(self):
        p = self.t / "mkinitcpio-calls"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def uki(self, name="arch-linux.efi"):
        return self.cmdline_of(self.t / "efi/EFI/Linux" / name)

    def test_the_thinkpad_adopt_rerun_reboot_and_off(self):
        out = self.adopt()
        self.assertIn("family S (initramfs: mkinitcpio)", out)
        self.assertEqual(self.ini.read_text(), f"root\tUUID={UUID}\t{KEYSPEC}\tdiscard,keyfile-timeout=30s\n")
        self.assertEqual(stat.S_IMODE(self.ini.stat().st_mode), 0o600)
        self.assertEqual(self.cmdline.read_text(), "root=/dev/mapper/root rootflags=subvol=/@,compress=zstd:3 rw quiet\n")
        self.assertEqual(self.remakes(), 1)
        for img in ("arch-linux.efi", "arch-linux-fallback.efi"):
            self.assertEqual(self.uki(img), "root=/dev/mapper/root rootflags=subvol=/@,compress=zstd:3 rw quiet")
            self.assertIn(f"{img}: ok", out)
        self.assertIn(f"volumes='root:{UUID}:S'", self.rec())
        self.assertIn(f"wrote {self.cmdline}", out)
        self.assertEqual((self.t / "etc/backshot1/orig" / str(self.cmdline).replace("/", "%")).read_text(), self.LINE)
        self.assertIn(str(self.ini), (self.t / "etc/backshot1/made").read_text())

        # Before the reboot /proc/cmdline still has the arguments: the same S, nothing remade.
        out = self.adopt()
        self.assertIn("family S", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)

        self.boot()
        self.assertNotIn("rd.luks", (self.t / "proc-cmdline").read_text())
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)

        out = self.adopt("luks_off")
        self.assertIn(f"put back {self.cmdline}", out)
        self.assertEqual(self.cmdline.read_text(), self.LINE)
        self.assertFalse(self.ini.exists())
        self.assertFalse((self.t / "etc/mkinitcpio.conf.d/zz-backshot1.conf").exists())
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)
        self.assertEqual(self.uki(), self.LINE.strip())

    def test_again_from_another_drive(self):
        self.adopt()
        self.boot()
        new = self.other_drive()
        out = self.adopt()
        self.assertIn(f"family S (initramfs: mkinitcpio): root:{UUID}:S", out)
        self.assertEqual(self.ini.read_text(), f"root\tUUID={UUID}\t{new}\tdiscard,keyfile-timeout=30s\n")
        self.assertEqual(self.remakes(), 2)
        self.adopt("luks_off")
        self.assertFalse(self.ini.exists())
        self.assertEqual(self.cmdline.read_text(), self.LINE)

    def test_an_existing_crypttab_initramfs_line(self):
        # The command line's options were in force, not the line's; its
        # key-file options go with the drive's key.
        before = f"# <name> <device> <password> <options>\nroot\tUUID={UUID}\tnone\tluks,keyfile-size=512,keyfile-offset=8\n"
        self.ini.write_text(before)
        self.cmdline.write_text(f"rd.luks.uuid={UUID} rd.luks.options={UUID}=discard,no-read-workqueue root=/dev/mapper/root rw\n")
        self.boot()
        self.adopt()
        self.assertEqual(self.ini.read_text(), f"# <name> <device> <password> <options>\nroot\tUUID={UUID}\t{KEYSPEC}\tdiscard,no-read-workqueue,keyfile-timeout=30s\n")
        self.assertEqual(self.cmdline.read_text(), "root=/dev/mapper/root rw\n")
        self.adopt("luks_off")
        self.assertEqual(self.ini.read_text(), before)
        self.assertEqual(self.cmdline.read_text(), f"rd.luks.uuid={UUID} rd.luks.options={UUID}=discard,no-read-workqueue root=/dev/mapper/root rw\n")

    @unittest.skipUnless(GNU_FIND, NO_GNU_FIND)
    def test_a_cmdline_d_file(self):
        self.cmdline.write_text("root=/dev/mapper/root rw quiet\n")
        conf = self.t / "etc/cmdline.d/20-luks.conf"
        conf.parent.mkdir()
        conf.write_text(f"# the installer's\nrd.luks.name={UUID}=root\nrd.luks.options={UUID}=discard\n")
        self.boot()
        out = self.adopt()
        self.assertIn(f"wrote {conf}", out)
        self.assertEqual(conf.read_text(), "# the installer's\n\n\n")
        self.assertEqual(self.cmdline.read_text(), "root=/dev/mapper/root rw quiet\n")
        self.assertEqual(self.uki(), "root=/dev/mapper/root rw quiet")
        self.adopt("luks_off")
        self.assertEqual(conf.read_text(), f"# the installer's\nrd.luks.name={UUID}=root\nrd.luks.options={UUID}=discard\n")

    def test_adopt_with_no_reboot_since_the_hand_made_state(self):
        # The Thinkpad now: the arguments are back in the file, the running
        # command line (from images made without them) has none.
        (self.t / "proc-cmdline").write_text("root=/dev/mapper/root rootflags=subvol=/@,compress=zstd:3 rw quiet\n")
        out = self.adopt()
        self.assertIn("family S", out)
        self.assertEqual(self.uki(), "root=/dev/mapper/root rootflags=subvol=/@,compress=zstd:3 rw quiet")

    def test_an_image_that_still_overrides_puts_everything_back(self):
        (self.t / "stale").write_text(self.LINE)
        out = self.adopt(rc=1)
        self.assertIn(f"rd.luks.options={UUID}=discard, which overrides crypttab", out)
        self.assertIn("putting everything back", out)
        self.assertEqual(self.cmdline.read_text(), self.LINE)
        self.assertFalse(self.ini.exists())
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_the_boot_loader_adds_them(self):
        self.cmdline.write_text("root=/dev/mapper/root rw\n")
        (self.t / "proc-cmdline").write_text(f"rd.luks.name={UUID}=root rd.luks.options={UUID}=discard root=/dev/mapper/root rw\n")
        out = self.adopt()
        self.assertIn("the boot loader adds", out)
        self.assertIn("family=A\n", self.rec())
        self.assertEqual(self.cmdline.read_text(), "root=/dev/mapper/root rw\n")
        self.assertEqual(self.remakes(), 0)

    def test_refusals_stay_attended(self):
        cases = [
            ("tpm2", lambda: self.cmdline.write_text(f"rd.luks.name={UUID}=root rd.luks.options={UUID}=tpm2-device=auto root=/dev/mapper/root\n"), "a token opens it"),
            ("key", lambda: self.cmdline.write_text(f"rd.luks.name={UUID}=root rd.luks.key={UUID}=/etc/cryptsetup-keys.d/root.key root=/dev/mapper/root\n"), "a key of its own"),
            ("unknown", lambda: self.cmdline.write_text(f"rd.luks.name={OTHER}=root rd.luks.options={OTHER}=discard root=/dev/mapper/root\n"), "isn't a LUKS volume here"),
            ("usr-lib", lambda: (self.cmdline.unlink(), (self.t / "usr/lib/kernel").mkdir(parents=True), (self.t / "usr/lib/kernel/cmdline").write_text(self.LINE)), "doesn't rewrite"),
            ("no-stub", lambda: self.stub.unlink(), "didn't come through a unified kernel image"),
            ("preset", lambda: self.preset.write_text(self.preset.read_text() + "ALL_cmdline=/etc/kernel/cmdline-arch\n"), "a command line of its own"),
            ("no-uki", lambda: self.preset.write_text("PRESETS=('default')\ndefault_image=/boot/initramfs-linux.img\n"), "the boot loader's entry or GRUB's"),
        ]
        for name, setup, why in cases:
            with self.subTest(name):
                self.tearDown_case()
                setup()
                self.boot()
                out = self.adopt()
                self.assertIn(why, out)
                self.assertIn("family=A\n", self.rec())
                self.assertFalse(self.ini.exists())
                self.assertEqual(self.remakes(), 0)
                self.assertFalse((self.t / "etc/mkinitcpio.conf.d/zz-backshot1.conf").exists())

    def tearDown_case(self):
        """Each subTest from the Thinkpad's state, nothing adopted."""
        shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
        shutil.rmtree(self.t / "usr", ignore_errors=True)
        self.cmdline.write_text(self.LINE)
        self.stub.write_bytes(b"\x06\0\0\0s\0d\0")
        self.preset.write_text(textwrap.dedent(f"""\
            PRESETS=('default' 'fallback')
            default_uki="{self.t}/efi/EFI/Linux/arch-linux.efi"
            fallback_uki="{self.t}/efi/EFI/Linux/arch-linux-fallback.efi"
            fallback_options="-S autodetect"
            """))

    def test_no_override_is_plain_s(self):
        # rd.luks.uuid alone (as gentoo-systemd's): the line's device made UUID=, the file as it is.
        self.cmdline.write_text(f"rd.luks.uuid={UUID} root=/dev/mapper/root rw\n")
        self.boot()
        self.adopt()
        self.assertEqual(self.ini.read_text(), f"root\tUUID={UUID}\t{KEYSPEC}\tkeyfile-timeout=30s\n")
        self.assertEqual(self.cmdline.read_text(), f"rd.luks.uuid={UUID} root=/dev/mapper/root rw\n")
        self.assertFalse((self.t / "etc/backshot1/orig").exists() and any((self.t / "etc/backshot1/orig").iterdir()))


CORPUS = TESTS.parent.parent.parent / "holt" / "tests" / "corpus"


class LayoutKeys(Tmp):
    """layout_keys: load's --key-file values from a layout dump, over the
    corpus's live dumps and edits of them.  Any bash runs it (a python3
    heredoc)."""

    def keys(self, layout):
        if isinstance(layout, dict):
            path = self.t / "layout.json"
            path.write_text(json.dumps(layout))
        else:
            path = CORPUS / layout / "src.json"
        lib = functions(BS1 / "bs1-common", "layout_keys")
        r = subprocess.run([BASH or "bash", "-c", f'{lib}\nlayout_keys "$1" FILE', "x", str(path)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def geli(self):
        """The freebsd15-geli dump and its provider's partition (vtbd0p3)."""
        d = json.loads((CORPUS / "freebsd15-geli" / "src.json").read_text())
        p3 = next(p for p in d["storage"]["disks"][0]["partitions"] if p["name"] == "vtbd0p3")
        return d, p3

    def test_geli_corpus_names_the_partition(self):
        self.assertEqual(self.keys("freebsd15-geli"), ["vtbd0p3=FILE"])

    def test_geli_onetime_is_skipped(self):
        d, p3 = self.geli()
        p3["geli"]["onetime"] = True
        self.assertEqual(self.keys(d), [])

    def test_geli_keyfile_only_is_skipped(self):
        d, p3 = self.geli()
        p3["geli"].update(keyed_by="keyfile", keyfiles=["/boot/keys/root.key"])
        self.assertEqual(self.keys(d), [])

    def test_geli_keyfile_and_passphrase_is_listed(self):
        d, p3 = self.geli()
        p3["geli"].update(keyed_by="both", keyfiles=["/boot/keys/root.key"])
        self.assertEqual(self.keys(d), ["vtbd0p3=FILE"])

    def test_geli_slot_1_adds_no_line(self):
        d, p3 = self.geli()
        p3["geli"]["keys"] = [0, 1]
        self.assertEqual(self.keys(d), ["vtbd0p3=FILE"])

    def test_geli_content_without_a_record_is_listed(self):
        d, p3 = self.geli()
        del p3["geli"]
        self.assertEqual(p3["content"]["type"], "geli")
        self.assertEqual(self.keys(d), ["vtbd0p3=FILE"])

    def test_geli_whole_disk_is_listed(self):
        d, p3 = self.geli()
        rec = dict(p3["geli"], provider="vtbd1.eli")
        d["storage"]["disks"].append({"name": "vtbd1", "content": dict(p3["content"]), "geli": rec, "partitions": []})
        self.assertEqual(self.keys(d), ["vtbd0p3=FILE", "vtbd1=FILE"])

    def test_luks_corpus_unchanged(self):
        for name, want in [("ubuntu26-luks", "dm_crypt-0"), ("pikaos4-luks", "crypt_root"), ("chimera-uefi", "cryptroot"),
                           ("debian13-stack", "md1_crypt"), ("gentoo-systemd", "cryptroot"), ("omarchy", "root"),
                           ("elementary8-luks", "cryptdata")]:
            with self.subTest(name):
                self.assertEqual(self.keys(name), [f"{want}=FILE"])

    def test_zfs_encryption_corpus_unchanged(self):
        # rpool's key is raw (from the LUKS keystore): only the keystore asks.
        self.assertEqual(self.keys("ubuntu26-zfsmirror"), ["keystore-rpool=FILE"])

    def test_zfs_keystore_and_plain_swap_corpus(self):
        # The Thinkpad's 26.10 ZFS + encryption: the keystore asks, the
        # plain swap (its crypttab name redacted to label-1) doesn't.
        self.assertEqual(self.keys("bs1-ubuntu2610-zfsenc"), ["keystore-rpool=FILE"])

    def test_plain_random_key_swap_is_not_listed(self):
        # Ubuntu 26.10's ZFS + encryption: dm_crypt-0, plain dm-crypt swap
        # keyed from /dev/urandom at every boot, beside the keystore.
        d = json.loads((CORPUS / "ubuntu26-zfsmirror" / "src.json").read_text())
        s = d["storage"]
        tab = {"name": "dm_crypt-0", "device": "PARTUUID=7d881a58-39a3-4e53-8607-0f698dc7ae88", "key_file": "/dev/urandom",
               "options": ["cipher=aes-cbc-essiv:sha256", "initramfs", "plain", "size=256", "swap"], "resolves_to": "vda3"}
        s["crypttab"] = [tab]
        s["dm_devices"].append({"name": "dm-9", "slaves": ["vda3"], "content": {"type": "swap"},
                                "dm": {"dm_name": "dm_crypt-0", "dm_uuid": "CRYPT-PLAIN-dm_crypt-0", "target": "crypt", "crypt_type": "PLAIN"}})
        self.assertEqual(self.keys(d), ["keystore-rpool=FILE"])
        tab["key_file"] = "/etc/keys/swap.key"
        self.assertEqual(self.keys(d), ["dm_crypt-0=FILE", "keystore-rpool=FILE"])

    def test_zfs_passphrase_root_is_listed(self):
        d = json.loads((CORPUS / "ubuntu26-zfsmirror" / "src.json").read_text())
        for ds in d["storage"]["zfs"]["tools"]["datasets"]:
            if ds["name"] == "rpool":
                ds.update(keyformat="passphrase", keylocation="prompt")
            elif ds.get("encryptionroot") == "rpool":
                ds["keyformat"] = "passphrase"
        self.assertEqual(self.keys(d), ["keystore-rpool=FILE", "rpool=FILE"])


# Family Z: ZFSBootMenu's hooks for ZFS native encryption (bs1-luks).

FAKE_ZFS = r'''#!/bin/sh
# zfs get -H -o value PROP DS (T/zfs/DS/PROP); zfs load-key [-n] -L
# file://F ROOT (it opens when F holds T/want); zfs list -H -o COLUMNS ...
# (T/zfs-list-COLUMNS).
T=%(t)r
echo "$*" >>"$T/zfs-calls"
case $1 in
get)
    for a; do last=$a; done
    prop=$5
    f="$T/zfs/$last/$prop"
    [ -f "$f" ] && { cat "$f"; exit 0; }
    case $prop in keystatus) echo unavailable ;; *) echo - ;; esac
    ;;
load-key)
    for a; do last=$a; done
    for a; do case $a in file://*) key=${a#file://} ;; esac; done
    cmp -s "$key" "$T/want"
    ;;
list) cat "$T/zfs-list-$4" 2>/dev/null ;;
*) exit 1 ;;
esac
'''


@unittest.skipUnless(shutil.which("sh"), "no sh")
class UnlockKeyZfs(Tmp):
    """bs1-unlock-key --zfs (ZFSBootMenu's load-key.d hook): the drive's key
    loaded with zfs load-key -L file://, else ZFSBootMenu asks; never fails."""

    def setUp(self):
        super().setUp()
        t, self.root = self.t, self.t / "root"
        for d in ("etc/backshot1", "run", "dev/disk/by-label", "drive/backshot1/keys"):
            (self.root / d).mkdir(parents=True)
        (self.root / "drive/backshot1/keys/disk-passphrase").write_text("s3cret")
        (t / "want").write_text("s3cret")
        (t / "zfs").mkdir()
        exe(self.bin / "zfs", FAKE_ZFS % {"t": str(t)})
        exe(self.bin / "mount", f'#!/bin/sh\necho "$@" >>"{t}/mounts"\nfor d; do :; done\ncp -R "{self.root}/drive/." "$d/"\n')
        exe(self.bin / "umount", '#!/bin/sh\nrm -rf "$1"/*\n')
        exe(self.bin / "modprobe", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "blkid", "#!/bin/sh\nexit 2\n")
        exe(self.bin / "sleep", f'#!/bin/sh\necho slept >>"{t}/sleeps"\n')
        (self.root / "etc/backshot1/luks-unlock").write_text(
            "family=Z\ngenerator=zfsbootmenu\nlabel=mybig512\npath=/backshot1/keys/disk-passphrase\nfstype=xfs\nwait=2\nvolumes='zroot:123:Z'\n")

    def plug(self):
        (self.root / "dev/disk/by-label/mybig512").write_text("")

    def run_key(self, *args, cmd=None, **env):
        cmd = cmd or ["sh", str(BS1 / "bs1-unlock-key")]
        return subprocess.run([*cmd, *args], capture_output=True, text=True, env=self.env(BS1_UNLOCK_ROOT=str(self.root), **env))

    def marks(self):
        p = self.root / "run/backshot1-unlock"
        return p.read_text().splitlines() if p.exists() else []

    def calls(self):
        p = self.t / "zfs-calls"
        return p.read_text().splitlines() if p.exists() else []

    def test_loads_the_drive_key(self):
        self.plug()
        r = self.run_key("--zfs", "zroot")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertEqual(self.marks(), ["zroot drive"])
        loads = [c for c in self.calls() if c.startswith("load-key")]
        self.assertEqual(len(loads), 1)
        self.assertRegex(loads[0], rf"^load-key -L file://{re.escape(str(self.root))}/run/backshot1-key\.[0-9]+ zroot$")
        self.assertIn("-t xfs -o ro,norecovery", (self.t / "mounts").read_text())
        self.assertEqual(list((self.root / "run").glob("backshot1-key.*")), [], "the key's copy is left in /run")
        self.assertFalse((self.root / "run/backshot1-keydev").exists())

    def test_a_key_that_doesnt_open_is_typed(self):
        self.plug()
        (self.t / "want").write_text("other")
        r = self.run_key("--zfs", "zroot")
        self.assertEqual(r.returncode, 0)
        self.assertIn("doesn't open zroot; asking instead", r.stderr)
        self.assertEqual(self.marks(), ["zroot typed"])

    def test_without_the_drive_waits_once(self):
        r = self.run_key("--zfs", "zroot")
        self.assertEqual(r.returncode, 0)
        self.assertIn("waiting up to 2 s", r.stderr)
        self.assertEqual(len((self.t / "sleeps").read_text().splitlines()), 2)
        r = self.run_key("--zfs", "zroot/home")
        self.assertEqual(r.returncode, 0)
        self.assertNotIn("waiting", r.stderr)
        self.assertEqual(self.marks(), ["zroot typed", "zroot/home typed"])
        self.assertFalse((self.t / "mounts").exists())

    def test_a_loaded_key_is_left_alone(self):
        self.plug()
        (self.t / "zfs/zroot").mkdir()
        (self.t / "zfs/zroot/keystatus").write_text("available\n")
        r = self.run_key("--zfs", "zroot")
        self.assertEqual(r.returncode, 0)
        self.assertEqual(self.marks(), [])
        self.assertFalse((self.t / "mounts").exists())

    def test_no_root_named_exits_0(self):
        r = self.run_key("--zfs")
        self.assertEqual(r.returncode, 0)
        self.assertEqual(self.marks(), [])

    @unittest.skipUnless(BASH, "needs bash 4 or newer")
    def test_the_hook_form_carries_the_record(self):
        """lk_zbm_keyhook: ZFSBootMenu's initramfs has no /etc/backshot1."""
        r = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"; here="{BS1}" BACKUP_LABEL=mybig512 LK_PATH=/backshot1/keys/disk-passphrase LK_FSTYPE=xfs LUKS_WAIT=2; lk_zbm_keyhook'],
                           capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        hook = self.t / "10-bs1-zfskey"
        hook.write_text(r.stdout)
        self.assertTrue(r.stdout.startswith("#!/bin/bash\n# BackShot1 (bs1-adopt): ZFSBootMenu's load-key.d hook"))
        (self.root / "etc/backshot1/luks-unlock").unlink()
        self.plug()
        r = self.run_key(cmd=[BASH, str(hook)], ZBM_ENCRYPTION_ROOT="zroot", ZBM_LOCKED_FS="zroot/ROOT/void")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.marks(), ["zroot drive"])
        self.assertIn("-t xfs -o ro,norecovery", (self.t / "mounts").read_text())
        # A wrong key, then no drive: still 0, ZFSBootMenu asks.
        (self.t / "want").write_text("other")
        self.assertEqual(self.run_key(cmd=[BASH, str(hook)], ZBM_ENCRYPTION_ROOT="zroot").returncode, 0)
        self.assertEqual(self.marks()[-1], "zroot typed")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class EvidenceZ(Tmp):
    """unlock_how Z and unlock_mode on ZFSBootMenu: bs1.zbm= on the booted
    kernel's command line, the ZFS roots that ask as the volumes."""

    def setUp(self):
        super().setUp()
        self.rec = self.t / "luks-unlock"
        self.cmdline = self.t / "cmdline"
        self.cmdline.write_text("root=zfs:zroot/ROOT/void spl.spl_hostid=0x00bab10c loglevel=4\n")
        self.roots = "zroot"

    def call(self, expr):
        lib = functions(BS1 / "bs1-common", "luks_rec", "unlock_how", "unlock_mode")
        script = (f'LUKS_REC="{self.rec}" UNLOCK_MARK="{self.t}/mark" UNLOCK_CMDLINE="{self.cmdline}"\n{lib}\n'
                  f'luks_names() {{ :; }}\nzfs_passphrase_roots() {{ [ -n "{self.roots}" ] && printf "%s\\n" {self.roots}; }}\n'
                  f'layout_zfs_passphrase() {{ echo zroot; }}\n{expr}')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def record(self, family, volumes="zroot:123:Z", own="", reason="", generator="zfsbootmenu"):
        self.rec.write_text(f"family={family}\ngenerator={generator}\nvolumes='{volumes}'\nown='{own}'\nreason='{reason}'\nesp=ABCD-1234\n")

    def test_how_is_the_command_line(self):
        self.assertEqual(self.call("unlock_how zroot Z"), "typed\n")
        self.cmdline.write_text("root=zfs:zroot/ROOT/void bs1.zbm=zroot:drive quiet\n")
        self.assertEqual(self.call("unlock_how zroot Z"), "drive\n")
        self.assertEqual(self.call("unlock_how zroot/home Z"), "typed\n")
        self.cmdline.write_text("bs1.zbm=zroot:drive bs1.zbm=zroot/home:typed,zroot:typed\n")
        self.assertEqual(self.call("unlock_how zroot Z"), "typed\n")
        self.cmdline.write_text("bs1.zbm=zroot/home:typed,zroot:drive\n")
        self.assertEqual(self.call("unlock_how zroot Z"), "drive\n")

    def test_mode_drive(self):
        self.record("Z")
        self.cmdline.write_text("root=zfs:zroot/ROOT/void bs1.zbm=zroot:drive\n")
        for expr in ("unlock_mode vda", "unlock_mode vda layout.json"):
            out = self.call(expr)
            self.assertTrue(out.startswith("drive: ") and "(family Z)" in out, out)
            self.assertIn("\n  zroot drive\n", out)

    def test_mode_typed_this_boot(self):
        self.record("Z")
        self.cmdline.write_text("bs1.zbm=zroot:typed\n")
        self.assertTrue(self.call("unlock_mode vda").startswith("attended: zroot was typed at this boot"))

    def test_mode_family_a_says_why(self):
        self.record("A", volumes="", reason="zroot holds a boot environment and has keylocation=prompt")
        out = self.call("unlock_mode vda")
        self.assertTrue(out.startswith("attended: zroot holds a boot environment"), out)
        self.assertIn("  zroot typed", out)

    def test_without_a_zfsbootmenu_record_zfs_asks(self):
        self.assertTrue(self.call("unlock_mode vda").startswith("attended: ZFS native encryption asks for zroot"))
        self.record("D", generator="initramfs-tools")
        self.assertTrue(self.call("unlock_mode vda").startswith("attended: ZFS native encryption asks for zroot"))

    def test_nothing_encrypted(self):
        self.roots = ""
        self.assertTrue(self.call("unlock_mode vda").startswith("none: "))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class ZbmPieces(Tmp):
    """Family Z's small parts: the image's command line, the key file
    against the drive's key, .cmdline's room, a signed image."""

    def sh(self, expr, rc=0):
        r = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"\n{expr}'], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout

    def test_cmdline_adds_ours_once(self):
        hr, wf = "zbm.hookroot=UUID=ABCD-1234//EFI/ZBM/backshot1", "zbm.wait_for=UUID=ABCD-1234"
        new = self.sh(f'lk_zbm_cmdline " quiet loglevel=0 nomodeset console=ttyS0,115200n8 zbm.timeout=5" {hr} {wf}')
        self.assertEqual(new, f"quiet loglevel=0 nomodeset console=ttyS0,115200n8 zbm.timeout=5 {hr} {wf}")
        self.assertEqual(self.sh(f'lk_zbm_cmdline "{new}" {hr} {wf}'), new)
        self.assertEqual(self.sh(f'lk_zbm_cmdline "{wf} quiet {hr}" {hr} {wf}'), f"quiet {hr} {wf}")

    def test_cmdline_refuses_a_hook_root_of_its_own(self):
        out = self.sh('lk_zbm_cmdline "quiet zbm.hookroot=LABEL=X//hooks" zbm.hookroot=UUID=A//B zbm.wait_for=UUID=A', rc=1)
        self.assertIn("zbm.hookroot=LABEL=X//hooks of its own", out)
        self.sh('lk_zbm_cmdline "quiet zbm.wait_for=/dev/sda" zbm.hookroot=UUID=A//B zbm.wait_for=UUID=A', rc=1)

    def test_key_file_one_newline_either_way(self):
        key, f = self.t / "key", self.t / "file"
        key.write_bytes(b"s3cret")
        for content, same in ((b"s3cret", True), (b"s3cret\n", True), (b"s3cret\n\n", False), (b"s3cret\r\n", False), (b"s3cre", False), (b"s3cretx", False)):
            f.write_bytes(content)
            self.sh(f'lk_key_same "{key}" "{f}"', rc=0 if same else 1)
        key.write_bytes(b"s3cret\n")
        f.write_bytes(b"s3cret")
        self.sh(f'lk_key_same "{key}" "{f}"')

    def test_gap_is_up_to_the_next_section(self):
        exe(self.bin / "objdump", textwrap.dedent("""\
            #!/bin/sh
            cat <<'EOF'

            zfsbootmenu.EFI:     file format pei-x86-64

            Sections:
            Idx Name          Size      VMA               LMA               File off  Algn  Flags
              0 .text         0000b9c8  0000000140001000  0000000140001000  00000400  2**4  CONTENTS, ALLOC, LOAD, READONLY, CODE
              1 .osrel        00000119  0000000140016000  0000000140016000  0000e400  2**2  CONTENTS, ALLOC, LOAD, READONLY, DATA
              2 .cmdline      00000040  0000000140017000  0000000140017000  0000e600  2**2  CONTENTS, ALLOC, LOAD, READONLY, DATA
              3 .linux        00d6a000  0000000140018000  0000000140018000  0000e800  2**2  CONTENTS, ALLOC, LOAD, READONLY, DATA
              4 .initrd       0307e042  0000000140d82000  0000000140d82000  00d78800  2**2  CONTENTS, ALLOC, LOAD, READONLY, DATA
            EOF
            """))
        self.assertEqual(self.sh(f'lk_zbm_gap "{self.t}/x"'), "0x140017000 4096\n")
        exe(self.bin / "objdump", "#!/bin/sh\nprintf 'Idx Name Size VMA\\n  0 .linux 00000010 0000000140018000\\n'\n")
        self.sh(f'lk_zbm_gap "{self.t}/x"', rc=1)

    def test_signed(self):
        img = self.t / "img.efi"
        b = bytearray(pe([(".cmdline", b"quiet\0"), (".linux", b"MZk")]))
        img.write_bytes(bytes(b))
        self.sh(f'lk_pe_signed "{img}"', rc=1)
        # PE32+: the certificate table's size, data directory 4.
        opt = 0x40 + 24
        struct.pack_into("<H", b, opt, 0x20B)
        img.write_bytes(bytes(b))
        self.sh(f'lk_pe_signed "{img}"', rc=1)
        struct.pack_into("<I", b, opt + 112 + 4 * 8 + 4, 0x2000)
        img.write_bytes(bytes(b))
        self.sh(f'lk_pe_signed "{img}"')


# The fake objcopy for AdoptZ: a .cmdline rewrite as zbm-kcl's two calls do
# it (--remove-section .cmdline, then --add-section .cmdline=F), on the test's
# minimal PE images (pe()).
MKPE = r'''#!/usr/bin/env python3
import struct, sys
%(pe)s
def sections(b):
    pe_at = struct.unpack_from("<I", b, 0x3C)[0]
    n = struct.unpack_from("<H", b, pe_at + 6)[0]
    opt = struct.unpack_from("<H", b, pe_at + 20)[0]
    out = []
    for i in range(n):
        o = pe_at + 24 + opt + 40 * i
        name, vsize, _, _, ptr = struct.unpack_from("<8sIIII", b, o)
        out.append((name.rstrip(b"\0").decode(), b[ptr:ptr + vsize]))
    return out
a = sys.argv[1:]
img = a[-1]
secs = sections(open(img, "rb").read())
if a[0] == "--remove-section":
    secs = [s for s in secs if s[0] != a[1]]
elif a[0] == "--add-section":
    name, f = a[1].split("=", 1)
    data = open(f, "rb").read()
    secs.insert(0, (name, data))
else:
    sys.exit(2)
open(img, "wb").write(pe(secs))
'''


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptZ(Tmp):
    """luks_adopt and luks_off on a fake void-zbm-enc: Void on a ZFS root
    booted by ZFSBootMenu's release image at /boot/efi/EFI/ZBM/VMLINUZ.EFI,
    zroot encrypted with a passphrase, keylocation=file:///etc/zfs/zroot.key."""

    CMDLINE = "quiet loglevel=0 nomodeset console=ttyS0,115200n8 zbm.timeout=5"

    def setUp(self):
        super().setUp()
        t = self.t
        self.drive = t / "drive"
        here = self.drive / "backshot1"
        (here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", here / "bs1-unlock-key")
        (here / "keys/disk-passphrase").write_text("s3cret")
        (t / "want").write_text("s3cret")
        self.esp = t / "boot/efi"
        (self.esp / "EFI/ZBM").mkdir(parents=True)
        self.img = self.esp / "EFI/ZBM/VMLINUZ.EFI"
        self.img.write_bytes(pe([(".osrel", b"ID=void\n"), (".cmdline", f" {self.CMDLINE}\0".encode()), (".linux", b"MZkernel"), (".initrd", b"zstd")]))
        self.backup_img = self.esp / "EFI/ZBM/VMLINUZ-BACKUP.EFI"
        shutil.copy(self.img, self.backup_img)
        self.orig_bytes = self.img.read_bytes()
        self.keyfile = t / "etc/zfs/zroot.key"
        self.keyfile.parent.mkdir(parents=True)
        self.keyfile.write_text("s3cret")
        self.keyfile.chmod(0o400)
        (t / "zfs").mkdir()
        self.prop("zroot", "keylocation", f"file://{self.keyfile}")
        self.prop("zroot", "guid", "1234567890")
        self.prop("zroot/ROOT/void", "encryptionroot", "zroot")
        (t / "zfs-list-name,mountpoint,encryptionroot").write_text(
            "zroot\tnone\tzroot\nzroot/ROOT\tnone\tzroot\nzroot/ROOT/void\t/\tzroot\nzroot/ROOT/void-6.18\t/\tzroot\nzroot/home\t/home\tzroot\n")
        (t / "zfs-list-name,encryptionroot,keyformat").write_text(
            "zroot\tzroot\tpassphrase\nzroot/ROOT\tzroot\tpassphrase\nzroot/ROOT/void\tzroot\tpassphrase\nzroot/home\tzroot\tpassphrase\n")
        exe(self.bin / "zfs", FAKE_ZFS % {"t": str(t)})
        exe(self.bin / "zpool", '#!/bin/sh\ncase "$*" in "list -Ho name") echo zroot ;; "list -vHPL zroot") printf "zroot\\t15G\\n\\t/dev/vda2\\t15G\\n" ;; *) exit 1 ;; esac\n')
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$*" in
            "-no TARGET --target "*) echo "{self.drive}" ;;
            "-no SOURCE --target "*) echo /dev/sdb1 ;;
            "-no FSTYPE --target "*) echo xfs ;;
            "-nro FSTYPE /") cat "{t}/root-fstype" 2>/dev/null || echo zfs ;;
            "-nro SOURCE /") echo zroot/ROOT/void ;;
            "-rn -t vfat -o TARGET,SOURCE") [ -e "{t}/no-esp" ] || echo "{self.esp} /dev/vda1" ;;
            "-rn -M {self.esp} -o FSTYPE,SOURCE") [ -e "{t}/no-esp" ] || echo "vfat /dev/vda1" ;;
            *) exit 1 ;;
            esac
            """))
        exe(self.bin / "blkid", f'#!/bin/sh\ncase "$*" in *"-s UUID /dev/vda1") cat "{t}/esp-uuid" 2>/dev/null || echo ABCD-1234 ;; *"-s LABEL /dev/sdb1") echo mybig512 ;; *) exit 2 ;; esac\n')
        exe(self.bin / "objdump", textwrap.dedent(f"""\
            #!/usr/bin/env python3
            import struct, sys
            b = open(sys.argv[-1], "rb").read()
            pe_at = struct.unpack_from("<I", b, 0x3C)[0]
            n = struct.unpack_from("<H", b, pe_at + 6)[0]
            opt = struct.unpack_from("<H", b, pe_at + 20)[0]
            print("Idx Name Size VMA LMA File off Algn")
            vma = {{".osrel": 0x1000, ".cmdline": 0x2000, ".linux": 0x3000, ".initrd": 0x4000}}
            for i in range(n):
                name, vsize = struct.unpack_from("<8sI", b, pe_at + 24 + opt + 40 * i)
                name = name.rstrip(b"\\0").decode()
                print(f"  {{i}} {{name}} {{vsize:08x}} {{vma[name]:016x}} {{vma[name]:016x}} 0 2**2")
            """))
        exe(self.bin / "objcopy", MKPE % {"pe": PE_SRC})
        exe(self.bin / "sync", "#!/bin/sh\nexit 0\n")

    def prop(self, ds, name, value):
        d = self.t / "zfs" / ds
        d.mkdir(parents=True, exist_ok=True)
        (d / name).write_text(value + "\n")

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        lib = functions(BS1 / "bs1-common", "zfs_passphrase_roots", "zfs_key_test")
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            here="{self.drive}/backshot1" init=runit BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo vda; }}
            on_disk() {{ true; }}
            lk_luks_volumes() {{ :; }}
            lk_generator() {{ echo dracut; }}
            lk_remake() {{ echo "remade $1" >>"{t}/remakes"; }}
            lsblk() {{ echo vda; }}
            """) + lib + f"\n{what}\n"
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def cmdline(self, img=None):
        r = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"; lk_pe_section "{img or self.img}" .cmdline'], capture_output=True, text=True)
        return r.stdout

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def hooks(self):
        return self.esp / "EFI/ZBM/backshot1"

    def test_adopt_rerun_and_off(self):
        out = self.adopt()
        self.assertIn("family Z (ZFSBootMenu): zroot:1234567890:Z", out)
        rec = self.rec()
        for line in ("family=Z", "generator=zfsbootmenu", "label=mybig512", "path=/backshot1/keys/disk-passphrase", "fstype=xfs",
                     "volumes='zroot:1234567890:Z'", "esp=ABCD-1234", f"image='{self.img}'", f"hooks='{self.hooks()}'"):
            self.assertIn(line + "\n", rec)
        self.assertEqual(self.cmdline(), f"{self.CMDLINE} zbm.hookroot=UUID=ABCD-1234//EFI/ZBM/backshot1 zbm.wait_for=UUID=ABCD-1234")
        self.assertEqual(self.backup_img.read_bytes(), self.orig_bytes, "VMLINUZ-BACKUP.EFI must stay as it was")
        key = (self.hooks() / "load-key.d/10-bs1-zfskey").read_text()
        self.assertTrue(key.startswith("#!/bin/bash\n"))
        self.assertIn("BS1_UNLOCK_SET=1 label='mybig512' path='/backshot1/keys/disk-passphrase' fstype='xfs' wait='30'", key)
        self.assertIn((BS1 / "bs1-unlock-key").read_text().split("\n", 1)[1].strip(), key)
        mark = (self.hooks() / "boot-sel.d/10-bs1-mark").read_text()
        self.assertIn("bs1.zbm=", mark)
        self.assertFalse((t := self.t / "remakes").exists(), "family Z remakes no initramfs")
        self.assertTrue((self.t / "etc/backshot1/orig/" / str(self.img).replace("/", "%")).exists())

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertNotIn("wrote", out)

        out = self.adopt("luks_off")
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)
        self.assertFalse(self.hooks().exists(), out)
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertFalse(t.exists(), "--luks-off remakes no initramfs on ZFSBootMenu")
        self.assertTrue((self.esp / "EFI/ZBM").is_dir())

    def test_a_key_file_with_a_newline_is_the_same_key(self):
        self.keyfile.chmod(0o600)
        self.keyfile.write_text("s3cret\n")
        self.assertIn("family Z (ZFSBootMenu)", self.adopt())

    def test_a_key_file_that_isnt_the_drive_key_stops(self):
        self.keyfile.chmod(0o600)
        self.keyfile.write_text("other")
        out = self.adopt(rc=1)
        self.assertIn("zroot's key file", out)
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)

    def test_a_drive_key_that_doesnt_open_stops(self):
        (self.t / "want").write_text("other")
        out = self.adopt(rc=1)
        self.assertIn("the drive's key doesn't open the ZFS encryption root zroot", out)
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_keylocation_prompt_is_attended(self):
        self.prop("zroot", "keylocation", "prompt")
        out = self.adopt()
        self.assertIn("A: zroot holds a boot environment and has keylocation=prompt", out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn("generator=zfsbootmenu\n", self.rec())
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)
        self.assertFalse(self.hooks().exists())
        self.adopt("luks_off")
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_a_hook_root_of_its_own_is_attended(self):
        self.img.write_bytes(pe([(".cmdline", b" quiet zbm.hookroot=LABEL=X//hooks\0"), (".linux", b"MZk")]))
        out = self.adopt()
        self.assertIn("zbm.hookroot=LABEL=X//hooks of its own, which bs1-adopt doesn't merge", out)
        self.assertFalse(self.hooks().exists())

    def test_without_zfsbootmenu_nothing_changes(self):
        (self.t / "no-esp").write_text("")
        out = self.adopt()
        self.assertIn("not booted by ZFSBootMenu's EFI/ZBM/VMLINUZ.EFI: attended; nothing changes", out)
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_luks_off_with_the_esp_unmounted_changes_nothing(self):
        self.adopt()
        patched = self.img.read_bytes()
        (self.t / "no-esp").write_text("")
        out = self.adopt("luks_off", rc=1)
        self.assertIn("isn't mounted at", out)
        self.assertIn("nothing changed", out)
        self.assertTrue((self.t / "etc/backshot1/orig/" / str(self.img).replace("/", "%")).exists(), "the original must be kept")
        self.assertTrue((self.t / "etc/backshot1/luks-unlock").exists())
        self.assertEqual(self.img.read_bytes(), patched)
        (self.t / "no-esp").unlink()
        self.adopt("luks_off")
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)
        self.assertFalse(self.hooks().exists())

    def test_a_failed_put_back_keeps_the_record(self):
        self.adopt()
        orig = self.t / "etc/backshot1/orig" / str(self.img).replace("/", "%")
        self.img.unlink()
        self.img.mkdir()  # cat can't write over a directory
        out = self.adopt("luks_off", rc=1)
        self.assertIn("couldn't put back", out)
        self.assertTrue(orig.exists())
        self.assertTrue((self.t / "etc/backshot1/luks-unlock").exists())
        self.assertTrue((self.hooks() / "load-key.d/10-bs1-zfskey").exists())

    def test_an_updated_image_is_the_new_original(self):
        self.adopt()
        newer = pe([(".osrel", b"ID=void\n"), (".cmdline", f" {self.CMDLINE} zbm.newer=1\0".encode()), (".linux", b"MZkernel2"), (".initrd", b"zstd")])
        self.img.write_bytes(newer)
        out = self.adopt()
        self.assertIn("replaced since the last adopt", out)
        self.assertEqual(self.cmdline(), f"{self.CMDLINE} zbm.newer=1 zbm.hookroot=UUID=ABCD-1234//EFI/ZBM/backshot1 zbm.wait_for=UUID=ABCD-1234")
        self.adopt("luks_off")
        self.assertEqual(self.img.read_bytes(), newer, "--luks-off puts back the update, not the older release")

    def test_a_changed_volume_id_stays_z(self):
        self.adopt()
        (self.t / "esp-uuid").write_text("EF01-2345\n")
        out = self.adopt()
        self.assertIn("family Z (ZFSBootMenu)", out)
        self.assertNotIn("replaced since", out)
        self.assertEqual(self.cmdline(), f"{self.CMDLINE} zbm.hookroot=UUID=EF01-2345//EFI/ZBM/backshot1 zbm.wait_for=UUID=EF01-2345")
        self.assertIn("esp=EF01-2345\n", self.rec())
        self.adopt("luks_off")
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)

    def test_z_then_a_puts_back_the_hooks_and_image(self):
        self.adopt()
        self.prop("zroot", "keylocation", "prompt")
        out = self.adopt()
        self.assertIn("family Z from before", out)
        self.assertIn("family=A\n", self.rec())
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)
        self.assertFalse(self.hooks().exists())
        self.adopt("luks_off")
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_a_failed_rewrite_puts_everything_back(self):
        exe(self.bin / "objcopy", "#!/bin/sh\nexit 1\n")
        out = self.adopt(rc=1)
        self.assertIn("objcopy couldn't rewrite", out)
        self.assertEqual(self.img.read_bytes(), self.orig_bytes)
        self.assertFalse(self.hooks().exists())
        self.assertFalse((self.t / "etc/backshot1").exists())


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class ZbmMarkHook(Tmp):
    """The boot-sel.d hook on a fake ZFSBootMenu root: bs1.zbm= into the
    chosen BE's command line cache, which load_be_cmdline makes first."""

    def setUp(self):
        super().setUp()
        r = self.root = self.t / "zbm"
        for d in ("lib", "etc", "run", "zfsbootmenu"):
            (r / d).mkdir(parents=True)
        for f in ("profiling-lib.sh", "kmsg-log-lib.sh"):
            (r / "lib" / f).write_text(":\n")
        (r / "etc/zfsbootmenu.conf").write_text(f"export BASE='{r}/zfsbootmenu'\n")
        # load_be_cmdline: writes the BE's cache, as ZFSBootMenu's does.
        (r / "lib/zfsbootmenu-core.sh").write_text(textwrap.dedent("""\
            load_be_cmdline() {
                mkdir -p "$BASE/environments/$1"
                printf 'loglevel=4\\nconsole=ttyS0,115200n8\\nspl.spl_hostid=0x00bab10c\\n' >"$BASE/environments/$1/cmdline"
            }
            """))
        r2 = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"; lk_zbm_markhook'], capture_output=True, text=True)
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.hook = self.t / "10-bs1-mark"
        self.hook.write_text(r2.stdout)

    def run_hook(self, be="zroot/ROOT/void"):
        r = subprocess.run([BASH, str(self.hook)], capture_output=True, text=True, env=self.env(BS1_ZBM_ROOT=str(self.root), ZBM_SELECTED_BE=be))
        self.assertEqual(r.returncode, 0, r.stderr)

    def cache(self, be="zroot/ROOT/void"):
        return (self.root / "zfsbootmenu/environments" / be / "cmdline").read_text().splitlines()

    def test_the_mark_goes_into_the_cache(self):
        (self.root / "run/backshot1-unlock").write_text("zroot drive\n")
        self.run_hook()
        self.assertEqual(self.cache(), ["loglevel=4", "console=ttyS0,115200n8", "spl.spl_hostid=0x00bab10c", "bs1.zbm=zroot:drive"])
        # Again (back to the menu, another try): one word, the last marks.
        (self.root / "run/backshot1-unlock").write_text("zroot drive\nzroot/home typed\nzroot typed\n")
        self.run_hook()
        self.assertEqual(self.cache()[-1], "bs1.zbm=zroot:typed,zroot/home:typed")
        self.assertEqual(sum(1 for w in self.cache() if w.startswith("bs1.zbm=")), 1)

    def test_an_edited_command_line_gets_it(self):
        (self.root / "run/backshot1-unlock").write_text("zroot drive\n")
        (self.root / "zfsbootmenu/cmdline").write_text("quiet\n")
        self.run_hook()
        self.assertEqual((self.root / "zfsbootmenu/cmdline").read_text().splitlines(), ["quiet", "bs1.zbm=zroot:drive"])
        self.assertFalse((self.root / "zfsbootmenu/environments").exists())

    def test_base_defaults_to_zfsbootmenus(self):
        (self.root / "etc/zfsbootmenu.conf").write_text(":\n")
        (self.root / "run/backshot1-unlock").write_text("zroot drive\n")
        self.run_hook()
        self.assertEqual(self.cache()[-1], "bs1.zbm=zroot:drive")

    def test_no_marks_changes_nothing(self):
        self.run_hook()
        self.assertFalse((self.root / "zfsbootmenu/environments").exists())
        (self.root / "run/backshot1-unlock").write_text("zroot drive\n")
        (self.root / "lib/zfsbootmenu-core.sh").unlink()
        self.run_hook()
        self.assertFalse((self.root / "zfsbootmenu/environments").exists())


ROOT_UUID = "6a1b2c3d-0000-4000-8000-00000000000a"
SWAP_UUID = "6a1b2c3d-0000-4000-8000-00000000000b"
LOADER_INFO = "LoaderInfo-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"


class GrubFakes(Tmp):
    """A fake Manjaro by its installer: GRUB_ENABLE_CRYPTODISK=y, /boot on the
    LUKS1 root (no /boot of its own), root and swap opened by the initramfs
    and crypttab with /crypto_keyfile.bin (2026-11-20).  findmnt -T says
    which device holds /boot/grub, lsblk -s what it stacks on."""

    def setUp(self):
        super().setUp()
        t = self.t
        (t / "boot/grub").mkdir(parents=True)
        (t / "boot/grub/grub.cfg").write_text("insmod cryptodisk\ninsmod luks\ncryptomount -u 6a1b2c3d00004000800000000000000a\n")
        (t / "etc/default").mkdir(parents=True)
        (t / "etc/default/grub").write_text('GRUB_TIMEOUT=5\nGRUB_ENABLE_CRYPTODISK=y\nGRUB_CMDLINE_LINUX=""\n')
        (t / "efivars").mkdir()
        self.lsblk = t / "lsblk"
        self.lsblk.mkdir()
        (self.lsblk / f"luks-{ROOT_UUID}").write_text(f"luks-{ROOT_UUID}\nnvme0n1p2\nnvme0n1\n")
        (self.lsblk / "nvme0n1p1").write_text("nvme0n1p1\nnvme0n1\n")
        self.grub_on(f"/dev/mapper/luks-{ROOT_UUID}")
        exe(self.bin / "lsblk", f'#!/bin/sh\nfor a; do :; done\ncat "{self.lsblk}/${{a##*/}}" 2>/dev/null\n')
        self.drive = t / "drive"

    def grub_on(self, src):
        (self.t / "grub-src").write_text(src + "\n")

    def loader(self, name):
        # 4 bytes of attributes, then UTF-16LE with a final NUL.
        (self.t / "efivars" / LOADER_INFO).write_bytes(b"\x06\0\0\0" + (name + "\0").encode("utf-16-le"))

    def grub_vars(self):
        t = self.t
        return f'GRUB_DIRS="{t}/boot/grub {t}/boot/grub2" GRUB_DEFAULTS="{t}/etc/default/grub" GRUB_LOADER_INFO="{t}/efivars/{LOADER_INFO}"'

    def findmnt(self, drive_source="/dev/sdb1"):
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then cat "{self.t}/grub-src"; exit 0; fi
            case "$2" in TARGET) echo "{self.drive}" ;; SOURCE) echo {drive_source} ;; FSTYPE) echo xfs ;; esac
            """))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class EvidenceGrub(GrubFakes):
    """unlock_mode with GRUB reading /boot from LUKS: attended, whatever the
    record says, with GRUB's prompt as the reason."""

    def setUp(self):
        super().setUp()
        self.findmnt()
        self.rec = self.t / "luks-unlock"
        self.names = f"luks-{ROOT_UUID}\nluks-{SWAP_UUID}"
        # What adopt wrote before it knew GRUB's prompt: own.
        self.rec.write_text(f"family=own\ngenerator=mkinitcpio\nvolumes=''\nown='luks-{ROOT_UUID}:{ROOT_UUID} luks-{SWAP_UUID}:{SWAP_UUID}'\n"
                            "reason='every LUKS volume unlocks with no one typing'\n")

    def mode(self, extra=""):
        lib = functions(BS1 / "bs1-common", "luks_rec", "unlock_how", "grub_luks_boot", "grub_luks_reason", "unlock_mode")
        script = (f'LUKS_REC="{self.rec}" UNLOCK_MARK="{self.t}/mark" {self.grub_vars()}\n{lib}\n'
                  f'luks_names() {{ printf "%s" "{self.names}"; }}\n'
                  f'zfs_passphrase_roots() {{ :; }}\n{extra}\nunlock_mode nvme0n1')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_cryptodisk_is_attended_over_an_own_record(self):
        out = self.mode()
        self.assertEqual(out.splitlines()[0],
                         f"attended: GRUB asks for the passphrase of luks-{ROOT_UUID} before Linux: /boot is inside LUKS "
                         f"(GRUB_ENABLE_CRYPTODISK=y in {self.t}/etc/default/grub)")
        self.assertEqual(out.splitlines()[1:], [f"  luks-{ROOT_UUID} typed", f"  luks-{SWAP_UUID} own"])

    def test_without_a_record_too(self):
        self.rec.unlink()
        out = self.mode()
        self.assertTrue(out.startswith(f"attended: GRUB asks for the passphrase of luks-{ROOT_UUID} before Linux"), out)
        self.assertIn(f"  luks-{SWAP_UUID} typed", out)

    def test_btrfs_subvolume_and_no_hint(self):
        self.grub_on(f"/dev/mapper/luks-{ROOT_UUID}[/@]")
        (self.t / "etc/default/grub").write_text("GRUB_TIMEOUT=5\n")
        out = self.mode()
        self.assertEqual(out.splitlines()[0], f"attended: GRUB asks for the passphrase of luks-{ROOT_UUID} before Linux: /boot is inside LUKS")

    def test_lvm_on_luks(self):
        # /boot on an LV of a VG on LUKS (the Arch wiki's encrypted /boot):
        # lsblk -s walks the LV down to the LUKS mapping.
        (self.lsblk / "vg-root").write_text("vg-root\ncryptlvm\nnvme0n1p2\nnvme0n1\n")
        self.grub_on("/dev/mapper/vg-root")
        self.names = "cryptlvm"
        out = self.mode()
        self.assertTrue(out.startswith("attended: GRUB asks for the passphrase of cryptlvm before Linux"), out)
        self.assertEqual(out.splitlines()[1:], ["  cryptlvm typed"])

    def test_grub2_dir(self):
        shutil.move(self.t / "boot/grub", self.t / "boot/grub2")
        self.assertTrue(self.mode().startswith("attended: GRUB asks"))

    def test_loader_info_naming_grub_counts(self):
        self.loader("GRUB 2.12")
        self.assertTrue(self.mode().startswith("attended: GRUB asks"))

    def test_separate_unencrypted_boot_stays_own(self):
        self.grub_on("/dev/nvme0n1p1")
        out = self.mode()
        self.assertTrue(out.startswith("own: "), out)
        self.assertEqual(out.splitlines()[1:], [f"  luks-{ROOT_UUID} own", f"  luks-{SWAP_UUID} own"])

    def test_another_boot_loader_ignores_a_left_grub_cfg(self):
        self.loader("systemd-boot 258.2-1-arch")
        self.assertTrue(self.mode().startswith("own: "))

    def test_no_grub_cfg_and_zfs_boot(self):
        (self.t / "boot/grub/grub.cfg").unlink()
        self.assertTrue(self.mode().startswith("own: "))
        (self.t / "boot/grub/grub.cfg").write_text("")
        self.grub_on("bpool/BOOT/ubuntu_abc")
        self.assertTrue(self.mode().startswith("own: "))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptGrub(GrubFakes):
    """luks_adopt with GRUB reading /boot from LUKS: family A with GRUB's
    prompt as the reason, nothing else written; a separate unencrypted /boot
    as before."""

    def setUp(self):
        super().setUp()
        t = self.t
        here = self.drive / "backshot1"
        (here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", here / "bs1-unlock-key")
        (here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("etc/mkinitcpio.d", "etc/mkinitcpio.conf.d", "boot/efi"):
            (t / d).mkdir(parents=True, exist_ok=True)
        self.findmnt()
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "mkinitcpio", f'#!/bin/sh\necho "$@" >>"{t}/mkinitcpio-calls"\n')
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        (t / "etc/crypttab").write_text(f"# <name> <device> <password> <options>\nluks-{SWAP_UUID} UUID={SWAP_UUID} /crypto_keyfile.bin luks\n")
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-6.18-x86_64 root=UUID=r rw cryptdevice=UUID={ROOT_UUID}:luks-{ROOT_UUID} "
                                        f"root=/dev/mapper/luks-{ROOT_UUID} resume=/dev/mapper/luks-{SWAP_UUID} quiet\n")
        self.vols = f"/dev/nvme0n1p2 {ROOT_UUID} luks-{ROOT_UUID}\n/dev/nvme0n1p3 {SWAP_UUID} luks-{SWAP_UUID}"
        self.hooks = "base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt openswap resume filesystems"
        self.files = "/crypto_keyfile.bin"
        self.early = f"luks-{ROOT_UUID}"

    def adopt(self, rc=0):
        t = self.t
        lib = functions(BS1 / "bs1-common", "grub_luks_boot", "grub_luks_reason")
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/etc/crypttab" LK_CRYPTTAB_INI="{t}/etc/crypttab.initramfs" LK_MKI_CONF_D="{t}/etc/mkinitcpio.conf.d"
            LK_IMG_DIRS="{t}/boot/efi" LK_UKI_PRESETS="{t}/etc/mkinitcpio.d" LK_UKI_FILES="{t}/etc/kernel/cmdline" LK_UKI_DROPIN="{t}/etc/cmdline.d"
            LK_STUB_INFO="{t}/efivars/none"
            {self.grub_vars()}
            here="{self.drive}/backshot1" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo mkinitcpio; }}
            lk_mkinitcpio_conf() {{ echo "HOOKS {self.hooks}"; echo "FILES {self.files}"; }}
            lk_luks_volumes() {{ printf '%s\\n' "{self.vols}"; }}
            lk_early() {{ [[ " {self.early} " == *" $1 "* ]]; }}
            """) + lib + "\nluks_adopt\n"
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def why(self):
        return f"GRUB asks for the passphrase of luks-{ROOT_UUID} before Linux: /boot is inside LUKS (GRUB_ENABLE_CRYPTODISK=y in {self.t}/etc/default/grub)"

    def test_manjaro_cryptodisk_is_attended_not_own(self):
        tab = (self.t / "etc/crypttab").read_text()
        out = self.adopt()
        self.assertIn(f"luks: A: {self.why()}; nothing else changes", out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn(f"reason='{self.why()}'", self.rec())
        self.assertIn(f"own='luks-{ROOT_UUID}:{ROOT_UUID} luks-{SWAP_UUID}:{SWAP_UUID}'", self.rec())
        self.assertEqual((self.t / "etc/crypttab").read_text(), tab)
        self.assertFalse((self.t / "mkinitcpio-calls").exists())
        self.assertFalse((self.t / "etc/mkinitcpio.conf.d/zz-backshot1.conf").exists())

    def test_separate_unencrypted_boot_stays_own(self):
        self.grub_on("/dev/nvme0n1p1")
        out = self.adopt()
        self.assertIn("luks: own: every LUKS volume unlocks with no one typing; nothing else changes", out)
        self.assertIn("family=own\n", self.rec())

    def test_a_typed_volume_s_would_handle_is_attended_too(self):
        # sd-encrypt and no key file: family S would write crypttab.initramfs.
        self.hooks = "base systemd autodetect microcode modconf kms keyboard sd-vconsole block sd-encrypt filesystems fsck"
        self.files = ""
        (self.t / "etc/crypttab").write_text("")
        out = self.adopt()
        self.assertIn(f"luks: A: {self.why()}", out)
        self.assertIn("family=A\n", self.rec())
        self.assertFalse((self.t / "etc/crypttab.initramfs").exists())
        self.assertEqual((self.t / "etc/crypttab").read_text(), "")
        self.assertFalse((self.t / "mkinitcpio-calls").exists())
        # Without GRUB's prompt, the same install is family S, as before
        # (the fake mkinitcpio makes no image, so its check puts it back).
        shutil.rmtree(self.t / "etc/backshot1")
        self.grub_on("/dev/nvme0n1p1")
        out = self.adopt(rc=1)
        self.assertIn("family S (initramfs: mkinitcpio)", out)


MX_ROOT = "197e0ff7-8d83-4bbd-941c-bd672b29986b"
MX_HOME = "e703bbfd-11da-4851-8689-d2b93dcd796b"
MX_OPTS = "luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard"


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptD(Tmp):
    """luks_adopt and luks_off on a fake MX Linux 25.3 (the Thinkpad,
    2026-11-21): Debian 13 under sysvinit, initramfs-tools, root and /home
    each LUKS with Debian's keyscript=decrypt_keyctl; the initramfs opens
    root, cryptdisks-early /home.  Both are family D's: our keyscript in
    decrypt_keyctl's place, the other options kept."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("boot", "etc/init.d", "etc/default", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True)
        exe(t / "etc/init.d/cryptdisks-early", "#!/bin/sh\n")
        exe(t / "etc/init.d/cryptdisks", "#!/bin/sh\n")
        (t / "etc/default/cryptdisks").write_text("# Run cryptdisks at startup?\nCRYPTDISKS_ENABLE=Yes\n")
        (t / "proc-cmdline").write_text("BOOT_IMAGE=/vmlinuz-6.12.57+deb13-amd64 root=UUID=r ro quiet splash\n")
        self.tab = (f"# <target name> <source device> <key file> <options>\n"
                    f"luks-{MX_ROOT} UUID={MX_ROOT} none {MX_OPTS}\n"
                    f"luks-{MX_HOME} UUID={MX_HOME} none {MX_OPTS}\n")
        (t / "crypttab").write_text(self.tab)
        (t / "key-mount").write_text("/\n")
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then cat "{t}/key-mount"; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        # bs1-luks sleeps after the stamp its new images must be newer than: the fake one lets the
        # file clock's tick (up to 10 ms) pass, or a fake remake is as old as the stamp.
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        # The remade image: BackShot1's keyscript and record only when the
        # cryptroot hook would copy them (an early volume's line has it).
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/6.12.57+deb13-amd64/kernel/drivers/usb/storage/usb-storage.ko
            if [ -e "{t}/early" ] && grep -q "keyscript={t}/usr/local/lib/backshot1/unlock-key" "{t}/crypttab"; then
                echo "{rel}/usr/local/lib/backshot1/unlock-key"
                echo "{rel}/etc/backshot1/luks-unlock"
            fi
            """))
        self.vols = f"/dev/nvme0n1p3 {MX_ROOT} luks-{MX_ROOT}\n/dev/nvme0n1p4 {MX_HOME} luks-{MX_HOME}"
        self.early = f"luks-{MX_ROOT}"
        self.init = "sysv"

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        if self.early:
            (t / "early").write_text("")
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            LK_CRYPTDISKS="{t}/etc/init.d/cryptdisks-early {t}/etc/init.d/cryptdisks" LK_CRYPTDISKS_DEFAULT="{t}/etc/default/cryptdisks"
            here="{self.here}" init={self.init} BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ printf '%s\\n' "{self.vols}"; }}
            lk_early() {{ [[ " {self.early} " == *" $1 "* ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-6.12.57+deb13-amd64"; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def remakes(self):
        p = self.t / "remakes"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text().replace("'\\''", "'")

    def ours(self, name, uuid):
        ks = f"{self.t}/usr/local/lib/backshot1/unlock-key"
        return f"{name}\tUUID={uuid}\tnone\tluks,no-read-workqueue,no-write-workqueue,discard,keyscript={ks}"

    def attended(self, why):
        out = self.adopt()
        self.assertIn("luks: A: ", out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn(why, self.rec())
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertFalse((self.t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((self.t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertEqual(self.remakes(), 0)

    def test_cut_off_before_the_remake(self):
        """The next adopt remakes the initramfs, though it has nothing left
        to write; so does the next --luks-off."""
        cut = "lk_remake() { exit 9; }; "
        pending = self.t / "etc/backshot1/remake-pending"
        self.adopt(cut + "luks_adopt", rc=9)
        n = self.remakes()
        out = self.adopt()
        self.assertIn("an earlier run stopped before the initramfs was remade", out)
        self.assertGreater(self.remakes(), n)
        self.assertFalse(pending.exists())
        n = self.remakes()
        self.assertIn("unchanged; the initramfs isn't remade", self.adopt())
        self.assertEqual(self.remakes(), n)
        self.adopt(cut + "luks_off", rc=9)
        self.assertEqual(self.remakes(), n)
        self.assertIn("remaking the initramfs", self.adopt("luks_off"))
        self.assertGreater(self.remakes(), n)
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_mx_decrypt_keyctl_root_and_cryptdisks_home(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:D", out)
        self.assertEqual((t / "crypttab").read_text().splitlines(),
                         ["# <target name> <source device> <key file> <options>",
                          self.ours(f"luks-{MX_ROOT}", MX_ROOT), self.ours(f"luks-{MX_HOME}", MX_HOME)])
        self.assertNotIn("decrypt_keyctl", (t / "crypttab").read_text())
        self.assertIn("family=D\n", self.rec())
        self.assertIn(f"volumes='luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:D'\n", self.rec())
        self.assertEqual((t / "usr/local/lib/backshot1/unlock-key").read_text(), (BS1 / "bs1-unlock-key").read_text())
        self.assertIn("manual_add_modules", (t / "etc/initramfs-tools/hooks/backshot1").read_text())
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings decrypt_keyctl back")
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_a_full_path_decrypt_keyctl_is_ours_too(self):
        self.tab = self.tab.replace("keyscript=decrypt_keyctl", "keyscript=/lib/cryptsetup/scripts/decrypt_keyctl")
        (self.t / "crypttab").write_text(self.tab)
        self.adopt()
        self.assertNotIn("decrypt_keyctl", (self.t / "crypttab").read_text())
        self.assertIn(self.ours(f"luks-{MX_HOME}", MX_HOME), (self.t / "crypttab").read_text())

    def test_sysvinit_late_volume_alone(self):
        # Root unencrypted: only cryptdisks opens a LUKS volume, and the
        # initramfs needn't carry the keyscript.
        self.vols = f"/dev/nvme0n1p4 {MX_HOME} luks-{MX_HOME}"
        self.early = ""
        self.tab = f"luks-{MX_HOME} UUID={MX_HOME} none luks,discard\n"
        (self.t / "crypttab").write_text(self.tab)
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): luks-{MX_HOME}:{MX_HOME}:D", out)
        ks = f"{self.t}/usr/local/lib/backshot1/unlock-key"
        self.assertEqual((self.t / "crypttab").read_text(), f"luks-{MX_HOME}\tUUID={MX_HOME}\tnone\tluks,discard,keyscript={ks}\n")
        self.assertTrue((self.t / "usr/local/lib/backshot1/unlock-key").exists())

    def test_cryptdisks_turned_off_is_attended(self):
        # Off as cryptdisks-early reads it: [Nn]*.
        for v in ("No", "no", "N", "n", "Never", "NO"):
            with self.subTest(CRYPTDISKS_ENABLE=v):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                (self.t / "etc/default/cryptdisks").write_text(f"CRYPTDISKS_ENABLE={v}\n")
                self.attended(f"luks-{MX_HOME} is opened after the initramfs, without systemd")

    def test_cryptdisks_on_values(self):
        for v in ("Yes", "yes", "y", "1", ""):
            with self.subTest(CRYPTDISKS_ENABLE=v):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                (self.t / "crypttab").write_text(self.tab)
                (self.t / "etc/default/cryptdisks").write_text(f"CRYPTDISKS_ENABLE={v}\n")
                self.assertIn(f"luks-{MX_HOME}:{MX_HOME}:D", self.adopt())

    def test_decrypt_keyctl_cache_id_is_no_key_file(self):
        # Debian's "home UUID=x shared_pw luks,keyscript=decrypt_keyctl":
        # the key field is decrypt_keyctl's cache ID, so D, not own; the
        # field stays, and a second run (ours with the ID) is D still.
        t = self.t
        self.tab = self.tab.replace(f"UUID={MX_ROOT} none ", f"UUID={MX_ROOT} mx_pw ").replace(f"UUID={MX_HOME} none ", f"UUID={MX_HOME} mx_pw ")
        (t / "crypttab").write_text(self.tab)
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:D", out)
        self.assertNotIn("own=", self.rec().replace("own=''", ""))
        ks = f"{t}/usr/local/lib/backshot1/unlock-key"
        for n, u in ((MX_ROOT, MX_ROOT), (MX_HOME, MX_HOME)):
            self.assertIn(f"luks-{n}\tUUID={u}\tmx_pw\tluks,no-read-workqueue,no-write-workqueue,discard,keyscript={ks}\n",
                          (t / "crypttab").read_text())
        out = self.adopt()
        self.assertIn(f"luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:D", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab)

    def test_a_key_file_without_a_keyscript_is_still_own(self):
        self.tab = self.tab.replace(f"UUID={MX_HOME} none {MX_OPTS}", f"UUID={MX_HOME} /etc/keys/home.key luks,discard")
        (self.t / "crypttab").write_text(self.tab)
        out = self.adopt()
        self.assertIn(f"luks-{MX_ROOT}:{MX_ROOT}:D", out)
        self.assertNotIn(f"luks-{MX_HOME}:{MX_HOME}:D", out)
        self.assertIn(f"luks-{MX_HOME}:{MX_HOME}", self.rec().split("own=")[1].splitlines()[0])
        self.assertIn(f"UUID={MX_HOME} /etc/keys/home.key luks,discard\n", (self.t / "crypttab").read_text())

    def test_an_unknown_keyscript_with_a_key_field_is_not_d(self):
        self.tab = self.tab.replace(f"UUID={MX_ROOT} none {MX_OPTS}", f"UUID={MX_ROOT} /dev/sdz1:/k luks,keyscript=passdev")
        (self.t / "crypttab").write_text(self.tab)
        out = self.adopt()
        self.assertNotIn(f"luks-{MX_ROOT}:{MX_ROOT}:D", out)

    def test_no_cryptdisks_scripts_is_attended(self):
        (self.t / "etc/init.d/cryptdisks").unlink()
        (self.t / "etc/init.d/cryptdisks-early").unlink()
        self.attended(f"luks-{MX_HOME} is opened after the initramfs, without systemd")

    def test_keyscript_off_the_root_fs_is_attended(self):
        (self.t / "key-mount").write_text("/usr/local\n")
        self.attended(f"luks-{MX_HOME} is opened by cryptdisks after the initramfs, but {self.t}/usr/local/lib/backshot1/unlock-key isn't on the root file system")

    def test_noauto_late_volume_is_attended(self):
        self.tab = self.tab.replace(f"UUID={MX_HOME} none luks,", f"UUID={MX_HOME} none luks,noauto,")
        (self.t / "crypttab").write_text(self.tab)
        self.attended(f"luks-{MX_HOME} is noauto in /etc/crypttab: nothing opens it at boot")

    def test_an_unknown_keyscript_stays_attended(self):
        self.tab = self.tab.replace(f"UUID={MX_ROOT} none {MX_OPTS}", f"UUID={MX_ROOT} none luks,keyscript=/lib/cryptsetup/scripts/passdev")
        (self.t / "crypttab").write_text(self.tab)
        self.attended(f"luks-{MX_ROOT} has a keyscript of its own (/lib/cryptsetup/scripts/passdev)")

    def test_an_unknown_keyscript_on_a_late_volume_stays_attended(self):
        self.tab = self.tab.replace(f"UUID={MX_HOME} none {MX_OPTS}", f"UUID={MX_HOME} none luks,keyscript=/usr/local/sbin/my-key")
        (self.t / "crypttab").write_text(self.tab)
        self.attended(f"luks-{MX_HOME} has a keyscript of its own (/usr/local/sbin/my-key)")

    def test_openrc_late_volume_stays_attended(self):
        # Not Debian's sysvinit (OpenRC's dmcrypt, say), even with the
        # cryptdisks scripts lying there.
        for init in ("openrc", "runit", "dinit"):
            with self.subTest(init=init):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.init = init
                self.attended(f"luks-{MX_HOME} is opened after the initramfs, without systemd")

    def test_systemd_late_volume_is_still_s(self):
        self.init = "systemd"
        self.tab = self.tab.replace(f"UUID={MX_ROOT} none {MX_OPTS}", f"UUID={MX_ROOT} none luks,discard")
        self.tab = self.tab.replace(f"UUID={MX_HOME} none {MX_OPTS}", f"UUID={MX_HOME} none luks,discard")
        (self.t / "crypttab").write_text(self.tab)
        out = self.adopt()
        self.assertIn(f"luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:S", out)
        self.assertIn(f"luks-{MX_HOME}\tUUID={MX_HOME}\t{KEYSPEC}\tluks,discard,keyfile-timeout=30s\n", (self.t / "crypttab").read_text())

    def test_systemd_late_volume_of_family_d_keeps_its_name(self):
        # Family D: no gpt-auto rename (that is S's alone), even for a
        # volume gpt-auto would open.
        self.init = "systemd"
        self.tab = self.tab.replace(f"UUID={MX_ROOT} none {MX_OPTS}", f"UUID={MX_ROOT} none luks,discard")
        self.tab = self.tab.replace(f"UUID={MX_HOME} none {MX_OPTS}", f"UUID={MX_HOME} none luks,discard")
        (self.t / "crypttab").write_text(self.tab)
        out = self.adopt("lk_ga_name() { echo home; }\nluks_adopt")
        self.assertIn(f"luks-{MX_ROOT}:{MX_ROOT}:D luks-{MX_HOME}:{MX_HOME}:S", out)
        self.assertIn(f"luks-{MX_HOME}\tUUID={MX_HOME}\t{KEYSPEC}\tluks,discard,keyfile-timeout=30s\n", (self.t / "crypttab").read_text())
        self.assertNotIn("renamed=", self.rec())


OKY_UUID = "b2550f1e-7d3c-4a8e-9c61-0e5f2a7b4c93"
OKY_PART = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"
OKY_KV = "7.0.0-4-generic"
OKY_CSUM = "0c11a7e3b5d94f2c8e6a1b0d7f3c5e9a2b4d6f8e0a1c3e5b7d9f1a3c5e7b9d0f"
OKY_OSTREE = f"/ostree/boot.1/openkylin/{OKY_CSUM}/0"
OKY_RELEASE = ("[info]\nversion=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n"
               "[metadata]\nversion=3227.0001\nupdate-type=kylin-update-desktop-system\n")
# openKylin's /usr/sbin/update-initramfs, the lines that make it ostree-aware.
OKY_UPDATE_INITRAMFS = """#!/bin/sh
# kylin's update-initramfs (excerpt)
if [ -f "/etc/ostree-release" ] && [ -d "/boot/ostree" ]; then
\tBOOTDIR="/boot/ostree/$OSTREE_NAME-$BOOTCSUM"
fi
"""
# Debian's: /boot/initrd.img-KVER, which no ostree entry loads.
DEBIAN_UPDATE_INITRAMFS = "#!/bin/sh\nBOOTDIR=/boot\ninitramfs=\"${BOOTDIR}/initrd.img-${version}\"\n"


class OstreeFakes(Tmp):
    """A fake openKylin 3.0 SP1 as rehearsal ten booted it (docs/design/
    openkylin.md): /run/ostree-booted, kylin's ostree-release, two ostree BLS
    entries on the separate /boot (the booted one's ostree= on the command
    line), both loading /ostree/openkylin-BOOTCSUM/initramfs-KVER.img, and
    kylin's ostree-aware update-initramfs."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.csumdir = t / f"boot/ostree/openkylin-{OKY_CSUM}"
        self.csumdir.mkdir(parents=True)
        (t / "boot/loader/entries").mkdir(parents=True)
        (t / "run").mkdir()
        (t / "etc").mkdir()
        (t / "run/ostree-booted").write_text("")
        (t / "etc/ostree-release").write_text(OKY_RELEASE)
        self.image = self.csumdir / f"initramfs-{OKY_KV}.img"
        self.image.write_text("installer's")
        (t / f"boot/initrd.img-{OKY_KV}").write_text(".kylin-post-actions'")
        for n, serial in ((1, 1), (2, 0)):
            (t / f"boot/loader/entries/ostree-{n}.conf").write_text(
                f"title openKylin 3.0 (ostree:{n - 1})\nversion {n}\n"
                f"linux /ostree/openkylin-{OKY_CSUM}/vmlinuz-{OKY_KV}\n"
                f"initrd /ostree/openkylin-{OKY_CSUM}/initramfs-{OKY_KV}.img\n"
                f"options root=/dev/mapper/kylin--vg-root quiet splash ostree=/ostree/boot.1/openkylin/{OKY_CSUM}/{serial}\n")
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/ostree/openkylin-{OKY_CSUM}/vmlinuz-{OKY_KV} "
                                        f"root=/dev/mapper/kylin--vg-root quiet splash ostree={OKY_OSTREE}\n")
        exe(self.bin / "update-initramfs", OKY_UPDATE_INITRAMFS)

    def vars(self):
        t = self.t
        return (f'LK_OSTREE_BOOTED="{t}/run/ostree-booted" LK_OSTREE_RELEASE="{t}/etc/ostree-release" '
                f'LK_CMDLINE="{t}/proc-cmdline" LK_GB_ENTRIES="{t}/boot/loader/entries" LK_BOOT="{t}/boot"')

    def call(self, expr):
        script = f'. "{BS1}/bs1-luks"; {self.vars()}\n{expr}'
        # The system's own update-initramfs or dracut (in /usr/sbin) stays out.
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True,
                              env=self.env(PATH=f"{self.bin}:/usr/bin:/bin"))

    def gen(self):
        r = self.call("lk_generator")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class OstreeGenerator(OstreeFakes):
    """lk_generator on ostree: initramfs-tools only where update-initramfs is
    ostree-aware and the booted entry loads an image it writes (openKylin);
    prebuilt, as before, everywhere else (Bazzite, Fedora's atomic desktops,
    an ostree Debian with stock initramfs-tools)."""

    def test_openkylin_is_initramfs_tools(self):
        self.assertEqual(self.gen(), "initramfs-tools")
        r = self.call("lk_ostree_initrd")
        self.assertEqual(r.stdout, f"{self.image}\n")

    def test_entry_paths_from_root(self):
        # /boot on the root file system: the entries say /boot/ostree/...
        for e in (self.t / "boot/loader/entries").glob("*.conf"):
            e.write_text(e.read_text().replace("initrd /ostree/", "initrd /boot/ostree/"))
        self.assertEqual(self.call("lk_ostree_initrd").stdout, f"{self.image}\n")

    def test_the_booted_entry_is_the_one_read(self):
        # The booted entry (serial 0, ostree-2.conf) loads an image elsewhere.
        e = self.t / "boot/loader/entries/ostree-2.conf"
        e.write_text(e.read_text().replace(f"initrd /ostree/openkylin-{OKY_CSUM}/initramfs-", "initrd /initrd.img-").replace(".img\n", "\n", 1))
        self.assertEqual(self.gen(), "prebuilt")

    def test_bazzite_dracut_is_prebuilt(self):
        (self.bin / "update-initramfs").unlink()
        exe(self.bin / "dracut", "#!/bin/sh\n")
        (self.t / "etc/ostree-release").unlink()
        self.assertEqual(self.gen(), "prebuilt")

    def test_stock_update_initramfs_is_prebuilt(self):
        exe(self.bin / "update-initramfs", DEBIAN_UPDATE_INITRAMFS)
        self.assertEqual(self.gen(), "prebuilt")

    def test_no_update_initramfs_is_prebuilt(self):
        (self.bin / "update-initramfs").unlink()
        self.assertEqual(self.gen(), "prebuilt")

    def test_no_ostree_release_is_prebuilt(self):
        (self.t / "etc/ostree-release").unlink()
        self.assertEqual(self.gen(), "prebuilt")

    def test_another_os_name_is_prebuilt(self):
        (self.t / "etc/ostree-release").write_text(OKY_RELEASE.replace("version=openkylin:", "version=fedora:", 1))
        self.assertEqual(self.gen(), "prebuilt")

    def test_entry_image_missing_is_prebuilt(self):
        self.image.unlink()
        self.assertEqual(self.gen(), "prebuilt")

    def test_no_matching_entry_is_prebuilt(self):
        (self.t / "proc-cmdline").write_text(f"root=/dev/mapper/kylin--vg-root ostree=/ostree/boot.0/openkylin/{OKY_CSUM}/7\n")
        self.assertEqual(self.gen(), "prebuilt")
        (self.t / "proc-cmdline").write_text("root=/dev/mapper/kylin--vg-root quiet\n")
        self.assertEqual(self.gen(), "prebuilt")

    def test_image_outside_the_os_dir_is_prebuilt(self):
        for e in (self.t / "boot/loader/entries").glob("*.conf"):
            e.write_text(e.read_text().replace(f"initrd /ostree/openkylin-{OKY_CSUM}/", f"initrd /ostree/openkylin-{OKY_CSUM}/x/../"))
        self.assertEqual(self.gen(), "prebuilt")

    def test_lk_early_takes_sysroot_on_ostree(self):
        # / and /usr overlays (no device), no swap: /sysroot's LV is in the volume.
        exe(self.bin / "findmnt", '#!/bin/sh\nfor a; do last=$a; done\ncase $last in /sysroot) echo /dev/mapper/kylin--vg-root ;; *) echo overlay ;; esac\n')
        exe(self.bin / "swapon", "#!/bin/sh\n")
        exe(self.bin / "lsblk", '#!/bin/sh\n[ "$3" = /dev/mapper/kylin--vg-root ] && printf "kylin--vg-root\\nnvme0n1p3_crypt\\nnvme0n1p3\\nnvme0n1\\n"\n')
        self.assertEqual(self.call("lk_early nvme0n1p3_crypt").returncode, 0)
        (self.t / "run/ostree-booted").unlink()
        self.assertEqual(self.call("lk_early nvme0n1p3_crypt").returncode, 1)


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptOstreeD(OstreeFakes):
    """luks_adopt and luks_off on the fake openKylin, lk_generator its own:
    family D (the installer's "nvme0n1p3_crypt PARTUUID=<p3> none luks" with
    BackShot1's keyscript), update-initramfs remaking the booted entry's
    image, which must carry the keyscript and the record; an update-initramfs
    that doesn't write that image puts everything back.  Without kylin's
    update-initramfs (Bazzite's dracut), family A as before."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        (t / "etc/initramfs-tools/hooks").mkdir(parents=True)
        self.tab = f"nvme0n1p3_crypt PARTUUID={OKY_PART} none luks\n"
        (t / "crypttab").write_text(self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        # The remade image has the keyscript and the record when crypttab
        # names the keyscript (cryptroot's hook copies it, BackShot1's the record).
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/{OKY_KV}/kernel/drivers/usb/storage/usb-storage.ko.zst
            if grep -q "keyscript={t}/usr/local/lib/backshot1/unlock-key" "{t}/crypttab"; then
                echo "{rel}/usr/local/lib/backshot1/unlock-key"
                echo "{rel}/etc/backshot1/luks-unlock"
            fi
            """))
        # Where update-initramfs writes: kylin's bootcsum dir, or (a stock
        # one) /boot/initrd.img-KVER.
        self.writes = self.image

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            {self.vars()}
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p3 {OKY_UUID} nvme0n1p3_crypt"; }}
            lk_early() {{ [[ $1 == nvme0n1p3_crypt ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{self.writes}"; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env(PATH=f"{self.bin}:/usr/bin:/bin"))
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def remakes(self):
        p = self.t / "remakes"
        return p.read_text().splitlines() if p.exists() else []

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_openkylin_is_family_d(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): nvme0n1p3_crypt:{OKY_UUID}:D", out)
        self.assertIn(f"{self.image}: ok", out)
        ks = f"{t}/usr/local/lib/backshot1/unlock-key"
        self.assertEqual((t / "crypttab").read_text(), f"nvme0n1p3_crypt\tPARTUUID={OKY_PART}\tnone\tluks,keyscript={ks}\n")
        self.assertIn("family=D\ngenerator=initramfs-tools\n", self.rec())
        self.assertIn(f"volumes='nvme0n1p3_crypt:{OKY_UUID}:D'\n", self.rec())
        self.assertIn("reason=''\n", self.rec())
        self.assertEqual(Path(ks).read_text(), (BS1 / "bs1-unlock-key").read_text())
        self.assertIn("manual_add_modules", (t / "etc/initramfs-tools/hooks/backshot1").read_text())
        self.assertEqual(self.remakes(), ["initramfs-tools"])

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(len(self.remakes()), 1)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse(Path(ks).exists())
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), ["initramfs-tools", "initramfs-tools"], "--luks-off remakes by update-initramfs too")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_booted_image_not_remade_puts_everything_back(self):
        # An update-initramfs that writes /boot/initrd.img-KVER (no ostree
        # entry loads it), though it looked ostree-aware.
        t = self.t
        self.writes = t / f"boot/initrd.img-{OKY_KV}"
        out = self.adopt(rc=1)
        self.assertIn(f"update-initramfs didn't remake {self.image}, the initramfs the booted ostree entry loads", out)
        self.assertIn("putting everything back", out)
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((t / "etc/backshot1").exists())

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_image_without_the_keyscript_puts_everything_back(self):
        exe(self.bin / "lsinitramfs", f"#!/bin/sh\necho usr/lib/modules/{OKY_KV}/kernel/drivers/usb/storage/usb-storage.ko.zst\n")
        out = self.adopt(rc=1)
        self.assertIn(f"{self.image} has no {str(self.t).lstrip('/')}/usr/local/lib/backshot1/unlock-key", out)
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_dracut_ostree_stays_family_a(self):
        # Bazzite or a Fedora atomic desktop with LUKS: no update-initramfs,
        # no ostree-release; prebuilt and A, crypttab untouched.
        (self.bin / "update-initramfs").unlink()
        (self.t / "etc/ostree-release").unlink()
        exe(self.bin / "dracut", "#!/bin/sh\n")
        out = self.adopt()
        self.assertIn("luks: A: ostree (bko-holt load refuses LUKS there); nothing else changes", out)
        self.assertIn("family=A\ngenerator=prebuilt\n", self.rec())
        self.assertIn("volumes=''\n", self.rec())
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertFalse((self.t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertEqual(self.remakes(), [])

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_stock_initramfs_tools_on_ostree_stays_family_a(self):
        exe(self.bin / "update-initramfs", DEBIAN_UPDATE_INITRAMFS)
        out = self.adopt()
        self.assertIn("luks: A: ostree (bko-holt load refuses LUKS there)", out)
        self.assertIn("family=A\ngenerator=prebuilt\n", self.rec())
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class KeyscriptOurs(Tmp):
    """lk_ks_ours: no keyscript, BackShot1's or Debian's decrypt_keyctl may
    become BackShot1's; any other may not."""

    def ours(self, opts):
        script = f'. "{BS1}/bs1-luks"; UNLOCK_KEY=/usr/local/lib/backshot1/unlock-key; lk_ks_ours "$1"'
        return subprocess.run([BASH, "-c", script, "x", opts], capture_output=True, text=True).returncode == 0

    def test_cases(self):
        for opts in ("-", "luks,discard", MX_OPTS, "luks,keyscript=/lib/cryptsetup/scripts/decrypt_keyctl",
                     "keyscript=/usr/lib/cryptsetup/scripts/decrypt_keyctl,luks", "luks,keyscript=/usr/local/lib/backshot1/unlock-key"):
            with self.subTest(opts=opts):
                self.assertTrue(self.ours(opts))
        for opts in ("luks,keyscript=passdev", "luks,keyscript=/lib/cryptsetup/scripts/decrypt_gnupg",
                     "keyscript=/usr/local/bin/decrypt_keyctl", "luks,keyscript=/usr/local/lib/backshot1/unlock-key2"):
            with self.subTest(opts=opts):
                self.assertFalse(self.ours(opts))


TW_UUID = "774040c6-c9ac-4d0d-a4b9-b9abcb7578af"
TW_NAME = "cr_nvme-eui.002538f751b6167e-part2"
TW_KV = "7.3.4-1-default"


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptSdbootutil(Tmp):
    """luks_adopt and luks_off on a fake openSUSE Tumbleweed 20261119 (the
    Thinkpad, 2026-11-21): Agama's LUKS2 + LVM, btrfs root on snapper's
    @/.snapshots/1/snapshot, systemd-boot managed by sdbootutil, dracut
    with systemd.  What boots is sdbootutil's initrd on the ESP, named by
    its checksum in each snapshot's entry, so the remake is `sdbootutil
    mkinitrd` (the running snapshot's entries) and the check reads the
    initrd that entry names; dracut's /boot output is never made or read.
    The fake sdbootutil "builds" an initrd whose content is crypttab, as
    sdbootutil does: initrd-SHA1, the entry rewritten, files no entry
    names removed (bootctl cleanup)."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        self.tab = f"{TW_NAME}  UUID={TW_UUID}  none  x-initrd.attach\n"
        (t / "crypttab").write_text(self.tab)
        (t / "bootloader").write_text('## Path:\tSystem/Bootloader\nLOADER_TYPE="systemd-boot"\n\nSECURE_BOOT="yes"\n')
        self.conf = t / "etc/dracut.conf.d/90-backshot1.conf"
        self.esp = t / "efi"
        self.kdir = self.esp / f"opensuse-tumbleweed/{TW_KV}"
        self.kdir.mkdir(parents=True)
        (self.esp / "loader/entries").mkdir(parents=True)
        (self.kdir / "linux-6263c24d").write_text("kernel")
        self.old = self.initrd_name(self.tab)
        (self.kdir / self.old).write_text(self.tab)
        for n in (1, 2, 3, 4):
            self.entry(n).write_text(textwrap.dedent(f"""\
                # Boot Loader Specification type#1 entry
                title      openSUSE Tumbleweed 20261119
                version    {n}_{TW_KV}
                sort-key   opensuse-tumbleweed
                options    root=/dev/mapper/system-root splash=silent quiet security=selinux selinux=1 rootflags=subvol=@/.snapshots/{n}/snapshot
                linux      /opensuse-tumbleweed/{TW_KV}/linux-6263c24d
                initrd     /opensuse-tumbleweed/{TW_KV}/{self.old}
                """))
        (t / "rootsub").write_text("@/.snapshots/1/snapshot\n")
        (t / "proc-cmdline").write_text(f"initrd=\\opensuse-tumbleweed\\{TW_KV}\\{self.old} root=/dev/mapper/system-root splash=silent quiet security=selinux selinux=1 rootflags=subvol=@/.snapshots/1/snapshot\n")
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1 $2" in
            "-no TARGET") echo "{t}/drive" ;;
            "-no SOURCE") echo /dev/sdb1 ;;
            "-no FSTYPE") echo xfs ;;
            "--fstab -no") cat "{t}/fstab-root" 2>/dev/null ;;
            esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", f'#!/bin/sh\necho "$@" >>"{t}/cryptsetup-calls"\nexit 0\n')
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "dracut", f'#!/bin/sh\necho "$@" >>"{t}/dracut-calls"\n')
        exe(self.bin / "bootctl", f'#!/bin/sh\n[ "$1" = --print-boot-path ] && echo "{self.esp}"\n')
        exe(self.bin / "btrfs", f'#!/bin/sh\n[ "$1 $2 $3" = "subvolume show /" ] && cat "{t}/rootsub"\n')
        # lsinitrd: an image's crypttab is its content; dracut's systemd
        # module; a listing with usb-storage.  GNU cpio, which lsinitrd
        # reads with (with bsdcpio bs1-luks reads images with bsdtar).
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")
        exe(self.bin / "lsinitrd", textwrap.dedent("""\
            #!/bin/sh
            case "$1" in
            -m) echo systemd ;;
            -f) cat "$3" ;;
            *) [ -f "$1" ] && echo "-rw-r--r-- 1 root root 1 Nov 21 00:00 usr/lib/modules/x/kernel/drivers/usb/storage/usb-storage.ko.zst" ;;
            esac
            """))
        # sdbootutil mkinitrd: the running snapshot's (rootsub's) entry gets
        # an initrd of the crypttab it reads (or, with "stale", the one
        # before), named by its checksum; unnamed initrds go.
        exe(self.bin / "sdbootutil", textwrap.dedent(f"""\
            #!/usr/bin/env python3
            import glob, hashlib, os, re, sys
            t, kdir, ent = {str(t)!r}, {str(self.kdir)!r}, {str(self.esp / "loader/entries")!r}
            open(os.path.join(t, "sdbootutil-calls"), "a").write(" ".join(sys.argv[1:]) + "\\n")
            if sys.argv[1:] != ["mkinitrd"]:
                sys.exit(2)
            tab = open(os.path.join(t, "stale-tab" if os.path.exists(os.path.join(t, "stale-tab")) else "crypttab")).read()
            name = "initrd-" + hashlib.sha1(tab.encode()).hexdigest()
            if not os.path.exists(os.path.join(kdir, name)):
                open(os.path.join(kdir, name), "w").write(tab)
            sub = open(os.path.join(t, "rootsub")).read().strip()
            for e in glob.glob(ent + "/*.conf"):
                s = open(e).read()
                if "rootflags=subvol=" + sub + "\\n" in s:
                    open(e, "w").write(re.sub(r"(?m)^initrd .*$", "initrd     /opensuse-tumbleweed/{TW_KV}/" + name, s))
            used = "".join(open(e).read() for e in glob.glob(ent + "/*.conf"))
            for f in glob.glob(kdir + "/initrd-*"):
                if os.path.basename(f) not in used:
                    os.remove(f)
            """))

    @staticmethod
    def initrd_name(tab):
        return "initrd-" + hashlib.sha1(tab.encode()).hexdigest()

    def entry(self, n):
        return self.esp / f"loader/entries/opensuse-tumbleweed-{TW_KV}-{n}.conf"

    def initrd_of(self, n):
        return re.search(r"(?m)^initrd +\S+/(\S+)$", self.entry(n).read_text()).group(1)

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot" LK_SDBU_CONF="{t}/bootloader"
            LK_DRACUT_CONF="{self.conf}" LK_DRACUT_MODS="{t}/usr/lib/dracut/modules.d" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            LK_SELINUX_FS="{t}/sys/fs/selinux" LK_SELINUX_CONF="{t}/etc/selinux/config"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo dracut; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p2 {TW_UUID} {TW_NAME}"; }}
            lk_early() {{ true; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def calls(self, name):
        p = self.t / f"{name}-calls"
        return p.read_text().splitlines() if p.exists() else []

    def test_detection(self):
        def found(text, sdbootutil=True):
            if text is None:
                (self.t / "bootloader").unlink(missing_ok=True)
            else:
                (self.t / "bootloader").write_text(text)
            if not sdbootutil:
                (self.bin / "sdbootutil").unlink(missing_ok=True)
            script = f'. "{BS1}/bs1-luks"; LK_SDBU_CONF="{self.t}/bootloader"; lk_sdbootutil'
            return subprocess.run([BASH, "-c", script], env=self.env(), capture_output=True).returncode == 0
        self.assertTrue(found('LOADER_TYPE="systemd-boot"\n'))
        self.assertTrue(found('LOADER_TYPE="grub2-bls"\n'))
        # Leap 16's GRUB 2 and its snapshot menu: dracut's /boot initrd.
        self.assertFalse(found('LOADER_TYPE="grub2-efi"\n'))
        self.assertFalse(found(None))
        self.assertFalse(found('LOADER_TYPE="systemd-boot"\n', sdbootutil=False))

    def test_entries_of_the_running_snapshot(self):
        script = f'. "{BS1}/bs1-luks"; lk_sdbu_entries; echo; lk_sdbu_images'
        out = subprocess.run([BASH, "-c", script], env=self.env(), capture_output=True, text=True).stdout
        self.assertEqual(out.splitlines(), [f"yes {self.entry(1)}", f"no {self.entry(2)}", f"no {self.entry(3)}", f"no {self.entry(4)}", "",
                                            str(self.kdir / self.old)])
        # / not a snapshot (no rollback layout): every entry is this root's.
        (self.t / "rootsub").write_text("@\n")
        out = subprocess.run([BASH, "-c", script], env=self.env(), capture_output=True, text=True).stdout
        self.assertEqual(out.splitlines()[:4], [f"yes {self.entry(n)}" for n in (1, 2, 3, 4)])

    def test_adopt_rerun_and_off(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): {TW_NAME}:{TW_UUID}:S", out)
        line = f"{TW_NAME}\tUUID={TW_UUID}\t{KEYSPEC}\tx-initrd.attach,keyfile-timeout=30s"
        self.assertEqual((t / "crypttab").read_text(), line + "\n")
        self.assertIn("generator=dracut\n", (t / "etc/backshot1/luks-unlock").read_text(), "the dump's generator, for preflight")
        self.assertEqual(self.calls("sdbootutil"), ["mkinitrd"])
        self.assertEqual(self.calls("dracut"), [], "dracut's /boot initrd boots nothing here")
        new = self.initrd_of(1)
        self.assertNotEqual(new, self.old)
        self.assertEqual((self.kdir / new).read_text(), line + "\n")
        self.assertIn(f"{self.kdir / new}: ok", out)
        for n in (2, 3, 4):
            self.assertEqual(self.initrd_of(n), self.old, "another snapshot's entry keeps its initrd")
        self.assertIn("3 boot entries for other snapper snapshots keep the initrd they had", out)

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.calls("sdbootutil"), ["mkinitrd"])

        out = self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse(self.conf.exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.calls("sdbootutil"), ["mkinitrd", "mkinitrd"], "--luks-off remakes through sdbootutil too")
        self.assertEqual([self.initrd_of(n) for n in (1, 2, 3, 4)], [self.old] * 4)
        self.assertFalse((self.kdir / new).exists())
        self.assertEqual(self.calls("dracut"), [])

    def test_an_initrd_without_the_line_puts_everything_back(self):
        (self.t / "stale-tab").write_text(self.tab)
        out = self.adopt(rc=1)
        self.assertIn(f"{self.kdir / self.old}'s crypttab doesn't give {TW_NAME} the drive's key", out)
        self.assertIn("putting everything back", out)
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertFalse(self.conf.exists())
        self.assertEqual(self.initrd_of(1), self.old)
        self.assertEqual(self.calls("dracut"), [])

    def test_no_entry_for_the_running_snapshot_puts_everything_back(self):
        (self.t / "rootsub").write_text("@/.snapshots/7/snapshot\n")
        out = self.adopt(rc=1)
        self.assertIn("sdbootutil: no boot entry in", out)
        self.assertIn("boots this root (@/.snapshots/7/snapshot)", out)
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertFalse((self.t / "etc/backshot1").exists())

    def test_an_entry_that_overrides_crypttab_puts_everything_back(self):
        e = self.entry(1)
        e.write_text(e.read_text().replace(" quiet ", f" quiet rd.luks.options={TW_UUID}=discard "))
        out = self.adopt(rc=1)
        self.assertIn(f"options have rd.luks.options={TW_UUID}=discard, which overrides crypttab", out)
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)

    def test_transactional_is_attended(self):
        (self.t / "fstab-root").write_text("ro,subvol=@/.snapshots/1/snapshot\n")
        out = self.adopt()
        self.assertIn("luks: A: sdbootutil on a transactional system", out)
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertEqual(self.calls("sdbootutil"), [])


GB_KV = "7.3.7-201.nobara.fc44.x86_64"
GB_MID = "0123456789abcdef0123456789abcdef"
OWN = "22222222-3333-4444-5555-666666666666"

# dracut --force --kver KVER: /boot/initramfs-KVER.img, a JSON "image" of
# the crypttab it reads and of dracut's kernel_cmdline (sourced from
# /etc/dracut.conf and its drop-ins, as dracut does) in etc/cmdline.d; and
# what the install() of BackShot1's backshot1-keydev module, when
# add_dracutmodules asks for it, writes in $initdir (none with
# ROOT/dracut-no-modules); systemd-tmpfiles and its setup unit, as dracut's
# systemd module puts them in (none with ROOT/dracut-no-tmpfiles).
GB_DRACUT = r'''#!/usr/bin/env python3
import glob, json, os, subprocess, sys, tempfile
t = %(root)r
open(os.path.join(t, "dracut-calls"), "a").write(" ".join(sys.argv[1:]) + "\n")
kver = sys.argv[sys.argv.index("--kver") + 1]
confs = [c for c in [os.path.join(t, "etc/dracut.conf")] + sorted(glob.glob(os.path.join(t, "etc/dracut.conf.d/*.conf"))) if os.path.exists(c)]
kc = subprocess.run(["bash", "-c", 'kernel_cmdline=; for f; do . "$f"; done; printf %%s "$kernel_cmdline"', "x"] + confs,
                    capture_output=True, text=True).stdout.strip()
mods = subprocess.run(["bash", "-c", 'add_dracutmodules=; for f; do . "$f"; done; printf %%s "$add_dracutmodules"', "x"] + confs,
                      capture_output=True, text=True).stdout.split()
img = {"etc/crypttab": open(os.path.join(t, "etc/crypttab")).read()}
if kc:
    img["etc/cmdline.d/01-default.conf"] = kc + "\n"
if not os.path.exists(os.path.join(t, "dracut-no-tmpfiles")):
    img["usr/bin/systemd-tmpfiles"] = ""
    img["usr/lib/systemd/system/sysinit.target.wants/systemd-tmpfiles-setup.service"] = ""
setup = os.path.join(t, "usr/lib/dracut/modules.d/98backshot1-keydev/module-setup.sh")
if "backshot1-keydev" in mods and not os.path.exists(os.path.join(t, "dracut-no-modules")):
    with tempfile.TemporaryDirectory() as d:
        subprocess.run(["bash", "-c", 'inst_dir() { mkdir -p "$initdir$1"; }; . "$1"; [ "$(depends)" = systemd ] && install',
                        "x", setup], env=dict(os.environ, initdir=d), check=True)
        for root, _, names in os.walk(d):
            for n in names:
                img[os.path.relpath(os.path.join(root, n), d)] = open(os.path.join(root, n)).read()
json.dump(img, open(os.path.join(t, "boot", "initramfs-" + kver + ".img"), "w"))
'''

# lsinitrd on those images: -m (systemd), -f PATH IMAGE, or the listing.
GB_LSINITRD = r'''#!/usr/bin/env python3
import json, sys
a = sys.argv[1:]
if a[0] == "-m":
    print("systemd")
    sys.exit(0)
if a[0] == "-f":
    d = json.load(open(a[2]))
    if a[1] not in d:
        sys.exit(1)
    sys.stdout.write(d[a[1]])
    sys.exit(0)
d = json.load(open(a[0]))
for p in list(d) + ["usr/lib/modules/x/kernel/drivers/usb/storage/usb-storage.ko.zst"]:
    print("-rw-r--r--   1 root     root            1 Dec 11 00:00 " + p)
'''


class GrubBlsFakes(Tmp):
    """A fake dracut + GRUB-BLS root (Nobara 44's shape) for luks_adopt and
    luks_off: /etc/default/grub, /etc/kernel/cmdline, the BLS entries,
    grubenv, dracut's configuration, crypttab; dracut and lsinitrd on JSON
    images.  The tests (here and test_nobara_bootstrap's) write the files."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("etc/default", "etc/kernel", "etc/dracut.conf.d", "boot/loader/entries", "boot/grub2"):
            (t / d).mkdir(parents=True)
        self.tab = t / "etc/crypttab"
        self.grub = t / "etc/default/grub"
        self.kcmd = t / "etc/kernel/cmdline"
        self.entry = t / f"boot/loader/entries/{GB_MID}-{GB_KV}.conf"
        self.rescue = t / f"boot/loader/entries/{GB_MID}-0-rescue.conf"
        self.grubenv = t / "boot/grub2/grubenv"
        self.dconf = t / "etc/dracut.conf.d/90-nobara-lvm.conf"
        self.conf = t / "etc/dracut.conf.d/90-backshot1.conf"
        self.vols = [f"/dev/nvme0n1p3 {UUID} luks-{UUID}"]
        self.gen = "dracut"
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1 $2" in
            "-no TARGET") echo "{t}/drive" ;;
            "-no SOURCE") echo /dev/sdb1 ;;
            "-no FSTYPE") echo xfs ;;
            esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "dracut", GB_DRACUT % {"root": str(t)})
        exe(self.bin / "lsinitrd", GB_LSINITRD)
        # GNU cpio, with which lsinitrd reads images.
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")

    def write(self, tab, grub, kcmd, options, dconf, grubenv=None):
        """The installed system's files; /proc/cmdline is the entry's."""
        self.tab.write_text(tab)
        self.grub.write_text(grub)
        self.kcmd.write_text(kcmd)
        for e, title in ((self.entry, f"Nobara Linux ({GB_KV}) 44"), (self.rescue, "Nobara Linux (0-rescue) 44")):
            e.write_text(f"title {title}\nversion {GB_KV}\nlinux /vmlinuz-{GB_KV}\ninitrd /initramfs-{GB_KV}.img\n"
                         f"options {options}\ngrub_users $grub_users\ngrub_arg --unrestricted\ngrub_class nobara\n")
        self.dconf.write_text(dconf)
        if grubenv is not None:
            self.grubenv.write_bytes(grubenv)
        self.boot()

    def boot(self):
        """A reboot through the entry: /proc/cmdline is its options."""
        opts = re.search(r"(?m)^options (.*)$", self.entry.read_text()).group(1)
        (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-{GB_KV} {opts}\n")

    def adopt(self, what="luks_adopt", rc=0):
        t = self.t
        vols = " ".join(shlex.quote(v) for v in self.vols)
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{self.tab}" LK_CRYPTTAB_INI="{t}/etc/crypttab.initramfs" LK_IMG_DIRS="{t}/boot"
            LK_SDBU_CONF="{t}/no-bootloader" LK_UKI_PRESETS="{t}/etc/mkinitcpio.d" LK_MKI_CONF_D="{t}/etc/mkinitcpio.conf.d"
            LK_DRACUT_CONF="{self.conf}" LK_DRACUT_MODS="{t}/usr/lib/dracut/modules.d" LK_DRACUT_MAIN="{t}/etc/dracut.conf"
            LK_SELINUX_FS="{t}/sys/fs/selinux" LK_SELINUX_CONF="{t}/etc/selinux/config"
            LK_GRUB_DEFAULT="{self.grub}" LK_GB_ENTRIES="{t}/boot/loader/entries" LK_GB_KCMDLINE="{self.kcmd}" LK_GRUBENV="{self.grubenv}"
            UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL={self.label} INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo {self.gen}; }}
            lk_dracut_systemd() {{ true; }}
            lk_mkinitcpio_conf() {{ echo "HOOKS base systemd autodetect block sd-encrypt filesystems fsck"; echo "FILES "; }}
            lk_remake() {{ dracut --force --kver {GB_KV}; }}
            lk_luks_volumes() {{ printf '%s\\n' {vols}; }}
            lk_early() {{ true; }}
            {what}
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def files(self):
        """Every file of the system's (its bytes and mode), BackShot1's own
        record directory and the images aside."""
        out = {}
        for p in sorted((self.t / "etc").rglob("*")) + sorted((self.t / "boot").rglob("*")):
            if p.is_file() and "backshot1" not in p.parts and not p.name.startswith("initramfs-"):
                out[str(p.relative_to(self.t))] = (p.read_bytes(), stat.S_IMODE(p.stat().st_mode))
        return out

    def orig(self, p):
        return self.t / "etc/backshot1/orig" / str(p).replace("/", "%")

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def dracut_calls(self):
        p = self.t / "dracut-calls"
        return p.read_text().splitlines() if p.exists() else []

    def image(self):
        return json.loads((self.t / f"boot/initramfs-{GB_KV}.img").read_text())


GB_OPT = f"rd.luks.options={UUID}=discard,x-initrd.attach"
GB_VG = "nobara_0123456789ab"
GB_WORDS = f"rd.lvm.lv={GB_VG}/root rd.lvm.lv={GB_VG}/swap rd.luks.uuid={UUID} {GB_OPT}"
GB_RESUME = "resume=UUID=99999999-8888-7777-6666-555555555555"


def gb_grub(words=GB_WORDS, bls="true", linux=f"rd.luks.options={UUID}=discard rd.luks.options={OTHER}=discard"):
    return (f"GRUB_DEFAULT='saved'\nGRUB_DISABLE_RECOVERY='true'\nGRUB_DISABLE_SUBMENU='true'\nGRUB_ENABLE_BLSCFG='{bls}'\n"
            f"GRUB_TERMINAL_OUTPUT='console'\nGRUB_TIMEOUT='5'\nGRUB_CMDLINE_LINUX=\"{linux}\"\n"
            f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb {words} splash {GB_RESUME}'\nGRUB_DISTRIBUTOR='Nobara'\n")


def gb_grubenv(kernelopts):
    head = f"# GRUB Environment Block\nsaved_entry={GB_MID}-{GB_KV}\n" + (f"kernelopts={kernelopts}\n" if kernelopts else "") + "boot_success=0\n"
    return (head + "#" * (1024 - len(head))).encode()


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptNix(Tmp):
    """lk_nixos's choice between its own key and the user's, with the
    configuration nix would evaluate given."""

    def nixos(self, key, label="bs1-a100", rec=""):
        t = self.t
        (t / "importer.nix").write_text("./backshot1-luks.nix\n")
        (t / "rec").write_text(rec)
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/rec"
            LK_NIX_IMPORTER="{t}/importer.nix" LK_NIX_MODULE="{t}/backshot1-luks.nix"
            LK_PATH=/backshot1/keys/disk-passphrase BACKUP_LABEL={label}
            LK_KEYSPEC=$LK_PATH:LABEL=$BACKUP_LABEL
            lk_nix_devices() {{ echo "systemd yes"; echo "dev root /dev/disk/by-uuid/{UUID} {key} -"; }}
            lk_nix_eval() {{ echo '"/nix/store/new-initrd"'; }}
            lk_grub_luks() {{ :; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
            lk_nix_check() {{ true; }}
            lk_nixos "/dev/vda2 {UUID} root" ext4
            """)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def test_the_former_drives_key_is_ours(self):
        out = self.nixos(KEYSPEC)
        self.assertIn(f"family N (NixOS, systemd stage 1): root:{UUID}:N", out)
        self.assertIn("/backshot1/keys/disk-passphrase:LABEL=bs1-a100", (self.t / "backshot1-luks.nix").read_text())
        self.assertTrue((self.t / "remakes").exists())

    def test_a_path_the_last_record_names(self):
        # Scripts staged in another directory of the former drive.
        old = "/old/backshot1/keys/disk-passphrase:LABEL=mybig512"
        self.assertIn("family N", self.nixos(old, rec="label=mybig512\npath=/old/backshot1/keys/disk-passphrase\n"))

    def test_the_users_key_stays(self):
        out = self.nixos("/keys/root.key:LABEL=mybig512", rec="label=mybig512\npath=/backshot1/keys/disk-passphrase\n")
        self.assertIn("own: every LUKS volume unlocks with no one typing", out)
        self.assertFalse((self.t / "backshot1-luks.nix").exists())


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptGrubBls(GrubBlsFakes):
    """luks_adopt and luks_off on dracut with GRUB's BLS entries (Nobara 44:
    rd.luks.options=UUID=... on every entry, /etc/kernel/cmdline, GRUB's
    defaults and dracut's kernel_cmdline): family S, those words taken out
    for the adopted volumes only, the originals kept for --luks-off."""

    OPTIONS = f"root=/dev/mapper/{GB_VG}-root ro rd.luks.options={UUID}=discard rd.luks.options={OTHER}=discard quiet rhgb {GB_WORDS} splash {GB_RESUME}"
    TAB = f"# /etc/crypttab\nluks-{UUID} UUID={UUID} none luks,discard,x-initrd.attach\n"
    DCONF = f'add_dracutmodules+=" lvm crypt systemd-cryptsetup "\nadd_drivers+=" dm_snapshot "\nkernel_cmdline+=" {GB_WORDS} "\n'

    def setUp(self):
        super().setUp()
        self.write(self.TAB, gb_grub(), self.OPTIONS + "\n", self.OPTIONS, self.DCONF,
                   gb_grubenv(f"root=/dev/mapper/{GB_VG}-root ro {GB_OPT} quiet"))
        os.chmod(self.grub, 0o644)
        os.chmod(self.grubenv, 0o600)

    @staticmethod
    def stripped(s):
        return s.replace(f" {GB_OPT}", "").replace(f"rd.luks.options={UUID}=discard ", "")

    def test_again_from_another_drive(self):
        # The live A100 (Nobara on LUKS, adopted from mybig512) and the stick
        # bs1-a100: the former drive's key entry is BackShot1's, so it is
        # moved to the new drive, not recorded as the system's own key file.
        before = self.files()
        self.adopt()
        self.boot()
        new = self.other_drive()
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): luks-{UUID}:{UUID}:S", out)
        self.assertIn("family=S\ngenerator=dracut\nlabel=bs1-a100\n", self.rec())
        self.assertEqual(self.tab.read_text(), f"# /etc/crypttab\nluks-{UUID}\tUUID={UUID}\t{new}\tluks,discard,x-initrd.attach,keyfile-timeout=30s\n")
        self.assertIn(f"luks-{UUID}\tUUID={UUID}\t{new}\t", self.image()["etc/crypttab"])
        self.assertEqual(len(self.dracut_calls()), 2)
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.adopt("luks_off")
        self.assertEqual(self.files(), before, "--luks-off still puts back what was there before the first adopt")

    def test_a_system_taken_for_its_own_is_put_right(self):
        # What the fault left: the record says own, and the new label, over a
        # crypttab with the former drive's entry.
        self.adopt()
        self.boot()
        new = self.other_drive("bs1-x13")
        rec = self.t / "etc/backshot1/luks-unlock"
        rec.write_text(f"family=own\ngenerator=dracut\nlabel=bs1-x13\npath=/backshot1/keys/disk-passphrase\nvolumes=''\nown='luks-{UUID}:{UUID}'\n")
        out = self.adopt()
        self.assertIn("family S", out)
        self.assertIn(f"\t{new}\t", self.tab.read_text())

    def test_a_key_file_of_the_users_stays(self):
        # On a drive of the user's own, and one named as the former drive at
        # another path.
        for key in ("/etc/cryptsetup-keys.d/root.key", "/keys/root.key:LABEL=mybig512", "/backshot1/keys/other:LABEL=mybig512",
                    "/backshot1/keys/disk-passphrase:UUID=1234-5678", "/mnt/backshot1/keys/disk-passphrase:LABEL=mybig512"):
            with self.subTest(key=key):
                tab = f"luks-{UUID} UUID={UUID} {key} luks,discard,x-initrd.attach\n"
                self.tab.write_text(tab)
                self.other_drive()
                out = self.adopt()
                self.assertIn("own: every LUKS volume unlocks with no one typing", out)
                self.assertEqual(self.tab.read_text(), tab)

    def test_adopt_rerun_reboot_and_off(self):
        before = self.files()
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): luks-{UUID}:{UUID}:S", out)
        self.assertIn("family=S\n", self.rec())
        self.assertEqual(self.tab.read_text(), f"# /etc/crypttab\nluks-{UUID}\tUUID={UUID}\t{KEYSPEC}\tluks,discard,x-initrd.attach,keyfile-timeout=30s\n")
        # Only the adopted volume's words; OTHER's (no volume here) stay.
        grub = self.grub.read_text()
        self.assertEqual(grub, self.stripped(gb_grub()))
        self.assertIn(f'GRUB_CMDLINE_LINUX="rd.luks.options={OTHER}=discard"\n', grub)
        self.assertIn(f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb rd.lvm.lv={GB_VG}/root rd.lvm.lv={GB_VG}/swap rd.luks.uuid={UUID} splash {GB_RESUME}'\n", grub)
        want = self.stripped(self.OPTIONS)
        self.assertNotIn(f"rd.luks.options={UUID}", want)
        self.assertIn(f"rd.luks.options={OTHER}=discard", want)
        self.assertEqual(self.kcmd.read_text(), want + "\n")
        for e in (self.entry, self.rescue):
            self.assertIn(f"\noptions {want}\n", e.read_text())
        env = self.grubenv.read_bytes()
        self.assertEqual(len(env), 1024)
        self.assertIn(f"\nkernelopts=root=/dev/mapper/{GB_VG}-root ro quiet\n".encode(), env)
        self.assertIn(f"saved_entry={GB_MID}-{GB_KV}\n".encode(), env)
        self.assertTrue(env.endswith(b"#"))
        self.assertEqual(self.dconf.read_text(), self.DCONF.replace(f" {GB_OPT}", ""))
        # Each changed file's original, byte for byte; the image has crypttab
        # and no rd.luks.options in etc/cmdline.d.
        for rel in ("etc/crypttab", "etc/default/grub", "etc/kernel/cmdline", f"boot/loader/entries/{GB_MID}-{GB_KV}.conf",
                    f"boot/loader/entries/{GB_MID}-0-rescue.conf", "boot/grub2/grubenv", "etc/dracut.conf.d/90-nobara-lvm.conf"):
            self.assertEqual(self.orig(self.t / rel).read_bytes(), before[rel][0], rel)
        self.assertEqual(self.dracut_calls(), [f"--force --kver {GB_KV}"])
        img = self.image()
        self.assertIn(f"luks-{UUID}\tUUID={UUID}\t{KEYSPEC}\t", img["etc/crypttab"])
        self.assertNotIn("rd.luks.options", img["etc/cmdline.d/01-default.conf"])
        self.assertIn(f"rd.luks.uuid={UUID}", img["etc/cmdline.d/01-default.conf"])
        self.assertIn(f"initramfs-{GB_KV}.img: ok", out)
        adopted = self.files()
        origs = {p.name: p.read_bytes() for p in (self.t / "etc/backshot1/orig").iterdir()}

        # Again before the reboot (/proc/cmdline still has the words): nothing.
        out = self.adopt()
        self.assertIn("family S", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.files(), adopted)
        self.assertEqual({p.name: p.read_bytes() for p in (self.t / "etc/backshot1/orig").iterdir()}, origs)
        self.assertEqual(len(self.dracut_calls()), 1)

        # And after it.
        self.boot()
        self.assertNotIn(f"rd.luks.options={UUID}", (self.t / "proc-cmdline").read_text())
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.files(), adopted)
        self.assertEqual(len(self.dracut_calls()), 1)

        out = self.adopt("luks_off")
        self.assertIn(f"put back {self.grub}", out)
        self.assertEqual(self.files(), before, "--luks-off puts every file back byte for byte, its mode too")
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertFalse(self.conf.exists())
        self.assertEqual(len(self.dracut_calls()), 2)
        self.assertIn(GB_OPT, self.image()["etc/cmdline.d/01-default.conf"])

    def test_only_the_adopted_volumes_words(self):
        # A second volume on the disk opens with a key file of its own: its
        # rd.luks.options stays, as does the crypttab line.
        self.vols.append(f"/dev/nvme0n1p4 {OWN} luks-{OWN}")
        own = f"luks-{OWN} UUID={OWN} /etc/cryptsetup-keys.d/own.key luks\n"
        self.tab.write_text(self.TAB + own)
        self.grub.write_text(gb_grub(words=f"{GB_WORDS} rd.luks.options={OWN}=discard"))
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): luks-{UUID}:{UUID}:S; own: luks-{OWN}:{OWN}", out)
        grub = self.grub.read_text()
        self.assertNotIn(f"rd.luks.options={UUID}", grub)
        self.assertIn(f"rd.luks.uuid={UUID} rd.luks.options={OWN}=discard splash", grub)
        self.assertIn(f"rd.luks.options={OTHER}=discard", grub)
        self.assertTrue(self.tab.read_text().endswith(own))

    def test_files_put_back_since_the_boot(self):
        # The running command line has none (booted from stripped entries),
        # the files have them again: they're read too, and taken out.
        (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz-{GB_KV} root=/dev/mapper/{GB_VG}-root ro quiet\n")
        out = self.adopt()
        self.assertIn("family S", out)
        self.assertNotIn(f"rd.luks.options={UUID}", self.grub.read_text() + self.entry.read_text() + self.kcmd.read_text())

    def test_refusals_stay_attended(self):
        cases = [
            ("options crypttab lacks", lambda: self.tab.write_text(f"luks-{UUID} UUID={UUID} none luks\n"),
             f"rd.luks.options={UUID}=discard,x-initrd.attach on the command line gives luks-{UUID} options its crypttab line (luks) lacks"),
            ("a key", lambda: self.grub.write_text(gb_grub(words=f"{GB_WORDS} rd.luks.key={UUID}=/k")),
             f"rd.luks.key={UUID}=/k on the command line would override crypttab"),
            ("every volume's options", lambda: self.grub.write_text(gb_grub(words=f"{GB_WORDS} rd.luks.options=discard")),
             "rd.luks.options=discard on the command line would override crypttab"),
            ("crypttab off", lambda: self.kcmd.write_text(self.OPTIONS + " rd.luks.crypttab=no\n"),
             "rd.luks.crypttab=no on the command line"),
        ]
        for name, setup, why in cases:
            with self.subTest(name):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.setUp_files()
                setup()
                before = self.files()
                out = self.adopt()
                self.assertIn(why, out)
                self.assertIn("family=A\n", self.rec())
                self.assertEqual(self.files(), before, "nothing changes")
                self.assertEqual(self.dracut_calls(), [])

    def setUp_files(self):
        self.write(self.TAB, gb_grub(), self.OPTIONS + "\n", self.OPTIONS, self.DCONF,
                   gb_grubenv(f"root=/dev/mapper/{GB_VG}-root ro {GB_OPT} quiet"))
        self.conf.unlink(missing_ok=True)

    def test_not_grub_bls_or_not_dracut_as_before(self):
        cases = [
            ("BLSCFG false", lambda: self.grub.write_text(gb_grub(bls="false")), "dracut"),
            ("no /etc/default/grub", lambda: self.grub.unlink(), "dracut"),
            ("mkinitcpio", lambda: None, "mkinitcpio"),
        ]
        for name, setup, gen in cases:
            with self.subTest(name):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.setUp_files()
                setup()
                self.gen = gen
                before = self.files()
                out = self.adopt()
                self.assertIn("would override crypttab (the boot loader's entry or GRUB's", out)
                self.assertIn("family=A\n", self.rec())
                self.assertEqual(self.files(), before)
                self.assertEqual(self.dracut_calls(), [])

    def test_no_override_is_plain_s(self):
        # Fedora's anaconda: rd.luks.uuid alone.  Only crypttab changes.
        plain = f"root=/dev/mapper/{GB_VG}-root ro rd.luks.uuid=luks-{UUID} rhgb quiet"
        self.write(self.TAB, gb_grub(words=f"rd.luks.uuid=luks-{UUID}", linux=""), plain + "\n", plain,
                   'add_dracutmodules+=" crypt "\n', gb_grubenv(""))
        before = self.files()
        out = self.adopt()
        self.assertIn("family S (initramfs: dracut)", out)
        changed = {k for k, v in self.files().items() if before.get(k) != v}
        self.assertEqual(changed, {"etc/crypttab", "etc/dracut.conf.d/90-backshot1.conf"})
        self.assertEqual([p.name for p in (self.t / "etc/backshot1/orig").iterdir()], [str(self.tab).replace("/", "%")])

    def test_luks_off_leaves_a_removed_kernels_entry_out(self):
        before = self.files()
        self.adopt()
        self.rescue.unlink()
        out = self.adopt("luks_off")
        self.assertIn(f"left out {self.rescue}", out)
        self.assertFalse(self.rescue.exists())
        self.assertEqual(self.entry.read_bytes(), before[str(self.entry.relative_to(self.t))][0])
        self.assertFalse((self.t / "etc/backshot1").exists())


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class GrubBlsDrop(Tmp):
    """lk_gb_drop: rd.luks.options=UUID=... out of the command-line lines,
    for those UUIDs only, everything else byte for byte."""

    def drop(self, kind, text, *uuids):
        f = self.t / "f"
        f.write_text(text)
        r = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"; lk_gb_drop "$@"', "x", str(f), kind, *uuids],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_grub_lines(self):
        o = f"rd.luks.options={UUID}=discard"
        cases = [
            (f"GRUB_CMDLINE_LINUX='{o}'\n", "GRUB_CMDLINE_LINUX=''\n"),
            (f"GRUB_CMDLINE_LINUX=\"{o} quiet\"\n", 'GRUB_CMDLINE_LINUX="quiet"\n'),
            (f"export GRUB_CMDLINE_LINUX=\"a {o} b\"\n", 'export GRUB_CMDLINE_LINUX="a b"\n'),
            (f"GRUB_CMDLINE_LINUX_DEFAULT='a\t{o}'\n", "GRUB_CMDLINE_LINUX_DEFAULT='a'\n"),
            (f"GRUB_CMDLINE_LINUX='a {o} {o.upper().replace('RD.LUKS.OPTIONS', 'rd.luks.options')} luks.options={UUID}=x b'\n",
             "GRUB_CMDLINE_LINUX='a b'\n"),
            (f"GRUB_CMDLINE_LINUX='rd.luks.options={OTHER}=discard rd.luks.options=discard x{o}'\n",
             f"GRUB_CMDLINE_LINUX='rd.luks.options={OTHER}=discard rd.luks.options=discard x{o}'\n"),
            (f"#GRUB_CMDLINE_LINUX='{o}'\nGRUB_TIMEOUT=5 # {o}\n", f"#GRUB_CMDLINE_LINUX='{o}'\nGRUB_TIMEOUT=5 # {o}\n"),
        ]
        for text, want in cases:
            with self.subTest(text):
                self.assertEqual(self.drop("grub", text, UUID), want)

    def test_other_kinds(self):
        o = f"rd.luks.options={UUID}=discard"
        self.assertEqual(self.drop("cmdline", f"{o} root=x ro\n", UUID), "root=x ro\n")
        self.assertEqual(self.drop("entry", f"title x\noptions root=x {o} ro\nlinux /{o}\n", UUID),
                         f"title x\noptions root=x ro\nlinux /{o}\n")
        self.assertEqual(self.drop("grubenv", f"# GRUB Environment Block\nkernelopts=root=x {o}\n####", UUID),
                         "# GRUB Environment Block\nkernelopts=root=x\n####\n")
        self.assertEqual(self.drop("dracut", f'kernel_cmdline+=" {o} "\nadd_drivers+=" {o} "\n', UUID),
                         f'kernel_cmdline+=" "\nadd_drivers+=" {o} "\n')
        self.assertEqual(self.drop("cmdline", f"a rd.luks.options={OWN}=x {o}\n", UUID, OWN), "a\n")


GUIX_UUID = "a8aa9f20-5064-4dfd-b286-07e35e0767b0"
GUIX_HEX = GUIX_UUID.replace("-", "")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class EvidenceGuix(GrubFakes):
    """Family G (Guix System): GRUB itself opens /boot's volume, with the
    drive's key by BackShot1's script, which writes how into the ESP's
    environment block; unlock_mode takes that, not GRUB's prompt."""

    def setUp(self):
        super().setUp()
        self.findmnt()
        self.grub_on("/dev/mapper/cryptroot[/@]")
        (self.lsblk / "cryptroot").write_text("cryptroot\nvda3\nvda\n")
        (self.t / "etc/default/grub").unlink()
        self.esp = self.t / "esp"
        (self.esp / "EFI/Guix").mkdir(parents=True)
        self.rec = self.t / "luks-unlock"
        self.rec.write_text(f"family=G\ngenerator=guix\nvolumes='cryptroot:{GUIX_UUID}:G'\nown=''\nreason=''\nesp='{self.esp}'\n")

    def env_block(self, *lines):
        b = ("# GRUB Environment Block\n" + "".join(l + "\n" for l in lines)).encode()
        (self.esp / "EFI/Guix/backshot1.env").write_bytes(b + b"#" * (1024 - len(b)))

    def mode(self):
        lib = functions(BS1 / "bs1-common", "luks_rec", "unlock_how", "grub_luks_boot", "grub_luks_reason", "unlock_mode")
        script = (f'LUKS_REC="{self.rec}" UNLOCK_MARK="{self.t}/mark" GUIX_UNLOCK_ENV=EFI/Guix/backshot1.env {self.grub_vars()}\n{lib}\n'
                  'luks_names() { printf "%s" cryptroot; }\nzfs_passphrase_roots() { :; }\nunlock_mode vda')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_drive(self):
        self.env_block(f"bs1_how_{GUIX_HEX}=drive")
        out = self.mode()
        self.assertTrue(out.startswith("drive: the backup drive's key opened every typed volume at this boot (family G)"), out)
        self.assertEqual(out.splitlines()[1:], ["  cryptroot drive"])

    def test_typed_or_no_block(self):
        self.env_block(f"bs1_how_{GUIX_HEX}=typed")
        out = self.mode()
        self.assertTrue(out.startswith("attended: cryptroot was typed at this boot"), out)
        self.assertEqual(out.splitlines()[1:], ["  cryptroot typed"])
        (self.esp / "EFI/Guix/backshot1.env").unlink()
        self.assertEqual(self.mode().splitlines()[1:], ["  cryptroot typed"])
        # Another volume's word doesn't count.
        self.env_block("bs1_how_00000000000040008000000000000000=drive")
        self.assertEqual(self.mode().splitlines()[1:], ["  cryptroot typed"])

    def test_other_families_keep_grubs_prompt(self):
        # The same GRUB with a record of another family: attended, as before.
        self.env_block(f"bs1_how_{GUIX_HEX}=drive")
        self.rec.write_text(self.rec.read_text().replace("family=G", "family=own"))
        self.assertTrue(self.mode().startswith("attended: GRUB asks for the passphrase of cryptroot before Linux"))


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class GuixPieces(Tmp):
    """Family G's pieces: the initrd's key cpio, the ESP's environment block,
    the prefix read from Guix's image, the image script (run with a fake
    grub-mkimage) and the configuration module."""

    def sh(self, expr, rc=0):
        script = f'here="{BS1}"; . "{BS1}/bs1-luks"\nBACKUP_LABEL=mybig512 LK_PATH=/backshot1/keys/disk-passphrase\n{expr}'
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stderr + r.stdout)
        return r.stdout

    def test_cpio_holds_the_key(self):
        key = self.t / "key"
        key.write_bytes(b"Pass1234word")
        self.sh(f'lk_guix_cpio "{key}" "{self.t}/k.cpio"')
        b = (self.t / "k.cpio").read_bytes()
        self.assertEqual(len(b) % 512, 0)
        self.assertEqual(b[:6], b"070701")
        n, size, mode = int(b[94:102], 16), int(b[54:62], 16), int(b[14:22], 16)
        self.assertEqual(b[110:110 + n], b"backshot1-luks.key\0")
        off = 110 + n + (-(110 + n) % 4)
        self.assertEqual((b[off:off + size], mode), (b"Pass1234word", 0o100400))
        self.assertIn(b"TRAILER!!!\0", b)
        if shutil.which("cpio"):
            r = subprocess.run(["cpio", "-it"], input=b, capture_output=True)
            self.assertEqual(r.stdout.split(), [b"backshot1-luks.key"], r.stderr)

    def test_env_block(self):
        self.sh(f'lk_guix_env "{self.t}/e"')
        b = (self.t / "e").read_bytes()
        self.assertEqual(len(b), 1024)
        self.assertTrue(b.startswith(b"# GRUB Environment Block\n#") and set(b[25:]) == {ord("#")})

    def test_prefix(self):
        img = self.t / "grubx64.efi"
        img.write_bytes(b"MZ\0junk cryptomount -u " + GUIX_UUID.encode() + b"\0(cryptouuid/" + GUIX_HEX.encode() + b")/@/boot/grub\0\0tail")
        self.assertEqual(self.sh(f'lk_guix_prefix "{img}"'), f"(cryptouuid/{GUIX_HEX})/@/boot/grub\n")
        img.write_bytes(b"MZ\0(,gpt3)/boot/grub\0")
        self.sh(f'lk_guix_prefix "{img}"', rc=1)
        # BackShot1's own image: the memdisk script's line, its prefix module
        # "(memdisk)/boot/grub" (and cryptodisk.mod's bare "cryptouuid/").
        img.write_bytes(b"MZ\0cryptouuid/\0(memdisk)/boot/grub\0x\nset prefix='(cryptouuid/" + GUIX_HEX.encode() + b")/@/boot/grub'\nconfigfile")
        self.assertEqual(self.sh(f'lk_guix_prefix "{img}"'), f"(cryptouuid/{GUIX_HEX})/@/boot/grub\n")
        img.write_bytes(b"MZ\0(memdisk)/boot/grub\0")
        self.sh(f'lk_guix_prefix "{img}"', rc=1)

    def test_image_script(self):
        prefix = f"(cryptouuid/{GUIX_HEX})/@/boot/grub"
        text = self.sh(f'lk_guix_image_sh "{prefix}" {GUIX_HEX}')
        (self.t / "grub-image").write_text(text)
        self.assertEqual(subprocess.run(["sh", "-n", str(self.t / "grub-image")]).returncode, 0)
        # A fake GRUB whose grub-mkimage puts its arguments, the embedded
        # configuration and the memdisk's script into the "image".
        grub = self.t / "grub"
        (grub / "bin").mkdir(parents=True)
        exe(grub / "bin/grub-mkimage", textwrap.dedent("""\
            #!/bin/sh
            o= c= m=; args="$*"
            while [ $# -gt 0 ]; do case $1 in -o) o=$2; shift ;; -c) c=$2; shift ;; -m) m=$2; shift ;; esac; shift; done
            { echo "ARGS $args"; cat "$c"; tar -xOf "$m" backshot1.cfg; } >"$o"
            """))
        esp = self.t / "esp"
        (esp / "EFI/Guix").mkdir(parents=True)
        (esp / "EFI/Guix/grubx64.efi").write_bytes(b"Guix's own")
        r = subprocess.run(["sh", str(self.t / "grub-image"), str(grub), str(esp)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        img = (esp / "EFI/Guix/grubx64.efi").read_text()
        self.assertIn(f"-p {prefix} ", img)
        self.assertIn("-O x86_64-efi", img)
        for mod in ("normal", "memdisk", "loadenv", "cryptodisk", "luks", "luks2", "xfs", "ext2", "search_label"):
            self.assertIn(f" {mod} ", img + " ", mod)
        self.assertIn("normal (memdisk)/backshot1.cfg\n", img)
        cfg = img.split("normal (memdisk)/backshot1.cfg\n", 1)[1]
        self.assertEqual(cfg.splitlines(), [
            "# BackShot1 (bs1-adopt): the backup drive's key, else the prompt.  TESTBED ONLY.",
            "set bs1_drive=",
            "search --no-floppy --label --set=bs1_drive mybig512",
            f"set bs1_how_{GUIX_HEX}=typed",
            'if [ -n "$bs1_drive" ]; then',
            f'  if cryptomount -k "($bs1_drive)/backshot1/keys/disk-passphrase" -u {GUIX_HEX}; then set bs1_how_{GUIX_HEX}=drive; fi',
            "fi",
            f"cryptomount -u {GUIX_HEX}",
            f'save_env -f "$cmdpath/backshot1.env" bs1_how_{GUIX_HEX}',
            # grub-mkimage's -p gives way to "(memdisk)/boot/grub" in an
            # image with a memdisk (GRUB 2.12): the script sets the real one,
            # which also makes normal read its module lists from it.
            f"set prefix='{prefix}'",
            'configfile "$prefix/grub.cfg"',
        ])
        # The second bs1-adopt reads the prefix back from this image.
        (self.t / "ours.efi").write_bytes(b"MZ\0(memdisk)/boot/grub\0cryptouuid/\0" + img.encode())
        self.assertEqual(self.sh(f'lk_guix_prefix "{self.t / "ours.efi"}"'), prefix + "\n")
        env = (esp / "EFI/Guix/backshot1.env").read_bytes()
        self.assertEqual((len(env), env[:24]), (1024, b"# GRUB Environment Block"))
        # A second run keeps the block GRUB has written.
        (esp / "EFI/Guix/backshot1.env").write_bytes(b"# GRUB Environment Block\nbs1_how_x=drive\n".ljust(1024, b"#"))
        subprocess.run(["sh", str(self.t / "grub-image"), str(grub), str(esp)], check=True, capture_output=True)
        self.assertIn(b"bs1_how_x=drive", (esp / "EFI/Guix/backshot1.env").read_bytes())
        self.assertFalse((esp / "EFI/Guix/grubx64.efi.bs1").exists())
        # No image to replace: it fails, and writes nothing.
        (esp / "EFI/Guix/grubx64.efi").unlink()
        self.assertNotEqual(subprocess.run(["sh", str(self.t / "grub-image"), str(grub), str(esp)], capture_output=True).returncode, 0)
        self.assertFalse((esp / "EFI/Guix/grubx64.efi").exists())

    def test_module(self):
        scm = self.sh('lk_guix_scm /@/etc/backshot1/luks-key.cpio cryptroot crypthome')
        self.assertIn("(define bs1-targets '(\"cryptroot\" \"crypthome\"))", scm)
        self.assertIn('(extra-initrd "/@/etc/backshot1/luks-key.cpio")', scm)
        self.assertIn('(arguments (cons* #:key-file "/backshot1-luks.key"', scm)
        self.assertIn('(system* "/bin/sh" "/etc/backshot1/grub-image" bootloader esp)', scm)
        self.assertIn("(#$(bootloader-installer grub-efi-bootloader) bootloader efi-dir mount-point)", scm)
        code = "\n".join(l.split(";;")[0] for l in scm.splitlines())
        self.assertEqual(code.count("("), code.count(")"))


# pe()'s own source, for the fake objcopy.
import inspect  # noqa: E402
PE_SRC = "import struct\n" + inspect.getsource(pe)


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptBsd(Tmp):
    """luks_adopt on FreeBSD (freebsd-bs1.md, D7): GELIBOOT or a passphrase
    provider rc.d/geli attaches is attended, key files alone own, with a
    record; the boot pool's (geli -b, no GELIBOOT) family F, with local.lua;
    ZFS encryption alone, attended with none; the drive's key must open what
    asks; and --luks-off takes it all away."""

    def setUp(self):
        super().setUp()
        self.here = self.t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        (self.here / "keys/disk-passphrase").write_text("s3cret")

    def adopt(self, providers="", zfs="", key_ok=True, what="luks_adopt", rc=0):
        t = self.t
        script = textwrap.dedent(f"""\
            . "{BS1}/bs1-luks"
            OSTYPE=freebsd15.0
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            here="{self.here}" BACKUP_LABEL=BS1BSD INTERNAL_SERIAL=S1
            internal_disk() {{ echo nda0; }}
            geli_providers() {{ printf '%s' {shlex.quote(providers)}; }}
            zfs_passphrase_roots() {{ printf '%s' {shlex.quote(zfs)}; }}
            geli_key_test() {{ echo "key-test $*" >>"{t}/key-tests"; {"true" if key_ok else "echo \"the drive's key doesn't open the GELI provider nda0p3\"; false"}; }}
            lk_luks_volumes() {{ echo "Linux path taken" >&2; exit 9; }}
            lk_remake() {{ echo "remade $1" >>"{t}/remakes"; }}
            GELI_REC="{t}/etc/backshot1/geli-unlock" LK_BSD_LUA="{t}/boot/lua/local.lua"
            lk_bsd_plain_boot() {{ true; }}
            geli_keyfiles() {{ [ "$1" != nda0p4 ] || echo /boot/encryption.key; }}
            """) + f"\n{what}\n"
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def test_nothing_encrypted(self):
        out = self.adopt()
        self.assertIn("no GELI provider or ZFS encryption on nda0: nothing to do", out)
        self.assertFalse((self.t / "etc").exists())

    def test_zfs_alone_is_attended_without_a_record(self):
        out = self.adopt(zfs="zroot\n")
        self.assertIn("ZFS native encryption on nda0 (zroot), no GELI: attended; nothing changes", out)
        self.assertFalse((self.t / "etc").exists())

    def test_geliboot_is_attended_and_off_removes_the_record(self):
        out = self.adopt(providers="nda0p3 128 289000\n")
        self.assertIn("the drive's key opens every GELI provider on nda0 that asks: nda0p3", out)
        self.assertIn("A: the loader asks for the passphrase of the GELIBOOT provider nda0p3; nothing else changes", out)
        self.assertEqual((self.t / "key-tests").read_text(), f"key-test nda0 {self.here}/keys/disk-passphrase\n")
        rec = self.rec()
        for line in ("family=A", "generator=geli", "label=BS1BSD", "fstype=ufs", "volumes=''", "own=''"):
            self.assertIn(line + "\n", rec)
        self.assertIn("reason='the loader asks for the passphrase of the GELIBOOT provider nda0p3'", rec)
        self.assertNotIn("wrote", self.adopt(providers="nda0p3 128 289000\n"))
        out = self.adopt(what="luks_off")
        self.assertIn("removed", out)
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertFalse((self.t / "remakes").exists(), "nothing to remake on FreeBSD")

    def test_a_provider_rc_attaches_is_attended(self):
        out = self.adopt(providers="nda0p2 0 289000\nnda0p4 128 289000\n")
        self.assertIn("A: the loader asks for the passphrase of the GELIBOOT provider nda0p4; nda0p2 isn't attached by the kernel "
                      "at boot (no geli -b): rc.d/geli asks, which the loader's key doesn't answer; nothing else changes", out)

    def test_bootpool_layout_is_family_f_and_off_removes_it(self):
        (self.t / "boot/lua").mkdir(parents=True)
        out = self.adopt(providers="nda0p4 2 289000\n")
        self.assertIn("F: the loader's local.lua reads the passphrase of nda0p4 from the lane drive (BS1BSD)", out)
        self.assertIn("family=F\n", self.rec())
        self.assertIn("volumes='nda0p4'\n", self.rec())
        self.assertIn("keyfiles='/boot/encryption.key'", (self.t / "etc/backshot1/geli-unlock").read_text())
        mark = (self.here / "keys/loader-mark").read_text().strip()
        self.assertIn(f'local mark = "{mark}"', (self.t / "boot/lua/local.lua").read_text())
        self.assertNotIn("wrote", self.adopt(providers="nda0p4 2 289000\n"))
        out = self.adopt(what="luks_off")
        self.assertIn("removed", out)
        self.assertFalse((self.t / "boot/lua/local.lua").exists())
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertFalse((self.t / "remakes").exists(), "nothing to remake on FreeBSD")
        # The drive's mark stays: the next adopt reads it again.
        self.assertEqual((self.here / "keys/loader-mark").read_text().strip(), mark)

    def test_key_files_alone_are_own(self):
        out = self.adopt(providers="nda0p3 0 -1\n")
        self.assertIn("own: every GELI provider opens with no one typing (key files only)", out)
        self.assertFalse((self.t / "key-tests").exists())
        self.assertIn("own='nda0p3'\n", self.rec())

    def test_own_geli_with_zfs_encryption_is_attended(self):
        out = self.adopt(providers="nda0p3 0 -1\n", zfs="zroot\n")
        self.assertIn("A: every GELI provider opens with no one typing (key files only); ZFS native encryption asks for zroot", out)

    def test_wrong_key_changes_nothing(self):
        out = self.adopt(providers="nda0p3 128 289000\n", key_ok=False, rc=1)
        self.assertIn("the drive's key doesn't open the GELI provider nda0p3", out)
        self.assertFalse((self.t / "etc").exists())

    def test_no_key_changes_nothing(self):
        (self.here / "keys/disk-passphrase").unlink()
        out = self.adopt(providers="nda0p3 128 289000\n", rc=1)
        self.assertIn("need the passphrase in", out)
        self.assertFalse((self.t / "etc").exists())

    def test_skipped(self):
        r = subprocess.run([BASH, "-c", f'. "{BS1}/bs1-luks"; OSTYPE=freebsd15.0; BS1_LUKS=no luks_adopt'],
                           capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0)
        self.assertIn("skipped (BS1_LUKS=no)", r.stdout)


# systemd-gpt-auto-generator (bs1-luks lk_ga_*, docs/design/centos.md
# "Rehearsal 2"): EL10's Standard Partition disk, as rehearsal 2's was.
GA_HOME = "933ac7e1-2eb4-4f13-b844-0e14e2aef915"
GA_SRV = "3b8f8425-20e0-4f3b-907f-1a25a76f98e8"
GA_DATA = "0fc63daf-8483-4772-8e79-3d69d8477de4"
GA_PARTS = {1: "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", 2: GA_DATA, 3: "4f68bce3-e8cd-4db1-96e7-fbcaf984b709",
            4: GA_DATA, 5: GA_HOME}
GA_R, GA_S, GA_H = UUID, OTHER, "33333333-4444-4555-8666-777777777777"


class GptAutoFakes(Tmp):
    """A fake sysfs (LK_SYS_BLOCK), lsblk, findmnt, generator directory and
    SystemdOptions EFI variable for lk_ga_*: the disk nvme0n1 with GA_PARTS,
    / on luks-R (dm-0) over nvme0n1p3."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.gens = t / "gens"
        self.gens.mkdir()
        exe(self.gens / "systemd-gpt-auto-generator", "#!/bin/sh\n")
        self.cmdline = t / "proc-cmdline"
        self.cmdline.write_text("BOOT_IMAGE=(hd0,gpt2)/vmlinuz root=UUID=x ro rd.luks.uuid=luks-R rhgb quiet\n")
        self.efi = t / "SystemdOptions"
        self.dev = t / "sys/devices"
        self.blk = t / "sys/class/block"
        self.blk.mkdir(parents=True)
        self.lsblk = t / "lsblk"
        self.lsblk.mkdir()
        self.disk("nvme0n1", GA_PARTS)
        self.dm("luks-R", "nvme0n1p3")
        self.root("/dev/mapper/luks-R xfs fs-r")
        exe(self.bin / "lsblk", f'#!/bin/sh\n# lsblk -dnro COLUMN /dev/NAME\ncat "{self.lsblk}/${{3##*/}}.$2" 2>/dev/null\n')
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1 $2" in
            "-no TARGET") echo "{t}/drive" ;;
            "-no SOURCE") echo /dev/sdb1 ;;
            "-no FSTYPE") echo xfs ;;
            "-nvro SOURCE,FSTYPE,UUID") [ "$4" = / ] && cat "{t}/root-mount" ;;
            esac
            exit 0
            """))
        exe(self.bin / "systemd-detect-virt", "#!/bin/sh\nexit 1\n")
        # / is on /dev/mapper/luks-R, not there: it resolves to itself.
        exe(self.bin / "readlink", READLINK)

    def disk(self, name, parts, pttype="gpt", flags=None):
        d = self.dev / name
        d.mkdir(parents=True)
        (self.blk / name).symlink_to(os.path.relpath(d, self.blk))
        (self.lsblk / f"{name}.PTTYPE").write_text(pttype + "\n")
        for n, ty in parts.items():
            p = f"{name}{'p' if name[-1].isdigit() else ''}{n}"
            (d / p).mkdir()
            (d / p / "partition").write_text(f"{n}\n")
            (self.blk / p).symlink_to(os.path.relpath(d / p, self.blk))
            (self.lsblk / f"{p}.PARTTYPE").write_text(ty + "\n")
            (self.lsblk / f"{p}.PARTFLAGS").write_text(((flags or {}).get(n, "")) + "\n")

    def dm(self, name, *slaves):
        d = self.dev / "virtual" / name
        (d / "slaves").mkdir(parents=True)
        (self.blk / name).symlink_to(os.path.relpath(d, self.blk))
        for sl in slaves:
            (d / "slaves" / sl).symlink_to(os.path.relpath((self.blk / sl).resolve(), d / "slaves"))

    def root(self, line):
        (self.t / "root-mount").write_text(line + "\n")

    def ga_env(self):
        t = self.t
        return (f'LK_GA_GENS="{t}/run-gens {self.gens}" LK_GA_EFI_OPTIONS="{self.efi}" LK_GA_VOLATILE="{t}/volatile-root" '
                f'LK_SYS_BLOCK="{self.blk}" LK_SYS_BTRFS="{t}/sys/fs/btrfs" LK_CMDLINE="{self.cmdline}" '
                f'LK_GA_REFS="{t}/etc/fstab {t}/etc/kdump.conf {t}/etc/dracut.conf.d {t}/etc/default/grub {t}/etc/kernel/cmdline '
                f'{t}/boot/loader/entries {t}/etc/systemd/system"\n')

    def efi_options(self, text):
        """SystemdOptions as proc_cmdline_parse() reads it: PID 1's one-line
        copy in /run/systemd/efivars (none under Secure Boot)."""
        self.efi.write_text(text + "\n")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class GptAutoName(GptAutoFakes):
    """lk_ga_name DEV: the name systemd-gpt-auto-generator (systemd 257)
    opens a LUKS partition under in the booted system, or none."""

    def name(self, dev="/dev/nvme0n1p5", init="systemd"):
        script = f'. "{BS1}/bs1-luks"\n{self.ga_env()}init={init}\nlk_ga_name "$1"'
        r = subprocess.run([BASH, "-c", script, "x", dev], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.stderr, "")
        return r.stdout.strip() if r.returncode == 0 else None

    def test_el10_home_is_home(self):
        self.assertEqual(self.name(), "home")
        self.assertIsNone(self.name("/dev/nvme0n1p3"), "the root's is gpt-auto's only in the initrd")
        self.assertIsNone(self.name("/dev/nvme0n1p4"), "Linux data: not gpt-auto's")

    def test_srv(self):
        (self.lsblk / "nvme0n1p4.PARTTYPE").write_text(GA_SRV.upper() + "\n")
        self.assertEqual(self.name("/dev/nvme0n1p4"), "srv")

    def test_the_command_line(self):
        base = self.cmdline.read_text().strip()
        for words, want in (("systemd.gpt_auto=0", None), ("systemd.gpt_auto=No", None), ("systemd.gpt_auto=off", None),
                            ("systemd.gpt_auto=0 systemd.gpt_auto", "home"), ("systemd.gpt_auto=0 systemd.gpt_auto=1", "home"),
                            ("systemd.gpt_auto=false systemd.gpt_auto=bogus", None),
                            ("systemd.gpt_auto=yes", "home"), ('"systemd.gpt_auto=0"', None),
                            # rd.* counts in the initrd only, which finds no /home.
                            ("rd.systemd.gpt_auto=0", "home"), ("rd.systemd.gpt_auto=0 systemd.gpt_auto=0", None)):
            with self.subTest(words):
                self.cmdline.write_text(f"{base} {words}\n")
                self.assertEqual(self.name(), want)

    def test_the_efi_variable_then_the_command_line(self):
        self.efi_options("quiet systemd.gpt_auto=0")
        self.assertIsNone(self.name())
        self.cmdline.write_text(self.cmdline.read_text().strip() + " systemd.gpt_auto=1\n")
        self.assertEqual(self.name(), "home")

    def test_the_efi_variables_cache_not_efivarfs(self):
        # bs1-luks reads PID 1's cache; under Secure Boot PID 1 writes none,
        # and the variable itself (efivarfs: attributes, UTF-16) is ignored.
        src = (BS1 / "bs1-luks").read_text()
        self.assertIn("LK_GA_EFI_OPTIONS=/run/systemd/efivars/SystemdOptions-8cf2644b-4b0b-428f-9387-6d876050dc67\n", src)
        self.assertFalse(self.efi.exists())
        self.assertEqual(self.name(), "home")

    def test_masked_missing_or_not_systemd(self):
        self.assertIsNone(self.name(init="sysv"))
        (self.t / "run-gens").mkdir()
        (self.t / "run-gens/systemd-gpt-auto-generator").symlink_to("/dev/null")
        self.assertIsNone(self.name(), "masked in /run by /dev/null")
        (self.t / "run-gens/systemd-gpt-auto-generator").unlink()
        (self.t / "run-gens/systemd-gpt-auto-generator").write_text("")
        self.assertIsNone(self.name(), "masked by an empty file")
        shutil.rmtree(self.t / "run-gens")
        (self.gens / "systemd-gpt-auto-generator").unlink()
        self.assertIsNone(self.name(), "no generator")

    def test_in_a_container(self):
        exe(self.bin / "systemd-detect-virt", "#!/bin/sh\n[ \"$1\" = -cq ]\n")
        self.assertIsNone(self.name())

    def test_another_disk_than_the_roots(self):
        self.disk("sda", {1: GA_HOME})
        self.assertIsNone(self.name("/dev/sda1"))
        # Unless the root is there.
        self.dm("luks-B", "sda1")
        self.root("/dev/mapper/luks-B xfs fs-b")
        self.assertEqual(self.name("/dev/sda1"), "home")
        self.assertIsNone(self.name())

    def test_the_roots_disk(self):
        # A root on a plain partition, on btrfs of one device or of two, on
        # LVM over LUKS (one level down is still a dm device), over two
        # disks; /run/systemd/volatile-root.
        self.root("/dev/nvme0n1p3 xfs fs")
        self.assertEqual(self.name(), "home")
        (self.t / "sys/fs/btrfs/fsb/devices/nvme0n1p3").mkdir(parents=True)
        self.root("/dev/nvme0n1p3 btrfs fsb")
        self.assertEqual(self.name(), "home")
        (self.t / "sys/fs/btrfs/fsb/devices/sda1").mkdir()
        self.assertIsNone(self.name())
        self.dm("vg-root", "luks-R")
        self.root("/dev/mapper/vg-root xfs fs")
        self.assertIsNone(self.name())
        self.disk("sda", {1: GA_DATA})
        self.dm("md-root", "nvme0n1p3", "sda1")
        self.root("/dev/mapper/md-root xfs fs")
        self.assertIsNone(self.name())
        self.root("tmpfs tmpfs x")
        self.assertIsNone(self.name())
        (self.t / "volatile-root").symlink_to(self.blk / "nvme0n1p3")
        self.assertEqual(self.name(), "home")

    def test_mbr_or_noauto_or_not_the_first(self):
        (self.lsblk / "nvme0n1.PTTYPE").write_text("dos\n")
        self.assertIsNone(self.name())
        (self.lsblk / "nvme0n1.PTTYPE").write_text("gpt\n")
        (self.lsblk / "nvme0n1p5.PARTFLAGS").write_text("0x8000000000000000\n")
        self.assertIsNone(self.name(), "no-auto")
        (self.lsblk / "nvme0n1p5.PARTFLAGS").write_text("0x1000000000000000\n")
        self.assertEqual(self.name(), "home", "read-only alone")
        (self.lsblk / "nvme0n1p4.PARTTYPE").write_text(GA_HOME + "\n")
        self.assertIsNone(self.name(), "p4 is the first /home")
        self.assertEqual(self.name("/dev/nvme0n1p4"), "home")
        (self.lsblk / "nvme0n1p4.PARTFLAGS").write_text("0x8000000000000001\n")
        self.assertEqual(self.name(), "home", "p4 is no-auto, so p5 is the first")


# EL10's crypttab and command line (as test_centos_bootstrap's), on GA_PARTS:
# / on p3, the swap on p4 (Linux data), /home on p5 (Linux /home).
GA_KDUMP = "x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-"
GA_TAB = (f"luks-{GA_R} UUID={GA_R} none discard,{GA_KDUMP}{GA_R}\n"
          f"luks-{GA_H} UUID={GA_H} none discard\nluks-{GA_S} UUID={GA_S} none discard\n")
GA_OPTIONS = (f"root=UUID=0a1b2c3d-0000-4000-8000-000000000001 ro crashkernel=2G-64G:256M,64G-:512M "
              f"resume=UUID=0a1b2c3d-0000-4000-8000-000000000002 rd.luks.uuid=luks-{GA_R} rd.luks.uuid=luks-{GA_S} rhgb quiet")
GA_ADOPTED = (f"luks-{GA_R}\tUUID={GA_R}\t{KEYSPEC}\tdiscard,{GA_KDUMP}{GA_R},keyfile-timeout=30s\n"
              f"home\tUUID={GA_H}\t{KEYSPEC}\tdiscard,keyfile-timeout=30s\n"
              f"luks-{GA_S}\tUUID={GA_S}\t{KEYSPEC}\tdiscard,keyfile-timeout=30s\n")


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class AdoptGptAuto(GptAutoFakes, GrubBlsFakes):
    """luks_adopt and luks_off on CentOS Stream 10's Standard Partition
    install (rehearsal 2): / and the swap early, /home late on a Linux /home
    partition, which systemd-gpt-auto-generator opens as "home" beside
    crypttab's luks-<UUID>.  Its crypttab line becomes "home", whichever of
    the two won the race at this boot; nothing else changes."""

    def setUp(self):
        super().setUp()
        self.write(GA_TAB, gb_grub(words="", linux=GA_OPTIONS.split(" ro ", 1)[1]), GA_OPTIONS + "\n", GA_OPTIONS,
                   "# EL10\n", gb_grubenv(""))
        (self.t / "etc/fstab").write_text("UUID=fs-r / xfs defaults 0 0\nUUID=fs-h /home xfs defaults 0 0\n")
        self.opened("luks-" + GA_H)

    def opened(self, hmap):
        self.vols = [f"/dev/nvme0n1p3 {GA_R} luks-{GA_R}", f"/dev/nvme0n1p5 {GA_H} {hmap}", f"/dev/nvme0n1p4 {GA_S} luks-{GA_S}"]

    def ga_adopt(self, what="luks_adopt", rc=0, late=("home", f"luks-{GA_H}")):
        early = "lk_early() { [[ " + " && ".join(f"$1 != {n}" for n in late) + " ]]; }\n" if late else ""
        return self.adopt(self.ga_env() + early + what, rc)

    def test_crypttab_won_rerun_reboot_and_off(self):
        before = self.files()
        out = self.ga_adopt()
        self.assertIn(f"family S (initramfs: dracut): luks-{GA_R}:{GA_R}:S home:{GA_H}:S luks-{GA_S}:{GA_S}:S", out)
        self.assertIn(f"is named home, systemd-gpt-auto-generator's name for it (it was luks-{GA_H})", out)
        self.assertEqual(self.tab.read_text(), GA_ADOPTED)
        self.assertIn(f"\nrenamed='home:{GA_H}:luks-{GA_H}'\n", self.rec())
        self.assertIn(f"\nvolumes='luks-{GA_R}:{GA_R}:S home:{GA_H}:S luks-{GA_S}:{GA_S}:S'\n", self.rec())
        self.assertEqual(self.dracut_calls(), [f"--force --kver {GB_KV}"])
        self.assertEqual(self.image()["etc/crypttab"], GA_ADOPTED)
        adopted = self.files()
        rec = self.rec()
        # Again, in the same boot (luks-H still open), and after the reboot
        # (crypttab's unit opened it as home): unchanged.
        for hmap in (f"luks-{GA_H}", "home"):
            self.opened(hmap)
            out = self.ga_adopt()
            self.assertIn("unchanged; the initramfs isn't remade", out)
            self.assertEqual(self.files(), adopted)
            self.assertEqual(self.rec(), rec)
            self.assertEqual(len(self.dracut_calls()), 1)
        out = self.ga_adopt("luks_off")
        self.assertIn(f"put back {self.tab}", out)
        self.assertEqual(self.files(), before)
        self.assertFalse((self.t / "etc/backshot1").exists())

    def selinux(self):
        (self.t / "sys/fs/selinux").mkdir(parents=True, exist_ok=True)
        (self.t / "sys/fs/selinux/enforce").write_text("1")

    KD_MOD = "usr/lib/dracut/modules.d/98backshot1-keydev"
    KD_TMPFILES = "usr/lib/tmpfiles.d/backshot1-keydev.conf"

    def test_selinux_late_volume_key_dir_made_in_initramfs(self):
        # Rehearsal 3: under SELinux, systemd-cryptsetup-generator can't make
        # /run/systemd/cryptsetup/keydev-home in the booted system, so the
        # initramfs makes it (and only for the late volume).
        self.selinux()
        before = self.files()
        out = self.ga_adopt()
        self.assertIn("SELinux: the initramfs makes /run/systemd/cryptsetup/keydev-home, which systemd-cryptsetup-generator"
                      " may not make in the booted system", out)
        self.assertEqual(out.count("SELinux:"), 1)
        self.assertIn('\nadd_dracutmodules+=" backshot1-keydev "', self.conf.read_text())
        setup = self.t / self.KD_MOD / "module-setup.sh"
        self.assertEqual(stat.S_IMODE(setup.stat().st_mode), 0o755)
        self.assertIn("check() { return 255; }", setup.read_text())
        self.assertEqual(self.image()[self.KD_TMPFILES],
                         "d /run/systemd/cryptsetup 0700 root root -\n"
                         "d /run/systemd/cryptsetup/keydev-home 0700 root root -\n")
        self.assertEqual(self.tab.read_text(), GA_ADOPTED)
        adopted, rec = self.files(), self.rec()
        out = self.ga_adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual((self.files(), self.rec(), len(self.dracut_calls())), (adopted, rec, 1))
        out = self.ga_adopt("luks_off")
        self.assertIn(f"removed {setup}", out)
        self.assertFalse((self.t / self.KD_MOD).exists())
        self.assertEqual(self.files(), before)
        self.assertNotIn(self.KD_TMPFILES, self.image())

    def test_cut_off_after_the_rename(self):
        """Cut off before the remake: crypttab already has /home's line as
        home.  The next adopt finishes it in the same boot or after a reboot
        (gpt-auto opened home), with the record's renamed= and the image's
        key directory; --luks-off puts the old name back."""
        self.selinux()
        before = self.files()
        pending = self.t / "etc/backshot1/remake-pending"
        for hmap in (f"luks-{GA_H}", "home"):
            with self.subTest(hmap=hmap):
                self.opened(f"luks-{GA_H}")
                n = len(self.dracut_calls())
                self.ga_adopt("lk_remake() { exit 9; }; luks_adopt", rc=9)
                self.assertTrue(pending.exists())
                self.assertEqual(self.tab.read_text(), GA_ADOPTED)
                self.assertEqual(len(self.dracut_calls()), n)
                self.opened(hmap)
                out = self.ga_adopt()
                self.assertIn("an earlier run stopped before the initramfs was remade", out)
                self.assertIn(f"is named home, systemd-gpt-auto-generator's name for it (it was luks-{GA_H})", out)
                self.assertEqual(len(self.dracut_calls()), n + 1)
                self.assertFalse(pending.exists())
                self.assertEqual(self.tab.read_text(), GA_ADOPTED)
                self.assertIn(f"\nrenamed='home:{GA_H}:luks-{GA_H}'\n", self.rec())
                self.assertIn("/run/systemd/cryptsetup/keydev-home ", self.image()[self.KD_TMPFILES])
                self.assertIn("unchanged; the initramfs isn't remade", self.ga_adopt())
                self.ga_adopt("luks_off")
                self.assertEqual(self.files(), before)
                self.assertFalse((self.t / "etc/backshot1").exists())

    def test_renamed_line_with_the_former_drives_key(self):
        """/home's line, renamed for a drive with another label, is ours:
        it's written anew for this one and stays named home."""
        self.ga_adopt()
        key = GA_ADOPTED.split("home\t", 1)[1].split("\t")[1]
        path, label = key.split(":LABEL=")
        rec = self.t / "etc/backshot1/luks-unlock"
        for f in (self.tab, rec):
            f.write_text(f.read_text().replace(key, path + ":LABEL=formerdrive").replace(f"label={label}\n", "label=formerdrive\n"))
        self.assertNotIn(key, self.tab.read_text())
        self.assertIn(f"home:{GA_H}:S", self.ga_adopt())
        self.assertEqual(self.tab.read_text(), GA_ADOPTED)
        self.assertIn(f"\nrenamed='home:{GA_H}:luks-{GA_H}'\n", self.rec())

    def test_selinux_late_volume_not_renamed_gets_its_dir(self):
        # gpt-auto off: the late volume keeps luks-<UUID>; its directory too.
        self.selinux()
        (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz {GA_OPTIONS} systemd.gpt_auto=0\n")
        self.ga_adopt()
        self.assertEqual(self.image()[self.KD_TMPFILES],
                         "d /run/systemd/cryptsetup 0700 root root -\n"
                         f"d /run/systemd/cryptsetup/keydev-luks-{GA_H} 0700 root root -\n")

    def test_no_selinux_or_no_late_volume_no_module(self):
        for name, prep, late in (("no SELinux", lambda: None, ("home", f"luks-{GA_H}")),
                                 ("all early", self.selinux, ())):
            with self.subTest(name):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.conf.unlink(missing_ok=True)
                self.tab.write_text(GA_TAB)
                prep()
                out = self.ga_adopt(late=late)
                self.assertNotIn("SELinux:", out)
                self.assertNotIn("backshot1-keydev", self.conf.read_text())
                self.assertFalse((self.t / self.KD_MOD).exists())
                self.assertNotIn(self.KD_TMPFILES, self.image())

    def test_selinux_initramfs_without_the_dir_fails_the_check(self):
        self.selinux()
        (self.t / "dracut-no-modules").write_text("")
        out = self.ga_adopt(rc=1)
        self.assertIn(f"/{self.KD_TMPFILES} doesn't make /run/systemd/cryptsetup/keydev-home", out)
        self.assertIn("the remade initramfs lacks what unlocking from the drive needs", out)
        self.assertNotIn("systemd-tmpfiles", out)

    def test_selinux_initramfs_without_tmpfiles_fails_the_check(self):
        # The file is there, but nothing in the image would run it (an old
        # dracut's systemd module without systemd-tmpfiles).
        self.selinux()
        (self.t / "dracut-no-tmpfiles").write_text("")
        out = self.ga_adopt(rc=1)
        self.assertIn("has no systemd-tmpfiles", out)
        self.assertIn("doesn't start systemd-tmpfiles-setup.service (sysinit.target.wants)", out)
        self.assertNotIn("doesn't make", out)

    def test_selinux_from_its_configuration(self):
        # An adopt in a boot with selinux=0 (no selinuxfs) still serves the
        # next normal boot when /etc/selinux/config turns SELinux on.
        conf = self.t / "etc/selinux/config"
        conf.parent.mkdir(parents=True, exist_ok=True)
        for text, on in (("SELINUX=enforcing\nSELINUXTYPE=targeted\n", True),
                         ("SELINUX=permissive\nSELINUXTYPE=targeted\n", True),
                         ('SELINUX="enforcing" # quoted\n', True),
                         ("SELINUX=enforcing\nSELINUX=disabled\n", False),
                         ("SELINUX=disabled\nSELINUXTYPE=targeted\n", False),
                         ("# SELINUX=enforcing\nSELINUXTYPE=targeted\n", False)):
            with self.subTest(text):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                shutil.rmtree(self.t / self.KD_MOD, ignore_errors=True)
                self.conf.unlink(missing_ok=True)
                self.tab.write_text(GA_TAB)
                conf.write_text(text)
                out = self.ga_adopt()
                self.assertEqual("SELinux: the initramfs makes /run/systemd/cryptsetup/keydev-home" in out, on, out)
                self.assertEqual(self.KD_TMPFILES in self.image(), on)

    def test_selinux_late_volume_name_not_plain_is_attended(self):
        # keydev-NAME-umount.service must be a valid unit name: no "+" or "@".
        self.selinux()
        for name in ("my+home", "my@home"):
            with self.subTest(name):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.tab.write_text(GA_TAB)
                (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz {GA_OPTIONS} systemd.gpt_auto=0\n")
                self.tab.write_text(GA_TAB.replace(f"luks-{GA_H} ", f"{name} "))
                self.opened(name)
                before = self.files()
                out = self.ga_adopt(late=(name,))
                self.assertIn("family=A\n", self.rec())
                self.assertIn(f"names a late volume {name}, whose key drive directory", self.rec())
                self.assertEqual(self.files(), before)
                self.assertNotIn("SELinux:", out)

    def test_gpt_auto_won(self):
        # Rehearsal 2's boot: home open, crypttab's luks-H failed.
        self.opened("home")
        out = self.ga_adopt()
        self.assertIn(f"home:{GA_H}:S", out)
        self.assertEqual(self.tab.read_text(), GA_ADOPTED)
        self.assertIn(f"\nrenamed='home:{GA_H}:luks-{GA_H}'\n", self.rec())
        rec, adopted = self.rec(), self.files()
        for hmap in ("home", f"luks-{GA_H}"):
            self.opened(hmap)
            self.assertIn("unchanged; the initramfs isn't remade", self.ga_adopt())
            self.assertEqual((self.rec(), self.files()), (rec, adopted))

    def as_before(self, out, late=True):
        self.assertIn(f"luks-{GA_H}:{GA_H}:S", out)
        self.assertNotIn("systemd-gpt-auto-generator", out)
        self.assertEqual(self.tab.read_text(), GA_ADOPTED.replace("home\t", f"luks-{GA_H}\t"))
        self.assertNotIn("renamed=", self.rec())

    def test_gpt_auto_off_on_the_command_line(self):
        for words in ("systemd.gpt_auto=0", "systemd.gpt_auto=no"):
            with self.subTest(words):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                self.tab.write_text(GA_TAB)
                (self.t / "proc-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz {GA_OPTIONS} {words}\n")
                self.as_before(self.ga_adopt())

    def test_not_a_gpt_auto_partition_type(self):
        (self.lsblk / "nvme0n1p5.PARTTYPE").write_text(GA_DATA + "\n")
        self.as_before(self.ga_adopt())

    def test_opened_early(self):
        # The initramfs opens /home too (lk_early): crypttab.initramfs's
        # business, and gpt-auto finds /home only after it.
        out = self.ga_adopt(late=())
        self.assertNotIn("systemd-gpt-auto-generator", out)
        self.assertIn(f"luks-{GA_H}\tUUID={GA_H}\t{KEYSPEC}\t", self.tab.read_text())
        self.assertNotIn("renamed=", self.rec())

    def test_another_family(self):
        # dracut without its systemd module: attended, nothing changes.
        before = self.files()
        out = self.ga_adopt("lk_dracut_systemd() { false; }\nluks_adopt")
        self.assertIn("family=A\n", self.rec())
        self.assertNotIn("renamed=", self.rec())
        self.assertNotIn("systemd-gpt-auto-generator", out)
        self.assertEqual(self.files(), before)

    def record_without_gpt_auto(self):
        """The record and crypttab adopt writes with gpt-auto off, for the
        same files (then put back as they were)."""
        cmd = self.t / "proc-cmdline"
        tab, line = self.tab.read_text(), cmd.read_text()
        cmd.write_text(line.strip() + " systemd.gpt_auto=0\n")
        self.ga_adopt()
        got = (self.rec(), self.tab.read_text())
        shutil.rmtree(self.t / "etc/backshot1")
        self.tab.write_text(tab)
        cmd.write_text(line)
        (self.t / "etc/dracut.conf.d/90-backshot1.conf").unlink()
        (self.t / "dracut-calls").unlink()
        return got

    def test_already_named_home_is_no_rename(self):
        # crypttab names it home already: the record and crypttab as
        # without gpt-auto, no renamed=, nothing said.
        self.tab.write_text(GA_TAB.replace(f"luks-{GA_H} ", "home "))
        self.opened("home")
        want = self.record_without_gpt_auto()
        out = self.ga_adopt()
        self.assertNotIn("systemd-gpt-auto-generator", out)
        self.assertNotIn("renamed=", self.rec())
        self.assertEqual((self.rec(), self.tab.read_text()), want)
        self.assertEqual(self.tab.read_text(), GA_ADOPTED)

    def test_no_line_gpt_auto_alone_is_no_rename(self):
        # No crypttab line: gpt-auto alone opened it as home; adopt adds
        # the line under that name, as it always did.
        self.tab.write_text("".join(l for l in GA_TAB.splitlines(True) if GA_H not in l))
        self.opened("home")
        want = self.record_without_gpt_auto()
        out = self.ga_adopt()
        self.assertNotIn("systemd-gpt-auto-generator", out)
        self.assertNotIn("renamed=", self.rec())
        self.assertEqual((self.rec(), self.tab.read_text()), want)
        self.assertIn(f"home\tUUID={GA_H}\t{KEYSPEC}\tkeyfile-timeout=30s\n", self.tab.read_text())

    def test_family_a_later_says_and_records_no_rename(self):
        # /home would be renamed, but a later volume (not open) makes the
        # install attended: nothing said of a rename, none recorded.
        self.vols.append(f"/dev/nvme0n1p6 {OWN} -")
        before = self.files()
        out = self.ga_adopt()
        self.assertIn("family=A\n", self.rec())
        self.assertNotIn("renamed=", self.rec())
        self.assertNotIn("is named home", out)
        self.assertEqual(self.files(), before)

    def test_old_name_used_elsewhere_is_attended(self):
        esc = "luks\\x2d" + GA_H.replace("-", "\\x2d")
        cases = [
            ("fstab", lambda: (self.t / "etc/fstab").write_text(f"/dev/mapper/luks-{GA_H} /home xfs defaults 0 0\n"),
             f"{self.t}/etc/fstab name the volume (luks-{GA_H}, or its UUID)"),
            ("a unit", lambda: ((self.t / "etc/systemd/system").mkdir(parents=True, exist_ok=True),
                                (self.t / "etc/systemd/system/x.mount").write_text(
                                    f"[Unit]\nRequires=dev-mapper-luks\\x2d{GA_H.replace('-', chr(92) + 'x2d')}.device\n")),
             "x.mount name the volume"),
            ("a unit, by unit name", lambda: ((self.t / "etc/systemd/system").mkdir(parents=True, exist_ok=True),
                                              (self.t / "etc/systemd/system/x.service").write_text(
                                                  f"[Unit]\nAfter=systemd-cryptsetup@{esc}.service\n")),
             "x.service name the volume"),
            ("a drop-in directory", lambda: ((self.t / f"etc/systemd/system/systemd-cryptsetup@{esc}.service.d").mkdir(parents=True),
                                             (self.t / f"etc/systemd/system/systemd-cryptsetup@{esc}.service.d/x.conf").write_text(
                                                 "[Service]\nTimeoutSec=0\n")),
             f"systemd-cryptsetup@{esc}.service.d name the volume"),
            ("a wants link", lambda: ((self.t / "etc/systemd/system/cryptsetup.target.wants").mkdir(parents=True),
                                      (self.t / f"etc/systemd/system/cryptsetup.target.wants/systemd-cryptsetup@{esc}.service")
                                      .symlink_to("/usr/lib/systemd/system/nothing.service")),
             f"cryptsetup.target.wants/systemd-cryptsetup@{esc}.service name the volume"),
            ("the command line", lambda: (self.t / "proc-cmdline").write_text(
                f"BOOT_IMAGE=/vmlinuz {GA_OPTIONS} rd.luks.uuid=luks-{GA_H}\n"),
             f"rd.luks.uuid=luks-{GA_H} on the command line names luks-{GA_H}"),
            ("two lines", lambda: self.tab.write_text(GA_TAB + f"home UUID={GA_H} none discard\n"),
             f"has 2 lines for luks-{GA_H} (luks-{GA_H} home)"),
        ]
        for name, setup, why in cases:
            with self.subTest(name):
                shutil.rmtree(self.t / "etc/backshot1", ignore_errors=True)
                shutil.rmtree(self.t / "etc/systemd", ignore_errors=True)
                self.write(GA_TAB, gb_grub(words="", linux=GA_OPTIONS.split(" ro ", 1)[1]), GA_OPTIONS + "\n", GA_OPTIONS,
                           "# EL10\n", gb_grubenv(""))
                (self.t / "etc/fstab").write_text("UUID=fs-h /home xfs defaults 0 0\n")
                setup()
                before = self.files()
                out = self.ga_adopt()
                self.assertIn(why, out)
                self.assertIn("family=A\n", self.rec())
                self.assertEqual(self.files(), before, "nothing changes")
                self.assertEqual(self.dracut_calls(), [])


if __name__ == "__main__":
    unittest.main()
