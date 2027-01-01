"""The night: claim, try, update, boot check, publish, test, push, report (README.md, "A night").

Every step is written to nights/DATE/night.json as it ends, so a night that was cut off goes on where
it was.  t2 and t2 batch do the work on the farm; the night only says what, and when to stop.
"""

import fcntl
import json
import os
import re
import signal
import sys
import time

from . import HERE, Refused, batches, pick, report
from .ops import Ops, PURPOSE

START = "22:00"
CLAIM_TIMES = ("23:00", "00:00", "01:00")    # the first try is at the start
TRY_STARTS, UPDATES_BY = "00:00", "01:00"
STARTS, STOP, COLLECT_BY = "03:30", "04:30", "05:30"
PUSH_FROM, PUSH_TO = "00:30", "07:30"        # vm-store's own VM_STORE_WINDOW
PUSH_WAIT_S = 3600
REFRESH_S = 1800
POLL_S = 5
RETRY_REFUSED_S = 300
PUBLISH_S, RELINK_S, PUSH_S = 3600, 5400, 5400
UPDATE_MARGIN = 5                            # minutes


class Stopped(Exception):
    """A signal, or the claim was lost: no more steps, but the claim's release and the report."""


def read_json(path, default=None):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def write_json(path, doc):
    tmp = f"{path}.{os.getpid()}.tmp"
    with open(tmp, "w") as f:
        json.dump(doc, f, indent=1, sort_keys=True)
        f.write("\n")
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def night_date(now):
    """The evening a night belongs to: YYYYMMDD, yesterday's before noon."""
    d = time.localtime(now)
    if d.tm_hour < 12:
        d = time.localtime(time.mktime((d.tm_year, d.tm_mon, d.tm_mday - 1, 12, 0, 0, 0, 0, -1)))
    return time.strftime("%Y%m%d", d)


def clock(date, hhmm):
    """The epoch time of HH:MM in the night of DATE: that evening from noon on, else the next morning."""
    h, m = map(int, hhmm.split(":"))
    return time.mktime((int(date[:4]), int(date[4:6]), int(date[6:8]) + (h < 12), h, m, 0, 0, 0, -1))


def hhmm(t):
    return time.strftime("%H:%M", time.localtime(t))


class Lock:
    """One night at a time.  The descriptor survives the re-exec into another commit's script."""

    def __init__(self, root):
        self.path = os.path.join(root, "lock")
        fd = os.environ.pop("NIGHTOTTER_LOCK_FD", "")
        self.fd = int(fd) if fd.isdigit() and self._same(int(fd)) else os.open(self.path, os.O_RDWR | os.O_CREAT, 0o644)

    def _same(self, fd):
        try:
            a, b = os.fstat(fd), os.stat(self.path)
            return (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
        except OSError:
            return False

    def take(self):
        try:
            fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
        except OSError:
            return False

    def keep_for_exec(self):
        os.set_inheritable(self.fd, True)
        os.environ["NIGHTOTTER_LOCK_FD"] = str(self.fd)

    def close(self):
        os.close(self.fd)


class Night:
    def __init__(self, ops, name, date, limit=None, now_ok=False):
        self.ops, self.date, self.limit, self.now_ok = ops, date, limit, now_ok
        self.dir = os.path.join(ops.root, "nights", name)
        self.path = os.path.join(self.dir, "night.json")
        self.doc = read_json(self.path) or {"name": name, "date": date, "id": f"NightOtter-{name}", "limit": limit,
                                            "phases": {}, "notes": [], "publish": {}}
        self.signal = None
        self.refreshed = 0

    # -- its record
    def save(self):
        os.makedirs(self.dir, exist_ok=True)
        write_json(self.path, self.doc)

    def log(self, text):
        line = f"{time.strftime('%F %T', time.localtime(self.ops.now()))} {text}"
        print(f"nightotter: {text}", flush=True)
        os.makedirs(self.dir, exist_ok=True)
        with open(os.path.join(self.dir, "night.log"), "a") as f:
            f.write(line + "\n")

    def note(self, text):
        if text not in self.doc["notes"]:
            self.doc["notes"].append(text)
        self.log(text)
        self.save()

    def at(self, hhmm_):
        return clock(self.date, hhmm_)

    def batch_ids(self):
        return [p["batch"] for p in self.doc["phases"].values() if p.get("batch")]

    def runs(self):
        return [r for b in self.batch_ids() for r in self.ops.batch_runs(b)]

    # -- waiting, signals, the claim
    def check(self):
        if self.signal:
            raise Stopped(f"stopped by {self.signal}")

    def wait(self, until):
        while self.ops.now() < until:
            self.check()
            self.keep_claim()
            self.ops.sleep(min(POLL_S, max(0.1, until - self.ops.now())))
        self.check()

    def keep_claim(self):
        if not self.doc.get("claimed") or self.ops.now() - self.refreshed < REFRESH_S:
            return
        rc, text = self.ops.claim("refresh")
        if rc == 2:
            self.doc["claimed"] = False      # (not ours any more: not ours to release)
            self.save()
            raise Stopped(f"the farm claim was lost: {text[:160]}")
        # (Chopin out of reach: the claim stands for CLAIM_HOURS; asked again in 5 minutes)
        self.refreshed = self.ops.now() if rc == 0 else self.ops.now() - REFRESH_S + 300

    def take_claim(self):
        """True once the claim is this night's and nothing of another session is in the way.  Tried at
        the start and at CLAIM_TIMES."""
        mine = [r for n in [self] + nights(self.ops, before=self) for r in n.runs()]
        tries = [self.ops.now()] + [self.at(t) for t in CLAIM_TIMES if self.at(t) > self.ops.now()]
        why = None
        for k, t in enumerate(tries):
            self.wait(t)
            rc, text = self.ops.claim("take")
            if rc == 3:          # no answer: it may have been made all the same
                rc2, shown = self.ops.claim("show")
                rc = 0 if rc2 == 0 and self.is_mine(shown) else 3
            if rc == 0:
                self.doc["claimed"] = True
                self.refreshed = self.ops.now()
                self.save()
                why = "; ".join(self.ops.obstacles(mine)[:3])
                if not why:
                    return True
                self.release()
            else:
                why = f"the farm claim wasn't free: {text[:200]}" if rc == 2 else f"farm-claim failed: {text[:200]}"
            again = f"; again at {hhmm(tries[k + 1])}" if k + 1 < len(tries) else ""
            self.log(why + again)
        self.doc["reason"] = why
        return False

    @staticmethod
    def is_mine(shown):
        from .ops import LABEL
        try:
            d = json.loads(shown)
        except ValueError:
            return False
        c = d.get("claim") or {}
        return d.get("mine") is True and c.get("owner") == LABEL and c.get("purpose") == PURPOSE

    def take_claim_once(self):
        rc, text = self.ops.claim("take")
        self.doc["claimed"], self.refreshed = rc == 0, self.ops.now()
        self.save()
        if rc != 0:
            raise Refused(f"the farm claim wasn't free: {text[:200]}")

    def release(self):
        """Give back the claim, if this night's own take got it."""
        if not self.doc.get("claimed"):
            return
        rc, text = self.ops.claim("release")
        if rc == 0 or rc == 2:
            self.doc["claimed"] = False
            self.save()
        if rc != 0:
            self.note(f"the farm claim wasn't released ({text[:120]}): it ends by itself")

    def store(self, args, timeout):
        """vm-store on Chopin, the claim kept alive and signals heard meanwhile."""
        def tick():
            self.check()
            self.keep_claim()
        return self.ops.store(args, timeout, tick)

    # -- t2 batch
    def run_batch(self, phase, text=None, stop_starts=STARTS, stop_at=STOP, extra=(), collect=False):
        """The batch of PHASE to its end, or what the stop time leaves of it: its exit code.  One that is there
        already goes on; a phase that is done is not run again."""
        p = self.doc["phases"].setdefault(phase, {})
        bid = p.setdefault("batch", f"{self.doc['id']}-{phase}")
        state = self.ops.batch_state(bid)
        if state == "done":
            return p.get("rc", 0)
        if state is None and (text is None or collect):
            return None
        self.save()
        for again in (True, False):
            args = ["--stop-at", stop_at]
            args = (["resume", bid, "--stop-starts", "now"] + args) if collect else ["resume", bid] if state == "open" else \
                [self.write(phase, text), "--id", bid, "--stop-starts", stop_starts, *args, *extra]
            self.log("t2 batch " + " ".join(args))
            rc = self.follow(self.ops.batch(args, os.path.join(self.dir, "batch-output.log")))
            p["rc"] = rc
            self.save()
            self.check()
            if rc != 2 or self.ops.batch_state(bid) is not None or not again:
                break
            # (refused: a host too hot or too full for a moment, a run that began just now)
            self.log(f"{phase}: refused; once more in {RETRY_REFUSED_S // 60} minutes")
            self.wait(self.ops.now() + RETRY_REFUSED_S)
        if rc == 2 and self.ops.batch_state(bid) is None:
            self.note(f"t2 batch refused the {phase} batch: {self.last_words()}")
        return rc

    def write(self, phase, text):
        os.makedirs(self.dir, exist_ok=True)
        path = os.path.join(self.dir, f"{phase}.batch")
        with open(path, "w") as f:
            f.write(text)
        return path

    def last_words(self):
        try:
            with open(os.path.join(self.dir, "batch-output.log"), errors="replace") as f:
                lines = [x.strip() for x in f.read()[-4000:].splitlines() if x.strip()]
        except OSError:
            return "nothing said"
        return " / ".join(lines[-3:])[:300] if lines else "nothing said"

    def follow(self, p):
        """P's exit code, the claim kept alive meanwhile.  A signal, or the claim's loss, TERMs it once: the
        batch then stops its own t2 runs, and the jobs on the hosts finish."""
        told = None
        while p.poll() is None:
            if told is None:
                try:
                    self.check()
                    self.keep_claim()
                except Stopped as e:
                    told = e
                    p.terminate()
            self.ops.sleep(POLL_S if told is None else 1)
        if told:
            raise told
        return p.returncode

    # -- the steps
    def choose(self, hosts):
        if self.doc.get("choice"):
            return
        w = self.ops.world(hosts, self.log)
        nt = pick.pick(w, self.ops.now(), self.limit)
        if not nt.choices:
            raise Refused("no guest can run")
        self.doc["choice"] = nt.to_json()
        self.doc["runnable"] = {g.name: sorted(g.cells) for g in w.runnable()}
        self.doc["hosts"], self.doc["down"] = list(w.hosts), list(w.down)
        self.doc["update_min"] = {c.name: c.guest.update for c in nt.choices if c.guest.update is not None}
        self.doc["notes"] += [n for n in w.notes if n not in self.doc["notes"]]
        if w.down:
            self.doc["notes"].append(f"left out, no answer: {', '.join(w.down)}")
        self.save()
        self.log(f"{len(nt.choices)} guests: {', '.join(nt.names())}"
                 + (f"; and {len(nt.extras)} tests of GateTest2, ImgTest2 and +rescue" if nt.extras else ""))

    def guests(self, *update):
        return [g["guest"] for g in self.doc["choice"]["guests"] if not update or g["update"] in update]

    def no_update(self, guest, why):
        self.doc.setdefault("not_updated", {}).setdefault(guest, why)

    def step_try(self):
        names = self.guests("try")
        if not names or "update" in self.doc["phases"]:
            return
        if self.doc["phases"].get("try") is None and self.ops.now() >= self.at(TRY_STARTS):
            for g in names:
                self.no_update(g, "no time left for the try it needs first")
            return
        self.run_batch("try", batches.try_file(names, self.doc["hosts"]), stop_starts=TRY_STARTS)

    def step_update(self):
        for g in self.doc["choice"]["guests"]:
            if g["update"] == "no" and g["update_why"]:
                self.no_update(g["guest"], g["update_why"])
        want = self.guests("yes", "try")
        if not want:
            return
        if "update" not in self.doc["phases"]:
            room = (self.at(UPDATES_BY) - self.ops.now()) / 60 - UPDATE_MARGIN
            can = self.ops.updatable(self.doc["hosts"]) if room > 0 else set()
            todo, used = [], []
            for g in want:
                m = self.doc["update_min"].get(g) or 0
                if room <= 0 or (g in can and pick.pack(used + [m]) > room):
                    self.no_update(g, f"it couldn't end by {UPDATES_BY}")
                elif g not in can:
                    self.no_update(g, "its try gave no PASS" if g in self.guests("try") else "t2 doesn't update it now")
                else:
                    todo.append(g)
                    used.append(m)
            if not todo:
                self.save()
                return
            self.doc["updating"] = todo
            # nothing of the update starts when its longest job could not end in time
            last = max(self.at(UPDATES_BY) - 60 * max(used), self.ops.now() + 120)
            self.run_batch("update", batches.update_file(todo, self.doc["hosts"]), stop_starts=hhmm(last),
                           extra=("--allow-update",))
        else:
            self.run_batch("update")
        merged = {}
        runs = set(self.ops.batch_runs(self.doc["phases"]["update"]["batch"]))
        for r in self.ops.ledger():
            x = r.get("extra") or {}
            if r.get("run") in runs and x.get("merged") is True and x.get("generation_after"):
                merged[r["cell"].split(":", 1)[1]] = x["generation_after"]
            elif r.get("run") in runs and r.get("kind") == "run" and not x.get("merged"):
                self.no_update(r["cell"].split(":", 1)[1],
                               "nothing new" if r.get("verdict") == "PASS" else ((r.get("fails") or ["failed"])[0])[:90])
        for g in merged:
            (self.doc.get("not_updated") or {}).pop(g, None)
        for g in self.doc.get("updating") or []:
            if g not in merged:
                self.no_update(g, "the update didn't run")
        self.doc["merged"] = merged
        self.save()

    def step_boot(self):
        merged = self.doc.get("merged")
        if merged and (self.ops.now() < self.at(STARTS) or "boot" in self.doc["phases"]):
            self.run_batch("boot", batches.boot_file(sorted(merged), self.doc["hosts"], "chopin"))

    def booted(self):
        """{guest: PASS, TO-CLASS or FAIL...} of the boot check, by the ledger."""
        from t2lib import report as t2report
        p = self.doc["phases"].get("boot")
        runs = set(self.ops.batch_runs(p["batch"])) if p else set()
        out = {}
        for r in sorted((r for r in self.ops.ledger() if r.get("run") in runs and r.get("kind") == "run"),
                        key=lambda r: str(r.get("t"))):
            g = r["cell"].split(":", 1)[1]
            x = r.get("extra") or {}
            want = (self.doc.get("merged") or {}).get(g)
            # (a boot of another state of the guest proves nothing of this one)
            same = not x.get("generation_before") or x["generation_before"] == want
            out[g] = t2report.shown(r) if same else "another version"
        return out

    def step_publish(self):
        """Publish the guests merged tonight whose boot check is a PASS or waits for log lines only; then
        relink the caches to them."""
        merged = self.doc.get("merged") or {}
        done = self.doc["publish"]
        todo = [g for g in sorted(merged) if g not in done]
        if todo:
            boot, held = self.booted(), self.ops.holds()
            rc, text = self.store("list --json", 120)
            try:
                known = {g for g, vs in json.loads(text).items() if any(v.get("latest") for v in vs)} if rc == 0 else None
            except (ValueError, AttributeError):
                known = None
        for g in todo:
            self.check()
            self.keep_claim()
            if self.doc.get("store_full"):
                done[g] = "no: the store has no room"
            elif g in held:
                done[g] = "no: on hold"
            elif boot.get(g) not in ("PASS", "TO-CLASS"):
                done[g] = f"no: the boot check {'gave ' + boot[g] if g in boot else 'did not run'}"
            elif known is None:
                done[g] = "no: the store's list can't be read"
            elif g not in known:
                done[g] = "no: the store never had it"
            else:
                rc, text = self.store(f"publish {g} --no-relink --expect-generation {merged[g]}", PUBLISH_S)
                last = (text.strip().splitlines() or ["nothing said"])[-1][:100]
                done[g] = "yes" if rc == 0 else f"no: exit {rc}: {last}"
                if rc == 4:
                    self.doc["store_full"] = True
                    done[g] = "no: the store has no room"
            self.log(f"publish {g}: {done[g]}")
            self.save()
        new = sorted(g for g, v in done.items() if v == "yes")
        if new and "relink" not in self.doc:
            rc, text = self.store("relink-caches " + " ".join(new), RELINK_S)
            self.doc["relink"] = rc
            self.save()
            if rc != 0:
                self.note({3: "a host was busy or down when the caches were linked to the new versions: it has the old ones",
                           4: "a cache host has no room for the new versions: it tests the old ones"}.get(
                               rc, f"linking the caches failed (exit {rc})"))

    def step_test(self):
        if "test" not in self.doc["phases"] and self.ops.now() >= self.at(STARTS) - 60:
            self.note(f"no time for the tests: nothing starts after {STARTS}")
            return
        ran = {c for ph in ("try", "boot") for c in self.results(ph)}
        cells = [c for g in self.doc["choice"]["guests"] for c in g["cells"] if c not in ran]
        text = batches.test_file(cells, self.doc["choice"]["extras"], self.doc["hosts"])
        if text:
            self.run_batch("test", text)

    def results(self, phase):
        """{cell: row} of a phase's batch that ended with a result."""
        p = self.doc["phases"].get(phase) or {}
        return {r["cell"]: r for r in (self.ops.summary(p["batch"]) if p.get("batch") else [])
                if r.get("cell") not in (None, "", "-") and r.get("verdict") not in ("NOT-RUN", "SKIPPED", "BLOCKED", "LOST")}

    def step_collect(self, until=COLLECT_BY):
        """What the stop time cut off: wait for the jobs still on the hosts, and start nothing."""
        for ph, p in self.doc["phases"].items():
            if p.get("batch") and self.ops.batch_state(p["batch"]) == "open" and self.ops.now() < self.at(until) - 60:
                self.run_batch(ph, stop_at=until, collect=True)
                if self.ops.batch_state(p["batch"]) == "open":
                    self.note(f"jobs of the {ph} batch still run or weren't collected: the next night does it")

    def step_push(self):
        """The store's new versions to Bigfoot, by Chopin, in the store's own hours."""
        if self.doc.get("push"):
            return
        now = self.ops.now()
        if now < self.at(PUSH_FROM) and "yes" not in self.doc["publish"].values():
            self.doc["push"] = "nothing new tonight"
            return
        if now < self.at(PUSH_FROM):
            if self.at(PUSH_FROM) - now > PUSH_WAIT_S:
                self.doc["push"] = f"no: it may only run from {PUSH_FROM} to {PUSH_TO}; the next night copies them"
                return
            self.wait(self.at(PUSH_FROM) + 5)
        elif now >= self.at(PUSH_TO):
            self.doc["push"] = f"no: it was past {PUSH_TO}; the next night copies them"
            return
        self.log("copying the store to Bigfoot (Chopin does it)")
        rc, text = self.store("push", min(PUSH_S, self.at(PUSH_TO) - self.ops.now()))
        last = (text.strip().splitlines() or ["nothing said"])[-1][:120]
        self.doc["push"] = "yes" if rc == 0 else f"no: {'it took too long' if rc == 124 else f'exit {rc}: {last}'}"
        self.save()

    # -- the whole
    def prepare(self):
        """The hosts and the commit they have; this script must be that commit's (go() checks it out first)."""
        want = self.ops.hosts()
        st = self.ops.stamps(want)
        up = [h for h in want if st[h] is not None]
        if not up:
            raise Refused("no host answers")
        if len({st[h] for h in up}) != 1:
            raise Refused("the hosts have different versions: " + ", ".join(f"{h} {st[h]}" for h in up))
        rc, full = self.ops.git("rev-parse", "--verify", "-q", f"{st[up[0]]}^{{commit}}")
        if rc != 0:
            raise Refused(f"the hosts' version {st[up[0]]} isn't a commit known here")
        if self.ops.git("merge-base", "--is-ancestor", full, "refs/remotes/origin/main")[0] != 0:
            raise Refused(f"the hosts' version {st[up[0]]} isn't part of origin/main")
        if self.ops.git("cat-file", "-e", f"{full}:testvm/nightotter/nightotter")[0] != 0:
            raise Refused(f"the hosts' version {st[up[0]]} is from before NightOtter: sync them to a newer commit first")
        return up, full

    def go(self, lock=None):
        """The night, to its report.  0: it ran; 1: it was skipped or cut off."""
        outcome = "done"
        try:
            self.doc.setdefault("started", self.ops.now())
            self.doc.pop("outcome", None)
            if self.ops.now() >= self.at(STARTS) and not self.doc.get("choice"):
                raise Refused(f"too late: nothing starts after {STARTS}")
            up, commit = self.prepare()
            if self.ops.git("rev-parse", "HEAD")[1] != commit:
                self.checkout(commit, lock)
            self.doc["commit"] = commit
            self.save()
            if not self.take_claim():
                raise Refused(self.doc.get("reason") or "the farm claim wasn't free")
            if self.prepare() != (up, commit):
                raise Refused("the hosts or their version changed while the night waited for the farm claim")
            self.collect_others()
            self.choose(up)
            for step in (self.step_try, self.step_update, self.step_boot, self.step_publish, self.step_test,
                         self.step_collect, self.step_push):
                self.check()
                step()
        except Refused as e:
            outcome = "skipped" if not self.doc.get("choice") else "cut off"
            self.doc["reason"] = str(e)
        except Stopped as e:
            outcome = "cut off"
            self.doc["reason"] = str(e)
        except Exception as e:     # noqa: BLE001 - the claim's release and the report come whatever broke
            outcome = "cut off"
            self.doc["reason"] = f"{type(e).__name__}: {e}"
            import traceback
            self.log(traceback.format_exc())
        finally:
            self.release()
        self.end(outcome)
        return 0 if outcome == "done" else 1

    def dry(self):
        """What go() would do, by what is known now: no claim, no record, nothing started."""
        try:
            self.prepare()
        except Refused as e:
            print(f"nightotter: the night would be skipped now: {e}\n")
        w = self.ops.world(None, lambda s: None)
        nt = pick.pick(w, self.ops.now(), self.limit)
        from .cli import night_lines
        print("\n".join(night_lines(nt, w, 1)))
        hosts = list(w.hosts)
        ups = [c.name for c in nt.updates(("yes", "try"))]
        cells = [c for x in nt.choices for c in x.cells if not (c.startswith("guest:") and x.name in ups)]
        for name, text in (("try", batches.try_file([c.name for c in nt.updates(("try",))], hosts) if nt.updates(("try",)) else None),
                           ("update", batches.update_file(ups, hosts) if ups else None),
                           ("boot", batches.boot_file(ups, hosts, "chopin") if ups else None),
                           ("test", batches.test_file(cells, nt.extras, hosts))):
            if text:
                print(f"\n--- {name}.batch, if every step before it goes well\n{text}", end="")
        print("\ndry run: no claim was taken and nothing was started")
        return 0

    def checkout(self, commit, lock):
        """This night's own worktree at COMMIT, and its script from there: once."""
        own = os.path.realpath(os.path.join(self.ops.root, "wt"))
        if os.path.realpath(self.ops.checkout) != own:
            raise Refused(f"the hosts have another version ({commit[:9]}) than this checkout: start it from {own}")
        if os.environ.get("NIGHTOTTER_AGAIN") == commit:
            raise Refused(f"the night's worktree doesn't get to {commit[:9]}")
        if self.ops.git("rev-parse", "--abbrev-ref", "HEAD")[1] != "HEAD" or self.ops.git("status", "--porcelain")[1]:
            raise Refused(f"{own} is on a branch or has uncommitted files: it is the night's own, detached and clean")
        if self.ops.git("checkout", "-q", "--detach", commit)[0] != 0:
            raise Refused(f"git checkout {commit[:9]} failed in {own}")
        os.environ["NIGHTOTTER_AGAIN"] = commit
        if lock:
            lock.keep_for_exec()
        self.log(f"now at the hosts' version, {commit[:9]}")
        self.ops.reexec([os.path.join(HERE, "nightotter")] + sys.argv[1:])

    def collect_others(self):
        """An earlier night's unfinished batch: its results are fetched, nothing of it starts again.  What can't
        be collected stays as it is: t2 sets a run aside by itself 12 hours after its last change."""
        for other in nights(self.ops, before=self):
            for ph, p in other.doc["phases"].items():
                if p.get("batch") and self.ops.batch_state(p["batch"]) == "open":
                    self.note(f"the night of {other.doc['name']} left its {ph} batch unfinished: collecting it")
                    args = ["resume", p["batch"], "--stop-starts", "now", "--stop-at", hhmm(self.ops.now() + 1800)]
                    rc = self.follow(self.ops.batch(args, os.path.join(self.dir, "batch-output.log")))
                    if self.ops.batch_state(p["batch"]) == "open":
                        self.note(f"{p['batch']} is still unfinished (exit {rc}): `t2 batch resume {p['batch']}`")

    def end(self, outcome):
        """The report and the one message."""
        self.doc["outcome"], self.doc["finished"] = outcome, self.ops.now()
        self.save()
        self.log(f"{outcome}" + (f": {self.doc['reason']}" if outcome != "done" and self.doc.get("reason") else ""))
        try:
            lines, message = report.build(self)
        except Exception as e:     # noqa: BLE001 - a fault of the report is itself reported
            import traceback
            self.log(traceback.format_exc())
            lines = [f"NightOtter, {self.doc['name']}: {outcome}: {self.doc.get('reason') or ''}",
                     f"The report failed: {type(e).__name__}: {e}. See {self.dir}"]
            message = " ".join(lines)
        with open(os.path.join(self.dir, "report.txt"), "w") as f:
            f.write("\n".join(lines) + "\n")
        print("\n".join(lines), flush=True)
        if outcome == "cut off" and self.signal and self.ops.shutting_down():
            self.log("no message: this machine is going down, and the night goes on or ends after its start")
            return
        sent, why = self.ops.notify(message)
        self.doc["told"] = bool(sent)
        self.save()
        if not sent:
            self.log(f"no message sent: {why}")


def nights(ops, before=None, newest_first=False):
    """The nights on record as [Night], oldest first; BEFORE: without that one."""
    d = os.path.join(ops.root, "nights")
    out = []
    for n in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        doc = read_json(os.path.join(d, n, "night.json"))
        if doc and (before is None or n != before.doc["name"]):
            out.append(Night(ops, n, doc.get("date") or n[:8], doc.get("limit")))
    return out[::-1] if newest_first else out


# --- the commands -----------------------------------------------------------------------------------------

def switch(ops, name):
    return os.path.join(ops.root, name)


def with_signals(nt, fn):
    """FN() with TERM, INT and HUP noted on NT: the step that runs then ends the night in order."""
    def on(sig, _frame):
        nt.signal = nt.signal or signal.Signals(sig).name
    old = {s: signal.signal(s, on) for s in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)}
    try:
        return fn()
    finally:
        for s, h in old.items():
            signal.signal(s, h)


def cmd_run(argv, ops=None):
    from .cli import number, take
    opts, rest = take(argv, {"--guests": True, "--dry-run": False, "--now": False})
    if rest:
        raise Refused(f"run takes no {rest[0]}")
    ops = ops or Ops()
    limit, dry = number(opts, "--guests"), bool(opts.get("--dry-run"))
    hand = bool(opts.get("--now") or limit or dry)
    os.makedirs(ops.root, exist_ok=True)
    now = ops.now()
    date = night_date(now)
    if dry:
        return Night(ops, date, date, limit).dry()
    lock = Lock(ops.root)
    try:
        while not lock.take():
            # By hand, or this night itself: nothing to do.  A trial or a collect from before 22:00: wait for its end.
            if hand or os.path.exists(os.path.join(ops.root, "nights", date, "night.json")) \
                    or not clock(date, START) - 1800 <= ops.now() < clock(date, STARTS):
                print("nightotter: a night is running already: nothing done")
                return 0
            if ops.now() >= clock(date, CLAIM_TIMES[-1]):
                nt = Night(ops, date, date)
                nt.doc["reason"] = "a run of NightOtter started by hand was still going at " + CLAIM_TIMES[-1]
                nt.end("skipped")
                return 0
            ops.sleep(60)
        now = ops.now()
        fetch = ops.git("fetch", "-q", "origin", "main")
        if hand:
            # (the re-exec keeps the night's name)
            name = os.environ.pop("NIGHTOTTER_NAME", "") or f"{date}-trial{time.strftime('%H%M', time.localtime(now))}"
            os.environ["NIGHTOTTER_NAME"] = name
            nt, skip = Night(ops, name, date, limit), None
        else:
            nt, skip = tonight(ops, now, date)
            if nt is None:
                print(f"nightotter: {skip}")
                return 0
        if fetch[0] != 0:
            nt.doc["notes"].append("git fetch failed: origin/main is as of the last fetch")
        if skip is None:
            return with_signals(nt, lambda: nt.go(lock))
        nt.release()
        nt.doc["reason"] = skip
        nt.end("cut off" if nt.doc.get("choice") else "skipped")
        return 0
    finally:
        os.environ.pop("NIGHTOTTER_NAME", None)
        lock.close()


def tonight(ops, now, date):
    """(Night, why it is left out or None) for a start by the timer, or after this machine's own start;
    (None, why): nothing to do."""
    real = [n for n in nights(ops, newest_first=True) if re.fullmatch(r"\d{8}", n.doc["name"])]
    nt = next((n for n in real if n.doc["name"] == date), None)
    in_time = clock(date, START) - 1800 <= now < clock(date, STARTS)
    paused = os.path.exists(switch(ops, "paused"))
    if nt and nt.doc.get("outcome") in ("done", "skipped"):
        return None, f"the night of {date} has ended: nothing done"
    if in_time and paused:
        return nt or Night(ops, date, date), "NightOtter is paused (`nightotter resume` ends that)"
    if in_time and nt:
        return nt, None                              # cut off by a restart: it goes on
    if in_time:
        if os.path.exists(switch(ops, "skip")):
            os.unlink(switch(ops, "skip"))
            return Night(ops, date, date), "you asked to skip this night"
        return Night(ops, date, date), None
    last = nt or (real[0] if real else None)
    if last and last.doc.get("outcome") not in ("done", "skipped") and not last.doc.get("told"):
        return last, f"it was cut off ({last.doc.get('reason') or 'this machine stopped'}), and its time was over"
    if real and nt is None and not paused and clock(date, STARTS) <= now:
        return Night(ops, date, date), "it never started: this machine was off, or the timer didn't run"
    return None, "no night now (from 21:30 to 03:30; `nightotter run --now` starts one by hand)"


def cmd_collect(argv, ops=None):
    """End an unfinished night by hand: fetch what its jobs gave, start nothing, report."""
    ops = ops or Ops()
    lock = Lock(ops.root)
    try:
        if not lock.take():
            raise Refused("a night is running")
        nt = next((n for n in nights(ops, newest_first=True) if any(ops.batch_state(b) == "open" for b in n.batch_ids())), None)
        if nt is None:
            print("nightotter: no night is unfinished")
            return 0

        def go():
            try:
                nt.take_claim_once()
                for ph in list(nt.doc["phases"]):
                    nt.run_batch(ph, stop_at=hhmm(ops.now() + 7200), collect=True)
                nt.doc["reason"] = "ended by nightotter collect"
            except Stopped as e:
                nt.doc["reason"] = str(e)
            finally:
                nt.release()
            nt.end("cut off")
            return 0
        return with_signals(nt, go)
    finally:
        lock.close()


def cmd_report(argv, ops=None):
    ops = ops or Ops()
    for n in nights(ops, newest_first=True):
        p = os.path.join(n.dir, "report.txt")
        if os.path.exists(p) and (not argv or n.doc["name"].startswith(argv[0].replace("-", ""))):
            with open(p) as f:
                print(f.read(), end="")
            return 0
    raise Refused("no report" + (f" of {argv[0]}" if argv else " yet"))


def cmd_status(argv, ops=None):
    ops = ops or Ops()
    lock = Lock(ops.root) if os.path.isdir(ops.root) else None
    busy = lock is not None and not lock.take()
    if lock:
        lock.close()
    last = next(iter(nights(ops, newest_first=True)), None)
    print(f"running: {'yes' if busy else 'no'}")
    print(f"paused: {'yes' if os.path.exists(switch(ops, 'paused')) else 'no'}")
    print(f"skip the next night: {'yes' if os.path.exists(switch(ops, 'skip')) else 'no'}")
    if last:
        print(f"last night: {last.doc['name']}: {last.doc.get('outcome') or 'not ended'}"
              + (f" ({last.doc['reason']})" if last.doc.get("reason") else ""))
        print(f"its files: {last.dir}")
    return 0


def _switch(name, on, text):
    def cmd(argv, ops=None):
        ops = ops or Ops()
        os.makedirs(ops.root, exist_ok=True)
        p = switch(ops, name)
        if on:
            open(p, "a").close()
        elif os.path.exists(p):
            os.unlink(p)
        print(f"nightotter: {text}")
        return 0
    return cmd


COMMANDS = {"run": cmd_run, "report": cmd_report, "status": cmd_status, "collect": cmd_collect,
            "pause": _switch("paused", True, "no nights until `nightotter resume`; one that is running goes on"),
            "resume": _switch("paused", False, "nights run again"),
            "skip": _switch("skip", True, "the next night is left out")}
