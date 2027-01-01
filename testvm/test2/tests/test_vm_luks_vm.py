"""The helper-VM path for a LUKS volume whose cipher the host's kernel lacks
(docs/design/openkylin.md "HoltTest guest": the openkylin guest's
sm4-xts-plain64 on the farm's Debian kernels, which have no SM4):
testvm/vm-luks-vm (needs, with cryptsetup and modprobe stubbed and a /proc/crypto
of the test's; open's refusals; close of a missing or foreign directory),
testvm/vm-luks-nbd.py's NBD server (the handshake and the commands, by a client
here, and by qemu-io where it is installed), vm-mount's and vm-umount's
blocks for it and for openKylin's tree (kylin_etc_file, run from its text),
and ht1.sh's: every one a t2-only block that keys no HoltTest cell but openkylin's own, and
openKylin's OSTREE_OTHER run on a grub.cfg shaped as grub-mkconfig's.  No
root, no VM, no nbd device."""

import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TESTVM / "test2"))
sys.path.insert(0, str(TESTVM / "test2" / "tests"))
from t2lib import keys  # noqa: E402
import shtools  # noqa: E402

shtools.gnu_first("stat", "touch", "chown", "realpath", "readlink", "sort", "cut", "date", "cp", "sed", "find")

LUKSVM = TESTVM / "vm-luks-vm"
NBD = TESTVM / "vm-luks-nbd.py"
MOUNT = TESTVM / "vm-mount"
UMOUNT = TESTVM / "vm-umount"
HT1 = TESTVM / "holttest1d" / "ht1.sh"
BASH = shutil.which("bash")

# luksDump's output, LUKS2 (openKylin's: an sm4-xts data segment, keyslot
# cryptsetup made with aes, as on a kernel whose AF_ALG refused sm4) and LUKS1.
DUMP2 = """LUKS header information
Version:       	2
Epoch:         	3
UUID:          	5b0a6f2e-1111-4c2d-9e3f-0a1b2c3d4e5f

Data segments:
  0: crypt
	offset: 16777216 [bytes]
	length: (whole device)
	cipher: sm4-xts-plain64
	sector: 512 [bytes]

Keyslots:
  0: luks2
	Key:        256 bits
	Priority:   normal
	Cipher:     aes-xts-plain64
	Cipher key: 256 bits
	PBKDF:      argon2id
"""
DUMP1 = """LUKS header information for /dev/vda3

Version:       	1
Cipher name:   	aes
Cipher mode:   	xts-plain64
Hash spec:     	sha256
"""


def proc_crypto(*names):
    return "".join(f"name         : {n}\ndriver       : {n}-generic\nmodule       : kernel\n\n" for n in names)


class Base(unittest.TestCase):
    def tmpdir(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        return Path(d)

    def stubs(self, dump, crypto):
        """A PATH with cryptsetup printing DUMP (exit 1 for None) and a
        silent modprobe; the /proc/crypto to read."""
        d = self.tmpdir()
        b = d / "bin"
        b.mkdir()
        if dump is None:
            (b / "cryptsetup").write_text("#!/bin/sh\necho 'not a LUKS device' >&2; exit 1\n")
        else:
            (d / "dump").write_text(dump)
            (b / "cryptsetup").write_text(f'#!/bin/sh\n[ "$1" = luksDump ] || exit 9\ncat "{d}/dump"\n')
        (b / "modprobe").write_text("#!/bin/sh\nexit 1\n")
        for f in ("cryptsetup", "modprobe"):
            (b / f).chmod(0o755)
        (d / "crypto").write_text(crypto)
        return {"PATH": f"{b}:{os.environ['PATH']}", "VM_LUKS_VM_PROC_CRYPTO": str(d / "crypto")}

    def luksvm(self, *args, env=None):
        return subprocess.run([BASH, str(LUKSVM), *args], capture_output=True, text=True, timeout=30,
                              env={**os.environ, **(env or {})})


class Needs(Base):
    def test_sm4_missing(self):
        r = self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP2, proc_crypto("aes", "sha256")))
        self.assertEqual((r.returncode, r.stdout), (0, "sm4-xts-plain64\n"), r.stderr)

    def test_host_has_every_cipher(self):
        r = self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP2, proc_crypto("sm4", "aes")))
        self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)

    def test_keyslot_cipher_too(self):
        r = self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP2, proc_crypto("sha256")))
        self.assertEqual((r.returncode, r.stdout), (0, "aes-xts-plain64 sm4-xts-plain64\n"), r.stderr)

    def test_luks1(self):
        self.assertEqual(self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP1, proc_crypto("aes"))).returncode, 1)
        r = self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP1, proc_crypto("sm4")))
        self.assertEqual((r.returncode, r.stdout), (0, "aes-xts-plain64\n"))

    def test_capi_spec_skipped(self):
        dump = DUMP2.replace("cipher: sm4-xts-plain64", "cipher: capi:xts(sm4)-plain64")
        self.assertEqual(self.luksvm("needs", "/dev/vda3", env=self.stubs(dump, proc_crypto("aes"))).returncode, 1)

    def test_name_matched_whole(self):
        """sm4 is no "sm4-ce" driver's name, and a name, not a driver, counts."""
        crypto = "name         : sm4-ce\ndriver       : sm4\n\nname         : aes\n\n"
        self.assertEqual(self.luksvm("needs", "/dev/vda3", env=self.stubs(DUMP2, crypto)).returncode, 0)

    def test_no_header(self):
        self.assertEqual(self.luksvm("needs", "/dev/vda3", env=self.stubs(None, proc_crypto("aes"))).returncode, 2)


class Commands(Base):
    def test_usage(self):
        for args in ((), ("needs",), ("open", "/dev/x", "key", "ro"), ("close",), ("frob", "x")):
            r = self.luksvm(*args)
            self.assertEqual(r.returncode, 2, args)
            self.assertIn("usage: vm-luks-vm", r.stderr, args)

    @unittest.skipIf(os.geteuid() == 0, "open's root check")
    def test_open_needs_root(self):
        r = self.luksvm("open", "/dev/x", "key", "ro", "/nonexistent/dir")
        self.assertEqual(r.returncode, 2)
        self.assertIn("must run as root", r.stderr)

    def test_close_missing_is_done(self):
        d = self.tmpdir()
        r = self.luksvm("close", str(d / "gone"))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_close_refuses_a_foreign_dir(self):
        d = self.tmpdir()
        (d / "keep").write_text("x")
        r = self.luksvm("close", str(d))
        self.assertEqual(r.returncode, 2)
        self.assertIn("isn't a vm-luks-vm directory", r.stderr)
        self.assertTrue((d / "keep").exists())

    def test_close_of_a_dead_helper(self):
        """A marked directory whose QEMU, forward and nbd are gone (pids of
        no such process): removed, nothing signalled."""
        d = self.tmpdir() / "lk"
        d.mkdir()
        (d / ".vm-luks-vm").write_text("")
        for f in ("qemu.pid", "forward.pid"):
            (d / f).write_text("999999999\n")
        r = self.luksvm("close", str(d), env={"VM_LUKS_VM_SOCK_DIR": str(d.parent / "socks")})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(d.exists())

    def test_open_boots_a_throwaway_overlay(self):
        t = LUKSVM.read_text()
        self.assertIn('qemu-img create -q -f qcow2 -b "$(realpath "$img")" -F "$fmt" "$dir/helper.qcow2"', t)
        self.assertIn("cache=none,file=$dev$ro", t)
        self.assertIn("flock", t)
        self.assertIn("/run/lock/backotter-nbd.lock", t)
        self.assertIn('qemu-nbd --connect="$nbd" --format=raw', t)
        self.assertIn("nbd+unix:///?socket=$sock", t)

    def test_socket_path_fits(self):
        """A unix socket's path holds 107 bytes: the forward's is short
        whatever DIR is."""
        r = subprocess.run([BASH, "-c", "SOCK_DIR=/run/vm-luks-vm\n"
                            + re.search(r"^sock_of\(\) .*$", LUKSVM.read_text(), re.M).group(0)
                            + "\nsock_of /bkoscratch/holttest1d/" + "x" * 200 + "/luks-vm/vda3-1234"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(r.stdout, r"^/run/vm-luks-vm/[0-9a-f]{16}\.sock\n$")

    def test_lint(self):
        for s in (LUKSVM, MOUNT, UMOUNT, HT1):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
        sc = shutil.which("shellcheck")
        if sc:
            r = subprocess.run([sc, str(LUKSVM)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout)
        r = subprocess.run([sys.executable, "-m", "py_compile", str(NBD)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)


class NbdServer(Base):
    SIZE = 1 << 20

    def serve(self, *flags):
        d = shtools.sock_dir(self)
        dev = d / "dev"
        dev.write_bytes(bytes(range(256)) * (self.SIZE // 256))
        sock = d / "s.sock"
        p = subprocess.Popen([sys.executable, str(NBD), *flags, str(sock), str(dev)],
                             stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        for _ in range(100):
            if sock.exists():
                break
            time.sleep(0.05)
        self.assertTrue(sock.exists())
        self.assertEqual(sock.stat().st_mode & 0o077, 0)   # bound under umask 077
        return sock, dev

    @staticmethod
    def recvall(s, n):
        b = b""
        while len(b) < n:
            c = s.recv(n - len(b))
            if not c:
                raise EOFError
            b += c
        return b

    def connect(self, sock):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(10)
        s.connect(str(sock))
        self.addCleanup(s.close)
        magic, opt, hflags = struct.unpack(">QQH", self.recvall(s, 18))
        self.assertEqual((magic, opt), (0x4E42444D41474943, 0x49484156454F5054))
        self.assertTrue(hflags & 1)
        s.sendall(struct.pack(">I", 3))   # FIXED_NEWSTYLE | NO_ZEROES
        return s

    def opt(self, s, opt, data=b""):
        s.sendall(struct.pack(">QII", 0x49484156454F5054, opt, len(data)) + data)
        replies = []
        while True:
            magic, o, rtype, ln = struct.unpack(">QIII", self.recvall(s, 20))
            self.assertEqual((magic, o), (0x3E889045565A9, opt))
            replies.append((rtype, self.recvall(s, ln)))
            if rtype == 1 or rtype & 0x80000000:
                return replies

    def go(self, s):
        replies = self.opt(s, 7, struct.pack(">I", 0) + struct.pack(">H", 0))
        self.assertEqual(replies[-1][0], 1)
        info = [r for t, r in replies if t == 3 and r[:2] == b"\0\0"][0]
        size, tflags = struct.unpack(">QH", info[2:])
        return size, tflags

    def cmd(self, s, typ, off, ln, data=b"", handle=7):
        s.sendall(struct.pack(">IHHQQI", 0x25609513, 0, typ, handle, off, ln) + data)
        magic, err, h = struct.unpack(">IIQ", self.recvall(s, 16))
        self.assertEqual((magic, h), (0x67446698, handle))
        return err, (self.recvall(s, ln) if typ == 0 and not err else b"")

    def test_read_write_flush(self):
        sock, dev = self.serve()
        s = self.connect(sock)
        self.assertEqual(self.opt(s, 99)[-1][0], 0x80000001)   # unknown: ERR_UNSUP
        self.assertEqual(self.opt(s, 8)[-1][0], 0x80000001)    # STRUCTURED_REPLY: ERR_UNSUP
        size, tflags = self.go(s)
        self.assertEqual(size, self.SIZE)
        self.assertTrue(tflags & 1)
        self.assertFalse(tflags & 2)
        err, data = self.cmd(s, 0, 4096, 512)
        self.assertEqual((err, data), (0, bytes(range(256)) * 2))
        self.assertEqual(self.cmd(s, 1, 8192, 4, b"BKO!")[0], 0)
        self.assertEqual(self.cmd(s, 3, 0, 0)[0], 0)
        self.assertEqual(self.cmd(s, 0, 8192, 4), (0, b"BKO!"))
        self.assertEqual(self.cmd(s, 4, 0, 4096)[0], 22)   # TRIM: EINVAL
        s.sendall(struct.pack(">IHHQQI", 0x25609513, 0, 2, 9, 0, 0))   # DISC
        self.assertEqual(dev.read_bytes()[8192:8196], b"BKO!")

    def test_read_only(self):
        sock, dev = self.serve("--read-only")
        s = self.connect(sock)
        _, tflags = self.go(s)
        self.assertTrue(tflags & 2)
        self.assertEqual(self.cmd(s, 1, 0, 4, b"nope")[0], 1)   # EPERM
        self.assertEqual(self.cmd(s, 0, 0, 4), (0, bytes(range(4))))
        self.assertEqual(dev.read_bytes()[:4], bytes(range(4)))

    def test_list_and_export_name(self):
        sock, _ = self.serve()
        s = self.connect(sock)
        replies = self.opt(s, 3)
        self.assertEqual(replies[-1][0], 1)
        s.sendall(struct.pack(">QII", 0x49484156454F5054, 1, 3) + b"any")
        size, tflags = struct.unpack(">QH", self.recvall(s, 10))
        self.assertEqual(size, self.SIZE)
        self.assertEqual(self.cmd(s, 0, 0, 2), (0, b"\0\1"))

    @unittest.skipUnless(shutil.which("qemu-io"), "no qemu-io")
    def test_qemu_io(self):
        sock, dev = self.serve()
        url = f"nbd+unix:///?socket={sock}"
        r = subprocess.run(["qemu-io", "-f", "raw", "-c", "write -P 0x5a 65536 4096", "-c", "flush",
                            "-c", "read -P 0x5a 65536 4096", url], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("Pattern verification failed", r.stdout)
        self.assertEqual(dev.read_bytes()[65536:65536 + 4096], b"\x5a" * 4096)
        sock2, _ = self.serve("--read-only")
        r = subprocess.run(["qemu-io", "-r", "-f", "raw", "-c", "read -P 0x00 0 1", f"nbd+unix:///?socket={sock2}"],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


class Blocks(unittest.TestCase):
    """The new code in vm-mount, vm-umount and ht1.sh (HoltTest harness
    files of every Linux cell) sits in t2-only blocks whose globs match no
    variant, so it keys no cell but holt:openkylin, whose entry names them;
    and does nothing unless asked."""

    GLOBS = {"luks-vm", "kylin"}

    def blocks(self, text):
        out, cur = [], None
        for line in text.splitlines(keepends=True):
            m = re.match(r"^[ \t]*#[ \t]*t2-only:[ \t]*(\S+)[ \t]*$", line)
            if m:
                cur = [m.group(1), ""]
                continue
            if re.match(r"^[ \t]*#[ \t]*t2-only-end[ \t]*$", line) and cur:
                out.append(tuple(cur))
                cur = None
                continue
            if cur:
                cur[1] += line
        return out

    def test_keys_no_cell(self):
        # (How many of each: a marker renamed or lost takes its block out of openkylin's key.  A block
        # more or less on purpose changes the count here.)
        for f, want in ((MOUNT, {"luks-vm": 1, "kylin": 6}), (UMOUNT, {"luks-vm": 1}), (HT1, {"luks-vm": 1, "kylin": 5})):
            data = f.read_bytes()
            ours = [(g, b) for g, b in self.blocks(f.read_text()) if g in self.GLOBS]
            self.assertEqual({g: [x for x, _ in ours].count(g) for g in {x for x, _ in ours}}, want, f.name)
            for v in (None, "bigger", "smaller", "reformat-ext4", "reformat-xfs", "degraded", "img", "bs2", "c", "d"):
                kept = keys.only_text(data, v)
                for _, body in ours:
                    self.assertNotIn(body.encode(), kept, (f.name, v))
        for g in self.GLOBS:
            self.assertFalse(set(g) & set("*?[]"), g)

    def test_openkylins_cell_keys_them(self):
        """holt/spec.json's openkylin entry names every one of them (keys.py's only: items), and the two
        files they run; no other entry names any (the other guests' only: items are of blocks of their own)."""
        specs = json.loads((TESTVM / "test2" / "holt" / "spec.json").read_text())
        want = {f"only:testvm/{f.relative_to(TESTVM)}#" + ",".join(sorted({g for g, _ in self.blocks(f.read_text())} & self.GLOBS))
                for f in (MOUNT, UMOUNT, HT1)}
        want |= {"testvm/vm-luks-vm", "testvm/vm-luks-nbd.py"}
        self.assertNotIn("ro-boot", self.GLOBS)
        mageia = {"only:testvm/holttest1d/ht1.sh#mdmonitor"}
        each = {"openkylin": want, "kinoite45": {"only:testvm/holttest1d/ht1.sh#ro-boot"}, "mageia10": mageia, "mageia10-luks": mageia,
                "haiku6": {"only:testvm/holttest1d/ht1-bsd.sh#haiku-sshd"}, "dragonfly6-uefi": {"only:testvm/holttest1d/ht1-bsd.sh#dfly-esp"}}
        for guest, e in specs["entries"].items():
            own = {x for x in e.get("harness") or () if x.startswith("only:") or "vm-luks" in x}
            self.assertEqual(own, each.get(guest, set()), guest)
        self.assertIn("rescuer-uefi.qcow2", specs["entries"]["openkylin"]["rescuer"])   # (the helper's, whose kernel has SM4)
        for f in (MOUNT, UMOUNT, HT1):
            names = keys.only_item(next(x for x in want if x.startswith(f"only:testvm/{f.relative_to(TESTVM)}#")))[1]
            text, why = keys.only_blocks(f.read_bytes(), names)
            self.assertIsNone(why)
            for g, body in self.blocks(f.read_text()):
                self.assertEqual(body.encode() in text, g in self.GLOBS, (f.name, g))

    def test_only_in_blocks(self):
        for f, words in ((MOUNT, ("vm-luks-vm", "kylin_etc_file", "kmiss", "kspec", "klist", "the physical root lacks")),
                         (UMOUNT, ("vm-luks-vm",)),
                         (HT1, ("VM_LUKS_VM_", "grub-editenv", "custom.cfg", "bko-ht1-rollback", "KYLIN_GRUBENV",
                                "kylin_lacks_check", "KYLIN_LACKS"))):
            kept = keys.only_text(f.read_bytes(), None).decode()
            for w in words:
                self.assertNotIn(w, kept, (f.name, w))

    def test_vm_mount_asks_only_when_told(self):
        body = [b for g, b in self.blocks(MOUNT.read_text()) if g == "luks-vm"][0]
        self.assertIn('if [[ -n ${VM_LUKS_VM_IMAGE:-} && -z $snapcore ]]; then', body)
        self.assertIn('if miss=$("$luksvm" needs "$p" 2>/dev/null); then', body)
        self.assertIn('echo "luksvm $lkdir" >>"$state"', body)
        self.assertIn('echo "nbd $lknbd" >>"$state"', body)
        self.assertLess(body.index('"luksvm $lkdir"'), body.index('"nbd $lknbd"'))

    def test_vm_umount_closes(self):
        body = [b for g, b in self.blocks(UMOUNT.read_text()) if g == "luks-vm"][0]
        self.assertIn('luksvm) "$(dirname "$(realpath "$0")")/vm-luks-vm" close "$name"', body)

    def test_ht1_sets_it_for_luks_runs_only(self):
        body = [b for g, b in self.blocks(HT1.read_text()) if g == "luks-vm"][0]
        self.assertIn("if [[ -n $gpass && $VARIANT != img && $VARIANT != bs2 && $RKERN == 0 ]]; then", body)
        for v in ("VM_LUKS_VM_IMAGE=$RESCUER_IMG", "VM_LUKS_VM_KEY=$rkey", "VM_LUKS_VM_PORT=$PORT",
                  "VM_LUKS_VM_DIR=$R/luks-vm", 'VM_LUKS_VM_OPTS="${rfw[*]}"'):
            self.assertIn(v, body)
        kylin = [b for g, b in self.blocks(HT1.read_text()) if g == "kylin"][0]
        self.assertIn("case $G in\nopenkylin*)", kylin)


@unittest.skipUnless(BASH, "needs bash")
class KylinLacks(unittest.TestCase):
    """vm-mount says which of fstab's mount points openKylin's physical root
    lacks, on a line of its own ("-" for none), and ht1.sh's verify holds
    the restored side's line to the source's (kylin_lacks_check): a /data
    load left in the restored root fails it.  Both run from their text."""

    LINE = "vm-mount: openKylin: the physical root lacks: "

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d)

    def lacks(self, fstab, there=()):
        body = [b for g, b in Blocks().blocks(MOUNT.read_text()) if g == "kylin" and "kmiss=" in b][0]
        snip = body[body.index("    kmiss=$(awk"):]
        snip = snip[:snip.index("\n", snip.index("the physical root lacks: ")) + 1]
        mp = self.d / "mp"
        shutil.rmtree(mp, ignore_errors=True)
        for t in there:
            (mp / t).mkdir(parents=True)
        mp.mkdir(exist_ok=True)
        (self.d / "fstab").write_text(fstab)
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nmp={mp}\nfstab_file={self.d}/fstab\n{snip}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stderr

    FSTAB = ("UUID=5b70 / ext4 rw,relatime 0 1\nUUID=1a2b /boot ext4 rw,relatime 0 0\n"
             "UUID=C5CD /boot/efi vfat rw 0 0\nUUID=f911 /backup ext4 noauto 0 0\nUUID=aa /swap swap defaults 0 0\n"
             "UUID=0b11 /data none rw,relatime 0 0\n/data/home /home none defaults,bind 0 0\n")

    def test_vm_mount_says_what_it_lacks(self):
        self.assertEqual(self.lacks(self.FSTAB, ("boot", "backup")), self.LINE + "/data\n")
        self.assertEqual(self.lacks(self.FSTAB, ("boot",)), self.LINE + "/backup /data\n")
        self.assertEqual(self.lacks(self.FSTAB, ("boot", "backup", "data")), self.LINE + "-\n")

    # The custom layout's (openkylin-custom; docs/design/openkylin-custom.md):
    # an XFS physical root with the installer's srv (and backup) in it, a
    # swap partition, /srv and a btrfs /data typed none.
    CUSTOM = ("UUID=0f6c / xfs rw,relatime,attr2,inode64 0 1\nUUID=5d2c /boot ext4 rw,relatime 0 0\n"
              "UUID=A1B2-C3D4 /boot/efi vfat rw 0 0\nUUID=7e8f /backup ext4 noauto 0 0\nUUID=2b3c /srv ext4 rw,relatime 0 0\n"
              "UUID=3c4d none swap defaults 0 0\nUUID=9a8b /data none rw,relatime 0 0\n"
              "/data/home /home none defaults,bind 0 0\n/data/root /root none defaults,bind 0 0\n")

    def test_custom_layout_lacks_data_only(self):
        self.assertEqual(self.lacks(self.CUSTOM, ("boot", "backup", "srv")), self.LINE + "/data\n")
        self.assertEqual(self.lacks(self.CUSTOM, ("boot", "backup")), self.LINE + "/data /srv\n")
        self.assertEqual(self.lacks(self.CUSTOM, ("boot", "backup", "srv", "data")), self.LINE + "-\n")

    def made(self, fstype, ro="yes"):
        """The kylin block's making of the missing mount points, from its
        text, with the host's commands stubbed: what it ran, in order."""
        body = [b for g, b in Blocks().blocks(MOUNT.read_text()) if g == "kylin" and "kmiss=" in b][0]
        snip = body[body.index("    kmiss=$(awk"):body.rstrip().rindex("fi")]
        mp = self.d / "mp"
        shutil.rmtree(mp, ignore_errors=True)
        for t in ("boot", "backup", "srv"):
            (mp / t).mkdir(parents=True)
        (self.d / "fstab").write_text(self.CUSTOM)
        log = self.d / "log"
        log.write_text("")
        stubs = (f'umount() {{ echo "umount $*" >>{log}; }}\n'
                 f'xfs_replay_snapshot() {{ echo "snapshot $*" >>{log}; echo /dev/mapper/vm-mount-1-cow-nbd0p3; }}\n'
                 f'blkid() {{ echo {fstype}; }}\n'
                 f'mount() {{ echo "mount $*" >>{log}; }}\n'
                 'undo() { :; }\ndie() { echo "die $*" >&2; exit 1; }\n')
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nmp={mp}\nfstab_file={self.d}/fstab\nro={ro}\n"
                            f"root=/dev/nbd0p3\n{stubs}{snip}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((mp / "data").is_dir())
        return log.read_text().replace(str(mp), "MP")

    def test_snapshot_of_an_xfs_root_mounts_with_nouuid(self):
        """--ro: the custom layout's XFS root's snapshot mounts with nouuid
        (as mount_fs's every XFS); the default layout's ext4 LV's as ever."""
        self.assertEqual(self.made("xfs"), "umount MP\nsnapshot /dev/nbd0p3\n"
                                           "mount -o nouuid /dev/mapper/vm-mount-1-cow-nbd0p3 MP\nmount -o remount,ro MP\n")
        self.assertEqual(self.made("ext4"), "umount MP\nsnapshot /dev/nbd0p3\n"
                                            "mount /dev/mapper/vm-mount-1-cow-nbd0p3 MP\nmount -o remount,ro MP\n")
        self.assertEqual(self.made("xfs", ro="no"), "")

    def check(self, src, dst, guest="openkylin3sp1"):
        kylin = [b for g, b in Blocks().blocks(HT1.read_text()) if g == "kylin"][0]
        fn = kylin[kylin.index("KYLIN_LACKS="):]
        logs = self.d / "logs"
        logs.mkdir(exist_ok=True)
        for n, line in (("backup-mount.log", src), ("verify-mount.log", dst)):
            (logs / n).write_text("vm-mount: something else\n" + ("" if line is None else self.LINE + line + "\n"))
        r = subprocess.run([BASH, "-c", f'set -uo pipefail\nR={self.d}\nG={guest}\nfails=0\n'
                            'ok() { echo "PASS $*"; }\nbad() { echo "FAIL $*"; fails=$((fails + 1)); }\n'
                            f'{fn}kylin_lacks_check\necho "fails=$fails"\n'],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_ht1_holds_the_restored_side_to_the_source(self):
        out = self.check("/data", "/data")
        self.assertIn("PASS openKylin: the restored physical root lacks the source's mount points, no more and no fewer: /data", out)
        self.assertTrue(out.endswith("fails=0\n"), out)
        out = self.check("/data", "-")
        self.assertIn("FAIL openKylin: the restored physical root lacks -, the source's /data", out)
        self.assertTrue(out.endswith("fails=1\n"), out)
        out = self.check("/data", None)
        self.assertIn("FAIL openKylin: the restored physical root lacks (vm-mount said nothing of it), the source's /data", out)
        out = self.check(None, None)
        self.assertIn("FAIL openKylin: the source's mount said nothing", out)
        self.assertEqual(self.check(None, None, guest="alma10"), "fails=0\n")
        # The custom layout's guest is held to it as the default's.
        out = self.check(None, None, guest="openkylin-custom")
        self.assertIn("FAIL openKylin: the source's mount said nothing", out)
        out = self.check("/data", "/data", guest="openkylin-custom")
        self.assertTrue(out.endswith("fails=0\n"), out)

    def test_ht1_checks_it_in_verify(self):
        text = HT1.read_text()
        verify = text[text.index("\nverify_tree() {"):]
        verify = verify[:verify.index("\n}\n")]
        call = "# t2-only: kylin\n        kylin_lacks_check\n# t2-only-end\n"
        self.assertIn(call, verify)
        self.assertLess(verify.index('"$R/logs/verify-mount.log"'), verify.index(call))
        self.assertLess(verify.index(call), verify.index('exec "$T/vm-umount" "$DST_MP"'))
        self.assertIn('> "$R/logs/backup-mount.log"', text)


class KylinEtc(unittest.TestCase):
    def setUp(self):
        self.mp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.mp)
        text = MOUNT.read_text()
        self.fn = re.search(r"^kylin_etc_file\(\) \{\n.*?^\}\n", text, re.M | re.S).group(0)
        self.dep = "ostree/deploy/openkylin/deploy/ad3f.1"
        (self.mp / self.dep / "etc").mkdir(parents=True)
        self.ovl = self.mp / "ostree/pkgs/ovl-ad3f.1/etc-ovl"
        for l in ("etc-tmpupper", "etc-upper", "etc-lower"):
            (self.ovl / l).mkdir(parents=True)

    def find(self, f="fstab"):
        r = subprocess.run([BASH, "-c", f"mp={self.mp}\n{self.fn}kylin_etc_file {self.dep} {f}"],
                           capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout.strip()

    def test_order(self):
        self.assertEqual(self.find(), (1, ""))
        (self.mp / self.dep / "etc/fstab").write_text("deploy\n")
        self.assertEqual(self.find(), (0, f"{self.mp}/{self.dep}/etc/fstab"))
        for l in ("etc-lower", "etc-upper", "etc-tmpupper"):
            (self.ovl / l / "fstab").write_text(l)
            self.assertEqual(self.find(), (0, f"{self.ovl}/{l}/fstab"))

    @unittest.skipUnless(os.geteuid() == 0, "a whiteout is a character device: mknod needs root")
    def test_whiteout(self):
        (self.ovl / "etc-lower/fstab").write_text("x")
        os.mknod(self.ovl / "etc-upper/fstab", 0o600 | 0o020000, os.makedev(0, 0))
        self.assertEqual(self.find(), (1, ""))


@unittest.skipUnless(BASH, "needs bash")
class KylinRoot(unittest.TestCase):
    """HoltTest1 run oky2: openKylin's installer copies its fstab into the
    physical root's etc too, so vm-mount's root search took that one and
    never ran mount_ostree: no ostree_dep, so the openKylin steps (/data's
    mount point made in a snapshot, /backup) never ran, and fstab's /data
    failed ("mount point does not exist").  The root search's kylin block
    takes mount_ostree there anyway, and the openKylin steps don't hang on
    ostree_dep.  Both run from vm-mount's text."""

    def setUp(self):
        self.mp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.mp)
        (self.mp / "etc").mkdir()
        (self.mp / "etc/fstab").write_text("UUID=5b70 / ext4 rw,relatime 0 1\n")
        (self.mp / "ostree/deploy/openkylin/deploy/ad3f.1/etc").mkdir(parents=True)
        (self.mp / "ostree/pkgs/ovl-ad3f.1/etc-ovl/etc-lower").mkdir(parents=True)

    def loop_block(self):
        text = MOUNT.read_text()
        loop = text[text.index('for p in "${parts[@]}"; do\n    [[ -z $root ]] || break\n'):]
        loop = loop[:loop.index("\ndone\n")]
        get = '    fstab=$(guest_file "$mp" /etc/fstab || true)\n'
        generic = '    if [[ -z $fstab ]] && mount_ostree "$p" "$type"; then root=$p; break; fi\n'
        self.assertIn(get, loop)
        self.assertIn(generic, loop)
        between = loop[loop.index(get) + len(get):loop.index(generic)]
        blocks = [b for g, b in Blocks().blocks(between) if g == "kylin"]
        self.assertEqual(len(blocks), 1, "no kylin block between the physical root's fstab and mount_ostree")
        return blocks[0]

    def search(self, ostree_rc=0, fstab=True):
        block = self.loop_block()
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nmp={self.mp}\nroot=''\ntype=ext4\n"
                            f'mount_ostree() {{ echo "mount_ostree $*"; return {ostree_rc}; }}\n'
                            f"for p in /dev/mapper/vmm-nbd0-kylin--vg-root; do\n"
                            f"    fstab={self.mp / 'etc/fstab' if fstab else ''}\n{block}"
                            '    echo "on: fstab=$fstab"\ndone\necho "root=$root"\n'],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout, r.stderr

    def test_physical_fstab_still_takes_mount_ostree(self):
        out, err = self.search()
        self.assertEqual(out, "mount_ostree /dev/mapper/vmm-nbd0-kylin--vg-root ext4\n"
                              "root=/dev/mapper/vmm-nbd0-kylin--vg-root\n")
        self.assertEqual(err, "")

    def test_no_deployment_fstab_keeps_the_physical_one(self):
        out, err = self.search(ostree_rc=1)
        self.assertEqual(out, f"mount_ostree /dev/mapper/vmm-nbd0-kylin--vg-root ext4\n"
                              f"on: fstab={self.mp}/etc/fstab\nroot=\n")
        self.assertIn("vm-mount: openKylin: no deployment's fstab", err)

    def test_other_roots_untouched(self):
        shutil.rmtree(self.mp / "ostree/pkgs")
        self.assertEqual(self.search(), (f"on: fstab={self.mp}/etc/fstab\nroot=\n", ""))
        # (No physical fstab: the generic mount_ostree line's, as before.)
        (self.mp / "ostree/pkgs/ovl-ad3f.1/etc-ovl").mkdir(parents=True)
        self.assertEqual(self.search(fstab=False), ("on: fstab=\nroot=\n", ""))

    def is_kylin(self, ostree_dep):
        body = [b for g, b in Blocks().blocks(MOUNT.read_text()) if g == "kylin" and "kmiss=" in b][0]
        cond = re.search(r"^if (.*); then\n    kylin=yes\n", body, re.M).group(1)
        r = subprocess.run([BASH, "-c", f"mp={self.mp}\nostree_dep={ostree_dep}\n"
                            f"if {cond}; then echo yes; else echo no; fi"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def test_openkylin_steps_without_ostree_dep(self):
        self.assertEqual(self.is_kylin(""), "yes")
        self.assertEqual(self.is_kylin("ostree/deploy/openkylin/deploy/ad3f.1"), "yes")
        shutil.rmtree(self.mp / "ostree/deploy")
        self.assertEqual(self.is_kylin(""), "no")
        shutil.rmtree(self.mp / "ostree/pkgs")
        self.assertEqual(self.is_kylin("ostree/deploy/x/deploy/y.0"), "no")


class KylinGrubOther(unittest.TestCase):
    """ht1.sh's OSTREE_OTHER and OSTREE_UNSET for openKylin, on a grub.cfg
    shaped as the oky1 guest's (kylin's grub2-generate: the default's plain
    entry, then the submenu "System Restore Mode" whose entries sit at
    column 0, the other deployment's only one "Factory Restore" with
    factory-restore), its paths moved into the test's directory,
    grub-editenv stubbed (its calls logged, "list" the test's grubenv)."""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d)
        kylin = [b for g, b in Blocks().blocks(HT1.read_text()) if g == "kylin"][0]
        self.other = re.search(r"^OSTREE_OTHER='(.*?)'\n", kylin, re.M | re.S).group(1)
        self.unset = re.search(r"^OSTREE_UNSET='(.*?)'\n", kylin, re.M | re.S).group(1)
        self.state = re.search(r"^KYLIN_GRUBENV='(.*?)'\n", kylin, re.M | re.S).group(1)
        for n in (0, 1):
            (self.d / f"deploy/ad3f.{n}").mkdir(parents=True)
        (self.d / "boot.0/openkylin/0c11").mkdir(parents=True)
        (self.d / "boot.0/openkylin/0c11/0").symlink_to(self.d / "deploy/ad3f.1")
        (self.d / "boot.0/openkylin/0c11/1").symlink_to(self.d / "deploy/ad3f.0")
        (self.d / "bin").mkdir()
        (self.d / "bin/grub-editenv").write_text(
            f'#!/bin/sh\necho "$@" >>"{self.d}/editenv"\n[ "$2" != list ] || cat "{self.d}/env"\n')
        (self.d / "bin/grub-editenv").chmod(0o755)
        (self.d / "bin/sync").write_text("#!/bin/sh\n")
        (self.d / "bin/sync").chmod(0o755)
        (self.d / "grub").mkdir()
        (self.d / "grub/grubenv").write_text("# GRUB Environment Block\n" + "#" * 999)
        (self.d / "env").write_text("")

    def sh(self, script, booted="0"):
        (self.d / "cmdline").write_text(f"BOOT_IMAGE=/x root=UUID=5b70 rw ostree={self.d}/boot.0/openkylin/0c11/{booted} quiet\n")
        script = (script.replace("/proc/cmdline", str(self.d / "cmdline"))
                  .replace("g=/boot/grub", f"g={self.d}/grub").replace("/boot/grub/", f"{self.d}/grub/"))
        self.assertNotIn("/boot/", script)
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{self.d}/bin:{os.environ['PATH']}"})
        return r.returncode, r.stdout.strip(), r.stderr

    def run_other(self, cfg, booted="0"):
        (self.d / "grub/grub.cfg").write_text(cfg)
        return self.sh(self.other, booted)

    def entry(self, title, dep, mode="", n=0):
        args = f"root=UUID=5b70 rw ostree={self.d}/boot.0/openkylin/0c11/{dep} quiet splash resume=UUID=89fc  {mode}".rstrip()
        return (f"menuentry '{title}' --class gnu-linux --class gnu --class os --unrestricted 'ostree-{n}-a1b9' {{\n"
                "load_video\nset gfxpayload=keep\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root a1b9\n"
                f"linux /ostree/openkylin-0c11/vmlinuz-7.0.0-4-generic {args}\n"
                "initrd /ostree/openkylin-0c11/initramfs-7.0.0-4-generic.img\n}\n")

    def cfg(self):
        return ("### BEGIN /etc/grub.d/00_header ###\nif [ -s $prefix/grubenv ]; then\n  load_env\nfi\n"
                'if [ "${next_entry}" ] ; then\n   set default="${next_entry}"\n   set next_entry=\n   save_env next_entry\n'
                '   set boot_once=true\nelse\n   set default="0"\nfi\n'
                "### BEGIN /etc/grub.d/15_ostree ###\n" + self.entry("openkylin v3.0 community amd64", 0)
                + "submenu 'System Restore Mode - openkylin v3.0' --unrestricted 'ostree-0-a1b9' {\n"
                + self.entry("System Restore - openkylin v3.0", 0, "restore")
                + self.entry("Factory Restore - openkylin v3.0", 1, "factory-restore", 1) + "}\n"
                + "### BEGIN /etc/grub.d/41_custom ###\nif [ -f  ${config_directory}/custom.cfg ]; then\n"
                "  source ${config_directory}/custom.cfg\nfi\n")

    def custom(self):
        return (self.d / "grub/custom.cfg").read_text()

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_one_boot_of_the_other_deployment_less_its_restore_mode(self):
        rc, out, err = self.run_other(self.cfg(), "0")
        self.assertEqual((rc, out), (0, "bko-ht1-rollback"), err)
        self.assertEqual((self.d / "editenv").read_text().splitlines()[-1],
                         f"{self.d}/grub/grubenv set next_entry=bko-ht1-rollback")
        c = self.custom()
        self.assertTrue(c.startswith(f"# bko-ht1: one boot of {self.d}/deploy/ad3f.0 "), c)
        self.assertIn('menuentry "bko-ht1: ad3f.0" --id bko-ht1-rollback {\n', c)
        self.assertIn(f"linux /ostree/openkylin-0c11/vmlinuz-7.0.0-4-generic root=UUID=5b70 rw "
                      f"ostree={self.d}/boot.0/openkylin/0c11/1 quiet splash resume=UUID=89fc\n", c)
        self.assertIn("initrd /ostree/openkylin-0c11/initramfs-7.0.0-4-generic.img\n}\n", c)
        self.assertNotIn("restore", c.split("\n", 1)[1])
        rc, out, err = self.run_other(self.cfg().replace("/0c11/1 ", "/0c11/X ").replace("/0c11/0 ", "/0c11/1 ")
                                      .replace("/0c11/X ", "/0c11/0 "), "1")
        self.assertEqual(rc, 1, "custom.cfg there already")
        self.assertIn("is there already", err)
        (self.d / "grub/custom.cfg").unlink()
        rc, out, err = self.run_other(self.cfg().replace("/0c11/1 ", "/0c11/X ").replace("/0c11/0 ", "/0c11/1 ")
                                      .replace("/0c11/X ", "/0c11/0 "), "1")
        self.assertEqual((rc, out), (0, "bko-ht1-rollback"), err)
        self.assertIn(f"ostree={self.d}/boot.0/openkylin/0c11/0 quiet", self.custom())
        self.assertIn('menuentry "bko-ht1: ad3f.1"', self.custom())

    def test_a_plain_entry_first(self):
        cfg = self.cfg() + self.entry("openkylin (rollback)", 1, n=1)
        rc, out, err = self.run_other(cfg, "0")
        self.assertEqual(rc, 0, err)
        self.assertNotIn("factory", self.custom())

    def test_refused(self):
        same = self.cfg().replace("/0c11/1 ", "/0c11/0 ")
        rc, _, err = self.run_other(same, "0")
        self.assertEqual(rc, 1)
        self.assertIn("0 GRUB entries", err)
        (self.d / "deploy/ad3f.2").mkdir()
        (self.d / "boot.0/openkylin/0c11/2").symlink_to(self.d / "deploy/ad3f.2")
        rc, _, err = self.run_other(self.cfg() + self.entry("third", 2), "0")
        self.assertEqual(rc, 1)
        self.assertIn("besides the booted", err)
        rc, _, err = self.run_other(self.cfg().replace("factory-restore", "kybackup-restore=1"), "0")
        self.assertEqual(rc, 1)
        self.assertIn("keeps a restore-mode argument", err)
        (self.d / "env").write_text("next_entry=\n")
        rc, _, err = self.run_other(self.cfg(), "0")
        self.assertEqual(rc, 1)
        self.assertIn("has a next_entry already", err)
        (self.d / "env").write_text("")
        (self.d / "grub/grubenv").write_text("")
        rc, _, err = self.run_other(self.cfg(), "0")
        self.assertEqual(rc, 1)
        self.assertIn("GRUB would load none", err)
        self.assertFalse((self.d / "grub/custom.cfg").exists())
        self.assertNotIn(" set ", (self.d / "editenv").read_text())

    def test_editenv_failing_leaves_no_custom_cfg(self):
        (self.d / "bin/grub-editenv").write_text('#!/bin/sh\n[ "$2" = list ] || exit 1\n')
        rc, out, _ = self.run_other(self.cfg(), "0")
        self.assertEqual((rc, out), (1, ""))
        self.assertFalse((self.d / "grub/custom.cfg").exists())

    def test_unset_and_the_proof(self):
        rc, before, err = self.sh(self.state)
        self.assertEqual(rc, 0, err)
        self.assertTrue(before.endswith("\nno custom.cfg"), before)
        rc, _, err = self.run_other(self.cfg(), "0")
        self.assertEqual(rc, 0, err)
        rc, during, _ = self.sh(self.state)
        self.assertIn("\ncustom.cfg ", during)
        rc, _, err = self.sh(self.unset)
        self.assertEqual(rc, 0, err)
        self.assertFalse((self.d / "grub/custom.cfg").exists())
        self.assertEqual((self.d / "editenv").read_text().splitlines()[-1], f"{self.d}/grub/grubenv unset next_entry")
        rc, after, _ = self.sh(self.state)
        self.assertEqual(after, before)
        (self.d / "grub/custom.cfg").write_text("menuentry 'mine' {\n}\n")
        rc, _, err = self.sh(self.unset)
        self.assertEqual(rc, 1)
        self.assertIn("not made by ht1.sh", err)
        self.assertTrue((self.d / "grub/custom.cfg").exists())

    def test_ostree_source_proves_it_for_openkylin(self):
        text = HT1.read_text()
        src = text[text.index("ostree_source() {"):text.index("\n}\n", text.index("ostree_source() {"))]
        blocks = [b for g, b in Blocks().blocks(src) if g == "kylin"]
        self.assertEqual(len(blocks), 2)
        for b, f in zip(blocks, ("before", "after")):
            self.assertEqual(b.strip(), f'[[ $G != openkylin* ]] || sshk "$gkey" "$KYLIN_GRUBENV" > "$L/source-grubenv-{f}.txt" 2>&1')
        self.assertLess(src.index("source-grubenv-before.txt\" 2>&1\n# t2-only: kylin"), src.index("$OSTREE_OTHER"))
        self.assertGreater(src.index("source-grubenv-after.txt\" 2>&1\n# t2-only: kylin"), src.index("$OSTREE_UNSET"))


if __name__ == "__main__":
    unittest.main()
