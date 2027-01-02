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

from . import DAY, Refused, TEST2, batches as files
from . import moved as mv
from . import pick

ALL = {"guest": "GuestTest2All", "stic": "SticTest2All", "holt": "HoltTest2All"}
KINDS = ("run",)
RECENT = 5                                  # the newest measured runs a median is over
DEFAULT_MIN = {"guest": 8.0, "stic": 4.0, "holt": 8.0, "update": 15.0, "gate": 5.0, "img": 5.0}
BSDISH = ("freebsd", "netbsd", "openbsd", "dragonfly", "illumos")
SECRETS = ("console-passphrase", "luks-passphrase", "zfs-passphrase")
TRY_FIRST = "no --try PASS within"
NO_TURN = ("REFUSED", "ERROR")              # an entry that t2 started nothing of
NOT_TRIED = ("NOT-RUN", "SKIPPED", *NO_TURN)
NO_RESULT = (*NOT_TRIED, "BLOCKED", "LOST", "INCOMPLETE")
HOLDS = "testvm/test2/holds.json"
STORE = "~/backotter-work/testvm/vm-store"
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


def holds(git):
    """{guest: why}: the guests on hold in this checkout's commit (the hosts') or in origin/main's newer
    file.  Refused when either can't be read: a hold that isn't seen is a guest published too early."""
    out = {}
    for rev, where in (("HEAD", "the hosts' version"), ("refs/remotes/origin/main", "origin/main")):
        text = git.run("show", f"{rev}:{HOLDS}")          # (read anew each time: a hold can come in the night)
        try:
            doc = json.loads(text or "")
            out.update({g: str(w) for g, w in doc["guests"].items()})
        except (ValueError, KeyError, TypeError, AttributeError):
            raise Refused(f"{HOLDS} of {where} can't be read") from None
    return out


# --- vm-store's list --------------------------------------------------------------------------------------

def read_store(sh=ssh):
    """{guest: its versions} by `vm-store list --json` on Chopin, or None: it can't be read."""
    rc, text, _ = sh(MAIN_HOST, f"{STORE} list --json", 120)
    try:
        d = json.loads(text) if rc == 0 else None
    except ValueError:
        return None
    return d if isinstance(d, dict) and all(isinstance(v, list) for v in d.values()) else None


def version_of(generation):
    """vm-store's name of the version with that GENERATION (vmstore.py vid_of_generation)."""
    return "g" + str(generation)[:16]


def latest(store, guest):
    """The version that vm-store calls GUEST's latest, or None."""
    return next((v for v in (store or {}).get(guest) or [] if v.get("latest")), None)


def where_is(store, guest, generation):
    """Where a published GENERATION is: "latest", "there" (not the latest), "absent", or None: can't tell."""
    if store is None:
        return None
    v = next((v for v in store.get(guest) or [] if v.get("version") == version_of(generation)), None)
    return "absent" if v is None else "latest" if v.get("latest") else "there"


def no_publish(store, guest):
    """Why an update of GUEST could not be published, or None (vmstore.py latest_rule: an update takes the
    place of a version that vm-update made, never by itself that of one it didn't)."""
    if store is None:
        return "the store's list can't be read, so it couldn't be published"
    v = latest(store, guest)
    if v is None:
        return "the store never had it"
    if not str(v.get("version")).startswith("g"):
        return "the store would keep its old version as the latest: you decide (--set-latest)"
    return None


def merges(rows):
    """{guest: (epoch, generation)}: each guest's newest merged update, whoever ran it, by the ledger."""
    out = {}
    for r in rows:
        x = r.get("extra") or {}
        if r.get("kind") == "run" and x.get("merged") is True and x.get("generation_after"):
            t = epoch(r.get("t"))
            if t >= out.get(guest_of(r["cell"]), (0,))[0]:
                out[guest_of(r["cell"])] = (t, x["generation_after"])
    return out


def tested(rows, merged):
    """{guest: what its GuestTest2 of just the generation in MERGED {guest: generation} gave}: the newest
    result, but a failure stays one: a pass after it may be luck."""
    from t2lib import report
    out = {}
    for r in sorted((r for r in rows if r.get("kind") in KINDS and not is_update(r) and r.get("valid", True)), key=lambda r: str(r.get("t"))):
        g = guest_of(r["cell"])
        if r["cell"] == f"guest:{g}" and g in merged and (r.get("extra") or {}).get("generation_before") == merged[g]:
            if out.get(g) not in mv.FAILED:
                out[g] = report.shown(r)
    return out


def unpublished(rows, store):
    """{guest: (epoch, generation, where_is)}: the merged guests whose last merge the store doesn't have as
    the latest, and has nothing newer."""
    out = {}
    for g, (t, gen) in merges(rows).items():
        v = latest(store, g)
        at = where_is(store, g, gen)
        if at != "latest" and not (v and epoch(v.get("published")) > t):
            out[g] = (t, gen, at)
    return out


def epoch(text):
    import calendar
    try:
        return calendar.timegm(time.strptime(str(text)[:19], "%Y-%m-%dT%H:%M:%S"))
    except ValueError:
        return 0


def began(row):
    return epoch(row.get("start") or row.get("t"))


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


def planned(bdir):
    """{entry id: the cells it names} of a batch's frozen file."""
    with open(os.path.join(bdir, "batch.json")) as f:
        return {e["id"]: files.cells_of(e.get("args") or []) for e in json.load(f)["batch"]["entries"]}


def own_batches(root=None, since=0, nights=None):
    """[(t, {cell: {verdict}})] of NightOtter's own test batches, by t2's summary.tsv, oldest first: one for
    each night.  An entry that t2 refused has no cells there: its file names them.  NIGHTS: the folder of
    the nights, for a batch that t2 batch refused whole, which leaves no folder of its own."""
    from t2lib import mac_root
    d = os.path.join(root or mac_root(), "batches")
    out = {}

    def put(night, t, cells):
        if t >= since:
            _, had = out.setdefault(night, (t, {}))
            had.update(cells)                            # (a night's second try stands for the first)

    for n in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        m = re.fullmatch(r"(NightOtter-\d{8}.*)-test2?", n)
        if not m:
            continue
        try:
            t = os.path.getmtime(os.path.join(d, n, "batch.json"))
            with open(os.path.join(d, n, "summary.tsv"), newline="") as f:
                rows = list(csv.DictReader(f, delimiter="\t"))
            names = planned(os.path.join(d, n))
        except (OSError, ValueError, KeyError, TypeError):
            continue
        cells = {}
        for r in rows:
            for c in [r["cell"]] if r.get("cell") not in (None, "", "-") else names.get(r.get("#entry")) or []:
                cells.setdefault(c, set()).add(r.get("verdict"))
        put(m.group(1), t, cells)
    for n in sorted(os.listdir(nights)) if nights and os.path.isdir(nights) else []:
        p = os.path.join(nights, n, "test.batch")
        if f"NightOtter-{n}" in out or os.path.isdir(os.path.join(d, f"NightOtter-{n}-test")) or not os.path.exists(p):
            continue
        with open(p) as f:
            lines = [[w for w in ln.split()[1:] if "=" not in w] for ln in f if ln.startswith("t2 ")]
        put(f"NightOtter-{n}", os.path.getmtime(p), {c: {"REFUSED"} for words in lines for c in files.cells_of(words)})
    return sorted(out.values(), key=lambda x: x[0])


def own_extras(batches):
    """{gate, img, rescue: when a night of NightOtter last had its turn of such tests}: it got a result of one, or
    two nights in a row planned some and got none (refused, lost, left out)."""
    out, before = {}, set()
    for t, cells in batches:
        had, none = set(), set()
        for c, vs in cells.items():
            k = "rescue" if c.endswith("+rescue") else c.split(":", 1)[0]
            if k in pick.GROUPS:
                (had if any(v not in NO_RESULT for v in vs) else none).add(k)
        none -= had
        for k in had | (none & before):
            out[k] = max(t, out.get(k, 0))
        before = none
    return out


def attempts(batches):
    """{cell: when it counts as tested although it has no row}: a batch planned it and it was lost or blocked,
    or two nights in a row left it unrun or had it refused.  So it waits for its turn, and is never first each night."""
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


def world(plans, rows, git, facts, now, hosts=(), down=(), batches=(), held=None, store=None):
    """The pick.World of PLANS {guest, stic, holt, update, gate, img}: t2's plan JSONs; ROWS: the ledger's;
    HELD: holds(); STORE: read_store()."""
    from t2lib import report
    tests, ups = by_cell(rows)
    tried = attempts(batches)
    plat, enc, own = platform(git), encrypted(facts), mv.items(git)
    cells, rescue, out, unmeasured = {}, {}, {}, {}
    held = held or {}

    def cost(kind, cell, source, est=None):
        m = median_minutes(source.get(cell) or [])
        if m is None:
            unmeasured.setdefault(guest_of(cell) if kind in ALL or kind == "update" else cell, set()).add(kind)
            m = float((est or {}).get("gm") or 0) or float((est or {}).get("wall_s") or 0) / 60 or DEFAULT_MIN[kind]
        return m

    for kind in ALL:
        for c in plans[kind]["cells"]:
            g = guest_of(c["cell"])
            if g in held:                                      # (the hosts' t2 doesn't know a hold of origin/main)
                out[g] = f"held: {held[g]}"
                continue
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
        if can != "no" and no_publish(store, g):
            can, why = "no", no_publish(store, g)
        last, newest, failed = {}, None, []
        for c in cs:
            r = (tests.get(c) or [None])[0]
            last[c] = max(began(r) if r else 0, int(tried.get(c) or 0))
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
                if c["status"] not in ("not-runnable", "current") and guest_of(c["cell"]) not in held}

    notes = []
    if store is None:
        notes.append("the store's list can't be read: no guest is updated")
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
    return pick.World(guests, due("gate"), due("img"), rescue, own_extras(batches), out, notes, hosts, down)


def read(hosts=None, now=None, sh=ssh, plan=t2_plan, say=lambda s: None, nights=None):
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
    git = mv.Git(CHECKOUT)
    held = holds(git)
    plans = {}
    for kind, words in (("guest", ["GuestTest2All"]), ("stic", ["SticTest2All"]), ("holt", ["HoltTest2All"]),
                        ("update", ["GuestTest2", "update"]), ("gate", ["GateTest2"]), ("img", ["ImgTest2"])):
        say(f"reading t2 {' '.join(words)} plan")
        plans[kind] = plan(words, up)
        check_pulled(plans[kind], up)
    say("reading the store's list")
    w = world(plans, read_ledger(), git, read_facts(up), now, up, down, own_batches(since=now - 10 * DAY, nights=nights),
              held, read_store(sh))
    return w, st
