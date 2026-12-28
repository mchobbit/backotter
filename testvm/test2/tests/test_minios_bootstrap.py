"""minios-bootstrap.sh (testvm/realworld: MiniOS 6.0.5 in native mode from the
rescue stick, by MiniOS's own installer) and its QEMU rehearsal.

What the script's own functions write is compared with what the installer made
in the test guest minios6: the partition table, the fstab.  The apt hook runs on
fake directories.  The disk's checks, the take-down, the wipe and the check of
the namespaces are vitruvian-bootstrap.sh's, letter for letter: this checks that
they still are, and test_vitruvian_bootstrap.py runs them.  The clean-up runs
with fake tools.  No root, no disk: the script stops at its root check."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("minios-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
REAL = TESTVM / "realworld"
SCRIPT, QEMU = REAL / "minios-bootstrap.sh", REAL / "minios-bootstrap-qemu.sh"
MODEL = (REAL / "vitruvian-bootstrap.sh").read_text()
MAKE = (TESTVM / "make-minios.sh").read_text()
BASH = shutil.which("bash")
TEXT, QTEXT = SCRIPT.read_text(), QEMU.read_text()
KVER = "6.12.121+deb13-amd64"
ROOT, ESP = "daee7ccf-8b25-4c4f-95df-bddcb0984ba0", "EDFE-0C15"

# The guest minios6's 16 GiB disk ("sfdisk -d") and fstab (2026-12-28).
GUEST_TABLE = """label: gpt
/dev/vda1 : start=        2048, size=      204800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=666788F6-CD87-460D-83BB-903B169D093B, name="ESP"
/dev/vda2 : start=      206848, size=    33345536, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=84F9546B-33CD-4BC8-AF53-11E9980121DC, name="primary"
"""
GUEST_FSTAB = f"""UUID={ROOT} / ext4 defaults,noatime 0 1
UUID={ESP} /boot/efi vfat umask=0077 0 2
tmpfs /tmp tmpfs defaults,nosuid,nodev 0 0
"""


def code(text):
    """TEXT without its comment lines."""
    return "".join(line for line in text.splitlines(keepends=True) if not line.lstrip().startswith("#"))


CODE, QCODE = code(TEXT), code(QTEXT)


def function(name, text=TEXT):
    """NAME's text from a bash file: one line, or up to the first `}` alone."""
    m = (re.search(rf"^{name}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{name}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name, text=TEXT):
    return re.search(rf"^{name}=\"?([^\s\"]+)", text, re.M).group(1)


def bash(body, stdin=None, env=None):
    return subprocess.run([BASH, "-c", "set -euo pipefail\n" + body], input=stdin, capture_output=True, text=True,
                          timeout=60, env=env)


class Arguments(unittest.TestCase):
    ISO, KEYS = "/mnt/x/minios.iso", "/mnt/x/keys"

    def says(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        return r.stderr

    def test_a_good_command_line_reaches_the_root_check(self):
        self.assertIn("run it as root", self.says("BKOTEST", self.ISO, self.KEYS, "miniostest"))

    def test_bad_command_lines(self):
        for want, args in (("usage:", ()), ("usage:", ("S", self.ISO, self.KEYS)), ("usage:", ("S", self.ISO, self.KEYS, "h", "x")),
                           ("isn't a plain serial number", ("S;rm", self.ISO, self.KEYS, "h")),
                           ("isn't a plain serial number", ("", self.ISO, self.KEYS, "h")),
                           ("isn't a plain host name", ("S", self.ISO, self.KEYS, "Host")),
                           ("isn't a plain host name", ("S", self.ISO, self.KEYS, "a.b")),
                           ("absolute paths", ("S", "minios.iso", self.KEYS, "h")),
                           ("absolute paths", ("S", self.ISO, "keys", "h"))):
            with self.subTest(args=args):
                out = self.says(*args)
                self.assertIn(want, out)
                self.assertNotIn("run it as root", out)


class Texts(unittest.TestCase):
    def out(self, names, body, stdin=None):
        r = bash("".join(function(n) for n in names) + body, stdin)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_the_guest_builder_s_pins(self):
        for n in ("ISO_NAME", "ISO_SHA256", "KVER", "USERNAME"):
            self.assertEqual(pinned(n), pinned(n, MAKE), n)
        self.assertEqual(pinned("KVER", QTEXT), KVER)

    def test_the_table_is_the_guest_s(self):
        self.assertEqual(self.out(["table_text"], f"table_text {16 << 30}"), self.out(["sfdisk_table"], "sfdisk_table", GUEST_TABLE))
        # A disk that is no whole number of MiB (a 512 GB one).
        self.assertIn("2 206848 1000005632 ", self.out(["table_text"], "table_text 512110190592"))

    def test_the_fstab_is_the_guest_s(self):
        self.assertEqual(self.out(["fstab_text"], f"fstab_text {ROOT} {ESP}"), GUEST_FSTAB)

    def test_grub_starts(self):
        entry = "menuentry 'MiniOS' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={r} ro rw\n\tinitrd /boot/initrd.img\n}}\n"
        good = entry.format(k=KVER, r=ROOT)
        for text, want in ((good, 0), (entry.format(k=KVER.replace("+", "x"), r=ROOT), 1), (entry.format(k=KVER, r="other"), 1),
                           ("", 1), (entry.format(k="6.1", r=ROOT) + good, 1)):
            with self.subTest(text=text), tempfile.NamedTemporaryFile("w") as f:
                f.write(text)
                f.flush()
                self.assertEqual(bash(function("grub_starts") + f"grub_starts {f.name} {KVER} {ROOT}").returncode, want)

    def test_the_installer_s_fallback_lines(self):
        for line, want in (("I: Package download failed. Continuing with the offline bootloader.", 0),
                           ("I: GRUB tools are not available; using the verified offline UEFI fallback.", 0),
                           ("I: Offline bootloader fallback will be used. Missing optional packages: grub-common", 0),
                           ("I: APT cache prepared: 30 packages, 9.4 MiB.", 1)):
            with self.subTest(line=line), tempfile.NamedTemporaryFile("w") as f:
                f.write(line + "\n")
                f.flush()
                self.assertEqual(bash(function("fell_back") + f"fell_back {f.name}").returncode, want)

    def test_sshd_text(self):
        # In a Match block: the installer's global "PermitRootLogin no" is read first.
        self.assertEqual(self.out(["sshd_text"], "sshd_text").splitlines()[1:],
                         ["Match User root", "    PermitRootLogin prohibit-password", "    PasswordAuthentication no"])

    def test_the_apt_hook(self):
        hook = self.out(["hook_text"], f"CACHE={pinned('CACHE')}\nhook_text")
        with tempfile.TemporaryDirectory() as t:
            cache, new = Path(t, "cache"), Path(t, "install/nvme-part2/var")
            text = hook.replace(pinned("CACHE"), str(cache)).replace("/mnt/install/", f"{t}/install/")
            self.assertNotIn("/mnt/", text)

            def run():
                r = subprocess.run(["sh", "-c", text], capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, 0, r.stderr)
                return r.stdout
            # No target yet: apt-get in the checks before the erase.
            self.assertEqual(run(), "")
            for d in (cache / "var/cache/apt/archives/partial", cache / "var/lib/apt/lists/partial", new / "cache/apt/archives", new / "lib/apt/lists"):
                d.mkdir(parents=True)
            # An empty cache is no failure: the installer then downloads.
            self.assertEqual(run(), "")
            (cache / "var/cache/apt/archives/grub-common_2.12_amd64.deb").write_text("deb")
            (cache / "var/lib/apt/lists/deb.debian.org_debian_dists_trixie_InRelease").write_text("list")
            (cache / "var/lib/apt/lists/lock").write_text("")
            self.assertIn("bko: the packages downloaded before the erase are in", run())
            self.assertEqual(sorted(p.name for p in new.rglob("*") if p.is_file()),
                             ["deb.debian.org_debian_dists_trixie_InRelease", "grub-common_2.12_amd64.deb"])
            # The words the script and the rehearsal look for.
            self.assertIn("'^bko: the packages downloaded'", CODE)
            self.assertIn("installer: bko: the packages downloaded", QCODE)


class Order(unittest.TestCase):
    def test_steps(self):
        marks = ['[[ $EUID -eq 0 ]]', 'sum=$(sha256sum "$ISO"', "\nfind_disk\nrefuse_disk\n", "\ntrap cleanup EXIT", 'losetup --find --show --read-only "$ISO"',
                 "\ncheck_namespaces\n", "\nARGS=(install ", "session minios-deploy plan", 'session minios-deploy "${ARGS[@]}" --dry-run </dev/null',
                 "\n_check_native_download(", "\nprepare_package_cache(", "apt downloaded no $p",
                 'step "erasing', "\nerase_disk\n", "\nsame_disk\nnot_in_use\n", 'session minios-deploy "${ARGS[@]}" </dev/null', '! fell_back "$W/installer.log" || die',
                 'step "checking what the installer made"', "\nsshd_text >", "systemctl enable ssh.service", "\nteardown ||", "\ndrop_iso ||", "\ntrap - EXIT",
                 "((${#bad[@]} == 0)) || die", "echo BKO-MINIOS-INSTALL-OK"]
        at = [CODE.index(m) for m in marks]
        self.assertEqual(at, sorted(at), list(zip(marks, at)))
        self.assertTrue(CODE.endswith("\necho BKO-MINIOS-INSTALL-OK\n"))
        for tool in ("wipefs -", 'of="$DISK"'):
            self.assertNotIn(tool, CODE.replace(code(function("erase_disk")), ""), tool)

    def test_the_installer_s_command_line_is_the_guest_s(self):
        words = " ".join(re.search(r"^OPTIONS=\((.*)\)$", CODE, re.M).group(1).split())
        args = re.search(r"^ARGS=\((.*)\)$", CODE, re.M).group(1).replace('"${OPTIONS[@]}"', words)
        ours = args.replace('"$DISK"', "$DISK").replace("$HOST", "$NAME")
        theirs = re.search(r"minios-deploy (install \$DISK .*?) </dev/null", MAKE, re.S).group(1).replace("\\\n", " ")
        self.assertEqual(ours.split(), theirs.split())

    def test_the_password_is_no_command_s_argument(self):
        self.assertNotIn("--password", CODE)
        self.assertEqual([line.strip() for line in CODE.splitlines() if re.search(r"\$\{?pw\b", line)],
                         ["printf '%s\\n' \"${pw:0:20}\" >\"$T/root/tester-password\""])
        self.assertIn('cat "$T/root/tester-password"; } | in_target chpasswd', CODE)


class SharedWithVitruvian(unittest.TestCase):
    """A fix in one of the two belongs in the other."""

    def test_the_disk_s_checks(self):
        for n in ("part_prefix", "sfdisk_table", "is_block", "find_disk", "on_disk", "not_in_use", "refuse_disk", "same_disk", "holders",
                  "whole_stack", "take_down", "erase_disk", "in_chroot_procs"):
            self.assertEqual(function(n), function(n, MODEL), n)

    def test_the_namespaces_and_the_teardown(self):
        self.assertEqual(code(function("check_namespaces")), code(function("check_namespaces", MODEL)).replace("the helper", "the installer"))
        self.assertEqual(function("teardown"), function("teardown", MODEL).replace("vitruvian-bootstrap:", "minios-bootstrap:"))
        self.assertIn(function("session", MODEL), TEXT)


class CleanUp(unittest.TestCase):
    """drop_iso and cleanup, with fake tools."""

    def run_it(self, body, dm="exit 0", mounted=""):
        with tempfile.TemporaryDirectory() as t:
            b, w = Path(t, "bin"), Path(t, "w")
            b.mkdir()
            w.mkdir()
            for n, text in (("findmnt", f"case $* in *TARGET*) echo '{mounted and w}' ;; *) exit 1 ;; esac"),
                            ("dmsetup", f"echo \"dmsetup $*\" >>'{t}/calls'\n{dm}")):
                (b / n).write_text(f"#!/bin/sh\n{text}\n")
                (b / n).chmod(0o755)
            # The device's node, as a file of the test's.
            Path(t, "dm").touch()
            fns = "".join(function(n) for n in ("in_chroot_procs", "teardown", "drop_iso", "cleanup")).replace("/dev/mapper/$DM", f"{t}/dm")
            r = bash(f"W='{w}' DM=bko-minios-iso\n{fns}{body}", env={"PATH": f"{b}:/usr/bin:/bin"})
            calls = Path(t, "calls")
            return r, calls.read_text().splitlines() if calls.exists() else [], w.exists()

    GONE = ["dmsetup remove --retry bko-minios-iso"]

    def test_the_device_goes(self):
        r, calls, _ = self.run_it("drop_iso && echo gone")
        self.assertEqual((r.stdout, calls), ("gone\n", self.GONE))

    def test_a_device_that_stays_is_said(self):
        r, _, _ = self.run_it("drop_iso || echo stays", dm="exit 1")
        self.assertEqual(r.stdout, "stays\n")
        r, _, _ = self.run_it("trap cleanup EXIT\nexit 1", dm="exit 1")
        self.assertIn("still holds the ISO: dmsetup remove bko-minios-iso", r.stderr)

    def test_the_loop_device_goes_with_it(self):
        # Told to go while the device-mapper device holds it: the kernel drops
        # it with that one, also after a run that was killed.
        at = [CODE.index(m) for m in ('LOOP=$(losetup --find', 'dmsetup create "$DM"', '\nlosetup -d "$LOOP"\n', "mount -t iso9660")]
        self.assertEqual(at, sorted(at))

    def test_after_a_failure(self):
        r, calls, left = self.run_it("trap cleanup EXIT\nexit 1")
        self.assertEqual((r.returncode, calls, left), (1, self.GONE, False), r.stderr)

    def test_the_devices_stay_under_mounts(self):
        r, calls, left = self.run_it("trap cleanup EXIT\nexit 1", mounted="yes")
        self.assertEqual((r.returncode, calls, left), (1, [], True))
        self.assertIn("still has mounts; left in place", r.stderr)


class Rehearsal(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertIn("usage: minios-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_the_commands_run_on_the_guest_parse(self):
        pre = re.search(r"^PRE=(\"d=/dev/\$TP\"'\n.*?')$", QTEXT, re.M | re.S).group(1)
        pre = subprocess.run([BASH, "-c", f"TP=x; printf %s {pre}"], capture_output=True, text=True, check=True).stdout
        cmds = re.findall(r"^\s*mos \"[^\n]*?\"\s*(?:\\\n\s*)?'(.*?)'$", QTEXT, re.M | re.S)
        self.assertGreaterEqual(len(cmds), 11)
        for c in cmds:
            r = subprocess.run([BASH, "-n", "-c", pre + c], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{c}\n{r.stderr}")

    def test_layout_and_fstab_match_the_script(self):
        theirs = bash("SIZE_MIB=40960\n" + function("table", QTEXT) + "table").stdout
        self.assertEqual(theirs, bash(function("table_text") + f"table_text {40960 << 20}").stdout)
        self.assertEqual(function("sfdisk_table", QTEXT), function("sfdisk_table"))
        self.assertIn("SIZE=40G SIZE_MIB=40960\n", QTEXT)
        printf = re.search(r"'(printf \"UUID=.*?\"\$E\") \| cmp -s - /etc/fstab'", QTEXT).group(1)
        self.assertEqual(bash(f"R={ROOT} E={ESP}\n{printf}").stdout, GUEST_FSTAB)

    def test_three_boots_and_secure_boot(self):
        self.assertEqual(re.findall(r'^\s*vm (\S+) (rescue|disk) "\$W/(\S+)"$', QTEXT, re.M),
                         [("rescue", "rescue", "vars-rescue.fd"), ("minios", "disk", "vars-disk.fd"), ("rescue2", "rescue", "vars-rescue.fd")])
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-rescue.fd"', QTEXT)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.ms.fd" "$W/vars-disk.fd"', QTEXT)
        self.assertIn("OVMF_CODE_4M.secboot.fd", function("vm", QTEXT))
        self.assertEqual(re.findall(r"secure_boot (root|backotter) ([01])$", QCODE, re.M), [("backotter", "0"), ("root", "1")])

    def test_the_esp_is_p1(self):
        r = bash(function("esp_partuuid", QTEXT) + "esp_partuuid", GUEST_TABLE)
        self.assertEqual(r.stdout, "666788f6-cd87-460d-83bb-903b169d093b\n")

    def test_refusals_expect_the_script_s_words(self):
        want = re.findall(r'^refused (\S+) \S+ "(.*)"$', QTEXT, re.M)
        self.assertEqual([w[0] for w in want], ["usb-drive", "unknown-serial", "mounted-disk"])
        said = TEXT.replace("$SERIAL", "BKONOSUCHDISK").replace("(found: $(paste -sd ' ' - <<<\"${disks:-none}\"))", "(found: none)")
        for _, words in want:
            self.assertIn(words.replace("/dev/$TDEV", "$DISK"), said)
        self.assertLess(QTEXT.index("\nrefused mounted-disk"), QTEXT.index("$BOOTSTRAP $SERIAL $REST"))

    def test_what_it_shares(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in REAL.glob("*-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
        # What `backshot1 stage` copies.
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$',
                      (REAL / "backshot1" / "backshot1").read_text(), re.M)
        self.assertEqual(re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M).group(1).split(), m.group(1).split(","))
        rules = (TESTVM / "janitor-rules.tsv").read_text().splitlines()
        row = next(line for line in rules if line.startswith("/mnt/bko-ram/minios-wt\t"))
        self.assertEqual(row.split("\t")[1:5], ["record", "-", "report", "-"])


if __name__ == "__main__":
    unittest.main()
