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


def function_in_pre(name):
    """NAME from the rehearsal's PRE (functions run on the installed system)."""
    pre = re.search(r"^PRE='(.*?)'$", QTEXT, re.M | re.S).group(1)
    return re.search(rf"^{name}\(\) {{.*?; }}\n", pre, re.M | re.S).group(0)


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
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy", "case $* in *-l*) DONE ;; *) exit 1 ;; esac",
                                  stdout=subprocess.PIPE)
        self.assertEqual(r.stdout, "lazy\n")
        self.assertIn("-R -l", calls[-1])

    def test_a_lazy_unmount_is_no_success(self):
        end = CODE[CODE.index("\nteardown || bad+="):]
        r, _, _ = self.run_it("die() { echo \"die: $*\"; exit 1; }\nbad=()\n" + end,
                              "case $* in *-l*) DONE ;; *) exit 1 ;; esac", stdout=subprocess.PIPE)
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
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_the_commands_run_on_the_guest_parse(self):
        pre = re.search(r"^PRE='(.*?)'$", QTEXT, re.M | re.S).group(1)
        cmds = re.findall(r"^\s*vos \"[^\n]*?\"\s*(?:\\\n\s*)?'(.*?)'$", QTEXT, re.M | re.S)
        self.assertGreaterEqual(len(cmds), 20)
        for c in cmds:
            r = subprocess.run([BASH, "-n", "-c", pre + c], capture_output=True, text=True)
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
        self.assertEqual(QTEXT.count("\n        adopt\n"), 1)

    def test_guest(self):
        vm = function("vm", QTEXT)
        for want in ("-m 8192", "-vga none -device virtio-vga", "OVMF_CODE_4M.secboot.fd",
                     '-device "nvme,drive=internal,serial=$SERIAL"', "is taken (another session's VM?)"):
            self.assertIn(want, vm)
        self.assertIn("SERIAL=BKOVOSTEST HOST=vostest", QTEXT)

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


if __name__ == "__main__":
    unittest.main()
