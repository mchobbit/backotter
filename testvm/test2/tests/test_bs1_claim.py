"""A testbed's claim across controllers (README.md, "Testbeds"): bs1-claim's
rules, backshot1's use of it, and the look at the testbed for a backup or
restore still running there.  Two controllers are two FARM_CLAIM_IDs over one
claim directory in T.  (bs1-all's and bs1-d7's use: test_bs1_all,
test_bs1_d7; the claim's own protocol: ottergrind/tests/test_farm_claim.)

No network, no machine: FARM_CLAIM_HOST=local, and test_bs1_testbeds' fakes."""

import fcntl
import importlib.machinery
import importlib.util
import json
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

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_testbeds as TB  # noqa: E402

A100, X13, RUN, BASH = TB.A100, TB.X13, TB.RUN, TB.BASH
CLAIM = TB.BS1 / "bs1-claim"
JOB_SH = re.search(r"^read -r -d '' JOB_SH <<'JOB_SH_EOF' \|\| true\n(.*?)^JOB_SH_EOF$", (TB.BS1 / "backshot1").read_text(), re.M | re.S).group(1)


class Claims:
    """The claims in T/claims, for both kinds of test."""

    def claim_file(self, serial=A100):
        return self.t / "claims" / serial / "claim.json"

    def the_claim(self, serial=A100):
        p = self.claim_file(serial)
        return json.loads(p.read_text()) if p.exists() else None

    def history(self, serial=A100):
        p = self.t / "claims" / serial / "history.log"
        return p.read_text().splitlines() if p.exists() else []

    def put(self, mid="mac", serial=A100, hours=5.0):
        """Another controller's claim (hours < 0: expired)."""
        p = self.claim_file(serial)
        p.parent.mkdir(parents=True, exist_ok=True)
        end = int(time.time() + hours * 3600)
        p.write_text(json.dumps({"v": 1, "owner": "mac-main", "machine": "macbook", "machine_id": mid, "user": "u",
                                 "purpose": "backshot1 phase2 kaos", "expires_epoch": end,
                                 "expires": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(end))}))

    def assert_names_the_holder(self, text):
        for w in ("mac-main", "macbook", "backshot1 phase2 kaos", self.the_claim()["expires"]):
            self.assertIn(w, text)

    def record(self, serial=A100):
        return self.locks / f"{serial}.claim"

    def age_record(self, **kw):
        rec = json.loads(self.record().read_text())
        rec.update(kw)
        self.record().write_text(json.dumps(rec))

    def cut_off(self, off=True):
        """Chopin unreachable, or back: here, a claim directory that can't be used."""
        a, b = self.t / "claims", self.t / "claims.away"
        if off:
            if a.exists():
                a.rename(b)
            a.write_text("")
        else:
            a.unlink()
            if b.exists():
                b.rename(a)


class Tool(Claims, unittest.TestCase):
    """bs1-claim by itself, with a backshot1 that only says JOB=."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-claim-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.locks = self.t / "locks"
        TB.exe(self.t / "backshot1", '#!/bin/sh\necho "$*" >>"$T/asked"\ncat "$T/job"\n')
        self.job("idle")

    def job(self, state):
        (self.t / "job").write_text(f"JOB={state}\nWHAT=bs1-restore, pid 7, on the stick\n")

    def asked(self):
        p = self.t / "asked"
        return p.read_text().splitlines() if p.exists() else []

    def go(self, op, *args, mid="bigfoot", serial=A100, **env):
        e = {"PATH": os.environ["PATH"], "HOME": str(self.t), "T": str(self.t), "BS1_LOCK_DIR": str(self.locks),
             "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": mid, "TESTBED_CLAIM_DIR": str(self.t / "claims"), **env}
        if op in ("hold", "release"):
            args = ("--backshot1", str(self.t / "backshot1"), "--conf", "a100", *args)
        if op == "hold":
            args = ("--purpose", "backshot1 phase1", *args)
        return subprocess.run([sys.executable, "-B", str(CLAIM), op, serial, "--name", "a100", *args], env=e,
                              capture_output=True, text=True, timeout=60)

    def ok(self, r):
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    def test_hold_is_quiet_and_for_12_hours(self):
        r = self.ok(self.go("hold"))
        self.assertEqual((r.stdout, r.stderr), ("", ""))
        c = self.the_claim()
        self.assertEqual((c["hours"], c["machine_id"], c["purpose"]), (12, "bigfoot", "backshot1 phase1"))
        self.assertTrue(c["owner"])
        self.ok(self.go("hold", FARM_CLAIM_OWNER="linux-og"))       # another session, with a label
        self.assertEqual(self.the_claim()["owner"], "linux-og")
        rec = json.loads(self.record().read_text())
        self.assertLess(rec["until"], self.the_claim()["expires_epoch"])
        self.assertEqual(self.asked(), [])

    def test_a_longer_limit_makes_a_longer_claim(self):
        for args, env, hours in ((("--limit", "1200"), {}, 22), ((), {"BS1_PHASE1_LIMIT": "900"}, 17), ((), {"BS1_RESTORE_LIMIT": "x"}, 12),
                                 ((), {"BS1_ZIMAOS_BACKUP_TIMEOUT": "72000"}, 22), (("--limit", "99999"), {}, 72)):
            with self.subTest(args=args, env=env):
                self.ok(self.go("hold", *args, **env))
                self.assertEqual(self.the_claim()["hours"], hours)
                self.ok(self.go("release"))

    def test_never_cut_short_and_the_record_agrees(self):
        """A 22 h claim (a long step's): another session's 12 h ones leave its end where it was, here too."""
        self.ok(self.go("hold", "--limit", "1200"))
        end = self.the_claim()["expires_epoch"]
        for op in ("hold", "refresh"):
            self.ok(self.go(op))
            c = self.the_claim()
            self.assertEqual((c["expires_epoch"], c["hours"]), (end, 22), op)
            self.assertAlmostEqual(json.loads(self.record().read_text())["until"], end - 60, delta=5)
        self.cut_off()
        self.ok(self.go("hold", "--need", "1200"))      # by the record

    def test_cut_off_a_new_step_needs_time(self):
        """2 h on the record, or the step's own limit; wait-install starts nothing.  Too little is said."""
        self.ok(self.go("hold"))
        self.cut_off()
        for left, step, more, env, rc in (
                (125, "reboot", (), {}, 0), (115, "reboot", (), {}, 3), (125, "", (), {}, 0), (115, "", (), {}, 3),
                (305, "phase1", (), {}, 0), (295, "phase1", (), {}, 3), (295, "phase1", (), {"BS1_PHASE1_LIMIT": "240"}, 0),
                (305, "phase2", (), {}, 0), (295, "phase2", (), {}, 3), (125, "phase2", (), {"BS1_RESTORE_LIMIT": "90"}, 0),
                (115, "phase2", (), {"BS1_RESTORE_LIMIT": "90"}, 3), (425, "cycle", (), {}, 0), (415, "cycle", (), {}, 3),
                (245, "phase1-offline", (), {}, 0), (235, "phase1-offline", (), {}, 3),
                (205, "bootstrap", ("--need", "200"), {}, 0), (195, "bootstrap", ("--need", "200"), {}, 3),
                (115, "bootstrap", ("--need", "30"), {}, 3), (5, "wait-install", (), {}, 0)):
            with self.subTest(left=left, step=step, env=env):
                self.age_record(until=int(time.time()) + left * 60)
                r = self.go("hold", "--step", step, *more, **env)
                self.assertEqual(r.returncode, rc, r.stderr)
                self.assertIn("is good only until" if rc else "going on with the one this controller took", r.stderr)
        self.age_record(until=int(time.time()) + 600)
        self.assertEqual(self.go("refresh").returncode, 3)      # what runs isn't stopped: only said
        self.assertIn("WITHOUT A CLAIM", self.ok(self.go("hold", BS1_IGNORE_CLAIM="1")).stderr)

    def test_a_testbed_that_cant_say(self):
        """It answers, but not what runs there: no takeover, no release."""
        self.put(hours=-1)
        self.job("unlisted")
        r = self.go("hold")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("the testbed answers and it can't be told", r.stderr)
        self.assertEqual(self.the_claim()["machine_id"], "mac")
        self.assertEqual(self.go("release", mid="mac").returncode, 2)
        self.assertEqual(self.the_claim()["machine_id"], "mac")

    def slow(self, first=""):
        """A probe that takes 40 s: its pid, which leads a group of its own, and its child's in T/pids."""
        TB.exe(self.t / "backshot1", f'#!/bin/sh\n{first}\nsleep 40 &\necho "$$ $!" >"$T/pids.new"; mv "$T/pids.new" "$T/pids"\nwait\n')

    def gone(self, pid):
        for _ in range(100):
            try:
                os.kill(pid, 0)
                # Ended, but not waited for by a parent that has gone (a container's PID 1).
                if Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] == "Z":
                    return True
            except ProcessLookupError:
                return True
            except FileNotFoundError:
                pass        # no /proc (macOS), or it ended since the kill: the next kill tells
            time.sleep(0.05)
        return False

    def test_a_signal_ends_the_probe_too(self):
        self.slow()
        other = subprocess.Popen(["sleep", "40"])       # not the probe's: left alone
        self.addCleanup(lambda: (other.kill(), other.wait()))
        e = {"PATH": os.environ["PATH"], "HOME": str(self.t), "T": str(self.t), "BS1_LOCK_DIR": str(self.locks), "FARM_CLAIM_HOST": "local",
             "FARM_CLAIM_ID": "bigfoot", "TESTBED_CLAIM_DIR": str(self.t / "claims")}
        for sig in (signal.SIGTERM, signal.SIGHUP):
            with self.subTest(sig=sig):
                (self.t / "pids").unlink(missing_ok=True)
                self.put(hours=-1)
                p = subprocess.Popen([sys.executable, "-B", str(CLAIM), "hold", A100, "--name", "a100", "--purpose", "p", "--backshot1",
                                      str(self.t / "backshot1"), "--conf", "a100"], env=e, stderr=subprocess.DEVNULL)
                try:
                    end = time.time() + 30
                    while not (self.t / "pids").exists() and time.time() < end:
                        time.sleep(0.05)
                    pids = [int(x) for x in (self.t / "pids").read_text().split()]
                    p.send_signal(sig)
                    self.assertEqual(p.wait(timeout=20), -sig)
                finally:
                    p.kill()
                    p.wait()
                self.assertTrue(all([self.gone(x) for x in pids]))
                self.assertIsNone(other.poll())
                self.assertEqual(self.the_claim()["machine_id"], "mac")

    def test_the_probe_is_bounded(self):
        """No answer in PROBE_LIMIT; or, once the testbed answered, no list of what runs there."""
        loader = importlib.machinery.SourceFileLoader("bs1_claim", str(CLAIM))
        mod = importlib.util.module_from_spec(importlib.util.spec_from_loader("bs1_claim", loader))
        loader.exec_module(mod)
        self.assertEqual(mod.PROBE_LIMIT, 300)
        mod.PROBE_LIMIT = 1
        os.environ["T"] = str(self.t)
        self.addCleanup(os.environ.pop, "T")
        a = type("A", (), {"serial": A100, "name": "a100", "backshot1": str(self.t / "backshot1"), "conf": "a100"})
        for first, state in (("", "unknown"), ("echo AT=host", "unlisted")):
            with self.subTest(state=state):
                self.slow(first)
                t0 = time.time()
                got, what = mod.Claim(None, a).job()
                self.assertLess(time.time() - t0, 20)
                self.assertEqual(got, state)
                self.assertIn("in 1 s", what)
                self.assertTrue(all([self.gone(int(x)) for x in (self.t / "pids").read_text().split()]))

    def test_held_by_another(self):
        """Refused whatever the record or the override says; the record goes."""
        self.ok(self.go("hold"))
        self.put()
        for env in ({}, {"BS1_IGNORE_CLAIM": "1"}):
            r = self.go("hold", **env)
            self.assertEqual(r.returncode, 2)
            self.assert_names_the_holder(r.stderr)
            self.assertFalse(self.record().exists())
        self.assertEqual(self.the_claim()["machine_id"], "mac")
        self.cut_off()
        self.assertEqual(self.go("hold").returncode, 3)

    def test_the_expired_claim_of_another(self):
        for state, rc, says in (("running", 2, "still runs on the testbed (bs1-restore, pid 7, on the stick)"),
                                ("unknown", 0, "COULDN'T BE CHECKED"), ("idle", 0, "nothing runs on the testbed")):
            with self.subTest(state=state):
                self.put(hours=-1)
                self.job(state)
                r = self.go("hold")
                self.assertEqual(r.returncode, rc, r.stderr)
                self.assertIn(says, r.stderr)
                self.assertIn("mac-main", r.stderr)
                self.assertEqual(self.the_claim()["machine_id"], "bigfoot" if rc == 0 else "mac")
        self.assertEqual(self.asked(), ["--on a100 claim job"] * 3)

    def test_our_own_expired_claim(self):
        self.put(mid="bigfoot", hours=-1)
        self.ok(self.go("hold"))
        self.assertEqual(self.asked(), [])

    def test_unreachable(self):
        self.cut_off()
        r = self.go("hold")
        self.assertEqual(r.returncode, 3)
        self.assertIn("no live claim of its own on record", r.stderr)
        r = self.ok(self.go("hold", BS1_IGNORE_CLAIM="1"))
        self.assertIn("WITHOUT A CLAIM", r.stderr)
        self.assertFalse(self.record().exists())
        self.assertEqual(self.go("hold", BS1_IGNORE_CLAIM="yes").returncode, 3)
        self.cut_off(False)
        self.ok(self.go("hold"))
        self.cut_off()
        r = self.ok(self.go("hold"))
        self.assertIn("WARNING", r.stderr)
        self.assertIn("good until", r.stderr)
        # Not another machine's record, nor one run out, nor one from the future (the clock set back), nor a broken one.
        self.assertEqual(self.go("hold", mid="mac").returncode, 3)
        good = self.record().read_text()
        for kw in ({"until": int(time.time()) - 1}, {"at": int(time.time()) + 600}, {"until": "x"}):
            with self.subTest(**kw):
                self.age_record(**kw)
                self.assertEqual(self.go("hold").returncode, 3)
                self.record().write_text(good)
        self.ok(self.go("hold"))

    def test_refresh(self):
        self.assertEqual(self.go("refresh").returncode, 2)      # never takes one
        self.ok(self.go("hold"))
        self.ok(self.go("refresh"))
        self.assertEqual(self.the_claim()["purpose"], "backshot1 phase1")
        self.cut_off()
        r = self.go("refresh")
        self.assertEqual(r.returncode, 3)
        self.assertIn("good until", r.stderr)
        self.cut_off(False)
        self.put()
        r = self.go("refresh")
        self.assertEqual(r.returncode, 2)
        self.assertIn("ISN'T THIS CONTROLLER'S ANY MORE", r.stderr)
        self.assertFalse(self.record().exists())

    def test_release(self):
        self.ok(self.go("release"))     # none
        self.assertEqual(self.asked(), [])
        self.ok(self.go("hold"))
        self.job("running")
        r = self.go("release")
        self.assertEqual(r.returncode, 2)
        self.assertIn("bs1-restore, pid 7", r.stderr)
        self.assertEqual(r.stdout, "JOB=running\n")
        self.job("unknown")
        self.assertEqual(self.go("release", "--if-idle").returncode, 2)
        self.assertEqual((self.the_claim()["machine_id"], self.record().exists()), ("bigfoot", True))
        r = self.ok(self.go("release"))
        self.assertIn("couldn't be checked", r.stderr)
        self.assertEqual((self.the_claim(), self.record().exists()), (None, False))
        self.job("idle")
        self.ok(self.go("hold"))
        self.assertEqual(self.ok(self.go("release", "--if-idle")).stdout, "JOB=idle\n")
        self.assertIsNone(self.the_claim())
        self.put()
        self.assertEqual(self.go("release").returncode, 2)
        self.assertEqual(self.the_claim()["machine_id"], "mac")
        self.cut_off()
        self.assertEqual(self.go("release").returncode, 3)

    def test_show(self):
        self.ok(self.go("hold"))
        r = self.ok(self.go("show"))
        self.assertIn("(this controller's)", r.stdout)
        self.assertIn("its claim, good until", r.stdout)
        r = self.ok(self.go("show", mid="mac"))
        self.assertIn("(another machine's)", r.stdout)
        self.assertIn("no live claim", r.stdout)

    def test_hostile_serials(self):
        for s in ("..", ".", "a/b", "../../x", ".lock", "a b", "a\n"):
            with self.subTest(serial=s):
                r = self.go("hold", serial=s, BS1_IGNORE_CLAIM="1")
                self.assertEqual(r.returncode, 3)
        self.assertEqual(sorted(p.name for p in self.t.iterdir()), ["backshot1", "job"])

    def test_the_ssh_to_chopin(self):
        """Bounded, without the lock's fd 9, the caller's stdin untouched."""
        (self.t / "bin").mkdir()
        TB.exe(self.t / "bin/ssh", '#!/bin/bash\nfor l; do :; done\n{ printf "%s\\n" "$*" | head -n 1; ls /proc/self/fd 2>/dev/null | grep -x 9; } >"$T/ssh"\n'
                                   'exec sh -c "$l"\n')
        with open(self.t / "x.lock", "w") as f:
            os.dup2(f.fileno(), 9)
            os.set_inheritable(9, True)
            try:
                r = subprocess.run([sys.executable, "-B", str(CLAIM), "hold", A100, "--name", "a100", "--purpose", "p", "--backshot1", "x", "--conf", "y"],
                                   env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "HOME": str(self.t), "T": str(self.t), "FARM_CLAIM_ID": "b",
                                        "BS1_LOCK_DIR": str(self.locks), "FARM_CLAIM_HOST": "chopin", "FARM_CLAIM_SSH": "m@fake.invalid",
                                        "TESTBED_CLAIM_DIR": str(self.t / "claims")},
                                   capture_output=True, text=True, timeout=60, pass_fds=(9,), input="the caller's")
            finally:
                os.close(9)
        self.assertEqual(r.returncode, 0, r.stderr)
        said = (self.t / "ssh").read_text().splitlines()
        self.assertEqual(len(said), 1, said)        # no fd 9
        for w in ("BatchMode=yes", "ConnectTimeout=8", "m@fake.invalid"):
            self.assertIn(w, said[0])


SSH_JOB = r"""#!/bin/bash
# JOB_SH for real, against T/proc, as on Linux wherever the test runs (macOS
# would list its own processes); the rest is test_bs1_testbeds' ssh.
for l; do case $l in root@*|backotter@*) who=$l ;; esac; done
case $l in
*'sh -s -- ') if [ -d "$T/m/${who#*@}" ] && [ -d "$T/proc" ] && { [ -e "$T/m/${who#*@}/stick" ] || [ "${who%@*}" = root ]; }; then
    echo "$who job" >>"$T/log"; { echo 'uname() { echo Linux; }'; sed "s#/proc/#$T/proc/#g"; } | sh -s; exit; fi ;;
esac
exec "$T/bin/ssh.tb" "$@"
"""


# The job list's end: the connection lost (255), or what its shell made of it.
CUT = SSH_JOB.replace("sh -s; exit; fi", 'sh -s | sed "$(cat "$T/keep")"; exit "$(cat "$T/rc")"; fi')
assert CUT != SSH_JOB


class Driver(Claims, TB.Case):
    """backshot1 itself."""

    def setUp(self):
        super().setUp()
        (self.t / "bin/ssh").rename(self.t / "bin/ssh.tb")
        TB.exe(self.t / "bin/ssh", SSH_JOB)
        self.machine("a100.local", A100)
        self.procs({12: ["sshd"]})

    def procs(self, procs):
        shutil.rmtree(self.t / "proc", ignore_errors=True)
        for pid, args in {"self": ["sh"], **procs}.items():
            (self.t / "proc" / str(pid)).mkdir(parents=True)
            (self.t / "proc" / str(pid) / "cmdline").write_bytes(b"".join(a.encode() + b"\0" for a in args))

    def on(self, mid, *args, **env):
        return self.go(*args, FARM_CLAIM_ID=mid, **env)

    def on_sleep(self, text):
        TB.exe(self.t / "on-sleep", "#!/bin/sh\n" + text)

    def test_two_controllers(self):
        r, _ = self.on("bigfoot", "phase1", FARM_CLAIM_OWNER="linux-og")
        self.assertEqual(r.returncode, 0, r.stderr)
        c = self.the_claim()                    # it outlives the step
        self.assertEqual((c["machine_id"], c["owner"], c["purpose"], c["hours"]), ("bigfoot", "linux-og", "backshot1 phase1", 12))
        for args in (*TB.WRITES, ["cycle", RUN, "1", "--erase-serial", A100]):
            with self.subTest(args=args):
                r, log = self.on("mac", *args, HOME=str(self.t / "mac"))
                self.assertEqual((r.returncode, log), (1, []))      # nothing asked of the testbed
                for w in ("linux-og", "backshot1 phase1", c["expires"], "nothing done"):
                    self.assertIn(w, r.stderr)
        self.assertEqual(self.the_claim(), c)
        # Another testbed is free, and here another session goes on.
        self.machine("x13.local", X13)
        self.assertEqual(self.on("mac", "release-drive", conf="x13")[0].returncode, 0)
        r, _ = self.on("bigfoot", "release-drive", FARM_CLAIM_OWNER="another-label")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_words_without_the_lock_take_no_claim(self):
        self.put()
        for args in (["list"], ["preflight"], ["unlock"], ["plan", RUN], ["wait-host"], ["macs"], ["claim", "show"], ["claim", "job"]):
            with self.subTest(args=args):
                r, _ = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.history(), [])
        self.assertFalse((self.locks / f"{A100}.lock").exists())

    def test_the_local_lock_comes_first(self):
        self.locks.mkdir(parents=True)
        with open(self.locks / f"{A100}.lock", "w") as f:
            f.write("pid 1, another")
            f.flush()
            fcntl.flock(f, fcntl.LOCK_EX)
            for args in (["phase1"], ["claim", "release"]):
                r, _ = self.go(*args)
                self.assertEqual(r.returncode, 1)
                self.assertIn("is driving a100: pid 1, another", r.stderr)
        self.assertFalse((self.t / "claims").exists())

    def test_a_nested_call_leaves_the_claim_alone(self):
        """One that inherited fd 9: its caller has the claim."""
        self.locks.mkdir(parents=True)
        with open(self.locks / f"{A100}.lock", "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = subprocess.run([BASH, "-c", f'exec 9<&{f.fileno()}; exec "$@"', "x", BASH, str(self.here / "backshot1"), "release-drive"],
                               env=self.env(), pass_fds=(f.fileno(),), capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.t / "claims").exists())

    def for_a_cycle(self):
        self.saved_copy(A100)
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")

    def test_cycle_refreshes_between_its_steps(self):
        self.for_a_cycle()
        r, _ = self.go("cycle", RUN, "1", "--erase-serial", A100)
        hist = [ln.split()[1] for ln in self.history()]
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # Its own take, and one before each of its six steps; none by the steps themselves.
        self.assertEqual(hist, ["take"] + ["refresh"] * 6, r.stdout + r.stderr)
        self.assertTrue(self.the_claim()["purpose"].startswith(f"backshot1 cycle {RUN}"))

    def test_cycle_stops_before_the_next_step_once_the_claim_is_lost(self):
        """Forced by the user elsewhere: the step under way ends, no further one starts."""
        self.for_a_cycle()
        self.put()
        theirs = self.claim_file().rename(self.t / "theirs")
        self.on_sleep(f'cp "{theirs}" "{self.claim_file()}"\n')
        r, log = self.go("cycle", RUN, "1", "--erase-serial", A100)
        self.assertEqual(r.returncode, 1)
        self.assertIn("round 1's plan not started", r.stderr)
        self.assert_names_the_holder(r.stderr)
        self.assertTrue(any("bs1-to-stick" in ln for ln in log), log)
        self.assertFalse(any("bs1-restore" in ln for ln in log), log)

    def test_a_long_step_refreshes_as_it_polls(self):
        r, _ = self.go("phase1", "--detach", BS1_CLAIM_EVERY="0", BS1_PHASE1_LIMIT="900")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([ln.split()[1] for ln in self.history()][:2], ["take", "refresh"])
        self.assertEqual((self.the_claim()["purpose"], self.the_claim()["hours"]), ("backshot1 phase1 --detach", 17))

    def test_a_failed_refresh_stops_nothing(self):
        self.on_sleep('[ -f "$T/claims" ] || { mv "$T/claims" "$T/claims.away"; : >"$T/claims"; }\n')
        (self.t / "polls").write_text("")
        TB.exe(self.t / "bin/ssh.tb", (self.t / "bin/ssh.tb").read_text().replace(
            "*'phase1.exit 2>'*)", "*'phase1.exit 2>'*) echo x >>\"$T/polls\"; [ \"$(wc -l <\"$T/polls\")\" -ge 3 ] || exit 0;"))
        r, _ = self.go("phase1", "--detach", BS1_CLAIM_EVERY="0")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("claim wasn't refreshed", r.stderr)
        self.assertIn(f"RUN={RUN}", r.stdout)

    def test_unreachable(self):
        self.cut_off()
        r, log = self.go("phase1")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("Chopin can't be asked", r.stderr)
        r, _ = self.go("phase1", BS1_IGNORE_CLAIM="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("WITHOUT A CLAIM", r.stderr)
        self.cut_off(False)
        self.assertEqual(self.go("phase1")[0].returncode, 0)
        self.cut_off()
        r, _ = self.go("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("going on with the one this controller took", r.stderr)
        self.age_record(until=int(time.time()) - 1)
        r, log = self.go("phase1")
        self.assertEqual((r.returncode, log), (1, []))

    RESTORE = ["bash", "-c", 'bash "$0" "$@"; echo $? >/run/backotter/restore.exit', "/mnt/bs1-backup/backshot1/bs1-restore",
               "--erase-serial", A100, "--load-wipes", RUN]

    def test_taking_over_with_a_job_running(self):
        """On the installed system, or on a stick this controller has never seen."""
        for where in ("host", "stick"):
            with self.subTest(where=where):
                self.put(hours=-1)
                self.procs({12: ["sshd"], 345: self.RESTORE})
                if where == "stick":
                    shutil.rmtree(self.t / "m")
                    (self.t / "m").mkdir()
                    self.machine("192.0.2.54", A100)
                    (self.t / "m/192.0.2.54/stick").write_text("")
                    self.state(A100)
                    (self.t / f"tmp/backshot1-state-{A100}/rescue-ip").write_text("192.0.2.54\n")
                r, log = self.go("phase2", RUN)
                self.assertEqual(r.returncode, 1, r.stderr)
                self.assertIn(f"(bs1-restore, pid 345, on the {'installed system' if where == 'host' else 'stick'})", r.stderr)
                self.assertEqual([ln for ln in log if not ln.endswith("check") and "test ! -e" not in ln and "test -e /cdrom" not in ln
                                  and not ln.endswith("job")], [])
                self.assertEqual(self.the_claim()["machine_id"], "mac")

    def cut(self, keep, rc):
        """What of the list comes (a sed script), and ssh's exit."""
        TB.exe(self.t / "bin/ssh", CUT)
        (self.t / "keep").write_text(keep)
        (self.t / "rc").write_text(str(rc))

    def test_a_job_seen_before_the_connection_ended_runs(self):
        self.put(hours=-1)
        self.procs({12: ["sshd"], 345: self.RESTORE})
        self.cut("/DONE/d", 255)
        r, log = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("(bs1-restore, pid 345, on the installed system)", r.stderr)
        self.assertFalse([ln for ln in log if "bs1-restore" in ln or "bs1-to-stick" in ln], log)
        self.assertEqual(self.the_claim()["machine_id"], "mac")
        r, _ = self.go("claim", "job")
        self.assertEqual(r.stdout.splitlines()[:2], ["AT=host", "JOB=running"])

    def test_the_connection_lost_with_nothing_seen(self):
        self.put(hours=-1)
        self.cut("d", 255)
        r, _ = self.go("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("COULDN'T BE CHECKED", r.stderr)
        self.assertIn("the connection to the installed system ended", r.stderr)
        self.assertEqual(self.the_claim()["machine_id"], "test")

    def test_a_testbed_that_answers_but_cant_list(self):
        for keep, rc in (("d", 1), ("d", 0), ("/DONE/d", 127)):
            with self.subTest(rc=rc):
                self.put(hours=-1)
                self.cut(keep, rc)
                r, log = self.go("phase1")
                self.assertEqual(r.returncode, 1, r.stderr)
                self.assertIn(f"the installed system answers, but its processes can't be listed (exit {rc})", r.stderr)
                self.assertFalse([ln for ln in log if "bs1-backup" in ln], log)
                self.assertEqual(self.the_claim()["machine_id"], "mac")

    def test_cut_off_with_little_left(self):
        """No erase is started that the claim wouldn't outlast; a cycle under way stops before its phase2, not after."""
        self.for_a_cycle()
        self.assertEqual(self.go("release-drive")[0].returncode, 0)
        self.cut_off()
        self.age_record(until=int(time.time()) + 200 * 60)
        for args in (["phase2", RUN], ["cycle", RUN, "1", "--erase-serial", A100]):
            r, log = self.go(*args)
            self.assertEqual((r.returncode, log), (1, []))
            self.assertIn("is good only until", r.stderr)
        r, _ = self.go("release-drive")
        self.assertEqual(r.returncode, 0, r.stderr)
        r, _ = self.go("cycle", RUN, "1", "--erase-serial", A100, BS1_RESTORE_LIMIT="60")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_taking_over_an_idle_or_silent_testbed(self):
        self.put(hours=-1)
        r, _ = self.go("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("nothing runs on the testbed", r.stderr)
        self.assertEqual(self.the_claim()["machine_id"], "test")
        self.put(hours=-1)
        shutil.rmtree(self.t / "m/a100.local")
        r, _ = self.go("phase1")
        self.assertIn("COULDN'T BE CHECKED", r.stderr)
        self.assertIn("neither a100's installed system nor its stick answers", r.stderr)
        self.assertEqual(self.the_claim()["machine_id"], "test")

    def test_release(self):
        self.assertEqual(self.go("phase1")[0].returncode, 0)
        self.procs({345: self.RESTORE})
        r, _ = self.go("claim", "release")
        self.assertEqual(r.returncode, 2)
        self.assertIn("pid 345", r.stderr)
        self.procs({12: ["sshd"]})
        r, _ = self.on("mac", "claim", "release")
        self.assertEqual(r.returncode, 2)
        r, _ = self.go("claim", "release")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.the_claim())
        for args in (["claim"], ["claim", "take"], ["claim", "release", "--force"]):
            self.assertEqual(self.go(*args)[0].returncode, 2)

    def test_a_hostile_serial(self):
        for s in ("..", ".", "-x", ".lock"):
            with self.subTest(serial=s):
                r, log = self.go("phase1", conf=self.conf(INTERNAL_SERIAL=s), BS1_IGNORE_CLAIM="1")
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn("no claim on a100", r.stderr)
        self.assertFalse((self.t / "claims").exists())


class Job(unittest.TestCase):
    """JOB_SH, on this machine's own /proc or a made one."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-job-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_no_list_isnt_an_empty_one(self):
        """/proc or ps that shows nothing: no DONE."""
        (self.t / "proc/self").mkdir(parents=True)
        (self.t / "proc/self/cmdline").write_text("")
        (self.t / "proc/7").mkdir()
        TB.exe(self.t / "uname", "#!/bin/sh\necho $OS\n")
        TB.exe(self.t / "ps", "#!/bin/sh\nexit 0\n")
        for os_ in ("Linux", "FreeBSD"):
            r = subprocess.run(["sh", "-s", "--"], input=JOB_SH.replace("/proc/", f"{self.t}/proc/"), capture_output=True, text=True, timeout=60,
                               env={**os.environ, "OS": os_, "PATH": f"{self.t}:{os.environ['PATH']}"})
            self.assertEqual((r.returncode, r.stdout), (1, ""), os_)

    def run_(self, script=JOB_SH, **env):
        r = subprocess.run(["sh", "-s", "--"], input=script, capture_output=True, text=True, timeout=60, env={**os.environ, **env})
        self.assertEqual((r.returncode, r.stdout.splitlines()[-1]), (0, "DONE"), r.stderr)
        return r.stdout.splitlines()[:-1]

    def cases(self):
        d = "/mnt/bs1-backup/backshot1"
        return {1: (["/sbin/init"], ""), 2: (["bash", "-c", "x", "/run/backotter", "bash", f"{d}/bs1-backup"], "bs1-backup"),
                3: (["bash", f"{d}/bs1-restore", "--erase-serial", "S", "--plan-only", "R"], ""),
                4: (["bash", f"{d}/bs1-backup", "--preflight"], ""), 5: (["bash", f"{d}/bs1-restore", "--erase-serial", "S", "R"], "bs1-restore"),
                6: (["sh", "-c", f'exec bash "$d/backshot1/bs1-verify" x'], ""), 7: (["bash", "/run/bs1-bootstrap/bs-k.run"], "bs-k.run"),
                8: (["bash", "./kubuntu-bootstrap.sh", "S"], "kubuntu-bootstrap.sh"), 9: (["bash", f"{d}/bs1-zimaos", "backup"], "bs1-zimaos"),
                10: (["bash", "-c", "y", "bs1-d7-bg", "/run/bs1-d7/rlib.sh"], "a bs1-d7 job"), 11: ([], ""),
                # The drive's mount points aren't the script...
                20: (["ntfs-3g", "/dev/sdb4", "/mnt/bs1-backup"], ""), 21: (["fsck.ext4", "/run/bs1-backup"], ""),
                22: (["umount", "/var/mnt/bs1-backup"], ""), 23: (["mount.fuse", "/dev/sdb4", "/var/run/bs1-backup"], ""),
                # ... which runs from wherever the drive is: Aeon's /run, ostree's /var/mnt, a desktop's mount, FreeBSD's bash;
                30: (["bash", "/run/bs1-backup/backshot1/bs1-backup"], "bs1-backup"),
                31: (["bash", "/var/mnt/bs1-backup/backshot1/bs1-backup"], "bs1-backup"),
                32: (["bash", "/run/media/liveuser/bs1-x13/backshot1/bs1-backup"], "bs1-backup"),
                33: (["/usr/local/bin/bash", "/media/BS1BSD/backshot1/bs1-backup"], "bs1-backup"),
                # by hand, from its own directory; pushed.
                34: (["bash", "bs1-backup"], "bs1-backup"), 35: (["bash", "./bs1-backup"], "bs1-backup"),
                36: (["bash", "bs1-restore", "--erase-serial", "S", "R"], "bs1-restore"),
                37: (["bash", "/run/bs1-nodrive.Ab12Cd/bs1-zimaos", "live"], "bs1-zimaos"),
                38: (["bash", "kaos-bootstrap.sh", "S"], "kaos-bootstrap.sh")}

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux's /proc")
    def test_linux(self):
        for pid, (args, _) in self.cases().items():
            (self.t / "proc" / str(pid)).mkdir(parents=True)
            (self.t / "proc" / str(pid) / "cmdline").write_bytes(b"".join(a.encode() + b"\0" for a in args))
        (self.t / "proc/self").mkdir()
        (self.t / "proc/self/cmdline").write_text("")
        got = self.run_(JOB_SH.replace("/proc/", f"{self.t}/proc/"))
        self.assertEqual(sorted(got), sorted(f"RUNNING {p} {w}" for p, (_, w) in self.cases().items() if w))

    def test_freebsd(self):
        (self.t / "bin").mkdir()
        TB.exe(self.t / "bin/uname", "#!/bin/sh\necho FreeBSD\n")
        TB.exe(self.t / "bin/ps", '#!/bin/sh\n[ "$*" = "-axww -o pid= -o args=" ] || exit 1\ncat "$PS"\n')
        (self.t / "ps").write_text("".join(f"{p:5} {' '.join(a) or '[kernel]'}\n" for p, (a, _) in self.cases().items()))
        got = self.run_(PATH=f"{self.t}/bin:{os.environ['PATH']}", PS=str(self.t / "ps"))
        self.assertEqual(sorted(got), sorted(f"RUNNING {p} {w}" for p, (_, w) in self.cases().items() if w))

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux's /proc")
    def test_a_real_process(self):
        """The one that runs is found, and the script never finds itself."""
        s = self.t / "bs1-restore"
        s.write_text("sleep 60\n:\n")
        p = subprocess.Popen(["bash", str(s), "--erase-serial", "S", "R"], start_new_session=True)
        try:
            time.sleep(0.3)
            self.assertIn(f"RUNNING {p.pid} bs1-restore", self.run_())
        finally:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
        self.assertNotIn(f"RUNNING {p.pid} bs1-restore", self.run_())


if __name__ == "__main__":
    unittest.main()
