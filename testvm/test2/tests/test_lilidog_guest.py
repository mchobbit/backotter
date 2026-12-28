"""make-lilidog.sh, the builder of the private guests lilidog, beardog, waydog,
waydog-noctalia and lilidog-debian (docs/design/lilidog.md): its table of
images, its refusals (a sha256 still PENDING among them), its answers to the
installer after the image's own, lilidog-debian's change and the check boot's
checks on a fake system, and whole builds with stand-ins for QEMU, xorriso and
ssh.  Not run: the installer itself and any guest."""

import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
MAKE = TESTVM / "make-lilidog.sh"
TEXT = MAKE.read_text()
PRESEED = (TESTVM / "lilidog/preseed.cfg").read_text()
BASH = shutil.which("bash")
NAMES = ("lilidog", "lilidog-debian", "beardog", "waydog", "waydog-noctalia")
ISO = "Lilidog-Trixie-26.12.08-amd64.hybrid.iso"
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
KARGS = "console=tty0 console=ttyS0,115200n8"
IMAGE_LATE = "cp sources.list /target/etc/apt"
# The images' own answers, in short.
IMAGE = f"d-i passwd/root-login boolean false\nd-i mirror/http/hostname string deb.debian.org\nd-i preseed/late_command string {IMAGE_LATE}\n"
TOOLS = [c for c in ("timeout", "cpio", "sha256sum", "openssl", "ssh-keygen") if not shutil.which(c)]


def exe(path, text):
    path.write_text(text)
    path.chmod(0o755)


def function(name):
    """A function of make-lilidog.sh, to the first `}` alone on a line (after its heredoc, for a *_script)."""
    end = "^SH\n}\n" if name.endswith("_script") else "^}\n"
    m = re.search(rf"^{name}\(\) {{\n.*?{end}", TEXT, re.M | re.S)
    return m.group(0)


def newc(files):
    """A cpio archive (newc) of FILES, {name: bytes}."""
    out = b""
    for i, (name, data) in enumerate([*files.items(), ("TRAILER!!!", b"")]):
        n = name.encode() + b"\0"
        head = b"070701" + b"".join(b"%08X" % v for v in (i, 0o100644, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(n), 0)) + n
        out += head + b"\0" * (-len(head) % 4) + data + b"\0" * (-len(data) % 4)
    return out


def unnewc(data):
    """The files of newc archives one after the other: a later one wins, as in the kernel."""
    files, p = {}, 0
    while (p := data.find(b"070701", p)) >= 0:
        size, n = int(data[p + 54:p + 62], 16), int(data[p + 94:p + 102], 16)
        name, start = data[p + 110:p + 109 + n].decode(), (p + 110 + n + 3) & ~3
        files[name] = data[start:start + size]
        p = start + size
    return files


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="lilidog-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def bash(self, script, path=None):
        r = subprocess.run([BASH, "-s"], input=script, capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.bin}:{path or '/usr/bin:/bin:/usr/sbin:/sbin'}", "LC_ALL": "C", "HOME": str(self.t)})
        return r.returncode, r.stdout, r.stderr


class Table(Base):
    def row(self, name):
        rc, out, err = self.bash(function("edition") + f"edition {name}\n")
        self.assertEqual(rc, 0, err)
        return out.split(maxsplit=6)

    def test_editions(self):
        sizes = {"Lilidog-Trixie": 2174648320, "Beardog-Trixie": 1884717056, "Waydog-Trixie": 1942355968, "Waydog-Trixie-Noctalia": 1962934272}
        rows = {n: self.row(n) for n in NAMES}
        for name, (iso, size, sum_, host, _, _, _) in rows.items():
            self.assertEqual(int(size), sizes[iso.partition("-26.12.08-amd64.hybrid.iso")[0]], name)
            self.assertRegex(sum_, r"^(PENDING|[0-9a-f]{64})$")
            self.assertRegex(host, r"^[a-z]+$")
        self.assertEqual(len({r[3] for r in rows.values()}), len(NAMES))
        # The IDs, capitals and all, as the images say (docs/design/lilidog.md).
        self.assertEqual({n: (r[4], r[5], r[6].strip()) for n, r in rows.items()}, {
            "lilidog": ("Lilidog", "lilidog", "Lilidog GNU/Linux"), "lilidog-debian": ("debian", "lilidog", "Debian GNU/Linux"),
            "beardog": ("Beardog", "beardog", "Beardog GNU/Linux"), "waydog": ("waydog", "waydog", "Waydog GNU/Linux"),
            "waydog-noctalia": ("waydog", "waydog", "Waydog Noctalia GNU/Linux")})
        self.assertEqual(self.bash(function("edition") + "edition lilidog13\n")[0], 1)

    def test_not_registered(self):
        ignored = json.loads((TESTVM / "test2/classes.json").read_text())["policy"]["unmapped_ignore"]
        self.assertIn("testvm/make-lilidog.sh", ignored)
        self.assertIn("testvm/lilidog/**", ignored)


class Preseed(unittest.TestCase):
    def test_answers(self):
        logical = [x for x in PRESEED.replace("\\\n", " ").splitlines() if x and not x.startswith("#")]
        for line in logical:
            self.assertRegex(line, r"^(d-i|popularity-contest) [\w./-]+ (string|boolean|select|password|note)( \S.*)?$")
        answers = {x.split()[1]: x.split(None, 3)[3] if len(x.split()) > 3 else "" for x in logical}
        self.assertEqual(len(answers), len(logical), "a question answered twice")
        self.assertEqual(set(re.findall(r"@\w+@", PRESEED)), {"@HOSTNAME@", "@PASSWORD_HASH@", "@PASSPHRASE@", "@IMAGE_LATE@"})
        self.assertEqual((answers["partman-auto/method"], answers["partman-auto/choose_recipe"]), ("crypto", "atomic"))
        self.assertEqual(answers["partman-auto-crypto/erase_disks"], "false")
        # GRUB, the label, the volume group and its size are left to the installer.
        for word in ("grub", "label", "guided_size", "vg_name", "expert_recipe", "upgrade"):
            self.assertEqual([q for q in answers if word in q and q != "partman-partitioning/confirm_write_new_label"], [], word)


class Scripts(Base):
    def debian_id(self, truename="/usr/lib/os-release.debian", ids=("Lilidog", "debian")):
        t = self.t / "root"
        shutil.rmtree(t, True)
        t.mkdir()
        f = t / "os-release"
        f.write_text(f"ID={ids[0]}\n")
        Path(f"{f}.debian").write_text(f"ID={ids[1]}\n")
        (t / "true").write_text(truename.replace("/usr/lib", str(t)))
        exe(self.bin / "dpkg-divert", f"#!/bin/sh\ncase $1 in --truename) cat {t}/true ;; --remove) [ \"$2 $3\" = '--rename {f}' ] && mv {f}.debian {f} && echo {f} >{t}/true ;; esac\n")
        exe(self.bin / "update-grub", f"#!/bin/sh\ncp {f} {t}/grub\n")
        rc, s, err = self.bash(function("debian_id_script") + "debian_id_script\n")
        self.assertEqual(rc, 0, err)
        rc, out, err = self.bash(s.replace("/usr/lib/os-release", str(f)).replace("/etc/os-release", str(f)))
        return rc, out + err, t

    def test_debian_id(self):
        rc, out, t = self.debian_id()
        self.assertEqual((rc, (t / "grub").read_text(), (t / "os-release.debian").exists()), (0, "ID=debian\n", False), out)
        rc, out, t = self.debian_id(truename="/usr/lib/os-release")
        self.assertEqual((rc, "isn't diverted" in out, (t / "os-release").read_text()), (1, True, "ID=Lilidog\n"), out)
        rc, out, t = self.debian_id(ids=("Lilidog", "Lilidog"))
        self.assertEqual((rc, "doesn't say debian" in out), (1, True), out)

    def check_boot(self, **change):
        """The check boot's script on a fake system with CHANGE: its exit status and its lines."""
        g = {"id": "Lilidog", "chain": "lvm\\ncrypt\\npart\\ndisk", "fs": "ext4", "boot": "ext4", "version": 2, "current": "0002", "order": "0002,0000",
             "crypttab": f"# <target name>\nvda3_crypt UUID={UUID} none luks,discard,x-initrd.attach\n", "host": "lilitest", "kargs": KARGS, "state": "running",
             "esp": ["BOOT/BOOTX64.EFI", "lilidog/grubx64.efi", "lilidog/shimx64.efi"], "path": "HD(1,GPT,5,0x800)/\\\\EFI\\\\lilidog\\\\shimx64.efi",
             "ssh": 0, "tester": "$6$a$b", "divert": "", "plymouth": "un "}
        g.update(change)
        t = self.t / "guest"
        shutil.rmtree(t, True)
        t.mkdir()
        (t / "os-release").write_text(f'NAME="Lilidog GNU/Linux"\nVERSION_ID="13"\nID="{g["id"]}"\n')
        (t / "crypttab").write_text(g["crypttab"])
        (t / "cmdline").write_text(f"BOOT_IMAGE=/vmlinuz root=/dev/mapper/lilitest--vg-root ro {g['kargs']} quiet\n")
        esp = " ".join(f"/boot/efi/EFI/{f}" for f in g["esp"])
        for name, text in {
                "findmnt": f"case \"$2 $3\" in 'SOURCE /') echo /dev/mapper/lilitest--vg-root ;; 'FSTYPE /') echo {g['fs']} ;; 'FSTYPE /boot') echo {g['boot']} ;; esac",
                "lsblk": f"case $2 in PATH,TYPE) printf '/dev/mapper/r lvm\\n/dev/vda3 part\\n/dev/vda disk\\n' ;; TYPE) printf '{g['chain']}\\n' ;; esac",
                "cryptsetup": f"case \"$1 $2\" in 'luksUUID /dev/vda3') echo {UUID} ;; 'luksDump /dev/vda3') printf 'Version:       \\t{g['version']}\\n' ;; esac",
                "systemctl": f"case $1 in is-system-running) echo {g['state']} ;; is-enabled) exit {g['ssh']} ;; esac",
                "efibootmgr": f"printf 'BootCurrent: {g['current']}\\nBootOrder: {g['order']}\\nBoot0000* UiApp\\tFvVol(x)\\nBoot0002* lilidog\\t{g['path']}\\n'",
                "find": f"printf '%s\\n' {esp}", "hostname": f"echo {g['host']}",
                "getent": f"case $2 in root) echo 'root:$6$a$b:2::' ;; tester) echo 'tester:{g['tester']}:2::' ;; esac",
                "dpkg-divert": f"echo '{g['divert']}'", "dpkg-query": f"[ \"$2\" != -f ] || [ \"$4\" != plymouth ] || echo '{g['plymouth']}'",
                **{c: ":" for c in ("sfdisk", "swapon", "vgs", "lvs", "df")}}.items():
            exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        rc, s, err = self.bash(f"host=lilitest id=Lilidog osname='Lilidog GNU/Linux' dir=lilidog KARGS='{KARGS}'\n{function('check_script')}check_script\n")
        self.assertEqual(rc, 0, err)
        for f in ("os-release", "crypttab", "cmdline"):
            s = re.sub(rf"/(etc|proc)/{f}\b", str(t / f), s)
        rc, out, err = self.bash(s)
        self.assertEqual(err, "")
        return rc, out.partition("== checks\n")[2].splitlines()

    def test_check_boot(self):
        rc, lines = self.check_boot()
        self.assertEqual((rc, [x for x in lines if not x.startswith("ok    ")], len(lines)), (0, [], 17))

    def test_check_boot_one_by_one(self):
        crypttab = f"vda3_crypt UUID={UUID} none luks,discard,x-initrd.attach\n"
        for level, what, change in (
                ("FAIL", "os-release", {"id": "debian"}), ("FAIL", "os-release", {"id": "lilidog"}), ("FAIL", "host name", {"host": "debian"}),
                ("FAIL", "/ is ext4", {"fs": "btrfs"}), ("FAIL", "/ is ext4", {"chain": "crypt\\npart\\ndisk"}), ("FAIL", "/ is ext4", {"version": 1}),
                ("FAIL", "crypttab: one line", {"crypttab": crypttab.replace("none", "/key")}), ("FAIL", "crypttab: one line", {"crypttab": crypttab.replace("0f1e", "ffff")}),
                ("FAIL", "the firmware booted", {"order": "0000,0002"}), ("FAIL", "the serial console", {"kargs": "console=tty0"}),
                ("FAIL", "sshd is enabled", {"ssh": 1}), ("FAIL", "sshd is enabled", {"tester": "$6$a$c"}),
                ("NOTE", "the ESP has EFI/lilidog", {"esp": ["BOOT/BOOTX64.EFI", "lilidog/grubx64.efi"]}),
                ("NOTE", "the ESP has no EFI/debian", {"esp": ["BOOT/BOOTX64.EFI", "debian/grubx64.efi", "lilidog/grubx64.efi", "lilidog/shimx64.efi"]}),
                ("NOTE", "the ESP has the fallback", {"esp": ["lilidog/grubx64.efi", "lilidog/shimx64.efi"]}),
                ("NOTE", "the NVRAM entry", {"path": "HD(1,GPT,5,0x800)/\\\\EFI\\\\debian\\\\shimx64.efi"}), ("NOTE", "/boot is", {"boot": ""}),
                ("NOTE", "crypttab's options", {"crypttab": crypttab.replace(",x-initrd.attach", "")}),
                ("NOTE", "update-initramfs", {"divert": "diversion of /usr/sbin/update-initramfs to x by live-tools"}),
                ("NOTE", "no Plymouth", {"plymouth": "ii "}), ("NOTE", "the boot finished", {"state": "degraded"})):
            with self.subTest(change=change):
                rc, lines = self.check_boot(**change)
                bad = [x for x in lines if not x.startswith("ok    ")]
                self.assertEqual((rc, len(bad), bad[0][:4]), (int(level == "FAIL"), 1, level), bad)
                self.assertTrue(bad[0][6:].removeprefix("not so: ").startswith(what), bad)


class Build(Base):
    # vm-run: the install (its initrd kept for the test), then the guest's boots,
    # whose console asks as cryptroot does.
    VM_RUN = r"""#!/usr/bin/env python3
import os, shutil, sys, time
t, mode, a = os.environ["T"], os.environ["MODE"], sys.argv[1:]
with open(t + "/vm-run.args", "a") as f:
    print(*a, file=f)
if "--cdrom" in a:
    shutil.copy(a[a.index("-initrd") + 1], t + "/initrd.gz")
    open(a[a.index("--uefi-vars") + 1], "w").write("vars")
    open(a[a.index("--serial-log") + 1], "w").write("d-i\n" + {"late": "BKO-LATE-FAILED 100"}.get(mode, "\r\nBKO-LATE-OK\r") + "\n")
    sys.exit(mode == "install")
os.path.exists(t + "/off") and os.unlink(t + "/off")
os.write(1, b"\nPlease unlock disk vda3_crypt: ")
got = b""
while not got.endswith(b"\r"):
    got += os.read(0, 1)
assert got[:-1] == open("console-passphrase", "rb").read(), got
if mode == "leak":
    os.write(1, got)
os.write(1, b"\nlilitest login: ")
open(t + "/up", "w").close()
end = time.time() + 60
while not os.path.exists(t + "/off") and time.time() < end:
    time.sleep(0.05)
"""
    SSH = r"""#!/bin/sh
for a; do cmd=$a; done
[ -e "$T/up" ] || exit 255
case $cmd in
true) ;;
"bash -s") cat >>"$T/scripts"; echo "ok    all"; [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"sync; systemctl poweroff") rm "$T/up"; : >"$T/off" ;;
*) exit 9 ;;
esac
"""
    XORRISO = r"""#!/usr/bin/env python3
import os, shutil, sys
a = sys.argv[1:]
for i, w in enumerate(a):
    if w == "-extract":
        shutil.copy(os.environ["T"] + "/" + os.path.basename(a[i + 1]) + ".image", a[i + 2])
"""

    def tree(self, name, sum_=None, size=1):
        """A copy of the builder in a testvm of stand-ins, its Lilidog image one of SIZE bytes with the sum SUM_."""
        t = self.t / f"build-{name}-{len(list(self.t.iterdir()))}"
        tv, fakes = t / "testvm", t / "bin"
        for d in (tv / "lilidog", fakes, t / "tmp"):
            d.mkdir(parents=True)
        lili = re.compile(r'(hybrid\.iso) 2174648320" lili_sum=\w+')
        self.assertEqual(len(lili.findall(TEXT)), 1)
        exe(tv / "make-lilidog.sh", lili.sub(rf'\1 {size}" lili_sum={sum_ or hashlib.sha256(b"x").hexdigest()}', TEXT))
        for f in ("preseed.cfg", "late.sh"):
            shutil.copy(TESTVM / "lilidog" / f, tv / "lilidog" / f)
        boot = (TESTVM / "console-boot.py").read_text()     # the real one, its waits scaled down
        for const, short in (("GUARD_S", "1"), ("SETTLE_S", "0.2")):
            boot, n = re.subn(rf"(?m)^{const} = \d+", f"{const} = {short}", boot)
            self.assertEqual(n, 1, const)
        exe(tv / "console-boot.py", boot)
        exe(tv / "vm-run", self.VM_RUN)
        exe(fakes / "ssh", self.SSH)
        exe(fakes / "xorriso", self.XORRISO)
        exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n[ \"$1\" != create ] || echo disk >\"$5\"\n")
        exe(fakes / "qemu-system-x86_64", "#!/bin/sh\n")
        if not shutil.which("setsid"):
            exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        (t / "vmlinuz.image").write_text("k")
        (t / "initrd.gz.image").write_bytes(gzip.compress(newc({"init": b"#!/bin/sh\n", "preseed.cfg": IMAGE.encode()})))
        (t / ISO).write_text("x")
        return t

    def make(self, t, name, mode="good", iso=ISO, wdir=None):
        r = subprocess.run([BASH, str(t / "testvm/make-lilidog.sh"), name, str(t / iso), str(wdir or t / "vms" / name)], capture_output=True, text=True, timeout=120,
                           env={**os.environ, "PATH": f"{t}/bin{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(t / "tmp"), "T": str(t), "MODE": mode})
        self.assertEqual(list((t / "tmp").iterdir()), [], "the scratch is left")
        return r.returncode, r.stdout + r.stderr

    @unittest.skipIf(TOOLS, f"no {' '.join(TOOLS)} here")
    def test_a_build(self):
        t = self.tree("lilidog")
        rc, out = self.make(t, "lilidog")
        self.assertEqual(rc, 0, out)
        self.assertNotIn("NOTE", out)
        w = t / "vms/lilidog"
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            "check-boot-serial.log", "check-boot.txt", "console-passphrase", "id_ed25519", "id_ed25519.pub", "image-preseed.cfg", "install-serial.log",
            "lilidog.qcow2", "root-password", "uefi-vars.fd", "vm-run-options"])
        for f in ("console-passphrase", "id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        options = "--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLILITEST --memory 4096"
        self.assertEqual((w / "vm-run-options").read_text(), options + "\n")
        install, check = (t / "vm-run.args").read_text().splitlines()
        self.assertTrue(install.startswith(options.replace("guest-vars", "uefi-vars")), install)
        self.assertIn(f" --- quiet {KARGS} -no-reboot", install)
        self.assertEqual(check, f"{options} --snapshot lilidog.qcow2")
        self.assertEqual((t / "qemu-img.args").read_text(), "create -q -f qcow2 lilidog.qcow2 32G\nsnapshot -c fresh-install lilidog.qcow2\n")
        # The initrd: the image's files, and over them ours; its answers first, then ours.
        files = {n: d.decode() for n, d in unnewc(gzip.decompress((t / "initrd.gz").read_bytes())).items()}
        self.assertEqual(sorted(files), ["TRAILER!!!", "bko-authorized_keys", "bko-late.sh", "init", "preseed.cfg"])
        answers, key = files["preseed.cfg"], (w / "console-passphrase").read_text()
        self.assertTrue(answers.startswith(IMAGE), answers[:200])
        self.assertIn(f"\nd-i partman-crypto/passphrase password {key}\nd-i partman-crypto/passphrase-again password {key}\n", answers)
        self.assertIn("\nd-i netcfg/hostname string lilitest\n", answers)
        self.assertTrue(re.findall(r"^d-i preseed/late_command .*", answers, re.M)[-1].endswith(f" string {IMAGE_LATE}; sh /bko-late.sh"))
        hash_ = re.search(r"^d-i passwd/user-password-crypted password (\$6\$\S+)$", answers, re.M)[1]
        self.assertIn(f"\nPASSWORD_HASH='{hash_}'\n", files["bko-late.sh"])
        self.assertEqual(subprocess.run(["sh", "-n"], input=files["bko-late.sh"], text=True).returncode, 0)
        self.assertIsNone(re.search(r"@[A-Z_]+@", answers + files["bko-late.sh"]))
        self.assertNotIn(key, out)
        # A built guest is never overwritten.
        rc, out = self.make(t, "lilidog")
        self.assertEqual((rc, "already exists; move" in out, (w / "console-passphrase").read_text()), (1, True, key), out)

    @unittest.skipIf(TOOLS, f"no {' '.join(TOOLS)} here")
    def test_lilidog_debian(self):
        t = self.tree("debian")
        rc, out = self.make(t, "lilidog-debian")
        self.assertEqual(rc, 0, out)
        _, change, check = (t / "vm-run.args").read_text().splitlines()
        self.assertEqual((change.count("--snapshot"), check.count("--snapshot")), (0, 1))
        scripts = (t / "scripts").read_text()
        self.assertLess(scripts.index("dpkg-divert --remove"), scripts.index("HOST=lilidebtest ID=debian OSNAME=Debian\\ GNU/Linux DIR=lilidog"))

    @unittest.skipIf(TOOLS, f"no {' '.join(TOOLS)} here")
    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed or timed out"), ("late", "no BKO-LATE-OK"), ("check", "FAIL  one"),
                          ("leak", "the passphrase is in ./check-boot-serial.log")):
            with self.subTest(mode=mode):
                t = self.tree(mode)
                rc, out = self.make(t, "lilidog", mode)
                self.assertEqual((rc, why in out), (1, True), out)
                self.assertNotIn("snapshot -c", (t / "qemu-img.args").read_text())
                kept = [p for p in (t / "vms/lilidog").iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                self.assertTrue((kept[0] / "install-vm-run.log").exists())

    def test_refusals(self):
        self.assertTrue(os.access(MAKE, os.X_OK))
        t = self.tree("refusals", sum_="PENDING")
        shutil.copy(t / ISO, t / "other.iso")
        for name, iso, wdir, why in (("lilidog", ISO, None, "sha256 isn't in edition() yet (PENDING)"), ("lilidog-debian", ISO, None, "PENDING"),
                                     ("lilidog13", ISO, None, "NAME is lilidog,"), ("lilidog", "none.iso", None, "no such ISO"),
                                     ("lilidog", "other.iso", None, f"ISO is {ISO}, not other.iso"), ("beardog", ISO, None, "beardog's ISO is Beardog-"),
                                     ("lilidog", ISO, t / "vms/x", "WORK_DIR's last part must be lilidog")):
            with self.subTest(name=name, iso=iso):
                rc, out = self.make(t, name, iso=iso, wdir=wdir)
                self.assertEqual((rc, why in out), (1, True), out)
        rc, out = self.make(self.tree("size", size=2), "lilidog")
        self.assertEqual((rc, "has 1 bytes, not 2" in out), (1, True), out)
        if not TOOLS:
            rc, out = self.make(self.tree("sum", sum_="0" * 64), "lilidog")
            self.assertEqual((rc, "sha256 isn't 000" in out), (1, True), out)
        self.assertFalse((t / "vms").exists(), "a refusal leaves nothing")
        r = subprocess.run([BASH, str(MAKE), "lilidog"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr.startswith("make-lilidog: usage:")), (1, True))

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(MAKE), str(TESTVM / "lilidog/late.sh")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout)


if __name__ == "__main__":
    unittest.main()
