"""What the night does to the world, each in one method, so that the tests put a fake in its place."""

import json
import os
import shutil
import signal
import subprocess
import time

from . import CHECKOUT, HERE, TEST2, data
from .moved import Git

LABEL = "linux-og"
PURPOSE = "NightOtter"
CLAIM_HOURS = 3                      # a night that dies frees the farm this much later
STORE_GRACE_S = 180                  # below the service's TimeoutStopSec
GOING_DOWN_S = 75                    # a machine that goes down gives its users' services 2 minutes


def state_root():
    return os.environ.get("NIGHTOTTER_ROOT") or os.path.expanduser("~/backotter-work/nightotter")


class Living:
    """A running `t2 batch` of NightOtter's whose night died, as far as night.follow() needs a process."""

    def __init__(self, bid, pid):
        from t2lib import batch, mac_root
        self.bid, self.pid, self.lock, self.returncode = bid, pid, batch.DriverLock(mac_root()), None

    def poll(self):
        h = self.lock.held()
        if h is None or h.get("batch") != self.bid or h.get("pid") != self.pid:
            self.returncode = 0
        return self.returncode

    def terminate(self):
        if self.poll() is None:          # (the lock is still its own, so the PID is)
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass


class Ops:
    checkout = CHECKOUT
    root = None

    def __init__(self):
        self.root = state_root()

    # -- the clock
    def now(self):
        return time.time()

    def sleep(self, s):
        time.sleep(s)

    # -- the checkout
    def git(self, *args, repo=None):
        r = subprocess.run(["git", "-C", repo or self.checkout, *args], stdin=subprocess.DEVNULL, capture_output=True,
                           text=True)
        return r.returncode, r.stdout.strip()

    def reexec(self, argv):
        os.execv(argv[0], argv)

    # -- the farm
    def claim(self, verb, started=None):
        """(exit code, text, the claim or None) of farm-claim VERB for this night.  Never --force.  STARTED: for
        refresh and release, the start of the claim that this night's take got: farm-claim changes no other,
        because every session of this machine has the same label."""
        argv = [os.path.join(self.checkout, "testvm", "ottergrind", "farm-claim"), verb, "--owner", LABEL]
        if verb == "take":
            argv += ["--purpose", PURPOSE]
        if verb in ("take", "refresh"):
            argv += ["--hours", str(CLAIM_HOURS)]
        if verb in ("refresh", "release"):
            if not started:
                return 2, "no claim of this night is on record", None
            argv += ["--if-started", started, "--if-purpose", PURPOSE]
        try:
            r = subprocess.run(argv + ["--json"], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
        except subprocess.TimeoutExpired:
            return 3, "farm-claim gave no answer in 90 s", None
        try:
            d = json.loads(r.stdout)
            return r.returncode, str(d.get("said") or ""), d.get("claim") if d.get("live") and d.get("mine") else None
        except (ValueError, AttributeError):
            return r.returncode or 3, r.stderr.strip() or "farm-claim said nothing", None

    def hosts(self):
        return data.default_hosts()

    def stamps(self, hosts):
        return data.stamps(hosts)

    def living(self, mine):
        """The running batch whose lock names one of MINE (batch ids), or None."""
        from t2lib import batch, mac_root
        h = batch.DriverLock(mac_root()).held() or {}
        return Living(h["batch"], h["pid"]) if h.get("batch") in mine and isinstance(h.get("pid"), int) else None

    def in_unit(self):
        return os.environ.get("NIGHTOTTER_UNIT") == "1"

    def start_unit(self, unit, args, name, log):
        """(exit code, text) of systemd-run for `nightotter ARGS` as UNIT, its output in LOG.  The unit has the
        settings of the night's own service, so that a trial tries the same."""
        home = os.path.expanduser("~")
        props = []
        with open(os.path.join(HERE, "systemd", "nightotter.service")) as f:
            for ln in f.read().split("[Service]", 1)[1].splitlines():
                k, eq, v = ln.partition("=")
                if eq and not ln.startswith("#") and k not in ("ExecStart", "Restart"):
                    props += ["-p", f"{k}={v.replace('%h', home)}"]
        env = {k: v for k, v in os.environ.items() if k.startswith("NIGHTOTTER_")}
        env.update(NIGHTOTTER_UNIT="1", NIGHTOTTER_NAME=name)
        r = subprocess.run(["systemd-run", "--user", "--quiet", "--collect", f"--unit={unit}", *props, "-p", f"StandardOutput=append:{log}",
                            "-p", f"StandardError=append:{log}", *(f"--setenv={k}={v}" for k, v in sorted(env.items())),
                            os.path.join(HERE, "nightotter"), *args], stdin=subprocess.DEVNULL, capture_output=True, text=True)
        return r.returncode, r.stderr.strip()

    def obstacles(self, mine=()):
        """Why no run may start here: another session's batch, t2 lock or unfinished run.  MINE: this
        night's own runs."""
        from t2lib import batch, mac_root, run
        root, out = mac_root(), []
        b = batch.DriverLock(root).held()          # (not the beacon: its PID may be another program's by now)
        if b is not None:
            out.append(f"batch {b.get('batch') or '?'} is running")
        for fam in run.RUN_PREFIX:
            lk = run.FamilyLock(fam, root)
            if lk.held():
                out.append(f"run {(lk.holder() or {}).get('run', '?')} holds the {fam} lock")
        return out + [f"run {r} is unfinished" for r in self.unfinished(mine)]

    def unfinished(self, but=()):
        """The t2 runs that t2 would wait for: begun, with no report, and changed in the last 12 hours."""
        from t2lib import mac_root, run
        return run.unfinished_runs(None, mac_root(), exclude=tuple(but))

    def world(self, hosts, say):
        return data.read(hosts, self.now(), say=say, nights=os.path.join(self.root, "nights"))[0]

    def updatable(self, hosts):
        """The guests t2 would update now (its own 7-day rule, holds and the rest)."""
        p = data.t2_plan(["GuestTest2", "update"], hosts)
        return {data.guest_of(c["cell"]) for c in p["cells"] if c["status"] == "due"}

    def holds(self):
        """{guest: why} on hold, by the hosts' version or by origin/main; Refused when either can't be read."""
        return data.holds(Git(self.checkout))

    # -- t2's batches
    def batch_dir(self, bid):
        from t2lib import mac_root
        return os.path.join(mac_root(), "batches", bid)

    def batch_state(self, bid):
        """None (no such batch), "open" (not reported yet) or "done"."""
        d = self.batch_dir(bid)
        if not os.path.isdir(d):
            return None
        return "done" if os.path.exists(os.path.join(d, "report.txt")) else "open"

    def batch_runs(self, bid):
        """The t2 runs of a batch's entries."""
        try:
            with open(os.path.join(self.batch_dir(bid), "state.json")) as f:
                return [e["run"] for e in json.load(f)["entries"].values() if e.get("run")]
        except (OSError, ValueError, KeyError):
            return []

    def refused(self, bid):
        """{entry id: why} of a batch's entries that t2 started nothing of."""
        try:
            with open(os.path.join(self.batch_dir(bid), "state.json")) as f:
                return {i: e.get("note") or f"the entry ended {e['status']}" for i, e in json.load(f)["entries"].items()
                        if e.get("status") == "REFUSED" or (e.get("status") == "ERROR" and not e.get("run"))}
        except (OSError, ValueError, KeyError):
            return {}

    def batch(self, args, log):
        """A running `t2 batch ARGS`, its output in LOG.  In a session of its own: only this night signals it."""
        env = dict(os.environ, T2_NOTIFY="0", T2_BATCH_STOP_WAIT="240")
        f = open(log, "a")
        try:
            return subprocess.Popen([os.path.join(TEST2, "t2"), "batch", *args], stdin=subprocess.DEVNULL, stdout=f,
                                    stderr=subprocess.STDOUT, env=env, start_new_session=True)
        finally:
            f.close()

    def summary(self, bid):
        """The rows of a batch's summary.tsv."""
        import csv
        try:
            with open(os.path.join(self.batch_dir(bid), "summary.tsv"), newline="") as f:
                return list(csv.DictReader(f, delimiter="\t"))
        except OSError:
            return []

    def ledger(self):
        return data.read_ledger()

    # -- the store, on Chopin
    def store_list(self):
        return data.read_store()

    def store(self, args, timeout, tick=lambda: None):
        """(exit code, text) of `vm-store ARGS` on Chopin, ended there by timeout(1) after TIMEOUT s.  TICK()
        is called meanwhile; what it raises waits up to STORE_GRACE_S (less when this machine goes down) for the
        command, then leaves it."""
        import tempfile
        from t2lib import hostrun
        argv = hostrun.ssh_base() + [hostrun.dest(data.MAIN_HOST), f"timeout -k 60 {int(timeout)} {data.STORE} {args}"]
        with tempfile.TemporaryFile("w+") as out, tempfile.TemporaryFile("w+") as errs:
            p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=errs, text=True, start_new_session=True)
            end = time.time() + timeout + 120
            try:
                while p.poll() is None and time.time() < end:
                    tick()
                    time.sleep(0.5)
            except Exception:
                try:
                    p.wait(GOING_DOWN_S if self.shutting_down() else STORE_GRACE_S)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
                raise
            if p.poll() is None:
                p.kill()
                p.wait()
                return 255, f"no answer in {timeout} s"
            out.seek(0)
            errs.seek(0)
            text = out.read()
            return p.returncode, text if p.returncode == 0 else (text + "\n" + errs.read()).strip()

    # -- read only, for the report
    def facts(self, hosts):
        return data.read_facts(hosts)

    def promoted_holt(self):
        """The commit of the promoted bko-holt on Chopin, or None."""
        rc, text, _ = data.ssh(data.MAIN_HOST, "cat ~/backotter-work/holt-bin/linux/COMMIT")
        return text.strip() or None if rc == 0 else None

    def free_gb(self, hosts):
        """{host: GB free on /bkoscratch, or None}."""
        out = {}
        for h in hosts:
            rc, text, _ = data.ssh(h, "df -B1 --output=avail /bkoscratch | tail -1")
            out[h] = int(text) / 1e9 if rc == 0 and text.strip().isdigit() else None
        return out

    def notify(self, text):
        """(sent, why not): one phone message."""
        from t2lib import notify
        if os.environ.get("NIGHTOTTER_NOTIFY") == "0" or not notify.wanted():
            return False, "messages are turned off"
        path, why = notify.client()
        if path is None:
            return False, why
        text = " ".join(text.replace('"', "'").replace("\\", "/").split())[:900]
        try:
            r = subprocess.run([path, "-T", "BackOtter", "-m", text], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL, timeout=60)
        except (OSError, subprocess.TimeoutExpired) as e:
            return False, str(e)
        return r.returncode == 0, f"pushover.sh exited {r.returncode}"

    def shutting_down(self):
        exe = shutil.which("systemctl")
        if not exe:
            return False
        r = subprocess.run([exe, "is-system-running"], capture_output=True, text=True)
        return r.stdout.strip() == "stopping"
