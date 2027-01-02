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

from . import HERE, Refused, batches, data, pick, report
from .ops import CLAIM_HOURS, GOING_DOWN_S, Ops, PURPOSE

# THE USER DECIDES: whether a merged guest whose boot check only waits for new log lines to be
# accepted (TO-CLASS) is published.  False until then: section 9 says "the ones that pass".
PUBLISH_TO_CLASS = False

START = "22:00"
CLAIM_TIMES = ("23:00", "00:00", "01:00")    # the first try is at the start
TRY_STARTS, UPDATES_BY = "00:00", "01:00"
PUBLISH_BY, RELINK_BY = "02:15", "02:45"     # the rest of the time is the tests'
LATE_S, LATE_RELINK_S = 1800, 900            # for the guests of earlier nights, before this night's updates
STARTS, STOP, COLLECT_BY = "03:30", "04:30", "05:30"
PUSH_FROM, PUSH_TO = "00:30", "07:30"        # vm-store's own VM_STORE_WINDOW
PUSH_WAIT_S = 3600
REFRESH_S = 1800
POLL_S = 5
RETRY_REFUSED_S = 300
PUBLISH_S, RELINK_S, PUSH_S = 3600, 5400, 5400
PUBLISH_MIN_S = 300                          # less time than this is not enough to start a publish or a relink
CLAIM_SPARE_S = 600                          # without an answer, the claim counts as lost this long before its end
STOP_WAIT_S = 300                            # for a batch of this night's that is told to stop
WORDS = {"stic": "SticTest2", "holt": "HoltTest2", "guest": "GuestTest2", "gate": "GateTest2", "img": "ImgTest2"}
STEPS = {"try": "the tries", "update": "the updates", "boot": "the boot check", "test": "all tests"}
UPDATE_MARGIN = 5                            # minutes


class Stopped(Exception):
    """A signal, or the claim was lost: no more steps, but the claim's release and the report."""


class Blocked(Exception):
    """An earlier night's run is unfinished, and t2 starts nothing beside it."""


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


def day_before(date):
    return time.strftime("%Y%m%d", time.localtime(clock(date, "12:00") - 86400))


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
        self.refreshed = self.claim_end = 0
        self.claim_rc, self.heard = None, False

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
            if not self.heard and not self.ops.shutting_down():
                # (at once: what follows takes minutes, and a kill in them must not make the night go on)
                self.doc.update(outcome="stopped", reason=f"stopped by {self.signal}", finished=self.ops.now(), owes=True)
                self.save()
            self.heard = True
            raise Stopped(f"stopped by {self.signal}")

    def living(self):
        """The `t2 batch` of this night, or of an earlier one, that still runs although its night died; or None.
        Its lock and its name prove it: no other session's batch has the name of a night on record."""
        return self.ops.living({b for n in [self] + nights(self.ops, before=self) for b in n.batch_ids()})

    def wait(self, until):
        while self.ops.now() < until:
            self.check()
            self.keep_claim()
            self.ops.sleep(min(POLL_S, max(0.1, until - self.ops.now())))
        self.check()

    def got_claim(self, claim, asked, sure=True):
        """CLAIM is this night's.  Not SURE: seen, but the take's own answer never came: refreshed soon."""
        self.doc["claimed"], self.doc["claim_started"] = True, claim["started"]
        self.refreshed = asked if sure else 0
        self.claim_end = asked + (CLAIM_HOURS * 3600 if sure else 2 * CLAIM_SPARE_S)
        self.save()

    def no_claim(self):
        self.doc["claimed"] = False
        self.doc.pop("claim_started", None)
        self.save()

    def keep_claim(self):
        """Refresh the claim that this night's own take got, and no other.  A refusal says that it is lost.  No
        answer says nothing: nobody else can have taken it before the end that Chopin last confirmed."""
        now = self.ops.now()
        if not self.doc.get("claimed") or now - self.refreshed < REFRESH_S:
            return
        rc, text, _ = self.ops.claim("refresh", self.doc.get("claim_started"))
        if rc == 0:
            self.refreshed, self.claim_end = now, now + CLAIM_HOURS * 3600
        elif rc == 2 or now >= self.claim_end - CLAIM_SPARE_S:
            self.no_claim()
            raise Stopped(f"the farm claim was lost: {text[:160]}")
        else:
            self.refreshed = now - REFRESH_S + 300

    def take_claim(self):
        """True once the claim is this night's and nothing of another session is in the way.  Tried at
        the start and at CLAIM_TIMES."""
        mine = [r for n in [self] + nights(self.ops, before=self) for r in n.runs()]
        tries = [self.ops.now()] + [self.at(t) for t in CLAIM_TIMES if self.at(t) > self.ops.now()]
        why = None
        for k, t in enumerate(tries):
            self.wait(t)
            why = self.take_once()
            own = self.living()
            if own and why is None:
                self.log(f"batch {own.bid} of a night that died still runs: waiting for its end")
                self.follow(own)
            elif own and self.claim_rc == 2:
                self.note(f"another session has the farm claim, so batch {own.bid} of a night that died is stopped")
                own.terminate()
                end = self.ops.now() + STOP_WAIT_S
                while own.poll() is None and self.ops.now() < end:
                    self.ops.sleep(POLL_S)
            if why is None:
                why = "; ".join(self.ops.obstacles(mine)[:3])
                if not why:
                    return True
                self.release()
            again = f"; again at {hhmm(tries[k + 1])}" if k + 1 < len(tries) else ""
            self.log(why + again)
        self.doc["reason"] = why
        return False

    def take_once(self):
        """None: the claim is this night's.  Else why it isn't."""
        asked = self.ops.now()
        rc, text, claim = self.ops.claim("take")
        self.claim_rc = rc
        sure = rc == 0 and bool(claim)
        if not sure and rc != 2:      # no answer: it may have been made all the same
            rc2, _, shown = self.ops.claim("show")
            claim = shown if rc2 == 0 and shown and shown.get("purpose") == PURPOSE else None
        if claim and claim.get("started") and rc != 2:
            self.got_claim(claim, asked, sure)
            return None
        self.no_claim()               # (an older start of this night had one: it is another session's now)
        return f"the farm claim wasn't free: {text[:200]}" if rc == 2 else f"farm-claim failed: {text[:200]}"

    def release(self):
        """Give back the claim, if it is still the one that this night's own take got.  Never under a batch of
        its own that still runs."""
        if not self.doc.get("claimed"):
            return
        own = self.living()
        if own:
            self.note(f"the farm claim is kept: batch {own.bid} still runs (the claim ends by itself)")
            return
        rc, text, _ = self.ops.claim("release", self.doc.get("claim_started"))
        if rc in (0, 2):
            self.no_claim()
        if rc == 2:
            self.note(f"the farm claim wasn't this night's any more and was left alone ({text[:120]})")
        elif rc != 0:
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
        args = ["--stop-at", stop_at]
        args = (["resume", bid, "--stop-starts", "now"] + args) if collect else ["resume", bid] if state == "open" else \
            [self.write(phase, text), "--id", bid, "--stop-starts", stop_starts, *args, *extra]
        self.log("t2 batch " + " ".join(args))
        log = os.path.join(self.dir, "batch-output.log")
        start = os.path.getsize(log) if os.path.exists(log) else 0
        rc = self.follow(self.ops.batch(args, log))
        p["rc"] = rc
        p.pop("why", None)
        if rc == 2 and self.ops.batch_state(bid) is None:
            p["why"] = self.last_words(start)
        self.save()
        self.check()
        return rc

    def run_phase(self, phase, make, stop_starts=STARTS, keep=(), **kw):
        """The batch of PHASE, MAKE(hosts, None)'s text, and once more for the entries that t2 refused: MAKE(hosts,
        their ids), without the hosts that the refusals name.  KEEP: hosts that the phase can't do without."""
        rc, hosts = self.start_batch(phase, lambda hs: make(hs, None), list(self.doc["hosts"]), stop_starts, keep, **kw)
        bid, again = self.doc["phases"][phase].get("batch"), phase + "2"
        no = self.ops.refused(bid) if bid and self.ops.batch_state(bid) == "done" else {}
        if not no:
            return rc
        if again not in self.doc["phases"]:
            hosts = self.without(phase, "; ".join(f"{i}: {w}" for i, w in sorted(no.items())), hosts, stop_starts, keep)
            if not hosts:
                return rc
        if not make(hosts, set(no)):
            return rc
        return self.start_batch(again, lambda hs: make(hs, set(no)), hosts, stop_starts, keep, **kw)[0]

    def start_batch(self, phase, make, hosts, stop_starts, keep, **kw):
        """(exit code, the hosts used) of PHASE's batch, MAKE(hosts)'s text.  One bad host makes t2 batch refuse
        the whole file before the batch is there: then again without the hosts that the refusal names, and once
        with the same ones, for what passes (a run that began just now, a hot host that can't be left out)."""
        waited = False
        while True:
            rc = self.run_batch(phase, make(hosts), stop_starts=stop_starts, **kw)
            p = self.doc["phases"][phase]
            if rc != 2 or self.ops.batch_state(p["batch"]) is not None:
                return rc, hosts
            left = self.without(phase, p.get("why") or "", hosts, stop_starts, keep, wait=not waited)
            if not left:
                self.note(f"t2 batch refused the {phase} batch: {p.get('why')}"[:400])
                return rc, hosts
            waited = waited or left == hosts
            hosts = left

    def without(self, phase, why, hosts, stop_starts, keep, wait=True):
        """HOSTS for a second try after the refusal WHY: without those it names, but with those in KEEP.  When all
        would stay, or none, it waits a little first and takes them all, if WAIT.  None: no second try."""
        named = [h for h in hosts if re.search(rf"(?<![\w.-]){re.escape(h)}: ", why)]
        left = [h for h in hosts if h not in named or h in keep] or list(hosts)     # (all of them: it may pass)
        time_left = self.at(stop_starts) - self.ops.now() - 120
        no = "no time" if time_left < (RETRY_REFUSED_S if left == hosts else 0) else \
            "it was tried again already" if left == hosts and not wait else None
        if no:
            self.log(f"{phase}: t2 refused: {why}; no further try: {no}")
            return None
        if left != hosts:
            self.note(f"{phase}: without {', '.join(h for h in hosts if h not in left)}, which t2 refused: {why[:300]}")
        else:
            self.log(f"{phase}: t2 refused: {why}; once more in {RETRY_REFUSED_S // 60} minutes")
            self.wait(self.ops.now() + RETRY_REFUSED_S)
        return left

    def refused(self):
        """{what: why} of what t2 refused and no second try ran: a word of the tests, or a whole step."""
        out = {}
        for ph in STEPS:
            no = {}
            for name in (ph, ph + "2"):
                p = self.doc["phases"].get(name) or {}
                if not p.get("batch"):
                    continue
                if self.ops.batch_state(p["batch"]) is None:
                    if name == ph and p.get("rc") == 2:
                        no = {"": p.get("why") or "no reason given"}
                    continue
                got = self.ops.refused(p["batch"])
                no = got if name == ph else {i: got[i] for i in no if i in got}
            for i, why in no.items():
                out[WORDS.get(i, i) if i and ph == "test" else STEPS[ph]] = why
        return out

    def unfinished(self):
        """The steps whose batch hasn't ended."""
        return [STEPS[ph.rstrip("2")].replace("all tests", "the tests") for ph, p in self.doc["phases"].items()
                if p.get("batch") and self.ops.batch_state(p["batch"]) == "open"]

    def phase_runs(self, *phases):
        return {r for ph in phases for p in [self.doc["phases"].get(ph) or {}] if p.get("batch")
                for r in self.ops.batch_runs(p["batch"])}

    def write(self, phase, text):
        os.makedirs(self.dir, exist_ok=True)
        path = os.path.join(self.dir, f"{phase}.batch")
        with open(path, "w") as f:
            f.write(text)
        return path

    def last_words(self, start=0):
        """What t2 batch said since byte START of its log: all its refusals (each names its host), else its last
        lines."""
        try:
            with open(os.path.join(self.dir, "batch-output.log"), "rb") as f:
                f.seek(start)
                lines = [x.strip() for x in f.read().decode(errors="replace").splitlines() if x.strip()]
        except OSError:
            return "nothing said"
        said = [m.group(1) for m in (re.match(r"t2 batch: (?:preflight refuses|refused): (.*)", x) for x in lines) if m] or lines[-3:]
        said = [re.sub(r" \(\S+\.batch:\d+\)", "", x) for x in said]
        return "; ".join(dict.fromkeys(said))[:1000] if said else "nothing said"

    def follow(self, p):
        """P's exit code, the claim kept alive meanwhile.  A signal, or the claim's loss, TERMs it once: the
        batch then stops its own t2 runs, and the jobs on the hosts finish."""
        told, leave = None, None
        while p.poll() is None and (leave is None or self.ops.now() < leave):
            if told is None:
                try:
                    self.check()
                    self.keep_claim()
                except Stopped as e:
                    told = e
                    p.terminate()
                    if self.ops.shutting_down():     # (2 minutes are left for all of it)
                        leave = self.ops.now() + GOING_DOWN_S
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

    def on_hold(self, names):
        """NAMES without the guests on hold now, and those that are."""
        held = self.ops.holds()
        return [g for g in names if g not in held], [g for g in names if g in held]

    def step_try(self):
        if "update" in self.doc["phases"]:
            return
        names, _ = self.on_hold(self.guests("try"))
        if not names:
            return
        if self.doc["phases"].get("try") is None and self.ops.now() >= self.at(TRY_STARTS):
            for g in names:
                self.no_update(g, "no time left for the try it needs first")
            return
        self.run_phase("try", lambda hosts, _: batches.try_file(names, hosts), stop_starts=TRY_STARTS)

    def step_update(self):
        for g in self.doc["choice"]["guests"]:
            if g["update"] == "no" and g["update_why"]:
                self.no_update(g["guest"], g["update_why"])
        want = self.guests("yes", "try")
        if not want:
            return
        if "update" not in self.doc["phases"]:
            want, held = self.on_hold(want)
            for g in held:
                self.no_update(g, "held")
            room = (self.at(UPDATES_BY) - self.ops.now()) / 60 - UPDATE_MARGIN
            can = self.ops.updatable(self.doc["hosts"]) if room > 0 and want else set()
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
            self.save()
            if not todo:
                return
            self.doc["updating"] = todo
            # nothing of the update starts when its longest job could not end in time
            self.doc["update_last"] = hhmm(max(self.at(UPDATES_BY) - 60 * max(used), self.ops.now() + 120))
        todo = self.doc.get("updating") or []
        self.run_phase("update", lambda hosts, _: batches.update_file(todo, hosts), stop_starts=self.doc.get("update_last") or UPDATES_BY,
                       keep=(data.MAIN_HOST,), extra=("--allow-update",))
        rows = self.ops.ledger()
        merged, runs = self.merged(rows), self.phase_runs("update", "update2")
        for r in rows:
            g = data.guest_of(r["cell"])
            if r.get("run") in runs and r.get("kind") == "run" and g not in merged:
                self.no_update(g, "nothing new" if r.get("verdict") == "PASS" else ((r.get("fails") or ["failed"])[0])[:90])
        p = self.doc["phases"].get("update2") or self.doc["phases"]["update"]
        why = p.get("why") or "; ".join(self.ops.refused(p["batch"]).values())
        for g in todo:
            if g not in merged:
                self.no_update(g, "the update didn't run" + (f": {why[:120]}" if why else ""))
        self.save()

    def merged(self, rows=None):
        """{guest: its new generation} of this night's updates, by the ledger: so also of a night that was
        stopped, or that `collect` ended."""
        runs = self.phase_runs("update", "update2")
        return {g: gen for g, (_, gen) in
                data.merges(r for r in (self.ops.ledger() if rows is None else rows) if r.get("run") in runs).items()}

    def step_boot(self):
        merged = self.merged()
        if merged and (self.ops.now() < self.at(STARTS) or "boot" in self.doc["phases"]):
            self.run_phase("boot", lambda hosts, _: batches.boot_file(sorted(merged), hosts, data.MAIN_HOST), keep=(data.MAIN_HOST,))

    def booted(self, merged):
        """{guest: PASS, TO-CLASS or FAIL...} of the boot check of MERGED, by the ledger."""
        from t2lib import report as t2report
        runs = self.phase_runs("boot", "boot2")
        out = {}
        for r in sorted((r for r in self.ops.ledger() if r.get("run") in runs and r.get("kind") == "run"),
                        key=lambda r: str(r.get("t"))):
            g = r["cell"].split(":", 1)[1]
            x = r.get("extra") or {}
            # (a boot of another state of the guest proves nothing of this one)
            same = not x.get("generation_before") or x["generation_before"] == merged.get(g)
            out[g] = t2report.shown(r) if same else "another version"
        return out

    def step_late(self):
        """Publish the guests that an earlier night merged and booted, and had no time to publish.  By the
        ledger and the store: the guest's newest merge is a night's own, the store has nothing of it, and
        GuestTest2 of just that generation passed and never failed.  vm-store refuses when Chopin has another generation now."""
        rows, store = self.ops.ledger(), self.ops.store_list()
        if store is None:
            return
        own = {r for n in nights(self.ops, before=self) for r in n.phase_runs("update", "update2")}
        merges = {(data.guest_of(r["cell"]), (r.get("extra") or {}).get("generation_after")) for r in rows if r.get("run") in own}
        late = {g: gen for g, (_, gen, at) in data.unpublished(rows, store).items() if at == "absent" and (g, gen) in merges}
        boot = data.tested(rows, late)
        late = {g: gen for g, gen in late.items() if boot.get(g) in self.fine()}
        if not late:
            return
        self.log(f"merged and booted on an earlier night, not published yet: {', '.join(sorted(late))}")
        end = min(self.ops.now() + LATE_S, self.at(PUBLISH_BY))
        done = self.doc.setdefault("late", {})
        self.publish(late, boot, done, end)
        self.relink(done, "late_relink", self.ops.now() + LATE_RELINK_S)

    def step_publish(self):
        """Publish the guests merged tonight whose boot check passed; then relink the caches to them.  Both
        have an end, PUBLISH_BY and RELINK_BY, so that the tests keep their time."""
        merged = self.merged()
        self.publish(merged, self.booted(merged), self.doc["publish"], self.at(PUBLISH_BY))
        self.relink(self.doc["publish"], "relink", self.at(RELINK_BY))

    @staticmethod
    def fine():
        """The results of a boot check after which a guest is published."""
        return ("PASS", "TO-CLASS") if PUBLISH_TO_CLASS else ("PASS",)

    def publish(self, merged, boot, done, end):
        """Publish MERGED {guest: generation} until END, each by the rules; BOOT: what its boot check gave.
        DONE gets "yes", or "no: " and why."""
        todo = [g for g in sorted(merged) if g not in done]
        if todo:
            store = self.ops.store_list()
            if self.ops.git("fetch", "-q", "origin", "main")[0] != 0:
                self.note("git fetch failed before publishing: a hold newer than the night's start isn't seen")
            try:
                held, no_holds = self.ops.holds(), None
            except Refused as e:
                held, no_holds = {}, str(e)
        for g in todo:
            self.check()
            self.keep_claim()
            b = boot.get(g)
            if no_holds:
                why = no_holds
            elif g in held:
                why = "on hold"
            elif b == "TO-CLASS" and b not in self.fine():
                why = "its boot check waits for you to accept log lines"
            elif b not in self.fine():
                why = f"the boot check {'gave ' + b if b else 'did not run'}"
            elif data.no_publish(store, g):
                why = data.no_publish(store, g)
            elif self.doc.get("store_full"):
                why = "the store has no room"
            elif self.ops.now() > end - PUBLISH_MIN_S:
                why = f"no time: publishing ends at {hhmm(end)}"
            else:
                why = self.publish_one(g, merged[g], done, end)
            done[g] = f"no: {why}" if why else "yes"
            self.log(f"publish {g}: {done[g]}")
            self.save()

    def relink(self, done, key, end):
        new = sorted(g for g, v in done.items() if v == "yes")
        if new and key not in self.doc:
            room = end - self.ops.now()
            rc = self.store("relink-caches " + " ".join(new), min(RELINK_S, room))[0] if room >= PUBLISH_MIN_S else 124
            self.doc[key] = rc
            self.save()
            if rc != 0:
                self.note({3: "a host was busy or down when the caches were linked to the new versions: it has the old ones",
                           4: "a cache host has no room for the new versions: it tests the old ones",
                           124: f"no time to link the caches to the new versions by {hhmm(end)}: the hosts test the old ones"}.get(
                               rc, f"linking the caches failed (exit {rc})"))

    def publish_one(self, g, generation, done, end):
        """None once GENERATION of G is the store's latest, else why not.  The store's own list decides: an exit
        code can be lost with the connection, and vm-store exits 0 when it keeps the old version as the latest."""
        stop, rc, text = None, None, ""
        try:
            rc, text = self.store(f"publish {g} --no-relink --expect-generation {generation}", min(PUBLISH_S, end - self.ops.now()))
        except Stopped as e:
            stop = e
        store = self.ops.store_list()
        at = data.where_is(store, g, generation)
        if at == "latest":
            why = None
        elif at == "there":
            why = f"the store has it, but latest stays {(data.latest(store, g) or {}).get('version')}"
        elif stop:
            raise stop                 # (not done: a night that goes on tries it again)
        elif at is None:
            why = f"can't tell: the store's list can't be read after it (exit {rc})"
        elif rc == 4:
            self.doc["store_full"], why = True, "the store has no room"
        else:
            last = (text.strip().splitlines() or ["nothing said"])[-1][:100]
            why = "the store doesn't have it" if rc == 0 else f"no time: publishing ends at {hhmm(end)}" if rc == 124 \
                else f"exit {rc}: {last}"
        if stop:
            done[g] = f"no: {why}" if why else "yes"
            self.save()
            raise stop
        return why

    def step_test(self):
        if "test" not in self.doc["phases"] and self.ops.now() >= self.at(STARTS) - 60:
            self.doc["no_tests"] = f"no time for the tests: nothing starts after {STARTS}"
            return
        ran = {c for ph in ("try", "try2", "boot", "boot2") for c in self.results(ph)}
        names, held = self.on_hold(self.guests())
        if held:
            self.note(f"on hold since the night began, so not tested: {', '.join(held)}")
        cells = [c for g in self.doc["choice"]["guests"] if g["guest"] in names for c in g["cells"] if c not in ran]
        extras = self.doc["choice"]["extras"]

        def make(hosts, only):
            some = [[c for c in cs if only is None or self.entry_of(c) in only] for cs in (cells, extras)]
            return batches.test_file(*some, hosts)
        if make(self.doc["hosts"], None):
            self.run_phase("test", make)

    @staticmethod
    def entry_of(cell):
        """The entry of the test batch that a cell is in (batches.test_file)."""
        return cell.split(":", 1)[0]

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
        if now < self.at(PUSH_FROM) and "yes" not in [*self.doc["publish"].values(), *(self.doc.get("late") or {}).values()]:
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
        """The night, to its report.  0: it ran; 1: it was skipped, cut off, stopped or blocked, or t2 refused
        its tests."""
        outcome = "done"
        try:
            self.doc.setdefault("started", self.ops.now())
            self.doc.pop("outcome", None)
            self.doc.pop("goes_on", None)
            self.doc.pop("no_tests", None)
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
            for step in (self.step_late, self.step_try, self.step_update, self.step_boot, self.step_publish, self.step_test,
                         self.step_collect, self.step_push):
                self.check()
                step()
            no, left = self.refused(), self.unfinished()
            whys = [f"t2 refused {what}: {w}" for what, w in no.items()] + ([self.doc["no_tests"]] if self.doc.get("no_tests") else []) \
                + ([f"the batch of {' and '.join(left)} is unfinished: the next night collects it, or `nightotter collect`"] if left else [])
            if whys:
                outcome = "refused" if no else "unfinished"
                self.doc["reason"] = "; ".join(whys)
        except Blocked as e:
            outcome = "blocked"
            self.doc["reason"] = str(e)
        except Refused as e:
            outcome = "skipped" if not self.doc.get("choice") else "cut off"
            self.doc["reason"] = str(e)
        except Stopped as e:
            outcome = "stopped" if self.signal and not self.ops.shutting_down() else "cut off"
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
        """An earlier night's unfinished batch: its results are fetched, nothing of it starts again.  Only once:
        t2 waits for an unfinished run until 12 hours after its last change, and each try is a change.  Blocked
        while t2 still waits for one."""
        left = []
        for other in nights(self.ops, before=self):
            for ph, p in other.doc["phases"].items():
                if not p.get("batch") or self.ops.batch_state(p["batch"]) != "open":
                    continue
                if not p.get("not_collected"):
                    self.note(f"the night of {other.doc['name']} left its {ph} batch unfinished: collecting it")
                    args = ["resume", p["batch"], "--stop-starts", "now", "--stop-at", f"@{int(self.ops.now() + 1800)}"]
                    rc = self.follow(self.ops.batch(args, os.path.join(self.dir, "batch-output.log")))
                    if self.ops.batch_state(p["batch"]) != "open":
                        continue
                    p["not_collected"] = self.ops.now()
                    other.save()
                    self.note(f"{p['batch']} is still unfinished (exit {rc}): `nightotter collect`")
                left += [(r, other.doc["name"]) for r in self.ops.batch_runs(p["batch"])]
        waits = set(self.ops.unfinished()) if left else set()
        for run, name in left:
            if run in waits:
                raise Blocked(f"blocked by run {run}, which the night of {name} left unfinished: t2 leaves it aside "
                              f"12 hours after its last change, or `nightotter collect` ends it")

    def end(self, outcome):
        """The outcome, and then the report and the one message, which take minutes.  Both facts go on disk together
        first: how it ended, and that the report is still owed (or that the night goes on).  So a kill in
        those minutes loses nothing: the next start sends the report, or goes on."""
        goes_on = bool(outcome == "cut off" and self.signal and self.ops.shutting_down()
                       and re.fullmatch(r"\d{8}", self.doc["name"]))
        self.doc.update(outcome=outcome, finished=self.ops.now(), goes_on=goes_on, owes=not goes_on)
        self.save()
        self.log(f"{outcome}" + (f": {self.doc['reason']}" if outcome != "done" and self.doc.get("reason") else ""))
        if goes_on:
            self.log("no report yet: this machine is going down, and the night goes on or ends after its start")
        else:
            self.tell()

    def tell(self):
        """The report and the message that are owed."""
        outcome = self.doc["outcome"]
        try:
            lines, message = report.build(self)
        except Exception as e:     # noqa: BLE001 - a fault of the report is itself reported
            import traceback
            self.log(traceback.format_exc())
            lines = [f"NightOtter, {self.doc['name']}: {outcome}: {self.doc.get('reason') or ''}",
                     f"The report failed: {type(e).__name__}: {e}. See {self.dir}"]
            message = " ".join(lines)
        os.makedirs(self.dir, exist_ok=True)
        with open(os.path.join(self.dir, "report.txt"), "w") as f:
            f.write("\n".join(lines) + "\n")
        print("\n".join(lines), flush=True)
        sent, why = self.ops.notify(message)
        self.doc.update(told=bool(sent), owes=False)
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
    opts, rest = take(argv, {"--guests": True, "--dry-run": False, "--now": False, "--foreground": False})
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
    if hand and not opts.get("--foreground") and not ops.in_unit():
        return start_unit(ops, argv, trial_name(date, now))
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
        for n in nights(ops):
            if n.doc.get("owes"):
                n.log("its report is still owed: here it is")
                n.tell()
        if hand:
            # (the re-exec keeps the night's name)
            name = os.environ.pop("NIGHTOTTER_NAME", "") or trial_name(date, now)
            os.environ["NIGHTOTTER_NAME"] = name
            nt, skip = Night(ops, name, date, limit), None
        else:
            nt, skip = tonight(ops, now, date)
            if nt is None:
                print(f"nightotter: {skip}")
                return 0
        if fetch[0] != 0:
            nt.doc["notes"] = [n for n in nt.doc["notes"] if not n.startswith("git fetch failed")] + [
                "git fetch failed: origin/main is as of the last fetch"]
        if skip is None:
            return with_signals(nt, lambda: nt.go(lock))
        nt.release()
        nt.doc["reason"] = skip
        nt.end("cut off" if nt.doc.get("choice") else "skipped")
        return 0
    finally:
        os.environ.pop("NIGHTOTTER_NAME", None)
        lock.close()


def trial_name(date, now):
    return f"{date}-trial{time.strftime('%H%M', time.localtime(now))}"


def start_unit(ops, argv, name):
    """A run by hand, as a unit of systemd like the night itself: it outlives the terminal, and when its main
    process dies, its t2 batch goes with it."""
    lock = Lock(ops.root)
    free = lock.take()
    lock.close()
    if not free:
        print("nightotter: a night is running already: nothing done")
        return 0
    log = os.path.join(ops.root, "nights", name, "output.log")
    os.makedirs(os.path.dirname(log), exist_ok=True)
    rc, text = ops.start_unit(f"nightotter-{name}", ["run", *argv], name, log)
    if rc != 0:
        raise Refused(f"systemd-run failed ({text}): `run --foreground` runs it in this terminal")
    print(f"nightotter: started as nightotter-{name}.service\nIts output: tail -f {log}\n"
          f"To stop it: systemctl --user stop nightotter-{name}.service")
    return 0


def over(nt):
    """True when a night has ended for good.  One without an outcome died (a kill, a power cut), and one that
    this machine's own end cut off says goes_on: those two go on.  A night that somebody stopped doesn't."""
    return bool(nt.doc.get("outcome")) and not nt.doc.get("goes_on")


def missed(real, date):
    """True when the night of DATE left no record, though NightOtter ran before it.  REAL: newest first."""
    return bool(real) and real[-1].doc["name"] < date and all(n.doc["name"] != date for n in real)


def tonight(ops, now, date):
    """(Night, why it is left out or None) for a start by the timer, or after this machine's own start;
    (None, why): nothing to do."""
    real = [n for n in nights(ops, newest_first=True) if re.fullmatch(r"\d{8}", n.doc["name"])]
    nt = next((n for n in real if n.doc["name"] == date), None)
    in_time = clock(date, START) - 1800 <= now < clock(date, STARTS)
    paused = os.path.exists(switch(ops, "paused"))
    if nt and over(nt):
        return None, f"the night of {date} has ended: nothing done"
    last = real[0] if real else None
    if last and not over(last) and (last is nt or not in_time) and ops.living(set(last.batch_ids())):
        return last, None                            # its t2 batch outlived it: it needs the claim kept, and its end
    if in_time:
        if paused:
            return nt or Night(ops, date, date), "NightOtter is paused (`nightotter resume` ends that)"
        if nt:
            return nt, None                          # it died, or this machine went down: it goes on
        nt = Night(ops, date, date)
        if missed(real, day_before(date)):
            nt.doc["notes"].append(f"the night of {day_before(date)} never started: this machine was off, or the timer didn't run")
        if os.path.exists(switch(ops, "skip")):
            os.unlink(switch(ops, "skip"))
            return nt, "you asked to skip this night"
        return nt, None
    if last and not over(last):
        return last, f"it was cut off ({last.doc.get('reason') or 'this machine stopped'}), and its time was over"
    gone = date if now >= clock(date, STARTS) else day_before(date)      # (after noon DATE is the coming night)
    if missed(real, gone) and not paused:
        return Night(ops, gone, gone), "it never started: this machine was off, or the timer didn't run"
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
                why = nt.take_once()
                if why:
                    raise Refused(why)
                own = nt.living()
                if own:
                    nt.log(f"batch {own.bid} still runs: waiting for its end")
                    nt.follow(own)
                for ph in list(nt.doc["phases"]):
                    nt.run_batch(ph, stop_at=f"@{int(ops.now() + 7200)}", collect=True)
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
