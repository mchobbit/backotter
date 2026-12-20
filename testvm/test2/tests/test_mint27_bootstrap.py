"""mint27-bootstrap.sh (testvm/realworld: Linux Mint 27 Xfce, Ubuntu 26.04
underneath, from the rescue stick, laid out as Mint's live-installer
2026.12.14.1 does "Erase disk" with "Encrypt") and its QEMU rehearsal: the
arguments, and the installer's rules as the script's own functions run them
from its text: the swapfile's size (the UI's recommendation, the installer's
laptop test, and the smaller size a person types where the recommendation
would set up hibernation: never as big as the RAM), write_fstab's and
write_crypttab's texts to the byte, setup_hostname's /etc/hosts,
setup_keyboard's rewrites (XKBOPTIONS written without its newline),
add_initramfs_module, get_gpu_modules, 61_live-installer.cfg, the pool's
debs as the installer's max() picks them, do_check_grub's entry test.  The
rehearsal's BackShot1 phase: what it stages and the record and crypttab line
it wants (family D: the installer's options with the keyscript added).  No
root, no disk: the script stops at its root check.  Not run: the replay
itself (docs/design/mint27.md: written, not rehearsed)."""

import math
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("mint27-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "mint27-bootstrap.sh"
QEMU = TESTVM / "realworld" / "mint27-bootstrap-qemu.sh"
LINUXLITE_QEMU = TESTVM / "realworld" / "linuxlite-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
GIB = 1 << 30


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


FUNCTIONS = ["die", "check_passphrase", "is_laptop", "swapfile_mb", "resume_sized", "part_prefix", "fstab_text",
             "crypttab_line", "hosts_text", "keyboard_rewrite", "add_initramfs_module", "gpu_modules", "grub_61_text",
             "deb_for", "grub_has_entry"]


# partitioning.py's get_swapfile_recommended_mb and main.py's root estimate,
# as live-installer 2026.12.14.1 has them.
def recommended_py(ram_mb, total_mb, laptop):
    max_mb = 0.10 * total_mb
    if laptop and ram_mb * 1.1 <= max_mb:
        size_mb = ram_mb * 1.1
    else:
        size_mb = min(math.sqrt(ram_mb / 1024) * 1024, max_mb)
    return max(256, int(size_mb // 100 * 100))


def swapfile_py(ram_kb, disk_bytes, laptop):
    ram = ram_kb / 1024
    root = max(0, (disk_bytes / (1024 * 1024) - 1500) * 0.93)
    rec = recommended_py(ram, root, laptop)
    size = rec
    if size >= ram:
        # The UI's hint ("%.1f GB"), typed into the spin button; assign_swapfile_size.
        size = int(round(float("%.1f" % (recommended_py(ram, root, False) / 1024)) * 1024))
    return size, rec


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\nLUKS_NAME=cryptroot\n" + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def tmpdir(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        return Path(d)


class Arguments(unittest.TestCase):
    """Everything before the root check."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_good_command_line_reaches_the_root_check(self):
        rc, out = self.run_script("214532A60C34", "/mnt/bs1-backup/backshot1/mint27/linuxmint-27-xfce-64bit.iso",
                                  "/mnt/bs1-backup/backshot1/keys", "x13")
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def test_bad_command_lines(self):
        iso, keys = "/x/m.iso", "/x/keys"
        for want, args in (("usage:", ()), ("usage:", ("S", iso, keys)), ("usage:", ("S", iso, keys, "x13", "more")),
                           ("isn't a plain serial number", ("S N", iso, keys, "x13")),
                           ("isn't a plain host name", ("S", iso, keys, "X13")),
                           ("absolute paths", ("S", "m.iso", keys, "x13"))):
            with self.subTest(args=args):
                rc, out = self.run_script(*args)
                self.assertEqual(rc, 1, out)
                self.assertNotIn("run it as root", out)
                self.assertIn(want, out)

    def test_pins(self):
        self.assertIn("ISO_SHA256=fe25a1fd43be35ca11634d9c4f351900d5dabc31599d89924eada674b9b8ff25\n", TEXT)
        self.assertIn("LI_VERSION=2026.12.14.1\n", TEXT)
        self.assertIn("LUKS_NAME=cryptroot\n", TEXT)
        self.assertIn("EFI_ID=ubuntu ", TEXT)

    def test_syntax(self):
        for f in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


class Swapfile(Base):
    CASES = [(kb, db, lap) for kb in (2_000_000, 4_000_000, 8_135_000, 16_252_928, 32_505_856, 65_000_000)
             for db in (20 * GIB, 40 * GIB, 64 * GIB, 256 * GIB, 512 * GIB, 1_000_204_886_016, 2 * 10 ** 12)
             for lap in (True, False)]

    def test_matches_the_installer_and_is_never_as_big_as_the_ram(self):
        body = "".join(f"swapfile_mb {kb} {db} {'yes' if lap else 'no'}\n" for kb, db, lap in self.CASES)
        got = [tuple(map(int, l.split())) for l in self.out(body).splitlines()]
        self.assertEqual(len(got), len(self.CASES))
        for (kb, db, lap), g in zip(self.CASES, got):
            with self.subTest(kb=kb, db=db, laptop=lap):
                self.assertEqual(g, swapfile_py(kb, db, lap))
                self.assertLess(g[0], kb / 1024)
                rc, _, _ = self.sh(f"resume_sized {g[0]} {kb}")
                self.assertEqual(rc, 1, "resume_sized says the installer would set up hibernation")

    def test_x13_like_laptop_types_a_smaller_size(self):
        # 16 GB, a 1 TB disk, a laptop: the UI would recommend RAM x 1.1.
        size, rec = map(int, self.out("swapfile_mb 16252928 1000204886016 yes").split())
        self.assertGreaterEqual(rec, 16252928 / 1024)
        self.assertEqual(size, int(round(float("%.1f" % (recommended_py(16252928 / 1024, 0.93 * (1000204886016 / 2 ** 20 - 1500), False) / 1024)) * 1024)))
        self.assertLess(size, 16252928 / 1024)

    def test_qemu_like_desktop_keeps_the_recommendation(self):
        size, rec = map(int, self.out("swapfile_mb 8135000 42949672960 no").split())
        self.assertEqual(size, rec)
        self.assertEqual(rec, 2800)  # sqrt(7.76 GiB) = 2.79 GiB, floored to 100 MB

    def test_resume_sized(self):
        self.assertEqual(self.sh("resume_sized 8000 8192000")[0], 0)
        self.assertEqual(self.sh("resume_sized 7999 8192000")[0], 1)

    def test_is_laptop(self):
        def sysfs(supplies=(), chassis=None):
            d = self.tmpdir()
            for name, typ, scope in supplies:
                p = d / "class" / "power_supply" / name
                p.mkdir(parents=True)
                (p / "type").write_text(typ + "\n")
                if scope:
                    (p / "scope").write_text(scope + "\n")
            if chassis is not None:
                (d / "class" / "dmi" / "id").mkdir(parents=True)
                (d / "class" / "dmi" / "id" / "chassis_type").write_text(chassis + "\n")
            return d
        for want, d in (("yes", sysfs([("BAT0", "Battery", None)], "3")),
                        ("yes", sysfs([("BAT0", "Battery", "System")])),
                        ("no", sysfs([("hidpp_battery_0", "Battery", "Device")], "3")),
                        ("yes", sysfs([("hidpp_battery_0", "Battery", "Device")], "10")),
                        ("no", sysfs([("AC", "Mains", None)], "1")),
                        ("yes", sysfs([], "31")),
                        ("no", sysfs([], "x")),
                        ("no", sysfs())):
            with self.subTest(d=d):
                self.assertEqual(self.out(f"is_laptop {d}").strip(), want)


class Texts(Base):
    def test_fstab(self):
        got = self.out("fstab_text R-UUID /dev/nvme0n1p2 B-UUID /dev/nvme0n1p1 E-UUID")
        self.assertEqual(got, "#### Static Filesystem Table File\n"
                              "# /dev/mapper/cryptroot\nUUID=R-UUID /  ext4 errors=remount-ro 0 1\n"
                              "# /dev/nvme0n1p2\nUUID=B-UUID /boot  ext4 errors=remount-ro 0 1\n"
                              "# /dev/nvme0n1p1\nUUID=E-UUID /boot/efi  vfat umask=0077 0 1\n"
                              "# /swapfile\n/swapfile none   swap sw 0 0\n")

    def test_crypttab_line_and_61(self):
        self.assertEqual(self.out(f"crypttab_line {UUID}"), f"cryptroot   UUID={UUID}   none   luks,discard,tries=3\n")
        self.assertEqual(self.out(f"grub_61_text {UUID}"),
                         f'#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX="cryptdevice=UUID={UUID}:cryptroot root=/dev/mapper/cryptroot"\n')

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text x13"),
                         "127.0.0.1\tlocalhost\n127.0.1.1\tx13\n# The following lines are desirable for IPv6 capable hosts\n"
                         "::1     localhost ip6-localhost ip6-loopback\nfe00::0 ip6-localnet\nff00::0 ip6-mcastprefix\n"
                         "ff02::1 ip6-allnodes\nff02::2 ip6-allrouters\nff02::3 ip6-allhosts\n")

    def test_keyboard_rewrite(self):
        d = self.tmpdir()
        # The image's /etc/default/keyboard and console-setup.
        (d / "keyboard").write_text('# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                                    'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')
        (d / "console-setup").write_text('# CONFIGURATION FILE FOR SETUPCON\n\nACTIVE_CONSOLES="/dev/tty[1-6]"\n\nCHARMAP="UTF-8"\n')
        got = self.out(f"keyboard_rewrite {d}/keyboard pc105 us '' yes")
        self.assertEqual(got, '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                              'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=grp:win_space_toggle\nBACKSPACE="guess"\n')
        self.assertEqual(self.out(f"keyboard_rewrite {d}/console-setup pc105 us '' no"), (d / "console-setup").read_text())
        got = self.out(f"printf 'XKBVARIANT=\"\"\\r\\nXKBOPTIONS=x' >{d}/k2; keyboard_rewrite {d}/k2 m fr oss yes")
        self.assertEqual(got, 'XKBVARIANT="oss"\nXKBOPTIONS=grp:win_space_toggle')

    def test_add_initramfs_module(self):
        d = self.tmpdir()
        f = d / "modules"
        f.write_text("# List of modules\n# xts\nraid1")
        self.out(f"for m in aes-i586 xts raid1 xts; do add_initramfs_module {f} $m; done; add_initramfs_module {d}/new dm-mod")
        self.assertEqual(f.read_text(), "# List of modules\n# xts\nraid1\naes-i586\nxts\n")
        self.assertEqual((d / "new").read_text(), "dm-mod\n")

    def test_gpu_modules(self):
        d = self.tmpdir()
        for card, mod in (("card0", "i915"), ("card1", "nouveau"), ("card2", "amdgpu"), ("card3", "i915"), ("card4", "nvidia_drm")):
            (d / "module" / mod).mkdir(parents=True, exist_ok=True)
            drv = d / "drivers" / mod
            drv.mkdir(parents=True, exist_ok=True)
            if not (drv / "module").exists():
                (drv / "module").symlink_to(d / "module" / mod)
            dev = d / "class" / "drm" / card / "device"
            dev.mkdir(parents=True)
            (dev / "driver").symlink_to(drv)
        (d / "class" / "drm" / "card0-HDMI-A-1").mkdir()
        self.assertEqual(self.out(f"gpu_modules {d}"), "amdgpu\ni915\n")

    def test_deb_for_and_grub_entry(self):
        d = self.tmpdir()
        for p in ("g/grub2-unsigned/grub-efi-amd64-bin_2.14-2ubuntu1_amd64.deb", "g/grub2-unsigned/grub-efi-amd64_2.14-2ubuntu1_amd64.deb",
                  "g/x/grub-efi-amd64-bin_2.14-2ubuntu2_amd64.deb"):
            (d / p).parent.mkdir(parents=True, exist_ok=True)
            (d / p).write_text("")
        self.assertEqual(self.out(f"deb_for {d} grub-efi-amd64-bin"), f"{d}/g/x/grub-efi-amd64-bin_2.14-2ubuntu2_amd64.deb\n")
        self.assertEqual(self.out(f"deb_for {d} shim-signed"), "")
        cfg = d / "grub.cfg"
        cfg.write_text("menuentry 'Linux Mint 27 Xfce' --class linuxmint --class gnu-linux {\n")
        self.assertEqual(self.sh(f"grub_has_entry {cfg}")[0], 0)
        cfg.write_text("menuentry 'Ubuntu' --class ubuntu {\n")
        self.assertEqual(self.sh(f"grub_has_entry {cfg}")[0], 1)

    def test_part_prefix(self):
        self.assertEqual(self.out("part_prefix /dev/nvme0n1; part_prefix /dev/sda"), "p\n\n")


class Order(unittest.TestCase):
    """The replay's order where it matters."""

    def test_nothing_erased_before_the_checks_and_the_debs(self):
        erase = TEXT.index('step "erasing $DISK')
        for before in ('die "mint-drivers wants broadcom-sta-dkms', 'die "the installer\'s own functions say',
                       'die "a $SWAP_MB MB swapfile isn\'t smaller than the RAM', 'sed \'s/^/  /\' "$DEBS/SHA256SUMS"',
                       'not the installer ($LI_VERSION) this replays'):
            self.assertLess(TEXT.index(before), erase, before)

    def test_installer_order(self):
        marks = ['lsh "parted -s $DISK mklabel gpt"', "live cryptsetup luksFormat -c aes-xts-plain64",
                 'lsh "fallocate -l ${SWAP_MB}M $TL/swapfile"', 'lsh "rsync --verbose --archive --no-D --acls --hard-links --xattrs',
                 'in_sh "apt-get remove --purge --yes --force-yes $remove"', 'in_root adduser --disabled-password',
                 'in_sh "passwd -dl root"', 'fstab_text "$ROOT_FS_UUID"', 'hosts_text "$HOST"', 'in_sh "setupcon --save-only"',
                 'grub_61_text "$LUKS_UUID"', 'in_sh "dpkg -i /debs/*"', 'in_sh "grub-install --force --target=x86_64-efi $DISK"',
                 '"/usr/sbin/update-initramfs -t -u -k all"', 'in_sh "dpkg --configure -a"', 'in_sh "dpkg -i /run/bko-debs/*.deb"',
                 "echo BKO-MINT27-INSTALL-OK"]
        idx = [TEXT.index(m) for m in marks]
        self.assertEqual(idx, sorted(idx))

    def test_host_swaps_off_before_the_initramfs(self):
        self.assertLess(TEXT.index('host_swaps_off "$PROC_SWAPS"'), TEXT.index('"/usr/sbin/update-initramfs -t -u -k all"'))

    def test_initrd_sha1sum_does_not_die(self):
        # installer.py ignores it (os.system); on Mint 27 it fails: no /var/lib/initramfs-tools.
        line = next(ln for ln in TEXT.splitlines() if ln.startswith('in_sh "/usr/bin/sha1sum /boot/initrd.img-$kver'))
        self.assertNotIn("die ", line)
        self.assertIn("(the installer goes on)", line)
        self.assertNotIn("mkdir", TEXT[TEXT.index("adjust-grub-title exited"):TEXT.index(line)])


class SwapBack(unittest.TestCase):
    """swap_unit_start and host_swaps_back with a fake systemctl."""

    def run_back(self, fails):
        with tempfile.TemporaryDirectory() as d:
            swaps = Path(d) / "swaps"
            swaps.write_text("Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100\n")
            stubs = f"""
LOG={d}/log; N={d}/n; echo 0 >"$N"
systemctl() {{
    echo "systemctl $*" >>"$LOG"
    case $1 in
    start) n=$(( $(cat "$N") + 1 )); echo $n >"$N"; (( n > {fails} )) && return 0
           echo "A dependency job for $2 failed." >&2; return 1 ;;
    show) printf '%s\n' "systemd-zram-setup@zram0.service system.slice" "dev-zram0.device"; return 0 ;;
    status) echo "x $5 - failed"; return 3 ;;
    *) return 0 ;;
    esac
}}
udevadm() {{ echo "udevadm $*" >>"$LOG"; }}
journalctl() {{ printf '%s\n' "systemd[1]: zram setup failed" "kernel: unrelated"; }}
sleep() {{ :; }}
"""
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + stubs + function("swap_unit_start") + function("host_swaps_back")
                                + f"PROC_SWAPS={swaps}\nHOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nhost_swaps_back\n"
                                + "cat \"$LOG\""], capture_output=True, text=True)
            return r

    def test_first_try(self):
        r = self.run_back(0)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, "")
        self.assertEqual(r.stdout, "systemctl start dev-zram0.swap\n")

    def test_retries_after_settle_and_reset_failed(self):
        r = self.run_back(2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("couldn't start dev-zram0.swap; what systemd says:", r.stderr)
        self.assertIn("    x dev-zram0.swap - failed", r.stderr)
        self.assertIn("    systemd[1]: zram setup failed", r.stderr)
        self.assertNotIn("unrelated", r.stderr)
        self.assertIn("started dev-zram0.swap on try 3", r.stderr)
        self.assertNotIn("couldn't start dev-zram0.swap (/dev/zram0) again", r.stderr)
        self.assertIn("systemctl status --no-pager --full --lines=4 dev-zram0.swap systemd-zram-setup@zram0.service\n", r.stdout)
        self.assertIn("systemctl reset-failed dev-zram0.swap systemd-zram-setup@zram0.service\n", r.stdout)
        self.assertIn("udevadm settle --timeout=10\n", r.stdout)
        self.assertEqual(r.stdout.count("systemctl start "), 3)

    def test_gives_up_warning_only(self):
        r = self.run_back(99)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.count("systemctl start "), 4)
        self.assertIn("couldn't start dev-zram0.swap (/dev/zram0) again", r.stderr)


class Rehearsal(unittest.TestCase):
    def test_stages_what_backshot1_stage_does(self):
        want = re.search(r'^BS1_SCRIPTS="([^"]+)"$', LINUXLITE_QEMU.read_text(), re.M).group(1)
        self.assertIn(f'BS1_SCRIPTS="{want}"\n', QTEXT)

    def test_family_d_record_and_crypttab(self):
        r = subprocess.run([BASH, "-c", "MAP=cryptroot BIG=mybig512\n" + function("want_record", QTEXT) + function("want_crypttab", QTEXT)
                            + f"want_record {UUID}; want_crypttab {UUID}"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"family=D generator=initramfs-tools volumes=cryptroot:{UUID}:D label=mybig512 "
                                   f"path=/backshot1/keys/disk-passphrase fstype=xfs\n"
                                   f"cryptroot\tUUID={UUID}\tnone\tluks,discard,tries=3,keyscript=/usr/local/lib/backshot1/unlock-key\n")

    def test_runs_the_bootstrap_and_wants_its_line(self):
        self.assertIn("bash $P/mint27-bootstrap.sh $SERIAL $P/$(basename \"$ISO\") $KD $HOST", QTEXT)
        self.assertIn("grep -qx BKO-MINT27-INSTALL-OK", QTEXT)
        self.assertIn("PORT=${4:-3051}\n", QTEXT)
        self.assertIn("SERIAL=BKOMINTTEST HOST=mint27test\n", QTEXT)


if __name__ == "__main__":
    unittest.main()
