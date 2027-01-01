"""What the night does to the world, each in one method, so that the tests put a fake in its place."""

import json
import os
import shutil
import subprocess
import time

from . import CHECKOUT, Refused, TEST2, data

LABEL = "linux-og"
PURPOSE = "NightOtter"
CLAIM_HOURS = 3                      # a night that dies frees the farm this much later
STORE_GRACE_S = 180                  # below the service's TimeoutStopSec
STORE = "~/backotter-work/testvm/vm-store"


def state_root():
    return os.environ.get("NIGHTOTTER_ROOT") or os.path.expanduser("~/backotter-work/nightotter")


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
    def claim(self, verb):
        """(exit code, text) of farm-claim VERB for this night.  Never --force."""
        argv = [os.path.join(self.checkout, "testvm", "ottergrind", "farm-claim"), verb, "--owner", LABEL]
        if verb == "take":
            argv += ["--purpose", PURPOSE]
        if verb in ("take", "refresh"):
            argv += ["--hours", str(CLAIM_HOURS)]
        if verb == "show":
            argv += ["--json"]
        try:
            r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=90)
        except subprocess.TimeoutExpired:
            return 3, "farm-claim gave no answer in 90 s"
        return r.returncode, (r.stdout.strip() or r.stderr.strip())

    def hosts(self):
        return data.default_hosts()

    def stamps(self, hosts):
        return data.stamps(hosts)

    def obstacles(self, mine=()):
        """Why no run may start here: another session's batch, t2 lock or unfinished run.  MINE: this
        night's own runs."""
        from t2lib import batch, mac_root, run
        root, out = mac_root(), []
        b = batch.read_beacon(root)
        if b:
            out.append(f"batch {b.get('batch')} is running")
        for fam in run.RUN_PREFIX:
            lk = run.FamilyLock(fam, root)
            if lk.held():
                out.append(f"run {(lk.holder() or {}).get('run', '?')} holds the {fam} lock")
        out += [f"run {r} is unfinished" for r in run.unfinished_runs(None, root, exclude=tuple(mine))]
        return out

    def world(self, hosts, say):
        return data.read(hosts, self.now(), say=say)[0]

    def updatable(self, hosts):
        """The guests t2 would update now (its own 7-day rule, holds and the rest)."""
        p = data.t2_plan(["GuestTest2", "update"], hosts)
        return {data.guest_of(c["cell"]) for c in p["cells"] if c["status"] == "due"}

    def holds(self):
        try:
            with open(os.path.join(TEST2, "holds.json")) as f:
                doc = json.load(f)
        except (OSError, ValueError):
            doc = None
        if not isinstance(doc, dict) or not isinstance(doc.get("guests"), dict):
            raise Refused("testvm/test2/holds.json can't be read")
        return set(doc["guests"])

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
    def store(self, args, timeout, tick=lambda: None):
        """(exit code, text) of `vm-store ARGS` on Chopin, ended there by timeout(1) after TIMEOUT s.  TICK()
        is called meanwhile; what it raises waits up to STORE_GRACE_S for the command, then leaves it."""
        import tempfile
        from t2lib import hostrun
        argv = hostrun.ssh_base() + [hostrun.dest(data.MAIN_HOST), f"timeout -k 60 {int(timeout)} {STORE} {args}"]
        with tempfile.TemporaryFile("w+") as out, tempfile.TemporaryFile("w+") as errs:
            p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=errs, text=True, start_new_session=True)
            end = time.time() + timeout + 120
            try:
                while p.poll() is None and time.time() < end:
                    tick()
                    time.sleep(0.5)
            except Exception:
                try:
                    p.wait(STORE_GRACE_S)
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
