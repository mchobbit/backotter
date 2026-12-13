"""BackShot1 on openKylin (docs/design/openkylin.md, "bko-holt support"):
bs1-common's /backup arms.  openKylin's backup LV is fstab's noauto
/backup, which nothing mounts; bko-holt dump lists it with a read-only
mount hint (the user's decision, 2026-12-13).  kylin_backup_dev tells it
(openKylin's os-release, fstab's noauto /backup, its device);
kylin_backup_hinted mounts it as the layout's hint says (mount_hints) for
the room count and the tree, and stops when the layout has no hint;
check_coverage before the dump (no layout) takes it as the hint's.  No
root, no openKylin: each function runs from the script's own text with
fakes for the tools it calls (test_bs1_mageia.py's way)."""

import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

BASH, Base, exe, function = M.BASH, M.Base, M.exe, M.function
COMMON = M.BS1 / "bs1-common"

OPENKYLIN = 'NAME="openKylin"\nID=openkylin\nVERSION_ID="3.0"\n'


@unittest.skipUnless(BASH, "needs bash")
class KylinBackup(Base):
    def setup_fakes(self, os_release=OPENKYLIN, options="noauto", mounted=(), source=None):
        """os-release's text; fstab's /backup OPTIONS (None: no line); the
        targets findmnt -rn finds mounted; the device findmnt -s -e names
        (default: a file standing for /dev/dm-3)."""
        (self.t / "os-release").write_text(os_release)
        dev = self.t / "dm-3"
        dev.write_text("")
        src = str(dev) if source is None else source
        lines = [f'echo "findmnt $*" >>{self.log}']
        if options is not None:
            lines.append(f'[ "$*" = "-s -rno OPTIONS /backup" ] && {{ echo {options}; exit 0; }}')
            lines.append(f'[ "$*" = "-s -e -rno SOURCE /backup" ] && {{ echo {src}; exit 0; }}')
        for m in mounted:
            lines.append(f'[ "$*" = "-rn {m}" ] && {{ echo "{m} x ext4 ro"; exit 0; }}')
        exe(self.bin / "findmnt", "#!/bin/sh\n" + "\n".join(lines) + "\nexit 1\n")
        return dev

    def lib(self, *names):
        moves = {"kylin_backup_dev": [("/etc/os-release", str(self.t / "os-release"))]}
        return (f'RO_MOUNTS="{self.t}/ro"\n'
                'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\n'
                + "".join(function(COMMON, n, moves.get(n, ())) for n in names))

    def test_dev_only_on_openkylins_noauto_backup(self):
        dev = self.setup_fakes()
        r = self.bash(self.lib("kylin_backup_dev") + "kylin_backup_dev")
        self.assertEqual((r.returncode, r.stdout), (0, f"{dev.resolve()}\n"), r.stderr)
        for kw in ({"os_release": "ID=debian\n"}, {"options": "defaults"}, {"options": None},
                   {"source": str(self.t / "nothing")}):
            self.setup_fakes(**kw)
            r = self.bash(self.lib("kylin_backup_dev") + "kylin_backup_dev && echo yes || echo no")
            self.assertEqual(r.stdout, "no\n", (kw, r.stderr))

    def hinted(self, hint_mounts, **kw):
        self.setup_fakes(**kw)
        mounted = f'"{self.t}/ro/backup"' if hint_mounts else ""
        script = (self.lib("kylin_backup_dev", "kylin_backup_hinted")
                  + f'mount_hints() {{ echo "mount_hints $*" >>{self.log}; for m in {mounted}; do touch "{self.t}/hinted"; done; }}\n'
                  + 'kylin_backup_hinted /dev/nvme0n1 layout.json; echo done\n')
        # findmnt -rn RO_MOUNTS/backup: mounted once mount_hints has run.
        exe(self.bin / "findmnt-real", (self.bin / "findmnt").read_text())
        exe(self.bin / "findmnt", f'#!/bin/sh\n[ "$*" = "-rn {self.t}/ro/backup" ] && [ -e "{self.t}/hinted" ] && exit 0\n'
                                  f'exec "{self.bin}/findmnt-real" "$@"\n')
        return self.bash(script)

    def test_hinted_mounts_by_the_layouts_hint(self):
        r = self.hinted(True)
        self.assertEqual((r.returncode, r.stdout), (0, "done\n"), r.stderr)
        self.assertIn("mount_hints /dev/nvme0n1 layout.json", self.logged())

    def test_a_layout_without_the_hint_stops(self):
        r = self.hinted(False)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("DIE: openKylin's /backup", r.stderr)
        self.assertIn("has no mount hint for it", r.stderr)

    def test_nothing_elsewhere_nor_when_mounted(self):
        for kw in ({"os_release": "ID=debian\n"}, {"mounted": ("/backup",)}):
            r = self.hinted(False, **kw)
            self.assertEqual((r.returncode, r.stdout), (0, "done\n"), (kw, r.stderr))
            self.assertFalse(any(ln.startswith("mount_hints") for ln in self.logged()), kw)


class CallSites(unittest.TestCase):
    """Where bs1-common calls them, as written."""

    def test_call_sites(self):
        t = COMMON.read_text()
        tree = function(COMMON, "make_tree")
        hinted = 'if is_ostree; then kylin_backup_hinted "$@"; fi\n'
        self.assertLess(tree.index('then mount_hints "$@"; fi'), tree.index(hinted))
        self.assertLess(tree.index(hinted), tree.index('list=$(internal_mounts "$@")'))
        room = function(COMMON, "space_in_use")
        self.assertLess(room.index(hinted), room.index("internal_mounts"))
        cov = function(COMMON, "check_coverage")
        skip = cov.index('if [[ -z ${2:-} ]] && kb=$(kylin_backup_dev)')
        self.assertLess(skip, cov.index("die \"$name ($fs) isn't mounted, so it wouldn't be backed up\""))
        self.assertIn("local mounted devnos name kname devno fs uuid target src kb\n", cov)
        self.assertIn("kylin_backup_dev() {", t)


if __name__ == "__main__":
    unittest.main()
