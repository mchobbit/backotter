"""BackShot1's reboot-other on openKylin (testvm/realworld/backshot1/README.md,
"openKylin 3.0 SP1"): bs1-kylin-other, which boots the rollback deployment
once through /boot/grub/custom.cfg and grubenv's next_entry (ht1.sh's
OSTREE_OTHER and OSTREE_UNSET, docs/design/openkylin.md, "How openKylin's
GRUB picks the entry"), and the driver's arm that sends it.

No root, no openKylin: the script runs as backshot1 sends it (sh -s --
WORD, on stdin), its paths moved into the test's directory, against a
grub.cfg shaped as the oky1 guest's and the A100's (kylin's grub2-generate:
the default's plain entry, then the submenu "System Restore Mode" whose
entries sit at column 0, the rollback's only one "Factory Restore" with
factory-restore), with fakes for grub-editenv (keeping its keys in a file),
ostree and sync.  The driver runs against test_bs1_steps's fake ssh."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_steps as S  # noqa: E402  (its root guard, Case and fake ssh)

BS1 = S.BS1
SCRIPT = BS1 / "bs1-kylin-other"
A100, X13 = S.A100, S.TB.X13
C = "ad3f" * 16
OPENKYLIN = 'NAME="openKylin"\nID=openkylin\nVERSION_ID="3.0"\n'
REF = "    origin refspec: openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n"
ADMIN = f"* openkylin {C}.1\n    Bootcsum: 0c11\n{REF}  openkylin {C}.0 (rollback)\n    Bootcsum: 0c11\n    Pinned: yes\n{REF}"
ADMIN_ROLLBACK_BOOTED = f"  openkylin {C}.1 (pending)\n{REF}* openkylin {C}.0\n{REF}"
EMPTY_ENV = "# GRUB Environment Block\n" + "#" * 999
# grub-editenv FILE list|set K=V|unset K, its keys in T/env (one K=V a line).
EDITENV = r"""#!/bin/sh
echo "$*" >>"$T/editenv"
f=$1; shift
case $1 in
list) cat "$T/env" ;;
set) [ ! -e "$T/editenv-fails" ] || exit 1; k=${2%%=*}; { grep -v "^$k=" "$T/env"; echo "$2"; } >"$T/env.n"; mv "$T/env.n" "$T/env" ;;
unset) grep -v "^$2=" "$T/env" >"$T/env.n"; mv "$T/env.n" "$T/env" ;;
*) exit 2 ;;
esac
"""


@unittest.skipUnless(shutil.which("sh"), "needs sh")
class Script(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp(prefix="bs1-ko-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        for n in (0, 1):
            (self.d / f"sysroot/ostree/deploy/openkylin/deploy/{C}.{n}").mkdir(parents=True)
        boot = self.d / "sysroot/ostree/boot.0/openkylin/0c11"
        boot.mkdir(parents=True)
        (boot / "0").symlink_to(f"../../../deploy/openkylin/deploy/{C}.1")
        (boot / "1").symlink_to(f"../../../deploy/openkylin/deploy/{C}.0")
        (self.d / "bin").mkdir()
        S.exe(self.d / "bin/grub-editenv", EDITENV)
        S.exe(self.d / "bin/ostree", '#!/bin/sh\n[ "$*" = "admin status" ] || exit 2\ncat "$T/admin"\n')
        S.exe(self.d / "bin/sync", "#!/bin/sh\n")
        (self.d / "grub").mkdir()
        (self.d / "grub/grubenv").write_text(EMPTY_ENV)
        (self.d / "grub/grub.cfg").write_text(self.cfg())
        (self.d / "env").write_text("")
        (self.d / "admin").write_text(ADMIN)
        (self.d / "os-release").write_text(OPENKYLIN)
        (self.d / "ostree-booted").write_text("")
        self.dep0 = str(self.d / f"sysroot/ostree/deploy/openkylin/deploy/{C}.0")
        self.dep1 = str(self.d / f"sysroot/ostree/deploy/openkylin/deploy/{C}.1")

    def ostree(self, n):
        return f"{self.d}/sysroot/ostree/boot.0/openkylin/0c11/{n}"

    def entry(self, title, n, mode="", eid=0):
        args = f"root=UUID=0e69 rw ostree={self.ostree(n)} quiet splash loglevel=0 resume=UUID=e9e5  {mode}".rstrip()
        return (f"menuentry '{title}' --class gnu-linux --class gnu --class os --unrestricted 'ostree-{eid}-a1b9' {{\n"
                "load_video\nset gfxpayload=keep\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root a1b9\n"
                f"linux /ostree/openkylin-0c11/vmlinuz-7.0.0-4-generic {args}\n"
                "initrd /ostree/openkylin-0c11/initramfs-7.0.0-4-generic.img\n}\n")

    def cfg(self):
        return ("### BEGIN /etc/grub.d/00_header ###\nif [ -s $prefix/grubenv ]; then\n  load_env\nfi\n"
                'if [ "${next_entry}" ] ; then\n   set default="${next_entry}"\n   set next_entry=\n   save_env next_entry\n'
                '   set boot_once=true\nelse\n   set default="0"\nfi\n'
                "### BEGIN /etc/grub.d/15_ostree ###\n" + self.entry("openkylin v3.0 community amd64", 0)
                + "submenu 'System Restore Mode - openkylin v3.0' --unrestricted 'ostree-0-a1b9' {\n"
                + self.entry("System Restore - openkylin v3.0", 0, "restore")
                + self.entry("Factory Restore - openkylin v3.0", 1, "factory-restore", 1) + "}\n"
                + "### BEGIN /etc/grub.d/41_custom ###\nif [ -f  ${config_directory}/custom.cfg ]; then\n"
                "  source ${config_directory}/custom.cfg\nfi\n")

    def run_word(self, word, booted=0):
        """bs1-kylin-other WORD as backshot1 sends it, this boot's ostree= BOOTED."""
        (self.d / "cmdline").write_text(f"BOOT_IMAGE=/x root=UUID=0e69 rw ostree={self.ostree(booted)} quiet splash\n")
        text = SCRIPT.read_text()
        for was, now in (("/boot/grub", f"{self.d}/grub"), ("/proc/cmdline", f"{self.d}/cmdline"),
                         ("/etc/os-release", f"{self.d}/os-release"), ("/run/ostree-booted", f"{self.d}/ostree-booted")):
            self.assertIn(was, text)
            text = text.replace(was, now)
        code = "\n".join(ln for ln in text.splitlines() if not ln.lstrip().startswith("#"))
        for path in ("/boot/", "/proc/", "/etc/", "/run/"):
            self.assertNotIn(" " + path, code.replace(str(self.d), "D"))
        r = subprocess.run(["sh", "-s", "--", word], input=text, capture_output=True, text=True, timeout=30,
                           env={**os.environ, "T": str(self.d), "PATH": f"{self.d}/bin:{os.environ['PATH']}"})
        return r.returncode, r.stdout, r.stderr

    def custom(self):
        return (self.d / "grub/custom.cfg").read_text()

    def env(self):
        return (self.d / "env").read_text()

    def unchanged(self):
        self.assertFalse((self.d / "grub/custom.cfg").exists())
        self.assertNotIn(" set ", (self.d / "editenv").read_text() if (self.d / "editenv").exists() else "")

    def test_probe(self):
        self.assertEqual(self.run_word("probe")[:2], (0, ""))
        (self.d / "os-release").write_text('ID="openkylin"\n')
        self.assertEqual(self.run_word("probe")[0], 0)
        whats = ["ubuntu", "no-ostree", "no-os-release"]
        if not shutil.which("grub-editenv"):    # this machine's own would do
            whats.append("no-editenv")
        for what in whats:
            with self.subTest(what=what):
                (self.d / "os-release").write_text("ID=ubuntu\n" if what == "ubuntu" else OPENKYLIN)
                if what == "no-ostree":
                    (self.d / "ostree-booted").unlink()
                if what == "no-os-release":
                    (self.d / "os-release").unlink()
                if what == "no-editenv":
                    (self.d / "bin/grub-editenv").unlink()
                self.assertEqual(self.run_word("probe"), (1, "", ""))
                (self.d / "ostree-booted").write_text("")
                S.exe(self.d / "bin/grub-editenv", EDITENV)

    def test_set_then_undo_after_the_rollback_boot(self):
        rc, out, err = self.run_word("set")
        self.assertEqual((rc, out), (0, self.dep0 + "\n"), err)
        self.assertEqual(self.env(), "next_entry=bko-bs1-rollback\n")
        c = self.custom()
        self.assertEqual(c.splitlines()[0], f"# bko-bs1: one boot of {self.dep0} (backshot1 reboot-other); "
                                            "backshot1 reboot-other --undo deletes this file")
        self.assertIn(f'menuentry "bko-bs1: {C}.0" --id bko-bs1-rollback {{\n', c)
        self.assertIn(f"linux /ostree/openkylin-0c11/vmlinuz-7.0.0-4-generic root=UUID=0e69 rw ostree={self.ostree(1)} "
                      "quiet splash loglevel=0 resume=UUID=e9e5\n", c)
        self.assertIn("initrd /ostree/openkylin-0c11/initramfs-7.0.0-4-generic.img\n}\n", c)
        self.assertNotIn("restore", c.split("\n", 1)[1])
        self.assertIn("the next boot, once: bko-bs1-rollback, linux /ostree/", err)
        # GRUB booted it and emptied next_entry (save_env); in that boot:
        (self.d / "env").write_text("next_entry=\n")
        (self.d / "admin").write_text(ADMIN_ROLLBACK_BOOTED)
        self.assertEqual(self.run_word("booted", 1)[:2], (0, self.dep0 + "\n"))
        rc, out, err = self.run_word("undo", 1)
        self.assertEqual((rc, out), (0, f"undo: deleted {self.d}/grub/custom.cfg; unset next_entry (\"\")\n"), err)
        self.assertFalse((self.d / "grub/custom.cfg").exists())
        self.assertEqual(self.env(), "")
        # Again: nothing left.
        self.assertEqual(self.run_word("undo", 1)[:2], (0, f"undo: nothing of reboot-other's in {self.d}/grub\n"))
        # set from the rollback boot: refused (a plain reboot goes back).
        rc, _, err = self.run_word("set", 1)
        self.assertEqual(rc, 1)
        self.assertIn("isn't the default deployment", err)
        self.assertFalse((self.d / "grub/custom.cfg").exists())

    def test_undo_before_the_boot(self):
        """A reboot-other that stopped before its boot: next_entry still names
        the entry."""
        self.assertEqual(self.run_word("set")[0], 0)
        rc, out, err = self.run_word("undo")
        self.assertEqual((rc, out), (0, f"undo: deleted {self.d}/grub/custom.cfg; unset next_entry (\"bko-bs1-rollback\")\n"), err)
        self.assertEqual(self.env(), "")

    def test_undo_leaves_anothers_alone(self):
        (self.d / "grub/custom.cfg").write_text("menuentry mine {\n}\n")
        (self.d / "env").write_text("next_entry=2\n")
        rc, out, err = self.run_word("undo")
        self.assertEqual((rc, out), (1, f"undo: nothing of reboot-other's in {self.d}/grub\n"))
        self.assertIn("isn't backshot1's", err)
        self.assertIn("next_entry is \"2\", not reboot-other's: left alone", err)
        self.assertEqual(self.custom(), "menuentry mine {\n}\n")
        self.assertEqual(self.env(), "next_entry=2\n")

    def test_refusals_change_nothing(self):
        cases = {
            "not openKylin": (lambda: (self.d / "os-release").write_text("ID=debian\n"), "isn't a booted openKylin"),
            "an empty grubenv": (lambda: (self.d / "grub/grubenv").write_text(""), "GRUB would load none"),
            "a next_entry": (lambda: (self.d / "env").write_text("next_entry=\n"), "has a next_entry already"),
            "the rollback booted": (lambda: (self.d / "admin").write_text(ADMIN_ROLLBACK_BOOTED), "isn't the default deployment"),
            "no rollback": (lambda: (self.d / "admin").write_text(f"* openkylin {C}.1\n{REF}"), "lists no rollback"),
            "another rollback": (lambda: (self.d / "admin").write_text(ADMIN.replace(f"{C}.0", "ffff" * 16 + ".0")),
                                 "not the rollback ostree admin status lists"),
            "no other entry": (lambda: (self.d / "grub/grub.cfg").write_text(self.cfg().replace(self.ostree(1), self.ostree(0))),
                               "0 GRUB entries"),
            "a restore word kept": (lambda: (self.d / "grub/grub.cfg").write_text(self.cfg().replace("factory-restore", "kybackup-restore=1")),
                                    "keeps a restore-mode argument"),
            "admin status fails": (lambda: S.exe(self.d / "bin/ostree", "#!/bin/sh\nexit 1\n"), "ostree admin status failed"),
            "editenv can't list": (lambda: S.exe(self.d / "bin/grub-editenv", "#!/bin/sh\nexit 1\n"), "can't read"),
        }
        for what, (make, says) in cases.items():
            with self.subTest(what=what):
                self.setUp()
                make()
                rc, out, err = self.run_word("set")
                self.assertEqual((rc, out), (1, ""), err)
                self.assertIn(says, err)
                self.unchanged()

    def test_a_third_deployment(self):
        (self.d / f"sysroot/ostree/deploy/openkylin/deploy/{C}.2").mkdir()
        (self.d / "sysroot/ostree/boot.0/openkylin/0c11/2").symlink_to(f"../../../deploy/openkylin/deploy/{C}.2")
        (self.d / "grub/grub.cfg").write_text(self.cfg() + self.entry("third", 2))
        rc, _, err = self.run_word("set")
        self.assertEqual(rc, 1)
        self.assertIn("besides the booted", err)
        self.unchanged()

    def test_a_custom_cfg_there_already(self):
        (self.d / "grub/custom.cfg").write_text("menuentry mine {\n}\n")
        rc, _, err = self.run_word("set")
        self.assertEqual(rc, 1)
        self.assertIn("isn't backshot1's: left alone", err)
        self.assertEqual(self.custom(), "menuentry mine {\n}\n")
        (self.d / "grub/custom.cfg").write_text("# bko-bs1: one boot of x\n")
        rc, _, err = self.run_word("set")
        self.assertEqual(rc, 1)
        self.assertIn("from an earlier reboot-other: backshot1 reboot-other --undo", err)
        self.assertEqual(self.env(), "")

    def test_a_plain_entry_first(self):
        (self.d / "grub/grub.cfg").write_text(self.cfg() + self.entry("openkylin (rollback)", 1, eid=2).replace("quiet splash", "quiet"))
        rc, _, err = self.run_word("set")
        self.assertEqual(rc, 0, err)
        self.assertNotIn("factory", self.custom())
        self.assertIn(f"ostree={self.ostree(1)} quiet loglevel=0", self.custom())

    def test_editenv_failing_leaves_no_custom_cfg(self):
        (self.d / "editenv-fails").write_text("")
        rc, out, err = self.run_word("set")
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("nothing left", err)
        self.assertFalse((self.d / "grub/custom.cfg").exists())

    def test_usage(self):
        self.assertEqual(self.run_word("rollback")[0], 2)


# The fake host's answers to bs1-kylin-other (T/kylin: it is openKylin, so
# SteamOS's probe fails), each checking that the script came on stdin.
KYLIN_SSH = r""""sh -s -- 'bs1-a100' "*) cat >/dev/null; [ ! -e "$T/release-fails" ] || { echo "bs1-release: busy" >&2; exit 1; } ;;
*'ID=steamos'*) [ ! -e "$T/kylin" ] && [ ! -e "$T/neither" ] || exit 1 ;;
'sh -s -- probe'|'sh -s -- set'|'sh -s -- undo'|'sh -s -- booted')
    cmp -s - "$T/kylin-script" || { echo "not bs1-kylin-other on stdin" >&2; exit 7; }
    case $l in
    *probe) [ -e "$T/kylin" ] || exit 1 ;;
    *set) [ ! -e "$T/kylin-refuse" ] || { echo "bs1-kylin-other: refused" >&2; exit 1; }
        echo "/sysroot/ostree/deploy/openkylin/deploy/X.0" ;;
    *undo) [ ! -e "$T/kylin-undo-fails" ] || exit 1; echo "undo: done" ;;
    *booted) cat "$T/kylin-booted" 2>/dev/null || echo "/sysroot/ostree/deploy/openkylin/deploy/X.0" ;;
    esac
    exit ;;
"""


class Driver(S.Case):
    """backshot1 reboot-other's openKylin arm: probe, set, the reboot (the
    drive let go first), undo and booted in that boot; --undo alone."""

    def setUp(self):
        super().setUp()
        ssh = (self.t / "bin/ssh").read_text()
        at = ssh.index("*kernel/hostname*) cat")
        S.exe(self.t / "bin/ssh", ssh[:at] + KYLIN_SSH + ssh[at:])
        shutil.copy(SCRIPT, self.t / "kylin-script")
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/boot_id").write_text("1\n")
        (self.t / "m/a100.local/hostname").write_text("a100\n")

    def at(self, log, text):
        return min(i for i, ln in enumerate(log) if ln.endswith(text) or text in ln)

    def kylin(self):
        return [ln.split(" ", 1)[1] for ln in self.log if "sh -s -- " in ln and "bs1-a100" not in ln]

    def go_log(self, *args):
        r, self.log = self.go(*args)
        return r

    def test_the_rollback_once(self):
        (self.t / "kylin").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- set", "sh -s -- undo", "sh -s -- booted"])
        log = self.log
        order = [self.at(log, "sh -s -- set"), self.at(log, "sh -s -- 'bs1-a100'"), self.at(log, "systemctl reboot"),
                 self.at(log, "sh -s -- undo"), self.at(log, "sh -s -- booted")]
        self.assertEqual(order, sorted(order), log)
        self.assertEqual((self.t / "m/a100.local/boot_id").read_text(), "2\n")
        self.assertIn("this boot is the rollback /sysroot/ostree/deploy/openkylin/deploy/X.0, /boot/grub as it was", r.stdout)
        self.assertFalse([ln for ln in log if "--reboot-other" in ln])

    def test_set_refused(self):
        (self.t / "kylin").touch()
        (self.t / "kylin-refuse").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't set up", r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- set"])
        self.assertFalse([ln for ln in self.log if "systemctl reboot" in ln or "bs1-a100" in ln])
        self.assertEqual((self.t / "m/a100.local/boot_id").read_text(), "1\n")

    def test_the_default_booted_instead(self):
        (self.t / "kylin").touch()
        (self.t / "kylin-booted").write_text("/sysroot/ostree/deploy/openkylin/deploy/X.1\n")
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("this boot started /sysroot/ostree/deploy/openkylin/deploy/X.1, not the rollback", r.stderr)
        # /boot/grub was put back first all the same.
        self.assertEqual(self.kylin()[-2:], ["sh -s -- undo", "sh -s -- booted"])

    def test_undo_fails_in_the_rollback_boot(self):
        (self.t / "kylin").touch()
        (self.t / "kylin-undo-fails").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("backshot1 reboot-other --undo", r.stderr)
        self.assertEqual(self.kylin()[-1], "sh -s -- undo")

    def test_drive_not_let_go(self):
        """bs1-release fails after set: set is undone at once (no restart),
        so a later plain restart can't boot the rollback unasked."""
        (self.t / "kylin").touch()
        (self.t / "release-fails").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("the drive isn't let go (above): not restarted; the rollback's one boot is taken back (undo)",
                      r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- set", "sh -s -- undo"])
        self.assertLess(self.at(self.log, "sh -s -- 'bs1-a100'"), self.at(self.log, "sh -s -- undo"))
        self.assertFalse([ln for ln in self.log if "systemctl reboot" in ln])
        self.assertEqual((self.t / "m/a100.local/boot_id").read_text(), "1\n")
        # The undo failing too: --undo is named.
        (self.t / "kylin-undo-fails").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("the drive isn't let go (above): not restarted; and the rollback's one boot couldn't be taken back "
                      "(above): backshot1 reboot-other --undo", r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- set", "sh -s -- undo"])
        self.assertFalse([ln for ln in self.log if "systemctl reboot" in ln])

    def test_no_undo_once_the_reboot_is_asked(self):
        """The reboot sent but the same boot still answering: no undo (the
        host may be going down); the message is restart's."""
        (self.t / "kylin").touch()
        (self.t / "no-reboot").touch()
        S.exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("still in the same boot 5 min", r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- set"])

    def test_steamos_drive_not_let_go(self):
        """SteamOS's arm as before: no bs1-kylin-other at all."""
        (self.t / "release-fails").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stderr.strip().splitlines()[-1], "backshot1: the drive isn't let go (above): not restarted")
        self.assertEqual(self.kylin(), [])

    def test_undo_alone(self):
        (self.t / "kylin").touch()
        r = self.go_log("reboot-other", "--undo")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe", "sh -s -- undo"])
        self.assertIn("undo: done", r.stdout)
        self.assertFalse([ln for ln in self.log if "ID=steamos" in ln or "systemctl reboot" in ln or "bs1-a100" in ln])

    def test_neither_steamos_nor_openkylin(self):
        (self.t / "neither").touch()
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't SteamOS (with holo-reboot or steamos-reboot) or openKylin", r.stderr)
        self.assertEqual(self.kylin(), ["sh -s -- probe"])
        r = self.go_log("reboot-other", "--undo")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.kylin(), ["sh -s -- probe"])

    def test_steamos_as_before(self):
        r = self.go_log("reboot-other")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.kylin(), [])
        self.assertTrue([ln for ln in self.log if " --reboot-other" in ln])

    def test_another_machine_refused_before_set(self):
        shutil.rmtree(self.t / "m/a100.local")
        self.machine("a100.local", X13)
        (self.t / "kylin").touch()
        for args in (["reboot-other"], ["reboot-other", "--undo"]):
            with self.subTest(args=args):
                r = self.go_log(*args)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertEqual(self.kylin(), ["sh -s -- probe"])

    def test_usage(self):
        for args in (["reboot-other", "--undo", "x"], ["reboot-other", "--bogus"]):
            r = self.go_log(*args)
            self.assertEqual(r.returncode, 2, args)
            self.assertIn("usage: backshot1 reboot-other [--undo]", r.stderr)
            self.assertEqual([ln for ln in self.log if not ln.endswith(" check")], [])


if __name__ == "__main__":
    unittest.main()
