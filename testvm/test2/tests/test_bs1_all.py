"""bs1-all, BackShot1All's driver (docs/design/bs1-all.md, "d. bs1-all").

The driver against a fake backshot1 (BS1ALL_BACKSHOT1), a fake ssh
(BS1ALL_SSH: the REST free-space probe and the bootstrap inputs' lookup) and
a hosts.json of its own (BS1ALL_HOSTS): lanes in parallel, park and keep
going, requeue, resume after a kill (a read-only step runs again, a changing
one parks), the attended path (NEED-PASSPHRASE), a cycle half whose run's
baseline says attended (parked before cycle runs), WAIT-USER and its continue
file, the mybig512 relabel, a bootstrap row, one whose installer is started by
kexec (bootstrap --kexec, wait-install), stop, the journal's format, and
dry-run (prints, runs nothing, keeps no state).  The controller: Bigfoot's
(Linux: systemd-inhibit present, refused or absent, the REST store df'd here)
and the Mac's (caffeinate), and `check`'s one list of missing tools and keys.
No testbed, no network."""

import json
import hashlib
import importlib.machinery
import importlib.util
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
DRIVER = BS1 / "bs1-all" / "bs1-all"
REAL_ROWS = BS1 / "bs1-all" / "rows.json"
X13, A100, G3 = "214532A60C34", "S7XMNF0Y787118", "TTSMA259LX00914"

JOURNAL = re.compile(
    r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ (x13|a100|g3|-) (\S+) (\S+) "
    r"(START|OK|FAIL|PARKED|WAIT-USER|NEED-PASSPHRASE|TYPED|CONTINUE|ALL-DONE) (.+)$")
STEP = re.compile(r"^(-|[ABIR]\.[a-z0-9-]+|lane\.[a-z-]+|label|stage|inputs|row)$")

# backshot1, faked: logs each call (JSON lines) and answers by rules.json:
# [{"lane", "step", "has" (a word of the args), "skip" (matching calls let
# by first), "times", "rc", "out", "sleep", "until" (goes on once this file
# of BS1FAKE is there, or after 30 s)}], the first rule that applies.  A call
# leaves the file at-LANE-STEP as it starts.
FAKE = r'''#!/usr/bin/env python3
import fcntl, json, os, sys, time
d = os.environ["BS1FAKE"]
a = sys.argv[1:]
assert a[0] == "--on", a
conf, step, args = a[1], a[2], a[3:]
lane = os.path.basename(conf)
for x in (".conf", "-mybig512"):
    if lane.endswith(x):
        lane = lane[: -len(x)]
try:
    st9 = os.fstat(9)
    fd9 = [st9.st_dev, st9.st_ino]
except OSError:
    fd9 = None
rec = {"t0": time.time(), "pid": os.getpid(), "lane": lane, "conf": conf, "step": step, "args": args,
       "wait": os.environ.get("BS1_WAIT_HOST"), "state": os.environ.get("BS1_STATE"),
       "limit": os.environ.get("BS1_RESTORE_LIMIT"), "fd9": fd9}
with open(os.path.join(d, "lock"), "a") as lk:
    fcntl.flock(lk, fcntl.LOCK_EX)
    try:
        rules = json.load(open(os.path.join(d, "rules.json")))
    except FileNotFoundError:
        rules = []
    up = os.path.join(d, "used.json")
    used = json.load(open(up)) if os.path.exists(up) else {}
    rule = None
    for i, r in enumerate(rules):
        if r.get("lane", lane) != lane or r.get("step", step) != step:
            continue
        if r.get("has") and r["has"] not in args:
            continue
        n = used.get(str(i), 0)
        used[str(i)] = n + 1
        if n < r.get("skip", 0) or n >= r.get("skip", 0) + r.get("times", 10 ** 6):
            continue
        rule = r
        break
    json.dump(used, open(up, "w"))
    seq = used["n"] = used.get("n", 0) + 1
    json.dump(used, open(up, "w"))
    with open(os.path.join(d, "calls.jsonl"), "a") as f:
        f.write(json.dumps(dict(rec, start=True)) + "\n")
open(os.path.join(d, "at-%s-%s" % (lane, step)), "w").close()
default = {
    "where": "WHERE=host\nHOST=192.0.2.9",
    "drive-info": "WHERE=host\nLABEL=bs1-x\nMODE=own\nFREE_MIB=90000\nKEY=present\nSTAGED=yes",
    "entries": "ENTRIES=6",
    "phase1": "RUN=b-%s-%d" % (lane, seq),
    "unlock": "UNLOCK=drive",
    "drive-label": "LABEL=x\nMODE=x",
}.get(step, "ok")
if step == "xcheck":
    default = "\n".join("XCHECK %s PASS fine" % i for i in args[3:])
rule = rule or {}
time.sleep(rule.get("sleep", 0))
while "until" in rule and not os.path.exists(os.path.join(d, rule["until"])) and time.time() < rec["t0"] + 30:
    time.sleep(0.05)
print("backshot1 (fake): testbed %s: %s" % (lane, step), file=sys.stderr)
print(rule.get("out", default))
with open(os.path.join(d, "calls.jsonl"), "a") as f:
    f.write(json.dumps(dict(rec, t1=time.time(), rc=rule.get("rc", 0))) + "\n")
sys.exit(rule.get("rc", 0))
'''

# ssh, faked: the REST probe's df, and the inputs' lookup (the first path, or
# none when BS1FAKE/no-input exists).  Each call logged.
SSH = r'''#!/usr/bin/env python3
import json, os, re, sys
d = os.environ["BS1FAKE"]
with open(os.path.join(d, "ssh.jsonl"), "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
words = " ".join(sys.argv[1:])
if "df -Pk" in words or "df" in sys.argv[1:]:
    if os.path.exists(os.path.join(d, "df-fails")):
        sys.exit(255)
    print("Filesystem 1024-blocks Used Available Capacity Mounted on")
    print("DantePool/backotter-backshots 9000000000 1 %s 1%% /media/DantePool/backotter-backshots"
          % open(os.path.join(d, "df-avail")).read().strip() if os.path.exists(os.path.join(d, "df-avail")) else
          "DantePool/backotter-backshots 9000000000 1 900000000 1% /media/DantePool/backotter-backshots")
    sys.exit(0)
if os.path.exists(os.path.join(d, "no-input")):
    sys.exit(1)
m = re.search(r"for p in '?([^' ;]+)", sys.argv[-1])
print(m.group(1))
print(123456789)
'''


# systemd-inhibit or caffeinate, faked: logs its argv in BS1FAKE/NAME.jsonl,
# drops its options and runs the rest (BS1FAKE/NAME-refused: exit 1).
AWAKE = r'''#!/usr/bin/env python3
import json, os, subprocess, sys
d, name = os.environ["BS1FAKE"], os.path.basename(sys.argv[0])
with open(os.path.join(d, name + ".jsonl"), "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
if os.path.exists(os.path.join(d, name + "-refused")):
    print("Failed to inhibit: Access denied", file=sys.stderr)
    sys.exit(1)
args = list(sys.argv[1:])
while args and args[0].startswith("-"):
    args.pop(0)
sys.exit(subprocess.call(args))
'''
# What check wants on PATH; a stand-in when this machine has none (a farm
# host without bsdtar or arp).
TOOLS = ("bash", "ssh", "scp", "python3", "ping", "df", "awk", "mktemp", "bsdtar", "arp", "sha256sum")
KEYS = ("id_ed25519", "id_ed25519.pub", "known_hosts", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub",
        "rest-password", "mybig512-disk-passphrase")


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


def lib(rid, lane, run, serial, unlock="none", mode="cycle", **kw):
    r = {"id": rid, "os": rid, "stack": "test", "kind": "library", "run": run, "origin_serial": serial,
         "lane": lane, "attended": unlock == "attended", "unlock": unlock, "extra_checks": [],
         "est_min": 10, "notes": "", "mode": mode, "halves": ["A", "B"], "import": "copy"}
    r.update(kw)
    return r


def boot(rid, lane, **kw):
    r = {"id": rid, "os": rid, "stack": "test", "kind": "bootstrap",
         "bootstrap": {"script": "kubuntu-bootstrap.sh",
                       "args": ["{SERIAL}", "{INPUT:k.iso}", "{KEYS}", "{HOST}"],
                       "inputs": [{"name": "k.iso", "dirs": ["/bkoscratch/rebuild-inputs/k", "/other"]}],
                       "ok": "BKO-K-OK", "limit_min": 30},
         "origin_serial": None, "lane": lane, "attended": True, "unlock": "drive", "extra_checks": ["luks-uuid"],
         "est_min": 20, "notes": "", "mode": "cycle", "halves": ["I", "R", "B"], "first_boot_typed": True}
    r.update(kw)
    return r


def kboot(rid, lane, **kw):
    """A bootstrap row whose script boots its installer by kexec."""
    r = boot(rid, lane, **kw)
    r["bootstrap"].update(script="centos-bootstrap.sh", ok="BKO-K-KEXEC", kexec_result="BKO-K-INSTALL-OK")
    return r


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="bs1all-"))
        self.fake = self.tmp / "fake"
        self.fake.mkdir()
        exe(self.tmp / "backshot1", FAKE)
        exe(self.tmp / "ssh", SSH)
        self.home = self.tmp / "home"
        self.runs = self.tmp / "runs"
        self.locks = self.tmp / "locks"
        self.tools = self.tmp / "tools"
        self.tools.mkdir()
        sums = []
        for b in ("bko-holt", "rustic-bko"):
            exe(self.tools / b, f"#!/bin/sh\necho {b} 1\n")
            sums.append(f"{hashlib.sha256((self.tools / b).read_bytes()).hexdigest()}  {b}")
        (self.tools / "SHA256SUMS").write_text("\n".join(sums) + "\n")
        hosts = {"v": 1, "hosts": [
            {"name": "bigfoot", "ssh": "m@bigfoot.local", "enabled": True},
            {"name": "off", "ssh": "m@off.local", "enabled": False},
            {"name": "chopin", "ssh": "m@chopin.local", "enabled": True}]}
        (self.tmp / "hosts.json").write_text(json.dumps(hosts))
        self.keys = self.tmp / "keys"
        self.keys.mkdir(mode=0o700)
        for k in KEYS:
            (self.keys / k).write_text("x")
        self.stubs = self.tmp / "stubs"     # last on PATH: only what this machine lacks
        self.stubs.mkdir()
        for t in TOOLS:
            exe(self.stubs / t, "#!/bin/sh\nexit 0\n")
        self.env = dict(os.environ, BS1FAKE=str(self.fake), BS1ALL_BACKSHOT1=str(self.tmp / "backshot1"),
                        BS1ALL_SSH=str(self.tmp / "ssh"), BS1ALL_HOME=str(self.home),
                        BS1ALL_HOSTS=str(self.tmp / "hosts.json"), BS1_RUNS_DIR=str(self.runs),
                        FARM_CLAIM_HOST="local", FARM_CLAIM_ID="test",      # never Chopin's
                        TESTBED_CLAIM_DIR=str(self.tmp / "claims"),
                        BS1_LOCK_DIR=str(self.locks), BS1ALL_POLL="0.1", BS1ALL_TYPED_GRACE="0.4",
                        BS1ALL_CAFFEINATED="1", PYTHONDONTWRITEBYTECODE="1", BS1_KEYS=str(self.keys),
                        BS1ALL_REST_STORE=str(self.tmp / "no-store"), BS1ALL_RESOLVE="*",
                        BS1ALL_INPUTS_ENSURE=str(self.tmp / "inputs-ensure"),
                        PATH=os.environ.get("PATH", "/usr/bin:/bin") + ":" + str(self.stubs))
        exe(self.tmp / "inputs-ensure", ENSURE)     # (the real one would ask Chopin's vm-store)
        self.confs()
        self.rundir = None

    def tearDown(self):
        if self.rundir:
            for p in [self.rundir / "pid"] + list(self.rundir.glob("*/pid")):
                try:
                    os.kill(int(p.read_text()), signal.SIGKILL)
                except (OSError, ValueError):
                    pass
        shutil.rmtree(self.tmp, ignore_errors=True)

    # -- set-up
    def rows(self, rows, lanes=("x13", "a100")):
        doc = {"schema": 1, "updated": "2026-12-14", "about": "test",
               "lanes": {l: {"conf": l, "serial": {"x13": X13, "a100": A100, "g3": G3}[l]} for l in lanes},
               "rows": rows}
        p = self.tmp / "rows.json"
        p.write_text(json.dumps(doc, indent=1))
        for r in rows:
            if r["kind"] == "library":
                d = self.runs / r["origin_serial"] / r["run"]
                d.mkdir(parents=True, exist_ok=True)
                (d / "layout.json").write_text("{}")
        return p

    def confs(self, drop=("TESTBED_READY",), **ready):
        """The lanes' confs as they are, less the keys DROP: every testbed ready, whichever is out of use
        today, but for READY's (g3="no")."""
        d = self.tmp / "confs"
        d.mkdir(exist_ok=True)
        for l in ("x13", "a100", "g3"):
            text = (BS1 / f"{l}.conf").read_text()
            (d / f"{l}.conf").write_text("".join(x for x in text.splitlines(True) if not x.startswith(drop))
                                         + (f"TESTBED_READY={ready[l]}\n" if l in ready else ""))
        self.env["BS1ALL_CONF_DIR"] = str(d)

    def no_typist(self):
        """The same, without the Pi that types."""
        self.confs(drop=("TESTBED_READY", "TYPIST"))

    def rules(self, rules):
        (self.fake / "rules.json").write_text(json.dumps(rules))
        (self.fake / "used.json").unlink(missing_ok=True)

    def bs1all(self, *args, check=None):
        p = subprocess.run([sys.executable, "-B", str(DRIVER), *args], env=self.env, capture_output=True,
                           text=True, timeout=60)
        if check is not None:
            self.assertEqual(p.returncode, check, p.stdout + p.stderr)
        return p

    def start(self, rows, *extra):
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), *extra, check=0)
        rid = re.search(r"^RUNID=(\S+)", p.stdout, re.M).group(1)
        self.rundir = self.home / rid
        return rid

    def wait_for(self, cond, timeout=120, what="it"):
        end = time.time() + timeout
        while time.time() < end:
            if cond():
                return
            time.sleep(0.1)
        self.fail(f"timed out waiting for {what}; journal:\n" + self.journal_text()
                  + "\ndriver.log:\n" + self.driver_log())

    def wait_done(self, timeout=120):
        self.wait_for(lambda: (self.rundir / "ALL-DONE").exists() and not (self.rundir / "pid").exists(),
                      timeout, "ALL-DONE")
        return (self.rundir / "ALL-DONE").read_text()

    def journal_text(self):
        p = self.rundir / "journal" if self.rundir else None
        return p.read_text() if p and p.exists() else ""

    def driver_log(self):
        p = self.rundir / "driver.log" if self.rundir else None
        return p.read_text() if p and p.exists() else ""

    def jlines(self):
        out = []
        for l in self.journal_text().splitlines():
            m = JOURNAL.match(l)
            self.assertIsNotNone(m, f"journal line out of format: {l!r}")
            self.assertTrue(STEP.match(m.group(3)), f"journal STEP out of format: {l!r}")
            out.append(m.groups())
        return out

    def calls(self, lane=None, step=None, ends=True):
        p = self.fake / "calls.jsonl"
        out = []
        for l in (p.read_text().splitlines() if p.exists() else []):
            c = json.loads(l)
            if ends == ("t1" in c) and (lane is None or c["lane"] == lane) and (step is None or c["step"] == step):
                out.append(c)
        return out

    def state(self, lane):
        return json.loads((self.rundir / lane / "state.json").read_text())

    def assert_no_driver_errors(self):
        self.assertNotIn("Traceback", self.driver_log())


class TestDryRun(Base):
    def test_dry_run_prints_and_runs_nothing(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13), lib("lib-m", "x13", "m-1", X13, unlock="mybig512-label"),
                          lib("lib-a", "a100", "a-1", A100, unlock="attended", mode="steps", prompts=2),
                          boot("bs-k", "a100"), boot("bs-w", "a100", waiting="its OS branch")])
        p = self.bs1all("dry-run", "--rows", str(rows), check=0)
        out = p.stdout
        self.assertIn("== lane x13", out)
        self.assertIn("A.cycle: BS1_TYPE_KEY=no backshot1 --on x13 cycle x-1 1 --erase-serial 214532A60C34 --hold", out)
        self.assertIn("B.cycle: BS1_TYPE_KEY=no backshot1 --on x13 cycle <RUN of phase1> 1 --erase-serial 214532A60C34 --hold --load-wipes", out)
        self.assertIn("label: backshot1 --on x13 drive-label mybig512", out)
        self.assertIn("backshot1 --on <RUN>/confs/x13-mybig512.conf put-run --if-missing m-1", out)
        self.assertIn("BS1_WAIT_HOST=2700 BS1_TYPE_KEY=drive backshot1 --on a100 wait-host", out)
        self.assertIn("I.bootstrap: backshot1 --on a100 bootstrap bs-k kubuntu-bootstrap.sh --erase-serial S7XMNF0Y787118", out)
        self.assertIn("bs-w (a100): waiting: its OS branch", out)
        self.assertRegex(out, r"lane a100 .*: 2 rows, est. 30 min")
        self.assertFalse((self.fake / "calls.jsonl").exists(), "dry-run ran backshot1")
        self.assertFalse((self.fake / "ssh.jsonl").exists(), "dry-run ran ssh")
        self.assertFalse(self.home.exists(), "dry-run kept state")

    def test_dry_run_real_rows(self):
        """The committed rows.json validates, and every lane prints."""
        p = self.bs1all("dry-run", check=0)
        for l in ("x13", "a100", "g3"):
            self.assertIn(f"== lane {l}", p.stdout)
        waiting = sum("waiting" in r for r in json.loads(REAL_ROWS.read_text())["rows"])
        self.assertIn(f"== skipped ({waiting})", p.stdout)
        self.assertFalse((self.fake / "calls.jsonl").exists())
        self.assertFalse(self.home.exists())

    def test_dry_run_of_the_gnome_os_row(self):
        """lib-gnomeos-x13 runs in steps mode, unlock own: its run's baseline/unlock.txt is from before
        unlock_mode knew a TPM2 token with no luks-unlock record (2026-12-23), so it says attended, and
        backshot1 cycle refuses that.  Steps: each step of A and B by itself, and nobody types."""
        row = {r["id"]: r for r in json.loads(REAL_ROWS.read_text())["rows"]}["lib-gnomeos-x13"]
        self.assertEqual((row["mode"], row["unlock"], row["attended"]), ("steps", "own", False))
        out = self.bs1all("dry-run", "--lanes", "x13", "--only", "lib-gnomeos-x13", check=0).stdout
        block = out[out.index("  lib-gnomeos-x13: "):out.index("  lane.end:")]
        run = row["run"]
        self.assertNotIn(".cycle:", block)
        self.assertNotIn("typed boot", block)
        self.assertNotIn("BS1_WAIT_HOST", block)
        lines = [l.strip() for l in block.splitlines()]
        for h, r in (("A", run), ("B", "<RUN of phase1>")):
            lw = " --load-wipes" if h == "B" else ""
            self.assertIn(f"{h}.plan: backshot1 --on x13 plan {r}{lw}", lines)
            self.assertIn(f"{h}.phase2: backshot1 --on x13 phase2 {r}{lw}", lines)
            self.assertIn(f"{h}.wait-host: BS1_TYPE_KEY=drive BS1_TYPE_LATE=yes backshot1 --on x13 wait-host   "
                          "# x13keyboard types if it asks", lines)
            self.assertIn(f"{h}.verify: backshot1 --on x13 verify {r}", lines)

    def test_dry_run_of_the_two_kexec_rows(self):
        # Both wait for the laptop that replaces g3 for typed rows, and dry-run skips a waiting row: so a copy of
        # the committed rows.json where these two don't wait.
        doc = json.loads(REAL_ROWS.read_text())
        for r in doc["rows"]:
            if r["id"] in ("bs-alma", "bs-centos"):
                r.pop("waiting", None)
        rows = self.tmp / "rows.json"
        rows.write_text(json.dumps(doc))
        out = self.bs1all("dry-run", "--rows", str(rows), "--lanes", "g3", "--only", "bs-alma", "bs-centos", check=0).stdout
        self.assertRegex(out, r"lane g3 .*: 2 rows, est. 125 min")
        self.assertIn("== skipped (0)", out)
        for rid, os_, words in (("bs-alma", "ALMA", ""), ("bs-centos", "CENTOS", "--keep-screen-on HDMI-A-1,HDMI-A-2 ")):
            block = out[out.index(f"  {rid}: "):]
            lines = [l.strip() for l in block[:block.index("    R.hold")].splitlines()]
            i, = [n for n, l in enumerate(lines) if l.startswith("I.bootstrap:")]
            self.assertIn(f" --ok BKO-{os_}-KEXEC --kexec --limit 90 -- {words}{{SERIAL}} ", lines[i])
            self.assertEqual(lines[i + 1], f"I.wait-install: backshot1 --on g3 wait-install {rid} --result BKO-{os_}-INSTALL-OK "
                                           f"--limit 135   # typed boot: NEED-PASSPHRASE after 360 s")
            self.assertTrue(lines[i + 2].startswith("I.stage:"), lines)

    def test_kexec_result_goes_with_a_script_that_kexecs(self):
        """A row like bs-alma's first one would erase the disk, then wait for a stick that is gone."""
        def broken(**b):
            r = kboot("bs-c", "g3")
            for k, v in b.items():
                r["bootstrap"].pop(k) if v is None else r["bootstrap"].__setitem__(k, v)
            return r
        for row, says in ((broken(kexec_result=None, ok="BKO-K-INSTALL-OK"), "goes with a script that boots its installer by kexec"),
                          (broken(script="kubuntu-bootstrap.sh"), "goes with a script that boots its installer by kexec"),
                          (broken(ok="BKO-K-INSTALL-OK"), "bootstrap.ok is kexec_result"),
                          (broken(kexec_result=1), "kexec_result isn't the RESULT line"),
                          (broken(kexec_result=""), "kexec_result isn't the RESULT line")):
            with self.subTest(says=says):
                p = self.bs1all("dry-run", "--rows", str(self.rows([row], lanes=("g3",))), check=1)
                self.assertIn(says, p.stderr)
        waiting = dict(broken(kexec_result=None, ok=""), waiting="not yet")
        for row in (broken(), waiting):
            self.bs1all("dry-run", "--rows", str(self.rows([row], lanes=("g3",))), check=0)

    def test_rows_needing_a_person_go_first(self):
        """In each lane, attended, typed-unlock and typed-first-boot rows come first; rows.json's order
        otherwise, waiting rows still skipped, and --only keeps the same order."""
        typed_boot = boot("bs-t", "x13")                                    # attended, first boot typed
        flag_only = lib("lib-f", "x13", "f-1", X13, attended=True)          # attended by the flag alone
        first_boot = boot("bs-fb", "x13", attended=False)                   # first_boot_typed alone
        rows = self.rows([lib("lib-u1", "x13", "u-1", X13), lib("lib-m", "x13", "m-1", X13, unlock="mybig512-label"),
                          lib("lib-a1", "x13", "a-1", X13, unlock="attended", mode="steps"), typed_boot,
                          lib("lib-u2", "x13", "u-2", X13), flag_only, first_boot,
                          boot("bs-w", "x13", waiting="its OS branch"),
                          lib("lib-b1", "a100", "b-1", A100), lib("lib-b2", "a100", "b-2", A100, unlock="attended",
                                                                  mode="steps")])
        out = self.bs1all("dry-run", "--rows", str(rows), check=0).stdout

        def order(lane, text):
            block = text[text.index(f"== lane {lane} "):]
            block = block[:block.index("\n==", 1)] if "\n==" in block[1:] else block
            return re.findall(r"^  ((?:lib|bs)-[a-z0-9-]+): ", block, re.M)
        self.assertEqual(order("x13", out), ["lib-a1", "bs-t", "lib-f", "bs-fb", "lib-u1", "lib-m", "lib-u2"])
        self.assertEqual(order("a100", out), ["lib-b2", "lib-b1"])
        self.assertRegex(out, r"lane x13 .*: 7 rows, est\. \d+ min; the first 4 have a typed boot, where x13keyboard types, "
                              r"a person if it can't\n")
        self.assertIn("bs-w (x13): waiting: its OS branch", out)
        only = self.bs1all("dry-run", "--rows", str(rows), "--lanes", "x13", "--only", "lib-u2", "bs-fb", "lib-a1",
                           check=0).stdout
        self.assertEqual(order("x13", only), ["lib-a1", "bs-fb", "lib-u2"])

    def test_real_rows_need_a_person_first(self):
        """The committed rows.json: every lane's queue starts with all its rows with a typed boot, in
        rows.json's order, and the rest keep theirs (the Aeon canary right after Guix).  g3 has none: it is for hands-free rows only (user, 2026-12-31: its screen can't be relied on)."""
        sys.path.insert(0, str(DRIVER.parent))
        try:
            from importlib.machinery import SourceFileLoader
            from importlib.util import module_from_spec, spec_from_loader
            spec = spec_from_loader("bs1_all_driver", SourceFileLoader("bs1_all_driver", str(DRIVER)))
            mod = module_from_spec(spec)
            spec.loader.exec_module(mod)
        finally:
            sys.path.pop(0)
        doc = json.loads(REAL_ROWS.read_text())
        queues, _ = mod.plan_lanes(doc, list(doc["lanes"]), None)
        byid = {r["id"]: r for r in doc["rows"]}
        for l, q in queues.items():
            with self.subTest(lane=l):
                flags = [mod.needs_person(byid[i]) for i in q]
                self.assertEqual(flags, sorted(flags, reverse=True), q)
                self.assertEqual(any(flags), l != "g3", q)
                self.assertFalse(flags[-1], q)
                file_order = [r["id"] for r in doc["rows"] if r["id"] in q]
                for want in (True, False):
                    self.assertEqual([i for i in q if mod.needs_person(byid[i]) == want],
                                     [i for i in file_order if mod.needs_person(byid[i]) == want])
        a = queues["a100"]
        self.assertEqual(a.index("lib-aeon"), a.index("lib-guix-luks") + 1)

    def test_invalid_rows_refused(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13), lib("lib-x", "a100", "bad name", A100)])
        p = self.bs1all("dry-run", "--rows", str(rows), check=1)
        self.assertIn("id used twice", p.stderr)
        self.assertIn("isn't a run's name", p.stderr)
        r = lib("lib-c", "x13", "c-1", X13, unlock="attended")    # cycle mode, attended
        p = self.bs1all("dry-run", "--rows", str(self.rows([r])), check=1)
        self.assertIn("cycle refuses attended", p.stderr)


class TestStart(Base):
    def test_tools_must_match_their_sums(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13)])
        exe(self.tools / "bko-holt", "#!/bin/sh\necho changed\n")
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=1)
        self.assertIn("isn't SHA256SUMS's", p.stderr)
        p = self.bs1all("start", "--rows", str(rows), check=2)

    def test_the_queue_puts_typed_rows_first(self):
        """start writes the reordered queue to state.json (what resume goes on from)."""
        rows = self.rows([lib("lib-u", "x13", "u-1", X13),
                          lib("lib-a", "x13", "a-1", X13, unlock="attended", mode="steps")])
        self.rules([{"step": "where", "sleep": 5}])         # hold the lane at lane.start
        self.start(rows, "--lanes", "x13")
        self.assertEqual(self.state("x13")["queue"], ["lib-a", "lib-u"])

    def test_refuses_while_another_driver_lives(self):
        d = self.home / "20260101-000000"
        d.mkdir(parents=True)
        other = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)", "bs1-all"])
        try:
            (d / "pid").write_text(f"{other.pid}\n")
            p = self.bs1all("start", "--rows", str(self.rows([lib("lib-x", "x13", "x-1", X13)])),
                            "--tools", str(self.tools), check=1)
            self.assertIn("another bs1-all is alive", p.stderr)
        finally:
            other.kill()
            other.wait()


class TestRun(Base):
    def test_lanes_in_parallel_and_the_run_layout(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13), lib("lib-a", "a100", "a-1", A100)])
        # Each lane's cycle ends once the other's has begun, however busy the machine is.
        self.rules([{"lane": "x13", "step": "cycle", "until": "at-a100-cycle"},
                    {"lane": "a100", "step": "cycle", "until": "at-x13-cycle"}])
        rid = self.start(rows)
        self.assertTrue((self.home / "latest").is_symlink())
        self.assertEqual(os.readlink(self.home / "latest"), rid)
        done = self.wait_done()
        self.assertIn("passed=2 parked=0 waiting=0", done)
        cx = self.calls("x13", "cycle")
        ca = self.calls("a100", "cycle")
        self.assertEqual(len(cx), 2)
        self.assertEqual(len(ca), 2)
        # Each lane's first cycle overlaps the other's.
        self.assertLess(cx[0]["t0"], ca[0]["t1"])
        self.assertLess(ca[0]["t0"], cx[0]["t1"])
        # The lock's fd 9 reaches every backshot1, BS1_STATE is the lane's.
        for lane, serial in (("x13", X13), ("a100", A100)):
            st = os.stat(self.locks / f"{serial}.lock")
            for c in self.calls(lane):
                # (Not claim job, bs1-claim's look at the testbed: it takes no lock.)
                self.assertEqual(c["fd9"], None if c["step"] == "claim" else [st.st_dev, st.st_ino], c)
                self.assertEqual(c["state"], str(self.rundir / lane / "bs1-state"))
                self.assertEqual(c["limit"], "90")     # (claim job too: bs1-claim counts by it)
        info = json.loads((self.rundir / "run.json").read_text())
        self.assertEqual(info["lanes"], ["x13", "a100"])
        self.assertEqual(set(info["tools_sha256"]), {"bko-holt", "rustic-bko"})
        self.assertTrue((self.rundir / "rows.json").is_file())
        self.assertIn("BACKUP_LABEL=mybig512", (self.rundir / "confs" / "x13-mybig512.conf").read_text())
        st = self.state("x13")
        self.assertEqual(st["done"]["lib-x"]["halves"], ["A", "B"])
        self.assertEqual(st["done"]["lib-x"]["runs"]["A"], "x-1")
        self.assertTrue(st["done"]["lib-x"]["runs"]["B"].startswith("b-x13-"))
        self.assertIsNone(st["current"])
        # B restores the run its phase 1 named, with --load-wipes.
        b = [c for c in cx if "--load-wipes" in c["args"]]
        self.assertEqual(b[0]["args"][0], st["done"]["lib-x"]["runs"]["B"])
        lines = self.jlines()
        self.assertTrue(any(l[3] == "ALL-DONE" for l in lines))
        self.assertTrue(any(l[0] == "x13" and l[2] == "lane.end" and "done=1 parked=0" in l[4] for l in lines))
        # Each step's whole output in LANE/logs/ROW/NN-STEP.log.
        logs = sorted(p.name for p in (self.rundir / "x13" / "logs" / "lib-x").iterdir())
        self.assertIn("01-drive-label.log", logs)
        self.assertTrue(any(n.endswith("-cycle.log") for n in logs))
        self.assert_no_driver_errors()

    def test_park_and_keep_going(self):
        rows = self.rows([lib("lib-x1", "x13", "x-1", X13), lib("lib-x2", "x13", "x-2", X13),
                          lib("lib-a", "a100", "a-1", A100)])
        # x-1's cycle fails at phase2, and the stick is left: where says rescue.
        self.rules([{"lane": "x13", "step": "cycle", "has": "x-1", "rc": 1,
                     "out": "--- round 1: phase2\nbackshot1: round 1 of 1 failed at phase2"},
                    {"lane": "x13", "step": "where", "skip": 1, "times": 1, "out": "WHERE=rescue\nRESCUE=192.0.2.8"}])
        self.start(rows)
        done = self.wait_done()
        self.assertIn("passed=2 parked=1", done)
        st = self.state("x13")
        self.assertIn("lib-x1", st["parked"])
        self.assertEqual(st["parked"]["lib-x1"]["step"], "A.cycle")
        log = st["parked"]["lib-x1"]["log"]
        self.assertTrue(Path(log).is_file())
        self.assertIn("failed at phase2", Path(log).read_text())
        parked = [l for l in self.jlines() if l[3] == "PARKED"]
        self.assertEqual(len(parked), 1)
        self.assertEqual(parked[0][:3], ("x13", "lib-x1", "A.cycle"))
        self.assertIn(f"log {log}", parked[0][4])
        # The next row, from the stick: steps mode, no to-stick.
        steps = [c["step"] for c in self.calls("x13") if "x-2" in c["args"]]
        self.assertEqual(steps[:3], ["put-run", "plan", "phase2"])
        self.assertNotIn("to-stick", [c["step"] for c in self.calls("x13")])
        self.assertTrue(self.state("x13")["done"]["lib-x2"]["complete"])
        self.assertTrue(self.state("a100")["done"]["lib-a"]["complete"])
        self.assert_no_driver_errors()

    def test_requeue_after_a_fix(self):
        rows = self.rows([lib("lib-x1", "x13", "x-1", X13), lib("lib-x2", "x13", "x-2", X13)])
        self.rules([{"step": "xcheck", "times": 1, "rc": 1, "out": "XCHECK luks-uuid FAIL uuid differs"}])
        r1 = json.loads(rows.read_text())
        r1["rows"][0]["extra_checks"] = ["luks-uuid"]
        rows.write_text(json.dumps(r1))
        rid = self.start(rows)
        self.wait_done()
        st = self.state("x13")
        self.assertEqual(st["parked"]["lib-x1"]["step"], "A.xcheck")
        self.assertIn("FAIL luks-uuid", st["parked"]["lib-x1"]["reason"])
        p = self.bs1all("requeue", "lib-x1", "--restage", check=0)
        self.assertIn("isn't running: bs1-all resume", p.stdout)
        self.bs1all("requeue", "lib-x1", check=1)              # queued already
        st = self.state("x13")
        self.assertEqual(st["queue"], ["lib-x1"])
        self.assertTrue(st["restage"])
        self.bs1all("resume", rid, check=0)
        done = self.wait_done()
        self.assertIn("passed=2 parked=0", done)
        st = self.state("x13")
        self.assertTrue(st["done"]["lib-x1"]["complete"])
        self.assertFalse(st["restage"])
        stages = [c for c in self.calls("x13", "stage")]
        self.assertEqual(len(stages), 3)        # two lane starts and the restage
        lines = self.jlines()
        self.assertTrue(any(l[2] == "lane.requeue" and "restage" in l[4] for l in lines))
        # A done row again, from B.
        self.bs1all("requeue", "lib-x2", "--from", "B", check=0)
        self.assertEqual(self.state("x13")["done"]["lib-x2"]["halves"], ["A"])
        self.bs1all("resume", check=0)
        self.wait_done()
        self.assertTrue(self.state("x13")["done"]["lib-x2"]["complete"])
        self.assertEqual(sum(1 for l in self.jlines() if l[1] == "lib-x2" and l[2] == "B.done"), 2)
        b2 = [c for c in self.calls("x13") if c["step"] in ("put-run", "cycle") and "x-2" in c["args"]]
        self.assertEqual(len(b2), 2)            # put-run and A's cycle once only: the requeue ran B
        self.assert_no_driver_errors()

    def test_resume_after_a_kill_in_a_read_only_step(self):
        rows = self.rows([lib("lib-v", "x13", "v-1", X13, mode="steps"), lib("lib-x2", "x13", "x-2", X13)], lanes=("x13",))
        self.rules([{"step": "verify", "has": "v-1", "times": 1, "sleep": 30}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("x13", "verify", ends=False), what="verify to start")
        os.killpg(int((self.rundir / "pid").read_text()), signal.SIGKILL)
        for c in self.calls("x13", "verify", ends=False):
            try:
                os.kill(c["pid"], signal.SIGKILL)
            except OSError:
                pass
        time.sleep(0.3)
        cur = self.state("x13")["current"]
        self.assertEqual((cur["row"], cur["step"], cur["running"]), ("lib-v", "A.verify", True))
        self.bs1all("resume", rid, check=0)
        done = self.wait_done()
        self.assertIn("passed=2 parked=0", done)
        v = [c for c in self.calls("x13") if "v-1" in c["args"]]
        steps = [c["step"] for c in v]
        self.assertEqual(steps.count("phase2"), 1, steps)
        self.assertEqual(steps.count("verify"), 1, steps)        # the killed one never ended
        self.assertEqual(len(self.calls("x13", "verify", ends=False)), 2 + 1)  # v-1 twice, B's once
        self.assert_no_driver_errors()

    def test_resume_after_a_kill_in_a_changing_step(self):
        rows = self.rows([lib("lib-v", "x13", "v-1", X13, mode="steps"), lib("lib-x2", "x13", "x-2", X13)], lanes=("x13",))
        self.rules([{"step": "phase2", "has": "v-1", "times": 1, "sleep": 30}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("x13", "phase2", ends=False), what="phase2 to start")
        os.killpg(int((self.rundir / "pid").read_text()), signal.SIGKILL)
        for c in self.calls("x13", "phase2", ends=False):
            try:
                os.kill(c["pid"], signal.SIGKILL)
            except OSError:
                pass
        time.sleep(0.3)
        self.bs1all("resume", rid, check=0)
        done = self.wait_done()
        self.assertIn("passed=1 parked=1", done)
        p = self.state("x13")["parked"]["lib-v"]
        self.assertEqual(p["reason"], "interrupted at A.phase2")
        self.assertTrue(any(l[3] == "PARKED" and l[1] == "lib-v" and "interrupted at A.phase2" in l[4]
                            for l in self.jlines()))
        self.assertTrue(self.state("x13")["done"]["lib-x2"]["complete"])
        self.assert_no_driver_errors()

    def test_attended_row_needs_a_passphrase(self):
        """Where no Pi types (test_bs1_typist.py has those that do)."""
        self.no_typist()
        rows = self.rows([lib("lib-m", "a100", "m-1", A100, unlock="attended", mode="steps", prompts=2)], lanes=("a100",))
        self.rules([{"step": "wait-host", "sleep": 1.2}])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        waits = self.calls("a100", "wait-host")
        self.assertEqual(len(waits), 2)                      # A's and B's restored boots
        self.assertTrue(all(c["wait"] == "2700" for c in waits))
        self.assertTrue(all(c["wait"] is None for c in self.calls("a100") if c["step"] != "wait-host"))
        need = [l for l in self.jlines() if l[3] == "NEED-PASSPHRASE"]
        self.assertEqual([l[2] for l in need], ["A.wait-host", "B.wait-host"])
        self.assertIn("type a100's own keys/disk-passphrase at a100", need[0][4])      # an old mybig512 run's too
        self.assertIn("2 prompts", need[0][4])
        self.assertNotIn("cycle", [c["step"] for c in self.calls("a100")])
        self.assert_no_driver_errors()

    def test_adopt_before_b(self):
        rows = self.rows([lib("lib-u", "a100", "u-1", A100, unlock="attended", mode="steps", prompts=1,
                              adopt_before_b=True)], lanes=("a100",))
        self.rules([{"step": "unlock", "times": 1, "rc": 1, "out": "attended: typed\nUNLOCK=attended"}])
        self.start(rows)
        self.wait_done()
        st = self.state("a100")
        self.assertEqual(st["parked"]["lib-u"]["step"], "B.unlock")
        self.assertIn("unlock says attended, the row wants drive", st["parked"]["lib-u"]["reason"])
        steps = [c["step"] for c in self.calls("a100")]
        i = steps.index("adopt")
        self.assertEqual(steps[i:i + 3], ["adopt", "restart", "unlock"])

    def test_wait_user_and_continue(self):
        rows = self.rows([lib("lib-u", "x13", "u-1", X13, mode="steps", known_diffs={"A": ["etc/zfs/x"]}),
                          lib("lib-x2", "x13", "x-2", X13)], lanes=("x13",))
        self.rules([{"step": "verify", "has": "u-1", "times": 2, "rc": 1, "out": "RESULT: FAIL (1 difference)"}])
        self.start(rows)
        wait = self.rundir / "x13" / "WAIT-USER"
        self.wait_for(wait.exists, what="WAIT-USER")
        self.assertIn("etc/zfs/x", wait.read_text())
        # park takes a queued row only, never the one running.
        self.bs1all("park", "lib-u", check=1)
        self.bs1all("continue", "x13", "maybe", check=2)
        self.bs1all("continue", "x13", "retry", check=0)
        self.wait_for(lambda: wait.exists() and len(self.calls("x13", "verify")) >= 2, what="the second WAIT-USER")
        self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=2 parked=0", self.wait_done())
        lines = self.jlines()
        self.assertEqual([l[4] for l in lines if l[3] == "CONTINUE"], ["retry", "go"])
        self.assertEqual(sum(1 for l in lines if l[3] == "WAIT-USER"), 2)
        self.assertFalse(wait.exists())
        self.bs1all("continue", "x13", "go", check=1)        # nobody waits
        self.assert_no_driver_errors()

    def test_park_a_queued_row_and_stop(self):
        rows = self.rows([lib("lib-u", "x13", "u-1", X13, mode="steps", known_diffs={"A": ["etc/x"]}),
                          lib("lib-x2", "x13", "x-2", X13), lib("lib-x3", "x13", "x-3", X13)], lanes=("x13",))
        self.rules([{"step": "verify", "has": "u-1", "times": 1, "rc": 1}])
        rid = self.start(rows)
        self.wait_for((self.rundir / "x13" / "WAIT-USER").exists, what="WAIT-USER")
        self.bs1all("park", "lib-x2", "--reason", "not today", check=0)
        self.bs1all("stop", "x13", check=0)
        self.wait_for(lambda: not (self.rundir / "pid").exists(), what="the driver to stop")
        self.assertFalse((self.rundir / "ALL-DONE").exists())
        st = self.state("x13")
        self.assertEqual(st["parked"]["lib-x2"]["reason"], "not today")
        self.assertEqual(st["current"]["row"], "lib-u")
        self.assertEqual(st["queue"], ["lib-x3"])
        self.rules([])
        self.bs1all("resume", rid, check=0)
        self.wait_for((self.rundir / "x13" / "WAIT-USER").exists, what="WAIT-USER again")
        self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=2 parked=1", self.wait_done())
        self.assertEqual(sum(1 for c in self.calls("x13", "phase2") if "u-1" in c["args"]), 1)
        self.assert_no_driver_errors()

    def test_stop_while_the_next_row_waits_for_a_system_keeps_it_queued(self):
        rows = self.rows([lib("lib-x1", "x13", "x-1", X13), lib("lib-x2", "x13", "x-2", X13)], lanes=("x13",))
        # x-1 parks at its cycle; then where shows no system, so lib-x2 waits before it starts.
        self.rules([{"step": "cycle", "has": "x-1", "rc": 1, "out": "backshot1: round 1 of 1 failed at phase2"},
                    {"step": "where", "skip": 1, "out": "WHERE=none"}])
        rid = self.start(rows)
        wait = self.rundir / "x13" / "WAIT-USER"
        self.wait_for(wait.exists, what="WAIT-USER")
        st = self.state("x13")
        self.assertIn("lib-x1", st["parked"])
        self.assertEqual(st["queue"], ["lib-x2"])
        self.assertIsNone(st["current"])
        self.bs1all("stop", "x13", check=0)
        self.wait_for(lambda: not (self.rundir / "pid").exists(), what="the driver to stop")
        self.assertFalse((self.rundir / "ALL-DONE").exists())
        st = self.state("x13")
        self.assertEqual(st["queue"], ["lib-x2"])
        self.assertIsNone(st["current"])
        self.assertNotIn("lib-x2", st["parked"])
        self.assertNotIn("lib-x2", st["done"])
        self.rules([])
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1 parked=1", self.wait_done())
        self.assertTrue(self.state("x13")["done"]["lib-x2"]["complete"])
        self.assert_no_driver_errors()

    def test_mybig512_label(self):
        rows = self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-label"),
                          lib("lib-o", "x13", "o-1", X13)], lanes=("x13",))
        self.start(rows)
        self.assertIn("passed=2", self.wait_done())
        derived = str(self.rundir / "confs" / "x13-mybig512.conf")
        calls = self.calls("x13")
        labels = [(c["args"][0], c["conf"]) for c in calls if c["step"] == "drive-label"]
        self.assertEqual(labels, [("own", "x13"), ("status", "x13"), ("mybig512", "x13"), ("own", "x13"), ("own", "x13")])
        dl = [n for n, c in enumerate(calls) if c["step"] == "drive-label"]
        m = calls[dl[2] + 1:dl[3]]          # lib-m's steps, between its label and lib-o's
        self.assertIn("cycle", [c["step"] for c in m])
        self.assertTrue(all(c["conf"] == derived for c in m), [(c["step"], c["conf"]) for c in m])
        self.assertTrue(all(c["conf"] == "x13" for c in calls[dl[3]:]))
        self.assertEqual(self.state("x13")["label_mode"], "own")
        hold = [c["args"] for c in calls if c["step"] == "hold"]
        self.assertEqual(hold[-1], ["off"])

    def test_drive_key(self):
        rows = self.rows([lib("lib-d", "x13", "d-1", X13, unlock="drive", drive_key="x13-disk-passphrase"),
                          lib("lib-o", "x13", "o-1", X13)], lanes=("x13",))
        (self.keys / "x13-disk-passphrase").write_text("x")
        self.start(rows)
        self.assertIn("passed=2", self.wait_done())
        labels = [c["args"] for c in self.calls("x13") if c["step"] == "drive-label"]
        self.assertEqual(labels, [["own"], ["own", "x13-disk-passphrase"], ["own"], ["own"]])

    def test_drive_key_checked(self):
        for kw, says in (({"drive_key": "id_ed25519"}, "drive_key 'id_ed25519' isn't"),
                         ({"drive_key": "x13-disk-passphrase", "unlock": "mybig512-label"}, "drive_key with unlock mybig512-label"),
                         ({"drive_key": "x13-disk-passphrase", "unlock": "mybig512-xfs"}, "drive_key with unlock mybig512-xfs"),
                         ({"drive_key": "x13-disk-passphrase"}, "x13-disk-passphrase (a row's drive_key")):
            with self.subTest(kw=kw):
                self.rows([lib("lib-d", "x13", "d-1", X13, **kw)], lanes=("x13",))
                p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"))
                self.assertNotEqual(p.returncode, 0)
                self.assertIn(says, p.stdout + p.stderr)

    def test_mybig512_xfs(self):
        """The lane's own conf throughout: the drive keeps its label."""
        rows = self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-xfs")], lanes=("x13",))
        self.rules([{"step": "drive-label", "skip": 1, "times": 1, "out": "LABEL=bs1-x13\nMODE=own\nKEYPART=/dev/sda5"}])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.calls("x13")
        self.assertEqual([c["args"][0] for c in calls if c["step"] == "drive-label"], ["own", "status", "mybig512-xfs", "own"])
        self.assertEqual({c["conf"] for c in calls}, {"x13"})

    def test_mybig512_xfs_without_a_key_partition(self):
        """The Pi stands in for it: the drive relabelled, and typed at if the boot asks.  With no Pi,
        drive-label says what is missing, and the row parks before anything is erased."""
        rows = self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-xfs")], lanes=("x13",))
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.calls("x13")
        self.assertEqual([c["args"][0] for c in calls if c["step"] == "drive-label"], ["own", "status", "mybig512", "own"])
        self.assertTrue(all("mybig512" in c["conf"] for c in calls if c["step"] in ("cycle", "phase1")), calls)
        self.assertIn("no key partition on the stick", self.journal_text())

    def test_mybig512_xfs_without_a_key_partition_or_a_pi(self):
        self.no_typist()
        rows = self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-xfs")], lanes=("x13",))
        self.rules([{"step": "drive-label", "skip": 2, "times": 1, "rc": 4, "out": "no key partition"}])
        self.start(rows)
        self.assertIn("parked=1", self.wait_done())
        calls = self.calls("x13")
        self.assertEqual([c["args"][0] for c in calls if c["step"] == "drive-label"], ["own", "status", "mybig512-xfs", "own"])
        self.assertFalse([c for c in calls if c["step"] == "cycle"])

    def test_mybig512_label_on_a_stick_with_a_key_partition(self):
        rows = self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-label")], lanes=("x13",))
        self.rules([{"step": "drive-label", "skip": 1, "times": 1, "out": "LABEL=bs1-x13\nMODE=own\nKEYPART=/dev/sda5"}])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.calls("x13")
        self.assertEqual([c["args"][0] for c in calls if c["step"] == "drive-label"], ["own", "status", "mybig512-xfs", "own"])
        self.assertEqual({c["conf"] for c in calls}, {"x13"})

    def test_bootstrap_row(self):
        self.no_typist()
        rows = self.rows([boot("bs-k", "g3")], lanes=("g3",))
        self.rules([{"step": "where", "out": "WHERE=rescue\nRESCUE=192.0.2.8", "times": 1},
                    {"step": "wait-host", "times": 1, "sleep": 1.0}])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.calls("g3")
        steps = [c["step"] for c in calls]
        self.assertEqual(steps[:2], ["where", "drive-label"])
        self.assertEqual(calls[2]["args"][0], "--rescue")      # stage --rescue from the stick
        b = calls[steps.index("bootstrap")]
        self.assertEqual(b["args"][:4], ["bs-k", "kubuntu-bootstrap.sh", "--erase-serial", G3])
        self.assertIn("m@chopin.local:/bkoscratch/rebuild-inputs/k/k.iso", b["args"])
        self.assertEqual(b["args"][-5:], ["--", "{SERIAL}", "{INPUT:k.iso}", "{KEYS}", "{HOST}"])
        self.assertNotIn("--kexec", b["args"])
        self.assertNotIn("to-stick", steps[:steps.index("bootstrap")])
        i = steps.index("bootstrap")
        self.assertEqual(steps[i:i + 7], ["bootstrap", "reboot", "wait-host", "stage", "adopt", "restart", "unlock"])
        self.assertEqual(calls[i + 2]["wait"], "2700")          # the first boot is typed
        self.assertIsNone(calls[i + 5]["wait"])                  # the drive opens the next
        need = [l for l in self.jlines() if l[3] == "NEED-PASSPHRASE"]
        self.assertIn("g3's own keys/disk-passphrase", need[0][4])
        ssh = [json.loads(l) for l in (self.fake / "ssh.jsonl").read_text().splitlines()]
        self.assertFalse([s for s in ssh if "m@bigfoot.local" in s and "df" not in s], "Bigfoot was asked for an input")
        self.assertFalse([s for s in ssh if "m@off.local" in s])
        self.assertTrue(any("m@chopin.local" in s and "df" in s for s in ssh))   # the REST probe, through Chopin
        self.assertEqual(self.state("g3")["done"]["bs-k"]["halves"], ["I", "R", "B"])
        self.assert_no_driver_errors()

    def kill(self, step):
        """Kill the driver and its running step."""
        os.killpg(int((self.rundir / "pid").read_text()), signal.SIGKILL)
        for c in self.calls("g3", step, ends=False):
            try:
                os.kill(c["pid"], signal.SIGKILL)
            except OSError:
                pass
        time.sleep(0.3)

    def test_kexec_row(self):
        rows = self.rows([kboot("bs-c", "g3")], lanes=("g3",))
        self.rules([{"step": "bootstrap", "out": "KEXEC=unseen"},      # nobody's failure: wait-install judges
                    {"step": "wait-install", "sleep": 1.5, "out": "RESULT=BKO-K-INSTALL-OK"}])
        self.env["BS1ALL_KEXEC_GRACE"] = "0.8"
        self.env["BS1ALL_TYPED_GRACE"] = "0.1"
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.calls("g3")
        steps = [c["step"] for c in calls]
        i = steps.index("bootstrap")
        self.assertEqual(steps[i:i + 6], ["bootstrap", "wait-install", "stage", "adopt", "restart", "unlock"])
        self.assertNotIn("reboot", steps)
        self.assertNotIn("wait-host", steps)
        self.assertEqual(calls[i]["args"][-10:], ["--ok", "BKO-K-KEXEC", "--kexec", "--limit", "30", "--",
                                                  "{SERIAL}", "{INPUT:k.iso}", "{KEYS}", "{HOST}"])
        self.assertEqual(calls[i + 1]["args"], ["bs-c", "--result", "BKO-K-INSTALL-OK", "--limit", "75"])
        lines = self.jlines()
        need, = [l for l in lines if l[3] == "NEED-PASSPHRASE"]
        self.assertEqual(need[2], "I.wait-install")
        for words in ("g3's installer runs first", "When the screen then asks", "g3's own keys/disk-passphrase"):
            self.assertIn(words, need[4])
        self.assertTrue(any(l[2] == "I.bootstrap" and l[3] == "OK" and "KEXEC=unseen" in l[4] for l in lines))
        self.assertTrue(any(l[2] == "I.wait-install" and l[3] == "OK" and "RESULT=BKO-K-INSTALL-OK" in l[4] for l in lines))
        self.assert_no_driver_errors()

    def test_kexec_row_not_typed_or_quick(self):
        """No notice before its time, nor for a first boot nobody types at."""
        rows = self.rows([kboot("bs-c", "g3"), kboot("bs-d", "g3", first_boot_typed=False)], lanes=("g3",))
        self.env["BS1ALL_TYPED_GRACE"] = "0.1"
        self.rules([{"step": "wait-install", "sleep": 0.6}])
        self.start(rows)
        self.assertIn("passed=2", self.wait_done())
        self.assertFalse([l for l in self.jlines() if l[3] == "NEED-PASSPHRASE"])
        self.assertEqual([c["args"][-1] for c in self.calls("g3", "wait-install")], ["75", "40"])

    def test_kexec_row_failures_park(self):
        rows = self.rows([kboot("bs-c", "g3"), kboot("bs-d", "g3"), lib("lib-g", "g3", "g-1", G3)], lanes=("g3",))
        self.rules([{"step": "bootstrap", "has": "bs-c", "rc": 1, "out": "centos-bootstrap.sh exited 1"},
                    {"step": "wait-install", "has": "bs-d", "rc": 1, "out": "its RESULT is \"FAILED\""}])
        self.start(rows)
        self.assertIn("passed=1 parked=2", self.wait_done())
        parked = self.state("g3")["parked"]
        self.assertEqual(parked["bs-c"]["step"], "I.bootstrap")
        self.assertEqual(parked["bs-d"]["step"], "I.wait-install")
        self.assertIn('RESULT is "FAILED"', parked["bs-d"]["reason"])
        self.assertEqual(len(self.calls("g3", "bootstrap")), 2)
        self.assertEqual(len(self.calls("g3", "wait-install")), 1)
        self.assertNotIn("adopt", [c["step"] for c in self.calls("g3")])

    def test_resume_in_a_kexec_bootstrap(self):
        """Parked, never run again by itself; and nobody is sent to boot the stick under a running installer."""
        rows = self.rows([kboot("bs-c", "g3"), lib("lib-g", "g3", "g-1", G3)], lanes=("g3",))
        self.rules([{"step": "bootstrap", "sleep": 30}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("g3", "bootstrap", ends=False), what="bootstrap to start")
        self.kill("bootstrap")
        self.rules([{"step": "where", "out": "WHERE=none", "times": 1}])
        self.bs1all("resume", rid, check=0)
        wait = self.rundir / "g3" / "WAIT-USER"
        self.wait_for(wait.exists, what="WAIT-USER")
        self.assertIn("bs-c's installer may still be running there: let it end", wait.read_text())
        self.bs1all("continue", "g3", "go", check=0)
        self.assertIn("passed=1 parked=1", self.wait_done())
        p = self.state("g3")["parked"]["bs-c"]
        self.assertTrue(p["reason"].startswith("interrupted at I.bootstrap; its installer may be running"), p)
        self.assertEqual(len(self.calls("g3", "bootstrap", ends=False)), 1)
        self.assert_no_driver_errors()

    def test_resume_in_wait_install(self):
        """Waited for again; nothing erased twice, and no question though no system shows meanwhile."""
        rows = self.rows([kboot("bs-c", "g3")], lanes=("g3",))
        self.rules([{"step": "wait-install", "sleep": 30}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("g3", "wait-install", ends=False), what="wait-install to start")
        self.kill("wait-install")
        self.rules([{"step": "where", "out": "WHERE=none"}])
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1 parked=0", self.wait_done())
        self.assertEqual(len(self.calls("g3", "bootstrap", ends=False)), 1)
        self.assertEqual(len(self.calls("g3", "wait-install", ends=False)), 2)
        self.assertFalse([l for l in self.jlines() if l[3] == "WAIT-USER"])
        self.assert_no_driver_errors()

    def test_stopped_between_the_bootstrap_and_wait_install(self):
        rows = self.rows([kboot("bs-c", "g3")], lanes=("g3",))
        self.rules([{"step": "bootstrap", "until": "stopped"}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("g3", "bootstrap", ends=False), what="bootstrap to start")
        self.bs1all("stop", check=0)
        (self.fake / "stopped").touch()
        self.wait_for(lambda: not (self.rundir / "pid").exists(), what="the driver to stop")
        self.assertFalse(self.calls("g3", "wait-install"))
        self.rules([{"step": "where", "out": "WHERE=none"}])
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1 parked=0", self.wait_done())
        self.assertEqual(len(self.calls("g3", "bootstrap")), 1)
        self.assertFalse([l for l in self.jlines() if l[3] == "WAIT-USER"])

    def test_bootstrap_input_missing_parks_before_anything_is_erased(self):
        rows = self.rows([boot("bs-k", "g3"), lib("lib-g", "g3", "g-1", G3)], lanes=("g3",))
        (self.fake / "no-input").touch()
        (self.fake / "ensure-fails").touch()     # (nor in vm-store)
        (self.fake / "df-fails").touch()
        self.start(rows)
        self.assertIn("passed=1 parked=1", self.wait_done())
        st = self.state("g3")
        self.assertEqual(st["parked"]["bs-k"]["step"], "I.inputs")
        self.assertIn("nothing erased", st["parked"]["bs-k"]["reason"])
        steps = [c["step"] for c in self.calls("g3")]
        self.assertNotIn("bootstrap", steps)
        self.assertNotIn("to-stick", steps)
        # The REST probe failed: carried on, said so.
        self.assertTrue(any(l[2] == "B.rest-free" and l[3] == "OK" and l[4] == "rest-free unknown"
                            for l in self.jlines()))

    def test_low_space_waits(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13)], lanes=("x13",))
        (self.fake / "df-avail").write_text(str(10 * 1024 * 1024))     # 10 GiB
        self.start(rows)
        wait = self.rundir / "x13" / "WAIT-USER"
        self.wait_for(wait.exists, what="WAIT-USER")
        self.assertIn("10 GiB free", wait.read_text())
        self.bs1all("continue", "x13", "park", check=0)
        self.assertIn("passed=0 parked=1", self.wait_done())
        self.assertEqual(self.state("x13")["parked"]["lib-x"]["step"], "B.rest-free")
        self.assertNotIn("phase1", [c["step"] for c in self.calls("x13")])

    def test_no_record_parks_at_start(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13), lib("lib-y", "x13", "y-1", X13)], lanes=("x13",))
        shutil.rmtree(self.runs / X13 / "x-1")
        self.start(rows)
        self.assertIn("passed=1 parked=1", self.wait_done())
        p = self.state("x13")["parked"]["lib-x"]
        self.assertEqual(p["step"], "lane.start")
        self.assertIn("bs1-import-library", p["reason"])
        self.assertFalse([c for c in self.calls("x13") if "x-1" in c["args"]])

    def test_attended_baseline_parks_a_cycle_half(self):
        """With no Pi to type: backshot1 cycle refuses a run whose baseline/unlock.txt says attended ("restore it by hand"),
        as lib-gnomeos-x13's does (backed up before unlock_mode knew its TPM2 token).  A cycle half parks
        before cycle runs, saying what to change, by the controller's record: A's, and B's from its
        phase 1; steps mode runs such a run; a cycle row whose baselines say own runs as ever."""
        self.no_typist()
        rows = self.rows([lib("lib-x", "x13", "x-1", X13, unlock="own"),
                          lib("lib-s", "x13", "s-1", X13, unlock="own", mode="steps"),
                          lib("lib-o", "x13", "o-1", X13, unlock="own"),
                          lib("lib-b", "x13", "b-1", X13, unlock="own")], lanes=("x13",))
        attended = ("attended: not set up to unlock from the drive (no /etc/backshot1/luks-unlock: bs1-adopt)\n"
                    "  root typed\n")
        own = ("own: every volume opens with no one typing (by its TPM2 token at this boot: root; no "
               "/etc/backshot1/luks-unlock, which bs1-adopt writes)\n  root own\n")
        # The phase 1 calls: lib-s's B, lib-o's, lib-b's; lib-b's run is saved with an attended baseline
        # (backshot1 phase1 keeps its record on the controller).
        self.rules([{"step": "phase1", "skip": 2, "times": 1, "out": "RUN=b-typed-1"}])
        for run, text in (("x-1", attended), ("s-1", attended), ("o-1", own), ("b-1", own), ("b-typed-1", attended)):
            (self.runs / X13 / run / "baseline").mkdir(parents=True)
            (self.runs / X13 / run / "baseline" / "unlock.txt").write_text(text)
        out = self.bs1all("dry-run", "--rows", str(rows), check=0).stdout
        self.assertIn("    A.cycle: PARKED: x-1's baseline/unlock.txt says \"attended: not set up to unlock from the "
                      "drive (no /etc/backshot1/luks-unlock: bs1-adopt)\", which backshot1 cycle refuses: set the "
                      "row's mode to steps in rows.json", out)
        self.assertEqual(out.count("PARKED: "), 1, out)      # (dry-run's B runs are <RUN of phase1>)
        self.start(rows)
        self.assertIn("passed=2 parked=2", self.wait_done())
        st = self.state("x13")
        self.assertEqual(st["parked"]["lib-x"]["step"], "A.cycle")
        self.assertIn("set the row's mode to steps", st["parked"]["lib-x"]["reason"])
        self.assertEqual([c["step"] for c in self.calls("x13") if "x-1" in c["args"]], ["put-run"])
        s = [c["step"] for c in self.calls("x13") if "s-1" in c["args"]]
        self.assertEqual(s, ["put-run", "plan", "phase2", "verify"])
        self.assertTrue(st["done"]["lib-s"]["complete"])
        self.assertIn("cycle", [c["step"] for c in self.calls("x13") if "o-1" in c["args"]])
        self.assertTrue(st["done"]["lib-o"]["complete"])
        self.assertEqual(st["parked"]["lib-b"]["step"], "B.cycle")
        self.assertIn("b-typed-1's baseline/unlock.txt says \"attended: ", st["parked"]["lib-b"]["reason"])
        self.assertEqual(st["done"]["lib-b"]["halves"], ["A"])
        self.assertFalse([c for c in self.calls("x13") if "b-typed-1" in c["args"]])
        self.assertTrue(any(l[1:4] == ("lib-x", "A.cycle", "PARKED") for l in self.jlines()))
        self.assert_no_driver_errors()

    def test_status(self):
        rows = self.rows([lib("lib-x", "x13", "x-1", X13)], lanes=("x13",))
        self.start(rows)
        self.wait_done()
        p = self.bs1all("status", "--json", check=0)
        s = json.loads(p.stdout)
        self.assertIn("passed=1", s["all_done"])
        self.assertTrue(s["lanes"]["x13"]["done"]["lib-x"]["complete"])
        p = self.bs1all("status", check=0)
        self.assertIn("x13: not running", p.stdout)


# testvm/inputs-ensure, faked: each call logged (BS1FAKE/ensure.jsonl); an ensure makes the
# input there (BS1FAKE/no-input goes) unless BS1FAKE/ensure-fails exists.
ENSURE = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["BS1FAKE"]
with open(os.path.join(d, "ensure.jsonl"), "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
if "--release" in sys.argv:
    sys.exit(0)
if os.path.exists(os.path.join(d, "ensure-fails")):
    print("inputs-ensure (fake): in.k: exit 4", file=sys.stderr)
    sys.exit(4)
try:
    os.unlink(os.path.join(d, "no-input"))
except FileNotFoundError:
    pass
print("m@chopin.local:/bkoscratch/rebuild-inputs/k\tin.k@i0123456789abcdef")
'''


class TestClaim(Base):
    """The lane's claim on its testbed across controllers (bs1-claim)."""

    def claim_file(self, serial=X13):
        return self.tmp / "claims" / serial / "claim.json"

    def the_claim(self, serial=X13):
        p = self.claim_file(serial)
        try:
            return json.loads(p.read_text())
        except (OSError, ValueError):
            return None

    def history(self, serial=X13):
        p = self.tmp / "claims" / serial / "history.log"
        return [l.split()[1] for l in p.read_text().splitlines()] if p.exists() else []

    def theirs(self, serial=X13):
        p = self.claim_file(serial)
        p.parent.mkdir(parents=True, exist_ok=True)
        tmp = p.with_name("theirs")
        tmp.write_text(json.dumps({"owner": "mac-main", "machine": "macbook", "machine_id": "mac", "purpose": "backshot1 phase2",
                                   "expires": "SOON", "expires_epoch": int(time.time()) + 3600}))
        tmp.rename(p)

    def one(self, *more):
        return self.rows([lib("lib-x", "x13", "x-1", X13), *more], lanes=("x13",))

    def waits(self):
        return (self.rundir / "x13/WAIT-USER").exists()

    def test_taken_with_the_lock_and_released_at_the_end(self):
        self.rules([{"step": "cycle", "has": "x-1", "times": 1, "until": "go"}, {"step": "claim", "out": "JOB=idle\nWHAT=host"}])
        self.start(self.one())
        self.wait_for(lambda: (self.fake / "at-x13-cycle").exists(), what="the cycle")
        c = self.the_claim()
        self.assertEqual((c["machine_id"], c["purpose"], c["hours"]), ("test", f"bs1-all lane x13, run {self.rundir.name}", 12))
        (self.fake / "go").touch()
        self.wait_done()
        self.assertIsNone(self.the_claim())
        self.assertEqual((self.history()[0], self.history()[-1]), ("take", "release"))
        self.assertTrue([l for l in self.jlines() if l[2:4] == ("lane.claim", "OK") and "released" in l[4]])
        self.assertFalse((self.locks / f"{X13}.claim").exists())
        self.assert_no_driver_errors()

    def test_refused_at_the_start_waits_for_the_user(self):
        self.theirs()
        self.start(self.one())
        self.wait_for(self.waits, what="WAIT-USER")
        q = (self.rundir / "x13/WAIT-USER").read_text()
        for w in ("mac-main", "macbook", "backshot1 phase2", "SOON"):
            self.assertIn(w, q)
        self.bs1all("continue", "x13", "retry", check=0)
        self.wait_for(lambda: self.waits() and not (self.rundir / "x13/continue").exists(), what="WAIT-USER again")
        self.assertEqual(self.calls(), [])      # nothing asked of the testbed
        self.claim_file().unlink()
        self.bs1all("continue", "x13", "retry", check=0)
        self.assertIn("passed=1", self.wait_done())
        self.assert_no_driver_errors()

    def test_refused_at_the_start_and_parked_ends_the_lane(self):
        self.theirs()
        self.start(self.one())
        self.wait_for(self.waits, what="WAIT-USER")
        self.bs1all("continue", "x13", "park", check=0)
        self.wait_done()
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.the_claim()["machine_id"], "mac")

    def test_refreshed_while_it_waits_for_the_user(self):
        self.env["BS1_CLAIM_EVERY"] = "0.3"
        self.rules([{"step": "where", "times": 1, "out": "WHERE=none"}])
        self.start(self.one())
        self.wait_for(self.waits, what="WAIT-USER")
        n = len(self.history())
        self.wait_for(lambda: len(self.history()) >= n + 3, what="three refreshes")
        self.assertTrue(self.waits())
        self.bs1all("continue", "x13", "go", check=0)
        self.wait_done()

    def test_lost_meanwhile_starts_no_further_step(self):
        """The user's --force elsewhere: the step under way ends; the next one that takes the lock waits.
        The wait isn't one of the row's numbered steps, so a later resume replays them as they were."""
        self.rules([{"step": "cycle", "has": "x-1", "times": 1, "until": "go"}])
        self.start(self.one())
        self.wait_for(lambda: (self.fake / "at-x13-cycle").exists(), what="the cycle")
        self.theirs()
        (self.fake / "go").touch()
        self.wait_for(self.waits, what="WAIT-USER")
        self.assertIn("B.hold", self.journal_text().splitlines()[-1])
        self.assertIn("mac-main", (self.rundir / "x13/WAIT-USER").read_text())
        self.assertEqual(self.calls("x13", "hold", ends=False) + self.calls("x13", "phase1", ends=False), [])
        self.claim_file().unlink()
        self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=1", self.wait_done())
        self.assert_no_driver_errors()

    def test_kept_while_a_backup_may_still_run(self):
        """After a phase 1 that failed, only the testbed's own word frees it."""
        for answer, kept in ((None, True), ("JOB=running\nWHAT=bs1-backup, pid 5", True), ("JOB=idle\nWHAT=host", False)):
            with self.subTest(answer=answer):
                self.rules([{"step": "phase1", "rc": 1, "out": "no phase1.exit"}]
                           + ([{"step": "claim", "out": answer}] if answer else []))
                self.start(self.one())
                self.wait_done()
                self.assertEqual(self.the_claim() is not None, kept)
                self.assertEqual((self.locks / f"{X13}.claim").exists(), kept)

    def test_kept_under_an_installer(self):
        """Stopped between bootstrap --kexec and wait-install: the installer runs on, and nothing answers there."""
        rows = self.rows([kboot("bs-c", "g3")], lanes=("g3",))
        self.rules([{"step": "bootstrap", "until": "stopped"}, {"step": "claim", "skip": 1, "out": "JOB=idle\nWHAT=host"}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("g3", "bootstrap", ends=False), what="bootstrap to start")
        self.bs1all("stop", check=0)
        (self.fake / "stopped").touch()
        self.wait_for(lambda: not (self.rundir / "pid").exists(), what="the driver to stop")
        self.assertEqual(self.the_claim(G3)["machine_id"], "test")
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1", self.wait_done())
        self.assertIsNone(self.the_claim(G3))

    def stopped(self):
        self.bs1all("stop", check=0)
        self.wait_for(lambda: not (self.rundir / "pid").exists(), what="the driver to stop")
        for p in self.rundir.glob("*/WAIT-USER"):       # left by a stop: the next one is the resume's
            p.unlink()

    def cut_off(self, off=True):
        """Chopin unreachable, or back."""
        a, b = self.tmp / "claims", self.tmp / "away"
        if off:
            a.rename(b)
            a.write_text("")
        else:
            a.unlink()
            b.rename(a)

    def test_every_step_that_takes_the_lock_asks_for_the_claim(self):
        """CLAIMED is backshot1's own list, no more and no less."""
        text = (DRIVER.parent.parent / "backshot1").read_text()
        m = re.search(r'^case \$\{1:-\} in\n(stage\|adopt\|[^)]*)\)\n.*?take_lock "\$@"', text, re.M | re.S)
        loader = importlib.machinery.SourceFileLoader("bs1_all_driver", str(DRIVER))
        mod = importlib.util.module_from_spec(importlib.util.spec_from_loader("bs1_all_driver", loader))
        loader.exec_module(mod)
        self.assertEqual(mod.CLAIMED, set(m.group(1).replace("\\\n", "").split("|")))
        self.assertLess(mod.MUTATING, mod.CLAIMED)

    def test_lost_before_a_hold_and_a_verify(self):
        """Steps a resume may run again, but not on another controller's testbed."""
        self.rules([{"step": "wait-host", "times": 1, "until": "go"}, {"step": "hold", "times": 1, "until": "go2"}])
        self.start(self.rows([lib("lib-x", "x13", "x-1", X13, unlock="attended", mode="steps", prompts=1)], lanes=("x13",)))
        for at, go, held, label in (("wait-host", "go", "hold", "A.hold"), ("hold", "go2", "verify", "A.verify")):
            self.wait_for(lambda at=at: self.calls("x13", at, ends=False), what=at)
            self.theirs()
            (self.fake / go).touch()
            self.wait_for(self.waits, what="WAIT-USER")
            self.assertIn(f" {label} WAIT-USER ", self.journal_text().splitlines()[-1])
            self.assertEqual(self.calls("x13", held, ends=False), [])
            self.claim_file().unlink()
            self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=1", self.wait_done())
        self.assert_no_driver_errors()

    def test_lost_under_an_installer(self):
        self.rules([{"step": "bootstrap", "until": "go"}])
        self.start(self.rows([kboot("bs-c", "g3")], lanes=("g3",)))
        self.wait_for(lambda: self.calls("g3", "bootstrap", ends=False), what="bootstrap to start")
        self.theirs(G3)
        (self.fake / "go").touch()
        self.wait_for(lambda: (self.rundir / "g3/WAIT-USER").exists(), what="WAIT-USER")
        self.assertIn(" I.wait-install WAIT-USER ", self.journal_text().splitlines()[-1])
        self.assertEqual(self.calls("g3", "wait-install", ends=False), [])

    def test_lost_at_the_lanes_end(self):
        """Under lane.end's drive-label: its hold off isn't started."""
        self.rules([{"step": "drive-label", "skip": 2, "until": "go"}])     # (lane.start's, the row's)
        self.start(self.one())
        self.wait_for(lambda: len(self.calls("x13", "drive-label", ends=False)) == 3, what="lane.end's drive-label")
        self.assertIn(" lane.end START ", self.journal_text().splitlines()[-1])
        n = len(self.calls("x13", "hold", ends=False))
        self.theirs()
        (self.fake / "go").touch()
        self.wait_for(self.waits, what="WAIT-USER")
        self.bs1all("continue", "x13", "park", check=0)
        self.wait_done()
        self.assertEqual(len(self.calls("x13", "hold", ends=False)), n)
        self.assertEqual(self.the_claim()["machine_id"], "mac")

    def test_the_doubt_outlasts_a_stop_and_a_resume(self):
        """A phase 1 that failed, its row parked: stop, resume and stop again, the testbed silent, and the claim
        stays; only its own word that nothing runs ends the doubt."""
        silent = {"step": "where", "out": "WHERE=none"}
        self.rules([{"step": "phase1", "rc": 1, "times": 1, "out": "no phase1.exit"}, dict(silent, skip=1)])
        rid = self.start(self.one(lib("lib-y", "x13", "y-1", X13)))
        self.wait_for(self.waits, what="WAIT-USER")
        self.stopped()
        for _ in range(2):
            self.assertEqual(self.the_claim()["machine_id"], "test")
            self.assertIn("B.phase1", self.state("x13")["claim_doubt"])
            self.rules([silent])
            self.bs1all("resume", rid, check=0)
            self.wait_for(self.waits, what="WAIT-USER")
            self.stopped()
        self.rules([silent, {"step": "claim", "out": "JOB=idle\nWHAT=host"}])
        self.bs1all("resume", rid, check=0)
        self.wait_for(self.waits, what="WAIT-USER")
        self.stopped()
        self.assertIsNone(self.the_claim())
        self.assertIsNone(self.state("x13")["claim_doubt"])

    def test_the_doubt_about_a_parked_installer(self):
        """bootstrap --kexec passed, the wait for its installer didn't, the row is parked: as above."""
        silent = {"step": "where", "out": "WHERE=none"}
        self.rules([{"step": "wait-install", "rc": 1, "out": "no answer"}, dict(silent, skip=1)])
        rid = self.start(self.rows([kboot("bs-c", "g3"), lib("lib-y", "g3", "y-1", G3)], lanes=("g3",)))
        for _ in range(2):
            self.wait_for(lambda: (self.rundir / "g3/WAIT-USER").exists(), what="WAIT-USER")
            self.assertIn("bs-c", self.state("g3")["parked"])
            self.stopped()
            self.assertEqual(self.the_claim(G3)["machine_id"], "test")
            self.assertTrue(self.state("g3")["claim_doubt"])
            self.rules([silent])
            self.bs1all("resume", rid, check=0)
        self.wait_for(lambda: (self.rundir / "g3/WAIT-USER").exists(), what="WAIT-USER")

    def test_a_killed_lanes_doubt(self):
        """Killed in a cycle, resumed (the row is parked), stopped, twice: the claim stays."""
        self.rules([{"step": "cycle", "has": "x-1", "times": 1, "until": "never"}])
        rid = self.start(self.one(lib("lib-y", "x13", "y-1", X13)))
        self.wait_for(lambda: (self.fake / "at-x13-cycle").exists(), what="the cycle")
        for p in (self.rundir / "pid", self.rundir / "x13/pid"):
            os.kill(int(p.read_text()), signal.SIGKILL)
        (self.fake / "never").touch()
        time.sleep(0.5)
        self.rules([{"step": "where", "out": "WHERE=none"}])
        for _ in range(2):
            self.bs1all("resume", rid, check=0)
            self.wait_for(self.waits, what="WAIT-USER")
            self.stopped()
            self.assertEqual(self.the_claim()["machine_id"], "test")
            self.assertIn("interrupted", self.state("x13")["claim_doubt"])

    def test_a_state_file_from_before_the_doubt(self):
        self.rules([{"step": "where", "out": "WHERE=none"}])
        rid = self.start(self.one())
        self.wait_for(self.waits, what="WAIT-USER")
        self.stopped()
        p = self.rundir / "x13/state.json"
        st = json.loads(p.read_text())
        del st["claim_doubt"]
        p.write_text(json.dumps(st))
        self.rules([])
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1", self.wait_done())
        self.assertIsNone(self.the_claim())
        self.assert_no_driver_errors()

    def test_the_refresher_outlives_an_error(self):
        """claim.log can't be written, then rows.json can't be read, then the journal can't be written either: said
        where it can be, and once they are back the claim is refreshed on."""
        self.env["BS1_CLAIM_EVERY"] = "0.3"
        self.rules([{"step": "where", "times": 1, "out": "WHERE=none"}])
        self.start(self.one())
        self.wait_for(self.waits, what="WAIT-USER")

        def refreshed():
            n = len(self.history())
            self.wait_for(lambda: len(self.history()) >= n + 2, what="two refreshes")

        def said(words):
            self.wait_for(lambda: len([l for l in self.jlines() if l[2:4] == ("lane.claim", "FAIL") and words in l[4]]) >= 2,
                          what=f"{words!r}, twice")

        refreshed()
        log, rows, j = self.rundir / "x13/claim.log", self.rundir / "rows.json", self.rundir / "journal"
        log.unlink(missing_ok=True)
        log.mkdir()
        self.cut_off()
        said("wasn't refreshed")
        self.cut_off(False)
        log.rmdir()
        refreshed()
        rows.rename(self.rundir / "rows.away")
        said("FileNotFoundError")
        j.rename(self.rundir / "journal.away")
        j.mkdir()
        time.sleep(1)
        j.rmdir()
        (self.rundir / "journal.away").rename(j)
        (self.rundir / "rows.away").rename(rows)
        refreshed()
        self.assertNotIn("Exception in thread", self.driver_log())
        self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=1", self.wait_done())

    def test_unreachable_with_little_left(self):
        """Chopin gone, and less of the claim left than the next step needs: WAIT-USER, before the erase."""
        self.rules([{"step": "drive-info", "times": 1, "until": "go"}])
        self.start(self.one())
        self.wait_for(lambda: (self.fake / "at-x13-drive-info").exists(), what="drive-info")
        self.cut_off()
        rec = self.locks / f"{X13}.claim"
        rec.write_text(json.dumps(dict(json.loads(rec.read_text()), until=int(time.time()) + 200 * 60)))
        (self.fake / "go").touch()
        self.wait_for(self.waits, what="WAIT-USER")
        self.assertIn("needs 210 min", (self.rundir / "x13/WAIT-USER").read_text())     # a lane's cycle: 90 + 120
        self.assertEqual(self.calls("x13", "cycle", ends=False), [])
        self.cut_off(False)
        self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=1", self.wait_done())

    def test_not_kept_for_a_testbed_that_is_only_off(self):
        self.start(self.one())      # (the fake answers claim job with neither)
        self.wait_done()
        self.assertIsNone(self.the_claim())

    def test_unreachable_goes_on_with_the_record(self):
        self.rules([{"step": "cycle", "has": "x-1", "times": 1, "until": "go"}])
        self.start(self.one())
        self.wait_for(lambda: (self.fake / "at-x13-cycle").exists(), what="the cycle")
        (self.tmp / "claims").rename(self.tmp / "away")
        (self.tmp / "claims").write_text("")
        (self.fake / "go").touch()
        self.assertIn("passed=1", self.wait_done())
        self.assertTrue([l for l in self.jlines() if l[2] == "lane.claim" and "good until" in l[4]])
        self.assertTrue((self.locks / f"{X13}.claim").exists())     # not released: Chopin wasn't told

    def test_a_killed_lane_leaves_it(self):
        self.rules([{"step": "cycle", "has": "x-1", "times": 1, "until": "never"}])
        self.start(self.one())
        self.wait_for(lambda: (self.fake / "at-x13-cycle").exists(), what="the cycle")
        for p in (self.rundir / "pid", self.rundir / "x13/pid"):
            os.kill(int(p.read_text()), signal.SIGKILL)
        time.sleep(0.5)
        self.assertEqual(self.the_claim()["machine_id"], "test")
        (self.fake / "never").touch()


class TestInputsFromStore(Base):
    """An input no enabled host holds comes from vm-store (iso-store.md 3.3): inputs-ensure --host
    chopin for the rows' /bkoscratch/rebuild-inputs/NAME dirs, held for the install, released after."""

    def setUp(self):
        super().setUp()     # (Base's BS1ALL_INPUTS_ENSURE: the fake ENSURE)
        self.rules([{"step": "where", "out": "WHERE=rescue\nRESCUE=192.0.2.8", "times": 1}])

    def ensures(self):
        p = self.fake / "ensure.jsonl"
        return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []

    def test_ensured_on_chopin_held_for_the_install_then_released(self):
        rows = self.rows([boot("bs-k", "g3")], lanes=("g3",))
        (self.fake / "no-input").touch()
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        e = self.ensures()
        self.assertEqual(len(e), 2, e)
        tok = e[0][e[0].index("--token") + 1]
        self.assertRegex(tok, r"^bs1all-bs-k-\d+$")
        self.assertEqual(e[0], ["--host", "chopin", "--token", tok, "--hours", "3", "k"])   # (30 + 120) min
        self.assertEqual(e[1], ["--release", tok, "--host", "chopin"])
        b = self.calls("g3", "bootstrap")[0]
        self.assertIn("m@chopin.local:/bkoscratch/rebuild-inputs/k/k.iso", b["args"])
        ssh = [json.loads(l) for l in (self.fake / "ssh.jsonl").read_text().splitlines()]
        self.assertTrue(any("stat -Lc %s" in w[-1] for w in ssh))
        self.assertFalse(any("stat -c %s" in w[-1] for w in ssh))
        self.assert_no_driver_errors()

    def test_a_kexec_install_keeps_the_hold_until_it_ends_and_a_resume_takes_it_again(self):
        rows = self.rows([kboot("bs-k", "g3")], lanes=("g3",))
        (self.fake / "no-input").touch()
        self.rules([{"step": "wait-install", "sleep": 30}])
        rid = self.start(rows)
        self.wait_for(lambda: self.calls("g3", "wait-install", ends=False), what="wait-install to start")
        e = self.ensures()
        self.assertEqual([x[0] for x in e], ["--host"], e)          # not released while it installs
        tok = e[0][e[0].index("--token") + 1]
        TestRun.kill(self, "wait-install")
        self.rules([{"step": "where", "out": "WHERE=none"}])
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=1 parked=0", self.wait_done())
        e = self.ensures()
        self.assertEqual([x[0] for x in e], ["--host", "--host", "--release"], e)
        self.assertEqual(e[1][:4], ["--host", "chopin", "--token", tok])       # the replayed answer's hold again
        self.assertEqual(e[2], ["--release", tok, "--host", "chopin"])
        self.assert_no_driver_errors()

    def test_held_by_no_host_and_no_entry_parks_and_releases(self):
        rows = self.rows([boot("bs-k", "g3")], lanes=("g3",))
        (self.fake / "no-input").touch()
        (self.fake / "ensure-fails").touch()
        self.start(rows)
        self.assertIn("passed=0 parked=1", self.wait_done())
        self.assertEqual(self.state("g3")["parked"]["bs-k"]["step"], "I.inputs")
        e = self.ensures()
        self.assertEqual([x[0] for x in e], ["--host", "--release"])
        self.assertNotIn("bootstrap", [c["step"] for c in self.calls("g3")])

    def test_found_on_a_host_asks_nothing_of_the_store(self):
        rows = self.rows([boot("bs-k", "g3")], lanes=("g3",))
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        self.assertEqual(self.ensures(), [])

    def test_dry_run_says_it(self):
        rows = self.rows([boot("bs-k", "g3")], lanes=("g3",))
        p = self.bs1all("dry-run", "--rows", str(rows), "--lanes", "g3", check=0)
        self.assertIn("if none has it, inputs-ensure --host chopin k", p.stdout)
        self.assertEqual(self.ensures(), [])


class TestNotReady(Base):
    """A lane whose conf says TESTBED_READY=no (g3, out of use since 2027-01-01)."""

    def two(self):
        return self.rows([lib("lib-x", "x13", "x-1", X13), lib("lib-g", "g3", "g-1", G3)], lanes=("x13", "g3"))

    def nothing_ran(self):
        self.assertFalse((self.fake / "calls.jsonl").exists())
        self.assertFalse(self.home.exists(), "a run was made")
        self.assertFalse((self.tmp / "claims").exists(), "a claim was asked for")

    def test_start_leaves_it_out_and_says_so(self):
        self.confs(g3="no")
        p = self.bs1all("start", "--rows", str(self.two()), "--tools", str(self.tools), check=0)
        self.rundir = self.home / re.search(r"^RUNID=(\S+)", p.stdout, re.M).group(1)
        self.assertEqual(p.stdout.count("lane g3 left out: its testbed isn't ready (TESTBED_READY=no; the reason is in "
                                        f"{self.tmp / 'confs' / 'g3.conf'})\n"), 1, p.stdout)
        self.assertRegex(p.stdout, r"lanes x13 \(1 rows\)\n")
        self.assertIn("passed=1 parked=0", self.wait_done())
        self.assertEqual({c["lane"] for c in self.calls()}, {"x13"})
        self.assertEqual(json.loads((self.rundir / "run.json").read_text())["lanes"], ["x13"])
        self.assertFalse((self.rundir / "g3").exists())
        self.assertFalse((self.tmp / "claims" / G3).exists())
        self.assert_no_driver_errors()

    def test_named_it_is_refused(self):
        rows = str(self.two())
        for v in ("no", "", '"no"'):
            self.confs(g3=v)
            for words in (["start", "--tools", str(self.tools)], ["dry-run"], ["check"]):
                for named in (["--lanes", "g3"], ["--lanes", "x13,g3"], ["--only", "lib-g"], ["--only", "lib-x", "lib-g"]):
                    with self.subTest(ready=v, words=words[0], named=named):
                        p = self.bs1all(*words, "--rows", rows, *named, check=1)
                        self.assertRegex(p.stderr, r"^bs1-all: lane g3.*: its testbed isn't ready \(TESTBED_READY=")
                        self.assertEqual("lib-g" in p.stderr, "lib-g" in named)
        self.nothing_ran()

    def test_dry_run_and_check_leave_it_out(self):
        self.confs(g3="no")
        rows = str(self.two())
        for w in ("dry-run", "check"):
            out = self.bs1all(w, "--rows", rows, check=0).stdout
            self.assertEqual(out.count("lane g3 left out: "), 1, out)
            self.assertNotIn("== lane g3", out)
            self.assertEqual("== lane x13" in out, w == "dry-run")
            self.assertNotIn("left out", self.bs1all(w, "--rows", rows, "--lanes", "x13", check=0).stdout)
        self.nothing_ran()

    def test_no_lane_left(self):
        self.confs(g3="no")
        rows = self.rows([lib("lib-g", "g3", "g-1", G3)], lanes=("g3",))
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=1)
        self.assertIn("no lane is left: g3: its testbed isn't ready", p.stderr)
        self.nothing_ran()

    def test_ready_is_as_backshot1_reads_it(self):
        rows = str(self.two())
        for v in ("yes", '"yes"', "yes   # back"):
            self.confs(g3=v)
            self.assertIn("== lane g3", self.bs1all("dry-run", "--rows", rows, "--lanes", "g3", check=0).stdout)

    def test_resume_leaves_it_out_and_keeps_its_queue(self):
        """Taken out of use during a run: resume goes on with the others, and with it once it is back."""
        rows = self.two()
        self.rules([{"step": "where", "times": 2, "sleep": 2}])      # both lanes held at lane.start
        rid = self.start(rows)
        self.bs1all("stop", check=0)
        self.wait_for(lambda: "driver stopped: " in self.journal_text() and not (self.rundir / "pid").exists(),
                      what="the driver to stop")     # (no pid file yet, just after start)
        self.assertEqual((self.state("x13")["queue"], self.state("g3")["queue"]), (["lib-x"], ["lib-g"]))
        before = len(self.calls("g3"))
        self.confs(g3="no")
        p = self.bs1all("resume", rid, check=0)
        self.assertEqual(p.stdout.count("lane g3 left out, its queue kept: its testbed isn't ready"), 1, p.stdout)
        self.assertIn("passed=1 parked=0 waiting=0 left=1", self.wait_done())
        self.assertEqual(len(self.calls("g3")), before)
        self.assertEqual(self.state("g3")["queue"], ["lib-g"])
        self.assertTrue([l for l in self.jlines() if l[0] == "g3" and l[2] == "lane.end" and "left out" in l[4]])
        # Back in use, it goes on.
        self.confs()
        self.bs1all("resume", rid, check=0)
        self.assertIn("passed=2 parked=0", self.wait_done())
        self.assert_no_driver_errors()

    def test_resume_with_no_lane_left(self):
        self.rules([{"step": "where", "times": 1, "sleep": 2}])
        rid = self.start(self.rows([lib("lib-g", "g3", "g-1", G3)], lanes=("g3",)))
        self.bs1all("stop", check=0)
        self.wait_for(lambda: "driver stopped: " in self.journal_text() and not (self.rundir / "pid").exists(),
                      what="the driver to stop")     # (no pid file yet, just after start)
        self.confs(g3="no")
        p = self.bs1all("resume", rid, check=1)
        self.assertIn("no lane is left: g3: its testbed isn't ready", p.stderr)
        self.assertFalse((self.rundir / "pid").exists())


class TestController(Base):
    """Bigfoot (Linux) and the Mac as the controller."""

    def only_path(self, drop=()):
        """A PATH of links to what check and the driver run, from this machine or the stand-ins, less DROP."""
        d = self.tmp / "only"
        d.mkdir()
        path = self.env["PATH"]
        for t in TOOLS + ("sh", "ps", "git", "tar", "uname", "env"):
            if t in drop:
                continue
            w = sys.executable if t == "python3" else shutil.which(t, path=path)
            if w:
                os.symlink(w, d / t)
        return str(d)

    def awake_fake(self, name):
        d = self.tmp / "awake"
        d.mkdir(exist_ok=True)
        exe(d / name, AWAKE)
        return str(d)

    def awake_calls(self, name):
        p = self.fake / f"{name}.jsonl"
        return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []

    def one_row(self):
        return self.rows([lib("lib-x", "x13", "x-1", X13)], lanes=("x13",))

    def test_check_lists_what_is_missing_in_one_list(self):
        self.one_row()
        (self.keys / "rest-password").unlink()
        (self.keys / "id_ed25519").write_text("")
        self.env.update(PATH=self.only_path(drop=("bsdtar", "tar")), BS1ALL_PLATFORM="linux")
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=1)
        self.assertIn("MISSING (3):", p.stdout)
        self.assertIn("tool: libarchive's tar (bsdtar) (Debian: libarchive-tools)", p.stdout)
        self.assertIn(f"key: {self.keys / 'id_ed25519'} (make-keys)", p.stdout)
        self.assertIn(f"key: {self.keys / 'rest-password'}", p.stdout)
        self.assertIn("no testbed asked", p.stdout)
        self.assertFalse((self.fake / "calls.jsonl").exists(), "check ran backshot1")
        self.assertFalse((self.fake / "ssh.jsonl").exists(), "check ran ssh")
        self.assertFalse(self.home.exists(), "check kept state")

    def test_check_passes_and_names_the_mybig512_passphrase_only_when_wanted(self):
        self.one_row()
        (self.keys / "mybig512-disk-passphrase").unlink()
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=0)
        self.assertIn("MISSING: nothing", p.stdout)
        self.rows([lib("lib-m", "x13", "m-1", X13, unlock="mybig512-label")], lanes=("x13",))
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=1)
        self.assertIn("mybig512-disk-passphrase (bs1-import-library", p.stdout)

    def test_check_wants_chopin_local_to_resolve(self):
        self.one_row()
        self.env.update(BS1ALL_RESOLVE="", BS1ALL_PLATFORM="linux")
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=1)
        self.assertIn("MISSING (1):", p.stdout)
        self.assertIn("name: chopin.local doesn't resolve", p.stdout)
        self.assertIn("libnss-mdns with avahi", p.stdout)
        self.assertIn("ssh_config", p.stdout)
        self.assertIn("names looked up (no connection): chopin.local\n", p.stdout)
        self.assertFalse((self.fake / "ssh.jsonl").exists(), "check ran ssh")
        self.env.update(BS1ALL_RESOLVE="chopin.local")
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=0)
        self.assertIn("MISSING: nothing", p.stdout)

    def test_check_looks_up_the_inputs_hosts_only_for_a_bootstrap_row_never_a_testbed(self):
        hosts = json.loads((self.tmp / "hosts.json").read_text())
        hosts["hosts"] += [{"name": "cage", "ssh": "m@cage.local", "enabled": True},
                           {"name": "g3", "ssh": "root@g3.local", "enabled": True},
                           {"name": "choubox", "ssh": "m@choubox.local", "enabled": True}]
        (self.tmp / "hosts.json").write_text(json.dumps(hosts))
        self.rows([boot("boot-k", "x13")], lanes=("x13",))
        rows = str(self.tmp / "rows.json")
        p = self.bs1all("check", "--rows", rows)
        self.assertIn("names looked up (no connection): chopin.local, cage.local\n", p.stdout)
        for n in ("bigfoot", "off.local", "g3.local", "choubox"):
            self.assertNotIn(n, p.stdout.split("names looked up")[1].splitlines()[0])
        # one inputs host down: a note, the lookup asks the others
        self.env.update(BS1ALL_RESOLVE="chopin.local")
        p = self.bs1all("check", "--rows", rows)
        self.assertIn("doesn't resolve: cage.local", p.stdout)
        self.assertNotIn("name: ", p.stdout)
        # none resolves: missing
        self.env.update(BS1ALL_RESOLVE="")
        p = self.bs1all("check", "--rows", rows)
        self.assertIn("name: chopin.local doesn't resolve", p.stdout)
        self.assertIn("name: none of hosts.json's enabled hosts resolves (chopin.local, cage.local)", p.stdout)
        # a library row asks only chopin.local
        self.one_row()
        self.env.update(BS1ALL_RESOLVE="*")
        p = self.bs1all("check", "--rows", rows, check=0)
        self.assertIn("names looked up (no connection): chopin.local\n", p.stdout)

    def test_start_refuses_while_a_name_doesnt_resolve(self):
        rows = self.one_row()
        self.env.update(BS1ALL_RESOLVE="")
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=1)
        self.assertIn("chopin.local doesn't resolve", p.stderr)
        self.assertFalse((self.fake / "calls.jsonl").exists())

    def test_check_refuses_a_rest_password_with_a_newline(self):
        self.one_row()
        (self.keys / "rest-password").write_text("pw\n")
        p = self.bs1all("check", "--rows", str(self.tmp / "rows.json"), check=1)
        self.assertIn("isn't printable ASCII", p.stdout)

    def test_start_refuses_while_check_finds_something(self):
        rows = self.one_row()
        (self.keys / "known_hosts").unlink()
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=1)
        self.assertIn("the controller lacks 1 thing(s)", p.stderr)
        self.assertIn("known_hosts", p.stderr)
        self.assertFalse(self.home.exists() and [x for x in self.home.iterdir() if x.name != "latest"])
        self.assertFalse((self.fake / "calls.jsonl").exists())

    def test_dry_run_prints_the_check(self):
        rows = self.one_row()
        (self.keys / "rest-password").unlink()
        p = self.bs1all("dry-run", "--rows", str(rows), check=0)
        self.assertIn("bs1-all check: controller", p.stdout)
        self.assertIn("MISSING (1):", p.stdout)

    def test_linux_keeps_awake_by_systemd_inhibit(self):
        rows = self.one_row()
        del self.env["BS1ALL_CAFFEINATED"]
        self.env.update(BS1ALL_PLATFORM="linux", PATH=self.awake_fake("systemd-inhibit") + ":" + self.env["PATH"])
        rid = self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.awake_calls("systemd-inhibit")
        self.assertEqual(calls[0][-1], "true", "probed first")
        wrap = calls[-1]
        self.assertEqual(wrap[:4], ["--what=sleep:idle", "--mode=block", "--who=bs1-all", f"--why=BackShot1All run {rid}"])
        self.assertIn("_supervise", wrap)
        self.assertIn("keep-awake: systemd-inhibit --what=sleep:idle --mode=block", self.driver_log())
        self.assertFalse(self.awake_calls("caffeinate"))
        self.assert_no_driver_errors()

    def test_linux_inhibit_refused_runs_on_with_a_warning(self):
        rows = self.one_row()
        del self.env["BS1ALL_CAFFEINATED"]
        (self.fake / "systemd-inhibit-refused").touch()
        self.env.update(BS1ALL_PLATFORM="linux", PATH=self.awake_fake("systemd-inhibit") + ":" + self.env["PATH"])
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=0)
        self.rundir = self.home / re.search(r"^RUNID=(\S+)", p.stdout, re.M).group(1)
        self.assertIn("warning: systemd-inhibit refused (Failed to inhibit: Access denied)", p.stderr)
        self.assertIn("passed=1", self.wait_done())
        self.assertEqual(len(self.awake_calls("systemd-inhibit")), 1, "the probe alone")

    def test_linux_without_systemd_inhibit_runs_on_with_a_warning(self):
        rows = self.one_row()
        del self.env["BS1ALL_CAFFEINATED"]
        self.env.update(BS1ALL_PLATFORM="linux", PATH=self.only_path(drop=("systemd-inhibit",)))
        p = self.bs1all("start", "--rows", str(rows), "--tools", str(self.tools), check=0)
        self.rundir = self.home / re.search(r"^RUNID=(\S+)", p.stdout, re.M).group(1)
        self.assertIn("warning: no systemd-inhibit", p.stderr)
        self.assertIn("passed=1", self.wait_done())
        self.assertIn("keep-awake: no systemd-inhibit", self.driver_log())

    def test_mac_keeps_awake_by_caffeinate(self):
        rows = self.one_row()
        del self.env["BS1ALL_CAFFEINATED"]
        self.env.update(BS1ALL_PLATFORM="darwin", PATH=self.awake_fake("caffeinate") + ":" + self.env["PATH"])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        calls = self.awake_calls("caffeinate")
        self.assertEqual(len(calls), 1)
        self.assertEqual(calls[0][0], "-dims")
        self.assertIn("_supervise", calls[0])

    def test_rest_store_here_is_dfd_here(self):
        """On Bigfoot the store is a local directory: df'd here, never through Chopin."""
        rows = self.one_row()
        store = self.tmp / "store"
        store.mkdir()
        self.env["BS1ALL_REST_STORE"] = str(store)
        self.start(rows)
        wait = self.rundir / "x13" / "WAIT-USER"
        self.wait_for(lambda: wait.exists() or (self.rundir / "ALL-DONE").exists(), what="the end or WAIT-USER")
        if wait.exists():       # this machine's own disk under 200 GiB free
            self.assertIn("the REST store has", wait.read_text())
            self.bs1all("continue", "x13", "go", check=0)
        self.assertIn("passed=1", self.wait_done())
        ssh = (self.fake / "ssh.jsonl").read_text() if (self.fake / "ssh.jsonl").exists() else ""
        self.assertNotIn("df", ssh)
        free = [l for l in self.jlines() if l[2] == "B.rest-free" and l[3] == "OK"]
        self.assertTrue(free and free[0][4].startswith("AVAIL_KIB="), free)
        logs = list((self.rundir / "x13" / "logs" / "lib-x").glob("*-rest-free.log"))
        self.assertIn(f"# df -Pk {store}\n", logs[0].read_text())


if __name__ == "__main__":
    unittest.main()
