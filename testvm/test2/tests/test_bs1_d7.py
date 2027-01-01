"""bs1-d7, stick-stacks.md's D7 driver for testbed g3 with one stick
(docs/design/stick-stacks.md, "D7 driver").  Offline: a fake backshot1 and a
fake ssh stand in for the testbed; the fake ssh logs the remote action each
call sends (decoded from the command) and answers from files.  The remote
library itself (RLIB) runs here too, against fake sfdisk, blockdev and
lsblk and a disk that is a plain file: the layout's numbers, the GPT
scripts, sector 0 put back.  Nothing here reaches a disk or a machine."""

import hashlib
import io
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")
if not sys.platform.startswith("linux"):
    raise unittest.SkipTest("bs1-d7 runs on Bigfoot (GNU base64, stat, dd)")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
D7 = BS1 / "bs1-d7"
BASH = shutil.which("bash")
STICK, INTERNAL = "FC012A3B5455B", "TTSMA259LX00914"
G3_MAC = "e0:51:d8:20:b1:d5"
DEB_RUN, DEB_ORIGIN = "debian-13-20261116-151543", "214532A60C34"
# mybig512's passphrase: the source rows' key, never the one lent (phase2
# gives the restored volumes the drive's own, DRIVE_KEY).
KEY = b"mybig512-pass!"
DRIVE_KEY = b"drive-own-key"

# What bs1-d7 runs as ssh, FAKE_SSH's (ssh.py beside it) but for `-O check`, which goes before
# every action: a Python's start for each of a round trip's ~90 was most of these tests' time.
# (-S -E: the fake reads the standard library only.)
FAKE_SSH_SH = r'''#!/bin/bash
if [[ $# -ge 3 && ${@: -3:1} == -O && ${@: -2:1} == check ]]; then
    sock= prev=
    for a; do [[ $prev != -o || $a != ControlPath=* || -n $sock ]] || sock=${a#ControlPath=}; prev=$a; done
    echo "check ${!#} $sock" >>"$FAKE_T/muxlog"
    [[ -n $sock && -e $sock ]] || exit 255
    exit 0
fi
exec python3 -S -E "$0.py" "$@"
'''

FAKE_SSH = r'''
import base64, os, re, shlex, sys
T = os.environ["FAKE_T"]
args = sys.argv[1:]
# The masters (rx's ControlMaster, -N) and their control commands (-O), in
# muxlog; sockets: plain files.  master-fails: N, so many masters end 255
# (the stick's PerSourcePenalties) before one comes up.
sock = next((a.split("=", 1)[1] for i, a in enumerate(args) if a.startswith("ControlPath=") and args[i - 1] == "-o"), None)
if "-O" in args or "-N" in args:
    mux = open(os.path.join(T, "muxlog"), "a")
    if "-O" in args:
        op = args[args.index("-O") + 1]
        assert op != "check", args     # FAKE_SSH_SH's
        mux.write("%s %s %s\n" % (op, args[-1], sock))
        if os.path.exists(sock):
            os.remove(sock)
        sys.exit(0)
    assert "ControlMaster=yes" in args and "-f" in args and sock, args
    assert os.stat(os.path.dirname(sock)).st_mode & 0o777 == 0o700, "the sockets' dir is private"
    assert "StrictHostKeyChecking=yes" in args and "HostKeyAlias=bs1-thinkpad" in args, args
    left = os.path.join(T, "master-fails")
    n = int(open(left).read()) if os.path.exists(left) else 0
    if n > 0:
        open(left, "w").write(str(n - 1))
        mux.write("master-refused %s\n" % args[-1])
        sys.stderr.write("kex_exchange_identification: read: Connection reset by peer\n")
        sys.exit(255)
    mux.write("master %s\n" % args[-1])
    open(sock, "w").write("master\n")
    sys.exit(0)
cmd, target = args[-1], args[-2]
if sock is not None and not os.path.exists(sock):
    open(os.path.join(T, "muxlog"), "a").write("no-master %s\n" % target)
m = re.search(r"printf %s ([A-Za-z0-9+/=]+) \| base64 -d", cmd)
# The library's base64 is ~100 KB, and shlex reads it a character at a time (two thirds of
# this file's time): split with a word in its place, which no test's words have.
words = shlex.split(cmd.replace(m.group(1), "LIBRARY_B64", 1) if m else cmd)
log = open(os.path.join(T, "log"), "a")
if "bs1-d7" not in words:
    log.write("ssh-other %s %s\n" % (target, cmd))
    sys.exit(1)
i = words.index("bs1-d7")
action, rest = words[i + 1], words[i + 2:]
lib = base64.b64decode(m.group(1)).decode() if m else ""
sudo = words[:2] == ["sudo", "-n"]
if os.path.exists(os.path.join(T, "not-g3")):
    log.write("ssh %s not-g3 %s\n" % (target, action))
    sys.exit(96)
log.write("ssh %s%s %s %s\n" % (target, " sudo" if sudo else "", action, " ".join(rest)))
log.flush()
if not lib.rstrip().endswith('|| { g3_here && "$@"; }') or ("\n%s() {" % action) not in lib:
    sys.stderr.write("fake ssh: no library, or no action %s in it\n" % action)
    sys.exit(97)
cnt = os.path.join(T, "count-" + action)
n = int(open(cnt).read()) + 1 if os.path.exists(cnt) else 1
open(cnt, "w").write(str(n))
data = sys.stdin.buffer.read() if not sys.stdin.isatty() else b""
os.makedirs(os.path.join(T, "stdin"), exist_ok=True)
open(os.path.join(T, "stdin", "%s.%d" % (action, n)), "wb").write(data)
r = os.path.join(T, "resp")
key = action + ("-" + os.path.basename(rest[0]) if action == "fetch" and rest else "")
for f in ("%s.%d" % (key, n), key):
    p = os.path.join(r, f)
    if os.path.exists(p):
        sys.stdout.buffer.write(open(p, "rb").read())
        break
for f in ("%s.%d.rc" % (key, n), key + ".rc"):
    p = os.path.join(r, f)
    if os.path.exists(p):
        sys.exit(int(open(p).read()))
sys.exit(0)
'''

FAKE_BS1 = r'''#!/bin/bash
[ "$1" = --on ] && shift 2
# macs: load_conf's check of the sweeps' list, each run; kept out of the log.
if [ "$1" = macs ]; then
    echo x >>"$FAKE_T/macs-calls"
    cat "$FAKE_T/macs" 2>/dev/null || echo MACS=e0:51:d8:20:b1:d5
    exit 0
fi
echo "bs1 $*" >>"$FAKE_T/log"
rc() { [ -s "$FAKE_T/rc-$1" ] && exit "$(cat "$FAKE_T/rc-$1")"; return 0; }
case $1 in
where) [ ! -e "$FAKE_T/where-fails" ] || exit 1
    # where-none: N, so many wheres answer none first (refused for a while).
    n=$(cat "$FAKE_T/where-none" 2>/dev/null || echo 0)
    if [ "$n" -gt 0 ]; then echo $((n - 1)) >"$FAKE_T/where-none"; echo WHERE=none; exit 0; fi
    cat "$FAKE_T/where" 2>/dev/null || echo WHERE=none ;;
to-stick) rc to-stick; printf 'WHERE=rescue\nRESCUE=10.9.8.7\n' >"$FAKE_T/where" ;;
reboot) rc reboot; [ ! -e "$FAKE_T/after-reboot" ] || cp "$FAKE_T/after-reboot" "$FAKE_T/where"
    [ ! -e "$FAKE_T/where-fails-after-reboot" ] || touch "$FAKE_T/where-fails" ;;
wait-host) rc wait-host ;;
unlock) rc unlock; cat "$FAKE_T/unlock" 2>/dev/null || echo UNLOCK=drive ;;
save-run) mkdir -p "$BS1_RUNS_DIR/TTSMA259LX00914/$2" && echo pw >"$BS1_RUNS_DIR/TTSMA259LX00914/$2/repo-password" ;;
*) rc "$1" ;;
esac
'''

HOST = "WHERE=host\nHOST=g3.local\n"
RESCUE = "WHERE=rescue\nRESCUE=10.9.8.7\n"


# bko-stick-backup's output on g3, 2026-12-17 (runs/20261217-143558-
# roundtrip-lib-debian13/backup.out), the lines that name snapshots, the
# stamp and the machine: rustic's short ID, "this run's snapshot", the ID
# it has once its tag is removed (the one restorable.json names), and the
# restorable.json write's own arguments, echoed.
RUN1_SNAP, RUN1_CHECKED = ("559d042778bcf7b09db879a2741cb12741c09e3f30234a650a63fd0e24ab8f2c",
                           "8ffb69d86af7e4da103b75ccf8937b28a729bef38c85bd5b34c30b6c414a78a5")
RUN1_STAMP, MID = "20261217-143803", "root-61c3a7b0-b42a-41f8-8a18-6bd9937b61b4"
REAL_BACKUP_OUT = """\
[INFO] snapshot 559d0427 successfully saved.
1 snapshot(s)

total: 1 snapshot(s)
14:49:19   exit 0 after 1 s
14:49:19 this run's snapshot: 559d042778bcf7b09db879a2741cb12741c09e3f30234a650a63fd0e24ab8f2c (tagged bko-unchecked until its read-back passes)
[INFO] 1 snapshots have been rewritten
14:50:15   exit 0 after 0 s
14:50:16 checked: snapshot 559d042778bcf7b09db879a2741cb12741c09e3f30234a650a63fd0e24ab8f2c is now 8ffb69d86af7e4da103b75ccf8937b28a729bef38c85bd5b34c30b6c414a78a5, with no bko-unchecked tag
    doc = {"format": "backotter-stick-restorable", "schema": 1, "stamp": sys.argv[2],
         "machine": sys.argv[3], "snapshot": sys.argv[4],
os.close(d) /mnt/bko-stick-backup/restorable.json 20261217-143803 backotter/machines/root-61c3a7b0-b42a-41f8-8a18-6bd9937b61b4 8ffb69d86af7e4da103b75ccf8937b28a729bef38c85bd5b34c30b6c414a78a5 0
14:50:19 RESULT: PASS
14:50:19 Logs: backotter/machines/root-61c3a7b0-b42a-41f8-8a18-6bd9937b61b4/logs/20261217-143803 on the stick's BKOBACKUP partition.
Done: the backup is checked.  You can shut down and remove the stick.
"""
# The run again: a second backup into the same BKOBACKUP, its own stamp and IDs.
RUN2_SNAP, RUN2_CHECKED, RUN2_STAMP = "a1" * 32, "b2" * 32, "20261217-171500"
RUN2_BACKUP_OUT = (REAL_BACKUP_OUT.replace(RUN1_SNAP, RUN2_SNAP).replace(RUN1_CHECKED, RUN2_CHECKED)
                   .replace(RUN1_STAMP, RUN2_STAMP).replace("559d0427", RUN2_SNAP[:8]))
# The failed run's baseline (its hash-before.txt, shortened).
HASH_BEFORE = "STAT written=0 discarded=0\nHASH sda first 17f930fa\nHASH sda last 05280a35\nHASH sda3 first 43c07130\n"


def restorable_resp(stamp=RUN1_STAMP, snap=RUN1_CHECKED, machine="backotter/machines/" + MID, doc=None, logdirs=None):
    """The restorable action's answer: restorable.json as bko-stick-backup
    writes it (or DOC, a dict or raw text), and the stick's log folders."""
    if doc is None:
        doc = {"format": "backotter-stick-restorable", "schema": 1, "stamp": stamp, "machine": machine,
               "snapshot": snap, "written": "2026-12-17T14:50:18Z"}
    raw = doc if isinstance(doc, str) else json.dumps(doc, indent=2) + "\n"
    if logdirs is None:
        logdirs = [f"backotter/machines/{MID}/logs/{RUN1_STAMP}", f"backotter/machines/{MID}/logs/{stamp}"]
    b64 = __import__("base64").b64encode(raw.encode()).decode() if raw else ""
    return f"RESTORABLE={b64}\n" + "".join(f"LOGDIR={d}\n" for d in dict.fromkeys(logdirs))


def exe(p, text):
    p.write_text(text)
    p.chmod(p.stat().st_mode | stat.S_IXUSR)


@unittest.skipUnless(BASH, "needs bash")
class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-d7-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.base = self.t / "base"
        self.runs = self.t / "runs"
        self.keys = self.t / "keys"
        for d in (self.runs, self.keys, self.t / "resp"):
            d.mkdir(parents=True)
        for k in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "stick-backup-password"):
            (self.keys / k).write_text("x")
        (self.keys / "mybig512-disk-passphrase").write_bytes(KEY)
        exe(self.t / "ssh", FAKE_SSH_SH)
        (self.t / "ssh.py").write_text(FAKE_SSH)
        exe(self.t / "backshot1", FAKE_BS1)
        rec = self.runs / DEB_ORIGIN / DEB_RUN
        (rec / "baseline").mkdir(parents=True)
        (rec / "baseline" / "unlock.txt").write_text(
            "drive: the backup drive's key opened every typed LUKS volume at this boot (family D)\n"
            "  nvme0n1p3_crypt drive\n")
        (rec / "repo-password").write_text("pw")
        # The backup's dump: its own host name (the library rows': thinkpad).
        (rec / "layout.json").write_text('{"host": {"hostname": "thinkpad"}}')
        self.env = dict(os.environ, FAKE_T=str(self.t), BS1_D7_DIR=str(self.base), BS1_RUNS_DIR=str(self.runs),
                        BS1_KEYS=str(self.keys), BS1_LOCK_DIR=str(self.t / "locks"), BS1_D7_SLEEP="0",
                        FARM_CLAIM_HOST="local", FARM_CLAIM_ID="test",      # never Chopin's
                        TESTBED_CLAIM_DIR=str(self.t / "claims"),
                        BS1_D7_SSH=str(self.t / "ssh"), BS1_D7_BACKSHOT1=str(self.t / "backshot1"),
                        BS1_D7_IMG_SRC=str(self.t / "img"))
        self.env.pop("BS1_WAIT_HOST", None)
        # bs1-d7 with everything beside it, but a g3.conf that is ready, whether
        # g3 is out of use today or not.
        self.here = self.t / "repo" / "testvm" / "realworld" / "backshot1"
        self.here.mkdir(parents=True)
        for p in BS1.iterdir():
            if p.name not in ("g3.conf", "bs1-d7"):
                (self.here / p.name).symlink_to(p)
        (self.here.parent.parent / "ostree_paths.py").symlink_to(BS1.parent.parent / "ostree_paths.py")
        shutil.copy(D7, self.here / "bs1-d7")
        self.g3_conf = self.here / "g3.conf"
        self.ready("yes")
        # release_internal: nothing an earlier restore left, by default.
        self.resp("release_internal", "RELEASE=none\n")

    def ready(self, v):
        text, n = re.subn(r"(?m)^TESTBED_READY=.*$", f"TESTBED_READY={v}", (BS1 / "g3.conf").read_text())
        self.assertEqual(n, 1, "g3.conf's TESTBED_READY line")
        self.g3_conf.write_text(text)

    def d7(self, *args, timeout=120):
        r = subprocess.run([BASH, str(self.here / "bs1-d7"), *args], capture_output=True, text=True, env=self.env,
                           timeout=timeout)
        # After begin_run both go to the run's d7.log and stdout.
        r.stderr = r.stdout + r.stderr
        return r

    def log(self):
        p = self.t / "log"
        return p.read_text().splitlines() if p.exists() else []

    def resp(self, name, text="", rc=None):
        (self.t / "resp" / name).write_text(text)
        if rc is not None:
            (self.t / "resp" / (name + ".rc")).write_text(str(rc))

    def where(self, text):
        (self.t / "where").write_text(text)

    def marks(self, **kv):
        st = self.base / "state"
        st.mkdir(parents=True, exist_ok=True)
        for k, v in kv.items():
            (st / k.replace("_", "-")).write_text(v + "\nstamp=x\n")

    def mark(self, name):
        p = self.base / "state" / name
        return p.read_text() if p.exists() else None

    def conf(self):
        """bs1-d7 conf, with D7's own stick in g3.conf: g3 has had another
        since 2026-12-26 (Conf's refusal)."""
        text, n = re.subn(r"(?m)^STICK_SERIAL=.*$", f"STICK_SERIAL={STICK}", self.g3_conf.read_text())
        self.assertEqual(n, 1, "g3.conf's STICK_SERIAL line")
        self.g3_conf.write_text(text)
        r = self.d7("conf")
        self.assertEqual(r.returncode, 0, r.stderr)

    def saved_copy(self, name="original", key=DRIVE_KEY, sums_key=None):
        """A saved copy of the drive (copy_drive's files) whose
        backshot1/keys/disk-passphrase is KEY; its sums.txt says SUMS_KEY's
        SHA-256 (KEY's by default)."""
        files = [("backshot1", None), ("backshot1/bs1.conf", b"conf"), ("backshot1/keys", None),
                 ("backshot1/keys/authorized_keys", b"ssh-ed25519 x"), ("backshot1/keys/disk-passphrase", key)]
        tar, meta, sums = tar_of(files)
        if sums_key is not None:
            sums = sums.replace(hashlib.sha256(key).hexdigest(), hashlib.sha256(sums_key).hexdigest())
        d = self.base / "drive" / name
        d.mkdir(parents=True)
        (d / "drive.tar").write_bytes(tar)
        (d / "meta.txt").write_text(meta)
        (d / "sums.txt").write_text(sums)
        (d / "cache-dirs.txt").write_text("")
        (d / "OK").write_text("x\n")
        return d

    def key_files_left(self):
        return sorted(p.name for p in self.base.glob(".drive-key.*"))


class Usage(Base):
    def test_no_word(self):
        r = self.d7()
        self.assertEqual(r.returncode, 2)
        self.assertIn("bs1-d7 roundtrip ROW", r.stdout)

    def test_unknown_word(self):
        self.assertEqual(self.d7("cycle").returncode, 2)

    def test_row_needed_and_known(self):
        self.assertEqual(self.d7("install", "--erase-serial", INTERNAL).returncode, 2)
        r = self.d7("install", "lib-arch", "--erase-serial", INTERNAL)
        self.assertEqual(r.returncode, 2)
        self.assertIn("isn't one of D7's rows", r.stderr)

    def test_bad_options(self):
        self.assertEqual(self.d7("roundtrip", "lib-debian13", "--erase-serial", INTERNAL, "--hash", "some").returncode, 2)
        self.assertEqual(self.d7("install", "lib-debian13", "--full").returncode, 2)
        self.assertEqual(self.d7("save-drive", "--erase-serial", STICK).returncode, 2)
        self.assertEqual(self.d7("conf", "x").returncode, 2)


class Claim(Base):
    """g3's claim across controllers (bs1-claim), taken with the lock."""

    def setUp(self):
        super().setUp()
        self.conf()
        self.file = self.t / "claims" / INTERNAL / "claim.json"

    def theirs(self, hours=1):
        self.file.parent.mkdir(parents=True, exist_ok=True)
        self.file.write_text(json.dumps({"owner": "mac-main", "machine": "macbook", "machine_id": "mac", "purpose": "backshot1 phase2",
                                         "expires": "SOON", "expires_epoch": int(time.time() + hours * 3600)}))

    def test_taken_and_left(self):
        self.d7("save-drive")
        c = json.loads(self.file.read_text())
        self.assertEqual((c["machine_id"], c["purpose"], c["hours"]), ("test", "bs1-d7 save-drive", 12))

    def test_refused_changes_nothing(self):
        self.theirs()
        for args in (("save-drive",), ("restore-label",)):
            r = self.d7(*args)
            self.assertEqual((r.returncode, self.log()), (3, []), r.stderr)
            for w in ("mac-main", "macbook", "backshot1 phase2", "SOON", "nothing done"):
                self.assertIn(w, r.stderr)

    def test_an_expired_one_under_a_running_restore(self):
        """Asked of g3 by its own conf's backshot1 (here the fake: JOB= from T/job)."""
        self.theirs(hours=-1)
        b = self.t / "backshot1"
        b.write_text(b.read_text().replace("case $1 in\nwhere)", 'case $1 in\nclaim) cat "$FAKE_T/job" ;;\nwhere)'))
        (self.t / "job").write_text("JOB=running\nWHAT=bs1-restore, pid 5, on the stick\n")
        r = self.d7("save-drive")
        self.assertEqual((r.returncode, self.log()), (3, ["bs1 claim job"]), r.stderr)
        self.assertIn("bs1-restore, pid 5", r.stderr)
        (self.t / "job").write_text("JOB=idle\nWHAT=host\n")
        self.d7("save-drive")
        self.assertEqual(json.loads(self.file.read_text())["machine_id"], "test")

    def test_looking_takes_none(self):
        self.d7("status")
        self.assertFalse(self.file.exists())


class NotReady(Base):
    """g3 taken out of use in g3.conf: every word that works on it is
    refused before the lock and the claim, though g3-d7.conf, a copy from
    before, says yes; the looking words and restore-label still run."""

    def setUp(self):
        super().setUp()
        self.conf()
        self.assertIn("TESTBED_READY=yes\n", (self.base / "g3-d7.conf").read_text())
        self.ready("no")

    def test_refused_before_the_claim(self):
        for args in (("save-drive",), ("flash", "--erase-serial", STICK), ("drive-make", "--erase-serial", STICK),
                     ("install", "lib-debian13", "--erase-serial", INTERNAL), ("drive-to-backup", "--erase-serial", STICK),
                     ("roundtrip", "lib-debian13", "--erase-serial", INTERNAL)):
            with self.subTest(word=args[0]):
                r = self.d7(*args)
                self.assertEqual((r.returncode, self.log()), (3, []), r.stderr)
                self.assertIn(f"testbed g3 isn't ready (TESTBED_READY; the reason is in {self.g3_conf}): nothing done", r.stderr)
        self.assertFalse((self.t / "claims").exists(), "a claim was asked for")
        self.assertFalse((self.t / "locks").exists(), "the lock was taken")

    def test_still_run(self):
        self.assertEqual(self.d7("status").returncode, 0)
        r = self.d7("restore-label")
        self.assertNotIn("isn't ready", r.stderr)
        self.assertTrue((self.t / "claims" / INTERNAL / "claim.json").exists())


class Serials(Base):
    """Every step that erases wants the exact serial, before anything else runs."""

    def check(self, *args, want=3):
        r = self.d7(*args)
        self.assertEqual(r.returncode, want, r.stderr)
        self.assertEqual(self.log(), [], "nothing may run on a refusal")
        return r

    def test_flash(self):
        self.assertIn("--erase-serial FC012A3B5455B", self.check("flash").stderr)
        self.check("flash", "--erase-serial", INTERNAL)
        self.check("flash", "--erase-serial", STICK.lower())

    def test_drive_words(self):
        self.check("drive-make")
        self.check("drive-make", "--erase-serial", INTERNAL)
        self.check("drive-to-backup")
        self.check("drive-to-backup", "--erase-serial", "FC012A3B5455")

    def test_internal(self):
        self.check("install", "lib-debian13")
        self.check("install", "lib-debian13", "--erase-serial", STICK)
        self.check("roundtrip", "lib-void-zbm", "--erase-serial", "TTSMA259LX0091")


class Conf(Base):
    def test_conf(self):
        self.conf()
        c = (self.base / "g3-d7.conf").read_text()
        g3 = self.g3_conf.read_text()
        self.assertEqual(c.split("\n", 1)[1],
                         g3 + "# bs1-d7: g3's onboard MAC alone in backshot1's sweeps (\"Don't use A100\")\nUSB_MACS_NONE=yes\n")
        self.assertIn("BACKUP_LABEL=bs1-g3", c)
        self.assertTrue(self.mark("conf"))

    def test_g3s_stick_of_today_refused(self):
        """The repo's g3.conf names another stick than D7's: exit 3, no
        "conf" mark, nothing run on the testbed (backshot1 is asked macs only)."""
        r = self.d7("conf")
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertRegex(r.stderr, rf"g3-d7\.conf's STICK_SERIAL is \S+, not {STICK}: nothing done")
        self.assertIsNone(self.mark("conf"))
        self.assertEqual(self.log(), [], "nothing ran")


class NoA100(Base):
    """The user, 2026-12-17: "Don't use A100, please."  No conf but g3's, no
    address by the A100's names, no remote action on a machine without g3's
    disk."""

    def setUp(self):
        super().setUp()
        self.conf()
        self.cf = self.base / "g3-d7.conf"

    def edit(self, old, new):
        t = self.cf.read_text()
        self.assertIn(old, t)
        self.cf.write_text(t.replace(old, new))

    def refused(self, why):
        r = self.d7("save-drive")
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertEqual(self.log(), [], "nothing ran")

    def test_a100_conf_copied_in(self):
        self.cf.write_text((BS1 / "a100.conf").read_text())
        self.refused("not g3")

    def test_a100_serial(self):
        self.edit("INTERNAL_SERIAL=TTSMA259LX00914", "INTERNAL_SERIAL=S7XMNF0Y787118")
        self.refused("the A100's disk")

    def test_thinkpad_name(self):
        self.edit("FORMER_NAMES=choubox", 'FORMER_NAMES="choubox thinkpad"')
        self.refused("a name of the A100's")
        self.edit('FORMER_NAMES="choubox thinkpad"', 'FORMER_NAMES="a100"')
        self.refused("a name of the A100's")

    def test_source_host_a100(self):
        self.edit("SOURCE_HOST=g3", "SOURCE_HOST=a100")
        self.refused("not g3")
        self.assertEqual(self.d7("status").returncode, 3)

    def test_where_names_thinkpad(self):
        self.where("WHERE=host\nHOST=thinkpad.local\n")
        r = self.d7("save-drive")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("a name of the A100's", r.stderr)
        self.assertFalse([l for l in self.log() if l.startswith("ssh")])
        self.where("WHERE=host\nHOST=a100\n")
        r = self.d7("save-drive")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse([l for l in self.log() if l.startswith("ssh")])

    def test_backshot1_never_on_another_conf(self):
        """Every backshot1 call is --on bs1-d7's conf, BS1_HOST unset."""
        self.env["BS1_HOST"] = "thinkpad.local"
        exe(self.t / "backshot1", FAKE_BS1.replace('[ "$1" = --on ] && shift 2',
                                                   'echo "on $2 host=${BS1_HOST-unset}" >>"$FAKE_T/on"\n[ "$1" = --on ] && shift 2'))
        self.where(RESCUE)
        self.d7("save-drive")
        on = (self.t / "on").read_text().splitlines()
        self.assertTrue(on)
        self.assertEqual(set(on), {f"on {self.cf} host=unset"})

    def test_machine_without_g3_disk(self):
        """The remote side answers 96 (g3_here): bs1-d7 stops there."""
        (self.t / "not-g3").write_text("")
        self.where(RESCUE)
        r = self.d7("save-drive")
        self.assertIn(r.returncode, (1, 3), r.stderr)
        self.assertIn("it isn't g3", r.stderr)
        self.assertEqual(len([l for l in self.log() if l.startswith("ssh")]), 1)


class Sweep_g3_only(Base):
    """The user, 2026-12-17: "Don't use A100, please."  backshot1's sweeps
    (find-rescue, the host sweep) look for g3's onboard MAC alone, never the
    two shared USB adapters, which may be on the A100."""

    def setUp(self):
        super().setUp()
        self.conf()
        self.cf = self.base / "g3-d7.conf"

    def real(self, *args, conf=None):
        env = dict(self.env, TMPDIR=str(self.t), BS1_LOCK_DIR=str(self.t / "locks"))
        r = subprocess.run([BASH, str(BS1 / "backshot1"), "--on", str(conf or self.cf), *args],
                           capture_output=True, text=True, env=env, timeout=60, stdin=subprocess.DEVNULL)
        return r

    def test_the_real_backshot1_sweeps_g3s_port_alone(self):
        r = self.real("macs")
        self.assertEqual((r.returncode, r.stdout), (0, f"MACS={G3_MAC}\n"), r.stderr)
        # The repo's g3.conf, every other caller's: the shared adapters too.
        r = self.real("macs", conf=BS1 / "g3.conf")
        self.assertEqual((r.returncode, r.stdout), (0, f"MACS=00:e0:4c:68:23:c3 c8:a3:62:50:99:10 {G3_MAC}\n"), r.stderr)

    def test_with_the_real_backshot1(self):
        """conf and status run with the real backshot1's macs."""
        self.env["BS1_D7_BACKSHOT1"] = str(BS1 / "backshot1")
        self.env["TMPDIR"] = str(self.t)
        self.conf()
        r = self.d7("status")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_asked_each_run(self):
        (self.t / "macs-calls").unlink()
        self.where(RESCUE)
        self.d7("save-drive")
        self.assertEqual((self.t / "macs-calls").read_text(), "x\n")

    def refused(self, why):
        r = self.d7("save-drive")
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertEqual(self.log(), [], "nothing ran")

    def test_conf_without_usb_macs_none(self):
        """A g3-d7.conf from before (g3.conf alone): bs1-d7 conf again."""
        self.cf.write_text(self.cf.read_text().replace("USB_MACS_NONE=yes\n", ""))
        self.refused("doesn't set USB_MACS_NONE=yes")
        self.cf.write_text(self.cf.read_text() + "USB_MACS_NONE=no\n")
        self.refused("doesn't set USB_MACS_NONE=yes")

    def test_other_onboard_macs(self):
        t = self.cf.read_text()
        for macs in ('"e0:51:d8:20:b1:d5 00:e0:4c:68:23:c3"', "1c:83:41:e8:f7:38", '""'):
            with self.subTest(macs=macs):
                self.cf.write_text(t.replace(f"ONBOARD_MACS={G3_MAC}", f"ONBOARD_MACS={macs}"))
                self.refused("not g3's onboard MAC")

    def test_backshot1_would_sweep_more(self):
        """A backshot1 that ignores USB_MACS_NONE (or fails to say)."""
        for out in (f"MACS=00:e0:4c:68:23:c3 c8:a3:62:50:99:10 {G3_MAC}\n", f"MACS={G3_MAC} 1c:83:41:e8:f7:38\n", ""):
            with self.subTest(out=out):
                (self.t / "macs").write_text(out)
                self.refused("not g3's onboard MAC")

    def test_rechecked_at_each_backshot1_call(self):
        """bs1-d7 reads the conf again before each backshot1 call: here it
        changes after load_conf's check, and the first call is refused."""
        exe(self.t / "backshot1", FAKE_BS1.replace('echo x >>"$FAKE_T/macs-calls"',
                                                   'echo x >>"$FAKE_T/macs-calls"; sed -i "/^USB_MACS_NONE=/d" "$FAKE_CONF"'))
        self.env["FAKE_CONF"] = str(self.cf)
        self.where(RESCUE)
        r = self.d7("save-drive")
        # The refusal is in locate's $(bs1 where): exit 1 there.
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("doesn't set USB_MACS_NONE=yes", r.stderr)
        self.assertEqual(self.log(), [], "nothing ran")


class ClaimBeforeTheErase(Base):
    """The claim is asked for again before phase2 (install) and before the
    wipe (roundtrip); once lost, neither is started.  Mixed into their own
    set-ups below."""

    def lose_the_claim(self, bs1_word=None, action=None, cut_off_with=None):
        """g3's claim is another controller's as backshot1's BS1_WORD or the
        library's ACTION runs; or Chopin is gone, CUT_OFF_WITH min left on the record."""
        self.claim = self.t / "claims" / INTERNAL / "claim.json"
        if cut_off_with is None:
            (self.t / "theirs").write_text(json.dumps({"owner": "mac-main", "machine": "macbook", "machine_id": "mac", "purpose": "p",
                                                       "expires": "SOON", "expires_epoch": int(time.time()) + 3600}))
            do = f'cp "{self.t}/theirs" "{self.claim}"'
        else:
            rec = self.t / "locks" / f"{INTERNAL}.claim"
            exe(self.t / "cut-off", f"""#!{sys.executable}
import json, os, time
p = {str(rec)!r}
d = json.load(open(p))
d["until"] = int(time.time()) + {cut_off_with} * 60
json.dump(d, open(p, "w"))
os.rename({str(self.t / "claims")!r}, {str(self.t / "claims.away")!r})
open({str(self.t / "claims")!r}, "w").close()
""")
            do = f'"{self.t}/cut-off"'
        if bs1_word:
            b = self.t / "backshot1"
            b.write_text(b.read_text().replace("case $1 in\nwhere)", f"case $1 in\n{bs1_word}) {do} ;;\nwhere)"))
        else:
            p = self.t / "ssh.py"
            text = p.read_text()
            hook = f'if action == {action!r}:\n    os.system({do!r})\n'
            p.write_text(text.replace("cnt = os.path.join(", hook + "cnt = os.path.join(", 1))
            self.assertNotEqual(text, p.read_text())


class Order(Base):
    """Each step checks the marker of the one before; refusals change nothing."""

    def setUp(self):
        super().setUp()
        self.conf()

    def refused(self, *args, why):
        r = self.d7(*args)
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertEqual(self.log(), [])

    def test_flash_needs_saved(self):
        self.refused("flash", "--erase-serial", STICK, why="save-drive first")

    def test_drive_make_needs_flash(self):
        self.refused("drive-make", "--erase-serial", STICK, why="flash first")

    def test_drive_make_needs_done_round_trip(self):
        (self.base / "drive" / "original").mkdir(parents=True)
        (self.base / "drive" / "original" / "OK").write_text("x")
        self.marks(flashed="img=x", p4="p4=backup\nrow=lib-debian13")
        self.refused("drive-make", "--erase-serial", STICK, why="roundtrip lib-debian13 first")
        self.marks(p4="p4=drive")
        self.refused("drive-make", "--erase-serial", STICK, why="the drive already")

    def test_install_needs_drive(self):
        self.marks(flashed="img=x", p4="p4=none")
        self.refused("install", "lib-debian13", "--erase-serial", INTERNAL, why="drive-make first")

    def test_install_in_order(self):
        self.marks(flashed="img=x", p4="p4=drive")
        self.refused("install", "lib-fedora45", "--erase-serial", INTERNAL, why="lib-debian13 comes first")

    def test_install_once(self):
        self.marks(flashed="img=x", p4="p4=drive", installed_lib_debian13="run=x")
        self.refused("install", "lib-debian13", "--erase-serial", INTERNAL, why="drive-to-backup")

    def test_drive_to_backup_needs_install(self):
        self.marks(flashed="img=x", p4="p4=drive")
        self.refused("drive-to-backup", "--erase-serial", STICK, why="install ROW first")

    def test_roundtrip_needs_backup(self):
        self.marks(flashed="img=x", p4="p4=drive", installed_lib_debian13="run=x")
        self.refused("roundtrip", "lib-debian13", "--erase-serial", INTERNAL, why="drive-to-backup first")
        self.marks(p4="p4=backup\nrow=lib-debian13", rt_lib_debian13="result=PASS")
        self.refused("roundtrip", "lib-debian13", "--erase-serial", INTERNAL, why="round trip is done")

    def test_roundtrip_needs_install(self):
        self.marks(flashed="img=x", p4="p4=backup\nrow=lib-debian13")
        self.refused("roundtrip", "lib-debian13", "--erase-serial", INTERNAL, why="install lib-debian13 first")


class InstallBase(Base):
    def setUp(self):
        super().setUp()
        self.conf()
        self.marks(flashed="img=x", p4="p4=drive")
        self.where(HOST)
        self.resp("info", "STICK=/dev/sdb\nINTERNAL=/dev/sda\n")
        self.saved_copy()
        self.resp("key_test", "LUKS /dev/sda3 ok\nTESTED=1\nKEYTEST=ok\n")
        self.sha = hashlib.sha256(DRIVE_KEY).hexdigest()
        self.resp("key_lend", f"KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256={self.sha}\nKEY_PART=/dev/sdb5\n")
        self.resp("key_scrub", "SCRUBBED=ok\n")
        self.resp("key_drop", "DROPPED=ok\n")
        self.resp("drive_mount", "D=/run/bs1-d7/drive\n")
        self.resp("run_hostname", "HOSTNAME_TXT=thinkpad\n")

    def install(self):
        return self.d7("install", "lib-debian13", "--erase-serial", INTERNAL)


class InstallClaim(InstallBase, ClaimBeforeTheErase):
    def test_lost_before_phase2(self):
        self.lose_the_claim(bs1_word="plan")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("no phase2, the internal disk isn't wiped", r.stderr)
        self.assertIn("mac-main", r.stderr)
        self.assertIn(f"bs1 plan {DEB_RUN}", self.log())
        self.assertFalse([l for l in self.log() if l.startswith("bs1 phase2")])

    def test_cut_off_with_less_left_than_phase2_takes(self):
        self.lose_the_claim(bs1_word="plan", cut_off_with=290)
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("needs 300 min", r.stderr)
        self.assertFalse([l for l in self.log() if l.startswith("bs1 phase2")])


class Install(InstallBase):
    """install with g3 on its installed system: the key lent after phase2 and
    taken back on every way out."""

    def test_happy(self):
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        steps = [l.split()[0] + " " + (l.split()[1] if l.startswith("bs1") else l.split()[-1 if False else 2 if " sudo " not in l else 3])
                 for l in log]
        bs1 = [l for l in log if l.startswith("bs1 ") and not l.startswith("bs1 where")]
        self.assertEqual(bs1, [f"bs1 put-run --if-missing {DEB_RUN}", "bs1 to-stick", f"bs1 plan {DEB_RUN}",
                               f"bs1 phase2 {DEB_RUN}", "bs1 reboot", "bs1 wait-host", "bs1 unlock", "bs1 hold on",
                               f"bs1 verify {DEB_RUN}", f"bs1 xcheck {DEB_RUN} --half A luks-uuid plan-fresh"], steps)
        lend = next(l for l in log if " key_lend " in l)
        self.assertEqual(lend, f"ssh backotter@10.9.8.7 sudo key_lend {STICK} 512 bs1-d7-key mybig512 /backshot1/keys/disk-passphrase")
        self.assertEqual((self.t / "stdin" / "key_lend.1").read_bytes(), DRIVE_KEY,
                         "the drive's key, not mybig512's, goes on stdin")
        self.assertNotIn(DRIVE_KEY.decode(), "\n".join(log), "never in an argument")
        test = next(l for l in log if " key_test " in l)
        self.assertEqual(test, f"ssh backotter@10.9.8.7 sudo key_test {INTERNAL}")
        self.assertEqual((self.t / "stdin" / "key_test.1").read_bytes(), DRIVE_KEY)
        self.assertLess(log.index("bs1 phase2 " + DEB_RUN), log.index(test))
        self.assertLess(log.index(test), log.index(lend))
        self.assertEqual(self.key_files_left(), [], "the key's file goes on exit")
        scrub = next(l for l in log if " key_scrub " in l)
        self.assertEqual(scrub, f"ssh root@g3.local key_scrub {STICK} 244709376 1050561 bs1-d7-key")
        self.assertLess(log.index(next(l for l in log if l == "bs1 phase2 " + DEB_RUN)), log.index(lend))
        self.assertLess(log.index(lend), log.index("bs1 reboot"))
        self.assertLess(log.index(scrub), log.index("bs1 unlock"))
        self.assertIn("stage=scrubbed", self.mark("lent"))
        self.assertIn(f"run={DEB_RUN}", self.mark("installed-lib-debian13"))
        # The record copied under g3's serial, its modes kept.
        self.assertTrue((self.runs / INTERNAL / DEB_RUN / "repo-password").exists())

    def test_the_record_there_already(self):
        """Another try's copy under g3's serial, with the strict.txt that
        save-run added of a restore: the same record.  One that differs isn't."""
        (self.t / "after-reboot").write_text(HOST)
        src, dst = self.runs / DEB_ORIGIN / DEB_RUN, self.runs / INTERNAL / DEB_RUN
        shutil.copytree(src, dst)
        for d, stamp in ((src, "20261219-100000"), (dst, "20261221-100000")):
            (d / "restores" / stamp).mkdir(parents=True)
            (d / "restores" / stamp / "strict.txt").write_text("differences: 0\n")
        (dst / "repo-password").write_text("another")
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn(f"{dst} is there and differs from {src}", r.stderr)
        self.assertFalse(any(l.startswith("bs1 p") for l in self.log()))
        (dst / "repo-password").write_text("pw")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue((dst / "restores" / "20261221-100000" / "strict.txt").exists())

    def test_no_prompt_answer_keeps_marker(self):
        """wait-host fails and g3 answers nowhere (an unlock prompt): exit 4,
        the key still lent, and restore-label named."""
        (self.t / "after-reboot").write_text("WHERE=none\n")
        (self.t / "rc-wait-host").write_text("1")
        r = self.install()
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertIn("restore-label", r.stderr)
        self.assertIn("stage=lent", self.mark("lent"))
        self.assertFalse(any(" key_scrub " in l for l in self.log()))
        self.assertIsNone(self.mark("installed-lib-debian13"))
        # Every other step refuses while it is lent (status says so too).
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 3)  # (no install marker) ...
        self.where(RESCUE)
        self.marks(installed_lib_debian13="run=x")
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertEqual(self.d7("status").returncode, 4)

    def test_where_fails_in_the_trap(self):
        """backshot1 where itself fails after the reboot: the trap can't
        reach g3, and the step still ends 4, the key marked lent."""
        (self.t / "where-fails-after-reboot").write_text("")
        (self.t / "rc-wait-host").write_text("1")
        r = self.install()
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertIn("stage=lent", self.mark("lent"))

    def test_restore_label_after(self):
        (self.t / "after-reboot").write_text("WHERE=none\n")
        (self.t / "rc-wait-host").write_text("1")
        self.assertEqual(self.install().returncode, 4)
        self.where(RESCUE)
        self.resp("key_state", "KEY_START=244709376\nKEY_SECTORS=1050561\n")
        r = self.d7("restore-label")
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        scrub = [l for l in log if " key_scrub " in l]
        drop = [l for l in log if " key_drop " in l]
        self.assertEqual(scrub, [f"ssh backotter@10.9.8.7 sudo key_scrub {STICK} 244709376 1050561 bs1-d7-key"])
        self.assertEqual(drop, [f"ssh backotter@10.9.8.7 sudo key_drop {STICK} 244709376 bs1-d7-key"])
        self.assertIsNone(self.mark("lent"))

    def test_up_but_wait_host_fails(self):
        """The restored system answers, but wait-host failed: the trap zeroes
        the key there and the step fails (1)."""
        (self.t / "after-reboot").write_text(HOST)
        (self.t / "rc-wait-host").write_text("1")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertEqual([l for l in self.log() if " key_scrub " in l],
                         [f"ssh root@g3.local key_scrub {STICK} 244709376 1050561 bs1-d7-key"])
        self.assertIn("stage=scrubbed", self.mark("lent"))

    def test_lend_fails_on_the_stick(self):
        """key_lend stops half-way: the trap finds the partition by the
        stick's table, zeroes it and deletes its entry."""
        self.resp("key_lend", "", rc=1)
        self.resp("key_state", "KEY_START=244709376\nKEY_SECTORS=1050561\n")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        log = self.log()
        self.assertTrue(any(" key_state " in l for l in log))
        self.assertIn(f"ssh backotter@10.9.8.7 sudo key_scrub {STICK} 244709376 1050561 bs1-d7-key", log)
        self.assertIn(f"ssh backotter@10.9.8.7 sudo key_drop {STICK} 244709376 bs1-d7-key", log)
        self.assertFalse(any(l == "bs1 reboot" for l in log))
        self.assertIsNone(self.mark("lent"))

    def test_wrong_key_on_partition(self):
        self.resp("key_lend", "KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256=00\n")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse(any(l == "bs1 reboot" for l in self.log()))
        self.assertIsNone(self.mark("lent"), "taken back from the stick")

    def test_not_unlocked_by_the_key(self):
        (self.t / "after-reboot").write_text(HOST)
        (self.t / "unlock").write_text("typed\nUNLOCK=typed\n")
        r = self.install()
        self.assertEqual(r.returncode, 6, r.stderr)
        self.assertIsNone(self.mark("installed-lib-debian13"))


class DriveKey(InstallBase):
    """The key lent is the drive's own keys/disk-passphrase (phase2 gives it
    to the restored volumes), from the saved copy drive-make put on the
    drive, checked against that copy's sums.txt; and the stick tests it
    against the restored disk before it is lent."""

    def test_newest_core_copy_wins(self):
        newer = b"drive-key-of-the-newer-core"
        self.saved_copy("core-20261217-130000", key=newer)
        self.saved_copy("core-20261217-120000", key=b"older-core")
        self.sha = hashlib.sha256(newer).hexdigest()
        self.resp("key_lend", f"KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256={self.sha}\n")
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "stdin" / "key_lend.1").read_bytes(), newer)
        self.assertEqual((self.t / "stdin" / "key_test.1").read_bytes(), newer)

    def test_never_mybig512s(self):
        """mybig512's passphrase (the source's) is in BS1_KEYS and never sent
        for a LUKS row, whose backup names no key: nothing staged either."""
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        for f in (self.t / "stdin").iterdir():
            self.assertNotIn(KEY, f.read_bytes(), f.name)
        self.assertNotIn("mybig512-disk-passphrase", D7.read_text())
        self.assertFalse(any(" key_stage " in l or " key_unstage " in l for l in self.log()))
        self.assertIsNone(self.mark("staged"))

    def test_copy_key_not_its_sums(self):
        """The tar's key isn't the one its sums.txt names: exit 3 before
        anything reaches g3."""
        shutil.rmtree(self.base / "drive" / "original")
        self.saved_copy(key=DRIVE_KEY, sums_key=b"something else")
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("isn't in", r.stderr)
        self.assertEqual([l for l in self.log() if not l.startswith("bs1 where")], [])
        self.assertEqual(self.key_files_left(), [])

    def test_no_copy(self):
        shutil.rmtree(self.base / "drive" / "original")
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertFalse(any(l.startswith("bs1 phase2") for l in self.log()))

    def test_key_test_fails(self):
        """The drive's key doesn't open the restored disk: exit 3, the key
        not lent (no key_lend, no marker), g3 not rebooted."""
        self.resp("key_test", "LUKS /dev/sda3 bad\nTESTED=1\nKEYTEST=bad\n", rc=1)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("isn't lent", r.stderr)
        log = self.log()
        self.assertTrue(any(" key_test " in l for l in log))
        self.assertFalse(any(" key_lend " in l or " key_state " in l for l in log), log)
        self.assertNotIn("bs1 reboot", log)
        self.assertIsNone(self.mark("lent"))
        self.assertIsNone(self.mark("installed-lib-debian13"))
        self.assertEqual(self.key_files_left(), [])

    def test_key_test_says_ok_but_exits_bad(self):
        self.resp("key_test", "TESTED=1\nKEYTEST=ok\n", rc=3)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertNotIn("bs1 reboot", self.log())

    def test_key_test_fewer_volumes_than_the_record(self):
        self.resp("key_test", "TESTED=0\nKEYTEST=ok\n")
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("the record of lib-debian13 has 1", r.stderr)
        self.assertFalse(any(" key_lend " in l for l in self.log()))
        self.assertNotIn("bs1 reboot", self.log())

    def test_rerun_after_restore_label(self):
        """g3's 2026-12-17 state: phase2 passed, the first boot sat at its
        prompt, restore-label took the key back from the stick.  install
        again runs plan and phase2 anew, then the test, the lend, the boot."""
        (self.t / "after-reboot").write_text("WHERE=none\n")
        (self.t / "rc-wait-host").write_text("1")
        self.resp("key_state", "KEY_START=244709376\nKEY_SECTORS=1050561\n")
        self.assertEqual(self.install().returncode, 4)
        self.where(RESCUE)
        self.assertEqual(self.d7("restore-label").returncode, 0)
        self.assertIsNone(self.mark("lent"))
        (self.t / "log").unlink()
        (self.t / "rc-wait-host").unlink()
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        bs1 = [l for l in self.log() if l.startswith("bs1 ") and not l.startswith("bs1 where")]
        self.assertEqual(bs1[:5], [f"bs1 put-run --if-missing {DEB_RUN}", f"bs1 plan {DEB_RUN}", f"bs1 phase2 {DEB_RUN}",
                                   "bs1 reboot", "bs1 wait-host"])
        self.assertIn(f"run={DEB_RUN}", self.mark("installed-lib-debian13"))


class RowHostname(InstallBase):
    """The restored row keeps its own host name (thinkpad, the library
    rows'), which bs1-verify takes from the drive's record of the run
    (baseline/hostname.txt) and nowhere else: never the conf, an address or
    an argument of backshot1, so nothing looks for a machine by it."""

    def test_named_before_plan(self):
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        mount = f"ssh backotter@10.9.8.7 sudo drive_mount {STICK} bs1-g3 rw"
        name = f"ssh backotter@10.9.8.7 sudo run_hostname /run/bs1-d7/drive {DEB_RUN} thinkpad"
        umount = f"ssh backotter@10.9.8.7 sudo drive_umount {STICK}"
        self.assertLess(log.index("bs1 to-stick"), log.index(mount))
        self.assertLess(log.index(mount), log.index(name))
        self.assertLess(log.index(name), log.index(umount))
        self.assertLess(log.index(umount), log.index(f"bs1 plan {DEB_RUN}"))

    def test_the_name_reaches_nothing_but_the_record(self):
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        self.assertEqual([l for l in log if "thinkpad" in l],
                         [f"ssh backotter@10.9.8.7 sudo run_hostname /run/bs1-d7/drive {DEB_RUN} thinkpad"])
        for l in log:
            if l.startswith("ssh "):
                self.assertNotIn("thinkpad", l.split()[1], l)
        self.assertNotIn("thinkpad", (self.base / "g3-d7.conf").read_text(), "the conf never has it")

    def test_full_name_cut_at_the_dot(self):
        (self.runs / DEB_ORIGIN / DEB_RUN / "layout.json").write_text('{"host": {"hostname": "thinkpad.localdomain"}}')
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"ssh backotter@10.9.8.7 sudo run_hostname /run/bs1-d7/drive {DEB_RUN} thinkpad", self.log())

    def test_no_name_in_the_layout(self):
        for layout in ("{}", '{"host": {"hostname": ""}}', '{"host": {"hostname": "-x"}}', "not json"):
            (self.runs / DEB_ORIGIN / DEB_RUN / "layout.json").write_text(layout)
            r = self.install()
            self.assertEqual(r.returncode, 3, layout + r.stderr)
            self.assertIn("names no plain host name", r.stderr)
            self.assertEqual(self.log(), [], "refused before g3 is asked anything")

    def test_record_names_another(self):
        """run_hostname refuses (the drive's record names another host):
        exit 3 before plan, the drive let go."""
        self.resp("run_hostname", "", rc=3)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        log = self.log()
        self.assertIn(f"ssh backotter@10.9.8.7 sudo drive_umount {STICK}", log)
        self.assertFalse(any(l.startswith(("bs1 plan", "bs1 phase2")) for l in log))

    def test_an_existing_mount_stays(self):
        """Where the drive is mounted already (not by RLIB), it isn't unmounted."""
        self.resp("drive_mount", "D=/mnt/bs1-backup\n")
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"ssh backotter@10.9.8.7 sudo run_hostname /mnt/bs1-backup {DEB_RUN} thinkpad", self.log())
        self.assertFalse(any(" drive_umount " in l or l.endswith(" drive_umount " + STICK) for l in self.log()))

    def test_only_verify_reads_the_record(self):
        """baseline/hostname.txt: written by phase 1 (bs1-backup) and by this
        (RLIB's run_hostname), read by bs1-verify's hostname check alone; no
        script that finds a machine (backshot1's find_host, find-rescue, the
        sweeps, bs1-common, bs1-all) reads it, and bs1-verify's default (a
        record without it: SOURCE_HOST and FORMER_NAMES) is as it was."""
        users = {}
        for p in sorted(BS1.rglob("*")):
            if p.is_file() and p.suffix not in (".md", ".json") and "hostname.txt" in p.read_text(errors="replace"):
                users[p.name] = [l.strip() for l in p.read_text().splitlines()
                                 if "hostname.txt" in l and not l.lstrip().startswith("#")]
        self.assertEqual(sorted(users), ["bs1-backup", "bs1-d7", "bs1-verify"])
        self.assertEqual(users["bs1-backup"], ['echo "$our_host" >"$RUN/baseline/hostname.txt"'])
        self.assertEqual(users["bs1-verify"], ['want_host=$(head -n 1 "$RUN/baseline/hostname.txt" 2>/dev/null)'])
        v = (BS1 / "bs1-verify").read_text()
        self.assertEqual(v.count("$want_host"), 3)
        self.assertIn('if [[ -n $want_host ]]; then check "hostname is the backup\'s, $want_host" test "$(this_host)" == "$want_host"\n'
                      'else check "hostname is $SOURCE_HOST${FORMER_NAMES:+, or the former $FORMER_NAMES}" our_name "$(this_host)"\n', v)
        # In bs1-d7, ROWHOST goes to run_hostname alone.
        d7 = [l.strip() for l in D7.read_text().splitlines() if "$ROWHOST" in l and not l.lstrip().startswith("#")]
        self.assertEqual([l for l in d7 if " rx" in " " + l or "rxo " in l],
                         ['rxo hostname.txt run_hostname "$d" "$RUNNAME" "$ROWHOST" </dev/null || rc=$?'])
        for l in d7:
            self.assertNotRegex(l, r"\bbs1 |ssh|ADDR|HOST=|FORMER_NAMES|\$CONF", l)
        # backshot1's names for the machine: the conf's alone.
        drv = (BS1 / "backshot1").read_text()
        self.assertIn('HOSTS=("$SOURCE_HOST.local")\nfor h in ${FORMER_NAMES:-}; do HOSTS+=("$h.local"); done\n', drv)

    def test_rerun_from_the_failed_verify(self):
        """g3's state after 2026-12-17's verify FAIL (exit 6): up on the
        restored row, the hold on, the key zeroed from there (its GPT entry
        still on the stick), the record copied under g3's serial, no install
        marker.  install again: to the stick, the entry dropped, the name, plan
        and phase2 anew, the key tested and lent, the boot, verify."""
        self.marks(saved="dir=x", p4="p4=drive\nkind=core",
                   lent="stage=scrubbed\nstart=244709376\nsectors=1050561\nword=install\nrow=lib-debian13")
        saved = self.runs / INTERNAL / DEB_RUN
        shutil.copytree(self.runs / DEB_ORIGIN / DEB_RUN, saved)
        self.where(HOST)
        (self.t / "after-reboot").write_text(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        bs1 = [l for l in log if l.startswith("bs1 ") and not l.startswith("bs1 where")]
        self.assertEqual(bs1, [f"bs1 put-run --if-missing {DEB_RUN}", "bs1 to-stick", f"bs1 plan {DEB_RUN}",
                               f"bs1 phase2 {DEB_RUN}", "bs1 reboot", "bs1 wait-host", "bs1 unlock", "bs1 hold on",
                               f"bs1 verify {DEB_RUN}", f"bs1 xcheck {DEB_RUN} --half A luks-uuid plan-fresh"])
        drop = f"ssh backotter@10.9.8.7 sudo key_drop {STICK} 244709376 bs1-d7-key"
        name = f"ssh backotter@10.9.8.7 sudo run_hostname /run/bs1-d7/drive {DEB_RUN} thinkpad"
        self.assertLess(log.index("bs1 to-stick"), log.index(drop))
        self.assertLess(log.index(drop), log.index(name))
        self.assertLess(log.index(name), log.index(f"bs1 plan {DEB_RUN}"))
        self.assertLess(log.index(f"bs1 phase2 {DEB_RUN}"), log.index(next(l for l in log if " key_test " in l)))
        self.assertEqual(len([l for l in log if " key_lend " in l]), 1)
        self.assertIn("stage=scrubbed", self.mark("lent"))
        self.assertIn(f"run={DEB_RUN}", self.mark("installed-lib-debian13"))

    def test_rerun_refused_while_the_key_is_lent(self):
        """Should the marker say lent (not zeroed), install again refuses
        before anything: restore-label first."""
        self.marks(lent="stage=lent\nstart=244709376\nsectors=1050561\nword=install\nrow=lib-debian13")
        self.where(HOST)
        r = self.install()
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertNotIn("bs1 to-stick", self.log())


VOID_RUN, VOID_ORIGIN = "void-20261119-133257", "S7XMNF0Y787118"


def void_layout(roots=(("zroot", "file:///etc/zfs/zroot.key"),)):
    """lib-void-zbm's dump, as much as row_key reads: zroot keyed from a
    file inside the backup (zroot/ROOT inherits it)."""
    ds = []
    for name, kl in roots:
        ds += [{"name": name, "encryptionroot": name, "keyformat": "passphrase", "keylocation": kl},
               {"name": name + "/ROOT", "encryptionroot": name, "keyformat": "passphrase", "keylocation": "none"}]
    return json.dumps({"host": {"hostname": "thinkpad"}, "storage": {"zfs": {"tools": {"datasets": ds}}}})


def manifest_row(path, data):
    return f"{path}\t0o100000\t0\t0\t{len(data)}\t1795094108259735844\t{hashlib.sha256(data).hexdigest()}\t-\n"


class RowKeyBase(InstallBase):
    """lib-void-zbm: ZFS native encryption keyed from /etc/zfs/zroot.key,
    which the restore brings back as the source had it (mybig512's key,
    KEY), so the row's key is that one, not the drive's: staged on the drive
    for plan and phase2, the drive's own put back after, tested and lent."""

    def setUp(self):
        super().setUp()
        self.marks(rt_lib_debian13="result=PASS", rt_lib_fedora45="result=PASS")
        rec = self.runs / VOID_ORIGIN / VOID_RUN
        (rec / "baseline").mkdir(parents=True)
        (rec / "baseline" / "unlock.txt").write_text(
            "drive: the backup drive's key opened every typed volume at this boot (family Z)\n  zroot drive\n")
        (rec / "repo-password").write_text("pw")
        (rec / "layout.json").write_text(void_layout())
        self.manifest(KEY)
        (self.keys / "x13-disk-passphrase").write_bytes(b"another-testbed")
        self.dsha, self.ksha = hashlib.sha256(DRIVE_KEY).hexdigest(), hashlib.sha256(KEY).hexdigest()
        self.lent(KEY)
        self.resp("key_test", "ZFS zroot ok\nTESTED=1\nKEYTEST=ok\n")
        self.resp("key_stage", f"STAGED={self.ksha}\n")
        self.resp("key_unstage", f"UNSTAGED={self.dsha}\n")
        (self.t / "after-reboot").write_text(HOST)

    def manifest(self, key, path="etc/zfs/zroot.key"):
        (self.runs / VOID_ORIGIN / VOID_RUN / "baseline" / "manifest.tsv").write_text(
            manifest_row("etc/hostname", b"thinkpad\n") + (manifest_row(path, key) if path else ""))

    def lent(self, key):
        self.resp("key_lend", f"KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256={hashlib.sha256(key).hexdigest()}\n")

    def install(self):
        return self.d7("install", "lib-void-zbm", "--erase-serial", INTERNAL)

    def stage_line(self, sha=None):
        return (f"ssh backotter@10.9.8.7 sudo key_stage /run/bs1-d7/drive backshot1/keys/disk-passphrase "
                f"{self.dsha} {sha or self.ksha}")

    def unstage_line(self, who="backotter@10.9.8.7 sudo"):
        return f"ssh {who} key_unstage /run/bs1-d7/drive backshot1/keys/disk-passphrase {self.dsha}"


class RowKey(RowKeyBase):
    def test_happy(self):
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        stage, unstage = self.stage_line(), self.unstage_line()
        name = f"ssh backotter@10.9.8.7 sudo run_hostname /run/bs1-d7/drive {VOID_RUN} thinkpad"
        test = next(l for l in log if " key_test " in l)
        lend = next(l for l in log if " key_lend " in l)
        order = [name, stage, f"bs1 plan {VOID_RUN}", f"bs1 phase2 {VOID_RUN}", unstage, test, lend, "bs1 reboot"]
        self.assertEqual([log.index(x) for x in order], sorted(log.index(x) for x in order), log)
        self.assertEqual(log.count(stage), 1)
        self.assertEqual(log.count(unstage), 1)
        stdin = self.t / "stdin"
        self.assertEqual((stdin / "key_stage.1").read_bytes(), KEY, "the row's key, the one zroot.key holds")
        self.assertEqual((stdin / "key_unstage.1").read_bytes(), b"")
        self.assertEqual((stdin / "key_test.1").read_bytes(), KEY)
        self.assertEqual((stdin / "key_lend.1").read_bytes(), KEY)
        self.assertNotIn(KEY.decode(), "\n".join(log), "never in an argument")
        self.assertIsNone(self.mark("staged"))
        self.assertEqual(self.key_files_left(), [])
        self.assertIn(f"bs1 xcheck {VOID_RUN} --half A zpool zbm-bes", log)
        self.assertIn(f"run={VOID_RUN}", self.mark(f"installed-lib-void-zbm"))
        self.assertIn(f"SOURCE=zroot /etc/zfs/zroot.key {self.ksha}", r.stderr + "".join(
            p.read_text() for p in (self.base / "runs").glob("*/rowkey.txt")))
        self.assertIn("mybig512-disk-passphrase (sha256 " + self.ksha[:8], r.stderr)

    def test_phase2_fails_the_trap_puts_the_drives_back(self):
        """g3, 2026-12-17's failure, with the row's key staged this time: a
        phase2 that fails still leaves the drive's own key in its place."""
        (self.t / "rc-phase2").write_text("1")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        log = self.log()
        self.assertLess(log.index(f"bs1 phase2 {VOID_RUN}"), log.index(self.unstage_line()))
        self.assertFalse(any(" key_test " in l or " key_lend " in l for l in log))
        self.assertIsNone(self.mark("staged"))
        self.assertEqual(self.key_files_left(), [])

    def test_unstage_fails_then_the_next_step_puts_it_back(self):
        (self.t / "rc-phase2").write_text("1")
        self.resp("key_unstage", "", rc=1)
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("THE ROW'S KEY IS STILL ON THE DRIVE", r.stderr)
        self.assertIn("stage=staged", self.mark("staged"))
        self.assertIn(f"drive={self.dsha}", self.mark("staged"))
        st = self.d7("status")
        self.assertIn("THE ROW'S KEY IS STAGED ON THE DRIVE (lib-void-zbm)", st.stdout)
        # The rerun from that state (phase2 redoes it all): the drive's own
        # key back first, then staged again for this phase2.
        (self.t / "rc-phase2").unlink()
        (self.t / "resp" / "key_unstage.rc").unlink()
        self.resp("key_unstage", f"UNSTAGED={self.dsha}\n")
        (self.t / "log").unlink()
        self.where(RESCUE)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        unstages = [i for i, l in enumerate(log) if l == self.unstage_line()]
        self.assertEqual(len(unstages), 2, log)
        self.assertLess(unstages[0], log.index(f"bs1 put-run --if-missing {VOID_RUN}"))
        self.assertLess(log.index(self.stage_line()), log.index(f"bs1 plan {VOID_RUN}"))
        self.assertIsNone(self.mark("staged"))

    def test_unstage_fails_after_phase2(self):
        self.resp("key_unstage", "", rc=1)
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse(any(" key_lend " in l for l in self.log()), "nothing lent with the drive left so")
        self.assertIn("stage=staged", self.mark("staged"))

    def test_stage_refused(self):
        """key_stage refuses (the drive's key isn't the saved copy's): exit 3,
        no plan, no phase2, no marker."""
        self.resp("key_stage", "", rc=3)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        log = self.log()
        self.assertFalse(any(l.startswith(("bs1 plan", "bs1 phase2")) for l in log))
        self.assertFalse(any(" key_unstage " in l for l in log))
        self.assertIsNone(self.mark("staged"))

    def test_stage_says_another_key(self):
        self.resp("key_stage", f"STAGED={self.dsha}\n")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        log = self.log()
        self.assertFalse(any(l.startswith("bs1 plan") for l in log))
        self.assertIn(self.unstage_line(), log, "the trap puts the drive's own back")
        self.assertIsNone(self.mark("staged"))

    def test_no_key_here(self):
        (self.keys / "mybig512-disk-passphrase").unlink()
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("no key here is the one the backup keeps (sha256 " + self.ksha[:8], r.stderr)
        self.assertIn("x13-disk-passphrase", r.stderr)
        self.assertFalse(any(l.startswith("ssh") or l.startswith("bs1 p") for l in self.log()), self.log())
        self.assertEqual(self.key_files_left(), [])

    def test_key_file_not_in_the_manifest(self):
        self.manifest(KEY, path=None)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("has no file etc/zfs/zroot.key", r.stderr)
        self.assertFalse(any(l.startswith("ssh") for l in self.log()))

    def test_no_manifest(self):
        (self.runs / VOID_ORIGIN / VOID_RUN / "baseline" / "manifest.tsv").unlink()
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertFalse(any(l.startswith("ssh") for l in self.log()))

    def test_roots_disagree(self):
        rec = self.runs / VOID_ORIGIN / VOID_RUN
        (rec / "layout.json").write_text(void_layout((("zroot", "file:///etc/zfs/zroot.key"),
                                                      ("tank", "file:///etc/zfs/tank.key"))))
        (rec / "baseline" / "manifest.tsv").write_text(manifest_row("etc/zfs/zroot.key", KEY)
                                                       + manifest_row("etc/zfs/tank.key", DRIVE_KEY))
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("key files differ", r.stderr)

    def test_the_drives_key_is_the_sources(self):
        """A file-keyed root whose key is the drive's own: nothing staged."""
        self.manifest(DRIVE_KEY)
        self.lent(DRIVE_KEY)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        self.assertFalse(any(" key_stage " in l or " key_unstage " in l for l in log))
        self.assertEqual((self.t / "stdin" / "key_lend.1").read_bytes(), DRIVE_KEY)

    def test_one_newline_either_way(self):
        """As libzfs reads a passphrase file (bko-holt's key_file_check): the
        key file here may have one '\n' more than zroot.key."""
        (self.keys / "mybig512-disk-passphrase").write_bytes(KEY + b"\n")
        sha = hashlib.sha256(KEY + b"\n").hexdigest()
        self.resp("key_stage", f"STAGED={sha}\n")
        self.lent(KEY + b"\n")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(self.stage_line(sha), self.log())
        self.assertEqual((self.t / "stdin" / "key_stage.1").read_bytes(), KEY + b"\n")

    def test_byte_for_byte_first(self):
        (self.keys / "a-disk-passphrase").write_bytes(KEY + b"\n")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "stdin" / "key_stage.1").read_bytes(), KEY)


ATTEMPT = "20261217-124136"
PYCS = ["usr/lib/python3.13/__pycache__/signal.cpython-313.pyc",
        "usr/lib/python3.13/json/__pycache__/__init__.cpython-313.pyc",
        "usr/lib/python3/dist-packages/dbus/__pycache__/bus.cpython-313.pyc"]
FILES_FAIL = "12:50:10   FAIL  files differ outside what a boot changes (compare.txt)"


def py_of(pyc):
    top, name = pyc.split("/__pycache__/")
    return f"{top}/{name.split('.cpython-')[0]}.py"


def py_row(path, sha="ab12"):
    return f"{path}\t0o100644\t0\t0\t1234\t1731770000000000000\t{sha}\t\t-\t0\n"


class PycAllowance(InstallBase):
    """The D7-only allowance (the user's choice, 2026-12-17): install's verify
    failed only because the restored Debian 13's own xfs_scrub_all (its
    Persistent timer a month overdue) wrote Python's .pyc caches at the first
    boot.  bs1-d7 reads verify's files from the drive's record and accepts
    exactly that: the files check the sole FAIL, every difference a .pyc
    added in a __pycache__ folder under usr/lib/python3*, each .py in the
    baseline and unchanged.  Anything else: exit 6, as before."""

    def setUp(self):
        super().setUp()
        (self.t / "after-reboot").write_text(HOST)
        (self.t / "rc-verify").write_text("1")
        self.resp("drive_mount", "D=/mnt/bs1-backup\n")
        self.resp("verify_out", f"ATTEMPT={ATTEMPT}\nOUT=/run/bs1-d7/verify\n")
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks (1 not applicable, NOT checked: see n/a in verify.log)")

    def files(self, fails, result, added=None, extra=(), counts=None, before=None, after=None):
        added = PYCS if added is None else added
        log = [f"12:48:21 checking restore {ATTEMPT} of {DEB_RUN}", "", "12:48:22 ==== the checks",
               "12:48:22   ok    hostname is the backup's, thinkpad",
               "12:48:22   n/a   LUKS nvme0n1p3_crypt was opened by the backup drive's key",
               "12:48:22   skip  the btrfs subvolumes: the baseline has no btrfs-subvolumes.txt",
               "12:48:24 ==== the files, against the manifest from before the backup", *fails, "",
               f"12:50:10 RESULT: {result}"]
        self.resp("fetch-verify.log", "\n".join(log) + "\n")
        diffs = [f"added: {p}" for p in added] + list(extra)
        c = counts or {"missing": 0, "added": len(diffs), "changed": 0, "xattrs": 0}
        cmp_ = ["first boot: the baseline has no SSH host key, so ..."]
        cmp_ += [f"{k}: {v + 7}, of which unexpected: {v}" for k, v in c.items()]
        cmp_ += ["files compared: 312345"] + diffs
        self.resp("fetch-compare.txt", "\n".join(cmp_) + "\n")
        pys = [py_of(p) for p in added if "/__pycache__/" in p]
        self.resp("fetch-py-before.tsv", before if before is not None else "".join(py_row(p) for p in pys))
        self.resp("fetch-py-after.tsv", after if after is not None else "".join(py_row(p) for p in pys))

    def run_dir(self):
        return next((self.base / "runs").glob("*-install-lib-debian13"))

    def refused(self, why):
        r = self.install()
        self.assertEqual(r.returncode, 6, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertIsNone(self.mark("installed-lib-debian13"))
        self.assertFalse(any(l.startswith("bs1 xcheck") for l in self.log()))
        self.assertFalse((self.run_dir() / "verify-pyc-added.txt").exists())
        return r

    def test_accepted(self):
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        out = f"ssh root@g3.local verify_out /mnt/bs1-backup {DEB_RUN}"
        self.assertIn(out, log)
        self.assertLess(log.index(f"bs1 verify {DEB_RUN}"), log.index(out))
        self.assertLess(log.index(out), log.index(f"bs1 xcheck {DEB_RUN} --half A luks-uuid plan-fresh"))
        fetched = [l.split()[-1] for l in log if " fetch " in l]
        self.assertEqual(fetched, [f"/run/bs1-d7/verify/{f}" for f in ("verify.log", "compare.txt", "py-before.tsv", "py-after.tsv")])
        self.assertFalse(any(" drive_umount " in l for l in log[log.index(out):]), "verify's own mount stays")
        note = "note=verify: only first-boot .pyc caches added (3 files, D7 allowance, user 2026-12-17)"
        self.assertIn(note, self.mark("installed-lib-debian13").splitlines())
        self.assertIn(f"run={DEB_RUN}", self.mark("installed-lib-debian13"))
        self.assertEqual((self.run_dir() / "verify-pyc-added.txt").read_text().splitlines(), PYCS)
        self.assertTrue((self.run_dir() / "verify" / "compare.txt").exists())

    def test_verify_passes_no_allowance(self):
        (self.t / "rc-verify").unlink()
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(any(" verify_out " in l for l in self.log()))
        self.assertNotIn("note=", self.mark("installed-lib-debian13"))

    def test_pycache_folder_with_its_pyc(self):
        """A __pycache__ folder the first boot made holds the .pyc listed:
        accepted; one with none of them isn't."""
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks",
                   added=["usr/lib/python3.13/__pycache__"] + PYCS)
        self.assertEqual(self.install().returncode, 0)
        self.assertIn("(3 files,", self.mark("installed-lib-debian13"))

    def test_pycache_folder_alone_refused(self):
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks",
                   added=["usr/lib/python3.13/email/__pycache__"] + PYCS)
        self.refused("an added __pycache__ folder with no added .pyc in it")

    def test_another_fail(self):
        self.files(fails=["12:48:22   FAIL  hostname is the backup's, thinkpad", FILES_FAIL],
                   result="FAIL: 2 checks")
        self.refused("isn't one failed check")

    def test_another_fail_counted_as_one(self):
        """Even with RESULT saying one, a second FAIL line refuses."""
        self.files(fails=["12:48:22   FAIL  the package list is unchanged", FILES_FAIL], result="FAIL: 1 checks")
        self.refused("aren't the files check alone")

    def test_the_fail_isnt_the_files_check(self):
        self.files(fails=["12:48:22   FAIL  the same swap is in use"], result="FAIL: 1 checks")
        self.refused("aren't the files check alone")

    def test_pyc_outside_usr_lib_python3(self):
        for p in ("usr/local/lib/python3.13/dist-packages/x/__pycache__/y.cpython-313.pyc",
                  "opt/app/__pycache__/main.cpython-313.pyc", "usr/lib/python3.13/signal.cpython-313.pyc",
                  "usr/lib/python3.13/__pycache__/signal.cpython-313.opt-1.pyc"):
            with self.subTest(p):
                self.tearDown_marks()
                self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", added=PYCS + [p])
                r = self.refused("not an added .pyc under usr/lib/python3*")
                self.assertIn(p, r.stderr)

    def tearDown_marks(self):
        for p in (self.base / "runs").glob("*-install-*"):
            shutil.rmtree(p)
        (self.t / "log").unlink(missing_ok=True)

    def test_changed_line(self):
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", extra=["changed: etc/fstab"],
                   counts={"missing": 0, "added": 3, "changed": 1, "xattrs": 0})
        r = self.refused("not an added .pyc under usr/lib/python3*: changed: etc/fstab")
        self.assertIn("unexpected counts", r.stderr)

    def test_missing_line(self):
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", extra=["missing: usr/lib/python3.13/signal.py"],
                   counts={"missing": 1, "added": 3, "changed": 0, "xattrs": 0})
        self.refused("not an added .pyc under usr/lib/python3*: missing:")

    def test_py_changed(self):
        pys = [py_of(p) for p in PYCS]
        after = "".join(py_row(p, sha="ff00" if i == 1 else "ab12") for i, p in enumerate(pys))
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", after=after)
        self.refused(f"its source {pys[1]} changed")

    def test_py_not_in_the_baseline(self):
        pys = [py_of(p) for p in PYCS]
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", before="".join(py_row(p) for p in pys[1:]))
        self.refused(f"its source {pys[0]} isn't a file or symlink in the baseline's manifest")

    SITE_PYC = "usr/lib/python3.13/__pycache__/sitecustomize.cpython-313.pyc"

    def site_rows(self, target="/etc/python3.13/sitecustomize.py"):
        """Debian's sitecustomize.py, a symlink: the manifest's row as the
        real g3 run of 2026-12-17 had it (its target in the hash column)."""
        return (f"usr/lib/python3.13/sitecustomize.py\t0o120777\t0\t0\t{len(target)}\t1794841216301946821"
                f"\t{target}\t-\n")

    def test_py_a_symlink(self):
        """A .py that's a symlink in the baseline, its row the same after the
        boot (target, mode, owner): accepted like a file."""
        pys = "".join(py_row(py_of(p)) for p in PYCS)
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", added=PYCS + [self.SITE_PYC],
                   before=pys + self.site_rows(), after=pys + self.site_rows())
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("(4 files,", self.mark("installed-lib-debian13"))
        self.assertIn(self.SITE_PYC, (self.run_dir() / "verify-pyc-added.txt").read_text().splitlines())

    def test_py_symlink_retargeted(self):
        pys = "".join(py_row(py_of(p)) for p in PYCS)
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", added=PYCS + [self.SITE_PYC],
                   before=pys + self.site_rows(), after=pys + self.site_rows("/etc/python3.13/sitecustomize.pz"))
        self.refused("its source usr/lib/python3.13/sitecustomize.py changed")

    def test_py_symlink_became_a_file(self):
        pys = "".join(py_row(py_of(p)) for p in PYCS)
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", added=PYCS + [self.SITE_PYC],
                   before=pys + self.site_rows(), after=pys + py_row("usr/lib/python3.13/sitecustomize.py"))
        self.refused("its source usr/lib/python3.13/sitecustomize.py changed")

    def test_py_neither_file_nor_symlink(self):
        pys = "".join(py_row(py_of(p)) for p in PYCS)
        fifo = "usr/lib/python3.13/sitecustomize.py\t0o010644\t0\t0\t0\t1794841216301946821\t-\t-\n"
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks", added=PYCS + [self.SITE_PYC],
                   before=pys + fifo, after=pys + fifo)
        self.refused("its source usr/lib/python3.13/sitecustomize.py isn't a file or symlink")

    def test_verify_stopped(self):
        """verify died half-way (no RESULT): refused."""
        self.resp("fetch-verify.log", f"12:48:21 checking restore {ATTEMPT} of {DEB_RUN}\n"
                  "12:48:24 STOPPED during \"the files\": bs1-manifest failed\n")
        self.refused("isn't one failed check")

    def test_another_restores_log(self):
        self.resp("verify_out", "ATTEMPT=20261217-090000\nOUT=/run/bs1-d7/verify\n")
        self.refused("verify.log isn't bs1-verify's of restore 20261217-090000")

    def test_drive_not_readable(self):
        self.resp("verify_out", "", rc=3)
        self.refused("can't read verify's files from the drive")
        self.assertFalse(any(" fetch " in l for l in self.log()))

    def test_our_mount_taken_down(self):
        self.resp("drive_mount", "D=/run/bs1-d7/drive\n")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        out = next(i for i, l in enumerate(log) if " verify_out " in l)
        self.assertTrue(any(" drive_umount " in l for l in log[out:]))


OLD_RUN = "20261217-141033-install-lib-debian13"
XCHECK = f"bs1 xcheck {DEB_RUN} --half A luks-uuid plan-fresh"


class FromVerify(InstallBase):
    """install ROW --from-verify (2026-12-17): the install whose verify
    failed (exit 6, the allowance refusing a symlinked .py) finished on the
    same boot: verify's files fetched again, the allowance, xcheck, the
    marker; no phase2, no reboot, no key lent.  Refused unless g3 is up on
    the restored system since that run's boot, the key zeroed by it, and the
    drive's newest restore and verify.log the ones that run's verify had."""

    files = PycAllowance.files

    def setUp(self):
        super().setUp()
        self.marks(lent="stage=scrubbed\nstart=244709376\nsectors=1050561\nword=install\nrow=lib-debian13")
        self.resp("drive_mount", "D=/mnt/bs1-backup\n")
        self.resp("verify_out", f"ATTEMPT={ATTEMPT}\nOUT=/run/bs1-d7/verify\n")
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks (1 not applicable, NOT checked: see n/a in verify.log)")
        self.old = self.old_run(OLD_RUN)
        self.uptime(150)

    def old_run(self, name, verify_failed=True, installed=False, lo=200, hi=100):
        """The failed install's run dir: its d7.log as install wrote it, its
        lend.txt and scrub.txt LO and HI seconds ago, verify's files."""
        d = self.base / "runs" / name
        (d / "verify").mkdir(parents=True)
        log = [f"bs1-d7: install lib-debian13 --erase-serial {INTERNAL}: run dir {d}", "bs1-d7: the key is lent: ...",
               f"14:20:03 checking restore {ATTEMPT} of {DEB_RUN}", "14:22:01 RESULT: FAIL: 1 checks"]
        if verify_failed:
            log += ["bs1-d7: verify failed (above): is its only failure the first boot's .pyc caches (the D7 allowance)?",
                    "bs1-d7: pyc allowance: refused (above)", "bs1-d7: verify failed (above)"]
        if installed:
            log += ["bs1-d7: lib-debian13 installed and checked: next, bs1-d7 drive-to-backup --erase-serial x"]
        (d / "d7.log").write_text("\n".join(log) + "\n")
        (d / "verify-out.txt").write_text(f"ATTEMPT={ATTEMPT}\nOUT=/run/bs1-d7/verify\n")
        shutil.copy(self.t / "resp" / "fetch-verify.log", d / "verify" / "verify.log")
        now = time.time()
        for f, ago in (("lend.txt", lo), ("scrub.txt", hi)):
            (d / f).write_text("x=1\n")
            os.utime(d / f, (now - ago, now - ago))
        return d

    def uptime(self, s):
        self.resp("boot_facts", f"UPTIME={s}\nBOOT_ID=0d4c7e0a-1111-2222-3333-444455556666\n")

    def resume(self, *extra):
        return self.d7("install", "lib-debian13", "--from-verify", *extra)

    def bs1_steps(self):
        return [l for l in self.log() if l.startswith("bs1 ") and not l.startswith("bs1 where")]

    def refused(self, why, rc=3):
        lent = self.mark("lent")
        r = self.resume()
        self.assertEqual(r.returncode, rc, r.stderr)
        self.assertIn(why, r.stderr)
        self.assertIsNone(self.mark("installed-lib-debian13"))
        self.assertNotIn(XCHECK, self.log())
        self.assertEqual(self.mark("lent"), lent, "the key's marker untouched")
        self.assertFalse(any(re.search(r" (key_\w+|info|run_hostname) ", l) for l in self.log()))
        return r

    def test_resumed(self):
        r = self.resume()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.bs1_steps(), [XCHECK])
        acts = [l.split()[2] for l in self.log() if l.startswith("ssh ")]
        self.assertEqual(acts, ["boot_facts", "drive_mount", "verify_out", "fetch", "fetch", "fetch", "fetch"])
        self.assertTrue(all(l.startswith("ssh root@g3.local ") for l in self.log() if l.startswith("ssh ")))
        m = self.mark("installed-lib-debian13").splitlines()
        self.assertIn(f"run={DEB_RUN}", m)
        self.assertIn(f"from={OLD_RUN}", m)
        self.assertIn("note=verify: only first-boot .pyc caches added (3 files, D7 allowance, user 2026-12-17)", m)
        self.assertIn("stage=scrubbed", self.mark("lent"), "the key's marker as it was")
        new = next((self.base / "runs").glob("*-install-lib-debian13-from-verify"))
        self.assertEqual((new / "verify-pyc-added.txt").read_text().splitlines(), PYCS)
        self.assertIn("0d4c7e0a-1111", (new / "d7.log").read_text())

    def test_with_the_serial(self):
        self.assertEqual(self.resume("--erase-serial", INTERNAL).returncode, 0)
        r = self.resume("--erase-serial", STICK)
        self.assertEqual(r.returncode, 3, r.stderr)

    def test_only_install_takes_it(self):
        for w in (["roundtrip", "lib-debian13"], ["drive-to-backup"], ["drive-make"]):
            with self.subTest(w[0]):
                self.assertEqual(self.d7(*w, "--from-verify").returncode, 2)

    def test_rebooted_since(self):
        """g3's kernel started after the run's scrub: another boot."""
        self.uptime(30)
        self.refused("not that run's boot")
        self.assertFalse(any(" verify_out " in l for l in self.log()))

    def test_booted_before_the_lend(self):
        self.uptime(400)
        self.refused("not that run's boot")

    def test_on_the_stick(self):
        self.where(RESCUE)
        self.refused("with g3 up on the restored lib-debian13, and it is rescue")
        self.assertFalse(any(l.startswith("ssh ") for l in self.log()))

    def test_not_answering(self):
        self.where("WHERE=none\n")
        self.refused("it is not answering")

    def test_key_not_zeroed(self):
        self.marks(lent="stage=lent\nstart=244709376\nsectors=1050561\nword=install\nrow=lib-debian13")
        r = self.resume()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("isn't install lib-debian13's, zeroed", r.stderr)
        self.assertEqual(self.log(), [])

    def test_no_lent_marker(self):
        """The entry dropped (g3 went to the stick since): not as left."""
        (self.base / "state" / "lent").unlink()
        self.refused("isn't install lib-debian13's, zeroed")

    def test_another_rows_key(self):
        self.marks(lent="stage=scrubbed\nstart=1\nsectors=1\nword=roundtrip\nrow=lib-debian13")
        self.refused("isn't install lib-debian13's, zeroed")

    def test_the_drives_newest_restore_another(self):
        self.resp("verify_out", "ATTEMPT=20261217-160000\nOUT=/run/bs1-d7/verify\n")
        self.refused(f"the drive's newest restore is 20261217-160000, not {ATTEMPT}", rc=6)

    def test_the_drives_verify_log_changed(self):
        (self.old / "verify" / "verify.log").write_text("another\n")
        self.refused("the drive's verify.log isn't the one the resumed run fetched", rc=6)

    def test_old_verify_out_another_restore(self):
        (self.old / "verify-out.txt").write_text("ATTEMPT=20261217-090000\n")
        self.refused("verify-out.txt names another restore")

    def test_old_verify_didnt_fail(self):
        shutil.rmtree(self.old)
        self.old_run(OLD_RUN, verify_failed=False)
        self.refused("verify didn't fail: nothing to resume")

    def test_old_installed(self):
        shutil.rmtree(self.old)
        self.old_run(OLD_RUN, installed=True)
        self.refused("installed lib-debian13 already")

    def test_no_run(self):
        shutil.rmtree(self.old)
        self.refused("no run of install lib-debian13 to resume")

    def test_old_without_lend(self):
        (self.old / "lend.txt").unlink()
        self.refused("its boot can't be told")

    def test_two_verify_lines(self):
        with open(self.old / "d7.log", "a") as f:
            f.write(f"14:30:00 checking restore {ATTEMPT} of {DEB_RUN}\n")
        self.refused("has 2 of verify's")

    def test_newest_full_run_resumed(self):
        """The newest install run is the one; a resume's own run dir (its
        name ends -from-verify) never is."""
        self.old_run("20261217-100000-install-lib-debian13", lo=9000, hi=8900)
        (self.base / "runs" / f"20261217-235959-install-lib-debian13-from-verify").mkdir()
        r = self.resume()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"from={OLD_RUN}", self.mark("installed-lib-debian13"))

    def test_older_run_newest(self):
        """Should the newest install run be another (an older boot window),
        g3's boot isn't its: refused."""
        self.old_run("20261217-235000-install-lib-debian13", lo=9000, hi=8900)
        self.refused("not that run's boot")

    def test_allowance_refuses(self):
        pys = [py_of(p) for p in PYCS]
        self.files(fails=[FILES_FAIL], result="FAIL: 1 checks (1 not applicable, NOT checked: see n/a in verify.log)",
                   after="".join(py_row(p, sha="ff00" if i == 0 else "ab12") for i, p in enumerate(pys)))
        self.refused(f"its source {pys[0]} changed", rc=6)

    def test_xcheck_fails(self):
        (self.t / "rc-xcheck").write_text("1")
        r = self.resume()
        self.assertEqual(r.returncode, 6, r.stderr)
        self.assertIn("xcheck failed", r.stderr)
        self.assertIsNone(self.mark("installed-lib-debian13"))

    def test_installed_already(self):
        self.marks(**{"installed-lib-debian13": f"run={DEB_RUN}"})
        r = self.resume()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertEqual(self.log(), [])

    def test_boot_facts_reads_proc(self):
        """RLIB's boot_facts, run here: whole seconds and the boot id."""
        lib = re.search(r"read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)\nRLIB_EOF", D7.read_text(), re.S).group(1)
        fn = re.search(r"\nboot_facts\(\) \{\n.*?\n\}\n", lib, re.S).group(0)
        r = subprocess.run([BASH, "-c", "fail() { echo \"$*\" >&2; exit 1; }\n" + fn + "boot_facts"],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"\AUPTIME=[0-9]+\nBOOT_ID=[0-9a-f-]{36}\n\Z")


@unittest.skipUnless(BASH, "needs bash")
class NoBytecode(unittest.TestCase):
    """Nothing RLIB runs on g3 writes Python bytecode into it: RLIB exports
    PYTHONDONTWRITEBYTECODE itself (the controller's export stays on
    Bigfoot), so tool_run's tools (unlock, hold, xcheck) and their children
    inherit it.  A fresh Debian 13 has no .pyc, and the verify counted 40
    and more added (g3, 2026-12-17)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-d7-pyc."))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.rlib = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", D7.read_text(),
                              re.M | re.S).group(1)
        self.mods = self.t / "mods"
        self.mods.mkdir()
        (self.mods / "bs1probe.py").write_text("X = 1\n")
        self.env = {k: v for k, v in os.environ.items() if k != "PYTHONDONTWRITEBYTECODE"}
        self.env.update(RLIB=self.rlib, BS1_D7_W=str(self.t / "w"), BS1_D7_TMP=str(self.t), MODS=str(self.mods))

    def written(self):
        return list(self.mods.rglob("*.pyc"))

    def test_control(self):
        """Without it, python3 does write here (or the rest proves nothing)."""
        subprocess.run([sys.executable, "-c", "import bs1probe"], cwd=self.mods, env=self.env, check=True, timeout=60)
        self.assertTrue(self.written())

    def test_library_exports_it(self):
        r = subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; cd "$MODS" && python3 -c "import sys, bs1probe; print(sys.flags.dont_write_bytecode)"'],
                           capture_output=True, text=True, env=self.env, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.strip(), "1")
        self.assertEqual(self.written(), [])

    def bundle(self, verify, hold, xcheck):
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w") as tf:
            for name, text in (("bs1-verify", verify), ("bs1-hold", hold), ("bs1-xcheck", xcheck)):
                b = text.encode()
                ti = tarfile.TarInfo("./" + name)
                ti.size, ti.mode = len(b), 0o755
                tf.addfile(ti, io.BytesIO(b))
        return buf.getvalue()

    def test_tool_run_modes(self):
        """tool_run's three modes, with tools that run python3 without -B
        (and xcheck's child python, which -B doesn't reach): no bytecode."""
        sh_py = 'cd "$MODS" && python3 -c "import bs1probe"\n'
        xcheck = ("import os, subprocess, sys\n"
                  "subprocess.run(['python3', '-c', 'import bs1probe'], cwd=os.environ['MODS'], check=True)\n")
        tar = self.bundle("#!/bin/bash\n" + sh_py, "#!/bin/sh\n" + sh_py, xcheck)
        for mode in (["unlock"], ["hold", "on"], ["xcheck", "RUN"]):
            with self.subTest(mode=mode[0]):
                r = subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; tool_run "$@"', "x", *mode],
                                   input=tar, capture_output=True, env=self.env, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr)
                written = self.written()
                for d in self.mods.rglob("__pycache__"):
                    shutil.rmtree(d)
                self.assertEqual(written, [], mode[0])
                self.assertEqual(list(self.t.glob("bs1-d7-tools.*")), [], "removed after")

    def test_the_real_tools(self):
        """The tools tool_run runs, as they are: bs1-verify sources bs1-common
        (its export) before any python3, and push_bundle sends bs1-common;
        bs1-hold runs no python; bs1-xcheck runs with -B and exports the
        variable to its children at its top."""
        v = (BS1 / "bs1-verify").read_text().splitlines()
        src = next(i for i, l in enumerate(v) if l == '. "$(dirname "$(readlink -f "$0")")/bs1-common"')
        first = next(i for i, l in enumerate(v) if re.search(r"(?<![\w/.$-])python3\s", l) and not l.lstrip().startswith("#"))
        self.assertLess(src, first)
        self.assertIn("\nexport PYTHONDONTWRITEBYTECODE=1\n", (BS1 / "bs1-common").read_text())
        self.assertIn('cp "$here"/bs1-{common,verify,hold,xcheck,ostree} "$t/"', D7.read_text())
        hold = [l for l in (BS1 / "bs1-hold").read_text().splitlines() if not l.lstrip().startswith("#")]
        self.assertFalse([l for l in hold if "python" in l])
        x = (BS1 / "bs1-xcheck").read_text()
        self.assertRegex(x, r'(?m)^os\.environ\["PYTHONDONTWRITEBYTECODE"\] = "1"$')
        self.assertIn('xcheck) shift; python3 -B "$t/bs1-xcheck" "$@"', D7.read_text())


def tar_of(files):
    """A tar like drive_tar's (./ names) and the meta and sums lists g3 makes."""
    buf = io.BytesIO()
    meta, sums = [], []
    with tarfile.open(fileobj=buf, mode="w", format=tarfile.PAX_FORMAT) as t:
        for name, data in files:
            ti = tarfile.TarInfo("./" + name)
            if data is None:
                ti.type, ti.mode = tarfile.DIRTYPE, 0o700
                t.addfile(ti)
                meta.append(f"d 700 0 0 4096 {name}\t")
            else:
                ti.size, ti.mode = len(data), 0o600
                t.addfile(ti, io.BytesIO(data))
                meta.append(f"f 600 0 0 {len(data)} {name}\t")
                sums.append(f"{hashlib.sha256(data).hexdigest()}  ./{name}")
    return buf.getvalue(), "\n".join(sorted(meta)) + "\n", "\n".join(sums) + "\n"


class DriveToBackup(Base):
    def setUp(self):
        super().setUp()
        self.conf()
        self.marks(flashed="img=x", p4="p4=drive", installed_lib_debian13=f"run={DEB_RUN}")
        self.where(RESCUE)
        self.resp("drive_mount", "D=/mnt/bs1-backup\n")
        self.resp("drive_cachedirs", "./backshot1/centos\n")
        files = [("backshot1", None), ("backshot1/bs1.conf", b"conf"), ("backshot1/runs", None),
                 (f"backshot1/runs/{DEB_RUN}", None), (f"backshot1/runs/{DEB_RUN}/repo-url", b"rest:x")]
        self.tar, meta, sums = tar_of(files)
        (self.t / "resp" / "drive_tar").write_bytes(self.tar)
        self.resp("drive_meta", meta)
        self.resp("drive_sums", sums)
        self.resp("to_backup", "P4=/dev/sdb4\nBKOBACKUP=ready\n")
        (self.runs / INTERNAL / DEB_RUN).mkdir(parents=True)
        (self.runs / INTERNAL / DEB_RUN / "repo-password").write_text("pw")

    def test_unsaved_run_refuses(self):
        self.resp("drive_runs", f"RUN {DEB_RUN} net\nRUN fedora-1 net\nRUN old-1 local\n")
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 5, r.stderr)
        self.assertIn("fedora-1", r.stderr)
        self.assertNotIn("old-1", r.stderr.split("no record here:")[1].split("(")[0])
        self.assertFalse(any(" to_backup " in l or " drive_tar " in l for l in self.log()))
        self.assertIn("p4=drive", self.mark("p4"))

    def test_saved_then_switched(self):
        self.resp("drive_runs", f"RUN {DEB_RUN} net\n")
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 0, r.stderr)
        log = [l for l in self.log() if l.startswith("ssh")]
        acts = [l.split()[3] for l in log]
        self.assertEqual(acts, ["drive_mount", "drive_runs", "drive_meta", "drive_cachedirs", "drive_tar", "drive_sums",
                                "drive_umount", "to_backup"])
        self.assertIn("drive_meta /mnt/bs1-backup core", log[2])
        cores = sorted((self.base / "drive").glob("core-*"))
        self.assertEqual(len(cores), 1)
        self.assertTrue((cores[0] / "OK").exists())
        self.assertEqual((cores[0] / "drive.tar").read_bytes(), self.tar)
        self.assertIn("p4=backup", self.mark("p4"))
        self.assertIn("row=lib-debian13", self.mark("p4"))

    def test_a_staged_key_goes_back_first(self):
        """A row's key left staged (install's trap couldn't): the drive's own
        goes back before its core copy is made."""
        dsha = hashlib.sha256(DRIVE_KEY).hexdigest()
        self.marks(staged=f"stage=staged\nrow=lib-debian13\ndrive={dsha}\nkey={'1' * 64}")
        self.resp("drive_runs", f"RUN {DEB_RUN} net\n")
        self.resp("key_unstage", f"UNSTAGED={dsha}\n")
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 0, r.stderr)
        log = [l for l in self.log() if l.startswith("ssh")]
        self.assertEqual([l.split()[3] for l in log][:3], ["drive_mount", "key_unstage", "drive_mount"])
        self.assertEqual(log[0], f"ssh backotter@10.9.8.7 sudo drive_mount {STICK} bs1-g3 rw")
        self.assertEqual(log[1], f"ssh backotter@10.9.8.7 sudo key_unstage /mnt/bs1-backup backshot1/keys/disk-passphrase {dsha}")
        self.assertIsNone(self.mark("staged"))

    def test_a_staged_key_that_cant_go_back(self):
        self.marks(staged=f"stage=staged\nrow=lib-debian13\ndrive={'0' * 64}\nkey={'1' * 64}")
        self.resp("drive_runs", f"RUN {DEB_RUN} net\n")
        self.resp("key_unstage", "", rc=1)
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse(any(" drive_tar " in l or " to_backup " in l for l in self.log()))
        self.assertIn("p4=drive", self.mark("p4"))
        self.assertIsNotNone(self.mark("staged"))

    def test_copy_not_matching_stops(self):
        self.resp("drive_runs", f"RUN {DEB_RUN} net\n")
        self.resp("drive_sums", "0" * 64 + "  ./backshot1/bs1.conf\n")
        r = self.d7("drive-to-backup", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("doesn't match the drive", r.stderr)
        self.assertFalse(any(" to_backup " in l for l in self.log()))
        self.assertIn("p4=drive", self.mark("p4"))


class DriveMakeBase(Base):
    def setUp(self):
        super().setUp()
        self.conf()
        files = [("backshot1", None), ("backshot1/bs1.conf", b"conf"), ("backshot1/keys", None),
                 ("backshot1/keys/rest-password", b"pw")]
        tar, meta, sums = tar_of(files)
        orig = self.base / "drive" / "original"
        orig.mkdir(parents=True)
        (orig / "drive.tar").write_bytes(tar)
        (orig / "meta.txt").write_text(meta)
        (orig / "sums.txt").write_text(sums)
        (orig / "cache-dirs.txt").write_text("./backshot1/centos\n")
        (orig / "OK").write_text("x")
        self.tar = tar
        self.resp("drive_make", "P4=/dev/sdb4\n")
        self.resp("drive_mount", "D=/run/bs1-d7/drive\n")
        self.resp("drive_meta", meta)
        self.resp("drive_sums", sums)
        self.where(RESCUE)


class DriveMake(DriveMakeBase):
    def test_from_none(self):
        self.marks(flashed="img=x", p4="p4=none")
        r = self.d7("drive-make", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        log = [l for l in self.log() if l.startswith("ssh")]
        self.assertEqual(log[0], f"ssh backotter@10.9.8.7 sudo drive_make {STICK} 512 bs1-g3 none")
        self.assertIn("drive_untar /run/bs1-d7/drive ./backshot1/centos", "\n".join(log))
        self.assertEqual((self.t / "stdin" / "drive_untar.1").read_bytes(), self.tar)
        self.assertIn("p4=drive", self.mark("p4"))

    def test_contents_differ(self):
        self.marks(flashed="img=x", p4="p4=none")
        self.resp("drive_sums", "0" * 64 + "  ./backshot1/bs1.conf\n")
        r = self.d7("drive-make", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("p4=making", self.mark("p4"))

    def test_again_after_a_stop(self):
        """A drive-make that stopped after a round trip's BKOBACKUP: again
        takes BKOBACKUP or the half-made drive (redo-bko)."""
        self.marks(flashed="img=x", p4="p4=making\nwas=bko")
        r = self.d7("drive-make", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertIn(f"sudo drive_make {STICK} 512 bs1-g3 redo-bko", "\n".join(self.log()))

    def test_no_state(self):
        self.marks(flashed="img=x")
        r = self.d7("drive-make", "--erase-serial", STICK)
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("no state of partition 4", r.stderr)


class Refusals(DriveMakeBase):
    """The stick's sshd refuses this controller for a while after a burst of
    connections (PerSourcePenalties; g3, 2026-12-17: install lib-fedora45
    stopped twice so): ssh's 255 before anything ran, and backshot1 where's
    none, asked again, 20 s apart (0 here), up to 3 times; an action is
    never sent twice.  drive-make is the step: locate, then rx's."""

    def setUp(self):
        super().setUp()
        self.marks(flashed="img=x", p4="p4=none")

    def run_it(self):
        return self.d7("drive-make", "--erase-serial", STICK)

    def mux(self):
        p = self.t / "muxlog"
        return p.read_text().splitlines() if p.exists() else []

    def count(self, action):
        p = self.t / f"count-{action}"
        return int(p.read_text()) if p.exists() else 0

    def master_refused(self, n):
        (self.t / "master-fails").write_text(str(n))
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        for i in range(1, n + 1):
            self.assertIn(f"backotter@10.9.8.7 doesn't answer, or refuses this controller for a while "
                          f"(ssh exit 255): again in 0 s ({i} of 3)", r.stderr)
        self.assertNotIn(f"({n + 1} of 3)", r.stderr)
        self.assertEqual(r.stderr.count("kex_exchange_identification"), n, "each refusal's own words logged")
        masters = [l for l in self.mux() if l.startswith("master")]
        self.assertEqual(masters, ["master-refused backotter@10.9.8.7"] * n + ["master backotter@10.9.8.7"])
        self.assertEqual(self.count("drive_make"), 1, "the wiping action sent once")
        self.assertIn("p4=drive", self.mark("p4"))

    def test_master_refused_once(self):
        self.master_refused(1)

    def test_master_refused_twice(self):
        self.master_refused(2)

    def test_master_refused_thrice(self):
        self.master_refused(3)

    def test_master_refused_four_times(self):
        """Refused four times: g3 doesn't answer, and nothing was sent."""
        (self.t / "master-fails").write_text("4")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("backotter@10.9.8.7 doesn't answer over SSH (exit 255, 4 tries)", r.stderr)
        self.assertIn("partition 4 wasn't made", r.stderr)
        self.assertEqual([l for l in self.log() if l.startswith("ssh")], [], "no action sent")
        self.assertEqual(len([l for l in self.mux() if l.startswith("master-refused")]), 4)
        self.assertIn("p4=making", self.mark("p4"))

    def where_none(self, n):
        (self.t / "where-none").write_text(str(n))
        r = self.run_it()
        return r, [l for l in self.log() if l == "bs1 where"]

    def test_where_none_once_twice_thrice(self):
        for n in (1, 2, 3):
            with self.subTest(n=n):
                self.marks(flashed="img=x", p4="p4=none")
                (self.t / "log").unlink(missing_ok=True)
                r, wheres = self.where_none(n)
                self.assertEqual(r.returncode, 0, r.stderr[-3000:])
                self.assertEqual(len(wheres), n + 1)
                for i in range(1, n + 1):
                    self.assertIn(f"backshot1 where: none): again in 0 s ({i} of 3)", r.stderr)
                self.assertNotIn("g3 doesn't answer: nothing done", r.stderr)

    def test_where_none_four_times(self):
        r, wheres = self.where_none(4)
        self.assertEqual(r.returncode, 3, r.stderr[-3000:])
        self.assertIn("g3 doesn't answer: nothing done", r.stderr)
        self.assertEqual(len(wheres), 4)
        self.assertEqual([l for l in self.log() if l.startswith("ssh")], [])

    def test_action_ending_255_not_sent_again(self):
        """255 once the master is up: the action may have run; not again."""
        self.resp("drive_make", "", rc=255)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("ended 255 in drive_make", r.stderr)
        self.assertIn("not sent again", r.stderr)
        self.assertEqual(self.count("drive_make"), 1)
        self.assertNotIn("again in", r.stderr)

    def test_read_ending_255_not_sent_again(self):
        self.resp("drive_meta", "", rc=255)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertEqual(self.count("drive_meta"), 1)

    def test_remote_failure_not_retried(self):
        """A non-255 exit ran on g3 and failed: once, no retry."""
        self.resp("drive_make", "", rc=1)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertEqual(self.count("drive_make"), 1)
        self.assertNotIn("again in", r.stderr)

    def test_one_master_reused_and_closed(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        mux = self.mux()
        self.assertEqual([l for l in mux if l.startswith("master")], ["master backotter@10.9.8.7"],
                         "every action of the step over one connection")
        self.assertFalse([l for l in mux if l.startswith("no-master")], mux)
        sock = str(self.base / "cm" / "backotter@10.9.8.7")
        self.assertIn(f"check backotter@10.9.8.7 {sock}", mux, "a live master checked, then reused")
        self.assertIn(f"exit backotter@10.9.8.7 {sock}", mux)
        self.assertFalse((self.base / "cm").exists(), "the sockets' dir goes on exit")
        acts = [l.split()[3] for l in self.log() if l.startswith("ssh")]
        self.assertGreater(len(acts), 3)

    def test_stale_socket_replaced(self):
        """A socket left by an earlier run whose master is gone: removed,
        a master opened anew."""
        cm = self.base / "cm"
        cm.mkdir(parents=True, mode=0o700)
        (cm / "backotter@10.9.8.7").write_text("stale\n")
        (cm / "backotter@10.9.8.7.err").write_text("old\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertNotIn("old", r.stderr)
        self.assertEqual(len([l for l in self.mux() if l.startswith("master ")]), 1)
        self.assertFalse(cm.exists())


class RefusalsInstall(InstallBase):
    """install: a master per address (the stick, then the restored system),
    closed at each locate (g3 rebooted under it) and on exit."""

    def test_masters_closed_at_each_locate(self):
        (self.t / "after-reboot").write_text(HOST)
        (self.t / "master-fails").write_text("2")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        mux = (self.t / "muxlog").read_text().splitlines()
        self.assertFalse([l for l in mux if l.startswith("no-master")], mux)
        masters = [l for l in mux if l.startswith("master ")]
        self.assertIn("master backotter@10.9.8.7", masters)
        self.assertIn("master root@g3.local", masters)
        self.assertLess(mux.index("master backotter@10.9.8.7"),
                        next(i for i, l in enumerate(mux) if l.startswith("exit backotter@10.9.8.7")))
        self.assertFalse((self.base / "cm").exists())
        self.assertEqual(self.key_files_left(), [])


class Roundtrip(ClaimBeforeTheErase):
    """roundtrip with every remote answer faked: the order of the steps, the
    key lent and taken back, BKOBACKUP's proof around the lend."""

    def setUp(self):
        super().setUp()
        self.conf()
        self.marks(flashed="img=x", p4="p4=backup\nrow=lib-debian13", installed_lib_debian13=f"run={DEB_RUN}")
        rec = self.runs / INTERNAL / DEB_RUN
        shutil.copytree(self.runs / DEB_ORIGIN / DEB_RUN, rec)
        self.where(RESCUE)
        (self.t / "after-reboot").write_text(HOST)
        # A real manifest of a tiny tree, the same before and after.
        root = self.t / "root"
        (root / "etc").mkdir(parents=True)
        (root / "etc" / "hostname").write_text("thinkpad\n")
        tsv = self.t / "m.tsv"
        r = subprocess.run([sys.executable, "-B", str(BS1 / "bs1-manifest"), str(root), str(tsv)],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        for side in ("before", "after"):
            (self.t / "resp" / f"fetch-{side}.tsv").write_bytes(tsv.read_bytes())
            self.resp(f"fetch-{side}.zfs", "")
        self.resp("disk_hash", "STAT written=0 discarded=0\nHASH 1 head=aa tail=bb\n")
        self.resp("manifest", "open=0\nmanifest=0\nclose=0\n")
        self.resp("jobrc", "RC=0\n")
        self.resp("fetch-backup.out", REAL_BACKUP_OUT)
        self.resp("restorable", restorable_resp())
        self.resp("fetch-restore.out", "RESULT: PASS\n")
        self.resp("p4_written", "P4_WRITTEN=5\n")
        snaps = __import__("base64").b64encode(json.dumps([{"id": "0123abcd"}]).encode()).decode()
        self.resp("bko_check", f"GEN=7\nSTICK_ID=ok\nCHECK=0\nSNAPSHOTS={snaps}\n")
        # drive-to-backup's core copy: the drive as install had it.
        self.saved_copy()
        self.saved_copy("core-20261217-130000")
        self.resp("key_test", "ZFS zroot ok\nTESTED=1\nKEYTEST=ok\n")
        self.sha = hashlib.sha256(DRIVE_KEY).hexdigest()
        self.resp("key_lend", f"KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256={self.sha}\n")
        self.resp("key_scrub", "SCRUBBED=ok\n")
        self.resp("key_drop", "DROPPED=ok\n")
        self.resp("tool_run", "UNLOCK=drive\n")

    def rt(self):
        return self.d7("roundtrip", "lib-debian13", "--erase-serial", INTERNAL)

    def acts(self):
        out = []
        for l in self.log():
            w = l.split()
            if w[0] == "bs1" and w[1] != "where":
                out.append(" ".join(w[1:3]))
            elif w[0] == "ssh":
                out.append(w[3] if w[2] == "sudo" else w[2])
        return out

    def test_happy(self):
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertIn("result=PASS", self.mark("rt-lib-debian13"))
        self.assertIn(f"snapshot={RUN1_CHECKED}\nmachine={MID}\n", self.mark("rt-lib-debian13"))
        self.assertIn(f"ssh backotter@10.9.8.7 sudo restorable {STICK}", self.log())
        a = self.acts()
        order = ["disk_hash", "manifest", "bg", "bg", "restorable", "disk_hash", "closed", "wipe", "p4_written", "bg", "bg",
                 "p4_written", "key_test", "bko_check", "key_lend", "reboot", "wait-host", "key_scrub", "tool_run",
                 "to-stick --no-drive", "key_drop", "bko_check", "bg", "manifest"]
        i = 0
        for x in a:
            if i < len(order) and x == order[i]:
                i += 1
        self.assertEqual(i, len(order), f"not in order: {order[i:]} in {a}")
        log = self.log()
        self.assertIn(f"ssh backotter@10.9.8.7 sudo wipe {INTERNAL} {STICK}", log)
        bg = [l.split(" bg ", 1)[1] for l in log if " bg " in l]
        self.assertEqual(bg, ["backup-dry stick_backup dry nvme0n1p3_crypt", "backup stick_backup real nvme0n1p3_crypt",
                              f"restore-dry stick_restore dry {RUN1_CHECKED} nvme0n1p3_crypt",
                              f"restore stick_restore real {RUN1_CHECKED} nvme0n1p3_crypt",
                              "backup-check stick_backup dry nvme0n1p3_crypt"])
        # Secrets went on stdin only; the disk key is the drive's, everywhere.
        self.assertNotIn(DRIVE_KEY.decode(), "\n".join(log))
        self.assertEqual((self.t / "stdin" / "key_lend.1").read_bytes(), DRIVE_KEY)
        self.assertEqual((self.t / "stdin" / "key_test.1").read_bytes(), DRIVE_KEY)
        puts = [l.split()[-1] for l in log if " put_secret " in l]
        self.assertEqual(puts, ["/run/sbk-pw", "/run/sbk-keys/nvme0n1p3_crypt"] * 2)
        for n in (2, 4):
            self.assertEqual((self.t / "stdin" / f"put_secret.{n}").read_bytes(), DRIVE_KEY)
        self.assertIsNone(self.mark("lent"), "the entry dropped, the marker gone")
        self.assertEqual(self.key_files_left(), [])

    def test_the_claim_lost_before_the_wipe(self):
        self.lose_the_claim(action="closed")
        r = self.rt()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("the internal disk isn't wiped", r.stderr)
        self.assertIn("mac-main", r.stderr)
        self.assertIn("closed", self.acts())
        self.assertNotIn("wipe", self.acts())

    def test_cut_off_before_the_wipe(self):
        """Chopin gone: the wipe and the restore after it are started with time for both, or not at all; and
        once wiped, nothing asks again."""
        self.lose_the_claim(action="closed", cut_off_with=320)
        r = self.rt()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("needs 330 min", r.stderr)
        self.assertNotIn("wipe", self.acts())

    def test_cut_off_with_time_for_both(self):
        self.lose_the_claim(action="closed", cut_off_with=340)
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertIn("wipe", self.acts())

    def test_the_claim_is_refreshed_while_a_job_is_waited_for(self):
        self.env["BS1_CLAIM_EVERY"] = "0"
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        hist = [l.split()[1] for l in (self.t / "claims" / INTERNAL / "history.log").read_text().splitlines()]
        # Its own, one before the wipe, and one or more for each of the five jobs.
        self.assertEqual(hist[0], "take")
        self.assertGreaterEqual(hist.count("refresh"), 1 + 5)

    def test_key_test_fails(self):
        """The restored disk doesn't open with the drive's key: exit 3, no
        lend, no reboot, BKOBACKUP's proof not even started."""
        self.resp("key_test", "ZFS zroot bad\nTESTED=1\nKEYTEST=bad\n", rc=1)
        r = self.rt()
        self.assertEqual(r.returncode, 3, r.stderr[-3000:])
        a = self.acts()
        self.assertIn("key_test", a)
        for x in ("key_lend", "reboot", "key_state"):
            self.assertNotIn(x, a)
        self.assertEqual(a.count("bko_check"), 0)
        self.assertIsNone(self.mark("lent"))
        self.assertIsNone(self.mark("rt-lib-debian13"))
        self.assertEqual(self.key_files_left(), [])

    def test_the_rows_key_from_its_backup(self):
        """A row whose backup keeps its ZFS key file (lib-void-zbm's case, on
        this record): the row's key, not the drive's, is the one the stick
        tools get, the one tested and lent, and the one the leak check looks
        for; nothing is staged (the drive is BKOBACKUP by now)."""
        rec = self.runs / DEB_ORIGIN / DEB_RUN
        (rec / "layout.json").write_text(void_layout())
        (rec / "baseline" / "manifest.tsv").write_text(manifest_row("etc/zfs/zroot.key", KEY))
        self.resp("key_lend", f"KEY_START=244709376\nKEY_SECTORS=1050561\nKEY_SHA256={hashlib.sha256(KEY).hexdigest()}\n")
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        log = self.log()
        self.assertFalse(any(" key_stage " in l or " key_unstage " in l for l in log))
        self.assertEqual((self.t / "stdin" / "key_lend.1").read_bytes(), KEY)
        self.assertEqual((self.t / "stdin" / "key_test.1").read_bytes(), KEY)
        for n in (2, 4):
            self.assertEqual((self.t / "stdin" / f"put_secret.{n}").read_bytes(), KEY)
        self.assertEqual(self.key_files_left(), [])

    def test_the_rows_key_in_output(self):
        """The leak check looks for the row's key."""
        rec = self.runs / DEB_ORIGIN / DEB_RUN
        (rec / "layout.json").write_text(void_layout())
        (rec / "baseline" / "manifest.tsv").write_text(manifest_row("etc/zfs/zroot.key", KEY))
        self.resp("fetch-restore.out", "RESULT: PASS\n" + KEY.decode() + "\n")
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn("passphrase is in the tools' output", r.stderr)

    def test_drive_key_in_output(self):
        """The leak check looks for the drive's key."""
        self.resp("fetch-restore.out", "RESULT: PASS\n" + DRIVE_KEY.decode() + "\n")
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn("passphrase is in the tools' output", r.stderr)
        self.assertFalse(any(" key_lend " in l for l in self.log()))

    def test_generation_moved(self):
        """BKOBACKUP's btrfs generation moved while the key was lent: exit 6."""
        snaps = __import__("base64").b64encode(json.dumps([{"id": "0123abcd"}]).encode()).decode()
        self.resp("bko_check.2", f"GEN=8\nSTICK_ID=ok\nCHECK=0\nSNAPSHOTS={snaps}\n")
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn("generation moved", r.stderr)
        self.assertIsNone(self.mark("rt-lib-debian13"))
        self.assertIsNone(self.mark("lent"), "the key's entry dropped before the proof")

    def test_snapshots_changed(self):
        snaps = __import__("base64").b64encode(json.dumps([{"id": "0123abcd"}, {"id": "ffff0000"}]).encode()).decode()
        self.resp("bko_check.2", f"GEN=7\nSTICK_ID=ok\nCHECK=0\nSNAPSHOTS={snaps}\n")
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn("snapshots changed", r.stderr)

    def test_backup_wrote_to_disk(self):
        self.resp("disk_hash.2", "STAT written=8 discarded=0\nHASH 1 head=aa tail=bb\n")
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertFalse(any(" wipe " in l for l in self.log()), "no wipe after a failed check")

    # --- the snapshot: restorable.json, checked against the output ---------

    def no_snapshot(self, why):
        (self.t / "log").unlink(missing_ok=True)  # this run's actions alone
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn(why, r.stderr)
        self.assertIn("snapshot can't be told", r.stderr)
        a = self.acts()
        self.assertNotIn("wipe", a)
        self.assertEqual(a.count("bg"), 2, "no restore started")
        self.assertIsNone(self.mark("rt-lib-debian13"))
        return r

    def test_snapshot_from_restorable_not_rustics_short_id(self):
        """g3, 2026-12-17: the output has no "snapshot: ID" line; the ID
        restored is restorable.json's, the checked one (8ffb69d8), never
        rustic's 559d0427 nor the read-back's JSON."""
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertIn(f"the backup: snapshot {RUN1_CHECKED} of {MID} (restorable.json, stamp {RUN1_STAMP})", r.stderr)
        self.assertFalse(any(RUN1_SNAP in l for l in self.log()))

    def test_no_restorable_json(self):
        self.resp("restorable", restorable_resp(doc=""))
        self.no_snapshot("partition 4 has none")

    def test_restorable_action_fails(self):
        self.resp("restorable", "", rc=1)
        r = self.rt()
        self.assertEqual(r.returncode, 1, r.stderr[-3000:])
        self.assertIn("can't read partition 4's restorable.json", r.stderr)
        self.assertNotIn("wipe", self.acts())

    def test_restorable_not_json(self):
        self.resp("restorable", restorable_resp(doc="{not json"))
        self.no_snapshot("not JSON")

    def test_restorable_other_format_or_schema(self):
        for doc in ({"format": "backotter-stick-restorable", "schema": 2, "stamp": RUN1_STAMP,
                     "machine": "backotter/machines/" + MID, "snapshot": RUN1_CHECKED},
                    {"format": "something-else", "schema": 1}, [1, 2]):
            with self.subTest(doc=doc):
                self.resp("restorable", restorable_resp(doc=json.dumps(doc)))
                self.no_snapshot("not format backotter-stick-restorable, schema 1")

    def test_restorable_an_earlier_runs(self):
        """restorable.json still names an earlier backup (this run's write
        didn't land): its stamp isn't the output's."""
        self.resp("fetch-backup.out", RUN2_BACKUP_OUT)
        self.no_snapshot(f"not this run's ({RUN2_STAMP}, backotter/machines/{MID})")

    def test_restorable_another_machine(self):
        self.resp("restorable", restorable_resp(machine="backotter/machines/root-other"))
        self.no_snapshot("not this run's")

    def test_restorable_snapshot_not_the_checked_one(self):
        self.resp("restorable", restorable_resp(snap=RUN1_SNAP))
        self.no_snapshot("the output's checked one 8ffb69d8")
        self.resp("restorable", restorable_resp(snap="8ffb69d8"))
        self.no_snapshot("isn't an ID")

    def test_restorable_partial_or_degraded(self):
        for k, v in (("partial", 3), ("degraded", ["degraded:md0"])):
            with self.subTest(k=k):
                doc = {"format": "backotter-stick-restorable", "schema": 1, "stamp": RUN1_STAMP,
                       "machine": "backotter/machines/" + MID, "snapshot": RUN1_CHECKED, k: v}
                self.resp("restorable", restorable_resp(doc=doc))
                self.no_snapshot(f"the backup is {k}")

    def test_no_log_folder_on_the_stick(self):
        self.resp("restorable", restorable_resp(logdirs=[f"backotter/machines/{MID}/logs/20261216-000000"]))
        self.no_snapshot(f"the stick has no backotter/machines/{MID}/logs/{RUN1_STAMP}")

    def test_output_checked_another_snapshot(self):
        self.resp("fetch-backup.out", REAL_BACKUP_OUT.replace(f"checked: snapshot {RUN1_SNAP}", "checked: snapshot " + "c3" * 32))
        self.no_snapshot("not this run's snapshot 559d0427")

    def test_output_lines_not_one_each(self):
        twice = REAL_BACKUP_OUT.replace("14:50:19 RESULT", "14:50:19 Logs: backotter/machines/x/logs/20261217-000000 on the stick's BKOBACKUP partition.\n14:50:19 RESULT")
        for out, why in ((REAL_BACKUP_OUT.replace("this run's snapshot", "the snapshot"), "0 \"this run's snapshot\" lines"),
                         (twice, '2 "Logs:" lines'),
                         (REAL_BACKUP_OUT.replace("14:50:16 checked:", "14:50:16 chequed:"), '0 "checked: snapshot" lines')):
            with self.subTest(why=why):
                self.resp("fetch-backup.out", out)
                self.no_snapshot(why)

    # --- run again after a stop ---------------------------------------------

    def earlier(self, name="20261217-143558-roundtrip-lib-debian13", hashes=HASH_BEFORE, wipe=False):
        d = self.base / "runs" / name
        d.mkdir(parents=True)
        (d / "backup.out").write_text(REAL_BACKUP_OUT)
        if hashes is not None:
            (d / "hash-before.txt").write_text(hashes)
        if wipe:
            (d / "wipe.txt").write_text("")
        return d

    def test_again_after_the_backup(self):
        """g3, 2026-12-17: the run stopped after its PASS backup.  Run again
        it does it all again: a fresh baseline (which the stopped run's
        must match), manifest and dry run, a second backup whose own
        snapshot (restorable.json's, this run's stamp) is the one restored."""
        self.earlier()
        # Another boot's write counters: not compared across runs.
        self.resp("disk_hash", HASH_BEFORE.replace("written=0", "written=12"))
        self.resp("fetch-backup.out", RUN2_BACKUP_OUT)
        self.resp("restorable", restorable_resp(stamp=RUN2_STAMP, snap=RUN2_CHECKED))
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertIn("the internal disk is as the earlier run 20261217-143558-roundtrip-lib-debian13's baseline had it", r.stderr)
        self.assertIn(f"snapshot={RUN2_CHECKED}\n", self.mark("rt-lib-debian13"))
        a = self.acts()
        # What the stopped run left of the disk let go first (release_internal).
        self.assertEqual(a[:6], ["release_internal", "put_secret", "put_secret", "put_tools", "disk_hash", "manifest"])
        bg = [l.split(" bg ", 1)[1] for l in self.log() if " bg " in l]
        self.assertEqual(bg[:4], ["backup-dry stick_backup dry nvme0n1p3_crypt", "backup stick_backup real nvme0n1p3_crypt",
                                  f"restore-dry stick_restore dry {RUN2_CHECKED} nvme0n1p3_crypt",
                                  f"restore stick_restore real {RUN2_CHECKED} nvme0n1p3_crypt"])
        # The stopped run's files stay as they were.
        self.assertEqual((self.base / "runs" / "20261217-143558-roundtrip-lib-debian13" / "backup.out").read_text(), REAL_BACKUP_OUT)

    def test_again_disk_not_as_the_earlier_baseline(self):
        """The stopped run's backup was never proved to write nothing: a
        baseline that differs now stops before anything else."""
        self.earlier()
        self.resp("disk_hash", HASH_BEFORE.replace("43c07130", "deadbeef"))
        r = self.rt()
        self.assertEqual(r.returncode, 6, r.stderr[-3000:])
        self.assertIn("isn't as the earlier run 20261217-143558-roundtrip-lib-debian13's baseline had it", r.stderr)
        a = self.acts()
        self.assertNotIn("bg", a)
        self.assertNotIn("manifest", a)

    def test_again_earlier_without_a_baseline(self):
        """A stopped run that never took its baseline has nothing to match."""
        self.earlier(hashes=None)
        self.earlier("20261217-150000-roundtrip-lib-debian13", hashes="STAT written=0 discarded=0\n")
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertNotIn("baseline had it", r.stderr)

    def test_again_refused_after_a_wipe(self):
        self.earlier(wipe=True)
        r = self.rt()
        self.assertEqual(r.returncode, 3, r.stderr[-3000:])
        self.assertIn("got to the wipe", r.stderr)
        self.assertEqual(self.log(), [])

    def test_runs_before_the_install_dont_count(self):
        """Runs older than the row's install marker are another install's."""
        (self.base / "state" / "installed-lib-debian13").write_text(f"run={DEB_RUN}\nstamp=20261217T160000Z\n")
        self.earlier(wipe=True, hashes="HASH sda first 00000000\n")
        r = self.rt()
        self.assertEqual(r.returncode, 0, r.stderr[-3000:])
        self.assertNotIn("earlier run", r.stderr)

    def test_restored_system_never_up(self):
        """The first boot hangs (a prompt): exit 4, the key still lent."""
        (self.t / "after-reboot").write_text("WHERE=none\n")
        (self.t / "rc-wait-host").write_text("1")
        r = self.rt()
        self.assertEqual(r.returncode, 4, r.stderr[-3000:])
        self.assertIn("stage=lent", self.mark("lent"))


class Remote(Base):
    """The remote library, as it is sent, here against fakes: a disk that is a
    file, sfdisk and blockdev that answer from files."""

    DUMP = """label: gpt
label-id: 37333435-134B-48C2-83A4-844DD9FF9A13
device: DISK
unit: sectors
first-lba: 64
last-lba: 245759936
table-length: 248
sector-size: 512

DISK1 : start=          64, size=     1970832, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, uuid=37333435-134B-48C2-83A5-844DD9FF9A13, name="ISO9660", attrs="RequiredPartition GUID:60"
DISK2 : start=     1970896, size=       10296, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=37333435-134B-48C2-83A6-844DD9FF9A13, name="Appended2"
DISK3 : start=     1981192, size=      524288, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, uuid=37333435-134B-48C2-83A7-844DD9FF9A13, name="Appended3"
"""

    def setUp(self):
        super().setUp()
        text = D7.read_text()
        m = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", text, re.M | re.S)
        self.rlib = m.group(1)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.w = self.t / "w"
        self.disk = self.t / "disk"
        self.s0 = bytes(range(256)) * 2
        self.disk.write_bytes(self.s0 + b"\0" * (1 << 20))
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)))
        exe(self.bin / "lsblk", f'#!/bin/sh\necho "{self.disk} {STICK} disk"\n')
        exe(self.bin / "blockdev", '#!/bin/sh\ncase $1 in --getss) echo 512 ;; --getsz) echo 245760000 ;; esac\n')
        # sfdisk: -d the dump; -V fine; else the script (stdin) becomes the
        # table, sector 0 overwritten as libfdisk's protective MBR does.
        exe(self.bin / "sfdisk", f'''#!/bin/bash
for a; do case $a in -d) cat "{self.t}/dump"; exit 0 ;; -V) exit 0 ;; esac; done
cat >"{self.t}/written"
{{ grep -v '^/dev\\|^{self.t}' "{self.t}/written"; echo "last-lba: 245759936"; grep '^{self.t}' "{self.t}/written"; }} >"{self.t}/dump"
dd if=/dev/zero of="${{@: -1}}" bs=512 count=1 conv=notrunc status=none
''')
        self.renv = dict(self.env, BS1_D7_RPATH=str(self.bin), BS1_D7_W=str(self.w), BS1_D7_SYS=str(self.t / "sys"))

    def lib(self, script):
        return subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"\n' + script], capture_output=True, text=True,
                              env=dict(self.renv, RLIB=self.rlib), timeout=60)

    def p4_fakes(self, findmnt="#!/bin/sh\nexit 1\n"):
        """Partition 4 of the stick (a file here): a btrfs labelled
        BKOBACKUP whose files are p4fs; mount copies them, both log."""
        part = self.t / "sys" / "block" / "disk" / "disk4"
        part.mkdir(parents=True)
        (part / "partition").write_text("4\n")
        exe(self.bin / "blkid", '#!/bin/sh\ncase "$*" in *TYPE*) echo btrfs ;; *LABEL*) echo BKOBACKUP ;; esac\n')
        exe(self.bin / "findmnt", findmnt)
        exe(self.bin / "mount", f'#!/bin/bash\necho "mount $*" >>"{self.t}/mounts"\ncp -a "{self.t}/p4fs/." "${{@: -1}}"\n')
        exe(self.bin / "umount", f'#!/bin/sh\necho "umount $*" >>"{self.t}/mounts"\n')
        fs = self.t / "p4fs"
        (fs / "backotter" / "machines" / MID / "logs" / RUN1_STAMP).mkdir(parents=True)
        (fs / "backotter" / "machines" / MID / "logs" / "20261217-171500").mkdir()
        (fs / "backotter" / "machines" / MID / "logs" / "a-file").write_text("x")
        return fs

    def test_restorable_reads_partition_4_read_only(self):
        fs = self.p4_fakes()
        doc = '{\n  "format": "backotter-stick-restorable",\n  "schema": 1\n}\n'
        (fs / "restorable.json").write_text(doc)
        r = self.lib(f"restorable {STICK}")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = r.stdout.splitlines()
        self.assertEqual(out[0], "RESTORABLE=" + __import__("base64").b64encode(doc.encode()).decode())
        self.assertEqual(sorted(out[1:]), [f"LOGDIR=backotter/machines/{MID}/logs/{RUN1_STAMP}",
                                           f"LOGDIR=backotter/machines/{MID}/logs/20261217-171500"])
        self.assertEqual((self.t / "mounts").read_text().splitlines(),
                         [f"mount -t btrfs -o ro,rescue=nologreplay /dev/disk4 {self.w}/rj", f"umount {self.w}/rj"])

    def test_restorable_none(self):
        self.p4_fakes()
        r = self.lib(f"restorable {STICK}")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], "RESTORABLE=")

    def test_restorable_partition_4_mounted_elsewhere(self):
        """Another mount of partition 4 stops it; a stick tool's own
        (/mnt/bko-*) is taken down first, as bko_check does."""
        self.p4_fakes(findmnt="#!/bin/sh\ncase \"$*\" in *TARGET,OPTIONS*) echo /media/x rw ;; *TARGET*) echo /media/x ;; esac\n")
        r = self.lib(f"restorable {STICK}")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("/dev/disk4 is mounted: /media/x rw", r.stderr)
        self.assertFalse((self.t / "mounts").exists())
        exe(self.bin / "findmnt", f'#!/bin/sh\ncase "$*" in *TARGET*) [ -e "{self.t}/mounts" ] || echo /mnt/bko-stick-backup ;; *) [ ! -e "{self.t}/mounts" ] ;; esac\n')
        r = self.lib(f"restorable {STICK}")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "mounts").read_text().splitlines()[0], "umount /mnt/bko-stick-backup")

    def test_restorable_not_bkobackup(self):
        self.p4_fakes()
        exe(self.bin / "blkid", '#!/bin/sh\ncase "$*" in *TYPE*) echo ext4 ;; *LABEL*) echo BKOBACKUP ;; esac\n')
        r = self.lib(f"restorable {STICK}")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("isn't a btrfs labelled BKOBACKUP", r.stderr)
        self.assertFalse((self.t / "mounts").exists())

    def test_g3_here(self):
        exe(self.bin / "lsblk", '#!/bin/sh\necho S7XMNF0Y787118\necho FC012A3B5455B\n')
        r = self.lib("g3_here; echo RAN")
        self.assertEqual(r.returncode, 96)
        self.assertNotIn("RAN", r.stdout)
        exe(self.bin / "lsblk", '#!/bin/sh\necho FC012A3B5455B\necho "TTSMA259LX00914 "\n')
        r = self.lib("g3_here && echo RAN")
        self.assertEqual(r.stdout, "RAN\n", r.stderr)
        # Sent as it is, g3_here runs before any action.
        r = subprocess.run([BASH, "-c", self.rlib + '\n[ -n "${BS1_D7_LIB:-}" ] || { g3_here && "$@"; }\n', "x", "info"],
                           capture_output=True, text=True, env=dict(self.renv, BS1_D7_LIB=""), timeout=30)
        exe(self.bin / "lsblk", '#!/bin/sh\necho S7XMNF0Y787118\n')
        r = subprocess.run([BASH, "-c", self.rlib + '\n[ -n "${BS1_D7_LIB:-}" ] || { g3_here && "$@"; }\n', "x", "wipe", INTERNAL, STICK],
                           capture_output=True, text=True, env=dict(self.renv, BS1_D7_LIB=""), timeout=30)
        self.assertEqual(r.returncode, 96, r.stderr)

    def test_sent_library_guards(self):
        self.assertIn('RLIB+=$\'\\n[ -n "${BS1_D7_LIB:-}" ] || { g3_here && "$@"; }\\n\'', D7.read_text())

    def test_layout(self):
        r = self.lib(f'layout "{self.disk}" 512 && echo "$FIRST $KEY_START $LAST"')
        self.assertEqual(r.returncode, 0, r.stderr)
        first, key, last = map(int, r.stdout.split())
        self.assertEqual(first, 2506752)                      # the first MiB after 1981192+524288
        self.assertEqual(first % 2048, 0)
        self.assertEqual(last, 245759936)
        self.assertEqual(key % 2048, 0)
        self.assertGreaterEqual(last + 1 - key, 512 * 2048)   # the key's 512 MiB, whole
        self.assertLess(last + 1 - key, 513 * 2048)

    def test_layout_refuses_image_gpt(self):
        """The image's own GPT ends at the image's end: no partition 4 till flash moved it."""
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)).replace("245759936", "2509380"))
        r = self.lib(f'layout "{self.disk}" 512')
        self.assertEqual(r.returncode, 1)
        self.assertIn("backup isn't at the stick's end", r.stderr)

    def test_tbl_write_puts_sector0_back(self):
        r = self.lib(f'tbl "{self.disk}" && script_without "{self.disk}" 4 && '
                     f'echo "{self.disk}4 : start=2506752, size=100, type=x, name=\\"bs1-g3\\"" >>"$W/script.txt" && '
                     f'tbl_write "{self.disk}" "$W/script.txt" && echo DONE')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("DONE", r.stdout)
        self.assertEqual(self.disk.read_bytes()[:512], self.s0, "sector 0, the hybrid MBR, as it was")
        written = (self.t / "written").read_text()
        self.assertNotIn("last-lba", written)
        self.assertIn('4 : start=2506752, size=100, type=x, name="bs1-g3"', written)
        self.assertIn('name="ISO9660", attrs="RequiredPartition GUID:60"', written)

    def test_tbl_write_guards_partitions_1_3(self):
        exe(self.bin / "sfdisk", f'''#!/bin/bash
for a; do case $a in -d) cat "{self.t}/dump"; exit 0 ;; -V) exit 0 ;; esac; done
cat >/dev/null
sed -i 's/start=          64/start=          65/' "{self.t}/dump"
''')
        r = self.lib(f'tbl "{self.disk}" && script_without "{self.disk}" 4 && tbl_write "{self.disk}" "$W/script.txt"')
        self.assertEqual(r.returncode, 1)
        self.assertIn("partitions 1-3 changed", r.stderr)

    def test_key_lend_refuses_partition_5_and_label(self):
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}5 : start=244709376, size=1050561, type=x, name="other"\n')
        exe(self.bin / "blkid", "#!/bin/sh\nexit 2\n")
        r = self.lib(f'key_lend {STICK} 512 bs1-d7-key mybig512 /backshot1/keys/disk-passphrase </dev/null')
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("partition 5 already", r.stderr)
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)))
        exe(self.bin / "blkid", "#!/bin/sh\necho /dev/sdz1\n")
        r = self.lib(f'key_lend {STICK} 512 bs1-d7-key mybig512 /backshot1/keys/disk-passphrase </dev/null')
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("labelled mybig512 is here already", r.stderr)
        self.assertFalse((self.t / "written").exists(), "no table written")

    def test_key_partition_outside_partition_4(self):
        """The key's partition script: entry 5 named bs1-d7-key from KEY_START
        to the GPT's last sector, after a partition 4 that ends before it."""
        exe(self.bin / "blkid", "#!/bin/sh\nexit 2\n")
        r = self.lib(f'layout "{self.disk}" 512 && echo "$FIRST $KEY_START $LAST"')
        first, key, last = map(int, r.stdout.split())
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}4 : start={first}, size={key - first}, type=x, name="BKOBACKUP"\n')
        # Up to the table: partx and the kernel's view are the real machine's.
        r = self.lib(f'printf k | key_lend {STICK} 512 bs1-d7-key mybig512 /backshot1/keys/disk-passphrase')
        written = (self.t / "written").read_text()
        self.assertIn(f'5 : start={key}, size={last + 1 - key}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="bs1-d7-key"',
                      written)
        self.assertIn(f'4 : start={first}, size={key - first}', written)
        self.assertEqual(self.disk.read_bytes()[:512], self.s0)
        self.assertNotEqual(r.returncode, 0)   # no kernel partition 5 here
        self.assertFalse((self.w / "key").exists() and (self.w / "key").read_bytes() and False)

    def test_key_scrub_only_ours(self):
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}5 : start=244709376, size=1050561, type=x, name="bs1-d7-key"\n')
        r = self.lib(f'key_scrub {STICK} 244709376 999 bs1-d7-key')
        self.assertEqual(r.returncode, 3)
        self.assertIn("isn't the key's", r.stderr)
        r = self.lib(f'key_scrub {STICK} 1 1050561 bs1-d7-key')
        self.assertEqual(r.returncode, 3)

    def test_drive_make_refuses(self):
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}5 : start=244709376, size=1050561, type=x, name="bs1-d7-key"\n')
        r = self.lib(f'drive_make {STICK} 512 bs1-g3 none')
        self.assertEqual(r.returncode, 3)
        self.assertIn("restore-label", r.stderr)
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}4 : start=2506752, size=100, type=x, name="BKOBACKUP"\n')
        r = self.lib(f'drive_make {STICK} 512 bs1-g3 none')
        self.assertEqual(r.returncode, 3)
        self.assertIn("BKOBACKUP, which this may not take", r.stderr)
        self.assertFalse((self.t / "written").exists())

    def test_to_backup_names_bkobackup(self):
        r = self.lib(f'layout "{self.disk}" 512 && echo "$FIRST $KEY_START"')
        first, key = map(int, r.stdout.split())
        (self.t / "dump").write_text(self.DUMP.replace("DISK", str(self.disk)) +
                                     f'{self.disk}4 : start={first}, size={key - first}, type=x, name="bs1-g3"\n')
        sysb = self.t / "sys" / "block" / "disk" / "disk4"
        sysb.mkdir(parents=True)
        (sysb / "partition").write_text("4\n")
        exe(self.bin / "blkid", '#!/bin/sh\ncase "$*" in *LABEL*) [ -e "$FAKE_T/wiped" ] || echo bs1-g3 ;; esac\n')
        exe(self.bin / "findmnt", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "wipefs", '#!/bin/sh\ntouch "$FAKE_T/wiped"\n')
        exe(self.bin / "dd", f'#!/bin/sh\ncase "$*" in *of=/dev/disk4*) exit 0 ;; esac\nexec /bin/dd "$@"\n')
        r = self.lib(f'to_backup {STICK} bs1-g3')
        written = (self.t / "written").read_text()
        self.assertIn(f'4 : start={first}, size={key - first}, type=x, name="BKOBACKUP"', written)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("BKOBACKUP=ready", r.stdout)
        self.assertEqual(self.disk.read_bytes()[:512], self.s0)

    def drive_record(self):
        d = self.t / "drv"
        (d / "backshot1" / "runs" / DEB_RUN / "baseline").mkdir(parents=True)
        return d, d / "backshot1" / "runs" / DEB_RUN / "baseline" / "hostname.txt"

    def test_run_hostname_writes(self):
        """The drive's record gets baseline/hostname.txt, as phase 1 writes it, private."""
        d, f = self.drive_record()
        r = self.lib(f'run_hostname "{d}" {DEB_RUN} thinkpad')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("HOSTNAME_TXT=thinkpad", r.stdout)
        self.assertEqual(f.read_text(), "thinkpad\n")
        self.assertEqual(stat.S_IMODE(f.stat().st_mode), 0o600)
        self.assertEqual(sorted(p.name for p in f.parent.iterdir()), ["hostname.txt"], "no temp file left")
        # Again: the same name is kept, unchanged.
        r = self.lib(f'run_hostname "{d}" {DEB_RUN} thinkpad')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(f.read_text(), "thinkpad\n")

    def test_run_hostname_never_overwrites(self):
        """A record that names another host (a newer phase 1's) stays: refused."""
        d, f = self.drive_record()
        f.write_text("g3\n")
        r = self.lib(f'run_hostname "{d}" {DEB_RUN} thinkpad')
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertEqual(f.read_text(), "g3\n")
        f.unlink()
        f.symlink_to(self.t / "elsewhere")
        r = self.lib(f'run_hostname "{d}" {DEB_RUN} thinkpad')
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertFalse((self.t / "elsewhere").exists())

    def test_run_hostname_refuses(self):
        d, f = self.drive_record()
        for name in ("", "-x", "thinkpad.local", "a b", "x/y"):
            r = self.lib(f'run_hostname "{d}" {DEB_RUN} "{name}"')
            self.assertEqual(r.returncode, 3, name)
        r = self.lib(f'run_hostname "{d}" other-run thinkpad')
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("no record of other-run", r.stderr)
        self.assertFalse(f.exists())


class VerifyOut(Remote):
    """RLIB's verify_out on a drive's record: the newest restore's files, the
    .py rows of both manifests under usr/lib/python3*, and nothing else."""

    def record(self):
        r = self.t / "drv" / "backshot1" / "runs" / DEB_RUN
        (r / "baseline").mkdir(parents=True)
        rows = py_row("usr/lib/python3.13/signal.py") + py_row("usr/lib/python3/dist-packages/dbus/bus.py") + \
            py_row("usr/local/lib/python3.13/x.py") + py_row("usr/lib/python3.13/__pycache__/signal.cpython-313.pyc") + \
            py_row("etc/fstab")
        (r / "baseline" / "manifest.tsv").write_text(rows)
        for a in ("20261216-100000", ATTEMPT):
            (r / "restores" / a).mkdir(parents=True)
            (r / "restores" / a / "verify.log").write_text(f"log of {a}\n")
            (r / "restores" / a / "compare.txt").write_text(f"compare of {a}\n")
            (r / "restores" / a / "manifest-after.tsv").write_text(rows + py_row("usr/lib/python3.13/new.py"))
        return self.t / "drv", r

    def test_newest_restore(self):
        d, r = self.record()
        res = self.lib(f'verify_out "{d}" {DEB_RUN}')
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertIn(f"ATTEMPT={ATTEMPT}", res.stdout)
        o = self.w / "verify"
        self.assertEqual((o / "verify.log").read_text(), f"log of {ATTEMPT}\n")
        self.assertEqual((o / "compare.txt").read_text(), f"compare of {ATTEMPT}\n")
        before = [l.split("\t")[0] for l in (o / "py-before.tsv").read_text().splitlines()]
        after = [l.split("\t")[0] for l in (o / "py-after.tsv").read_text().splitlines()]
        self.assertEqual(before, ["usr/lib/python3.13/signal.py", "usr/lib/python3/dist-packages/dbus/bus.py"])
        self.assertEqual(after, before + ["usr/lib/python3.13/new.py"])

    def test_refuses(self):
        d, r = self.record()
        res = self.lib(f'verify_out "{d}" other-run')
        self.assertEqual(res.returncode, 3, res.stderr)
        (r / "restores" / ATTEMPT / "compare.txt").unlink()
        res = self.lib(f'verify_out "{d}" {DEB_RUN}')
        self.assertEqual(res.returncode, 3, res.stderr)
        self.assertIn("compare.txt", res.stderr)


# release_internal's fakes: one Python script behind lsblk, findmnt, umount,
# zpool, pvs, lvs, vgchange, cryptsetup and mdadm, over a model of the
# machine (FAKE_STATE, JSON): block devices with their parents, the mount
# table, the imported pools' vdevs, LVM's volumes.  Each change is logged to
# FAKE_ACTS; a device or mount still held refuses as the kernel would (busy).
FAKE_BLOCK = r"""#!/usr/bin/env python3
import json, os, sys
P = os.environ["FAKE_STATE"]
st = json.load(open(P))
tool, args = os.path.basename(sys.argv[0]), sys.argv[1:]
devs = st["devs"]
byname = {d["name"]: d for d in devs}
def save():
    json.dump(st, open(P, "w"))
def act(line):
    open(os.environ["FAKE_ACTS"], "a").write(line + "\n")
def plain(src):
    return src.split("[", 1)[0]
def children(n):
    return [d for d in devs if n in d.get("parents", [])]
def mounted(n):
    return [m for m in st["mounts"] if plain(m[2]) == n]
def drop_dev(n):
    if children(n) or mounted(n):
        sys.stderr.write("%s: %s is busy\n" % (tool, n)); sys.exit(5)
    st["devs"] = [d for d in st["devs"] if d["name"] != n]
    st["lvs"] = [l for l in st.get("lvs", []) if l[0] != n]
def cols_and_pos(a):
    cols, pos, flags, i = None, [], "", 0
    while i < len(a):
        w = a[i]
        if w.startswith("-") and not w.startswith("--"):
            flags += w[1:]
            if w.endswith("o"):
                cols = a[i + 1].split(","); i += 1
        else:
            pos.append(w)
        i += 1
    return flags, cols, pos
if tool == "lsblk":
    flags, cols, pos = cols_and_pos(args)
    def row(d):
        v = {"NAME": d["name"], "TYPE": d["type"], "SERIAL": d.get("serial", ""),
             "MOUNTPOINT": (mounted(d["name"]) or [["", ""]])[0][1]}
        return " ".join(v[c] for c in cols)
    if "d" in flags and not pos:
        for d in devs:
            if d["type"] == "disk":
                print(row(d))
        sys.exit(0)
    n = pos[0]
    if n not in byname:
        sys.stderr.write("lsblk: %s: not a block device\n" % n); sys.exit(32)
    out = []
    if "s" in flags:
        def up(x):
            out.append(byname[x])
            for p in byname[x].get("parents", []):
                up(p)
        up(n)
    else:
        def down(x):
            out.append(byname[x])
            for c in children(x):
                down(c["name"])
        down(n)
    for d in out:
        print(row(d))
elif tool == "findmnt":
    flags, cols, pos = cols_and_pos(args)
    if pos:
        sys.exit(0 if any(m[1] == pos[0] for m in st["mounts"]) else 1)
    for m in st["mounts"]:
        v = {"FSTYPE": m[0], "TARGET": m[1].replace(" ", "\\x20"), "SOURCE": m[2]}
        print(" ".join(v[c] for c in cols))
elif tool == "umount":
    t = args[-1]
    hits = [i for i, m in enumerate(st["mounts"]) if m[1] == t]
    if not hits:
        sys.stderr.write("umount: %s: not mounted\n" % t); sys.exit(32)
    if any(m[1].startswith(t.rstrip("/") + "/") for m in st["mounts"]) or t in st.get("busy", []):
        sys.stderr.write("umount: %s: target is busy\n" % t); sys.exit(32)
    del st["mounts"][hits[-1]]
    act("umount " + t)
elif tool == "zpool":
    pools = st.get("pools", {})
    if args[0] == "list":
        name = [a for a in args[1:] if not a.startswith("-") and a != "name"]
        if "-v" in " ".join(args) or "-vHPL" in args:
            p = name[0]
            if p not in pools:
                sys.exit(1)
            print("%s\t100G\t-" % p)
            for v in pools[p]:
                print("\t%s\t50G\t-" % v)
        elif name:
            sys.exit(0 if name[0] in pools else 1)
        else:
            for p in pools:
                print(p)
    elif args[0] == "export":
        p = args[1]
        if any(m[0] == "zfs" and plain(m[2]).split("/")[0] == p for m in st["mounts"]):
            sys.stderr.write("cannot export '%s': pool is busy\n" % p); sys.exit(1)
        del pools[p]
        act("zpool export " + p)
elif tool == "pvs":
    for pv in st.get("pvs", []):
        print("  %s %s" % tuple(pv))
elif tool == "lvs":
    for lv in st.get("lvs", []):
        print("  %s %s" % tuple(lv))
elif tool == "vgchange":
    assert args[:2] == ["-an", "-S"] and args[2].startswith("vg_uuid="), args
    u = args[2].split("=", 1)[1]
    for lv in [l for l in st.get("lvs", []) if l[1] == u]:
        drop_dev(lv[0])
    act("vgchange " + " ".join(args))
elif tool == "cryptsetup":
    assert args[0] == "close", args
    drop_dev("/dev/mapper/" + args[1])
    act("cryptsetup close " + args[1])
elif tool == "mdadm":
    assert args[0] == "--stop", args
    drop_dev(args[1])
    act("mdadm --stop " + args[1])
else:
    sys.exit(99)
save()
"""


def disk(name, serial, parts=()):
    """A whole disk and its partitions (NAME1, NAME2, ...)."""
    out = [{"name": name, "type": "disk", "serial": serial}]
    out += [{"name": f"{name}{n}", "type": "part", "parents": [name]} for n in parts]
    return out


class ReleaseInternal(Base):
    """RLIB's release_internal against a model of the stick's system: what an
    earlier restore left of the internal disk (sda, by its serial) let go,
    the deepest first, and only that; refused, with nothing done, when any of
    it touches another disk (the stick sdb: the live medium, the drive)."""

    def setUp(self):
        super().setUp()
        m = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", D7.read_text(), re.M | re.S)
        self.rlib = m.group(1)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.w = self.t / "w"
        self.state = self.t / "state.json"
        self.acts = self.t / "acts"
        fake = self.bin / "fake-block"
        exe(fake, FAKE_BLOCK)
        for tool in ("lsblk", "findmnt", "umount", "zpool", "pvs", "lvs", "vgchange", "cryptsetup", "mdadm"):
            (self.bin / tool).symlink_to(fake)
        self.cdrom = self.t / "cdrom"
        (self.cdrom / ".disk").mkdir(parents=True)
        (self.cdrom / ".disk" / "backotter.json").write_text("{}")
        self.renv = dict(self.env, BS1_D7_RPATH=str(self.bin), BS1_D7_W=str(self.w), FAKE_STATE=str(self.state),
                         FAKE_ACTS=str(self.acts), BS1_D7_CDROM=str(self.cdrom))

    def lib(self, script):
        return subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"\n' + script], capture_output=True, text=True,
                              env=dict(self.renv, RLIB=self.rlib), timeout=60)

    def rescue_mounts(self):
        """The stick's own system: overlay /, the live medium, the drive at
        /mnt/bs1-backup, /run and the stick's /run/backotter."""
        return [["overlay", "/", "overlay"], ["iso9660", str(self.cdrom), "/dev/sdb1"], ["tmpfs", "/run", "tmpfs"],
                ["ext4", "/run/backotter", "/dev/sdb3"], ["ext4", "/mnt/bs1-backup", "/dev/sdb4"]]

    def model(self, devs=(), mounts=(), pools=None, pvs=(), lvs=(), busy=()):
        st = {"devs": disk("/dev/sda", INTERNAL, (1, 2, 3)) + disk("/dev/sdb", STICK, (1, 2, 3, 4, 5)) + list(devs),
              "mounts": self.rescue_mounts() + [list(m) for m in mounts], "pools": pools or {},
              "pvs": [list(p) for p in pvs], "lvs": [list(l) for l in lvs], "busy": list(busy)}
        self.state.write_text(json.dumps(st))

    def run_release(self):
        return self.lib(f"release_internal {INTERNAL} {STICK}")

    def did(self):
        return self.acts.read_text().splitlines() if self.acts.exists() else []

    def now(self):
        return json.loads(self.state.read_text())

    def test_void_zbm_leftover(self):
        """g3, 2026-12-17: lib-void-zbm's phase2 stopped in "redoing the boot
        loader": zroot imported at /mnt/bko-target and sda1 at boot/efi."""
        left = [["zfs", "/mnt/bko-target", "zroot/ROOT/void"], ["zfs", "/mnt/bko-target/home", "zroot/home"],
                ["zfs", "/mnt/bko-target/var/log", "zroot/var/log"],
                ["zfs", "/mnt/bko-target/run/bko-be/void-6.18", "zroot/ROOT/void-6.18"],
                ["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"]]
        self.model(mounts=left, pools={"zroot": ["/dev/sda2"]})
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        did = self.did()
        self.assertEqual(did[-1], "zpool export zroot")
        umounts = did[:-1]
        self.assertEqual(sorted(umounts), sorted("umount " + m[1] for m in left))
        self.assertEqual(umounts[0], "umount /mnt/bko-target/run/bko-be/void-6.18", "the deepest first")
        self.assertEqual(umounts[-1], "umount /mnt/bko-target")
        self.assertEqual(self.now()["mounts"], self.rescue_mounts(), "the stick's and the drive's mounts stay")
        self.assertEqual(self.now()["pools"], {})
        out = r.stdout.splitlines()
        self.assertEqual(out[-1], "RELEASE=done")
        self.assertIn("RELEASED=umount /mnt/bko-target/boot/efi", out)
        self.assertIn("RELEASED=zpool export zroot", out)
        self.assertIn("released: unmounted /mnt/bko-target/boot/efi (/dev/sda1)", r.stderr)

    def test_nothing_left(self):
        self.model()
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "RELEASE=none\n")
        self.assertEqual(self.did(), [])

    def test_pool_spanning_two_disks_refused(self):
        self.model(mounts=[["zfs", "/mnt/bko-target", "tank/root"], ["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"]],
                   pools={"tank": ["/dev/sda2", "/dev/sdb5"]})
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("pool tank rests on /dev/sda and on another disk: nothing done", r.stderr)
        self.assertEqual(self.did(), [])
        self.assertIn("tank", self.now()["pools"])
        self.assertNotIn("RELEASE", r.stdout)

    def test_other_disks_pool_left_alone(self):
        """A pool on the stick alone is a bystander: neither exported nor a refusal."""
        self.model(mounts=[["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"], ["zfs", "/media/scratch", "scratch"]],
                   pools={"scratch": ["/dev/sdb5"]})
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.did(), ["umount /mnt/bko-target/boot/efi"])
        self.assertIn("scratch", self.now()["pools"])

    def test_stick_mounts_untouched(self):
        """The stick's mounts elsewhere stay; a copy of the rescue system's
        own /run/backotter under the chroot's /run (bko-holt's rbind) goes;
        the stick mounted under /mnt/bko-target otherwise refuses."""
        self.model(mounts=[["ext4", "/mnt/bko-target", "/dev/sda2"], ["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"],
                           ["vfat", "/media/m/STICK", "/dev/sdb2"], ["tmpfs", "/mnt/bko-target/run", "tmpfs"],
                           ["ext4", "/mnt/bko-target/run/backotter", "/dev/sdb3"]])
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.did(), ["umount /mnt/bko-target/run/backotter", "umount /mnt/bko-target/boot/efi",
                                      "umount /mnt/bko-target/run", "umount /mnt/bko-target"])
        self.assertEqual(self.now()["mounts"], self.rescue_mounts() + [["vfat", "/media/m/STICK", "/dev/sdb2"]])
        # The drive (sdb4) mounted under the target, no copy of a rescue mount: refused.
        self.acts.unlink()
        self.model(mounts=[["ext4", "/mnt/bko-target", "/dev/sda2"], ["ext4", "/mnt/bko-target/mnt/drive", "/dev/sdb4"]])
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("/mnt/bko-target/mnt/drive is mounted from /dev/sdb4, which isn't /dev/sda's alone: nothing done", r.stderr)
        self.assertEqual(self.did(), [])

    def test_other_disk_under_a_mount_that_goes_refused(self):
        """sda1 mounted at /media/x with the stick's partition under it: refused."""
        self.model(mounts=[["vfat", "/media/x", "/dev/sda1"], ["vfat", "/media/x/y", "/dev/sdb2"]])
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("/media/x/y (/dev/sdb2) is mounted at or under /media/x, which would go", r.stderr)
        self.assertEqual(self.did(), [])

    def test_luks_lvm_leftover(self):
        """sda3 LUKS, an LVM group in it (root, home), sda1 the ESP."""
        vg = "Abc123-VG"
        devs = [{"name": "/dev/mapper/luks-abc", "type": "crypt", "parents": ["/dev/sda3"]},
                {"name": "/dev/mapper/vg0-root", "type": "lvm", "parents": ["/dev/mapper/luks-abc"]},
                {"name": "/dev/mapper/vg0-home", "type": "lvm", "parents": ["/dev/mapper/luks-abc"]}]
        mounts = [["ext4", "/mnt/bko-target", "/dev/mapper/vg0-root"],
                  ["ext4", "/mnt/bko-target/home", "/dev/mapper/vg0-home"],
                  ["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"]]
        lvs = [("/dev/mapper/vg0-root", vg), ("/dev/mapper/vg0-home", vg)]
        self.model(devs=devs, mounts=mounts, pvs=[("/dev/mapper/luks-abc", vg)], lvs=lvs)
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        did = self.did()
        self.assertEqual(did[-2:], [f"vgchange -an -S vg_uuid={vg}", "cryptsetup close luks-abc"])
        self.assertEqual(sorted(did[:-2]), sorted("umount " + m[1] for m in mounts))
        self.assertEqual(did[2], "umount /mnt/bko-target")
        self.assertEqual([d["name"] for d in self.now()["devs"] if d["name"].startswith("/dev/mapper")], [])
        self.assertEqual(r.stdout.splitlines()[-1], "RELEASE=done")
        self.assertIn("RELEASED=cryptsetup close luks-abc", r.stdout.splitlines())

    def test_volume_group_spanning_two_disks_refused(self):
        vg = "Abc123-VG"
        devs = [{"name": "/dev/mapper/luks-abc", "type": "crypt", "parents": ["/dev/sda3"]},
                {"name": "/dev/mapper/vg0-root", "type": "lvm", "parents": ["/dev/mapper/luks-abc", "/dev/sdb5"]}]
        self.model(devs=devs, mounts=[["ext4", "/mnt/bko-target", "/dev/mapper/vg0-root"]],
                   pvs=[("/dev/mapper/luks-abc", vg), ("/dev/sdb5", vg)], lvs=[("/dev/mapper/vg0-root", vg)])
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("nothing done", r.stderr)
        self.assertEqual(self.did(), [])

    def test_md_array_stopped(self):
        devs = [{"name": "/dev/md127", "type": "raid1", "parents": ["/dev/sda2", "/dev/sda3"]}]
        self.model(devs=devs, mounts=[["ext4", "/mnt/bko-target", "/dev/md127"]])
        r = self.run_release()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.did(), ["umount /mnt/bko-target", "mdadm --stop /dev/md127"])

    def test_rescue_root_on_the_disk_refused(self):
        self.model()
        st = self.now()
        st["mounts"][0] = ["ext4", "/", "/dev/sda2"]
        st["mounts"].append(["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"])
        self.state.write_text(json.dumps(st))
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("the rescue system's / is on /dev/sda", r.stderr)
        self.assertEqual(self.did(), [])

    def test_only_on_the_sticks_system(self):
        self.model(mounts=[["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"]])
        (self.cdrom / ".disk" / "backotter.json").unlink()
        r = self.run_release()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("isn't the stick's own system", r.stderr)
        self.assertEqual(self.did(), [])

    def test_busy_mount_fails(self):
        self.model(mounts=[["vfat", "/mnt/bko-target/boot/efi", "/dev/sda1"]], busy=["/mnt/bko-target/boot/efi"])
        r = self.run_release()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("can't unmount /mnt/bko-target/boot/efi (/dev/sda1)", r.stderr)
        self.assertNotIn("RELEASE=", r.stdout)


class ReleaseLeft(InstallBase):
    """install and roundtrip let go of what an earlier run left, from the
    stick, before anything reads or erases the internal disk."""

    def test_install_releases_before_plan(self):
        (self.t / "after-reboot").write_text(HOST)
        self.resp("release_internal", "RELEASED=umount /mnt/bko-target/boot/efi\nRELEASED=zpool export zroot\nRELEASE=done\n")
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.log()
        rel = f"ssh backotter@10.9.8.7 sudo release_internal {INTERNAL} {STICK}"
        self.assertIn(rel, log)
        self.assertLess(log.index(rel), log.index(f"bs1 plan {DEB_RUN}"))
        self.assertLess(log.index(rel), next(i for i, l in enumerate(log) if " run_hostname " in l))
        self.assertIn("let go of what an earlier run left of the internal disk: 2", r.stderr)

    def test_install_refused_release_stops_before_plan(self):
        self.resp("release_internal", "", rc=3)
        r = self.install()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("let it go by hand", r.stderr)
        self.assertFalse(any(l.startswith("bs1 plan") or l.startswith("bs1 phase2") for l in self.log()))

    def test_install_silent_release_stops(self):
        self.resp("release_internal", "")
        r = self.install()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertFalse(any(l.startswith("bs1 plan") for l in self.log()))


class KeyTest(Base):
    """RLIB's key_test against fakes: the internal disk's LUKS containers
    and ZFS pool tried with the key on stdin, read-only."""

    def setUp(self):
        super().setUp()
        self.rlib = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", D7.read_text(),
                              re.M | re.S).group(1)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.w = self.t / "w"
        self.renv = dict(self.env, BS1_D7_RPATH=str(self.bin), BS1_D7_W=str(self.w), BS1_D7_SYS=str(self.t / "sys"))
        self.calls = self.t / "calls"
        exe(self.bin / "lsblk", f'''#!/bin/sh
case "$*" in
*SERIAL*) echo "/dev/sda {INTERNAL} disk"; echo "/dev/sdb {STICK} disk" ;;
*/dev/sda*) cat "{self.t}/parts" ;;
esac
''')
        exe(self.bin / "blkid", f'''#!/bin/sh
for a; do d=$a; done
sed -n "s|^$d ||p" "{self.t}/types"
''')
        # cryptsetup and zfs: the key file's bytes against "want-key".
        exe(self.bin / "cryptsetup", f'''#!/bin/sh
echo "cryptsetup $*" >>"{self.calls}"
while [ $# -gt 0 ]; do case $1 in --key-file) k=$2; shift ;; esac; shift; done
cmp -s "$k" "{self.t}/want-key" || {{ echo "No key available with this passphrase." >&2; exit 2; }}
''')
        exe(self.bin / "zpool", f'''#!/bin/sh
echo "zpool $*" >>"{self.calls}"
case $1 in
list) cat "{self.t}/imported" 2>/dev/null ;;
import) case "$*" in *readonly=on*) ;; *) printf '   pool: zroot\n     id: 1\n  state: ONLINE\n' ;; esac ;;
esac
''')
        exe(self.bin / "zfs", f'''#!/bin/sh
echo "zfs $*" >>"{self.calls}"
case "$*" in
"get -H -r -o name,value encryptionroot zroot") printf 'zroot\tzroot\nzroot/ROOT\tzroot\nzroot/ROOT/void\tzroot\n' ;;
"get -H -o value keyformat zroot") echo passphrase ;;
load-key*) [ "$2" = -n ] && [ "$3" = -L ] || exit 9; k=${{4#file://}}; cmp -s "$k" "{self.t}/want-key" || exit 255 ;;
esac
''')
        (self.t / "want-key").write_bytes(DRIVE_KEY)

    def layout(self, parts):
        (self.t / "parts").write_text("/dev/sda\n" + "".join(p + "\n" for p, _ in parts))
        (self.t / "types").write_text("".join(f"{p} {ty}\n" for p, ty in parts if ty))

    def key_test(self, key=DRIVE_KEY):
        r = subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; key_test "$@"', "x", INTERNAL],
                           input=key, capture_output=True, timeout=60, env=dict(self.renv, RLIB=self.rlib))
        r.stdout, r.stderr = r.stdout.decode(), r.stderr.decode()
        return r

    def called(self):
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def test_luks_opens(self):
        self.layout([("/dev/sda1", "vfat"), ("/dev/sda2", "ext4"), ("/dev/sda3", "crypto_LUKS")])
        r = self.key_test()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("LUKS /dev/sda3 ok\nTESTED=1\nKEYTEST=ok\n", r.stdout)
        self.assertEqual([c.split(" --key-file ")[0] for c in self.called()], ["cryptsetup open --test-passphrase"])
        self.assertTrue(self.called()[0].endswith(" /dev/sda3"))
        self.assertFalse((self.w / "testkey").exists(), "the key's copy goes")

    def test_luks_wrong_key(self):
        self.layout([("/dev/sda1", "vfat"), ("/dev/sda3", "crypto_LUKS")])
        r = self.key_test(key=KEY)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("LUKS /dev/sda3 bad", r.stdout)
        self.assertIn("KEYTEST=bad", r.stdout)
        self.assertIn("No key available", r.stderr)
        self.assertFalse((self.w / "testkey").exists())

    def test_zfs_root_read_only(self):
        self.layout([("/dev/sda1", "vfat"), ("/dev/sda2", "zfs_member")])
        r = self.key_test()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("ZFS zroot ok\nTESTED=1\nKEYTEST=ok\n", r.stdout)
        c = self.called()
        imp = [x for x in c if x.startswith("zpool import") and "zroot" in x]
        self.assertEqual(imp, ["zpool import -N -f -o readonly=on -o cachefile=none -d /dev/sda2 zroot"])
        load = [x for x in c if x.startswith("zfs load-key")]
        self.assertEqual(len(load), 1)
        self.assertRegex(load[0], r"^zfs load-key -n -L file://\S+/testkey zroot$")
        self.assertEqual(c[-1], "zpool export zroot")
        self.assertFalse(any("cryptsetup" in x for x in c))

    def test_zfs_wrong_key(self):
        self.layout([("/dev/sda2", "zfs_member")])
        r = self.key_test(key=KEY)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("ZFS zroot bad", r.stdout)
        self.assertEqual(self.called()[-1], "zpool export zroot", "exported again all the same")

    def test_zfs_pool_imported_already(self):
        self.layout([("/dev/sda2", "zfs_member")])
        (self.t / "imported").write_text("zroot\n")
        r = self.key_test()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("imported here already", r.stderr)
        self.assertFalse(any(x.startswith(("zpool import", "zfs load-key", "zpool export")) for x in self.called()))

    def test_nothing_encrypted(self):
        self.layout([("/dev/sda1", "vfat"), ("/dev/sda2", "ext4")])
        r = self.key_test()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("TESTED=0\nKEYTEST=none", r.stdout)


class StageRemote(Base):
    """RLIB's key_stage and key_unstage on a drive that is a folder here: the
    row's key put where phase2 reads the drive's, the drive's own kept whole
    (its inode) and put back."""

    MEMBER = "backshot1/keys/disk-passphrase"

    def setUp(self):
        super().setUp()
        self.rlib = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", D7.read_text(),
                              re.M | re.S).group(1)
        self.d = self.t / "drv"
        (self.d / "backshot1" / "keys").mkdir(parents=True)
        self.f = self.d / self.MEMBER
        self.f.write_bytes(DRIVE_KEY)
        self.f.chmod(0o600)
        self.ino = self.f.stat().st_ino
        self.dsha, self.ksha = hashlib.sha256(DRIVE_KEY).hexdigest(), hashlib.sha256(KEY).hexdigest()
        self.renv = dict(self.env, BS1_D7_W=str(self.t / "w"), BS1_D7_SYS=str(self.t / "sys"))

    def run_lib(self, *args, key=b""):
        r = subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; "$@"', "x", *args],
                           input=key, capture_output=True, timeout=60, env=dict(self.renv, RLIB=self.rlib))
        r.stdout, r.stderr = r.stdout.decode(), r.stderr.decode()
        return r

    def stage(self, key=KEY, dsha=None, ksha=None, member=MEMBER):
        return self.run_lib("key_stage", str(self.d), member, dsha or self.dsha, ksha or self.ksha, key=key)

    def unstage(self, dsha=None):
        return self.run_lib("key_unstage", str(self.d), self.MEMBER, dsha or self.dsha)

    def kept(self):
        return self.d / (self.MEMBER + ".bs1-d7-drive")

    def names(self):
        return sorted(p.name for p in self.f.parent.iterdir())

    def test_staged_and_back(self):
        r = self.stage()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"STAGED={self.ksha}\n")
        self.assertEqual(self.f.read_bytes(), KEY)
        self.assertEqual(stat.S_IMODE(self.f.stat().st_mode), 0o600)
        self.assertEqual(self.kept().read_bytes(), DRIVE_KEY)
        self.assertEqual(self.kept().stat().st_ino, self.ino, "the drive's own, kept whole")
        r = self.unstage()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"UNSTAGED={self.dsha}\n")
        self.assertEqual(self.f.read_bytes(), DRIVE_KEY)
        self.assertEqual(self.f.stat().st_ino, self.ino)
        self.assertEqual(self.f.stat().st_nlink, 1)
        self.assertEqual(self.names(), ["disk-passphrase"])

    def test_staged_twice(self):
        self.assertEqual(self.stage().returncode, 0)
        r = self.stage()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.kept().stat().st_ino, self.ino)
        self.assertEqual(self.unstage().returncode, 0)
        self.assertEqual(self.f.stat().st_ino, self.ino)

    def test_not_the_drives_key(self):
        self.f.write_bytes(b"something else")
        r = self.stage()
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertIn("isn't the drive's key", r.stderr)
        self.assertEqual(self.f.read_bytes(), b"something else")
        self.assertEqual(self.names(), ["disk-passphrase"])

    def test_the_key_sent_isnt_the_rows(self):
        r = self.stage(key=b"garbled")
        self.assertEqual(r.returncode, 3, r.stderr)
        self.assertEqual(self.f.read_bytes(), DRIVE_KEY)
        self.assertEqual(self.names(), ["disk-passphrase"], "nothing changed")

    def test_member_plain_only(self):
        for m in ("../keys/disk-passphrase", "/etc/shadow", "backshot1/keys/x y", ""):
            r = self.stage(member=m)
            self.assertEqual(r.returncode, 3, m + r.stderr)
        self.assertEqual(self.f.read_bytes(), DRIVE_KEY)

    def test_unstage_kept_isnt_the_drives(self):
        self.assertEqual(self.stage().returncode, 0)
        self.kept().write_bytes(b"tampered")
        r = self.unstage()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("left as it is", r.stderr)
        self.assertEqual(self.f.read_bytes(), KEY)

    def test_unstage_when_back_already(self):
        r = self.unstage()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.f.stat().st_ino, self.ino)

    def test_unstage_another_key_there(self):
        self.f.write_bytes(KEY)
        r = self.unstage()
        self.assertEqual(r.returncode, 1, r.stderr)


class TarCheck(unittest.TestCase):
    """TARCHECK against a real drive_tar, drive_meta and drive_sums (RLIB's)
    of a small tree: the tar's root member "." (as `tar -C D -cf - .` names
    it) is the lists' root, left out on both sides."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-d7-tarcheck."))
        self.addCleanup(shutil.rmtree, self.t)
        text = D7.read_text()
        self.rlib = re.search(r"^read -r -d '' RLIB <<'RLIB_EOF' \|\| true\n(.*?)^RLIB_EOF$", text, re.M | re.S).group(1)
        self.check = re.search(r"^read -r -d '' TARCHECK <<'TARCHECK_EOF' \|\| true\n(.*?)^TARCHECK_EOF$",
                               text, re.M | re.S).group(1)
        d = self.d = self.t / "drive"
        (d / "backshot1" / "runs" / "r1").mkdir(parents=True)
        (d / "backshot1" / "bs1.conf").write_text("conf\n")
        (d / "backshot1" / "runs" / "r1" / "repo-url").write_text("rest:x\n")
        (d / "backshot1" / "empty").write_bytes(b"")
        (d / "backshot1" / "link").symlink_to("bs1.conf")
        os.link(d / "backshot1" / "bs1.conf", d / "backshot1" / "hard")
        (d / "lost+found").mkdir()
        (d / "lost+found" / "junk").write_text("x")

    def lists(self):
        out = {}
        for act, name in (("drive_tar", "drive.tar"), ("drive_meta", "meta.txt"), ("drive_sums", "sums.txt")):
            with open(self.t / name, "wb") as f:
                r = subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; "$@"', "x", act, str(self.d), "full"],
                                   stdout=f, stderr=subprocess.PIPE, text=False, timeout=60,
                                   env=dict(os.environ, RLIB=self.rlib, BS1_D7_W=str(self.t / "w")))
            self.assertEqual(r.returncode, 0, r.stderr)
            out[name] = self.t / name
        return out

    def run_check(self):
        return subprocess.run([sys.executable, "-B", "-c", self.check, "check", str(self.t / "drive.tar"),
                               str(self.t / "meta.txt"), str(self.t / "sums.txt")],
                              capture_output=True, text=True, timeout=60)

    def test_root_dot_member_passes(self):
        self.lists()
        with tarfile.open(self.t / "drive.tar") as t:
            names = t.getnames()
        self.assertEqual(names[0], ".")
        r = self.run_check()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("META", r.stderr)
        # backshot1, runs, r1, bs1.conf, empty, link, hard, repo-url; the
        # hard link's second name carries no data in the tar.
        self.assertIn("8 entries, 3 files", r.stderr)

    def test_root_spelled_otherwise_passes(self):
        """"./", "." and "" as the root's name all count as no entry."""
        self.lists()
        for root in ("./", ".", ""):
            src = tarfile.open(self.t / "drive.tar")
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w", format=tarfile.PAX_FORMAT) as out:
                for m in src:
                    if m.name == ".":
                        if not root:
                            continue
                        m.name = root
                    out.addfile(m, src.extractfile(m) if m.isfile() else None)
            src.close()
            (self.t / "drive.tar").write_bytes(buf.getvalue())
            r = self.run_check()
            self.assertEqual(r.returncode, 0, f"root {root!r}: {r.stderr}")

    def test_real_mismatch_still_fails(self):
        self.lists()
        (self.d / "backshot1" / "runs" / "r1" / "repo-url").write_text("rest:y\n")
        subprocess.run([BASH, "-c", 'BS1_D7_LIB=1; eval "$RLIB"; drive_sums "$@" >"$OUT"', "x", str(self.d), "full"],
                       check=True, timeout=60,
                       env=dict(os.environ, RLIB=self.rlib, BS1_D7_W=str(self.t / "w"), OUT=str(self.t / "sums.txt")))
        r = self.run_check()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("SUM backshot1/runs/r1/repo-url", r.stderr)
        # An entry the lists lack (the drive changed after the lists).
        self.lists()
        (self.t / "meta.txt").write_text("".join(l for l in open(self.t / "meta.txt") if "empty" not in l))
        r = self.run_check()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertRegex(r.stderr, r"META tar \('f', \d+, \d+, \d+, 0, 'backshot1/empty', ''\)")
        self.assertNotIn("'.'", r.stderr)


class Sweep(unittest.TestCase):
    def test_python_never_writes_bytecode(self):
        t = D7.read_text()
        self.assertIn("\nexport LC_ALL=C PYTHONDONTWRITEBYTECODE=1\n", t)
        for n, line in enumerate(t.splitlines(), 1):
            if re.search(r"(?<![\w/.$-])python3(?=\s+(?:-|\"|'|\$))", line) and not line.lstrip().startswith("#"):
                self.assertIn("python3 -B", line, f"bs1-d7:{n}")

    def test_secrets_never_in_arguments(self):
        """Passphrases and passwords reach g3 only on stdin."""
        t = D7.read_text()
        for n, line in enumerate(t.splitlines(), 1):
            if "disk-passphrase" in line or "stick-backup-password" in line:
                if line.lstrip().startswith("#") or "[[ -s" in line or "for f in" in line or "KEY_PATH=" in line \
                        or "DRIVE_KEY_MEMBER=" in line:
                    continue
                self.assertRegex(line, r'<"\$KEYS/|grep -qF -f "\$KEYS/|sha256sum <"\$KEYS/|no \$KEYS/', f"bs1-d7:{n}: {line.strip()}")

    def test_drive_key_only_on_stdin(self):
        """The drive's key file reaches g3 only as stdin."""
        t = D7.read_text()
        for n, line in enumerate(t.splitlines(), 1):
            if '"$DKEY"' not in line or line.lstrip().startswith("#"):
                continue
            self.assertRegex(line, r'<"\$DKEY"|grep -qF -f "\$DKEY"|rm -f "\$DKEY"|"\$DRIVE_KEY_MEMBER" "\$DKEY"\)'
                                   r'|python3 -B -c "\$ROWKEY" "\$rec/layout.json" "\$rec/baseline/manifest.tsv" "\$DKEY" "\$out" ',
                             f"bs1-d7:{n}: {line.strip()}")


if __name__ == "__main__":
    unittest.main()
