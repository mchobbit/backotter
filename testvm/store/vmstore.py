"""vm-store: content-addressed copies of the test guests' disk images.

The logic behind testvm/vm-store (docs/design/image-store.md is the
contract).  One tree shape serves every role:

    ROOT/store.json                     {"schema":1,"role":"master|mirror|cache",...}
    ROOT/objects/sha256-HEX.qcow2       disk objects, 0444, never changed
    ROOT/objects/sha256-HEX.file        sidecar objects, 0400
    ROOT/objects/.incoming/             staging on the same file system
    ROOT/guests/G/versions/VID.json     a version's manifest, never rewritten
    ROOT/guests/G/versions/VID.json.sha256
    ROOT/guests/G/latest                "VID MANIFEST-SHA256"
    ROOT/live/G/VID/G/                  a version made into a guest folder
    ROOT/used/OBJECT                    a stamp: its mtime is the last ensure
    ROOT/forms/OBJECT.json              OBJECT holds its zstd form in its place (compress, section 3.0b)
    $BKO_WORK/vms/G -> ROOT/live/G/VID/G   a cache host's guest, made by link (gc rule f)
    ROOT/lock                           fetch, materialize and gc, one at a time
    ROOT/holds/in.NAME/TOKEN            a build's hold on an inputs version (docs/design/iso-store.md 1.7)
    /bkoscratch/rebuild-inputs/NAME -> ROOT/live/in.NAME/VID/in.NAME   link --inputs (reflink copies, 0555 dirs)

Chopin's root is the mirror, the only publisher; Bigfoot's is the master,
written only by push (rsync into its staging, then mv), and only Chopin
talks to it; the other hosts' are caches, filled from Chopin by ensure (from
hosts.json's store-mirror host, unless VM_STORE_SOURCES names the sources) and
emptied by gc.  stdout carries only the
result; everything else goes to stderr.

From Chopin, over ssh to each cache host (VM_STORE_CACHE_HOSTS, else hosts.json's
enabled amd64 rows with the cache role; never Bigfoot):

    vm-store relink-caches [GUEST...] [--hosts NAME,...] [--existing] [--offline] [--dry-run] [--json]
        each host's own `vm-store link G` (publish does it for what it moved, unless --no-relink)
    vm-store status --farm [--json]
        each host's vms/G against latest; `skew: N` (exit 0 none, 1 some, 3 a host down)

Disks are stored as zstd forms (section 3.0b): publish stores a g version's that way,
and `vm-store compress GUEST... | --all [--stateless] [--dry-run] [--json]` puts the forms
of raw objects in their place (on the mirror only those Bigfoot holds), re-encodes a full
vms/ onto them (Chopin), and on a cache adopts the mirror's forms.
"""

from __future__ import annotations

import argparse
import contextlib
import datetime
import errno
import fcntl
import fnmatch
import hashlib
import json
import os
import re
import secrets
import shlex
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

SCHEMA = 1
TOOL = "vm-store/1"
TESTVM = Path(__file__).resolve().parent.parent
DEFAULT_MIRROR = "/bkoscratch/bko-store"
DEFAULT_CACHE = "/bkoscratch/bko-cache"
# D1: bt's top level, which the gmk backups copy without --del (append-only there);
# the staging dot-dir on the same dataset is never backed up.
DEFAULT_BF_ROOT = "/media/DantePool/bt/BkoStore"
DEFAULT_BF_STAGE = "/media/DantePool/bt/.bko-staging"
DEFAULT_BF_HOST = "m@bigfoot.local"
DEFAULT_SCAN = "/mnt/bko-ram /dev/shm /bkoscratch"
# Trees gc's overlay scan never walks: tool trees and chroots that hold no overlay of a
# store object (the Test2 gate's Arch chroot, /bkoscratch/tools/arch-root, root's 0700 dirs).
DEFAULT_SCAN_SKIP = "/bkoscratch/tools"
FLEET_LOCK = ".vm-update.fleet.lock"                       # vm-update's, in vms/
SSH_OPTS = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-o", "ServerAliveInterval=15"]
SSH_E = "ssh " + " ".join(SSH_OPTS)
REMOTE_TIMEOUT = 120
DEFAULT_RELINK_TIMEOUT = 7200              # VM_STORE_RELINK_TIMEOUT: one cache host's relink, in all
HOSTS_JSON = TESTVM / "hosts.json"         # the cache hosts, unless VM_STORE_CACHE_HOSTS names them
REMOTE_VM_STORE = "~/backotter-work/testvm/vm-store"       # each cache host's own, run by relink-caches
DEFAULT_RSYNC_TIMEOUT = 300                # VM_STORE_RSYNC_TIMEOUT: rsync --timeout to and from Bigfoot
# Bigfoot's health probe (bigfoot_health): the whole ssh round trip, and each step on
# Bigfoot (4 steps of STEP + timeout's 2 s grace, plus ssh's connect, fit in the whole).
# Kernel lines that mean a disk's USB bridge reset or dropped (the 2026-11-13 DantePool
# suspension: hub resets behind 4-1.4); an ERE, run by grep there and re here.
BF_PROBE_TIMEOUT = 45
BF_STEP_TIMEOUT = 5
# Bigfoot's xfer.lock (one stream at a time): rsync's --timeout also counts the silent
# wait for the lock, so each try's flock gives up first, with XFER_BUSY (no rsync exit
# status), and run_xfer tries again until XFER_LOCK_WAIT has gone by.
XFER_BUSY = 99
XFER_LOCK_WAIT = 3600
USB_RESET_ERE = r"usb [0-9]+-[0-9.]+: .*(reset .*USB device|USB disconnect|device descriptor read.*error|error -71)"
BIG_SIDECAR = 64 << 20
INCOMING_MAX_AGE = 7 * 86400
BLIND_AGE = 7 * 86400
PRIV_PROBE_TIMEOUT = 10                    # gc's `sudo -n true`, once per run (Priv)
PRIV_TIMEOUT = 60                          # each privileged look at one unreadable path
DEFAULTS = {"cache": {"cap": "100G", "floor": "100G"}, "mirror": {"cap": None, "floor": "200G"},
            "master": {"cap": None, "floor": None}}
OBJ_RE = re.compile(r"sha256-([0-9a-f]{64})\.(qcow2|file)")
VID_RE = re.compile(r"[gi][0-9a-f]{16}")
GUEST_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._+-]*")
HEX64 = re.compile(r"[0-9a-f]{64}")
LINK_TMP_RE = re.compile(r"\.(.+)\.vm-store-link\.(\d+)")      # link's temp link in vms/
# Sidecars not stored (section 1.8): logs, vm-update's working files, locks,
# this host's records, install media.  Matched against each name in the path.
SKIP_GLOBS = ["*.log", "build.exit", "*.png", ".vm-update*", "*.lock", "image-stat.json", "image-fingerprint.json",
              "rebuild-boot*", "*.iso", "*.iso.*", "*.img", "*.img.*", "*.raw*", "*.tar*", "*.tgz", "*.xz",
              "*.bz2", "*.zst", ".vm-store.json"]
# Rebuild inputs (manifest kind "inputs", docs/design/iso-store.md): entries in.NAME, one per
# /bkoscratch/rebuild-inputs/NAME folder, linked there by `link --inputs`.
INPUTS = "inputs"
INPUTS_PREFIX = "in."
DEFAULT_INPUTS_DIR = "/bkoscratch/rebuild-inputs"           # VM_STORE_INPUTS_DIR
DEFAULT_INPUTS_ATTIC = "/bkoscratch/iso-attic"              # VM_STORE_INPUTS_ATTIC: link --adopt's moved folders
DEFAULT_INPUTS_CAP = "120G"                                 # the mirror's inputs_cap (D7)
DEFAULT_INPUTS_HOT = "7d"                                   # VM_STORE_INPUTS_HOT: a stamp keeps an inputs version (mirror)
DEFAULT_WT_GLOB = "/bkoscratch/*-wt"                        # VM_STORE_INPUTS_WT: status --inputs' OS-session dirs
KEEP_HOT_FILE = Path(__file__).resolve().parent / "inputs-keep-hot"
HOLD_PID_HOURS = 72                                         # caps a pid hold whose owner can't be checked
HOLD_HOURS = 12                                             # a hold without a pid
TOKEN_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._+-]{0,127}")
# Section 1.4: what an inputs folder's walk leaves out (files; dirs), and what refuses it.
INPUT_SKIP = ["*.part", "*.part.*", "*.joined", ".partial", "*.pid", "*.log", "dl.log"]
INPUT_DERIVED = ["*-auto-part-*.iso*", "*-bko-*.iso*"]       # a builder's cache (qubes43, proxmox9), not an input
INPUT_SCRATCH_DIRS = ["x", "peek", "extract", "inspect", "try[0-9]*"]
PART_N_RE = re.compile(r".+\.part\.\d+")                   # a live split download
# status --inputs: install media in an OS session's *-wt dir (guest disks, *.qcow2, are not)
MEDIA_GLOBS = ["*.iso", "*.img", "*.img.*", "*.raw", "*.raw.*", "*.erofs", "*.squashfs", "*.sfs", "*.txz",
               "*.tar.*", "*.tgz", "*.zst"]


class StoreError(Exception):
    rc = 1


class Usage(StoreError):
    rc = 2


class Busy(StoreError):
    rc = 3


class NoRoom(StoreError):
    rc = 4


class Unreachable(StoreError):
    """A source or Bigfoot didn't answer."""


class Unhealthy(Unreachable):
    """Bigfoot answered, but its pool isn't fit to use (bigfoot_gate)."""


class NoEntry(StoreError):
    """No such rebuild-inputs entry (in.NAME) anywhere a source answered: rebuild-one's cue to
    fall back to vms/G (iso-store.md section 3.1)."""
    rc = 6


def say(msg: str) -> None:
    print(f"vm-store: {msg}", file=sys.stderr, flush=True)


def gib(n: int | float) -> str:
    return f"{n / (1 << 30):.2f} GiB"


def utc_now() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_size(text: str | int | None) -> int | None:
    """100G, 512M, 3GiB, 0, or bytes; binary units.  None/"" stays None."""
    if text is None or text == "":
        return None
    if isinstance(text, int):
        return text
    m = re.fullmatch(r"\s*(\d+(?:\.\d+)?)\s*([KMGTP]?)(?:i?B)?\s*", str(text), re.I)
    if not m:
        raise Usage(f"not a size: {text!r} (e.g. 100G)")
    return int(float(m.group(1)) * (1 << (10 * " KMGTP".index(m.group(2).upper() or " "))))


def parse_age(text: str) -> int:
    m = re.fullmatch(r"\s*(\d+)\s*([smhd]?)\s*", text)
    if not m:
        raise Usage(f"not an age: {text!r} (e.g. 24h)")
    return int(m.group(1)) * {"": 1, "s": 1, "m": 60, "h": 3600, "d": 86400}[m.group(2)]


def in_window(spec: str, now: datetime.datetime | None = None) -> bool:
    """Whether NOW (local time) is inside HH:MM-HH:MM, which may wrap midnight."""
    m = re.fullmatch(r"(\d\d?):(\d\d)-(\d\d?):(\d\d)", spec.strip())
    if not m:
        raise Usage(f"VM_STORE_WINDOW is not HH:MM-HH:MM: {spec!r}")
    a, b = int(m[1]) * 60 + int(m[2]), int(m[3]) * 60 + int(m[4])
    now = now or datetime.datetime.now()
    t = now.hour * 60 + now.minute
    return a <= t < b if a <= b else (t >= a or t < b)


# --- Files ---------------------------------------------------------------------------

def fsync_dir(d: Path | str) -> None:
    fd = os.open(d, os.O_RDONLY)
    try:
        os.fsync(fd)
    except OSError as e:                       # some file systems refuse it on a directory
        if e.errno not in (errno.EINVAL, errno.EBADF):
            raise
    finally:
        os.close(fd)


def fsync_file(path: Path | str) -> None:
    """Push PATH's data to disk before anything durable names it (a plain copy on
    XFS can otherwise come back short or empty after a power loss)."""
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def write_atomic(path: Path, data: bytes | str, mode: int = 0o644) -> None:
    """tmp, fsync, chmod, rename, fsync of the directory."""
    if isinstance(data, str):
        data = data.encode()
    tmp = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.chmod(tmp, mode)
    os.rename(tmp, path)
    fsync_dir(path.parent)


def allocated(path: Path | str) -> int:
    try:
        return os.lstat(path).st_blocks * 512
    except OSError:
        return 0


def tree_allocated(path: Path) -> int:
    total = 0
    for dp, _dns, fns in os.walk(path):
        total += sum(allocated(os.path.join(dp, f)) for f in fns)
    return total


def free_bytes(path: Path | str) -> int:
    st = os.statvfs(path)
    return st.f_bavail * st.f_frsize


_GNU = {}


def gnu(tool: str) -> bool:
    """Whether TOOL here is GNU coreutils' (the hosts), not BSD's (the Mac)."""
    if tool not in _GNU:
        try:
            r = subprocess.run([tool, "--version"], capture_output=True, text=True)
            _GNU[tool] = r.returncode == 0 and "GNU" in r.stdout
        except OSError:
            _GNU[tool] = False
    return _GNU[tool]


def sha256_file(path: Path | str) -> str:
    """nice -n19 sha256sum where there is GNU's, else hashlib."""
    if gnu("sha256sum"):
        r = subprocess.run(["nice", "-n19", "sha256sum", "--", str(path)], capture_output=True, text=True)
        if r.returncode != 0:
            raise StoreError(f"sha256sum {path}: {r.stderr.strip()}")
        return r.stdout.split()[0]
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run_child(cmd: list[str], **kw) -> int:
    """Run CMD in a session of its own (a signal to its group spares us); stop it
    if we are stopped.  Its stdout goes to our stderr."""
    try:
        kw.setdefault("stdout", sys.stderr.fileno())
    except (AttributeError, OSError, ValueError):   # a StringIO (the tests)
        kw.setdefault("stdout", 2)
    try:
        p = subprocess.Popen(cmd, start_new_session=True, **kw)
    except OSError as e:
        raise StoreError(f"{cmd[0]}: {e}")
    try:
        return p.wait()
    except BaseException:
        p.terminate()
        try:
            p.wait(10)
        except subprocess.TimeoutExpired:
            p.kill()
        raise


class ReflinkFailed(StoreError):
    """copy_file(how="reflink") couldn't reflink: nothing is left at DST."""


_REFLINK: dict[tuple[int, int], bool] = {}


def reflink_ok(src: Path | str, dest_dir: Path) -> bool:
    """Whether cp --reflink=always of SRC into DEST_DIR should work: GNU cp, one
    file system, and a probe file in DEST_DIR reflinks (once per file system)."""
    if not gnu("cp"):
        return False
    try:
        a, b = os.stat(src).st_dev, os.stat(dest_dir).st_dev
    except OSError:
        return False
    if a != b:
        return False
    if (a, b) not in _REFLINK:
        tok = secrets.token_hex(8)
        p, q = dest_dir / f"probe.{tok}", dest_dir / f"probe.{tok}.copy"
        try:
            p.write_bytes(b"vm-store reflink probe\n" * 200)
            r = subprocess.run(["cp", "--reflink=always", "--", str(p), str(q)], capture_output=True, text=True)
            _REFLINK[(a, b)] = r.returncode == 0
        except OSError:
            return False
        finally:
            for f in (p, q):
                with contextlib.suppress(FileNotFoundError):
                    f.unlink()
    return _REFLINK[(a, b)]


def copy_file(src: Path, dst: Path, how: str = "auto") -> str:
    """SRC to DST: cp --reflink=always, else cp --sparse=always ("plain").
    Without GNU cp (the Mac) a sparse copy of our own.  HOW "reflink" is a
    reflink or ReflinkFailed, never a copy."""
    if how == "reflink":
        r = subprocess.run(["cp", "--reflink=always", "--", str(src), str(dst)], capture_output=True,
                           text=True) if gnu("cp") else None
        if r is not None and r.returncode == 0:
            return "reflink"
        with contextlib.suppress(FileNotFoundError):
            dst.unlink()
        raise ReflinkFailed(f"cp --reflink=always {src}: {r.stderr.strip() if r else 'no GNU cp here'}")
    if gnu("cp"):
        if how == "auto":
            r = subprocess.run(["cp", "--reflink=always", "--", str(src), str(dst)], capture_output=True, text=True)
            if r.returncode == 0:
                return "reflink"
            with contextlib.suppress(FileNotFoundError):
                dst.unlink()
        r = subprocess.run(["cp", "--sparse=always", "--", str(src), str(dst)], capture_output=True, text=True)
        if r.returncode != 0:
            raise StoreError(f"cp {src}: {r.stderr.strip()}")
        return "plain"
    block = 1 << 20
    zero = bytes(block)
    with open(src, "rb") as i, open(dst, "wb") as o:
        while chunk := i.read(block):
            if chunk == zero[:len(chunk)]:
                o.seek(len(chunk), os.SEEK_CUR)
            else:
                o.write(chunk)
        o.truncate()
        o.flush()
        os.fsync(o.fileno())
    return "plain"


def in_store(path: Path | str) -> bool:
    """Whether PATH is a store object: its realpath lies in (or below) some ROOT/objects/
    whose ROOT holds store.json.  By path, not by permission.  Other files under a
    root (a scratch guest, an overlay) are not objects."""
    d = os.path.dirname(os.path.realpath(path))
    while d not in ("/", ""):
        if os.path.basename(d) == "objects" and os.path.isfile(os.path.join(os.path.dirname(d), "store.json")):
            return True
        d = os.path.dirname(d)
    return False


# --- qcow2 headers and QEMU's locks --------------------------------------------------

def qcow2_header(path: Path | str, strict: bool = False) -> dict | None:
    """The fields of a qcow2 header vm-store needs, or None if PATH isn't qcow2.
    STRICT: an OSError (unreadable, missing) is raised, not taken for "not qcow2"."""
    try:
        with open(path, "rb") as f:
            hdr = f.read(104)
            if len(hdr) < 72 or hdr[:4] != b"QFI\xfb":
                return None
            version, b_off, b_len = struct.unpack(">IQI", hdr[4:20])
            size = struct.unpack(">Q", hdr[24:32])[0]
            nb_snap, snap_off = struct.unpack(">IQ", hdr[60:72])
            incompat = struct.unpack(">Q", hdr[72:80])[0] if version >= 3 and len(hdr) >= 80 else 0
            backing = None
            if b_off and b_len:
                f.seek(b_off)
                backing = f.read(b_len).decode("utf-8", "replace")
            snaps = []
            if nb_snap and snap_off:
                f.seek(snap_off)
                for _ in range(min(nb_snap, 1024)):
                    fixed = f.read(40)
                    if len(fixed) < 40:
                        break
                    id_len, name_len = struct.unpack(">HH", fixed[12:16])
                    extra = struct.unpack(">I", fixed[36:40])[0]
                    f.read(extra)
                    f.read(id_len)
                    snaps.append(f.read(name_len).decode("utf-8", "replace"))
                    used = 40 + extra + id_len + name_len
                    f.read((8 - used % 8) % 8)
    except OSError:
        if strict:
            raise
        return None
    return {"version": version, "backing": backing, "virtual_size": size, "corrupt": bool(incompat & 2),
            "snapshots": snaps}


def qcow2_backing(path: Path | str) -> str | None:
    """The backing file name a qcow2 header records (as written: maybe relative), or None."""
    h = qcow2_header(path)
    return h["backing"] if h else None


def disk_info(path: Path) -> dict:
    """{format, backing, corrupt, virtual_size, snapshots}: qemu-img info -U where
    there is qemu-img, else from the header itself."""
    if shutil.which("qemu-img"):
        r = subprocess.run(["qemu-img", "info", "-U", "--output=json", str(path)], capture_output=True, text=True)
        if r.returncode != 0:
            raise StoreError(f"qemu-img info {path}: {r.stderr.strip()}")
        info = json.loads(r.stdout)
        data = (info.get("format-specific") or {}).get("data") or {}
        return {"format": info.get("format"), "backing": info.get("backing-filename"),
                "corrupt": bool(data.get("corrupt")), "virtual_size": info.get("virtual-size"),
                "snapshots": [s.get("name") for s in info.get("snapshots") or []]}
    h = qcow2_header(path)
    if h is None:
        return {"format": "raw", "backing": None, "corrupt": False, "virtual_size": os.path.getsize(path),
                "snapshots": []}
    return dict(h, format="qcow2")


# struct flock: Linux's is l_type, l_whence, l_start, l_len, l_pid; Darwin's l_start, l_len, l_pid, l_type, l_whence.
_DARWIN = sys.platform == "darwin"


def _flock(kind: int, start: int, length: int) -> bytes:
    if _DARWIN:
        return struct.pack("qqihh", start, length, 0, kind, os.SEEK_SET)
    return struct.pack("hhqqi4x", kind, os.SEEK_SET, start, length, 0)


def _flock_type(raw: bytes) -> int:
    return struct.unpack("qqihh", raw)[3] if _DARWIN else struct.unpack("hhqqi4x", raw)[0]


def ofd_conflict(fd: int, start: int, length: int) -> bool:
    """Whether anyone (an OFD or POSIX lock elsewhere) holds a lock on bytes [start, start+length)."""
    return _flock_type(fcntl.fcntl(fd, fcntl.F_OFD_GETLK, _flock(fcntl.F_WRLCK, start, length))) != fcntl.F_UNLCK


def qemu_holds(path: Path | str) -> bool:
    """Whether a QEMU program has PATH open: its locks on bytes 100-299 (as vm-update's qemu_holds)."""
    try:
        fd = os.open(path, os.O_RDONLY)
    except OSError:
        return True                            # can't tell: as if it had
    try:
        return ofd_conflict(fd, 100, 200)
    finally:
        os.close(fd)


class Fence:
    """Section 2.4 step 3: a read lock on byte 201 ("WRITE not shared") stops any
    new QEMU writer; a lock on byte 101 ("holds WRITE") means one is running."""

    def __init__(self, path: Path):
        self.path = path
        self.fd = os.open(path, os.O_RDONLY)
        try:
            fcntl.fcntl(self.fd, fcntl.F_OFD_SETLK, _flock(fcntl.F_RDLCK, 201, 1))
        except OSError as e:
            self.close()
            raise Busy(f"{path}: can't fence it ({e.strerror}): something holds QEMU's write lock")
        if ofd_conflict(self.fd, 101, 1):
            self.close()
            raise Busy(f"{path} is open for writing (a writable boot, or vm-mount without --ro); try later")

    def close(self) -> None:
        if self.fd is not None:
            os.close(self.fd)                  # closing the description lets go of its OFD locks
            self.fd = None


@contextlib.contextmanager
def flocked(path: Path, block: bool = True, busy: str | None = None):
    f = open(path, "a")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | (0 if block else fcntl.LOCK_NB))
    except BlockingIOError:
        f.close()
        raise Busy(busy or f"{path} is held")
    try:
        yield f
    finally:
        f.close()


# --- Configuration -------------------------------------------------------------------

class Source:
    """Where ensure fetches from: NAME=[USER@]HOST:/PATH, or a bare local /PATH (tests)."""

    def __init__(self, name: str, spec: str, cfg: Config):
        self.name, self.spec = name, spec
        m = re.fullmatch(r"([^/:]+):(/.*)", spec)
        self.host, self.path = (m[1], m[2].rstrip("/") or "/") if m else (None, spec.rstrip("/") or "/")
        self.cfg = cfg                         # Bigfoot's: stage, bwlimit, health gate, rsync timeout
        self.compress = True                   # Bigfoot's: zstd on the wire (not for inputs: ISOs don't compress)
        self.down = False                      # it didn't answer: not tried again in this run
        self.gated: str | None = None          # Bigfoot's: "" once its pool passed the gate, else why not
        self.probed = False                    # Bigfoot's: a failed rsync ran the probe once

    @property
    def bigfoot(self) -> bool:
        """Named bigfoot, or on VM_STORE_BIGFOOT_HOST's host (by any name)."""
        if self.name == "bigfoot":
            return True
        bf = self.cfg.bf_host.rpartition("@")[2]
        return bool(bf and self.host) and self.host.rpartition("@")[2] == bf

    def __repr__(self) -> str:
        return f"{self.name}={self.spec}"

    def url(self, rel: str) -> str:
        p = f"{self.path}/{rel}"
        return f"{self.host}:{p}" if self.host else p

    def check(self) -> None:
        """Bigfoot's pool gate, once a run (a suspended pool hangs its readers): Unhealthy,
        and down, unless the pool is ONLINE.  Other sources pass."""
        if not self.bigfoot:
            return
        if self.gated is None:
            try:
                bigfoot_gate(self.cfg, f"source {self.name}", "not reading from it", pool_only=True)
                self.gated = ""
            except Unhealthy as e:
                self.gated = str(e)
        if self.gated:
            self.down = True
            raise Unhealthy(self.gated)

    def after_failure(self) -> str:
        """After a failed rsync from Bigfoot: the probe's verdict, once a run ("" for other
        sources); the source is down from then on if its pool isn't ONLINE."""
        if not self.bigfoot or self.probed:
            return ""
        self.probed = True
        _, text, detail = bigfoot_verdict(self.cfg, lock=True)
        if detail.get("health") != "ONLINE":
            self.down = True
        return text

    def read(self, rel: str) -> bytes | None:
        """REL's bytes, or None if the source answered without it; Unreachable if it didn't answer."""
        self.check()
        if self.host is None:
            if not os.path.isdir(self.path):
                self.down = True
                raise Unreachable(f"source {self.name}: no {self.path}")
            try:
                return Path(self.path, rel).read_bytes()
            except FileNotFoundError:
                return None
        try:
            r = subprocess.run(["ssh", *SSH_OPTS, self.host, "cat -- " + shlex.quote(f"{self.path}/{rel}")],
                               capture_output=True, timeout=REMOTE_TIMEOUT, stdin=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            self.down = True
            raise Unreachable(f"source {self.name}: {self.host} timed out")
        if r.returncode == 255:
            self.down = True
            raise Unreachable(f"source {self.name}: {r.stderr.decode(errors='replace').strip()}")
        return r.stdout if r.returncode == 0 else None

    def rsync_cmd(self, rel: str, dest: str) -> list[str]:
        cmd = ["nice", "-n19", "rsync", "-t", "--fsync", "--no-whole-file", "--sparse", "--partial-dir=.partial"]
        if self.host:
            cmd += ["-e", SSH_E]
        if self.bigfoot:
            cmd += [f"--bwlimit={self.cfg.bwlimit}"]
            if self.compress:
                cmd += ["--compress", "--compress-choice=zstd", "--compress-level=1"]
            cmd += [xfer_rsync_path(self.cfg), f"--timeout={self.cfg.rsync_timeout}"]
        return cmd + [self.url(rel), dest]


class Config:
    def __init__(self, env: dict | None = None):
        env = os.environ if env is None else env
        self.env = env
        self.work = Path(env.get("BKO_WORK") or "~/backotter-work").expanduser()
        self.vms = self.work / "vms"
        root = env.get("VM_STORE_ROOT") or (DEFAULT_MIRROR if os.path.isdir(DEFAULT_MIRROR) else DEFAULT_CACHE)
        self.root = Path(root)
        self.bf_root = (env.get("VM_STORE_BIGFOOT") or DEFAULT_BF_ROOT).rstrip("/")
        self.bf_stage = (env.get("VM_STORE_BIGFOOT_STAGE") or DEFAULT_BF_STAGE).rstrip("/")
        # "" runs Bigfoot's side here, on local paths (the tests).
        self.bf_host = env.get("VM_STORE_BIGFOOT_HOST", DEFAULT_BF_HOST)
        self.bwlimit = env.get("VM_STORE_BWLIMIT_BIGFOOT") or "40000"
        self.window = env.get("VM_STORE_WINDOW") or "00:30-07:30"
        # Bigfoot's health gate (bigfoot_gate) and the I/O timeout of every rsync to or from
        # it: a suspended pool (failmode=wait) hangs a reader or writer there for good.
        self.rsync_timeout = env.get("VM_STORE_RSYNC_TIMEOUT") or str(DEFAULT_RSYNC_TIMEOUT)
        if not self.rsync_timeout.isdigit() or int(self.rsync_timeout) == 0:
            raise Usage(f"VM_STORE_RSYNC_TIMEOUT is seconds (> 0), not {self.rsync_timeout!r}")
        m = re.fullmatch(r"/media/([^/]+)/.*", self.bf_stage)
        self.bf_pool = env.get("VM_STORE_BF_POOL") or (m[1] if m else "DantePool")
        if not re.fullmatch(r"[A-Za-z][A-Za-z0-9_.:-]*", self.bf_pool):
            raise Usage(f"VM_STORE_BF_POOL is not a pool name: {self.bf_pool!r}")
        self.bf_reset_window = env.get("VM_STORE_BF_RESET_WINDOW") or "6h"
        try:
            self.bf_reset_secs = parse_age(self.bf_reset_window)
        except Usage:
            raise Usage(f"VM_STORE_BF_RESET_WINDOW is an age (e.g. 6h; 0: no USB reset check), "
                        f"not {self.bf_reset_window!r}")
        gate = env.get("VM_STORE_BF_GATE") or "1"
        if gate not in ("0", "1"):
            raise Usage(f"VM_STORE_BF_GATE is 0 or 1, not {gate!r}")
        self.bf_gate = gate == "1"
        # Section 3.0b: publish stores a g version's disks as zstd forms; 0 copies them as they are.
        self.compress = env.get("VM_STORE_COMPRESS") or FORM
        if self.compress not in (FORM, "0"):
            raise Usage(f"VM_STORE_COMPRESS is {FORM} or 0, not {self.compress!r}")
        self.copy = env.get("VM_STORE_COPY") or "auto"
        if self.copy not in ("auto", "plain"):
            raise Usage(f"VM_STORE_COPY is auto or plain, not {self.copy!r}")
        # Opt-in: publish counts a reflinked copy as no new space, so it may go ahead
        # below the floor.  Off by default, where every copy counts its allocated size.
        fr = env.get("VM_STORE_FLOOR_REFLINK") or "0"
        if fr not in ("0", "1"):
            raise Usage(f"VM_STORE_FLOOR_REFLINK is 0 or 1, not {fr!r}")
        self.floor_reflink = fr == "1"
        self.scan = (env.get("VM_STORE_SCAN") if env.get("VM_STORE_SCAN") is not None else DEFAULT_SCAN).split()
        self.scan_skip = (env.get("VM_STORE_SCAN_SKIP") if env.get("VM_STORE_SCAN_SKIP") is not None
                          else DEFAULT_SCAN_SKIP).split()
        # gc's read-only look, with sudo -n, at what the scan or the vms/ walk can't read
        # (Priv): auto tries it once per run; 0 never runs sudo, and such paths stay blind.
        self.sudo = env.get("VM_STORE_SUDO") or "auto"
        if self.sudo not in ("0", "auto"):
            raise Usage(f"VM_STORE_SUDO is 0 or auto, not {self.sudo!r}")
        self.priv = Priv(self)
        self.min_age = parse_age(env.get("VM_STORE_MIN_AGE") or "24h")
        # relink-caches (and publish's relink): each cache host's whole `vm-store link`, which
        # may fetch tens of GiB, under one ssh.
        rt = env.get("VM_STORE_RELINK_TIMEOUT") or str(DEFAULT_RELINK_TIMEOUT)
        if not rt.isdigit() or int(rt) == 0:
            raise Usage(f"VM_STORE_RELINK_TIMEOUT is seconds (> 0), not {rt!r}")
        self.relink_timeout = int(rt)
        # Rebuild inputs (kind inputs, docs/design/iso-store.md): where link --inputs puts its
        # links, where --adopt moves a real folder, how materialize makes the live copies.
        self.inputs_dir = Path(env.get("VM_STORE_INPUTS_DIR") or DEFAULT_INPUTS_DIR)
        self.inputs_attic = Path(env.get("VM_STORE_INPUTS_ATTIC") or DEFAULT_INPUTS_ATTIC)
        self.inputs_copy = env.get("VM_STORE_INPUTS_COPY") or "reflink"
        if self.inputs_copy not in ("reflink", "full"):
            raise Usage(f"VM_STORE_INPUTS_COPY is reflink or full, not {self.inputs_copy!r}")
        self.keep_hot_file = Path(env.get("VM_STORE_INPUTS_KEEP_HOT") or KEEP_HOT_FILE)
        self.wt_glob = env.get("VM_STORE_INPUTS_WT") if env.get("VM_STORE_INPUTS_WT") is not None else DEFAULT_WT_GLOB
        self._sources: list[Source] | None = None

    @property
    def sources(self) -> list[Source]:
        """Where ensure fetches from, in order: VM_STORE_SOURCES, else the store-mirror
        role's hosts (mirror_sources).  Read on first use, so a command that fetches
        nothing (and the mirror's own ensure) never reads hosts.json."""
        if self._sources is None:
            spec = self.env.get("VM_STORE_SOURCES")
            if spec:
                out = []
                for i, tok in enumerate(spec.split()):
                    name, _, s = tok.partition("=") if "=" in tok.split("/")[0] else (f"src{i}", "", tok)
                    out.append(Source(name, s, self))
            else:
                out = mirror_sources(self)
            self._sources = out
        return self._sources

    def source(self, name: str) -> Source:
        for s in self.sources:
            if s.name == name:
                return s
        where = "VM_STORE_SOURCES" if self.env.get("VM_STORE_SOURCES") else "the store-mirror hosts"
        raise Usage(f"no source {name!r} in {where} ({' '.join(map(repr, self.sources))})")


def mirror_sources(cfg: Config) -> list[Source]:
    """A cache's default sources (F17, FD5): hosts.json's enabled rows with the store-mirror
    role, in table order, each NAME=SSH:/bkoscratch/bko-store (Chopin alone today).  D2:
    only the mirror talks to Bigfoot, so a row that is Bigfoot (by name or ssh target) is
    left out, and with every mirror down ensure uses what is cached (as --offline).  On
    the mirror, which needs no source, VM_STORE_SOURCES may name bigfoot=... (a test
    cache root).  No table, or no such row, is an error naming VM_STORE_SOURCES."""
    try:
        table = json.loads(HOSTS_JSON.read_text())
    except FileNotFoundError:
        raise StoreError(f"no {HOSTS_JSON} to take the store-mirror host from (or set VM_STORE_SOURCES)")
    except (OSError, ValueError) as e:
        raise StoreError(f"{HOSTS_JSON}: can't read the store-mirror host from it ({e}); "
                         f"fix it or set VM_STORE_SOURCES")
    hosts = table.get("hosts") if isinstance(table, dict) else None
    if not isinstance(hosts, list):
        raise StoreError(f"{HOSTS_JSON} has no hosts list (or set VM_STORE_SOURCES)")
    bf = {t.rpartition("@")[2] for t in (cfg.bf_host, DEFAULT_BF_HOST) if t}
    out: list[Source] = []
    for h in hosts:
        if not isinstance(h, dict) or h.get("enabled") is not True or "store-mirror" not in (h.get("roles") or []):
            continue
        name, ssh = h.get("name"), h.get("ssh")
        if not isinstance(name, str) or not GUEST_RE.fullmatch(name) or not isinstance(ssh, str) or not ssh \
                or ":" in ssh or "/" in ssh:
            raise StoreError(f"{HOSTS_JSON}: a store-mirror host's row lacks a name or ssh target: {h} "
                             f"(fix it or set VM_STORE_SOURCES)")
        if name.lower() == "bigfoot" or ssh.rpartition("@")[2] in bf:
            say(f"warning: {name}={ssh} is Bigfoot, which is no store-mirror (D2); left out")
        elif name not in {s.name for s in out}:
            out.append(Source(name, f"{ssh}:{DEFAULT_MIRROR}", cfg))
    if not out:
        raise StoreError(f"{HOSTS_JSON} has no enabled store-mirror host (or set VM_STORE_SOURCES)")
    return out


class Store:
    def __init__(self, root: Path, cfg: Config):
        self.root, self.cfg = Path(root), cfg
        try:
            self.meta = json.loads((self.root / "store.json").read_text())
        except FileNotFoundError:
            raise StoreError(f"{self.root} is not a store: vm-store init {self.root} --role mirror|cache")
        except ValueError:
            raise StoreError(f"{self.root}/store.json isn't valid JSON")
        if self.meta.get("schema") != SCHEMA:
            raise StoreError(f"{self.root}/store.json: schema {self.meta.get('schema')}, not {SCHEMA}")
        self.role = self.meta.get("role")
        if self.role not in DEFAULTS:
            raise StoreError(f"{self.root}/store.json: unknown role {self.role!r}")
        self.cap = parse_size(cfg.env.get("VM_STORE_CAP") or self.meta.get("cap"))
        self.floor = parse_size(cfg.env.get("VM_STORE_FLOOR") or self.meta.get("floor")) or 0
        self.objects = self.root / "objects"
        self.incoming = self.objects / ".incoming"
        self.guests = self.root / "guests"
        self.live = self.root / "live"
        self.used = self.root / "used"
        self.forms = self.root / "forms"            # zstd forms' records (section 3.0b)
        self.holds = self.root / "holds"            # holds/in.NAME/TOKEN: a build's hold (iso-store.md 1.7)
        for d in (self.incoming, self.guests, self.live, self.used, self.forms, self.holds):
            d.mkdir(parents=True, exist_ok=True)
        # Kind inputs on this root (iso-store.md 1.7, D7): the mirror's cap for resident inputs,
        # the switch that lets it prune them at all (default off), and how long a stamp keeps one.
        env = cfg.env
        self.inputs_cap = parse_size(env.get("VM_STORE_INPUTS_CAP") or self.meta.get("inputs_cap")
                                     or (DEFAULT_INPUTS_CAP if self.role == "mirror" else None))
        ip = str(env.get("VM_STORE_INPUTS_PRUNE") or self.meta.get("inputs_prune") or "0")
        if ip not in ("0", "1"):
            raise Usage(f"VM_STORE_INPUTS_PRUNE (or store.json's inputs_prune) is 0 or 1, not {ip!r}")
        self.inputs_prune = ip == "1"
        self.inputs_hot = parse_age(str(env.get("VM_STORE_INPUTS_HOT") or self.meta.get("inputs_hot")
                                        or DEFAULT_INPUTS_HOT))

    def lock(self):
        return flocked(self.root / "lock")

    def obj(self, name: str) -> Path:
        return self.objects / name

    def object_names(self) -> list[str]:
        return sorted(e.name for e in os.scandir(self.objects) if e.is_file(follow_symlinks=False)
                      and OBJ_RE.fullmatch(e.name))

    def use(self) -> int:
        """What the objects and .incoming hold on disk (st_blocks); with VM_STORE_INPUTS_COPY=full
        also the inputs' live copies, which then share no blocks with their objects."""
        n = sum(allocated(self.obj(n)) for n in self.object_names()) + tree_allocated(self.incoming)
        if self.cfg.inputs_copy == "full" and self.live.is_dir():
            n += sum(tree_allocated(e) for e in self.live.iterdir() if e.name.startswith(INPUTS_PREFIX))
        return n

    def free(self) -> int:
        return free_bytes(self.root)

    def vdir(self, guest: str) -> Path:
        return self.guests / guest / "versions"

    def latest(self, guest: str) -> tuple[str, str] | None:
        try:
            return parse_latest(self.guests.joinpath(guest, "latest").read_text())
        except FileNotFoundError:
            return None

    def manifest(self, guest: str, vid: str) -> tuple[dict, str] | None:
        """A complete manifest here (its .sha256 there and matching): (manifest, sha), else None."""
        try:
            data = (self.vdir(guest) / f"{vid}.json").read_bytes()
            want = (self.vdir(guest) / f"{vid}.json.sha256").read_text().split()[0]
        except (FileNotFoundError, IndexError):
            return None
        sha = sha256_bytes(data)
        if sha != want:
            return None
        return json.loads(data), sha

    def manifests(self):
        """Every complete manifest here: (guest, vid, manifest, sha)."""
        for g in sorted(p.name for p in self.guests.iterdir() if p.is_dir()):
            vd = self.vdir(g)
            if not vd.is_dir():
                continue
            for f in sorted(vd.glob("*.json")):
                got = self.manifest(g, f.stem)
                if got:
                    yield g, f.stem, got[0], got[1]

    def keep(self, override: str | None = None) -> int | None:
        """How many versions of each guest this root keeps (VM_STORE_KEEP, else store.json's
        "keep", else 1): the latest and the newest others; None: all of them ("all")."""
        text = str(override or self.cfg.env.get("VM_STORE_KEEP") or self.meta.get("keep") or "1")
        if text == "all":
            return None
        if not text.isdigit() or int(text) < 1:
            raise Usage(f"VM_STORE_KEEP (or gc --keep) is a count of versions (>= 1) or all, not {text!r}")
        return int(text)

    def pruned_marker(self, guest: str, vid: str) -> Path:
        """Written by retention on the mirror before it deletes a version's objects: their
        absence here is then no problem (Bigfoot holds them), and latest never moves there."""
        return self.vdir(guest) / f"{vid}.pruned"

    def is_pruned(self, guest: str, vid: str) -> bool:
        return self.pruned_marker(guest, vid).exists()

    def pruned_objects(self) -> set[str]:
        """The objects of every version pruned here."""
        out: set[str] = set()
        for g, v, m, _ in self.manifests():
            if self.is_pruned(g, v):
                out.update(manifest_objects(m))
        return out

    def stamp(self, name: str) -> None:
        p = self.used / name
        p.touch()
        os.utime(p)

    def stamp_time(self, name: str) -> float:
        try:
            return os.stat(self.used / name).st_mtime
        except FileNotFoundError:
            return 0.0


def parse_latest(text: str) -> tuple[str, str]:
    parts = text.split()
    if len(parts) != 2 or not VID_RE.fullmatch(parts[0]) or not HEX64.fullmatch(parts[1]):
        raise StoreError(f"not a latest line: {text.strip()!r}")
    return parts[0], parts[1]


def manifest_bytes(m: dict) -> bytes:
    return (json.dumps(m, indent=1, sort_keys=True) + "\n").encode()


def manifest_objects(m: dict) -> list[str]:
    out = []
    for d in m.get("disks", []):
        out += [o for o in d.get("chain", []) if o not in out]
    out += [f["object"] for f in m.get("files", {}).values() if f["object"] not in out]
    return out


def object_sizes(m: dict) -> dict[str, int]:
    sizes = {}
    for d in m.get("disks", []):
        for o in d.get("chain", []):
            sizes.setdefault(o, 0)
        if d.get("chain"):
            sizes[d["chain"][-1]] = d.get("file_size") or 0
    for f in m.get("files", {}).values():
        sizes[f["object"]] = f.get("size") or 0
    return sizes


def check_manifest(m: dict, guest: str, vid: str) -> None:
    if m.get("schema") != SCHEMA or m.get("guest") != guest or m.get("version") != vid:
        raise StoreError(f"manifest {guest}@{vid} is not schema {SCHEMA} for {guest}@{vid}")
    for o in manifest_objects(m):
        if not OBJ_RE.fullmatch(o):
            raise StoreError(f"manifest {guest}@{vid} names a bad object {o!r}")
    for rel in m.get("files", {}):
        if not rel or os.path.isabs(rel) or ".." in Path(rel).parts:
            raise StoreError(f"manifest {guest}@{vid} names a file outside its folder: {rel!r}")


# A version's manifest "kind" (section 1.5): absent for a guest (every manifest before it),
# DISKSET for disks a test attaches to its own guests (ro-boot-zoo: stick/boot-modes.sh's
# seeded disks), never a guest of their own: link refuses one, relink never sends one,
# status --farm leaves one out.  ensure, fetch, push, verify and gc treat it as any version.
DISKSET = "diskset"


def manifest_kind(m: dict) -> str:
    return m.get("kind") or "guest"


def latest_kind(store: Store, guest: str) -> str:
    """The kind of GUEST's latest version here ("guest" when it has none, or no manifest)."""
    try:
        cur = store.latest(guest)
    except StoreError:
        return "guest"
    got = store.manifest(guest, cur[0]) if cur else None
    return manifest_kind(got[0]) if got else "guest"


def disksets(store: Store) -> set[str]:
    """The names here whose latest version is a disk set."""
    return {p.name for p in store.guests.iterdir() if p.is_dir() and latest_kind(store, p.name) == DISKSET} \
        if store.guests.is_dir() else set()


# What each kind but a guest is called in messages: neither is ever linked into vms/, relinked
# or a row of status --farm (iso-store.md 1.1: "kind != guest" wherever a disk set was meant).
KIND_LABEL = {DISKSET: "a disk set", "inputs": "rebuild inputs"}


def nonguests(store: Store) -> dict[str, str]:
    """{name: kind} of the names here whose latest version is no guest (a disk set, inputs)."""
    out = {}
    for p in sorted(store.guests.iterdir()) if store.guests.is_dir() else []:
        if p.is_dir():
            k = latest_kind(store, p.name)
            if k != "guest":
                out[p.name] = k
    return out


def kind_label(kind: str) -> str:
    return KIND_LABEL.get(kind, f"a {kind}")


def parse_ref(ref: str) -> tuple[str, str | None]:
    guest, _, vid = ref.partition("@")
    if not GUEST_RE.fullmatch(guest):
        raise Usage(f"not a guest name: {guest!r}")
    if vid in ("", "latest"):
        return guest, None
    if not VID_RE.fullmatch(vid):
        raise Usage(f"not a version id: {vid!r} (g or i and 16 hex)")
    return guest, vid


def vid_of_sums(sums: dict[str, str]) -> str:
    """An i VID: t2's img: rule (facts_host.combine) over the disks' {name: sha256}."""
    return "i" + sha256_bytes("".join(f"{n}\t{h}\n" for n, h in sorted(sums.items())).encode())[:16]


def vid_of_generation(gen: str) -> str:
    return "g" + gen[:16]


def remote_py(host: str | None, script: str, args: dict, timeout: int = REMOTE_TIMEOUT) -> dict:
    """Run SCRIPT with python3 on HOST (None or "": here), ARGS as its ARGS; its stdout is JSON."""
    text = f"ARGS = {json.dumps(args)!r}\nimport json as _j\nARGS = _j.loads(ARGS)\n{script}"
    cmd = ["ssh", *SSH_OPTS, host, "python3 -"] if host else [sys.executable, "-"]
    try:
        r = subprocess.run(cmd, input=text, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise Unreachable(f"{host or 'here'}: timed out")
    if r.returncode == 255 and host:
        raise Unreachable(f"{host}: {r.stderr.strip()}")
    if r.returncode != 0:
        raise StoreError(f"{host or 'here'}: {r.stderr.strip() or f'exit status {r.returncode}'}")
    return json.loads(r.stdout)


# What a root holds, from anywhere: objects and their sizes, manifests (sizes,
# the .sha256s, each .json's own sha256, with FULL the manifests), each latest.
LIST_PY = r"""
import hashlib, os, sys
root, full = ARGS["root"], ARGS.get("full")
out = {"store": None, "objects": {}, "meta": {}, "sha256": {}, "json_sha": {}, "latest": {}, "manifests": {}}
try:
    out["store"] = _j.load(open(os.path.join(root, "store.json")))
except (OSError, ValueError):
    pass
od = os.path.join(root, "objects")
if os.path.isdir(od):
    for e in os.scandir(od):
        if e.name.startswith("sha256-") and e.is_file(follow_symlinks=False):
            out["objects"][e.name] = e.stat().st_size
gd = os.path.join(root, "guests")
if os.path.isdir(gd):
    for g in sorted(os.listdir(gd)):
        lp = os.path.join(gd, g, "latest")
        if os.path.isfile(lp):
            out["latest"][g] = open(lp).read()
        vd = os.path.join(gd, g, "versions")
        if not os.path.isdir(vd):
            continue
        for n in sorted(os.listdir(vd)):
            fp, rel = os.path.join(vd, n), g + "/versions/" + n
            if n.startswith(".") or not os.path.isfile(fp):
                continue
            out["meta"][rel] = os.path.getsize(fp)
            if n.endswith(".json.sha256"):
                out["sha256"][rel] = open(fp).read()
            elif n.endswith(".json"):
                data = open(fp, "rb").read()
                out["json_sha"][rel] = hashlib.sha256(data).hexdigest()
                if full:
                    out["manifests"][rel] = data.decode("utf-8", "replace")
_j.dump(out, sys.stdout)
"""

# Bigfoot's side of push (section 2.5): staged files into ROOT by rename only,
# never over a file already there (one that differs is reported, not replaced):
# objects; then each manifest with its .sha256, only when the .json's sha256 is
# what the .sha256 says and (to complete it) its objects are all there, .json
# before .sha256; then each latest whose manifest is whole there; then the old
# staging.
ACCEPT_PY = r"""
import hashlib, os, sys, time
root, inc = ARGS["root"], os.path.join(ARGS["stage"], "incoming")
od = os.path.join(root, "objects")
done = {"objects": [], "meta": [], "latest": [], "skipped": []}
def fsync_dir(d):
    fd = os.open(d, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
def read(p):
    try:
        with open(p, "rb") as f:
            return f.read()
    except OSError:
        return None
def first(b):
    try:
        return b.decode().split()[0]
    except (AttributeError, UnicodeDecodeError, IndexError):
        return None
def drop(p):
    try:
        os.unlink(p)
    except OSError:
        pass
for n in ARGS["objects"]:
    src, dst = os.path.join(inc, n), os.path.join(od, n)
    if not os.path.isfile(src):
        continue                               # its rsync failed: manifests needing it are skipped below
    if os.path.lexists(dst):
        if os.lstat(dst).st_size != os.path.getsize(src):
            done["skipped"].append("objects/" + n + ": differs on bigfoot (another size); not replaced")
        drop(src)
        continue
    os.rename(src, dst)
    done["objects"].append(n)
fsync_dir(od)
metas = set(ARGS["meta"])
for jr in sorted({r[:-len(".sha256")] if r.endswith(".sha256") else r for r in metas}):
    sr = jr + ".sha256"
    js, ss = os.path.join(inc, "meta", jr), os.path.join(inc, "meta", sr)
    jd, sd = os.path.join(root, "guests", jr), os.path.join(root, "guests", sr)
    staged_j = read(js) if jr in metas else None
    staged_s = read(ss) if sr in metas else None
    have_j, have_s = read(jd), read(sd)
    if have_j is not None and staged_j is not None and have_j != staged_j:
        done["skipped"].append(jr + ": differs on bigfoot; not replaced")
        drop(js), drop(ss)
        continue
    if have_s is not None and staged_s is not None and first(have_s) != first(staged_s):
        done["skipped"].append(sr + ": differs on bigfoot; not replaced")
        drop(js), drop(ss)
        continue
    j = have_j if have_j is not None else staged_j
    s = have_s if have_s is not None else staged_s
    if j is None or s is None:
        done["skipped"].append(jr + ": the manifest and its .sha256 aren't both on bigfoot")
        continue
    if hashlib.sha256(j).hexdigest() != first(s):
        done["skipped"].append(jr + ": doesn't match its .sha256")
        drop(js), drop(ss)
        continue
    if have_s is None:
        try:
            m = _j.loads(j)
            objs = [o for d in m.get("disks", []) for o in d.get("chain", [])] + [f["object"] for f in m.get("files", {}).values()]
            missing = [o for o in objs if not os.path.isfile(os.path.join(od, o))]
        except (ValueError, KeyError, TypeError, AttributeError):
            missing = ["?"]
        if missing:
            done["skipped"].append(jr + ": objects missing on bigfoot: " + " ".join(missing[:3]))
            continue
    os.makedirs(os.path.dirname(jd), exist_ok=True)
    for have, staged, src, dst, rel in ((have_j, staged_j, js, jd, jr), (have_s, staged_s, ss, sd, sr)):
        if have is None:
            os.rename(src, dst)
            fsync_dir(os.path.dirname(dst))
            done["meta"].append(rel)
        elif staged is not None:
            drop(src)                          # the same bytes are there already
for g in ARGS["latest"]:
    src, dst = os.path.join(inc, "latest", g, "latest"), os.path.join(root, "guests", g, "latest")
    try:
        vid, sha = open(src).read().split()
    except (OSError, ValueError):
        vid, sha = None, None
    vd = os.path.join(root, "guests", g, "versions")
    j = read(os.path.join(vd, str(vid) + ".json")) if vid else None
    if sha is None or j is None or first(read(os.path.join(vd, vid + ".json.sha256"))) != sha \
            or hashlib.sha256(j).hexdigest() != sha:
        done["skipped"].append(g + "/latest: its manifest is not on bigfoot")
        continue
    os.rename(src, dst)
    fsync_dir(os.path.dirname(dst))
    done["latest"].append(g)
cutoff = time.time() - 7 * 86400
for dp, dns, fns in os.walk(inc, topdown=False):
    for f in fns:
        p = os.path.join(dp, f)
        try:
            if os.lstat(p).st_mtime < cutoff:
                os.unlink(p)
        except OSError:
            pass
    if dp != inc:
        try:
            os.rmdir(dp)
        except OSError:
            pass
_j.dump(done, sys.stdout)
"""

INIT_BF_PY = r"""
import os, sys
root, stage = ARGS["root"], ARGS["stage"]
if not os.path.isdir(stage):
    sys.exit(f"no {stage}: S0 makes it (sudo install -d -o m -g video -m 2775 {stage})")
for d in (os.path.join(stage, "incoming", ".partial"), os.path.join(stage, "incoming", "meta"),
          os.path.join(stage, "incoming", "latest"), os.path.join(root, "objects"), os.path.join(root, "guests")):
    os.makedirs(d, exist_ok=True)
sj = os.path.join(root, "store.json")
made = False
if os.path.exists(sj):
    role = _j.load(open(sj)).get("role")
    if role != "master":
        sys.exit(f"{sj} says role {role}, not master")
else:
    tmp = os.path.join(stage, "store.json.tmp")
    with open(tmp, "w") as f:
        f.write(_j.dumps({"schema": 1, "role": "master"}) + "\n")
        f.flush()
        os.fsync(f.fileno())
    os.rename(tmp, sj)
    made = True
_j.dump({"root": root, "made": made}, sys.stdout)
"""


# --- init ----------------------------------------------------------------------------

def cmd_init(cfg: Config, a) -> int:
    if a.bigfoot:
        if a.root or a.role:
            raise Usage("init --bigfoot takes no ROOT or --role")
        bigfoot_gate(cfg, "init --bigfoot", "not writing to it", pool_only=True)
        out = remote_py(cfg.bf_host, INIT_BF_PY, {"root": cfg.bf_root, "stage": cfg.bf_stage})
        say(f"bigfoot: {out['root']} {'made' if out['made'] else 'was there'} (role master)")
        print(out["root"])
        return 0
    if not a.root or a.role not in ("mirror", "cache"):
        raise Usage("init ROOT --role mirror|cache [--cap SIZE --floor SIZE], or init --bigfoot")
    root = Path(a.root)
    sj = root / "store.json"
    meta = {"schema": SCHEMA, "role": a.role}
    if sj.exists():
        old = json.loads(sj.read_text())
        if old.get("role") != a.role:
            raise StoreError(f"{sj} says role {old.get('role')}, not {a.role}")
        meta = old
    for k in ("cap", "floor"):
        v = getattr(a, k)
        if v is not None:
            parse_size(v)
            meta[k] = v
        elif k not in meta and DEFAULTS[a.role][k] is not None:
            meta[k] = DEFAULTS[a.role][k]
    for d in ("objects/.incoming", "guests", "live", "used"):
        (root / d).mkdir(parents=True, exist_ok=True)
    write_atomic(sj, json.dumps(meta, sort_keys=True) + "\n")
    say(f"{root}: role {a.role}" + "".join(f", {k} {meta[k]}" for k in ("cap", "floor") if meta.get(k)))
    print(root)
    return 0


# --- publish -------------------------------------------------------------------------

def guest_disks(gdir: Path) -> list[tuple[str, str]]:
    """[(name, role)]: vm-update's Guest rule, the one boot *.qcow2 (not vm-run.*
    nor .vm-update.*) and the --disk names in vm-run-options."""
    opts_file = gdir / "vm-run-options"
    options = shlex.split(opts_file.read_text()) if opts_file.exists() else []
    extra = [options[i + 1] for i, o in enumerate(options[:-1]) if o == "--disk"]
    for e in extra:
        if os.path.isabs(e) or ".." in Path(e).parts:
            raise StoreError(f"{gdir}: vm-run-options' --disk {e} is not a name in the guest's folder")
        if not (gdir / e).is_file():
            raise StoreError(f"{gdir}: no {e}, which vm-run-options names")
    main = sorted(p.name for p in gdir.glob("*.qcow2")
                  if p.name not in extra and p.name[0] != "." and not p.name.startswith("vm-run."))
    if len(main) != 1:
        raise StoreError(f"{gdir} should have one boot image besides vm-run-options' --disk ones, has {main}")
    return [(main[0], "boot")] + [(e, "disk") for e in extra]


def sidecar_files(gdir: Path, disks: set[str]) -> list[str]:
    """Every regular file to store, relative to GDIR (the denylist of section 1.8)."""
    out = []
    for dp, dns, fns in os.walk(gdir):
        rel_dir = os.path.relpath(dp, gdir)
        keep = []
        for d in sorted(dns):
            rel = os.path.normpath(os.path.join(rel_dir, d))
            if os.path.islink(os.path.join(dp, d)):
                say(f"  skip {rel}/: a symlink")
            elif any(fnmatch.fnmatch(d, g) for g in SKIP_GLOBS):
                say(f"  skip {rel}/")
            else:
                keep.append(d)
        dns[:] = keep
        for f in sorted(fns):
            rel = os.path.normpath(os.path.join(rel_dir, f))
            p = os.path.join(dp, f)
            if rel in disks or rel == "image-state":
                continue
            st = os.lstat(p)
            if stat.S_ISLNK(st.st_mode):
                say(f"  skip {rel}: a symlink")
            elif not stat.S_ISREG(st.st_mode):
                say(f"  skip {rel}: not a regular file")
            elif any(fnmatch.fnmatch(f, g) for g in SKIP_GLOBS):
                say(f"  skip {rel}")
            elif f.endswith(".qcow2"):
                say(f"  skip {rel}: not one of the guest's disks")
            elif st.st_size > BIG_SIDECAR:
                say(f"  skip {rel}: over 64 MiB")
            else:
                out.append(rel)
    return out


def read_state(gdir: Path) -> dict | None:
    p = gdir / "image-state"
    if not p.exists():
        return None
    try:
        st = json.loads(p.read_text())
    except ValueError:
        raise StoreError(f"{p} isn't valid JSON")
    if not HEX64.fullmatch(str(st.get("generation"))) or not isinstance(st.get("updates"), int) \
            or not isinstance(st.get("sha256"), dict):
        raise StoreError(f"{p} lacks a generation, updates or sha256")
    return st


def stat_key(p: Path) -> tuple:
    st = os.stat(p)
    return st.st_size, st.st_mtime_ns, st.st_ino


def testvm_commit() -> str | None:
    try:
        return (TESTVM / ".backotter-commit").read_text().split()[0]
    except (OSError, IndexError):
        pass
    r = subprocess.run(["git", "-C", str(TESTVM), "rev-parse", "--short=7", "HEAD"], capture_output=True, text=True)
    return r.stdout.strip() or None if r.returncode == 0 else None


def latest_rule(cur: tuple[str, dict | None] | None, new: dict, set_latest: bool,
                store: Store | None = None) -> tuple[bool, str]:
    """Section 1.6: whether NEW moves latest from CUR (its VID and manifest), and why.
    STORE: where CUR's objects are, for one that holds its zstd form in place (section 3.0b)."""
    if set_latest:
        return True, "--set-latest"
    if cur is None:
        return True, "the first version"
    vid, old = cur
    if old is None:
        return False, f"latest names {vid}, whose manifest isn't here: --set-latest moves it"
    if new["version"][0] == "i":
        return False, f"{new['version']} is a rebuild (no image-state): latest stays {vid}; --set-latest moves it"
    if vid[0] == "g":
        if new["updates"] > (old.get("updates") or 0):
            return True, f"update {new['updates']} over {old.get('updates')}"
        return False, (f"{new['version']} is update {new['updates']}, latest {vid} is update {old.get('updates')}: "
                       f"latest stays; --set-latest moves it")
    olds = {d["name"]: d["chain"][-1] for d in old.get("disks", [])}

    def same(d: dict) -> bool:
        # a disk published as its zstd form (section 3.0b) is the same disk when it was made
        # from those bytes; an old object compressed in place (compress --stateless) holds
        # its record's bytes, which vms/ then holds too
        o = olds[d["name"]]
        was = {sha_of(o)} | ({bytes_sha(store, o)} if store is not None else set())
        return sha_of(d["chain"][-1]) in was or (d.get("encoding") or {}).get("from_sha256") in was
    if set(olds) == {d["name"] for d in new["disks"]} and all(same(d) for d in new["disks"]):
        return True, f"vm-update's first state of {vid}'s disks"
    return False, f"{new['version']}'s disks differ from {vid}'s: latest stays; --set-latest moves it"


def crash_point(name: str) -> None:
    """Tests only: VM_STORE_TEST_CRASH=NAME dies here, as a crash would."""
    if os.environ.get("VM_STORE_TEST_CRASH") == name:
        os._exit(70)


def commit_version(store: Store, guest: str, vid: str, m: dict, staged: list[tuple[Path, str]],
                   set_latest: bool, whole: bool = False) -> tuple[bool, str]:
    """Section 2.4 step 9, under .publish.lock: objects, then the manifest, then latest.
    Returns (published, what happened).  WHOLE (an inputs publish, which takes no fleet lock):
    every object the manifest names that STAGED doesn't bring must be here still (a prune
    of another version may have deleted a shared one meanwhile); else nothing is installed."""
    with flocked(store.root / ".publish.lock"):
        vd = store.vdir(guest)
        if (vd / f"{vid}.json.sha256").exists():
            # Before installing anything: an i VID names only the disks, so a re-publish
            # after a sidecar edit would otherwise leave objects no manifest names.
            for tmp, _name in staged:
                with contextlib.suppress(FileNotFoundError):
                    tmp.unlink()
            return False, "already published; " + relatest(store, guest, vid, set_latest)
        if whole:
            mine = {n for _, n in staged}
            gone = [o for o in manifest_objects(m) if o not in mine and not store.obj(o).is_file()]
            if gone:
                for tmp, _name in staged:
                    with contextlib.suppress(FileNotFoundError):
                        tmp.unlink()
                raise StoreError(f"{guest}: {len(gone)} object(s) it shares with another version went meanwhile "
                                 f"(a prune; first {gone[0][:19]}…): nothing published; publish it again")
        for tmp, name in staged:
            dst = store.obj(name)
            if dst.exists():
                tmp.unlink()                   # dedupe: the first bytes stay
                continue
            fsync_file(tmp)                    # its data on disk before the manifest names it
            os.chmod(tmp, 0o444 if name.endswith(".qcow2") else 0o400)
            os.rename(tmp, dst)
        fsync_dir(store.objects)
        crash_point("after-objects")
        vd.mkdir(parents=True, exist_ok=True)
        cur = store.latest(guest)
        cur_m = (store.manifest(guest, cur[0]) or (None,))[0] if cur else None
        move, why = latest_rule((cur[0], cur_m) if cur else None, m, set_latest, store)
        m["parent"] = cur[0] if move and cur else None
        data = manifest_bytes(m)
        sha = sha256_bytes(data)
        write_atomic(vd / f"{vid}.json", data, 0o444)
        write_atomic(vd / f"{vid}.json.sha256", f"{sha}  {vid}.json\n", 0o444)
        crash_point("after-manifest")
        if move:
            write_atomic(store.guests / guest / "latest", f"{vid} {sha}\n")
            return True, f"latest is now {vid} ({why})"
        return True, f"latest stays {cur[0]}: {why}"


def relatest(store: Store, guest: str, vid: str, set_latest: bool) -> str:
    """For a version published already, under .publish.lock: apply section 1.6 again.
    The rule gives what it gave at publish, so this only finishes a publish that
    died between its manifest and latest (or follows --set-latest)."""
    got = store.manifest(guest, vid)
    if not got:
        raise StoreError(f"{guest}@{vid}: its manifest doesn't match its .sha256 (vm-store verify)")
    cur = store.latest(guest)
    if cur and cur[0] == vid:
        return f"latest is {vid}"
    cur_m = (store.manifest(guest, cur[0]) or (None,))[0] if cur else None
    move, why = latest_rule((cur[0], cur_m) if cur else None, got[0], set_latest, store)
    if not move:
        return f"latest stays {cur[0]}: {why}"
    if store.is_pruned(guest, vid):
        raise StoreError(f"{guest}@{vid}: its objects were pruned here (VM_STORE_KEEP; Bigfoot holds them): "
                         f"latest stays {cur[0] if cur else 'unset'}")
    write_atomic(store.guests / guest / "latest", f"{vid} {got[1]}\n")
    return f"latest is now {vid} ({why})"


def publish_room(store: Store, guest: str, need: int, reflinked: bool = False) -> None:
    """Section 2.4's floor: the copies (NEED bytes) may not take free space below the
    floor.  REFLINKED (VM_STORE_FLOOR_REFLINK=1 and every disk reflinks): they write
    nothing new, so they pass even when free is below it already, with a warning."""
    free = store.free()
    if reflinked:
        if free < store.floor:
            say(f"{guest}: {gib(free)} free on {store.root} is below the floor of {gib(store.floor)}; "
                f"the reflinked copies take no new space (VM_STORE_FLOOR_REFLINK=1)")
        return
    if free - need < store.floor:
        raise NoRoom(f"{guest}: {gib(need)} more would leave {gib(free - need)} free on {store.root}, "
                     f"below the floor of {gib(store.floor)}")


def publish_one(cfg: Config, store: Store, guest: str, gdir: Path, a, follow: bool = False) -> int:
    """FOLLOW (publish --changed --stateless): latest follows vms/GUEST, as --set-latest."""
    if not GUEST_RE.fullmatch(guest):
        raise Usage(f"not a guest name: {guest!r}")
    if getattr(a, "inputs", False):
        return publish_inputs(cfg, store, guest, gdir, a)
    if not gdir.is_dir():
        raise StoreError(f"no such guest folder: {gdir}")
    kind = DISKSET if getattr(a, "diskset", False) else "guest"
    if store.latest(guest) and latest_kind(store, guest) != kind:
        raise StoreError(f"{guest}'s latest is a {latest_kind(store, guest)}, not a {kind}: a name stays one kind")
    state = read_state(gdir)
    if a.expect_generation and (not state or not state["generation"].startswith(a.expect_generation)):
        raise StoreError(f"{guest}: generation {(state or {}).get('generation')} is not {a.expect_generation}")
    if state and (store.vdir(guest) / f"{vid_of_generation(state['generation'])}.json.sha256").exists():
        vid = vid_of_generation(state["generation"])
        if a.dry_run:
            say(f"{guest}: {vid} already published")
            return 0
        with flocked(store.root / ".publish.lock"):
            say(f"{guest}: {vid} already published; {relatest(store, guest, vid, a.set_latest or follow)}")
        print(f"{guest} {vid}")
        return 0
    disks = guest_disks(gdir)
    full = sum(allocated(gdir / n) for n, _ in disks)
    # Section 3.0b: a g version's disks are stored as their zstd forms (VM_STORE_COMPRESS);
    # a state-less guest's as they are (t2's img: key is its bytes).  Each written anew: the
    # room it needs is counted as the whole disk.
    encode = bool(cfg.compress == FORM and state and form_tools())
    # Opt-in (VM_STORE_FLOOR_REFLINK=1): a reflinked copy shares the guest's blocks and
    # writes none of its own, so it needs no new space now.  vm-update's next merge into
    # vms/G unshares what it rewrites, and nothing checks that space against the floor.
    reflink = (not encode and cfg.floor_reflink and cfg.copy == "auto"
               and all(reflink_ok(os.path.realpath(gdir / n), store.incoming) for n, _ in disks))
    need = 0 if reflink else full
    publish_room(store, guest, need, reflinked=reflink)
    if a.dry_run:
        say(f"{guest}: would publish {', '.join(n for n, _ in disks)} ({gib(full)} allocated, {gib(need)} new"
            + (", reflinked" if reflink else "") + (", as zstd forms" if encode else "") + ")"
            + (f" as {vid_of_generation(state['generation'])}" if state else ""))
        sidecar_files(gdir, {n for n, _ in disks})
        return 0
    staged: list[tuple[Path, str]] = []
    tmps: list[Path] = []

    def stage_tmp() -> Path:
        p = store.incoming / f"tmp.{secrets.token_hex(8)}"
        tmps.append(p)
        return p

    try:
        fleet = cfg.vms / FLEET_LOCK
        lock_cm = (flocked(fleet, block=False, busy="a vm-update round or update is running (the fleet lock is held)")
                   if cfg.vms.is_dir() else contextlib.nullcontext())
        with lock_cm:
            state = read_state(gdir)           # again, now that no update can change it
            if a.expect_generation and (not state or not state["generation"].startswith(a.expect_generation)):
                raise StoreError(f"{guest}: generation {(state or {}).get('generation')} is not {a.expect_generation}")
            odd = [p.name for p in gdir.iterdir() if p.name == ".vm-update.pending"
                   or fnmatch.fnmatch(p.name, ".vm-update.*.qcow2") or fnmatch.fnmatch(p.name, "*.merging*")]
            if odd:
                raise StoreError(f"{guest}: an update is unfinished here ({', '.join(sorted(odd))}): vm-update --finish")
            disks = guest_disks(gdir)
            infos = {}
            for name, _ in disks:
                info = disk_info(gdir / name)
                if info["format"] != "qcow2":
                    raise StoreError(f"{guest}: {name} is {info['format']}, not qcow2")
                if info["backing"]:
                    raise StoreError(f"{guest}: {name} has a backing file ({info['backing']})")
                if info["corrupt"]:
                    raise StoreError(f"{guest}: {name} is marked corrupt")
                infos[name] = info
            snaps = {}
            if encode:
                for name, _ in disks:
                    snaps[name], why = snapshot_shape(Path(os.path.realpath(gdir / name)))
                    if why:
                        say(f"{guest}: {name} can't be stored as a zstd form ({why}); storing it as it is")
                        encode = False
            fences = []
            src_sums: dict[str, str] = {}
            try:
                for name, _ in disks:
                    fences.append(Fence(Path(os.path.realpath(gdir / name))))
                before, copies, how = {}, {}, set()
                for name, _ in disks:
                    src = Path(os.path.realpath(gdir / name))
                    before[name] = stat_key(src)
                    copies[name] = stage_tmp()
                    t = time.monotonic()
                    if encode:
                        # the form, proven while the fence holds; image-state is checked against the source
                        form_encode(src, copies[name], snaps[name])
                        form_prove(src, copies[name], snaps[name])
                        src_sums[name] = sha256_file(src)
                        how.add(FORM)
                    elif reflink:
                        try:
                            how.add(copy_file(src, copies[name], "reflink"))
                        except ReflinkFailed as e:
                            # The room check counted it as no new space: a plain copy is checked again.
                            say(f"{guest}: {e}; copying it instead")
                            publish_room(store, guest, allocated(src))
                            how.add(copy_file(src, copies[name], "plain"))
                    else:
                        how.add(copy_file(src, copies[name], cfg.copy))
                    say(f"{guest}: copied {name} ({'/'.join(sorted(how))}, {time.monotonic() - t:.1f} s)")
            finally:
                for f in fences:
                    f.close()
            # Sidecars too while the fleet lock holds: an update can't change them under us.
            side_copies = {}
            for rel in sidecar_files(gdir, {n for n, _ in disks}):
                side_copies[rel] = (stage_tmp(), os.stat(gdir / rel).st_mode & 0o7777)
                shutil.copyfile(gdir / rel, side_copies[rel][0])
        for name, _ in disks:
            if stat_key(Path(os.path.realpath(gdir / name))) != before[name]:
                raise StoreError(f"{guest}: {name} changed during the copy; nothing published")
        sums = {}
        for name, _ in disks:
            sums[name] = sha256_file(copies[name])
            was = src_sums.get(name, sums[name])     # the disk's own bytes (a form's source)
            if state and state["sha256"].get(name) != was:
                raise StoreError(f"{guest}: {name} changed since vm-update recorded it in image-state "
                                 f"({was[:12]}, image-state says {str(state['sha256'].get(name))[:12]})")
            staged.append((copies[name], f"sha256-{sums[name]}.qcow2"))
        files = {}
        for rel, (tmp, mode) in side_copies.items():
            h = sha256_file(tmp)
            files[rel] = {"object": f"sha256-{h}.file", "mode": f"{mode:04o}", "size": os.path.getsize(tmp)}
            staged.append((tmp, f"sha256-{h}.file"))
        vid = vid_of_generation(state["generation"]) if state else vid_of_sums(sums)
        m = {"schema": SCHEMA, "guest": guest, "version": vid,
             "generation": state["generation"] if state else None,
             "updates": state["updates"] if state else None, "parent": None, "published": utc_now(),
             "publisher": {"host": os.uname().nodename.split(".")[0], "from": str(gdir.resolve()),
                           "testvm_commit": testvm_commit(), "tool": TOOL,
                           "copy": FORM if how == {FORM} else "reflink" if how == {"reflink"} else "plain"},
             "note": a.note or "",
             "disks": [{"name": n, "role": r, "virtual_size": infos[n]["virtual_size"],
                        "file_size": os.path.getsize(copies[n]), "chain": [f"sha256-{sums[n]}.qcow2"],
                        "snapshots": infos[n]["snapshots"]} for n, r in disks],
             "files": files}
        if kind == DISKSET:
            m["kind"] = DISKSET
        for d in m["disks"]:
            if d["name"] in src_sums:
                d["encoding"] = {"form": FORM, "from_sha256": src_sums[d["name"]],
                                 "from_size": before[d["name"]][0]}
        done, what = commit_version(store, guest, vid, m, staged, a.set_latest or follow)
        tmps.clear()
        say(f"{guest}: {vid} {'published; ' + what if done else what}")
        if src_sums and gdir.resolve() == (cfg.vms / guest).resolve() and not gdir.is_symlink():
            # vms/G's disks become reflinks of the forms, image-state following (section 3.0b)
            try:
                r = reencode_vms(cfg, store, guest, dry=False, allow_stateless=False)
                say(f"{guest}: vms/{guest}: {r['result']}" + (f" ({r['why']})" if r.get("why") else "")
                    + ("; vm-store compress it later" if r["result"] in ("busy", "no-reflink") else ""))
            except StoreError as e:
                say(f"{guest}: vms/{guest} keeps its bytes ({e}); vm-store compress {guest} later")
        print(f"{guest} {vid}")
        return 0
    finally:
        for p in tmps:
            with contextlib.suppress(FileNotFoundError):
                p.unlink()


def cmd_publish(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if store.role != "mirror":
        raise StoreError(f"publish runs on the mirror (Chopin); {store.root} is a {store.role}")
    if a.changed and (a.guests or a.from_dir):
        raise Usage("--changed takes no GUEST or --from")
    if a.from_dir and len(a.guests) > 1:
        raise Usage("--from takes one GUEST")
    if getattr(a, "diskset", False) and not a.from_dir:
        raise Usage("--diskset goes with --from")
    if getattr(a, "inputs", False):
        if not a.from_dir:
            raise Usage("--inputs goes with --from DIR (publish --from DIR --inputs in.NAME)")
        if getattr(a, "diskset", False):
            raise Usage("--inputs or --diskset, not both")
    elif getattr(a, "include", None) or getattr(a, "exclude", None):
        raise Usage("--include and --exclude go with --inputs")
    stateless = [g for v in a.stateless for g in v.replace(",", " ").split()]
    if stateless and not a.changed:
        raise Usage("--stateless goes with --changed (publish GUEST publishes a state-less guest by name)")
    for g in stateless:
        if not GUEST_RE.fullmatch(g):
            raise Usage(f"not a guest name: {g!r}")
    rcs = []
    if a.changed:
        todo, extra = [], []
        for g in sorted(set(stateless)):
            if not (cfg.vms / g).is_dir():
                say(f"{g}: --stateless names it, but there is no {cfg.vms / g}")
                rcs.append(1)
        for gdir in sorted(cfg.vms.iterdir()) if cfg.vms.is_dir() else []:
            if gdir.is_dir() and not (gdir / "image-state").exists() and gdir.name in stateless:
                # Opted in: its i VID is known only once its disks are hashed, so it is
                # always copied, and dropped at commit when that version is there already.
                try:
                    size = sum(allocated(gdir / n) for n, _ in guest_disks(gdir))
                except StoreError as e:
                    say(f"{gdir.name}: {e}")
                    rcs.append(e.rc)
                    continue
                todo.append((size, gdir.name, gdir, True))
                extra.append(gdir.name)
                continue
            if not gdir.is_dir() or not (gdir / "image-state").exists():
                continue
            try:
                st = read_state(gdir)
                vid = vid_of_generation(st["generation"])
                if (store.vdir(gdir.name) / f"{vid}.json.sha256").exists():
                    continue
                size = sum(allocated(gdir / n) for n, _ in guest_disks(gdir))
            except StoreError as e:
                say(f"{gdir.name}: {e}")
                rcs.append(e.rc)               # a guest that can't be judged is a failure, not "unchanged"
                continue
            todo.append((size, gdir.name, gdir, False))
        jobs = [(g, d, f) for _, g, d, f in sorted(todo)]
        changed = [g for g, _, f in jobs if not f]
        say(f"{len(changed)} guest(s) changed: {' '.join(changed) or 'none'}"
            + (f"; state-less, to hash: {' '.join(sorted(extra))}" if extra else ""))
    elif a.from_dir:
        d = Path(a.from_dir)
        # inputs: by the path as given (a rebuild-inputs/NAME that is a store link resolves to .../in.NAME)
        default = (INPUTS_PREFIX + Path(os.path.abspath(d)).name if getattr(a, "inputs", False)
                   else d.resolve().name)
        jobs = [(a.guests[0] if a.guests else default, d, False)]
    elif a.guests:
        jobs = [(g, cfg.vms / g, False) for g in a.guests]
    else:
        raise Usage("publish GUEST... | --changed")
    names = [g for g in dict.fromkeys(g for g, _, _ in jobs) if GUEST_RE.fullmatch(g)]
    before = {g: latest_vid(store, g) for g in names}
    for guest, gdir, follow in jobs:
        try:
            rcs.append(publish_one(cfg, store, guest, gdir, a, follow=follow))
        except StoreError as e:
            say(f"{guest}: {e}")
            rcs.append(e.rc)
    rc = next((c for c in (1, 4, 3, 2) if c in rcs), 0)
    # The caches follow: each cache host links the guests whose latest moved, while push
    # (if asked) runs; publish's own locks are released by now.
    moved = [g for g in names if latest_vid(store, g) not in (None, before[g])]
    pruned_too = [g for g in moved if latest_kind(store, g) != DISKSET]   # retention follows (inputs too)
    for g in [g for g in moved if latest_kind(store, g) != "guest"]:
        say(f"{g}: {kind_label(latest_kind(store, g))}: no cache host links it")
        moved.remove(g)
    remotes, box, bg = Remotes(), {}, None
    if moved and not a.no_relink and not a.dry_run:
        def relink_bg() -> None:
            try:
                box["results"] = relink(cfg, store, moved, cache_hosts(cfg), remotes=remotes)
            except Exception as e:             # reported below; the publish stands
                box["error"] = e
        say(f"relinking the cache hosts to {len(moved)} guest(s): {' '.join(moved)}")
        bg = threading.Thread(target=relink_bg, daemon=True)
        bg.start()
    try:
        pushed = False
        if a.push and not a.dry_run:
            try:
                push(cfg, store, now=False, dry=False)
                pushed = True                  # it pruned too
            except Busy as e:
                say(f"push not done: {e}")
            except StoreError as e:
                say(f"push failed (the publish stands; status shows what is unpushed): {e}")
                rc = rc or e.rc
        if pruned_too and not pushed and not a.dry_run:
            # the version it superseded goes here once Bigfoot holds it (else at the next push)
            auto_prune(cfg, store, "publish", guests=set(pruned_too))
        if bg:
            bg.join()
    finally:
        remotes.stop()                         # an interrupt: no ssh is left behind
    if bg:
        if "error" in box:
            say(f"relink failed (the publish stands): {box['error']}")
            rr = 1
        else:
            for line in relink_report(box["results"]):
                say(f"relink: {line}")
            rr = relink_rc(box["results"])
        if rr == 3:
            rc = rc or 3                       # busy or down hosts: they catch up at the next relink
        elif rr:
            rc = rc if rc in (1, 2, 4) else 1
    return rc


# --- Bigfoot's health ----------------------------------------------------------------

# Bigfoot's side of the probe, run by sh with POOL, SINCE (a journalctl --since, or 0:
# no kernel log check), the reset ERE and LOCK (xfer.lock's path, or -: not checked).
# Every step runs whatever the one before did, under its own timeout, and its section
# ends with its exit status:
#     @@ list / @@ status / @@ journal / @@ lock  ...output...  @@ rc N        then @@ end
# The kernel log is read by _TRANSPORT=kernel, not -k (which means this boot only), so
# resets before a reboot count while the journal is persistent.  The lock is tried only
# on an ONLINE pool (a suspended one hangs the open).
BF_HEALTH_SH = r"""
pool=$1 since=$2 re=$3 lock=$4
t() { if command -v timeout >/dev/null 2>&1; then timeout -k 2 STEP "$@"; else "$@"; fi; }
echo "@@ list"
h=$(t zpool list -H -o health "$pool" 2>&1)
rc=$?
printf '%s\n' "$h"
echo "@@ rc $rc"
echo "@@ status"
t zpool status "$pool" 2>&1
echo "@@ rc $?"
if [ "$since" != 0 ]; then
    echo "@@ journal"
    out=$(t sudo -n journalctl _TRANSPORT=kernel --since="$since" --no-pager -q 2>&1)
    rc=$?
    if [ "$rc" -eq 0 ]; then
        printf '%s\n' "$out" | grep -E -e "$re"
    else
        printf '%s\n' "$out" | head -n 3
    fi
    echo "@@ rc $rc"
fi
if [ "$lock" != - ] && [ "$h" = ONLINE ]; then
    echo "@@ lock"
    t flock -n -E BUSY "$lock" true 2>&1
    echo "@@ rc $?"
fi
echo "@@ end"
""".replace("STEP", str(BF_STEP_TIMEOUT)).replace("BUSY", str(XFER_BUSY))


def step_status(rc: int | None) -> str:
    """A probe step's exit status in words: 124/137 are timeout's (the step's own limit)."""
    return "timed out" if rc in (124, 137) else f"exit status {rc}"


def parse_health(text: str, pool: str, window: str | None, pool_only: bool = False,
                 cut: bool = False) -> tuple[bool, list[str], dict]:
    """BF_HEALTH_SH's output read: (ok, reasons, detail).  Not ok if the pool isn't
    ONLINE; unless POOL_ONLY, also while a scrub or resilver runs, or with a USB reset
    line in the kernel log of the last WINDOW (None: not checked).  A kernel log sudo
    can't read is a warning in detail, not a reason.  CUT: the output stops where the
    probe ran out of time; a step it didn't finish gives no reason (the caller names the
    timeout), what came before still counts."""
    sections: dict[str, dict] = {}
    cur = None
    for line in text.splitlines():
        if line.startswith("@@ "):
            word = line[3:].split()
            if word and word[0] == "rc" and cur:
                sections[cur]["rc"] = int(word[1]) if len(word) > 1 and word[1].isdigit() else None
                sections[cur]["done"] = True
                cur = None
            elif word:
                cur = word[0]
                sections[cur] = {"lines": [], "rc": None, "done": False}
            continue
        if cur:
            sections[cur]["lines"].append(line)
    reasons: list[str] = []
    detail: dict = {"pool": pool, "health": None, "scan": None, "resets": None, "last_reset": None,
                    "window": window, "xfer_lock": None, "warnings": []}
    lst = sections.get("list")
    words = [w for w in lst["lines"] if w.strip()] if lst else []
    if lst and lst["rc"] == 0 and len(words) == 1 and re.fullmatch(r"[A-Z]+", words[0].strip()):
        detail["health"] = words[0].strip()
        if detail["health"] != "ONLINE":
            reasons.append(f"pool {pool} is {detail['health']}")
    elif not cut or (lst and lst["done"]):
        why = (words[0].strip() if words else "") or ("no answer" if not lst else step_status(lst["rc"]))
        reasons.append(f"zpool list {pool} failed: {why}")
    st = sections.get("status")
    if st:
        status = "\n".join(st["lines"])
        m = re.search(r"\b(scrub|resilver) in progress", status)
        scan = re.search(r"^\s*scan:\s*(.*)$", status, re.M)
        detail["scan"] = scan[1].strip() if scan else None
        if m and not pool_only:
            reasons.append(f"a {m[1]} is in progress on {pool}")
        if st["done"] and st["rc"] != 0:
            detail["warnings"].append(f"zpool status {pool}: {step_status(st['rc'])}")
    if window is not None:
        jr = sections.get("journal")
        if not jr or not jr["done"]:
            if not cut:
                detail["warnings"].append("the kernel log was not checked (the probe stopped before it)")
        elif jr["rc"] != 0:
            first = next((x.strip() for x in jr["lines"] if x.strip()), step_status(jr["rc"]))
            detail["warnings"].append(f"USB resets not checked: sudo -n journalctl failed: {first}")
        else:
            hits = [x.strip() for x in jr["lines"] if re.search(USB_RESET_ERE, x)]
            detail["resets"] = len(hits)
            detail["last_reset"] = hits[-1] if hits else None
            if hits and not pool_only:
                reasons.append(f"{len(hits)} USB reset/disconnect line(s) in Bigfoot's kernel log in the last "
                               f"{window}; last: {hits[-1]}")
    lk = sections.get("lock")
    if lk and lk["done"]:
        detail["xfer_lock"] = {0: "free", XFER_BUSY: "busy"}.get(lk["rc"])
    if "end" not in sections and not cut:
        detail["warnings"].append("the probe didn't finish")
    return not reasons, reasons, detail


def drain(f, buf: list[bytes]) -> None:
    """F's lines into BUF until EOF (a reader thread's body); a closed F ends it."""
    with contextlib.suppress(OSError, ValueError):
        for line in iter(f.readline, b""):
            buf.append(line)


def bigfoot_health(cfg: Config, pool_only: bool = False, lock: bool = False) -> tuple[bool, list[str], dict]:
    """Bigfoot's health, in one ssh round trip under BF_PROBE_TIMEOUT: (ok, reasons,
    detail) by parse_health.  No answer in time is unhealthy, with whatever the probe
    said before it (a SUSPENDED pool, say, before zpool status hung).  POOL_ONLY: only
    the pool's health counts (readers), and the kernel log isn't read.  LOCK: also
    whether xfer.lock is free (detail's xfer_lock: free, busy, or None: not known)."""
    window = None if pool_only or not cfg.bf_reset_secs else cfg.bf_reset_window
    args = [cfg.bf_pool, f"-{cfg.bf_reset_secs}s" if window else "0", USB_RESET_ERE,
            f"{cfg.bf_stage}/xfer.lock" if lock else "-"]
    cmd = (["ssh", *SSH_OPTS, cfg.bf_host, "sh -s -- " + " ".join(map(shlex.quote, args))] if cfg.bf_host
           else ["sh", "-s", "--", *args])
    host = cfg.bf_host or "here"
    detail = {"host": host, "pool": cfg.bf_pool, "health": None, "window": window, "warnings": []}
    try:
        p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             start_new_session=True)
    except OSError as e:
        return False, [f"can't run {cmd[0]}: {e}"], detail
    out: list[bytes] = []
    err: list[bytes] = []
    readers = [threading.Thread(target=drain, args=(f, b), daemon=True) for f, b in ((p.stdout, out), (p.stderr, err))]
    timed_out = False
    try:
        for r in readers:
            r.start()
        with contextlib.suppress(OSError):  # it ended before reading it all
            p.stdin.write(BF_HEALTH_SH.encode())
            p.stdin.close()
        deadline = time.monotonic() + BF_PROBE_TIMEOUT
        for r in readers:
            r.join(max(0.0, deadline - time.monotonic()))
        timed_out = any(r.is_alive() for r in readers)
        if not timed_out:
            p.wait(max(1.0, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        timed_out = True
    except BaseException:                     # a signal, ^C: never leave the ssh behind
        stop_probe(p, readers)
        raise
    if timed_out:
        stop_probe(p, readers)
        text = b"".join(out).decode(errors="replace")
        _, reasons, d = parse_health(text, cfg.bf_pool, window, pool_only, cut=True)
        d["host"] = host
        return False, [f"Bigfoot did not answer within {BF_PROBE_TIMEOUT}s", *reasons], d
    for f in (p.stdout, p.stderr):              # its readers saw EOF
        with contextlib.suppress(OSError):
            f.close()
    text = b"".join(out).decode(errors="replace")
    if "@@ " not in text:
        e = b"".join(err).decode(errors="replace").strip()
        why = e.splitlines()[-1] if e else f"exit status {p.returncode}"
        return False, [f"{host}: no answer from the probe: {why}"], detail
    ok, reasons, d = parse_health(text, cfg.bf_pool, window, pool_only)
    d["host"] = host
    return ok, reasons, d


def stop_probe(p: subprocess.Popen, readers: list[threading.Thread]) -> None:
    """Kill the probe's process group (a step may still hold its pipes) and let its readers end."""
    with contextlib.suppress(OSError):
        os.killpg(p.pid, signal.SIGKILL)
    with contextlib.suppress(subprocess.TimeoutExpired):
        p.wait(5)
    for r in readers:
        r.join(2)
    if not any(r.is_alive() for r in readers):  # closing a pipe a reader is in could block
        for f in (p.stdin, p.stdout, p.stderr):
            with contextlib.suppress(OSError):
                f.close()


def bigfoot_verdict(cfg: Config, lock: bool = False) -> tuple[bool, str, dict]:
    """The full probe as one phrase for an error message: (ok, text, detail).  LOCK
    (after a failed rsync): also say if xfer.lock is busy, another transfer holding it
    past this one's lock wait."""
    ok, reasons, detail = bigfoot_health(cfg, lock=lock)
    busy = "; Bigfoot's xfer.lock is still held (another transfer, or a stuck one)" if detail.get("xfer_lock") == "busy" else ""
    if ok:
        return ok, f"Bigfoot looks healthy (pool {cfg.bf_pool} {detail.get('health')}){busy}", detail
    return ok, f"Bigfoot is not healthy: {'; '.join(reasons)}{busy}", detail


def bigfoot_gate(cfg: Config, what: str, refuse: str, pool_only: bool = False, dry: bool = False) -> dict | None:
    """Unhealthy("WHAT: Bigfoot is not healthy: ...; REFUSE") unless the probe passes
    (POOL_ONLY: the pool is ONLINE; readers).  DRY: say the verdict, never refuse.
    The probe's detail, or None if VM_STORE_BF_GATE=0 skipped it (loudly)."""
    if not cfg.bf_gate:
        say(f"WARNING: VM_STORE_BF_GATE=0: {what} without checking Bigfoot's health")
        return None
    ok, reasons, detail = bigfoot_health(cfg, pool_only=pool_only)
    for w in detail.get("warnings", []):
        say(f"{what}: bigfoot: warning: {w}")
    if ok:
        if dry:
            say(f"{what}: Bigfoot is healthy (pool {cfg.bf_pool} {detail.get('health')})")
        return detail
    msg = f"{what}: Bigfoot is not healthy: {'; '.join(reasons)}"
    if dry:
        say(f"{msg}; a real run would refuse (--dry-run)")
        return detail
    raise Unhealthy(f"{msg}; {refuse}")


def xfer_rsync_path(cfg: Config) -> str:
    """The --rsync-path of an rsync with Bigfoot: under its xfer.lock, waited for less
    long than the rsync's --timeout (which counts that silent wait), then XFER_BUSY."""
    t = int(cfg.rsync_timeout)
    return (f"--rsync-path=flock -w {max(1, t - min(30, t // 2))} -E {XFER_BUSY} {cfg.bf_stage}/xfer.lock "
            "nice -n19 rsync")


def run_xfer(cmd: list[str]) -> int:
    """run_child an rsync with Bigfoot, again while its xfer.lock stays busy (XFER_BUSY),
    up to XFER_LOCK_WAIT in all: the queue of one stream at a time."""
    t0 = time.monotonic()
    while True:
        rc = run_child(cmd)
        if rc != XFER_BUSY or time.monotonic() - t0 >= XFER_LOCK_WAIT:
            return rc
        say("bigfoot: xfer.lock is busy (another transfer); waiting for it again")


def cmd_bigfoot_health(cfg: Config, a) -> int:
    try:
        store = Store(cfg.root, cfg)
    except StoreError as e:
        raise Usage(f"bigfoot-health runs on the mirror (Chopin), the only host that talks to Bigfoot: {e}")
    if store.role != "mirror":
        raise Usage(f"bigfoot-health runs on the mirror (Chopin), the only host that talks to Bigfoot; "
                    f"{store.root} is a {store.role}")
    ok, reasons, detail = bigfoot_health(cfg, pool_only=a.pool_only)
    if a.json:
        print(json.dumps({"ok": ok, "reasons": reasons, **detail}, indent=1))
    else:
        for w in detail.get("warnings", []):
            say(f"bigfoot: warning: {w}")
        if ok:
            resets = (f", no USB resets in {detail['window']}" if detail.get("resets") == 0 else
                      ", USB resets not checked" if not a.pool_only else "")
            print(f"healthy: pool {cfg.bf_pool} {detail.get('health')}" + resets)
        else:
            print("unhealthy: " + "; ".join(reasons))
    return 0 if ok else 1


# --- push ----------------------------------------------------------------------------

def bigfoot_listing(cfg: Config, full: bool = False) -> dict:
    out = remote_py(cfg.bf_host, LIST_PY, {"root": cfg.bf_root, "full": full})
    if (out.get("store") or {}).get("role") != "master":
        raise StoreError(f"bigfoot: {cfg.bf_root} is not a master store (vm-store init --bigfoot)")
    return out


def local_listing(store: Store) -> dict:
    """What push may send: objects, and only complete manifests (both files, the .json
    matching its .sha256: a lone .json is an unfinished publish), each latest."""
    out = {"objects": {}, "meta": {}, "sha256": {}, "json_sha": {}, "latest": {}}
    for n in store.object_names():
        out["objects"][n] = canonical_size(store, n)   # a form in place: the size Bigfoot holds
    for g in sorted(p.name for p in store.guests.iterdir() if p.is_dir()):
        lp = store.guests / g / "latest"
        if lp.is_file():
            out["latest"][g] = lp.read_text()
    for g, vid, _m, sha in store.manifests():
        jr = f"{g}/versions/{vid}.json"
        sr = jr + ".sha256"
        out["meta"][jr] = (store.vdir(g) / f"{vid}.json").stat().st_size
        out["meta"][sr] = (store.vdir(g) / f"{vid}.json.sha256").stat().st_size
        out["sha256"][sr] = (store.vdir(g) / f"{vid}.json.sha256").read_text()
        out["json_sha"][jr] = sha
    return out


def first_word(text: str | None) -> str | None:
    parts = (text or "").split()
    return parts[0] if parts else None


def unpushed(here: dict, there: dict) -> dict:
    """What Bigfoot lacks.  A file there that differs from ours is not sent again
    (it is never replaced): differs() reports it."""
    meta = []
    for jr, sha in here["json_sha"].items():
        sr = jr + ".sha256"
        tj, ts = there.get("json_sha", {}).get(jr), first_word(there["sha256"].get(sr))
        if (tj is not None and tj != sha) or (ts is not None and ts != sha):
            continue
        if tj is None or ts is None:
            meta += [jr, sr]                   # a manifest goes with its .sha256
    return {"objects": sorted(n for n in here["objects"] if n not in there["objects"]),
            "meta": sorted(meta),
            "latest": sorted(g for g, t in here["latest"].items() if there["latest"].get(g) != t)}


def differs(here: dict, there: dict, keep=lambda rel: True) -> list[str]:
    """Files Bigfoot has with other bytes than ours (by size for objects, by sha256
    for manifests), and manifests there that don't match their own .sha256."""
    out = [f"objects/{n}: {there['objects'][n]} bytes on bigfoot, {s} here"
           for n, s in sorted(here["objects"].items()) if n in there["objects"] and there["objects"][n] != s]
    flagged = set()
    for jr, sha in sorted(here["json_sha"].items()):
        if not keep(jr):
            continue
        sr = jr + ".sha256"
        tj, ts = there.get("json_sha", {}).get(jr), first_word(there["sha256"].get(sr))
        if tj is not None and tj != sha:
            out.append(f"guests/{jr}: differs on bigfoot")
            flagged.add(jr)
        elif ts is not None and ts != sha:
            out.append(f"guests/{sr}: differs on bigfoot")
            flagged.add(jr)
    for jr, tj in sorted(there.get("json_sha", {}).items()):
        if not keep(jr) or jr in flagged:
            continue
        ts = first_word(there["sha256"].get(jr + ".sha256"))
        if ts is not None and ts != tj:
            out.append(f"guests/{jr}: doesn't match its .sha256 on bigfoot")
        elif ts is None and jr not in here["json_sha"]:
            out.append(f"guests/{jr}: on bigfoot without its .sha256, and not a manifest here")
    return out


def push_rsync(cfg: Config, src_dir: Path, names: list[str], dest: str) -> int:
    with tempfile.NamedTemporaryFile("w", prefix="vm-store-push.", suffix=".list", delete=False) as f:
        f.write("".join(n + "\n" for n in names))
        listing = f.name
    try:
        cmd = ["nice", "-n19", "rsync", "-t", "--chmod=Fa-w", "--fsync", "--no-whole-file", "--partial-dir=.partial",
               f"--bwlimit={cfg.bwlimit}", "--compress", "--compress-choice=zstd", "--compress-level=1",
               xfer_rsync_path(cfg), f"--timeout={cfg.rsync_timeout}"]
        if cfg.bf_host:
            cmd += ["-e", SSH_E]
        target = f"{cfg.bf_host}:{cfg.bf_stage}/incoming/{dest}" if cfg.bf_host else f"{cfg.bf_stage}/incoming/{dest}"
        return run_xfer(cmd + [f"--files-from={listing}", f"{src_dir}/", target])
    finally:
        os.unlink(listing)


def push(cfg: Config, store: Store, now: bool, dry: bool) -> dict:
    if store.role != "mirror":
        raise StoreError(f"push runs on the mirror (Chopin); {store.root} is a {store.role}")
    with flocked(store.root / ".push.lock", block=False, busy="another push is running"):
        if not now and not in_window(cfg.window):
            raise Busy(f"outside VM_STORE_WINDOW ({cfg.window}); --now pushes anyway")
        detail = bigfoot_gate(cfg, "push", "not pushing", dry=dry)   # --now skips the window, never this
        if dry and detail is not None and detail.get("health") != "ONLINE":
            h = detail.get("health")            # a suspended pool would hang the listing there
            why = f"pool {cfg.bf_pool} is {h}" if h else f"no health for pool {cfg.bf_pool}"
            say(f"push: not listing Bigfoot: {why} (--dry-run)")
            return {"objects": [], "meta": [], "latest": []}
        there = bigfoot_listing(cfg)
        here = local_listing(store)
        todo = unpushed(here, there)
        bad = differs(here, there)
        formed = [n for n in todo["objects"] if bytes_sha(store, n) != sha_of(n)]
        if formed:                             # its bytes aren't its name's: never to Bigfoot
            raise StoreError(f"push: {len(formed)} unpushed object(s) hold their zstd form here, not the bytes "
                             f"their names say ({formed[0]}): nothing sent")
        sizes = sum(os.path.getsize(store.obj(n)) for n in todo["objects"])
        say(f"push: {len(todo['objects'])} object(s), {gib(sizes)}; {len(todo['meta'])} manifest file(s); "
            f"{len(todo['latest'])} latest")
        for d in bad:
            say(f"push: {d}: not sent, never replaced there (vm-store verify --where bigfoot)")
        if dry:
            for k in ("objects", "meta", "latest"):
                for n in todo[k]:
                    print(f"{k} {n}")
            for d in bad:
                print(f"differs {d}")
            return todo
        if not any(todo.values()):
            if bad:
                raise StoreError(f"push: {len(bad)} file(s) differ on bigfoot; fix them there by hand")
            auto_prune(cfg, store, "push")
            return todo
        failed, verdict = [], None
        for what, src, names, dest in (("objects", store.objects, todo["objects"], ""),
                                       ("manifests", store.guests, todo["meta"], "meta/"),
                                       ("latest", store.guests, [f"{g}/latest" for g in todo["latest"]], "latest/")):
            if not names:
                continue
            rc = push_rsync(cfg, src, names, dest)
            if rc == 0:
                continue
            failed.append(f"{what} (exit status {rc})")
            if verdict is None:                # once: 30 is rsync's I/O timeout, 12/35/255 a dropped link
                ok, verdict, _ = bigfoot_verdict(cfg, lock=True)
                msg = f"push: rsync of the {what} failed (exit status {rc}); {verdict}"
                if not ok and cfg.bf_gate:
                    raise StoreError(f"{msg}; stopped (push again once it is healthy)")
                say(msg)
        try:
            done = remote_py(cfg.bf_host, ACCEPT_PY, {"root": cfg.bf_root, "stage": cfg.bf_stage,
                                                      "objects": todo["objects"], "meta": todo["meta"],
                                                      "latest": todo["latest"]})
        except StoreError as e:
            raise StoreError(f"push: bigfoot's accept failed: {e}; {verdict or bigfoot_verdict(cfg)[1]}")
        for s in done["skipped"]:
            say(f"push: bigfoot skipped {s}")
        say(f"push: bigfoot took {len(done['objects'])} object(s), {len(done['meta'])} manifest file(s), "
            f"{len(done['latest'])} latest")
        if failed:
            raise StoreError(f"push: rsync of the {', '.join(failed)} failed ({verdict}); run push again to resume")
        if bad:
            raise StoreError(f"push: {len(bad)} file(s) differ on bigfoot; fix them there by hand")
        if done["skipped"]:
            raise StoreError("push: bigfoot skipped some files; run push again (vm-store verify --where bigfoot)")
        auto_prune(cfg, store, "push")
        return todo


def auto_prune(cfg: Config, store: Store, what: str, guests: set[str] | None = None) -> None:
    """Retention after WHAT (push, publish, link) moved or sent a version: the superseded
    versions here go (VM_STORE_KEEP, default 1).  Its failure never fails WHAT."""
    try:
        prune(cfg, store, guests=guests)
    except StoreError as e:
        say(f"{what}: not pruned ({e}); vm-store gc prunes later")


def cmd_push(cfg: Config, a) -> int:
    push(cfg, Store(cfg.root, cfg), a.now, a.dry_run)
    return 0


# --- ensure and fetch ----------------------------------------------------------------

def resolve_latest(store: Store, guest: str, srcs: list[Source], offline: bool) -> tuple[str, str, bytes | None]:
    """(VID, manifest sha, the source's latest line to cache once its manifest checks out, or None)."""
    inputs = guest.startswith(INPUTS_PREFIX)
    if store.role == "mirror" or offline:
        got = store.latest(guest)
        if not got:
            raise (NoEntry if inputs and store.role == "mirror" else StoreError)(
                f"no latest for {guest} here" + (" (--offline)" if offline else ""))
        return got[0], got[1], None
    answered = False
    for s in srcs:
        try:
            data = s.read(f"guests/{guest}/latest")
        except Unreachable as e:
            say(f"{e}")
            continue
        if data is None:
            answered = True
            continue
        vid, sha = parse_latest(data.decode())
        return vid, sha, data
    got = store.latest(guest)
    if not got:
        raise (NoEntry if inputs and answered else StoreError)(
            f"no source has a latest for {guest}, and none is cached here")
    say(f"warning: no source answered for {guest}; using the cached latest {got[0]}")
    return got[0], got[1], None


def resolve_manifest(store: Store, guest: str, vid: str, want: str | None, srcs: list[Source]) -> tuple[dict, str]:
    cached = store.manifest(guest, vid)
    if cached:
        if want and want != cached[1]:
            raise StoreError(f"store divergence: {guest}@{vid} is {cached[1][:12]} here, latest says {want[:12]}")
        check_manifest(cached[0], guest, vid)
        return cached
    if store.role == "mirror":
        raise StoreError(f"no manifest {guest}@{vid} here")
    errors = []
    for s in srcs:
        try:
            shaf = s.read(f"guests/{guest}/versions/{vid}.json.sha256")
            data = s.read(f"guests/{guest}/versions/{vid}.json") if shaf else None
        except Unreachable as e:
            say(f"{e}")
            continue
        if not shaf or data is None:
            continue
        stated, sha = shaf.decode().split()[0], sha256_bytes(data)
        if sha != stated or (want and sha != want):
            errors.append(f"{s.name}: manifest sha mismatch ({sha[:12]}, its .sha256 says {stated[:12]}"
                          + (f", latest says {want[:12]})" if want else ")"))
            say(errors[-1])
            continue
        m = json.loads(data)
        check_manifest(m, guest, vid)
        vd = store.vdir(guest)
        vd.mkdir(parents=True, exist_ok=True)
        write_atomic(vd / f"{vid}.json", data, 0o444)
        write_atomic(vd / f"{vid}.json.sha256", shaf, 0o444)
        return m, sha
    raise StoreError(f"no good manifest for {guest}@{vid} from any source" + (f": {'; '.join(errors)}" if errors else ""))


def fetch_object(store: Store, name: str, srcs: list[Source]) -> None:
    """Section 2.6 step 4: rsync into .incoming, check its sha, then rename into objects/."""
    hexd = OBJ_RE.fullmatch(name)[1]
    got = store.incoming / name
    for s in srcs:
        if s.down:
            continue
        try:
            s.check()
        except Unreachable as e:
            say(f"{e}")
            continue
        say(f"fetching {name[:19]}… from {s.name}")
        rc = (run_xfer if s.bigfoot else run_child)(s.rsync_cmd(f"objects/{name}", f"{store.incoming}/"))
        if rc != 0 or not got.is_file():
            verdict = s.after_failure() if rc != 0 else ""
            say(f"{s.name}: rsync of {name} failed (exit status {rc})" + (f"; {verdict}" if verdict else ""))
            continue
        h, rec = sha256_file(got), None
        if h != hexd and name.endswith(".qcow2"):
            # the source holds its zstd form in its place (section 3.0b): good when its
            # record (fetched now, after the bytes) gives these bytes
            try:
                data = s.read(f"forms/{name}.json")
                rec = check_record(json.loads(data), name) if data else None
            except (Unreachable, ValueError, StoreError) as e:
                say(f"{s.name}: forms/{name}.json: {e}")
            if rec and (rec["sha256"], rec["size"]) != (h, os.path.getsize(got)):
                rec = None
        if h != hexd and rec is None:
            say(f"{s.name}: {name} arrived with other bytes; trying the next source")
            got.unlink()
            continue
        if rec is not None:
            install_record(store, dict(rec, adopted="fetched", adopted_on=here()))   # before the bytes it vouches for are visible
        os.chmod(got, 0o444 if name.endswith(".qcow2") else 0o400)
        os.rename(got, store.obj(name))
        fsync_dir(store.objects)
        return
    raise StoreError(f"no source gave good bytes for {name}: run `vm-store verify` on chopin")


def marker_ok(leaf: Path, sha: str) -> bool:
    try:
        return json.loads((leaf / ".vm-store.json").read_text()).get("manifest_sha256") == sha
    except (OSError, ValueError):
        return False


def materialize(store: Store, guest: str, vid: str, m: dict, sha: str, cfg: Config | None = None) -> Path:
    """Section 1.7, under lock: live/G/VID/G/, made in a tmp dir and renamed."""
    if manifest_kind(m) == INPUTS:
        return materialize_inputs(cfg or store.cfg, store, guest, vid, m, sha)
    live = store.live / guest / vid
    leaf = live / guest
    if live.exists():
        if marker_ok(leaf, sha):
            return leaf
        raise StoreError(f"store inconsistency: {live} isn't of manifest {sha[:12]}; it may be in use, "
                         f"so it is never rebuilt over")
    tmp = store.live / guest / f".{vid}.tmp.{os.getpid()}"
    if tmp.exists():
        shutil.rmtree(tmp)
    (tmp / guest).mkdir(parents=True)
    (tmp / "objects").symlink_to("../../../objects")
    for d in m["disks"]:
        link = tmp / guest / d["name"]
        link.parent.mkdir(parents=True, exist_ok=True)
        link.symlink_to(os.path.relpath(live / "objects" / d["chain"][-1], (live / guest / d["name"]).parent))
    for rel, f in m.get("files", {}).items():
        p = tmp / guest / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(store.obj(f["object"]), p)
        fsync_file(p)
        os.chmod(p, int(f["mode"], 8))
    state = {"generation": m.get("generation"), "updates": m.get("updates"),
             "sha256": {d["name"]: bytes_sha(store, d["chain"][-1]) for d in m["disks"]}}   # its bytes' (a form's)
    (tmp / guest / "image-state").write_text(json.dumps(state, indent=1) + "\n")
    fsync_file(tmp / guest / "image-state")
    (tmp / guest / ".vm-store.json").write_text(json.dumps(
        {"guest": guest, "version": vid, "manifest_sha256": sha, "materialized": utc_now()}, indent=1) + "\n")
    fsync_file(tmp / guest / ".vm-store.json")
    # Every file and directory durable before the rename makes it visible: after a power
    # loss an empty marker would be a permanent "store inconsistency".
    for dp, _dns, _fns in os.walk(tmp, topdown=False):
        fsync_dir(dp)
    os.rename(tmp, live)
    fsync_dir(live.parent)
    return leaf


def ensure(cfg: Config, store: Store, ref: str, offline: bool, skip_token: str | None = None) -> dict:
    """GUEST@VID whole here (fetched, materialized); its folder.  Kind inputs (iso-store.md):
    stamped on the mirror too, a pruned version fetched back from Bigfoot on the mirror, and a
    live copy that changed rebuilt from the objects unless a live hold (but SKIP_TOKEN's) names it."""
    if store.role == "master":
        raise StoreError("ensure doesn't run on the master (Bigfoot)")
    guest, vid = parse_ref(ref)
    srcs = [] if store.role == "mirror" or offline else [
        s for s in cfg.sources if not (s.host is None and os.path.realpath(s.path) == os.path.realpath(store.root))]
    want = line = None
    if vid is None:
        vid, want, line = resolve_latest(store, guest, srcs, offline)
    m, sha = resolve_manifest(store, guest, vid, want, srcs)
    kind = manifest_kind(m)
    lp = store.guests / guest / "latest"

    def keep_latest() -> None:
        # Kept for --offline, and only once the version is whole here: a failed fetch
        # leaves the cached latest naming the last version that is.
        if line is not None and (not lp.exists() or lp.read_bytes() != line):
            write_atomic(lp, line)
    objs = manifest_objects(m)
    if store.role == "cache" or kind == INPUTS:
        for o in objs:                         # first: gc keeps the whole version from now on (rule c)
            store.stamp(o)
    leaf = store.live / guest / vid / guest
    result = {"dir": str(leaf), "version": vid, "disks": [d["name"] for d in m["disks"]], "objects": objs}
    if kind != "guest":
        result["kind"] = kind
    if kind == INPUTS:
        result["files"] = sorted(m.get("files", {}))
    # Section 3.2: on the mirror, an inputs version pruned here comes back from Bigfoot.
    back = store.role == "mirror" and kind == INPUTS and store.is_pruned(guest, vid)
    whole = all(store.obj(o).is_file() for o in objs)
    if not (whole and marker_ok(leaf, sha)):
        if back and not whole:
            if offline:
                raise StoreError(f"{guest}@{vid} was pruned here (Bigfoot holds it), and --offline fetches nothing")
            src = bigfoot_source(cfg)
            try:
                src.check()
            except Unreachable as e:           # its pool not ONLINE, or ssh to it failing (section 3.1)
                raise Unhealthy(f"{guest} is only on Bigfoot and Bigfoot's pool is not readable ({e})")
            srcs = [src]
            sizes = object_sizes(m)
            need = sum(sizes.get(o, 0) for o in set(objs) if not store.obj(o).is_file())
            inputs_room(cfg, store, need, {(guest, vid)})
        with store.lock():
            sizes = object_sizes(m)
            for o in objs:
                if store.obj(o).is_file():
                    continue
                if store.role == "mirror" and not back:
                    raise StoreError(f"{guest}@{vid}: object {o} is missing from the mirror (damage): vm-store verify")
                if offline:
                    raise StoreError(f"{guest}@{vid}: object {o} isn't here, and --offline fetches nothing")
                if store.role == "cache":
                    need_room(cfg, store, sizes.get(o, 0), protect=set(objs))
                try:
                    fetch_object(store, o, srcs)
                except StoreError as e:
                    if back and srcs[0].down:  # Bigfoot stopped answering, or its pool went
                        raise Unhealthy(f"{guest} is only on Bigfoot and Bigfoot's pool is not readable ({e})")
                    raise
            materialize(store, guest, vid, m, sha, cfg)
            keep_latest()
    else:
        keep_latest()
    if back and all(store.obj(o).is_file() for o in objs):
        with contextlib.suppress(FileNotFoundError):
            store.pruned_marker(guest, vid).unlink()
            say(f"{guest}@{vid}: whole here again (fetched back from Bigfoot); no longer pruned")
    if kind == INPUTS:
        changed = inputs_changed(leaf, m)
        if changed:
            held = [t for t in live_holds(store).get((guest, vid), []) if t != skip_token]
            if held:
                say(f"{guest}@{vid}: live copies changed ({', '.join(changed[:5])}"
                    + (f" and {len(changed) - 5} more" if len(changed) > 5 else "")
                    + f"); held by {', '.join(held)}, so left as they are")
                result["changed"] = changed
            else:
                with store.lock():
                    rebuild_inputs(cfg, store, leaf, m, changed)
                say(f"{guest}@{vid}: rebuilt {len(changed)} changed live cop{'y' if len(changed) == 1 else 'ies'} "
                    f"from the objects: {', '.join(changed[:5])}")
    return result


def cmd_ensure(cfg: Config, a) -> int:
    r = ensure(cfg, Store(cfg.root, cfg), a.ref, a.offline)
    print(json.dumps(r) if a.json else r["dir"])
    return 0


def cmd_fetch(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    for ref in a.refs:
        r = ensure(cfg, store, ref, offline=False)
        say(f"{ref}: {r['version']} is here")
    return 0


# --- link ----------------------------------------------------------------------------

def link_into(store: Store, p: Path) -> tuple[str, str] | None:
    """(G, VID) when the link P resolves into this store's live/G/VID (dangling or not), else None."""
    rel = os.path.relpath(os.path.realpath(p), os.path.realpath(store.live)).split(os.sep)
    if len(rel) >= 2 and rel[0] not in ("..", ".") and VID_RE.fullmatch(rel[1]):
        return rel[0], rel[1]
    return None


def runs_on(guest: str, target: Path) -> list[str]:
    """What runs on the guest folder TARGET: QEMU programs holding its disk objects (rule
    a's lock test, vm-update's qemu_holds), and a comparison of GUEST (compare.py and
    compare-freebsd.sh hold no lock between their mounts; Linux /proc only)."""
    out = []
    if target.is_dir():
        for q in sorted(target.glob("**/*")):
            if q.is_symlink() and in_store(q) and os.path.isfile(q) and qemu_holds(os.path.realpath(q)):
                out.append(f"a QEMU program has {q.name} open ({os.path.realpath(q)})")
    for d in glob_proc():
        try:
            args = Path(d, "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        if int(os.path.basename(d)) != os.getpid() and guest.encode() in args \
                and any(re.search(rb"compare(\.py|-freebsd\.sh)$", x) for x in args[:3]):
            out.append(f"a comparison of {guest} runs (pid {os.path.basename(d)})")
    return out


def glob_proc() -> list[str]:
    try:
        return [os.path.join("/proc", n) for n in os.listdir("/proc") if n.isdigit()]
    except OSError:
        return []


def link_guests(cfg: Config, store: Store) -> list[str]:
    """link --all: each vms/G that is a link into this store (made by link or by hand)."""
    try:
        return sorted(e.name for e in os.scandir(cfg.vms) if e.is_symlink() and not e.name.startswith(".")
                      and (link_into(store, Path(e.path)) or ("", ""))[0] == e.name)
    except (FileNotFoundError, NotADirectoryError):
        return []


def link_one(cfg: Config, store: Store, ref: str, offline: bool, dry: bool) -> str:
    """vms/G -> ROOT/live/G/VID/G (ensure first), by one rename.  Returns the VID."""
    guest, want = parse_ref(ref)
    p = cfg.vms / guest

    def current() -> tuple[str, str] | None:
        if not p.is_symlink():
            if os.path.lexists(p):
                raise StoreError(f"{p} is not a link (a full guest folder): link never replaces it")
            return None
        cur = link_into(store, p)
        if cur is None or cur[0] != guest:
            raise StoreError(f"{p} links to {os.readlink(p)}, not into {store.live}/{guest}: "
                             f"link replaces only its own kind of link (remove it by hand)")
        return cur

    def not_running() -> None:
        busy = runs_on(guest, p) if p.is_symlink() and os.path.isdir(p) else []
        if busy:
            raise Busy(f"{guest}: {busy[0]}" + (f" (and {len(busy) - 1} more)" if len(busy) > 1 else "")
                       + "; link it later")

    cur = current()                            # before fetching anything
    srcs = [] if offline else [s for s in cfg.sources if not (s.host is None and os.path.realpath(s.path)
                                                               == os.path.realpath(store.root))]
    vid, sha = (want, None) if want else resolve_latest(store, guest, srcs, offline)[:2]
    kind = manifest_kind(resolve_manifest(store, guest, vid, sha, srcs)[0])
    if kind == DISKSET:
        raise StoreError(f"{guest} is a disk set (a test's disks, not a guest): link never puts it in "
                         f"{cfg.vms}; `vm-store ensure {guest}@{vid}` gives its folder")
    if kind != "guest":
        raise StoreError(f"{guest} is {kind_label(kind)}, not a guest: link never puts it in {cfg.vms}; "
                         f"`vm-store link --inputs {guest}` links it into {cfg.inputs_dir}")
    if dry:
        if want is None:
            srcs = [] if offline else [s for s in cfg.sources if not (s.host is None and os.path.realpath(s.path)
                                                                       == os.path.realpath(store.root))]
            want = resolve_latest(store, guest, srcs, offline)[0]
        if cur and cur[1] == want and os.path.isdir(p):
            say(f"{guest}: already links to {want}")
        else:
            not_running()
            say(f"{guest}: would link it to {want}" + (f" (now {cur[1]})" if cur else ""))
        return want
    r = ensure(cfg, store, ref, offline)
    vid, leaf = r["version"], Path(r["dir"])
    if cur and cur[1] == vid and os.path.isdir(p):
        say(f"{guest}: {p} already links to {vid}")
        return vid
    cfg.vms.mkdir(parents=True, exist_ok=True)
    with store.lock():                         # gc waits: rule f sees the old link or the new one
        cur = current()
        not_running()
        try:
            ok = json.loads((leaf / ".vm-store.json").read_text()).get("version") == vid
        except (OSError, ValueError):
            ok = False
        if not ok:
            raise StoreError(f"{leaf} is not a whole {guest}@{vid} any more; run link again")
        tmp = cfg.vms / f".{guest}.vm-store-link.{os.getpid()}"     # LINK_TMP_RE
        with contextlib.suppress(FileNotFoundError):
            tmp.unlink()
        tmp.symlink_to(leaf)
        try:
            os.rename(tmp, p)                  # vms/G is the old link or the new one, never absent
        except OSError as e:
            with contextlib.suppress(FileNotFoundError):
                tmp.unlink()
            raise StoreError(f"{p}: {e.strerror}; left as it was")
        fsync_dir(cfg.vms)
    say(f"{guest}: {p} -> {leaf}" + (f" (was {cur[1]})" if cur else " (new)"))
    return vid


def cmd_link(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if getattr(a, "inputs", False):
        return cmd_link_inputs(cfg, store, a)
    if a.adopt or a.hold or a.pid is not None or a.hours is not None:
        raise Usage("--adopt, --hold, --pid and --hours go with --inputs")
    if store.role != "cache":
        raise StoreError(f"link runs on a cache (a host without a full vms/); {store.root} is a {store.role}")
    if a.all == bool(a.refs):
        raise Usage("link GUEST[@VID]... | --all")
    for e in os.scandir(cfg.vms) if cfg.vms.is_dir() else []:
        m = LINK_TMP_RE.fullmatch(e.name)
        if m and e.is_symlink():               # a dead link's temp link
            try:
                os.kill(int(m[2]), 0)
            except ProcessLookupError:
                with contextlib.suppress(FileNotFoundError):
                    os.unlink(e.path)
            except PermissionError:
                pass
    refs = link_guests(cfg, store) if a.all else a.refs
    if a.all and not refs:
        say(f"no link in {cfg.vms} points into {store.live}")
    rcs = []
    for ref in refs:
        try:
            vid = link_one(cfg, store, ref, a.offline, a.dry_run)
            print(f"{parse_ref(ref)[0]} {vid}")
            rcs.append(0)
        except StoreError as e:
            say(f"{ref}: {e}")
            rcs.append(e.rc)
    # The versions no link needs any more.  relink-caches' RELINK_PY sets VM_STORE_LINK_PRUNE=0
    # for its one link per guest and runs `gc --prune-only` once after them all.
    if refs and not a.dry_run and 0 in rcs and cfg.env.get("VM_STORE_LINK_PRUNE") != "0":
        auto_prune(cfg, store, "link")
    return next((c for c in (1, 4, 3, 2) if c in rcs), 0)


# --- Rebuild inputs: manifest kind "inputs" (docs/design/iso-store.md) -------------------
# One entry in.NAME per /bkoscratch/rebuild-inputs/NAME folder: its files as sha256-HEX.file
# objects (0400), a version "i" + 16 hex of its rel/sha/mode lines, latest always the newest
# publish.  Live dirs hold reflink copies under the files' own names and modes (leaf dirs 0555);
# link --inputs points rebuild-inputs/NAME at one; holds keep a version while a build runs.

def check_inputs_name(name: str) -> str:
    """NAME (in.FOLDER) or Usage; returns FOLDER."""
    if not name.startswith(INPUTS_PREFIX) or not GUEST_RE.fullmatch(name) or len(name) <= len(INPUTS_PREFIX):
        raise Usage(f"not an inputs entry name: {name!r} (in.NAME, NAME the rebuild-inputs folder)")
    folder = name[len(INPUTS_PREFIX):]
    if "/" in folder or folder in (".", ".."):
        raise Usage(f"not an inputs entry name: {name!r}")
    return folder


def vid_of_inputs(files: dict[str, tuple[str, str]]) -> str:
    """Section 1.3: "i" + 16 hex of the sorted REL<tab>SHA<tab>MODE lines."""
    return "i" + sha256_bytes("".join(f"{r}\t{h}\t{md}\n" for r, (h, md) in sorted(files.items())).encode())[:16]


def pid_runs(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def input_files(src: Path, include: list[str] = (), exclude: list[str] = ()) -> list[str]:
    """Section 1.4: the files of the inputs folder SRC to store (rel paths, sorted), with no
    SKIP_GLOBS and no size cap.  Skipped (and said): dotfiles, partial downloads, pids, logs,
    a file with X.part beside it, derived ISOs, study and scratch dirs (x, peek, extract,
    inspect, try[0-9]*, at the top).  Refused (StoreError, nothing taken): a live download (a running
    fetch.pid, any *.part.N), a symlink, a *.recovery file (guest state).  INCLUDE globs take
    a file the skip rules drop; EXCLUDE globs drop a file or dir (matched on rel and name).  The
    study and scratch dirs are skipped at the folder's top only; a top .vm-store.json always."""
    def match(rel: str, name: str, globs) -> bool:
        return any(fnmatch.fnmatch(rel, g) or fnmatch.fnmatch(name, g) for g in globs)

    out: list[str] = []
    links: list[str] = []
    refuse: list[str] = []
    hidden: dict[str, int] = {}

    def file_reason(name: str, siblings: set[str]) -> str | None:
        if name.startswith("."):
            return "a dotfile"
        if any(fnmatch.fnmatch(name, g) for g in INPUT_SKIP):
            return "a partial download, pid or log"
        if name + ".part" in siblings:
            return f"an unfinished download ({name}.part beside it)"
        if any(fnmatch.fnmatch(name, g) for g in INPUT_DERIVED):
            return "a derived ISO (its builder makes it again)"
        return None

    def walk(d: str, rel: str, skipped: str | None) -> None:
        try:
            ents = sorted(os.scandir(d), key=lambda e: e.name)
        except OSError as e:
            raise StoreError(f"{d}: can't read it ({e.strerror})")
        names = {e.name for e in ents}
        for e in ents:
            r = f"{rel}/{e.name}" if rel else e.name
            isdir = e.is_dir(follow_symlinks=False)
            if match(r, e.name, exclude):
                say(f"  skip {r}{'/' if isdir else ''} (--exclude)")
                continue
            if e.is_symlink():
                if skipped and not match(r, e.name, include):
                    hidden[skipped] = hidden.get(skipped, 0) + 1
                else:
                    links.append(f"{r} -> {os.readlink(e.path)}")
                continue
            if isdir:
                why = skipped
                # study and scratch dirs at the top only (slackware64/x is Slackware's X series)
                if why is None and (e.name.startswith(".") or not rel and any(fnmatch.fnmatch(e.name, g)
                                                                              for g in INPUT_SCRATCH_DIRS)):
                    why = r
                    kind = "a dot dir" if e.name.startswith(".") else "a study or scratch dir"
                    if not include:
                        say(f"  skip {r}/: {kind}")
                        continue
                    hidden[why] = 0
                    say(f"  skip {r}/: {kind} (but what --include names)")
                walk(e.path, r, why)
                continue
            try:
                st = e.stat(follow_symlinks=False)
            except OSError as x:
                raise StoreError(f"{e.path}: {x.strerror}")
            if not stat.S_ISREG(st.st_mode):
                say(f"  skip {r}: not a regular file")
                continue
            if r == ".vm-store.json":          # a live dir's record has that name: never an input
                say(f"  skip {r}: vm-store's record name")
                continue
            if e.name == "fetch.pid":
                try:
                    pid = int(Path(e.path).read_text().split()[0])
                except (OSError, ValueError, IndexError):
                    pid = 0
                if pid > 0 and pid_runs(pid):
                    refuse.append(f"{r}: a download runs (pid {pid})")
                    continue
            if PART_N_RE.fullmatch(e.name):
                refuse.append(f"{r}: a split download is under way")
                continue
            if e.name.endswith(".recovery") and not skipped:
                refuse.append(f"{r}: a guest's recovery key (guest state, iso-store.md 1.8): move it out first")
                continue
            reason = (f"in {skipped}/" if skipped else None) or file_reason(e.name, names)
            if reason and not match(r, e.name, include):
                if skipped:
                    hidden[skipped] = hidden.get(skipped, 0) + 1
                else:
                    say(f"  skip {r}: {reason}")
                continue
            out.append(r)

    if not src.is_dir():
        raise StoreError(f"no such inputs folder: {src}")
    walk(str(src), "", None)
    for d, n in sorted(hidden.items()):
        if n:
            say(f"  skip {n} file(s) under {d}/")
    for x in links:
        say(f"  symlink {x}")
    if links:
        raise StoreError(f"{src}: {len(links)} symlink(s) (first {links[0]}): an inputs entry takes regular files "
                         f"only; move them out (or --exclude them)")
    if refuse:
        for x in refuse:
            say(f"  refused: {x}")
        raise StoreError(f"{src}: {refuse[0]}" + (f" (and {len(refuse) - 1} more)" if len(refuse) > 1 else "")
                         + "; nothing taken")
    return sorted(out)


def install_staged(store: Store, staged: list[tuple[Path, str]]) -> None:
    """STAGED's (tmp, object) into objects/ (fsync first, 0400 or 0444, by rename; a dup dropped)."""
    for tmp, name in staged:
        dst = store.obj(name)
        if dst.exists():
            with contextlib.suppress(FileNotFoundError):
                tmp.unlink()
            continue
        fsync_file(tmp)
        os.chmod(tmp, 0o444 if name.endswith(".qcow2") else 0o400)
        os.rename(tmp, dst)
    fsync_dir(store.objects)


def publish_inputs(cfg: Config, store: Store, name: str, src: Path, a) -> int:
    """Section 2: publish --from DIR --inputs in.NAME, on the mirror: DIR's files (input_files)
    as .file objects, reflinked into .incoming where the file system can (a reflink counts as no
    new room, anything else its size), under a lock of this entry's own (not vm-update's fleet
    lock: it reads no guest folder).  latest always moves to it."""
    check_inputs_name(name)
    if store.latest(name) and latest_kind(store, name) != INPUTS:
        raise StoreError(f"{name}'s latest is a {latest_kind(store, name)}, not a {INPUTS}: a name stays one kind")
    include, exclude = list(getattr(a, "include", None) or []), list(getattr(a, "exclude", None) or [])
    gd = store.guests / name
    gd.mkdir(parents=True, exist_ok=True)
    tmps: list[Path] = []
    try:
        with flocked(gd / ".publish.lock", block=False, busy=f"{name}: another publish of it is running"):
            rels = input_files(src, include, exclude)
            if not rels:
                raise StoreError(f"{src}: no input files to store")
            info: dict[str, dict] = {}
            for rel in rels:
                p = src / rel
                before = stat_key(p)
                h = sha256_file(p)
                st = os.stat(p)
                if stat_key(p) != before:
                    raise StoreError(f"{name}: {rel} changed while it was hashed; nothing published")
                info[rel] = {"sha": h, "mode": f"{st.st_mode & 0o7777:04o}", "size": st.st_size, "key": before}
            vid = vid_of_inputs({r: (f["sha"], f["mode"]) for r, f in info.items()})
            total = sum(f["size"] for f in info.values())
            published = (store.vdir(name) / f"{vid}.json.sha256").exists()
            if published and not store.is_pruned(name, vid):
                if a.dry_run:
                    say(f"{name}: {vid} already published")
                    return 0
                with flocked(store.root / ".publish.lock"):
                    say(f"{name}: {vid} already published; {relatest(store, name, vid, True)}")
                print(f"{name} {vid}")
                return 0
            todo: dict[str, str] = {}          # sha -> the first rel that has it, whose object is missing
            for rel, f in info.items():
                if not store.obj(f"sha256-{f['sha']}.file").exists():
                    todo.setdefault(f["sha"], rel)
            free_of = {sha: reflink_ok(src / rel, store.incoming) for sha, rel in todo.items()}
            need = sum(info[rel]["size"] for sha, rel in todo.items() if not free_of[sha])
            publish_room(store, name, need, reflinked=bool(todo) and need == 0)
            if a.dry_run:
                say(f"{name}: would publish {len(rels)} file(s), {gib(total)} ({len(todo)} new object(s), "
                    f"{gib(need)} new room) as {vid}")
                return 0
            staged: list[tuple[Path, str]] = []
            how: set[str] = set()
            for h, rel in todo.items():
                p, tmp = src / rel, store.incoming / f"tmp.{secrets.token_hex(8)}"
                tmps.append(tmp)
                if free_of[h]:
                    try:
                        how.add(copy_file(p, tmp, "reflink"))
                    except ReflinkFailed as e:
                        say(f"{name}: {e}; copying it instead")
                        publish_room(store, name, info[rel]["size"])
                        how.add(copy_file(p, tmp, "plain"))
                else:
                    how.add(copy_file(p, tmp, cfg.copy))
                if stat_key(p) != info[rel]["key"] or sha256_file(tmp) != h:
                    raise StoreError(f"{name}: {rel} changed during the copy; nothing published")
                staged.append((tmp, f"sha256-{h}.file"))
            if published:                       # pruned here: these bytes bring its objects back
                with flocked(store.root / ".publish.lock"):
                    install_staged(store, staged)
                    tmps.clear()
                    got = store.manifest(name, vid)
                    objs = manifest_objects(got[0]) if got else []
                    if not got or not all(store.obj(o).is_file() for o in objs):
                        raise StoreError(f"{name}: {vid} was pruned here, and an object of it went again meanwhile "
                                         f"(a prune): publish it again")
                    for o in objs:                 # used now: VM_STORE_INPUTS_HOT keeps it from the next prune
                        store.stamp(o)
                    with contextlib.suppress(FileNotFoundError):
                        store.pruned_marker(name, vid).unlink()
                    say(f"{name}: {vid} was pruned here; whole again; {relatest(store, name, vid, True)}")
                print(f"{name} {vid}")
                return 0
            m = {"schema": SCHEMA, "guest": name, "version": vid, "kind": INPUTS, "generation": None,
                 "updates": None, "parent": None, "published": utc_now(),
                 "publisher": {"host": here(), "from": str(src.resolve()), "testvm_commit": testvm_commit(),
                               "tool": TOOL, "copy": "reflink" if how == {"reflink"} else "plain" if how else "none"},
                 "note": a.note or "", "disks": [],
                 "files": {rel: {"object": f"sha256-{f['sha']}.file", "mode": f["mode"], "size": f["size"]}
                           for rel, f in sorted(info.items())},
                 "filter": {"include": include, "exclude": exclude}}
            done, what = commit_version(store, name, vid, m, staged, True, whole=True)
            tmps.clear()
            say(f"{name}: {vid} {'published (' + str(len(rels)) + ' files, ' + gib(total) + '); ' + what if done else what}")
            print(f"{name} {vid}")
            return 0
    finally:
        for p in tmps:
            with contextlib.suppress(FileNotFoundError):
                p.unlink()


def inputs_objects(store: Store) -> set[str]:
    """The objects every inputs manifest here names."""
    return {o for _, _, m, _ in store.manifests() if manifest_kind(m) == INPUTS for o in manifest_objects(m)}


def inputs_resident(store: Store) -> int:
    """What the objects of the inputs versions not pruned here hold on disk (each once)."""
    objs = {o for g, v, m, _ in store.manifests() if manifest_kind(m) == INPUTS and not store.is_pruned(g, v)
            for o in manifest_objects(m)}
    return sum(allocated(store.obj(o)) for o in objs if store.obj(o).is_file())


def keep_hot_names(cfg: Config) -> list[str]:
    """testvm/store/inputs-keep-hot: entry names (or globs) the mirror never prunes, # comments."""
    try:
        text = cfg.keep_hot_file.read_text()
    except FileNotFoundError:
        return []
    return [w for line in text.splitlines() for w in line.split("#", 1)[0].split()]


def keep_hot(name: str, names: list[str]) -> bool:
    return any(fnmatch.fnmatch(name, g) for g in names)


def rm_tree(p: Path | str) -> None:
    """shutil.rmtree, after giving every real dir under P u+rwx (an inputs leaf is 0555)."""
    p = str(p)
    with contextlib.suppress(OSError):
        if not os.path.islink(p):
            os.chmod(p, 0o755)
    for dp, dns, _ in os.walk(p):
        for d in dns:
            q = os.path.join(dp, d)
            with contextlib.suppress(OSError):
                if not os.path.islink(q):
                    os.chmod(q, 0o755)
    shutil.rmtree(p, ignore_errors=True)


def inputs_link(cfg: Config, name: str) -> Path:
    return cfg.inputs_dir / check_inputs_name(name)


def drop_inputs_link(cfg: Config, store: Store, name: str, vid: str) -> None:
    """The inputs dir's link for NAME, when it names NAME@VID here: gone with that version."""
    try:
        p = inputs_link(cfg, name)
    except Usage:
        return
    if p.is_symlink() and link_into(store, p) == (name, vid):
        with contextlib.suppress(FileNotFoundError):
            p.unlink()
        say(f"gc: removed the link {p} ({name}@{vid} is no longer here)")


def input_room(cfg: Config, store: Store, size: int, protect: set[str]) -> None:
    """A full live copy (VM_STORE_INPUTS_COPY=full) of SIZE bytes: a cache's need_room, the
    mirror's floor."""
    if store.role == "cache":
        need_room(cfg, store, size, protect)
    elif store.free() - size < store.floor:
        raise NoRoom(f"a full copy of {gib(size)} would leave {gib(store.free() - size)} free on {store.root}, "
                     f"below the floor of {gib(store.floor)}")


def place_input(cfg: Config, store: Store, obj: Path, dst: Path, f: dict, protect: set[str]) -> str:
    """Section 1.5: DST, a reflink copy of OBJ (never a full copy, unless VM_STORE_INPUTS_COPY=full,
    whose size goes through the room check first), with the manifest's mode."""
    if cfg.inputs_copy == "full":
        input_room(cfg, store, f.get("size") or os.path.getsize(obj), protect)
        how = copy_file(obj, dst, "plain")
    else:
        try:
            how = copy_file(obj, dst, "reflink")
        except ReflinkFailed as e:
            raise StoreError(f"{e}: the file system refused the clone (VM_STORE_INPUTS_COPY=full makes full copies)")
    os.chmod(dst, int(f["mode"], 8))
    return how


def inputs_record(leaf: Path) -> dict:
    try:
        return json.loads((leaf / ".vm-store.json").read_text()).get("files") or {}
    except (OSError, ValueError, AttributeError):
        return {}


def inputs_changed(leaf: Path, m: dict) -> list[str]:
    """The live copies in LEAF whose size or mtime differ from what materialize recorded (or gone)."""
    rec = inputs_record(leaf)
    out = []
    for rel in sorted(m.get("files", {})):
        r = rec.get(rel) or {}
        try:
            st = os.lstat(leaf / rel)
        except OSError:
            out.append(rel)
            continue
        if not stat.S_ISREG(st.st_mode) or st.st_size != r.get("size") or st.st_mtime_ns != r.get("mtime_ns"):
            out.append(rel)
    return out


def write_inputs_marker(leaf: Path, guest: str, vid: str, sha: str, rec: dict) -> None:
    (leaf / ".vm-store.json").write_text(json.dumps(
        {"guest": guest, "version": vid, "manifest_sha256": sha, "kind": INPUTS, "materialized": utc_now(),
         "files": rec}, indent=1, sort_keys=True) + "\n")
    fsync_file(leaf / ".vm-store.json")


def seal(leaf: Path, mode: int = 0o555) -> None:
    """LEAF and every dir under it to MODE (0555: a builder can't add files to a live inputs dir)."""
    for dp, dns, _ in os.walk(leaf, topdown=False):
        for d in dns:
            q = os.path.join(dp, d)
            if not os.path.islink(q):
                os.chmod(q, mode)
    os.chmod(leaf, mode)


def materialize_inputs(cfg: Config, store: Store, guest: str, vid: str, m: dict, sha: str) -> Path:
    """Section 1.5, under lock: live/in.NAME/VID/in.NAME/REL, each a reflink copy of its object
    with the manifest's mode; .vm-store.json records each file's size and mtime; no image-state;
    the leaf and its subdirs 0555.  Made in a tmp dir and renamed."""
    live = store.live / guest / vid
    leaf = live / guest
    if live.exists():
        if marker_ok(leaf, sha):
            return leaf
        raise StoreError(f"store inconsistency: {live} isn't of manifest {sha[:12]}; it may be in use, "
                         f"so it is never rebuilt over")
    tmp = store.live / guest / f".{vid}.tmp.{os.getpid()}"
    if tmp.exists():
        rm_tree(tmp)
    (tmp / guest).mkdir(parents=True)
    (tmp / "objects").symlink_to("../../../objects")
    protect = set(manifest_objects(m))
    rec = {}
    for rel, f in sorted(m.get("files", {}).items()):
        p = tmp / guest / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        place_input(cfg, store, store.obj(f["object"]), p, f, protect)
        fsync_file(p)
        st = os.stat(p)
        rec[rel] = {"size": st.st_size, "mtime_ns": st.st_mtime_ns}
    write_inputs_marker(tmp / guest, guest, vid, sha, rec)
    for dp, _dns, _fns in os.walk(tmp, topdown=False):
        fsync_dir(dp)
    seal(tmp / guest)
    os.rename(tmp, live)
    fsync_dir(live.parent)
    return leaf


def rebuild_inputs(cfg: Config, store: Store, leaf: Path, m: dict, rels: list[str]) -> None:
    """Under lock: RELS' live copies in LEAF made again from the objects, the record following."""
    mk = json.loads((leaf / ".vm-store.json").read_text())
    rec = mk.get("files") or {}
    protect = set(manifest_objects(m))
    seal(leaf, 0o755)
    try:
        for rel in rels:
            f = m["files"][rel]
            p = leaf / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            if os.path.lexists(p):
                if os.path.isdir(p) and not os.path.islink(p):
                    rm_tree(p)
                else:
                    p.unlink()
            place_input(cfg, store, store.obj(f["object"]), p, f, protect)
            fsync_file(p)
            st = os.stat(p)
            rec[rel] = {"size": st.st_size, "mtime_ns": st.st_mtime_ns}
        write_inputs_marker(leaf, mk.get("guest"), mk.get("version"), mk.get("manifest_sha256"), rec)
    finally:
        seal(leaf)


def bigfoot_source(cfg: Config) -> Source:
    """Bigfoot as the mirror's source for a pruned inputs version (section 3.2): the pool gate,
    xfer.lock, the bwlimit and the rsync timeout, without --compress."""
    s = Source("bigfoot", f"{cfg.bf_host}:{cfg.bf_root}" if cfg.bf_host else cfg.bf_root, cfg)
    s.compress = False
    return s


def inputs_room(cfg: Config, store: Store, need: int, protect: set[tuple[str, str]]) -> None:
    """Before the mirror fetches NEED bytes of inputs back from Bigfoot: other prunable inputs go
    down to inputs_cap less NEED (VM_STORE_INPUTS_PRUNE=1), then the floor.  NoRoom when held and
    keep-hot ones leave no room; nothing is fetched then."""
    if store.inputs_prune and store.inputs_cap is not None:
        if inputs_resident(store) + need > store.inputs_cap:
            prune(cfg, store, need=need, protect=protect)
        res = inputs_resident(store)
        if res + need > store.inputs_cap:
            raise NoRoom(f"{gib(need)} of inputs to fetch back, {gib(res)} resident against inputs_cap "
                         f"{gib(store.inputs_cap)}: the held, keep-hot and unpushed ones leave no room")
    free = store.free()
    if free - need < store.floor:
        raise NoRoom(f"{gib(need)} to fetch back would leave {gib(free - need)} free on {store.root}, "
                     f"below the floor of {gib(store.floor)}")


# --- holds (section 1.7) -------------------------------------------------------------

def pid_start(pid: int) -> str | None:
    """PID's start time (field 22 of /proc/PID/stat), against pid reuse; None without it."""
    try:
        data = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return None
    try:
        return data[data.rindex(")") + 2:].split()[19]
    except (ValueError, IndexError):
        return None


def hold_alive(rec: dict, now: float | None = None) -> bool:
    """A hold with a pid lives while that pid runs on its host (start time checked where /proc
    has it); its expiry caps it only when that can't be checked (another host, no /proc).  A
    hold without a pid lives until its expiry."""
    now = time.time() if now is None else now
    try:
        expires = float(rec.get("expires") or 0)
    except (TypeError, ValueError):
        expires = 0.0
    pid = rec.get("pid")
    if not isinstance(pid, int) or pid <= 0:
        return now < expires
    if rec.get("host") != here():
        return now < expires
    if os.path.isdir("/proc/self"):
        st = pid_start(pid)
        if st is None:
            return False
        return rec.get("pid_start") in (None, st)
    return pid_runs(pid) and now < expires


def live_holds(store: Store, clean: bool = False) -> dict[tuple[str, str], list[str]]:
    """{(NAME, VID): [TOKEN...]} of the live holds here; CLEAN: dead hold files go."""
    out: dict[tuple[str, str], list[str]] = {}
    hd = store.root / "holds"
    if not hd.is_dir():
        return out
    for nd in sorted(hd.iterdir()):
        if not nd.is_dir():
            continue
        for f in sorted(nd.iterdir()):
            if f.name.startswith("."):
                continue
            try:
                rec = json.loads(f.read_text())
                alive = hold_alive(rec)
                key = (str(rec.get("name") or nd.name), str(rec.get("version")))
            except (OSError, ValueError, AttributeError):
                # unreadable: kept as live for HOLD_PID_HOURS after it was written
                try:
                    alive = time.time() - f.stat().st_mtime < HOLD_PID_HOURS * 3600
                except OSError:
                    continue
                key = (nd.name, "?")
            if alive:
                out.setdefault(key, []).append(f.name)
            elif clean:
                with contextlib.suppress(FileNotFoundError):
                    f.unlink()
    return out


def take_hold(store: Store, name: str, vid: str, token: str, pid: int | None = None,
              hours: float | None = None) -> Path:
    """holds/NAME/TOKEN: NAME@VID kept whole here while PID runs (else for HOURS)."""
    check_inputs_name(name)
    if not TOKEN_RE.fullmatch(token or ""):
        raise Usage(f"not a hold token: {token!r} ([A-Za-z0-9][A-Za-z0-9._+-]*)")
    if not VID_RE.fullmatch(vid or ""):
        raise Usage(f"not a version id: {vid!r}")
    if pid is not None and (pid <= 0 or not pid_runs(pid)):
        raise StoreError(f"hold {token}: pid {pid} doesn't run here")
    if hours is not None and hours <= 0:
        raise Usage("--hours is a number of hours (> 0)")
    hours = hours if hours is not None else (HOLD_PID_HOURS if pid else HOLD_HOURS)
    rec = {"name": name, "version": vid, "token": token, "host": here(), "pid": pid,
           "pid_start": pid_start(pid) if pid else None, "made": utc_now(), "expires": time.time() + hours * 3600}
    d = store.root / "holds" / name
    d.mkdir(parents=True, exist_ok=True)
    p = d / token
    write_atomic(p, json.dumps(rec, indent=1, sort_keys=True) + "\n")
    return p


def release_holds(store: Store, token: str, name: str | None = None) -> list[str]:
    """TOKEN's holds here (on NAME only, if given) gone; the NAMEs they held."""
    if not TOKEN_RE.fullmatch(token or ""):
        raise Usage(f"not a hold token: {token!r}")
    out = []
    hd = store.root / "holds"
    for nd in sorted(hd.iterdir()) if hd.is_dir() else []:
        if name and nd.name != name:
            continue
        p = nd / token
        if p.is_file():
            with contextlib.suppress(FileNotFoundError):
                p.unlink()
            out.append(nd.name)
    return out


def held_or_linked(cfg: Config, store: Store, name: str) -> str | None:
    """NAME's version here for a hold without @VID: what its inputs link names, else latest."""
    p = inputs_link(cfg, name)
    if p.is_symlink():
        cur = link_into(store, p)
        if cur and cur[0] == name:
            return cur[1]
    return latest_vid(store, name)


def cmd_hold(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if store.role == "master":
        raise StoreError("hold doesn't run on the master (Bigfoot)")
    name, vid = parse_ref(a.ref)
    check_inputs_name(name)
    vid = vid or held_or_linked(cfg, store, name)
    if not vid:
        raise NoEntry(f"{name}: no version here to hold (name one: {name}@VID)")
    p = take_hold(store, name, vid, a.token, a.pid, a.hours)
    say(f"{name}@{vid}: held by {a.token}" + (f" while pid {a.pid} runs" if a.pid else "")
        + f" ({p})")
    print(f"{name} {vid} {a.token}")
    return 0


def cmd_release(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    names = release_holds(store, a.token, a.name)
    say(f"{a.token}: released {' '.join(names)}" if names else f"{a.token}: no hold of it here")
    for n in names:
        print(f"{n} {a.token}")
    return 0


# --- link --inputs (section 1.6) ---------------------------------------------------------

def adopt_objects(cfg: Config, store: Store, name: str, vid: str, p: Path, m: dict) -> None:
    """--adopt: the real folder P must be NAME@VID's files exactly (by the manifest's filter: every
    file it takes equal in size and sha256 to an entry file, every entry file there); then each
    missing object is reflinked in from it (on a cache under need_room).  Nothing is fetched."""
    flt = m.get("filter") or {}
    rels = input_files(p, flt.get("include") or [], flt.get("exclude") or [])
    want = m.get("files", {})
    diff = [f"{r}: here, not in {name}@{vid}" for r in sorted(set(rels) - set(want))]
    diff += [f"{r}: in {name}@{vid}, not here" for r in sorted(set(want) - set(rels))]
    shas: dict[str, str] = {}
    for r in sorted(set(rels) & set(want)):
        size = os.path.getsize(p / r)
        if size != want[r]["size"]:
            diff.append(f"{r}: {size} bytes here, {want[r]['size']} in {name}@{vid}")
            continue
        h = sha256_file(p / r)
        if h != sha_of(want[r]["object"]):
            diff.append(f"{r}: other bytes than {name}@{vid}'s ({h[:12]}, the entry has {sha_of(want[r]['object'])[:12]})")
            continue
        shas[r] = h
    if diff:
        for d in diff:
            say(f"  {d}")
        raise StoreError(f"{p} is not {name}@{vid} ({len(diff)} difference(s), first {diff[0]}): "
                         f"nothing changed (publish its files as a new version first)")
    objs = manifest_objects(m)
    tmps: list[Path] = []
    try:
        with store.lock():
            staged: list[tuple[Path, str]] = []
            for r, f in sorted(want.items()):
                o = f["object"]
                if store.obj(o).is_file() or o in {n for _, n in staged}:
                    continue
                if store.role == "cache":
                    need_room(cfg, store, f["size"], protect=set(objs))
                tmp = store.incoming / f"tmp.{secrets.token_hex(8)}"
                tmps.append(tmp)
                if reflink_ok(p / r, store.incoming):
                    copy_file(p / r, tmp, "reflink")
                else:
                    if store.role != "cache":
                        publish_room(store, name, f["size"])
                    say(f"{name}: {r} doesn't reflink into {store.incoming}: a full copy ({gib(f['size'])})")
                    copy_file(p / r, tmp, cfg.copy)
                if sha256_file(tmp) != shas[r]:
                    raise StoreError(f"{p / r} changed while it was adopted; nothing changed")
                staged.append((tmp, o))
            install_staged(store, staged)
            tmps.clear()
            if store.is_pruned(name, vid) and all(store.obj(o).is_file() for o in objs):
                store.pruned_marker(name, vid).unlink()
                say(f"{name}@{vid}: whole here again (from {p}); no longer pruned")
            say(f"{name}@{vid}: {p} matches it; {len(staged)} object(s) taken from it, nothing fetched")
    finally:
        for t in tmps:
            with contextlib.suppress(FileNotFoundError):
                t.unlink()


def attic_check(cfg: Config, folder: str) -> None:
    """--adopt, before anything is taken: a folder renames from the inputs dir into the attic
    (a bind mount, as cinqcent's rebuild-inputs, refuses a rename out of it even on one file
    system), tried with an empty dir of its own.  StoreError naming VM_STORE_INPUTS_ATTIC if not."""
    cfg.inputs_attic.mkdir(parents=True, exist_ok=True)
    probe = cfg.inputs_dir / f".{folder}.attic-probe.{os.getpid()}"
    there = cfg.inputs_attic / probe.name
    with contextlib.suppress(OSError):
        probe.rmdir()
    probe.mkdir()
    try:
        os.rename(probe, there)
    except OSError as e:
        raise StoreError(f"a folder can't move from {cfg.inputs_dir} to {cfg.inputs_attic} ({e.strerror}): "
                         f"VM_STORE_INPUTS_ATTIC must be on the inputs dir's own mount; nothing adopted")
    finally:
        with contextlib.suppress(OSError):
            probe.rmdir()
        with contextlib.suppress(OSError):
            there.rmdir()


def attic_dest(cfg: Config, folder: str) -> Path:
    cfg.inputs_attic.mkdir(parents=True, exist_ok=True)
    dst = cfg.inputs_attic / folder
    if os.path.lexists(dst):
        dst = cfg.inputs_attic / f"{folder}.{datetime.datetime.now().strftime('%Y%m%dT%H%M%S')}.{os.getpid()}"
    return dst


def link_inputs(cfg: Config, store: Store, ref: str, a) -> str:
    """rebuild-inputs/NAME -> ROOT/live/in.NAME/VID/in.NAME (ensure first; on a cache or the
    mirror), by one rename.  A real folder there is unpublished inputs: refused, or with
    --adopt taken when it matches.  A link held at its version stays there.  Returns the VID."""
    name, want = parse_ref(ref)
    folder = check_inputs_name(name)
    p = cfg.inputs_dir / folder
    offline = a.offline

    def current() -> tuple[str, str | None] | None:
        if p.is_symlink():
            cur = link_into(store, p)
            if cur is None or cur[0] != name:
                raise StoreError(f"{p} links to {os.readlink(p)}, not into {store.live}/{name}: "
                                 f"link --inputs replaces only its own kind of link (remove it by hand)")
            return cur
        if os.path.lexists(p):
            if not p.is_dir():
                raise StoreError(f"{p} is neither a folder nor a link: left alone")
            return ("dir", None)
        return None
    cur = current()
    real = cur is not None and cur[0] == "dir"
    if real and not a.adopt:
        raise StoreError(f"{p} is a real folder (unpublished inputs): `vm-store link --inputs --adopt {name}` "
                         f"takes it when it matches the entry; it is never replaced")
    if a.adopt and not real:
        say(f"{name}: --adopt: {p} is no real folder; linking as usual")
    srcs = [] if offline or store.role == "mirror" else [
        s for s in cfg.sources if not (s.host is None and os.path.realpath(s.path) == os.path.realpath(store.root))]
    line = None
    if want:
        vid = want
    else:
        vid, _sha, line = resolve_latest(store, name, srcs, offline)
    if cur and not real and cur[1] != vid:
        held = live_holds(store).get((name, cur[1]))
        if held:
            say(f"{name}: {p} stays at {cur[1]}, held by {', '.join(held)} (not moved to {vid})")
            vid, line = cur[1], None
    m, msha = resolve_manifest(store, name, vid, None, srcs)
    if manifest_kind(m) != INPUTS:
        raise StoreError(f"{name}@{vid} is {kind_label(manifest_kind(m))}, not rebuild inputs")
    if a.dry_run:
        if cur and not real and cur[1] == vid and os.path.isdir(p):
            say(f"{name}: already links to {vid}")
        else:
            say(f"{name}: would {'adopt ' + str(p) + ' and ' if real else ''}link it to {vid}"
                + (f" (now {cur[1]})" if cur and not real else ""))
        return vid
    made = None
    if a.hold:
        had = (store.root / "holds" / name / a.hold).exists()
        made = take_hold(store, name, vid, a.hold, a.pid, a.hours)
        made = None if had else made
    try:
        if real:
            attic_check(cfg, folder)
            adopt_objects(cfg, store, name, vid, p, m)
        r = ensure(cfg, store, f"{name}@{vid}", offline, skip_token=a.hold)
        if line is not None:
            lp = store.guests / name / "latest"
            if not lp.exists() or lp.read_bytes() != line:
                write_atomic(lp, line)
        leaf = Path(r["dir"])
        if cur and not real and cur[1] == vid and os.path.isdir(p):
            say(f"{name}: {p} already links to {vid}")
            return vid
        cfg.inputs_dir.mkdir(parents=True, exist_ok=True)
        with store.lock():                     # gc waits: it sees the old link or the new one
            now = current()
            if (now is not None and now[0] == "dir") != real:
                raise StoreError(f"{p} changed meanwhile; left as it is, run link --inputs again")
            if not marker_ok(leaf, msha):
                raise StoreError(f"{leaf} is not a whole {name}@{vid} any more; run link --inputs again")
            tmp = cfg.inputs_dir / f".{folder}.vm-store-link.{os.getpid()}"     # LINK_TMP_RE
            with contextlib.suppress(FileNotFoundError):
                tmp.unlink()
            tmp.symlink_to(leaf)
            moved = None
            try:
                if real:
                    moved = attic_dest(cfg, folder)
                    try:
                        os.rename(p, moved)
                    except OSError as e:
                        raise StoreError(f"{p} can't move to {moved} ({e.strerror}): VM_STORE_INPUTS_ATTIC must be "
                                         f"on the inputs dir's own mount; left as it was")
                os.rename(tmp, p)              # rebuild-inputs/NAME: the old link or the new one, never absent
            except BaseException:
                with contextlib.suppress(FileNotFoundError):
                    tmp.unlink()
                if moved is not None and os.path.isdir(moved) and not os.path.lexists(p):
                    os.rename(moved, p)
                raise
            fsync_dir(cfg.inputs_dir)
        say(f"{name}: {p} -> {leaf}" + (f" (the folder moved to {moved})" if real else
                                        f" (was {cur[1]})" if cur else " (new)"))
        return vid
    except BaseException:
        if made is not None:
            with contextlib.suppress(FileNotFoundError):
                made.unlink()
        raise


def cmd_link_inputs(cfg: Config, store: Store, a) -> int:
    if store.role not in ("cache", "mirror"):
        raise StoreError(f"link --inputs runs on a cache or the mirror; {store.root} is a {store.role}")
    if a.all or not a.refs:
        raise Usage("link --inputs in.NAME[@VID]... (no --all)")
    if (a.pid is not None or a.hours is not None) and not a.hold:
        raise Usage("--pid and --hours go with --hold TOKEN")
    if cfg.inputs_dir.is_dir():
        for e in os.scandir(cfg.inputs_dir):
            mt = LINK_TMP_RE.fullmatch(e.name)
            if mt and e.is_symlink() and not pid_runs(int(mt[2])):
                with contextlib.suppress(FileNotFoundError):
                    os.unlink(e.path)
    rcs = []
    for ref in a.refs:
        try:
            vid = link_inputs(cfg, store, ref, a)
            print(f"{parse_ref(ref)[0]} {vid}")
            rcs.append(0)
        except StoreError as e:
            say(f"{ref}: {e}")
            rcs.append(e.rc)
    if store.role == "cache" and not a.dry_run and 0 in rcs and cfg.env.get("VM_STORE_LINK_PRUNE") != "0":
        auto_prune(cfg, store, "link")
    return next((c for c in (1, 6, 4, 3, 2) if c in rcs), 0)


# --- export (iso-store.md section 6) ---------------------------------------------------

def cmd_export(cfg: Config, a) -> int:
    """export in.NAME[@VID] DIR: a real folder of the entry's files (reflink copies of the
    objects where the file system can, with their modes), made beside DIR and renamed."""
    store = Store(cfg.root, cfg)
    if store.role == "master":
        raise StoreError("export doesn't run on the master (Bigfoot)")
    name, _ = parse_ref(a.ref)
    check_inputs_name(name)
    dest = Path(a.dir)
    if os.path.lexists(dest) and not (dest.is_dir() and not dest.is_symlink() and not any(dest.iterdir())):
        raise StoreError(f"{dest} exists: export makes a new folder")
    dest.parent.mkdir(parents=True, exist_ok=True)
    token = f"export-{os.getpid()}"
    r = ensure(cfg, store, a.ref, a.offline)
    m = store.manifest(name, r["version"])[0]
    if manifest_kind(m) != INPUTS:
        raise StoreError(f"{name} is {kind_label(manifest_kind(m))}: export makes a folder of rebuild inputs")
    take_hold(store, name, r["version"], token, os.getpid())
    tmp = dest.parent / f".{dest.name}.export.{os.getpid()}"
    try:
        files = m.get("files", {})
        need = sum(f["size"] for f in files.values()
                   if not reflink_ok(store.obj(f["object"]), dest.parent))
        same = os.stat(dest.parent).st_dev == os.stat(store.root).st_dev
        free = free_bytes(dest.parent)
        if free - need < (store.floor if same else 0):
            raise NoRoom(f"export of {name}@{r['version']}: {gib(need)} to copy, {gib(free)} free at {dest.parent}")
        if tmp.exists():
            rm_tree(tmp)
        tmp.mkdir()
        for rel, f in sorted(files.items()):
            p = tmp / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            copy_file(store.obj(f["object"]), p, "auto" if cfg.copy == "auto" else "plain")
            os.chmod(p, int(f["mode"], 8))
        if dest.is_dir():
            dest.rmdir()
        os.rename(tmp, dest)
    finally:
        if tmp.exists():
            rm_tree(tmp)
        release_holds(store, token, name)
    say(f"{name}@{r['version']}: {len(m.get('files', {}))} file(s) exported to {dest}")
    print(dest)
    return 0


# --- status --inputs (section 3.3: OS sessions' real dirs and *-wt media) ------------------

# One host's look: each entry of ARGS inputs_dir (a link into ARGS live, another link, a real
# dir with its files and bytes) and each ARGS wt_glob dir with install media (MEDIA globs,
# guest folders "vms" and dot dirs not walked).
INPUTS_SCAN_PY = r"""
import fnmatch, glob, os, sys
out = {"host": os.uname().nodename.split(".")[0], "inputs_dir": ARGS["inputs_dir"], "entries": {}, "wt": {}}
d = ARGS["inputs_dir"]
live = os.path.realpath(ARGS["live"]) if ARGS.get("live") else None
def tree(p):
    n = b = 0
    for dp, dns, fns in os.walk(p):
        for f in fns:
            try:
                st = os.lstat(os.path.join(dp, f))
            except OSError:
                continue
            n += 1
            b += st.st_size
    return n, b
try:
    names = sorted(os.listdir(d))
except OSError as e:
    names = []
    out["error"] = str(e)
for n in names:
    if n.startswith("."):
        continue
    p = os.path.join(d, n)
    if os.path.islink(p):
        real = os.path.realpath(p)
        e = {"kind": "link", "target": os.readlink(p), "exists": os.path.isdir(p), "version": None}
        if live and (real + "/").startswith(live + "/"):
            seg = os.path.relpath(real, live).split(os.sep)
            e["version"] = seg[1] if len(seg) > 1 else None
            e["entry"] = seg[0]
        else:
            e["kind"] = "foreign"
        if not e["exists"]:
            e["kind"] = "dangling" if e["kind"] == "link" else e["kind"]
    elif os.path.isdir(p):
        files, size = tree(p)
        e = {"kind": "dir", "files": files, "bytes": size}
    else:
        e = {"kind": "other"}
    out["entries"][n] = e
for w in sorted(glob.glob(ARGS["wt_glob"])) if ARGS.get("wt_glob") else []:
    if not os.path.isdir(w) or os.path.islink(w):
        continue
    media = []
    for dp, dns, fns in os.walk(w):
        dns[:] = [x for x in dns if x != "vms" and not x.startswith(".")]
        for f in fns:
            if any(fnmatch.fnmatch(f, g) for g in ARGS["media"]):
                q = os.path.join(dp, f)
                try:
                    st = os.lstat(q)
                except OSError:
                    continue
                if not os.path.islink(q):
                    media.append([os.path.relpath(q, w), st.st_size])
    if media:
        out["wt"][w] = {"media": media, "bytes": sum(m[1] for m in media)}
_j.dump(out, sys.stdout)
"""


def inputs_summary(cfg: Config, store: Store) -> dict:
    """This root's inputs entries: per name its latest, resident versions, bytes, holds, last use."""
    holds = live_holds(store)
    hot = keep_hot_names(cfg)
    out = {}
    for g, v, m, _ in store.manifests():
        if manifest_kind(m) != INPUTS:
            continue
        objs = manifest_objects(m)
        e = out.setdefault(g, {"latest": latest_vid(store, g), "versions": {}, "keep_hot": keep_hot(g, hot)})
        e["versions"][v] = {"resident": all(store.obj(o).is_file() for o in objs),
                            "pruned": store.is_pruned(g, v), "bytes": sum(f["size"] for f in m["files"].values()),
                            "files": len(m["files"]), "held": holds.get((g, v), []),
                            "used": max((store.stamp_time(o) for o in objs), default=0.0) or None}
    return out


def cmd_status_inputs(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    args = {"inputs_dir": str(cfg.inputs_dir), "live": str(store.live), "wt_glob": cfg.wt_glob, "media": MEDIA_GLOBS}
    st = {"root": str(store.root), "role": store.role, "inputs": inputs_summary(cfg, store),
          "resident": inputs_resident(store), "inputs_cap": store.inputs_cap, "inputs_prune": store.inputs_prune,
          "inputs_hot": store.inputs_hot, "hosts": {}}
    hosts = cache_hosts(cfg) if store.role == "mirror" else []
    looks: dict[str, dict] = {}

    def one(name: str, ssh: str | None) -> None:
        a2 = dict(args, live=f"{DEFAULT_CACHE}/live" if ssh else args["live"])
        try:
            looks[name] = {"state": "ok", **remote_py(ssh, INPUTS_SCAN_PY, a2)}
        except Unreachable as e:
            looks[name] = {"state": "down", "reason": str(e)}
        except (StoreError, ValueError) as e:
            looks[name] = {"state": "error", "reason": str(e)}
    threads = [threading.Thread(target=one, args=(n, s), daemon=True) for n, s in hosts]
    for t in threads:
        t.start()
    one(here(), None)
    for t in threads:
        t.join()
    st["hosts"] = looks
    if a.json:
        print(json.dumps(st, indent=1))
        return 0
    cap = gib(store.inputs_cap) if store.inputs_cap is not None else "none"
    print(f"{store.root}: {len(st['inputs'])} inputs entr{'y' if len(st['inputs']) == 1 else 'ies'}, "
          f"{gib(st['resident'])} resident of inputs_cap {cap}; pruning "
          + ("on" if store.inputs_prune else "off (VM_STORE_INPUTS_PRUNE=0)"))
    for g, e in sorted(st["inputs"].items()):
        for v, x in sorted(e["versions"].items()):
            flags = [w for w, on in (("latest", v == e["latest"]), ("resident", x["resident"]),
                                     ("pruned", x["pruned"]), ("keep-hot", e["keep_hot"])) if on]
            if x["held"]:
                flags.append("held by " + ",".join(x["held"]))
            if x["used"]:
                flags.append(f"used {(time.time() - x['used']) / 3600:.0f}h ago")
            print(f"  {g:<28} {v} {x['files']:>5} files {gib(x['bytes']):>10}  {' '.join(flags)}")
    for h, lk in sorted(looks.items()):
        if lk["state"] != "ok":
            print(f"{h}: {lk['state']} ({lk.get('reason')})")
            continue
        ents = lk.get("entries", {})
        kinds: dict[str, list[str]] = {}
        for n, e in sorted(ents.items()):
            kinds.setdefault(e["kind"], []).append(n)
        print(f"{h}: {lk['inputs_dir']}: " + (", ".join(f"{len(v)} {k}" for k, v in sorted(kinds.items())) or "empty")
              + (f" ({lk['error']})" if lk.get("error") else ""))
        for n in kinds.get("dir", []):
            print(f"  unpublished inputs: {n}/ ({ents[n]['files']} files, {gib(ents[n]['bytes'])})")
        for k in ("dangling", "foreign", "other"):
            for n in kinds.get(k, []):
                print(f"  {k}: {n}" + (f" -> {ents[n].get('target')}" if ents[n].get("target") else ""))
        for w, x in sorted(lk.get("wt", {}).items()):
            print(f"  media in {w}: {len(x['media'])} file(s), {gib(x['bytes'])}")
    return 0


# --- verify --where bigfoot --sha (section 2, Q9) ----------------------------------------

# Bigfoot's side: under xfer.lock (waited for up to ARGS wait), a niced, ionice-idle sha256sum
# of each of ARGS objects in ARGS root, read on Bigfoot's own disks.
SHA_PY = r"""
import fcntl, hashlib, os, shutil, subprocess, sys, time
od = os.path.join(ARGS["root"], "objects")
out = {"sums": {}, "errors": {}, "lock": "taken"}
lk = open(ARGS["lock"], "a")
deadline = time.time() + ARGS["wait"]
while True:
    try:
        fcntl.flock(lk, fcntl.LOCK_EX | fcntl.LOCK_NB)
        break
    except BlockingIOError:
        if time.time() > deadline:
            out["lock"] = "busy"
            _j.dump(out, sys.stdout)
            sys.exit(0)
        time.sleep(5)
pre = ["nice", "-n19"] + (["ionice", "-c3"] if shutil.which("ionice") else [])
tool = shutil.which("sha256sum")
for n in ARGS["objects"]:
    p = os.path.join(od, n)
    if not os.path.isfile(p):
        out["errors"][n] = "missing"
        continue
    if tool:
        r = subprocess.run(pre + [tool, "--", p], capture_output=True, text=True)
        if r.returncode != 0:
            out["errors"][n] = r.stderr.strip() or "sha256sum failed"
            continue
        out["sums"][n] = r.stdout.split()[0]
    else:
        h = hashlib.sha256()
        with open(p, "rb") as f:
            while True:
                b = f.read(1 << 20)
                if not b:
                    break
                h.update(b)
        out["sums"][n] = h.hexdigest()
_j.dump(out, sys.stdout)
"""


def verify_bigfoot_sha(cfg: Config, store: Store, refs: list[str]) -> dict:
    """The objects of the named entries (every version here, or NAME@VID's) hashed on Bigfoot."""
    if not refs:
        raise Usage("verify --where bigfoot --sha names the entries to read back (in.NAME[@VID]...)")
    objs: dict[str, int] = {}
    for ref in refs:
        g, v = parse_ref(ref)
        found = False
        for gg, vv, m, _ in store.manifests():
            if gg == g and (v is None or vv == v):
                found = True
                for o, size in object_sizes(m).items():
                    objs[o] = size
        if not found:
            raise StoreError(f"{ref}: no manifest here")
    names = sorted(objs)
    total = sum(objs.values())
    say(f"verify --sha: {len(names)} object(s), {gib(total)}, read on Bigfoot")
    timeout = REMOTE_TIMEOUT + XFER_LOCK_WAIT + int(total / (30 << 20))
    got = remote_py(cfg.bf_host, SHA_PY, {"root": cfg.bf_root, "objects": names, "lock": f"{cfg.bf_stage}/xfer.lock",
                                          "wait": XFER_LOCK_WAIT}, timeout=timeout)
    if got.get("lock") == "busy":
        raise Busy("verify --sha: Bigfoot's xfer.lock stayed busy (another transfer); try later")
    problems = []
    for n in names:
        if n in got["errors"]:
            problems.append(f"objects/{n}: on bigfoot: {got['errors'][n]}")
        elif got["sums"].get(n) != sha_of(n):
            problems.append(f"objects/{n}: its bytes on bigfoot hash to {str(got['sums'].get(n))[:12]}, not its name")
    return {"problems": problems, "sha_checked": len(names) - len(problems)}


# --- share: a full vms/ shares its disks' blocks with the store's objects ---------------
# Section 3.0a.  Chopin keeps a full vms/, because vm-update commits into the base
# disks there and a link into objects/ (0444, the write guard) can't take that.  The
# cutover is FIDEDUPERANGE instead: the kernel compares the bytes and maps vms/G's disk
# onto the object's extents, so the file keeps its inode, mode, mtime and contents,
# and vm-update's next merge un-shares only what it rewrites.

FIEMAP = 0xC020660B
FIDEDUPERANGE = 0xC0189436
DEDUPE_CHUNK = 64 << 20


class Mismatch(StoreError):
    rc = 5


def extents(path: Path | str) -> list[tuple[int, int]]:
    """[(physical start, end)] of PATH's written extents, merged (Linux FIEMAP)."""
    hdr, ext, n = "=QQLLLL", "=QQQQQLLLL", 512
    hs, es = struct.calcsize(hdr), struct.calcsize(ext)
    out, start = [], 0
    fd = os.open(path, os.O_RDONLY)
    try:
        while True:
            buf = bytearray(struct.pack(hdr, start, (1 << 64) - 1, 1, 0, n, 0) + bytes(es * n))
            fcntl.ioctl(fd, FIEMAP, buf)
            mapped, last = struct.unpack_from(hdr, buf)[3], False
            for i in range(mapped):
                lo, ph, ln, _, _, fl, *_ = struct.unpack_from(ext, buf, hs + i * es)
                if not fl & 0x802:             # neither UNKNOWN nor UNWRITTEN
                    out.append((ph, ph + ln))
                start, last = lo + ln, last or bool(fl & 1)
            if not mapped or last:
                break
    finally:
        os.close(fd)
    merged: list[list[int]] = []
    for s, e in sorted(out):
        if merged and s <= merged[-1][1]:
            merged[-1][1] = max(merged[-1][1], e)
        else:
            merged.append([s, e])
    return [(s, e) for s, e in merged]


def unshared(path: Path | str, other: Path | str) -> int:
    """Bytes of PATH's extents that OTHER's don't cover."""
    a, b = extents(path), extents(other)
    i = j = both = 0
    while i < len(a) and j < len(b):
        s, e = max(a[i][0], b[j][0]), min(a[i][1], b[j][1])
        both += max(0, e - s)
        if a[i][1] < b[j][1]:
            i += 1
        else:
            j += 1
    return sum(e - s for s, e in a) - both


def dedupe_range(sfd: int, soff: int, dfd: int, doff: int, ln: int, what: str) -> None:
    """FIDEDUPERANGE of LN bytes, SFD at SOFF onto DFD at DOFF, in DEDUPE_CHUNK steps."""
    done_all = 0
    while done_all < ln:
        step = min(DEDUPE_CHUNK, ln - done_all)
        buf = bytearray(struct.pack("=QQHHL", soff + done_all, step, 1, 0, 0)
                        + struct.pack("=qQQiL", dfd, doff + done_all, 0, 0, 0))
        try:
            fcntl.ioctl(sfd, FIDEDUPERANGE, buf)
        except OSError as e:
            raise StoreError(f"can't dedupe {what}: {e.strerror}")
        done, status = struct.unpack_from("=Qi", buf, 24 + 16)
        if status == 1:
            raise Mismatch(f"{what}: bytes {doff + done_all}..{doff + done_all + step} differ")
        if status < 0:
            raise StoreError(f"can't dedupe {what}: {os.strerror(-status)}")
        if done == 0:
            raise StoreError(f"can't dedupe {what}: the kernel took 0 bytes at {doff + done_all}")
        done_all += done


def dedupe(src: Path | str, dst: Path | str) -> None:
    """Map all of DST onto SRC's extents (same size), or raise: Mismatch where a byte
    differs, StoreError where the file system can't.  DST opens read-only: the kernel
    lets a file's owner dedupe into it, and nothing could write through this fd."""
    size = os.path.getsize(src)
    if os.path.getsize(dst) != size:
        raise Mismatch(f"{dst} is {os.path.getsize(dst)} bytes, {src} {size}")
    sfd, dfd = os.open(src, os.O_RDONLY), os.open(dst, os.O_RDONLY)
    try:
        dedupe_range(sfd, 0, dfd, 0, size, f"{dst} onto {src}")
    finally:
        os.close(sfd)
        os.close(dfd)


SHARE_BLOCK = 64 << 10                         # qcow2's default cluster, a multiple of XFS's block


def dedupe_blocks(src: Path | str, dst: Path | str) -> int:
    """Where DST's bytes aren't SRC's as a whole (the same guest content laid out by
    another host's qcow2-img commit): map each SHARE_BLOCK-aligned block of DST onto a
    block of SRC with the same bytes, at whatever offset, runs merged.  The kernel
    compares every byte, so DST's contents can't change.  All-zero blocks are left
    alone.  Returns the bytes deduped."""
    index: dict[bytes, int] = {}
    zero = bytes(SHARE_BLOCK)
    with open(src, "rb", buffering=0) as f:
        off = 0
        while len(b := f.read(SHARE_BLOCK)) == SHARE_BLOCK:
            if b != zero:
                index.setdefault(hashlib.blake2b(b, digest_size=16).digest(), off)
            off += SHARE_BLOCK
    runs: list[list[int]] = []                 # [dst offset, src offset, length]
    with open(dst, "rb", buffering=0) as f:
        off = 0
        while len(b := f.read(SHARE_BLOCK)) == SHARE_BLOCK:
            so = index.get(hashlib.blake2b(b, digest_size=16).digest()) if b != zero else None
            if so is not None:
                if runs and runs[-1][0] + runs[-1][2] == off and runs[-1][1] + runs[-1][2] == so:
                    runs[-1][2] += SHARE_BLOCK
                else:
                    runs.append([off, so, SHARE_BLOCK])
            off += SHARE_BLOCK
    sfd, dfd = os.open(src, os.O_RDONLY), os.open(dst, os.O_RDONLY)
    try:
        for doff, soff, ln in runs:
            dedupe_range(sfd, soff, dfd, doff, ln, f"{dst} onto {src}'s blocks")
    finally:
        os.close(sfd)
        os.close(dfd)
    return sum(r[2] for r in runs)


def sha_of(obj: str) -> str:
    return obj[len("sha256-"):].split(".")[0]


def share_version(store: Store, guest: str, gdir: Path) -> tuple[str, dict] | None:
    """(VID, manifest) that vms/GUEST should equal: image-state's generation, or the
    latest for a state-less guest (its disks' sha256s decide).  None: not stored."""
    state = read_state(gdir)
    if state:
        vid = vid_of_generation(state["generation"])
    else:
        got = store.latest(guest)
        if not got:
            return None
        vid = got[0]
    got = store.manifest(guest, vid)
    return (vid, got[0]) if got else None


def share_one(cfg: Config, store: Store, guest: str, dry_run: bool, verify: bool = False,
              blocks: bool = False) -> dict:
    """One guest: {"guest","vid","result","freed","disks"}.  RESULT is shared,
    shared-blocks (BLOCKS: a disk whose bytes aren't its object's shares the blocks
    they have in common), already, would-share, not-stored, differs or busy;
    Mismatch and other StoreErrors propagate."""
    gdir = cfg.vms / guest
    res = {"guest": guest, "vid": None, "result": None, "freed": 0, "disks": []}
    if not GUEST_RE.fullmatch(guest) or gdir.is_symlink() or not gdir.is_dir():
        raise StoreError(f"{gdir} is not a guest folder of its own")
    got = share_version(store, guest, gdir)
    if not got:
        res["result"] = "not-stored"
        return res
    vid = res["vid"] = got[0]
    want = {}
    for d in got[1]["disks"]:
        if len(d["chain"]) != 1:
            res["result"] = "differs"          # a delta isn't the whole disk (M2)
            res["why"] = f"{d['name']} is a chain"
            return res
        want[d["name"]] = d["chain"][0]
    fleet = cfg.vms / FLEET_LOCK
    with contextlib.ExitStack() as stack:
        try:
            if fleet.exists():
                stack.enter_context(flocked(fleet, block=False, busy="the fleet lock is held"))
            if (gdir / ".vm-update.lock").exists():   # made by vm-update, never here
                stack.enter_context(flocked(gdir / ".vm-update.lock", block=False, busy="its .vm-update.lock is held"))
        except Busy as e:
            res["result"], res["why"] = "busy", str(e)
            return res
        odd = [p.name for p in gdir.iterdir() if p.name == ".vm-update.pending"
               or fnmatch.fnmatch(p.name, ".vm-update.*.qcow2") or fnmatch.fnmatch(p.name, "*.merging*")]
        disks = [n for n, _ in guest_disks(gdir)]
        held = [n for n in disks if qemu_holds(gdir / n)] + runs_on(guest, gdir)
        if odd or held:
            res["result"], res["why"] = "busy", ", ".join(sorted(odd) + held)
            return res
        if sorted(disks) != sorted(want):
            res["result"], res["why"] = "differs", f"disks {sorted(disks)}, {vid} has {sorted(want)}"
            return res
        todo = []
        for n in disks:
            src, dst = store.obj(want[n]), gdir / n
            if not src.is_file():
                raise StoreError(f"{guest}: {vid}'s object {want[n]} is missing here")
            left = unshared(dst, src)
            res["disks"].append({"name": n, "object": want[n], "unshared": left})
            if left:
                todo.append((n, src, dst, left))
        if not todo:
            res["result"] = "already"
            if verify:
                # a disk shared by --blocks lies in its object's extents in another
                # order: its own record (image-state) vouches for those bytes
                own = (read_state(gdir) or {}).get("sha256", {})
                bad = [n for n in disks if (h := sha256_file(gdir / n)) not in (sha_of(want[n]), bytes_sha(store, want[n]))
                       and h != own.get(n)]
                if bad:
                    raise Mismatch(f"{', '.join(bad)} share the object's blocks but hash otherwise")
            return res
        whole = {}
        for n, src, dst, _ in todo:            # the sha first: a newer disk is no error
            # a dry run hashes too: a disk of the object's size with other bytes
            # would otherwise be counted as a whole share the real run refuses
            h = sha256_file(dst) if os.path.getsize(dst) == os.path.getsize(src) else None
            whole[n] = h if h == bytes_sha(store, want[n]) else None   # a form in place: its record's bytes
            if not whole[n] and not blocks:
                res["result"], res["why"] = "differs", f"{n} isn't {vid}'s bytes (share --blocks shares what they have in common)"
                return res
        if dry_run:
            res["result"] = "would-share" if all(whole.values()) else "would-share-blocks"
            res["freed"] = sum(t[3] for t in todo if whole[t[0]])
            return res
        part = False
        for n, src, dst, left in todo:
            before_sha = whole[n] or sha256_file(dst)
            fence = Fence(dst)                 # no new QEMU writer meanwhile
            try:
                before = stat_key(dst)
                if whole[n]:
                    dedupe(src, dst)
                else:
                    part = True
                    dedupe_blocks(src, dst)
                if stat_key(dst) != before:
                    raise Mismatch(f"{dst} changed while it was shared")
            finally:
                fence.close()
            if sha256_file(dst) != before_sha:
                raise Mismatch(f"{dst}'s sha256 changed while it was shared")
            after = unshared(dst, src)
            res["freed"] += left - after
            for d in res["disks"]:
                if d["name"] == n:
                    d["unshared_after"] = after
                    d["whole"] = bool(whole[n])
        res["result"] = "shared-blocks" if part else "shared"
        return res


def cmd_share(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if a.all == bool(a.guests):
        raise Usage("share GUEST... | --all")
    if not sys.platform.startswith("linux"):
        raise StoreError("share needs Linux (FIEMAP, FIDEDUPERANGE)")
    guests = a.guests or sorted(e.name for e in os.scandir(cfg.vms)
                                if e.is_dir(follow_symlinks=False) and GUEST_RE.fullmatch(e.name))
    results, rc = [], 0
    for g in guests:
        try:
            r = share_one(cfg, store, g, a.dry_run, a.verify, a.blocks)
        except Mismatch as e:
            say(f"{g}: MISMATCH: {e}; stopping")
            results.append({"guest": g, "result": "mismatch", "why": str(e)})
            rc = e.rc
            break
        except StoreError as e:
            say(f"{g}: {e}")
            results.append({"guest": g, "result": "error", "why": str(e)})
            rc = max(rc, 1)
            continue
        results.append(r)
        if r["result"] == "busy" and rc == 0:
            rc = 3
        if not a.json:
            print(f"{g} {r['vid'] or '-'} {r['result']} {gib(r['freed'])}" + (f" ({r['why']})" if r.get("why") else ""))
    total = sum(r.get("freed", 0) for r in results)
    if a.json:
        print(json.dumps({"guests": results, "freed": total}, indent=1))
    else:
        say(f"{'would free' if a.dry_run else 'freed'} {gib(total)} in {sum(r['result'] in ('shared', 'shared-blocks', 'would-share', 'would-share-blocks') for r in results)} guests"
        + (" (and what --blocks shares, unknown until it runs)" if a.dry_run and a.blocks else ""))
    return rc


# --- zstd forms: the disks stored compressed (section 3.0b) ---------------------------
# A form of a qcow2 disk is the same guest content re-encoded by `qemu-img convert -c`
# with zstd: every cluster compressed where that gains, its one snapshot (fresh-install)
# taken again and given the source's date, VM clock and icount, so that one source
# always encodes to the same bytes (convert writes in order; QEMU 11.1.2 gave equal
# sha256s twice).  A form is proven before it replaces anything: qemu-img compare (the
# active content), qemu-img check, the same virtual size and snapshot names, and the
# source's snapshot is its active content (their L1 tables are the same clusters).
#
# Where forms are:
#  - a new g version's disk objects are forms from publish on (named by their own bytes);
#  - an object stored raw keeps its name (manifests, Bigfoot, VIDs) and `compress` puts
#    its form in its place: forms/OBJECT.json records the form's sha256 and size, so
#    the object's bytes are good when they hash to its name or to its record;
#  - Chopin's vms/G disks are replaced by reflinks of their version's form (image-state's
#    sha256 and image-stat.json follow), so vms/ and the mirror share their blocks;
#  - caches hold what the mirror holds: ensure fetches the form with its record, and
#    `compress` there adopts the mirror's records (its own encoding when the bytes are
#    the same, else the mirror's bytes).

FORM = "zstd"
FORM_CHECK_MARGIN = 1 << 30                   # free space an encoding leaves, beyond its form (compress)
L1_MASK = 0x00FFFFFFFFFFFE00                  # an L1 entry's L2 table offset (not its COPIED bit)
QCOW2_REFUSE = 0x1 | 0x2 | 0x4 | 0x10         # dirty, corrupt, an external data file, extended L2


def qcow2_layout(path: Path | str) -> dict | None:
    """What a form needs of a qcow2 file's header and snapshot table, or None (not qcow2)."""
    with open(path, "rb") as f:
        h = f.read(112)
        if len(h) < 72 or h[:4] != b"QFI\xfb":
            return None
        version, b_off, b_len, cbits, size, crypt, l1n, l1o = struct.unpack(">IQIIQIIQ", h[4:48])
        nsnap, soff = struct.unpack(">IQ", h[60:72])
        incompat = struct.unpack(">Q", h[72:80])[0] if version >= 3 and len(h) >= 80 else 0
        hlen = struct.unpack(">I", h[100:104])[0] if version >= 3 and len(h) >= 104 else 72
        ctype = h[104] if hlen > 104 and len(h) > 104 else 0
        f.seek(l1o)
        l1 = f.read(l1n * 8) if l1o else b""
        snaps = []
        if nsnap and soff:
            f.seek(soff)
        for _ in range(min(nsnap, 1024) if soff else 0):
            pos = f.tell()
            fx = f.read(40)
            if len(fx) < 40:
                break
            so, sn, il, nl, ds, dn, vc, vstate, ex = struct.unpack(">QIHHIIQII", fx)
            extra = f.read(ex)
            sid = f.read(il).decode("utf-8", "replace")
            name = f.read(nl).decode("utf-8", "replace")
            used = 40 + ex + il + nl
            f.read((8 - used % 8) % 8)
            here = f.tell()
            f.seek(so)
            sl1 = f.read(sn * 8) if so else b""
            f.seek(here)
            snaps.append({"pos": pos, "l1": sl1, "id": sid, "name": name, "date_sec": ds, "date_nsec": dn,
                          "vm_clock_nsec": vc, "vm_state_size": vstate, "extra": extra})
    return {"version": version, "backing": bool(b_off and b_len), "cluster_bits": cbits, "size": size,
            "crypt": crypt, "incompat": incompat, "compression": ctype, "l1": l1, "snapshots": snaps}


def l1_same(a: bytes, b: bytes) -> bool:
    """Whether two L1 tables name the same L2 tables (the COPIED bit aside; missing tail entries are 0)."""
    n = max(len(a), len(b)) // 8
    a, b = a.ljust(n * 8, b"\0"), b.ljust(n * 8, b"\0")
    return all((x & L1_MASK) == (y & L1_MASK) for x, y in zip(struct.unpack(f">{n}Q", a), struct.unpack(f">{n}Q", b)))


def snapshot_shape(path: Path | str) -> tuple[dict | None, str | None]:
    """(the one snapshot to take again in the form, or None; why PATH can't be encoded, or None).
    A form keeps no snapshot qemu-img convert can't carry: only none, or one with no VM state
    whose L1 table is the active one's (its content is the active content)."""
    lay = qcow2_layout(path)
    if lay is None:
        return None, "not qcow2"
    if lay["version"] < 3:
        return None, "qcow2 version 2"
    if lay["backing"]:
        return None, "it has a backing file"
    if lay["crypt"]:
        return None, "an encrypted qcow2"
    if lay["incompat"] & QCOW2_REFUSE:
        return None, f"incompatible features {lay['incompat']:#x}"
    snaps = lay["snapshots"]
    if not snaps:
        return None, None
    if len(snaps) > 1:
        return None, f"{len(snaps)} snapshots"
    s = snaps[0]
    if s["vm_state_size"] or (len(s["extra"]) >= 8 and struct.unpack(">Q", s["extra"][:8])[0]):
        return None, f"snapshot {s['name']} holds a VM state"
    if len(s["extra"]) >= 16 and struct.unpack(">Q", s["extra"][8:16])[0] != lay["size"]:
        return None, f"snapshot {s['name']} is of another size"
    if not l1_same(s["l1"], lay["l1"]):
        return None, f"snapshot {s['name']} isn't the active content"
    return s, None


def form_tools() -> bool:
    """Whether forms can be made here (qemu-img; the tests' fakes say so too)."""
    return shutil.which("qemu-img") is not None


def qemu_img(*args: str, what: str) -> subprocess.CompletedProcess:
    r = subprocess.run(["qemu-img", *args], capture_output=True, text=True)
    if r.returncode not in (0, 1) or (r.returncode == 1 and args[0] != "compare"):
        raise StoreError(f"qemu-img {args[0]} {what}: {(r.stderr or r.stdout).strip() or f'exit {r.returncode}'}")
    return r


def form_encode(src: Path, dst: Path, snap: dict | None) -> None:
    """SRC's zstd form at DST (a new file): convert, then SNAP taken again with SRC's metadata."""
    lay = qcow2_layout(src)
    r = subprocess.run(["nice", "-n19", "qemu-img", "convert", "-U", "-q", "-f", "qcow2", "-c", "-O", "qcow2",
                        "-o", f"compression_type={FORM},cluster_size={1 << lay['cluster_bits']}", str(src), str(dst)],
                       capture_output=True, text=True)
    if r.returncode != 0:
        raise StoreError(f"qemu-img convert {src}: {r.stderr.strip() or f'exit {r.returncode}'}")
    if snap is None:
        return
    qemu_img("snapshot", "-f", "qcow2", "-c", snap["name"], str(dst), what=str(dst))
    got = (qcow2_layout(dst) or {}).get("snapshots") or []
    if len(got) != 1 or got[0]["name"] != snap["name"]:
        raise StoreError(f"{dst}: snapshot {snap['name']} wasn't taken again ({[s['name'] for s in got]})")
    # The source's date, VM clock and icount (fixed-size fields, in place): one source
    # gives one form, whenever and wherever it is encoded.
    with open(dst, "r+b") as f:
        f.seek(got[0]["pos"] + 16)
        f.write(struct.pack(">IIQ", snap["date_sec"], snap["date_nsec"], snap["vm_clock_nsec"]))
        if len(got[0]["extra"]) >= 24 and len(snap["extra"]) >= 24:
            f.seek(got[0]["pos"] + 40 + 16)
            f.write(snap["extra"][16:24])
        f.flush()
        os.fsync(f.fileno())


def form_prove(src: Path, dst: Path, snap: dict | None) -> None:
    """DST holds SRC's guest content: Mismatch (nothing may be replaced) or StoreError if not."""
    a, b = qcow2_layout(src), qcow2_layout(dst)
    if not a or not b or a["size"] != b["size"]:
        raise Mismatch(f"{dst}: not a qcow2 of {src}'s virtual size")
    if [s["name"] for s in a["snapshots"]] != [s["name"] for s in b["snapshots"]]:
        raise Mismatch(f"{dst}: snapshots {[s['name'] for s in b['snapshots']]}, {src} has "
                       f"{[s['name'] for s in a['snapshots']]}")
    if b["snapshots"] and not l1_same(b["snapshots"][0]["l1"], b["l1"]):
        raise Mismatch(f"{dst}: its snapshot isn't its active content")
    r = qemu_img("compare", "-U", "-q", "-f", "qcow2", "-F", "qcow2", str(src), str(dst), what=f"{src} {dst}")
    if r.returncode != 0:
        raise Mismatch(f"qemu-img compare: {dst}'s guest content isn't {src}'s")
    qemu_img("check", "-q", "-f", "qcow2", str(dst), what=str(dst))


def form_record(store: Store, name: str) -> dict | None:
    """forms/NAME.json, if it is one: the zstd form NAME's bytes are (or were to be) replaced by."""
    try:
        r = json.loads((store.forms / f"{name}.json").read_text())
    except (FileNotFoundError, NotADirectoryError, ValueError):
        return None
    if not isinstance(r, dict) or r.get("object") != name or not HEX64.fullmatch(str(r.get("sha256"))) \
            or not isinstance(r.get("size"), int) or not isinstance(r.get("from_size"), int):
        return None
    return r


def check_record(rec: dict, name: str) -> dict:
    if not isinstance(rec, dict) or rec.get("object") != name or not HEX64.fullmatch(str(rec.get("sha256"))) \
            or not isinstance(rec.get("size"), int) or not isinstance(rec.get("from_size"), int):
        raise StoreError(f"not a form record of {name}")
    return rec


def bytes_sha(store: Store, name: str) -> str:
    """The sha256 NAME's bytes have here: its record's when it holds a form of the record's
    size (a crash between the record and the rename leaves the raw bytes), else its name's."""
    r = form_record(store, name)
    if r:
        try:
            if os.path.getsize(store.obj(name)) == r["size"] and (qcow2_layout(store.obj(name)) or {}).get("compression") == 1:
                return r["sha256"]
        except OSError:
            pass
    return sha_of(name)


def is_form(store: Store, name: str) -> bool:
    """Whether the object here is compressed: a form by its record, or stored as one (a
    publish's object: its header's compression type is zstd)."""
    if bytes_sha(store, name) != sha_of(name):
        return True
    try:
        lay = qcow2_layout(store.obj(name))
    except OSError:
        return False
    return bool(lay and lay["compression"] == 1)


def canonical_size(store: Store, name: str) -> int:
    """The object's size as published (Bigfoot's): its record's from_size for a form in place."""
    r = form_record(store, name)
    size = os.path.getsize(store.obj(name))
    return r["from_size"] if r and bytes_sha(store, name) == r["sha256"] else size


def make_record(name: str, form: Path, src_size: int, lay: dict) -> dict:
    return {"schema": SCHEMA, "object": name, "form": FORM, "sha256": sha256_file(form),
            "size": os.path.getsize(form), "from_size": src_size, "virtual_size": lay["size"],
            "snapshots": [s["name"] for s in lay["snapshots"]],
            "proof": "qemu-img compare, qemu-img check, snapshot L1 = active L1",
            "made": utc_now(), "host": here(), "qemu_img": qemu_img_version()}


_QEMU_IMG_VERSION: list[str] = []


def qemu_img_version() -> str | None:
    if not _QEMU_IMG_VERSION:
        try:
            r = subprocess.run(["qemu-img", "--version"], capture_output=True, text=True)
            m = re.search(r"version (\S+)", r.stdout)
            _QEMU_IMG_VERSION.append(m[1] if m else "")
        except OSError:
            _QEMU_IMG_VERSION.append("")
    return _QEMU_IMG_VERSION[0] or None


def here() -> str:
    """This host's short name (a form record's "host", "encoded_on", "adopted_on")."""
    return os.uname().nodename.split(".")[0]


def live_leaves(store: Store, name: str) -> list[tuple[Path, list[str]]]:
    """Each live dir (live/G/VID/G) whose version has a disk of NAME, with those disks' names."""
    out = []
    for gd in sorted(store.live.iterdir()) if store.live.is_dir() else []:
        for vd in sorted(gd.iterdir()):
            if vd.name.startswith(".") or not VID_RE.fullmatch(vd.name):
                continue
            got = store.manifest(gd.name, vd.name)
            disks = [d["name"] for d in (got[0]["disks"] if got else []) if d.get("chain") and d["chain"][-1] == name]
            if disks and (vd / gd.name).is_dir():
                out.append((vd / gd.name, disks))
    return out


def relive(store: Store, name: str, sha: str) -> int:
    """Each live dir's synthesized image-state that names NAME: the sha256 of its bytes now
    (vm-update --ship and t2 compare that with the disk), and its image-stat.json (t2's
    backfill, through a cache's vms/G link) their new stat, as reencode_vms does for vms/G
    on Chopin: else t2 notes "disk differs from its merge record".  Returns how many
    image-states were rewritten."""
    n = 0
    for leaf, disks in live_leaves(store, name):
        for d in disks:                        # a copied DISK.sha256 sidecar names its bytes too
            follow_sidecar(leaf, d, {sha_of(name)}, sha)
        p = leaf / "image-state"
        if not p.is_file():
            continue
        try:
            st = json.loads(p.read_text())
        except ValueError:
            continue
        if not isinstance(st, dict):
            continue
        if not all((st.get("sha256") or {}).get(d) == sha for d in disks):
            st.setdefault("sha256", {}).update({d: sha for d in disks})
            write_atomic(p, json.dumps(st, indent=1) + "\n", stat.S_IMODE(os.stat(p).st_mode))
            n += 1
        write_stat(leaf, st, disks)
    return n


def guest_busy(stack: contextlib.ExitStack, cfg: Config, guests: list[tuple[str, Path]]) -> list[str]:
    """What keeps GUESTS' folders ((guest, folder) pairs) from being changed, the way
    reencode_vms has it on Chopin: the fleet lock and each folder's .vm-update.lock are
    taken (LOCK_NB, held by STACK until it closes; Busy when one is held), then an
    unfinished update's files and what runs_on finds.  [] when nothing does."""
    fleet = cfg.vms / FLEET_LOCK
    if fleet.exists():
        stack.enter_context(flocked(fleet, block=False, busy="the fleet lock is held"))
    for g, gdir in guests:
        if (gdir / ".vm-update.lock").exists():   # made by vm-update, never here
            stack.enter_context(flocked(gdir / ".vm-update.lock", block=False, busy=f"{g}'s .vm-update.lock is held"))
    why = []
    for g, gdir in guests:
        why += [f"{g}: {n}" for n in sorted(p.name for p in gdir.iterdir() if p.name == ".vm-update.pending"
                                            or fnmatch.fnmatch(p.name, ".vm-update.*.qcow2")
                                            or fnmatch.fnmatch(p.name, "*.merging*"))]
        why += runs_on(g, gdir)
    return why


def source_form(srcs: list[Source], name: str) -> tuple[tuple[dict, Source] | None, str]:
    """(the first answering source's record of NAME and that source, or None; why not)."""
    for s in srcs:
        if s.down:
            continue
        try:
            data = s.read(f"forms/{name}.json")
        except Unreachable as e:
            say(f"{e}")
            continue
        if data is None:
            return None, f"{s.name} holds it raw"
        try:
            return (check_record(json.loads(data), name), s), ""
        except (ValueError, StoreError) as e:
            return None, f"{s.name}: forms/{name}.json: {e}"
    return None, "no source answered"


def fetch_form(store: Store, name: str, rec: dict, s: Source) -> Path:
    """The source's form of NAME into .incoming, its sha256 the record's: the path."""
    got = store.incoming / name
    with contextlib.suppress(FileNotFoundError):
        got.unlink()
    say(f"fetching {name[:19]}…'s form from {s.name}")
    rc = (run_xfer if s.bigfoot else run_child)(s.rsync_cmd(f"objects/{name}", f"{store.incoming}/"))
    if rc != 0 or not got.is_file():
        raise StoreError(f"{s.name}: rsync of {name}'s form failed (exit status {rc})")
    if os.path.getsize(got) != rec["size"] or sha256_file(got) != rec["sha256"]:
        got.unlink()
        raise StoreError(f"{s.name}: {name} arrived with other bytes than its form record")
    return got


def install_record(store: Store, rec: dict) -> None:
    store.forms.mkdir(exist_ok=True)
    write_atomic(store.forms / f"{rec['object']}.json", json.dumps(rec, indent=1, sort_keys=True) + "\n", 0o444)


def compress_object(cfg: Config, store: Store, name: str, ctx: dict) -> dict:
    """One disk object in place: {"object","result","before","after",...}.  RESULT:
    compressed, already, would-compress, absent, stateless, chain, unpushed, mirror-raw,
    snapshots, busy or no-room.  Mismatch (exit 5, the run stops) and StoreError propagate."""
    p = store.obj(name)
    res = {"object": name, "result": None, "versions": ctx["users"].get(name, []), "before": 0, "after": 0}

    def done(result: str, why: str | None = None) -> dict:
        res["result"] = result
        if why:
            res["why"] = why
        return res
    if not p.is_file():
        return done("absent")
    res["before"] = res["after"] = allocated(p)
    if is_form(store, name):
        return done("already")
    if name in ctx["chained"]:
        return done("chain", "a delta's base or top (M2)")
    if name in ctx["stateless"] and not ctx["allow_stateless"]:
        return done("stateless", "a state-less guest's latest: t2's img: key is its bytes (compress --stateless)")
    src_rec = None
    if store.role == "mirror":
        pushed = ctx["pushed"]
        if pushed is None:
            return done("unpushed", ctx["pushed_why"])
        if pushed.get(name) != os.path.getsize(p):
            return done("unpushed", "Bigfoot doesn't hold it yet: push first (its form may never go there)")
    else:
        src_rec, why = source_form(ctx["srcs"], name)
        if src_rec is None:
            return done("mirror-raw", why)
    snap, why = snapshot_shape(p)
    if why:
        return done("snapshots", why)
    if qemu_holds(p):
        return done("absent") if not p.is_file() else done("busy", "a QEMU program has it open")
    # Not the floor: a cache at 90 % is already below it, and compress only gives space
    # back.  Room for the one form it holds at a time (at most the object), and a margin.
    need = res["before"] + FORM_CHECK_MARGIN
    if store.free() < need:
        return done("no-room", f"{gib(store.free())} free; its encoding may take {gib(need)}")
    # On a cache its live dirs are its guests' vms/G (links into them): vm-update --ship
    # works on them, its overlay over this object, and checks the base's sha256 with
    # image-state.  So the locks and checks reencode_vms takes on Chopin, held to the end.
    guard = contextlib.ExitStack()
    if store.role == "cache":
        try:
            why = guest_busy(guard, cfg, [(leaf.name, leaf) for leaf, _ in live_leaves(store, name)])
        except Busy as e:
            guard.close()
            return done("busy", str(e))
        if why:
            guard.close()
            return done("busy", ", ".join(why))
    if ctx["dry"]:
        guard.close()
        return done("would-compress")
    t = time.monotonic()
    with guard, store.lock():
        if not p.is_file():
            return done("absent")              # retention or gc took it while we waited for the lock
        before, size = stat_key(p), os.path.getsize(p)
        tmp = store.incoming / f"form.{sha_of(name)[:16]}.{os.getpid()}"
        try:
            form_encode(p, tmp, snap)
            form_prove(p, tmp, snap)
            rec = make_record(name, tmp, size, qcow2_layout(tmp))
            if src_rec is not None and (rec["sha256"], rec["size"]) != (src_rec[0]["sha256"], src_rec[0]["size"]):
                say(f"{name[:19]}…: encoded here as {rec['sha256'][:12]}, the mirror's form is "
                    f"{src_rec[0]['sha256'][:12]}: taking the mirror's")
                tmp.unlink()
                tmp = fetch_form(store, name, *src_rec)
                form_prove(p, tmp, snap)
                rec = dict(src_rec[0], adopted="fetched", adopted_on=here())
            elif src_rec is not None:
                # the mirror's record (its "host" made the form), and this host's encoding of it
                rec = dict(src_rec[0], adopted="encoded here", adopted_on=here(), encoded_on=here())
            os.chmod(tmp, 0o444)
            fsync_file(tmp)
            if stat_key(p) != before or qemu_holds(p):
                raise Busy(f"{name} changed or came into use while it was encoded")
            install_record(store, rec)             # first: a crash after it leaves the raw bytes, still good
            crash_point("after-form-record")
            os.rename(tmp, p)
            fsync_dir(store.objects)
        except Busy as e:
            return done("busy", str(e))
        finally:
            with contextlib.suppress(FileNotFoundError):
                tmp.unlink()
        res["lives"] = relive(store, name, rec["sha256"])
    res["after"] = allocated(p)
    res["sha256"] = rec["sha256"]
    res["secs"] = round(time.monotonic() - t, 1)
    return done("compressed")


def write_stat(gdir: Path, state: dict, names: list[str]) -> None:
    """image-stat.json's record of NAMES' new stat (vm-update's merge record, t2's "disk differs
    from its merge record"), when it is the record of image-state's generation (none without one)."""
    if not state:
        return
    p = gdir / "image-stat.json"
    try:
        doc = json.loads(p.read_text())
    except (FileNotFoundError, ValueError):
        return
    if not isinstance(doc, dict) or doc.get("generation") != state.get("generation") \
            or not isinstance(doc.get("disks"), dict):
        return
    new = {}
    for n in names:
        st = os.stat(gdir / n)                 # through a cache's link: its object's, as t2 and vm-update stat it
        new[n] = {"inode": st.st_ino, "mtime_ns": st.st_mtime_ns, "size": st.st_size}
    if all(doc["disks"].get(n) == v for n, v in new.items()):
        return
    doc["disks"].update(new)
    write_atomic(p, json.dumps(doc, indent=1, sort_keys=True) + "\n", stat.S_IMODE(os.stat(p).st_mode))


def record_state(gdir: Path, state: dict | None, n: str, sha: str) -> bool:
    """image-state's sha256 of disk N: SHA (generation and the rest kept).  Whether it changed."""
    if not state or state["sha256"].get(n) == sha:
        return False
    p = gdir / "image-state"
    state["sha256"][n] = sha
    write_atomic(p, json.dumps(state, indent=1) + "\n", stat.S_IMODE(os.stat(p).st_mode))
    return True


def follow_sidecar(gdir: Path, n: str, olds: set[str], sha: str) -> bool:
    """GDIR/N.sha256 (sha256sum's line, as pclinuxos's build writes it) naming one of OLDS,
    the disk's bytes before: SHA, its mode kept.  One naming other bytes is left.  Whether
    it changed."""
    p = gdir / f"{n}.sha256"
    if p.is_symlink() or not p.is_file():
        return False
    try:
        text = p.read_text()
    except (OSError, UnicodeDecodeError):
        return False
    word = first_word(text)
    if not word or word == sha or word not in olds:
        return False
    write_atomic(p, text.replace(word, sha, 1), stat.S_IMODE(os.stat(p).st_mode))
    return True


def reencode_vms(cfg: Config, store: Store, guest: str, dry: bool, allow_stateless: bool,
                 would: frozenset = frozenset()) -> dict:
    """A full vms/GUEST whose version's objects are forms: each disk becomes a reflink of its
    form (proven by qemu-img compare first), image-state and image-stat.json following.
    {"guest","vid","result","disks","before","after"}; RESULT reencoded, already, recorded,
    would-reencode, link, stateless, not-stored, differs, object-raw, no-reflink or busy.  WOULD:
    objects a dry run's compress would make forms (counted as forms here)."""
    gdir = cfg.vms / guest
    res = {"guest": guest, "vid": None, "result": None, "disks": [], "before": 0, "after": 0}

    def done(result: str, why: str | None = None) -> dict:
        res["result"] = result
        if why:
            res["why"] = why
        return res
    if gdir.is_symlink() or not gdir.is_dir():
        return done("link")
    state = read_state(gdir)
    if not state and not allow_stateless:
        return done("stateless", "no image-state: t2's img: key is its bytes (compress --stateless)")
    got = share_version(store, guest, gdir)
    if not got:
        return done("not-stored")
    res["vid"], m = got
    if any(len(d["chain"]) != 1 for d in m["disks"]):
        return done("differs", "a chain (M2)")
    want = {d["name"]: d["chain"][0] for d in m["disks"]}
    with contextlib.ExitStack() as stack:
        try:
            busy = guest_busy(stack, cfg, [(guest, gdir)])
        except Busy as e:
            return done("busy", str(e))
        state = read_state(gdir)               # again, under the locks
        disks = [n for n, _ in guest_disks(gdir)]
        held = [n for n in disks if qemu_holds(gdir / n)]
        if busy or held:
            return done("busy", ", ".join(busy + held))
        if sorted(disks) != sorted(want):
            return done("differs", f"disks {sorted(disks)}, {res['vid']} has {sorted(want)}")
        stat_rec = {}
        with contextlib.suppress(OSError, ValueError):
            sr = json.loads((gdir / "image-stat.json").read_text())
            if state and sr.get("generation") == state["generation"]:
                stat_rec = sr.get("disks") or {}
        results = []
        for n in disks:
            obj, dst = store.obj(want[n]), gdir / n
            d = {"name": n, "object": want[n], "before": allocated(dst)}
            res["disks"].append(d)
            res["before"] += d["before"]
            if not obj.is_file():
                raise StoreError(f"{guest}: {res['vid']}'s object {want[n]} is missing here")
            if not is_form(store, want[n]):
                d["result"] = "would-reencode" if dry and want[n] in would else "object-raw"
                d["after"] = d["before"]
                res["after"] += d["after"]
                results.append(d["result"])
                continue
            cur = bytes_sha(store, want[n])
            st = os.stat(dst)
            rec = stat_rec.get(n) or {}
            if state and state["sha256"].get(n) == cur and \
                    (rec.get("size"), rec.get("mtime_ns"), rec.get("inode")) == (st.st_size, st.st_mtime_ns, st.st_ino):
                h = cur                        # its merge record vouches for the bytes, as t2's does
            else:
                h = sha256_file(dst)
            if h == cur:
                # its bytes are the form's: share what isn't shared yet, and record them
                try:
                    left = unshared(dst, obj) if not dry and sys.platform.startswith("linux") else 0
                except OSError:                # no FIEMAP here (tmpfs): nothing to tell
                    left = 0
                if left:
                    fence = Fence(dst)
                    try:
                        dedupe(obj, dst)
                    finally:
                        fence.close()
                changed = not dry and record_state(gdir, state, n, cur)
                if changed:
                    write_stat(gdir, state, [n])
                if not dry:
                    follow_sidecar(gdir, n, {sha_of(want[n])}, cur)
                d["result"] = "recorded" if changed else "already"
            elif state and state["sha256"].get(n) != h:
                d["result"], d["why"] = "differs", (f"{n} isn't what image-state records ({h[:12]}, image-state "
                                                    f"says {str(state['sha256'].get(n))[:12]})")
            else:
                snap, why = snapshot_shape(dst)
                lay = qcow2_layout(obj)
                if why or [s["name"] for s in lay["snapshots"]] != ([snap["name"]] if snap else []):
                    d["result"], d["why"] = "differs", why or "its snapshots aren't the form's"
                elif dry:
                    d["result"] = "would-reencode"
                else:
                    d["result"] = replace_with_form(gdir, n, obj, snap)
                    if d["result"] == "reencoded":
                        record_state(gdir, state, n, cur)
                        write_stat(gdir, state, [n])
                        follow_sidecar(gdir, n, {h, sha_of(want[n])}, cur)
            d["after"] = allocated(dst)
            res["after"] += d["after"]
            results.append(d["result"])
        for r in ("differs", "no-reflink", "would-reencode", "reencoded", "recorded", "already", "object-raw"):
            if r in results:
                res["result"] = r
                break
        whys = [f"{d['name']}: {d['why']}" for d in res["disks"] if d.get("why")]
        if whys:
            res["why"] = "; ".join(whys)
        return res


def replace_with_form(gdir: Path, n: str, obj: Path, snap: dict | None) -> str:
    """vms/G/N becomes a reflink of OBJ (its form), by rename, once qemu-img compare proves the
    contents equal; mode and times kept.  "reencoded" or "no-reflink"; Mismatch stops the run."""
    dst = gdir / n
    tmp = gdir / f".vm-store-compress.{n}.{os.getpid()}.tmp"
    fence = Fence(dst)                         # no new QEMU writer meanwhile
    try:
        st, before = os.stat(dst), stat_key(dst)
        try:
            copy_file(obj, tmp, "reflink")
        except ReflinkFailed as e:
            say(f"{dst}: {e}: left as it is")
            return "no-reflink"
        os.chmod(tmp, stat.S_IMODE(st.st_mode))
        form_prove(dst, tmp, snap)
        os.utime(tmp, ns=(st.st_atime_ns, st.st_mtime_ns))
        fsync_file(tmp)
        if stat_key(dst) != before:
            raise Mismatch(f"{dst} changed while it was compared")
        os.rename(tmp, dst)
        fsync_dir(gdir)
        return "reencoded"
    finally:
        fence.close()
        with contextlib.suppress(FileNotFoundError):
            tmp.unlink()


def compress_context(cfg: Config, store: Store, a) -> dict:
    """What compress_object needs to know of the whole store: which versions use each object,
    which are a chain's, which a state-less guest's latest; on the mirror what Bigfoot holds;
    on a cache its sources."""
    users: dict[str, list[str]] = {}
    by_guest: dict[str, list[str]] = {}
    chained, stateless = set(), set()
    for g, v, m, _ in store.manifests():
        for d in m.get("disks", []):
            for o in d.get("chain", []):
                users.setdefault(o, []).append(f"{g}@{v}")
                if o not in by_guest.setdefault(g, []):
                    by_guest[g].append(o)
            if len(d.get("chain", [])) != 1:
                chained.update(d.get("chain", []))
    for gd in sorted(store.guests.iterdir()):
        try:
            cur = store.latest(gd.name)
        except StoreError:
            continue
        if cur and cur[0][0] == "i":
            got = store.manifest(gd.name, cur[0])
            for d in (got[0]["disks"] if got else []):
                stateless.update(d.get("chain", []))
    ctx = {"users": users, "by_guest": by_guest, "chained": chained, "stateless": stateless, "allow_stateless": a.stateless,
           "dry": a.dry_run, "pushed": None, "pushed_why": "", "srcs": []}
    if store.role == "mirror":
        try:
            bigfoot_gate(cfg, "compress", "not listing it", pool_only=True)
            ctx["pushed"] = bigfoot_listing(cfg)["objects"]
        except StoreError as e:
            ctx["pushed_why"] = f"can't tell whether Bigfoot holds it ({e})"
            say(f"compress: {ctx['pushed_why']}: no object is compressed in place")
    elif store.role == "cache":
        ctx["srcs"] = [s for s in cfg.sources if not (s.host is None and
                                                      os.path.realpath(s.path) == os.path.realpath(store.root))]
    return ctx


def guest_waits(cfg: Config, store: Store, guest: str, ctx: dict) -> str | None:
    """Why GUEST's objects wait, on a root with its full vms/GUEST (Chopin), or None.  Its
    versions' objects and vms/GUEST share most of their blocks (publish reflinks them from
    vms/G, vm-update rewrites only some clusters), so a form made of one of them while
    another stays raw frees nothing and adds the form: they go together or not at all.
    Found on Chopin 2026-11-30: pop24's, zorin18's, haiku6's, alpine324's and void-musl's
    older objects, compressed while their newer ones waited for push, took 10.7 GiB more."""
    gdir = cfg.vms / guest
    state = read_state(gdir)
    if not state and not ctx["allow_stateless"]:
        return "vms/ is state-less (compress --stateless)"
    if not share_version(store, guest, gdir):
        return "vms/'s generation isn't stored: publish it first"
    for o in ctx["by_guest"].get(guest, []):
        p = store.obj(o)
        if not o.endswith(".qcow2") or not p.is_file() or is_form(store, o):
            continue
        if o in ctx["stateless"] and not ctx["allow_stateless"]:
            return f"{o[:19]}… is a state-less guest's latest (compress --stateless)"
        if store.role == "mirror" and (ctx["pushed"] or {}).get(o) != os.path.getsize(p):
            return f"{o[:19]}… isn't on Bigfoot yet: push, then compress again"
    return None


def cmd_compress(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if store.role == "master":
        raise StoreError("compress doesn't run on the master (Bigfoot)")
    if a.all == bool(a.guests):
        raise Usage("compress GUEST... | --all")
    for g in a.guests:
        if not GUEST_RE.fullmatch(g):
            raise Usage(f"not a guest name: {g!r}")
    if not form_tools():
        raise StoreError("compress needs qemu-img")
    ctx = compress_context(cfg, store, a)
    stored = sorted(p.name for p in store.guests.iterdir() if p.is_dir())
    full = sorted(e.name for e in os.scandir(cfg.vms) if e.is_dir(follow_symlinks=False)
                  and GUEST_RE.fullmatch(e.name)) if cfg.vms.is_dir() and store.role != "cache" else []
    guests = a.guests or sorted(set(stored) | set(full))
    objects, vms, seen, rc = [], [], set(), 0
    stop = None
    for g in guests:
        try:
            waits = guest_waits(cfg, store, g, ctx) if g in full else None
        except StoreError as e:
            waits = str(e)
        for o in ctx["by_guest"].get(g, []):
            if o in seen:
                continue
            seen.add(o)
            try:
                if waits and o.endswith(".qcow2") and store.obj(o).is_file() and not is_form(store, o):
                    r = {"object": o, "result": "waits", "why": waits, "versions": ctx["users"].get(o, []),
                         "before": allocated(store.obj(o)), "after": allocated(store.obj(o))}
                else:
                    r = compress_object(cfg, store, o, ctx)
            except Mismatch as e:
                stop = f"{o}: MISMATCH: {e}"
                objects.append({"object": o, "result": "mismatch", "why": str(e)})
                rc = e.rc
                break
            except StoreError as e:
                say(f"{o}: {e}")
                objects.append({"object": o, "result": "error", "why": str(e)})
                rc = max(rc, 1)
                continue
            objects.append(r)
            if r["result"] in ("busy", "unpushed", "waits") and rc == 0:
                rc = 3
            if r["result"] == "no-room" and rc in (0, 3):
                rc = 4
            if not a.json and r["result"] != "absent":
                print(f"object {o[:23]}… {r['result']} {gib(r['before'])} -> {gib(r['after'])}"
                      + (f" ({r['why']})" if r.get("why") else "") + f"  {g}")
        if stop:
            break
        if g in full:
            try:
                r = reencode_vms(cfg, store, g, a.dry_run, a.stateless,
                                 frozenset(o["object"] for o in objects if o["result"] == "would-compress"))
            except Mismatch as e:
                stop = f"vms/{g}: MISMATCH: {e}"
                vms.append({"guest": g, "result": "mismatch", "why": str(e)})
                rc = e.rc
                break
            except StoreError as e:
                say(f"vms/{g}: {e}")
                vms.append({"guest": g, "result": "error", "why": str(e)})
                rc = max(rc, 1)
                continue
            vms.append(r)
            if r["result"] == "busy" and rc == 0:
                rc = 3
            if not a.json:
                print(f"vms {g} {r['vid'] or '-'} {r['result']} {gib(r['before'])} -> {gib(r['after'])}"
                      + (f" ({r['why']})" if r.get("why") else ""))
    if stop:
        say(f"{stop}; stopping (nothing of it was replaced)")
    freed = sum(r.get("before", 0) - r.get("after", 0) for r in objects + vms)
    if a.json:
        print(json.dumps({"objects": objects, "vms": vms, "allocated_freed": freed}, indent=1))
    else:
        n = sum(r["result"] in ("compressed", "would-compress") for r in objects)
        v = sum(r["result"] in ("reencoded", "would-reencode") for r in vms)
        say(f"{'would compress' if a.dry_run else 'compressed'} {n} object(s), {'would re-encode' if a.dry_run else 're-encoded'} "
            f"{v} vms/ guest(s); allocated {gib(freed)} less (blocks vms/ and the objects share count in each)")
    return rc


# --- the farm: every cache host's vms/, from the mirror ------------------------------

def latest_vid(store: Store, guest: str) -> str | None:
    try:
        return (store.latest(guest) or (None,))[0]
    except StoreError:
        return None


def published(store: Store) -> dict[str, str]:
    """{GUEST: its latest VID} of every guest with a latest here."""
    out = {}
    for p in sorted(store.guests.iterdir()):
        if (p / "latest").is_file():
            vid = latest_vid(store, p.name)
            if vid:
                out[p.name] = vid
            else:
                say(f"warning: {p / 'latest'} is not a latest line; {p.name} left out")
    return out


class CacheHost(tuple):
    """A cache host: the pair (NAME, SSH), as callers unpack it, and .skip: the guests it
    never links (its hosts.json row's cache_skip; none for a VM_STORE_CACHE_HOSTS token)."""

    def __new__(cls, name: str, ssh: str, skip=()):
        h = super().__new__(cls, (name, ssh))
        h.skip = frozenset(skip)
        return h


def cache_skip_of(h) -> frozenset:
    """A host's cache_skip (a plain (NAME, SSH) pair has none)."""
    return getattr(h, "skip", frozenset())


def cache_hosts(cfg: Config) -> list[CacheHost]:
    """The cache hosts relink-caches and status --farm reach, as (NAME, SSH): VM_STORE_CACHE_HOSTS
    (NAME=SSH tokens; "" is none), else hosts.json's enabled amd64 hosts with the cache role.
    store.json still says what a root is: link refuses on any other root.  Never Bigfoot, by
    name or by its ssh target, whatever the table says: only push talks to it (D2).  Each
    carries its row's cache_skip (CacheHost.skip): guests relink never links there."""
    spec = cfg.env.get("VM_STORE_CACHE_HOSTS")
    rows = []
    if spec is not None:
        for tok in spec.split():
            name, eq, ssh = tok.partition("=")
            if not eq or not ssh or not GUEST_RE.fullmatch(name):
                raise Usage(f"VM_STORE_CACHE_HOSTS takes NAME=SSH tokens (cage=m@cage.local), not {tok!r}")
            rows.append(CacheHost(name, ssh))
    else:
        try:
            table = json.loads(HOSTS_JSON.read_text())
        except FileNotFoundError:
            raise StoreError(f"no {HOSTS_JSON} to take the cache hosts from (or set VM_STORE_CACHE_HOSTS)")
        except (OSError, ValueError) as e:
            raise StoreError(f"{HOSTS_JSON}: can't read the cache hosts from it ({e}); "
                             f"fix it or set VM_STORE_CACHE_HOSTS")
        hosts = table.get("hosts") if isinstance(table, dict) else None
        if not isinstance(hosts, list):
            raise StoreError(f"{HOSTS_JSON} has no hosts list (or set VM_STORE_CACHE_HOSTS)")
        for h in hosts:
            if not isinstance(h, dict) or h.get("enabled") is not True or (h.get("arch") or "amd64") != "amd64" \
                    or "cache" not in (h.get("roles") or []):
                continue
            name, ssh = h.get("name"), h.get("ssh")
            if not isinstance(name, str) or not GUEST_RE.fullmatch(name) or not isinstance(ssh, str) or not ssh:
                raise StoreError(f"{HOSTS_JSON}: a cache host's row lacks a name or ssh target: {h}")
            skip = h.get("cache_skip")
            skip = [] if skip is None else skip    # absent or null: none
            if not isinstance(skip, list) or not all(isinstance(g, str) and GUEST_RE.fullmatch(g) for g in skip):
                raise StoreError(f"{HOSTS_JSON}: {name}'s cache_skip is not a list of guest names: {skip!r}")
            rows.append(CacheHost(name, ssh, skip))
    bf = {t.rpartition("@")[2] for t in (cfg.bf_host, DEFAULT_BF_HOST) if t}
    out: list[CacheHost] = []
    for h in rows:
        name, ssh = h
        if name.lower() == "bigfoot" or ssh in (cfg.bf_host, DEFAULT_BF_HOST) or ssh.rpartition("@")[2] in bf:
            say(f"warning: {name}={ssh} is Bigfoot, which only push talks to; left out")
        elif name not in dict(out):
            out.append(h)
    return out


def pick_hosts(cfg: Config, want: list[str]) -> list[CacheHost]:
    """cache_hosts, only those --hosts names (repeatable, or comma-separated)."""
    hosts = cache_hosts(cfg)
    names = [n for v in want for n in v.replace(",", " ").split()]
    if not names:
        return hosts
    unknown = [n for n in names if n not in dict(hosts)]
    if unknown:
        raise Usage(f"not a cache host: {' '.join(unknown)} (the cache hosts: {' '.join(dict(hosts)) or 'none'})")
    return [h for h in hosts if h[0] in names]


class Remotes:
    """A farm run's ssh children, so that an interrupt stops every one of them."""

    def __init__(self):
        self.procs: list[subprocess.Popen] = []
        self.mu = threading.Lock()

    def add(self, p: subprocess.Popen) -> None:
        with self.mu:
            self.procs.append(p)

    def stop(self) -> None:
        with self.mu:
            live = [p for p in self.procs if p.poll() is None]
        for p in live:
            p.terminate()
        for p in live:
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()


def run_lines(host: str | None, script: str, args: dict, timeout: int, label: str,
              remotes: Remotes | None = None, env: dict | None = None) -> tuple[int | None, list[str]]:
    """SCRIPT with python3 on HOST (None or "": here), ARGS as its ARGS, as remote_py runs it,
    but line by line: each line of its output (ssh's own messages too) as it comes, echoed to
    stderr as `[LABEL] ...` (all but the @@ markers).  Returns (exit status, the lines), or
    (None, the lines) once TIMEOUT seconds went by first: it is stopped then."""
    text = f"ARGS = {json.dumps(args)!r}\nimport json as _j\nARGS = _j.loads(ARGS)\n{script}"
    cmd = ["ssh", *SSH_OPTS, host, "python3 -"] if host else [sys.executable, "-"]
    try:
        p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             text=True, errors="replace", env=env)
    except OSError as e:
        raise StoreError(f"{cmd[0]}: {e}")
    if remotes:
        remotes.add(p)
    lines: list[str] = []

    def read() -> None:
        for line in p.stdout:
            line = line.rstrip("\n")
            lines.append(line)
            if not line.startswith("@@"):
                say(f"[{label}] {line.removeprefix('vm-store: ')}")

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    try:
        p.stdin.write(text)
        p.stdin.close()
    except OSError:                            # it died at once (ssh couldn't connect): its exit says why
        pass
    try:
        rc = p.wait(timeout)
    except subprocess.TimeoutExpired:
        rc = None
        p.terminate()
        try:
            p.wait(10)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
    finally:
        if p.poll() is None:                   # an interrupt
            p.kill()
    reader.join(10)
    return rc, list(lines)


# A cache host's side of relink-caches: its own `vm-store link` (ARGS vm_store, ~ expanded
# there) for each guest, one at a time, under one ssh.  Each guest's output (link's stdout
# and stderr) comes between "@@begin G" and "@@rc G N".  EXISTING: only a vms/G that is a
# link into a store's live/G/VID (link --all's kind); any other is "@@skip G".
RELINK_PY = r"""
import os, re, subprocess, sys
vs = os.path.expanduser(ARGS["vm_store"])
vms = os.path.join(os.environ.get("BKO_WORK") or os.path.expanduser("~/backotter-work"), "vms")
vid_re = re.compile(r"[gi][0-9a-f]{16}")
def out(s):
    sys.stdout.write(s + "\n")
    sys.stdout.flush()
def ours(g):
    p = os.path.join(vms, g)
    if not os.path.islink(p):
        return False
    seg = os.path.realpath(p).split(os.sep)
    return any(seg[i] == "live" and seg[i + 1] == g and vid_re.fullmatch(seg[i + 2]) for i in range(len(seg) - 2))
if not os.access(vs, os.X_OK):
    out("@@host there is no " + vs)
    sys.exit(0)
def folder_vid(g):
    p = os.path.join(vms, g)
    if os.path.islink(p) or not os.path.isdir(p):
        return None
    try:
        import json
        gen = str(json.load(open(os.path.join(p, "image-state"))).get("generation") or "")
    except (OSError, ValueError):
        return None
    return "g" + gen[:16] if re.fullmatch(r"[0-9a-f]{64}", gen) else None
env = dict(os.environ, VM_STORE_LINK_PRUNE="0")   # each link's own prune: once below instead
linked = False
for g in ARGS["guests"]:
    fv = folder_vid(g)
    if fv is not None and fv == ARGS.get("latest", {}).get(g):
        out("@@folder %s %s" % (g, fv))       # a full folder already at the latest: link would refuse it
        continue
    if ARGS["existing"] and not ours(g):
        out("@@skip " + g)
        continue
    out("@@begin " + g)
    p = subprocess.Popen([vs, "link"] + ARGS["flags"] + [g], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, env=env)
    for line in p.stdout:
        out(line.decode("utf-8", "replace").rstrip("\n"))
    rc = p.wait()
    linked = linked or rc == 0
    out("@@rc %s %d" % (g, rc))
if linked and "--dry-run" not in ARGS["flags"]:
    # Retention once for the host, after every link: one in_use scan, not one per guest.
    out("@@prune")
    p = subprocess.Popen([vs, "gc", "--prune-only"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT)
    for line in p.stdout:
        out(line.decode("utf-8", "replace").rstrip("\n"))
    out("@@prune-rc %d" % p.wait())
out("@@end")
"""

# A guest's relink, by what it ended as: its exit status's share of relink-caches' own.
RELINK_RC = {"linked": 0, "already": 0, "would-link": 0, "skipped": 0, "busy": 3, "down": 3, "no-room": 4,
             "refused": 1, "failed": 1}
RELINK_ORDER = ["linked", "would-link", "already", "skipped", "busy", "down", "old", "no-room", "refused", "failed"]


def link_result(guest: str, rc: int, seg: list[str], latest: str | None, offline: bool, dry: bool) -> dict:
    """What one remote `vm-store link GUEST` came to, from its exit status and its output."""
    msgs = [x.removeprefix("vm-store: ") for x in seg if x.startswith("vm-store: ")]
    reason = msgs[-1] if msgs else f"exit status {rc}"
    while reason.startswith(guest + ": "):     # cmd_link's "REF: ", and Busy's own "G: "
        reason = reason[len(guest) + 2:]
    vid = next((w[1] for w in map(str.split, seg) if len(w) == 2 and w[0] == guest and VID_RE.fullmatch(w[1])), None)
    if rc == 0 and vid:
        if latest and vid != latest:
            # It used a version it holds: Chopin didn't answer it, or --offline said so.
            return {"status": "old", "rc": 3 if offline else 1, "vid": vid,
                    "reason": f"links {vid}, not the latest {latest}" + (" (--offline)" if offline else
                                                                         f" ({reason})" if msgs else "")}
        if any("already links to" in m for m in msgs):
            return {"status": "already", "rc": 0, "vid": vid}
        return {"status": "would-link" if dry else "linked", "rc": 0, "vid": vid}
    if rc == 3:
        status = "busy"
    elif rc == 4:
        status = "no-room"
    elif rc == 1 and any("is not a link (a full guest folder)" in m for m in msgs):
        status, reason = "refused", f"a full folder ({reason})"
    elif rc == 1 and any("link replaces only its own kind of link" in m for m in msgs):
        status, reason = "refused", f"a foreign link ({reason})"
    elif rc == 1 and any("link runs on a cache" in m for m in msgs):
        status = "refused"
    else:
        status = "failed"
    return {"status": status, "rc": RELINK_RC[status], "vid": None, "reason": reason}


def parse_relink(guests: list[str], rc: int | None, lines: list[str], latest: dict[str, str | None],
                 offline: bool, dry: bool, timeout: int) -> dict:
    """One host's RELINK_PY output: {"state": ok|down|failed, "reason", "guests": {G: result}}.
    A guest it didn't finish is down when ssh was (exit 255, or the timeout), else failed."""
    res: dict[str, dict] = {}
    cur, seg, pre, host_err = None, [], [], None
    for line in lines:
        if line.startswith("@@begin "):
            cur, seg = line[8:], []
        elif line.startswith("@@rc ") and len(line.split()) == 3:
            _, g, n = line.split()
            if g in latest:
                res[g] = link_result(g, int(n), seg, latest[g], offline, dry)
            cur = None
        elif line.startswith("@@skip "):
            res[line[7:]] = {"status": "skipped", "rc": 0, "vid": None, "reason": "not a store link there"}
        elif line.startswith("@@folder ") and len(line.split()) == 3:
            _, g, v = line.split()
            res[g] = {"status": "already", "rc": 0, "vid": v, "reason": "a full folder at the latest"}
        elif line.startswith("@@host "):
            host_err = line[7:]
        elif line.startswith("@@"):
            pass
        elif cur is not None:
            seg.append(line)
        else:
            pre.append(line)
    down = rc is None or rc == 255
    last = (seg if cur is not None else []) + pre
    if rc is None:
        reason = f"no answer in {timeout} s (VM_STORE_RELINK_TIMEOUT); stopped"
    elif host_err:
        reason = host_err
    else:
        reason = (last[-1].removeprefix("vm-store: ") if last else f"exit status {rc}")
    state = "down" if down else "ok"
    for g in guests:
        if g not in res:
            res[g] = {"status": "down" if down else "failed", "rc": 3 if down else 1, "vid": None, "reason": reason}
            if not down:
                state = "failed"
    return {"state": state, "reason": None if state == "ok" and not down else reason, "guests": res}


CACHE_SKIP_REASON = "cache_skip in hosts.json"
CACHE_SKIP_NAMED = CACHE_SKIP_REASON + " (named, still skipped: take it out of cache_skip to link it there)"


def relink(cfg: Config, store: Store, guests: list[str], hosts: list[tuple[str, str]], existing: bool = False,
           offline: bool = False, dry: bool = False, remotes: Remotes | None = None,
           named: bool = False) -> list[dict]:
    """Each cache host's own `vm-store link` of GUESTS (EXISTING: only its store links), one
    ssh per host, the hosts at once.  A host's result: {"host", "ssh", "state", "reason",
    "guests": {G: {"status", "rc", "vid", "reason"}}} (parse_relink).  A guest in a host's
    cache_skip (CacheHost.skip) is never sent there: it is "skipped", rc 0, even when NAMED
    (relink-caches G...); a host left with no guest gets no ssh."""
    latest = {g: latest_vid(store, g) for g in guests}
    flags = (["--offline"] if offline else []) + (["--dry-run"] if dry else [])
    results: list[dict] = [{} for _ in hosts]
    remotes = remotes or Remotes()
    why_skip = CACHE_SKIP_NAMED if named else CACHE_SKIP_REASON

    def one(i: int, host: tuple[str, str]) -> None:
        name, ssh = host
        skip = cache_skip_of(host)
        todo = [g for g in guests if g not in skip]
        skipped = {g: {"status": "skipped", "rc": 0, "vid": None, "reason": why_skip} for g in guests if g in skip}
        args = {"guests": todo, "existing": existing, "flags": flags, "vm_store": REMOTE_VM_STORE,
                "latest": {g: latest[g] for g in todo if latest[g]}}
        if not todo:
            got = {"state": "ok", "reason": None, "guests": {}}
        else:
            try:
                rc, lines = run_lines(ssh, RELINK_PY, args, cfg.relink_timeout, name, remotes)
                got = parse_relink(todo, rc, lines, {g: latest[g] for g in todo}, offline, dry, cfg.relink_timeout)
            except Exception as e:             # this host's: the others go on
                got = {"state": "failed", "reason": str(e),
                       "guests": {g: {"status": "failed", "rc": 1, "vid": None, "reason": str(e)} for g in todo}}
        got["guests"].update(skipped)
        results[i] = {"host": name, "ssh": ssh, **got}

    threads = [threading.Thread(target=one, args=(i, h), daemon=True) for i, h in enumerate(hosts)]
    try:
        for t in threads:
            t.start()
        for t in threads:
            t.join()
    finally:
        remotes.stop()
    return results


def relink_rc(results: list[dict]) -> int:
    rcs = [r["rc"] for h in results for r in h["guests"].values()]
    return next((c for c in (1, 4, 3, 2) if c in rcs), 0)


def relink_report(results: list[dict]) -> list[str]:
    """A line per host (its guests counted by how they ended), then a line per guest of it
    that isn't on the latest, or that was named but is in the host's cache_skip; a host down
    for all its guests (but those of its cache_skip) is one line."""
    if not results:
        return ["no cache hosts"]
    out = []
    for h in results:
        rs = h["guests"]
        n = {s: sum(1 for r in rs.values() if r["status"] == s) for s in RELINK_ORDER}
        cskip = sum(1 for r in rs.values() if r["status"] == "skipped"
                    and r.get("reason") in (CACHE_SKIP_REASON, CACHE_SKIP_NAMED))
        if h["state"] == "down" and n["down"] and n["down"] + cskip == len(rs):
            out.append(f"{h['host']}: down, {n['down']} guest(s) not linked"
                       + (f", {cskip} skipped (cache_skip)" if cskip else "") + f" ({h['reason']})")
            continue
        out.append(f"{h['host']}: " + (", ".join(f"{n[s]} {s}" for s in RELINK_ORDER if n[s]) or "no guests")
                   + (f" ({h['state']}: {h['reason']})" if h["state"] != "ok" else ""))
        for g in sorted(rs):
            r = rs[g]
            if r["rc"] or r.get("reason") == CACHE_SKIP_NAMED:
                out.append(f"  {g}: {r['status']}: {r['reason']}")
    return out


def cmd_relink_caches(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if store.role != "mirror":
        raise StoreError(f"relink-caches runs on the mirror (Chopin); {store.root} is a {store.role}")
    for g in a.guests:
        if not GUEST_RE.fullmatch(g):
            raise Usage(f"not a guest name: {g!r}")
    hosts = pick_hosts(cfg, a.hosts)
    pub = published(store)
    missing = [g for g in a.guests if g not in pub]
    if missing:
        raise StoreError(f"not published here: {' '.join(missing)}")
    ds = nonguests(store)
    named_ds = [g for g in dict.fromkeys(a.guests) if g in ds]
    if named_ds:
        raise StoreError(f"{' '.join(named_ds)}: {kind_label(ds[named_ds[0]])}, not a guest: "
                         f"relink-caches never links it")
    if ds and not a.guests:
        for k in sorted(set(ds.values())):
            say(f"skipping {' '.join(sorted(g for g in ds if ds[g] == k))}: {kind_label(k)}, not a guest (never linked)")
    guests = list(dict.fromkeys(a.guests)) or sorted(g for g in pub if g not in ds)
    if not hosts or not guests:
        say("no cache hosts" if not hosts else "no guest is published here")
        if a.json:
            print(json.dumps({"hosts": [], "rc": 0}, indent=1))
        return 0
    say(f"relinking {len(guests)} guest(s) on {' '.join(n for n, _ in hosts)}"
        + (" (only their store links)" if a.existing else ""))
    results = relink(cfg, store, guests, hosts, a.existing, a.offline, a.dry_run, named=bool(a.guests))
    rc = relink_rc(results)
    if a.json:
        print(json.dumps({"hosts": results, "rc": rc}, indent=1))
    else:
        for line in relink_report(results):
            print(line)
    return rc


# status --farm's look at a host's vms/ (ARGS vms, or $BKO_WORK/vms there, as its link): for each
# of ARGS guests, a link's target, realpath and its version's .vm-store.json; a folder's
# image-state generation.
FARM_PY = r"""
import os, sys
vms = ARGS["vms"] or os.path.join(os.environ.get("BKO_WORK") or os.path.expanduser("~/backotter-work"), "vms")
out = {"vms": vms, "entries": {}}
for g in ARGS["guests"]:
    p = os.path.join(vms, g)
    try:
        if os.path.islink(p):
            e = {"kind": "link", "target": os.readlink(p), "real": os.path.realpath(p), "exists": os.path.isdir(p),
                 "version": None}
            try:
                e["version"] = _j.load(open(os.path.join(p, ".vm-store.json"))).get("version")
            except (FileNotFoundError, NotADirectoryError):
                pass
            except (OSError, ValueError, AttributeError) as x:
                e["error"] = str(x)
        elif os.path.isdir(p):
            e = {"kind": "dir", "generation": None}
            try:
                e["generation"] = _j.load(open(os.path.join(p, "image-state"))).get("generation")
            except FileNotFoundError:
                pass
            except (OSError, ValueError, AttributeError) as x:
                e = {"kind": "unreadable", "error": "image-state: " + str(x)}
        elif os.path.lexists(p):
            e = {"kind": "other"}
        else:
            e = {"kind": "missing"}
    except OSError as x:
        e = {"kind": "unreadable", "error": str(x)}
    out["entries"][g] = e
_j.dump(out, sys.stdout)
"""

FARM_OK = ("current", "unknown", "skipped")    # not skew: on the latest, a folder that can't say, or cache_skip


def farm_cell(guest: str, e: dict, latest: str) -> tuple[str, str, str | None]:
    """A cache host's vms/GUEST (FARM_PY's entry) against LATEST: (state, label, VID).  A link
    by its realpath's live/GUEST/VID shape, as link_into reads it; a full folder by its
    image-state generation."""
    k = e.get("kind")
    if k == "missing":
        return "missing", "missing", None
    if k == "link":
        seg = str(e.get("real") or "").split("/")
        vid = next((seg[i + 2] for i in range(len(seg) - 2)
                    if seg[i] == "live" and seg[i + 1] == guest and VID_RE.fullmatch(seg[i + 2])), None)
        if vid is None:
            return "foreign", "foreign link", None
        if not e.get("exists"):
            return "dangling", f"dangling {vid}", vid
        if e.get("error"):
            return "unreadable", "unreadable", vid
        if e.get("version") != vid:
            return "broken", f"broken {vid}", vid       # no whole version there (.vm-store.json)
        return ("current", "ok", vid) if vid == latest else ("stale", vid, vid)
    if k == "dir":
        gen = e.get("generation")
        if not gen:
            return "unknown", "folder ?", None          # no image-state: its version is in its disks' sums
        vid = vid_of_generation(str(gen))
        return ("current", "ok folder", vid) if vid == latest else ("stale", f"folder {vid}", vid)
    if k == "unreadable":
        return "unreadable", "unreadable", None
    return "other", "not a folder", None


def mirror_cell(e: dict, latest: str) -> str:
    """The mirror's own vms/G against latest: informational (a guest updated since its publish)."""
    if e.get("kind") == "dir":
        gen = e.get("generation")
        if not gen:
            return "folder ?"
        vid = vid_of_generation(str(gen))
        return "ok" if vid == latest else f"unpublished {vid}"
    return {"missing": "missing", "link": "link", "unreadable": "unreadable"}.get(e.get("kind"), "not a folder")


def farm(cfg: Config, store: Store, hosts: list[tuple[str, str]]) -> dict:
    ds = nonguests(store)                      # a disk set or inputs is never in vms/: no cell, no skew
    pub = {g: v for g, v in published(store).items() if g not in ds}
    guests = sorted(pub)
    looks: dict[str, dict] = {}

    def one(name: str, ssh: str | None, vms: str | None) -> None:
        try:
            looks[name] = {"state": "ok", **remote_py(ssh, FARM_PY, {"vms": vms, "guests": guests})}
        except Unreachable as e:
            looks[name] = {"state": "down", "reason": str(e)}
        except (StoreError, ValueError) as e:
            looks[name] = {"state": "error", "reason": str(e)}

    threads = [threading.Thread(target=one, args=(n, s, None), daemon=True) for n, s in hosts]
    for t in threads:
        t.start()
    one("\0mirror", None, str(cfg.vms))
    for t in threads:
        t.join()
    me = looks.pop("\0mirror")
    out = {"latest": pub, "mirror": {"host": os.uname().nodename.split(".")[0], "vms": str(cfg.vms),
                                     "guests": {}}, "hosts": {}, "skew": 0, "skewed": {}, "down": {}}
    for g in guests:
        e = (me.get("entries") or {}).get(g) or {"kind": "unreadable"}
        out["mirror"]["guests"][g] = mirror_cell(e, pub[g]) if me["state"] == "ok" else me["state"]
    for host in hosts:
        name, skip = host[0], cache_skip_of(host)
        lk = looks[name]
        h = {"state": lk["state"], "reason": lk.get("reason"), "vms": lk.get("vms"), "guests": {}}
        if lk["state"] == "ok":
            for g in guests:
                state, label, vid = farm_cell(g, lk["entries"].get(g) or {"kind": "unreadable"}, pub[g])
                if state == "missing" and g in skip:
                    state, label = "skipped", "cache_skip"     # not linked there by design: no skew
                h["guests"][g] = {"state": state, "label": label, "vid": vid}
                if state not in FARM_OK:
                    out["skewed"].setdefault(name, []).append(g)
                    out["skew"] += 1
        else:
            out["down"][name] = f"{lk['state']}: {lk['reason']}"
        out["hosts"][name] = h
    return out


def cmd_status_farm(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if store.role != "mirror":
        raise StoreError(f"status --farm runs on the mirror (Chopin); {store.root} is a {store.role}")
    hosts = cache_hosts(cfg)
    f = farm(cfg, store, hosts)
    errors = any(h["state"] == "error" for h in f["hosts"].values())
    rc = 1 if f["skew"] or errors else 3 if f["down"] else 0
    if a.json:
        print(json.dumps({**f, "rc": rc}, indent=1))
        return rc
    me = f["mirror"]["host"]
    head = ["guest", "latest", me] + [n for n, _ in hosts]
    rows = [head]
    for g, vid in f["latest"].items():
        rows.append([g, vid, f["mirror"]["guests"][g]]
                    + [f["hosts"][n]["guests"][g]["label"] if f["hosts"][n]["state"] == "ok"
                       else f["hosts"][n]["state"] for n, _ in hosts])
    widths = [max(len(r[i]) for r in rows) for i in range(len(head))]
    for r in rows:
        print("  ".join(c.ljust(w) for c, w in zip(r, widths)).rstrip())
    for n, why in f["down"].items():
        print(f"down: {n} ({why})")
    parts = [f"{n}: " + ", ".join(f"{g} ({f['hosts'][n]['guests'][g]['label']})" for g in gs)
             for n, gs in f["skewed"].items()]
    print(f"skew: {f['skew']}" + (f"; {'; '.join(parts)}" if parts else ""))
    return rc


# --- gc ------------------------------------------------------------------------------

# Priv's look as root, run by `sudo -n python3 -I -c` with MODE PATH SKIP-JSON; read only.
# scan: walk PATH as the scan does (into mounts, not into linked dirs, not SKIP's trees or a
# store root's objects/) and follow each regular *.qcow2's backing chain; chain: PATH's
# chain alone; links: PATH's links, as the vms/ walk sees them.  Prints {"tops": [[top,
# [each backing, realpathed]]], "links": [[link, realpath]], "errors": [what root couldn't
# read either]}.  SIGALRM ends it after LIMIT seconds (sudo's child isn't ours to kill).
PRIV_HELPER = r'''
import json, os, signal, stat, struct, sys
mode, top, skip, limit = sys.argv[1], sys.argv[2], set(json.loads(sys.argv[3])), int(sys.argv[4])
signal.alarm(limit)
errors = []
def backing(p):
    with open(p, "rb") as f:
        h = f.read(104)
        if len(h) < 72 or h[:4] != b"QFI\xfb":
            return None
        _, off, n = struct.unpack(">IQI", h[4:20])
        if not (off and n):
            return None
        f.seek(off)
        return f.read(n).decode("utf-8", "replace")
def chain(cur):
    out, seen = [], set()
    for _ in range(32):
        try:
            b = backing(cur)
        except FileNotFoundError:
            break
        except OSError:
            errors.append(cur)
            break
        if not b or "://" in b or b.startswith("json:"):
            break
        nxt = os.path.realpath(os.path.join(os.path.dirname(cur), b))
        if nxt in seen:
            break
        seen.add(nxt)
        out.append(nxt)
        cur = nxt
    return out
def regular(p):
    try:
        return stat.S_ISREG(os.lstat(p).st_mode)
    except OSError:
        return False
res = {"tops": [], "links": [], "errors": errors}
if mode == "chain":
    res["tops"].append([top, chain(os.path.realpath(top))])
elif mode == "links" and os.path.islink(top):
    res["links"].append([top, os.path.realpath(top)])
else:
    for dp, dns, fns in os.walk(top, onerror=lambda e: errors.append(e.filename)):
        if mode == "scan":
            dns[:] = [d for d in dns if os.path.realpath(os.path.join(dp, d)) not in skip]
            if os.path.isfile(os.path.join(dp, "store.json")) and "objects" in dns:
                dns.remove("objects")
            for f in fns:
                p = os.path.join(dp, f)
                if f.endswith(".qcow2") and regular(p):
                    res["tops"].append([p, chain(p)])
        else:
            for f in fns + dns:
                p = os.path.join(dp, f)
                if os.path.islink(p):
                    res["links"].append([p, os.path.realpath(p)])
json.dump(res, sys.stdout)
'''


class Priv:
    """gc's read-only look as root at a path the overlay scan or the vms/ walk can't read
    (rule d): `sudo -n`, probed once per run (`sudo -n true`).  look() is None when that
    can't be done (VM_STORE_SUDO=0, root already, no sudo, a password needed, a timeout,
    a failed helper), and the path stays blind.  READ: the paths read this way."""

    def __init__(self, cfg: Config):
        self.on = cfg.sudo != "0"
        self.ok: bool | None = None
        self.read: set[str] = set()
        self.why = ""                          # why the last try didn't work

    def available(self) -> bool:
        if self.ok is None:
            self.ok = False
            if not self.on:
                self.why = "VM_STORE_SUDO=0"
            elif os.geteuid() == 0:
                self.why = "already root"
            elif not shutil.which("sudo"):
                self.why = "no sudo"
            else:
                try:
                    r = subprocess.run(["sudo", "-n", "true"], stdin=subprocess.DEVNULL, capture_output=True,
                                       text=True, timeout=PRIV_PROBE_TIMEOUT)
                    self.ok = r.returncode == 0
                    self.why = "" if self.ok else (r.stderr.strip().splitlines() or [f"exit {r.returncode}"])[-1]
                except subprocess.TimeoutExpired:
                    self.why = f"sudo -n true took over {PRIV_PROBE_TIMEOUT}s"
                except OSError as e:
                    self.why = f"sudo: {e.strerror}"
        return self.ok

    def look(self, mode: str, path: str, skip=()) -> dict | None:
        if not self.available():
            return None
        try:
            r = subprocess.run(["sudo", "-n", sys.executable, "-I", "-c", PRIV_HELPER, mode, path,
                                json.dumps(sorted(skip)), str(PRIV_TIMEOUT)],
                               stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=PRIV_TIMEOUT + 5)
        except subprocess.TimeoutExpired:
            self.why = f"sudo -n look at {path} took over {PRIV_TIMEOUT}s"
            return None
        except OSError as e:
            self.why = f"sudo: {e.strerror}"
            return None
        try:
            got = json.loads(r.stdout) if r.returncode == 0 else None
        except ValueError:
            got = None
        if not isinstance(got, dict) or not all(isinstance(got.get(k), list) for k in ("tops", "links", "errors")):
            self.why = (r.stderr.strip().splitlines() or [f"sudo -n look at {path}: exit {r.returncode}"])[-1]
            return None
        if path not in got["errors"]:
            self.read.add(path)
        return got


def os_tree(d: str) -> bool:
    """D is the root of an installed OS tree (a chroot, an unpacked image): etc/os-release
    (or usr/lib/os-release) and a usr/ dir."""
    return os.path.isdir(os.path.join(d, "usr")) and any(
        os.path.lexists(os.path.join(d, r)) for r in ("etc/os-release", "usr/lib/os-release"))


def scan_overlays(cfg: Config, store: Store, os_dirs: list[str] | None = None) -> tuple[dict[str, str], list[str]]:
    """Rule b: {object: an overlay that has it in its backing chain}, and the dirs and
    images the scan couldn't read (rule d).  VM_STORE_SCAN_SKIP's trees are not walked.  A
    dir it can't read inside an OS tree (os_tree: a chroot's root-owned 0700 dirs) is the
    OS's own, not a place an overlay is made, so it is not blind: it goes to OS_DIRS
    instead.  An unreadable *.qcow2 is blind wherever it is.  What it would call blind it
    first reads as root (cfg.priv: sudo -n), when it can; what that finds counts as rule b."""
    objects_real = os.path.realpath(store.objects)
    skip = {os.path.realpath(d) for d in cfg.scan_skip}
    refs: dict[str, str] = {}
    blind: list[str] = []
    roots: list[str] = []                      # the OS trees met so far (walk is top-down)

    def in_os_tree(p: str) -> bool:
        return any(p.startswith(r + os.sep) for r in roots)

    def found(top: str, chain: list[str]) -> None:
        for nxt in chain:
            if os.path.dirname(nxt) == objects_real and OBJ_RE.fullmatch(os.path.basename(nxt)):
                refs.setdefault(os.path.basename(nxt), top)

    def priv_look(mode: str, path: str, top: str | None = None) -> bool:
        """PATH (a dir, or one link of TOP's chain) read as root; False: still blind."""
        got = cfg.priv.look(mode, path, skip)
        if got is None:
            return False
        for t, chain in got["tops"]:
            found(top or t, chain)
        blind.extend(got["errors"])
        return True

    def unreadable(e: OSError) -> None:
        if in_os_tree(e.filename):
            if os_dirs is not None:
                os_dirs.append(e.filename)
        elif not priv_look("scan", e.filename):
            blind.append(e.filename)

    for top in cfg.scan:
        if not os.path.isdir(top) or os.path.realpath(top) in skip:
            continue
        for dp, dns, fns in os.walk(top, onerror=unreadable):
            if skip:
                dns[:] = [d for d in dns if os.path.realpath(os.path.join(dp, d)) not in skip]
            if not in_os_tree(dp) and os_tree(dp):
                roots.append(dp)
            # Not the store roots' own objects/ (any root: they hold no overlays of ours).
            if os.path.isfile(os.path.join(dp, "store.json")) and "objects" in dns:
                dns.remove("objects")
            for f in fns:
                if not f.endswith(".qcow2"):
                    continue
                p = os.path.join(dp, f)
                if os.path.islink(p):
                    continue
                cur, seen = p, set()
                for _ in range(32):
                    try:
                        h = qcow2_header(cur, strict=True)
                    except FileNotFoundError:
                        break                  # gone meanwhile, or a dangling backing: not ours
                    except OSError:
                        # Unreadable (a root vm-run's 0600 mktemp overlay): it may sit on any
                        # object, so this scan is blind (rule d), not "no backing", unless
                        # root can read the rest of the chain.
                        if not priv_look("chain", cur, p):
                            blind.append(cur)
                        break
                    b = h["backing"] if h else None
                    if not b:
                        break
                    if "://" in b or b.startswith("json:"):
                        break
                    nxt = os.path.realpath(os.path.join(os.path.dirname(cur), b))
                    if nxt in seen:
                        break
                    seen.add(nxt)
                    found(p, [nxt])
                    cur = nxt
    return refs, blind


def vms_links(cfg: Config, store: Store) -> tuple[dict[tuple[str, str], str], dict[str, str], list[str]]:
    """Rule f: what $BKO_WORK/vms/ uses of this store.  ({(G, VID): the vms/ entry whose
    link resolves into live/G/VID}, {object: the vms/ file whose link resolves to it},
    the paths it couldn't read).  A vms/G link (link's, or made by hand) and links inside
    a real vms/G both count; a dangling one too, so its version is never the one gc takes.
    An unreadable dir (a sudo compare.py's 0700 one) may hide a link: rule d, as the scan's,
    unless root can read it (cfg.priv: sudo -n)."""
    live_real, objects_real = os.path.realpath(store.live), os.path.realpath(store.objects)
    versions: dict[tuple[str, str], str] = {}
    objs: dict[str, str] = {}
    blind: list[str] = []

    def note(p: str, real: str | None = None) -> None:
        real = real or os.path.realpath(p)
        if os.path.dirname(real) == objects_real and OBJ_RE.fullmatch(os.path.basename(real)):
            objs.setdefault(os.path.basename(real), p)
            return
        rel = os.path.relpath(real, live_real).split(os.sep)
        if len(rel) >= 2 and rel[0] not in ("..", ".") and VID_RE.fullmatch(rel[1]):
            versions.setdefault((rel[0], rel[1]), p)

    vms = str(cfg.vms)

    def unreadable(path: str) -> None:
        got = cfg.priv.look("links", path)
        if got is None:
            blind.append(path)
            return
        for p, real in got["links"]:
            if not (os.path.dirname(p) == vms and LINK_TMP_RE.fullmatch(os.path.basename(p))):
                note(p, real)
        blind.extend(got["errors"])

    try:
        entries = sorted(os.scandir(cfg.vms), key=lambda e: e.name)
    except (FileNotFoundError, NotADirectoryError):
        return versions, objs, blind
    except OSError:
        unreadable(vms)
        return versions, objs, blind
    for e in entries:
        if LINK_TMP_RE.fullmatch(e.name):
            continue                           # link's own, renamed over vms/G under lock or stale
        try:
            link, real_dir = e.is_symlink(), e.is_dir(follow_symlinks=False)
        except OSError:
            unreadable(e.path)
            continue
        if link:
            note(e.path)
        elif real_dir:
            # Not into linked dirs, but each link counts.
            for dp, dns, fns in os.walk(e.path, onerror=lambda err: unreadable(err.filename)):
                for f in fns + dns:
                    p = os.path.join(dp, f)
                    try:
                        if stat.S_ISLNK(os.lstat(p).st_mode):
                            note(p)
                    except FileNotFoundError:
                        pass                   # gone meanwhile
                    except OSError:
                        # Listed but not searchable (mode r--): root reads DP as a whole, once.
                        if not cfg.priv.available():
                            blind.append(p)
                            continue
                        unreadable(dp)
                        dns[:] = []
                        break
    return versions, objs, blind


def version_objects(store: Store, guest: str, vid: str) -> list[str]:
    """The objects of GUEST@VID: by its manifest, else by live/G/VID's own links."""
    got = store.manifest(guest, vid)
    if got:
        return manifest_objects(got[0])
    leaf = store.live / guest / vid / guest
    return [os.path.basename(os.readlink(p)) for p in leaf.glob("**/*") if p.is_symlink()]


def in_use(cfg: Config, store: Store, protect: set[str] = frozenset(),
           os_dirs: list[str] | None = None) -> tuple[dict[str, str], list[str]]:
    """{object: why it is kept} by rules a-f, and what the overlay scan or the vms/ walk
    couldn't read (rule d).  OS_DIRS gets the scan's unreadable dirs inside OS trees."""
    names = store.object_names()
    why: dict[str, str] = {}
    for n in names:
        if qemu_holds(store.obj(n)):
            why[n] = "qemu lock"
    present0 = set(names)
    # An inputs version's live copies are inodes of their own (reflinks): a QEMU reading one (a
    # cdrom) locks that copy, not the object, so each copy is asked (iso-store.md 1.7).
    for gd in store.live.iterdir() if store.live.is_dir() else []:
        if not gd.name.startswith(INPUTS_PREFIX) or not gd.is_dir():
            continue
        for vd in gd.iterdir():
            if not VID_RE.fullmatch(vd.name):
                continue
            hit = next((os.path.join(dp, f) for dp, _, fns in os.walk(vd / gd.name) for f in sorted(fns)
                        if f != ".vm-store.json" and qemu_holds(os.path.join(dp, f))), None)
            if hit:
                for o in version_objects(store, gd.name, vd.name):
                    if o in present0:
                        why.setdefault(o, f"qemu lock on {hit}")
    refs, blind = scan_overlays(cfg, store, os_dirs)
    for n, p in refs.items():
        why.setdefault(n, f"overlay {p}")
    present = set(names)
    linked, linked_objs, vms_blind = vms_links(cfg, store)
    blind = blind + vms_blind                  # rule d: a hidden link may use any object
    for o, p in linked_objs.items():                   # rule f, a disk linked by hand: as an overlay's
        if o in present:
            why.setdefault(o, f"linked from {p}")
    age = BLIND_AGE if blind else cfg.min_age
    now = time.time()
    # Kind inputs on the mirror: their stamps are retention's (VM_STORE_INPUTS_HOT, under
    # inputs_cap), not this rule's.  A hold keeps its version whole on every root.
    skip = inputs_objects(store) if store.role == "mirror" else set()
    for (g, v), toks in live_holds(store).items():
        for o in version_objects(store, g, v):
            if o in present:
                why.setdefault(o, f"held by {toks[0]} ({g}@{v})")
    for n in names:
        if n in skip:
            continue
        t = store.stamp_time(n)
        if now - t < age:
            why.setdefault(n, f"used {(now - t) / 3600:.0f}h ago" + (" (7-day age: unreadable scan dirs)" if blind else ""))
    for n in protect:                          # ensure's set(objs): its whole version
        why.setdefault(n, "this ensure's version")
    # Rule e: a version in use is kept whole, chains and all.  It is in use through an object
    # of its own: one in no other manifest (its top disk, as a rule).  An object several
    # versions share (a sidecar .file such as the OVMF vars, alike across many guests) that
    # is in use keeps itself only: were it to keep each version that lists it, one overlay
    # would keep every version linked to it through a shared object, and the next version
    # theirs (the cascade of 2026-11-25: nothing evictable).  Safe: an overlay keeps its
    # whole backing chain already (rule b), shared base disks too.  Only an object of one
    # version can keep a version, and rule e's own marks keep no other version (a shared
    # one keeps none; one of its own is in no other version), so one pass is the fixpoint.
    # A version with no complete manifest has no part in rule e (nor in the count).
    versions = [(g, v, manifest_objects(m)) for g, v, m, _ in store.manifests()]
    owners: dict[str, int] = {}
    for _, _, objs in versions:
        for o in objs:
            owners[o] = owners.get(o, 0) + 1
    hits = {}
    for g, v, objs in versions:
        hit = next((o for o in objs if o in why and owners[o] == 1), None)
        if hit:
            hits[(g, v)] = (hit, why[hit])
    for g, v, objs in versions:
        if (g, v) in hits:
            hit, reason = hits[(g, v)]
            for o in objs:
                why.setdefault(o, f"version {g}@{v} ({hit[:19]}…: {reason})")
    # Rule f, a vms/G link (vm-store link): its whole version, chains and all, after rule e,
    # so that a sidecar object it shares with older versions keeps none of them for good.
    for (g, v), p in linked.items():
        for o in version_objects(store, g, v):
            if o in present:
                why.setdefault(o, f"linked from {p}")
    return why, blind


def gc(cfg: Config, store: Store, need: int = 0, protect: set[str] = frozenset(), dry: bool = False,
       keep: int | None | str = "") -> dict:
    """Section 2.7: first the versions retention drops (VM_STORE_KEEP, KEEP ""), then evict
    unused objects, least recently ensured first, until use+NEED <= cap and free-NEED >= floor.
    NoRoom if that can't be reached.  Under lock, on a cache (the mirror's gc is prune)."""
    if store.role != "cache":
        raise StoreError(f"gc evicts on caches only; on {store.root} (a {store.role}) it prunes")
    k = store.keep() if keep == "" else keep
    os_dirs: list[str] = []
    live_holds(store, clean=not dry)           # dead holds go
    why, blind = in_use(cfg, store, protect, os_dirs)
    if cfg.priv.read:
        say(f"gc: read {len(cfg.priv.read)} unreadable paths with sudo -n")
    if blind and cfg.priv.on and cfg.priv.why:
        say(f"gc: no sudo -n look ({cfg.priv.why}): what it can't read stays blind")
    for d in blind:
        say(f"gc: can't read {d}: objects stamped in the last 7 days are kept")
    if os_dirs:
        say(f"gc: can't read {len(os_dirs)} dirs inside OS trees (as {os_dirs[0]}): "
            "an OS's own, not counted as blind")
    cap = store.cap if store.cap is not None else float("inf")
    use, free = store.use(), store.free()
    plan = {"use": use, "free": free, "cap": store.cap, "floor": store.floor, "need": need, "kept": why,
            "evicted": [], "blind": blind}
    ret = retention(cfg, store, k, why, dry=dry)
    plan["evicted"] += ret["evicted"]
    plan["retention"] = {x: ret[x] for x in ("keep", "pruned", "kept", "freed")}
    if dry:
        use, free = use - ret["freed"], free + ret["freed"]
    else:
        use, free = store.use(), store.free()

    def fits() -> bool:
        return use + need <= cap and free - need >= store.floor

    candidates = sorted((n for n in store.object_names() if n not in why and n not in ret["evicted"]),
                        key=store.stamp_time)
    # An inputs object shares its blocks with its live copies (reflinks, iso-store.md 1.5): its
    # eviction frees nothing until the live dir goes, so that goes with it, before free is read.
    ins = inputs_objects(store) if not dry else set()
    vkeep = set(vms_links(cfg, store)[0]) if not dry else set()
    for n in candidates:
        if fits():
            break
        if time.time() - store.stamp_time(n) < (BLIND_AGE if blind else cfg.min_age):
            why[n] = "used just now"           # an ensure touched it meanwhile
            continue
        size = allocated(store.obj(n))
        if dry:
            use -= size
            free += size
        else:
            store.obj(n).unlink()
            with contextlib.suppress(FileNotFoundError):
                (store.used / n).unlink()
            with contextlib.suppress(FileNotFoundError):
                (store.forms / f"{n}.json").unlink()
            if n in ins:
                gc_live(store, keep=vkeep, cfg=cfg, only_inputs=True)
            use, free = store.use(), store.free()
        plan["evicted"].append(n)
        say(f"gc: {'would evict' if dry else 'evicted'} {n} ({gib(size)})")
    if not dry:
        gc_live(store, keep=set(vms_links(cfg, store)[0]), cfg=cfg)
        cutoff = time.time() - INCOMING_MAX_AGE
        for dp, _dns, fns in os.walk(store.incoming):
            for f in fns:
                p = os.path.join(dp, f)
                with contextlib.suppress(OSError):
                    if os.lstat(p).st_mtime < cutoff:
                        os.unlink(p)
        use, free = store.use(), store.free()      # what the live dirs held is free now too
    plan["use"], plan["free"] = use, free
    if not fits():
        reasons = "; ".join(f"{n[:19]}…: {w}" for n, w in sorted(why.items())[:8])
        raise NoRoom(f"{gib(use)} in use against a cap of {gib(cap) if cap != float('inf') else 'none'}, "
                     f"{gib(free)} free against a floor of {gib(store.floor)}, {gib(need)} needed: {reasons}")
    return plan


def gc_live(store: Store, keep: set[tuple[str, str]] = frozenset(), cfg: Config | None = None,
            only_inputs: bool = False) -> None:
    """Each live/G/VID whose objects are gone, and dead ensures' tmp dirs.  Never one
    in KEEP (a vms/ link points into it: removing it would leave the link dangling).
    An inputs version's link in CFG's inputs dir goes with it, in the same step
    (iso-store.md 1.6: the link exists exactly while the entry is resident).  ONLY_INPUTS:
    the live dirs of inputs entries only (gc's eviction loop, after an inputs object)."""
    for gd in store.live.iterdir() if store.live.is_dir() else []:
        if only_inputs and not gd.name.startswith(INPUTS_PREFIX):
            continue
        for vd in gd.iterdir():
            if (gd.name, vd.name) in keep:
                continue
            m = re.fullmatch(r"\.(.+)\.tmp\.(\d+)", vd.name)
            if m:
                try:
                    os.kill(int(m[2]), 0)
                except ProcessLookupError:
                    rm_tree(vd)
                except PermissionError:
                    pass
                continue
            objs = version_objects(store, gd.name, vd.name)
            if any(not store.obj(o).is_file() for o in objs):
                if cfg is not None and gd.name.startswith(INPUTS_PREFIX):
                    drop_inputs_link(cfg, store, gd.name, vd.name)
                rm_tree(vd)
                say(f"gc: removed {vd}")


def retention(cfg: Config, store: Store, keep: int | None, why: dict[str, str], dry: bool = False,
              guests: set[str] | None = None, there: dict | None = None, need: int = 0,
              protect: set[tuple[str, str]] = frozenset()) -> dict:
    """Keep only each guest's latest version (and KEEP-1 newest others) here: the objects of
    the other versions go, under lock (and .publish.lock on the mirror, which the caller
    holds).  Never one a kept version also names, nor one in WHY (in_use: a QEMU, an
    overlay, a recent ensure, a vms/ link, a hold), and never a version linked from vms/, Chopin's
    real vms/G's, or (on the mirror) one Bigfoot doesn't hold whole at its size: Bigfoot's
    masters are the history.  The mirror keeps the manifests, marked VID.pruned before an
    object goes; a cache keeps its manifests anyway.  GUESTS: only theirs.  THERE: Bigfoot's
    listing (the mirror lists it when None).  Returns {"keep","pruned","evicted","kept",
    "freed","skipped"}; kept is {GUEST@VID: why} for each version besides the latest.

    Kind inputs on the mirror (iso-store.md 1.7) have a rule of their own, and none while
    VM_STORE_INPUTS_PRUNE is 0: a version stays while it is held, on inputs-keep-hot, stamped
    within VM_STORE_INPUTS_HOT, or not whole on Bigfoot (latest is not kept as such); past
    inputs_cap (less NEED, a fetch-back's room) the coldest hot ones go too.  PROTECT: versions
    kept whatever the rule says (a fetch-back's own)."""
    plan = {"keep": keep, "pruned": [], "evicted": [], "kept": {}, "freed": 0, "skipped": None}
    if keep is None:
        return plan
    vers: dict[str, list[tuple[str, dict, str]]] = {}
    for g, v, m, sha in store.manifests():
        vers.setdefault(g, []).append((v, m, sha))
    kept: dict[tuple[str, str], str] = {}
    for gv in protect:
        kept[gv] = "this fetch's version"
    for (g, v), p in vms_links(cfg, store)[0].items():
        kept.setdefault((g, v), f"linked from {p}")
    if store.role == "mirror" and cfg.vms.is_dir():
        for e in sorted(os.scandir(cfg.vms), key=lambda e: e.name):
            if e.is_dir(follow_symlinks=False) and GUEST_RE.fullmatch(e.name) and e.name in vers:
                try:
                    got = share_version(store, e.name, Path(e.path))
                except StoreError:
                    got = None
                if got:
                    kept.setdefault((e.name, got[0]), f"vms/{e.name} is at it")
    owners: dict[str, int] = {}
    for g in vers:
        for _, m, _ in vers[g]:
            for o in manifest_objects(m):
                owners[o] = owners.get(o, 0) + 1
    ins = {g for g in vers if any(manifest_kind(m) == INPUTS for _, m, _ in vers[g])}
    inp = ins if store.role == "mirror" else set()
    quiet: set[tuple[str, str]] = set()        # kept by the off switch: not reported per version
    if store.role != "mirror":
        # A cache's inputs (iso-store.md 1.7): no retention, only gc's least-recently-used
        # eviction under the cap and floor.  (A pinned link writes no cached latest, so keep=1
        # would drop every inputs version a day after its last use, whatever the room.)
        for g in ins:
            for v, _, _ in vers[g]:
                kept.setdefault((g, v), "inputs: a cache's cap and floor only")
                quiet.add((g, v))
    hot: list[tuple[float, str, str]] = []     # inputs versions a stamp keeps, unless inputs_cap needs them
    if inp:
        holds = live_holds(store)
        hot_names = keep_hot_names(cfg)
        now = time.time()
    for g in sorted(vers):
        if g in inp:
            for v, m, _ in vers[g]:
                if guests is not None and g not in guests:
                    kept.setdefault((g, v), "not this run's guest")
                elif (g, v) in kept:
                    continue
                elif not store.inputs_prune:
                    kept[(g, v)] = "VM_STORE_INPUTS_PRUNE=0"
                    quiet.add((g, v))
                elif holds.get((g, v)):
                    kept[(g, v)] = f"held by {', '.join(holds[(g, v)])}"
                elif keep_hot(g, hot_names):
                    kept[(g, v)] = f"on {cfg.keep_hot_file.name}"
                else:
                    objs = manifest_objects(m)
                    hit = next((o for o in objs if o in why and owners.get(o) == 1), None)
                    if hit:
                        kept[(g, v)] = f"in use ({hit[:19]}…: {why[hit]})"
                        continue
                    t = max((store.stamp_time(o) for o in objs), default=0.0)
                    if now - t < store.inputs_hot:
                        hot.append((t, g, v))
            continue
        lat = latest_vid(store, g)
        if lat:
            kept.setdefault((g, lat), "latest")
        if guests is not None and g not in guests:
            for v, _, _ in vers[g]:
                kept.setdefault((g, v), "not this run's guest")
            continue
        newest = sorted((x for x in vers[g] if x[0] != lat and not store.is_pruned(g, x[0])),
                        key=lambda x: (x[1].get("published") or "", x[1].get("updates") or 0), reverse=True)
        for v, _, _ in newest[:keep - 1]:
            kept.setdefault((g, v), f"keep={keep}")
        for v, m, _ in vers[g]:
            hit = next((o for o in manifest_objects(m) if o in why and owners.get(o) == 1), None)
            if hit and (g, v) not in kept:
                kept[(g, v)] = f"in use ({hit[:19]}…: {why[hit]})"
    cands = [(g, v, m, sha) for g in sorted(vers) for v, m, sha in vers[g] if (g, v) not in kept]
    if cands and store.role == "mirror":
        if there is None:
            try:
                bigfoot_gate(cfg, "prune", "not pruning", pool_only=True)
                there = bigfoot_listing(cfg)
            except StoreError as e:
                plan["skipped"] = str(e)
                say(f"prune: can't tell what Bigfoot holds ({e}); not pruning")
                cands = []
        for g, v, m, sha in cands:
            jr = f"{g}/versions/{v}.json"
            if there["json_sha"].get(jr) != sha or first_word(there["sha256"].get(jr + ".sha256")) != sha:
                kept[(g, v)] = "unpushed: Bigfoot hasn't its manifest"
                continue
            miss = next((o for o in manifest_objects(m) if store.obj(o).is_file()
                         and there["objects"].get(o) != canonical_size(store, o)), None)
            if miss:
                kept[(g, v)] = f"unpushed: Bigfoot hasn't {miss[:19]}… at its size"
        cands = [c for c in cands if (c[0], c[1]) not in kept]
    if hot:
        # The hot inputs stay, but past inputs_cap (less NEED) the coldest whole-on-Bigfoot ones go.
        byv = {(g, v): m for g in inp for v, m, _ in vers[g]}
        hotset = {(g, v) for _, g, v in hot}
        going = {(c[0], c[1]) for c in cands if (c[0], c[1]) not in hotset}
        cap = store.inputs_cap if store.inputs_cap is not None else float("inf")

        def resident() -> int:
            objs = {o for (g, v), m in byv.items() if (g, v) not in going and not store.is_pruned(g, v)
                    for o in manifest_objects(m)}
            return sum(allocated(store.obj(o)) for o in objs if store.obj(o).is_file())
        hours = lambda t: f"{(time.time() - t) / 3600:.0f}h"     # noqa: E731
        for t, g, v in sorted(hot):
            if (g, v) in kept:                 # unpushed: never pruned
                continue
            if resident() + need > cap:
                going.add((g, v))
                say(f"prune: {g}@{v}, used {hours(t)} ago, goes for inputs_cap ({gib(cap)})")
            else:
                kept[(g, v)] = f"used {hours(t)} ago (VM_STORE_INPUTS_HOT)"
        cands = [c for c in cands if (c[0], c[1]) not in kept]
    keep_objs = {o for g in vers for v, m, _ in vers[g] if (g, v) in kept for o in manifest_objects(m)}
    gone = sorted({o for _, _, m, _ in cands for o in manifest_objects(m)} - keep_objs - set(why))
    gone = [o for o in gone if store.obj(o).is_file()]
    lats = {(g, latest_vid(store, g)) for g in vers if g not in inp}
    for (g, v), w in sorted(kept.items()):
        if (g, v) not in lats and w != "not this run's guest" and (g, v) not in quiet:
            plan["kept"][f"{g}@{v}"] = w
    for g, v, m, _ in cands:
        mine = [o for o in manifest_objects(m) if o in gone]
        if not mine:
            continue
        plan["pruned"].append(f"{g}@{v}")
        if not dry and store.role == "mirror":
            write_atomic(store.pruned_marker(g, v), json.dumps(
                {"pruned": utc_now(), "host": here(), "keep": keep, "objects": mine}, indent=1) + "\n", 0o444)
    for o in gone:
        size = allocated(store.obj(o))
        plan["freed"] += size
        plan["evicted"].append(o)
        if not dry:
            store.obj(o).unlink()
            with contextlib.suppress(FileNotFoundError):
                (store.used / o).unlink()
            with contextlib.suppress(FileNotFoundError):
                (store.forms / f"{o}.json").unlink()
        say(f"prune: {'would delete' if dry else 'deleted'} {o} ({gib(size)})")
    if gone and not dry:
        fsync_dir(store.objects)
        gc_live(store, keep=set(vms_links(cfg, store)[0]), cfg=cfg)
    if plan["pruned"]:
        say(f"prune: {'would prune' if dry else 'pruned'} {len(plan['pruned'])} version(s) (keep={keep}), "
            f"{gib(plan['freed'])}: {' '.join(plan['pruned'])}")
    return plan


def prune(cfg: Config, store: Store, dry: bool = False, guests: set[str] | None = None,
          there: dict | None = None, keep: int | None | str = "", need: int = 0,
          protect: set[tuple[str, str]] = frozenset()) -> dict:
    """retention() under the store's locks, with in_use's reasons: what publish, push and
    link run after they move a version, and gc on the mirror.  KEEP "": the root's setting.
    NEED, PROTECT: a mirror fetch-back's room under inputs_cap, and its own version."""
    k = store.keep() if keep == "" else keep
    if k is None:
        return {"keep": None, "pruned": [], "evicted": [], "kept": {}, "freed": 0, "skipped": None}
    with contextlib.ExitStack() as stack:
        stack.enter_context(store.lock())
        if store.role == "mirror":
            stack.enter_context(flocked(store.root / ".publish.lock"))
        live_holds(store, clean=not dry)       # dead holds go
        why, blind = in_use(cfg, store)
        for d in blind:
            say(f"prune: can't read {d}: objects stamped in the last 7 days are kept")
        return retention(cfg, store, k, why, dry=dry, guests=guests, there=there, need=need, protect=protect)


def need_room(cfg: Config, store: Store, need: int, protect: set[str]) -> None:
    cap = store.cap if store.cap is not None else float("inf")
    if store.use() + need <= cap and store.free() - need >= store.floor:
        return
    gc(cfg, store, need=need, protect=protect)


def cmd_gc(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    keep = store.keep(a.keep) if a.keep else ""
    if store.role not in ("mirror", "cache"):
        raise StoreError(f"gc doesn't run on the {store.role}: Bigfoot keeps every version")
    if store.role == "mirror" or a.prune_only:  # nothing is evicted: only retention
        plan = prune(cfg, store, dry=a.dry_run, keep=keep)
        if a.json:
            print(json.dumps(plan, indent=1))
            return 1 if plan["skipped"] else 0
        for v in plan["pruned"]:
            print(f"{'would prune' if a.dry_run else 'pruned'} {v}")
        for n in plan["evicted"]:
            print(f"{'would delete' if a.dry_run else 'deleted'} {n}")
        for v, w in sorted(plan["kept"].items()):
            print(f"kept {v}: {w}")
        print(f"keep={plan['keep'] or 'all'}: {gib(plan['freed'])} {'to free' if a.dry_run else 'freed'}"
              + (f"; not pruned: {plan['skipped']}" if plan["skipped"] else ""))
        return 1 if plan["skipped"] else 0
    with store.lock():
        try:
            plan = gc(cfg, store, dry=a.dry_run, keep=keep)
            rc = 0
        except NoRoom as e:
            if a.json:
                print(json.dumps({"error": str(e)}))
            raise
    if a.json:
        print(json.dumps(plan, indent=1))
    else:
        for v in plan["retention"]["pruned"]:
            print(f"{'would prune' if a.dry_run else 'pruned'} {v}")
        for v, w in sorted(plan["retention"]["kept"].items()):
            print(f"kept {v}: {w}")
        for n in plan["evicted"]:
            print(f"{'would evict' if a.dry_run else 'evicted'} {n}")
        for n, w in sorted(plan["kept"].items()):
            print(f"kept {n}: {w}")
        print(f"use {gib(plan['use'])}, free {gib(plan['free'])}")
    return rc


# --- list, status, verify ------------------------------------------------------------

def cmd_list(cfg: Config, a) -> int:
    if a.source:
        s = cfg.source(a.source)
        s.check()
        lst = remote_py(s.host, LIST_PY, {"root": s.path, "full": True})
    else:
        store = Store(cfg.root, cfg)
        lst = {"latest": {}, "manifests": {}, "pruned": []}
        for g, v, m, _ in store.manifests():
            lst["manifests"][f"{g}/versions/{v}.json"] = json.dumps(m)
            if store.is_pruned(g, v):
                lst["pruned"].append(f"{g}/versions/{v}.json")
        for g in sorted(p.name for p in store.guests.iterdir() if (p / "latest").is_file()):
            lst["latest"][g] = (store.guests / g / "latest").read_text()
    out = {}
    for rel, text in lst["manifests"].items():
        g = rel.split("/")[0]
        if a.guest and g != a.guest:
            continue
        try:
            m = json.loads(text)
        except ValueError:
            continue
        latest = (lst["latest"].get(g) or "").split()[:1]
        kind = manifest_kind(m)
        size = sum(d.get("file_size") or 0 for d in m.get("disks", []))
        if kind != "guest":                    # a guest's sidecars are small; an inputs entry is all files
            size += sum(f.get("size") or 0 for f in m.get("files", {}).values())
        out.setdefault(g, []).append({"version": m.get("version"), "latest": latest == [m.get("version")],
                                      "published": m.get("published"), "updates": m.get("updates"),
                                      "parent": m.get("parent"), "note": m.get("note"), "kind": kind,
                                      "pruned": rel in lst.get("pruned", ()), "bytes": size})
    for g in out:
        out[g].sort(key=lambda r: (r["published"] or "", r["updates"] if r["updates"] is not None else -1))
    if a.json:
        print(json.dumps(out, indent=1))
    else:
        for g in sorted(out):
            for r in out[g]:
                print(f"{g:<24} {r['version']} {'latest' if r['latest'] else '      '} {r['published']} "
                      f"updates={r['updates']} {gib(r['bytes'])}" + ("  pruned here" if r["pruned"] else "")
                      + (f"  {r['note']}" if r["note"] else ""))
    return 0


def cmd_status(cfg: Config, a) -> int:
    if getattr(a, "inputs", False):
        if a.farm:
            raise Usage("status --inputs or --farm, not both (--inputs on the mirror reaches the cache hosts too)")
        return cmd_status_inputs(cfg, a)
    if a.farm:
        return cmd_status_farm(cfg, a)
    store = Store(cfg.root, cfg)
    names = store.object_names()
    st = {"root": str(store.root), "role": store.role, "objects": len(names), "use": store.use(),
          "cap": store.cap, "free": store.free(), "floor": store.floor,
          "guests": len([p for p in store.guests.iterdir() if (p / "latest").is_file()]),
          "forms": sum(1 for n in names if n.endswith(".qcow2") and is_form(store, n)),
          "versions": sum(1 for _ in store.manifests()),
          "inputs": {"entries": len(inputs_summary(cfg, store)), "resident": inputs_resident(store),
                     "cap": store.inputs_cap, "prune": store.inputs_prune}}
    if store.role == "cache":
        why, blind = in_use(cfg, store)
        st["in_use"], st["blind"] = why, blind
    if store.role == "mirror":
        try:
            bigfoot_gate(cfg, "status", "not reading from it", pool_only=True)
            here, there = local_listing(store), bigfoot_listing(cfg)
            st["unpushed"] = unpushed(here, there)
            st["differs"] = differs(here, there)
        except StoreError as e:
            st["unpushed"] = None
            st["bigfoot"] = str(e)
    if a.json:
        print(json.dumps(st, indent=1))
        return 0
    cap = gib(st["cap"]) if st["cap"] is not None else "none"
    print(f"{st['root']}: role {st['role']}, {st['objects']} objects ({st['forms']} disk(s) as zstd forms), "
          f"{st['guests']} guests, {st['versions']} versions")
    print(f"use {gib(st['use'])} of cap {cap}; free {gib(st['free'])}, floor {gib(st['floor'])}")
    if st["inputs"]["entries"]:
        ic = st["inputs"]
        print(f"inputs: {ic['entries']} entries, {gib(ic['resident'])} resident"
              + (f" of inputs_cap {gib(ic['cap'])}" if ic["cap"] is not None else "")
              + ("" if store.role != "mirror" else "; pruning on" if ic["prune"] else "; pruning off")
              + " (vm-store status --inputs)")
    for n, w in sorted(st.get("in_use", {}).items()):
        print(f"in use {n}: {w}")
    if "unpushed" in st:
        u = st["unpushed"]
        print(f"unpushed: bigfoot unreachable ({st['bigfoot']})" if u is None else
              f"unpushed: {len(u['objects'])} objects, {len(u['meta'])} manifest files, {len(u['latest'])} latest")
        for d in st.get("differs", []):
            print(f"differs on bigfoot: {d}")
    return 0


def verify_live_inputs(store: Store, only: list[str], deep: bool) -> tuple[list[str], int]:
    """Each live inputs copy here against its record (size, mtime); DEEP: against its object's
    sha256 too.  (problems, copies checked)"""
    problems, n = [], 0
    for gd in sorted(store.live.iterdir()) if store.live.is_dir() else []:
        if not gd.name.startswith(INPUTS_PREFIX) or (only and gd.name not in only):
            continue
        for vd in sorted(gd.iterdir()):
            if vd.name.startswith(".") or not VID_RE.fullmatch(vd.name):
                continue
            got = store.manifest(gd.name, vd.name)
            leaf = vd / gd.name
            if not got or manifest_kind(got[0]) != INPUTS or not leaf.is_dir():
                continue
            m = got[0]
            n += len(m.get("files", {}))
            for rel in inputs_changed(leaf, m):
                problems.append(f"{gd.name}@{vd.name}: live copy {rel} changed (size or mtime); "
                                f"link --inputs or ensure makes it again when no hold names it")
            if deep:
                for rel, f in sorted(m.get("files", {}).items()):
                    p = leaf / rel
                    if p.is_file() and sha256_file(p) != sha_of(f["object"]):
                        problems.append(f"{gd.name}@{vd.name}: live copy {rel}: its bytes aren't {f['object'][:19]}…'s")
    return problems, n


def verify_local(store: Store, only: list[str], deep: bool = False) -> dict:
    problems: list[str] = []
    checked = {"objects": 0, "manifests": 0, "latest": 0}
    # A cache keeps its manifests forever and gc evicts their objects (section 1.3):
    # there an absent object is "not cached", counted, not a problem.
    cache = store.role == "cache"
    absent: set[str] = set()
    if cache:
        checked["absent"] = 0
    # The mirror's versions pruned by retention (VID.pruned): Bigfoot holds their objects,
    # so one absent here is "pruned", counted, not a problem.
    gone_ok = cache
    pruned: set[str] = set()
    want_objs: set[str] | None = None
    if only:
        want_objs = set()
    gdirs = sorted(p for p in store.guests.iterdir() if p.is_dir() and (not only or p.name in only))
    for gd in gdirs:
        vd = store.vdir(gd.name)
        for f in sorted(vd.glob("*.json")) if vd.is_dir() else []:
            vid = f.stem
            shaf = vd / f"{vid}.json.sha256"
            if not shaf.exists():
                problems.append(f"{gd.name}@{vid}: no .sha256 (an unfinished publish; publishing it again completes it)")
                continue
            got = store.manifest(gd.name, vid)
            if not got:
                problems.append(f"{gd.name}@{vid}: manifest doesn't match its .sha256")
                continue
            m, _ = got
            checked["manifests"] += 1
            gone_ok = cache or store.is_pruned(gd.name, vid)
            try:
                check_manifest(m, gd.name, vid)
            except StoreError as e:
                problems.append(str(e))
                continue
            if want_objs is not None:
                want_objs |= set(manifest_objects(m))
            for d in m["disks"]:
                top = store.obj(d["chain"][-1])
                if not top.is_file():
                    if gone_ok:
                        (absent if cache else pruned).add(d["chain"][-1])
                    else:
                        problems.append(f"{gd.name}@{vid}: {d['name']}'s object {d['chain'][-1]} is missing")
                    continue
                if canonical_size(store, d["chain"][-1]) != d["file_size"]:
                    problems.append(f"{gd.name}@{vid}: {d['chain'][-1]} is {os.path.getsize(top)} bytes, "
                                    f"the manifest says {d['file_size']}")
                gone = [o for o in d["chain"][:-1] if not store.obj(o).is_file()]
                if gone_ok and gone:
                    (absent if cache else pruned).update(gone)   # its base was evicted: no chain to follow
                    continue
                chain = backing_chain(top)
                if chain != d["chain"]:
                    problems.append(f"{gd.name}@{vid}: {d['name']}'s backing chain is {chain}, the manifest says {d['chain']}")
            for rel, f2 in m.get("files", {}).items():
                p = store.obj(f2["object"])
                if not p.is_file():
                    if gone_ok:
                        (absent if cache else pruned).add(f2["object"])
                    else:
                        problems.append(f"{gd.name}@{vid}: {rel}'s object {f2['object']} is missing")
                elif os.path.getsize(p) != f2["size"]:
                    problems.append(f"{gd.name}@{vid}: {f2['object']} is {os.path.getsize(p)} bytes, the manifest says {f2['size']}")
        lp = gd / "latest"
        if lp.is_file():
            checked["latest"] += 1
            try:
                vid, sha = parse_latest(lp.read_text())
                got = store.manifest(gd.name, vid)
                if not got or got[1] != sha:
                    problems.append(f"{gd.name}/latest names {vid} {sha[:12]}, which isn't a manifest here")
            except StoreError as e:
                problems.append(f"{gd.name}/latest: {e}")
    for n in store.object_names():
        if want_objs is not None and n not in want_objs:
            continue
        checked["objects"] += 1
        p = store.obj(n)
        mode = stat.S_IMODE(os.stat(p).st_mode)
        if mode != (0o444 if n.endswith(".qcow2") else 0o400):
            problems.append(f"{n}: mode {mode:04o}")
        h, rec = sha256_file(p), form_record(store, n)
        if h != OBJ_RE.fullmatch(n)[1] and not (rec and h == rec["sha256"] and os.path.getsize(p) == rec["size"]):
            problems.append(f"{n}: its bytes don't match its name" + (" nor its form record" if rec else ""))
        elif rec:
            checked["forms"] = checked.get("forms", 0) + (h == rec["sha256"])
    for e in os.scandir(store.objects):
        if e.name != ".incoming" and not OBJ_RE.fullmatch(e.name):
            problems.append(f"objects/{e.name}: not an object name")
    for e in os.scandir(store.forms) if store.forms.is_dir() else []:
        n = e.name[:-len(".json")] if e.name.endswith(".json") else ""
        if not OBJ_RE.fullmatch(n) or form_record(store, n) is None:
            problems.append(f"forms/{e.name}: not a form record")
        elif not cache and not store.obj(n).is_file():
            problems.append(f"forms/{e.name}: no object {n}")
    if cache:
        checked["absent"] = len(absent)
    if pruned:
        checked["pruned"] = len(pruned)
    live_problems, copies = verify_live_inputs(store, only, deep)
    problems += live_problems
    if copies:
        checked["live_inputs"] = copies
    return {"where": "local", "root": str(store.root), "checked": checked, "problems": problems}


def backing_chain(top: Path) -> list[str]:
    """The object names from base to TOP: qemu-img info -U --backing-chain, or the headers."""
    if shutil.which("qemu-img"):
        r = subprocess.run(["qemu-img", "info", "-U", "--backing-chain", "--output=json", str(top)],
                           capture_output=True, text=True)
        if r.returncode != 0:
            return [f"<qemu-img: {r.stderr.strip()}>"]
        info = json.loads(r.stdout)
        info = info if isinstance(info, list) else [info]
        return [os.path.basename(i["filename"]) for i in reversed(info)]
    chain, cur = [os.path.basename(top)], str(top)
    for _ in range(32):
        b = qcow2_backing(cur)
        if not b:
            break
        cur = os.path.realpath(os.path.join(os.path.dirname(cur), b))
        chain.insert(0, os.path.basename(cur))
    return chain


def verify_bigfoot(cfg: Config, store: Store, only: list[str]) -> dict:
    """Bigfoot's root against this one: object sizes, each manifest by the sha256 of
    its .json there (not only its .sha256 text), and each latest."""
    if store.role != "mirror":                 # D2: only Chopin talks to Bigfoot
        raise StoreError(f"verify --where bigfoot runs on the mirror (Chopin); {store.root} is a {store.role}")
    bigfoot_gate(cfg, "verify", "not reading from it", pool_only=True)
    there = bigfoot_listing(cfg)
    here = local_listing(store)
    keep = (lambda rel: rel.split("/")[0] in only) if only else (lambda rel: True)
    problems = differs(here, there, keep)
    unpushed_ = [f"objects/{n}" for n in here["objects"] if n not in there["objects"]]
    for jr, sha in here["json_sha"].items():
        if not keep(jr):
            continue
        sr = jr + ".sha256"
        tj, ts = there["json_sha"].get(jr), first_word(there["sha256"].get(sr))
        if tj is None and ts is None:
            unpushed_.append(f"guests/{jr}")
        elif (tj is None or ts is None) and (tj or ts) == sha:
            unpushed_.append(f"guests/{sr if ts is None else jr} (its pair is there)")
    for g, text in here["latest"].items():
        if not keep(g):
            continue
        if g not in there["latest"]:
            unpushed_.append(f"guests/{g}/latest")
        elif there["latest"][g] != text:
            unpushed_.append(f"guests/{g}/latest (bigfoot: {there['latest'][g].split()[0]})")
    gone = store.pruned_objects()              # retention's: Bigfoot keeps the history
    for n in there["objects"]:
        if n not in here["objects"] and n not in gone:
            problems.append(f"objects/{n}: on bigfoot, not here")
    # Bigfoot holds the only copy of what retention pruned here: it must still be there.
    for g, v, m, _ in store.manifests():
        if not store.is_pruned(g, v) or not keep(f"{g}/"):
            continue
        sizes = object_sizes(m)
        for n in manifest_objects(m):
            if n in here["objects"]:
                continue
            if n not in there["objects"]:
                problems.append(f"objects/{n}: pruned here with {g}@{v}, and not on bigfoot: no copy left")
            elif sizes.get(n) and there["objects"][n] != sizes[n]:
                problems.append(f"objects/{n}: pruned here with {g}@{v}; {there['objects'][n]} bytes on bigfoot, "
                                f"the manifest says {sizes[n]}")
    pool = None
    if cfg.bf_host:
        try:
            r = subprocess.run(["ssh", *SSH_OPTS, cfg.bf_host, "zpool status -x " + shlex.quote(cfg.bf_pool)],
                               capture_output=True, text=True, timeout=BF_PROBE_TIMEOUT, stdin=subprocess.DEVNULL)
            pool = (r.stdout + r.stderr).strip()
        except subprocess.TimeoutExpired:
            pool = f"no answer within {BF_PROBE_TIMEOUT}s"
        say(f"bigfoot: zpool status -x {cfg.bf_pool}: {pool}")
    return {"where": "bigfoot", "root": cfg.bf_root, "problems": problems, "unpushed": unpushed_, "zpool": pool}


def cmd_verify(cfg: Config, a) -> int:
    store = Store(cfg.root, cfg)
    if a.sha and a.where != "bigfoot":
        raise Usage("--sha goes with --where bigfoot (verify --deep hashes the live inputs copies here)")
    if a.deep and a.where != "local":
        raise Usage("--deep goes with --where local")
    if a.sha:
        names = [parse_ref(r)[0] for r in a.guests]
        r = verify_bigfoot(cfg, store, names)
        got = verify_bigfoot_sha(cfg, store, a.guests)
        r["problems"] += got["problems"]
        r["checked"] = {"sha256 on bigfoot": got["sha_checked"]}
    else:
        r = verify_local(store, a.guests, a.deep) if a.where == "local" else verify_bigfoot(cfg, store, a.guests)
    if a.json:
        print(json.dumps(r, indent=1))
    for p in r["problems"]:
        (say if a.json else print)(f"problem: {p}")
    if not a.json:
        for u in r.get("unpushed", []):
            print(f"unpushed: {u}")
        print(f"{len(r['problems'])} problem(s)" + (f", checked {r['checked']}" if "checked" in r else ""))
    return 1 if r["problems"] else 0


# --- CLI -----------------------------------------------------------------------------

def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="vm-store", description="Content-addressed copies of the test guests' images "
                                "(docs/design/image-store.md; testvm/store/README.md).")
    sub = p.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("init", help="make a store root")
    s.add_argument("root", nargs="?")
    s.add_argument("--role", choices=["mirror", "cache"])
    s.add_argument("--cap")
    s.add_argument("--floor")
    s.add_argument("--bigfoot", action="store_true")
    s = sub.add_parser("publish", help="store a guest's current state (Chopin)")
    s.add_argument("guests", nargs="*")
    s.add_argument("--changed", action="store_true")
    s.add_argument("--from", dest="from_dir")
    s.add_argument("--expect-generation")
    s.add_argument("--set-latest", action="store_true")
    s.add_argument("--note")
    s.add_argument("--push", action="store_true")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--stateless", action="append", default=[], metavar="GUEST[,GUEST...]")
    s.add_argument("--no-relink", action="store_true", help="don't relink the cache hosts to what moved")
    s.add_argument("--diskset", action="store_true",
                   help="with --from: a test's disks, not a guest (manifest kind diskset: never linked into vms/)")
    s.add_argument("--inputs", action="store_true",
                   help="with --from DIR: a rebuild-inputs folder as the entry in.NAME (default in.DIRNAME)")
    s.add_argument("--include", action="append", default=[], metavar="GLOB",
                   help="--inputs: take a file the skip rules drop (recorded in the manifest)")
    s.add_argument("--exclude", action="append", default=[], metavar="GLOB",
                   help="--inputs: leave out a file or dir (recorded in the manifest)")
    s = sub.add_parser("push", help="send Bigfoot what it lacks (Chopin)")
    s.add_argument("--now", action="store_true")
    s.add_argument("--dry-run", action="store_true")
    s = sub.add_parser("ensure", help="fetch a version and print its guest folder")
    s.add_argument("ref", metavar="GUEST[@VID|@latest]")
    s.add_argument("--offline", action="store_true")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("fetch", help="ensure, printing nothing (prefetch)")
    s.add_argument("refs", nargs="+", metavar="GUEST[@VID]")
    s = sub.add_parser("link", help="point vms/GUEST at a version (a cache), fetching it first; "
                       "--inputs: rebuild-inputs/NAME at in.NAME (a cache or the mirror)")
    s.add_argument("refs", nargs="*", metavar="GUEST[@VID]")
    s.add_argument("--all", action="store_true")
    s.add_argument("--offline", action="store_true")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--inputs", action="store_true", help="in.NAME[@VID]: link VM_STORE_INPUTS_DIR/NAME")
    s.add_argument("--adopt", action="store_true", help="--inputs: take a real folder there that matches the entry")
    s.add_argument("--hold", metavar="TOKEN", help="--inputs: hold the linked version in the same step")
    s.add_argument("--pid", type=int, help="--hold: live while this pid runs")
    s.add_argument("--hours", type=float, help="--hold: expiry (default 12 h; 72 h caps a pid hold)")
    s = sub.add_parser("hold", help="keep an inputs version whole here while a build runs")
    s.add_argument("ref", metavar="in.NAME[@VID]")
    s.add_argument("token")
    s.add_argument("--pid", type=int)
    s.add_argument("--hours", type=float)
    s = sub.add_parser("release", help="drop a hold token's holds here")
    s.add_argument("token")
    s.add_argument("name", nargs="?", metavar="in.NAME", help="only this entry's")
    s = sub.add_parser("export", help="a real folder of an inputs entry's files")
    s.add_argument("ref", metavar="in.NAME[@VID]")
    s.add_argument("dir")
    s.add_argument("--offline", action="store_true")
    s = sub.add_parser("share", help="map a full vms/'s disks onto the store's objects (Chopin's cutover)")
    s.add_argument("guests", nargs="*", metavar="GUEST")
    s.add_argument("--all", action="store_true")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--verify", action="store_true", help="hash the disks that already share, too")
    s.add_argument("--blocks", action="store_true", help="a disk whose bytes aren't its object's: share the blocks in common")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("compress", help="store the disks as zstd forms: objects in place, a full vms/ re-shared")
    s.add_argument("guests", nargs="*", metavar="GUEST")
    s.add_argument("--all", action="store_true")
    s.add_argument("--stateless", action="store_true", help="state-less guests too (their t2 img: keys change)")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("relink-caches", help="run link on every cache host (Chopin)")
    s.add_argument("guests", nargs="*", metavar="GUEST")
    s.add_argument("--hosts", action="append", default=[], metavar="NAME[,NAME...]")
    s.add_argument("--existing", action="store_true", help="only the guests a host links already")
    s.add_argument("--offline", action="store_true")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("gc", help="drop old versions (VM_STORE_KEEP) and make room in a cache; prune the mirror")
    s.add_argument("--keep", metavar="N|all", help="versions of each guest to keep (default VM_STORE_KEEP, 1)")
    s.add_argument("--prune-only", action="store_true",
                   help="only drop old versions: a cache evicts nothing for room (relink-caches' step)")
    s.add_argument("--dry-run", action="store_true")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("list", help="the versions here or at a source")
    s.add_argument("guest", nargs="?")
    s.add_argument("--source")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("status", help="use, room, what is in use, what is unpushed")
    s.add_argument("--farm", action="store_true", help="each cache host's vms/ against latest (Chopin)")
    s.add_argument("--inputs", action="store_true",
                   help="inputs entries here; real dirs in rebuild-inputs and *-wt media (on Chopin: every cache host's too)")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("verify", help="check the store here, or Bigfoot's against it")
    s.add_argument("--where", choices=["local", "bigfoot"], default="local")
    s.add_argument("guests", nargs="*")
    s.add_argument("--deep", action="store_true", help="local: hash the live inputs copies too")
    s.add_argument("--sha", action="store_true", help="--where bigfoot: hash the named entries' objects on Bigfoot")
    s.add_argument("--json", action="store_true")
    s = sub.add_parser("bigfoot-health", help="whether Bigfoot is fit to write to (Chopin): exit 0 yes, 1 no")
    s.add_argument("--pool-only", action="store_true", help="only the pool's health (what a reader needs)")
    s.add_argument("--json", action="store_true")
    return p


COMMANDS = {"init": cmd_init, "publish": cmd_publish, "push": cmd_push, "ensure": cmd_ensure, "fetch": cmd_fetch,
            "link": cmd_link, "share": cmd_share, "compress": cmd_compress, "relink-caches": cmd_relink_caches, "gc": cmd_gc, "list": cmd_list, "status": cmd_status, "verify": cmd_verify,
            "bigfoot-health": cmd_bigfoot_health, "hold": cmd_hold, "release": cmd_release, "export": cmd_export}


def main(argv: list[str] | None = None) -> int:
    try:
        a = parser().parse_args(argv)
    except SystemExit as e:
        return e.code if isinstance(e.code, int) else 2
    try:
        return COMMANDS[a.cmd](Config(), a)
    except StoreError as e:
        say(str(e))
        return e.rc


def cli() -> None:
    def stop(signum, _frame):
        raise SystemExit(128 + signum)        # unwinds: our tmp files and children go
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, stop)
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
