"""GNOME OS's guest tools (docs/design/gnome-os.md GN5): gnomeos/slot.py, the /usr slot vm-mount
opens, on the guests' own PARTUUIDs and UKI names; vm-mount's and vm-chroot's GNOME OS mode (their
syntax and wiring); compare.py's GNOME OS tree and its raw partitions (staged as sparse images,
written back, compared byte for byte, an empty slot zeros), on files standing for partitions; and
fingerprint.py's sysupdate kind on gnomeos51's listing.  No VM, no root, no host."""

import hashlib
import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
SLOT = TESTVM / "gnomeos" / "slot.py"
sys.path.insert(0, str(TESTS.parent))

from t2lib import guest_judge as J  # noqa: E402

sys.path.insert(0, str(TESTS))
import shtools  # noqa: E402

# gnomeos51's (GN1's build.txt): 51.1 in A (p2, p3), 51.1-66 in B (p4, p5), each slot's PARTUUIDs the
# halves of its usrhash=.
A_HASH = "0c46e2ae08948a4a37e00748047f983b976e05c49e6c9bb6e7facb7c584578a6"
B_HASH = "8646495206f3fb470a5784bcb1447aed81db9ca58cededc31cca883807e047e5"
USR, VERITY, ROOT = "8484680c-9521-48c6-9c11-b0720656f69e", "77ff5f63-e7b6-4633-acf4-1565b864c0e6", "4f68bce3-e8cd-4db1-96e7-fbcaf984b709"


def uuid(h):
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:32]}"


def part(dev, ptype, h, name):
    return f"{dev} {ptype} {uuid(h)} {name}"


TABLE = [
    "/dev/nbd0p1 c12a7328-f81f-11d2-ba4b-00a0c93ec93b 11111111-2222-4333-8444-555555555555 esp",
    part("/dev/nbd0p2", VERITY, A_HASH[32:], "gnomeos_usr_v_51.1"),
    part("/dev/nbd0p3", USR, A_HASH[:32], "gnomeos_usr_51.1"),
    part("/dev/nbd0p4", VERITY, B_HASH[32:], "gnomeos_usr_v_51.1-66"),
    part("/dev/nbd0p5", USR, B_HASH[:32], "gnomeos_usr_51.1-66"),
    f"/dev/nbd0p6 {ROOT} 99999999-2222-4333-8444-555555555555 root",
]


def load_module(name, path, argv=None):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    m = importlib.util.module_from_spec(spec)
    with mock.patch.object(sys, "argv", argv or [path.name]):
        loader.exec_module(m)
    return m


class Slot(unittest.TestCase):
    def esp(self, *ukis):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        os.makedirs(os.path.join(d.name, "EFI/Linux"))
        for u in ukis:
            Path(d.name, "EFI/Linux", u).touch()
        Path(d.name, "EFI/Linux/gnomeos_51.0.efi.extra.d").mkdir()       # a removed version's leftover
        return d.name

    def run_slot(self, esp, table=TABLE, *version):
        r = subprocess.run([sys.executable, "-I", str(SLOT), esp, *version], input="\n".join(table) + "\n",
                           capture_output=True, text=True)
        return r.returncode, r.stdout.split(), r.stderr

    def test_the_newest_booted_one(self):
        rc, out, err = self.run_slot(self.esp("gnomeos_51.1.efi", "gnomeos_51.1-66.efi"))
        self.assertEqual((rc, out), (0, ["51.1-66", "/dev/nbd0p5", "/dev/nbd0p4", B_HASH]), err)
        # a boot counter isn't part of the version; an update not blessed yet still has tries left
        rc, out, _ = self.run_slot(self.esp("gnomeos_51.1.efi", "gnomeos_51.1-66+2-1.efi"))
        self.assertEqual(out[:1], ["51.1-66"])

    def test_spent_tries_and_a_version_asked_for(self):
        rc, out, _ = self.run_slot(self.esp("gnomeos_51.1.efi", "gnomeos_51.1-66+0-3.efi"))
        self.assertEqual((rc, out), (0, ["51.1", "/dev/nbd0p3", "/dev/nbd0p2", A_HASH]))
        rc, out, _ = self.run_slot(self.esp("gnomeos_51.1.efi", "gnomeos_51.1-66.efi"), TABLE, "51.1")
        self.assertEqual(out[0], "51.1")
        rc, out, err = self.run_slot(self.esp("gnomeos_51.1.efi"), TABLE, "51.2")
        self.assertEqual((rc, out), (1, []))
        self.assertIn("no whole /usr slot of version 51.2 (slots: 51.1 51.1-66)", err)

    def test_empty_and_unfinished_slots_are_no_versions(self):
        empty = TABLE[:3] + [part("/dev/nbd0p4", VERITY, B_HASH[32:], "gnomeos_usr_v_empty"),
                             part("/dev/nbd0p5", USR, B_HASH[:32], "gnomeos_usr_empty"), TABLE[5]]
        rc, out, _ = self.run_slot(self.esp("gnomeos_51.1.efi"), empty)
        self.assertEqual((rc, out[0]), (0, "51.1"))
        busy = TABLE[:3] + [part("/dev/nbd0p4", "cbd16ce6-c684-4b88-a682-abc55864d645", B_HASH[32:], "gnomeos_usr_v_51.1-70"),
                            part("/dev/nbd0p5", "dc0226f3-2b45-4572-844b-c7575b748b24", B_HASH[:32], "gnomeos_usr_51.1-70"), TABLE[5]]
        rc, out, _ = self.run_slot(self.esp("gnomeos_51.1.efi", "gnomeos_51.1-70.efi"), busy)
        self.assertEqual((rc, out[0]), (0, "51.1"))
        rc, out, err = self.run_slot(self.esp("gnomeos_51.1-70.efi"), busy)
        self.assertEqual(rc, 1)
        self.assertIn("no DPS one: an update not finished?", err)
        self.assertIn("no /usr slot with a UKI on the ESP that has tries left (slots: 51.1)", err)

    def test_half_a_pair(self):
        rc, out, err = self.run_slot(self.esp("gnomeos_51.1-66.efi", "gnomeos_51.1.efi"), TABLE[:4] + TABLE[5:])
        self.assertEqual((rc, out[0]), (0, "51.1"), err)
        S = load_module("gnomeos_slot", SLOT)
        found, why = S.slots(TABLE[:4] + TABLE[5:])
        self.assertEqual(sorted(found), ["51.1"])
        self.assertEqual(why, ["version 51.1-66: 0 usr and 1 usr-verity partitions, not one each"])

    def test_no_esp(self):
        rc, out, err = self.run_slot("/nonexistent")
        self.assertEqual(rc, 1)
        self.assertIn("no /usr slot with a UKI on the ESP", err)

    def test_vercmp_is_the_judges(self):
        S = load_module("gnomeos_slot", SLOT)
        vs = ["51.1", "51.1-66", "51.1-70", "51.10", "51.2", "50.6", "51.1~rc1", "51.1^p1", "51", "empty", "51.1a"]
        for a in vs:
            for b in vs:
                self.assertEqual(S.vercmp(a, b), J.uapi_vercmp(a, b), (a, b))
        self.assertEqual(S.vercmp("51.1-66", "51.1"), 1)
        self.assertEqual(S.vercmp("51.1-66", "empty"), 1)


class Scripts(unittest.TestCase):
    def test_parse(self):
        for f in ("vm-mount", "vm-umount", "vm-chroot"):
            r = subprocess.run(["bash", "-n", str(TESTVM / f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def body(self, text, fn):
        i = text.index(f"{fn}() {{")
        return text[i:text.index("\n}\n", i)]

    def test_vm_mount(self):
        """By GPT names, before KDE Linux (whose root partition is of the same type); the top level at
        /, the ESP at /boot; /usr through dm-verity by slot.py's root hash, recorded for vm-umount,
        unless VM_MOUNT_GNOMEOS_USR=no; no fstab."""
        t = (TESTVM / "vm-mount").read_text()
        self.assertLess(t.index("mount_gnomeos; then root=$gnomeos_root"), t.index("mount_kdelinux; then root=$kdelinux_root"))
        b = self.body(t, "mount_gnomeos")
        self.assertIn("[[ $n == gnomeos_usr_* ]]", b)
        self.assertIn('mount_fs "$dev" "$mp" subvolid=5', b)
        self.assertIn('mount_fs "${esps[0]}" "$mp/boot" "$o"', b)
        # (VM_MOUNT_GNOMEOS_ESP_OPTS: ht1.sh's FAT time option, checked as Tiny Hat's are.)
        self.assertIn("o=${VM_MOUNT_GNOMEOS_ESP_OPTS:-}", b)
        self.assertLess(b.index("[[ $o =~ ^[A-Za-z0-9_=,.:-]*$ ]]"), b.index('mount_fs "${esps[0]}" "$mp/boot" "$o"'))
        self.assertIn('[[ ${VM_MOUNT_GNOMEOS_USR:-yes} != no ]] || return 0', b)
        self.assertIn("gnomeos/slot.py", b)
        self.assertIn('veritysetup open "$udev" "$name" "$hdev" "$hash"', b)
        self.assertLess(b.index('veritysetup open'), b.index('echo "dm $name" >>"$state"'))
        self.assertIn('mount -t erofs -o ro "/dev/mapper/$name" "$mp/usr"', b)
        self.assertIn("dev=/dev/mapper/vm-mount-$$-${rootpart##*/}", b)          # open_luks's name
        self.assertIn("[[ -z $gnomeos_root ]] || fstab_file=/dev/null", t)
        self.assertIn("-n $gnomeos_root ||", t)
        self.assertIn('dm) busy dmsetup remove "$name"', (TESTVM / "vm-umount").read_text())

    def test_vm_chroot(self):
        """/etc as systemd-confext mounts it: the base confext under the root's etc, its workdir and
        redirect_dir=on; read-only, the upper as a lower; refused without /usr."""
        t = (TESTVM / "vm-chroot").read_text()
        self.assertIn("lower=$mp/usr/lib/confexts/gnomeos-base-config/etc", t)
        self.assertIn('"lowerdir=$lower,upperdir=$mp/etc,workdir=$mp/.systemd-etc-workdir,redirect_dir=on"', t)
        self.assertIn('"ro,lowerdir=$mp/etc:$lower"', t)
        self.assertIn("VM_MOUNT_GNOMEOS_USR=no?", t)
        self.assertIn('remove_after+=("$mp/.systemd-etc-workdir")', t)         # not on the disk at rest: gone again
        self.assertIn('for i in "${remove_after[@]}"; do rm -rf -- "$i"; done', t)
        self.assertLess(t.index('gnomeos=yes'), t.index('[[ -n $kdelinux || -n $gnomeos || -e $root/etc/fstab'))


class Compare(unittest.TestCase):
    def setUp(self):
        self.C = load_module("compare_under_gnomeos_test", TESTVM / "compare/compare.py", ["compare.py"])
        self.tmp = Path(tempfile.mkdtemp(prefix="t2-gnomeos-cmp-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_the_tree(self):
        C, root = self.C, self.tmp
        (root / "etc").mkdir()
        (root / "boot/EFI/org.gnome.os").mkdir(parents=True)
        self.assertTrue(C.gnomeos(root))
        self.assertTrue(C.rootless(root))
        self.assertFalse(C.kdelinux(root))
        (root / "etc/fstab").symlink_to("/nowhere")
        self.assertFalse(C.gnomeos(root))

    def test_vm_mount_gives_the_dumps_tree(self):
        t = (TESTVM / "compare/compare.py").read_text()
        i = t.index("def vm_mount(")
        self.assertIn('env=dict(os.environ, VM_MOUNT_GNOMEOS_USR="no")', t[i:t.index("\ndef ", i + 1)])

    def blkid(self, table):
        """A stand-in run() for blkid -p -o export, from TABLE {dev: (type, uuid, name)}, and out() for
        blockdev --getsize64."""
        def run(cmd, check=True, quiet=False, **kw):
            t = table.get(cmd[-1])
            text = "" if t is None else f"DEVNAME={cmd[-1]}\nPART_ENTRY_TYPE={t[0]}\nPART_ENTRY_UUID={t[1]}\nPART_ENTRY_NAME={t[2]}\n"
            return subprocess.CompletedProcess(cmd, 0, text, "")
        return run

    def test_raw_partitions(self):
        C = self.C
        table = {"/dev/x1": ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "11111111-2222-4333-8444-555555555555", "esp"),
                 "/dev/x2": (VERITY.upper(), uuid(A_HASH[32:]).upper(), "gnomeos_usr_v_51.1"),
                 "/dev/x3": (USR, uuid(A_HASH[:32]), "gnomeos_usr_51.1"),
                 "/dev/x4": (VERITY, uuid(B_HASH[32:]), "gnomeos_usr_v_empty"),
                 "/dev/x5": (USR, uuid(B_HASH[:32]), "_empty"),
                 "/dev/x6": (ROOT, "99999999-2222-4333-8444-555555555555", "root")}
        with mock.patch.object(C, "run", self.blkid(table)), mock.patch.object(C, "out", lambda cmd, **kw: "4096"):
            raw = C.raw_partitions(list(table))
        self.assertEqual(sorted(raw), ["/dev/x2", "/dev/x3", "/dev/x4", "/dev/x5"])
        self.assertEqual(raw["/dev/x2"], {"partuuid": uuid(A_HASH[32:]), "name": "gnomeos_usr_v_51.1", "size": 4096, "empty": False})
        self.assertTrue(raw["/dev/x4"]["empty"] and raw["/dev/x5"]["empty"])
        table["/dev/x4"] = ("f7362106-3756-44ad-8e7a-24edb3468ad1", uuid(B_HASH[32:]), "gnomeos_usr_v_51.1-70")
        with mock.patch.object(C, "run", self.blkid(table)), mock.patch.object(C, "out", lambda cmd, **kw: "4096"):
            with self.assertRaisesRegex(SystemExit, "an update cut off"):
                C.raw_partitions(list(table))

    def device(self, name, data):
        p = self.tmp / name
        p.write_bytes(data)
        return p

    @staticmethod
    def makes_holes(d, gap):
        """Whether d's file system leaves a seek of GAP bytes before a write a hole."""
        p = d / "holes-probe"
        with open(p, "wb") as f:
            f.seek(gap)
            f.write(b"x")
        try:
            return p.stat().st_blocks * 512 < gap
        finally:
            p.unlink()

    def test_stage_and_write_back(self):
        C = self.C
        data = bytes(3 * 4096) + b"erofs" + bytes(4091) + bytes(C.RAW_CHUNK) + b"tail" + bytes(100)
        src = self.device("src", data)
        img = self.tmp / "stage" / "u.img"
        img.parent.mkdir()
        sha = C.stage_raw(str(src), img)
        self.assertEqual(sha, hashlib.sha256(data).hexdigest())
        self.assertEqual(img.read_bytes(), data)
        self.assertEqual(img.stat().st_mode & 0o777, 0o600)
        if self.makes_holes(img.parent, C.RAW_CHUNK):                     # (APFS, the Mac's: not below 16 MiB)
            self.assertLess(img.stat().st_blocks * 512, len(data))        # its zero blocks are holes
        dst = self.device("dst", bytes(len(data)))                         # a new disk's partition: zeros
        self.assertEqual(C.write_raw(img, str(dst), len(data)), sha)
        self.assertEqual(dst.read_bytes(), data)
        empty = self.device("empty", bytes(5000))
        self.assertEqual(C.write_raw(None, str(empty), 5000), C.zeros_sha256(5000))
        self.assertEqual(C.zeros_sha256(5000), hashlib.sha256(bytes(5000)).hexdigest())

    def test_verdicts(self):
        C = self.C
        raw = {"/dev/a": {"partuuid": "u1", "name": "gnomeos_usr_51.1", "size": 10, "empty": False},
               "/dev/b": {"partuuid": "u2", "name": "gnomeos_usr_51.1-66", "size": 10, "empty": False},
               "/dev/c": {"partuuid": "u3", "name": "_empty", "size": 10, "empty": True},
               "/dev/d": {"partuuid": "u4", "name": "gnomeos_usr_v_51.1", "size": 10, "empty": False}}
        v = C.raw_verdict(raw, {"u1": "h1", "u2": "h2", "u4": "h4"},
                          {"/dev/a": "h1", "/dev/b": "hx", "/dev/c": C.zeros_sha256(10), "/dev/d": None})
        self.assertEqual(v, {"gnomeos_usr_51.1 u1": "same", "gnomeos_usr_51.1-66 u2": "differs",
                             "_empty u3": "zeros", "gnomeos_usr_v_51.1 u4": "no image"})
        self.assertEqual(C.raw_verdict({"/dev/c": raw["/dev/c"]}, {}, {"/dev/c": "h"}), {"_empty u3": "not zeros"})

    def test_restore_rawparts(self):
        """The restored images onto the restored partitions (files here), each read back."""
        C = self.C
        a, b = b"A" * 8192, b"B" * 4096 + bytes(4096)
        stage = self.tmp / "rawpart-rustic-bko"
        stage.mkdir()
        (stage / "u1.img").write_bytes(a)
        (stage / "u2.img").write_bytes(b[:4096])                           # short: a size that isn't the partition's
        devs = {p: str(self.device(f"dst-{p}", bytes(8192))) for p in ("a", "b", "c", "d")}
        layout = types.SimpleNamespace(raw={
            "a": {"partuuid": "u1", "name": "gnomeos_usr_51.1", "size": 8192, "empty": False},
            "b": {"partuuid": "u2", "name": "gnomeos_usr_v_51.1", "size": 8192, "empty": False},
            "c": {"partuuid": "u3", "name": "gnomeos_usr_empty", "size": 8192, "empty": True},
            "d": {"partuuid": "u4", "name": "gnomeos_usr_51.1-66", "size": 8192, "empty": False}})
        src = {"u1": {"sha256": hashlib.sha256(a).hexdigest()}, "u2": {"sha256": hashlib.sha256(b).hexdigest()},
               "u3": {"sha256": None}, "u4": {"sha256": "h4"}}
        v = C.restore_rawparts(layout, types.SimpleNamespace(dev=devs), stage, src)
        self.assertEqual(v, {"gnomeos_usr_51.1 u1": "same", "gnomeos_usr_v_51.1 u2": "an image of 4096 bytes, not 8192",
                             "gnomeos_usr_empty u3": "zeros", "gnomeos_usr_51.1-66 u4": "no image"})
        self.assertEqual(Path(devs["a"]).read_bytes(), a)
        self.assertFalse((stage / "u1.img").exists())                       # written: gone
        self.assertEqual(Path(devs["b"]).read_bytes(), bytes(8192))         # not written

    def test_restore_hardware(self):
        C = self.C
        cfg = types.SimpleNamespace(source_hardware=lambda hw: hw + ["--guest-tpm", "tpm"])
        self.assertEqual(C.restore_hardware(cfg, ["--uefi"], {"gnomeos": {"same_machine": True}}), ["--uefi", "--guest-tpm", "tpm"])
        self.assertEqual(C.restore_hardware(cfg, ["--uefi"], {"gnomeos": {"same_machine": False}}), ["--uefi"])

    def test_wiring(self):
        """Staged and bound before the source's record and backup; the restore's own directory bound
        before it restores; written back after fsmeta.py's comparison; .bko-holt gone from the
        restored root; the root's LUKS2 header kept, its btrfs made as KDE Linux's."""
        t = (TESTVM / "compare/compare.py").read_text()
        g = t[t.index("def compare_guest("):t.index("def boot_only(")]
        self.assertLess(g.index("(SRC_MP / RAWPART_DIR).mkdir(parents=True, exist_ok=True)"), g.index('state = vm_mount(srcs, SRC_MP, ro=True'))
        self.assertLess(g.index('results["rawpart"] = stage_rawparts(layout, work / "rawpart-src")'),
                        g.index('bind_rawpart(work / "rawpart-src", SRC_MP, ro=True)'))
        self.assertLess(g.index('bind_rawpart(work / "rawpart-src", SRC_MP, ro=True)'), g.index('work / "before.json"'))
        self.assertEqual(g.count('bind_rawpart(work / "rawpart-src", SRC_MP, ro=True)'), 2)
        self.assertLess(g.index("bind_rawpart(raw_stage, DST_MP, ro=False)"), g.index("restore(tool, work)"))
        self.assertLess(g.index('res["diff"] = json.loads'), g.index("restore_rawparts(layout, dst, raw_stage"))
        self.assertIn('shutil.rmtree(DST_MP / RAWPART_DIR.split("/")[0])', g)
        r = t[t.index("def recreate("):t.index("def recreate_pool(")]
        self.assertIn('kept_header_luks(luks, dst.dev[luks["on"]], name, gnomeos_key(cfg), "the recovery key")', r)
        self.assertIn("or src in layout.raw:", r)
        self.assertIn("elif (kde or gn) and (cmd := kdelinux_mkfs_cmd(src, f, dev)):", r)
        n = t[t.index("def remount_noatime("):t.index("def partitions(")]
        self.assertIn('if m["TARGET"].endswith("/" + RAWPART_DIR):', n)


class CheckImage(unittest.TestCase):
    """check-image.sh's K-uki block on gnomeos51's own answers: systemd-sysupdate 262's offline list
    names each partition /proc/self/fd/3pN (its own descriptor of the disk), with its PARTUUID as
    "ptuuid"; the block reads the partition through /dev/disk/by-partuuid then (GN5's probe)."""

    def test_partitions_by_ptuuid(self):
        import json
        import test_guest_judge as TJ
        def ver(v, a, b, n):
            c = [{"type": "partition", "path": f"/proc/self/fd/3p{n}", "ptuuid": uuid(b), "ptflags": 0},
                 {"type": "partition", "path": f"/proc/self/fd/3p{n + 1}", "ptuuid": uuid(a), "ptflags": 0},
                 {"type": "regular-file", "path": f"/boot/EFI/Linux/kde-linux_{v}.efi"}]
            return json.dumps({"version": v, "installed": True, "partial": False, "pending": False, "incomplete": True,
                               "contents": c}, separators=(",", ":"))
        types_ = {f"/dev/disk/by-partuuid/{uuid(B_HASH[32:])}": "DM_verity_hash", f"/dev/disk/by-partuuid/{uuid(B_HASH[:32])}": "erofs",
                  f"/dev/disk/by-partuuid/{uuid(A_HASH[32:])}": "DM_verity_hash", f"/dev/disk/by-partuuid/{uuid(A_HASH[:32])}": "erofs"}
        u = TJ.Uki("test_image")
        start = "    if has_rule K-uki; then\n        for d in /boot/efi /efi /boot; do\n            [ -d \"$d/EFI/Linux\" ] || continue\n            for f in \"$d\"/EFI/Linux/*.efi; do\n                [ -f"
        with tempfile.TemporaryDirectory() as b:
            Path(b, "blkid").write_text("#!/bin/sh\ncase $6 in\n" + "".join(f"{p}) echo {x} ;;\n" for p, x in types_.items()) + "*) exit 2 ;;\nesac\n")
            Path(b, "lsblk").write_text("#!/bin/sh\necho\n")
            for x in ("blkid", "lsblk"):
                os.chmod(os.path.join(b, x), 0o755)
            out = u.run_block("check-image.sh", start, "\n    fi\n", versions={"2": ver("2", B_HASH[:32], B_HASH[32:], 4),
                                                                              "1": ver("1", A_HASH[:32], A_HASH[32:], 2)}, path=b)
        self.assertEqual([x for x in out if x.startswith("part ")],
                         ["part DM_verity_hash /proc/self/fd/3p4", "part erofs /proc/self/fd/3p5",
                          "part DM_verity_hash /proc/self/fd/3p2", "part erofs /proc/self/fd/3p3"])
        done = [x for x in out if not x.startswith('version {"version":"3"')]
        self.assertEqual(u.img(*done).v, "PASS")


class Fingerprint(unittest.TestCase):
    """fingerprint.py's sysupdate kind on gnomeos51's listing (pkgset.sh's on the guest)."""

    def test_facts(self):
        import test_vm_update as TV
        FP = TV.FP
        listing = ("base pm sysupdate\nbase sysupdate-image user\nbase sysupdate-booted 51.1-66\n"
                   "base sysupdate-versions 51.1-66,51.1\n")
        # (GN5's probe: pkgset.sh's own lines on a booted gnomeos51 overlay.)
        f = FP.read_facts({"os": {"kernel_release": "7.3.0"}}, FP.parse_pkgset(listing))
        self.assertEqual((f["os_kind"], f["kernel_line"]), ("sysupdate", "7.3"))
        self.assertEqual(f["boot"], {"sysupdate:image": "user", "sysupdate:booted": "51.1-66",
                                     "sysupdate:versions": "51.1-66,51.1"})
        self.assertEqual(f["fixture"], {"image": "51.1-66"})


class BootstrapSecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """gnomeos-bootstrap.sh's Secure Boot refusal (secure_boot_on, stage 1 on
    the rescue stick, whose od is uutils'): fails closed, as GNOME's shim
    isn't signed by Microsoft; checked once UEFI is seen, before the disk is
    erased."""
    SB_TEXT = (TESTVM / "realworld" / "gnomeos-bootstrap.sh").read_text()
    SB_ASSIGN = "SECUREBOOT="
    SB_CALL = '! secure_boot_on "$SECUREBOOT" || die "Secure Boot is on'
    SB_AFTER = ("[[ -d /sys/firmware/efi/efivars ]] || die",)
    SB_BEFORE = ('step "erasing $DISK',)

    def sb_body(self):
        return shtools.bash_function(self.SB_TEXT, "secure_boot_on")

    def sb_run(self, v, first):
        fns = "".join(shtools.bash_function(self.SB_TEXT, n) for n in ("erased_note", "die"))
        return shtools.sb_check(fns + self.sb_body(), v, first)


if __name__ == "__main__":
    unittest.main()
