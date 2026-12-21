"""Bazzite B8: BackShot1's bs1-ostree (the preflight's refusals, the
deployments record's lines, the link counts, the rollback boot's check) on
fake inputs.  No VM, no root, no ostree."""

import importlib.machinery
import importlib.util
import json
import os
import shutil
import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock
import sys

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path.insert(0, str(TESTS))

CSUM = "10e6a37f" * 8
DEP0 = f"ostree/deploy/default/deploy/{CSUM}.0"
DEP1 = f"ostree/deploy/default/deploy/{CSUM}.1"


def load_tool():
    loader = importlib.machinery.SourceFileLoader("bs1_ostree_under_test",
                                                  str(TESTVM / "realworld" / "backshot1" / "bs1-ostree"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


T = load_tool()


def dep(serial, booted=False, staged=False, pinned=False):
    return {"checksum": CSUM, "serial": serial, "booted": booted, "staged": staged, "pinned": pinned,
            "container-image-reference": "ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44",
            "container-image-reference-digest": "sha256:c5e9"}


SOURCES = [
    {"path": "/", "from": "/sysroot", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/root"},
    {"path": "/boot", "from": "/boot", "device": "vda2", "fstype": "ext4", "source": "/dev/vda2", "subvol": None},
    {"path": "/home", "from": "/var/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/home"},
    {"path": "/var", "from": "/var", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/var"},
]
LISTING = "ID 256 gen 113 top level 5 path <FS_TREE>/var\nID 257 gen 88 top level 5 path <FS_TREE>/home\nID 258 gen 113 top level 5 path <FS_TREE>/root\n"


class TestPreflight(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps({"storage": {"backup_sources": SOURCES}}))

    def problems(self, deps, transaction=None, listing=LISTING):
        return T.preflight(str(self.layout), {"transaction": transaction, "deployments": deps}, {"/sysroot": listing})

    def test_clean(self):
        self.assertEqual(self.problems([dep(1, booted=True), dep(0)]), [])

    def test_staged(self):
        p = self.problems([dep(2, staged=True), dep(1, booted=True), dep(0)])
        self.assertEqual(len(p), 2, p)
        self.assertIn(f"deployment {CSUM}.2 is staged", p[0])
        self.assertIn(f"{CSUM}.2 is pending: the next boot starts it, not the booted {CSUM}.1", p[1])

    def test_pending(self):
        p = self.problems([dep(2), dep(1, booted=True)])
        self.assertEqual(len(p), 1)
        self.assertIn("is pending", p[0])

    def test_transaction(self):
        p = self.problems([dep(1, booted=True)], transaction=["upgrade", "rpm-ostree upgrade", "/org/x"])
        self.assertIn("an rpm-ostree transaction is running", p[0])

    def test_unmounted_subvolume(self):
        p = self.problems([dep(1, booted=True)], listing=LISTING + "ID 260 gen 9 top level 5 path <FS_TREE>/snapshots\n")
        self.assertEqual(p, ["btrfs subvolume snapshots on vda3 isn't mounted, so it wouldn't be backed up"])

    def test_nested_subvolume_is_in_the_backup(self):
        p = self.problems([dep(1, booted=True)], listing=LISTING + "ID 261 gen 9 top level 256 path <FS_TREE>/var/lib/machines\n")
        self.assertEqual(p, [])

    def test_nested_subvolume_under_another_mount_is_refused(self):
        # root/var/x would be at /var/x, where subvol var is mounted: not in the tree.
        p = self.problems([dep(1, booted=True)], listing=LISTING + "ID 262 gen 9 top level 258 path <FS_TREE>/root/var/x\n")
        self.assertEqual(p, ["btrfs subvolume root/var/x on vda3 is where another mount covers it, so it wouldn't be backed up"])
        # root/etc/x is at /etc/x, which no mount covers.
        p = self.problems([dep(1, booted=True)], listing=LISTING + "ID 262 gen 9 top level 258 path <FS_TREE>/root/etc/x\n")
        self.assertEqual(p, [])

    def test_listing_fails(self):
        p = self.problems([dep(1, booted=True)], listing=None)
        self.assertEqual(p, ["btrfs subvolume list -a /sysroot failed"])

    def test_top_level_mounted_holds_all(self):
        top = [dict(SOURCES[0], subvol="/")]
        self.layout.write_text(json.dumps({"storage": {"backup_sources": top}}))
        p = self.problems([dep(1, booted=True)], listing=LISTING + "ID 260 gen 9 top level 5 path <FS_TREE>/snapshots\n")
        self.assertEqual(p, [])


class TestPreflightMain(unittest.TestCase):
    """A preflight that breaks is a failure (exit 2, with the reason), never
    an empty list of problems: bs1-backup reads the exit status too."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps({"storage": {"backup_sources": SOURCES}}))

    def run_main(self, rpm_status, listing=LISTING):
        def fake_out(cmd):
            return rpm_status if cmd[0] == "rpm-ostree" else listing
        buf = io.StringIO()
        with mock.patch.object(T, "out", fake_out), contextlib.redirect_stdout(buf):
            rc = T.main(["preflight", str(self.layout)])
        return rc, buf.getvalue()

    def test_clean(self):
        self.assertEqual(self.run_main(json.dumps({"deployments": [dep(1, booted=True)]})), (0, ""))

    def test_refusal(self):
        rc, text = self.run_main(json.dumps({"deployments": [dep(2, staged=True), dep(1, booted=True)]}))
        self.assertEqual(rc, 1)
        self.assertIn("is staged", text)

    def test_malformed_status(self):
        rc, text = self.run_main("{not json")
        self.assertEqual(rc, 2)
        self.assertIn("couldn't tell: JSONDecodeError", text)

    def test_status_not_an_object(self):
        rc, text = self.run_main("[]")
        self.assertEqual(rc, 2)
        self.assertIn("couldn't tell", text)

    def test_layout_without_storage(self):
        self.layout.write_text("{}")
        rc, text = self.run_main(json.dumps({"deployments": [dep(1, booted=True)]}))
        self.assertEqual(rc, 2)
        self.assertIn("couldn't tell: KeyError", text)

    def test_no_layout(self):
        self.layout.unlink()
        rc, text = self.run_main(json.dumps({"deployments": [dep(1, booted=True)]}))
        self.assertEqual((rc, "FileNotFoundError" in text), (2, True))


class TestRpmOstree(unittest.TestCase):
    def test_lines_leave_booted_out(self):
        a = T.rpm_ostree_lines({"deployments": [dep(1, booted=True), dep(0)]})
        b = T.rpm_ostree_lines({"deployments": [dep(1), dep(0, booted=True)]})
        self.assertEqual(a, b)
        self.assertEqual(a[0], f"rpm-ostree {CSUM}.1 staged=no pinned=no image=ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44 digest=sha256:c5e9")


class TestLinks(unittest.TestCase):
    def test_histogram(self):
        t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, t)
        (t / "ostree" / "repo").mkdir(parents=True)
        (t / "a").write_text("x")
        os.link(t / "a", t / "ostree" / "repo" / "a1")
        os.link(t / "a", t / "ostree" / "repo" / "a2")
        (t / "b").write_text("y")
        (t / "c").symlink_to("b")
        self.assertEqual(T.links(str(t)), [". multi-link-inodes 1", ". nlink 3 files 3"])

    def test_nested_subvolume_has_its_own_label(self):
        # A subvolume nested in a source (var/lib/machines, a fake st_dev
        # here) is counted on its own: load makes it a subvolume again from
        # the dump's list, so the restored tree has the same label.
        t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, t)
        (t / "var" / "lib" / "machines").mkdir(parents=True)
        (t / "var" / "a").write_text("x")
        os.link(t / "var" / "a", t / "var" / "a1")
        (t / "var" / "lib" / "machines" / "m").write_text("y")
        os.link(t / "var" / "lib" / "machines" / "m", t / "var" / "lib" / "machines" / "m1")
        nested = str(t / "var" / "lib" / "machines")
        real = os.lstat

        def fake(p):
            r = real(p)
            if str(p) == nested or str(p).startswith(nested + "/"):
                f = list(r)
                f[2] = r.st_dev + 1  # st_dev
                return os.stat_result(f)
            return r
        with mock.patch.object(T.os, "lstat", fake):
            self.assertEqual(T.links(str(t)), [". multi-link-inodes 1", ". nlink 2 files 2",
                                               "var/lib/machines multi-link-inodes 1", "var/lib/machines nlink 2 files 2"])

    def test_kargs(self):
        self.assertEqual(T.kargs("BOOT_IMAGE=(hd1,gpt2)/ostree/x/vmlinuz ostree=/o rw\n"), "ostree=/o rw")


BASELINE = f"""booted {DEP1}
default {DEP1}
deployment {DEP0} hostname=kinoite44
deployment {DEP1} hostname=kinoite44
entry ostree-1.conf {DEP0} options=ostree=/ostree/boot.1/default/b/1 root=UUID=x rw
entry ostree-2.conf {DEP1} options=ostree=/ostree/boot.1/default/b/0 root=UUID=x rw bko.rollback=1
selinux Enforcing
rpm-ostree {CSUM}.1 staged=no pinned=no image=i digest=d
rpm-ostree {CSUM}.0 staged=no pinned=no image=i digest=d
"""
RPM = [f"{CSUM}.1 staged=no pinned=no image=i digest=d", f"{CSUM}.0 staged=no pinned=no image=i digest=d"]


class TestBootCheck(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.base = self.t / "deployments.txt"
        self.base.write_text(BASELINE)

    def check(self, booted, cmdline, **kw):
        args = dict(hostname="kinoite44", selinux="Enforcing", rpm=RPM, root_fs=["overlay", "composefs"])
        args.update(kw)
        return T.boot_check(str(self.base), booted, "BOOT_IMAGE=(hd0,gpt2)/ostree/x/vmlinuz " + cmdline, **args)

    def test_rollback(self):
        kind, lines, ok = self.check(DEP0, "ostree=/ostree/boot.1/default/b/1 root=UUID=x rw")
        self.assertEqual(kind, "rollback")
        self.assertTrue(ok, lines)

    def test_default(self):
        kind, _, ok = self.check(DEP1, "ostree=/ostree/boot.1/default/b/0 root=UUID=x rw bko.rollback=1")
        self.assertEqual((kind, ok), ("default", True))

    def test_wrong_kargs(self):
        # The rollback booted with the default's kargs: not what its entry says.
        kind, lines, ok = self.check(DEP0, "ostree=/ostree/boot.1/default/b/1 root=UUID=x rw bko.rollback=1")
        self.assertEqual(kind, "rollback")
        self.assertFalse(ok)
        self.assertTrue(any("FAIL  the kernel command line" in ln for ln in lines))

    def test_unknown_deployment(self):
        kind, lines, ok = self.check("ostree/deploy/default/deploy/ffff.0", "ostree=/x")
        self.assertEqual(kind, "unknown")
        self.assertFalse(ok)

    def test_hostname_selinux_root_and_rpm(self):
        _, lines, ok = self.check(DEP0, "ostree=/ostree/boot.1/default/b/1 root=UUID=x rw", hostname="bazzite",
                                  selinux="Permissive", root_fs=["btrfs", "/dev/vda3[/root]"], rpm=RPM + ["x.2 staged=yes"])
        self.assertFalse(ok)
        self.assertEqual(sum(1 for ln in lines if ln.startswith("  FAIL")), 4, lines)

    def test_no_hostname_recorded(self):
        self.base.write_text(BASELINE.replace(f"{DEP0} hostname=kinoite44", f"{DEP0} hostname=-"))
        _, lines, ok = self.check(DEP0, "ostree=/ostree/boot.1/default/b/1 root=UUID=x rw", hostname="fedora")
        self.assertTrue(ok, lines)
        self.assertFalse(any("hostname" in ln for ln in lines))


# openKylin (docs/design/openkylin-custom.md, 8.2): no rpm-ostree, getenforce
# or bootupd; `ostree admin status`, Debian's grubenv, / the deployment's
# directory on the physical root.
OKY0 = f"ostree/deploy/openkylin/deploy/{CSUM}.0"
OKY1 = f"ostree/deploy/openkylin/deploy/{CSUM}.1"
CSUM2 = "5b2c0d1e" * 8
REF = "    origin refspec: openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n"
ADMIN = f"* openkylin {CSUM}.1\n{REF}  openkylin {CSUM}.0 (rollback)\n{REF}"
ADMIN_ROLLBACK_BOOTED = f"  openkylin {CSUM}.1 (pending)\n{REF}* openkylin {CSUM}.0\n{REF}"
ADMIN_STAGED = f"  openkylin {CSUM2}.0 (staged)\n{REF}* openkylin {CSUM}.1\n{REF}  openkylin {CSUM}.0 (rollback)\n{REF}"
ADMIN_PENDING = f"  openkylin {CSUM2}.0 (pending)\n{REF}* openkylin {CSUM}.1\n{REF}"
# The custom layout's sources (XFS root, btrfs /data at its top level).
OKY_SOURCES = [
    {"path": "/", "from": "/sysroot", "device": "nvme0n1p3", "fstype": "xfs", "source": "/dev/nvme0n1p3", "subvol": None},
    {"path": "/data", "from": "/data", "device": "nvme0n1p5", "fstype": "btrfs", "source": "/dev/nvme0n1p5", "subvol": "/"},
]


def fake_run(answers, calls=None):
    """subprocess.run for bs1-ostree: ANSWERS maps a command's first word to
    its output (a tool missing if absent: FileNotFoundError)."""
    def run(cmd, **kw):
        if calls is not None:
            calls.append(cmd)
        if cmd[0] not in answers:
            raise FileNotFoundError(cmd[0])
        a = answers[cmd[0]]
        a = a(cmd) if callable(a) else a
        return T.subprocess.CompletedProcess(cmd, 0 if a is not None else 1, a or "", "")
    return run


class TestIsOpenKylin(unittest.TestCase):
    def test_os_release_and_ostree_booted(self):
        t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, t)
        rel, flag = t / "os-release", t / "ostree-booted"
        rel.write_text('NAME="openKylin"\nID=openkylin\nVERSION_ID="3.0"\n')
        self.assertFalse(T.is_openkylin(str(rel), str(flag)))
        flag.write_text("")
        self.assertTrue(T.is_openkylin(str(rel), str(flag)))
        for text in ('ID="openkylin"\n', "ID='openkylin'\n"):
            rel.write_text(text)
            self.assertTrue(T.is_openkylin(str(rel), str(flag)), text)
        for text in ("ID=fedora\nID_LIKE=openkylin\n", "ID=kylin\n", ""):
            rel.write_text(text)
            self.assertFalse(T.is_openkylin(str(rel), str(flag)), text)
        rel.unlink()
        self.assertFalse(T.is_openkylin(str(rel), str(flag)))


class TestOpenKylinPreflight(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps({"storage": {"backup_sources": OKY_SOURCES}}))

    def problems(self, admin, listing=""):
        return T.preflight(str(self.layout), None, {"/data": listing}, openkylin=True, admin=admin)

    def test_clean(self):
        self.assertEqual(self.problems(ADMIN), [])

    def test_staged(self):
        p = self.problems(ADMIN_STAGED)
        self.assertEqual(p, [f"deployment {CSUM2}.0 is staged: its etc and boot entry wait for the next shutdown",
                             f"deployment {CSUM2}.0 is pending: the next boot starts it, not the booted {CSUM}.1"])

    def test_pending(self):
        self.assertEqual(self.problems(ADMIN_PENDING),
                         [f"deployment {CSUM2}.0 is pending: the next boot starts it, not the booted {CSUM}.1"])
        # A rollback booted by hand: the default is still the next boot's.
        p = self.problems(ADMIN_ROLLBACK_BOOTED)
        self.assertEqual(p, [f"deployment {CSUM}.1 is pending: the next boot starts it, not the booted {CSUM}.0"])

    def test_unreadable_or_failed(self):
        with mock.patch.object(T, "out", lambda cmd: None):
            self.assertEqual(self.problems(None), ["ostree admin status failed"])
        p = self.problems("No deployments.\n")
        self.assertEqual(len(p), 1)
        self.assertIn("ostree admin status lists no deployment bs1-ostree can read: No deployments.", p[0])

    def test_btrfs_data_subvolume(self):
        # /data's top level is mounted: a subvolume in it is in the backup.
        self.assertEqual(self.problems(ADMIN, "ID 256 gen 9 top level 5 path snaps\n"), [])

    def test_main_without_rpm_ostree(self):
        # The command as bs1-backup runs it: rpm-ostree and getenforce not
        # installed, ostree and btrfs answer.
        calls = []
        run = fake_run({"ostree": ADMIN, "btrfs": ""}, calls)
        buf = io.StringIO()
        with mock.patch.object(T.subprocess, "run", run), mock.patch.object(T, "is_openkylin", lambda: True), \
                contextlib.redirect_stdout(buf):
            rc = T.main(["preflight", str(self.layout)])
        self.assertEqual((rc, buf.getvalue()), (0, ""))
        self.assertEqual([c[0] for c in calls], ["ostree", "btrfs"])
        buf = io.StringIO()
        with mock.patch.object(T.subprocess, "run", fake_run({"ostree": ADMIN_STAGED, "btrfs": ""})), \
                mock.patch.object(T, "is_openkylin", lambda: True), contextlib.redirect_stdout(buf):
            rc = T.main(["preflight", str(self.layout)])
        self.assertEqual(rc, 1)
        self.assertIn("is staged", buf.getvalue())
        # Elsewhere rpm-ostree missing is still "couldn't tell".
        buf = io.StringIO()
        with mock.patch.object(T.subprocess, "run", fake_run({"ostree": ADMIN, "btrfs": ""})), \
                mock.patch.object(T, "is_openkylin", lambda: False), contextlib.redirect_stdout(buf):
            rc = T.main(["preflight", str(self.layout)])
        self.assertEqual(rc, 2)
        self.assertIn("couldn't tell: MissingTool: rpm-ostree is not installed", buf.getvalue())


class TestOpenKylinRecord(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        import test_ostree_paths
        test_ostree_paths.openkylin(self.t)
        self.cmdline = (f"BOOT_IMAGE=/ostree/openkylin-x/vmlinuz root=UUID=r rw "
                        f"ostree=/ostree/boot.0/openkylin/{test_ostree_paths.BOOTCSUM}/0 quiet splash\n")

    def record(self, answers, openkylin=True):
        calls = []
        with mock.patch.object(T.subprocess, "run", fake_run(answers, calls)), \
                mock.patch.object(T, "is_openkylin", lambda: openkylin):
            return T.record(str(self.t), self.cmdline, openkylin=openkylin), calls

    ANSWERS = {"lsattr": lambda c: f"----i---------e------- {c[-1]}\n", "ostree": ADMIN, "findmnt": "xfs\n"}

    def test_no_getenforce_and_debians_grubenv(self):
        (self.t / "boot" / "grub").mkdir()
        (self.t / "boot" / "grub" / "grubenv").write_text("# GRUB Environment Block\n")
        lines, calls = self.record(dict(self.ANSWERS, **{"grub-editenv": "saved_entry=0\nnext_entry=\n"}))
        self.assertEqual(lines, [
            f"booted {OKY1}", f"default {OKY1}",
            f"deployment {OKY0} hostname=-", f"deployment {OKY1} hostname=-",
            f"entry ostree-1.conf {OKY0} options=root=UUID=r rw ostree=/ostree/boot.0/openkylin/{'1cc09936' * 8}/1",
            f"entry ostree-2.conf {OKY1} options=root=UUID=r rw ostree=/ostree/boot.0/openkylin/{'1cc09936' * 8}/0",
            "loader loader.0", f"cmdline {T.kargs(self.cmdline)}",
            "selinux -", "bootupd-state -", "bootupctl -",
            "grubenv saved_entry=0", "grubenv next_entry=",
            f"lsattr {OKY0} ----i---------e-------", f"lsattr {OKY1} ----i---------e-------",
        ] + [f"status {s}" for s in ADMIN.splitlines()] + ["rootfs xfs"])
        self.assertIn(["grub-editenv", str(self.t / "boot" / "grub" / "grubenv"), "list"], calls)
        self.assertIn(["findmnt", "-rno", "FSTYPE", "-M", str(self.t)], calls)
        self.assertNotIn("grub2-editenv", [c[0] for c in calls])

    def test_no_grubenv_at_all(self):
        # Neither Debian's grubenv nor grub2-editenv: no grubenv lines.
        lines, calls = self.record(dict(self.ANSWERS, findmnt="ext4\n"))
        self.assertFalse(any(ln.startswith("grubenv ") for ln in lines))
        self.assertEqual(lines[-1], "rootfs ext4")
        self.assertIn("grub2-editenv", [c[0] for c in calls])

    def test_elsewhere_unchanged(self):
        # Not openKylin: getenforce missing stops the record (exit 2), no
        # rootfs line, Fedora's grubenv.
        with self.assertRaises(T.MissingTool):
            self.record(self.ANSWERS, openkylin=False)
        ans = dict(self.ANSWERS, **{"getenforce": "Enforcing\n", "rpm-ostree": '{"deployments": []}', "grub2-editenv": "a=1\n"})
        (self.t / "boot" / "grub").mkdir()
        (self.t / "boot" / "grub" / "grubenv").write_text("")
        lines, calls = self.record(ans, openkylin=False)
        self.assertIn("grubenv a=1", lines)
        self.assertNotIn("grub-editenv", [c[0] for c in calls])
        self.assertFalse(any(ln.startswith("rootfs ") for ln in lines))


OKY_BASELINE = f"""booted {OKY1}
default {OKY1}
deployment {OKY0} hostname=openkylin
deployment {OKY1} hostname=openkylin
entry ostree-1.conf {OKY0} options=root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/1
entry ostree-2.conf {OKY1} options=root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/0
selinux -
""" + "".join(f"status {s}\n" for s in ADMIN.splitlines()) + "rootfs xfs\n"


class TestOpenKylinBootCheck(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.base = self.t / "deployments.txt"
        self.base.write_text(OKY_BASELINE)
        # /boot/grub as the install leaves it: an empty grubenv, no custom.cfg.
        self.grub = self.t / "grub"
        self.grub.mkdir()
        (self.grub / "grubenv").write_text("# GRUB Environment Block\n" + "#" * 999)

    def check(self, booted, n, root_fs=None, admin=ADMIN, extra="", **kw):
        args = dict(hostname="openkylin", selinux="-", openkylin=True, admin=admin, grub=str(self.grub),
                    root_fs=root_fs if root_fs is not None else ["xfs", f"/{booted}"])
        args.update(kw)
        return T.boot_check(str(self.base), booted,
                            f"BOOT_IMAGE=/ostree/x/vmlinuz root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/{n}{extra}", **args)

    def test_default_and_rollback_on_xfs(self):
        kind, lines, ok = self.check(OKY1, 0)
        self.assertEqual((kind, ok), ("default", True), lines)
        self.assertIn(f"  ok    / is the booted deployment on the baseline's physical root (xfs /{OKY1}): xfs /{OKY1}", lines)
        self.assertIn("  ok    ostree's deployments are the baseline's: none staged or new", lines)
        self.assertFalse(any("composefs" in ln or "rpm-ostree" in ln for ln in lines), lines)
        kind, lines, ok = self.check(OKY0, 1, admin=ADMIN_ROLLBACK_BOOTED)
        self.assertEqual((kind, ok), ("rollback", True), lines)

    def test_ext4_root(self):
        # The default (LUKS/LVM) layout's root is ext4.
        self.base.write_text(OKY_BASELINE.replace("rootfs xfs", "rootfs ext4"))
        _, lines, ok = self.check(OKY1, 0, root_fs=["ext4", f"/{OKY1}"])
        self.assertTrue(ok, lines)
        _, lines, ok = self.check(OKY1, 0, root_fs=["xfs", f"/{OKY1}"])
        self.assertFalse(ok)
        self.assertEqual(sum(1 for ln in lines if ln.startswith("  FAIL")), 1, lines)

    def test_wrong_deployment_or_composefs(self):
        # / is the other deployment's directory, or not a bind of the
        # physical root at all.
        for fs in (["xfs", f"/{OKY0}"], ["overlay", "composefs"], ["xfs", "/"], []):
            _, lines, ok = self.check(OKY1, 0, root_fs=fs)
            self.assertFalse(ok, fs)
            self.assertTrue(any(ln.startswith("  FAIL  / is the booted deployment") for ln in lines), (fs, lines))

    def test_no_rootfs_in_the_baseline(self):
        self.base.write_text(OKY_BASELINE.replace("rootfs xfs\n", ""))
        _, lines, ok = self.check(OKY1, 0)
        self.assertFalse(ok)
        self.assertIn(f"  FAIL  / is the booted deployment on the baseline's physical root (- /{OKY1}): xfs /{OKY1}", lines)

    def test_staged_or_new_deployment(self):
        # "": ostree admin status failed (out's None).
        for admin in (ADMIN_STAGED, f"* openkylin {CSUM}.1\n{REF}", ""):
            _, lines, ok = self.check(OKY1, 0, admin=admin)
            self.assertFalse(ok, admin)
            self.assertIn("  FAIL  ostree's deployments are the baseline's: none staged or new", lines)

    def test_reads_findmnt_and_admin_status(self):
        calls = []
        run = fake_run({"findmnt": f"xfs /{OKY1}\n", "ostree": ADMIN}, calls)
        with mock.patch.object(T.subprocess, "run", run), mock.patch.object(T, "is_openkylin", lambda: True):
            _, lines, ok = T.boot_check(str(self.base), OKY1, "root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/0",
                                        hostname="openkylin", grub=str(self.grub))
        self.assertTrue(ok, lines)
        self.assertEqual(sorted(c[0] for c in calls), ["findmnt", "getenforce", "ostree"])
        self.assertIn(["findmnt", "-rno", "FSTYPE,FSROOT", "/"], calls)

    # The A100's baseline (openkylin-3.0-20261220-183353): GRUB's own words
    # after the BLS entry's options.
    GRUB_WORDS = " quiet splash loglevel=0 psi=1 resume=UUID=e9e5"

    def with_cmdline(self):
        self.base.write_text(OKY_BASELINE + f"cmdline root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/0{self.GRUB_WORDS}\n")

    def test_grubs_words_after_the_entrys_options(self):
        """The default's and the rollback's command lines are each entry's
        options, then the words GRUB added at the baseline's boot."""
        self.with_cmdline()
        kind, lines, ok = self.check(OKY1, 0, extra=self.GRUB_WORDS)
        self.assertEqual((kind, ok), ("default", True), lines)
        self.assertIn("  ok    the kernel command line is its BLS entry's from the baseline, then GRUB's words as at the "
                      "baseline's boot (quiet splash loglevel=0 psi=1 resume=UUID=e9e5): root=UUID=r rw "
                      f"ostree=/ostree/boot.0/openkylin/b/0{self.GRUB_WORDS}", lines)
        kind, lines, ok = self.check(OKY0, 1, admin=ADMIN_ROLLBACK_BOOTED, extra=self.GRUB_WORDS)
        self.assertEqual((kind, ok), ("rollback", True), lines)
        self.assertIn(f"  ok    ostree admin status marks the same deployment booted: {CSUM}.0", lines)
        # Without them, with others, in another order, or kybackup's mode word kept.
        for extra in ("", " quiet splash", self.GRUB_WORDS + " factory-restore", " splash quiet loglevel=0 psi=1 resume=UUID=e9e5"):
            _, lines, ok = self.check(OKY0, 1, admin=ADMIN_ROLLBACK_BOOTED, extra=extra)
            self.assertFalse(ok, extra)
            self.assertEqual([ln for ln in lines if ln.startswith("  FAIL")][0][:39], "  FAIL  the kernel command line is its ", lines)

    def test_baseline_cmdline_not_the_entrys(self):
        # A baseline whose command line doesn't start with its entry's
        # options: the exact comparison, as before.
        self.base.write_text(OKY_BASELINE + "cmdline quiet root=UUID=r rw ostree=/ostree/boot.0/openkylin/b/0\n")
        _, lines, ok = self.check(OKY1, 0)
        self.assertTrue(ok, lines)
        _, lines, ok = self.check(OKY1, 0, extra=" quiet")
        self.assertFalse(ok)
        self.assertIn("  FAIL  the kernel command line is its BLS entry's from the baseline: root=UUID=r rw "
                      "ostree=/ostree/boot.0/openkylin/b/0 quiet", lines)

    def test_not_elsewhere(self):
        # Fedora's ostree: the exact comparison still, whatever the baseline's cmdline.
        base = BASELINE + "cmdline ostree=/ostree/boot.1/default/b/0 root=UUID=x rw bko.rollback=1 quiet\n"
        self.base.write_text(base)
        _, lines, ok = T.boot_check(str(self.base), DEP0, "ostree=/ostree/boot.1/default/b/1 root=UUID=x rw quiet",
                                    hostname="kinoite44", selinux="Enforcing", rpm=RPM, root_fs=["overlay", "composefs"],
                                    openkylin=False)
        self.assertFalse(ok)
        self.assertFalse(any("GRUB's words" in ln or "reboot-other" in ln or "marks the same" in ln for ln in lines), lines)

    def test_admin_status_marks_another(self):
        _, lines, ok = self.check(OKY1, 0, admin=ADMIN_ROLLBACK_BOOTED)
        self.assertFalse(ok)
        self.assertIn(f"  FAIL  ostree admin status marks the same deployment booted: {CSUM}.0", lines)
        _, lines, ok = self.check(OKY1, 0, admin=ADMIN.replace("* ", "  "))
        self.assertIn("  FAIL  ostree admin status marks the same deployment booted: none", lines)

    def test_reboot_others_leftovers(self):
        """Its custom.cfg, or a next_entry the baseline lacked (reboot-other's,
        or the empty one GRUB leaves), fail; another's custom.cfg doesn't."""
        ok_line = "  ok    /boot/grub has nothing of backshot1 reboot-other's left"
        _, lines, ok = self.check(OKY1, 0)
        self.assertIn(ok_line, lines)
        (self.grub / "custom.cfg").write_text("# bko-bs1: one boot of /sysroot/x.0 (backshot1 reboot-other)\nmenuentry x {\n}\n")
        _, lines, ok = self.check(OKY1, 0)
        self.assertFalse(ok)
        self.assertIn(f"  FAIL  /boot/grub has nothing of backshot1 reboot-other's left: {self.grub}/custom.cfg "
                      "(reboot-other's) (backshot1 reboot-other --undo)", lines)
        (self.grub / "custom.cfg").write_text("menuentry mine {\n}\n")
        _, lines, ok = self.check(OKY1, 0)
        self.assertTrue(ok, lines)
        for env in ("next_entry=\n", "next_entry=bko-bs1-rollback\n"):
            (self.grub / "grubenv").write_text("# GRUB Environment Block\n" + env + "#" * (999 - len(env)))
            _, lines, ok = self.check(OKY1, 0)
            self.assertFalse(ok, env)
            self.assertIn(f"  FAIL  /boot/grub has nothing of backshot1 reboot-other's left: {self.grub}/grubenv's "
                          f"{env.strip()} (the baseline's: none) (backshot1 reboot-other --undo)", lines)
        # One the baseline had too.
        self.base.write_text(OKY_BASELINE + "grubenv next_entry=bko-bs1-rollback\n")
        _, lines, ok = self.check(OKY1, 0)
        self.assertTrue(ok, lines)


if __name__ == "__main__":
    unittest.main()
