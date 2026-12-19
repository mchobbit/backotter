"""bko-stick-restore on stacked backups (docs/design/stick-stacks.md, step S5):
bko-stick-stacks (heal, keys, tokens, needs-keys) on the corpus's dumps, and
bko-stick-restore's key questions (key_old, key_new, ask_keys), snap_text and
token_words, run alone against fakes.

cryptsetup is a fake (a key opens a "header" when its bytes are the ones in
HEADER.pass); nothing here can reach a disk.  Runs anywhere with bash (3.2
too) and python3."""

import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("bko-stick-restore's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
BIN = REPO / "stick" / "layer" / "usr" / "local" / "bin"
SCRIPT = BIN / "bko-stick-restore"
LIB = BIN / "bko-stick-lib"
STACKS = BIN / "bko-stick-stacks"
CORPUS = REPO / "holt" / "tests" / "corpus"
BASH = shutil.which("bash")
OLD = "old horse 7"
NEW = "new battery staple"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}() in bko-stick-restore"
    return m.group(0)


def corpus(guest):
    return json.loads((CORPUS / guest / "src.json").read_text())


def drop_disk(d, disk):
    """D: as the stick dumps a source with DISK missing (S3): no disk, no member."""
    s = d["storage"]
    s["disks"] = [k for k in s["disks"] if k["name"] != disk]
    for m in s.get("md_arrays") or []:
        m["md"]["members"] = [x for x in m["md"]["members"] if not x["device"].startswith(disk)]
        if isinstance(m.get("slaves"), list):
            m["slaves"] = [x for x in m["slaves"] if not x.startswith(disk)]
    for p in ((s.get("zfs") or {}).get("tools") or {}).get("imported_pools") or []:
        def walk(v):
            if isinstance(v, dict):
                if v.get("vdev_type") == "disk" and str(v.get("path", "")).startswith("/dev/" + disk):
                    v["state"] = "UNAVAIL"
                for x in v.values():
                    walk(x)
        walk(p.get("vdevs"))
    # fstab's lines on DISK resolve to nothing: their device isn't there.
    for e in s.get("fstab") or []:
        if str(e.get("resolves_to") or "").startswith(disk):
            e["resolves_to"] = None
    return d


def stacks(*args):
    return subprocess.run(["python3", str(STACKS), *map(str, args)], capture_output=True, text=True, timeout=60)


@unittest.skipUnless((CORPUS / "ubuntu26-raid" / "src.json").exists(), "needs the holt corpus")
class Heal(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-s5-heal-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def heal(self, d, doc=None):
        (self.t / "in.json").write_text(json.dumps(d))
        docp = "-"
        if doc is not None:
            docp = self.t / "doc.json"
            docp.write_text(json.dumps(doc))
        r = stacks("heal", self.t / "in.json", docp, self.t / "h.json", self.t / "d.json")
        lines = [ln.split("\t") for ln in r.stdout.splitlines()]
        h = json.loads((self.t / "h.json").read_text()) if r.returncode == 0 else None
        dg = json.loads((self.t / "d.json").read_text()) if r.returncode == 0 else None
        return r, lines, h, dg

    def test_raid10_missing_member_gets_a_disk(self):
        src = corpus("ubuntu26-raid")
        r, lines, h, dg = self.heal(drop_disk(src, "vdb"))
        self.assertEqual(r.returncode, 0, r.stderr)
        groups = [x for x in lines if x[0] == "group"]
        self.assertEqual(groups, [["group", "md", "md0", "3", "4", "yes", "yes",
                                   "the RAID array md0 (raid10) was degraded when the backup was made: 3 of its 4 disks"]])
        disks = [x for x in lines if x[0] == "disk"]
        self.assertEqual([x[1:4] for x in disks], [["vdb", "17179869184", "vda"]])
        self.assertIn("md md0's member 1", disks[0][4])
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        tmpl = [k for k in h["storage"]["disks"] if k["name"] == "vda"][0]
        self.assertIsNone(new["serial"])
        self.assertNotEqual(new["partition_table"]["disk_guid"], tmpl["partition_table"]["disk_guid"])
        self.assertEqual([p["name"] for p in new["partitions"]], ["vdb1", "vdb2"])
        for a, b in zip(new["partitions"], tmpl["partitions"]):
            self.assertNotEqual(a["uuid"], b["uuid"], "new partition GUIDs")
            self.assertEqual((a["start_lba"], a["sectors"], a["type"]), (b["start_lba"], b["sectors"], b["type"]))
        esp = new["partitions"][0]["content"]
        self.assertEqual(esp["type"], "vfat")
        self.assertNotEqual(esp["uuid"], tmpl["partitions"][0]["content"]["uuid"], "a new vfat serial")
        self.assertRegex(esp["uuid"], r"^[0-9A-F]{4}-[0-9A-F]{4}$")
        member = new["partitions"][1]["content"]
        self.assertEqual((member["type"], member["device_number"]), ("linux_raid_member", 1))
        md = h["storage"]["md_arrays"][0]["md"]
        self.assertEqual(sorted((m["slot"], m["device"]) for m in md["members"]),
                         [("0", "vda2"), ("1", "vdb2"), ("2", "vdc2"), ("3", "vdd2")])
        self.assertEqual(md["degraded"], 0)
        # Degraded: as the dump has it (load leaves the slot missing).
        self.assertEqual(dg, drop_disk(corpus("ubuntu26-raid"), "vdb"))

    def test_dropped_first_disk_gets_fstabs_esp_uuid(self):
        # vda (fstab's /boot/efi, BC00-0001) missing: the added disk's ESP takes
        # that UUID, so the restored system mounts /boot/efi; the others keep theirs.
        src = corpus("ubuntu26-raid")
        esp_uuid = [e for e in src["storage"]["fstab"] if e["file"] == "/boot/efi"][0]["spec"].rsplit("/", 1)[1]
        r, lines, h, dg = self.heal(drop_disk(src, "vda"))
        self.assertEqual(r.returncode, 0, r.stderr)
        added = [x[1] for x in lines if x[0] == "disk"]
        self.assertEqual(len(added), 1)
        new = [k for k in h["storage"]["disks"] if k["name"] == added[0]][0]
        self.assertEqual(new["partitions"][0]["content"]["uuid"], esp_uuid)
        self.assertTrue(any(x[0] == "note" and f"vfat UUID {esp_uuid} that fstab names for /boot/efi" in x[1]
                            for x in lines), lines)
        self.assertNotIn("_bko_fstab", json.dumps(h))
        # And fstab's line resolves to it: load mounts /boot/efi there for
        # the restore, so the boot stage's grub-install finds an ESP (Q41
        # drop0: "/boot/efi doesn't look like an EFI partition").
        line = [e for e in h["storage"]["fstab"] if e["file"] == "/boot/efi"][0]
        self.assertEqual(line["resolves_to"], new["partitions"][0]["name"])
        self.assertIsNone([e for e in dg["storage"]["fstab"] if e["file"] == "/boot/efi"][0]["resolves_to"],
                          "the degraded layout as the dump has it")
        # Only once, and not when the fstab's ESP is there (vdb dropped).
        r, lines, h, _ = self.heal(drop_disk(corpus("ubuntu26-raid"), "vdb"))
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        self.assertNotEqual(new["partitions"][0]["content"]["uuid"], esp_uuid)

    def test_zfs_mirror_and_md_share_the_added_disk(self):
        r, lines, h, dg = self.heal(drop_disk(corpus("ubuntu26-zfsmirror"), "vdb"))
        self.assertEqual(r.returncode, 0, r.stderr)
        kinds = sorted((x[1], x[2], x[3], x[4], x[5], x[6]) for x in lines if x[0] == "group")
        self.assertEqual(kinds, [("md", "md0", "1", "2", "yes", "yes"), ("zfs", "rpool", "1", "2", "yes", "yes")])
        disks = [x for x in lines if x[0] == "disk"]
        self.assertEqual(len(disks), 1, "one disk for the pool's leaf and the array's member")
        self.assertEqual(disks[0][1], "vdb", "named after the missing leaf's path")
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        types = [(p["name"], (p.get("content") or {}).get("type")) for p in new["partitions"]]
        self.assertEqual(types, [("vdb1", "linux_raid_member"), ("vdb2", "swap"), ("vdb3", "zfs_member")])
        mirror = h["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]["mirror-0"]["vdevs"]
        self.assertEqual(sorted(v["path"] for v in mirror.values()), ["/dev/vda3", "/dev/vdb3"])
        self.assertTrue(all(v["state"] == "ONLINE" for v in mirror.values()))
        # Degraded: a mirror of one can't be made: its leaf alone.
        root = dg["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]
        self.assertEqual(list(root), ["/dev/vda3"])
        self.assertEqual(root["/dev/vda3"]["vdev_type"], "disk")

    def test_zfsmirror_drop1_on_nvme_keeps_a_bios_grub_boot_set(self):
        # Q41 ubuntu26-zfsmirror drop1 as the stick dumps it: the guest's vda
        # is nvme0n1 there, debconf still says "/dev/vda, /dev/vdb".  The
        # added disk is named after the missing leaf (/dev/vdb3) and keeps
        # the template's MBR boot code (GRUB 2), so bko-holt load's boot
        # stage, finding /dev/vda stale, puts GRUB on both disks.
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vdb")
        debconf = d["boot"]["grub"]["debconf"]["grub-pc/install_devices"]
        self.assertEqual(debconf, "/dev/vda, /dev/vdb")
        text = json.dumps(d)
        text = re.sub(r"\bvda(\d)", r"nvme0n1p\1", text)
        text = re.sub(r"\bvda\b", "nvme0n1", text)
        d = json.loads(text)
        d["boot"]["grub"]["debconf"]["grub-pc/install_devices"] = debconf
        r, lines, h, _ = self.heal(d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x[1] for x in lines if x[0] == "disk"], ["vdb"])
        kinds = {k["name"]: (k.get("boot_code") or {}).get("kind") for k in h["storage"]["disks"]}
        self.assertEqual((kinds["nvme0n1"], kinds["vdb"]), ("grub2", "grub2"))
        self.assertEqual(h["boot"]["grub"]["debconf"]["grub-pc/install_devices"], "/dev/vda, /dev/vdb")
        names = {k["name"] for k in h["storage"]["disks"]}
        self.assertNotIn("vda", names, "debconf's /dev/vda names nothing of the healed layout (stale)")

    def test_source_doc_words(self):
        doc = {"degraded": [{"kind": "zfs", "name": "rpool", "health": "DEGRADED", "vdevs": []}]}
        r, lines, _, _ = self.heal(drop_disk(corpus("ubuntu26-zfsmirror"), "vdb"), doc)
        self.assertIn("the ZFS pool rpool was DEGRADED when the backup was made: 1 of its 2 disks",
                      [x[7] for x in lines if x[0] == "group"])

    def test_healthy_layout_is_left_alone(self):
        r, lines, h, _ = self.heal(corpus("ubuntu26-raid"))
        self.assertEqual((r.returncode, lines), (3, []))
        self.assertFalse((self.t / "h.json").exists())

    def test_nvme_names(self):
        d = drop_disk(corpus("ubuntu26-raid"), "vdb")
        text = json.dumps(d)
        for old, new in (("vda", "nvme0n1"), ("vdc", "nvme1n1"), ("vdd", "nvme2n1")):
            text = re.sub(rf"\b{old}(\d)", rf"{new}p\1", text)
            text = re.sub(rf"\b{old}\b", new, text)
        r, lines, h, _ = self.heal(json.loads(text))
        self.assertEqual(r.returncode, 0, r.stderr)
        disk = [x for x in lines if x[0] == "disk"][0]
        self.assertEqual(disk[1], "nvme3n1")
        new = [k for k in h["storage"]["disks"] if k["name"] == "nvme3n1"][0]
        self.assertEqual([p["name"] for p in new["partitions"]], ["nvme3n1p1", "nvme3n1p2"])

    def test_raidz_cant_be_built_degraded(self):
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vdb")
        m = d["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]
        m["raidz1-0"] = dict(m.pop("mirror-0"), vdev_type="raidz", name="raidz1-0")
        r, lines, _, _ = self.heal(d)
        z = [x for x in lines if x[0] == "group" and x[1] == "zfs"][0]
        self.assertEqual((z[5], z[6]), ("yes", "no"))

    def test_every_corpus_layout_is_whole(self):
        """No healthy dump reads as degraded (FreeBSD's GELI leaves, ada0p3.eli, name no
        device of the dump, but are ONLINE)."""
        for src in sorted(CORPUS.glob("*/src.json")):
            r = stacks("heal", src, "-", self.t / "h.json", self.t / "d.json")
            self.assertEqual((r.returncode, r.stdout), (3, ""), f"{src.parent.name}: {r.stderr[-300:]}")

    def test_unreadable_layout(self):
        (self.t / "in.json").write_text("{")
        r = stacks("heal", self.t / "in.json", "-", self.t / "h.json", self.t / "d.json")
        self.assertEqual(r.returncode, 1)


class KeysTokens(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-s5-keys-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_keys_lines(self):
        plan = {"keys": [
            {"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"], "devices": ["vda3"],
             "holds": ["/", "/home"], "unlock": "old_passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "rpool", "kind": "zfs", "names": ["rpool"], "devices": ["vdb3"], "holds": [],
             "unlock": "passphrase", "given": True, "min_bytes": 8, "max_bytes": 512}]}
        layout = {"storage": {"luks_headers": [{"device": "vda3", "file": "luks2-header-u1.img"}]}}
        (self.t / "p.json").write_text(json.dumps(plan))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("keys", self.t / "p.json", self.t / "l.json", "/run/x/hdrs")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([ln.split("\t") for ln in r.stdout.splitlines()], [
            ["cryptroot", "luks_kept_header", "old_passphrase", "no", "1", "512", "cryptroot vda3", "vda3", "/,/home",
             "/run/x/hdrs/luks2-header-u1.img"],
            ["rpool", "zfs", "passphrase", "yes", "8", "512", "rpool", "vdb3", "-", "-"]])

    def test_tokens(self):
        plan = {"tokens": [{"container": "cryptsrv", "kind": "systemd-fido2"}]}
        layout = {"storage": {
            "luks_headers": [{"device": "vda3", "file": "h.img", "label": None}],
            "disks": [{"name": "vda", "partitions": [{"name": "vda3", "content": {
                "type": "crypto_LUKS", "tokens": [{"type": "systemd-tpm2"}, {"type": "systemd-recovery"}]}}]}],
            "dm_devices": [{"name": "dm-0", "slaves": ["vda3"], "dm": {"target": "crypt", "dm_name": "cryptroot"}}]}}
        (self.t / "p.json").write_text(json.dumps(plan))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("tokens", self.t / "p.json", self.t / "l.json")
        self.assertEqual(r.stdout.splitlines(), ["cryptsrv\tsystemd-fido2\tno", "cryptroot\tsystemd-tpm2\tyes"],
                         "a kept header's recovery key still works: not listed")

    def test_luks1_other_keyslots(self):
        # LUKS1 is made anew with one passphrase: its other keyslots are listed.
        layout = {"storage": {"disks": [{"name": "vda", "partitions": [
            {"name": "vda2", "content": {"type": "crypto_LUKS", "version": "1", "keyslots_active": 3}},
            {"name": "vda3", "content": {"type": "crypto_LUKS", "version": "1", "keyslots_active": 1}}]}],
            "dm_devices": [{"name": "dm-0", "slaves": ["vda2"], "dm": {"target": "crypt", "dm_name": "cryptold"}}]}}
        (self.t / "p.json").write_text(json.dumps({}))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("tokens", self.t / "p.json", self.t / "l.json")
        self.assertEqual(r.stdout.splitlines(), ["cryptold\tluks1-keyslots:2\tno"])

    @unittest.skipUnless((CORPUS / "ubuntu26-luks" / "src.json").exists(), "needs the holt corpus")
    def test_needs_keys(self):
        for guest, want in (("ubuntu26-luks", 0), ("ubuntu26-raid", 1), ("void-zbm-enc", 0), ("rocky10-lvm", 1)):
            r = stacks("needs-keys", CORPUS / guest / "src.json")
            self.assertEqual(r.returncode, want, guest)


FAKE_CRYPTSETUP = r"""#!/bin/bash
# open --test-passphrase --key-file FILE HEADER: 0 when FILE's bytes are HEADER.pass's, else 2.
echo "$*" >>"$FAKE_T/calls"
[ "$1 $2 $3" = "open --test-passphrase --key-file" ] || exit 1
cmp -s "$4" "$5.pass" && exit 0
exit 2
"""


@unittest.skipUnless(BASH, "needs bash")
class Ask(unittest.TestCase):
    """bko-stick-restore's key questions, its functions alone with bko-stick-lib's
    keyboard_note, a say that logs, and a die that exits."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-s5-ask-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "cryptsetup", FAKE_CRYPTSETUP)
        os.environ["FAKE_T"] = str(t)
        text = SCRIPT.read_text()
        self.funcs = "".join(function(text, n) for n in (
            "key_test", "new_keyfile", "key_note", "key_bytes", "key_old", "key_given", "key_new", "ask_keys",
            "token_words", "snap_text"))
        for h in ("h1", "h2"):
            (t / f"{h}.img").write_text("header")
            (t / f"{h}.img.pass").write_text(OLD)

    def run_bash(self, snippet, stdin=""):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C PATH={t}/bin:$PATH
. {LIB}
WORK={t}/work LOG={t}/work/run.log STACKSPY={STACKS} NK=0 NOTED=no HDRS={t}
TYPED=() PPF=() KEYS=() KEYSAID=() LOAD=(bko-holt load)
say() {{ printf '%s\\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
hsize() {{ echo "$1 B"; }}
{self.funcs}
{snippet}
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def secrets_absent(self, r):
        calls = (self.t / "calls").read_text() if (self.t / "calls").exists() else ""
        log = (self.t / "work" / "run.log").read_text() if (self.t / "work" / "run.log").exists() else ""
        for text in (calls, log, r.stdout, r.stderr):
            for s in (OLD, NEW, "wrong one"):
                self.assertNotIn(s, text)

    def keyfiles(self):
        d = self.t / "work" / "keys"
        return {p.name: (p.read_text(), oct(p.stat().st_mode & 0o777)) for p in sorted(d.iterdir())} if d.exists() else {}

    def test_old_wrong_then_right_then_reused(self):
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img; echo "K1=$KEYFILE"; '
                          f'key_old other other {self.t}/h2.img; echo "K2=$KEYFILE"', f"wrong one\n{OLD}\n")
        self.assertIn(f"K1={self.t}/work/keys/key-2", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"K2={self.t}/work/keys/key-2", r.stdout, "the second header opens with the one typed: no question")
        self.assertEqual(self.keyfiles(), {"key-2": (OLD, "0o600")}, "the wrong one's file removed; no final newline")
        self.assertIn("that passphrase doesn't open cryptroot's kept LUKS2 header (try 1 of 3)",
                      (self.t / "work" / "run.log").read_text())
        self.secrets_absent(r)

    def test_old_three_wrong(self):
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img', "a\nb\nc\n" + OLD + "\n")
        self.assertIn("DIED: three passphrases were typed for cryptroot, and none opens its kept LUKS2 header", r.stdout)

    def test_old_passphrase_file_first(self):
        (self.t / "pp").write_text(OLD)
        r = self.run_bash(f'PPF=({self.t}/pp); key_old cryptroot cryptroot {self.t}/h1.img; echo "K=$KEYFILE"')
        self.assertIn(f"K={self.t}/pp", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.keyfiles(), {})

    def test_old_cryptsetup_cant_tell(self):
        exe(self.t / "bin" / "cryptsetup", "#!/bin/sh\nexit 4\n")
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img', OLD + "\n")
        self.assertIn("DIED: can't check a passphrase against the kept LUKS2 header h1.img (cryptsetup exit 4)", r.stdout)

    def test_new_twice_mismatch_then_match_then_enter(self):
        r = self.run_bash('key_new root_crypt root_crypt luks 1 512; echo "K1=$KEYFILE"; '
                          'key_new rpool rpool zfs 8 512; echo "K2=$KEYFILE"', f"{NEW}\nother\n{NEW}\n{NEW}\n\n")
        self.assertIn(f"K1={self.t}/work/keys/key-1", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"K2={self.t}/work/keys/key-1", r.stdout, "Enter: the one typed last")
        self.assertEqual(self.keyfiles(), {"key-1": (NEW, "0o600")})
        self.assertIn("aren't the same (try 1 of 3)", (self.t / "work" / "run.log").read_text())
        self.secrets_absent(r)

    def test_new_too_short_for_zfs(self):
        r = self.run_bash('key_new rpool rpool zfs 8 512; echo "K=$KEYFILE"', "short\nlonger one\nlonger one\n")
        self.assertIn(f"K={self.t}/work/keys/key-1", r.stdout, r.stdout + r.stderr)
        self.assertIn("rpool's passphrase must be 8 to 512 characters (try 1 of 3)", (self.t / "work" / "run.log").read_text())

    def test_new_no_answer(self):
        r = self.run_bash('key_new rpool rpool zfs 8 512', "")
        self.assertIn("DIED: no passphrase was given for rpool; nothing was changed", r.stdout)

    def plan(self, keys):
        (self.t / "plan.json").write_text(json.dumps({"keys": keys}))
        (self.t / "layout.json").write_text(json.dumps({"storage": {"luks_headers": [
            {"device": "vda3", "file": "h1.img"}]}}))

    def test_ask_keys(self):
        self.plan([
            {"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"], "devices": ["vda3"],
             "holds": ["/"], "unlock": "old_passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "cryptswap", "kind": "luks", "names": ["cryptswap"], "devices": ["vdb1"], "holds": [],
             "unlock": "temporary", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "old1", "kind": "luks", "names": ["old1"], "devices": ["vdc1"], "holds": ["/srv"],
             "unlock": "passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "rpool", "kind": "zfs", "names": ["rpool"], "devices": ["vdd1"], "holds": [],
             "unlock": "passphrase", "given": True, "min_bytes": 8, "max_bytes": 512}])
        r = self.run_bash(f'LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json; printf "%s\\n" "${{LOAD[@]}}"; '
                          'printf "SAID %s\\n" "${KEYSAID[@]}"', f"{OLD}\n\n")
        k = f"{self.t}/work/keys/key-1"
        # Each key file of ours is wiped by load's boot stage (--wipe-secret,
        # holt-json.md's open question 25).
        self.assertIn(f"--key-file\ncryptroot={k}\n--key-file\nvda3={k}\n--wipe-secret\n{k}\n"
                      f"--key-file\nold1={k}\n--wipe-secret\n{k}\n", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("cryptswap=", r.stdout)
        self.assertNotIn("rpool=", r.stdout, "given: load has it already")
        self.assertIn("SAID cryptroot (it holds /): its kept LUKS2 header, opened with the passphrase it had (checked).", r.stdout)
        self.assertIn("SAID rpool: the key given with --key-file.", r.stdout)
        self.secrets_absent(r)

    def given_kept(self, keys_line):
        self.plan([{"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"],
                    "devices": ["vda3"], "holds": ["/"], "unlock": "old_passphrase", "given": True,
                    "min_bytes": 1, "max_bytes": 512}])
        return self.run_bash(f'{keys_line}; LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json && echo ASKED; '
                             'printf "SAID %s\\n" "${KEYSAID[@]}"')

    def test_given_key_checked_against_the_kept_header(self):
        (self.t / "right").write_text(OLD)
        (self.t / "wrong").write_text("wrong one")
        r = self.given_kept(f"KEYS=(cryptroot={self.t}/right)")
        self.assertIn("ASKED", r.stdout, r.stdout + r.stderr)
        self.assertIn("SAID cryptroot (it holds /): its kept LUKS2 header, opened with the key given with --key-file (checked).",
                      r.stdout)
        self.assertIn(f"--key-file {self.t}/right {self.t}/h1.img", (self.t / "calls").read_text())
        r = self.given_kept(f"KEYS=(vda3={self.t}/wrong)")
        self.assertIn("DIED: cryptroot (it holds /): the key given with --key-file vda3=... doesn't open its kept "
                      "LUKS2 header", r.stdout)
        self.assertNotIn("ASKED", r.stdout)
        r = self.given_kept(f"KEYS=(other={self.t}/right)")
        self.assertIn("DIED: cryptroot (it holds /): bko-holt load says its key is given, but no --key-file names it",
                      r.stdout)
        self.secrets_absent(r)

    def test_ask_keys_fails_closed(self):
        for unlock, words in (("key_file_elsewhere", "DIED: k (it holds /data): the installed system opens it with a key file"),
                              ("something_new", "DIED: k (it holds /data): bko-holt load asks for a key in a way this script doesn't know")):
            self.plan([{"group": "k", "kind": "luks", "names": ["k"], "devices": ["vda1"], "holds": ["/data"],
                        "unlock": unlock, "given": False, "min_bytes": 1, "max_bytes": 512}])
            r = self.run_bash(f'LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json')
            self.assertIn(words, r.stdout)

    def test_snap_text_marks(self):
        r = self.run_bash('snap_text 100 "bko-unchecked,degraded:md0,partial:3,excluded:/home"')
        self.assertEqual(r.stdout.strip(), "(100 B, degraded source: md0, PARTIAL: 3 path(s) not backed up whole, left out: /home)")

    def test_token_words_luks1(self):
        r = self.run_bash('token_words cryptold luks1-keyslots:2 no')
        self.assertEqual(r.stdout.strip(), "cryptold: made anew (LUKS1 keeps no header), with only the passphrase "
                         "given for it: its 2 other keyslot(s) (another passphrase, a key file, a clevis binding) are "
                         "gone: add them again on the restored system (cryptsetup luksAddKey, clevis luks bind).")

    def test_token_words(self):
        r = self.run_bash('token_words cryptroot systemd-tpm2 yes; token_words cryptsrv systemd-fido2 no')
        lines = r.stdout.splitlines()
        self.assertIn("cryptroot: its systemd-tpm2 enrolment came back with its kept header", lines[0])
        self.assertIn("--wipe-slot=tpm2", lines[0])
        self.assertIn("cryptsrv: made anew, so its systemd-fido2 enrolment is gone: enrol it again on the restored "
                      "system (systemd-cryptenroll --fido2-device=auto).", lines[1])


@unittest.skipUnless((CORPUS / "ubuntu26-zfsmirror" / "src.json").exists(), "needs the holt corpus")
class Layout(unittest.TestCase):
    """layout_info and matches: the backup's disks are the ones load maps, never a ZFS
    volume (Ubuntu's keystore zd0) or a RAM disk (holt's rawpart::unmapped_kind); the
    20261210 farm run's Q40/Q41 ubuntu26-zfsmirror matched no backup by serial and
    stopped with "no answer" over zd0 (no serial)."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-s5-layout-"))
        self.addCleanup(shutil.rmtree, t, True)
        text = SCRIPT.read_text()
        self.funcs = "".join(function(text, n) for n in ("layout_info", "matches"))

    def layout(self, d):
        p = self.t / "layout.json"
        p.write_text(json.dumps(d))
        return p

    def run_bash(self, snippet):
        script = f"""set -uo pipefail
export LC_ALL=C
INTERNAL=()
serial_disk() {{ case $1 in BKOS1D0) echo nvme0n1 ;; BKOS1D1) echo nvme1n1 ;; *) return 1 ;; esac; }}
{self.funcs}
{snippet}
"""
        exe(self.t / "s.sh", script)
        return subprocess.run([BASH, str(self.t / "s.sh")], capture_output=True, text=True, timeout=60)

    def zfsmirror(self):
        d = corpus("ubuntu26-zfsmirror")
        for k, ser in zip(d["storage"]["disks"], ("BKOS1D0", "BKOS1D1")):
            k["serial"] = ser
        return d

    def test_zvol_is_not_a_disk(self):
        r = self.run_bash(f'layout_info {self.layout(self.zfsmirror())} | tail -n +2 | cut -f1')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["vda", "vdb"])

    def test_zvol_keeps_the_match(self):
        r = self.run_bash(f'matches {self.layout(self.zfsmirror())} && echo MATCH')
        self.assertEqual(r.stdout.strip(), "MATCH", r.stderr)

    def test_ram_disk_is_not_a_disk(self):
        d = self.zfsmirror()
        d["storage"]["disks"].append({"name": "zram0", "kind": "ram", "size_bytes": 1 << 30,
                                      "links": [], "content": {"type": "swap", "version": "1"}})
        r = self.run_bash(f'layout_info {self.layout(d)} | tail -n +2 | cut -f1')
        self.assertEqual(r.stdout.split(), ["vda", "vdb"], r.stderr)

    def test_a_disk_with_no_serial_still_counts(self):
        d = self.zfsmirror()
        d["storage"]["disks"][1]["serial"] = None
        r = self.run_bash(f'matches {self.layout(d)} && echo MATCH || echo NO')
        self.assertEqual(r.stdout.strip(), "NO", r.stderr)


FAKE_HOLT = r"""#!/bin/bash
# load --help: names --leave-out-disk unless $FAKE_T/old; load ... --json:
# $FAKE_T/plan.json, exit 4.
echo "$*" >>"$FAKE_T/calls"
if [ "$2" = "--help" ]; then
    [ -e "$FAKE_T/old" ] && echo "usage: bko-holt load LAYOUT [--json]" || echo "usage: bko-holt load LAYOUT [--json] [--leave-out-disk SRC]..."
    exit 0
fi
cat "$FAKE_T/plan.json"
exit 4
"""


class LeaveOut(unittest.TestCase):
    """leave_out_offer (audit 2026-12-14 A6): load's plan names a disk of the
    backup that holds none of it (disk_not_in_backup); it is left out only
    on y, Enter being no, and only the disk names the plan gives are taken."""

    PROBLEM = {"code": "disk_not_in_backup", "disks": ["sdk"], "system": ["vda"], "os": "Ubuntu Core",
               "text": "Ubuntu Core: the dump has sdk (...) too, which holds nothing of the backup's tree: ..."}

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-leave-out-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "bko-holt", FAKE_HOLT)
        os.environ["FAKE_T"] = str(t)
        self.funcs = "".join(function(SCRIPT.read_text(), n) for n in ("src_words", "leave_out_offer"))

    def plan(self, *problems):
        (self.t / "plan.json").write_text(json.dumps({"format": "bko-holt-plan", "schema": 1, "problems": list(problems)}))

    def run_bash(self, stdin):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C
. {LIB}
BIN={t}/bin WORK={t}/work LOG={t}/work/run.log LAYOUT={t}/layout.json TGT=/mnt/bko-target
LEAVE_OUT=()
DISKS=($'vda\\t64424509440\\tBKOS1D0\\tQEMU HARDDISK' $'sdk\\t4294967296\\t-\\t-')
say() {{ printf '%s\\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
{self.funcs}
leave_out_offer
echo "LEFT=${{LEAVE_OUT[*]}}"
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        return (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []

    def test_yes_leaves_it_out(self):
        self.plan({"code": "key_needed", "text": "x"}, self.PROBLEM)
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("The backup of this Ubuntu Core holds the system's own files only.  The backup's disk sdk (4.0 GiB, no serial) holds none of them", r.stdout)
        self.assertEqual(self.calls()[-1], f"load {self.t}/layout.json --target /mnt/bko-target --json", "a plan: nothing mapped, nothing written")
        self.assertIn("left out (--leave-out-disk): sdk", (self.t / "work" / "run.log").read_text())

    def test_no_is_the_default(self):
        self.plan(self.PROBLEM)
        for answer in ("\n", "n\n", "no\n", "leave\n"):
            r = self.run_bash(answer)
            self.assertIn("LEFT=\n", r.stdout, answer)
            self.assertNotIn("DIED", r.stdout)

    def test_nothing_asked_without_the_problem(self):
        self.plan({"code": "not_mapped", "text": "x", "disk": "sdk"})
        r = self.run_bash("")
        self.assertEqual(r.stdout, "LEFT=\n", r.stdout + r.stderr)

    def test_nothing_asked_of_an_older_bko_holt(self):
        (self.t / "old").write_text("")
        self.plan(self.PROBLEM)
        r = self.run_bash("")
        self.assertEqual(r.stdout, "LEFT=\n", r.stdout + r.stderr)
        self.assertEqual(self.calls(), ["load --help"], "no plan run")

    def test_only_disk_names_are_taken(self):
        self.plan(dict(self.PROBLEM, disks=["sdk", "x; rm -rf /", "-o", "mmcblk0"]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk mmcblk0\n", r.stdout, r.stdout + r.stderr)


class AcceptEmpty(unittest.TestCase):
    """--accept-empty DEV (audit 2026-12-14 list A, entry 4): load's JSON
    plan without the flag says what each DEV holds (only_copy's and
    fs_unrecognised's dev, type, mount, target, by; zfs_stale_pool's dev,
    target, pool, guid, live_guid; lv_unread's lv); the
    words go on the confirm screen, LOAD gets the flag, and y is asked
    before ERASE, Enter being no."""

    ONLY_COPY = {"code": "only_copy", "dev": "sdb2", "target": "sdb", "type": "ext4", "mount": "/srv/archive",
                 "text": "sdb2: its ext4 is on /dev/sdb2 right now, as the dump found it, ... or give --accept-empty sdb2 ..."}
    UNRECOGNISED = {"code": "fs_unrecognised", "dev": "sda4", "mount": "/srv/old", "type": "reiserfs", "by": "fstab",
                    "text": "sda4: nothing bko-holt recognises is on it ... or give --accept-empty sda4 ..."}
    ROOT = {"code": "fs_unrecognised", "dev": "sda3", "mount": "/", "type": "reiserfs", "by": "fstab", "text": "sda3: ... no flag allows this"}
    UNREAD = {"code": "lv_unread", "lv": "vg0/scratch", "bytes": 8 << 30, "text": "thin LV vg0/scratch ..."}
    STALE = {"code": "zfs_stale_pool", "dev": "vdc1", "target": "vdd", "pool": "rpool", "guid": "9999999999999999999",
             "live_guid": "15105800815207446011", "text": "vdc1: the exported ZFS pool rpool (GUID 9999999999999999999) ... or give --accept-empty vdc1 ..."}

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-accept-empty-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "bko-holt", FAKE_HOLT)
        os.environ["FAKE_T"] = str(t)
        self.funcs = "".join(function(SCRIPT.read_text(), n) for n in ("accept_empty_words", "accept_empty_confirm"))

    def plan(self, *problems):
        (self.t / "plan.json").write_text(json.dumps({"format": "bko-holt-plan", "schema": 1, "problems": list(problems)}))

    def run_bash(self, accept, stdin="", then="accept_empty_words"):
        t = self.t
        acc = " ".join(f"'{a}'" for a in accept)
        script = f"""set -uo pipefail
export LC_ALL=C
. {LIB}
BIN={t}/bin WORK={t}/work LOG={t}/work/run.log REASON=
ACCEPT=({acc}) ACC_WORDS=()
LOAD=("$BIN/bko-holt" load {t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb)
say() {{ printf '%s\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
trap 'echo "EXIT REASON=$REASON"' EXIT
{self.funcs}
{then}
echo "LOAD=${{LOAD[*]}}"
for x in ${{ACC_WORDS[@]+"${{ACC_WORDS[@]}}"}}; do echo "WORDS=$x"; done
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        return (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []

    def words(self, r):
        return [l[6:] for l in r.stdout.splitlines() if l.startswith("WORDS=")]

    def test_each_refusal_in_plain_words_and_the_flag_on_load(self):
        self.plan({"code": "key_needed", "text": "x"}, self.ONLY_COPY, self.UNRECOGNISED, self.UNREAD)
        r = self.run_bash(["sdb2", "sda4", "vg0/scratch"])
        load = f"{self.t}/bin/bko-holt load {self.t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb"
        # The plan asked without the flag; then LOAD has it, for each.
        self.assertEqual(self.calls(), [f"load {self.t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb --json"])
        self.assertIn(f"LOAD={load} --accept-empty sdb2 --accept-empty sda4 --accept-empty vg0/scratch\n", r.stdout, r.stdout + r.stderr)
        w = self.words(r)
        self.assertEqual(len(w), 3, r.stdout)
        self.assertEqual(w[0], "sdb2 (ext4, listed in fstab for /srv/archive) is on /dev/sdb now, and that is its only copy: it was mounted nowhere when the backup was made, so the backup has none of its files.  The restore erases it and makes it anew, EMPTY: its files are lost.")
        self.assertTrue(w[1].startswith("sda4 (reiserfs, mounted at /srv/old) holds something bko-holt doesn't recognise, so none of its files are in the backup.  It comes back EMPTY and is not mounted"), w[1])
        self.assertIn("The restored fstab still names it", w[1])
        self.assertEqual(w[2], "the LV vg0/scratch wasn't active when the backup's layout was made, so its content isn't in the backup.  It comes back EMPTY.")
        self.assertIn("--accept-empty: sdb2 (ext4", (self.t / "work" / "run.log").read_text())

    def test_an_old_pool_in_plain_words(self):
        """zfs_stale_pool (audit 2026-12-14 list A, entry 6; A14): its dev,
        target, pool and both GUIDs."""
        self.plan(self.STALE, dict(self.STALE, dev="vdb1", target=None, pool=None, guid=None, live_guid=None))
        r = self.run_bash(["vdc1", "vdb1"])
        self.assertIn("--accept-empty vdc1 --accept-empty vdb1\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "vdc1 on /dev/vdd holds an old ZFS pool named rpool (GUID 9999999999999999999).  It is not the rpool that the backup has (GUID 15105800815207446011): it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "vdb1 holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
        ], r.stdout + r.stderr)

    def test_an_old_pool_in_a_container_in_plain_words(self):
        """zfs_stale_pool for a pool on LUKS or md (review-today P-5): its
        container and where it is."""
        self.plan(dict(self.STALE, dev="dm-3", container="crypto_LUKS", container_at="vdd2"),
                  dict(self.STALE, dev="md9", target=None, pool=None, guid=None, live_guid=None, container="linux_raid_member"),
                  dict(self.STALE, dev="dm-7", target=None, pool=None, guid=None, live_guid=None, container="x", container_at=None))
        r = self.run_bash(["dm-3", "md9", "dm-7"])
        self.assertIn("--accept-empty dm-3 --accept-empty md9 --accept-empty dm-7\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "dm-3 (in a LUKS container on /dev/vdd2) on /dev/vdd holds an old ZFS pool named rpool (GUID 9999999999999999999).  It is not the rpool that the backup has (GUID 15105800815207446011): it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "md9 (in an md (software RAID) array) holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "dm-7 (in a container) holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
        ], r.stdout + r.stderr)

    def test_no_refusal_or_root_gives_plainer_words(self):
        self.plan(self.ROOT)
        r = self.run_bash(["sda3", "sdz9"])
        self.assertEqual(self.words(r), ["sda3 comes back EMPTY: what it holds isn't in the backup (the plan below says how).",
                                         "sdz9 comes back EMPTY: what it holds isn't in the backup (the plan below says how)."], r.stdout + r.stderr)
        self.assertIn("--accept-empty sda3 --accept-empty sdz9\n", r.stdout)

    def test_nothing_without_the_option(self):
        self.plan(self.ONLY_COPY)
        r = self.run_bash([], then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(self.calls(), [], "no plan run")
        self.assertNotIn("--accept-empty", r.stdout)
        self.assertEqual(self.words(r), [])

    def test_y_goes_on_enter_stops(self):
        self.plan(self.ONLY_COPY)
        r = self.run_bash(["sdb2"], "y\n", then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("LOAD=", r.stdout)
        for answer in ("\n", "n\n", "no\n", "ERASE\n"):
            r = self.run_bash(["sdb2"], answer, then="accept_empty_words; accept_empty_confirm")
            self.assertEqual(r.returncode, 1, answer)
            self.assertNotIn("LOAD=", r.stdout, answer)
            self.assertIn("EXIT REASON=not confirmed; nothing was changed", r.stdout, answer)

    def test_option_takes_only_layout_names(self):
        for bad in ("-x", "x; rm -rf /", "/dev/sdb2", "a/b/c", ""):
            r = subprocess.run([BASH, str(SCRIPT), "--accept-empty", bad], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 1, bad)
            self.assertIn("usage: bko-stick-restore", r.stderr, bad)
            self.assertIn("[--accept-empty DEV]...", r.stderr)
        r = subprocess.run([BASH, str(SCRIPT), "--help"], capture_output=True, text=True, timeout=60)
        self.assertIn("--accept-empty DEV", r.stdout)


class Script(unittest.TestCase):
    """What bko-stick-restore does with a stacked backup, read off its text."""

    def setUp(self):
        self.t = SCRIPT.read_text()

    def test_order(self):
        t = self.t
        heal = t.index('"$STACKSPY" heal "$LAYOUT"')
        headers = t.index('run "$BIN/bko-holt" luks-headers "$LAYOUT" "$HDRS"')
        mapping = t.index('step "the disks to restore onto"')
        keys = t.index('ask_keys "$WORK/plan-keys.json"')
        plan = t.index('step "planning the restore"')
        erase = t.index('confirm_word "Everything on the disks above will be erased.')
        self.assertLess(heal, headers)
        self.assertLess(headers, mapping)
        self.assertLess(mapping, keys)
        self.assertLess(keys, plan)
        self.assertLess(plan, erase)
        self.assertIn('LOAD+=(--luks-header-dir "$HDRS")', t)
        # A disk that holds none of the backup: asked before any disk is
        # chosen, and left out of every load (audit 2026-12-14 A6).
        offer = t.index("\nleave_out_offer\n")
        self.assertLess(mapping, offer)
        self.assertLess(offer, t.index("for line in \"${DISKS[@]}\"; do\n    IFS=$'\\t' read -r name bytes serial model <<<\"$line\"\n    if [[ -n ${OPT_MAP[$name]+x} ]]; then\n        TAKEN"))
        self.assertIn('for d in ${LEAVE_OUT[@]+"${LEAVE_OUT[@]}"}; do LOAD+=(--leave-out-disk "$d"); done', t)
        self.assertIn('confirm_word "Type DEGRADED to build it degraded', t)
        # --accept-empty: the plan's words once LOAD is whole but for the
        # keys asked, and y asked after the confirm screen, before ERASE.
        words = t.index("\naccept_empty_words\n")
        self.assertLess(t.index('for k in ${KEYS[@]+"${KEYS[@]}"}; do LOAD+=(--key-file "$k"); done'), words)
        self.assertLess(words, keys)
        ask = t.index("\naccept_empty_confirm\n")
        self.assertLess(t.index('    STEP=done RESULT=DRY REASON=\n    exit 0\nfi'), ask)
        self.assertLess(ask, erase)
        self.assertIn('echo "Comes back EMPTY (--accept-empty): $x"', t)

    def test_keys_in_ram(self):
        t = self.t
        self.assertIn('for k in ${KEYS[@]+"${KEYS[@]}"} ${PPF[@]+"${PPF[@]}"}; do', t)
        self.assertIn("--key-file and --passphrase-file must be in RAM (tmpfs), never on a disk", t)
        self.assertLess(t.index("--key-file and --passphrase-file must be in RAM"), t.index('step "finding the stick"'))

    def test_password_typed_is_wiped_by_the_boot_stage(self):
        # holt-json.md's open question 25: the password typed here goes with
        # load's own keys, before anything runs from the restored system; a
        # given --password-file stays.
        t = self.t
        at = t.index('LOAD+=(--repo "$REPO" --password-file "$PW"')
        self.assertLess(at, t.index('[[ $PW_OURS != yes ]] || LOAD+=(--wipe-secret "$PW")'))
        f = function(t, "ask_keys")
        self.assertIn('[[ $KEYFILE != "$WORK/keys/"* ]] || LOAD+=(--wipe-secret "$KEYFILE")', f)

    def test_key_material_gone_at_the_end(self):
        fin = function(self.t, "finish")
        self.assertIn('rm -rf "$WORK/keys" "$WORK/luks-headers"', fin)
        self.assertLess(fin.index('rm -rf "$WORK/keys"'), fin.index("exit 0"))

    def test_passphrases_never_logged(self):
        for name in ("key_old", "key_new"):
            f = function(self.t, name)
            self.assertIn("read -r -s -p", f)
            self.assertIn("printf '%s' \"$pp\" >\"$KEYFILE\"", f)
            self.assertNotRegex(f, r"say [^\n]*\$pp")
            self.assertNotRegex(f, r"echo [^\n]*\$pp")


if __name__ == "__main__":
    unittest.main()
