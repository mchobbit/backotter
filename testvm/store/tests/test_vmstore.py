"""vm-store's unit tests (docs/design/image-store.md section 6.1): temp-dir roots (a
mirror, a master, caches) with local-path sources and a fake rsync on PATH.  No VM,
no ssh, no host.  Where there is qemu-img (the hosts) the guests' disks are real
qcow2 images; elsewhere (the Mac) hand-built headers stand in.

    cd testvm/store && python3 -B -m unittest tests.test_vmstore
"""

import contextlib
import errno
import fcntl
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
import zlib
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
STORE_DIR = TESTS.parent
TESTVM = STORE_DIR.parent
sys.path.insert(0, str(STORE_DIR))
import vmstore as vs  # noqa: E402

HAVE_QEMU = shutil.which("qemu-img") is not None
LINUX = sys.platform.startswith("linux")
IS_ROOT = os.geteuid() == 0
MiB = 1 << 20

FAKE_RSYNC = r'''#!/usr/bin/env python3
"""rsync's local-path subset vm-store uses, logging each call (FAKE_RSYNC_LOG), the
bytes it sent per file (FAKE_RSYNC_BYTES), what objects/ held when it ran
(FAKE_RSYNC_SNOOP); it resumes from --partial-dir, can stop partway once
(FAKE_RSYNC_STOP_ONCE: a file holding N bytes; SIGTERM to its own process group),
sleep (FAKE_RSYNC_SLEEP) or fail on a source (FAKE_RSYNC_FAIL)."""
import json, os, signal, sys, time
args, env = sys.argv[1:], os.environ
pos, opts, i = [], {}, 0
while i < len(args):
    a = args[i]
    if a == "-e":
        i += 2
        continue
    if a.startswith("--") and "=" in a:
        k, v = a[2:].split("=", 1)
        opts[k] = v
    elif a.startswith("-"):
        opts[a.lstrip("-")] = True
    else:
        pos.append(a)
    i += 1
src, dst = pos[-2], pos[-1]
entry = {"argv": args, "src": src, "dst": dst}
if env.get("FAKE_RSYNC_SNOOP"):
    entry["snoop"] = sorted(os.listdir(env["FAKE_RSYNC_SNOOP"]))
if env.get("FAKE_RSYNC_LOG"):
    with open(env["FAKE_RSYNC_LOG"], "a") as f:
        f.write(json.dumps(entry) + "\n")
def count(name, n):
    if env.get("FAKE_RSYNC_BYTES"):
        with open(env["FAKE_RSYNC_BYTES"], "a") as f:
            f.write(f"{name} {n}\n")
if env.get("FAKE_RSYNC_FAIL") and env["FAKE_RSYNC_FAIL"] in src:
    sys.exit(23)
if "files-from" in opts:
    names = [l.strip() for l in open(opts["files-from"]) if l.strip()]
    pairs = [(os.path.join(src, n), os.path.join(dst, n)) for n in names]
else:
    pairs = [(src, os.path.join(dst, os.path.basename(src)) if dst.endswith("/") else dst)]
rc = 0
for s, d in pairs:
    if not os.path.isfile(s):
        sys.stderr.write(f"fake rsync: no {s}\n")
        rc = 23
        continue
    os.makedirs(os.path.dirname(d), exist_ok=True)
    pdir = os.path.join(os.path.dirname(d), opts.get("partial-dir", ".partial"))
    ppath = os.path.join(pdir, os.path.basename(d))
    data = open(s, "rb").read()
    have = open(ppath, "rb").read() if os.path.exists(ppath) else b""
    if not data.startswith(have):
        have = b""
    todo = data[len(have):]
    stop = env.get("FAKE_RSYNC_STOP_ONCE")
    if stop and os.path.exists(stop):
        n = int(open(stop).read())
        os.unlink(stop)
        os.makedirs(pdir, exist_ok=True)
        with open(ppath, "wb") as f:
            f.write(have + todo[:n])
        count(os.path.basename(s), n)
        os.killpg(0, signal.SIGTERM)
        time.sleep(5)
        sys.exit(20)
    if env.get("FAKE_RSYNC_SLEEP"):
        time.sleep(float(env["FAKE_RSYNC_SLEEP"]))
    tmp = d + ".fake-tmp"
    with open(tmp, "wb") as f:
        f.write(data)
    if "t" in opts:
        st = os.stat(s)
        os.utime(tmp, ns=(st.st_atime_ns, st.st_mtime_ns))
    if opts.get("chmod") == "Fa-w":
        os.chmod(tmp, 0o444)
    os.rename(tmp, d)
    if os.path.exists(ppath):
        os.unlink(ppath)
    count(os.path.basename(s), len(todo))
sys.exit(rc)
'''

# A child holding an OFD read lock on byte START of PATH, as a QEMU program would.
HOLD = textwrap.dedent("""
    import fcntl, os, sys
    sys.path.insert(0, sys.argv[1])
    import vmstore
    fd = os.open(sys.argv[2], os.O_RDONLY)
    fcntl.fcntl(fd, fcntl.F_OFD_SETLK, vmstore._flock(fcntl.F_RDLCK, int(sys.argv[3]), 1))
    print("held", flush=True)
    sys.stdin.read()
""")


def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def make_qcow2(path, vsize=64 * MiB, backing=None, version=3, snapshots=(), payload=b""):
    """A qcow2 header by hand: enough for vm-store's parser (not for QEMU)."""
    b = backing.encode() if backing else b""
    hdr = struct.pack(">4sIQIIQIIQQIIQ", b"QFI\xfb", version, 1024 if b else 0, len(b), 16, vsize, 0, 0, 0, 0, 0,
                      len(snapshots), 4096 if snapshots else 0)
    if version >= 3:
        hdr += struct.pack(">QQQII", 0, 0, 0, 4, 104)
    out = bytearray(hdr.ljust(1024, b"\0") + b)
    if snapshots:
        out = out.ljust(4096, b"\0")
        for i, name in enumerate(snapshots):
            sid, nm = str(i + 1).encode(), name.encode()
            ent = struct.pack(">QIHHIIQII", 0, 0, len(sid), len(nm), 0, 0, 0, 0, 0) + sid + nm
            out += ent + b"\0" * ((8 - len(ent) % 8) % 8)
    out = bytes(out.ljust(65536, b"\0")) + payload
    Path(path).write_bytes(out)


def make_disk(path, seed, backing=None, snapshot=True):
    """A disk unlike any other seed's: a real qcow2 where there is qemu-img."""
    if HAVE_QEMU:
        cmd = ["qemu-img", "create", "-q", "-f", "qcow2"]
        if backing:
            cmd += ["-b", str(backing), "-F", "qcow2"]
        subprocess.run(cmd + [str(path), str(64 * MiB + seed * 65536)], check=True)
        if snapshot and not backing:
            subprocess.run(["qemu-img", "snapshot", "-c", "fresh-install", str(path)], check=True)
    else:
        make_qcow2(path, 64 * MiB + seed * 65536, backing=str(backing) if backing else None,
                   snapshots=["fresh-install"] if snapshot else (), payload=os.urandom(8192) + bytes([seed % 256]) * 100)


def write_state(gdir, disks, updates=0, gen=None):
    sums = {d: sha(gdir / d) for d in disks}
    gen = gen or hashlib.sha256(json.dumps([sums, updates], sort_keys=True).encode()).hexdigest()
    (gdir / "image-state").write_text(json.dumps({"generation": gen, "updates": updates, "sha256": sums}, indent=1))
    return gen


def stat_mode(p):
    return os.lstat(p).st_mode & 0o7777


class StoreTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(os.path.realpath(tempfile.mkdtemp(prefix="vmstore-")))
        self.addCleanup(self._rmtree)
        self.work = self.tmp / "work"
        self.vms = self.work / "vms"
        self.vms.mkdir(parents=True)
        self.mirror = self.tmp / "mirror"
        self.cache = self.tmp / "cache"
        self.bf_root = self.tmp / "bf" / "root"
        self.bf_stage = self.tmp / "bf" / "stage"
        self.scan = self.tmp / "scan"
        self.scan.mkdir()
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        for name, text in (("rsync", FAKE_RSYNC), ("zpool", FAKE_ZPOOL), ("sudo", FAKE_SUDO), ("flock", FAKE_FLOCK)):
            (self.bin / name).write_text(text)          # never this host's zpool, kernel log or flock
            (self.bin / name).chmod(0o755)
        self.log = self.tmp / "rsync.log"
        self.bytes_log = self.tmp / "rsync.bytes"
        self.env = {"BKO_WORK": str(self.work), "VM_STORE_ROOT": str(self.mirror),
                    "VM_STORE_SOURCES": f"chopin={self.mirror}", "VM_STORE_BIGFOOT": str(self.bf_root),
                    "VM_STORE_BIGFOOT_STAGE": str(self.bf_stage), "VM_STORE_BIGFOOT_HOST": "",
                    "VM_STORE_SCAN": str(self.scan), "VM_STORE_SCAN_SKIP": "", "VM_STORE_FLOOR": "0", "VM_STORE_MIN_AGE": "24h",
                    "VM_STORE_SUDO": "0",                  # gc's sudo -n look: only as a test asks
                    "VM_STORE_COMPRESS": "0",              # raw copies: TestForms turns zstd forms on
                    "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}", "FAKE_RSYNC_LOG": str(self.log),
                    "FAKE_RSYNC_BYTES": str(self.bytes_log)}
        for k in ("VM_STORE_CAP", "VM_STORE_KEEP", "VM_STORE_WINDOW", "VM_STORE_COPY", "VM_STORE_FLOOR_REFLINK",
                  "VM_STORE_TEST_CRASH", "FAKE_RSYNC_SLEEP",
                  "FAKE_RSYNC_STOP_ONCE", "FAKE_RSYNC_FAIL", "FAKE_RSYNC_SNOOP", "VM_STORE_RELINK_TIMEOUT",
                  "VM_STORE_CACHE_HOSTS", *FAKE_BF_ENV):
            self.env[k] = ""                       # VM_STORE_CACHE_HOSTS "": publish relinks no host
        p = mock.patch.dict(os.environ, self.env)
        p.start()
        self.addCleanup(p.stop)
        self.assertEqual(self.run_vs("init", str(self.mirror), "--role", "mirror")[0], 0)

    def _rmtree(self):
        for dp, dns, _ in os.walk(self.tmp):
            for d in dns:
                with contextlib.suppress(OSError):
                    os.chmod(os.path.join(dp, d), 0o755)
        shutil.rmtree(self.tmp, ignore_errors=True)

    # --- helpers ---

    def run_vs(self, *argv, root=None):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, {"VM_STORE_ROOT": str(root)} if root else {}), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = vs.main(list(argv))
        self.last_err = err.getvalue()
        return rc, out.getvalue(), err.getvalue()

    def cli(self, *argv, root=None, extra=None, wait=True):
        env = dict(os.environ, **({"VM_STORE_ROOT": str(root)} if root else {}), **(extra or {}))
        cmd = [sys.executable, "-B", str(TESTVM / "vm-store"), *argv]
        if not wait:
            return subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        return subprocess.run(cmd, env=env, capture_output=True, text=True)

    def guest(self, name, disks=None, state=True, seed=0, updates=0, files=True):
        g = self.vms / name
        g.mkdir(exist_ok=True)
        disks = disks or [f"{name}.qcow2"]
        for i, d in enumerate(disks):
            make_disk(g / d, seed * 10 + i + (hash(name) % 1000) * 100)
        if len(disks) > 1:
            (g / "vm-run-options").write_text("--uefi " + " ".join(f"--disk {d}" for d in disks[1:]) + "\n")
        elif files:
            (g / "vm-run-options").write_text("--uefi\n")
        if files:
            (g / "id_ed25519").write_text(f"KEY {name}\n")
            (g / "id_ed25519").chmod(0o600)
            (g / "vm-run-options").chmod(0o644)
        if state:
            write_state(g, disks, updates)
        return g

    def init_cache(self, root=None, cap="1G", floor="0"):
        root = root or self.cache
        self.assertEqual(self.run_vs("init", str(root), "--role", "cache", "--cap", cap, "--floor", floor)[0], 0)
        return root

    def manifest(self, root, guest, vid=None):
        vid = vid or (root / "guests" / guest / "latest").read_text().split()[0]
        return json.loads((root / "guests" / guest / "versions" / f"{vid}.json").read_text())

    def latest(self, root, guest):
        p = root / "guests" / guest / "latest"
        return p.read_text().split()[0] if p.exists() else None

    def rsync_calls(self):
        if not self.log.exists():
            return []
        return [json.loads(l) for l in self.log.read_text().splitlines()]

    def hold(self, path, start):
        p = subprocess.Popen([sys.executable, "-c", HOLD, str(STORE_DIR), str(path), str(start)],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.assertEqual(p.stdout.readline().strip(), "held")

        def release():
            p.stdin.close()
            p.wait()
            p.stdout.close()
        self.addCleanup(release)
        return release


# --- 1: hashing, naming, dedupe, modes, VIDs ---------------------------------------

class TestPublish(StoreTest):
    def test_objects_modes_manifest_latest(self):
        g = self.guest("debian13", disks=["debian13.qcow2", "zroot-b.qcow2"])
        rc, out, err = self.run_vs("publish", "debian13")
        self.assertEqual(rc, 0, err)
        st = json.loads((g / "image-state").read_text())
        vid = "g" + st["generation"][:16]
        self.assertEqual(out.strip(), f"debian13 {vid}")
        m = self.manifest(self.mirror, "debian13")
        self.assertEqual((m["version"], m["generation"], m["updates"], m["parent"]), (vid, st["generation"], 0, None))
        self.assertEqual([d["name"] for d in m["disks"]], ["debian13.qcow2", "zroot-b.qcow2"])
        self.assertEqual([d["role"] for d in m["disks"]], ["boot", "disk"])
        for d in m["disks"]:
            self.assertEqual(d["chain"], [f"sha256-{st['sha256'][d['name']]}.qcow2"])
            obj = self.mirror / "objects" / d["chain"][0]
            self.assertEqual(sha(obj), st["sha256"][d["name"]])
            self.assertEqual(obj.stat().st_mode & 0o7777, 0o444)
            self.assertEqual(d["file_size"], obj.stat().st_size)
            self.assertEqual(d["snapshots"], ["fresh-install"])
        self.assertEqual(sorted(m["files"]), ["id_ed25519", "vm-run-options"])
        self.assertEqual(m["files"]["id_ed25519"]["mode"], "0600")
        self.assertEqual(m["files"]["vm-run-options"]["mode"], "0644")
        for f in m["files"].values():
            obj = self.mirror / "objects" / f["object"]
            self.assertEqual(obj.stat().st_mode & 0o7777, 0o400)
            self.assertEqual("sha256-" + sha(obj) + ".file", f["object"])
        lat = (self.mirror / "guests" / "debian13" / "latest").read_text()
        msha = sha(self.mirror / "guests" / "debian13" / "versions" / f"{vid}.json")
        self.assertEqual(lat, f"{vid} {msha}\n")
        self.assertEqual((self.mirror / "guests/debian13/versions" / f"{vid}.json.sha256").read_text().split()[0], msha)
        self.assertEqual(m["publisher"]["tool"], "vm-store/1")
        self.assertIn(m["publisher"]["copy"], ("reflink", "plain"))
        self.assertEqual(list((self.mirror / "objects" / ".incoming").iterdir()), [])
        # A second publish is a no-op.
        before = (self.mirror / "guests/debian13/versions" / f"{vid}.json").stat().st_mtime_ns
        rc, out, err = self.run_vs("publish", "debian13")
        self.assertEqual(rc, 0, err)
        self.assertIn("already published", err)
        self.assertEqual((self.mirror / "guests/debian13/versions" / f"{vid}.json").stat().st_mtime_ns, before)
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)

    def test_dedupe(self):
        a, b = self.guest("a1"), self.guest("b1")
        (b / "vm-run-options").write_text((a / "vm-run-options").read_text())
        self.assertEqual(self.run_vs("publish", "a1", "b1")[0], 0, self.last_err)
        ma, mb = self.manifest(self.mirror, "a1"), self.manifest(self.mirror, "b1")
        self.assertEqual(ma["files"]["vm-run-options"]["object"], mb["files"]["vm-run-options"]["object"])
        files = [p for p in (self.mirror / "objects").iterdir() if p.name.endswith(".file")]
        self.assertEqual(len(files), 3)                    # one vm-run-options, two keys

    def test_i_vid_is_t2s_img_rule(self):
        sys.path.insert(0, str(TESTVM / "test2" / "t2lib"))
        import facts_host
        g = self.guest("chimera", disks=["chimera.qcow2", "b.qcow2"], state=False)
        rc, out, _ = self.run_vs("publish", "chimera")
        self.assertEqual(rc, 0, self.last_err)
        sums = {d: sha(g / d) for d in ("chimera.qcow2", "b.qcow2")}
        want = "i" + facts_host.combine(sums)[len("img:"):][:16]
        self.assertEqual(out.split(), ["chimera", want])
        self.assertEqual(vs.vid_of_sums(sums), want)
        m = self.manifest(self.mirror, "chimera")
        self.assertEqual((m["generation"], m["updates"]), (None, None))
        # Again: the same i VID, a no-op.
        self.assertEqual(self.run_vs("publish", "chimera")[1].split(), ["chimera", want])
        self.assertIn("already published", self.last_err)

    def test_sidecar_denylist(self):
        g = self.guest("side")
        for name in ("update.log", "build.exit", "shot.png", ".vm-update.lock", "x.lock", "image-stat.json",
                     "image-fingerprint.json", "rebuild-boot.sh", "inst.iso", "inst.iso.part", "a.img", "a.img.xz",
                     "disk.raw", "b.tar.gz", "c.tgz", "d.xz", "e.bz2", "f.zst"):
            (g / name).write_text("x")
        (g / ".vm-update-last").mkdir()
        (g / ".vm-update-last" / "result.json").write_text("{}")
        (g / "sub").mkdir()
        (g / "sub" / "notes.txt").write_text("keep me")
        (g / "sub" / "notes.txt").chmod(0o640)
        with open(g / "big.bin", "wb") as f:
            f.truncate(65 * MiB)
        (g / "link").symlink_to("vm-run-options")
        (g / "vm-run.side.abcd.qcow2").write_bytes(b"QFI\xfb")      # a stray overlay, not a disk
        self.assertEqual(self.run_vs("publish", "side")[0], 0, self.last_err)
        m = self.manifest(self.mirror, "side")
        self.assertEqual(sorted(m["files"]), ["id_ed25519", "sub/notes.txt", "vm-run-options"])
        self.assertEqual(m["files"]["sub/notes.txt"]["mode"], "0640")
        for skipped in ("update.log", "big.bin: over 64 MiB", "link: a symlink", ".vm-update-last/",
                        "vm-run.side.abcd.qcow2: not one of the guest's disks"):
            self.assertIn(f"skip {skipped}", self.last_err)
        self.assertEqual([d["name"] for d in m["disks"]], ["side.qcow2"])

    def test_dry_run_changes_nothing(self):
        self.guest("dry")
        rc, _, err = self.run_vs("publish", "dry", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("would publish", err)
        self.assertEqual(vs.Store(self.mirror, vs.Config()).object_names(), [])

    def test_changed_smallest_first_and_skips_published(self):
        self.guest("big", disks=["big.qcow2", "big2.qcow2", "big3.qcow2"])
        self.guest("small")
        self.guest("nostate", state=False)
        rc, out, err = self.run_vs("publish", "--changed")
        self.assertEqual(rc, 0, err)
        self.assertEqual([l.split()[0] for l in out.splitlines()], ["small", "big"])
        rc, out, _ = self.run_vs("publish", "--changed")
        self.assertEqual((rc, out), (0, ""))

    def test_refuses_on_a_cache(self):
        self.guest("g1")
        self.init_cache()
        rc, _, err = self.run_vs("publish", "g1", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("runs on the mirror", err)


    def test_changed_fails_on_a_guest_it_cant_judge(self):
        self.guest("a1")
        (self.guest("a2") / "image-state").write_text("{broken")
        rc, out, err = self.run_vs("publish", "--changed")
        self.assertEqual(rc, 1, err)                        # a1 published, a2 never: not a success
        self.assertIn("a2:", err)
        self.assertEqual([l.split()[0] for l in out.splitlines()], ["a1"])

    def test_changed_stateless_is_opt_in_and_follows_vms(self):
        self.guest("st")
        g = self.guest("dev", state=False)
        self.guest("other", state=False)
        rc, out, err = self.run_vs("publish", "--changed")
        self.assertEqual((rc, [l.split()[0] for l in out.splitlines()]), (0, ["st"]), err)
        rc, out, err = self.run_vs("publish", "--changed", "--stateless", "dev")
        self.assertEqual(rc, 0, err)
        self.assertEqual([l.split()[0] for l in out.splitlines()], ["dev"])
        v1 = out.split()[1]
        self.assertTrue(v1.startswith("i"))
        self.assertEqual(self.latest(self.mirror, "dev"), v1)
        self.assertIsNone(self.latest(self.mirror, "other"))
        n = len(vs.Store(self.mirror, vs.Config()).object_names())
        rc, out, err = self.run_vs("publish", "--changed", "--stateless", "dev")   # unchanged: hashed, dropped
        self.assertEqual((rc, out.split()), (0, ["dev", v1]), err)
        self.assertIn("already published", err)
        self.assertEqual(len(vs.Store(self.mirror, vs.Config()).object_names()), n)
        # A rebuild: by name latest stays (section 1.6); opted in, latest follows vms/dev.
        (g / "dev.qcow2").unlink()
        make_disk(g / "dev.qcow2", 4242)
        rc, out, err = self.run_vs("publish", "dev")
        v2 = out.split()[1]
        self.assertEqual((rc, self.latest(self.mirror, "dev")), (0, v1), err)
        (g / "dev.qcow2").unlink()
        make_disk(g / "dev.qcow2", 4343)
        rc, out, err = self.run_vs("publish", "--changed", "--stateless", "dev,other")
        self.assertEqual(rc, 0, err)
        v3 = dict(l.split() for l in out.splitlines())["dev"]
        self.assertNotIn(v3, (v1, v2))
        self.assertEqual(self.latest(self.mirror, "dev"), v3)
        self.assertIsNotNone(self.latest(self.mirror, "other"))
        self.assertEqual(self.manifest(self.mirror, "dev", v3)["parent"], v1)

    def test_stateless_refusals(self):
        self.guest("ok")
        self.assertEqual(self.run_vs("publish", "ok", "--stateless", "ok")[0], 2)
        self.assertEqual(self.run_vs("publish", "--changed", "--stateless", "../x")[0], 2)
        rc, out, err = self.run_vs("publish", "--changed", "--stateless", "missing")
        self.assertEqual(rc, 1, err)                        # named but absent: a failure; the rest published
        self.assertIn("no ", err)
        self.assertEqual([l.split()[0] for l in out.splitlines()], ["ok"])

    def test_i_republish_after_a_sidecar_edit_installs_nothing(self):
        g = self.guest("q1", state=False)
        self.assertEqual(self.run_vs("publish", "q1")[0], 0, self.last_err)
        before = sorted(os.listdir(self.mirror / "objects"))
        (g / "vm-run-options").write_text("--uefi --q35\n")  # the i VID names only the disks
        rc, _, err = self.run_vs("publish", "q1")
        self.assertEqual(rc, 0, err)
        self.assertIn("already published", err)
        self.assertEqual(sorted(os.listdir(self.mirror / "objects")), before)
        self.assertEqual(os.listdir(self.mirror / "objects" / ".incoming"), [])

    def test_staged_files_are_fsynced_before_they_are_named(self):
        self.guest("fs")
        synced = []
        real = vs.fsync_file
        with mock.patch.object(vs, "fsync_file", side_effect=lambda p: (synced.append(str(p)), real(p))):
            self.assertEqual(self.run_vs("publish", "fs")[0], 0, self.last_err)
            m = self.manifest(self.mirror, "fs")
            n_objs = len(vs.manifest_objects(m))
            self.assertEqual(len([p for p in synced if "/objects/.incoming/tmp." in p]), n_objs)
            self.init_cache()
            synced.clear()
            self.assertEqual(self.run_vs("ensure", "fs", root=self.cache)[0], 0, self.last_err)
        names = {os.path.basename(p) for p in synced}
        self.assertTrue({"image-state", ".vm-store.json", "vm-run-options", "id_ed25519"} <= names, names)

# --- 2: refusals -----------------------------------------------------------------

class TestRefusals(StoreTest):
    def assert_nothing_stored(self):
        self.assertEqual(vs.Store(self.mirror, vs.Config()).object_names(), [])
        self.assertEqual([p.name for p in (self.mirror / "objects" / ".incoming").iterdir()], [])

    def test_fleet_lock_held(self):
        self.guest("g1")
        with open(self.vms / ".vm-update.fleet.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 3)
        self.assertIn("fleet lock", err)
        self.assert_nothing_stored()

    def test_fleet_lock_shared_by_a_round_also_blocks(self):
        self.guest("g1")
        with open(self.vms / ".vm-update.fleet.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_SH)
            self.assertEqual(self.run_vs("publish", "g1")[0], 3)

    def test_unfinished_update(self):
        for name in (".vm-update.pending", ".vm-update.g1.qcow2", "g1.qcow2.merging"):
            g = self.guest("g1")
            (g / name).write_text("x")
            rc, _, err = self.run_vs("publish", "g1")
            self.assertEqual(rc, 1, name)
            self.assertIn("unfinished", err)
            (g / name).unlink()
        self.assert_nothing_stored()

    def test_image_state_mismatch(self):
        g = self.guest("g1")
        st = json.loads((g / "image-state").read_text())
        st["sha256"]["g1.qcow2"] = "0" * 64
        (g / "image-state").write_text(json.dumps(st))
        rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 1)
        self.assertIn("changed since vm-update recorded it", err)
        self.assert_nothing_stored()

    def test_expect_generation(self):
        g = self.guest("g1")
        gen = json.loads((g / "image-state").read_text())["generation"]
        wrong = "0" * 16 if not gen.startswith("0" * 16) else "1" * 16
        self.assertEqual(self.run_vs("publish", "g1", "--expect-generation", wrong)[0], 1)
        self.assert_nothing_stored()
        self.assertEqual(self.run_vs("publish", "g1", "--expect-generation", gen[:16])[0], 0, self.last_err)

    def test_backing_file(self):
        g = self.guest("g1", state=False)
        base = self.tmp / "base.qcow2"
        make_disk(base, 99)
        (g / "g1.qcow2").unlink()
        make_disk(g / "g1.qcow2", 1, backing=base)
        rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 1)
        self.assertIn("backing file", err)
        self.assert_nothing_stored()

    def test_writer_on_byte_101_is_busy(self):
        g = self.guest("g1", disks=["g1.qcow2", "two.qcow2"])
        self.hold(g / "two.qcow2", 101)
        rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 3, err)
        self.assertIn("open for writing", err)
        self.assert_nothing_stored()

    def test_reader_on_byte_201_does_not_block(self):
        g = self.guest("g1")
        self.hold(g / "g1.qcow2", 201)
        self.assertEqual(self.run_vs("publish", "g1")[0], 0, self.last_err)

    def test_fence_blocks_a_new_writer_meanwhile(self):
        g = self.guest("g1")
        seen = []
        real = vs.copy_file

        def copy(src, dst, how):
            fd = os.open(src, os.O_RDONLY)     # what a new QEMU writer checks: byte 201 free?
            try:
                seen.append(vs.ofd_conflict(fd, 201, 1))
            finally:
                os.close(fd)
            return real(src, dst, how)
        with mock.patch.object(vs, "copy_file", copy):
            self.assertEqual(self.run_vs("publish", "g1")[0], 0, self.last_err)
        self.assertEqual(seen, [True])
        fd = os.open(g / "g1.qcow2", os.O_RDONLY)
        self.addCleanup(os.close, fd)
        self.assertFalse(vs.ofd_conflict(fd, 100, 200))   # let go after

    def test_source_changed_during_copy(self):
        g = self.guest("g1", state=False)
        real = vs.copy_file

        def copy(src, dst, how):
            r = real(src, dst, how)
            with open(src, "ab") as f:
                f.write(b"late write")
            return r
        with mock.patch.object(vs, "copy_file", copy):
            rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 1)
        self.assertIn("changed during the copy", err)
        self.assert_nothing_stored()

    def test_floor(self):
        self.guest("g1")
        with mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000000G"}):
            rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 4)
        self.assertIn("floor", err)

    def test_floor_by_default_even_where_reflink_works(self):
        """The default (VM_STORE_FLOOR_REFLINK unset) counts every byte, reflink or not."""
        self.guest("g1")
        calls = []

        def copy(src, dst, how):
            calls.append(how)
            shutil.copyfile(src, dst)
            return "plain"
        with mock.patch.object(vs, "reflink_ok", return_value=True), mock.patch.object(vs, "copy_file", copy), \
                mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000000G"}):
            rc, _, err = self.run_vs("publish", "g1")
            self.assertEqual(rc, 4, err)
            self.assertIn("below the floor of", err)
            self.assertNotIn("reflinked", err)
            rc, _, err = self.run_vs("publish", "g1", "--dry-run")
            self.assertEqual(rc, 4, err)
        self.assertEqual(calls, [])
        self.assert_nothing_stored()
        with mock.patch.object(vs, "reflink_ok", return_value=True), mock.patch.object(vs, "copy_file", copy):
            rc, _, err = self.run_vs("publish", "g1")       # floor 0: copied the way it always was
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls, ["auto"])

    def test_floor_reflink_takes_0_or_1(self):
        self.guest("g1")
        with mock.patch.dict(os.environ, {"VM_STORE_FLOOR_REFLINK": "yes"}):
            rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 2, err)
        self.assertIn("VM_STORE_FLOOR_REFLINK", err)


class TestReflinkFloor(StoreTest):
    """Section 2.4's floor, opted in with VM_STORE_FLOOR_REFLINK=1: it counts what the
    copies write now, nothing for a reflink."""

    def setUp(self):
        super().setUp()
        p = mock.patch.dict(os.environ, {"VM_STORE_FLOOR_REFLINK": "1"})
        p.start()
        self.addCleanup(p.stop)

    def fake_copy(self, reflink_works=True):
        calls = []

        def copy(src, dst, how):
            calls.append(how)
            if how == "reflink":
                if not reflink_works:
                    raise vs.ReflinkFailed(f"cp --reflink=always {src}: not supported")
                shutil.copyfile(src, dst)
                return "reflink"
            shutil.copyfile(src, dst)
            return "plain"
        return copy, calls

    def test_reflink_needs_no_room_even_below_the_floor(self):
        self.guest("g1")
        copy, calls = self.fake_copy()
        with mock.patch.object(vs, "reflink_ok", return_value=True), mock.patch.object(vs, "copy_file", copy), \
                mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000000G"}):
            rc, out, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 0, err)
        self.assertIn("below the floor", err)
        self.assertEqual(calls, ["reflink"])
        self.assertEqual(self.manifest(self.mirror, "g1")["publisher"]["copy"], "reflink")

    def test_dry_run_reports_no_new_bytes(self):
        self.guest("g1")
        with mock.patch.object(vs, "reflink_ok", return_value=True), \
                mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000000G"}):
            rc, _, err = self.run_vs("publish", "g1", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("0.00 GiB new, reflinked", err)

    def test_failed_reflink_is_checked_again_as_a_copy(self):
        self.guest("g1")
        copy, calls = self.fake_copy(reflink_works=False)
        with mock.patch.object(vs, "reflink_ok", return_value=True), mock.patch.object(vs, "copy_file", copy), \
                mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000000G"}):
            rc, _, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 4, err)
        self.assertEqual(calls, ["reflink"])                  # refused before any plain copy
        self.assertEqual(vs.Store(self.mirror, vs.Config()).object_names(), [])
        self.assertEqual(os.listdir(self.mirror / "objects" / ".incoming"), [])
        with mock.patch.object(vs, "reflink_ok", return_value=True), mock.patch.object(vs, "copy_file", copy):
            rc, _, err = self.run_vs("publish", "g1")       # floor 0: the copy goes ahead
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls[-2:], ["reflink", "plain"])
        self.assertEqual(self.manifest(self.mirror, "g1")["publisher"]["copy"], "plain")

    def test_copy_plain_or_no_reflink_counts_every_byte(self):
        self.guest("g1")
        for env, ok in (({"VM_STORE_COPY": "plain"}, True), ({}, False)):
            with mock.patch.object(vs, "reflink_ok", return_value=ok), \
                    mock.patch.dict(os.environ, dict(env, VM_STORE_FLOOR="1000000G")):
                rc, _, err = self.run_vs("publish", "g1")
            self.assertEqual(rc, 4, (env, err))

    def test_reflink_ok_without_gnu_cp_or_across_file_systems(self):
        self.guest("g1")
        store = vs.Store(self.mirror, vs.Config())
        with mock.patch.object(vs, "gnu", return_value=False):
            self.assertFalse(vs.reflink_ok(self.vms / "g1" / "g1.qcow2", store.incoming))
        src = self.vms / "g1" / "g1.qcow2"
        cp = self.bin / "cp"                                 # a GNU cp whose --reflink=always works, or not
        for works in (True, False):
            cp.write_text("#!/bin/sh\n" + ("exec /bin/cp \"$3\" \"$4\"\n" if works else "exit 1\n"))
            cp.chmod(0o755)
            with mock.patch.object(vs, "gnu", return_value=True), mock.patch.dict(vs._REFLINK, clear=True):
                self.assertEqual(vs.reflink_ok(src, store.incoming), works)
                self.assertFalse(vs.reflink_ok(self.vms / "g1" / "nothing.qcow2", store.incoming))
                real_stat = os.stat
                with mock.patch.object(vs.os, "stat", lambda p, *a, **k: os.stat_result(
                        (0,) * 2 + (12345 if str(p) == str(src) else real_stat(p).st_dev,) + (0,) * 7)):
                    self.assertFalse(vs.reflink_ok(src, store.incoming))       # another file system
            self.assertEqual([n for n in os.listdir(store.incoming) if n.startswith("probe.")], [])

    def test_copy_file_reflink_never_copies(self):
        src = self.tmp / "src"
        src.write_bytes(b"x" * 4096)
        dst = self.tmp / "dst"
        with mock.patch.object(vs, "gnu", return_value=False):
            with self.assertRaises(vs.ReflinkFailed):
                vs.copy_file(src, dst, "reflink")
        self.assertFalse(dst.exists())


# --- 3: the latest rule ----------------------------------------------------------

def man(vid, updates=None, shas=("a",)):
    return {"version": vid, "updates": updates,
            "disks": [{"name": f"d{i}.qcow2", "chain": [f"sha256-{s * 64}.qcow2"]} for i, s in enumerate(shas)]}


class TestLatestRule(StoreTest):
    def test_table(self):
        g0, g1, g2 = man("g" + "0" * 16, 0), man("g" + "1" * 16, 1), man("g" + "2" * 16, 2)
        i1, i2 = man("i" + "1" * 16, shas=("a",)), man("i" + "2" * 16, shas=("b",))
        r = vs.latest_rule
        self.assertTrue(r(None, g0, False)[0])
        self.assertTrue(r(None, i1, False)[0])
        self.assertTrue(r((g1["version"], g1), g2, False)[0])
        self.assertFalse(r((g2["version"], g2), g1, False)[0])
        self.assertFalse(r((g1["version"], g1), dict(g1, version="g" + "9" * 16), False)[0])   # equal updates
        self.assertTrue(r((i1["version"], i1), dict(g0, disks=i1["disks"]), False)[0])        # g over i, same shas
        self.assertFalse(r((i2["version"], i2), dict(g0, disks=i1["disks"]), False)[0])
        self.assertFalse(r((g0["version"], g0), i1, False)[0])                                 # i: a rebuild
        self.assertFalse(r((i1["version"], i1), i2, False)[0])
        self.assertFalse(r((g0["version"], None), g1, False)[0])                               # latest's manifest gone
        self.assertTrue(r((g2["version"], g2), i1, True)[0])                                   # --set-latest
        self.assertTrue(r((g2["version"], g2), g0, True)[0])

    def test_g_over_i_then_rebuild_then_set_latest(self):
        g = self.guest("lx", state=False)
        _, out, _ = self.run_vs("publish", "lx")
        ivid = out.split()[1]
        self.assertEqual(self.latest(self.mirror, "lx"), ivid)
        write_state(g, ["lx.qcow2"], updates=0)           # vm-update's first look at it
        _, out, _ = self.run_vs("publish", "lx")
        gvid = out.split()[1]
        self.assertEqual(self.latest(self.mirror, "lx"), gvid)
        self.assertEqual(self.manifest(self.mirror, "lx", gvid)["parent"], ivid)
        # A rebuild: new disks, no image-state.
        (g / "image-state").unlink()
        (g / "lx.qcow2").unlink()
        make_disk(g / "lx.qcow2", 777)
        _, out, err = self.run_vs("publish", "lx")
        rvid = out.split()[1]
        self.assertIn("rebuild", err)
        self.assertEqual(self.latest(self.mirror, "lx"), gvid)
        self.assertIsNone(self.manifest(self.mirror, "lx", rvid)["parent"])
        # --set-latest on what is published already moves it too.
        rc, _, err = self.run_vs("publish", "lx", "--set-latest")
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.latest(self.mirror, "lx"), rvid)

    def test_older_update_is_recorded_not_latest(self):
        g = self.guest("up", updates=3)
        _, out, _ = self.run_vs("publish", "up")
        v3 = out.split()[1]
        write_state(g, ["up.qcow2"], updates=2)
        _, out, err = self.run_vs("publish", "up")
        v2 = out.split()[1]
        self.assertNotEqual(v2, v3)
        self.assertEqual(self.latest(self.mirror, "up"), v3)
        self.assertIn("latest stays", err)
        write_state(g, ["up.qcow2"], updates=4)
        _, out, _ = self.run_vs("publish", "up")
        self.assertEqual(self.latest(self.mirror, "up"), out.split()[1])
        self.assertEqual(self.manifest(self.mirror, "up", out.split()[1])["parent"], v3)


# --- 4: ordering and crashes -----------------------------------------------------

class TestOrdering(StoreTest):
    def test_crash_after_objects_and_after_manifest(self):
        g = self.guest("cr")
        _, out, _ = self.run_vs("publish", "cr")
        v0 = out.split()[1]
        for point, updates in (("after-objects", 1), ("after-manifest", 2)):
            write_state(g, ["cr.qcow2"], updates=updates)
            r = self.cli("publish", "cr", extra={"VM_STORE_TEST_CRASH": point})
            self.assertEqual(r.returncode, 70, r.stderr)
            self.assertEqual(self.latest(self.mirror, "cr"), v0, point)
            r = self.cli("verify")
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        vid = "g" + json.loads((g / "image-state").read_text())["generation"][:16]
        self.assertTrue((self.mirror / "guests/cr/versions" / f"{vid}.json.sha256").exists())
        # Publishing again finishes what the crash left: latest moves.
        rc, _, err = self.run_vs("publish", "cr")
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.latest(self.mirror, "cr"), vid)

    def test_verify_finds_damage(self):
        self.guest("dm")
        self.run_vs("publish", "dm")
        m = self.manifest(self.mirror, "dm")
        obj = self.mirror / "objects" / m["files"]["vm-run-options"]["object"]
        obj.chmod(0o600)
        obj.write_text("rot")
        obj.chmod(0o400)
        rc, out, _ = self.run_vs("verify")
        self.assertEqual(rc, 1)
        self.assertIn("don't match its name", out)
        self.assertIn("bytes, the manifest says", out)


# --- 5: ensure -------------------------------------------------------------------

def load_compare():
    spec = importlib.util.spec_from_file_location("compare_under_test", TESTVM / "compare" / "compare.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


class TestEnsure(StoreTest):
    def test_leaf_dir(self):
        g = self.guest("debian13", disks=["debian13.qcow2", "zroot-b.qcow2"])
        self.run_vs("publish", "debian13")
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "debian13", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        self.assertEqual(leaf.name, "debian13")
        self.assertEqual(leaf.parent.parent.parent, self.cache / "live")
        cfg = load_compare().GuestConfig(leaf)
        self.assertTrue(cfg.base.exists())
        self.assertEqual(cfg.disks, [leaf / "zroot-b.qcow2"])
        self.assertTrue(cfg.disks[0].exists())
        self.assertEqual(cfg.options, ["--uefi"])
        for d in ("debian13.qcow2", "zroot-b.qcow2"):
            self.assertTrue((leaf / d).is_symlink())
            self.assertFalse(os.path.isabs(os.readlink(leaf / d)))
            self.assertEqual(os.path.dirname(os.path.realpath(leaf / d)), str(self.cache / "objects"))
            self.assertEqual(sha(leaf / d), sha(g / d))
            self.assertTrue(vs.in_store(leaf / d))
        self.assertEqual((leaf / "id_ed25519").stat().st_mode & 0o7777, 0o600)
        self.assertEqual((leaf / "vm-run-options").stat().st_mode & 0o7777, 0o644)
        self.assertFalse((leaf / "id_ed25519").is_symlink())
        st = json.loads((leaf / "image-state").read_text())
        want = json.loads((g / "image-state").read_text())
        self.assertEqual(st, want)
        marker = json.loads((leaf / ".vm-store.json").read_text())
        self.assertEqual(marker["version"], "g" + want["generation"][:16])
        self.assertEqual(sorted(p.name for p in leaf.iterdir() if p.name.endswith(".qcow2")),
                         ["debian13.qcow2", "zroot-b.qcow2"])
        # Again: the fast path, no rsync.
        n = len(self.rsync_calls())
        rc, out2, _ = self.run_vs("ensure", "debian13@latest", "--json", root=self.cache)
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out2)["dir"], str(leaf))
        self.assertEqual(len(self.rsync_calls()), n)
        self.assertFalse(vs.in_store(g / "debian13.qcow2"))

    def test_disk_named_otherwise(self):
        self.guest("freebsd15-ufs", disks=["freebsd15.qcow2"])
        self.run_vs("publish", "freebsd15-ufs")
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "freebsd15-ufs", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        self.assertEqual(leaf.name, "freebsd15-ufs")
        self.assertTrue((leaf / "freebsd15.qcow2").exists())

    def test_wrong_marker_fails(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.init_cache()
        leaf = Path(self.run_vs("ensure", "g1", root=self.cache)[1].strip())
        mk = json.loads((leaf / ".vm-store.json").read_text())
        mk["manifest_sha256"] = "0" * 64
        (leaf / ".vm-store.json").write_text(json.dumps(mk))
        rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("store inconsistency", err)

    def test_on_the_mirror_itself(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        rc, out, err = self.run_vs("ensure", "g1")
        self.assertEqual(rc, 0, err)
        self.assertTrue(out.strip().startswith(str(self.mirror / "live" / "g1")))
        self.assertEqual(self.rsync_calls(), [])
        m = self.manifest(self.mirror, "g1")
        o = self.mirror / "objects" / m["disks"][0]["chain"][0]
        o.chmod(0o644)
        o.unlink()
        rc, _, err = self.run_vs("ensure", "g1")
        self.assertEqual(rc, 1)
        self.assertIn("damage", err)

    def test_explicit_vid_and_list(self):
        g = self.guest("lv")
        _, out, _ = self.run_vs("publish", "lv")
        v1 = out.split()[1]
        write_state(g, ["lv.qcow2"], updates=1)
        _, out, _ = self.run_vs("publish", "lv", "--note", "second")
        v2 = out.split()[1]
        self.init_cache()
        rc, out, err = self.run_vs("ensure", f"lv@{v1}", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(f"/live/lv/{v1}/lv", out)
        rc, out, _ = self.run_vs("list", "--json")
        rows = json.loads(out)["lv"]
        self.assertEqual([r["version"] for r in rows], [v1, v2])
        self.assertEqual([r["latest"] for r in rows], [False, True])
        rc, out, _ = self.run_vs("list", "lv", "--source", "chopin", "--json", root=self.cache)
        self.assertEqual([r["version"] for r in json.loads(out)["lv"]], [v1, v2])
        rc, out, _ = self.run_vs("status", root=self.cache)
        self.assertEqual(rc, 0)
        self.assertIn("role cache", out)


# --- 6: fetch --------------------------------------------------------------------

class TestFetch(StoreTest):
    def setUp(self):
        super().setUp()
        self.g = self.guest("g1")
        self.run_vs("publish", "g1")
        self.m = self.manifest(self.mirror, "g1")
        self.disk_obj = self.m["disks"][0]["chain"][0]
        self.init_cache()

    def bad_copy(self):
        bad = self.tmp / "bad"
        shutil.copytree(self.mirror, bad, symlinks=True)
        o = bad / "objects" / self.disk_obj
        o.chmod(0o644)
        data = bytearray(o.read_bytes())
        data[-1] ^= 0xFF
        o.write_bytes(bytes(data))
        return bad

    def test_nothing_visible_before_its_sha_passes(self):
        bad = self.bad_copy()
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bad={bad}",
                                          "FAKE_RSYNC_SNOOP": str(self.cache / "objects")}):
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("no source gave good bytes", err)
        self.assertIn("vm-store verify", err)
        self.assertFalse((self.cache / "objects" / self.disk_obj).exists())
        self.assertFalse((self.cache / "objects" / ".incoming" / self.disk_obj).exists())
        for call in self.rsync_calls():
            self.assertNotIn(os.path.basename(call["src"]), call["snoop"])

    def test_corrupt_source_falls_back(self):
        bad = self.bad_copy()
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bad={bad} chopin={self.mirror}"}):
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn("other bytes", err)
        srcs = [c["src"] for c in self.rsync_calls() if c["src"].endswith(self.disk_obj)]
        self.assertEqual(srcs, [f"{bad}/objects/{self.disk_obj}", f"{self.mirror}/objects/{self.disk_obj}"])
        self.assertEqual(sha(self.cache / "objects" / self.disk_obj), self.disk_obj[7:71])
        self.assertEqual((self.cache / "objects" / self.disk_obj).stat().st_mode & 0o7777, 0o444)

    def test_unreachable_first_source(self):
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"gone={self.tmp}/nowhere chopin={self.mirror}"}):
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn("source gone", err)

    def test_interrupted_fetch_resumes(self):
        stop = self.tmp / "stop"
        stop.write_text("4096")
        with mock.patch.dict(os.environ, {"FAKE_RSYNC_STOP_ONCE": str(stop)}):
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
            self.assertEqual(rc, 1, err)
            partial = self.cache / "objects" / ".incoming" / ".partial" / self.disk_obj
            self.assertEqual(partial.stat().st_size, 4096)
            self.assertFalse((self.cache / "objects" / self.disk_obj).exists())
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 0, err)
        sent = sum(int(l.split()[1]) for l in self.bytes_log.read_text().splitlines() if l.split()[0] == self.disk_obj)
        self.assertEqual(sent, (self.mirror / "objects" / self.disk_obj).stat().st_size)
        self.assertFalse(partial.exists())

    def test_offline_uses_cached_latest(self):
        v1 = self.m["version"]
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0)
        write_state(self.g, ["g1.qcow2"], updates=1)
        _, out, _ = self.run_vs("publish", "g1")
        v2 = out.split()[1]
        rc, out, err = self.run_vs("ensure", "g1", "--offline", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(f"/{v1}/", out)
        rc, out, _ = self.run_vs("ensure", "g1", root=self.cache)
        self.assertIn(f"/{v2}/", out)
        # No source answers: the cached latest, with a warning.
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"gone={self.tmp}/nowhere"}):
            rc, out, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn("using the cached latest", err)
        # --offline never fetches.
        cache2 = self.init_cache(self.tmp / "cache2")
        (cache2 / "guests" / "g1").mkdir(parents=True)
        shutil.copy(self.cache / "guests/g1/latest", cache2 / "guests/g1/latest")
        shutil.copytree(self.cache / "guests/g1/versions", cache2 / "guests/g1/versions")
        rc, _, err = self.run_vs("ensure", "g1", "--offline", root=cache2)
        self.assertEqual(rc, 1)
        self.assertIn("--offline fetches nothing", err)

    def test_failed_fetch_keeps_the_cached_latest(self):
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0, self.last_err)
        v1 = self.m["version"]
        with open(self.g / "g1.qcow2", "ab") as f:            # v2 has a disk the cache lacks
            f.write(b"more")
        write_state(self.g, ["g1.qcow2"], updates=1)
        _, out, _ = self.run_vs("publish", "g1")
        v2 = out.split()[1]
        self.assertNotEqual(v1, v2)
        with mock.patch.dict(os.environ, {"FAKE_RSYNC_FAIL": "/objects"}):
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 1, err)
        self.assertEqual(self.latest(self.cache, "g1"), v1)     # still the last whole version
        rc, out, err = self.run_vs("ensure", "g1", "--offline", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(f"/{v1}/", out)
        rc, out, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(f"/{v2}/", out)
        self.assertEqual(self.latest(self.cache, "g1"), v2)

    def test_verify_on_a_cache_after_gc(self):
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0, self.last_err)
        for st in (self.cache / "used").iterdir():
            os.utime(st, (1, 1))
        with mock.patch.dict(os.environ, {"VM_STORE_CAP": "0"}):
            self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
        self.assertEqual(vs.Store(self.cache, vs.Config()).object_names(), [])
        rc, out, _ = self.run_vs("verify", root=self.cache)
        self.assertEqual(rc, 0, out)                        # evicted is "not cached", not a problem
        self.assertIn("'absent': 3", out)
        # A present object is still checked.
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0, self.last_err)
        o = self.cache / "objects" / self.disk_obj
        o.chmod(0o644)
        rc, out, _ = self.run_vs("verify", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("mode 0644", out)
        # The mirror still counts a missing object as damage.
        mo = self.mirror / "objects" / self.disk_obj
        mo.chmod(0o644)
        mo.unlink()
        rc, out, _ = self.run_vs("verify")
        self.assertEqual(rc, 1)
        self.assertIn("is missing", out)

    def test_manifest_sha_mismatch_fails(self):
        mp = self.mirror / "guests/g1/versions" / f"{self.m['version']}.json"
        mp.chmod(0o644)
        mp.write_text(mp.read_text() + " ")
        rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("sha mismatch", err)
        self.assertEqual(self.rsync_calls(), [])

    def test_divergence(self):
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0)
        lp = self.mirror / "guests/g1/latest"
        lp.write_text(f"{self.m['version']} {'0' * 64}\n")
        rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("store divergence", err)

    def test_fetch_prints_nothing(self):
        rc, out, err = self.run_vs("fetch", "g1", root=self.cache)
        self.assertEqual((rc, out), (0, ""), err)
        self.assertTrue((self.cache / "objects" / self.disk_obj).exists())


# --- 7: gc -----------------------------------------------------------------------

class TestGc(StoreTest):
    def setUp(self):
        super().setUp()
        self.init_cache(cap="1G")
        self.store = vs.Store(self.cache, vs.Config())
        self.n = 0

    def obj(self, age_h=48, size=MiB, kind="qcow2", backing=None):
        """An object of SIZE bytes, last ensured AGE_H hours ago (a qcow2 on BACKING, an
        object's name, as a published chain's)."""
        self.n += 1
        data = bytearray(os.urandom(size))
        if backing:
            make_qcow2(self.tmp / "h", backing=backing, payload=bytes(data))
            data = bytearray((self.tmp / "h").read_bytes())
        elif kind == "qcow2":
            make_qcow2(self.tmp / "h", payload=b"")
            data[:104] = (self.tmp / "h").read_bytes()[:104]
        data = bytes(data)
        name = f"sha256-{hashlib.sha256(data).hexdigest()}.{kind}"
        p = self.cache / "objects" / name
        p.write_bytes(data)
        p.chmod(0o444)
        st = self.cache / "used" / name
        st.touch()
        t = time.time() - age_h * 3600
        os.utime(st, (t, t))
        return name

    def version(self, guest, vid, disks, files=()):
        """GUEST@VID's manifest: each of DISKS an object (a one-object chain) or a chain list."""
        m = {"schema": 1, "guest": guest, "version": vid, "generation": None, "updates": None, "parent": None,
             "disks": [{"name": f"d{i}.qcow2", "chain": list(d) if isinstance(d, (list, tuple)) else [d],
                        "file_size": MiB} for i, d in enumerate(disks)],
             "files": {f"f{i}": {"object": f, "mode": "0644", "size": MiB} for i, f in enumerate(files)}}
        vd = self.cache / "guests" / guest / "versions"
        vd.mkdir(parents=True, exist_ok=True)
        data = vs.manifest_bytes(m)
        (vd / f"{vid}.json").write_bytes(data)
        (vd / f"{vid}.json.sha256").write_text(hashlib.sha256(data).hexdigest() + "\n")

    def gc(self, cap, *extra, dry=False):
        with mock.patch.dict(os.environ, {"VM_STORE_CAP": str(cap), "VM_STORE_ROOT": str(self.cache)}):
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                rc = vs.main(["gc", "--json", *(["--dry-run"] if dry else []), *extra])
        plan = json.loads(out.getvalue()) if out.getvalue().strip() else {}
        return rc, plan, err.getvalue()

    def left(self):
        return set(self.store.object_names())

    def test_lru_order(self):
        a, b, c = self.obj(72), self.obj(48), self.obj(30)
        use = self.store.use()
        rc, plan, err = self.gc(use - MiB - MiB // 2)        # two of the three must go
        self.assertEqual(rc, 0, err)
        self.assertEqual(plan["evicted"], [a, b])
        self.assertEqual(self.left(), {c})
        self.assertFalse((self.cache / "used" / a).exists())

    def test_dry_run_deletes_nothing(self):
        a, b = self.obj(72), self.obj(48)
        rc, plan, _ = self.gc(0, dry=True)
        self.assertEqual(rc, 0)
        self.assertEqual(plan["evicted"], [a, b])
        self.assertEqual(self.left(), {a, b})

    def test_kept_by_stamp_lock_and_overlays(self):
        fresh, locked, absb, relb, viab, gone = (self.obj(1), self.obj(), self.obj(), self.obj(), self.obj(),
                                                 self.obj())
        self.hold(self.cache / "objects" / locked, 100)
        make_qcow2(self.scan / "abs.qcow2", backing=str(self.cache / "objects" / absb))
        (self.scan / "deep" / "er").mkdir(parents=True)
        make_qcow2(self.scan / "deep" / "er" / "src-0.qcow2",
                   backing=os.path.relpath(self.cache / "objects" / relb, self.scan / "deep" / "er"))
        leaf = self.cache / "live" / "gv" / "i0000000000000000" / "gv"
        leaf.mkdir(parents=True)
        (leaf.parent / "objects").symlink_to("../../../objects")
        (leaf / "gv.qcow2").symlink_to(f"../objects/{viab}")
        make_qcow2(self.scan / "via-live.qcow2", backing=str(leaf / "gv.qcow2"))
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)                         # cap 0 can't be met: all the rest are in use
        self.assertEqual(self.left(), {fresh, locked, absb, relb, viab})
        self.assertIn("in use", plan["error"])
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertTrue(why[fresh].startswith("used "))
        self.assertEqual(why[locked], "qemu lock")
        self.assertEqual(why[absb], f"overlay {self.scan}/abs.qcow2")
        self.assertEqual(why[relb], f"overlay {self.scan}/deep/er/src-0.qcow2")
        self.assertEqual(why[viab], f"overlay {self.scan}/via-live.qcow2")
        self.assertNotIn(gone, self.left())

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_unreadable_scan_dir_raises_the_age(self):
        two_days, four_days, ten_days = self.obj(48), self.obj(96), self.obj(240)
        blind = self.scan / "root-mktemp"
        blind.mkdir()
        blind.chmod(0)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4)
        self.assertIn("can't read", err)
        self.assertEqual(self.left(), {two_days, four_days})
        blind.chmod(0o755)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.left(), set())

    @unittest.skipIf(IS_ROOT, "root reads every file")
    def test_unreadable_overlay_raises_the_age(self):
        two_days, ten_days = self.obj(48), self.obj(240)
        ov = self.scan / "vm-run.x.qcow2"                   # a root vm-run's 0600 mktemp overlay, to m
        make_qcow2(ov, backing=str(self.cache / "objects" / two_days))
        ov.chmod(0)
        self.addCleanup(ov.chmod, 0o644)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)
        self.assertIn(str(ov), plan["blind"] if "blind" in plan else err)
        self.assertIn("can't read", err)
        self.assertEqual(self.left(), {two_days})
        ov.chmod(0o644)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4)                             # readable now: kept by rule b
        self.assertEqual(self.left(), {two_days})
        why, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual((why[two_days], blind), (f"overlay {ov}", []))

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_scan_skip_tree_is_not_walked(self):
        two_days, ten_days = self.obj(48), self.obj(240)
        tools = self.scan / "tools"
        blind = tools / "arch-root" / "root"           # the gate's chroot, root's 0700 home
        blind.mkdir(parents=True)
        blind.chmod(0)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4)                             # not skipped: blind, 7-day age
        self.assertEqual(self.left(), {two_days})
        with mock.patch.dict(os.environ, {"VM_STORE_SCAN_SKIP": f"/nowhere {tools}"}):
            rc, plan, err = self.gc(0)
        self.assertEqual(rc, 0, err)
        self.assertNotIn("can't read", err)
        self.assertEqual(self.left(), set())

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_unreadable_dir_in_os_tree_is_not_blind(self):
        two_days, three_days, four_days = self.obj(48), self.obj(72), self.obj(96)
        root = self.scan / "rebuild" / "chroot"              # an OS tree, not in VM_STORE_SCAN_SKIP
        for d in ("usr/bin", "etc", "tmp", "root", "etc/polkit-1/rules.d"):
            (root / d).mkdir(parents=True)
        (root / "usr/lib").mkdir()
        (root / "usr/lib/os-release").write_text("ID=arch\n")
        (root / "etc/os-release").symlink_to("../usr/lib/os-release")
        ov = root / "tmp" / "kept.qcow2"                     # a readable overlay in it still counts
        make_qcow2(ov, backing=str(self.cache / "objects" / three_days))
        for d in ("root", "etc/polkit-1/rules.d"):
            (root / d).chmod(0)
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)
        self.assertEqual(self.left(), {three_days})
        self.assertNotIn("objects stamped in the last 7 days", err)
        self.assertIn("2 dirs inside OS trees", err)
        bad = root / "tmp" / "vm-run.x.qcow2"                 # an unreadable overlay is blind there too
        make_qcow2(bad, backing=str(self.cache / "objects" / three_days))
        bad.chmod(0)
        self.addCleanup(bad.chmod, 0o644)
        _, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual(blind, [str(bad)])
        # Outside an OS tree, an unreadable dir is still blind (rule d).
        (root / "etc/os-release").unlink()
        (root / "usr/lib/os-release").unlink()
        _, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual(sorted(blind), sorted([str(bad), str(root / "root"), str(root / "etc/polkit-1/rules.d")]))

    def sudo_env(self, *unlock, **extra):
        """gc's sudo -n look on, through the fake sudo, which reads UNLOCK as root would."""
        self.sudo_log = self.tmp / "sudo.log"
        return mock.patch.dict(os.environ, {"VM_STORE_SUDO": "auto", "FAKE_SUDO_LOG": str(self.sudo_log),
                                            "FAKE_SUDO_UNLOCK": " ".join(map(str, unlock)), **extra})

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_unreadable_scan_dir_read_with_sudo(self):
        two_days, three_days, four_days, ten_days = self.obj(48), self.obj(72), self.obj(96), self.obj(240)
        hidden = self.scan / "tmp" / "holebug" / "repo-restic"   # a test's root-made 0700 leftover
        (hidden / "sub").mkdir(parents=True)
        (hidden / "data").mkdir()
        (hidden / "data" / "pack").write_bytes(b"x" * 100)
        abs_ov, rel_ov = hidden / "abs.qcow2", hidden / "sub" / "rel.qcow2"
        make_qcow2(abs_ov, backing=str(self.cache / "objects" / two_days))
        make_qcow2(rel_ov, backing=os.path.relpath(self.cache / "objects" / three_days, hidden / "sub"))
        (hidden / "link.qcow2").symlink_to(self.cache / "objects" / four_days)  # a link: not an overlay
        hidden.chmod(0o700)
        (hidden / "sub").chmod(0)
        hidden.chmod(0)
        # sudo -n fails (a password needed): blind as before, the 7-day age.
        with self.sudo_env(hidden, hidden / "sub", FAKE_SUDO_FAIL="1"):
            rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)
        self.assertIn(f"can't read {hidden}", err)
        self.assertIn("no sudo -n look (sudo: a password is required)", err)
        self.assertNotIn("with sudo -n", err)
        self.assertEqual(self.left(), {two_days, three_days, four_days})
        # The helper fails: blind too.
        with self.sudo_env(hidden, hidden / "sub", FAKE_SUDO_HELPER_FAIL="1"):
            rc, plan, err = self.gc(0)
        self.assertIn(f"can't read {hidden}", err)
        self.assertIn("no sudo -n look (fake sudo: helper failed)", err)
        self.assertEqual(self.left(), {two_days, three_days, four_days})
        # VM_STORE_SUDO=0 (the test default): sudo never runs.
        off_log = self.tmp / "sudo-off.log"
        with mock.patch.dict(os.environ, {"FAKE_SUDO_LOG": str(off_log)}):
            rc, plan, err = self.gc(0)
        self.assertIn(f"can't read {hidden}", err)
        self.assertNotIn("sudo", err)
        self.assertFalse(off_log.exists())
        self.sudo_log.unlink()
        # sudo -n reads it: both overlays keep their objects (rule b), no 7-day age.
        with self.sudo_env(hidden, hidden / "sub"):
            rc, plan, err = self.gc(0)
            why, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual(rc, 4, err)
        self.assertNotIn("can't read", err)
        self.assertIn("gc: read 1 unreadable paths with sudo -n", err)
        self.assertEqual(self.left(), {two_days, three_days})
        self.assertEqual((why[two_days], why[three_days], blind), (f"overlay {abs_ov}", f"overlay {rel_ov}", []))
        calls = self.sudo_log.read_text().splitlines()
        self.assertEqual(calls.count("-n true"), 2)              # probed once per run (gc, in_use)
        self.assertEqual(len(calls), 4)
        self.assertEqual(stat_mode(hidden), 0)                   # the fake left it as it was

    @unittest.skipIf(IS_ROOT, "root reads every file")
    def test_unreadable_overlay_read_with_sudo(self):
        two_days, three_days, four_days = self.obj(48), self.obj(72), self.obj(96)
        ov = self.scan / "vm-run.x.qcow2"                   # a root vm-run's 0600 mktemp overlay
        make_qcow2(ov, backing=str(self.cache / "objects" / two_days))
        ov.chmod(0)
        self.addCleanup(ov.chmod, 0o644)
        elsewhere = self.tmp / "root-only"                  # a readable overlay on an unreadable link
        elsewhere.mkdir()
        mid = elsewhere / "mid.qcow2"
        make_qcow2(mid, backing="../cache/objects/" + three_days)
        (elsewhere / "alias.qcow2").symlink_to("mid.qcow2")  # realpathed as root
        top = self.scan / "top.qcow2"
        make_qcow2(top, backing=str(elsewhere / "alias.qcow2"))
        elsewhere.chmod(0)
        with self.sudo_env(ov, elsewhere):
            rc, plan, err = self.gc(0)
            why, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual(rc, 4, err)
        self.assertNotIn("can't read", err)
        self.assertIn("gc: read 2 unreadable paths with sudo -n", err)
        self.assertEqual(self.left(), {two_days, three_days})
        self.assertEqual((why[two_days], why[three_days], blind), (f"overlay {ov}", f"overlay {top}", []))

    def test_version_kept_whole(self):
        a, b, c = self.obj(1), self.obj(100, kind="file"), self.obj(100)
        other = self.obj(100)
        self.version("v", "g" + "1" * 16, [a], [b])
        self.version("w", "g" + "2" * 16, [c])
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4)
        self.assertEqual(self.left(), {a, b})
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertIn("version v@g1111111111111111", why[b])
        self.assertNotIn(other, self.left())

    VA, VB, VC = "g" + "a" * 16, "g" + "b" * 16, "g" + "c" * 16

    def test_shared_sidecar_keeps_no_other_version(self):
        # A and B share the sidecar s (OVMF vars alike), B and C share t: an overlay on A's
        # disk keeps A whole, s with it, and no more (no cascade A -> s -> B -> t -> C).
        a1, b1, c1 = self.obj(100), self.obj(100), self.obj(100)
        s, t = self.obj(100, kind="file"), self.obj(100, kind="file")
        self.version("va", self.VA, [a1], [s])
        self.version("vb", self.VB, [b1], [s, t])
        self.version("vc", self.VC, [c1], [t])
        ov = self.scan / "ov.qcow2"
        make_qcow2(ov, backing=str(self.cache / "objects" / a1))
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(set(why), {a1, s})
        self.assertEqual(why[a1], f"overlay {ov}")
        self.assertEqual(why[s], f"version va@{self.VA} ({a1[:19]}…: overlay {ov})")
        # A shared object in use keeps itself only: s used just now, no overlay.
        ov.unlink()
        os.utime(self.cache / "used" / s)
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(set(why), {s})
        self.assertTrue(why[s].startswith("used "))
        # So is a disk linked by hand, and a QEMU lock: a shared one keeps itself, its own its version.
        (self.vms / "full").mkdir()
        (self.vms / "full" / "t.file").symlink_to(self.cache / "objects" / t)
        release = self.hold(self.cache / "objects" / c1, 100)
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(set(why), {s, t, c1})
        self.assertEqual((why[t], why[c1]), (f"linked from {self.vms / 'full' / 't.file'}", "qemu lock"))
        (self.vms / "full" / "t.file").unlink()
        release()
        # The overlay back: gc evicts B's and C's own objects (and t), not A's.
        make_qcow2(ov, backing=str(self.cache / "objects" / a1))
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)                         # cap 0: A and s stay
        self.assertEqual(self.left(), {a1, s})

    def test_overlay_on_a_shared_base_keeps_its_chain(self):
        # A and B share a base disk and a sidecar; each has its own top.
        base = self.obj(100)
        top_a, top_b = self.obj(100, backing=base), self.obj(100, backing=base)
        s = self.obj(100, kind="file")
        self.version("va", self.VA, [[base, top_a]], [s])
        self.version("vb", self.VB, [[base, top_b]], [s])
        ov = self.scan / "ov.qcow2"
        make_qcow2(ov, backing=str(self.cache / "objects" / top_a))
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(set(why), {base, top_a, s})                # the chain (rule b) and A whole (rule e)
        self.assertEqual((why[base], why[top_a]), (f"overlay {ov}", f"overlay {ov}"))
        self.assertTrue(why[s].startswith(f"version va@{self.VA} ({top_a[:19]}…"), why[s])
        # An overlay on the shared base alone keeps the base, neither version.
        ov.unlink()
        make_qcow2(ov, backing=str(self.cache / "objects" / base))
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(set(why), {base})
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)
        self.assertEqual(self.left(), {base})

    def test_protect_keeps_ensures_version_whole(self):
        a1, b1, s = self.obj(100), self.obj(100), self.obj(100, kind="file")
        self.version("va", self.VA, [a1], [s])
        self.version("vb", self.VB, [b1], [s])
        why, _ = vs.in_use(vs.Config(), self.store, protect={a1, s})       # ensure's set(objs)
        self.assertEqual(why, {a1: "this ensure's version", s: "this ensure's version"})
        why, _ = vs.in_use(vs.Config(), self.store, protect={a1})
        self.assertEqual(set(why), {a1, s})
        self.assertEqual(why[s], f"version va@{self.VA} ({a1[:19]}…: this ensure's version)")
        why, _ = vs.in_use(vs.Config(), self.store, protect={s})          # a shared one alone: itself
        self.assertEqual(set(why), {s})

    def test_floor_counts(self):
        a, b, c = self.obj(72), self.obj(48), self.obj(30)
        use0 = self.store.use()
        base = 10 * MiB

        def free(_path):
            return base + (use0 - self.store.use())       # what eviction gives back
        with mock.patch.object(vs, "free_bytes", free), \
                mock.patch.dict(os.environ, {"VM_STORE_FLOOR": str(base + MiB + MiB // 2)}):
            rc, plan, err = self.gc(10 ** 12)
        self.assertEqual(rc, 0, err)
        self.assertEqual(plan["evicted"], [a, b])
        self.assertEqual(self.left(), {c})

    def test_mirror_prunes_only_and_master_refuses(self):
        rc, out, err = self.run_vs("gc")                   # the mirror: retention, no eviction
        self.assertEqual(rc, 0, err)
        self.assertIn("keep=1", out)
        master = self.tmp / "master"
        (master / "objects").mkdir(parents=True)
        (master / "store.json").write_text('{"schema": 1, "role": "master"}')
        rc, _, err = self.run_vs("gc", root=master)
        self.assertEqual(rc, 1)
        self.assertIn("Bigfoot keeps every version", err)

    def test_everything_in_use_is_no_room(self):
        self.obj(1), self.obj(2)
        rc, _, err = self.gc(MiB)
        self.assertEqual(rc, 4)
        self.assertIn("in use", err)


    def link_version(self, guest, vid, objs, dangling=False):
        """vms/GUEST -> live/GUEST/VID/GUEST, as link (or a hand-made link) leaves it."""
        self.version(guest, vid, objs)
        leaf = self.cache / "live" / guest / vid / guest
        if not dangling:
            leaf.mkdir(parents=True)
            (leaf.parent / "objects").symlink_to("../../../objects")
            for i, o in enumerate(objs):
                (leaf / f"d{i}.qcow2").symlink_to(f"../objects/{o}")
        (self.vms / guest).symlink_to(leaf)
        return leaf

    def test_rule_f_keeps_what_vms_links_to(self):
        a, b, c, d = self.obj(100), self.obj(100), self.obj(100), self.obj(100)
        leaf = self.link_version("lk", "g" + "3" * 16, [a, b])
        (self.vms / "full").mkdir()                          # a real folder with a disk linked by hand
        (self.vms / "full" / "full.qcow2").symlink_to(self.cache / "objects" / c)
        e = self.obj(100)
        sub = self.link_version("sv", "g" + "6" * 16, [e])
        (self.vms / "sv").unlink()
        (self.vms / "full" / "sub").symlink_to(sub)           # a folder linked inside a real one
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 4, err)
        self.assertEqual(self.left(), {a, b, c, e})
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(why[a], f"linked from {self.vms / 'lk'}")
        self.assertEqual(why[c], f"linked from {self.vms / 'full' / 'full.qcow2'}")
        self.assertTrue(leaf.is_dir())
        self.assertNotIn(d, self.left())
        # Linked elsewhere (link re-pointed it): the old version goes like any other.
        (self.vms / "lk").unlink()
        (self.vms / "full" / "full.qcow2").unlink()
        (self.vms / "full" / "sub").unlink()
        rc, plan, err = self.gc(0)
        self.assertEqual(rc, 0, err)
        self.assertEqual(self.left(), set())
        self.assertFalse(leaf.parent.exists())

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_unreadable_vms_dir_raises_the_age(self):
        """A link in a vms/G dir gc can't read (a sudo compare.py's 0700 one): rule d."""
        two_days, ten_days = self.obj(48), self.obj(240)
        (self.vms / "full").mkdir()
        for mode in (0, 0o400):                              # unlistable, then listed but not searchable
            hidden = self.vms / "full" / "root-0700"
            hidden.mkdir()
            (hidden / "full.qcow2").symlink_to(self.cache / "objects" / two_days)
            hidden.chmod(mode)
            rc, plan, err = self.gc(0)
            self.assertEqual(rc, 4, (mode, err))
            self.assertIn("can't read", err)
            self.assertIn(f"can't read {hidden}", err)
            self.assertEqual(self.left(), {two_days}, mode)  # kept by the 7-day age
            why, blind = vs.in_use(vs.Config(), self.store)
            self.assertIn("7-day age", why[two_days])
            hidden.chmod(0o755)
            why, blind = vs.in_use(vs.Config(), self.store)  # readable: kept by rule f
            self.assertEqual((why[two_days], blind), (f"linked from {hidden / 'full.qcow2'}", []))
            shutil.rmtree(hidden)
        self.assertNotIn(ten_days, self.left())
        self.vms.chmod(0)                                    # vms/ itself
        _, blind = vs.in_use(vs.Config(), self.store)
        self.assertEqual(blind, [str(self.vms)])
        self.vms.chmod(0o755)

    @unittest.skipIf(IS_ROOT, "root reads every directory")
    def test_unreadable_vms_dir_read_with_sudo(self):
        """A link in a vms/G dir gc can't read, found by its sudo -n look: rule f, no 7-day age."""
        two_days, four_days, ten_days = self.obj(48), self.obj(96), self.obj(240)
        (self.vms / "full").mkdir()
        sudo_log = self.tmp / "sudo.log"
        for mode in (0, 0o400):                              # unlistable, then listed but not searchable
            hidden = self.vms / "full" / "root-0700"
            (hidden / "deep").mkdir(parents=True)
            (hidden / "deep" / "full.qcow2").symlink_to(self.cache / "objects" / two_days)
            (hidden / "deep").chmod(mode)
            hidden.chmod(mode)
            with mock.patch.dict(os.environ, {"VM_STORE_SUDO": "auto", "FAKE_SUDO_FAIL": "1"}):
                _, blind = vs.in_use(vs.Config(), self.store)
            self.assertTrue(blind, mode)                     # sudo fails: blind as before
            with mock.patch.dict(os.environ, {"VM_STORE_SUDO": "auto", "FAKE_SUDO_LOG": str(sudo_log),
                                              "FAKE_SUDO_UNLOCK": f"{hidden} {hidden / 'deep'}"}):
                rc, plan, err = self.gc(0)
                why, blind = vs.in_use(vs.Config(), self.store)
            self.assertEqual(rc, 4, (mode, err))
            self.assertNotIn("can't read", err)
            self.assertIn("gc: read 1 unreadable paths with sudo -n", err)
            self.assertEqual((why[two_days], blind), (f"linked from {hidden / 'deep' / 'full.qcow2'}", []), mode)
            self.assertNotIn(four_days, self.left())         # no 7-day age
            hidden.chmod(0o755)
            (hidden / "deep").chmod(0o755)
            shutil.rmtree(hidden)
        self.assertEqual(self.left(), {two_days})
        (self.vms / "lk").symlink_to(self.cache / "objects" / two_days)
        self.vms.chmod(0)                                    # vms/ itself
        with mock.patch.dict(os.environ, {"VM_STORE_SUDO": "auto", "FAKE_SUDO_UNLOCK": str(self.vms)}):
            why, blind = vs.in_use(vs.Config(), self.store)
        self.vms.chmod(0o755)
        self.assertEqual((why[two_days], blind), (f"linked from {self.vms / 'lk'}", []))

    def test_linked_live_dir_is_never_removed(self):
        a, b = self.obj(100), self.obj(100)
        leaf = self.link_version("lk", "g" + "4" * 16, [a, b])
        (self.cache / "objects" / b).unlink()                 # half evicted before rule f existed
        rc, plan, err = self.gc(10 ** 12)
        self.assertEqual(rc, 0, err)
        self.assertTrue(leaf.is_dir())                       # vms/lk doesn't dangle
        self.assertEqual(self.left(), {a})
        dl = self.obj(100)
        self.link_version("gone", "g" + "5" * 16, [dl], dangling=True)
        rc, plan, err = self.gc(0)
        self.assertEqual(self.left(), {a, dl}, err)
        why, _ = vs.in_use(vs.Config(), self.store)
        self.assertEqual(why[dl], f"linked from {self.vms / 'gone'}")


# --- 7b: link --------------------------------------------------------------------

class TestLink(StoreTest):
    """vm-store link on a cache host: its own BKO_WORK, whose vms/ holds links only."""

    def setUp(self):
        super().setUp()
        self.init_cache()
        self.cwork = self.tmp / "cwork"
        self.cvms = self.cwork / "vms"
        self.cvms.mkdir(parents=True)

    def link(self, *argv, root=None):
        with mock.patch.dict(os.environ, {"BKO_WORK": str(self.cwork)}):
            return self.run_vs("link", *argv, root=root or self.cache)

    def update(self, name, updates):
        g = self.vms / name
        (g / f"{name}.qcow2").unlink()
        make_disk(g / f"{name}.qcow2", 900 + updates)
        write_state(g, [f"{name}.qcow2"], updates=updates)
        rc, out, err = self.run_vs("publish", name)
        self.assertEqual(rc, 0, err)
        return out.split()[1]

    def test_link_and_relink(self):
        self.guest("g1")
        _, out, _ = self.run_vs("publish", "g1")
        v1 = out.split()[1]
        rc, out, err = self.link("g1")
        self.assertEqual((rc, out), (0, f"g1 {v1}\n"), err)
        p = self.cvms / "g1"
        self.assertTrue(p.is_symlink())
        self.assertEqual(os.readlink(p), str(self.cache / "live" / "g1" / v1 / "g1"))
        self.assertEqual(json.loads((p / ".vm-store.json").read_text())["version"], v1)
        self.assertEqual(sha(p / "g1.qcow2"), sha(self.vms / "g1" / "g1.qcow2"))
        # Up to date: nothing changes, not even the link's inode.
        ino = os.lstat(p).st_ino
        self.assertEqual(self.link("g1")[:2], (0, f"g1 {v1}\n"))
        self.assertEqual(os.lstat(p).st_ino, ino)
        # A new version on the mirror: --all re-points every link of ours.
        v2 = self.update("g1", 1)
        rc, out, err = self.link("--all")
        self.assertEqual((rc, out), (0, f"g1 {v2}\n"), err)
        self.assertEqual(os.readlink(p), str(self.cache / "live" / "g1" / v2 / "g1"))
        self.assertIn(f"(was {v1})", err)
        self.assertEqual([n for n in os.listdir(self.cvms) if n.startswith(".")], [])
        # An explicit version (a rollback) too.
        rc, out, err = self.link(f"g1@{v1}")
        self.assertEqual((rc, os.readlink(p)), (0, str(self.cache / "live" / "g1" / v1 / "g1")), err)

    def test_gc_keeps_the_linked_version_only(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.assertEqual(self.link("g1")[0], 0, self.last_err)
        v2 = self.update("g1", 1)
        self.assertEqual(self.link("g1")[0], 0, self.last_err)
        for o in os.listdir(self.cache / "used"):          # all long unused
            t = time.time() - 30 * 86400
            os.utime(self.cache / "used" / o, (t, t))
        with mock.patch.dict(os.environ, {"BKO_WORK": str(self.cwork), "VM_STORE_CAP": "0"}):
            rc, out, err = self.run_vs("gc", root=self.cache)
        self.assertEqual(rc, 4, err)                        # what is linked can't go
        # ...and only that: v1 shares its sidecar objects with v2, yet its disk went (rule f after e).
        m = self.manifest(self.cache, "g1", v2)
        self.assertEqual(set(vs.Store(self.cache, vs.Config()).object_names()), set(vs.manifest_objects(m)))
        self.assertTrue((self.cvms / "g1" / "g1.qcow2").is_file())

    def test_hand_made_and_dangling_links_are_replaced(self):
        self.guest("g1")
        _, out, _ = self.run_vs("publish", "g1")
        v1 = out.split()[1]
        dead = subprocess.run([sys.executable, "-c", "import os; print(os.getpid())"], capture_output=True,
                              text=True).stdout.strip()
        stale = self.cvms / f".g1.vm-store-link.{dead}"     # a killed link's temp link
        stale.symlink_to(self.cache / "live" / "g1" / v1 / "g1")
        (self.cvms / "g1").symlink_to(self.cache / "live" / "g1" / ("g" + "0" * 16) / "g1")   # a VID long gone
        self.assertEqual(self.link("--all"), (0, f"g1 {v1}\n", self.last_err))
        self.assertTrue((self.cvms / "g1" / "g1.qcow2").is_file())
        self.assertFalse(os.path.lexists(stale))

    def test_refusals(self):
        self.guest("g1")
        self.guest("g2")
        self.run_vs("publish", "g1")
        self.run_vs("publish", "g2")
        (self.cvms / "g1").mkdir()                            # a full guest folder
        (self.cvms / "g1" / "g1.qcow2").write_bytes(b"mine")
        (self.cvms / "g2").symlink_to(self.vms / "g2")        # a link of someone else's
        n = len(self.rsync_calls())
        rc, out, err = self.link("g1", "g2")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("not a link", err)
        self.assertIn("remove it by hand", err)
        self.assertEqual((self.cvms / "g1" / "g1.qcow2").read_bytes(), b"mine")
        self.assertEqual(os.readlink(self.cvms / "g2"), str(self.vms / "g2"))
        self.assertEqual(len(self.rsync_calls()), n)          # refused before fetching anything
        self.assertEqual(self.link("--all")[:2], (0, ""))     # neither is one of ours
        self.assertEqual(self.link()[0], 2)
        self.assertEqual(self.link("g1", "--all")[0], 2)
        rc, _, err = self.link("g1", root=self.mirror)
        self.assertEqual(rc, 1)
        self.assertIn("runs on a cache", err)

    def test_refused_while_a_vm_of_it_runs(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.assertEqual(self.link("g1")[0], 0, self.last_err)
        p = self.cvms / "g1"
        old = os.readlink(p)
        v2 = self.update("g1", 1)
        release = self.hold(os.path.realpath(p / "g1.qcow2"), 100)   # vm-run --ram on the old version
        rc, out, err = self.link("g1")
        self.assertEqual((rc, out), (3, ""), err)
        self.assertIn("a QEMU program has g1.qcow2 open", err)
        self.assertEqual(os.readlink(p), old)
        self.assertTrue((self.cache / "live" / "g1" / v2 / "g1").is_dir())   # fetched all the same
        release()
        self.assertEqual(self.link("g1")[:2], (0, f"g1 {v2}\n"), self.last_err)

    def test_refused_while_a_comparison_of_it_runs(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.assertEqual(self.link("g1")[0], 0, self.last_err)
        self.update("g1", 1)
        proc = self.tmp / "proc" / "4242"
        proc.mkdir(parents=True)
        (proc / "cmdline").write_bytes(b"python3\0/x/testvm/compare/compare.py\0--keep\0g1\0")
        with mock.patch.object(vs, "glob_proc", return_value=[str(proc)]):
            rc, _, err = self.link("g1")
        self.assertEqual(rc, 3, err)
        self.assertIn("a comparison of g1 runs (pid 4242)", err)
        (proc / "cmdline").write_bytes(b"python3\0/x/testvm/compare/compare.py\0g2\0")
        with mock.patch.object(vs, "glob_proc", return_value=[str(proc)]):
            self.assertEqual(self.link("g1")[0], 0, self.last_err)

    def test_dry_run_and_offline(self):
        self.guest("g1")
        _, out, _ = self.run_vs("publish", "g1")
        v1 = out.split()[1]
        rc, out, err = self.link("g1", "--dry-run")
        self.assertEqual((rc, out), (0, f"g1 {v1}\n"), err)
        self.assertIn("would link it to", err)
        self.assertFalse(os.path.lexists(self.cvms / "g1"))
        self.assertEqual(os.listdir(self.cache / "live"), [])
        rc, _, err = self.link("g1", "--offline")              # nothing cached yet
        self.assertEqual(rc, 1, err)
        self.assertFalse(os.path.lexists(self.cvms / "g1"))
        self.assertEqual(self.link("g1")[0], 0)
        self.assertEqual(self.link("g1", "--offline")[:2], (0, f"g1 {v1}\n"))


# --- 7c: the farm: relink-caches, publish's relink, status --farm --------------------

HOSTS_ROWS = [
    {"name": "chopin", "ssh": "m@chopin.local", "roles": ["build", "fleet", "store-mirror"], "enabled": True},
    {"name": "cinqcent", "ssh": "m@cinqcent.local", "roles": ["build", "cache"], "enabled": True, "arch": "amd64"},
    {"name": "copland", "ssh": "m@copland.local", "roles": ["cache"], "enabled": True},
    {"name": "czerny", "ssh": "m@czerny.local", "roles": ["cache"], "enabled": False},
    {"name": "armbox", "ssh": "m@armbox.local", "roles": ["cache"], "enabled": True, "arch": "arm64"},
    {"name": "bigfoot", "ssh": "m@elsewhere.local", "roles": ["cache"], "enabled": True},
    {"name": "sneaky", "ssh": "m@bigfoot.local", "roles": ["cache"], "enabled": True},
    {"name": "sneaky2", "ssh": "bigfoot.local", "roles": ["cache"], "enabled": True},
]


# --- share: Chopin's full vms/ onto the mirror's objects (section 3.0a) -------------

def can_dedupe(d):
    """Whether D's file system takes FIDEDUPERANGE (XFS with reflink, btrfs)."""
    if not LINUX:
        return False
    a, b = Path(d) / ".dedupe-probe-a", Path(d) / ".dedupe-probe-b"
    try:
        data = os.urandom(65536)
        a.write_bytes(data)
        b.write_bytes(data)
        vs.dedupe(a, b)
        return True
    except (OSError, vs.StoreError):
        return False
    finally:
        for p in (a, b):
            with contextlib.suppress(OSError):
                p.unlink()


class TestShare(StoreTest):
    def setUp(self):
        super().setUp()
        self.env_plain = mock.patch.dict(os.environ, {"VM_STORE_COPY": "plain"})
        self.env_plain.start()
        self.addCleanup(self.env_plain.stop)

    def fake_fs(self):
        """Where the kernel calls can't run (the Mac, tmpfs): every disk unshared, and
        dedupe a no-op that records its calls."""
        calls = []
        for p in (mock.patch.object(vs.sys, "platform", "linux"),
                  mock.patch.object(vs, "unshared", lambda a, b: 0 if calls else os.path.getsize(a)),
                  mock.patch.object(vs, "dedupe", lambda a, b: calls.append((str(a), str(b))))):
            p.start()
            self.addCleanup(p.stop)
        return calls

    def test_not_stored_differs_busy(self):
        self.fake_fs()
        self.guest("unpub")
        g = self.guest("changed")
        self.assertEqual(self.run_vs("publish", "changed")[0], 0)
        with open(g / "changed.qcow2", "r+b") as f:     # same size, other bytes, same image-state
            f.seek(600)
            f.write(b"\x5a" * 16)
        rc, out, err = self.run_vs("share", "unpub", "changed")
        self.assertEqual(rc, 0, err)
        self.assertIn("unpub - not-stored", out)
        self.assertIn("differs", out.splitlines()[1])
        self.guest("held")
        self.assertEqual(self.run_vs("publish", "held")[0], 0)
        with open(self.vms / "held" / ".vm-update.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            rc, out, err = self.run_vs("share", "held")
        self.assertEqual(rc, 3, err)
        self.assertIn("busy", out)
        release = self.hold(self.vms / "held" / "held.qcow2", 100)   # a QEMU reader
        rc, out, _ = self.run_vs("share", "held")
        self.assertEqual((rc, "busy" in out), (3, True))
        release()
        with open(self.vms / ".vm-update.fleet.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_SH)
            self.assertEqual(self.run_vs("share", "held")[0], 3)

    def test_dry_run_changes_nothing(self):
        calls = self.fake_fs()
        self.guest("debian13")
        self.assertEqual(self.run_vs("publish", "debian13")[0], 0)
        rc, out, err = self.run_vs("share", "--all", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("debian13 ", out)
        self.assertIn(" would-share ", out)
        self.assertEqual(calls, [])

    def test_dry_run_counts_a_same_size_other_bytes_disk_as_differs(self):
        # Chopin 2026-11-30: a size-only dry run promised 58.51 GiB the real run refused
        calls = self.fake_fs()
        g = self.guest("changed")
        self.assertEqual(self.run_vs("publish", "changed")[0], 0)
        with open(g / "changed.qcow2", "r+b") as f:
            f.seek(600)
            f.write(b"\x5a" * 16)
        rc, out, err = self.run_vs("share", "changed", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("differs", out)
        self.assertIn("would free 0.00 GiB in 0 guests", err)
        rc, out, err = self.run_vs("share", "changed", "--dry-run", "--blocks")
        self.assertEqual(rc, 0, err)
        self.assertIn("would-share-blocks", out)
        self.assertEqual(calls, [])

    def test_verify_takes_a_blocks_shared_disk_its_record_vouches_for(self):
        self.fake_fs()
        g = self.guest("moved")
        self.assertEqual(self.run_vs("publish", "moved")[0], 0)
        with open(g / "moved.qcow2", "r+b") as f:       # other bytes, all in the object's extents
            f.seek(600)
            f.write(b"\x5a" * 16)
        with mock.patch.object(vs, "unshared", lambda a, b: 0):
            rc, out, err = self.run_vs("share", "moved", "--verify")
            self.assertEqual(rc, 5, err)                # its image-state doesn't vouch: a mismatch
            st = json.loads((g / "image-state").read_text())
            st["sha256"]["moved.qcow2"] = vs.sha256_file(g / "moved.qcow2")
            (g / "image-state").write_text(json.dumps(st))
            rc, out, err = self.run_vs("share", "moved", "--verify")
        self.assertEqual(rc, 0, err)
        self.assertIn("already", out)

    def test_mismatch_stops_the_run(self):
        self.fake_fs()
        for n in ("a1", "b2"):
            self.guest(n)
            self.assertEqual(self.run_vs("publish", n)[0], 0)
        with mock.patch.object(vs, "dedupe", side_effect=vs.Mismatch("bytes differ")):
            rc, out, err = self.run_vs("share", "a1", "b2")
        self.assertEqual(rc, 5)
        self.assertIn("MISMATCH", err)
        self.assertNotIn("b2", out + err)

    def test_refuses_off_linux_and_needs_a_choice(self):
        self.assertEqual(self.run_vs("share")[0], 2)
        if not LINUX:
            rc, _, err = self.run_vs("share", "--all")
            self.assertEqual(rc, 1)
            self.assertIn("Linux", err)

    def test_real_dedupe(self):
        if not can_dedupe(self.tmp):
            self.skipTest("this file system can't dedupe (run on the hosts' XFS: TMPDIR=/bkoscratch/...)")
        g = self.guest("debian13", disks=["debian13.qcow2", "zroot-b.qcow2"])
        (g / "notes.iso").write_bytes(os.urandom(4096))
        self.assertEqual(self.run_vs("publish", "debian13")[0], 0)
        m = self.manifest(self.mirror, "debian13")
        for d in m["disks"]:                       # cp (coreutils 9) reflinks even a "plain" copy:
            with open(g / d["name"], "r+b") as f:  # rewriting in place un-shares it, as a restore would
                data = f.read()
                f.seek(0)
                f.write(data)
        os.sync()                                  # FIEMAP sees no blocks until they're allocated
        keep = {p.name: (p.stat().st_ino, p.stat().st_mtime_ns, stat_mode(p), sha(p)) for p in g.iterdir()}
        for d in m["disks"]:
            self.assertGreater(vs.unshared(g / d["name"], self.mirror / "objects" / d["chain"][0]), 0)
        rc, out, err = self.run_vs("share", "debian13", "--json")
        self.assertEqual(rc, 0, err)
        r = json.loads(out)
        self.assertEqual(r["guests"][0]["result"], "shared")
        self.assertGreater(r["freed"], 0)
        for d in m["disks"]:
            self.assertEqual(vs.unshared(g / d["name"], self.mirror / "objects" / d["chain"][0]), 0)
        self.assertEqual({p.name: (p.stat().st_ino, p.stat().st_mtime_ns, stat_mode(p), sha(p)) for p in g.iterdir()}, keep)
        rc, out, err = self.run_vs("share", "debian13", "--verify")
        self.assertEqual(rc, 0, err)
        self.assertIn("already", out)
        # A write after sharing un-shares only the guest's copy: the object keeps its bytes.
        obj = self.mirror / "objects" / m["disks"][0]["chain"][0]
        osum = sha(obj)
        with open(g / "debian13.qcow2", "r+b") as f:
            f.seek(4096)
            f.write(b"\x11" * 4096)
        self.assertEqual(sha(obj), osum)

    def test_real_blocks(self):
        """Another layout of the same blocks (as another host's commit leaves it):
        share --blocks maps the blocks in common and changes no byte."""
        if not can_dedupe(self.tmp):
            self.skipTest("this file system can't dedupe")
        g = self.guest("arch")
        disk = g / "arch.qcow2"
        with open(disk, "ab") as f:
            f.write(os.urandom(8 * 65536))         # blocks of data to share
        write_state(g, ["arch.qcow2"])
        self.assertEqual(self.run_vs("publish", "arch")[0], 0)
        data = disk.read_bytes()
        with open(disk, "r+b") as f:               # one new block first: every other block moves
            f.write(os.urandom(65536) + data[:-65536])
        os.sync()
        want, ino = sha(disk), disk.stat().st_ino
        rc, out, err = self.run_vs("share", "arch")
        self.assertEqual(rc, 0, err)
        self.assertIn("differs", out)
        rc, out, err = self.run_vs("share", "arch", "--blocks", "--json")
        self.assertEqual(rc, 0, err)
        r = json.loads(out)
        self.assertEqual(r["guests"][0]["result"], "shared-blocks")
        self.assertGreaterEqual(r["freed"], 7 * 65536)
        self.assertEqual((sha(disk), disk.stat().st_ino), (want, ino))


class TestCacheHosts(StoreTest):
    """Where relink-caches and status --farm take the cache hosts from."""

    def hosts(self, rows=HOSTS_ROWS, text=None, env=None):
        path = self.tmp / "hosts.json"
        path.write_text(text if text is not None else json.dumps({"v": 1, "hosts": rows}))
        with mock.patch.object(vs, "HOSTS_JSON", path), mock.patch.dict(os.environ, env or {}), \
                contextlib.redirect_stderr(io.StringIO()) as err:
            if env is None:
                os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            got = vs.cache_hosts(vs.Config())
        self.last_err = err.getvalue()
        return got

    def test_hosts_json_rows(self):
        self.assertEqual(self.hosts(), [("cinqcent", "m@cinqcent.local"), ("copland", "m@copland.local")])
        for n in ("bigfoot", "sneaky", "sneaky2"):            # by name, by ssh target, by its host
            self.assertIn(f"warning: {n}=", self.last_err)
        self.assertNotIn("czerny", self.last_err)

    def test_cache_skip_rows(self):
        rows = [HOSTS_ROWS[0], dict(HOSTS_ROWS[1], cache_skip=["mint22", "oi2610"]), HOSTS_ROWS[2]]
        got = self.hosts(rows)
        self.assertEqual(got, [("cinqcent", "m@cinqcent.local"), ("copland", "m@copland.local")])
        self.assertEqual(dict(got), {"cinqcent": "m@cinqcent.local", "copland": "m@copland.local"})
        self.assertEqual([h.skip for h in got], [{"mint22", "oi2610"}, set()])
        self.assertEqual([vs.cache_skip_of(h) for h in got] + [vs.cache_skip_of(("x", "m@x"))],
                         [{"mint22", "oi2610"}, set(), set()])
        with mock.patch.object(vs, "HOSTS_JSON", self.tmp / "hosts.json"), mock.patch.dict(os.environ, {}), \
                contextlib.redirect_stderr(io.StringIO()):
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            self.assertEqual(vs.pick_hosts(vs.Config(), ["cinqcent"])[0].skip, {"mint22", "oi2610"})
        self.assertEqual(self.hosts(env={"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"})[0].skip, set())  # none
        for bad in ("mint22", ["mint22", "no such/guest"], [7], {"mint22": True}):
            with self.assertRaises(vs.StoreError) as cm:
                self.hosts([dict(HOSTS_ROWS[1], cache_skip=bad)])
            self.assertIn("cinqcent's cache_skip is not a list of guest names", str(cm.exception))
        self.assertEqual(self.hosts([dict(HOSTS_ROWS[1], cache_skip=None)])[0].skip, set())   # null: none
        # A row the cache hosts leave out isn't checked here (hosts.py check's job).
        self.assertEqual(self.hosts([dict(HOSTS_ROWS[3], cache_skip=7)]), [])

    def test_bigfoot_guard_takes_the_configured_host_too(self):
        rows = [{"name": "odd", "ssh": "m@nas.local", "roles": ["cache"], "enabled": True}]
        with mock.patch.dict(os.environ, {"VM_STORE_BIGFOOT_HOST": "m@nas.local"}):
            self.assertEqual(self.hosts(rows), [])
        self.assertIn("is Bigfoot", self.last_err)

    def test_environment_wins(self):
        env = {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local bigfoot=m@x.local nas=m@bigfoot.local cage=m@other"}
        self.assertEqual(self.hosts(text="not json", env=env), [("cage", "m@cage.local")])
        self.assertEqual(self.hosts(text="not json", env={"VM_STORE_CACHE_HOSTS": ""}), [])
        with self.assertRaises(vs.Usage):
            self.hosts(env={"VM_STORE_CACHE_HOSTS": "cage"})

    def test_missing_or_broken_hosts_json(self):
        for text in ("{not json", '{"v": 1}'):
            with self.assertRaises(vs.StoreError) as cm:
                self.hosts(text=text)
            self.assertIn("hosts.json", str(cm.exception))
        with mock.patch.object(vs, "HOSTS_JSON", self.tmp / "none.json"), self.assertRaises(vs.StoreError) as cm:
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            vs.cache_hosts(vs.Config())
        self.assertIn("VM_STORE_CACHE_HOSTS", str(cm.exception))
        with mock.patch.object(vs, "HOSTS_JSON", self.tmp / "none.json"):
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            self.assertEqual(self.run_vs("relink-caches")[0], 1)

    def test_hosts_filter(self):
        with mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local copland=m@copland.local "
                                          "bigfoot=m@bigfoot.local"}):
            cfg = vs.Config()
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(vs.pick_hosts(cfg, ["copland"]), [("copland", "m@copland.local")])
                self.assertEqual(vs.pick_hosts(cfg, ["cage,copland"]), vs.pick_hosts(cfg, []))
                for bad in (["nope"], ["bigfoot"]):
                    with self.assertRaises(vs.Usage):
                        vs.pick_hosts(cfg, bad)
            rc, _, err = self.run_vs("relink-caches", "--hosts", "cage,nope")
        self.assertEqual(rc, 2, err)
        self.assertIn("not a cache host: nope", err)


class TestMirrorSources(StoreTest):
    """F17 (FD5): a cache's default sources are hosts.json's store-mirror rows, not a name."""

    def sources(self, rows=HOSTS_ROWS, text=None, env=None):
        path = self.tmp / "hosts.json"
        path.write_text(text if text is not None else json.dumps({"v": 1, "hosts": rows}))
        with mock.patch.object(vs, "HOSTS_JSON", path), mock.patch.dict(os.environ, env or {}), \
                contextlib.redirect_stderr(io.StringIO()) as err:
            if not (env or {}).get("VM_STORE_SOURCES"):
                os.environ.pop("VM_STORE_SOURCES", None)
            cfg = vs.Config()
            got = [repr(s) for s in cfg.sources]
        self.last_err = err.getvalue()
        return got

    def test_role_not_name(self):
        self.assertEqual(self.sources(), ["chopin=m@chopin.local:/bkoscratch/bko-store"])
        rows = [dict(HOSTS_ROWS[1], roles=["cache", "store-mirror"]), HOSTS_ROWS[0], HOSTS_ROWS[2]]
        self.assertEqual(self.sources(rows), ["cinqcent=m@cinqcent.local:/bkoscratch/bko-store",
                                              "chopin=m@chopin.local:/bkoscratch/bko-store"])     # table order
        renamed = [dict(HOSTS_ROWS[0], name="chopin2", ssh="m@10.0.0.9")]
        self.assertEqual(self.sources(renamed), ["chopin2=m@10.0.0.9:/bkoscratch/bko-store"])
        off = [dict(HOSTS_ROWS[0], enabled=False), dict(HOSTS_ROWS[2], roles=["store-mirror"])]
        self.assertEqual(self.sources(off), ["copland=m@copland.local:/bkoscratch/bko-store"])
        self.assertEqual(self.sources([HOSTS_ROWS[0], HOSTS_ROWS[0]]), ["chopin=m@chopin.local:/bkoscratch/bko-store"])

    def test_the_real_table_gives_the_old_default(self):
        with mock.patch.dict(os.environ, {}):
            os.environ.pop("VM_STORE_SOURCES", None)
            got = [repr(s) for s in vs.Config().sources]
        self.assertEqual(got, ["chopin=m@chopin.local:/bkoscratch/bko-store"])

    def test_never_bigfoot(self):
        rows = [{"name": "bigfoot", "ssh": "m@elsewhere.local", "roles": ["store-mirror"], "enabled": True},
                {"name": "sneaky", "ssh": "bigfoot.local", "roles": ["store-mirror"], "enabled": True},
                {"name": "nas", "ssh": "m@nas.local", "roles": ["store-mirror"], "enabled": True}, HOSTS_ROWS[0]]
        self.assertEqual(self.sources(rows, env={"VM_STORE_BIGFOOT_HOST": "m@nas.local"}),
                         ["chopin=m@chopin.local:/bkoscratch/bko-store"])
        for n in ("bigfoot", "sneaky", "nas"):
            self.assertIn(f"warning: {n}=", self.last_err)
        self.assertNotIn("warning: chopin", self.last_err)

    def test_environment_wins(self):
        env = {"VM_STORE_SOURCES": f"a={self.mirror} b=m@x.local:/s"}
        self.assertEqual(self.sources(text="not json", env=env), [f"a={self.mirror}", "b=m@x.local:/s"])

    def test_bad_table_is_an_error_but_only_when_a_source_is_needed(self):
        cases = ("{not json", '{"v": 1}', json.dumps({"hosts": [HOSTS_ROWS[1]]}),
                 json.dumps({"hosts": [dict(HOSTS_ROWS[0], enabled=False)]}),
                 json.dumps({"hosts": [dict(HOSTS_ROWS[0], ssh="m@chopin.local:/x")]}),
                 json.dumps({"hosts": [dict(HOSTS_ROWS[0], ssh="")]}))
        for text in cases:
            with self.assertRaises(vs.StoreError) as cm:
                self.sources(text=text)
            self.assertIn("hosts.json", str(cm.exception))
            self.assertIn("VM_STORE_SOURCES", str(cm.exception))
        with mock.patch.object(vs, "HOSTS_JSON", self.tmp / "none.json"), mock.patch.dict(os.environ, {}):
            os.environ.pop("VM_STORE_SOURCES", None)
            cfg = vs.Config()                     # no read yet
            with self.assertRaises(vs.StoreError) as cm:
                cfg.sources
            self.assertIn("none.json", str(cm.exception))
            self.guest("g1")
            self.assertEqual(self.run_vs("publish", "g1")[0], 0, self.last_err)
            self.assertEqual(self.run_vs("ensure", "g1")[0], 0, self.last_err)      # the mirror needs none
            self.init_cache()
            rc, _, err = self.run_vs("ensure", "g1", root=self.cache)
            self.assertEqual(rc, 1, err)
            self.assertIn("store-mirror", err)
            self.assertEqual(self.run_vs("ensure", "g1", "--offline", root=self.cache)[0], 1)   # nothing cached

    def test_source_by_name(self):
        path = self.tmp / "hosts.json"
        path.write_text(json.dumps({"hosts": HOSTS_ROWS}))
        with mock.patch.object(vs, "HOSTS_JSON", path), mock.patch.dict(os.environ, {}):
            os.environ.pop("VM_STORE_SOURCES", None)
            cfg = vs.Config()
            self.assertEqual(cfg.source("chopin").host, "m@chopin.local")
            with self.assertRaises(vs.Usage) as cm:
                cfg.source("cinqcent")
            self.assertIn("the store-mirror hosts", str(cm.exception))


def seg(guest, rc, *lines):
    return [f"@@begin {guest}", *lines, f"@@rc {guest} {rc}"]


class FakeFarm:
    """run_lines' stand-in: canned (exit status, lines) by ssh target, each call recorded."""

    def __init__(self, answers):
        self.answers, self.calls = answers, []

    def __call__(self, host, script, args, timeout, label, remotes=None, env=None):
        self.calls.append({"host": host, "args": args, "timeout": timeout, "label": label})
        got = self.answers[host]
        return got(args) if callable(got) else got


def all_ok(args, already=()):
    """A host that links every guest it is asked (to the VID the test put in VIDS)."""
    out = []
    for g in args["guests"]:
        v = FakeFarm.vids[g]
        out += seg(g, 0, f"vm-store: {g}: /h/vms/{g} already links to {v}" if g in already
                   else f"vm-store: {g}: /h/vms/{g} -> /c/live/{g}/{v}/{g} (new)", f"{g} {v}")
    return 0, out + ["@@end"]


class TestRelink(StoreTest):
    """relink-caches on the mirror, each host's ssh faked (run_lines)."""

    HOSTS = "cage=m@cage.local copland=m@copland.local cinq=m@cinq.local slow=m@slow.local"

    def setUp(self):
        super().setUp()
        FakeFarm.vids = {}
        for g in ("g1", "g2", "g3"):
            self.guest(g)
            rc, out, err = self.run_vs("publish", g)
            self.assertEqual(rc, 0, err)
            FakeFarm.vids[g] = out.split()[1]
        self.v = FakeFarm.vids

    def relink(self, *argv, answers, hosts=HOSTS, cmd="relink-caches"):
        fake = FakeFarm(answers)
        with mock.patch.object(vs, "run_lines", fake), mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": hosts}):
            rc, out, err = self.run_vs(cmd, *argv)
        return rc, out, err, fake.calls

    def test_each_outcome_of_a_host(self):
        v = self.v
        answers = {
            "m@cage.local": (0, seg("g1", 0, f"vm-store: g1: /h/vms/g1 -> /c/live/g1/{v['g1']}/g1 (new)", f"g1 {v['g1']}")
                             + seg("g2", 0, f"vm-store: g2: /h/vms/g2 already links to {v['g2']}", f"g2 {v['g2']}")
                             + seg("g3", 3, "vm-store: g3: g3: a QEMU program has g3.qcow2 open (/c/objects/x); "
                                            "link it later") + ["@@end"]),
            "m@copland.local": (255, ["ssh: connect to host copland.local port 22: Connection refused"]),
            "m@cinq.local": (0, seg("g1", 1, "vm-store: g1: /h/vms/g1 is not a link (a full guest folder): link "
                                             "never replaces it")
                             + seg("g2", 1, "vm-store: g2: /h/vms/g2 links to /x/g2, not into /c/live/g2: link "
                                            "replaces only its own kind of link (remove it by hand)")
                             + seg("g3", 4, "vm-store: fetching sha256-abc… from chopin",
                                   "vm-store: g3: 9.00 GiB in use against a cap of 10.00 GiB") + ["@@end"]),
            "m@slow.local": (None, ["@@begin g1", "vm-store: fetching sha256-abc… from chopin"]),
        }
        rc, out, err, calls = self.relink(answers=answers)
        self.assertEqual(rc, 1, err)
        self.assertEqual(sorted(c["host"] for c in calls), sorted(answers))
        for c in calls:
            self.assertEqual(c["args"], {"guests": ["g1", "g2", "g3"], "existing": False, "flags": [],
                                         "vm_store": vs.REMOTE_VM_STORE,
                                         "latest": {g: self.latest(self.mirror, g) for g in ("g1", "g2", "g3")}})
            self.assertEqual(c["timeout"], vs.DEFAULT_RELINK_TIMEOUT)
        lines = out.splitlines()
        self.assertIn("cage: 1 linked, 1 already, 1 busy", lines)
        self.assertIn("  g3: busy: a QEMU program has g3.qcow2 open (/c/objects/x); link it later", lines)
        self.assertIn("copland: down, 3 guest(s) not linked (ssh: connect to host copland.local port 22: "
                      "Connection refused)", lines)
        self.assertIn("cinq: 1 no-room, 2 refused", lines)
        self.assertTrue(any(x.startswith("  g1: refused: a full folder (") for x in lines), out)
        self.assertTrue(any(x.startswith("  g2: refused: a foreign link (") for x in lines), out)
        self.assertIn("  g3: no-room: 9.00 GiB in use against a cap of 10.00 GiB", lines)
        self.assertTrue(any(x.startswith("slow: down, 3 guest(s) not linked (no answer in 7200 s") for x in lines), out)
        rc, out, _, _ = self.relink("--json", answers=answers)
        got = {h["host"]: h for h in json.loads(out)["hosts"]}
        self.assertEqual(json.loads(out)["rc"], 1)
        self.assertEqual({g: r["status"] for g, r in got["cage"]["guests"].items()},
                         {"g1": "linked", "g2": "already", "g3": "busy"})
        self.assertEqual(got["cage"]["guests"]["g1"]["vid"], v["g1"])
        self.assertEqual((got["copland"]["state"], got["slow"]["state"], got["cinq"]["state"]), ("down", "down", "ok"))

    def test_exit_status(self):
        ok = {"m@cage.local": all_ok, "m@copland.local": lambda a: all_ok(a, already=("g1", "g2", "g3"))}
        hosts = "cage=m@cage.local copland=m@copland.local"
        rc, out, err, _ = self.relink(answers=ok, hosts=hosts)
        self.assertEqual((rc, out.splitlines()), (0, ["cage: 3 linked", "copland: 3 already"]), err)
        busy = dict(ok, **{"m@copland.local": (0, seg("g1", 3, "vm-store: g1: g1: a comparison of g1 runs (pid 7); "
                                                                "link it later") + ["@@end"])})
        self.assertEqual(self.relink("g1", answers=busy, hosts=hosts)[0], 3)          # only busy left
        down = dict(ok, **{"m@copland.local": (255, ["ssh: Could not resolve hostname copland.local"])})
        self.assertEqual(self.relink(answers=down, hosts=hosts)[0], 3)               # only down left
        # A host that linked an older version than the mirror's latest (Chopin didn't answer it).
        old = dict(ok, **{"m@copland.local": (0, seg("g1", 0, "vm-store: warning: no source answered for g1; using "
                                                              "the cached latest g0000000000000000",
                                                     "g1 g0000000000000000") + ["@@end"])})
        rc, out, _, _ = self.relink("g1", answers=old, hosts=hosts)
        self.assertEqual(rc, 1)
        self.assertIn("  g1: old: links g0000000000000000, not the latest", out)
        self.assertEqual(self.relink("g1", "--offline", answers=old, hosts=hosts)[0], 3)
        # A host without vm-store, or whose remote dies part way: failed, not down.
        gone = dict(ok, **{"m@copland.local": (0, ["@@host there is no /home/m/backotter-work/testvm/vm-store"])})
        rc, out, _, _ = self.relink(answers=gone, hosts=hosts)
        self.assertEqual(rc, 1)
        self.assertIn("copland: 3 failed (failed: there is no /home/m/backotter-work/testvm/vm-store)", out)
        died = dict(ok, **{"m@copland.local": (1, seg("g1", 0, f"g1 {self.v['g1']}")
                                                + ["@@begin g2", "Traceback (most recent call last):", "MemoryError"])})
        rc, out, _, _ = self.relink(answers=died, hosts=hosts)
        self.assertEqual(rc, 1)
        self.assertIn("  g2: failed: MemoryError", out)
        # Precedence: a failure outranks no room, which outranks busy.
        self.assertEqual(vs.relink_rc([{"guests": {"a": {"rc": 3}, "b": {"rc": 4}}}]), 4)
        self.assertEqual(vs.relink_rc([{"guests": {"a": {"rc": 3}}}, {"guests": {"b": {"rc": 1}, "c": {"rc": 4}}}]), 1)

    def test_flags_existing_and_guests(self):
        def skip_g2(a):
            out = []
            for g in a["guests"]:
                out += ["@@skip g2"] if g == "g2" else seg(g, 0, f"vm-store: {g}: /h/vms/{g} already links to "
                                                                  f"{self.v[g]}", f"{g} {self.v[g]}")
            return 0, out + ["@@end"]
        rc, out, err, calls = self.relink("--existing", "--offline", "--dry-run", answers={"m@cage.local": skip_g2},
                                          hosts="cage=m@cage.local")
        self.assertEqual((rc, out), (0, "cage: 2 already, 1 skipped\n"), err)
        self.assertEqual(calls[0]["args"]["flags"], ["--offline", "--dry-run"])
        self.assertTrue(calls[0]["args"]["existing"])
        rc, out, _, calls = self.relink("g2", "g1", "g2", answers={"m@cage.local": all_ok}, hosts="cage=m@cage.local")
        self.assertEqual(calls[0]["args"]["guests"], ["g2", "g1"])
        self.assertEqual(self.relink("nope", answers={}, hosts="cage=m@cage.local")[0], 1)    # not published
        rc, out, err, calls = self.relink(answers={}, hosts="")
        self.assertEqual((rc, calls), (0, []))
        self.assertIn("no cache hosts", err)

    def test_mirror_only(self):
        self.init_cache()
        rc, _, err = self.run_vs("relink-caches", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("runs on the mirror", err)
        rc, _, err = self.run_vs("status", "--farm", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("runs on the mirror", err)

    def relink_table(self, *argv, answers, rows, cmd="relink-caches"):
        """relink, the cache hosts from a hosts.json of ROWS (with their cache_skip)."""
        path = self.tmp / "hosts.json"
        path.write_text(json.dumps({"v": 1, "hosts": rows}))
        fake = FakeFarm(answers)
        with mock.patch.object(vs, "run_lines", fake), mock.patch.object(vs, "HOSTS_JSON", path), \
                mock.patch.dict(os.environ, {}):
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            rc, out, err = self.run_vs(cmd, *argv)
        return rc, out, err, fake.calls

    SKIP_ROWS = [{"name": "cage", "ssh": "m@cage.local", "roles": ["cache"], "enabled": True, "cache_skip": ["g2"]},
                 {"name": "copland", "ssh": "m@copland.local", "roles": ["cache"], "enabled": True,
                  "cache_skip": ["g1", "g2", "g3", "elsewhere"]},
                 {"name": "cinq", "ssh": "m@cinq.local", "roles": ["cache"], "enabled": True}]

    def test_cache_skip(self):
        answers = {"m@cage.local": all_ok, "m@cinq.local": all_ok}
        rc, out, err, calls = self.relink_table(answers=answers, rows=self.SKIP_ROWS)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(c["host"] for c in calls), ["m@cage.local", "m@cinq.local"])   # copland: no ssh
        args = {c["host"]: c["args"] for c in calls}
        self.assertEqual(args["m@cage.local"]["guests"], ["g1", "g3"])          # g2 never sent there
        self.assertEqual(set(args["m@cage.local"]["latest"]), {"g1", "g3"})
        self.assertEqual(args["m@cinq.local"]["guests"], ["g1", "g2", "g3"])
        self.assertEqual(out.splitlines(), ["cage: 2 linked, 1 skipped", "copland: 3 skipped", "cinq: 3 linked"])
        rc, out, _, _ = self.relink_table("--json", answers=answers, rows=self.SKIP_ROWS)
        got = {h["host"]: h for h in json.loads(out)["hosts"]}
        self.assertEqual(got["cage"]["guests"]["g2"], {"status": "skipped", "rc": 0, "vid": None,
                                                       "reason": "cache_skip in hosts.json"})
        self.assertEqual(got["copland"]["state"], "ok")
        self.assertEqual(sorted(got["copland"]["guests"]), ["g1", "g2", "g3"])
        # Named, it is still skipped, and says so.
        rc, out, err, calls = self.relink_table("g2", answers=answers, rows=self.SKIP_ROWS)
        self.assertEqual(rc, 0, err)
        self.assertEqual([c["host"] for c in calls], ["m@cinq.local"])
        self.assertIn("cage: 1 skipped", out.splitlines())
        self.assertIn("  g2: skipped: cache_skip in hosts.json (named, still skipped: take it out of cache_skip "
                      "to link it there)", out.splitlines())
        # A down host: its skipped guests aside, one line.
        down = dict(answers, **{"m@cage.local": (255, ["ssh: connect to host cage.local port 22: No route to host"])})
        rc, out, err, _ = self.relink_table(answers=down, rows=self.SKIP_ROWS)
        self.assertEqual(rc, 3, err)
        self.assertIn("cage: down, 2 guest(s) not linked, 1 skipped (cache_skip) (ssh: connect to host cage.local "
                      "port 22: No route to host)", out.splitlines())
        # --existing's own skip ("not a store link there") is no cache_skip.
        rc, out, err, _ = self.relink_table("--existing", answers={"m@cage.local": lambda a: (
            0, [f"@@skip {g}" for g in a["guests"]] + ["@@end"]), "m@cinq.local": all_ok}, rows=self.SKIP_ROWS)
        self.assertEqual(rc, 0, err)
        self.assertIn("cage: 3 skipped", out.splitlines())

    def test_publish_relink_honours_cache_skip(self):
        for i, name in enumerate(("g1", "g2")):
            g = self.vms / name
            (g / f"{name}.qcow2").unlink()
            make_disk(g / f"{name}.qcow2", 950 + i)
            write_state(g, [f"{name}.qcow2"], updates=5)
            FakeFarm.vids[name] = "g" + json.loads((g / "image-state").read_text())["generation"][:16]
        rc, out, err, calls = self.relink_table("g1", "g2", answers={"m@cage.local": all_ok, "m@cinq.local": all_ok},
                                                rows=self.SKIP_ROWS, cmd="publish")
        self.assertEqual(rc, 0, err)
        self.assertEqual({c["host"]: c["args"]["guests"] for c in calls},
                         {"m@cage.local": ["g1"], "m@cinq.local": ["g1", "g2"]})
        self.assertIn("relink: cage: 1 linked, 1 skipped", err)
        self.assertIn("relink: copland: 2 skipped", err)
        self.assertNotIn("named", err)

    def test_publish_relinks_what_moved(self):
        hosts = "cage=m@cage.local"
        rc, out, err, calls = self.relink("g1", "g2", answers={"m@cage.local": all_ok}, hosts=hosts, cmd="publish")
        self.assertEqual((rc, calls), (0, []), err)           # already published: nothing moved
        g = self.vms / "g1"
        (g / "g1.qcow2").unlink()
        make_disk(g / "g1.qcow2", 901)
        write_state(g, ["g1.qcow2"], updates=1)
        self.guest("g4")
        for argv in (["g1", "g4", "--dry-run"], ["g1", "g4", "--no-relink"]):
            rc, out, err, calls = self.relink(*argv, answers={}, hosts=hosts, cmd="publish")
            self.assertEqual((rc, calls), (0, []), err)
        # --no-relink published them: publish g1 g2 g4 again moves nothing.  A new update of g1 does.
        (g / "g1.qcow2").unlink()
        make_disk(g / "g1.qcow2", 902)
        write_state(g, ["g1.qcow2"], updates=2)
        self.guest("g5")
        rc, out, err, calls = self.relink("g1", "g2", "g4", "g5", answers={"m@cage.local": (0, [])}, hosts=hosts,
                                          cmd="publish")
        self.assertEqual([c["args"]["guests"] for c in calls], [["g1", "g5"]])
        self.assertEqual(calls[0]["args"]["existing"], False)
        self.assertEqual(rc, 1, err)                          # the host said nothing: both failed
        self.assertIn("relink: cage: 2 failed", err)
        self.assertEqual(len(out.splitlines()), 4)            # publish's own result stands
        # --changed with nothing changed relinks nothing.
        rc, out, err, calls = self.relink("--changed", answers={}, hosts=hosts, cmd="publish")
        self.assertEqual((rc, calls), (0, []), err)

    def test_publish_exit_with_busy_or_down_hosts(self):
        g = self.vms / "g1"
        for i, (answer, want) in enumerate((
                ((255, ["ssh: connect to host cage.local port 22: No route to host"]), 3),
                (lambda a: (0, seg("g1", 3, "vm-store: g1: g1: a QEMU program has g1.qcow2 open (x); link it later")), 3),
                (all_ok, 0))):
            (g / "g1.qcow2").unlink()
            make_disk(g / "g1.qcow2", 910 + i)
            write_state(g, ["g1.qcow2"], updates=10 + i)
            FakeFarm.vids["g1"] = "g" + json.loads((g / "image-state").read_text())["generation"][:16]
            rc, out, err, calls = self.relink("g1", answers={"m@cage.local": answer}, hosts="cage=m@cage.local",
                                              cmd="publish")
            self.assertEqual((rc, len(calls), out.split()[0]), (want, 1, "g1"), err)
        # A host table that can't be read: the publish stands, its exit is 1.
        (g / "g1.qcow2").unlink()
        make_disk(g / "g1.qcow2", 920)
        write_state(g, ["g1.qcow2"], updates=20)
        with mock.patch.object(vs, "HOSTS_JSON", self.tmp / "none.json"):
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            rc, out, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 1, err)
        self.assertIn("relink failed (the publish stands)", err)
        self.assertEqual(self.latest(self.mirror, "g1"), out.split()[1])


class TestRelinkScript(StoreTest):
    """RELINK_PY for real, run here (run_lines with no host) against a local cache, as a
    cache host's own vm-store link."""

    def setUp(self):
        super().setUp()
        self.init_cache()
        self.cwork = self.tmp / "cwork"
        self.cvms = self.cwork / "vms"
        self.cvms.mkdir(parents=True)
        orig = vs.run_lines
        env = dict(os.environ, VM_STORE_ROOT=str(self.cache), BKO_WORK=str(self.cwork))

        def here(host, script, args, timeout, label, remotes=None, env_=None):
            self.hosts_seen.append(host)
            return orig(None, script, args, timeout, label, remotes, env=env)
        self.hosts_seen = []
        for p in (mock.patch.object(vs, "run_lines", here), mock.patch.object(vs, "REMOTE_VM_STORE", str(TESTVM / "vm-store")),
                  mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "box=m@box.invalid"})):
            p.start()
            self.addCleanup(p.stop)

    def test_link_existing_refused_and_publish(self):
        for g in ("g1", "g2", "g3"):
            self.guest(g)
            self.assertEqual(self.run_vs("publish", g)[0], 0, self.last_err)   # relinks box each time
        v1 = self.latest(self.mirror, "g1")
        self.assertEqual(os.readlink(self.cvms / "g1"), str(self.cache / "live" / "g1" / v1 / "g1"))
        self.assertEqual(self.hosts_seen, ["m@box.invalid"] * 3)
        rc, out, err = self.run_vs("relink-caches")
        self.assertEqual((rc, out), (0, "box: 3 already\n"), err)
        self.assertIn("[box] g1: ", err)                      # the host's progress, as it comes
        os.unlink(self.cvms / "g2")
        (self.cvms / "g2").mkdir()                            # a full folder
        os.unlink(self.cvms / "g3")
        rc, out, err = self.run_vs("relink-caches", "--existing")
        self.assertEqual((rc, out), (0, "box: 1 already, 2 skipped\n"), err)
        self.assertFalse(os.path.lexists(self.cvms / "g3"))
        rc, out, err = self.run_vs("relink-caches", "--dry-run")
        self.assertEqual(rc, 1, err)
        self.assertIn("box: 1 would-link, 1 already, 1 refused", out)
        self.assertIn("  g2: refused: a full folder (", out)
        self.assertFalse(os.path.lexists(self.cvms / "g3"))
        shutil.copy(self.vms / "g2" / "image-state", self.cvms / "g2")   # a full folder at the latest
        rc, out, err = self.run_vs("relink-caches", "g2")
        self.assertEqual((rc, out), (0, "box: 1 already\n"), err)
        (self.cvms / "g2" / "image-state").unlink()
        rc, out, err = self.run_vs("relink-caches", "g3")
        self.assertEqual((rc, out), (0, "box: 1 linked\n"), err)
        self.assertTrue((self.cvms / "g3" / "g3.qcow2").is_file())
        # A new version on the mirror: its publish moves box's link.
        g = self.vms / "g1"
        (g / "g1.qcow2").unlink()
        make_disk(g / "g1.qcow2", 903)
        write_state(g, ["g1.qcow2"], updates=1)
        rc, out, err = self.run_vs("publish", "g1")
        self.assertEqual(rc, 0, err)
        self.assertIn("relink: box: 1 linked", err)
        v2 = out.split()[1]
        self.assertEqual(os.readlink(self.cvms / "g1"), str(self.cache / "live" / "g1" / v2 / "g1"))

    def test_relink_prunes_the_host_once_after_every_link(self):
        """relink-caches' links leave retention to one prune per host, after them all: one
        whole in_use scan, not one per guest (each ~15 s on a cache host)."""
        olds = {}
        for g in ("p1", "p2"):
            self.guest(g)
            self.assertEqual(self.run_vs("publish", g)[0], 0, self.last_err)
            olds[g] = self.cache / "objects" / self.manifest(self.mirror, g)["disks"][0]["chain"][0]
            self.assertTrue(olds[g].exists())
        for o in os.listdir(self.cache / "used"):
            t = time.time() - 30 * 86400
            os.utime(self.cache / "used" / o, (t, t))
        for g in ("p1", "p2"):
            d = self.vms / g
            (d / f"{g}.qcow2").unlink()
            make_disk(d / f"{g}.qcow2", 950)
            write_state(d, [f"{g}.qcow2"], updates=1)
        rc, out, err = self.run_vs("publish", "p1", "p2")
        self.assertEqual(rc, 0, err)
        self.assertIn("relink: box: 2 linked", err)
        for g in ("p1", "p2"):
            self.assertFalse(olds[g].exists(), err)
        pruned = [l for l in err.splitlines() if "[box] prune: pruned" in l]
        self.assertEqual(len(pruned), 1, err)
        self.assertIn("2 version(s)", pruned[0])
        # a dry run prunes nothing
        rc, out, err = self.run_vs("relink-caches", "--dry-run")
        self.assertNotIn("prune", err)

    def test_no_vm_store_there(self):
        self.guest("g1")
        self.assertEqual(self.run_vs("publish", "g1", "--no-relink")[0], 0)
        with mock.patch.object(vs, "REMOTE_VM_STORE", str(self.tmp / "nope" / "vm-store")):
            rc, out, err = self.run_vs("relink-caches")
        self.assertEqual(rc, 1, err)
        self.assertIn("box: 1 failed (failed: there is no ", out)

    def test_timeout_stops_it(self):
        self.guest("g1")
        self.assertEqual(self.run_vs("publish", "g1", "--no-relink")[0], 0)
        slow = self.tmp / "slow-vm-store"
        slow.write_text("#!/bin/sh\nsleep 30\n")
        slow.chmod(0o755)
        t = time.monotonic()
        with mock.patch.object(vs, "REMOTE_VM_STORE", str(slow)), \
                mock.patch.dict(os.environ, {"VM_STORE_RELINK_TIMEOUT": "1"}):
            rc, out, err = self.run_vs("relink-caches")
        self.assertLess(time.monotonic() - t, 20)
        self.assertEqual(rc, 3, err)
        self.assertIn("box: down, 1 guest(s) not linked (no answer in 1 s", out)


class TestStatusFarm(StoreTest):
    """status --farm: FARM_PY for real against local vms/ dirs, one per host (remote_py's ssh faked)."""

    GEN = {g: hashlib.sha256(g.encode()).hexdigest() for g in ("g1", "g2", "g3", "g4", "g5", "g6", "g7", "g8", "g9")}

    def setUp(self):
        super().setUp()
        self.latest_of = {}
        for g, gen in self.GEN.items():                # what status reads: each latest line
            d = self.mirror / "guests" / g
            d.mkdir(parents=True)
            vid = vs.vid_of_generation(gen)
            (d / "latest").write_text(f"{vid} {'0' * 64}\n")
            self.latest_of[g] = vid
        self.croot = self.tmp / "croot"
        self.hvms = {h: self.tmp / h / "vms" for h in ("cage", "cinq")}
        for d in self.hvms.values():
            d.mkdir(parents=True)
        self.down = set()
        orig = vs.remote_py
        self.calls = []

        def fake(host, script, args, timeout=vs.REMOTE_TIMEOUT):
            self.calls.append(host)
            if host is None:
                return orig(None, script, args, timeout)
            name = host.split("@")[1].split(".")[0]
            if name in self.down:
                raise vs.Unreachable(f"{host}: timed out")
            return orig(None, script, dict(args, vms=str(self.hvms[name])), timeout)
        for p in (mock.patch.object(vs, "remote_py", fake), mock.patch.dict(os.environ, {
                "VM_STORE_CACHE_HOSTS": "cage=m@cage.local cinq=m@cinq.local bigfoot=m@bigfoot.local"})):
            p.start()
            self.addCleanup(p.stop)

    def link(self, host, g, vid, whole=True, real=True):
        leaf = self.croot / host / "live" / g / vid / g
        if real:
            leaf.mkdir(parents=True)
            if whole:
                (leaf / ".vm-store.json").write_text(json.dumps({"version": vid}))
        (self.hvms[host] / g).symlink_to(leaf)

    def folder(self, vms, g, gen):
        (vms / g).mkdir()
        if gen:
            (vms / g / "image-state").write_text(json.dumps({"generation": gen, "updates": 1, "sha256": {}}))

    def test_states_and_skew(self):
        L, old = self.latest_of, "g" + "1" * 16
        for g in L:
            self.link("cinq", g, L[g])                          # cinq: every guest on the latest
        self.link("cage", "g1", L["g1"])                        # current
        self.link("cage", "g2", old)                            # an older version
        # g3: missing
        self.folder(self.hvms["cage"], "g4", self.GEN["g4"])    # a full folder, current
        self.folder(self.hvms["cage"], "g5", "2" * 64)          # a full folder, another generation
        (self.hvms["cage"] / "g6").symlink_to(self.tmp / "elsewhere" / "g6")      # someone else's link
        self.link("cage", "g7", old, real=False)                # dangling
        self.folder(self.hvms["cage"], "g8", None)              # no image-state: can't say
        self.link("cage", "g9", L["g9"], whole=False)           # no .vm-store.json: not a whole version
        self.folder(self.vms, "g1", self.GEN["g1"])             # the mirror's own vms/
        self.folder(self.vms, "g2", "3" * 64)
        rc, out, err = self.run_vs("status", "--farm")
        self.assertEqual(rc, 1, err)
        self.assertNotIn("m@bigfoot.local", self.calls)
        self.assertIn("is Bigfoot", err)
        rows = {r.split()[0]: r.split(None, 2)[2] for r in out.splitlines()[1:] if r.startswith("g")}
        me = os.uname().nodename.split(".")[0]
        self.assertEqual(out.splitlines()[0].split(), ["guest", "latest", me, "cage", "cinq"])
        cells = {g: re.split(r"\s{2,}", rows[g].strip()) for g in rows}
        self.assertEqual(cells["g1"], ["ok", "ok", "ok"])
        self.assertEqual(cells["g2"], [f"unpublished g{'3' * 16}", old, "ok"])
        self.assertEqual(cells["g3"], ["missing", "missing", "ok"])
        self.assertEqual(cells["g4"][1:], ["ok folder", "ok"])
        self.assertEqual(cells["g5"][1:], [f"folder g{'2' * 16}", "ok"])
        self.assertEqual(cells["g6"][1:], ["foreign link", "ok"])
        self.assertEqual(cells["g7"][1:], [f"dangling {old}", "ok"])
        self.assertEqual(cells["g8"][1:], ["folder ?", "ok"])
        self.assertEqual(cells["g9"][1:], [f"broken {L['g9']}", "ok"])
        last = out.splitlines()[-1]
        self.assertTrue(last.startswith("skew: 6; cage: g2 (" + old + "), g3 (missing), g5 (folder g"), last)
        f = json.loads(self.run_vs("status", "--farm", "--json")[1])
        self.assertEqual((f["skew"], f["rc"], f["skewed"]), (6, 1, {"cage": ["g2", "g3", "g5", "g6", "g7", "g9"]}))
        self.assertEqual(f["hosts"]["cage"]["guests"]["g4"], {"state": "current", "label": "ok folder",
                                                             "vid": L["g4"]})
        self.assertEqual(f["mirror"]["guests"]["g2"], f"unpublished g{'3' * 16}")

    def test_cache_skip_is_no_skew(self):
        for g, vid in self.latest_of.items():
            self.link("cinq", g, vid)
            if g not in ("g3", "g4"):
                self.link("cage", g, vid)
        path = self.tmp / "hosts.json"
        path.write_text(json.dumps({"v": 1, "hosts": [
            {"name": "cage", "ssh": "m@cage.local", "roles": ["cache"], "enabled": True, "cache_skip": ["g3"]},
            {"name": "cinq", "ssh": "m@cinq.local", "roles": ["cache"], "enabled": True, "cache_skip": ["g1"]}]}))
        with mock.patch.object(vs, "HOSTS_JSON", path), mock.patch.dict(os.environ, {}):
            os.environ.pop("VM_STORE_CACHE_HOSTS", None)
            rc, out, err = self.run_vs("status", "--farm", "--json")
        f = json.loads(out)
        self.assertEqual((rc, f["skewed"]), (1, {"cage": ["g4"]}), err)     # g4 missing, not skipped
        self.assertEqual(f["hosts"]["cage"]["guests"]["g3"], {"state": "skipped", "label": "cache_skip", "vid": None})
        self.assertEqual(f["hosts"]["cinq"]["guests"]["g1"]["state"], "current")   # a skipped guest linked: as ever

    def test_no_skew_and_down_hosts(self):
        for g, vid in self.latest_of.items():
            self.link("cinq", g, vid)
            self.link("cage", g, vid)
        rc, out, err = self.run_vs("status", "--farm")
        self.assertEqual((rc, out.splitlines()[-1]), (0, "skew: 0"), err)
        self.down.add("cage")
        rc, out, err = self.run_vs("status", "--farm")
        self.assertEqual(rc, 3, err)
        self.assertIn("down: cage (down: m@cage.local: timed out)", out)
        self.assertTrue(all(r.split()[3] == "down" for r in out.splitlines()[1:10]), out)
        os.unlink(self.hvms["cinq"] / "g1")
        self.assertEqual(self.run_vs("status", "--farm")[0], 1)            # skew outranks down


# --- 8: concurrency --------------------------------------------------------------

class TestConcurrency(StoreTest):
    def test_two_ensures_one_rsync(self):
        self.guest("g1", files=False)
        self.run_vs("publish", "g1")
        self.init_cache()
        obj = self.manifest(self.mirror, "g1")["disks"][0]["chain"][0]
        ps = [self.cli("ensure", "g1", root=self.cache, extra={"FAKE_RSYNC_SLEEP": "1"}, wait=False) for _ in range(2)]
        outs = [p.communicate(timeout=60) for p in ps]
        self.assertEqual([p.returncode for p in ps], [0, 0], outs)
        self.assertEqual(outs[0][0], outs[1][0])
        self.assertEqual(len([c for c in self.rsync_calls() if c["src"].endswith(obj)]), 1)

    def test_gc_inside_ensure_spares_its_own_version(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.init_cache()
        self.assertEqual(self.run_vs("ensure", "g1", root=self.cache)[0], 0)
        m = self.manifest(self.cache, "g1")
        disk, key = m["disks"][0]["chain"][0], m["files"]["id_ed25519"]["object"]
        for o in os.listdir(self.cache / "used"):           # all long unused
            t = time.time() - 30 * 86400
            os.utime(self.cache / "used" / o, (t, t))
        (self.cache / "objects" / key).unlink()               # one object to fetch again
        stranger = self.cache / "objects" / ("sha256-" + "e" * 64 + ".qcow2")
        stranger.write_bytes(os.urandom(MiB))
        st = self.cache / "used" / stranger.name
        st.touch()
        os.utime(st, (time.time() - 40 * 86400,) * 2)
        store = vs.Store(self.cache, vs.Config())
        cap = store.use() - allocated_of(stranger) + 2 * 4096 + 4096
        rc, _, err = self.run_vs_cap("ensure", "g1", cap=cap)
        self.assertEqual(rc, 0, err)
        self.assertFalse(stranger.exists())
        self.assertTrue((self.cache / "objects" / disk).exists())
        self.assertTrue((self.cache / "objects" / key).exists())
        # Too small even so: no room, and its own version stays.
        (self.cache / "objects" / key).unlink()
        rc, _, err = self.run_vs_cap("ensure", "g1", cap=1)
        self.assertEqual(rc, 4, err)
        self.assertTrue((self.cache / "objects" / disk).exists())

    def run_vs_cap(self, *argv, cap):
        with mock.patch.dict(os.environ, {"VM_STORE_CAP": str(cap)}):
            return self.run_vs(*argv, root=self.cache)


def allocated_of(p):
    return os.lstat(p).st_blocks * 512


# --- 9: qcow2 headers ------------------------------------------------------------

class TestQcow2(StoreTest):
    def test_hand_built_headers(self):
        for version in (2, 3):
            p = self.tmp / f"v{version}.qcow2"
            make_qcow2(p, version=version)
            self.assertIsNone(vs.qcow2_backing(p))
            make_qcow2(p, version=version, backing="../objects/sha256-" + "a" * 64 + ".qcow2", snapshots=["fresh-install", "x"])
            self.assertEqual(vs.qcow2_backing(p), "../objects/sha256-" + "a" * 64 + ".qcow2")
            h = vs.qcow2_header(p)
            self.assertEqual((h["version"], h["virtual_size"], h["snapshots"]), (version, 64 * MiB, ["fresh-install", "x"]))
            make_qcow2(p, version=version, backing="/abs/base.qcow2")
            self.assertEqual(vs.qcow2_backing(p), "/abs/base.qcow2")
        raw = self.tmp / "raw.img"
        raw.write_bytes(b"\0" * 4096)
        self.assertIsNone(vs.qcow2_header(raw))
        self.assertIsNone(vs.qcow2_backing(self.tmp / "missing"))

    @unittest.skipUnless(HAVE_QEMU, "no qemu-img here")
    def test_real_images(self):
        base = self.tmp / "base.qcow2"
        make_disk(base, 1)
        top = self.tmp / "sub" / "top.qcow2"
        top.parent.mkdir()
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", "../base.qcow2", "-F", "qcow2", str(top)], check=True)
        self.assertIsNone(vs.qcow2_backing(base))
        self.assertEqual(vs.qcow2_backing(top), "../base.qcow2")
        for compat in ("0.10", "1.1"):
            p = self.tmp / f"c{compat}.qcow2"
            subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-o", f"compat={compat}", "-b", str(base),
                            "-F", "qcow2", str(p)], check=True)
            self.assertEqual(vs.qcow2_backing(p), str(base))
        self.assertEqual(vs.qcow2_header(base)["snapshots"], ["fresh-install"])
        self.assertEqual(vs.disk_info(top)["backing"], "../base.qcow2")


# Bigfoot's tools for the health probe (bigfoot_health), which runs here when
# VM_STORE_BIGFOOT_HOST is empty (StoreTest puts them on PATH, their knobs cleared):
# zpool answers FAKE_ZPOOL_HEALTH (ONLINE) and FAKE_ZPOOL_SCAN, or no pool
# (FAKE_ZPOOL_MISSING), after FAKE_ZPOOL_SLEEP (status: also FAKE_ZPOOL_STATUS_SLEEP);
# sudo runs only journalctl, which prints the file FAKE_JOURNAL and logs its args to
# FAKE_JOURNAL_ARGS, `true` (gc's probe) and gc's Priv helper, which it runs as this user
# with the paths FAKE_SUDO_UNLOCK names made readable meanwhile (as root would read them),
# or fails (FAKE_SUDO_HELPER_FAIL); or it fails as without a password (FAKE_SUDO_FAIL).
# FAKE_SUDO_LOG logs each call's first two args.  flock finds the
# lock free, or busy (FAKE_FLOCK_BUSY).  Never this host's own zpool, log or flock.
FAKE_ZPOOL = r'''#!/bin/sh
[ -n "$FAKE_ZPOOL_SLEEP" ] && sleep "$FAKE_ZPOOL_SLEEP"
case "$1" in
list)
    if [ -n "$FAKE_ZPOOL_MISSING" ]; then echo "cannot open '$5': no such pool"; exit 1; fi
    echo "${FAKE_ZPOOL_HEALTH:-ONLINE}" ;;
status)
    [ -n "$FAKE_ZPOOL_STATUS_SLEEP" ] && sleep "$FAKE_ZPOOL_STATUS_SLEEP"
    printf '  pool: %s\n state: %s\n  scan: %s\nconfig:\n\nerrors: No known data errors\n' "$2" \
        "${FAKE_ZPOOL_HEALTH:-ONLINE}" "${FAKE_ZPOOL_SCAN:-scrub repaired 0B in 1 days with 0 errors on Sun Nov  9 2026}" ;;
*) exit 2 ;;
esac
'''
FAKE_SUDO = r'''#!/usr/bin/env python3
import os, subprocess, sys
env, args = os.environ, sys.argv[1:]
if env.get("FAKE_SUDO_LOG"):
    with open(env["FAKE_SUDO_LOG"], "a") as f:
        f.write(" ".join(args[:2]) + "\n")
if env.get("FAKE_SUDO_FAIL"):
    sys.exit("sudo: a password is required")
if args[:1] == ["-n"]:
    args = args[1:]
if args == ["true"]:
    sys.exit(0)
if args[:1] == ["journalctl"]:
    if env.get("FAKE_JOURNAL_ARGS"):
        with open(env["FAKE_JOURNAL_ARGS"], "w") as f:
            f.write(" ".join(args) + "\n")
    if env.get("FAKE_JOURNAL"):
        with open(env["FAKE_JOURNAL"]) as f:
            sys.stdout.write(f.read())
    sys.exit(0)
if args[1:3] == ["-I", "-c"] and len(args) == 8:      # vm-store's Priv helper, as root
    if env.get("FAKE_SUDO_HELPER_FAIL"):
        sys.exit("fake sudo: helper failed")
    modes = {}
    try:
        for q in env.get("FAKE_SUDO_UNLOCK", "").split():
            modes[q] = os.lstat(q).st_mode & 0o7777
            os.chmod(q, 0o755 if os.path.isdir(q) else 0o644)
        sys.exit(subprocess.run(args).returncode)
    finally:
        for q, m in reversed(list(modes.items())):
            os.chmod(q, m)
sys.exit("fake sudo: true, journalctl and vm-store's helper only")
'''
FAKE_FLOCK = r'''#!/bin/sh
[ -n "$FAKE_FLOCK_BUSY" ] && exit 99
exit 0
'''
FAKE_BF_ENV = ("FAKE_ZPOOL_HEALTH", "FAKE_ZPOOL_SCAN", "FAKE_ZPOOL_MISSING", "FAKE_ZPOOL_SLEEP",
               "FAKE_ZPOOL_STATUS_SLEEP", "FAKE_JOURNAL", "FAKE_JOURNAL_ARGS", "FAKE_SUDO_FAIL", "FAKE_FLOCK_BUSY",
               "FAKE_SUDO_UNLOCK", "FAKE_SUDO_LOG", "FAKE_SUDO_HELPER_FAIL",
               "VM_STORE_BF_POOL", "VM_STORE_BF_RESET_WINDOW", "VM_STORE_BF_GATE", "VM_STORE_RSYNC_TIMEOUT",
               "VM_STORE_BWLIMIT_BIGFOOT")


# --- 10: push --------------------------------------------------------------------

class TestPush(StoreTest):
    def setUp(self):
        super().setUp()                                     # a healthy pool (the fake zpool)
        self.bf_stage.mkdir(parents=True)
        rc, _, err = self.run_vs("init", "--bigfoot")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads((self.bf_root / "store.json").read_text())["role"], "master")
        self.guest("p1")
        self.guest("p2", disks=["p2.qcow2", "p2-b.qcow2"])
        self.assertEqual(self.run_vs("publish", "p1", "p2")[0], 0, self.last_err)

    def stage_files(self):
        return [os.path.join(dp, f) for dp, _, fns in os.walk(self.bf_stage / "incoming") for f in fns]

    def test_push_command_lines_and_result(self):
        rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 0, err)
        calls = self.rsync_calls()
        self.assertEqual(len(calls), 3)                     # objects, manifests, latest
        for c in calls:
            a = c["argv"]
            self.assertIn(f"--rsync-path=flock -w 270 -E 99 {self.bf_stage}/xfer.lock nice -n19 rsync", a)
            for flag in ("--bwlimit=40000", "--compress", "--compress-choice=zstd", "--compress-level=1",
                         "--no-whole-file", "--fsync", "--partial-dir=.partial", "--chmod=Fa-w", "-t"):
                self.assertIn(flag, a)
            self.assertTrue(c["dst"].startswith(f"{self.bf_stage}/incoming/"), c["dst"])   # never into the root
            self.assertTrue(any(x.startswith("--files-from=") for x in a))
        here = vs.local_listing(vs.Store(self.mirror, vs.Config()))
        lst = vs.bigfoot_listing(vs.Config())
        self.assertEqual(lst["objects"], here["objects"])
        self.assertEqual(lst["sha256"], here["sha256"])
        self.assertEqual(lst["latest"], here["latest"])
        self.assertEqual(self.stage_files(), [])
        for n in here["objects"]:
            self.assertEqual((self.bf_root / "objects" / n).stat().st_mode & 0o222, 0)
        self.assertEqual(self.run_vs("verify", "--where", "bigfoot")[0], 0, self.last_err)
        # Nothing left to send.
        n = len(self.rsync_calls())
        self.assertEqual(self.run_vs("push", "--now")[0], 0)
        self.assertEqual(len(self.rsync_calls()), n)

    def test_failed_objects_hold_back_manifests_and_latest(self):
        with mock.patch.dict(os.environ, {"FAKE_RSYNC_FAIL": "/objects"}):
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("skipped", err)
        self.assertEqual(list((self.bf_root / "objects").iterdir()), [])
        self.assertEqual(list((self.bf_root / "guests").iterdir()), [])
        rc, out, _ = self.run_vs("verify", "--where", "bigfoot")
        self.assertEqual(rc, 0)
        self.assertIn("unpushed", out)
        # The next push sends the rest and takes what was staged.
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.assertEqual(sorted(os.listdir(self.bf_root / "guests")), ["p1", "p2"])
        self.assertEqual(self.stage_files(), [])

    def test_window_and_dry_run(self):
        hour = time.localtime().tm_hour
        away = f"{(hour + 2) % 24:02d}:00-{(hour + 3) % 24:02d}:00"
        with mock.patch.dict(os.environ, {"VM_STORE_WINDOW": away}):
            rc, _, err = self.run_vs("push")
        self.assertEqual(rc, 3)
        self.assertIn("outside VM_STORE_WINDOW", err)
        rc, out, _ = self.run_vs("push", "--now", "--dry-run")
        self.assertEqual(rc, 0)
        self.assertIn("objects sha256-", out)
        self.assertEqual(self.rsync_calls(), [])
        import datetime as dt
        self.assertTrue(vs.in_window("00:30-07:30", dt.datetime(2026, 1, 1, 3, 0)))
        self.assertFalse(vs.in_window("00:30-07:30", dt.datetime(2026, 1, 1, 7, 30)))
        self.assertTrue(vs.in_window("22:00-02:00", dt.datetime(2026, 1, 1, 23, 0)))
        self.assertTrue(vs.in_window("22:00-02:00", dt.datetime(2026, 1, 1, 1, 0)))
        self.assertFalse(vs.in_window("22:00-02:00", dt.datetime(2026, 1, 1, 12, 0)))

    def test_status_shows_unpushed(self):
        rc, out, _ = self.run_vs("status", "--json")
        self.assertEqual(rc, 0)
        st = json.loads(out)
        self.assertEqual(st["role"], "mirror")
        self.assertEqual(len(st["unpushed"]["latest"]), 2)
        self.run_vs("push", "--now")
        st = json.loads(self.run_vs("status", "--json")[1])
        self.assertEqual(st["unpushed"], {"objects": [], "meta": [], "latest": []})

    def test_fetch_from_bigfoot_source(self):
        self.run_vs("push", "--now")
        self.init_cache()
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"chopin={self.tmp}/down bigfoot={self.bf_root}"}):
            rc, _, err = self.run_vs("ensure", "p1", root=self.cache)
        self.assertEqual(rc, 0, err)
        fetches = [c for c in self.rsync_calls() if c["dst"].startswith(str(self.cache))]
        self.assertTrue(fetches)
        self.assertTrue(all(c["src"].startswith(str(self.bf_root)) for c in fetches), fetches)
        for c in fetches:
            self.assertIn("--bwlimit=40000", c["argv"])
            self.assertIn("--compress-choice=zstd", c["argv"])
            self.assertIn(f"--rsync-path=flock -w 270 -E 99 {self.bf_stage}/xfer.lock nice -n19 rsync", c["argv"])

    def test_defaults_follow_d1_and_d2(self):
        # D1: the root is bt's top level; D2: a cache's default source is Chopin alone.
        cfg = vs.Config({})
        self.assertEqual(cfg.bf_root, "/media/DantePool/bt/BkoStore")
        self.assertEqual(cfg.bf_stage, "/media/DantePool/bt/.bko-staging")
        self.assertEqual([(s.name, s.spec) for s in cfg.sources],
                         [("chopin", "m@chopin.local:/bkoscratch/bko-store")])

    def test_verify_bigfoot_only_from_the_mirror(self):
        self.init_cache()
        rc, _, err = self.run_vs("verify", "--where", "bigfoot", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("runs on the mirror", err)


    def bf(self, rel):
        return self.bf_root / "guests" / rel

    def test_unfinished_manifest_is_not_pushed(self):
        g = self.guest("p3")
        self.assertEqual(self.run_vs("publish", "p3")[0], 0, self.last_err)
        vd = self.mirror / "guests/p3/versions"
        vid = self.latest(self.mirror, "p3")
        (vd / f"{vid}.json.sha256").unlink()                # as a publish that died between the two
        (self.mirror / "guests/p3/latest").unlink()
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.assertFalse(self.bf(f"p3/versions/{vid}.json").exists())
        time.sleep(1.1)                                     # the re-publish's manifest gets other bytes
        self.assertEqual(self.run_vs("publish", "p3")[0], 0, self.last_err)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        data = self.bf(f"p3/versions/{vid}.json").read_bytes()
        self.assertEqual(hashlib.sha256(data).hexdigest(),
                         self.bf(f"p3/versions/{vid}.json.sha256").read_text().split()[0])
        self.assertEqual(data, (vd / f"{vid}.json").read_bytes())
        self.assertEqual(self.run_vs("verify", "--where", "bigfoot")[0], 0, self.last_err)
        self.init_cache()
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bigfoot={self.bf_root}"}):
            self.assertEqual(self.run_vs("ensure", "p3", root=self.cache)[0], 0, self.last_err)

    def test_a_manifest_that_differs_on_bigfoot_is_reported(self):
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        vid = self.latest(self.mirror, "p1")
        bj = self.bf(f"p1/versions/{vid}.json")
        data = bytearray(bj.read_bytes())
        data[-2:-1] = b" "                                  # same size, other bytes
        bj.chmod(0o644)
        bj.write_bytes(bytes(data))
        rc, out, _ = self.run_vs("verify", "--where", "bigfoot")
        self.assertEqual(rc, 1)
        self.assertIn(f"guests/p1/versions/{vid}.json: differs on bigfoot", out)
        n = len(self.rsync_calls())
        rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("differ on bigfoot", err)
        self.assertEqual(len(self.rsync_calls()), n)        # not sent again, never replaced
        self.assertEqual(bj.read_bytes(), bytes(data))

    def test_an_object_that_differs_on_bigfoot_is_reported_not_resent(self):
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        o = sorted((self.bf_root / "objects").iterdir())[0]
        o.chmod(0o644)
        with open(o, "ab") as f:
            f.write(b"x")
        n = len(self.rsync_calls())
        rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn(f"objects/{o.name}", err)
        self.assertIn("differ on bigfoot", err)
        self.assertEqual(len(self.rsync_calls()), n)
        self.assertEqual(self.stage_files(), [])
        rc, out, _ = self.run_vs("verify", "--where", "bigfoot")
        self.assertEqual(rc, 1)
        self.assertIn("bytes on bigfoot", out)
        st = json.loads(self.run_vs("status", "--json")[1])
        self.assertEqual(st["unpushed"]["objects"], [])
        self.assertEqual(len(st["differs"]), 1)

    def test_accept_checks_each_manifest_against_its_sha256(self):
        inc = self.bf_stage / "incoming"
        here = vs.local_listing(vs.Store(self.mirror, vs.Config()))
        objs = sorted(here["objects"])
        for n in objs:
            shutil.copy(self.mirror / "objects" / n, inc / n)
        vid = self.latest(self.mirror, "p1")
        jr = f"p1/versions/{vid}.json"
        (inc / "meta" / "p1" / "versions").mkdir(parents=True)
        shutil.copy(self.mirror / "guests" / jr, inc / "meta" / jr)
        (inc / "meta" / (jr + ".sha256")).write_text("0" * 64 + f"  {vid}.json\n")
        (inc / "latest" / "p1").mkdir(parents=True)
        shutil.copy(self.mirror / "guests/p1/latest", inc / "latest/p1/latest")
        done = vs.remote_py(None, vs.ACCEPT_PY, {"root": str(self.bf_root), "stage": str(self.bf_stage),
                                                 "objects": objs, "meta": [jr, jr + ".sha256"], "latest": ["p1"]})
        self.assertEqual(done["meta"], [])
        self.assertEqual(done["latest"], [])
        self.assertTrue(any("doesn't match its .sha256" in x for x in done["skipped"]), done)
        self.assertFalse(self.bf(jr).exists())
        # An object already there with another size is reported, not replaced.
        o = self.bf_root / "objects" / objs[0]
        before = o.read_bytes()
        (inc / objs[0]).write_bytes(before + b"x")
        done = vs.remote_py(None, vs.ACCEPT_PY, {"root": str(self.bf_root), "stage": str(self.bf_stage),
                                                 "objects": [objs[0]], "meta": [], "latest": []})
        self.assertEqual(done["objects"], [])
        self.assertTrue(any("differs on bigfoot" in x for x in done["skipped"]), done)
        self.assertEqual(o.read_bytes(), before)
        self.assertFalse((inc / objs[0]).exists())

# --- 10b: Bigfoot's health gate --------------------------------------------------

def probe_out(health="ONLINE", scan="scrub repaired 0B in 1 days with 0 errors on Sun Nov  9 2026",
              journal=None, journal_rc=0, end=True):
    """BF_HEALTH_SH's output, by hand."""
    out = f"@@ list\n{health}\n@@ rc 0\n@@ status\n  pool: DantePool\n state: {health}\n  scan: {scan}\n@@ rc 0\n"
    if journal is not None:
        out += "@@ journal\n" + "".join(x + "\n" for x in journal) + f"@@ rc {journal_rc}\n"
    return out + ("@@ end\n" if end else "")


RESET = "Nov 14 07:46:25 bigfoot kernel: usb 4-1.4: reset SuperSpeed USB device number 3 using xhci_hcd"
DROP = "Nov 14 07:46:27 bigfoot kernel: usb 4-1.4.2: USB disconnect, device number 5"
READ71 = "Nov 14 07:46:29 bigfoot kernel: usb 4-1.4: device descriptor read/64, error -71"


class TestBigfootHealth(StoreTest):
    def setUp(self):
        super().setUp()
        self.jargs = self.tmp / "journal.args"
        os.environ["FAKE_JOURNAL_ARGS"] = str(self.jargs)

    def journal(self, *lines):
        j = self.tmp / "journal"
        j.write_text("".join(x + "\n" for x in lines))
        os.environ["FAKE_JOURNAL"] = str(j)

    def test_parse_online_is_healthy(self):
        ok, reasons, d = vs.parse_health(probe_out(journal=[]), "DantePool", "6h")
        self.assertEqual((ok, reasons), (True, []))
        self.assertEqual((d["health"], d["resets"], d["warnings"]), ("ONLINE", 0, []))

    def test_parse_suspended_and_degraded(self):
        for h in ("SUSPENDED", "DEGRADED", "FAULTED"):
            ok, reasons, d = vs.parse_health(probe_out(h, journal=[]), "DantePool", "6h")
            self.assertFalse(ok)
            self.assertEqual(reasons, [f"pool DantePool is {h}"])
            self.assertEqual(d["health"], h)
            self.assertFalse(vs.parse_health(probe_out(h), "DantePool", None, pool_only=True)[0])

    def test_parse_scrub_and_resilver(self):
        for kind in ("scrub", "resilver"):
            out = probe_out(scan=f"{kind} in progress since Fri Nov 14 01:00:00 2026", journal=[])
            ok, reasons, d = vs.parse_health(out, "DantePool", "6h")
            self.assertFalse(ok)
            self.assertEqual(reasons, [f"a {kind} is in progress on DantePool"])
            self.assertTrue(d["scan"].startswith(f"{kind} in progress"))
            self.assertEqual(vs.parse_health(out, "DantePool", None, pool_only=True)[:2], (True, []))

    def test_parse_usb_resets_in_the_window(self):
        noise = "Nov 14 07:40:00 bigfoot kernel: usb 3-1: new high-speed USB device number 2 using xhci_hcd"
        ok, reasons, d = vs.parse_health(probe_out(journal=[noise, RESET, DROP, READ71]), "DantePool", "6h")
        self.assertFalse(ok)
        self.assertEqual(d["resets"], 3)
        self.assertEqual(d["last_reset"], READ71)
        self.assertEqual(len(reasons), 1)
        self.assertIn("3 USB reset/disconnect line(s)", reasons[0])
        self.assertIn("last 6h", reasons[0])
        self.assertIn(READ71, reasons[0])
        self.assertTrue(vs.parse_health(probe_out(journal=[noise]), "DantePool", "6h")[0])

    def test_parse_sudo_unavailable_is_skipped_not_failed(self):
        out = probe_out(journal=["sudo: a password is required"], journal_rc=1)
        ok, reasons, d = vs.parse_health(out, "DantePool", "6h")
        self.assertEqual((ok, reasons, d["resets"]), (True, [], None))
        self.assertEqual(len(d["warnings"]), 1)
        self.assertIn("USB resets not checked", d["warnings"][0])
        self.assertIn("a password is required", d["warnings"][0])

    def test_parse_no_pool_or_truncated(self):
        ok, reasons, _ = vs.parse_health("@@ list\ncannot open 'DantePool': no such pool\n@@ rc 1\n@@ end\n",
                                         "DantePool", None)
        self.assertFalse(ok)
        self.assertIn("zpool list DantePool failed: cannot open", reasons[0])
        ok, reasons, d = vs.parse_health(probe_out(end=False), "DantePool", None)
        self.assertTrue(ok)
        self.assertIn("the probe didn't finish", d["warnings"])
        self.assertFalse(vs.parse_health("", "DantePool", None)[0])

    def test_probe_through_the_fakes(self):
        cfg = vs.Config()
        self.assertEqual(cfg.bf_pool, "DantePool")          # the tests' stage isn't under /media
        ok, reasons, d = vs.bigfoot_health(cfg)
        self.assertEqual((ok, reasons, d["health"], d["resets"]), (True, [], "ONLINE", 0), d)
        a = self.jargs.read_text().split()
        self.assertEqual(a[:2], ["journalctl", "_TRANSPORT=kernel"])   # every boot in the window, not -k's last
        self.assertIn("--since=-21600s", a)
        self.journal(RESET)
        os.environ["FAKE_ZPOOL_SCAN"] = "resilver in progress since Fri Nov 14 01:00:00 2026"
        ok, reasons, d = vs.bigfoot_health(vs.Config())
        self.assertFalse(ok)
        self.assertEqual(len(reasons), 2, reasons)
        self.assertEqual(d["last_reset"], RESET)
        self.jargs.unlink()
        self.assertEqual(vs.bigfoot_health(vs.Config(), pool_only=True)[:2], (True, []))
        self.assertFalse(self.jargs.exists())               # a reader's probe reads no log
        with mock.patch.dict(os.environ, {"VM_STORE_BF_RESET_WINDOW": "0", "FAKE_ZPOOL_SCAN": ""}):
            ok, reasons, d = vs.bigfoot_health(vs.Config())
        self.assertEqual((ok, d["window"]), (True, None))
        self.assertFalse(self.jargs.exists())
        with mock.patch.dict(os.environ, {"FAKE_SUDO_FAIL": "1", "FAKE_ZPOOL_SCAN": ""}):
            ok, reasons, d = vs.bigfoot_health(vs.Config())
        self.assertEqual((ok, reasons), (True, []))
        self.assertIn("a password is required", d["warnings"][0])
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED", "FAKE_ZPOOL_SCAN": ""}):
            ok, reasons, _ = vs.bigfoot_health(vs.Config(), pool_only=True)
        self.assertEqual((ok, reasons), (False, ["pool DantePool is SUSPENDED"]))

    def test_no_answer_in_time_is_unhealthy(self):
        os.environ["FAKE_ZPOOL_SLEEP"] = "20"
        t0 = time.monotonic()
        with mock.patch.object(vs, "BF_PROBE_TIMEOUT", 1):
            ok, reasons, _ = vs.bigfoot_health(vs.Config())
        self.assertLess(time.monotonic() - t0, 10)
        self.assertEqual((ok, reasons), (False, ["Bigfoot did not answer within 1s"]))
        with mock.patch.object(vs.subprocess, "Popen", side_effect=OSError("no ssh")):
            ok, reasons, _ = vs.bigfoot_health(vs.Config())
        self.assertFalse(ok)
        self.assertIn("no ssh", reasons[0])

    def test_ssh_command_line(self):
        seen = {}

        class Stdin(io.BytesIO):
            def close(self):
                seen["script"] = self.getvalue().decode()
                super().close()

        class P:
            pid, returncode = 0, 0

            def __init__(self, cmd, **kw):
                seen["cmd"], seen["kw"] = cmd, kw
                self.stdin, self.stdout, self.stderr = Stdin(), io.BytesIO(probe_out(journal=[]).encode()), io.BytesIO()

            def wait(self, timeout=None):
                return 0
        cfg = vs.Config({"VM_STORE_BIGFOOT_HOST": "m@bf", "VM_STORE_BF_POOL": "Tank"})
        with mock.patch.object(vs.subprocess, "Popen", P):
            ok, _, d = vs.bigfoot_health(cfg)
            self.assertEqual(seen["cmd"][-1].split()[-1], "-")              # no lock check
            vs.bigfoot_health(cfg, lock=True)
        self.assertTrue(ok)
        self.assertEqual(seen["cmd"][:-2], ["ssh", *vs.SSH_OPTS])
        self.assertEqual(seen["cmd"][-2], "m@bf")
        self.assertEqual(seen["cmd"][-1].split()[:4], ["sh", "-s", "--", "Tank"])
        self.assertEqual(seen["cmd"][-1].split()[-1], f"{vs.DEFAULT_BF_STAGE}/xfer.lock")
        self.assertTrue(seen["kw"].get("start_new_session"))
        self.assertIn(f"timeout -k 2 {vs.BF_STEP_TIMEOUT}", seen["script"])
        self.assertIn("flock -n -E 99", seen["script"])
        # Four steps, each with timeout's 2 s grace, and ssh's connect fit in the whole probe.
        self.assertLess(4 * (vs.BF_STEP_TIMEOUT + 2) + 5, vs.BF_PROBE_TIMEOUT)

    def test_timeout_keeps_what_the_probe_said(self):
        # zpool list says SUSPENDED, then zpool status hangs: the verdict names both.
        # (4 s: less than the step's own timeout, enough for the first answer on a busy machine.)
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED", "FAKE_ZPOOL_STATUS_SLEEP": "20"}), \
                mock.patch.object(vs, "BF_PROBE_TIMEOUT", 4):
            ok, reasons, d = vs.bigfoot_health(vs.Config())
        self.assertFalse(ok)
        self.assertEqual(reasons, ["Bigfoot did not answer within 4s", "pool DantePool is SUSPENDED"])
        self.assertEqual((d["health"], d["warnings"]), ("SUSPENDED", []))
        # A step's own timeout is said as one.
        ok, reasons, _ = vs.parse_health("@@ list\n@@ rc 124\n@@ end\n", "DantePool", None)
        self.assertEqual(reasons, ["zpool list DantePool failed: timed out"])
        out = probe_out().replace("@@ rc 0\n@@ end", "@@ rc 137\n@@ end")
        self.assertIn("zpool status DantePool: timed out", vs.parse_health(out, "DantePool", None)[2]["warnings"])

    def test_interrupt_kills_the_probe(self):
        os.environ["FAKE_ZPOOL_SLEEP"] = "20"
        made = []
        real_popen, real_join = vs.subprocess.Popen, vs.threading.Thread.join

        def popen(*a, **kw):
            made.append(real_popen(*a, **kw))
            return made[-1]

        def join(self, timeout=None):                       # ^C while waiting for the answer
            if not made[0].poll() and not getattr(join, "hit", False):
                join.hit = True
                raise KeyboardInterrupt
            return real_join(self, timeout)
        with mock.patch.object(vs.subprocess, "Popen", popen), \
                mock.patch.object(vs.threading.Thread, "join", join), self.assertRaises(KeyboardInterrupt):
            vs.bigfoot_health(vs.Config())
        self.assertIsNotNone(made[0].poll())                # gone, not left behind

    def test_lock_state_after_a_failure(self):
        self.assertEqual(vs.bigfoot_health(vs.Config(), lock=True)[2]["xfer_lock"], "free")
        self.assertIsNone(vs.bigfoot_health(vs.Config())[2]["xfer_lock"])
        with mock.patch.dict(os.environ, {"FAKE_FLOCK_BUSY": "1"}):
            ok, text, d = vs.bigfoot_verdict(vs.Config(), lock=True)
        self.assertTrue(ok)
        self.assertEqual(d["xfer_lock"], "busy")
        self.assertIn("xfer.lock is still held", text)
        with mock.patch.dict(os.environ, {"FAKE_FLOCK_BUSY": "1", "FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            self.assertIsNone(vs.bigfoot_health(vs.Config(), lock=True)[2]["xfer_lock"])   # not tried

    def test_config(self):
        self.assertEqual(vs.Config({}).bf_pool, "DantePool")
        self.assertEqual(vs.Config({"VM_STORE_BIGFOOT_STAGE": "/media/Other/x/.st"}).bf_pool, "Other")
        self.assertEqual(vs.Config({}).rsync_timeout, "300")
        for k, v in (("VM_STORE_BF_GATE", "2"), ("VM_STORE_RSYNC_TIMEOUT", "5m"), ("VM_STORE_RSYNC_TIMEOUT", "0"),
                     ("VM_STORE_BF_RESET_WINDOW", "6 hours"), ("VM_STORE_BF_POOL", "a b")):
            with self.assertRaises(vs.Usage, msg=(k, v)):
                vs.Config({k: v})

    def test_bigfoot_health_command(self):
        rc, out, _ = self.run_vs("bigfoot-health")
        self.assertEqual(rc, 0, self.last_err)
        self.assertTrue(out.startswith("healthy: pool DantePool ONLINE"), out)
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            rc, out, _ = self.run_vs("bigfoot-health")
            self.assertEqual((rc, out), (1, "unhealthy: pool DantePool is SUSPENDED\n"))
            rc, out, _ = self.run_vs("bigfoot-health", "--json")
            self.assertEqual(rc, 1)
            j = json.loads(out)
            self.assertEqual((j["ok"], j["health"], j["reasons"]),
                             (False, "SUSPENDED", ["pool DantePool is SUSPENDED"]))
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_SCAN": "scrub in progress since today"}):
            self.assertEqual(self.run_vs("bigfoot-health")[0], 1)
            self.assertEqual(self.run_vs("bigfoot-health", "--pool-only")[0], 0)
        self.assertEqual(self.run_vs("bigfoot-health", "--bogus")[0], 2)
        self.init_cache()
        rc, _, err = self.run_vs("bigfoot-health", root=self.cache)
        self.assertEqual(rc, 2)
        self.assertIn("runs on the mirror", err)
        r = self.cli("bigfoot-health")                      # the entry point's exit status
        self.assertEqual(r.returncode, 0, r.stderr)


class TestBigfootGate(StoreTest):
    def setUp(self):
        super().setUp()
        self.bf_stage.mkdir(parents=True)
        self.assertEqual(self.run_vs("init", "--bigfoot")[0], 0, self.last_err)
        self.guest("p1")
        self.assertEqual(self.run_vs("publish", "p1")[0], 0, self.last_err)

    def test_push_refuses_when_unhealthy_and_now_does_not_bypass(self):
        for env, why in (({"FAKE_ZPOOL_HEALTH": "SUSPENDED"}, "pool DantePool is SUSPENDED"),
                         ({"FAKE_ZPOOL_SCAN": "scrub in progress since today"}, "a scrub is in progress"),
                         ({"FAKE_ZPOOL_SLEEP": "20"}, "did not answer within 1s")):
            limit = 1 if "FAKE_ZPOOL_SLEEP" in env else vs.BF_PROBE_TIMEOUT
            with mock.patch.dict(os.environ, env), mock.patch.object(vs, "BF_PROBE_TIMEOUT", limit), \
                    mock.patch.object(vs, "bigfoot_listing", side_effect=AssertionError("listed")) as bl:
                rc, _, err = self.run_vs("push", "--now")
            self.assertEqual(rc, 1, err)
            bl.assert_not_called()                          # the gate comes before any read of Bigfoot
            self.assertIn("push: Bigfoot is not healthy: ", err)
            self.assertIn(why, err)
            self.assertIn("; not pushing", err)
            self.assertEqual(self.rsync_calls(), [])
        self.assertEqual(list((self.bf_root / "objects").iterdir()), [])
        # Outside the window, the window says no first (exit 3), as before.
        hour = time.localtime().tm_hour
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED",
                                          "VM_STORE_WINDOW": f"{(hour + 2) % 24:02d}:00-{(hour + 3) % 24:02d}:00"}):
            self.assertEqual(self.run_vs("push")[0], 3)
        # publish --push: the publish stands, the push fails.
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED", "VM_STORE_WINDOW": "00:00-23:59"}):
            self.guest("p2")
            rc, _, err = self.run_vs("publish", "p2", "--push")
        self.assertEqual(rc, 1)
        self.assertIn("push failed (the publish stands", err)
        self.assertIsNotNone(self.latest(self.mirror, "p2"))

    def test_dry_run_reports_but_does_not_fail(self):
        # Not ONLINE: the verdict, and no listing (a suspended pool would hang it there).
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}), \
                mock.patch.object(vs, "bigfoot_listing", side_effect=AssertionError("listed")) as bl:
            rc, out, err = self.run_vs("push", "--now", "--dry-run")
        self.assertEqual(rc, 0, err)
        bl.assert_not_called()
        self.assertIn("push: Bigfoot is not healthy: pool DantePool is SUSPENDED; a real run would refuse", err)
        self.assertIn("push: not listing Bigfoot: pool DantePool is SUSPENDED (--dry-run)", err)
        self.assertEqual(out, "")
        # ONLINE but scrubbing: the verdict, and what a real run (once healthy) would send.
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_SCAN": "scrub in progress since today"}):
            rc, out, err = self.run_vs("push", "--now", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("a scrub is in progress on DantePool; a real run would refuse", err)
        self.assertIn("objects sha256-", out)
        self.assertEqual(self.rsync_calls(), [])
        rc, _, err = self.run_vs("push", "--now", "--dry-run")
        self.assertIn("push: Bigfoot is healthy (pool DantePool ONLINE)", err)

    def test_gate_0_bypasses_loudly(self):
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED", "VM_STORE_BF_GATE": "0"}):
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 0, err)
        self.assertIn("WARNING: VM_STORE_BF_GATE=0: push without checking Bigfoot's health", err)
        self.assertEqual(len(self.rsync_calls()), 3)

    def test_timeout_in_every_bigfoot_rsync(self):
        with mock.patch.dict(os.environ, {"VM_STORE_RSYNC_TIMEOUT": "60"}):
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        calls = self.rsync_calls()
        self.assertEqual(len(calls), 3)
        for c in calls:
            self.assertIn("--timeout=60", c["argv"])
        self.init_cache()
        with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bigfoot={self.bf_root}"}):
            self.assertEqual(self.run_vs("ensure", "p1", root=self.cache)[0], 0, self.last_err)
        fetches = self.rsync_calls()[3:]
        self.assertTrue(fetches)
        for c in fetches:
            self.assertIn("--timeout=300", c["argv"])
        # Chopin as a source isn't Bigfoot: no gate, no --timeout.  Bigfoot's host is, by any name.
        cfg = vs.Config({"VM_STORE_BIGFOOT_HOST": "m@bigfoot.local"})
        self.assertNotIn("--timeout=300", vs.Source("chopin", "m@c:/s", cfg).rsync_cmd("objects/x", "/d/"))
        for spec in ("m@bigfoot.local:/media/DantePool/bt", "bigfoot.local:/x"):
            src = vs.Source("bf", spec, cfg)
            self.assertTrue(src.bigfoot, spec)
            self.assertIn("--timeout=300", src.rsync_cmd("objects/x", "/d/"))
        self.assertFalse(vs.Source("bf", "/local/bt", vs.Config({"VM_STORE_BIGFOOT_HOST": ""})).bigfoot)

    def test_lock_wait_fits_in_the_timeout_and_is_retried(self):
        self.assertEqual(vs.xfer_rsync_path(vs.Config({"VM_STORE_RSYNC_TIMEOUT": "300"})),
                         f"--rsync-path=flock -w 270 -E 99 {vs.DEFAULT_BF_STAGE}/xfer.lock nice -n19 rsync")
        self.assertIn("flock -w 10 ", vs.xfer_rsync_path(vs.Config({"VM_STORE_RSYNC_TIMEOUT": "20"})))
        self.assertIn("flock -w 1 ", vs.xfer_rsync_path(vs.Config({"VM_STORE_RSYNC_TIMEOUT": "1"})))
        err = io.StringIO()
        with mock.patch.object(vs, "run_child", side_effect=[vs.XFER_BUSY, vs.XFER_BUSY, 0]) as rc_, \
                contextlib.redirect_stderr(err):
            self.assertEqual(vs.run_xfer(["rsync"]), 0)
        self.assertEqual(rc_.call_count, 3)
        self.assertEqual(err.getvalue().count("xfer.lock is busy"), 2)
        with mock.patch.object(vs, "run_child", return_value=vs.XFER_BUSY) as rc_, \
                mock.patch.object(vs, "XFER_LOCK_WAIT", 0):
            self.assertEqual(vs.run_xfer(["rsync"]), vs.XFER_BUSY)     # given up: its caller probes
        self.assertEqual(rc_.call_count, 1)

    def test_rsync_failure_runs_the_probe(self):
        def suspend(cfg, src, names, dest):                 # the pool goes as the rsync starts
            os.environ["FAKE_ZPOOL_HEALTH"] = "SUSPENDED"
            return 30
        with mock.patch.dict(os.environ, {}), mock.patch.object(vs, "push_rsync", side_effect=suspend) as pr:
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertEqual(pr.call_count, 1)                  # stopped: no manifests, no latest, no accept
        self.assertIn("push: rsync of the objects failed (exit status 30); Bigfoot is not healthy: "
                      "pool DantePool is SUSPENDED; stopped", err)
        self.assertEqual(err.count("rsync of the objects failed"), 1)   # said once
        # A busy xfer.lock (another transfer past this one's lock wait) is named.
        with mock.patch.dict(os.environ, {"FAKE_FLOCK_BUSY": "1"}), \
                mock.patch.object(vs, "push_rsync", return_value=30):
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("Bigfoot looks healthy (pool DantePool ONLINE); Bigfoot's xfer.lock is still held", err)
        # A failure on a healthy pool says so, and goes on as before.
        with mock.patch.dict(os.environ, {"FAKE_RSYNC_FAIL": "/objects"}):
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("rsync of the objects (exit status 23) failed (Bigfoot looks healthy (pool DantePool ONLINE))",
                      err)
        self.assertIn("bigfoot skipped", err)

    def test_accept_failure_carries_the_verdict(self):
        def accept_fails(host, script, args, timeout=vs.REMOTE_TIMEOUT):
            if script is vs.ACCEPT_PY:
                os.environ["FAKE_ZPOOL_HEALTH"] = "SUSPENDED"
                raise vs.Unreachable("bigfoot timed out")
            return real(host, script, args, timeout)
        real = vs.remote_py
        with mock.patch.dict(os.environ, {}), mock.patch.object(vs, "remote_py", side_effect=accept_fails):
            rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("push: bigfoot's accept failed: bigfoot timed out; Bigfoot is not healthy: "
                      "pool DantePool is SUSPENDED", err)

    def test_init_bigfoot_gates_on_the_pool(self):
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}), \
                mock.patch.object(vs, "remote_py", side_effect=AssertionError("wrote")) as rp:
            rc, _, err = self.run_vs("init", "--bigfoot")
        self.assertNotEqual(rc, 0)
        rp.assert_not_called()
        self.assertIn("init --bigfoot: Bigfoot is not healthy: pool DantePool is SUSPENDED; not writing to it", err)
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_SCAN": "scrub in progress since today"}):
            self.assertEqual(self.run_vs("init", "--bigfoot")[0], 0, self.last_err)   # the pool only

    def test_readers_gate_on_the_pool_only(self):
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.init_cache()
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_SCAN": "scrub in progress since today"}):
            self.assertEqual(self.run_vs("verify", "--where", "bigfoot")[0], 0, self.last_err)
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            rc, _, err = self.run_vs("verify", "--where", "bigfoot")
            self.assertEqual(rc, 1)
            self.assertIn("verify: Bigfoot is not healthy: pool DantePool is SUSPENDED; not reading from it", err)
            st = json.loads(self.run_vs("status", "--json")[1])
            self.assertIsNone(st["unpushed"])
            self.assertIn("SUSPENDED", st["bigfoot"])
            n = len(self.rsync_calls())
            with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bigfoot={self.bf_root}"}):
                rc, _, err = self.run_vs("ensure", "p1", root=self.cache)
                self.assertEqual(rc, 1)
                self.assertIn("source bigfoot: Bigfoot is not healthy: pool DantePool is SUSPENDED", err)
                self.assertEqual(self.run_vs("list", "--source", "bigfoot")[0], 1)
            self.assertEqual(len(self.rsync_calls()), n)
            # With Chopin first, ensure falls back past an unhealthy Bigfoot (here Chopin answers).
            with mock.patch.dict(os.environ, {"VM_STORE_SOURCES": f"bigfoot={self.bf_root} chopin={self.mirror}"}):
                rc, _, err = self.run_vs("ensure", "p1", root=self.cache)
            self.assertEqual(rc, 0, err)
            self.assertTrue(all(c["src"].startswith(str(self.mirror)) for c in self.rsync_calls()[n:]))

    def test_failed_fetch_from_bigfoot_runs_the_probe(self):
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.init_cache()
        cfg = vs.Config({**os.environ, "VM_STORE_SOURCES": f"bigfoot={self.bf_root}", "VM_STORE_ROOT": str(self.cache)})
        store = vs.Store(self.cache, cfg)
        name = sorted(os.listdir(self.bf_root / "objects"))[0]
        src = cfg.source("bigfoot")
        self.assertTrue(src.check() is None and src.gated == "")
        with mock.patch.dict(os.environ, {"FAKE_RSYNC_FAIL": str(self.bf_root), "FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(vs.StoreError):
                vs.fetch_object(store, name, [src])
        self.assertIn("bigfoot: rsync of", err.getvalue())
        self.assertIn("Bigfoot is not healthy: pool DantePool is SUSPENDED", err.getvalue())
        self.assertTrue(src.down)

# --- 11: the write guards --------------------------------------------------------

class TestGuards(StoreTest):
    def test_vm_run_guard_script(self):
        r = subprocess.run(["bash", str(TESTS / "vm-run-guard.sh")], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("FAIL", r.stdout)

    def test_in_store(self):
        root = self.tmp / "s"
        (root / "objects").mkdir(parents=True)
        o = root / "objects" / ("sha256-" + "0" * 64 + ".qcow2")
        o.write_bytes(b"x")
        self.assertFalse(vs.in_store(o))                    # no store.json yet
        (root / "store.json").write_text("{}")
        self.assertTrue(vs.in_store(o))
        (self.tmp / "l.qcow2").symlink_to(o)
        self.assertTrue(vs.in_store(self.tmp / "l.qcow2"))
        self.assertFalse(vs.in_store(self.tmp / "l2.qcow2"))
        (root / "synth").mkdir()                             # H2's scratch guest inside a test root
        (root / "synth" / "synth.qcow2").write_bytes(b"x")
        self.assertFalse(vs.in_store(root / "synth" / "synth.qcow2"))
        self.assertFalse(vs.in_store(root / "store.json"))
        (root / "objects" / ".incoming").mkdir()
        self.assertTrue(vs.in_store(root / "objects" / ".incoming" / "tmp.x"))
        self.assertFalse(vs.in_store("/"))

    @unittest.skipUnless(LINUX, "qcow2-punch.py needs Linux's fallocate")
    def test_qcow2_punch_refuses_objects(self):
        root = self.tmp / "s"
        (root / "objects").mkdir(parents=True)
        (root / "store.json").write_text("{}")
        o = root / "objects" / ("sha256-" + "0" * 64 + ".qcow2")
        make_qcow2(o)
        o.chmod(0o644)                                      # writable, as root would find it
        before = sha(o)
        r = subprocess.run([sys.executable, str(TESTVM / "qcow2-punch.py"), str(o)], capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is a vm-store object", r.stderr)
        self.assertEqual(sha(o), before)


# --- 3.0b: zstd forms (compress, publish's forms, a cache's fetch) -----------------------

FORM_MAGIC = b"FAKEFORM"


def fake_content(p):
    """A disk's "guest content" as the fake form tools see it: its first 64 KiB with the
    header's length and compression type cleared, and the rest (a fake form's unpacked)."""
    data = Path(p).read_bytes()
    head, body = bytearray(data[:65536]), data[65536:]
    head[100:105] = bytes(5)
    if body.startswith(FORM_MAGIC):
        body = zlib.decompress(body[len(FORM_MAGIC):])
    return bytes(head), body


def fake_encode(src, dst, snap):
    """qemu-img convert -c's stand-in: other bytes, the same content, zstd in the header."""
    data = Path(src).read_bytes()
    head, body = bytearray(data[:65536]), fake_content(src)[1]     # a form encodes its content again
    head[100:104] = struct.pack(">I", 112)
    head[104] = 1
    Path(dst).write_bytes(bytes(head) + FORM_MAGIC + zlib.compress(body, 9))


def fake_prove(src, dst, snap):
    if fake_content(src) != fake_content(dst):
        raise vs.Mismatch(f"fake compare: {dst}'s content isn't {src}'s")


class TestForms(StoreTest):
    """Section 3.0b with stand-ins for qemu-img convert/compare (TestFormsReal: the real ones)."""

    REAL = False

    def setUp(self):
        if HAVE_QEMU and not self.REAL:
            self.skipTest("the stand-ins need hand-built disks: TestFormsReal runs these with qemu-img")
        super().setUp()
        self.bf_stage.mkdir(parents=True)
        rc, _, err = self.run_vs("init", "--bigfoot")
        self.assertEqual(rc, 0, err)
        if not self.REAL:
            for p in (mock.patch.object(vs, "form_encode", fake_encode), mock.patch.object(vs, "form_prove", fake_prove),
                      mock.patch.object(vs, "form_tools", lambda: True)):
                p.start()
                self.addCleanup(p.stop)
        orig = vs.copy_file

        def copy(src, dst, how="auto"):         # tmpfs, the Mac: a copy stands in for the reflink
            if how == "reflink":
                try:
                    return orig(src, dst, how)
                except vs.ReflinkFailed:
                    shutil.copyfile(src, dst)
                    return "reflink"
            return orig(src, dst, how)
        p = mock.patch.object(vs, "copy_file", copy)
        p.start()
        self.addCleanup(p.stop)

    def published(self, name, push=True, **kw):
        g = self.guest(name, **kw)
        self.assertEqual(self.run_vs("publish", name)[0], 0, self.last_err)
        if push:
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        return g

    def obj_of(self, root, guest, i=0):
        return root / "objects" / self.manifest(root, guest)["disks"][i]["chain"][0]

    def stat_record(self, g, disk):
        st = os.stat(g / disk)
        gen = json.loads((g / "image-state").read_text())["generation"]
        (g / "image-stat.json").write_text(json.dumps({"disks": {disk: {"inode": st.st_ino, "mtime_ns": st.st_mtime_ns,
                                                                        "size": st.st_size}}, "generation": gen}))

    def test_compress_in_place_and_vms_follow(self):
        g = self.published("deb")
        self.stat_record(g, "deb.qcow2")
        state0 = json.loads((g / "image-state").read_text())
        mode0 = stat_mode(g / "deb.qcow2")
        o = self.obj_of(self.mirror, "deb")
        raw_sha, raw_size = sha(o), o.stat().st_size
        rc, out, err = self.run_vs("ensure", "deb")                # a live dir on the mirror too
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        rc, out, err = self.run_vs("compress", "--all", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn(" would-compress ", out)
        self.assertEqual(sha(o), raw_sha)
        rc, out, err = self.run_vs("compress", "deb")
        self.assertEqual(rc, 0, err)
        self.assertIn(" compressed ", out)
        rec = json.loads((self.mirror / "forms" / f"{o.name}.json").read_text())
        self.assertEqual((rec["object"], rec["form"], rec["from_size"]), (o.name, "zstd", raw_size))
        self.assertEqual(sha(o), rec["sha256"])
        self.assertNotEqual(rec["sha256"], raw_sha)
        self.assertEqual(stat_mode(o), 0o444)
        # the live dir's image-state names the bytes now; vms/ is the form, image-state following
        self.assertEqual(json.loads((leaf / "image-state").read_text())["sha256"]["deb.qcow2"], rec["sha256"])
        self.assertEqual(sha(g / "deb.qcow2"), rec["sha256"])
        state = json.loads((g / "image-state").read_text())
        self.assertEqual((state["generation"], state["updates"]), (state0["generation"], state0["updates"]))
        self.assertEqual(state["sha256"]["deb.qcow2"], rec["sha256"])
        st = os.stat(g / "deb.qcow2")
        self.assertEqual(json.loads((g / "image-stat.json").read_text())["disks"]["deb.qcow2"],
                         {"inode": st.st_ino, "mtime_ns": st.st_mtime_ns, "size": st.st_size})
        self.assertEqual(stat_mode(g / "deb.qcow2"), mode0)
        # the store still checks out, Bigfoot still matches, and again is a no-op
        rc, out, err = self.run_vs("verify")
        self.assertEqual(rc, 0, out + err)
        self.assertEqual(self.run_vs("verify", "--where", "bigfoot")[0], 0, self.last_err)
        self.assertEqual(vs.local_listing(vs.Store(self.mirror, vs.Config()))["objects"][o.name], raw_size)
        rc, out, err = self.run_vs("compress", "--all")
        self.assertEqual(rc, 0, err)
        self.assertIn(" already ", out)
        self.assertIn("vms deb ", out)
        self.assertNotIn("reencoded", out)
        rc, out, _ = self.run_vs("status")
        self.assertIn("(1 disk(s) as zstd forms)", out)

    def test_unpushed_stateless_and_busy_are_left(self):
        self.published("unp", push=False)
        o = self.obj_of(self.mirror, "unp")
        before = sha(o)
        rc, out, err = self.run_vs("compress", "unp")
        self.assertEqual(rc, 3, err)
        self.assertIn(" waits ", out)                        # with its vms/: the guest as a whole
        self.assertIn("isn't on Bigfoot yet", out)
        self.assertEqual(sha(o), before)
        self.assertFalse((self.mirror / "forms" / f"{o.name}.json").exists())
        self.published("sl", state=False)                     # a state-less guest: an i latest
        rc, out, err = self.run_vs("compress", "sl")
        self.assertIn(" waits ", out)
        self.assertIn("vms sl - stateless", out)
        self.published("held")
        oh = self.obj_of(self.mirror, "held")
        release = self.hold(oh, 100)                            # a QEMU reader of the object
        rc, out, err = self.run_vs("compress", "held")
        self.assertEqual(rc, 3, err)
        self.assertIn(" busy ", out)
        release()
        with open(self.vms / ".vm-update.fleet.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_SH)
            rc, out, err = self.run_vs("compress", "held")
        self.assertEqual(rc, 3, err)
        self.assertIn(" compressed ", out)                     # the object; vms/ waits for the lock
        self.assertIn("vms held ", out)
        self.assertIn(" busy ", out.splitlines()[-1])
        rc, out, err = self.run_vs("compress", "held", "sl", "--stateless")
        self.assertEqual(rc, 0, err)
        self.assertIn("vms held ", out)
        self.assertIn("reencoded", out)
        self.assertIn(" compressed ", out)

    def test_an_object_pruned_while_compress_waits_is_absent(self):
        """Retention (a link's, a push's) deletes an object while compress waits for the
        store's lock: compress finds it gone under the lock and goes on, no traceback."""
        with mock.patch.dict(os.environ, {"VM_STORE_KEEP": "all"}):
            g = self.published("old")
            o1 = self.obj_of(self.mirror, "old")
            (g / "old.qcow2").unlink()
            make_disk(g / "old.qcow2", 977)
            write_state(g, ["old.qcow2"], updates=1)
            self.assertEqual(self.run_vs("publish", "old")[0], 0, self.last_err)
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        o2 = self.obj_of(self.mirror, "old")
        self.assertNotEqual(o1, o2)
        orig = vs.qemu_holds

        def holds(p):                           # the last look before the lock
            r = orig(p)
            if Path(p).name == o1.name and o1.exists():
                o1.unlink()                     # retention's, while compress waits for the lock
            return r
        with mock.patch.object(vs, "qemu_holds", holds):
            rc, out, err = self.run_vs("compress", "--all")
        self.assertFalse(o1.exists())
        self.assertEqual(rc, 0, out + err)
        self.assertIn(" compressed ", out)          # the latest's object, after it
        self.assertTrue(vs.is_form(vs.Store(self.mirror, vs.Config()), o2.name))

    def test_stateless_disk_sha256_sidecar_follows(self):
        # pclinuxos, pclinuxos-bios: vms/G/DISK.sha256 (sha256sum's line) names the disk's bytes
        g = self.guest("sc", state=False)
        (g / "sc.qcow2.sha256").write_text(f"{sha(g / 'sc.qcow2')}  sc.qcow2\n")
        (g / "sc.qcow2.sha256").chmod(0o664)
        self.assertEqual(self.run_vs("publish", "sc")[0], 0, self.last_err)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "sc", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        rc, out, err = self.run_vs("compress", "sc", "--stateless")
        self.assertEqual(rc, 0, err)
        self.assertIn("reencoded", out)
        self.assertEqual((g / "sc.qcow2.sha256").read_text(), f"{sha(g / 'sc.qcow2')}  sc.qcow2\n")
        self.assertEqual(stat_mode(g / "sc.qcow2.sha256"), 0o664)
        rc, out, err = self.run_vs("compress", "--all", "--stateless", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertEqual((leaf / "sc.qcow2.sha256").read_text().split()[0], sha(leaf / "sc.qcow2"))
        # a sidecar naming other bytes (not the disk's before) is left as it is
        (g / "sc.qcow2.sha256").write_text("0" * 64 + "  sc.qcow2\n")
        self.assertEqual(self.run_vs("compress", "sc", "--stateless")[0], 0, self.last_err)
        self.assertEqual((g / "sc.qcow2.sha256").read_text().split()[0], "0" * 64)

    def test_an_object_alone_waits_for_its_guests_others(self):
        # Chopin 2026-11-30: an older version compressed while the newer one (sharing its
        # blocks with it and vms/) waited for push took 10.7 GiB more, freeing nothing
        # (with VM_STORE_KEEP=1, the default, publish drops the pushed older one instead)
        p = mock.patch.dict(os.environ, {"VM_STORE_KEEP": "all"})
        p.start()
        self.addCleanup(p.stop)
        g = self.published("two")
        old = self.obj_of(self.mirror, "two")
        make_disk(g / "two.qcow2", 77)
        write_state(g, ["two.qcow2"], updates=1)
        self.assertEqual(self.run_vs("publish", "two")[0], 0, self.last_err)   # not pushed
        before = sha(old)
        rc, out, err = self.run_vs("compress", "two")
        self.assertEqual(rc, 3, err)
        self.assertEqual(out.count(" waits "), 2, out)
        self.assertEqual(sha(old), before)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        rc, out, err = self.run_vs("compress", "two")
        self.assertEqual(rc, 0, err)
        self.assertEqual(out.count(" compressed "), 2, out)
        self.assertIn("reencoded", out)
        # a dry run says so too
        self.published("solo", push=False)
        self.assertEqual(self.run_vs("compress", "solo", "--dry-run")[0], 3)
        self.assertIn(" waits ", self.run_vs("compress", "solo", "--dry-run")[1])

    def test_mismatch_stops_and_replaces_nothing(self):
        self.published("bad")
        o = self.obj_of(self.mirror, "bad")
        before = sha(o)

        enc = vs.form_encode

        def wrong(src, dst, snap):
            enc(src, dst, snap)
            if self.REAL:
                subprocess.run(["qemu-io", "-c", "write -P 0x5a 0 64k", str(dst)], check=True, capture_output=True)
            else:
                data = Path(dst).read_bytes()
                Path(dst).write_bytes(data[:65536] + FORM_MAGIC + zlib.compress(fake_content(src)[1] + b"x"))
        with mock.patch.object(vs, "form_encode", wrong):
            rc, out, err = self.run_vs("compress", "--all")
        self.assertEqual(rc, 5, err)
        self.assertIn("MISMATCH", err)
        self.assertEqual(sha(o), before)
        self.assertEqual(list((self.mirror / "forms").iterdir()), [])
        self.assertEqual([p for p in (self.mirror / "objects" / ".incoming").iterdir() if p.is_file()], [])

    def test_crash_after_the_record_leaves_a_good_object(self):
        self.published("cr")
        o = self.obj_of(self.mirror, "cr")
        raw = sha(o)
        with mock.patch.dict(os.environ, {"VM_STORE_TEST_CRASH": "after-form-record"}), \
                mock.patch.object(vs, "crash_point", lambda name: (_ for _ in ()).throw(SystemExit(70))
                                  if name == "after-form-record" else None):
            with self.assertRaises(SystemExit):
                self.run_vs("compress", "cr")
        self.assertTrue((self.mirror / "forms" / f"{o.name}.json").exists())
        self.assertEqual(sha(o), raw)                           # the raw bytes, still good
        self.assertEqual(vs.bytes_sha(vs.Store(self.mirror, vs.Config()), o.name), raw)
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)
        rc, out, err = self.run_vs("compress", "cr")
        self.assertEqual(rc, 0, err)
        self.assertIn(" compressed ", out)
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)

    def test_push_refuses_a_form_in_place(self):
        self.published("pf", push=False)
        o = self.obj_of(self.mirror, "pf")
        tmp = self.tmp / "form"
        fake_encode(o, tmp, None)
        store = vs.Store(self.mirror, vs.Config())
        vs.install_record(store, {"schema": 1, "object": o.name, "form": "zstd", "sha256": sha(tmp),
                                  "size": tmp.stat().st_size, "from_size": o.stat().st_size})
        os.chmod(tmp, 0o444)
        os.rename(tmp, o)
        rc, _, err = self.run_vs("push", "--now")
        self.assertEqual(rc, 1)
        self.assertIn("zstd form", err)
        self.assertEqual(list((self.bf_root / "objects").iterdir()), [])

    def test_cache_fetches_the_form_with_its_record(self):
        self.published("fc")
        self.assertEqual(self.run_vs("compress", "fc")[0], 0, self.last_err)
        o = self.obj_of(self.mirror, "fc")
        rec = json.loads((self.mirror / "forms" / f"{o.name}.json").read_text())
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "fc", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        co = self.cache / "objects" / o.name
        self.assertEqual(sha(co), rec["sha256"])
        crec = json.loads((self.cache / "forms" / f"{o.name}.json").read_text())
        self.assertEqual((crec["sha256"], crec["host"]), (rec["sha256"], rec["host"]))
        self.assertEqual((crec["adopted"], crec["adopted_on"]), ("fetched", vs.here()))
        self.assertEqual(json.loads((leaf / "image-state").read_text())["sha256"]["fc.qcow2"], rec["sha256"])
        self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)
        # bytes the record doesn't vouch for are refused
        (self.cache / "objects" / o.name).unlink()
        (self.cache / "forms" / f"{o.name}.json").unlink()
        (self.mirror / "forms" / f"{o.name}.json").chmod(0o644)
        (self.mirror / "forms" / f"{o.name}.json").write_text(json.dumps(dict(rec, sha256="0" * 64)))
        rc, _, err = self.run_vs("fetch", "fc", root=self.cache)
        self.assertEqual(rc, 1)
        self.assertIn("other bytes", err)
        # gc takes a record with its object
        (self.mirror / "forms" / f"{o.name}.json").write_text(json.dumps(rec))
        self.assertEqual(self.run_vs("fetch", "fc", root=self.cache)[0], 0, self.last_err)
        (self.cache / "live").rename(self.tmp / "live-gone")
        with mock.patch.dict(os.environ, {"VM_STORE_MIN_AGE": "0s", "VM_STORE_CAP": "1"}):
            self.run_vs("gc", root=self.cache)
        self.assertFalse((self.cache / "objects" / o.name).exists())
        self.assertFalse((self.cache / "forms" / f"{o.name}.json").exists())

    def test_cache_adopts_the_mirrors_form(self):
        self.published("ad")
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "ad", root=self.cache)   # raw, before the mirror compresses
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        o = self.obj_of(self.mirror, "ad")
        rc, out, err = self.run_vs("compress", "--all", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(" mirror-raw ", out)
        self.assertEqual(self.run_vs("compress", "ad")[0], 0, self.last_err)
        rec = json.loads((self.mirror / "forms" / f"{o.name}.json").read_text())
        n = len(self.rsync_calls())
        with mock.patch.dict(os.environ, {"VM_STORE_FLOOR": "1000T"}):   # below its floor: compress gives room back
            rc, out, err = self.run_vs("compress", "--all", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(" compressed ", out)
        self.assertEqual(len(self.rsync_calls()), n)                  # the same bytes, encoded here
        co = self.cache / "objects" / o.name
        self.assertEqual(sha(co), rec["sha256"])
        self.assertEqual(json.loads((self.cache / "forms" / f"{o.name}.json").read_text())["adopted"], "encoded here")
        self.assertEqual(json.loads((leaf / "image-state").read_text())["sha256"]["ad.qcow2"], rec["sha256"])
        # another guest whose encoding here differs: the mirror's bytes are fetched
        self.published("ad2")
        self.assertEqual(self.run_vs("ensure", "ad2", root=self.cache)[0], 0)
        self.assertEqual(self.run_vs("compress", "ad2")[0], 0, self.last_err)
        o2 = self.obj_of(self.mirror, "ad2")

        enc = vs.form_encode

        def other(src, dst, snap):
            enc(src, dst, snap)
            with open(dst, "ab") as f:         # past the stream: the same content, other bytes
                f.write(b"pad")
        with mock.patch.object(vs, "form_encode", other):
            rc, out, err = self.run_vs("compress", "ad2", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn("taking the mirror's", err)
        self.assertEqual(sha(self.cache / "objects" / o2.name), sha(o2))
        rec2 = json.loads((self.cache / "forms" / f"{o2.name}.json").read_text())
        self.assertEqual((rec2["adopted"], rec2["adopted_on"]), ("fetched", vs.here()))
        self.assertNotIn("encoded_on", rec2)
        self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)

    def test_cache_compress_follows_stat_and_waits_for_updates(self):
        # Cage, 2026-12-01: a cache's compress rewrote each live dir's image-state but not
        # its image-stat.json (t2's backfill, through vms/G's link), so t2 noted "disk differs
        # from its merge record: debian13, freebsd15, ubuntu24"; and it looked only at QEMU's
        # locks, not at the fleet lock, the guest's .vm-update.lock or an unfinished update
        self.published("cs")
        self.init_cache()
        rc, out, err = self.run_vs("ensure", "cs", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        self.stat_record(leaf, "cs.qcow2")                         # t2's backfill: the object's stat
        gen = json.loads((leaf / "image-state").read_text())["generation"]
        self.assertEqual(self.run_vs("compress", "cs")[0], 0, self.last_err)
        o = self.obj_of(self.mirror, "cs")
        co = self.cache / "objects" / o.name
        raw = sha(co)

        def left(why):
            self.assertEqual(sha(co), raw)
            self.assertFalse((self.cache / "forms" / f"{o.name}.json").exists())
            self.assertIn(why, out)
        lock = leaf / ".vm-update.lock"
        with open(lock, "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            for dry in ((), ("--dry-run",)):
                rc, out, err = self.run_vs("compress", "cs", *dry, root=self.cache)
                self.assertEqual(rc, 3, err)
                left(" busy ")
                left("cs's .vm-update.lock is held")
        with open(self.vms / ".vm-update.fleet.lock", "a") as f:
            fcntl.flock(f, fcntl.LOCK_SH)                           # a round's job
            rc, out, err = self.run_vs("compress", "cs", root=self.cache)
        self.assertEqual(rc, 3, err)
        left("the fleet lock is held")
        for odd in (".vm-update.pending", ".vm-update.cs.qcow2", "cs.qcow2.merging"):
            (leaf / odd).write_text("")
            rc, out, err = self.run_vs("compress", "cs", root=self.cache)
            (leaf / odd).unlink()
            self.assertEqual(rc, 3, err)
            left(f"cs: {odd}")
        # free: compressed, the locks taken and let go; image-state and image-stat.json follow
        rc, out, err = self.run_vs("compress", "cs", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertIn(" compressed ", out)
        rec = json.loads((self.cache / "forms" / f"{o.name}.json").read_text())
        mrec = json.loads((self.mirror / "forms" / f"{o.name}.json").read_text())
        self.assertEqual(sha(co), rec["sha256"])
        self.assertEqual((rec["sha256"], rec["size"]), (mrec["sha256"], mrec["size"]))
        # the mirror's record, its maker kept, and this host's encoding
        self.assertEqual((rec["host"], rec["adopted"], rec["adopted_on"], rec["encoded_on"]),
                         (mrec["host"], "encoded here", vs.here(), vs.here()))
        state = json.loads((leaf / "image-state").read_text())
        self.assertEqual((state["generation"], state["sha256"]["cs.qcow2"]), (gen, rec["sha256"]))
        st = os.stat(leaf / "cs.qcow2")
        self.assertEqual(json.loads((leaf / "image-stat.json").read_text()),
                         {"generation": gen, "disks": {"cs.qcow2": {"inode": st.st_ino, "mtime_ns": st.st_mtime_ns,
                                                                    "size": st.st_size}}})
        with open(lock, "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)          # let go
        self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)
        # an image-stat.json of another generation is no merge record of these bytes: left
        (leaf / "image-stat.json").write_text(json.dumps({"generation": "0" * 64, "disks": {}}))
        vs.relive(vs.Store(self.cache, vs.Config()), o.name, rec["sha256"])
        self.assertEqual(json.loads((leaf / "image-stat.json").read_text())["disks"], {})

    def test_publish_stores_forms_and_vms_follows(self):
        g = self.guest("np")
        before, size = sha(g / "np.qcow2"), os.path.getsize(g / "np.qcow2")
        gen = json.loads((g / "image-state").read_text())["generation"]
        with mock.patch.dict(os.environ, {"VM_STORE_COMPRESS": "zstd"}):
            rc, out, err = self.run_vs("publish", "np")
        self.assertEqual(rc, 0, err)
        d = self.manifest(self.mirror, "np")["disks"][0]
        o = self.mirror / "objects" / d["chain"][0]
        self.assertEqual(d["encoding"], {"form": "zstd", "from_sha256": before, "from_size": size})
        self.assertEqual(sha(o), d["chain"][0][7:71])                  # named by its own bytes
        self.assertEqual(vs.qcow2_layout(o)["compression"], 1)
        self.assertEqual(sha(g / "np.qcow2"), sha(o))                  # vms/ re-encoded onto it
        st = json.loads((g / "image-state").read_text())
        self.assertEqual((st["generation"], st["sha256"]["np.qcow2"]), (gen, sha(o)))
        self.assertFalse((self.mirror / "forms" / f"{o.name}.json").exists())
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)
        rc, out, _ = self.run_vs("compress", "np")
        self.assertIn(" already ", out)
        # a state-less guest is published as it is
        sl = self.guest("npsl", state=False)
        with mock.patch.dict(os.environ, {"VM_STORE_COMPRESS": "zstd"}):
            self.assertEqual(self.run_vs("publish", "npsl")[0], 0, self.last_err)
        self.assertEqual(sha(self.obj_of(self.mirror, "npsl")), sha(sl / "npsl.qcow2"))

    def test_first_g_version_over_an_i_one_moves_latest_through_its_form(self):
        g = self.guest("mv", state=False)
        self.assertEqual(self.run_vs("publish", "mv")[0], 0, self.last_err)
        ivid = self.latest(self.mirror, "mv")
        write_state(g, ["mv.qcow2"])
        with mock.patch.dict(os.environ, {"VM_STORE_COMPRESS": "zstd"}):
            rc, _, err = self.run_vs("publish", "mv")
        self.assertEqual(rc, 0, err)
        self.assertIn("vm-update's first state", err)
        self.assertNotEqual(self.latest(self.mirror, "mv"), ivid)

    def test_first_g_version_over_an_i_one_compressed_in_place(self):
        # compress --stateless puts the i version's form in its place and re-encodes vms/:
        # vm-update's first state then names the form's bytes, not the object's name.  A
        # stale image-stat.json (no image-state to say whose it is) is no crash.
        g = self.published("mvs", state=False)
        (g / "image-stat.json").write_text(json.dumps({"generation": None, "disks": {}}))
        ivid = self.latest(self.mirror, "mvs")
        o = self.obj_of(self.mirror, "mvs")
        rc, out, err = self.run_vs("compress", "mvs", "--stateless")
        self.assertEqual(rc, 0, err)
        self.assertIn("reencoded", out)
        form = json.loads((self.mirror / "forms" / f"{o.name}.json").read_text())["sha256"]
        self.assertEqual(sha(g / "mvs.qcow2"), form)
        write_state(g, ["mvs.qcow2"])
        with mock.patch.dict(os.environ, {"VM_STORE_COMPRESS": "zstd"}):
            rc, _, err = self.run_vs("publish", "mvs")
        self.assertEqual(rc, 0, err)
        self.assertIn("vm-update's first state", err)
        self.assertNotEqual(self.latest(self.mirror, "mvs"), ivid)

    def test_snapshot_shapes(self):
        p = self.tmp / "s.qcow2"
        make_qcow2(p, snapshots=["fresh-install"])
        snap, why = vs.snapshot_shape(p)
        self.assertEqual((snap["name"], why), ("fresh-install", None))
        make_qcow2(p, snapshots=["fresh-install", "builder-ready"])
        self.assertEqual(vs.snapshot_shape(p), (None, "2 snapshots"))
        make_qcow2(p)
        self.assertEqual(vs.snapshot_shape(p), (None, None))
        make_qcow2(p, version=2)
        self.assertEqual(vs.snapshot_shape(p)[1], "qcow2 version 2")
        make_qcow2(p, backing="/b.qcow2")
        self.assertEqual(vs.snapshot_shape(p)[1], "it has a backing file")
        self.assertTrue(vs.l1_same(struct.pack(">2Q", 1 << 63 | 0x10000, 0), struct.pack(">Q", 0x10000)))
        self.assertFalse(vs.l1_same(struct.pack(">Q", 0x20000), struct.pack(">Q", 0x10000)))


@unittest.skipUnless(HAVE_QEMU and LINUX, "needs qemu-img (the hosts)")
class TestFormsReal(TestForms):
    """TestForms again with qemu-img itself, plus what only it can show."""

    REAL = True

    def data_disk(self, path, seed):
        """A qcow2 with some data (a raw image of text, converted), its snapshot taken."""
        raw = self.tmp / f"raw.{seed}"
        with open(raw, "wb") as f:
            f.truncate(32 * MiB)
            for i in range(64):
                f.seek(i * 256 * 1024)
                f.write((f"guest data {seed} block {i} " * 300).encode())
        subprocess.run(["qemu-img", "convert", "-q", "-O", "qcow2", str(raw), str(path)], check=True)
        subprocess.run(["qemu-img", "snapshot", "-c", "fresh-install", str(path)], check=True)
        raw.unlink()

    def test_real_form_is_deterministic_proven_and_keeps_the_snapshot(self):
        src = self.tmp / "d.qcow2"
        self.data_disk(src, 1)
        snap, why = vs.snapshot_shape(src)
        self.assertIsNone(why)
        a, b = self.tmp / "a.qcow2", self.tmp / "b.qcow2"
        vs.form_encode(src, a, snap)
        time.sleep(1.1)                                          # another second: the date is the source's
        vs.form_encode(src, b, snap)
        self.assertEqual(sha(a), sha(b))
        vs.form_prove(src, a, snap)
        lay, la = vs.qcow2_layout(src), vs.qcow2_layout(a)
        self.assertEqual(la["compression"], 1)
        self.assertEqual([(s["name"], s["date_sec"], s["date_nsec"]) for s in la["snapshots"]],
                         [(s["name"], s["date_sec"], s["date_nsec"]) for s in lay["snapshots"]])
        self.assertLess(os.path.getsize(a), os.path.getsize(src))
        info = json.loads(subprocess.run(["qemu-img", "info", "--output=json", str(a)], capture_output=True,
                                         text=True, check=True).stdout)
        self.assertEqual(info["format-specific"]["data"]["compression-type"], "zstd")
        # another content is caught
        other = self.tmp / "o.qcow2"
        self.data_disk(other, 2)
        with self.assertRaises(vs.Mismatch):
            vs.form_prove(src, other, snap)
        # a snapshot that isn't the active content is refused
        subprocess.run(["qemu-io", "-c", "write -P 0x5a 0 64k", str(src)], check=True, capture_output=True)
        self.assertEqual(vs.snapshot_shape(src)[1], "snapshot fresh-install isn't the active content")

    def test_a_vms_disk_laid_out_otherwise_is_reencoded(self):
        # Chopin 2026-11-30: 35 guests' vms/ disks hold their generation's content in other
        # bytes than the object (image-state records those): compress re-encodes them anyway
        g = self.guest("lay", files=False)
        self.data_disk(g / "lay.qcow2", 3)
        write_state(g, ["lay.qcow2"])
        self.assertEqual(self.run_vs("publish", "lay")[0], 0, self.last_err)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        other = self.tmp / "other.qcow2"
        subprocess.run(["qemu-img", "convert", "-q", "-O", "qcow2", "-o", "cluster_size=65536",
                        str(g / "lay.qcow2"), str(other)], check=True)
        subprocess.run(["qemu-img", "snapshot", "-c", "fresh-install", str(other)], check=True)
        os.rename(other, g / "lay.qcow2")
        st = json.loads((g / "image-state").read_text())
        st["sha256"]["lay.qcow2"] = sha(g / "lay.qcow2")
        (g / "image-state").write_text(json.dumps(st, indent=1))
        o = self.obj_of(self.mirror, "lay")
        self.assertNotEqual(sha(o), st["sha256"]["lay.qcow2"])
        rc, out, err = self.run_vs("compress", "lay")
        self.assertEqual(rc, 0, err)
        self.assertIn("reencoded", out)
        self.assertEqual(sha(g / "lay.qcow2"), sha(o))
        self.assertEqual(json.loads((g / "image-state").read_text())["sha256"]["lay.qcow2"], sha(o))
        r = subprocess.run(["qemu-img", "compare", "-q", str(g / "lay.qcow2"), str(o)])
        self.assertEqual(r.returncode, 0)
        # a disk whose content isn't its generation's is left alone
        subprocess.run(["qemu-io", "-c", "write -P 0x5a 0 64k", str(g / "lay.qcow2")], check=True, capture_output=True)
        st["sha256"]["lay.qcow2"] = sha(g / "lay.qcow2")
        (g / "image-state").write_text(json.dumps(st, indent=1))
        rc, out, err = self.run_vs("compress", "lay")
        self.assertNotIn("reencoded", out)
        self.assertNotEqual(sha(g / "lay.qcow2"), sha(o))


# --- retention: keep only each guest's latest version on the local hosts ------------

class TestRetention(StoreTest):
    """VM_STORE_KEEP (default 1): the mirror drops a superseded version's objects once Bigfoot
    holds it (its masters keep the history), and a cache drops what no kept version needs."""

    def setUp(self):
        super().setUp()
        self.bf_stage.mkdir(parents=True)
        rc, _, err = self.run_vs("init", "--bigfoot")
        self.assertEqual(rc, 0, err)

    def update(self, name, updates, gdir=None):
        g = gdir or self.vms / name
        (g / f"{name}.qcow2").unlink()
        make_disk(g / f"{name}.qcow2", 900 + updates)
        write_state(g, [f"{name}.qcow2"], updates=updates)
        return g

    def publish(self, *argv):
        rc, out, err = self.run_vs("publish", *argv)
        self.assertEqual(rc, 0, err)
        return out.split()[1] if out.split() else None

    def disk_obj(self, root, guest, vid):
        return root / "objects" / self.manifest(root, guest, vid)["disks"][0]["chain"][0]

    def two_versions(self, name="r1", push_first=True):
        """NAME@v1, pushed (if PUSH_FIRST), then NAME@v2 published over it (latest)."""
        self.guest(name)
        v1 = self.publish(name)
        if push_first:
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.update(name, 1)
        v2 = self.publish(name)
        self.assertEqual(self.latest(self.mirror, name), v2)
        return v1, v2

    def test_publish_drops_the_superseded_pushed_version(self):
        v1, v2 = self.two_versions()
        o1, o2 = self.disk_obj(self.mirror, "r1", v1), self.disk_obj(self.mirror, "r1", v2)
        self.assertFalse(o1.exists(), self.last_err)          # Bigfoot holds v1: gone here
        self.assertTrue(o2.exists())
        self.assertIn("pruned", self.last_err)
        vd = self.mirror / "guests" / "r1" / "versions"
        self.assertTrue((vd / f"{v1}.json").exists())           # the manifest stays: the history
        self.assertTrue((vd / f"{v1}.pruned").exists())
        self.assertTrue((self.bf_root / "objects" / o1.name).exists())   # never deleted there
        # v2's sidecars (the same key as v1's) are kept
        for o in vs.manifest_objects(self.manifest(self.mirror, "r1", v2)):
            self.assertTrue((self.mirror / "objects" / o).exists(), o)
        rc, out, err = self.run_vs("verify")
        self.assertEqual(rc, 0, out + err)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        rc, out, err = self.run_vs("verify", "--where", "bigfoot")
        self.assertEqual(rc, 0, out + err)
        self.assertNotIn("not here", out)
        rc, out, _ = self.run_vs("list", "r1")
        self.assertIn("pruned", [l for l in out.splitlines() if v1 in l][0])

    def test_an_unpushed_version_is_kept_until_push(self):
        v1, v2 = self.two_versions(push_first=False)
        o1 = self.disk_obj(self.mirror, "r1", v1)
        self.assertTrue(o1.exists())                            # Bigfoot hasn't it: kept
        rc, out, err = self.run_vs("gc", "--dry-run")
        self.assertEqual(rc, 0, err)
        self.assertIn("unpushed", out)
        self.assertTrue(o1.exists())
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)   # push prunes
        self.assertFalse(o1.exists(), self.last_err)
        self.assertTrue(self.disk_obj(self.mirror, "r1", v2).exists())
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)

    def test_bigfoot_down_prunes_nothing(self):
        self.guest("r1")
        v1 = self.publish("r1")
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.update("r1", 1)
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            self.publish("r1")
        self.assertTrue(self.disk_obj(self.mirror, "r1", v1).exists())
        self.assertIn("not pruning", self.last_err)

    def test_keep_setting(self):
        with mock.patch.dict(os.environ, {"VM_STORE_KEEP": "all"}):
            v1, v2 = self.two_versions()
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.assertTrue(self.disk_obj(self.mirror, "r1", v1).exists())
        with mock.patch.dict(os.environ, {"VM_STORE_KEEP": "2"}):
            self.update("r1", 2)
            v3 = self.publish("r1")
            self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.assertFalse(self.disk_obj(self.mirror, "r1", v1).exists())
        self.assertTrue(self.disk_obj(self.mirror, "r1", v2).exists())
        self.assertTrue(self.disk_obj(self.mirror, "r1", v3).exists())
        rc, out, err = self.run_vs("gc", "--keep", "1")
        self.assertEqual(rc, 0, err)
        self.assertFalse(self.disk_obj(self.mirror, "r1", v2).exists())
        self.assertTrue(self.disk_obj(self.mirror, "r1", v3).exists())
        for bad in ("0", "x", "-1"):
            with mock.patch.dict(os.environ, {"VM_STORE_KEEP": bad}):
                self.assertEqual(self.run_vs("gc")[0], 2, bad)

    def test_vms_version_overlay_and_set_latest_are_kept(self):
        # vms/G at an older version than latest (publish --from with an update): kept
        self.guest("r1")
        v1 = self.publish("r1")
        other = self.tmp / "from" / "r1"
        shutil.copytree(self.vms / "r1", other)
        self.update("r1", 1, gdir=other)
        v2 = self.publish("r1", "--from", str(other))
        self.assertEqual(self.latest(self.mirror, "r1"), v2)
        # an overlay on another guest's old version: kept
        self.guest("r2")
        w1 = self.publish("r2")
        make_qcow2(self.scan / "ov.qcow2", backing=str(self.disk_obj(self.mirror, "r2", w1)))
        self.update("r2", 1)
        self.publish("r2")
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.assertTrue(self.disk_obj(self.mirror, "r1", v1).exists(), self.last_err)
        self.assertTrue(self.disk_obj(self.mirror, "r2", w1).exists(), self.last_err)
        rc, out, err = self.run_vs("gc", "--dry-run")
        self.assertIn(f"r1@{v1}", out)
        self.assertIn("vms/", out)
        self.assertIn("overlay", out)
        # once the overlay is gone, the next prune takes w1
        (self.scan / "ov.qcow2").unlink()
        self.assertEqual(self.run_vs("gc")[0], 0, self.last_err)
        self.assertFalse(self.disk_obj(self.mirror, "r2", w1).exists())

    def test_latest_never_moves_to_a_pruned_version(self):
        self.guest("r1")
        keep = self.tmp / "old" / "r1"
        shutil.copytree(self.vms / "r1", keep)
        v1 = self.publish("r1")
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        self.update("r1", 1)
        v2 = self.publish("r1")
        self.assertFalse(self.disk_obj(self.mirror, "r1", v1).exists())
        rc, out, err = self.run_vs("publish", "r1", "--from", str(keep), "--set-latest")
        self.assertEqual(rc, 1, err)
        self.assertIn("pruned", err)
        self.assertEqual(self.latest(self.mirror, "r1"), v2)

    def test_cache_drops_versions_no_link_needs(self):
        self.init_cache(cap="10G")
        cwork = self.tmp / "cwork"
        (cwork / "vms").mkdir(parents=True)
        self.guest("c1")
        v1 = self.publish("c1")
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork)}):
            self.assertEqual(self.run_vs("link", "c1", root=self.cache)[0], 0, self.last_err)
        o1 = self.cache / "objects" / self.disk_obj(self.mirror, "c1", v1).name
        self.assertTrue(o1.exists())
        for o in os.listdir(self.cache / "used"):                # long unused
            t = time.time() - 30 * 86400
            os.utime(self.cache / "used" / o, (t, t))
        self.update("c1", 1)
        v2 = self.publish("c1")
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork)}):
            rc, out, err = self.run_vs("link", "c1", root=self.cache)   # relink-caches' step
        self.assertEqual(rc, 0, err)
        self.assertFalse(o1.exists(), err)                        # far under the cap, yet gone
        self.assertFalse((self.cache / "live" / "c1" / v1).exists())
        self.assertTrue((cwork / "vms" / "c1" / "c1.qcow2").is_file())
        self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)
        # an old version ensured just now (a job's pin) is kept by its stamp
        self.assertEqual(self.run_vs("ensure", f"c1@{v1}", root=self.cache)[0], 0, self.last_err)
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork)}):
            self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
        self.assertTrue(o1.exists())
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork), "VM_STORE_KEEP": "all"}):
            for o in os.listdir(self.cache / "used"):
                t = time.time() - 30 * 86400
                os.utime(self.cache / "used" / o, (t, t))
            self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
        self.assertTrue(o1.exists())                              # keep=all: under the cap, all stay

    def test_cache_prune_only_never_evicts_and_link_can_leave_it(self):
        self.init_cache(cap="10G")
        cwork = self.tmp / "cwork"
        (cwork / "vms").mkdir(parents=True)
        for g in ("c1", "c2"):
            self.guest(g)
            self.publish(g)
        v1 = self.latest(self.mirror, "c1")
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork)}):
            self.assertEqual(self.run_vs("link", "c1", root=self.cache)[0], 0, self.last_err)
        self.assertEqual(self.run_vs("ensure", "c2", root=self.cache)[0], 0, self.last_err)   # cached, no link
        o1 = self.cache / "objects" / self.disk_obj(self.mirror, "c1", v1).name
        oc2 = self.cache / "objects" / self.disk_obj(self.mirror, "c2", self.latest(self.mirror, "c2")).name
        for o in os.listdir(self.cache / "used"):
            t = time.time() - 30 * 86400
            os.utime(self.cache / "used" / o, (t, t))
        self.update("c1", 1)
        self.publish("c1")
        # relink-caches' per-guest link: no prune of its own (the host prunes once after all)
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork), "VM_STORE_LINK_PRUNE": "0"}):
            rc, out, err = self.run_vs("link", "c1", root=self.cache)
        self.assertEqual(rc, 0, err)
        self.assertTrue(o1.exists(), err)
        # gc --prune-only: retention, and nothing evicted though far over the cap
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork), "VM_STORE_CAP": "1M"}):
            rc, out, err = self.run_vs("gc", "--prune-only", root=self.cache)
        self.assertEqual(rc, 0, out + err)
        self.assertIn(f"pruned c1@{v1}", out)
        self.assertFalse(o1.exists())
        self.assertTrue(oc2.exists())                             # the latest, unlinked: kept
        self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)

    def test_verify_bigfoot_finds_a_pruned_object_lost_there(self):
        v1, v2 = self.two_versions()
        o1 = self.disk_obj(self.mirror, "r1", v1)
        self.assertFalse(o1.exists())
        rc, out, err = self.run_vs("verify", "--where", "bigfoot")
        self.assertEqual(rc, 0, out + err)
        (self.bf_root / "objects" / o1.name).unlink()             # Bigfoot lost the only copy
        rc, out, err = self.run_vs("verify", "--where", "bigfoot")
        self.assertNotEqual(rc, 0, out + err)
        self.assertIn(o1.name, out + err)
        self.assertIn(f"r1@{v1}", out + err)


# --- disk sets (manifest kind "diskset", section 1.5) ------------------------------------

class TestDiskset(StoreTest):
    """A test's disks published with --diskset: stored, pushed, ensured and gc'd as any version,
    never linked into a vms/, never relinked, never in status --farm."""

    def setUp(self):
        super().setUp()
        self.src = self.tmp / "zoo-src"           # outside vms/: publish --from
        self.src.mkdir()
        make_disk(self.src / "zoo.qcow2", 701, snapshot=False)
        make_disk(self.src / "usbzoo.qcow2", 702, snapshot=False)
        (self.src / "vm-run-options").write_text("--disk usbzoo.qcow2\n")

    def publish_zoo(self, *extra):
        rc, out, err = self.run_vs("publish", "--from", str(self.src), "--diskset", "ro-boot-zoo", *extra)
        self.assertEqual(rc, 0, err)
        return out.split()[1]

    def test_publish_marks_the_manifest_and_relinks_nothing(self):
        self.guest("g1")
        self.assertNotIn("kind", self.manifest(self.mirror, "g1") if self.run_vs("publish", "g1")[0] == 0 else {})
        fake = FakeFarm({"m@cage.local": all_ok})
        with mock.patch.object(vs, "run_lines", fake), \
                mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"}):
            rc, out, err = self.run_vs("publish", "--from", str(self.src), "--diskset", "ro-boot-zoo")
        self.assertEqual(rc, 0, err)
        vid = out.split()[1]
        self.assertTrue(vid.startswith("i"), vid)
        m = self.manifest(self.mirror, "ro-boot-zoo")
        self.assertEqual((m["kind"], [d["name"] for d in m["disks"]]), ("diskset", ["zoo.qcow2", "usbzoo.qcow2"]))
        self.assertEqual(fake.calls, [])               # a first version moves latest, yet no relink
        self.assertIn("ro-boot-zoo: a disk set: no cache host links it", err)
        self.assertEqual(vs.disksets(vs.Store(self.mirror, vs.Config(os.environ))), {"ro-boot-zoo"})
        # Republishing the same disks: already there, and still no relink.
        self.assertEqual(self.publish_zoo(), vid)

    def test_diskset_goes_with_from_and_a_name_keeps_its_kind(self):
        self.guest("g1")
        self.assertEqual(self.run_vs("publish", "--diskset", "g1")[0], 2)
        self.assertEqual(self.run_vs("publish", "g1")[0], 0)
        rc, _, err = self.run_vs("publish", "--from", str(self.vms / "g1"), "--diskset", "g1")
        self.assertEqual(rc, 1, err)
        self.assertIn("g1's latest is a guest, not a diskset", err)
        self.publish_zoo()
        rc, _, err = self.run_vs("publish", "--from", str(self.src), "ro-boot-zoo", "--set-latest")
        self.assertEqual(rc, 1, err)
        self.assertIn("ro-boot-zoo's latest is a diskset, not a guest", err)

    def test_old_manifests_read_as_guests(self):
        self.assertEqual(vs.manifest_kind({"schema": 1}), "guest")
        self.assertEqual(vs.manifest_kind({"schema": 1, "kind": "diskset"}), "diskset")
        self.guest("g1")
        self.run_vs("publish", "g1")
        st = vs.Store(self.mirror, vs.Config(os.environ))
        self.assertEqual((vs.latest_kind(st, "g1"), vs.latest_kind(st, "nosuch"), vs.disksets(st)),
                         ("guest", "guest", set()))

    def test_ensure_gives_the_folder_and_link_refuses(self):
        vid = self.publish_zoo()
        self.init_cache()
        cwork = self.tmp / "cwork"
        (cwork / "vms").mkdir(parents=True)
        rc, out, err = self.run_vs("ensure", f"ro-boot-zoo@{vid}", root=self.cache)
        self.assertEqual(rc, 0, err)
        leaf = Path(out.strip())
        self.assertEqual(sha(leaf / "zoo.qcow2"), sha(self.src / "zoo.qcow2"))
        self.assertEqual(sha(leaf / "usbzoo.qcow2"), sha(self.src / "usbzoo.qcow2"))
        with mock.patch.dict(os.environ, {"BKO_WORK": str(cwork)}):
            for ref in ("ro-boot-zoo", f"ro-boot-zoo@{vid}"):
                for dry in ((), ("--dry-run",)):
                    rc, out, err = self.run_vs("link", ref, *dry, root=self.cache)
                    self.assertEqual((rc, out), (1, ""), err)
                    self.assertIn("ro-boot-zoo is a disk set (a test's disks, not a guest): link never puts it", err)
            self.assertFalse(os.path.lexists(cwork / "vms" / "ro-boot-zoo"))
            # A link made by hand (or by an older vm-store): link --all refuses it too.
            (cwork / "vms" / "ro-boot-zoo").symlink_to(leaf)
            rc, out, err = self.run_vs("link", "--all", root=self.cache)
            self.assertEqual(rc, 1, err)
            self.assertIn("is a disk set", err)

    def test_relink_skips_it_and_refuses_it_named(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.publish_zoo()
        fake = FakeFarm({"m@cage.local": all_ok})
        FakeFarm.vids = {"g1": self.latest(self.mirror, "g1")}
        with mock.patch.object(vs, "run_lines", fake), \
                mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"}):
            rc, out, err = self.run_vs("relink-caches")
            self.assertEqual((rc, out.splitlines()), (0, ["cage: 1 linked"]), err)
            self.assertEqual([c["args"]["guests"] for c in fake.calls], [["g1"]])
            self.assertIn("skipping ro-boot-zoo: a disk set, not a guest (never linked)", err)
            rc, out, err = self.run_vs("relink-caches", "ro-boot-zoo")
            self.assertEqual(rc, 1, err)
            self.assertIn("ro-boot-zoo: a disk set, not a guest: relink-caches never links it", err)
            self.assertEqual(len(fake.calls), 1)

    def test_status_farm_leaves_it_out(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.publish_zoo()
        hvms = self.tmp / "cage" / "vms"
        hvms.mkdir(parents=True)
        leaf = self.tmp / "croot" / "live" / "g1" / self.latest(self.mirror, "g1") / "g1"
        leaf.mkdir(parents=True)
        (leaf / ".vm-store.json").write_text(json.dumps({"version": self.latest(self.mirror, "g1")}))
        (hvms / "g1").symlink_to(leaf)
        orig = vs.remote_py

        def fake(host, script, args, timeout=vs.REMOTE_TIMEOUT):
            return orig(None, script, dict(args, vms=str(hvms)) if host else args, timeout)
        with mock.patch.object(vs, "remote_py", fake), \
                mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"}):
            rc, out, err = self.run_vs("status", "--farm", "--json")
        f = json.loads(out)
        self.assertEqual((rc, f["skew"]), (0, 0), err)
        self.assertNotIn("ro-boot-zoo", f["latest"])
        self.assertNotIn("ro-boot-zoo", f["hosts"]["cage"]["guests"])


# --- rebuild inputs (manifest kind "inputs", docs/design/iso-store.md) -------------------

def can_reflink(d):
    p = Path(d) / "probe"
    p.write_bytes(b"x" * 4096)
    try:
        return vs.reflink_ok(p, Path(d))
    finally:
        p.unlink()


class TestInputs(StoreTest):
    """Rebuild inputs as entries in.NAME: published from a folder, materialized as reflink copies
    with names and modes, linked into the inputs dir, held while a build runs, pruned on the
    mirror only with VM_STORE_INPUTS_PRUNE=1 and fetched back from Bigfoot."""

    def setUp(self):
        super().setUp()
        self.inputs = self.tmp / "rebuild-inputs"
        self.inputs.mkdir()
        self.hotfile = self.tmp / "keep-hot"
        self.hotfile.write_text("# none\n")
        env = {"VM_STORE_INPUTS_DIR": str(self.inputs), "VM_STORE_INPUTS_ATTIC": str(self.tmp / "attic"),
               "VM_STORE_INPUTS_KEEP_HOT": str(self.hotfile), "VM_STORE_INPUTS_WT": str(self.tmp / "*-wt"),
               "VM_STORE_INPUTS_PRUNE": "", "VM_STORE_INPUTS_CAP": "", "VM_STORE_INPUTS_HOT": "",
               "VM_STORE_INPUTS_COPY": "" if can_reflink(self.tmp) else "full"}
        p = mock.patch.dict(os.environ, env)
        p.start()
        self.addCleanup(p.stop)
        self.src = self.tmp / "src"

    def folder(self, name="mageia10", files=None):
        d = self.src / name
        d.mkdir(parents=True, exist_ok=True)
        files = files or {"Mageia-10-x86_64.iso": (b"ISO" * 5000, 0o644),
                          "SHA256SUMS": (b"sums\n", 0o664),
                          "tools/run.sh": (b"#!/bin/sh\necho hi\n", 0o755),
                          "copy-of.iso": (b"ISO" * 5000, 0o644)}
        for rel, (data, mode) in files.items():
            p = d / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(data)
            p.chmod(mode)
        return d

    def publish(self, d, name=None, *extra, rc=0):
        args = ["publish", "--from", str(d), "--inputs"] + ([name] if name else []) + list(extra)
        got, out, err = self.run_vs(*args)
        self.assertEqual(got, rc, err)
        return out.split()[1] if got == 0 and out.split() else None

    def bigfoot(self):
        self.bf_stage.mkdir(parents=True)
        self.assertEqual(self.run_vs("init", "--bigfoot")[0], 0, self.last_err)

    def age(self, root, days=30):
        for o in os.listdir(root / "used"):
            t = time.time() - days * 86400
            os.utime(root / "used" / o, (t, t))

    # --- section 1.4: which files ---

    def test_input_files_rules(self):
        quiet = contextlib.redirect_stderr(io.StringIO())       # input_files says what it skips
        quiet.__enter__()
        self.addCleanup(quiet.__exit__, None, None, None)
        d = self.folder("f", {"a.iso": (b"a", 0o644), "sub/b.img": (b"b", 0o644), ".hidden": (b"h", 0o644),
                              "x/study.txt": (b"x", 0o644), "try2/t": (b"t", 0o644), "dl.log": (b"l", 0o644),
                              "c.iso": (b"c", 0o644), "c.iso.part": (b"cp", 0o644), "fetch.pid": (b"999999999\n", 0o644),
                              "qubes-bko-1a2b.iso": (b"q", 0o644), "qubes-bko-1a2b.iso.sha256": (b"q", 0o644),
                              "p-auto-part-9f.iso": (b"p", 0o644), "notes.joined": (b"j", 0o644)})
        self.assertEqual(vs.input_files(d), ["a.iso", "sub/b.img"])
        self.assertEqual(vs.input_files(d, include=["x/study.txt", "c.iso"]), ["a.iso", "c.iso", "sub/b.img", "x/study.txt"])
        self.assertEqual(vs.input_files(d, exclude=["sub"]), ["a.iso"])
        # refusals: a live download, a symlink, a guest's recovery key
        (d / "fetch.pid").write_text(f"{os.getpid()}\n")
        with self.assertRaisesRegex(vs.StoreError, "a download runs"):
            vs.input_files(d)
        (d / "fetch.pid").unlink()
        (d / "big.iso.part.3").write_bytes(b"z")
        with self.assertRaisesRegex(vs.StoreError, "split download"):
            vs.input_files(d)
        (d / "big.iso.part.3").unlink()
        (d / "link.iso").symlink_to("a.iso")
        with self.assertRaisesRegex(vs.StoreError, "symlink"):
            vs.input_files(d)
        self.assertEqual(vs.input_files(d, exclude=["link.iso"]), ["a.iso", "sub/b.img"])
        (d / "link.iso").unlink()
        (d / "x" / "dangling").symlink_to("nowhere")                # inside a skipped dir: skipped
        self.assertEqual(vs.input_files(d), ["a.iso", "sub/b.img"])
        (d / "uc24-fde.recovery").write_bytes(b"k")
        with self.assertRaisesRegex(vs.StoreError, "recovery key"):
            vs.input_files(d)
        # the study and scratch dirs only at the top: Slackware's tree has its X series in slackware64/x
        t = self.folder("slackware15", {"slackware64/x/xorg.txz": (b"x", 0o644), "slackware64/a/bash.txz": (b"a", 0o644),
                                        "x/notes": (b"n", 0o644)})
        self.assertEqual(vs.input_files(t), ["slackware64/a/bash.txz", "slackware64/x/xorg.txz"])
        # a top .vm-store.json is a live dir's record name: never taken, --include or not
        (t / ".vm-store.json").write_text("{}")
        self.assertEqual(vs.input_files(t, include=[".vm-store.json"]), ["slackware64/a/bash.txz", "slackware64/x/xorg.txz"])

    # --- sections 1.1-1.3: publish ---

    def test_publish_manifest_vid_modes_and_dedupe(self):
        d = self.folder()
        fake = FakeFarm({"m@cage.local": all_ok})
        with mock.patch.object(vs, "run_lines", fake), \
                mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"}):
            rc, out, err = self.run_vs("publish", "--from", str(d), "--inputs", "--note", "first")
        self.assertEqual(rc, 0, err)
        name, vid = out.split()
        self.assertEqual(name, "in.mageia10")                      # in. + the folder's name
        self.assertTrue(vs.VID_RE.fullmatch(vid) and vid[0] == "i", vid)
        self.assertEqual(fake.calls, [])
        self.assertIn("in.mageia10: rebuild inputs: no cache host links it", err)
        m = self.manifest(self.mirror, "in.mageia10")
        self.assertEqual((m["kind"], m["disks"], m["note"], m["filter"]), ("inputs", [], "first",
                                                                          {"include": [], "exclude": []}))
        self.assertEqual(sorted(m["files"]), ["Mageia-10-x86_64.iso", "SHA256SUMS", "copy-of.iso", "tools/run.sh"])
        self.assertEqual({r: f["mode"] for r, f in m["files"].items()},
                         {"Mageia-10-x86_64.iso": "0644", "SHA256SUMS": "0664", "copy-of.iso": "0644", "tools/run.sh": "0755"})
        self.assertEqual(m["files"]["copy-of.iso"]["object"], m["files"]["Mageia-10-x86_64.iso"]["object"])
        objs = sorted(os.listdir(self.mirror / "objects"))
        self.assertEqual(len([o for o in objs if o.endswith(".file")]), 3)  # identical bytes: one object
        for o in objs:
            if o.endswith(".file"):
                self.assertEqual(stat_mode(self.mirror / "objects" / o), 0o400)
                self.assertEqual(sha(self.mirror / "objects" / o), vs.OBJ_RE.fullmatch(o)[1])
        self.assertEqual(self.latest(self.mirror, "in.mageia10"), vid)
        self.assertEqual(vs.nonguests(vs.Store(self.mirror, vs.Config(os.environ))), {"in.mageia10": "inputs"})
        # the same tree again: nothing new
        self.assertEqual(self.publish(d, "in.mageia10"), vid)
        self.assertIn("already published", self.last_err)
        # a changed folder is a new version, and latest always moves to it (no --set-latest)
        (d / "SHA256SUMS").write_bytes(b"other sums\n")
        v2 = self.publish(d, "in.mageia10")
        self.assertNotEqual(v2, vid)
        self.assertEqual(self.latest(self.mirror, "in.mageia10"), v2)
        # a mode change is a new version too
        (d / "SHA256SUMS").chmod(0o644)
        self.assertNotIn(self.publish(d, "in.mageia10"), (vid, v2))
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)
        rc, out, _ = self.run_vs("list", "in.mageia10", "--json")
        rows = json.loads(out)["in.mageia10"]
        self.assertEqual({r["kind"] for r in rows}, {"inputs"})
        first = next(r for r in rows if r["version"] == vid)
        self.assertEqual(first["bytes"], 2 * 15000 + 5 + len(b"#!/bin/sh\necho hi\n"))

    def test_publish_refusals(self):
        d = self.folder()
        self.assertEqual(self.run_vs("publish", "--inputs", "in.x")[0], 2)            # --inputs goes with --from
        self.assertEqual(self.run_vs("publish", "--from", str(d), "--inputs", "--diskset", "in.x")[0], 2)
        self.assertEqual(self.run_vs("publish", "g1", "--include", "*")[0], 2)
        self.assertEqual(self.publish(d, "mageia10", rc=2), None)                   # no in. prefix
        self.assertIn("in.NAME", self.last_err)
        (d / "k.recovery").write_bytes(b"k")
        self.publish(d, "in.mageia10", rc=1)
        self.assertIn("recovery key", self.last_err)
        self.assertFalse((self.mirror / "guests" / "in.mageia10" / "latest").exists())
        self.publish(d, "in.mageia10", "--exclude", "*.recovery")
        self.assertEqual(self.manifest(self.mirror, "in.mageia10")["filter"]["exclude"], ["*.recovery"])
        # a name keeps one kind
        g = self.guest("in.guest")
        self.assertEqual(self.run_vs("publish", "in.guest")[0], 0, self.last_err)
        self.publish(g, "in.guest", rc=1)
        self.assertIn("in.guest's latest is a guest, not a inputs", self.last_err)
        # publish runs on the mirror only
        self.init_cache()
        rc, _, err = self.run_vs("publish", "--from", str(d), "--inputs", "in.y", root=self.cache)
        self.assertEqual(rc, 1, err)

    # --- section 1.5: materialize, the record, 0555 dirs, rebuild of a changed copy ---

    def test_link_on_the_mirror_makes_named_copies(self):
        d = self.folder()
        vid = self.publish(d)
        rc, out, err = self.run_vs("link", "--inputs", "in.mageia10")
        self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
        link = self.inputs / "mageia10"
        leaf = self.mirror / "live" / "in.mageia10" / vid / "in.mageia10"
        self.assertTrue(link.is_symlink())
        self.assertEqual(os.path.realpath(link), str(leaf))
        for rel in ("Mageia-10-x86_64.iso", "SHA256SUMS", "tools/run.sh", "copy-of.iso"):
            p = link / rel
            self.assertTrue(p.is_file() and not p.is_symlink(), rel)
            self.assertEqual(sha(p), sha(d / rel))
            self.assertEqual(stat_mode(p), stat_mode(d / rel), rel)
            self.assertEqual(os.path.basename(os.path.realpath(p)), os.path.basename(rel))
        self.assertTrue(os.access(link / "tools/run.sh", os.X_OK))
        self.assertEqual((stat_mode(leaf), stat_mode(leaf / "tools")), (0o555, 0o555))
        self.assertFalse((leaf / "image-state").exists())
        rec = json.loads((leaf / ".vm-store.json").read_text())
        self.assertEqual((rec["kind"], rec["version"]), ("inputs", vid))
        self.assertEqual(rec["files"]["SHA256SUMS"]["size"], 5)
        if not IS_ROOT:
            with self.assertRaises(PermissionError):
                (leaf / "new-file").write_bytes(b"no")           # a builder can't add files there
        # a cp of a copy is writable; the copies are writable by their owner (modes as published)
        shutil.copy(link / "SHA256SUMS", self.tmp / "mine")
        (self.tmp / "mine").write_bytes(b"ok")
        # the mirror stamps inputs (section 1.7)
        self.assertTrue(set(vs.manifest_objects(self.manifest(self.mirror, "in.mageia10"))) <= set(os.listdir(self.mirror / "used")))
        # again: nothing to do; --dry-run says so
        rc, out, err = self.run_vs("link", "--inputs", "in.mageia10")
        self.assertEqual(rc, 0, err)
        self.assertIn("already links", err)
        # a guest link refuses inputs, and link --inputs a real folder without --adopt
        self.init_cache()
        rc, _, err = self.run_vs("link", "in.mageia10", root=self.cache)
        self.assertEqual(rc, 1, err)
        self.assertIn("link --inputs in.mageia10", err)
        real = self.folder("other")
        shutil.copytree(real, self.inputs / "other")
        self.publish(real)
        rc, _, err = self.run_vs("link", "--inputs", "in.other")
        self.assertEqual(rc, 1, err)
        self.assertIn("unpublished inputs", err)
        self.assertTrue((self.inputs / "other").is_dir() and not (self.inputs / "other").is_symlink())
        self.assertEqual(self.run_vs("link", "--adopt", "in.other")[0], 2)            # --adopt goes with --inputs
        # publish --from the inputs dir's link: named by the link (in.mageia10), not by where it leads
        rc, out, err = self.run_vs("publish", "--from", str(link), "--inputs")
        self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)

    def test_an_inputs_publish_whose_shared_object_went_meanwhile_publishes_nothing(self):
        d = self.folder()
        vid = self.publish(d)
        st = vs.Store(self.mirror, vs.Config(os.environ))
        m = self.manifest(self.mirror, "in.mageia10")
        m2 = dict(m, version="i0123456789abcdef")
        gone = m["files"]["SHA256SUMS"]["object"]
        (st.obj(gone)).unlink()                   # a prune took it after the publish deduped it
        tmp = st.incoming / "tmp.x"
        tmp.write_bytes(b"new")
        with self.assertRaisesRegex(vs.StoreError, "went meanwhile"):
            vs.commit_version(st, "in.mageia10", "i0123456789abcdef", m2, [(tmp, "sha256-" + "0" * 64 + ".file")],
                              True, whole=True)
        self.assertFalse(tmp.exists())
        self.assertFalse((st.vdir("in.mageia10") / "i0123456789abcdef.json").exists())
        self.assertEqual(self.latest(self.mirror, "in.mageia10"), vid)

    def test_a_changed_copy_is_rebuilt_unless_held(self):
        d = self.folder()
        vid = self.publish(d)
        self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10")[0], 0, self.last_err)
        p = self.inputs / "mageia10" / "SHA256SUMS"
        p.write_bytes(b"a builder wrote this\n")
        rc, out, err = self.run_vs("verify")
        self.assertEqual(rc, 1, out + err)
        self.assertIn("live copy SHA256SUMS changed", out)
        self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10")[0], 0, self.last_err)
        self.assertIn("rebuilt 1 changed live copy", self.last_err)
        self.assertEqual(p.read_bytes(), b"sums\n")
        self.assertEqual(stat_mode(p), 0o664)
        self.assertEqual(self.run_vs("verify", "--deep")[0], 0, self.last_err)
        # same size, same mtime, other bytes: only --deep finds it
        st = os.stat(p)
        p.write_bytes(b"SUMS\n")
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)
        rc, out, _ = self.run_vs("verify", "--deep")
        self.assertEqual(rc, 1)
        self.assertIn("its bytes aren't", out)
        # a live hold leaves a changed copy alone (the build may be using it)
        self.assertEqual(self.run_vs("hold", f"in.mageia10@{vid}", "build1", "--pid", str(os.getpid()))[0], 0,
                         self.last_err)
        p.write_bytes(b"in use\n")
        rc, out, err = self.run_vs("ensure", "in.mageia10", "--json")
        self.assertEqual(rc, 0, err)
        self.assertEqual(json.loads(out)["changed"], ["SHA256SUMS"])
        self.assertIn("held by build1", err)
        self.assertEqual(p.read_bytes(), b"in use\n")
        self.assertEqual(self.run_vs("release", "build1")[0], 0)
        self.assertEqual(self.run_vs("ensure", "in.mageia10")[0], 0, self.last_err)
        self.assertEqual(p.read_bytes(), b"sums\n")

    def test_reflink_refusal_stops_materialize(self):
        if can_reflink(self.tmp):
            self.skipTest("this file system reflinks")
        d = self.folder()
        self.publish(d)
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_COPY": ""}):
            rc, _, err = self.run_vs("ensure", "in.mageia10")
        self.assertEqual(rc, 1, err)
        self.assertIn("refused the clone", err)
        self.assertIn("VM_STORE_INPUTS_COPY=full", err)
        self.assertFalse((self.mirror / "live" / "in.mageia10" / self.latest(self.mirror, "in.mageia10")).exists())
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_COPY": "bogus"}):
            self.assertEqual(self.run_vs("ensure", "in.mageia10")[0], 2)

    # --- sections 1.6, 1.7: caches, holds, gc removes the link ---

    def test_cache_fetches_links_holds_and_gc_evicts_with_the_link(self):
        d = self.folder()
        vid = self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        child = subprocess.Popen(["sleep", "300"])
        self.addCleanup(lambda: (child.kill(), child.wait()))
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin)}):
            rc, out, err = self.run_vs("link", "--inputs", "in.mageia10", "--hold", "rb1", "--pid", str(child.pid),
                                       root=self.cache)
            self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
            self.assertTrue(any("objects/sha256-" in c["src"] for c in self.rsync_calls()))
            self.assertEqual(sha(cin / "mageia10" / "copy-of.iso"), sha(d / "copy-of.iso"))
            self.assertTrue((self.cache / "holds" / "in.mageia10" / "rb1").is_file())
            self.age(self.cache)
            with mock.patch.dict(os.environ, {"VM_STORE_CAP": "1K"}):
                rc, out, err = self.run_vs("gc", root=self.cache)
            self.assertEqual(rc, 4, out + err)                    # the held version can't go
            self.assertIn("held by rb1", out + err)
            self.assertTrue((cin / "mageia10").is_symlink())
            st = self.run_vs("status", "--inputs", "--json", root=self.cache)[1]
            self.assertEqual(json.loads(st)["inputs"]["in.mageia10"]["versions"][vid]["held"], ["rb1"])
            child.kill()
            child.wait()                                        # the build ended (or crashed): its hold too
            with mock.patch.dict(os.environ, {"VM_STORE_CAP": "1K"}):
                rc, out, err = self.run_vs("gc", root=self.cache)
            self.assertEqual(rc, 0, out + err)
            self.assertFalse(os.path.lexists(cin / "mageia10"), err)    # gone with the version
            self.assertFalse((self.cache / "live" / "in.mageia10" / vid).exists())
            self.assertFalse((self.cache / "holds" / "in.mageia10" / "rb1").exists())   # the dead hold too
            self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)
            # a link held at its version isn't moved to a newer one
            self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)[0], 0, self.last_err)
            self.assertEqual(self.run_vs("hold", "in.mageia10", "rb2", "--hours", "1", root=self.cache)[0], 0)
            (d / "SHA256SUMS").write_bytes(b"new\n")
            v2 = self.publish(d)
            rc, out, err = self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)
            self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
            self.assertIn("held by rb2", err)
            self.assertEqual(self.run_vs("release", "rb2", root=self.cache)[1].split(), ["in.mageia10", "rb2"])
            rc, out, err = self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)
            self.assertEqual((rc, out.split()), (0, ["in.mageia10", v2]), err)
            self.assertEqual((cin / "mageia10" / "SHA256SUMS").read_bytes(), b"new\n")

    def test_a_cache_keeps_a_pinned_link_past_a_day_while_under_its_cap(self):
        d = self.folder()
        vid = self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin)}):
            rc, out, err = self.run_vs("link", "--inputs", f"in.mageia10@{vid}", root=self.cache)
            self.assertEqual(rc, 0, err)
            self.assertFalse((self.cache / "guests" / "in.mageia10" / "latest").exists())   # pinned: none cached
            self.age(self.cache, days=2)
            rc, out, err = self.run_vs("gc", "--prune-only", root=self.cache)
            self.assertEqual(rc, 0, out + err)
            self.assertTrue((cin / "mageia10").is_symlink(), out + err)     # no retention for a cache's inputs
            self.assertTrue((self.cache / "live" / "in.mageia10" / vid).is_dir())
            self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
            self.assertTrue((cin / "mageia10").is_symlink())               # under its cap: stays
            # an older version stays too, until the cap needs its room
            (d / "SHA256SUMS").write_bytes(b"new\n")
            v2 = self.publish(d)
            self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)[0], 0, self.last_err)
            self.age(self.cache, days=2)
            self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
            self.assertTrue((self.cache / "live" / "in.mageia10" / vid).is_dir())
            self.assertTrue((self.cache / "live" / "in.mageia10" / v2).is_dir())

    def test_cache_gc_frees_an_evicted_inputs_live_dir_at_once(self):
        # A reflink file system, by a free() that counts each distinct file's bytes once (an
        # object and its live copy share their extents): an evicted object frees nothing until
        # its live dir goes, so gc must take that at once and read free again.
        big = b"I" * (4 << 20)
        d = self.folder("mageia10", {"a.iso": (big, 0o644)})
        self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        base = 100 << 20

        def free(_p):
            seen = {}
            for top in (self.cache / "objects", self.cache / "live"):
                for dp, _, fns in os.walk(top):
                    for f in fns:
                        p = os.path.join(dp, f)
                        if not os.path.islink(p) and not f.startswith("."):
                            seen[sha(p)] = os.path.getsize(p)
            return base - sum(seen.values())
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin), "VM_STORE_INPUTS_COPY": ""}):
            with mock.patch.object(vs, "reflink_ok", lambda *a: True), \
                    mock.patch.object(vs, "copy_file", lambda s, t, how="auto": (shutil.copyfile(s, t), "reflink")[1]):
                self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)[0], 0, self.last_err)
            self.age(self.cache, days=3)
            floor = base - (4 << 20) - (1 << 20)
            with mock.patch.object(vs, "free_bytes", free), \
                    mock.patch.dict(os.environ, {"VM_STORE_ROOT": str(self.cache), "VM_STORE_FLOOR": str(floor)}):
                cfg = vs.Config()
                st = vs.Store(cfg.root, cfg)
                with contextlib.redirect_stderr(io.StringIO()), st.lock():
                    plan = vs.gc(cfg, st, need=2 << 20, protect=set(), keep=None)
            self.assertEqual(plan["free"], base)
            self.assertFalse(os.path.lexists(cin / "mageia10"))

    def test_a_qemu_reading_a_live_copy_keeps_its_version(self):
        d = self.folder()
        vid = self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin)}):
            self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10", root=self.cache)[0], 0, self.last_err)
            self.age(self.cache)
            release = self.hold(cin / "mageia10" / "Mageia-10-x86_64.iso", 100)     # a cdrom, unheld
            with mock.patch.dict(os.environ, {"VM_STORE_CAP": "1K"}):
                rc, out, err = self.run_vs("gc", root=self.cache)
            self.assertEqual(rc, 4, out + err)
            self.assertIn("qemu lock on", out + err)
            self.assertTrue((self.cache / "live" / "in.mageia10" / vid).is_dir())
            release()
            with mock.patch.dict(os.environ, {"VM_STORE_CAP": "1K"}):
                self.assertEqual(self.run_vs("gc", root=self.cache)[0], 0, self.last_err)
            self.assertFalse(os.path.lexists(cin / "mageia10"))

    def test_adopt_refuses_an_attic_a_folder_cant_be_renamed_into(self):
        d = self.folder()
        self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        cin.mkdir()
        shutil.copytree(d, cin / "mageia10")
        real_rename = os.rename

        def rename(a, b, *k):                  # a bind mount: EXDEV out of it, on one file system
            if str(a).startswith(str(cin)) and not str(b).startswith(str(cin)):
                raise OSError(errno.EXDEV, os.strerror(errno.EXDEV))
            return real_rename(a, b, *k)
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin)}), mock.patch.object(vs.os, "rename", rename):
            rc, out, err = self.run_vs("link", "--inputs", "--adopt", "in.mageia10", root=self.cache)
        self.assertEqual(rc, 1, err)
        self.assertIn("VM_STORE_INPUTS_ATTIC must be on the inputs dir's own mount; nothing adopted", err)
        self.assertEqual([o for o in os.listdir(self.cache / "objects") if o.endswith(".file")], [])
        self.assertTrue((cin / "mageia10").is_dir() and not (cin / "mageia10").is_symlink())
        self.assertEqual([n for n in os.listdir(cin) if n.startswith(".")], [])

    def test_no_such_entry(self):
        rc, _, err = self.run_vs("link", "--inputs", "in.nosuch")
        self.assertEqual(rc, 6, err)
        self.init_cache()
        rc, _, err = self.run_vs("link", "--inputs", "in.nosuch", root=self.cache)
        self.assertEqual(rc, 6, err)                              # Chopin answered: no such entry
        self.assertEqual(self.run_vs("link", "--inputs", "nosuch", root=self.cache)[0], 2)
        rc, _, err = self.run_vs("hold", "in.nosuch", "t")
        self.assertEqual(rc, 6, err)

    def test_adopt_a_matching_folder_fetches_nothing(self):
        d = self.folder()
        vid = self.publish(d)
        self.init_cache(cap="10G")
        cin = self.tmp / "cache-inputs"
        cin.mkdir()
        shutil.copytree(d, cin / "mageia10")
        (cin / "mageia10" / "dl.log").write_text("a log: skipped, as at publish\n")
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_DIR": str(cin),
                                          "VM_STORE_INPUTS_ATTIC": str(self.tmp / "cattic")}):
            rc, out, err = self.run_vs("link", "--inputs", "--adopt", "in.mageia10", "--dry-run", root=self.cache)
            self.assertEqual(rc, 0, err)
            self.assertTrue((cin / "mageia10").is_dir() and not (cin / "mageia10").is_symlink())
            rc, out, err = self.run_vs("link", "--inputs", "--adopt", "in.mageia10", root=self.cache)
            self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
            self.assertEqual([c for c in self.rsync_calls() if "objects/sha256-" in c["src"]], [])   # nothing fetched
            self.assertTrue((cin / "mageia10").is_symlink())
            self.assertTrue((self.tmp / "cattic" / "mageia10" / "dl.log").is_file())
            self.assertEqual(sha(cin / "mageia10" / "copy-of.iso"), sha(d / "copy-of.iso"))
            self.assertEqual(self.run_vs("verify", root=self.cache)[0], 0, self.last_err)
            # a folder that differs is refused, nothing changed
            shutil.copytree(d, cin / "other")
            other = self.folder("other")
            self.publish(other)
            (cin / "other" / "extra.iso").write_bytes(b"e")
            (cin / "other" / "SHA256SUMS").write_bytes(b"SUMS\n")
            rc, out, err = self.run_vs("link", "--inputs", "--adopt", "in.other", root=self.cache)
            self.assertEqual(rc, 1, err)
            self.assertIn("extra.iso: here, not in", err)
            self.assertIn("SHA256SUMS: other bytes", err)
            self.assertTrue((cin / "other").is_dir() and not (cin / "other").is_symlink())
            self.assertFalse((self.tmp / "cattic" / "other").exists())

    def test_adopt_on_the_mirror(self):
        d = self.folder()
        vid = self.publish(d)
        shutil.copytree(d, self.inputs / "mageia10")
        rc, out, err = self.run_vs("link", "--inputs", "--adopt", "in.mageia10")
        self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
        self.assertTrue((self.inputs / "mageia10").is_symlink())
        self.assertTrue((self.tmp / "attic" / "mageia10" / "copy-of.iso").is_file())

    # --- sections 1.7, 3.2: the mirror's retention, inputs_cap, fetch-back ---

    def test_mirror_prunes_only_when_switched_on_and_fetches_back(self):
        self.bigfoot()
        d = self.folder()
        vid = self.publish(d)
        self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10")[0], 0, self.last_err)
        objs = vs.manifest_objects(self.manifest(self.mirror, "in.mageia10"))
        # unpushed: kept even when pruning is on
        self.age(self.mirror)
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1"}):
            rc, out, err = self.run_vs("gc")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("unpushed", out)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        # the default (VM_STORE_INPUTS_PRUNE=0): nothing of it is pruned, latest or not
        self.assertEqual(self.run_vs("gc")[0], 0, self.last_err)
        self.assertTrue(all((self.mirror / "objects" / o).exists() for o in objs))
        # used within VM_STORE_INPUTS_HOT: kept
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1"}):
            self.assertEqual(self.run_vs("ensure", "in.mageia10")[0], 0)
            rc, out, err = self.run_vs("gc")
            self.assertIn("VM_STORE_INPUTS_HOT", out)
            self.assertTrue(all((self.mirror / "objects" / o).exists() for o in objs))
            # on the keep-hot list: kept however cold
            self.age(self.mirror)
            self.hotfile.write_text("in.mage*\n")
            rc, out, err = self.run_vs("gc")
            self.assertIn("on keep-hot", out)
            self.assertTrue(all((self.mirror / "objects" / o).exists() for o in objs))
            self.hotfile.write_text("")
            # cold, whole on Bigfoot: pruned, latest though it is; its link and live dir go
            rc, out, err = self.run_vs("gc")
            self.assertEqual(rc, 0, out + err)
            self.assertIn(f"pruned in.mageia10@{vid}", out)
        self.assertFalse(any((self.mirror / "objects" / o).exists() for o in objs))
        self.assertTrue((self.mirror / "guests" / "in.mageia10" / "versions" / f"{vid}.pruned").exists())
        self.assertFalse(os.path.lexists(self.inputs / "mageia10"))
        self.assertFalse((self.mirror / "live" / "in.mageia10" / vid).exists())
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)
        self.assertEqual(self.run_vs("verify", "--where", "bigfoot")[0], 0, self.last_err)
        # Bigfoot's pool not readable: no fetch, and the message says so
        with mock.patch.dict(os.environ, {"FAKE_ZPOOL_HEALTH": "SUSPENDED"}):
            rc, _, err = self.run_vs("link", "--inputs", "in.mageia10")
        self.assertEqual(rc, 1, err)
        self.assertIn("only on Bigfoot and Bigfoot's pool is not readable", err)
        # ssh to Bigfoot failing: the same words (section 3.1)
        with mock.patch.object(vs, "bigfoot_gate", side_effect=vs.Unreachable("ssh: bigfoot: No route to host")):
            rc, _, err = self.run_vs("link", "--inputs", "in.mageia10")
        self.assertEqual(rc, 1, err)
        self.assertIn("only on Bigfoot and Bigfoot's pool is not readable (ssh: bigfoot: No route to host)", err)
        # fetched back: uncompressed, bandwidth-limited, sha-checked; the marker goes
        self.log.unlink(missing_ok=True)
        rc, out, err = self.run_vs("link", "--inputs", "in.mageia10")
        self.assertEqual((rc, out.split()), (0, ["in.mageia10", vid]), err)
        calls = [c for c in self.rsync_calls() if "objects/sha256-" in c["src"]]
        self.assertEqual(len(calls), len(set(objs)))
        for c in calls:
            self.assertTrue(c["src"].startswith(str(self.bf_root)), c["src"])
            self.assertNotIn("--compress", c["argv"])
            self.assertTrue(any(x.startswith("--bwlimit=") for x in c["argv"]))
        self.assertTrue(all((self.mirror / "objects" / o).exists() for o in objs))
        self.assertFalse((self.mirror / "guests" / "in.mageia10" / "versions" / f"{vid}.pruned").exists())
        self.assertEqual(sha(self.inputs / "mageia10" / "copy-of.iso"), sha(d / "copy-of.iso"))
        self.assertEqual(self.run_vs("verify")[0], 0, self.last_err)

    def test_a_pruned_version_published_again_is_stamped(self):
        self.bigfoot()
        d = self.folder()
        vid = self.publish(d)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        objs = vs.manifest_objects(self.manifest(self.mirror, "in.mageia10"))
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1"}):
            self.assertEqual(self.run_vs("gc")[0], 0, self.last_err)
            self.assertTrue((self.mirror / "guests" / "in.mageia10" / "versions" / f"{vid}.pruned").exists())
            self.assertEqual(self.publish(d), vid)
            self.assertIn("was pruned here; whole again", self.last_err)
            self.assertTrue(all(time.time() - os.stat(self.mirror / "used" / o).st_mtime < 60 for o in objs))
            rc, out, err = self.run_vs("gc")                    # hot now: the next prune keeps it
            self.assertEqual(rc, 0, out + err)
            self.assertIn("VM_STORE_INPUTS_HOT", out)
        self.assertTrue(all((self.mirror / "objects" / o).exists() for o in objs))

    def test_inputs_cap_prunes_the_coldest_hot_ones_never_held(self):
        self.bigfoot()
        vids = {}
        for i, n in enumerate(("a1", "a2", "a3")):
            vids[n] = self.publish(self.folder(n, {f"{n}.iso": (bytes([65 + i]) * 200000, 0o644)}))
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        for i, n in enumerate(("a1", "a2", "a3")):
            self.assertEqual(self.run_vs("ensure", f"in.{n}")[0], 0, self.last_err)
            for o in vs.manifest_objects(self.manifest(self.mirror, f"in.{n}")):
                t = time.time() - (3 - i) * 3600                # a1 the coldest, all within INPUTS_HOT
                os.utime(self.mirror / "used" / o, (t, t))
        self.assertEqual(self.run_vs("hold", "in.a1", "keep", "--hours", "2")[0], 0)
        one = vs.allocated(next((self.mirror / "objects").glob("sha256-*.file")))
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1", "VM_STORE_INPUTS_CAP": str(2 * one)}):
            rc, out, err = self.run_vs("gc")
        self.assertEqual(rc, 0, out + err)
        self.assertIn(f"pruned in.a2@{vids['a2']}", out)          # the coldest unheld one
        self.assertNotIn("in.a3@", " ".join(l for l in out.splitlines() if l.startswith("pruned")))
        self.assertIn("held by keep", out)
        self.assertTrue((self.mirror / "guests" / "in.a2" / "versions" / f"{vids['a2']}.pruned").exists())
        # a fetch-back that would pass the cap prunes others first; with only held ones left, NoRoom
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1", "VM_STORE_INPUTS_CAP": str(one)}):
            rc, out, err = self.run_vs("ensure", "in.a2")
        self.assertEqual(rc, 4, err)
        self.assertIn("inputs_cap", err)
        with mock.patch.dict(os.environ, {"VM_STORE_INPUTS_PRUNE": "1", "VM_STORE_INPUTS_CAP": str(2 * one)}):
            rc, out, err = self.run_vs("ensure", "in.a2")
        self.assertEqual(rc, 0, err)
        self.assertTrue((self.mirror / "guests" / "in.a3" / "versions" / f"{vids['a3']}.pruned").exists(), err)

    def test_verify_sha_on_bigfoot(self):
        self.bigfoot()
        d = self.folder()
        self.publish(d)
        self.assertEqual(self.run_vs("push", "--now")[0], 0, self.last_err)
        rc, out, err = self.run_vs("verify", "--where", "bigfoot", "--sha", "in.mageia10")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("sha256 on bigfoot", out)
        self.assertEqual(self.run_vs("verify", "--where", "bigfoot", "--sha")[0], 2)
        self.assertEqual(self.run_vs("verify", "--sha", "in.mageia10")[0], 2)
        o = self.manifest(self.mirror, "in.mageia10")["files"]["SHA256SUMS"]["object"]
        bo = self.bf_root / "objects" / o
        bo.chmod(0o644)
        bo.write_bytes(b"SUMS\n")                               # same size: only the sha finds it
        rc, out, err = self.run_vs("verify", "--where", "bigfoot", "in.mageia10")
        self.assertEqual(rc, 0, out + err)
        rc, out, err = self.run_vs("verify", "--where", "bigfoot", "--sha", "in.mageia10")
        self.assertEqual(rc, 1, out + err)
        self.assertIn(o, out)

    # --- holds, export, status --inputs, the other commands ---

    def test_hold_liveness(self):
        now = time.time()
        me = vs.here()
        self.assertTrue(vs.hold_alive({"expires": now + 60}))
        self.assertFalse(vs.hold_alive({"expires": now - 1}))
        self.assertTrue(vs.hold_alive({"pid": os.getpid(), "host": me, "pid_start": vs.pid_start(os.getpid()),
                                       "expires": now + 60}))
        p = subprocess.Popen(["true"])
        p.wait()
        self.assertFalse(vs.hold_alive({"pid": p.pid, "host": me, "expires": now + 3600}))
        self.assertTrue(vs.hold_alive({"pid": 1, "host": "elsewhere", "expires": now + 60}))   # unchecked: expiry
        self.assertFalse(vs.hold_alive({"pid": 1, "host": "elsewhere", "expires": now - 60}))
        if os.path.isdir("/proc/self"):                       # a reused pid: another start time
            self.assertFalse(vs.hold_alive({"pid": os.getpid(), "host": me, "pid_start": "1", "expires": now + 60}))
        self.assertEqual(self.run_vs("hold", "in.x@i0123456789abcdef", "bad token")[0], 2)
        self.assertEqual(self.run_vs("hold", "x@i0123456789abcdef", "t")[0], 2)
        rc, _, err = self.run_vs("hold", "in.x@i0123456789abcdef", "t", "--pid", str(p.pid))
        self.assertEqual(rc, 1, err)
        self.assertEqual(self.run_vs("hold", "in.x@i0123456789abcdef", "t", "--hours", "1")[0], 0)
        st = vs.Store(self.mirror, vs.Config(os.environ))
        self.assertEqual(vs.live_holds(st), {("in.x", "i0123456789abcdef"): ["t"]})
        self.assertEqual(self.run_vs("release", "t")[1].split(), ["in.x", "t"])
        self.assertEqual(vs.live_holds(st), {})
        self.assertEqual(self.run_vs("release", "t")[0], 0)                 # nothing left: fine

    def test_export(self):
        d = self.folder()
        vid = self.publish(d)
        out_dir = self.tmp / "exported" / "mageia10"
        rc, out, err = self.run_vs("export", f"in.mageia10@{vid}", str(out_dir))
        self.assertEqual((rc, out.strip()), (0, str(out_dir)), err)
        for rel in ("Mageia-10-x86_64.iso", "SHA256SUMS", "tools/run.sh", "copy-of.iso"):
            self.assertEqual(sha(out_dir / rel), sha(d / rel))
            self.assertEqual(stat_mode(out_dir / rel), stat_mode(d / rel))
        self.assertFalse((out_dir / ".vm-store.json").exists())
        self.assertEqual(os.listdir(self.mirror / "holds" / "in.mageia10"), [])   # its own hold went
        self.assertEqual(self.run_vs("export", "in.mageia10", str(out_dir))[0], 1)  # exists
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.assertEqual(self.run_vs("export", "g1", str(self.tmp / "g"))[0], 2)

    def test_status_inputs_lists_real_dirs_links_and_wt_media(self):
        d = self.folder()
        vid = self.publish(d)
        self.assertEqual(self.run_vs("link", "--inputs", "in.mageia10")[0], 0, self.last_err)
        self.folder("newos")
        shutil.copytree(self.src / "newos", self.inputs / "newos")
        (self.inputs / "gone").symlink_to(self.tmp / "nowhere")
        wt = self.tmp / "easyos-wt"
        (wt / "inputs").mkdir(parents=True)
        (wt / "inputs" / "easy.img").write_bytes(b"i" * 100)
        (wt / "vms" / "easy").mkdir(parents=True)
        (wt / "vms" / "easy" / "boot.img").write_bytes(b"guest")          # a guest folder: not media
        rc, out, err = self.run_vs("status", "--inputs", "--json")
        self.assertEqual(rc, 0, err)
        st = json.loads(out)
        h = st["hosts"][vs.here()]
        self.assertEqual(h["entries"]["mageia10"], {"kind": "link", "target": h["entries"]["mageia10"]["target"],
                                                    "exists": True, "version": vid, "entry": "in.mageia10"})
        self.assertEqual(h["entries"]["newos"]["kind"], "dir")
        self.assertEqual(h["entries"]["gone"]["kind"], "foreign")
        self.assertEqual(h["wt"][str(wt)]["media"], [["inputs/easy.img", 100]])
        self.assertTrue(st["inputs"]["in.mageia10"]["versions"][vid]["resident"])
        self.assertFalse(st["inputs_prune"])
        rc, out, err = self.run_vs("status", "--inputs")
        self.assertIn("unpublished inputs: newos/", out)
        self.assertIn(f"media in {wt}", out)
        self.assertIn("pruning off", out)
        self.assertEqual(self.run_vs("status", "--inputs", "--farm")[0], 2)
        rc, out, _ = self.run_vs("status")
        self.assertIn("inputs: 1 entries", out)

    def test_relink_and_status_farm_leave_inputs_out(self):
        self.guest("g1")
        self.run_vs("publish", "g1")
        self.publish(self.folder())
        fake = FakeFarm({"m@cage.local": all_ok})
        FakeFarm.vids = {"g1": self.latest(self.mirror, "g1")}
        with mock.patch.object(vs, "run_lines", fake), \
                mock.patch.dict(os.environ, {"VM_STORE_CACHE_HOSTS": "cage=m@cage.local"}):
            rc, out, err = self.run_vs("relink-caches")
            self.assertEqual((rc, out.splitlines()), (0, ["cage: 1 linked"]), err)
            self.assertIn("skipping in.mageia10: rebuild inputs, not a guest (never linked)", err)
            rc, out, err = self.run_vs("relink-caches", "in.mageia10")
            self.assertEqual(rc, 1, err)
            self.assertIn("in.mageia10: rebuild inputs, not a guest", err)
        st = vs.Store(self.mirror, vs.Config(os.environ))
        with mock.patch.object(vs, "remote_py", lambda *a, **k: {"vms": "", "entries": {}}):
            f = vs.farm(vs.Config(os.environ), st, [])
        self.assertNotIn("in.mageia10", f["latest"])


if __name__ == "__main__":
    unittest.main()
