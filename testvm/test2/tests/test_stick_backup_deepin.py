"""bko-stick-backup on a switched-off deepin 25 (docs/design/deepin.md), whose
root partition has no os-release and whose /usr, /etc and /opt are layers on
two filesystems: which path its disks take, what names the machine, and which
folders may be left out.  bko-stick-lib's functions and bko-stick-backup's
blocks run alone, against a tree laid out as x13's and fakes for bko-holt,
lsblk and mount; nothing here can reach a disk.  Each test that has a deepin
has a plain system beside it, which must go on as before."""

import json
import os
import re
import shutil
import stat
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402  (skips as root)
import shtools  # noqa: E402

# bko-stick-backup runs on the rescue image with GNU's du --block-size=1 (BSD's has no
# --block-size).  On a Mac, Homebrew's gdu first.
shtools.gnu_first("du")

BASH, SCRIPT, exe, function = stacks.BASH, stacks.SCRIPT, stacks.exe, stacks.function
RW1A = stacks.BIN / "bko-realworld-1a"
BASH4 = bool(BASH) and subprocess.run([BASH, "-c", "((BASH_VERSINFO[0] >= 4))"]).returncode == 0

EXT = "09d731ac2630ab9a03bc35dc245413e639c5b4db38e75457255ed8e732e5f53d.0"
BASE = "8ce136004ec55186c3da1bf2122cbdc81e97b91a28f663656604a59565338bcb.1"
UPPER = "persistent/overlay/data/layer-a769c2cac15c142a"
LOWER = f"persistent/overlay/data/{EXT}"
CHECKOUT = f"persistent/ostree/data/{EXT}/checkout"
DEPLOY = f"ostree/deploy/deepin/deploy/{BASE}"
VIEW = [{"at": d, "dirs": [f"{UPPER}/{d}", f"{LOWER}/{d}-upper", f"{CHECKOUT}/{d}", f"{DEPLOY}/{d}"]}
        for d in ("usr", "etc", "opt")]
VIEW += [{"at": d, "dirs": [f"persistent/{d}"]} for d in ("var", "home", "root")]
LIVE_ID, RAW_ID = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90", "ffffffff-0000-4000-8000-000000000000"


def fake_blockdev(t):
    """blockdev --getro/--setro/--setrw DEV, each device's flag a file in
    T/ro, every call in T/blockdev.calls."""
    (Path(t) / "ro").mkdir(exist_ok=True)
    return f"""#!/bin/bash
echo "$*" >>{t}/blockdev.calls
f={t}/ro/${{2//\\//_}}
case $1 in
--getro) [[ -e $f ]] && echo 1 || echo 0 ;;
--setro) touch "$f" ;;
--setrw) rm -f "$f" ;;
*) exit 1 ;;
esac
"""


def put(root, files):
    for rel, text in files.items():
        p = Path(root) / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(text, tuple):
            os.symlink(text[0], p)
        else:
            p.write_text(text)


def deepin(root):
    """x13's tree, both filesystems and /boot mounted.  The raw root's
    hostname and install-id are there to catch a read that misses the layers."""
    root = Path(root)
    put(root, {
        "etc/fstab": "UUID=RA / ext4 rw 0 1\n", "etc/lsb-release": "", "etc/hostname": "raw-root\n",
        "var/lib/backotter/install-id": RAW_ID + "\n",
        f"{DEPLOY}/usr/lib/os-release": 'ID=deepin\nPRETTY_NAME="Deepin the base"\n',
        f"{DEPLOY}/etc/hostname": "the-base\n",
        f"{CHECKOUT}/usr/lib/os-release": 'ID=deepin\nPRETTY_NAME="Deepin 25"\nVERSION_ID="25"\n',
        f"{CHECKOUT}/etc/os-release": ("../usr/lib/os-release",),
        f"{CHECKOUT}/etc/hostname": "the-checkout\n",
        f"{UPPER}/etc/hostname": "x13-deepin\n",
        "persistent/ostree/data/status.list": EXT + "\n",
        "persistent/var/lib/backotter/install-id": LIVE_ID + "\n",
        "persistent/home/ada/a-file": "x" * 5000, "persistent/home/bob/b-file": "y",
        "boot/grub/grub.cfg": "", "srv/data/f": "z"})
    for d in ("usr", "opt", "home", "root", f"{UPPER}/usr", f"{UPPER}/opt", f"{LOWER}/usr-upper",
              f"{LOWER}/etc-upper", f"{DEPLOY}/opt", "persistent/root"):
        (root / d).mkdir(parents=True, exist_ok=True)


def plain(root, install_id=True):
    put(root, {"etc/fstab": "UUID=RA / ext4 rw 0 1\n", "usr/lib/os-release": 'ID=ubuntu\nPRETTY_NAME="Ubuntu 26.04"\n',
               "etc/os-release": ("../usr/lib/os-release",), "etc/hostname": "lovelace\n", "home/ada/f": "x",
               "srv/data/f": "z", "opt/app/f": "z", "ostree/f": "a user's own", "var/log/f": "z"})
    if install_id:
        put(root, {"var/lib/backotter/install-id": RAW_ID + "\n"})


def blocks():
    """bko-stick-backup's fork between the two paths, and its block that names the machine."""
    t = SCRIPT.read_text()
    fork = re.search(r"^if stacked_disks; then\n.*?^fi\n", t, re.M | re.S)
    names = re.search(r"^# What names the system.*?^say \"machine: [^\n]*\n", t, re.M | re.S)
    assert fork and names, "bko-stick-backup's source blocks moved"
    return fork.group(0), names.group(0)


class Base(stacks.LibBase):

    def setUp(self):
        super().setUp()
        self.src = self.t / "src"
        self.state = self.t / "source.json"
        t = SCRIPT.read_text()
        self.funcs = "".join(function(t, n) for n in ("resolve_in_src", "in_src", "open_stacked"))
        self.globals = f"SOURCE_STATE={self.state} DEEPIN=no SRC_VIEW= STACKED=no DEGRADED=()\n"

    def write_state(self, **over):
        d = {"format": "bko-holt-source-state", "schema": 1, "altroot": str(self.src), "view": VIEW, "steps": []}
        d.update(over)
        self.state.write_text(json.dumps({k: v for k, v in d.items() if v is not None}))

    def go(self, snippet):
        r = self.run_bash(self.globals + self.funcs + snippet)
        return r.stdout, r.stdout + r.stderr


@unittest.skipUnless(BASH, "needs bash")
class Found(Base):
    """Which path the disks take."""

    def is_deepin(self):
        return "YES" in self.run_bash('deepin_root "$SRC" && echo YES').stdout

    def test_deepin_root(self):
        deepin(self.src)
        self.assertTrue(self.is_deepin())
        os.unlink(self.src / "etc/fstab")
        self.assertFalse(self.is_deepin())

    def test_each_directory_is_needed_and_is_no_link(self):
        for d in ("persistent", "ostree/deploy/deepin/deploy", "ostree"):
            with self.subTest(d):
                shutil.rmtree(self.src, True)
                deepin(self.src)
                os.rename(self.src / d, self.t / "away")
                self.assertFalse(self.is_deepin())
                os.symlink(self.t / "away", self.src / d)
                self.assertFalse(self.is_deepin())
                shutil.rmtree(self.t / "away")

    def test_other_ostree_systems_are_not_deepin(self):
        plain(self.src)
        self.assertFalse(self.is_deepin())
        os.unlink(self.src / "ostree/f")
        (self.src / "ostree/deploy/fedora/deploy").mkdir(parents=True)
        (self.src / "persistent").mkdir()
        self.assertFalse(self.is_deepin())

    def disks(self, *parts):
        """/dev/vda with an ext4 partition for each tree of PARTS."""
        rows = "".join(f"/dev/vda{i} part ext4\n" for i, _ in enumerate(parts, 1))
        exe(self.t / "bin" / "lsblk", f"""#!/bin/bash
case "$*" in
"-nro FSTYPE /dev/vda") printf 'ext4\\n%.0s' {' '.join('x' for _ in parts)} ;;
"-dno FSTYPE /dev/vda") ;;
"-lnpo NAME,TYPE,FSTYPE /dev/vda") printf '%s' '{rows}' ;;
*) exit 1 ;;
esac
""")
        for i, make in enumerate(parts, 1):
            (self.t / f"vda{i}").mkdir()
            make(self.t / f"vda{i}")
        exe(self.t / "bin" / "mount", f'#!/bin/bash\necho "mount $*" >>{self.t}/mounts\nln -s {self.t}/"${{5##*/}}" "$6"\n')
        exe(self.t / "bin" / "umount", '#!/bin/bash\nrm "$1"\n')
        # find_roots sets each partition read-only for its probe (ro_guard),
        # and writable again after; nothing here is mounted anywhere else.
        exe(self.t / "bin" / "findmnt", "#!/bin/bash\nexit 1\n")
        exe(self.t / "bin" / "blockdev", fake_blockdev(self.t))

    def fork(self):
        """The fork, its two ends faked: what it went on to."""
        self.funcs = "".join(f'{n}() {{ echo "CALL {n} $*"; }}\n' for n in
                             ("open_stacked", "mount_installed", "refuse_unmounted", "release_src"))
        self.funcs += "unmounted_esps() { return 1; }\nrun() { :; }\n"
        out, all_ = self.go("INTERNAL=(vda)\n" + blocks()[0] + 'echo "WHAT=[$STACK_WHAT] ROOT=${ROOT:-}"')
        return [x for x in out.splitlines() if x.startswith("CALL")], all_

    def test_an_unencrypted_deepin_goes_through_source_open(self):
        self.disks(lambda p: put(p, {"grub/grub.cfg": ""}), deepin, lambda p: put(p, {"home/ada/f": ""}))
        calls, out = self.fork()
        self.assertEqual(calls, ["CALL open_stacked "], out)
        self.assertIn("/dev/vda2: deepin 25's immutable system", out)
        self.assertIn("WHAT=[a deepin 25, its system in layers on two filesystems]", out)

    def test_a_plain_system_keeps_its_path(self):
        self.disks(plain, lambda p: put(p, {"f": ""}))
        calls, out = self.fork()
        self.assertEqual([c.split()[1] for c in calls], ["mount_installed", "refuse_unmounted"], out)
        self.assertIn("WHAT=[] ROOT=/dev/vda1", out)
        # Looked in through a read-only loop device: refuse_dirty comes later (audit 2026-12-22).
        looks = (self.t / "mounts").read_text().splitlines()
        self.assertEqual([x.split()[4] for x in looks], ["ro,noload,loop"] * 2)

    def test_no_system_and_two_stop_as_before(self):
        self.disks(lambda p: put(p, {"f": ""}))
        self.assertIn("REASON=no installed Linux was found on this PC's internal disks", self.fork()[1])

    def test_two_plain_systems(self):
        self.disks(plain, plain)
        self.assertIn("REASON=more than one installed system was found on this PC's internal disks (/dev/vda1 /dev/vda2)", self.fork()[1])

    def test_deepin_beside_another_system_is_source_opens_to_refuse(self):
        self.disks(plain, deepin)
        self.assertEqual(self.fork()[0], ["CALL open_stacked "])


@unittest.skipUnless(BASH, "needs bash")
class View(Base):
    """bko-holt source open's state file, and what is read through it."""

    def view(self):
        out, all_ = self.go('v=$(source_view) && echo "OK $v" || echo "NO $v"')
        return out.split("REASON=")[0].strip(), all_

    def test_read(self):
        self.write_state()
        out, all_ = self.view()
        self.assertTrue(out.startswith("OK "), all_)
        self.assertEqual(json.loads(out[3:]), {v["at"]: v["dirs"] for v in VIEW})

    def test_refused(self):
        self.assertIn("NO ", self.view()[0])
        for over, why in (({"altroot": "/mnt/other"}, "is not the state of what is open"),
                          ({"view": None}, "has nothing of /usr, /etc, /var"),
                          ({"view": VIEW[:3]}, "has nothing of /var"),
                          ({"view": VIEW + [{"at": "srv", "dirs": ["../../etc"]}]}, "not a plain one"),
                          ({"view": VIEW + [{"at": "srv"}]}, "dirs")):
            with self.subTest(why):
                self.write_state(**over)
                out, all_ = self.view()
                self.assertTrue(out.startswith("NO "), all_)
                self.assertIn(why, out)

    def resolve(self, *paths, view=True):
        self.write_state()
        v = "SRC_VIEW=$(source_view); " if view else ""
        out, _ = self.go(v + "printf '%s\\n' " + " ".join(paths) + " | resolve_in_src")
        return out.split("REASON=")[0].split()

    def test_through_the_layers(self):
        deepin(self.src)
        self.assertEqual(self.resolve("/etc/hostname", "/etc/os-release", "/home/ada", "/home", "/var/lib/x",
                                      "/persistent/home/bob", "/srv/data", "/boot"),
                         [f"/{UPPER}/etc/hostname", f"/{CHECKOUT}/usr/lib/os-release", "/persistent/home/ada",
                          "/persistent/home", "/persistent/var/lib/x", "/persistent/home/bob", "/srv/data", "/boot"])

    def test_without_a_view_as_before(self):
        plain(self.src)
        os.rename(self.src / "home", self.src / "srv/home")
        os.symlink("/srv/home", self.src / "home")
        self.assertEqual(self.resolve("/etc/os-release", "/home/ada", "/var/lib/x", "/a/../srv", view=False),
                         ["/usr/lib/os-release", "/srv/home/ada", "/var/lib/x", "/srv"])

    def test_a_whiteout_hides_the_layers_below(self):
        deepin(self.src)
        os.unlink(self.src / UPPER / "etc/hostname")
        try:
            os.mknod(self.src / UPPER / "etc/hostname", stat.S_IFCHR | 0o600, os.makedev(0, 0))
        except OSError:
            self.skipTest("no whiteout can be made here")
        self.write_state()
        out, all_ = self.go('SRC_VIEW=$(source_view); echo "GOT [$(in_src /etc/hostname)]"')
        self.assertIn("GOT []", out, all_)

    def test_an_opaque_directory_hides_the_layers_below(self):
        # trusted.* needs root: Python's getxattr answers for it.
        deepin(self.src)
        (self.src / UPPER / "usr/lib").mkdir()
        site = self.t / "site"
        put(site, {"sitecustomize.py": "import os\ndef getxattr(p, n, **k):\n"
                                       f"    if n == 'trusted.overlay.opaque' and str(p).endswith('{UPPER}/usr/lib'):\n"
                                       "        return b'y'\n    raise OSError(61, 'none')\nos.getxattr = getxattr\n"})
        self.write_state()
        get = 'SRC_VIEW=$(source_view); echo "GOT [$(in_src /usr/lib/os-release)]"'
        self.assertIn(f"GOT [{self.src}/{CHECKOUT}/usr/lib/os-release]", self.go(get)[0])
        self.assertIn("GOT []", self.go(f"export PYTHONPATH={site}\n" + get)[0])


@unittest.skipUnless(BASH, "needs bash")
class Names(Base):
    """The machine's name, OS and folder: what the running system would give."""

    def names(self, opened=True):
        # open_stacked itself, with bko-holt's open and its document faked.
        fakes = ('open_source() { SRC_ROOT=/dev/vda4; }\nsource_doc() { :; }\nesp_copies_dir() { :; }\n'
                 'run() { :; }\n')
        exe(self.t / "bin" / "blkid", "#!/bin/bash\necho 1234-abcd\n")
        out, all_ = self.go(fakes + ("open_stacked\n" if opened else "ROOT=/dev/vda4\n") + blocks()[1] +
                            'echo "DEEPIN=$DEEPIN VIEW=${SRC_VIEW:+yes}"')
        m = re.search(r"machine: (.*)", out)
        return m and m.group(1), all_

    def test_deepin(self):
        deepin(self.src)
        self.write_state()
        got, out = self.names()
        self.assertEqual(got, f"x13-deepin, Deepin 25, folder {LIVE_ID}", out)
        self.assertIn("DEEPIN=yes VIEW=yes", out)

    def test_deepin_without_an_install_id(self):
        # Not the one in the raw root's own /var, which the running system
        # never sees.
        deepin(self.src)
        os.unlink(self.src / "persistent/var/lib/backotter/install-id")
        self.write_state()
        self.assertEqual(self.names()[0], "x13-deepin, Deepin 25, folder root-1234-abcd")

    def test_deepin_whose_layers_are_not_said_stops(self):
        deepin(self.src)
        self.write_state(view=None)
        got, out = self.names()
        self.assertIsNone(got)
        self.assertIn("REASON=this deepin's /usr, /etc and /var are in layers", out)

    def test_plain_systems_as_before(self):
        plain(self.src)
        for opened in (True, False):    # no state file is read, or needed
            got, out = self.names(opened)
            self.assertEqual(got, f"lovelace, Ubuntu 26.04, folder {RAW_ID}", out)
            self.assertIn("DEEPIN=no VIEW=\n", out)
        shutil.rmtree(self.src)
        plain(self.src, install_id=False)
        os.unlink(self.src / "etc/hostname")
        self.assertEqual(self.names()[0], "no hostname, Ubuntu 26.04, folder root-1234-abcd")


    def test_os_release_followed_inside_the_source_never_sourced(self):
        # F21: NixOS's absolute chain, resolved in $SRC (the stick's own root
        # has no /etc/static), and a file that would run as shell, read.
        plain(self.src)
        os.unlink(self.src / "etc/os-release")
        put(self.src, {"etc/os-release": ("/etc/static/os-release",), "etc/static": ("/nix/store/abc-etc/etc",),
                       "nix/store/abc-etc/etc/os-release": ("/nix/store/def-os-release",),
                       "nix/store/def-os-release": 'ID=nixos\nPRETTY_NAME="NixOS 26.05 (Yarara)"\n'})
        self.assertEqual(self.names(False)[0], f"lovelace, NixOS 26.05 (Yarara), folder {RAW_ID}")
        pwned = self.t / "pwned"
        os.unlink(self.src / "etc/os-release")
        (self.src / "etc/os-release").write_text(f'touch {pwned}\nPRETTY_NAME="Evil $(touch {pwned})\x1b[2J"\n')
        got, out = self.names(False)
        self.assertFalse(pwned.exists(), out)
        self.assertEqual(got, f"lovelace, Evil $(touch {pwned})[2J, folder {RAW_ID}")
        os.unlink(self.src / "etc/os-release")
        os.unlink(self.src / "usr/lib/os-release")
        self.assertEqual(self.names(False)[0], f"lovelace, unknown, folder {RAW_ID}")

    def test_realworld_1a_reads_it_the_same_way(self):
        line = re.search(r"^os=.*$", RW1A.read_text(), re.M)
        self.assertTrue(line, "bko-realworld-1a's os= line moved")
        self.assertNotRegex(line.group(0), r"\. \"")
        plain(self.src)
        os.unlink(self.src / "etc/os-release")
        put(self.src, {"etc/os-release": ("/usr/lib/os-release",)})
        pwned = self.t / "pwned"
        (self.src / "usr/lib/os-release").write_text(f'PRETTY_NAME="Ubuntu 26.04"\n$(touch {pwned})\n')
        r = self.run_bash(line.group(0) + '\necho "OS=$os"\n')     # bko-stick-lib's in_src and os_pretty
        self.assertIn("OS=Ubuntu 26.04\n", r.stdout, r.stderr)
        self.assertFalse(pwned.exists())


@unittest.skipUnless(BASH4, "needs bash 4")
class LeaveOut(Base):
    """The folders a backup that doesn't fit may leave out."""

    def offered(self, is_deepin, mounts, more=""):
        exe(self.t / "bin" / "findmnt", "#!/bin/bash\nprintf '%s\\n' " + " ".join(f"{self.src}{m}" for m in mounts) + "\n")
        t = SCRIPT.read_text()
        self.funcs += function(t, "candidates") + "declare -A CAND=()\nCAND_DONE=no\n"
        on = "DEEPIN=yes SRC_VIEW=$(source_view)\n" if is_deepin else ""
        out, all_ = self.go(on + 'candidates >/dev/null\nfor p in "${!CAND[@]}"; do echo "CAND $p"; done\n'
                            'echo "HOME=$HOME_REAL"\n' + more)
        return sorted(x[5:] for x in out.splitlines() if x.startswith("CAND ")), all_

    def test_deepin_offers_the_homes_never_the_system(self):
        deepin(self.src)
        self.write_state()
        (self.src / "data").mkdir()
        got, out = self.offered(True, ["", "/persistent", "/boot", "/boot/efi", "/data"])
        self.assertEqual(got, ["/data", "/persistent/home", "/persistent/home/ada", "/persistent/home/bob", "/srv"], out)
        self.assertIn("HOME=/persistent/home", out)

    def test_deepin_exclude_home_is_persistents(self):
        deepin(self.src)
        self.write_state()
        _, out = self.offered(True, [""], "printf '/home/ada\\n/home\\n/var\\n' | resolve_in_src | sed 's/^/ASKED /'")
        self.assertEqual(re.findall("ASKED (.*)", out), ["/persistent/home/ada", "/persistent/home", "/persistent/var"])

    def test_a_plain_system_offers_what_it_did(self):
        # As before, but for /ostree and /var (F7): /var's folders outside
        # /var/lib instead.
        plain(self.src)
        (self.src / "persistent/home/x").mkdir(parents=True)
        got, out = self.offered(False, ["", "/boot", "/home"])
        self.assertEqual(got, ["/home", "/home/ada", "/opt", "/persistent", "/srv", "/var/log"], out)
        self.assertIn("HOME=/home", out)

    def test_never_what_the_system_boots_or_runs_from(self):
        # F7: the stores and deployments, /var and /var/lib, and any folder
        # holding (or where a link leads to) init, the kernel's modules or
        # the package database; a folder of /var/lib only when it is a
        # mount point of its own, and not a package database's even then.
        plain(self.src)
        put(self.src, {"nix/store/abc-init/init": "x", "gnu/store/def/f": "x", "sysroot/ostree/f": "x",
                       "var/cache/big/f": "x", "var/db/xbps/pkgdb-0.38.plist": "x", "var/lib/docker/f": "x",
                       "var/lib/plain/f": "x", "var/lib/dpkg/status": "x", "var/lib/libvirt/images/vm.qcow2": "x",
                       "var/home/u/f": "x", "data/init/systemd": "x", "sbin/init": ("../data/init/systemd",),
                       "pkgs/packages/bash": "x", "var/spool/f": "x"})
        os.makedirs(self.src / "var/log/x")
        os.symlink("../../pkgs/packages", self.src / "var/log/packages")
        got, out = self.offered(False, ["", "/nix", "/var/lib/docker", "/var/lib/dpkg", "/var/lib/libvirt/images",
                                        "/var/cache"])
        self.assertEqual(got, ["/home", "/home/ada", "/opt", "/srv", "/var/cache", "/var/home", "/var/lib/docker",
                               "/var/lib/libvirt/images", "/var/spool"], out)


@unittest.skipUnless(BASH, "needs bash")
class Dump(Base):

    def why(self, err):
        for n in ("mount", "umount", "findmnt"):
            exe(self.t / "bin" / n, "#!/bin/bash\nexit 0\n")
        exe(self.t / "bin" / "env", '#!/bin/bash\nwhile [[ $1 == -i || $1 == *=* ]]; do shift; done\nexec "$@"\n')
        (self.t / "err").write_text(err)
        exe(self.t / "bin" / "chroot", f"#!/bin/bash\ncat {self.t}/err >&2\nexit 3\n")
        out, _ = self.go(f'INTERNAL=(vda); DUMP_EXTRA=(); chroot_dump {self.t}/out; echo "WHY=$DUMP_WHY"')
        return re.search("WHY=(.*)", out).group(1)

    def test_a_refused_deepin_says_why(self):
        self.assertEqual(self.why("a note\nbko-holt dump: deepin: deployment X: its cleanup is pending: restart\nhint\n"),
                         "bko-holt can't back this system up as it is: deepin: deployment X: its cleanup is pending: restart")
        self.assertIn("this deepin isn't the immutable one", self.why("bko-holt dump: this deepin isn't the immutable one\n"))

    def test_a_dump_that_couldnt_be_written_says_why(self):
        self.assertEqual(self.why("a note\nbko-holt: standard output: No space left on device (os error 28)\n"),
                         f"the dump couldn't be written to {self.t}/out: No space left on device (os error 28)")

    def test_boot_environments_not_where_the_dump_lists_them_say_why(self):
        self.assertEqual(
            self.why("bko-holt dump: source open mounted ZFS boot environments for the backup at places this dump"
                     " doesn't list them at: rpool/ROOT/tank at /run/bko-be/tank (the dump: at /run/bko-be/rpool/ROOT/tank)"
                     "; a restore would leave their files beside them, not in them; the dump also counts the pools"
                     " imported beside them (tank), which changes their places: export those and back up again\n"),
            "bko-holt can't back this system up as it is: source open mounted ZFS boot environments for the backup at"
            " places this dump doesn't list them at: rpool/ROOT/tank at /run/bko-be/tank (the dump: at"
            " /run/bko-be/rpool/ROOT/tank); a restore would leave their files beside them, not in them; the dump also"
            " counts the pools imported beside them (tank), which changes their places: export those and back up again")

    def test_a_state_file_the_dump_cant_take_says_why(self):
        holt = (Path(__file__).resolve().parents[3] / "holt/src/source/mod.rs").read_text()
        said = "what source open opened can't be told ("
        self.assertEqual(holt.count(f'"{said}{{STATE}}: {{why}})'), 1, "the words chroot_dump looks for")
        self.assertEqual(self.why(f"bko-holt dump: {said}X: it isn't JSON), and more\n"),
                         f"bko-holt can't back this system up as it is: {said}X: it isn't JSON), and more")

    def test_other_failures_as_before(self):
        self.assertEqual(self.why("bko-holt dump: something else\n"), "bko-holt dump failed")
        self.assertIn("needs a disk besides the internal ones (vda)",
                      self.why("bko-holt dump: --only-disk leaves out sdb, which the system being dumped needs\n"))


if __name__ == "__main__":
    unittest.main()
