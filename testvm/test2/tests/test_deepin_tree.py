"""deepin 25's root from its layers (docs/design/deepin.md): ostree_paths.py's
"deepin" on fake trees of run 6's shape, vm-chroot's composition of one (for
real, in a user namespace, where the host allows it), vm-mount's and
compare.py's wiring.  No VM, no root."""

import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTVM = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TESTVM))
import ostree_paths as OP  # noqa: E402

A, B = "09d7" * 16 + ".0", "9f25" * 16 + ".0"           # the default, the rollback
BASE1, BASE2 = "8ce1" * 16 + ".1", "8ce1" * 16 + ".2"   # one commit's two checkouts
DATA, OVER, BASES = OP.DEEPIN_DATA, OP.DEEPIN_OVERLAYS, OP.DEEPIN_BASES
LAYER = "a769c2cac15c142a"
FSTAB = """# /etc/fstab
UUID=r\t/\text4\trw,relatime\t0 1
UUID=p\t/persistent\text4\trw,relatime\t0 2
UUID=b\t/boot\text4\trw,relatime\t0 2
UUID=89CF-0F4A\t/boot/efi\tvfat\trw,noauto,x-systemd.automount\t0 2
/persistent/home /home none defaults,bind 0 0
"""


def put(p: Path, text: str) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


def deepin(root: Path) -> None:
    """Roota and _dde_data as run 6's settled boot left them, in small."""
    for d in ("usr", "opt", "etc", "var", "home", "root", "boot", "dev", "proc", "sys", "run", "tmp", "sysroot"):
        (root / d).mkdir()
    put(root / "etc/fstab", FSTAB)
    (root / "bin").symlink_to("usr/bin")
    for ext, base, cfg in ((A, BASE1, f"# made by deepin-immutable-ctl\nupper={LAYER}\n lower = default \nopt_upper=\n"),
                           (B, BASE2, "upper=default\nlower=none\n")):
        own = root / DATA / ext
        put(own / "checkout/usr/share/deepin-immutable-ctl/state/ostree-parent", base + "\n")
        put(own / "checkout/usr/share/own", "own\n")
        put(own / "checkout/etc/which", "own\n")
        (own / "checkout/opt").mkdir()
        (own / "config").write_text(cfg)
        put(root / BASES / base / "usr/share/which", "base\n")
        put(root / BASES / base / "etc/which", "base\n")
        put(root / BASES / base / "etc/base", "base\n")
        (root / BASES / base / "opt").mkdir()
        for d in ("usr", "opt", "etc"):
            (root / OVER / ext / f"{d}-upper").mkdir(parents=True)
            (root / OVER / ext / f"{d}-work").mkdir()
    put(root / OVER / A / "usr-upper/share/which", "lower layer\n")
    for d in ("usr/local", "opt", "etc"):
        (root / OVER / f"layer-{LAYER}" / d).mkdir(parents=True)
    put(root / OVER / f"layer-{LAYER}/etc/fstab", FSTAB)
    put(root / OVER / f"layer-{LAYER}/usr/share/top", "upper layer\n")
    (root / DATA / "status.list").write_text(f"{A}\n{B}\nexpired:{'7' * 64}.0\nnote:x\n")
    (root / OVER / B / "var-upper").mkdir()
    put(root / "persistent/var/usrlocal/share/mine", "mine\n")
    for d in ("home/user", "root"):
        (root / "persistent" / d).mkdir(parents=True)
    (root / "persistent/ostree/deploy/deepin").mkdir(parents=True)
    (root / "persistent/ostree/deploy/deepin/var").symlink_to("../../../var")


class Tree(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="t2-deepin-tree-"))
        self.addCleanup(shutil.rmtree, self.root, True)
        deepin(self.root)


class Layers(Tree):
    def test_the_default_deployment(self):
        s = OP.deepin_layers(str(self.root))
        self.assertEqual((s["deployment"], s["base"], s["var"], s["var_upper"]), (A, f"{BASES}/{BASE1}", "persistent/var", None))
        # As x13's and run 6's findmnt show /usr: the layer on top, then the
        # deployment's own upper, its files, its base.
        self.assertEqual(s["usr"], {"upper": f"{OVER}/layer-{LAYER}/usr", "work": f"{OVER}/{A}/usr-work", "redirect": True,
                                    "lower": [f"{OVER}/{A}/usr-upper", f"{DATA}/{A}/checkout/usr", f"{BASES}/{BASE1}/usr"]})
        self.assertEqual(s["opt"]["upper"], f"{OVER}/layer-{LAYER}/opt")     # opt_upper says nothing: upper's

    def test_the_rollback(self):
        s = OP.deepin_layers(str(self.root), B)
        self.assertEqual(s["etc"], {"upper": f"{OVER}/{B}/etc-upper", "work": f"{OVER}/{B}/etc-work", "redirect": True,
                                    "lower": [f"{DATA}/{B}/checkout/etc", f"{BASES}/{BASE2}/etc"]})
        self.assertEqual((s["var"], s["var_upper"], s["var_work"]), ("persistent/var", f"{OVER}/{B}/var-upper", f"{OVER}/{B}/var-work"))

    def test_other_references(self):
        cfg = self.root / DATA / A / "config"
        cfg.write_text(f"upper=default\nlower=default:{B}\nopt_upper=shared\nopt_lower=none\n")
        s = OP.deepin_layers(str(self.root))
        self.assertEqual(s["usr"]["lower"][0], f"{OVER}/{B}/usr-upper")
        self.assertEqual((s["opt"]["upper"], s["opt"]["lower"][0]), (f"{OVER}/layer-shared/opt", f"{DATA}/{A}/checkout/opt"))
        cfg.unlink()
        self.assertEqual(OP.deepin_layers(str(self.root))["usr"]["upper"], f"{OVER}/{A}/usr-upper")

    def test_a_shared_opt_without_redirects(self):
        for a, b, want in (("", "", True), ("opt_shared_across_deploys=true\nsupport_redirect_dir=true\n",) * 2 + (True,),
                           ("opt_shared_across_deploys=true\nsupport_redirect_dir=true\n", "opt_shared_across_deploys=true\n", False),
                           ("", "opt_shared_across_deploys=true\n", True)):
            (self.root / DATA / A / "config").write_text("upper=default\n" + a)
            (self.root / DATA / B / "config").write_text("upper=default\n" + b)
            s = OP.deepin_layers(str(self.root))
            self.assertEqual((s["opt"]["redirect"], s["usr"]["redirect"]), (want, True))

    def test_the_old_var(self):
        old = self.root / "persistent/ostree/deploy/deepin/var"
        old.unlink()
        self.assertEqual(OP.deepin_layers(str(self.root))["var"], "persistent/var")
        old.mkdir()         # both real: the initramfs couldn't move it, and takes the old one
        self.assertEqual(OP.deepin_layers(str(self.root))["var"], "persistent/ostree/deploy/deepin/var")

    def test_refusals(self):
        cfg, status = self.root / DATA / A / "config", self.root / DATA / "status.list"
        for text in ("upper=../x\n", "upper=a/b\n", "lower=default:..\n", "upper=none\n", "upper=x y\n", "upper=default\nlower=default\n"):
            cfg.write_text(text)
            with self.assertRaises(ValueError, msg=text):
                OP.deepin_layers(str(self.root))
        cfg.write_text("")
        OP.deepin_layers(str(self.root))
        for bad in ("../../etc", "x" * 64 + ".0"):
            with self.assertRaises(ValueError):
                OP.deepin_layers(str(self.root), bad)
        shutil.rmtree(self.root / BASES / BASE1)
        with self.assertRaises(ValueError):
            OP.deepin_layers(str(self.root))
        status.write_text("expired:x\n")
        with self.assertRaises(ValueError):
            OP.deepin_layers(str(self.root))

    def test_cli(self):
        def cli(*a):
            return subprocess.run([sys.executable, "-I", str(TESTVM / "ostree_paths.py"), *a], capture_output=True, text=True)
        r = cli("deepin", str(self.root))
        lines = r.stdout.splitlines()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(lines[:2], [f"deployment {A}", f"base {BASES}/{BASE1}"])
        self.assertIn(f"usr lower {OVER}/{A}/usr-upper {DATA}/{A}/checkout/usr {BASES}/{BASE1}/usr", lines)
        self.assertEqual(lines[-1], "var persistent/var")
        self.assertIn(f"var upper {OVER}/{B}/var-upper", cli("deepin", str(self.root), B).stdout.splitlines())
        shutil.rmtree(self.root / "persistent")
        r = cli("deepin", str(self.root))
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn("names no deployment", r.stderr)

    def test_it_is_no_ostree_default(self):
        """Two base deployments and no BLS entries: the ostree tools' question
        has no answer here, as before."""
        self.assertIsNone(OP.default_deployment(str(self.root)))
        self.assertTrue(OP.is_deepin(str(self.root)))
        shutil.rmtree(self.root / "persistent")
        self.assertFalse(OP.is_deepin(str(self.root)))


# In a namespace of its own: the fake's two filesystems are tmpfs mounts (an
# overlay's upper needs one with trusted or user xattrs; findmnt needs mount
# points), vm-chroot runs from there.  SHOW replaces chroot: it has no programs
# of the guest's to run, so it looks from outside, where chroot would be.
SHOW = r'''#!/bin/sh
m=$1; shift; cd "$m" || exit 1
for f in usr/share/which usr/share/top usr/share/own etc/which etc/base usr/local/share/mine; do echo "$f: $(cat "$f" 2>&1)"; done
[ -d home/user ] && echo "home: bound"
touch usr/new 2>/dev/null && echo "usr: writable"
touch ostree/new 2>/dev/null && echo "ostree: writable"
touch persistent/ostree/new 2>/dev/null && echo "persistent/ostree: writable"
echo edited >etc/which 2>/dev/null && echo "etc: writable"
exit 0
'''

# An unprivileged overlay may not ask for redirect_dir (it is of trusted
# xattrs): it is taken out, and noted.  Nor may it bind the host's /proc, /sys
# and /dev alone, so those are bound on themselves.
MOUNT = r"""#!/bin/bash
a=()
case "$1 $2" in "--bind /proc" | "--bind /sys" | "--bind /dev" | "--bind /dev/pts") set -- --bind "$3" "$3" ;; esac
for x in "$@"; do
    [[ $x != *,redirect_dir=* ]] || { echo "${x##*/}" >>"$REDIRECTS"; x=${x%,redirect_dir=*}; }
    a+=("$x")
done
exec REAL "${a[@]}"
"""


class Chroot(Tree):
    def compose(self, ro):
        with tempfile.TemporaryDirectory() as d:
            put(Path(d) / "bin/chroot", SHOW)
            put(Path(d) / "bin/mount", MOUNT.replace("REAL", shutil.which("mount")))
            for f in ("chroot", "mount"):
                (Path(d) / "bin" / f).chmod(0o755)
            opt = "mount -o remount,bind,ro m; mount -o remount,bind,ro m/persistent;" if ro else ""
            script = f"""set -e
cd {d}; mkdir m; mount -t tmpfs x m; mkdir m/persistent; mount -t tmpfs y m/persistent
(cd {self.root} && tar -c --exclude=./persistent .) | tar -x -C m
(cd {self.root}/persistent && tar -c .) | tar -x -C m/persistent
mkdir -p m/dev/pts
{opt}
export REDIRECTS={d}/redirects
PATH={d}/bin:$PATH bash {TESTVM}/vm-chroot {d}/m true
echo "left: $(findmnt -R -n -l -o TARGET {d}/m | wc -l)"
echo "redirects: $(sed 's/.*,redirect_dir=//' redirects | tr '\\n' ' ')"
echo "upper: $(cat m/{OVER}/layer-{LAYER}/etc/which 2>/dev/null)"
"""
            return subprocess.run(["unshare", "-Urm", "bash", "-c", script], capture_output=True, text=True, timeout=60)

    def setUp(self):
        super().setUp()
        with tempfile.TemporaryDirectory() as d:
            r = subprocess.run(["unshare", "-Urm", "sh", "-c", f"cd {d} && mount -t tmpfs x . && mkdir l u w m && "
                                "mount -t overlay o -o lowerdir=l,upperdir=u,workdir=w m"], capture_output=True, text=True) \
                if shutil.which("unshare") else None
        if r is None or r.returncode:
            self.skipTest(f"no overlay in a user namespace here: {r.stderr.strip() if r else 'no unshare'}")

    LAYERED = ["usr/share/which: lower layer", "usr/share/top: upper layer", "usr/share/own: own", "etc/which: own", "etc/base: base",
               "usr/local/share/mine: mine", "home: bound"]

    def test_read_write(self):
        r = self.compose(ro=False)
        self.assertEqual(r.returncode, 0, r.stderr)
        # /usr and the repositories stay read-only; /etc's writes are the guest's, in its upper.
        self.assertEqual(r.stdout.splitlines(), [*self.LAYERED, "etc: writable", "left: 2", "redirects: on on on ", "upper: edited"], r.stderr)

    def test_read_only(self):
        r = self.compose(ro=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [*self.LAYERED, "left: 2", "redirects: follow follow follow ", "upper: "], r.stderr)


class Wiring(Tree):
    def test_parse(self):
        for f in ("vm-mount", "vm-chroot"):
            r = subprocess.run(["bash", "-n", str(TESTVM / f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_vm_mount_takes_the_fstabs_filesystems_and_the_esp(self):
        """vm-mount's own fstab loop, over stubs, on deepin's fstab and on
        another system's with a noauto and a bind line."""
        t = (TESTVM / "vm-mount").read_text()
        loop = t[t.index('root_spec=$(awk '):t.index("if [[ -n $deepin ]]; then\n    for t in persistent")]
        line = next(x for x in t.splitlines() if x.startswith("fstab_line() {"))

        def run(root):
            r = subprocess.run(["bash", "-c", f"""set -euo pipefail
mp={root} root=/dev/r fstab_file={root}/etc/fstab legacy_root= ostree_dep=
{line}
subvol_opts() {{ cat >/dev/null; }}
guest_file() {{ [[ -f $1$2 ]] && echo "$1$2"; }}
resolve() {{ [[ $1 == UUID=* ]] && echo "/dev/${{1#UUID=}}"; }}
mount_fs() {{ echo "$1 ${{2#"$mp"}}"; }}
{loop}echo "deepin=$deepin"
"""], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.splitlines(), r.stderr
        self.assertEqual(run(self.root), (["/dev/b /boot", "/dev/p /persistent", "/dev/89CF-0F4A /boot/efi", "deepin=yes"], ""))
        shutil.rmtree(self.root / "ostree")
        out, err = run(self.root)
        self.assertEqual(out, ["/dev/b /boot", "/dev/p /persistent", "deepin="])
        self.assertIn("skipping /home", err)

    def test_compare(self):
        with mock.patch.object(sys, "argv", ["compare.py"]):
            spec = importlib.util.spec_from_file_location("compare_under_deepin_test", TESTVM / "compare/compare.py")
            C = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(C)
        self.assertTrue(C.deepin(self.root))
        self.assertFalse(C.rootless(self.root))
        self.assertEqual(C.tools_root(self.root), self.root / BASES / BASE1)
        (self.root / BASES / BASE1 / "sysroot").mkdir()
        (self.root / BASES / BASE1 / "mnt").symlink_to("var/mnt")
        self.assertEqual(C.bind_point(C.tools_root(self.root)), "sysroot")
        # Roota's fstab, not a deployment's (which has none).
        self.assertIn("noauto", C.fstab_options(self.root)["/boot/efi"])
        (self.root / DATA / "status.list").write_text("")
        with self.assertRaises(SystemExit):
            C.tools_root(self.root)
        # Any other root with an /etc is its own.
        shutil.rmtree(self.root / "persistent")
        self.assertEqual(C.tools_root(self.root), self.root)


if __name__ == "__main__":
    unittest.main()
