"""The btrfs snapshots that load makes after boot, compared with the backup once they
are made: late_snapshots of bko-stick-lib and bs1-restore (one function; the
scripts' own order is test_restore_retry.py's).

The fakes: rustic-bko lists trees from a JSON file (the backup's snapshots, and the
disk's files as they are mounted), mount makes the directories that the btrfs has."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_restore_retry import BASH, LIB, function  # noqa: E402

FAKES = {
    # ls --json --long [--recursive] WHAT; no password is asked of a list of this machine's own files.
    "rustic": r'''#!/usr/bin/env python3
import json, os, sys
T = os.environ["FAKE_T"]
what, deep = sys.argv[-1], "--recursive" in sys.argv
trees = json.load(open(T + "/trees.json"))
out = []
where, what = what.split(":", 1)        # (At the first colon, as rustic-bko does.)
if trees["hangs"] and trees["hangs"] in what:
    open(T + "/hung", "a").write("x")
    sys.exit(124)       # timeout's
if where == "latest":
    top = what.rstrip("/")
    assert os.path.exists(T + "/pw")
    all = {k: v for k, v in trees["backup"].items() if k.startswith(top + "/")}
    if not all:
        sys.exit(1)
    for k, v in all.items():
        rel = k[len(top) + 1:]
        if deep or "/" not in rel:
            out.append(dict(v, path=rel))
else:
    assert where == "local", where
    for k, v in trees["disk"].items():
        p = what[: what.index("/top")] + "/top0/" + k
        if p == what or p.startswith(what + "/"):
            out.append(dict(v, path=p))
if trees.get("breaks") and trees["breaks"] in what:
    print("[" + json.dumps(out[0], separators=(",", ":"), ensure_ascii=False))
    sys.exit(0)
print("[" + ",".join(json.dumps(x, separators=(",", ":"), ensure_ascii=False) for x in out) + "]")
''',
    "findmnt": '#!/bin/sh\ncat "$FAKE_T/mounts.json"\n',
    "unshare": '#!/bin/sh\nshift\nexec "$@"\n',
    "umount": "#!/bin/sh\n",
    "mount": r'''#!/usr/bin/env python3
import json, os, sys
T = os.environ["FAKE_T"]
opts, dev, top = sys.argv[4], *sys.argv[5:]
assert opts == "ro,subvolid=5,noatime,rescue=nologreplay", opts
if not os.path.exists(T + dev):
    sys.exit("special device %s does not exist" % dev)
for k, v in json.load(open(T + "/trees.json"))["disk"].items():
    if v["type"] == "dir" and dev == "/dev/vdb2":
        os.makedirs(top + "/" + k, exist_ok=True)
''',
}


def entry(kind="file", **kw):
    """What rustic-bko ls says of one; its path comes before all the rest."""
    return {"path": "", "type": kind, "mode": 0o644, "uid": 0, "gid": 0, "size": 3, "inode": 300,
            "mtime": "2026-12-01T10:00:00.5+01:00", **kw}


@unittest.skipUnless(BASH, "needs bash")
class Late(unittest.TestCase):
    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-late-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        for name, text in FAKES.items():
            (t / "bin" / name).write_text(text)
            (t / "bin" / name).chmod(0o755)
        (t / "dev").mkdir()
        (t / "dev" / "vdb2").write_text("")
        (t / "pw").write_text("pw")
        self.out = t / "late"
        self.out.mkdir()
        self.mounts([("/t", "/dev/vdb2", "btrfs", "/@"), ("/t/.snapshots", "/dev/vdb2", "btrfs", "/@snaps"), ("/t/boot", "/dev/vdb1", "vfat", "/")])
        label = [{"name": "security.selinux", "value": "ZXRjX3Q="}]
        files = {"": entry("dir", extended_attributes=label), "/etc": entry("dir"), "/etc/f": entry(extended_attributes=label),
                 "/etc/n\",{\"path\":\"x é": entry(), "/etc/l": entry("symlink", linktarget="f"), "/run": entry("dir"), "/run/s": entry("socket"),
                 "/var": entry("dir")}
        self.backup = {f"/.snapshots/{n}/snapshot{k}": dict(v) for n in (1, 2) for k, v in files.items()}
        self.backup |= {f"/.snapshots/{n}/info.xml": entry() for n in (1, 2)}
        # (The same moments in another time zone.)
        self.disk = {f"@snaps/{n}/snapshot{k}": dict(v, mtime="2026-12-01T09:00:00.500Z")
                     for n in (1, 2) for k, v in files.items() if k != "/run/s"}

    def mounts(self, rows):
        keys = ("target", "source", "fstype", "fsroot")
        (self.t / "mounts.json").write_text(json.dumps({"filesystems": [dict(zip(keys, r)) for r in rows]}))

    def said(self, *states):
        """Load's status of the snapshots 1, 2, ...: their states."""
        return {"snapshots_missing": [{"path": f"@snaps/{n}/snapshot", "state": s, "at": f"/.snapshots/{n}/snapshot", "gone": [],
                                       "kept_at": None, "text": f"@snaps/{n}/snapshot: {s}"} for n, s in enumerate(states, 1) if s]}

    def run_it(self, *args, lacking=0, unnamed="no"):
        (self.t / "trees.json").write_text(json.dumps({"backup": self.backup, "disk": self.disk, "breaks": getattr(self, "breaks", None),
                                                       "hangs": getattr(self, "hangs", None)}))
        rustic = [str(self.t / "bin" / "rustic"), "--password-file", str(self.t / "pw")]
        r = subprocess.run([BASH, "-c", function(LIB, "late_snapshots") + 'late_snapshots "$@"', "sh", args[0], str(self.out), *args[1:], *rustic],
                           capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "FAKE_T": str(self.t), "LATE_LACKING": str(lacking),
                                "LATE_UNNAMED": unnamed, "PYTHONUTF8": "1"})
        self.assertNotIn("Traceback", r.stderr)
        return r

    def list(self, *states):
        (self.t / "before.json").write_text(json.dumps(self.said(*states or ("not-made-yet", "not-made-yet"))))
        r = self.run_it("list", str(self.t / "before.json"), "/t", "latest:/")
        self.assertEqual(r.returncode, 0, r.stderr)
        (self.t / "pw").unlink()        # load's boot stage wipes it

    def compare(self, rc, *states, **kw):
        """Each verdict's line, without the first line; the differences are in self.log."""
        (self.out / "status.json").write_text(json.dumps(self.said(*states)))
        r = self.run_it("compare", **kw)
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.log = (self.out / "differences.txt").read_text()
        self.head, *lines = r.stdout.splitlines()
        return lines

    def test_all_the_same(self):
        self.list()
        self.assertEqual(self.compare(0), [f"  the same as in the backup: @snaps/{n}/snapshot (8 entries)" for n in (1, 2)])
        self.assertIn("Of 2 btrfs snapshot(s) that load makes after boot, 2 were compared", self.head)
        self.assertEqual((self.log, list(self.out.glob("*.gz"))), ("", []))

    def test_each_difference_is_found(self):
        at = "@snaps/2/snapshot"
        good = dict(self.disk)
        for path, change, want in (
                ("/etc/f", dict(mode=0o600), "mode 0o644, restored 0o600"), ("/etc/f", dict(uid=5), "uid 0, restored 5"),
                ("/etc/f", dict(gid=5), "gid 0, restored 5"), ("/etc/f", dict(size=4), "size 3, restored 4"),
                ("/etc/f", dict(mtime="2026-12-01T09:00:00.4Z"), "mtime"), ("/etc/f", dict(extended_attributes=[]), "extended attributes"),
                ("", dict(extended_attributes=[]), "extended attributes"), ("", dict(mode=0o700), "mode"),
                ("/etc/l", dict(linktarget="g"), "type"), ("/etc/f", None, "in the backup, not restored"), ("/more", entry(), "restored, not in the backup")):
            with self.subTest(path=path, change=change):
                self.disk = dict(good)
                if change is None:
                    del self.disk[at + path]
                else:
                    self.disk[at + path] = dict(good.get(at + path, {}), **change)
                (self.t / "pw").write_text("pw")
                self.list()
                lines = self.compare(1)
                self.assertIn("the same as in the backup: @snaps/1/snapshot", lines[0])
                self.assertIn("DIFFERS from the backup: @snaps/2/snapshot: 1 of ", lines[1])
                self.assertEqual(len(self.log.splitlines()), 1, self.log)
                self.assertTrue(self.log.startswith(f"/.snapshots/2/snapshot{path or '/'}: {want}"), self.log)

    def test_what_is_no_difference(self):
        """A subvolume's place in the snapshot, whose times the kernel makes up; and the property that it adds."""
        self.disk["@snaps/1/snapshot/var"].update(inode=2, mtime="2027-01-01T00:00:00Z", mode=0o755)
        self.disk["@snaps/1/snapshot/etc/f"]["extended_attributes"] = [
            {"name": "btrfs.compression", "value": "enN0ZA=="}, *self.disk["@snaps/1/snapshot/etc/f"]["extended_attributes"]]
        self.list()
        self.compare(0)

    def test_missing_ones(self):
        """By load's word, which its caller judges; or not there, though load has nothing to say of it."""
        self.disk = {k: v for k, v in self.disk.items() if "/2/" not in k}
        self.list()
        lines = self.compare(0, None, "incomplete", lacking=1)
        self.assertEqual(lines[1:], ["  MISSING: @snaps/2/snapshot: incomplete"])
        self.assertIn("1 were compared", self.head)
        (self.t / "pw").write_text("pw")
        self.list()
        silent = ["  MISSING: @snaps/2/snapshot: it isn't there"]
        self.assertEqual(self.compare(1)[1:], silent)
        # Also beside one that load names; but not if load can't name those that it says are missing.
        self.assertEqual(self.compare(1, "incomplete", lacking=1), ["  MISSING: @snaps/1/snapshot: incomplete"] + silent)
        (self.t / "pw").write_text("pw")
        self.list()
        self.assertEqual(self.compare(0, lacking=1, unnamed="yes")[1:], silent)

    def test_a_colon_in_the_path(self):
        """apt-btrfs-snapshot has the time in its names."""
        at = "@apt-snapshot-2026-12-01_10:00:00"
        self.backup = {f"/old/{at}": entry("dir"), f"/old/{at}/f": entry()}
        self.disk = {at: entry("dir"), f"{at}/f": entry()}
        self.said = lambda *states: {"snapshots_missing": [{"path": at, "state": s, "at": f"/old/{at}", "text": at} for s in states]}
        self.list("not-made-yet")
        self.assertEqual(self.compare(0), [f"  the same as in the backup: {at} (2 entries)"])

    def test_a_repository_that_no_longer_answers(self):
        """The first one's time is up: the others aren't asked for."""
        self.hangs = "/.snapshots/"
        self.list()
        self.assertEqual((self.t / "hung").read_text(), "x")
        why = "rustic-bko ls latest:/.snapshots/1: it took too long, and was stopped"
        self.assertEqual(self.compare(2), [f"  NOT COMPARED: @snaps/{n}/snapshot: {why}" for n in (1, 2)])

    def test_what_no_mount_showed(self):
        """Load restores it in the same stage, and it is no snapshot: its files aren't listed or compared yet,
        and that is said of each.  A snapshot that no mount showed is compared."""
        row = "/.bko-holt/btrfs/U"
        late = [{"path": p, "state": "not-made-yet", "at": row + a, "text": p, "rest": True} for p, a in (("/", ""), ("@data", "/@data"))]
        late.append({"path": "@snaps/1/snapshot", "state": "not-made-yet", "at": row + "/@snaps/1/snapshot", "text": "x"})
        self.backup = {k.replace("/.snapshots", row + "/@snaps"): v for k, v in self.backup.items()}
        self.disk["@data"] = entry("dir")
        for failed in ([], [dict(late[1], state="incomplete", text="@data: failed: no room")]):
            with self.subTest(failed=failed):
                (self.t / "pw").write_text("pw")
                self.said = lambda *states: {"snapshots_missing": late if states else failed}
                self.list("not-made-yet")
                lines = self.compare(2, lacking=len(failed))
                self.assertIn("Of 3 btrfs subvolume(s) that load makes after boot, 1 were compared", self.head)
                why = f"it is no snapshot, and only those are compared yet; the backup has it at {row}"
                want = [f"  the same as in the backup: @snaps/1/snapshot (8 entries)"]
                want += ["  MISSING: @data: failed: no room"] * len(failed) + [f"  NOT COMPARED: the top level's own files: {why}"]
                self.assertEqual(lines, want + [f"  NOT COMPARED: @data: {why}/@data"] * (not failed))

    def test_one_that_only_lacks_its_flag_is_compared(self):
        self.list()
        self.assertEqual(len([x for x in self.compare(0, "inexact", lacking=1) if "the same" in x]), 2)

    def test_one_in_another_that_is_missing(self):
        """What is missing for it isn't a difference of the one that holds it."""
        inner = {"path": "@snaps/1/snapshot/var/in", "state": "incomplete", "at": "/.snapshots/1/snapshot/var/in", "gone": [], "kept_at": None, "text": "t"}
        self.backup["/.snapshots/1/snapshot/var/in"] = entry("dir")
        self.list()
        (self.out / "status.json").write_text(json.dumps({"snapshots_missing": [inner]}))
        r = self.run_it("compare", lacking=1)
        self.assertEqual(r.returncode, 0, r.stdout + (self.out / "differences.txt").read_text())

    def test_one_that_the_backup_hasnt_got(self):
        self.backup = {k: v for k, v in self.backup.items() if "/2/snapshot" not in k}
        self.list()
        self.assertEqual(self.compare(0)[1:], ["  missing, as the backup hasn't got it: @snaps/2/snapshot"])

    def test_one_that_cant_be_compared(self):
        self.list("not-made-yet", "not-made-yet", "not-made-yet")      # (3: the backup has no directory for it.)
        lines = self.compare(2)
        self.assertIn("  NOT COMPARED: @snaps/3/snapshot: rustic-bko ls latest:/.snapshots/3: exit status 1", lines)
        # A list that is cut off isn't taken for a whole one.
        (self.t / "pw").write_text("pw")
        self.breaks = "top0/@snaps/2"
        self.list()
        self.assertIn("  NOT COMPARED: @snaps/2/snapshot: rustic-bko ls", "\n".join(self.compare(2)))

    def test_a_device_that_stays_closed(self):
        self.list()
        (self.t / "dev" / "vdb2").unlink()
        lines = self.compare(2)
        self.assertEqual(len(lines), 2)
        self.assertIn("NOT COMPARED: @snaps/1/snapshot: /dev/vdb2 can't be mounted again: special device", lines[0])

    def test_which_btrfs(self):
        """Snapper on two btrfs's has the same path on both: the mount above it tells them apart."""
        self.mounts([("/t", "/dev/vdb3", "btrfs", "/"), ("/t/.snapshots", "/dev/vdb2", "btrfs", "/@snaps")])
        self.list()
        self.assertEqual(json.loads((self.out / "index.json").read_text())[0]["devs"], ["/dev/vdb2"])
        # One that only a line of fstab of its own shows: each is looked at.
        self.mounts([("/t", "/dev/vdb3", "btrfs", "/@"), ("/t/data", "/dev/vdb2", "btrfs", "/@data")])
        (self.t / "dev" / "vdb3").write_text("")
        (self.t / "pw").write_text("pw")
        self.list()
        self.assertEqual(json.loads((self.out / "index.json").read_text())[0]["devs"], ["/dev/vdb2", "/dev/vdb3"])
        self.compare(0)


if __name__ == "__main__":
    unittest.main()
