"""BackShot1's GhostBSD install and its branches (docs/design/freebsd-bs1.md,
"GhostBSD, the follow-on", F13): what ghostbsd-bootstrap.sh refuses before it
touches anything, the helpers it shares with freebsd-bootstrap.sh, the boot
entries it deletes, Install Station's configuration it writes, its
efibootmgr and kldload shims, the driver's `stage --rescue` with the ISO,
and bs1-adopt's and bs1-common-freebsd's GhostBSD lines (ipfw's
"workstation" rules, LightDM's autologin).  Fakes only, no root."""

import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
RW = TESTS.parent.parent / "realworld"
BS1 = RW / "backshot1"
GB = RW / "ghostbsd-bootstrap.sh"
FB = RW / "freebsd-bootstrap.sh"
TEXT = GB.read_text()
BASH = shutil.which("bash")
BSDTAR = shutil.which("bsdtar")
SHARED = ("ident", "providers", "umass", "disk_of", "entries_on", "entry_label", "clear_part", "part_guids")


def exe(p, text):
    p.write_text(text)
    p.chmod(0o755)


def sh_function(text, name):
    """NAME's text in a sh file: from `NAME() {` to the first `}` alone on
    a line, or the one line of a one-line function."""
    m = re.search(rf"^{re.escape(name)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
    if m:
        return m.group(0)
    m = re.search(rf"^{re.escape(name)}\(\) {{ .*}}\n", text, re.M)
    assert m, f"no function {name}"
    return m.group(0)


def heredoc(text, opener):
    """The body of the heredoc whose opening line is OPENER."""
    i = text.index(opener + "\n") + len(opener) + 1
    return text[i:text.index("\nEOF\n", i) + 1]


class Refusals(unittest.TestCase):
    def run_it(self, *args):
        return subprocess.run(["sh", str(GB), *args], capture_output=True, text=True, timeout=10)

    def test_usage(self):
        r = self.run_it("S", "zfs")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: ghostbsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME [--no-drm] [--stock-esp]", r.stderr)

    def test_unknown_option(self):
        r = self.run_it("S", "zfs", "/m", "/k", "a100", "--drm")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage:", r.stderr)

    def test_not_freebsd(self):
        r = self.run_it("S", "zfs", "/m", "/k", "a100", "--no-drm", "--stock-esp")
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, r"this is \w+, not FreeBSD")

    def test_stock_esp_is_supported(self):
        """--stock-esp is a stock install's ESP, which bko-holt keeps as an
        image: nothing says adopt or the preflight refuse it any more."""
        self.assertIn('echo "--stock-esp: no fstab line for the ESP, as a stock install (bko-holt keeps the unmounted ESP as an image)"', TEXT)
        self.assertNotIn("refuse this", TEXT)
        self.assertNotIn("keeps no image", TEXT)

    def test_layouts_and_live_leftovers(self):
        self.assertIn('case $LAYOUT in zfs) ;; *) die "LAYOUT is zfs', TEXT)
        # An earlier run's live pool and md are named, not taken over.
        self.assertIn('grep -qx "$LIVEPOOL"', TEXT)
        self.assertIn("is still attached, an earlier run's live system", TEXT)


class Shared(unittest.TestCase):
    """The disk and NVRAM helpers are freebsd-bootstrap.sh's, word for word:
    each script runs alone from the drive, so they are copies, kept so."""

    def test_word_for_word(self):
        f = FB.read_text()
        for n in SHARED:
            self.assertEqual(sh_function(TEXT, n), sh_function(f, n), n)

    def test_both_delete_freebsd_and_ghostbsd_entries(self):
        self.assertIn('entries_on "$W/stale-guids" "FreeBSD,GhostBSD"', FB.read_text())
        self.assertIn("OLD_LABELS=FreeBSD,GhostBSD", TEXT)
        self.assertIn('entries_on "$W/disk-guids" "$OLD_LABELS"', TEXT)


class EntriesOn(unittest.TestCase):
    """entries_on with a list of labels: the last install's entry is
    FreeBSD's or GhostBSD's, whichever lane ran last on the disk."""

    EFI = """BootCurrent: 0001
BootOrder  : 0005, 0003, 0001
+Boot0001* UEFI QEMU QEMU USB HARDDRIVE STICK PciRoot(0x0)/Pci(0x3,0x0)/USB(0x0,0x0)
 Boot0003* FreeBSD HD(1,GPT,90DC2E1D-F345-11F1-83AA-00E04C6823C3,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)
                      nda0p1:/efi/freebsd/loader.efi (null)
 Boot0005* GhostBSD HD(1,GPT,90dc2e1d-f345-11f1-83aa-00e04c6823c3,0x28,0x82000)/File(\\EFI\\ghostbsd\\BOOTX64.EFI)
 Boot0006* GhostBSD HD(1,GPT,11111111-2222-3333-4444-555555555555,0x28,0x82000)/File(\\EFI\\ghostbsd\\BOOTX64.EFI)
 Boot0007* GhostBSD Live HD(1,GPT,90dc2e1d-f345-11f1-83aa-00e04c6823c3,0x28,0x82000)/File(\\EFI\\BOOT\\BOOTX64.EFI)
 Boot0030* UEFI OS HD(1,GPT,90dc2e1d-f345-11f1-83aa-00e04c6823c3,0x28,0x82000)/File(\\EFI\\BOOT\\BOOTX64.EFI)
"""

    def run_fn(self, call, label="GhostBSD"):
        t = Path(tempfile.mkdtemp(prefix="bs1-gent-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "efi.txt").write_text(self.EFI)
        exe(t / "bin/efibootmgr", f'#!/bin/sh\ncat "{t}/efi.txt"\n')
        (t / "guids").write_text("90dc2e1d-f345-11f1-83aa-00e04c6823c3\n")
        fns = sh_function(TEXT, "entries_on") + sh_function(TEXT, "entry_label")
        r = subprocess.run(["sh", "-c", f'LABEL={label}\n{fns}\n{call}', "sh", str(t / "guids")],
                           capture_output=True, text=True, timeout=10, env={"PATH": f"{t}/bin:{os.environ['PATH']}"})
        return r.stdout.split()

    def test_both_labels(self):
        self.assertEqual(self.run_fn('entries_on "$1" FreeBSD,GhostBSD'), ["0003", "0005"])

    def test_default_label_alone(self):
        self.assertEqual(self.run_fn('entries_on "$1"'), ["0005"])
        self.assertEqual(self.run_fn('entries_on "$1"', label="FreeBSD"), ["0003"])

    def test_entry_label(self):
        self.assertEqual(self.run_fn("entry_label 0005; entry_label 0003"), ["GhostBSD", "FreeBSD"])


class Helpers(unittest.TestCase):
    def call(self, fn, script, stdin=None):
        return subprocess.run(["sh", "-c", sh_function(TEXT, fn) + script], input=stdin, capture_output=True, text=True, timeout=10)

    def test_iso_sha(self):
        t = Path(tempfile.mkdtemp(prefix="bs1-gsha-"))
        self.addCleanup(shutil.rmtree, t, True)
        h = "477ff4c7f042ec7e5a6fe5c2b8894b6b805b14738c2d086e9b0163ba6034cff9"
        (t / "a").write_text(f"SHA256 (GhostBSD-26.2-R15.1p6.iso) = {h}\n")
        (t / "b").write_text(f"{h.upper()}  GhostBSD-26.2-R15.1p6.iso\n")
        (t / "c").write_text("nothing\n")
        r = self.call("iso_sha", f'iso_sha "{t}/a"; iso_sha "{t}/b"; echo "[$(iso_sha "{t}/c")]"')
        self.assertEqual(r.stdout.split(), [h, h, "[]"])

    def test_zfs_mm(self):
        v = "zfs-2.4.2-1-FreeBSD_g6330a45b0\nzfs-kmod-2.4.4-FreeBSD_gabcdef\n"
        self.assertEqual(self.call("zfs_mm", "zfs_mm zfs", v).stdout.strip(), "2.4")
        self.assertEqual(self.call("zfs_mm", "zfs_mm zfs-kmod", v).stdout.strip(), "2.4")
        self.assertEqual(self.call("zfs_mm", "zfs_mm zfs-kmod", "zfs-kmod-2.3.1\n").stdout.strip(), "2.3")


class Config(unittest.TestCase):
    """The pc-sysinstall configuration: Install Station's, with BackShot1's
    two lines after its runCommands."""

    cfg = heredoc(TEXT, '    cat >"$T/pcinstall.cfg" <<EOF')

    def test_install_station_keys(self):
        for line in ("installMode=fresh", "installType=GhostBSD", "installMedium=livezfs", "packageType=livezfs",
                     "zpoolName=zroot", "beName=default", "ashift=12", "partition=ALL", "partscheme=GPT",
                     "bootManager=none", "efiLoader=none", "disk0-part=ZFS $zmb $DATASETS", "disk0-part=SWAP 0 none",
                     "commitDiskPart", "commitDiskLabel", "hostname=installed",
                     "runCommand=sysrc -f /etc/rc.conf.d/initial_setup initial_setup_enable=YES"):
            self.assertIn(line + "\n", self.cfg)

    def test_datasets_are_install_stations(self):
        m = re.search(r"^DATASETS='(.*)'$", TEXT, re.M)
        ds = m.group(1).split(",")
        self.assertEqual(ds[0], "/")
        self.assertIn("/home(mountpoint=/home)", ds)
        self.assertIn("/tmp(mountpoint=/tmp|exec=on|setuid=off)", ds)
        self.assertIn("/var(mountpoint=/var|canmount=off)", ds)
        self.assertEqual(len(ds), 12)

    def test_order(self):
        lines = self.cfg.splitlines()
        last_cmd = max(i for i, x in enumerate(lines) if x.startswith("runCommand="))
        ext = lines.index("runExtCommand=cp -Rp /tmp/bko/keys \\${FSMNT}/tmp/bko-bs1-keys")
        script = lines.index("runScript=/tmp/bko/post-install.sh")
        dev = lines.index("runExtCommand=mount -t devfs devfs \\${FSMNT}/dev")
        undev = lines.index("runExtCommand=umount \\${FSMNT}/dev")
        self.assertLess(last_cmd, ext)
        self.assertLess(ext, dev)
        self.assertLess(dev, script)
        self.assertEqual(undev, script + 1)
        self.assertEqual(undev, len(lines) - 1)
        self.assertLess(lines.index("commitDiskPart"), lines.index("disk0-part=ZFS $zmb $DATASETS"))

    def test_sizes_as_install_station(self):
        self.assertIn("zmb=$((mb - 512 - swapmb - 100))", TEXT)
        self.assertIn("swapmb=$(( $(sysctl -n hw.realmem) / 1048576 ))", TEXT)


class PostInstall(unittest.TestCase):
    """post-install.sh as the bootstrap writes it: two quoted heredocs with
    the run's values between them."""

    @classmethod
    def setUpClass(cls):
        i = TEXT.index('    } >"$T/post-install.sh"')
        j = TEXT.rindex("    {\n        cat <<'EOF'\n#!/bin/sh\n# BackShot1's post-install", 0, i)
        parts = re.findall(r"cat <<'EOF'\n(.*?\n)EOF\n", TEXT[j:i], re.S)
        assert len(parts) == 2, len(parts)
        cls.post = parts[0] + "HOST=a100 DISK=nda0 NICS='vtnet0' NODRM=no STOCKESP=no\n" + parts[1]
        cls.values = re.search(r'^        echo "(HOST=.*)"$', TEXT[j:i], re.M).group(1)

    def test_setup_station_off_and_the_way_in(self):
        for s in ("rm -f /etc/rc.conf.d/initial_setup /etc/wall_cmos_clock", "pw usermod root -h -",
                  'sysrc "ifconfig_$n=DHCP"', "sysrc sshd_enable=YES sshd_rsa_enable=NO sshd_ecdsa_enable=NO",
                  "PermitRootLogin prohibit-password", 'firewall_myservices="22/tcp"',
                  "rm -rf /usr/local/etc/pkg/repos/XDrivers.conf /xdrivers", "pw useradd tester",
                  'echo "BACKOTTER-POST-INSTALL: OK"'):
            self.assertIn(s, self.post)
        self.assertNotIn("ifconfig_DEFAULT", self.post)
        # The desktop stays: nothing deletes packages or turns lightdm off.
        self.assertNotIn("pkg delete", self.post)
        self.assertIn("sysrc lightdm_enable=YES", self.post)

    def sshd_config(self, text):
        """post-install's UseDNS lines run on TEXT, an sshd_config: the file after."""
        i = self.post.index("awk '!d && tolower($1) == \"match\"")
        j = self.post.index("rm -f /etc/ssh/sshd_config.bko\n", i) + len("rm -f /etc/ssh/sshd_config.bko\n")
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / "sshd_config"
            f.write_text(text)
            f.chmod(0o640)
            r = subprocess.run(["sh", "-ec", self.post[i:j].replace("/etc/ssh/sshd_config", str(f))],
                               capture_output=True, text=True, timeout=10)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            self.assertEqual(sorted(x.name for x in Path(d).iterdir()), ["sshd_config"])
            self.assertEqual(f.stat().st_mode & 0o777, 0o640)
            return f.read_text()

    def test_usedns_no(self):
        """FreeBSD's sshd (UseDNS yes, its default) looks the controller up
        before its banner, and GhostBSD's nsswitch.conf asks mdns: ~10 s a
        login (F13's R5).  After root's line; above a Match block, as sshd
        refuses UseDNS in one."""
        self.assertLess(self.post.index("PermitRootLogin prohibit-password"), self.post.index("UseDNS no"))
        stock = "#UseDNS yes\nSubsystem\tsftp\t/usr/libexec/sftp-server\n\n# BackShot1 (ghostbsd-bootstrap.sh)\nPermitRootLogin prohibit-password\n"
        self.assertEqual(self.sshd_config(stock), stock + "\n# BackShot1 (ghostbsd-bootstrap.sh)\nUseDNS no\n")
        matched = "PermitRootLogin no\nMatch User anoncvs\n\tX11Forwarding no\n"
        self.assertEqual(self.sshd_config(matched),
                         "PermitRootLogin no\n# BackShot1 (ghostbsd-bootstrap.sh)\nUseDNS no\nMatch User anoncvs\n\tX11Forwarding no\n")
        # Keywords are case-blind; a commented Match isn't one.
        self.assertIn("UseDNS no\nmatch Address 10.0.0.0/8\n", self.sshd_config("#Match all\nmatch Address 10.0.0.0/8\n"))
        self.assertTrue(self.sshd_config("#Match User x\n").endswith("#Match User x\n\n# BackShot1 (ghostbsd-bootstrap.sh)\nUseDNS no\n"))

    def test_keys_removed_whatever_happens(self):
        # The trap comes first: the keys go whatever happens.
        trap = self.post.index("""trap 'rm -rf "$k"' EXIT""")
        self.assertLess(self.post.index("k=/tmp/bko-bs1-keys\n"), trap)
        self.assertLess(trap, self.post.index("for f in authorized_keys"))

    def test_no_mount_or_umount_in_the_chroot(self):
        # umount(8) in a chroot matches the mount table's "/dev": the stick's.
        body = "\n".join(x for x in self.post.splitlines() if not x.lstrip().startswith("#"))
        self.assertNotRegex(body, r"(^|[;&|\s])(u?mount)\s")

    def test_esp_and_drm_switches(self):
        self.assertIn('if [ "$STOCKESP" = no ]; then', self.post)
        self.assertIn("\\t/boot/efi\\tmsdosfs\\trw\\t2\\t2\\n", self.post)
        self.assertIn('if [ "$NODRM" = yes ]; then sysrc -f /etc/rc.conf.d/xconfig xconfig_enable=NO; fi', self.post)

    def test_post_install_parses(self):
        r = subprocess.run(["sh", "-n"], input=self.post, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(self.post.startswith("#!/bin/sh\n"))
        self.assertEqual(self.values, "HOST=$HOST DISK=$DISK NICS='$nics' NODRM=$NODRM STOCKESP=$STOCKESP")


class Shims(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-gshim-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        self.log = self.t / "shim.log"
        exe(self.t / "real", f'#!/bin/sh\necho "real $*"\n')

    def shim(self, name, *args):
        p = self.t / name
        exe(p, heredoc(TEXT, f'    cat >"$T/bin/{name}" <<\'EOF\''))
        return subprocess.run(["sh", str(p), *args], capture_output=True, text=True, timeout=10,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "BKO_SHIM_LOG": str(self.log),
                                   "BKO_SHIM_REAL": str(self.t / "real")})

    def test_efibootmgr_lists_through_and_logs_changes(self):
        for args in ([], ["-v"], ["--verbose"], ["-E"], ["-E", "-d"], ["--esp", "--device-path", "-v"]):
            r = self.shim("efibootmgr", *args)
            self.assertEqual(r.stdout, f"real {' '.join(args)}\n", args)
        self.assertFalse(self.log.exists())
        held = (["-c", "-l", "/mnt/boot/efi/EFI/ghostbsd/BOOTX64.EFI", "-L", "GhostBSD"], ["-B", "-b", "0005"],
                ["-a", "-b", "0005"], ["-n", "-b", "0005"], ["--create", "--loader", "x", "--label", "GhostBSD"],
                # Forms the shim doesn't know are held too.
                ["-ca", "-l", "x", "-L", "GhostBSD"], ["-Bb", "0005"], ["--label=GhostBSD"], ["-vB", "-b", "0005"],
                ["-u", "/boot/efi"], ["-v", "--delete", "-b", "0001"])
        for args in held:
            r = self.shim("efibootmgr", *args)
            self.assertEqual((r.returncode, r.stdout), (0, ""), args)
        self.assertEqual(self.log.read_text().splitlines(), [" ".join(a) for a in held])

    def test_kldload_skips_what_the_kernel_has(self):
        exe(self.t / "bin/kldstat", '#!/bin/sh\n[ "$2" = -m ] && [ "$3" = efirt ] && exit 0\n[ "$2" = -n ] && [ "$3" = zfs ] && exit 0\nexit 1\n')
        r = self.shim("kldload", "efirt")
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        r = self.shim("kldload", "-n", "/boot/kernel/zfs.ko")
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        r = self.shim("kldload", "geom_uzip")
        self.assertEqual(r.stdout, "real geom_uzip\n")
        self.assertEqual(len(self.log.read_text().splitlines()), 2)

    def test_umount_names_the_chroot_s_mount(self):
        # umount(8) matches names in the whole mount table first: "/mnt" and
        # "/dev" would be the stick's own.  Paths go as the stick sees them.
        self.assertIn("r=${BKO_LIVE_ROOT:-/tmp/bko-bs1-ghost/live}", TEXT)
        self.assertIn("W=/tmp/bko-bs1-ghost\nC=$W/live\n", TEXT)
        exe(self.t / "real", '#!/bin/sh\nfor a; do echo "[$a]"; done\n')
        for args, want in ((["-f", "/mnt"], ["-f", "/L/mnt"]), (["/mnt/dev"], ["/L/mnt/dev"]),
                           (["/mnt/boot/efi/"], ["/L/mnt/boot/efi"]), (["/dev"], ["/L/dev"]), (["/"], ["/L"]),
                           (["-f", "/dev/null"], ["-f", "/dev/null"]), (["/dev/nosuchdisk"], ["/L/dev/nosuchdisk"]),
                           (["-F", "/etc/fstab", "/mnt"], ["-F", "/etc/fstab", "/L/mnt"]),
                           (["-t", "zfs", "-a"], ["-t", "zfs", "-a"]), (["a b"], ["a b"])):
            p = self.t / "umount"
            exe(p, heredoc(TEXT, '    cat >"$T/bin/umount" <<\'EOF\''))
            r = subprocess.run(["sh", str(p), *args], capture_output=True, text=True, timeout=10,
                               env={"PATH": os.environ["PATH"], "BKO_SHIM_LOG": str(self.log),
                                    "BKO_SHIM_REAL": str(self.t / "real"), "BKO_LIVE_ROOT": "/L"})
            self.assertEqual(r.stdout.splitlines(), [f"[{a}]" for a in want], args)
        self.assertEqual(len(self.log.read_text().splitlines()), 10)

    def nvram_ok(self, *lines):
        log = self.t / "efibootmgr.log"
        log.write_text("".join(l + "\n" for l in lines))
        r = subprocess.run(["sh", "-c", "LABEL=GhostBSD\n" + sh_function(TEXT, "nvram_request_ok") + 'nvram_request_ok "$1"', "sh", str(log)],
                           capture_output=True, text=True, timeout=10)
        return r.returncode, r.stdout

    def test_nvram_request_is_checked(self):
        # The bootstrap's own entry is what pc-sysinstall asked for.
        self.assertIn('nvram_request_ok "$W/efibootmgr.log" || exit 1', TEXT)
        self.assertIn("PATH=/tmp/bko/bin:", TEXT)
        f = "/mnt/boot/efi/EFI/ghostbsd/BOOTX64.EFI"
        for ok in ([f"-c -l {f} -L GhostBSD"], [f"--create --loader {f} --label GhostBSD"],
                   [f"-c -a -L GhostBSD -l {f}"], ["-B -b 0005", f"-c -l {f} -L GhostBSD", "-n -b 0007"],
                   [f"-c -l {f} -L FreeBSD", f"-c -l {f} -L GhostBSD"]):
            self.assertEqual(self.nvram_ok(*ok), (0, ""), ok)
        for bad, why in (([], "no entry"), (["-B -b 0005"], "no entry"), (["-ca -l x -L GhostBSD"], "no entry"),
                         ([f"-c -l {f} -L FreeBSD"], "not a GhostBSD entry"), ([f"-c -l {f} -L GhostBSDx"], "not a GhostBSD entry"),
                         ([f"-c -l {f} -L GhostBSD", f"-c -l {f} -L Other"], "not a GhostBSD entry"),
                         (["-c -l /mnt/boot/efi/EFI/freebsd/loader.efi -L GhostBSD"], "not a GhostBSD entry"),
                         ([f"-c -l {f}.bak -L GhostBSD"], "not a GhostBSD entry")):
            rc, out = self.nvram_ok(*bad)
            self.assertEqual(rc, 1, bad)
            self.assertIn(why, out, bad)

    def test_nvram_list_compared_around_pc_sysinstall(self):
        run = TEXT[TEXT.index('if [ "${1:-}" = --run ]; then'):]
        pre = run.index('nvram_list >"$W/nvram-pre"')
        self.assertLess(pre, run.index("pc-sysinstall -c /tmp/bko/pcinstall.cfg"))
        self.assertLess(run.index("pc-sysinstall -c /tmp/bko/pcinstall.cfg"), run.index('nvram_list >"$W/nvram-post"'))
        exe(self.t / "bin/efibootmgr", "#!/bin/sh\nprintf '%s\\n' 'BootCurrent: 0001' 'BootOrder  : 0001, 0000' "
                                       "'+Boot0001* GhostBSD HD(1,GPT,ab)/File(x)' ' Boot0000* UEFI: stick PciRoot(0x0)'\n")
        r = subprocess.run(["sh", "-c", sh_function(TEXT, "nvram_list") + "nvram_list"], capture_output=True, text=True,
                           timeout=10, env={"PATH": f"{self.t}/bin:{os.environ['PATH']}"})
        self.assertEqual(r.stdout.splitlines(), [" Boot0000* UEFI: stick PciRoot(0x0)", "+Boot0001* GhostBSD HD(1,GPT,ab)/File(x)"])


class Teardown(unittest.TestCase):
    """The live system goes on any exit; a mount left under it is never
    removed by rm -rf (pc-sysinstall's new system mounts under it)."""

    def test_no_rm_rf_of_the_live_root(self):
        self.assertNotRegex(TEXT, r'rm -rf "\$C"')
        self.assertIn("""trap 'set +e; live_down "$DISK"; rm -rf "$W/keys"; rmdir "$C" 2>/dev/null; echo "$rc" >"$W/rc"' EXIT""", TEXT)

    def test_live_system_before_the_disk(self):
        run = TEXT[TEXT.index('if [ "${1:-}" = --run ]; then'):]
        sha = run.index('got=$(sha256 -q "$ISO")')
        recv = run.index("zfs recv -u -F")
        clear = run.index('clear_part "$p"')
        pcs = run.index("pc-sysinstall -c /tmp/bko/pcinstall.cfg")
        nv = run.index("efibootmgr --create --activate")
        self.assertLess(sha, recv)
        self.assertLess(recv, clear)
        self.assertLess(clear, pcs)
        self.assertLess(pcs, nv)
        self.assertLess(run.index('live_down "$DISK"\n'), nv)

    def test_mounts_under(self):
        t = Path(tempfile.mkdtemp(prefix="bs1-gmnt-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        exe(t / "bin/mount", "#!/bin/sh\nprintf '%s\\n' '/dev/da0s2a\t/\tufs\trw\t1\t1' 'bkoghostlive\t/tmp/bko-bs1-ghost/live\tzfs\trw\t0\t0' "
                             "'devfs\t/tmp/bko-bs1-ghost/live/dev\tdevfs\trw\t0\t0' 'zroot/ROOT/default\t/tmp/bko-bs1-ghost/live/mnt\tzfs\trw\t0\t0' "
                             "'zroot/home\t/tmp/bko-bs1-ghost/live/mnt/home\tzfs\trw\t0\t0' 'x\t/tmp/bko-bs1-ghost/livex\tzfs\trw\t0\t0'\n")
        r = subprocess.run(["sh", "-c", sh_function(TEXT, "mounts_under") + "mounts_under /tmp/bko-bs1-ghost/live"],
                           capture_output=True, text=True, timeout=10, env={"PATH": f"{t}/bin:{os.environ['PATH']}"})
        self.assertEqual(r.stdout.split(), ["/tmp/bko-bs1-ghost/live/mnt/home", "/tmp/bko-bs1-ghost/live/mnt",
                                            "/tmp/bko-bs1-ghost/live/dev", "/tmp/bko-bs1-ghost/live"])


# Stubs for live_down's tools: what each was asked goes to $T/calls; their
# answers come from files in $T (mounts, pools, vdevs.POOL, datasets.POOL).
LIVE_STUB = r"""#!/bin/sh
T=$(dirname "$(dirname "$0")")
n=${0##*/}
echo "$n $*" >>"$T/calls"
case $n in
mount)
    if [ "$1" = -p ]; then cat "$T/mounts"; exit 0; fi
    # mount -t zfs DS DIR: the dataset as a run left it, the keys in it.
    [ "$1 $2" = "-t zfs" ] && mkdir -p "$4/bko-bs1-keys" ;;
umount) ;;
zpool)
    case $1 in
    list)
        if [ "$2" = -vHP ]; then cat "$T/vdevs.$3" 2>/dev/null; exit; fi
        if [ $# -eq 5 ]; then grep -qx "$5" "$T/pools"; exit; fi
        cat "$T/pools" ;;
    export|destroy) ;;
    esac ;;
zfs) for a; do p=$a; done; cat "$T/datasets.$p" 2>/dev/null ;;
mdconfig) [ "$1" = -l ] && echo "md0 md3" ;;
sysctl) [ "$2" = kern.disks ] && echo "nda0 da0" ;;
esac
exit 0
"""


class LiveDown(unittest.TestCase):
    """live_down and keys_off against stub tools: only the pool on the disk
    is exported, only the recorded md detached, and runExtCommand's key copy
    removed from the new system before its pool goes."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-glive-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        for n in ("mount", "umount", "zpool", "zfs", "mdconfig", "sysctl"):
            exe(self.t / "bin" / n, LIVE_STUB)
        self.w = self.t / "w"
        self.c = self.w / "live"
        (self.c / "mnt/tmp").mkdir(parents=True)
        (self.t / "pools").write_text("bkoghostlive\nzroot\nstick\n")
        (self.t / "vdevs.zroot").write_text("zroot\t31G\n\t/dev/nda0p4\t31G\n")
        (self.t / "vdevs.stick").write_text("stick\t28G\n\t/dev/da0p3\t28G\n")
        (self.t / "vdevs.bkoghostlive").write_text("bkoghostlive\t8G\n\t/dev/md3\t8G\n")
        (self.t / "datasets.zroot").write_text("zroot\nzroot/ROOT\nzroot/ROOT/default\nzroot/tmp\nzroot/home\n")
        (self.t / "datasets.stick").write_text("stick\nstick/tmp\n")
        self.stick_tmp = self.t / "sticktmp"
        (self.stick_tmp / "bko-bs1-keys").mkdir(parents=True)
        self.mdf = self.t / "ghostbsd-live.md"
        self.mdf.write_text("md3\n")
        (self.w / "arc0").write_text("4294967296\n")

    def mounts(self, tmp_mounted=True):
        c = self.c
        rows = [("/dev/da0p2", "/", "ufs"), ("bkoghostlive", c, "zfs"), ("devfs", c / "dev", "devfs"),
                ("tmpfs", c / "tmp", "tmpfs"), ("zroot/ROOT/default", c / "mnt", "zfs"),
                ("stick/tmp", self.stick_tmp, "zfs")]
        if tmp_mounted:
            rows.append(("zroot/tmp", c / "mnt/tmp", "zfs"))
        (self.t / "mounts").write_text("".join(f"{a}\t{b}\t{f}\trw\t0\t0\n" for a, b, f in rows))

    def live_down(self):
        fns = "".join(sh_function(TEXT, n) for n in ("disk_of", "pool_on", "keys_off", "mounts_under", "live_down"))
        script = f'W="{self.w}" C="{self.c}" MDF="{self.mdf}" LIVEPOOL=bkoghostlive\n{fns}live_down nda0'
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, timeout=20,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}"})
        calls = (self.t / "calls").read_text().splitlines()
        return r, [c for c in calls if not c.startswith(("mount -p", "zpool list", "zfs list", "mdconfig -l", "sysctl -n"))]

    def test_pool_on(self):
        fns = "".join(sh_function(TEXT, n) for n in ("disk_of", "pool_on"))
        for pool, disk, want in (("zroot", "nda0", 0), ("stick", "nda0", 1), ("zroot", "da0", 1), ("stick", "da0", 0),
                                 ("bkoghostlive", "nda0", 1), ("nopool", "nda0", 1)):
            r = subprocess.run(["sh", "-c", f"{fns}pool_on {disk} {pool}"], capture_output=True, text=True, timeout=10,
                               env={"PATH": f"{self.t}/bin:{os.environ['PATH']}"})
            self.assertEqual(r.returncode, want, (pool, disk))

    def test_the_pool_on_the_disk_and_the_recorded_md_alone(self):
        keys = self.c / "mnt/tmp/bko-bs1-keys"
        keys.mkdir()
        (keys / "ssh_host_ed25519_key").write_text("x")
        self.mounts()
        r, calls = self.live_down()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(keys.exists())
        self.assertIn(f"  {keys} removed", r.stdout)
        # The stick's own pool and its files are left alone.
        self.assertTrue((self.stick_tmp / "bko-bs1-keys").is_dir())
        self.assertEqual(calls, [f"umount -f {self.c}/tmp", f"umount -f {self.c}/mnt/tmp", f"umount -f {self.c}/mnt",
                                 f"umount -f {self.c}/dev", f"umount -f {self.c}", "zpool export -f zroot",
                                 "zpool destroy -f bkoghostlive", "mdconfig -d -u md3", "sysctl vfs.zfs.arc.max=4294967296"])
        self.assertFalse(self.mdf.exists())
        self.assertFalse((self.w / "arc0").exists())

    def test_geom_sysctls_put_back(self):
        # pc-sysinstall's debugflags=16 and disk_ident off, put back as they were.
        (self.w / "geom0").write_text("kern.geom.debugflags 0\nkern.geom.label.disk_ident.enable 1\n")
        self.mounts()
        r, calls = self.live_down()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls[-2:], ["sysctl kern.geom.debugflags=0", "sysctl kern.geom.label.disk_ident.enable=1"])
        self.assertFalse((self.w / "geom0").exists())

    def test_geom_saved_before_pc_sysinstall(self):
        i = TEXT.index('echo "$o $v" >>"$W/geom0"')
        self.assertLess(i, TEXT.index("/usr/local/sbin/pc-sysinstall -c /tmp/bko/pcinstall.cfg"))
        self.assertGreater(i, TEXT.index('step "pc-sysinstall -c'))

    def test_keys_in_an_unmounted_tmp_dataset(self):
        self.mounts(tmp_mounted=False)
        r, calls = self.live_down()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("  zroot/tmp: bko-bs1-keys removed", r.stdout)
        self.assertEqual(calls[:2], [f"mount -t zfs zroot/tmp {self.w}/kmnt", f"umount {self.w}/kmnt"])
        self.assertFalse((self.w / "kmnt").exists())
        self.assertIn("zpool export -f zroot", calls)
        self.assertNotIn("zpool export -f stick", calls)

    def test_an_md_not_recorded_is_left(self):
        self.mdf.write_text("md7\n")
        self.mounts()
        r, calls = self.live_down()
        self.assertFalse([c for c in calls if c.startswith("mdconfig -d")])
        self.assertFalse(self.mdf.exists())


@unittest.skipUnless(BASH and BSDTAR, "needs bash and bsdtar")
class StageRescue(unittest.TestCase):
    """stage --rescue puts the GhostBSD bootstrap in backshot1/ghostbsd/ and
    TOOLS_DIR/ghostbsd/media (the ISO and its .sha256) beside it."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-gstg-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "state", "tmp", "tools/freebsd/media/offline", "tools/ghostbsd/media"):
            (self.t / d).mkdir(parents=True)
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (self.t / "keys" / f).write_text("x\n")
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        for b in ("bko-holt", "rustic-bko"):
            exe(self.t / "tools" / b, "#!/bin/sh\n")
        (self.t / "tools/freebsd/media/offline/packagesite.pkg").write_text("p\n")
        (self.t / "tools/ghostbsd/media/GhostBSD-26.2-R15.1p6.iso").write_bytes(b"iso" * 1000)
        (self.t / "tools/ghostbsd/media/GhostBSD-26.2-R15.1p6.iso.sha256").write_text("SHA256 (GhostBSD-26.2-R15.1p6.iso) = x\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        exe(self.t / "bin/ssh", """#!/bin/sh
for a; do l=$a; done
case $l in
*guard*) cat >/dev/null ;;
*'sh -s -- drive-check') cat >/dev/null; echo "DRIVE-CHECK OK 1" ;;     # backshot1's drive check: the drive matches
*tar\\ -xpf*) cat >"$T/stage.tar" ;;
*) ;;
esac
""")

    def test_bootstrap_and_media_staged(self):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), "stage", "--rescue", str(self.t / "tools")],
                           capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t),
                                "TMPDIR": str(self.t / "tmp")})
        self.assertEqual(r.returncode, 0, r.stderr)
        with tarfile.open(self.t / "stage.tar") as tf:
            members = {m.name.lstrip("./"): m for m in tf.getmembers()}
        n = "ghostbsd/ghostbsd-bootstrap.sh"
        self.assertIn(n, members)
        self.assertEqual(members[n].mode & 0o777, 0o755)
        self.assertEqual(members[n].uid, 0)
        self.assertEqual(members[n].size, GB.stat().st_size)
        iso = members["ghostbsd/media/GhostBSD-26.2-R15.1p6.iso"]
        self.assertTrue(iso.isfile())
        self.assertEqual(iso.size, 3000)
        self.assertIn("ghostbsd/media/GhostBSD-26.2-R15.1p6.iso.sha256", members)
        self.assertIn("freebsd/freebsd-bootstrap.sh", members)
        # The temporary tree is gone; the ISO in TOOLS_DIR is as it was.
        self.assertEqual(list((self.t / "tmp").iterdir()), [])
        self.assertEqual((self.t / "tools/ghostbsd/media/GhostBSD-26.2-R15.1p6.iso").read_bytes(), b"iso" * 1000)


@unittest.skipUnless(BASH, "needs bash")
class Adopt(unittest.TestCase):
    """bs1-adopt on GhostBSD: ipfw is FreeBSD's firewall_enable (GhostBSD's
    "workstation" rules), named, never changed; LightDM's autologin named."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-gadopt-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()

    def adopt(self, rc_conf, fn, call, lightdm=None):
        (self.t / "rc").write_text(rc_conf)
        exe(self.t / "bin/sysrc", f'#!/bin/sh\n[ "$1" = -n ] || exit 9\nsed -n "s/^$2=\\"\\{{0,1\\}}\\([^\\"]*\\)\\"\\{{0,1\\}}$/\\1/p" "{self.t}/rc" | grep . || exit 1\n')
        lib = (Path(BS1 / "bs1-adopt").read_text())
        body = "\n".join(re.search(rf"^{n}\(\) {{\n.*?^}}\n", lib, re.M | re.S).group(0) for n in fn)
        conf = self.t / "lightdm.conf"
        conf.write_text(lightdm or "[Seat:*]\ngreeter-session=slick-greeter\n")
        script = f'set -euo pipefail\ninit=bsd SOURCE_HOST=a100 LIGHTDM_CONF="{conf}"\n{body}\n{call}\n'
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=20,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}"})

    def test_workstation_with_ssh(self):
        r = self.adopt('firewall_enable="YES"\nfirewall_type="workstation"\nfirewall_myservices="22/tcp"\n', ["open_firewall"], "open_firewall")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("22/tcp is in firewall_myservices", r.stdout)
        self.assertIn("BS1_HOST", r.stdout)
        self.assertEqual(r.stderr, "")

    def test_workstation_without_ssh(self):
        r = self.adopt('firewall_enable="YES"\nfirewall_type="workstation"\nfirewall_myservices="80/tcp"\n', ["open_firewall"], "open_firewall")
        self.assertEqual(r.returncode, 0)
        self.assertIn("no 22/tcp in firewall_myservices", r.stderr)

    def test_other_ipfw_and_pf_named(self):
        r = self.adopt('firewall_enable="YES"\nfirewall_type="/etc/my.rules"\npf_enable="YES"\n', ["open_firewall"], "open_firewall")
        self.assertIn("ipfw is enabled", r.stderr)
        self.assertIn("pf is enabled", r.stderr)

    def test_no_firewall(self):
        r = self.adopt("", ["open_firewall"], "open_firewall")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))

    def test_autologin(self):
        r = self.adopt("", ["desktop_autologin"], 'desktop_autologin && echo "rc 0" || echo "rc $?"')
        self.assertEqual(r.stdout.split(), ["rc", "1"])
        r = self.adopt("", ["desktop_autologin"], "desktop_autologin", lightdm="[Seat:*]\nautologin-user=tester\nautologin-session=mate\n")
        self.assertEqual(r.stdout.strip(), "tester")
        r = self.adopt("", ["desktop_autologin"], 'desktop_autologin || echo none', lightdm="[Seat:*]\n#autologin-user=tester\nautologin-user=\n")
        self.assertEqual(r.stdout.strip(), "none")

    def test_desktop_note(self):
        r = self.adopt("", ["desktop_autologin", "bsd_desktop_note"], "bsd_desktop_note",
                       lightdm="[Seat:*]\nautologin-user=tester\n")
        self.assertEqual(r.returncode, 0)
        self.assertIn("LightDM logs tester in at every boot", r.stderr)
        r = self.adopt("", ["desktop_autologin", "bsd_desktop_note"], "bsd_desktop_note")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("LightDM logs nobody in", r.stdout)

    def test_be_note_never_stops_adopt(self):
        exe(self.t / "bin/mount", "#!/bin/sh\nprintf 'zroot/ROOT/default\t/\tzfs\trw\t0\t0\n'\n")
        exe(self.t / "bin/bectl", "#!/bin/sh\nexit 1\n")
        r = self.adopt("", ["bsd_be_note"], "bsd_be_note; echo after")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["boot environments: unknown (bectl list failed)", "after"])
        exe(self.t / "bin/bectl", "#!/bin/sh\n[ \"$2\" = -H ] && printf 'default\tNR\t/\t1G\t2026\n'\nexit 0\n")
        r = self.adopt("", ["bsd_be_note"], "bsd_be_note")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "boot environments: 1 (bectl list)\n", ""))
        exe(self.t / "bin/bectl", "#!/bin/sh\nprintf 'default\tNR\t/\t1G\t2026\n'\nprintf 'old\t-\t-\t1G\t2026\n'\n")
        r = self.adopt("", ["bsd_be_note"], "bsd_be_note")
        self.assertEqual(r.returncode, 0)
        self.assertIn("2 boot environments (bectl list)", r.stderr)

    def dns_note(self, usedns, hosts):
        exe(self.t / "bin/sshd", f'#!/bin/sh\n[ "$1" = -T ] || exit 9\nprintf "port 22\\nusedns {usedns}\\npermitrootlogin without-password\\n"\n')
        ns = self.t / "nsswitch.conf"
        ns.write_text(f"group: compat\nhosts: {hosts}\nnetworks: files\n")
        # A file a glob of "[NOTFOUND=return]" would match.
        (self.t / "N").write_text("")
        r = self.adopt("", ["bsd_sshd_dns_note"], f'cd "{self.t}"; NSSWITCH_CONF="{ns}"; bsd_sshd_dns_note; echo "rc $?"')
        self.assertEqual(r.stderr, "")
        return r.stdout

    def test_sshd_dns_note(self):
        """A note, nothing changed: UseDNS yes with mdns in the hosts line."""
        out = self.dns_note("yes", "files dns mdns")
        self.assertIn("sshd: UseDNS yes, and nsswitch.conf's hosts line asks mdns (\"files dns mdns\")", out)
        self.assertIn("SSH_CONNECT_TIMEOUT", out)
        self.assertTrue(out.endswith("rc 0\n"))
        self.assertIn("asks mdns4", self.dns_note("yes", "files mdns4_minimal [NOTFOUND=return] dns mdns4"))
        for usedns, hosts in (("no", "files dns mdns"), ("yes", "files dns"), ("yes", "files mdns_minimal [NOTFOUND=return] dns")):
            with self.subTest(usedns=usedns, hosts=hosts):
                self.assertEqual(self.dns_note(usedns, hosts), "rc 0\n")
        # sshd -T failing, or no nsswitch.conf: nothing said, nothing stopped.
        exe(self.t / "bin/sshd", "#!/bin/sh\nexit 255\n")
        r = self.adopt("", ["bsd_sshd_dns_note"], 'NSSWITCH_CONF=/nonexistent; bsd_sshd_dns_note; echo "rc $?"')
        self.assertEqual((r.stdout, r.stderr), ("rc 0\n", ""))

    def test_sshd_dns_note_after_sshd_starts(self):
        text = (BS1 / "bs1-adopt").read_text()
        i = text.index("    start_service ssh sshd\n    [[ $init != bsd ]] || bsd_sshd_dns_note\n")
        self.assertLess(text.index('"$(command -v sshd || echo /usr/sbin/sshd)" -t\n', i - 200), i)
        self.assertIn("NSSWITCH_CONF=/etc/nsswitch.conf\n", text)
        # Nothing in it writes: no redirection into a file, no sysrc, no sed -i.
        body = re.search(r"^bsd_sshd_dns_note\(\) {\n.*?^}\n", text, re.M | re.S).group(0)
        self.assertNotRegex(body.replace("2>/dev/null", ""), r">\s*[/$\"]|sysrc|sed -i|>>")

    def test_bs1_common_freebsd_has_the_same(self):
        a = re.search(r"^desktop_autologin\(\) {\n.*?^}\n", (BS1 / "bs1-adopt").read_text(), re.M | re.S).group(0)
        c = re.search(r"^desktop_autologin\(\) {\n.*?^}\n", (BS1 / "bs1-common-freebsd").read_text(), re.M | re.S).group(0)
        self.assertEqual(a, c)


if __name__ == "__main__":
    unittest.main()
