"""Tiny Hat's guest tools (docs/design/tinyhat.md, TH4): pkgset.sh's and fingerprint.py's tinyhat
kind, K-tinyhat with check-image.sh's and check-after.sh's blocks, vm-update's refusal by name,
tinyhat-update --check on a saved answer, compare.py's Tiny Hat tree and mkfs, and vm-mount's and
vm-chroot's syntax.  No VM, no ssh, no network and no host: TINYHAT (p2) is a directory here, its
read-only mount a symlink made by a stub mount."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))

import test_guest_judge as TJ  # noqa: E402
import test_vm_update as TV  # noqa: E402

J, VU, FP, TESTVM = TJ.J, TV.VU, TV.FP, TV.TESTVM
KVER = "7.3.5-tinyhat64"
SFS_SHA = "46d84773b73a50c84688c925e226a1f515ced51050b9f3b7a05d133b9eb85e80"
OSREL = 'NAME="Tiny Hat"\nID=tinyhat\nID_LIKE=arch\nVERSION="1.0.8"\nVERSION_ID=1.0.8\nBUILD_ID=rolling\n'


def load_module(name, path, argv=None):
    import importlib.machinery
    import importlib.util
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    m = importlib.util.module_from_spec(spec)
    with mock.patch.object(sys, "argv", argv or [path.name]):
        loader.exec_module(m)
    return m


def bzimage(version=KVER, header=True):
    """A kernel file with a bzImage setup header: "HdrS" at 0x202, the version string's offset
    (from 0x200) at 0x20e."""
    b = bytearray(1024)
    if header:
        b[0x202:0x206] = b"HdrS"
        b[0x20e:0x210] = (0x100).to_bytes(2, "little")
        s = f"{version} (tinyhat@tinyhat) #1 SMP PREEMPT @1795256159".encode() + b"\0"
        b[0x300:0x300 + len(s)] = s
    return bytes(b)


class Tmp(unittest.TestCase):
    """A fake guest: p2's tree in p2/, the root's files in root/, stubs first on PATH (unshare
    runs its command, mount links the mount point to p2/, umount undoes it)."""

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="t2-tinyhat-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.stub("unshare", '[ "$1" = -m ] && shift; exec "$@"')
        self.stub("mount", '[ "$3" = /dev/vda2 ] || exit 32; rmdir "$4" && ln -s "$P2" "$4"')
        self.stub("umount", 'rm "$1" && mkdir "$1"')

    def put(self, rel, data=""):
        p = self.tmp / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, bytes):
            p.write_bytes(data)
        else:
            p.write_text(data)
        return p

    def stub(self, name, body):
        d = self.tmp / "bin"
        d.mkdir(exist_ok=True)
        p = d / name
        p.write_text("#!/bin/sh\n" + body + "\n")
        p.chmod(0o755)

    def guest(self, kernel=KVER, header=True, initrd=True, modules=(KVER,), sfs=b"hsqs squashfs", bootdev="/dev/vda2"):
        self.put("p2/boot/vmlinuz", bzimage(kernel, header))
        if initrd:
            self.put("p2/boot/initramfs.img", "initramfs")
        if sfs is not None:
            self.put("p2/tinyhat/root.sfs", sfs)
        for m in modules:
            self.put(f"root/usr/lib/modules/{m}/modules.dep")
        self.put("root/etc/os-release", OSREL)
        self.put("root/run/tinyhat/bootdev", bootdev + "\n")

    def paths(self, text):
        root = self.tmp / "root"
        for p in ("/etc/os-release", "/run/tinyhat/bootdev", "/usr/lib/modules"):
            text = text.replace(p, f"{root}{p}")
        return text

    def sh(self, code):
        env = dict(os.environ, PATH=f"{self.tmp}/bin:{os.environ['PATH']}", P2=str(self.tmp / "p2"))
        return subprocess.run(["sh", "-c", code], capture_output=True, text=True, env=env)

    def block(self, script, start, end):
        """The block of check-image.sh or check-after.sh from START up to END, as an if ... fi of
        its own, its paths moved into the fake root."""
        text = (TESTVM / "test2/guest" / script).read_text()
        b = text[text.index(start):]
        b = b[:b.index(end, len(start))]
        code = f"has_rule() {{ return 0; }}\nr={KVER}\n" + self.paths(b.lstrip().removeprefix("el")) + "\nfi\n"
        r = self.sh(code)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()


class TestPkgset(Tmp):
    def listing(self, **kw):
        self.guest(**kw)
        self.stub("uname", "echo Linux")
        self.stub("pacman", "echo 'linux-tinyhat 7.3.5-2'; echo 'xfsprogs 7.2.1-1'; echo 'e2fsprogs 1.47.4-1'; echo 'tree 2.3.2-1'")
        t = (TESTVM / "update/pkgset.sh").read_text()
        t = re.sub(r"^PATH=.*$", "", t, count=1, flags=re.M)
        # (the fake bootdev is no block device here: the stub mount takes /dev/vda2 alone)
        self.assertEqual(t.count('[ -b "$dev" ]'), 1)
        t = t.replace('[ -b "$dev" ]', '[ "$dev" = /dev/vda2 ]')
        return self.sh(self.paths(t)).stdout

    def test_listing(self):
        import hashlib
        out = self.listing()
        sha = hashlib.sha256(b"hsqs squashfs").hexdigest()
        self.assertEqual(out.splitlines(), [
            "base pm tinyhat", "pkg linux-tinyhat 7.3.5-2", "pkg xfsprogs 7.2.1-1", "pkg e2fsprogs 1.47.4-1", "pkg tree 2.3.2-1",
            "base tinyhat-version 1.0.8", f"base tinyhat-sfs {sha}", f"base tinyhat-kernel {KVER}"])
        self.assertIsNotNone(VU.listing_lines(out))

    def test_before_pacman(self):
        p = (TESTVM / "update/pkgset.sh").read_text()
        self.assertLess(p.index('echo "base pm tinyhat"'), p.index('echo "base pm pacman"'))

    def test_not_whole(self):
        last = lambda **kw: self.listing(**kw).splitlines()[-1]
        self.assertRegex(last(bootdev=""), r"^unknown no TINYHAT device in \S*/run/tinyhat/bootdev$")
        shutil.rmtree(self.tmp / "p2")
        self.assertEqual(last(sfs=None), "unknown no SHA-256 of TINYHAT's tinyhat/root.sfs")
        shutil.rmtree(self.tmp / "p2")
        self.assertEqual(last(header=False), "unknown no kernel version in TINYHAT's boot/vmlinuz")
        self.stub("mount", "exit 32")
        self.assertEqual(last(), "unknown TINYHAT (/dev/vda2) can't be read")
        self.stub("pacman", "exit 1")
        self.stub("uname", "echo Linux")
        t = re.sub(r"^PATH=.*$", "", (TESTVM / "update/pkgset.sh").read_text(), count=1, flags=re.M)
        self.assertEqual(self.sh(self.paths(t)).stdout.splitlines()[-1], "unknown pacman -Q failed")


class TestFingerprint(unittest.TestCase):
    DUMP = {"os": {"kernel_release": KVER}, "storage": {}}
    LISTING = ("base pm tinyhat\npkg linux-tinyhat 7.3.5-2\npkg xfsprogs 7.2.1-1\npkg e2fsprogs 1.47.4-1\npkg acl 2.4.0-1\n"
               f"pkg tree 2.3.2-1\nbase tinyhat-version 1.0.8\nbase tinyhat-sfs {SFS_SHA}\nbase tinyhat-kernel {KVER}\n")

    def facts(self, listing=None):
        return FP.read_facts(self.DUMP, FP.parse_pkgset(self.LISTING if listing is None else listing))

    def test_facts(self):
        f = self.facts()
        self.assertEqual(f["os_kind"], "tinyhat")
        self.assertEqual((f["kernel"], f["kernel_line"]), (KVER, "7.3"))
        self.assertEqual({k: v for k, v in f["boot"].items() if k != "tinyhat-pacman"},
                         {"tinyhat-version": "1.0.8", "tinyhat-sfs": SFS_SHA, "tinyhat-kernel": KVER})
        self.assertEqual(f["storage"], {"xfsprogs": "7.2.1-1", "e2fsprogs": "1.47.4-1"})
        self.assertEqual(f["fixture"], {"xfsprogs": "7.2.1-1", "e2fsprogs": "1.47.4-1", "acl": "2.4.0-1"})
        self.assertIn("tinyhat", FP.LINUX_KINDS)

    def test_each_moves_holt(self):
        holt = lambda f: FP.holt_digest(dict(f, layout="x"))
        base = holt(self.facts())
        for old, new in (("1.0.8", "1.0.9"), (SFS_SHA, "0" * 64), ("tree 2.3.2-1", "tree 2.3.3-1"),
                         (f"tinyhat-kernel {KVER}", "tinyhat-kernel 7.3.6-tinyhat64")):
            self.assertNotEqual(holt(self.facts(self.LISTING.replace(old, new))), base, old)

    def test_each_is_needed(self):
        for k in ("version", "sfs", "kernel"):
            listing = "".join(l + "\n" for l in self.LISTING.splitlines() if not l.startswith(f"base tinyhat-{k} "))
            with self.assertRaises(FP.NoFingerprint):
                self.facts(listing)

    def test_build(self):
        rec = FP.build(self.DUMP, self.LISTING, TV.JUDGE)
        self.assertEqual(rec["facts"]["os_kind"], "tinyhat")
        self.assertEqual(len(rec["holt"]["digest"]), 64)


class TestJudge(Tmp):
    def img(self, listing):
        c = TJ.checks(kernel="K-tinyhat")
        return J.judge_image(TJ.sec(("cmd kernels", listing)), c, TJ.POLICY, 1)["image:kernels"]

    def test_image(self):
        ok = self.img(f"kernel {KVER}")
        self.assertEqual((ok.v, ok.why), ("PASS", f"1 kernel ({KVER})"))
        self.assertEqual(self.img(f"kernel {KVER} no-initrd no-modules").lines, [J.TINYHAT_NO_INITRD, J.TINYHAT_NO_MODULES])
        self.assertEqual(self.img(f"kernel {KVER} no-modules").lines, [J.TINYHAT_NO_MODULES])
        self.assertEqual(self.img("kernel none").lines, [J.TINYHAT_UNREAD])
        self.assertEqual(self.img(f"kernel {KVER}\nkernel {KVER}").lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.img("").v, "FAIL")
        self.assertNotIn("K-tinyhat", J.KERNELS_MAX)           # (one kernel by its own rule)

    def after(self, body):
        return J.newest_kernel_lines(body.splitlines(), "K-tinyhat")

    def test_after(self):
        body = f"running {KVER}\nboot {KVER}\ninstalled {KVER}"
        self.assertEqual(self.after(body), [])
        self.assertEqual(self.after(body.replace(f"boot {KVER}", "boot 7.3.6-tinyhat64")), [J.TINYHAT_NOT_BOOT])
        self.assertEqual(self.after(body.replace(f"installed {KVER}", "installed 7.3.4-tinyhat64")), [J.NO_MODULES])
        self.assertEqual(self.after(body.replace(f"boot {KVER}", "boot none")), [f"kernel unverified: {J.TINYHAT_UNREAD}"])
        self.assertEqual(self.after(f"boot {KVER}"), ["kernel unverified: no running kernel listed"])
        c = TJ.checks(kernel="K-tinyhat")
        self.assertEqual(J.after_lines(TJ.sec(("cmd kernel", body)), c)["after:newest-kernel"], [])
        self.assertIn("kernels", J.required_image(c))
        self.assertIn("kernel", J.required_after(c))

    IMAGE = ("    if has_rule K-tinyhat; then", "\n    fi\n")
    AFTER = ("    elif has_rule K-tinyhat; then", "\n    elif ")

    def test_check_image_block(self):
        self.guest()
        out = self.block("check-image.sh", *self.IMAGE)
        self.assertEqual(out, [f"kernel {KVER}"])
        self.assertEqual(self.img("\n".join(out)).v, "PASS")

    def test_check_image_block_marks(self):
        self.guest(initrd=False, modules=("7.3.4-tinyhat64",))
        self.assertEqual(self.block("check-image.sh", *self.IMAGE), [f"kernel {KVER} no-initrd no-modules"])

    def test_check_image_block_unreadable(self):
        self.guest(header=False)
        self.assertEqual(self.block("check-image.sh", *self.IMAGE), ["kernel none"])
        self.stub("mount", "exit 32")
        self.assertEqual(self.block("check-image.sh", *self.IMAGE), ["kernel none"])

    def test_check_after_block(self):
        self.guest(modules=(KVER, "7.3.4-tinyhat64"))
        out = self.block("check-after.sh", *self.AFTER)
        self.assertEqual(out[:2], [f"running {KVER}", f"boot {KVER}"])
        self.assertEqual(sorted(out[2:]), [f"installed 7.3.4-tinyhat64", f"installed {KVER}"])
        self.assertEqual(self.after("\n".join(out)), [])
        self.stub("mount", "exit 32")
        self.assertIn("boot none", self.block("check-after.sh", *self.AFTER))

    def test_the_guest_scripts_parse(self):
        for f in ("check-image.sh", "check-after.sh"):
            r = subprocess.run(["sh", "-n", str(TESTVM / "test2/guest" / f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


class TestUpdate(unittest.TestCase):
    """tinyhat-update --check on saved answers: never the network here."""

    RELEASE = {"tag_name": "v1.0.9", "name": "v1.0.9", "draft": False, "prerelease": False,
               "published_at": "2026-12-07T00:45:07Z",
               "assets": [{"name": "SHA256SUMS", "size": 1500},
                          {"name": "tinyhat-x86_64-1.0.9.img.gz", "size": 741655686},
                          {"name": "tinyhat-x86_64_v3-1.0.9.img.gz", "size": 742757337},
                          {"name": "tinyhat-i686-1.0.9.img.gz", "size": 600000000},
                          {"name": "tinyhat-x86_64-1.0.9.iso", "size": 700000000}]}

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="t2-tinyhat-update-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.U = load_module("tinyhat_update_under_test", TESTVM / "tinyhat-update")

    def answer(self, **kw):
        p = self.tmp / "latest.json"
        p.write_text(json.dumps(dict(self.RELEASE, **kw)))
        return str(p)

    def run_check(self, *args):
        r = subprocess.run([sys.executable, "-B", str(TESTVM / "tinyhat-update"), "--check", *args],
                           capture_output=True, text=True)
        return r.returncode, r.stdout, r.stderr

    def test_the_pin(self):
        version, imgs = self.U.pinned()
        self.assertRegex(version, r"^\d+\.\d+\.\d+$")
        self.assertEqual(sorted(imgs), ["tinyhat32", "tinyhat64"])
        self.assertIn(imgs["tinyhat64"], (f"tinyhat64-{version}.img.gz", f"tinyhat-x86_64-{version}.img.gz"))
        self.assertIn(imgs["tinyhat32"], (f"tinyhat32-{version}.img.gz", f"tinyhat-i686-{version}.img.gz"))

    def newer(self, v="99.0.0"):
        """A release past any pin, with 1.0.9's asset names."""
        names = [f"tinyhat-x86_64-{v}.img.gz", f"tinyhat-x86_64_v3-{v}.img.gz", f"tinyhat-i686-{v}.img.gz",
                 f"tinyhat-i486-{v}.img.gz", f"tinyhat-x86_64-{v}.iso", f"tinyhat-aarch64-{v}.img.gz", "SHA256SUMS"]
        return self.answer(tag_name=f"v{v}", name=f"v{v}", assets=[{"name": n, "size": 1000 + i} for i, n in enumerate(names)])

    def test_behind(self):
        version, _ = self.U.pinned()
        rc, out, err = self.run_check("--release-json", self.newer(), str(self.tmp / "no-guest"))
        self.assertEqual(rc, 2)                             # (the WORK_DIR has no build.txt)
        for g in ("tinyhat64", "tinyhat32"):
            self.assertIn(f"{g}: pinned {version}", out)
        self.assertEqual(out.count("Tiny Hat 99.0.0 is out (tag v99.0.0, 2026-12-07T00:45:07Z): re-pin"), 2)
        self.assertIn("its x86_64 image: tinyhat-x86_64-99.0.0.img.gz (1000 bytes)", out)
        self.assertIn("its x86_64 image: tinyhat-x86_64_v3-99.0.0.img.gz", out)
        self.assertIn("its i686 image: tinyhat-i686-99.0.0.img.gz (1002 bytes)", out)
        for n in ("i486", ".iso", "aarch64"):
            self.assertNotIn(n, out)
        g = self.tmp / "guest"
        g.mkdir()
        (g / "build.txt").write_text(f"BKO version_id={version}\n")
        rc, out, err = self.run_check("--release-json", self.newer(), str(g))
        self.assertEqual(rc, 1)
        self.assertIn(f"{g}: built from {version}", out)

    def test_names_old_and_new(self):
        """1.0.8's names (tinyhat64-V, tinyhat32-V) and 1.0.9's both match their guest's, and no other's."""
        x86, i686 = self.U.IMAGES["tinyhat64"][1], self.U.IMAGES["tinyhat32"][1]
        for n in ("tinyhat64-1.0.8.img.gz", "tinyhat-x86_64-1.0.9.img.gz", "tinyhat-x86_64_v3-1.0.9.img.gz"):
            self.assertTrue(x86.match(n), n)
            self.assertFalse(i686.match(n), n)
        for n in ("tinyhat32-1.0.8.img.gz", "tinyhat-i686-1.0.9.img.gz"):
            self.assertTrue(i686.match(n), n)
            self.assertFalse(x86.match(n), n)
        for n in ("tinyhat-i486-1.0.9.img.gz", "tinyhat-aarch64-1.0.9.img.gz", "tinyhat-rpi4-1.0.8.img.gz",
                  "tinyhat-x86_64-1.0.9.iso", "tinyhat-x86_64-1.0.9.ova", "tinyhat-i686-1.0.9-linux-x86_64"):
            self.assertFalse(x86.match(n) or i686.match(n), n)

    def test_current(self):
        version, _ = self.U.pinned()
        g, g2 = self.tmp / "tinyhat64", self.tmp / "tinyhat32"
        g.mkdir()
        g2.mkdir()
        (g / "build.txt").write_text(f"BKO version_id=1.0.7\nBKO version_id={version}\n")
        (g2 / "build.txt").write_text(f"BKO version_id={version}\n")
        rc, out, err = self.run_check("--release-json", self.answer(tag_name=f"v{version}"), str(g), str(g2))
        self.assertEqual((rc, err), (0, ""))
        self.assertIn(f"tinyhat64: pinned {version}", out)
        self.assertIn(f"tinyhat32: pinned {version}", out)
        self.assertEqual(out.count(", the newest release"), 2)
        (g2 / "build.txt").write_text("BKO version_id=1.0.7\n")
        rc, out, err = self.run_check("--release-json", self.answer(tag_name=f"v{version}"), str(g), str(g2))
        self.assertEqual(rc, 1)
        self.assertIn(f"{g2}: built from 1.0.7, the pin is {version}: rebuild-one.sh tinyhat32", out)

    def test_cant_tell(self):
        self.assertEqual(self.run_check("--release-json", self.answer(tag_name=None, name=None))[0], 2)
        self.assertEqual(self.run_check("--release-json", self.answer(prerelease=True))[0], 2)
        self.assertEqual(self.run_check("--release-json", self.answer(tag_name="v0.9"))[0], 2)
        self.assertEqual(self.run_check("--release-json", str(self.tmp / "missing.json"))[0], 2)

    def test_versions(self):
        k = self.U.version_key
        self.assertLess(k("1.0.9"), k("v1.0.10"))
        self.assertEqual(k("v1.0.9"), (1, 0, 9))

    BUILDER = ("set -e\nVERSION_ID={v}\ncase $flavor in\ntinyhat64)\n    IMG_NAME={n64}\n    IMG_SHA256=00\n"
               "    FIRMWARE=(--uefi) ;;\ntinyhat32)\n    IMG_NAME={n32}\n    FIRMWARE=() ;;\n*) die ;;\nesac\n")

    def test_pin_disagreement(self):
        b, r = self.tmp / "make-tinyhat.sh", self.tmp / "rebuild-one.sh"
        b.write_text(self.BUILDER.format(v="1.0.9", n64="tinyhat-x86_64-1.0.9.img.gz", n32="tinyhat-i686-1.0.9.img.gz"))
        r.write_text("tinyhat64)  cmd=(asm $T/make-tinyhat.sh tinyhat64 $IN/tinyhat/1.0.9/tinyhat-x86_64-1.0.9.img.gz \"$W\") ;;\n"
                     "tinyhat32)  cmd=(asm $T/make-tinyhat.sh tinyhat32 $IN/tinyhat/tinyhat32-1.0.8.img.gz \"$W\") ;;\n"
                     "tinyhat64) ISO=$IN/tinyhat/1.0.9/tinyhat-x86_64-1.0.9.img.gz what=image ;;\n"
                     "tinyhat32) ISO=$IN/tinyhat/1.0.9/tinyhat-i686-1.0.9.img.gz what=image ;;\n")
        with self.assertRaisesRegex(self.U.CantTell, "rebuild-one.sh names tinyhat-i686-1.0.9.img.gz, tinyhat32-1.0.8.img.gz for tinyhat32"):
            self.U.pinned(b, r)
        r.write_text(r.read_text().replace("tinyhat/tinyhat32-1.0.8.img.gz", "tinyhat/1.0.9/tinyhat-i686-1.0.9.img.gz"))
        self.assertEqual(self.U.pinned(b, r),
                         ("1.0.9", {"tinyhat64": "tinyhat-x86_64-1.0.9.img.gz", "tinyhat32": "tinyhat-i686-1.0.9.img.gz"}))
        b.write_text(self.BUILDER.format(v="1.0.8", n64="tinyhat-x86_64-1.0.9.img.gz", n32="tinyhat-i686-1.0.9.img.gz"))
        with self.assertRaisesRegex(self.U.CantTell, "tinyhat64 IMG_NAME tinyhat-x86_64-1.0.9.img.gz isn't of its VERSION_ID 1.0.8"):
            self.U.pinned(b, r)
        b.write_text(self.BUILDER.format(v="1.0.9", n64="tinyhat-x86_64-1.0.9.img.gz", n32="tinyhat-i686-1.0.9.img.gz")
                     .replace("tinyhat32)\n", "tinyhat32|other)\n"))
        with self.assertRaisesRegex(self.U.CantTell, "has no tinyhat32 arm"):
            self.U.pinned(b, r)

    def test_no_download(self):
        """One read-only call, to the releases API, with a generic User-Agent: no other URL, and
        nothing that writes a file."""
        t = (TESTVM / "tinyhat-update").read_text()
        self.assertEqual(re.findall(r"https://[^\s\"']+", t), [self.U.API])
        self.assertEqual(self.U.API, "https://api.github.com/repos/xyproto/tinyhat/releases/latest")
        self.assertNotRegex(t, r"urlretrieve|write_bytes|browser_download_url|open\([^)]*['\"]w")
        self.assertEqual(self.U.USER_AGENT, "tinyhat-update-check")


class TestVmUpdate(unittest.TestCase):
    def test_refused_by_name(self):
        for g in ("tinyhat64", "tinyhat32"):
            with self.subTest(guest=g):
                self.assertIn(g, VU.NOT_UPDATED)
                self.assertIn("tinyhat-update --check", VU.NOT_UPDATED[g])


class TestCompare(unittest.TestCase):
    INFO_P2 = """\
meta-data=/dev/nbd0p2            isize=512    agcount=4, agsize=45824 blks
         =                       sectsz=512   attr=2, projid32bit=1
         =                       crc=1        finobt=0, sparse=1, rmapbt=0
         =                       reflink=0    bigtime=1 inobtcount=0 nrext64=0
         =                       exchange=0   metadir=0
data     =                       bsize=4096   blocks=183296, imaxpct=25
         =                       sunit=0      swidth=0 blks
naming   =version 2              bsize=4096   ascii-ci=0, ftype=1, parent=0
log      =internal log           bsize=4096   blocks=1024, version=2
         =                       sectsz=512   sunit=0 blks, lazy-count=1
realtime =none                   extsz=4096   blocks=0, rtextents=0
         =                       rgcount=0    rgsize=0 extents
"""

    def setUp(self):
        self.C = load_module("compare_under_tinyhat_test", TESTVM / "compare/compare.py", ["compare.py"])
        self.tmp = Path(tempfile.mkdtemp(prefix="t2-tinyhat-cmp-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_the_tree(self):
        C, root = self.C, self.tmp
        self.assertFalse(C.tinyhat(root))
        sfs = root / C.TINYHAT_SFS
        sfs.parent.mkdir(parents=True)
        sfs.write_bytes(b"hsqs" + (65346).to_bytes(4, "little") + (1795643898).to_bytes(4, "little") + bytes(84))
        self.assertTrue(C.tinyhat(root))
        self.assertTrue(C.rootless(root))
        with self.assertRaisesRegex(SystemExit, "persist/root-1795643898/upper"):
            C.torture_root(root)
        (root / "persist/root-1795643898/upper").mkdir(parents=True)
        (root / "persist/root-1700000000/upper").mkdir(parents=True)        # an older release's
        self.assertEqual(C.torture_root(root), root / "persist/root-1795643898/upper")
        (root / "etc").mkdir()
        self.assertFalse(C.tinyhat(root))
        self.assertEqual(C.TINYHAT_DIRS, ("run/tinyhat/esp", "run/tinyhat/boot", "persist"))

    def test_xfs_geometry(self):
        g = self.C.xfs_geometry(self.INFO_P2)
        self.assertEqual((g["meta-data.isize"], g["meta-data.agcount"], g["meta-data.finobt"], g["data.bsize"],
                          g["data.blocks"], g["naming.parent"], g["log.blocks"], g["log.bsize"]),
                         ("512", "4", "0", "4096", "183296", "0", "1024", "4096"))

    def test_xfs_mkfs(self):
        f = {"TYPE": "xfs", "UUID": "7417a700-0000-4000-8000-000000007417", "LABEL": "TINYHAT"}
        cmd = self.C.tinyhat_xfs_cmd(self.INFO_P2, f, "/dev/y")
        self.assertEqual(cmd, ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs", "mkfs.xfs", "-q", "-f",
                               "-m", "uuid=7417a700-0000-4000-8000-000000007417,crc=1,finobt=0,rmapbt=0,reflink=0,bigtime=1,"
                                     "inobtcount=0,metadir=0",
                               "-i", "size=512,sparse=1,nrext64=0,exchange=0", "-n", "parent=0", "-b", "size=4096",
                               "-s", "size=512", "-d", "agcount=4,size=750780416", "-l", "size=4194304",
                               "-L", "TINYHAT", "/dev/y"])
        # a big XFS with a big log needs no test variables (decision: only under mkfs.xfs's minimums)
        big = self.INFO_P2.replace("blocks=183296", "blocks=2621440").replace("blocks=1024,", "blocks=16384,")
        self.assertEqual(self.C.tinyhat_xfs_cmd(big, f, "/dev/y")[0], "mkfs.xfs")
        small_log = self.INFO_P2.replace("blocks=183296", "blocks=2621440")
        self.assertEqual(self.C.tinyhat_xfs_cmd(small_log, f, "/dev/y")[0], "env")
        with self.assertRaises(SystemExit):
            self.C.tinyhat_xfs_cmd(self.INFO_P2.replace("log      =internal log           bsize=4096   blocks=1024,", ""),
                                   f, "/dev/y")

    def test_restore_releases_the_reserve(self):
        """TINYHAT's 25 MiB free are under the 32 MiB XFS's reserved block pool takes on a
        read-write mount: recreate() releases it on Tiny Hat's XFS mounts (ENOSPC otherwise,
        found by compare.py's first run on tinyhat64, 2026-12-07)."""
        t = (TESTVM / "compare/compare.py").read_text()
        i = t.index('run(["xfs_io", "-x", "-c", "resblks 0", str(target)])')
        self.assertIn('if th and m["FSTYPE"] == "xfs":', t[i - 600:i])

    def test_mkfs(self):
        C = self.C
        with mock.patch.object(C, "out", lambda cmd, **kw: self.INFO_P2 if cmd[0] == "xfs_info" else "FAT16"):
            f = {"TYPE": "vfat", "UUID": "1234-ABCD"}
            self.assertEqual(C.tinyhat_mkfs_cmd("/dev/x", f, "/dev/y"), ["mkfs.vfat", "-i", "1234ABCD", "-F", "16", "/dev/y"])
            self.assertEqual(C.tinyhat_mkfs_cmd("/dev/x", {"TYPE": "xfs", "UUID": "u"}, "/dev/y")[4], "mkfs.xfs")
            self.assertIsNone(C.tinyhat_mkfs_cmd("/dev/x", {"TYPE": "ext4", "UUID": "u"}, "/dev/y"))


class TestScripts(unittest.TestCase):
    def test_vm_mount_vm_umount_and_vm_chroot_parse(self):
        for f in ("vm-mount", "vm-umount", "vm-chroot"):
            r = subprocess.run(["bash", "-n", str(TESTVM / f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_vm_mount_finds_it_by_device(self):
        """By the MBR id and the TINYHAT label on partition 2, mounted by device: never by label or
        UUID (every Tiny Hat disk has the same), and nouuid on XFS (mount_fs)."""
        t = (TESTVM / "vm-mount").read_text()
        self.assertIn("7417a700", t)
        self.assertIn("mount_tinyhat", t)
        body = t[t.index("mount_tinyhat() {"):t.index("\n}\n", t.index("mount_tinyhat() {"))]
        self.assertNotRegex(body, r"LABEL=|UUID=|by-label|by-uuid")
        self.assertRegex(t, r'\[\[ \$fstype == xfs \]\] && opts=\$\{opts:\+\$opts,\}nouuid')
        c = (TESTVM / "vm-chroot").read_text()
        self.assertIn("run/tinyhat/boot/tinyhat/root.sfs", c)

    def test_vm_mount_ro_replays_a_dirty_xfs_log_into_a_snapshot(self):
        """TH6: Tiny Hat leaves THDATA's log dirty at every poweroff, so with --ro an XFS whose log
        isn't clean is mounted with recovery (no norecovery, nouuid kept) from a throwaway writable
        dm snapshot recorded as "cow" for vm-umount; a clean one goes through mount_fs as ever."""
        t = (TESTVM / "vm-mount").read_text()
        body = t[t.index("mount_tinyhat() {"):t.index("\n}\n", t.index("mount_tinyhat() {"))]
        self.assertIn('if [[ $ro == yes && $t == xfs ]] && ! xfs_log_clean "$dev"; then', body)
        self.assertIn('mount -t xfs -o ro,nouuid "$snap"', body)
        self.assertIn('mount_fs "$dev" "$mp/$at" "$o"', body)
        snap = t[t.index("xfs_replay_snapshot() {"):t.index("\n}\n", t.index("xfs_replay_snapshot() {"))]
        self.assertIn('echo "cow $c $l $f" >>"$state"', snap)
        self.assertIn("snapshot $1 $l N 8", snap)
        self.assertNotIn("--readonly", snap)        # recovery writes: into the copy-on-write file only
        self.assertIn("cow) read -r c l f", (TESTVM / "vm-umount").read_text())

    def test_xfs_log_clean_reads_xfs_logprint_state(self):
        t = (TESTVM / "vm-mount").read_text()
        fn = t[t.index("xfs_log_clean() {"):t.index("\n}\n", t.index("xfs_log_clean() {")) + 3]
        with tempfile.TemporaryDirectory() as d:
            for out, want in (("    log tail: 24 head: 24 state: <CLEAN>", 0),
                              ("    log tail: 487 head: 576 state: <DIRTY>", 1), ("", 1)):
                Path(d, "xfs_logprint").write_text(f"#!/bin/sh\necho 'xfs_logprint:'\necho '{out}'\n")
                os.chmod(Path(d, "xfs_logprint"), 0o755)
                r = subprocess.run(["bash", "-c", f"set -euo pipefail\n{fn}\nxfs_log_clean /dev/x"],
                                   env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}"})
                self.assertEqual(r.returncode, want, out)
            os.unlink(Path(d, "xfs_logprint"))
            r = subprocess.run(["/bin/bash", "-c", f"{fn}\nxfs_log_clean /dev/x"], env={**os.environ, "PATH": d})
            self.assertEqual(r.returncode, 1)       # no xfs_logprint: not clean (replayed, safely)


if __name__ == "__main__":
    unittest.main()
