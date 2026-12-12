"""puppy-bootstrap.sh (testvm/realworld: Puppy Linux TrixiePup64 Wayland 2606
on a UEFI laptop, from the rescue stick, as FrugalPup leaves a frugal
install) and its QEMU rehearsal: the arguments, the pins, and FrugalPup's
rules as the script's own functions run them from its text: the partition
table, mke2fs's options for the initrd's e2fsck, bootentry's pfix= and its
grub2 "fs" entry to the byte, dopupdir's SAVESPEC, the NVRAM entries
dobootpart replaces, /etc/hosts, /etc/hosts.allow (TCP wrappers), the sshd
drop-in, the apt config, and the start script rc.services runs (sh syntax, no "dbus-daemon" in it, sorted
right after rc.firewall).  The rehearsal: what it stages (`backshot1
stage`'s scripts), each parsed by what its first line names, and its four
boots.  No root, no disk: the script stops
at its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("puppy-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "puppy-bootstrap.sh"
QEMU = TESTVM / "realworld" / "puppy-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"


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
    assert m, f"no {name}= in puppy-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("ESP_START_MIB", "ESP_MIB", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "layout_sfdisk", "mke2fs_opts", "pfix_value", "grub_entry", "savespec_text", "puppy_boot_nums",
             "hosts_text", "hosts_allow_text", "sshd_conf_text", "apt_conf_text", "start_script_text"]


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
        iso = "/mnt/bs1-backup/backshot1/puppy/TrixiePup64-Wayland-2606-261203.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKOPUPTEST", iso, "/mnt/bs1-backup/backshot1/keys", "puptest")

    def test_bad_command_lines(self):
        iso, keys = "/x/p.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        # rc.sysinit swaps exactly this name for a random one.
        self.refused("random name", "S7XMNF0Y787118", iso, keys, "puppypc")
        self.refused("absolute paths", "S7XMNF0Y787118", "p.iso", keys, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_pins(self):
        self.assertEqual(pinned("ISO_NAME"), "TrixiePup64-Wayland-2606-261203.iso")
        self.assertEqual(pinned("ISO_SHA512"),
                         "491a4bc947dede7154d346c860a342e9f11a803e3bcc2735f3621ef2d225b9530b7e355f1ea9ca3b568d190b7364f94c1b32609a0a780ad34f747aac76bf9ca7")
        self.assertIn('sha512sum "$ISO"', TEXT)
        self.assertEqual((pinned("DISTRO_PREFIX"), pinned("DISTRO_VER"), pinned("KBUILD")),
                         ("dpupt64w", "2606", "kbuild-6.12.118.sfs"))
        self.assertEqual(pinned("SAVE_NAME"), "${DISTRO_PREFIX}save")
        self.assertEqual(pinned("PSUB"), "/trixiepup64w")

    def test_frugal_files(self):
        m = re.search(r'^FRUGAL_FILES="([^"]*)"$', TEXT, re.M)
        self.assertTrue(m)
        names = m.group(1).replace("${DISTRO_PREFIX}", "dpupt64w").replace("${DISTRO_VER}", "2606") \
                          .replace("$KBUILD", "kbuild-6.12.118.sfs").split()
        self.assertEqual(sorted(names), sorted([
            "vmlinuz", "initrd.gz", "ucode.cpio", "adrv_dpupt64w_2606.sfs", "bdrv_dpupt64w_2606.sfs",
            "puppy_dpupt64w_2606.sfs", "kbuild-6.12.118.sfs", "fdrv_dpupt64w_2606.sfs", "zdrv_dpupt64w_2606.sfs"]))

    def test_grub_pins_and_layer_order(self):
        self.assertEqual(pinned("GRUBX64_SHA256"), "1f6e5850a783d1929e6385d23801fc5e409f02cb6f429ecc047d882c70ea108f")
        self.assertEqual(pinned("SHIMX64_SHA256"), "c5fc5e5e74057e7a6be857eb5dc39209396dffd945a3e8c93e9cf13c103f88f8")
        self.assertEqual(pinned("BOOT_TZ"), "GMT0")
        # The initrd's stack, top down: adrv, bdrv, puppy, kbuild, fdrv, zdrv.
        self.assertIn("for l in a b p k f z; do", TEXT)
        self.assertIn("redirect_dir=off,index=off,metacopy=off", TEXT)
        self.assertIn("'\\EFI\\Puppy\\bootx64.efi' -L \"$EFI_LABEL\"", TEXT)
        self.assertIn('EFI_LABEL="Puppy Linux - Grub2"', TEXT)

    def test_never_the_hosts_dev(self):
        self.assertNotIn("--rbind /dev", TEXT)
        self.assertNotIn("--bind /dev", TEXT)
        self.assertIn('mount -t tmpfs -o mode=0755,size=1M bko-dev "$R/dev"', TEXT)


class Layout(Base):
    def test_sfdisk_512(self):
        self.assertEqual(self.out("layout_sfdisk 512").splitlines(), [
            "label: gpt",
            "start=2048, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            "start=1050624, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096").splitlines()[1:], [
            "start=256, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            "start=131328, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_mke2fs_opts(self):
        self.assertEqual(self.out('mke2fs_opts "mke2fs 1.47.2 (1-Jan-2025)"'), "-O ^orphan_file\n")
        self.assertEqual(self.out('mke2fs_opts "mke2fs 1.47.0 (5-Feb-2023)"'), "-O ^orphan_file\n")
        self.assertEqual(self.out('mke2fs_opts "mke2fs 1.46.6 (1-Feb-2023)"'), "")
        self.assertEqual(self.out('mke2fs_opts "mke2fs 2.0.1 (1-Jan-2030)"'), "-O ^orphan_file\n")
        rc, _, err = self.sh('mke2fs_opts "nonsense"')
        self.assertNotEqual(rc, 0)
        self.assertIn("can't read mke2fs's version", err)

    def test_pfix(self):
        self.assertEqual(self.out("pfix_value 0"), "fsck,fsckp,trim\n")
        self.assertEqual(self.out("pfix_value 1"), "fsck,fsckp\n")


GRUB_ENTRY = f"""menuentry "Puppy dpupt64w 2606" {{
  insmod ext2
  set bootid={UUID}
  search --no-floppy --fs-uuid --set=root ${{bootid}}
  echo "Loading vmlinuz"
  linux /trixiepup64w/vmlinuz pmedia=atahd pdrv={UUID} psubdir=/trixiepup64w pfix=fsck,fsckp,trim TZ=GMT0
  if [ -e /trixiepup64w/local-initrd.gz ]; then
    set local_rd=/trixiepup64w/local-initrd.gz
  else
    set local_rd=
  fi
  if [ -e /trixiepup64w/ucode.cpio ]; then
    set ucode_rd=/trixiepup64w/ucode.cpio
    echo "Loading ucode.cpio and initrd.gz"
  else
    set ucode_rd=
    echo "Loading initrd.gz"
  fi
  initrd ${{ucode_rd}} /trixiepup64w/initrd.gz ${{local_rd}}
}}
"""


class Grub(Base):
    def test_entry_as_bootentry_writes_it(self):
        self.assertEqual(self.out(f"grub_entry dpupt64w_2606 {UUID} /trixiepup64w fsck,fsckp,trim GMT0"), GRUB_ENTRY)

    def test_entry_without_tz_or_trim(self):
        out = self.out(f"grub_entry dpupt64w_2606 {UUID} /trixiepup64w fsck,fsckp ''")
        self.assertIn(f"  linux /trixiepup64w/vmlinuz pmedia=atahd pdrv={UUID} psubdir=/trixiepup64w pfix=fsck,fsckp\n", out)

    def test_grub_cfg_order(self):
        # dobootpart: cfg-top-uefi.txt, the entry, cfg-bios.txt, cfg-bot.txt.
        m = re.search(r'^\{ cat "\$FP/cfg-top-uefi.txt"; grub_entry .*; cat "\$FP/cfg-bios.txt" "\$FP/cfg-bot.txt"; \} >"\$E/grub.cfg"$',
                      TEXT, re.M)
        self.assertTrue(m)

    def test_puppy_boot_nums(self):
        listing = ("BootCurrent: 0001\nBootOrder: 0003,0001,0000\n"
                   "Boot0000* UiApp\tFvVol(...)\n"
                   "Boot0001* Puppy Linux - Grub2\tHD(1,GPT,...)/\\EFI\\Puppy\\bootx64.efi\n"
                   "Boot0003  Puppy Linux\tHD(1,GPT,...)\n"
                   "Boot000A* Puppy Linuxish\tHD(1,GPT,...)\n"
                   "Boot0004* ubuntu\tHD(1,GPT,...)/\\EFI\\ubuntu\\shimx64.efi\n")
        self.assertEqual(self.out("puppy_boot_nums \"$(cat)\"", stdin=listing).split(), ["0001", "0003"])
        self.assertEqual(self.out('puppy_boot_nums "BootOrder: 0000"'), "")


class Files(Base):
    def test_savespec(self):
        self.assertEqual(self.out(f"savespec_text {UUID} /trixiepup64w"), f"""\
# This file, if present, will be used by WoofCE PUPs at boot time.
# It defines the save location for a booting Puppy.

# Define the label or UUID of the partition containing the save location.
SS_ID='{UUID}'
# Define the relative path to the directory containing the save location.
SS_DIR='/trixiepup64w'
""")

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text puptest"), "127.0.0.1 localhost puptest\n::1 localhost puptest\n")

    # The image's hosts.allow (dpupt64w 2606): hosts.deny is ALL: ALL.
    PUPPY_ALLOW = "# hosts.allow\n#\n# See hosts_access(5).\n\nALL: LOCAL\n"

    def test_hosts_allow_adds_sshd_and_keeps_puppys_lines(self):
        self.assertEqual(self.out("hosts_allow_text", stdin=self.PUPPY_ALLOW), self.PUPPY_ALLOW + "sshd: ALL\n")
        # No final newline: one is added before ours, nothing else changes.
        self.assertEqual(self.out("hosts_allow_text", stdin="ALL: LOCAL"), "ALL: LOCAL\nsshd: ALL\n")
        # Blank lines at the end are kept as they are.
        self.assertEqual(self.out("hosts_allow_text", stdin="ALL: LOCAL\n\n\n"), "ALL: LOCAL\n\n\nsshd: ALL\n")
        self.assertEqual(self.out("hosts_allow_text", stdin=""), "sshd: ALL\n")

    def test_hosts_allow_once(self):
        done = self.PUPPY_ALLOW + "sshd: ALL\n"
        self.assertEqual(self.out("hosts_allow_text", stdin=done), done)
        # A line that only mentions sshd isn't ours.
        self.assertEqual(self.out("hosts_allow_text", stdin="sshd: 10.0.0.0/8\n"), "sshd: 10.0.0.0/8\nsshd: ALL\n")

    def test_hosts_allow_written_through_the_overlay(self):
        # Into the chroot's /etc (the save layer's upper), never a link;
        # hosts.deny isn't written.
        self.assertIn('hosts_allow_text <"$R/etc/hosts.allow" >"$W/hosts.allow"\n'
                      'cat "$W/hosts.allow" >"$R/etc/hosts.allow"\n', TEXT)
        self.assertRegex(TEXT, r"(?m)^for f in [^\n]* etc/hosts\.allow ")
        self.assertNotRegex(TEXT, r">>?\s*\S*hosts\.deny")
        self.assertIn("tcpdmatch sshd 192.0.2.1", TEXT)

    def test_sshd(self):
        out = self.out("sshd_conf_text")
        self.assertIn("\nPermitRootLogin prohibit-password\n", out)
        self.assertIn("\nPasswordAuthentication no\n", out)

    def test_apt_conf(self):
        out = self.out("apt_conf_text")
        for want in ("#clear DPkg::Post-Invoke;", "#clear APT::Update::Post-Invoke;",
                     "#clear APT::Update::Post-Invoke-Success;", 'APT::Install-Recommends "false";'):
            self.assertIn(want + "\n", out)

    def test_start_script(self):
        out = self.out("start_script_text")
        self.assertTrue(out.startswith("#!/bin/sh\n"))
        # rc.services skips a script that names dbus-daemon.
        self.assertNotIn("dbus-daemon", out)
        for want in ("-I INPUT 1 -p tcp --dport 22 -j ACCEPT", "-I INPUT 1 -p udp --dport 5353 -j ACCEPT",
                     "for t in iptables ip6tables", "mkdir -p -m 755 /run/sshd", "--exec /usr/sbin/sshd",
                     "avahi-daemon -D", "start)", "stop)"):
            self.assertIn(want, out)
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

    def test_start_script_drops_stale_pid_files(self):
        # Puppy's /run is a plain directory in the save layer, so pid files
        # outlive a power cut or a restore; the first start of a boot drops
        # them (keyed by boot_id), a second start in the same boot keeps them.
        out = self.out("start_script_text")
        self.assertIn("rm -f $WATCH /run/avahi-daemon/pid /var/run/avahi-daemon/pid", out)
        self.assertIn("start)\n    stale\n    fw\n", out)
        exe = shutil.which("sh")
        if not exe:
            self.skipTest("no sh")
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        body = out.split('case "$1" in')[0]
        body = body.replace("/proc/sys/kernel/random/boot_id", f"{d}/boot_id")
        body = body.replace("/var/run/", f"{d}/varrun/").replace("/run/", f"{d}/run/")
        self.assertNotIn(" /run/", body)
        script = os.path.join(d, "s.sh")
        with open(script, "w") as f:
            f.write(body + "stale\n")
        pids = [f"{d}/run/backshot1-fw.pid", f"{d}/run/avahi-daemon/pid", f"{d}/varrun/avahi-daemon/pid"]

        def put(boot_id):
            for p in pids:
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w") as f:
                    f.write("1\n")
            with open(f"{d}/boot_id", "w") as f:
                f.write(boot_id)

        def run():
            r = subprocess.run([exe, script], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return [p for p in pids if os.path.exists(p)]

        put("aaaa\n")
        self.assertEqual(run(), [])
        with open(f"{d}/run/backshot1.boot") as f:
            self.assertEqual(f.read().strip(), "aaaa")
        put("aaaa\n")
        self.assertEqual(run(), pids)
        put("bbbb\n")
        self.assertEqual(run(), [])
        put("")
        self.assertEqual(run(), [])
        with open(f"{d}/run/backshot1.boot") as f:
            self.assertEqual(f.read().strip(), "bbbb")

    def test_start_script_sorts_after_rc_firewall(self):
        # The image's /etc/init.d (dpupt64w 2606), in C order: ours runs
        # right after rc.firewall, before rc.network-stop.
        image = ["00sys_logger", "10alsa", "bluetooth", "connman", "cups", "efivarfs", "frisbee.sh",
                 "rc.firewall", "rc.network-stop", "rc.ucode", "rsync", "zrc.sfwbar"]
        names = sorted(image + ["rc.firewall-backshot1"])
        self.assertEqual(names[names.index("rc.firewall") + 1], "rc.firewall-backshot1")
        self.assertIn("rc.firewall-backshot1 isn't the first script after rc.firewall", TEXT)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: puppy-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("backshot1/puppy", QTEXT)
        self.assertIn("backshot1/keys", QTEXT)
        self.assertIn("puppy-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-PUPPY-INSTALL-OK", QTEXT)
        self.assertIn("echo BKO-PUPPY-INSTALL-OK", TEXT)
        self.assertIn("SERIAL=BKOPUPTEST HOST=puptest", QTEXT)
        self.assertIn("PSUB=/trixiepup64w", QTEXT)


class Rehearsal(unittest.TestCase):
    """The rehearsal as text: the fake mybig512, the scripts `backshot1
    stage` puts on the drive, the four boots."""


    def test_sshd_T_match_is_case_blind(self):
        # A newer OpenSSH's sshd -T prints the keywords as sshd_config spells
        # them ("PermitRootLogin"): both checks (the bootstrap's die and the
        # rehearsal's) match the keyword in any case, the line still whole.
        good = "port 22\nPermitRootLogin prohibit-password\nPasswordAuthentication no\n"
        for t, want in ((good, 0), (good.lower(), 0),
                        ("permitrootlogin without-password\npasswordauthentication no\n", 0),
                        ("PermitRootLogin yes\nPasswordAuthentication no\n", 1),
                        ("PermitRootLogin prohibit-password\nPasswordAuthentication yes\n", 1),
                        ("PermitRootLogin prohibit-password\nPasswordAuthentication no-x\n", 1)):
            for text, f in ((TEXT, "$W/sshd-T.txt"), (QTEXT, "$W/puppy-sshd.txt")):
                m = re.search(r"grep (-q\w*) '(permitrootlogin [^']*)' [\"']" + re.escape(f) + r"[\"'].*?grep (-q\w*) '(passwordauthentication no)'",
                              text, re.S)
                self.assertIsNotNone(m, f)
                with tempfile.NamedTemporaryFile("w", suffix=".txt") as fh:
                    fh.write(t)
                    fh.flush()
                    rc = subprocess.run(["sh", "-c", 'grep "$1" "$2" "$5" && grep "$3" "$4" "$5"', "sh", *m.groups(), fh.name]).returncode
                self.assertEqual(rc, want, f"{f}: {t!r}")
        self.assertIn("grep -iE '^(permitrootlogin|passwordauthentication|port) ' \"$W/sshd-T.txt\"", TEXT)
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
        self.assertIn('''check "Puppy's python3 runs (bs1-manifest needs it)" on root "python3 -c 'import sys; print(sys.version_info[:2])'"''', QTEXT)
        self.assertIn('''check "each staged script parses in Puppy's bash, sh or python3" on root "cd $BS1 && $PARSE_BS1"''', QTEXT)
        self.assertNotIn('bash -n \\"\\$f\\" || exit 1', QTEXT)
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

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        self.assertIn("BACKUP_LABEL=mybig512", (BS1 / "thinkpad.conf").read_text())

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm puppy\n", "vm puppy-drive drive", 'vm puppy-fallback "" "$W/vars-fallback.fd"',
                     "grep -qx PUPMODE=12", "test -s /root/bko-persist", "vm_off root 'poweroff'"):
            self.assertIn(want, QTEXT)
        # TCP wrappers after the puppy boot: sshd let in, hosts.deny unchanged.
        self.assertIn('grep -qx "sshd: ALL" /etc/hosts.allow && grep -qx "ALL: LOCAL" /etc/hosts.allow', QTEXT)
        self.assertIn('= "ALL: ALL"', QTEXT)
        # Nothing is typed: no passphrase, no keyboard.
        self.assertNotIn("typer", QTEXT)
        self.assertNotIn("sendkey", QTEXT)


if __name__ == "__main__":
    unittest.main()
