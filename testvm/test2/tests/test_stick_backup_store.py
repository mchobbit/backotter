"""The one backup layout (docs/design/backup-store.md) as the stick writes and
reads it: bko-store, the helper bko-stick-backup, bko-stick-restore and
bko-rescue share (system.json, backups.txt, open question 46's tags, the
store reader and the disk scan); and bko-stick-backup's move of an old
stick's folder (backups/machines/ID to backotter/machines/ID), run as its own
block with fakes for rustic-bko and btrfs.

The move needs bash 4 and GNU's cp, find, mv and rm, so it is skipped on the
Mac; everything else runs anywhere with python3."""

import importlib.machinery
import importlib.util
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
BIN = TESTS.parent.parent.parent / "stick" / "layer" / "usr" / "local" / "bin"
STOREPY = BIN / "bko-store"
SCRIPT = BIN / "bko-stick-backup"
RESTORE = BIN / "bko-stick-restore"
LIB = BIN / "bko-stick-lib"
CONSOLE = BIN.parent.parent / "lib" / "backotter" / "console"

loader = importlib.machinery.SourceFileLoader("bko_store", str(STOREPY))
spec = importlib.util.spec_from_loader("bko_store", loader)
store = importlib.util.module_from_spec(spec)
loader.exec_module(store)

UUID = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90"


def sid(n):
    return ("%x" % n) * 64


def snap(n, when, tags=(), original=None, host="lovelace"):
    s = {"id": sid(n), "time": when, "tree": "t%d" % n, "paths": ["/"], "hostname": host,
         "tags": list(tags), "summary": {"total_bytes_processed": 1000 * n}}
    if original:
        s["original"] = original
    return s


def grouped(*snaps):
    return [{"group_key": {"hostname": "lovelace", "label": "", "paths": ["/"]}, "snapshots": list(snaps)}]


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-store-test-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def snaps(self, *s, name="snaps.json"):
        p = self.t / name
        p.write_text(json.dumps(grouped(*s)))
        return str(p)

    def cli(self, *args, env=None, check=True):
        r = subprocess.run([sys.executable, str(STOREPY), *map(str, args)], capture_output=True, text=True,
                           env=env, timeout=60)
        if check:
            self.assertEqual(r.returncode, 0, r.stderr)
        return r


class SystemJson(Base):
    def dump(self, **extra):
        d = {"format": "bko-holt", "schema": 1, "storage": {"disks": []},
             "keyboard": {"canonical": {"layout": "de", "variant": None}, "desktop": []},
             "time": {"zone": "Europe/Berlin"}}
        d.update(extra)
        p = self.t / "layout.json"
        p.write_text(json.dumps(d))
        return p

    def test_the_machine_is_named_by_a_uuid(self):
        self.assertEqual(store.system_id(UUID.upper()), UUID)
        self.assertEqual(store.system_id("root-" + UUID), UUID)
        other = store.system_id("q27-second")
        self.assertRegex(other, store.UUID_RE)
        self.assertEqual(other, store.system_id("q27-second"), "the same name, the same UUID")
        self.assertNotEqual(other, store.system_id("q27-third"))

    def test_system_json_carries_the_dump_and_its_sections(self):
        osr = self.t / "os-release"
        osr.write_text('PRETTY_NAME="Debian GNU/Linux 13 (trixie)"\nID=debian\nVERSION_ID="13"\n')
        out = self.t / "system.json"
        self.cli("system-json", "--dump", self.dump(), "--install-id", "root-" + UUID, "--out", out,
                 "--hostname", "lovelace", "--os-release", osr, "--repo-id", "a3f9" * 16, "--sequence", 3,
                 "--layouts-since", "2026-12-01T03:00:00+01:00", "--repo-url", "/mnt/x/repo")
        d = json.loads(out.read_text())
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o600)
        self.assertEqual((d["format"], d["schema"], d["sequence"]), ("backotter-system", 1, 3))
        self.assertEqual(d["machine"]["install_id"], UUID)
        self.assertEqual(d["machine"]["folder"], "root-" + UUID)
        self.assertEqual(d["machine"]["hostname"], "lovelace")
        self.assertEqual((d["os"]["id"], d["os"]["version_id"]), ("debian", "13"))
        self.assertEqual(d["backup"]["repository_id"], "a3f9" * 16)
        self.assertEqual(d["backup"]["credential"], {"kind": "prompt"})
        self.assertEqual(d["layout"]["format"], "bko-holt")
        self.assertEqual(d["keyboard"]["canonical"]["layout"], "de")
        self.assertIsNone(d["keyboard"]["at_setup"])
        self.assertEqual(d["time"], {"zone": "Europe/Berlin"})
        self.assertEqual(d["layouts_since"], "2026-12-01T02:00:00Z")
        # A new file only: never over one that is there.
        r = self.cli("system-json", "--dump", self.dump(), "--install-id", UUID, "--out", out, check=False)
        self.assertNotEqual(r.returncode, 0)

    def test_an_oversized_section_and_no_time_are_left_out(self):
        out = self.t / "s.json"
        self.cli("system-json", "--dump", self.dump(keyboard={"desktop": ["x" * 20000]}), "--install-id", UUID,
                 "--out", out)
        d = json.loads(out.read_text())
        self.assertNotIn("keyboard", d)
        self.assertIn("time", d)
        self.assertNotIn("layouts_since", d, "the writer leaves the key out until there is one")

    def test_warnings_refusals_first(self):
        p = self.dump(warnings=["a note", "no pools:\n\x1b[31m load refuses", "empty LV", "other disk", "new option",
                                "keep it (load looks there, or in its --luks-header-dir)"],
                      restore_refused=[{"text": "empty LV", "accept": "--accept-empty"},
                                       {"text": "no pools:\n\x1b[31m load refuses", "accept": None},
                                       {"text": "other disk", "accept": "--leave-out-disk"},
                                       {"text": "new option", "accept": "--accept-later"}])
        self.assertEqual(self.cli("warnings", p).stdout.splitlines(),
                         ["refused\tno pools: [31m load refuses", "refused\tnew option", "ask\tempty LV", "ask\tother disk",
                          "warning\ta note", "kept\tkeep it (load looks there, or in its --luks-header-dir)"])

    def test_warnings_none(self):
        # A dump from before restore_refused, with and without warnings.
        self.assertEqual(self.cli("warnings", self.dump()).stdout, "")
        self.assertEqual(self.cli("warnings", self.dump(warnings=["x"])).stdout, "warning\tx\n")

    def test_only_a_dump_is_taken(self):
        p = self.t / "x.json"
        p.write_text('{"format": "something"}')
        r = self.cli("system-json", "--dump", p, "--install-id", UUID, "--out", self.t / "o", check=False)
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't a bko-holt dump", r.stderr)

    def test_layout_of_takes_the_layout_back_out(self):
        out = self.t / "s.json"
        self.cli("system-json", "--dump", self.dump(), "--install-id", UUID, "--out", out)
        lay = self.t / "lay.json"
        self.cli("layout-of", out, lay)
        self.assertEqual(json.loads(lay.read_text())["format"], "bko-holt")
        self.assertEqual(stat.S_IMODE(lay.stat().st_mode), 0o600)

    @unittest.skipUnless(hasattr(os, "listxattr"), "needs Linux's xattr calls")
    def test_system_json_keeps_the_roots_own_metadata(self):
        """--root: the root a snapshot of / has no node for (stick-backup.md, B1),
        in the layout as snapshot_root, the shape bko-holt's load/rootmeta.rs reads."""
        root = self.t / "root"
        root.mkdir()
        (root / "etc").mkdir()
        os.chmod(root, 0o751)
        os.utime(root, ns=(1_600_000_000_123_456_789, 1_500_000_000_000_000_001))
        try:
            os.setxattr(root, "user.bko.test", b"\x00kept")
            xattr = True
        except OSError:
            xattr = False
        out = self.t / "s.json"
        self.cli("system-json", "--dump", self.dump(), "--install-id", UUID, "--out", out, "--root", root)
        r = json.loads(out.read_text())["layout"]["snapshot_root"]
        st = os.lstat(root)
        self.assertEqual((r["schema"], r["mode"], r["uid"], r["gid"]), (1, 0o751, st.st_uid, st.st_gid))
        self.assertEqual((r["atime_ns"], r["mtime_ns"]), (1_600_000_000_123_456_789, 1_500_000_000_000_000_001))
        self.assertEqual(r["ctime_ns"], st.st_ctime_ns)
        if xattr:
            self.assertIn({"name": "user.bko.test", "hex": "006b657074"}, r["xattrs"])
        self.assertTrue(r["flags"] is None or r["flags"] & ~store.INODE_FLAGS == 0)
        self.assertTrue(r["projid"] is None or isinstance(r["projid"], int))
        # Reading it moved nothing.
        self.assertEqual(os.lstat(root).st_atime_ns, 1_600_000_000_123_456_789)
        # The layout carries it out again (layout-of, as bko-stick-restore reads it).
        lay = self.t / "lay.json"
        self.cli("layout-of", out, lay)
        self.assertEqual(json.loads(lay.read_text())["snapshot_root"], r)
        # Without --root, none.
        out2 = self.t / "s2.json"
        self.cli("system-json", "--dump", self.dump(), "--install-id", UUID, "--out", out2)
        self.assertNotIn("snapshot_root", json.loads(out2.read_text())["layout"])
        # root-compare: the same; a mode, an mtime, an xattr that differ; none kept.
        r = self.cli("root-compare", lay, root)
        self.assertIn("is the backup's", r.stdout)
        os.chmod(root, 0o775)
        os.utime(root, ns=(1, 2))
        if xattr:
            os.setxattr(root, "user.bko.test", b"other")
            os.setxattr(root, "user.stale", b"x")
        r = self.cli("root-compare", lay, root, check=False)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("root: DIFFERS: mode: 0775, the backup's 0751", r.stdout)
        self.assertIn("root: DIFFERS: mtime_ns: 2, the backup's 1500000000000000001", r.stdout)
        self.assertNotIn("atime", r.stdout, "reads move the atime until load's boot stage puts it back")
        if xattr:
            self.assertIn("root: DIFFERS: xattr user.bko.test: 6f74686572, the backup's 006b657074", r.stdout)
            self.assertIn("root: DIFFERS: xattr user.stale: 78, the backup's none", r.stdout)
        plain = self.t / "plain.json"
        plain.write_text(json.dumps({"format": "bko-holt"}))
        self.assertEqual(self.cli("root-compare", plain, root, check=False).returncode, 3)
        # root-meta prints what --root keeps.
        self.assertEqual(json.loads(self.cli("root-meta", root).stdout)["mode"], 0o775)

    def test_raw_of_tells_raw_volumes_and_partitions(self):
        """B6: a stick backup keeps the system's own /.bko-holt exactly when load
        would restore it, when the layout has raw volumes (load/rawvol.rs)."""
        def raw(**storage):
            return self.cli("raw-of", self.dump(storage=storage)).stdout.strip()
        self.assertEqual(raw(disks=[]), "raw_volumes=no raw_partitions=no")
        self.assertEqual(raw(dm_devices=[{"name": "dm-3", "raw_volume": None}]), "raw_volumes=no raw_partitions=no")
        self.assertEqual(raw(dm_devices=[{"name": "dm-3", "raw_volume": {"image": "/.bko-holt/raw/vg/lv.img"}}]),
                         "raw_volumes=yes raw_partitions=no")
        self.assertEqual(raw(disks=[{"name": "vda", "partitions": [{"name": "vda4", "raw_partition": {"size_bytes": 1}}]}]),
                         "raw_volumes=no raw_partitions=yes")


class BkoHoltDir(unittest.TestCase):
    """B6, bko-stick-backup's block for an installed system's own /.bko-holt, run
    alone: kept (less what load never restores and the paths the snapshot adds
    its own at) exactly when the layout has raw volumes, else left out."""

    def run_block(self, src_entries, raw_volumes, stacked="no", link=None):
        t = Path(tempfile.mkdtemp(prefix="bko-holt-dir-"))
        self.addCleanup(shutil.rmtree, t, True)
        src = t / "src [x]"
        src.mkdir()
        for e in src_entries:
            p = src / e
            if e.endswith("/"):
                p.mkdir(parents=True, exist_ok=True)
            else:
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("x")
        if link is not None:
            (src / ".bko-holt" / "raw").symlink_to(link)
        dm = [{"name": "dm-1", "raw_volume": {"image": "/.bko-holt/raw/vg/lv.img"} if raw_volumes else None}]
        (t / "layout.json").write_text(json.dumps({"format": "bko-holt", "storage": {"dm_devices": dm}}))
        text = SCRIPT.read_text()
        m = re.search(r"^# /\.bko-holt is the backup tool's own name\..*?(?=^# The snapshot's paths are /)", text, re.M | re.S)
        self.assertTrue(m, "bko-stick-backup's /.bko-holt block moved")
        sh = ("set -u\nsay() { echo \"SAY $*\"; }\ntell() { say \"$@\"; }\ndie() { echo \"DIE $*\"; exit 1; }\n"
              "SRC=$1 WORK=$2 STOREPY=$3 STACKED=$4 LOG=/dev/null\nopts=()\n" + m.group(0)
              + "\nprintf 'OPT %s\\n' \"${opts[@]}\"\n")
        r = subprocess.run(["bash", "-c", sh, "bash", str(src), str(t), str(STOREPY), stacked],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        opts = [l[4:] for l in r.stdout.splitlines() if l.startswith("OPT ")]
        return opts, r.stdout, src

    def test_left_out_without_raw_volumes(self):
        opts, out, src = self.run_block([".bko-holt/raw/", ".bko-holt/notes"], raw_volumes=False)
        self.assertEqual(opts, ["--glob", "!%s/.bko-holt" % str(src).replace("[", "\\[").replace("]", "\\]")])
        self.assertIn("left out, as bko-holt load leaves it out of a layout without raw volumes", out)

    def test_kept_with_raw_volumes_less_what_load_never_restores(self):
        opts, out, src = self.run_block([".bko-holt/raw/vg/", ".bko-holt/notes", ".bko-holt/system.json"], raw_volumes=True)
        g = "!%s/.bko-holt" % str(src).replace("[", "\\[").replace("]", "\\]")
        globs = [o for o in opts if o != "--glob"]
        self.assertEqual(globs, [g + "/system.json", g + "/luks-headers", g + "/raw/*"])
        self.assertNotIn(g, globs, "the folder itself is kept")
        self.assertIn("kept, as bko-holt load keeps it then", out)
        # Stacked: this run adds its own source-open.json there too.
        opts, out, src = self.run_block([".bko-holt/source-open.json"], raw_volumes=True, stacked="yes")
        g = "!%s/.bko-holt" % str(src).replace("[", "\\[").replace("]", "\\]")
        self.assertIn(g + "/source-open.json", opts)
        self.assertIn("WARNING: the installed system's own /.bko-holt/source-open.json is left out", out)

    def test_a_raw_that_isnt_a_directory_is_left_out(self):
        # It would take the images' place when their snapshots are merged in.
        for target in (None, ".", "nowhere"):
            opts, out, src = self.run_block([".bko-holt/raw"] if target is None else [".bko-holt/notes"], raw_volumes=True,
                                            link=target)
            g = "!%s/.bko-holt/raw" % str(src).replace("[", "\\[").replace("]", "\\]")
            self.assertIn(g, opts, target)
            self.assertIn("WARNING: the installed system's own /.bko-holt/raw isn't a directory", out)

    def test_a_bko_holt_that_isnt_a_directory_is_left_out(self):
        opts, out, src = self.run_block([".bko-holt"], raw_volumes=True)
        self.assertEqual(opts[-1], "!%s/.bko-holt" % str(src).replace("[", "\\[").replace("]", "\\]"))
        self.assertIn("(it isn't a directory)", out)


class Snapshots(Base):
    def test_backups_txt_is_one_line_per_snapshot_oldest_first(self):
        p = self.snaps(snap(2, "2026-12-07T16:38:12.5+00:00", ["bko-unchecked", "excluded:/home"]),
                       snap(1, "2026-12-06T10:00:00Z"))
        out = self.t / "backups.txt"
        self.cli("backups-txt", p, out, "--hostname", "thinkpad")
        rows = [l for l in out.read_text().splitlines() if not l.startswith("#")]
        self.assertEqual(rows, ["bko2612061000  checked  thinkpad  " + sid(1)[:8],
                                "bko2612071638  unchecked  thinkpad  " + sid(2)[:8] + "  excluded:/home"])

    def test_backups_txt_says_partial_and_degraded(self):
        # Audit 2026-12-23 F14: a partial or degraded backup is checked, never
        # shown as a whole one.
        p = self.snaps(snap(1, "2026-12-05T10:00:00Z", ["degraded:md0"]),
                       snap(2, "2026-12-06T10:00:00Z", ["partial:12", "excluded:/srv", "bko-holt"]),
                       snap(3, "2026-12-07T10:00:00Z"))
        out = self.t / "backups.txt"
        self.cli("backups-txt", p, out, "--hostname", "thinkpad")
        text = out.read_text()
        rows = [l for l in text.splitlines() if not l.startswith("#")]
        self.assertEqual(rows, ["bko2612051000  checked  thinkpad  " + sid(1)[:8] + "  degraded:md0",
                                "bko2612061000  checked  thinkpad  " + sid(2)[:8] + "  partial:12  excluded:/srv",
                                "bko2612071000  checked  thinkpad  " + sid(3)[:8]])
        self.assertIn("# partial:N: N paths couldn't be read whole", text)

    def test_backups_txt_says_what_a_restore_will_do(self):
        # The tags of a run that ended PARTIAL for its layout, or for a raw
        # volume left out (stick-backup.md): beside "checked", each explained.
        p = self.snaps(snap(1, "2026-12-05T10:00:00Z", ["restore-refused"]),
                       snap(2, "2026-12-06T10:00:00Z", ["excluded:pve/vm-100-disk-0", "restore-asks"]),
                       snap(3, "2026-12-07T10:00:00Z", ["bko-holt", "x-excluded:y"]))
        out = self.t / "backups.txt"
        self.cli("backups-txt", p, out, "--hostname", "thinkpad")
        text = out.read_text()
        rows = [l for l in text.splitlines() if not l.startswith("#")]
        self.assertEqual(rows, ["bko2612051000  checked  thinkpad  " + sid(1)[:8] + "  restore-refused",
                                "bko2612061000  checked  thinkpad  " + sid(2)[:8] + "  excluded:pve/vm-100-disk-0  restore-asks",
                                "bko2612071000  checked  thinkpad  " + sid(3)[:8]])
        head = " ".join(l[2:] for l in text.splitlines() if l.startswith("# "))
        for want in ("excluded:NAME: what is in the folder, volume, ZFS dataset, btrfs subvolume, boot environment or disk NAME isn't in the backup",
                     "unlisted:volumes, unlisted:boot-environments: they couldn't be listed",
                     "restore-refused: a restore will refuse the backup as it is",
                     "restore-asks: a restore will need a decision"):
            self.assertIn(want, head)

    def test_backups_txt_says_a_partition_left_empty(self):
        # bko-stick-backup --leave-empty's left-empty:NAME (audit 2026-12-23
        # review): said as excluded: is, and no less checked.
        p = self.snaps(snap(1, "2026-12-05T10:00:00Z", ["left-empty:sda3", "excluded:/srv"]))
        out = self.t / "backups.txt"
        self.cli("backups-txt", p, out, "--hostname", "thinkpad")
        text = out.read_text()
        rows = [l for l in text.splitlines() if not l.startswith("#")]
        self.assertEqual(rows, ["bko2612051000  checked  thinkpad  " + sid(1)[:8] + "  left-empty:sda3  excluded:/srv"])
        self.assertIn("left-empty:NAME: the\n# partition NAME was left empty (a restore makes it again, empty).", text)
        self.assertFalse(store.not_whole("left-empty:sda3"))

    def test_q46_tags_every_snapshot_newer_than_the_checked_one(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00Z"), snap(2, "2026-12-02T00:00:00Z"),
                       snap(3, "2026-12-03T00:00:00Z"), snap(4, "2026-12-04T00:00:00Z", ["bko-unchecked"]))
        readme = self.t / "README.txt"
        readme.write_text("Machine:     lovelace, Debian 13\nChecked snapshot: %s\n" % sid(2))
        ids, why = store.q46(str(readme), p)
        self.assertEqual(ids, [sid(3)], "the newer one, not the one already tagged")
        self.assertIn("newer than", why)

    def test_q46_with_no_readme_tags_every_snapshot(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00Z"), snap(2, "2026-12-02T00:00:00Z"))
        ids, why = store.q46(str(self.t / "none.txt"), p)
        self.assertEqual(ids, [sid(1), sid(2)])
        self.assertIn("no README.txt", why)

    def test_q46_with_no_usable_id_tags_the_newest_only(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00Z"), snap(2, "2026-12-02T00:00:00Z"))
        readme = self.t / "README.txt"
        readme.write_text("Machine:     lovelace, Debian 13\n")
        self.assertEqual(store.q46(str(readme), p)[0], [sid(2)])
        readme.write_text("Checked snapshot: %s\n" % sid(9))
        ids, why = store.q46(str(readme), p)
        self.assertEqual(ids, [sid(2)])
        self.assertIn("isn't in the repository", why)

    def test_q46_on_the_command_line(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00Z"), snap(2, "2026-12-02T00:00:00Z"))
        readme = self.t / "README.txt"
        readme.write_text("Checked snapshot: %s\n" % sid(1))
        r = self.cli("q46", readme, p)
        self.assertEqual(r.stdout.split(), [sid(2)])
        self.assertIn("newer than", r.stderr)

    def test_a_retagged_snapshot_is_found_by_its_original(self):
        p = self.snaps(snap(5, "2026-12-01T00:00:00Z", original=sid(1)))
        self.assertEqual(self.cli("renamed", p, sid(1)).stdout.strip(), sid(5))
        self.assertEqual(self.cli("renamed", p, sid(5)).stdout.strip(), sid(5))
        self.assertEqual(self.cli("renamed", p, sid(7), check=False).returncode, 1)

    def test_checked_is_the_newest_with_no_tag(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00Z"), snap(2, "2026-12-02T00:00:00Z", ["bko-unchecked"]))
        self.assertEqual(self.cli("checked", p).stdout.strip(), sid(1))
        p = self.snaps(snap(2, "2026-12-02T00:00:00Z", ["bko-unchecked"]), name="u.json")
        self.assertEqual(self.cli("checked", p, check=False).returncode, 1)

    def test_layouts_since(self):
        p = self.snaps(snap(1, "2026-12-01T00:00:00.9Z"))
        sysj = self.t / "s.json"
        sysj.write_text(json.dumps({"format": "backotter-system", "layouts_since": "2026-11-01T00:00:00Z"}))
        self.assertEqual(self.cli("layouts-since", p, sysj, sid(1)).stdout.strip(), "2026-11-01T00:00:00Z")
        sysj.write_text(json.dumps({"format": "backotter-system"}))
        self.assertEqual(self.cli("layouts-since", p, sysj, sid(1)).stdout.strip(), "2026-12-01T00:00:00Z",
                         "the first snapshot that held one: its time, whole seconds rounded down")
        self.assertEqual(self.cli("layouts-since", p, "-", "none").stdout.strip(), "")
        # bko-backup's, made while a backup that may say the time couldn't be
        # read: it isn't the first, and the next backup says the same.
        sysj.write_text(json.dumps({"format": "backotter-system", "layouts_since_unread": True}))
        self.assertEqual(self.cli("layouts-since", p, sysj, sid(1)).stdout.strip(), "unread")
        dump, out = self.t / "dump.json", self.t / "out.json"
        dump.write_text(json.dumps({"format": "bko-holt", "schema": 1}))
        self.cli("system-json", "--dump", dump, "--install-id", UUID, "--out", out, "--layouts-since", "unread")
        d = json.loads(out.read_text())
        self.assertIs(d["layouts_since_unread"], True)
        self.assertNotIn("layouts_since", d)


class Store(Base):
    def make_store(self, top):
        b = top / "backotter"
        b.mkdir(parents=True)
        self.cli("store-init", b)
        m = b / "machines" / UUID
        (m / "repo").mkdir(parents=True)
        (m / "repo" / "config").write_text("x")
        (m / "README.txt").write_text("Machine:     lovelace, Debian GNU/Linux 13 (trixie)\n")
        p = self.snaps(snap(1, "2026-12-06T10:00:00Z"), snap(2, "2026-12-07T16:38:00Z", ["bko-unchecked"]))
        self.cli("backups-txt", p, m / "backups.txt", "--hostname", "lovelace")
        # A machine whose first run failed: a repository, no README.txt.
        n = b / "machines" / "q27-second"
        (n / "repo").mkdir(parents=True)
        (n / "repo" / "config").write_text("x")
        # Not machines: no repository, or a move half-done.
        (b / "machines" / "empty").mkdir()
        (b / "machines" / (".%s.moving" % UUID) / "repo").mkdir(parents=True)
        (b / "machines" / (".%s.moving" % UUID) / "repo" / "config").write_text("x")

    def make_old(self, top):
        (top / "backotter-backup.json").write_text('{"format": "backotter-stick-backup"}')
        m = top / "backups" / "machines" / ("root-" + UUID)
        (m / "repo" / "snapshots").mkdir(parents=True)
        (m / "repo" / "config").write_text("x")
        for n in (1, 2, 3):
            (m / "repo" / "snapshots" / sid(n)).write_text("")
        (m / "README.txt").write_text("Machine:     babbage, Fedora 45\nLast backup: 20261205-101112 (UTC)\n")

    def test_store_init_writes_its_files_once(self):
        b = self.t / "backotter"
        b.mkdir()
        self.cli("store-init", b)
        d = json.loads((b / "store.json").read_text())
        self.assertEqual((d["format"], d["schema"]), ("backotter-store", 1))
        self.assertIn("machines/", (b / "README.txt").read_text())
        (b / "README.txt").write_text("mine")
        self.cli("store-init", b)
        self.assertEqual((b / "README.txt").read_text(), "mine", "never rewritten")
        self.assertTrue((b / "machines").is_dir())

    def test_the_reader_lists_both_layouts(self):
        self.make_store(self.t)
        self.make_old(self.t)
        st, ms = store.store_machines(str(self.t))
        self.assertEqual(st["format"], "backotter-store")
        by = {m["id"]: m for m in ms}
        self.assertEqual(sorted(by), sorted([UUID, "q27-second", "root-" + UUID]))
        m = by[UUID]
        self.assertEqual((m["layout"], m["hostname"], m["os"], m["finished"]),
                         ("store", "lovelace", "Debian GNU/Linux 13 (trixie)", True))
        self.assertEqual((m["backups"], m["checked"], m["newest"], m["newest_checked"]),
                         (2, 1, "2026-12-07T16:38:00Z", "2026-12-06T10:00:00Z"))
        self.assertFalse(by["q27-second"]["finished"])
        o = by["root-" + UUID]
        self.assertEqual((o["layout"], o["hostname"], o["backups"], o["newest"]),
                         ("old-stick", "babbage", 3, "2026-12-05T10:11:12Z"))

    def test_a_partial_or_degraded_backup_isnt_counted_plainly_checked(self):
        self.make_store(self.t)
        m = self.t / "backotter" / "machines" / UUID
        p = self.snaps(snap(1, "2026-12-05T10:00:00Z"),
                       snap(2, "2026-12-06T10:00:00Z", ["partial:3"]),
                       snap(3, "2026-12-07T10:00:00Z", ["degraded:rpool"]),
                       snap(4, "2026-12-08T10:00:00Z", ["bko-unchecked", "partial:1"]), name="p.json")
        self.cli("backups-txt", p, m / "backups.txt", "--hostname", "lovelace")
        i = json.loads(self.cli("machine-info", m).stdout)
        self.assertEqual((i["backups"], i["checked"], i["newest_checked"]), (4, 1, "2026-12-05T10:00:00Z"),
                         "only the whole one is plainly checked")
        self.assertEqual((i["checked_partial"], i["newest_checked_partial"]), (2, "2026-12-07T10:00:00Z"))
        self.assertEqual(i["newest"], "2026-12-08T10:00:00Z")

    def test_a_backup_whose_run_ended_partial_isnt_counted_plainly_checked(self):
        # Every tag of such a run (stick-backup.md); a folder left out by
        # choice ends PASS, so its backup is plainly checked.
        self.make_store(self.t)
        m = self.t / "backotter" / "machines" / UUID
        for n, tag in enumerate(("restore-refused", "restore-asks", "excluded:pve/vm-100-disk-0", "excluded:/dev/vdb1", "unlisted:volumes", "partial:3")):
            p = self.snaps(snap(1, "2026-12-05T10:00:00Z", ["excluded:/home"]),
                           snap(2, "2026-12-07T10:00:00Z", [tag]), name="p%d.json" % n)
            self.cli("backups-txt", p, m / "backups.txt", "--hostname", "lovelace")
            i = json.loads(self.cli("machine-info", m).stdout)
            self.assertEqual((i["backups"], i["checked"], i["newest_checked"]), (2, 1, "2026-12-05T10:00:00Z"), tag)
            self.assertEqual((i["checked_partial"], i["newest_checked_partial"]), (1, "2026-12-07T10:00:00Z"), tag)

    def test_a_backup_that_left_a_partition_empty_is_checked(self):
        self.make_store(self.t)
        m = self.t / "backotter" / "machines" / UUID
        p = self.snaps(snap(1, "2026-12-05T10:00:00Z", ["left-empty:nvme0n1p5"]), name="p.json")
        self.cli("backups-txt", p, m / "backups.txt", "--hostname", "lovelace")
        i = json.loads(self.cli("machine-info", m).stdout)
        self.assertEqual((i["backups"], i["checked"], i["checked_partial"]), (1, 1, 0))

    def test_an_old_folder_says_what_bko_rescue_reads_it_by(self):
        # backup-store.md's open question 2: bko-rescue reads the old
        # layout read-only, as bko-stick-restore does.
        self.make_old(self.t)
        m = self.t / "backups" / "machines" / ("root-" + UUID)
        (m / "layouts").mkdir()
        for n in ("20261205-101112.json", "20261201-090000.json", "notes.txt", "2026120-1.json"):
            (m / "layouts" / n).write_text("{}")
        os.symlink("/etc/hostname", str(m / "layouts" / "20261206-000000.json"))
        (m / "layout.json").write_text("{}")
        o = store.store_machines(str(self.t))[1][0]
        self.assertEqual([x["stamp"] for x in o["layouts"]], ["20261201-090000", "20261205-101112"],
                         "oldest first; other names and a symlink left out")
        self.assertEqual(o["layouts"][0]["path"], str(m / "layouts" / "20261201-090000.json"))
        self.assertEqual(o["layout_json"], str(m / "layout.json"))
        self.assertIsNone(o["checked_snapshot"])
        (m / "README.txt").write_text("Machine:     babbage, Fedora 45\nChecked snapshot: %s\n" % sid(2))
        (m / "layout.json").unlink()
        os.symlink("/etc/hostname", str(m / "layout.json"))
        o = store.store_machines(str(self.t))[1][0]
        self.assertEqual((o["checked_snapshot"], o["layout_json"]), (sid(2), None))

    def test_a_moved_folder_keeps_saying_its_old_layouts(self):
        # A folder bko-stick-backup moved to the one layout keeps its old
        # snapshots (of /mnt/bko-src) and their layouts: bko-rescue reads
        # them for any snapshot not of /, as bko-stick-restore does.
        self.make_store(self.t)
        m = self.t / "backotter" / "machines" / UUID
        (m / "layouts").mkdir()
        (m / "layouts" / "20261201-090000.json").write_text("{}")
        (m / "layout.json").write_text("{}")
        by = {x["id"]: x for x in store.store_machines(str(self.t))[1]}
        o = by[UUID]
        self.assertEqual((o["layout"], [x["stamp"] for x in o["layouts"]], o["layout_json"]),
                         ("store", ["20261201-090000"], str(m / "layout.json")))
        self.assertNotIn("checked_snapshot", o, "backups.txt says which are checked")
        self.assertEqual((by["q27-second"]["layouts"], by["q27-second"]["layout_json"]), ([], None))

    def test_no_store(self):
        self.assertEqual(store.store_machines(str(self.t)), (None, []))

    def fake_tools(self, mounted):
        b = self.t / "bin"
        b.mkdir()
        disk = {"name": "/dev/sdb", "kname": "/dev/sdb", "type": "disk", "fstype": None, "label": None,
                "size": 4000787030016, "model": "WD Elements 25A3", "serial": "WX12", "tran": "usb",
                "mountpoints": [None], "children": [
                    {"name": "/dev/sdb1", "kname": "/dev/sdb1", "type": "part", "fstype": "ext4", "label": "data",
                     "size": 1, "model": None, "serial": None, "tran": None, "mountpoints": [mounted]},
                    {"name": "/dev/sdb2", "kname": "/dev/sdb2", "type": "part", "fstype": "xfs", "label": None,
                     "size": 1, "model": None, "serial": None, "tran": None, "mountpoints": [None]},
                    {"name": "/dev/sdb3", "kname": "/dev/sdb3", "type": "part", "fstype": "swap", "label": None,
                     "size": 1, "model": None, "serial": None, "tran": None, "mountpoints": [None]},
                ]}
        loop = {"name": "/dev/loop0", "kname": "/dev/loop0", "type": "loop", "fstype": "squashfs",
                "mountpoints": ["/rofs"]}
        (self.t / "lsblk.json").write_text(json.dumps({"blockdevices": [disk, loop]}))
        exe(b / "lsblk", "#!/bin/sh\ncat %s/lsblk.json\n" % self.t)
        # mount: logs, and "mounts" sdb2 by putting a store where it is asked to.
        exe(b / "mount", """#!/bin/sh
echo "mount $*" >>%(t)s/calls
for a; do last=$a; done
mkdir -p "$last/backotter/machines/%(u)s/repo" && echo '{"format": "backotter-store", "schema": 1}' >"$last/backotter/store.json" &&
echo x >"$last/backotter/machines/%(u)s/repo/config"
""" % {"t": self.t, "u": UUID})
        exe(b / "umount", "#!/bin/sh\necho \"umount $*\" >>%s/calls\n" % self.t)
        # blkid: a btrfs device's own UUID from t/subs.json, else nothing
        # (never the host's real blkid on a made-up device).
        exe(b / "blkid", """#!/usr/bin/env python3
import json, sys
try:
    subs = json.load(open("%s/subs.json"))
except OSError:
    sys.exit(2)
v = subs.get(sys.argv[-1])
print(v) if v else sys.exit(2)
""" % self.t)
        return {"PATH": "%s:/usr/bin:/bin" % b, "LC_ALL": "C"}

    def test_scan_reads_mounted_filesystems_and_mounts_the_rest_read_only(self):
        mnt = self.t / "already"
        self.make_store(mnt)
        env = self.fake_tools(str(mnt))
        r = self.cli("scan", "--json", "--base", self.t / "base", env=env)
        d = json.loads(r.stdout)
        self.assertEqual((d["format"], d["schema"]), ("bko-store-scan", 1))
        devs = {s["device"]: s for s in d["stores"]}
        self.assertEqual(sorted(devs), ["/dev/sdb1", "/dev/sdb2"])
        self.assertFalse(devs["/dev/sdb1"]["mounted_here"])
        self.assertEqual(devs["/dev/sdb1"]["top"], str(mnt))
        self.assertEqual(devs["/dev/sdb1"]["disk"]["model"], "WD Elements 25A3")
        self.assertTrue(devs["/dev/sdb2"]["mounted_here"])
        calls = (self.t / "calls").read_text().splitlines()
        self.assertEqual(calls, ["mount -t xfs -o ro,norecovery,loop,nodev,nosuid,noexec /dev/sdb2 %s/base/sdb2" % self.t],
                         "only sdb2, read-only with no log replayed; never swap or the squashfs")
        r = self.cli("scan", "--json", "--no-mount", "--base", self.t / "b2", env=env)
        self.assertEqual([s["device"] for s in json.loads(r.stdout)["stores"]], ["/dev/sdb1"])

    def test_nothing_is_written_through_a_mount_of_the_scan(self):
        # ro,noload alone doesn't keep ext4 from its orphan cleanup (audit 2026-12-22): an ext, XFS or
        # F2FS is mounted through a read-only loop device; a btrfs, whose fsid a loop device would show
        # a second time, and the ones without a journal are not.
        self.assertEqual({fs for fs, o in store.RO_OPTS.items() if "loop" in o.split(",")},
                         {"ext2", "ext3", "ext4", "xfs", "f2fs"})
        self.assertTrue(all(o.split(",")[0] == "ro" for o in store.RO_OPTS.values()))

    def test_the_mount_of_an_earlier_scan_is_found_at_its_loop_device(self):
        env = self.fake_tools(None)
        self.cli("scan", "--json", "--base", self.t / "base", env=env)
        nodes = json.loads((self.t / "lsblk.json").read_text())["blockdevices"]
        for n, back, offset in (("loop1", "/dev/sdb2", "0"), ("loop2", "/dev/sdb1", "1048576"), ("loop0", "/x.squashfs", "0")):
            d = self.t / "sys" / n / "loop"
            d.mkdir(parents=True)
            (d / "backing_file").write_text(back + "\n")
            (d / "offset").write_text(offset + "\n")
        at = str(self.t / "base" / "sdb2")
        nodes += [{"name": "/dev/loop1", "kname": "/dev/loop1", "type": "loop", "fstype": "xfs", "mountpoints": [at]},
                  {"name": "/dev/loop2", "kname": "/dev/loop2", "type": "loop", "fstype": "ext4", "mountpoints": ["/part"]}]
        old = store.lsblk, store.SYS_BLOCK
        store.lsblk, store.SYS_BLOCK = (lambda: nodes), str(self.t / "sys")
        try:
            found = store.scan(str(self.t / "base"), do_mount=False)
        finally:
            store.lsblk, store.SYS_BLOCK = old
        self.assertEqual([(s["device"], s["top"]) for s in found["stores"]], [("/dev/sdb2", at)])

    def test_another_consoles_mounts_are_not_read_but_mounted_again(self):
        # tty1's and the serial console's bko-rescue each scan into a folder of their own
        # (rescue-tui.md, "What RT13 built"): one's release must not take what the other reads.
        env = self.fake_tools("/run/bko-store/ttyS0/sdb1")
        d = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        devs = {s["device"]: s for s in d["stores"]}
        self.assertEqual((devs["/dev/sdb1"]["top"], devs["/dev/sdb1"]["mounted_here"]), (str(self.t / "base" / "sdb1"), True))
        calls = (self.t / "calls").read_text().splitlines()
        self.assertEqual([c.split()[-1] for c in calls], [str(self.t / "base" / "sdb1"), str(self.t / "base" / "sdb2")])
        f = store.foreign
        self.assertTrue(f("/run/bko-store/sdb1", "/run/bko-store/tty1"))
        self.assertTrue(f("/run/bko-store/ttyS0/sdb1", "/run/bko-store/tty1"))
        self.assertFalse(f("/run/bko-store/tty1/sdb1", "/run/bko-store/tty1"))
        self.assertFalse(f("/run/bko-store/sdb1", "/run/bko-store"), "the one folder of an older bko-rescue: its own")
        self.assertTrue(f("/run/bko-store/tty1/sdb1", "/run/bko-store"))
        self.assertFalse(f("/media/usb", "/run/bko-store/tty1"), "the person's own mounts are read as before")
        self.assertFalse(f("/run/bko-storex/a", "/run/bko-store/tty1"))

    def test_scan_unmounts_what_holds_no_store(self):
        env = self.fake_tools(None)
        exe(self.t / "bin" / "mount", "#!/bin/sh\necho \"mount $*\" >>%s/calls\n" % self.t)
        d = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        self.assertEqual(d["stores"], [])
        calls = (self.t / "calls").read_text().splitlines()
        self.assertEqual([c.split()[0] for c in calls], ["mount", "umount", "mount", "umount"])

    def test_a_damaged_date_costs_its_line_not_the_scan(self):
        mnt = self.t / "already"
        self.make_store(mnt)
        self.make_old(mnt)
        txt = mnt / "backotter" / "machines" / UUID / "backups.txt"
        good = txt.read_text()
        rows = [l for l in good.splitlines() if l.startswith("bko")]
        # The 99th month, the 31st of April and the 25th hour, last and first.
        bad = [rows[-1].replace(rows[-1].split()[0], "bko" + x) for x in ("2699999999", "2604311200", "2612072500")]
        readme = mnt / "backups" / "machines" / ("root-" + UUID) / "README.txt"
        readme.write_text(readme.read_text().replace("20261205-101112", "20269905-101112"))
        env = self.fake_tools(str(mnt))

        def scanned():
            r = self.cli("scan", "--json", "--no-mount", "--base", self.t / "base", env=env)
            d = json.loads(r.stdout)
            self.assertEqual(([s["device"] for s in d["stores"]], d["skipped"]), (["/dev/sdb1"], []))
            return {m["id"]: m for m in d["stores"][0]["machines"]}
        for text in (good + "\n".join(bad) + "\n", "\n".join(bad) + "\n" + good):
            txt.write_text(text)
            m = scanned()
            self.assertEqual([m[UUID][k] for k in ("backups", "checked", "newest", "newest_checked", "hostname")],
                             [2, 1, "2026-12-07T16:38:00Z", "2026-12-06T10:00:00Z", "lovelace"])
            self.assertEqual((m["root-" + UUID]["backups"], m["root-" + UUID]["newest"]), (3, None))
        txt.write_text("\n".join(bad) + "\n")
        m = scanned()[UUID]
        self.assertEqual((m["backups"], m["newest"], m["newest_checked"]), (0, None, None))

    def test_a_filesystem_that_makes_no_sense_is_named_and_the_others_read(self):
        mnt = self.t / "already"
        self.make_store(mnt)
        # (The JSON reader's own answer to brackets without end: RecursionError.)
        deep = self.t / "deep"
        (deep / "backotter").mkdir(parents=True)
        (deep / "backotter" / "store.json").write_text("[" * 200000)
        nodes = [{"name": "/dev/sd%s1" % x, "type": "part", "fstype": "ext4", "mountpoints": [str(top)]}
                 for x, top in (("a", self.t / "odd"), ("b", deep), ("c", mnt))]
        real = store.store_machines

        def machines(top):
            if top.endswith("odd"):
                raise ValueError("no sense")
            return real(top)
        old = store.lsblk, store.store_machines
        store.lsblk, store.store_machines = (lambda: nodes), machines
        try:
            d = store.scan(str(self.t / "base"), False)
        finally:
            store.lsblk, store.store_machines = old
        self.assertEqual([s["device"] for s in d["stores"]], ["/dev/sdc1"])
        self.assertEqual([k["device"] for k in d["skipped"]], ["/dev/sda1", "/dev/sdb1"])
        self.assertEqual(d["skipped"][0]["why"], "no sense")

    def test_a_btrfs_on_two_devices_is_listed_once(self):
        mnt = self.t / "already"
        self.make_store(mnt)
        env = self.fake_tools(None)
        d = json.loads((self.t / "lsblk.json").read_text())
        parts = d["blockdevices"][0]["children"]
        member = {"name": "/dev/sdc1", "kname": "/dev/sdc1", "type": "part", "fstype": "btrfs", "label": "pool",
                  "uuid": "1111-2222", "size": 1, "model": None, "serial": None, "tran": None, "mountpoints": [None]}
        parts[:] = [dict(member), dict(member, name="/dev/sdc2", kname="/dev/sdc2", mountpoints=[str(mnt)])]
        (self.t / "lsblk.json").write_text(json.dumps(d))
        out = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        self.assertEqual([(s["device"], s["top"], s["mounted_here"]) for s in out["stores"]],
                         [("/dev/sdc1", str(mnt), False)], "once, at the member's mount; nothing mounted again")
        self.assertFalse((self.t / "calls").exists())

    def test_each_store_names_its_uuid_and_whether_it_is_read_only(self):
        # bko-rescue finds a machine's backup drive by its filesystem's UUID
        # (bko-backup.md, "Targets and repository layout"), and says the drive
        # is read without being changed only when its mount is read-only.
        mnt = self.t / "already"
        self.make_store(mnt)
        env = self.fake_tools(str(mnt))
        d = json.loads((self.t / "lsblk.json").read_text())
        parts = d["blockdevices"][0]["children"]
        parts[0]["uuid"], parts[1]["uuid"] = "1b2c3d4e-0000-4000-8000-000000000001", "5e6f-7a8b"
        (self.t / "lsblk.json").write_text(json.dumps(d))
        out = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        devs = {s["device"]: s for s in out["stores"]}
        self.assertEqual((devs["/dev/sdb1"]["uuid"], devs["/dev/sdb2"]["uuid"]), ("1b2c3d4e-0000-4000-8000-000000000001", "5e6f-7a8b"))
        self.assertIs(devs["/dev/sdb2"]["read_only"], True, "the scan's own mount")
        self.assertIsNone(devs["/dev/sdb1"]["read_only"], "a mount mountinfo doesn't list: can't be told")
        # A mount failed: skipped, with its UUID.
        exe(self.t / "bin" / "mount", "#!/bin/sh\necho 'mount: wrong fs type' >&2; exit 32\n")
        out = json.loads(self.cli("scan", "--json", "--base", self.t / "b2", env=env).stdout)
        self.assertEqual([(k["device"], k["uuid"]) for k in out["skipped"]], [("/dev/sdb2", "5e6f-7a8b")])

    def test_a_mounts_read_only_from_mountinfo(self):
        old = store.mountinfo
        try:
            store.mountinfo = lambda: [("/media/a", ["rw", "relatime"], ["rw"]), ("/media/b", ["ro"], ["rw"]),
                                       ("/media/c", ["rw"], ["ro", "norecovery"]), ("/media/a", ["ro"], ["ro"]),
                                       ("/media/d", ["rw"], ["rw"])]
            self.assertEqual([store.mount_ro(m) for m in ("/media/a", "/media/b", "/media/c", "/media/d", "/x")],
                             [True, True, True, False, None], "the last mount there; its own options or its filesystem's")
        finally:
            store.mountinfo = old
        if os.path.exists("/proc/self/mountinfo"):
            self.assertIn("/", [m[0] for m in store.mountinfo()])

    def test_a_btrfs_copy_is_skipped_as_one_not_taken_for_a_member(self):
        # A dd clone of a btrfs device has its UUID and its device UUID too;
        # another member of one filesystem has a device UUID of its own.
        mnt = self.t / "already"
        self.make_store(mnt)
        env = self.fake_tools(None)
        d = json.loads((self.t / "lsblk.json").read_text())
        parts = d["blockdevices"][0]["children"]
        one = {"name": "/dev/sdc1", "kname": "/dev/sdc1", "type": "part", "fstype": "btrfs", "label": "pool",
               "uuid": "1111-2222", "size": 1, "model": None, "serial": None, "tran": None, "mountpoints": [str(mnt)]}
        parts[:] = [dict(one), dict(one, name="/dev/sdd1", kname="/dev/sdd1", mountpoints=[None])]
        (self.t / "lsblk.json").write_text(json.dumps(d))
        (self.t / "subs.json").write_text(json.dumps({"/dev/sdc1": "aaaa", "/dev/sdd1": "aaaa"}))
        out = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        self.assertEqual([(s["device"], s["uuid"]) for s in out["stores"]], [("/dev/sdc1", "1111-2222")])
        self.assertEqual([(k["device"], k["uuid"], k["copy_of"]) for k in out["skipped"]], [("/dev/sdd1", "1111-2222", "/dev/sdc1")])
        (self.t / "subs.json").write_text(json.dumps({"/dev/sdc1": "aaaa", "/dev/sdd1": "bbbb"}))
        out = json.loads(self.cli("scan", "--json", "--base", self.t / "base", env=env).stdout)
        self.assertEqual(([s["device"] for s in out["stores"]], out["skipped"]), (["/dev/sdc1"], []), "two members: one filesystem")
        # udev's record says it first.
        udev = self.t / "udev"
        udev.mkdir()
        (udev / "b8:33").write_text("E:ID_FS_UUID_SUB=cccc\nE:ID_FS_TYPE=btrfs\n")
        old = store.UDEV_DATA
        try:
            store.UDEV_DATA = str(udev)
            self.assertEqual(store.uuid_sub({"name": "/dev/sdc1", "maj:min": "8:33"}), "cccc")
        finally:
            store.UDEV_DATA = old

    def test_a_seed_device_is_listed_with_the_btrfs_built_on_it(self):
        # `btrfstune -S 1 A`, then `btrfs device add B` on its mount, makes a
        # btrfs with a UUID of its own on both, which has the newer files.
        # The kernel mounts one of the two at a time, so this mount does too.
        b = self.t / "bin"
        self.fake_tools(None)
        exe(b / "mount", """#!/usr/bin/env python3
import json, os, sys
t = "%(t)s"
dev, mnt = sys.argv[-2:]
fss = json.load(open(t + "/fss.json"))
fs = fss[os.path.basename(dev)]
at = json.load(open(t + "/at.json"))
used = [u for d in at.values() for u in fss[d]["on"]]
if set(used) & set(fs["on"]):
    sys.exit("mount: %%s already mounted or mount point busy." %% dev)
if fs.get("broken"):
    sys.exit("mount: wrong fs type, bad option, bad superblock on %%s" %% dev)
at[mnt] = os.path.basename(dev)
json.dump(at, open(t + "/at.json", "w"))
for i, u in enumerate(fs["on"], 1):
    d = "%%s/sysfs/%%s" %% (t, fs["on"][-1])
    os.makedirs("%%s/devinfo/%%d" %% (d, i))
    os.makedirs("%%s/devices/%%s" %% (d, next(n for n, f in fss.items() if f["on"][-1] == u)))
    if not fs.get("old_kernel"):
        open("%%s/devinfo/%%d/fsid" %% (d, i), "w").write(u + "\\n")
if fs["store"]:
    os.makedirs(mnt + "/backotter/machines/%(u)s/repo")
    open(mnt + "/backotter/store.json", "w").write('{"format": "backotter-store", "schema": 1}')
    open(mnt + "/backotter/machines/%(u)s/repo/config", "w").write("x")
""" % {"t": self.t, "u": UUID})
        exe(b / "umount", """#!/usr/bin/env python3
import json, os, shutil, sys
t = "%s"
at = json.load(open(t + "/at.json"))
fs = json.load(open(t + "/fss.json"))[at.pop(sys.argv[-1])]
json.dump(at, open(t + "/at.json", "w"))
shutil.rmtree("%%s/sysfs/%%s" %% (t, fs["on"][-1]))
for f in os.listdir(sys.argv[-1]):
    shutil.rmtree(os.path.join(sys.argv[-1], f))
""" % self.t)

        def scan(**fss):
            nodes = []
            for n, f in fss.items():
                sb = bytearray(0x1000)
                sb[0x40:0x48] = b"_BHRfS_M"
                sb[0x38:0x40] = (1 | (f["seed"] << 32)).to_bytes(8, "little")
                (self.t / n).write_bytes(bytes(0x10000) + sb)
                nodes.append({"name": str(self.t / n), "kname": str(self.t / n), "type": "disk", "fstype": "btrfs",
                              "uuid": f["on"][-1], "size": 1, "mountpoints": [f.get("at")]})
            (self.t / "lsblk.json").write_text(json.dumps({"blockdevices": nodes}))
            (self.t / "fss.json").write_text(json.dumps(fss))
            (self.t / "at.json").write_text("{}")
            base = Path(tempfile.mkdtemp(prefix="base", dir=self.t))
            path = "%s:%s" % (b, os.environ["PATH"])
            with mock.patch.dict(os.environ, {"PATH": path}), mock.patch.object(store, "SYS_BTRFS", str(self.t / "sysfs")):
                d = store.scan(str(base))
            shutil.rmtree(self.t / "sysfs", True)
            return ([os.path.basename(x["device"]) for x in d["stores"]],
                    [os.path.basename(x["device"]) for x in d["skipped"]])

        a = {"on": ["aaaa"], "seed": True, "store": True}
        new = {"on": ["aaaa", "bbbb"], "seed": False, "store": True}
        for old in (False, True):
            self.assertEqual(scan(vdc=a, vdd=dict(new, old_kernel=old)), (["vdd"], []), "the newer backups")
            self.assertEqual(scan(vdd=dict(new, old_kernel=old), vdc=a), (["vdd"], []))
        top = {"on": ["aaaa", "bbbb", "cccc"], "seed": False, "store": True}
        self.assertEqual(scan(vdc=a, vdd=dict(new, seed=True), vde=top), (["vde"], []), "a seed on a seed")
        # What only the seed has is listed still.
        self.assertEqual(scan(vdc=a, vdd=dict(new, store=False)), (["vdc"], []))
        self.assertEqual(scan(vdc=a, vdd=dict(new, broken=True)), (["vdc"], ["vdd"]))
        self.assertEqual(scan(vdc=a), (["vdc"], []), "a seed with nothing built on it")
        # One that somebody has mounted.
        mnt = self.t / "already"
        self.make_store(mnt)
        for i, u in enumerate(new["on"], 1):
            (self.t / "sysfs" / "bbbb" / "devinfo" / str(i)).mkdir(parents=True)
            (self.t / "sysfs" / "bbbb" / "devinfo" / str(i) / "fsid").write_text(u + "\n")
        self.assertEqual(scan(vdc=a, vdd=dict(new, at=str(mnt))), (["vdd"], []))

    def test_the_searchs_mounts_through_a_loop_device_are_let_go_of(self):
        # /dev/loop3 has the UUID that the installed system's fstab names (audit 2026-12-22).
        b = self.t / "bin"
        b.mkdir()
        exe(b / "losetup", '#!/bin/sh\n[ "$*" = "-nO NAME -j /dev/sda2" ] && echo /dev/loop3\n')
        exe(b / "findmnt", """#!/bin/sh
case "$*" in
"-rno TARGET --source /dev/loop3") echo /run/bko-store/tty1/sda2 ;;
"-rno TARGET --source /dev/sda2") echo /mnt/mine ;;
*) exit 1 ;;
esac
""")
        exe(b / "umount", '#!/bin/sh\necho "umount $*" >>%s/calls\n' % self.t)
        text = SCRIPT.read_text()
        f = re.search(r"^release_store_mounts\(\) \{\n.*?^\}\n", text, re.M | re.S).group(0)
        subprocess.run(["bash", "-c", "set -uo pipefail; LOG=/dev/null; say() { :; }\n" + f + "release_store_mounts /dev/sda2"],
                       env={"PATH": "%s:/usr/bin:/bin" % b}, check=False)
        self.assertEqual((self.t / "calls").read_text(), "umount /run/bko-store/tty1/sda2\n")
        self.assertLess(text.index('release_store_mounts "$p"'), text.index("\nif stacked_disks; then"))

    def test_release_unmounts_the_scans_mounts_but_the_chosen_one(self):
        base = self.t / "base"
        for n in ("sdb2", "sdc4"):
            (base / n).mkdir(parents=True)
        calls = []

        def run(argv, **k):
            calls.append(argv)
            return subprocess.CompletedProcess(argv, 0, "", "")
        tops = [str(base / "sdb2"), str(base / "sdc4"), str(self.t / "elsewhere"), str(base / "sdb2" / "deeper")]
        old = store.mountinfo_targets, store.subprocess.run
        store.mountinfo_targets, store.subprocess.run = (lambda: tops), run
        try:
            res = store.release(str(base), str(base / "sdc4" / "backotter" / "machines" / UUID / "repo"))
        finally:
            store.mountinfo_targets, store.subprocess.run = old
        self.assertEqual(sorted((w, os.path.basename(t)) for w, t, _ in res), [("kept", "sdc4"), ("released", "sdb2")])
        self.assertEqual(calls, [["umount", str(base / "sdb2")]], "only the scan's own mounts")
        self.assertFalse((base / "sdb2").exists())
        self.assertTrue((base / "sdc4").exists())

    def test_flush(self):
        import errno
        M, d = store, self.t / "disk"
        d.write_bytes(b"x")
        wc = self.t / "sys" / "class" / "block" / "disk" / "queue" / "write_cache"
        wc.parent.mkdir(parents=True)

        def go(*answers, what="ask", cache="write back\n"):
            wc.write_text(cache)
            a = list(answers)

            def one(fd, seconds):
                x = a.pop(0)
                if isinstance(x, OSError):
                    raise x
                return x
            real = M.flush_disk
            with mock.patch.object(M, "sync_cache", one), \
                    mock.patch.object(M, "flush_disk", lambda fd, *v: real(fd, *v, wait=lambda s: None)):
                rc = M.flush(str(d), what, str(self.t / "sys"))[0]
            return rc, wc.read_text().strip(), len(a)

        def a(key=None, code=0, status=2, host=0, deferred=False):
            return status, host, key, code, deferred
        ok = a(status=0)
        for good in ok, a(0, 0x1d, status=0), a(1, status=0), a(1):
            self.assertEqual(go(good), (0, "write back", 0), good)
        # It hasn't the command, whatever the code or none: the kernel stops sending it.
        for code in 0x2000, 0x2400, 0, 0x2500, 0x2600, None:
            self.assertEqual(go(a(5, code))[0::2], (3, 0))
            self.assertTrue(go(a(5, code), what="all")[1].startswith("write through"))
        self.assertEqual(go(a(5, 0x2000), cache="write through\n"), (3, "write through", 0))
        # No SCSI disk.
        self.assertEqual(go(OSError(errno.ENOTTY, "x"))[0], 4)
        # What passes is asked again, five times in all; done then, but not at the first try.
        made_up, cut = a(4, 0, status=0, host=7), a(4, None, status=0, host=7)
        self.assertEqual(go(a(status=8), a(6, 0x2900), a(2, 0x0401), a(11), ok)[0::2], (7, 0))
        for passing in a(11), a(status=0, host=3), a(2, 0x0401), a(status=8), a(0), a(None), made_up, cut, a(0, deferred=True):
            self.assertEqual(go(passing, ok)[0::2], (7, 0), passing)
            # The same each time, or not.
            self.assertEqual(go(*[passing] * 6)[0::2], (8, 1), passing)
            self.assertEqual(go(*[passing] * 4, a(2, 0x3a00), ok)[0::2], (6, 1), passing)
        self.assertTrue(go(*[made_up] * 5)[1].startswith("write through"))
        # A reset is no answer: left out when they are compared, its tries counted all the same.
        for reset in a(6, 0x2900), a(6, 0x2800, status=0), a(status=0, host=8):
            self.assertEqual(go(reset, *[made_up] * 6)[0::2], (8, 2), reset)
            self.assertEqual(go(made_up, reset, *[made_up] * 5)[0::2], (8, 2), reset)
            self.assertEqual(go(made_up, reset, a(11), *[made_up] * 5)[0::2], (6, 3), reset)
            self.assertEqual(go(*[reset] * 4, *[made_up] * 2)[0::2], (6, 1), "one answer is not the same each time")
            self.assertEqual(go(*[reset] * 6)[0::2], (6, 1))
            self.assertEqual(go(reset, ok)[0::2], (7, 0))
        # The disk's own error, or one of an earlier command, counts at once, whatever it would say
        # next, and whatever the status or the host's error beside it.
        for bad in (a(3, 0x0c00), a(4), a(4, 0x4400), a(7), a(5, 0x2000, deferred=True), a(3, deferred=True), a(11, deferred=True), a(6, deferred=True),
                    a(3, 0x0c00, status=0), a(4, 0x4400, status=0), a(3, 0, status=0, host=7), a(4, 0x4400, status=0, host=7), a(4, 0, status=0, host=7, deferred=True)):
            self.assertEqual(go(bad, ok)[0::2], (5, 1), bad)
            self.assertEqual(go(a(6, 0x2900), bad, ok)[0::2], (5, 1), bad)
        self.assertEqual(go(OSError(errno.ENODEV, "gone"))[0], 6)
        r = subprocess.run([sys.executable, str(STOREPY), "flush", str(self.t / "none"), "all"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (6, "No such file or directory\n"))
        with mock.patch.object(M.os, "fsync", side_effect=OSError(errno.EIO, "I/O")):
            with self.assertRaises(OSError):
                go(ok, what="all")

    def test_a_stick_that_hangs(self):
        # ask: about 2 minutes at most, whatever the kernel adds to each try; the screen says so.
        now, seconds = [0.0], []

        def hangs(fd, s):
            seconds.append(s)
            now[0] += s + 15
            return 0, 3, None, None, False

        def wait(s):
            now[0] += s
        real, slow = store.flush_disk, mock.Mock()
        with mock.patch.object(store, "sync_cache", hangs), mock.patch.object(store.threading, "Timer", slow), \
                mock.patch.object(store, "flush_disk", lambda fd, *v: real(fd, *v, wait=wait, clock=lambda: now[0])):
            (self.t / "d").write_bytes(b"")
            for what, most, words in ("ask", 130, b"up to 2 minutes"), ("all", 300, b"up to 5 minutes"):
                now[0] = 0.0
                r, w = os.pipe()
                with mock.patch.object(store.os, "dup", lambda fd: w if fd == 3 else None):
                    rc, why = store.flush(str(self.t / "d"), what, str(self.t / "sys"))
                self.assertEqual((rc, why.split("\n")[0]), (8, "no answer in time (status 0, host 3, sense none)"))
                self.assertLessEqual(now[0], most)
                self.assertEqual(slow.call_args[0][0], 3)
                slow.call_args[0][1]()
                os.close(w)
                with os.fdopen(r, "rb") as f:
                    self.assertIn(words, f.read())

    def test_what_a_flushs_answer_says(self):
        # The sense data, fixed and descriptor format, whole and cut off, of this command and of an earlier one.
        import ctypes
        fixed = bytes([0x70, 0, 5, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0x20, 0, 0, 0, 0, 0])
        for sense, want in ((fixed, (5, 0x2000, False)), (b"\xf1\0\3" + fixed[3:12] + b"\x0c\1", (3, 0x0c01, True)), (fixed[:8], (5, None, False)),
                            (b"\x72\5\x24\0", (5, 0x2400, False)), (b"\x73\4\1\2", (4, 0x0102, True)), (b"\x72\5", (5, None, False)), (b"", (None, None, False))):
            def ioctl(fd, what, h):
                self.assertEqual((ctypes.string_at(h.cmdp, 10), h.timeout), (b"\x35" + bytes(9), 20000))
                ctypes.memmove(h.sbp, sense, len(sense))
                h.status, h.sb_len_wr = 2, len(sense)
            with mock.patch.object(store.fcntl, "ioctl", ioctl):
                self.assertEqual(store.sync_cache(0, 20), (2, 0) + want)


class Scripts(unittest.TestCase):
    """What the scripts say of the layout, read off their text."""

    def test_backup_writes_the_one_layout(self):
        t = SCRIPT.read_text()
        self.assertIn("MDIR=$STORE/machines/$mid", t)
        self.assertIn("--as-path / --tag bko-unchecked", t)
        self.assertIn('--add-file "/.bko-holt/system.json=$WORK/bko/system.json"', t)
        self.assertIn('tag --remove bko-unchecked "$SNAP_ID"', t)
        self.assertFalse('"$MDIR/layouts/$STAMP.json"' in t or 'mkdir -p "$MDIR/layouts"' in t,
                         "no layouts/ written beside the repository any more")
        # The tag comes off only after both read-backs.
        self.assertLess(t.index("check --read-data"), t.index("tag --remove bko-unchecked"))
        self.assertLess(t.index('dump "$SNAP_ID:/.bko-holt/system.json"'), t.index("tag --remove bko-unchecked"))

    def test_the_roots_own_metadata_is_kept_and_checked(self):
        """B1: the backup keeps the root's own metadata in system.json; the
        restore checks the restored root against it (load puts it back)."""
        t = SCRIPT.read_text()
        self.assertIn('--written-by "bko-stick-backup ($IMAGE_ID)" \\\n    --root "$SRC"', t)
        # Before the backup walks the tree.
        self.assertLess(t.index('--root "$SRC"'), t.index('step "backing up"'))
        r = RESTORE.read_text()
        self.assertIn('"$STOREPY" root-compare "$LAYOUT" "$TGT"', r)
        self.assertLess(r.index('load_through restore "$WORK"'), r.index('root-compare "$LAYOUT" "$TGT"'))
        self.assertLess(r.index('root-compare "$LAYOUT" "$TGT"'), r.index('load_through close "$WORK"'))
        self.assertIn("the restored root directory's own metadata differs from the backup's", r)
        self.assertIn('[[ $SNAP_PATH == / ]] && python3 -c', r, "only a snapshot of / (the old layout's has its root's node)")

    def test_open_question_46_fails_closed(self):
        t = SCRIPT.read_text()
        self.assertNotIn('mapfile -t TAGQ < <("$STOREPY" q46', t, "a process substitution's exit is lost")
        self.assertIn('q46 "$OLD_MDIR/README.txt" "$WORK/snapshots-before.json" >"$WORK/q46.ids" 2>"$WORK/q46.why" ||', t)
        self.assertIn("[[ $i =~ ^[0-9a-f]{64}$ ]] ||", t)

    def test_the_scans_mounts_of_partition_4_go_before_its_mounts(self):
        t = SCRIPT.read_text()
        self.assertLess(t.index('release_store_mounts "$P4"'), t.index('mount -t btrfs -o ro,rescue=nologreplay "$P4" "$BK"'))

    def test_restore_and_console_read_both_layouts(self):
        r = RESTORE.read_text()
        self.assertIn('"$BK"/backotter/machines/*/README.txt "$BK"/backups/machines/*/README.txt', r)
        self.assertIn(",bko-unchecked,", r)
        # --any-disk's scan of every disk (boot-menu.md) reads both too; the
        # console no longer looks in partition 4 (item 6 is always shown).
        self.assertIn('"$top"/backotter/machines/*/README.txt "$top"/backups/machines/*/README.txt', r)
        c = CONSOLE.read_text()
        self.assertNotIn("mount -t btrfs", c)
        self.assertIn('6) run_restore any ;;', c)


def gnu():
    try:
        out = subprocess.run(["bash", "-c", 'echo ${BASH_VERSINFO[0]}; cp --version; find --version'],
                             capture_output=True, text=True, timeout=10).stdout
    except OSError:
        return False
    return out.split("\n")[0].isdigit() and int(out.split("\n")[0]) >= 4 and "GNU" in out


@unittest.skipUnless(gnu(), "needs bash 4 and GNU cp/find (Linux)")
class Move(Base):
    """bko-stick-backup's move of an old folder, its block run alone: rustic-bko
    and btrfs are fakes that log; cp, mv and rm are real, in a temp folder."""

    def block(self):
        text = SCRIPT.read_text()
        m = re.search(r"^# ---- An old stick's folder: to the one layout -+\n.*?(?=^# The log moves to the stick\.)",
                      text, re.M | re.S)
        self.assertTrue(m, "bko-stick-backup's move block moved")
        return m.group(0)

    def func(self, name):
        m = re.search(r"^%s\(\) \{\n.*?^\}\n" % name, SCRIPT.read_text(), re.M | re.S)
        self.assertTrue(m, name)
        return m.group(0)

    def run_move(self, old_files, new=False, leftover=False, readme=None, moved=None, only_old=None):
        t, mid = self.t, UUID
        bk = t / "bk"
        old = bk / "backups" / "machines" / mid
        (old / "repo" / "data").mkdir(parents=True)
        (old / "repo" / "config").write_text("cfg")
        for n, body in old_files.items():
            (old / n).parent.mkdir(parents=True, exist_ok=True)
            (old / n).write_text(body)
        if readme is not None:
            (old / "README.txt").write_text(readme)
        store_dir = bk / "backotter"
        (store_dir / "machines").mkdir(parents=True)
        if leftover:
            (store_dir / "machines" / (".%s.moving" % mid)).mkdir()
            (store_dir / "machines" / (".%s.moving" % mid) / "junk").write_text("half")
        if new:
            shutil.copytree(old, store_dir / "machines" / mid)
            for d, files in ((store_dir / "machines" / mid, moved), (old, only_old)):
                for n, body in (files or {}).items():
                    (d / n).parent.mkdir(parents=True, exist_ok=True)
                    (d / n).write_text(body)
        b = t / "fbin"
        b.mkdir()
        exe(b / "rustic", "#!/bin/sh\necho \"rustic $*\" >>%s/calls\n" % t)
        exe(b / "btrfs", "#!/bin/sh\necho \"btrfs $*\" >>%s/calls\n" % t)
        exe(b / "rustic-bko", "#!/bin/sh\necho \"rustic-bko $*\" >>%s/calls\necho '[]'\n" % t)
        (t / "work").mkdir()
        (t / "run" / "log").mkdir(parents=True)
        tagq = "TAGQ=(%s)" % " ".join([sid(3), sid(4)])
        script = f"""set -uo pipefail
. {LIB}
RUN={t}/run WORK={t}/work LOG={t}/work/run.log LOGDIR={t}/work STEP=x REASON=
BK={bk} STORE={store_dir} mid={mid} MDIR={store_dir}/machines/{mid} OLD_MDIR={old}
MIGRATE={'no' if new else 'yes'} OLD_LEFT={'yes' if new else 'no'} STOREPY={STOREPY}
RUSTIC=({b}/rustic -r x) PW=/dev/null BIN={b} PROFILE={t}/work/archiver-profile.toml {tagq}
btrfs() {{ {b}/btrfs "$@"; }}
# The stick's partition 4 is btrfs, where --reflink=always shares the data;
# this temp folder may not be: there, a plain copy.
cp() {{ if [[ $1 == -a && $2 == --reflink=always ]]; then shift 2; command cp -a "$@"; else command cp "$@"; fi; }}
{self.func("old_is_moved")}
{self.block()}
echo "MOVED REPO=$REPO"
"""
        exe(t / "move.sh", script)
        r = subprocess.run(["bash", str(t / "move.sh")], capture_output=True, text=True, timeout=60)
        calls = (t / "calls").read_text().splitlines() if (t / "calls").exists() else []
        return r, calls, old, store_dir / "machines" / mid

    def test_the_move_tags_then_moves_the_whole_folder(self):
        r, calls, old, new = self.run_move({"layouts/20261205-101112.json": "{}", "layout.json": "{}",
                                            "logs/20261205-101112/run.log": "log", "repo/data/ab": "pack"})
        self.assertIn("MOVED REPO=%s/repo" % new, r.stdout, r.stdout + r.stderr)
        self.assertIn("rustic -r x --log-level-logfile debug --log-file %s/run/log/tag-q46.log tag --add bko-unchecked %s %s"
                      % (self.t, sid(3), sid(4)), calls)
        tag_at = next(i for i, c in enumerate(calls) if " tag " in c)
        # The moved repository's runs read rustic-bko's empty profile alone
        # (holt-json.md, open question 5's open point).
        self.assertIn("rustic-bko -P %s/work/archiver-profile.toml -r %s/repo --password-file /dev/null "
                      "--no-progress --no-cache snapshots --json" % (self.t, new), calls)
        self.assertFalse(old.exists(), "the old folder is gone")
        self.assertEqual((new / "repo" / "data" / "ab").read_text(), "pack")
        self.assertEqual((new / "layouts" / "20261205-101112.json").read_text(), "{}", "old layouts kept")
        self.assertTrue(calls.index(calls[tag_at]) < len(calls))
        self.assertEqual(list((new.parent).iterdir()), [new], "no .moving left")

    def test_a_half_copy_is_made_again(self):
        r, calls, old, new = self.run_move({"repo/data/ab": "pack"}, leftover=True)
        self.assertIn("MOVED", r.stdout, r.stdout + r.stderr)
        self.assertFalse((new / "junk").exists())
        self.assertFalse(old.exists())

    def test_a_finished_copy_has_its_old_folder_removed(self):
        r, calls, old, new = self.run_move({"repo/data/ab": "pack"}, new=True)
        self.assertIn("MOVED", r.stdout, r.stdout + r.stderr)
        self.assertFalse(old.exists())
        self.assertFalse(any(" tag " in c for c in calls), "tagged before, in the run that copied")

    def test_a_half_removed_old_folder_is_removed(self):
        r, _, old, new = self.run_move({"repo/data/ab": "pack", "repo/snapshots/" + sid(3): "s"}, new=True)
        self.assertIn("MOVED", r.stdout, r.stdout + r.stderr)
        self.assertFalse(old.exists())

    def test_an_old_folder_that_isnt_the_moved_one_is_kept(self):
        # An older image's run since the move: a repository of its own.
        r, _, old, new = self.run_move({"repo/data/ab": "pack"}, new=True, moved={"repo/config": "other"})
        self.assertNotIn("MOVED", r.stdout)
        self.assertIn("isn't only the moved copy", r.stdout + r.stderr + (self.t / "work" / "run.log").read_text())
        self.assertTrue((old / "repo" / "config").exists())
        # The same repository, but a snapshot or a log the moved one hasn't.
        for extra in ("repo/snapshots/" + sid(5), "logs/20261210-010101/run.log"):
            shutil.rmtree(self.t)
            self.t.mkdir()
            r, _, old, new = self.run_move({"repo/data/ab": "pack"}, new=True, only_old={extra: "x"})
            self.assertNotIn("MOVED", r.stdout, extra)
            self.assertTrue((old / extra).exists(), extra)


if __name__ == "__main__":
    unittest.main()
