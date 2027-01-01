"""What the picker is told: t2's own plans and ledger, read and put together as a pick.World.

Nothing is written but what `t2 WORD plan` writes itself (its mirrors of the hosts' ledgers and
facts), and no host runs anything.  Nothing is guessed: a plan that fails, a ledger file with lines
that can't be read, and a host that answers while its ledger doesn't refuse the night (Refused).
A host that doesn't answer is left out (Chopin is needed: it updates and publishes).
"""

import csv
import json
import os
import re
import statistics
import subprocess
import time

from . import DAY, Refused, TEST2
from . import moved as mv
from . import pick

ALL = {"guest": "GuestTest2All", "stic": "SticTest2All", "holt": "HoltTest2All"}
KINDS = ("run",)
RECENT = 5                                  # the newest measured runs a median is over
DEFAULT_MIN = {"guest": 8.0, "stic": 4.0, "holt": 8.0, "update": 15.0, "gate": 5.0, "img": 5.0}
BSDISH = ("freebsd", "netbsd", "openbsd", "dragonfly", "illumos")
SECRETS = ("console-passphrase", "luks-passphrase", "zfs-passphrase")
TRY_FIRST = "no --try PASS within"
NOT_TRIED = ("NOT-RUN", "SKIPPED")
STAMP = "backotter-work/testvm/.backotter-commit"
MAIN_HOST = "chopin"


def ssh(host, command, timeout=40):
    """(rc, stdout, stderr) of COMMAND on HOST (the host table's ssh name), under t2's own ssh options."""
    from t2lib import hostrun
    argv = hostrun.ssh_base() + [hostrun.dest(host), command]
    try:
        r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return 255, "", f"no answer in {timeout} s"
    return r.returncode, r.stdout, r.stderr.strip()


def default_hosts():
    from t2lib import hosts
    return list(hosts.defaults())


def stamps(hosts, sh=ssh):
    """{host: the commit its testvm/ copy was synced from, or None when it doesn't answer}."""
    out = {}
    for h in hosts:
        rc, text, _ = sh(h, f"cat {STAMP} 2>/dev/null || echo none")
        out[h] = (text.split() or ["none"])[0] if rc == 0 else None
    return out


def t2_plan(words, hosts, t2=None):
    """`t2 WORDS plan --json` over HOSTS, or Refused."""
    argv = [t2 or os.path.join(TEST2, "t2"), *words, "plan", "--json", "--hosts", ",".join(hosts)]
    env = dict(os.environ, T2_NOTIFY="0")
    r = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, env=env)
    try:
        return json.loads(r.stdout)
    except ValueError:
        last = (r.stderr.strip() or r.stdout.strip() or "nothing said").splitlines()[-1]
        raise Refused(f"t2 {' '.join(words)} plan failed (exit {r.returncode}): {last[:200]}") from None


def read_ledger():
    """t2's ledger as mirrored here, or Refused for lines that can't be read."""
    from t2lib import ledger
    try:
        v = ledger.view(fill_wear=False)
    except (OSError, ValueError) as e:
        raise Refused(f"the ledger can't be read: {e}") from None
    bad = {n: k for n, k in (v.bad or {}).items() if k}
    if bad:
        raise Refused("the ledger has lines that can't be read: " + ", ".join(f"{n} ({k})" for n, k in sorted(bad.items())))
    return v.rows


def check_pulled(plan, hosts):
    """Refused when the ledger of one of HOSTS, which answers, didn't come over."""
    got = (plan.get("header") or {}).get("pulled") or {}
    for h in hosts:
        p = got.get(h)
        if not p or not p.get("ok") or p.get("stale"):
            raise Refused(f"{h}'s ledger can't be read now: {(p or {}).get('error') or 'not pulled'}")


def epoch(text):
    import calendar
    try:
        return calendar.timegm(time.strptime(str(text)[:19], "%Y-%m-%dT%H:%M:%S"))
    except ValueError:
        return 0


def is_update(row):
    return str((row.get("extra") or {}).get("mode") or "").endswith("update")


def row_minutes(row):
    """A row's own minutes, without the time it waited for room (a guest row's gm has it in)."""
    if row["cell"].startswith("guest:"):
        return max(0.0, ((row.get("wall_s") or 0) - (row.get("waits_s") or 0)) / 60)
    if row["cell"].startswith("gate:"):
        return (row.get("wall_s") or 0) / 60
    return float(row.get("gm") or 0) or (row.get("wall_s") or 0) / 60


def median_minutes(rows):
    """The median of the newest RECENT of ROWS (newest first) that ended with a verdict of the test, or None."""
    ms = [m for m in (row_minutes(r) for r in rows if r.get("verdict") in ("PASS", "FAIL", "FLAKY-FAIL")) if m > 0]
    return statistics.median(ms[:RECENT]) if ms else None


def by_cell(rows):
    """({cell: its test rows}, {cell: its update rows}), both newest first."""
    tests, ups = {}, {}
    for r in rows:
        if r.get("kind") in KINDS:
            (ups if is_update(r) else tests).setdefault(r["cell"], []).append(r)
    for d in (tests, ups):
        for xs in d.values():
            xs.sort(key=lambda r: str(r.get("t") or ""), reverse=True)
    return tests, ups


def guest_of(cell):
    return cell.split(":", 1)[1].split("+", 1)[0]


def own_batches(root=None, since=0):
    """[(t, {cell: {verdict}})] of NightOtter's own test batches, by t2's summary.tsv, oldest first."""
    from t2lib import mac_root
    d = os.path.join(root or mac_root(), "batches")
    out = []
    for n in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        if not re.match(r"NightOtter-\d{8}", n) or not n.endswith("-test"):
            continue
        p = os.path.join(d, n, "summary.tsv")
        try:
            t = os.path.getmtime(os.path.join(d, n, "batch.json"))
            with open(p, newline="") as f:
                rows = list(csv.DictReader(f, delimiter="\t"))
        except OSError:
            continue
        if t < since:
            continue
        cells = {}
        for r in rows:
            if r.get("cell") and r["cell"] != "-":
                cells.setdefault(r["cell"], set()).add(r.get("verdict"))
        out.append((t, cells))
    return out


def attempts(batches):
    """{cell: when it counts as tested although it has no row}: a batch planned it and it was lost or blocked,
    or two nights in a row left it unrun.  So it waits for its turn, and is never first each night."""
    out, before = {}, {}
    for t, cells in batches:
        for c, vs in cells.items():
            if not all(v in NOT_TRIED for v in vs) or all(v in NOT_TRIED for v in before.get(c) or {"-"}):
                out[c] = t
        before = cells
    return out


def encrypted(facts):
    """The guests that a passphrase file beside their disks unlocks, by any host's facts."""
    out = set()
    for f in facts.values():
        for g, e in ((f or {}).get("guests") or {}).items():
            files = e.get("files") or {}
            if any(files.get(n) not in (None, "absent") for n in SECRETS):
                out.add(g)
    return out


def read_facts(hosts):
    """{host: t2's saved facts of it, as the plan just left them}."""
    from t2lib import mac_root
    out = {}
    for h in hosts:
        try:
            with open(os.path.join(mac_root(), "facts", f"{h}.json")) as f:
                out[h] = json.load(f)
        except (OSError, ValueError):
            out[h] = None
    return out


def platform(git):
    """{guest: platform}, by the guests' specs."""
    out = {}
    holt = git.json("HEAD", mv.SPECS["holt"]).get("entries") or {}
    for g, e in holt.items():
        out[g] = e.get("plat") or ("linux" if e.get("kind") == "linux" else e.get("kind"))
    for g, e in (git.json("HEAD", mv.SPECS["stic"]).get("entries") or {}).items():
        out[g] = e.get("os") or out.get(g)
    for g, e in (git.json("HEAD", mv.SPECS["guest"]).get("entries") or {}).items():
        out[g] = e.get("plat") or out.get(g)
    return {g: ("illumos" if p == "omnios" else p) for g, p in out.items()}


def world(plans, rows, git, facts, now, hosts=(), down=(), batches=()):
    """The pick.World of PLANS {guest, stic, holt, update, gate, img}: t2's plan JSONs; ROWS: the ledger's."""
    from t2lib import report
    tests, ups = by_cell(rows)
    tried = attempts(batches)
    plat, enc, own = platform(git), encrypted(facts), mv.items(git)
    cells, rescue, out, unmeasured = {}, {}, {}, {}

    def cost(kind, cell, source, est=None):
        m = median_minutes(source.get(cell) or [])
        if m is None:
            unmeasured.setdefault(guest_of(cell) if kind in ALL or kind == "update" else cell, set()).add(kind)
            m = float((est or {}).get("gm") or 0) or float((est or {}).get("wall_s") or 0) / 60 or DEFAULT_MIN[kind]
        return m

    for kind in ALL:
        for c in plans[kind]["cells"]:
            g = guest_of(c["cell"])
            if c["cell"].endswith("+rescue"):                  # (an extra, once a cycle)
                if c["status"] != "not-runnable":
                    rescue[c["cell"]] = cost(kind, c["cell"], tests, c.get("est"))
                continue
            if c["status"] == "not-runnable":
                out.setdefault(g, (c.get("reasons") or ["not runnable"])[0])
                continue
            cells.setdefault(g, {})[c["cell"]] = cost(kind, c["cell"], tests, c.get("est"))
    guests = []
    up = {guest_of(c["cell"]): c for c in plans["update"]["cells"]}
    for g, cs in sorted(cells.items()):
        u = up.get(g)
        why = None if u and u["status"] == "due" else \
            (u.get("reasons") or ["not runnable"])[0] if u else "t2's update round leaves it out"
        can = "yes" if why is None else "try" if why.startswith(TRY_FIRST) else "no"
        last, newest, failed = {}, None, []
        for c in cs:
            r = (tests.get(c) or [None])[0]
            last[c] = max(epoch(r["start"]) if r else 0, int(tried.get(c) or 0))
            if r:
                if newest is None or str(r["t"]) > str(newest["t"]):
                    newest = r
                if report.shown(r) in mv.FAILED:
                    failed.append((c, r.get("commit")))
        x = pick.Guest(g, cs, cost("update", f"guest:{g}", ups, u.get("est") if u else None) if can != "no" else None,
                       can, why, last, plat.get(g) in BSDISH, g in enc)
        x.moved = mv.why(git, g, own.get(g, ()), newest and newest.get("commit"), failed)
        x.night = max((t for t, seen in batches if any(c in seen for c in cs)), default=0)
        x.defaults = sorted(unmeasured.get(g, ()))
        guests.append(x)
    out = {g: w for g, w in out.items() if g not in cells}

    def due(kind):
        return {c["cell"]: cost(kind, c["cell"], tests, c.get("est")) for c in plans[kind]["cells"]
                if c["status"] not in ("not-runnable", "current")}

    last = max((epoch(r["start"]) for r in rows if r.get("kind") == "run"
                and (r["cell"].endswith("+rescue") or re.match(r"(GateTest2|ImgTest2)", str(r.get("word") or "")))), default=None)
    notes = []
    n = sum(1 for g in guests if g.defaults)
    if n:
        notes.append(f"{n} guest(s) with a test or an update that was never measured: t2's estimate, else "
                     + ", ".join(f"{k} {int(v)}" for k, v in DEFAULT_MIN.items() if k in ("guest", "stic", "holt", "update"))
                     + " minutes")
    if not rows:
        notes.append("the ledger has no results: every guest counts as never tested")
    resc = [c["cell"] for c in plans["holt"]["cells"] if c["cell"].endswith("+rescue")]
    no = [c for c in plans["holt"]["cells"] if c["cell"] in resc and c["status"] == "not-runnable"]
    if no:
        notes.append(f"{len(no)} of the {len(resc)} +rescue tests can't run: {(no[0].get('reasons') or ['?'])[0][:90]}")
    return pick.World(guests, due("gate"), due("img"), rescue, last, out, notes, hosts, down)


def read(hosts=None, now=None, sh=ssh, plan=t2_plan, say=lambda s: None):
    """(World, {host: stamp}) as of now, or Refused."""
    from . import CHECKOUT
    now = now or time.time()
    want = list(hosts or default_hosts())
    st = stamps(want, sh)
    up, down = [h for h in want if st[h] is not None], [h for h in want if st[h] is None]
    if MAIN_HOST in down:
        raise Refused(f"{MAIN_HOST} doesn't answer: it updates and publishes the guests")
    if not up:
        raise Refused("no host answers")
    plans = {}
    for kind, words in (("guest", ["GuestTest2All"]), ("stic", ["SticTest2All"]), ("holt", ["HoltTest2All"]),
                        ("update", ["GuestTest2", "update"]), ("gate", ["GateTest2"]), ("img", ["ImgTest2"])):
        say(f"reading t2 {' '.join(words)} plan")
        plans[kind] = plan(words, up)
        check_pulled(plans[kind], up)
    w = world(plans, read_ledger(), mv.Git(CHECKOUT), read_facts(up), now, up, down, own_batches(since=now - 10 * DAY))
    return w, st
