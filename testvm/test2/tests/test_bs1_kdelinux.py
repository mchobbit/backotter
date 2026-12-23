"""KDE Linux K10: BackShot1 on KDE Linux (docs/design/kde-linux.md,
"BackShot1") on the corpus's dump of kdelinux: bs1-common's is_kdelinux,
the hold of its delta proxy, its tree and family U's unlock check;
bs1-sysupdate's KDE arm (preflight, busy, warnings, record, state, boot
check, kdelinux-check); bs1-manifest's KDE mapping by judge.py's
kdelinux_path and its held paths (judge.py's KDELINUX_KEPT); bs1-luks's
family U (the global addon) and its --luks-off; bs1-adopt's per-version
/etc check; the wiring in bs1-backup, bs1-verify, backshot1 and
bs1-qemu.py.  No VM, no root, no KDE Linux: fakes."""

import contextlib
import copy
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes; as root, one slip reaches
    # a real machine's disks or firmware (test_bs1_abroot.py's note).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
REPO = TESTVM.parent
BS1 = TESTVM / "realworld" / "backshot1"

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# The scripts resolve device names with GNU's readlink -f and realpath -e,
# which the fakes' /dev nodes (not there) need: Homebrew's on a Mac.
shtools.gnu_first("readlink", "realpath")

JUDGE = TESTVM / "holttest1d" / "judge.py"
CORPUS = REPO / "holt" / "tests" / "corpus" / "kdelinux" / "src.json"
BASH44 = subprocess.run(["bash", "-c", "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404 ))"]).returncode == 0

V1, V2 = "202611240254", "202611270255"
UUID = "0b8e2b1e-6a5c-4f7e-9c51-2f2d1d6f9a11"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


S = load("bs1_sysupdate_kdelinux_under_test", BS1 / "bs1-sysupdate")
M = load("bs1_manifest_kdelinux_under_test", BS1 / "bs1-manifest")
J = load("judge_kdelinux_under_test", JUDGE)


def bash_functions(path, *names):
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def corpus():
    return json.loads(CORPUS.read_text())


class Tmp(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"}

    def layout(self, d=None):
        p = self.t / "layout.json"
        p.write_text(json.dumps(d if d is not None else corpus()))
        return str(p)


IDLE = {"workers": [], "fwupd": 1, "oneshot": None, "kde_proxy": False, "default_var": None}


class TestPreflight(Tmp):
    def pre(self, d, live=IDLE):
        return S.preflight(self.layout(d), dict(live))

    def test_clean(self):
        self.assertEqual(self.pre(corpus()), [])
        self.assertEqual(S.warnings(self.layout(), dict(IDLE)), [])

    def test_dump_refusal(self):
        d = corpus()
        d["boot"]["sysupdate"]["kdelinux"]["refusals"] = ["this is KDE Linux's \"stable\" edition"]
        self.assertEqual(self.pre(d), ["bko-holt dump refuses: this is KDE Linux's \"stable\" edition"])

    def test_half_version(self):
        d = corpus()
        d["boot"]["sysupdate"]["kdelinux"]["half_versions"] = [
            {"version": "202611300000", "has": "image", "missing": "EFI/Linux/kde-linux_202611300000.efi", "booted": False}]
        r = self.pre(d)
        self.assertEqual(len(r), 1)
        self.assertIn("KDE Linux version 202611300000 is half there: it has its image, not EFI/Linux/kde-linux_202611300000.efi", r[0])

    def test_newer_and_counting(self):
        d = corpus()
        d["boot"]["sysupdate"]["newest_version"] = "202611300000"
        self.assertIn("202611300000 is installed and newer than the booted 202611270255", self.pre(d)[0])
        d = corpus()
        d["boot"]["sysupdate"]["ukis"][1]["tries_left"] = 2
        self.assertIn("still counts its boot tries", self.pre(d)[0])

    def test_busy_proxy(self):
        r = self.pre(corpus(), {**IDLE, "kde_proxy": True})
        self.assertEqual(r, ["kde-linux-sysupdated.service (KDE Linux's delta proxy) is running: an update is downloading; let it finish"])
        self.assertEqual(S.busy({"workers": [], "fwupd": None}), [])

    def test_default_warning(self):
        w = S.warnings(self.layout(), {**IDLE, "default_var": "kde-linux_202611240254.efi"})
        self.assertEqual(len(w), 1)
        self.assertIn("LoaderEntryDefault=kde-linux_202611240254.efi", w[0])
        # GNOME OS's layout: no KDE warning.
        d = corpus()
        del d["boot"]["sysupdate"]["kdelinux"]
        self.assertEqual(S.warnings(self.layout(d), {**IDLE, "default_var": "x.efi"}), [])

    def test_main_prints_warnings_on_stderr(self):
        d = corpus()
        d["boot"]["sysupdate"]["kdelinux"]["refusals"] = ["no"]
        if os.path.isdir("/proc"):
            r = subprocess.run([sys.executable, "-I", str(BS1 / "bs1-sysupdate"), "preflight", self.layout(d)],
                               capture_output=True, text=True, env={**self.env, "PATH": str(self.bin) + ":/usr/bin:/bin"})
            rc, so, se = r.returncode, r.stdout, r.stderr
        else:
            # No /proc (macOS): the same main in-process, with no sysupdate
            # workers to find; workers() itself is Linux's.
            so, se = io.StringIO(), io.StringIO()
            with unittest.mock.patch.object(S, "workers", lambda proc="/proc": []), \
                    unittest.mock.patch.dict(os.environ, {"PATH": str(self.bin) + ":/usr/bin:/bin"}), \
                    contextlib.redirect_stdout(so), contextlib.redirect_stderr(se):
                rc = S.main(["preflight", self.layout(d)])
            so, se = so.getvalue(), se.getvalue()
        self.assertEqual(rc, 1, so + se)
        self.assertEqual(so.splitlines()[0], "bko-holt dump refuses: no")
        self.assertNotIn("WARNING", so)


LIVE = {"os": {"IMAGE_ID": "kde-linux", "IMAGE_VERSION": V2}, "cmdline": "rw rootflags=subvol=@system quiet",
        "efivars": {"LoaderEntryDefault": None, "LoaderEntryOneShot": None, "LoaderEntrySelected": f"kde-linux_{V2}.efi"},
        "default": f"kde-linux_{V2}.efi",
        "ukis": {f"kde-linux_{V2}.efi": "aa" * 32, f"kde-linux_{V1}.efi": "bb" * 32},
        "subvols": [("@system", False), ("@system/home", False), ("@system/home/.snapshots", False),
                    ("@system/home/.snapshots/1/snapshot", True)],
        "quota": "squota"}


class TestRecord(Tmp):
    def lines(self, live=LIVE):
        return S.record(self.layout(), None, copy.deepcopy(live))

    def test_lines(self):
        r = self.lines()
        self.assertEqual(r[:3], ["image kde-linux 202611270255", "booted 202611270255", "newest 202611270255"])
        self.assertFalse([x for x in r if x.startswith(("slot ", "raw "))])
        self.assertEqual([x for x in r if x.startswith("kdeimage ")], [
            f"kdeimage {V1} file=kde-linux_{V1}.erofs size=7924543488 mode=0644 ro=no caibx=no uki=EFI/Linux/kde-linux_{V1}.efi "
            "mstack=yes rw_data=yes origin=-",
            f"kdeimage {V2} file=kde-linux_{V2}.erofs size=7922130944 mode=0444 ro=yes caibx=yes uki=EFI/Linux/kde-linux_{V2}.efi "
            f"mstack=yes rw_data=yes origin={V1}"])
        self.assertIn("subvol @system/home/.snapshots/1/snapshot ro=yes", r)
        self.assertIn("subvol @system ro=no", r)
        self.assertIn("quota squota", r)
        self.assertIn(f"uki kde-linux_{V1}.efi base=kde-linux_{V1}.efi version={V1} tries_left=- tries_done=- sha256={'bb' * 32} selected=no", r)
        self.assertEqual(r[-1], "cmdline " + LIVE["cmdline"])

    def test_subvolumes_and_quota(self):
        exe(self.bin / "btrfs", "#!/bin/sh\nif [ \"$3\" = -r ]; then echo 'ID 260 gen 9 top level 257 path @system/home/.snapshots/1/snapshot'; "
                                "else printf 'ID 256 gen 10 top level 5 path @system\\nID 257 gen 11 top level 256 path @system/home\\n"
                                "ID 260 gen 9 top level 257 path @system/home/.snapshots/1/snapshot\\nID 261 gen 9 top level 256 path @system/my dir\\n'; fi\n")
        exe(self.bin / "findmnt", "#!/bin/sh\necho 1234-abcd\n")
        old = os.environ["PATH"]
        os.environ["PATH"] = self.env["PATH"]
        self.addCleanup(os.environ.__setitem__, "PATH", old)
        self.assertEqual(S.subvolumes("/system"), [("@system", False), ("@system/home", False),
                                                   ("@system/home/.snapshots/1/snapshot", True), ("@system/my dir", False)])
        sysfs = self.t / "sysfs"
        self.assertEqual(S.quota_mode("/system", str(sysfs)), "unknown")
        (sysfs / "1234-abcd").mkdir(parents=True)
        self.assertEqual(S.quota_mode("/system", str(sysfs)), "off")
        (sysfs / "1234-abcd" / "qgroups").mkdir()
        self.assertEqual(S.quota_mode("/system", str(sysfs)), "qgroup")
        (sysfs / "1234-abcd" / "qgroups" / "mode").write_text("squota\n")
        self.assertEqual(S.quota_mode("/system", str(sysfs)), "squota")

    def test_state(self):
        live = {"parts": [], "ukis": [f"kde-linux_{V2}.efi"], "efivars": {}, "workers": [],
                "top": [".#sysupdatekde-linux_X.erofs1a2b", f"kde-linux_{V2}.erofs"]}
        self.assertEqual(S.state(live), [f"top .#sysupdatekde-linux_X.erofs1a2b", f"top kde-linux_{V2}.erofs", f"uki kde-linux_{V2}.efi",
                                         "efivar LoaderEntryDefault -", "efivar LoaderEntryOneShot -", "workers 0"])
        top, osrel = self.t / "system", self.t / "os-release"
        top.mkdir()
        # 262's temporary names (K1's "Sysupdate leftovers") and an older .#.
        tmp = [f".sysupdate.partial.kde-linux_{V2}.erofs", f".sysupdate.pending.kde-linux_{V2}.erofs.caibx", ".#sysupdate123"]
        for n in (f"kde-linux_{V2}.erofs", f"kde-linux_{V2}.erofs.caibx", "@system", "etc.mstack.v", ".snapshots", *tmp):
            (top / n).mkdir()
        osrel.write_text("ID=kde-linux\n")
        self.assertEqual(S.kde_top(str(top), str(osrel)), sorted(tmp + [f"kde-linux_{V2}.erofs", f"kde-linux_{V2}.erofs.caibx"]))
        osrel.write_text('ID="org.gnome.os"\n')
        self.assertEqual(S.kde_top(str(top), str(osrel)), [])


class TestBootCheck(Tmp):
    def setUp(self):
        super().setUp()
        self.base = self.t / "sysupdate.txt"
        self.base.write_text("\n".join(S.record(self.layout(), None, copy.deepcopy(LIVE))) + "\n")

    def now(self, **kw):
        n = {"version": V2, "usr_image": f"/system/kde-linux_{V2}.erofs", "cmdline": LIVE["cmdline"],
             "selected": f"kde-linux_{V2}.efi", "oneshot": None, "ukis": dict(LIVE["ukis"]),
             "sizes": {f"kde-linux_{V1}.erofs": 7924543488, f"kde-linux_{V2}.erofs": 7922130944},
             "bless": "not needed (no boot counter)"}
        n.update(kw)
        return n

    def test_default(self):
        kind, v, lines, ok = S.boot_check(str(self.base), self.now())
        self.assertEqual((kind, v), ("default", V2))
        self.assertTrue(ok, "\n".join(lines))

    def test_other(self):
        kind, v, lines, ok = S.boot_check(str(self.base), self.now(
            version=V1, usr_image=f"/system/kde-linux_{V1}.erofs", selected=f"kde-linux_{V1}.efi", cmdline="other"))
        self.assertEqual((kind, v), ("other", V1))
        self.assertTrue(ok, "\n".join(lines))

    def test_unknown(self):
        kind, _, _, ok = S.boot_check(str(self.base), self.now(version="202612010000"))
        self.assertEqual(kind, "unknown")
        self.assertFalse(ok)

    def test_each_check(self):
        for kw, word in ((dict(usr_image=f"/system/kde-linux_{V1}.erofs"), "/usr is the erofs"),
                         (dict(usr_image=None), "not an image file"),
                         (dict(sizes={}), "the baseline's size"),
                         (dict(selected=f"kde-linux_{V1}.efi"), "systemd-boot started"),
                         (dict(ukis={f"kde-linux_{V2}.efi": "cc" * 32}), "baseline's bytes"),
                         (dict(ukis={f"kde-linux_{V2}+2-1.efi": "aa" * 32}, selected=f"kde-linux_{V2}+2-1.efi"), "blessed"),
                         (dict(oneshot=f"kde-linux_{V1}.efi"), "one-shot"), (dict(cmdline="changed"), "command line")):
            with self.subTest(word=word):
                _, _, lines, ok = S.boot_check(str(self.base), self.now(**kw))
                self.assertFalse(ok)
                bad = [x for x in lines if x.startswith("  FAIL")]
                self.assertTrue(any(word in x for x in bad), "\n".join(lines))

    def test_main_first_line(self):
        # bs1-verify reads "booted: the default slot V" off the first line.
        m = S.main
        with contextlib.redirect_stdout(io.StringIO()) as buf:
            S.observe_kdelinux, keep = (lambda top=None: self.now()), S.observe_kdelinux
            try:
                rc = m(["boot-check", str(self.base)])
            finally:
                S.observe_kdelinux = keep
        self.assertEqual(rc, 0, buf.getvalue())
        self.assertEqual(buf.getvalue().splitlines()[0], f"booted: the default slot {V2}")

    def test_usr_image(self):
        old = os.environ["PATH"]
        os.environ["PATH"] = self.env["PATH"]
        self.addCleanup(os.environ.__setitem__, "PATH", old)
        exe(self.bin / "findmnt", f"#!/bin/sh\necho '/sysroot/system/kde-linux_{V2}.erofs erofs'\n")
        self.assertEqual(S.usr_image(), f"/system/kde-linux_{V2}.erofs")
        # /usr is mounted with X-mount.subdir=usr (K1's mountinfo: fsroot
        # /usr): findmnt prints FILE[/usr] unless -v; asked with -v, and a
        # bracket left anyway is cut.
        exe(self.bin / "findmnt", "#!/bin/sh\ncase \" $* \" in *' -vno '*) v=;; *) v='[/usr]';; esac\n"
                                  f"echo \"/sysroot/system/kde-linux_{V2}.erofs$v erofs\"\n")
        self.assertEqual(S.usr_image(), f"/system/kde-linux_{V2}.erofs")
        exe(self.bin / "findmnt", f"#!/bin/sh\necho '/sysroot/system/kde-linux_{V2}.erofs[/usr] erofs'\n")
        self.assertEqual(S.usr_image(), f"/system/kde-linux_{V2}.erofs")
        exe(self.bin / "findmnt", "#!/bin/sh\necho '/dev/nvme0n1p3 btrfs'\n")
        self.assertIsNone(S.usr_image())


class TestKdelinuxCheck(Tmp):
    def rec(self, name, **kw):
        live = copy.deepcopy(LIVE)
        live.update(kw)
        p = self.t / name
        p.write_text("\n".join(S.record(self.layout(), None, live)) + "\n")
        return str(p)

    def test_same(self):
        self.assertEqual(S.kdelinux_check(self.rec("a"), self.rec("b")), [])
        rc = subprocess.run([sys.executable, "-I", str(BS1 / "bs1-sysupdate"), "kdelinux-check", self.rec("a"), self.rec("b")],
                            capture_output=True, text=True)
        self.assertEqual(rc.returncode, 0, rc.stdout)
        self.assertIn("are the baseline's", rc.stdout)

    def test_differences(self):
        a = self.rec("a")
        subs = [("@system", False), ("@system/home", True), ("@system/home/.snapshots", False),
                ("@system/home/.snapshots/2/snapshot", True), ("@system/var/lib/machines", False)]
        b = self.rec("b", subvols=subs, quota="qgroup")
        bad = S.kdelinux_check(a, b)
        self.assertIn("subvolume @system/home: ro=no before, ro=yes now", bad)
        self.assertIn("subvolume @system/var/lib/machines: new since the backup", bad)
        self.assertIn("the quota mode: squota before, qgroup now", bad)
        # snapper's snapshots come and go.
        self.assertFalse([x for x in bad if ".snapshots/" in x])
        d = Path(b).read_text().replace("mode=0444", "mode=0644")
        Path(b).write_text(d)
        self.assertTrue(any(x.startswith(f"version {V2}'s image") for x in S.kdelinux_check(a, b)))
        self.assertIn("the quota mode: unknown before, unknown now", S.kdelinux_check(self.rec("c", quota="unknown"), self.rec("d", quota="unknown")))


def row(mode="0o100644", size="5", sha="aa", mtime="1"):
    return [mode, "0", "0", size, mtime, sha, ""]


DIR = "0o40755"


class TestManifest(Tmp):
    def compare(self, old, new, tool=None):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        for p, rows in ((a, old), (b, new)):
            p.write_text("".join("\t".join([rel, *r]) + "\n" for rel, r in sorted(rows.items())))
        if tool:
            r = subprocess.run([sys.executable, "-I", "-B", str(tool), "--compare", str(a), str(b)], capture_output=True, text=True)
            return r.returncode, r.stdout + r.stderr
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def base(self):
        L, E = "@system/boot/EFI/Linux", f"etc.mstack.v/etc_{V2}.mstack"
        return {
            f"kde-linux_{V1}.erofs": row(sha="i1"), f"kde-linux_{V2}.erofs": row(sha="i2"),
            f"kde-linux_{V2}.erofs.caibx": row(sha="c2"),
            "etc.mstack.v": row(DIR, sha="-"), f"etc.mstack.v/origin-for_{V2}.os-release": row(sha="o2"),
            f"etc.mstack.v/etc_{V1}.mstack/rw/data": row(DIR, sha="-"),
            f"etc.mstack.v/etc_{V1}.mstack/rw/data/hostname": row(sha="h1"),
            f"etc.mstack.v/etc_{V1}.mstack/rw/work": row(DIR, sha="-"),
            E + "/rw/data": row(DIR, sha="-"), E + "/rw/data/hostname": row(sha="h2"),
            E + "/rw/work": row(DIR, sha="-"), E + "/rw/work/work": row(DIR, sha="-"),
            "@system": row(DIR, sha="-"), "@system/etc": row(DIR, sha="-"), "@system/etc/machine-id": row(sha="mid"),
            "@system/.etc.1795820164": row(DIR, sha="-"), "@system/.etc.1795820164/fstab": row(sha="f"),
            "@system/boot/EFI/BOOT/BOOTX64.EFI": row(sha="boot"), "@system/boot/EFI/systemd/systemd-bootx64.efi": row(sha="sdb"),
            "@system/boot/loader/loader.conf": row(sha="lc"), "@system/boot/loader/random-seed": row(sha="seed"),
            "@system/boot/loader/addons/bs1-luks.addon.efi": row(sha="addon"),
            f"{L}/kde-linux_{V1}.efi": row(sha="u1"), f"{L}/kde-linux_{V2}+2-0.efi": row(sha="u2"),
            "@system/home/u/notes": row(sha="n"),
        }

    def test_unchanged_and_renamed(self):
        old, new = self.base(), self.base()
        # The boot blessed V2's UKI; the random seed and the overlay's work
        # directory are a boot's; the booted layer is judged as etc/.
        new["@system/boot/EFI/Linux/kde-linux_202611270255.efi"] = new.pop("@system/boot/EFI/Linux/kde-linux_202611270255+2-0.efi")
        new["@system/boot/loader/random-seed"] = row(sha="seed2", mtime="9")
        new[f"etc.mstack.v/etc_{V2}.mstack/rw/work/work"] = row(DIR, sha="-", mtime="9")
        new[f"kde-linux_{V1}.erofs"] = row(sha="i1", mtime="9")
        rc, out = self.compare(old, new)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"KDE Linux: version {V2} booted", out)
        self.assertIn(f"kde-linux_{V2}+2-0.efi -> boot/EFI/Linux/kde-linux_{V2}.efi", out)
        # From a staged copy: judge.py beside bs1-manifest, as on the drive.
        st = self.t / "drive"
        st.mkdir()
        for f in (BS1 / "bs1-manifest", TESTVM / "ostree_paths.py", JUDGE):
            shutil.copy(f, st)
        rc, out = self.compare(old, new, tool=st / "bs1-manifest")
        self.assertEqual(rc, 0, out)
        self.assertIn("KDE Linux:", out)

    def test_held(self):
        for rel, shown in ((f"kde-linux_{V1}.erofs", None), (f"kde-linux_{V2}.erofs.caibx", None),
                           (f"etc.mstack.v/etc_{V1}.mstack/rw/data/hostname", None), (f"etc.mstack.v/origin-for_{V2}.os-release", None),
                           ("@system/etc/machine-id", None), ("@system/.etc.1795820164/fstab", None),
                           ("@system/boot/EFI/BOOT/BOOTX64.EFI", "boot/EFI/BOOT/BOOTX64.EFI"),
                           ("@system/boot/loader/loader.conf", "boot/loader/loader.conf"),
                           ("@system/boot/loader/addons/bs1-luks.addon.efi", "boot/loader/addons/bs1-luks.addon.efi"),
                           (f"@system/boot/EFI/Linux/kde-linux_{V2}+2-0.efi", f"boot/EFI/Linux/kde-linux_{V2}.efi")):
            with self.subTest(rel=rel):
                new = self.base()
                new[rel] = row(sha="other")
                rc, out = self.compare(self.base(), new)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {shown or rel}", out)
        # The booted layer is etc/: judged as any system's /etc.
        new = self.base()
        new[f"etc.mstack.v/etc_{V2}.mstack/rw/data/hostname"] = row(sha="other")
        rc, out = self.compare(self.base(), new)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/hostname", out)
        new = self.base()
        new["@system/boot/EFI/Linux/kde-linux_202611300000.efi"] = row(sha="new")
        rc, out = self.compare(self.base(), new)
        self.assertIn("added: boot/EFI/Linux/kde-linux_202611300000.efi", out)

    def test_held_etc_keeps_its_metadata(self):
        """The /etc trees held (other layers, @system/etc, @system/.etc.*)
        are compared as strictly as a path not held: mode, owner and mtime
        too; the images and the ESP's files without the mtime."""
        def mode(r):
            r[0] = "0o100600"

        def owner(r):
            r[1] = "1000"

        def group(r):
            r[2] = "1000"

        def mtime(r):
            r[4] = "9"

        for rel in (f"etc.mstack.v/etc_{V1}.mstack/rw/data/hostname", "@system/etc/machine-id", "@system/.etc.1795820164/fstab"):
            for how in (mode, owner, group, mtime):
                with self.subTest(rel=rel, how=how.__name__):
                    new = self.base()
                    how(new[rel])
                    rc, out = self.compare(self.base(), new)
                    self.assertEqual(rc, 1, out)
                    self.assertIn(f"changed: {rel}", out)
        # Their directories: mode and owner, not the mtime (as same()).
        for rel in (f"etc.mstack.v/etc_{V1}.mstack/rw/data", "@system/etc", "@system/.etc.1795820164"):
            with self.subTest(rel=rel):
                new = self.base()
                new[rel] = row("0o40700", sha="-")
                rc, out = self.compare(self.base(), new)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {rel}", out)
                new[rel] = row(DIR, sha="-", mtime="9")
                rc, out = self.compare(self.base(), new)
                self.assertEqual(rc, 0, out)
        # The ESP's held files and the images: not the mtime.
        new = self.base()
        new["@system/boot/loader/loader.conf"] = row(sha="lc", mtime="9")
        new[f"kde-linux_{V2}.erofs.caibx"] = row(sha="c2", mtime="9")
        rc, out = self.compare(self.base(), new)
        self.assertEqual(rc, 0, out)
        new["@system/boot/loader/loader.conf"][0] = "0o100755"
        rc, out = self.compare(self.base(), new)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: boot/loader/loader.conf (mode 0o100644 -> 0o100755)", out)

    def test_lacks(self):
        old = self.base()
        del old["@system/etc/machine-id"]
        del old["@system/boot/loader/loader.conf"]
        rc, out = self.compare(old, copy.deepcopy(old))
        self.assertEqual(rc, 1, out)
        self.assertIn("KDE Linux: the baseline lacks boot/loader/loader.conf", out)
        self.assertIn("KDE Linux: the baseline lacks @system/etc/machine-id", out)

    def test_not_kdelinux(self):
        self.assertIsNone(M.kdelinux_system({"etc/hostname": row(), "@system": row(DIR)}))
        self.assertIsNone(M.kdelinux_system({"etc.mstack.v": row(DIR)}))

    def test_held_is_judges_kept(self):
        """KDELINUX_HELD holds what judge.py's KDELINUX_KEPT keeps, but etc/ (a boot's, here)."""
        kept = re.compile(J.KDELINUX_KEPT)
        paths = ["boot/EFI/BOOT/BOOTX64.EFI", "boot/EFI/systemd/systemd-bootx64.efi", "boot/loader/loader.conf",
                 "boot/loader/addons", "boot/loader/addons/bko-console.addon.efi", f"boot/EFI/Linux/kde-linux_{V1}.efi",
                 f"boot/EFI/Linux/kde-linux_{V1}.efi.extra.d", f"boot/EFI/Linux/kde-linux_{V1}.efi.extra.d/x.addon.efi",
                 f"kde-linux_{V1}.erofs", f"kde-linux_{V1}.erofs.caibx", f"etc.mstack.v/origin-for_{V2}.os-release",
                 f"etc.mstack.v/etc_{V1}.mstack/rw/data", f"etc.mstack.v/etc_{V1}.mstack/rw/data/a/b",
                 "@system/etc", "@system/etc/machine-id", "@system/.etc.1795820164", "@system/.etc.1795820164/x",
                 "boot/loader/random-seed", "boot/loader/entries.srel", f"etc.mstack.v/etc_{V1}.mstack/rw/work",
                 f"etc.mstack.v/etc_{V1}.mstack/layer@0", "home/u/x", "var/log/journal/x"]
        for p in paths:
            with self.subTest(p=p):
                self.assertEqual(bool(kept.match(p)), M.kept(p, M.KDELINUX_HELD))


class TestCommon(Tmp):
    """bs1-common's KDE Linux pieces, with fakes."""

    def sh(self, body, *names, pre="", osrel="/etc/os-release"):
        lib = bash_functions(BS1 / "bs1-common", *names).replace("/etc/os-release", str(osrel))
        script = (f'set -uo pipefail\ndie() {{ echo "DIE: $*"; exit 1; }}\nsay() {{ echo "SAY: $*"; }}\n'
                  f'must() {{ "$@" || die "this failed: $*"; }}\n{pre}\n{lib}\n{body}\n')
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=self.env)

    def test_is_kdelinux(self):
        osrel, d = self.t / "os-release", self.t / "sysupdate.d"
        d.mkdir()

        def run():
            return self.sh("is_kdelinux", "is_sysupdate", "is_kdelinux", pre=f"SYSUPDATE_D={d}", osrel=osrel).returncode

        osrel.write_text(f'ID=kde-linux\nIMAGE_VERSION="{V2}"\n')
        (d / "60-esp.transfer").write_text("")
        self.assertEqual(run(), 1)          # not its image transfer
        (d / "50-root-x86-64-erofs.transfer").write_text("")
        self.assertEqual(run(), 0)
        osrel.write_text(f'ID="org.gnome.os"\nIMAGE_VERSION="{V2}"\n')
        self.assertEqual(run(), 1)
        osrel.write_text("ID=kde-linux\n")
        self.assertEqual(run(), 1)          # no IMAGE_VERSION: not a sysupdate image

    def test_hold(self):
        calls = self.t / "systemctl.log"
        exe(self.bin / "systemctl", f'#!/bin/sh\necho "$*" >>"{calls}"\ncase "$1" in is-active) [ "$3" = kde-linux-sysupdated.socket ] ;; esac\n')
        t = (BS1 / "bs1-common").read_text()
        mask = re.search(r'(?m)^KDELINUX_MASK="([^"]*)"', t).group(1)
        self.assertEqual(mask, "kde-linux-sysupdated.socket kde-linux-sysupdated.service")
        pre = f'SYSUPDATE_MASK="a.timer"\nKDELINUX_MASK="{mask}"\nis_sysupdate() {{ return 0; }}\nis_kdelinux() {{ return 0; }}'
        r = self.sh("sysupdate_hold_updates", "sysupdate_hold_updates", pre=pre)
        self.assertEqual(r.returncode, 0, r.stderr)
        log = calls.read_text().splitlines()
        self.assertIn("stop kde-linux-sysupdated.socket", log)
        self.assertIn("is-active -q kde-linux-sysupdated.service", log)
        self.assertEqual(log[-1], f"mask --runtime a.timer {mask}")
        # Elsewhere (GNOME OS): only SYSUPDATE_MASK.
        calls.unlink()
        r = self.sh("sysupdate_hold_updates", "sysupdate_hold_updates", pre=pre.replace("is_kdelinux() { return 0; }", "is_kdelinux() { return 1; }"))
        self.assertEqual(calls.read_text().splitlines()[-1], "mask --runtime a.timer")

    def test_updaters(self):
        r = subprocess.run(["bash", "-c", "\n".join(ln for ln in (BS1 / "bs1-common").read_text().splitlines()
                                                    if ln.startswith(("UPDATERS=", "UPDATERS+="))) + '\necho "$UPDATERS"'],
                           capture_output=True, text=True)
        self.assertEqual(r.stdout.split()[-3:], ["systemd-sysupdate-update", "systemd-sysupdate-reboot", "kde-linux-sysupdated"])

    def test_internal_mounts(self):
        exe(self.bin / "findmnt", "#!/bin/sh\nexit 1\n")
        r = self.sh(f'internal_mounts nvme0n1 "{self.layout()}"', "internal_mounts",
                    pre=f'REAL_FS="btrfs|vfat"\nRO_MOUNTS={self.t}/ro\nis_ostree() {{ return 1; }}\nis_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\nis_sysupdate() {{ return 0; }}\non_disk() {{ return 0; }}')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["/\t/system\tbtrfs", "/@system/boot\t/boot\tvfat"])

    def journal(self, units, keydev):
        export = "".join(f"_SYSTEMD_UNIT={u}\nMESSAGE=x\n\nUNIT={u}\n\n" for u in units)
        cat = f"Mounted /run/systemd/cryptsetup/keydev-{keydev}.\n" if keydev else "Started x.\n"
        (self.t / "export").write_text(export)
        (self.t / "cat").write_text(cat)
        exe(self.bin / "journalctl", f'#!/bin/sh\ncase "$*" in *export*) cat "{self.t}/export" ;; *) cat "{self.t}/cat" ;; esac\n')

    def test_unlock_how_u(self):
        names = ("cryptsetup_units", "unlock_how")
        one = f"systemd-cryptsetup@luks\\x2d{UUID}.service"
        self.journal([one], f"luks-{UUID}")
        self.assertEqual(self.sh(f"unlock_how luks-{UUID} U", *names).stdout.strip(), "drive")
        self.journal([one, "systemd-cryptsetup@root.service"], f"luks-{UUID}")
        self.assertEqual(self.sh(f"unlock_how luks-{UUID} U", *names).stdout.strip(), "two-units")
        self.journal(["systemd-cryptsetup@root.service"], None)
        self.assertEqual(self.sh("unlock_how root U", *names).stdout.strip(), "typed")
        self.journal(["systemd-cryptsetup@root.service"], "root")
        self.assertEqual(self.sh("unlock_how root U", *names).stdout.strip(), "drive")

    def test_unlock_mode_u(self):
        rec = self.t / "luks-unlock"
        rec.write_text(f"family=U\ngenerator=prebuilt\nvolumes='root:{UUID}:U luks-{UUID}:{UUID}:U'\nown=''\nreason='x'\n")
        self.journal([f"systemd-cryptsetup@luks\\x2d{UUID}.service"], f"luks-{UUID}")
        pre = (f"LUKS_REC={rec}\nluks_names() {{ echo luks-{UUID}; }}\ngrub_luks_boot() {{ :; }}\n"
               "zfs_passphrase_roots() { :; }\nlayout_zfs_passphrase() { :; }")
        r = self.sh("unlock_mode nvme0n1", "luks_rec", "cryptsetup_units", "unlock_how", "unlock_mode", pre=pre)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["drive: the backup drive's key opened every typed volume at this boot (family U)", f"  luks-{UUID} drive"])


def pe(cmdline):
    """A minimal PE image with one section, .cmdline (what lk_pe_section reads)."""
    off = 64
    data = cmdline.encode()
    head = bytearray(b"MZ" + b"\0" * 58 + struct.pack("<I", off))
    head += b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, 0, 0)
    ptr = len(head) + 40
    head += b".cmdline" + struct.pack("<IIIIIIHHI", len(data), 0x1000, len(data), ptr, 0, 0, 0, 0, 0)
    return bytes(head) + data


UKIFY = """#!{py} -I
import struct, sys
a = sys.argv[1:]
cmd, out = a[a.index("--cmdline") + 1], a[a.index("--output") + 1]
exec(open(sys.argv[0] + ".pe").read())
open(out, "wb").write(pe(cmd))
open(sys.argv[0] + ".log", "a").write(" ".join(a) + "\\n")
"""


class TestLuks(Tmp):
    """bs1-luks's family U, with fakes."""

    @property
    def first_addon(self):
        return self.t / "esp/loader/addons/bs1-firstboot.addon.efi"

    def luks_dir_text(self):
        return "".join(p.read_text() for p in sorted((self.t / "luks").rglob("*")) if p.is_file())

    def run_u(self, form="uuid", secure=False, tokens=(), name="root", rootsrc=None, then="", first=False, pre=""):
        esp = self.t / "esp"
        (esp / "loader").mkdir(parents=True, exist_ok=True)
        if first:
            # kdelinux-bootstrap.sh --unlock-from's one-off addon.
            (esp / "loader/addons").mkdir(exist_ok=True)
            self.first_addon.write_bytes(b"MZ first")
        stub = self.t / "addonx64.efi.stub"
        stub.write_text("stub")
        sb = self.t / "SecureBoot"
        if secure:
            sb.write_bytes(b"\x06\0\0\0\x01")
        header = {"keyslots": {"0": {}}, "tokens": {str(i): {"type": t} for i, t in enumerate(tokens)}}
        exe(self.bin / "cryptsetup", f"#!/bin/sh\nprintf '%s' '{json.dumps(header)}'\n")
        # / (asked as findmnt -vno SOURCE /) on ROOTSRC; the ESP's automount.
        mapper = self.t / "mapper"
        mapper.mkdir(exist_ok=True)
        (mapper / name).touch()
        dm = self.t / "dm-0"
        dm.touch()
        if rootsrc == "link":
            # The initrd mounted / by a symlink to the mapping.
            lnk = self.t / "gpt-auto-root"
            if not lnk.is_symlink():
                lnk.symlink_to(mapper / name)
            rootsrc = f"{lnk}[/@system]"
        elif rootsrc is None:
            rootsrc = str(mapper / name)
        exe(self.bin / "findmnt", f'#!/bin/sh\ncase " $* " in *" -vno SOURCE / "*) echo "{rootsrc}" ;; *) echo autofs; echo vfat ;; esac\n')
        exe(self.bin / "ukify", UKIFY.replace("{py}", sys.executable))
        src = Path(__file__).read_text()
        (self.bin / "ukify.pe").write_text(src[src.index("def pe(cmdline):"):src.index("UKIFY = ")])
        text = (BS1 / "bs1-luks").read_text()
        lib = "\n".join(re.findall(r"(?m)^lk_(?:u32|u16|pending|remade|orig_name)\(\) \{.*\}$", text)) + "\n" + bash_functions(
            BS1 / "bs1-luks", "lk_save", "lk_mark_pending", "lk_put", "lk_record",
            "lk_pe_section", "lk_tpm2_token", "lk_u_args", "lk_secure_boot", "lk_u_addon", "lk_u_esp_ok", "lk_u_first_off", "lk_is_root_dev",
            "lk_kdelinux", "lk_rec_field", "luks_adopt", "luks_off")
        d = self.t / "luks"
        script = (f"set -uo pipefail\nLUKS_DIR={d}\nLUKS_ORIG={d}/orig\nLUKS_MADE={d}/made\nLUKS_REC={d}/luks-unlock\n"
                  f"BACKUP_LABEL=BKOBACKUPA\nLUKS_WAIT=30\nLK_CHANGED=0\nLK_PATH=/backshot1/keys/disk-passphrase\n"
                  f"LK_KEYSPEC=/backshot1/keys/disk-passphrase:LABEL=BKOBACKUPA\nLK_U_ESP={esp}\nLK_U_ADDON_REL=loader/addons/bs1-luks.addon.efi\n"
                  "LK_U_FIRST_REL=loader/addons/bs1-firstboot.addon.efi\n"
                  f"LK_U_STUB={stub}\nLK_SECUREBOOT={sb}\nLK_U_FORM={form}\nLK_MAPPER={mapper}\nLK_PENDING_FOR=\n"
                  f"UNLOCK_KEY={self.t}/lib/unlock-key\nLK_DRACUT_MODS={self.t}/dracut\nLK_KS_MOD=99backshot1\nLK_KD_MOD=98backshot1-keydev\n"
                  f"LK_GB_ENTRIES={esp}/loader/entries\nLK_ZBM_DIR=EFI/ZBM\nLK_ZBM_HOOKS=backshot1\n"
                  "LK_ZBM_KEYHOOK=load-key.d/10-bs1-zfskey\nLK_ZBM_MARKHOOK=boot-sel.d/10-bs1-mark\n"
                  "lk_generator() { echo none; }\nlk_remake() { echo REMADE; exit 9; }\n"
                  "lk_say() { echo \"luks: $*\"; }\nlk_err() { echo \"ERR: $*\"; }\n"
                  "lk_q() { local s=${1//\\'/\\'\\\\\\'\\'}; printf \"'%s'\" \"$s\"; }\n"
                  f"{lib}\n{pre}lk_kdelinux '/dev/nvme0n1p2 {UUID} {name}' xfs\n{then}")
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=self.env)
        rec = (d / "luks-unlock").read_text() if (d / "luks-unlock").exists() else ""
        addon = esp / "loader/addons/bs1-luks.addon.efi"
        return r, rec, addon

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer (an empty array under set -u): the Mac has 3.2")
    def test_uuid_form(self):
        r, rec, addon = self.run_u()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        want = (f"rd.luks.uuid={UUID} rd.luks.key={UUID}=/backshot1/keys/disk-passphrase:LABEL=BKOBACKUPA "
                f"rd.luks.options={UUID}=keyfile-timeout=30s")
        self.assertEqual(addon.read_bytes(), pe(want))
        self.assertIn("family=U", rec)
        self.assertIn("generator=prebuilt", rec)
        self.assertIn(f"volumes='root:{UUID}:U luks-{UUID}:{UUID}:U'", rec)
        self.assertIn("form='uuid'", rec)
        self.assertIn("image='loader/addons/bs1-luks.addon.efi'", rec)
        self.assertIn(str(addon), (self.t / "luks/made").read_text())
        self.assertIn("--stub", (self.bin / "ukify.log").read_text())
        # Again: the addon has its command line, so ukify doesn't run.
        (self.bin / "ukify.log").unlink()
        r, _, _ = self.run_u()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse((self.bin / "ukify.log").exists())
        self.assertIn("has the command line already", r.stdout)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_uuid_form_after_a_drive_boot(self):
        # A boot the uuid form's addon unlocked opens the root as luks-UUID:
        # adopt again (or on another version's layer) is still family U.
        for src in (None, "link"):
            with self.subTest(src=src):
                r, rec, addon = self.run_u(name=f"luks-{UUID}", rootsrc=src)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertIn("family=U", rec)
                self.assertIn(f"volumes='root:{UUID}:U luks-{UUID}:{UUID}:U'", rec)
                self.assertTrue(addon.exists())
        # luks-UUID that / isn't on (a crypttab volume): attended.  (No U
        # addon left from the above: family A over U stops, test_a_over_u.)
        shutil.rmtree(self.t / "luks")
        addon.unlink()
        r, rec, addon = self.run_u(name=f"luks-{UUID}", rootsrc=str(self.t / "dm-0"))
        self.assertIn("family=A", rec)
        self.assertIn("isn'\\''t the root gpt-auto opens", rec)
        # Another UUID's luks- name: attended.
        r, rec, addon = self.run_u(name="luks-00000000-0000-4000-8000-000000000000")
        self.assertIn("family=A", rec)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_name_form(self):
        r, rec, addon = self.run_u(form="name")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(addon.read_bytes(), pe(
            f"root=/dev/mapper/root rd.luks.name={UUID}=root rd.luks.key={UUID}=/backshot1/keys/disk-passphrase:LABEL=BKOBACKUPA "
            f"rd.luks.options={UUID}=keyfile-timeout=30s"))
        self.assertIn(f"volumes='root:{UUID}:U'", rec)
        self.assertIn("form='name'", rec)
        # The default: the uuid form's mapping, luks-UUID, gets no
        # /dev/gpt-auto-root (udev links a crypt mapping named root only),
        # from which kde-linux-mount-generator mounts the top level.
        self.assertIn("LK_U_FORM=${BS1_LUKS_U_FORM:-name}", (BS1 / "bs1-luks").read_text())

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_attended_and_own(self):
        r, rec, addon = self.run_u(secure=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=A", rec)
        self.assertIn("Secure Boot is on", rec)
        self.assertFalse(addon.exists())
        r, rec, addon = self.run_u(name="home")
        self.assertIn("family=A", rec)
        self.assertIn("home isn'\\''t the root gpt-auto opens", rec)
        r, rec, addon = self.run_u(tokens=("systemd-tpm2",))
        self.assertIn("family=own", rec)
        self.assertIn(f"own='root:{UUID}:tpm2'", rec)
        self.assertFalse(addon.exists())
        r, rec, _ = self.run_u(form="other")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("BS1_LUKS_U_FORM=other", r.stdout)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_a_over_u(self):
        r, rec, addon = self.run_u()
        self.assertIn("family=U", rec)
        r, rec, addon = self.run_u(secure=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("bs1-adopt --luks-off first", r.stdout)
        self.assertIn("family=U", rec)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_luks_off(self):
        # --luks-off takes the addon and the record away; no initramfs to
        # remake (it is in the UKI), so nothing is left pending
        # (LUKS_DIR/remake-pending) and LUKS_DIR goes.
        r, rec, addon = self.run_u(form="name", then="echo OFF; luks_off\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("OFF", r.stdout)
        self.assertNotIn("REMADE", r.stdout)
        self.assertFalse(addon.exists())
        self.assertIn(f"removed {addon}", r.stdout)
        self.assertFalse((self.t / "luks").exists(), r.stdout)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_luks_off_no_record_remakes_nothing(self):
        # An adopt cut short after the addon, before the record: the
        # made-list names the addon, and --luks-off removes it as family U's,
        # with no initramfs to remake (KDE Linux's is in the UKI) and nothing
        # left pending.
        r, rec, addon = self.run_u(form="name", then="echo OFF; rm -f $LUKS_REC; luks_off; echo rc=$?\n")
        self.assertIn("rc=0", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("REMADE", r.stdout)
        self.assertFalse(addon.exists())
        self.assertIn(f"removed {addon}", r.stdout)
        self.assertFalse((self.t / "luks").exists(), r.stdout)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_luks_off_esp_not_mounted(self):
        # The ESP not mounted at LK_U_ESP (gpt-auto's automount didn't come
        # up): the addon can't be seen, so --luks-off changes nothing and
        # keeps the record and made-list, rather than dropping them with the
        # addon still on the ESP.
        unmounted = 'findmnt() { echo autofs; }\n'
        r, rec, addon = self.run_u(form="name", then="echo OFF; " + unmounted + "luks_off; echo rc=$?\n")
        self.assertIn("rc=1", r.stdout)
        self.assertIn("the ESP isn't mounted at", r.stdout)
        self.assertTrue(addon.exists())
        self.assertIn("family=U", rec)
        self.assertIn(str(addon), (self.t / "luks/made").read_text())
        self.assertNotIn("removed", r.stdout)
        # No record left (an earlier run cut short), but the made-list names
        # the addon: still refused while the ESP can't be seen.
        (self.t / "luks/luks-unlock").unlink()
        r, rec, addon = self.run_u(form="name", then="rm -f $LUKS_REC; " + unmounted + "luks_off; echo rc=$?\n")
        self.assertIn("rc=1", r.stdout)
        self.assertTrue(addon.exists())
        # Mounted again: it goes, with the record.
        r, rec, addon = self.run_u(form="name", then="luks_off; echo rc=$?\n")
        self.assertIn("rc=0", r.stdout)
        self.assertFalse(addon.exists())
        self.assertFalse((self.t / "luks").exists(), r.stdout)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_first_boot_addon_goes_with_family_u(self):
        r, rec, addon = self.run_u(form="name", first=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=U", rec)
        self.assertTrue(addon.exists())
        self.assertFalse(self.first_addon.exists())
        # Only once adopt's own addon is there.
        self.assertLess(r.stdout.index(f"wrote {addon}"), r.stdout.index(f"removed {self.first_addon}"))
        # No record names it, nor is it kept: --luks-off can't put it back.
        self.assertEqual((self.t / "luks/made").read_text().splitlines(), [str(addon), str(self.t / "luks/luks-unlock")])
        self.assertEqual(list((self.t / "luks/orig").iterdir()), [])
        self.assertNotIn("firstboot", self.luks_dir_text())
        # A rerun: nothing to remove, nothing said of it.
        before = self.luks_dir_text()
        r, _, _ = self.run_u(form="name")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("firstboot", r.stdout)
        # A run cut short between the two left both: the next removes it.
        r, _, addon = self.run_u(form="name", first=True)
        self.assertIn("has the command line already", r.stdout)
        self.assertFalse(self.first_addon.exists())
        self.assertTrue(addon.exists())
        self.assertEqual(self.luks_dir_text(), before)
        # --luks-off: both gone, and nothing puts the one-off back.
        r, _, addon = self.run_u(form="name", first=True, then="echo OFF; luks_off\n")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(list(addon.parent.iterdir()), [])
        self.assertFalse((self.t / "luks").exists())

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_first_boot_addon_stays_if_adopts_own_fails(self):
        # ukify fails: adopt stops, and the next boot still opens from the drive.
        r, rec, addon = self.run_u(form="name", first=True, pre="ukify() { echo no; return 1; }\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("ukify build of the addon failed", r.stdout)
        self.assertFalse(addon.exists())
        self.assertTrue(self.first_addon.exists())
        # It can't be removed: adopt says so and fails, its record unwritten.
        r, rec, addon = self.run_u(form="name", first=True, pre='rm() { [[ $* != *firstboot* ]] && command rm "$@"; }\n')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"couldn't remove {self.first_addon}", r.stdout)
        self.assertTrue(addon.exists())
        self.assertEqual(rec, "")

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_first_boot_addon_family_a_and_own(self):
        # Family A: kept (without it every boot asks), and said.
        r, rec, addon = self.run_u(form="name", secure=True, first=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=A", rec)
        self.assertTrue(self.first_addon.exists())
        self.assertIn(f"kept {self.first_addon}", r.stdout)
        self.assertNotIn("firstboot", self.luks_dir_text())
        # --luks-off after A, and before any adopt: gone, no initramfs remade.
        for then in ("luks_off; echo rc=$?\n", "command rm -rf $LUKS_DIR; luks_off; echo rc=$?\n"):
            with self.subTest(then=then):
                r, rec, _ = self.run_u(form="name", secure=True, first=True, then=then)
                self.assertIn("rc=0", r.stdout, r.stdout + r.stderr)
                self.assertNotIn("REMADE", r.stdout)
                self.assertFalse(self.first_addon.exists())
                self.assertFalse((self.t / "luks").exists(), r.stdout)
        # own: the TPM2 token opens the root, not the drive's key.
        (self.t / "SecureBoot").unlink()
        r, rec, _ = self.run_u(form="name", tokens=("systemd-tpm2",), first=True)
        self.assertIn("family=own", rec)
        self.assertFalse(self.first_addon.exists())

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_first_boot_addon_esp_not_mounted(self):
        # The ESP not at LK_U_ESP hides the one-off addon (here still to be
        # seen, so a removal would show): never taken for an absent one.
        kde, unmounted = "is_kdelinux() { true; }\n", "findmnt() { echo autofs; }\n"
        # --luks-off after family A, and before any adopt.
        for drop in ("", "command rm -rf $LUKS_DIR; "):
            with self.subTest(drop=drop):
                r, _, _ = self.run_u(form="name", secure=True, first=True, pre=kde,
                                     then=f"echo OFF; {drop}{unmounted}luks_off; echo rc=$?\n")
                off = r.stdout.split("OFF\n")[1]
                self.assertIn("rc=1", off, r.stdout + r.stderr)
                self.assertIn("the ESP isn't mounted at", off)
                self.assertNotIn("nothing to put back", off)
                self.assertTrue(self.first_addon.exists())
                self.assertEqual((self.t / "luks/luks-unlock").exists(), not drop)
        # Not KDE Linux, no family U: --luks-off asks nothing of /boot.
        r, _, _ = self.run_u(form="name", secure=True, pre="is_kdelinux() { false; }\n", then=f"{unmounted}luks_off; echo rc=$?\n")
        self.assertIn("rc=0", r.stdout, r.stdout + r.stderr)
        # Adopt, family A: said, in the record's reason or not.
        r, rec, _ = self.run_u(form="name", secure=True, first=True, pre=unmounted)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=A", rec)
        self.assertIn("if the bootstrap's one-off addon", r.stdout)
        self.assertNotIn("kept ", r.stdout)
        # own: stops, before its record.
        shutil.rmtree(self.t / "luks")
        (self.t / "SecureBoot").unlink()
        r, rec, _ = self.run_u(form="name", tokens=("systemd-tpm2",), first=True, pre=unmounted)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("ERR: the ESP isn't mounted at", r.stdout)
        self.assertEqual(rec, "")
        self.assertTrue(self.first_addon.exists())

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_first_boot_addon_luks_step_skipped(self):
        # BS1_LUKS=no: nothing changes, but the one-off addon is named.
        skip = "echo SKIP; BS1_LUKS=no; luks_adopt; echo rc=$?\n"
        for kde, first, pre, want in (("true", True, "", f"left {self.first_addon}"), ("true", False, "", ""),
                                      ("true", True, "findmnt() { echo autofs; }\n", "the ESP isn't mounted at"),
                                      ("false", True, "", "")):
            with self.subTest(kde=kde, first=first, pre=pre):
                self.first_addon.unlink(missing_ok=True)
                r, _, _ = self.run_u(form="name", secure=True, first=first, pre=f"is_kdelinux() {{ {kde}; }}\n{pre}", then=skip)
                said = r.stdout.split("SKIP\n")[1].splitlines()
                self.assertEqual((said[0], said[-1]), ("luks: skipped (BS1_LUKS=no)", "rc=0"), r.stdout + r.stderr)
                self.assertEqual(len(said), 3 if want else 2, said)
                self.assertIn(want, said[1])
                self.assertEqual(self.first_addon.exists(), first)

    def test_first_boot_addon_is_the_bootstraps(self):
        # One name and one command line in the two scripts.
        boot, luks = REPO / "testvm/realworld/kdelinux-bootstrap.sh", BS1 / "bs1-luks"
        name = re.search(r"(?m)^FIRST_REL=(\S+)$", boot.read_text()).group(1)
        self.assertIn(f"\nLK_U_FIRST_REL={name}\n", luks.read_text())
        self.assertNotIn(f"LK_U_ADDON_REL={name}", luks.read_text())
        key = re.search(r"(?m)^DRIVE_KEY=(\S+)$", boot.read_text()).group(1)
        out = []
        for f, fn, pre in ((boot, "first_args", f"DRIVE_KEY={key} UNLOCK=bs1-a100"),
                           (luks, "lk_u_args", f"LK_KEYSPEC={key}:LABEL=bs1-a100 LUKS_WAIT=30 LK_U_FORM=name")):
            r = subprocess.run(["bash", "-c", f"set -eu\n{pre}\n{bash_functions(f, fn)}\n{fn} {UUID}"], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            out.append(r.stdout)
        self.assertEqual(out[0], out[1])
        self.assertIn(f"rd.luks.key={UUID}=/backshot1/keys/disk-passphrase:LABEL=bs1-a100 ", out[0])

    def test_dispatch_and_off(self):
        t = (BS1 / "bs1-luks").read_text()
        self.assertLess(t.index("if declare -F is_kdelinux >/dev/null && is_kdelinux; then\n        lk_kdelinux"),
                        t.index("if declare -F is_sysupdate >/dev/null && is_sysupdate; then\n        lk_sysupdate"))
        off = t[t.index("\nluks_off() {"):]
        self.assertIn('if [[ $(lk_rec_field family) == U ]]; then gen=addon', off)
        self.assertIn('if [[ $gen == zfsbootmenu || $gen == addon ]]; then', off)
        self.assertIn("LK_U_ADDON_REL=loader/addons/bs1-luks.addon.efi", t)
        self.assertIn("LK_U_STUB=/usr/lib/systemd/boot/efi/addonx64.efi.stub", t)


class TestAdopt(Tmp):
    def test_layers(self):
        ms, keys = self.t / "etc.mstack.v", self.t / "keys"
        keys.mkdir()
        (keys / "ssh_host_ed25519_key.pub").write_text("ssh-ed25519 AAAA fixed\n")
        for v, key in ((V1, "ssh-ed25519 BBBB other\n"), (V2, "ssh-ed25519 AAAA fixed\n"), ("202611300000", None)):
            d = ms / f"etc_{v}.mstack/rw/data/ssh"
            d.mkdir(parents=True)
            if key:
                (d / "ssh_host_ed25519_key.pub").write_text(key)
        osrel = self.t / "os-release"
        osrel.write_text(f"ID=kde-linux\nIMAGE_VERSION={V2}\n")
        lib = bash_functions(BS1 / "bs1-adopt", "kdelinux_layers").replace("/etc/os-release", str(osrel))
        r = subprocess.run(["bash", "-c", f"set -eu\nkeys={keys}\nKDELINUX_MSTACK={ms}\n{lib}\nkdelinux_layers"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"version {V2}'s /etc layer", r.stdout)
        self.assertIn(f"version(s) {V1} 202611300000 have /etc layers", r.stderr)
        t = (BS1 / "bs1-adopt").read_text()
        self.assertIn("if is_kdelinux; then\n    echo \"== KDE Linux: each version's own /etc\"", t)
        self.assertLess(t.index("luks_adopt || exit 1"), t.index("    kdelinux_layers\n"))


class TestWiring(unittest.TestCase):
    def test_backup(self):
        t = (BS1 / "bs1-backup").read_text()
        self.assertIn('if [[ $(luks_rec family) == U && ! -f $(luks_rec esp)/$(luks_rec image) ]]; then', t)

    def test_verify(self):
        t = (BS1 / "bs1-verify").read_text()
        block = t[t.index('step "the slots and UKIs, against the baseline\'s"'):]
        self.assertLess(block.index("if is_kdelinux; then"), block.index("sysupdate_raw_same_as_backup\n"))
        self.assertIn('python3 "$SYSUPDATE_TOOL" kdelinux-check "$B/sysupdate.txt" "$O/sysupdate.txt"', block)
        self.assertIn('python3 "$SYSUPDATE_TOOL" record "$ATTEMPT/after.json"', block)

    def test_judge_staged(self):
        t = (BS1 / "backshot1").read_text()
        self.assertIn('cp "$here/../../holttest1d/judge.py" "$t/"', t)
        self.assertIn('scp -q "${OPTS[@]}" "$here/../../holttest1d/judge.py" "root@$HOST:$d/backshot1/"', t)
        self.assertIn('names.append(os.path.join(HERE, "..", "..", "holttest1d", "judge.py"))', (BS1 / "bs1-qemu.py").read_text())
        # judge.py imports only what the staged scripts may (bs1-tools verify's list, and copy
        # and functools, which re itself imports).
        mods = set(re.findall(r"(?m)^import (\w+)", JUDGE.read_text()))
        self.assertLessEqual(mods, {"base64", "copy", "functools", "hashlib", "json", "re", "sys"})


class TestAtimeProbe(unittest.TestCase):
    """bs1-qemu.py's access-time probe, looked for where the backup's tree
    has it: KDE Linux's tree is its btrfs top level (/system), so its
    /var/tmp, a subvolume in @system, is /@system/var/tmp in the snapshot
    (the K10 rehearsal of 2026-12-13 looked at /var/tmp and
    /system/@system/var/tmp, and found nothing)."""

    # bs1-backup --preflight on the rehearsal's KDE Linux (bs1-qemu.log).
    KDE_PREFLIGHT = ("17:27:44 would back up (path in the backup, from):\n"
                     "  /  <-  /system (btrfs)\n"
                     "  /@system/boot  <-  /boot (vfat)\n"
                     "17:27:49 unlocking at boot: drive: the backup drive's key opened every typed volume at this boot (family U)\n"
                     "  root drive\nUNLOCK=drive\n")

    @classmethod
    def setUpClass(cls):
        cls.Q = load("bs1_qemu_atime_under_test", BS1 / "bs1-qemu.py")

    def test_tree_map(self):
        self.assertEqual(self.Q.tree_map(self.KDE_PREFLIGHT), [("/", "/system"), ("/@system/boot", "/boot")])

    def test_kdelinux(self):
        pairs = self.Q.tree_map(self.KDE_PREFLIGHT)
        self.assertIsNone(self.Q.tree_path("var/tmp", pairs))
        self.assertEqual(self.Q.tree_path("system/@system/var/tmp", pairs), "@system/var/tmp")
        self.assertEqual(self.Q.tree_path("boot/EFI", pairs), "@system/boot/EFI")
        self.assertEqual(self.Q.tree_path("system", pairs), "")
        # Not /systemd: a FROM holds only its own subdirectories.
        self.assertIsNone(self.Q.tree_path("systemd/x", pairs))
        self.assertEqual(self.Q.probe_places(["var/tmp", "system/@system/var/tmp"], pairs),
                         ["var/tmp", "@system/var/tmp", "system/@system/var/tmp"])

    def test_kdelinux_probe_alt(self):
        # PROBE_ALT on KDE Linux's mounts: / is @system, the top level is at /system.
        import test_bs1_steamos
        mounts = [("/", "/dev/mapper/root", "/@system"), ("/system", "/dev/mapper/root", "/"), ("/boot", "/dev/nvme0n1p1", "/")]
        self.assertEqual(test_bs1_steamos.TestWiring("test_probe_alt").probe_alt(mounts, "/var/tmp"), "PROBE_ALT=/system/@system/var/tmp")

    def test_others_unchanged(self):
        # A plain system: the tree is the running system's paths.
        plain = self.Q.tree_map("  /  <-  / (ext4)\n  /boot/efi  <-  /boot/efi (vfat)\n  /home  <-  /home (btrfs)\n")
        self.assertEqual(self.Q.probe_places(["var/tmp"], plain), ["var/tmp"])
        # SteamOS: the plain path, then home's offload, both as they are.
        steamos = self.Q.tree_map("  /  <-  / (btrfs)\n  /home  <-  /home (ext4)\n  /var  <-  /var (ext4)\n")
        self.assertEqual(self.Q.probe_places(["var/tmp", "home/.steamos/offload/var/tmp"], steamos),
                         ["var/tmp", "home/.steamos/offload/var/tmp"])
        # ostree (/ from /sysroot): /var/tmp is in no FROM, so as it is, as before.
        ostree = self.Q.tree_map("  /  <-  /sysroot (btrfs)\n  /home  <-  /var/home (btrfs)\n")
        self.assertEqual(self.Q.probe_places(["var/tmp"], ostree), ["var/tmp"])
        self.assertEqual(self.Q.tree_path("var/home/x", ostree), "home/x")
        # No preflight lines: as they are.
        self.assertEqual(self.Q.probe_places(["var/tmp"], []), ["var/tmp"])

    def test_wired(self):
        q = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn("tree = tree_map(out)", q)
        self.assertIn("places = probe_places([probe_dir] + ([probe_alt] if probe_alt else []), tree)", q)
        # Taken from the preflight's output, before anything else reuses `out`.
        i = q.index('rc, out = root.show("bash /mnt/bs1-backup/backshot1/bs1-backup --preflight")')
        self.assertLess(i, q.index("tree = tree_map(out)"))
        self.assertNotIn("rc, out =", q[i + 10:q.index("tree = tree_map(out)")])


class TestMountDrive(unittest.TestCase):
    """bs1-qemu.py's mount_drive: the drive mounted once per boot.  The
    --adopted path mounted it, then unlock() mounted it again in the same
    boot; the stacked mount gave bs1-luks's findmnt --target two sources
    and LUKS (a)'s bs1-adopt refused ("this is unlabelled /dev/sda1
    /dev/sda1": the KDE rehearsal of 2026-12-13).  Fakes of mount,
    mountpoint and sleep; the stack's depth in a file."""

    FAKES = {
        # MOUNT_FAILS: how many tries fail first.
        "mount": '#!/bin/sh\necho "$*" >>"$FAKE/calls"\nn=$(wc -l <"$FAKE/calls")\n'
                 '[ "$n" -gt "${MOUNT_FAILS:-0}" ] || exit 32\necho x >>"$FAKE/stack"\n',
        "mountpoint": '#!/bin/sh\n[ -s "$FAKE/stack" ]\n',
        "sleep": "#!/bin/sh\nexit 0\n",
    }

    @classmethod
    def setUpClass(cls):
        cls.Q = load("bs1_qemu_mount_under_test", BS1 / "bs1-qemu.py")

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="bs1-mount-", dir=os.environ.get("TMPDIR") or None)
        self.addCleanup(shutil.rmtree, self.tmp)
        self.fake = os.path.join(self.tmp, "fake")
        os.makedirs(f"{self.fake}/bin")
        for name, text in self.FAKES.items():
            exe(f"{self.fake}/bin/{name}", text)
        self.at = os.path.join(self.tmp, "mnt")

    def sh(self, fails=0):
        env = {**os.environ, "FAKE": self.fake, "MOUNT_FAILS": str(fails), "PATH": f"{self.fake}/bin:{os.environ['PATH']}"}
        return subprocess.run(["sh", "-c", self.Q.mount_drive_cmd(at=self.at)], env=env).returncode

    def read(self, name):
        try:
            with open(f"{self.fake}/{name}") as f:
                return f.read().splitlines()
        except FileNotFoundError:
            return []

    def test_mounted_once_per_boot(self):
        self.assertEqual(self.sh(), 0)
        self.assertEqual(self.sh(), 0)
        self.assertEqual(self.sh(), 0)
        self.assertEqual(self.read("calls"), [f"-t ext4 LABEL=BKOBACKUPA {self.at}"])
        self.assertEqual(len(self.read("stack")), 1, "a mount stacked on the drive's")
        self.assertTrue(os.path.isdir(self.at))

    def test_retries_until_it_shows(self):
        self.assertEqual(self.sh(fails=3), 0)
        self.assertEqual(len(self.read("calls")), 4)
        self.assertEqual(len(self.read("stack")), 1)

    def test_never_shows(self):
        self.assertNotEqual(self.sh(fails=99), 0)
        self.assertEqual(len(self.read("calls")), 15)
        self.assertEqual(self.read("stack"), [])

    def test_wired(self):
        q = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn("    mount_drive = mount_drive_cmd()\n", q)
        # The only retrying mount is mount_drive_cmd's.
        self.assertEqual(q.count("do mount -t ext4 LABEL="), 1)


class LkSecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """bs1-luks's lk_secure_boot (bs1-adopt on KDE Linux): true on, false
    (1) off, and 2, saying why, for a variable it can't read, never off: off
    would make family U's unsigned addon, which systemd-stub won't load under
    Secure Boot.  Read whole, as uutils' od can."""

    def sb_body(self):
        return bash_functions(BS1 / "bs1-luks", "lk_secure_boot")

    def sb_run(self, v, first):
        script = ('set -uo pipefail\nlk_err() { echo "bs1-adopt: $*" >&2; }\n' + self.sb_body()
                  + f"\nLK_SECUREBOOT='{v}'\n" + (f"PATH='{first}':$PATH\n" if first else "")
                  + 'rc=0; lk_secure_boot || rc=$?\n'
                  + 'case $rc in 0) echo on ;; 1) echo off ;; 2) exit 3 ;; *) echo "rc $rc"; exit 4 ;; esac\n')
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=60)

    def test_sb_wired(self):
        t = (BS1 / "bs1-luks").read_text()
        self.assertIn(f"\nLK_SECUREBOOT=/sys/firmware/efi/efivars/{shtools.SB_NAME}\n", t)
        self.assertEqual(t.count("SecureBoot-"), 1)


class LkSecureBootFamily(TestLuks):
    """lk_kdelinux with the Secure Boot variable read as uutils' od can, and
    refusing, nothing changed, when it can't be read."""
    # TestLuks's own tests aren't run again here.
    for _n in [n for n in vars(TestLuks) if n.startswith("test_")]:
        locals()[_n] = None
    del _n

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_uutils_od(self):
        # (Only the variable: lk_pe_section skips in the addon, a regular file.)
        shtools.uutils_od(self.bin, only=str(self.t / "SecureBoot"))
        r, rec, addon = self.run_u(secure=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=A", rec)
        self.assertIn("Secure Boot is on", rec)
        self.assertFalse(addon.exists())
        (self.t / "SecureBoot").write_bytes(shtools.SB_OFF)
        r, rec, addon = self.run_u()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("family=U", rec)

    @unittest.skipUnless(BASH44, "bs1-luks needs bash 4.4 or newer")
    def test_unreadable_refused(self):
        (self.t / "SecureBoot").mkdir()
        r, rec, addon = self.run_u()
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("ERR: can't read", r.stdout)
        self.assertEqual(rec, "")
        self.assertFalse(addon.exists())
        self.assertFalse((self.t / "luks").exists())


if __name__ == "__main__":
    unittest.main()
