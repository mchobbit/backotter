"""vitruvian-bootstrap.sh (testvm/realworld: VitruvianOS 0.7.0 trixie amd64
from the rescue stick, by the ISO's own vos-install-helper with the graphical
Installer's default choices) and its QEMU rehearsal: the arguments, the pins
(the same as docs/design/vitruvian.md's), and the Installer's texts as the
script's own functions write them: the partition plan to the byte, the
account's settings, the fstab and the partition table to compare with, how the
attributes are listed, sshd's drop-in; the order of the steps.  The rehearsal:
its boots, its port, what it stages, and that it expects the same layout and
fstab as the script.  No root, no disk: the script stops at its root check.
Nothing here runs a file of the ISO's."""

import hashlib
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


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("LANGUAGE", "KEYMAP", "USERNAME"))
FUNCTIONS = ["swap_mib", "root_mib", "plan_text", "plan_create", "plan_format", "setup_conf", "fstab_text", "table_text",
             "sfdisk_table", "part_prefix", "menu_entries", "attrs_flat", "attr_sum", "sshd_text"]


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

    def test_a_mismatch_stops_before_the_erase(self):
        erase = CODE.index('step "erasing $DISK')
        for before in ('[[ $sum == "$ISO_SHA256" ]] || die', 'sha256sum -c --quiet - <<<"$PINS") || die',
                       '[[ $vos == "$VOS_VERSION"* ]] || die', 'die "udevadm still sees a chroot',
                       "attributes differ through the overlay", "die \"systemd still sees a chroot"):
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
        # sshd keeps the first value: before the image's two files.
        names = sorted(["10-vitruvian-paths.conf", "debug.conf", "10-backshot1.conf"])
        self.assertEqual(names[0], "10-backshot1.conf")
        self.assertIn('sshd_text >"$T/etc/ssh/sshd_config.d/10-backshot1.conf"', TEXT)

    def test_menu_entries(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = Path(d, "grub.cfg")
            cfg.write_text('set timeout=3\nmenuentry "Vitruvian" {\n}\nif [ "$grub_platform" = "efi" ]; then\n'
                           '    menuentry "UEFI Firmware Settings" {\n    }\nfi\n')
            self.assertEqual(self.out(f"menu_entries {cfg}"), "Vitruvian\nUEFI Firmware Settings\n")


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

    def test_lost_attributes_are_a_failure(self):
        self.assertIn('LC_ALL=C comm -23 "$W/attrs.iso" "$W/attrs.disk" >"$W/attrs.lost"', TEXT)
        self.assertIn('expect "every attribute arrived, name and value" test -s "$W/attrs.iso" -a ! -s "$W/attrs.lost"', TEXT)
        for p in ("/home", "/system", "/system/servers/app_server", "/system/preferences/Locale"):
            self.assertIn(p, pinned_list("SAMPLES"))
            self.assertRegex(QTEXT, rf"for f in [^;]*{re.escape(p)}[ ;]")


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

    def test_nothing_is_written_into_the_live_root(self):
        # But for its /run and /tmp, which the helper doesn't copy.
        for line in CODE.splitlines():
            for target in re.findall(r'(?:>|>>|install [^|;]*|cp [^|;]*|mkdir -p [^|;]*)\s*"\$L(/[^"]*|\$PLAN)"', line):
                self.assertRegex(target, r"^(/run|/tmp|\$PLAN)", line)

    def test_no_apt_and_no_download(self):
        for never in ("apt-get", "apt ", "curl", "wget", "dpkg -i"):
            self.assertNotIn(never, CODE)

    def test_the_password_goes_nowhere_else(self):
        uses = [line.strip() for line in CODE.splitlines() if "tester-password" in line]
        self.assertEqual(len(uses), 5, uses)
        self.assertNotIn("$pw\"", "".join(line for line in CODE.splitlines() if "echo" in line))


class Order(unittest.TestCase):
    def test_steps(self):
        marks = ['[[ $EUID -eq 0 ]]', 'sum=$(sha256sum "$ISO"', "DISK=$disks", "trap cleanup EXIT", 'step "before the erase',
                 'step "erasing', 'setup_conf "$HOST"', 'step "checking what the helper made"', 'step "the attributes',
                 "sshd_text >", "systemctl enable ssh.service", 'step "facts"', 'step "unmounting"', "trap - EXIT",
                 "((${#bad[@]} == 0)) || die", "echo BKO-VITRUVIAN-INSTALL-OK"]
        at = [CODE.index(m) for m in marks]
        self.assertEqual(at, sorted(at), list(zip(marks, at)))

    def test_disk_refusals(self):
        for want in ("not exactly one disk has serial", "is a USB disk", '$p is on $DISK', "the stick is on $DISK",
                     "something on $DISK is mounted"):
            self.assertLess(CODE.index(want), CODE.index("wipefs -aq"), want)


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
