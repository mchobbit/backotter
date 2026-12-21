"""KDE Linux K10: kdelinux-bootstrap.sh (testvm/realworld: KDE Linux on the
A100 from the rescue stick, by testvm/kdelinux/install.sh), its QEMU
rehearsal kdelinux-bootstrap-qemu.sh, testvm/kdelinux/steps.sh and pins.sh
(shared with make-kdelinux.sh), install.sh's --console, and bs1-qemu.py's
family U and typed sysupdate boots.  The bootstrap's own functions run
from its text, sourced, with fakes for lsblk, blockdev, efibootmgr and
/proc: which disk it erases and which it refuses, the pinned sums, the
passphrase file, Secure Boot, the NVRAM entry.  No root, no disk, no VM."""

import contextlib
import importlib.machinery
import io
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

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("kdelinux-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
REAL = TESTVM / "realworld"
KDL = TESTVM / "kdelinux"
BOOT = REAL / "kdelinux-bootstrap.sh"
QEMU = REAL / "kdelinux-bootstrap-qemu.sh"
STEPS = KDL / "steps.sh"
PINS = KDL / "pins.sh"
INSTALL = KDL / "install.sh"
MAKE = TESTVM / "make-kdelinux.sh"
BS1 = REAL / "backshot1"

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# The scripts resolve device names with GNU's readlink -f and realpath -e,
# which the fakes' /dev nodes (not there) need, and release's tac (a Mac has
# none): Homebrew's on a Mac.  The bootstrap sets its own PATH: BOOT_SRC
# sources it and puts them first again.
GNU = shtools.gnu_first("readlink", "realpath", "tac")

BASH = shutil.which("bash")
BASH42 = BASH is not None and subprocess.run(
    [BASH, "-c", "(( BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 402 ))"]).returncode == 0
V1, V2 = "202611240254", "202611270255"
# The bootstrap sourced, with GNU's tools first again, and (a Mac has no
# /dev/mapper) readlink -f naming a /dev/mapper/NAME that isn't there as is,
# as GNU's does on Linux: the fakes' lsblk lists mappings.
BOOT_SRC = f'. "{BOOT}"\n' + (f'PATH="{GNU}:$PATH"\n' if GNU else "") + ("" if os.path.isdir("/dev/mapper") else
    'readlink() { if [[ $# -eq 2 && $1 == -f && $2 == /dev/mapper/* && ! -e $2 ]]; then echo "$2"; else command readlink "$@"; fi; }\n')


def sh(script, *args, env=None, cwd=None):
    return subprocess.run([BASH, "-c", script, "bash", *args], capture_output=True, text=True,
                          env={**os.environ, **(env or {})}, cwd=cwd)


# What util-linux's lsblk refuses (its excl table; "mutually exclusive
# arguments"): two of --json --pairs --raw, two of --pairs --tree --list
# --raw.  The fakes refuse the same (FAKE_GUARD), so a fake can't pass an
# option string the real lsblk rejects (in_use's "-lnpro" was one).
LSBLK_EXCL = ("JPr", "PTlr")
FAKE_GUARD = r'''
lsblk_refuses() {
    local f="" a g n i
    for a; do [[ $a != -[!-]* ]] || f+=${a#-}; done
    for g in JPr PTlr; do
        n=0
        for ((i = 0; i < ${#g}; i++)); do [[ $f != *"${g:i:1}"* ]] || n=$((n + 1)); done
        (( n < 2 )) || return 0
    done
    return 1
}
'''
LSBLK = shutil.which("lsblk")


def lsblk_refuses(opts):
    flags = "".join(t[1:] for t in opts.split() if t.startswith("-") and not t.startswith("--"))
    return any(sum(c in flags for c in g) > 1 for g in LSBLK_EXCL)


def lsblk_option_strings(*paths):
    """Every lsblk option string (flags and an -o column list) in PATHS'
    code lines, comments left out."""
    out = set()
    for p in paths:
        for line in Path(p).read_text().splitlines():
            if line.lstrip().startswith("#"):
                continue
            for m in re.finditer(r"\blsblk((?:\s+-[A-Za-z]+(?:\s+[A-Z][A-Z0-9:,_-]*)?)+)", line):
                out.add(" ".join(t.rstrip(":,") for t in m.group(1).split()))
    return out


def real_disk():
    """A whole disk of this machine, for read-only lsblk runs, or None."""
    if not LSBLK:
        return None
    r = subprocess.run([LSBLK, "-dnpo", "NAME,TYPE"], capture_output=True, text=True)
    disks = [ln.split()[0] for ln in r.stdout.splitlines() if ln.split()[1:] == ["disk"]]
    return disks[0] if r.returncode == 0 and disks else None


def root_disk():
    """The whole disk / is on (mounted, so in use), or None."""
    if not LSBLK or not shutil.which("findmnt"):
        return None
    src = subprocess.run(["findmnt", "-no", "SOURCE", "/"], capture_output=True, text=True).stdout.strip()
    if not src.startswith("/dev/"):
        return None
    r = subprocess.run([LSBLK, "-spnro", "NAME,TYPE", src], capture_output=True, text=True)
    disks = [ln.split()[0] for ln in r.stdout.splitlines() if ln.split()[1:] == ["disk"]]
    return disks[0] if r.returncode == 0 and len(disks) == 1 else None


def pins():
    r = sh(f'. "{PINS}"; echo "$V1 $V2"; for k in "${{!PIN[@]}}"; do echo "$k ${{PIN[$k]}}"; done')
    assert r.returncode == 0, r.stderr
    lines = r.stdout.splitlines()
    return lines[0].split(), dict(ln.split() for ln in lines[1:])


@unittest.skipUnless(BASH42, "no bash 4.2")
class Files(unittest.TestCase):
    def test_syntax_and_modes(self):
        for f in (BOOT, QEMU, STEPS, PINS, INSTALL, MAKE):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{f}: {r.stderr}")
        for f in (BOOT, QEMU, STEPS, MAKE):
            self.assertTrue(os.access(f, os.X_OK), f)

    def test_pins_are_shared(self):
        (v1, v2), pin = pins()
        self.assertEqual((v1, v2), (V1, V2))
        self.assertEqual(sorted(pin), sorted(f"kde-linux_{v}{s}" for v in (V1, V2)
                                             for s in (".efi", "_root-x86-64.erofs", "_root-x86-64.caibx")))
        self.assertTrue(all(re.fullmatch(r"[0-9a-f]{64}", h) for h in pin.values()))
        # Sourced from a function, as the bootstrap's main does: still global.
        r = sh(f'f() {{ . "{PINS}"; }}; f; echo "${{#PIN[@]}} $V1"')
        self.assertEqual(r.stdout.split(), ["6", V1])
        # One copy of the hashes: make-kdelinux.sh sources it.
        m = MAKE.read_text()
        self.assertIn('. "$here/kdelinux/pins.sh"', m)
        for h in pin.values():
            self.assertNotIn(h, m)
            self.assertNotIn(h, BOOT.read_text())
            self.assertNotIn(h, QEMU.read_text())
        self.assertIn('. "$(lib pins.sh)"', BOOT.read_text())
        self.assertIn('. "$KDL/pins.sh"', QEMU.read_text())

    def test_make_kdelinux_reads_its_steps_from_steps_sh(self):
        m = MAKE.read_text()
        self.assertIn("STEPS=$here/kdelinux/steps.sh", m)
        self.assertIn('bash -s -- first-boot --by make-kdelinux --password-hash', m)
        self.assertIn('on root "bash -s -- transfers" <"$STEPS"', m)
        self.assertIn('on root "bash -s -- update http://10.0.2.2:$hport/" <"$STEPS" >update.log', m)
        # Its former inline copies are gone.
        self.assertNotIn("useradd -m -G wheel", m)
        self.assertNotIn("90-bko-mirror.conf", m)
        s = STEPS.read_text()
        for needle in ("useradd -m -G wheel -s /bin/zsh tester", 'snapper -c "home_$uid" create -d "$by: first boot"',
                       "systemctl set-default multi-user.target", "90-bko-mirror.conf",
                       "systemctl stop kde-linux-sysupdated.socket kde-linux-sysupdated.service",
                       "time updatectl update </dev/null", 's/^InstancesMax=.*/InstancesMax=2/'):
            self.assertIn(needle, s)


@unittest.skipUnless(BASH42, "no bash 4.2")
class InstallConsole(unittest.TestCase):
    def run_install(self, *args):
        return subprocess.run([BASH, str(INSTALL), *args], capture_output=True, text=True)

    def test_console_needs_guest_and_a_mode(self):
        r = self.run_install("--console", "bogus", "/dev/null", "/nonexistent", "h")
        self.assertEqual(r.returncode, 1)
        self.assertIn("--console is serial or none, not 'bogus'", r.stderr)
        r = self.run_install("--console", "serial", "/dev/null", "/nonexistent", "h")
        self.assertIn("--console goes with --guest", r.stderr)
        # Past the arguments: the root check, before anything is touched.
        with tempfile.TemporaryDirectory() as d:
            Path(d, "authorized_keys").write_text("ssh-ed25519 AAAA k\n")
            r = self.run_install("--guest", d, "--console", "none", "/dev/null", d, "h")
            self.assertIn("run as root", r.stderr)

    def test_the_addon_by_mode(self):
        t = INSTALL.read_text()
        block = t[t.index('    if [[ $console != none ]]; then'):t.index('echo BACKOTTER-INSTALL-OK')]
        self.assertIn('[[ $console == serial ]] || cmdline+=${keyfile:+ plymouth.enable=0}', block)
        for console, keyfile, want in (("", "k", "console=ttyS0,115200n8 plymouth.enable=0"), ("", "", "console=ttyS0,115200n8"),
                                       ("serial", "k", "console=ttyS0,115200n8")):
            r = sh(f'console={console!r} keyfile={keyfile!r}; cmdline=console=ttyS0,115200n8\n'
                   '[[ $console == serial ]] || cmdline+=${keyfile:+ plymouth.enable=0}; echo "$cmdline"')
            self.assertEqual(r.stdout.strip(), want)


@unittest.skipUnless(BASH42, "no bash 4.2")
class Bootstrap(unittest.TestCase):
    """The script sourced (its main doesn't run), fakes as functions."""

    # Two NVMe disks, a USB one; S1 unique, DUP on two.
    FAKE = r'''
declare -A SER=([/dev/nvme0n1]=S1 [/dev/nvme1n1]=DUP [/dev/vda]=DUP [/dev/sda]=USB1 [/dev/loop0]="")
declare -A TRAN=([/dev/nvme0n1]=nvme [/dev/nvme1n1]=nvme [/dev/vda]="" [/dev/sda]=usb)
declare -A SS=([/dev/nvme0n1]=512 [/dev/nvme1n1]=4096 [/dev/vda]=512 [/dev/sda]=512)
declare -A SIZE=([/dev/nvme0n1]=$((512 << 30)) [/dev/nvme1n1]=$((512 << 30)) [/dev/vda]=$((8 << 30)) [/dev/sda]=$((64 << 30)))
lsblk() {
    ! lsblk_refuses "$@" || { echo "lsblk: mutually exclusive arguments" >&2; return 1; }
    case "$*" in
        "-dnpo NAME,TYPE") [[ -z ${LIST_RC:-} ]] || return "$LIST_RC"
            printf '%s disk\n' /dev/nvme0n1 /dev/nvme1n1 /dev/vda /dev/sda; echo "/dev/loop0 loop" ;;
        "-dno SERIAL "*) [[ ${@: -1} != "${SER_FAIL:-}" ]] || return 32; echo "${SER[${@: -1}]}  " ;;
        "-dno TRAN "*) [[ -z ${TRAN_RC:-} ]] || return "$TRAN_RC"; echo "${TRAN[${@: -1}]}" ;;
        "-dno NAME,SERIAL") echo "(list)" ;;
        # /dev/nvme0n1's tree (TREE_OUT, printf %b; TREE_RC: lsblk fails).
        "-rnpo NAME,MAJ:MIN,MOUNTPOINT /dev/nvme0n1") [[ -z ${TREE_RC:-} ]] || return "$TREE_RC"
            printf '%b' "${TREE_OUT-/dev/nvme0n1 259:0 \n/dev/nvme0n1p1 259:1 \n/dev/nvme0n1p2 259:2 \n}" ;;
        "-rnpo NAME,TYPE /dev/nvme0n1") [[ -z ${RT_RC:-} ]] || return "$RT_RC"
            printf '%b' "${RT_OUT-/dev/nvme0n1 disk\n/dev/nvme0n1p1 part\n/dev/nvme0n1p2 part\n}" ;;
        *) echo "lsblk $*?" >&2; return 1 ;;
    esac
}
blockdev() { case $1 in --getss) echo "${SS[$2]}" ;; --getsize64) echo "${SIZE[$2]}" ;; esac; }
in_use() { [[ $1 != "${BUSY:-none}" ]] || echo "/dev/nvme0n1p1 mounted at /mnt/x"; }
''' + FAKE_GUARD

    def run_fn(self, body, env=None):
        return sh(f'{BOOT_SRC}{self.FAKE}\n{body}', env=env)

    def test_sourced_it_defines_only(self):
        r = sh(f'. "{BOOT}"; declare -F main pick_disk in_use check_sums boot_entry >/dev/null && echo defined')
        self.assertEqual((r.returncode, r.stdout), (0, "defined\n"), r.stderr)

    def test_the_one_disk(self):
        r = self.run_fn("pick_disk S1")
        self.assertEqual((r.returncode, r.stdout), (0, "/dev/nvme0n1\n"), r.stderr)

    def test_refusals(self):
        for serial, env, want in (
                ("NOPE", None, "no disk has serial NOPE"),
                ("DUP", None, "2 disks have serial DUP (/dev/nvme1n1 /dev/vda): which one is meant is ambiguous"),
                ("USB1", None, "/dev/sda (USB1) is a USB disk"),
                ("S1", {"BUSY": "/dev/nvme0n1"}, "/dev/nvme0n1 (S1) is in use: /dev/nvme0n1p1 mounted at /mnt/x"),
                ("bad serial", None, "isn't a plain serial number"),
                ("", None, "isn't a plain serial number")):
            r = self.run_fn(f"pick_disk {serial!r}", env)
            self.assertEqual(r.returncode, 1, (serial, r.stdout))
            self.assertIn(want, r.stderr, serial)
            self.assertEqual(r.stdout, "", serial)

    def test_sectors_and_size(self):
        r = self.run_fn("SER[/dev/vda]=V; pick_disk V")
        self.assertIn("under 40 GiB", r.stderr)
        r = self.run_fn("SER[/dev/vda]=V; SER[/dev/nvme1n1]=W; pick_disk W")
        self.assertIn("hasn't 512-byte logical sectors", r.stderr)

    def fake_proc(self, d, mounts, swaps=""):
        """PROC: self and two more processes, 2 in self's mount namespace,
        3 in another one with MOUNTS (mountinfo lines); /proc/swaps."""
        p = Path(d)
        for pid, ns, lines in (("self", "mnt:[1]", ""), ("2", "mnt:[1]", ""), ("3", "mnt:[2]", mounts)):
            (p / pid / "ns").mkdir(parents=True)
            os.symlink(ns, p / pid / "ns" / "mnt")
            (p / pid / "mountinfo").write_text("22 1 0:21 / / rw - ext4 /dev/sdz1 rw\n" + lines)
        (p / "swaps").write_text("Filename Type Size Used Priority\n" + swaps)
        return str(p)

    TREE = FAKE_GUARD + r'''lsblk() { ! lsblk_refuses "$@" || return 1; [[ "$*" == "-rnpo NAME,MAJ:MIN,MOUNTPOINT /dev/nvme9n1" ]] || return 1
    printf '%s\n' "/dev/nvme9n1 259:0 " "/dev/nvme9n1p1 259:1 " "/dev/nvme9n1p2 259:2 " "/dev/mapper/kdlroot 253:0 "; }'''

    def test_in_use_in_any_namespace(self):
        with tempfile.TemporaryDirectory() as d:
            for mounts, swaps, want in (
                    ("", "", ""),
                    # By device number, in another process's namespace (a stray mount).
                    ("40 22 259:1 / /run/esp rw - vfat /dev/nvme9n1p1 rw\n", "", "/dev/nvme9n1p1 mounted at /run/esp\n"),
                    # btrfs: an anonymous device number, so by its source.
                    ("41 22 0:55 /@ /run/top rw shared:1 - btrfs /dev/mapper/kdlroot rw\n", "", "/dev/mapper/kdlroot mounted at /run/top\n"),
                    ("", "/dev/nvme9n1p2 partition 8G 0 -2\n", "/dev/nvme9n1p2 is swap\n"),
                    # Another disk's mount is none of its business.
                    ("42 22 259:9 / /mnt rw - ext4 /dev/nvme8n1p1 rw\n", "", "")):
                shutil.rmtree(d)
                os.mkdir(d)
                proc = self.fake_proc(d, mounts, swaps)
                r = sh(f'{BOOT_SRC}{self.TREE}\nPROC={proc}; in_use /dev/nvme9n1')
                self.assertEqual((r.returncode, r.stdout), (0, want), (mounts, swaps, r.stderr))

    def test_in_use_sees_lsblks_mounts(self):
        tree = FAKE_GUARD + r'''lsblk() { ! lsblk_refuses "$@" || return 1
    printf '%s\n' "/dev/nvme9n1 259:0 " "/dev/nvme9n1p1 259:1 /boot/efi" "/dev/nvme9n1p2 259:2 [SWAP]"; }'''
        with tempfile.TemporaryDirectory() as d:
            proc = self.fake_proc(d, "")
            r = sh(f'{BOOT_SRC}{tree}\nPROC={proc}; in_use /dev/nvme9n1')
            self.assertEqual((r.returncode, r.stdout), (0, "/dev/nvme9n1p1 mounted at /boot/efi\n/dev/nvme9n1p2 is swap\n"), r.stderr)

    def pick_in_subst(self, proc, env=None, pre=""):
        """pick_disk S1 with the real in_use, as main runs it: in a command
        substitution, where bash clears errexit.  Returns (rc, disk, stderr)."""
        r = sh(f'. "{BOOT}"\n{self.FAKE}\n. "{BOOT}"\nPROC={proc}\n{pre}\nset +e; d=$(pick_disk S1); echo "rc=$? d=$d"', env=env)
        m = re.fullmatch(r"rc=(\d+) d=(.*)\n", r.stdout)
        self.assertIsNotNone(m, (r.stdout, r.stderr))
        return int(m.group(1)), m.group(2), r.stderr

    def test_pick_disk_fails_closed(self):
        with tempfile.TemporaryDirectory() as d:
            proc = self.fake_proc(d, "")
            # Nothing mounted, every answer there: the disk.
            self.assertEqual(self.pick_in_subst(proc)[:2], (0, "/dev/nvme0n1"))
            for env, want in (
                    ({"TREE_RC": "32"}, "lsblk can't list /dev/nvme0n1's tree"),
                    ({"TREE_OUT": ""}, "lsblk lists nothing first, not /dev/nvme0n1"),
                    ({"TREE_OUT": "/dev/nvme0n1p1 259:1 \\n"}, "lsblk lists /dev/nvme0n1p1 first, not /dev/nvme0n1"),
                    ({"TREE_OUT": "/dev/nvme0n1 \\n"}, "lsblk gives /dev/nvme0n1 no device number"),
                    ({"TREE_OUT": "/dev/nvme0n1 259:0 \\n/dev/nvme0n1p1 259:1 /mnt/x\\n"}, "in use: /dev/nvme0n1p1 mounted at /mnt/x"),
                    ({"TRAN_RC": "1"}, "lsblk can't tell /dev/nvme0n1's transport"),
                    ({"SER_FAIL": "/dev/vda"}, "lsblk can't tell /dev/vda's serial"),
                    ({"LIST_RC": "1"}, "lsblk can't list the disks")):
                with self.subTest(env=env):
                    rc, disk, err = self.pick_in_subst(proc, env)
                    self.assertEqual((rc, disk), (1, ""), err)
                    self.assertIn(want, err)
            # Mounted in another namespace only, by device number.
            shutil.rmtree(d)
            os.mkdir(d)
            proc = self.fake_proc(d, "40 22 259:2 / /run/x rw - vfat /dev/sdq rw\n")
            rc, disk, err = self.pick_in_subst(proc)
            self.assertEqual((rc, disk), (1, ""), err)
            self.assertIn("/dev/nvme0n1 (S1) is in use: /dev/sdq mounted at /run/x", err)
            # /proc unreadable: this process's mountinfo, the swaps.
            for gone in ("self/mountinfo", "swaps"):
                with self.subTest(gone=gone):
                    shutil.rmtree(d)
                    os.mkdir(d)
                    proc = self.fake_proc(d, "")
                    os.unlink(Path(proc, gone))
                    rc, disk, err = self.pick_in_subst(proc)
                    self.assertEqual((rc, disk), (1, ""), err)
                    self.assertIn("what of /dev/nvme0n1 is in use can't be told", err)
            # This namespace's mountinfo there but unreadable as such (its ns link gone).
            shutil.rmtree(d)
            os.mkdir(d)
            proc = self.fake_proc(d, "")
            os.unlink(Path(proc, "self", "ns", "mnt"))
            rc, disk, err = self.pick_in_subst(proc)
            self.assertEqual((rc, disk), (1, ""), err)
            self.assertIn("can't read", err)

    def test_the_fakes_refuse_what_lsblk_refuses(self):
        for opts, refused in (("-lnpro NAME,MAJ:MIN", True), ("-rnpo NAME,MAJ:MIN", False), ("-lnpo NAME", False),
                              ("-J -r", True), ("-P -l", True), ("-T -l", True), ("-dnpo NAME,TYPE", False), ("-J -l", False)):
            self.assertEqual(lsblk_refuses(opts), refused, opts)
            r = sh(f'{FAKE_GUARD}\nlsblk_refuses {opts} && echo refused || echo fine')
            self.assertEqual(r.stdout.strip(), "refused" if refused else "fine", (opts, r.stderr))
        # The old in_use string, through the fakes: refused, as the real lsblk does.
        r = self.run_fn("lsblk -lnpro NAME,MAJ:MIN /dev/nvme0n1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("mutually exclusive", r.stderr)

    # release runs wipefs and pvs through xargs, which sees no shell
    # function: they are executables in BIN, first in PATH (never the real
    # wipefs on this machine's disks).
    RELEASE = r'''
cryptsetup() { echo "cryptsetup $*" >>"$CALLS"; }
vgchange() { echo "vgchange $*" >>"$CALLS"; }
udevadm() { :; }
export CALLS PATH=$BIN:$PATH
[[ $(type -P wipefs) == "$BIN/wipefs" && $(type -P pvs) == "$BIN/pvs" ]] || { echo "the fake wipefs isn't first in PATH" >&2; exit 99; }'''

    def fake_bin(self, d):
        b = Path(d, "bin")
        b.mkdir()
        for name, body in (("wipefs", 'echo "wipefs $*" >>"$CALLS"'), ("pvs", ":")):
            f = b / name
            f.write_text(f"#!/bin/sh\n{body}\n")
            f.chmod(0o755)
        return str(b)

    def test_release_fails_closed(self):
        with tempfile.TemporaryDirectory() as d:
            calls = Path(d, "calls")
            bin_ = self.fake_bin(d)
            for env, want_err, want_calls in (
                    ({}, None, "wipefs -a -q /dev/nvme0n1p1 /dev/nvme0n1p2\n"),
                    ({"RT_RC": "32"}, "lsblk can't list /dev/nvme0n1's tree", ""),
                    ({"RT_OUT": ""}, "lsblk lists \"\" first, not the disk /dev/nvme0n1", ""),
                    ({"RT_OUT": "/dev/nvme0n1p1 part\\n"}, "first, not the disk /dev/nvme0n1", ""),
                    # A mapping that stays (the fake close does nothing): no wipe.
                    ({"RT_OUT": "/dev/nvme0n1 disk\\n/dev/nvme0n1p2 part\\n/dev/mapper/x crypt\\n"},
                     "still stacked on /dev/nvme0n1, not touched: /dev/mapper/x (crypt)", "cryptsetup close /dev/mapper/x\n")):
                with self.subTest(env=env):
                    calls.write_text("")
                    r = self.run_fn(f"BIN={bin_} CALLS={calls}\n{self.RELEASE}\nrelease /dev/nvme0n1 && echo released", env)
                    if want_err:
                        self.assertEqual(r.returncode, 1, r.stdout)
                        self.assertIn(want_err, r.stderr)
                    else:
                        self.assertEqual((r.returncode, r.stdout), (0, "released\n"), r.stderr)
                    self.assertEqual(calls.read_text(), want_calls)
            # Without errexit (as in a substitution) too.
            calls.write_text("")
            r = self.run_fn(f"BIN={bin_} CALLS={calls}\n{self.RELEASE}\nset +e; release /dev/nvme0n1; echo rc=$?", {"RT_RC": "32"})
            self.assertEqual((r.stdout, calls.read_text()), ("", ""), r.stderr)

    def test_no_check_is_read_through_a_process_substitution(self):
        # A process substitution's status is lost: none of the checks' commands
        # may feed a loop that way, and every substitution of one is tested.
        t = BOOT.read_text()
        self.assertNotRegex(t, r"<\s*<\(\s*(lsblk|in_use|disks_with|disk_tree|blockdev)\b")
        for call in ('out=$(disks_with "$serial") || exit 1', 'busy=$(in_use "$d") || exit 1',
                     'tree=$(disk_tree "$1") || exit 1', 'DISK=$(pick_disk "$SERIAL") || exit 1'):
            self.assertIn(call, t)
        self.assertEqual(len(re.findall(r"\$\((in_use|pick_disk|disks_with|disk_tree) ", t)),
                         len(re.findall(r"\$\((in_use|pick_disk|disks_with|disk_tree) [^)]*\) \|\| exit 1", t)))

    @unittest.skipUnless(root_disk(), "no lsblk, or / on no single whole disk here")
    def test_in_use_on_this_machines_root_disk(self):
        # Read-only: the real lsblk and /proc.  / is mounted, so its disk is
        # in use, and pick_disk's check says so.
        disk = root_disk()
        r = sh(f'. "{BOOT}"; set +e; b=$(in_use {disk}); echo "rc=$?"; echo "$b"')
        lines = r.stdout.splitlines()
        self.assertEqual(lines[0], "rc=0", r.stderr)
        self.assertTrue(any(ln.endswith(" mounted at /") for ln in lines[1:]), r.stdout)

    def sums(self, d, pin, **change):
        lines = []
        for k, h in pin.items():
            h = change.get(k, h)
            if h is not None:
                lines.append(f"{h}  {k}")
        lines.append("0" * 64 + "  kde-linux_202612010254.efi")
        p = Path(d, "SHA256SUMS")
        p.write_text("\n".join(lines) + "\n")
        return p

    def test_check_sums(self):
        _, pin = pins()
        erofs, caibx = f"kde-linux_{V1}_root-x86-64.erofs", f"kde-linux_{V2}_root-x86-64.caibx"
        with tempfile.TemporaryDirectory() as d:
            for change, want in (({}, None), ({caibx: None}, None),
                                 ({caibx: "1" * 64}, f"says {'1' * 64} for {caibx}"),
                                 ({erofs: "2" * 64}, f"for {erofs}, not the pinned"),
                                 ({erofs: None}, f"says nothing for {erofs}")):
                p = self.sums(d, pin, **change)
                r = sh(f'. "{BOOT}"; . "{PINS}"; check_sums "{p}" && echo fine')
                if want is None:
                    self.assertEqual(r.stdout, "fine\n", (change, r.stderr))
                else:
                    self.assertEqual(r.returncode, 1, change)
                    self.assertIn(want, r.stderr)

    def test_check_key(self):
        with tempfile.TemporaryDirectory() as d:
            k = Path(d, "disk-passphrase")
            for data, want in ((b"abc 123-~", None), (b"abc\n", "ends with a newline"),
                               (b"ab\xc3\xa9", "isn't printable ASCII"), (b"a\tb", "isn't printable ASCII"), (b"", "needs the passphrase")):
                k.write_bytes(data)
                r = sh(f'. "{BOOT}"; check_key "{k}" && echo fine')
                if want is None:
                    self.assertEqual(r.stdout, "fine\n", r.stderr)
                else:
                    self.assertIn(want, r.stderr, data)

    def test_secure_boot(self):
        with tempfile.TemporaryDirectory() as d:
            v = Path(d, "SecureBoot")
            for data, on in ((b"\x06\x00\x00\x00\x01", True), (b"\x06\x00\x00\x00\x00", False)):
                v.write_bytes(data)
                r = sh(f'. "{BOOT}"; SECUREBOOT="{v}"; secure_boot && echo on || echo off')
                self.assertEqual(r.stdout.strip(), "on" if on else "off")
            r = sh(f'. "{BOOT}"; SECUREBOOT="{d}/none"; secure_boot && echo on || echo off')
            self.assertEqual(r.stdout.strip(), "off")

    ESP = "5f0c7a1e-2b3d-4c5e-8f90-a1b2c3d4e5f6"
    OLD = "11111111-2222-4333-8444-555555555555"
    EFI = r'''efibootmgr() {
    if [[ ${1:-} == -q ]]; then echo "$*" >>"$CALLS"; return 0; fi
    printf '%s\n' "BootCurrent: 0001" "BootOrder: $ORDER" "Boot0001* UEFI Misc Device" "Boot0003* UEFI Shell"
    # An earlier OS's entry, for an ESP that is gone, listed before ours.
    [[ -z $STALE ]] || echo "Boot$STALE* Linux Boot Manager	HD(1,GPT,$OLD,0x800,0x100000)/File(\EFI\systemd\systemd-bootx64.efi)"
    [[ -z $LBM ]] || echo "Boot$LBM* Linux Boot Manager	HD(1,GPT,$LBMUUID,0x800,0x100000)/File(\EFI\systemd\systemd-bootx64.efi)"
}
blkid() { [[ "$*" == "-p -o value -s PART_ENTRY_UUID /dev/nvme0n1p1" ]] && echo "$ESPUUID"; }'''

    def test_boot_entry(self):
        esp, old = self.ESP, self.OLD
        with tempfile.TemporaryDirectory() as d:
            calls = Path(d, "calls")
            for order, lbm, stale, lbmuuid, want_call, want_err in (
                    ("0004,0001,0003", "0004", "", esp, None, None),
                    ("0001,0004,0003", "0004", "", esp, "-q -o 0004,0001,0003", None),
                    ("0001,0003", "0004", "", esp, "-q -o 0004,0001,0003", None),
                    # The stale entry first in the list and in BootOrder: ours is picked and made first.
                    ("0002,0004,0001", "0004", "0002", esp, "-q -o 0004,0002,0001", None),
                    ("0004,0002,0001", "0004", "0002", esp.upper(), None, None),
                    # Only an entry for another ESP: no entry of ours.
                    ("0002,0001,0003", "", "0002", esp, None, "made no NVRAM entry"),
                    ("0004,0001,0003", "0004", "", old, None, "made no NVRAM entry"),
                    ("0001,0003", "", "", esp, None, "made no NVRAM entry")):
                with self.subTest(order=order, stale=stale, lbmuuid=lbmuuid):
                    calls.write_text("")
                    r = sh(f'. "{BOOT}"\n{self.EFI}\nORDER={order} LBM={lbm} STALE={stale} LBMUUID={lbmuuid} OLD={old} '
                           f'ESPUUID={esp} CALLS={calls}; boot_entry /dev/nvme0n1')
                    if want_err:
                        self.assertEqual(r.returncode, 1)
                        self.assertIn(want_err, r.stderr)
                    else:
                        self.assertEqual(r.returncode, 0, r.stderr)
                        self.assertEqual(calls.read_text().strip(), want_call or "", order)
                        self.assertEqual("Boot0002*" in r.stdout and "note: other" in r.stdout, bool(stale))
            r = sh(f'. "{BOOT}"\n{self.EFI}\nORDER=0004 LBM=0004 STALE= LBMUUID={esp} OLD={old} ESPUUID= CALLS={calls}; boot_entry /dev/nvme0n1')
            self.assertEqual(r.returncode, 1)
            self.assertIn("no partition GUID", r.stderr)

    def test_main_checks_first(self):
        r = subprocess.run([BASH, str(BOOT), "S1", "/nonexistent", "/nonexistent", "h"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("run it as root", r.stderr)
        r = subprocess.run([BASH, str(BOOT), "--luks", "S1"], capture_output=True, text=True)
        self.assertIn("usage: kdelinux-bootstrap.sh [--luks [--unlock-from LABEL]] [--image FILE] [--serial-console] SERIAL SET_DIR KEYS_DIR HOSTNAME", r.stderr)
        t = BOOT.read_text()
        main = t[t.index("\nmain() {"):]
        # Nothing is erased before every check: the disk last, then the log,
        # then release (which closes and wipes).
        order = [main.index(x) for x in ('check_key "$KEY"', 'check_sums "$SET/SHA256SUMS"', 'v=$(image_version "$img")',
                                          'DISK=$(pick_disk "$SERIAL")', 'check_drive "$DISK"', 'release "$DISK"', 'bash "$INSTALL"',
                                          'first_addon "$DISK" "$img"', 'check_installed "$DISK"', 'boot_entry "$DISK"')]
        self.assertEqual(order, sorted(order))
        self.assertIn('args+=(--console none)', main)
        self.assertIn('args+=(--version "$V1")', main)

    def test_the_header_tells_the_a100_run(self):
        t = BOOT.read_text()
        head = t[:t.index("set -euo pipefail")]
        for needle in ("S7XMNF0Y787118", "first-boot --keep-target", "STEPS update SOURCE", "STEPS oneshot V1", "family U",
                       "Secure Boot", "never printed", "--unlock-from LABEL"):
            self.assertIn(needle, head)


@unittest.skipUnless(BASH42, "no bash 4.2")
class UnlockFrom(unittest.TestCase):
    """--unlock-from LABEL: the drive's checks and the one-off addon, sourced,
    with every command that could reach a disk a fake.  PATH has the test's
    own directory alone (links to a few harmless tools), so a command
    nobody faked isn't found, rather than run."""
    TOOLS = ("awk", "cat", "cmp", "cp", "grep", "ln", "mkdir", "mktemp", "readlink", "rm", "rmdir", "sed", "sync", "tr")
    UUID = "0b8e2b1e-6a5c-4f7e-9c51-2f2d1d6f9a11"
    SECRET = "s3cretpassphrase"
    FAKE = r'''
blkid() {
    echo "blkid $*" >>"$CALLS"
    [[ $1 == -c && $2 == /dev/null && $3 == -t && $4 == "LABEL=$UNLOCK" && "$5 $6" == "-o device" ]] || return 4
    [[ -z ${BLKID_OUT:-} ]] || printf '%b' "$BLKID_OUT"
    return "${BLKID_RC:-0}"
}
lsblk() {
    case "$*" in
        "-rnpo NAME,TYPE /dev/nvme0n1") [[ -z ${TREE_RC:-} ]] || return "$TREE_RC"
            printf '%s\n' "/dev/nvme0n1 disk" "/dev/nvme0n1p1 part" "/dev/nvme0n1p4 part" ;;
        "-dno TYPE "*) [[ -z ${TYPE_RC:-} ]] || return "$TYPE_RC"; echo "${DEVTYPE:-part}" ;;
        *) echo "lsblk $*?" >&2; return 1 ;;
    esac
}
findmnt() { [[ -n ${MNT:-} ]] || return 1; echo "$MNT /"; }
cryptsetup() { [[ "$*" == "luksUUID /dev/nvme0n1p2" ]] || return 1; echo "$ROOTUUID"; }
# mount: the last argument gets what the source holds: the drive's tree, or
# the ESP's (a link in place of the empty directory, so writes are seen).
mount() {
    echo "mount $*" >>"$CALLS"
    case "$*" in
        "-o ro /dev/sda4 "*) [[ -z ${MOUNT_RC:-} ]] || return "$MOUNT_RC"; rmdir "${@: -1}"; ln -s "$DRIVE" "${@: -1}" ;;
        "-t vfat /dev/nvme0n1p1 "*) rmdir "${@: -1}"; ln -s "$ESP" "${@: -1}" ;;
        "-t erofs -o ro $IMG "* | "-t tmpfs tmpfs "* | "-t proc proc "* | "--bind /dev "*) ;;
        *) echo "mount $*?" >&2; return 1 ;;
    esac
}
umount() { echo "umount $*" >>"$CALLS"; [[ -d $1 ]] || return 1; [[ ! -L $1 ]] || { rm "$1"; mkdir "$1"; }; rm -f "$1/addon.efi"; }
chroot() {
    echo "chroot $*" >>"$CALLS"
    [[ -z ${UKIFY_RC:-} ]] || return "$UKIFY_RC"
    [[ "${*:2:2}" == "/usr/bin/ukify build" && $4 == --stub && $6 == --cmdline && $8 == --output ]] || return 1
    echo "MZ stub ${UKIFY_TEXT-$7} end" >"$1$9"
}
'''

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.d = Path(tmp.name)
        for x in ("bin", "run", "esp", "drive/backshot1/keys", "keys"):
            (self.d / x).mkdir(parents=True)
        for t in self.TOOLS:
            (self.d / "bin" / t).symlink_to(shutil.which(t))
        (self.d / "v1.erofs").write_text("erofs")
        (self.d / "calls").write_text("")
        (self.d / "keys/disk-passphrase").write_text(self.SECRET)
        self.drive_key = self.d / "drive/backshot1/keys/disk-passphrase"
        self.drive_key.write_text(self.SECRET)

    def run_fn(self, body, **env):
        d = self.d
        r = sh(f'. "{BOOT}"\nPATH={d}/bin\n{self.FAKE}\nCALLS={d}/calls RUN={d}/run DRIVE={d}/drive ESP={d}/esp IMG={d}/v1.erofs\n'
               f'KEY={d}/keys/disk-passphrase UNLOCK=bs1-a100 ROOTUUID=${{ROOTUUID-{self.UUID}}}\ntrap check_cleanup EXIT\n{body}',
               env={"BLKID_OUT": "/dev/sda4\\n", **env})
        self.assertNotIn(self.SECRET, r.stdout + r.stderr + self.calls())
        self.assertEqual(list((d / "run").iterdir()), [], "a work directory is left")
        return r

    def calls(self):
        return (self.d / "calls").read_text()

    def test_nothing_real_is_in_path(self):
        r = self.run_fn('for c in wipefs sgdisk sfdisk mkfs.btrfs efibootmgr; do ! type "$c" >/dev/null 2>&1 || echo "$c"; done; type -t mount cryptsetup chroot')
        self.assertEqual(r.stdout, "function\nfunction\nfunction\n", r.stderr)

    def test_the_drive(self):
        # Not mounted: mounted read-only a moment.
        r = self.run_fn("check_drive /dev/nvme0n1")
        self.assertEqual((r.returncode, r.stdout), (0, "the first boot will open the root with /backshot1/keys/disk-passphrase on LABEL=bs1-a100 (/dev/sda4)\n"), r.stderr)
        self.assertRegex(self.calls(), r"(?m)^mount -o ro /dev/sda4 \S+/bko-kdl-drive\.\w+\numount ")
        # Mounted already (the bootstrap's own drive): read there.
        (self.d / "calls").write_text("")
        (self.d / "a b").symlink_to(self.d / "drive")
        r = self.run_fn("check_drive /dev/nvme0n1", MNT=f"{self.d}/a\\x20b")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("mount", self.calls())

    def test_the_drive_refused(self):
        for env, want in (
                ({"BLKID_OUT": "", "BLKID_RC": "2"}, "no device has that file system label"),
                ({"BLKID_OUT": ""}, "no device has that file system label"),
                ({"BLKID_OUT": "", "BLKID_RC": "4"}, "blkid can't tell which device has the label bs1-a100 (exit 4)"),
                ({"BLKID_OUT": "/dev/sda4\\n/dev/sdb1\\n"}, "2 devices have that label (/dev/sda4 /dev/sdb1)"),
                ({"BLKID_OUT": "/dev/nvme0n1p4\\n"}, "/dev/nvme0n1p4 is on /dev/nvme0n1, the disk to erase"),
                ({"TREE_RC": "32"}, "lsblk can't list /dev/nvme0n1's tree"),
                ({"TYPE_RC": "1"}, "lsblk can't tell what /dev/sda4 is"),
                ({"DEVTYPE": "crypt"}, "/dev/sda4 is a crypt, not a partition or a disk"),
                ({"MOUNT_RC": "32"}, "can't mount /dev/sda4")):
            with self.subTest(env=env):
                # As main runs it, and where errexit is off.
                for body in ("check_drive /dev/nvme0n1; echo PASSED", "set +e; check_drive /dev/nvme0n1; echo PASSED"):
                    r = self.run_fn(body, **env)
                    self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
                    self.assertIn(want, r.stderr)

    def test_the_key_on_the_drive_refused(self):
        def refused(want):
            r = self.run_fn("check_drive /dev/nvme0n1; echo PASSED")
            self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
            self.assertIn(want, r.stderr)
        self.drive_key.write_text(self.SECRET + "\n")
        refused("/backshot1/keys/disk-passphrase on /dev/sda4 isn't ")
        self.drive_key.write_text("")
        refused("no key file /backshot1/keys/disk-passphrase on /dev/sda4")
        self.drive_key.unlink()
        refused("no key file")
        # A link: the initrd mounts the drive elsewhere, so it may not resolve.
        self.drive_key.symlink_to(self.d / "keys/disk-passphrase")
        refused("no key file")

    def test_label_and_options(self):
        for label, good in (("bs1-a100", True), ("BKOBACKUPA", True), ("a.b_c", True), ("", False), ("a b", False), ("-a", False),
                            ("a=b", False), ("a:b", False), ("a,b", False), ('a"b', False), ("a$b", False), ("é", False)):
            r = sh(f'. "{BOOT}"; check_label "$1" && echo fine', label)
            self.assertEqual(r.stdout, "fine\n" if good else "", (label, r.stderr))
        for args, want in ((("--unlock-from",), "--unlock-from needs the drive's file system label"),
                           (("--luks", "--unlock-from", "", "S1", "s", "k", "h"), '--unlock-from ""'),
                           (("--luks", "--unlock-from", "a b", "S1", "s", "k", "h"), '--unlock-from "a b"'),
                           (("--unlock-from", "bs1-a100", "S1", "s", "k", "h"), "--unlock-from goes with --luks"),
                           (("--luks", "--unlock-from", "bs1-a100", "S1", "s", "k", "h"), "run it as root")):
            r = subprocess.run([BASH, str(BOOT), *args], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)
            self.assertIn(want, r.stderr, args)

    def test_the_addon(self):
        r = self.run_fn('first_addon /dev/nvme0n1 "$IMG"')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        args = (f"root=/dev/mapper/root rd.luks.name={self.UUID}=root rd.luks.key={self.UUID}=/backshot1/keys/disk-passphrase:LABEL=bs1-a100 "
                f"rd.luks.options={self.UUID}=keyfile-timeout=30s")
        self.assertEqual((self.d / "esp/loader/addons/bs1-firstboot.addon.efi").read_text(), f"MZ stub {args} end\n")
        self.assertIn(f"--stub /usr/lib/systemd/boot/efi/addonx64.efi.stub --cmdline {args} --output /tmp/addon.efi", self.calls())
        # Unmounted: the ESP first, the image's /usr last.
        self.assertEqual([re.sub(r".*/", "", ln) for ln in self.calls().splitlines() if ln.startswith("umount")], ["esp", "dev", "proc", "tmp", "usr"])

    def test_the_addon_fails_closed(self):
        for env, want in (({"UKIFY_RC": "1"}, "ukify couldn't build"), ({"UKIFY_TEXT": "other"}, "hasn't the command line"),
                          ({"ROOTUUID": ""}, "has no LUKS UUID")):
            with self.subTest(env=env):
                r = self.run_fn('first_addon /dev/nvme0n1 "$IMG"; echo PASSED', **env)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertNotIn("PASSED", r.stdout)
                self.assertIn(want, r.stderr)
                self.assertEqual(list((self.d / "esp").iterdir()), [])

    def test_without_the_option_nothing_of_it_runs(self):
        t = BOOT.read_text()
        main = t[t.index("\nmain() {"):]
        self.assertIn('LUKS=no IMAGE="" CONSOLE="" UNLOCK=""', main)
        self.assertIn('[[ -z $UNLOCK ]] || check_drive "$DISK"', main)
        self.assertRegex(main, r'if \[\[ -n \$UNLOCK \]\]; then\n +step [^\n]+\n +first_addon "\$DISK" "\$img"\n +fi')
        self.assertEqual(len(re.findall(r"(?m)^\s*(?:\[\[.*\]\] \|\| )?(?:check_drive|first_addon) ", main)), 2)


@unittest.skipUnless(BASH42, "no bash 4.2")
class LsblkOptions(unittest.TestCase):
    """Every lsblk option string the scripts use is one lsblk takes: by its
    excl table here, and, where there is an lsblk, by the real one."""
    SCRIPTS = (BOOT, INSTALL, QEMU, STEPS)
    STRINGS = lsblk_option_strings(*SCRIPTS)

    def test_the_scripts_strings_are_found(self):
        for s in ("-rnpo NAME,MAJ:MIN,MOUNTPOINT", "-rnpo NAME,TYPE", "-dnpo NAME,TYPE", "-dno SERIAL", "-dno TRAN",
                  "-rnpo NAME,MOUNTPOINT", "-lnpo NAME"):
            self.assertIn(s, self.STRINGS)

    def test_none_is_refused_by_the_excl_table(self):
        self.assertEqual([s for s in self.STRINGS if lsblk_refuses(s)], [])

    @unittest.skipUnless(real_disk(), "no lsblk or no disk here")
    def test_the_real_lsblk_takes_each(self):
        disk = real_disk()
        for s in sorted(self.STRINGS):
            with self.subTest(opts=s):
                r = subprocess.run([LSBLK, *s.split(), disk], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, f"lsblk {s} {disk}: {r.stderr}")
                self.assertTrue(r.stdout.strip(), s)


@unittest.skipUnless(BASH42, "no bash 4.2")
class InstallInUse(unittest.TestCase):
    """install.sh's refuse_in_use, run from its text (install.sh itself
    runs only as root)."""
    T = INSTALL.read_text()
    FN = re.search(r"(?ms)^refuse_in_use\(\) \{.*?^\}\n", T).group(0)

    def run_fn(self, body, env=None):
        return sh(f'set -euo pipefail\ndie() {{ echo "install.sh: $*" >&2; exit 1; }}\n{self.FN}\n{body}', env=env)

    def test_it_runs_before_the_wipe(self):
        self.assertLess(self.T.index('refuse_in_use "$disk"\nwipefs -a -q "$disk"'), self.T.index('sgdisk --zap-all'))
        self.assertNotIn('mountpoint -q "$p"', self.T)

    def test_fakes(self):
        fake = FAKE_GUARD + r'''lsblk() { ! lsblk_refuses "$@" || return 1
    [[ "$*" == "-rnpo NAME,MOUNTPOINT /dev/vdb" ]] || return 1; [[ -z ${RC:-} ]] || return "$RC"; printf '%b' "$OUT"; }'''
        for env, want in (({"OUT": "/dev/vdb \\n/dev/vdb1 \\n"}, None),
                          # lsblk -r writes a blank as the text \x20 (doubled for printf %b).
                          ({"OUT": "/dev/vdb \\n/dev/vdb1 /mnt/a\\\\x20b\\n/dev/vdb2 [SWAP]\\n"},
                           "/dev/vdb is in use (mounted, or [SWAP]): /dev/vdb1 at /mnt/a\\x20b;/dev/vdb2 at [SWAP]"),
                          ({"OUT": "/dev/vdb /mnt\\n"}, "/dev/vdb at /mnt"),
                          ({"OUT": ""}, "lsblk lists nothing of /dev/vdb"),
                          ({"RC": "32", "OUT": ""}, "lsblk can't list /dev/vdb's tree")):
            with self.subTest(env=env):
                r = self.run_fn(f"{fake}\nrefuse_in_use /dev/vdb && echo fine", env)
                if want is None:
                    self.assertEqual(r.stdout, "fine\n", r.stderr)
                else:
                    self.assertEqual((r.returncode, r.stdout), (1, ""))
                    self.assertIn(want, r.stderr)

    @unittest.skipUnless(root_disk(), "no lsblk, or / on no single whole disk here")
    def test_this_machines_root_disk(self):
        # Read-only: the real lsblk.  / is mounted there.
        r = self.run_fn(f"refuse_in_use {root_disk()} && echo fine")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertRegex(r.stderr, r" at /(;|$)")


@unittest.skipUnless(BASH42, "no bash 4.2")
class Steps(unittest.TestCase):
    def test_bash_s_runs_main_and_sourcing_does_not(self):
        # Read over SSH as on the A100: main runs (and, not root, refuses).
        with open(STEPS) as f:
            r = subprocess.run([BASH, "-s", "--", "version", V1], stdin=f, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("steps.sh: run as root", r.stderr)
        r = sh(f'. "{STEPS}"; echo sourced')
        self.assertEqual(r.stdout, "sourced\n", r.stderr)

    BOOTCTL = r'''bootctl() {
    case $1 in
        list) echo "$LIST" ;;
        set-oneshot) echo "set-oneshot $2" >>"$CALLS" ;;
    esac
}'''

    def test_oneshot(self):
        entries = [{"id": f"kde-linux_{V2}.efi"}, {"id": f"kde-linux_{V1}.efi"}, {"id": "auto-reboot-to-firmware-setup"}]
        with tempfile.TemporaryDirectory() as d:
            calls = Path(d, "calls")
            calls.write_text("")
            r = sh(f'. "{STEPS}"\n{self.BOOTCTL}\nLIST={json.dumps(json.dumps(entries))} CALLS={calls}; step_oneshot {V1}')
            self.assertEqual((r.returncode, r.stdout), (0, f"kde-linux_{V1}.efi\n"), r.stderr)
            self.assertEqual(calls.read_text(), f"set-oneshot kde-linux_{V1}.efi\n")
            two = entries + [{"id": f"kde-linux_{V1}+2-1.efi"}]
            r = sh(f'. "{STEPS}"\n{self.BOOTCTL}\nLIST={json.dumps(json.dumps(two))} CALLS={calls}; step_oneshot {V1}')
            self.assertEqual(r.returncode, 1)
            self.assertIn(f"no single entry for {V1}", r.stderr)
            r = sh(f'. "{STEPS}"; step_oneshot 2026')
            self.assertIn("isn't a KDE Linux version", r.stderr)

    def test_update_source(self):
        with tempfile.TemporaryDirectory() as d:
            r = sh(f'. "{STEPS}"; step_update ftp://x/')
            self.assertIn("SOURCE is an http(s) URL or a directory", r.stderr)
            r = sh(f'. "{STEPS}"; step_update "{d}"')
            self.assertIn("has no SHA256SUMS(.gpg)", r.stderr)

    def test_first_boot_usage(self):
        r = sh(f'. "{STEPS}"; step_first_boot --keep-target')
        self.assertIn("usage: first-boot", r.stderr)
        r = sh(f'. "{STEPS}"; step_first_boot --nope {V1}')
        self.assertIn("unknown option --nope", r.stderr)
        t = STEPS.read_text()
        self.assertIn('[[ $keep == yes ]] || systemctl set-default multi-user.target', t)
        self.assertIn('[[ -z $hash ]] || usermod -p "$hash" tester', t)


class Rehearsal(unittest.TestCase):
    T = QEMU.read_text()

    def test_header_says_how_to_start_it(self):
        head = self.T[:self.T.index("set -euo pipefail")]
        cmd = re.search(r"^#   cd /mnt/bko-ram && (.*?)\n#\s*\(TOOLS_DIR", head, re.M | re.S).group(1)
        cmd = re.sub(r"\s*\\\n#\s*", " ", cmd)
        self.assertRegex(cmd, r"^WEAR_TAG=kdelinux:rehearse DISK_DIR=/bkoscratch/kde-wt REST_SERVER=\S+ ~/backotter-work/cmp-run.sh --reserve 8 10 ")
        self.assertIn("$HOME/backotter-work/kde-wt/testvm/realworld/kdelinux-bootstrap-qemu.sh --luks ", cmd)
        self.assertIn("/bkoscratch/rebuild-inputs/kdelinux/sysupdate", cmd)
        self.assertTrue(cmd.rstrip().endswith("/mnt/bko-ram/kde-wt"))
        self.assertIn("pick-host --reserve 8 10", head)
        # The janitor covers its WORK_DIR (DISK_DIR: /bkoscratch/*-wt).
        rules = (TESTVM / "janitor-rules.tsv").read_text()
        self.assertRegex(rules, r"(?m)^/mnt/bko-ram/kde-wt\trecord\t")

    def test_it_runs_the_a100s_steps_then_bs1_qemu(self):
        t = self.T
        self.assertIn("SERIAL=S7XMNF0Y787118", t)
        self.assertIn('"$HERE/kdelinux-bootstrap.sh" "$KDL/install.sh" "$KDL/pins.sh" "$KDL/steps.sh"', t)
        self.assertIn('steps first-boot --keep-target', t)
        self.assertIn('steps update "http://10.0.2.2:$hport/"', t)
        self.assertIn('steps oneshot "$V1"', t)
        order = [t.index(x) for x in ("disk_boot first", "stage_adopt || true", "((${#fails[@]})) || ADOPTED=yes", "disk_boot update", "adopted update",
                                      "disk_boot v2", "adopted v2 ", "disk_boot v1", "adopted v1 ", "disk_boot v2again",
                                      "adopted v2again", 'backshot1/bs1-qemu.py')]
        self.assertEqual(order, sorted(order))
        # bs1-qemu.py types at the rehearsal's own seconds: none during
        # systemd-boot's menu, whose keys are hot keys.
        self.assertIn('bs1_opts+=(--luks-typed --luks-monitor --luks-type-at "${TYPE_AT[*]}")', t)
        self.assertGreaterEqual(min(float(x) for x in re.search(r"(?m)^TYPE_AT=\(([^)]*)\)", t).group(1).split()), 30)
        self.assertIn('cp "$PASS" "$G/luks-passphrase"', t)
        # /usr's source is the image file mounted with X-mount.subdir=usr:
        # without -v findmnt prints FILE[/usr] (the real first boot, 2026-12-13);
        # and KDE Linux has no hostname command.
        self.assertIn("findmnt -vno SOURCE,FSTYPE /usr", t)
        self.assertNotRegex(t, r"(?m)^[^#]*[;'] *hostname;")
        facts = "/sysroot/system/kde-linux_202611240254.erofs erofs\n"
        pat = re.search(r'grep -qxE "([^"]*kde-linux_)\$v([^"]*)" "\$W/\$n-facts.txt"', t)
        self.assertIsNotNone(pat)
        self.assertRegex(facts, "(?m)^" + pat.group(1) + "202611240254" + pat.group(2) + "$")
        self.assertNotRegex("/sysroot/system/kde-linux_202611240254.erofs[/usr] erofs\n", "(?m)^" + pat.group(1) + "202611240254" + pat.group(2) + "$")
        # The refusals, before the install.
        for x in ('refused "no disk has"', 'refused "two disks share"', 'refused "of a USB disk', 'refused "of a disk with something mounted'):
            self.assertIn(x, t)

    def test_typed_only_until_adopt(self):
        # The A100's person types once, at V1's first boot: a boot after
        # adopt starts no typer, and must say UNLOCK=drive.
        t = self.T
        body = t[t.index("disk_boot() {"):]
        body = body[:body.index("\n}\n")]
        self.assertIn('if [[ $LUKS == yes && $ADOPTED == no && $UNTYPED == no ]]; then', body)
        self.assertEqual(body.count("type-luks-passphrase.py"), 1)
        self.assertRegex(t, r"(?m)^ADOPTED=no$")
        adopted = t[t.index("adopted() {"):]
        adopted = adopted[:adopted.index("\n}\n")]
        self.assertIn("bs1-verify --unlock", adopted)
        self.assertIn('grep -qx UNLOCK=drive "$W/$n-unlock.txt"', adopted)
        self.assertIn('cmp -s "$W/adopt-files.txt" "$W/$n-adopt-files.txt"', adopted)
        # adopt's own files, not the image's /etc.
        files = re.search(r"(?m)^ADOPT_FILES='(.*)'$", t).group(1)
        for f in ("/etc/backshot1 ", "/etc/systemd/sleep.conf.d/90-backshot1.conf ", "/etc/ssh/sshd_config.d/00-backshot1.conf ",
                  "/boot/loader/addons "):
            self.assertIn(f, files)

    def test_untyped(self):
        # --luks --untyped: --unlock-from the drive, no typer at all, the
        # first boot's journal checked before anything is staged, the one-off
        # addon gone after adopt.  Off by default.
        t = self.T
        self.assertRegex(t, r"(?m)^LUKS=no UNTYPED=no$")
        self.assertIn('[[ $UNTYPED == no ]] || OPTS_LUKS+=" --unlock-from $LABEL"', t)
        order = [t.index(x) for x in ('    booted first "$V1"', '    [[ $UNTYPED == no ]] || first_untyped\n', "stage_adopt || true")]
        self.assertEqual(order, sorted(order))
        rel = re.search(r"(?m)^FIRST_REL=(\S+)$", BOOT.read_text()).group(1)
        self.assertIn(f"\nFIRST_ADDON=/boot/{rel}\n", t)
        self.assertIn("test ! -e $FIRST_ADDON", t[t.index("stage_adopt() {"):])
        for args, want in ((("--untyped", "a", "b", "c", "d"), "--untyped goes after --luks"), (("--luks", "--untyped"), "usage: ")):
            r = subprocess.run([BASH, str(QEMU), *args], capture_output=True, text=True)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(want, r.stderr)

    @unittest.skipUnless(BASH42, "no bash 4.2")
    def test_untyped_first_boots_journal(self):
        # What first_untyped sends over SSH, run here on a fake journal.
        fn = self.T[self.T.index("first_untyped() {"):]
        send = re.search(r"sed -n '([^']+)' \"\$BS/bs1-common\"; echo '(unlock_how root U)'", fn)
        lib = subprocess.run(["sed", "-n", send.group(1), str(BS1 / "bs1-common")], capture_output=True, text=True).stdout
        self.assertRegex(lib, r"(?s)^unlock_how\(\) \{.*\n\}\ncryptsetup_units\(\) \{.*\n\}\n$")
        unit = "_SYSTEMD_UNIT=systemd-cryptsetup@root.service\n"
        mounted = "Mounted /run/systemd/cryptsetup/keydev-root.\n"
        for units, log, want in ((unit, mounted, "drive"), (unit, "", "typed"),
                                 (unit, mounted + "Key file /run/systemd/cryptsetup/keydev-root/backshot1/keys/disk-passphrase missing\n", "typed"),
                                 (unit + unit.replace("root", "luks\\x2dx"), mounted, "two-units")):
            fake = 'journalctl() { case "$*" in *export*) printf %s "$UNITS" ;; *) printf %s "$LOG" ;; esac; }\n'
            r = subprocess.run([BASH, "-s"], input=f"{fake}{lib}{send.group(2)}\n", capture_output=True, text=True,
                               env={**os.environ, "UNITS": units, "LOG": log})
            self.assertEqual(r.stdout.strip(), want, (units, log, r.stderr))

    def test_stage_as_the_driver_does(self):
        # The files "backshot1 stage" sends, and "backshot1 adopt"'s command.
        t = self.T
        st = t[t.index("stage_adopt() {"):]
        st = st[:st.index("\n}\n")]
        drv = (BS1 / "backshot1").read_text()
        scripts = re.search(r'scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([a-z,-]+)\} "root@\$HOST', drv).group(1)
        self.assertIn('"$BS"/bs1-{' + scripts + '}', st)
        for x in ('"$BS/bs1-rustic"', '"$HERE/../ostree_paths.py"', '"$HERE/../holttest1d/judge.py"', '"$TOOLS/bko-holt" "$TOOLS/rustic-bko"',
                  "$bs/bs1.conf", '"sh $bs/bs1-adopt"', "BACKUP_FSTYPE=ext4", "BACKUP_REPO=$REST_URL", "keys/rest-password"):
            self.assertIn(x, st)
        self.assertIn('exec sh \\"\\$d/backshot1/bs1-adopt\\"', drv)

    def test_the_drive_is_bs1_qemus_label(self):
        # Family U's addon names the drive by its label: bs1-qemu.py's drive
        # must open the root the adopt here set up.
        q = load("bs1_qemu_label_under_test", BS1 / "bs1-qemu.py")
        self.assertRegex(self.T, rf"(?m)^SERIAL=S7XMNF0Y787118 LABEL={q.LABEL} ")

    def test_rest_server(self):
        t = self.T
        self.assertIn("'') die \"REST_SERVER=FILE", t)
        self.assertIn("REST_URL=rest:http://bs1@10.0.2.2:$rport/bs1", t)
        self.assertIn('--private-repos --htpasswd-file "$K/rest.htpasswd"', t)
        # Its own login, never the controller's real one.
        self.assertIn('bs1_opts+=(--rest-repo "$REST_URL" --rest-password "$K/rest-password")', t)
        self.assertNotIn(".ssh/backshot1", t[t.index("set -euo pipefail"):])
        self.assertIn('[[ -z $REST_URL ]] || rm -rf "$D/rest"', t)
        self.assertIn('--discard-on-pass --adopted)', t)

    @unittest.skipUnless(shutil.which("restic-rest-server") or shutil.which("rest-server"), "no rest-server here")
    def test_rest_block_runs(self):
        # The script's own REST block, with this machine's rest-server: the
        # login it makes is taken (404), none is refused (401).
        try:
            import bcrypt  # noqa: F401
        except ImportError:
            self.skipTest("no python3 bcrypt")
        t = self.T
        block = t[t.index("# rest_code URL"):t.index("# disk_boot NAME")]
        server = shutil.which("restic-rest-server") or shutil.which("rest-server")
        with tempfile.TemporaryDirectory() as d:
            for x in ("k", "w", "disk"):
                os.mkdir(os.path.join(d, x))
            script = ('set -euo pipefail\nfails=()\ndie() { echo "DIE $*"; exit 1; }\n'
                      'check() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fails+=("$1"); fi; }\n'
                      f'K={d}/k W={d}/w D={d}/disk REST_SERVER={server} rest_pid=""\n'
                      'trap \'[[ -z $rest_pid ]] || kill "$rest_pid"\' EXIT\n'
                      f'{block}\necho "URL=$REST_URL"\n')
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=120)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("ok the throwaway REST server", r.stdout)
            self.assertRegex(r.stdout, r"(?m)^URL=rest:http://bs1@10\.0\.2\.2:[0-9]+/bs1$")
            self.assertEqual(stat.S_IMODE(os.stat(os.path.join(d, "k", "rest-password")).st_mode), 0o600)
            with open(os.path.join(d, "k", "rest.htpasswd")) as f:
                self.assertRegex(f.read(), r"^bs1:\$2[aby]\$")


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


class Bs1QemuFamilyU(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.Q = load("bs1_qemu_kdelinux_bootstrap_under_test", BS1 / "bs1-qemu.py")

    def test_family_u_is_a_drive_family(self):
        Q = self.Q
        self.assertIn("U", Q.DRIVE_FAMILIES)
        self.assertIn(" /boot/loader/addons/bs1-luks.addon.efi -type f ", Q.LUKS_FILES)
        # What lk_u_addon says when the addon has its command line already.
        self.assertIn(f'lk_say "$f {Q.U_UNCHANGED}"', (BS1 / "bs1-luks").read_text())

    class Root:
        def __init__(self, base):
            self.calls, self.base = [], base

        def run(self, cmd, timeout=0):
            self.calls.append(("run", cmd))
            if cmd.startswith("awk"):
                return 0, f"{self.base}\n"
            return 0, ""

        def show(self, cmd, timeout=0):
            self.calls.append(("show", cmd))
            which = "default" if "BOOTS" in cmd else "other"
            return 0, f"BOOT: {which}: PASS\n"

        def reboot(self, proc, command):
            self.calls.append(("reboot", command))
            return True

    class Vm:
        def __init__(self, n):
            self.proc, self.n = None, n

    def test_adopted(self):
        # --adopted (kdelinux-bootstrap-qemu.sh adopts on V1 first): the
        # drive starts with the passphrase, the source boot types nothing,
        # and the first adopt must change no LUKS file.
        t = (BS1 / "bs1-qemu.py").read_text()
        self.assertIn('vm = boot("source", [internal_disk(internal, True), usb_drive], a.luks_typed and not a.adopted)', t)
        self.assertIn('populate = ["-d", tree]', t)
        self.assertIn('f"{tree}/backshot1/keys/disk-passphrase"', t)
        self.assertIn("luks_after_first == luks_before", t)
        self.assertIn('"the source\'s boot, nothing typed: bs1-verify --unlock says UNLOCK=drive"', t)
        with tempfile.TemporaryDirectory() as d:
            self.assertIsNone(self.Q.guest_passphrase(d))
            Path(d, "luks-passphrase").write_bytes(b"abc123\n")
            self.assertEqual(self.Q.guest_passphrase(d), b"abc123")

    def test_sysupdate_boots_by_reboot(self):
        Q = self.Q
        root = self.Root(f"kde-linux_{V1}.efi")
        Q.fails.clear()
        with contextlib.redirect_stdout(io.StringIO()):
            vm, up = Q.sysupdate_boots(root, self.Vm(0), "run1", "/r")
        self.assertEqual((vm.n, up, Q.fails), (0, True, []))
        self.assertEqual([c for k, c in root.calls if k == "reboot"], [f"bootctl set-oneshot kde-linux_{V1}.efi && {Q.REBOOT}", Q.REBOOT])

    def test_sysupdate_boots_typed_are_new_qemus(self):
        Q = self.Q
        root = self.Root(f"kde-linux_{V1}.efi")
        made = []

        def fresh(vm, command, name):
            made.append((vm.n, command, name))
            return self.Vm(vm.n + 1), True

        Q.fails.clear()
        with contextlib.redirect_stdout(io.StringIO()):
            vm, up = Q.sysupdate_boots(root, self.Vm(0), "run1", "/r", fresh)
        self.assertEqual((vm.n, up, Q.fails), (2, True, []))
        self.assertEqual(made, [(0, f"bootctl set-oneshot kde-linux_{V1}.efi && {Q.POWEROFF}", "restored-other"),
                                (1, Q.POWEROFF, "restored-default")])
        self.assertFalse([c for k, c in root.calls if k == "reboot"])
        # A boot that never answers stops there, with the QEMU it made.
        Q.fails.clear()
        with contextlib.redirect_stdout(io.StringIO()):
            vm, up = Q.sysupdate_boots(root, self.Vm(0), "run1", "/r", lambda vm, c, n: (self.Vm(7), False))
        self.assertEqual((vm.n, up), (7, False))
        Q.fails.clear()


class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """secure_boot, the Secure Boot refusal (run on the rescue stick, whose od
    is uutils'): fails closed, as family U's addon is unsigned; checked once
    UEFI is seen, before the disk is released and erased."""
    SB_TEXT = BOOT.read_text()
    SB_ASSIGN = "SECUREBOOT="
    SB_CALL = '! secure_boot || die "Secure Boot is on'
    SB_AFTER = ('[[ -d /sys/firmware/efi/efivars ]] || die',)
    SB_BEFORE = ('release "$DISK"',)

    def sb_body(self):
        return shtools.bash_function(self.SB_TEXT, "secure_boot")

    def sb_run(self, v, first):
        return sh(BOOT_SRC + f'SECUREBOOT="{v}"\n' + (f'PATH="{first}:$PATH"\n' if first else "")
                  + "if secure_boot; then echo on; else echo off; fi\n")


if __name__ == "__main__":
    unittest.main()
