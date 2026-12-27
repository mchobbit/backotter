"""SteamOS 3 S9: BackShot1 on SteamOS's A/B slots (docs/design/steamos.md)
on a fake dump: bs1-steamos's preflight refusals, its record of the two
slots and its boot check; bs1-manifest's STEAMOS rules (strict rootfs, the
/etc upper as etc/, home's offload, steamcl and GRUB held without regard to
case, the boot records' keys); bs1-common's eight-path tree from
backup_sources' by-partlabel mount hints; bs1-adopt's image-system guard and
keep list; the wiring in bs1-backup, bs1-verify and bs1-qemu.py.
No VM, no root, no SteamOS: fake findmnt, lsblk, mount and systemctl."""

import base64
import contextlib
import errno
import functools
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot
    # (test_bs1_abroot.py's note, 2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
REALWORLD = TESTVM / "realworld"
BS1 = REALWORLD / "backshot1"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


S = load("bs1_steamos_under_test", BS1 / "bs1-steamos")
M = load("bs1_manifest_steamos_under_test", BS1 / "bs1-manifest")

NUM = {"esp": 1, "efi-A": 2, "efi-B": 3, "rootfs-A": 4, "rootfs-B": 5, "var-A": 6, "var-B": 7, "home": 8}
FSTYPE = {"esp": "vfat", "efi-A": "vfat", "efi-B": "vfat", "rootfs-A": "btrfs", "rootfs-B": "btrfs",
          "var-A": "ext4", "var-B": "ext4", "home": "ext4"}
HINTED = ("/var/mnt", "/var/mnt/efi", "/var/mnt/var")


def at(slf):
    oth = "A" if slf == "B" else "B"
    return {"esp": "/esp", "home": "/home", f"rootfs-{slf}": "/", f"var-{slf}": "/var", f"efi-{slf}": "/efi",
            f"rootfs-{oth}": "/var/mnt", f"var-{oth}": "/var/mnt/var", f"efi-{oth}": "/var/mnt/efi"}


def layout(slf="B"):
    """A dump of a SteamOS disk, booted from SLF, as holt/src/steamos.rs
    writes boot.steamos and the eight backup_sources."""
    oth = "A" if slf == "B" else "B"
    paths = at(slf)
    roles, sources = [], []
    for lab, n in NUM.items():
        dev = f"/dev/nvme0n1p{n}"
        path = paths[lab]
        mounted = path if path not in HINTED else None
        roles.append({"partlabel": lab, "device": dev, "partuuid": f"0000000{n}-AAAA-4BBB-8CCC-DDDDDDDDDDD{n}",
                      "type": "x", "fstype": FSTYPE[lab], "uuid": f"uuid-{lab}", "label": lab, "mounted_at": mounted})
        hint = {"device": f"/dev/disk/by-partlabel/{lab}", "fstype": FSTYPE[lab], "options": "ro,nodev,nosuid,noexec",
                "command": ["bko-holt", "ro-mount", f"/dev/disk/by-partlabel/{lab}", path] if FSTYPE[lab] != "vfat" else None}
        sources.append({"path": path, "subvol": "/" if FSTYPE[lab] == "btrfs" else None, "from": mounted, "device": dev,
                        "fstype": FSTYPE[lab], "source": dev, "mount": None if mounted else hint, "note": "x"})
    sources.sort(key=lambda s: s["path"])
    slots = [{"slot": x, "booted": x == slf, "read": {"efi": True, "rootfs": True, "var": True}, "ro": True,
              "roothash": False, "dirlock": False, "rootfs_rw_marker": False, "etc_handle": f"77:0{i}", "etc_origins": [],
              "etc_origins_seen_unpaired": [], "etc_origins_walk_errors": 0, "etc_origins_walk_started": "1765400000.000000000"}
             for i, x in enumerate(S.SLOTS)]
    return {"boot": {"steamos": {
        "self": slf, "other": oth, "roles": roles, "missing_roles": [], "other_partitions": [],
        "esp": {"selected": slf, "selected_fallback": False, "boot_other": None, "factory_reset": False, "factory_reset_files": []},
        "slots": slots,
        "pending": {"reboot_for_update": False, "sync_trigger": False, "sync_trigger_slot": None, "rauc_active": False, "atomupd_active": False},
        "mounts_skipped": False, "warnings": [], "warning_codes": []}},
        "storage": {"backup_sources": sources}}


def put(root, rel, content=""):
    p = Path(root) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(content, bytes):
        p.write_bytes(content)
    else:
        p.write_text(content)
    return p


CONF = "boot-requested-at: {req}\nboot-other: {other}\nboot-attempts: {att}\nboot-count: 7\nimage-invalid: 0\ntitle: SteamOS-{x}\ncomment: x\n"


def steamos_tree(root, slf="B"):
    """BackShot1's tree of a SteamOS disk booted from SLF: that slot at /,
    var, efi; the other at var/mnt, var/mnt/var, var/mnt/efi; esp; home."""
    oth = "A" if slf == "B" else "B"
    builds = {"A": ("20260707.10", "3.8.14", "steamdeck-oobe"), "B": ("20261023.100", "3.9.5", "steamdeck")}
    for x, top in ((slf, ""), (oth, "var/mnt/")):
        b, v, w = builds[x]
        put(root, f"{top}usr/lib/steamos-atomupd/client.conf", "[Server]\n")
        put(root, f"{top}etc/steamos-atomupd/manifest.json", json.dumps({"buildid": b, "version": v, "variant": w}))
        put(root, f"{top}usr/bin/bash", f"bash {x}")
        put(root, f"{top}etc/hostname", "steamdeck\n")
        put(root, f"{top}var/lib/overlays/etc/upper/bko-slot", x.lower() + "\n")
        put(root, f"{top}var/lib/overlays/etc/upper/hostname", "thinkpad\n")
        put(root, f"{top}var/lib/systemd/random-seed", "seed")
        put(root, f"{top}efi/EFI/steamos/grub.cfg", f"grub.cfg {x}")
        put(root, f"{top}efi/EFI/steamos/grubx64.efi", f"grub {x}")
        for p in ("self", "other", "A", "B"):
            put(root, f"{top}efi/SteamOS/partsets/{p}", f"partset {p} of {x}")
    # The other slot's var is at var/mnt/var: its upper and seed there.
    put(root, "var/mnt/var/lib/overlays/etc/upper/bko-slot", oth.lower() + "\n")
    put(root, "var/mnt/var/lib/systemd/random-seed", "seed")
    # The ESP, named as vfat has them (the system image's upper case).
    put(root, "esp/EFI/steamos/steamcl.efi", "steamcl")
    put(root, "esp/EFI/BOOT/BOOTX64.EFI", "steamcl")
    put(root, "esp/EFI/steamos/steamcl-version", "20251023.1\n")
    put(root, "esp/SteamOS/conf/A.conf", CONF.format(req=20261201000000 if slf == "A" else 20261101000000, other=0, att=0, x="A"))
    put(root, "esp/SteamOS/conf/B.conf", CONF.format(req=20261201000000 if slf == "B" else 20261101000000, other=0, att=0, x="B"))
    put(root, "home/deck/.bashrc", "# deck\n")
    put(root, "home/.steamos/offload/var/log/journal/x.journal", "j")
    put(root, "home/.steamos/offload/root/.bash_history", "ls\n")


class TestPreflight(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        (self.t / "var" / "mnt").mkdir(parents=True)
        self.d = layout()
        self.s = self.d["boot"]["steamos"]
        self.live = {"readonly": "enabled\n"}

    def problems(self):
        return S.preflight(self.d, root=str(self.t), live=self.live)

    def one(self, text):
        p = self.problems()
        self.assertTrue(any(text in x for x in p), p)

    def test_clean(self):
        self.assertEqual(self.problems(), [])

    def test_not_steamos(self):
        del self.d["boot"]["steamos"]
        self.assertEqual(len(self.problems()), 1)
        self.one("no boot.steamos")

    def test_missing_roles(self):
        self.s["missing_roles"] = ["home"]
        self.one("no partition named home")

    def test_booted_slot_unknown(self):
        self.s["self"] = None
        self.one("couldn't tell the booted slot")

    def test_rootfs_b_empty(self):
        # Valve's system image before its first update.
        for r in self.s["roles"]:
            if r["partlabel"] == "rootfs-B":
                r["uuid"] = None
        self.one("rootfs-B holds no filesystem")

    def test_equal_fsids(self):
        for r in self.s["roles"]:
            if r["partlabel"].startswith("rootfs-"):
                r["uuid"] = "59e52dc5-2947-408c-b57b-1428a5f4b2e6"
        self.one("both rootfs have the fsid 59e52dc5")

    def test_mounts_skipped(self):
        self.s["mounts_skipped"] = True
        self.one("didn't read the other slot")

    def test_pending_update(self):
        self.s["pending"]["reboot_for_update"] = True
        self.one("waits for its reboot")

    def test_pending_update_seen_live(self):
        # Written after the dump: the file itself counts too.
        put(self.t, S.REBOOT_FOR_UPDATE, "20261023.100")
        self.one("waits for its reboot")
        put(self.t, S.SYNC_TRIGGER, "B")
        self.one("sync this slot's /etc")

    def test_updaters_active(self):
        self.s["pending"]["rauc_active"] = True
        self.s["pending"]["atomupd_active"] = True
        p = self.problems()
        self.assertTrue(any("rauc.service was active" in x for x in p), p)
        self.assertTrue(any("atomupd.service was active" in x for x in p), p)

    def test_esp_unread(self):
        self.s["esp"] = None
        self.one("couldn't read the ESP")

    def test_factory_reset(self):
        self.s["esp"]["factory_reset"] = True
        self.s["esp"]["factory_reset_files"] = ["efi/steamos/factory-reset/all.cfg"]
        self.one("a factory reset is requested (efi/steamos/factory-reset/all.cfg")

    def test_other_slot_selected(self):
        self.s["esp"]["selected"] = "A"
        self.one("steamcl boots slot A next, not the running B")

    def test_verity(self):
        self.s["other_partitions"] = ["verity-A", "verity-B"]
        self.one("dm-verity partitions (verity-A, verity-B)")

    def test_slot_records(self):
        a, b = self.s["slots"]
        a["read"]["var"] = False
        b["roothash"] = True
        a["dirlock"] = True
        b["ro"] = False
        p = self.problems()
        for text in ("couldn't read slot A's var", "slot B's efi has SteamOS/roothash", "slot A's var has dirlock",
                     "slot B's rootfs top level isn't read-only"):
            self.assertTrue(any(text in x for x in p), (text, p))
        b["rootfs_rw_marker"] = True
        self.one("slot B's rootfs is writable (holo-readonly disable's .ROOTFS_RW)")

    def test_handle_without_pairs(self):
        # A privileged dump with etc_handle but no etc_origins: its pairing
        # failed, so load would leave every copied-up entry: a stop.
        a, b = self.s["slots"]
        del a["etc_origins"]
        p = self.problems()
        self.assertEqual([x for x in p if "etc_origins" in x],
                         ["bko-holt dump read slot A's /etc handle (etc_handle) but recorded no etc_origins for its /etc upper's "
                          "copied-up entries: look at the layout's warnings about slot A's var lib/overlays/etc/upper (it couldn't "
                          "be read, or isn't a directory) and its rootfs's /etc (the lower couldn't be opened beneath its mounts, "
                          "or its files' handles read); load would leave their origins naming the source's inodes"])
        # A var with no upper at all: an empty walk, not this stop.
        a.update({"etc_origins": [], "etc_origins_seen_unpaired": [], "etc_origins_walk_errors": 0,
                  "etc_origins_walk_started": "1765400000.000000000", "etc_origins_upper_absent": True})
        self.assertFalse(any("etc_origins" in x for x in self.problems()))
        # Neither: not this stop, but test_rootfs_without_handle's.
        del a["etc_origins"], a["etc_handle"], a["etc_origins_upper_absent"]
        self.assertFalse(any("etc_origins" in x for x in self.problems()))

    def test_rootfs_without_handle(self):
        # A rootfs the dump read with no etc_handle: load would leave the
        # /etc upper's origin, so a stop, unless the var has no upper.
        for i, x in enumerate(S.SLOTS):
            sl = self.s["slots"][i]
            h = sl.pop("etc_handle")
            want = [f"bko-holt dump read slot {x}'s rootfs but recorded no handle of its /etc (etc_handle): look at the layout's "
                    f"warnings about it, and that the dump ran as root; load would leave the /etc upper's origin naming the "
                    f"source's inode, and the restored slot's /etc overlay may not mount (ESTALE)"]
            self.assertEqual(self.problems(), want)
            for v in (None, ""):
                sl["etc_handle"] = v
                self.assertEqual(self.problems(), want)
            del sl["etc_handle"]
            sl["etc_origins_upper_absent"] = False
            self.assertEqual(self.problems(), want)
            sl["etc_origins_upper_absent"] = True
            self.assertEqual(self.problems(), [])
            # A rootfs it couldn't read is its own stop, not this one.
            del sl["etc_origins_upper_absent"]
            sl["read"]["rootfs"] = False
            self.assertEqual(self.problems(), [f"bko-holt dump couldn't read slot {x}'s rootfs"])
            sl["read"]["rootfs"] = True
            sl["etc_handle"] = h
        self.assertEqual(self.problems(), [])

    def test_walk_errors(self):
        # The dump's walk of an upper met errors (an entry or a subtree it
        # couldn't read): a stop, naming the count.
        b = self.s["slots"][1]
        self.assertEqual(self.problems(), [])
        b["etc_origins_walk_errors"] = 3
        p = self.problems()
        self.assertEqual([x for x in p if "etc_origins" in x],
                         ["bko-holt dump couldn't read 3 entries below slot B's /etc upper (etc_origins_walk_errors; "
                          "the first is in the layout's warnings): load would leave whatever they hold, and verify couldn't "
                          "tell them from entries copied up after the dump; fix what made them unreadable, then back up again"])

    def test_slot_missing(self):
        self.s["slots"] = self.s["slots"][:1]
        self.one("no record of slot B")

    def test_readonly_status(self):
        self.live = {"readonly": None}
        self.one("neither holo-readonly nor steamos-readonly answered")
        self.live = {"readonly": "disabled\n"}
        self.one("the rootfs isn't read-only (holo-readonly status: disabled)")

    def test_backup_sources(self):
        src = self.d["storage"]["backup_sources"]
        self.d["storage"]["backup_sources"] = [s for s in src if s["path"] != "/var/mnt/efi"]
        self.one("lacks /var/mnt/efi")

    def test_hint_missing(self):
        for s in self.d["storage"]["backup_sources"]:
            if s["path"] == "/var/mnt/var":
                s["mount"] = None
        self.one("/var/mnt/var isn't mounted and has no mount hint")

    def test_mount_point_missing(self):
        # /var/mnt must be there (tmpfiles makes it); /var/mnt/var and
        # /var/mnt/efi are in the other rootfs, mounted first.
        (self.t / "var" / "mnt").rmdir()
        p = self.problems()
        self.assertEqual([x for x in p if "isn't a directory" in x],
                         ["/var/mnt isn't a directory on this system, so /dev/disk/by-partlabel/rootfs-A can't be mounted there in the tree"])

    def main(self, d, live):
        path = self.t / "layout.json"
        path.write_text(json.dumps(d))
        buf = io.StringIO()
        # Its live files read under this test's root, not this machine's /.
        pre = functools.partial(S.preflight, root=str(self.t))
        with mock.patch.object(S, "observe_preflight", lambda: live), mock.patch.object(S, "preflight", pre), contextlib.redirect_stdout(buf):
            rc = S.main(["preflight", str(path)])
        return rc, buf.getvalue()

    def test_main_exit_codes(self):
        rc, out = self.main(self.d, {"readonly": "enabled"})
        self.assertEqual((rc, out), (0, ""))
        self.s["esp"]["selected"] = "A"
        rc, out = self.main(self.d, {"readonly": "enabled"})
        self.assertEqual(rc, 1)
        self.assertIn("steamcl boots slot A next", out)
        # A crash is a refusal of its own.
        self.s["roles"] = 5
        rc, out = self.main(self.d, {"readonly": "enabled"})
        self.assertEqual(rc, 2)
        self.assertIn("couldn't tell", out)


class TestBusy(unittest.TestCase):
    """bs1-steamos busy: an update running or waiting, not atomupd alone."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.asked = 0

    def busy(self, atomupd="inactive", rauc="inactive", word="idle"):
        def status():
            self.asked += 1
            return word
        return S.busy(str(self.t), {"atomupd.service": atomupd, "rauc.service": rauc}.get, status)

    def test_atomupd_merely_running(self):
        for st in ("active", "activating"):
            self.assertEqual(self.busy(atomupd=st), [])
        self.assertEqual(self.asked, 2)

    def test_never_asked_when_stopped(self):
        # The question would start the daemon, by D-Bus.
        for st in ("inactive", "failed"):
            self.assertEqual(self.busy(atomupd=st, word="in-progress"), [])
        self.assertEqual(self.asked, 0)

    def test_an_update_at_any_stage(self):
        for word in ("in-progress", "paused", "successful", "failed", "cancelled"):
            with self.subTest(word=word):
                got = self.busy(atomupd="active", word=word)
                self.assertEqual(len(got), 1)
                self.assertIn(f"atomupd says {word}", got[0])
        for st in ("active", "activating", "deactivating"):
            self.assertIn(f"rauc.service is {st}", self.busy(rauc=st)[0])

    def test_a_word_it_doesnt_know(self):
        with self.assertRaises(ValueError):
            self.busy(atomupd="active", word="rebasing")

    def test_marks(self):
        (self.t / "run/steamos-atomupd").mkdir(parents=True)
        for rel in (S.REBOOT_FOR_UPDATE, S.SYNC_TRIGGER):
            (self.t / rel).touch()
            self.assertEqual(len(self.busy()), 1)
            self.assertIn(rel, self.busy()[0])
            (self.t / rel).unlink()

    def main(self, manager, state="active"):
        d = self.t / "bin"
        d.mkdir(exist_ok=True)
        exe(d / "systemctl", f'#!/bin/sh\ncase "$*" in *atomupd*) echo {state} ;; *) echo inactive ;; esac\n')
        exe(d / "atomupd-manager", f'#!/bin/sh\n[ "$*" = get-update-status ] || exit 9\n{manager}\n')
        return subprocess.run([shutil.which("python3"), "-B", str(BS1 / "bs1-steamos"), "busy"], capture_output=True, text=True,
                              env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}"})

    def test_exit_codes(self):
        r = self.main("echo idle")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        r = self.main("echo in-progress")
        self.assertEqual(r.returncode, 1)
        self.assertIn("atomupd says in-progress", r.stdout)
        for bad in ("exit 1", "echo what is this", "true", "echo unheard-of"):
            r = self.main(bad)
            self.assertEqual(r.returncode, 2, bad)
            self.assertIn("couldn't tell", r.stdout)
        self.assertEqual(self.main("exit 1", state="inactive").returncode, 0)


class TestRecord(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.tree = self.t / "tree"
        steamos_tree(self.tree)
        self.lines = S.record(layout(), str(self.tree), cmdline="BOOT_IMAGE=/boot/vmlinuz-linux-neptune-72 rw",
                              live={"this-image": "B", "selected-image": "B"})
        self.keyed = {}
        for ln in self.lines:
            k, _, v = ln.partition(" ")
            self.keyed.setdefault(k, []).append(v)

    def test_slots_and_choice(self):
        self.assertEqual(self.lines[:5], ["self B", "other A", "selected B", "this-image B", "selected-image B"])

    def test_parts(self):
        self.assertEqual(len(self.keyed["part"]), 8)
        self.assertIn("rootfs-B partuuid=00000005-aaaa-4bbb-8ccc-ddddddddddd5 uuid=uuid-rootfs-B fstype=btrfs label=rootfs-B", self.keyed["part"])

    def test_builds_marks_ro(self):
        self.assertEqual(self.keyed["build"], ["A buildid=20260707.10 version=3.8.14 variant=steamdeck-oobe",
                                               "B buildid=20261023.100 version=3.9.5 variant=steamdeck"])
        self.assertEqual(self.keyed["bko-slot"], ["A a", "B b"])
        self.assertEqual(self.keyed["ro"], ["A true", "B true"])

    def test_files_by_their_bytes(self):
        import hashlib
        h = lambda s: hashlib.sha256(s.encode()).hexdigest()       # noqa: E731
        self.assertIn(f"A grub.cfg {h('grub.cfg A')}", self.keyed["efi"])
        self.assertIn(f"B grubx64.efi {h('grub B')}", self.keyed["efi"])
        self.assertIn(f"A self {h('partset self of A')}", self.keyed["partsets"])
        self.assertEqual(len(self.keyed["partsets"]), 8)
        # The ESP in upper case, as the system image names it.
        self.assertEqual(self.keyed["esp"], [f"steamcl.efi {h('steamcl')}", f"bootx64.efi {h('steamcl')}",
                                             f"steamcl-version {h('20251023.1' + chr(10))}"])

    def test_confs_and_cmdline(self):
        self.assertIn("A boot-attempts 0", self.keyed["conf"])
        self.assertIn("B title SteamOS-B", self.keyed["conf"])
        self.assertEqual(self.keyed["cmdline"], ["BOOT_IMAGE=/boot/vmlinuz-linux-neptune-72 rw"])

    def test_missing_files(self):
        shutil.rmtree(self.tree / "var/mnt/efi")
        lines = S.record(layout(), str(self.tree), cmdline="x", live={})
        self.assertIn("partsets A - -", lines)
        self.assertIn("efi A grub.cfg -", lines)
        self.assertIn("this-image -", lines)

    def test_not_steamos(self):
        with self.assertRaises(ValueError):
            S.record({"boot": {}}, str(self.tree), cmdline="x", live={})

    def test_state(self):
        self.assertEqual(S.state(str(self.tree), live={"this-image": "B", "selected-image": "B"}), [
            "this-image B", "selected-image B",
            "conf A boot-requested-at=20261101000000 boot-other=0 image-invalid=0",
            "conf B boot-requested-at=20261201000000 boot-other=0 image-invalid=0",
            "reboot_for_update no", "holo-booted-slot-sync-trigger no"])
        put(self.tree, S.REBOOT_FOR_UPDATE, "x")
        self.assertIn("reboot_for_update yes", S.state(str(self.tree), live={}))


class TestBootCheck(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        tree = self.t / "tree"
        steamos_tree(tree)
        self.tree = tree
        self.base = self.t / "slots.txt"
        self.base.write_text("\n".join(S.record(layout(), str(tree), cmdline="quiet B", live={"this-image": "B", "selected-image": "B"})) + "\n")

    def now(self, slot="B", **kw):
        import hashlib
        h = lambda s: hashlib.sha256(s.encode()).hexdigest()       # noqa: E731
        n = NUM[f"rootfs-{slot}"]
        d = {"slot": slot, "partuuid": f"0000000{n}-aaaa-4bbb-8ccc-ddddddddddd{n}", "this-image": slot,
             "buildid": {"A": "20260707.10", "B": "20261023.100"}[slot], "bko_slot": slot.lower(), "ro": "true",
             "cmdline": "quiet B", "boot_unit": ("holo-boot.service", "active", "success"), "boot_attempts": "0",
             "efi": {"grub.cfg": h(f"grub.cfg {slot}"), "grubx64.efi": h(f"grub {slot}")},
             "partsets": {p: h(f"partset {p} of {slot}") for p in ("self", "other", "A", "B")},
             "esp": {"steamcl.efi": h("steamcl"), "bootx64.efi": h("steamcl"), "steamcl-version": h("20251023.1\n")}}
        d.update(kw)
        return d

    def check(self, **kw):
        return S.boot_check(str(self.base), self.now(**kw))

    def test_default(self):
        kind, slot, lines, ok = self.check()
        self.assertEqual((kind, slot, ok), ("default", "B", True), lines)

    def test_other(self):
        # Its own command line (its own grub.cfg): not compared.
        kind, slot, lines, ok = self.check(slot="A", cmdline="quiet A")
        self.assertEqual((kind, slot, ok), ("other", "A", True), lines)

    def test_unknown(self):
        n = self.now()
        n["slot"] = None
        kind, slot, lines, ok = S.boot_check(str(self.base), n)
        self.assertEqual((kind, slot, ok), ("unknown", "-", False))

    def failed(self, **kw):
        kind, slot, lines, ok = self.check(**kw)
        self.assertFalse(ok)
        return [x for x in lines if x.startswith("  FAIL")]

    def test_each_check(self):
        for kw, text in ((dict(partuuid="ffffffff-0000-0000-0000-000000000000"), "PARTUUID"),
                         (dict(buildid="20261111.1"), "its build"),
                         (dict(bko_slot="a"), "/etc/bko-slot"),
                         (dict(ro="false"), "read-only"),
                         (dict(boot_unit=("holo-boot.service", "failed", "exit-code")), "marked good"),
                         (dict(boot_unit=(None, None, None)), "marked good"),
                         (dict(boot_attempts="1"), "boot-attempts"),
                         (dict(cmdline="quiet B crashkernel=256M"), "command line"),
                         (dict(this_image=None), "this-image"),
                         (dict(partsets={}), "partsets"),
                         (dict(esp={}), "steamcl")):
            if "this_image" in kw:
                kw = {"this-image": "A"}
            with self.subTest(kw=kw):
                f = self.failed(**kw)
                self.assertEqual(len(f), 1, f)
                self.assertIn(text, f[0])

    def test_grub_written(self):
        n = self.now()
        n["efi"]["grub.cfg"] = "0" * 64
        kind, slot, lines, ok = S.boot_check(str(self.base), n)
        self.assertFalse(ok)
        self.assertTrue(any("GRUB" in x and x.startswith("  FAIL") for x in lines))

    def test_main_first_line(self):
        buf = io.StringIO()
        with mock.patch.object(S, "observe", lambda: self.now(slot="A", cmdline="x")), contextlib.redirect_stdout(buf):
            rc = S.main(["boot-check", str(self.base)])
        self.assertEqual(rc, 0, buf.getvalue())
        self.assertEqual(buf.getvalue().splitlines()[0], "booted: the other slot A")


class TestManifest(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        steamos_tree(self.root)
        if not hasattr(os, "getxattr"):
            # The self-test on the Mac: its os has no getxattr (the guest's
            # Linux has), and these trees have no extended attributes.
            def none(p, n, follow_symlinks=True):
                raise OSError(errno.ENODATA, os.strerror(errno.ENODATA), p)
            patch = mock.patch.object(M.os, "getxattr", none, create=True)
            patch.start()
            self.addCleanup(patch.stop)

    def manifest(self, name):
        out = self.t / name
        if hasattr(os, "listxattr"):
            M.write(str(self.root), str(out))
        else:
            with mock.patch.object(M, "xattrs", lambda p: "-"):
                M.write(str(self.root), str(out))
        return out

    def compare(self, a, b):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def touch(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def after(self, *changes):
        a = self.manifest("a.tsv")
        for c in changes:
            self.touch(*c) if isinstance(c, tuple) else self.touch(c)
        return self.compare(a, self.manifest("b.tsv"))

    def unexpected(self, out):
        return [ln for ln in out.splitlines() if re.match(r"^(missing|added|changed|xattrs): ", ln) and ", of which unexpected: " not in ln]

    def test_conf_rows(self):
        a = self.manifest("a.tsv")
        rows = [ln for ln in a.read_text().splitlines() if ln.startswith(M.STEAMOS_CONF + "\t")]
        self.assertEqual(len(rows), 2)
        rel, b64 = rows[0].split("\t")[1:]
        self.assertEqual(rel, "esp/SteamOS/conf/A.conf")
        self.assertIn(b"boot-attempts: 0", base64.b64decode(b64))
        self.assertEqual(set(M.read_confs(str(a))), {"esp/SteamOS/conf/A.conf", "esp/SteamOS/conf/B.conf"})

    def test_unchanged(self):
        rc, out = self.after()
        self.assertEqual(rc, 0, out)
        self.assertIn("SteamOS: ", out)

    def test_rootfs_is_strict(self):
        # A path every distro's lists would excuse (var/lib/*) on the other
        # rootfs, and a binary on either: no exception.
        for rel in ("usr/bin/bash", "var/mnt/usr/bin/bash", "var/mnt/etc/hostname"):
            with self.subTest(rel=rel):
                rc, out = self.after((rel, "changed"))
                self.assertEqual(rc, 1, out)
                self.assertEqual(self.unexpected(out), [f"changed: {rel}"])

    def test_strict_paths(self):
        for rel, strict in (("usr", True), ("var/mnt/usr", True), ("var/mnt", True), ("etc/hostname", True),
                            ("var/mnt/var/lib", False), ("var/mnt/efi/EFI", False), ("var", False), ("var/lib/x", False),
                            ("home/deck", False), ("esp/EFI", False), ("efi", False), ("varx/y", True)):
            with self.subTest(rel=rel):
                self.assertEqual(M.steamos_strict(rel), strict)

    def test_booted_var_churn_expected(self):
        rc, out = self.after(("var/lib/systemd/random-seed", "new"), ("home/.steamos/offload/var/log/journal/x.journal", "more"),
                             ("var/lib/overlays/etc/upper/steamos-atomupd/remote-info.conf", "checked"))
        self.assertEqual(rc, 0, out)

    def test_other_var_only_its_boot_churn(self):
        rc, out = self.after(("var/mnt/var/lib/systemd/random-seed", "new"))
        self.assertEqual(rc, 0, out)
        rc, out = self.after(("var/mnt/var/lib/overlays/etc/upper/hostname", "other"))
        self.assertEqual(self.unexpected(out), ["changed: var/mnt/var/lib/overlays/etc/upper/hostname"])

    def test_logical(self):
        self.assertEqual(M.steamos_logical("var/lib/overlays/etc/upper/ssh/sshd_config.d/50-bko.conf"), "etc/ssh/sshd_config.d/50-bko.conf")
        self.assertEqual(M.steamos_logical("var/lib/overlays/etc/upper"), "etc")
        self.assertEqual(M.steamos_logical("home/.steamos/offload/var/log/journal/x"), "var/log/journal/x")
        self.assertEqual(M.steamos_logical("var/mnt/var/lib/overlays/etc/upper/hostname"), "var/mnt/var/lib/overlays/etc/upper/hostname")
        self.assertEqual(M.logical("home/.steamos/offload/root/.bash_history", steamos=True), "root/.bash_history")
        self.assertEqual(M.logical("home/.steamos/offload/root/.bash_history"), "home/.steamos/offload/root/.bash_history")

    def test_held_without_regard_to_case(self):
        pat = M.ci_pattern("esp/efi/boot/bootx64.efi")
        import fnmatch
        self.assertTrue(fnmatch.fnmatchcase("esp/EFI/BOOT/BOOTX64.EFI", pat))
        self.assertFalse(fnmatch.fnmatchcase("ESP/EFI/BOOT/BOOTX64.EFI", pat))
        self.assertTrue(fnmatch.fnmatchcase("var/mnt/efi/EFI/STEAMOS/grub.cfg", M.ci_pattern("var/mnt/efi/EFI/steamos/grub.cfg")))
        for rel in ("esp/EFI/BOOT/BOOTX64.EFI", "efi/EFI/steamos/grub.cfg", "var/mnt/efi/SteamOS/partsets/self"):
            with self.subTest(rel=rel):
                rc, out = self.after((rel, "rewritten"))
                self.assertEqual(rc, 1, out)
                self.assertEqual(self.unexpected(out), [f"changed: {rel}"])

    def test_steam_links(self):
        """steam.sh's rm -f and ln -s at each start: a new mtime, no more."""
        deck = self.root / "home/deck"
        deck.mkdir(parents=True, exist_ok=True)

        def link(rel, target, when):
            p = self.root / rel
            p.unlink(missing_ok=True)
            p.parent.mkdir(parents=True, exist_ok=True)
            os.symlink(target, p)
            os.utime(p, (when, when), follow_symlinks=False)

        # Absolute targets as steam.sh makes them, but inside the test's own
        # root: os.walk stats each link's target, and the Mac's /home is
        # autofs, so "/home/deck/..." went to automountd and hung for good
        # in stat once automount wedged (self-test, 2026-12-19).
        steam = self.root / "home/deck/.steam"
        names = {"home/deck/.steampath": str(steam / "sdk32/steam"), "home/deck/.steampid": str(steam / "steam.pid")}
        # Others with a new mtime alone: every one still a difference.
        others = {"home/deck/.steamroot": "x", "home/deck/sub/.steampath": "x", "home/.steampath": "x"}
        for rel, target in {**names, **others}.items():
            link(rel, target, 1000)
        a = self.manifest("a.tsv")
        for rel, target in names.items():
            link(rel, target, 2000)
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(rc, 0, out)
        for rel in others:
            link(rel, "x", 2000)
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(sorted(self.unexpected(out)), sorted(f"changed: {rel}" for rel in others))
        for rel in others:
            link(rel, "x", 1000)
        link("home/deck/.steampath", "/elsewhere", 2000)
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(self.unexpected(out), ["changed: home/deck/.steampath"])
        # A file in the link's place, another owner or mode.
        (self.root / "home/deck/.steampath").unlink()
        (self.root / "home/deck/.steampath").write_text("/home/deck/.steam/sdk32/steam")
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(self.unexpected(out), ["changed: home/deck/.steampath"])
        row = ["120777", "1000", "1000", "5", "1", "/t", "-"] + ["-"] * 4
        rel = "home/deck/.steampid"
        with mock.patch.object(M, "links_same", lambda x, y, flags=True: True):
            self.assertTrue(M.same(rel, row, row[:4] + ["2"] + row[5:], None, steamos=True))
            self.assertFalse(M.same(rel, row, row[:4] + ["2"] + row[5:], None))
            for i, v in ((0, "120755"), (1, "0"), (2, "0"), (5, "/u")):
                self.assertFalse(M.same(rel, row, row[:i] + [v] + row[i + 1:], None, steamos=True), i)

    def test_wifi_backend(self):
        """steamos-wifi-set-backend's drop-in, written again at each boot with
        Wi-Fi (x13, 2026-12-15): in the booted slot's upper a new mtime, no
        more; its twins elsewhere nothing."""
        conf = "NetworkManager/conf.d/99-valve-wifi-backend.conf"
        rel = M.STEAMOS_UPPER + conf
        self.assertEqual(rel, M.STEAMOS_WIFI_BACKEND)
        twins = (M.STEAMOS_UPPER + "previous/" + conf, "var/mnt/" + M.STEAMOS_UPPER + conf, "etc/" + conf)
        body = "[device]\nwifi.backend=iwd\n"
        for r in (rel,) + twins:
            p = self.root / r
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(body)
            p.chmod(0o644)  # not the umask's: the test names the old mode
            os.utime(p, (1000, 1000))
        rc, out = self.after(rel)
        self.assertEqual(rc, 0, out)
        self.assertEqual(self.unexpected(out), [])
        for r in twins:
            with self.subTest(rel=r):
                rc, out = self.after(r)
                self.assertEqual(rc, 1, out)
                self.assertEqual(self.unexpected(out), [f"changed: {r}"])
        # Other bytes (the same size), or another mode.
        rc, out = self.after((rel, body.replace("iwd", "wpa")))
        self.assertEqual(self.unexpected(out), [f"changed: {rel}"])
        (self.root / rel).write_text(body)
        a = self.manifest("a.tsv")
        os.chmod(self.root / rel, 0o600)
        self.touch(rel)
        rc, out = self.compare(a, self.manifest("b.tsv"))
        self.assertEqual(self.unexpected(out), [f"changed: {rel} (mode 0o100644 -> 0o100600)"])
        # By rows: owner, size, flags; a link; off SteamOS.
        row = ["100644", "0", "0", "67", "1", "d2b8", "-", "-", "0x80000"]
        later = row[:4] + ["2"] + row[5:]
        self.assertTrue(M.same(rel, row, later, None, steamos=True))
        self.assertFalse(M.same(rel, row, later, None))
        for r in twins:
            self.assertFalse(M.same(r, row, later, None, steamos=True), r)
        for i, v in ((0, "100600"), (1, "1000"), (2, "1000"), (3, "68"), (5, "e3c9"), (8, "0x0")):
            self.assertFalse(M.same(rel, row, later[:i] + [v] + later[i + 1:], None, steamos=True), i)
        self.assertFalse(M.same(rel, row, later[:8], None, steamos=True))
        link = ["120777"] + row[1:5] + ["/x"] + row[6:]
        self.assertFalse(M.same(rel, link, link[:4] + ["2"] + link[5:], None, steamos=True))

    def test_boot_records(self):
        conf = self.root / "esp/SteamOS/conf/B.conf"
        t = conf.read_text()
        rc, out = self.after(("esp/SteamOS/conf/B.conf", t.replace("boot-attempts: 0", "boot-attempts: 1").replace("boot-count: 7", "boot-count: 8")))
        self.assertEqual(rc, 0, out)
        self.assertIn("the boot records (esp/SteamOS/conf/A.conf esp/SteamOS/conf/B.conf) may change only in", out)
        conf.write_text(t)
        rc, out = self.after(("esp/SteamOS/conf/B.conf", t.replace("title: SteamOS-B", "title: SteamOS-B-3.9.6")))
        self.assertEqual(rc, 1, out)
        self.assertEqual(self.unexpected(out), ["changed: esp/SteamOS/conf/B.conf"])

    def test_restore_log_added(self):
        rc, out = self.after(("home/.steamos/offload/var/log/bko-holt/load.log", "load"))
        self.assertEqual(rc, 0, out)

    # r8's slot A origin as the source had it (rootfs-A's /etc, objectid
    # 263, generation 9) and as load rewrites it (the restored /etc, 268, 10).
    ORIGIN = bytes.fromhex("00fb29004d651004c475094853b71ccacc991d8c8d0701000000000000050000000000000009000000")
    REWRITTEN = bytes.fromhex("00fb29004d651004c475094853b71ccacc991d8c8d0c0100000000000005000000000000000a000000")
    UPPER = "var/lib/overlays/etc/upper"

    def origins(self, before, after, marks=("lower", "lower"), extra=None, rel=None):
        """compare's result where the booted slot's upper root (or REL, an
        entry below it) has origin BEFORE then AFTER (EXTRA more attributes
        after), marked MARKS."""
        rel = rel or self.UPPER

        def run(name, origin, mark, more):
            def xa(p):
                if os.path.relpath(p, self.root) != rel:
                    return "-"
                pairs = {M.OVL_ORIGIN: origin, **(more or {})}
                return ",".join(f"{k}={base64.b64encode(v).decode()}" for k, v in sorted(pairs.items()))
            marked = lambda u, lower, lower_root: mark if os.path.relpath(u, self.root) == rel else "none"  # noqa: E731
            entry = lambda root, r, ctx=None: mark if r == rel else None  # noqa: E731
            out = self.t / name
            with mock.patch.object(M, "xattrs", xa), mock.patch.object(M, "ovl_origin_mark", marked), \
                    mock.patch.object(M, "ovl_entry_mark", entry):
                M.write(str(self.root), str(out))
            return out
        return self.compare(run("a.tsv", before, marks[0], None), run("b.tsv", after, marks[1], extra))

    def test_origin_rewritten_expected(self):
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN)
        self.assertEqual(rc, 0, out)
        self.assertIn("each /etc upper root's trusted.overlay.origin only", out)

    def test_origin_rewritten_null_uuid(self):
        # uuid=off: zeros for the UUID before and after.
        def null(v):
            return v[:5] + bytes(16) + v[21:]
        rc, out = self.origins(null(self.ORIGIN), null(self.REWRITTEN), marks=("lower-null", "lower-null"))
        self.assertEqual(rc, 0, out)
        # Zeros to the lower's UUID: the kind changed, so a FAIL.
        rc, out = self.origins(null(self.ORIGIN), self.REWRITTEN, marks=("lower-null", "lower"))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"{M.OVL_MARK}: b'lower-null' -> b'lower'", out)

    def test_origin_not_naming_the_lower(self):
        # r8: the bytes kept, but the restored lower is another inode.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("lower", "other"))
        self.assertEqual(rc, 1, out)
        bad = self.unexpected(out)
        self.assertEqual(len(bad), 1, out)
        self.assertTrue(bad[0].startswith(f"xattrs: {self.UPPER} ({M.OVL_MARK}: b'lower' -> b'other')"), bad)
        # The source's named something else: its bytes must be kept.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, marks=("other", "other"))
        self.assertEqual(rc, 1, out)
        # ... and both, but another attribute changed too.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, extra={"trusted.overlay.opaque": b"y"})
        self.assertEqual(rc, 1, out)
        # Kept as it was: nothing to say.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("other", "other"))
        self.assertEqual(rc, 0, out)

    def test_origin_rule_only_on_the_upper_roots(self):
        a = ["0o40755", "0", "0", "0", "1", "-", f"{M.OVL_MARK}=bG93ZXI=,{M.OVL_ORIGIN}=AA=="]
        b = a[:6] + [f"{M.OVL_MARK}=bG93ZXI=,{M.OVL_ORIGIN}=AQ=="]
        self.assertTrue(M.steamos_origin_rewritten(self.UPPER, a, b))
        self.assertTrue(M.steamos_origin_rewritten("var/mnt/" + self.UPPER, a, b))
        # The entries below them too (load rewrites the paired ones).
        self.assertTrue(M.steamos_origin_rewritten(self.UPPER + "/ssh", a, b))
        self.assertTrue(M.steamos_origin_rewritten("var/mnt/" + self.UPPER + "/cups/printers.conf", a, b))
        # Nowhere else.
        for rel in ("etc/ssh", "var/lib/overlays/etc/upperx", "var/lib/overlays/etc", "var/mnt/var/lib/overlays/etc/work/x"):
            self.assertFalse(M.steamos_origin_rewritten(rel, a, b), rel)
        self.assertFalse(M.steamos_origin_rewritten(self.UPPER, a, a[:6]))
        # uuid=off's zeros on both sides; but not one kind to the other.
        null = base64.b64encode(b"lower-null").decode()
        an = a[:6] + [f"{M.OVL_MARK}={null},{M.OVL_ORIGIN}=AA=="]
        bn = a[:6] + [f"{M.OVL_MARK}={null},{M.OVL_ORIGIN}=AQ=="]
        self.assertTrue(M.steamos_origin_rewritten(self.UPPER, an, bn))
        self.assertFalse(M.steamos_origin_rewritten(self.UPPER, an, b))
        self.assertFalse(M.steamos_origin_rewritten(self.UPPER, a, bn))
        other = base64.b64encode(b"other").decode()
        ao = a[:6] + [f"{M.OVL_MARK}={other},{M.OVL_ORIGIN}=AA=="]
        bo = a[:6] + [f"{M.OVL_MARK}={other},{M.OVL_ORIGIN}=AQ=="]
        self.assertFalse(M.steamos_origin_rewritten(self.UPPER, ao, bo))

    def test_origin_mark(self):
        fid = self.REWRITTEN[21:]
        uuid = self.REWRITTEN[5:21]

        def mark(value, handle=(0x4D, fid), fsuuid=uuid, decoded=(1, 2, stat.S_IFREG), lower="/l"):
            def getxattr(p, n, follow_symlinks=True):
                self.assertEqual((n, follow_symlinks), (M.OVL_ORIGIN, False))
                if value is None:
                    raise OSError(61, "No data available")
                return value
            uuids, tried = [], []

            def fs_uuid(p):
                uuids.append(p)
                return fsuuid

            def decode(root, t, b):
                tried.append((root, t, b))
                return decoded
            with mock.patch.object(M.os, "getxattr", getxattr), mock.patch.object(M, "file_handle", lambda p: handle), \
                    mock.patch.object(M, "fs_uuid", fs_uuid), mock.patch.object(M, "decode_handle", decode):
                got = M.ovl_origin_mark("/u", lower, "/etc-root")
            # The UUID and the decode only ever on the lower root.
            self.assertTrue(all(p == "/etc-root" for p in uuids + [r for r, _, _ in tried]), (uuids, tried))
            return got
        self.assertEqual(mark(self.REWRITTEN), "lower")
        self.assertEqual(mark(self.ORIGIN), "other")
        self.assertEqual(mark(self.REWRITTEN[:5] + bytes(16) + fid), "lower-null")   # uuid=off
        self.assertEqual(mark(self.REWRITTEN[:5] + bytes(16) + fid, fsuuid=None), "lower-null")
        self.assertEqual(mark(self.REWRITTEN, fsuuid=None), "other")
        self.assertEqual(mark(self.REWRITTEN, handle=(0x4E, fid)), "other")
        self.assertEqual(mark(self.REWRITTEN, handle=None), "other")
        self.assertEqual(mark(self.REWRITTEN, lower=None), "other")
        self.assertEqual(mark(self.REWRITTEN[:3] + b"\x04" + self.REWRITTEN[4:]), "other")
        # Names no inode on the lower: "unknown" (the kernel's "origin
        # unknown"); can't be told: "other".
        self.assertEqual(mark(self.ORIGIN, decoded="stale"), "unknown")
        self.assertEqual(mark(self.ORIGIN, decoded=None), "other")
        self.assertEqual(mark(self.REWRITTEN, fsuuid=bytes(range(16))), "unknown")   # another filesystem's
        self.assertEqual(mark(b"y"), "unknown")                                       # not an ovl_fb
        other_cpu = self.ORIGIN[:3] + bytes([1 if M.sys.byteorder == "little" else 0]) + self.ORIGIN[4:]
        self.assertEqual(mark(other_cpu), "unknown")
        self.assertEqual(mark(None), "none")
        self.assertEqual(mark(b""), "none")
        self.assertEqual(M.with_mark("-", "none"), f"{M.OVL_MARK}=bm9uZQ==")
        self.assertEqual(M.with_mark("trusted.overlay.impure=eQ==,user.x=AA==", "none"),
                         f"{M.OVL_MARK}=bm9uZQ==,trusted.overlay.impure=eQ==,user.x=AA==")
        self.assertEqual(M.with_mark("unreadable:13", "none"), "unreadable:13")

    def test_names_nothing_as_the_kernel(self):
        # ovl_names_nothing against fs/overlayfs/namei.c: ovl_get_fh's
        # ovl_check_fb_len (EINVAL "invalid origin" and ENODATA: no origin),
        # ovl_decode_real_fh's UUID rule and decode (ESTALE: no origin).
        v, uuid = self.REWRITTEN, self.REWRITTEN[5:21]
        cpu = 1 if M.sys.byteorder == "big" else 0
        tried = []

        def nothing(value, decoded=(1, 2, stat.S_IFREG), fsuuid=uuid, upper_st=None):
            def decode(root, t, b):
                tried.append((t, b))
                return decoded
            tried.clear()
            with mock.patch.object(M, "decode_handle", decode):
                return M.ovl_names_nothing(value, "/etc-root", fsuuid, upper_st)
        # A value the kernel decodes: what it names decides.
        self.assertFalse(nothing(v))
        self.assertEqual(tried, [(v[4], v[21:])])
        self.assertTrue(nothing(v, decoded="stale"))
        self.assertFalse(nothing(v, decoded=None))                  # can't be told: "other"
        # EINVAL: shorter than struct ovl_fb, a len past the value, the magic.
        self.assertTrue(nothing(v[:20]))
        self.assertTrue(nothing(v[:2] + bytes([len(v) + 1]) + v[3:]))
        self.assertTrue(nothing(v[:1] + b"\xfa" + v[2:]))
        # ENODATA: a version past 0, an unknown flag, the other endianness.
        self.assertTrue(nothing(b"\x01" + v[1:]))
        self.assertTrue(nothing(v[:3] + bytes([8 | cpu]) + v[4:]))
        self.assertTrue(nothing(v[:3] + bytes([1 - cpu]) + v[4:]))
        self.assertEqual(tried, [])
        # Any endianness is decoded; so is a PATH_UPPER handle (ESTALE is
        # no origin, a decoded one is used).
        self.assertFalse(nothing(v[:3] + bytes([2 | (1 - cpu)]) + v[4:]))
        self.assertFalse(nothing(v[:3] + bytes([4 | cpu]) + v[4:]))
        self.assertTrue(nothing(v[:3] + bytes([4 | cpu]) + v[4:], decoded="stale"))
        # Bytes past fb.len are ignored: only v[21:len] is decoded.
        self.assertFalse(nothing(v + b"junk"))
        self.assertEqual(tried, [(v[4], v[21:])])
        short = v[:2] + bytes([len(v) - 4]) + v[3:]
        self.assertFalse(nothing(short))
        self.assertEqual(tried, [(v[4], v[21:-4])])
        # A handle of no bytes (len 21, or a len under 21 the length check
        # lets by): the filesystem refuses it, ESTALE.
        self.assertTrue(nothing(v[:2] + b"\x15" + v[3:]))
        self.assertTrue(nothing(v[:2] + b"\x10" + v[3:]))
        self.assertEqual(tried, [])
        # The UUID: another filesystem's, or zeros (SteamOS's mount can't
        # be uuid=off: two filesystems), is no origin, never decoded.
        self.assertTrue(nothing(v[:5] + bytes(range(16)) + v[21:]))
        self.assertTrue(nothing(v[:5] + bytes(16) + v[21:]))
        self.assertEqual(tried, [])
        # The lower's UUID unread: decoded, whatever it says.
        self.assertFalse(nothing(v[:5] + bytes(16) + v[21:], fsuuid=None))
        # ovl_check_origin_fh after the decode: an inode of another type
        # than the upper's (inode_wrong_type) goes to "invalid:", -ESTALE,
        # no origin; one of the upper's type is used; a whiteout upper
        # (a character device 0/0, ovl_is_whiteout) isn't compared, nor an
        # upper that couldn't be read.
        def st(mode, rdev=None):
            return os.stat_result((mode | 0o644,) + (0,) * 9, {} if rdev is None else {"st_rdev": rdev})
        reg, dirst = st(stat.S_IFREG), st(stat.S_IFDIR)
        self.assertTrue(nothing(v, decoded=(1, 2, stat.S_IFDIR), upper_st=reg))
        self.assertTrue(nothing(v, decoded=(1, 2, stat.S_IFREG), upper_st=dirst))
        self.assertTrue(nothing(v, decoded=(1, 2, stat.S_IFLNK), upper_st=reg))
        self.assertTrue(nothing(v, decoded=(1, 2, stat.S_IFCHR), upper_st=st(stat.S_IFBLK, 0)))
        self.assertFalse(nothing(v, decoded=(1, 2, stat.S_IFREG), upper_st=reg))
        self.assertFalse(nothing(v, decoded=(1, 2, stat.S_IFDIR), upper_st=dirst))
        self.assertFalse(nothing(v, decoded=(1, 2, stat.S_IFREG), upper_st=st(stat.S_IFCHR, 0)))
        self.assertTrue(nothing(v, decoded=(1, 2, stat.S_IFREG), upper_st=st(stat.S_IFCHR, 5)))
        self.assertFalse(nothing(v, decoded=(1, 2, stat.S_IFDIR)))
        # A decode that can't be told: "other", whatever the type.
        self.assertFalse(nothing(v, decoded=None, upper_st=reg))

    def test_upper_roots_marked(self):
        rows = {ln.split("\t")[0]: ln.split("\t") for ln in self.manifest("a.tsv").read_text().splitlines()}
        for rel in M.STEAMOS_UPPER_ROOTS:
            self.assertIn(f"{M.OVL_MARK}=", rows[rel][7], rel)
        self.assertNotIn(M.OVL_MARK, rows[self.UPPER + "/hostname"][7])
        # An entry with an origin is marked (ovl_entry_mark); one without isn't.
        host = self.UPPER + "/hostname"

        def xa(p):
            return f"{M.OVL_ORIGIN}=AA==" if os.path.relpath(p, self.root) == host else "-"
        seen = []

        def entry(root, rel, ctx=None):
            seen.append(rel)
            return "lower"
        out = self.t / "m.tsv"
        with mock.patch.object(M, "xattrs", xa), mock.patch.object(M, "ovl_entry_mark", entry):
            M.write(str(self.root), str(out))
        rows = {ln.split("\t")[0]: ln.split("\t") for ln in out.read_text().splitlines()}
        self.assertEqual(seen, [host])
        self.assertEqual(M.parse_xattrs(rows[host][7])[M.OVL_MARK], base64.b64encode(b"lower").decode())

    ENTRY = UPPER + "/hostname"

    def test_entry_origin_rewritten_expected(self):
        # A copied-up entry's origin, rewritten to its restored lower file.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, rel=self.ENTRY)
        self.assertEqual(rc, 0, out)
        null = lambda v: v[:5] + bytes(16) + v[21:]  # noqa: E731
        rc, out = self.origins(null(self.ORIGIN), null(self.REWRITTEN), marks=("lower-null", "lower-null"), rel=self.ENTRY)
        self.assertEqual(rc, 0, out)

    def test_entry_origin_not_its_lower(self):
        # Kept bytes now naming another inode: FAIL.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("lower", "other"), rel=self.ENTRY)
        self.assertEqual(rc, 1, out)
        bad = self.unexpected(out)
        self.assertEqual(len(bad), 1, out)
        self.assertTrue(bad[0].startswith(f"xattrs: {self.ENTRY} ({M.OVL_MARK}: b'lower' -> b'other')"), bad)
        # Rewritten though the source's named something else (an entry renamed
        # after its copy-up, or whose lower file went): FAIL.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, marks=("other", "other"), rel=self.ENTRY)
        self.assertEqual(rc, 1, out)
        # One kind to the other, or another attribute changed too: FAIL.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, marks=("lower-null", "lower"), rel=self.ENTRY)
        self.assertEqual(rc, 1, out)
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, extra={"trusted.overlay.metacopy": b""}, rel=self.ENTRY)
        self.assertEqual(rc, 1, out)
        # Left as the source had it: nothing to say.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("other", "other"), rel=self.ENTRY)
        self.assertEqual(rc, 0, out)

    def xattr_fake(self, values):
        """os.getxattr reading VALUES ({(rel, name): bytes}) for paths below
        the tree, ENODATA otherwise."""
        def getxattr(p, n, follow_symlinks=True):
            self.assertFalse(follow_symlinks)
            v = values.get((os.path.relpath(p, self.root), n))
            if v is None:
                raise OSError(61, "No data available")
            return v
        return getxattr

    def test_entry_lower_paths(self):
        up = self.root / self.UPPER
        for d in ("mv", "op", "a/b", "rel"):
            (up / d).mkdir(parents=True, exist_ok=True)
        for f in ("mv/g", "op/f", "a/b/c", "rel/x", "plain"):
            (up / f).write_text("x")
        u = self.UPPER
        values = {
            (f"{u}/mv", M.OVL_REDIRECT): b"/orig/dir",
            (f"{u}/rel", M.OVL_REDIRECT): b"old",
            (f"{u}/op", M.OVL_OPAQUE): b"y",
            (f"{u}/a", M.OVL_OPAQUE): b"x",               # xwhiteouts' mark, not opaque
            (f"{u}/a/b", M.OVL_REDIRECT): b"bad/rel",     # refused by the kernel
            (f"{u}/plain", M.OVL_REDIRECT): b"/abs/file",
        }
        with mock.patch.object(M.os, "getxattr", self.xattr_fake(values)):
            got = {r: M.ovl_lower_rel(str(self.root), u, f"{u}/{r}")
                   for r in ("mv", "mv/g", "rel", "rel/x", "op", "op/f", "a", "a/b", "a/b/c", "plain")}
        self.assertEqual(got, {"mv": "orig/dir", "mv/g": "orig/dir/g", "rel": "old", "rel/x": "old/x",
                               "op": None, "op/f": None, "a": "a", "a/b": None, "a/b/c": None, "plain": "abs/file"})

    def test_entry_mark(self):
        u, fid, uuid = self.UPPER, self.REWRITTEN[21:], self.REWRITTEN[5:21]
        etc = self.root / "etc"
        (etc / "ssh").mkdir(parents=True, exist_ok=True)
        (etc / "ssh/sshd_config").write_text("x")
        (etc / "machine-id").write_text("x")
        (etc / "lnk").symlink_to("ssh")
        up = self.root / u
        (up / "ssh").mkdir(parents=True, exist_ok=True)
        (up / "lnk").mkdir(parents=True, exist_ok=True)
        for f in ("ssh/sshd_config", "machine-id", "gone", "lnk/sshd_config"):
            (up / f).write_text("y")
        handles = {}

        def mark(rel, origin, extra=None, decoded=stat.S_IFREG):
            values = {(f"{u}/{rel}", M.OVL_ORIGIN): origin, **(extra or {})}
            with mock.patch.object(M.os, "getxattr", self.xattr_fake(values)), \
                    mock.patch.object(M, "file_handle", lambda p: handles.setdefault(p, (0x4D, fid))), \
                    mock.patch.object(M, "fs_uuid", lambda p: uuid), mock.patch.object(M, "decode_handle", lambda *a: (1, 2, decoded)):
                return M.ovl_entry_mark(str(self.root), f"{u}/{rel}")
        self.assertEqual(mark("ssh/sshd_config", self.REWRITTEN), "lower")
        self.assertEqual(mark("ssh", self.REWRITTEN), "lower")
        self.assertEqual(mark("machine-id", self.REWRITTEN[:5] + bytes(16) + fid), "lower-null")
        self.assertEqual(mark("machine-id", self.ORIGIN), "other")
        # No lower file there; a link on the lower's way (overlayfs stops at
        # it); a renamed entry's redirect to another file type.
        self.assertEqual(mark("gone", self.REWRITTEN), "other")
        # Decoded to an inode of another type than the entry (a directory
        # for a regular file, a file for a directory): the kernel's
        # ovl_check_origin_fh "invalid:", ESTALE, no origin: "unknown".
        self.assertEqual(mark("gone", self.REWRITTEN, decoded=stat.S_IFDIR), "unknown")
        self.assertEqual(mark("machine-id", self.ORIGIN, decoded=stat.S_IFLNK), "unknown")
        self.assertEqual(mark("ssh", self.ORIGIN, decoded=stat.S_IFREG), "unknown")
        self.assertEqual(mark("ssh", self.ORIGIN, decoded=stat.S_IFDIR), "other")
        self.assertEqual(mark("lnk/sshd_config", self.REWRITTEN), "other")
        self.assertEqual(mark("machine-id", self.REWRITTEN, {(f"{u}/machine-id", M.OVL_REDIRECT): b"/ssh"}), "other")
        self.assertEqual(mark("machine-id", self.REWRITTEN, {(f"{u}/machine-id", M.OVL_REDIRECT): b"/ssh/sshd_config"}), "lower")
        # No origin, an empty one, or not below an upper root: no mark.
        self.assertIsNone(mark("machine-id", None))
        self.assertIsNone(mark("machine-id", b""))
        self.assertIsNone(M.ovl_entry_mark(str(self.root), "etc/machine-id"))

    def entry_tree(self):
        """The booted slot's lower /etc and upper with copied-up entries of
        every kind bs1-manifest must not open: links with an absolute and a
        ../ target, a named pipe, a name that isn't UTF-8, hard links."""
        u = self.UPPER
        etc, up = self.root / "etc", self.root / u
        up.mkdir(parents=True, exist_ok=True)
        for d in (etc, up):
            (d / "lkabs").symlink_to("/etc/passwd")
            (d / "lkup").symlink_to("../../../../../etc/hostname")
            os.mkfifo(d / "fifo")
            try:
                (d / os.fsdecode(b"caf\xe9")).write_text("x")
            except OSError as e:
                if e.errno != errno.EILSEQ:
                    raise
                self.skipTest("this filesystem refuses a name that isn't UTF-8 (APFS)")
        (etc / "h1").write_text("x")
        (up / "h1").write_text("y")
        os.link(up / "h1", up / "h3")          # a link made in the upper: no lower h3
        return etc, up

    def entry_marks(self, rels, origins, ctx=None, decoded=(1, 2, stat.S_IFREG)):
        """ovl_entry_mark of each of RELS (below the booted slot's upper),
        with ORIGINS ({rel: value}) and file handles that match where the
        lower has the same name; fs_uuid and decode_handle must be given the
        lower root only."""
        u, fid, uuid = self.UPPER, self.REWRITTEN[21:], self.REWRITTEN[5:21]
        values = {(f"{u}/{r}", M.OVL_ORIGIN): v for r, v in origins.items()}
        etc = str(self.root / "etc")
        seen = []

        def handle(p):
            # The lower file's handle: the one the origins name.
            return (0x4D, fid) if p.startswith(etc + "/") else (0x4D, b"upper")

        def fs_uuid(p):
            seen.append(p)
            return uuid

        def decode(root, t, b):
            seen.append(root)
            return decoded

        def waited(*a):
            raise TimeoutError("an open waited")
        old = signal.signal(signal.SIGALRM, waited)
        signal.alarm(10)
        try:
            with mock.patch.object(M.os, "getxattr", self.xattr_fake(values)), mock.patch.object(M, "file_handle", handle), \
                    mock.patch.object(M, "fs_uuid", fs_uuid), mock.patch.object(M, "decode_handle", decode):
                got = {r: M.ovl_entry_mark(str(self.root), f"{u}/{r}", ctx) for r in rels}
        finally:
            signal.alarm(0)
            signal.signal(signal.SIGALRM, old)
        self.assertEqual(set(seen) - {etc}, set(), "only the lower root is opened")
        return got

    def test_entry_mark_never_opens_the_entry(self):
        # Copied-up links (an absolute target and a ../ one: opened, they
        # would name this host's files) and a named pipe (opened, it waits
        # for a writer): marked from the lower root's UUID, never opened.
        self.entry_tree()
        rels = ["lkabs", "lkup", "fifo", os.fsdecode(b"caf\xe9")]
        got = self.entry_marks(rels, {r: self.REWRITTEN for r in rels})
        self.assertEqual(got, {r: "lower" for r in rels})
        # Unmocked, fs_uuid refuses anything but a directory, unfollowed.
        etc = self.root / "etc"
        for p in ("fifo", "lkabs", "lkup"):
            self.assertIsNone(M.fs_uuid(str(etc / p)), p)

    def test_entry_mark_hard_links(self):
        # A name made in the upper (no lower file at its path) shares the
        # upper inode of one that has its lower file: both "lower".
        self.entry_tree()
        got = self.entry_marks(["h1", "h3"], {"h1": self.REWRITTEN, "h3": self.REWRITTEN})
        self.assertEqual(got, {"h1": "lower", "h3": "lower"})

    OLD = "0.000000000"                  # a walk before every entry here
    LATE = "9999999999.000000000"        # one after every entry here

    @staticmethod
    def stamp(ns):
        """holt's walk_clock form of NS (nanoseconds)."""
        return f"{ns // 10**9}.{ns % 10**9:09d}"

    def walked(self, slot, pairs=(), left=(), started=OLD, errors=0):
        """A slot record as dump writes it: etc_origins (PAIRS), the entries
        it saw and left (LEFT, paths), the walk's errors and start."""
        return {"slot": slot, "etc_origins": list(pairs), "etc_origins_seen_unpaired": [{"path": r, "why": "other-file"} for r in left],
                "etc_origins_walk_errors": errors, "etc_origins_walk_started": started}

    def ctx_of(self, *slots, self_slot="B"):
        lay = {"boot": {"steamos": {"self": self_slot, "slots": list(slots)}}}
        return M.OvlCtx(M.ovl_layout_pairs(lay), M.ovl_layout_seen(lay))

    def test_entry_mark_unpaired(self):
        # With the dump's pairs and what its walk vouches for: one it never
        # saw (copied up after it read the upper) is "lower-unpaired"; one
        # it paired, by any name of its inode, with this value and lower
        # path, "lower"; one it saw and left is a disagreement with its
        # pairing and stays strict ("lower").  One paired with another
        # lower path (or value) wasn't seen as it is now: the ctime decides.
        self.entry_tree()
        u, name = self.UPPER, os.fsdecode(b"caf\xe9")
        rels = ["lkabs", "lkup", "fifo", name, "h1", "h3"]
        origins = {r: self.REWRITTEN for r in rels}
        null = self.REWRITTEN[:5] + bytes(16) + self.REWRITTEN[21:]
        origins["fifo"] = null
        pairs_b = [
            {"path_hex": "636166e9", "lower_hex": "636166e9", "origin": self.REWRITTEN.hex()},
            {"path": "h1", "lower": "h1", "origin": self.REWRITTEN.hex()},
            {"path": "lkabs", "lower": "elsewhere", "origin": self.REWRITTEN.hex()},
        ]
        layout = {"boot": {"steamos": {"self": "B", "slots": [
            self.walked("A", [{"path": "lkabs", "lower": "lkabs", "origin": self.REWRITTEN.hex()}]),
            self.walked("B", pairs_b, ["fifo"]),
        ]}}}
        pairs, seen = M.ovl_layout_pairs(layout), M.ovl_layout_seen(layout)
        self.assertEqual(set(pairs), set(M.STEAMOS_UPPER_ROOTS))
        self.assertIn((b"lkabs", b"lkabs", self.REWRITTEN), pairs["var/mnt/" + u])
        self.assertEqual(seen, {u: (frozenset({b"fifo"}), 0), "var/mnt/" + u: (frozenset(), 0)})
        got = self.entry_marks(rels, origins, M.OvlCtx(pairs, seen))
        self.assertEqual(got, {"lkabs": "lower-unpaired",          # paired with another lower path: unseen, newer
                               "fifo": "lower-null",               # seen, left unpaired: strict
                               "lkup": "lower-unpaired",           # never seen: the copy-up race
                               name: "lower", "h1": "lower", "h3": "lower"})
        # A walk after them all: the unseen were there to be seen, strict.
        late = self.ctx_of(self.walked("B", pairs_b, ["fifo"], started=self.LATE))
        self.assertEqual(self.entry_marks(["lkabs", "lkup"], origins, late), {"lkabs": "lower", "lkup": "lower"})
        # Without a layout's pairs: as before.
        self.assertEqual(self.entry_marks(["lkup"], origins, M.OvlCtx(None)), {"lkup": "lower"})
        # A slot without the seen list (an older dump), no etc_origins, no
        # walk error count or start (a dump from before them), or a start
        # or count holt doesn't write: strict, never "-unpaired".
        h1 = [{"path": "h1", "lower": "h1", "origin": self.REWRITTEN.hex()}]
        full = self.walked("B", h1)
        older = [{"slot": "B"}, {"slot": "B", "etc_origins": h1},
                 {"slot": "B", "etc_origins_seen_unpaired": [{"path": "h1", "why": "other-file"}]}]
        older += [{k: v for k, v in full.items() if k != gone} for gone in ("etc_origins_walk_errors", "etc_origins_walk_started")]
        older += [{**full, "etc_origins_walk_started": t} for t in ("1765400000", "1765400000.5", "x.000000000", 1765400000, None)]
        older += [{**full, "etc_origins_walk_errors": e} for e in (True, "0", None, 0.0)]
        for slot in older:
            ctx = self.ctx_of(slot)
            self.assertEqual(ctx.seen[u], None, slot)
            self.assertEqual(self.entry_marks(["lkup"], origins, ctx), {"lkup": "lower"}, slot)
        # A seen list with an item it can't read, or a dump that saw no
        # entry at all (a walk that found nothing): strict too.
        for left in ([{"path_hex": "6", "why": "x"}], [{"why": "x"}], ["x"]):
            lay = {"boot": {"steamos": {"self": "B", "slots": [{**self.walked("B"), "etc_origins_seen_unpaired": left}]}}}
            self.assertEqual(M.ovl_layout_seen(lay)[u], None, left)
        nothing = {"boot": {"steamos": {"self": "B", "slots": [self.walked("B")]}}}
        self.assertEqual(M.ovl_layout_seen(nothing)[u], None)
        # Not SteamOS's layout, or items that aren't pairs.
        self.assertIsNone(M.ovl_layout_pairs({"boot": {}}))
        self.assertIsNone(M.ovl_layout_pairs(None))
        self.assertIsNone(M.ovl_layout_seen(None))
        bad = {"boot": {"steamos": {"self": "A", "slots": [{"slot": "A", "etc_origins": [
            {"path": "a", "path_hex": "61", "lower": "a", "origin": "00"}, {"lower": "a", "origin": "00"},
            {"path": "a", "lower": "a", "origin": "zz"}, {"path_hex": "6", "lower": "a", "origin": "00"},
            {"path_hex": "6A", "lower": "a", "origin": "00"}, {"path_hex": "61 62", "lower": "a", "origin": "00"},
            {"path": "a", "lower": "a", "origin": "0A"}, {"path": "a", "lower": "a", "origin": ""}, "x"]}]}}}
        self.assertEqual(M.ovl_layout_pairs(bad), {t: set() for t in M.STEAMOS_UPPER_ROOTS})

    def test_entry_mark_empty_pairing_fails(self):
        # The dump saw every entry and paired none (a pairing that
        # regressed): each stays "lower", load leaves it, and as restored it
        # names nothing: lower -> unknown, a FAIL, not a pass.
        self.entry_tree()
        u = self.UPPER
        rels = ["lkabs", "lkup", "h1", "h3"]
        origins = {r: self.REWRITTEN for r in rels}
        got = self.entry_marks(rels, origins, self.ctx_of(self.walked("B", left=rels)))
        self.assertEqual(got, {r: "lower" for r in rels})
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=(got["lkup"], "unknown"), rel=f"{u}/lkup")
        self.assertEqual(rc, 1, out)
        self.assertTrue(self.unexpected(out)[0].startswith(f"xattrs: {u}/lkup ({M.OVL_MARK}: b'lower' -> b'unknown')"), out)
        # The same entry never seen by the dump, copied up after its walk:
        # the race, kept and naming nothing: a pass.
        got = self.entry_marks(["lkup"], origins, self.ctx_of(self.walked("B", left=["h1"])))
        self.assertEqual(got, {"lkup": "lower-unpaired"})
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=(got["lkup"], "unknown"), rel=f"{u}/lkup")
        self.assertEqual(rc, 0, out)
        # ... but there before the walk started: a walk that missed it (a
        # bug), strict: lower -> unknown FAILs.
        got = self.entry_marks(["lkup"], origins, self.ctx_of(self.walked("B", left=["h1"], started=self.LATE)))
        self.assertEqual(got, {"lkup": "lower"})

    def test_entry_mark_walk_errors(self):
        # The walk met errors (an unreadable directory drops a subtree, an
        # unreadable xattr an entry): it can't vouch for what it missed, so
        # none of the slot's entries gets the leniency, however new.
        self.entry_tree()
        u = self.UPPER
        origins = {"lkup": self.REWRITTEN}
        for errors, want in ((0, "lower-unpaired"), (1, "lower"), (7, "lower")):
            ctx = self.ctx_of(self.walked("B", left=["h1"], errors=errors))
            self.assertEqual(ctx.seen[u] is None, errors != 0)
            self.assertEqual(self.entry_marks(["lkup"], origins, ctx), {"lkup": want}, errors)

    def test_entry_mark_ctime(self):
        # An entry the dump never saw is the copy-up race only when its
        # upper inode's ctime is at or after the walk's start (a copy-up
        # renames its inode into the upper: a new ctime); older, it was
        # there to be seen: strict.
        self.entry_tree()
        u = self.UPPER
        origins = {"lkup": self.REWRITTEN}
        c = os.lstat(self.root / u / "lkup").st_ctime_ns
        for started, want in ((c - 10**9, "lower-unpaired"), (c, "lower-unpaired"), (c + 1, "lower"), (c + 10**9, "lower")):
            ctx = self.ctx_of(self.walked("B", left=["h1"], started=self.stamp(started)))
            self.assertEqual(ctx.seen[u], (frozenset({b"h1"}), started))
            self.assertEqual(self.entry_marks(["lkup"], origins, ctx), {"lkup": want}, started - c)
        # The time as holt writes it, parsed exactly.
        self.assertEqual(M.ovl_walk_started("1765400000.000000001"), 1765400000 * 10**9 + 1)
        for bad in ("1765400000", "1765400000.00000001", "-1.000000000", " 1.000000000", "1.000000000\n", 1, None):
            self.assertIsNone(M.ovl_walk_started(bad), bad)

    def test_entry_mark_renamed_onto_paired(self):
        # The dump paired h1 with the value it had then; after the walk a
        # file was renamed onto h1 (or it was copied up anew), and h1 now
        # holds another value naming its lower file.  Its path alone doesn't
        # make it seen: (path, lower path, value) must match a pair, so it is
        # unseen and its ctime decides.
        self.entry_tree()
        u = self.UPPER
        origins = {"h1": self.REWRITTEN}
        then = [{"path": "h1", "lower": "h1", "origin": self.ORIGIN.hex()}]
        c = os.lstat(self.root / u / "h1").st_ctime_ns
        ctx = self.ctx_of(self.walked("B", then, started=self.stamp(c)))
        self.assertEqual(self.entry_marks(["h1", "h3"], origins | {"h3": self.REWRITTEN}, ctx),
                         {"h1": "lower-unpaired", "h3": "lower-unpaired"})
        # The race's outcome: kept and naming nothing as restored, a pass.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("lower-unpaired", "unknown"), rel=f"{u}/h1")
        self.assertEqual(rc, 0, out)
        # Older than the walk: the dump saw some other h1, strict.
        ctx = self.ctx_of(self.walked("B", then, started=self.stamp(c + 1)))
        self.assertEqual(self.entry_marks(["h1"], origins, ctx), {"h1": "lower"})
        # Paired with this very value and lower path: "lower", whatever the
        # time.
        now = [{"path": "h1", "lower": "h1", "origin": self.REWRITTEN.hex()}]
        for started in (self.OLD, self.LATE):
            self.assertEqual(self.entry_marks(["h1"], origins, self.ctx_of(self.walked("B", now, started=started))), {"h1": "lower"})

    def test_entry_mark_one_filesystem(self):
        # An entry on another filesystem than its upper root (a mount point
        # below it): holt reads none there, so no mark.
        self.entry_tree()
        real = os.lstat
        h1 = str(self.root / self.UPPER / "h1")

        def lstat(p, *a, **k):
            st = real(p, *a, **k)
            if str(p) == h1:
                return os.stat_result((st.st_mode, st.st_ino, st.st_dev + 1) + tuple(st)[3:])
            return st
        with mock.patch.object(M.os, "lstat", lstat):
            got = self.entry_marks(["h1", "lkabs"], {"h1": self.REWRITTEN, "lkabs": self.REWRITTEN})
        self.assertEqual(got, {"h1": None, "lkabs": "lower"})

    def test_entry_origin_kept_unpaired(self):
        # Copied up after the dump read the upper: load had no pair, the
        # bytes come back as they were and name no inode as restored.
        e = self.ENTRY
        for before in ("lower-unpaired", "lower-null-unpaired", "other"):
            rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=(before, "unknown"), rel=e)
            self.assertEqual(rc, 0, f"{before}: {out}")
            self.assertIn("SteamOS: 1 copied-up entries below the /etc uppers that load had no pair for", out)
        # As restored they name another inode: FAIL.
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("lower-unpaired", "other"), rel=e)
        self.assertEqual(rc, 1, out)
        self.assertTrue(self.unexpected(out)[0].startswith(f"xattrs: {e} ({M.OVL_MARK}: b'lower-unpaired' -> b'other')"), out)
        # Paired, yet left as it was (load should have rewritten it): FAIL,
        # whatever it names.
        for after in ("unknown", "other"):
            rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("lower", after), rel=e)
            self.assertEqual(rc, 1, f"{after}: {out}")
        # Unpaired yet rewritten, or its bytes changed: FAIL.
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, marks=("lower-unpaired", "unknown"), rel=e)
        self.assertEqual(rc, 1, out)
        rc, out = self.origins(self.ORIGIN, self.REWRITTEN, marks=("lower-unpaired", "lower"), rel=e)
        self.assertEqual(rc, 1, out)
        # Not for the upper roots themselves (load always has the root's).
        rc, out = self.origins(self.ORIGIN, self.ORIGIN, marks=("other", "unknown"))
        self.assertEqual(rc, 1, out)

    def test_layout_argument(self):
        seen = []
        lay = self.t / "layout.json"
        lay.write_text(json.dumps({"boot": {"steamos": {"self": "A"}}}))
        with mock.patch.object(M, "write", lambda *a: seen.append(a)), \
                mock.patch.object(M.sys, "argv", ["bs1-manifest", "R", "O", "--layout", str(lay)]):
            self.assertEqual(M.main(), 0)
        with mock.patch.object(M, "write", lambda *a: seen.append(a)), mock.patch.object(M.sys, "argv", ["bs1-manifest", "R", "O"]):
            self.assertEqual(M.main(), 0)
        self.assertEqual(seen, [("R", "O", {"boot": {"steamos": {"self": "A"}}}), ("R", "O")])

    def test_not_steamos(self):
        (self.root / M.STEAMOS_SOURCE).unlink()
        (self.root / "var/mnt" / M.STEAMOS_SOURCE).unlink()
        a = self.manifest("a.tsv")
        self.assertFalse(any(ln.startswith(M.STEAMOS_CONF + "\t") for ln in a.read_text().splitlines()))
        rc, out = self.after(("usr/bin/bash", "changed"))
        self.assertNotIn("SteamOS: ", out)
        # Its lists only where the baseline is SteamOS's.
        self.assertTrue(M.expected("var/mnt/var/lib/systemd/random-seed", None, steamos=True))
        self.assertFalse(M.expected("var/mnt/var/lib/systemd/random-seed", None))
        self.assertTrue(M.expected("var/lib/systemd/random-seed", None))
        self.assertFalse(M.expected("var/mnt/usr/lib/x", None, steamos=True))


def bash_functions(path, *names):
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


class TestCommon(unittest.TestCase):
    """bs1-common's is_steamos, internal_mounts, check_coverage,
    mount_hints, steamos_automounts and steamos_hold_updates on the fake
    dump, with fake findmnt, lsblk, mount and systemctl."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.ro = self.t / "ro"
        self.log = self.t / "mount.log"
        # The hints' by-partlabel links, here, leading to the disk's nodes.
        links = self.t / "by-partlabel"
        links.mkdir()
        d = layout()
        for s in d["storage"]["backup_sources"]:
            m = s.get("mount")
            if m:
                lab = m["device"].rsplit("/", 1)[1]
                os.symlink(f"/dev/nvme0n1p{NUM[lab]}", links / lab)
                m["device"] = str(links / lab)
                if m.get("command"):
                    m["command"][2] = m["device"]
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps(d))
        exe(self.bin / "mount", f'#!/bin/sh\necho "$*" >>"{self.log}"\n')
        # Mounted: the booted slot's three, the ESP and home (by name).
        exe(self.bin / "findmnt", '#!/bin/sh\ncase "$*" in\n-rno\\ SOURCE) printf "%s\\n" /dev/nvme0n1p5 /dev/nvme0n1p7 /dev/nvme0n1p3 /dev/nvme0n1p1 /dev/nvme0n1p8 ;;\n'
                                  '-rno\\ MAJ:MIN) printf "%s\\n" 0:40 259:7 259:3 259:1 259:8 ;;\n-vno\\ SOURCE\\ /) echo /dev/nvme0n1p5 ;;\n*) exit 1 ;;\nesac\n')
        rows = " ".join(f'"/dev/nvme0n1p{n} /dev/nvme0n1p{n} 259:{n} {FSTYPE[lab]}"' for lab, n in NUM.items())
        exe(self.bin / "lsblk", '#!/bin/sh\ncase "$*" in\n-no\\ PARTLABEL\\ /dev/nvme0n1p5) echo rootfs-B ;;\n'
                                f'*) printf "%s\\n" "/dev/nvme0n1 /dev/nvme0n1 259:0" {rows} ;;\nesac\n')

    def sh(self, body, on_disk="return 0", steamos="return 0", lib_names=("internal_mounts", "check_coverage", "mount_hints")):
        lib = bash_functions(BS1 / "bs1-common", *lib_names)
        script = (f'set -uo pipefail\nREAL_FS="ext2|ext3|ext4|xfs|btrfs|vfat"\nRO_MOUNTS="{self.ro}"\n'
                  f'is_ostree() {{ return 1; }}\nis_abroot() {{ return 1; }}\nis_steamos() {{ {steamos}; }}\n'
                  f'on_disk() {{ {on_disk}; }}\ndie() {{ echo "DIE: $*"; exit 1; }}\nsay() {{ echo "SAY: $*"; }}\n'
                  f'must() {{ "$@" || die "this failed: $*"; }}\n{lib}\n{body}\n')
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})

    def test_is_steamos(self):
        osrel = self.t / "os-release"
        lib = bash_functions(BS1 / "bs1-common", "is_steamos").replace("/etc/os-release", str(osrel))
        env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"}

        def run():
            return subprocess.run(["bash", "-c", f"{lib}\nis_steamos"], env=env).returncode

        osrel.write_text("NAME=\"SteamOS\"\nID=steamos\nID_LIKE=arch\n")
        self.assertEqual(run(), 0)
        osrel.write_text("ID=arch\n")
        self.assertEqual(run(), 1)
        # SteamOS's ID with / on no rootfs-A/B partition: not this layout.
        osrel.write_text("ID=steamos\n")
        exe(self.bin / "lsblk", "#!/bin/sh\necho root\n")
        self.assertEqual(run(), 1)

    def test_eight_paths(self):
        r = self.sh(f'internal_mounts nvme0n1 "{self.layout}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [
            "/\t/\tbtrfs", "/efi\t/efi\tvfat", "/esp\t/esp\tvfat", "/home\t/home\text4", "/var\t/var\text4",
            f"/var/mnt\t{self.ro}/var/mnt\tbtrfs", f"/var/mnt/efi\t{self.ro}/var/mnt/efi\tvfat", f"/var/mnt/var\t{self.ro}/var/mnt/var\text4"])

    def test_no_layout(self):
        r = self.sh('internal_mounts nvme0n1 ""; echo "rc=$?"')
        self.assertIn("rc=1", r.stdout)
        self.assertIn("ABRoot and SteamOS the tree is read from a layout", r.stderr)

    def test_coverage_by_partlabel_hints(self):
        # Without the layout, the other slot's three are unmounted: a stop.
        r = self.sh('check_coverage nvme0n1; echo passed')
        self.assertIn("DIE: /dev/nvme0n1p2 (vfat) isn't mounted", r.stdout)
        # With it, its hints name by-partlabel links, which lead to them.
        r = self.sh(f'check_coverage nvme0n1 "{self.layout}"; echo passed')
        self.assertEqual(r.stdout.strip(), "passed", r.stdout + r.stderr)

    def test_mount_hints(self):
        hb = self.t / "hb"
        hb.mkdir()
        exe(hb / "bko-holt", f'#!/bin/sh\necho "bko-holt $*" >>"{self.log}"\n')
        r = self.sh(f'BIN="{hb}"\nmount_hints nvme0n1 "{self.layout}"; echo done')
        self.assertEqual(r.stdout.strip().splitlines()[-1], "done", r.stdout + r.stderr)
        links = self.t / "by-partlabel"
        # In path order: the other rootfs first, its efi and var under it.
        self.assertEqual(self.log.read_text().splitlines(), [
            f"bko-holt ro-mount {links}/rootfs-A {self.ro}/var/mnt",
            f"-t vfat -o ro,nodev,nosuid,noexec {links}/efi-A {self.ro}/var/mnt/efi",
            f"bko-holt ro-mount {links}/var-A {self.ro}/var/mnt/var"])

    def test_automounts_and_hold(self):
        calls = self.t / "systemctl.log"
        exe(self.bin / "systemctl", f'#!/bin/sh\necho "$*" >>"{calls}"\ncase "$*" in "is-active atomupd.service") echo activating; exit 3 ;; is-active*) echo inactive; exit 3 ;; esac\n')
        names = ("steamos_automounts", "steamos_hold_updates")
        r = self.sh("steamos_automounts; steamos_hold_updates", lib_names=names)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(calls.read_text().splitlines(), [
            "is-active atomupd.service", "stop atomupd.service", "is-active rauc.service",
            "mask --runtime atomupd.service rauc.service"])
        self.assertIn("SAY: stopped atomupd.service for this boot", r.stdout)
        self.assertIn("SAY: masked atomupd.service and rauc.service for this boot", r.stdout)
        # Elsewhere: nothing.
        calls.unlink()
        r = self.sh("steamos_automounts; steamos_hold_updates; echo done", steamos="return 1", lib_names=names)
        self.assertEqual(r.stdout.strip(), "done")
        self.assertFalse(calls.exists())

    def test_updaters_and_gates(self):
        common = (BS1 / "bs1-common").read_text()
        self.assertRegex(common, r'(?m)^UPDATERS="[^"]*\batomupd rauc\b')
        self.assertIn("if is_ostree || is_abroot || is_steamos || is_sysupdate || is_puppy || is_easyos || is_overlayroot; then", common)
        self.assertIn("if is_abroot || is_steamos || is_puppy || is_easyos; then mount_hints", common)


class TestAdopt(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.text = (BS1 / "bs1-adopt").read_text()

    def run_sh(self, body, distro="steamos"):
        lib = bash_functions(BS1 / "bs1-adopt", "image_system", "pkg_install")
        r = subprocess.run(["bash", "-c", f"distro={distro}\n{lib}\n{body}"], capture_output=True, text=True)
        return r

    def test_image_system(self):
        r = self.run_sh('image_system; echo "rc=$?"')
        self.assertEqual(r.stdout.split(), ["SteamOS", "rc=0"])
        r = self.run_sh('image_system; echo "rc=$?"', distro="arch")
        self.assertEqual(r.stdout.split(), ["rc=1"])

    def test_installs_nothing(self):
        if os.path.exists("/run/ostree-booted"):
            self.skipTest("an ostree machine: pkg_install's own guard comes first")
        r = self.run_sh('pkg_install openssh-server openssh-server openssh openssh x x x x x x x x; echo "rc=$?"')
        self.assertIn("rc=1", r.stdout)
        self.assertIn("this SteamOS system lacks openssh", r.stderr)
        self.assertIn("installs nothing on an image system", r.stderr)

    def keep_sh(self, sshd_config):
        lib = bash_functions(BS1 / "bs1-adopt", "steamos_keep").replace("/etc/ssh/sshd_config 2>", f"{sshd_config} 2>")
        m = re.search(r'^STEAMOS_KEEP_LINES="[^"]*"\n', self.text, re.M)
        self.assertIsNotNone(m)
        keep = self.t / "atomic-update.conf.d" / "bko.conf"
        r = subprocess.run(["bash", "-c", f'STEAMOS_KEEP="{keep}"\n{m.group(0)}{lib}\nsteamos_keep'], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return keep, r.stdout

    def test_keep_list(self):
        cfg = self.t / "sshd_config"
        cfg.write_text("Include /etc/ssh/sshd_config.d/*.conf\n")
        keep = self.t / "atomic-update.conf.d" / "bko.conf"
        keep.parent.mkdir()
        # The seed's file (steamos-bootstrap.sh): lines added, none removed.
        keep.write_text("# seed\n/etc/hostname\n/etc/ssh/bko_authorized_keys/*\n")
        _, out = self.keep_sh(cfg)
        lines = keep.read_text().splitlines()
        self.assertEqual(lines[:3], ["# seed", "/etc/hostname", "/etc/ssh/bko_authorized_keys/*"])
        self.assertEqual(lines.count("/etc/hostname"), 1)
        for want in ("/etc/ssh/sshd_config.d/*", "/etc/systemd/system/multi-user.target.wants/sshd.service",
                     "/etc/systemd/system/multi-user.target.wants/avahi-daemon.service", "/etc/firewalld/zones/*"):
            self.assertIn(want, lines)
        self.assertNotIn("/etc/ssh/sshd_config", lines)
        self.assertFalse(any("bko-slot" in x for x in lines))
        self.assertIn("lines added", out)
        _, out = self.keep_sh(cfg)
        self.assertEqual(out.strip(), f"unchanged: {keep}")
        # sshd_config itself only when BackShot1 wrote into it.
        cfg.write_text("# BackShot1: root by key\nPermitRootLogin prohibit-password\n")
        _, out = self.keep_sh(cfg)
        self.assertIn("/etc/ssh/sshd_config", keep.read_text().splitlines())

    def test_wired(self):
        self.assertRegex(self.text, r'(?m)^if \[\[ \$distro == steamos \]\]; then\n.*\n    steamos_no_automount \|\| exit 1\n.*\n    steamos_keep\nfi')

    def adopted(self, body):
        """BODY with bs1-adopt's sleep and udev functions, their files under self.t."""
        lib = bash_functions(BS1 / "bs1-adopt", "no_sleep", "sleep_on", "steamos_no_automount")
        names = "".join(re.search(rf'^{v}=.*\n', self.text, re.M).group(0) for v in ("SLEEP_DROPINS", "SLEEP_LAST", "SLEEP_HEAD", "STEAMOS_UDEV"))
        exe(self.t / "udevadm", f'#!/bin/sh\necho "$*" >>"{self.t}/udevadm.log"\n')
        names = names.replace("/etc/", f"{self.t}/etc/")
        r = subprocess.run(["bash", "-c", f"set -euo pipefail\ninit=systemd\n{names}{lib}\n{body}"], capture_output=True, text=True,
                           env={**os.environ, "PATH": f"{self.t}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def seed(self):
        """What steamos-bootstrap.sh writes, with its upper at self.t/etc."""
        t = (REALWORLD / "steamos-bootstrap.sh").read_text()
        a = t.index("[[ ! -e $L/systemd/sleep.conf.d ]]")
        b = t.index('chmod 644 "$U/udev/rules.d/98-backshot1.rules"')
        (self.t / "etc/systemd").mkdir(parents=True)
        r = subprocess.run(["bash", "-c", f'set -euo pipefail\ndie() {{ echo "$*" >&2; exit 1; }}\nL={self.t}/lower\nU={self.t}/etc\n{t[a:b]}'],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    FILES = ("etc/systemd/sleep.conf.d/90-backshot1.conf", "etc/systemd/sleep.conf.d/zz-backshot1.conf", "etc/udev/rules.d/98-backshot1.rules")

    def test_seed_is_adopts(self):
        """The seed's files, word for word: adopt then changes none."""
        self.seed()
        out = self.adopted("distro=steamos; no_sleep; steamos_no_automount")
        self.assertEqual(out.splitlines(), [f"unchanged: {self.t}/{f}" for f in self.FILES])
        self.assertFalse((self.t / "udevadm.log").exists())
        shutil.rmtree(self.t / "etc")
        out = self.adopted("distro=steamos; no_sleep; steamos_no_automount")
        self.assertEqual(out.splitlines(), [f"wrote {self.t}/{f}" for f in self.FILES])
        self.assertEqual((self.t / "udevadm.log").read_text(), "control --reload\n")
        # Both on the keep lists, the seed's and adopt's.
        t = (REALWORLD / "steamos-bootstrap.sh").read_text()
        keep = t[t.index("keep=("):t.index(")", t.index("keep=("))].split()
        for f in self.FILES:
            self.assertIn("/" + f, keep)
            self.assertRegex(self.text, rf'(?m)^/{re.escape(f)}$')
        # --sleep-on takes both drop-ins away, and their directory.
        self.adopted("sleep_on")
        self.assertFalse((self.t / "etc/systemd/sleep.conf.d").exists())

    def test_sleep_elsewhere(self):
        self.adopted("distro=debian; no_sleep")
        self.assertEqual(os.listdir(self.t / "etc/systemd/sleep.conf.d"), ["90-backshot1.conf"])

    def test_sleep_wins_over_39s(self):
        # 3.9's /usr/lib/systemd/sleep.conf.d/steamos-suspend-then-hibernate.conf
        # allows hibernation; drop-ins are read in name order, the last wins.
        ours = re.search(r"(?m)^SLEEP_LAST=/etc/systemd/sleep\.conf\.d/(.*)$", self.text).group(1)
        self.assertGreater(ours, "steamos-suspend-then-hibernate.conf")

    def test_udev_rule(self):
        # After the by-label links are made, before either build's automounter.
        ours = "98-backshot1.rules"
        for before, after in (("60-persistent-storage.rules", "99-steamos-automount.rules"), ("80-udisks2.rules", "99-holo-automount.rules")):
            self.assertEqual(sorted([after, ours, before]), [before, ours, after])
        self.seed()
        rules = [ln for ln in (self.t / self.FILES[2]).read_text().splitlines() if not ln.startswith("#")]
        self.assertEqual(rules, ['SUBSYSTEM=="block", KERNEL=="mmcblk*|sd*", ENV{ID_FS_LABEL}=="bs1-*", ENV{ID_FS_USAGE}=""'])
        # Every Linux testbed's drive has such a label.
        for c in ("a100", "x13", "g3"):
            self.assertRegex((BS1 / f"{c}.conf").read_text(), r"(?m)^BACKUP_LABEL=bs1-")

    def test_seed_refuses_a_merged_sleep_dir(self):
        (self.t / "lower/systemd/sleep.conf.d").mkdir(parents=True)
        with self.assertRaisesRegex(AssertionError, "would be merged"):
            self.seed()


class TestWiring(unittest.TestCase):
    """bs1-backup, bs1-verify, backshot1 and bs1-qemu.py call the SteamOS
    pieces where the spec puts them."""

    def test_backup(self):
        t = (BS1 / "bs1-backup").read_text()
        self.assertIn("is_abroot || is_steamos || is_puppy || is_easyos || check_coverage", t)
        self.assertRegex(t, r"is_ostree \|\| is_abroot \|\| is_steamos")
        # Held and recorded before the dump; refused if they moved.
        self.assertLess(t.index("steamos_hold_updates"), t.index("steamos-after.txt"))
        self.assertIn("bs1-steamos", t)
        self.assertIn("slots.txt", t)
        # atomupd let go before the check that refuses a running updater, in
        # --preflight too; asked before the stop and after the mask.
        gate = t.index("if is_steamos; then\n    why=$(steamos_busy)")
        self.assertRegex(t[gate:], r'^if is_steamos; then\n    why=\$\(steamos_busy\) \|\| die "\$why"\n    steamos_hold_updates\n'
                                   r'    why=\$\(steamos_busy\) \|\| die [^\n]*\$why"\nfi\n'
                                   r'if is_ostree \|\| is_abroot \|\| is_steamos \|\| is_sysupdate; then\n    for u in \$UPDATERS')
        self.assertLess(gate, t.index("== --preflight ]]; then\n    say"))
        # The automounts triggered before each coverage check on SteamOS.
        for m in re.finditer(r"\n *steamos_automounts\n", t):
            self.assertIn("check_coverage", t[m.end():m.end() + 2500], t[m.start():m.end() + 80])
        self.assertEqual(len(re.findall(r"\n *steamos_automounts\n", t)), 3)
        # The baseline's manifest gets the dump's layout on SteamOS (which
        # copied-up /etc upper entries load rewrites), after the dump.
        self.assertIn('is_steamos && manifest_opts=(--layout "$RUN/layout.json")', t)
        self.assertLess(t.index('>"$RUN/layout.json"'), t.index('manifest.tsv" ${manifest_opts[@]+"${manifest_opts[@]}"}'))

    def probe_alt(self, mounts, d):
        """PROBE_ALT in sh, with findmnt faked from MOUNTS: (target, source, fsroot)."""
        q = load("bs1_qemu_probe_alt", BS1 / "bs1-qemu.py")
        with tempfile.TemporaryDirectory() as tmp:
            table = Path(tmp) / "mounts"
            table.write_text("".join(f"{a} {b} {c}\n" for a, b, c in mounts))
            fake = Path(tmp) / "findmnt"
            # --target D: the longest target that is D or a parent of it; -S SRC: TARGET FSROOT rows.
            fake.write_text(f"""#!/bin/sh
case " $* " in
*" -S "*) s=$(echo "$*" | sed 's/.*-S //'); s=${{s%\\"}}; s=${{s#\\"}}
          awk -v s="$s" '$2 == s {{ print $1, $3 }}' {table} ;;
*) d=$(echo "$*" | sed 's/.*--target //'); col=1
   case "$*" in *SOURCE*) col=2 ;; *FSROOT*) col=3 ;; esac
   awk -v d="$d" -v c=$col '{{ t = $1; if (d == t || index(d, (t == "/" ? "" : t) "/") == 1) if (length(t) > n) {{ n = length(t); v = $c }} }} END {{ print v }}' {table} ;;
esac
""")
            fake.chmod(0o755)
            r = subprocess.run(["sh", "-c", f"d={d}; {q.PROBE_ALT}"], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{tmp}:{os.environ['PATH']}"})
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.strip()

    def test_probe_alt(self):
        # SteamOS: /var/tmp is bound from home's offload; the tree has it under /home.
        steamos = [("/", "/dev/nvme0n1p5", "/"), ("/var", "/dev/nvme0n1p7", "/"), ("/home", "/dev/nvme0n1p8", "/"),
                   ("/var/tmp", "/dev/nvme0n1p8", "/.steamos/offload/var/tmp")]
        self.assertEqual(self.probe_alt(steamos, "/var/tmp"), "PROBE_ALT=/home/.steamos/offload/var/tmp")
        self.assertEqual(self.probe_alt(steamos, "/var/lib"), "")
        # A plain /var, and a btrfs root subvolume with nothing mounted whole: no other place.
        self.assertEqual(self.probe_alt([("/", "/dev/vda2", "/"), ("/var", "/dev/vda3", "/")], "/var/tmp"), "")
        self.assertEqual(self.probe_alt([("/", "/dev/vda2", "/@"), ("/home", "/dev/vda2", "/@home")], "/var/tmp"), "")

    def test_tree_binds_private(self):
        # make_tree: each bind private before anything is mounted under it,
        # so nothing propagates to the live system (SteamOS: the other slot
        # over /var/mnt, which holds the drive at /var/mnt/bs1-backup).
        t = (BS1 / "bs1-common").read_text()
        body = t[t.index("\nmake_tree() {"):t.index("\n}\n", t.index("\nmake_tree() {"))]
        self.assertRegex(body, r'must mount --bind "\$from" "\$dst"\n *must mount --make-private "\$dst"\n *must mount -o remount,bind,ro "\$dst"')
        self.assertEqual(body.count("mount --bind"), 1)

    def test_verify(self):
        t = (BS1 / "bs1-verify").read_text()
        self.assertIn("is_ostree || is_abroot || is_steamos ||", t)
        self.assertIn('python3 "$STEAMOS_TOOL" boot-check "$RUN/baseline/slots.txt"', t)
        self.assertIn('python3 "$STEAMOS_TOOL" record "$tree_layout" "$TREE"', t)
        self.assertIn("check \"NVRAM has steamcl's entry", t)
        for key in ("self|other", "part", "build", "bko-slot", "partsets", "efi", "esp", "cmdline"):
            self.assertIn(f"ssame '{key}'", t)

    def test_dispatcher_and_qemu(self):
        t = (BS1 / "backshot1").read_text()
        self.assertIn("reboot-other)", t)
        self.assertRegex(t, r"bs1-\{[^}]*\bsteamos\b")
        q = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn('"abroot", "steamos", "sysupdate", "adopt"', q)
        self.assertIn("up = steamos_boots(root, vm, run, restores)", q)

    def test_bootstrap_scripts(self):
        for name in ("steamos-bootstrap.sh", "steamos-bootstrap-qemu.sh"):
            with self.subTest(name=name):
                p = REALWORLD / name
                self.assertTrue(os.access(p, os.X_OK))
                r = subprocess.run(["bash", "-n", str(p)], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
        t = (REALWORLD / "steamos-bootstrap.sh").read_text()
        # The image and its pin, as docs/design/steamos.md has them.
        self.assertIn("IMAGE=steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst", t)
        self.assertIn("IMAGE_SHA256=e55d074791398954a22193013028fdf3aa00b44c87a373a1608aa6b577af81d3", t)
        self.assertIn("efibootmgr -q -c -d \"$DEV\" -p 1 -L SteamOS -l '\\EFI\\steamos\\steamcl.efi'", t)
        self.assertIn('echo a >"$U/bko-slot"', t)
        keep = t[t.index("keep=("):t.index(")", t.index("keep=("))]
        self.assertNotIn("bko-slot", keep)
        # The lines are rsync patterns, never globbed by bash on the stick
        # (S9: the stick's sshd_config.d/50-backotter.conf went in instead).
        with tempfile.TemporaryDirectory() as d:
            r = subprocess.run(["bash", "-c", "shopt -s nullglob\n" + keep + ')\nprintf "%s\\n" "${keep[@]}"'],
                               capture_output=True, text=True, cwd=d)
            self.assertEqual(r.returncode, 0, r.stderr)
            lines = r.stdout.splitlines()
            self.assertIn("/etc/ssh/sshd_config.d/*", lines)
            self.assertIn("/etc/ssh/bko_authorized_keys/*", lines)
            self.assertIn("/etc/systemd/system/multi-user.target.wants/sshd.service", lines)
        # The keep list's directory opaque in var-A's upper, with the lower's
        # entries: a merged one made offline hangs 3.8's post-install (S9).
        self.assertIn('cp -a "$L/atomic-update.conf.d/." "$d/"', t)
        self.assertIn('os.setxattr(sys.argv[1], "trusted.overlay.opaque", b"y")', t)
        self.assertLess(t.index('"trusted.overlay.opaque", b"y"'), t.index('>"$U/atomic-update.conf.d/bko.conf"'))

    def test_bootstrap_keys(self):
        """--keys DIR, as backshot1 bootstrap's {KEYS} gives it, reaches the
        detached run; without it, ../keys beside the inputs."""
        t = (REALWORLD / "steamos-bootstrap.sh").read_text()
        a, b = t.index("# --- Arguments"), t.index("# --- Detaching")
        with tempfile.TemporaryDirectory() as d:
            d = Path(d).resolve()
            (d / "bootstrap/bs-steamos").mkdir(parents=True)
            (d / "keys").mkdir()
            inputs = d / "bootstrap/bs-steamos"

            def args(*words):
                return subprocess.run(["bash", "-c", 'set -euo pipefail\nUSAGE=usage\ndie() { echo "$*" >&2; exit 1; }\n' + t[a:b]
                                       + '\nprintf "%s\\n" "${args[@]}"', str(inputs / "x"), *words], capture_output=True, text=True)
            r = args("--inputs", str(inputs), "--keys", str(d / "keys"), "214532A60C34", "x13")
            self.assertEqual(r.stdout.splitlines(), ["--inputs", str(inputs), "--keys", str(d / "keys"), "214532A60C34", "x13"], r.stderr)
            r = args("--inputs", str(inputs), "214532A60C34", "x13")
            self.assertEqual(r.stdout.splitlines()[2:4], ["--keys", str(d / "bootstrap/keys")])
            r = args("--keys", str(d / "none"), "214532A60C34")
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(f"no directory {d / 'none'}", r.stderr)
        self.assertNotIn('"$inputs/.."', t)

    def test_row(self):
        """rows.json's lib-steamos-x13: x13's run of 2026-12-15, already on
        the REST server, in place of the bootstrap row (bs1-all decision 1)."""
        doc = json.loads((BS1 / "bs1-all" / "rows.json").read_text())
        self.assertFalse([r for r in doc["rows"] if r["id"] == "bs-steamos"])
        row = next(r for r in doc["rows"] if r["id"] == "lib-steamos-x13")
        self.assertEqual((row["kind"], row["run"], row["origin_serial"], row["lane"]),
                         ("library", "steamos-3.9.8-20261215-064141", "214532A60C34", "x13"))
        self.assertEqual((row["attended"], row["unlock"], row["mode"], row["import"]), (False, "none", "cycle", "none"))
        self.assertEqual(row["halves"], ["A", "B"])
        self.assertIn("check-boot", row["extra_checks"])
        self.assertNotIn("waiting", row)

    def test_readme_bootstrap(self):
        """README's backshot1 bootstrap line for x13: the script's arguments,
        its image and its last line."""
        t = (REALWORLD / "steamos-bootstrap.sh").read_text()
        r = (BS1 / "README.md").read_text()
        name = "steamdeck-oobe-system-image-20260707.10-3.8.14.img.zst"
        self.assertIn(f"IMAGE={name}\n", t)
        self.assertIn(f"--input chopin:/bkoscratch/rebuild-inputs/steamos3/{name}", r)
        self.assertEqual(t.rstrip().splitlines()[-1], 'echo "BKO-STEAMOS-INSTALL-OK"')
        self.assertIn("--ok BKO-STEAMOS-INSTALL-OK --limit 90 -- --keys {KEYS} {SERIAL} {HOST}", r)

    def test_bootstrap_qemu_seed(self):
        t = (REALWORLD / "steamos-bootstrap-qemu.sh").read_text()
        for v in ("SEED_AWAKE", "SEED_UDEV"):
            self.assertEqual(t.count(f'on root "${v}"'), 2)      # in A, and in B after the update
        self.assertLess(t.index('on root "$SEED_ORIGINS"'), t.index('on root "$UPDATE_START"'))

    def test_bootstrap_qemu_bounded(self):
        # The rehearsal: no SSH command without a bound, the update detached
        # and polled, a dead guest's QEMU killed by its pid only.
        t = (REALWORLD / "steamos-bootstrap-qemu.sh").read_text()
        self.assertNotIn("timeout 4000", t)
        self.assertIn('on() { on_t 120 "$@"; }', t)
        self.assertIn("systemd-run --quiet --collect --unit=bko-update", t)
        self.assertIn("update_wait 3600", t)
        self.assertNotRegex(t, r"\b(pkill|killall|pgrep)\b")
        self.assertRegex(t, r'kill "\$qemu_pid"')
        self.assertIn("ForwardToConsole=yes", t)
        # A failing assignment from a dead guest doesn't end the script (set -e).
        for v in ("cur", "fa", "fb"):
            self.assertRegex(t, rf"{v}=\$\(on root [^\n]*\) \|\| {v}=\"\"")

    def test_bootstrap_qemu_held_session(self):
        # One root session held over the update, so that no poll's login
        # mounts /run/user/0 under rauc's post-install.
        bash = shtools.bash(4, 4)
        if not bash:
            self.skipTest("steamos-bootstrap-qemu.sh's hold expands an empty OPTS under set -u: needs bash 4.4 or newer "
                          "(on a Mac, Homebrew's bash)")
        t = (REALWORLD / "steamos-bootstrap-qemu.sh").read_text()
        self.assertLess(t.index("if ! hold_open; then"), t.index('elif ! on root "$UPDATE_START"'))
        self.assertIn("trap 'hold_close; ", t)
        for f in ("vm_kill", "vm_off"):
            self.assertRegex(t, rf"(?m)^{f}\(\) \{{[^\n]*\n    hold_close$")
        funcs = t[t.index("\nHOLD="):t.index("\nvm_kill() {")] + t[t.index('\nupdate_rc=""'):t.index("\n# The running slot")]
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            # ssh: the held session says "held" and stays, or drops at once
            # the first time with $W/drop; each one's pid is in $W/pids.
            (d / "ssh").write_text("""#!/bin/sh
echo $$ >>"$W/pids"
[ ! -e "$W/refuse" ] || { echo "Permission denied"; exit 255; }
echo held
if [ -e "$W/drop" ]; then rm "$W/drop"; sleep 1.5; echo "Connection reset"; exit 255; fi
exec sleep 60
""")
            (d / "ssh").chmod(0o755)
            head = f"""set -euo pipefail
export W={d} PATH={d}:$PATH
OPTS=() UPDATE_POLL=poll t1=0 qemu_pid=$$ n=0
on_t() {{ echo poll >>"$W/polls"; [[ $(wc -l <"$W/polls") -lt 6 ]] && echo "running 5%" || echo "exit 0"; }}
"""
            end = """
trap hold_close EXIT
sleep() { command sleep 0.7; }
hold_open || { echo NOT-HELD; exit 3; }
update_wait 60 && echo "rc=$update_rc" || echo FAILED
"""

            def run(console, *flags):
                for f in ("pids", "polls", "drop", "refuse"):
                    (d / f).unlink(missing_ok=True)
                for f in flags:
                    (d / f).touch()
                (d / "console-first.log").write_text(console)
                r = subprocess.run([bash, "-c", head + funcs + end], capture_output=True, text=True, timeout=60)
                pids = (d / "pids").read_text().split()
                for p in pids:      # none outlives the script
                    self.assertFalse(Path("/proc", p).exists(), r.stdout)
                return r.stdout + r.stderr, len(pids)

            started = "systemd[1]: Started [systemd-run] /bin/sh /run/bko-update.sh.\n"
            post = started + "rauc[2450]: Starting post install handler: /usr/lib/rauc/post-install.sh\n"
            out, n = run(started)
            self.assertIn("rc=0", out)
            self.assertEqual(n, 1)
            out, n = run(started, "drop")                   # before the post-install: opened again
            self.assertIn("dropped", out)
            self.assertIn("open again", out)
            self.assertIn("rc=0", out)
            self.assertEqual(n, 2)
            for console in (post, "no journal\n"):          # during it, or no way to tell: no new login
                out, n = run(console, "drop")
                self.assertIn("can't be reopened", out)
                self.assertIn("FAILED", out)
                self.assertEqual(n, 1)
            out, n = run(started, "refuse")
            self.assertIn("no held root session: Permission denied", out)
            self.assertIn("NOT-HELD", out)

    def test_bootstrap_refuses(self):
        # Not the rescue stick, or not root: it stops before anything else.
        r = subprocess.run(["bash", str(REALWORLD / "steamos-bootstrap.sh"), "--inputs", tempfile.gettempdir(), "S7XMNF0Y787118"],
                           capture_output=True, text=True, env={**os.environ, "PATH": "/usr/bin:/bin"})
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, r"must run as root|isn't the BackOtter rescue stick")
        r = subprocess.run(["bash", str(REALWORLD / "steamos-bootstrap.sh"), "bad serial!"], capture_output=True, text=True)
        self.assertIn("isn't a plain serial number", r.stderr)


class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """steamos-bootstrap.sh's Secure Boot refusal (secure_boot_on, run on the
    rescue stick, whose od is uutils'): fails closed, as steamcl isn't
    signed; checked once efivarfs is mounted, before the disk is wiped."""
    SB_TEXT = (REALWORLD / "steamos-bootstrap.sh").read_text()
    SB_ASSIGN = "SB_VAR="
    SB_CALL = 'if secure_boot_on "$SB_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ('wipefs -a "${nodes[@]}"',)

    def sb_body(self):
        return shtools.bash_function(self.SB_TEXT, "secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(shtools.bash_function(self.SB_TEXT, "die") + self.sb_body(), v, first)


if __name__ == "__main__":
    unittest.main()
