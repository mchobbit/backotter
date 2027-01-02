"""ht1.sh's HT_TOP_ROW=1 (docs/design/unreached-subvolumes.md; testvm/holttest1d/README.md, "The
btrfs's top level"): the row in the dump for load, the top level's backup and records, and the
snapshots that SNAPS then reads.  The driver's own lines, over fakes.  No VM, no root, no host."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
import shtools  # noqa: E402
from t2lib import keys  # noqa: E402

REPO = TESTS.parent.parent.parent
HT1 = REPO / "testvm/holttest1d/ht1.sh"
TEXT = HT1.read_text()
BASH = shtools.bash(4, 4)
BLOCKS = re.findall(r"^# t2-only: top-row\n(.*?)^# t2-only-end\n", TEXT, re.M | re.S)
CORPUS = REPO / "holt/tests/corpus"
UUID = "bc000000-0000-4000-8000-000000000004"
TS = "timeshift-btrfs/snapshots/2026-11-14_04-34-40/@"


def block(word):
    [b] = [b for b in BLOCKS if word in b]
    return b


STUBS = """set -uo pipefail
ok() { echo "PASS $*"; }; bad() { echo "FAIL $*"; }; harness() { echo "HARNESS $*"; }
ht_meta() { echo "$1-meta"; }; ht_meta_new() { echo "$1-meta"; }
findmnt() {
    case $* in
    *FSROOT*) printf '%s\\n' "AAAA /data" "$UU /@" "$UU /@home/x" "$UU /@swapfile" ${EXTRA:+"$UU $EXTRA"} ;;
    *) printf '%s\\n' "AAAA /dev/other" "$UU /dev/mapper/root[/@]" "$UU /dev/mapper/root[/@home]" ;;
    esac
}
mount() { echo "mount $*" >> "$R/did"; }; umount() { echo "umount $*" >> "$R/did"; }; mountpoint() { [[ -d ${*: -1} ]]; }
python3() {
    case $* in
    *fsmeta.py*|*judge.py*) printf '%s\\n' "$*" >> "$R/did"; echo "DIFF a"; echo last; return ${RC:-0} ;;
    esac
    command python3 "$@"
}
rustic() { printf '<%s>' "$@" >> "$R/did"; echo >> "$R/did"; [[ $1 != "${NO:-}" ]]; }
R=$T S=$T/share T=/t HERE=/here SRC_MP=/mnt/src
"""


@unittest.skipUnless(BASH, "needs bash 4.4 or newer")
class Row(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-top-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        for d in ("logs", "dumps", "share/repo"):
            (self.t / d).mkdir(parents=True)

    def source(self, guest=None, change=None):
        d = json.loads((CORPUS / guest / "src.json").read_text())
        # (tumbleweed's is from before the dump had these.)
        d["storage"].setdefault("backup_sources", [{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "subvol": "/@/.snapshots/1/snapshot"}])
        if change:
            change(d["storage"])
        (self.t / "dumps/src.json").write_text(json.dumps(d))
        return d

    def sh(self, script, **env):
        r = subprocess.run([BASH, "-c", STUBS + block("top_row_add() {") + script], capture_output=True, text=True,
                           env=dict({"PATH": os.environ["PATH"], "T": str(self.t), "UU": UUID}, **env))
        self.assertEqual(r.stderr, "")
        return r.stdout

    def did(self):
        return (self.t / "did").read_text().splitlines()

    def test_the_row(self):
        for guest, left_out in (("biglinux", ["/@", "/@home", "/@swapfile"]),
                                ("tumbleweed", ["/@/.snapshots", "/@/home", "/@/opt", "/@/root", "/@/srv", "/@/usr/local", "/@/var"])):
            src = self.source(guest)
            out = self.sh("top_row_add")
            self.assertTrue(out.startswith("PASS "), out)
            self.assertIn(f"without {' '.join(left_out)} (", out)
            got = json.loads((self.t / "share/layout.json").read_text())
            row = got["storage"]["backup_sources"].pop()
            self.assertEqual(got, src, "the row is all that's new")
            self.assertEqual((row["path"], row["from"], row["device"], row["fstype"], row["subvol"], row["exclude"]),
                             (f"/.bko-holt/btrfs/{UUID}", None, src["storage"]["backup_sources"][0]["device"], "btrfs", "/", left_out))
            self.assertEqual(json.loads((self.t / "dumps/src.json").read_text()), src, "the source's own dump has none")

    def test_no_row_to_make(self):
        for guest, change, why in (
                ("biglinux", lambda st: st["btrfs"][0]["mounted_subvolumes"].append({"target": "/top", "subvol": "/"}), "the btrfs's top level is mounted"),
                ("biglinux", lambda st: st["backup_sources"][0].update(fstype="ext4"), "/ is on no btrfs")):
            self.source(guest, change)
            out = self.sh("top_row_add; echo rc=$?")
            self.assertRegex(out, rf"^FAIL HT_TOP_ROW: no row for the btrfs's top level: {re.escape(why)}.*\nrc=1\n$")
            self.assertFalse((self.t / "share/layout.json").exists())

    def test_the_backup_and_the_record(self):
        self.source("biglinux", lambda st: st["btrfs"][0]["mounted_subvolumes"].append({"target": "/odd", "subvol": "/a [b]*"}))
        out = self.sh("top_row_add >/dev/null; top_mount /mnt/src && top_backup rustic && top_record src; top_umount")
        self.assertRegex(out, r"^PASS rustic-bko backup of the btrfs's top level, merged with the rest .*\n$")
        top = f"{self.t}/top-mnt"
        globs = "".join(f"<--glob><!{x}>" for x in (f"{top}/@", f"{top}/@home", f"{top}/@swapfile", top + r"/a \[b\]\*"))
        self.assertEqual(self.did(), [
            f"mount -t btrfs -o ro,noatime,subvolid=5 /dev/mapper/root {top}",
            f"<backup><--set-atime><yes><--as-path></mnt/src/.bko-holt/btrfs/{UUID}>{globs}<{top}>", "<merge><--delete>",
            f"/t/compare/fsmeta.py record {top} srctop-meta --skip @ --skip @home --skip @swapfile --skip a [b]*", f"umount {top}"])
        self.assertFalse((self.t / "top-mnt").exists())

    def test_a_mount_that_the_source_had_not(self):
        """vm-mount mounts what fstab names, so also a /data that wasn't mounted on the source."""
        self.source("biglinux")
        self.assertEqual(self.sh("top_row_add >/dev/null; top_only /mnt/src; echo rc=$?"), "rc=0\n")
        for extra, said in (("/@data", "/@data"), (r"/@homes\x20old", "/@homes old")):
            out = self.sh("top_row_add >/dev/null; top_only /mnt/src; echo rc=$?", EXTRA=extra)
            self.assertRegex(out, rf"^HARNESS mount the source: vm-mount mounted {said} of its btrfs, which the running source had not .*\nrc=1\n$")
        self.source("biglinux", lambda st: st["btrfs"][0]["mounted_subvolumes"].append({"target": "/odd", "subvol": "/@homes old"}))
        self.assertEqual(self.sh("top_row_add >/dev/null; top_only /mnt/src; echo rc=$?", EXTRA=r"/@homes\x20old"), "rc=0\n")

    def test_data_that_the_source_had_not_mounted(self):
        self.source("biglinux")
        sshk = 'sshk() { printf "%s\\n" "$*" >> "$R/did"; printf "$SAID"; }; HT_NOT_MOUNTED=/data; top_not_mounted key'
        said = "/data, which the source hadn't mounted: the restored system"
        self.assertEqual(self.sh(sshk, SAID="/@data\\n12\\n"), f"PASS {said}'s fstab mounts /@data, files: 12\n")
        self.assertEqual(self.did(), ["key findmnt -no FSROOT '/data' && find '/data' -type f | wc -l && umount '/data'"])
        for bad in ("", "/@data\\n0\\n", "/@data\\n12\\numount: /data: target is busy.\\n"):
            self.assertRegex(self.sh(sshk, SAID=bad), rf"^FAIL {said} should mount it, with files: .*\n$")

    def test_what_fails_is_said(self):
        self.source("biglinux")
        for script, env, said in (("top_mount /mnt/src", {"UU": "BBBB"}, f"mount the top level of the btrfs {UUID} that /mnt/src shows"),
                                  ("top_backup rustic", {"NO": "backup"}, "rustic-bko backup of the btrfs's top level (logs/backup.log)"),
                                  ("top_backup rustic", {"NO": "merge"}, "rustic-bko backup of the btrfs's top level (logs/backup.log)"),
                                  ("top_record dst", {"RC": "1"}, "fsmeta record of the btrfs's top level (logs/fsmeta-dsttop.log)")):
            self.assertEqual(self.sh(f"top_row_add >/dev/null; {script}; echo rc=$?", **env), f"FAIL {said}\nrc=1\n")

    def test_the_judge(self):
        for rc, said in (("0", "PASS fsmeta: the btrfs's top level, and the subvolumes that no mount shows, as the source's (last)\n"),
                         ("1", "FAIL fsmeta: the btrfs's top level: DIFF a (logs/fsjudge-top.txt)\n")):
            self.assertEqual(self.sh("top_judge", RC=rc), said)
        self.assertEqual(self.did()[0], f"/here/judge.py fs /t/compare/fsmeta.py srctop-meta dsttop-meta --top {self.t}/dumps/src-row.json src-meta dst-meta")

    def test_the_snapshots_judge(self):
        for rc, said in (("0", "PASS btrfs snapshots: 2 checks, extents shared, with the live system too: last (logs/snaps-judge.txt)\n"),
                         ("1", "FAIL btrfs snapshots: (logs/snaps-judge.txt)\n")):
            self.assertEqual(self.sh("top_snaps_judge", RC=rc), said)
        self.assertEqual(self.did()[0], f"/here/judge.py snaps {self.t}/dumps/src-row.json {self.t}/logs/source-snaps.txt {self.t}/logs/restored-snaps.txt")

    def test_a_cut_run_unmounts_it_first(self):
        rel = "ht_release() { echo rest; }\n" + block("ht_release_rest")
        self.assertEqual(self.sh(rel + "top_umount() { echo top; }; ht_release", HT_TOP_ROW="1"), "top\nrest\n")
        self.assertEqual(self.sh(rel + "ht_release"), "rest\n")


class Settings(unittest.TestCase):
    def test_the_line_that_vm_mount_leaves_out(self):
        script = "VARIANT= RF_VARIANT= JSON_RUN= RESCUE= ROLOG= LUNREAD=\n" + block("exit 2") + "env | grep ^VM_MOUNT_SKIP\n"
        for env, rc, said in (({"HT_TOP_ROW": "1", "HT_NOT_MOUNTED": "/data"}, 0, "VM_MOUNT_SKIP=/data\n"), ({"HT_TOP_ROW": "1"}, 1, ""),
                              ({"HT_NOT_MOUNTED": "/data"}, 2, ""), ({"HT_TOP_ROW": "1", "HT_NOT_MOUNTED": "data"}, 2, ""), ({"HT_TOP_ROW": "1", "HT_NOT_MOUNTED": "/"}, 2, "")):
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **env))
            self.assertEqual((r.returncode, r.stdout), (rc, said), (env, r.stderr))
        vm_mount = (REPO / "testvm/vm-mount").read_text()
        [skip] = re.findall(r"^# t2-only: top-row\n(.*?)^# t2-only-end\n", vm_mount, re.M | re.S)
        for env, left in (({}, "/home /data /data2 "), ({"VM_MOUNT_SKIP": "/data"}, "vm-mount: skipping /data: VM_MOUNT_SKIP\n/home /data2 ")):
            r = subprocess.run(["bash", "-c", "set -euo pipefail\nfor target in /home /data /data2; do\n" + skip + "x+=\"$target \"; done; printf %s \"$x\""],
                               capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"], "x": ""}, **env))
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, left, ""))

    def test_what_it_goes_with(self):
        script = "set -uo pipefail\nVARIANT=${V-} RF_VARIANT= JSON_RUN=${J-} RESCUE= ROLOG= LUNREAD=\nht_t2_row() { echo row; }\n" + block("exit 2") + "ht_t2_row\n"
        for env, rc, said in (({}, 0, "row\n"), ({"HT_TOP_ROW": "1"}, 0, ""), ({"HT_TOP_ROW": "1", "V": "smaller"}, 0, ""), ({"HT_TOP_ROW": "yes"}, 2, ""),
                              ({"HT_TOP_ROW": "1", "V": "bs2"}, 2, ""), ({"HT_TOP_ROW": "1", "J": "1"}, 2, ""), ({"HT_TOP_ROW": "1", "HT_REFORMAT": "/=xfs"}, 2, "")):
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **env))
            self.assertEqual((r.returncode, r.stdout), (rc, said), (env, r.stderr))

    def test_no_cell_keys_it(self):
        for variant in (None, "smaller", "oneshot", "json", "bs2"):
            left = keys.only_text(HT1.read_bytes(), variant)
            for word in (b"HT_TOP_ROW", b"top_row", b"top_mount", b"top_umount", b"toprec", b"srctop", b"NOT_MOUNTED", b"not_mounted"):
                self.assertNotIn(word, left, (word, variant))

    def test_every_line_asks_for_the_setting(self):
        """A run without it does nothing new: each block but the functions' asks for it, or for what such a one set."""
        for b in BLOCKS:
            self.assertTrue("${HT_TOP_ROW:-}" in b or "toprec" in b or "top_row_add() {" in b, b)


@unittest.skipUnless(BASH, "needs bash 4.4 or newer")
class Snaps(unittest.TestCase):
    """SNAPS on a fake BigLinux: Timeshift's snapshot is writable, and no mount of the system shows it.  data is no snapshot."""

    def run_snaps(self, **env):
        with tempfile.TemporaryDirectory(prefix="ht1-snaps-") as t:
            top = Path(t, "top")
            (top / TS).mkdir(parents=True)
            (top / "ro").mkdir()
            (top / "data").mkdir()
            tools = Path(t, "bin")
            tools.mkdir()
            for name, text in {
                    "mktemp": f'echo "{top}"',
                    "mount": f'echo "$*" > {t}/mounted',
                    "umount": f"rm {t}/mounted",
                    "rmdir": "",
                    "findmnt": f'case $* in *SOURCE*) echo "/dev/vda2[/@]" ;; *"FSROOT /") echo /@ ;; *) echo "u / /@"; [ ! -e {t}/mounted ] || echo "u {top} /" ;; esac',
                    "btrfs": f'''case "$*" in
"subvolume list -r "*) echo "ID 300 gen 4 top level 5 path ro" ;;
"subvolume list "*) echo "ID 258 gen 4 top level 5 path data"; echo "ID 259 gen 3 top level 5 path {TS}"; echo "ID 300 gen 4 top level 5 path ro" ;;
"property get"*ro) case "$*" in */@*) echo ro=false ;; *) echo ro=true ;; esac ;;
"filesystem du"*" {top}") echo "Total Exclusive Shared Filename"; echo "300 30 90 x" ;;
"filesystem du"*" {top}/@/boot") echo "Total Exclusive Shared Filename"; echo "5 1 4 x" ;;
"filesystem du"*) echo "Total Exclusive Shared Filename"; echo "100 10 90 x" ;;
esac'''}.items():
                (tools / name).write_text("#!/bin/sh\n" + text + "\n")
                (tools / name).chmod(0o755)
            snaps = re.search(r"^SNAPS='.*?^echo end'\n", TEXT, re.M | re.S).group(0) + block("SNAPS=")
            script = subprocess.run([BASH, "-c", snaps + 'printf %s "$SNAPS"'], capture_output=True, text=True, env=dict({"PATH": os.environ["PATH"]}, **env)).stdout
            # (Not macOS's sh, bash 3.2, which misreads SNAPS's nested quotes.)
            r = subprocess.run([shutil.which("dash") or BASH, "-c", script], capture_output=True, text=True, env={"PATH": f"{tools}:{os.environ['PATH']}"})
            self.assertEqual(r.stderr, "")
            self.assertFalse(Path(t, "mounted").exists())
            return r.stdout

    def test_with_the_setting(self):
        size = "total=100 excl=10 shared=90 bootx=10"
        self.assertEqual(self.run_snaps(HT_TOP_ROW="1"), f"SNAP data ro=true {size}\nSNAP {TS} ro=false {size}\nSNAP ro ro=true {size}\n"
                         "ALL total=300 excl=30 shared=90\nBOOT total=5 excl=1 shared=4\nend\n")

    def test_without_it(self):
        self.assertEqual(self.run_snaps(), "SNAP ro unmounted\nend\n")


if __name__ == "__main__":
    unittest.main()
