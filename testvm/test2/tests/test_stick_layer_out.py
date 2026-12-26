"""stick/build-backotter-layer.sh's and stick/slim-base-layer.sh's OUT_DIR on a rerun, and
their cleanup on a failed run (the 2026-12-23 rescue/stick audit, F8).

A run that died can leave its chroots' binds mounted in OUT_DIR, the build host's /dev
among them (the layer's chroot_api binds it).  The next run with the same OUT_DIR must
never rm -rf through one: remove_old_out refuses while anything is mounted at or under
OUT_DIR, and its rm never leaves OUT_DIR's file system anyway.  cleanup retries each
unmount, unmounts lazily as the last resort, and says what is still mounted.

The scripts' own functions run in bash with findmnt, mountpoint, umount, rm and sleep
as shell functions over a fake mount table: nothing is mounted or removed for real."""

import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
STICK = REPO / "stick"
BASH = shtools.bash()
# (script, its die() prefix, its OUT_DIR marker, umount's extra flag in cleanup)
SCRIPTS = (("build-backotter-layer.sh", "build-backotter-layer", ".build-backotter-layer", ""),
           ("slim-base-layer.sh", "slim-base-layer", ".slim-base-layer", "-R"))


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


# The fake mount table: MOUNTED (paths), BUSY (path -> umount failures to come; -1: always),
# NOLAZY (paths even umount -l can't detach).  Every call is noted in $T/calls.
STUBS = r'''
declare -a MOUNTED=()
declare -A BUSY=() NOLAZY=()
note() { printf '%s\n' "$*" >>"$T/calls"; }
is_mounted() { local m; for m in "${MOUNTED[@]}"; do [[ $m == "$1" ]] && return 0; done; return 1; }
drop() { local m keep=(); for m in "${MOUNTED[@]}"; do [[ $m == "$1" ]] || keep+=("$m"); done; MOUNTED=("${keep[@]}"); }
findmnt() { note findmnt "$@"; [[ -z ${FINDMNT_FAILS:-} ]] || return 1; local m
            for m in / /dev /proc "${MOUNTED[@]}"; do printf '%s\n' "${m// /\\x20}"; done; }
mountpoint() { [[ $1 == -q ]] && shift; [[ $1 == -- ]] && shift; is_mounted "$1"; }
umount() { local lazy=no p; note umount "$@"
           while (($#)); do case $1 in -l) lazy=yes; shift ;; -R) shift ;; --) shift ;; *) p=$1; shift ;; esac; done
           is_mounted "$p" || return 32
           if [[ $lazy == yes ]]; then [[ -z ${NOLAZY[$p]:-} ]] || return 32; drop "$p"; return 0; fi
           local b=${BUSY[$p]:-0}
           if ((b != 0)); then ((b > 0)) && BUSY[$p]=$((b - 1)); return 32; fi
           drop "$p"; }
sleep() { note sleep "$@"; }
rm() { note rm "$@"; }
'''


@unittest.skipUnless(BASH, "no bash 4.4 or later")
class OutDir(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-f8-out-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        self.out = self.t / "out"

    def run_fn(self, script, prefix, body, setup=""):
        text = (STICK / script).read_text()
        src = ('set -euo pipefail\n'
               f'die() {{ echo "{prefix}: $*" >&2; exit 1; }}\n'
               f'T={self.t}\nOUT={self.out}\nROOT={self.out}/rootfs\nmounts=()\n'
               + STUBS + function(text, "mounts_under") + function(text, "remove_old_out")
               + function(text, "cleanup") + setup + "\n" + body + "\n")
        r = subprocess.run([BASH, "-c", src], capture_output=True, text=True)
        calls = (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []
        (self.t / "calls").unlink(missing_ok=True)
        return r, calls

    def make_out(self, marker):
        self.out.mkdir(exist_ok=True)
        (self.out / marker).write_text("")

    def test_an_earlier_out_dir_goes_with_one_file_system(self):
        for script, prefix, marker, _ in SCRIPTS:
            with self.subTest(script=script):
                self.make_out(marker)
                # A mount beside OUT_DIR, of a name it starts with, isn't in it.
                r, calls = self.run_fn(script, prefix, "remove_old_out; echo removed",
                                       f'MOUNTED=("{self.out}-other" "{self.t}")')
                self.assertEqual((r.returncode, r.stdout), (0, "removed\n"), r.stderr)
                self.assertIn(f"rm -rf --one-file-system {self.out}", calls)

    def test_a_mount_left_in_out_dir_refuses_the_rerun(self):
        for script, prefix, marker, _ in SCRIPTS:
            for left in ("work/kmod/root/dev", "rootfs/proc", "a dir/dev", ""):
                with self.subTest(script=script, left=left):
                    self.make_out(marker)
                    m = f"{self.out}/{left}" if left else str(self.out)
                    r, calls = self.run_fn(script, prefix, "remove_old_out; echo removed", f'MOUNTED=("{m}")')
                    self.assertEqual(r.returncode, 1, r.stdout)
                    self.assertIn(f"{prefix}: {self.out} still has mounts from an earlier run", r.stderr)
                    self.assertIn(m, r.stderr)
                    self.assertFalse([c for c in calls if c.startswith("rm ")], calls)

    def test_no_findmnt_answer_refuses_too(self):
        for script, prefix, marker, _ in SCRIPTS:
            with self.subTest(script=script):
                self.make_out(marker)
                r, calls = self.run_fn(script, prefix, "FINDMNT_FAILS=1; remove_old_out; echo removed")
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn("can't list the mounts", r.stderr)
                self.assertFalse([c for c in calls if c.startswith("rm ")], calls)

    def test_an_out_dir_of_another_maker_is_refused(self):
        for script, prefix, _, _ in SCRIPTS:
            with self.subTest(script=script):
                self.out.mkdir(exist_ok=True)
                r, calls = self.run_fn(script, prefix, "remove_old_out; echo removed")
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn("exists and was not made by this script", r.stderr)
                self.assertFalse([c for c in calls if c.startswith("rm ")], calls)

    def test_the_scripts_remove_out_dir_only_so(self):
        for script, _, _, _ in SCRIPTS:
            with self.subTest(script=script):
                text = (STICK / script).read_text()
                self.assertNotIn('rm -rf "$OUT"', text)
                self.assertNotIn("rm -rf $OUT", text)
                # Called once, before OUT_DIR is made again.
                self.assertEqual(text.count("\nremove_old_out\n"), 1)
                self.assertLess(text.index("\nremove_old_out\n"), text.index('mkdir -p "$OUT"'))
                self.assertRegex(text, r"for c in [^\n]*\bfindmnt\b[^\n]*\bmountpoint\b")

    # --- cleanup ------------------------------------------------------------------------

    def cleanup_run(self, script, prefix, mounts, mounted, busy=None, nolazy=()):
        setup = ("mounts=(" + " ".join(f'"{m}"' for m in mounts) + ")\n"
                 + "MOUNTED=(" + " ".join(f'"{m}"' for m in mounted) + ")\n"
                 + "".join(f'BUSY["{k}"]={v}\n' for k, v in (busy or {}).items())
                 + "".join(f'NOLAZY["{k}"]=1\n' for k in nolazy))
        return self.run_fn(script, prefix,
                           'rc=0; cleanup || rc=$?; echo "rc=$rc left=${MOUNTED[*]} mounts=${#mounts[@]}"', setup)

    def test_cleanup_retries_a_busy_mount_innermost_first(self):
        for script, prefix, _, flag in SCRIPTS:
            with self.subTest(script=script):
                root, dev = f"{self.out}/work/merged", f"{self.out}/work/merged/dev"
                r, calls = self.cleanup_run(script, prefix, [root, dev], [root, dev], busy={dev: 2})
                self.assertEqual(r.stdout, "rc=0 left= mounts=0\n", r.stderr)
                um = [c for c in calls if c.startswith("umount")]
                f = f"umount {flag} -- " if flag else "umount -- "
                self.assertEqual(um, [f + dev] * 3 + [f + root])
                self.assertEqual(calls.count("sleep 1"), 2)
                self.assertNotIn("lazily", r.stderr)

    def test_cleanup_unmounts_lazily_as_the_last_resort(self):
        for script, prefix, _, flag in SCRIPTS:
            with self.subTest(script=script):
                root, dev = f"{self.out}/work/merged", f"{self.out}/work/merged/dev"
                r, calls = self.cleanup_run(script, prefix, [root, dev], [root, dev], busy={dev: -1})
                self.assertEqual(r.stdout, "rc=0 left= mounts=0\n", r.stderr)
                um = [c for c in calls if c.startswith("umount")]
                f = f"umount {flag} -- " if flag else "umount -- "
                lz = f"umount {flag} -l -- " if flag else "umount -l -- "
                self.assertEqual(um, [f + dev] * 5 + [lz + dev, f + root])
                self.assertIn(f"{prefix}: {dev} is still busy: unmounting it lazily", r.stderr)

    def test_cleanup_says_what_is_still_mounted(self):
        for script, prefix, _, _ in SCRIPTS:
            with self.subTest(script=script):
                root, dev = f"{self.out}/work/merged", f"{self.out}/work/merged/dev"
                # One it can't detach, and one a package script mounted that it never knew of.
                extra = f"{self.out}/work/merged/proc/sys/fs/binfmt_misc"
                r, _ = self.cleanup_run(script, prefix, [root, dev], [root, dev, extra],
                                        busy={dev: -1}, nolazy=[dev])
                self.assertEqual(r.stdout.split()[0], "rc=1", r.stderr)
                self.assertIn(f"{prefix}: still mounted in {self.out} (unmount them by hand", r.stderr)
                self.assertIn(f"  {dev}\n", r.stderr)
                self.assertIn(f"  {extra}\n", r.stderr)

    def test_cleanup_skips_what_is_no_longer_mounted(self):
        # (slim's umount -R of a parent takes its children with it.)
        for script, prefix, _, _ in SCRIPTS:
            with self.subTest(script=script):
                root, dev = f"{self.out}/rootfs", f"{self.out}/rootfs/dev"
                r, calls = self.cleanup_run(script, prefix, [root, dev], [root])
                self.assertEqual(r.stdout, "rc=0 left= mounts=0\n", r.stderr)
                self.assertEqual([c for c in calls if c.startswith("umount")][-1].split()[-1], root)
                self.assertNotIn(dev, " ".join(calls))

    def test_slim_dies_before_mksquashfs_with_a_mount_left(self):
        text = (STICK / "slim-base-layer.sh").read_text()
        self.assertIn('\ntrap - EXIT\ncleanup || die "mounts are left in $OUT"\n', text)
        self.assertLess(text.index('cleanup || die "mounts are left in $OUT"'),
                        text.index('mksquashfs "$ROOT"'))


if __name__ == "__main__":
    unittest.main()
