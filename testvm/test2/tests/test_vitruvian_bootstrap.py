"""vitruvian-bootstrap.sh (testvm/realworld: VitruvianOS 0.7.0 trixie amd64
from the rescue stick, by the ISO's own vos-install-helper with the graphical
Installer's default choices) and its QEMU rehearsal: the arguments, the pins
(the same as docs/design/vitruvian.md's), and the Installer's texts as the
script's own functions write them: the partition plan to the byte, the
account's settings, the fstab and the partition table to compare with, how the
attributes are listed and compared, sshd's drop-in; the order of the steps.
The choice of the disk, its refusals, the take-down and the wipe, the check of
the namespaces and the clean-up run for real, with fake tools alone in PATH.
The rehearsal: its boots, its port, what it stages, how it compares the
firmware's entries, and that it expects the same layout and fstab as the script.
The private test guest vitruvian070 (class Guest): the rehearsal's
VITRUVIAN_GUEST mode, which a rehearsal never enters, and make-vitruvian.sh
around it.
No root, no disk: the script stops at its root check.  Nothing here runs a file
of the ISO's."""

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("vitruvian-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "vitruvian-bootstrap.sh"
QEMU = TESTVM / "realworld" / "vitruvian-bootstrap-qemu.sh"
MAKE = TESTVM / "make-vitruvian.sh"
BS1 = TESTVM / "realworld" / "backshot1"
DOC = TESTVM.parent / "docs" / "design" / "vitruvian.md"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()


def code(text):
    """TEXT without its comment lines."""
    return "".join(line for line in text.splitlines(keepends=True) if not line.lstrip().startswith("#"))


CODE, QCODE = code(TEXT), code(QTEXT)
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
SWAP = "0a9b8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d"
ESP = "1A2B-3C4D"
GIB = 1 << 30


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)", TEXT, re.M)
    assert m, f"no {name}= in vitruvian-bootstrap.sh"
    return m.group(1).strip('"')


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("LANGUAGE", "KEYMAP", "USERNAME", "MIN_ATTR_FILES"))
FUNCTIONS = ["swap_mib", "root_mib", "plan_text", "plan_create", "plan_format", "setup_conf", "fstab_text", "table_text",
             "sfdisk_table", "part_prefix", "menu_entries", "grub_starts", "attrs_flat", "attrs_arrived", "attr_sum", "sshd_text"]


class Base(unittest.TestCase):
    def out(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    ISO, KEYS = "/mnt/bs1-backup/backshot1/vitruvian/vos.iso", "/mnt/bs1-backup/backshot1/keys"

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def refused(self, want, *args):
        out = self.run_script(*args)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_line_reaches_the_root_check(self):
        self.assertIn("run it as root", self.run_script("BKOVOSTEST", self.ISO, self.KEYS, "vostest"))

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "BKOVOSTEST", self.ISO, self.KEYS)
        self.refused("usage:", "BKOVOSTEST", self.ISO, self.KEYS, "vostest", "extra")
        self.refused("isn't a plain serial number", "BKO VOS", self.ISO, self.KEYS, "vostest")
        self.refused("isn't a plain serial number", "S;rm", self.ISO, self.KEYS, "vostest")
        self.refused("isn't a plain host name", "BKOVOSTEST", self.ISO, self.KEYS, "Vostest")
        self.refused("isn't a plain host name", "BKOVOSTEST", self.ISO, self.KEYS, "vos.test")
        self.refused("isn't a plain host name", "BKOVOSTEST", self.ISO, self.KEYS, "vostest-")
        self.refused("absolute paths", "BKOVOSTEST", "vos.iso", self.KEYS, "vostest")
        self.refused("absolute paths", "BKOVOSTEST", self.ISO, "keys", "vostest")


class Pins(unittest.TestCase):
    def test_the_design_doc_s_checksums(self):
        doc = DOC.read_text()
        self.assertIn(f"| sha256 | `{pinned('ISO_SHA256')}` |", doc)
        table = dict(re.findall(r"^\s*\| `/([^`]+)` \| `([0-9a-f]{64})` \|$", doc, re.M))
        self.assertEqual(len(table), 6)
        pins = {p: s for s, p in re.findall(r"^(?:PINS=\")?([0-9a-f]{64})  ([^\s\"]+)\"?$", TEXT, re.M)}
        self.assertEqual({p: pins.get(p) for p in table}, table)
        # One more than the doc's: the groups vos-firstboot-commit reads.
        self.assertEqual(set(pins) - set(table), {"usr/share/vos/user-default-groups"})

    def test_the_checksums_are_read_before_the_erase(self):
        erase = CODE.index("\nerase_disk\n")
        for before in ('[[ $sum == "$ISO_SHA256" ]] || die', 'sha256sum -c --quiet - <<<"$PINS") || die',
                       '[[ $vos == "$VOS_VERSION"* ]] || die', "\ncheck_namespaces\n",
                       "attributes differ through the overlay"):
            self.assertLess(CODE.index(before), erase, before)


class Plan(Base):
    def test_sizes_of_the_rehearsal(self):
        # 40 GiB, and what a guest with 8 GiB might report as MemTotal.
        self.assertEqual(self.out("swap_mib 8128512"), "7938\n")
        self.assertEqual(self.out("swap_mib 8129535"), "7938\n")    # whole MiB, as kib / 1024 in the Installer
        self.assertEqual(self.out(f"root_mib {40 * GIB} 7938"), "32507\n")

    def test_a_disk_that_is_no_whole_number_of_mib(self):
        self.assertEqual(self.out("root_mib 512110190592 8000"), f"{488386 - 514 - 8000 - 1}\n")

    def test_plan_to_the_byte(self):
        self.assertEqual(self.out("plan_text /dev/nvme0n1 32507 7938"), """\
plan_version=1
disk=/dev/nvme0n1
table_type=gpt

[op]
kind=create_table
id=t0
type=gpt

[op]
kind=create
id=p_bios
start_mib=1
size_mib=1
gpt_type=bios_boot
role=none

[op]
kind=create
id=p_esp
start_mib=2
size_mib=512
gpt_type=esp
role=esp

[op]
kind=format
id=f_esp
target_ref=p_esp
filesystem=fat32
label=ESP
role=esp

[op]
kind=set_flags
id=sf_esp
target_ref=p_esp
flag=esp

[op]
kind=create
id=p_root
start_mib=514
size_mib=32507
gpt_type=linux
role=root

[op]
kind=format
id=f_root
target_ref=p_root
filesystem=ext4
label=vitruvian-root
role=root

[op]
kind=create
id=p_swap
start_mib=33021
size_mib=7938
gpt_type=linux_swap
role=swap

[op]
kind=format
id=f_swap
target_ref=p_swap
filesystem=swap
label=swap
role=swap
""")

    def test_the_table_is_the_plan_s(self):
        rows = [r.split() for r in self.out("table_text 32507 7938").splitlines()]
        plan = self.out("plan_text /dev/sda 32507 7938")
        creates = re.findall(r"start_mib=(\d+)\nsize_mib=(\d+)\n", plan)
        self.assertEqual([(int(r[1]), int(r[2])) for r in rows], [(int(a) * 2048, int(b) * 2048) for a, b in creates])
        # 1 MiB is free at the end of the 40 GiB disk.
        self.assertEqual(int(rows[3][1]) + int(rows[3][2]), (40 * 1024 - 1) * 2048)

    def test_sfdisk_s_dump_read_back(self):
        want = self.out("table_text 32507 7938")
        for pre in ("/dev/nvme0n1p", "/dev/sda"):
            dump = "label: gpt\ndevice: /dev/x\nunit: sectors\nfirst-lba: 34\n\n" + "".join(
                "%s%s : start= %11s, size= %11s, type=%s, uuid=01234567-89AB-CDEF-0123-456789ABCDEF\n" % (
                    pre, n, start, size, guid.upper())
                for n, start, size, guid in (r.split() for r in want.splitlines()))
            self.assertEqual(self.out("sfdisk_table", dump), want, pre)

    def test_part_prefix(self):
        self.assertEqual(self.out("part_prefix /dev/nvme0n1; part_prefix /dev/sda"), "p\n\n")


class Texts(Base):
    def test_setup_conf(self):
        with tempfile.TemporaryDirectory() as d:
            pw = Path(d, "pw")
            pw.write_text("abc123\n")
            self.assertEqual(self.out(f"setup_conf vostest {pw}"),
                             "language=en\nkeymap=us\nkeymap_variant=\nkeymap_options=\n"
                             "username=tester\nhostname=vostest\nsudo_enabled=1\nautologin=0\npassword=abc123\n")

    def test_fstab(self):
        self.assertEqual(self.out(f"fstab_text {ROOT} {SWAP} {ESP}"),
                         "# /etc/fstab - written by vos-install-helper\n"
                         f"UUID={ROOT}  /  ext4  errors=remount-ro  0  1\n"
                         "tmpfs               /tmp  tmpfs  defaults,nosuid,nodev  0  0\n"
                         f"UUID={SWAP}  none  swap  sw  0  0\n"
                         f"UUID={ESP}  /boot/efi  vfat  umask=0077,shortname=mixed,nofail  0  2\n")

    def test_sshd_drop_in(self):
        self.assertEqual([line for line in self.out("sshd_text").splitlines() if not line.startswith("#")],
                         ["PermitRootLogin prohibit-password", "Match User root",
                          "    AuthorizedKeysFile /root/.ssh/authorized_keys"])

    def test_sshd_reads_it_so(self):
        """sshd itself, with the drop-in under the script's name for it beside
        the image's two."""
        sshd = shutil.which("sshd", path="/usr/sbin:/usr/bin:/sbin")
        if not sshd or not shutil.which("ssh-keygen"):
            self.skipTest("no sshd here")
        name = re.search(r'^sshd_text >"\$T/etc/ssh/sshd_config\.d/([^"/]+)"$', TEXT, re.M).group(1)
        with tempfile.TemporaryDirectory() as t:
            d = Path(t, "d")
            d.mkdir()
            (d / name).write_text(self.out("sshd_text"))
            (d / "10-vitruvian-paths.conf").write_text("AuthorizedKeysFile /home/%u/config/settings/ssh/authorized_keys\n")
            (d / "debug.conf").write_text("PermitRootLogin yes\nPasswordAuthentication yes\n")
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", f"{t}/hk"], check=True)
            Path(t, "c").write_text(f"Include {d}/*.conf\nHostKey {t}/hk\n")

            def seen(user):
                r = subprocess.run([sshd, "-T", "-f", f"{t}/c", "-C", f"user={user},host=localhost,addr=127.0.0.1"],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, 0, r.stderr)
                return dict(line.split(" ", 1) for line in r.stdout.splitlines() if " " in line)
            root, other = seen("root"), seen("nobody")
            self.assertIn(root["permitrootlogin"], ("prohibit-password", "without-password"))
            self.assertEqual(root["authorizedkeysfile"], "/root/.ssh/authorized_keys")
            self.assertEqual(other["authorizedkeysfile"], "/home/%u/config/settings/ssh/authorized_keys")

    def test_menu_entries(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = Path(d, "grub.cfg")
            cfg.write_text('set timeout=3\nmenuentry "Vitruvian" {\n}\nif [ "$grub_platform" = "efi" ]; then\n'
                           '    menuentry "UEFI Firmware Settings" {\n    }\nfi\n')
            self.assertEqual(self.out(f"menu_entries {cfg}"), "Vitruvian\nUEFI Firmware Settings\n")


class GrubCfg(Base):
    """grub_starts on the lines that _write_shim_grubcfg writes (the ISO's
    helper, lines 936-960), with its own spacing."""

    KVER = "6.12.121+deb13-amd64"

    def cfg(self, kver=KVER, root=ROOT, resume=f"resume=UUID={SWAP}"):
        return ("search --no-floppy --fs-uuid --set=root " + root + "\nset timeout=3\n"
                'menuentry "Vitruvian" {\n'
                f"    linux ($root)/boot/vmlinuz-{kver} root=UUID={root} rw  quiet splash fsck.mode=auto fsck.repair=preen {resume}\n"
                f"    initrd ($root)/boot/initrd.img-{kver}\n}}\n"
                'menuentry "Vitruvian (Recovery)" {\n'
                f"    linux ($root)/boot/vmlinuz-{self.KVER} root=UUID={ROOT} rw  console=tty0 resume=UUID={SWAP}\n}}\n")

    def starts(self, text):
        with tempfile.TemporaryDirectory() as d:
            Path(d, "grub.cfg").write_text(text)
            return self.out(f"grub_starts {d}/grub.cfg {pinned('KVER')} {ROOT} {SWAP} && echo yes || echo no") == "yes\n"

    def test_the_helper_s_line(self):
        self.assertEqual(pinned("KVER"), self.KVER)
        self.assertTrue(self.starts(self.cfg()))

    def test_anything_else(self):
        for name, text in (("a kernel a pattern would take", self.cfg(kver="6.12.1211deb13-amd64")),
                           ("a longer kernel name", self.cfg(kver=self.KVER + ".old")),
                           ("another root", self.cfg(root=SWAP)), ("no resume", self.cfg(resume="")),
                           ("another resume", self.cfg(resume=f"resume=UUID={ROOT}")),
                           ("read-only", self.cfg().replace(" rw ", " ro ")), ("empty", "")):
            self.assertFalse(self.starts(text), name)


class Attributes(Base):
    DUMP = ("# file: .\nuser.beos.root=0x00\n\n"
            "# file: ./system/servers/app_server\nuser.beos.b=0x02\nuser.beos.a=0x01\n\n"
            "# file: ./system/My File\nuser.beos.a=0x05\n\n"
            "# file: ./home\nuser.beos.a=0x03\n\n"
            "# file: ./home/vos-live\nuser.beos.a=0x04\n\n# file: ./home/vos-live/config\nuser.beos.a=0x04\n\n"
            "# file: ./home/vos-lively\nuser.beos.a=0x06\n\n"
            "# file: ./proc\nuser.beos.a=0x04\n\n# file: ./run\nuser.beos.a=0x04\n\n"
            "# file: ./var/tmp\nuser.beos.a=0x07\n\n# file: ./var/tmp/x\nuser.beos.a=0x04\n\n")

    def test_flat(self):
        self.assertEqual(self.out("attrs_flat", self.DUMP),
                         "home\tuser.beos.a=0x03\nhome/vos-lively\tuser.beos.a=0x06\nsystem/My File\tuser.beos.a=0x05\n"
                         "system/servers/app_server\tuser.beos.a=0x01\nsystem/servers/app_server\tuser.beos.b=0x02\n"
                         "var/tmp\tuser.beos.a=0x07\n")

    def test_sum_ignores_order_and_the_file_line(self):
        want = hashlib.sha256(b"user.beos.a=0x01\nuser.beos.b=0x02\n").hexdigest()
        for dump in ("# file: a\nuser.beos.a=0x01\nuser.beos.b=0x02\n\n", "# file: b\nuser.beos.b=0x02\nuser.beos.a=0x01\n"):
            self.assertEqual(self.out("attr_sum", dump), f"2 {want}\n")
        self.assertTrue(self.out("attr_sum", "").startswith("0 "))

    @unittest.skipUnless(shutil.which("getfattr") and shutil.which("setfattr"), "no getfattr and setfattr here")
    def test_the_rehearsal_sums_as_the_script_does(self):
        # A real file: the script's own pipeline and the rehearsal's attr_sum.
        with tempfile.TemporaryDirectory() as d:
            f = Path(d, "app")
            f.write_text("x")
            for n, v in (("user.beos.b", "two\nlines"), ("user.beos.a", "one")):
                if subprocess.run(["setfattr", "-n", n, "-v", v, str(f)], capture_output=True).returncode:
                    self.skipTest("this file system has no user attributes")
            ours = self.out(f"getfattr -h -d -m '^user\\.' -e hex -- '{f}' 2>/dev/null | attr_sum")
            theirs = subprocess.run([BASH, "-c", function_in_pre("attr_sum") + f"attr_sum '{f}'"],
                                    capture_output=True, text=True)
            self.assertTrue(ours.startswith("2 "), ours)
            self.assertEqual(theirs.stdout, ours, theirs.stderr)

    def arrived(self, iso, disk):
        with tempfile.TemporaryDirectory() as d:
            for n, lines in (("iso", iso), ("disk", disk)):
                Path(d, n).write_text("".join(sorted(line + "\n" for line in lines)))
            r = self.out(f"attrs_arrived {d}/iso {d}/disk {d}/lost && echo yes || echo no").splitlines()[-1]
            return r == "yes", Path(d, "lost").read_text().splitlines()

    def test_every_attribute_must_arrive(self):
        n = int(pinned("MIN_ATTR_FILES"))
        iso = [f"f{i}\tuser.beos.a=0x01" for i in range(n)]
        self.assertEqual(self.arrived(iso, iso), (True, []))
        self.assertEqual(self.arrived(iso, iso + ["more\tuser.beos.a=0x01"]), (True, []))
        self.assertEqual(self.arrived(iso, iso[1:]), (False, iso[:1]))
        self.assertEqual(self.arrived(iso, ["f0\tuser.beos.a=0x02"] + iso[1:]), (False, iso[:1]))
        # Too few files, though each arrived; two attributes are one file.
        self.assertEqual(self.arrived(iso[1:], iso[1:]), (False, []))
        two = iso[1:] + ["f1\tuser.beos.b=0x01"]
        self.assertEqual(self.arrived(two, two), (False, []))
        self.assertEqual(self.arrived([], []), (False, []))

    def test_getfattr_s_errors_are_a_failure(self):
        for body, want in (("cat \"$D/dump\"", "yes"), ("cat \"$D/dump\"; exit 1", "no"),
                           ("cat \"$D/dump\"; echo 'getfattr: x: Input/output error' >&2", "no")):
            with tempfile.TemporaryDirectory() as d:
                Path(d, "dump").write_text(self.DUMP)
                out = self.out(f"D={d}\nlive() {{ ( {body} ); }}\n" + function("attrs")
                               + f"attrs /x {d}/list >/dev/null && echo yes || echo no; wc -l <{d}/list")
                self.assertEqual(out.split(), [want, "6"], body)

    def test_the_samples_are_compared_again_after_the_boot(self):
        looped = re.search(r"^\s*for f in ([^;]*); do\n\s*check \"\$f has the ISO's", QTEXT, re.M).group(1).split()
        self.assertEqual(looped, pinned_list("SAMPLES"))


def pinned_list(name):
    return re.search(rf'^{name}="([^"]*)"$', TEXT, re.M).group(1).split()


def pre(tp="nvme0n1p"):
    """The rehearsal's PRE, for the partitions named TP and a number."""
    quoted = re.search(r"^PRE=(\"d=/dev/\$TP\"'\n.*?')$", QTEXT, re.M | re.S).group(1)
    return subprocess.run([BASH, "-c", f"TP={tp}; printf %s {quoted}"], capture_output=True, text=True, check=True).stdout


def function_in_pre(name):
    """NAME from the rehearsal's PRE (functions run on the installed system)."""
    return re.search(rf"^{name}\(\) {{.*?; }}\n", pre(), re.M | re.S).group(0)


def exe(path, text):
    path.write_text(text)
    path.chmod(0o755)


class Helper(unittest.TestCase):
    """The ISO's helper is run as the Installer runs it, and unchanged."""

    def test_the_installer_s_command_line(self):
        self.assertIn('ARGS=(--full-install --plan "$PLAN" --bios none --swap partition:plan)\n', CODE)
        for never in ("--nvram", "--esp", "--keep-ssh", "--removable", "--allow-reformat-esp", "--allow-clobber-efi", "--swap-size"):
            self.assertNotIn(never, CODE)
        self.assertIn('setup_conf "$HOST" "$W/tester-password" | session "$HELPER" "${ARGS[@]}"', CODE)
        self.assertIn("rc=${PIPESTATUS[1]}", CODE)

    def test_in_namespaces_of_its_own(self):
        self.assertIn('session() { live /usr/bin/unshare --mount --pid --fork --kill-child --mount-proc "$@"; }', CODE)

    def test_no_apt_and_no_download(self):
        for never in ("apt-get", "apt ", "curl", "wget", "dpkg -i"):
            self.assertNotIn(never, CODE)

    def test_the_password_is_no_command_s_argument(self):
        # printf is the shell's own; setup_conf's goes into a pipe.
        self.assertEqual([line.strip() for line in CODE.splitlines() if re.search(r"\$\{?pw\b", line)],
                         ["printf '%s\\n' \"${pw:0:20}\" >\"$W/tester-password\""])
        self.assertEqual([line.strip() for line in CODE.splitlines() if '"$(cat "$2")"' in line],
                         ["printf 'password=%s\\n' \"$(cat \"$2\")\""])


class Order(unittest.TestCase):
    def test_steps(self):
        marks = ['[[ $EUID -eq 0 ]]', 'sum=$(sha256sum "$ISO"', "\nfind_disk\nrefuse_disk\n", "\ntrap cleanup EXIT", 'step "before the erase',
                 "\ncheck_namespaces\n", 'step "erasing', "\nerase_disk\n", "\nsame_disk\nnot_in_use\n", 'setup_conf "$HOST" "$W', 'step "checking what the helper made"', 'step "the attributes',
                 "\nsshd_text >", "systemctl enable ssh.service", 'step "facts"', 'step "unmounting"', "\ntrap - EXIT",
                 "((${#bad[@]} == 0)) || die", "echo BKO-VITRUVIAN-INSTALL-OK"]
        at = [CODE.index(m) for m in marks]
        self.assertEqual(at, sorted(at), list(zip(marks, at)))

        # The wipe is in erase_disk alone.
        for tool in ("wipefs -", "of=\"$DISK\""):
            self.assertNotIn(tool, CODE.replace(code(function("erase_disk")), ""), tool)


# One program for every tool that the disk's functions call.  $FAKE is a JSON
# file: "disks" {name: {type, serial, tran, fstype, mount, on: [names]}}, "mounts"
# {path: source}, "loops" {device: file}, "pvs" [[pv, uuid, vg]], "fail" [words: a
# call whose command line has one exits 1].  Calls that change something are
# written to $FAKE.log, one per line; closing a holder removes it.
FAKE = """#!/usr/bin/env python3
import json, os, sys
f = os.environ["FAKE"]
s = json.load(open(f))
tool, args = os.path.basename(sys.argv[0]), sys.argv[1:]
line = " ".join([tool] + args)
if any(w in line for w in s.get("fail", [])):
    sys.exit(f"{tool}: made to fail")
D = s["disks"]
def log():
    with open(f + ".log", "a") as o:
        o.write(line + "\\n")
def up(n):
    out = [n]
    for p in D[n].get("on", []):
        out += up(p)
    return out
def down(n):
    out = [n]
    for c in D:
        if n in D[c].get("on", []):
            out += down(c)
    return out
if tool == "lsblk":
    flags, cols, dev = "", ["NAME"], None
    it = iter(args)
    for a in it:
        if a.startswith("-"):
            flags += a[1:]
            if a.endswith("o"):
                cols = next(it).split(",")
        else:
            dev = a
    if dev is not None and dev not in D:
        sys.exit(f"lsblk: {dev}: not a block device")
    if "d" in flags:
        names = [dev] if dev else [n for n in D if D[n]["type"] == "disk"]
    else:
        names = up(dev) if "s" in flags else down(dev)
    key = {"NAME": None, "TYPE": "type", "SERIAL": "serial", "TRAN": "tran", "FSTYPE": "fstype", "MOUNTPOINTS": "mount"}
    for n in names:
        print(" ".join(n if c == "NAME" else D[n].get(key[c], "") for c in cols).rstrip())
elif tool == "findmnt":
    m = s.get("mounts", {})
    p = args[-1]
    if "--target" in args:
        while p not in m and p != "/":
            p = os.path.dirname(p)
    if p not in m:
        sys.exit(1)
    print(m[p])
elif tool == "losetup":
    print(s["loops"][args[-1]] + "  ")
elif tool == "pvs":
    for r in s.get("pvs", []):
        print("  " + "|".join(r))
elif tool == "blockdev":
    if args[0] == "--getsz":
        print(83886080)
elif tool in ("cryptsetup", "dmsetup", "mdadm"):
    n = args[-1]
    if len(down(n)) > 1:
        sys.exit(f"{n} is busy")
    log()
    del D[n]
    json.dump(s, open(f, "w"))
elif tool in ("wipefs", "dd"):
    log()
"""
FAKED = ("lsblk", "findmnt", "losetup", "pvs", "blockdev", "cryptsetup", "dmsetup", "mdadm", "wipefs", "dd", "udevadm")
REAL = ("awk", "sed", "grep", "sort", "tac", "paste", "cut", "wc", "uniq", "tr", "python3", "env", "cat", "date", "sleep", "sh")
# Names that no machine has: were a real tool ever called, it would find no
# such device.
T0, U0, X0 = "/dev/bkofake0", "/dev/bkofakeusb", "/dev/bkofakeother"


class Disk(unittest.TestCase):
    """The functions that choose, refuse, take down and wipe the disk."""

    NAMES = ("is_block", "find_disk", "on_disk", "not_in_use", "refuse_disk", "same_disk", "holders", "whole_stack",
             "take_down", "erase_disk")

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for n in REAL:
            os.symlink(shutil.which(n), self.bin / n)
        for n in FAKED:
            (self.bin / n).write_text(FAKE.replace("/usr/bin/env python3", shutil.which("python3")))
            (self.bin / n).chmod(0o755)
        self.state = {
            "disks": {T0: {"type": "disk", "serial": "TARGET", "tran": "nvme"},
                      T0 + "p1": {"type": "part", "on": [T0]}, T0 + "p2": {"type": "part", "on": [T0]},
                      U0: {"type": "disk", "serial": "DRIVE", "tran": "usb"}, U0 + "1": {"type": "part", "on": [U0]},
                      X0: {"type": "disk", "serial": "OTHER", "tran": "sata"}, X0 + "1": {"type": "part", "on": [X0]}},
            "mounts": {"/": "overlay", "/drive": U0 + "1"}}
        self.disks = self.state["disks"]
        self.mountinfo = "30 1 0:28 / / rw - overlay overlay rw\n"

    def run_it(self, body, serial="TARGET", disk=T0):
        f = self.t / "state.json"
        f.write_text(json.dumps(self.state))
        log = self.t / "state.json.log"
        log.unlink(missing_ok=True)
        (self.t / "mountinfo").write_text(self.mountinfo)
        script = ("set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n" + "".join(function(n) for n in self.NAMES)
                  # No node of a fake device exists: those of $FAKE are the block devices.
                  + "is_block() { grep -qF \"\\\"$1\\\": {\" \"$FAKE\"; }\n"
                  + f"SERIAL={serial} DISK={disk} ISO=/drive/vos.iso KEYS=/drive/keys MOUNTINFO={self.t}/mountinfo\n" + body + "\necho fine\n")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": str(self.bin), "FAKE": str(f), "LC_ALL": "C"})
        self.calls = log.read_text().splitlines() if log.exists() else []
        return r

    def ok(self, body, **kw):
        r = self.run_it(body, **kw)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(r.stdout.endswith("fine\n"), r.stdout)
        return r.stdout

    def refused(self, want, body, **kw):
        r = self.run_it(body, **kw)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertNotIn("fine", r.stdout)
        self.assertIn("die: ", r.stdout)
        self.assertIn(want, r.stdout)
        self.assertEqual(self.calls, [])

    CHOOSE = "DISK=\nfind_disk\nrefuse_disk\necho \"disk $DISK\""

    def test_the_disk_with_the_serial(self):
        self.assertIn(f"disk {T0}\n", self.ok(self.CHOOSE))
        self.assertIn(f"disk {X0}\n", self.ok(self.CHOOSE, serial="OTHER"))

    def test_serials(self):
        self.refused("not exactly one disk has serial NONE (found: none)", self.CHOOSE, serial="NONE")
        self.refused("not exactly one disk has serial TARGE ", self.CHOOSE, serial="TARGE")
        self.disks[X0]["serial"] = "TARGET"
        self.refused(f"not exactly one disk has serial TARGET (found: {T0} {X0})", self.CHOOSE)

    def test_usb(self):
        self.refused("is a USB disk", self.CHOOSE, serial="DRIVE")

    def test_the_iso_s_the_keys_and_the_stick_s_disk(self):
        for src in (T0 + "p1", T0 + "p1[/sub]"):
            self.state["mounts"]["/drive"] = src
            self.refused(f"/drive/vos.iso is on {T0}", self.CHOOSE)
        self.state["mounts"].update({"/drive": U0 + "1[/sub]", "/drive/keys": T0 + "p2"})
        self.refused(f"/drive/keys is on {T0}", self.CHOOSE)
        del self.state["mounts"]["/drive/keys"]
        self.ok(self.CHOOSE)
        self.state["mounts"]["/cdrom"] = T0 + "p1"
        self.mountinfo += "31 30 259:1 / /cdrom ro - iso9660 x ro\n"
        self.refused(f"the stick is on {T0}", self.CHOOSE)
        # Two mounts on one another: each is looked at.
        self.state["mounts"]["/cdrom"] = U0 + "1\n" + T0 + "p1"
        self.refused(f"the stick is on {T0}", self.CHOOSE)
        del self.state["mounts"]["/cdrom"]
        self.refused("findmnt can't tell what the stick", self.CHOOSE)

    def test_through_md_and_loop_devices(self):
        self.disks["/dev/md0"] = {"type": "raid1", "on": [X0 + "1", T0 + "p1"]}
        self.state["mounts"]["/drive"] = "/dev/md0"
        self.refused(f"/drive/vos.iso is on {T0}", self.CHOOSE)
        self.disks["/dev/loop7"] = {"type": "loop"}
        self.state["loops"] = {"/dev/loop7": "/inner/x.img"}
        self.state["mounts"].update({"/drive": "/dev/loop7", "/inner": T0 + "p2"})
        self.refused(f"/drive/vos.iso is on {T0}", self.CHOOSE)
        self.state["mounts"]["/inner"] = U0 + "1"
        self.ok(self.CHOOSE)

    def test_mounted(self):
        for m in ("/mnt", "[SWAP]"):
            self.disks[T0 + "p2"]["mount"] = m
            self.refused(f"something on {T0} is mounted", self.CHOOSE)
            self.refused(f"something on {T0} is mounted", "erase_disk")

    def test_a_tool_that_fails_is_a_refusal(self):
        for words, want in (("lsblk -dnrpo", "lsblk can't list the disks"), ("lsblk -dno TRAN", "how"),
                            ("lsblk -snlpo", "lsblk can't tell which disk holds"), ("findmnt", "findmnt can't tell what holds"),
                            ("MOUNTPOINTS", "lsblk can't list what is mounted")):
            self.state["fail"] = [words]
            self.refused(want, self.CHOOSE)
        self.state["fail"] = []
        self.state["mounts"]["/drive"] = "/dev/bkofakegone"
        self.refused("is no block device here", self.CHOOSE)
        self.state["mounts"]["/drive"] = ""
        self.refused("can't tell what /drive/vos.iso is mounted from", self.CHOOSE)

    def test_the_wipe(self):
        self.ok("erase_disk")
        self.assertEqual(self.calls, [f"wipefs -aq {T0}p2 {T0}p1 {T0}",
                                      f"dd if=/dev/zero of={T0} bs=1M count=4 conv=fsync status=none",
                                      f"dd if=/dev/zero of={T0} bs=512 seek=83884032 count=2048 conv=fsync status=none"])

    def test_the_name_moved_to_another_disk(self):
        self.disks[T0]["serial"], self.disks[X0]["serial"] = "OTHER", "TARGET"
        self.refused("is no longer the disk with serial TARGET (now: disk OTHER)", "erase_disk")
        self.refused("is no longer", "same_disk")
        del self.disks[T0]["serial"]
        self.refused("is no longer", "same_disk")
        self.state["fail"] = ["TYPE,SERIAL"]
        self.refused("can't read", "same_disk")

    def lvm(self, pvs, active):
        """LVM on LUKS on p2, as [pv, uuid, group] rows; with a volume if ACTIVE."""
        self.disks[T0 + "p2"]["fstype"] = "crypto_LUKS"
        self.disks["/dev/mapper/c"] = {"type": "crypt", "fstype": "LVM2_member", "on": [T0 + "p2"]}
        self.state["pvs"] = pvs
        if active:
            self.disks["/dev/mapper/vg-root"] = {"type": "lvm", "on": ["/dev/mapper/c"]}

    def test_a_volume_group_of_its_own_is_taken_down(self):
        # Another group with the same name on the other disk is let alone.
        self.lvm([["/dev/mapper/c", "u1", "vg"], [X0 + "1", "u2", "vg"]], True)
        self.ok("erase_disk")
        self.assertEqual(self.calls[:3], ["dmsetup remove /dev/mapper/vg-root", "cryptsetup close /dev/mapper/c",
                                          f"wipefs -aq {T0}p2 {T0}p1 {T0}"])

    def test_a_volume_group_on_two_disks(self):
        for other in (X0 + "1", "[unknown]"):
            for active in (False, True):
                self.setUp()
                self.lvm([["/dev/mapper/c", "u1", "vg"], [other, "u1", "vg"]], active)
                self.refused(f"the volume group vg on {T0} also has {other}", "erase_disk")

    def test_a_volume_on_two_disks(self):
        # By lsblk alone, whatever pvs says.
        self.lvm([["/dev/mapper/c", "u1", "vg"]], True)
        self.disks["/dev/mapper/vg-root"]["on"].append(X0 + "1")
        self.refused(f"also sits on {X0}", "erase_disk")

    def test_volumes_that_pvs_can_t_tell_about(self):
        self.lvm([], False)
        self.refused("is an LVM volume that pvs doesn't know", "erase_disk")
        self.lvm([["/dev/mapper/c", "u1", "vg"]], False)
        self.state["fail"] = ["pvs"]
        self.refused("pvs can't list", "erase_disk")
        self.state["fail"] = []
        (self.bin / "pvs").unlink()
        self.refused("is an LVM volume that pvs doesn't know", "erase_disk")

    def test_holders_that_stay_or_are_unknown(self):
        self.disks["/dev/mapper/c"] = {"type": "crypt", "on": [T0 + "p2"]}
        self.state["fail"] = ["cryptsetup"]
        self.refused(f"{T0} still has /dev/mapper/c on it", "erase_disk")
        self.disks["/dev/mapper/c"]["type"] = "mpath"
        self.refused("is a mpath", "erase_disk")
        self.state["fail"] = ["lsblk -lnpo NAME,TYPE"]
        self.refused("lsblk can't list what sits on", "erase_disk")

    def test_a_thin_pool_needs_more_than_one_round(self):
        p = "/dev/mapper/vg-"
        self.state["pvs"] = [[T0 + "p2", "u1", "vg"]]
        self.disks[p + "tmeta"] = {"type": "lvm", "on": [T0 + "p2"]}
        self.disks[p + "tdata"] = {"type": "lvm", "on": [T0 + "p2"]}
        self.disks[p + "tpool"] = {"type": "lvm", "on": [p + "tmeta", p + "tdata"]}
        self.disks[p + "thin"] = {"type": "lvm", "on": [p + "tpool"]}
        self.ok("erase_disk")
        self.assertEqual(sorted(self.calls[:4]), [f"dmsetup remove {p}{n}" for n in ("tdata", "thin", "tmeta", "tpool")])


class Namespaces(unittest.TestCase):
    """check_namespaces, with live and session as the test has them."""

    CHROOT = "if [ \"$1\" = --chroot ]; then exit %s; fi"

    def check(self, session='"$@"', plain=0, inside=1, says="", settle="exit 0"):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            for n, body in (("systemd-detect-virt", f"[ -n \"$IN\" ] || exit {plain}\n{says}\nexit {inside}"),
                            ("udevadm", f"echo x >>'{t}/tries'\n{settle}"), ("sleep", "exit 0")):
                (b / n).write_text(f"#!/bin/sh\n{body}\n")
                (b / n).chmod(0o755)
            r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                "live() { \"$@\"; }\n" f"session() {{ export IN=1; {session}; }}\n"
                                + function("check_namespaces") + "check_namespaces\necho fine\n"],
                               capture_output=True, text=True, timeout=30, env={"PATH": f"{b}:/usr/bin:/bin", "IN": ""})
            tries = Path(t, "tries")
            return r.returncode, r.stdout, len(tries.read_text().split()) if tries.exists() else 0

    def refused(self, want, **kw):
        rc, out, tries = self.check(**kw)
        self.assertEqual(rc, 1, out)
        self.assertIn("die: ", out)
        self.assertIn(want, out)
        return out, tries

    def test_good(self):
        rc, out, tries = self.check()
        self.assertEqual((rc, tries), (0, 1), out)
        self.assertRegex(out, r"^udevadm settle in the live root: exit 0 after \d+ s\nfine\n$")

    def test_a_session_that_does_not_start(self):
        self.refused("namespaces don't start", session="echo 'unshare: failed' >&2; return 1")
        self.refused("can't tell", session="return 0")

    def test_detect_virt(self):
        self.refused("still sees a chroot", inside=0)
        self.refused("can't tell", says="echo 'Failed to check for chroot() environment: Permission denied' >&2")
        self.refused("can't tell", inside=127)
        self.refused("its answer means nothing", plain=1)

    def test_settle(self):
        self.assertEqual(self.refused("udevadm settle fails", settle="exit 1")[1], 2)
        self.refused("udevadm still sees a chroot", settle="echo 'Running in chroot, ignoring request.' >&2; exit 0")
        # Once is allowed.
        rc, out, tries = self.check(settle="[ $(wc -l <\"${0%/bin/*}/tries\") -gt 1 ]")
        self.assertEqual((rc, tries), (0, 2), out)
        self.assertIn("exit 1 after", out)
        self.assertIn("exit 0 after", out)


class CleanUp(unittest.TestCase):
    """teardown and cleanup, with fake findmnt and umount."""

    def run_it(self, body, umount, **kw):
        with tempfile.TemporaryDirectory() as t:
            b, w = Path(t, "bin"), Path(t, "w")
            b.mkdir()
            w.mkdir()
            Path(t, "mounted").touch()
            for n, text in (("findmnt", f"[ -e '{t}/mounted' ] && echo '{w}'"), ("sleep", "exit 0"),
                            ("umount", f"echo \"$*\" >>'{t}/calls'\n" + umount.replace("DONE", f"rm '{t}/mounted'"))):
                (b / n).write_text(f"#!/bin/sh\n{text}\n")
                (b / n).chmod(0o755)
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW='{w}'\nin_chroot_procs() {{ [[ -n ${{PROCS:-}} ]] && echo 999999999 || true; }}\n"
                                + function("teardown") + function("cleanup") + body],
                               text=True, timeout=30, stderr=subprocess.PIPE, env={"PATH": f"{b}:/usr/bin:/bin", **kw.pop("env", {})}, **kw)
            return r, Path(t, "calls").read_text().splitlines(), w.exists()

    def test_teardown_says_whether_it_was_clean(self):
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy", "DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.stdout, len(calls)), ("clean\n", 1))
        # Busy for a moment is no failure.
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy",
                                  "[ $(wc -l <\"${0%/bin/*}/calls\") -gt 2 ] || exit 1; DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.stdout, len(calls)), ("clean\n", 3))
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy", "case $* in *' -l '*) DONE ;; *) exit 1 ;; esac",
                                  stdout=subprocess.PIPE)
        self.assertEqual(r.stdout, "lazy\n")
        self.assertIn("-R -l", calls[-1])

    def test_a_lazy_unmount_is_no_success(self):
        end = CODE[CODE.index("\nteardown || bad+="):]
        r, _, _ = self.run_it("die() { echo \"die: $*\"; exit 1; }\nbad=()\n" + end,
                              "case $* in *' -l '*) DONE ;; *) exit 1 ;; esac", stdout=subprocess.PIPE)
        self.assertEqual(r.returncode, 1)
        self.assertIn("die: 1 checks failed: unmounting", r.stdout)
        self.assertNotIn("BKO-VITRUVIAN-INSTALL-OK", r.stdout)
        r, _, _ = self.run_it("die() { exit 1; }\nbad=()\n" + end, "DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.returncode, r.stdout), (0, "BKO-VITRUVIAN-INSTALL-OK\n"))

    def test_cleanup_ends_though_nobody_reads(self):
        rd, wr = os.pipe()
        os.close(rd)
        try:
            # Python ignores SIGPIPE; subprocess gives the child the default
            # back.  Teardown's echo about the processes meets the closed pipe.
            r, calls, left = self.run_it("trap cleanup EXIT\nexit 1", "DONE", stdout=wr, env={"PROCS": "1"})
        finally:
            os.close(wr)
        self.assertEqual((r.returncode, calls, left), (1, ["-R " + calls[0].split(" ", 1)[1]], False), r.stderr)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU, MAKE):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_the_commands_run_on_the_guest_parse(self):
        cmds = re.findall(r"^\s*vos \"[^\n]*?\"\s*(?:\\\n\s*)?'(.*?)'$", QTEXT, re.M | re.S)
        self.assertGreaterEqual(len(cmds), 20)
        for c in cmds:
            r = subprocess.run([BASH, "-n", "-c", pre() + c], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{c}\n{r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: vitruvian-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)


class Rehearsal(Base):
    def test_layout_and_fstab_match_the_script(self):
        body = function("table", QTEXT) + function("sfdisk_table", QTEXT)
        self.assertEqual(function("sfdisk_table", QTEXT), function("sfdisk_table"))
        r = subprocess.run([BASH, "-c", body + "table 32507 7938"], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.out("table_text 32507 7938"))
        printf = re.search(r"'(printf \"# /etc/fstab .*?\"\$E\") \| cmp -s - /etc/fstab'", QTEXT).group(1)
        r = subprocess.run([BASH, "-c", f"R={ROOT} S={SWAP} E={ESP}\n{printf}"], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.out(f"fstab_text {ROOT} {SWAP} {ESP}"))
        self.assertIn("SIZE=40G SIZE_MIB=40960", QTEXT)
        self.assertIn(f"KVER={pinned('KVER')}\n", QTEXT)

    def test_what_it_reads_in_the_log_is_what_the_script_prints(self):
        for ours, theirs in (("echo BKO-VITRUVIAN-INSTALL-OK", "BKO-VITRUVIAN-INSTALL-OK"),
                             ('echo "layout: root $ROOT_MIB MiB, swap $SWAP_MIB MiB', r"^layout: root ([0-9]+) MiB, swap ([0-9]+) MiB"),
                             ('echo "udevadm settle in the live root: exit $rc ', "^udevadm settle in the live root: exit 0 "),
                             ('echo "attributes: $p $a"', "s|^attributes: $1 ||p")):
            self.assertIn(ours, TEXT)
            self.assertIn(theirs, QTEXT)

    def test_three_boots_and_an_empty_store_for_the_disk(self):
        boots = re.findall(r'^\s*vm (\S+) (rescue|disk) "\$W/(\S+)"$', QTEXT, re.M)
        self.assertEqual(boots, [("rescue", "rescue", "vars-rescue.fd"), ("vitruvian", "disk", "vars-disk.fd"),
                                 ("rescue2", "rescue", "vars-disk.fd")])
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-disk.fd"', QTEXT)
        self.assertEqual(len(re.findall(r"^\s*adopt$", QTEXT, re.M)), 1)

    def test_guest(self):
        vm = function("vm", QTEXT)
        for want in ("-m 8192", "-vga none -device virtio-vga", "OVMF_CODE_4M.secboot.fd",
                     '-device "nvme,drive=internal,serial=$SERIAL"', "is taken (another session's VM?)"):
            self.assertIn(want, vm)
        self.assertIn("SERIAL=BKOVOSTEST HOST=vostest\n", QTEXT)

    def test_boot_entries_are_compared(self):
        uuid = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0"
        base = ("BootCurrent: 0002\nBootOrder: 0002,0001\nBoot0001* UEFI QEMU NVMe Ctrl BKOVOSTEST 1\tNode(2,1,00)\n"
                "Boot0002* UEFI QEMU USB\tNode(2,1,01)\n")
        new = base.replace("0002,0001", "0003,0002,0001") + f"Boot0003* Debian\tHD(2,GPT,{uuid},0x1000,0x100000)/File(x)\n"
        fns = "".join(function(n, QTEXT) for n in ("boot_entries", "same_entries", "no_disk_entry", "esp_partuuid"))
        with tempfile.TemporaryDirectory() as d:
            for tag, text in (("a", base), ("b", base.replace("BootCurrent: 0002", "BootCurrent: 0001")), ("new", new), ("none", "")):
                Path(d, f"firmware-{tag}.txt").write_text(text)
            dump = (f"/dev/nvme0n1p1 : start= 2048, size= 2048, type=X, uuid={ROOT.upper()}\n"
                    f"/dev/nvme0n1p2 : start= 4096, size= 1048576, type=X, uuid={uuid.upper()}\n")

            def says(cmd, dump=dump):
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={d}\n{fns}ESP_PARTUUID=$(esp_partuuid)\n{cmd} && echo yes || echo no"],
                                   input=dump, capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, 0, r.stderr)
                return r.stdout.strip()
            self.assertEqual([says(c) for c in ("same_entries a b", "same_entries a new", "same_entries none none", "same_entries a none")],
                             ["yes", "no", "no", "no"])
            self.assertEqual([says(c) for c in ("no_disk_entry a", "no_disk_entry new", "no_disk_entry none")], ["yes", "no", "no"])
            self.assertEqual(says("no_disk_entry a", dump=""), "no")

    def test_refusals_expect_the_script_s_words(self):
        want = re.findall(r'^refused (\S+) \S+ "(.*)"$', QTEXT, re.M)
        self.assertEqual([w[0] for w in want], ["usb-drive", "unknown-serial", "mounted-disk"])
        said = TEXT.replace("$SERIAL", "BKONOSUCHDISK").replace("(found: $(paste -sd ' ' - <<<\"${disks:-none}\"))", "(found: none)")
        for _, words in want:
            self.assertIn(words.replace("/dev/$TDEV", "$DISK"), said)
        self.assertLess(QTEXT.index("\nrefused mounted-disk"), QTEXT.index("$BOOTSTRAP $SERIAL $REST"))

    def test_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)

    def test_disk_dir_and_the_key_script(self):
        self.assertIn("D=${DISK_DIR:-$W}", QTEXT)
        self.assertIn('INTERNAL=$(cd "$D" && pwd)/internal.qcow2', QTEXT)
        self.assertIn('"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key', QTEXT)

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))

    def test_the_janitor_knows_the_work_dir(self):
        rules = (TESTVM / "janitor-rules.tsv").read_text().splitlines()
        row = next(line for line in rules if line.startswith("/mnt/bko-ram/vitruvian-wt\t"))
        self.assertEqual(row.split("\t")[1:5], ["record", "-", "report", "-"])
        self.assertTrue(any(line.startswith("/bkoscratch/*-wt\t") for line in rules))

    def test_the_password_can_be_typed(self):
        # type-luks-passphrase.py takes lower-case letters and digits only.
        self.assertIn("tr -dc 'a-z0-9'", CODE)
        self.assertTrue((TESTVM / "omarchy" / "type-luks-passphrase.py").is_file())
        self.assertNotIn("tester-password", "".join(line for line in QCODE.splitlines() if "echo" in line))


class Guest(unittest.TestCase):
    """The vitruvian070 test guest: the rehearsal's VITRUVIAN_GUEST mode (a
    virtio disk of the rehearsal's size, vm-run --no-secure-boot's firmware,
    the first boot of the disk alone, a setup script in the place of bs1-adopt
    and the login), and make-vitruvian.sh around it: the setup script on the
    installer's own grub.cfg, the check boot's checks, a whole build with
    stand-ins for the rehearsal and the VM.  vitruvian-bootstrap.sh has no
    guest case."""

    NAME = "vitruvian070"
    ISO = "vos-0.7.0-trixie-amd64-uefi.iso"
    HEAD = re.compile(r"^SERIAL=BKOVOSTEST.*?^SIZE=[^\n]*\n", re.M | re.S)
    KARGS = "console=tty0 console=ttyS0,115200n8"
    OPTIONS = "--uefi --no-secure-boot --vga virtio --disk-serials BKOVOSTEST --memory 4096"
    KVER = "6.12.121+deb13-amd64"
    WORDS = f"root=UUID={ROOT} rw  quiet splash fsck.mode=auto fsck.repair=preen resume=UUID={SWAP}"
    DEFAULT = "quiet splash loglevel=3 systemd.show_status=0 rd.udev.log_priority=3 fsck.mode=auto fsck.repair=preen"
    # As the helper's _write_shim_grubcfg writes it (the rehearsal's vitruvian-facts.txt).
    GRUB_CFG = (f"insmod part_gpt\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nset timeout=3\n"
                f'menuentry "Vitruvian" {{\n    linux ($root)/boot/vmlinuz-{KVER} {WORDS}\n    initrd ($root)/boot/initrd.img-{KVER}\n}}\n'
                + "".join(f'menuentry "Vitruvian ({n})" {{\n    linux ($root)/boot/vmlinuz-@K root=UUID={ROOT} rw  console=tty0 '
                          f"console=ttyS0,115200 earlyprintk=ttyS0,115200 {w}\n    initrd ($root)/boot/initrd.img-@K\n}}\n"
                          for n, w in (("Safe Mode", "vitruvian.safemode noresume"), ("Recovery", "vitruvian.recovery noresume"),
                                       ("SSH Debug", f"vitruvian.sshdebug resume=UUID={SWAP}"))).replace("@K", KVER)
                + 'if [ "$grub_platform" = "efi" ]; then\n    menuentry "UEFI Firmware Settings" {\n        fwsetup\n    }\nfi\n')
    CMDLINE = f"BOOT_IMAGE=(hd0,gpt3)/boot/vmlinuz-{KVER} {WORDS.replace('  ', ' ')} {KARGS}\n"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="vos-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.make = MAKE.read_text()

    def bash(self, script, stdin=None, **env):
        r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=60, input=stdin,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t), **env})
        return r.returncode, r.stdout, r.stderr

    # --- The rehearsal's guest mode ---

    def vm(self, args, guest=""):
        """What the rehearsal's head sets, and vm ARGS' QEMU command line."""
        log = self.t / "qemu-argv"
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"VITRUVIAN_GUEST": guest, "VITRUVIAN_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        rc, out, err = self.bash(f"python3() {{ :; }}\nW={self.t} OVMF=/o PORT=3063 INTERNAL=/i.qcow2 BIG=mybig512\n{self.HEAD.search(QTEXT).group(0)}"
                                 + function("vm", QTEXT) + f'vm {args} /v.fd\nwait\necho "$HOST $TDEV $TP $SIZE $SIZE_MIB"\n', **env)
        self.assertEqual(rc, 0, err)
        return out.strip(), log.read_text().splitlines()

    @staticmethod
    def devices(argv):
        return [a for a in argv if re.match(r"(virtio-blk-pci|nvme|usb-storage),", a)]

    def test_the_rehearsal_is_unchanged(self):
        nvme, big = "nvme,drive=internal,serial=BKOVOSTEST", "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512"
        stick = "usb-storage,bus=usb.0,drive=stick,bootindex=1"
        for args, disks in (("rescue rescue", [nvme, big, stick]), ("vitruvian disk", [nvme, big])):
            names, argv = self.vm(args)
            self.assertEqual(names, "vostest nvme0n1 nvme0n1p 40G 40960")
            self.assertEqual(self.devices(argv), disks)
            for want in ("q35,smm=on", "driver=cfi.pflash01,property=secure,value=on", "virtio-vga", "if=pflash,format=raw,unit=1,file=/v.fd",
                         "if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd"):
                self.assertEqual(argv.count(want), 1, want)
        self.assertEqual(re.findall(r"^GUEST=.*", QTEXT, re.M), ["GUEST=${VITRUVIAN_GUEST:-}      # a guest's install (above)"])

    def test_the_guest_s_hardware(self):
        names, argv = self.vm("rescue rescue", self.NAME)
        self.assertEqual(names, "vitruvian070 vda vda 40G 40960")
        self.assertEqual(self.devices(argv), ["virtio-blk-pci,drive=internal,serial=BKOVOSTEST", "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512",
                                              "usb-storage,bus=usb.0,drive=stick,bootindex=1"])
        # The first boot: the disk alone.
        names, argv = self.vm("vitruvian disk", self.NAME)
        self.assertEqual(self.devices(argv), ["virtio-blk-pci,drive=internal,serial=BKOVOSTEST"])
        self.assertEqual([a for a in argv if a.startswith("q35")], ["q35"])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertIn("if=pflash,format=raw,unit=1,file=/v.fd", argv)
        self.assertIn("virtio-vga", argv)
        self.assertFalse([a for a in argv if "secboot" in a or "property=secure" in a or "mybig512" in a or "bootindex" in a], argv)

    def test_no_partition_is_named_by_hand(self):
        self.assertEqual(re.findall(r"nvme0n1\w*|\bvda\w*", QCODE), ["nvme0n1", "nvme0n1p", "vda", "vda"])
        self.assertNotRegex(QCODE, r"TDEV\}?p?[1-4]|\$\{d\}p")
        for tp in ("nvme0n1p", "vda"):
            exe(self.bin / "blkid", "#!/bin/sh\necho \"$*\"\n")
            rc, out, err = self.bash(pre(tp) + 'echo "$d|$R|$S|$E"')
            self.assertEqual(out, f"/dev/{tp}|" + "|".join(f"-p -s UUID -o value /dev/{tp}{n}" for n in (3, 4, 2)) + "\n", err)

    def test_the_script_takes_a_virtio_disk(self):
        """vda is found by its serial, refused for nothing, and its partitions
        are named without a p."""
        exe(self.bin / "lsblk", "#!/bin/sh\ncase \"$1 $2\" in\n'-dnrpo NAME,TYPE,SERIAL') printf '/dev/sda disk BKOMYBIG512\\n/dev/vda disk BKOVOSTEST\\n' ;;\n"
                                "'-dno TRAN') echo virtio ;;\n'-snlpo NAME,TYPE') printf '/dev/sda1 part\\n/dev/sda disk\\n' ;;\n'-nro MOUNTPOINTS') echo ;;\n*) exit 9 ;;\nesac\n")
        exe(self.bin / "findmnt", "#!/bin/sh\necho /dev/sda1\n")
        (self.t / "mountinfo").write_text("")
        body = "".join(function(f) for f in ("die", "find_disk", "on_disk", "not_in_use", "refuse_disk", "part_prefix"))
        rc, out, err = self.bash(f"{body}is_block() {{ true; }}\nSERIAL=BKOVOSTEST ISO=/x/iso KEYS=/x/keys MOUNTINFO={self.t}/mountinfo\n"
                                 'find_disk\nrefuse_disk\necho "$DISK$(part_prefix "$DISK")3"')
        self.assertEqual((rc, out), (0, "/dev/vda3\n"), err)
        for word in ("GUEST", "ttyS0"):
            self.assertNotIn(word, TEXT)

    def test_needs_its_setup_script(self):
        (self.t / "empty").write_text("")
        for setup in ("", f"VITRUVIAN_GUEST_SETUP={self.t}/none", f"VITRUVIAN_GUEST_SETUP={self.t}/empty"):
            rc, out, err = self.bash(f"VITRUVIAN_GUEST={self.NAME}\n{setup}\n{self.HEAD.search(QTEXT).group(0)}echo went on")
            self.assertEqual((rc, out), (2, ""), setup)
            self.assertIn("VITRUVIAN_GUEST needs VITRUVIAN_GUEST_SETUP", err)

    def test_the_refusals_come_first_and_adopt_never(self):
        setup = QTEXT.index("ON_TIMEOUT=600 on root 'bash -s' <\"$VITRUVIAN_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("\nrefused mounted-disk"), setup)
        self.assertNotIn("GUEST", QTEXT[QTEXT.index('echo "== rescue: the stick'):QTEXT.index("\nBS1=$B/backshot1\n")])
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm rescue2 rescue"))
        rest = QTEXT[setup:stop]
        other = rest[rest.index("\n        else\n"):rest.index("\n        fi\n        vm_off")]
        for line in ("            adopt\n", "            desktop\n"):
            self.assertIn(line, other)
            self.assertEqual(QTEXT.count(line), 1)
        self.assertIn('check "V\\\\OS powered off by itself" test "$OFF" = yes', rest)

    def test_the_guest_s_boot_entry(self):
        misc = "Boot0001* UEFI Misc Device\tNode(2,1,d041030a00000000)/Node(1,1,0003)\n"
        entries = ("BootCurrent: 0001\nBootOrder: 0000,0001,0002\nBoot0000* UiApp\tNode(4,7,aa)/Node(4,6,bb)\n" + misc
                   + "Boot0002* UEFI PXEv4 (MAC:525400123456)\tNode(2,1,d0)/Node(1,1,02)\n"
                   f"Boot0003* Vitruvian\tHD(2,GPT,{ROOT},0x1000,0x100000)/File(x)\nBoot0004* EFI Internal Shell\tNode(4,7,aa)\n")
        (self.t / "firmware-vitruvian.txt").write_text(entries)
        for number, want in (("0001", 0), ("0000", 1), ("0002", 1), ("0003", 1), ("0004", 1), ("0005", 1), ("", 1)):
            rc, out, err = self.bash(f"W={self.t}\n{function('own_disk_entry', QTEXT)}own_disk_entry '{number}' && exit 0; exit 1")
            self.assertEqual(rc, want, number)

    # --- make-vitruvian.sh's scripts for the guest ---

    def constants(self):
        return "".join(re.search(rf"^{n}=.*\n", self.make, re.M).group(0) for n in ("USERNAME", "KARGS", "SERIAL_MARK"))

    def heredoc_function(self, name):
        """A function of make-vitruvian.sh whose heredoc has functions of its own."""
        return re.search(rf"^{name}\(\) {{\n.*?^SH\n}}\n", self.make, re.M | re.S).group(0)

    def test_setup_script(self):
        rc, s, err = self.bash(self.constants() + self.heredoc_function("setup_script") + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(rc, 0, err)
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        # As little as that: no update-grub (its name is in comments only), no service, no package, no initramfs.
        for word in ("update-grub", "grub-mkconfig", "grub-install", "update-initramfs", "apt", "systemctl", "getty", "sed -i"):
            self.assertNotIn(word, code(s))
        d, cfg, grub = self.t / "grub.d", self.t / "grub.cfg", self.t / "grub"
        d.mkdir()
        grub.write_text(f'GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="{self.DEFAULT}"\nGRUB_CMDLINE_LINUX="rw"\n')
        cfg.write_text(self.GRUB_CFG)
        cfg.chmod(0o600)
        inode = cfg.stat().st_ino
        password = self.t / "tester-password"
        password.write_text("x\n")
        for f in ("id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        exe(self.bin / "stat", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "grub-script-check", f"#!/bin/sh\n[ -s \"$1\" ] && [ ! -e {self.t}/unparsable ]\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", f"#!/bin/sh\necho \"$*\" >{self.t}/chpasswd.args\ncat >{self.t}/chpasswd.in\n")
        body = s
        for old, new in (("d=/etc/default/grub.d\n", f"d={d}\n"), (". /etc/default/grub;", f". {grub};"),
                         ("c=/boot/grub/grub.cfg\n", f"c={cfg}\n"), ("/root/tester-password", password)):
            self.assertIn(old, body)
            body = body.replace(old, str(new))
        farm = d / "99-bko-test-guest.cfg"
        want = self.GRUB_CFG.replace(f"{self.WORDS}\n", f"{self.WORDS} {self.KARGS}\n", 1)
        self.assertNotEqual(want, self.GRUB_CFG)
        for _ in range(2):      # a second run changes nothing
            rc, out, err = self.bash(body)
            self.assertEqual(rc, 0, out + err)
            self.assertNotIn("$6$salt", out + err)
            self.assertEqual(cfg.read_text(), want)
            self.assertEqual((cfg.stat().st_mode & 0o777, cfg.stat().st_ino), (0o600, inode))
            self.assertEqual(farm.read_text().splitlines()[1:], [f'GRUB_CMDLINE_LINUX_DEFAULT="{self.DEFAULT} {self.KARGS}"'])
            self.assertEqual(farm.stat().st_mode & 0o777, 0o644)
        self.assertEqual([f.name for f in d.iterdir()], [farm.name])
        self.assertFalse(password.exists())
        self.assertEqual((self.t / "chpasswd.in").read_text(), "root:$6$salt$h4sh/x.y\ntester:$6$salt$h4sh/x.y\n")
        self.assertEqual((self.t / "chpasswd.args").read_text(), "-e\n")

        # What the installer didn't leave is refused, and grub.cfg left as it is.
        def refused(why):
            before = cfg.read_text()
            rc, out, err = self.bash(body)
            self.assertEqual((rc, why in out), (1, True), out + err)
            self.assertEqual(cfg.read_text(), before)
        cfg.write_text(self.GRUB_CFG.replace(f"rw  quiet splash fsck.mode=auto fsck.repair=preen resume=UUID={SWAP}", "ro quiet", 1))
        refused("first entry isn't the one that the installer writes")
        cfg.write_text(self.GRUB_CFG)
        (self.t / "unparsable").write_text("")
        refused("doesn't parse")
        (self.t / "unparsable").unlink()
        (d / "50_x.cfg").write_text("")
        refused("grub.d isn't empty")
        (d / "50_x.cfg").unlink()
        grub.write_text('GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n')
        refused("not the installer's")

    @unittest.skipUnless(shutil.which("grub-script-check"), "no grub-script-check here")
    def test_grub_takes_the_changed_menu(self):
        f = self.t / "grub.cfg"
        f.write_text(self.GRUB_CFG.replace(f"{self.WORDS}\n", f"{self.WORDS} {self.KARGS}\n", 1))
        r = subprocess.run(["grub-script-check", str(f)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def check_boot(self, **change):
        """The check boot's script, run here on a fake guest with CHANGE: its
        exit status, its lines, and what /dev/console was given."""
        g = {"cmdline": self.CMDLINE, "os-release": 'ID=debian\nVERSION_ID="13"\n', "vos": "0.7.0+git254.0883605-1", "hostname": self.NAME,
             "consoles": "ttyS0                -W- (EC p a)    4:64\ntty0                 -WU (E  p  )    4:1\n", "state": "running", "failed": "",
             "root_on": "/dev/vda3 ext4", "boot": "", "swap": "/dev/vda4", "janus": 0, "program": "/system/servers/vitruvian-login",
             "grub.cfg": self.GRUB_CFG.replace(f"{self.WORDS}\n", f"{self.WORDS} {self.KARGS}\n", 1), "mode": 0o600, "fallback": "grub",
             "root": "$6$a$b", "tester": "$6$a$b", "ssh": 0, "password": False, "adopted": False, "extra": False}
        g.update(change)
        t = self.t / "guest"
        shutil.rmtree(t, True)
        t.mkdir()
        for f in ("cmdline", "consoles", "os-release", "grub.cfg"):
            (t / f).write_text(g[f])
        (t / "grub.cfg").chmod(g["mode"])
        (t / "fstab").write_text("")
        efi = t / "efi/EFI"
        for f, text in (("Vitruvian/grubx64.efi", "grub"), ("Vitruvian/installed-by-vos", ""), ("BOOT/BOOTX64.EFI", g["fallback"])):
            (efi / f).parent.mkdir(parents=True, exist_ok=True)
            (efi / f).write_text(text)
        for f, on in (("tester-password", g["password"]), ("90-backshot1.conf", g["adopted"]), ("efi/more", g["extra"])):
            if on:
                (t / f).write_text("x\n")
        for name, text in {
                "hostname": f"echo {g['hostname']}", "uname": f"echo {self.KVER}", "sleep": ":", "lsblk": ":", "df": ":",
                "blkid": f"case $6 in /dev/vda3) echo {ROOT} ;; /dev/vda4) echo {SWAP} ;; esac",
                "dpkg-query": f"echo '{g['vos']}'", "pgrep": "echo 42", "readlink": f"echo {g['program']}",
                "systemctl": f"case \"$1 $2 $3\" in\n'is-system-running --wait ') echo {g['state']} ;;\n'--failed '*) echo '{g['failed']}' ;;\n"
                             f"'is-active -q janus.service') exit {g['janus']} ;;\n'is-enabled -q ssh.service') exit {g['ssh']} ;;\n*) exit 9 ;;\nesac",
                "swapon": f"[ $# = 1 ] || printf '{g['swap']}\\n'",
                "findmnt": f"case \"$2 $3\" in\n'SOURCE,FSTYPE /') echo '{g['root_on']}' ;;\n'SOURCE /boot') [ -z '{g['boot']}' ] || echo '{g['boot']}' ;;\n"
                           f"'SOURCE,FSTYPE {t}/efi') echo /dev/vda2 vfat ;;\nesac",
                "getent": f"case \"$3$2\" in\nroot) echo 'root:{g['root']}:20000::::::' ;;\ntester) echo 'tester:{g['tester']}:20000::::::' ;;\nesac"}.items():
            exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        # The guest's stat and wc are GNU's.  macOS's stat has no -c, and its wc pads the number: there, and only there, stand-ins
        # for the forms that the script uses.  They read the real files.
        if subprocess.run(["/usr/bin/stat", "-c", "%a", t], capture_output=True).returncode:
            exe(self.bin / "stat", '#!/bin/sh\n[ $# = 3 ] && [ "$1 $2" = "-c %a" ] || exit 9\nexec /usr/bin/stat -f %Lp "$3"\n')
            exe(self.bin / "wc", '#!/bin/sh\n[ "$*" = -l ] || exit 9\n/usr/bin/wc -l | tr -d " "\n')
        rc, s, err = self.bash(f"name={self.NAME}\n{self.constants()}{self.heredoc_function('check_script')}check_script")
        self.assertEqual(rc, 0, err)
        for old, new in (("/proc/cmdline", "cmdline"), ("/proc/consoles", "consoles"), ("/etc/fstab", "fstab"), ("/etc/os-release", "os-release"),
                         ("/boot/grub/grub.cfg", "grub.cfg"), ("/boot/efi", "efi"), ("/root/tester-password", "tester-password"),
                         ("/etc/systemd/sleep.conf.d/90-backshot1.conf", "90-backshot1.conf"), (">/dev/console", "console")):
            self.assertIn(old, s)
            s = s.replace(old, f"{'>' if old[0] == '>' else ''}{t / new}")
        r = subprocess.run([BASH, "-s"], input=s, capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin", "LC_ALL": "C"})
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines(), (t / "console").read_text()

    def test_check_boot(self):
        rc, lines, console = self.check_boot()
        self.assertEqual((rc, [x for x in lines if x.startswith("FAIL")]), (0, []))
        self.assertEqual(len([x for x in lines if x.startswith("ok    ")]), 12)
        self.assertEqual(console, re.search(r'^SERIAL_MARK="(.*)"$', self.make, re.M).group(1) + "\n")

    def test_check_boot_fails_one_by_one(self):
        good = self.GRUB_CFG.replace(f"{self.WORDS}\n", f"{self.WORDS} {self.KARGS}\n", 1)
        for change, what in (
                ({"state": "degraded"}, "the boot finished"), ({"failed": "x.service loaded failed failed x"}, "the boot finished"),
                ({"hostname": "vostest"}, "hostname"), ({"os-release": 'ID=debian\nVERSION_ID="14"\n'}, "os-release"), ({"vos": "0.7.1"}, "os-release"),
                ({"cmdline": self.CMDLINE.replace(f" {self.KARGS}", "")}, "the command line"),
                ({"cmdline": self.CMDLINE.replace(f" resume=UUID={SWAP}", "")}, "the command line"),
                ({"consoles": "tty0                 -WU (EC p  )    4:1\nttyS0                -W- (E  p a)    4:64\n"}, "/dev/console"),
                ({"root_on": "/dev/vda2 ext4"}, "/ is ext4"), ({"boot": "/dev/vda1"}, "/ is ext4"),
                ({"swap": "/dev/zram0"}, "the swap"), ({"swap": "/dev/vda4\\n/dev/zram0"}, "the swap"),
                ({"grub.cfg": "### BEGIN /etc/grub.d/00_header ###\n" + good}, "grub.cfg is"), ({"grub.cfg": self.GRUB_CFG}, "grub.cfg is"),
                ({"grub.cfg": good.replace("(Recovery)", "(Rescue)")}, "grub.cfg is"), ({"mode": 0o644}, "grub.cfg is"),
                ({"fallback": "shim"}, "the ESP"), ({"extra": True}, "the ESP"),
                ({"janus": 3}, "the login screen"), ({"program": "/usr/bin/pipewire"}, "the login screen"),
                ({"ssh": 1}, "sshd is enabled"), ({"tester": "$6$a$c"}, "sshd is enabled"), ({"root": "!", "tester": "!"}, "sshd is enabled"),
                ({"password": True}, "no "), ({"adopted": True}, "no ")):
            with self.subTest(change=change):
                rc, lines, _ = self.check_boot(**change)
                failed = [x[6:] for x in lines if x.startswith("FAIL")]
                self.assertEqual((rc, len(failed)), (1, 1), failed)
                self.assertTrue(failed[0].startswith(what), failed)

    # --- A whole build, with stand-ins: the rehearsal's guest mode, vm-run
    # (its serial log), and ssh.

    REHEARSAL = r"""#!/bin/bash
set -eu
[ "$VITRUVIAN_GUEST" = vitruvian070 ] && [ -s "$VITRUVIAN_GUEST_SETUP" ] && [ $# = 4 ]
mkdir -p "$3/keys"
echo k >"$3/keys/id_ed25519"; echo p >"$3/keys/id_ed25519.pub"
echo vars >"$3/vars-disk.fd"; echo "not this one" >"$3/vars-rescue.fd"
for f in bootstrap console-rescue console-vitruvian guest-setup; do echo "$f" >"$3/$f.log"; done
echo disk >"$DISK_DIR/internal.qcow2"
[ "$MODE" != install ] || { echo "FAILED: x"; exit 1; }
echo INSTALLED
"""
    VM_RUN = r"""#!/bin/bash
echo "$*" >"$T/vm-run.args"
[ "$1" = --serial-log ] && : >"$2"
[ "$MODE" != dead ] || exit 1
[ "$MODE" = noserial ] || echo "bko-test-guest: this is the serial console" >"$2"
: >"$T/up"
for _ in $(seq 600); do [ ! -e "$T/off" ] || exit 0; "$REAL_SLEEP" 0.05; done
"""
    SSH = r"""#!/bin/sh
for a; do cmd=$a; done
[ -e "$T/up" ] || exit 255
case $cmd in
true) ;;
"bash -s") cat >"$T/check-script"; echo "ok    all"; [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"python3 - list") cat >"$T/bs1-efi"; echo "BootCurrent: 0001"; [ "$MODE" != entry ] || printf 'Boot0003* Vitruvian\tHD(2,GPT,x)/File(y)\n' ;;
"sync; systemctl poweroff") : >"$T/off" ;;
*) exit 9 ;;
esac
"""

    def build(self, mode="good"):
        """make-vitruvian.sh with MODE's stand-ins, in a new OUT_DIR: its exit
        status, its output and that directory."""
        t = self.t / f"build-{mode}"
        tv, fakes, tmp = t / "testvm", t / "bin", t / "tmp"
        for d in (tv / "realworld/backshot1", fakes, tmp):
            d.mkdir(parents=True)
        shutil.copy(MAKE, tv / "make-vitruvian.sh")
        shutil.copy(BS1 / "bs1-efi", tv / "realworld/backshot1/bs1-efi")
        exe(tv / "realworld/vitruvian-bootstrap-qemu.sh", self.REHEARSAL)
        exe(tv / "vm-run", self.VM_RUN)
        exe(tv / "add-ssh-key.sh", "#!/bin/sh\n")
        exe(fakes / "ssh", self.SSH)
        exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n")
        for f in ("qemu-system-x86_64", "mkfs.xfs", "sfdisk", "ssh-keygen"):
            exe(fakes / f, "#!/bin/sh\n")
        if not shutil.which("setsid"):
            exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        for f in (self.ISO, "rescue.img"):
            (t / f).write_text("x")
        r = self.run_make(t, {"TMPDIR": str(tmp), "T": str(t), "MODE": mode, "REAL_SLEEP": shutil.which("sleep")})
        self.assertEqual(list(tmp.iterdir()), [], "the scratch is left")
        return r.returncode, r.stdout + r.stderr, t / self.NAME

    def run_make(self, t, env):
        return subprocess.run([BASH, str(t / "testvm/make-vitruvian.sh"), self.NAME, str(t / self.ISO), str(t / "rescue.img"), str(t / self.NAME)],
                              capture_output=True, text=True, timeout=120,
                              env={**os.environ, "PATH": f"{t}/bin{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(t / "testvm/add-ssh-key.sh"), **env})

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_a_build(self):
        rc, out, w = self.build()
        self.assertEqual(rc, 0, out)
        self.assertIn('snapshot "fresh-install"', out.splitlines()[-1])
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            "bootstrap.log", "check-boot-firmware.txt", "check-boot-serial.log", "check-boot.txt", "first-boot-serial.log", "guest-setup.log",
            "id_ed25519", "id_ed25519.pub", "install-serial.log", "install.log", "root-password", "vitruvian070.qcow2", "vm-run-options"])
        # What ht1.sh reads, as it reads it; the secrets are the owner's only.
        # No console-passphrase: nothing is encrypted, so nothing is typed.
        for f in ("id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        self.assertNotIn((w / "root-password").read_text().strip(), out)
        self.assertEqual((w / "vm-run-options").read_text(), self.OPTIONS + "\n")
        self.assertEqual((w.parent / "vm-run.args").read_text(), f"--serial-log check-boot-serial.log {self.OPTIONS} --snapshot vitruvian070.qcow2\n")
        self.assertEqual((w.parent / "qemu-img.args").read_text(), "snapshot -c fresh-install vitruvian070.qcow2\n")
        self.assertIn("checks </dev/null 2>&1; exit $fail\n", (w.parent / "check-script").read_text())
        self.assertEqual((w.parent / "bs1-efi").read_text(), (BS1 / "bs1-efi").read_text())
        # A built guest is never overwritten.
        before = {p.name: p.read_bytes() for p in w.iterdir()}
        r = self.run_make(w.parent, {})
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists; move it away", r.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in w.iterdir()}, before)
        # Nor is one built beside an older build's variable store, which ht1.sh would use.
        (w / "vitruvian070.qcow2").unlink()
        (w / "uefi-vars.fd").write_text("old\n")
        r = self.run_make(w.parent, {})
        self.assertEqual((r.returncode, (w / "vitruvian070.qcow2").exists()), (1, False))
        self.assertIn("uefi-vars.fd is an older build's", r.stderr)

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed (exit 1)"), ("dead", "the guest never answered on SSH"),
                          ("check", "the check boot isn't right"), ("noserial", "isn't on the serial port"),
                          ("entry", "a boot entry names a disk partition")):
            with self.subTest(mode=mode):
                rc, out, w = self.build(mode)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, out)
                self.assertFalse((w.parent / "qemu-img.args").exists(), "a snapshot of a guest that isn't right")
                kept = [p for p in w.iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                # The key, while the disk has no other copy of it.
                if mode == "install":
                    self.assertEqual((kept[0] / "id_ed25519").stat().st_mode & 0o777, 0o600)
                    self.assertTrue((kept[0] / "vars-disk.fd").exists())
                else:
                    self.assertEqual([p.name for p in kept[0].iterdir()], ["vm-run.log"])

    def test_vm_run_and_ht1_know_the_options(self):
        options = re.search(r'^RUN_OPTIONS="(.*)"$', self.make, re.M).group(1)
        self.assertEqual(options, self.OPTIONS)
        vm_run = (TESTVM / "vm-run").read_text()
        for word in options.split():
            if word.startswith("--"):
                self.assertRegex(vm_run, rf"(?m)^\s+{word}\) ", word)
        # The firmware without Secure Boot, and its store without keys.
        self.assertIn("    else\n        code=OVMF_CODE_4M.fd vars=OVMF_VARS_4M.fd\n    fi\n", vm_run)

    def test_ht1_gives_each_boot_a_fresh_store(self):
        """ht1.sh's own lines, with the guest's options: with no uefi-vars.fd
        beside the disk, neither the source's boot nor the restored disk's
        names a store, so vm-run makes a fresh one.  With one, both would get it."""
        ht1 = (TESTVM / "holttest1d/ht1.sh").read_text()
        lines = re.search(r"^GVARS=\$\{GVFROM:-.*\n\(\(uefi\)\) && .*\n", ht1, re.M).group(0)
        uefi = re.search(r"^uefi=0; .*\n", ht1, re.M).group(0)
        script = (f'set +e\nGD={self.t} R={self.t} VARIANT="" GVFROM="" GTPM="" fw=({self.OPTIONS})\n{uefi}{lines}{function("gvars", ht1)}'
                  'for b in source restored; do gvars $b; echo "$b:${VFW[*]}"; done\n')
        rc, out, err = self.bash(script)
        self.assertEqual((rc, out), (0, "source:\nrestored:\n"), err)
        (self.t / "uefi-vars.fd").write_text("vars\n")
        rc, out, err = self.bash(script)
        self.assertEqual((rc, out), (0, "".join(f"{b}:--uefi-vars {self.t}/{b}-vars.fd\n" for b in ("source", "restored"))), err)

    def test_refusals(self):
        iso = self.t / "vos-0.7.1-trixie-amd64-uefi.iso"
        good = self.t / self.ISO
        for f in (iso, good):
            f.write_text("x")
        out = self.t / "elsewhere"
        for args, why in (([self.NAME], "usage:"), (["vitruvian", "/x", "/y", "/z"], "NAME is vitruvian070"),
                          ([self.NAME, "/nonexistent.iso", "/y", "/z"], "no such ISO"), ([self.NAME, str(iso), "/y", "/z"], "the ISO should be"),
                          ([self.NAME, str(good), "/nonexistent.img", "/z"], "no such rescue image")):
            r = subprocess.run([BASH, str(MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1, r.stderr)
            self.assertIn(why, r.stderr)
        for f in ("qemu-system-x86_64", "qemu-img", "mkfs.xfs", "sfdisk", "ssh", "ssh-keygen"):
            exe(self.bin / f, "#!/bin/sh\n")
        r = subprocess.run([BASH, str(MAKE), self.NAME, str(good), str(good), str(out)], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(good)})
        self.assertEqual((r.returncode, out.exists()), (1, False))
        self.assertIn("last part should be vitruvian070", r.stderr)


if __name__ == "__main__":
    unittest.main()
