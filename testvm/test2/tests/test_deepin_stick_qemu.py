"""deepin-stick-qemu.py (testvm/realworld: the stick's backup and restore of a switched-off
deepin 25 in QEMU, a restore without the kept LUKS2 header, and the restored disks against
the original before their first boot): its arguments, the VM it makes of
stick-backup-qemu.py's, what it reads from the tools' output, the shell it runs on the
stick, the order of the parts and what one's failure stops, and above all the comparison:
with compare/fsmeta.py and holttest1d/judge.py on made records, every kind of damage is
unexpected and only the known differences aren't.  No VM, no root."""

import contextlib
import copy
import importlib.util
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "deepin-stick-qemu.py"
PATH = os.environ.get("PATH", "") + ":/usr/sbin:/sbin"
UUID = "b56f6f20-334c-4754-8ded-ffdf22d9c147"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


dsq = load("deepin_stick_qemu", SCRIPT)
fsmeta = load("fsmeta_for_dsq", TESTVM / "compare" / "fsmeta.py")


def have(*tools):
    return all(shutil.which(t, path=PATH) for t in tools)


def entry(kind="file", **kw):
    e = {"type": kind, "mode": 0o755 if kind == "dir" else 0o644, "uid": 0, "gid": 0, "mtime": 5, "atime": 6, "xattrs": {}}
    if kind == "file":
        e |= {"size": 3, "blocks": 8, "sha256": "aa", "holes": False, "hole_blocks": 0}
    if kind in ("file", "dir"):
        e |= {"flags": 0, "projid": 0}
    if kind == "chardev":
        e["rdev"] = [0, 0]
    return e | kw


def tree():
    """A deepin's record in small: the four filesystems, a whiteout, hard links."""
    t = {p: entry("dir") for p in (".", "etc", "ostree", "persistent", "persistent/var", "persistent/var/log",
                                   "persistent/ostree/data", "boot", "boot/efi", "opq")}
    t["opq"]["xattrs"] = {"trusted.overlay.opaque": "79"}
    t[dsq.STATUS_LIST] = entry()
    t["boot/vmlinuz"] = entry()
    t["boot/efi/shimx64.efi"] = entry()
    t["ping"] = entry(xattrs={"security.capability": "01"})
    t["acl"] = entry(xattrs={"system.posix_acl_access": "02"})
    for n, kind in (("f", "file"), ("s", "symlink"), ("w", "chardev")):
        links = [f"etc/{n}1", f"etc/{n}2"]
        for p in links:
            t[p] = entry(kind, links=links, **({"target": "x"} if kind == "symlink" else {}))
    t["etc/sock"] = entry("socket")
    return t


def facts():
    ext = {"Filesystem UUID": "u1", "Filesystem features": "extent has_journal", "Inode size": "256", "Mount count": "3",
           "Free blocks": "10", "Some new field": "1"}
    return {"gpt": {"id": "G", "partitions": {"3": {"uuid": "P3", "size": 9, "name": "x"}}}, "mbr_code_sha256": "m",
            "luks": {"p3": {"header_bytes": 16777216, "header_sha256": "h1",
                            "json": {"keyslots": {"0": {"key_size": 32, "kdf": {"type": "pbkdf2", "hash": "sha256", "iterations": 9, "salt": "a"}}},
                                     "tokens": {"0": {"type": "usec-full-crypt", "keyslots": ["0"]}},
                                     "digests": {"0": {"type": "pbkdf2", "salt": "b", "digest": "c", "iterations": 7}},
                                     "segments": {"0": {"offset": "16777216", "encryption": "aes-xts-plain64"}}}}},
            "lvm": {"lv": {"Roota@0": {"lv_uuid": "L1", "lv_size": "5"}}},
            "fs": {"p3": {"blkid": {"UUID": UUID, "LABEL": "System"}}, "lv:Roota": {"blkid": {"UUID": "u1"}, "ext": ext}},
            "mounts": {"/": "lv:Roota"}, "status_list": ["1.0"]}


def dump():
    return {"format": "bko-holt", "storage": {"luks_headers": [{"device": "nvme0n1p3", "file": f"luks2-header-{UUID}.img", "sha256": "ab" * 32}], "crypttab": [{"name": "luks_crypt0", "device": f"UUID={UUID}"}], "disks": [
        {"name": "nvme0n1", "partitions": [{"name": "nvme0n1p3", "content": {
            "type": "crypto_LUKS", "uuid": UUID, "label": "System", "version": "2", "sequence_id": 5, "format_id": "1" * 16,
            "keyslots": [{"id": "0", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 9, "kdf_memory": None}],
            "tokens": [{"id": "0", "type": "usec-full-crypt", "keyslots": ["0"]}]}}]}]}}


def new_container(f, d):
    """F and D as a restore without the kept header leaves them."""
    h = f["luks"]["p3"]
    h["header_sha256"] = "h2"
    h["json"]["tokens"] = {}
    h["json"]["keyslots"]["0"]["kdf"]["salt"] = "z"
    h["json"]["digests"]["0"] |= {"salt": "y", "digest": "x", "iterations": 8}
    c = d["storage"]["disks"][0]["partitions"][0]["content"]
    c["tokens"], c["sequence_id"], c["format_id"] = [], 3, "2" * 16


class Compare(unittest.TestCase):
    """compare() on two records, the second damaged by CHANGE."""

    def run_it(self, change=lambda t, f, d: None, anew=False):
        with tempfile.TemporaryDirectory() as w:
            sides = [(tree(), facts(), dump()) for _ in range(2)]
            change(*sides[1])
            for name, (t, f, d) in zip(("src", "dst"), sides):
                os.mkdir(f"{w}/{name}")
                fsmeta.write_record(t, f"{w}/{name}/meta.json.gz")
                Path(f"{w}/{name}/facts.json").write_text(json.dumps(f))
                Path(f"{w}/{name}/dump.json").write_text(json.dumps(d))
            with contextlib.redirect_stdout(io.StringIO()) as out:
                rc = dsq.compare(f"{w}/src", f"{w}/dst", f"{w}/out", anew)
            lists = {n: Path(f"{w}/out/{n}").read_text() for n in ("fs-differences.tsv", "disk-differences.tsv", "judge.txt", "summary.txt")}
            self.assertEqual(out.getvalue(), lists["summary.txt"])
            return rc, out.getvalue(), lists

    def test_same(self):
        rc, out, _ = self.run_it()
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.count("  no difference\n"), 2)
        self.assertIn("2 overlay whiteouts, 1 opaque directories", out)
        self.assertIn("0 differences, 0 ignored", out)

    def test_every_damage_is_unexpected(self):
        damages = {
            "mode": lambda t: t["etc"].update(mode=0o700),
            "owner": lambda t: t["etc/f1"].update(gid=4),
            "content": lambda t: t["boot/vmlinuz"].update(sha256="bb"),
            "mtime": lambda t: t["boot/vmlinuz"].update(mtime=7),
            "mtime (dirs)": lambda t: t["."].update(mtime=7),
            "mtime (symlinks)": lambda t: t["etc/s1"].update(mtime=7),
            "trusted-xattr": lambda t: t["opq"].update(xattrs={}),
            "capability": lambda t: t["ping"].update(xattrs={}),
            "acl": lambda t: t["acl"].update(xattrs={}),
            "inode flags": lambda t: t["boot/vmlinuz"].update(flags=0x10),
            "device number": lambda t: t["etc/w1"].update(rdev=[1, 3]),
            "symlink target": lambda t: t["etc/s1"].update(target="y"),
            "type": lambda t: t.update({"etc/w1": entry()}),
            "missing": lambda t: t.pop("boot/efi/shimx64.efi"),
            "extra": lambda t: t.update({"persistent/var/log/new": entry()}),
            "hard links": lambda t: [t[p].pop("links") for p in ("etc/f1", "etc/f2")],
        }
        for kind, change in damages.items():
            with self.subTest(kind):
                rc, out, lists = self.run_it(lambda t, f, d: change(t))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"  UNEXPECTED: {kind}: ", out)
                self.assertIn(f"UNEXPECTED\t{kind}\t", lists["fs-differences.tsv"])
                self.assertTrue(out.endswith("NOT THE SAME\n"))

    def test_known_differences_are_counted_not_hidden(self):
        def change(t, f, d):
            for p in ("etc/s1", "etc/s2", "etc/w1", "etc/w2"):
                del t[p]["links"]
            del t["etc/sock"]
            t["persistent/var/log/bko-holt"] = entry("dir")
            t["persistent/var/log/bko-holt/load.log"] = entry()
            t["persistent/var/log"]["mtime"] = 99
            f["fs"]["lv:Roota"]["ext"] |= {"Mount count": "1", "Some new field": "2"}
        rc, out, lists = self.run_it(change)
        self.assertEqual(rc, 0, out)
        self.assertIn("  accepted: hard links: 2 ", out)
        self.assertIn("  limit: hard links: 2 ", out)
        self.assertIn("  limit: missing: 1 ", out)
        self.assertIn("  design: extra: 2 ", out)
        self.assertIn("  design: mtime (dirs): 1 ", out)
        self.assertIn("  noted: 1 ", out)
        self.assertEqual(len(lists["fs-differences.tsv"].splitlines()), 1 + 2 + 2 + 1 + 2 + 1)

    def test_a_symlink_restored_separate_must_still_be_right(self):
        def change(t, f, d):
            del t["etc/s1"]["links"]
            t["etc/s1"]["uid"] = 9
        self.assertEqual(self.run_it(change)[0], 1)

    def test_the_log_of_an_earlier_restore_changed(self):
        # Excused only where the source had none.
        self.assertEqual(dsq.fs_class("extra", "persistent/var/log/bko-holt/x", {"persistent/var/log/bko-holt": entry("dir")}, {}), ("UNEXPECTED", ""))
        self.assertEqual(dsq.fs_class("extra", "persistent/var/log/bko-holt2", {}, {})[0], "UNEXPECTED")

    def test_disk_damage_is_unexpected(self):
        for change in (lambda f: f["gpt"]["partitions"]["3"].update(uuid="Q"), lambda f: f["lvm"]["lv"]["Roota@0"].update(lv_uuid="L2"),
                       lambda f: f["fs"]["lv:Roota"]["ext"].update({"Filesystem features": "extent"}),
                       lambda f: f["fs"]["p3"]["blkid"].pop("LABEL"), lambda f: f["luks"]["p3"].update(header_sha256="h2")):
            rc, out, _ = self.run_it(lambda t, f, d: change(f))
            self.assertEqual(rc, 1, out)
            self.assertIn("  UNEXPECTED: 1\n", out)

    def test_judge_decides_too(self):
        rc, out, _ = self.run_it(lambda t, f, d: d["storage"]["disks"][0]["partitions"][0]["content"].update(label="Other"))
        self.assertEqual(rc, 1)
        self.assertIn('  UNEXPECTED: storage.disks.0.partitions.0.content.label: "System" -> "Other"', out)

    def test_anew(self):
        def change(t, f, d):
            new_container(f, d)
        rc, out, _ = self.run_it(change, anew=True)
        self.assertEqual(rc, 0, out)
        self.assertIn(dsq.ANEW, out)
        self.assertNotIn("  limit: ", out)
        # A kept header excuses none of it, its luksFormat's format_id neither.
        self.assertEqual(self.run_it(change)[0], 1)
        rc, out, _ = self.run_it(lambda t, f, d: d["storage"]["disks"][0]["partitions"][0]["content"].update(format_id="2" * 16))
        self.assertEqual(rc, 1, out)
        self.assertIn('  UNEXPECTED: storage.disks.0.partitions.0.content.format_id: "1111111111111111" -> "2222222222222222"', out)

    def test_anew_holds_the_kdf(self):
        # cryptsetup's default in place of the source's, or only another cost or hash.
        argon = {"type": "argon2id", "time": 4, "memory": 1048576, "cpus": 4, "salt": "z"}
        for kdf, slot, field in (
                (argon, {"kdf": "argon2id", "kdf_hash": None, "kdf_iterations": None, "kdf_memory": 1048576}, "kdf"),
                ({"type": "pbkdf2", "hash": "sha256", "iterations": 8, "salt": "z"}, {"kdf_iterations": 8}, "kdf_iterations"),
                ({"type": "pbkdf2", "hash": "sha512", "iterations": 9, "salt": "z"}, {"kdf_hash": "sha512"}, "kdf_hash")):
            def both(t, f, d, kdf=kdf, slot=slot):
                new_container(f, d)
                f["luks"]["p3"]["json"]["keyslots"]["0"]["kdf"] = kdf
                d["storage"]["disks"][0]["partitions"][0]["content"]["keyslots"][0] |= slot

            def header_alone(t, f, d, kdf=kdf):
                new_container(f, d)
                f["luks"]["p3"]["json"]["keyslots"]["0"]["kdf"] = kdf
            with self.subTest(field):
                rc, out, lists = self.run_it(both, anew=True)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"  UNEXPECTED: storage.disks.0.partitions.0.content.keyslots.0.{field}: ", out)
                self.assertRegex(lists["disk-differences.tsv"], r"(?m)^UNEXPECTED\tluks\.p3\.json\.keyslots\.0\.kdf\.")
                self.assertNotRegex(lists["disk-differences.tsv"], r"(?m)^UNEXPECTED\t.*\.salt\t")
                self.assertEqual(self.run_it(header_alone, anew=True)[0], 1)

    def test_anew_holds_the_rest(self):
        for more in (lambda f, d: f["fs"]["p3"]["blkid"].update(UUID="other"), lambda f, d: f["fs"]["p3"]["blkid"].update(LABEL=""),
                     lambda f, d: f["luks"]["p3"]["json"]["segments"]["0"].update(offset="33554432"),
                     lambda f, d: f["luks"]["p3"]["json"]["keyslots"]["0"].update(key_size=64),
                     lambda f, d: d["storage"]["disks"][0]["partitions"][0]["content"].update(uuid="other")):
            def change(t, f, d, more=more):
                new_container(f, d)
                more(f, d)
            rc, out, _ = self.run_it(change, anew=True)
            self.assertEqual(rc, 1, out)

    def test_a_record_of_the_wrong_tree(self):
        def change(t, f, d):
            t.pop(dsq.STATUS_LIST)
        self.assertIn("a record without /persistent's deployments", self.run_it(change)[1])

    def test_no_verdict_of_judge_fails(self):
        with mock.patch.object(dsq, "JUDGE", "/nonexistent/judge.py"):
            rc, out, _ = self.run_it()
        self.assertEqual(rc, 1)
        self.assertIn("NO VERDICT", out)


class Parsing(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.d)
        p = mock.patch.dict(os.environ, {"PATH": PATH})
        p.start()
        self.addCleanup(p.stop)

    @unittest.skipUnless(have("mkfs.ext4", "dumpe2fs", "blkid"), "no e2fsprogs")
    def test_ext4(self):
        img = f"{self.d}/e"
        with open(img, "wb") as f:
            f.truncate(64 << 20)
        subprocess.run(["mkfs.ext4", "-q", "-L", "Roota", "-U", UUID, img], check=True)
        o = dsq.Opened(img, None, "")
        with mock.patch.object(dsq, "out_of", side_effect=lambda *c, **k: "67108864" if c[0] == "blockdev" else REAL_OUT(*c, **k)):
            o.filesystem("lv:Roota", img)
        f = o.facts["fs"]["lv:Roota"]
        self.assertEqual((f["blkid"]["TYPE"], f["blkid"]["UUID"], f["blkid"]["LABEL"]), ("ext4", UUID, "Roota"))
        for k in ("Filesystem UUID", "Filesystem features", "Inode size", "Block count", "Directory Hash Seed", "Default directory hash"):
            self.assertIn(k, f["ext"])
            self.assertIn(k, dsq.EXT_HELD)
        self.assertFalse(set(dsq.EXT_HELD) & set(dsq.EXT_VOLATILE))

    @unittest.skipUnless(have("mkfs.vfat"), "no dosfstools")
    def test_fat(self):
        img = f"{self.d}/v"
        with open(img, "wb") as f:
            f.truncate(300 << 20)
        subprocess.run(["mkfs.vfat", "-F", "32", "-s", "8", img], check=True, capture_output=True)
        with open(img, "rb") as f:
            got = dsq.parse_fat(f.read(512))
        self.assertEqual((got["bytes_per_sector"], got["sectors_per_cluster"], got["fats"]), (512, 8, 2))
        # (mkfs.vfat rounds the size down to whole tracks.)
        self.assertTrue(0 <= (300 << 11) - got["total_sectors"] < 64, got)

    @unittest.skipUnless(have("sfdisk"), "no sfdisk")
    def test_gpt(self):
        img = f"{self.d}/nvme0n1"
        with open(img, "wb") as f:
            f.truncate(64 << 20)
        subprocess.run(["sfdisk", "-q", img], input="label: gpt\nsize=10MiB,type=U,name=EFI\nsize=20MiB\n", text=True, check=True, capture_output=True)
        g = dsq.gpt_facts(subprocess.run(["sfdisk", "-J", img], capture_output=True, text=True, check=True).stdout)
        self.assertEqual(sorted(g["partitions"]), ["1", "2"])
        self.assertEqual(g["partitions"]["1"]["name"], "EFI")
        self.assertNotIn(self.d, json.dumps(g))

    def test_fstab(self):
        text = ("# comment\nUUID=a / ext4 rw 0 1\nUUID=d /boot/efi vfat noauto 0 2\nUUID=c\t/boot ext4 rw 0 2\nUUID=b /persistent ext4 rw 0 2\n"
                "/persistent/home /home none bind 0 0\n/persistent/x /x ext4 rw,bind 0 0\nUUID=s none swap defaults 0 0\n")
        self.assertEqual(dsq.fstab_mounts(text), [("UUID=c", "/boot"), ("UUID=d", "/boot/efi"), ("UUID=b", "/persistent")])

    def test_lvm_config_reads_only(self):
        c = dsq.lvm_config(["vg1"])
        for x in ("metadata_read_only=1", "backup=0 archive=0", 'read_only_volume_list=[ "vg1" ]', "event_activation=0"):
            self.assertIn(x, c)
        self.assertNotIn("read_only_volume_list", dsq.lvm_config([]))

    def test_step_rcs(self):
        self.assertEqual(dsq.step_rcs("noise\nplan=0\nrestore=12\nx y=3\nclose=\n"), {"plan": 0, "restore": 12})

    def test_flat(self):
        self.assertEqual(dsq.flat({"a": [1, {"b": None}], "c": {}}), {"a.0": 1, "a.1.b": None, "c": {}})

    def test_close_goes_on_after_a_failure(self):
        o = dsq.Opened("x", None, "")
        o.undo = [["touch", f"{self.d}/closed"], ["false"]]
        self.assertEqual(len(o.close()), 1)
        self.assertTrue(os.path.exists(f"{self.d}/closed"))
        self.assertEqual(o.undo, [])


REAL_OUT = dsq.out_of


class OnTheStick(unittest.TestCase):
    """The shell run on the stick and in the restored system."""

    def scripts(self):
        return {"by hand": dsq.by_hand("abc123", "luks_crypt0"), "booted": dsq.BOOTED}

    def test_parses(self):
        for name, s in self.scripts().items():
            with self.subTest(name):
                self.assertEqual(subprocess.run(["bash", "-n"], input=s, text=True, capture_output=True).stderr, "")

    @unittest.skipUnless(have("shellcheck"), "no shellcheck")
    def test_shellcheck(self):
        for name, s in self.scripts().items():
            with self.subTest(name):
                # (SC2012: ls of the stick's one machine folder, as the other scripts here.)
                r = subprocess.run(["shellcheck", "-s", "bash", "-e", "SC2012", "-"], input=s, text=True, capture_output=True)
                self.assertEqual(r.returncode, 0, r.stdout)

    def test_by_hand(self):
        s = dsq.by_hand("abc123", "luks_crypt0")
        self.assertNotRegex(s, "@[A-Z]+@")
        self.assertIn('--key-file "luks_crypt0=/run/sbk-keys/luks-passphrase"', s)
        self.assertIn("--erase /dev/nvme0n1 --only-disk nvme0n1", s)
        self.assertNotIn("--luks-header-dir", s)
        # The whole restore first; the close and boot stages only after it.
        self.assertLess(s.index("--through restore --commit"), s.index("--through close --commit"))
        # 7: some btrfs snapshots are missing, and the system still has to start.
        self.assertIn("if [ $rc -eq 0 ] || [ $rc -eq 7 ]; then", s)

    def test_crypt_name(self):
        self.assertEqual(dsq.crypt_name(dump(), UUID), "luks_crypt0")
        with self.assertRaises(RuntimeError):
            dsq.crypt_name(dump(), "another")
        bad = dump()
        bad["storage"]["crypttab"][0]["name"] = 'x"; rm -rf /'
        with self.assertRaises(RuntimeError):
            dsq.crypt_name(bad, UUID)

    def test_luks_of(self):
        self.assertEqual([c["uuid"] for c in dsq.luks_of(dump())], [UUID])

    def test_record_needs_no_other_file_of_the_checkout(self):
        # It runs on the stick beside fsmeta.py alone.
        with tempfile.TemporaryDirectory() as d:
            shutil.copy(SCRIPT, d)
            r = subprocess.run(["python3", f"{d}/{SCRIPT.name}", "record", "--help"], capture_output=True, text=True, cwd="/")
            self.assertEqual(r.returncode, 0, r.stderr)


class AnewLayout(unittest.TestCase):
    def test_the_backups_nvram(self):
        # The record's VM has a fresh NVRAM: from its own layout load could make no entry.
        rec = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, rec)
        layout = {"boot": {"efi": {"entries": [{"description": "UEFI QEMU USB", "file": None}]}, "loader": {"name": "grub"}}, "storage": {"disks": []}}
        Path(f"{rec}/layout.json").write_text(json.dumps(layout))
        efi = {"boot_order": ["0002"], "entries": [{"number": "0002", "description": "deepin", "file": r"\EFI\deepin\shimx64.efi",
                                                    "partition": {"number": 1, "device": "nvme0n1p1"}}]}
        self.assertEqual(dsq.anew_layout(rec, efi), {"boot": {"efi": efi, "loader": {"name": "grub"}}, "storage": {"disks": []}})
        self.assertEqual(dsq.anew_layout(rec, None), layout)


class Booted(unittest.TestCase):
    FACTS = {"luks": {"p3": {}}, "status_list": ["1.0", "2.0"], "mounts": {"/": "r", "/persistent": "p"},
             "fs": {"r": {"blkid": {"UUID": "R"}}, "p": {"blkid": {"UUID": "P"}}}}
    GOOD = {"state": "running", "failed": "", "id": "deepin", "status_list": "1.0 2.0", "marker": "yes", "fstype /usr": "overlay",
            "fstype /etc": "overlay", "fstype /opt": "overlay", "root": "R /", "persistent": "P /", "cmdline_root": "R",
            "crypttab": "luks_crypt0 UUID=x none luks", "mapping": "luks_crypt0",
            "bootentry": r"Boot0003* deepin HD(1)/File(\EFI\deepin\shimx64.efi)", "units": "active active active active", "log": "load.log"}

    def fails(self, **change):
        got = []
        res = types.SimpleNamespace(check=lambda c, ok, what: got.append(what) if not ok else None)
        dsq.booted_checks(res, "A", "".join(f"{k}\t{v}\n" for k, v in (self.GOOD | change).items()), self.FACTS)
        return got

    def test_good(self):
        self.assertEqual(self.fails(), [])

    def test_each_is_checked(self):
        for k, v in {"state": "degraded", "failed": "x.service", "id": "debian", "status_list": "1.0", "marker": "", "fstype /opt": "ext4",
                     "root": "X /", "persistent": "X /", "crypttab": "luks_crypt0 UUID=x /key luks", "mapping": "",
                     "bootentry": r"Boot0001* UEFI (\EFI\BOOT\BOOTX64.EFI)", "units": "active active active failed", "log": ""}.items():
            with self.subTest(k):
                self.assertEqual(len(self.fails(**{k: v})), 1)


class Arguments(unittest.TestCase):
    def setUp(self):
        # Short: parse_args refuses a WORK_DIR too long for QEMU's sockets, and t2 self-test's
        # TMPDIR on a Mac is.
        self.d = str(shtools.sock_dir(self))
        for g, names in (("deepin25", ("deepin25.qcow2", "uefi-vars.fd", "id_ed25519")), ("plain", ("plain.qcow2", "uefi-vars.fd", "id_ed25519")),
                         ("tools", ("bko-holt", "rustic-bko"))):
            os.mkdir(f"{self.d}/{g}")
            for n in names:
                Path(f"{self.d}/{g}/{n}").write_text("x")
        self.secret = Path(f"{self.d}/deepin25/luks-passphrase")
        self.secret.write_text("abcdefgh23456789abcdefgh")
        Path(f"{self.d}/img").write_text("x")
        self.base = [f"{self.d}/img", f"{self.d}/deepin25/", f"{self.d}/tools", f"{self.d}/work"]

    def refused(self, *more, base=None):
        with contextlib.redirect_stderr(io.StringIO()) as err, self.assertRaises(SystemExit):
            dsq.parse_args([*(base or self.base), *more])
        return err.getvalue()

    def test_defaults(self):
        a = dsq.parse_args(self.base)
        self.assertEqual((a.parts, a.port, a.memory, a.plain_guest), (("A", "B"), 3017, 8192, None))
        self.assertEqual(a.guest_dir, f"{self.d}/deepin25")
        self.assertEqual(dsq.parse_args([*self.base, "--parts", "B,A"]).parts, ("A", "B"))

    def test_refusals(self):
        self.assertIn("--parts", self.refused("--parts", "A,C"))
        self.assertIn("--parts", self.refused("--parts", ""))
        self.assertEqual(dsq.parse_args([*self.base, "--plain-guest", f"{self.d}/plain"]).plain_guest, f"{self.d}/plain")
        os.remove(f"{self.d}/plain/plain.qcow2")
        self.assertIn("has no plain.qcow2", self.refused("--plain-guest", f"{self.d}/plain"))
        self.assertIn("without encryption", self.refused("--plain-guest", f"{self.d}/deepin25"))
        os.mkdir(f"{self.d}/work")
        Path(f"{self.d}/work/x").write_text("")
        self.assertIn("isn't empty", self.refused())

    def test_socket_path(self):
        self.assertIn("sockets", self.refused(base=[*self.base[:3], f"{self.d}/{'w' * 80}"]))

    def test_untypable_passphrase(self):
        self.secret.write_text("Has Capitals!")
        err = self.refused()
        self.assertIn("lower-case", err)
        self.assertNotIn("Capitals", err)

    def test_leaks(self):
        w = Path(self.d, "w")
        (w / "rec").mkdir(parents=True)
        (w / "rec" / "a.log").write_text("x abcdefgh23456789abcdefgh y")
        (w / "b.out").write_text("nothing")
        (w / "disk.qcow2").write_text("abcdefgh23456789abcdefgh")
        self.assertEqual(dsq.leaks(str(w), [b"abcdefgh23456789abcdefgh"]), ["rec/a.log"])


class TheVM(unittest.TestCase):
    """DeepinVM over stick-backup-qemu.py's real VM, QEMU's start faked."""

    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.d)
        self.a = types.SimpleNamespace(work=self.d, port=3017, vars="v", memory=8192, holt="h", rustic="r", key="k")
        dsq.setup_sbq(self.a)
        self.addCleanup(setattr, dsq, "sbq", None)

    def command(self, **kw):
        class Proc:
            def __init__(s, cmd, **k):
                s.cmd = cmd
                r, w = os.pipe()
                os.close(w)
                s.stdout = os.fdopen(r, "rb")
        with mock.patch.object(dsq.sbq.subprocess, "Popen", Proc), mock.patch.object(dsq.sbq, "log"):
            vm = dsq.sbq.VM(self.a, "x", [dsq.sbq.bkos(0, "d.qcow2")], vars_file="own.fd", **kw)
        dsq.sbq.VM.running.remove(vm)
        self.addCleanup(vm.console.close)
        return " ".join(vm.proc.cmd)

    def test_machine(self):
        c = self.command()
        for x in ("-machine q35 ", "-machine smm=on", "property=secure,value=on", f"unit=0,readonly=on,file=/usr/share/OVMF/{dsq.SECBOOT_CODE}",
                  "unit=1,file=own.fd", "-vga virtio", "-m 8192", "serial=BKOS1D0", "127.0.0.1:3017-:22"):
            self.assertIn(x, c)
        self.assertNotIn("bootindex", c)
        self.assertNotIn("-monitor unix", c)
        self.assertIn("-monitor unix:/m.sock,server,nowait", self.command(monitor="/m.sock"))

    def test_what_is_borrowed_is_there(self):
        for n in ("stack_run", "closed_checks", "closed_state", "put_keys", "put_secret", "typed_secret", "guest_secrets", "restore_key_args",
                  "fetch", "overlay", "own_data", "usb", "bkos", "virtual_size", "save_out", "stack_who", "qimg", "spike", "COMPARED",
                  "ADD_KEY", "WorkFull", "Janitor", "Results"):
            self.assertTrue(hasattr(dsq.sbq, n), n)

    def test_the_guests_nvram_is_copied(self):
        Path(self.d, "uefi-vars.fd").write_text("own")
        got = dsq.sbq.boot_a_vars(self.d, f"{self.d}/t")
        self.assertEqual((got, Path(got).read_text()), (f"{self.d}/t-vars.fd", "own"))


class Parts(unittest.TestCase):
    """Run.guest with every step faked: the order, and what a failure stops."""

    def go(self, parts=("A", "B"), label="A", **results):
        calls = []
        res = types.SimpleNamespace(fails={})

        def check(case, ok, what):
            res.fails.setdefault(case, [])
            if not ok:
                res.fails[case].append(what)
            return ok
        res.check = check

        def step(name, default, passes=()):
            def f(*args):
                calls.append(name)
                r = results.get(name, default)
                for c in passes:
                    check(c, True, "")
                if isinstance(r, Exception):
                    raise r
                return r
            return f

        class Full(RuntimeError):
            pass
        self.Full = Full
        sbq = types.SimpleNamespace(WorkFull=Full, VM=types.SimpleNamespace(running=[]), log=lambda m: None,
                                    spike=lambda: types.SimpleNamespace(guest_disks=lambda g, n: ["d"]))
        with tempfile.TemporaryDirectory() as w, mock.patch.multiple(
                dsq, sbq=sbq, record_disk=step("record", "rec"), typed_backup=step("backup", ({"id": "s"}, "stick")),
                stick_restore=step("restore", ("d", "n")), anew_restore=step("anew", ("d", "n")), boot_restored=step("boot", None)), \
                mock.patch.object(dsq.Run, "compared", lambda self, case, *a: (calls.append(case), check(case, True, ""))):
            run = dsq.Run(types.SimpleNamespace(work=w), res, types.SimpleNamespace(case=""))
            run.guest("/g/deepin25", label, parts)
        return calls, {c for c, f in res.fails.items() if f}

    def test_order(self):
        # Each restored disk is compared before it is booted.
        self.assertEqual(self.go(), (["record", "backup", "restore", "C-A", "boot", "anew", "C-B", "boot"], set()))
        self.assertEqual(self.go(("D",), "D"), (["record", "backup", "restore", "C-D", "boot"], set()))
        self.assertEqual(self.go(("B",)), (["record", "backup", "anew", "C-B", "boot"], set()))

    def test_a_failed_restore_leaves_the_other(self):
        calls, bad = self.go(restore=RuntimeError("x"))
        self.assertEqual(bad, {"A", "C-A"})
        self.assertEqual(calls[-3:], ["anew", "C-B", "boot"])
        self.assertEqual(self.go(anew=None)[1], {"C-B"})      # (its own checks say why B failed)

    def test_no_backup(self):
        calls, bad = self.go(backup=({}, ""))
        self.assertEqual((calls, bad), (["record", "backup"], {"A", "B", "C-A", "C-B"}))

    def test_no_record(self):
        calls, bad = self.go(record=None)
        self.assertEqual(bad, {"A", "B", "C-A", "C-B"})
        self.assertIn("restore", calls)

    def test_summary(self):
        s = dsq.summary(["A", "B", "logs"], {"A": [], "B": ["no boot"]}, {"D": "no --plain-guest"}, [("C-A", "Files: 3\n")])
        self.assertIn(f"A: {dsq.WHAT['A']}: PASS\n", s)
        self.assertIn("FAIL (1)\n    no boot\n", s)
        self.assertIn(f"logs: {dsq.WHAT['logs']}: not run\n", s)
        self.assertIn("not run (no --plain-guest)", s)
        self.assertIn("Files: 3", s)


if __name__ == "__main__":
    unittest.main()
