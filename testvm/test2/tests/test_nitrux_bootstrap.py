"""nitrux-bootstrap.sh (testvm/realworld: Nitrux 7.0.0, OpenRC, from the
rescue stick, laid out as its Calamares 3.4.2 with kpmcore 26.04 does "Erase
disk" with "Encrypt system") and its QEMU rehearsal: the arguments, the
pins, and the installer's rules as the script's own functions run them from
its text: doAutopartition's layout (against the same arithmetic in Python,
and the rehearsal's EXPECT_LAYOUT), /etc/fstab and /etc/crypttab to the byte
as the fstab module's Python formats them, openrcdmcryptcfg's lines,
grubcfg's kernel parameters and /etc/default/grub, the shellprocess
configurations' commands, settings.conf's exec sequence, firewalld's zone.
No root, no disk: the script stops at its root check."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("nitrux-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "nitrux-bootstrap.sh"
QEMU = TESTVM / "realworld" / "nitrux-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
CODE = TEXT[TEXT.index("# --- Arguments"):]
GIB = 1 << 30


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in nitrux-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M | re.S)
    assert m, f"no {name}=\"...\" in nitrux-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_GAP_BYTES", "ESP_BYTES", "GPT_OVERHEAD", "REQUIRED_B", "ESP_NAME", "SWAP_NAME", "CRYPTTAB_OPTIONS",
                     "OPT_EFI", "OPT_F2FS", "DNSCRYPT_TOML", "DNSCRYPT_DNSMASQ", "DNSCRYPT_PORT"))
CONSTANTS += "".join(f'{n}="{quoted(n)}"\n' for n in ("LAYOUT", "KERNEL_PARAMS"))
FUNCTIONS = ["die", "check_passphrase", "bytes_to_sectors", "align_end_4k", "swap_suggestion", "layout_plan",
             "fstab_module_disk", "disk_ssd", "fstab_line", "crypttab_line", "fstab_text", "crypttab_text",
             "dmcrypt_append", "grub_cmdline", "grub_default_params", "grub_default_rewrite", "exec_sequence",
             "status_version", "zone_allows_ssh", "zone_add_port22", "shellprocess_script", "deb_ok",
             "deb_package_version", "apt_sim_installs", "apt_show_size_sha", "grub_linux_check",
             "dnscrypt_move_port"]


def layout_py(lss, total, mem):
    """doAutopartition (UEFI, swap "small", encryption on), in Python."""
    def to_sectors(b):
        b = -(-b // lss) * lss
        return -(-b // (1 << 20)) * (1 << 20) // lss

    def align(s):
        return s - (s + 1) % 8 if lss == 512 else s
    first = to_sectors(2 << 20)
    efi = to_sectors(100 << 20)
    last = align(total - 67)
    out = [(1, first, efi, "ESP")]
    first += efi
    avail = (last - first + 1) * lss
    swap = 2 * mem if mem <= 4 * GIB else (8 * GIB if mem <= 8 * GIB else mem)
    swap = min(swap, 8 * GIB)
    swap = int(swap * 1.1 + 0.5)
    swap = min(swap, avail // 10)
    root_last = last
    if avail > int(15.21 * GIB) + (600 << 20) + swap:
        root_last = align(last - (swap // lss + 1))
    else:
        swap = 0
    t = root_last - first + 1
    cur, n = first, 2
    for name, pct in (("NX_ROOT", 23), ("NX_HOME", 67), ("NX_VAR_LIB", 10)):
        s = t * pct // 100
        out.append((n, cur, s, name))
        cur += s
        n += 1
    if swap:
        out.append((n, root_last + 1, last - root_last, "SWAP"))
    return "\n".join(" ".join(map(str, r)) for r in out) + "\n"


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def tmpfile(self, text):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(text)
        self.addCleanup(os.unlink, f.name)
        return f.name


class Arguments(unittest.TestCase):
    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/nitrux/nitrux-contemporary-cachy-mesa-5dbf2755-amd64.iso"
        rc, out = self.run_script("BKONXTEST", iso, "/mnt/bs1-backup/backshot1/keys", "nxtest")
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)
        for want, args in (("usage:", ()), ("isn't a plain serial number", ("S7X;rm", iso, "/k", "a100")),
                           ("isn't a plain host name", ("S7X", iso, "/k", "A100")),
                           ("absolute paths", ("S7X", "n.iso", "/k", "a100"))):
            rc, out = self.run_script(*args)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("run it as root", out)
            self.assertIn(want, out)


class Pins(unittest.TestCase):
    def test_iso(self):
        self.assertEqual(pinned("ISO_SHA512"), "1959bc456778c8bd93834bd4248ed42c97b48be06c7b329e144e200607941b62"
                                               "e4db8e42e906d4e2b7fbbce4baabb1d9319d1bb8af6e90fd9c0d4a764b1f7439")
        self.assertEqual(pinned("ISO_BYTES"), "2793234432")
        self.assertIn("/casper/filesystem.squashfs", CODE)

    def test_installer_sums(self):
        sums = [l.split() for l in quoted("INSTALLER_SUMS").strip().splitlines()]
        self.assertEqual(len(sums), 37)
        for h, f in sums:
            self.assertRegex(h, r"^[0-9a-f]{64}$")
        files = {f for _, f in sums}
        for m in ("settings", "partition", "grubcfg", "bootloader", "packages", "users", "fstab", "luksbootkeyfile",
                  "shellprocess_nx-SP#03rdpkg"):
            self.assertIn(f"etc/calamares/modules/{m}.conf" if m != "settings" else "etc/calamares/settings.conf", files)
        self.assertIn("$MODDIR/initramfscfg/encrypt_hook", files)
        # Every mismatch listed before the run stops.
        self.assertIn('bad+=("/$f: sha256 $got")', CODE)

    def test_packages_as_the_image_has_them(self):
        # The image's dpkg status, read 2026-12-15: kpmcore 26.04 is
        # libkpmcore13 (the first rehearsal stopped at libkpmcore12).
        self.assertEqual((pinned("CALAMARES_VERSION"), pinned("KPMCORE_PKG"), pinned("KPMCORE_UPSTREAM"),
                          pinned("CRYPTSETUP_VERSION"), pinned("KVER"), pinned("SNAPSHOT")),
                         ("3.4.2-1.1+b1", "libkpmcore13", "26.04.0", "2:2.8.6-2", "7.2.6-nitrux", "20260725T202958Z"))
        self.assertNotIn("libkpmcore12", CODE)

    def test_ssh_keygen_only_after_openssh(self):
        # The image has no openssh-client: ssh-keygen isn't one of the
        # image's tools, it is checked after openssh-server's install.
        tools = re.search(r"^for t in cryptsetup update-initramfs .*?; do$", CODE, re.M | re.S).group(0)
        self.assertNotIn("ssh-keygen", tools)
        self.assertLess(CODE.index("dpkg -i of the snapshot's .debs failed"), CODE.index("command -v ssh-keygen"))
        self.assertLess(CODE.index("command -v ssh-keygen"), CODE.index("in_root ssh-keygen -A"))

    def test_required_ram_before_the_erase(self):
        # welcome.conf's requiredRam 4.00 (checkEnoughRam: 95 % of it),
        # checked before anything is erased.
        self.assertEqual(pinned("REQUIRED_RAM_B"), str(4 * GIB))
        self.assertIn("(( mem * 20 >= REQUIRED_RAM_B * 19 ))", CODE)
        self.assertLess(CODE.index("REQUIRED_RAM_B * 19"), CODE.index('step "erasing'))

    def test_luks_and_pbkdf(self):
        # kpmcore's luksFormat (no --pbkdf: argon2id by default) and
        # luksbootkeyfile's --pbkdf argon2id; the passphrase on stdin only.
        self.assertIn("luksFormat", CODE)
        self.assertNotRegex(CODE, r"luksFormat[^\n]*--pbkdf")
        self.assertIn('luksAddKey --pbkdf "$LUKS2_HASH"', CODE)
        self.assertEqual(pinned("LUKS2_HASH"), "argon2id")
        self.assertNotRegex(CODE, r'cryptsetup[^\n]*"\$\(cat')


class Layout(Base):
    def plan(self, lss, total, mem):
        return self.out(f"layout_plan {lss} {total} {mem}\n")

    def test_against_python(self):
        for total, mem in ((40 * GIB // 512, 8 * GIB), (40 * GIB // 512, 2 * GIB), (16 * GIB // 512, 8 * GIB),
                           (1953525168, 64 * GIB), (500118192, 16 * GIB), (31 * GIB // 512 + 7, 3 * GIB)):
            self.assertEqual(self.plan(512, total, mem), layout_py(512, total, mem), (total, mem))
        self.assertEqual(self.plan(4096, 40 * GIB // 4096, 8 * GIB), layout_py(4096, 40 * GIB // 4096, 8 * GIB))

    def test_rehearsal_expects_the_plan(self):
        want = re.search(r'^EXPECT_LAYOUT="([^"]*)"', QTEXT, re.M).group(1) + "\n"
        self.assertEqual(self.plan(512, 40 * GIB // 512, 8 * GIB), want)
        # Any RAM over 4 GiB gives the same plan on this disk (a tenth).
        self.assertEqual(self.plan(512, 40 * GIB // 512, 7 * GIB + 900 * (1 << 20)), want)

    def test_small_disk_no_swap(self):
        p = self.plan(512, 16 * GIB // 512, 8 * GIB)
        self.assertNotIn("SWAP", p)
        self.assertEqual(len(p.splitlines()), 4)


class Files(Base):
    U = ["11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222",
         "33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444"]

    def test_fstab(self):
        m = ["luks-" + u for u in self.U]
        out = self.out(f'fstab_text ABCD-1234 {m[0]} {m[1]} {m[2]} {m[3]} defaults,inode64,discard yes\n')
        f2 = pinned("OPT_F2FS")
        line = "{:41} {:<14} {:<7} {:<10} 0 {}".format
        want = [line("UUID=ABCD-1234", "/boot/efi", "vfat", "umask=0077", 2),
                line("/dev/mapper/" + m[0], "/", "xfs", "defaults,inode64,discard", 1),
                line("/dev/mapper/" + m[1], "/home", "f2fs", f2, 2),
                line("/dev/mapper/" + m[2], "/var/lib", "f2fs", f2, 2),
                line("/dev/mapper/" + m[3], "swap", "swap", "defaults", 0),
                line("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0)]
        self.assertEqual(out.splitlines()[7:], want)
        self.assertTrue(out.startswith("# /etc/fstab: static file system information.\n"))
        out = self.out(f'fstab_text ABCD-1234 {m[0]} {m[1]} {m[2]} "" defaults,inode64 no\n')
        self.assertEqual(len(out.splitlines()), 11)

    def test_crypttab_and_dmcrypt(self):
        args = " ".join(f"luks-{u} {u}" for u in self.U)
        out = self.out(f"crypttab_text /crypto_keyfile.bin {args}\n")
        want = ["{:21} {:<45} {} {}".format("luks-" + u, "UUID=" + u, "/crypto_keyfile.bin", "luks") for u in self.U]
        self.assertEqual(out.splitlines()[13:], want)
        out = self.out(f"dmcrypt_append luks-{self.U[1]} {self.U[1]}\n")
        self.assertEqual(out, f"\ntarget=luks-{self.U[1]}\nsource=/dev/disk/by-uuid/{self.U[1]}\nkey=/crypto_keyfile.bin\n")


class Grub(Base):
    def test_cmdline(self):
        out = self.out("grub_cmdline RU luks-RU yes luks-S quiet splash resume=x amd_prefcore=disabled loglevel=3 foo=1\n").split()
        kp = quoted("KERNEL_PARAMS").split()
        self.assertEqual(out[:len(kp)], kp)
        self.assertIn("overlayroot=tmpfs:swap=1,recurse=0", kp)
        self.assertEqual(out[len(kp):], ["cryptdevice=UUID=RU:luks-RU", "root=/dev/mapper/luks-RU", "splash",
                                         "resume=/dev/mapper/luks-S", "loglevel=3", "foo=1"])
        out = self.out("grub_cmdline RU luks-RU no '' \n").split()
        self.assertNotIn("splash", out)
        self.assertFalse(any(w.startswith("resume=") for w in out))

    def test_default_rewrite(self):
        f = self.tmpfile('GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR="Nitrux"\n  GRUB_CMDLINE_LINUX_DEFAULT="quiet a=1"  \n'
                         'GRUB_ENABLE_CRYPTODISK=y\nGRUB_DISABLE_OS_PROBER=false\n')
        self.assertEqual(self.out(f"grub_default_params {f}\n"), "quiet\na=1\n")
        out = self.out(f"grub_default_rewrite {f} 'x y' Nitrux\n")
        self.assertEqual(out, "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR='Nitrux'\nGRUB_CMDLINE_LINUX_DEFAULT='x y'\n"
                              "GRUB_ENABLE_CRYPTODISK=y\nGRUB_DISABLE_OS_PROBER=false\n")


class Sequence(Base):
    SP04 = r'''---
dontChroot: false
timeout: 120
script:
  - "sed -i '/^\\[terminal\\]/,/^\\[/ s|^\\( *vt *= *\\).*|\\17|' ${ROOT}/etc/greetd/config.toml"
  - "rm -f ${ROOT}/usr/bin/linker"
'''

    def test_shellprocess_script(self):
        f = self.tmpfile(self.SP04)
        self.assertEqual(self.out(f"shellprocess_script {f}\n"),
                         "sed -i '/^\\[terminal\\]/,/^\\[/ s|^\\( *vt *= *\\).*|\\17|' //etc/greetd/config.toml\n"
                         "rm -f //usr/bin/linker\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_shellprocess_sed_runs(self):
        f = self.tmpfile(self.SP04)
        cmd = self.out(f"shellprocess_script {f}\n").splitlines()[0].replace("//etc/greetd/config.toml", "$1")
        toml = self.tmpfile('[terminal]\nvt = "next"\n\n[default_session]\nuser = "_greetd"\n')
        subprocess.run([BASH, "-c", cmd, "sh", toml], check=True)
        self.assertIn("vt = 7\n", Path(toml).read_text())

    def test_exec_sequence(self):
        seq = quoted("EXEC_SEQUENCE").split()
        conf = ("---\nsequence:\n- show:\n  - welcome\n\n- exec:\n" + "".join(f"  - {m}\n" for m in seq)
                + "\n- show:\n  - finished\n")
        self.assertEqual(self.out(f"exec_sequence {self.tmpfile(conf)}\n").split(), seq)
        self.assertNotIn("luksopenswaphookcfg", seq)
        self.assertEqual(seq[0], "partition")
        self.assertEqual(seq[-1], "umount")


class Firewall(Base):
    # A dpkg-deb as the real one prints: -f with one field its value, with
    # more "Field: value" lines; --show/-W its --showformat.
    DPKG_DEB = r"""#!/bin/bash
declare -A v=([Package]=openssh-client [Version]=1:10.3p1-5 [Architecture]=amd64)
case $1 in
-f|--field)
    shift 2
    if (( $# == 1 )); then echo "${v[$1]}"; else for f in "$@"; do echo "$f: ${v[$f]}"; done; fi ;;
-W|--show)
    shift; fmt='${Package}\t${Version}\n'
    case $1 in --showformat=*) fmt=${1#--showformat=}; shift ;; --showformat) fmt=$2; shift 2 ;; esac
    for f in "${!v[@]}"; do fmt=${fmt//"\${$f}"/${v[$f]}}; done
    printf '%b' "$fmt" ;;
*) exit 2 ;;
esac
"""

    def stub_bin(self, name, text):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        Path(d, name).write_text(text)
        os.chmod(Path(d, name), 0o755)
        return d

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_deb_package_version(self):
        # Rehearsal 2 died here: dpkg-deb -f FILE Package Version prints the
        # field names, so "Package: openssh-client Version: ..." never equals
        # "openssh-client 1:10.3p1-5".
        d = self.stub_bin("dpkg-deb", self.DPKG_DEB)
        pre = f'in_root() {{ "$@"; }}\nPATH={d}:$PATH\n'
        self.assertEqual(self.out(pre + "dpkg-deb -f /x.deb Package Version | paste -sd ' ' -\n"),
                         "Package: openssh-client Version: 1:10.3p1-5\n")
        self.assertEqual(self.out(pre + "deb_package_version /x.deb\n"), "openssh-client 1:10.3p1-5\n")
        self.assertIn('got=$(deb_package_version "${f#"$T"}")', CODE)
        self.assertNotRegex(CODE, r"dpkg-deb -f[^\n]* Package Version")

    def test_apt_sim_installs(self):
        # apt-get -s's lines as apt 3.0 prints them (the image's status,
        # the snapshot's lists), and an upgrade's.
        sim = self.tmpfile("NOTE: This is only a simulation!\n"
                           "Inst openssh-client (1:10.3p1-5 Debian:testing [amd64])\n"
                           "Inst libavahi-core7 (0.8-18 Debian:testing [amd64])\n"
                           "Inst libdaemon0 (0.14-7.1+b4 Debian:testing [amd64])\n"
                           "Inst zlib1g [1:1.3.dfsg-3] (1:1.3.dfsg+really1.3.1-1 Debian:testing [amd64])\n"
                           "Conf openssh-client (1:10.3p1-5 Debian:testing [amd64])\n")
        self.assertEqual(self.out(f"apt_sim_installs {sim}\n"),
                         "openssh-client 1:10.3p1-5\nlibavahi-core7 0.8-18\nlibdaemon0 0.14-7.1+b4\n"
                         "zlib1g 1:1.3.dfsg+really1.3.1-1\n")

    def test_apt_show_size_sha(self):
        rec = "Package: openssh-server\nVersion: 1:10.3p1-5\nSize: {s}\nSHA256: {h}\nDescription: x\n"
        text = rec.format(s=111, h="a" * 64) + "\n" + rec.format(s=222, h="b" * 64) + "\n"
        # Under pipefail, from a producer that writes it all.
        self.assertEqual(self.out("cat | apt_show_size_sha\n", stdin=text), f"111 {'a' * 64}\n")
        self.assertEqual(self.out("printf 'Size: 9\\nSHA256: cc\\n' | apt_show_size_sha\n"), "9 cc\n")
        self.assertEqual(self.out("printf 'Package: x\\n' | apt_show_size_sha\n"), "")

    # grub.cfg as rehearsal 3's image makes it: 10_linux's entries (grubcfg's
    # line), 42_nx_rescue's entry (no overlayroot, root=LABEL=NX_ROOT),
    # 43_intel_xe_mode's submenu (overlayroot, its own root=UUID=).
    R, S = "11111111-1111-4111-8111-111111111111", "44444444-4444-4444-8444-444444444444"
    GRUBCFG = f"""### BEGIN /etc/grub.d/00_header ###
set default="0"
### END /etc/grub.d/00_header ###

### BEGIN /etc/grub.d/10_linux ###
menuentry 'Nitrux' --class nitrux --class os $menuentry_id_option 'gnulinux-simple-x' {{
	cryptomount -u 11111111111141118111111111111111
	linux	/boot/vmlinuz-7.2.6-nitrux root=/dev/mapper/luks-{R}  amd_prefcore=enabled overlayroot=tmpfs:swap=1,recurse=0 quiet cryptdevice=UUID={R}:luks-{R} root=/dev/mapper/luks-{R} splash resume=/dev/mapper/luks-{S}
	initrd	/boot/initrd.img-7.2.6-nitrux
}}
submenu 'Advanced options for Nitrux' $menuentry_id_option 'gnulinux-advanced-x' {{
	menuentry 'Nitrux, with Linux 7.2.6-nitrux' --class nitrux {{
		linux	/boot/vmlinuz-7.2.6-nitrux root=/dev/mapper/luks-{R}  amd_prefcore=enabled overlayroot=tmpfs:swap=1,recurse=0 quiet cryptdevice=UUID={R}:luks-{R} root=/dev/mapper/luks-{R} splash resume=/dev/mapper/luks-{S}
		initrd	/boot/initrd.img-7.2.6-nitrux
	}}
}}
### END /etc/grub.d/10_linux ###

### BEGIN /etc/grub.d/42_nx_rescue ###
menuentry 'Enter Rescue Mode (Restore NUTS Backup)' {{
	search --no-floppy --label --set=root NX_ROOT
	linux /boot/vmlinuz-7.2.6-nitrux root=LABEL=NX_ROOT nx_rescue=1
	initrd /boot/initrd.img-7.2.6-nitrux
}}
### END /etc/grub.d/42_nx_rescue ###

### BEGIN /etc/grub.d/43_intel_xe_mode ###
submenu 'Nitrux [Intel Xe mode]' {{
	menuentry 'Nitrux, Linux 7.2.6-nitrux [Intel Xe mode]' {{
		linux /boot/vmlinuz-7.2.6-nitrux root=UUID=99999999-9999-4999-8999-999999999999 overlayroot=tmpfs:swap=1,recurse=0 quiet splash i915.force_probe=!* xe.force_probe=*
		initrd /boot/initrd.img-7.2.6-nitrux
	}}
}}
### END /etc/grub.d/43_intel_xe_mode ###
"""

    def judge(self, cfg):
        f = self.tmpfile(cfg)
        return self.sh(f"grub_linux_check {f} 7.2.6-nitrux {self.R} luks-{self.R} luks-{self.S}\n")

    def test_grub_linux_check(self):
        rc, out, err = self.judge(self.GRUBCFG)
        self.assertEqual(rc, 0, out + err)
        # Every linux line printed with its section and verdict.
        self.assertEqual(len(re.findall(r"(?m)^    linux \[", out)), 4, out)
        self.assertIn("linux [10_linux] grubcfg ok:", out)
        self.assertIn("linux [42_nx_rescue] rescue ok: linux /boot/vmlinuz-7.2.6-nitrux root=LABEL=NX_ROOT nx_rescue=1", out)
        self.assertIn("linux [43_intel_xe_mode] overlay ok:", out)
        self.assertIn("grub_linux_check \"$cfg\"", CODE)
        self.assertIn("rescue entry (42_nx_rescue)", CODE)

    def test_grub_linux_check_fails(self):
        g = self.GRUBCFG
        xe = "overlayroot=tmpfs:swap=1,recurse=0 quiet splash i915"
        rescue = "linux /boot/vmlinuz-7.2.6-nitrux root=LABEL=NX_ROOT nx_rescue=1\n"
        lin10 = f"root=/dev/mapper/luks-{self.R} splash resume=/dev/mapper/luks-{self.S}\n"
        for why, cfg, want in (
                ("a normal entry without overlayroot", g.replace(xe, "quiet splash i915"),
                 "43_intel_xe_mode] overlay FAIL no overlayroot"),
                ("a 10_linux entry without overlayroot", g.replace("enabled overlayroot=tmpfs:swap=1,recurse=0 quiet", "enabled quiet", 1),
                 "10_linux] grubcfg FAIL no overlayroot"),
                ("no rescue entry", g.replace("\t" + rescue, ""), "0 nx_rescue=1 lines, not 1"),
                ("two rescue entries", g.replace(rescue, rescue + "\t" + rescue), "2 nx_rescue=1 lines, not 1"),
                ("the rescue entry by another root", g.replace("root=LABEL=NX_ROOT nx", "root=/dev/sda2 nx"),
                 "rescue FAIL no root=LABEL=NX_ROOT"),
                ("ro kept on the rescue entry", g.replace("NX_ROOT nx_rescue=1", "NX_ROOT ro nx_rescue=1"), "rescue FAIL ro;"),
                ("ro kept on 10_linux's", g.replace(lin10, lin10.replace(" splash", " ro splash"), 1), "grubcfg FAIL ro;"),
                ("10_linux without resume=", g.replace(f" resume=/dev/mapper/luks-{self.S}", ""), "no resume=/dev/mapper/luks-"),
                ("no 10_linux kernel", g.replace("vmlinuz-7.2.6-nitrux root=/dev/mapper", "vmlinuz-7.1.0 root=/dev/mapper"),
                 "no 10_linux line boots /boot/vmlinuz-7.2.6-nitrux")):
            with self.subTest(why):
                rc, out, err = self.judge(cfg)
                self.assertNotEqual(rc, 0, why)
                self.assertIn(want, out)

    def test_zone(self):
        z = self.tmpfile('<?xml version="1.0"?>\n<zone>\n  <short>Public</short>\n  <service name="dhcpv6-client"/>\n</zone>\n')
        rc, _, _ = self.sh(f"zone_allows_ssh {z}\n")
        self.assertNotEqual(rc, 0)
        z2 = self.tmpfile(self.out(f"zone_add_port22 {z}\n"))
        self.assertIn('<port port="22" protocol="tcp"/>\n</zone>', Path(z2).read_text())
        self.out(f"zone_allows_ssh {z2}\n")
        self.out(f"zone_allows_ssh {self.tmpfile('<zone><service name=\"ssh\"/></zone>')}\n")


class Dnscrypt(Base):
    # Rehearsal 5: avahi-daemon couldn't bind *:5353 beside Nitrux's
    # dnscrypt-proxy on 127.0.0.1:5353 and [::1]:5353.  The files as the
    # image has them (the toml's other lines abridged).
    TOML = ("##############################################\n"
            "#   dnscrypt-proxy configuration for Nitrux   #\n"
            "##############################################\n\n"
            "listen_addresses = ['127.0.0.1:5353', '[::1]:5353']\n"
            "cache = false\n"
            "server_names = [\n  'adguard-dns-doh',\n  'quad9-dnscrypt-ip4-filter-pri'\n]\n\n"
            "# BEGIN AUTO ANONYMIZED DNS\n[anonymized_dns]\nskip_incompatible = true\n# END AUTO ANONYMIZED DNS\n")
    CONF = ("###########################################\n"
            "#   Send DNS queries to dnscrypt-proxy.   #\n"
            "###########################################\n\n"
            "server=127.0.0.1#5353\nserver=::1#5353\nproxy-dnssec\n")
    INIT = ("#!/sbin/openrc-run\n\ndescription=\"DNSCrypt client proxy daemon\"\n"
            "command=\"/usr/sbin/dnscrypt-proxy\"\n"
            "command_args=\"-config /etc/dnscrypt-proxy/nitrux-dnscrypt-proxy.toml -syslog\"\n")

    def root(self, toml=TOML, conf=CONF, init=INIT):
        r = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, r)
        for rel, text, mode in ((pinned("DNSCRYPT_TOML"), toml, 0o644), (pinned("DNSCRYPT_DNSMASQ"), conf, 0o640),
                                ("etc/init.d/dnscrypt-proxy", init, 0o755)):
            if text is None:
                continue
            f = r / rel
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(text)
            os.chmod(f, mode)
        return r

    def files(self, r):
        return [(r / pinned(n)).read_text() if (r / pinned(n)).exists() else None
                for n in ("DNSCRYPT_TOML", "DNSCRYPT_DNSMASQ")]

    def test_moves_both(self):
        port = pinned("DNSCRYPT_PORT")
        self.assertNotEqual(port, "5353")
        r = self.root()
        toml, conf = r / pinned("DNSCRYPT_TOML"), r / pinned("DNSCRYPT_DNSMASQ")
        before = [(os.stat(f).st_ino, os.stat(f).st_mode) for f in (toml, conf)]
        out = self.out(f"dnscrypt_move_port {r}\n")
        self.assertIn(f"port 5353 moved to {port}", out)
        self.assertEqual(self.files(r), [
            self.TOML.replace("listen_addresses = ['127.0.0.1:5353', '[::1]:5353']",
                              f"listen_addresses = ['127.0.0.1:{port}', '[::1]:{port}']"),
            self.CONF.replace("#5353\n", f"#{port}\n")])
        # Rewritten in place: the inode and the mode kept.
        self.assertEqual([(os.stat(f).st_ino, os.stat(f).st_mode) for f in (toml, conf)], before)

    def test_no_dnscrypt_proxy(self):
        r = self.root(toml=None)
        self.assertIn("nothing on port 5353 to move", self.out(f"dnscrypt_move_port {r}\n"))
        self.assertEqual(self.files(r), [None, self.CONF])

    def test_unexpected_files_change_nothing(self):
        port = pinned("DNSCRYPT_PORT")
        cases = {
            "another config": dict(init=self.INIT.replace("nitrux-dnscrypt-proxy.toml", "dnscrypt-proxy.toml")),
            "no init script": dict(init=None),
            "another listen line": dict(toml=self.TOML.replace("'[::1]:5353'", "'[::1]:53'")),
            "listen line twice": dict(toml=self.TOML + "listen_addresses = ['127.0.0.1:5353', '[::1]:5353']\n"),
            "one server": dict(conf=self.CONF.replace("server=::1#5353\n", "")),
            "no drop-in": dict(conf=None),
            "port in use": dict(conf=self.CONF + f"server=127.0.0.2#{port}\n"),
            "5353 elsewhere": dict(toml=self.TOML + "fallback = '127.0.0.1:5353'\n"),
        }
        for why, kw in cases.items():
            with self.subTest(why):
                r = self.root(**kw)
                before = self.files(r)
                rc, out, _ = self.sh(f"dnscrypt_move_port {r}\n")
                self.assertEqual(rc, 1, out)
                self.assertEqual(self.files(r), before)

    def test_in_the_bootstrap(self):
        # After avahi-daemon's service, before undebianize; both files are
        # writes check_writes keeps inside the target.
        i = CODE.index('dnscrypt_move_port "$T" || die')
        self.assertLess(CODE.index('in_root rc-update add avahi-daemon default'), i)
        self.assertLess(i, CODE.index("shellprocess_run 'nx-SP#03rdpkg'"))
        self.assertIn("$DNSCRYPT_TOML $DNSCRYPT_DNSMASQ", quoted("WRITE_FILES"))


class Users(unittest.TestCase):
    def test_fixed_test_password(self):
        # Every BackShot test's password (the user, 2026-12-14), not a
        # random one; in no file of the new system (the disk passphrase may
        # be the same bytes: the leak check would stop the run).
        self.assertEqual(pinned("TESTER_PASSWORD"), "feedbeefdude")
        self.assertIn('printf \'%s:%s\\n\' "$USERNAME" "$TESTER_PASSWORD" | chroot "$T" '
                      "/usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chpasswd -c YESCRYPT", CODE)
        self.assertNotIn("tester-password", TEXT)
        self.assertNotIn("tester-password", quoted("WRITE_FILES"))
        self.assertIn("test ! -e /root/tester-password", QTEXT)
        users = CODE[CODE.index("# --- users"):CODE.index('echo "$HOST" >"$T/etc/hostname"')]
        self.assertNotIn("urandom", users)


class Rehearsal(unittest.TestCase):
    def test_bash_n(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(SCRIPT), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage_and_paths(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: nitrux-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)
        with tempfile.TemporaryDirectory() as t:
            r = subprocess.run([BASH, str(QEMU), "test.img", "/x/n.iso", t], capture_output=True, text=True, timeout=30)
            self.assertIn("take absolute paths", r.stderr)
            self.assertEqual(os.listdir(t), [])

    def test_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)

    def test_boots_and_checks(self):
        for s in ("vm rescue rescue", "vm nitrux drive typed", "vm nitrux-nodrive - typed", "OVMF_CODE_4M.secboot.fd",
                  "-cpu host", "BKO-NITRUX-INSTALL-OK", "UNLOCK=attended", "lowerdir=/media/root-ro", "unverified\n"):
            self.assertIn(s, QTEXT)
        self.assertIn("family=A generator=initramfs-tools", function("want_family_a", QTEXT))

    def test_rehearsal_4_fixes(self):
        # 1. The installer's fstab is the real root's; / has overlayroot's
        # rewrite, checked apart.
        self.assertIn("grep -v '^#' /media/root-ro/etc/fstab", QTEXT)
        self.assertIn("/media/root-ro/ / overlay lowerdir=/media/root-ro/,upperdir=/media/root-rw/overlay/ 0 1", QTEXT)
        self.assertIn("# overlayroot:fs-unsupported", QTEXT)
        self.assertIn("# overlayroot:fs-virtual", QTEXT)
        # 2. rc-status of both on failure; avahi's diagnostic at each boot.
        self.assertIn('check "OpenRC started ssh and avahi-daemon" services_up', QTEXT)
        diag = function("avahi_diag", QTEXT)
        for s in ("id avahi", "ls -ld /run/avahi-daemon /run/dbus", "avahi-daemon --check",
                  "timeout 8 avahi-daemon --no-drop-root --no-chroot --debug", "rc-service avahi-daemon status",
                  "/var/log/rc.log", "/var/log/messages"):
            self.assertIn(s, diag)
        self.assertNotIn("PIPESTATUS", diag)
        # 3. The nodrive boot: adopt's record and files outlived the reboot.
        nodrive = QTEXT[QTEXT.index('echo "== nitrux-nodrive'):]
        self.assertIn('cmp -s "$W/adopt-files-2.txt" "$W/adopt-files-nodrive.txt"', nodrive)
        self.assertIn('grep -qE "$(want_family_a)" "$W/luks-record-nodrive.txt"', nodrive)
        self.assertIn("/media/root-ro/etc/backshot1/luks-unlock", nodrive)

    def test_rehearsal_5_fixes(self):
        # Port 5353 judged at each boot; the diagnostic names its holders.
        self.assertIn("check \"UDP 5353 is avahi-daemon's alone; dnscrypt-proxy's toml and dnsmasq's drop-in say port "
                      "$DNSCRYPT_PORT\" mdns_port_ok", QTEXT)
        ok = function("mdns_port_ok", QTEXT)
        for s in ("ss -Hulpn 'sport = :5353'", "'\"avahi-daemon\"'", "/$DNSCRYPT_TOML /$DNSCRYPT_DNSMASQ"):
            self.assertIn(s, ok)
        diag = function("avahi_diag", QTEXT)
        for s in ('ss -ulpn "sport = :5353"', 'ss -tlpn "sport = :5353"', "/proc/net/udp /proc/net/udp6", ":14E9",
                  'socket:[$i]', "$p/cmdline", 'getent hosts "$h.local"', "rc-service dnscrypt-proxy status"):
            self.assertIn(s, diag)
        # The wrapper reads the bootstrap's own values.
        loader = QTEXT[QTEXT.index("for v in DNSCRYPT_TOML"):]
        loader = loader[:loader.index("done\n") + 5]
        r = subprocess.run([BASH, "-c", f"set -eu\ndie() {{ exit 9; }}\nHERE={SCRIPT.parent}\n{loader}"
                            'echo "$DNSCRYPT_TOML $DNSCRYPT_DNSMASQ $DNSCRYPT_PORT"'],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout.split(), [pinned(n) for n in ("DNSCRYPT_TOML", "DNSCRYPT_DNSMASQ", "DNSCRYPT_PORT")])


if __name__ == "__main__":
    unittest.main()
